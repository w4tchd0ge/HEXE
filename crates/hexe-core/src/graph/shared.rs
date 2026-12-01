//! The engine's one [`World`] per project, shared between its single writer
//! (the world task) and the graph readers (design 5.7), with what the world
//! currently covers of each store ([`Coverage`], design 5.9).
//!
//! Locking rules, enforced by this type's API:
//!
//! - every method takes the lock for one synchronous section and releases
//!   it before returning, so no lock is ever held across an `.await`;
//! - [`SharedWorld::apply`], [`SharedWorld::cover`] and
//!   [`SharedWorld::reset`] are the only writers, and only the world task
//!   calls them;
//! - readers go through [`SharedWorld::read`], copy what they need out and
//!   then do their store queries without the lock.
//!
//! **What changed, for the UI (EG5).** Every write folds its change log
//! into one [`ComponentMask`] kept beside the world, and
//! [`SharedWorld::take_touched`] hands it out with the world's
//! [version](SharedWorld::version) — which, unlike [`World::version`], keeps
//! growing across a [reset](SharedWorld::reset) — so the world task can send
//! one coalescing graph-changed notice without any per-entity list.
//!
//! A [`Coverage`] part is only ever set after the world has been checked to
//! mirror the store exactly, which is what lets a reader call the world's
//! counts exact ([`super::view::WorldGraph::building`]).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, PoisonError, RwLock};

use super::derive::CredRef;
use super::mask::ComponentMask;
use super::world::{ChangeLog, Commands, World};

/// How much of the traffic store the world has folded in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HistoryCover {
    /// The lowest history id the newest-first pass has reached (`None`
    /// before its first page). Rows below it are not in the world yet.
    pub low: Option<i64>,
    /// The highest history id folded in.
    pub high: Option<i64>,
    /// True once the pass reached the oldest row: every stored row is in
    /// the world, and new ones arrive through the insert observer.
    pub complete: bool,
}

/// What the world mirrors of each store. `None` or `false` means "not yet,
/// or not exactly": a reader must then ask the store.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Coverage {
    /// The asset store's [`crate::assets::AssetStore::generation`] the
    /// world's hosts and services mirror exactly.
    pub assets: Option<u64>,
    /// The findings store's
    /// [`crate::findings::FindingsStore::generation`] the world's findings
    /// mirror exactly.
    pub findings: Option<u64>,
    /// The credential references the world's credentials mirror exactly.
    pub creds: Option<Vec<CredRef>>,
    /// The traffic part.
    pub history: HistoryCover,
    /// The saved part (EG3): tags, notes, plugin data.
    pub overlay: OverlayCover,
}

/// Whether the saved overlay ([`super::overlay`]) is part of the world.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum OverlayCover {
    /// Not read yet (or this world has no overlay at all).
    #[default]
    NotLoaded,
    /// The stored rows were read: the ones whose entity exists are in the
    /// world, the rest attach when it appears.
    Loaded(OverlayLoad),
    /// The overlay cannot be used (the reason is for the log and the UI):
    /// nothing was read and nothing is written. The rest of the graph works.
    Unavailable(String),
}

impl OverlayCover {
    /// True when the stored rows were read.
    pub fn is_loaded(&self) -> bool {
        matches!(self, Self::Loaded(_))
    }
}

/// What a loaded overlay holds.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OverlayLoad {
    /// Component rows this build reads.
    pub components: u64,
    /// Plugin relation rows.
    pub relations: u64,
    /// Rows kept untouched because this build does not understand them (an
    /// unknown component, a newer version, unreadable JSON or key).
    pub kept: u64,
    /// True when a cap stopped the read: the file holds more rows, which are
    /// not in the world this session.
    pub truncated: bool,
    /// Set when a write failed after its retries: changes since then are in
    /// memory only (degraded).
    pub write_error: Option<String>,
    /// The kept rows of the built-in typed components (tags, note) by
    /// `(entity key text, component)`: a write that would land on one is
    /// skipped (5.14), so an edit of it is refused up front (EG5b,
    /// QA-EG5b-1).
    pub kept_rows: Arc<KeptRows>,
}

