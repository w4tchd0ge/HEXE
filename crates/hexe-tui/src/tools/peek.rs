//! The lens shell's **peek** (U4, `docs/ux/shell.md` L4, L8, L18; brief §6,
//! mock 4): one pane under the Traffic list that shows the selected
//! exchange while the list keeps focus and keeps navigating.
//!
//! ```text
//! ─ #11 · proxy · 13:46:10 UTC ─────────────────── 193 B · 0 ms   brief  raw ─
//!  POST /api/v1/cart HTTP/1.1
//!  Cookie: sid=c0ffee1234
//!  Content-Type: application/json
//!  +4 User-Agent · Accept · Proxy-Connection · Content-Length
//!  {"sku":"A-1001","qty":3,"coupon":"WELCOME10"}
//!  ┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄
//!  HTTP/1.1 201 Created
//!  Content-Type: application/json
//!  +4 Server · Date · Content-Length · Server
//!  {"ok": true, "items": 3}
//! ```
//!
//! **One rule** (L18, the header correction): the exchange header
//! `#id · source · time of day` on the left; on the right the response's
//! size and time, then the view switch `brief  raw`. The response status
//! joins the right side only while the response's line 1 is not on screen
//! (the peek scrolled, or no row left for it). Meta drops from the right:
//! time, size, reason; then the header drops its time of day and source.
//! The selected row's comment (QA-1623) sits muted in the rule's free run.
//!
//! **Size** ([`content_rows`]): at most [`MAX_ROWS`] content rows; the list
//! keeps at least [`LIST_MIN`] rows (its header plus four); with fewer than
//! [`MIN_ROWS`] the peek does not open (`Too short for a peek`). Playtest
//! E3: its rule is the list/peek divider; a drag or Resize panes sets the
//! height ([`crate::tools::traffic_layout::list_rows`]).
//!
//! **Parts** ([`parts`]): request above response, split by a dashed rule
//! `┄` (`-` in plain glyphs), each part the rows it needs when both fit;
//! side by side with a `│` from [`SIDE_BY_SIDE`] cells of peek width (a
//! pure function of the width, [`side_by_side`]).
//!
//! Pure: the host passes the record it shows (the old one stays until the
//! new one arrives) and records the hit targets returned here.

use std::time::SystemTime;

use hexe_core::history::{HistoryId, HistorySummary};
use hexe_core::http::brief::FoldList;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::action::{Action, ViewCmd};
use crate::editor::{Editor, EditorView};
use crate::hit::{HitMap, HitTarget};
use crate::theme::Theme;
use crate::tools::proxy::columns;
use crate::tools::tab::TabId;
use crate::ui::roles::message::pair;

/// How long a second click on the selected row waits before it peeks
/// (UX-03-02): long enough for the double click it may begin (which opens
/// the row instead) to arrive on the unchanged layout; the default double
/// click interval.
pub const PEEK_CLICK_DELAY: std::time::Duration = std::time::Duration::from_millis(400);

/// Most content rows of the peek (mock 4: 10 at 80×24).
pub const MAX_ROWS: u16 = 11;
/// Rows the list keeps: its column header and four rows (U4 review: the
/// peek shrinks first, so the selected row always has rows around it).
pub const LIST_MIN: u16 = 5;
/// Fewest content rows a peek opens with.
pub const MIN_ROWS: u16 = 3;
/// Peek width from which request and response sit side by side.
pub const SIDE_BY_SIDE: u16 = 110;
/// Hit-target pane of the peek's request part (beyond the tool's panes, so
/// a click there moves no focus).
pub const PANE_REQUEST: usize = 3;
/// Hit-target pane of the peek's response part.
pub const PANE_RESPONSE: usize = 4;

/// What the peek shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PeekView {
    /// The brief view (the default).
    #[default]
    Brief,
    /// The raw messages.
    Raw,
}

/// The peek's state (session only).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Peek {
    /// Shown under the list.
    pub open: bool,
    /// Brief or raw.
    pub view: PeekView,
    /// Brief lines scrolled away: request, response.
    scroll: [usize; 2],
    /// The record the scroll belongs to.
    scrolled_for: Option<HistoryId>,
    /// Its rule draws the focus cue (`━ ▸`, U9: the Map card's preview takes
    /// focus; Traffic's peek never does).
    pub focused: bool,
    /// The host's own switch on the rule: each view and whether it is lit
    /// (the Map's preview offers the message role's views). Empty: `brief
    /// raw` by [`Peek::view`].
    pub switch: Vec<(ViewCmd, bool)>,
}

impl Peek {
    /// Opens it in the brief view, unscrolled.
    pub fn open(&mut self) {
        self.open = true;
        self.view = PeekView::Brief;
        self.scroll = [0; 2];
    }

    /// Closes it.
    pub fn close(&mut self) {
        self.open = false;
    }

    /// The switch on its rule: (label, action, lit).
    pub fn items(&self) -> Vec<(&'static str, Action, bool)> {
        if self.switch.is_empty() {
            return switch_items(self.view).to_vec();
        }
        self.switch
            .iter()
            .filter_map(|(view, lit)| {
                let label = match view {
                    ViewCmd::Brief => "brief",
                    ViewCmd::Raw => "raw",
                    ViewCmd::Hex => "hex",
                    ViewCmd::Decoded => crate::tools::decoded::SWITCH,
                    ViewCmd::Pretty => PRETTY,
                    ViewCmd::Peek => return None,
                };
                Some((label, Action::View(*view), *lit))
            })
            .collect()
    }

    /// Cells its switch takes on the rule.
    fn switch_cells(&self) -> u16 {
        let labels: Vec<&str> = self.items().iter().map(|(l, _, _)| *l).collect();
        switch_width(&labels)
    }

    /// The brief scroll of `part` (0 request, 1 response) for record `id`
    /// (another record starts at the top).
    pub fn scroll(&self, part: usize, id: Option<HistoryId>) -> usize {
        if self.scrolled_for != id {
            return 0;
        }
        self.scroll.get(part).copied().unwrap_or(0)
    }

    /// Scrolls the brief of `part` by `delta` lines, clamped to `lines`.
    pub fn scroll_by(&mut self, part: usize, delta: i32, lines: usize, id: Option<HistoryId>) {
        if self.scrolled_for != id {
            self.scroll = [0; 2];
            self.scrolled_for = id;
        }
        if let Some(s) = self.scroll.get_mut(part) {
            let max = lines.saturating_sub(1);
            let d = usize::try_from(delta.unsigned_abs()).unwrap_or(usize::MAX);
            *s = if delta < 0 {
                s.saturating_sub(d)
            } else {
                s.saturating_add(d).min(max)
            };
        }
    }
}

/// The pretty view's switch item.
pub const PRETTY: &str = "pretty";

/// What a message pane of an opened exchange shows (`brief  raw  pretty
/// hex`; brief is the request's).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MsgView {
    /// The brief view (read-only).
    Brief,
    /// The raw bytes (the default in an opened exchange and Recast).
    #[default]
    Raw,
    /// A JSON or XML body indented; other bodies as raw.
    Pretty,
    /// A hex dump.
    Hex,
}

impl MsgView {
    /// The request switch: (label, action, active).
    pub fn items(self) -> [(&'static str, Action, bool); 4] {
        [
            ("brief", Action::View(ViewCmd::Brief), self == Self::Brief),
            ("raw", Action::View(ViewCmd::Raw), self == Self::Raw),
            (PRETTY, Action::View(ViewCmd::Pretty), self == Self::Pretty),
            ("hex", Action::View(ViewCmd::Hex), self == Self::Hex),
        ]
    }

    /// The view a switch command picks (`None` for the peek toggle).
    pub fn of(cmd: ViewCmd) -> Option<Self> {
        match cmd {
            ViewCmd::Brief => Some(Self::Brief),
            ViewCmd::Raw => Some(Self::Raw),
            ViewCmd::Hex => Some(Self::Hex),
            ViewCmd::Pretty => Some(Self::Pretty),
            // The peek toggle; the decoded view is the response's own
            // switch (`tools::decoded`), handled before this is asked.
            ViewCmd::Peek | ViewCmd::Decoded => None,
        }
    }

    /// What asking for `view` shows from this one: pretty again is raw
    /// (one press away, as with decoded).
    pub fn ask(self, view: Self) -> Self {
        if view == Self::Pretty && self == Self::Pretty {
            Self::Raw
        } else {
            view
        }
    }

    /// The view's name (the tutorial's facts).
    pub fn name(self) -> &'static str {
        match self {
            Self::Brief => "brief",
            Self::Raw => "raw",
            Self::Pretty => PRETTY,
            Self::Hex => "hex",
        }
    }
}

