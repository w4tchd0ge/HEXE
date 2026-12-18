//! Live refresh for views that show entity-graph data (EG5; spec
//! `docs/ux/entity-graph.md` P6, design 5.6 "To the TUI").
//!
//! The engine sends one coalescing
//! [`EngineNotice::GraphChanged`](crate::engine::EngineNotice::GraphChanged)
//! after the world changed. This module turns it into refreshes that never
//! move anything under the user's cursor. Pure state and functions: no I/O,
//! no rendering, no clock of its own (every call takes `now`), so a view
//! stays a pure function of its state and is testable without an engine.
//!
//! **How a view adopts it.**
//!
//! 1. Hold a [`RefreshGate`] with the [`ComponentMask`] its current content
//!    depends on (change it with [`RefreshGate::set_deps`] when the view
//!    shows something else). On a graph-changed notice call
//!    [`RefreshGate::on_notice`]; when it says so, re-ask the view's query
//!    off the UI thread exactly as it does today.
//! 2. Hold a [`LiveList`] of the rows it shows (any type with a stable
//!    [`LiveRow::key`]: the entity ref or the key text). The first answer of
//!    a view (opening it, selecting another node) goes in with
//!    [`LiveList::reset`]; an answer to a live re-ask goes in with
//!    [`LiveList::offer`], which only parks it.
//! 3. From the view's tick, call [`LiveList::tick`] with the current
//!    [`Gesture`] (mouse button down, drag, wheel burst, text entry, dialog
//!    or menu open, text being selected — the view passes what it knows; this
//!    module reads no global state). It applies the parked answer at most
//!    twice a second and never during a gesture; the last parked answer is
//!    always applied once the gesture ends. [`LiveList::next_due`] says when
//!    to tick again.
//! 4. Draw from [`LiveList::rows`], [`LiveList::selected`],
//!    [`LiveList::scroll`], [`LiveList::is_new`] (the `+` marker),
//!    [`LiveList::badge`] (`N new ↓`/`↑`) and [`RefreshGate::hint_visible`]
//!    (`↻ reading history`). Tell the list its viewport height with
//!    [`LiveList::set_viewport`] when it draws, and call
//!    [`LiveList::acknowledge`] on the user's next key or click.
//! 5. A press records the row under it with [`LiveList::press`]; the click
//!    acts on [`LiveList::release`]'s key, never on whatever row an update
//!    moved under the pointer in between.
//!
//! The merge ([`merge`]) keeps every surviving row where it was, drops rows
//! that went away and places new ones by the new answer's order relative to
//! the survivors (their sorted place), or at the end ([`Placement`]).

use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::time::{Duration, Instant};

use hexe_core::graph::ComponentMask;

use crate::engine::EngineNotice;

/// The shortest time between two applied refreshes of one list (P6 rule 5:
/// at most two a second).
pub const APPLY_GAP: Duration = Duration::from_millis(500);
/// How long the `↻ reading history` hint waits before it shows (P6 rule 8:
/// no flicker for small projects).
pub const HINT_DELAY: Duration = Duration::from_millis(400);
/// How long a wheel burst holds updates after its last notch (P6 rule 4).
pub const WHEEL_HOLD: Duration = Duration::from_millis(300);
/// How long a new row keeps its `+` marker without a key or click (P6
/// rule 6).
pub const NEW_MARK_FOR: Duration = Duration::from_secs(8);

/// The graph-changed notice's fields, borrowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GraphNotice<'a> {
    /// The world's version after the changes.
    pub version: u64,
    /// What changed since the last notice.
    pub touched: &'a ComponentMask,
    /// True while the background build is under way.
    pub building: bool,
}

impl<'a> GraphNotice<'a> {
    /// The fields of a graph-changed notice; `None` for any other notice.
    pub fn of(notice: &'a EngineNotice) -> Option<Self> {
        match notice {
            EngineNotice::GraphChanged {
                version,
                touched,
                building,
            } => Some(Self {
                version: *version,
                touched,
                building: *building,
            }),
            _ => None,
        }
    }
}

