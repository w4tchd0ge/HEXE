//! The message role's state and dispatcher: one [`Pane`] per message a
//! view shows (`docs/design/roles/message.md`). A tool hands it the stored
//! message and, for the exchange verbs, an [`Exchange`]; the pane owns
//! everything a viewer does with it: the 256 KiB view cut, the view
//! (`brief`, `raw`, `decoded`, `pretty`, `hex`), the evidence marks, the caret, the
//! selection and the mouse.
//!
//! Rule 2: the pane shows the stored bytes through an [`Editor`]; a view
//! is read-time and never changes them. What a verb sends is the stored
//! message, never the cut or the decoded view.

use std::ops::Range;

use hexe_core::findings::Side;
use hexe_core::history::HistoryId;
use hexe_core::http::brief::FoldList;
use hexe_core::http::{HttpMessage, MessageKind, Span};
use hexe_core::net::Target;

use crate::action::{Action, ViewCmd};
use crate::editor::{
    Editor, EditorOptions, EditorOutcome, EditorView, Overlay, OverlayKind, ViewMode,
};
use crate::engine::{EngineHandle, EngineNotice};
use crate::toast::ToastLevel;
use crate::tools::decoded::{self, DecodedPane};
use crate::tools::peek::{self, MsgView};
use crate::tools::{AppRequest, ToolCx};

use super::find::{Find, Meta, Subject};

/// Message bytes over this are shown cut (a verb still takes the whole
/// stored message).
pub const VIEW_CAP: usize = 256 * 1024;

/// The toast for `view.pretty` over bytes that are no HTTP message.
const PRETTY_BYTES_TOAST: &str = "Pretty is for HTTP messages · raw or hex here";

/// What a pane holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// An HTTP message: every view.
    Http,
    /// Bytes that are no HTTP message (a WebSocket frame, a DNS or SMTP
    /// interaction): `raw` and `hex` only.
    Bytes,
}

/// Where a shown message came from: what the exchange verbs act on. An
/// absent part leaves its verbs out.
#[derive(Debug, Clone, Default)]
pub struct Exchange {
    /// The exchange's row in Traffic (Show in Traffic).
    pub history: Option<HistoryId>,
    /// Where the request was sent (Send to Recast / Ritual).
    pub target: Option<Target>,
    /// The request as stored, whole.
    pub request: Option<HttpMessage>,
    /// The response as stored, whole (Save to file).
    pub response: Option<HttpMessage>,
    /// Payload positions in the request for Send to Ritual.
    pub positions: Vec<Range<usize>>,
    /// The bytes Show in Traffic highlights.
    pub mark: Option<(Side, Range<usize>)>,
}

impl Exchange {
    /// Hands the request to Recast or Ritual as a preloaded tab (rule 9:
    /// never sent), or shows the exchange's row in Traffic. False when
    /// `action` is none of the exchange verbs or its part is absent.
    pub fn run(&self, action: &Action, cx: &mut ToolCx) -> bool {
        match action {
            Action::SendToRecast | Action::SendToRitual => {
                let (Some(request), Some(target)) = (&self.request, &self.target) else {
                    return false;
                };
                let (request, target) = (request.clone(), target.clone());
                cx.request(if *action == Action::SendToRecast {
                    AppRequest::SendToRecast { request, target }
                } else {
                    AppRequest::SendToRitual {
                        positions: self
                            .positions
                            .iter()
                            .filter(|p| p.start < p.end && p.end <= request.len())
                            .cloned()
                            .collect(),
                        request,
                        target,
                    }
                });
                true
            }
            Action::ShowInTraffic => {
                let Some(id) = self.history else {
                    return false;
                };
                cx.request(AppRequest::ShowInTraffic {
                    id,
                    filter: None,
                    mark: self.mark.clone(),
                });
                true
            }
            _ => false,
        }
    }