/// The word after the pretty view was switched on or off in `ed` (`None`:
/// no message): what is shown, or why the bytes stay as they are.
pub fn pretty_toast(ed: Option<&Editor>) -> String {
    use crate::editor::PrettyMiss;
    let Some(ed) = ed else {
        return NO_VIEW_TOAST.to_owned();
    };
    if !ed.options().pretty {
        return crate::tools::decoded::OFF_TOAST.to_owned();
    }
    match ed.pretty_miss() {
        // A response's codings are being undone, off the UI thread.
        Some(PrettyMiss::Coded) if ed.options().read_only => PRETTY_TOAST.to_owned(),
        Some(miss) => miss.text(),
        None => PRETTY_TOAST.to_owned(),
    }
}

/// `name` with the pretty view's mark while `ed` draws it.
pub fn pretty_name(name: &str, ed: Option<&Editor>) -> String {
    if ed.is_some_and(Editor::pretty_shown) {
        format!("{name} · {PRETTY} view")
    } else {
        name.to_owned()
    }
}

/// The toast when the pretty view goes on.
pub const PRETTY_TOAST: &str = "Pretty view · a view, the bytes stay";

/// The toast for `pretty` in the peek.
pub const PEEK_PRETTY_TOAST: &str = "The peek shows brief or raw · Enter for pretty";
/// The toast for `hex` in the peek (its switch is `brief  raw`).
pub const PEEK_HEX_TOAST: &str = "The peek shows brief or raw · Enter for hex";
/// The toast for a view switch with no message view open.
pub const NO_VIEW_TOAST: &str = "Open a peek or an exchange first";
/// The toast for `brief` with a response focused (UA2: brief is the
/// request's view; a response shows raw, hex or render).
pub const RESPONSE_BRIEF_TOAST: &str = "Brief is for the request · raw or hex here";

/// UX-03-02: the Traffic/Logger tool rows of the Space menu: the peek
/// toggle, then (while a message view is open) the view switch, then
/// `more` (Scry's rows).
pub fn space_rows(
    peek_open: bool,
    viewing: bool,
    more: &[(Action, &'static str)],
) -> Vec<(Action, &'static str)> {
    let mut rows = vec![(
        Action::View(ViewCmd::Peek),
        if peek_open { "close peek" } else { "peek" },
    )];
    if viewing {
        rows.extend([
            (Action::View(ViewCmd::Brief), "view: brief"),
            (Action::View(ViewCmd::Raw), "view: raw"),
            (Action::View(ViewCmd::Pretty), "view: pretty"),
            (Action::View(ViewCmd::Hex), "view: hex"),
            (Action::View(ViewCmd::Decoded), "view: decoded"),
        ]);
    }
    rows.push((Action::Tag(crate::tags::TagCmd::Edit), "tag…"));
    rows.extend_from_slice(more);
    rows
}

/// `mark`: the selected row's next highlight colour.
const HINT_MARK: crate::tools::Hint = crate::tools::Hint::new(
    Action::History(crate::tools::proxy::actions::HistoryAction::HighlightNext),
    "mark",
);
/// `note`: the selected row's comment.
const HINT_NOTE: crate::tools::Hint = crate::tools::Hint::new(
    Action::History(crate::tools::proxy::actions::HistoryAction::Comment),
    "note",
);

/// `tag`: the selected row's tags (TAGS).
const HINT_TAG: crate::tools::Hint =
    crate::tools::Hint::new(Action::Tag(crate::tags::TagCmd::Edit), "tag");

/// The lens Traffic list's hints (shell.md L12, mock 3: `Enter open ·
/// v peek · ^R recast`).
pub const LIST_HINTS: &[crate::tools::Hint] = &[
    crate::tools::Hint::new(Action::Confirm, "open"),
    // UX-03-02: kept, so it is on the row from the first selection at
    // 80x24 (above `^R recast`, `F8 mode`, `F9 points`).
    crate::tools::Hint::new(Action::View(ViewCmd::Peek), "peek").kept(),
    crate::tools::HINT_TO_RECAST,
    crate::tools::Hint::new(Action::SendToRitual, "ritual"),
    HINT_MARK,
    HINT_NOTE,
    HINT_TAG,
    crate::tools::HINT_FILTER,
    crate::tools::HINT_PIVOT,
];

/// [`LIST_HINTS`] while the peek is open (`v close peek`, mock 4). The way
/// out is kept like `^P palette` (U4 review: at 60 columns it used to drop
/// first).
pub const LIST_HINTS_PEEKING: &[crate::tools::Hint] = &[
    crate::tools::Hint::new(Action::Confirm, "open"),
    crate::tools::Hint::new(Action::View(ViewCmd::Peek), "close peek").kept(),
    crate::tools::HINT_TO_RECAST,
    crate::tools::Hint::new(Action::SendToRitual, "ritual"),
    HINT_MARK,
    HINT_NOTE,
    HINT_TAG,
    crate::tools::HINT_FILTER,
    crate::tools::HINT_PIVOT,
];

/// Puts an editor in the mode `view` asks for: hex for [`MsgView::Hex`],
/// the HTTP view otherwise (brief draws over the same editor), indented
/// for [`MsgView::Pretty`].
pub fn apply_view(ed: &mut Editor, view: MsgView) {
    let mode = if view == MsgView::Hex {
        crate::editor::ViewMode::Hex
    } else {
        crate::editor::ViewMode::Http
    };
    let pretty = view == MsgView::Pretty;
    let mut opts = ed.options();
    if opts.mode != mode || opts.pretty != pretty {
        opts.mode = mode;
        opts.pretty = pretty;
        ed.set_options(opts);
    }
}

/// Numbers the lines of a lens message viewer (U5: the exchange column and
/// an opened exchange show raw as numbered lines, mocks 1, 2, 5); the peek
/// stays unnumbered. True if it changed.
pub fn number_lines(ed: &mut Editor, on: bool) -> bool {
    let mut opts = ed.options();
    if opts.line_numbers == on {
        return false;
    }
    opts.line_numbers = on;
    ed.set_options(opts);
    true
}

/// What a key or action means in a focused brief view (read-only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BriefKey {
    /// Scroll by this many lines.
    Scroll(i32),
    /// Show the raw bytes (Enter: the fold line expands).
    Raw,
    /// Esc: the host goes back.
    Back,
    /// Anything else (typing included: never an edit).
    Other,
}

/// Lines a page key moves the brief view.
pub const BRIEF_PAGE: i32 = 10;

/// Reads `action` in a focused brief view.
pub fn brief_key(action: &Action) -> BriefKey {
    use crate::keymap::chord::Key as K;
    use crate::keymap::Mods;
    match action {
        Action::ScrollUp => BriefKey::Scroll(-1),
        Action::ScrollDown => BriefKey::Scroll(1),
        Action::PageUp => BriefKey::Scroll(-BRIEF_PAGE),
        Action::PageDown => BriefKey::Scroll(BRIEF_PAGE),
        Action::Confirm => BriefKey::Raw,
        Action::Cancel => BriefKey::Back,
        Action::Key(c) if c.mods == Mods::NONE => match c.key {
            K::Up => BriefKey::Scroll(-1),
            K::Down => BriefKey::Scroll(1),
            K::PageUp => BriefKey::Scroll(-BRIEF_PAGE),
            K::PageDown => BriefKey::Scroll(BRIEF_PAGE),
            K::Enter => BriefKey::Raw,
            K::Esc => BriefKey::Back,
            _ => BriefKey::Other,
        },
        _ => BriefKey::Other,
    }
}

/// Moves a brief scroll `s` by `delta` lines, kept inside `lines`.
pub fn scroll_lines(s: &mut usize, delta: i32, lines: usize) {
    let d = usize::try_from(delta.unsigned_abs()).unwrap_or(usize::MAX);
    *s = if delta < 0 {
        s.saturating_sub(d)
    } else {
        s.saturating_add(d).min(lines.saturating_sub(1))
    };
}

/// The lens shell's Traffic state of a history tool (Proxy history,
/// Logger): the peek, the opened exchange and its request view, the fold
/// list. Session only.
#[derive(Debug, Clone, Default)]
pub struct TrafficLens {
    /// The peek under the list.
    pub peek: Peek,
    /// `Enter` opened the exchange: request │ response over the whole body
    /// (the list gives way; `Esc` goes back). The width levels and the
    /// exchange column are U5.
    pub exchange: bool,
    /// The opened exchange's request view.
    pub req_view: MsgView,
    /// The opened exchange's response view (UA2, EDITOR-03): raw or hex
    /// (a Render view, when on, is drawn over it; brief is the request's).
    pub resp_view: MsgView,
    /// The response shows its decoded view (playtest E6; raw only: hex is
    /// always the bytes as received).
    pub resp_decoded: bool,
    /// Brief lines of the opened request scrolled away.
    pub req_scroll: usize,
    /// The history view's body in the last lens frame (the peek's room).
    pub body: Option<Rect>,
    /// `[ui] brief_fold_headers`.
    pub fold: FoldList,
    /// The peek just opened: the host centres the selected row in the
    /// shorter list on the next layout (mock 4: #11 is the sixth of ten).
    pub recenter: bool,
    /// U5: the user's list ratio (percent of the list + exchange columns);
    /// `None` keeps the width level's default (L3).
    pub list_pct: Option<u16>,
    /// U5: the exchange column beside the list in the last lens frame
    /// (`None` in the one-column form and in an opened exchange).
    pub preview: Option<Rect>,
    /// U5: the terminal's width level, as the app last drew it
    /// ([`crate::tools::LensData::set_level`]); event handling lays out with it.
    pub level: crate::shell::levels::Level,
    /// The brief line counts of the shown exchange (QA-1727): a scroll step
    /// reads them instead of walking the body again.
    pub brief_lines: crate::tools::brief::LineCache,
    /// Playtest E3: `[ui] traffic_layout`, where the exchange goes.
    pub layout: crate::tools::traffic_layout::TrafficLayout,
    /// Playtest E3: the user's list share of the body height in the
    /// stacked forms (the peek, the pair at the bottom); `None` keeps the
    /// form's default.
    pub rows_pct: Option<u16>,
    /// The last frame showed one message at a time (P14).
    pub one: bool,
    /// The Traffic page on the left bar.
    pub(crate) page: crate::tools::proxy::page::Page,
    /// What HEXE derived about the request shows as a line over it (else
    /// one word on its rule).
    pub derived: bool,
}

/// Where the lens history view's parts go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LensRects {
    /// The list (zero rows in an opened exchange).
    pub list: Rect,
    /// The peek, rule included.
    pub peek: Option<Rect>,
    /// The opened exchange's request (zero otherwise).
    pub request: Rect,
    /// The opened exchange's response (zero otherwise).
    pub response: Rect,
    /// U5: the exchange column beside the list (two and three columns):
    /// `request` above `response` in it, heights split evenly.
    pub column: Option<Rect>,
    /// Playtest E3: the pair under the list (rules included): `request` │
    /// `response` in it, stacked when narrow.
    pub below: Option<Rect>,
    /// PT042-A P14: the request and the response do not both fit; the one
    /// of them that is not empty is shown, the switch in its rule.
    pub one: bool,
}

