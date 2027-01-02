//! Proxy: the intercept queue (B3), the HTTP history table (B7) and the
//! WebSockets history (B5).
//!
//! A one-row sub-tab strip at the top picks the view, as the
//! "Intercept | HTTP history | WebSockets history" tabs do: [`intercept`]
//! documents the intercept view, [`websockets`] the WebSockets one. `Ctrl+F` / `Ctrl+D` act on the intercept view's current
//! item while that view is shown; from the history view and other tools
//! (where the message is not visible) they only say where to go. `Ctrl+T`
//! toggles intercept from anywhere. A queued message never switches tools
//! or views by itself.
//!
//! The history view has three panes in reading order: **HTTP history** (top), **Request** and
//! **Response** (side by side below; stacked under 80 columns). The table
//! is a virtualised window over the history store ([`table`]); the message
//! panes embed the C3 [`Editor`] read-only. It shows the proxy's own rows
//! only (a `source = proxy` base): Recast and Ritual record into the
//! same store, and the Logger shows every tool's rows (G3).
//!
//! Keyboard (chain `[List, History, Proxy]`): `j`/`k`/arrows, PgUp/PgDn,
//! Home/End/`g`/`G` move the selection (the first `↑` with nothing
//! selected takes the last visible row, `↓` the first); `/` opens the
//! filter bar (chain `[TextInput, List, History, Proxy]`, typing queries
//! after 150 ms; Enter applies now, Esc restores the filter it opened
//! with, Tab or a click elsewhere keeps the text); Enter on a row focuses
//! its request. `h`/`H` cycle the highlight, `c` comments (Enter or blur
//! saves, Esc discards), `Del` asks to delete (Cancel is the default; `Del`
//! again or `y` deletes), `s`/`S` sort by the next column / reverse, `x`
//! clears the filters. Quick filters, "select newest" and column
//! visibility are palette actions (`Proxy: …`).
//!
//! The list is newest first (`#` descending, playtest B3; no config key,
//! `S` reverses it for the session). New rows never move the selection:
//! follow pins the viewport to the newest row — the top one — and stops
//! before scrolling the selected row out of view. A
//! selected row the filter hides clears the message panes and is selected
//! again when it matches again.
//! Mouse: click a row to select it (double-click opens its request), click
//! a header to sort (again to reverse), click a filter chip to toggle it,
//! the wheel scrolls the hovered pane, click the "N new" badge to jump to
//! the newest row.

pub mod actions;
pub(crate) mod api;
pub(crate) mod columns;
pub(crate) mod filter;
pub(crate) mod filter_note;
mod held;
mod held_page;
pub mod intercept;
mod intercept_render;
#[cfg(test)]
pub(crate) mod intercept_tests;
pub(crate) mod lens_list;
pub(crate) mod page;
pub(crate) mod render;
pub(crate) mod table;
#[cfg(test)]
pub(crate) mod tests;
pub(crate) mod websockets;
#[cfg(test)]
pub(crate) mod websockets_tests;

use crate::tools::tab::TabId;
use std::collections::BTreeSet;
use std::time::Instant;

use hexe_core::history::{
    Highlight, HistoryBase, HistoryId, HistoryOutcome, HistoryQuery, HistoryRecord, HistorySummary,
    ToolSource,
};

/// A marked history row (Q1 Mark rows): its URL (for Copy as URLs once it
/// has scrolled out of the cached window) and the filter epoch it was
/// marked in.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Marked {
    url: String,
    epoch: u64,
}
use hexe_core::http::HttpMessage;
use hexe_core::net::Target;
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::Frame;

use self::actions::{FilterToggle, HistoryAction, HistoryColumn, InterceptCmd};
pub use self::api::HistoryApi;
use self::filter::LineInput;
use self::intercept::{InterceptApi, InterceptView};
use self::table::HistoryTable;
use self::websockets::{WsApi, WsView};
use super::{
    Hint, Orientation, PaneSet, PaneSpec, RenderCx, Split, SplitPct, ToolCx, ToolId, ToolView,
    HINT_FILTER, HINT_INTERCEPT, HINT_PIVOT, HINT_TO_RECAST, MIN_PANE_COLS, MIN_PANE_ROWS,
    STACK_BELOW,
};
use crate::action::{Action, MouseAt};
use crate::dialog::{Dialog, DialogId, Questions};
use crate::editor::{Editor, EditorOptions, EditorOutcome};
use crate::engine::tags::TagReply;
use crate::engine::{EngineNotice, ListenerState, RequestId};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::chord::Key;
use crate::keymap::{Context, KeyChord, Mods};
use crate::menu::{self, Entry, Item, Menu, MenuTarget, Submenu};
use crate::render_view::RenderPane;
use crate::shell::lens::LensView;
use crate::toast::ToastLevel;
use crate::tools::findings::source::{self, FindingSource};
use crate::tools::AppRequest;

/// Pane indices.
const HISTORY: usize = 0;
const REQUEST: usize = 1;
const RESPONSE: usize = 2;

/// The empty history's hints (U5, ST0): intercept, never `/ filter`.
const EMPTY_HINTS: &[Hint] = &[HINT_INTERCEPT];

/// The empty history's button line: opens HEXE's browser when pressed.
pub(crate) const START_BUTTON: &str = "[ Open HEXE's browser ]";

/// Layout-note slot of the table's row area.
const SLOT_ROWS: usize = 0;
/// Layout note: the lens history view's body (U4: the peek's room).
const SLOT_BODY: usize = 31;
/// Layout note: the exchange column beside the list (U5).
const SLOT_PREVIEW: usize = 32;

/// Messages larger than this are shown truncated (the editor would index
/// and highlight every byte on the UI thread).
pub const VIEW_LIMIT: usize = 256 * 1024;

/// Messages up to this size are shown whole in the pretty view: a cut
/// document has none, and the editor lays out and highlights what is over
/// 256 KiB on the blocking pool.
pub(crate) const PRETTY_LIMIT: usize = hexe_core::ops::MAX_PRETTY_BYTES;

/// How much of a message a history viewer is given: more of it while the
/// `pretty` view is on.
pub(crate) fn view_limit(pretty: bool) -> usize {
    if pretty {
        PRETTY_LIMIT
    } else {
        VIEW_LIMIT
    }
}

/// Gives the history viewer `ed` of `wire` as much of it as its view shows
/// ([`view_limit`]; a message over [`PRETTY_LIMIT`] is cut as in raw).
/// Nothing for a decoded view, which [`super::decoded::DecodedPane`]
/// fills. True when the viewer changed.
pub(crate) fn fit_view(ed: &mut Editor, wire: &HttpMessage) -> bool {
    let limit = view_limit(ed.options().pretty && wire.len() <= PRETTY_LIMIT);
    if ed.message().body_is_decoded() || ed.message().len() == wire.len().min(limit) {
        return false;
    }
    super::decoded::set_keeping_view(ed, wire.first_bytes(limit));
    true
}

/// When a history viewer in the pretty view wants its next tick (its lines
/// are worked out in the background).
pub(crate) fn pretty_deadline(ed: &Editor) -> Option<Instant> {
    ed.next_deadline().filter(|_| ed.options().pretty)
}

/// Takes what [`pretty_deadline`] waited for.
pub(crate) fn tick_pretty(ed: &mut Editor) {
    if ed.options().pretty {
        ed.tick();
    }
}

const PANES: &[PaneSpec] = &[
    PaneSpec {
        title: "HTTP history",
        context: Context::List,
        empty: &[
            "No traffic yet",
            // Drawn as a button (`START_BUTTON`).
            START_BUTTON,
            "or point your own at {proxy.listener}",
            "certificate: {proxy.cert_url}",
            "CA file: {ca.cert_path}",
        ],
        hints: &[
            HINT_FILTER,
            HINT_PIVOT,
            HINT_TO_RECAST,
            HINT_INTERCEPT,
            Hint::new(Action::History(HistoryAction::HighlightNext), "highlight"),
            Hint::new(Action::History(HistoryAction::Comment), "comment"),
        ],
    },
    PaneSpec {
        title: "Request",
        context: Context::Editor,
        empty: &[
            "No request selected",
            "Select one in Traffic",
            "{recast.send_to} Recast · {ritual.send_to} Ritual",
        ],
        hints: MESSAGE_HINTS,
    },
    PaneSpec {
        title: "Response",
        context: Context::Editor,
        empty: &["No response selected", "Select one in Traffic"],
        hints: RESPONSE_HINTS,
    },
];

/// The Traffic empty state while the proxy is stopped (`why`: `port in
/// use`), in both shells: what is wrong and the way out, and no address to
/// point a browser at (CQ-3; `tried` is named only as not listened on).
/// The certificate's URL needs the proxy, so its file `ca` is named.
pub(crate) fn stopped_lines(why: &str, tried: &str, ca: &str) -> Vec<crate::tools::Filled> {
    vec![
        format!("Proxy stopped · {}", columns::clean(why)).into(),
        format!("hexe is not listening on {}", columns::clean(tried)).into(),
        "Settings › Proxy › Listen address changes the port".into(),
        "Port 0 picks a free port".into(),
        "palette: Restart proxy retries".into(),
        format!("CA file: {}", columns::clean(ca)).into(),
    ]
}

/// Response pane hints: the message sends, then Raw | Render (R2).
const RESPONSE_HINTS: &[Hint] = &[
    HINT_TO_RECAST,
    Hint::new(Action::SendToRitual, "Ritual"),
    Hint::new(
        Action::Render(crate::render_view::RenderCmd::Toggle),
        "render",
    ),
    HINT_INTERCEPT,
];

/// Response pane hints while it shows a render (R4 UX review).
const RENDERING_HINTS: &[Hint] = &[
    HINT_TO_RECAST,
    crate::render_view::HINT_SHOW_RAW,
    crate::render_view::HINT_CYCLE,
    HINT_INTERCEPT,
];

const MESSAGE_HINTS: &[Hint] = &[
    HINT_TO_RECAST,
    Hint::new(Action::SendToRitual, "Ritual"),
    HINT_INTERCEPT,
];

/// Hints while the filter field has focus.
const FILTER_HINTS: &[Hint] = &[
    crate::tools::hint_field_enter("apply"),
    Hint::new(Action::Cancel, "cancel"),
];

/// The single-line field open in the history pane.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Input {
    /// The filter bar (`/`).
    Filter(LineInput),
}

/// How an open field closes (see `Proxy::close_input`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Close {
    /// Enter.
    Apply,
    /// Focus moved away.
    Keep,
    /// Esc.
    Cancel,
}

/// The loaded message pair and its viewers.
struct Loaded {
    record: Box<HistoryRecord>,
    request: Editor,
    response: Option<Editor>,
    /// MR: the request pane shows the request as the client sent it (the
    /// record's `request_original`), not as it was sent.
    original: bool,
}

impl std::fmt::Debug for Loaded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Loaded")
            .field("id", &self.record.summary.id)
            .finish_non_exhaustive()
    }
}

/// Which Proxy view the sub-tab strip shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// The intercept queue (B3).
    Intercept,
    /// The HTTP history table (B7).
    History,
    /// The WebSockets history (B5).
    WebSockets,
}

/// The Proxy tool.
#[derive(Debug)]
pub struct Proxy {
    /// The shown view.
    view: View,
    /// The proxy is stopped, or trying again after it was: the empty list
    /// says so and offers no browser.
    proxy_down: bool,
    /// The intercept view's state (kept while the history is shown).
    intercept: InterceptView,
    /// The WebSockets history view's state.
    ws: WsView,
    panes: PaneSet,
    /// Resizable split panes: the history-list height vs the request/response
    /// detail below it (boundary 0), and the request vs response share within
    /// that detail (boundary 1).
    detail_split: SplitPct,
    rr_split: SplitPct,
    /// `Some` forces the request/response detail side by side (`true`) or
    /// stacked (`false`) — the split-orientation toggle; `None` is the
    /// width-driven default.
    rr_cols: Option<bool>,
    /// UX-03-02: a second click on the selected row peeks once the
    /// double click it may begin has had its time (the row, when).
    pending_peek: Option<(u64, std::time::Instant)>,
    table: HistoryTable,
    input: Option<Input>,
    /// The filter text when the filter bar opened (Esc restores it).
    filter_before: String,
    /// Optional columns the user hid (session only).
    hidden: BTreeSet<HistoryColumn>,
    /// The lens list's extra and unfolded columns (U3; session only).
    lens: lens_list::LensColumns,
    loaded: Option<Loaded>,
    /// `go to id…` beyond the loaded window (U6).
    seek: table::SeekLoad,
    /// Record load in flight.
    load: Option<(RequestId, HistoryId)>,
    /// The row whose record failed to load, and why. It is not asked for
    /// again until the selection moves to it anew (a deleted row would
    /// otherwise be re-requested forever).
    load_error: Option<(HistoryId, String)>,
    /// E6: the response viewer's decoded view.
    decoded: super::decoded::DecodedPane,
    /// The request's and the response's bottom bars (the message role's
    /// find, F5): kept open from row to row.
    bars: crate::ui::roles::message::find::Bars,
    /// Reverse enrichment for the loaded request (QA-1246): the muted "derived"
    /// readout in the request-detail header. In-flight request + the result.
    enrich: Option<(RequestId, HistoryId)>,
    enrichment: Option<(HistoryId, hexe_core::graph::view::EntityEnrichment)>,
    /// EG5 (spec P6 `live`): the shown enrichment was read while the world
    /// was still building and the world has moved since; it is asked again
    /// (the old line stays on screen until the answer lands).
    enrich_stale: bool,
    /// Rows waiting for a delete confirmation, by dialog id.
    pending_delete: Questions<Vec<HistoryId>>,
    /// Q1 Mark rows: the marked history rows and their URLs (for Copy as
    /// URLs once they have scrolled out of the cached window).
    marks: std::collections::BTreeMap<HistoryId, Marked>,
    /// The filter epoch marks are made in: it moves on when the table's set
    /// (filter, node, base) changes, so a mark from an older epoch may be on
    /// a row the filter now hides (QA-1726).
    mark_epoch: (u64, Option<HistoryQuery>),
    /// The history table's row area in the last frame (keyboard menus open
    /// at the selected row).
    rows_area: Option<Rect>,
    /// The intercept queue's row area in the last frame.
    queue_area: Option<Rect>,
    /// The Response pane's Raw | Render view (R2), on the selected row's
    /// full response.
    pub(crate) render: RenderPane,
    /// Lens shell (U4): the peek, the opened exchange, the fold list.
    pub(crate) traffic: super::peek::TrafficLens,
}

impl Default for Proxy {
    fn default() -> Self {
        Self {
            view: View::History,
            proxy_down: false,
            intercept: InterceptView::default(),
            ws: WsView::default(),
            pending_peek: None,
            panes: PaneSet::new(PANES, Split::Rows(&[55, 45])),
            detail_split: SplitPct::new(55),
            rr_split: SplitPct::new(50),
            rr_cols: None,
            // Only the proxy's own rows; every tool's are the Logger's (G3).
            // Newest first (playtest B3): the newest row is the top row.
            table: HistoryTable::default()
                .newest_first()
                .with_base(HistoryBase {
                    sources: vec![ToolSource::Proxy],
                    ..HistoryBase::default()
                }),
            input: None,
            filter_before: String::new(),
            hidden: BTreeSet::new(),
            lens: lens_list::LensColumns::default(),
            loaded: None,
            seek: Default::default(),
            load: None,
            load_error: None,
            decoded: super::decoded::DecodedPane::default(),
            bars: Default::default(),
            enrich: None,
            enrichment: None,
            enrich_stale: false,
            pending_delete: Questions::default(),
            marks: std::collections::BTreeMap::new(),
            mark_epoch: (0, None),
            rows_area: None,
            queue_area: None,
            render: RenderPane::default(),
            traffic: super::peek::TrafficLens::default(),
        }
    }
}

/// Reason on row items with no history item selected.
const NO_ROW: &str = "no item selected";
/// Reason on intercept items with nothing intercepted.
const NO_ITEM: &str = "nothing intercepted";
/// Reason on request-only items for an intercepted response.
const A_RESPONSE: &str = "a response";

/// A menu row for a highlight colour (`None`: no highlight), checked when
/// it is the row's.
fn highlight_item(h: Option<Highlight>, current: Option<Highlight>) -> Entry {
    let label = match h {
        Some(c) => {
            let name = c.as_str();
            let mut chars = name.chars();
            chars
                .next()
                .map(|f| f.to_uppercase().chain(chars).collect::<String>())
                .unwrap_or_default()
        }
        None => "None".to_owned(),
    };
    Item::new(Action::History(HistoryAction::SetHighlight(h)))
        .label(label)
        .checked(h == current)
        .into()
}

/// The cell a keyboard-opened menu appears below: row `i` of a list whose
/// first shown row is `top`, drawn in `area`.
fn row_cell(area: Option<Rect>, i: Option<u64>, top: u64) -> Option<Position> {
    let area = area?;
    let shown = u16::try_from(i?.checked_sub(top)?).ok()?;
    (shown < area.height).then(|| Position::new(area.x.saturating_add(2), area.y + shown))
}

/// The engine as the history API, if attached.
fn api_of(cx: &ToolCx) -> Option<crate::engine::EngineHandle> {
    cx.engine().cloned()
}

/// The engine as the WebSockets history API, if attached.
fn ws_of(cx: &ToolCx) -> Option<crate::engine::EngineHandle> {
    cx.engine().cloned()
}

/// The engine's intercept queue, if attached.
fn intercept_of(cx: &ToolCx) -> Option<hexe_core::intercept::InterceptHandle> {
    cx.engine().map(|e| e.intercept().clone())
}

/// The message a viewer stands for: its own, or, while it shows a decoded
/// view (E6), the bytes as received (cut as a viewer's are). What leaves
/// the pane as "the response" is never the view.
pub(crate) fn wire_shown(ed: &Editor, wire: Option<&HttpMessage>) -> HttpMessage {
    match wire.filter(|_| ed.message().body_is_decoded()) {
        Some(wire) => wire.first_bytes(VIEW_LIMIT),
        None => ed.message().clone(),
    }
}

pub(crate) fn viewer(msg: &HttpMessage) -> Editor {
    Editor::new(msg.first_bytes(VIEW_LIMIT)).with_options(EditorOptions {
        read_only: true,
        wrap: true,
        line_numbers: false,
        // The status goes into the pane border (`tools::border`).
        show_status: false,
        ..EditorOptions::default()
    })
}

/// The highlight after `h`: the colours in order, then none, then the
/// first again (`forward`), or the same cycle backwards.
fn cycle_highlight(h: Option<Highlight>, forward: bool) -> Option<Highlight> {
    let all = Highlight::ALL;
    let i = h.and_then(|h| all.iter().position(|x| *x == h));
    match (i, forward) {
        (None, true) => all.first().copied(),
        (None, false) => all.last().copied(),
        (Some(i), true) => all.get(i + 1).copied(),
        (Some(i), false) => i.checked_sub(1).and_then(|j| all.get(j)).copied(),
    }
}

/// Where a row's request went.
pub(crate) fn target_of(s: &HistorySummary) -> Target {
    Target::new(s.scheme, s.host.clone(), s.port)
}

impl Proxy {
    /// MR (`traffic.show_original`): the request pane flips between the
    /// request as sent (after the rules) and as the client sent it.
    fn toggle_original(&mut self, cx: &mut ToolCx) {
        if self.view != View::History {
            self.view = View::History;
        }
        let Some(l) = self.loaded.as_mut() else {
            cx.toast("Select a request first", ToastLevel::Info);
            return;
        };
        let Some(original) = l.record.request_original.as_ref() else {
            cx.toast(
                "No rule changed this request · it was sent as the client sent it",
                ToastLevel::Info,
            );
            return;
        };
        l.original = !l.original;
        let mut request = viewer(if l.original {
            original
        } else {
            &l.record.request
        });
        if self.traffic.exchange || self.traffic.previewing() {
            super::peek::apply_view(&mut request, self.traffic.req_view);
        }
        l.request = request;
    }

