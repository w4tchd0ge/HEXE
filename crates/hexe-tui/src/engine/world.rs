//! The entity-graph world (EG2, design `docs/arch/entity-graph-ecs.md`
//! §5.7–5.9): the engine's one in-memory [`World`](hexe_core::graph::world::World)
//! per open project and the **one task that writes it**.
//!
//! The world is derived data. The task builds it in the background when the
//! project opens (assets, findings, credentials, then history newest first
//! in pages) and keeps it current from then on:
//!
//! - new history rows arrive through the [`GraphObserver`] in the store's
//!   composite insert observer (a bounded copy and a `try_send` on the
//!   insert task; when the channel was full the task re-reads the store
//!   from the lowest id left behind);
//! - [`AssetsEvent`](hexe_core::assets::AssetsEvent)s, findings events and
//!   credential-list changes re-run that part's sync. Asset events are
//!   debounced ([`ASSETS_DEBOUNCE`]): the event is coarse and a sync reads
//!   every asset row, so a batch of imports causes one sync. That sync plans,
//!   applies and checks on a blocking thread ([`apply_assets`]) and writes
//!   in chunks ([`ASSET_CHUNK`]), so neither an async worker nor a graph
//!   reader waits for a large scan;
//! - a history delete or clear throws the world away and builds it again
//!   (debounced), which is always safe because nothing in it is a source of
//!   truth.
//!
//! **A history row is folded in at most once per build.** The task keeps
//! the ids it has folded in as ranges ([`IdRanges`]); the live path, the
//! catch-up after an overflow and the newest-first pass all check it, so a
//! row that reaches the task twice (queued *and* re-read) counts once in
//! `Seen`, and a row is never skipped: an undelivered row sets the catch-up
//! mark, and the catch-up reads every stored row from that mark on.
//!
//! Rules (design 5.7): this task is the only writer; the lock is taken
//! inside [`SharedWorld`]'s methods, each a short synchronous section, never
//! across an `.await`. The asset sync's blocking job writes **for** the
//! task: the task starts it and awaits it before it touches the world
//! again, so there is still one writer at a time. Readers are graph tasks off the UI thread
//! ([`super::graph`], the Apprentice facade); the UI thread never takes the
//! lock. Nothing here decides a send, a scan or a tool run: the world is
//! for display and filtering.
//!
//! **The graph-changed notice (EG5, design 5.6).** Every write folds what
//! it changed into the [`SharedWorld`]'s mask; after each turn of work the
//! task takes it and sends one coalescing
//! [`EngineNotice::GraphChanged`](super::EngineNotice::GraphChanged)
//! ([`Notifier`]): at most one every [`NOTICE_GAP`], with a last one after
//! the last change (a change that falls inside the gap, or that finds the
//! UI channel full, waits on the task's timer, never lost), and nothing
//! when nothing changed. Nothing is sent from the insert observer: the
//! history insert path pays nothing for it.
//!
//! **The saved part (EG3, design §9).** Tags, notes, plugin components and
//! plugin relations are the only world data that is not derived. The task
//! reads them once before it builds ([`overlay::Overlay::load`]), and every
//! write of the world goes through [`Task::apply`], which lets the overlay
//! attach stored rows to entities as they appear and turn changes into row
//! writes for its writer task (see [`overlay`]). A rebuild throws the world
//! away but not the overlay's memory of the stored rows: they wait for
//! their entities again. Commands from outside the task (a user's tag in
//! EG5, a plugin in EG6, the tests today) come in through
//! [`WorldSlot::submit`], so the task stays the one writer.
//!
//! **Systems (EG4, design 5.10).** Derived data (scope markers, finding
//! links, Canary sightings, technology) is written by the systems of the
//! component modules, through the [`Scheduler`]. Every write of the task
//! leaves its change log in a list; at the end of each piece of work (a
//! burst of live rows, a page of stored rows, a sync, an asset chunk)
//! [`Task::settle`] hands the joined log to the scheduler, which lets the
//! systems read the world **under the read lock** and applies what they
//! queue through the same write path, one short write section per batch.
//! The scheduler sits behind a mutex only so the blocking asset job can
//! use it while the task waits for it; nobody else locks it. Two things
//! reach the systems as events instead of changes: an edit of the scope
//! rules ([`WorldSlot::scope_changed`], and a look at the scope on every
//! turn for an edit made behind the engine's back) and new Canary hits
//! (the Canary engine signals; the task reads the hit list from its
//! cursor, [`Task::sync_canary`]; a transaction whose history read failed
//! is read again later, so no hit is lost to a busy database).
//!
//! **Plugin systems (EG6, design §6)** never run on this task. Every
//! settled change log is handed to a tap ([`SettledTap`]), which queues it
//! for the plugins' own tasks ([`super::graph_plugins`]); with no plugin
//! graph system registered that is one atomic read. Their commands come
//! back through the inbox ([`Submitter`]), are validated there with the
//! world as it then is, and are applied and settled one plugin batch at a
//! time, so a cascade cut that follows is charged to that plugin.
//!
//! **The pivot providers readers ask (EG5/EG6).** Once the task has
//! registered the plugins' pivot adapter with its scheduler, it publishes a
//! clone of the scheduler's pivot registry (the same providers and disabled
//! flags, [`hexe_core::graph::world::PivotRegistry`]) in the slot
//! ([`WorldSlot::pivots`]); every graph reader of the engine asks that one,
//! so a plugin's rows reach the pivot popup, the Graph view and the card.
//! Before that (no task yet, no history store) the built-in providers.
//!
//! **What may sleep runs on a blocking thread.** The scheduler writes a
//! long buffer in chunks with a short sleep between two, to let readers
//! in. Work whose size is not bounded by a page of rows (the scope
//! re-mark, the asset sync, a Canary reset, the systems after a findings
//! sync, a Canary turn or a carried cascade: [`Task::settle_off`]) is
//! therefore started with `spawn_blocking` and awaited by the task before
//! it touches the world again. Only the systems' reaction to one page or
//! burst of rows (at most [`PAGE`]/[`LIVE_BURST`]) and to submitted
//! commands is settled on the task itself.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex, PoisonError, Weak};
use std::time::Duration;

use hexe_core::actions::replay::CancellationToken;
use hexe_core::assets::AssetStore;
use hexe_core::canary::{CanaryEngine, HitCursor};
use hexe_core::findings::Side;
use hexe_core::findings::{FindingId, FindingPlace, FindingsQuery, FindingsStore};
use hexe_core::graph::feed::{self, RowPlace};
use hexe_core::graph::observe::{
    self, request_cut, response_cut, GraphObserver, IdRanges, IngestMsg, IngestRx, REQUEST_COPY_CAP,
};
use hexe_core::graph::overlay::GraphOverlayStore;
use hexe_core::graph::world::components::canary_hit::{CanaryReset, CanaryRow, RowHit};
use hexe_core::graph::world::components::scope::ScopeRulesChanged;
use hexe_core::graph::world::systems::{apply_chunked, Ingest, Scheduler, WorldAccess};
use hexe_core::graph::world::{ChangeLog, Commands, PivotRegistry, World};
use hexe_core::graph::{ComponentMask, Coverage, CredRef, OverlayCover, SharedWorld};
use hexe_core::history::{ExchangePage, HistoryEvent, HistoryId, HistoryStore, StoredExchange};
use hexe_core::plugin::GraphOrigin;
use hexe_core::scope::{Scope, SharedScope};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{broadcast, Notify};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::notice::{NoticeTx, TryDeliver};
use super::{EngineNotice, Inner};

#[path = "world_overlay.rs"]
mod overlay;

/// Opens the project's graph overlay beside `history` (EG3), or says why
/// there is none; see [`overlay::open`].
pub(super) async fn open_overlay(
    history: Option<&HistoryStore>,
) -> Result<GraphOverlayStore, String> {
    overlay::open(history).await
}

/// History rows read per page of the newest-first pass and of a catch-up.
const PAGE: usize = 256;
/// Live rows folded in per wake-up before the task looks at its other work.
const LIVE_BURST: usize = 256;
/// Discovered URLs read per asset sync (a bounded read; more stay in the
/// store and are not endpoints of the world yet).
const DISCOVERED_CAP: usize = 50_000;
/// Findings read per sync (the store's own page cap).
const FINDINGS_CAP: usize = 100_000;
/// How long a history delete waits for more deletes before the rebuild.
const REBUILD_DEBOUNCE: Duration = Duration::from_millis(150);
/// How long an asset event waits for more of them before the sync. One
/// import or finished job often comes with others (a batch import, several
/// jobs ending together) and every sync re-reads all asset rows; 200 ms
/// joins such a burst and is not felt in the Graph view, which reads the
/// store while the world is behind.
const ASSETS_DEBOUNCE: Duration = Duration::from_millis(200);
/// The longest a sync is put off by events that keep coming.
const ASSETS_MAX_WAIT: Duration = Duration::from_millis(1500);
/// Commands per write-lock section of an asset sync. A command costs a few
/// microseconds to apply, so one section stays around 10 ms and a graph
/// reader gets the lock between two of them, however large the scan.
const ASSET_CHUNK: usize = 4_000;
/// How long shutdown waits for the task.
const STOP_WAIT: Duration = Duration::from_secs(2);
/// Most command submissions that may wait for the task
/// ([`WorldSlot::submit`]); one more is refused.
const INBOX_MAX: usize = 256;
/// Canary hits read per turn of work (each distinct transaction among
/// them costs one history read).
const CANARY_PAGE: usize = 256;
/// The pause between two batches of one split buffer (see [`Access`]).
const READER_WINDOW: Duration = Duration::from_micros(200);
/// How long changes a cut cascade left over wait for their turn.
const CARRY_TICK: Duration = Duration::from_millis(50);
/// How long a Canary transaction whose history read failed waits for its
/// first retry; the wait doubles while retries keep failing.
const CANARY_RETRY_TICK: Duration = Duration::from_millis(500);
/// The longest wait between two retries.
const CANARY_RETRY_SLOWEST: Duration = Duration::from_secs(30);
/// Most transactions that may wait for a retry. Past it (or past
/// [`CANARY_RETRY_HITS`]) the world is rebuilt instead, which reads every
/// hit again, [`CANARY_REBUILD_WAIT`] later.
const CANARY_RETRY_MAX: usize = 1024;
/// Most hits the waiting transactions may hold together.
const CANARY_RETRY_HITS: usize = 16 * 1024;
/// How long the rebuild that replaces a full retry list is put off, so a
/// store that keeps failing does not cause one rebuild after another.
const CANARY_REBUILD_WAIT: Duration = Duration::from_secs(5);
/// Failed history reads per turn of Canary work after which the turn's
/// other transactions wait for the retry unread (a failed read may have
/// waited for a lock; a store in trouble must not hold the task up).
const CANARY_FAILS_PER_TURN: usize = 4;
/// The shortest time between two graph-changed notices (P6: at most one
/// every 250 ms; the views apply at most two refreshes a second).
const NOTICE_GAP: Duration = Duration::from_millis(250);