impl LensRects {
    /// The same parts with one message at a time where the two, one above
    /// the other, do not fit ([`pair::one_fits`]); `response`: which one.
    pub fn one_at_a_time(mut self, response: bool) -> Self {
        let (req, resp) = (self.request, self.response);
        let stacked = req.area() > 0 && resp.area() > 0 && req.y != resp.y;
        if !stacked || !pair::one_fits(false, req.height + resp.height) {
            return self;
        }
        let whole = req.union(resp);
        let none = Rect {
            width: 0,
            height: 0,
            ..whole
        };
        (self.request, self.response) = if response {
            (none, whole)
        } else {
            (whole, none)
        };
        self.one = true;
        self
    }
}

/// `body` split into request and response at `pct` % of the first: side by
/// side when `cols` (the response after a one-cell separator), else
/// stacked. An empty request is a zero rect at `none`.
fn pair(body: Rect, pct: u16, cols: bool, none: Rect) -> [Rect; 2] {
    let pct = pct.min(100);
    let [mut req, mut resp] = if cols {
        let left =
            u16::try_from(u32::from(body.width) * u32::from(pct) / 100).unwrap_or(body.width);
        [
            Rect {
                width: left,
                ..body
            },
            Rect {
                x: body.x + left,
                width: body.width - left,
                ..body
            },
        ]
    } else {
        let top =
            u16::try_from(u32::from(body.height) * u32::from(pct) / 100).unwrap_or(body.height);
        [
            Rect {
                height: top,
                ..body
            },
            Rect {
                y: body.y + top,
                height: body.height - top,
                ..body
            },
        ]
    };
    if cols && resp.width > 0 {
        resp.x += 1;
        resp.width -= 1;
    }
    if req.area() == 0 {
        req = none;
    }
    [req, resp]
}

impl TrafficLens {
    /// The parts in the history view's `body`: an opened exchange takes it
    /// all (request │ response at `req_pct` %, side by side when `cols`,
    /// else stacked); otherwise the list, with the peek under it when open
    /// and it fits.
    pub fn rects(
        &self,
        body: Rect,
        req_pct: u16,
        cols: bool,
        level: crate::shell::levels::Level,
        page: bool,
    ) -> LensRects {
        use crate::tools::traffic_layout::{self as tl, Form};
        let none = Rect {
            height: 0,
            width: 0,
            ..body
        };
        let only_list = LensRects {
            list: body,
            peek: None,
            request: none,
            response: none,
            column: None,
            below: None,
            one: false,
        };
        if self.exchange {
            let [request, response] = pair(body, req_pct, cols, none);
            return LensRects {
                list: none,
                request,
                response,
                ..only_list
            };
        }
        match self.layout.form_beside(level, page) {
            // U5 (L3, L4): the exchange column previews the selected row
            // beside the list, request above response; E3: at every width
            // with `side`.
            Form::Side => {
                let (list, col) = tl::side_columns(level, body, self.list_pct);
                if col.width == 0 {
                    return only_list;
                }
                let top = col.height / 2;
                LensRects {
                    list,
                    request: Rect { height: top, ..col },
                    response: Rect {
                        y: col.y + top,
                        height: col.height - top,
                        ..col
                    },
                    column: Some(col),
                    ..only_list
                }
            }
            // E3: the pair under the list, request │ response (stacked
            // when narrow) at the opened exchange's ratio.
            Form::Bottom => match tl::stack(body, Form::Bottom, self.rows_pct) {
                Some((list, lower)) => {
                    let [request, response] = pair(lower, req_pct, cols, none);
                    LensRects {
                        list,
                        request,
                        response,
                        below: Some(lower),
                        ..only_list
                    }
                }
                None => only_list,
            },
            Form::Peek => match self
                .peek
                .open
                .then(|| tl::stack(body, Form::Peek, self.rows_pct))
                .flatten()
            {
                Some((list, peek)) => LensRects {
                    list,
                    peek: Some(peek),
                    ..only_list
                },
                None => only_list,
            },
        }
    }

    /// The form the layout takes at the last frame's width level.
    pub fn form(&self) -> crate::tools::traffic_layout::Form {
        self.layout.form_beside(self.level, self.page.on_rail)
    }

    /// True while the pair sits under the list (E3: the bottom form, no
    /// exchange opened over it).
    pub fn pair_shown(&self) -> bool {
        self.form() == crate::tools::traffic_layout::Form::Bottom && !self.exchange
    }

    /// True when an exchange sits beside or under the list at the last
    /// frame's width (the side form or the pair): the message viewers
    /// number their lines and keep their views (U5).
    pub fn has_exchange(&self) -> bool {
        self.form() != crate::tools::traffic_layout::Form::Peek
    }

