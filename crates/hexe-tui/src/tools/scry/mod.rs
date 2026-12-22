//! Scry (H3): two item lists and a side-by-side comparison.
//! Spec: `docs/ux/scry.md`.
//!
//! # Model
//!
//! **Items** are byte copies of messages or selections, added by *Send to
//! Scry* from any message editor (the selection, else the whole
//! message), from Proxy history and Ritual result rows (request or
//! response), or by pasting into an item list. Both lists show every item,
//! the row picked in the *Item 1* list is compared with the row
//! picked in the *Item 2* list. Sending an item picks the two newest.
//!
//! **Compare words / bytes** diffs the two picks with
//! [`hexe_core::compare`]; the result is shown in two read-only editors
//! (*Item 1 diff*, *Item 2 diff*), raw bytes with the differences drawn as
//! theme-styled overlays ([`OverlayKind::Change`]). Scrolling either side
//! by wheel, `Ctrl+↑/↓` or `PgUp/PgDn` scrolls both; *Next / Previous
//! difference* selects the difference in both editors and scrolls each to
//! it, which re-aligns them.
//!
//! # Off the UI thread
//!
//! Small pairs run here ([`CompareJob::run_inline`], a few milliseconds at
//! most); anything larger goes to the engine ([`ScryApi::compare`], the
//! blocking pool) and the reply arrives through [`ToolView::on_engine`]
//! tagged with its request id. Only the latest request counts; until it
//! lands the comparison panes say `Comparing…`. Without an engine (still
//! starting) the job is sent on attach.

pub mod actions;
mod render;
#[cfg(test)]
mod tests;
mod tree;

use std::time::Instant;

use hexe_core::compare::{Comparison, Mode};
use hexe_core::http::HttpMessage;
use ratatui::layout::{Position, Rect};

use self::actions::ScryCmd;
use super::{
    handle_pane_navigation, AppRequest, CompareOrigin, ComparePart, CompareSource, FocusedEditor,
    Handled, Hint, PaneSet, PaneSpec, RenderCx, Split, SplitPct, ToolCx, ToolId, ToolView,
    MIN_PANE_ROWS,
};
use crate::action::{Action, MouseAt};
use crate::config::EditorContext;
use crate::editor::{Editor, EditorOutcome, EditorView};
#[cfg(test)] // the tests name them through `super::*`
use crate::editor::{OverlayKind, ViewMode};
use crate::engine::compare::CompareJob;
use crate::engine::{EngineHandle, EngineNotice, RequestId};
use crate::hit::{HitMap, HitTarget, LayoutNote};
use crate::keymap::chord::Key;
use crate::keymap::{Context, KeyChord, Mods};
use crate::menu::{self, Entry, Item as MenuItem, Menu, MenuTarget};
use crate::scry::view::{diff_options, differences, DiffLayout, DiffView, Step};
use crate::toast::ToastLevel;
use crate::tools::tab::TabId;

/// Most items kept; sending one more drops the oldest.
pub const MAX_ITEMS: usize = 50;
/// Bytes of a message read for its list preview.
const PREVIEW_BYTES: usize = 256;

/// Pane index of the Item 1 list.
pub const LIST1: usize = 0;
/// Pane index of the Item 2 list.
pub const LIST2: usize = 1;
/// Pane index of the Item 1 diff.
pub const DIFF1: usize = 2;
/// Pane index of the Item 2 diff.
pub const DIFF2: usize = 3;
/// Layout-note slots of the list rows (`SLOT_ROWS + list`).
const SLOT_ROWS: usize = 10;
/// Layout-note slot of the unified diff pane's row area.
const SLOT_UNIFIED: usize = 20;

const PANES: &[PaneSpec] = &[
    PaneSpec {
        title: "Item 1",
        context: Context::List,
        empty: &[
            "Nothing to compare yet",
            "Use Send to Scry on two messages",
            "Or paste text here",
        ],
        hints: &[],
    },
    PaneSpec {
        title: "Item 2",
        context: Context::List,
        empty: &["No items yet", "Both lists show every item"],
        hints: &[],
    },
    PaneSpec {
        title: "Item 1 diff",
        context: Context::Editor,
        empty: &["No comparison yet", "Differences appear here"],
        hints: &[],
    },
    PaneSpec {
        title: "Item 2 diff",
        context: Context::Editor,
        empty: &["No comparison yet", "Pick item 1 and item 2 above"],
        hints: &[],
    },
];

const HINT_WORDS: Hint = Hint::new(Action::Scry(ScryCmd::Compare(Mode::Words)), "words");
const HINT_BYTES: Hint = Hint::new(Action::Scry(ScryCmd::Compare(Mode::Bytes)), "bytes");
const HINT_NEXT: Hint = Hint::with_key(Action::Scry(ScryCmd::NextDiff), "next", "ctrl+shift+.");
const HINT_PREV: Hint = Hint::with_key(Action::Scry(ScryCmd::PrevDiff), "prev", "ctrl+shift+,");
const HINT_VIEW: Hint = Hint::new(Action::Scry(ScryCmd::CycleView), "view");
const HINT_EXPAND: Hint = Hint::new(Action::ExpandSelection, "expand");

const COMPARE_HINTS: &[Hint] = &[HINT_WORDS, HINT_BYTES];
const DIFF_HINTS: &[Hint] = &[HINT_NEXT, HINT_PREV, HINT_VIEW];
const SELECTION_HINTS: &[Hint] = &[HINT_EXPAND, HINT_NEXT, HINT_PREV];
const NO_HINTS: &[Hint] = &[];

/// Reason on menu rows that need a comparison.
const NO_COMPARISON: &str = "no comparison";
/// Reason on menu rows that need an item.
const NO_ITEM: &str = "no item";
/// Reason on an item's source rows when it was pasted (UA2).
const PASTED: &str = "pasted text";
/// Reason on an item's source rows when it came from no stored exchange
/// (an editor selection in Recast, a Ritual result, a Render view).
const NO_EXCHANGE: &str = "not from Traffic";
/// Reason on Create finding / Add as evidence for an item from a stored
/// exchange: the finding is made from its row in Traffic.
const FINDING_VIA_TRAFFIC: &str = "via Show in Traffic";
/// The label of a pasted item.
const PASTED_LABEL: &str = "Pasted";