    /// MR: the loaded request's rewrite, for the line above the request
    /// (`(rule ids, original shown)`); `None` when no rule changed it.
    pub(crate) fn rewrite_shown(&self) -> Option<(&str, bool)> {
        let l = self.loaded.as_ref()?;
        l.record.request_original.as_ref()?;
        let rules = l.record.summary.rewritten_by.as_deref().unwrap_or("a rule");
        Some((rules, l.original))
    }

    /// Send to Scry from a focused message pane (UA2, SCRY-02): its
    /// selection, else the whole message from the record (never the
    /// editor's view cut), with the row it belongs to, so the Scry item
    /// leads back to it. `None` for a rendered response (the app takes the
    /// Render view's text) and for Send response from a pane.
    fn message_compare_source(&self, part: super::ComparePart) -> Option<super::CompareSource> {
        use super::Sources as _;
        if part == super::ComparePart::Response || self.render_source().is_some() {
            return None;
        }
        let loaded = self.loaded.as_ref()?;
        let record = &loaded.record;
        let (ed, full, name) = match self.panes.focus() {
            REQUEST => (&loaded.request, Some(&record.request), "Request"),
            RESPONSE => (
                loaded.response.as_ref()?,
                record.response.as_ref(),
                "Response",
            ),
            _ => return None,
        };
        let id = record.summary.id;
        let (bytes, label) = match ed.selection() {
            Some(_) => (
                HttpMessage::request(ed.selected_bytes().to_vec()),
                format!("Proxy {id} › {name} · selection"),
            ),
            None => (full?.clone(), format!("Proxy {id} › {name}")),
        };
        Some(super::CompareSource {
            bytes,
            label,
            origin: Some(super::CompareOrigin {
                id,
                source: Some(record.summary.source.clone()),
            }),
            pasted: false,
        })
    }

    /// Shows the selected row's full response in the Render view (the
    /// loaded record, never the editor's [`VIEW_LIMIT`] cut).
    fn sync_render(&mut self, cx: &mut ToolCx) {
        self.sync_decoded(cx);
        let record = self.selected_record().map(|l| &l.record);
        let msg = record.and_then(|r| r.response.clone());
        // The row's URL: the page's relative image URLs resolve against it.
        let url = record.and_then(|r| {
            let s = &r.summary;
            let target = hexe_core::net::Target::new(s.scheme, s.host.clone(), s.port);
            hexe_core::render::document_url(&target, &s.url)
        });
        self.render.set_subject_at(msg.as_ref(), url, cx);
    }

    /// E6: brings the response viewer in line with the decoded-view
    /// switch. Only the opened exchange and the exchange column have the
    /// view; the peek shows the bytes as received, and so does hex.
    fn sync_decoded(&mut self, cx: &mut ToolCx) {
        // The pretty view reads the document, so its codings are undone too.
        let view = self.traffic.resp_view;
        let on = (self.traffic.resp_decoded || view == super::peek::MsgView::Pretty)
            && (self.traffic.exchange || self.traffic.previewing())
            && view != super::peek::MsgView::Hex;
        self.decoded.set(on);
        let limit = view_limit(view == super::peek::MsgView::Pretty);
        let engine = cx.engine().cloned();
        match self.loaded.as_mut() {
            Some(l) => self.decoded.sync(
                l.record.response.as_ref(),
                l.response.as_mut(),
                engine.as_ref(),
                limit,
            ),
            None => self.decoded.sync(None, None, None, limit),
        }
        let _ = self.fit_views();
    }

    /// Both viewers hold as much of their messages as their views show;
    /// true when one changed.
    fn fit_views(&mut self) -> bool {
        let Some(l) = self.loaded.as_mut() else {
            return false;
        };
        let request = match l.record.request_original.as_ref() {
            Some(original) if l.original => original,
            _ => &l.record.request,
        };
        let mut changed = fit_view(&mut l.request, request);
        if let (Some(ed), Some(wire)) = (l.response.as_mut(), l.record.response.as_ref()) {
            changed |= fit_view(ed, wire);
        }
        changed
    }

    /// E6: the response's decoded view on or off (`view.decoded` toggles
    /// it, the rule's switch sets it), with a word on what happened.
    fn set_decoded(&mut self, on: bool, cx: &mut ToolCx) {
        use super::decoded as dv;
        if !(self.traffic.exchange || self.traffic.previewing()) {
            let why = if self.traffic.peek.open {
                dv::PEEK_TOAST
            } else {
                dv::NO_VIEW_TOAST
            };
            cx.toast(why, ToastLevel::Info);
            return;
        }
        if on {
            // A view of the raw text: leave the others first.
            if self.render.rendering() || self.traffic.resp_view != super::peek::MsgView::Raw {
                self.set_resp_view(super::peek::MsgView::Raw, cx);
            }
        }
        self.traffic.resp_decoded = on;
        self.sync_decoded(cx);
        let nothing = self
            .loaded
            .as_ref()
            .and_then(|l| l.record.response.as_ref())
            .is_some_and(|m| self.decoded.nothing_to_decode(m));
        let text = match (on, nothing) {
            (false, _) => dv::OFF_TOAST,
            (true, true) => dv::NOTHING_TOAST,
            (true, false) => dv::ON_TOAST,
        };
        cx.toast(text, ToastLevel::Info);
    }

    /// Render view actions, and scrolling while the Response pane shows a
    /// render; `None` for everything else.
    fn render_action(&mut self, action: &Action, cx: &mut ToolCx) -> Option<super::Handled> {
        if self.view != View::History {
            return None;
        }
        self.sync_render(cx);
        if let Action::Render(cmd) = action {
            if !self.render.has_subject() {
                return Some(crate::render_view::no_response(cx, false));
            }
            return self.render.run(*cmd, cx).then_some(super::Handled::Yes);
        }
        if self.render.rendering()
            && crate::render_view::pointer_pane(action) == Some(RESPONSE)
            && matches!(
                action,
                Action::Click(_) | Action::DoubleClick(_) | Action::TripleClick(_)
            )
        {
            // As a press on any other pane: an open field closes first.
            let api = api_of(cx);
            let api = api.as_ref().map(|a| a as &dyn HistoryApi);
            self.close_input(Close::Keep, api, cx.now());
        }
        let focused = self.panes.focus() == RESPONSE;
        if let Some(h) =
            crate::render_view::selection_action(&mut self.render, RESPONSE, focused, action, cx)
        {
            return Some(h);
        }
        if self.panes.focus() != RESPONSE || !self.render.rendering() {
            return None;
        }
        crate::render_view::scroll_action(&mut self.render, action).then_some(super::Handled::Yes)
    }

    /// The sub-tab strip (one row) and the view's area below it.
    pub fn split(area: Rect) -> (Rect, Rect) {
        let [strip, body] =
            Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(area);
        (strip, body)
    }

    /// The history view's pane rectangles inside the tool's `area`: history
    /// on top, request and response side by side below (stacked under
    /// [`STACK_BELOW`]). The two dividers are resizable split panes
    /// ([`Proxy::detail_split`] / [`Proxy::rr_split`]).
    pub fn rects(&self, area: Rect) -> [Rect; 3] {
        self.rects_in(area, crate::shell::Geometry::Flush)
    }

    /// [`Self::rects`] for `shell`'s chrome: under the lens shell a
    /// side-by-side response gives its first cell to the `│` separator.
    pub fn rects_in(&self, area: Rect, geo: crate::shell::Geometry) -> [Rect; 3] {
        if geo.is_drawn() {
            let r = self.lens_rects(area);
            return [r.list, r.request, r.response];
        }
        let (_, area) = Self::split(area);
        let top_pct = self.detail_split.pct();
        let [top, bottom] = Layout::vertical([
            Constraint::Percentage(top_pct),
            Constraint::Percentage(100 - top_pct),
        ])
        .areas(area);
        let req_pct = self.rr_split.pct();
        let constraints = [
            Constraint::Percentage(req_pct),
            Constraint::Percentage(100 - req_pct),
        ];
        let [req, resp] = if self.rr_side_by_side(bottom) {
            let mut cols: [Rect; 2] = Layout::horizontal(constraints).areas(bottom);
            geo.carve_cols(&mut cols);
            cols
        } else {
            Layout::vertical(constraints).areas(bottom)
        };
        [top, req, resp]
    }

    /// The message shown where only one fits (P14): the one focused last.
    fn message_shown(&self) -> usize {
        self.panes.shown_in(&[REQUEST, RESPONSE])
    }

    /// `message.*`: shows the other message (or the one named). A switch
    /// from the list changes it beside the list, which keeps the keys.
    fn show_message(&mut self, cmd: crate::action::MessageCmd) {
        let to = if cmd.response(self.message_shown() == RESPONSE) {
            RESPONSE
        } else {
            REQUEST
        };
        let from_list = self.panes.focus() == HISTORY;
        if self.traffic.one && from_list && cmd == crate::action::MessageCmd::Switch {
            self.panes.show(to);
        } else {
            self.panes.set_focus(to);
        }
    }

    /// Lens shell (U4): the list (with the peek under it when open), or an
    /// opened exchange's request │ response over the whole body.
    pub fn lens_rects(&self, area: Rect) -> super::peek::LensRects {
        self.lens_rects_at(area, self.traffic.level, self.traffic.page.on_rail)
    }

    /// [`Self::lens_rects`] at width `level` (U5: the exchange column
    /// beside the list from 100 cells).
    pub fn lens_rects_at(
        &self,
        area: Rect,
        level: crate::shell::levels::Level,
        page: bool,
    ) -> super::peek::LensRects {
        let (_, body) = Self::split(area);
        self.traffic
            .rects(
                body,
                self.rr_split.pct(),
                self.rr_side_by_side(body),
                level,
                page,
            )
            .one_at_a_time(self.message_shown() == RESPONSE)
    }

    /// True when the request/response detail is drawn side by side: the toggle
    /// override ([`Proxy::rr_cols`]) if set, else wide enough for columns.
    fn rr_side_by_side(&self, bottom: Rect) -> bool {
        // Beside the page (§19) a terminal of 100 cells still has the pair
        // side by side.
        let need = if self.traffic.page.on_rail {
            page::PAIR_FROM
        } else {
            STACK_BELOW
        };
        self.rr_cols.unwrap_or(bottom.width >= need)
    }

    /// The selected row, if loaded.
    fn selected(&self) -> Option<&HistorySummary> {
        self.table.selected_row()
    }

    /// The loaded record for the selected row, if it is loaded.
    fn selected_record(&self) -> Option<&Loaded> {
        let id = self.table.selected_id()?;
        self.loaded.as_ref().filter(|l| l.record.summary.id == id)
    }

    /// Loads the selected row's record when it is not the one shown.
    fn sync_record(&mut self, api: Option<&dyn HistoryApi>) {
        let Some(api) = api else { return };
        let Some(want) = self.table.selected_id() else {
            return;
        };
        let shown = self.loaded.as_ref().map(|l| &l.record.summary);
        if self.load.is_some()
            || shown.is_some_and(|s| s.id == want && !self.table.ended_since(s))
            || self.load_error.as_ref().is_some_and(|(id, _)| *id == want)
        {
            return;
        }
        self.load_error = None;
        self.load = Some((api.load(want), want));
    }

    fn on_record(
        &mut self,
        request: RequestId,
        result: &Result<Option<Box<HistoryRecord>>, String>,
        api: Option<&dyn HistoryApi>,
    ) {
        let Some((id, hid)) = self.load else { return };
        if id != request {
            return;
        }
        self.load = None;
        match result {
            Ok(Some(rec)) => {
                let views = self.traffic.exchange || self.traffic.previewing();
                // The same request read again, because its answer came: its
                // pane stays as it is, with its place, its selection and the
                // insertion points on it.
                let same = self.loaded.take().filter(|l| {
                    l.record.summary.id == rec.summary.id
                        && l.record.request == rec.request
                        && l.record.request_original == rec.request_original
                });
                let (request, original) = match same {
                    Some(l) => (l.request, l.original),
                    None => {
                        let mut request = viewer(&rec.request);
                        if views {
                            super::peek::apply_view(&mut request, self.traffic.req_view);
                        }
                        (request, false)
                    }
                };
                let mut response = rec.response.as_ref().map(viewer);
                if let Some(r) = response.as_mut().filter(|_| views) {
                    super::peek::apply_view(r, self.traffic.resp_view);
                }
                // The bars stay open and search the new exchange.
                self.bars.reset();
                self.loaded = Some(Loaded {
                    record: rec.clone(),
                    request,
                    response,
                    original,
                });
                let _ = self.sync_numbers();
            }
            Ok(None) => self.load_error = Some((hid, "This item was deleted".into())),
            Err(e) => self.load_error = Some((hid, e.clone())),
        }
        self.sync_record(api);
    }

    /// Shows `rec` as the loaded record, as a load reply would (tests).
    #[cfg(test)]
    pub(crate) fn show_record_for_test(&mut self, rec: HistoryRecord) {
        let id = rec.summary.id;
        self.load = Some((u64::MAX, id));
        self.on_record(u64::MAX, &Ok(Some(Box::new(rec))), None);
    }

    /// Every exchange in the list, and the loaded one, took `0 ms` (tests
    /// over a real server, which answers as fast as the machine lets it).
    #[cfg(test)]
    pub(crate) fn still_times_for_test(&mut self) {
        let loaded = self.loaded.as_mut().map(|l| &mut l.record.summary);
        for r in self.table.rows_for_test().chain(loaded) {
            r.timings.total = r.timings.total.map(|_| std::time::Duration::ZERO);
        }
    }

    /// Requests reverse enrichment for the loaded request when the selection
    /// settled on a new row (QA-1246). Off the UI thread; cached per id.
    fn sync_enrich(&mut self, cx: &mut ToolCx) {
        let Some(loaded) = &self.loaded else {
            self.enrich = None;
            self.enrichment = None;
            return;
        };
        let id = loaded.record.summary.id;
        let shown = self.enrichment.as_ref().map(|(i, _)| *i) == Some(id);
        if (shown && !self.enrich_stale) || self.enrich.as_ref().map(|(_, i)| *i) == Some(id) {
            return;
        }
        self.enrich_stale = false;
        let Some(engine) = cx.engine() else { return };
        if !engine.graph().available() {
            return;
        }
        self.enrich = Some((engine.graph().entity_enrich(id), id));
    }

    /// Folds an enrichment reply into the request detail (QA-1246; EG5:
    /// from the world).
    fn on_graph(&mut self, notice: &EngineNotice) {
        if let EngineNotice::GraphChanged { .. } = notice {
            // Counts read while the world was building are lower bounds:
            // ask again once it moves (bounded by the notice's own rate).
            if self.enrichment.as_ref().is_some_and(|(_, e)| e.building) {
                self.enrich_stale = true;
            }
            return;
        }
        let EngineNotice::Entity { request, result } = notice else {
            return;
        };
        let Some((req, id)) = self.enrich else { return };
        if req != *request {
            return;
        }
        self.enrich = None;
        if let Ok(crate::engine::graph::EntityReply::Enrich {
            id: rid,
            enrichment,
        }) = result
        {
            if *rid == id {
                self.enrichment = enrichment.clone().map(|e| (id, e));
            }
        }
    }

    /// The loaded request's reverse-enrichment lines, if any (QA-1246).
    pub(crate) fn enrichment(&self) -> Option<&hexe_core::graph::view::EntityEnrichment> {
        let loaded = self.loaded.as_ref()?;
        let (id, e) = self.enrichment.as_ref()?;
        (*id == loaded.record.summary.id && !e.lines.is_empty()).then_some(e)
    }

    /// Completes the open filter field's half-typed field name; false if
    /// no field is open or there is nothing to complete.
    fn complete_open_filter(&mut self, now: Instant) -> bool {
        let Some(Input::Filter(f)) = &mut self.input else {
            return false;
        };
        if !filter_note::complete(f, None) {
            return false;
        }
        let text = f.text().to_owned();
        self.table.set_text(&text, now);
        true
    }

    /// `history.filter.complete` (a key, the palette, or a click on a
    /// suggestion): opens the filter field if needed, then completes the
    /// field name at its caret with `field` (the first that fits).
    fn complete_filter(
        &mut self,
        field: Option<hexe_core::history::filter_lang::Field>,
        cx: &mut ToolCx,
    ) {
        if !matches!(self.input, Some(Input::Filter(_))) {
            self.open_filter();
        }
        let done = match &mut self.input {
            Some(Input::Filter(f)) => filter_note::complete(f, field).then(|| f.text().to_owned()),
            _ => None,
        };
        match done {
            Some(text) => self.table.set_text(&text, cx.now()),
            None => cx.toast("Type the start of a field name first", ToastLevel::Info),
        }
    }

    /// Opens the filter bar with the current filter text.
    fn open_filter(&mut self) {
        self.traffic.page.keys = false;
        self.panes.set_focus(HISTORY);
        self.filter_before = self.table.filter.text.clone();
        self.input = Some(Input::Filter(LineInput::with_text(
            &self.table.filter.field_text(),
        )));
    }

    /// Closes the open field (UX B7 §4): `Apply` (Enter) and `Keep` (blur:
    /// Tab, a click elsewhere) keep the filter text; Enter also runs a
    /// pending query now. `Cancel` (Esc) restores the filter the field
    /// opened with.
    fn close_input(&mut self, how: Close, api: Option<&dyn HistoryApi>, now: Instant) {
        match (self.input.take(), how) {
            (Some(Input::Filter(_)), Close::Apply) => self.table.flush_text(api),
            (Some(Input::Filter(_)), Close::Keep) => {}
            (Some(Input::Filter(_)), Close::Cancel) => {
                let before = std::mem::take(&mut self.filter_before);
                self.table.set_text(&before, now);
                self.table.flush_text(api);
            }
            (None, _) => {}
        }
    }

    /// Handles a key while a field is open; false if the field does not
    /// take it.
    fn input_key(
        &mut self,
        chord: &KeyChord,
        api: Option<&dyn HistoryApi>,
        cx: &mut ToolCx,
    ) -> bool {
        if chord.mods == Mods::NONE {
            match chord.key {
                Key::Enter => {
                    self.close_input(Close::Apply, api, cx.now());
                    return true;
                }
                // Arrows still move the table under the filter bar.
                Key::Up | Key::Down if matches!(self.input, Some(Input::Filter(_))) => {
                    let d = if chord.key == Key::Up { -1 } else { 1 };
                    self.table.move_by(d, api);
                    return true;
                }
                _ => {}
            }
        }
        let now = cx.now();
        match &mut self.input {
            Some(Input::Filter(field)) => match field.key(chord) {
                Some(changed) => {
                    if changed {
                        let text = field.text().to_owned();
                        self.table.set_text(&text, now);
                    }
                    true
                }
                None => false,
            },
            None => false,
        }
    }

