//! Recast's **tab list** and its **search** (feedback F6, F7, F9, F14;
//! `docs/ux/recast.md` §H): the view's page on the left bar.
//!
//! ```text
//! ← Places                       back to the places (the lenses, the bench)
//! / hunter2                      the search box: every tab, every attempt
//! 2 of 32 · 127.0.0.1:18137      what is listed
//! ▸ 1 POST   /api/login    200   one row per tab (`ui::roles::tablist`)
//!  28 POST   /api/login ×3 401
//!       req #1 …"pass":"hunter2"…
//! ```
//!
//! - **The list** is the `TabList "Recast tabs"` node drawn as a column.
//!   A press shows a tab, the wheel over it steps through the tabs (the
//!   role's, rule 12), and with the keys ([`TabList::focused`], the `list`
//!   context) the arrows walk them.
//! - **The search** asks the engine
//!   ([`EngineHandle::search_recast`](crate::engine::EngineHandle::search_recast)):
//!   the scan runs off the UI thread and its hits stream back, the list
//!   narrows to the tabs that hold the text and each row says where. The
//!   old rows stay until the first hits of a new query land.
//! - **A hit that is opened** shows its tab and its attempt, and the
//!   matches are marked in the request and the response
//!   ([`Editor::set_hits`](crate::editor::Editor::set_hits), the one
//!   search highlight); `recast.hit_next` / `recast.hit_prev` step through
//!   them. While a search is on, every tab and attempt shown has its
//!   matches marked.
//!
//! Nothing here sends traffic (rule 9), and nothing changes a byte
//! (rule 2: the marks are a read-time view).

use std::collections::HashMap;
use std::ops::Range;

use hexe_core::http::{HttpMessage, Span};
use hexe_core::recast::search::{Corpus, Hit, Place, TabHits};
use hexe_core::recast::{HistoryView, RecastTab, TabId};
use hexe_core::tree::{
    ActionKind, AgentExposure, Count, NodeId, NodeKey, NodeSpec, NodeState, Role, TreeText,
};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span as TextSpan};
use ratatui::widgets::Widget as _;

use super::tree::B;
use super::{Recast, REQUEST, RESPONSE};
use crate::action::{Action, ListCmd};
use crate::hit::{HitMap, LayoutNote};
use crate::keymap::Context;
use crate::line_input::{InputOutcome, LineInput};
use crate::theme::Theme;
use crate::tools::{Handled, ToolCx, ToolId, ToolView as _};
use crate::tree::{Node, Tree};
use crate::ui::roles::tablist::{self, Detail, Row, Status};
use crate::ui::roles::Actions;

/// The page's entries on the left bar (`docs/arch/semantic-tree.md` §8.2),
/// top to bottom.
pub(crate) const BACK: &str = "recast-back";
/// The search box.
pub(crate) const SEARCH: &str = "recast-search";
/// The line that says what is listed.
pub(crate) const COUNT: &str = "recast-count";
/// The tab list.
pub(crate) const TABS: &str = "recast-tabs";
/// The left bar's entry that holds the search box, the count line and the
/// tab list (one entry: the bar puts a blank row between entries, and
/// these three read as one block).
pub(crate) const LIST: &str = "recast-list";
/// The page's entries on the left bar: `← Places` at the top, the list in
/// the rows between it and what stays at the bar's bottom.
pub(crate) const RAIL_ENTRIES: [crate::shell::bars::EntryDef; 2] = [
    crate::shell::bars::def(
        BACK,
        hexe_core::tree::BarEdge::Left,
        hexe_core::tree::SlotPos::Start,
        10,
    ),
    crate::shell::bars::def(
        LIST,
        hexe_core::tree::BarEdge::Left,
        hexe_core::tree::SlotPos::Mid,
        10,
    ),
];
/// The layout note the left bar's list entry records (the page is drawn
/// on the bar, [`TabList::on_rail`]).
pub(crate) const RAIL_NOTE: usize = 8;
/// Cells the page asks of the left bar (the shell clamps it).
pub(crate) const WIDTH: u16 = 36;
/// The layout note the list's area is recorded under.
pub(crate) const LIST_NOTE: usize = 7;
/// Longest path or name read for a row, in bytes (a row is a few dozen
/// cells; a megabyte request line is never walked).
const ROW_BYTES: usize = 240;

/// The search's state.
#[derive(Debug, Default)]
struct Search {
    /// The request the hits belong to.
    asked: Option<crate::engine::RequestId>,
    /// The scan has not said `done` yet.
    pending: bool,
    /// The next batch replaces the rows (they are the last query's).
    stale: bool,
    /// The text the rows were found for.
    needle: String,
    /// The tabs that hold it, in the set's order.
    hits: Vec<TabHits>,
    /// Bumped whenever `hits` change (the editors' marks follow it).
    generation: u64,
}

/// What the editors' marks were set for.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FoundKey {
    generation: u64,
    tab: TabId,
    view: HistoryView,
    bufs: [(usize, usize); 2],
    decoded: bool,
}

/// The tab list's state.
#[derive(Debug, Default)]
pub(crate) struct TabList {
    /// `← Places` was pressed: the left bar shows the places until
    /// `recast.tabs_show` (or leaving and returning to Recast).
    pub places: bool,
    /// The list has the keys.
    pub focused: bool,
    /// The search box has the keys.
    pub typing: bool,
    /// The search box.
    pub search: LineInput,
    /// The first row drawn.
    pub scroll: usize,
    /// The page was drawn in the last frame (else the context line has
    /// the switcher).
    pub shown: bool,
    /// Rows the list had in the last frame (`0`: it was not drawn).
    pub rows: u16,
    /// The page was drawn on the left bar in the last frame: its nodes
    /// are the bar's entries, not the view's.
    pub on_rail: bool,
    found: Search,
    /// What the shown editors' marks were set for.
    marked: Option<FoundKey>,
}

impl TabList {
    /// A search is on: the list shows the tabs that hold the text.
    pub(crate) fn searching(&self) -> bool {
        !self.search.text().is_empty()
    }

    /// The list or its search box has the keys.
    pub(crate) fn has_keys(&self) -> bool {
        self.focused || self.typing
    }

    /// The hits of tab `id`, while a search is on.
    fn hits_of(&self, id: TabId) -> Option<&TabHits> {
        self.searching()
            .then(|| self.found.hits.iter().find(|h| h.tab == id))
            .flatten()
    }

    /// The rows are those of the text in the box (not an older query's
    /// still shown while the scan runs).
    fn current(&self) -> bool {
        self.found.needle == self.search.text() && !self.found.stale
    }
}