/// Decides when a view re-asks its query, and the `↻ reading history`
/// hint.
#[derive(Debug, Clone, Default)]
pub struct RefreshGate {
    /// What the view's content depends on.
    deps: ComponentMask,
    /// The newest version a notice carried (`None` before the first).
    version: Option<u64>,
    /// Whether the last notice said the build is under way.
    building: bool,
    /// Since when the build has been under way, as notices tell it.
    building_since: Option<Instant>,
}

impl RefreshGate {
    /// A gate for a view whose content depends on `deps`.
    pub fn new(deps: ComponentMask) -> Self {
        Self {
            deps,
            ..Self::default()
        }
    }

    /// The view now shows something that depends on `deps`.
    // Kept for views whose dependencies change (the Graph view and the
    // card depend on everything today); only the tests use it.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn set_deps(&mut self, deps: ComponentMask) {
        self.deps = deps;
    }

    /// What the view depends on.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn deps(&self) -> &ComponentMask {
        &self.deps
    }

    /// True when `notice` calls for a re-ask: its version moved past the
    /// last one seen and what it touched meets the view's dependencies, or
    /// the build just ended (counts shown with `+` settle).
    pub fn should_refresh(&self, notice: GraphNotice<'_>) -> bool {
        let moved = self.version.is_none_or(|seen| notice.version > seen);
        let ended = self.building && !notice.building;
        (moved && notice.touched.intersects(&self.deps)) || ended
    }

    /// Takes `notice` in at `now`; true when the view should re-ask its
    /// query ([`Self::should_refresh`]).
    pub fn on_notice(&mut self, notice: GraphNotice<'_>, now: Instant) -> bool {
        let refresh = self.should_refresh(notice);
        if self.version.is_none_or(|seen| notice.version > seen) {
            self.version = Some(notice.version);
        }
        if notice.building {
            self.building_since.get_or_insert(now);
        } else {
            self.building_since = None;
        }
        self.building = notice.building;
        refresh
    }

    // QA-2773 (ST0.c): the Graph view, the live list's one user, is gone; the
    // list and its tests stay for the next live view.
    #[allow(dead_code)]
    /// True while the build is under way.
    pub fn building(&self) -> bool {
        self.building
    }

    /// True when `↻ reading history` shows: the build has been under way
    /// for [`HINT_DELAY`] at `now`.
    pub fn hint_visible(&self, now: Instant) -> bool {
        self.building_since
            .is_some_and(|since| now.saturating_duration_since(since) >= HINT_DELAY)
    }

    /// When the hint is due to appear (a tick then draws it); `None` when
    /// it shows already or no build is under way.
    pub fn hint_due(&self, now: Instant) -> Option<Instant> {
        let at = self.building_since? + HINT_DELAY;
        (at > now).then_some(at)
    }
}

/// What the user is in the middle of, as the view knows it. Any of these
/// holds updates (P6 rule 4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Gesture {
    /// A mouse button is down.
    pub button_down: bool,
    /// A drag is under way.
    pub dragging: bool,
    /// A wheel burst is under way ([`WheelBurst::active`]).
    pub wheel: bool,
    /// Text is being entered (a filter, a prompt).
    pub text_entry: bool,
    /// A dialog is open.
    pub dialog: bool,
    /// A menu is open (it keeps its own reply).
    pub menu: bool,
    /// The view's text is being selected.
    pub selecting: bool,
}

impl Gesture {
    /// No gesture at all.
    pub const IDLE: Self = Self {
        button_down: false,
        dragging: false,
        wheel: false,
        text_entry: false,
        dialog: false,
        menu: false,
        selecting: false,
    };

    /// True when updates are held.
    pub fn holds(&self) -> bool {
        self.button_down
            || self.dragging
            || self.wheel
            || self.text_entry
            || self.dialog
            || self.menu
            || self.selecting
    }
}

/// Tells a wheel burst from single notches: active for [`WHEEL_HOLD`] after
/// the last notch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WheelBurst {
    last: Option<Instant>,
}

impl WheelBurst {
    /// A wheel notch at `now`.
    pub fn note(&mut self, now: Instant) {
        self.last = Some(now);
    }

