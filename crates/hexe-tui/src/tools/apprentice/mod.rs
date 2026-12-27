//! The Apprentice **lens** (AP3, `docs/ux/apprentice.md` §7; brief mock C):
//! the tool behind `ToolId::Apprentice`, appended last so every
//! `tab.select.N` keeps its tool. Four views on the context line:
//!
//! - **`inbox`** (default): every handoff, what still needs the user on
//!   top, with Kind / What / State / Age and the unread dot; beside it (from
//!   100 cells) or opened (under 100, `Enter`; `v` peeks) the **detail**:
//!   Asked, Did, Handed over (the window's card component, the same
//!   buttons and actions).
//! - **`thread`**: the transcript, read-only, following its bottom only
//!   while at the bottom; a handoff row jumps to it in the inbox.
//! - **`activity`**: today's tool-call log, newest first, filterable.
//! - **`cage`**: the tier, the scope the Apprentice is held to, and what was
//!   dropped (cage drops, refused and dropped handoffs, skipped file lines).
//!
//! The lens holds no store: the app hands it the engine's snapshot
//! ([`LensData`], rule 1) and everything it shows is computed then, never
//! while drawing (rule 4). Selection is pinned to a **handoff id**, so a
//! handoff arriving while the detail is open never moves the card, its
//! filled button or `y` (QA-1640's rule, as in the window). Card actions are
//! handed back to the app as [`ApprenticeCmd::Press`] of the shown card,
//! where the window's press path runs them (Import asks once; Approve acts
//! on release and only on the focused pending card).

mod model;
mod render;
#[cfg(test)]
mod tests;
pub(crate) mod tree;
#[cfg(test)]
mod tree_tests;

use std::time::{Duration, Instant, SystemTime};

use hexe_core::apprentice::handoff::{HandoffKind, HandoffState};

pub use model::{InboxRow, LensData, RunBrief, ThreadItem};

use super::{Handled, Hint, PaneSet, PaneSpec, Split, ToolCx, ToolId, ToolView};
use crate::action::Action;
use crate::apprentice::cards::{self, Card};
use crate::apprentice::{ApprenticeCmd as Cmd, CardButton, LensTab};
use crate::hit::HitTarget;
use crate::keymap::Context;
use crate::shell::levels::Level;
use crate::toast::ToastLevel;
use crate::tools::recast::input::{InputOutcome, LineInput};
use crate::tools::tab::TabId;

/// The list pane (inbox, thread, activity, cage) and the detail pane.
const PANES: &[PaneSpec] = &[
    PaneSpec {
        title: "Inbox",
        context: Context::ApprenticeInbox,
        empty: &[],
        hints: &[],
    },
    PaneSpec {
        title: "Handed over",
        context: Context::ApprenticeInbox,
        empty: &[],
        hints: &[],
    },
];

/// The list pane's index.
pub const LIST: usize = 0;
/// The detail pane's index.
pub const DETAIL: usize = 1;

/// Rows a page key moves.
const PAGE: usize = 10;
/// How often the ages are brought up to date while the lens is shown.
const TICK: Duration = Duration::from_secs(30);

/// The Apprentice lens.
#[derive(Debug)]
pub struct ApprenticeLens {
    panes: PaneSet,
    data: std::sync::Arc<LensData>,
    /// Now, in Unix ms (the ages): the data's, then the minute tick's.
    now_ms: u64,
    /// The inbox rows in display order.
    rows: Vec<InboxRow>,
    /// The thread's items, oldest first.
    thread: Vec<ThreadItem>,
    /// The thread's rows at [`Self::thread_w`] (wrapped when the data or
    /// the width changes, never while drawing).
    thread_lines: Vec<render::TLine>,
    /// The width the thread was wrapped at.
    thread_w: u16,
    /// The list's body as last drawn (paging, keeping rows in view).
    body: ratatui::layout::Rect,
    /// The selected handoff's card (built when the data or the selection
    /// changes, through the window's builder).
    card: Option<Card>,
    view: LensTab,
    /// The selected inbox row, by handoff id (pinned).
    sel: Option<u64>,
    /// Under 100 cells: the detail is opened full width.
    opened: bool,
    /// Under 100 cells: the detail is peeked under the list.
    peek: bool,
    /// The filled button of the detail's card (`None`: its default).
    button: Option<usize>,
    /// The selection moved by itself onto another card (the one selected
    /// left): the next `y`, or a key or `Enter` that changes the card, only
    /// says so (QA-1820).
    moved: bool,
    /// The card the last drawn frame showed in the detail (QA-2015): a
    /// card key acts only on it, never on a card not drawn yet.
    seen: Option<u64>,
    /// Rows the detail is scrolled down by.
    detail_scroll: u16,
    /// The detail's furthest scroll as last drawn (`None`: not drawn yet).
    detail_max: Option<u16>,
    /// The thread's selected handoff row.
    thread_sel: Option<u64>,
    /// The thread's first shown row (`None`: follows the bottom).
    thread_top: Option<usize>,
    /// The activity view's first shown row.
    activity_top: usize,
    /// The cage view's first shown row.
    cage_top: usize,
    /// The memory view's selected file (by row, AP6).
    pub(crate) mem_sel: usize,
    /// The selected kept version (`None`: the current file).
    pub(crate) ver_sel: Option<usize>,
    /// The memory view's first shown row.
    pub(crate) mem_top: usize,
    /// The `review` proposal shown whole instead of a file (by handoff id;
    /// the Memory card's `[ View whole ]`, QA-1956).
    pub(crate) prop_sel: Option<u64>,
    /// The file and version last asked of the engine (one request each).
    mem_asked: Option<(String, Option<u32>)>,
    /// The memory change a dialog asks about.
    mem_dialog: Option<(crate::dialog::DialogId, MemAsk)>,
    /// The activity filter.
    filter: LineInput,
    /// The activity filter field is open.
    filtering: bool,
    level: Level,
    /// The level changed since the last frame: draw again (the app tells
    /// the level after drawing, before the layout feedback).
    relayout: bool,
    /// The lens is the shown tool (its minute tick runs).
    shown: bool,
    tick_due: Option<Instant>,
    /// The list was last drawn under [`render::NARROW`] cells.
    narrow: bool,
}

impl Default for ApprenticeLens {
    fn default() -> Self {
        Self {
            panes: PaneSet::new(PANES, Split::Cols(&[50, 50])),
            data: std::sync::Arc::new(LensData::default()),
            now_ms: 0,
            rows: Vec::new(),
            thread: Vec::new(),
            thread_lines: Vec::new(),
            thread_w: 80,
            body: ratatui::layout::Rect::default(),
            card: None,
            view: LensTab::Inbox,
            sel: None,
            opened: false,
            peek: false,
            button: None,
            moved: false,
            seen: None,
            detail_scroll: 0,
            detail_max: None,
            thread_sel: None,
            thread_top: None,
            activity_top: 0,
            cage_top: 0,
            mem_sel: 0,
            ver_sel: None,
            mem_top: 0,
            prop_sel: None,
            mem_asked: None,
            mem_dialog: None,
            filter: LineInput::default(),
            filtering: false,
            level: Level::One,
            relayout: false,
            shown: false,
            tick_due: None,
            narrow: false,
        }
    }
}