/// A row of the list: the tab's index in the set.
type Listed = usize;

impl Recast {
    /// The tabs the list shows, as indices into the set: every tab not
    /// folded into its group, or while a search is on those that hold the
    /// text.
    pub(crate) fn listed(&self) -> Vec<Listed> {
        let shown: Vec<usize> = super::group::folded_tabs(&self.set, &self.group_ui.collapsed)
            .into_iter()
            .map(|(i, _)| i)
            .collect();
        if !self.list.searching() {
            return shown;
        }
        // A search looks into folded tabs too: the text may be there.
        self.set
            .tabs()
            .iter()
            .enumerate()
            .filter(|(_, t)| self.list.found.hits.iter().any(|h| h.tab == t.id()))
            .map(|(i, _)| i)
            .collect()
    }

    /// The chain of the list's focus, if it has the keys.
    pub(crate) fn list_chain(&self) -> Option<Vec<Context>> {
        if self.list.typing {
            Some(vec![Context::TextInput, Context::Recast])
        } else if self.list.focused {
            Some(vec![Context::List, Context::Recast])
        } else {
            None
        }
    }

    /// The page is drawn this frame: on the left bar (from 100 cells,
    /// unless the bar is hidden or `← Places` put the places back), or in
    /// place of the panes ([`Self::page_over_panes`]).
    pub(crate) fn page_shown(&self, cx: &crate::tools::RenderCx) -> bool {
        cx.side_page || self.page_over_panes(cx)
    }

    /// Without the left bar the page stands in place of the panes while
    /// the list or its search has the keys (and under a dialog opened
    /// from there).
    pub(crate) fn page_over_panes(&self, cx: &crate::tools::RenderCx) -> bool {
        if cx.side_page {
            return false;
        }
        if self.modal.is_some() {
            return self.list.shown;
        }
        self.list.has_keys()
    }

    /// Tab order with the page drawn (it stands where the rail does):
    /// list → request → response (→ Cast Settings) → list. True when
    /// `action` stepped from the panes' edge to the list.
    pub(crate) fn tab_to_list(&mut self, action: &Action) -> bool {
        let forward = match action {
            Action::FocusNext => true,
            Action::FocusPrev => false,
            _ => return false,
        };
        let free = self.modal.is_none()
            && self.group_dialog.is_none()
            && self.settings.dialog.is_none()
            && self.target_edit.is_none();
        if !free || !self.list.shown || self.list.has_keys() || !self.focus_at_edge(forward) {
            return false;
        }
        self.settings.focused = false;
        self.list.focused = true;
        true
    }

    /// Takes the keys from the list (a pane was focused).
    pub(crate) fn leave_list(&mut self) {
        self.list.focused = false;
        self.list.typing = false;
    }

    /// Runs the search for the text in the box: off the UI thread through
    /// the engine (rule 5). An empty box lists every tab again.
    pub(crate) fn run_search(&mut self, cx: &mut ToolCx) {
        let text = self.list.search.text().to_owned();
        if text.is_empty() {
            self.list.found = Search {
                generation: self.list.found.generation + 1,
                ..Search::default()
            };
            self.sync_found();
            return;
        }
        let corpus = Corpus::of(&self.set);
        self.list.found.stale = true;
        self.list.found.pending = true;
        match cx.engine() {
            Some(engine) => {
                self.list.found.asked = Some(engine.search_recast(corpus, text));
            }
            // No engine (the tool alone in a test): the same scan, here.
            None => {
                let mut hits = Vec::new();
                if let Some(n) = hexe_core::recast::search::Needle::new(&text) {
                    hexe_core::recast::search::search(
                        &corpus,
                        &n,
                        &mut |_| None,
                        &|| false,
                        &mut |h| hits.push(h),
                    );
                }
                self.list.found.asked = None;
                self.land_hits(hits, true, text);
            }
        }
    }

    /// The engine's hits for request `request` (a batch; `done` on the
    /// last). Hits of an older query are dropped.
    pub(crate) fn on_search(
        &mut self,
        request: crate::engine::RequestId,
        hits: &[TabHits],
        done: bool,
    ) {
        if self.list.found.asked != Some(request) {
            return;
        }
        let text = self.list.search.text().to_owned();
        self.land_hits(hits.to_vec(), done, text);
    }

    fn land_hits(&mut self, hits: Vec<TabHits>, done: bool, needle: String) {
        let f = &mut self.list.found;
        if f.stale {
            f.hits.clear();
            f.stale = false;
            f.needle = needle;
            // Another text: its results from the top.
            self.list.scroll = 0;
        }
        f.hits.extend(hits);
        f.pending = !done;
        f.generation += 1;
        self.list.scroll = self.list.scroll.min(f.hits.len().saturating_sub(1));
        self.sync_found();
    }

    /// The set changed under a running search (a cast landed, a tab was
    /// closed): ask again, keeping the rows until the new ones land.
    pub(crate) fn search_again(&mut self, cx: &mut ToolCx) {
        if self.list.searching() {
            self.run_search(cx);
        }
    }

    /// Marks the matches of the search in the editors of the tab and
    /// attempt shown (and clears them when there are none). Cheap when
    /// nothing changed.
    pub(crate) fn sync_found(&mut self) {
        let Some(tab) = self.set.active() else {
            self.list.marked = None;
            return;
        };
        let id = tab.id();
        let view = tab.view();
        let decoded = self.resp_decoded || self.resp_pretty;
        let Some(ui) = self.tabs.get_mut(&id) else {
            return;
        };
        let key = FoundKey {
            generation: self.list.found.generation,
            tab: id,
            view,
            bufs: [
                super::buf(ui.request.message()),
                super::buf(ui.response.message()),
            ],
            decoded,
        };
        if self.list.marked.as_ref() == Some(&key) {
            return;
        }
        let attempt = match view {
            HistoryView::Entry(i) => Some(i),
            HistoryView::Draft => None,
        };
        let spans = |want: &[Place]| -> Vec<Span> {
            self.list
                .found
                .hits
                .iter()
                .filter(|h| h.tab == id && !self.list.search.text().is_empty())
                .flat_map(|h| &h.hits)
                .filter(|h| h.attempt == attempt && want.contains(&h.place))
                .flat_map(|h| &h.spans)
                .map(|s| Span::new(s.start, s.end))
                .collect()
        };
        let req = spans(&[Place::Request, Place::Path]);
        // The response's spans are the wire bytes': a decoded view shows
        // other bytes, and the draft shows no attempt's response.
        let resp = if decoded || attempt.is_none() {
            Vec::new()
        } else {
            spans(&[Place::Response])
        };
        // Keep the hit being shown where it still exists.
        let keep = |ed: &crate::editor::Editor, n: usize| ed.hits().1.filter(|i| *i < n);
        let (rc, pc) = (keep(&ui.request, req.len()), keep(&ui.response, resp.len()));
        // A pane whose find bar is open shows that find's hits: the one
        // highlight layer is its while it is open.
        if !self.find[0].open() {
            set_hits_quiet(&mut ui.request, req, rc);
        }
        if !self.find[1].open() {
            set_hits_quiet(&mut ui.response, resp, pc);
        }
        self.list.marked = Some(key);
    }

