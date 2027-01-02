//! The built-in message editor (checklist C3): a self-contained widget that
//! Proxy, Recast, Ritual and every message viewer embed.
//!
//! # Model
//!
//! Raw bytes are authoritative. The editor owns an [`HttpMessage`]; what it
//! shows is a view computed by the core display map
//! ([`hexe_core::http::display`]): CRLF is one line break, tabs and wide
//! characters take their cell widths, and invalid UTF-8, control bytes and
//! invisible characters are drawn as `\xNN` / `\u{…}` escapes, one glyph per
//! byte. Every edit is a [`HttpMessage::replace_span`] on exact bytes, so the
//! rest of the message stays byte-identical. Nothing is fixed up behind the
//! user's back (C5): typed line breaks follow the head's (CRLF unless the
//! head is LF) or the body's own ending, pastes are normalised the same way,
//! and `Content-Length` changes only through [`Editor::fix_content_length`]
//! (`Fix Content-Length`, an explicit, undoable edit the user sees).
//!
//! Highlighting is read-time ([`highlight`]): regions, head tokens and C2
//! body tokens map to [`Syn`](crate::theme::Syn) theme tokens. Binary and
//! content-encoded bodies are shown as a read-only hex view; chunked bodies
//! as unhighlighted text with a caveat in the status row. Overlays
//! (injection points, search matches) are byte spans drawn on top of syntax
//! ([`Overlay`]).
//!
//! # Never blocking the UI thread
//!
//! Bodies over 256 KiB are highlighted off the UI thread ([`job`]): opening
//! one shows region-only colours (start-line, headers, plain body) until the
//! body tokens arrive; typing shifts the existing runs (head edits rebuild
//! the head's runs at once) and re-highlights once typing pauses. Long lines
//! are laid out lazily ([`layout`]), so frames, resizes and keystrokes cost
//! what is on screen, not the length of the line.
//!
//! # Embedding
//!
//! ```text
//! // state
//! let mut ed = Editor::new(msg);                 // or .with_options(...)
//! // input: every Action the focused (or hovered, for the wheel) editor gets
//! match ed.handle(&action) { EditorOutcome::Edited => mark_dirty(), … }
//! // timer: REQUIRED. Delivers background highlighting and drives drag
//! // auto-scroll; wake up at ed.next_deadline() (or on the app tick).
//! if ed.tick() { redraw() }
//! // render (pure): returns geometry + the caret position
//! let view = ed.render(area, frame.buffer_mut(), &theme, focused);
//! if focused { if let Some(p) = view.cursor { frame.set_cursor_position(p) } }
//! // after the frame: hand the geometry back for mouse mapping and paging
//! ed.set_view(view);
//! ```
//!
//! Hosts **must** call [`Editor::tick`] from the app timer (at the latest
//! by [`Editor::next_deadline`]); without it a large body keeps its
//! region-only colours and a drag held outside the view does not scroll.
//! The host routes mouse actions whose pointer lies in [`EditorView::area`]
//! (wheel: the hovered editor, per the UX spec), keeps `[editor]` innermost
//! in the focus chain, and reads [`Editor::selection`] for send-to-tool
//! actions. A bordered host may set `show_status = false` and draw
//! [`EditorStatus::line`] in its bottom border instead.

#![allow(dead_code)] // Embedded by Proxy (B5), Recast (D1) and Ritual (F1).

#[cfg(test)]
mod c5_tests;
mod handle;
pub(crate) mod highlight;
mod history;
mod job;
mod layout;
mod pretty;
#[cfg(test)]
mod pretty_tests;
#[cfg(test)]
mod qa_tests;
mod render;
mod status;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod typed_tests;
pub mod vim;

use std::time::{Duration, Instant};

use hexe_core::http::{
    BodyKind, Bom, DisplayOptions, EditSource, HttpError, HttpMessage, LineIndex, Span,
};
use ratatui::layout::{Position, Rect};
use ratatui::style::Style;

use self::highlight::Runs;
use self::history::{Caret, EditKind, History, Record};
use self::job::{HighlightJob, JobPoll};
use self::layout::{Anchor, Layout, RowCache, CHECKPOINT_KEY};
use self::pretty::Pretty;
pub use self::pretty::PrettyMiss;
pub use self::status::EditorStatus;
use self::status::{Caveat, DetectionLabel};

/// Default tab width in cells.
pub const DEFAULT_TAB_WIDTH: usize = hexe_core::http::display::DEFAULT_TAB_WIDTH;

/// Editor display and behaviour switches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditorOptions {
    /// Show the line-number gutter.
    pub line_numbers: bool,
    /// Soft-wrap long lines at the pane width.
    pub wrap: bool,
    /// Tab stop distance in cells.
    pub tab_width: usize,
    /// Rows per mouse wheel notch (`[mouse] scroll_lines`).
    pub scroll_lines: u16,
    /// Refuse every edit (response viewers).
    pub read_only: bool,
    /// Show the position/encoding row at the bottom (only drawn when the
    /// editor is at least [`MIN_STATUS_HEIGHT`] rows tall).
    pub show_status: bool,
    /// How the bytes are read: as an HTTP message (the default), as plain
    /// text, or as a hex dump (Transmuter panels, G2).
    pub mode: ViewMode,
    /// Give insertion points with nothing in them a cell of their own
    /// (`¤`). Text wraps narrower by as many cells, so only a host whose
    /// points stay (Ritual's template) asks for it: where they come and go
    /// (the reveal) the text would move.
    pub mark_empty_points: bool,
    /// The user's own text: what is selected in it is not offered to
    /// plugins or to the Apprentice ([`Editor::shared_selection`]).
    pub private: bool,
    /// Draw a JSON or XML body indented, one member per line (the pretty
    /// view, HTTP mode only). A layout of the same bytes: offsets keep
    /// their meaning, and typing is refused while it is on.
    pub pretty: bool,
    /// The text is no HTTP message: a pasted line break stays as it is, and
    /// a typed one is like the first in the text (LF when there is none).
    /// Otherwise everything up to the first empty line is a head and gets
    /// that head's line ends.
    pub plain_breaks: bool,
    /// Vim's keys work here while the shared mode switch is on
    /// ([`vim::on`]). The default, so every editable message has them; a
    /// host whose text is no message (the Transmuter, a finding's note)
    /// opts out. A read-only editor is never modal.
    pub modal: bool,
}

/// How an editor reads its bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ViewMode {
    /// An HTTP message: start-line, headers and body, highlighted, binary
    /// bodies in hex.
    #[default]
    Http,
    /// Plain bytes: no parsing and no highlighting (non-UTF-8 still shows
    /// as `\xNN` escapes). Costs nothing per edit, whatever the size.
    Text,
    /// Every byte in the hex view (read-only, like a binary body).
    Hex,
}

impl Default for EditorOptions {
    fn default() -> Self {
        Self {
            line_numbers: true,
            wrap: false,
            tab_width: DEFAULT_TAB_WIDTH,
            scroll_lines: 3,
            read_only: false,
            show_status: true,
            mode: ViewMode::Http,
            mark_empty_points: false,
            private: false,
            pretty: false,
            plain_breaks: false,
            modal: true,
        }
    }
}

/// The status row is drawn only in editors at least this tall; smaller
/// panes use every row for content (UX spec §6).
pub const MIN_STATUS_HEIGHT: u16 = 6;

/// How an [`Overlay`] is drawn. Applied over syntax in this order: custom,
/// insertion, match, then the selection (theme.md §3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayKind {
    /// A Ritual/Scanner insertion point (`insertion` / `insertion_fg`).
    Insertion,
    /// A discovered candidate point in insertion-reveal mode (M6): an
    /// underlined accent; `hot` (hover / keyboard cursor) inverts it, `marked`
    /// adds bold. Distinct from [`OverlayKind::Insertion`] (committed Ritual
    /// positions) so the two read apart (menu-layout §4.5).
    Candidate {
        /// The point under the pointer or keyboard cursor.
        hot: bool,
        /// A point the user marked for a multi-point scan.
        marked: bool,
    },
    /// A search hit (`match` / `match_fg`).
    Match,
    /// A Recast group member's `{{name}}` placeholder (Q3, `recast.md`
    /// §B.4): underlined `info` when an earlier member captures it, bold
    /// underlined `warn` when not (the underline is the non-colour cue,
    /// bold the problem's). Display only.
    Placeholder {
        /// The value is there when this member is cast.
        captured: bool,
    },
    /// Any other marker, patched over the syntax style.
    Custom(Style),
    /// A Scry difference (H3), styled by the theme
    /// ([`Theme::diff_mark`](crate::theme::Theme::diff_mark)); `current` is
    /// the difference being shown.
    Change {
        /// What changed.
        kind: hexe_core::compare::ChangeKind,
        /// The difference stepped to last.
        current: bool,
    },
}