/// Commands for the world from outside its task: a closure that reads the
/// world as it is when its turn comes and returns what to apply.
type Submit = Box<dyn FnOnce(&World, &Coverage) -> Commands + Send>;

/// Most plugin submissions that may wait at once (half the inbox, so
/// plugins can never fill it for a user's own change).
const PLUGIN_INBOX_MAX: usize = INBOX_MAX / 2;

/// Told every settled change log: what changed, the plugin batch it
/// followed (if one) and whether the scheduler cut the cascade (EG6).
pub(super) type SettledTap = Arc<dyn Fn(&ChangeLog, Option<&GraphOrigin>, bool) + Send + Sync>;

/// A submission and the plugin it came from (`None`: not a plugin).
type Queued = (Option<GraphOrigin>, Submit);

/// Submissions waiting for the world task.
#[derive(Default)]
struct Inbox {
    queue: StdMutex<VecDeque<Queued>>,
    wake: Notify,
    /// Submissions the task has applied (tests wait for it).
    handled: std::sync::atomic::AtomicU64,
    /// Submissions accepted.
    submitted: std::sync::atomic::AtomicU64,
}

impl Inbox {
    fn is_empty(&self) -> bool {
        self.queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
    }

    fn pop(&self) -> Option<Queued> {
        self.queue
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front()
    }
}

/// The engine's world: the shared instance, and the task that writes it.
pub(super) struct WorldSlot {
    shared: Arc<SharedWorld>,
    /// The consumer half of the insert observer, until the task takes it.
    rx: StdMutex<Option<IngestRx>>,
    stop: CancellationToken,
    task: StdMutex<Option<JoinHandle<()>>>,
    /// The overlay store (EG3), or why the project has none.
    overlay: StdMutex<overlay::Opened>,
    overlay_status: Arc<overlay::Status>,
    /// The overlay's writer task: it ends when the world task is gone and
    /// its queue is written.
    writer: StdMutex<Option<JoinHandle<()>>>,
    /// When the wait for the writer's last flush ends (set by
    /// [`Self::stop`]).
    flush_by: StdMutex<Option<Instant>>,
    inbox: Arc<Inbox>,
    /// Wakes the task to look at the scope rules.
    scope_wake: Arc<Notify>,
    /// The plugins' graph systems (EG6), once the task runs.
    plugins: StdMutex<Option<Arc<super::graph_plugins::Runtime>>>,
    /// The pivot providers graph readers ask: the task's scheduler's
    /// registry once it published it, the built-ins before (see the module
    /// doc).
    pivots: Arc<StdMutex<Arc<PivotRegistry>>>,
}

/// How a plugin's runner hands its commands to the world task (EG6).
#[derive(Clone)]
pub(super) struct Submitter {
    inbox: Arc<Inbox>,
}

impl Submitter {
    /// Queues a plugin's batch; false when plugins already have
    /// [`PLUGIN_INBOX_MAX`] waiting (the runner then asks for a resync).
    pub(super) fn submit(
        &self,
        origin: GraphOrigin,
        plan: impl FnOnce(&World) -> Commands + Send + 'static,
    ) -> bool {
        {
            let mut queue = self
                .inbox
                .queue
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let waiting = queue.iter().filter(|(o, _)| o.is_some()).count();
            if waiting >= PLUGIN_INBOX_MAX || queue.len() >= INBOX_MAX {
                return false;
            }
            queue.push_back((
                Some(origin),
                Box::new(move |world: &World, _: &Coverage| plan(world)),
            ));
            self.inbox.submitted.fetch_add(1, Ordering::AcqRel);
        }
        self.inbox.wake.notify_one();
        true
    }
}

impl WorldSlot {
    /// The scope rules were replaced: the task marks every host and
    /// endpoint again (in the background, in chunks).
    pub(super) fn scope_changed(&self) {
        self.scope_wake.notify_one();
    }

    /// An empty world and the observer to put in the history store's
    /// composite. The task starts with [`Self::spawn`].
    pub(super) fn new() -> (Self, Arc<GraphObserver>) {
        let (observer, rx) = observe::channel(observe::DEFAULT_CAPACITY);
        (
            Self {
                shared: Arc::new(SharedWorld::new()),
                rx: StdMutex::new(Some(rx)),
                stop: CancellationToken::new(),
                task: StdMutex::new(None),
                overlay: StdMutex::new(Err("not opened".to_owned())),
                overlay_status: Arc::default(),
                writer: StdMutex::new(None),
                flush_by: StdMutex::new(None),
                inbox: Arc::default(),
                scope_wake: Arc::default(),
                plugins: StdMutex::new(None),
                pivots: Arc::new(StdMutex::new(Arc::new(
                    hexe_core::graph::view::builtin_pivots().clone(),
                ))),
            },
            observer,
        )
    }

    /// Gives the slot the project's overlay store (before [`Self::spawn`]).
    pub(super) fn with_overlay(self, opened: overlay::Opened) -> Self {
        *self.overlay.lock().unwrap_or_else(PoisonError::into_inner) = opened;
        self
    }

    /// [`Self::submit_covered`] for a plan that only reads the world
    /// (tests).
    #[cfg(test)]
    pub(super) fn submit(&self, plan: impl FnOnce(&World) -> Commands + Send + 'static) -> bool {
        self.submit_covered(move |world, _| plan(world))
    }

    /// Queues commands for the world task: `plan` runs on that task with
    /// the world as it then is and the coverage record beside it (read in
    /// the same lock), and what it returns is applied (and saved, where it
    /// touches saved data). False when the queue is full.
    ///
    /// Tags and notes come in here (EG5b, `super::graph`: an edit is
    /// refused when the overlay would skip its write, QA-EG5b-1); plugins
    /// submit through a [`Submitter`].
    pub(super) fn submit_covered(
        &self,
        plan: impl FnOnce(&World, &Coverage) -> Commands + Send + 'static,
    ) -> bool {
        {
            let mut queue = self
                .inbox
                .queue
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if queue.len() >= INBOX_MAX {
                return false;
            }
            queue.push_back((None, Box::new(plan)));
            self.inbox.submitted.fetch_add(1, Ordering::AcqRel);
        }
        self.inbox.wake.notify_one();
        true
    }

    /// Why tags and notes cannot be saved, when they cannot (EG5b): the
    /// project has no overlay store, or its stored rows cannot be used (a
    /// newer format, a failed load). Reads the coverage under the world
    /// lock: never call it on the UI thread.
    pub(super) fn overlay_unavailable(&self) -> Option<String> {
        if let Err(why) = &*self.overlay.lock().unwrap_or_else(PoisonError::into_inner) {
            return Some(why.clone());
        }
        match self.shared.coverage().overlay {
            OverlayCover::Unavailable(why) => Some(why),
            _ => None,
        }
    }

    /// True when nothing submitted is waiting and every overlay write the
    /// task queued has been dealt with.
    #[cfg(test)]
    pub(super) fn overlay_idle(&self) -> bool {
        self.inbox.submitted.load(Ordering::Acquire) == self.inbox.handled.load(Ordering::Acquire)
            && self.overlay_status.idle()
    }

    /// Rows the overlay writer holds after a failed write.
    #[cfg(test)]
    pub(super) fn overlay_backlog(&self) -> u64 {
        self.overlay_status.backlog()
    }

    /// Rows the overlay writer is trying to save right now.
    #[cfg(test)]
    pub(super) fn overlay_holding(&self) -> u64 {
        self.overlay_status.holding()
    }

    /// Batches that found the overlay's write queue full.
    #[cfg(test)]
    pub(super) fn overlay_overflows(&self) -> u64 {
        self.overlay_status.overflows()
    }

    /// True when every submission has been applied.
    #[cfg(test)]
    pub(super) fn inbox_empty(&self) -> bool {
        self.inbox.submitted.load(Ordering::Acquire) == self.inbox.handled.load(Ordering::Acquire)
    }

    /// The overlay store, when the project has one.
    #[cfg(test)]
    pub(super) fn overlay_store(&self) -> Option<GraphOverlayStore> {
        self.overlay
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok()
    }

    /// The world, for a graph reader to attach.
    pub(super) fn shared(&self) -> Arc<SharedWorld> {
        Arc::clone(&self.shared)
    }

