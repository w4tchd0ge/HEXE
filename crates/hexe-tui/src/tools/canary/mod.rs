//! The Canary tool (M7, `docs/ux/menu-layout.md` §6.1): create tokens, watch
//! them surface across every tool, transmutation-aware.
//!
//! # Layout
//!
//! Four panes: the **token list** (left), the **forms strip** (a toggle row of
//! match forms that re-filters the hit view instantly), the **hits table**
//! (which request/response on any surface carried or reflected a token, and in
//! which form), and a **hit detail** viewer (the carrying message with the
//! matched bytes highlighted).
//!
//! # Engine
//!
//! The matcher lives in [`hexe_core::canary`]; the tool reads its shared
//! [`CanaryEngine`](hexe_core::canary::CanaryEngine) snapshot through
//! [`EngineHandle::canary`] and mutates it through the handle's `canary_*`
//! methods (which persist to `canary.toml` and run the retroactive sweeps off
//! the UI thread). There is no per-hit push channel: the hit view is re-queried
//! on show and on a short tick, so a backpressured notice can never lose a hit.
//!
//! # Hostile content
//!
//! Tokens are user-minted, but reflected bytes and loaded messages are
//! target-controlled: every table cell is width-fitted and the detail viewer
//! escapes non-UTF-8 bytes itself.

pub mod actions;
mod render;

#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::time::{Duration, Instant};

use hexe_core::canary::{Canary as Token, CanaryHit, CanaryId};
use hexe_core::findings::Side;
use hexe_core::history::{HistoryId, HistoryRecord, ToolSource};
use hexe_core::http::{HttpMessage, Span};

use ratatui::layout::Rect;
use ratatui::Frame;

pub use self::actions::CanaryCmd;
use super::{AppRequest, Handled, Hint, PaneSet, PaneSpec, RenderCx, ToolCx, ToolId, ToolView};
use crate::action::{Action, MouseAt};
use crate::dialog::{Dialog, DialogId, Questions};
use crate::editor::{Editor, EditorOptions, Overlay, OverlayKind, ViewMode};
use crate::engine::{EngineNotice, RequestId};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::chord::Key;
use crate::keymap::{Context, KeyChord, Mods};
use crate::menu::{Entry, Item, Menu, MenuTarget};
use crate::toast::ToastLevel;
use crate::tools::tab::TabId;

/// What a confirm dialog this tool opened is about.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Ask {
    /// Delete this canary.
    Delete(CanaryId),
}

/// Token-list pane.
pub const LIST: usize = 0;
/// Forms toggle strip.
pub const FORMS: usize = 1;
/// Hits table.
pub const HITS: usize = 2;
/// Hit detail viewer.
pub const DETAIL: usize = 3;

/// Longest label / chain typed into the inline field.
const MAX_FIELD: usize = 80;
/// Message bytes over this are shown cut in the detail viewer.
const VIEW_CAP: usize = 256 * 1024;
/// Most remembered transaction times ([`Canary::seen_at`]).
const MAX_TIMES: usize = 4096;
/// How often the active tab re-queries the matcher for new hits.
const REFRESH: Duration = Duration::from_millis(500);

/// The source filters the hit table cycles through (`t`).
const SOURCES: &[Option<ToolSource>] = &[
    None,
    Some(ToolSource::Proxy),
    Some(ToolSource::Recast),
    Some(ToolSource::Ritual),
    Some(ToolSource::Scanner),
    Some(ToolSource::Apprentice),
];

const LIST_HINTS: &[Hint] = &[
    Hint::new(Action::Canary(CanaryCmd::New), "new"),
    Hint::new(Action::Canary(CanaryCmd::Copy), "copy"),
    Hint::new(Action::Canary(CanaryCmd::ToggleActive), "active"),
];
const FORMS_HINTS: &[Hint] = &[
    Hint::new(Action::Canary(CanaryCmd::FormAll), "all"),
    Hint::new(Action::Canary(CanaryCmd::FormAddChain), "add chain"),
];
const HITS_HINTS: &[Hint] = &[
    Hint::new(Action::Canary(CanaryCmd::HitsSource), "source"),
    Hint::new(Action::Canary(CanaryCmd::HitOpen), "show"),
    super::HINT_PIVOT,
    super::HINT_TO_RECAST,
    Hint::new(Action::Canary(CanaryCmd::FilterClear), "clear"),
];
const DETAIL_HINTS: &[Hint] = &[
    Hint::with_key(
        Action::Canary(CanaryCmd::ViewNext),
        "response",
        "ctrl+shift+.",
    ),
    super::HINT_TO_RECAST,
];

const PANES: &[PaneSpec] = &[
    PaneSpec {
        title: "Canaries",
        context: Context::CanaryList,
        empty: &[
            "No canaries yet",
            "{canary.new} makes one",
            "paste its token anywhere",
        ],
        hints: LIST_HINTS,
    },
    PaneSpec {
        title: "Forms",
        context: Context::CanaryForms,
        empty: &["Select a canary to see its match forms"],
        hints: FORMS_HINTS,
    },
    PaneSpec {
        title: "Hits",
        context: Context::CanaryHits,
        empty: &["No hits yet", "Send a token, watch it surface here"],
        hints: HITS_HINTS,
    },
    PaneSpec {
        title: "Hit detail",
        context: Context::Editor,
        empty: &["No hit selected", "Select a row in Hits"],
        hints: DETAIL_HINTS,
    },
];

/// What the inline one-line field collects.
#[derive(Debug, Clone, PartialEq, Eq)]
enum FieldKind {
    /// A new canary's label.
    New,
    /// Rename the selected canary.
    Rename(CanaryId),
    /// A custom form chain spec for the selected canary.
    AddChain(CanaryId),
}