    /// Opens result row `row` of the list: its tab, the attempt of its
    /// first hit, the match marked and in view. `focus` moves the keys to
    /// the pane with the match.
    pub(crate) fn open_result(&mut self, row: usize, focus: bool) {
        let Some(i) = self.listed().get(row).copied() else {
            return;
        };
        let Some(id) = self.set.tabs().get(i).map(RecastTab::id) else {
            return;
        };
        self.set.activate(id);
        self.target_edit = None;
        // The hit to land on: the first inside a message, else the first.
        let hit: Option<Hit> = self.list.hits_of(id).and_then(|t| {
            t.hits
                .iter()
                .find(|h| matches!(h.place, Place::Request | Place::Path | Place::Response))
                .or(t.hits.first())
                .cloned()
        });
        let mut pane = REQUEST;
        if let Some(h) = &hit {
            let message = matches!(h.place, Place::Request | Place::Path | Place::Response);
            let status = h.place == Place::Status;
            if message || status {
                if let Some(tab) = self.set.active_mut() {
                    if h.attempt.is_some() || tab.has_draft() {
                        tab.show(h.attempt);
                    }
                }
                self.show_attempt(id);
            }
            if matches!(h.place, Place::Response | Place::Status) {
                pane = RESPONSE;
            }
        }
        self.sync_found();
        if let Some(ui) = self.tabs.get_mut(&id) {
            let ed = ui.editor_mut(pane);
            if !ed.hits().0.is_empty() {
                show_hit(ed, 0);
            }
        }
        if focus {
            self.leave_list();
            self.panes.set_focus(pane);
            self.settings.focused = false;
        }
    }

    /// Steps to the next or previous marked hit: in the focused pane, or
    /// the other one when it has none. False when nothing is marked.
    pub(crate) fn step_hit(&mut self, forward: bool) -> bool {
        let Some(id) = self.set.active_id() else {
            return false;
        };
        let focus = self.panes.focus().min(RESPONSE);
        let Some(ui) = self.tabs.get_mut(&id) else {
            return false;
        };
        let pane = if ui.editor_mut(focus).hits().0.is_empty() {
            1 - focus
        } else {
            focus
        };
        let ed = ui.editor_mut(pane);
        let n = ed.hits().0.len();
        if n == 0 {
            return false;
        }
        let next = match (ed.hits().1, forward) {
            (None, true) => 0,
            (None, false) => n - 1,
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
        };
        show_hit(ed, next);
        if self.panes.focus() != pane {
            self.panes.set_focus(pane);
        }
        true
    }

    /// Where the shown hit is among the marked ones of the focused pane
    /// (`2/5`), for the status line.
    pub(crate) fn hit_position(&self) -> Option<String> {
        let (_, ui) = self.active_ui()?;
        let ed = if self.panes.focus() == RESPONSE {
            &ui.response
        } else {
            &ui.request
        };
        let n = ed.hits().0.len();
        (n > 0).then(|| match ed.hits().1 {
            Some(i) => format!("hit {}/{n}", i + 1),
            None => format!("{n} hits"),
        })
    }

    /// The selected row among the listed ones.
    fn selected_row(&self) -> Option<usize> {
        let active = self.set.active_index()?;
        self.listed().iter().position(|i| *i == active)
    }

    /// Shows listed row `row` (a step of the keys or the wheel).
    fn show_row(&mut self, row: usize) {
        if self.list.searching() {
            self.open_result(row, false);
            return;
        }
        let Some(id) = self
            .listed()
            .get(row)
            .and_then(|i| self.set.tabs().get(*i))
            .map(RecastTab::id)
        else {
            return;
        };
        self.set.activate(id);
        self.target_edit = None;
    }

    /// Moves the selection one row down (`down`) or up, stopping at the
    /// list's ends (the wheel, and the arrows of the search box).
    pub(crate) fn step_row(&mut self, down: bool, cx: &mut ToolCx) {
        let step = if down {
            Action::ScrollDown
        } else {
            Action::ScrollUp
        };
        crate::tools::list_nav::handle_list_nav(self, &step, 1, cx);
    }

    /// The tab list takes the keys (`recast.tabs_focus`; `shell.rail_focus`
    /// while the page is on the left bar).
    pub(crate) fn focus_list(&mut self) {
        self.list.places = false;
        self.list.typing = false;
        self.list.focused = true;
        self.target_edit = None;
        self.settings.focused = false;
    }

    /// The list's and the search box's keys and presses: `Some` when the
    /// action was theirs.
    pub(crate) fn list_action(&mut self, action: &Action, cx: &mut ToolCx) -> Option<Handled> {
        if self.modal.is_some() || self.group_dialog.is_some() || self.settings.dialog.is_some() {
            return None;
        }
        if let Action::RecastList(cmd) = action {
            match cmd {
                ListCmd::Focus => self.focus_list(),
                ListCmd::Search => {
                    self.list.places = false;
                    self.list.focused = false;
                    self.list.typing = true;
                    self.list.search.select_all();
                    self.target_edit = None;
                    self.settings.focused = false;
                }
                ListCmd::SearchClear => {
                    self.list.search.clear();
                    self.run_search(cx);
                }
                ListCmd::Places => {
                    self.list.places = true;
                    self.leave_list();
                }
                ListCmd::Tabs => self.list.places = false,
                ListCmd::HitNext | ListCmd::HitPrev => {
                    if !self.step_hit(*cmd == ListCmd::HitNext) {
                        cx.toast(
                            "No search hit here · search the tabs first",
                            crate::toast::ToastLevel::Info,
                        );
                    }
                }
                ListCmd::Pick(row) => self.open_result(*row, true),
                ListCmd::Step(down) => self.step_row(*down, cx),
            }
            return Some(Handled::Yes);
        }
        if self.list.typing {
            return self.handle_search_keys(action, cx);
        }
        if !self.list.focused {
            return None;
        }
        // The `[list]` keys move as in every list (`tools/list_nav.rs`).
        let page = i32::from(self.list.rows.max(2)) - 1;
        if crate::tools::list_nav::handle_list_nav(self, action, page, cx) == Handled::Yes {
            return Some(Handled::Yes);
        }
        match action {
            Action::Search => {
                self.list.focused = false;
                self.list.typing = true;
                self.list.search.select_all();
                true
            }
            // Enter goes on to the request shown; Esc gives the keys back.
            Action::Confirm | Action::Cancel | Action::FocusNext => {
                self.leave_list();
                self.focus_edge(true);
                true
            }
            // Back to the last pane (Cast Settings when it is open).
            Action::FocusPrev => {
                self.leave_list();
                self.focus_edge(false);
                true
            }
            // A click in a pane, a cast, a tab command: theirs.
            _ => return None,
        };
        Some(Handled::Yes)
    }

