//! The Render view of a response pane (R2, `docs/ux/render.md`): the
//! **Raw | Render** chip pair, the per-pane render state and its drawing.
//!
//! A [`RenderPane`] sits next to a read-only response editor (Proxy ›
//! HTTP history, Recast, Oracle). Its host tells it which response
//! is shown ([`RenderPane::set_subject`], the full message, never the
//! editor's 256 KiB cut) and routes [`RenderCmd`]s and engine notices to
//! it. While the Render chip is on, it asks the engine to render
//! ([`EngineHandle::render`](crate::engine::EngineHandle::render)) and
//! draws the state: a spinner while `Pending`, the output when `Ready`, a
//! one-line notice when `Failed` or when the result came with notes
//! (fallback, decode cut, Content-Type mismatch). Nothing is rendered on
//! the UI thread; drawing reads only the cached result.
//!
//! The quick switch ([`RenderCmd::Cycle`], `render.cycle`) picks the next
//! renderer available for the shown category, for this response only (not
//! persisted). "Save renderer as default for <category>"
//! ([`RenderCmd::SaveDefault`]) writes the renderer shown into
//! `config.toml`; the config reload then reaches every pane
//! ([`RenderPane::configure`]).

pub mod draw;
pub mod graphics;
pub mod image;
pub mod select;

use std::sync::atomic::{AtomicU16, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hexe_core::http::HttpMessage;
use hexe_core::render::{
    classify, Category, Choice, Choices, RenderFailure, RenderOutput, RenderRequest, Rendered,
    TextLine, TextStyle,
};

use ratatui::layout::Rect;

use crate::action::Action;
use crate::engine::{EngineNotice, RequestId};
use crate::toast::ToastLevel;
use crate::tools::{AppRequest, ToolCx};

/// Spinner frames, advanced every [`SPIN`].
pub const SPINNER: [char; 8] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧'];

/// Spinner frame interval.
pub const SPIN: Duration = Duration::from_millis(120);

/// Pause after the pane width changes before reflowing text (HTML text,
/// R4) is laid out again for the new width.
pub const REFIT_AFTER: Duration = Duration::from_millis(300);

/// Columns one pan step moves a page wider than the pane (run 5, R5-1):
/// Left / Right, [`RenderCmd::PanLeft`] / [`RenderCmd::PanRight`], one
/// notch of a horizontal wheel or Shift+wheel.
pub const PAN_COLS: u16 = 8;

/// The toast of a pan command with nothing to pan (R5-1).
pub const NOTHING_TO_PAN: &str = "Nothing to pan · the page fits the pane";

/// A renderer the quick switch can pick: `(id, name)`.
type Alternative = (&'static str, &'static str);

/// A Render view command (palette, keys, chips).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RenderCmd {
    /// Show the raw response (the editor).
    ShowRaw,
    /// Show the rendered response.
    ShowRender,
    /// Switch between Raw and Render.
    Toggle,
    /// The next renderer for this response (quick switch, not saved).
    Cycle,
    /// Save the renderer shown as the default for `Category`.
    SaveDefault(Category),
    /// The other image backend, this session (R3; app level).
    NextImageBackend,
    /// The next image protocol, this session (R3; app level).
    NextImageProtocol,
    /// Write this session's image backend and protocol to `config.toml`.
    SaveImageDefaults,
    /// HTML text: scroll to link `n`'s target in the link list (menu;
    /// never follows it).
    GoToLink(u32),
    /// HTML text: copy link `n`'s target as shown (menu).
    CopyLink(u32),
    /// A page wider than the pane: pan left [`PAN_COLS`] columns (run 5,
    /// R5-1).
    PanLeft,
    /// A page wider than the pane: pan right [`PAN_COLS`] columns.
    PanRight,
    /// A page wider than the pane: pan to its left edge.
    PanStart,
    /// A page wider than the pane: pan to its right edge.
    PanEnd,
}

impl RenderCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<RenderCmd> {
        let mut v = vec![
            RenderCmd::Toggle,
            RenderCmd::ShowRaw,
            RenderCmd::ShowRender,
            RenderCmd::Cycle,
            RenderCmd::PanLeft,
            RenderCmd::PanRight,
            RenderCmd::PanStart,
            RenderCmd::PanEnd,
        ];
        v.extend(Category::CONFIGURABLE.map(RenderCmd::SaveDefault));
        v.extend([
            RenderCmd::NextImageBackend,
            RenderCmd::NextImageProtocol,
            RenderCmd::SaveImageDefaults,
        ]);
        v
    }

    /// True for the commands the app runs itself (image settings), not a
    /// response pane.
    pub fn is_app_level(self) -> bool {
        matches!(
            self,
            RenderCmd::NextImageBackend
                | RenderCmd::NextImageProtocol
                | RenderCmd::SaveImageDefaults
        )
    }

    /// Keymap id and palette title.
    pub fn meta(self) -> (&'static str, &'static str) {
        match self {
            RenderCmd::ShowRaw => ("render.raw", "Show raw response"),
            RenderCmd::ShowRender => ("render.show", "Show rendered response"),
            RenderCmd::Toggle => ("render.toggle", "Toggle Raw | Render"),
            RenderCmd::Cycle => ("render.cycle", "Cycle renderer (this response)"),
            RenderCmd::GoToLink(_) => ("render.go_to_link", "Go to link target"),
            RenderCmd::CopyLink(_) => ("render.copy_link", "Copy link target"),
            RenderCmd::PanLeft => ("render.pan_left", "Pan the page left"),
            RenderCmd::PanRight => ("render.pan_right", "Pan the page right"),
            RenderCmd::PanStart => ("render.pan_start", "Pan to the page's left edge"),
            RenderCmd::PanEnd => ("render.pan_end", "Pan to the page's right edge"),
            RenderCmd::NextImageBackend => (
                "render.image_backend",
                "Next render image backend (this session)",
            ),
            RenderCmd::NextImageProtocol => (
                "render.image_protocol",
                "Next render image protocol (this session)",
            ),
            RenderCmd::SaveImageDefaults => (
                "render.save_image_defaults",
                "Save render image backend and protocol as default",
            ),
            RenderCmd::SaveDefault(c) => match c {
                Category::RasterImage => (
                    "render.save_default.image",
                    "Save renderer as default for images",
                ),
                Category::Svg => (
                    "render.save_default.svg",
                    "Save renderer as default for SVG",
                ),
                Category::Html => (
                    "render.save_default.html",
                    "Save renderer as default for HTML",
                ),
                Category::Pdf => (
                    "render.save_default.pdf",
                    "Save renderer as default for PDF",
                ),
                Category::Other => ("render.save_default", "Save renderer as default"),
            },
        }
    }
}

/// Which side of the chip pair is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum View {
    /// The response editor.
    #[default]
    Raw,
    /// The rendered response.
    Render,
}

/// Where a render stands.
#[derive(Debug, Clone, Default)]
pub enum State {
    /// Nothing asked yet (or the settings changed).
    #[default]
    Idle,
    /// Asked; waiting for [`EngineNotice::Rendered`].
    Pending {
        /// The request.
        request: RequestId,
        /// When it was asked (the spinner starts after a beat).
        since: Instant,
    },
    /// Rendered.
    Ready(Arc<Rendered>),
    /// Not rendered, and why.
    Failed(RenderFailure),
}

/// The response being shown, as identity plus the full message.
#[derive(Debug, Clone)]
struct Subject {
    message: HttpMessage,
    /// The URL it answered, when the tool knows it (the base of the page's
    /// relative URLs; `hexe_core::render::document_url`).
    url: Option<String>,
}