    /// The pivot providers a graph reader asks (the world task's live
    /// registry, plugins included, once the task runs).
    pub(super) fn pivots(&self) -> Arc<PivotRegistry> {
        Arc::clone(&self.pivots.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The plugins' graph runtime, once the task runs (tests).
    #[cfg(test)]
    pub(super) fn plugin_runtime(&self) -> Option<Arc<super::graph_plugins::Runtime>> {
        self.plugins
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Starts the world task (once). It holds the engine weakly and stops
    /// with it; engine start does not wait for the build.
    pub(super) fn spawn(inner: &Arc<Inner>) {
        let slot = &inner.world;
        let Some(rx) = slot
            .rx
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        else {
            return;
        };
        if inner.history.is_none() {
            // No traffic store: the graph is not available at all.
            return;
        }
        let opened = slot
            .overlay
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let seed = opened.map(|store| {
            let (tx, writes) = tokio::sync::mpsc::channel(overlay::QUEUE);
            let writer = tokio::spawn(overlay::write_loop(
                store.clone(),
                writes,
                Arc::clone(&slot.shared),
                Arc::clone(&slot.overlay_status),
            ));
            *slot.writer.lock().unwrap_or_else(PoisonError::into_inner) = Some(writer);
            OverlaySeed {
                store,
                tx,
                status: Arc::clone(&slot.overlay_status),
            }
        });
        // EG6: the plugins' graph systems, on tasks of their own.
        let plugins = super::graph_plugins::Runtime::start(
            inner,
            Arc::clone(&slot.shared),
            Submitter {
                inbox: Arc::clone(&slot.inbox),
            },
        );
        *slot.plugins.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&plugins));
        let task = tokio::spawn(run(
            Arc::downgrade(inner),
            Arc::clone(&slot.shared),
            rx,
            slot.stop.clone(),
            seed,
            Arc::clone(&slot.inbox),
            Arc::clone(&slot.scope_wake),
            plugins,
            Arc::clone(&slot.pivots),
        ));
        *slot.task.lock().unwrap_or_else(PoisonError::into_inner) = Some(task);
    }

    /// Stops the task and waits for it (bounded). The overlay's writer then
    /// makes its last flush on its own task; [`Self::flush_overlay`] waits
    /// for that.
    pub(super) async fn stop(&self) {
        self.stop.cancel();
        let plugins = self
            .plugins
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(plugins) = plugins {
            plugins.stop();
        }
        let task = self
            .task
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(mut task) = task {
            // The stop flag is read between turns; a long sync (every
            // finding re-read) can outlast the wait. Aborting is safe: every
            // lock section is synchronous, so the task only ends at an
            // `.await`, never with the world half-written (QA, EG2 review).
            if tokio::time::timeout(STOP_WAIT, &mut task).await.is_err() {
                tracing::warn!("world task did not stop in time; aborted");
                task.abort();
                // The aborted task still holds the write queue's sender
                // until it is dropped.
                let _ = task.await;
            }
        }
        // The task is gone, so the write queue is closed: the writer makes
        // its last tries now, and has this long for them.
        let wait = self.overlay_status.close();
        *self.flush_by.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now() + wait);
    }

    /// Waits for the overlay's writer to save what the task queued, after
    /// [`Self::stop`]. A writer with nothing to save has ended already. One
    /// that waits for the database lock gets `final_flush_wait` from the
    /// moment the task stopped: longer than the lock wait and one retry, so
    /// ordinary contention at quit loses nothing. False when changes stay
    /// unsaved: their count is logged (never their content) and the
    /// coverage record says so.
    pub(super) async fn flush_overlay(&self) -> bool {
        let writer = self
            .writer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let Some(mut writer) = writer else {
            return true;
        };
        let by = self
            .flush_by
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            // Not stopped first (no caller does that): the full wait.
            .unwrap_or_else(|| Instant::now() + self.overlay_status.close());
        if tokio::time::timeout_at(by, &mut writer).await.is_err() {
            writer.abort();
            tracing::error!(
                rows = self.overlay_status.unsaved(),
                batches = self.overlay_status.waiting(),
                "graph overlay: the last changes were not saved in time; given up"
            );
            self.overlay_status.gave_up(&self.shared);
            return false;
        }
        // The writer reported what it could not save itself.
        self.overlay_status.unsaved() == 0
    }
}

/// What the world task needs to start the overlay.
struct OverlaySeed {
    store: GraphOverlayStore,
    tx: tokio::sync::mpsc::Sender<Vec<hexe_core::graph::overlay::WriteOp>>,
    status: Arc<overlay::Status>,
}

/// The saved part of the world, as the task has it.
enum OverlayState {
    /// A task without one (a private task in a test).
    None,
    /// Read, tracked and written through.
    Up(Arc<overlay::Overlay>),
    /// Unavailable, with the reason for the coverage record.
    Down(String),
}

/// Set by the delete watcher: history rows went away.
#[derive(Default)]
struct Deleted {
    flag: AtomicBool,
    wake: Notify,
}

/// Drains the history event stream for the one thing the world needs from
/// it: that rows were deleted. Its own task, doing nothing else, so the
/// stream's many `Added` events are read as fast as they come; if it lags
/// anyway a delete may have been missed, which is treated as one.
async fn watch_deletes(
    mut events: broadcast::Receiver<HistoryEvent>,
    deleted: Arc<Deleted>,
    stop: CancellationToken,
) {
    loop {
        let gone = tokio::select! {
            () = stop.cancelled() => return,
            event = events.recv() => match event {
                Ok(HistoryEvent::Deleted(_) | HistoryEvent::Cleared) | Err(RecvError::Lagged(_)) => true,
                Ok(_) => false,
                Err(RecvError::Closed) => return,
            },
        };
        if gone {
            deleted.flag.store(true, Ordering::Release);
            deleted.wake.notify_one();
        }
    }
}