    fn handle_search_keys(&mut self, action: &Action, cx: &mut ToolCx) -> Option<Handled> {
        let before = self.list.search.text().to_owned();
        let outcome = match action {
            // The arrows walk the results while the box keeps the keys.
            Action::Key(c)
                if c.mods == crate::keymap::Mods::NONE
                    && matches!(
                        c.key,
                        crate::keymap::chord::Key::Up | crate::keymap::chord::Key::Down
                    ) =>
            {
                let down = c.key == crate::keymap::chord::Key::Down;
                self.step_row(down, cx);
                return Some(Handled::Yes);
            }
            Action::RecastCloseTab => {
                self.list.search.delete_word_back();
                InputOutcome::Edited
            }
            Action::Key(_)
            | Action::Paste(_)
            | Action::Confirm
            | Action::Cancel
            | Action::SelectAll => self.list.search.handle(action),
            _ => InputOutcome::Ignored,
        };
        match outcome {
            // Enter opens the result shown (the first, if the shown tab is
            // not one) and moves the keys to its match.
            InputOutcome::Commit => {
                if self.list.searching() {
                    let row = self.selected_row().unwrap_or(0);
                    self.open_result(row, true);
                } else {
                    self.list.typing = false;
                    self.list.focused = true;
                }
            }
            // Esc: first the text, then the box.
            InputOutcome::Cancel => {
                if self.list.searching() {
                    self.list.search.clear();
                    self.run_search(cx);
                } else {
                    self.list.typing = false;
                    self.list.focused = true;
                }
            }
            InputOutcome::Edited => {
                if self.list.search.text() != before {
                    self.run_search(cx);
                }
            }
            InputOutcome::Ignored => {
                // Tab leaves for the list; anything else (a click, a cast)
                // leaves the box and runs.
                self.list.typing = false;
                if matches!(action, Action::FocusNext) {
                    self.list.focused = true;
                    return Some(Handled::Yes);
                }
                return None;
            }
        }
        Some(Handled::Yes)
    }

    /// After a frame: the list's height (from its layout note), and the
    /// scroll the frame drew with, so the next step moves from there.
    pub(crate) fn list_layout(&mut self, hits: &HitMap) {
        let area = hits
            .notes_for(ToolId::Recast.tab())
            .find_map(|(slot, note)| match note {
                LayoutNote::Area(r) if slot == LIST_NOTE => Some(r),
                _ => None,
            });
        self.list.rows = area.map_or(0, |r| r.height);
        self.list.shown = area.is_some();
        self.list.on_rail = hits
            .notes_for(ToolId::Recast.tab())
            .any(|(slot, _)| slot == RAIL_NOTE);
        if let Some(r) = area {
            let listed = self.listed();
            let heights = self.heights(&listed);
            self.list.scroll =
                tablist::window(&heights, self.selected_row(), self.list.scroll, r.height);
        }
    }

    /// The listed rows' heights (a search result with a detail line is
    /// two).
    fn heights(&self, listed: &[Listed]) -> Vec<u16> {
        let tabs = self.set.tabs();
        listed
            .iter()
            .map(|i| {
                let detail = tabs
                    .get(*i)
                    .and_then(|t| self.list.hits_of(t.id()))
                    .is_some_and(|h| h.hits.iter().any(|x| x.snippet.is_some()));
                1 + u16::from(detail)
            })
            .collect()
    }
}

/// The tab list's rows for the shared list keys: the listed tabs, or the
/// results of the search.
impl crate::tools::list_nav::ListNav for Recast {
    fn nav_len(&self) -> usize {
        self.listed().len()
    }

    fn nav_selected(&self) -> Option<usize> {
        self.selected_row()
    }

    fn nav_select(&mut self, i: usize, _cx: &mut ToolCx) {
        self.show_row(i);
    }
}

/// Sets a pane's search hits ([`Editor::set_hits`], the one highlight
/// layer: the find bar's): sorted, none overlapping, the `current` one
/// brought into view. The caret stays where it is unless a hit is the
/// shown one.
///
/// [`Editor::set_hits`]: crate::editor::Editor::set_hits
fn set_hits_quiet(ed: &mut crate::editor::Editor, mut spans: Vec<Span>, current: Option<usize>) {
    if spans.is_empty() && ed.hits().0.is_empty() {
        return;
    }
    spans.sort_by_key(|s| (s.start, s.end));
    let mut end = 0;
    spans.retain(|s| {
        let keep = !s.is_empty() && s.start >= end;
        if keep {
            end = s.end;
        }
        keep
    });
    ed.set_hits(&spans, None);
    if let Some(i) = current {
        show_hit(ed, i);
    }
}

/// Makes hit `i` of `ed` the current one and brings it into view.
fn show_hit(ed: &mut crate::editor::Editor, i: usize) {
    let spans = ed.hits().0.to_vec();
    if let Some(at) = spans.get(i).map(|s| s.start) {
        ed.set_hits(&spans, Some(i));
        ed.set_cursor(at);
    }
}

// ---- the tree ---------------------------------------------------------------

/// The key of the page's node under `Place(recast)`.
pub(crate) const PAGE: &str = "side";

/// `Region "Tab list"` (`#side`): the page's entries under `place`, and
/// the tab list's id. While the page is not drawn (`shown` false) only the
/// tab list is there (the context line's switcher draws it).
pub(crate) fn page(
    r: &Recast,
    place: NodeId,
    shown: bool,
    show_focus: bool,
    b: &mut B,
) -> (NodeSpec, NodeId) {
    let at = place.child(&NodeKey::slot(PAGE));
    let mut node = NodeSpec::new(
        NodeKey::slot(PAGE),
        Role::Region,
        TreeText::hexe("Tab list"),
    );
    for id in entries() {
        if !shown && id != TABS {
            continue;
        }
        if let Some(e) = entry(r, id, at, show_focus && shown, b) {
            node = node.child(e);
        }
    }
    (node, entry_id(at, TABS))
}