/// Why a stored row of a known component is kept untouched (5.14: a
/// frozen row). A write that would land on it is skipped, so an edit of
/// it is refused with this reason (EG5b, QA-EG5b-1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeptWhy {
    /// The row's version is newer than this build writes.
    Newer,
    /// The row is not a value this build can read (invalid JSON, a value
    /// that is not text or is too large to read, a version that is not a
    /// number).
    Unreadable,
}

impl KeptWhy {
    /// The short reason (a disabled menu row, a card row's note).
    pub fn short(self) -> &'static str {
        match self {
            Self::Newer => "saved by a newer HEXE",
            Self::Unreadable => "saved data unreadable",
        }
    }

    /// The whole reason (a toast, a dialog's refusal).
    pub fn long(self) -> &'static str {
        match self {
            Self::Newer => "saved by a newer HEXE · not changed",
            Self::Unreadable => "saved data unreadable · not changed",
        }
    }
}

/// Kept rows of typed components: `(entity key text as stored,
/// component name)` → why.
pub type KeptRows = BTreeMap<(String, String), KeptWhy>;

#[derive(Default)]
struct State {
    world: World,
    coverage: Coverage,
    /// What changed since the last [`SharedWorld::take_touched`].
    touched: ComponentMask,
    /// Added to the world's own version, so the shared version never goes
    /// back when the world is reset.
    base: u64,
}

impl State {
    /// The shared version: monotone across resets.
    fn version(&self) -> u64 {
        self.base.saturating_add(self.world.version())
    }
}

/// One project's world behind its lock. Share it in an `Arc`.
#[derive(Default)]
pub struct SharedWorld {
    state: RwLock<State>,
    /// How many times the world was thrown away and rebuilt.
    resets: AtomicU64,
}

impl std::fmt::Debug for SharedWorld {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.read(|world, coverage| {
            f.debug_struct("SharedWorld")
                .field("world", world)
                .field("coverage", coverage)
                .finish_non_exhaustive()
        })
    }
}

impl SharedWorld {
    /// An empty world that covers nothing.
    pub fn new() -> Self {
        Self::default()
    }

    /// Runs `f` over the world and its coverage under the read lock. Keep
    /// `f` short and in memory: copy the answer out, query stores after.
    pub fn read<R>(&self, f: impl FnOnce(&World, &Coverage) -> R) -> R {
        // A poisoned lock only means a reader's closure panicked: the world
        // is changed by `World::apply` alone, which contains its failures.
        let state = self.state.read().unwrap_or_else(PoisonError::into_inner);
        f(&state.world, &state.coverage)
    }

    /// A copy of the coverage.
    pub fn coverage(&self) -> Coverage {
        self.read(|_, coverage| coverage.clone())
    }

    /// Applies `commands` (the world task only).
    pub fn apply(&self, commands: Commands) -> ChangeLog {
        let mut state = self.state.write().unwrap_or_else(PoisonError::into_inner);
        let log = state.world.apply(commands);
        state.touched.note_log(&log);
        log
    }

    /// Runs `f` on the world under one write lock (the world task only): an
    /// apply and what must follow it (the overlay attaching saved rows to
    /// the entities that apply created, EG3) are seen by readers as one
    /// change, never half done.
    ///
    /// `f` does not say what it changed, so a version that moved counts as
    /// a change of everything; [`Self::with_world_noting`] is the precise
    /// form.
    pub fn with_world<R>(&self, f: impl FnOnce(&mut World) -> R) -> R {
        self.with_world_noting(|world, _| f(world))
    }

    /// [`Self::with_world`], where `f` folds the change logs of its applies
    /// into the given mask. Should the version move with nothing noted, the
    /// change counts as one of everything (never an unannounced change).
    pub fn with_world_noting<R>(&self, f: impl FnOnce(&mut World, &mut ComponentMask) -> R) -> R {
        let mut state = self.state.write().unwrap_or_else(PoisonError::into_inner);
        let State { world, touched, .. } = &mut *state;
        let before = world.version();
        let mut noted = ComponentMask::new();
        let out = f(world, &mut noted);
        if world.version() != before && noted.is_empty() {
            noted = ComponentMask::everything();
        }
        touched.union(&noted);
        out
    }

    /// The world's version, growing with every change and across resets
    /// (a reset moves it past every version the old world had).
    pub fn version(&self) -> u64 {
        self.read_state(State::version)
    }