    /// Row actions that need the selected row.
    fn row_action(
        &mut self,
        action: &Action,
        api: Option<&dyn HistoryApi>,
        cx: &mut ToolCx,
    ) -> bool {
        if !self.marks.is_empty() {
            return self.marked_action(action, api, cx);
        }
        let Some(row) = self.selected().cloned() else {
            let what = match action {
                Action::SendToRecast => return false,
                _ => "Select a history item first",
            };
            cx.toast(what, ToastLevel::Info);
            return true;
        };
        let loaded = self.selected_record().map(|l| l.record.request.clone());
        match action {
            Action::SendToRecast
            | Action::SendToRitual
            | Action::CopyAsCurl
            | Action::CopyAsHttp => {
                let Some(request) = loaded else {
                    cx.toast("Request still loading · try again", ToastLevel::Info);
                    return true;
                };
                let target = target_of(&row);
                match action {
                    Action::SendToRecast => {
                        cx.request(AppRequest::SendToRecast { request, target })
                    }
                    Action::SendToRitual => {
                        let positions = if self.panes.focus() == REQUEST {
                            self.selected_record()
                                .and_then(|l| l.request.selection())
                                .map(|s| std::iter::once(s.start..s.end).collect())
                                .unwrap_or_default()
                        } else {
                            Vec::new()
                        };
                        cx.request(AppRequest::SendToRitual {
                            request,
                            target,
                            positions,
                        });
                    }
                    Action::CopyAsHttp => cx.request(AppRequest::Copy {
                        text: String::from_utf8_lossy(request.as_bytes()).into_owned(),
                        what: "HTTP request",
                    }),
                    _ => cx.request(AppRequest::Copy {
                        text: hexe_core::recast::to_curl(&request, &target),
                        what: "curl command",
                    }),
                }
            }
            Action::SendToTransmuter => {
                let Some(request) = loaded else {
                    cx.toast("Request still loading · try again", ToastLevel::Info);
                    return true;
                };
                cx.request(AppRequest::SendToTransmuter {
                    bytes: request.as_bytes().to_vec(),
                    from_transmuter: false,
                });
            }
            Action::CopyUrl => cx.request(AppRequest::Copy {
                text: format!("{}{}", row.origin(), row.url),
                what: "URL",
            }),
            Action::History(HistoryAction::SetHighlight(h)) => {
                if let Some(api) = api {
                    api.set_highlight(row.id, *h);
                }
                self.table.update_row(row.id, |r| r.highlight = *h);
            }
            Action::History(h @ (HistoryAction::HighlightNext | HistoryAction::HighlightPrev)) => {
                let next = cycle_highlight(row.highlight, *h == HistoryAction::HighlightNext);
                if let Some(api) = api {
                    api.set_highlight(row.id, next);
                }
                self.table.update_row(row.id, |r| r.highlight = next);
            }
            Action::History(HistoryAction::Comment) => {
                cx.request(AppRequest::NoteRow {
                    target: crate::tags::TagTarget::row(&row),
                    note: row.comment.clone().unwrap_or_default(),
                });
            }
            Action::History(HistoryAction::Delete) => {
                let what = format!("{} {} {}", row.id, row.method, columns::fit(&row.url, 40));
                let dialog = Dialog::destructive(
                    ToolId::Proxy,
                    "Delete history item?",
                    vec![
                        columns::clean(&what),
                        "It is removed from the project for good".into(),
                    ]
                    .into_iter()
                    .chain(page::tags_lost(&row.tags))
                    .collect(),
                    ("deletes", "keeps it"),
                    "Delete",
                    Action::History(HistoryAction::Delete),
                );
                self.pending_delete.ask(&dialog, vec![row.id]);
                cx.request(AppRequest::Confirm(Box::new(dialog)));
            }
            _ => return false,
        }
        true
    }

    /// A row action while rows are marked (Q1 Mark rows, shell.md L22):
    /// highlight, Copy as URLs and Delete act on every marked row and the
    /// marks go; an action that takes one row says so and keeps them.
    fn marked_action(
        &mut self,
        action: &Action,
        api: Option<&dyn HistoryApi>,
        cx: &mut ToolCx,
    ) -> bool {
        let ids: Vec<HistoryId> = self.marks.keys().copied().collect();
        let n = ids.len();
        let s = if n == 1 { "" } else { "s" };
        match action {
            Action::History(
                h @ (HistoryAction::SetHighlight(_)
                | HistoryAction::HighlightNext
                | HistoryAction::HighlightPrev),
            ) => {
                let to = match h {
                    HistoryAction::SetHighlight(c) => *c,
                    other => cycle_highlight(
                        self.selected().and_then(|r| r.highlight),
                        *other == HistoryAction::HighlightNext,
                    ),
                };
                for id in &ids {
                    if let Some(api) = api {
                        api.set_highlight(*id, to);
                    }
                    self.table.update_row(*id, |r| r.highlight = to);
                }
                let what = if to.is_some() {
                    "Highlighted"
                } else {
                    "Cleared the highlight of"
                };
                cx.toast(format!("{what} {n} request{s}"), ToastLevel::Success);
            }
            Action::CopyUrl => {
                let text = self
                    .marks
                    .values()
                    .map(|m| m.url.clone())
                    .collect::<Vec<_>>()
                    .join("\n");
                cx.request(AppRequest::Copy { text, what: "URLs" });
            }
            Action::History(HistoryAction::Delete) => {
                // QA-1726: marks made under another filter may sit on rows
                // this one hides; the dialog says how many, and the delete
                // takes every marked row (what the title counts).
                let hidden = match self.hidden_marks() {
                    (0, _) => String::new(),
                    (h, true) => {
                        let verb = if h == 1 { "is" } else { "are" };
                        format!(" · {h} {verb} hidden by the filter")
                    }
                    (h, false) => format!(" · {h} may be hidden by the filter"),
                };
                let dialog = Dialog::destructive(
                    ToolId::Proxy,
                    format!("Delete {n} request{s}?{hidden}"),
                    vec![
                        format!("{n} marked history item{s}"),
                        "They are removed from the project for good, their tags too".into(),
                    ],
                    ("deletes", "keeps them"),
                    "Delete",
                    Action::History(HistoryAction::Delete),
                );
                self.pending_delete.ask(&dialog, ids);
                cx.request(AppRequest::Confirm(Box::new(dialog)));
                // QA-1721: the marks stay until the answer; a confirm uses
                // them ([`Self::on_dialog`]), Cancel leaves the mode as it
                // was.
                return true;
            }
            other => {
                cx.toast(
                    format!("{} acts on one row · Esc leaves Mark rows", other.title()),
                    ToastLevel::Info,
                );
                return true;
            }
        }
        self.marks.clear();
        true
    }

    /// The current filter epoch for a new mark: it moves on when the
    /// table's set changed since the last mark.
    fn mark_epoch_now(&mut self) -> u64 {
        let key = self.table.set_key();
        if self.mark_epoch.1.as_ref() != Some(&key) {
            if self.mark_epoch.1.is_some() {
                self.mark_epoch.0 += 1;
            }
            self.mark_epoch.1 = Some(key);
        }
        self.mark_epoch.0
    }

    /// Marked rows the current filter may hide (QA-1726): marks made under
    /// another filter that are not among the rows held now; `true` when that
    /// is exact (the whole matched set is held).
    fn hidden_marks(&mut self) -> (usize, bool) {
        let epoch = self.mark_epoch_now();
        let n = self
            .marks
            .iter()
            .filter(|(id, m)| m.epoch != epoch && !self.table.holds(**id))
            .count();
        (n, self.table.holds_whole_set())
    }

    /// Everything the history table does; `api` is a fake (B7 tests).
    #[cfg(test)]
    pub fn handle_with(
        &mut self,
        action: &Action,
        api: Option<&dyn HistoryApi>,
        cx: &mut ToolCx,
    ) -> super::Handled {
        self.handle_apis(action, api, None, cx)
    }

    /// Everything the tool does, with the history and intercept APIs (the
    /// engine, or fakes in tests).
    pub fn handle_apis(
        &mut self,
        action: &Action,
        api: Option<&dyn HistoryApi>,
        icpt: Option<&dyn InterceptApi>,
        cx: &mut ToolCx,
    ) -> super::Handled {
        use super::Handled;
        let handled = match action {
            // MR: the request as the client sent it, or as it was sent.
            Action::Rules(crate::action::RulesCmd::ShowOriginal) => {
                self.toggle_original(cx);
                true
            }
            // These act on the message the intercept view shows. In the
            // history view it is not visible, so the app says where to go
            // instead (intercept spec section 7).
            Action::Forward if self.view == View::Intercept => {
                self.intercept.forward_current(icpt, cx);
                true
            }
            Action::Drop if self.view == View::Intercept => {
                self.intercept.drop_current(icpt, cx);
                true
            }
            Action::Forward | Action::Drop => false,
            // Without an engine the app remembers the wish.
            Action::ToggleIntercept => self.intercept.toggle(icpt, cx),
            // Same, from the toolbar button: the app toggles its wish.
            Action::Intercept(InterceptCmd::SetEnabled(on)) => {
                if !self.intercept.set_enabled(*on, icpt, cx) {
                    self.sync_record(api);
                    return Handled::Instead(Action::ToggleIntercept);
                }
                true
            }
            // The app's: it flips the engine's switch and saves it, then
            // hands the view `SetAutoLength`.
            Action::Intercept(InterceptCmd::ToggleAutoLength) => false,
            Action::Intercept(cmd) => {
                self.intercept_cmd(*cmd, api, icpt, cx);
                true
            }
            // §19: the page stands beside the sockets too.
            Action::History(HistoryAction::Places) if self.view != View::Intercept => {
                self.traffic.page.places = true;
                self.traffic.page.keys = false;
                true
            }
            Action::History(HistoryAction::Page)
                if self.view == View::WebSockets && self.traffic.page.places =>
            {
                self.traffic.page.places = false;
                true
            }
            Action::History(HistoryAction::Page) if self.view != View::History => {
                self.view = View::History;
                self.dispatch(action, api, cx)
            }
            // HTTP history actions (palette) show the HTTP history.
            Action::History(_) if self.view == View::WebSockets => {
                self.view = View::History;
                self.dispatch(action, api, cx)
            }
            _ => match self.view {
                View::Intercept => self.intercept.handle(action, icpt, cx),
                View::History => self.dispatch(action, api, cx),
                View::WebSockets => {
                    let ws = ws_of(cx);
                    let ws = ws.as_ref().map(|e| e as &dyn WsApi);
                    self.ws.handle(action, ws, cx)
                }
            },
        };
        self.sync_record(api);
        if handled {
            Handled::Yes
        } else {
            Handled::No
        }
    }

    /// Runs an intercept queue command.
    fn intercept_cmd(
        &mut self,
        cmd: InterceptCmd,
        api: Option<&dyn HistoryApi>,
        icpt: Option<&dyn InterceptApi>,
        cx: &mut ToolCx,
    ) {
        match cmd {
            InterceptCmd::ForwardAll => self.intercept.forward_all(icpt, cx),
            InterceptCmd::ToggleResponses => self.intercept.toggle_responses(icpt, cx),
            // The app flipped the engine's switch (and saves it).
            InterceptCmd::SetAutoLength(on) => self.intercept.set_auto_length(on),
            InterceptCmd::ShowIntercept => {
                self.close_input(Close::Keep, api, cx.now());
                self.view = View::Intercept;
                self.intercept.sync(icpt);
            }
            InterceptCmd::DiscardEdit => self.intercept.discard_edit(None, icpt, cx),
            InterceptCmd::DiscardItem(id) => self.intercept.discard_edit(Some(id), icpt, cx),
            InterceptCmd::ForwardKind | InterceptCmd::DropKind => {
                let forward = cmd == InterceptCmd::ForwardKind;
                self.intercept.kind_key(forward, icpt, cx);
            }
            InterceptCmd::ForwardKindUpto { group, upto } => {
                self.intercept.click_kind(true, (group, upto), icpt, cx);
            }
            InterceptCmd::DropKindUpto { group, upto } => {
                self.intercept.click_kind(false, (group, upto), icpt, cx);
            }
            InterceptCmd::SelectKind(id) => {
                self.intercept.panes_mut().set_focus(intercept::QUEUE);
                self.intercept.show_kind(id, icpt);
            }
            InterceptCmd::SelectItem(id) => self.intercept.show(id, icpt),
            InterceptCmd::KindsScroll(down) => {
                let by = if down { 1 } else { -1 };
                self.intercept.scroll_list(intercept::QUEUE, by);
            }
            InterceptCmd::SeenScroll(down) => {
                self.intercept.scroll_seen(if down { 1 } else { -1 });
            }
            InterceptCmd::LetPass => self.intercept.let_pass(icpt, cx),
            InterceptCmd::LetPassOf { kind, pass } => {
                self.intercept.click_let_pass(kind, pass, icpt, cx);
            }
            InterceptCmd::LetPassWider => self.wider_menu(cx),
            InterceptCmd::LetPassWidth { kind, width } => {
                self.intercept.let_pass_width(kind, width, icpt, cx);
            }
            InterceptCmd::Passes => self.passes_menu(cx),
            InterceptCmd::TakeBack(id) => self.intercept.take_back(id, icpt, cx),
            InterceptCmd::ToggleSeen(n) => self.intercept.click_seen(n, icpt, cx),
            InterceptCmd::StopNew | InterceptCmd::StopStatic | InterceptCmd::ToggleWs => {
                self.intercept.pass_switch(cmd, icpt, cx);
            }
            InterceptCmd::StopResponse => self.intercept.stop_response(cx),
            InterceptCmd::StopResponseOf { id, on } => {
                self.intercept.click_stop_response(id, on, cx);
            }
            InterceptCmd::UndoEdit => self.intercept.before(false, cx),
            InterceptCmd::ShowBefore => self.intercept.before(true, cx),
            InterceptCmd::HeldPlaces => self.intercept.show_places(true),
            InterceptCmd::HeldKinds => {
                self.view = View::Intercept;
                self.intercept.show_places(false);
            }
            InterceptCmd::ShowHistory => {
                self.view = View::History;
                self.traffic.page.places = false;
            }
            InterceptCmd::ShowWebSockets => {
                self.close_input(Close::Keep, api, cx.now());
                self.view = View::WebSockets;
                let ws = ws_of(cx);
                self.ws.sync(ws.as_ref().map(|e| e as &dyn WsApi));
            }
            InterceptCmd::ToggleWsToServer | InterceptCmd::ToggleWsToClient => {
                self.intercept.toggle_ws(cmd, icpt, cx);
            }
            c if c.ws_view() => {
                self.close_input(Close::Keep, api, cx.now());
                self.view = View::WebSockets;
                let ws = ws_of(cx);
                let ws = ws.as_ref().map(|e| e as &dyn WsApi);
                self.ws.sync(ws);
                self.ws.command(c, ws, cx);
            }
            InterceptCmd::ForwardItem(id) => self.intercept.click_item(id, true, icpt, cx),
            InterceptCmd::DropItem(id) => self.intercept.click_item(id, false, icpt, cx),
            InterceptCmd::ForwardAllUpto(id) => {
                self.intercept.click_forward_all(id, icpt, cx);
            }
            InterceptCmd::SetEnabled(on) => {
                self.intercept.set_enabled(on, icpt, cx);
            }
            InterceptCmd::PaneView { response, view } => self.pane_view(response, view, cx),
            _ => {}
        }
    }

    /// How much to let pass: the shown message's kind, its folder, its
    /// host, its method, each with what waits of it. Letting pass sends
    /// nothing.
    fn wider_menu(&self, cx: &mut ToolCx) {
        let Some((kind, widths)) = self.intercept.widths() else {
            cx.toast("Nothing intercepted", ToastLevel::Info);
            return;
        };
        let mut entries = vec![Entry::Header("Let pass from now on".into())];
        for (i, (rule, n)) in widths.into_iter().enumerate() {
            let Ok(width) = u8::try_from(i) else { break };
            let text = columns::fit(&held::rule_text(&rule), 44);
            let cmd = InterceptCmd::LetPassWidth { kind, width };
            entries.push(
                Item::new(Action::Intercept(cmd))
                    .label(format!("{text} · {n} waiting"))
                    .into(),
            );
        }
        cx.request(AppRequest::OpenMenuHere(entries));
    }

    /// What passes without stopping, each with its tick: unticking a rule
    /// takes it back.
    fn passes_menu(&self, cx: &mut ToolCx) {
        let mut entries = vec![Entry::Header("Passes by itself".into())];
        for row in held_page::pass_rows(&self.intercept) {
            let label = columns::fit(&row.label, 44);
            let label = match row.count {
                Some(n) if n > 0 => format!("{label} · {n} so far"),
                _ => label,
            };
            entries.push(
                Item::new(Action::Intercept(row.cmd))
                    .label(label)
                    .checked(row.on)
                    .into(),
            );
        }
        cx.request(AppRequest::OpenMenuHere(entries));
    }

    /// The bottom bars of the shown exchange (the message role's find,
    /// F5): a press on a pane's bar goes to that pane and takes the focus
    /// there, a `find.*` command goes to the focused message, and while a
    /// field of its bar has the keys so does typing. False when the action
    /// is not a bar's.
    fn find_action(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        if self.input.is_some() || self.shown_record().is_none() {
            return false;
        }
        let focused = match self.panes.focus() {
            REQUEST => Some(false),
            RESPONSE => Some(true),
            _ => None,
        };
        let Some(response) = self.bars.side(action, focused) else {
            return false;
        };
        if response && self.render.rendering() {
            return false;
        }
        // Hits are marked in the bytes: the brief view gives way.
        if !response && self.traffic.req_view == super::peek::MsgView::Brief {
            self.set_req_view(super::peek::MsgView::Raw);
        }
        let Some(l) = self.loaded.as_mut() else {
            return false;
        };
        let ed = if response {
            l.response.as_mut()
        } else {
            Some(&mut l.request)
        };
        let Some(ed) = ed else { return false };
        let took = self.bars.handle(response, action, ed, cx);
        if took && matches!(action, Action::PaneFind { .. }) {
            self.panes
                .set_focus(if response { RESPONSE } else { REQUEST });
        }
        took
    }

    /// True while a find field of the focused message's bottom bar has
    /// the keys.
    fn find_typing(&self, pane: usize) -> bool {
        self.shown_record().is_some()
            && match pane {
                REQUEST => self.bars.typing(false),
                RESPONSE => self.bars.typing(true),
                _ => false,
            }
    }