/// The page's entry ids, top to bottom.
pub(crate) fn entries() -> [&'static str; 4] {
    [BACK, SEARCH, COUNT, TABS]
}

/// The key of entry `id`.
fn key(id: &'static str) -> NodeKey {
    NodeKey::slot(id)
}

/// The node id of entry `id` under `at`.
pub(crate) fn entry_id(at: NodeId, id: &'static str) -> NodeId {
    at.child(&key(id))
}

/// Entry `id` of the page as a node under `at`, its actions resolved in
/// `b`: `← Places`, the search box, the count line, the tab list.
pub(crate) fn entry(
    r: &Recast,
    id: &str,
    at: NodeId,
    show_focus: bool,
    b: &mut B,
) -> Option<NodeSpec> {
    match id {
        BACK => {
            let nid = entry_id(at, BACK);
            Some(
                NodeSpec::new(key(BACK), Role::Button, TreeText::hexe("Places")).action(b.act(
                    nid,
                    Action::RecastList(ListCmd::Places),
                    ActionKind::Primary,
                    AgentExposure::Read,
                )),
            )
        }
        SEARCH => {
            let nid = entry_id(at, SEARCH);
            let mut state = NodeState::FOCUSABLE;
            let mut n = NodeSpec::new(key(SEARCH), Role::TextInput, TreeText::hexe("Search tabs"))
                // The user's own text; never a target's.
                .value(TreeText::hexe(r.list.search.text().to_owned()))
                .action(b.act(
                    nid,
                    Action::RecastList(ListCmd::Search),
                    ActionKind::Primary,
                    AgentExposure::Read,
                ))
                .action(b.act(
                    nid,
                    Action::RecastList(ListCmd::SearchClear),
                    ActionKind::Secondary,
                    AgentExposure::Read,
                ));
            if r.list.typing && show_focus {
                state |= NodeState::FOCUSED;
                n = n.context(super::tree::ctx(Context::TextInput));
            }
            if r.list.found.pending {
                state |= NodeState::BUSY;
            }
            Some(n.state(state))
        }
        COUNT => Some(
            NodeSpec::new(key(COUNT), Role::Status, TreeText::hexe("Tabs listed"))
                .value(super::tree::target_text(&count_text(r))),
        ),
        TABS => Some(tab_list(r, at, key(TABS), show_focus, b)),
        _ => None,
    }
}

/// `32 tabs · shop.test`, `2 of 32 · searching…`, `no tab holds it`.
pub(crate) fn count_text(r: &Recast) -> String {
    let all = r.set.len();
    let tabs = |n: usize| {
        if n == 1 {
            "1 tab".to_owned()
        } else {
            format!("{n} tabs")
        }
    };
    if !r.list.searching() {
        return match common_host(r) {
            // A target's text: shown escaped, like every row.
            Some(h) if all > 0 => format!("{} · {}", tabs(all), show(h.as_bytes(), &[]).0),
            _ => tabs(all),
        };
    }
    let n = r.list.found.hits.len();
    let f = &r.list.found;
    if f.pending && !r.list.current() {
        format!("searching {} …", tabs(all))
    } else if f.pending {
        format!("{n} of {all} · searching…")
    } else if n == 0 {
        format!("no tab of {all} holds it")
    } else {
        let hits: usize = f.hits.iter().map(|h| h.total).sum();
        let s = if hits == 1 { "" } else { "s" };
        format!("{n} of {all} · {hits} hit{s}")
    }
}

/// The target every tab sends to, when it is one and the same, compact
/// (F2: `shop.test`, `http 127.0.0.1:8080`).
fn common_host(r: &Recast) -> Option<String> {
    let compact = |t: &hexe_core::net::Target| {
        let (scheme, authority) = super::input::compact_target(t);
        format!("{scheme}{authority}")
    };
    let mut hosts = r.set.tabs().iter().map(|t| t.target().map(compact));
    let first = hosts.next()??;
    hosts
        .all(|h| h.as_deref() == Some(first.as_str()))
        .then_some(first)
}

/// `host:port`, as the search knows it.
fn host_text(t: &hexe_core::net::Target) -> String {
    if t.host.contains(':') {
        format!("[{}]:{}", t.host, t.port)
    } else {
        format!("{}:{}", t.host, t.port)
    }
}

/// `TabList "Recast tabs"`: one `Tab` per item. Folded group members and,
/// while a search is on, the tabs without a hit are `HIDDEN`.
pub(crate) fn tab_list(
    r: &Recast,
    at: NodeId,
    key: NodeKey,
    show_focus: bool,
    b: &mut B,
) -> NodeSpec {
    let id = at.child(&key);
    let mut state = NodeState::FOCUSABLE;
    let mut list = NodeSpec::new(key, Role::TabList, TreeText::hexe("Recast tabs"));
    // The wheel's steps first (the role takes the list's first two
    // navigation actions: next, previous); they stop at the list's ends.
    for down in [true, false] {
        list = list.action(b.act(
            id,
            Action::RecastList(ListCmd::Step(down)),
            ActionKind::Navigation,
            AgentExposure::Never,
        ));
    }
    let mut list = list
        .action(b.act(
            id,
            Action::RecastTabNext,
            ActionKind::Navigation,
            AgentExposure::Read,
        ))
        .action(b.act(
            id,
            Action::RecastTabPrev,
            ActionKind::Navigation,
            AgentExposure::Read,
        ))
        .action(b.act(
            id,
            Action::RecastNewTab,
            ActionKind::Secondary,
            AgentExposure::Never,
        ))
        .action(b.act(
            id,
            Action::RecastList(ListCmd::Focus),
            ActionKind::Secondary,
            AgentExposure::Read,
        ))
        // `nav.search` on the list is its search box: the one find chord
        // (`find.open`, find lane) reaches the box through this node
        // while the list has the keys. Agents use the box's own action.
        .action(b.act(
            id,
            Action::Search,
            ActionKind::Secondary,
            AgentExposure::Never,
        ));
    if r.list.focused && show_focus {
        state |= NodeState::FOCUSED;
        list = list.context(super::tree::ctx(Context::List));
    }
    let tabs = r.set.tabs();
    let listed = r.listed();
    list = list.state(state).count(Count {
        total: tabs.len() as u64,
        first_shown: 0,
    });
    let active = r.set.active_index();
    for (i, t) in tabs.iter().enumerate() {
        let key = NodeKey::RecastTab(t.id().0);
        let tid = id.child(&key);
        let mut state = NodeState::FOCUSABLE;
        if active == Some(i) {
            state |= NodeState::SELECTED;
        }
        if !listed.contains(&i) {
            state |= NodeState::HIDDEN;
        }
        if t.is_sending() {
            state |= NodeState::BUSY;
        }
        if t.shown_item().is_some_and(|h| h.error.is_some()) {
            state |= NodeState::INVALID;
        }
        let mut tab = NodeSpec::new(key, Role::Tab, TreeText::hexe(format!("#{}", t.id().0)))
            .value(super::tree::target_text(&super::shown_title(t)))
            .state(state)
            .action(b.named(
                tid,
                "nav.confirm",
                "Select",
                Action::RecastSelectTab(i),
                ActionKind::Primary,
                AgentExposure::Read,
            ))
            .action(b.act(
                tid,
                Action::RecastRenameTab,
                ActionKind::Secondary,
                AgentExposure::Never,
            ))
            .action(b.act(
                tid,
                Action::RecastCloseTabAt(i),
                ActionKind::Destructive,
                AgentExposure::Never,
            ));
        if r.tabs.get(&t.id()).is_some_and(|u| u.edited) {
            tab.description = Some(TreeText::hexe("edited"));
        }
        if let Some(g) = r.set.group_of(t.id()) {
            tab.description = Some(super::tree::target_text(&format!("group {}", g.name())));
        }
        if let Some(h) = r.list.hits_of(t.id()) {
            // Where the search found its text: the user's own words, the
            // places HEXE's.
            let hits = if h.total == 1 {
                "1 hit".to_owned()
            } else {
                format!("{} hits", h.total)
            };
            tab.description = Some(TreeText::hexe(hits));
        }
        list = list.child(tab);
    }
    list
}

