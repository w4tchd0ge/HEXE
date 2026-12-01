//! Drives plugin graph systems (EG6, design §6): one bounded queue of
//! coalesced changes per system, a run that is timed and contained, and the
//! strikes that disable a plugin that misbehaves.
//!
//! The world's owner calls [`GraphDriver::offer`] with each settled change
//! log (on the world task; with no graph system registered that is one
//! atomic read). The log is queued, as a shared `Arc`, for every system
//! whose [`GraphInterest`](super::graph::GraphInterest) it touches. A
//! runner (one task per system in the engine; [`GraphDriver::step`] in a
//! test) takes a system's queue with [`GraphDriver::take`] and runs it with
//! [`GraphDriver::run`], **off the world task**: the changes are spelled by
//! key under one short read lock, the system then reads through a
//! [`GraphCx`] that takes the lock per call, and its writes come back as a
//! [`Submission`]. The runner hands [`Submission::plan`] to the world
//! task's command inlet, which validates it ([`validate`]) against the
//! world as it then is and applies it as an ordinary batch.
//!
//! Bounds, so ingest and the built-in systems never wait on a plugin:
//!
//! - a queue holds at most [`QUEUE_LOGS`] logs or [`QUEUE_CHANGES`]
//!   changes; past either it is emptied and the system gets one
//!   [`ChangeKind::Resync`] instead of the backlog (also after the world was
//!   rebuilt, and as its first run);
//! - a run hands over at most [`MAX_CHANGES_PER_RUN`] changes (past it: a
//!   resync);
//! - a run over [`NATIVE_RUN_BUDGET`], a panic, or a batch with a refused
//!   operation is a **strike**; [`CUTS_PER_STRIKE`] cascade cuts within
//!   [`CUT_WINDOW`] are one too, whatever came to rest in between
//!   ([`PluginRegistry::graph_cut`]); [`STRIKES_TO_DISABLE`]
//!   strikes disable the plugin through the ordinary fault path;
//! - a chain of plugin batches each reacting to the last is cut at
//!   [`MAX_PLUGIN_DEPTH`].

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use crate::contain::contained;
use crate::graph::world::{ChangeLog, Commands, World};
use crate::graph::SharedWorld;

use super::graph::{
    validate, GraphCx, GraphOps, PluginChange, MAX_CHANGES_PER_RUN, MAX_PLUGIN_DEPTH,
    NATIVE_RUN_BUDGET,
};
#[cfg(doc)]
use super::graph::{ChangeKind, CUTS_PER_STRIKE, CUT_WINDOW, STRIKES_TO_DISABLE};
use super::registry::GraphSystemEntry;
use super::PluginRegistry;

/// Most change logs one system's queue holds before it becomes a resync.
pub const QUEUE_LOGS: usize = 64;
/// Most changes one system's queue holds before it becomes a resync.
pub const QUEUE_CHANGES: usize = 65_536;

/// Where a batch of commands came from: a plugin, `depth` batches deep in a
/// chain of reactions (0: it reacted to something no plugin did).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphOrigin {
    /// The plugin.
    pub plugin: String,
    /// How deep in a chain of plugin reactions.
    pub depth: u32,
}

/// One system's waiting changes.
#[derive(Default)]
struct Queue {
    logs: Vec<Arc<ChangeLog>>,
    changes: usize,
    resync: bool,
    /// The deepest origin among the queued logs.
    depth: u32,
    /// The world's reset count when the oldest queued log was made.
    resets: Option<u64>,
}

/// What [`GraphDriver::take`] hands a runner.
#[derive(Debug)]
pub struct Batch {
    /// The system's slot.
    pub slot: u64,
    logs: Vec<Arc<ChangeLog>>,
    resync: bool,
    depth: u32,
    resets: Option<u64>,
}

/// The commands one system run asked for, to be validated and applied on
/// the world task.
#[derive(Debug)]
pub struct Submission {
    /// The plugin.
    pub plugin: String,
    /// The depth of the chain this run continues.
    pub depth: u32,
    ops: GraphOps,
}

impl Submission {
    /// Where the commands come from (for the world task to report the
    /// resulting change log under).
    pub fn origin(&self) -> GraphOrigin {
        GraphOrigin {
            plugin: self.plugin.clone(),
            depth: self.depth,
        }
    }

    /// The operations.
    pub fn ops(&self) -> &GraphOps {
        &self.ops
    }