/// What Scry needs from the engine, as a trait so tests can answer
/// with a fake ([`EngineHandle`] is the real one).
pub trait ScryApi {
    /// Runs `job` off the UI thread; the answer arrives as
    /// [`EngineNotice::Compared`] with the returned id.
    fn compare(&self, job: CompareJob) -> RequestId;
}

impl ScryApi for EngineHandle {
    fn compare(&self, job: CompareJob) -> RequestId {
        EngineHandle::compare(self, job)
    }
}

/// One item of the lists.
#[derive(Debug, Clone)]
pub struct Item {
    /// Its number (`#3`), unique for the session.
    pub id: u32,
    /// The bytes.
    pub msg: HttpMessage,
    /// Where it came from (`Proxy #12 · response`).
    pub label: String,
    /// Its first line, made safe to draw.
    pub preview: String,
    /// The stored exchange it was taken from (UA2: Show in Traffic, Send
    /// to Recast / Ritual); `None` for pasted text and editor selections
    /// outside Traffic.
    pub origin: Option<CompareOrigin>,
    /// Pasted text, or a copy of it (QA: told by kind, not by label).
    pub pasted: bool,
}

impl Item {
    /// Why the item's source rows (Show in Traffic, Send to Recast /
    /// Ritual) cannot act, or its exchange.
    fn exchange(&self) -> Result<&CompareOrigin, &'static str> {
        match &self.origin {
            Some(o) => Ok(o),
            None if self.pasted => Err(PASTED),
            None => Err(NO_EXCHANGE),
        }
    }
}

/// A comparison on screen: the shared Scry [`DiffView`] and the item
/// numbers it compares.
#[derive(Debug)]
pub struct Shown {
    /// Item numbers compared (item 1, item 2).
    pub ids: [u32; 2],
    /// The diff, its editors and current difference.
    pub view: DiffView,
}

impl std::ops::Deref for Shown {
    type Target = DiffView;

    fn deref(&self) -> &DiffView {
        &self.view
    }
}

impl std::ops::DerefMut for Shown {
    fn deref_mut(&mut self) -> &mut DiffView {
        &mut self.view
    }
}

/// A comparison asked for and not answered yet.
#[derive(Debug)]
struct Pending {
    /// The engine request, once sent (`None` while the engine starts).
    request: Option<RequestId>,
    /// What to run.
    job: CompareJob,
    /// Item numbers (item 1, item 2).
    ids: [u32; 2],
}

/// The Scry tool.
#[derive(Debug)]
pub struct Scry {
    panes: PaneSet,
    /// Resizable split panes: the item-lists row height vs the diff panes
    /// below (the only boundary; the left/right halves stay even). `None`
    /// keeps the default height formula.
    lists_split: SplitPct,
    items: Vec<Item>,
    next_id: u32,
    /// The item picked in each list, by number.
    pick: [Option<u32>; 2],
    /// First row shown in each list.
    top: [usize; 2],
    /// Rows each list showed at the last frame.
    rows: [u16; 2],
    /// Each list's row area at the last frame.
    areas: [Option<Rect>; 2],
    pending: Option<Pending>,
    shown: Option<Box<Shown>>,
    /// Why the last comparison did not run.
    failed: Option<String>,
    /// Show compared items as hex.
    hex: bool,
    /// Side by side or unified (Scry's layouts).
    layout: DiffLayout,
    /// Each diff editor's geometry at the last frame.
    views: [Option<EditorView>; 2],
}

impl Default for Scry {
    fn default() -> Self {
        Self {
            panes: PaneSet::new(PANES, Split::Rows(&[25, 25, 25, 25])),
            lists_split: SplitPct::new(35),
            items: Vec::new(),
            next_id: 1,
            pick: [None, None],
            top: [0, 0],
            rows: [0, 0],
            areas: [None, None],
            pending: None,
            shown: None,
            failed: None,
            hex: false,
            layout: DiffLayout::SideBySide,
            views: [None, None],
        }
    }
}

/// The first line of `bytes` as drawable text (a status line without its
/// protocol): controls, invisible and bidi characters become `·`, invalid
/// UTF-8 `�`.
pub fn preview(bytes: &[u8]) -> String {
    let head = bytes.get(..bytes.len().min(PREVIEW_BYTES)).unwrap_or(bytes);
    let line = head
        .split(|b| *b == b'\n' || *b == b'\r')
        .next()
        .unwrap_or_default();
    // A status line drops its protocol (`HTTP/1.1 200 OK` → `200 OK`) so
    // responses differ in the first cells; requests are kept whole.
    let line = match line.iter().position(|b| *b == b' ') {
        Some(sp) if line.starts_with(b"HTTP/") => line.get(sp + 1..).unwrap_or(line),
        _ => line,
    };
    String::from_utf8_lossy(line)
        .chars()
        .map(|c| {
            if c.is_control() || hexe_core::http::display::is_hidden_char(c) {
                '·'
            } else {
                c
            }
        })
        .collect()
}

impl Scry {
    /// The resized lists-row percentage, if the user changed it (resizable
    /// split panes); `None` keeps the default height formula.
    pub(super) fn lists_pct(&self) -> Option<u16> {
        self.lists_split.value()
    }

    /// The items, oldest first.
    #[cfg(test)]
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// The item number picked in list `list` (0 or 1).
    pub fn picked(&self, list: usize) -> Option<u32> {
        self.pick.get(list).copied().flatten()
    }

    /// The comparison on screen.
    #[cfg(test)]
    pub fn shown(&self) -> Option<&Shown> {
        self.shown.as_deref()
    }

    /// True while a comparison is running.
    #[cfg(test)]
    pub fn comparing(&self) -> bool {
        self.pending.is_some()
    }

    /// Why the last comparison did not run.
    #[cfg(test)]
    pub fn failed(&self) -> Option<&str> {
        self.failed.as_deref()
    }

    fn position(&self, id: u32) -> Option<usize> {
        self.items.iter().position(|i| i.id == id)
    }