impl Subject {
    /// Same buffer (cloning an `HttpMessage` shares its bytes, so a
    /// re-shown response keeps its render; new bytes render anew, and the
    /// engine's digest cache still serves identical ones).
    fn same(&self, other: &HttpMessage) -> bool {
        let (a, b) = (self.message.raw(), other.raw());
        a.as_ptr() == b.as_ptr() && a.len() == b.len()
    }
}

/// One response pane's Render view. See the [module docs](self).
///
/// Scrolling is by wrapped row: the position is a line of the output
/// (notices first, [`note_lines`]) and a row within it, so a minified page
/// on one 16 KiB line can be read to its end. The rows a line wraps to
/// depend on the pane width, which drawing reports back through `cols`
/// (layout feedback, like the hit map; no other state changes in draw).
#[derive(Debug, Default)]
pub struct RenderPane {
    view: View,
    disabled: bool,
    subject: Option<Subject>,
    quick: Option<String>,
    state: State,
    scroll: usize,
    scroll_row: usize,
    cols: AtomicU16,
    /// The text area of the last frame (E6 selection; layout feedback
    /// like `cols`, packed `x, y, width, height`; empty: no text shown).
    text_area: AtomicU64,
    /// The text selection (E6).
    sel: select::TextSelection,
    spinner: usize,
    /// R4 reflow: a render of the shown response for the pane's new width,
    /// asked while the old layout stays on screen.
    refresh: Option<RequestId>,
    /// R4 reflow: the width seen and when, while waiting
    /// [`REFIT_AFTER`] for the pane to settle.
    refit: Option<(u16, Instant)>,
    /// R4 reflow: a width whose refresh failed (not asked again).
    no_refit: Option<u16>,
    /// The width (cells) the shown request asked for (0: unknown then).
    asked_width: u16,
    /// When the shown result was asked for (a past instant: the first
    /// reflow check runs at once).
    ready_at: Option<Instant>,
    /// R5: the first row of a page screenshot shown.
    page_top: u32,
    /// R5: how far the shown page can scroll, rows (layout feedback from
    /// the last frame, like `cols`).
    page_max: AtomicU32,
    /// Run 5, R5-1: the first column of a page wider than the pane shown
    /// (it pans).
    page_left: u32,
    /// R5-1: how far the shown page can pan right, columns (layout
    /// feedback from the last frame, like `page_max`).
    page_left_max: AtomicU32,
    /// R5 (MUST#2): the hard render timeout in effect (`[render.chromium]
    /// timeout_secs`), shown while pending; `ZERO` before the first
    /// [`RenderPane::configure`] means the 10 s default.
    timeout: Duration,
    /// R5: the renderer a pending render will use, when known (the
    /// quick-switch pick, or the renderer that last drew this response);
    /// shown as `Rendering with Chromium…`.
    pending_name: Option<String>,
    /// R5: whole seconds the current render has been pending, updated on
    /// tick (drawing has no clock, so it reads this).
    pending_secs: u64,
    /// R5: the renderer that last drew this response (reused to name a
    /// re-render's pending state).
    last_renderer: Option<String>,
    /// The pinned renderers (`[render.renderer]`), kept so a fresh render
    /// of a pinned category can name it in the pending label (QA-620);
    /// `configure` refreshes it. `auto` everywhere by default.
    pinned: Choices,
    /// The picture encoding drawn last for this response (audit D7; layout
    /// feedback from drawing, like `cols`): shown, scaled, while the next
    /// size or a re-render is not ready, so a resize does not blink.
    last_picture: std::sync::Mutex<Option<image::LastPicture>>,
    /// Scrolling asked for while the render was pending (renderer audit
    /// run 5, R5-4): applied when the result lands.
    early: Option<EarlyScroll>,
}

/// Scroll keys pressed before a render landed (R5-4): from the bottom
/// (`End`) or from where the pane was, then `by` rows.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct EarlyScroll {
    bottom: bool,
    by: i64,
}

/// The notices of `r` as the first lines of its output (UX R2 request 2):
/// `⚠` warnings about the response, then muted notes about the build.
pub fn note_lines(r: &Rendered) -> Vec<TextLine> {
    let warn = r.notes.iter().map(|n| (format!("⚠ {n}"), TextStyle::Warn));
    let build = r.build_notes.iter().map(|n| (n.clone(), TextStyle::Muted));
    warn.chain(build)
        .map(|(text, style)| {
            let mut l = TextLine::default();
            l.push(&text, style);
            l
        })
        .collect()
}

/// Lines of `r`'s scrolled output: notices, then text lines.
pub(crate) fn line_count(r: &Rendered) -> usize {
    let text = match &r.output {
        RenderOutput::Text(t) => t.lines.len(),
        RenderOutput::Pixels(_) => 0,
    };
    r.notes.len() + r.build_notes.len() + text
}

/// The furthest a text render scrolls at `cols` × `rows`: the line and the
/// row within it that put the last row on the pane's last row (`(0, 0)`
/// when everything fits). Walks back from the end, so it lays out no more
/// lines than fit (A3).
pub(crate) fn end_of(r: &Rendered, cols: u16, rows: u16) -> (usize, usize) {
    let mut need = usize::from(rows.max(1));
    let mut i = line_count(r);
    while i > 0 {
        i -= 1;
        let tabular = line_tabular(r, i);
        let n = with_line(r, i, |l| draw::line_rows(l, cols, tabular))
            .unwrap_or(1)
            .max(1);
        if n >= need {
            return (i, n - need);
        }
        need -= n;
    }
    (0, 0)
}

/// True when output line `i` of `r` is a fixed-width row that must not wrap
/// (a hex dump body line; QA-141). The notices above the body always wrap.
pub(crate) fn line_tabular(r: &Rendered, i: usize) -> bool {
    let notes = r.notes.len() + r.build_notes.len();
    i >= notes && matches!(&r.output, RenderOutput::Text(t) if t.tabular)
}

/// Calls `f` with line `i` of `r`'s scrolled output.
fn with_line<T>(r: &Rendered, i: usize, f: impl FnOnce(&TextLine) -> T) -> Option<T> {
    let notes = r.notes.len() + r.build_notes.len();
    if i < notes {
        return note_lines(r).get(i).map(f);
    }
    match &r.output {
        RenderOutput::Text(t) => t.lines.get(i - notes).map(f),
        RenderOutput::Pixels(_) => None,
    }
}

/// Scrolls `pane`'s rendered text for a navigation action or an
/// unmodified arrow / page / Home / End key; false for anything else.
pub fn scroll_action(pane: &mut RenderPane, action: &Action) -> bool {
    use crate::keymap::chord::Key;
    use crate::keymap::{KeyChord, Mods};
    let page = crate::tools::PAGE_LINES;
    match action {
        Action::ScrollUp => pane.scroll_by(-1),
        Action::ScrollDown => pane.scroll_by(1),
        Action::PageUp => pane.scroll_by(-page),
        Action::PageDown => pane.scroll_by(page),
        Action::ScrollTop => pane.scroll_to(true),
        Action::ScrollBottom => pane.scroll_to(false),
        Action::Key(KeyChord { mods, key }) if *mods == Mods::NONE => match key {
            Key::Up => pane.scroll_by(-1),
            Key::Down => pane.scroll_by(1),
            Key::PageUp => pane.scroll_by(-page),
            Key::PageDown => pane.scroll_by(page),
            Key::Home => pane.scroll_to(true),
            Key::End => pane.scroll_to(false),
            // R5-1: a page wider than the pane pans; the keys stay unused
            // (and reach the host) for text and pictures.
            Key::Left => return pane.pan_by(-i32::from(PAN_COLS)),
            Key::Right => return pane.pan_by(i32::from(PAN_COLS)),
            _ => return false,
        },
        // R5-1: Shift+Left / Shift+Right, the far step as in Settings and
        // Resize panes: to the page's left or right edge.
        Action::Key(KeyChord { mods, key })
            if *mods
                == (Mods {
                    shift: true,
                    ..Mods::NONE
                }) =>
        {
            match key {
                Key::Left => return pane.pan_to(true),
                Key::Right => return pane.pan_to(false),
                _ => return false,
            }
        }
        _ => return false,
    }
    true
}