    /// What changed since the last call, with the version after it; `None`
    /// when nothing did (the world task only, for the graph-changed
    /// notice).
    pub fn take_touched(&self) -> Option<(u64, ComponentMask)> {
        let mut state = self.state.write().unwrap_or_else(PoisonError::into_inner);
        if state.touched.is_empty() {
            return None;
        }
        let touched = std::mem::take(&mut state.touched);
        Some((state.version(), touched))
    }

    /// Runs `f` on the whole state under the read lock.
    fn read_state<R>(&self, f: impl FnOnce(&State) -> R) -> R {
        let state = self.state.read().unwrap_or_else(PoisonError::into_inner);
        f(&state)
    }

    /// Edits the coverage, with the world at hand to check it against (the
    /// world task only).
    pub fn cover(&self, f: impl FnOnce(&World, &mut Coverage)) {
        let mut state = self.state.write().unwrap_or_else(PoisonError::into_inner);
        let State {
            world, coverage, ..
        } = &mut *state;
        f(world, coverage);
    }

    /// [`Self::cover`] for a change the views show (EG5b: a kept row found
    /// late): the shared version moves on and `touched` is noted, so the
    /// next graph-changed notice makes the views that depend on it re-ask.
    pub fn cover_announcing(&self, touched: &ComponentMask, f: impl FnOnce(&World, &mut Coverage)) {
        let mut state = self.state.write().unwrap_or_else(PoisonError::into_inner);
        let State {
            world,
            coverage,
            touched: noted,
            base,
            ..
        } = &mut *state;
        f(world, coverage);
        *base = base.saturating_add(1);
        noted.union(touched);
    }

    /// Throws the world away: an empty world that covers nothing (the world
    /// task only, before it rebuilds from the stores).
    pub fn reset(&self) {
        let mut state = self.state.write().unwrap_or_else(PoisonError::into_inner);
        // Past every version the old world had, so a reader that compares
        // versions sees the rebuild as a change.
        let base = state.version().saturating_add(1);
        *state = State {
            touched: ComponentMask::everything(),
            base,
            ..State::default()
        };
        self.resets.fetch_add(1, Ordering::Relaxed);
    }

    /// How many times the world was reset.
    pub fn resets(&self) -> u64 {
        self.resets.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::world::components::Note;
    use crate::graph::world::{Component, HostKey};

    fn noted_host(name: &str) -> Commands {
        let mut commands = Commands::new();
        let host = commands.host(HostKey::parse(name).unwrap());
        commands.set(host, Note::new("n"));
        commands
    }

    #[test]
    fn writes_are_folded_into_one_mask_taken_once() {
        let shared = SharedWorld::new();
        assert_eq!(shared.take_touched(), None, "nothing changed yet");
        shared.apply(noted_host("a.example"));
        shared.apply(noted_host("b.example"));
        let (version, mask) = shared.take_touched().unwrap();
        assert_eq!(version, shared.version());
        assert!(mask.has_component(Note::NAME) && mask.has_entities());
        assert!(!mask.is_everything());
        assert_eq!(shared.take_touched(), None, "taken");
        // A batch that changes nothing leaves nothing to take.
        shared.apply(Commands::new());
        assert_eq!(shared.take_touched(), None);
    }

    #[test]
    fn with_world_noting_is_precise_and_with_world_is_conservative() {
        let shared = SharedWorld::new();
        shared.with_world_noting(|world, mask| {
            let log = world.apply(noted_host("a.example"));
            mask.note_log(&log);
        });
        let (_, mask) = shared.take_touched().unwrap();
        assert!(!mask.is_everything() && mask.has_component(Note::NAME));
        shared.with_world(|world| world.apply(noted_host("b.example")));
        let (_, mask) = shared.take_touched().unwrap();
        assert!(mask.is_everything(), "an unnoted change is a change of all");
        shared.with_world(|_| ());
        assert_eq!(shared.take_touched(), None, "no version move, nothing");
    }

    #[test]
    fn the_version_grows_across_a_reset() {
        let shared = SharedWorld::new();
        shared.apply(noted_host("a.example"));
        let before = shared.version();
        let _ = shared.take_touched();
        shared.reset();
        assert!(shared.version() > before);
        let (version, mask) = shared.take_touched().unwrap();
        assert!(mask.is_everything());
        assert_eq!(version, shared.version());
        shared.apply(noted_host("a.example"));
        assert!(shared.version() > version);
    }
}