    fn item(&self, id: Option<u32>) -> Option<&Item> {
        let id = id?;
        self.items.iter().find(|i| i.id == id)
    }

    /// Adds an item and picks the two newest; returns its number and
    /// whether the cap dropped an item the comparison on screen (or
    /// running) was of, which clears it.
    #[cfg(test)]
    pub fn add(&mut self, msg: HttpMessage, label: String) -> (u32, bool) {
        self.push(msg, label, None, false)
    }

    /// [`Self::add`] for bytes taken from a stored exchange (UA2).
    #[cfg(test)]
    pub fn add_from(
        &mut self,
        msg: HttpMessage,
        label: String,
        origin: Option<CompareOrigin>,
    ) -> (u32, bool) {
        self.push(msg, label, origin, false)
    }

    /// Adds an item (see [`Self::add`]); `pasted` marks pasted text.
    fn push(
        &mut self,
        msg: HttpMessage,
        label: String,
        origin: Option<CompareOrigin>,
        pasted: bool,
    ) -> (u32, bool) {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let preview = preview(msg.as_bytes());
        self.items.push(Item {
            id,
            msg,
            label,
            preview,
            origin,
            pasted,
        });
        while self.items.len() > MAX_ITEMS {
            self.items.remove(0);
        }
        let n = self.items.len();
        let newest = |k: usize| {
            n.checked_sub(k)
                .and_then(|i| self.items.get(i))
                .map(|i| i.id)
        };
        self.pick = match (newest(2), newest(1)) {
            (Some(a), b) => [Some(a), b],
            (None, b) => [b, None],
        };
        for list in [0, 1] {
            self.reveal(list);
        }
        (id, self.drop_stale())
    }

    /// Clears a comparison (shown, running or refused) of an item that is
    /// no longer in the lists (QA-93: the cap or *Remove* dropped it), so
    /// the panes and stepping never show items that do not exist. Returns
    /// whether it cleared anything.
    fn drop_stale(&mut self) -> bool {
        let gone =
            |items: &[Item], ids: [u32; 2]| ids.iter().any(|id| !items.iter().any(|i| i.id == *id));
        let mut cleared = false;
        if self
            .shown
            .as_ref()
            .is_some_and(|s| gone(&self.items, s.ids))
        {
            self.shown = None;
            cleared = true;
        }
        if self
            .pending
            .as_ref()
            .is_some_and(|p| gone(&self.items, p.ids))
        {
            self.pending = None;
            cleared = true;
        }
        if cleared {
            self.failed = None;
        }
        cleared
    }

    /// Scrolls list `list` so its pick is shown, and no further than
    /// needed to fill the list. Before the list has been laid out (items
    /// sent while Scry is off screen) its height is unknown, so it
    /// shows from the top until the first layout reveals the pick
    /// (QA-91: a guessed one-row height scrolled the early items away).
    fn reveal(&mut self, list: usize) {
        let rows = usize::from(self.rows.get(list).copied().unwrap_or(0));
        let at = self.picked(list).and_then(|id| self.position(id));
        let len = self.items.len();
        let Some(top) = self.top.get_mut(list) else {
            return;
        };
        if rows == 0 {
            *top = 0;
            return;
        }
        if let Some(at) = at {
            if at < *top {
                *top = at;
            } else if at >= *top + rows {
                *top = at + 1 - rows;
            }
        }
        *top = (*top).min(len.saturating_sub(rows));
    }

    /// Picks row `row` of list `list`.
    fn pick_row(&mut self, list: usize, row: usize) {
        let Some(id) = self.items.get(row).map(|i| i.id) else {
            return;
        };
        if let Some(p) = self.pick.get_mut(list) {
            *p = Some(id);
        }
        self.reveal(list);
    }

    /// Moves list `list`'s pick by `delta` rows (clamped).
    fn move_pick(&mut self, list: usize, delta: isize) {
        if self.items.is_empty() {
            return;
        }
        let last = self.items.len() - 1;
        let at = self
            .picked(list)
            .and_then(|id| self.position(id))
            .map_or(0, |i| i.saturating_add_signed(delta).min(last));
        self.pick_row(list, at);
    }

    /// Scrolls list `list` by `delta` rows without moving the pick.
    fn scroll_list(&mut self, list: usize, delta: i32) {
        let rows = usize::from(self.rows.get(list).copied().unwrap_or(0)).max(1);
        let max = self.items.len().saturating_sub(rows);
        if let Some(top) = self.top.get_mut(list) {
            let d = isize::try_from(delta).unwrap_or(0);
            *top = top.saturating_add_signed(d).min(max);
        }
    }

    // ---- comparing ----------------------------------------------------------

    /// Compares the two picks by `mode`.
    fn compare(&mut self, mode: Mode, api: Option<&dyn ScryApi>, cx: &mut ToolCx) {
        let (Some(a), Some(b)) = (self.item(self.picked(0)), self.item(self.picked(1))) else {
            let text = if self.items.len() < 2 {
                "Needs two items · Send to Scry adds one"
            } else {
                "Pick item 1 and item 2 first"
            };
            cx.toast(text, ToastLevel::Info);
            return;
        };
        let ids = [a.id, b.id];
        let job = CompareJob {
            left: a.msg.clone(),
            right: b.msg.clone(),
            mode,
        };
        self.failed = None;
        if let Some(result) = job.run_inline() {
            self.pending = None;
            self.finish(&job, ids, result.map_err(|e| e.to_string()), cx);
            return;
        }
        let request = api.map(|api| api.compare(job.clone()));
        self.pending = Some(Pending { request, job, ids });
    }

    /// Sends a job that waited for the engine.
    fn dispatch(&mut self, api: Option<&dyn ScryApi>) {
        let (Some(p), Some(api)) = (self.pending.as_mut(), api) else {
            return;
        };
        if p.request.is_none() {
            p.request = Some(api.compare(p.job.clone()));
        }
    }

    /// The engine answered request `id`.
    pub fn on_compared(
        &mut self,
        id: RequestId,
        result: &Result<Box<Comparison>, String>,
        cx: &mut ToolCx,
    ) {
        let Some(p) = self.pending.take_if(|p| p.request == Some(id)) else {
            return; // superseded
        };
        let result = result.clone().map(|c| *c);
        self.finish(&p.job, p.ids, result, cx);
    }

