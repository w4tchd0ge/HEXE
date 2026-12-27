//! Proxy › WebSockets history (B5): every WebSocket message the proxy
//! relayed, with a viewer for the selected one. See
//! `docs/ux/websockets.md`.
//!
//! Two panes in reading order: **WebSockets history** (top: a filter bar,
//! a header and one row per message, oldest first) and **Message** (below:
//! the payload, read-only, as text or hex). The table mirrors the newest
//! [`ROW_LIMIT`] matching messages; new ones are appended as the store
//! announces them, and the view follows the newest row while it is shown.
//!
//! Keyboard (chain `[List, WebSockets, Proxy]`): `j`/`k`/arrows,
//! PgUp/PgDn, Home/End move the selection; Enter focuses the message; `/`
//! edits the text filter (payload or URL; Enter or Tab keeps it, Esc
//! restores); `t` cycles the direction, `m` the message type, `e` keeps
//! edited or dropped messages, `b` toggles hex, `x` clears the filters.
//! Mouse: click a row to select it (double-click opens the message), click
//! a chip to toggle it, click the filter text to edit it, the wheel
//! scrolls the hovered pane.

use std::time::Instant;

pub(crate) mod view;

use hexe_core::history::{WsKinds, WsMessageId, WsQuery, WsRecord, WsSummary};
use hexe_core::http::{HttpMessage, MessageKind};
use hexe_core::tree::SortDir;
use hexe_core::websocket::{Opcode, WsDirection};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::Frame;

use super::actions::{InterceptCmd, WsCol};
use super::columns;
use super::filter::LineInput;
use crate::action::Action;
use crate::editor::{Editor, EditorOptions, ViewMode};
use crate::engine::{EngineHandle, EngineNotice, RequestId};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::chord::Key;
use crate::keymap::{Context, KeyChord, Mods};
use crate::toast::ToastLevel;
use crate::tools::peek::MsgView;
use crate::tools::tab::TabId;
use crate::tools::{Hint, PaneSet, PaneSpec, RenderCx, Split, ToolCx, HINT_FILTER, HINT_INTERCEPT};
use crate::ui::roles::message::{Kind, Pane};
use crate::ui::roles::table::SortState;

/// Pane indices.
pub const TABLE: usize = 0;
/// The message viewer pane.
pub const MESSAGE: usize = 1;

/// Layout-note slots (distinct from the history and intercept ones; only
/// the shown view records notes).
pub const SLOT_WS_ROWS: usize = 20;
/// The message editor's slot.
pub const SLOT_WS_EDITOR: usize = 21;
/// Layout note: the lens body (U4: the peek's room; drawn under the lens).
pub const SLOT_WS_LENS: usize = 22;

/// Most rows mirrored (the newest matching messages).
pub const ROW_LIMIT: usize = 5000;

/// Payloads larger than this are shown cut (the editor works on the UI
/// thread).
const VIEW_LIMIT: usize = super::VIEW_LIMIT;

const WS_PANES: &[PaneSpec] = &[
    PaneSpec {
        title: "WebSockets history",
        context: Context::List,
        empty: &[
            "No WebSocket messages yet",
            "Open a page that uses WebSockets through {proxy.listener}",
            "{nav.context_menu} menu · intercept WebSocket messages",
            "{proxy.show_history} Traffic › proxy",
        ],
        hints: &[
            HINT_FILTER,
            Hint::new(Action::Intercept(InterceptCmd::WsDirection), "direction"),
            Hint::new(Action::Intercept(InterceptCmd::WsKind), "type"),
            HINT_INTERCEPT,
        ],
    },
    PaneSpec {
        title: "Message",
        context: Context::Editor,
        empty: &["No message selected", "Select one in WebSockets history"],
        hints: &[
            Hint::new(Action::Intercept(InterceptCmd::WsHex), "hex"),
            HINT_INTERCEPT,
        ],
    },
];

/// Hints while the filter field has focus.
const FILTER_HINTS: &[Hint] = &[
    crate::tools::hint_field_enter("apply"),
    Hint::new(Action::Cancel, "cancel"),
];

/// Lens table hints (U4): `Enter open · v peek`, then the classic ones.
const LENS_HINTS: &[Hint] = &[
    Hint::new(Action::Confirm, "open"),
    Hint::new(Action::View(crate::action::ViewCmd::Peek), "peek"),
    HINT_FILTER,
    Hint::new(Action::Intercept(InterceptCmd::WsDirection), "direction"),
    HINT_INTERCEPT,
];

/// [`LENS_HINTS`] while the peek is open.
const LENS_HINTS_PEEKING: &[Hint] = &[
    Hint::new(Action::Confirm, "open"),
    Hint::new(Action::View(crate::action::ViewCmd::Peek), "close peek"),
    HINT_FILTER,
    Hint::new(Action::Intercept(InterceptCmd::WsDirection), "direction"),
    HINT_INTERCEPT,
];

/// Placeholder of the empty filter field.
const FILTER_PLACEHOLDER: &str = "payload or URL text";

/// What the WebSockets view needs from the engine (a fake in tests).
pub trait WsApi {
    /// Runs a query; rows arrive as [`EngineNotice::WsPage`].
    fn query(&self, query: WsQuery) -> RequestId;
    /// Loads one message; it arrives as [`EngineNotice::WsRecord`].
    fn load(&self, id: WsMessageId) -> RequestId;
}

impl WsApi for EngineHandle {
    fn query(&self, query: WsQuery) -> RequestId {
        self.query_ws(query)
    }

    fn load(&self, id: WsMessageId) -> RequestId {
        self.load_ws(id)
    }
}

/// The table filters.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WsFilter {
    /// Only this direction.
    pub direction: Option<WsDirection>,
    /// Only these opcodes.
    pub kinds: WsKinds,
    /// Only edited or dropped messages.
    pub edited: bool,
    /// Payload or URL substring (ASCII case-insensitive).
    pub text: String,
}

