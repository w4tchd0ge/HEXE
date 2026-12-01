//! The plugins' entity-graph systems (EG6, design `docs/arch/entity-graph-ecs.md`
//! §6): the tasks that run them, never the world task.
//!
//! The world task hands every settled change log to [`Runtime::tap`], which
//! queues it (as one shared `Arc`) for each plugin system that asked for
//! something in it ([`GraphDriver::offer`]) and wakes that system's own
//! task. With no plugin graph system registered the tap is one atomic
//! read, so ingest and the built-in systems pay nothing.
//!
//! Each system has a worker task: it takes its queue, runs the system on a
//! thread of its own (never tokio's blocking pool, which the stores need;
//! the system reads the world through short read-lock sections; a native
//! system is timed, a Rhai one is interrupted by its budget) and hands the commands to the world task's inlet
//! ([`Submitter`]), where they are validated against the world as it then
//! is. A slow system delays only its own queue; an overflowing queue
//! becomes one resync. Strikes and the disable that follows go through the
//! registry's ordinary fault path; the supervisor then refreshes the
//! Extensions tab as the hook dispatcher does.
//!
//! **A native system that never returns** cannot be stopped: its thread
//! stays until hexe exits. So at most [`MAX_RUNS_IN_FLIGHT`] runs are out
//! at once across all plugins (hung ones included: past that, plugin
//! systems wait, nothing else does), a system's next run never starts
//! before its last returned, and a run still out after [`HUNG_AFTER`]
//! disables its plugin at once ([`PluginRegistry::graph_hung`]).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex, PoisonError};
use std::time::Duration;

use hexe_core::actions::replay::CancellationToken;
use hexe_core::graph::SharedWorld;
use hexe_core::plugin::{GraphDriver, GraphWake, PluginRegistry};
use tokio::sync::{oneshot, Notify, Semaphore};

use super::world::{SettledTap, Submitter};
use super::Inner;

/// How long a runner waits before it tries again when the world task's
/// inlet is full.
const INLET_FULL_WAIT: Duration = Duration::from_millis(50);

/// Most plugin system runs out at once, across all plugins (each pins a
/// thread of its own while it runs; a hung one pins it for good).
pub(super) const MAX_RUNS_IN_FLIGHT: usize = 16;

/// A run still out after this long is hung: its plugin is disabled (the
/// budget is 250 ms; this is far past any honest overrun).
pub(super) const HUNG_AFTER: Duration = Duration::from_secs(60);

/// Called when a plugin was disabled by its strikes (refreshes the
/// Extensions tab).
type OnFault = Arc<dyn Fn() + Send + Sync>;

/// The plugin graph systems' runner (see the module doc).
pub(super) struct Runtime {
    registry: PluginRegistry,
    driver: Arc<GraphDriver>,
    shared: Arc<SharedWorld>,
    submitter: Submitter,
    /// Wakes the supervisor (systems registered or gone, a fault).
    wake: Arc<Notify>,
    /// The wake-up of each system's worker, by slot.
    workers: Arc<StdMutex<HashMap<u64, Arc<Notify>>>>,
    stop: CancellationToken,
    /// A plugin was disabled since the supervisor last looked.
    faulted: AtomicBool,
    /// One permit per run out ([`MAX_RUNS_IN_FLIGHT`]); a run's thread
    /// holds it until the run returns.
    runs: Arc<Semaphore>,
    /// When a run counts as hung ([`HUNG_AFTER`]; shorter in tests).
    hung_after: StdMutex<Duration>,
}

impl Runtime {
    /// Starts the supervisor over the engine's plugin registry. The world
    /// task attaches [`Self::tap`].
    pub(super) fn start(
        inner: &Arc<Inner>,
        shared: Arc<SharedWorld>,
        submitter: Submitter,
    ) -> Arc<Self> {
        let registry = inner.plugins.registry();
        let runtime = Arc::new(Self {
            driver: Arc::new(GraphDriver::new(registry.clone())),
            registry,
            shared,
            submitter,
            wake: Arc::default(),
            workers: Arc::default(),
            stop: CancellationToken::new(),
            faulted: AtomicBool::new(false),
            runs: Arc::new(Semaphore::new(MAX_RUNS_IN_FLIGHT)),
            hung_after: StdMutex::new(HUNG_AFTER),
        });
        let weak = Arc::downgrade(&runtime);
        runtime
            .registry
            .set_graph_waker(Some(Arc::new(move |why: GraphWake| {
                if let Some(runtime) = weak.upgrade() {
                    if why == GraphWake::Faulted {
                        runtime.faulted.store(true, Ordering::Release);
                    }
                    runtime.wake.notify_one();
                }
            })));
        let on_fault = inner.plugins.fault_notifier(inner.ui.clone());
        tokio::spawn(supervise(Arc::clone(&runtime), on_fault));
        runtime
    }

    /// The registry the systems come from.
    pub(super) fn registry(&self) -> &PluginRegistry {
        &self.registry
    }

    /// What the world task calls with every settled change log.
    pub(super) fn tap(&self) -> SettledTap {
        let driver = Arc::clone(&self.driver);
        let shared = Arc::clone(&self.shared);
        let workers = Arc::clone(&self.workers);
        let wake = Arc::clone(&self.wake);
        Arc::new(move |log, origin, cut| {
            if driver.registry().graph_system_count() == 0 {
                return;
            }
            let woken = driver.offer(log, shared.resets(), origin, cut);
            if woken.is_empty() {
                return;
            }
            let workers = workers.lock().unwrap_or_else(PoisonError::into_inner);
            for slot in woken {
                match workers.get(&slot) {
                    Some(worker) => worker.notify_one(),
                    // Registered after the supervisor last looked.
                    None => wake.notify_one(),
                }
            }
        })
    }