    fn dispatch(&mut self, action: &Action, api: Option<&dyn HistoryApi>, cx: &mut ToolCx) -> bool {
        if self.find_action(action, cx) {
            return true;
        }
        if self.page_action(action, api, cx) {
            return true;
        }
        if let Action::Message(cmd) = action {
            if self.view == View::History && (self.traffic.exchange || self.traffic.has_exchange())
            {
                self.show_message(*cmd);
                return true;
            }
        }
        // Pointer actions first: they carry their own pane.
        match action {
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => {
                let double = !matches!(action, Action::Click(_));
                // UX-03-02: any click (a double click's second half too)
                // cancels a peek still waiting for its time.
                self.pending_peek = None;
                return match at.target {
                    Some(HitTarget::Row {
                        pane: HISTORY, row, ..
                    }) => {
                        // UX-03-02: a second click on the selected row in
                        // one column (<100 cells) toggles the peek.
                        let again = !double
                            && self.panes.focus() == HISTORY
                            && self.table.selected() == Some(row);
                        self.close_input(Close::Keep, api, cx.now());
                        self.panes.set_focus(HISTORY);
                        self.table.select(row, api);
                        if double {
                            self.open_exchange();
                        } else if again && !self.traffic.exchange && !self.traffic.previewing() {
                            // As the action itself (a tutorial Press step
                            // sees it).
                            // Waits for a double click (which opens the row,
                            // on the layout it was aimed at); `on_tick` peeks.
                            self.pending_peek =
                                Some((row, cx.now() + super::peek::PEEK_CLICK_DELAY));
                        }
                        true
                    }
                    // Lens (U4): a click in the peek keeps the list focused
                    // (the peek follows the selection).
                    Some(HitTarget::Pane {
                        pane: super::peek::PANE_REQUEST | super::peek::PANE_RESPONSE,
                        ..
                    }) => {
                        self.close_input(Close::Keep, api, cx.now());
                        true
                    }
                    Some(HitTarget::Pane { pane: HISTORY, .. }) => {
                        self.close_input(Close::Keep, api, cx.now());
                        self.panes.set_focus(HISTORY);
                        true
                    }
                    Some(HitTarget::Pane { pane, .. }) => {
                        self.close_input(Close::Keep, api, cx.now());
                        self.panes.set_focus(pane);
                        self.editor_action(pane, action, cx);
                        true
                    }
                    _ => false,
                };
            }
            Action::Drag { from, .. } | Action::DragEnd { from, .. } => {
                if let Some(HitTarget::Pane { pane, .. }) = from.target {
                    if pane != HISTORY {
                        self.editor_action(pane, action, cx);
                        return true;
                    }
                }
                return false;
            }
            _ => {}
        }

        if let Action::Tag(cmd) = action {
            return page::tag_command(cmd, &mut self.table, api);
        }
        // History actions work from any pane.
        if let Action::History(h) = action {
            // §19: the page on the left bar and its hosts.
            if page::command(*h, &mut self.traffic.page, &mut self.table, api, cx) {
                match h {
                    HistoryAction::Page => {
                        self.close_input(Close::Keep, api, cx.now());
                        if self.traffic.exchange {
                            self.close_exchange();
                        }
                        self.panes.set_focus(HISTORY);
                    }
                    HistoryAction::Host(_) | HistoryAction::AllHosts => {
                        // E9: an open field shows the term.
                        if let Some(Input::Filter(f)) = &mut self.input {
                            *f = LineInput::with_text(&self.table.filter.field_text());
                        }
                    }
                    _ => {}
                }
                return true;
            }
            match h {
                HistoryAction::SortNextColumn => self.table.sort_next(api),
                HistoryAction::ToggleSortDir => self.table.toggle_dir(api),
                HistoryAction::SortBy(c) => {
                    if !self.table.sort_by(*c, api) {
                        cx.toast(format!("{} is not sortable", c.header()), ToastLevel::Info);
                    }
                }
                HistoryAction::Filter(t) => {
                    if matches!(t, FilterToggle::Clear | FilterToggle::Reset) {
                        self.filter_before.clear();
                    }
                    self.table.toggle_filter(*t, api);
                    // E9: a chip writes its term; an open field shows it.
                    if let Some(Input::Filter(f)) = &mut self.input {
                        *f = LineInput::with_text(&self.table.filter.field_text());
                    }
                    // B8: the chip is one word; the toast says which
                    // classes came or went.
                    if *t == FilterToggle::HideList {
                        let f = &self.table.filter;
                        let what = if f.hide.is_empty() {
                            "No hide list · set it in Settings › Proxy".to_owned()
                        } else if f.hides() {
                            format!("Hiding {}", f.hide_text())
                        } else {
                            format!("Showing {}", f.hide_text())
                        };
                        cx.toast(what, ToastLevel::Info);
                    }
                    // T14: a chip that changes nothing still answers.
                    if *t == FilterToggle::InScope
                        && self.table.filter.is_on(*t)
                        && api.is_some_and(|a| a.every_row_in_scope())
                    {
                        cx.toast("No scope rules · every row stays", ToastLevel::Info);
                    }
                }
                HistoryAction::Newest => self.table.select_newest(api),
                HistoryAction::ToggleColumn(c) => {
                    self.lens
                        .toggle(&lens_list::PROXY_SET, &mut self.hidden, *c);
                }
                HistoryAction::ScrollTo(row) => self.table.scroll_to(*row, api),
                HistoryAction::Complete | HistoryAction::CompleteWith(_) => {
                    let field = match h {
                        HistoryAction::CompleteWith(n) => filter_note::field_of(*n),
                        _ => None,
                    };
                    self.complete_filter(field, cx);
                }
                HistoryAction::CrumbMenu => {
                    let folds = self.folds();
                    if folds.is_empty() {
                        cx.toast("No folded columns", ToastLevel::Info);
                    } else {
                        cx.request(AppRequest::OpenMenu(lens_list::crumb_menu(&folds)));
                    }
                }
                HistoryAction::Unfold(c) => self.lens.toggle_fold(*c),
                HistoryAction::CopyFolded(c) => {
                    match self
                        .folds()
                        .into_iter()
                        .find(|f| f.col == *c)
                        .and_then(|f| f.crumb)
                    {
                        Some(text) => cx.request(AppRequest::Copy {
                            text,
                            what: "value",
                        }),
                        None => cx.toast("Nothing folded to copy", ToastLevel::Info),
                    }
                }
                // Taken above ([`page::command`]).
                HistoryAction::Host(_)
                | HistoryAction::AllHosts
                | HistoryAction::HostMenu
                | HistoryAction::Page
                | HistoryAction::Places
                | HistoryAction::PageScroll(_) => {}
                HistoryAction::SizeBar => self.lens.bar = !self.lens.bar,
                HistoryAction::Derived => {
                    self.traffic.derived = !self.traffic.derived;
                }
                HistoryAction::HighlightNext
                | HistoryAction::HighlightPrev
                | HistoryAction::SetHighlight(_)
                | HistoryAction::Comment
                | HistoryAction::Delete => {
                    self.row_action(action, api, cx);
                }
            }
            return true;
        }
        // Send to Transmuter from the table takes the row's request (as in the
        // Logger, QA-130); from an editor the app takes its selection.
        let transmuter_from_table =
            *action == Action::SendToTransmuter && self.panes.focus() == HISTORY;
        if transmuter_from_table
            || matches!(
                action,
                Action::SendToRecast
                    | Action::SendToRitual
                    | Action::CopyUrl
                    | Action::CopyAsCurl
                    | Action::CopyAsHttp
            )
        {
            return self.row_action(action, api, cx);
        }

        if let Action::View(crate::action::ViewCmd::Decoded) = action {
            self.set_decoded(!self.traffic.resp_decoded, cx);
            return true;
        }
        if let Action::ResponseDecoded(on) = action {
            self.panes.set_focus(RESPONSE);
            self.set_decoded(*on, cx);
            return true;
        }
        if let Action::View(cmd) = action {
            return self.view_cmd(*cmd, cx);
        }
        // Lens (U4): copying the brief view takes the raw bytes it shows.
        if *action == Action::Copy && self.brief_focused() {
            if let Some(l) = self.loaded.as_ref() {
                let bytes = super::brief::shown_bytes(l.request.message(), &self.traffic.fold);
                cx.request(AppRequest::Copy {
                    text: String::from_utf8_lossy(&bytes).into_owned(),
                    what: "brief view",
                });
            }
            return true;
        }
        // E9: in the filter field the focus key first completes a
        // half-typed field name (the field's own Tab, like a path prompt).
        if *action == Action::FocusNext && self.complete_open_filter(cx.now()) {
            return true;
        }
        // Focus traversal closes an open field (a filter keeps its text).
        if matches!(action, Action::FocusNext | Action::FocusPrev) {
            self.close_input(Close::Keep, api, cx.now());
            // Lens: only the shown panes take focus (the list, the
            // exchange column's request and response beside it, or an
            // opened exchange's request and response; U5, L2).
            let order = self.lens_focus_order();
            let forward = *action == Action::FocusNext;
            // §19: the page comes before the list.
            if !self.traffic.exchange {
                let focus = self.panes.focus();
                if let Some(pane) = self.traffic.page.tab(forward, focus, order) {
                    self.panes.set_focus(pane);
                    return true;
                }
            }
            let at = order.iter().position(|p| *p == self.panes.focus());
            let n = order.len();
            let next = match at {
                Some(i) if *action == Action::FocusNext => (i + 1) % n,
                Some(i) => (i + n - 1) % n,
                None => 0,
            };
            if let Some(pane) = order.get(next) {
                self.panes.set_focus(*pane);
            }
            return true;
        }

        match self.panes.focus() {
            HISTORY if self.input.is_some() => match action {
                Action::Key(chord) => self.input_key(chord, api, cx),
                Action::Paste(text) => {
                    let first = text.lines().next().unwrap_or_default();
                    let now = cx.now();
                    match &mut self.input {
                        Some(Input::Filter(f)) => {
                            f.insert_str(first);
                            let t = f.text().to_owned();
                            self.table.set_text(&t, now);
                        }
                        None => {}
                    }
                    true
                }
                Action::Cancel => {
                    self.close_input(Close::Cancel, api, cx.now());
                    true
                }
                Action::Confirm => {
                    self.close_input(Close::Apply, api, cx.now());
                    true
                }
                // Typing keys never leak; other chords (Ctrl+R, …) go on.
                _ => false,
            },
            HISTORY => {
                let page = self.table.page_rows();
                match action {
                    Action::ScrollUp => self.table.move_by(-1, api),
                    Action::ScrollDown => self.table.move_by(1, api),
                    Action::PageUp => self.table.move_by(-page, api),
                    Action::PageDown => self.table.move_by(page, api),
                    Action::ScrollTop => self.table.select_first(api),
                    Action::ScrollBottom => self.table.select_last(api),
                    Action::Search => self.open_filter(),
                    Action::Confirm if self.table.selected().is_some() => {
                        self.open_exchange();
                    }
                    // Lens (U4): Esc closes the peek (one column only: beside
                    // the exchange column the peek is not drawn, U5).
                    Action::Cancel if self.traffic.peek.open && !self.traffic.previewing() => {
                        self.traffic.peek.close();
                    }
                    _ => return false,
                }
                true
            }
            REQUEST if self.brief_focused() => self.brief_action(action),
            pane => {
                if self.editor_action(pane, action, cx) {
                    return true;
                }
                // Lens (U4): Esc from an opened exchange goes back to the
                // list, the same row selected; U5: from the exchange column
                // beside the list too (the first Esc an editor took).
                if *action == Action::Cancel && (self.traffic.exchange || self.traffic.previewing())
                {
                    // The ladder (L4): the first Esc in an editor clears its
                    // selection; the next goes back.
                    if self.clear_selection(pane) {
                        return true;
                    }
                    self.close_exchange();
                    return true;
                }
                false
            }
        }
    }

    /// Enter on a row: focus its request; under the lens shell the exchange
    /// opens over the whole body (U4; the width levels are U5).
    fn open_exchange(&mut self) {
        self.traffic.exchange = true;
        self.traffic.req_scroll = 0;
        self.apply_views();
        let _ = self.sync_numbers();
        self.panes.set_focus(REQUEST);
    }

    /// Esc from an opened exchange (lens): back to the list, the same row
    /// selected; the peek shows raw bytes again, never hex.
    fn close_exchange(&mut self) {
        self.traffic.exchange = false;
        self.panes.set_focus(HISTORY);
        // Beside the exchange column (U5) the request keeps its view; the
        // peek shows raw bytes again, never hex.
        let (view, resp) = if self.traffic.has_exchange() {
            (self.traffic.req_view, self.traffic.resp_view)
        } else {
            (super::peek::MsgView::Raw, super::peek::MsgView::Raw)
        };
        if let Some(l) = self.loaded.as_mut() {
            super::peek::apply_view(&mut l.request, view);
            if let Some(r) = l.response.as_mut() {
                super::peek::apply_view(r, resp);
            }
        }
        let _ = self.sync_numbers();
    }

    /// Puts both message editors in their lens views (the opened exchange
    /// and the exchange column; UA2: the response keeps its own).
    fn apply_views(&mut self) {
        let (req, resp) = (self.traffic.req_view, self.traffic.resp_view);
        if let Some(l) = self.loaded.as_mut() {
            super::peek::apply_view(&mut l.request, req);
            if let Some(r) = l.response.as_mut() {
                super::peek::apply_view(r, resp);
            }
        }
    }

    /// Crossing below 100 cells keeps the focused *kind* of pane (L3): a
    /// focused exchange-column pane becomes the opened exchange (the one
    /// column has no room beside the list). True if it changed.
    fn keep_focus_kind(&mut self) -> bool {
        let one = !self.traffic.has_exchange();
        if self.traffic.exchange || !one || self.panes.focus() == HISTORY {
            return false;
        }
        self.traffic.exchange = true;
        self.apply_views();
        true
    }

    /// E3: draws with Traffic layout `layout` from the next frame. Out of
    /// an exchange beside or under the list (the auto layout under 100
    /// cells) focus goes back to the list and the viewers show raw bytes
    /// again, as when an opened exchange closes.
    fn apply_traffic_layout(&mut self, layout: super::traffic_layout::TrafficLayout) {
        if self.traffic.layout == layout {
            return;
        }
        self.traffic.layout = layout;
        let beside = self.traffic.has_exchange();
        if !beside && !self.traffic.exchange && self.panes.focus() != HISTORY {
            self.panes.set_focus(HISTORY);
        }
        if !self.traffic.exchange {
            let view = if beside {
                self.traffic.req_view
            } else {
                super::peek::MsgView::Raw
            };
            let resp = if beside {
                self.traffic.resp_view
            } else {
                super::peek::MsgView::Raw
            };
            if let Some(l) = self.loaded.as_mut() {
                super::peek::apply_view(&mut l.request, view);
                if let Some(r) = l.response.as_mut() {
                    super::peek::apply_view(r, resp);
                }
            }
        }
        let _ = self.sync_numbers();
    }

    /// Moves the request │ response divider of `area` (an opened exchange
    /// or the pair) by `delta_cells`.
    fn resize_pair(&mut self, area: Rect, delta_cells: i32) {
        if self.rr_side_by_side(area) {
            self.rr_split.resize(delta_cells, area.width, MIN_PANE_COLS);
        } else {
            self.rr_split
                .resize(delta_cells, area.height, MIN_PANE_ROWS);
        }
    }

    /// Numbers the message viewers' lines while they show in the exchange
    /// column or an opened exchange (U5); true if that changed.
    fn sync_numbers(&mut self) -> bool {
        let on = self.traffic.exchange || self.traffic.has_exchange();
        let Some(l) = self.loaded.as_mut() else {
            return false;
        };
        let mut changed = super::peek::number_lines(&mut l.request, on);
        if let Some(r) = l.response.as_mut() {
            changed |= super::peek::number_lines(r, on);
        }
        changed
    }

    /// Clears the selection of `pane`'s editor; true if there was one.
    fn clear_selection(&mut self, pane: usize) -> bool {
        let Some(l) = self.loaded.as_mut() else {
            return false;
        };
        let ed = match pane {
            REQUEST => Some(&mut l.request),
            RESPONSE => l.response.as_mut(),
            _ => None,
        };
        match ed {
            Some(ed) if ed.selection().is_some() => {
                let at = ed.cursor();
                ed.set_cursor(at);
                true
            }
            _ => false,
        }
    }