    /// True while the exchange column previews beside the list (last
    /// frame): the peek key focuses it instead of opening a peek (L8).
    pub fn previewing(&self) -> bool {
        self.preview.is_some() && !self.exchange
    }

    /// Takes over where the last frame drew the exchange beside or under the
    /// list. True when it came or went: the line that names it is drawn by
    /// this, so one more frame is due.
    pub fn set_preview(&mut self, preview: Option<Rect>) -> bool {
        let came_or_went = self.preview.is_some() != preview.is_some();
        self.preview = preview;
        came_or_went
    }

    /// Opens the peek, or closes it when open. `Err` names why it cannot
    /// open (the toast): the body is too short.
    pub fn toggle_peek(&mut self) -> Result<(), &'static str> {
        if self.peek.open {
            self.peek.close();
            return Ok(());
        }
        if self.body.is_some_and(|b| content_rows(b.height).is_none()) {
            return Err("Too short for a peek");
        }
        self.peek.open();
        self.recenter = true;
        Ok(())
    }
}

/// The splitters of a lens history view (U5, E3): the list/exchange
/// divider (boundary 0) — the `│` beside the exchange column, the peek's
/// rule or the pair's top rule — and the request/response divider of an
/// opened exchange or the pair (boundary 1: the `│` side by side, the
/// response's rule stacked).
pub fn lens_gutters(r: &LensRects, _area: Rect) -> Vec<(usize, Rect)> {
    let mut out = Vec::new();
    if let Some(col) = r.column {
        if col.x > 0 && col.height > 0 {
            out.push((0, Rect::new(col.x - 1, col.y, 1, col.height)));
        }
        return out;
    }
    if let Some(lower) = r.peek.or(r.below).filter(|l| l.height > 0) {
        out.push((0, Rect { height: 1, ..lower }));
        if r.peek.is_some() {
            return out;
        }
    }
    let (req, resp) = (r.request, r.response);
    if req.area() > 0 && resp.area() > 0 {
        let geo = crate::shell::Geometry::Drawn;
        if req.y == resp.y {
            out.push((1, geo.vgutter(req, resp)));
        } else {
            out.push((1, Rect::new(req.x, geo.hgutter_y(req, resp), req.width, 1)));
        }
    }
    out
}

/// Records where the context lines go (U5, L7): beside an exchange column
/// the tool's line covers the list column and the exchange header the
/// column; an opened exchange's header covers the whole width (the list
/// gives way). The app reads them ([`crate::shell::levels::LINE_SLOT`],
/// [`crate::shell::levels::EXCHANGE_SLOT`]).
pub fn note_columns(hits: &mut HitMap, index: TabId, r: &LensRects, area: Rect, exchange: bool) {
    use crate::hit::LayoutNote;
    use crate::shell::levels::{EXCHANGE_SLOT, LINE_SLOT};
    if let Some(col) = r.column {
        hits.note(index, LINE_SLOT, LayoutNote::Area(r.list));
        hits.note(index, EXCHANGE_SLOT, LayoutNote::Area(col));
    } else if exchange {
        hits.note(index, EXCHANGE_SLOT, LayoutNote::Area(area));
    }
}

/// The exchange header of `summary` (U5, L7): `#id · host · time of day`
/// (`now` decides today's form; another tool than the proxy leads the
/// host), the row's comment right-aligned.
pub fn exchange_line(
    summary: &HistorySummary,
    now: SystemTime,
) -> crate::shell::exchange_line::ExchangeLine {
    crate::shell::exchange_line::ExchangeLine {
        id: format!("#{}", summary.id.0),
        source: from_text(summary),
        time: time_of_day(summary, now),
        comment: summary
            .comment
            .as_deref()
            .map(columns::note_line)
            .filter(|c| !c.is_empty()),
        words: Vec::new(),
        chip: None,
        back: None,
    }
}

/// Cells of a host's name in an exchange header.
const HEAD_HOST: u16 = 32;

/// Where the row went and which tool sent it: `shop.test`, `recast ·
/// shop.test` (the proxy's rows are the rule, so it is not named).
fn from_text(s: &HistorySummary) -> String {
    let origin = crate::tools::proxy::lens_list::origin_text(s.scheme, &s.host, s.port);
    let host = crate::ui::ellipsize(&origin, HEAD_HOST);
    if s.source == hexe_core::history::ToolSource::Proxy {
        host
    } else {
        format!("{} · {host}", columns::clean(&s.source.as_db()))
    }
}

/// What can be done with the shown exchange, as words on its header
/// (Traffic): each runs the action its key runs. The tag word reads the
/// exchange's `tags` once it has some (TAGS).
pub fn exchange_words(tags: &[String]) -> Vec<crate::shell::exchange_line::Word> {
    use crate::shell::exchange_line::Word;
    use crate::tools::proxy::actions::HistoryAction;
    [
        ("→ Recast".into(), Action::SendToRecast),
        ("→ Ritual".into(), Action::SendToRitual),
        (
            "● mark".into(),
            Action::History(HistoryAction::HighlightNext),
        ),
        ("note…".into(), Action::History(HistoryAction::Comment)),
        (tag_word(tags), Action::Tag(crate::tags::TagCmd::Edit)),
    ]
    .map(|(label, action)| Word {
        label,
        key: None,
        action,
    })
    .to_vec()
}

/// Cells of the tags on the exchange's tag word.
const TAG_WORD: u16 = 20;

/// `tag…`, or the exchange's tags.
fn tag_word(tags: &[String]) -> std::borrow::Cow<'static, str> {
    if tags.is_empty() {
        "tag…".into()
    } else {
        crate::tags::brief(tags, TAG_WORD).into()
    }
}

/// The exchange header for the shown record (`summary`), or, before one
/// is loaded, the selected row's bare `#id`; `None` with nothing selected.
pub fn exchange_line_of(
    summary: Option<&HistorySummary>,
    selected: Option<HistoryId>,
    now: SystemTime,
) -> Option<crate::shell::exchange_line::ExchangeLine> {
    match (summary, selected) {
        (Some(s), _) => Some(exchange_line(s, now)),
        (None, Some(id)) => Some(crate::shell::exchange_line::ExchangeLine {
            id: format!("#{}", id.0),
            source: String::new(),
            time: String::new(),
            comment: None,
            words: Vec::new(),
            chip: None,
            back: None,
        }),
        (None, None) => None,
    }
}

/// A persisted lens list ratio (`[layout.<tool>]`'s third value): 1–99 %,
/// else the width level's default (`0` is written for the default).
pub fn list_pct(p: u16) -> Option<u16> {
    (1..=99).contains(&p).then_some(p)
}

/// The list ratio after dragging the list/exchange `│` `delta` cells in the
/// laid-out `r` (U5); `None` without an exchange column.
pub fn resize_list(
    r: &LensRects,
    level: crate::shell::levels::Level,
    pct: Option<u16>,
    delta: i32,
) -> Option<u16> {
    let col = r.column?;
    let cols = r.list.width.saturating_add(1).saturating_add(col.width);
    Some(crate::tools::traffic_layout::side_resize(
        level, cols, pct, delta,
    ))
}

/// The stacked share after dragging the peek's or the pair's top rule
/// `delta` rows in the laid-out `r` (E3); `None` without either.
pub fn resize_rows(r: &LensRects, traffic: &TrafficLens, delta: i32) -> Option<u16> {
    let lower = r.peek.or(r.below)?;
    let h = r.list.height.saturating_add(lower.height);
    crate::tools::traffic_layout::resize_rows(h, traffic.form(), traffic.rows_pct, delta)
}

/// The lens list's hints beside or over the exchange: no peek. What a row
/// gets most often first; they drop from the right.
pub const LIST_HINTS_WIDE: &[crate::tools::Hint] = &[
    crate::tools::Hint::new(Action::Confirm, "open"),
    crate::tools::HINT_TO_RECAST,
    crate::tools::Hint::new(Action::SendToRitual, "ritual"),
    HINT_MARK,
    HINT_NOTE,
    HINT_TAG,
    crate::tools::HINT_FILTER,
    crate::tools::Hint::new(
        Action::Insertion(crate::tools::insertion::InsertionCmd::Toggle),
        "points",
    ),
    crate::tools::HINT_PIVOT,
];