// ---- the rows ---------------------------------------------------------------

/// `raw` as display text of at most [`ROW_BYTES`] bytes of input, with
/// `marks` (byte spans of `raw`) mapped into it: valid text as it is, a
/// hidden or control character as `·`, an invalid byte as `\xNN` (one byte
/// stays one glyph; nothing is dropped).
fn show(raw: &[u8], marks: &[Range<usize>]) -> (String, Vec<Range<usize>>) {
    let raw = raw.get(..raw.len().min(ROW_BYTES)).unwrap_or(raw);
    let mut out = String::with_capacity(raw.len());
    // Output offset of each input byte (and of the end).
    let mut at: Vec<usize> = Vec::with_capacity(raw.len() + 1);
    for chunk in raw.utf8_chunks() {
        for c in chunk.valid().chars() {
            for _ in 0..c.len_utf8() {
                at.push(out.len());
            }
            if hexe_core::http::display::is_hidden_char(c) || c.is_control() {
                out.push('·');
            } else {
                out.push(c);
            }
        }
        for b in chunk.invalid() {
            at.push(out.len());
            out.push_str(&format!("\\x{b:02X}"));
        }
    }
    at.push(out.len());
    let map = |m: &Range<usize>| -> Option<Range<usize>> {
        let s = *at.get(m.start.min(raw.len()))?;
        let e = *at.get(m.end.min(raw.len()))?;
        (s < e).then_some(s..e)
    };
    (out, marks.iter().filter_map(map).collect())
}

/// `spans` that lie in `within`, relative to its start.
fn inside(spans: &[Range<usize>], within: Range<usize>) -> Vec<Range<usize>> {
    spans
        .iter()
        .filter(|s| within.start <= s.start && s.end <= within.end)
        .map(|s| s.start - within.start..s.end - within.start)
        .collect()
}

/// What the row of `tab` shows; `host` when the tabs differ in it;
/// `folded` when the row stands for its collapsed group of that many.
fn row(r: &Recast, tab: &RecastTab, host: bool, folded: Option<usize>) -> Row {
    let hits = r.list.hits_of(tab.id());
    let find = |p: Place| hits.and_then(|h| h.hits.iter().find(|x| x.place == p));
    let req: &HttpMessage = tab.request();
    let line = req.request_line();
    let method = line.map_or(&[][..], |l| req.span_bytes(l.method));
    let target = line.and_then(|l| l.target);
    let mut out = Row {
        num: tab.id().0.to_string(),
        method: show(method, &[]).0,
        edited: r.tabs.get(&tab.id()).is_some_and(|u| u.edited),
        marked: r.marks.contains(&tab.id()),
        ..Row::default()
    };
    // The path of the request shown, with the path hit's marks when the
    // hit is in this very request.
    let shown_attempt = match tab.view() {
        HistoryView::Entry(i) => Some(i),
        HistoryView::Draft => None,
    };
    let path_spans: Vec<Range<usize>> = find(Place::Path)
        .filter(|h| h.attempt == shown_attempt)
        .map(|h| h.spans.clone())
        .unwrap_or_default();
    if tab.has_custom_title() {
        let name = super::shown_title(tab);
        let marks = find(Place::Name)
            .map(|h| h.spans.clone())
            .unwrap_or_default();
        // An Apprentice title carries a one-char mark before the name.
        let lead = name.len().saturating_sub(tab.title().len());
        let marks: Vec<_> = marks.iter().map(|m| m.start + lead..m.end + lead).collect();
        (out.path, out.path_marks) = show(name.as_bytes(), &marks);
    } else if let Some(t) = target {
        let marks = inside(&path_spans, t.start..t.end);
        (out.path, out.path_marks) = show(req.span_bytes(t), &marks);
    }
    if let Some(n) = folded {
        out.fold = format!("▶ ({n})");
    }
    let host_hit = find(Place::Host);
    if host || host_hit.is_some() {
        if let Some(t) = tab.target() {
            let text = host_text(t);
            let marks = host_hit.map(|h| h.spans.clone()).unwrap_or_default();
            let (lead, lead_marks) = show(text.as_bytes(), &marks);
            out.lead = format!("{lead} ");
            out.lead_marks = lead_marks;
        }
    }
    let n = tab.history().len();
    // Scry: the tab holds anchor A while another is shown.
    let anchor = r.holds_anchor_elsewhere(tab.id());
    out.casts = match (anchor, n > 1) {
        (true, true) => Some(format!("·A ×{n}")),
        (true, false) => Some("·A".to_owned()),
        (false, true) => Some(format!("×{n}")),
        (false, false) => None,
    };
    out.status = if tab.is_sending() {
        Status::Sending
    } else {
        match tab.last_item() {
            None => Status::None,
            Some(h) => match (
                &h.error,
                h.final_response().and_then(HttpMessage::status_code),
            ) {
                (None, Some(code)) => Status::Code(code),
                _ => Status::Failed,
            },
        }
    };
    // The status shown is the newest attempt's: marked when the hit is
    // that attempt's.
    out.status_mark = find(Place::Status).is_some_and(|h| h.attempt == n.checked_sub(1) && n > 0);
    // A hit inside a message: the detail line says where and shows it.
    if let Some(th) = hits {
        if let Some(h) = th.hits.iter().find(|h| h.snippet.is_some()) {
            if let Some(s) = &h.snippet {
                let (text, marks) = show(&s.bytes, std::slice::from_ref(&s.mark));
                let mut mark = marks.into_iter().next().unwrap_or(0..0);
                // `…` where the line goes on beyond the bytes shown.
                let mut text = text;
                if s.cut_head {
                    text.insert(0, '…');
                    mark = mark.start + '…'.len_utf8()..mark.end + '…'.len_utf8();
                }
                if s.cut_tail {
                    text.push('…');
                }
                out.detail = Some(Detail {
                    place: place_text(h),
                    text,
                    mark,
                    more: th.total.saturating_sub(1),
                });
            }
        }
    }
    out
}