// ---- status-line hints (the selected kind decides, §7) ---------------------

const OPEN: Hint = Hint::new(Action::Apprentice(Cmd::Open), "open");
const VIEW: Hint = Hint::new(Action::Apprentice(Cmd::ViewNext), "view");
const IMPORT: Hint = Hint::new(Action::Apprentice(Cmd::Import), "import");
const COPY: Hint = Hint::new(Action::Apprentice(Cmd::Copy), "copy");
const TRANSMUTER: Hint = Hint::new(Action::Apprentice(Cmd::OpenTransmuter), "transmuter");
const DISCARD: Hint = Hint::new(Action::Apprentice(Cmd::Discard), "discard");
const DISMISS: Hint = Hint::new(Action::Apprentice(Cmd::Discard), "dismiss");
const ACCEPT: Hint = Hint::new(Action::Apprentice(Cmd::Accept), "accept");
const DELETE: Hint = Hint::new(Action::Apprentice(Cmd::Delete), "delete");
const APPROVE: Hint = Hint::new(Action::Apprentice(Cmd::ApproveSend), "approve");
const RUN: Hint = Hint::new(Action::Apprentice(Cmd::ApproveSend), "run");
const DENY: Hint = Hint::new(Action::Apprentice(Cmd::DenySend), "deny");
const BACK: Hint = Hint::new(Action::Cancel, "inbox");
const WINDOW: Hint = Hint::new(Action::Apprentice(Cmd::Toggle), "window");
const FILTER: Hint = Hint::new(Action::Search, "filter");

const H_RECIPE: &[Hint] = &[OPEN, IMPORT, COPY, DISCARD];
const H_IMPORTED: &[Hint] = &[OPEN, COPY, TRANSMUTER, DELETE];
const H_NOTE: &[Hint] = &[OPEN, ACCEPT, DISCARD, DELETE];
const H_SEND: &[Hint] = &[OPEN, APPROVE, DENY];
const H_CHECK: &[Hint] = &[OPEN, RUN, DENY];
const H_REFUSAL: &[Hint] = &[OPEN, DISMISS, DELETE];
const H_CAST: &[Hint] = &[OPEN, DISMISS, DELETE];
const H_DONE: &[Hint] = &[OPEN, DELETE];
const H_EMPTY: &[Hint] = &[WINDOW, VIEW];
const H_BACK: &[Hint] = &[BACK];
const H_THREAD: &[Hint] = &[OPEN, VIEW];
const H_ACTIVITY: &[Hint] = &[FILTER, VIEW];
const H_CAGE: &[Hint] = &[VIEW];
/// The memory view on a file's current text: step to a version, delete.
const H_MEMORY: &[Hint] = &[
    Hint::new(Action::Apprentice(Cmd::ButtonNext), "version"),
    Hint::new(Action::Apprentice(Cmd::Delete), "delete"),
    VIEW,
];
/// The memory view on a kept version: `Enter` reverts to it (UX 13).
const H_MEMORY_VERSION: &[Hint] = &[
    Hint::new(Action::Apprentice(Cmd::Open), "revert"),
    Hint::new(Action::Apprentice(Cmd::ButtonPrev), "newer"),
    Hint::new(Action::Apprentice(Cmd::ButtonNext), "older"),
    Hint::new(Action::Apprentice(Cmd::Delete), "delete"),
];
/// The memory view on a proposal: `Enter` opens its card in the inbox.
const H_MEMORY_PROPOSAL: &[Hint] = &[
    Hint::new(Action::Apprentice(Cmd::Open), "card"),
    Hint::new(Action::Cancel, "files"),
    VIEW,
];

/// A memory change the memory view asks about (Cancel default).
#[derive(Debug, Clone, PartialEq, Eq)]
enum MemAsk {
    Revert {
        file: String,
        seq: u32,
        hash: String,
    },
    Delete(String),
}
const H_FILTERING: &[Hint] = &[
    Hint::new(Action::Apprentice(Cmd::Open), "done"),
    Hint::new(Action::Cancel, "clear"),
];

/// `Enter <verb>` in the detail, by the filled button.
macro_rules! detail_hints {
    ($name:ident, $verb:literal, $($rest:expr),*) => {
        const $name: &[Hint] = &[Hint::new(Action::Apprentice(Cmd::Open), $verb), $($rest,)* BACK];
    };
}
detail_hints!(D_IMPORT, "import", COPY, TRANSMUTER);
detail_hints!(D_COPY, "copy", IMPORT);
detail_hints!(D_TRANSMUTER, "transmuter", COPY);
detail_hints!(D_ACCEPT, "accept", DISCARD, DELETE);
detail_hints!(D_DISCARD, "discard", ACCEPT, DELETE);
detail_hints!(D_DELETE, "delete",);
detail_hints!(D_DENY, "deny", APPROVE, DENY);
detail_hints!(D_APPROVE, "approve", DENY);
detail_hints!(D_RUN, "run", DENY);
detail_hints!(D_DISMISS, "dismiss", DELETE);
detail_hints!(D_VIEW, "view", ACCEPT, DISCARD);
detail_hints!(D_VIEW_REQUEST, "view", APPROVE, DENY);
detail_hints!(D_REVEAL, "show values", APPROVE, DENY);
detail_hints!(D_OPEN_TASK, "open the scan task", DELETE);
detail_hints!(D_OPEN_CAST, "open as Quick Cast", DISMISS);

impl ApprenticeLens {
    /// Takes the app's new data: rebuilds the rows, the thread and the
    /// card, and keeps the selection on the same handoff. When the selected
    /// handoff is gone the row now at its place is selected, and the next
    /// card key or `Enter` only says so (never acts on a card that just took
    /// the place of another; `n` still denies).
    pub fn set_data(&mut self, data: std::sync::Arc<LensData>) {
        let old_rows = std::mem::take(&mut self.rows);
        self.now_ms = data.now_ms;
        self.data = data;
        self.rows = self.data.inbox();
        self.thread = self.data.thread();
        self.thread_lines = render::thread_lines(&self.thread, self.thread_w);
        match self.sel {
            Some(id) if self.rows.iter().any(|r| r.id == id) => {}
            Some(id) => {
                let at = old_rows.iter().position(|r| r.id == id).unwrap_or(0);
                let next = self
                    .rows
                    .get(at.min(self.rows.len().saturating_sub(1)))
                    .map(|r| r.id);
                self.button = None;
                // Any card that took the selected one's place needs a look
                // before a card key acts on it (QA-1820: a Delete or a
                // context-menu row aimed at the old card); the window's
                // rule (QA-1823).
                self.moved = crate::apprentice::retargeted(Some(id), next);
                self.sel = next;
                self.detail_scroll = 0;
            }
            // Pinned at once: a row arriving later never becomes the
            // selection by landing on top.
            None => self.sel = self.rows.first().map(|r| r.id),
        }
        if self
            .thread_sel
            .is_some_and(|id| !self.thread_ids().any(|t| t == id))
        {
            self.thread_sel = None;
        }
        // The memory view follows what is loaded (the app re-opens a file
        // after a revert or a delete); the selection stays in the list.
        let files = self.data.snap.memory.files.len();
        if let Some(v) = self.data.extras.memory_file.as_deref() {
            let loaded = (v.file.clone(), v.seq);
            if self.mem_asked.as_ref() != Some(&loaded) {
                if let Some(i) = self
                    .data
                    .snap
                    .memory
                    .files
                    .iter()
                    .position(|f| f.file == v.file)
                {
                    self.mem_sel = i;
                }
                self.ver_sel = v
                    .seq
                    .and_then(|s| v.versions.iter().position(|x| x.seq == s));
                self.mem_asked = Some(loaded);
            }
        }
        if self.mem_sel >= files {
            self.mem_sel = files.saturating_sub(1);
            self.ver_sel = None;
        }
        self.rebuild_card();
    }