    /// True while the burst holds updates at `now`.
    pub fn active(&self, now: Instant) -> bool {
        self.last
            .is_some_and(|last| now.saturating_duration_since(last) < WHEEL_HOLD)
    }

    // QA-2773 (ST0.c): the Graph view, the live list's one user, is gone; the
    // list and its tests stay for the next live view.
    #[allow(dead_code)]
    /// When the burst ends; `None` when it has.
    pub fn ends(&self, now: Instant) -> Option<Instant> {
        let at = self.last? + WHEEL_HOLD;
        (at > now).then_some(at)
    }
}

/// A row a live list shows, with a key that names the same entity in every
/// answer.
pub trait LiveRow {
    /// The stable key (an entity ref, the key text).
    type Key: Clone + Eq + Hash;

    /// This row's key.
    fn key(&self) -> Self::Key;
}

/// Where a merge puts rows that are new.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Placement {
    /// Their place in the new answer relative to the surviving rows (the
    /// sorted place, P6 rule 2).
    #[default]
    Sorted,
    /// After every surviving row, in the new answer's order (no view
    /// asks for it yet; the tests do).
    #[cfg_attr(not(test), allow(dead_code))]
    Append,
}

/// The result of [`merge`]: the rows and which of them are new.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merged<R> {
    /// The rows, survivors in their old order.
    pub rows: Vec<R>,
    /// Per row: true when it was not in the old list.
    pub new: Vec<bool>,
}

/// Merges `new_rows` into a list that showed `old` (keys, in order):
/// surviving rows keep their order (each takes its new value), rows that
/// are gone are dropped, new rows are placed by `placement`. The keys of
/// `new_rows` are expected to be distinct; a repeated key keeps its first
/// row.
pub fn merge<R: LiveRow>(old: &[R::Key], new_rows: Vec<R>, placement: Placement) -> Merged<R> {
    let old_set: HashSet<&R::Key> = old.iter().collect();
    // Each surviving row's value, and the new rows that follow it.
    let mut survivors: HashMap<R::Key, R> = HashMap::new();
    let mut after: HashMap<R::Key, Vec<R>> = HashMap::new();
    let mut front: Vec<R> = Vec::new();
    let mut tail: Vec<R> = Vec::new();
    let mut seen: HashSet<R::Key> = HashSet::new();
    let mut anchor: Option<R::Key> = None;
    for row in new_rows {
        let key = row.key();
        if !seen.insert(key.clone()) {
            continue;
        }
        if old_set.contains(&key) {
            survivors.insert(key.clone(), row);
            anchor = Some(key);
            continue;
        }
        match (placement, &anchor) {
            (Placement::Append, _) => tail.push(row),
            (Placement::Sorted, None) => front.push(row),
            (Placement::Sorted, Some(at)) => after.entry(at.clone()).or_default().push(row),
        }
    }
    let mut rows = Vec::with_capacity(seen.len());
    let mut new = Vec::with_capacity(seen.len());
    new.extend(std::iter::repeat_n(true, front.len()));
    rows.extend(front);
    for key in old {
        let Some(row) = survivors.remove(key) else {
            continue;
        };
        rows.push(row);
        new.push(false);
        if let Some(following) = after.remove(key) {
            new.extend(std::iter::repeat_n(true, following.len()));
            rows.extend(following);
        }
    }
    new.extend(std::iter::repeat_n(true, tail.len()));
    rows.extend(tail);
    Merged { rows, new }
}

// QA-2773 (ST0.c): the Graph view, the live list's one user, is gone; the
// list and its tests stay for the next live view.
#[allow(dead_code)]
/// What an applied refresh did to the selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectionChange<K> {
    /// Nothing selected, or the selected row is still there.
    Kept,
    /// The selected row went away; the selection fell to the nearest
    /// surviving row above it, else below (`None`: the list is empty).
    Fell {
        /// The row that went away.
        from: K,
        /// Where the selection is now.
        to: Option<K>,
    },
}