    /// Shows a comparison (or why there is none).
    fn finish(
        &mut self,
        job: &CompareJob,
        ids: [u32; 2],
        result: Result<Comparison, String>,
        cx: &mut ToolCx,
    ) {
        let result = match result {
            Ok(c) => c,
            Err(reason) => {
                self.failed = Some(reason);
                cx.toast("Not compared · see the comparison", ToastLevel::Warn);
                return;
            }
        };
        let n = result.hunks.len();
        let coarse = result.coarse;
        let view = DiffView::new(
            job.left.clone(),
            job.right.clone(),
            result,
            diff_options(self.hex),
            self.layout,
        );
        self.shown = Some(Box::new(Shown { ids, view }));
        if n == 0 {
            cx.toast("Items are identical", ToastLevel::Info);
        } else if coarse {
            cx.toast(
                format!("{} · some shown coarsely", differences(n)),
                ToastLevel::Warn,
            );
        } else {
            cx.toast_keys(
                format!("{} · {{scry.next_diff}} steps through", differences(n)),
                ToastLevel::Success,
            );
        }
    }

    /// Steps to the next (`forward`) or previous difference.
    fn step(&mut self, forward: bool, cx: &mut ToolCx) {
        let Some(s) = self.shown.as_mut() else {
            cx.toast_keys(
                "No comparison yet · {scry.words} compares",
                ToastLevel::Info,
            );
            return;
        };
        match s.step(forward) {
            Step::Moved => {}
            Step::Identical => cx.toast("Items are identical", ToastLevel::Info),
            Step::AtLast => cx.toast("Last difference", ToastLevel::Info),
            Step::AtFirst => cx.toast("First difference", ToastLevel::Info),
        }
    }

    /// Switches the diffs between side by side and unified (Scry).
    fn set_layout(&mut self, layout: DiffLayout) {
        self.layout = layout;
        if let Some(s) = self.shown.as_mut() {
            s.set_layout(layout);
        }
        // Unified is one pane: focus the first diff pane.
        if layout == DiffLayout::Unified && self.panes.focus() == DIFF2 {
            self.panes.set_focus(DIFF1);
        }
    }

    fn set_hex(&mut self, hex: bool) {
        self.hex = hex;
        if let Some(s) = self.shown.as_mut() {
            s.set_hex(hex);
        }
    }

    /// Removes the item picked in the focused list, or with a diff
    /// focused the item that side shows (QA-93). Removing a compared item
    /// clears the comparison.
    fn remove(&mut self, cx: &mut ToolCx) {
        let focus = self.panes.focus();
        let id = if (LIST1..=LIST2).contains(&focus) {
            self.picked(focus)
        } else {
            let side = focus - DIFF1;
            self.shown.as_ref().and_then(|s| s.ids.get(side).copied())
        };
        let Some(id) = id else {
            cx.toast("Pick an item in a list first", ToastLevel::Info);
            return;
        };
        let Some(at) = self.position(id) else {
            return;
        };
        self.items.remove(at);
        let fallback = self
            .items
            .get(at.min(self.items.len().saturating_sub(1)))
            .map(|i| i.id);
        for p in &mut self.pick {
            if *p == Some(id) {
                *p = fallback;
            }
        }
        for list in [0, 1] {
            self.reveal(list);
        }
        let text = if self.drop_stale() {
            format!("Removed #{id} · comparison cleared")
        } else {
            format!("Removed #{id}")
        };
        cx.toast(text, ToastLevel::Info);
    }

    /// The item the focused list has picked (UA2: the source rows act on
    /// it); `None` with a diff focused.
    fn focused_item(&self) -> Option<&Item> {
        let list = self.panes.focus();
        (list <= LIST2)
            .then(|| self.item(self.picked(list)))
            .flatten()
    }

    /// Show in Traffic (UA2, SCRY-02): Proxy history with the picked
    /// item's row selected; otherwise says why not.
    fn show_in_traffic(&mut self, cx: &mut ToolCx) {
        let Some(item) = self.focused_item() else {
            cx.toast("Pick an item in a list first", ToastLevel::Info);
            return;
        };
        // QA-2465: Traffic › all lists every tool's rows, so any stored
        // exchange is reachable; an empty filter clears one hiding it.
        match item.exchange() {
            Ok(o) => cx.request(AppRequest::ShowInTraffic {
                id: o.id,
                filter: Some(String::new()),
                mark: None,
            }),
            Err(why) => cx.toast(format!("#{} · {why}", item.id), ToastLevel::Info),
        }
    }

    /// Send to Recast / Ritual from an item list (UA2): the exchange the
    /// picked item came from, loaded off the UI thread and opened in a
    /// preloaded tab like the pivot of the same name (never sent, rule 9).
    fn send_item(&mut self, to_ritual: bool, cx: &mut ToolCx) {
        use hexe_core::graph::PivotAction;
        let Some(item) = self.focused_item() else {
            cx.toast("Pick an item in a list first", ToastLevel::Info);
            return;
        };
        match item.exchange() {
            Ok(o) => {
                let pivot = if to_ritual {
                    PivotAction::SendToRitual(o.id)
                } else {
                    PivotAction::SendToRecast(o.id)
                };
                cx.request(AppRequest::Run(Box::new(Action::Pivot(Box::new(pivot)))));
            }
            Err(why) => cx.toast(format!("#{} · {why}", item.id), ToastLevel::Info),
        }
    }

    fn clear(&mut self) {
        let (rows, areas, views) = (self.rows, self.areas, self.views);
        *self = Self {
            next_id: self.next_id,
            rows,
            areas,
            views,
            hex: self.hex,
            layout: self.layout,
            ..Self::default()
        };
    }