/// The inline one-line field (label / rename / chain).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Field {
    kind: FieldKind,
    text: String,
}

impl Field {
    /// The dialog's title (UX-03-08 #3).
    fn title(&self) -> &'static str {
        match self.kind {
            FieldKind::New => "New canary",
            FieldKind::Rename(_) => "Rename canary",
            FieldKind::AddChain(_) => "Add form",
        }
    }

    /// The confirm button's word.
    fn verb(&self) -> &'static str {
        match self.kind {
            FieldKind::New => "Create",
            FieldKind::Rename(_) => "Rename",
            FieldKind::AddChain(_) => "Add",
        }
    }

    /// The toast when the dialog is left without confirming.
    fn dropped(&self) -> &'static str {
        match self.kind {
            FieldKind::New => "Not created",
            FieldKind::Rename(_) => "Not renamed",
            FieldKind::AddChain(_) => "No form added",
        }
    }

    fn prompt(&self) -> &'static str {
        match self.kind {
            FieldKind::New => "Label",
            FieldKind::Rename(_) => "New label",
            FieldKind::AddChain(_) => "Form chain (e.g. base64 -> hex)",
        }
    }
}

/// The Canary tool.
pub struct Canary {
    /// The panes and their layout tree (PL1, [`render::layout`]): the
    /// list/forms/hits row over the detail viewer resizes and turns; the
    /// list width and the forms strip stay content-sized (PL4).
    panes: PaneSet,
    /// Cached snapshot of the matcher's canary definitions.
    canaries: Vec<Token>,
    /// Cached snapshot of every recorded hit.
    hits: Vec<CanaryHit>,
    /// Selected token row.
    sel_canary: usize,
    /// Selected hit row (index into the filtered view).
    sel_hit: usize,
    /// Form indices toggled OFF in the live filter (empty = every form shown).
    forms_hidden: HashSet<usize>,
    /// Source filter (index into [`SOURCES`]).
    source: usize,
    /// Which side the detail viewer is asked to show.
    view: Side,
    /// Which side the viewer's bytes are (its title names this one, so the
    /// title and the bytes never disagree while a load is pending).
    shown_side: Side,
    /// The detail viewer.
    detail: Editor,
    /// The transaction currently loaded into the viewer.
    detail_txn: Option<HistoryId>,
    /// That transaction's record, whole (the viewer shows a capped copy of
    /// one side; Send to Recast / Ritual take the full request).
    detail_record: Option<Box<HistoryRecord>>,
    /// When loaded transactions were recorded, by id: the time of a hit a
    /// retroactive sweep found (its own `seen` is unknown), once its record
    /// has been shown. Capped at [`MAX_TIMES`].
    times: std::collections::HashMap<i64, std::time::SystemTime>,
    /// An in-flight detail load.
    detail_req: Option<RequestId>,
    /// The selected hit's transaction, side and span: highlighted while
    /// that transaction's side shows.
    detail_span: Option<(HistoryId, Side, Span)>,
    /// Hit count when the tab was last shown (for the "N new" badge).
    seen_hits: usize,
    /// The inline field, when open.
    field: Option<Field>,
    /// Confirm dialogs this tool opened, awaiting their answers.
    asked: Questions<Ask>,
    /// Next refresh time while active.
    deadline: Option<Instant>,
    /// First token row drawn (UA1, CANARY-01: the lists scroll).
    list_top: usize,
    /// First hit row drawn.
    hits_top: usize,
    /// Token rows that fit, from the last frame (0 before the first).
    list_rows: u16,
    /// Hit rows that fit, from the last frame.
    hits_rows: u16,
    /// The caret was put on a hit before the viewer's geometry was known:
    /// the next frame's layout scrolls it into view (UA2 review).
    reveal: bool,
    /// The selected hit starts past the viewer's [`VIEW_CAP`]: the title
    /// says so (the caret can only sit at the end of the shown part).
    past_cap: bool,
}

impl std::fmt::Debug for Canary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Canary")
            .field("canaries", &self.canaries.len())
            .field("hits", &self.hits.len())
            .field("sel_canary", &self.sel_canary)
            .finish_non_exhaustive()
    }
}

impl Default for Canary {
    fn default() -> Self {
        let detail = Editor::new(HttpMessage::request(Vec::new())).with_options(EditorOptions {
            read_only: true,
            mode: ViewMode::Http,
            // Wrapped, so the caret on a hit deep in a long line never
            // scrolls the start line off to the left (UA2, CANARY-02).
            wrap: true,
            ..EditorOptions::default()
        });
        Self {
            panes: PaneSet::with_layout(PANES, render::layout()),
            canaries: Vec::new(),
            hits: Vec::new(),
            sel_canary: 0,
            sel_hit: 0,
            forms_hidden: HashSet::new(),
            source: 0,
            view: Side::Response,
            shown_side: Side::Response,
            detail,
            detail_txn: None,
            detail_record: None,
            times: std::collections::HashMap::new(),
            detail_req: None,
            detail_span: None,
            seen_hits: 0,
            field: None,
            asked: Questions::default(),
            deadline: None,
            list_top: 0,
            hits_top: 0,
            list_rows: 0,
            hits_rows: 0,
            reveal: false,
            past_cap: false,
        }
    }
}

impl Canary {
    /// The selected canary, if any.
    fn selected(&self) -> Option<&Token> {
        self.canaries.get(self.sel_canary)
    }