    /// What the page on the left bar reads (§19).
    fn page_src(&self) -> page::Src<'_> {
        let (view, table) = if self.view == View::WebSockets {
            // The sockets' own chips stay on their line.
            (LensView::Sockets, None)
        } else {
            (LensView::Proxy, Some(&self.table))
        };
        page::Src {
            view,
            tab: ToolId::Proxy.tab(),
            page: &self.traffic.page,
            table,
            sources: Vec::new(),
            keys: self.keys_on_page(),
        }
    }

    /// The keys walk the page's rows: it is drawn and has them, and the
    /// list (never an open field or exchange) has the focus.
    fn keys_on_page(&self) -> bool {
        let page = &self.traffic.page;
        self.view == View::History
            && page.on_rail
            && page.keys
            && !self.traffic.exchange
            && self.input.is_none()
            && self.panes.focus() == HISTORY
    }

    /// The page's keys; true when it took `action`. A click anywhere takes
    /// the keys from it.
    fn page_action(
        &mut self,
        action: &Action,
        api: Option<&dyn HistoryApi>,
        cx: &mut ToolCx,
    ) -> bool {
        if matches!(action, Action::Click(_) | Action::DoubleClick(_)) {
            self.traffic.page.keys = false;
        }
        if !self.keys_on_page() {
            return false;
        }
        let (step, page) = page::key(&self.page_src(), action);
        self.traffic.page = page;
        match step {
            page::Step::Pass => false,
            page::Step::Taken => true,
            page::Step::Run(a) => page::for_the_app(&a, cx) || self.dispatch(&a, api, cx),
        }
    }

    /// The panes `Tab` visits under the lens shell, in reading order (L2).
    fn lens_focus_order(&self) -> &'static [usize] {
        if self.traffic.exchange {
            &[REQUEST, RESPONSE]
        } else if self.traffic.previewing() {
            &[HISTORY, REQUEST, RESPONSE]
        } else {
            &[HISTORY]
        }
    }

    /// The record the lens message panes show: the selected row's, or,
    /// beside the list (U5), the last one loaded until the new one lands.
    fn shown_record(&self) -> Option<&Loaded> {
        if self.traffic.previewing() {
            // QA-1801: only while a row is selected and its load has not
            // failed (deleted, store error): an emptied list or a missing
            // row never keeps another row's exchange on screen.
            let want = self.table.selected_id()?;
            if self.load_error.as_ref().is_some_and(|(id, _)| *id == want) {
                return None;
            }
            self.loaded.as_ref()
        } else {
            self.selected_record()
        }
    }

    /// Nothing recorded (or nothing yet counted): the list's place shows
    /// the onboarding empty state (the hide list alone hides nothing of
    /// nothing, B8).
    /// What the Traffic tree reads of the history view (ST5,
    /// [`super::traffic_view`]).
    pub(crate) fn traffic_src(&self, index: TabId) -> super::traffic_view::Src<'_> {
        super::traffic_view::Src {
            view: "proxy",
            context: Context::Proxy,
            index,
            label: "History",
            set: &lens_list::PROXY_SET,
            lens: &self.lens,
            hidden: &self.hidden,
            table: &self.table,
            traffic: &self.traffic,
            // The page's row has the focus mark then (§19).
            focus: if self.keys_on_page() {
                usize::MAX
            } else {
                self.panes.focus()
            },
            message: self.message_shown(),
            typing: match &self.input {
                Some(Input::Filter(_)) => Some("Filter"),
                None => None,
            },
            shown: self.shown_record().map(|l| super::traffic_view::Shown {
                record: &l.record,
                request: &l.request,
                response: l.response.as_ref(),
                bars: Some(&self.bars),
                original: l.original,
            }),
            peeked: self.loaded.as_ref().map(|l| super::traffic_view::Shown {
                record: &l.record,
                request: &l.request,
                response: l.response.as_ref(),
                bars: None,
                original: l.original,
            }),
            load_error: self.load_error.as_ref().map(|(id, e)| (*id, e.as_str())),
            decoded: &self.decoded,
            render: Some(&self.render),
            pane_switch: true,
            rewrite: self.rewrite_shown(),
            enrich: self
                .enrichment()
                .map(|e| (e.lines.len(), render::enrich_summary(e))),
            start: self.history_empty() && self.input.is_none() && !self.proxy_down,
        }
    }

    pub(crate) fn history_empty(&self) -> bool {
        self.table.surely_empty() && !self.table.filter.narrowed_by_hand()
    }

    /// True while the focused pane is the opened exchange's request in the
    /// brief view (lens shell).
    fn brief_focused(&self) -> bool {
        (self.traffic.exchange || self.traffic.previewing())
            && self.traffic.req_view == super::peek::MsgView::Brief
            && self.panes.focus() == REQUEST
    }

    /// Keys in the brief view (read-only): arrows and pages scroll it, Enter
    /// switches to raw; nothing reaches the editor.
    fn brief_action(&mut self, action: &Action) -> bool {
        use super::peek::BriefKey;
        match super::peek::brief_key(action) {
            BriefKey::Scroll(delta) => {
                let (cache, fold) = (&mut self.traffic.brief_lines, &self.traffic.fold);
                let lines = self.loaded.as_ref().map_or(0, |l| {
                    cache.lines(l.record.summary.id.0 as u64, 0, l.request.message(), fold)
                });
                super::peek::scroll_lines(&mut self.traffic.req_scroll, delta, lines);
                true
            }
            BriefKey::Raw => {
                self.set_req_view(super::peek::MsgView::Raw);
                true
            }
            BriefKey::Back => {
                self.close_exchange();
                true
            }
            BriefKey::Other => false,
        }
    }

    /// The wheel over the peek's `pane` part: brief lines, or the raw
    /// editor of that part.
    fn scroll_peek(&mut self, pane: usize, delta: i32, wheel: &Action, cx: &mut ToolCx) {
        let part = usize::from(pane == super::peek::PANE_RESPONSE);
        if self.traffic.peek.view == super::peek::PeekView::Raw {
            let target = if part == 0 { REQUEST } else { RESPONSE };
            self.editor_action(target, wheel, cx);
            return;
        }
        let Some(l) = self.loaded.as_ref() else {
            return;
        };
        let msg = if part == 0 {
            Some(l.request.message())
        } else {
            l.response.as_ref().map(Editor::message)
        };
        let Some(msg) = msg else { return };
        let lines = self.traffic.brief_lines.lines(
            l.record.summary.id.0 as u64,
            u8::from(part == 1),
            msg,
            &self.traffic.fold,
        );
        let id = Some(l.record.summary.id);
        self.traffic.peek.scroll_by(part, delta, lines, id);
    }

    /// Switches the opened request's view; hex is the editor's hex mode.
    fn set_req_view(&mut self, view: super::peek::MsgView) {
        self.traffic.req_view = view;
        self.traffic.req_scroll = 0;
        if let Some(l) = self.loaded.as_mut() {
            super::peek::apply_view(&mut l.request, view);
        }
        let _ = self.fit_views();
    }

    /// A view switch on the opened response (UA2, EDITOR-03): raw or hex,
    /// leaving a Render view; brief is the request's and says so.
    fn set_resp_view(&mut self, view: super::peek::MsgView, cx: &mut ToolCx) {
        use super::peek::MsgView;
        if view == MsgView::Brief {
            cx.toast(super::peek::RESPONSE_BRIEF_TOAST, ToastLevel::Info);
            return;
        }
        if self.render.rendering() {
            self.render.run(crate::render_view::RenderCmd::ShowRaw, cx);
        }
        self.traffic.resp_view = view;
        // E6: `raw` and `hex` are the bytes as received.
        self.traffic.resp_decoded = false;
        if let Some(r) = self.loaded.as_mut().and_then(|l| l.response.as_mut()) {
            super::peek::apply_view(r, view);
        }
        self.sync_decoded(cx);
    }

    /// A message rule's view chip (UA2): focuses its pane, then switches
    /// that pane's view as the palette's View actions do.
    fn pane_view(&mut self, response: bool, view: crate::action::ViewCmd, cx: &mut ToolCx) {
        if self.view != View::History {
            return;
        }
        self.panes
            .set_focus(if response { RESPONSE } else { REQUEST });
        self.view_cmd(view, cx);
    }

    /// A view switch (U4): the peek toggle, or brief / raw / hex for the
    /// opened exchange's request, else the peek's brief / raw.
    fn view_cmd(&mut self, cmd: crate::action::ViewCmd, cx: &mut ToolCx) -> bool {
        use super::peek::{MsgView, PeekView};
        let Some(view) = MsgView::of(cmd) else {
            // U5 (L8, L17 #2): beside the exchange column the peek key
            // focuses it (and, pressed there, the list again).
            if self.traffic.previewing() {
                self.close_input(Close::Keep, None, cx.now());
                let to = if self.panes.focus() == HISTORY {
                    REQUEST
                } else {
                    HISTORY
                };
                self.panes.set_focus(to);
                return true;
            }
            if self.traffic.exchange {
                // Back to the list with the peek (U5 routes `v` to the
                // exchange column from 100 cells).
                self.close_exchange();
                if !self.traffic.peek.open {
                    let _ = self.traffic.toggle_peek();
                }
                return true;
            }
            self.close_input(Close::Keep, None, cx.now());
            self.panes.set_focus(HISTORY);
            if let Err(why) = self.traffic.toggle_peek() {
                cx.toast(why, ToastLevel::Info);
            }
            return true;
        };
        if self.traffic.exchange || self.traffic.previewing() {
            // UA2 (EDITOR-03): the focused message pane's view; from the
            // list, the request's (the pane the switch shows first).
            let response = self.panes.focus() == RESPONSE;
            if response {
                // From the render, pretty is always on: it is not shown.
                let now = if self.render.rendering() {
                    MsgView::Raw
                } else {
                    self.traffic.resp_view
                };
                self.set_resp_view(now.ask(view), cx);
            } else {
                self.set_req_view(self.traffic.req_view.ask(view));
            }
            if view == MsgView::Pretty {
                let ed = self.loaded.as_ref().and_then(|l| {
                    if response {
                        l.response.as_ref()
                    } else {
                        Some(&l.request)
                    }
                });
                cx.toast(super::peek::pretty_toast(ed), ToastLevel::Info);
            }
            return true;
        }
        if self.traffic.peek.open {
            match view {
                MsgView::Brief => self.traffic.peek.view = PeekView::Brief,
                MsgView::Raw => self.traffic.peek.view = PeekView::Raw,
                MsgView::Hex => cx.toast(super::peek::PEEK_HEX_TOAST, ToastLevel::Info),
                MsgView::Pretty => cx.toast(super::peek::PEEK_PRETTY_TOAST, ToastLevel::Info),
            }
            return true;
        }
        cx.toast(super::peek::NO_VIEW_TOAST, ToastLevel::Info);
        true
    }

    /// Hands `action` to the editor of `pane`; false if it ignored it.
    fn editor_action(&mut self, pane: usize, action: &Action, cx: &mut ToolCx) -> bool {
        let Some(loaded) = self.loaded.as_mut() else {
            return false;
        };
        let ed = match pane {
            REQUEST => Some(&mut loaded.request),
            RESPONSE => loaded.response.as_mut(),
            _ => None,
        };
        let Some(ed) = ed else { return false };
        match ed.handle(action) {
            EditorOutcome::Ignored => false,
            EditorOutcome::Handled | EditorOutcome::Edited => true,
            EditorOutcome::Rejected(r) => {
                cx.toast(r.message(), ToastLevel::Info);
                true
            }
        }
    }

    /// Engine notices, with `api` for follow-up requests.
    pub fn on_notice(&mut self, notice: &EngineNotice, api: Option<&dyn HistoryApi>, now: Instant) {
        match notice {
            EngineNotice::Listener(ListenerState::Stopped { .. }) => self.proxy_down = true,
            EngineNotice::Listener(ListenerState::Running(_)) => self.proxy_down = false,
            EngineNotice::HistoryAdded { summary, total } => {
                self.table.on_added(summary, *total, now, api);
                self.table.select_newest_if_untouched(api);
            }
            // CQ-5: a pending row got its end. The row changes in place;
            // the exchange shown for it is loaded again (`sync_record`).
            EngineNotice::HistoryUpdated { summary } => {
                self.table.on_updated(summary, now, api);
                if self
                    .loaded
                    .as_ref()
                    .is_some_and(|l| l.record.summary.id == summary.id)
                    && self.load.is_none()
                {
                    self.load = api.map(|a| (a.load(summary.id), summary.id));
                }
            }
            EngineNotice::HistoryAnnotated => self.table.on_annotated(now),
            EngineNotice::HistoryTagged(rows) => {
                if rows.is_empty() {
                    self.table.on_retagged(api);
                }
                self.table.on_tagged(rows, now);
            }
            EngineNotice::Tags {
                result: Ok(TagReply::Noted { id, note }),
                ..
            } => {
                self.table.update_row(*id, |r| r.comment.clone_from(note));
                if let Some(l) = self.loaded.as_mut().filter(|l| l.record.summary.id == *id) {
                    l.record.summary.comment.clone_from(note);
                }
            }
            EngineNotice::HistoryChanged { total } => self.table.on_changed(*total, api),
            // The in-scope filter reads the scope at query time.
            EngineNotice::ScopeChanged if self.table.filter.is_on(FilterToggle::InScope) => {
                self.table.on_scope_changed(api)
            }
            EngineNotice::Resync(snap) => self.table.on_changed(snap.history, api),
            EngineNotice::HistoryPage {
                request,
                result,
                tally,
            } => {
                if !self.seek.on_page(&mut self.table, *request, result, api) {
                    self.table.on_page(*request, result, tally.as_ref(), api);
                    self.table.select_newest_if_untouched(api);
                }
            }
            EngineNotice::HistoryCount { request, result } => {
                self.table.on_count(*request, result, api);
            }
            EngineNotice::HistoryFacets { request, result } => {
                self.table.on_facets(*request, result, api);
            }
            EngineNotice::HistoryRecord { request, result } => {
                self.on_record(*request, result, api);
            }
            _ => return,
        }
        self.sync_record(api);
    }

    // ---- context menus (E3) -------------------------------------------------

    /// Whether the selected row's response looks like an OpenAPI or Swagger
    /// description (OPENAPI): its first bytes name one, or its URL does
    /// (a compressed body). Only a menu row hangs on it; the reader decides.
    fn describes_api(&self) -> bool {
        const HEAD: usize = 2048;
        let Some(response) = self
            .selected_record()
            .and_then(|l| l.record.response.as_ref())
        else {
            return false;
        };
        let body = response.body();
        let head = String::from_utf8_lossy(body.get(..HEAD).unwrap_or(body));
        let named = |s: &str| s.contains("openapi") || s.contains("swagger");
        let url = self.selected().map(|r| r.url.to_ascii_lowercase());
        let url = url.as_deref().and_then(|u| u.split('?').next());
        ["\"openapi\"", "\"swagger\"", "openapi:", "swagger:"]
            .iter()
            .any(|w| head.contains(w))
            || url.is_some_and(|u| {
                (named(u) || u.contains("api-docs"))
                    && !u.ends_with(".js")
                    && !u.ends_with(".html")
                    && !u.ends_with(".css")
                    && !u.ends_with('/')
            })
    }

    /// The history row menu: send, copy-as, highlight, comment, delete
    /// (proxy-history spec section 9, request 16).
    fn row_menu(&self) -> Menu {
        let row = self.selected();
        let blocked = row.is_none().then_some(NO_ROW);
        let current = row.and_then(|r| r.highlight);
        let colours: Vec<Entry> = Highlight::ALL
            .into_iter()
            .map(Some)
            .chain([None])
            .map(|h| highlight_item(h, current))
            .collect();
        let mut entries = menu::send_entries(blocked);
        // UX-03-02: the peek has a menu row at every width (a mouse user's
        // route at 80x24, where `v peek` may not fit on the status line).
        if row.is_some() {
            let peek = Item::new(Action::View(crate::action::ViewCmd::Peek));
            let peek = if self.traffic.peek.open {
                peek.label("Close peek")
            } else {
                peek.label("Peek")
            };
            entries.splice(0..0, [peek.into(), Entry::Separator]);
        }
        // H3: from the loaded record (the row's request and response).
        let loaded = self.selected_record();
        let request = blocked.or(loaded.is_none().then_some("loading"));
        let response = request.or(loaded
            .is_some_and(|l| l.record.response.is_none())
            .then_some("no response"));
        // The whole request, as in the Logger (logger.md section 3.3).
        entries.push(
            Item::new(Action::SendToTransmuter)
                .enabled_if(request.is_none(), request.unwrap_or_default())
                .into(),
        );
        entries.extend(menu::scry_row_entries(request, response));
        entries.extend(menu::replay_entries(blocked));
        if self.describes_api() {
            entries.push(
                Item::new(Action::Target(crate::action::TargetCmd::ImportApiResponse))
                    .label("Import API description…")
                    .into(),
            );
        }
        entries.push(Entry::Separator);
        entries.extend(menu::copy_as_entries(blocked));
        menu::add_save_request(&mut entries, blocked);
        entries.extend([
            Entry::Separator,
            Submenu::new("Highlight", colours)
                .enabled_if(row.is_some(), NO_ROW)
                .into(),
            Item::new(Action::History(HistoryAction::Comment))
                .label("Comment…")
                .enabled_if(row.is_some(), NO_ROW)
                .into(),
            Item::new(Action::Tag(crate::tags::TagCmd::Edit))
                .enabled_if(row.is_some(), NO_ROW)
                .into(),
            Item::new(Action::History(HistoryAction::Delete))
                .label("Delete…")
                .enabled_if(row.is_some(), NO_ROW)
                .into(),
        ]);
        // UX-01-02: the header's menu, by keyboard (a row menu only: with
        // no row the menu stays all-disabled, as the status line reads it).
        if row.is_some() {
            entries.extend([Entry::Separator, Item::new(Action::ColumnMenu).into()]);
        }
        Menu::new(entries)
    }

    /// The lens list's folded columns (U3), from the table's facets.
    pub(crate) fn folds(&self) -> Vec<lens_list::Fold> {
        lens_list::folds(
            &lens_list::PROXY_SET,
            &self.lens,
            &self.hidden,
            self.table.facets(),
        )
    }

    /// The header menu of column `c`: sort, then show or hide the optional
    /// columns.
    fn header_menu(&self, c: HistoryColumn) -> Menu {
        let (sorted_by, _) = self.table.sort();
        let mut entries: Vec<Entry> = vec![
            Item::new(Action::History(HistoryAction::SortBy(c)))
                .label(format!("Sort by {}", c.header()))
                .enabled_if(HistoryColumn::SORTABLE.contains(&c), "not sortable")
                .checked(sorted_by == c)
                .into(),
            Item::new(Action::History(HistoryAction::ToggleSortDir))
                .label("Reverse sort order")
                .into(),
            Item::new(Action::History(HistoryAction::SortNextColumn))
                .label("Sort by next column")
                .into(),
            Entry::Separator,
        ];
        entries.extend(lens_list::toggle_entries(
            &lens_list::PROXY_SET,
            &self.lens,
            &self.hidden,
        ));
        Menu::new(entries)
    }

    /// The history view's menu for `at`.
    fn history_menu(&self, at: &MenuTarget) -> Option<Menu> {
        if self.input.is_some() {
            return None;
        }
        if let MenuTarget::Pointer(p) = at {
            match &p.target {
                Some(HitTarget::Button(a)) => {
                    return match **a {
                        Action::History(HistoryAction::SortBy(c)) => Some(self.header_menu(c)),
                        // Chips, the filter bar and the badge.
                        _ => None,
                    };
                }
                Some(HitTarget::Row { pane: HISTORY, .. }) => return Some(self.row_menu()),
                _ => {}
            }
        }
        let pane = self.panes.focus();
        // E6: the Render view copies its own text, not the hidden editor's.
        if pane == RESPONSE && self.render.rendering() {
            let send = menu::send_entries(None);
            return Some(Menu::new(crate::render_view::menu_entries(
                &self.render,
                send,
            )));
        }
        let editor = self.loaded.as_ref().and_then(|l| match pane {
            REQUEST => Some(&l.request),
            RESPONSE => l.response.as_ref(),
            _ => None,
        });
        let editor = editor.filter(|_| self.selected_record().is_some());
        Some(match editor {
            Some(ed) => {
                let mut entries = Vec::new();
                if pane == RESPONSE && (self.traffic.exchange || self.traffic.previewing()) {
                    // E6: the decoded view, ticked while it is on.
                    entries.extend(super::decoded::menu_entries(
                        self.traffic.resp_decoded,
                        ed.options().pretty,
                    ));
                }
                entries.extend(menu::editor_entries(ed, None));
                if pane == REQUEST && (self.traffic.exchange || self.traffic.previewing()) {
                    super::decoded::add_pretty(&mut entries, ed.options().pretty);
                }
                menu::add_save_request(&mut entries, None);
                // E7: this side's parts, to a file.
                crate::action::SaveCmd::add_to(&mut entries, pane == RESPONSE);
                let m = Menu::new(entries);
                match ed.caret_cell() {
                    Some(p) => m.at(p),
                    None => m,
                }
            }
            None => {
                let m = self.row_menu();
                let top = self.table.offset();
                match row_cell(self.rows_area, self.table.selected(), top) {
                    Some(p) => m.at(p),
                    None => m,
                }
            }
        })
    }

    /// The intercept view's menu: Forward, Drop, Forward all, then the
    /// message editor's items (intercept spec request 11) or, in Pending,
    /// send and copy-as. Its rows carry the message it was opened on: when
    /// that one leaves while the menu is open, they say so.
    fn intercept_menu(&self) -> Option<Menu> {
        let icpt = &self.intercept;
        let current = icpt.current_summary();
        let any = current.is_some();
        // `of` is what the row runs, `key` the action whose key it shows.
        let row = |of: InterceptCmd, key: Action, label: String| -> Entry {
            Item::new(Action::Intercept(of))
                .chord(key)
                .label(label)
                .into()
        };
        let all = InterceptCmd::ForwardAll;
        let mut entries: Vec<Entry> = match (current, icpt.queue().last()) {
            (Some(s), Some(last)) => vec![
                row(
                    InterceptCmd::ForwardItem(s.id),
                    Action::Forward,
                    "Forward".into(),
                ),
                row(InterceptCmd::DropItem(s.id), Action::Drop, "Drop".into()),
                row(
                    InterceptCmd::ForwardAllUpto(last.id),
                    Action::Intercept(all),
                    format!("Forward all {}", icpt.waiting_count()),
                ),
            ],
            _ => [
                (Action::Forward, "Forward"),
                (Action::Drop, "Drop"),
                (Action::Intercept(all), "Forward all"),
            ]
            .into_iter()
            .map(|(a, label)| Item::new(a).label(label).enabled_if(false, NO_ITEM).into())
            .collect(),
        };
        if let Some(s) = current.filter(|s| icpt.kept(s.id).is_some()) {
            entries.push(row(
                InterceptCmd::DiscardItem(s.id),
                Action::Intercept(InterceptCmd::DiscardEdit),
                "Discard the edit".into(),
            ));
        }
        let loaded = icpt.current_loaded();
        // C5: mouse parity with the Alt+K the border names, listed only
        // when the fix would cure the framing warning.
        if loaded.is_some_and(|l| l.fixable) {
            entries.push(Item::new(Action::FixContentLength).into());
        }
        if let (Some(s), Some(g)) = (current, icpt.group()) {
            entries.push(Entry::Submenu(menu::Submenu::new(
                "This kind",
                kind_entries(icpt, s, g),
            )));
        }
        entries.push(Entry::Separator);
        let in_message = icpt.panes().focus() == intercept::MESSAGE;
        let anchor = match (in_message, loaded) {
            (true, Some(l)) => {
                entries.extend(menu::editor_entries(&l.editor, None));
                // H3: Send to Scry stays a palette action here, so the
                // longest menu still fits 24 rows; the selection verbs
                // after Send to Transmuter (P0.1) likewise.
                // Delete line (playtest K3), the line edits and Expand
                // selection likewise:
                // palette and key here (P-DE-9: Save request's row).
                entries.retain(|e| {
                    !matches!(e, Entry::Item(i)
                        if i.action == Action::SendToScry
                            || i.action == Action::DeleteLine
                            || i.action == Action::ExpandSelection
                            || (i.action != Action::SendToTransmuter
                                && crate::verbs::Verb::for_action(&i.action).is_some()))
                        && !matches!(e, Entry::Submenu(m)
                            if m.label == crate::verbs::SUBMENU || m.label == menu::EDIT_LINE)
                });
                // How the text is shown: one row, so the longest menu fits
                // 24 rows with `This kind` and `Save request`.
                let mut looks = Vec::new();
                entries.retain(|e| {
                    let look = matches!(e, Entry::Item(i)
                    if matches!(
                        i.action,
                        Action::ToggleWrap
                            | Action::ToggleLineNumbers
                            | Action::EditorModeToggle
                    ));
                    if look {
                        looks.push(e.clone());
                    }
                    !look
                });
                entries.push(Entry::Submenu(menu::Submenu::new("Lines", looks)));
                l.editor.caret_cell()
            }
            _ => {
                let blocked = (!any).then_some(NO_ITEM);
                entries.extend(menu::send_entries(blocked));
                // H3 UX #5: the queue row's message as edited.
                entries.push(
                    Item::new(Action::SendToScry)
                        .enabled_if(loaded.is_some(), NO_ITEM)
                        .into(),
                );
                entries.push(Entry::Separator);
                entries.extend(menu::copy_as_entries(blocked));
                let top = u64::try_from(icpt.queue_top()).unwrap_or(0);
                let i = (icpt.panes().focus() == intercept::QUEUE)
                    .then(|| icpt.current_line(&icpt.lines(icpt.flat())))
                    .flatten()
                    .and_then(|i| u64::try_from(i).ok());
                row_cell(self.queue_area, i, top)
            }
        };
        let blocked = (!any).then_some(NO_ITEM);
        menu::add_save_request(&mut entries, blocked);
        // A response or a WebSocket message cannot be sent or copied as a
        // request (Copy URL can).
        if current.is_some_and(|s| s.kind != hexe_core::intercept::InterceptKind::Request) {
            for a in [
                Action::SendToRecast,
                Action::SendToRitual,
                Action::CopyAsCurl,
                Action::CopyAsHttp,
                Action::Save(menu::SAVE_REQUEST),
            ] {
                menu::disable(&mut entries, &a, A_RESPONSE);
            }
        }
        let mut m = Menu::new(entries);
        m.subject = current.map(|s| s.id.0);
        Some(match anchor {
            Some(p) => m.at(p),
            None => m,
        })
    }

    /// The WebSockets view's menu: the filters, or the viewer's items.
    fn ws_menu(&self, at: &MenuTarget) -> Option<Menu> {
        let on_message = match at {
            MenuTarget::Pointer(p) => matches!(
                p.target,
                Some(HitTarget::Pane {
                    pane: websockets::MESSAGE,
                    ..
                })
            ),
            MenuTarget::Keyboard => self.ws.panes().focus() == websockets::MESSAGE,
        };
        if let (true, Some(ed)) = (on_message, self.ws.editor()) {
            let m = Menu::new(menu::editor_entries(ed, None));
            return Some(match ed.caret_cell() {
                Some(p) => m.at(p),
                None => m,
            });
        }
        let f = self.ws.filter();
        let entries: Vec<Entry> = vec![
            Item::new(Action::Intercept(InterceptCmd::WsDirection))
                .label("Cycle direction")
                .into(),
            Item::new(Action::Intercept(InterceptCmd::WsKind))
                .label("Cycle message type")
                .into(),
            Item::new(Action::Intercept(InterceptCmd::WsEditedOnly))
                .label("Only edited or dropped")
                .checked(f.edited)
                .into(),
            Item::new(Action::Intercept(InterceptCmd::WsHex))
                .label("Show as hex")
                .checked(self.ws.hex())
                .into(),
            Item::new(Action::Intercept(InterceptCmd::WsClearFilters))
                .label("Clear filters")
                .enabled_if(f.is_active(), "no filters")
                .into(),
            Entry::Separator,
            Item::new(Action::Intercept(InterceptCmd::ToggleWsToServer))
                .label("Intercept messages to the server")
                .checked(self.intercept.ws_to_server())
                .into(),
            Item::new(Action::Intercept(InterceptCmd::ToggleWsToClient))
                .label("Intercept messages to the client")
                .checked(self.intercept.ws_to_client())
                .into(),
        ];
        let m = Menu::new(entries);
        let top = u64::try_from(self.ws.top()).unwrap_or(0);
        let i = self.ws.selected_index().and_then(|i| u64::try_from(i).ok());
        Some(match row_cell(self.ws.rows_area(), i, top) {
            Some(p) => m.at(p),
            None => m,
        })
    }

    /// The comment shown in the history pane, if a row has one selected.
    pub(crate) fn outcome_line(rec: &HistoryRecord) -> String {
        Self::summary_outcome(&rec.summary)
    }

    /// [`Self::outcome_line`] from the row alone.
    pub(crate) fn summary_outcome(s: &HistorySummary) -> String {
        match (s.outcome, &s.error) {
            (HistoryOutcome::Failed, Some(e)) => format!("Request failed: {}", columns::clean(e)),
            (HistoryOutcome::Failed, None) => "Request failed".into(),
            (HistoryOutcome::RequestDropped, _) => "Request dropped before it was sent".into(),
            (HistoryOutcome::ResponseDropped, _) => "Response dropped".into(),
            (HistoryOutcome::Upgraded, _) => "Connection upgraded".into(),
            // CQ-5: sent, not answered yet.
            (HistoryOutcome::Pending, _) => "Waiting for the server".into(),
            _ => "No response".into(),
        }
    }

    /// The line under [`Self::outcome_line`] in a response pane with no
    /// response: for a pending row the response may still come.
    pub(crate) fn recorded_line(rec: &HistoryRecord) -> &'static str {
        if rec.summary.outcome == HistoryOutcome::Pending {
            "Only the request was recorded so far"
        } else {
            "Only the request was recorded"
        }
    }
}