impl OverlayKind {
    /// An insertion point, set or offered.
    fn is_point(self) -> bool {
        matches!(self, Self::Insertion | Self::Candidate { .. })
    }
}

/// A styled byte span drawn on top of syntax (injection points, matches).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Overlay {
    /// Bytes covered.
    pub span: Span,
    /// How to draw them.
    pub kind: OverlayKind,
}

/// Why an edit was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejection {
    /// The editor is read-only.
    ReadOnly,
    /// The edit touches a body shown as hex (binary or content-encoded;
    /// read-only for now).
    BinaryBody,
    /// The action works on the selection and nothing is selected.
    NoSelection,
    /// A decoding conversion rejected the selected bytes.
    NotDecodable,
    /// Fix Content-Length: the length already matches the body.
    LengthMatches,
    /// Fix Content-Length: `Transfer-Encoding` frames the body.
    TransferEncoded,
    /// The pretty view is on: what a line break or an indent typed there
    /// would mean for the bytes is not visible.
    PrettyView,
    /// Vim's `.` with no single change to repeat.
    NoRepeat,
    /// Vim's `:`, which has no line here.
    NoCommandLine,
}

impl Rejection {
    /// Status/toast text.
    pub fn message(self) -> &'static str {
        match self {
            Rejection::ReadOnly => "Read-only message",
            Rejection::BinaryBody => "The hex view is read-only",
            Rejection::NoSelection => "Nothing selected",
            Rejection::NotDecodable => "Selection does not decode · unchanged",
            Rejection::LengthMatches => "Content-Length already matches the body",
            Rejection::TransferEncoded => "Transfer-Encoding frames the body · unchanged",
            Rejection::PrettyView => "The pretty view is read-only · edit in raw",
            Rejection::NoRepeat => "Nothing to repeat · . repeats one plain change",
            Rejection::NoCommandLine => "No : line here · use the command palette",
        }
    }
}

/// What [`Editor::handle`] did with an action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorOutcome {
    /// Not an editor action; the host may handle it.
    Ignored,
    /// Consumed (cursor, selection, scroll or view changed; bytes did not).
    Handled,
    /// The message bytes changed.
    Edited,
    /// An edit was refused; nothing changed.
    Rejected(Rejection),
}

/// Geometry of the last render, returned by [`Editor::render`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditorView {
    /// The whole editor area.
    pub area: Rect,
    /// The line-number gutter (zero width when hidden).
    pub gutter: Rect,
    /// The text area.
    pub text: Rect,
    /// The status row, if shown.
    pub status: Option<Rect>,
    /// The rows a host reserved under the text ([`Editor::set_footer_rows`]),
    /// if any; the editor leaves them blank for the host to draw.
    pub footer: Option<Rect>,
    /// Screen position of the caret, if visible.
    pub cursor: Option<Position>,
    /// The caret is a block the editor drew (vim's Normal and Visual): the
    /// host leaves the terminal's own caret off ([`Self::terminal_caret`]).
    pub block: bool,
    /// The vertical scroll bar this render drew (playtest A3), for the
    /// host's hit map ([`crate::hit::HitMap::note`] records it).
    pub vbar: Option<EditorBar>,
}

/// A scroll bar the editor drew: its track and where the view stands, in
/// lines without wrap and in bytes with it (a wrapped line may be taller
/// than the pane, and no row is counted to draw the bar).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EditorBar {
    /// The bar's column.
    pub track: Rect,
    /// Size of the content.
    pub total: u64,
    /// Size of the part in view.
    pub view: u64,
    /// Where the view starts.
    pub offset: u64,
}

impl EditorBar {
    /// The bar as the shared widget draws it. The owner is a placeholder:
    /// the host's hit map names the pane ([`crate::hit::HitMap::note`]).
    pub fn model(&self) -> crate::hit::ScrollBar {
        crate::hit::ScrollBar {
            owner: crate::hit::ScrollOwner::Overlay { part: 0 },
            axis: crate::hit::ScrollAxis::Vertical,
            total: self.total,
            view: self.view,
            offset: self.offset,
            goto: None,
            jump: false,
        }
    }
}

/// The narrowest text area that still gives a column to the scroll bar.
const MIN_BAR_TEXT: u16 = 12;

/// A wrapped editor's scroll bar scale ([`Editor::wrap_scale`]): estimated
/// rows on the bar, the byte at the top of the view in the editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct WrapScale {
    /// Estimated rows of the whole message (more than `view`).
    total: u64,
    /// Rows in view.
    view: u64,
    /// The byte at the top of the view when the last row is at the bottom.
    max_byte: usize,
}

impl WrapScale {
    /// `a * b / c` rounded down, without overflow (0 when `c` is 0).
    fn scale(a: u64, b: u64, c: u64) -> u64 {
        if c == 0 {
            return 0;
        }
        u64::try_from(u128::from(a) * u128::from(b) / u128::from(c)).unwrap_or(u64::MAX)
    }

    /// The furthest bar offset.
    fn max_offset(&self) -> u64 {
        self.total.saturating_sub(self.view)
    }

    /// The bar offset of a view whose top row starts at `byte`.
    fn offset_of(&self, byte: usize) -> u64 {
        let max_byte = u64::try_from(self.max_byte).unwrap_or(u64::MAX);
        let byte = u64::try_from(byte).unwrap_or(u64::MAX).min(max_byte);
        Self::scale(byte, self.max_offset(), max_byte)
    }

    /// The byte a bar offset asks to show at the top.
    fn byte_of(&self, offset: u64) -> usize {
        let max_byte = u64::try_from(self.max_byte).unwrap_or(u64::MAX);
        let max = self.max_offset();
        let b = if offset >= max {
            max_byte
        } else {
            Self::scale(offset, max_byte, max)
        };
        usize::try_from(b).unwrap_or(usize::MAX)
    }
}

impl EditorView {
    /// Where the host puts the terminal's caret while the editor has the
    /// focus: none where the editor drew a block.
    pub fn terminal_caret(&self) -> Option<Position> {
        self.cursor.filter(|_| !self.block)
    }
}

impl Default for EditorView {
    fn default() -> Self {
        let area = Rect::new(0, 0, 80, 24);
        Self {
            area,
            gutter: Rect::new(0, 0, 0, 23),
            text: Rect::new(0, 0, 80, 23),
            status: Some(Rect::new(0, 23, 80, 1)),
            footer: None,
            cursor: None,
            block: false,
            vbar: None,
        }
    }
}

/// How the body is shown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct BodyView {
    /// Offset where the hex view starts (binary and encoded bodies).
    hex_start: Option<usize>,
    /// Whether C2 body tokens are used for highlighting.
    tokens: bool,
    /// Why the view differs from a plain read.
    caveat: Option<Caveat>,
}

/// An in-progress mouse drag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DragState {
    /// Screen cell where the button went down.
    from: (u16, u16),
    /// Byte offset under it when the drag started.
    anchor: usize,
    /// Last pointer cell, while it is above or below the text area (the
    /// timer keeps scrolling while the mouse is held still there).
    outside: Option<(u16, u16)>,
    /// When the view last auto-scrolled.
    scrolled_at: Instant,
}

/// The message editor widget. See the [module docs](self).
pub struct Editor {
    msg: HttpMessage,
    lines: LineIndex,
    body: BodyView,
    runs: Runs,
    detection: DetectionLabel,
    /// The pretty view's lines, or why there are none.
    pretty: Pretty,
    opts: EditorOptions,
    cursor: usize,
    anchor: Option<usize>,
    goal_x: Option<usize>,
    top: Anchor,
    hcol: usize,
    view: EditorView,
    history: History,
    expand_stack: Vec<Span>,
    overlays: Vec<Overlay>,
    /// Offsets of the empty insertion points among `overlays` (sorted):
    /// each has a cell of its own, else it could not be seen.
    empty_points: Vec<usize>,
    cache: RowCache,
    drag: Option<DragState>,
    /// Bumped by every change of the bytes; tags highlight jobs.
    gen: u64,
    /// Set while syntax runs are approximations (region-only after opening
    /// a large body, or shifted while typing in one).
    stale_since: Option<Instant>,
    /// Re-highlight without waiting for a pause (just opened).
    restyle_now: bool,
    /// `msg`'s body-token cache is filled (or cheap to fill): false for a
    /// large body until its background highlight lands.
    tokens_warm: bool,
    /// The running background highlight, if any.
    job: Option<HighlightJob>,
    /// When [`Editor::tick`] last looked at it.
    polled: Instant,
    /// Body start as of the last refresh or edit (pre-edit reference).
    body_start: usize,
    /// Change marks (Q3): sorted 0-based lines drawn with `▎` in the
    /// gutter's last column; set by the host, never derived here.
    line_marks: Option<std::sync::Arc<Vec<usize>>>,
    /// Host-owned marks drawn under the overlays (Recast's `{{name}}`
    /// placeholders): kept apart so a tool replacing its overlays (the
    /// insertion reveal) never erases them. Sorted by start; display only.
    marks: Vec<Overlay>,
    /// Find hits (the message role's bottom bar, F5): sorted, none
    /// overlapping, drawn over the overlays as search hits; a layer of its
    /// own so neither the host's marks nor its overlays are replaced.
    hits: Vec<Span>,
    /// The current hit (an index into `hits`), drawn stronger.
    hit_at: Option<usize>,
    /// Bumped by every change of the bytes (an edit, undo, a new message):
    /// what a find compares to know its hits are of other bytes.
    revision: u64,
    /// Rows reserved under the text and above the status row for a host's
    /// strip (SC4 insertion Structural strip); zero by default.
    footer_rows: u16,
    /// This editor's place in vim's grammar ([`vim`]).
    vim: vim::VimState,
    /// What the last key asks of the app ([`Editor::take_ask`], through a
    /// shared reference: the app only borrows the focused editor). A mutex
    /// because an editor is `Sync`; nothing contends for it.
    ask: std::sync::Mutex<Option<vim::Ask>>,
}

