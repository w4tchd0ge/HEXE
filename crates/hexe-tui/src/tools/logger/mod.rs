//! Logger (G3): every HTTP request from every tool, searchable.
//!
//! **One store, many views.** The proxy, Recast and Ritual already
//! record every exchange into the project's history store, each row tagged
//! with its tool ([`ToolSource`](hexe_core::history::ToolSource)). Proxy
//! history is the view over the
//! proxy's rows; the Logger is the view over all of them, with a Tool
//! column. Nothing is stored twice, so the Logger costs no disk and an
//! Ritual attack's requests are logged at no extra cost (Ritual keeps
//! them anyway: its results open their requests from the store).
//!
//! **Pause and Clear** change what the Logger shows, never what the
//! project keeps: the tools still need their rows (Proxy history, Ritual
//! results). Pause leaves the requests recorded while paused out of the
//! Logger; Clear leaves everything logged so far out. Both
//! are id ranges in the table's [`HistoryBase`], so the store filters them
//! and the counts stay exact. Show cleared and paused requests brings them
//! back. They last for the session.
//!
//! Layout (as Proxy history): **Log** (top), **Request** and **Response**
//! (side by side below; stacked under 80 columns). The table is the shared
//! [`HistoryTable`] (virtualised, live, keyset-paged); its filter reads
//! `host:`, `method:`, `status:` and `source:` terms out of the text
//! (the filter language, `hexe_core::history::filter_lang`) and the source
//! chips narrow by tool.
//!
//! Keyboard (chain `[List, History, Logger]`): what Proxy history does
//! (move, `/` filter, `s`/`S` sort, `x` clear filters, `h`/`H`
//! highlight, `c` comment, `Del` delete, Enter opens the request), plus `p`
//! pause or resume. Mouse: rows, headers, chips, the `N new` badge and the
//! pause and clear buttons in the top border; right click for the menus.

pub mod actions;
pub(crate) mod render;

#[cfg(test)]
pub(crate) mod tests;

use std::collections::BTreeSet;
use std::ops::RangeInclusive;
use std::time::Instant;

use hexe_core::history::{
    Highlight, HistoryBase, HistoryId, HistoryQuery, HistoryRecord, HistorySummary, HistoryTally,
    ToolSource,
};
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::Frame;

use self::actions::{LoggerCmd, SourceChip};
use super::proxy::actions::{FilterToggle, HistoryAction, HistoryColumn};
use super::proxy::api::HistoryApi;
use super::proxy::columns;
use super::proxy::filter::LineInput;
use super::proxy::lens_list;
use super::proxy::page;
use super::proxy::table::HistoryTable;
use super::proxy::{target_of, viewer};
use super::{
    Hint, Orientation, PaneSet, PaneSpec, RenderCx, Split, SplitPct, ToolCx, ToolId, ToolView,
    HINT_FILTER, HINT_PIVOT, HINT_TO_RECAST, MIN_PANE_COLS, MIN_PANE_ROWS, STACK_BELOW,
};
use crate::action::{Action, MouseAt};
use crate::dialog::{Dialog, DialogId, Questions};
use crate::editor::{Editor, EditorOutcome};
use crate::engine::tags::TagReply;
use crate::engine::{EngineNotice, RequestId};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::chord::Key;
use crate::keymap::{Context, KeyChord, Mods};
use crate::menu::{self, Entry, Item, Menu, MenuTarget, Submenu};
use crate::shell::lens::LensView;
use crate::toast::ToastLevel;
use crate::tools::tab::TabId;
use crate::tools::AppRequest;

/// Pane indices.
const LOG: usize = 0;
const REQUEST: usize = 1;
const RESPONSE: usize = 2;

/// Layout-note slot of the table's row area.
const SLOT_ROWS: usize = 0;
/// Layout note: the lens body (U4: the peek's room).
const SLOT_BODY: usize = 31;
/// Layout note: the exchange column beside the log (U5).
const SLOT_PREVIEW: usize = 32;

/// Most paused spans kept (each is one SQL condition per query); Pause
/// asks for a Clear or Show all past it.
pub const MAX_GAPS: usize = 32;

/// Reason on row items with no row selected.
const NO_ROW: &str = "no request selected";

const PANES: &[PaneSpec] = &[
    PaneSpec {
        title: "Logger",
        context: Context::List,
        empty: &[
            "Nothing logged yet",
            "Requests from Proxy, Recast and Ritual appear here",
            "Browse through {proxy.listener} or send one from Recast",
            "{logger.pause_toggle} pauses logging · {nav.search} filters",
            "Select a row · {graph.pivot_open} pivots to every next action",
        ],
        hints: &[
            HINT_FILTER,
            HINT_PIVOT,
            HINT_TO_RECAST,
            Hint::new(Action::Logger(LoggerCmd::TogglePause), "pause"),
            Hint::new(Action::History(HistoryAction::HighlightNext), "highlight"),
        ],
    },
    PaneSpec {
        title: "Request",
        context: Context::Editor,
        empty: &[
            "No request selected",
            "Select one in Logger",
            "{recast.send_to} Recast · {ritual.send_to} Ritual",
        ],
        hints: MESSAGE_HINTS,
    },
    PaneSpec {
        title: "Response",
        context: Context::Editor,
        empty: &["No response selected", "Select one in Logger"],
        hints: MESSAGE_HINTS,
    },
];

const MESSAGE_HINTS: &[Hint] = &[
    HINT_TO_RECAST,
    Hint::new(Action::SendToRitual, "Ritual"),
    Hint::new(Action::SendToTransmuter, "Transmuter"),
];

/// Log pane hints while logging is paused (`p resume`).
const PAUSED_HINTS: &[Hint] = &[
    HINT_FILTER,
    HINT_TO_RECAST,
    Hint::new(Action::Logger(LoggerCmd::TogglePause), "resume"),
    Hint::new(Action::History(HistoryAction::HighlightNext), "highlight"),
];

/// Hints while the filter field has focus.
const FILTER_HINTS: &[Hint] = &[
    crate::tools::hint_field_enter("apply"),
    Hint::new(Action::Cancel, "cancel"),
];

/// The single-line field open in the log pane.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Input {
    /// The filter bar (`/`).
    Filter(LineInput),
}

/// How an open field closes.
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
}

impl std::fmt::Debug for Loaded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Loaded")
            .field("id", &self.record.summary.id)
            .finish_non_exhaustive()
    }
}

/// Logging is paused.
///
/// The span's ends are store watermarks, not notice timing: at pause and
/// at resume the Logger asks the store for the highest id it has handed
/// out (a [`watermark_probe`] count), so a row whose notice is late or was
/// dropped still lands on the side of the click it was recorded on. Until
/// the answer arrives the last announced id stands in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Paused {
    /// The first id left out.
    from: HistoryId,
    /// Resumed: the span closes at the watermark the probe in flight
    /// reads (rows stay out until then).
    resuming: bool,
    /// The watermark probe in flight (pause: where the span starts;
    /// resume: where it ends).
    probe: Option<RequestId>,
}

/// A count that reads only the store's watermark: its base hides every
/// row, so it costs a rowid seek whatever the history's size.
fn watermark_probe() -> HistoryQuery {
    HistoryQuery {
        base: HistoryBase {
            sources: Vec::new(),
            hidden_ids: vec![HistoryId(0)..=HistoryId(i64::MAX)],
        },
        limit: 1,
        ..HistoryQuery::default()
    }
}

/// What a confirmation dialog was asked about.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Ask {
    /// Clear the log (everything up to this id).
    Clear(HistoryId),
    /// Delete these rows from the project.
    Delete(Vec<HistoryId>),
}