    /// The hits shown under the current canary, source and form filters,
    /// newest first.
    fn filtered_hits(&self) -> Vec<&CanaryHit> {
        let canary = self.selected().map(|c| c.id.clone());
        let source = SOURCES.get(self.source).cloned().flatten();
        let mut out: Vec<&CanaryHit> = self
            .hits
            .iter()
            .filter(|h| canary.as_ref().is_none_or(|c| &h.canary == c))
            .filter(|h| source.as_ref().is_none_or(|s| &h.source == s))
            .filter(|h| !self.forms_hidden.contains(&h.form_index))
            .collect();
        // Newest exchange first; within one, its request before its
        // response, then in byte order (UA2, CANARY-04).
        out.sort_by_key(|h| {
            (
                std::cmp::Reverse(h.txn.0),
                h.side == Side::Response,
                h.byte_range.start,
            )
        });
        out
    }

    /// The selected hit under the current filters.
    fn selected_hit(&self) -> Option<&CanaryHit> {
        self.filtered_hits().get(self.sel_hit).copied()
    }

    /// When `hit`'s transaction was recorded, from a record loaded for it.
    fn seen_at(&self, hit: &CanaryHit) -> Option<std::time::SystemTime> {
        self.times.get(&hit.txn.0).copied()
    }

    /// Forgets the loaded transaction (another canary is selected).
    fn clear_detail(&mut self) {
        self.detail_txn = None;
        self.detail_record = None;
        self.detail_span = None;
    }

    /// Pulls fresh snapshots from the matcher and clamps the selections.
    fn refresh(&mut self, cx: &ToolCx) {
        let Some(engine) = cx.engine() else {
            return;
        };
        let matcher = engine.canary();
        self.apply_snapshots(matcher.canaries(), matcher.hits());
    }

    /// Takes fresh snapshots, keeping the selected hit and the scroll.
    fn apply_snapshots(&mut self, canaries: Vec<Token>, hits: Vec<CanaryHit>) {
        let before = self.refresh_key();
        let keep = self.selected_hit().map(hit_identity);
        self.canaries = canaries;
        self.hits = hits;
        self.reselect(keep);
        self.after_refresh(before);
    }

    /// Puts the hit selection back on the hit it was on (UA2 review): new
    /// hits sort in above it (a newer exchange, or a retroactive sweep's
    /// older one), and an index alone would move the row, and so the next
    /// Send to Recast / Ritual, to another exchange than the detail shows.
    fn reselect(&mut self, keep: Option<HitIdentity>) {
        let Some(keep) = keep else { return };
        if let Some(i) = self
            .filtered_hits()
            .iter()
            .position(|h| hit_identity(h) == keep)
        {
            self.sel_hit = i;
        }
    }

    /// What a refresh may change that the scroll follows: both selections
    /// and both list lengths.
    fn refresh_key(&self) -> (usize, usize, usize, usize) {
        (
            self.sel_canary,
            self.sel_hit,
            self.canaries.len(),
            self.hits.len(),
        )
    }

    /// Clamps the selections after new snapshots and follows them only
    /// when something moved: the 500 ms refresh must not undo a wheel
    /// scroll that left the selection off screen (UA1 review).
    fn after_refresh(&mut self, before: (usize, usize, usize, usize)) {
        self.sel_canary = self.sel_canary.min(self.canaries.len().saturating_sub(1));
        let shown = self.filtered_hits().len();
        self.sel_hit = self.sel_hit.min(shown.saturating_sub(1));
        if self.refresh_key() != before {
            self.follow();
        }
    }

    /// Scrolls both lists so their selections are on screen (UA1,
    /// CANARY-01), with the row counts of the last frame.
    fn follow(&mut self) {
        self.list_top = follow_top(self.list_top, self.sel_canary, self.list_rows);
        self.hits_top = follow_top(self.hits_top, self.sel_hit, self.hits_rows);
    }

    /// The wheel over a list: scrolls it by `delta` rows without moving
    /// its selection, clamped so the last row stays at the bottom.
    fn scroll_list(&mut self, pane: usize, delta: i32) {
        let (top, len, rows) = match pane {
            LIST => (&mut self.list_top, self.canaries.len(), self.list_rows),
            HITS => {
                let len = self.filtered_hits().len();
                (&mut self.hits_top, len, self.hits_rows)
            }
            _ => return,
        };
        let max = len.saturating_sub(usize::from(rows.max(1)));
        *top = step(*top, delta, max + 1);
    }

    /// How many hits arrived since the tab was last shown (badge).
    pub fn unseen(&self) -> usize {
        self.hits.len().saturating_sub(self.seen_hits)
    }

    fn arm_refresh(&mut self, cx: &ToolCx) {
        self.deadline = Some(cx.now() + REFRESH);
    }

    /// Moves the list/hits selection by `delta`, clamped.
    fn move_selection(&mut self, delta: i32) {
        match self.panes.focus() {
            LIST => {
                let n = self.canaries.len();
                self.sel_canary = step(self.sel_canary, delta, n);
                // A different canary changes the hit view.
                self.sel_hit = 0;
                self.hits_top = 0;
                self.clear_detail();
            }
            HITS => {
                let n = self.filtered_hits().len();
                self.sel_hit = step(self.sel_hit, delta, n);
            }
            _ => {}
        }
        self.follow();
    }