/// An exchange pane's hints under the lens, opened or beside the list (U5
/// review, mock 6: `^R recast · ^I ritual · F9 points · Esc back`). The way
/// back (`Esc`, the live chord) is kept like `^P palette`.
pub const EXCHANGE_HINTS: &[crate::tools::Hint] = &[
    crate::tools::HINT_TO_RECAST,
    crate::tools::Hint::new(Action::SendToRitual, "ritual"),
    crate::tools::Hint::new(
        Action::Insertion(crate::tools::insertion::InsertionCmd::Toggle),
        "points",
    ),
    crate::tools::Hint::new(Action::Cancel, "back").kept(),
];

/// A rendering response pane in an opened exchange (UX-01-03): the render
/// keys, and the way back kept.
pub const RENDERING_EXCHANGE_HINTS: &[crate::tools::Hint] = &[
    crate::render_view::HINT_SHOW_RAW,
    crate::render_view::HINT_CYCLE,
    crate::tools::Hint::new(Action::Cancel, "back").kept(),
];

/// Why Resize panes has nothing to move in a history view: the list alone
/// (the auto layout under 100 cells with the peek closed, or a body too
/// short for the pair). E3: the peek, the pair and the column all have a
/// divider.
pub fn no_split_reason(traffic: &TrafficLens) -> &'static str {
    if traffic.form() == crate::tools::traffic_layout::Form::Peek {
        "one pane here · peek or exchange"
    } else {
        "one pane here · open the exchange"
    }
}

/// Content rows of a peek under a list area `body` rows tall: at most
/// [`MAX_ROWS`], leaving the list [`LIST_MIN`] rows and the rule one;
/// `None` when that leaves fewer than [`MIN_ROWS`].
pub fn content_rows(body: u16) -> Option<u16> {
    let n = MAX_ROWS.min(body.saturating_sub(LIST_MIN + 1));
    (n >= MIN_ROWS).then_some(n)
}

/// The list and the peek (its rule included) in `body`; `None` when the
/// peek does not fit.
pub fn split(body: Rect) -> Option<(Rect, Rect)> {
    let n = content_rows(body.height)?;
    let peek_h = n + 1;
    let list = Rect {
        height: body.height - peek_h,
        ..body
    };
    let peek = Rect {
        y: body.y + list.height,
        height: peek_h,
        ..body
    };
    Some((list, peek))
}

/// True when the request and response sit side by side in a peek `width`
/// cells wide (brief §2: from 110 cells).
pub fn side_by_side(width: u16) -> bool {
    width >= SIDE_BY_SIDE
}

/// Where the parts go inside the peek's content area.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Parts {
    /// The request part.
    pub request: Rect,
    /// The response part.
    pub response: Rect,
    /// The dashed rule row (stacked).
    pub dashed: Option<Rect>,
    /// The `│` column (side by side).
    pub separator: Option<Rect>,
}

/// The parts of a content area: side by side from [`SIDE_BY_SIDE`] cells
/// (the request takes the odd cell), else stacked with the dashed rule
/// between, each part the rows it needs (`need`: request, response) while
/// both fit, else split evenly with the shorter one whole.
pub fn parts(content: Rect, need: [usize; 2]) -> Parts {
    if content.is_empty() {
        return Parts::default();
    }
    if side_by_side(content.width) {
        let left = content.width.div_ceil(2);
        let right = content.width.saturating_sub(left + 1);
        return Parts {
            request: Rect {
                width: left,
                ..content
            },
            response: Rect {
                x: content.x + left + 1,
                width: right,
                ..content
            },
            dashed: None,
            separator: Some(Rect {
                x: content.x + left,
                width: 1,
                ..content
            }),
        };
    }
    let usable = usize::from(content.height.saturating_sub(1));
    let [req, resp] = need;
    let half = usable / 2;
    let req_rows = if req + resp <= usable || req <= half {
        req.min(usable)
    } else if resp <= usable - half {
        usable - resp
    } else {
        usable - half
    };
    let req_rows = u16::try_from(req_rows).unwrap_or(0);
    let request = Rect {
        height: req_rows,
        ..content
    };
    let dashed = Rect {
        y: content.y + req_rows,
        height: 1,
        ..content
    };
    let response = Rect {
        y: dashed.y + 1,
        height: content.height.saturating_sub(req_rows + 1),
        ..content
    };
    Parts {
        request,
        response,
        dashed: Some(dashed),
        separator: None,
    }
}

/// What the peek shows: the loaded exchange (possibly the previous row's
/// while the new one loads).
#[derive(Debug, Clone, Copy)]
pub struct Subject<'a> {
    /// The row (its id, source, time, size, status, comment).
    pub summary: &'a HistorySummary,
    /// The request viewer.
    pub request: &'a Editor,
    /// The response viewer, if one was recorded.
    pub response: Option<&'a Editor>,
    /// The wall clock ([`crate::tools::RenderCx::now`]): whether the row's
    /// time prints as today's.
    pub now: SystemTime,
}

/// What [`render`] drew that the host records.
#[derive(Debug, Clone, Copy, Default)]
pub struct Drawn {
    /// The raw request editor's geometry (raw view).
    pub request: Option<EditorView>,
    /// The raw response editor's geometry (raw view).
    pub response: Option<EditorView>,
}

/// When the row started, as an exchange header says it (U5 review, L7):
/// [`when`] of its start.
fn time_of_day(s: &HistorySummary, now: SystemTime) -> String {
    when(s.started, now)
}

/// A timestamp in an exchange header, in UTC like the list's `UTC` column
/// (the app keeps every clock in UTC; the label says so): `13:46:10 UTC`
/// on `now`'s UTC day, else `11-17 13:46 UTC`.
pub fn when(t: SystemTime, now: SystemTime) -> String {
    if crate::tools::oracle::text::same_day(t, now) {
        format!("{} UTC", columns::clock(t))
    } else {
        let full = crate::tools::oracle::text::date_clock(t);
        // `MM-DD HH:MM:SS` → `MM-DD HH:MM`.
        format!("{} UTC", full.get(..11).unwrap_or(&full))
    }
}

/// The response time a rule shows (U4 review): the exchange's total time,
/// only when a response was recorded. The one source for the peek's rule
/// and an opened exchange's or the exchange column's response rule.
pub fn response_took(s: &HistorySummary, has_response: bool) -> Option<std::time::Duration> {
    s.timings.total.filter(|_| has_response)
}

/// A duration in a rule: `0 ms`, `120 ms`, `1.2 s`.
pub fn rule_time(d: std::time::Duration) -> String {
    let ms = d.as_millis();
    if ms < 1000 {
        format!("{ms} ms")
    } else if ms < 10_000 {
        format!("{:.1} s", d.as_secs_f64())
    } else {
        format!("{} s", d.as_secs())
    }
}

/// The exchange header (L18 item 4), fullest first: `#11 · shop.test ·
/// 13:46:10 UTC`, then without the time of day, then `#11`.
pub fn exchange_headers(s: &HistorySummary, now: SystemTime, host: bool) -> [String; 3] {
    let id = format!("#{}", s.id.0);
    let source = if host {
        from_text(s)
    } else {
        columns::clean(&s.source.as_db())
    };
    [
        format!("{id} · {source} · {}", time_of_day(s, now)),
        format!("{id} · {source}"),
        id,
    ]
}

/// The meta of a response rule, fullest first (`status reason · size ·
/// time`, the status only when `status` is shown): time drops first, then
/// size, then the reason; the code never drops.
pub fn meta_variants(
    status: Option<(u16, String)>,
    size: Option<u64>,
    took: Option<std::time::Duration>,
) -> Vec<Vec<String>> {
    let size = size.map(columns::size);
    let took = took.map(rule_time);
    let code = status.as_ref().map(|(c, _)| c.to_string());
    let full_status = status.as_ref().map(|(c, r)| {
        if r.is_empty() {
            c.to_string()
        } else {
            format!("{c} {r}")
        }
    });
    let mut out = Vec::new();
    let with = |st: &Option<String>, sz: bool, t: bool| -> Vec<String> {
        st.iter()
            .cloned()
            .chain(size.iter().filter(|_| sz).cloned())
            .chain(took.iter().filter(|_| t).cloned())
            .collect()
    };
    out.push(with(&full_status, true, true));
    out.push(with(&full_status, true, false));
    out.push(with(&full_status, false, false));
    out.push(with(&code, false, false));
    out.dedup();
    out
}