/// Summary only: the derived form would print every syntax run.
impl std::fmt::Debug for Editor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Editor")
            .field("msg", &self.msg)
            .field("cursor", &self.cursor)
            .field("anchor", &self.anchor)
            .field("opts", &self.opts)
            .field("runs", &self.runs.len())
            .field("overlays", &self.overlays.len())
            .field("highlight_pending", &self.stale_since.is_some())
            .finish_non_exhaustive()
    }
}

/// Bodies larger than this are highlighted off the UI thread, and typing in
/// them shifts runs instead of re-tokenizing.
const LIVE_HIGHLIGHT_BYTES: usize = 256 * 1024;

/// Above this message size, a run of ordinary keystrokes (typing, backspace,
/// delete) defers its re-highlight — shifting the existing runs now and
/// re-tokenizing once typing pauses — the way a large body already does,
/// instead of re-tokenizing the whole message on every key. Without it,
/// typing a long line is quadratic and blocks the UI thread (QA-940).
/// Smaller messages re-highlight synchronously: exact at once and cheap.
const LIVE_TYPING_DEFER_BYTES: usize = 4 * 1024;

// Counts full body re-tokenizations on the current thread (QA-940
// amortization test). Bumped by `job::compute`, read by the editor's perf
// tests; thread-local so parallel tests never interfere (the tested path runs
// the job synchronously on the test thread).
#[cfg(test)]
thread_local! {
    pub(crate) static TOKENIZE_CALLS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

// Counts `Editor::geometry` calls on the current thread (playtest A2: a
// drag event works its geometry out once).
#[cfg(test)]
thread_local! {
    pub(crate) static GEOMETRY_CALLS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Records one full body re-tokenization (test instrumentation).
#[cfg(test)]
pub(crate) fn note_tokenize() {
    TOKENIZE_CALLS.with(|c| c.set(c.get() + 1));
}

/// How long typing must pause before a deferred re-highlight starts.
const RESTYLE_AFTER: Duration = Duration::from_millis(300);

/// How often a host should poll a running highlight job.
const POLL_EVERY: Duration = Duration::from_millis(16);

/// Auto-scroll interval while a drag is held above or below the view (the
/// Render view's text selection uses the same one, UX E6 fold 6).
pub(crate) const AUTOSCROLL_EVERY: Duration = Duration::from_millis(50);

/// Heads longer than this are not re-highlighted synchronously while typing
/// in a large message (only shifted, like the body).
const HEAD_REBUILD_LIMIT: usize = 64 * 1024;

/// Areas of the editor for a given outer area and options.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Geometry {
    gutter: Rect,
    text: Rect,
    /// The scroll bar's column, right of the text, when the content may
    /// not fit (A3). It is kept out of the text so the bar never hides a
    /// byte and a wrapped line never reflows under a moving thumb.
    vbar: Option<Rect>,
    status: Option<Rect>,
    footer: Option<Rect>,
}

impl Editor {
    /// An editor over `msg` with default options. Never blocks on a large
    /// body: its tokens are computed in the background (see
    /// [`tick`](Self::tick)).
    pub fn new(msg: HttpMessage) -> Self {
        let lines = LineIndex::new(msg.as_bytes());
        let mut ed = Self {
            msg,
            lines,
            body: BodyView::default(),
            runs: Vec::new(),
            detection: DetectionLabel::default(),
            pretty: Pretty::Off,
            opts: EditorOptions::default(),
            cursor: 0,
            anchor: None,
            goal_x: None,
            top: Anchor::default(),
            hcol: 0,
            view: EditorView::default(),
            history: History::default(),
            expand_stack: Vec::new(),
            overlays: Vec::new(),
            empty_points: Vec::new(),
            cache: RowCache::new(),
            drag: None,
            gen: 0,
            stale_since: None,
            restyle_now: false,
            tokens_warm: false,
            job: None,
            polled: Instant::now(),
            body_start: 0,
            line_marks: None,
            marks: Vec::new(),
            hits: Vec::new(),
            hit_at: None,
            revision: 0,
            footer_rows: 0,
            vim: vim::VimState::default(),
            ask: std::sync::Mutex::new(None),
        };
        ed.refresh();
        ed
    }

    /// Builder: sets the options.
    pub fn with_options(mut self, opts: EditorOptions) -> Self {
        self.set_options(opts);
        self
    }

    /// The message being edited (authoritative bytes).
    pub fn message(&self) -> &HttpMessage {
        &self.msg
    }

    /// Replaces the message: resets the cursor, scroll, selection, undo
    /// history and overlays.
    pub fn set_message(&mut self, msg: HttpMessage) {
        self.lines = LineIndex::new(msg.as_bytes());
        self.msg = msg;
        self.pretty = Pretty::Off;
        self.cursor = 0;
        self.anchor = None;
        self.goal_x = None;
        self.top = Anchor::default();
        self.hcol = 0;
        self.history = History::default();
        self.vim = vim::VimState::default();
        self.expand_stack.clear();
        self.overlays.clear();
        self.empty_points.clear();
        self.marks.clear();
        self.hits.clear();
        self.hit_at = None;
        self.revision = self.revision.wrapping_add(1);
        self.cache.clear();
        self.drag = None;
        self.refresh();
    }

    /// Current options.
    pub fn options(&self) -> EditorOptions {
        self.opts
    }

    /// Changes the options (keeps the cursor visible).
    pub fn set_options(&mut self, opts: EditorOptions) {
        if opts.tab_width != self.opts.tab_width {
            self.cache.clear();
        }
        let remode = opts.mode != self.opts.mode || opts.pretty != self.opts.pretty;
        // The byte at the top of the view: a view with other lines opens
        // at the same place.
        let at_top = (opts.pretty != self.opts.pretty).then(|| self.top_byte());
        self.opts = opts;
        if remode {
            self.cache.clear();
            self.refresh();
        }
        if opts.wrap {
            self.hcol = 0;
        }
        self.sync_cache_mode();
        self.top = match at_top {
            Some(byte) => self.layout().anchor_of(byte),
            None => self.layout().clamp(Anchor {
                line: self.top.line,
                sub: 0,
            }),
        };
        self.ensure_visible();
    }

    /// The first byte in view.
    fn top_byte(&self) -> usize {
        let lay = self.layout();
        lay.row(lay.clamp(self.top)).map_or(0, |r| r.start)
    }

    /// True while the body is drawn in the pretty view.
    pub fn pretty_shown(&self) -> bool {
        self.pretty.map().is_some()
    }

    /// Why the body is drawn raw although the pretty view is on.
    pub fn pretty_miss(&self) -> Option<PrettyMiss> {
        match &self.pretty {
            Pretty::Missed(m) => Some(*m),
            _ => None,
        }
    }

    /// Byte offset of the caret.
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// The selection as a byte span (`None` when empty). `ctrl+r` /
    /// `ctrl+i` act on exactly these bytes.
    pub fn selection(&self) -> Option<Span> {
        let a = self.anchor?;
        (a != self.cursor).then(|| Span::new(a.min(self.cursor), a.max(self.cursor)))
    }

    /// True if wrapping is on and a line of the message (its first 64 KiB)
    /// is longer than the text area: a long line wraps (the Q8 wrap tip).
    pub fn wraps_a_line(&self) -> bool {
        let width = usize::from(self.view.text.width);
        if !self.opts.wrap || width == 0 {
            return false;
        }
        let bytes = self.msg.as_bytes();
        let head = bytes.get(..bytes.len().min(64 * 1024)).unwrap_or(bytes);
        head.split(|b| *b == b'\n').any(|l| l.len() > width)
    }

    /// The selected bytes (empty when nothing is selected).
    pub fn selected_bytes(&self) -> &[u8] {
        self.selection().map_or(&[][..], |s| self.msg.span_bytes(s))
    }

    /// The selection as plugins and the Apprentice may read it: `None` in a
    /// private editor ([`EditorOptions::private`]), as when nothing is
    /// selected.
    pub fn shared_selection(&self) -> Option<(Span, &[u8])> {
        let span = self.selection().filter(|_| !self.opts.private)?;
        Some((span, self.msg.span_bytes(span)))
    }

    /// Moves the caret (clears the selection) and scrolls it into view.
    pub fn set_cursor(&mut self, offset: usize) {
        self.move_to(offset, false);
    }

    /// Selects `span` (caret at its end) and scrolls it into view.
    pub fn set_selection(&mut self, span: Span) {
        let len = self.msg.len();
        let start = self.snap(span.start.min(len));
        let end = self.snap(span.end.min(len));
        self.anchor = Some(start);
        self.cursor = end;
        self.goal_x = None;
        self.history.close_group();
        self.ensure_visible();
    }

    /// Sets the change marks: sorted 0-based line numbers drawn with `▎`
    /// (in `warn`) in the gutter's last column (Q3, Recast's original
    /// bytes). `None` draws none. Display only; the bytes are untouched.
    pub fn set_line_marks(&mut self, marks: Option<std::sync::Arc<Vec<usize>>>) {
        self.line_marks = marks;
    }

    /// The change marks, if any.
    pub fn line_marks(&self) -> Option<&[usize]> {
        self.line_marks.as_deref().map(Vec::as_slice)
    }

    /// Reserves `rows` under the text, above the status row, for the host to
    /// draw in ([`EditorView::footer`]); `0` gives them back to the text.
    pub fn set_footer_rows(&mut self, rows: u16) {
        self.footer_rows = rows;
    }

    /// Sets the host's marks (see the `marks` field): spans clamped to the
    /// buffer, drawn under [`Self::overlays`]. They follow edits as
    /// overlays do until the host sets them again.
    pub fn set_marks(&mut self, marks: Vec<Overlay>) {
        let len = self.msg.len();
        self.marks = marks
            .into_iter()
            .map(|o| Overlay {
                span: Span::new(o.span.start.min(len), o.span.end.min(len)),
                kind: o.kind,
            })
            .collect();
        self.marks.sort_by_key(|o| (o.span.start, o.span.end));
    }

    /// Sets the find hits (see the `hits` field) and the current one:
    /// `hits` sorted and not overlapping, as a find returns them; spans
    /// past the buffer are dropped. Read-time only (rule 2). They follow
    /// edits until they are set again.
    pub fn set_hits(&mut self, hits: &[Span], current: Option<usize>) {
        let len = self.msg.len();
        self.hits = hits
            .iter()
            .copied()
            .take_while(|s| s.end <= len)
            .filter(|s| !s.is_empty())
            .collect();
        self.hit_at = current.filter(|i| *i < self.hits.len());
    }

    /// The find hits and the current one.
    pub fn hits(&self) -> (&[Span], Option<usize>) {
        (&self.hits, self.hit_at)
    }

    /// A counter every change of the bytes bumps.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The host's marks.
    pub fn marks(&self) -> &[Overlay] {
        &self.marks
    }

    /// Current overlays.
    pub fn overlays(&self) -> &[Overlay] {
        &self.overlays
    }

    /// Replaces the overlays (spans are clamped to the buffer). Overlays
    /// follow edits: text typed inside one grows it, text typed at either
    /// edge does not.
    pub fn set_overlays(&mut self, overlays: Vec<Overlay>) {
        let len = self.msg.len();
        self.overlays = overlays
            .into_iter()
            .map(|o| Overlay {
                span: Span::new(o.span.start.min(len), o.span.end.min(len)),
                kind: o.kind,
            })
            .collect();
        self.overlays.sort_by_key(|o| (o.span.start, o.span.end));
        self.find_empty_points();
    }

    fn find_empty_points(&mut self) {
        self.empty_points = self
            .overlays
            .iter()
            .filter(|o| o.span.is_empty() && o.kind.is_point())
            .map(|o| o.span.start)
            .collect();
        self.empty_points.dedup();
    }

    /// The empty points drawn in text `width` cells wide: at most a quarter
    /// of a row, so the text keeps its place.
    fn points_for(&self, width: usize) -> &[usize] {
        let most = if self.opts.mark_empty_points {
            width / 4
        } else {
            0
        };
        let n = self.empty_points.len().min(most);
        self.empty_points.get(..n).unwrap_or_default()
    }

    /// The cells text wraps at in a view `text_width` wide.
    fn wrap_width(&self, text_width: u16) -> usize {
        let w = usize::from(text_width);
        (w - self.points_for(w).len()).max(1)
    }

    /// Replaces `span` with `bytes` as one undoable edit, for tools (C5
    /// Content-Length fix, smart paste). Bypasses read-only and hex
    /// protection: the caller decides. The caret moves after the new bytes.
    /// They are never variables of the user's, other than those replaced
    /// ([`EditSource::Built`]).
    pub fn apply_edit(&mut self, span: Span, bytes: &[u8]) -> Result<(), HttpError> {
        self.apply_edit_as(span, bytes, EditSource::Built)
    }

    /// [`apply_edit`](Self::apply_edit), `source` saying whose text `bytes`
    /// is.
    fn apply_edit_as(
        &mut self,
        span: Span,
        bytes: &[u8],
        source: EditSource,
    ) -> Result<(), HttpError> {
        let before = self.caret();
        let removed = self.msg.span_bytes(span).to_vec();
        let typed = self.msg.typed_spans().to_vec();
        self.msg.replace_as(span, bytes, source)?;
        self.after_edit(span, bytes.len(), EditKind::Other);
        self.cursor = self.snap(span.start + bytes.len());
        self.anchor = None;
        self.history.record(Record {
            at: span.start,
            removed,
            inserted: bytes.to_vec(),
            before,
            after: self.caret(),
            kind: EditKind::Other,
            joined: false,
            typed: (typed, self.msg.typed_spans().to_vec()),
        });
        self.history.close_group();
        self.ensure_visible();
        Ok(())
    }

    /// Replaces the selection with `t` applied to it, as one undoable edit
    /// that leaves the result selected (so a second conversion chains and
    /// undo restores the original selection). Refused when read-only, in
    /// the hex view, with nothing selected, or when `t` cannot decode the
    /// bytes.
    pub fn convert(&mut self, t: hexe_core::transmuter::Transform) -> EditorOutcome {
        if self.opts.read_only {
            return EditorOutcome::Rejected(Rejection::ReadOnly);
        }
        let Some(sel) = self.selection() else {
            return EditorOutcome::Rejected(Rejection::NoSelection);
        };
        if self.body.hex_start.is_some_and(|h| sel.end > h) {
            return EditorOutcome::Rejected(Rejection::BinaryBody);
        }
        let removed = self.msg.span_bytes(sel).to_vec();
        let Ok(out) = t.apply(&removed) else {
            return EditorOutcome::Rejected(Rejection::NotDecodable);
        };
        if out == removed {
            return EditorOutcome::Handled;
        }
        let before = self.caret();
        let typed = self.msg.typed_spans().to_vec();
        if self.msg.replace_as(sel, &out, EditSource::Derived).is_err() {
            return EditorOutcome::Handled;
        }
        self.after_edit(sel, out.len(), EditKind::Other);
        self.anchor = Some(self.snap(sel.start));
        self.cursor = self.snap(sel.start + out.len());
        self.history.record(Record {
            at: sel.start,
            removed,
            inserted: out,
            before,
            after: self.caret(),
            kind: EditKind::Other,
            joined: false,
            typed: (typed, self.msg.typed_spans().to_vec()),
        });
        self.history.close_group();
        self.ensure_visible();
        EditorOutcome::Edited
    }

    /// Replaces `span` with `bytes` as one undoable edit that leaves the new
    /// bytes selected (Q4 Cast Settings' Edit decoded and Transmute…, the
    /// selection transform Cauldron N4 reuses): no other byte changes and
    /// `Ctrl+Z` restores the old bytes with the old selection. Refused like
    /// typing: read-only editors and spans reaching into the hex view; a
    /// span past the end changes nothing.
    /// The bytes count as made from the ones replaced
    /// ([`EditSource::Derived`]).
    pub fn replace_selection(&mut self, span: Span, bytes: &[u8]) -> EditorOutcome {
        self.replace_selection_as(span, bytes, EditSource::Derived)
    }

    /// [`replace_selection`](Self::replace_selection), `source` saying whose
    /// text `bytes` is.
    pub fn replace_selection_as(
        &mut self,
        span: Span,
        bytes: &[u8],
        source: EditSource,
    ) -> EditorOutcome {
        if self.opts.read_only {
            return EditorOutcome::Rejected(Rejection::ReadOnly);
        }
        if span.end > self.msg.len() || span.start > span.end {
            return EditorOutcome::Handled;
        }
        if self.body.hex_start.is_some_and(|h| span.end > h) {
            return EditorOutcome::Rejected(Rejection::BinaryBody);
        }
        let removed = self.msg.span_bytes(span).to_vec();
        if removed == bytes {
            return EditorOutcome::Handled;
        }
        let before = self.caret();
        let typed = self.msg.typed_spans().to_vec();
        if self.msg.replace_as(span, bytes, source).is_err() {
            return EditorOutcome::Handled;
        }
        self.after_edit(span, bytes.len(), EditKind::Other);
        self.anchor = Some(self.snap(span.start));
        self.cursor = self.snap(span.start + bytes.len());
        self.history.close_group();
        self.history.record(Record {
            at: span.start,
            removed,
            inserted: bytes.to_vec(),
            before,
            after: self.caret(),
            kind: EditKind::Other,
            joined: false,
            typed: (typed, self.msg.typed_spans().to_vec()),
        });
        self.history.close_group();
        self.ensure_visible();
        EditorOutcome::Edited
    }

    /// A right press at screen cell (`col`, `row`): a press outside the
    /// selection moves the caret there (dropping the selection), one
    /// inside keeps it, so the menu acts on what was selected (UX A3
    /// review #11). False if the cell is not over the text.
    pub fn point_at(&mut self, col: u16, row: u16) -> bool {
        let Some(off) = self.offset_at_cell(col, row, false) else {
            return false;
        };
        let inside = self
            .selection()
            .is_some_and(|s| s.start <= off && off <= s.end);
        if !inside {
            self.drag = None;
            self.goal_x = None;
            self.move_to(off, false);
        }
        true
    }

    /// Where the caret was drawn in the last frame, if visible: a
    /// keyboard-opened menu appears below it.
    pub fn caret_cell(&self) -> Option<Position> {
        self.view.cursor
    }

    /// Screen rectangles covering `spans` in the last-rendered view (M6
    /// insertion-mode hit regions). Each returned `(index, rect)` is a visible
    /// cell-run of `spans[index]` on one row; a span wrapped or scrolled across
    /// rows yields several rects sharing its index, and a span fully off-screen
    /// yields none. Cells are resolved through the same inverse mapping clicks
    /// use ([`offset_at_cell`](Self::offset_at_cell)), so wrap and horizontal
    /// scroll are handled without a second layout pass.
    pub fn point_cells(&self, spans: &[Span]) -> Vec<(usize, Rect)> {
        let text = self.view.text;
        if text.is_empty() || spans.is_empty() {
            return Vec::new();
        }
        let owner = |off: usize| -> Option<usize> {
            spans
                .iter()
                .position(|s| !s.is_empty() && s.start <= off && off < s.end)
        };
        // QA-2775: one walk down the rows (what `offset_at_cell` does per
        // cell), so the cost is the cells, not cells × rows.
        let g = self.geometry(self.view.area);
        let lay = self.layout_for(g.text.width);
        let hcol = if self.opts.wrap { 0 } else { self.hcol };
        let mut at = Some(lay.clamp(self.top));
        let mut out: Vec<(usize, Rect)> = Vec::new();
        for y in text.y..text.bottom() {
            let row = at.map(|a| lay.row(a));
            at = at.and_then(|a| lay.next(a));
            // One run per row: the point owning the current cell, where it began.
            let mut run: Option<(usize, u16)> = None;
            let flush = |out: &mut Vec<(usize, Rect)>, run: Option<(usize, u16)>, end_x: u16| {
                if let Some((idx, start_x)) = run {
                    out.push((idx, Rect::new(start_x, y, end_x - start_x, 1)));
                }
            };
            for x in text.x..text.right() {
                let off = match &row {
                    // The pretty view's empty cells are no part of a span.
                    Some(Some(r))
                        if self.pretty_shown()
                            && !lay.covers(r, usize::from(x.saturating_sub(g.text.x)) + hcol) =>
                    {
                        None
                    }
                    // Past the last row: the end of the message.
                    None => Some(self.msg.len()),
                    Some(None) => None,
                    Some(Some(r)) if x < g.text.x => Some(r.start),
                    Some(Some(r)) => Some(lay.offset_at_x(r, usize::from(x - g.text.x) + hcol)),
                };
                let here = off.and_then(owner);
                match (run, here) {
                    (Some((idx, _)), Some(cur)) if idx == cur => {}
                    (prev, cur) => {
                        flush(&mut out, prev, x);
                        run = cur.map(|idx| (idx, x));
                    }
                }
            }
            flush(&mut out, run, text.right());
        }
        out
    }

    /// Makes the recorded `{{name}}` at the caret a variable, else the
    /// first one in the message, as one undoable edit that changes no byte:
    /// its name, or `None` when every name is the user's already. Recorded
    /// text is never a variable by itself
    /// ([`HttpMessage::variables`]).
    pub fn make_variable(&mut self) -> Option<String> {
        if self.opts.read_only {
            return None;
        }
        let at = self.cursor;
        let (span, name) = {
            let found = self.msg.plain_names();
            let p = found
                .iter()
                .find(|p| p.span.start <= at && at <= p.span.end)
                .or(found.first())?;
            (Span::new(p.span.start, p.span.end), p.name.to_owned())
        };
        let bytes = self.msg.span_bytes(span).to_vec();
        self.apply_edit_as(span, &bytes, EditSource::User).ok()?;
        Some(name)
    }

    /// Inserts `bytes` at the caret, or over the selection, as one
    /// undoable edit; the caret ends after them (K6: an Oracle
    /// payload). Refused like typing: read-only editors and the hex view.
    pub fn insert_text(&mut self, bytes: &[u8]) -> EditorOutcome {
        let span = self
            .selection()
            .unwrap_or_else(|| Span::new(self.cursor, self.cursor));
        self.history.close_group();
        let out = self.edit(span, bytes.to_vec(), EditKind::Other);
        self.history.close_group();
        out
    }

    /// Rewrites `Content-Length` to the body length (C5, opt-in: only on
    /// the user's request or a host's per-tab switch) as one undoable edit
    /// over just the bytes that change. The caret and selection stay on the
    /// same bytes. Refused when read-only, when the length already matches
    /// and when `Transfer-Encoding` frames the body. Works with a hex-view
    /// body: only the head changes.
    pub fn fix_content_length(&mut self) -> EditorOutcome {
        if self.opts.mode != ViewMode::Http {
            // Plain bytes (a WebSocket payload, a Transmuter panel).
            return EditorOutcome::Ignored;
        }
        if self.opts.read_only {
            return EditorOutcome::Rejected(Rejection::ReadOnly);
        }
        if self.msg.content_length_mismatch().is_none() {
            return EditorOutcome::Rejected(if self.msg.header("transfer-encoding").is_some() {
                Rejection::TransferEncoded
            } else {
                Rejection::LengthMatches
            });
        }
        let fixed = match self.msg.with_updated_content_length() {
            Ok(m) => m,
            Err(e) => {
                tracing::warn!(error = %e, "Content-Length fix not applied");
                return EditorOutcome::Handled;
            }
        };
        let (old, new) = (self.msg.as_bytes(), fixed.as_bytes());
        let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
        let room = old.len().min(new.len()) - prefix;
        let suffix = old
            .iter()
            .rev()
            .zip(new.iter().rev())
            .take(room)
            .take_while(|(a, b)| a == b)
            .count();
        let span = Span::new(prefix, old.len() - suffix);
        let Some(bytes) = new.get(prefix..new.len() - suffix).map(<[u8]>::to_vec) else {
            return EditorOutcome::Handled;
        };
        let shift = |o: usize| {
            if o >= span.end {
                o - span.len() + bytes.len()
            } else {
                o.min(span.start)
            }
        };
        let (cursor, anchor) = (shift(self.cursor), self.anchor.map(shift));
        let before = self.caret();
        let removed = self.msg.span_bytes(span).to_vec();
        let typed = self.msg.typed_spans().to_vec();
        if self
            .msg
            .replace_as(span, &bytes, EditSource::Derived)
            .is_err()
        {
            return EditorOutcome::Handled;
        }
        self.after_edit(span, bytes.len(), EditKind::Other);
        self.cursor = self.snap(cursor);
        self.anchor = anchor.map(|a| self.snap(a)).filter(|a| *a != self.cursor);
        self.history.close_group();
        self.history.record(Record {
            at: span.start,
            removed,
            inserted: bytes,
            before,
            after: self.caret(),
            kind: EditKind::Other,
            joined: false,
            typed: (typed, self.msg.typed_spans().to_vec()),
        });
        self.history.close_group();
        EditorOutcome::Edited
    }

    /// True while the pretty view is switched on (drawn or not: a body
    /// that becomes well-formed while typing must not change under the
    /// caret).
    fn pretty_on(&self) -> bool {
        self.opts.pretty && self.opts.mode == ViewMode::Http
    }

    /// Why [`insert_text`](Self::insert_text) would be refused here now.
    pub fn insert_refusal(&self) -> Option<Rejection> {
        if self.opts.read_only {
            return Some(Rejection::ReadOnly);
        }
        if self.pretty_on() {
            return Some(Rejection::PrettyView);
        }
        let span = self
            .selection()
            .unwrap_or_else(|| Span::new(self.cursor, self.cursor));
        match self.body.hex_start {
            Some(h) if span.start >= h || span.end > h => Some(Rejection::BinaryBody),
            _ => None,
        }
    }

    /// Why the message may not be handed to an external editor (C4):
    /// read-only editors and hex-view bodies refuse, like typing does.
    pub fn external_refusal(&self) -> Option<Rejection> {
        if self.opts.read_only {
            Some(Rejection::ReadOnly)
        } else if self.body.hex_start.is_some() {
            Some(Rejection::BinaryBody)
        } else {
            None
        }
    }

    /// Replaces the whole message with `bytes` (what an external editor
    /// saved) as one undoable edit. Only the changed lines are replaced, so
    /// overlays on untouched lines survive and undo restores the exact
    /// previous bytes. Refused like [`external_refusal`](Self::external_refusal).
    /// A `{{name}}` of the user's new text is a variable, one that was
    /// recorded text stays text.
    pub fn replace_all(&mut self, bytes: &[u8]) -> EditorOutcome {
        self.replace_all_as(bytes, EditSource::Rewritten)
    }

    /// [`replace_all`](Self::replace_all), `source` saying whose text
    /// `bytes` is.
    pub fn replace_all_as(&mut self, bytes: &[u8], source: EditSource) -> EditorOutcome {
        if let Some(r) = self.external_refusal() {
            return EditorOutcome::Rejected(r);
        }
        let old = self.msg.as_bytes();
        if old == bytes {
            return EditorOutcome::Handled;
        }
        let (start, old_end, new_end) = crate::external_editor::changed_lines(old, bytes);
        let Some(new) = bytes.get(start..new_end) else {
            return EditorOutcome::Handled;
        };
        let new = new.to_vec();
        match self.apply_edit_as(Span::new(start, old_end), &new, source) {
            Ok(()) => EditorOutcome::Edited,
            Err(e) => {
                tracing::warn!(error = %e, "external edit not applied");
                EditorOutcome::Handled
            }
        }
    }

    /// Cursor position, caveat and encoding indicator.
    pub fn status(&self) -> EditorStatus {
        status::status(self)
    }

    /// Geometry from the last [`set_view`](Self::set_view).
    pub fn view(&self) -> EditorView {
        self.view
    }

    /// The syntax runs over the message (sorted, non-overlapping): what the
    /// lens brief view (U4) colours its spans with, so it never tokenizes
    /// again.
    pub(crate) fn syntax_runs(&self) -> &[(hexe_core::http::Span, crate::theme::Syn)] {
        &self.runs
    }

    /// True while the view shows the message's first row (line 1 is on
    /// screen): the lens rule shows a response's status only otherwise
    /// (shell.md L18).
    pub fn at_top(&self) -> bool {
        self.top.line == 0 && self.top.sub == 0
    }

    /// Records the geometry of the frame just drawn; mouse mapping, paging
    /// and scroll-into-view use it. True when the text area moved: a host
    /// that names cells from it (insertion points) draws once more.
    pub fn set_view(&mut self, view: EditorView) -> bool {
        let resized = view.area != self.view.area;
        self.view = view;
        if resized {
            self.sync_cache_mode();
            self.top = self.layout().clamp(self.top);
        }
        resized
    }

    /// Delivers background highlighting and drives drag auto-scroll.
    /// Never blocks. Returns true if anything visible changed (the host
    /// should redraw). Hosts call this from their timer, at the latest by
    /// [`next_deadline`](Self::next_deadline); [`handle`](Self::handle)
    /// also calls it.
    pub fn tick(&mut self) -> bool {
        let restyled = self.tick_highlight();
        let scrolled = self.tick_autoscroll();
        restyled || scrolled
    }

    /// When the host should call [`tick`](Self::tick) next, if anything is
    /// pending (a highlight job, a typing pause, a held drag).
    pub fn next_deadline(&self) -> Option<Instant> {
        // Fixed moments, never `now + …`: a host that asks again when its
        // timer fires (`deadline() <= now`) would wait for ever.
        let highlight = match (&self.job, self.stale_since) {
            (Some(_), _) => Some(self.polled + POLL_EVERY),
            (None, Some(t)) if self.restyle_now => Some(t),
            (None, Some(t)) => Some(t + RESTYLE_AFTER),
            (None, None) => None,
        };
        let drag = self
            .drag
            .filter(|d| d.outside.is_some())
            .map(|d| d.scrolled_at + AUTOSCROLL_EVERY);
        match (highlight, drag) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// True while highlighting is an approximation (region-only or shifted
    /// runs) awaiting [`tick`](Self::tick).
    pub fn highlight_pending(&self) -> bool {
        self.stale_since.is_some()
    }

    // ---- internals --------------------------------------------------------

    fn caret(&self) -> Caret {
        Caret {
            cursor: self.cursor,
            anchor: self.anchor,
        }
    }

    fn display_options(&self) -> DisplayOptions {
        DisplayOptions {
            tab_width: self.opts.tab_width,
        }
    }

    fn snap(&self, offset: usize) -> usize {
        if self.in_hex(offset) {
            return offset.min(self.msg.len());
        }
        self.lines.snap(self.msg.as_bytes(), offset)
    }

    fn in_hex(&self, offset: usize) -> bool {
        self.body.hex_start.is_some_and(|h| offset >= h)
    }

    /// Number of logical lines (independent of wrap).
    fn line_count(&self) -> usize {
        Layout::new(
            self.msg.as_bytes(),
            &self.lines,
            self.body.hex_start,
            self.display_options(),
            None,
            &self.cache,
        )
        .with_pretty(self.pretty.map())
        .line_count()
    }

    fn geometry(&self, area: Rect) -> Geometry {
        #[cfg(test)]
        GEOMETRY_CALLS.with(|c| c.set(c.get() + 1));
        let status = (self.opts.show_status && area.height >= MIN_STATUS_HEIGHT).then(|| Rect {
            y: area.bottom().saturating_sub(1),
            height: 1,
            ..area
        });
        let above_status = area.height - u16::from(status.is_some());
        // A host footer never takes the last text row.
        let footer_h = self.footer_rows.min(above_status.saturating_sub(1));
        let body_h = above_status - footer_h;
        let footer = (footer_h > 0).then(|| Rect {
            y: area.y + body_h,
            height: footer_h,
            ..area
        });
        let gutter_w = if self.opts.line_numbers {
            let digits = self.line_count().to_string().len().max(3);
            u16::try_from(digits + 1)
                .unwrap_or(u16::MAX)
                .min(area.width / 2)
        } else {
            0
        };
        let text_w = area.width - gutter_w;
        let bar = text_w >= MIN_BAR_TEXT && self.may_overflow(text_w, body_h);
        let text_w = text_w - u16::from(bar);
        let text_x = area.x + gutter_w;
        Geometry {
            gutter: Rect::new(area.x, area.y, gutter_w, body_h),
            text: Rect::new(text_x, area.y, text_w, body_h),
            vbar: bar.then(|| Rect::new(text_x + text_w, area.y, 1, body_h)),
            status,
            footer,
        }
    }

    /// True when the content may need more than `rows` rows of `width`
    /// cells. Never counts rows: every line takes one, and wrapping adds at
    /// most a row per `width` bytes (an escaped byte is wider, so binary
    /// text can overflow unseen; its hex view is counted by line).
    fn may_overflow(&self, width: u16, rows: u16) -> bool {
        let rows = usize::from(rows);
        let lines = self.line_count();
        if rows == 0 {
            return false;
        }
        // An indented row has at least half the width.
        let width = if self.pretty_shown() {
            width / 2
        } else {
            width
        };
        lines > rows
            || (self.opts.wrap
                && lines.saturating_add(self.msg.len() / usize::from(width.max(1))) > rows)
    }

    /// The wrapped editor's scroll bar scale (QA-2956), for a view of
    /// `text` over `lay` (a wrap layout of `text.width`). The bar is drawn
    /// in **estimated rows**: the same bound [`Self::may_overflow`] uses
    /// (every line a row, plus a row per `width` bytes), so the thumb keeps
    /// one length for the whole message instead of changing between a
    /// dense and a sparse page. The position is the byte at the top of the
    /// view, scaled so the furthest top (the last row at the bottom) is the
    /// end of the track. No row is counted; [`Layout::max_top`] walks one
    /// view's rows back from the end.
    fn wrap_scale(&self, lay: &Layout<'_>, text: Rect) -> WrapScale {
        let view = u64::from(text.height.max(1));
        let width = usize::from(text.width.max(1));
        let est = lay.line_count().saturating_add(self.msg.len() / width);
        let total = u64::try_from(est).unwrap_or(u64::MAX).max(view + 1);
        let h = usize::from(text.height).max(1);
        let max_byte = lay.row(lay.max_top(h)).map_or(0, |r| r.start);
        WrapScale {
            total,
            view,
            max_byte,
        }
    }

    /// Layout for the current view geometry.
    fn layout(&self) -> Layout<'_> {
        self.layout_for(self.geometry(self.view.area).text.width)
    }

    fn layout_for(&self, text_width: u16) -> Layout<'_> {
        Layout::new(
            self.msg.as_bytes(),
            &self.lines,
            self.body.hex_start,
            self.display_options(),
            self.opts.wrap.then(|| self.wrap_width(text_width)),
            &self.cache,
        )
        .with_points(self.points_for(usize::from(text_width)))
        .with_pretty(self.pretty.map())
    }

    /// Drops cached layouts of widths no longer in use.
    fn sync_cache_mode(&mut self) {
        let mode = if self.opts.wrap {
            self.wrap_width(self.geometry(self.view.area).text.width)
        } else {
            CHECKPOINT_KEY
        };
        self.cache.retain_mode(mode);
    }

    /// Rows of text visible in the current view.
    fn page_rows(&self) -> usize {
        usize::from(self.geometry(self.view.area).text.height).max(1)
    }

    fn large_body(&self) -> bool {
        self.opts.mode == ViewMode::Http
            && self.msg.len().saturating_sub(self.body_start) > LIVE_HIGHLIGHT_BYTES
    }

    /// The highlight for the current bytes, computed here: HTTP messages
    /// are parsed and tokenized; plain text and hex views get no runs.
    fn compute_now(&self) -> job::Highlighted {
        match self.opts.mode {
            ViewMode::Http => job::compute(&self.msg, self.opts.pretty),
            ViewMode::Text | ViewMode::Hex => job::Highlighted {
                body: BodyView {
                    hex_start: (self.opts.mode == ViewMode::Hex && !self.msg.is_empty())
                        .then_some(0),
                    tokens: false,
                    caveat: None,
                },
                runs: Vec::new(),
                detection: DetectionLabel::default(),
                pretty: Pretty::Off,
                warm: None,
            },
        }
    }

    /// Where the body starts: plain views have no head.
    fn body_offset(&self) -> usize {
        match self.opts.mode {
            ViewMode::Http => self.msg.body_span().start,
            ViewMode::Text | ViewMode::Hex => 0,
        }
    }

    /// Recomputes body view, syntax runs and the detection label for a new
    /// message: at once for small bodies; for large ones region-only runs
    /// now and the rest from a background job.
    fn refresh(&mut self) {
        self.gen += 1;
        // A running job for the previous message is left to finish (its
        // result is dropped by generation): see `tick_highlight`.
        self.body_start = self.body_offset();
        if self.large_body() {
            self.set_pretty(Pretty::Off);
            self.body = body_view(&self.msg);
            self.runs = highlight::build(&self.msg, false);
            self.tokens_warm = false;
            self.stale_since = Some(Instant::now());
            self.restyle_now = true;
            self.tick_highlight();
        } else {
            self.install(self.compute_now());
        }
    }

    /// Draws the body on other lines from now on, the same byte at the top
    /// of the view.
    fn set_pretty(&mut self, pretty: Pretty) {
        if self.pretty == pretty {
            return;
        }
        let redraw = self.pretty_shown() || pretty.map().is_some();
        let at = redraw.then(|| self.top_byte());
        self.pretty = pretty;
        if let Some(at) = at {
            self.cache.clear();
            self.top = self.layout().anchor_of(at.min(self.msg.len()));
        }
    }

    /// Takes a finished highlight for the current generation.
    fn install(&mut self, h: job::Highlighted) {
        self.set_pretty(h.pretty);
        if h.body.hex_start != self.body.hex_start {
            let len = self.msg.len();
            self.body = h.body;
            self.cursor = self.snap(self.cursor.min(len));
            self.anchor = self.anchor.map(|a| self.snap(a.min(len)));
            self.top = self.layout().clamp(self.top);
        } else {
            self.body = h.body;
        }
        self.runs = h.runs;
        self.detection = h.detection;
        // Adopt the job's snapshot (same bytes: same generation) for its
        // filled caches; a synchronous compute filled `self.msg`'s own.
        if let Some(warm) = h.warm {
            if warm.as_bytes() == self.msg.as_bytes() {
                self.msg = warm;
            }
        }
        self.tokens_warm = true;
        self.stale_since = None;
        self.restyle_now = false;
        self.job = None;
    }

    /// True if token-aware selection at `span` would tokenize a large body
    /// on the UI thread (its tokens are not computed yet: the highlight is
    /// pending or failed). Selection then falls back to words and lines.
    fn body_tokens_cold(&self, span: Span) -> bool {
        // Plain views have no tokens: words and lines only.
        if self.opts.mode != ViewMode::Http {
            return true;
        }
        !self.tokens_warm && (span.end > self.body_start || span.start >= self.body_start)
    }

    /// Starts, polls and installs the background highlight.
    fn tick_highlight(&mut self) -> bool {
        self.polled = Instant::now();
        if self.stale_since.is_none() {
            return false;
        }
        if let Some(stale) = self.job.as_ref().filter(|j| j.gen != self.gen) {
            // Edited since the job started: its result would be stale. A
            // queued job skips its work; a running one cannot be stopped,
            // so wait for it before starting the next: at most one job per
            // editor is ever in flight, however the user types.
            stale.cancel();
            if !stale.is_finished() {
                return false;
            }
            self.job = None;
        }
        if self.job.is_none() {
            let due = self.restyle_now
                || self
                    .stale_since
                    .is_some_and(|t| t.elapsed() >= RESTYLE_AFTER);
            if !due {
                return false;
            }
            self.job = Some(HighlightJob::start(
                self.msg.clone(),
                self.gen,
                self.opts.pretty,
            ));
        }
        let Some(job) = self.job.as_mut() else {
            return false;
        };
        match job.poll() {
            JobPoll::Pending => false,
            JobPoll::Ready(h) => {
                self.install(*h);
                true
            }
            JobPoll::Failed => {
                // Keep the approximate runs; do not retry in a loop.
                self.job = None;
                self.stale_since = None;
                self.restyle_now = false;
                false
            }
        }
    }

    /// Whether this edit's re-highlight is deferred (shift the runs now,
    /// re-tokenize once typing pauses) rather than computed synchronously.
    /// Always for a large body; also for a run of ordinary keystrokes once
    /// the message is big enough that re-tokenizing it on every key would
    /// make a long input run quadratic (QA-940). One-shot edits (paste,
    /// convert, undo) in a smaller message stay synchronous, so their
    /// highlight is exact at once.
    fn defer_highlight(&self, kind: EditKind) -> bool {
        self.large_body() || (kind.is_live() && self.msg.len() > LIVE_TYPING_DEFER_BYTES)
    }

    /// Bookkeeping after `old` (pre-edit offsets) became `new_len` bytes.
    fn after_edit(&mut self, old: Span, new_len: usize, kind: EditKind) {
        let body_start = self.body_start;
        self.gen += 1;
        // The old lines are of other bytes; the highlight brings new ones.
        self.pretty = Pretty::Off;
        self.lines.apply_edit(self.msg.as_bytes(), old, new_len);
        if self.opts.pretty {
            self.cache.clear();
        } else {
            self.cache.edit(old, new_len);
        }
        if self.defer_highlight(kind) {
            // Shift the runs, rebuild the head's at once if the edit touched
            // it, re-highlight the rest once typing pauses.
            highlight::shift(&mut self.runs, old, new_len);
            if old.start < body_start {
                let new_start = self.msg.body_span().start;
                if new_start <= HEAD_REBUILD_LIMIT {
                    let head = highlight::build_head(&self.msg);
                    highlight::replace_head(&mut self.runs, head, new_start);
                }
            }
            self.tokens_warm = false;
            self.stale_since = Some(Instant::now());
            // Typing restarts the pause, even right after opening.
            self.restyle_now = false;
        } else {
            self.install(self.compute_now());
        }
        self.body_start = self.body_offset();
        self.expand_stack.clear();
        self.goal_x = None;
        // Overlays emptied by a deletion go; overlays that were empty to
        // begin with (zero-width insertion points) stay empty and follow.
        self.overlays.retain_mut(|o| {
            let was_empty = o.span.is_empty();
            let s = shift_span(o.span, old, new_len);
            o.span = if was_empty { Span::empty(s.start) } else { s };
            was_empty || !o.span.is_empty()
        });
        self.find_empty_points();
        self.marks.retain_mut(|o| {
            o.span = shift_span(o.span, old, new_len);
            !o.span.is_empty()
        });
        // Find hits follow the edit until the find runs again; the current
        // one is that find's to name.
        self.hits.retain_mut(|h| {
            *h = shift_span(*h, old, new_len);
            !h.is_empty()
        });
        self.hit_at = None;
        self.revision = self.revision.wrapping_add(1);
        let len = self.msg.len();
        self.anchor = self.anchor.map(|a| a.min(len));
        self.cursor = self.cursor.min(len);
        // A drag's anchor is a pre-edit offset (and its start cell may now
        // show other bytes): an edit ends it, so the next drag event maps
        // its start cell through the edited layout.
        self.drag = None;
    }

    /// Scrolls so the caret is visible (vertically and, without wrap,
    /// horizontally).
    fn ensure_visible(&mut self) {
        self.ensure_visible_in(self.geometry(self.view.area));
    }

    /// [`ensure_visible`](Self::ensure_visible) for a geometry `g` the
    /// caller already has.
    fn ensure_visible_in(&mut self, g: Geometry) {
        let h = usize::from(g.text.height).max(1);
        let width = usize::from(g.text.width).max(1);
        let lay = self.layout_for(g.text.width);
        let row = lay.row_of(self.cursor);
        let top = lay.clamp(self.top);
        let new_top = if row.at < top {
            row.at
        } else {
            let earliest = lay.retreat(row.at, h - 1);
            earliest.max(top)
        };
        let x = lay.x_of(&row, self.cursor);
        let hcol = if self.opts.wrap {
            0
        } else if x < self.hcol {
            x.saturating_sub(width / 4)
        } else if x >= self.hcol + width {
            x + 1 - width + width / 4
        } else {
            self.hcol
        };
        self.top = new_top;
        self.hcol = hcol;
    }

    /// Moves the caret to `offset`, extending the selection if asked.
    fn move_to(&mut self, offset: usize, extend: bool) {
        let offset = self.snap(offset);
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.anchor = None;
        }
        self.cursor = offset;
        self.history.close_group();
        self.expand_stack.clear();
        self.ensure_visible();
    }

    /// Replaces `span` with `bytes` the user typed or pasted.
    fn edit(&mut self, span: Span, bytes: Vec<u8>, kind: EditKind) -> EditorOutcome {
        self.edit_from(span, bytes, kind, EditSource::User)
    }

    /// Replaces `span` with `bytes` as a user edit, `source` saying whose
    /// text they are.
    fn edit_from(
        &mut self,
        span: Span,
        bytes: Vec<u8>,
        kind: EditKind,
        source: EditSource,
    ) -> EditorOutcome {
        if self.opts.read_only {
            return EditorOutcome::Rejected(Rejection::ReadOnly);
        }
        if self.pretty_on() {
            return EditorOutcome::Rejected(Rejection::PrettyView);
        }
        if let Some(h) = self.body.hex_start {
            if span.start >= h || span.end > h {
                return EditorOutcome::Rejected(Rejection::BinaryBody);
            }
        }
        if span.is_empty() && bytes.is_empty() {
            return EditorOutcome::Handled;
        }
        let before = self.caret();
        let removed = self.msg.span_bytes(span).to_vec();
        let typed = self.msg.typed_spans().to_vec();
        if self.msg.replace_as(span, &bytes, source).is_err() {
            return EditorOutcome::Handled;
        }
        self.after_edit(span, bytes.len(), kind);
        self.cursor = self.snap(span.start + bytes.len());
        self.anchor = None;
        self.history.record(Record {
            at: span.start,
            removed,
            inserted: bytes,
            before,
            after: self.caret(),
            kind,
            joined: false,
            typed: (typed, self.msg.typed_spans().to_vec()),
        });
        self.ensure_visible();
        EditorOutcome::Edited
    }

    /// Undoes the last edit group.
    pub fn undo(&mut self) -> EditorOutcome {
        if self.opts.read_only {
            return EditorOutcome::Rejected(Rejection::ReadOnly);
        }
        let mut out = EditorOutcome::Handled;
        while let Some(r) = self.history.pop_undo() {
            let span = Span::new(r.at, r.at + r.inserted.len());
            if self.msg.replace_span(span, &r.removed).is_err() {
                break;
            }
            self.msg.set_typed_spans(r.typed.0.clone());
            self.after_edit(span, r.removed.len(), EditKind::Other);
            self.restore(r.before);
            out = EditorOutcome::Edited;
            let joined = r.joined;
            self.history.push_redo(r);
            if !joined {
                break;
            }
        }
        out
    }

    /// Redoes the last undone edit group.
    pub fn redo(&mut self) -> EditorOutcome {
        if self.opts.read_only {
            return EditorOutcome::Rejected(Rejection::ReadOnly);
        }
        let mut out = EditorOutcome::Handled;
        while let Some(r) = self.history.pop_redo() {
            let span = Span::new(r.at, r.at + r.removed.len());
            if self.msg.replace_span(span, &r.inserted).is_err() {
                break;
            }
            self.msg.set_typed_spans(r.typed.1.clone());
            self.after_edit(span, r.inserted.len(), EditKind::Other);
            self.restore(r.after);
            out = EditorOutcome::Edited;
            self.history.push_undo(r);
            if !self.history.redo_joined() {
                break;
            }
        }
        out
    }

    fn restore(&mut self, c: Caret) {
        let len = self.msg.len();
        self.cursor = self.snap(c.cursor.min(len));
        self.anchor = c.anchor.map(|a| self.snap(a.min(len)));
        self.ensure_visible();
    }
}