impl WsFilter {
    /// True if any filter is set.
    pub fn is_active(&self) -> bool {
        self.direction.is_some()
            || self.kinds != WsKinds::All
            || self.edited
            || !self.text.trim().is_empty()
    }

    /// The store query for this filter.
    pub fn query(&self) -> WsQuery {
        let text = self.text.trim();
        WsQuery {
            direction: self.direction,
            kinds: self.kinds,
            text: (!text.is_empty()).then(|| text.to_owned()),
            edited_only: self.edited,
            limit: ROW_LIMIT,
            ..WsQuery::default()
        }
    }

    /// Whether `s` passes; `None` when only the store can tell (the text
    /// filter looks at payloads, which summaries do not carry).
    fn matches(&self, s: &WsSummary) -> Option<bool> {
        if self.direction.is_some_and(|d| d != s.direction)
            || (self.edited && !(s.edited || s.dropped))
        {
            return Some(false);
        }
        let control = s.opcode.is_control();
        match self.kinds {
            WsKinds::Data if control => return Some(false),
            WsKinds::Control if !control => return Some(false),
            _ => {}
        }
        if self.text.trim().is_empty() {
            Some(true)
        } else {
            None
        }
    }

    /// Direction chip label.
    fn direction_label(&self) -> &'static str {
        match self.direction {
            None => "both ways",
            Some(WsDirection::ToServer) => "→ server",
            Some(WsDirection::ToClient) => "← client",
        }
    }

    /// Type chip label.
    fn kinds_label(&self) -> &'static str {
        match self.kinds {
            WsKinds::All => "all types",
            WsKinds::Data => "data",
            WsKinds::Control => "control",
        }
    }
}

/// The loaded message and its viewer.
struct Loaded {
    record: Box<WsRecord>,
    /// The message role's pane over the payload (views `raw | hex`).
    pane: Pane,
}

impl std::fmt::Debug for Loaded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Loaded")
            .field("id", &self.record.summary.id)
            .finish_non_exhaustive()
    }
}

/// The viewer for `payload` (the role cuts it to its view cap): plain
/// bytes, as text or, with `hex`, as hex.
fn viewer(payload: &[u8], hex: bool) -> Pane {
    let mut pane = Pane::new(
        Kind::Bytes,
        EditorOptions {
            read_only: true,
            wrap: true,
            line_numbers: false,
            show_status: false,
            mode: ViewMode::Text,
            ..EditorOptions::default()
        },
    );
    pane.set_message(&HttpMessage::new(MessageKind::Request, payload.to_vec()));
    if hex {
        pane.set_view(MsgView::Hex);
    }
    pane
}

/// The WebSockets history view.
#[derive(Debug)]
pub struct WsView {
    panes: PaneSet,
    /// Mirrored rows, in the current sort (oldest first by default).
    rows: Vec<WsSummary>,
    /// The table's sort (roles-tables): (Id, ascending) by default, the
    /// order the mirror has always held.
    sort: SortState<WsCol>,
    /// The last query returned [`ROW_LIMIT`] rows: older ones exist.
    capped: bool,
    selected: Option<WsMessageId>,
    /// First shown row.
    top: usize,
    view_rows: u16,
    filter: WsFilter,
    input: Option<LineInput>,
    filter_before: String,
    /// Query in flight.
    query: Option<RequestId>,
    /// Matching arrivals while [`Self::query`] was in flight (newest
    /// [`ROW_LIMIT`]). Notices and pages travel separately, so a page can
    /// land after notices for rows newer than its snapshot; those are
    /// appended to the page instead of vanishing with the old mirror.
    arrived: Vec<WsSummary>,
    /// Asked at least once.
    queried: bool,
    /// Re-query when the one in flight returns.
    stale: bool,
    /// Re-query at this time (text filter typing, debounced).
    due: Option<Instant>,
    error: Option<String>,
    loaded: Option<Loaded>,
    load: Option<(RequestId, WsMessageId)>,
    load_error: Option<(WsMessageId, String)>,
    /// `b` / `alt+t` override of the default (binary messages in hex,
    /// everything else as text), for as long as the view lives.
    hex_override: Option<bool>,
    rows_area: Option<Rect>,
    /// Lens shell (U4): the message pane shows as a peek under the table
    /// (`v`, Enter); closed, the table takes the whole body.
    peek: bool,
    /// The body in the last frame that drew it (`None` before the first):
    /// whether a peek fits.
    lens_body: Option<Rect>,
}

impl Default for WsView {
    fn default() -> Self {
        Self {
            panes: PaneSet::new(WS_PANES, Split::Rows(&[55, 45])),
            rows: Vec::new(),
            sort: SortState {
                column: WsCol::Id,
                dir: SortDir::Asc,
            },
            capped: false,
            selected: None,
            top: 0,
            view_rows: 10,
            filter: WsFilter::default(),
            input: None,
            filter_before: String::new(),
            query: None,
            arrived: Vec::new(),
            queried: false,
            stale: false,
            due: None,
            error: None,
            loaded: None,
            load: None,
            load_error: None,
            hex_override: None,
            rows_area: None,
            peek: false,
            lens_body: None,
        }
    }
}

/// Typing pause before the text filter queries.
const TEXT_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(150);

/// The row order for `sort` (roles-tables): the column's ascending value,
/// then the mirror's own order — message id ascending, oldest first — as
/// the tiebreak; descending reverses the whole order. `Id`'s key is the id
/// itself, so the default (Id, ascending) is the order the mirror has
/// always held exactly.
fn cmp_ws(sort: SortState<WsCol>, a: &WsSummary, b: &WsSummary) -> std::cmp::Ordering {
    let by_id = a.id.cmp(&b.id);
    let asc = match sort.column {
        WsCol::Id => by_id,
        WsCol::Conn => a.entry.cmp(&b.entry).then(by_id),
        WsCol::Dir => a.direction.cmp(&b.direction).then(by_id),
        WsCol::Type => a.opcode.name().cmp(&b.opcode.name()).then(by_id),
        WsCol::Length => a.length.cmp(&b.length).then(by_id),
        WsCol::Time => a.time.cmp(&b.time).then(by_id),
        WsCol::Flags => flags(a).cmp(&flags(b)).then(by_id),
        WsCol::Url => a.url.cmp(&b.url).then(by_id),
    };
    match sort.dir {
        SortDir::Asc => asc,
        SortDir::Desc => asc.reverse(),
    }
}