    /// Shows `view` (from the context line, the palette or the window).
    pub fn set_view(&mut self, view: LensTab) {
        if self.view != view {
            self.view = view;
            self.filtering = false;
            if view != LensTab::Inbox {
                let _ = self.panes.set_focus(LIST);
            }
        }
    }

    /// Selects handoff `id` (the window's focused card when zooming, a
    /// thread row): its detail starts on the card's default button.
    pub fn select(&mut self, id: u64) {
        if self.rows.iter().any(|r| r.id == id) {
            if self.sel != Some(id) {
                self.detail_scroll = 0;
            }
            self.sel = Some(id);
            self.button = None;
            self.moved = false;
            self.rebuild_card();
        }
    }

    fn rebuild_card(&mut self) {
        let old = self.card.take();
        self.card = self
            .sel
            .and_then(|id| self.data.handoff(id))
            .map(|h| cards::card(h, &self.data.snap, &self.data.extras));
        // The buttons changed under the filled one (imported, denied): back
        // to the card's default.
        let same = |a: &Card, b: &Card| {
            a.id == b.id
                && a.buttons.len() == b.buttons.len()
                && a.buttons
                    .iter()
                    .zip(&b.buttons)
                    .all(|(x, y)| x.which == y.which && x.enabled == y.enabled)
        };
        if !matches!((&old, &self.card), (Some(a), Some(b)) if same(a, b)) {
            self.button = None;
        }
    }