/// What the app knows about the Proxy tab: its title, keymap context,
/// `[layout.proxy]` key, lens placements and menu rows
/// (`docs/arch/tabs-and-views.md` section 6.3).
pub static DESCRIPTOR: crate::tools::descriptor::TabDescriptor = {
    use crate::action::Action;
    use crate::action::Category;
    use crate::action::InterceptCmd;
    use crate::config::schema::SectionId;
    use crate::keymap::Context;
    use crate::shell::lens::Lens;
    use crate::shell::lens::LensView;
    use crate::tools::descriptor::{Count, GoList, LensPlacement, PaletteEntry, TabDescriptor};
    use crate::tools::ToolId;
    use std::borrow::Cow;

    const LENS: &[LensPlacement] = &[
        LensPlacement::home(
            Lens::Traffic,
            Action::Intercept(InterceptCmd::ShowHistory),
            Count::ProxyHistory,
        ),
        LensPlacement::home(
            Lens::Held,
            Action::Intercept(InterceptCmd::ShowIntercept),
            Count::ProxyPending,
        ),
        LensPlacement::view(
            Lens::Traffic,
            LensView::Proxy,
            "proxy",
            Action::Intercept(InterceptCmd::ShowHistory),
        ),
        LensPlacement::view(
            Lens::Traffic,
            LensView::Sockets,
            "sockets",
            Action::Intercept(InterceptCmd::ShowWebSockets),
        ),
    ];
    const PALETTE: &[PaletteEntry] = &[PaletteEntry::counted(
        GoList::Tabs,
        1,
        "Proxy",
        Action::SelectTab(ToolId::Proxy.tab()),
        Count::ProxyHistory,
    )];
    TabDescriptor {
        title: Cow::Borrowed("Proxy"),
        keymap_context: Some(Context::Proxy),
        layout_key: Cow::Borrowed("proxy"),
        category: Some(Category::Proxy),
        settings_section: Some(SectionId::Proxy),
        lens: Cow::Borrowed(LENS),
        bench: None,
        palette: Cow::Borrowed(PALETTE),
    }
};

impl ToolView for Proxy {
    fn id(&self) -> ToolId {
        ToolId::Proxy
    }

    #[cfg(test)]
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn tool_context(&self) -> Option<Context> {
        DESCRIPTOR.keymap_context
    }

    fn side_page(&self) -> Option<crate::shell::bars::SidePage> {
        // The held kinds stand on the left bar while Held shows.
        if self.view == View::Intercept {
            return held_page::side_page(&self.intercept);
        }
        let offered = !self.traffic.page.places;
        offered.then(|| page::side_page(self.view == View::History))
    }

    fn side_entry(
        &self,
        id: &str,
        at: hexe_core::tree::NodeId,
        resolve: &mut Vec<(hexe_core::tree::NodeId, hexe_core::tree::ActionName, Action)>,
    ) -> Option<hexe_core::tree::NodeSpec> {
        if self.view == View::Intercept {
            return held_page::entry(&self.intercept, id, at, resolve);
        }
        page::entry(&self.page_src(), id, at, resolve)
    }

    fn side_focus(&mut self) -> bool {
        if self.view == View::Intercept {
            if self.intercept.queue().is_empty() {
                return false;
            }
            self.intercept.panes_mut().set_focus(intercept::QUEUE);
            return true;
        }
        if self.view != View::History || self.traffic.page.places || self.input.is_some() {
            return false;
        }
        if self.traffic.exchange {
            self.close_exchange();
        }
        self.panes.set_focus(HISTORY);
        self.traffic.page.keys = true;
        true
    }

    fn side_item<'a>(
        &'a self,
        id: &str,
        node: &'a crate::tree::Node,
        view: &'a crate::dispatch::View,
        cx: &'a RenderCx<'a>,
    ) -> Option<crate::ui::roles::bar::BarItem<'a>> {
        if self.view == View::Intercept {
            return held_page::item(&self.intercept, id, node, view, cx);
        }
        page::item(self.page_src(), id, node, view, cx)
    }

    fn panes(&self) -> &PaneSet {
        match self.view {
            View::Intercept => self.intercept.panes(),
            View::History => &self.panes,
            View::WebSockets => self.ws.panes(),
        }
    }

    fn panes_mut(&mut self) -> &mut PaneSet {
        match self.view {
            View::Intercept => self.intercept.panes_mut(),
            View::History => &mut self.panes,
            View::WebSockets => self.ws.panes_mut(),
        }
    }

    fn pane_rects(&self, area: Rect) -> Vec<Rect> {
        match self.view {
            View::Intercept => {
                let (_, body) = Self::split(area);
                intercept_render::pane_rects(&self.intercept, body)
            }
            View::History => self.rects(area).to_vec(),
            View::WebSockets => {
                let (_, body) = Self::split(area);
                WsView::rects(body).to_vec()
            }
        }
    }

    crate::tools::resizable_self!();
    crate::tools::marks_self!();
    crate::tools::lens_data_self!();
    crate::tools::lifecycle_self!();
    crate::tools::modal_self!();
    crate::tools::tutorial_self!();
    crate::tools::sources_self!();

    fn focus_at_edge(&self, forward: bool) -> bool {
        if self.view != View::History || self.input.is_some() {
            return false;
        }
        let order = self.lens_focus_order();
        let edge = if forward { order.last() } else { order.first() };
        edge == Some(&self.panes.focus())
    }

    fn focus_edge(&mut self, first: bool) {
        if self.view != View::History {
            return;
        }
        let order = self.lens_focus_order();
        let pane = if first { order.first() } else { order.last() };
        if let Some(p) = pane {
            self.panes.set_focus(*p);
        }
    }

    fn tree(&self) -> crate::dispatch::LensTree {
        // ST5: every view is drawn from its tree (Traffic, Held, sockets).
        match self.view {
            View::Intercept => return intercept_render::lens_tree(&self.intercept),
            View::WebSockets => return websockets::view::lens_tree(&self.ws),
            View::History => {}
        }
        // The tab id is only the rows' hit owner, never in the tree.
        super::traffic_view::lens_tree(&self.traffic_src(TabId(0)))
    }

    fn text_field(&mut self) -> Option<crate::ui::roles::field::TextField<'_>> {
        use crate::ui::roles::field::{help, TextField};
        match self.view {
            View::Intercept => return self.intercept.text_field(),
            View::WebSockets => return self.ws.text_field(),
            View::History => {}
        }
        match self.panes.focus() {
            HISTORY => match self.input.as_mut()? {
                Input::Filter(f) => Some(TextField::new(f, help::FILTER)),
            },
            pane if self.find_typing(pane) => self.bars.text_field(pane == RESPONSE),
            _ => None,
        }
    }

    fn pane_chain(&self, pane: usize) -> Vec<Context> {
        if self.view == View::Intercept {
            return self.intercept.pane_chain(pane);
        }
        if self.view == View::WebSockets {
            return self.ws.pane_chain(pane);
        }
        let inner = match pane {
            HISTORY if self.input.is_some() => {
                vec![Context::TextInput, Context::List, Context::History]
            }
            HISTORY => vec![Context::List, Context::History],
            // A find field of the pane's bottom bar has the keys.
            REQUEST | RESPONSE if self.find_typing(pane) => vec![Context::TextInput],
            REQUEST | RESPONSE => vec![Context::Editor],
            _ => Vec::new(),
        };
        let mut chain = inner;
        chain.push(Context::Proxy);
        chain
    }

    fn point_at(&mut self, at: &MouseAt, cx: &mut ToolCx) {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn HistoryApi);
        match (self.view, &at.target) {
            // A row: select it, as a click would.
            (
                View::History,
                Some(HitTarget::Row {
                    pane: HISTORY, row, ..
                }),
            ) => {
                // Selects only: a right press never toggles the peek
                // (UX-03-02's second click is a left click's).
                self.close_input(Close::Keep, api, cx.now());
                self.panes.set_focus(HISTORY);
                self.table.select(*row, api);
            }
            (View::History, Some(HitTarget::Pane { pane, .. })) if *pane != HISTORY => {
                let ed = self.loaded.as_mut().and_then(|l| match *pane {
                    REQUEST => Some(&mut l.request),
                    RESPONSE => l.response.as_mut(),
                    _ => None,
                });
                if let Some(ed) = ed {
                    ed.point_at(at.column, at.row);
                }
            }
            (View::WebSockets, Some(HitTarget::Row { .. })) => {
                let ws = ws_of(cx);
                let ws = ws.as_ref().map(|e| e as &dyn WsApi);
                self.ws.handle(&Action::Click(at.clone()), ws, cx);
            }
            (
                View::WebSockets,
                Some(HitTarget::Pane {
                    pane: websockets::MESSAGE,
                    ..
                }),
            ) => self.ws.point_at_editor(at.column, at.row),
            (View::Intercept, Some(HitTarget::Row { .. })) => {
                let icpt = intercept_of(cx);
                let icpt = icpt.as_ref().map(|a| a as &dyn InterceptApi);
                self.intercept.handle(&Action::Click(at.clone()), icpt, cx);
            }
            (
                View::Intercept,
                Some(HitTarget::Pane {
                    pane: pane @ (intercept::MESSAGE | intercept::ANSWERS),
                    ..
                }),
            ) => {
                self.intercept.panes_mut().set_focus(*pane);
                self.intercept.point_at_editor(*pane, at.column, at.row);
            }
            _ => {}
        }
        self.sync_record(api);
    }

    fn column_menu(&self) -> Option<(String, Menu)> {
        if self.view != View::History || self.input.is_some() {
            return None;
        }
        let (c, _) = self.table.sort();
        Some((c.header().to_owned(), self.header_menu(c)))
    }

    fn context_menu(&self, at: &MenuTarget) -> Option<Menu> {
        match self.view {
            View::History => self.history_menu(at),
            View::WebSockets => self.ws_menu(at),
            View::Intercept => {
                // The toolbar and sub-tab strip have no menu.
                if let MenuTarget::Pointer(p) = at {
                    p.target.as_ref().and_then(HitTarget::pane)?;
                }
                self.intercept_menu()
            }
        }
    }

    fn focused_editor(&self) -> Option<super::FocusedEditor<'_>> {
        let (editor, stem) = match self.view {
            View::Intercept => {
                let pane = self.intercept.panes().focus();
                if !matches!(pane, intercept::MESSAGE | intercept::ANSWERS) {
                    return None;
                }
                (self.intercept.shown_editor(pane)?, "intercepted")
            }
            View::History => {
                let loaded = self.loaded.as_ref()?;
                match self.panes.focus() {
                    // The brief view is not the editor (U4): its copy is the
                    // tool's own.
                    REQUEST if self.brief_focused() => return None,
                    REQUEST => (&loaded.request, "history-request"),
                    // The Render view hides the editor: nothing to copy
                    // or edit from there.
                    RESPONSE if self.render.rendering() => return None,
                    RESPONSE => (loaded.response.as_ref()?, "history-response"),
                    _ => return None,
                }
            }
            View::WebSockets => {
                if self.ws.panes().focus() != websockets::MESSAGE {
                    return None;
                }
                (self.ws.editor()?, "websocket-message")
            }
        };
        Some(super::FocusedEditor {
            editor,
            context: crate::config::EditorContext::Other,
            stem,
        })
    }

    fn hint_enabled(&self, action: &Action) -> bool {
        // UX-03-03 #2/#3: `F9 points` needs a request: the selected row's
        // (it opens the exchange) or the one shown.
        match action {
            Action::Insertion(crate::tools::insertion::InsertionCmd::Toggle) => {
                self.selected_record().is_some()
            }
            _ => true,
        }
    }

    fn focused_title(&self) -> &str {
        // Nothing held: there is no message to name.
        if self.view == View::Intercept && self.intercept.queue().is_empty() {
            return crate::shell::lens::Lens::Held.title();
        }
        let panes = self.panes();
        panes.specs().get(panes.focus()).map_or("", |s| s.title)
    }

    fn aimed(&self, action: &Action) -> Option<Action> {
        let id = self.intercept.current();
        let id = id.filter(|_| self.view == View::Intercept)?;
        match action {
            Action::Forward => Some(Action::Intercept(InterceptCmd::ForwardItem(id))),
            Action::Drop => Some(Action::Intercept(InterceptCmd::DropItem(id))),
            _ => None,
        }
    }

    fn hints(&self) -> &'static [Hint] {
        if self.view == View::Intercept {
            return self.intercept.hints();
        }
        if self.view == View::WebSockets {
            return self.ws.hints();
        }
        match self.panes.focus() {
            HISTORY => match self.input {
                Some(Input::Filter(_)) => FILTER_HINTS,
                // U5 (ST0): nothing recorded: no `Enter open`, no `/ filter`
                // over nothing; the next useful key is intercept.
                None if self.keys_on_page() => page::HINTS,
                None if self.history_empty() => EMPTY_HINTS,
                // Lens (U4, shell.md L12): `Enter open · v peek`.
                None if self.traffic.previewing() => super::peek::LIST_HINTS_WIDE,
                None if self.traffic.peek.open => super::peek::LIST_HINTS_PEEKING,
                None => super::peek::LIST_HINTS,
            },
            // UX-01-03: a rendering response in an opened exchange keeps
            // the way back (`Esc back` is never shortened).
            RESPONSE if self.render.rendering() && self.traffic.exchange => {
                super::peek::RENDERING_EXCHANGE_HINTS
            }
            RESPONSE if self.render.rendering() => RENDERING_HINTS,
            // Lens (U5 review): an exchange pane names the way back.
            REQUEST | RESPONSE if self.traffic.exchange || self.traffic.previewing() => {
                super::peek::EXCHANGE_HINTS
            }
            i => PANES.get(i).map_or(&[], |s| s.hints),
        }
    }

    fn handle(&mut self, action: &Action, cx: &mut ToolCx) -> super::Handled {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn HistoryApi);
        let icpt = intercept_of(cx);
        let icpt = icpt.as_ref().map(|a| a as &dyn InterceptApi);
        if let Some(h) = self.render_action(action, cx) {
            return h;
        }
        let handled = self.handle_apis(action, api, icpt, cx);
        self.sync_render(cx);
        handled
    }

    fn scroll_pane(&mut self, pane: usize, delta: i32, wheel: &Action, cx: &mut ToolCx) {
        if self.view == View::Intercept {
            if matches!(pane, intercept::QUEUE | intercept::MEMBERS) {
                self.intercept.scroll_list(pane, delta);
            } else {
                self.intercept.editor_action_in(pane, wheel, cx);
            }
            return;
        }
        if self.view == View::WebSockets {
            if pane == websockets::TABLE {
                self.ws.scroll_by(delta);
            } else {
                self.ws.editor_action(wheel, cx);
            }
            return;
        }
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn HistoryApi);
        if matches!(pane, super::peek::PANE_REQUEST | super::peek::PANE_RESPONSE) {
            // Lens (U4): the wheel over the peek scrolls it; focus stays.
            self.scroll_peek(pane, delta, wheel, cx);
        } else if pane == REQUEST && self.brief_focused() {
            self.brief_action(if delta < 0 {
                &Action::ScrollUp
            } else {
                &Action::ScrollDown
            });
        } else if pane == HISTORY {
            self.table.scroll_by(delta, api);
        } else if pane == RESPONSE && self.render.rendering() {
            self.render.wheel(delta, wheel);
        } else {
            self.editor_action(pane, wheel, cx);
        }
    }

    fn on_layout(&mut self, hits: &HitMap, index: TabId) -> bool {
        use crate::tools::traffic_view::SLOT_COLUMN;
        let mut changed = self.traffic.page.on_layout(hits, index);
        if self.view == View::WebSockets {
            return self.ws.on_layout(hits, index) || changed;
        }
        let mut rows_drawn = false;
        let mut preview = None;
        // Held: the view's area, its page on the left bar, its lists' rows.
        let (mut held, mut kinds_page) = (None, false);
        let (mut members, mut seen) = (None, None);
        self.traffic.one = hits
            .notes_for(index)
            .any(|(slot, _)| slot == super::traffic_view::SLOT_ONE);
        for (slot, note) in hits.notes_for(index) {
            match (slot, note) {
                (SLOT_PREVIEW, LayoutNote::Area(r)) => preview = Some(r),
                (slot, LayoutNote::Area(r))
                    if (SLOT_COLUMN..SLOT_COLUMN + HistoryColumn::ALL.len()).contains(&slot) =>
                {
                    let at = slot - SLOT_COLUMN + crate::tools::COLUMN_BOUNDARY;
                    if let Some(c) = lens_list::column_at(at) {
                        self.lens.note_drawn(c, r.width);
                    }
                }
                (SLOT_ROWS, LayoutNote::Area(r)) => {
                    // No engine here: a needed page is fetched on the next
                    // action, notice or tick (the redraw comes first).
                    changed |= self.table.set_view_rows(r.height, None);
                    self.rows_area = Some(r);
                    rows_drawn = true;
                }
                (SLOT_BODY, LayoutNote::Area(r)) => self.traffic.body = Some(r),
                (intercept::SLOT_QUEUE, LayoutNote::Area(r)) => {
                    changed |= self.intercept.set_queue_rows(r.height);
                    self.queue_area = Some(r);
                }
                (intercept::SLOT_EDITOR, LayoutNote::Editor(view)) => {
                    self.intercept.set_editor_view(view);
                }
                (intercept::SLOT_ANSWERS, LayoutNote::Editor(view)) => {
                    self.intercept.set_answers_view(view);
                }
                (intercept::SLOT_VIEW, LayoutNote::Area(r)) => held = Some(r),
                (intercept::SLOT_PAGE, LayoutNote::Area(_)) => kinds_page = true,
                (intercept::SLOT_MEMBERS, LayoutNote::Area(r)) => members = Some(r.height),
                (intercept::SLOT_SEEN, LayoutNote::Area(r)) => seen = Some(r.height),
                (pane, LayoutNote::Editor(view)) => {
                    if let Some(l) = self.loaded.as_mut() {
                        // The points' cells come from the layout of the last
                        // frame: once more when the text moved, as in Recast.
                        changed |= match pane {
                            REQUEST => l.request.set_view(view),
                            RESPONSE => l.response.as_mut().is_some_and(|ed| ed.set_view(view)),
                            _ => false,
                        };
                    }
                }
                _ => {}
            }
        }
        if let Some(area) = held {
            changed |= self.intercept.laid_out(area, kinds_page, members, seen);
        }
        // U4: the peek opened; the selected row sits in the middle of the
        // shorter list.
        if rows_drawn && std::mem::take(&mut self.traffic.recenter) {
            if let Some(sel) = self.table.selected() {
                self.table.scroll_to(sel, None);
                changed = true;
            }
        }
        // U3: facets are asked for once the list has been drawn (no pass
        // for a list nobody has seen).
        // The first time also draws again: the list's hints and its
        // newest-row cursor start then.
        if rows_drawn && !self.table.facets_wanted() {
            self.table.set_facets_wanted(true);
            changed = true;
        }
        if self.view == View::History {
            changed |= self.traffic.set_preview(preview);
            changed |= self.fit_views();
            // The bottom bars' hits follow the exchange shown.
            if let Some(l) = self.loaded.as_mut() {
                changed |= self.bars.sync(&mut l.request, l.response.as_mut());
            }
            changed |= self.keep_focus_kind();
            changed |= self.sync_numbers();
        }
        changed
    }

    fn on_engine(&mut self, notice: &EngineNotice, cx: &mut ToolCx) {
        // F5: what a bottom bar asked for (a find in a large message).
        if let (EngineNotice::Find { .. }, Some(l)) = (notice, self.loaded.as_mut()) {
            self.bars
                .on_engine(notice, &mut l.request, l.response.as_mut());
            return;
        }
        // E6: the decoded view this pane asked for.
        if let EngineNotice::DecodedView { request, view } = notice {
            let limit = view_limit(self.traffic.resp_view == super::peek::MsgView::Pretty);
            let ed = self.loaded.as_mut().and_then(|l| l.response.as_mut());
            self.decoded
                .on_decoded(*request, view.as_deref(), ed, limit);
        }
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn HistoryApi);
        self.on_notice(notice, api, cx.now());
        let icpt = intercept_of(cx);
        let icpt = icpt.as_ref().map(|a| a as &dyn InterceptApi);
        self.intercept.on_notice(notice, icpt, cx);
        let ws = ws_of(cx);
        self.ws
            .on_notice(notice, ws.as_ref().map(|e| e as &dyn WsApi));
        self.render.on_engine(notice);
        self.sync_render(cx);
        self.on_graph(notice);
        self.sync_enrich(cx);
        if let Some(text) = self.seek.take_note(&mut self.table) {
            cx.toast(text, ToastLevel::Info);
        }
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