/// The sockets table through the shared list navigation (roles-tables
/// §2.2). The api rides along because selecting a row syncs its record,
/// and tests hand the api in as a parameter, not through cx.
struct TableNav<'a> {
    view: &'a mut WsView,
    api: Option<&'a dyn WsApi>,
}

impl crate::tools::list_nav::ListNav for TableNav<'_> {
    fn nav_len(&self) -> usize {
        self.view.rows.len()
    }

    fn nav_selected(&self) -> Option<usize> {
        self.view.selected_index()
    }

    fn nav_select(&mut self, i: usize, _cx: &mut ToolCx) {
        self.view.select(i, self.api);
    }
}

impl WsView {
    /// Panes.
    pub fn panes(&self) -> &PaneSet {
        &self.panes
    }

    /// Panes, mutably.
    pub fn panes_mut(&mut self) -> &mut PaneSet {
        &mut self.panes
    }

    /// Mirrored rows, oldest first.
    #[cfg(test)]
    pub fn rows(&self) -> &[WsSummary] {
        &self.rows
    }

    /// The filters.
    pub fn filter(&self) -> &WsFilter {
        &self.filter
    }

    /// Sets the rows shown (tests: a short tree window).
    #[cfg(test)]
    pub fn set_view_rows_for_test(&mut self, rows: u16) {
        self.view_rows = rows;
    }

    /// The selected row's index.
    pub fn selected_index(&self) -> Option<usize> {
        let id = self.selected?;
        self.rows.iter().position(|r| r.id == id)
    }

    /// The selected row.
    pub fn selected_row(&self) -> Option<&WsSummary> {
        self.rows.get(self.selected_index()?)
    }

    /// Sorts the mirrored rows by `col` (again on the same column
    /// reverses), keeping the selection — an id — on its row and it on
    /// screen. In-memory: the store query is untouched.
    pub fn sort_by(&mut self, col: WsCol) {
        self.sort.sort_by(col);
        self.sort_rows();
        if let Some(i) = self.selected_index() {
            self.ensure_visible(i);
        }
    }

    /// Re-orders the mirrored rows by the current sort (stable).
    fn sort_rows(&mut self) {
        let sort = self.sort;
        self.rows.sort_by(|a, b| cmp_ws(sort, a, b));
    }

    /// Drops the oldest messages over [`ROW_LIMIT`], wherever they sort
    /// (under the default id sort that is the front, as before), in one
    /// pass.
    fn trim_to_cap(&mut self) {
        let over = self.rows.len().saturating_sub(ROW_LIMIT);
        if over == 0 {
            return;
        }
        let mut ids: Vec<WsMessageId> = self.rows.iter().map(|r| r.id).collect();
        let (_, cut, _) = ids.select_nth_unstable(over - 1);
        let cut = *cut;
        let above = self
            .rows
            .iter()
            .take(self.top)
            .filter(|r| r.id <= cut)
            .count();
        self.top = self.top.saturating_sub(above);
        self.rows.retain(|r| r.id > cut);
        self.capped = true;
    }

    /// The loaded record of the selected row.
    pub fn selected_record(&self) -> Option<&WsRecord> {
        let id = self.selected?;
        self.loaded
            .as_ref()
            .filter(|l| l.record.summary.id == id)
            .map(|l| &*l.record)
    }

    /// The selected row's viewer, once loaded.
    pub fn editor(&self) -> Option<&Editor> {
        let id = self.selected?;
        self.loaded
            .as_ref()
            .filter(|l| l.record.summary.id == id)
            .map(|l| l.pane.editor())
    }

    /// The selected row's viewer as the message role's pane.
    pub fn pane(&self) -> Option<&Pane> {
        let id = self.selected?;
        self.loaded
            .as_ref()
            .filter(|l| l.record.summary.id == id)
            .map(|l| &l.pane)
    }

    /// True while the message is shown as hex: binary messages by
    /// default (as the editor shows binary bodies), unless overridden.
    pub fn hex(&self) -> bool {
        let binary = self
            .loaded
            .as_ref()
            .is_some_and(|l| l.record.summary.opcode == Opcode::Binary);
        self.hex_for(binary)
    }

    fn hex_for(&self, binary: bool) -> bool {
        self.hex_override.unwrap_or(binary)
    }

    /// The pane areas inside the view's body: table on top, message below.
    pub fn rects(body: Rect) -> [Rect; 2] {
        let [top, bottom] =
            Layout::vertical([Constraint::Percentage(55), Constraint::Percentage(45)]).areas(body);
        [top, bottom]
    }

    /// Lens shell (U4): the table and, when the peek is open and fits, the
    /// message pane under it (sized as the Traffic peek).
    pub fn lens_rects(&self, body: Rect) -> (Rect, Option<Rect>) {
        match self.peek.then(|| crate::tools::peek::split(body)).flatten() {
            Some((list, peek)) => (list, Some(peek)),
            None => (body, None),
        }
    }