    fn thread_ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.thread.iter().filter_map(|t| match t {
            ThreadItem::Handoff { id, .. } => Some(*id),
            _ => None,
        })
    }

    /// True when the detail is on screen (beside the list, opened or peeked).
    pub fn detail_shown(&self) -> bool {
        self.view == LensTab::Inbox && (self.level.has_exchange() || self.opened || self.peek)
    }

    /// True when the detail holds the focus.
    pub fn detail_focused(&self) -> bool {
        self.detail_shown() && (self.panes.focus() == DETAIL || self.opened)
    }

    fn sel_index(&self) -> Option<usize> {
        self.sel
            .and_then(|id| self.rows.iter().position(|r| r.id == id))
    }

    fn move_sel(&mut self, to: usize) {
        if let Some(r) = self.rows.get(to) {
            let id = r.id;
            if self.sel != Some(id) {
                self.sel = Some(id);
                self.button = None;
                self.detail_scroll = 0;
                self.rebuild_card();
            }
            self.moved = false;
        }
    }

    /// The press `which` of the detail's card, as the app's action (the
    /// window's press path runs it). `None`: no card, or not that button.
    fn press(&self, which: CardButton) -> Option<Action> {
        let c = self.card.as_ref()?;
        c.button(which)?;
        Some(Action::Apprentice(Cmd::Press(c.id, which)))
    }

    /// `d` on the shown card: Discard a note, Dismiss a refusal or a new
    /// recipe (as the window).
    fn discard(&self) -> Option<Action> {
        let c = self.card.as_ref()?;
        let which = [CardButton::Discard, CardButton::Dismiss]
            .into_iter()
            .find(|b| c.button(*b).is_some())
            .or((c.kind == HandoffKind::Recipe && c.needs_me).then_some(CardButton::Dismiss))?;
        Some(Action::Apprentice(Cmd::Press(c.id, which)))
    }

    /// Opens the selected handoff's detail: under 100 cells full width,
    /// from 100 by moving the focus into it.
    fn open(&mut self) {
        if self.sel.is_none() {
            return;
        }
        if self.level.has_exchange() {
            let _ = self.panes.set_focus(DETAIL);
        } else {
            self.opened = true;
            self.peek = false;
        }
        self.moved = false;
    }

    /// `Esc` in the lens: the ladder back (filter field, opened detail,
    /// peek, detail focus). True if it did something.
    fn back(&mut self) -> bool {
        if self.filtering {
            self.filtering = false;
            self.filter = LineInput::default();
            return true;
        }
        if self.opened {
            self.opened = false;
            let _ = self.panes.set_focus(LIST);
            return true;
        }
        if self.peek {
            self.peek = false;
            let _ = self.panes.set_focus(LIST);
            return true;
        }
        if self.panes.focus() == DETAIL {
            let _ = self.panes.set_focus(LIST);
            return true;
        }
        false
    }

    /// Scrolls the detail by `delta` rows, clamped to its furthest scroll
    /// as last drawn (so scrolling back up after the end moves at once).
    fn scroll_detail(&mut self, delta: i64) {
        let to = add_signed(usize::from(self.detail_scroll), delta);
        let to = u16::try_from(to).unwrap_or(u16::MAX);
        self.detail_scroll = self.detail_max.map_or(to, |max| to.min(max));
    }

    fn scroll_list(&mut self, delta: i64, edge: Option<bool>) {
        match self.view {
            LensTab::Inbox => {
                let n = self.rows.len();
                if n == 0 {
                    return;
                }
                let at = self.sel_index().unwrap_or(0);
                let to = match edge {
                    Some(true) => 0,
                    Some(false) => n - 1,
                    None => clamp_add(at, delta, n),
                };
                self.move_sel(to);
            }
            LensTab::Thread => {
                let ids: Vec<u64> = self.thread_ids().collect();
                if ids.is_empty() {
                    return;
                }
                let at = self
                    .thread_sel
                    .and_then(|s| ids.iter().position(|i| *i == s))
                    .unwrap_or(ids.len());
                let to = match edge {
                    Some(true) => 0,
                    Some(false) => ids.len() - 1,
                    None if self.thread_sel.is_none() && delta < 0 => ids.len() - 1,
                    None => clamp_add(at.min(ids.len() - 1), delta, ids.len()),
                };
                self.thread_sel = ids.get(to).copied();
                self.thread_follow_sel();
            }
            LensTab::Activity => {
                let total = render::activity_rows(self, &crate::theme::Theme::default()).len();
                let max = total.saturating_sub(self.body_rows().saturating_sub(1));
                self.activity_top = match edge {
                    Some(true) => 0,
                    Some(false) => max,
                    None => add_signed(self.activity_top, delta).min(max),
                };
            }
            LensTab::Cage => {
                let total = render::cage_lines(self, self.body.width).len();
                let max = total.saturating_sub(self.body_rows());
                self.cage_top = match edge {
                    Some(true) => 0,
                    Some(false) => max,
                    None => add_signed(self.cage_top, delta).min(max),
                };
            }
            // The memory view's file selection moves with the keys; the
            // wheel and the page keys scroll its text (below).
            LensTab::Memory => {
                let total = render::memory_lines(self, self.body.width).len();
                let max = total.saturating_sub(self.body_rows());
                self.mem_top = match edge {
                    Some(true) => 0,
                    Some(false) => max,
                    None => add_signed(self.mem_top, delta).min(max),
                };
            }
        }
    }

    /// Pages the thread (rows); reaching the bottom follows it again.
    fn page_thread(&mut self, delta: i64, total: usize, height: usize) {
        let max = total.saturating_sub(height);
        let from = self.thread_top.unwrap_or(max);
        let to = add_signed(from, delta).min(max);
        self.thread_top = (to < max).then_some(to);
    }

    /// Rows of the list's body (as last drawn; 10 before the first frame).
    fn body_rows(&self) -> usize {
        match self.body.height {
            0 => PAGE,
            h => usize::from(h),
        }
    }

    /// Keeps the thread's selected row in view.
    fn thread_follow_sel(&mut self) {
        let Some(id) = self.thread_sel else {
            return;
        };
        let Some(at) = self.thread_lines.iter().position(|l| l.handoff == Some(id)) else {
            return;
        };
        let h = self.body_rows();
        let total = self.thread_lines.len();
        let top = render::thread_top(self, total, h);
        let top = if at < top {
            at
        } else if at >= top + h {
            at + 1 - h
        } else {
            top
        };
        let max = total.saturating_sub(h);
        self.thread_top = (top < max).then_some(top);
    }

    fn card_key(&mut self, cmd: Cmd, cx: &mut ToolCx) -> Handled {
        if self.view != LensTab::Inbox {
            return Handled::Yes;
        }
        let Some(card) = self.card.clone() else {
            return Handled::Yes;
        };
        // A card acts only while it is on screen: under 100 cells a key
        // opens the detail first (never approves an unseen request).
        if !self.detail_shown() {
            self.open();
            return Handled::Yes;
        }
        let action = match cmd {
            Cmd::Import => self.press(CardButton::Import),
            Cmd::Copy => self.press(CardButton::Copy),
            Cmd::OpenTransmuter => self.press(CardButton::Transmuter),
            Cmd::Accept => self.press(CardButton::Accept),
            Cmd::Discard => self.discard(),
            Cmd::Delete => self.press(CardButton::Delete),
            // y / n act only on the shown pending request.
            Cmd::ApproveSend if card.pending => {
                let which = if card.kind == HandoffKind::Check {
                    CardButton::Run
                } else {
                    CardButton::Approve
                };
                self.press(which)
            }
            Cmd::DenySend if card.pending => self.press(CardButton::Deny),
            _ => None,
        };
        match action {
            Some(a) => self.guarded(a, cx),
            None => Handled::Yes,
        }
    }

    /// Runs `action` (a press of the shown card) unless the selection moved
    /// onto that card by itself: then the first key, `Enter` or
    /// context-menu row only says so (QA-1820; the window's guard,
    /// [`crate::apprentice::check_first`]).
    fn guarded(&mut self, action: Action, cx: &mut ToolCx) -> Handled {
        let Action::Apprentice(Cmd::Press(id, which)) = action else {
            return Handled::Instead(action);
        };
        // QA-2015: only a card a frame has shown takes a key (a card that
        // took the detail since was not seen yet: the key does nothing).
        if self.seen != Some(id) {
            return Handled::Yes;
        }
        let request = self.card.as_ref().is_some_and(|c| c.pending);
        match crate::apprentice::check_first(&mut self.moved, which, request, true, "selected") {
            Some(warn) => {
                cx.toast(warn, ToastLevel::Warn);
                Handled::Yes
            }
            None => Handled::Instead(action),
        }
    }

    /// `Enter` in the detail: the filled button.
    fn run_filled(&mut self, cx: &mut ToolCx) -> Handled {
        let Some(c) = &self.card else {
            return Handled::Yes;
        };
        let Some(b) = c.filled(self.button).and_then(|i| c.buttons.get(i)) else {
            return Handled::Yes;
        };
        // An Accepted note's default is Delete: after the selection moved
        // by itself, Enter only says so first (QA-1820).
        let action = Action::Apprentice(Cmd::Press(c.id, b.which));
        self.guarded(action, cx)
    }

    fn lens_cmd(&mut self, cmd: Cmd, cx: &mut ToolCx) -> Handled {
        let memory_key = matches!(
            cmd,
            Cmd::MemoryFileAt(_)
                | Cmd::MemoryVersionAt(_)
                | Cmd::MemoryRevert
                | Cmd::MemoryDelete
                | Cmd::MemoryProposal(_)
        );
        if memory_key
            || (self.view == LensTab::Memory
                && matches!(
                    cmd,
                    Cmd::ButtonNext | Cmd::ButtonPrev | Cmd::Delete | Cmd::Open
                ))
        {
            self.set_view(LensTab::Memory);
            return self.memory_cmd(cmd, cx);
        }
        match cmd {
            Cmd::ViewNext | Cmd::ViewPrev => {
                self.set_view(self.view.step(cmd == Cmd::ViewNext));
                if self.view == LensTab::Memory {
                    self.mem_open(cx);
                }
                Handled::Yes
            }
            Cmd::View(t) => {
                self.set_view(t);
                if t == LensTab::Memory {
                    // Files may have changed outside HEXE (an editor).
                    if let Some(e) = cx.engine() {
                        e.apprentice().memory_refresh();
                    }
                    self.mem_open(cx);
                }
                Handled::Yes
            }
            Cmd::Open if self.filtering => {
                self.filtering = false;
                Handled::Yes
            }
            Cmd::Open => match self.view {
                LensTab::Inbox if self.detail_focused() => self.run_filled(cx),
                LensTab::Inbox => {
                    self.open();
                    Handled::Yes
                }
                LensTab::Thread => {
                    if let Some(id) = self.thread_sel {
                        self.jump(id);
                    }
                    Handled::Yes
                }
                _ => Handled::Yes,
            },
            Cmd::Peek => {
                if self.view == LensTab::Inbox {
                    if self.level.has_exchange() {
                        let to = if self.panes.focus() == DETAIL {
                            LIST
                        } else {
                            DETAIL
                        };
                        let _ = self.panes.set_focus(to);
                    } else if !self.opened {
                        self.peek = !self.peek;
                        if !self.peek {
                            let _ = self.panes.set_focus(LIST);
                        }
                    }
                }
                Handled::Yes
            }
            Cmd::Select(id) => {
                if self.view == LensTab::Thread {
                    self.thread_sel = Some(id);
                } else {
                    self.select(id);
                }
                Handled::Yes
            }
            Cmd::OpenHandoff(id) => {
                self.jump(id);
                Handled::Yes
            }
            Cmd::FocusCard(id) => {
                if self.card.as_ref().is_some_and(|c| c.id == id) {
                    let _ = self.panes.set_focus(DETAIL);
                    self.moved = false;
                }
                Handled::Yes
            }
            Cmd::ButtonNext | Cmd::ButtonPrev => {
                if let Some(c) = &self.card {
                    self.button = c.step_button(self.button, cmd == Cmd::ButtonNext);
                    self.moved = false;
                }
                Handled::Yes
            }
            // A click on a button of the shown card: fill it, then the app
            // runs it (a stale target, from a card no longer shown, is
            // dropped).
            Cmd::Press(id, which) => match &self.card {
                Some(c) if c.id == id => {
                    if let Some(i) = c.buttons.iter().position(|b| b.which == which) {
                        if c.buttons.get(i).is_some_and(|b| b.enabled) {
                            self.button = Some(i);
                        }
                    }
                    if self.level.has_exchange() {
                        let _ = self.panes.set_focus(DETAIL);
                    }
                    self.moved = false;
                    Handled::No
                }
                _ => Handled::Yes,
            },
            Cmd::Import
            | Cmd::Copy
            | Cmd::OpenTransmuter
            | Cmd::Accept
            | Cmd::Discard
            | Cmd::Delete
            | Cmd::ApproveSend
            | Cmd::DenySend => self.card_key(cmd, cx),
            // Everything else is the app's (the window, start, halt, …).
            _ => Handled::No,
        }
    }

    // ---- memory view (AP6 §14.5) ------------------------------------------

    /// The proposal shown whole, while it is still open.
    pub(crate) fn shown_proposal(&self) -> Option<&crate::engine::apprentice::ProposalView> {
        let id = self.prop_sel?;
        self.data.snap.memory.proposals.iter().find(|p| p.id == id)
    }

    /// A kept version's hash (for `version 3 (abc123)`).
    fn mem_version_hash(&self, seq: u32) -> String {
        self.data
            .extras
            .memory_file
            .as_deref()
            .and_then(|v| v.versions.iter().find(|x| x.seq == seq))
            .map(|v| v.version.clone())
            .unwrap_or_default()
    }

    /// The selected file's name and version (`None`: current).
    fn mem_target(&self) -> Option<(String, Option<u32>)> {
        let f = self.data.snap.memory.files.get(self.mem_sel)?;
        let seq = self.ver_sel.and_then(|i| {
            self.data
                .extras
                .memory_file
                .as_deref()
                .filter(|v| v.file == f.file)
                .and_then(|v| v.versions.get(i))
                .map(|v| v.seq)
        });
        Some((f.file.clone(), seq))
    }

    /// Asks the engine for the selected file (or version), once per change.
    fn mem_open(&mut self, cx: &mut ToolCx) {
        let Some(target) = self.mem_target() else {
            return;
        };
        // Loaded, or asked already (the answer is on its way).
        if self.mem_asked.as_ref() == Some(&target) {
            return;
        }
        if let Some(e) = cx.engine() {
            e.apprentice().memory_open(target.0.clone(), target.1);
        }
        self.mem_asked = Some(target);
    }

    fn mem_move(&mut self, delta: i64, edge: Option<bool>, cx: &mut ToolCx) {
        self.prop_sel = None;
        let n = self.data.snap.memory.files.len();
        if n == 0 {
            return;
        }
        let to = match edge {
            Some(true) => 0,
            Some(false) => n - 1,
            None => clamp_add(self.mem_sel, delta, n),
        };
        if to != self.mem_sel {
            self.mem_sel = to;
            self.ver_sel = None;
            self.mem_top = 0;
        }
        self.mem_open(cx);
    }

    /// Steps the version (`current` ↔ kept versions, newest first).
    fn mem_version(&mut self, forward: bool, cx: &mut ToolCx) {
        let kept = self
            .data
            .extras
            .memory_file
            .as_deref()
            .map_or(0, |v| v.versions.len());
        self.ver_sel = match (self.ver_sel, forward) {
            (None, true) if kept > 0 => Some(0),
            (None, _) => None,
            (Some(i), true) => Some((i + 1).min(kept.saturating_sub(1))),
            (Some(0), false) => None,
            (Some(i), false) => Some(i - 1),
        };
        self.mem_open(cx);
    }

    fn mem_ask(&mut self, ask: MemAsk, cx: &mut ToolCx) {
        // One sentence per line, so no dialog width cuts one.
        let (title, lines, verb, trigger) = match &ask {
            MemAsk::Revert { file, seq, hash } => (
                "Revert the memory file",
                vec![
                    format!(
                        "Puts {} of {} back.",
                        cards::version_name(Some(*seq), false, hash),
                        cards::safe(file, 64)
                    ),
                    "The current text is kept as a version.".to_owned(),
                ],
                "Revert",
                Cmd::MemoryRevert,
            ),
            MemAsk::Delete(file) => (
                "Delete the memory file",
                vec![
                    format!("Deletes {}.", cards::safe(file, 64)),
                    "Its last version is kept, so it can be reverted.".to_owned(),
                ],
                "Delete",
                Cmd::MemoryDelete,
            ),
        };
        let d = crate::dialog::Dialog::destructive(
            ToolId::Apprentice,
            title,
            lines,
            ("does it", "keeps it"),
            verb,
            Action::Apprentice(trigger),
        );
        self.mem_dialog = Some((d.id, ask));
        cx.request(super::AppRequest::Confirm(Box::new(d)));
    }

    fn memory_cmd(&mut self, cmd: Cmd, cx: &mut ToolCx) -> Handled {
        // A proposal shown whole: Enter opens its card (one Accept path:
        // the card's); the version and delete keys do nothing there; a file
        // key leaves it.
        if self.shown_proposal().is_some() {
            match cmd {
                Cmd::Open => {
                    if let Some(id) = self.prop_sel.take() {
                        self.jump(id);
                    }
                    return Handled::Yes;
                }
                Cmd::ButtonNext | Cmd::ButtonPrev | Cmd::Delete | Cmd::MemoryRevert => {
                    return Handled::Yes;
                }
                _ => self.prop_sel = None,
            }
        }
        match cmd {
            Cmd::MemoryProposal(id) => {
                self.prop_sel = Some(id);
                self.mem_top = 0;
            }
            Cmd::MemoryFileAt(i) => {
                let n = self.data.snap.memory.files.len();
                if usize::from(i) < n && usize::from(i) != self.mem_sel {
                    self.mem_sel = usize::from(i);
                    self.ver_sel = None;
                }
                self.mem_open(cx);
            }
            Cmd::MemoryVersionAt(i) => {
                self.ver_sel = usize::from(i).checked_sub(1);
                self.mem_open(cx);
            }
            Cmd::ButtonNext | Cmd::ButtonPrev => self.mem_version(cmd == Cmd::ButtonNext, cx),
            Cmd::MemoryRevert | Cmd::Open => match self.mem_target() {
                Some((file, Some(seq))) => {
                    let hash = self.mem_version_hash(seq);
                    self.mem_ask(MemAsk::Revert { file, seq, hash }, cx);
                }
                Some(_) if cmd == Cmd::MemoryRevert => {
                    cx.toast("Pick a kept version first", ToastLevel::Info)
                }
                _ => {}
            },
            Cmd::MemoryDelete | Cmd::Delete => {
                if let Some((file, _)) = self.mem_target() {
                    self.mem_ask(MemAsk::Delete(file), cx);
                }
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    /// Opens handoff `id` in the inbox detail (a thread row, a double click).
    fn jump(&mut self, id: u64) {
        if !self.rows.iter().any(|r| r.id == id) {
            return;
        }
        self.set_view(LensTab::Inbox);
        self.select(id);
        self.open();
    }
}

fn clamp_add(at: usize, delta: i64, n: usize) -> usize {
    add_signed(at, delta).min(n.saturating_sub(1))
}

fn add_signed(at: usize, delta: i64) -> usize {
    let d = usize::try_from(delta.unsigned_abs()).unwrap_or(usize::MAX);
    if delta < 0 {
        at.saturating_sub(d)
    } else {
        at.saturating_add(d)
    }
}

/// What the app knows about the Apprentice tab: its title, keymap context,
/// `[layout.apprentice]` key, lens placements and menu rows
/// (`docs/arch/tabs-and-views.md` section 6.3).
pub static DESCRIPTOR: crate::tools::descriptor::TabDescriptor = {
    use crate::action::Action;
    use crate::action::Category;
    use crate::apprentice::ApprenticeCmd;
    use crate::apprentice::LensTab;
    use crate::config::schema::SectionId;
    use crate::keymap::Context;
    use crate::shell::lens::Lens;
    use crate::shell::lens::LensView;
    use crate::tools::descriptor::{Count, LensPlacement, TabDescriptor};
    use std::borrow::Cow;

    const LENS: &[LensPlacement] = &[
        LensPlacement::home(
            Lens::Apprentice,
            Action::Apprentice(ApprenticeCmd::Show),
            Count::ApprenticeNeeds,
        ),
        LensPlacement::view(
            Lens::Apprentice,
            LensView::Inbox,
            "inbox",
            Action::Apprentice(ApprenticeCmd::View(LensTab::Inbox)),
        ),
        LensPlacement::view(
            Lens::Apprentice,
            LensView::Thread,
            "thread",
            Action::Apprentice(ApprenticeCmd::View(LensTab::Thread)),
        ),
        LensPlacement::view(
            Lens::Apprentice,
            LensView::Activity,
            "activity",
            Action::Apprentice(ApprenticeCmd::View(LensTab::Activity)),
        ),
        LensPlacement::view(
            Lens::Apprentice,
            LensView::Cage,
            "cage",
            Action::Apprentice(ApprenticeCmd::View(LensTab::Cage)),
        ),
        LensPlacement::view(
            Lens::Apprentice,
            LensView::Memory,
            "memory",
            Action::Apprentice(ApprenticeCmd::View(LensTab::Memory)),
        ),
    ];
    TabDescriptor {
        title: Cow::Borrowed("Apprentice"),
        keymap_context: Some(Context::ApprenticeInbox),
        layout_key: Cow::Borrowed("apprentice"),
        category: Some(Category::Apprentice),
        settings_section: Some(SectionId::Apprentice),
        lens: Cow::Borrowed(LENS),
        bench: None,
        palette: Cow::Borrowed(&[]),
    }
};

impl ToolView for ApprenticeLens {
    fn id(&self) -> ToolId {
        ToolId::Apprentice
    }

    crate::tools::lens_data_self!();
    crate::tools::lifecycle_self!();
    crate::tools::modal_self!();

    fn panes(&self) -> &PaneSet {
        &self.panes
    }

    fn panes_mut(&mut self) -> &mut PaneSet {
        &mut self.panes
    }

    fn tool_context(&self) -> Option<Context> {
        DESCRIPTOR.keymap_context
    }

    fn tree(&self) -> crate::dispatch::LensTree {
        // ST5: the lens is drawn from its tree.
        tree::lens_tree(self)
    }

    fn pane_chain(&self, pane: usize) -> Vec<Context> {
        if pane == DETAIL && self.detail_shown() {
            return vec![Context::ApprenticeInbox, Context::Apprentice];
        }
        let mut chain = Vec::with_capacity(4);
        if self.filtering {
            chain.push(Context::TextInput);
        }
        chain.extend([Context::ApprenticeInbox, Context::List, Context::Apprentice]);
        chain
    }

    fn focus_chain(&self) -> Vec<Context> {
        let pane = if self.detail_focused() { DETAIL } else { LIST };
        self.pane_chain(pane)
    }

    fn text_field(&mut self) -> Option<crate::ui::roles::field::TextField<'_>> {
        use crate::ui::roles::field::{help, TextField};
        self.filtering
            .then(|| TextField::new(&mut self.filter, help::SEARCH))
    }

    fn focused_title(&self) -> &'static str {
        match self.view {
            LensTab::Inbox if self.detail_focused() => "Handed over",
            LensTab::Inbox => "Inbox",
            LensTab::Thread => "Thread",
            LensTab::Activity => "Activity",
            LensTab::Cage => "Cage",
            LensTab::Memory => "Memory",
        }
    }

    fn focus_at_edge(&self, forward: bool) -> bool {
        if forward {
            !self.detail_shown() || self.detail_focused()
        } else {
            !self.detail_focused()
        }
    }

    fn focus_edge(&mut self, first: bool) {
        let pane = if first || !self.detail_shown() {
            LIST
        } else {
            DETAIL
        };
        let _ = self.panes.set_focus(pane);
    }

    fn focus_next(&mut self) {
        if self.detail_shown() && !self.opened {
            let to = if self.panes.focus() == LIST {
                DETAIL
            } else {
                LIST
            };
            let _ = self.panes.set_focus(to);
        }
    }

    fn focus_prev(&mut self) {
        self.focus_next();
    }

    fn focus_pane(&mut self, pane: usize) -> bool {
        let pane = if pane == DETAIL && !self.detail_shown() {
            LIST
        } else {
            pane
        };
        self.panes.set_focus(pane)
    }

    fn on_layout(&mut self, hits: &crate::hit::HitMap, index: TabId) -> bool {
        let body = hits.notes_for(index).find_map(|(slot, n)| match n {
            crate::hit::LayoutNote::Area(r) if slot == render::BODY_SLOT => Some(r),
            _ => None,
        });
        if let Some(b) = body {
            self.body = b;
        }
        // Under NARROW cells the status line's left drops `local` (the
        // tier stays): the primary action, `halt` and the tail need it.
        let list_w = hits.notes_for(index).find_map(|(slot, n)| match n {
            crate::hit::LayoutNote::Area(r) if slot == crate::shell::levels::LINE_SLOT => {
                Some(r.width)
            }
            _ => None,
        });
        let renarrow = list_w.is_some_and(|w| {
            let narrow = !self.level.has_exchange() && w < render::NARROW;
            let changed = narrow != self.narrow;
            self.narrow = narrow;
            changed
        });
        self.detail_max = hits.notes_for(index).find_map(|(slot, n)| match n {
            crate::hit::LayoutNote::Area(r) if slot == render::DETAIL_MAX_SLOT => Some(r.height),
            _ => None,
        });
        if let Some(max) = self.detail_max {
            self.detail_scroll = self.detail_scroll.min(max);
        }
        // QA-2015: the card this frame showed (its detail was drawn).
        self.seen = self
            .card
            .as_ref()
            .filter(|_| self.detail_max.is_some() && self.detail_shown())
            .map(|c| c.id);
        if std::mem::take(&mut self.relayout) || renarrow {
            return true;
        }
        // The thread wraps at the width it is drawn at.
        if self.view == LensTab::Thread && self.body.width > 0 && self.body.width != self.thread_w {
            self.thread_w = self.body.width;
            self.thread_lines = render::thread_lines(&self.thread, self.thread_w);
            self.thread_follow_sel();
            return true;
        }
        false
    }

    fn hints(&self) -> &'static [Hint] {
        if self.filtering {
            return H_FILTERING;
        }
        match self.view {
            // Nothing to open in an empty thread: only the view hint.
            LensTab::Thread if self.thread_ids().next().is_none() => return H_CAGE,
            LensTab::Thread => return H_THREAD,
            LensTab::Activity => return H_ACTIVITY,
            LensTab::Cage => return H_CAGE,
            LensTab::Memory if self.shown_proposal().is_some() => return H_MEMORY_PROPOSAL,
            LensTab::Memory if self.ver_sel.is_some() => return H_MEMORY_VERSION,
            LensTab::Memory => return H_MEMORY,
            LensTab::Inbox => {}
        }
        let Some(card) = &self.card else {
            return H_EMPTY;
        };
        if self.detail_focused() {
            let filled = card
                .filled(self.button)
                .and_then(|i| card.buttons.get(i))
                .map(|b| b.which);
            return match filled {
                Some(CardButton::Import) => D_IMPORT,
                Some(CardButton::Copy) => D_COPY,
                Some(CardButton::Transmuter) => D_TRANSMUTER,
                Some(CardButton::Accept) => D_ACCEPT,
                Some(CardButton::Discard) => D_DISCARD,
                Some(CardButton::Delete) => D_DELETE,
                Some(CardButton::Deny) => D_DENY,
                Some(CardButton::Approve) => D_APPROVE,
                Some(CardButton::Run) => D_RUN,
                Some(CardButton::Dismiss) => D_DISMISS,
                Some(CardButton::View) => D_VIEW,
                Some(CardButton::ViewRequest) => D_VIEW_REQUEST,
                Some(CardButton::Reveal) => D_REVEAL,
                Some(CardButton::OpenTask) => D_OPEN_TASK,
                Some(CardButton::OpenCast) => D_OPEN_CAST,
                None => H_BACK,
            };
        }
        let state = self.data.handoff(card.id).map(|h| h.state);
        match (card.kind, state) {
            (_, Some(HandoffState::Pending)) if card.kind == HandoffKind::Check => H_CHECK,
            (_, Some(HandoffState::Pending)) => H_SEND,
            (HandoffKind::Recipe, Some(HandoffState::New)) => H_RECIPE,
            (HandoffKind::Recipe, Some(HandoffState::Imported)) => H_IMPORTED,
            (HandoffKind::Cast, Some(HandoffState::New | HandoffState::Opened)) => H_CAST,
            (HandoffKind::Note, Some(HandoffState::Quarantined)) => H_NOTE,
            (HandoffKind::Refusal, Some(HandoffState::Refused)) => H_REFUSAL,
            _ => H_DONE,
        }
    }

    fn context_menu(&self, _at: &crate::menu::MenuTarget) -> Option<crate::menu::Menu> {
        use crate::menu::{Entry, Item, Menu};
        if self.view != LensTab::Inbox {
            return None;
        }
        let card = self.card.as_ref()?;
        let has = |b: CardButton| card.button(b).is_some_and(|x| x.enabled);
        let entries = vec![
            Entry::Item(Item::new(Action::Apprentice(Cmd::Open))),
            Entry::Separator,
            Entry::Item(
                Item::new(Action::Apprentice(Cmd::Import))
                    .enabled_if(has(CardButton::Import), "not a new recipe"),
            ),
            Entry::Item(
                Item::new(Action::Apprentice(Cmd::Copy))
                    .enabled_if(has(CardButton::Copy), "not a recipe"),
            ),
            Entry::Item(
                Item::new(Action::Apprentice(Cmd::OpenTransmuter)).enabled_if(
                    has(CardButton::Transmuter),
                    "a step is not a Transmuter step",
                ),
            ),
            Entry::Item(
                Item::new(Action::Apprentice(Cmd::Discard))
                    .enabled_if(self.discard().is_some(), "nothing to discard"),
            ),
            Entry::Item(
                Item::new(Action::Apprentice(Cmd::Delete))
                    .enabled_if(has(CardButton::Delete), "deny the request first"),
            ),
        ];
        Some(Menu::new(entries))
    }

    fn point_at(&mut self, at: &crate::action::MouseAt, _cx: &mut ToolCx) {
        if let Some(HitTarget::Row {
            pane: LIST, row, ..
        }) = &at.target
        {
            if self.view == LensTab::Inbox {
                self.select(*row);
            }
        }
    }

    fn scroll_pane(&mut self, pane: usize, delta: i32, wheel: &Action, _cx: &mut ToolCx) {
        let d = i64::from(delta);
        if pane == DETAIL && self.detail_shown() {
            self.scroll_detail(d);
            return;
        }
        // A3: the inbox shows the rows that end at its selection, so its
        // scroll bar moves the selection.
        if let (LensTab::Inbox, Some((to, view))) =
            (self.view, crate::ui::kit::scrollbar::asked(wheel))
        {
            let at = self.sel_index().unwrap_or(0);
            let to = crate::ui::kit::scrollbar::select_for(at, to, view, self.rows.len());
            self.move_sel(to);
            return;
        }
        match self.view {
            LensTab::Thread => {
                let total = self.thread_lines.len();
                let h = self.body_rows();
                self.page_thread(d, total, h);
            }
            _ => self.scroll_list(d, None),
        }
    }

    fn handle(&mut self, action: &Action, cx: &mut ToolCx) -> Handled {
        // The activity filter field takes typing first.
        if self.filtering {
            match action {
                Action::Apprentice(Cmd::Open) | Action::Confirm => {
                    self.filtering = false;
                    return Handled::Yes;
                }
                Action::Cancel => {
                    self.back();
                    return Handled::Yes;
                }
                Action::Key(_) | Action::Paste(_) | Action::SelectAll => {
                    if self.filter.handle(action) != InputOutcome::Ignored {
                        self.activity_top = 0;
                    }
                    return Handled::Yes;
                }
                _ => {}
            }
        }
        match action {
            Action::Apprentice(cmd) => self.lens_cmd(*cmd, cx),
            Action::Confirm if self.detail_focused() => self.run_filled(cx),
            Action::Confirm => self.lens_cmd(Cmd::Open, cx),
            // A proposal shown whole: Esc goes back to the files.
            Action::Cancel if self.view == LensTab::Memory && self.prop_sel.is_some() => {
                self.prop_sel = None;
                self.mem_top = 0;
                Handled::Yes
            }
            Action::Cancel => {
                if self.back() {
                    Handled::Yes
                } else {
                    Handled::No
                }
            }
            Action::Search if self.view == LensTab::Activity => {
                self.filtering = true;
                Handled::Yes
            }
            Action::FocusNext | Action::FocusPrev if self.detail_shown() && !self.opened => {
                self.focus_next();
                Handled::Yes
            }
            Action::ScrollUp | Action::ScrollDown | Action::PageUp | Action::PageDown
                if self.detail_focused() =>
            {
                let d: i64 = match action {
                    Action::ScrollUp => -1,
                    Action::ScrollDown => 1,
                    Action::PageUp => -(PAGE as i64),
                    _ => PAGE as i64,
                };
                self.scroll_detail(d);
                Handled::Yes
            }
            Action::ScrollUp | Action::ScrollDown | Action::ScrollTop | Action::ScrollBottom
                if self.view == LensTab::Memory =>
            {
                match action {
                    Action::ScrollUp => self.mem_move(-1, None, cx),
                    Action::ScrollDown => self.mem_move(1, None, cx),
                    Action::ScrollTop => self.mem_move(0, Some(true), cx),
                    _ => self.mem_move(0, Some(false), cx),
                }
                Handled::Yes
            }
            Action::ScrollUp => {
                self.scroll_list(-1, None);
                Handled::Yes
            }
            Action::ScrollDown => {
                self.scroll_list(1, None);
                Handled::Yes
            }
            Action::PageUp | Action::PageDown => {
                let d = if *action == Action::PageUp {
                    -(PAGE as i64)
                } else {
                    PAGE as i64
                };
                if self.view == LensTab::Thread {
                    let total = self.thread_lines.len();
                    let h = self.body_rows();
                    self.page_thread(d, total, h);
                } else {
                    self.scroll_list(d, None);
                }
                Handled::Yes
            }
            Action::ScrollTop => {
                self.scroll_list(0, Some(true));
                Handled::Yes
            }
            Action::ScrollBottom => {
                self.scroll_list(0, Some(false));
                Handled::Yes
            }
            Action::Click(at) => match &at.target {
                Some(HitTarget::Row {
                    pane: LIST, row, ..
                }) => {
                    let _ = self.panes.set_focus(LIST);
                    self.lens_cmd(Cmd::Select(*row), cx)
                }
                Some(HitTarget::Pane { pane, .. }) => {
                    let _ = self.focus_pane(*pane);
                    Handled::Yes
                }
                _ => Handled::No,
            },
            Action::DoubleClick(at) => match &at.target {
                Some(HitTarget::Row {
                    pane: LIST, row, ..
                }) => self.lens_cmd(Cmd::OpenHandoff(*row), cx),
                _ => Handled::No,
            },
            _ => Handled::No,
        }
    }

    fn render(
        &self,
        index: TabId,
        area: ratatui::layout::Rect,
        frame: &mut ratatui::Frame,
        hits: &mut crate::hit::HitMap,
        cx: &crate::tools::RenderCx,
    ) {
        render::render(self, index, area, frame, hits, cx);
    }

    fn receive(&mut self, request: &super::AppRequest, _cx: &mut ToolCx) -> bool {
        match request {
            super::AppRequest::ApprenticeLens(data) => {
                self.set_data(data.clone());
                true
            }
            _ => false,
        }
    }

    #[cfg(test)]
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    #[cfg(test)]
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }
}