impl crate::tools::Sources for Proxy {
    fn rule_test_source(&self) -> Option<crate::tools::settings::rules::Sample> {
        let l = self.loaded.as_ref()?;
        let s = &l.record.summary;
        let request = l
            .record
            .request_original
            .clone()
            .unwrap_or_else(|| l.record.request.clone());
        Some(crate::tools::settings::rules::Sample {
            request,
            target: target_of(s),
            label: format!(
                "{} {} {}",
                s.id,
                crate::ui::escape::escaped_text(&s.method),
                crate::ui::ellipsize(&crate::ui::escape::escaped_text(&s.url), 40)
            ),
        })
    }

    fn compare_source(&self, part: super::ComparePart) -> Option<super::CompareSource> {
        if self.view == View::Intercept {
            // The queue row (H3 UX #5): the current message as edited; the
            // message pane falls back to the focused editor.
            let icpt = &self.intercept;
            if part == super::ComparePart::Response || icpt.panes().focus() == intercept::MESSAGE {
                return None;
            }
            let kind = icpt.current_summary()?.kind;
            let what = match kind {
                hexe_core::intercept::InterceptKind::Request => "request",
                hexe_core::intercept::InterceptKind::Response => "response",
                _ => "WebSocket message",
            };
            return Some(super::CompareSource {
                bytes: icpt.current_loaded()?.current().clone(),
                label: format!("Intercept · {what}"),
                origin: None,
                pasted: false,
            });
        }
        if self.view != View::History {
            return None;
        }
        if self.panes.focus() != HISTORY {
            return self.message_compare_source(part);
        }
        let record = &self.selected_record()?.record;
        let id = record.summary.id;
        let (bytes, what) = match part {
            super::ComparePart::Request => (record.request.clone(), "request"),
            super::ComparePart::Response => (record.response.clone()?, "response"),
        };
        Some(super::CompareSource {
            bytes,
            label: format!("Proxy {id} · {what}"),
            origin: Some(super::CompareOrigin {
                id,
                source: Some(record.summary.source.clone()),
            }),
            pasted: false,
        })
    }

    fn graph_node(&self) -> Option<hexe_core::graph::view::EntityRef> {
        if self.view != View::History {
            return None;
        }
        // QA-1244: a param / cookie / value token selected in the request
        // editor pivots as its own node; otherwise the selected HTTP history
        // row is the transaction (request) node (M9b).
        if self.panes.focus() == REQUEST {
            if let Some(loaded) = self.loaded.as_ref() {
                if let Some(span) = loaded.request.selection() {
                    if let Some(node) =
                        hexe_core::graph::node_for_selection(loaded.request.message(), span)
                    {
                        return Some(hexe_core::graph::view::EntityRef::from_node(node));
                    }
                }
            }
        }
        self.table.selected_id().map(|id| {
            hexe_core::graph::view::EntityRef::Node(hexe_core::graph::NodeId::Request(id))
        })
    }

    fn graph_selection(&self) -> Option<super::GraphSelection> {
        // EG5 (spec P3): a param / cookie name selected in the request
        // editor resolves to that request's endpoint param, off the UI
        // thread; the request was sent to the record's host and port.
        if self.view != View::History || self.panes.focus() != REQUEST {
            return None;
        }
        let loaded = self.loaded.as_ref()?;
        let span = loaded.request.selection()?;
        let s = &loaded.record.summary;
        super::GraphSelection::of(
            loaded.request.message(),
            span,
            Some((s.host.clone(), s.port)),
        )
    }

    fn tag_target(&self) -> Option<crate::tags::TagTarget> {
        if self.view != View::History {
            return None;
        }
        // Mark rows (L22): the list's marks, not the exchange opened.
        if !self.marks.is_empty() && self.panes.focus() == HISTORY {
            let ids = self.marks.keys().copied().collect();
            return Some(crate::tags::TagTarget::rows(ids));
        }
        self.selected().map(crate::tags::TagTarget::row)
    }

    fn no_tag_target(&self) -> Option<&'static str> {
        match self.view {
            View::History => self.selected().is_none().then_some(page::NOTHING_TO_TAG),
            View::Intercept => Some("Forward it first · its row in Traffic takes tags"),
            View::WebSockets => Some("Sockets take no tags · tag the request that opened it"),
        }
    }

    fn origin_tags(&self) -> Vec<String> {
        let row = self.selected().filter(|_| self.view == View::History);
        row.map(|r| r.tags.clone()).unwrap_or_default()
    }

    fn tag_found(&self) -> Option<u32> {
        (!self.table.loading()).then_some(self.table.tag_picks)
    }

    fn filter_tag(&self) -> Option<String> {
        self.table.filter.one_tag()
    }

    fn render_source(&self) -> Option<crate::render_view::RenderSource> {
        let shown = self.view == View::History && self.panes.focus() == RESPONSE;
        shown.then(|| self.render.source()).flatten()
    }

    fn insertion_host(&mut self) -> Option<(super::PointsOn, &mut Editor)> {
        // Insertion mode attaches to the History detail's request pane (M6,
        // the "hover a request" home). Intercept editing is a follow-up.
        if self.view != View::History || self.panes.focus() != REQUEST {
            return None;
        }
        // The last record stays loaded until the selected row's is read: its
        // points would then stand over that one.
        let shown = self.loaded.as_ref()?.record.summary.id;
        if self.table.selected_id().is_some_and(|row| row != shown) {
            return None;
        }
        // QA-1724: the brief view does not draw the editor; the mode's
        // points need the raw bytes on screen.
        if self.brief_focused() {
            self.set_req_view(super::peek::MsgView::Raw);
        }
        self.bars.rest(false);
        let l = self.loaded.as_mut()?;
        Some((super::PointsOn::Row(shown), &mut l.request))
    }

    fn points_shown(&self) -> Option<super::PointsOn> {
        if self.view != View::History || self.panes.focus() != REQUEST {
            return None;
        }
        if self.brief_focused() || self.find_typing(REQUEST) {
            return None;
        }
        let shown = self.loaded.as_ref()?.record.summary.id;
        let row = self.table.selected_id();
        row.is_none_or(|row| row == shown)
            .then_some(super::PointsOn::Row(shown))
    }

    fn points_editor(&mut self, on: super::PointsOn) -> Option<&mut Editor> {
        let l = self.loaded.as_mut()?;
        (on == super::PointsOn::Row(l.record.summary.id)).then_some(&mut l.request)
    }

    fn insertion_target(&self) -> Option<Target> {
        match self.view {
            View::History => self.loaded.as_ref().map(|l| target_of(&l.record.summary)),
            _ => None,
        }
    }

    fn quick_cast_source(&self) -> Result<super::QuickCastSource, &'static str> {
        use super::{QuickCastSource, QUICK_CAST_NO_REQUEST};
        match self.view {
            // QC1: the History detail's request pane.
            View::History if self.panes.focus() == REQUEST => {
                let loaded = self.loaded.as_ref().ok_or(QUICK_CAST_NO_REQUEST)?;
                QuickCastSource::from_editor(
                    &loaded.request,
                    Some(target_of(&loaded.record.summary)),
                )
            }
            // QC1: the intercepted request as edited (never a response or a
            // WebSocket frame); the held message itself is not touched.
            View::Intercept if self.intercept.panes().focus() == intercept::MESSAGE => {
                let summary = self
                    .intercept
                    .current_summary()
                    .ok_or(QUICK_CAST_NO_REQUEST)?;
                if summary.kind != hexe_core::intercept::InterceptKind::Request {
                    return Err(QUICK_CAST_NO_REQUEST);
                }
                let loaded = self
                    .intercept
                    .current_loaded()
                    .ok_or(QUICK_CAST_NO_REQUEST)?;
                if loaded.current().as_bytes() != loaded.editor.message().as_bytes() {
                    // Too large to edit: the editor does not show the bytes.
                    return Err(QUICK_CAST_NO_REQUEST);
                }
                QuickCastSource::from_editor(&loaded.editor, Some(intercept::target_of(summary)))
            }
            _ => Err(QUICK_CAST_NO_REQUEST),
        }
    }

    fn save_source(&self) -> Option<crate::app::save_file::SaveSource> {
        // E7: the loaded row's record, whole (the viewers hold a cut).
        if self.view == View::Intercept {
            return self.intercept.save_source();
        }
        if self.view != View::History {
            return None;
        }
        let l = self.loaded.as_ref()?;
        Some(crate::app::save_file::SaveSource {
            request: Some(l.record.request.clone()),
            response: l.record.response.clone(),
            url: Some(l.record.summary.url.clone()),
            https: l.record.summary.scheme == hexe_core::net::Scheme::Https,
        })
    }

    fn scry_source(&self) -> Option<crate::scry::ScryItem> {
        // Traffic (the HTTP history detail): the loaded row's exchange, so
        // A can be a history row and B a Recast attempt (or the reverse).
        if self.view != View::History {
            return None;
        }
        let loaded = self.loaded.as_ref()?;
        let s = &loaded.record.summary;
        let status = s
            .status
            .map_or_else(|| "no response".to_owned(), |c| c.to_string());
        Some(crate::scry::ScryItem {
            label: format!("Traffic #{} · {status}", s.id.0),
            request: Some(loaded.request.message().clone()),
            response: loaded
                .response
                .as_ref()
                .map(|e| wire_shown(e, loaded.record.response.as_ref()))
                .filter(|m| !m.is_empty()),
            key: Some(format!("history:{}", s.id.0)),
        })
    }

    fn insertion_base_row(&self) -> Option<hexe_core::history::HistoryId> {
        match self.view {
            View::History => self.loaded.as_ref().map(|l| l.record.summary.id),
            _ => None,
        }
    }

    fn finding_source(&self) -> Result<FindingSource, &'static str> {
        use hexe_core::findings::{OriginKind, Side};
        if self.view == View::Intercept {
            // V3: the intercepted request as edited; a response alone has
            // no request to pin (HTTP history has the pair).
            let icpt = &self.intercept;
            let s = icpt.current_summary().ok_or(source::NO_SOURCE)?;
            if s.kind == hexe_core::intercept::InterceptKind::Response {
                return Err("response only");
            }
            let loaded = icpt.current_loaded().ok_or(source::LOADING)?;
            let msg = loaded.current().clone();
            let highlight = (icpt.panes().focus() == intercept::MESSAGE)
                .then(|| source::selection_highlight(&loaded.editor, Side::Request, msg.as_bytes()))
                .flatten();
            let host = columns::fit(&columns::clean(&s.host), 40);
            let src = FindingSource::new(
                source::SourceExchange::Bytes {
                    request: msg.clone(),
                    response: None,
                },
                msg.as_bytes(),
                s.target.clone(),
                OriginKind::History,
                format!("Intercept · {host}"),
            );
            return Ok(src.with_highlight(highlight));
        }
        // WebSocket messages are not HTTP exchanges (a later source).
        if self.view != View::History {
            return Err("not HTTP");
        }
        let row = self.selected().ok_or(source::NO_SOURCE)?;
        let loaded = self.selected_record();
        let focused = loaded.and_then(|l| match self.panes.focus() {
            REQUEST => Some((&l.request, Side::Request)),
            RESPONSE => l.response.as_ref().map(|e| (e, Side::Response)),
            _ => None,
        });
        Ok(source::from_history(
            row,
            loaded.map(|l| &*l.record),
            focused,
            "Proxy",
        ))
    }

    fn payload_note(&self) -> Option<String> {
        if self.view != View::Intercept {
            return None;
        }
        let host = self
            .intercept
            .current_summary()
            .map(|s| columns::fit(&columns::clean(&s.host), 24))
            .unwrap_or_default();
        Some(format!("Intercept · {host}"))
    }
}

impl crate::tools::TutorialFacts for Proxy {
    fn plain_filter_on_screen(&self) -> bool {
        self.view == View::History
            && !self.traffic.exchange
            && self.input.is_none()
            && self.table.filter.is_plain_text()
    }

    fn filter_field_open(&self) -> bool {
        self.view == View::History && matches!(self.input, Some(Input::Filter(_)))
    }

    fn peek_on_screen(&self) -> bool {
        self.view == View::History
            && !self.traffic.exchange
            && self.traffic.peek.open
            && self.traffic.form() == super::traffic_layout::Form::Peek
    }

    fn assets_hidden_on_screen(&self) -> bool {
        let t = &self.table;
        self.view == View::History
            && !self.traffic.exchange
            && t.filter.hides()
            && !t.filter.narrowed_by_hand()
            && matches!((t.matched(), t.total()), (Some(n), Some(m)) if n < m)
    }

    fn tutorial_facts(&self) -> crate::tutorial::check::ToolFacts {
        use crate::tutorial::check::{ListFacts, RowFact, Selected, ToolFacts};
        if self.view != View::History {
            return ToolFacts {
                view: match self.view {
                    View::Intercept => "held".into(),
                    _ => "sockets".into(),
                },
                ..ToolFacts::default()
            };
        }
        let t = &self.table;
        let view = if self.traffic.exchange {
            let mode = self.traffic.req_view.name();
            format!("exchange › {mode}")
        } else {
            String::new()
        };
        let row_fact = |r: &HistorySummary| RowFact {
            id: u64::try_from(r.id.0).ok(),
            status: r.status,
            path: r.url.clone(),
            expanded: false,
        };
        let rows = t
            .holds_whole_set()
            .then(|| t.cached_rows().map(row_fact).collect());
        let loaded = self
            .loaded
            .as_ref()
            .filter(|l| Some(l.record.summary.id) == t.selected_id());
        // UA2 QA: the focused message pane's view (the one `view.*` keys
        // switch); from the list, the request's.
        let shown_view = if self.panes.focus() == RESPONSE {
            self.traffic.resp_view
        } else {
            self.traffic.req_view
        };
        let msg_view = shown_view.name();
        ToolFacts {
            view,
            msg_view: Some(msg_view.to_owned()),
            selection: t.selected_row().map(|r| Selected {
                id: u64::try_from(r.id.0).ok(),
                label: r.url.clone(),
            }),
            list: Some(ListFacts {
                shown: t.matched(),
                total: t.total(),
                rows,
                editing: self.input.is_some(),
                query: self.table.filter.text.clone(),
                list_only: t.filter.hides() && !t.filter.narrowed_by_hand(),
                // A count or page in flight, or no count yet: a scripted
                // `nav.top` after a restore waits for a row (QA-TUT-1).
                loading: t.loading() || t.matched().is_none(),
            }),
            found_by_tag: t
                .filter
                .one_tag()
                .is_some_and(|tag| t.selected_row().is_some_and(|r| r.tags.contains(&tag))),
            request: loaded.map(|l| l.request.message().as_bytes().to_vec()),
            response: loaded.and_then(|l| {
                l.response.as_ref().map(|e| {
                    wire_shown(e, l.record.response.as_ref())
                        .as_bytes()
                        .to_vec()
                })
            }),
            ..ToolFacts::default()
        }
    }
}