/// `req #1`, `resp #2`, `draft`.
fn place_text(h: &Hit) -> String {
    let what = match h.place {
        Place::Response => "resp",
        _ => "req",
    };
    match h.attempt {
        Some(i) => format!("{what} #{}", i + 1),
        None => "draft".to_owned(),
    }
}

// ---- drawing ----------------------------------------------------------------

/// `← Places`, one row (the entry's node records the press).
pub(crate) fn back_line(theme: &Theme) -> Line<'static> {
    Line::from(vec![
        TextSpan::styled(" ← ", theme.accented()),
        TextSpan::styled("Places", Style::default().fg(theme.text)),
    ])
}

/// The search box's row, `cells` wide: `/ ` and the text (or the prompt),
/// and where the caret is (cells from the row's start) while it has the
/// keys.
pub(crate) fn search_line(
    r: &Recast,
    cells: u16,
    key: Option<&str>,
    theme: &Theme,
) -> (Line<'static>, Option<u16>) {
    let lead = TextSpan::styled(" / ", theme.muted());
    let room = cells.saturating_sub(4);
    if !r.list.typing && !r.list.searching() {
        let prompt = match key {
            Some(k) => format!("search tabs · {k}"),
            None => "search tabs".to_owned(),
        };
        let st = Style::default().fg(theme.text_muted);
        return (
            Line::from(vec![
                lead,
                TextSpan::styled(crate::ui::ellipsize(&prompt, room), st),
            ]),
            None,
        );
    }
    let base = Style::default()
        .fg(theme.text)
        .add_modifier(Modifier::UNDERLINED);
    let (spans, caret) = crate::line_input::spans(&r.list.search, room.max(1), base, theme);
    let mut all = vec![lead];
    all.extend(spans);
    (Line::from(all), r.list.typing.then_some(3 + caret))
}

/// The count line.
pub(crate) fn count_line(r: &Recast, cells: u16, theme: &Theme) -> Line<'static> {
    Line::from(TextSpan::styled(
        format!(
            " {}",
            crate::ui::ellipsize(&count_text(r), cells.saturating_sub(2))
        ),
        theme.muted(),
    ))
}

/// Draws the tab list `node` into `area`: only the rows in view are read
/// from the tabs. Records the area for [`Recast::list_layout`].
#[allow(clippy::too_many_arguments)] // tree, node, table, buffer
pub(crate) fn draw_list(
    r: &Recast,
    tree: &Tree,
    node: &Node,
    actions: Actions<'_>,
    area: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    theme: &Theme,
) {
    if area.is_empty() {
        return;
    }
    hits.note(ToolId::Recast.tab(), LIST_NOTE, LayoutNote::Area(area));
    let listed = r.listed();
    if listed.is_empty() {
        let text = if r.list.searching() && !r.list.found.pending {
            " No tab holds that text"
        } else if r.list.searching() {
            " searching…"
        } else {
            " No tabs yet"
        };
        Line::from(TextSpan::styled(text, theme.muted())).render(Rect { height: 1, ..area }, buf);
        return;
    }
    let heights = r.heights(&listed);
    let top = tablist::window(&heights, r.selected_row(), r.list.scroll, area.height);
    // Rows in view: at most one per screen row.
    let host = common_host(r).is_none();
    let tabs = r.set.tabs();
    let nodes = tablist::listed(tree, node);
    let folds: HashMap<usize, Option<usize>> = if r.list.searching() {
        HashMap::new()
    } else {
        super::group::folded_tabs(&r.set, &r.group_ui.collapsed)
            .into_iter()
            .collect()
    };
    let mut hints: HashMap<NodeId, Row> = HashMap::new();
    for (k, i) in listed
        .iter()
        .enumerate()
        .skip(top)
        .take(usize::from(area.height))
    {
        if let (Some(tab), Some(n)) = (tabs.get(*i), nodes.get(k)) {
            let folded = folds.get(i).copied().flatten();
            hints.insert(n.id, row(r, tab, host, folded));
        }
    }
    let searching = r.list.searching();
    let press = |k: usize| searching.then_some(Action::RecastList(ListCmd::Pick(k)));
    tablist::draw(
        tree,
        node,
        &hints,
        actions,
        &press,
        top,
        r.list.focused,
        area,
        buf,
        hits,
        theme,
    );
}

/// The node of the left bar's list entry (`#rail/recast-list`).
pub(crate) fn rail_list() -> NodeId {
    crate::shell::bars::entry_id(hexe_core::tree::BarEdge::Left, LIST)
}

/// The left bar's entry `id` as a node, its actions resolved into
/// `resolve`: `← Places`, or `Region "Tab list"` with the search box, the
/// count line and the tab list. Focus is logic here (the keys' place); the
/// drawing reads the frame's `show_focus`.
pub(crate) fn rail_entry(
    r: &Recast,
    id: &str,
    resolve: &mut Vec<(NodeId, hexe_core::tree::ActionName, Action)>,
) -> Option<NodeSpec> {
    let rail = crate::shell::bars::bar_id(hexe_core::tree::BarEdge::Left);
    let mut b = B {
        resolve: Vec::new(),
    };
    let node = match id {
        BACK => entry(r, BACK, rail, true, &mut b),
        LIST => {
            let at = entry_id(rail, LIST);
            let mut node = NodeSpec::new(key(LIST), Role::Region, TreeText::hexe("Tab list"));
            for id in [SEARCH, COUNT, TABS] {
                if let Some(e) = entry(r, id, at, true, &mut b) {
                    node = node.child(e);
                }
            }
            Some(node)
        }
        _ => None,
    };
    resolve.append(&mut b.resolve);
    node
}