/// The Logger tool.
#[derive(Debug)]
pub struct Logger {
    /// BX3: the host the last browser jump added as a `host:` term, so the
    /// next jump replaces that term instead of piling up another.
    browser_host: Option<String>,
    panes: PaneSet,
    /// UX-03-02: a second click on the selected row peeks once the
    /// double click it may begin has had its time (the row, when).
    pending_peek: Option<(u64, std::time::Instant)>,
    /// Resizable split panes: the log-list height vs the request/response
    /// detail (boundary 0), and request vs response within it (boundary 1).
    detail_split: SplitPct,
    rr_split: SplitPct,
    /// Forces the detail side by side (`true`) / stacked (`false`); `None`
    /// is the width-driven default (split-orientation toggle).
    rr_cols: Option<bool>,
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
    seek: super::proxy::table::SeekLoad,
    /// Record load in flight.
    load: Option<(RequestId, HistoryId)>,
    /// The row whose record failed to load, and why.
    load_error: Option<(HistoryId, String)>,
    /// E6: the response viewer's decoded view.
    decoded: super::decoded::DecodedPane,
    /// The request's and the response's bottom bars (the message role's
    /// find, F5): kept open from row to row.
    bars: crate::ui::roles::message::find::Bars,
    pending: Questions<Ask>,
    /// The table's row area in the last frame.
    rows_area: Option<Rect>,
    /// The highest row id the store has announced or counted.
    last_seen: Option<HistoryId>,
    /// Logging is paused.
    paused: Option<Paused>,
    /// The sources a row was seen from this session (a live row, or a row
    /// of a loaded page): a source without an always-shown chip gets its
    /// chip once it is in here (QA-2910).
    sources_seen: BTreeSet<SourceChip>,
    /// Closed spans left out: past pauses, and a Clear (`0..=last`).
    gaps: Vec<RangeInclusive<HistoryId>>,
    /// Lens shell (U4): the peek, the opened exchange, the fold list.
    pub(crate) traffic: super::peek::TrafficLens,
    /// Evidence shown in Traffic (UA2): once row `.0` is loaded, open it on
    /// side `.1` with those bytes highlighted.
    mark: Option<(HistoryId, hexe_core::findings::Side, std::ops::Range<usize>)>,
    /// A Show in Traffic waiting on whether its row still exists
    /// (QA-2464): the summary read in flight and what to show then.
    show_wait: Option<ShowWait>,
    /// What a Show in Traffic finished off the UI thread has to say (the
    /// row is gone, hidden, or the filter was cleared); toasted once.
    show_note: Option<String>,
}

/// A Show in Traffic whose row is not held: asked of the store first, so a
/// deleted row is named as such and never changes the filter (QA-2464).
#[derive(Debug)]
struct ShowWait {
    request: RequestId,
    id: HistoryId,
    filter: Option<String>,
    mark: Option<(hexe_core::findings::Side, std::ops::Range<usize>)>,
}

/// What Show in Traffic says about a row the store no longer has.
pub(crate) fn no_longer_exists(id: HistoryId) -> String {
    format!("{id} no longer exists")
}

impl Default for Logger {
    fn default() -> Self {
        // Newest first, like the Proxy history (playtest B3, the user's
        // answer of 2026-12-13): the newest row is the top row.
        let table = HistoryTable::default().newest_first();
        Self {
            browser_host: None,
            pending_peek: None,
            panes: PaneSet::new(PANES, Split::Rows(&[55, 45])),
            detail_split: SplitPct::new(55),
            rr_split: SplitPct::new(50),
            rr_cols: None,
            table,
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
            pending: Questions::default(),
            rows_area: None,
            last_seen: None,
            paused: None,
            sources_seen: BTreeSet::new(),
            gaps: Vec::new(),
            traffic: super::peek::TrafficLens::default(),
            mark: None,
            show_wait: None,
            show_note: None,
        }
    }
}

/// The engine as the history API, if attached.
fn api_of(cx: &ToolCx) -> Option<crate::engine::EngineHandle> {
    cx.engine().cloned()
}

/// The cell a keyboard-opened menu appears below.
fn row_cell(area: Option<Rect>, i: Option<u64>, top: u64) -> Option<Position> {
    let area = area?;
    let shown = u16::try_from(i?.checked_sub(top)?).ok()?;
    (shown < area.height).then(|| Position::new(area.x.saturating_add(2), area.y + shown))
}

/// The highlight after `h` (same cycle as Proxy history).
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

/// A menu row for a highlight colour, checked when it is the row's.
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