/// The view switch items of the peek: (label, action, active).
pub fn switch_items(view: PeekView) -> [(&'static str, Action, bool); 2] {
    [
        (
            "brief",
            Action::View(ViewCmd::Brief),
            view == PeekView::Brief,
        ),
        ("raw", Action::View(ViewCmd::Raw), view == PeekView::Raw),
    ]
}

/// Cells a view switch of `labels` takes: each item padded by a space on
/// both sides (so two spaces between items).
pub fn switch_width(labels: &[&str]) -> u16 {
    labels
        .iter()
        .map(|l| crate::ui::width(l).saturating_add(2))
        .fold(0u16, u16::saturating_add)
}

/// Draws a view switch with its left edge at `x` on row `y`; each item is
/// a hit target. Returns the cells used.
pub fn draw_switch(
    items: &[(&str, Action, bool)],
    x: u16,
    y: u16,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) -> u16 {
    let mut at = x;
    for (label, action, active) in items {
        let text = format!(" {label} ");
        let w = crate::ui::width(&text);
        let style = if *active {
            theme.active_subtab()
        } else {
            theme.muted()
        };
        let r = Rect::new(at, y, w, 1);
        frame.render_widget(Paragraph::new(Span::styled(text, style)), r);
        hits.push(r, HitTarget::Button(Box::new(action.clone())));
        at = at.saturating_add(w);
    }
    at.saturating_sub(x)
}

/// A lens message rule's titles (shell.md L5, L18: name, size and, for a
/// response, time; the status only while line 1 is off screen), fullest
/// first: time drops, then size, then the reason.
pub fn rule_titles(
    name: &str,
    status: Option<(u16, String)>,
    size: Option<u64>,
    took: Option<std::time::Duration>,
) -> Vec<String> {
    meta_variants(status, size, took)
        .into_iter()
        .map(|parts| {
            std::iter::once(name.to_owned())
                .chain(parts)
                .collect::<Vec<_>>()
                .join(" · ")
        })
        .collect()
}

/// The cells [`message_rule`] gives its title (and whatever shares the
/// rule's free run with it) for a rule with `switch` in `rect`.
pub fn title_room(
    switch: &[(&str, Action, bool)],
    focused: bool,
    caveat: bool,
    rect: Rect,
    theme: &Theme,
) -> u16 {
    let labels: Vec<&str> = switch.iter().map(|(l, _, _)| *l).collect();
    let sw = if switch.is_empty() {
        0
    } else {
        switch_width(&labels)
    };
    let lead = if focused { 4 } else { 2 };
    let mark = crate::tools::caveat_mark_width(caveat, focused, theme);
    // `─ ` (+ `▸ `) title, a space, the switch, the closing rule cell: the
    // fill may be empty (mock 5: `194 B  raw  render ─`).
    rect.width.saturating_sub(sw + lead + mark + 2)
}

/// Draws a lens message pane's rule: the first of `titles` that fits, the
/// view `switch` at the right end (each item a hit target) and `note` (the
/// selected row's comment, muted) in the free run; returns the inner area.
#[allow(clippy::too_many_arguments)] // one rule, all of it pane state
pub fn message_rule(
    titles: &[String],
    switch: &[(&str, Action, bool)],
    focused: bool,
    caveat: bool,
    note: Option<&str>,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) -> Rect {
    let labels: Vec<&str> = switch.iter().map(|(l, _, _)| *l).collect();
    let sw = if switch.is_empty() {
        0
    } else {
        switch_width(&labels)
    };
    let room = title_room(switch, focused, caveat, rect, theme);
    let title = titles
        .iter()
        .find(|t| crate::ui::width(t) <= room)
        .or_else(|| titles.last())
        .cloned()
        .unwrap_or_default();
    let mut block = crate::tools::pane_block_marked(&title, focused, caveat, theme);
    let show_switch = sw > 0 && rect.width > sw + 8;
    if show_switch {
        let (glyph, color) = if focused {
            (crate::shell::RULE_FOCUS, theme.border_focus)
        } else {
            (crate::shell::RULE, theme.border)
        };
        block = block.title(
            Line::from(vec![
                Span::raw(" ".repeat(usize::from(sw))),
                Span::styled(glyph, Style::default().fg(color)),
            ])
            .alignment(ratatui::layout::Alignment::Right),
        );
    }
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    if show_switch {
        let x = rect.right().saturating_sub(1 + sw);
        draw_switch(switch, x, rect.y, frame, hits, theme);
    }
    if let Some(n) = note.map(columns::clean).filter(|n| !n.trim().is_empty()) {
        let line = Line::from(Span::styled(n, theme.muted()));
        crate::tools::border::draw_in_rule(&line, rect, frame.buffer_mut());
    }
    inner
}

/// Draws the status part of a message rule (`· 201 Created`) in its
/// `http.status_*` colour, bold (L18 item 2); `code` is the status the
/// title carries, `None` when it carries none.
pub fn paint_status(code: Option<u16>, rect: Rect, buf: &mut Buffer, theme: &Theme) {
    let Some(code) = code else { return };
    let y = rect.y;
    let cells: Vec<String> = (rect.x..rect.right())
        .map(|x| {
            buf.cell((x, y))
                .map_or(String::new(), |c| c.symbol().to_owned())
        })
        .collect();
    let digits: Vec<String> = code.to_string().chars().map(String::from).collect();
    let start = (2..cells.len().saturating_sub(digits.len())).find(|&i| {
        cells.get(i - 2).is_some_and(|c| c == "·")
            && cells.get(i - 1).is_some_and(|c| c == " ")
            && cells
                .get(i..i + digits.len())
                .is_some_and(|w| w == digits.as_slice())
    });
    let Some(start) = start else { return };
    // To the next ` · `, or the space before the fill.
    let mut end = start + digits.len();
    while let Some(c) = cells.get(end) {
        let next = cells.get(end + 1).map(String::as_str);
        if c == " " && matches!(next, Some("·") | Some("─") | Some("━") | None) {
            break;
        }
        end += 1;
    }
    let style =
        crate::tools::proxy::render::status_style(Some(code), theme).add_modifier(Modifier::BOLD);
    for i in start..end {
        let x = rect.x.saturating_add(u16::try_from(i).unwrap_or(u16::MAX));
        if let Some(cell) = buf.cell_mut((x, y)) {
            cell.set_style(style);
        }
    }
}

/// The response's status and reason as its line 1 reads (`201`,
/// `Created`), from the row and the response bytes.
pub fn status_of(s: &HistorySummary, response: Option<&Editor>) -> Option<(u16, String)> {
    let code = s.status?;
    let reason = response
        .and_then(|ed| {
            let msg = ed.message();
            let span = msg.status_line()?.reason?;
            Some(columns::clean(&msg.span_text(span)))
        })
        .unwrap_or_default();
    Some((code, columns::fit(&reason, 24).trim_end().to_owned()))
}

/// Draws the peek in `rect` (rule plus content): `subject` is what it
/// shows, `empty` the text when there is nothing (loading, no selection).
#[allow(clippy::too_many_arguments)] // one peek, its host's state
pub fn render(
    peek: &Peek,
    subject: Option<Subject<'_>>,
    empty: &[String],
    fold: &FoldList,
    tool: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) -> Drawn {
    let mut drawn = Drawn::default();
    if rect.height < 2 || rect.width < 8 {
        return drawn;
    }
    let content = Rect {
        y: rect.y + 1,
        height: rect.height - 1,
        ..rect
    };
    let id = subject.map(|s| s.summary.id);
    let Some(s) = subject else {
        let block = crate::tools::pane_block("Peek", false, theme);
        frame.render_widget(block, rect);
        draw_switch_on_rule(peek, &[], rect, frame, hits, theme);
        crate::tools::proxy::render::empty_state(empty, content, frame, theme);
        return drawn;
    };
    // Content first: whether the response's line 1 is on screen decides
    // the rule.
    let need = match peek.view {
        PeekView::Brief => [
            brief_rows(s.request, fold),
            s.response.map_or(1, |r| brief_rows(r, fold)),
        ],
        PeekView::Raw => [usize::MAX / 4, usize::MAX / 4],
    };
    let parts = parts(content, need);
    let pad = |r: Rect| Rect {
        x: r.x.saturating_add(1),
        width: r
            .width
            .saturating_sub(if side_by_side(content.width) { 1 } else { 2 }),
        ..r
    };
    hits.push(
        parts.request,
        HitTarget::Pane {
            tool,
            pane: PANE_REQUEST,
        },
    );
    hits.push(
        parts.response,
        HitTarget::Pane {
            tool,
            pane: PANE_RESPONSE,
        },
    );
    // Whether the response's line 1 is on screen decides the rule; the rule
    // (a block over the whole peek, its base style included) is drawn
    // before the content, so it never repaints the brief's or the raw
    // view's own colours (U4 review: the fold line, the syntax runs).
    let line1_shown = match (peek.view, s.response) {
        (_, None) => true,
        (PeekView::Brief, Some(_)) => peek.scroll(1, id) == 0 && parts.response.height > 0,
        (PeekView::Raw, Some(r)) => r.at_top() && parts.response.height > 0,
    };
    draw_rule(peek, s, line1_shown, rect, frame, hits, theme);
    // Q6: the tutorial's anchors for the peek's two messages.
    hits.name(parts.request, crate::tutorial::anchor::Region::Request);
    hits.name(
        parts.response,
        crate::tutorial::anchor::Region::PeekResponse,
    );
    match peek.view {
        PeekView::Brief => {
            let d = crate::tools::brief::draw(
                s.request,
                fold,
                peek.scroll(0, id),
                pad(parts.request),
                frame.buffer_mut(),
                theme,
            );
            push_fold(d.fold, hits);
            match s.response {
                Some(r) => {
                    let scroll = peek.scroll(1, id);
                    let d = crate::tools::brief::draw(
                        r,
                        fold,
                        scroll,
                        pad(parts.response),
                        frame.buffer_mut(),
                        theme,
                    );
                    push_fold(d.fold, hits);
                }
                None => no_response(s.summary, pad(parts.response), frame, theme),
            }
        }
        PeekView::Raw => {
            drawn.request =
                Some(
                    s.request
                        .render(pad(parts.request), frame.buffer_mut(), theme, false),
                );
            match s.response {
                Some(r) => {
                    drawn.response =
                        Some(r.render(pad(parts.response), frame.buffer_mut(), theme, false));
                }
                None => no_response(s.summary, pad(parts.response), frame, theme),
            }
        }
    }
    draw_dividers(&parts, frame, theme);
    drawn
}

/// Draws what parts the two messages: the dashed rule (stacked) or the
/// `│` column (side by side).
pub fn draw_dividers(parts: &Parts, frame: &mut Frame, theme: &Theme) {
    if let Some(d) = parts.dashed.filter(|d| d.height > 0) {
        let glyph = theme.glyphs.dashed_rule();
        let n = usize::from(d.width.saturating_sub(2));
        frame.buffer_mut().set_stringn(
            d.x + 1,
            d.y,
            glyph.repeat(n),
            n,
            Style::default().fg(theme.border),
        );
    }
    if let Some(sep) = parts.separator {
        let style = Style::default().fg(theme.border);
        for y in sep.y..sep.bottom() {
            frame
                .buffer_mut()
                .set_string(sep.x, y, crate::shell::SEPARATOR, style);
        }
    }
}

/// Rows the brief of `ed` asks for (logical lines, counted up to a cap so
/// a huge body costs nothing).
fn brief_rows(ed: &Editor, fold: &FoldList) -> usize {
    crate::tools::brief::line_count_up_to(ed.message(), fold, usize::from(MAX_ROWS) + 1)
}

/// Records the fold line as a hit target: a click shows `raw`.
fn push_fold(fold: Option<Rect>, hits: &mut HitMap) {
    if let Some(r) = fold {
        hits.push(r, HitTarget::Button(Box::new(Action::View(ViewCmd::Raw))));
        hits.name(r, crate::tutorial::anchor::Region::FoldLine);
    }
}

/// The muted line where a response would be.
pub fn no_response(s: &HistorySummary, area: Rect, frame: &mut Frame, theme: &Theme) {
    if area.is_empty() {
        return;
    }
    let text = columns::fit(&crate::tools::proxy::Proxy::summary_outcome(s), area.width);
    frame.render_widget(
        Paragraph::new(Span::styled(text, theme.muted())),
        Rect { height: 1, ..area },
    );
}

/// The peek's rule: the exchange header, the row's words (§19) or its
/// comment, the response meta and the view switch (fitted as the module
/// docs say; the words outlast the time, the meta and the host, which the
/// list's row says too).
pub fn draw_rule(
    peek: &Peek,
    s: Subject<'_>,
    line1_shown: bool,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) {
    let sum = s.summary;
    let status = (!line1_shown).then(|| status_of(sum, s.response)).flatten();
    let size = s.response.and(sum.response_len);
    let status_shown = status.is_some();
    let metas = meta_variants(status, size, response_took(sum, s.response.is_some()));
    // The Map's card names the host already.
    let heads = exchange_headers(sum, s.now, peek.switch.is_empty());
    // `pretty` gives way to the size and time, unless it is on (P-DE-8).
    let full = heads.first().map_or(0, |h| crate::ui::width(h))
        + metas
            .first()
            .map_or(0, |m| crate::ui::width(&m.join(" · ")) + 3)
        + peek.switch_cells()
        + 5;
    let slim = (full > rect.width && peek.switch.contains(&(ViewCmd::Pretty, false))).then(|| {
        let mut p = peek.clone();
        p.switch.retain(|v| *v != (ViewCmd::Pretty, false));
        p
    });
    let peek = slim.as_ref().unwrap_or(peek);
    let switch = peek.switch_cells();
    // `─ ` + header + ` ` … ` ` + meta + `  ` + switch + `─`.
    let fits = |head: &str, meta: &[String], width: u16| -> bool {
        let meta_w = if meta.is_empty() {
            0
        } else {
            crate::ui::width(&meta.join(" · ")).saturating_add(3)
        };
        2u16.saturating_add(crate::ui::width(head))
            .saturating_add(2)
            .saturating_add(meta_w)
            .saturating_add(switch)
            .saturating_add(1)
            <= width
    };
    let words = exchange_words(&sum.tags);
    let note = sum
        .comment
        .as_deref()
        .map(columns::note_line)
        .filter(|c| !c.is_empty());
    let words_w = crate::shell::exchange_line::words_width(
        &words,
        false,
        note.as_deref(),
        crate::shell::exchange_line::WORD_GAP,
    );
    let full = metas.first().map_or(&[][..], Vec::as_slice);
    // The status goes only with the words (line 1 is off screen then).
    let least: &[String] = if status_shown {
        metas.last().map_or(&[][..], Vec::as_slice)
    } else {
        &[]
    };
    // Traffic's words: they act on the list's row. The Map's preview (it
    // brings its own switch) has the header and the meta.
    let forms = [(0, full), (1, full), (1, least), (2, least)];
    let with_words = forms
        .into_iter()
        .filter(|_| peek.switch.is_empty())
        .filter_map(|(h, m)| heads.get(h).map(|h| (h, m)))
        .find(|(h, m)| {
            // A space at each end of the words and a rule cell before them.
            fits(h, m, rect.width.saturating_sub(words_w.saturating_add(3)))
        });
    if let Some((head, meta)) = with_words {
        let block = crate::tools::pane_block(head, peek.focused, theme);
        frame.render_widget(block, rect);
        let used = draw_switch_on_rule(peek, meta, rect, frame, hits, theme);
        let right = rect.right().saturating_sub(used.saturating_add(2));
        let left = rect
            .x
            .saturating_add(crate::ui::width(head))
            .saturating_add(5);
        // The words with the space on each side of them.
        let run = words_w.min(right.saturating_sub(left));
        let at = Rect {
            x: right.saturating_sub(run),
            width: run,
            height: 1,
            ..rect
        };
        let buf = frame.buffer_mut();
        for x in at.x.saturating_sub(1)..at.right().saturating_add(1).min(rect.right()) {
            if let Some(c) = buf.cell_mut((x, at.y)) {
                c.set_symbol(" ");
            }
        }
        crate::shell::exchange_line::draw_words(
            &words,
            (false, crate::shell::exchange_line::WORD_GAP),
            note.as_deref(),
            at,
            buf,
            hits,
            theme,
        );
        return;
    }
    let mut choice: Option<(&String, &[String])> = None;
    'outer: for head in heads.iter().take(1) {
        for m in &metas {
            if fits(head, m, rect.width) {
                choice = Some((head, m));
                break 'outer;
            }
        }
    }
    if choice.is_none() {
        let last = metas.last().map_or(&[][..], Vec::as_slice);
        for head in heads.iter().skip(1) {
            if fits(head, last, rect.width) {
                choice = Some((head, last));
                break;
            }
        }
    }
    let (head, meta) = choice.unwrap_or((&heads[2], &[]));
    let block = crate::tools::pane_block(head, peek.focused, theme);
    frame.render_widget(block, rect);
    draw_switch_on_rule(peek, meta, rect, frame, hits, theme);
    if let Some(c) = sum.comment.as_deref() {
        let text = columns::note_line(c);
        if !text.is_empty() {
            let line = Line::from(Span::styled(text, theme.muted()));
            crate::tools::border::draw_in_rule(&line, rect, frame.buffer_mut());
        }
    }
}