// QA-2773 (ST0.c): the Graph view, the live list's one user, is gone; the
// list and its tests stay for the next live view.
#[allow(dead_code)]
/// What [`LiveList::tick`] applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied<K> {
    /// The selection after the refresh.
    pub selection: SelectionChange<K>,
    /// Rows that were new in this refresh.
    pub added: usize,
    /// Rows that went away.
    pub removed: usize,
}

/// The `N new` badge: unseen new rows outside the viewport.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Badge {
    /// Above the viewport (`N new ↑`).
    pub above: usize,
    /// Below it (`N new ↓`).
    pub below: usize,
}

impl Badge {
    /// True when the badge shows nothing.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_empty(&self) -> bool {
        self.above == 0 && self.below == 0
    }
}

/// One row as the list keeps it.
#[derive(Debug, Clone)]
#[allow(dead_code)] // QA-2773: see [`LiveList`].
struct Entry<R> {
    row: R,
    /// When it appeared, while it carries its `+` marker.
    marked: Option<Instant>,
    /// True until it has been inside the viewport (the badge counts it).
    unseen: bool,
}

// QA-2773 (ST0.c): the Graph view, the live list's one user, is gone; the
// list and its tests stay for the next live view.
#[allow(dead_code)]
/// A list a view shows live: rows, selection, scroll, new-row marks, the
/// badge, the held answer and the press capture.
#[derive(Debug, Clone)]
pub struct LiveList<R: LiveRow> {
    entries: Vec<Entry<R>>,
    selected: Option<usize>,
    scroll: usize,
    viewport: usize,
    placement: Placement,
    /// The newest answer not applied yet (latest wins).
    pending: Option<Vec<R>>,
    /// When the last refresh was applied.
    applied_at: Option<Instant>,
    /// The key of the row under the last press (the press capture: the
    /// Graph view and the card keep rule 3 with their own stable row ids
    /// instead, so only the tests use it today).
    #[cfg_attr(not(test), allow(dead_code))]
    pressed: Option<R::Key>,
}

impl<R: LiveRow> Default for LiveList<R> {
    fn default() -> Self {
        Self::new(Placement::Sorted)
    }
}

// QA-2773 (ST0.c): the Graph view, the live list's one user, is gone; the
// list and its tests stay for the next live view.
#[allow(dead_code)]
impl<R: LiveRow> LiveList<R> {
    /// An empty list placing new rows by `placement`.
    pub fn new(placement: Placement) -> Self {
        Self {
            entries: Vec::new(),
            selected: None,
            scroll: 0,
            viewport: 1,
            placement,
            pending: None,
            applied_at: None,
            pressed: None,
        }
    }

    /// Replaces the content outright (a view's first answer, or a re-ask the
    /// user made by selecting something else): no merge, no marks, the
    /// selection on the first row (none when empty), scrolled to the top.
    /// A parked live answer is dropped: it was for the old content.
    pub fn reset(&mut self, rows: Vec<R>) {
        self.entries = rows
            .into_iter()
            .map(|row| Entry {
                row,
                marked: None,
                unseen: false,
            })
            .collect();
        self.selected = (!self.entries.is_empty()).then_some(0);
        self.scroll = 0;
        self.pending = None;
    }

    /// Parks the answer to a live re-ask; [`Self::tick`] applies it. A newer
    /// answer replaces an older parked one (latest wins: only the newest
    /// is ever applied).
    pub fn offer(&mut self, rows: Vec<R>) {
        self.pending = Some(rows);
    }

    /// True when an answer waits to be applied.
    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Applies the parked answer when allowed at `now`: no gesture, and at
    /// least [`APPLY_GAP`] since the last applied refresh. Also drops `+`
    /// marks older than [`NEW_MARK_FOR`].
    pub fn tick(&mut self, gesture: Gesture, now: Instant) -> Option<Applied<R::Key>> {
        self.expire_marks(now);
        if self.pending.is_none() || gesture.holds() {
            return None;
        }
        if self
            .applied_at
            .is_some_and(|at| now.saturating_duration_since(at) < APPLY_GAP)
        {
            return None;
        }
        let rows = self.pending.take()?;
        self.applied_at = Some(now);
        Some(self.apply(rows, now))
    }