    /// Lens (U4): opens or closes the message peek; `Err` is the toast.
    fn toggle_peek(&mut self) -> Result<(), &'static str> {
        if self.peek {
            self.peek = false;
            self.panes.set_focus(TABLE);
            return Ok(());
        }
        if self
            .lens_body
            .is_some_and(|b| crate::tools::peek::content_rows(b.height).is_none())
        {
            return Err("Too short for a peek");
        }
        self.peek = true;
        Ok(())
    }

    /// The one-line text field with the keys.
    pub fn text_field(&mut self) -> Option<crate::ui::roles::field::TextField<'_>> {
        use crate::ui::roles::field::{help, TextField};
        if self.panes.focus() == TABLE {
            return self.input.as_mut().map(|f| TextField::new(f, help::SEARCH));
        }
        let id = self.selected?;
        self.loaded
            .as_mut()
            .filter(|l| l.record.summary.id == id)?
            .pane
            .text_field()
    }

    /// Focus chain of `pane`.
    pub fn pane_chain(&self, pane: usize) -> Vec<Context> {
        let mut chain = match pane {
            TABLE if self.input.is_some() => {
                vec![Context::TextInput, Context::List, Context::WebSockets]
            }
            TABLE => vec![Context::List, Context::WebSockets],
            // The viewer's find field has the keys.
            _ if self.pane().is_some_and(Pane::typing) => {
                vec![Context::TextInput, Context::WsMessage]
            }
            _ => vec![Context::Editor, Context::WsMessage],
        };
        chain.push(Context::Proxy);
        chain
    }

    /// Status-bar hints for the focused pane.
    pub fn hints(&self) -> &'static [Hint] {
        match self.panes.focus() {
            TABLE if self.input.is_some() => FILTER_HINTS,
            TABLE if self.peek => LENS_HINTS_PEEKING,
            // Nothing yet: the table's own hints, no `Enter open`.
            TABLE if self.rows.is_empty() => WS_PANES.get(TABLE).map_or(LENS_HINTS, |s| s.hints),
            TABLE => LENS_HINTS,
            i => WS_PANES.get(i).map_or(&[], |s| s.hints),
        }
    }

    // ---- engine -------------------------------------------------------------

    /// Queries once the view is first shown.
    pub fn sync(&mut self, api: Option<&dyn WsApi>) {
        if !self.queried {
            self.requery(api);
        }
    }

    /// Re-runs the query now (or when the one in flight returns).
    pub fn requery(&mut self, api: Option<&dyn WsApi>) {
        let Some(api) = api else { return };
        self.due = None;
        if self.query.is_some() {
            self.stale = true;
            return;
        }
        self.queried = true;
        self.stale = false;
        self.arrived.clear();
        self.query = Some(api.query(self.filter.query()));
    }

    /// True if the table shows its last rows (new ones keep it there).
    fn at_end(&self) -> bool {
        self.top + usize::from(self.view_rows) >= self.rows.len()
    }

    fn scroll_to_end(&mut self) {
        self.top = self.rows.len().saturating_sub(usize::from(self.view_rows));
    }

    /// Engine notices.
    pub fn on_notice(&mut self, notice: &EngineNotice, api: Option<&dyn WsApi>) {
        // What the viewer asked for (its bottom bar's find).
        if let (EngineNotice::Find { .. }, Some(l)) = (notice, self.loaded.as_mut()) {
            l.pane.on_engine(notice);
            return;
        }
        match notice {
            EngineNotice::WsAdded(s) => {
                if !self.queried {
                    return;
                }
                match self.filter.matches(s) {
                    Some(true) => {
                        let follow = self.at_end();
                        if !self.rows.iter().any(|r| r.id == s.id) {
                            // Insert at the sorted position (at the end
                            // under the default id sort, where the message
                            // is the newest).
                            let sort = self.sort;
                            let at = self.rows.partition_point(|r| {
                                cmp_ws(sort, r, s) != std::cmp::Ordering::Greater
                            });
                            self.rows.insert(at, (**s).clone());
                        }
                        if self.query.is_some() {
                            self.arrived.push((**s).clone());
                            if self.arrived.len() > ROW_LIMIT {
                                let extra = self.arrived.len() - ROW_LIMIT;
                                self.arrived.drain(..extra);
                            }
                        }
                        self.trim_to_cap();
                        if follow {
                            self.scroll_to_end();
                        }
                    }
                    Some(false) => {}
                    None => self.requery(api),
                }
            }
            EngineNotice::WsPage { request, result } => {
                if self.query != Some(*request) {
                    return;
                }
                self.query = None;
                match result {
                    Ok(rows) => {
                        self.error = None;
                        self.capped = rows.len() >= ROW_LIMIT;
                        let follow = self.at_end();
                        self.rows = rows.iter().rev().cloned().collect();
                        // Rows announced after the page's snapshot was taken.
                        for s in std::mem::take(&mut self.arrived) {
                            if self.rows.last().is_none_or(|l| l.id < s.id) {
                                self.rows.push(s);
                            }
                        }
                        self.sort_rows();
                        self.trim_to_cap();
                        if follow || self.top >= self.rows.len() {
                            self.scroll_to_end();
                        }
                    }
                    Err(e) => self.error = Some(e.clone()),
                }
                self.arrived.clear();
                if self.stale {
                    self.requery(api);
                }
            }
            EngineNotice::WsRecord { request, result } => {
                let Some((rid, id)) = self.load else { return };
                if rid != *request {
                    return;
                }
                self.load = None;
                match result {
                    Ok(Some(rec)) => {
                        let binary = rec.summary.opcode == Opcode::Binary;
                        let pane = viewer(&rec.payload, self.hex_for(binary));
                        self.loaded = Some(Loaded {
                            record: rec.clone(),
                            pane,
                        });
                    }
                    Ok(None) => self.load_error = Some((id, "This message was deleted".into())),
                    Err(e) => self.load_error = Some((id, e.clone())),
                }
            }
            // Deletes and lost notices: mirror again.
            EngineNotice::HistoryChanged { .. } | EngineNotice::Resync(_) if self.queried => {
                self.requery(api);
            }
            _ => return,
        }
        self.sync_record(api);
    }

    /// Loads the selected row's record when it is not the one shown.
    pub fn sync_record(&mut self, api: Option<&dyn WsApi>) {
        let (Some(api), Some(want)) = (api, self.selected) else {
            return;
        };
        if self.load.is_some()
            || self.loaded.as_ref().map(|l| l.record.summary.id) == Some(want)
            || self.load_error.as_ref().is_some_and(|(id, _)| *id == want)
            || self.selected_index().is_none()
        {
            return;
        }
        self.load_error = None;
        self.load = Some((api.load(want), want));
    }

    /// When a debounced query is due.
    pub fn deadline(&self) -> Option<Instant> {
        self.due
    }

    /// Runs a due query.
    pub fn on_tick(&mut self, now: Instant, api: Option<&dyn WsApi>) {
        if self.due.is_some_and(|d| now >= d) {
            self.requery(api);
        }
        self.sync_record(api);
    }

    // ---- selection ----------------------------------------------------------

    fn select(&mut self, i: usize, api: Option<&dyn WsApi>) {
        let Some(r) = self.rows.get(i) else { return };
        self.selected = Some(r.id);
        self.ensure_visible(i);
        self.sync_record(api);
    }

    fn ensure_visible(&mut self, i: usize) {
        let rows = usize::from(self.view_rows.max(1));
        if i < self.top {
            self.top = i;
        } else if i >= self.top + rows {
            self.top = i + 1 - rows;
        }
    }

    fn move_by(&mut self, d: isize, api: Option<&dyn WsApi>) {
        if self.rows.is_empty() {
            return;
        }
        let last = self.rows.len() - 1;
        let i = match self.selected_index() {
            Some(i) => i.saturating_add_signed(d).min(last),
            // First ↑ takes the last row, ↓ the first shown.
            None if d < 0 => last.min(self.top + usize::from(self.view_rows).saturating_sub(1)),
            None => self.top.min(last),
        };
        self.select(i, api);
    }

    /// Scrolls the table by `delta` rows without moving the selection.
    pub fn scroll_by(&mut self, delta: i32) {
        let max = self.rows.len().saturating_sub(usize::from(self.view_rows));
        let d = isize::try_from(delta).unwrap_or(0);
        self.top = self.top.saturating_add_signed(d).min(max);
    }

    // ---- commands -----------------------------------------------------------

    /// A WebSockets view command.
    pub fn command(&mut self, cmd: InterceptCmd, api: Option<&dyn WsApi>, cx: &mut ToolCx) {
        match cmd {
            InterceptCmd::WsDirection => {
                self.filter.direction = match self.filter.direction {
                    None => Some(WsDirection::ToServer),
                    Some(WsDirection::ToServer) => Some(WsDirection::ToClient),
                    Some(WsDirection::ToClient) => None,
                };
            }
            InterceptCmd::WsKind => {
                self.filter.kinds = match self.filter.kinds {
                    WsKinds::All => WsKinds::Data,
                    WsKinds::Data => WsKinds::Control,
                    WsKinds::Control => WsKinds::All,
                };
            }
            InterceptCmd::WsEditedOnly => self.filter.edited = !self.filter.edited,
            InterceptCmd::WsClearFilters => {
                if !self.filter.is_active() {
                    cx.toast("No filters to clear", ToastLevel::Info);
                    return;
                }
                self.filter = WsFilter::default();
                self.filter_before.clear();
                if self.input.is_some() {
                    self.input = Some(LineInput::default());
                }
            }
            InterceptCmd::WsHex => {
                let hex = !self.hex();
                self.hex_override = Some(hex);
                if let Some(l) = self.loaded.as_mut() {
                    l.pane
                        .set_view(if hex { MsgView::Hex } else { MsgView::Raw });
                }
                return;
            }
            InterceptCmd::WsSortBy(col) => {
                // In-memory: the store query is untouched.
                self.sort_by(col);
                return;
            }
            _ => return,
        }
        self.requery(api);
    }

    fn open_filter(&mut self) {
        self.panes.set_focus(TABLE);
        self.filter_before = self.filter.text.clone();
        self.input = Some(LineInput::with_text(&self.filter.text));
    }

    /// Closes the filter field: `cancel` restores the text it opened with.
    fn close_filter(&mut self, cancel: bool, api: Option<&dyn WsApi>) {
        if self.input.take().is_none() {
            return;
        }
        if cancel {
            self.filter.text = std::mem::take(&mut self.filter_before);
            self.requery(api);
        } else if self.due.is_some() {
            self.requery(api);
        }
    }

    fn filter_key(&mut self, chord: &KeyChord, api: Option<&dyn WsApi>, now: Instant) -> bool {
        if chord.mods == Mods::NONE {
            match chord.key {
                Key::Enter => {
                    self.close_filter(false, api);
                    return true;
                }
                Key::Up | Key::Down => {
                    self.move_by(if chord.key == Key::Up { -1 } else { 1 }, api);
                    return true;
                }
                _ => {}
            }
        }
        let Some(field) = self.input.as_mut() else {
            return false;
        };
        match field.key(chord) {
            Some(changed) => {
                if changed {
                    self.filter.text = field.text().to_owned();
                    self.due = Some(now + TEXT_DEBOUNCE);
                }
                true
            }
            None => false,
        }
    }

    /// Handles `action` in the view; false if it does not apply.
    pub fn handle(&mut self, action: &Action, api: Option<&dyn WsApi>, cx: &mut ToolCx) -> bool {
        match action {
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => {
                let double = !matches!(action, Action::Click(_));
                return match at.target {
                    Some(HitTarget::Row {
                        pane: TABLE, row, ..
                    }) => {
                        self.close_filter(false, api);
                        self.panes.set_focus(TABLE);
                        self.select(usize::try_from(row).unwrap_or(usize::MAX), api);
                        if double {
                            self.peek = true;
                            self.panes.set_focus(MESSAGE);
                        }
                        true
                    }
                    Some(HitTarget::Pane { pane: TABLE, .. }) => {
                        self.close_filter(false, api);
                        self.panes.set_focus(TABLE);
                        true
                    }
                    Some(HitTarget::Pane { pane: MESSAGE, .. }) => {
                        self.close_filter(false, api);
                        self.panes.set_focus(MESSAGE);
                        self.editor_action(action, cx);
                        true
                    }
                    _ => false,
                };
            }
            Action::Drag { from, .. } | Action::DragEnd { from, .. } => {
                if let Some(HitTarget::Pane { pane: MESSAGE, .. }) = from.target {
                    self.editor_action(action, cx);
                    return true;
                }
                return false;
            }
            Action::View(crate::action::ViewCmd::Peek) => {
                if let Err(why) = self.toggle_peek() {
                    cx.toast(why, ToastLevel::Info);
                }
                return true;
            }
            // The message role's switch over plain bytes: raw and hex.
            Action::View(crate::action::ViewCmd::Raw | crate::action::ViewCmd::Hex)
            | Action::MessageView { .. } => {
                self.editor_action(action, cx);
                return true;
            }
            // A press on the viewer's bottom bar: the keys go there.
            Action::PaneFind { .. } => {
                self.close_filter(false, api);
                self.panes.set_focus(MESSAGE);
                self.editor_action(action, cx);
                return true;
            }
            Action::View(_) => {
                cx.toast("A WebSocket message has no brief view", ToastLevel::Info);
                return true;
            }
            Action::FocusNext | Action::FocusPrev if !self.peek => {
                self.close_filter(false, api);
                return true;
            }
            Action::FocusNext | Action::FocusPrev => {
                self.close_filter(false, api);
                if *action == Action::FocusNext {
                    self.panes.focus_next();
                } else {
                    self.panes.focus_prev();
                }
                return true;
            }
            _ => {}
        }
        match self.panes.focus() {
            TABLE if self.input.is_some() => match action {
                Action::Key(chord) => self.filter_key(chord, api, cx.now()),
                Action::Paste(text) => {
                    let first = text.lines().next().unwrap_or_default();
                    if let Some(f) = self.input.as_mut() {
                        f.insert_str(first);
                        self.filter.text = f.text().to_owned();
                        self.due = Some(cx.now() + TEXT_DEBOUNCE);
                    }
                    true
                }
                Action::Cancel => {
                    self.close_filter(true, api);
                    true
                }
                Action::Confirm => {
                    self.close_filter(false, api);
                    true
                }
                _ => false,
            },
            TABLE => {
                let page = i32::from(self.view_rows.max(1));
                match action {
                    Action::ScrollUp
                    | Action::ScrollDown
                    | Action::PageUp
                    | Action::PageDown
                    | Action::ScrollTop
                    | Action::ScrollBottom => {
                        // Home/End/page through the shared list navigation
                        // (roles-tables §2.2); the record sync rides in
                        // TableNav.
                        return crate::tools::list_nav::handle_list_nav(
                            &mut TableNav { view: self, api },
                            action,
                            page,
                            cx,
                        ) == crate::tools::Handled::Yes;
                    }
                    Action::Search => self.open_filter(),
                    Action::Confirm if self.selected.is_some() => {
                        // Lens (U4): the message opens as the peek.
                        self.peek = true;
                        self.panes.set_focus(MESSAGE);
                    }
                    // Lens (U4): Esc closes the peek.
                    Action::Cancel if self.peek => {
                        self.peek = false;
                    }
                    _ => return false,
                }
                true
            }
            _ => {
                if *action == Action::Search {
                    self.open_filter();
                    return true;
                }
                if self.editor_action(action, cx) {
                    return true;
                }
                // Lens (U4): Esc from the message goes back to the table.
                if *action == Action::Cancel {
                    self.panes.set_focus(TABLE);
                    return true;
                }
                false
            }
        }
    }

    /// Hands `action` to the message viewer; false if it ignored it.
    pub fn editor_action(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        let Some(id) = self.selected else {
            return false;
        };
        let Some(l) = self.loaded.as_mut().filter(|l| l.record.summary.id == id) else {
            return false;
        };
        let took = l.pane.handle(action, cx);
        // `view.hex` / `view.raw` and the hex toggle are one setting: the
        // next message opens the way this one is shown.
        if took && matches!(action, Action::View(_) | Action::MessageView { .. }) {
            self.hex_override = Some(l.pane.view() == MsgView::Hex);
        }
        took
    }

    /// Points the viewer's caret (right click).
    pub fn point_at_editor(&mut self, col: u16, row: u16) {
        if let Some(l) = self.loaded.as_mut() {
            l.pane.point_at(col, row);
        }
    }

    /// Layout feedback.
    pub fn on_layout(&mut self, hits: &HitMap, index: TabId) -> bool {
        let mut changed = false;
        let mut lens = None;
        for (slot, note) in hits.notes_for(index) {
            match (slot, note) {
                (SLOT_WS_ROWS, LayoutNote::Area(r)) => {
                    if self.view_rows != r.height {
                        let follow = self.at_end();
                        self.view_rows = r.height;
                        if follow {
                            self.scroll_to_end();
                        }
                        // A shrink must not scroll the selected row out of
                        // view (seen in the 60×16 snapshot).
                        if let Some(i) = self.selected_index() {
                            self.ensure_visible(i);
                        }
                        changed = true;
                    }
                    self.rows_area = Some(r);
                }
                (SLOT_WS_EDITOR, LayoutNote::Editor(view)) => {
                    if let Some(l) = self.loaded.as_mut() {
                        l.pane.set_layout(view);
                    }
                }
                (SLOT_WS_LENS, LayoutNote::Area(r)) => lens = Some(r),
                _ => {}
            }
        }
        // A frame that drew no body (the terminal too small) keeps the
        // last size.
        if lens.is_some() {
            self.lens_body = lens;
        }
        changed
    }

    /// The table's row area in the last frame.
    pub fn rows_area(&self) -> Option<Rect> {
        self.rows_area
    }

    /// First shown row.
    pub fn top(&self) -> usize {
        self.top
    }
}