    fn command(&mut self, cmd: ScryCmd, api: Option<&dyn ScryApi>, cx: &mut ToolCx) {
        match cmd {
            ScryCmd::Compare(mode) => self.compare(mode, api, cx),
            ScryCmd::NextDiff => self.step(true, cx),
            ScryCmd::PrevDiff => self.step(false, cx),
            ScryCmd::CycleView => self.set_hex(!self.hex),
            ScryCmd::Layout => self.set_layout(self.layout.toggled()),
            ScryCmd::Swap => {
                self.pick.swap(0, 1);
                if let Some(mode) = self.shown.as_ref().map(|s| s.result.mode) {
                    self.compare(mode, api, cx);
                }
            }
            ScryCmd::Remove => self.remove(cx),
            ScryCmd::ShowInTraffic => self.show_in_traffic(cx),
            ScryCmd::Clear => {
                let n = self.items.len();
                self.clear();
                let text = if n == 1 {
                    "Cleared 1 item".to_owned()
                } else {
                    format!("Cleared {n} items")
                };
                cx.toast(text, ToastLevel::Info);
            }
        }
    }

    // ---- input ----------------------------------------------------------------

    /// The diff side whose editor last drew at `at`.
    fn side_at(&self, at: &MouseAt) -> Option<usize> {
        let p = Position::new(at.column, at.row);
        if let Some(i) = self
            .views
            .iter()
            .position(|v| v.is_some_and(|v| v.area.contains(p)))
        {
            return Some(i);
        }
        match at.target.as_ref().and_then(HitTarget::pane) {
            Some((_, pane)) if pane >= DIFF1 => Some(pane - DIFF1),
            _ => None,
        }
    }

    /// Scrolls both compared items by `rows` (synced scrolling; the one
    /// pane when unified).
    fn scroll_both(&mut self, rows: isize) {
        if let Some(s) = self.shown.as_mut() {
            s.scroll(rows);
        }
    }

    /// Rows a page scroll moves in the diff panes.
    fn page_rows(&self) -> isize {
        if let Some(s) = self
            .shown
            .as_ref()
            .filter(|s| s.layout() == DiffLayout::Unified)
        {
            return s.page_rows();
        }
        let h = self
            .views
            .iter()
            .flatten()
            .map(|v| v.text.height)
            .max()
            .unwrap_or(10);
        isize::try_from(h.saturating_sub(1)).unwrap_or(1).max(1)
    }

    /// Routes `action` to diff side `side`'s editor.
    fn route_editor(&mut self, side: usize, action: &Action, cx: &mut ToolCx) -> Handled {
        let page = self.page_rows();
        let Some(s) = self.shown.as_mut() else {
            return Handled::No;
        };
        let plain = |k: &KeyChord| k.mods == Mods::NONE;
        let unified = s.layout() == DiffLayout::Unified;
        match action {
            // Unified is not an editor: the arrows and Home / End scroll it.
            Action::Key(k) if unified && plain(k) && k.key == Key::Up => s.scroll(-1),
            Action::Key(k) if unified && plain(k) && k.key == Key::Down => s.scroll(1),
            Action::Key(k) if unified && k.key == Key::Home => s.scroll_to(true),
            Action::Key(k) if unified && k.key == Key::End => s.scroll_to(false),
            Action::Key(k) if plain(k) && k.key == Key::PageUp => self.scroll_both(-page),
            Action::Key(k) if plain(k) && k.key == Key::PageDown => self.scroll_both(page),
            Action::PageUp => self.scroll_both(-page),
            Action::PageDown => self.scroll_both(page),
            Action::Key(k) if k.mods.ctrl && !k.mods.alt && k.key == Key::Up => {
                self.scroll_both(-1);
            }
            Action::Key(k) if k.mods.ctrl && !k.mods.alt && k.key == Key::Down => {
                self.scroll_both(1);
            }
            // View toggles apply to both sides.
            Action::ToggleWrap | Action::ToggleLineNumbers => {
                for ed in s.editors_mut() {
                    ed.handle(action);
                }
            }
            _ if unified => return Handled::No,
            _ => {
                let Some(ed) = s.editor_mut(side) else {
                    return Handled::No;
                };
                return match ed.handle(action) {
                    EditorOutcome::Handled | EditorOutcome::Edited => Handled::Yes,
                    EditorOutcome::Rejected(r) => {
                        cx.toast(r.message(), ToastLevel::Info);
                        Handled::Yes
                    }
                    EditorOutcome::Ignored => Handled::No,
                };
            }
        }
        Handled::Yes
    }

    /// An action while item list `list` is focused.
    fn list_action(
        &mut self,
        list: usize,
        action: &Action,
        api: Option<&dyn ScryApi>,
        cx: &mut ToolCx,
    ) -> Handled {
        let page = isize::try_from(self.rows.get(list).copied().unwrap_or(1).max(1)).unwrap_or(1);
        match action {
            Action::ScrollUp => self.move_pick(list, -1),
            Action::ScrollDown => self.move_pick(list, 1),
            Action::PageUp => self.move_pick(list, -page),
            Action::PageDown => self.move_pick(list, page),
            Action::ScrollTop => self.pick_row(list, 0),
            Action::ScrollBottom => self.pick_row(list, self.items.len().saturating_sub(1)),
            Action::Confirm => self.compare(Mode::Words, api, cx),
            Action::SendToRecast => self.send_item(false, cx),
            Action::SendToRitual => self.send_item(true, cx),
            Action::Paste(text) => {
                let (id, cleared) = self.push(
                    HttpMessage::request(text.as_bytes().to_vec()),
                    PASTED_LABEL.into(),
                    None,
                    true,
                );
                if cleared {
                    cx.toast(
                        format!("Added #{id} · comparison cleared"),
                        ToastLevel::Info,
                    );
                } else {
                    cx.toast(format!("Added #{id}"), ToastLevel::Success);
                }
            }
            _ => return handle_pane_navigation(&mut self.panes, action),
        }
        Handled::Yes
    }