    /// When [`Self::tick`] next has something to do (an answer whose gap
    /// ends, a mark that expires); `None` when nothing waits. A held answer
    /// is applied by the first tick after the gesture ends: the view ticks
    /// when its input changes anyway.
    pub fn next_due(&self, now: Instant) -> Option<Instant> {
        let apply = self
            .pending
            .as_ref()
            .map(|_| self.applied_at.map_or(now, |at| (at + APPLY_GAP).max(now)));
        let mark = self
            .entries
            .iter()
            .filter_map(|e| e.marked)
            .min()
            .map(|at| at + NEW_MARK_FOR);
        match (apply, mark) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Merges `rows` in, keeping the selected row (else the top row) at the
    /// same screen row.
    fn apply(&mut self, rows: Vec<R>, now: Instant) -> Applied<R::Key> {
        let old_keys: Vec<R::Key> = self.entries.iter().map(|e| e.row.key()).collect();
        let old_marks: HashMap<R::Key, (Option<Instant>, bool)> = self
            .entries
            .iter()
            .map(|e| (e.row.key(), (e.marked, e.unseen)))
            .collect();
        // The row the view is anchored on, and where it sat on screen.
        let anchor_at = self.selected.unwrap_or(self.scroll);
        let anchor = old_keys.get(anchor_at).cloned();
        let offset = anchor_at.saturating_sub(self.scroll);
        let selected_key = self.selected.and_then(|i| old_keys.get(i).cloned());

        let merged = merge::<R>(&old_keys, rows, self.placement);
        let added = merged.new.iter().filter(|n| **n).count();
        let removed = old_keys
            .len()
            .saturating_sub(merged.rows.len().saturating_sub(added));
        self.entries = merged
            .rows
            .into_iter()
            .zip(merged.new)
            .map(|(row, new)| {
                let (marked, unseen) = if new {
                    (Some(now), true)
                } else {
                    old_marks.get(&row.key()).copied().unwrap_or((None, false))
                };
                Entry {
                    row,
                    marked,
                    unseen,
                }
            })
            .collect();

        let index: HashMap<R::Key, usize> = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| (e.row.key(), i))
            .collect();
        // Where an old row now is, or the nearest survivor above, then below.
        let land = |at: usize| -> Option<usize> {
            let above = old_keys
                .get(..at)
                .unwrap_or(&[])
                .iter()
                .rev()
                .find_map(|k| index.get(k).copied());
            let below = old_keys
                .get(at..)
                .unwrap_or(&[])
                .iter()
                .find_map(|k| index.get(k).copied());
            above.or(below).or((!self.entries.is_empty()).then_some(0))
        };
        let mut selection = SelectionChange::Kept;
        if let Some(key) = selected_key {
            match index.get(&key) {
                Some(&i) => self.selected = Some(i),
                None => {
                    let to = self.selected.and_then(&land);
                    self.selected = to;
                    selection = SelectionChange::Fell {
                        from: key,
                        to: to.and_then(|i| self.entries.get(i)).map(|e| e.row.key()),
                    };
                }
            }
        } else if self.entries.is_empty() {
            self.selected = None;
        }
        // Keep the anchor at the same screen row.
        let anchor_now = match anchor.as_ref().and_then(|k| index.get(k)) {
            Some(&i) => Some(i),
            None => self.selected.or_else(|| land(anchor_at)),
        };
        if let Some(i) = anchor_now {
            self.scroll = i.saturating_sub(offset);
        }
        self.clamp_scroll();
        self.see_viewport();
        // The press capture stays: a click acts on the row it pressed.
        Applied {
            selection,
            added,
            removed,
        }
    }

    /// Keeps the scroll inside the rows and the selection inside the
    /// viewport.
    fn clamp_scroll(&mut self) {
        let last = self.entries.len().saturating_sub(1);
        self.scroll = self.scroll.min(last);
        if let Some(sel) = self.selected {
            if sel < self.scroll {
                self.scroll = sel;
            } else if sel >= self.scroll + self.viewport {
                self.scroll = sel + 1 - self.viewport;
            }
        }
    }