    /// How long a run may be out before it counts as hung.
    fn hung_after(&self) -> Duration {
        *self
            .hung_after
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Sets [`Self::hung_after`] (tests).
    #[cfg(test)]
    pub(super) fn set_hung_after(&self, after: Duration) {
        *self
            .hung_after
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = after;
    }

    /// Runs out at the moment (tests).
    #[cfg(test)]
    pub(super) fn runs_out(&self) -> usize {
        MAX_RUNS_IN_FLIGHT - self.runs.available_permits()
    }

    /// Stops every worker (shutdown). A system still running on its
    /// blocking thread finishes there; its commands are never applied.
    pub(super) fn stop(&self) {
        self.stop.cancel();
        self.registry.set_graph_waker(None);
    }
}

/// Keeps one worker per enabled system and refreshes the Extensions tab
/// after a strike disabled a plugin.
async fn supervise(runtime: Arc<Runtime>, on_fault: OnFault) {
    // Systems registered before the runtime started get their first run.
    runtime.wake.notify_one();
    loop {
        tokio::select! {
            () = runtime.stop.cancelled() => return,
            () = runtime.wake.notified() => {}
        }
        if runtime.faulted.swap(false, Ordering::AcqRel) {
            on_fault();
        }
        let ready = runtime.driver.sync_slots();
        let systems = runtime.registry.graph_systems();
        let mut workers = runtime
            .workers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for (slot, worker) in workers.iter() {
            if !systems.iter().any(|s| s.slot == *slot) {
                // It looks, finds its system gone (or disabled) and ends,
                // taking itself out of the map. It is not removed here: a
                // worker whose run is still out (a slow or hung system)
                // stays in the map, so re-enabling the plugin never starts
                // a second worker, and a second run, for the same slot.
                worker.notify_one();
            }
        }
        for system in &systems {
            workers.entry(system.slot).or_insert_with(|| {
                let wake = Arc::new(Notify::new());
                tokio::spawn(work(Arc::clone(&runtime), system.slot, Arc::clone(&wake)));
                wake
            });
        }
        for slot in ready {
            if let Some(worker) = workers.get(&slot) {
                worker.notify_one();
            }
        }
    }
}

/// One system's worker: runs it whenever its queue has something.
async fn work(runtime: Arc<Runtime>, slot: u64, wake: Arc<Notify>) {
    loop {
        tokio::select! {
            () = runtime.stop.cancelled() => return,
            () = wake.notified() => {}
        }
        if runtime.registry.graph_system(slot).is_none() {
            runtime
                .workers
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&slot);
            return;
        }
        while let Some(batch) = runtime.driver.take(slot) {
            let Some(plugin) = runtime.registry.graph_system(slot).map(|s| s.plugin) else {
                break;
            };
            let permit = tokio::select! {
                () = runtime.stop.cancelled() => return,
                permit = Arc::clone(&runtime.runs).acquire_owned() => permit,
            };
            let Ok(permit) = permit else {
                return;
            };
            let driver = Arc::clone(&runtime.driver);
            let shared = Arc::clone(&runtime.shared);
            let (tx, mut rx) = oneshot::channel();
            // A thread of its own: the system may take its whole budget, or
            // never return; tokio's blocking pool (the stores') never waits
            // on it, nor does the runtime's shutdown.
            let spawned = std::thread::Builder::new()
                .name("hexe-graph-plugin".to_owned())
                .spawn(move || {
                    let submission = driver.run(batch, &shared);
                    drop(permit);
                    let _ = tx.send(submission);
                });
            if spawned.is_err() {
                // No thread to be had: the batch is lost, read again later.
                runtime.driver.mark_resync(slot);
                break;
            }
            let ran = tokio::select! {
                () = runtime.stop.cancelled() => return,
                ran = tokio::time::timeout(runtime.hung_after(), &mut rx) => ran,
            };
            let submission = match ran {
                Ok(Ok(submission)) => submission,
                // The thread ended without an answer (cannot happen: the
                // run is contained).
                Ok(Err(_)) => break,
                Err(_) => {
                    runtime.registry.graph_hung(
                        &plugin,
                        &format!(
                            "system did not return within {} s",
                            runtime.hung_after().as_secs()
                        ),
                    );
                    // Never a second run of this system while the first is
                    // out: wait for it (it may never come back).
                    tokio::select! {
                        () = runtime.stop.cancelled() => return,
                        _ = rx => {}
                    }
                    break;
                }
            };
            if runtime.stop.is_cancelled() {
                return;
            }
            let Some(submission) = submission else {
                continue;
            };
            let origin = submission.origin();
            let plan = submission.plan(runtime.registry.clone());
            if !runtime.submitter.submit(origin, plan) {
                // The inlet is full: this batch is lost, so the system
                // reads again later instead.
                runtime.driver.mark_resync(slot);
                tokio::select! {
                    () = runtime.stop.cancelled() => return,
                    () = tokio::time::sleep(INLET_FULL_WAIT) => {}
                }
                wake.notify_one();
                break;
            }
        }
    }
}

#[cfg(test)]
#[path = "graph_plugins_tests.rs"]
mod tests;

/// The example plugin of `tests/graph_plugin/example.rs` in a real engine.
#[cfg(test)]
#[path = "graph_plugin_example_tests.rs"]
mod example_tests;