// ---- rendering --------------------------------------------------------------

/// `#12 → server · text · 5 B · edited`.
fn message_title(v: &WsView) -> String {
    let Some(r) = v.selected_row() else {
        return "Message".to_owned();
    };
    let dir = match r.direction {
        WsDirection::ToServer => "→ server",
        WsDirection::ToClient => "← client",
    };
    let mut t = format!(
        "Message {} {dir} · {} · {}",
        r.id,
        r.opcode.name(),
        columns::size(r.length)
    );
    for (on, what) in [
        (r.edited, "edited"),
        (r.dropped, "dropped"),
        (r.compressed && r.decoded, "decompressed"),
        (r.compressed && !r.decoded, "compressed"),
        (r.truncated, "truncated"),
        (r.note.is_some(), "protocol note"),
    ] {
        if on {
            t.push_str(" · ");
            t.push_str(what);
        }
    }
    if v.hex() {
        t.push_str(" · hex");
    }
    t
}

/// The viewer's border for a Close frame (`websockets.md` §6.3): the code
/// with its RFC 6455 §7.4 name and the reason. The body stays byte-exact.
fn close_caption(payload: &[u8]) -> String {
    let [hi, lo, reason @ ..] = payload else {
        return if payload.is_empty() {
            "close · no code".to_owned()
        } else {
            "close · 1-byte payload".to_owned()
        };
    };
    let code = u16::from_be_bytes([*hi, *lo]);
    let name = match code {
        1000 => "normal closure",
        1001 => "going away",
        1002 => "protocol error",
        1003 => "unsupported data",
        1005 => "no status",
        1006 => "abnormal closure",
        1007 => "invalid payload data",
        1008 => "policy violation",
        1009 => "message too big",
        1010 => "mandatory extension",
        1011 => "internal error",
        1012 => "service restart",
        1013 => "try again later",
        1014 => "bad gateway",
        1015 => "TLS handshake",
        3000..=3999 => "registered",
        4000..=4999 => "application",
        _ => "unknown",
    };
    let mut out = format!("close {code} {name}");
    if !reason.is_empty() {
        out.push_str(&format!(
            " · reason \"{}\"",
            columns::clean(&String::from_utf8_lossy(reason))
        ));
    }
    out
}