    /// Rows inside the viewport are seen (the badge stops counting them).
    fn see_viewport(&mut self) {
        let end = self.scroll.saturating_add(self.viewport);
        for entry in self.entries.iter_mut().take(end).skip(self.scroll) {
            entry.unseen = false;
        }
    }

    /// Drops `+` marks older than [`NEW_MARK_FOR`].
    fn expire_marks(&mut self, now: Instant) {
        for entry in &mut self.entries {
            if entry
                .marked
                .is_some_and(|at| now.saturating_duration_since(at) >= NEW_MARK_FOR)
            {
                entry.marked = None;
            }
        }
    }

    /// The rows, in display order.
    pub fn rows(&self) -> impl ExactSizeIterator<Item = &R> + '_ {
        self.entries.iter().map(|e| &e.row)
    }

    /// The row at `index`.
    pub fn row(&self, index: usize) -> Option<&R> {
        self.entries.get(index).map(|e| &e.row)
    }

    /// How many rows.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when there are no rows.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Where the row named `key` is.
    pub fn index_of(&self, key: &R::Key) -> Option<usize> {
        self.entries.iter().position(|e| &e.row.key() == key)
    }

    /// True when the row at `index` carries the `+` marker.
    pub fn is_new(&self, index: usize) -> bool {
        self.entries.get(index).is_some_and(|e| e.marked.is_some())
    }

    /// The selected row's index.
    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// The selected row's key.
    pub fn selected_key(&self) -> Option<R::Key> {
        self.selected
            .and_then(|i| self.entries.get(i))
            .map(|e| e.row.key())
    }

    /// Selects the row at `index` (clamped), scrolling it into view.
    pub fn select(&mut self, index: usize) {
        if self.entries.is_empty() {
            self.selected = None;
            return;
        }
        self.selected = Some(index.min(self.entries.len() - 1));
        self.clamp_scroll();
        self.see_viewport();
    }

    /// The first row in the viewport.
    pub fn scroll(&self) -> usize {
        self.scroll
    }

    /// Scrolls so `top` is the first row (the selection does not move:
    /// wheel scrolling never moves it).
    pub fn scroll_to(&mut self, top: usize) {
        self.scroll = top.min(self.entries.len().saturating_sub(1));
        self.see_viewport();
    }

    /// The view drew `height` rows of this list.
    pub fn set_viewport(&mut self, height: usize) {
        self.viewport = height.max(1);
        self.see_viewport();
    }

    /// The `N new ↓`/`↑` badge (no allocation: one pass over the rows).
    pub fn badge(&self) -> Badge {
        let end = self.scroll.saturating_add(self.viewport);
        let mut badge = Badge::default();
        for (i, entry) in self.entries.iter().enumerate() {
            if !entry.unseen {
                continue;
            }
            if i < self.scroll {
                badge.above += 1;
            } else if i >= end {
                badge.below += 1;
            }
        }
        badge
    }

    /// The badge was activated: scrolls to the first unseen new row (the
    /// selection does not move) and clears the badge.
    pub fn show_new(&mut self) {
        if let Some(first) = self.entries.iter().position(|e| e.unseen) {
            self.scroll_to(first);
        }
        for entry in &mut self.entries {
            entry.unseen = false;
        }
    }

    /// The user pressed a key or clicked: the `+` marks are cleared.
    pub fn acknowledge(&mut self) {
        for entry in &mut self.entries {
            entry.marked = None;
        }
    }

    /// A press on the row at `index` of the last drawn frame: its key is
    /// what the click acts on, whatever an update does before the release.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn press(&mut self, index: usize) -> Option<R::Key> {
        self.pressed = self.entries.get(index).map(|e| e.row.key());
        self.pressed.clone()
    }

    /// The key recorded by the last [`Self::press`], if any.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn pressed(&self) -> Option<&R::Key> {
        self.pressed.as_ref()
    }

    /// The release: the pressed row's key and where that row is now
    /// (`None` index when it went away). Clears the capture.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn release(&mut self) -> Option<(R::Key, Option<usize>)> {
        let key = self.pressed.take()?;
        let at = self.index_of(&key);
        Some((key, at))
    }
}

#[cfg(test)]
#[path = "live_tests.rs"]
mod tests;