    /// [`ToolView::handle`] with the engine as a [`ScryApi`].
    pub fn handle_with(
        &mut self,
        action: &Action,
        api: Option<&dyn ScryApi>,
        cx: &mut ToolCx,
    ) -> Handled {
        let focus = self.panes.focus();
        match action {
            Action::Scry(cmd) => {
                self.command(*cmd, api, cx);
                Handled::Yes
            }
            // The shared view switch of every message view: `view.hex`
            // shows both sides as hex, `view.raw` as text again
            // (`scry.view_cycle` keeps toggling).
            Action::View(crate::action::ViewCmd::Hex) => {
                self.set_hex(true);
                Handled::Yes
            }
            Action::View(crate::action::ViewCmd::Raw) => {
                self.set_hex(false);
                Handled::Yes
            }
            Action::FocusNext | Action::FocusPrev => {
                handle_pane_navigation(&mut self.panes, action)
            }
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => {
                if let Some(HitTarget::Row { pane, row, .. }) = at.target {
                    if pane <= LIST2 {
                        self.panes.set_focus(pane);
                        self.pick_row(pane, usize::try_from(row).unwrap_or(usize::MAX));
                        if matches!(action, Action::DoubleClick(_)) {
                            self.compare(Mode::Words, api, cx);
                        }
                        return Handled::Yes;
                    }
                }
                match self.side_at(at) {
                    Some(side) => {
                        self.panes.set_focus(DIFF1 + side);
                        self.route_editor(side, action, cx);
                        Handled::Yes
                    }
                    None => handle_pane_navigation(&mut self.panes, action),
                }
            }
            Action::Drag { from, .. } | Action::DragEnd { from, .. } => match self.side_at(from) {
                Some(side) => self.route_editor(side, action, cx),
                None => Handled::No,
            },
            _ if focus <= LIST2 => self.list_action(focus, action, api, cx),
            _ => self.route_editor(focus - DIFF1, action, cx),
        }
    }

    /// The menu of item list `list`.
    fn list_menu(&self, list: usize) -> Menu {
        let two = self.items.len() >= 2;
        let picked = self.picked(list).is_some();
        let item = self.item(self.picked(list));
        // UA2 (SCRY-02): the item leads back to its exchange.
        let exchange = item.map_or(Err(NO_ITEM), |i| i.exchange().map(|o| o.id));
        let entries: Vec<Entry> = vec![
            MenuItem::new(Action::Scry(ScryCmd::ShowInTraffic))
                .label("Show in Traffic")
                .enabled_if(exchange.is_ok(), exchange.err().unwrap_or_default())
                .into(),
            MenuItem::new(Action::SendToRecast)
                .enabled_if(exchange.is_ok(), exchange.err().unwrap_or_default())
                .into(),
            MenuItem::new(Action::SendToRitual)
                .enabled_if(exchange.is_ok(), exchange.err().unwrap_or_default())
                .into(),
            Entry::Separator,
            MenuItem::new(Action::Scry(ScryCmd::Compare(Mode::Words)))
                .enabled_if(two, "needs two items")
                .into(),
            MenuItem::new(Action::Scry(ScryCmd::Compare(Mode::Bytes)))
                .enabled_if(two, "needs two items")
                .into(),
            MenuItem::new(Action::Scry(ScryCmd::Swap))
                .enabled_if(two, "needs two items")
                .into(),
            Entry::Separator,
            MenuItem::new(Action::Scry(ScryCmd::Remove))
                .label("Remove item")
                .enabled_if(picked, NO_ITEM)
                .into(),
            MenuItem::new(Action::Scry(ScryCmd::Clear))
                .enabled_if(!self.items.is_empty(), NO_ITEM)
                .into(),
        ];
        let mut menu = Menu::new(entries);
        // CONV-20: titled with the item it acts on (`#2 · Proxy #7 ·
        // response`); a pivot menu's `Pivot · request #7` replaces it.
        menu.title =
            item.map(|i| crate::tools::proxy::columns::clean(&format!("#{} · {}", i.id, i.label)));
        let at = self.picked(list).and_then(|id| self.position(id));
        match (render::row_cell(self, list, at), at) {
            (Some(p), Some(_)) => menu.at(p),
            _ => menu,
        }
    }

    /// The menu of diff side `side`.
    fn diff_menu(&self, side: usize) -> Menu {
        let ed = self.shown.as_ref().and_then(|s| s.editor(side));
        let shown = ed.is_some();
        let selected = ed.is_some_and(|e| e.selection().is_some());
        let opts = ed
            .map(Editor::options)
            .unwrap_or_else(|| diff_options(self.hex));
        let entries: Vec<Entry> = vec![
            MenuItem::new(Action::Scry(ScryCmd::NextDiff))
                .enabled_if(shown, NO_COMPARISON)
                .into(),
            MenuItem::new(Action::Scry(ScryCmd::PrevDiff))
                .enabled_if(shown, NO_COMPARISON)
                .into(),
            MenuItem::new(Action::Scry(ScryCmd::CycleView))
                .label(if self.hex {
                    "Show as text"
                } else {
                    "Show as hex"
                })
                .into(),
            MenuItem::new(Action::Scry(ScryCmd::Layout))
                .label(match self.layout {
                    DiffLayout::SideBySide => "Show unified",
                    DiffLayout::Unified => "Show side by side",
                })
                .into(),
            Entry::Separator,
            MenuItem::new(Action::Copy)
                .label("Copy")
                .enabled_if(selected, menu::NO_SELECTION)
                .into(),
            MenuItem::new(Action::SelectAll)
                .enabled_if(shown, NO_COMPARISON)
                .into(),
            MenuItem::new(Action::SendToTransmuter)
                .enabled_if(shown, NO_COMPARISON)
                .into(),
            MenuItem::new(Action::SendToScry)
                .enabled_if(shown, NO_COMPARISON)
                .into(),
            Entry::Separator,
            MenuItem::new(Action::ToggleWrap)
                .label("Line wrap")
                .checked(opts.wrap)
                .enabled_if(shown, NO_COMPARISON)
                .into(),
            MenuItem::new(Action::ToggleLineNumbers)
                .label("Line numbers")
                .checked(opts.line_numbers)
                .enabled_if(shown, NO_COMPARISON)
                .into(),
        ];
        let menu = Menu::new(entries);
        match ed.and_then(Editor::caret_cell) {
            Some(p) => menu.at(p),
            None => menu,
        }
    }

    /// [`crate::tools::Lifecycle::on_tick`]: the editors' timers.
    fn tick_editors(&mut self) {
        if let Some(s) = self.shown.as_mut() {
            s.tick();
        }
    }
}