/// Flags column: `E`dited, `D`ropped, `Z` compressed, `…` truncated, `!`
/// protocol note.
fn flags(r: &WsSummary) -> String {
    let mut f = String::new();
    for (on, c) in [
        (r.edited, 'E'),
        (r.dropped, 'D'),
        (r.compressed, 'Z'),
        (r.truncated, '…'),
        (r.note.is_some(), '!'),
    ] {
        if on {
            f.push(c);
        }
    }
    f
}

/// Column widths: id, conn, dir, type, length, time, flags; the URL takes
/// the rest.
fn widths(v: &WsView, width: u16) -> [u16; 7] {
    // The widest id in the mirror (the last row's under the default sort).
    let id = v
        .rows
        .iter()
        .map(|r| r.id.0)
        .max()
        .map_or(2, |id| id.to_string().len() + 1)
        .max(2);
    let conn = v
        .rows
        .iter()
        .map(|r| r.entry.0.to_string().len() + 1)
        .max()
        .unwrap_or(4)
        .max(4);
    let mut w = [
        u16::try_from(id).unwrap_or(6),
        u16::try_from(conn).unwrap_or(6),
        8,
        6,
        7,
        8,
        5,
    ];
    // Narrow: drop time, then conn, then flags.
    let total = |w: &[u16; 7]| w.iter().sum::<u16>() + 7 + 12;
    for i in [5usize, 1, 6] {
        if total(&w) > width {
            w[i] = 0;
        }
    }
    w
}