/// `recv` on a subscription that may be absent or closed (then never).
async fn next_event<T: Clone>(rx: &mut Option<broadcast::Receiver<T>>) -> Result<T, RecvError> {
    match rx {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

/// What the task reads: the project's stores and its credential list, as
/// they are when a turn of work starts (cheap handle clones, dropped when
/// the turn ends so an idle task keeps no store open).
struct Sources {
    history: Option<HistoryStore>,
    assets: Option<AssetStore>,
    findings: Option<FindingsStore>,
    /// The credential references the graph itself reads (never a secret).
    creds: Vec<CredRef>,
    /// What HEXE's browser captured (BX6) in the current scope, one row per
    /// origin (≤ 64).
    browser: Vec<hexe_core::bridge::observations::OriginObs>,
}

impl Sources {
    /// The engine's stores and its last-seen credential list.
    fn of(inner: &Inner) -> Self {
        Self {
            history: inner.history.clone(),
            assets: inner.assets.clone(),
            findings: inner.findings.clone(),
            creds: super::graph::cred_refs(&inner.creds.snapshot().0),
            // In the scope as it is now (a reopened file or a narrowed
            // scope shows nothing outside it).
            browser: inner.observations.in_scope(&inner.scope.get()),
        }
    }
}

/// Joins events that come close together into one piece of work: due a
/// fixed delay after the last event, and at the latest a fixed time after
/// the first (so a continuous stream cannot put the work off for ever).
#[derive(Debug, Default)]
struct Debounce {
    /// The first event since the work last ran.
    first: Option<Instant>,
    due: Option<Instant>,
}

impl Debounce {
    /// An event arrived at `now`.
    fn note(&mut self, now: Instant) {
        let first = *self.first.get_or_insert(now);
        self.due = Some((now + ASSETS_DEBOUNCE).min(first + ASSETS_MAX_WAIT));
    }

    /// True when the work is due at `now`.
    fn is_due(&self, now: Instant) -> bool {
        self.due.is_some_and(|at| at <= now)
    }

    /// Forgets the events (the work is about to run, or no longer needed).
    fn clear(&mut self) {
        *self = Self::default();
    }
}

/// The asset rows of one sync.
struct AssetRows {
    /// The store's generation from before the read.
    generation: u64,
    hosts: Vec<hexe_core::assets::Host>,
    services: Vec<hexe_core::assets::Service>,
    urls: Vec<hexe_core::surface::DiscoveredNode>,
}

impl AssetRows {
    /// Reads every host and service and a bounded number of discovered URLs.
    async fn read(assets: &AssetStore) -> Result<Self, hexe_core::assets::AssetsError> {
        // Before the read: rows read now hold every change counted here.
        let generation = assets.generation();
        let hosts = assets.hosts().await?;
        let services = assets.services(None).await?;
        let (urls, _more) = assets.discovered_nodes(DISCOVERED_CAP).await?;
        Ok(Self {
            generation,
            hosts,
            services,
            urls,
        })
    }
}

/// How an asset sync ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AssetSync {
    /// Every chunk was applied; the flag says whether the mirror check held
    /// (only then is the part covered).
    Applied { mirrored: bool },
    /// Asset data went away: nothing was written, the world must be rebuilt.
    Rebuild,
    /// `go_on` said stop: the part is left uncovered.
    Stopped,
}

/// Makes the world mirror `rows`: the plan, the writes and the mirror check
/// of one asset sync. **Blocking work** (seconds on a large scan): the world
/// task runs it with `spawn_blocking` and awaits it.
///
/// The plan is made under the read lock, which keeps no reader out (the
/// only writer is this job). The commands are then applied `chunk` at a
/// time, one write-lock section each, with `go_on` asked before each (false
/// stops the sync). The asset part is **uncovered from before the first
/// chunk** until the mirror check held after the last, so no reader calls a
/// half-applied world's counts exact; the check itself reads, and only
/// setting the generation takes the write lock.
#[cfg(test)]
fn apply_assets(
    shared: &SharedWorld,
    rows: &AssetRows,
    chunk: usize,
    go_on: impl FnMut() -> bool,
) -> AssetSync {
    apply_assets_with(shared, rows, chunk, go_on, |commands| {
        shared.apply(commands);
    })
}

/// [`apply_assets`], writing each chunk through `apply` (the task's own
/// write path, so the overlay sees the change too).
fn apply_assets_with(
    shared: &SharedWorld,
    rows: &AssetRows,
    chunk: usize,
    mut go_on: impl FnMut() -> bool,
    mut apply: impl FnMut(Commands),
) -> AssetSync {
    let plan = shared.read(|world, _| {
        feed::assets_chunked(world, &rows.hosts, &rows.services, &rows.urls, chunk)
    });
    if plan.rebuild {
        return AssetSync::Rebuild;
    }
    shared.cover(|_, coverage| coverage.assets = None);
    for commands in plan.chunks {
        if !go_on() {
            return AssetSync::Stopped;
        }
        apply(commands);
    }
    let mirrored =
        shared.read(|world, _| feed::assets_mirrored(world, &rows.hosts, &rows.services));
    if mirrored {
        let generation = rows.generation;
        shared.cover(|_, coverage| coverage.assets = Some(generation));
    }
    AssetSync::Applied { mirrored }
}

/// Sends the graph-changed notice: takes what the world's writes touched,
/// joins it with what has not reached the UI yet and sends it when the gap
/// since the last notice has passed. Pure bookkeeping over a non-waiting
/// send: the world task polls it after every turn of work and sleeps until
/// the time it returns.
#[derive(Debug, Default)]
struct Notifier {
    /// The UI channel (none in a private task of a test, or once the UI is
    /// gone).
    ui: Option<NoticeTx>,
    /// What changed since the last notice that reached the UI.
    pending: Option<ComponentMask>,
    /// The version after the newest change taken.
    version: u64,
    /// `building` of the last notice that reached the UI; `None` before the
    /// first. A change of it alone is news only once the UI has heard of
    /// the graph at all.
    sent_building: Option<bool>,
    /// When the last notice was sent.
    last_sent: Option<Instant>,
    /// Notices sent (tests read it).
    #[cfg(test)]
    sent: u64,
}

impl Notifier {
    /// Takes what changed from `shared` and sends a notice when one is due
    /// at `now`. Returns when to try again: a change waits for the gap or
    /// for room in the channel; `None` when nothing waits.
    fn poll(&mut self, shared: &SharedWorld, building: bool, now: Instant) -> Option<Instant> {
        if let Some((version, touched)) = shared.take_touched() {
            self.pending
                .get_or_insert_with(ComponentMask::new)
                .union(&touched);
            self.version = version;
        }
        let Some(ui) = &self.ui else {
            self.pending = None;
            return None;
        };
        let flipped = self.sent_building.is_some_and(|sent| sent != building);
        if self.pending.is_none() && !flipped {
            return None;
        }
        if let Some(at) = self.last_sent.map(|sent| sent + NOTICE_GAP) {
            if now < at {
                return Some(at);
            }
        }
        let touched = self.pending.take().unwrap_or_default();
        let notice = EngineNotice::GraphChanged {
            version: self.version,
            touched: touched.clone(),
            building,
        };
        match ui.try_deliver(notice) {
            TryDeliver::Sent => {
                self.sent_building = Some(building);
                self.last_sent = Some(now);
                #[cfg(test)]
                {
                    self.sent += 1;
                }
                None
            }
            TryDeliver::Full => {
                // Kept whole: the next try carries it with what comes next.
                self.pending = Some(touched);
                Some(now + NOTICE_GAP)
            }
            TryDeliver::Closed => {
                self.ui = None;
                None
            }
        }
    }
}

/// Where the newest-first pass over history stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pass {
    /// The next page reads rows below this id (`None`: from the newest).
    Before(Option<HistoryId>),
    /// The oldest row was reached.
    Done,
}

/// The world task's own state (nothing here is shared).
struct Task {
    shared: Arc<SharedWorld>,
    rx: IngestRx,
    /// History ids folded into the world in this build.
    covered: IdRanges,
    pass: Pass,
    assets_dirty: bool,
    /// Asset events waiting to become `assets_dirty`.
    assets_wait: Debounce,
    /// How many asset syncs ran (tests count them).
    #[cfg(test)]
    asset_syncs: u64,
    findings_dirty: bool,
    creds_dirty: bool,
    /// The browser-observation store changed (BX6): fold it in again.
    browser_dirty: bool,
    /// The task's stop flag, for the blocking asset job.
    stop: CancellationToken,
    /// The version of each finding as last synced.
    finding_versions: HashMap<FindingId, u64>,
    /// When a scheduled rebuild is due.
    rebuild_at: Option<Instant>,
    /// The saved part of the world (EG3).
    overlay: OverlayState,
    /// Commands submitted from outside the task.
    inbox: Arc<Inbox>,
    /// The systems (EG4). Locked by this task and, while this task waits
    /// for it, by the blocking asset job: never contended.
    scheduler: Arc<StdMutex<Scheduler>>,
    /// Change logs of writes the systems have not been shown yet.
    unsettled: Vec<ChangeLog>,
    /// The project scope, when the task belongs to an engine.
    scope: Option<SharedScope>,
    /// The rules the world's markers were last made with.
    scope_seen: Option<Arc<Scope>>,
    /// The Canary engine, when the task belongs to an engine.
    canary: Option<Arc<CanaryEngine>>,
    /// How far into the Canary hit list the world has read.
    canary_cursor: HitCursor,
    /// True when the hit list may hold hits the world has not read.
    canary_dirty: bool,
    /// Hits of transactions whose history read failed, by transaction:
    /// read again when [`Self::canary_retry_at`] comes, so a failure that
    /// passes (a busy database) loses no hit. Bounded
    /// ([`CANARY_RETRY_MAX`], [`CANARY_RETRY_HITS`]).
    canary_retry: BTreeMap<i64, Vec<RowHit>>,
    /// When the waiting transactions are read again.
    canary_retry_at: Option<Instant>,
    /// The wait before the next retry (doubles while retries fail).
    canary_retry_wait: Duration,
    /// Test seam: this many of the next Canary history reads fail.
    #[cfg(test)]
    canary_read_faults: usize,
    /// The graph-changed notice (EG5).
    notifier: Notifier,
    /// Told every settled change log (EG6: the plugins' graph systems).
    tap: Option<SettledTap>,
    /// What the user removed from the Map (playtest J1): history rows these
    /// rules hide are not folded in, so the Graph view and the world-backed
    /// cards leave them out as the site map does. Read with every asset
    /// sync (a removal or its undo is an asset event).
    removed: Arc<hexe_core::assets::RemovedSet>,
    /// The store's [`hexe_core::assets::AssetStore::removed_version`]
    /// `removed` was read at (0: never read).
    removed_version: u64,
}

/// The task's write path as the scheduler sees it: systems read under the
/// read lock; a batch is one write section (through the overlay, so saved
/// data stays in step).
struct Access<'a> {
    shared: &'a SharedWorld,
    overlay: Option<&'a overlay::Overlay>,
}

impl WorldAccess for Access<'_> {
    fn read<R>(&self, f: impl FnOnce(&World) -> R) -> R {
        self.shared.read(|world, _| f(world))
    }

    fn apply(&mut self, commands: Commands) -> ChangeLog {
        match self.overlay {
            Some(overlay) => overlay.apply(commands),
            None => self.shared.apply(commands),
        }
    }

    fn pause(&mut self) {
        // The lock is not fair: a writer that locks again at once keeps a
        // reader that was just woken out. A moment between two batches of
        // one long buffer (a re-mark of everything) lets readers in.
        std::thread::sleep(READER_WINDOW);
    }
}

/// Lets the systems react to `logs` (see the module doc), then tells the
/// tap what changed in all; `origin` is the plugin batch the logs came
/// from, if they did. Synchronous.
fn settle_with(
    scheduler: &StdMutex<Scheduler>,
    shared: &SharedWorld,
    overlay: Option<&overlay::Overlay>,
    logs: Vec<ChangeLog>,
    tap: Option<&SettledTap>,
    origin: Option<&GraphOrigin>,
) {
    let mut scheduler = scheduler.lock().unwrap_or_else(PoisonError::into_inner);
    if logs.is_empty() && !scheduler.has_carry() {
        if let (Some(tap), Some(origin)) = (tap, origin) {
            // A plugin batch that changed nothing: its chain is at rest.
            tap(&ChangeLog::default(), Some(origin), false);
        }
        return;
    }
    // A carry left by an earlier cut (one the plugin had no part in) is
    // settled with this batch: a cut then is not the plugin's to answer for.
    let carried = scheduler.has_carry();
    let mut access = Access { shared, overlay };
    // Failures and a cut cascade are logged by the scheduler itself.
    let settled = scheduler.settle(&mut access, ChangeLog::join(logs));
    drop(scheduler);
    if let Some(tap) = tap {
        let cut = settled.report.cut && !(origin.is_some() && carried);
        tap(&settled.log, origin, cut);
    }
}

