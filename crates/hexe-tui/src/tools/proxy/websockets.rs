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

use hexe_core::history::{WsKinds, WsMessageId, WsQuery, WsRecord, WsSummary};
use hexe_core::http::{HttpMessage, MessageKind};
use hexe_core::websocket::{Opcode, WsDirection};
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use super::actions::InterceptCmd;
use super::columns;
use super::filter::LineInput;
use super::render::{empty_state, padded};
use crate::action::Action;
use crate::editor::{Editor, EditorOptions, EditorOutcome, ViewMode};
use crate::engine::{EngineHandle, EngineNotice, RequestId};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::chord::Key;
use crate::keymap::{Context, KeyChord, Mods};
use crate::toast::ToastLevel;
use crate::tools::tab::TabId;
use crate::tools::{
    border, pane_block, Hint, PaneSet, PaneSpec, RenderCx, Split, ToolCx, HINT_FILTER,
    HINT_INTERCEPT,
};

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
            "{proxy.show_history} HTTP history",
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
    editor: Editor,
}

impl std::fmt::Debug for Loaded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Loaded")
            .field("id", &self.record.summary.id)
            .finish_non_exhaustive()
    }
}

/// The viewer for `payload` (cut to [`VIEW_LIMIT`]).
fn viewer(payload: &[u8], hex: bool) -> Editor {
    let cut = payload.get(..VIEW_LIMIT).unwrap_or(payload);
    let msg = HttpMessage::new(MessageKind::Request, cut.to_vec());
    Editor::new(msg).with_options(EditorOptions {
        read_only: true,
        wrap: true,
        line_numbers: false,
        show_status: false,
        mode: if hex { ViewMode::Hex } else { ViewMode::Text },
        ..EditorOptions::default()
    })
}

/// The WebSockets history view.
#[derive(Debug)]
pub struct WsView {
    panes: PaneSet,
    /// Mirrored rows, oldest first.
    rows: Vec<WsSummary>,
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
    /// The lens body in the last frame (`None` under the classic shell).
    lens_body: Option<Rect>,
}