/// One message row. `focused` is the lens list focus cue (shell.md L6): the
/// selected row of an unfocused list keeps its `▸` (muted) and, in colour,
/// its background, but in 16 colours and `none` loses the reverse bar so
/// the focused pane's rule is the one cue. Classic passes `true`.
fn row_line(
    r: &WsSummary,
    selected: bool,
    focused: bool,
    w: &[u16; 7],
    width: u16,
    theme: &crate::theme::Theme,
) -> Line<'static> {
    let marked = selected;
    let selected = selected && (focused || !theme.reverse_states());
    let base = if selected {
        theme.selected()
    } else {
        Style::default().fg(theme.text)
    };
    let tint = |c| theme.tint(base, c, selected);
    let dir = match r.direction {
        WsDirection::ToServer => "→ server",
        WsDirection::ToClient => "← client",
    };
    let cells = [
        (columns::pad(&r.id.to_string(), w[0], true), base),
        (
            columns::pad(&r.entry.to_string(), w[1], true),
            tint(theme.text_muted),
        ),
        (
            columns::pad(dir, w[2], false),
            tint(match r.direction {
                WsDirection::ToServer => theme.text_muted,
                WsDirection::ToClient => theme.text_muted,
            }),
        ),
        (
            columns::pad(&r.opcode.name(), w[3], false),
            if r.opcode.is_control() {
                tint(theme.text_muted)
            } else {
                base
            },
        ),
        (columns::pad(&columns::size(r.length), w[4], true), base),
        (
            columns::pad(&columns::clock(r.time), w[5], false),
            tint(theme.text_muted),
        ),
    ];
    let marker = if focused {
        tint(theme.accent).add_modifier(Modifier::BOLD)
    } else {
        tint(theme.text_muted)
    };
    let mut spans = vec![Span::styled(if marked { "▸ " } else { "  " }, marker)];
    let mut used: u16 = 2;
    for (text, style) in cells {
        if text.is_empty() {
            continue;
        }
        used = used.saturating_add(u16::try_from(columns::cells(&text)).unwrap_or(0) + 1);
        spans.push(Span::styled(text, style));
        spans.push(Span::styled(" ", base));
    }
    // Flags, coloured by meaning (`websockets.md` §6.5): your edits `warn`,
    // a protocol note `warn` bold, transport facts muted.
    if w[6] > 0 {
        let f = flags(r);
        for c in f.chars().take(usize::from(w[6])) {
            let style = match c {
                'E' | 'D' => tint(theme.warn),
                '!' => tint(theme.warn).add_modifier(Modifier::BOLD),
                _ => tint(theme.text_muted),
            };
            spans.push(Span::styled(c.to_string(), style));
        }
        let pad = usize::from(w[6]).saturating_sub(f.chars().count()) + 1;
        spans.push(Span::styled(" ".repeat(pad), base));
        used = used.saturating_add(w[6] + 1);
    }
    let url_w = width.saturating_sub(used);
    spans.push(Span::styled(
        columns::pad(&columns::clean(&r.url), url_w, false),
        base,
    ));
    Line::from(spans)
}