    /// The world task's half: checks the operations against what the
    /// plugin declared and the world as it is when the plan runs, records
    /// what was refused, and returns the commands to apply. A batch with a
    /// refused operation is a strike.
    pub fn plan(self, registry: PluginRegistry) -> impl FnOnce(&World) -> Commands + Send {
        move |world| {
            let declared = registry.graph_declared(&self.plugin);
            if declared.components.is_empty() && declared.relations.is_empty() {
                // Unloaded or disabled since the run: nothing of it lands.
                return Commands::new();
            }
            let checked = validate(&declared, self.ops, world);
            let applied = checked.commands.len() as u64;
            registry.graph_note(&self.plugin, |s| {
                s.refused += checked.refused as u64;
                s.missing += checked.missing as u64;
                s.applied += applied;
            });
            if checked.refused > 0 {
                let why = checked
                    .violations
                    .first()
                    .map_or_else(|| "refused".to_owned(), ToString::to_string);
                registry.graph_strike(&self.plugin, &format!("{} refused: {why}", checked.refused));
            }
            checked.commands
        }
    }
}

/// The queues of every plugin graph system (see the module doc).
pub struct GraphDriver {
    registry: PluginRegistry,
    queues: Mutex<HashMap<u64, Queue>>,
}

impl std::fmt::Debug for GraphDriver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GraphDriver").finish_non_exhaustive()
    }
}

impl GraphDriver {
    /// A driver over `registry`'s graph systems.
    pub fn new(registry: PluginRegistry) -> Self {
        Self {
            registry,
            queues: Mutex::new(HashMap::new()),
        }
    }

    /// The registry.
    pub fn registry(&self) -> &PluginRegistry {
        &self.registry
    }

    fn queues(&self) -> std::sync::MutexGuard<'_, HashMap<u64, Queue>> {
        // Nothing runs under this lock but queue edits.
        self.queues.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Makes the queues match the registered systems: a new system starts
    /// with a resync (it has seen nothing yet), a gone one is forgotten.
    /// Returns the slots that have work now.
    pub fn sync_slots(&self) -> Vec<u64> {
        let systems = self.registry.graph_systems();
        let mut queues = self.queues();
        queues.retain(|slot, _| systems.iter().any(|s| s.slot == *slot));
        let mut ready = Vec::new();
        for system in &systems {
            let queue = queues.entry(system.slot).or_insert_with(|| Queue {
                resync: true,
                ..Queue::default()
            });
            if queue.resync || !queue.logs.is_empty() {
                ready.push(system.slot);
            }
        }
        ready
    }

    /// Queues `log` (what one settled batch changed) for every system that
    /// asked for something in it, and returns the slots whose queue was
    /// empty before (their runner needs waking). `resets` is the world's
    /// reset count; `origin` says which plugin's batch this was (and `cut`
    /// whether the scheduler cut the cascade that followed it). Called on
    /// the world task: bounded by the log's length.
    pub fn offer(
        &self,
        log: &ChangeLog,
        resets: u64,
        origin: Option<&GraphOrigin>,
        cut: bool,
    ) -> Vec<u64> {
        if self.registry.graph_system_count() == 0 {
            return Vec::new();
        }
        let systems = self.registry.graph_systems();
        if let Some(origin) = origin {
            // A batch of this plugin's ends its chain here unless the
            // cascade was cut or the plugin reacts to what it changed.
            let rests = !cut
                && !systems.iter().any(|s| {
                    s.plugin == origin.plugin && log.changes().iter().any(|c| s.interest.wants(c))
                });
            if cut {
                self.registry.graph_cut(&origin.plugin, true);
            } else if rests {
                self.registry.graph_cut(&origin.plugin, false);
            }
        }
        if log.is_quiet() {
            return Vec::new();
        }
        let depth = origin.map_or(0, |o| o.depth.saturating_add(1));
        let mut shared: Option<Arc<ChangeLog>> = None;
        let mut woken = Vec::new();
        let mut queues = self.queues();
        for system in &systems {
            let matching = log
                .changes()
                .iter()
                .filter(|c| system.interest.wants(c))
                .count();
            if matching == 0 {
                continue;
            }
            let queue = queues.entry(system.slot).or_insert_with(|| Queue {
                resync: true,
                ..Queue::default()
            });
            let was_empty = queue.logs.is_empty() && !queue.resync;
            queue.depth = queue.depth.max(depth);
            if queue.resync {
                // A resync is pending: the log adds nothing to it.
            } else if queue.logs.len() >= QUEUE_LOGS
                || queue.changes.saturating_add(matching) > QUEUE_CHANGES
            {
                queue.logs.clear();
                queue.changes = 0;
                queue.resync = true;
            } else {
                let log = shared.get_or_insert_with(|| Arc::new(log.clone()));
                queue.logs.push(Arc::clone(log));
                queue.changes += matching;
                queue.resets.get_or_insert(resets);
            }
            if was_empty {
                woken.push(system.slot);
            }
        }
        woken
    }