impl Default for WsView {
    fn default() -> Self {
        Self {
            panes: PaneSet::new(WS_PANES, Split::Rows(&[55, 45])),
            rows: Vec::new(),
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

    /// The selected row's index.
    pub fn selected_index(&self) -> Option<usize> {
        let id = self.selected?;
        self.rows.iter().position(|r| r.id == id)
    }

    /// The selected row.
    pub fn selected_row(&self) -> Option<&WsSummary> {
        self.rows.get(self.selected_index()?)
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
            .map(|l| &l.editor)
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

    /// Focus chain of `pane`.
    pub fn pane_chain(&self, pane: usize) -> Vec<Context> {
        let mut chain = match pane {
            TABLE if self.input.is_some() => {
                vec![Context::TextInput, Context::List, Context::WebSockets]
            }
            TABLE => vec![Context::List, Context::WebSockets],
            _ => vec![Context::Editor, Context::WsMessage],
        };
        chain.push(Context::Proxy);
        chain
    }

    /// Status-bar hints for the focused pane.
    pub fn hints(&self) -> &'static [Hint] {
        match self.panes.focus() {
            TABLE if self.input.is_some() => FILTER_HINTS,
            TABLE if self.lens_body.is_some() && self.peek => LENS_HINTS_PEEKING,
            TABLE if self.lens_body.is_some() => LENS_HINTS,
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
        match notice {
            EngineNotice::WsAdded(s) => {
                if !self.queried {
                    return;
                }
                match self.filter.matches(s) {
                    Some(true) => {
                        let follow = self.at_end();
                        if self.rows.last().is_none_or(|l| l.id < s.id) {
                            self.rows.push((**s).clone());
                        }
                        if self.query.is_some() {
                            self.arrived.push((**s).clone());
                            if self.arrived.len() > ROW_LIMIT {
                                let extra = self.arrived.len() - ROW_LIMIT;
                                self.arrived.drain(..extra);
                            }
                        }
                        if self.rows.len() > ROW_LIMIT {
                            let extra = self.rows.len() - ROW_LIMIT;
                            self.rows.drain(..extra);
                            self.top = self.top.saturating_sub(extra);
                            self.capped = true;
                        }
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
                        if self.rows.len() > ROW_LIMIT {
                            let extra = self.rows.len() - ROW_LIMIT;
                            self.rows.drain(..extra);
                            self.capped = true;
                        }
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
                        let editor = viewer(&rec.payload, self.hex_for(binary));
                        self.loaded = Some(Loaded {
                            record: rec.clone(),
                            editor,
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
                    l.editor = viewer(&l.record.payload, hex);
                }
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
                            if self.lens_body.is_some() {
                                self.peek = true;
                            }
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
                if self.lens_body.is_none() {
                    cx.toast(crate::tools::peek::CLASSIC_TOAST, ToastLevel::Info);
                } else if let Err(why) = self.toggle_peek() {
                    cx.toast(why, ToastLevel::Info);
                }
                return true;
            }
            Action::View(_) => {
                cx.toast("A WebSocket message has no brief view", ToastLevel::Info);
                return true;
            }
            Action::FocusNext | Action::FocusPrev if self.lens_body.is_some() && !self.peek => {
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
                let page = isize::try_from(self.view_rows.max(1)).unwrap_or(1);
                match action {
                    Action::ScrollUp => self.move_by(-1, api),
                    Action::ScrollDown => self.move_by(1, api),
                    Action::PageUp => self.move_by(-page, api),
                    Action::PageDown => self.move_by(page, api),
                    Action::ScrollTop => self.select(0, api),
                    Action::ScrollBottom => self.select(self.rows.len().saturating_sub(1), api),
                    Action::Search => self.open_filter(),
                    Action::Confirm if self.selected.is_some() => {
                        // Lens (U4): the message opens as the peek.
                        if self.lens_body.is_some() {
                            self.peek = true;
                        }
                        self.panes.set_focus(MESSAGE);
                    }
                    // Lens (U4): Esc closes the peek.
                    Action::Cancel if self.lens_body.is_some() && self.peek => {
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
                if *action == Action::Cancel && self.lens_body.is_some() {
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
        match l.editor.handle(action) {
            EditorOutcome::Ignored => false,
            EditorOutcome::Handled | EditorOutcome::Edited => true,
            EditorOutcome::Rejected(r) => {
                cx.toast(r.message(), ToastLevel::Info);
                true
            }
        }
    }

    /// Points the viewer's caret (right click).
    pub fn point_at_editor(&mut self, col: u16, row: u16) {
        if let Some(l) = self.loaded.as_mut() {
            l.editor.point_at(col, row);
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
                        l.editor.set_view(view);
                    }
                }
                (SLOT_WS_LENS, LayoutNote::Area(r)) => lens = Some(r),
                _ => {}
            }
        }
        // Only the shown view gets layout feedback: no lens note means the
        // classic shell drew it.
        self.lens_body = lens;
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
    let id = v
        .rows
        .last()
        .map_or(2, |r| r.id.0.to_string().len() + 1)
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

fn header_line(w: &[u16; 7], theme: &crate::theme::Theme) -> Line<'static> {
    let style = Style::default()
        .fg(theme.text_muted)
        .add_modifier(Modifier::BOLD);
    let names = [
        ("#", true),
        ("Conn", true),
        ("Dir", false),
        ("Type", false),
        ("Length", true),
        ("UTC", false),
        ("Flags", false),
    ];
    let mut text = String::from("  ");
    for ((name, right), width) in names.iter().zip(w) {
        if *width == 0 {
            continue;
        }
        text.push_str(&columns::pad(name, *width, *right));
        text.push(' ');
    }
    text.push_str("URL");
    Line::styled(text, style)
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

/// Draws the view (below the sub-tab strip).
pub fn render(
    v: &WsView,
    index: TabId,
    body: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    if cx.theme.shell.is_lens() {
        // Lens (U4): the table takes the body; the message is a peek under
        // it while open (`v`, Enter).
        hits.note(index, SLOT_WS_LENS, LayoutNote::Area(body));
        let (table, peek) = v.lens_rects(body);
        hits.push(
            table,
            HitTarget::Pane {
                tool: index,
                pane: TABLE,
            },
        );
        render_table(v, index, table, frame, hits, cx);
        if let Some(peek) = peek {
            hits.push(
                peek,
                HitTarget::Pane {
                    tool: index,
                    pane: MESSAGE,
                },
            );
            render_message(v, index, peek, frame, hits, cx);
        }
        return;
    }
    let rects = WsView::rects(body);
    for (pane, rect) in rects.iter().enumerate() {
        hits.push(*rect, HitTarget::Pane { tool: index, pane });
    }
    render_table(v, index, rects[0], frame, hits, cx);
    render_message(v, index, rects[1], frame, hits, cx);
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
            input: Field::Text {
                text: f.text(),
                caret: f.caret(),
            },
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
        line.position = Some(format!("{at}/{n}"));
    }
    line
}

fn table_title(v: &WsView) -> String {
    let n = v.rows.len();
    match (n, v.capped, v.filter.is_active()) {
        (0, _, _) => "WebSockets history".to_owned(),
        (n, true, _) => format!("WebSockets history · newest {n}"),
        (n, false, true) => format!("WebSockets history · {n} matching"),
        (n, false, false) => format!("WebSockets history · {n}"),
    }
}

fn render_table(
    v: &WsView,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let focused = cx.show_focus && v.panes.focus() == TABLE;
    // Lens (U2): no rule and no filter bar; the context line carries them.
    let lens = theme.shell.is_lens();
    let inner = if lens {
        rect
    } else {
        let title = table_title(v);
        let block = pane_block(&title, focused, theme);
        let inner = block.inner(rect);
        frame.render_widget(block, rect);
        inner
    };
    let chain = v.pane_chain(TABLE);
    if v.rows.is_empty() && !v.filter.is_active() && v.input.is_none() && v.error.is_none() {
        let lines: Vec<crate::tools::Filled> = WS_PANES[TABLE]
            .empty
            .iter()
            .map(|l| crate::tools::fill_marked(l, &chain, &cx.labels, &cx.values))
            .collect();
        empty_state(&lines, inner, frame, theme);
        return;
    }
    let content = padded(inner, theme);
    let bar_rows = u16::from(!lens);
    if content.height < 2 + bar_rows || content.width < 10 {
        return;
    }
    let header = Rect {
        y: content.y + bar_rows,
        height: 1,
        ..content
    };
    let body = Rect {
        y: content.y + bar_rows + 1,
        height: content.height - bar_rows - 1,
        ..content
    };
    if !lens {
        let bar = Rect {
            height: 1,
            ..content
        };
        render_bar(v, bar, frame, hits, cx, &chain, focused);
    }
    hits.note(index, SLOT_WS_ROWS, LayoutNote::Area(body));
    let w = widths(v, content.width);
    frame.render_widget(Paragraph::new(header_line(&w, theme)), header);
    if let Some(e) = &v.error {
        empty_state(
            &[
                "WebSockets history unavailable".to_owned(),
                columns::clean(e),
            ],
            body,
            frame,
            theme,
        );
        return;
    }
    if v.rows.is_empty() {
        let line = if v.query.is_some() {
            "Loading…".to_owned()
        } else {
            "No matching messages".to_owned()
        };
        empty_state(&[line], body, frame, theme);
        return;
    }
    let selected = v.selected_index();
    // Lens (U2, L6): with no rule, the selected row is the list's focus cue.
    let cue = !lens || focused;
    for k in 0..body.height {
        let i = v.top + usize::from(k);
        let Some(r) = v.rows.get(i) else { break };
        let row_rect = Rect {
            y: body.y + k,
            height: 1,
            ..body
        };
        hits.push(
            row_rect,
            HitTarget::Row {
                tool: index,
                pane: TABLE,
                row: i as u64,
            },
        );
        let line = row_line(r, selected == Some(i), cue, &w, body.width, theme);
        frame.render_widget(Paragraph::new(line), row_rect);
    }
}

fn render_bar(
    v: &WsView,
    bar: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
    chain: &[Context],
    focused: bool,
) {
    let theme = cx.theme;
    let mut shown = chips(v);
    let width = |c: &[(InterceptCmd, String, bool)]| -> u16 {
        c.iter()
            .map(|(_, l, _)| u16::try_from(columns::cells(l)).unwrap_or(0) + 1)
            .sum()
    };
    // Keep 14 cells for the text; drop chips before `clear` from the end.
    while shown.len() > 1 && width(&shown).saturating_add(14) > bar.width {
        let at = shown
            .iter()
            .rposition(|(c, ..)| *c != InterceptCmd::WsClearFilters)
            .unwrap_or(0);
        shown.remove(at);
    }
    let cw = width(&shown).min(bar.width);
    let mut x = bar.x + bar.width - cw;
    for (cmd, label, on) in &shown {
        x = x.saturating_add(1);
        let w = u16::try_from(columns::cells(label))
            .unwrap_or(0)
            .min((bar.x + bar.width).saturating_sub(x));
        let r = Rect::new(x, bar.y, w, 1);
        let style = if *cmd == InterceptCmd::WsClearFilters {
            Style::default().fg(theme.key).add_modifier(Modifier::BOLD)
        } else if *on {
            Style::default()
                .fg(theme.key)
                .add_modifier(Modifier::BOLD | Modifier::REVERSED)
        } else {
            theme.muted()
        };
        frame.render_widget(Paragraph::new(Span::styled(label.clone(), style)), r);
        hits.push(r, HitTarget::Button(Box::new(Action::Intercept(*cmd))));
        x = x.saturating_add(w);
    }
    let text_area = Rect {
        width: bar.width.saturating_sub(cw),
        ..bar
    };
    hits.push(text_area, HitTarget::Button(Box::new(Action::Search)));
    let line = match &v.input {
        Some(f) => {
            let prefix = "Filter: ";
            let room = usize::from(text_area.width)
                .saturating_sub(prefix.len() + 1)
                .max(1);
            let chars: Vec<char> = f.text().chars().collect();
            let start = f.caret().saturating_sub(room);
            let shown: String = chars.iter().skip(start).take(room).collect();
            let before: String = chars
                .iter()
                .skip(start)
                .take(f.caret().saturating_sub(start))
                .collect();
            if focused {
                let caret = prefix.len() + columns::cells(&columns::clean(&before));
                let cx_ = text_area.x + u16::try_from(caret).unwrap_or(0);
                if cx_ < text_area.x + text_area.width {
                    frame.set_cursor_position(Position::new(cx_, text_area.y));
                }
            }
            let mut spans = vec![
                Span::styled(prefix, theme.accented()),
                Span::styled(columns::clean(&shown), Style::default().fg(theme.text)),
            ];
            if f.text().is_empty() {
                spans.push(Span::styled(FILTER_PLACEHOLDER, theme.muted()));
            }
            Line::from(spans)
        }
        None if !v.filter.text.trim().is_empty() => Line::from(vec![
            Span::styled("Filter: ", theme.muted()),
            Span::styled(
                columns::fit(
                    &columns::clean(&v.filter.text),
                    text_area.width.saturating_sub(8),
                ),
                Style::default().fg(theme.text),
            ),
        ]),
        None => {
            let key = cx
                .labels
                .primary_compact(&Action::Search, chain)
                .unwrap_or_default();
            Line::from(vec![
                Span::styled(
                    key,
                    Style::default().fg(theme.key).add_modifier(Modifier::BOLD),
                ),
                Span::styled(" filter…", theme.muted()),
            ])
        }
    };
    frame.render_widget(Paragraph::new(line), text_area);
}

fn render_message(
    v: &WsView,
    index: TabId,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    cx: &RenderCx,
) {
    let theme = cx.theme;
    let focused = cx.show_focus && v.panes.focus() == MESSAGE;
    let title = message_title(v);
    let block = pane_block(&title, focused, theme);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    if let (Some(ed), Some(rec)) = (v.editor(), v.selected_record()) {
        let content = Rect {
            x: inner.x.saturating_add(1),
            width: inner.width.saturating_sub(1),
            ..inner
        };
        if rec.payload.is_empty() {
            empty_state(&["Empty message".to_owned()], content, frame, theme);
        } else {
            let view = ed.render(content, frame.buffer_mut(), theme, focused);
            if focused {
                if let Some(pos) = view.cursor {
                    frame.set_cursor_position(pos);
                }
            }
            hits.note(index, SLOT_WS_EDITOR, LayoutNote::Editor(view));
        }
        // Bottom border: why it looks odd, or what it replaced.
        let s = &rec.summary;
        let caption = if let Some(n) = &s.note {
            Some(format!("! {}", columns::clean(n)))
        } else if let Some(o) = &rec.original {
            Some(format!(
                "edited · original {}",
                columns::size(o.len() as u64)
            ))
        } else if s.opcode == Opcode::Close {
            Some(close_caption(&rec.payload))
        } else if rec.payload.len() > VIEW_LIMIT {
            Some(format!(
                "first {} of {}",
                columns::size(VIEW_LIMIT as u64),
                columns::size(rec.payload.len() as u64)
            ))
        } else {
            None
        };
        if let Some(c) = caption {
            let room = rect.width.saturating_sub(6);
            if room >= 8 {
                let line = Line::from(Span::styled(
                    columns::fit(&c, room),
                    Style::default().fg(theme.warn),
                ));
                border::draw_line(&line, rect, frame.buffer_mut(), theme);
            }
        }
        return;
    }
    let lines: Vec<String> = match (v.selected, &v.load_error) {
        (Some(id), Some((e, why))) if *e == id => {
            vec![format!("Cannot show {id}"), columns::clean(why)]
        }
        (Some(id), _) => vec![format!("Loading {id}…")],
        (None, _) => WS_PANES[MESSAGE]
            .empty
            .iter()
            .map(|s| (*s).to_owned())
            .collect(),
    };
    empty_state(&lines, inner, frame, theme);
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