/// The world task.
#[allow(clippy::too_many_arguments)] // one call site, in `WorldSlot::spawn`
async fn run(
    engine: Weak<Inner>,
    shared: Arc<SharedWorld>,
    rx: IngestRx,
    stop: CancellationToken,
    seed: Result<OverlaySeed, String>,
    inbox: Arc<Inbox>,
    scope_wake: Arc<Notify>,
    plugins: Arc<super::graph_plugins::Runtime>,
    pivots: Arc<StdMutex<Arc<PivotRegistry>>>,
) {
    // Subscribe before the first read, so no change falls between them.
    let (
        mut assets_rx,
        mut findings_rx,
        creds_changed,
        browser_changed,
        deleted,
        scope,
        canary,
        ui,
    ) = {
        let Some(inner) = engine.upgrade() else {
            return;
        };
        let deleted = Arc::new(Deleted::default());
        if let Some(history) = &inner.history {
            tokio::spawn(watch_deletes(
                history.subscribe(),
                Arc::clone(&deleted),
                stop.clone(),
            ));
        }
        (
            inner.assets.as_ref().map(AssetStore::subscribe),
            inner.findings.as_ref().map(FindingsStore::subscribe),
            inner.creds.changed(),
            inner.observations.changed(),
            deleted,
            inner.scope.clone(),
            Arc::clone(&inner.canary),
            inner.ui.clone(),
        )
    };
    let overflow = rx.overflow();
    let mut task = Task::new(Arc::clone(&shared), rx);
    task.stop = stop.clone();
    task.inbox = Arc::clone(&inbox);
    task.notifier.ui = Some(ui);
    // The overlay's writer changes the world too (a stored row read late):
    // it wakes this task, which then sends the notice.
    let overlay_wake = seed.as_ref().ok().map(|seed| Arc::clone(&seed.status));
    let canary_changed = canary.changed();
    task.attach(scope, canary);
    task.attach_plugins(&plugins);
    // Readers ask the scheduler's own providers from now on (module doc).
    let live = Arc::new(task.scheduler().registry().pivots().clone());
    *pivots.lock().unwrap_or_else(PoisonError::into_inner) = live;
    // The saved rows are read before anything is built, so no entity ever
    // exists without the row that belongs to it having been looked at.
    task.overlay = match seed {
        Ok(seed) => {
            let loading = overlay::Overlay::load(&seed.store, shared, seed.tx, seed.status);
            tokio::select! {
                () = stop.cancelled() => return,
                loaded = loading => match loaded {
                    Ok(overlay) => OverlayState::Up(Arc::new(overlay)),
                    Err(why) => OverlayState::Down(why),
                },
            }
        }
        Err(why) => OverlayState::Down(why),
    };
    task.cover_overlay_down();
    task.take_load_log();
    loop {
        if stop.is_cancelled() {
            task.drain_inbox();
            return;
        }
        if task.has_work() {
            // The stores are held only while there is work, so an engine
            // dropped without a shutdown still closes them.
            let Some(sources) = engine.upgrade().map(|inner| Sources::of(&inner)) else {
                return;
            };
            task.work(&sources).await;
        } else if engine.strong_count() == 0 {
            return;
        }
        // What this turn (and the branch before it) changed goes to the UI.
        let notice_at = task.notify(Instant::now());
        // The next thing with a time: the rebuild, the asset sync, what a
        // cut cascade left for the next tick, a Canary read to retry, or a
        // graph-changed notice that waits for its gap.
        let timer = match (task.rebuild_at, task.assets_wait.due) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let carry = task.has_carry().then(|| Instant::now() + CARRY_TICK);
        let timer = [carry, task.canary_retry_at, notice_at]
            .into_iter()
            .flatten()
            .fold(timer, |soonest, at| Some(soonest.map_or(at, |s| s.min(at))));
        tokio::select! {
            biased;
            () = stop.cancelled() => {
                // Submitted changes (a user's tag) are applied, so the
                // overlay writer saves them before shutdown returns.
                task.drain_inbox();
                return;
            }
            () = deleted.wake.notified() => {
                if deleted.flag.swap(false, Ordering::AcqRel) && task.rebuild_at.is_none() {
                    // The traffic part is stale from now until the rebuild.
                    task.shared.cover(|_, coverage| coverage.history.complete = false);
                    task.rebuild_at = Some(Instant::now() + REBUILD_DEBOUNCE);
                }
            }
            () = async {
                match timer {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            } => {}
            event = next_event(&mut assets_rx) => match event {
                Ok(_) | Err(RecvError::Lagged(_)) => task.asset_event(Instant::now()),
                Err(RecvError::Closed) => assets_rx = None,
            },
            event = next_event(&mut findings_rx) => match event {
                Ok(_) | Err(RecvError::Lagged(_)) => task.findings_dirty = true,
                Err(RecvError::Closed) => findings_rx = None,
            },
            () = creds_changed.notified() => task.creds_dirty = true,
            () = browser_changed.notified() => task.browser_dirty = true,
            // The rules are compared at the top of the loop.
            () = scope_wake.notified() => {}
            () = canary_changed.notified() => task.canary_dirty = true,
            () = inbox.wake.notified() => {}
            () = async {
                match &overlay_wake {
                    Some(status) => status.world_wake.notified().await,
                    None => std::future::pending().await,
                }
            } => {}
            () = overflow.wait() => {}
            msg = task.rx.recv() => match msg {
                Some(msg) => {
                    task.live(msg);
                    for _ in 1..LIVE_BURST {
                        match task.rx.try_recv() {
                            Some(msg) => task.live(msg),
                            None => break,
                        }
                    }
                    // The systems see the burst as one change log.
                    task.settle();
                    // Stay away from the channel for a moment: rows that
                    // arrive meanwhile queue without waking this task, so
                    // the insert path pays for a wake-up once per burst.
                    tokio::select! {
                        () = stop.cancelled() => {
                            task.drain_inbox();
                            return;
                        }
                        () = tokio::time::sleep(observe::LINGER) => {}
                    }
                    // A row arrives within every linger under steady
                    // traffic, so this branch would win every turn and the
                    // page branch below never run: one page per burst keeps
                    // the opening pass moving (QA, EG2 review).
                    if task.pass != Pass::Done {
                        if let Some(sources) = engine.upgrade().map(|inner| Sources::of(&inner)) {
                            task.page(&sources).await;
                        }
                    }
                }
                // The store (and its observer) is gone.
                None => return,
            },
            // Lowest priority: one page of the opening pass per turn, so
            // everything above is looked at between pages.
            () = tokio::task::yield_now(), if task.pass != Pass::Done => {
                let sources = engine.upgrade().map(|inner| Sources::of(&inner));
                if let Some(sources) = sources {
                    task.page(&sources).await;
                }
            }
        }
    }
}

impl Task {
    /// A task that has built nothing yet: every part is due.
    fn new(shared: Arc<SharedWorld>, rx: IngestRx) -> Self {
        Self {
            shared,
            rx,
            covered: IdRanges::new(),
            pass: Pass::Before(None),
            assets_dirty: true,
            assets_wait: Debounce::default(),
            #[cfg(test)]
            asset_syncs: 0,
            findings_dirty: true,
            creds_dirty: true,
            browser_dirty: true,
            stop: CancellationToken::new(),
            finding_versions: HashMap::new(),
            rebuild_at: None,
            overlay: OverlayState::None,
            inbox: Arc::default(),
            scheduler: Arc::new(StdMutex::new(Scheduler::builtin())),
            unsettled: Vec::new(),
            scope: None,
            scope_seen: None,
            canary: None,
            canary_cursor: HitCursor::default(),
            canary_dirty: false,
            canary_retry: BTreeMap::new(),
            canary_retry_at: None,
            canary_retry_wait: CANARY_RETRY_TICK,
            #[cfg(test)]
            canary_read_faults: 0,
            notifier: Notifier::default(),
            tap: None,
            removed: Arc::default(),
            removed_version: 0,
        }
    }

    /// Hands every settled change log to the plugins' graph systems and
    /// adds their pivot rows to the world's providers (EG6).
    fn attach_plugins(&mut self, plugins: &super::graph_plugins::Runtime) {
        self.tap = Some(plugins.tap());
        self.scheduler()
            .pivot_provider(plugins.registry().graph_pivot_adapter());
    }

    /// True while a part of the build is under way: a rebuild is due, a
    /// first (or post-rebuild) sync of assets, findings or credentials has
    /// not run, the newest-first history pass is still reading (one that
    /// stopped on an error is not "under way"), or a loaded overlay is not
    /// in the coverage record yet. A later asset event is not a build.
    fn building(&self) -> bool {
        let (history_open, overlay_unread) = self.shared.read(|_, coverage| {
            (
                !coverage.history.complete,
                matches!(coverage.overlay, OverlayCover::NotLoaded),
            )
        });
        self.rebuild_at.is_some()
            || self.assets_dirty
            || self.findings_dirty
            || self.creds_dirty
            || self.browser_dirty
            || (self.pass != Pass::Done && history_open)
            || (matches!(self.overlay, OverlayState::Up(_)) && overlay_unread)
    }

    /// Sends the graph-changed notice when one is due (see [`Notifier`]);
    /// returns when to look again.
    fn notify(&mut self, now: Instant) -> Option<Instant> {
        let building = self.building();
        self.notifier.poll(&self.shared, building, now)
    }

    /// Gives the task the engine's scope and Canary engine: the scope
    /// system reads the one, [`Self::sync_canary`] follows the other.
    fn attach(&mut self, scope: SharedScope, canary: Arc<CanaryEngine>) {
        self.scheduler().provide(scope.clone());
        self.scope = Some(scope);
        self.canary = Some(canary);
        self.canary_dirty = true;
    }

    /// The scheduler (see the field's note on the lock).
    fn scheduler(&self) -> std::sync::MutexGuard<'_, Scheduler> {
        self.scheduler
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The loaded overlay, if there is one.
    fn overlay_up(&self) -> Option<&overlay::Overlay> {
        match &self.overlay {
            OverlayState::Up(overlay) => Some(overlay),
            OverlayState::None | OverlayState::Down(_) => None,
        }
    }

    /// Applies `commands`: every write of the world by this task goes
    /// through here, so the overlay stays in step and the systems get to
    /// see what changed at the next [`Self::settle`].
    fn apply(&mut self, commands: Commands) {
        if commands.is_empty() {
            return;
        }
        let log = match self.overlay_up() {
            Some(overlay) => overlay.apply(commands),
            None => self.shared.apply(commands),
        };
        if !log.is_quiet() {
            self.unsettled.push(log);
        }
    }

    /// Lets the systems react to everything applied since the last call
    /// (and to what a cut cascade left over).
    fn settle(&mut self) {
        self.settle_from(None);
    }

    /// [`Self::settle`], telling the tap which plugin batch it follows.
    fn settle_from(&mut self, origin: Option<&GraphOrigin>) {
        let logs = std::mem::take(&mut self.unsettled);
        settle_with(
            &self.scheduler,
            &self.shared,
            self.overlay_up(),
            logs,
            self.tap.as_ref(),
            origin,
        );
    }

    /// The loaded overlay for a blocking job that writes for this task.
    fn overlay_shared(&self) -> Option<Arc<overlay::Overlay>> {
        match &self.overlay {
            OverlayState::Up(overlay) => Some(Arc::clone(overlay)),
            OverlayState::None | OverlayState::Down(_) => None,
        }
    }

    /// [`Self::settle`] on a blocking thread, which this task awaits before
    /// it touches the world again (still one writer). For the places where
    /// what the systems queue is not bounded by a page of rows (a findings
    /// sync, a Canary replay, a carried cascade): the scheduler writes a
    /// long buffer in chunks and sleeps between two of them
    /// ([`Access::pause`]), which must not happen on an async worker.
    async fn settle_off(&mut self) {
        if self.unsettled.is_empty() && !self.has_carry() {
            return;
        }
        let logs = std::mem::take(&mut self.unsettled);
        let shared = Arc::clone(&self.shared);
        let scheduler = Arc::clone(&self.scheduler);
        let overlay = self.overlay_shared();
        let tap = self.tap.clone();
        let job = tokio::task::spawn_blocking(move || {
            settle_with(
                &scheduler,
                &shared,
                overlay.as_deref(),
                logs,
                tap.as_ref(),
                None,
            );
        });
        if let Err(e) = job.await {
            // The systems are contained, so this is the runtime going away
            // (or a fault in the scheduler itself): what they would have
            // derived from these changes is made at the next rebuild.
            tracing::warn!(error = %e, "entity graph: the systems did not finish");
        }
    }

    /// True when a cut cascade left changes for the next tick.
    fn has_carry(&self) -> bool {
        self.scheduler().has_carry()
    }

    /// What attaching the stored rows at load changed goes to the systems.
    fn take_load_log(&mut self) {
        if let Some(log) = self.overlay_up().and_then(overlay::Overlay::take_load_log) {
            self.unsettled.push(log);
        }
    }

    /// True when the scope rules are not the ones the markers were made
    /// with (an `Arc` comparison: every edit swaps the `Arc`).
    fn scope_moved(&self) -> bool {
        match (&self.scope, &self.scope_seen) {
            (None, _) => false,
            (Some(_), None) => true,
            (Some(scope), Some(seen)) => !Arc::ptr_eq(&scope.get(), seen),
        }
    }

    /// Marks every host and endpoint again after a rule change. The pass
    /// reads every endpoint (a few hundred milliseconds on a large
    /// project), so like the asset sync it runs on a blocking thread, which
    /// this task awaits before it touches the world again: still one
    /// writer. The scheduler applies the result in chunks, one short write
    /// section each, with readers let in between.
    async fn sync_scope(&mut self) {
        let Some(now) = self.scope.as_ref().map(SharedScope::get) else {
            return;
        };
        self.settle_off().await;
        let shared = Arc::clone(&self.shared);
        let scheduler = Arc::clone(&self.scheduler);
        let overlay = self.overlay_shared();
        let tap = self.tap.clone();
        let job = tokio::task::spawn_blocking(move || {
            let mut scheduler = scheduler.lock().unwrap_or_else(PoisonError::into_inner);
            let commands = shared.read(|world, _| scheduler.event(world, &ScopeRulesChanged));
            let mut access = Access {
                shared: &shared,
                overlay: overlay.as_deref(),
            };
            let settled = scheduler.apply(&mut access, commands);
            drop(scheduler);
            if let Some(tap) = tap {
                tap(&settled.log, None, settled.report.cut);
            }
        });
        if let Err(e) = job.await {
            // Whatever it wrote stays; the markers are made again at the
            // next rule change. Entities that appear are marked as always.
            tracing::warn!(error = %e, "entity graph: scope marking did not finish");
        }
        self.scope_seen = Some(now);
    }

    /// True when transactions whose history read failed are due again.
    fn canary_retry_due(&self, now: Instant) -> bool {
        self.canary_retry_at.is_some_and(|at| at <= now)
    }

    /// Drops the transactions that wait for a retry (their hits are about
    /// to be read again from the top, or no longer count).
    fn forget_canary_retries(&mut self) {
        self.canary_retry.clear();
        self.canary_retry_at = None;
        self.canary_retry_wait = CANARY_RETRY_TICK;
    }

    /// Forgets every Canary sighting of the world ([`CanaryReset`]). The
    /// event reads every sighting and its commands are applied in chunks
    /// with a pause between two, so like the scope re-mark it runs on a
    /// blocking thread, which this task awaits before it touches the world
    /// again: still one writer. False when the job did not finish.
    async fn reset_canary(&mut self) -> bool {
        let shared = Arc::clone(&self.shared);
        let scheduler = Arc::clone(&self.scheduler);
        let overlay = self.overlay_shared();
        let job = tokio::task::spawn_blocking(move || {
            let commands = {
                let mut scheduler = scheduler.lock().unwrap_or_else(PoisonError::into_inner);
                shared.read(|world, _| scheduler.event(world, &CanaryReset))
            };
            let mut access = Access {
                shared: &shared,
                overlay: overlay.as_deref(),
            };
            apply_chunked(&mut access, commands)
        });
        match job.await {
            Ok(log) => {
                if !log.is_quiet() {
                    self.unsettled.push(log);
                }
                true
            }
            Err(e) => {
                tracing::warn!(error = %e, "entity graph: the Canary reset did not finish");
                false
            }
        }
    }

    /// One transaction's stored row for the Canary system: `Ok(None)` when
    /// the row is gone, `Err` when the read failed (it may work later).
    async fn canary_row(
        &mut self,
        history: &HistoryStore,
        txn: i64,
    ) -> Result<Option<StoredExchange>, String> {
        #[cfg(test)]
        if self.canary_read_faults > 0 {
            self.canary_read_faults -= 1;
            return Err("a test fault".to_owned());
        }
        history
            .exchanges(ExchangePage::From(HistoryId(txn)), 1, REQUEST_COPY_CAP)
            .await
            .map(|rows| rows.into_iter().find(|row| row.id.0 == txn))
            .map_err(|e| e.to_string())
    }

    /// Reads the next Canary hits from the task's cursor and hands each
    /// transaction with hits to the Canary system: one history read per
    /// transaction (where it went and its request), so at most a page per
    /// turn of work. A hit whose row is gone is skipped. A transaction
    /// whose read **failed** keeps its hits in [`Self::canary_retry`] and
    /// is read again later (counts are sums, so the order does not matter):
    /// the world's counts reach the hit list's without a rebuild.
    async fn sync_canary(&mut self, src: &Sources, now: Instant) {
        let (Some(canary), Some(history)) = (self.canary.clone(), &src.history) else {
            self.canary_dirty = false;
            self.forget_canary_retries();
            return;
        };
        let page = canary.hits_since(self.canary_cursor, CANARY_PAGE);
        if page.reset {
            // The counted hits changed otherwise than by growing (a canary
            // removed, switched off or on): forget, then read from the top.
            if !self.reset_canary().await {
                // Part of the old data may be left. The cursor stays where
                // it was, so the next Canary change (or a rebuild) resets
                // again before any hit is counted.
                self.canary_dirty = false;
                return;
            }
            self.forget_canary_retries();
        }
        // What to read this turn: the transactions a failed read left
        // behind, when their time has come, then this page's.
        let mut rows: BTreeMap<i64, Vec<RowHit>> = BTreeMap::new();
        let retrying = self.canary_retry_due(now);
        if retrying {
            let later = match self.canary_retry.keys().nth(CANARY_PAGE).copied() {
                Some(first_later) => self.canary_retry.split_off(&first_later),
                None => BTreeMap::new(),
            };
            rows = std::mem::replace(&mut self.canary_retry, later);
        }
        for hit in page.hits {
            let txn = hit.txn.0;
            let hit = RowHit {
                canary: hit.canary.as_str().to_owned(),
                response: hit.side == Side::Response,
                range: hit.byte_range,
            };
            // A transaction that waits for its retry keeps its hits
            // together, so each is counted once.
            match self.canary_retry.get_mut(&txn) {
                Some(waiting) => waiting.push(hit),
                None => rows.entry(txn).or_default().push(hit),
            }
        }
        let mut failed = 0usize;
        for (txn, hits) in rows {
            if failed >= CANARY_FAILS_PER_TURN {
                self.canary_retry.entry(txn).or_default().extend(hits);
                continue;
            }
            let mut row = match self.canary_row(history, txn).await {
                Ok(Some(row)) => row,
                // The row is gone, and its hits with it.
                Ok(None) => continue,
                Err(e) => {
                    failed += 1;
                    tracing::debug!(
                        txn,
                        error = %e,
                        "entity graph: a Canary row was not read; it is retried"
                    );
                    self.canary_retry.entry(txn).or_default().extend(hits);
                    continue;
                }
            };
            row.request.truncate(request_cut(&row.request));
            let event = CanaryRow {
                txn,
                host: row.host,
                port: row.port,
                request: row.request,
                hits,
            };
            let commands = {
                let mut scheduler = self.scheduler();
                self.shared.read(|world, _| scheduler.event(world, &event))
            };
            self.apply(commands);
        }
        self.canary_cursor = page.cursor;
        self.canary_dirty = page.more;
        self.plan_canary_retry(now, retrying, failed > 0);
        self.settle_off().await;
    }

    /// Sets the time of the next retry after a turn of Canary work, or
    /// schedules a rebuild when more waits than the list may hold.
    fn plan_canary_retry(&mut self, now: Instant, retried: bool, failed: bool) {
        if self.canary_retry.is_empty() {
            self.forget_canary_retries();
            return;
        }
        let hits: usize = self.canary_retry.values().map(Vec::len).sum();
        if self.canary_retry.len() > CANARY_RETRY_MAX || hits > CANARY_RETRY_HITS {
            // Too much to keep: a rebuild reads every hit again.
            tracing::warn!(
                transactions = self.canary_retry.len(),
                hits,
                "entity graph: too many Canary rows could not be read; the world is rebuilt"
            );
            self.forget_canary_retries();
            self.rebuild_at.get_or_insert(now + CANARY_REBUILD_WAIT);
            return;
        }
        if retried {
            // A retry failed again: wait longer. None did: short again.
            self.canary_retry_wait = if failed {
                (self.canary_retry_wait * 2).min(CANARY_RETRY_SLOWEST)
            } else {
                CANARY_RETRY_TICK
            };
        }
        if retried || self.canary_retry_at.is_none() {
            self.canary_retry_at = Some(now + self.canary_retry_wait);
        }
    }

    /// Says in the coverage record that the overlay is unavailable, when
    /// it is (a loaded overlay writes its own part).
    fn cover_overlay_down(&self) {
        if let OverlayState::Down(why) = &self.overlay {
            let why = why.clone();
            self.shared
                .cover(|_, coverage| coverage.overlay = OverlayCover::Unavailable(why));
        }
    }

    /// The world was reset (which also clears the coverage record): the
    /// stored rows wait for their entities again. Nothing is read from or
    /// written to the file.
    fn reset_overlay(&self) {
        match &self.overlay {
            OverlayState::Up(overlay) => overlay.reset(),
            OverlayState::None | OverlayState::Down(_) => self.cover_overlay_down(),
        }
    }

    /// Runs what was submitted from outside the task, in order.
    fn drain_inbox(&mut self) {
        let mut ran = false;
        while let Some((origin, plan)) = self.inbox.pop() {
            let Some(origin) = origin else {
                let commands = self.shared.read(|world, coverage| plan(world, coverage));
                self.apply(commands);
                self.inbox.handled.fetch_add(1, Ordering::AcqRel);
                ran = true;
                continue;
            };
            // A plugin's batch is settled on its own, so what follows it
            // (a cut cascade above all) is charged to that plugin.
            // A cascade cut before it (ingest's, a built-in's) left a
            // carry: that is settled first too, so it is not charged to
            // the plugin (EG6 review).
            if ran || !self.unsettled.is_empty() || self.scheduler().has_carry() {
                self.settle();
                ran = false;
            }
            let commands = self.shared.read(|world, coverage| plan(world, coverage));
            self.apply(commands);
            self.settle_from(Some(&origin));
            self.inbox.handled.fetch_add(1, Ordering::AcqRel);
        }
        if ran {
            self.settle();
        }
    }

    /// The asset tables changed: a sync is due a moment after the last
    /// such event (see [`Debounce`]).
    fn asset_event(&mut self, now: Instant) {
        self.assets_wait.note(now);
    }

    /// True when [`Self::work`] has something to do.
    fn has_work(&self) -> bool {
        self.has_work_at(Instant::now())
    }

    /// [`Self::has_work`] at a given time.
    fn has_work_at(&self, now: Instant) -> bool {
        self.assets_dirty
            || self.assets_wait.is_due(now)
            || self.findings_dirty
            || self.creds_dirty
            || self.browser_dirty
            || !self.inbox.is_empty()
            || self.rx.has_pending()
            || self.rebuild_at.is_some_and(|at| at <= now)
            || self.canary_dirty
            || self.canary_retry_due(now)
            || !self.unsettled.is_empty()
            || self.scope_moved()
            || self.has_carry()
    }

    /// Everything that is due, in the build's order: a rebuild, then the
    /// assets, findings and credentials syncs, then a catch-up.
    async fn work(&mut self, src: &Sources) {
        self.work_at(src, Instant::now()).await;
    }

    /// [`Self::work`] with what is due at `now`.
    async fn work_at(&mut self, src: &Sources, now: Instant) {
        if self.rebuild_at.is_some_and(|at| at <= now) {
            self.rebuild();
        }
        if self.scope_moved() {
            self.sync_scope().await;
            // What the browser captured is shown only in scope: fold it again.
            self.browser_dirty = true;
        }
        if self.assets_wait.is_due(now) {
            self.assets_dirty = true;
        }
        if std::mem::take(&mut self.assets_dirty) {
            self.sync_assets(src).await;
        }
        if std::mem::take(&mut self.findings_dirty) {
            self.sync_findings(src).await;
        }
        if std::mem::take(&mut self.creds_dirty) {
            self.sync_creds(src);
        }
        if std::mem::take(&mut self.browser_dirty) {
            self.sync_browser(src);
        }
        self.drain_inbox();
        if let Some(from) = self.rx.take_pending() {
            self.catch_up(src, from).await;
        }
        if self.canary_dirty || self.canary_retry_due(now) {
            self.sync_canary(src, now).await;
        }
        // Whatever is left unsettled, and what a cut cascade carried over.
        self.settle_off().await;
    }

    /// Throws the world away; the next turns build it again from the
    /// stores. Rows still queued are dropped: every row that is still
    /// stored is read again by the pass, and one that was deleted must not
    /// come back.
    fn rebuild(&mut self) {
        self.rebuild_at = None;
        while self.rx.try_recv().is_some() {}
        let _ = self.rx.take_pending();
        self.shared.reset();
        self.reset_overlay();
        // Logs and carried changes describe the world that is gone; the
        // Canary hits are read again from the top; the markers are made as
        // the entities come back.
        self.unsettled.clear();
        self.scheduler().reset();
        self.canary_cursor = HitCursor::default();
        self.canary_dirty = self.canary.is_some();
        self.forget_canary_retries();
        self.covered = IdRanges::new();
        self.pass = Pass::Before(None);
        self.finding_versions.clear();
        self.assets_wait.clear();
        self.assets_dirty = true;
        self.findings_dirty = true;
        self.creds_dirty = true;
        self.browser_dirty = true;
        tracing::debug!("entity graph world reset; rebuilding from the stores");
    }

    /// Folds one live row in, unless this build already has it.
    fn live(&mut self, msg: IngestMsg) {
        if !self.covered.insert(msg.id.0) {
            self.rx.recycle(msg);
            return;
        }
        // Playtest J1: a row removed from the Map stays out of the world
        // (a live row is newer than every rule's cut, so this is the rare
        // late row of an older request).
        if self
            .removed
            .hides_request(msg.host(), msg.port, msg.request(), msg.id.0)
        {
            self.rx.recycle(msg);
            return;
        }
        let source = msg.source.as_db();
        let commands = self.scheduler().ingest(&msg.ingest(&source));
        self.apply(commands);
        // The observer copies the next row into this buffer.
        self.rx.recycle(msg);
        let high = self.covered.highest();
        self.shared
            .cover(|_, coverage| coverage.history.high = high);
    }

    /// Folds stored rows in, skipping the ones this build already has.
    /// Returns the pending rows it left out (CQ-5): their end comes as a
    /// live row, so the caller must not count them as covered.
    fn stored(&mut self, rows: Vec<StoredExchange>) -> Vec<i64> {
        let mut pending = Vec::new();
        for mut row in rows {
            if self.covered.contains(row.id.0) {
                continue;
            }
            if row.pending {
                pending.push(row.id.0);
                continue;
            }
            // Playtest J1: removed from the Map (it stays in history).
            if self
                .removed
                .hides_request(&row.host, row.port, &row.request, row.id.0)
            {
                continue;
            }
            // The same cuts the observer makes of a live row.
            row.request.truncate(request_cut(&row.request));
            row.response_head.truncate(response_cut(&row.response_head));
            let source = row.source.as_db();
            let commands = self.scheduler().ingest(&Ingest {
                host: &row.host,
                port: row.port,
                source: &source,
                at_ms: row.started_ms,
                request: &row.request,
                response_head: &row.response_head,
            });
            self.apply(commands);
        }
        // The systems see the page as one change log.
        self.settle();
        pending
    }

    /// Marks `low..=high` as folded in, except the `pending` rows left for
    /// their end.
    fn cover_page(&mut self, low: i64, high: i64, pending: &[i64]) {
        self.covered.insert_range(low, high);
        for id in pending {
            self.covered.remove(*id);
        }
    }

    /// One page of the newest-first pass.
    async fn page(&mut self, src: &Sources) {
        let (Pass::Before(before), Some(history)) = (self.pass, &src.history) else {
            self.pass = Pass::Done;
            return;
        };
        let rows = match history
            .exchanges(ExchangePage::Before(before), PAGE, REQUEST_COPY_CAP)
            .await
        {
            Ok(rows) => rows,
            Err(e) => {
                // Left incomplete: readers keep asking the store.
                tracing::warn!(error = %e, "entity graph: history pass stopped");
                self.pass = Pass::Done;
                return;
            }
        };
        let last = rows.len() < PAGE;
        if let (Some(newest), Some(oldest)) = (rows.first(), rows.last()) {
            // Ids are never reused, so everything between this page's
            // oldest row and the previous page is accounted for.
            let top = before.map_or(newest.id.0, |b| b.0.saturating_sub(1));
            let low = oldest.id.0;
            let pending = self.stored(rows);
            self.cover_page(low, top, &pending);
            self.pass = Pass::Before(Some(HistoryId(low)));
        }
        if last {
            self.pass = Pass::Done;
        }
        let (low, high) = (self.covered.lowest(), self.covered.highest());
        self.shared.cover(|_, coverage| {
            coverage.history.low = low;
            coverage.history.high = high;
            coverage.history.complete = last;
        });
    }

    /// Reads every stored row from `from` on (the lowest row a full channel
    /// left behind) and folds in the ones this build does not have.
    async fn catch_up(&mut self, src: &Sources, from: HistoryId) {
        let Some(history) = &src.history else {
            return;
        };
        let mut from = from;
        loop {
            let rows = match history
                .exchanges(ExchangePage::From(from), PAGE, REQUEST_COPY_CAP)
                .await
            {
                Ok(rows) => rows,
                Err(e) => {
                    tracing::warn!(error = %e, "entity graph: catch-up stopped");
                    return;
                }
            };
            let Some(last) = rows.last().map(|r| r.id.0) else {
                break;
            };
            let full = rows.len() == PAGE;
            let pending = self.stored(rows);
            self.cover_page(from.0, last, &pending);
            from = HistoryId(last.saturating_add(1));
            if !full {
                break;
            }
            tokio::task::yield_now().await;
        }
        let high = self.covered.highest();
        self.shared
            .cover(|_, coverage| coverage.history.high = high);
    }

    /// Makes the world mirror the asset tables (all of them: the event is
    /// coarse). The rows are read here; the plan, the chunked writes and the
    /// mirror check run on a blocking thread ([`apply_assets`]), which this
    /// task awaits before it does anything else to the world.
    async fn sync_assets(&mut self, src: &Sources) {
        // Every event noted so far was sent before the read below, so this
        // sync covers it.
        self.assets_wait.clear();
        #[cfg(test)]
        {
            self.asset_syncs += 1;
        }
        let Some(assets) = &src.assets else {
            return;
        };
        let rows = match AssetRows::read(assets).await {
            Ok(rows) => rows,
            Err(e) => {
                tracing::warn!(error = %e, "entity graph: asset sync failed");
                self.shared.cover(|_, coverage| coverage.assets = None);
                return;
            }
        };
        // Playtest J1: the Map's removal rules. Rows folded in under other
        // rules than these are thrown away with the world: the rebuild
        // reads history again through the new rules (a removal hides
        // rows, its undo lets them back).
        // Read only when the rules moved (QA: not the whole rule set on
        // every sync).
        let version = assets.removed_version();
        let removed_moved = if version == self.removed_version {
            false
        } else {
            match assets.removed_set().await {
                Ok(set) => {
                    self.removed_version = version;
                    let moved = set != *self.removed;
                    if moved {
                        self.removed = Arc::new(set);
                    }
                    moved && !self.covered.is_empty()
                }
                Err(e) => {
                    tracing::warn!(error = %e, "entity graph: Map removal rules not read");
                    false
                }
            }
        };
        let shared = Arc::clone(&self.shared);
        let stop = self.stop.clone();
        // The job writes for this task (see the module doc), through the
        // same path, so the overlay sees its changes.
        let overlay = self.overlay_shared();
        // What was applied before the sync is settled before it plans.
        self.settle_off().await;
        let scheduler = Arc::clone(&self.scheduler);
        let tap = self.tap.clone();
        let job = tokio::task::spawn_blocking(move || {
            apply_assets_with(
                &shared,
                &rows,
                ASSET_CHUNK,
                || !stop.is_cancelled(),
                |commands| {
                    let log = match &overlay {
                        Some(overlay) => overlay.apply(commands),
                        None => shared.apply(commands),
                    };
                    // The systems follow chunk by chunk (scope markers,
                    // technology): they only set components and relations,
                    // never keys, so the rest of the plan still holds.
                    settle_with(
                        &scheduler,
                        &shared,
                        overlay.as_deref(),
                        vec![log],
                        tap.as_ref(),
                        None,
                    );
                },
            )
        });
        match job.await {
            // Asset data went away (keys only grow): start over.
            Ok(AssetSync::Rebuild) => self.rebuild(),
            Ok(AssetSync::Applied { .. } | AssetSync::Stopped) if removed_moved => self.rebuild(),
            Ok(AssetSync::Applied { .. } | AssetSync::Stopped) => {}
            Err(e) => {
                // The job panicked or the runtime is going away. Whatever it
                // wrote, the part is not a checked mirror: readers ask the
                // store until the next sync.
                tracing::warn!(error = %e, "entity graph: asset sync did not finish");
                self.shared.cover(|_, coverage| coverage.assets = None);
            }
        }
    }

    /// Makes the world mirror the findings: changed ones are re-read, gone
    /// ones removed.
    async fn sync_findings(&mut self, src: &Sources) {
        let Some(store) = &src.findings else {
            return;
        };
        let generation = store.generation();
        let read = async {
            let listed = store
                .list(FindingsQuery {
                    limit: FINDINGS_CAP,
                    ..FindingsQuery::default()
                })
                .await?;
            let total = store.count(FindingsQuery::default()).await?;
            let (places, more) = store.owners(FINDINGS_CAP).await?;
            Ok::<_, hexe_core::findings::FindingsError>((listed, total, places, more))
        };
        let (listed, total, places, more) = match read.await {
            Ok(rows) => rows,
            Err(e) => {
                tracing::warn!(error = %e, "entity graph: findings sync failed");
                self.shared.cover(|_, coverage| coverage.findings = None);
                return;
            }
        };
        let places: HashMap<FindingId, FindingPlace> =
            places.into_iter().map(|p| (p.id, p)).collect();
        // Every row the list can show is mirrored, or the part is not exact
        // (an undecodable row, or more findings than one page).
        let mut exact = !more && u64::try_from(listed.len()).is_ok_and(|n| n == total);
        let listed_ids: HashSet<FindingId> = listed.iter().map(|s| s.id).collect();
        for summary in &listed {
            if self.finding_versions.get(&summary.id) == Some(&summary.version) {
                continue;
            }
            let finding = match store.get(summary.id).await {
                Ok(Some(finding)) => finding,
                Ok(None) | Err(_) => {
                    exact = false;
                    continue;
                }
            };
            let place = places.get(&summary.id);
            let rows = match place {
                Some(place) => row_places(src.history.as_ref(), place).await,
                None => Vec::new(),
            };
            let commands = self
                .shared
                .read(|world, _| feed::finding(world, &finding, place, &rows));
            self.apply(commands);
            self.finding_versions.insert(summary.id, summary.version);
        }
        let gone: Vec<FindingId> = self
            .finding_versions
            .keys()
            .filter(|id| !listed_ids.contains(id))
            .copied()
            .collect();
        for id in gone {
            let commands = self
                .shared
                .read(|world, _| feed::finding_removed(world, id));
            self.apply(commands);
            self.finding_versions.remove(&id);
        }
        // Every finding of the project may have changed (the first sync).
        self.settle_off().await;
        // The check reads; only setting the generation takes the write lock
        // (nothing else writes between the two: this task is the writer).
        let mirrored = exact
            && self
                .shared
                .read(|world, _| feed::findings_mirrored(world, &listed));
        self.shared
            .cover(|_, coverage| coverage.findings = mirrored.then_some(generation));
    }

    /// Makes the world's credentials the list the graph itself reads (the
    /// last-seen snapshot; never a secret).
    /// Folds the browser-observation store in (BX6, `feed::browser`):
    /// bounded by the store's caps, idempotent.
    fn sync_browser(&mut self, src: &Sources) {
        self.apply(feed::browser(&src.browser));
        self.settle();
    }

    fn sync_creds(&mut self, src: &Sources) {
        let creds = &src.creds;
        let commands = self.shared.read(|world, _| feed::credentials(world, creds));
        self.apply(commands);
        self.settle();
        self.shared.cover(|world, coverage| {
            coverage.creds = feed::credentials_mirrored(world, creds).then(|| creds.clone());
        });
    }
}

/// The endpoints of the history rows a finding's place lists (its origin
/// row, then its evidence rows); rows that are gone are left out.
async fn row_places(history: Option<&HistoryStore>, place: &FindingPlace) -> Vec<RowPlace> {
    let Some(history) = history else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for id in place.history.iter().chain(&place.evidence) {
        let Ok(Some(record)) = history.get(*id).await else {
            continue;
        };
        let request = record.request.as_bytes();
        let request = request.get(..request_cut(request)).unwrap_or(request);
        out.extend(feed::row_place(
            &record.summary.host,
            record.summary.port,
            request,
        ));
    }
    out
}

#[cfg(test)]
#[path = "world_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "world_overlay_tests.rs"]
mod overlay_tests;

#[cfg(test)]
#[path = "world_systems_tests.rs"]
mod systems_tests;

#[cfg(test)]
#[path = "world_notice_tests.rs"]
mod notice_tests;