    /// The world was thrown away: every system gets a resync (the ids in
    /// its queued logs name nothing any more).
    pub fn resync_all(&self) -> Vec<u64> {
        let mut queues = self.queues();
        for queue in queues.values_mut() {
            *queue = Queue {
                resync: true,
                ..Queue::default()
            };
        }
        queues.keys().copied().collect()
    }

    /// Marks `slot` for a resync (its commands could not be submitted).
    pub fn mark_resync(&self, slot: u64) {
        if let Some(queue) = self.queues().get_mut(&slot) {
            queue.logs.clear();
            queue.changes = 0;
            queue.resync = true;
        }
    }

    /// Takes what is waiting for `slot`, if anything.
    pub fn take(&self, slot: u64) -> Option<Batch> {
        let mut queues = self.queues();
        let queue = queues.get_mut(&slot)?;
        if queue.logs.is_empty() && !queue.resync {
            return None;
        }
        let taken = std::mem::take(queue);
        Some(Batch {
            slot,
            logs: taken.logs,
            resync: taken.resync,
            depth: taken.depth,
            resets: taken.resets,
        })
    }

    /// The slots that have something waiting.
    pub fn ready(&self) -> Vec<u64> {
        self.queues()
            .iter()
            .filter(|(_, q)| q.resync || !q.logs.is_empty())
            .map(|(slot, _)| *slot)
            .collect()
    }

    /// Runs the system of `batch` (blocking: call it off the world task and
    /// off any async worker). `None` when it is gone or disabled, when the
    /// chain was cut, when the run cost a strike, or when it asked for
    /// nothing.
    pub fn run(&self, batch: Batch, world: &Arc<SharedWorld>) -> Option<Submission> {
        let system = self.registry.graph_system(batch.slot)?;
        if batch.depth >= MAX_PLUGIN_DEPTH {
            // Plugins kept answering each other (or this one itself): the
            // chain stops here.
            tracing::warn!(
                plugin = %system.plugin,
                depth = batch.depth,
                "entity graph: plugin changes kept causing changes; chain cut"
            );
            self.registry.graph_cut(&system.plugin, true);
            return None;
        }
        let changes = changes_of(&system, &batch, world);
        let resync = changes
            .first()
            .is_some_and(|c| c.kind == super::graph::ChangeKind::Resync);
        self.registry.graph_note(&system.plugin, |s| {
            s.runs += 1;
            if resync {
                s.resyncs += 1;
            }
        });
        let mut ops = GraphOps::new();
        let start = Instant::now();
        let cx = GraphCx::shared(world, &system.plugin);
        let ran = contained(|| system.system.run(&cx, &changes, &mut ops));
        let took = start.elapsed();
        match ran {
            Err(msg) => {
                self.registry
                    .graph_strike(&system.plugin, &format!("system panicked: {msg}"));
                return None;
            }
            Ok(()) if took > NATIVE_RUN_BUDGET => {
                self.registry.graph_strike(
                    &system.plugin,
                    &format!("system ran {} ms (over budget)", took.as_millis()),
                );
                return None;
            }
            Ok(()) => {}
        }
        if ops.is_empty() {
            return None;
        }
        Some(Submission {
            plugin: system.plugin,
            depth: batch.depth,
            ops,
        })
    }

    /// Every system with work, run once, synchronously: what a test (or a
    /// host without a runtime of its own) uses in place of the engine's
    /// per-system tasks.
    pub fn step(&self, world: &Arc<SharedWorld>) -> Vec<Submission> {
        let mut ready = self.ready();
        ready.sort_unstable();
        ready
            .into_iter()
            .filter_map(|slot| self.take(slot))
            .filter_map(|batch| self.run(batch, world))
            .collect()
    }
}

/// The changes of `batch` that `system` asked for, spelled by key under one
/// read lock; one resync when the batch is one, when the world was rebuilt
/// since the logs were made, or when there are more than a run takes.
fn changes_of(
    system: &GraphSystemEntry,
    batch: &Batch,
    world: &Arc<SharedWorld>,
) -> Vec<PluginChange> {
    let stale = batch.resets.is_some_and(|r| r != world.resets());
    if batch.resync || stale {
        return vec![PluginChange::resync()];
    }
    let joined = if batch.logs.len() == 1 {
        batch
            .logs
            .first()
            .map(|l| (**l).clone())
            .unwrap_or_default()
    } else {
        ChangeLog::join(batch.logs.iter().map(|l| (**l).clone()).collect())
    };
    let wanted: Vec<_> = joined
        .changes()
        .iter()
        .filter(|c| system.interest.wants(c))
        .collect();
    if wanted.len() > MAX_CHANGES_PER_RUN {
        return vec![PluginChange::resync()];
    }
    world.read(|w, _| wanted.iter().map(|c| PluginChange::of(w, c)).collect())
}

#[cfg(test)]
#[path = "graph_driver_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "graph_cut_tests.rs"]
mod cut_tests;