/// Draws `meta` (the first part in its status colour when it is a status)
/// and the switch at the right end of the rule; returns the cells used.
fn draw_switch_on_rule(
    peek: &Peek,
    meta: &[String],
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) -> u16 {
    let items = peek.items();
    let sw = peek.switch_cells();
    let right = rect.right().saturating_sub(1);
    let sx = right.saturating_sub(sw);
    if sx <= rect.x + 2 {
        return 0;
    }
    let y = rect.y;
    let buf: &mut Buffer = frame.buffer_mut();
    // A space before the switch's first pad (the meta's double gap).
    if let Some(c) = buf.cell_mut((sx.saturating_sub(1), y)) {
        c.set_symbol(" ");
    }
    draw_switch(&items, sx, y, frame, hits, theme);
    if meta.is_empty() {
        return sw + 1;
    }
    let text = meta.join(" · ");
    let w = crate::ui::width(&text);
    let mx = sx.saturating_sub(w.saturating_add(2));
    if mx <= rect.x + 2 {
        return sw + 1;
    }
    let buf = frame.buffer_mut();
    if let Some(c) = buf.cell_mut((mx.saturating_sub(1), y)) {
        c.set_symbol(" ");
    }
    // A status part (`201 Created`) in its class colour, bold.
    let mut x = mx;
    for (i, part) in meta.iter().enumerate() {
        if i > 0 {
            buf.set_string(x, y, " · ", theme.muted());
            x += 3;
        }
        let is_status = part
            .split(' ')
            .next()
            .is_some_and(|c| c.len() == 3 && c.bytes().all(|b| b.is_ascii_digit()))
            && i == 0;
        let style = if is_status {
            let code = part.get(..3).and_then(|c| c.parse::<u16>().ok());
            crate::tools::proxy::render::status_style(code, theme).add_modifier(Modifier::BOLD)
        } else {
            theme.muted()
        };
        buf.set_string(x, y, part, style);
        x += crate::ui::width(part);
    }
    if let Some(c) = buf.cell_mut((x, y)) {
        c.set_symbol(" ");
    }
    sw + 3 + w
}