    /// Runs a canary command.
    fn command(&mut self, cmd: CanaryCmd, cx: &mut ToolCx) -> Handled {
        let keep = self.selected_hit().map(hit_identity);
        match cmd {
            CanaryCmd::Show => return Handled::No,
            CanaryCmd::New => self.open_field(FieldKind::New),
            CanaryCmd::Copy => self.copy_token(cx),
            CanaryCmd::ToggleActive => self.toggle_active(cx),
            CanaryCmd::Rename => {
                if let Some(c) = self.selected() {
                    self.open_field(FieldKind::Rename(c.id.clone()));
                }
            }
            CanaryCmd::Delete => self.ask_delete(cx),
            CanaryCmd::FormToggle(n) => self.toggle_form(usize::from(n).saturating_sub(1)),
            CanaryCmd::FormAll => self.forms_hidden.clear(),
            CanaryCmd::FormAddChain => {
                if let Some(c) = self.selected() {
                    self.open_field(FieldKind::AddChain(c.id.clone()));
                } else {
                    cx.toast("Select a canary first", ToastLevel::Info);
                }
            }
            CanaryCmd::HitsSource => self.source = (self.source + 1) % SOURCES.len(),
            CanaryCmd::HitOpen => self.open_hit(cx),
            CanaryCmd::HitShowInTraffic => self.show_hit_in_traffic(cx),
            CanaryCmd::FilterClear => {
                self.forms_hidden.clear();
                self.source = 0;
            }
            CanaryCmd::ViewNext => self.set_view(Side::Response, cx),
            CanaryCmd::ViewPrev => self.set_view(Side::Request, cx),
        }
        // A filter may have shortened the hit view: keep the selection on
        // its hit when still shown, else on a row, and on screen.
        self.reselect(keep);
        let shown = self.filtered_hits().len();
        self.sel_hit = self.sel_hit.min(shown.saturating_sub(1));
        self.follow();
        Handled::Yes
    }

    fn open_field(&mut self, kind: FieldKind) {
        let text = match &kind {
            FieldKind::Rename(id) => self
                .canaries
                .iter()
                .find(|c| &c.id == id)
                .map_or(String::new(), |c| c.label.clone()),
            _ => String::new(),
        };
        self.field = Some(Field { kind, text });
    }

    fn copy_token(&mut self, cx: &mut ToolCx) {
        if let Some(c) = self.selected() {
            cx.request(AppRequest::Copy {
                text: c.id.to_string(),
                what: "canary token",
            });
        } else {
            cx.toast("No canary selected", ToastLevel::Info);
        }
    }

    fn toggle_active(&mut self, cx: &mut ToolCx) {
        let Some(c) = self.selected() else { return };
        let id = c.id.clone();
        let now = !c.active;
        if let Some(engine) = cx.engine() {
            engine.canary_set_active(&id, now);
        }
        self.refresh(cx);
        let state = if now { "armed" } else { "paused" };
        cx.toast(format!("Canary {state}"), ToastLevel::Info);
    }