    /// What Save to file takes from this exchange (`Tool::save_source`
    /// of every tool that shows one): its messages as stored, whole, and
    /// the request target for the suggested name (sanitised there).
    /// `None` when it holds neither message.
    pub fn save_source(&self) -> Option<crate::app::save_file::SaveSource> {
        if self.request.is_none() && self.response.is_none() {
            return None;
        }
        let url = self.request.as_ref().and_then(|r| {
            let line = r.as_bytes().split(|b| *b == b'\r' || *b == b'\n').next()?;
            let target = line.split(|b| *b == b' ').nth(1)?;
            Some(String::from_utf8_lossy(target).into_owned())
        });
        Some(crate::app::save_file::SaveSource {
            request: self.request.clone(),
            response: self.response.clone(),
            url,
            https: self
                .target
                .as_ref()
                .is_some_and(|t| t.scheme == hexe_core::net::Scheme::Https),
        })
    }

    /// True when the exchange holds the stored message of that side.
    pub fn has(&self, response: bool) -> bool {
        if response {
            self.response.is_some()
        } else {
            self.request.is_some()
        }
    }
}

/// One shown message.
#[derive(Debug)]
pub struct Pane {
    editor: Editor,
    kind: Kind,
    /// The editor's mode outside the hex view.
    base: ViewMode,
    /// The message as stored, whole (the decoded view is derived from it).
    wire: Option<HttpMessage>,
    view: MsgView,
    decoded: DecodedPane,
    decoded_on: bool,
    fold: FoldList,
    brief_scroll: usize,
    marks: Vec<Overlay>,
    /// Scroll the mark into view once the pane's size is known.
    reveal: bool,
    /// The engine the last action came with: a decode asked for when the
    /// host shows another message runs on its blocking pool (rule 5).
    engine: Option<EngineHandle>,
    /// The bottom bar's find state.
    find: Find,
    /// How long the response took, when the host knows (the bar shows it).
    time: Option<std::time::Duration>,
}

impl Pane {
    /// An empty read-only pane over `kind`, its editor set up by `opts`
    /// (wrap, line numbers, status row: the host's look); `opts.mode` is
    /// the mode it shows outside the hex view.
    pub fn new(kind: Kind, opts: EditorOptions) -> Self {
        let editor = Editor::new(HttpMessage::request(Vec::new())).with_options(opts);
        Self {
            editor,
            kind,
            base: opts.mode,
            wire: None,
            view: MsgView::Raw,
            decoded: DecodedPane::default(),
            decoded_on: false,
            fold: FoldList::default(),
            brief_scroll: 0,
            marks: Vec::new(),
            reveal: false,
            engine: None,
            find: Find::default(),
            time: None,
        }
    }

    /// A read-only HTTP viewer with the look most viewers share (wrapped,
    /// no line numbers, no status row).
    pub fn viewer() -> Self {
        Self::new(
            Kind::Http,
            EditorOptions {
                read_only: true,
                wrap: true,
                line_numbers: false,
                show_status: false,
                mode: ViewMode::Http,
                ..EditorOptions::default()
            },
        )
    }

    /// Shows `msg` (cut to [`VIEW_CAP`] for the viewer; the whole message
    /// is kept for the verbs and the decoded view). The view chosen stays.
    pub fn set_message(&mut self, msg: &HttpMessage) {
        self.wire = Some(msg.clone());
        self.editor.set_message(cut(msg));
        if self.view == MsgView::Brief && (self.kind != Kind::Http || self.response()) {
            // Brief is the request's view: a response shows raw.
            self.set_view(MsgView::Raw);
        }
        self.brief_scroll = 0;
        self.marks.clear();
        self.editor.set_overlays(Vec::new());
        self.time = None;
        self.sync_decoded();
        // The bar stays as it is and finds its query in the new message.
        self.find.reset();
        self.sync_find();
    }

    /// Sets how long the shown response took (the bottom bar's time);
    /// [`Self::set_message`] forgets it.
    pub fn set_time(&mut self, time: Option<std::time::Duration>) {
        self.time = time;
    }

    /// The bottom bar's find state.
    pub fn find(&self) -> &Find {
        &self.find
    }