impl crate::tools::Modal for ApprenticeLens {
    fn on_dialog(&mut self, id: crate::dialog::DialogId, confirmed: bool, cx: &mut ToolCx) {
        let Some((asked, ask)) = self.mem_dialog.take() else {
            return;
        };
        if asked != id || !confirmed {
            return;
        }
        let Some(e) = cx.engine() else {
            return;
        };
        // Operator-only engine methods (the facade has no path to them).
        match ask {
            MemAsk::Revert { file, seq, .. } => e.apprentice().memory_revert(file, seq),
            MemAsk::Delete(file) => e.apprentice().memory_delete(file),
        }
    }
}

impl crate::tools::Lifecycle for ApprenticeLens {
    fn on_show(&mut self, cx: &mut ToolCx) {
        self.shown = true;
        // A request shown again starts on its default button (Deny).
        self.button = None;
        self.moved = false;
        self.now_ms = unix_now();
        self.tick_due = Some(cx.now() + TICK);
        if self.view == LensTab::Memory {
            self.mem_open(cx);
        }
    }

    fn on_hide(&mut self, _cx: &mut ToolCx) {
        self.shown = false;
        self.filtering = false;
        self.tick_due = None;
    }

    fn deadline(&self) -> Option<Instant> {
        self.tick_due.filter(|_| self.shown)
    }