/// The engine as a [`ScryApi`].
fn api_of(cx: &ToolCx) -> Option<EngineHandle> {
    cx.engine().cloned()
}

/// What the app knows about the Scry tab: its title, keymap context,
/// `[layout.scry]` key, lens placements and menu rows
/// (`docs/arch/tabs-and-views.md` section 6.3).
pub static DESCRIPTOR: crate::tools::descriptor::TabDescriptor = {
    use crate::action::Action;
    use crate::action::Category;
    use crate::keymap::Context;
    use crate::tools::descriptor::{GoList, PaletteEntry, TabDescriptor};
    use crate::tools::ToolId;
    use std::borrow::Cow;

    const PALETTE: &[PaletteEntry] = &[
        PaletteEntry::new(
            GoList::Pages,
            3,
            "Scry",
            Action::SelectTab(ToolId::Scry.tab()),
        ),
        PaletteEntry::new(
            GoList::Place,
            3,
            "Scry",
            Action::SelectTab(ToolId::Scry.tab()),
        ),
    ];
    TabDescriptor {
        title: Cow::Borrowed("Scry"),
        keymap_context: Some(Context::Scry),
        layout_key: Cow::Borrowed("scry"),
        category: Some(Category::Scry),
        settings_section: None,
        lens: Cow::Borrowed(&[]),
        bench: None,
        palette: Cow::Borrowed(PALETTE),
    }
};

impl ToolView for Scry {
    fn id(&self) -> ToolId {
        ToolId::Scry
    }

    fn tool_context(&self) -> Option<Context> {
        DESCRIPTOR.keymap_context
    }

    fn tree(&self) -> crate::dispatch::LensTree {
        // ST5: Scry is drawn from its tree (`tree.rs`).
        tree::lens_tree(self)
    }

    fn panes(&self) -> &PaneSet {
        &self.panes
    }

    fn panes_mut(&mut self) -> &mut PaneSet {
        &mut self.panes
    }

    fn pane_rects(&self, area: Rect) -> Vec<Rect> {
        let l = render::layout(area, self.lists_pct());
        vec![l.lists[0], l.lists[1], l.diffs[0], l.diffs[1]]
    }

    crate::tools::resizable_self!();
    crate::tools::lifecycle_self!();
    crate::tools::sources_self!();

    fn focused_editor(&self) -> Option<FocusedEditor<'_>> {
        if self.layout == DiffLayout::Unified {
            return None;
        }
        let side = self.panes.focus().checked_sub(DIFF1)?;
        let editor = self.shown.as_ref()?.editor(side)?;
        Some(FocusedEditor {
            editor,
            context: EditorContext::Other,
            stem: if DIFF1 + side == DIFF2 {
                "scry-item-2"
            } else {
                "scry-item-1"
            },
        })
    }

    fn hints(&self) -> &'static [Hint] {
        let focus = self.panes.focus();
        if focus >= DIFF1 {
            if let Some(ed) = self.shown.as_ref().and_then(|s| s.editor(focus - DIFF1)) {
                return if ed.selection().is_some() {
                    SELECTION_HINTS
                } else {
                    DIFF_HINTS
                };
            }
        }
        if self.items.len() >= 2 {
            COMPARE_HINTS
        } else {
            NO_HINTS
        }
    }

    fn scroll_pane(&mut self, pane: usize, delta: i32, wheel: &Action, _cx: &mut ToolCx) {
        if pane <= LIST2 {
            self.scroll_list(pane, delta);
        } else if let Some(s) = self.shown.as_mut() {
            // Synced: the wheel over either side scrolls both.
            if s.layout() == DiffLayout::Unified {
                s.scroll(isize::try_from(delta).unwrap_or(0));
            } else {
                for ed in s.editors_mut() {
                    ed.handle(wheel);
                }
            }
        }
    }

    fn point_at(&mut self, at: &MouseAt, _cx: &mut ToolCx) {
        if let Some(HitTarget::Row { pane, row, .. }) = at.target {
            if pane <= LIST2 {
                self.pick_row(pane, usize::try_from(row).unwrap_or(usize::MAX));
            }
            return;
        }
        if let Some(side) = self.side_at(at) {
            if let Some(ed) = self.shown.as_mut().and_then(|s| s.editor_mut(side)) {
                ed.point_at(at.column, at.row);
            }
        }
    }

    fn context_menu(&self, at: &MenuTarget) -> Option<Menu> {
        if let MenuTarget::Pointer(p) = at {
            // The bar has no menu.
            p.target.as_ref().and_then(HitTarget::pane)?;
        }
        let focus = self.panes.focus();
        Some(if focus <= LIST2 {
            self.list_menu(focus)
        } else {
            self.diff_menu(focus - DIFF1)
        })
    }

    fn menu_default(&self) -> Option<Action> {
        // UA2 (UX): a keyboard `.` on an item from a stored exchange lands
        // on its way back, never on a pivot that adds a duplicate item.
        let o = self.focused_item()?.origin.as_ref();
        (self.panes.focus() <= LIST2 && o.is_some()).then_some(Action::Scry(ScryCmd::ShowInTraffic))
    }

    fn on_layout(&mut self, hits: &HitMap, index: TabId) -> bool {
        self.views = [None, None];
        let rows_before = self.rows;
        let mut unified_rows = None;
        for (slot, note) in hits.notes_for(index) {
            match note {
                LayoutNote::Area(rect) if slot == SLOT_UNIFIED => unified_rows = Some(rect),
                LayoutNote::Editor(view) => {
                    let side = slot.wrapping_sub(DIFF1);
                    if let Some(ed) = self.shown.as_mut().and_then(|s| s.editor_mut(side)) {
                        ed.set_view(view);
                    }
                    if let Some(v) = self.views.get_mut(side) {
                        *v = Some(view);
                    }
                }
                LayoutNote::Area(rect) => {
                    let list = slot.checked_sub(SLOT_ROWS);
                    if let Some(r) = list.and_then(|i| self.rows.get_mut(i)) {
                        *r = rect.height;
                    }
                    if let Some(a) = list.and_then(|i| self.areas.get_mut(i)) {
                        *a = Some(rect);
                    }
                }
            }
        }
        // A list whose height changed (or is known for the first time)
        // shows its pick again; otherwise the wheel's scroll stands.
        let before = self.top;
        for list in [0, 1] {
            if self.rows.get(list) != rows_before.get(list) {
                self.reveal(list);
            }
        }
        // With the real geometry known, scroll the current difference into
        // view again (it was placed for a default-sized editor).
        let laid_out = self.views.iter().all(Option::is_some) || unified_rows.is_some();
        let refresh = match self.shown.as_mut() {
            Some(s) if laid_out => s.laid_out(unified_rows),
            _ => false,
        };
        refresh || before != self.top
    }

    fn on_engine(&mut self, notice: &EngineNotice, cx: &mut ToolCx) {
        if let EngineNotice::Compared { request, result } = notice {
            self.on_compared(*request, result, cx);
        }
    }

    fn receive(&mut self, request: &AppRequest, cx: &mut ToolCx) -> bool {
        let AppRequest::SendToScry(src) = request else {
            return false;
        };
        let (id, cleared) = self.push(
            src.bytes.clone(),
            src.label.clone(),
            src.origin.clone(),
            src.pasted,
        );
        if cleared {
            // The cap dropped a compared item (QA-93).
            cx.toast(
                format!("Sent to Scry #{id} · comparison cleared"),
                ToastLevel::Info,
            );
        } else {
            cx.toast_keys(
                format!(
                    "Sent to Scry #{id} · {} goes there",
                    ToolId::Scry.select_placeholder()
                ),
                ToastLevel::Success,
            );
        }
        true
    }

    fn received_id(&self) -> Option<u32> {
        // `add` pushes to the end.
        self.items.last().map(|i| i.id)
    }

    fn handle(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        let api = api_of(cx);
        self.handle_with(action, api.as_ref().map(|a| a as &dyn ScryApi), cx)
    }

    fn render(
        &self,
        index: TabId,
        area: Rect,
        frame: &mut ratatui::Frame,
        hits: &mut HitMap,
        cx: &RenderCx,
    ) {
        render::render(self, index, area, frame, hits, cx);
    }
}