    fn ask_delete(&mut self, cx: &mut ToolCx) {
        let Some(c) = self.selected() else { return };
        let id = c.id.clone();
        let dialog = Dialog::destructive(
            ToolId::Canary,
            format!("Delete canary {}?", c.id),
            vec![
                format!("Label: {}", c.label),
                "Its hits are forgotten; the token definition is removed.".into(),
            ],
            ("deletes", "keeps it"),
            "Delete",
            Action::Canary(CanaryCmd::Delete),
        );
        self.asked.ask(&dialog, Ask::Delete(id));
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    fn toggle_form(&mut self, index: usize) {
        if !self.forms_hidden.remove(&index) {
            self.forms_hidden.insert(index);
        }
    }

    /// Shows the request or the response of the loaded exchange (UA2,
    /// CANARY-02): the title and the bytes always name the same side.
    fn set_view(&mut self, side: Side, cx: &mut ToolCx) {
        self.view = side;
        if self.detail_record.is_some() {
            self.show_side();
        } else {
            self.load_detail(cx);
            self.view = side;
        }
    }

    /// `Enter` on a hit: the detail pane takes focus on the side the hit
    /// is in, scrolled to the token, highlighted (UA2, CANARY-03).
    fn open_hit(&mut self, cx: &mut ToolCx) {
        if self.selected_hit().is_none() {
            cx.toast("No hit selected", ToastLevel::Info);
            return;
        }
        self.load_detail(cx);
        self.panes.set_focus(DETAIL);
    }

    /// The selected hit's exchange in Traffic › all, that row selected and
    /// opened on the hit's side with the token marked (UA2, CANARY-03). A
    /// hit past the viewer's [`VIEW_CAP`] is shown unmarked.
    fn show_hit_in_traffic(&mut self, cx: &mut ToolCx) {
        let Some(hit) = self.selected_hit() else {
            cx.toast("No hit selected", ToastLevel::Info);
            return;
        };
        let range = hit.byte_range.start as usize..hit.byte_range.end as usize;
        let mark = (range.start < range.end && range.end <= VIEW_CAP).then_some((hit.side, range));
        cx.request(AppRequest::ShowInTraffic {
            id: HistoryId(hit.txn.0),
            filter: None,
            mark,
        });
    }

    /// Shows the selected hit: its side, its transaction (loaded off the
    /// UI thread unless it already is), the token highlighted.
    fn load_detail(&mut self, cx: &mut ToolCx) {
        let Some(hit) = self.selected_hit() else {
            return;
        };
        let id = HistoryId(hit.txn.0);
        let side = hit.side;
        let span = Span::new(hit.byte_range.start as usize, hit.byte_range.end as usize);
        self.detail_span = Some((id, side, span));
        self.view = side;
        if self.detail_txn == Some(id) && self.detail_record.is_some() {
            // A late answer for another row must not replace this one.
            self.detail_req = None;
            self.show_side();
            return;
        }
        if let Some(engine) = cx.engine() {
            self.detail_req = Some(engine.load_history(id));
        }
    }

    /// The selected hit's loaded record, once it has loaded.
    fn hit_record(&self) -> Option<&HistoryRecord> {
        let hit = self.selected_hit()?;
        self.detail_record
            .as_deref()
            .filter(|_| self.detail_txn == Some(HistoryId(hit.txn.0)))
    }

    /// Puts the loaded record's [`Self::view`] side in the viewer, with the
    /// hit highlighted and the caret on it when the hit is on that side.
    fn show_side(&mut self) {
        let Some(record) = &self.detail_record else {
            return;
        };
        let msg = match self.view {
            Side::Request => record.request.clone(),
            Side::Response => record
                .response
                .clone()
                .unwrap_or_else(|| HttpMessage::response(Vec::new())),
        };
        self.detail.set_message(cut(&msg));
        self.shown_side = self.view;
        self.past_cap = false;
        match self.detail_span {
            Some((id, side, span)) if side == self.view && self.detail_txn == Some(id) => {
                self.past_cap = span.start >= VIEW_CAP && msg.len() > VIEW_CAP;
                self.detail.set_overlays(vec![Overlay {
                    span,
                    kind: OverlayKind::Match,
                }]);
                self.detail.set_cursor(span.start);
                // The pane's height may be unknown or changed since the
                // last frame: scroll again once it is drawn.
                self.reveal = true;
            }
            _ => self.detail.set_overlays(Vec::new()),
        }
    }

    /// Send to Recast / Ritual from a hit row or the detail pane (UA2,
    /// CANARY-03): the hit's request, preloaded, never sent (rule 9); Ritual
    /// gets the token as its payload position when the hit is in the
    /// request.
    fn send_hit(&mut self, action: &Action, cx: &mut ToolCx) {
        let Some(hit) = self.selected_hit() else {
            cx.toast("Select a hit first", ToastLevel::Info);
            return;
        };
        let id = HistoryId(hit.txn.0);
        let position = (hit.side == Side::Request)
            .then_some(hit.byte_range.start as usize..hit.byte_range.end as usize);
        let record = self
            .detail_record
            .as_deref()
            .filter(|_| self.detail_txn == Some(id));
        let Some(record) = record else {
            self.load_detail(cx);
            cx.toast("Request still loading · try again", ToastLevel::Info);
            return;
        };
        let s = &record.summary;
        let target = hexe_core::net::Target::new(s.scheme, s.host.clone(), s.port);
        let request = record.request.clone();
        if *action == Action::SendToRitual {
            let positions = position
                .filter(|r| r.start < r.end && r.end <= request.len())
                .into_iter()
                .collect();
            cx.request(AppRequest::SendToRitual {
                request,
                target,
                positions,
            });
        } else {
            cx.request(AppRequest::SendToRecast { request, target });
        }
    }

    /// Handles the inline field; returns `None` to let the action through.
    fn field_action(&mut self, action: &Action, cx: &mut ToolCx) -> Option<Handled> {
        let field = self.field.as_mut()?;
        match action {
            Action::Cancel => {
                self.field = None;
            }
            Action::Confirm => self.submit_field(cx),
            Action::Key(KeyChord { mods, key }) if *mods == Mods::NONE && *key == Key::Enter => {
                self.submit_field(cx);
            }
            Action::Key(KeyChord {
                mods,
                key: Key::Backspace,
            }) if *mods == Mods::NONE => {
                field.text.pop();
            }
            Action::Key(chord) => {
                if let Some(c) = chord.text() {
                    if field.text.chars().count() < MAX_FIELD && !c.is_control() {
                        field.text.push(c);
                    }
                }
            }
            Action::Paste(t) => {
                for c in t.chars().filter(|c| !c.is_control()) {
                    if field.text.chars().count() >= MAX_FIELD {
                        break;
                    }
                    field.text.push(c);
                }
            }
            // A click inside the dialog (not on its buttons) keeps it.
            Action::Click(at) | Action::DoubleClick(at)
                if matches!(at.target, Some(crate::hit::HitTarget::Overlay)) => {}
            // UX-03-08 #3: leaving by Tab or a click outside cancels visibly.
            Action::FocusNext | Action::FocusPrev | Action::Click(_) => {
                let why = field.dropped();
                self.field = None;
                cx.toast(why, ToastLevel::Info);
                return None;
            }
            _ => return None,
        }
        Some(Handled::Yes)
    }

    fn submit_field(&mut self, cx: &mut ToolCx) {
        let Some(field) = self.field.take() else {
            return;
        };
        let text = field.text.trim().to_owned();
        match field.kind {
            FieldKind::New => {
                let label = if text.is_empty() { "probe" } else { &text };
                if let Some(engine) = cx.engine() {
                    match engine.canary_create(label) {
                        Ok(canary) => {
                            cx.request(AppRequest::Copy {
                                text: canary.id.to_string(),
                                what: "canary token",
                            });
                            self.refresh(cx);
                            // Select the new one (appended last).
                            self.sel_canary = self.canaries.len().saturating_sub(1);
                            self.follow();
                        }
                        Err(e) => cx.toast(format!("Canary not created · {e}"), ToastLevel::Warn),
                    }
                }
            }
            FieldKind::Rename(id) => {
                if !text.is_empty() {
                    if let Some(engine) = cx.engine() {
                        engine.canary_rename(&id, &text);
                    }
                    self.refresh(cx);
                }
            }
            FieldKind::AddChain(id) => match hexe_core::canary::resolve_spec(&text) {
                Some(forms) if !forms.is_empty() => {
                    // A single-chain spec resolves to one form; `defaults`
                    // resolves to the preset (add each).
                    if let Some(engine) = cx.engine() {
                        for form in forms {
                            engine.canary_add_form(&id, form);
                        }
                    }
                    self.refresh(cx);
                    cx.toast("Form added · sweeping history", ToastLevel::Info);
                }
                _ => cx.toast("Unrecognised form chain", ToastLevel::Warn),
            },
        }
    }

    /// The forms toggle chips (label, form index, on) for the selected canary.
    fn form_chips(&self) -> Vec<(String, usize, bool)> {
        self.selected().map_or_else(Vec::new, |c| {
            c.forms
                .iter()
                .enumerate()
                .map(|(i, f)| (f.label.clone(), i, !self.forms_hidden.contains(&i)))
                .collect()
        })
    }

    fn row_click(&mut self, pane: usize, row: u64, cx: &mut ToolCx) {
        self.panes.set_focus(pane);
        let row = usize::try_from(row).unwrap_or(0);
        match pane {
            LIST => {
                if row < self.canaries.len() {
                    self.sel_canary = row;
                    self.sel_hit = 0;
                    self.hits_top = 0;
                    self.clear_detail();
                }
            }
            HITS if row < self.filtered_hits().len() => {
                self.sel_hit = row;
                self.load_detail(cx);
            }
            _ => {}
        }
        self.follow();
    }
}

/// The first row to draw so `sel` shows in a window of `rows` rows that
/// started at `top`, moved as little as possible (`rows == 0`, before the
/// first frame, only follows a selection above `top`).
fn follow_top(top: usize, sel: usize, rows: u16) -> usize {
    let rows = usize::from(rows);
    if sel < top {
        sel
    } else if rows > 0 && sel >= top + rows {
        sel + 1 - rows
    } else {
        top
    }
}

/// Clamped index step over `len` items.
fn step(current: usize, delta: i32, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let max = len - 1;
    let next = i64::from(i32::try_from(current).unwrap_or(i32::MAX)) + i64::from(delta);
    next.clamp(0, max as i64) as usize
}

/// What the app knows about the Canary tab: its title, keymap context,
/// `[layout.canary]` key, lens placements and menu rows
/// (`docs/arch/tabs-and-views.md` section 6.3).
pub static DESCRIPTOR: crate::tools::descriptor::TabDescriptor = {
    use crate::action::Action;
    use crate::action::CanaryCmd;
    use crate::action::Category;
    use crate::keymap::Context;
    use crate::shell::lens::Lens;
    use crate::shell::lens::LensView;
    use crate::tools::descriptor::{Count, GoList, LensPlacement, PaletteEntry, TabDescriptor};
    use std::borrow::Cow;

    const LENS: &[LensPlacement] = &[LensPlacement::view(
        Lens::Signals,
        LensView::Canary,
        "canary",
        Action::Canary(CanaryCmd::Show),
    )];
    const PALETTE: &[PaletteEntry] = &[PaletteEntry::counted(
        GoList::Tabs,
        7,
        "Canary",
        Action::Canary(CanaryCmd::Show),
        Count::Tool,
    )];
    TabDescriptor {
        title: Cow::Borrowed("Canary"),
        keymap_context: Some(Context::Canary),
        layout_key: Cow::Borrowed("canary"),
        category: Some(Category::Canary),
        settings_section: None,
        lens: Cow::Borrowed(LENS),
        bench: false,
        palette: Cow::Borrowed(PALETTE),
    }
};

impl ToolView for Canary {
    fn id(&self) -> ToolId {
        ToolId::Canary
    }