    fn on_tick(&mut self, now: Instant, _cx: &mut ToolCx) {
        self.now_ms = unix_now();
        self.tick_due = Some(now + TICK);
    }
}

impl crate::tools::LensData for ApprenticeLens {
    fn set_level(&mut self, level: Level) {
        if self.level == level {
            return;
        }
        // Crossing under 100 with the detail focused opens it; crossing up
        // keeps the focus on it (the U5 ladder).
        let detail = self.detail_focused();
        self.level = level;
        self.relayout = true;
        if level.has_exchange() {
            if self.opened {
                self.opened = false;
                let _ = self.panes.set_focus(DETAIL);
            }
        } else if detail {
            self.opened = true;
        }
    }

    fn strip_row(&self) -> bool {
        // The lens draws the detail's header on the context line's row.
        true
    }

    fn menu_count(&self) -> Option<u64> {
        u64::try_from(self.data.snap.needs_me).ok()
    }

    fn context_line<'a>(
        &'a self,
        cx: &crate::tools::RenderCx,
    ) -> crate::shell::context_line::ContextLine<'a> {
        render::context_line(self, cx)
    }
}

/// Now, in Unix milliseconds (the lens's ages). Tests pin it per thread.
pub fn unix_now() -> u64 {
    #[cfg(test)]
    if let Some(ms) = tests::NOW.with(std::cell::Cell::get) {
        return ms;
    }
    model::unix_ms(SystemTime::now())
}