    /// The field of the bottom bar with the keys, for the larger editor.
    pub fn text_field(&mut self) -> Option<crate::ui::roles::field::TextField<'_>> {
        if self.typing() {
            self.find.text_field()
        } else {
            None
        }
    }

    /// True while a field of the bottom bar has the keys: the host's key
    /// context is a text field's ([`crate::keymap::Context::TextInput`]).
    pub fn typing(&self) -> bool {
        self.loaded() && self.find.typing()
    }

    /// What the bottom bar shows beside the find field: the stored
    /// message's size and, for a response, its time.
    pub fn meta(&self) -> Meta {
        Meta {
            size: self.wire.as_ref().map_or(0, HttpMessage::len),
            time: self.time.filter(|_| self.response()),
        }
    }

    /// True when a replace is allowed: an editable message outside the
    /// brief view.
    pub fn editable(&self) -> bool {
        !self.editor.options().read_only && !self.brief()
    }

    /// The bytes a find searches: the whole stored message where the
    /// viewer shows its first [`VIEW_CAP`] bytes, else what the editor
    /// shows (the decoded view's text, an edited message).
    fn hay(&self) -> bytes::Bytes {
        match &self.wire {
            Some(wire)
                if self.cut().is_some()
                    && !self.decoded()
                    && !self.editor.message().body_is_decoded() =>
            {
                wire.raw().clone()
            }
            _ => self.editor.message().raw().clone(),
        }
    }

    /// Brings the bar's hits in line with the message; true when they
    /// changed.
    fn sync_find(&mut self) -> bool {
        if !self.loaded() {
            return false;
        }
        let (hay, editable) = (self.hay(), self.editable());
        self.find.sync(&mut Subject {
            editor: &mut self.editor,
            hay,
            editable,
        })
    }

    /// Opens the bottom bar with `text` as a plain query and marks its
    /// matches (a host's jump to a search hit). Nothing is sent or changed.
    #[allow(dead_code)] // the reuse API (a host's jump to a search hit, F14); tests
    pub fn find_text(&mut self, text: &str) {
        if !self.loaded() {
            return;
        }
        if self.brief() {
            self.set_view(MsgView::Raw);
        }
        let (hay, editable) = (self.hay(), self.editable());
        self.find.seed(
            text,
            &mut Subject {
                editor: &mut self.editor,
                hay,
                editable,
            },
        );
    }

    /// Takes over the view `other` showed (a host that builds a new pane
    /// per row keeps the user's choice), where this pane has that view.
    pub fn keep_view_of(&mut self, other: &Pane) {
        let brief_ok = self.kind == Kind::Http && !self.response();
        let view = match other.view {
            MsgView::Brief if !brief_ok => MsgView::Raw,
            MsgView::Pretty if self.kind != Kind::Http => MsgView::Raw,
            v => v,
        };
        self.decoded_on = other.decoded_on && self.kind == Kind::Http && self.response();
        self.fold = other.fold.clone();
        self.engine = other.engine.clone();
        self.set_view(view);
    }

    /// Forgets what it shows.
    pub fn clear(&mut self) {
        self.wire = None;
        self.marks.clear();
        self.reveal = false;
        self.brief_scroll = 0;
        self.editor.set_message(HttpMessage::request(Vec::new()));
        self.editor.set_overlays(Vec::new());
        self.decoded.sync(None, None, None, VIEW_CAP);
        self.time = None;
        self.find.reset();
    }

    /// Highlights `marks` (evidence bytes) and brings the first into view.
    pub fn set_marks(&mut self, marks: Vec<Span>) {
        self.set_overlays(
            marks
                .into_iter()
                .map(|span| Overlay {
                    span,
                    kind: OverlayKind::Match,
                })
                .collect(),
        );
    }

    /// [`Self::set_marks`] with each mark's own kind (a finding's
    /// highlights are drawn as insertion points).
    pub fn set_overlays(&mut self, marks: Vec<Overlay>) {
        self.marks = marks;
        self.apply_marks();
    }

    /// True while a message is shown.
    pub fn loaded(&self) -> bool {
        self.wire.is_some()
    }

    /// The stored message, whole.
    pub fn wire(&self) -> Option<&HttpMessage> {
        self.wire.as_ref()
    }

    /// True when the pane holds a response.
    pub fn response(&self) -> bool {
        self.editor.message().kind() == MessageKind::Response
    }

    /// What the pane holds.
    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// The viewer's editor (the app's copy, select-all and selection verbs
    /// read it through `ToolView::focused_editor`).
    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    /// The editor, for a host that edits (an editable pane).
    pub fn editor_mut(&mut self) -> &mut Editor {
        &mut self.editor
    }

    /// The view shown.
    pub fn view(&self) -> MsgView {
        self.view
    }

    /// True while the brief view is shown (no caret, no selection).
    pub fn brief(&self) -> bool {
        self.view == MsgView::Brief
    }

    /// The brief view's fold list and first line.
    pub fn brief_at(&self) -> (&FoldList, usize) {
        (&self.fold, self.brief_scroll)
    }

    /// True while the decoded view is on.
    pub fn decoded(&self) -> bool {
        self.decoded_on && self.view == MsgView::Raw && self.kind == Kind::Http && self.response()
    }

    /// True while the pretty view is on (P-DE-8; a body that is no JSON or
    /// XML document is drawn raw in it).
    pub fn pretty(&self) -> bool {
        self.view == MsgView::Pretty
    }

    /// The stored message's length when the viewer shows only its first
    /// [`VIEW_CAP`] bytes.
    pub fn cut(&self) -> Option<usize> {
        self.wire
            .as_ref()
            .map(HttpMessage::len)
            .filter(|n| *n > VIEW_CAP)
    }

    /// The border's caveat: the cut, else the decoded view's label.
    pub fn caveat(&self) -> Option<String> {
        if let Some(n) = self.cut() {
            return Some(format!(
                "Showing first {} KiB of {}",
                VIEW_CAP / 1024,
                crate::tools::proxy::columns::bytes(n as u64)
            ));
        }
        let mark = if self.editor.pretty_shown() {
            " · pretty view"
        } else {
            ""
        };
        self.decoded
            .label(self.wire.as_ref())
            .map(|l| format!("{l} · ≠ wire{mark}"))
    }

    /// Where the first mark starts when it lies past the bytes shown.
    pub fn mark_past_view(&self) -> Option<usize> {
        let m = self.marks.first()?.span;
        let full = self.wire.as_ref()?.len();
        (full > VIEW_CAP && m.start < full && m.end > VIEW_CAP).then_some(m.start)
    }

    /// The view switch: (label, node action id, the action a press runs,
    /// lit). A switch item names its own pane, so a click on an unfocused
    /// pane's switch reaches that pane.
    pub fn switch(&self) -> Vec<(&'static str, &'static str, Action, bool)> {
        let response = self.response();
        let item = |view: ViewCmd| Action::MessageView { response, view };
        let hex = self.view == MsgView::Hex;
        let raw = self.view == MsgView::Raw && !self.decoded();
        let mut v = Vec::new();
        if self.kind == Kind::Http && !response {
            v.push((
                "brief",
                "view.brief",
                item(ViewCmd::Brief),
                self.view == MsgView::Brief,
            ));
        }
        v.push(("raw", "view.raw", item(ViewCmd::Raw), raw));
        if self.kind == Kind::Http && response {
            v.push((
                decoded::SWITCH,
                "view.decoded",
                item(ViewCmd::Decoded),
                self.decoded(),
            ));
        }
        if self.kind == Kind::Http {
            v.push((
                peek::PRETTY,
                "view.pretty",
                item(ViewCmd::Pretty),
                self.pretty(),
            ));
        }
        v.push(("hex", "view.hex", item(ViewCmd::Hex), hex));
        v
    }

    /// Runs `action` on the pane: the view switch, the caret, selection
    /// and scrolling, a click, a drag and the wheel. True when the pane
    /// took it. The host calls it for its focused pane (and, for a pointer
    /// action, the pane under the pointer) before its own arms; a
    /// [`Action::MessageView`] goes to every pane, the one it names takes
    /// it.
    pub fn handle(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        if let Some(e) = cx.engine() {
            self.engine = Some(e.clone());
        }
        match action {
            Action::MessageView { response, view } => {
                if *response != self.response() {
                    return false;
                }
                self.show(*view, cx);
                return true;
            }
            Action::View(ViewCmd::Peek) => return false,
            Action::View(view) => {
                self.show(*view, cx);
                return true;
            }
            Action::ResponseDecoded(on) => {
                if !self.response() {
                    return false;
                }
                self.set_decoded(*on, cx);
                return true;
            }
            _ => {}
        }
        if !self.loaded() {
            return false;
        }
        // The bottom bar: its commands, a press on it (which names its
        // pane), and typing while one of its fields has the keys.
        match action {
            Action::PaneFind { response, .. } if *response != self.response() => return false,
            // Hits are marked in the bytes: the brief view gives way.
            Action::Find(_) | Action::PaneFind { .. } | Action::FindPick(_) if self.brief() => {
                self.set_view(MsgView::Raw);
            }
            _ => {}
        }
        let (hay, editable) = (self.hay(), self.editable());
        if self.find.handle(
            action,
            &mut Subject {
                editor: &mut self.editor,
                hay,
                editable,
            },
            cx,
        ) {
            return true;
        }
        if self.view == MsgView::Brief {
            return self.brief_action(action, cx);
        }
        match self.editor.handle(action) {
            EditorOutcome::Ignored => false,
            EditorOutcome::Edited => {
                self.sync_find();
                true
            }
            EditorOutcome::Handled => true,
            EditorOutcome::Rejected(r) => {
                cx.toast(r.message(), ToastLevel::Info);
                true
            }
        }
    }

    /// Puts the caret under a right press (the menu then acts there).
    pub fn point_at(&mut self, column: u16, row: u16) {
        if self.loaded() && self.view != MsgView::Brief {
            self.editor.point_at(column, row);
        }
    }

    /// The layout the last frame drew the editor in. True when it then
    /// scrolled a mark into view (the host redraws once): a mark set since
    /// the last frame, or, when the pane's area changed, the caret on its
    /// mark again (a selection is left alone).
    pub fn set_layout(&mut self, view: EditorView) -> bool {
        let moved = view.area != self.editor.view().area;
        self.editor.set_view(view);
        if std::mem::take(&mut self.reveal) {
            self.reveal_mark();
            return true;
        }
        if moved && !self.marks.is_empty() && self.editor.selection().is_none() {
            let at = self.editor.cursor();
            self.editor.set_cursor(at);
            return true;
        }
        // The bar's hits follow whatever changed the bytes since.
        self.sync_find()
    }

    /// Takes the engine's answer to a decode this pane asked for. True
    /// when the viewer changed.
    pub fn on_engine(&mut self, notice: &EngineNotice) -> bool {
        let EngineNotice::DecodedView { request, view } = notice else {
            if !self.loaded() {
                return false;
            }
            let (hay, editable) = (self.hay(), self.editable());
            return self.find.on_engine(
                notice,
                &mut Subject {
                    editor: &mut self.editor,
                    hay,
                    editable,
                },
            );
        };
        self.decoded
            .on_decoded(*request, view.as_deref(), Some(&mut self.editor), VIEW_CAP)
    }

    /// Switches to `view`, with a word when the pane has no such view.
    fn show(&mut self, view: ViewCmd, cx: &mut ToolCx) {
        let response = self.response();
        match view {
            ViewCmd::Peek => {}
            ViewCmd::Decoded => {
                if self.kind == Kind::Http && response {
                    let on = !self.decoded();
                    self.set_decoded(on, cx);
                } else {
                    cx.toast(
                        "Decoded is the response's view · raw or hex here",
                        ToastLevel::Info,
                    );
                }
            }
            ViewCmd::Brief if self.kind != Kind::Http || response => {
                cx.toast(crate::tools::peek::RESPONSE_BRIEF_TOAST, ToastLevel::Info);
            }
            ViewCmd::Brief => self.set_view(MsgView::Brief),
            ViewCmd::Raw => {
                self.decoded_on = false;
                self.set_view(MsgView::Raw);
            }
            ViewCmd::Pretty if self.kind != Kind::Http => {
                cx.toast(PRETTY_BYTES_TOAST, ToastLevel::Info);
            }
            ViewCmd::Pretty => {
                self.decoded_on = false;
                self.set_view(self.view.ask(MsgView::Pretty));
                let ed = self.loaded().then_some(&self.editor);
                cx.toast(peek::pretty_toast(ed), ToastLevel::Info);
            }
            ViewCmd::Hex => self.set_view(MsgView::Hex),
        }
    }

    /// Shows the message in `view` (the bytes are never changed).
    pub fn set_view(&mut self, view: MsgView) {
        self.view = view;
        self.brief_scroll = 0;
        let mode = if view == MsgView::Hex {
            ViewMode::Hex
        } else {
            self.base
        };
        let mut opts = self.editor.options();
        let pretty = self.pretty();
        if opts.mode != mode || opts.pretty != pretty {
            opts.mode = mode;
            opts.pretty = pretty;
            self.editor.set_options(opts);
        }
        self.sync_decoded();
    }

    fn set_decoded(&mut self, on: bool, cx: &mut ToolCx) {
        if on && self.view != MsgView::Raw {
            // A view of the raw text: leave hex first.
            self.set_view(MsgView::Raw);
        }
        self.decoded_on = on;
        self.sync_decoded();
        let nothing = self
            .wire
            .as_ref()
            .is_some_and(|m| self.decoded.nothing_to_decode(m));
        cx.toast(
            match (on, nothing) {
                (false, _) => decoded::OFF_TOAST,
                (true, true) => decoded::NOTHING_TOAST,
                (true, false) => decoded::ON_TOAST,
            },
            ToastLevel::Info,
        );
    }

    /// Brings the viewer in line with the decoded switch (hex shows the
    /// wire's bytes).
    fn sync_decoded(&mut self) {
        // The pretty view reads the document: its codings are undone too.
        let document = self.pretty() && self.kind == Kind::Http && self.response();
        self.decoded.set(self.decoded() || document);
        self.decoded.sync(
            self.wire.as_ref(),
            Some(&mut self.editor),
            self.engine.as_ref(),
            VIEW_CAP,
        );
    }

    /// The brief view's keys: it scrolls, and a copy takes the raw bytes
    /// of what it shows.
    fn brief_action(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        let lines = crate::tools::brief::line_count(self.editor.message(), &self.fold);
        let page = usize::try_from(crate::tools::PAGE_LINES).unwrap_or(10);
        let step = |at: usize, d: isize| at.saturating_add_signed(d).min(lines.saturating_sub(1));
        match action {
            Action::ScrollUp => self.brief_scroll = step(self.brief_scroll, -1),
            Action::ScrollDown => self.brief_scroll = step(self.brief_scroll, 1),
            Action::PageUp => {
                self.brief_scroll = step(self.brief_scroll, -(page as isize));
            }
            Action::PageDown => self.brief_scroll = step(self.brief_scroll, page as isize),
            Action::Scroll { dir, .. } => {
                let d = match dir {
                    crate::action::ScrollDir::Up => -3,
                    crate::action::ScrollDir::Down => 3,
                    _ => 0,
                };
                self.brief_scroll = step(self.brief_scroll, d);
            }
            Action::Copy => {
                let bytes = crate::tools::brief::shown_bytes(self.editor.message(), &self.fold);
                cx.request(AppRequest::Copy {
                    text: String::from_utf8_lossy(&bytes).into_owned(),
                    what: "brief view",
                });
            }
            _ => return false,
        }
        true
    }

    fn apply_marks(&mut self) {
        let len = self.editor.message().len();
        let overlays = self
            .marks
            .iter()
            .filter(|m| m.span.start < m.span.end && m.span.end <= len)
            .cloned()
            .collect();
        self.editor.set_overlays(overlays);
        self.reveal_mark();
        self.reveal = true;
    }

    /// The caret onto the first mark (scrolled into view).
    fn reveal_mark(&mut self) {
        let len = self.editor.message().len();
        let at = self
            .marks
            .first()
            .filter(|m| m.span.start <= len)
            .map_or(0, |m| m.span.start);
        self.editor.set_cursor(at);
    }
}

/// Caps a message to [`VIEW_CAP`] bytes for the viewer (sharing the
/// stored buffer).
fn cut(msg: &HttpMessage) -> HttpMessage {
    // A slice of the stored buffer: no copy of the shown 256 KiB.
    msg.first_bytes(VIEW_CAP)
}