    fn tool_context(&self) -> Option<Context> {
        DESCRIPTOR.keymap_context
    }

    fn panes(&self) -> &PaneSet {
        &self.panes
    }

    fn panes_mut(&mut self) -> &mut PaneSet {
        &mut self.panes
    }

    fn pane_rects(&self, area: Rect) -> Vec<Rect> {
        render::pane_rects(self, area, crate::shell::Shell::Classic)
    }

    crate::tools::resizable_self!();
    crate::tools::lens_data_self!();
    crate::tools::lifecycle_self!();
    crate::tools::modal_self!();
    crate::tools::sources_self!();

    fn pane_chain(&self, pane: usize) -> Vec<Context> {
        use Context::*;
        // QA-2407: while the label/rename/chain field is open, letters are
        // text (`mymark` lost its `y` and `k` to the list's bindings).
        if self.field.is_some() {
            return vec![TextInput, Canary];
        }
        pane_keys(pane)
    }

    #[cfg(test)]
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn on_layout(&mut self, hits: &HitMap, index: TabId) -> bool {
        let (mut list, mut hit_rows) = (0, 0);
        let mut revealed = false;
        for (slot, note) in hits.notes_for(index) {
            match (slot, note) {
                (render::SLOT_LIST, LayoutNote::Area(r)) => list = r.height,
                (render::SLOT_HITS, LayoutNote::Area(r)) => hit_rows = r.height,
                (render::SLOT_DETAIL, LayoutNote::Editor(view)) => {
                    let moved = view.area != self.detail.view().area;
                    self.detail.set_view(view);
                    // The caret on a hit is scrolled into view against the
                    // drawn pane (UA2 review: a response-side hit stayed
                    // below the shown lines).
                    if std::mem::take(&mut self.reveal) || moved {
                        let at = self.detail.cursor();
                        let sel = self.detail.selection();
                        if sel.is_none() {
                            self.detail.set_cursor(at);
                            revealed = true;
                        }
                    }
                }
                _ => {}
            }
        }
        if (list, hit_rows) == (self.list_rows, self.hits_rows) {
            return revealed;
        }
        self.list_rows = list;
        self.hits_rows = hit_rows;
        let before = (self.list_top, self.hits_top);
        self.follow();
        revealed || before != (self.list_top, self.hits_top)
    }