/// Where `s` ends up after `old` was replaced by `new_len` bytes: text
/// inserted strictly inside grows it, text at either edge stays outside,
/// deleted parts shrink it.
pub(crate) fn shift_span(s: Span, old: Span, new_len: usize) -> Span {
    let map = |p: usize, is_start: bool| -> usize {
        // Only used when p >= old.end >= old.len(), so it cannot underflow.
        let shifted = |p: usize| p + new_len - old.len();
        if is_start {
            if p >= old.end {
                shifted(p)
            } else if p <= old.start {
                p
            } else {
                old.start
            }
        } else if p <= old.start {
            p
        } else if p >= old.end {
            shifted(p)
        } else {
            old.start + new_len
        }
    };
    let start = map(s.start, true);
    let end = map(s.end, false);
    Span::new(start, end.max(start))
}

/// True for the body kinds C2 tokenizes (the rest are never tokenized, so
/// no "not highlighted" caveat applies to them).
fn structured(kind: &BodyKind) -> bool {
    matches!(
        kind,
        BodyKind::Json
            | BodyKind::Html
            | BodyKind::Xml
            | BodyKind::FormUrlEncoded
            | BodyKind::Multipart { .. }
    )
}

/// Decides hex vs text, token use and the caveat for `msg`'s body. Cheap:
/// detection only (sniffing a bounded prefix), never tokenizing.
fn body_view(msg: &HttpMessage) -> BodyView {
    let body = msg.body_span();
    if body.is_empty() {
        return BodyView::default();
    }
    let det = msg.body_detection();
    if det.is_encoded() {
        let codings: Vec<&str> = det
            .content_encoding
            .iter()
            .map(status::coding_name)
            .collect();
        return BodyView {
            hex_start: Some(body.start),
            tokens: false,
            caveat: Some(Caveat::Encoded(status::display_safe(&codings.join("+")))),
        };
    }
    if let BodyKind::Binary(_) = det.kind {
        return BodyView {
            hex_start: Some(body.start),
            tokens: false,
            caveat: Some(Caveat::Binary),
        };
    }
    if det.chunked {
        return BodyView {
            hex_start: None,
            tokens: false,
            caveat: Some(Caveat::Chunked),
        };
    }
    // The same order of checks as the C2 tokenizer's skip reasons.
    let limit = msg.body_limits().max_tokenize_bytes;
    let caveat = if structured(&det.kind) && det.bom.is_some_and(Bom::is_wide) {
        Some(Caveat::WideCharset)
    } else if structured(&det.kind) && body.len() > limit {
        Some(Caveat::TooLarge(limit))
    } else if det.mismatch {
        status::mismatch_hint(det).map(Caveat::Mismatch)
    } else {
        None
    };
    BodyView {
        hex_start: None,
        tokens: true,
        caveat,
    }
}