/// The menu rows about the kind `g` of held message `s`, and who sent `s`.
fn kind_entries(
    v: &InterceptView,
    s: &hexe_core::intercept::InterceptSummary,
    g: &held::Group,
) -> Vec<Entry> {
    let n = v.waiting(&g.ids).count();
    let cmd = |c| Item::new(Action::Intercept(c));
    let of = |c, key| cmd(c).chord(Action::Intercept(key));
    let group = g.id;
    let upto = g.ids.last().copied().unwrap_or(s.id);
    let stops = v.stops_response(s.id);
    let passes = v.passing().rule_for(&g.kind).is_some();
    let request = s.kind == hexe_core::intercept::InterceptKind::Request;
    vec![
        Entry::Header(intercept_render::origin_text(s)),
        of(
            InterceptCmd::StopResponseOf {
                id: s.id,
                on: !stops,
            },
            InterceptCmd::StopResponse,
        )
        .label("Stop its response")
        .checked(stops)
        .enabled_if(request, A_RESPONSE)
        .into(),
        of(
            InterceptCmd::ForwardKindUpto { group, upto },
            InterceptCmd::ForwardKind,
        )
        .label(format!("Forward these {n}"))
        .enabled_if(n > 0, NO_ITEM)
        .into(),
        of(
            InterceptCmd::DropKindUpto { group, upto },
            InterceptCmd::DropKind,
        )
        .label(format!("Drop these {n}"))
        .enabled_if(n > 0, NO_ITEM)
        .into(),
        of(
            InterceptCmd::LetPassOf {
                kind: group,
                pass: !passes,
            },
            InterceptCmd::LetPass,
        )
        .label("Let this kind pass")
        .checked(passes)
        .into(),
        cmd(InterceptCmd::LetPassWider)
            .label("Let more pass…")
            .into(),
        cmd(InterceptCmd::Passes)
            .label("What passes by itself…")
            .into(),
    ]
}

impl crate::tools::Modal for Proxy {
    /// The edits that only live in this view (QA-3125).
    fn held(&self) -> Vec<String> {
        match self.intercept.kept_count() {
            0 => Vec::new(),
            1 => vec!["1 kept edit will be lost".into()],
            n => vec![format!("{n} kept edits will be lost")],
        }
    }

    fn on_dialog(&mut self, id: DialogId, confirmed: bool, cx: &mut ToolCx) {
        let Some(ids) = self.pending_delete.answer(id) else {
            return;
        };
        if !confirmed {
            // QA-1721: Cancel keeps the marked set (and so the mode).
            return;
        }
        // The marks were the delete's target: used, they go.
        for id in &ids {
            self.marks.remove(id);
        }
        let Some(engine) = cx.engine().cloned() else {
            cx.toast("History is not available yet", ToastLevel::Info);
            return;
        };
        let n = ids.len();
        HistoryApi::delete(&engine, ids);
        let s = if n == 1 { "" } else { "s" };
        cx.toast(format!("Deleted {n} history item{s}"), ToastLevel::Success);
    }
}

impl Proxy {
    /// UX-03-02: the second click's peek, once no double click came: as the
    /// action itself (a tutorial Press step sees it), on the row still
    /// selected, never over an opened exchange.
    fn peek_when_due(&mut self, now: Instant, cx: &mut ToolCx) {
        let Some((row, at)) = self.pending_peek else {
            return;
        };
        if now < at {
            return;
        }
        self.pending_peek = None;
        if self.table.selected() == Some(row)
            && !self.traffic.exchange
            && !self.traffic.previewing()
        {
            cx.request(AppRequest::Run(Box::new(Action::View(
                crate::action::ViewCmd::Peek,
            ))));
        }
    }
}

impl crate::tools::Lifecycle for Proxy {
    fn deadline(&self) -> Option<Instant> {
        [
            self.table.deadline(),
            self.intercept.deadline(),
            self.ws.deadline(),
            (self.view == View::History)
                .then(|| self.render.deadline())
                .flatten(),
            self.pending_peek.map(|(_, at)| at),
            self.loaded
                .as_ref()
                .and_then(|l| pretty_deadline(&l.request)),
            self.loaded
                .as_ref()
                .and_then(|l| l.response.as_ref())
                .and_then(pretty_deadline),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn on_tick(&mut self, now: Instant, cx: &mut ToolCx) {
        self.peek_when_due(now, cx);
        if let Some(l) = self.loaded.as_mut() {
            tick_pretty(&mut l.request);
            if let Some(ed) = l.response.as_mut() {
                tick_pretty(ed);
            }
        }
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn HistoryApi);
        self.table.on_tick(now, api);
        // B8: with the hide list on (the default) rows are counted by a
        // refresh, and its page may land before the lens first draws; the
        // untouched list still gets its cursor on the newest row (UX-01-07).
        self.table.select_newest_if_untouched(api);
        self.sync_record(api);
        self.render.on_tick(now, cx);
        self.sync_render(cx);
        let icpt = intercept_of(cx);
        self.intercept
            .on_tick(now, icpt.as_ref().map(|a| a as &dyn InterceptApi));
        let ws = ws_of(cx);
        self.ws.on_tick(now, ws.as_ref().map(|e| e as &dyn WsApi));
    }

    fn on_attach(&mut self, cx: &mut ToolCx) {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn HistoryApi);
        self.table.requery(api);
        if let Some(icpt) = intercept_of(cx) {
            self.intercept.attach(&icpt, cx);
        }
        self.render.attach(cx);
    }

    fn render_config(
        &mut self,
        enabled: bool,
        timeout: std::time::Duration,
        renderers: hexe_core::render::Choices,
        cx: &mut ToolCx,
    ) {
        self.render.configure(enabled, timeout, renderers, cx);
    }

    fn config_applied(&mut self, config: &std::sync::Arc<crate::config::Config>, cx: &mut ToolCx) {
        self.traffic.fold = config.settings.ui.fold_list();
        self.intercept
            .set_auto_length(config.settings.proxy.intercept_update_content_length);
        self.apply_traffic_layout(config.settings.ui.traffic_layout());
        // B8: the hide list of this view (the Logger has none). A fresh
        // view and a changed list start applied; the same list again keeps
        // the session's toggle.
        let list = config.settings.proxy.history_hide;
        if self.table.filter.set_hide_list(list) {
            let api = api_of(cx);
            self.table
                .requery(api.as_ref().map(|a| a as &dyn HistoryApi));
        }
    }

    fn on_hide(&mut self, cx: &mut ToolCx) {
        self.render.on_hidden(cx);
    }

    fn on_show(&mut self, cx: &mut ToolCx) {
        // §19: Traffic comes back with its page.
        self.traffic.page.places = false;
        // R5 QA-543: a render cancelled when the tab was left (on_hide)
        // is asked again when it comes back.
        self.render.attach(cx);
    }
}

impl crate::tools::LensData for Proxy {
    fn open_for_insertion(&mut self) -> bool {
        // UX-03-03 #2: `F9 points` from the list opens the selected row's
        // exchange on its request (one action, not a `focus one` refusal).
        if self.view != View::History || self.selected_record().is_none() {
            return false;
        }
        if !self.traffic.exchange {
            self.open_exchange();
            return true;
        }
        if self.panes.focus() != REQUEST {
            self.panes.set_focus(REQUEST);
            return true;
        }
        false
    }

    fn set_level(&mut self, level: crate::shell::levels::Level) {
        self.traffic.level = level;
    }

    fn traffic_layout(&self) -> Option<super::traffic_layout::TrafficLayout> {
        Some(self.traffic.layout)
    }

    fn set_traffic_layout(&mut self, layout: super::traffic_layout::TrafficLayout) {
        self.apply_traffic_layout(layout);
    }

    fn pop_top(&mut self) -> bool {
        if self.view != View::History {
            return false;
        }
        self.traffic.page.places = false;
        if self.traffic.exchange {
            self.close_exchange();
            return true;
        }
        if self.panes.focus() != HISTORY {
            self.panes.set_focus(HISTORY);
            return true;
        }
        false
    }

    fn drilled_in(&self) -> bool {
        self.view == View::History && self.traffic.exchange
    }
    fn space_tool_rows(&self) -> Vec<(Action, &'static str)> {
        // UX-03-02: the peek (and the view switch while one is open);
        // the peek exists under the lens shell only.
        super::peek::space_rows(
            self.traffic.peek.open,
            self.traffic.peek.open || self.traffic.exchange,
            &crate::tools::SCRY_SPACE_ROWS,
        )
    }

    fn exchange_line(
        &self,
        now: std::time::SystemTime,
    ) -> Option<crate::shell::exchange_line::ExchangeLine> {
        if self.view != View::History || !(self.traffic.exchange || self.traffic.previewing()) {
            return None;
        }
        let mut line = super::peek::exchange_line_of(
            self.shown_record().map(|l| &l.record.summary),
            self.table.selected_id(),
            now,
        )?;
        let tags = self.selected().map(|r| r.tags.as_slice());
        line.words = super::peek::exchange_words(tags.unwrap_or_default());
        Some(line)
    }

    fn goes_to_id(&self) -> bool {
        self.view == View::History
    }

    fn go_to_id(&mut self, id: HistoryId, cx: &mut ToolCx) -> super::GoTo {
        if self.view != View::History {
            return super::GoTo::Unsupported;
        }
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn HistoryApi);
        self.panes.set_focus(HISTORY);
        let found = self.seek.start(&mut self.table, id, api);
        self.sync_record(api);
        found
    }

    fn search_bodies(&mut self, cx: &mut ToolCx) -> bool {
        if self.view != View::History {
            return false;
        }
        self.table.filter.search_bodies = true;
        if !self.table.filter.text.trim().is_empty() {
            let api = api_of(cx);
            self.table
                .requery(api.as_ref().map(|a| a as &dyn HistoryApi));
        }
        self.open_filter();
        true
    }

    fn context_line<'a>(&'a self, cx: &RenderCx) -> crate::shell::context_line::ContextLine<'a> {
        render::context_line(self, cx)
    }

    fn strip_row(&self) -> bool {
        true
    }
}

impl crate::tools::Resizable for Proxy {
    fn split_panes(&self) -> &crate::tools::PaneSet {
        ToolView::panes(self)
    }

    fn split_panes_mut(&mut self) -> &mut crate::tools::PaneSet {
        ToolView::panes_mut(self)
    }

    // Resizable split panes (History view only; Intercept/WebSockets keep
    // their fixed layout). Boundary 0 = history/detail, 1 = request/response.
    // U5: a third ratio is the lens list's share of the list + exchange
    // columns (`0` = the width level's default, L3).
    // P-DE-14: then the set column widths, three numbers each.
    fn split_ratio(&self) -> Vec<u16> {
        let mut v = vec![
            self.detail_split.pct(),
            self.rr_split.pct(),
            self.traffic.list_pct.unwrap_or(0),
            self.traffic.rows_pct.unwrap_or(0),
        ];
        v.extend(self.lens.snapshot());
        v
    }

    fn restore_split_ratio(&mut self, ratio: &[u16]) {
        self.lens.restore(ratio.get(4..).unwrap_or_default());
        self.detail_split.apply(ratio.first().copied());
        self.rr_split.apply(ratio.get(1).copied());
        if let Some(p) = ratio.get(2) {
            self.traffic.list_pct = super::peek::list_pct(*p);
        }
        if let Some(p) = ratio.get(3) {
            self.traffic.rows_pct = super::traffic_layout::rows_pct(*p);
        }
    }

    fn split_boundary_horizontal(&self, boundary: usize, area: Rect) -> bool {
        if boundary >= crate::tools::COLUMN_BOUNDARY {
            return false;
        }
        if boundary == 0 {
            // E3: the `│` beside the exchange column; the peek's and the
            // pair's top rule otherwise.
            return self.traffic.form() != super::traffic_layout::Form::Side;
        }
        let (_, body) = Self::split(area);
        !self.rr_side_by_side(body)
    }

    fn resize_split(&mut self, boundary: usize, delta_cells: i32, area: Rect) {
        if self.view != View::History {
            return;
        }
        if let Some(c) = lens_list::column_at(boundary) {
            self.lens.resize(c, delta_cells);
            return;
        }
        if self.traffic.exchange {
            // An opened exchange: request │ response over the whole body
            // (`TrafficLens::rects`).
            if boundary == 1 {
                let (_, body) = Self::split(area);
                self.resize_pair(body, delta_cells);
            }
            return;
        }
        let r = self.lens_rects(area);
        match boundary {
            // U5: the list's `│` beside the exchange column; E3: the peek's
            // or the pair's top rule.
            0 => {
                if r.column.is_some() {
                    if let Some(pct) = super::peek::resize_list(
                        &r,
                        self.traffic.level,
                        self.traffic.list_pct,
                        delta_cells,
                    ) {
                        self.traffic.list_pct = Some(pct);
                    }
                } else if let Some(pct) = super::peek::resize_rows(&r, &self.traffic, delta_cells) {
                    self.traffic.rows_pct = Some(pct);
                }
            }
            // E3: the pair's request │ response.
            1 => {
                if let Some(lower) = r.below {
                    self.resize_pair(lower, delta_cells);
                }
            }
            _ => {}
        }
    }

    fn no_split_reason(&self) -> &'static str {
        super::peek::no_split_reason(&self.traffic)
    }

    fn reset_split(&mut self, boundary: usize) {
        match boundary {
            0 if self.traffic.form() == super::traffic_layout::Form::Side => {
                self.traffic.list_pct = None;
            }
            0 => self.traffic.rows_pct = None,
            1 => self.rr_split.reset(),
            b => {
                if let Some(c) = lens_list::column_at(b) {
                    self.lens.widths.remove(&c);
                }
            }
        }
    }

    fn saved_columns(&self) -> Option<Option<String>> {
        Some(self.lens.to_text())
    }

    fn apply_columns(&mut self, text: &str) {
        self.lens.apply_text(text);
    }

    fn resize_focused_split(&mut self, delta_cells: i32, area: Rect) {
        if self.view != View::History {
            return;
        }
        // The focused pane grows: the list or the exchange across the
        // list/exchange divider; request or response inside an opened
        // exchange.
        let list = self.panes.focus() == HISTORY;
        let (boundary, d) = if self.traffic.exchange {
            (
                1,
                if self.panes.focus() == REQUEST {
                    delta_cells
                } else {
                    -delta_cells
                },
            )
        } else if list {
            (0, delta_cells)
        } else {
            (0, -delta_cells)
        };
        self.resize_split(boundary, d, area);
    }

    fn toggle_split(&mut self) {
        if self.view == View::History {
            self.rr_cols = Some(!self.rr_cols.unwrap_or(true));
        }
    }

    // PL2: a hand-rolled layout, saved as its `orientation`/`ratio` pair.
    fn view_tree(&self, _view: usize) -> Option<&crate::tools::layout::LayoutTree> {
        None
    }

    fn view_tree_mut(&mut self, _view: usize) -> Option<&mut crate::tools::layout::LayoutTree> {
        None
    }

    fn split_persist(&self) -> (Option<Orientation>, Option<Vec<u16>>) {
        let orientation = self.rr_cols.map(|c| {
            if c {
                Orientation::Cols
            } else {
                Orientation::Rows
            }
        });
        let lens = self.traffic.list_pct;
        let rows = self.traffic.rows_pct;
        let ratio = (self.detail_split.value().is_some()
            || self.rr_split.value().is_some()
            || lens.is_some()
            || rows.is_some())
        .then(|| {
            let mut v = vec![self.detail_split.pct(), self.rr_split.pct()];
            // `0` = the default (E3: the fourth number needs the third).
            if lens.is_some() || rows.is_some() {
                v.push(lens.unwrap_or(0));
            }
            if let Some(p) = rows {
                v.push(p);
            }
            v
        });
        (orientation, ratio)
    }

    fn apply_split(&mut self, orientation: Option<Orientation>, ratio: Option<&[u16]>) {
        if let Some(o) = orientation {
            self.rr_cols = Some(matches!(o, Orientation::Cols));
        }
        if let Some(r) = ratio {
            self.detail_split.apply(r.first().copied());
            self.rr_split.apply(r.get(1).copied());
            if let Some(p) = r.get(2) {
                self.traffic.list_pct = super::peek::list_pct(*p);
            }
            if let Some(p) = r.get(3) {
                self.traffic.rows_pct = super::traffic_layout::rows_pct(*p);
            }
        }
    }
}

impl crate::tools::Marks for Proxy {
    fn marks_supported(&self) -> bool {
        self.view == View::History && self.panes.focus() == HISTORY && self.input.is_none()
    }

    fn marked_count(&self) -> usize {
        self.marks.len()
    }

    fn mark(&mut self, cmd: super::MarkCmd) -> Option<String> {
        use super::{MarkCmd, MARK_CAP};
        let epoch = self.mark_epoch_now();
        let url = |r: &HistorySummary| Marked {
            url: format!("{}{}", r.origin(), r.url),
            epoch,
        };
        match cmd {
            MarkCmd::Toggle => {
                let row = self.selected()?.clone();
                if self.marks.remove(&row.id).is_none() {
                    self.marks.insert(row.id, url(&row));
                }
                None
            }
            MarkCmd::All => {
                let mut over = false;
                let rows: Vec<(HistoryId, Marked)> =
                    self.table.cached_rows().map(|r| (r.id, url(r))).collect();
                for (id, u) in rows {
                    if self.marks.len() >= MARK_CAP && !self.marks.contains_key(&id) {
                        over = true;
                        continue;
                    }
                    self.marks.insert(id, u);
                }
                over.then(|| format!("Marked the first {MARK_CAP} rows · the cap"))
            }
            MarkCmd::Clear => {
                self.marks.clear();
                None
            }
        }
    }

    fn is_marked_row(&self, pane: usize, row: u64) -> bool {
        pane == HISTORY
            && self
                .table
                .row(row)
                .is_some_and(|r| self.marks.contains_key(&r.id))
    }

    fn marked_menu(&self) -> Option<Menu> {
        let n = self.marks.len();
        if n == 0 {
            return None;
        }
        let s = if n == 1 { "" } else { "s" };
        let colours: Vec<Entry> = Highlight::ALL
            .into_iter()
            .map(Some)
            .chain([None])
            .map(|h| highlight_item(h, None))
            .collect();
        let mut menu = Menu::new(vec![
            Submenu::new("Highlight", colours).into(),
            Item::new(Action::Tag(crate::tags::TagCmd::Edit))
                .label(format!("Tag {n} request{s}…"))
                .into(),
            Item::new(Action::CopyUrl)
                .label(format!("Copy {n} URL{s}"))
                .into(),
            Entry::Separator,
            Item::new(Action::History(HistoryAction::Delete))
                .label(format!("Delete {n} request{s}…"))
                .into(),
        ]);
        menu.title = Some(format!("Act on {n} marked"));
        Some(menu)
    }
}