/// The chips: direction, type, edited, hex, then `clear` while filtered.
fn chips(v: &WsView) -> Vec<(InterceptCmd, String, bool)> {
    let f = &v.filter;
    let mut out = vec![
        (
            InterceptCmd::WsDirection,
            f.direction_label().to_owned(),
            f.direction.is_some(),
        ),
        (
            InterceptCmd::WsKind,
            f.kinds_label().to_owned(),
            f.kinds != WsKinds::All,
        ),
        (InterceptCmd::WsEditedOnly, "edited".to_owned(), f.edited),
        (InterceptCmd::WsHex, "hex".to_owned(), v.hex()),
    ];
    if f.is_active() {
        out.push((InterceptCmd::WsClearFilters, "clear".to_owned(), false));
    }
    out
}

/// Draws the view (below the sub-tab strip) from its tree (ST5).
pub fn render(
    v: &WsView,
    index: TabId,
    body: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let m = view::model(v, index, body, cx);
    view::draw(&m, frame, hits, cx);
}

/// Traffic › `sockets` on the lens context line (U2): the filter, the
/// chips and the message count.
pub(super) fn context_line<'a>(
    v: &'a WsView,
    cx: &RenderCx,
) -> crate::shell::context_line::ContextLine<'a> {
    use crate::shell::context_line::{ContextLine, Count, Field, FilterSlot, QuickChip};
    use crate::shell::lens::{Lens, LensView};
    let mut line = ContextLine::lens(Lens::Traffic, Some(LensView::Sockets));
    let chain = v.pane_chain(TABLE);
    let key = cx
        .labels
        .primary_compact(&Action::Search, &chain)
        .unwrap_or_else(|| "/".to_owned());
    line.filter = Some(match &v.input {
        Some(f) => FilterSlot::Editing {
            prefix: format!("{key} "),
            input: Field::Line(f),
            placeholder: FILTER_PLACEHOLDER,
            focused: cx.show_focus && v.panes.focus() == TABLE,
        },
        None if !v.filter.text.trim().is_empty() => FilterSlot::Active {
            key,
            text: columns::clean(&v.filter.text),
        },
        None => FilterSlot::Idle { key },
    });
    line.chips = chips(v)
        .into_iter()
        .map(|(cmd, label, on)| {
            if cmd == InterceptCmd::WsClearFilters {
                QuickChip::command(label, Action::Intercept(cmd))
            } else {
                QuickChip::filter(label, on, Action::Intercept(cmd))
            }
        })
        .collect();
    let n = v.rows.len() as u64;
    if v.queried || n > 0 {
        line.count = Some(Count::of(n, "messages"));
        let at = v.selected_index().map_or(0, |i| i.saturating_add(1));
        line.position = Some(crate::ui::position(at as u64, n));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::close_caption;

    /// U2 review (shell.md L6): the lens WebSockets list has no rule, so
    /// its selected row is its focus cue. Unfocused, the row keeps a muted
    /// `▸` and, in 16 colours / `none`, no reverse bar (one cue on screen).
    #[test]
    fn unfocused_selected_ws_row_drops_the_reverse_bar_in_low_colour() {
        use crate::theme::{Depth, Theme, Variant};
        use ratatui::style::Modifier;
        let r = hexe_core::history::WsSummary {
            id: hexe_core::history::WsMessageId(1),
            entry: hexe_core::history::HistoryId(1),
            seq: 1,
            direction: hexe_core::websocket::WsDirection::ToServer,
            time: std::time::UNIX_EPOCH,
            opcode: hexe_core::websocket::Opcode::Text,
            length: 3,
            wire_len: 3,
            url: "wss://a.test/".into(),
            compressed: false,
            decoded: false,
            truncated: false,
            edited: false,
            dropped: false,
            note: None,
        };
        let w = [3, 3, 8, 6, 5, 8, 0];
        let reversed = |line: &ratatui::text::Line| {
            line.spans
                .iter()
                .any(|s| s.style.add_modifier.contains(Modifier::REVERSED))
        };
        for depth in [Depth::C16, Depth::None] {
            let theme = Theme::builtin(Variant::Dark, depth);
            let focused = super::row_line(&r, true, true, &w, 60, &theme);
            let unfocused = super::row_line(&r, true, false, &w, 60, &theme);
            assert!(reversed(&focused), "{depth:?}: the focused row is the bar");
            assert!(!reversed(&unfocused), "{depth:?}: no bar when unfocused");
            assert!(unfocused.spans[0].content.starts_with('▸'), "{depth:?}");
            assert!(
                !unfocused.spans[0]
                    .style
                    .add_modifier
                    .contains(Modifier::BOLD),
                "{depth:?}: the unfocused marker is plain"
            );
        }
        // Truecolour keeps the selection background either way.
        let theme = Theme::builtin(Variant::Dark, Depth::TrueColor);
        let unfocused = super::row_line(&r, true, false, &w, 60, &theme);
        assert_eq!(unfocused.spans[1].style.bg, theme.selected().bg);
    }

    #[test]
    fn close_captions_name_the_code_and_reason() {
        assert_eq!(close_caption(b""), "close · no code");
        assert_eq!(close_caption(b"\x03"), "close · 1-byte payload");
        assert_eq!(close_caption(b"\x03\xe8"), "close 1000 normal closure");
        assert_eq!(
            close_caption(b"\x03\xf0bye"),
            "close 1008 policy violation · reason \"bye\""
        );
        assert_eq!(close_caption(b"\x0f\xa0"), "close 4000 application");
        assert_eq!(close_caption(b"\x0b\xb8"), "close 3000 registered");
        assert_eq!(close_caption(b"\x07\xd0"), "close 2000 unknown");
    }
}