    fn scroll_pane(&mut self, pane: usize, delta: i32, _wheel: &Action, _cx: &mut ToolCx) {
        match pane {
            LIST | HITS => self.scroll_list(pane, delta),
            _ => self.panes.scroll_by(pane, delta),
        }
    }

    fn on_engine(&mut self, notice: &EngineNotice, _cx: &mut ToolCx) {
        if let EngineNotice::HistoryRecord { request, result } = notice {
            if self.detail_req == Some(*request) {
                self.detail_req = None;
                if let Ok(Some(record)) = result {
                    self.detail_txn = Some(record.summary.id);
                    if self.times.len() >= MAX_TIMES {
                        self.times.clear();
                    }
                    self.times
                        .insert(record.summary.id.0, record.summary.started);
                    self.detail_record = Some(record.clone());
                    self.show_side();
                }
            }
        }
    }

    fn point_at(&mut self, at: &MouseAt, cx: &mut ToolCx) {
        if let Some(HitTarget::Row { pane, row, .. }) = &at.target {
            self.row_click(*pane, *row, cx);
        }
    }

    fn context_menu(&self, at: &MenuTarget) -> Option<Menu> {
        let focus = match at {
            MenuTarget::Keyboard => self.panes.focus(),
            MenuTarget::Pointer(p) => p
                .target
                .as_ref()
                .and_then(HitTarget::pane)
                .map(|(_, p)| p)?,
        };
        let mut actions: Vec<Action> = Vec::new();
        match focus {
            LIST => {
                actions.push(Action::Canary(CanaryCmd::New));
                if self.selected().is_some() {
                    actions.push(Action::Canary(CanaryCmd::Copy));
                    actions.push(Action::Canary(CanaryCmd::ToggleActive));
                    actions.push(Action::Canary(CanaryCmd::Rename));
                    actions.push(Action::Canary(CanaryCmd::Delete));
                }
            }
            FORMS => {
                actions.push(Action::Canary(CanaryCmd::FormAll));
                actions.push(Action::Canary(CanaryCmd::FormAddChain));
            }
            HITS => {
                actions.push(Action::Canary(CanaryCmd::HitOpen));
                if self.selected_hit().is_some() {
                    actions.push(Action::Canary(CanaryCmd::HitShowInTraffic));
                }
                actions.push(Action::Canary(CanaryCmd::HitsSource));
                actions.push(Action::Canary(CanaryCmd::FilterClear));
            }
            _ => {
                if self.selected_hit().is_some() {
                    actions.push(Action::Canary(CanaryCmd::HitShowInTraffic));
                }
                actions.push(Action::Canary(CanaryCmd::ViewPrev));
                actions.push(Action::Canary(CanaryCmd::ViewNext));
            }
        }
        if actions.is_empty() {
            return None;
        }
        // A hit row and the detail pane lead with Send to Recast / Ritual
        // while a hit is selected; the app puts the hit's pivots above
        // them (UA2, CANARY-03).
        let mut entries: Vec<Entry> = Vec::new();
        if matches!(focus, HITS | DETAIL) && self.selected_hit().is_some() {
            entries.extend(crate::menu::send_entries(None));
            // Comparer after Recast / Ritual, as in Traffic (UA2 review):
            // offered here, its pivot row is not listed above.
            let record = self.hit_record();
            let request = record.is_none().then_some("loading");
            let response = request.or(record
                .is_some_and(|r| r.response.is_none())
                .then_some("no response"));
            entries.extend(crate::menu::comparer_row_entries(request, response));
            entries.push(Entry::Separator);
        }
        entries.extend(actions.into_iter().map(|a| Entry::Item(Item::new(a))));
        Some(Menu::new(entries))
    }

    fn handle(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        if self.field.is_some() {
            if let Some(h) = self.field_action(action, cx) {
                return h;
            }
        }
        match action {
            Action::SendToRecast | Action::SendToRitual
                if matches!(self.panes.focus(), HITS | DETAIL) =>
            {
                self.send_hit(action, cx);
                return Handled::Yes;
            }
            Action::FocusNext => {
                self.panes.focus_next();
                return Handled::Yes;
            }
            Action::FocusPrev => {
                self.panes.focus_prev();
                return Handled::Yes;
            }
            Action::ScrollUp => {
                self.move_selection(-1);
                if self.panes.focus() == HITS {
                    self.load_detail(cx);
                }
                return Handled::Yes;
            }
            Action::ScrollDown => {
                self.move_selection(1);
                if self.panes.focus() == HITS {
                    self.load_detail(cx);
                }
                return Handled::Yes;
            }
            Action::PageUp => {
                self.move_selection(-super::PAGE_LINES);
                if self.panes.focus() == HITS {
                    self.load_detail(cx);
                }
                return Handled::Yes;
            }
            Action::PageDown => {
                self.move_selection(super::PAGE_LINES);
                if self.panes.focus() == HITS {
                    self.load_detail(cx);
                }
                return Handled::Yes;
            }
            Action::Confirm if self.panes.focus() == HITS => {
                self.open_hit(cx);
                return Handled::Yes;
            }
            Action::Click(at) | Action::DoubleClick(at) => {
                if let Some(HitTarget::Row { pane, row, .. }) = &at.target {
                    self.row_click(*pane, *row, cx);
                    return Handled::Yes;
                }
            }
            Action::Canary(cmd) => return self.command(*cmd, cx),
            _ => {}
        }
        super::handle_pane_navigation(self.panes_mut(), action)
    }