/// The pane a pointer action is about: the pressed pane for presses, the
/// pane the press began in for drags.
pub fn pointer_pane(action: &Action) -> Option<usize> {
    let at = match action {
        Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => at,
        Action::Drag { from, .. } | Action::DragEnd { from, .. } => from,
        _ => return None,
    };
    at.target
        .as_ref()
        .and_then(crate::hit::HitTarget::pane)
        .map(|(_, p)| p)
}

/// E6: text selection in a host's pane `pane` while it shows `p`'s Render
/// view. Pointer actions on that pane select rendered text (never the
/// hidden editor beneath); with the pane focused, Copy copies the
/// selection as displayed and Select all selects the whole output. `None`
/// for everything else (and while the Render view is not shown), so the
/// host goes on as before.
pub fn selection_action(
    p: &mut RenderPane,
    pane: usize,
    focused: bool,
    action: &Action,
    cx: &mut ToolCx,
) -> Option<crate::tools::Handled> {
    use crate::tools::Handled;
    if !p.rendering() {
        return None;
    }
    if !matches!(action, Action::Drag { .. }) {
        p.stop_autoscroll();
    }
    if pointer_pane(action) == Some(pane) {
        // Handled even off the text (the header row, a picture): the
        // hidden editor must not move under a press it cannot show.
        p.pointer(action, cx.now());
        return Some(Handled::Yes);
    }
    if !focused {
        return None;
    }
    match action {
        Action::Copy => match p.selected_text() {
            Some(text) => {
                cx.request(AppRequest::CopyShown { text });
                Some(Handled::Yes)
            }
            // Never the hidden editor's selection: the app says nothing
            // is selected.
            None => Some(Handled::No),
        },
        Action::SelectAll => {
            p.select_all();
            Some(Handled::Yes)
        }
        _ => None,
    }
}

/// E6 (UX interaction §12 request 2): the context menu of a Render view.
/// The editor's message group first, in its order: the host's `send`
/// items (Send to Recast, Ritual: they act on the message, as in
/// Raw), Send to Transmuter and Send to Scry (the rendered selection if
/// there is one, else the response bytes, [`RenderPane::source`]); then
/// Copy (the selected text) and Select all; then the raw response and the
/// renderer switch.
pub fn menu_entries(p: &RenderPane, send: Vec<crate::menu::Entry>) -> Vec<crate::menu::Entry> {
    use crate::menu::{Entry, Item, NO_SELECTION};
    let has = p.source().is_some();
    let mut out = send;
    out.extend([
        Item::new(Action::SendToTransmuter)
            .enabled_if(has, "empty")
            .into(),
        Item::new(Action::SendToScry)
            .enabled_if(has, "empty")
            .into(),
        Entry::Separator,
        Item::new(Action::Copy)
            .label("Copy")
            .enabled_if(p.selection().is_some(), NO_SELECTION)
            .into(),
        Item::new(Action::SelectAll)
            .enabled_if(p.has_body_text(), "no text shown")
            .into(),
        Entry::Separator,
    ]);
    // R4 UX review: the link at the caret (never followed).
    if let Some(n) = p.link_at_caret() {
        out.extend([
            Item::new(Action::Render(RenderCmd::GoToLink(n)))
                .label(format!("Go to link [{n}] target"))
                .into(),
            Item::new(Action::Render(RenderCmd::CopyLink(n)))
                .label(format!("Copy link [{n}] target"))
                .into(),
            Entry::Separator,
        ]);
    }
    out.extend([
        Item::new(Action::Render(RenderCmd::ShowRaw)).into(),
        Item::new(Action::Render(RenderCmd::Cycle)).into(),
    ]);
    out
}

/// What Send to Transmuter / Send to Scry take from a Render view (E6).
#[derive(Debug, Clone)]
pub struct RenderSource {
    /// The selected text as shown, or the whole response.
    pub bytes: HttpMessage,
    /// True for the selected text.
    pub selection: bool,
}

/// The toast when the app's fallback sees a render action: the active
/// tool has no Render view (UX R2 request 5).
/// (Shorter than the review's wording: built-in toasts fit 48 cells.)
pub const NO_RENDER_VIEW: &str = "Render is in Proxy, Recast and Oracle";

/// A render action in a tool with a Render view but no response shown:
/// says so (Recast adds how to get one: `send` true).
pub fn no_response(cx: &mut ToolCx, send: bool) -> crate::tools::Handled {
    let request = if send {
        AppRequest::ToastWithKeys(
            "No response here to render · {recast.cast} casts".into(),
            ToastLevel::Info,
        )
    } else {
        AppRequest::Toast("No response here to render".into(), ToastLevel::Info)
    };
    cx.request(request);
    crate::tools::Handled::Yes
}

/// Status-bar hint while a Render view is shown: the toggle back to raw.
pub const HINT_SHOW_RAW: crate::tools::Hint =
    crate::tools::Hint::new(Action::Render(RenderCmd::Toggle), "raw");
/// Status-bar hint while a Render view is shown: the quick switch (R4 UX
/// review; the header row names the renderer it goes to).
pub const HINT_CYCLE: crate::tools::Hint =
    crate::tools::Hint::with_keys(Action::Render(RenderCmd::Cycle), "renderer", "alt+n", "f6");

/// The renderer the quick switch shows after the one in `r`.
pub(crate) fn next_alternative(r: &Rendered) -> Option<&'static str> {
    let alts = &r.alternatives;
    let i = alts.iter().position(|(id, _)| *id == r.renderer);
    let next = match i {
        Some(i) => alts.get((i + 1) % alts.len().max(1)),
        None => alts.first(),
    };
    next.filter(|(id, _)| *id != r.renderer).map(|(_, n)| *n)
}

/// A renderer's name without its kind, lowercase, for `Alt+N source`
/// (`HTML source` → `source`, `Decoded body` → `decoded body`).
pub(crate) fn short_name(name: &str) -> String {
    let lower = name.to_lowercase();
    for kind in ["html ", "svg ", "pdf "] {
        if let Some(rest) = lower.strip_prefix(kind) {
            return rest.to_owned();
        }
    }
    lower
}