impl Logger {
    /// The pane rectangles inside the tool's `area`: the log on top,
    /// request and response side by side below (stacked under
    /// [`STACK_BELOW`]). The two dividers are resizable split panes.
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
        let from_list = self.panes.focus() == LOG;
        if self.traffic.one && from_list && cmd == crate::action::MessageCmd::Switch {
            self.panes.show(to);
        } else {
            self.panes.set_focus(to);
        }
    }

    /// Lens shell (U4): the log (with the peek under it when open), or an
    /// opened exchange's request │ response over the whole body.
    pub fn lens_rects(&self, area: Rect) -> super::peek::LensRects {
        self.lens_rects_at(area, self.traffic.level, self.traffic.page.on_rail)
    }

    /// [`Self::lens_rects`] at width `level` (U5: the exchange column
    /// beside the log from 100 cells).
    pub fn lens_rects_at(
        &self,
        area: Rect,
        level: crate::shell::levels::Level,
        page: bool,
    ) -> super::peek::LensRects {
        self.traffic
            .rects(
                area,
                self.rr_split.pct(),
                self.rr_side_by_side(area),
                level,
                page,
            )
            .one_at_a_time(self.message_shown() == RESPONSE)
    }

    /// True when the request/response detail is side by side (the toggle
    /// override, else wide enough for columns).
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

    /// True once a row recorded by `chip`'s tool was seen this session.
    pub fn has_rows_from(&self, chip: SourceChip) -> bool {
        self.sources_seen.contains(&chip)
    }

    /// Notes the tool a seen row came from ([`Self::has_rows_from`]).
    fn note_source(&mut self, source: &ToolSource) {
        if let Some(chip) = SourceChip::ALL.into_iter().find(|c| c.source() == *source) {
            self.sources_seen.insert(chip);
        }
    }

    /// True while logging is paused (not once resumed, while the
    /// resume's watermark is still on its way).
    pub fn is_paused(&self) -> bool {
        self.paused.is_some_and(|p| !p.resuming)
    }

    /// Requests left out since the pause began: the ids the store handed
    /// out since (ids are never reused), so dropped notices are counted
    /// once a count reads past them.
    fn missed(&self) -> u64 {
        let Some(p) = self.paused else { return 0 };
        match self.last_seen {
            Some(last) if last >= p.from => {
                u64::try_from(last.0.saturating_sub(p.from.0).saturating_add(1)).unwrap_or(0)
            }
            _ => 0,
        }
    }

    /// True if a Clear or a past pause leaves rows out.
    fn has_gaps(&self) -> bool {
        !self.gaps.is_empty()
    }

    /// True if the log was cleared.
    fn cleared(&self) -> bool {
        self.gaps.first().is_some_and(|g| g.start().0 <= 0)
    }

    /// The rows the table is over: everything but the gaps and, while
    /// paused, everything from the pause on.
    fn base(&self) -> HistoryBase {
        let mut hidden_ids = self.gaps.clone();
        if let Some(p) = self.paused {
            hidden_ids.push(p.from..=HistoryId(i64::MAX));
        }
        HistoryBase {
            sources: Vec::new(),
            hidden_ids,
        }
    }

    fn apply_base(&mut self, api: Option<&dyn HistoryApi>) {
        let base = self.base();
        self.table.set_base(base, api);
    }

    /// Notes a row id the store has handed out.
    fn seen(&mut self, id: Option<HistoryId>) {
        if id > self.last_seen {
            self.last_seen = id;
        }
    }

    /// Pause or resume.
    fn toggle_pause(&mut self, api: Option<&dyn HistoryApi>, cx: &mut ToolCx) {
        if self.paused.is_some_and(|p| p.resuming) {
            // Paused again before the resume's watermark came: the span
            // closes at the last id announced.
            self.close_pause(self.last_seen);
        }
        match self.paused {
            None => {
                if self.gaps.len() >= MAX_GAPS {
                    cx.toast(
                        "Too many pauses · clear or show all first",
                        ToastLevel::Warn,
                    );
                    self.apply_base(api);
                    return;
                }
                let from = HistoryId(self.last_seen.map_or(1, |l| l.0.saturating_add(1)));
                let probe = api.map(|a| a.count(watermark_probe(), None));
                self.paused = Some(Paused {
                    from,
                    resuming: false,
                    probe,
                });
                cx.toast(
                    "Logging paused · new requests are left out",
                    ToastLevel::Info,
                );
            }
            Some(p) => {
                let n = self.missed();
                let text = if n == 0 {
                    "Logging resumed · nothing left out".to_owned()
                } else {
                    // The way back, at the moment the user wonders where
                    // the rows went (docs/ux/logger.md §10 #4), short
                    // enough to show whole at 80 columns (#15, QA-101).
                    let back = LoggerCmd::ShowAll.meta().1;
                    format!("Logging resumed · {n} left out · {back}")
                };
                cx.toast(text, ToastLevel::Info);
                match api {
                    Some(a) => {
                        // Rows stay out until the watermark is in.
                        self.paused = Some(Paused {
                            resuming: true,
                            probe: Some(a.count(watermark_probe(), None)),
                            ..p
                        });
                        return;
                    }
                    None => self.close_pause(self.last_seen),
                }
            }
        }
        self.apply_base(api);
    }

    /// Ends the pause: the span closes at `last` (the store's watermark
    /// at resume).
    fn close_pause(&mut self, last: Option<HistoryId>) {
        if let Some(p) = self.paused.take() {
            if let Some(last) = last.filter(|l| *l >= p.from) {
                self.gaps.push(p.from..=last);
            }
        }
    }

    /// A watermark probe's answer (false if `request` was not one).
    fn on_probe(
        &mut self,
        request: RequestId,
        result: &Result<HistoryTally, String>,
        api: Option<&dyn HistoryApi>,
    ) -> bool {
        let Some(p) = self.paused.filter(|p| p.probe == Some(request)) else {
            return false;
        };
        // The store's watermark when the probe ran (just after the click;
        // notices may still be on their way either side of it). On error
        // the last announced id stands in, as without an engine.
        let mark = match result {
            Ok(t) => t.last_id,
            Err(_) => self.last_seen,
        };
        self.seen(mark);
        if p.resuming {
            self.close_pause(mark);
        } else {
            // Rows the store had recorded at the pause are logged even if
            // their notices were late (never earlier than the click's).
            let from = HistoryId(mark.map_or(1, |l| l.0.saturating_add(1)));
            self.paused = Some(Paused {
                from: from.max(p.from),
                probe: None,
                ..p
            });
        }
        self.apply_base(api);
        true
    }

    /// Asks before clearing the log.
    fn ask_clear(&mut self, cx: &mut ToolCx) {
        let Some(last) = self.last_seen.filter(|_| self.table.total() != Some(0)) else {
            cx.toast("Nothing to clear", ToastLevel::Info);
            return;
        };
        let dialog = Dialog::destructive(
            ToolId::Logger,
            "Clear the log?",
            vec![
                "Every request logged so far leaves the Logger".into(),
                "Proxy history and the other tools keep theirs".into(),
            ],
            ("clears", "keeps it"),
            "Clear",
            Action::Logger(LoggerCmd::Clear),
        );
        self.pending.ask(&dialog, Ask::Clear(last));
        cx.request(AppRequest::Confirm(Box::new(dialog)));
    }

    /// Clears everything up to `last` (inclusive).
    fn clear(&mut self, last: HistoryId, api: Option<&dyn HistoryApi>) {
        // A clear covers every closed gap below it.
        self.gaps.retain(|g| *g.start() > last);
        self.gaps.insert(0, HistoryId(0)..=last);
        self.loaded = None;
        self.load_error = None;
        self.apply_base(api);
    }

    /// Shows what Clear and Pause left out.
    fn show_all(&mut self, api: Option<&dyn HistoryApi>, cx: &mut ToolCx) {
        // Resumed but the watermark not in yet: the span would close (and
        // hide its rows again) after this; drop it instead.
        let resuming = self.paused.is_some_and(|p| p.resuming);
        if resuming {
            self.paused = None;
        }
        if self.gaps.is_empty() && !resuming {
            cx.toast("Nothing cleared or paused before", ToastLevel::Info);
            return;
        }
        self.gaps.clear();
        self.apply_base(api);
        cx.toast("Showing every logged request", ToastLevel::Info);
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
                let mut request = viewer(&rec.request);
                if self.traffic.exchange || self.traffic.previewing() {
                    super::peek::apply_view(&mut request, self.traffic.req_view);
                }
                let response = rec.response.as_ref().map(viewer);
                // The bars stay open and search the new exchange.
                self.bars.reset();
                self.loaded = Some(Loaded {
                    record: rec.clone(),
                    request,
                    response,
                });
                // Before the mark: a refilled viewer drops its marks.
                let _ = self.fit_views();
                let _ = self.sync_numbers();
                self.apply_mark();
            }
            Ok(None) => {
                self.drop_mark_for(hid);
                self.load_error = Some((hid, "This request was deleted".into()));
            }
            Err(e) => {
                self.drop_mark_for(hid);
                self.load_error = Some((hid, e.clone()));
            }
        }
        self.sync_record(api);
    }

    /// Forgets the pending evidence mark of row `id` (its load failed).
    fn drop_mark_for(&mut self, id: HistoryId) {
        if self.mark.as_ref().is_some_and(|(m, ..)| *m == id) {
            self.mark = None;
        }
    }

    /// Shows the evidence asked for by [`AppRequest::ShowInTraffic`] once its
    /// row is the one loaded: the exchange opened on the marked side, the
    /// bytes highlighted and in view (UA2).
    fn apply_mark(&mut self) {
        use hexe_core::findings::Side;
        let Some((id, side, range)) = self.mark.clone() else {
            return;
        };
        if self.loaded.as_ref().map(|l| l.record.summary.id) != Some(id) {
            return;
        }
        self.mark = None;
        if side == Side::Request && self.traffic.req_view != super::peek::MsgView::Raw {
            self.set_req_view(super::peek::MsgView::Raw);
        }
        self.open_exchange();
        let Some(l) = self.loaded.as_mut() else {
            return;
        };
        let (pane, ed) = match side {
            Side::Request => (REQUEST, Some(&mut l.request)),
            Side::Response => (RESPONSE, l.response.as_mut()),
        };
        let Some(ed) = ed else { return };
        let len = ed.message().len();
        if range.start < range.end && range.end <= len {
            ed.set_overlays(vec![crate::editor::Overlay {
                span: hexe_core::http::Span::new(range.start, range.end),
                kind: crate::editor::OverlayKind::Match,
            }]);
            ed.set_cursor(range.start);
        }
        self.panes.set_focus(pane);
    }

    /// [`AppRequest::ShowInTraffic`]: row `id` selected (after `filter`, if
    /// any), its exchange opened on `mark`'s side once it is loaded. A row
    /// the list does not hold is first asked of the store, so a deleted
    /// one says so and leaves the filter alone (QA-2464).
    pub(super) fn show_in_traffic(
        &mut self,
        id: HistoryId,
        filter: Option<&str>,
        mark: Option<(hexe_core::findings::Side, std::ops::Range<usize>)>,
        api: Option<&dyn HistoryApi>,
        cx: &mut ToolCx,
    ) {
        self.input = None;
        if self.traffic.exchange {
            self.close_exchange();
        }
        self.panes.set_focus(LOG);
        self.show_wait = None;
        match api {
            Some(a) if !self.table.holds(id) => {
                let request = a.query(super::proxy::table::summary_query(id), None);
                self.show_wait = Some(ShowWait {
                    request,
                    id,
                    filter: filter.map(str::to_owned),
                    mark,
                });
            }
            _ => self.show_row(id, filter, mark, api, cx.now()),
        }
        if let Some(text) = self.show_note.take() {
            cx.toast(text, ToastLevel::Info);
        }
    }

    /// The answer to a [`ShowWait`]'s summary read; true when it was its.
    fn on_show_wait(
        &mut self,
        request: RequestId,
        result: &Result<Vec<HistorySummary>, String>,
        api: Option<&dyn HistoryApi>,
        now: Instant,
    ) -> bool {
        if self.show_wait.as_ref().map(|w| w.request) != Some(request) {
            return false;
        }
        let Some(w) = self.show_wait.take() else {
            return false;
        };
        match result {
            Ok(rows) if rows.iter().any(|r| r.id == w.id) => {
                self.show_row(w.id, w.filter.as_deref(), w.mark, api, now);
            }
            Ok(_) => self.show_note = Some(no_longer_exists(w.id)),
            Err(e) => self.show_note = Some(format!("Show {} in Traffic · {e}", w.id)),
        }
        true
    }

    /// Show in Traffic for a row known to exist: the filter replaced (if
    /// given), the row sought and selected, the mark armed. What it has
    /// to say goes to [`Self::show_note`].
    fn show_row(
        &mut self,
        id: HistoryId,
        filter: Option<&str>,
        mark: Option<(hexe_core::findings::Side, std::ops::Range<usize>)>,
        api: Option<&dyn HistoryApi>,
        now: Instant,
    ) {
        // A filter given replaces the whole filter (chips too), so the row
        // is reachable; `Some("")` just clears it (UA2 review).
        let mut cleared = false;
        if let Some(text) = filter {
            let f = &self.table.filter;
            cleared = text.is_empty() && f.is_active();
            if f.is_active() {
                self.filter_before.clear();
                self.table.toggle_filter(FilterToggle::Clear, api);
            }
            if !text.is_empty() {
                self.table.set_text(text, now);
                self.table.flush_text(api);
            }
        }
        self.mark = mark.map(|(side, r)| (id, side, r));
        self.panes.set_focus(LOG);
        let found = self.seek.start(&mut self.table, id, api);
        self.sync_record(api);
        if found == super::GoTo::NotInFilter {
            self.mark = None;
            self.show_note = Some(super::proxy::table::not_in_filter(id));
        } else if cleared {
            self.show_note = Some(format!("Filters cleared to show {id}"));
        }
        self.apply_mark();
    }

    /// Completes the open filter field's half-typed field name; false if
    /// no field is open or there is nothing to complete.
    fn complete_open_filter(&mut self, now: Instant) -> bool {
        let Some(Input::Filter(f)) = &mut self.input else {
            return false;
        };
        if !crate::tools::proxy::filter_note::complete(f, None) {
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
            Some(Input::Filter(f)) => {
                crate::tools::proxy::filter_note::complete(f, field).then(|| f.text().to_owned())
            }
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
        self.panes.set_focus(LOG);
        self.filter_before = self.table.filter.text.clone();
        self.input = Some(Input::Filter(LineInput::with_text(
            &self.table.filter.field_text(),
        )));
    }

    /// Closes the open field (as Proxy history, `proxy-history.md` §4).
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
        let Some(row) = self.selected().cloned() else {
            if *action == Action::SendToRecast {
                return false;
            }
            cx.toast("Select a request first", ToastLevel::Info);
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
                // From the table: the whole request (the app takes an
                // editor's selection when one is focused).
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
                    ToolId::Logger,
                    "Delete this request?",
                    vec![
                        columns::clean(&what),
                        format!(
                            "It is removed from the project for good ({} too)",
                            columns::clean(&row.source.to_string())
                        ),
                    ]
                    .into_iter()
                    .chain(page::tags_lost(&row.tags))
                    .collect(),
                    ("deletes", "keeps it"),
                    "Delete",
                    Action::History(HistoryAction::Delete),
                );
                self.pending.ask(&dialog, Ask::Delete(vec![row.id]));
                cx.request(AppRequest::Confirm(Box::new(dialog)));
            }
            _ => return false,
        }
        true
    }

    /// Everything the tool does, with `api` (the engine, or a fake).
    /// Runs an action. A move drops a pending evidence mark: it is for the
    /// row it asked for, never one the user goes to later.
    pub fn handle_with(
        &mut self,
        action: &Action,
        api: Option<&dyn HistoryApi>,
        cx: &mut ToolCx,
    ) -> super::Handled {
        if matches!(
            action,
            Action::ScrollUp
                | Action::ScrollDown
                | Action::PageUp
                | Action::PageDown
                | Action::ScrollTop
                | Action::ScrollBottom
                | Action::Click(_)
                | Action::Confirm
                | Action::Cancel
        ) {
            self.mark = None;
        }
        let handled = self.dispatch(action, api, cx);
        self.sync_record(api);
        if handled {
            super::Handled::Yes
        } else {
            super::Handled::No
        }
    }

    fn command(&mut self, cmd: LoggerCmd, api: Option<&dyn HistoryApi>, cx: &mut ToolCx) {
        match cmd {
            LoggerCmd::TogglePause => self.toggle_pause(api, cx),
            LoggerCmd::Clear => self.ask_clear(cx),
            LoggerCmd::ShowAll => self.show_all(api, cx),
            LoggerCmd::Source(c) => {
                self.table.filter.toggle_source(&c.source());
                self.table.requery(api);
            }
        }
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
            if self.traffic.exchange || self.traffic.has_exchange() {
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
                    Some(HitTarget::Row { pane: LOG, row, .. }) => {
                        // UX-03-02: a second click on the selected row in
                        // one column (<100 cells) toggles the peek.
                        let again = !double
                            && self.panes.focus() == LOG
                            && self.table.selected() == Some(row);
                        self.close_input(Close::Keep, api, cx.now());
                        self.panes.set_focus(LOG);
                        self.table.select(row, api);
                        if double {
                            self.open_exchange();
                        } else if again && !self.traffic.exchange && !self.traffic.previewing() {
                            // As the action itself (a tutorial Press step
                            // sees it).
                            // Waits for a double click (which opens the row,
                            // on the layout it was aimed at); `on_tick` peeks.
                            self.pending_peek =
                                Some((row, cx.now() + crate::tools::peek::PEEK_CLICK_DELAY));
                        }
                        true
                    }
                    // Lens (U4): a click in the peek keeps the log focused.
                    Some(HitTarget::Pane {
                        pane: super::peek::PANE_REQUEST | super::peek::PANE_RESPONSE,
                        ..
                    }) => {
                        self.close_input(Close::Keep, api, cx.now());
                        true
                    }
                    Some(HitTarget::Pane { pane: LOG, .. }) => {
                        self.close_input(Close::Keep, api, cx.now());
                        self.panes.set_focus(LOG);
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
                    if pane != LOG {
                        self.editor_action(pane, action, cx);
                        return true;
                    }
                }
                return false;
            }
            Action::Logger(cmd) => {
                self.command(*cmd, api, cx);
                return true;
            }
            Action::Tag(cmd) => return page::tag_command(cmd, &mut self.table, api),
            _ => {}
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
                        self.panes.set_focus(LOG);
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
                    // B8: the hide list belongs to Proxy history only.
                    if *t == FilterToggle::HideList {
                        cx.toast("The hide list is for Proxy history", ToastLevel::Info);
                    }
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
                        .toggle(&lens_list::LOGGER_SET, &mut self.hidden, *c);
                }
                HistoryAction::ScrollTo(row) => self.table.scroll_to(*row, api),
                HistoryAction::Complete | HistoryAction::CompleteWith(_) => {
                    let field = match h {
                        HistoryAction::CompleteWith(n) => super::proxy::filter_note::field_of(*n),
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
        // Send to Transmuter from the table takes the row's request; from an
        // editor the app takes the editor's selection.
        let transmuter_from_table =
            *action == Action::SendToTransmuter && self.panes.focus() == LOG;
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
        // P-DE-8: a rule's `pretty` item names its pane.
        if let Action::MessageView { response, view } = action {
            self.panes
                .set_focus(if *response { RESPONSE } else { REQUEST });
            return self.view_cmd(*view, cx);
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
            // Lens: only the shown panes take focus (U5, L2).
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
            LOG if self.input.is_some() => match action {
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
                _ => false,
            },
            LOG => {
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
                    // Lens (U4): Esc closes the peek (one column only, U5).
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
                // Lens (U4): Esc from an opened exchange goes back; U5: from
                // the exchange column beside the log too.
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
    /// opens over the whole body (U4).
    fn open_exchange(&mut self) {
        self.traffic.exchange = true;
        self.traffic.req_scroll = 0;
        let view = self.traffic.req_view;
        if let Some(l) = self.loaded.as_mut() {
            super::peek::apply_view(&mut l.request, view);
        }
        let _ = self.sync_numbers();
        self.panes.set_focus(REQUEST);
    }

    /// Esc from an opened exchange (lens): back to the log, the same row
    /// selected.
    fn close_exchange(&mut self) {
        self.traffic.exchange = false;
        self.panes.set_focus(LOG);
        // Beside the exchange column (U5) the request keeps its view.
        let view = if self.traffic.has_exchange() {
            self.traffic.req_view
        } else {
            super::peek::MsgView::Raw
        };
        if let Some(l) = self.loaded.as_mut() {
            super::peek::apply_view(&mut l.request, view);
        }
        let _ = self.sync_numbers();
    }

    /// Crossing below 100 cells keeps the focused kind of pane (L3): a
    /// focused exchange-column pane becomes the opened exchange.
    fn keep_focus_kind(&mut self) -> bool {
        let one = !self.traffic.has_exchange();
        if self.traffic.exchange || !one || self.panes.focus() == LOG {
            return false;
        }
        self.traffic.exchange = true;
        let view = self.traffic.req_view;
        if let Some(l) = self.loaded.as_mut() {
            super::peek::apply_view(&mut l.request, view);
        }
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
        if !beside && !self.traffic.exchange && self.panes.focus() != LOG {
            self.panes.set_focus(LOG);
        }
        if !self.traffic.exchange {
            let view = if beside {
                self.traffic.req_view
            } else {
                super::peek::MsgView::Raw
            };

            if let Some(l) = self.loaded.as_mut() {
                super::peek::apply_view(&mut l.request, view);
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

    /// The panes `Tab` visits under the lens shell, in reading order (L2).
    /// What the page on the left bar reads (§19).
    fn page_src(&self) -> page::Src<'_> {
        page::Src {
            view: LensView::All,
            tab: ToolId::Logger.tab(),
            page: &self.traffic.page,
            table: Some(&self.table),
            sources: render::sources(self),
            keys: self.keys_on_page(),
        }
    }

    /// The keys walk the page's rows: it is drawn and has them, and the
    /// list (never an open field or exchange) has the focus.
    fn keys_on_page(&self) -> bool {
        let page = &self.traffic.page;
        page.on_rail
            && page.keys
            && !self.traffic.exchange
            && self.input.is_none()
            && self.panes.focus() == LOG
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

    fn lens_focus_order(&self) -> &'static [usize] {
        if self.traffic.exchange {
            &[REQUEST, RESPONSE]
        } else if self.traffic.previewing() {
            &[LOG, REQUEST, RESPONSE]
        } else {
            &[LOG]
        }
    }

    /// The record the lens message panes show: the selected row's, or,
    /// beside the log (U5), the last one loaded until the new one lands.
    fn shown_record(&self) -> Option<&Loaded> {
        if self.traffic.previewing() {
            // QA-1801: as Proxy history — never another row's exchange once
            // the list is empty or the selected row cannot load.
            let want = self.table.selected_id()?;
            if self.load_error.as_ref().is_some_and(|(id, _)| *id == want) {
                return None;
            }
            self.loaded.as_ref()
        } else {
            self.selected_record()
        }
    }

    /// Nothing logged and no filter on: the log's place shows its empty
    /// state.
    pub(crate) fn log_empty(&self) -> bool {
        self.table.surely_empty() && !self.table.filter.is_active()
    }

    /// True while the opened exchange's request shows the brief view and
    /// has focus (lens shell).
    fn brief_focused(&self) -> bool {
        (self.traffic.exchange || self.traffic.previewing())
            && self.traffic.req_view == super::peek::MsgView::Brief
            && self.panes.focus() == REQUEST
    }

    /// Keys in the brief view (read-only; nothing reaches the editor).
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

    /// The wheel over the peek's `pane` part.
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
            l.response.as_ref().map(crate::editor::Editor::message)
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

    /// Both viewers hold as much of their messages as their views show;
    /// true when one changed.
    fn fit_views(&mut self) -> bool {
        use super::proxy::fit_view;
        let Some(l) = self.loaded.as_mut() else {
            return false;
        };
        let mut changed = fit_view(&mut l.request, &l.record.request);
        if let (Some(ed), Some(wire)) = (l.response.as_mut(), l.record.response.as_ref()) {
            changed |= fit_view(ed, wire);
        }
        changed
    }

    /// E6: brings the response viewer in line with the decoded-view
    /// switch (the opened exchange and the exchange column; the peek shows
    /// the bytes as received).
    fn sync_decoded(&mut self, cx: &mut ToolCx) {
        let shown = self.traffic.exchange || self.traffic.previewing();
        // The pretty view reads the document, so its codings are undone too.
        let pretty = shown && self.traffic.resp_view == super::peek::MsgView::Pretty;
        self.decoded
            .set(shown && (self.traffic.resp_decoded || pretty));
        if let Some(r) = self.loaded.as_mut().and_then(|l| l.response.as_mut()) {
            let view = if pretty {
                super::peek::MsgView::Pretty
            } else {
                super::peek::MsgView::Raw
            };
            super::peek::apply_view(r, view);
        }
        let engine = cx.engine().cloned();
        let limit = super::proxy::view_limit(pretty);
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

    /// E6: the response's decoded view on or off, with a word on what
    /// happened (`view.decoded` toggles it, the rule's switch sets it).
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
        self.traffic.resp_decoded = on;
        self.traffic.resp_view = super::peek::MsgView::Raw;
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

    /// A view switch (U4): the peek toggle, the opened request's view, or
    /// the peek's brief / raw.
    fn view_cmd(&mut self, cmd: crate::action::ViewCmd, cx: &mut ToolCx) -> bool {
        use super::peek::{MsgView, PeekView};
        let Some(view) = MsgView::of(cmd) else {
            // U5 (L8): beside the exchange column the peek key focuses it.
            if self.traffic.previewing() {
                self.close_input(Close::Keep, None, cx.now());
                let to = if self.panes.focus() == LOG {
                    REQUEST
                } else {
                    LOG
                };
                self.panes.set_focus(to);
                return true;
            }
            if self.traffic.exchange {
                self.close_exchange();
                if !self.traffic.peek.open {
                    let _ = self.traffic.toggle_peek();
                }
                return true;
            }
            self.close_input(Close::Keep, None, cx.now());
            self.panes.set_focus(LOG);
            if let Err(why) = self.traffic.toggle_peek() {
                cx.toast(why, ToastLevel::Info);
            }
            return true;
        };
        if self.traffic.exchange || self.traffic.previewing() {
            let response = self.panes.focus() == RESPONSE;
            let resp_pretty = self.traffic.resp_view == MsgView::Pretty;
            // The response has raw, decoded and pretty; the other views
            // are the request's whatever has the focus.
            if response && (view == MsgView::Pretty || (view == MsgView::Raw && resp_pretty)) {
                self.traffic.resp_view = self.traffic.resp_view.ask(view);
                self.traffic.resp_decoded = false;
                self.sync_decoded(cx);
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
            EngineNotice::HistoryAdded { summary, total } => {
                self.seen(Some(summary.id));
                self.note_source(&summary.source);
                self.table.on_added(summary, *total, now, api);
                self.table.select_newest_if_untouched(api);
            }
            // CQ-5: a pending row got its end: the row changes in place and
            // the exchange shown for it is read again.
            EngineNotice::HistoryUpdated { summary } => {
                self.table.on_updated(summary, now, api);
                if self
                    .loaded
                    .as_ref()
                    .is_some_and(|l| l.record.summary.id == summary.id)
                {
                    self.loaded = None;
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
            EngineNotice::ScopeChanged if self.table.filter.is_on(FilterToggle::InScope) => {
                self.table.on_scope_changed(api)
            }
            EngineNotice::Resync(snap) => self.table.on_changed(snap.history, api),
            EngineNotice::HistoryPage {
                request,
                result,
                tally,
            } => {
                self.seen(tally.as_ref().and_then(|t| t.last_id));
                for row in result.iter().flatten() {
                    self.note_source(&row.source);
                }
                if self.on_show_wait(*request, result, api, now) {
                    // QA-2464: a Show in Traffic's existence check.
                } else if !self.seek.on_page(&mut self.table, *request, result, api) {
                    self.table.on_page(*request, result, tally.as_ref(), api);
                    self.table.select_newest_if_untouched(api);
                }
            }
            EngineNotice::HistoryCount { request, result } => {
                if !self.on_probe(*request, result, api) {
                    self.seen(result.as_ref().ok().and_then(|t| t.last_id));
                    self.table.on_count(*request, result, api);
                }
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

    // ---- context menus ------------------------------------------------------

    /// Pause / resume, Clear and Show all.
    fn log_entries(&self) -> Vec<Entry> {
        let pause = if self.is_paused() {
            "Resume logging"
        } else {
            "Pause logging"
        };
        vec![
            Item::new(Action::Logger(LoggerCmd::TogglePause))
                .label(pause)
                .into(),
            Item::new(Action::Logger(LoggerCmd::Clear))
                .label("Clear the log…")
                .enabled_if(self.table.total() != Some(0), "nothing to clear")
                .into(),
            Item::new(Action::Logger(LoggerCmd::ShowAll))
                .label("Show cleared and paused requests")
                .enabled_if(self.has_gaps(), "nothing left out")
                .into(),
        ]
    }

    /// The row menu: send, copy-as, highlight, comment, delete, then the
    /// log's own items.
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
        let loaded = self.selected_record();
        let request = blocked.or(loaded.is_none().then_some("loading"));
        let response = request.or(loaded
            .is_some_and(|l| l.record.response.is_none())
            .then_some("no response"));
        entries.push(
            Item::new(Action::SendToTransmuter)
                .enabled_if(request.is_none(), request.unwrap_or_default())
                .into(),
        );
        entries.extend(menu::scry_row_entries(request, response));
        entries.extend(menu::replay_entries(blocked));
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
            Entry::Separator,
        ]);
        entries.extend(self.log_entries());
        // UX-01-02: the header's menu, by keyboard.
        if row.is_some() {
            entries.push(Item::new(Action::ColumnMenu).into());
        }
        Menu::new(entries)
    }

    /// The lens list's folded columns (U3), from the table's facets.
    /// What the Traffic tree reads of the log (ST5,
    /// [`super::traffic_view`]).
    pub(crate) fn traffic_src(&self, index: TabId) -> super::traffic_view::Src<'_> {
        super::traffic_view::Src {
            view: "all",
            context: Context::Logger,
            index,
            label: "Log",
            set: &lens_list::LOGGER_SET,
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
                original: false,
            }),
            peeked: self.loaded.as_ref().map(|l| super::traffic_view::Shown {
                record: &l.record,
                request: &l.request,
                response: l.response.as_ref(),
                bars: None,
                original: false,
            }),
            load_error: self.load_error.as_ref().map(|(id, e)| (*id, e.as_str())),
            decoded: &self.decoded,
            render: None,
            pane_switch: false,
            rewrite: None,
            enrich: None,
            start: false,
        }
    }

    pub(crate) fn folds(&self) -> Vec<lens_list::Fold> {
        lens_list::folds(
            &lens_list::LOGGER_SET,
            &self.lens,
            &self.hidden,
            self.table.facets(),
        )
    }

    /// The header menu of column `c`: sort, then column visibility.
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
            Entry::Separator,
        ];
        entries.extend(lens_list::toggle_entries(
            &lens_list::LOGGER_SET,
            &self.lens,
            &self.hidden,
        ));
        Menu::new(entries)
    }
}

/// What the app knows about the Logger tab: its title, keymap context,
/// `[layout.logger]` key, lens placements and menu rows
/// (`docs/arch/tabs-and-views.md` section 6.3).
pub static DESCRIPTOR: crate::tools::descriptor::TabDescriptor = {
    use crate::action::Action;
    use crate::action::Category;
    use crate::keymap::Context;
    use crate::shell::lens::Lens;
    use crate::shell::lens::LensView;
    use crate::tools::descriptor::{Count, GoList, LensPlacement, PaletteEntry, TabDescriptor};
    use crate::tools::ToolId;
    use std::borrow::Cow;

    const LENS: &[LensPlacement] = &[LensPlacement::counted_view(
        Lens::Traffic,
        LensView::All,
        "all",
        Action::SelectTab(ToolId::Logger.tab()),
        Count::Tool,
    )];
    const PALETTE: &[PaletteEntry] = &[PaletteEntry::new(
        GoList::Tabs,
        2,
        "Logger",
        Action::SelectTab(ToolId::Logger.tab()),
    )];
    TabDescriptor {
        title: Cow::Borrowed("Logger"),
        keymap_context: Some(Context::Logger),
        layout_key: Cow::Borrowed("logger"),
        category: Some(Category::Logger),
        settings_section: None,
        lens: Cow::Borrowed(LENS),
        bench: None,
        palette: Cow::Borrowed(PALETTE),
    }
};

impl ToolView for Logger {
    fn id(&self) -> ToolId {
        ToolId::Logger
    }

    fn tool_context(&self) -> Option<Context> {
        DESCRIPTOR.keymap_context
    }

    fn side_page(&self) -> Option<crate::shell::bars::SidePage> {
        (!self.traffic.page.places).then(|| page::side_page(true))
    }

    fn side_entry(
        &self,
        id: &str,
        at: hexe_core::tree::NodeId,
        resolve: &mut Vec<(hexe_core::tree::NodeId, hexe_core::tree::ActionName, Action)>,
    ) -> Option<hexe_core::tree::NodeSpec> {
        page::entry(&self.page_src(), id, at, resolve)
    }

    fn side_focus(&mut self) -> bool {
        if self.traffic.page.places || self.input.is_some() {
            return false;
        }
        if self.traffic.exchange {
            self.close_exchange();
        }
        self.panes.set_focus(LOG);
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
        page::item(self.page_src(), id, node, view, cx)
    }

    fn panes(&self) -> &PaneSet {
        &self.panes
    }

    fn panes_mut(&mut self) -> &mut PaneSet {
        &mut self.panes
    }

    fn pane_rects(&self, area: Rect) -> Vec<Rect> {
        self.rects(area).to_vec()
    }

    crate::tools::resizable_self!();
    crate::tools::lens_data_self!();
    crate::tools::lifecycle_self!();
    crate::tools::modal_self!();
    crate::tools::tutorial_self!();
    crate::tools::sources_self!();

    fn focus_at_edge(&self, forward: bool) -> bool {
        if self.input.is_some() {
            return false;
        }
        let order = self.lens_focus_order();
        let edge = if forward { order.last() } else { order.first() };
        edge == Some(&self.panes.focus())
    }

    fn focus_edge(&mut self, first: bool) {
        let order = self.lens_focus_order();
        let pane = if first { order.first() } else { order.last() };
        if let Some(p) = pane {
            self.panes.set_focus(*p);
        }
    }

    fn tree(&self) -> crate::dispatch::LensTree {
        // ST5: drawn from the Traffic tree. The tab id is only the rows'
        // hit owner, never in the tree.
        super::traffic_view::lens_tree(&self.traffic_src(TabId(0)))
    }

    fn text_field(&mut self) -> Option<crate::ui::roles::field::TextField<'_>> {
        use crate::ui::roles::field::{help, TextField};
        match self.panes.focus() {
            LOG => match self.input.as_mut()? {
                Input::Filter(f) => Some(TextField::new(f, help::FILTER)),
            },
            pane if self.find_typing(pane) => self.bars.text_field(pane == RESPONSE),
            _ => None,
        }
    }

    fn pane_chain(&self, pane: usize) -> Vec<Context> {
        let mut chain = match pane {
            LOG if self.input.is_some() => {
                vec![Context::TextInput, Context::List, Context::History]
            }
            LOG => vec![Context::List, Context::History],
            // A find field of the pane's bottom bar has the keys.
            REQUEST | RESPONSE if self.find_typing(pane) => vec![Context::TextInput],
            REQUEST | RESPONSE => vec![Context::Editor],
            _ => Vec::new(),
        };
        chain.push(Context::Logger);
        chain
    }

    fn point_at(&mut self, at: &MouseAt, cx: &mut ToolCx) {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn HistoryApi);
        match &at.target {
            Some(HitTarget::Row { pane: LOG, row, .. }) => {
                // Selects only: a right press never toggles the peek
                // (UX-03-02's second click is a left click's).
                self.close_input(Close::Keep, api, cx.now());
                self.panes.set_focus(LOG);
                self.table.select(*row, api);
            }
            Some(HitTarget::Pane { pane, .. }) if *pane != LOG => {
                let ed = self.loaded.as_mut().and_then(|l| match *pane {
                    REQUEST => Some(&mut l.request),
                    RESPONSE => l.response.as_mut(),
                    _ => None,
                });
                if let Some(ed) = ed {
                    ed.point_at(at.column, at.row);
                }
            }
            _ => {}
        }
        self.sync_record(api);
    }

    fn receive(&mut self, request: &AppRequest, cx: &mut ToolCx) -> bool {
        // M9b: a `FilterHistory` pivot narrows the Logger to the structured
        // filter it carries (host / param text / source).
        if let AppRequest::ShowLoggerFilter(text) = request {
            let now = cx.now();
            let api = api_of(cx);
            let api = api.as_ref().map(|a| a as &dyn HistoryApi);
            self.input = None;
            self.panes.set_focus(LOG);
            self.table.set_text(text, now);
            self.table.flush_text(api);
            return true;
        }
        // BX3: a host from HEXE's browser joins the user's filter as a
        // `host:` term (never replacing what they built).
        if let AppRequest::TrafficHost(host) = request {
            let now = cx.now();
            let api = api_of(cx);
            let api = api.as_ref().map(|a| a as &dyn HistoryApi);
            let text = with_host_term(&self.table.filter.text, self.browser_host.as_deref(), host);
            self.browser_host = Some(host.clone());
            self.input = None;
            self.panes.set_focus(LOG);
            self.table.set_text(&text, now);
            self.table.flush_text(api);
            return true;
        }
        // UA2: evidence held elsewhere lands on its own row, selected.
        if let AppRequest::ShowInTraffic { id, filter, mark } = request {
            let api = api_of(cx);
            let api = api.as_ref().map(|a| a as &dyn HistoryApi);
            self.show_in_traffic(*id, filter.as_deref(), mark.clone(), api, cx);
            return true;
        }
        false
    }

    fn column_menu(&self) -> Option<(String, Menu)> {
        if self.input.is_some() {
            return None;
        }
        let (c, _) = self.table.sort();
        Some((c.header().to_owned(), self.header_menu(c)))
    }

    fn context_menu(&self, at: &MenuTarget) -> Option<Menu> {
        if self.input.is_some() {
            return None;
        }
        if let MenuTarget::Pointer(p) = at {
            match &p.target {
                Some(HitTarget::Button(a)) => {
                    return match **a {
                        Action::History(HistoryAction::SortBy(c)) => Some(self.header_menu(c)),
                        _ => None,
                    };
                }
                Some(HitTarget::Row { pane: LOG, .. }) => return Some(self.row_menu()),
                _ => {}
            }
        }
        let pane = self.panes.focus();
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

    fn focused_editor(&self) -> Option<super::FocusedEditor<'_>> {
        let loaded = self.loaded.as_ref()?;
        let (editor, stem) = match self.panes.focus() {
            REQUEST if self.brief_focused() => return None,
            REQUEST => (&loaded.request, "logger-request"),
            RESPONSE => (loaded.response.as_ref()?, "logger-response"),
            _ => return None,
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

    fn hints(&self) -> &'static [Hint] {
        match self.panes.focus() {
            LOG => match self.input {
                Some(Input::Filter(_)) => FILTER_HINTS,
                None if self.keys_on_page() => page::HINTS,
                None if self.is_paused() => PAUSED_HINTS,
                // Nothing logged: the log's own hints, no `Enter open`.
                None if self.log_empty() => PANES[LOG].hints,
                None if self.traffic.previewing() => super::peek::LIST_HINTS_WIDE,
                None if self.traffic.peek.open => super::peek::LIST_HINTS_PEEKING,
                None => super::peek::LIST_HINTS,
            },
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
        self.handle_with(action, api, cx)
    }

    fn scroll_pane(&mut self, pane: usize, delta: i32, wheel: &Action, cx: &mut ToolCx) {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn HistoryApi);
        if matches!(pane, super::peek::PANE_REQUEST | super::peek::PANE_RESPONSE) {
            self.scroll_peek(pane, delta, wheel, cx);
        } else if pane == REQUEST && self.brief_focused() {
            self.brief_action(if delta < 0 {
                &Action::ScrollUp
            } else {
                &Action::ScrollDown
            });
        } else if pane == LOG {
            self.table.scroll_by(delta, api);
        } else {
            self.editor_action(pane, wheel, cx);
        }
    }

    fn on_layout(&mut self, hits: &HitMap, index: TabId) -> bool {
        use crate::tools::traffic_view::SLOT_COLUMN;
        let mut changed = self.traffic.page.on_layout(hits, index);
        let mut rows_drawn = false;
        let mut preview = None;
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
                    changed |= self.table.set_view_rows(r.height, None);
                    self.rows_area = Some(r);
                    rows_drawn = true;
                }
                (SLOT_BODY, LayoutNote::Area(r)) => self.traffic.body = Some(r),
                (pane, LayoutNote::Editor(view)) => {
                    if let Some(l) = self.loaded.as_mut() {
                        match pane {
                            REQUEST => {
                                l.request.set_view(view);
                            }
                            RESPONSE => {
                                if let Some(ed) = l.response.as_mut() {
                                    ed.set_view(view);
                                }
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        // U4: the peek opened; the selected row sits mid-list.
        if rows_drawn && std::mem::take(&mut self.traffic.recenter) {
            if let Some(sel) = self.table.selected() {
                self.table.scroll_to(sel, None);
                changed = true;
            }
        }
        // U3: facets are asked for once the list has been drawn.
        // The first time also draws again: the list's hints and its
        // newest-row cursor start then.
        if rows_drawn && !self.table.facets_wanted() {
            self.table.set_facets_wanted(true);
            changed = true;
        }
        changed |= self.traffic.set_preview(preview);
        changed |= self.fit_views();
        // The bottom bars' hits follow the exchange shown.
        if let Some(l) = self.loaded.as_mut() {
            changed |= self.bars.sync(&mut l.request, l.response.as_mut());
        }
        changed |= self.keep_focus_kind();
        changed |= self.sync_numbers();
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
            let pretty = self.traffic.resp_view == super::peek::MsgView::Pretty;
            let limit = super::proxy::view_limit(pretty);
            let ed = self.loaded.as_mut().and_then(|l| l.response.as_mut());
            self.decoded
                .on_decoded(*request, view.as_deref(), ed, limit);
        }
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn HistoryApi);
        self.on_notice(notice, api, cx.now());
        // E6: a newly loaded record gets the view the switch asks for.
        self.sync_decoded(cx);
        if let Some(text) = self.show_note.take() {
            cx.toast(text, crate::toast::ToastLevel::Info);
        }
        if let Some(text) = self.seek.take_note(&mut self.table) {
            // The row is gone or filtered out: its mark never applies later.
            self.mark = None;
            cx.toast(text, crate::toast::ToastLevel::Info);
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

impl crate::tools::Sources for Logger {
    fn compare_source(&self, part: super::ComparePart) -> Option<super::CompareSource> {
        if self.panes.focus() != LOG {
            return None;
        }
        let record = &self.selected_record()?.record;
        let id = record.summary.id;
        let (bytes, what) = match part {
            super::ComparePart::Request => (record.request.clone(), "request"),
            super::ComparePart::Response => (record.response.clone()?, "response"),
        };
        Some(super::CompareSource {
            bytes,
            label: format!("Logger {id} · {what}"),
            origin: Some(super::CompareOrigin {
                id,
                source: Some(record.summary.source.clone()),
            }),
            pasted: false,
        })
    }

    fn graph_node(&self) -> Option<hexe_core::graph::view::EntityRef> {
        // The selected log row is a transaction (request) node (M9b).
        self.table.selected_id().map(|id| {
            hexe_core::graph::view::EntityRef::Node(hexe_core::graph::NodeId::Request(id))
        })
    }

    fn tag_target(&self) -> Option<crate::tags::TagTarget> {
        self.selected().map(crate::tags::TagTarget::row)
    }

    fn no_tag_target(&self) -> Option<&'static str> {
        self.selected().is_none().then_some(page::NOTHING_TO_TAG)
    }

    fn origin_tags(&self) -> Vec<String> {
        self.selected().map(|r| r.tags.clone()).unwrap_or_default()
    }

    fn filter_tag(&self) -> Option<String> {
        self.table.filter.one_tag()
    }

    fn save_source(&self) -> Option<crate::app::save_file::SaveSource> {
        // E7: the loaded row's record, whole (the viewers hold a cut).
        let l = self.loaded.as_ref()?;
        Some(crate::app::save_file::SaveSource {
            request: Some(l.record.request.clone()),
            response: l.record.response.clone(),
            url: Some(l.record.summary.url.clone()),
            https: l.record.summary.scheme == hexe_core::net::Scheme::Https,
        })
    }

    fn finding_source(&self) -> Result<super::findings::source::FindingSource, &'static str> {
        use hexe_core::findings::Side;
        let row = self.selected().ok_or(super::findings::source::NO_SOURCE)?;
        let loaded = self.selected_record();
        let focused = loaded.and_then(|l| match self.panes.focus() {
            REQUEST => Some((&l.request, Side::Request)),
            RESPONSE => l.response.as_ref().map(|e| (e, Side::Response)),
            _ => None,
        });
        Ok(super::findings::source::from_history(
            row,
            loaded.map(|l| &*l.record),
            focused,
            "Logger",
        ))
    }

    fn quick_cast_source(&self) -> Result<super::QuickCastSource, &'static str> {
        // QC1: the detail's request pane, going where the logged row went.
        let loaded = self
            .loaded
            .as_ref()
            .filter(|_| self.panes.focus() == REQUEST)
            .ok_or(super::QUICK_CAST_NO_REQUEST)?;
        super::QuickCastSource::from_editor(
            &loaded.request,
            Some(target_of(&loaded.record.summary)),
        )
    }
}

impl crate::tools::Modal for Logger {
    fn on_dialog(&mut self, id: DialogId, confirmed: bool, cx: &mut ToolCx) {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn HistoryApi);
        self.on_dialog_with(id, confirmed, api, cx);
    }
}

impl crate::tools::Lifecycle for Logger {
    fn deadline(&self) -> Option<Instant> {
        use super::proxy::pretty_deadline;
        let shown = self.loaded.as_ref();
        [
            self.table.deadline(),
            self.pending_peek.map(|(_, at)| at),
            shown.and_then(|l| pretty_deadline(&l.request)),
            shown
                .and_then(|l| l.response.as_ref())
                .and_then(pretty_deadline),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn on_tick(&mut self, now: Instant, cx: &mut ToolCx) {
        if let Some(l) = self.loaded.as_mut() {
            super::proxy::tick_pretty(&mut l.request);
            if let Some(ed) = l.response.as_mut() {
                super::proxy::tick_pretty(ed);
            }
        }
        // UX-03-02: the second click's peek once no double click came.
        if let Some((row, at)) = self.pending_peek {
            if now >= at {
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
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn HistoryApi);
        self.table.on_tick(now, api);
        self.sync_record(api);
    }

    fn on_attach(&mut self, cx: &mut ToolCx) {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn HistoryApi);
        self.table.requery(api);
    }

    fn on_show(&mut self, _cx: &mut ToolCx) {
        // §19: Traffic comes back with its page.
        self.traffic.page.places = false;
    }

    fn config_applied(&mut self, config: &std::sync::Arc<crate::config::Config>, _cx: &mut ToolCx) {
        self.traffic.fold = config.settings.ui.fold_list();
        self.apply_traffic_layout(config.settings.ui.traffic_layout());
    }
}

impl crate::tools::LensData for Logger {
    fn open_for_insertion(&mut self) -> bool {
        // UX-03-03 #2: `F9 points` from the list opens the selected row's
        // exchange on its request (one action, not a `focus one` refusal).
        if self.selected_record().is_none() {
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
        self.traffic.page.places = false;
        if self.traffic.exchange {
            self.close_exchange();
            return true;
        }
        if self.panes.focus() != LOG {
            self.panes.set_focus(LOG);
            return true;
        }
        false
    }

    fn drilled_in(&self) -> bool {
        self.traffic.exchange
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
        if !(self.traffic.exchange || self.traffic.previewing()) {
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
        true
    }

    fn go_to_id(&mut self, id: HistoryId, cx: &mut ToolCx) -> super::GoTo {
        let api = api_of(cx);
        let api = api.as_ref().map(|a| a as &dyn HistoryApi);
        self.panes.set_focus(LOG);
        let found = self.seek.start(&mut self.table, id, api);
        self.sync_record(api);
        found
    }

    fn search_bodies(&mut self, cx: &mut ToolCx) -> bool {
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
}

impl crate::tools::TutorialFacts for Logger {
    fn peek_on_screen(&self) -> bool {
        !self.traffic.exchange
            && self.traffic.peek.open
            && self.traffic.form() == super::traffic_layout::Form::Peek
    }
}

impl crate::tools::Resizable for Logger {
    fn split_panes(&self) -> &crate::tools::PaneSet {
        ToolView::panes(self)
    }

    fn split_panes_mut(&mut self) -> &mut crate::tools::PaneSet {
        ToolView::panes_mut(self)
    }

    // Resizable split panes: boundary 0 = log/detail, 1 = request/response.
    // U5: a third ratio is the lens list's share (`0` = the default).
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
        let body = area;
        !self.rr_side_by_side(body)
    }

    fn resize_split(&mut self, boundary: usize, delta_cells: i32, area: Rect) {
        if let Some(c) = lens_list::column_at(boundary) {
            self.lens.resize(c, delta_cells);
            return;
        }
        if self.traffic.exchange {
            // An opened exchange: request │ response over the whole body
            // (`TrafficLens::rects`).
            if boundary == 1 {
                let body = area;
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
        // The focused pane grows: the list or the exchange across the
        // list/exchange divider; request or response inside an opened
        // exchange.
        let list = self.panes.focus() == LOG;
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
        self.rr_cols = Some(!self.rr_cols.unwrap_or(true));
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

impl Logger {
    /// A dialog's answer, with `api` (the engine, or a fake).
    pub fn on_dialog_with(
        &mut self,
        id: DialogId,
        confirmed: bool,
        api: Option<&dyn HistoryApi>,
        cx: &mut ToolCx,
    ) {
        let Some(ask) = self.pending.answer(id) else {
            return;
        };
        if !confirmed {
            return;
        }
        match ask {
            Ask::Clear(last) => {
                self.clear(last, api);
                cx.toast(
                    "Log cleared · the row menu shows it again",
                    ToastLevel::Success,
                );
            }
            Ask::Delete(ids) => {
                let Some(api) = api else {
                    cx.toast("History is not available yet", ToastLevel::Info);
                    return;
                };
                let n = ids.len();
                api.delete(ids);
                let s = if n == 1 { "" } else { "s" };
                cx.toast(format!("Deleted {n} request{s}"), ToastLevel::Success);
            }
        }
    }
}

/// `text` with a `host:<host>` term (BX3): appended unless the same term is
/// there already. An earlier `host:` term the user typed stays written and,
/// two terms being an AND since E9, narrows the list with it.
/// `text` with `host:<host>` added once. `previous` is the host an earlier
/// browser jump added: its term is replaced, not kept beside the new one
/// (a `host:` term the user typed stays).
pub(crate) fn with_host_term(text: &str, previous: Option<&str>, host: &str) -> String {
    let term = format!("host:{host}");
    let old = previous.map(|p| format!("host:{p}"));
    let kept: Vec<&str> = text
        .split_whitespace()
        .filter(|w| old.as_deref().is_none_or(|o| !w.eq_ignore_ascii_case(o)))
        .collect();
    let joined = kept.join(" ");
    let trimmed = joined.as_str();
    if trimmed
        .split_whitespace()
        .any(|w| w.eq_ignore_ascii_case(&term))
    {
        return trimmed.to_owned();
    }
    if trimmed.is_empty() {
        term
    } else {
        format!("{trimmed} {term}")
    }
}