/// How the left bar's entry `id` draws: `← Places` in one row, the list
/// entry in the rows that are left (never fewer than four: the search,
/// the count and two tabs).
pub(crate) fn rail_item<'a>(
    r: &'a Recast,
    id: &str,
    node: &'a Node,
    view: &'a crate::dispatch::View,
    cx: &'a crate::tools::RenderCx<'a>,
) -> Option<crate::ui::roles::bar::BarItem<'a>> {
    use crate::ui::roles::bar::{BarItem, Form, Size};
    let form = match id {
        BACK => Form::draw(Size::Rows(1), 0, move |rect, buf, hits| {
            back_line(cx.theme).render(rect, buf);
            place(hits, node, view.actions(), rect);
        }),
        LIST => Form::draw(Size::Fill { min: 4 }, 0, move |rect, buf, hits| {
            hits.note(ToolId::Recast.tab(), RAIL_NOTE, LayoutNote::Area(rect));
            let caret = draw_rows(
                r,
                view.tree(),
                node.id,
                false,
                view.actions(),
                rect,
                buf,
                hits,
                cx,
            );
            if let Some(at) = caret {
                hits.note(
                    crate::shell::rail::RAIL_NOTE,
                    crate::shell::rail::CARET_SLOT,
                    LayoutNote::Area(Rect::new(at.x, at.y, 1, 1)),
                );
            }
        }),
        _ => return None,
    };
    Some(BarItem {
        id: node.id,
        forms: vec![form],
    })
}

/// Records `rect` as node `n` with its press (its gesture, else its
/// primary action).
fn place(hits: &mut HitMap, n: &Node, actions: Actions<'_>, rect: Rect) {
    let gesture = crate::dispatch::gesture(n, actions, false).or_else(|| {
        actions
            .of_kind(n, ActionKind::Primary)
            .map(|a| crate::hit::HitTarget::Button(Box::new(a.clone())))
    });
    hits.place_node(rect, n.id, crate::ui::roles::Part::Body, gesture);
}

/// Draws the page's rows under `parent` into `area`, top to bottom:
/// `← Places` (`with_back`), the search box, the count, the tab list in
/// the rows left. Each is its node's region (a press is its gesture).
/// Returns where the search box's caret is while it has the keys.
#[allow(clippy::too_many_arguments)] // tree, table, buffer, hit map
pub(crate) fn draw_rows(
    r: &Recast,
    tree: &Tree,
    parent: NodeId,
    with_back: bool,
    actions: Actions<'_>,
    area: Rect,
    buf: &mut Buffer,
    hits: &mut HitMap,
    cx: &crate::tools::RenderCx,
) -> Option<ratatui::layout::Position> {
    if area.is_empty() {
        return None;
    }
    let theme = cx.theme;
    let row = |n: u16| Rect {
        y: area.y.saturating_add(n),
        height: u16::from(n < area.height),
        ..area
    };
    let node = |id: &'static str| tree.get(entry_id(parent, id));
    let mut at = 0u16;
    let mut caret = None;
    if with_back {
        if let Some(n) = node(BACK) {
            back_line(theme).render(row(at), buf);
            place(hits, n, actions, row(at));
        }
        at += 1;
    }
    if let Some(n) = node(SEARCH) {
        let key = cx
            .labels
            .primary_compact(&Action::RecastList(ListCmd::Search), &r.pane_chain(REQUEST));
        let (line, c) = search_line(r, area.width, key.as_deref(), theme);
        line.render(row(at), buf);
        place(hits, n, actions, row(at));
        if let (Some(c), true) = (c, n.state.contains(NodeState::FOCUSED) && cx.show_focus) {
            let p = ratatui::layout::Position::new(row(at).x.saturating_add(c), row(at).y);
            caret = row(at).contains(p).then_some(p);
        }
    }
    at += 1;
    if node(COUNT).is_some() {
        count_line(r, area.width, theme).render(row(at), buf);
    }
    at += 1;
    if let Some(n) = node(TABS) {
        let list = Rect {
            y: area.y.saturating_add(at),
            height: area.height.saturating_sub(at),
            ..area
        };
        draw_list(r, tree, n, actions, list, buf, hits, theme);
    }
    caret
}

/// Draws the page in place of the panes (no left bar): its region `page`
/// of the view's tree, `← Places` first.
#[allow(clippy::too_many_arguments)] // tree, table, frame, hit map
pub(crate) fn draw_page(
    r: &Recast,
    tree: &Tree,
    page: NodeId,
    actions: Actions<'_>,
    area: Rect,
    frame: &mut ratatui::Frame,
    hits: &mut HitMap,
    cx: &crate::tools::RenderCx,
) {
    if area.is_empty() {
        return;
    }
    frame.render_widget(ratatui::widgets::Clear, area);
    hits.place(area, page, crate::ui::roles::Part::Body);
    let caret = draw_rows(
        r,
        tree,
        page,
        true,
        actions,
        area,
        frame.buffer_mut(),
        hits,
        cx,
    );
    if let Some(at) = caret {
        frame.set_cursor_position(at);
    }
}

#[cfg(test)]
// The marks under test are slices of one byte range each.
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;

    #[test]
    fn show_maps_marks_through_escapes() {
        let (s, m) = show(b"/a\xff/login", &[4..9]);
        assert_eq!(s, "/a\\xFF/login");
        assert_eq!(m.first().and_then(|r| s.get(r.clone())), Some("login"));
        let (s, m) = show("/caf\u{e9}?q=1".as_bytes(), &[6..9]);
        assert_eq!(m.first().and_then(|r| s.get(r.clone())), Some("?q="));
        let (s, _) = show(b"a\tb\x1b", &[]);
        assert_eq!(s, "a·b·");
        // A span past the cut is dropped, never a panic.
        let long = vec![b'a'; ROW_BYTES + 50];
        let (s, m) = show(&long, &[ROW_BYTES + 10..ROW_BYTES + 20]);
        assert_eq!((s.len(), m.len()), (ROW_BYTES, 0));
    }

    #[test]
    fn inside_keeps_spans_of_the_range_relative_to_it() {
        assert_eq!(inside(&[5..8, 20..22], 4..10), vec![1..4]);
        assert!(inside(&[2..6], 4..10).is_empty());
    }
}