impl crate::tools::Sources for Scry {
    fn graph_node(&self) -> Option<hexe_core::graph::view::EntityRef> {
        // UA2: an item from a stored exchange pivots as that request, as
        // its Traffic row does.
        let o = self.focused_item()?.origin.as_ref()?;
        Some(hexe_core::graph::view::EntityRef::Node(
            hexe_core::graph::NodeId::Request(o.id),
        ))
    }

    fn finding_source(
        &self,
    ) -> Result<crate::tools::findings::source::FindingSource, &'static str> {
        // UA2: a finding records an exchange with its target; Scry
        // holds only bytes, so it is made from the row Show in Traffic
        // opens (true for every stored row since QA-2465).
        Err(match self.focused_item().map(Item::exchange) {
            Some(Ok(_)) => FINDING_VIA_TRAFFIC,
            Some(Err(why)) => why,
            None => crate::tools::findings::source::NO_SOURCE,
        })
    }

    fn compare_source(&self, part: ComparePart) -> Option<CompareSource> {
        // A list row is an item already; sending it again copies it.
        let list = self.panes.focus();
        if list > LIST2 || part == ComparePart::Response {
            return None;
        }
        let item = self.item(self.picked(list))?;
        Some(CompareSource {
            bytes: item.msg.clone(),
            label: format!("Copy of #{}", item.id),
            origin: item.origin.clone(),
            pasted: item.pasted,
        })
    }
}

impl crate::tools::Lifecycle for Scry {
    fn deadline(&self) -> Option<Instant> {
        let s = self.shown.as_ref()?;
        s.next_deadline()
    }

    fn on_tick(&mut self, _now: Instant, _cx: &mut ToolCx) {
        self.tick_editors();
    }

    fn on_attach(&mut self, cx: &mut ToolCx) {
        let api = api_of(cx);
        self.dispatch(api.as_ref().map(|a| a as &dyn ScryApi));
    }
}

impl crate::tools::Resizable for Scry {
    fn split_panes(&self) -> &crate::tools::PaneSet {
        ToolView::panes(self)
    }

    fn split_panes_mut(&mut self) -> &mut crate::tools::PaneSet {
        ToolView::panes_mut(self)
    }

    // Resizable split panes: the one boundary (item lists over diff panes).
    fn split_ratio(&self) -> Vec<u16> {
        vec![self.lists_split.pct()]
    }

    fn restore_split_ratio(&mut self, ratio: &[u16]) {
        self.lists_split.apply(ratio.first().copied());
    }

    fn split_boundary_horizontal(&self, _boundary: usize, _area: Rect) -> bool {
        true
    }

    fn resize_split(&mut self, boundary: usize, delta_cells: i32, area: Rect) {
        if boundary == 0 {
            self.lists_split
                .resize(delta_cells, area.height, MIN_PANE_ROWS);
        }
    }

    fn reset_split(&mut self, boundary: usize) {
        if boundary == 0 {
            self.lists_split.reset();
        }
    }

    fn resize_focused_split(&mut self, delta_cells: i32, area: Rect) {
        // Grow the lists when a list is focused, else grow the diffs.
        let sign = if self.panes.focus() >= DIFF1 { -1 } else { 1 };
        self.resize_split(0, sign * delta_cells, area);
    }

    fn toggle_split(&mut self) {
        // The lists/diffs split is always horizontal; nothing to toggle.
    }

    // PL2: a hand-rolled layout, saved as its `orientation`/`ratio` pair.
    fn view_tree(&self, _view: usize) -> Option<&crate::tools::layout::LayoutTree> {
        None
    }

    fn view_tree_mut(&mut self, _view: usize) -> Option<&mut crate::tools::layout::LayoutTree> {
        None
    }

    fn split_persist(&self) -> (Option<crate::tools::Orientation>, Option<Vec<u16>>) {
        (None, self.lists_split.value().map(|p| vec![p]))
    }

    fn apply_split(
        &mut self,
        _orientation: Option<crate::tools::Orientation>,
        ratio: Option<&[u16]>,
    ) {
        if let Some(r) = ratio {
            self.lists_split.apply(r.first().copied());
        }
    }
}