#[cfg(test)]
mod tests {
    use super::*;

    /// U5 review (L7): an exchange header's time says it is UTC, and a row
    /// from another UTC day reads `11-17 13:46 UTC`.
    #[test]
    fn exchange_times_are_labelled_utc_with_an_other_day_form() {
        let at = |s: u64| std::time::UNIX_EPOCH + std::time::Duration::from_secs(s);
        // 2026-11-18 13:46:10 UTC; "now" 2026-11-18 14:00:00 UTC.
        let row = at(1_795_009_570);
        let now = at(1_795_010_400);
        assert_eq!(when(row, now), "13:46:10 UTC");
        // The day before, and just past midnight UTC the next day.
        assert_eq!(when(at(1_795_009_570 - 86_400), now), "11-17 13:46 UTC");
        assert_eq!(when(row, at(1_795_046_400)), "11-18 13:46 UTC");
        assert_eq!(crate::tools::wall_now(), now, "tests draw on the mock day");
    }

    #[test]
    fn content_rows_follow_the_height() {
        // 80×24: 22 body rows → 11 (the list keeps 10: header + 9): the
        // mock's messages whole, `Host` among them (P-DE-5).
        assert_eq!(content_rows(22), Some(11));
        // 60×16: 14 → 8 (min(11, avail − 6)): the list keeps 4 rows.
        assert_eq!(content_rows(14), Some(8));
        assert_eq!(content_rows(9), Some(3));
        assert_eq!(content_rows(8), None, "too short");
        assert_eq!(content_rows(0), None);
        assert_eq!(content_rows(200), Some(11));
        let (list, peek) = split(Rect::new(0, 1, 80, 22)).unwrap_or_default();
        assert_eq!((list.y, list.height, peek.y, peek.height), (1, 10, 11, 12));
    }

    #[test]
    fn side_by_side_from_110_cells() {
        assert!(!side_by_side(80));
        assert!(!side_by_side(109));
        assert!(side_by_side(110));
        let p = parts(Rect::new(0, 0, 120, 10), [5, 4]);
        assert_eq!(p.request, Rect::new(0, 0, 60, 10));
        assert_eq!(p.separator, Some(Rect::new(60, 0, 1, 10)));
        assert_eq!(p.response, Rect::new(61, 0, 59, 10));
        assert!(p.dashed.is_none());
    }

    #[test]
    fn stacked_parts_take_what_they_need() {
        // Mock 4: 5 + dashed + 4 = 10.
        let p = parts(Rect::new(0, 12, 80, 10), [5, 4]);
        assert_eq!(p.request.height, 5);
        assert_eq!(p.dashed, Some(Rect::new(0, 17, 80, 1)));
        assert_eq!((p.response.y, p.response.height), (18, 4));
        // A long request leaves the short response whole.
        let p = parts(Rect::new(0, 0, 80, 10), [40, 3]);
        assert_eq!((p.request.height, p.response.height), (6, 3));
        // A long response leaves the short request whole.
        let p = parts(Rect::new(0, 0, 80, 10), [2, 40]);
        assert_eq!((p.request.height, p.response.height), (2, 7));
        // Both long: even.
        let p = parts(Rect::new(0, 0, 80, 10), [40, 40]);
        assert_eq!((p.request.height, p.response.height), (5, 4));
    }

    #[test]
    fn meta_drops_time_then_size_then_reason() {
        let v = meta_variants(
            Some((201, "Created".into())),
            Some(193),
            Some(std::time::Duration::from_millis(0)),
        );
        assert_eq!(
            v,
            [
                vec!["201 Created", "193 B", "0 ms"],
                vec!["201 Created", "193 B"],
                vec!["201 Created"],
                vec!["201"],
            ]
        );
        let v = meta_variants(None, Some(193), Some(std::time::Duration::from_millis(2)));
        assert_eq!(
            v.first(),
            Some(&vec!["193 B".to_owned(), "2 ms".to_owned()])
        );
        assert_eq!(rule_time(std::time::Duration::from_millis(1234)), "1.2 s");
    }

    #[test]
    fn scroll_is_per_record_and_clamped() {
        let mut p = Peek::default();
        p.open();
        let a = Some(HistoryId(1));
        p.scroll_by(1, 3, 10, a);
        assert_eq!(p.scroll(1, a), 3);
        p.scroll_by(1, 30, 10, a);
        assert_eq!(p.scroll(1, a), 9);
        p.scroll_by(1, -100, 10, a);
        assert_eq!(p.scroll(1, a), 0);
        p.scroll_by(0, 2, 10, a);
        assert_eq!(p.scroll(0, Some(HistoryId(2))), 0, "another record");
    }
}