    fn render(
        &self,
        index: TabId,
        area: Rect,
        frame: &mut Frame,
        hits: &mut HitMap,
        cx: &RenderCx,
    ) {
        render::render(self, index, area, frame, hits, cx);
    }
}

impl crate::tools::Sources for Canary {
    fn finding_source(&self) -> Result<super::findings::source::FindingSource, &'static str> {
        // A hit's exchange can be recorded as a finding like a Traffic row
        // (UA2, CANARY-03), once its record has loaded.
        let hit = self
            .selected_hit()
            .filter(|_| matches!(self.panes.focus(), HITS | DETAIL))
            .ok_or(super::findings::source::NO_SOURCE)?;
        let record = self
            .detail_record
            .as_deref()
            .filter(|_| self.detail_txn == Some(HistoryId(hit.txn.0)))
            .ok_or("loading")?;
        Ok(super::findings::source::from_history(
            &record.summary,
            Some(record),
            None,
            "Canary",
        ))
    }

    fn compare_source(&self, part: super::ComparePart) -> Option<super::CompareSource> {
        if !matches!(self.panes.focus(), HITS | DETAIL) {
            return None;
        }
        let record = self.hit_record()?;
        let id = record.summary.id;
        let (bytes, what) = match part {
            super::ComparePart::Request => (record.request.clone(), "request"),
            super::ComparePart::Response => (record.response.clone()?, "response"),
        };
        Some(super::CompareSource {
            bytes,
            label: format!("Canary {id} · {what}"),
            // The hit's exchange, so the Comparer item leads back to it.
            origin: Some(super::CompareOrigin {
                id,
                source: Some(record.summary.source.clone()),
            }),
            pasted: false,
        })
    }

    fn graph_node(&self) -> Option<hexe_core::graph::view::EntityRef> {
        // A hit stands on the transaction that carried it (UA2, CANARY-03),
        // from its row and from the detail pane showing it.
        if !matches!(self.panes.focus(), HITS | DETAIL) {
            return None;
        }
        self.selected_hit().map(|h| {
            hexe_core::graph::view::EntityRef::Node(hexe_core::graph::NodeId::Request(HistoryId(
                h.txn.0,
            )))
        })
    }
}

impl crate::tools::Modal for Canary {
    fn modal_open(&self) -> bool {
        self.field.is_some()
    }

    fn on_dialog(&mut self, id: DialogId, confirmed: bool, cx: &mut ToolCx) {
        if let Some(Ask::Delete(token)) = self.asked.answer(id) {
            if confirmed {
                if let Some(engine) = cx.engine() {
                    engine.canary_remove(&token);
                }
                self.refresh(cx);
            }
        }
    }
}

impl crate::tools::Lifecycle for Canary {
    fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    fn on_tick(&mut self, now: Instant, cx: &mut ToolCx) {
        self.refresh(cx);
        self.deadline = Some(now + REFRESH);
    }

    fn on_show(&mut self, cx: &mut ToolCx) {
        self.refresh(cx);
        self.seen_hits = self.hits.len();
        self.arm_refresh(cx);
    }

    fn on_attach(&mut self, cx: &mut ToolCx) {
        self.refresh(cx);
    }

    fn on_hide(&mut self, _cx: &mut ToolCx) {
        self.deadline = None;
    }
}

impl crate::tools::LensData for Canary {
    fn menu_count(&self) -> Option<u64> {
        u64::try_from(self.canaries.len()).ok()
    }

    fn context_line<'a>(&'a self, _cx: &RenderCx) -> crate::shell::context_line::ContextLine<'a> {
        use crate::shell::context_line::{ContextLine, Count};
        use crate::shell::lens::{Lens, LensView};
        let mut line = ContextLine::lens(Lens::Signals, Some(LensView::Canary));
        line.count = Some(Count::of(self.canaries.len() as u64, "canaries"));
        line
    }
}

impl crate::tools::Resizable for Canary {
    fn split_panes(&self) -> &crate::tools::PaneSet {
        ToolView::panes(self)
    }

    fn split_panes_mut(&mut self) -> &mut crate::tools::PaneSet {
        ToolView::panes_mut(self)
    }

    // Resizable split panes: the layout tree's (boundary 0, the top row
    // over detail). Persisted `[top %]`.
    fn toggle_split_at(&mut self, boundary: usize) {
        let _ = self.panes.layout_mut().turn(boundary);
    }
}

/// `pane`'s own contexts, field or not: what its empty-state text names
/// keys from (UA2 review: with the label field open the chain is text
/// entry, and `{canary.new}` read `(unbound)` though `n` works once the
/// field closes).
pub(super) fn pane_keys(pane: usize) -> Vec<Context> {
    use Context::*;
    match pane {
        LIST => vec![List, CanaryList, Canary],
        FORMS => vec![CanaryForms, Canary],
        HITS => vec![List, CanaryHits, Canary],
        _ => vec![Editor, Canary],
    }
}

/// What names one hit across snapshots (the core's dedupe key).
type HitIdentity = (CanaryId, i64, Side, u32, usize);

/// `hit`'s [`HitIdentity`].
fn hit_identity(hit: &CanaryHit) -> HitIdentity {
    (
        hit.canary.clone(),
        hit.txn.0,
        hit.side,
        hit.byte_range.start,
        hit.form_index,
    )
}

/// Caps a message to [`VIEW_CAP`] bytes for the viewer.
fn cut(msg: &HttpMessage) -> HttpMessage {
    let bytes = msg.as_bytes();
    if bytes.len() <= VIEW_CAP {
        msg.clone()
    } else {
        HttpMessage::new(msg.kind(), bytes[..VIEW_CAP].to_vec())
    }
}