/// `[n]` link numbers in `chars`, with their char ranges.
fn link_marks(chars: &[char]) -> Vec<(u32, std::ops::Range<usize>)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars.get(i) == Some(&'[') {
            let mut j = i + 1;
            while chars.get(j).is_some_and(char::is_ascii_digit) {
                j += 1;
            }
            if j > i + 1 && chars.get(j) == Some(&']') {
                let n: String = chars.get(i + 1..j).unwrap_or_default().iter().collect();
                if let Ok(n) = n.parse() {
                    out.push((n, i..j + 1));
                }
                i = j + 1;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// The renderers' display names for toasts (`Decoded body`).
fn name_of(id: &str) -> &str {
    crate::config::render::renderer_name(id)
}

impl RenderPane {
    /// The chip that is on (always Raw while rendering is turned off).
    pub fn view(&self) -> View {
        if self.disabled {
            View::Raw
        } else {
            self.view
        }
    }

    /// True while the rendered response is shown instead of the editor.
    pub fn rendering(&self) -> bool {
        self.view() == View::Render && self.subject.is_some()
    }

    /// Whether the chips are drawn (`[render] enabled`).
    pub fn enabled(&self) -> bool {
        !self.disabled
    }

    /// The render state.
    pub fn state(&self) -> &State {
        &self.state
    }

    /// The quick-switch renderer, if one is picked for this response.
    pub fn quick(&self) -> Option<&str> {
        self.quick.as_deref()
    }

    /// The output line at the top of the view (notices count as lines).
    pub fn scroll(&self) -> usize {
        self.scroll
    }

    /// Wrapped rows of the top line scrolled off the view.
    pub fn scroll_row(&self) -> usize {
        self.scroll_row
    }

    /// Records the width the output was last wrapped to (called while
    /// drawing; layout feedback only).
    pub fn set_cols(&self, cols: u16) {
        self.cols.store(cols, Ordering::Relaxed);
    }

    /// The spinner frame.
    pub fn spinner(&self) -> char {
        SPINNER
            .get(self.spinner % SPINNER.len())
            .copied()
            .unwrap_or('·')
    }

    /// True if a response is shown.
    pub fn has_subject(&self) -> bool {
        self.subject.is_some()
    }

    /// Shows `msg` (the full response; `None`: no response). A new
    /// response resets the quick switch and the scroll, cancels the old
    /// request and renders anew when the Render chip is on.
    pub fn set_subject(&mut self, msg: Option<&HttpMessage>, cx: &mut ToolCx) {
        self.set_subject_at(msg, None, cx);
    }

    /// [`Self::set_subject`] for a response whose URL is known (`url`, see
    /// `hexe_core::render::document_url`): a page's relative image URLs
    /// are then looked up in history under it. Nothing is fetched.
    pub fn set_subject_at(
        &mut self,
        msg: Option<&HttpMessage>,
        url: Option<String>,
        cx: &mut ToolCx,
    ) {
        match (msg, &self.subject) {
            // The buffer is the identity: a response has one URL.
            (Some(m), Some(s)) if s.same(m) => return,
            (None, None) => return,
            _ => {}
        }
        self.cancel(cx);
        self.subject = msg.map(|m| Subject {
            message: m.clone(),
            url,
        });
        // Another response: its picture must not stand in for this one.
        self.forget_picture();
        self.quick = None;
        self.scroll = 0;
        self.scroll_row = 0;
        self.page_top = 0;
        self.early = None;
        self.page_left = 0;
        self.last_renderer = None;
        self.state = State::Idle;
        self.sel.clear();
        self.ensure(cx);
    }

    /// Applies `[render] enabled` and the hard render timeout, and drops
    /// results made under older settings (config reload, new graphics),
    /// re-rendering what is shown.
    pub fn configure(
        &mut self,
        enabled: bool,
        timeout: Duration,
        renderers: Choices,
        cx: &mut ToolCx,
    ) {
        self.disabled = !enabled;
        self.timeout = timeout;
        self.pinned = renderers;
        self.cancel(cx);
        self.state = State::Idle;
        self.sel.clear();
        self.ensure(cx);
    }

    /// The renderer a pending render will use, when known (R5 MUST#2).
    pub fn pending_renderer(&self) -> Option<&str> {
        self.pending_name.as_deref()
    }

    /// Whole seconds the current render has been pending (R5 MUST#2).
    pub fn pending_elapsed_secs(&self) -> u64 {
        self.pending_secs
    }

    /// The hard render timeout shown while pending, seconds (the 10 s
    /// default until [`RenderPane::configure`] sets it).
    pub fn pending_timeout_secs(&self) -> u64 {
        let secs = self.timeout.as_secs();
        if secs == 0 {
            10
        } else {
            secs
        }
    }

    /// Runs `cmd`; false if it does not apply here (no response shown).
    pub fn run(&mut self, cmd: RenderCmd, cx: &mut ToolCx) -> bool {
        if self.disabled {
            cx.request(AppRequest::Toast(
                "Render is off · [render] enabled = false in config.toml".into(),
                ToastLevel::Info,
            ));
            return true;
        }
        match cmd {
            RenderCmd::ShowRaw => self.view = View::Raw,
            RenderCmd::ShowRender => self.view = View::Render,
            RenderCmd::Toggle => {
                self.view = match self.view {
                    View::Raw => View::Render,
                    View::Render => View::Raw,
                }
            }
            RenderCmd::GoToLink(n) => return self.go_to_link(n, cx),
            RenderCmd::CopyLink(n) => return self.copy_link(n, cx),
            RenderCmd::Cycle if self.view == View::Raw => self.view = View::Render,
            RenderCmd::Cycle => return self.cycle(cx),
            RenderCmd::SaveDefault(c) => return self.save_default(c, cx),
            RenderCmd::PanLeft | RenderCmd::PanRight | RenderCmd::PanStart | RenderCmd::PanEnd => {
                return self.pan(cmd, cx)
            }
            // The app runs these before any pane sees them.
            RenderCmd::NextImageBackend
            | RenderCmd::NextImageProtocol
            | RenderCmd::SaveImageDefaults => return false,
        }
        self.ensure(cx);
        true
    }

    /// The pan commands (R5-1): move a page wider than the pane; say so
    /// when there is nothing to pan (text, a picture, a page that fits).
    fn pan(&mut self, cmd: RenderCmd, cx: &mut ToolCx) -> bool {
        let wide =
            self.rendering() && self.shows_page() && self.page_left_max.load(Ordering::Relaxed) > 0;
        if !wide {
            cx.request(AppRequest::Toast(NOTHING_TO_PAN.into(), ToastLevel::Info));
            return true;
        }
        let step = i32::from(PAN_COLS);
        match cmd {
            RenderCmd::PanLeft => self.pan_by(-step),
            RenderCmd::PanRight => self.pan_by(step),
            RenderCmd::PanStart => self.pan_to(true),
            _ => self.pan_to(false),
        };
        true
    }

    fn alternatives(&self) -> Option<(Option<Category>, &[Alternative])> {
        match &self.state {
            State::Ready(r) => Some((Some(r.category), &r.alternatives)),
            State::Failed(f) => Some((f.category, &f.alternatives)),
            _ => None,
        }
    }

    fn cycle(&mut self, cx: &mut ToolCx) -> bool {
        if self.subject.is_none() {
            return false;
        }
        let current = match &self.state {
            State::Ready(r) => Some(r.renderer.to_owned()),
            _ => self.quick.clone(),
        };
        let Some((category, alts)) = self.alternatives() else {
            // Still rendering: nothing to cycle through yet.
            return true;
        };
        let pos = current
            .as_deref()
            .and_then(|c| alts.iter().position(|(id, _)| *id == c));
        let next = match pos {
            Some(i) => alts.get((i + 1) % alts.len().max(1)),
            None => alts.first(),
        };
        match next {
            Some((id, _)) if Some(*id) != current.as_deref() => {
                self.quick = Some((*id).to_owned());
                self.cancel(cx);
                // Another renderer's output is coming, not this picture.
                self.forget_picture();
                self.state = State::Idle;
                self.sel.clear();
                self.scroll = 0;
                self.scroll_row = 0;
                self.page_top = 0;
                self.early = None;
                self.page_left = 0;
                self.ensure(cx);
            }
            _ => {
                let what = category.map_or("this response", Category::title);
                let only = alts.first().map_or("No renderer", |(_, n)| *n);
                cx.request(AppRequest::Toast(
                    format!("Only {only} can show {what} here"),
                    ToastLevel::Info,
                ));
            }
        }
        true
    }

    fn save_default(&mut self, category: Category, cx: &mut ToolCx) -> bool {
        let toast = |cx: &mut ToolCx, text: String| {
            cx.request(AppRequest::Toast(text, ToastLevel::Info));
        };
        // QA-140: in Raw there is no rendered response to adopt. The cached
        // Ready state is stale (it is the last render), so it would wrongly
        // report a default; give Raw its own refusal instead.
        if self.view == View::Raw {
            toast(
                cx,
                "Show a rendered response first · its renderer becomes the default".into(),
            );
            return true;
        }
        let shown = match &self.state {
            State::Ready(r) => Some((r.category, r.renderer)),
            _ => None,
        };
        // UX R2 request 1: only a renderer the user picked for this
        // response (quick switch) and that actually ran is written; never
        // the configured one again (that would pin `auto`) nor a fallback
        // (that would clobber the user's choice).
        match shown {
            None => toast(
                cx,
                "Show a rendered response first · its renderer becomes the default".into(),
            ),
            Some((c, _)) if c != category => toast(
                cx,
                format!(
                    "The response shown is {}, not {}",
                    c.title(),
                    category.title()
                ),
            ),
            Some((c, id)) if self.quick.is_none() => {
                // What ran is already the configured choice (or its
                // fallback). QA-140: when it is the only renderer for this
                // response, cycling cannot pick another, so `render.cycle`
                // advice would mislead; name the sole renderer instead.
                let alts = self.alternatives().map_or(&[][..], |(_, a)| a);
                if alts.len() <= 1 {
                    let only = alts.first().map_or_else(|| name_of(id), |(_, n)| *n);
                    toast(cx, format!("{only} is the only renderer in this build"));
                } else {
                    // toasts fit 48 cells.
                    cx.request(AppRequest::ToastWithKeys(
                        format!(
                            "Already the {} default · {{render.cycle}} picks another",
                            c.title()
                        ),
                        ToastLevel::Info,
                    ));
                }
            }
            Some((_, id)) if self.quick.as_deref() != Some(id) => {
                let picked = self.quick.as_deref().map_or("", name_of);
                toast(cx, format!("A fallback for {picked} · not saved"));
            }
            Some((c, id)) => cx.request(AppRequest::SaveRenderDefault {
                category: c,
                choice: Choice::Renderer(id.to_owned()),
            }),
        }
        true
    }

    /// Asks for a render when the Render chip is on and nothing is pending
    /// or shown for the current response.
    fn ensure(&mut self, cx: &mut ToolCx) {
        if self.view() != View::Render || !matches!(self.state, State::Idle) {
            return;
        }
        let (Some(s), Some(engine)) = (&self.subject, cx.engine()) else {
            return;
        };
        let width = self.cols.load(Ordering::Relaxed);
        let request = engine.render(RenderRequest {
            message: s.message.clone(),
            choice: self.quick.clone(),
            params: u64::from(width),
            url: s.url.clone(),
        });
        self.asked_width = width;
        self.spinner = 0;
        self.pending_secs = 0;
        // Name the renderer when we can: the quick-switch pick, the one
        // that last drew this response (a re-render), else a pinned
        // renderer for this response's category (QA-620). A fresh `auto`
        // render shows a bare `Rendering…` (the engine resolves it).
        self.pending_name = self
            .quick
            .as_deref()
            .map(|id| name_of(id).to_owned())
            .or_else(|| self.last_renderer.clone())
            .or_else(|| self.pinned_name(s));
        self.state = State::Pending {
            request,
            since: cx.now(),
        };
    }

    /// The pinned renderer's name for `s`'s category, when `[render.renderer]`
    /// pins a concrete renderer for it (QA-620). A best-effort classify on
    /// the raw body: the engine classifies the decoded body, so a
    /// content-encoded response is left unnamed (bare label) rather than
    /// guessed; the common uncompressed case matches the engine exactly and
    /// self-corrects to the real name once `Ready`. `auto`/`off` stay bare.
    fn pinned_name(&self, s: &Subject) -> Option<String> {
        if s.message.header_value("content-encoding").is_some() {
            return None;
        }
        let category = classify(s.message.body());
        match self.pinned.get(category) {
            Choice::Renderer(id) => Some(name_of(&id).to_owned()),
            Choice::Auto | Choice::Off => None,
        }
    }

    fn cancel(&mut self, cx: &ToolCx) {
        let pending = match self.state {
            State::Pending { request, .. } => Some(request),
            _ => None,
        };
        if let Some(e) = cx.engine() {
            for request in pending.into_iter().chain(self.refresh) {
                e.cancel_render(request);
            }
        }
        self.refresh = None;
        self.refit = None;
        self.no_refit = None;
    }

    /// The pane width to lay the shown text out for again, when it reflows
    /// (HTML text) and was laid out for another width.
    fn refit_width(&self) -> Option<u16> {
        let State::Ready(r) = &self.state else {
            return None;
        };
        let laid = r.width?;
        let cols = self.cols.load(Ordering::Relaxed);
        if !self.rendering() || cols == 0 || self.no_refit == Some(cols) {
            return None;
        }
        let want = cols.clamp(
            *hexe_core::render::TEXT_WIDTH.start(),
            *hexe_core::render::TEXT_WIDTH.end(),
        );
        (want != laid).then_some(cols)
    }

    /// True while the shown render is about to be replaced by one for the
    /// pane's width: it was laid out for another width and the new render
    /// is waited for ([`REFIT_AFTER`]) or out. A page screenshot is then
    /// shown cut off, not scaled down (R6, R11; `image::page_clip_at`).
    pub(crate) fn reflow_pending(&self) -> bool {
        self.refresh.is_some() || self.refit_width().is_some()
    }

    /// When the reflow check is due (nothing while a refresh is out).
    fn refit_deadline(&self) -> Option<Instant> {
        self.refit_width()?;
        if self.refresh.is_some() {
            return None;
        }
        match self.refit {
            Some((_, seen)) => Some(seen + REFIT_AFTER),
            None => self.ready_at,
        }
    }

    /// R4: asks for the shown response laid out for the pane's width once
    /// the width has held still for [`REFIT_AFTER`] (at once when the shown
    /// text was asked before the width was known); the old layout stays
    /// on screen meanwhile. True if a request went out.
    fn refit_due(&mut self, now: Instant, cx: &mut ToolCx) -> bool {
        let Some(cols) = self.refit_width() else {
            self.refit = None;
            return false;
        };
        if self.refresh.is_some() {
            return false;
        }
        let settled = match self.refit {
            Some((c, seen)) if c == cols => now >= seen + REFIT_AFTER,
            _ if self.asked_width == 0 => true,
            _ => {
                self.refit = Some((cols, now));
                false
            }
        };
        if !settled {
            return false;
        }
        let (Some(s), Some(engine)) = (&self.subject, cx.engine()) else {
            return false;
        };
        self.refresh = Some(engine.render(RenderRequest {
            message: s.message.clone(),
            choice: self.quick.clone(),
            params: u64::from(cols),
            url: s.url.clone(),
        }));
        self.asked_width = cols;
        self.refit = None;
        true
    }

    /// The engine attached (or the app wants a retry): render if due.
    pub fn attach(&mut self, cx: &mut ToolCx) {
        self.ensure(cx);
    }

    /// The tool stopped being shown (another tab is now active): cancel an
    /// in-flight render so a slow one (Chromium on a heavy page) does not
    /// keep a browser at full CPU with nobody looking (R5 QA-543). The
    /// subject and scroll are kept; `attach`/`on_show` renders it again
    /// when the tool returns.
    pub fn on_hidden(&mut self, cx: &mut ToolCx) {
        if matches!(self.state, State::Pending { .. }) || self.refresh.is_some() {
            self.cancel(cx);
            self.state = State::Idle;
        }
    }

    /// Takes the answer to this pane's request; true if it was one.
    pub fn on_engine(&mut self, notice: &EngineNotice) -> bool {
        let EngineNotice::Rendered { request, result } = notice else {
            return false;
        };
        if self.refresh == Some(*request) {
            // R4 reflow: the new layout replaces the old one; a failed
            // refresh keeps the old one (and is not asked again for this
            // width).
            self.refresh = None;
            match result {
                Ok(r) => {
                    self.state = State::Ready(Arc::clone(r));
                    self.sel.clear();
                    let n = line_count(r);
                    self.scroll = self.scroll.min(n.saturating_sub(1));
                    self.scroll_row = 0;
                }
                Err(_) => self.no_refit = Some(self.asked_width),
            }
            return true;
        }
        let State::Pending {
            request: want,
            since,
        } = self.state
        else {
            return false;
        };
        if *request != want {
            return false;
        }
        self.state = match result {
            Ok(r) => {
                // R5: remember the renderer so a re-render names it while
                // pending.
                self.last_renderer = Some(r.renderer_name.to_owned());
                State::Ready(Arc::clone(r))
            }
            Err(f) => State::Failed(f.clone()),
        };
        self.ready_at = Some(since);
        self.sel.clear();
        self.apply_early_scroll();
        true
    }

    /// Run 5, R5-4: the scroll keys pressed while the render was pending
    /// move the output that landed. A page's last row is known only once
    /// it is drawn, so its top is kept as asked and clamped there
    /// ([`image::page_view`]) and by the next [`Self::scroll_by`].
    fn apply_early_scroll(&mut self) {
        let Some(early) = self.early.take() else {
            return;
        };
        if !matches!(self.state, State::Ready(_)) {
            return;
        }
        if self.shows_page() {
            let from = if early.bottom {
                i64::from(u32::MAX)
            } else {
                i64::from(self.page_top)
            };
            let top = from.saturating_add(early.by).clamp(0, i64::from(u32::MAX));
            self.page_top = u32::try_from(top).unwrap_or(0);
            return;
        }
        if early.bottom {
            self.scroll_to(false);
        }
        let by = i32::try_from(early.by.clamp(i64::from(i32::MIN), i64::from(i32::MAX)));
        self.scroll_by(by.unwrap_or(0));
    }

    /// True while the first result for what is shown has not landed:
    /// scrolling then waits for it ([`EarlyScroll`]).
    fn awaits_output(&self) -> bool {
        matches!(self.state, State::Pending { .. })
    }

    /// Rows line `i` of `r` wraps to at the last drawn width (1 before the
    /// first draw).
    fn rows_of(&self, r: &Rendered, i: usize) -> usize {
        let cols = self.cols.load(Ordering::Relaxed);
        if cols == 0 {
            return 1;
        }
        let tabular = line_tabular(r, i);
        with_line(r, i, |l| draw::line_rows(l, cols, tabular)).unwrap_or(1)
    }

    /// The picture encoding drawn last for this response (audit D7).
    pub fn last_picture(&self) -> Option<image::LastPicture> {
        self.last_picture
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Records the encoding a frame drew (called while drawing; layout
    /// feedback only).
    pub fn set_last_picture(
        &self,
        last: impl FnOnce() -> image::LastPicture,
        key: &image::ImageKey,
    ) {
        let mut held = self
            .last_picture
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if held.as_ref().is_none_or(|l| l.key != *key) {
            *held = Some(last());
        }
    }

    /// Forgets the last picture (another response or renderer is shown).
    fn forget_picture(&mut self) {
        *self
            .last_picture
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    /// The first row of a page screenshot shown (R5).
    pub fn page_top(&self) -> u32 {
        self.page_top
    }

    /// Records how far the shown page can scroll (called while drawing;
    /// layout feedback only).
    pub fn set_page_max(&self, rows: u32) {
        self.page_max.store(rows, Ordering::Relaxed);
    }

    /// True while a page screenshot (R5) is shown: scrolling moves the
    /// picture, not the notices above it.
    fn shows_page(&self) -> bool {
        matches!(&self.state, State::Ready(r)
            if matches!(&r.output, RenderOutput::Pixels(p) if p.page.is_some()))
    }

    /// Scrolls the rendered output by `delta` wrapped rows; the last row
    /// of the last line is as far as it goes.
    pub fn scroll_by(&mut self, delta: i32) {
        if self.awaits_output() {
            let e = self.early.get_or_insert_with(EarlyScroll::default);
            e.by = e.by.saturating_add(i64::from(delta));
            return;
        }
        if self.shows_page() {
            let max = self.page_max.load(Ordering::Relaxed);
            // A top asked for before the page landed may be past its end
            // (R5-4): moving starts from the end.
            let top = i64::from(self.page_top.min(max)) + i64::from(delta);
            self.page_top = u32::try_from(top.clamp(0, i64::from(max))).unwrap_or(0);
            return;
        }
        let State::Ready(r) = &self.state else {
            self.scroll = 0;
            self.scroll_row = 0;
            return;
        };
        let r = Arc::clone(r);
        let n = line_count(&r);
        if n == 0 {
            self.scroll = 0;
            self.scroll_row = 0;
            return;
        }
        let mut line = self.scroll.min(n - 1);
        let mut cur = self.rows_of(&r, line);
        let mut row = self.scroll_row.min(cur - 1);
        for _ in 0..delta.unsigned_abs() {
            if delta > 0 {
                if row + 1 < cur {
                    row += 1;
                } else if line + 1 < n {
                    line += 1;
                    row = 0;
                    cur = self.rows_of(&r, line);
                } else {
                    break;
                }
            } else if row > 0 {
                row -= 1;
            } else if line > 0 {
                line -= 1;
                cur = self.rows_of(&r, line);
                row = cur - 1;
            } else {
                break;
            }
        }
        self.scroll = line;
        self.scroll_row = row;
    }

    /// Scrolls to the top (`true`) or the last row.
    pub fn scroll_to(&mut self, top: bool) {
        if self.awaits_output() {
            self.early = Some(EarlyScroll {
                bottom: !top,
                by: 0,
            });
            if top {
                self.page_top = 0;
                self.scroll = 0;
                self.scroll_row = 0;
            }
            return;
        }
        self.scroll = 0;
        self.scroll_row = 0;
        self.page_top = if top {
            0
        } else {
            self.page_max.load(Ordering::Relaxed)
        };
        if top {
            return;
        }
        if let State::Ready(r) = &self.state {
            let r = Arc::clone(r);
            if let Some(last) = line_count(&r).checked_sub(1) {
                self.scroll = last;
                self.scroll_row = self.rows_of(&r, last) - 1;
            }
        }
    }

    /// The first column of a page screenshot shown (run 5, R5-1: a page
    /// wider than the pane pans).
    pub fn page_left(&self) -> u32 {
        self.page_left
    }

    /// Records how far the shown page can pan right (called while drawing;
    /// layout feedback only).
    pub fn set_page_left_max(&self, cols: u32) {
        self.page_left_max.store(cols, Ordering::Relaxed);
    }

    /// Pans a page wider than the pane by `delta` columns (R5-1); nothing
    /// for text, a picture, or a page that fits. True when it is a page.
    pub fn pan_by(&mut self, delta: i32) -> bool {
        if !self.shows_page() {
            return false;
        }
        let max = self.page_left_max.load(Ordering::Relaxed);
        let left = i64::from(self.page_left) + i64::from(delta);
        self.page_left = u32::try_from(left.clamp(0, i64::from(max))).unwrap_or(0);
        true
    }

    /// Pans a wide page to its left (`true`) or right edge (R5-1).
    pub fn pan_to(&mut self, left: bool) -> bool {
        if !self.shows_page() {
            return false;
        }
        self.page_left = if left {
            0
        } else {
            self.page_left_max.load(Ordering::Relaxed)
        };
        true
    }

    /// The wheel over the Render view: `delta` rows down (the host's
    /// [`crate::tools::wheel_delta`]), or, for a horizontal wheel or
    /// Shift+wheel (as in the editor), a pan of a wide page (R5-1).
    pub fn wheel(&mut self, delta: i32, wheel: &Action) {
        // A3: the text's scroll bar is in lines: it shows line `to` at the
        // top (a page screenshot has no bar).
        if let Some((to, _)) = crate::ui::kit::scrollbar::asked(wheel) {
            if let (false, State::Ready(r)) = (self.shows_page(), &self.state) {
                let r = Arc::clone(r);
                let n = line_count(&r);
                self.scroll = usize::try_from(to)
                    .unwrap_or(usize::MAX)
                    .min(n.saturating_sub(1));
                self.scroll_row = 0;
                return;
            }
        }
        if let Action::Scroll { at, dir } = wheel {
            use crate::action::ScrollDir;
            let step = i32::from(PAN_COLS);
            let pan = match (dir, at.mods.shift) {
                (ScrollDir::Left, _) | (ScrollDir::Up, true) => Some(-step),
                (ScrollDir::Right, _) | (ScrollDir::Down, true) => Some(step),
                _ => None,
            };
            if pan.is_some_and(|d| self.pan_by(d)) {
                return;
            }
        }
        self.scroll_by(delta);
    }

    /// When the spinner next moves (while a shown render is pending) or a
    /// drag held past an edge scrolls again (E6).
    pub fn deadline(&self) -> Option<Instant> {
        let drag = self.sel.deadline().filter(|_| self.rendering());
        [self.spinner_deadline(), drag, self.refit_deadline()]
            .into_iter()
            .flatten()
            .min()
    }

    /// When the spinner next moves (while a shown render is pending).
    fn spinner_deadline(&self) -> Option<Instant> {
        match self.state {
            State::Pending { since, .. } if self.rendering() => {
                let n = u32::try_from(self.spinner)
                    .unwrap_or(u32::MAX)
                    .saturating_add(1);
                Some(since + SPIN.saturating_mul(n))
            }
            _ => None,
        }
    }

    /// Moves the spinner and a held drag's auto-scroll and lays reflowing
    /// text out again after a resize ([`REFIT_AFTER`]); true if any of
    /// that happened.
    pub fn on_tick(&mut self, now: Instant, cx: &mut ToolCx) -> bool {
        let spun = match self.spinner_deadline() {
            Some(due) if now >= due => {
                if let State::Pending { since, .. } = self.state {
                    let elapsed = now.saturating_duration_since(since);
                    let frames = elapsed.as_millis() / SPIN.as_millis().max(1);
                    self.spinner = usize::try_from(frames).unwrap_or(0);
                    // R5 MUST#2: the pending state shows `… 4s / 10s`.
                    self.pending_secs = elapsed.as_secs();
                }
                true
            }
            _ => false,
        };
        spun | self.autoscroll(now) | self.refit_due(now, cx)
    }

    // ---- links (R4 UX review) ------------------------------------------------

    /// The link `[n]` at the caret or selection start in HTML text: the
    /// mark under or after it on its line (a link's text comes before its
    /// mark), else the line's last one.
    pub fn link_at_caret(&self) -> Option<u32> {
        let State::Ready(r) = &self.state else {
            return None;
        };
        if r.renderer != hexe_core::render::HTML_TEXT_ID {
            return None;
        }
        let pos = self.sel.caret()?;
        let chars = select::line_chars(r, pos.line)?;
        let marks = link_marks(&chars);
        marks
            .iter()
            .find(|(_, at)| at.end > pos.ch)
            .or_else(|| marks.last())
            .map(|(n, _)| *n)
    }

    /// The output line of link `n` in the link list, and its target as
    /// shown.
    fn link_target(&self, n: u32) -> Option<(usize, String)> {
        let State::Ready(r) = &self.state else {
            return None;
        };
        let prefix = format!("[{n}]: ");
        (0..line_count(r)).rev().find_map(|i| {
            let text: String = select::line_chars(r, i)?.into_iter().collect();
            text.strip_prefix(&prefix).map(|t| (i, t.to_owned()))
        })
    }

    fn go_to_link(&mut self, n: u32, cx: &mut ToolCx) -> bool {
        match self.link_target(n) {
            Some((line, _)) => {
                self.scroll = line;
                self.scroll_row = 0;
            }
            None => cx.request(AppRequest::Toast(
                format!("No link [{n}] on this page"),
                ToastLevel::Info,
            )),
        }
        true
    }

    fn copy_link(&mut self, n: u32, cx: &mut ToolCx) -> bool {
        match self.link_target(n) {
            Some((_, text)) => cx.request(AppRequest::CopyShown { text }),
            None => cx.request(AppRequest::Toast(
                format!("No link [{n}] on this page"),
                ToastLevel::Info,
            )),
        }
        true
    }

    // ---- text selection (E6) ------------------------------------------------

    /// Records the text area the output was drawn in (called while
    /// drawing; layout feedback only). Empty when no text is shown (a
    /// picture, a spinner), so nothing is selectable there.
    pub fn set_text_area(&self, area: Rect) {
        let packed = u64::from(area.x)
            | u64::from(area.y) << 16
            | u64::from(area.width) << 32
            | u64::from(area.height) << 48;
        self.text_area.store(packed, Ordering::Relaxed);
    }

    /// The text area of the last frame.
    fn text_area(&self) -> Rect {
        let v = self.text_area.load(Ordering::Relaxed);
        // Truncating casts unpack the four u16 fields packed above.
        let part = |shift: u32| (v >> shift & 0xffff) as u16;
        Rect::new(part(0), part(16), part(32), part(48))
    }

    /// The selected range of the output, if any (drawing highlights it).
    pub fn selection(&self) -> Option<(select::TextPos, select::TextPos)> {
        self.sel.range()
    }

    /// The selected text as displayed (see [`select`]), if any.
    pub fn selected_text(&self) -> Option<String> {
        let State::Ready(r) = &self.state else {
            return None;
        };
        let (a, b) = self.sel.range()?;
        Some(select::text(r, a, b)).filter(|t| !t.is_empty())
    }

    /// What Send to Transmuter / Scry take while the Render view is
    /// shown: the selected text as shown, else the response's bytes;
    /// `None` when not rendering or there is nothing to send.
    pub fn source(&self) -> Option<RenderSource> {
        if !self.rendering() {
            return None;
        }
        if let Some(text) = self.selected_text() {
            return Some(RenderSource {
                bytes: HttpMessage::request(text.into_bytes()),
                selection: true,
            });
        }
        let message = self.subject.as_ref()?.message.clone();
        (!message.is_empty()).then_some(RenderSource {
            bytes: message,
            selection: false,
        })
    }

    /// Characters in the selection (as [`Self::selected_text`] would copy
    /// them), if text is selected and shown.
    pub fn selected_chars(&self) -> Option<usize> {
        let State::Ready(r) = &self.state else {
            return None;
        };
        let (a, b) = self.sel.range()?;
        Some(select::char_count(r, a, b)).filter(|&n| n > 0)
    }

    /// Selects all of the body's text output, never the notices above it
    /// (nothing for a picture, notices only, or before a render).
    pub fn select_all(&mut self) {
        match &self.state {
            State::Ready(r) => {
                let r = Arc::clone(r);
                self.sel.select_all(&r);
            }
            _ => self.sel.clear(),
        }
    }

    /// True when the body has text output for Select all to take.
    pub fn has_body_text(&self) -> bool {
        matches!(
            &self.state,
            State::Ready(r) if matches!(&r.output, RenderOutput::Text(t) if !t.lines.is_empty())
        )
    }

    /// Applies a pointer action (press, double/triple press, drag) to the
    /// text selection; false when it is not about the rendered text (no
    /// text shown, or a press outside it).
    pub fn pointer(&mut self, action: &Action, now: Instant) -> bool {
        let Some(g) = select::Gesture::of(action) else {
            return false;
        };
        let State::Ready(r) = &self.state else {
            return false;
        };
        let r = Arc::clone(r);
        let area = self.text_area();
        if area.is_empty() || !self.rendering() {
            return false;
        }
        if let select::Gesture::Drag { from, to, end } = g {
            // Anchored where it was pressed, before anything scrolls.
            let v = select::Viewport {
                rendered: &r,
                area,
                scroll: (self.scroll, self.scroll_row),
            };
            if !self.sel.begin_drag(from, &v, now) {
                return false;
            }
            // A drag past the top or bottom edge scrolls a row per event.
            if !end {
                self.scroll_toward(area, to);
            }
        }
        let v = select::Viewport {
            rendered: &r,
            area,
            scroll: (self.scroll, self.scroll_row),
        };
        self.sel.apply(g, &v, now)
    }

    /// Any non-pointer input ends a held drag's auto-scroll.
    pub fn stop_autoscroll(&mut self) {
        self.sel.stop_autoscroll();
    }

    fn scroll_toward(&mut self, area: Rect, cell: (u16, u16)) {
        match select::TextSelection::scroll_for(area, cell) {
            select::Scroll::Up => self.scroll_by(-1),
            select::Scroll::Down => self.scroll_by(1),
            select::Scroll::None => {}
        }
    }

    /// One auto-scroll step of a drag held past an edge, when due.
    fn autoscroll(&mut self, now: Instant) -> bool {
        if !self.rendering() {
            return false;
        }
        let Some(cell) = self.sel.due(now) else {
            return false;
        };
        let State::Ready(r) = &self.state else {
            return false;
        };
        let r = Arc::clone(r);
        let area = self.text_area();
        let before = (self.scroll, self.scroll_row);
        self.scroll_toward(area, cell);
        let v = select::Viewport {
            rendered: &r,
            area,
            scroll: (self.scroll, self.scroll_row),
        };
        self.sel.held(&v, now);
        (self.scroll, self.scroll_row) != before
    }

    /// The toast for a saved default (app side), from the engine's reply.
    pub fn saved_toast(category: Category, choice: &str) -> String {
        format!(
            "{} now renders with {} by default · config.toml",
            category_title_cap(category),
            name_of(choice)
        )
    }
}

/// `HTML`, `Images`: a category at the start of a sentence.
fn category_title_cap(c: Category) -> String {
    let t = match c {
        Category::RasterImage => "images",
        other => other.title(),
    };
    let mut chars = t.chars();
    chars
        .next()
        .map(|f| f.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// Test support for the host tools' snapshots.
#[cfg(test)]
impl RenderPane {
    /// Shows `msg` in the Render view in `state` (no engine round trip).
    pub(crate) fn show_for_test(&mut self, msg: &HttpMessage, state: State) {
        self.subject = Some(Subject {
            message: msg.clone(),
            url: None,
        });
        self.view = View::Render;
        self.state = state;
    }

    /// Sets a named, elapsed pending state (R5 MUST#2 snapshot).
    pub(crate) fn pending_for_test(&mut self, name: &str, elapsed: u64, timeout_secs: u64) {
        self.pending_name = Some(name.to_owned());
        self.pending_secs = elapsed;
        self.timeout = Duration::from_secs(timeout_secs);
    }
}

/// An HTML render with two warnings and a build note, for snapshots.
#[cfg(test)]
pub(crate) fn two_notices() -> Rendered {
    let mut text = hexe_core::render::StyledText::default();
    for l in [
        "<!doctype html>",
        "<title>Login</title>",
        "<h1>Welcome</h1>",
    ] {
        let mut t = TextLine::default();
        t.push(l, TextStyle::Plain);
        text.lines.push(t);
    }
    Rendered {
        category: Category::Html,
        renderer: hexe_core::render::TEXT_ID,
        renderer_name: "Decoded body",
        output: RenderOutput::Text(text),
        notes: vec![
            "Content-Type says image/png; the bytes look like HTML".into(),
            "Decoding stopped: corrupt gzip stream".into(),
        ],
        build_notes: vec!["HTML preview isn't in this build · showing the decoded body".into()],
        alternatives: vec![(hexe_core::render::TEXT_ID, "Decoded body")],
        decoded_len: 55,
        width: None,
    }
}

/// A `w × h` PNG render (a diagonal gradient with a dark disc), for the
/// R3 tool-frame snapshots.
#[cfg(test)]
pub(crate) fn picture_render(w: u32, h: u32) -> Rendered {
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    let (cx, cy, r) = (w as f64 / 2.0, h as f64 / 2.0, f64::from(w.min(h)) / 4.0);
    for y in 0..h {
        for x in 0..w {
            let v = u8::try_from((x + y) * 255 / (w + h).max(1)).unwrap_or(255);
            let inside = (f64::from(x) - cx).hypot(f64::from(y) - cy) < r;
            let px = if inside {
                [20, 20, 60, 255]
            } else {
                [255, v, 255 - v, 255]
            };
            rgba.extend_from_slice(&px);
        }
    }
    Rendered {
        category: Category::RasterImage,
        renderer: "image",
        renderer_name: "Image",
        output: RenderOutput::Pixels(hexe_core::render::PixelPage {
            id: hexe_core::render::image::next_pixel_id(),
            width: w,
            height: h,
            rgba,
            format: "PNG",
            source: (w, h),
            text_not_drawn: false,
            page: None,
        }),
        notes: Vec::new(),
        build_notes: Vec::new(),
        alternatives: vec![
            ("image", "Image"),
            (hexe_core::render::TEXT_ID, "Decoded body"),
        ],
        decoded_len: 0,
        width: None,
    }
}

#[cfg(test)]
mod tests;
