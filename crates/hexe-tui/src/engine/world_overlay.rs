//! The graph overlay in the engine (EG3, design §9): the saved part of the
//! world — tags, notes, plugin components and plugin relations — read when
//! the world task starts and written through as the world changes.
//!
//! - [`open`] opens the overlay's own connection on the project database,
//!   beside the other stores. A file whose overlay is newer than this build
//!   (or any other failure) leaves the overlay **unavailable with a
//!   reason**; the project and the rest of the graph are not affected.
//! - [`Overlay`] wraps every [`SharedWorld::apply`] of the world task: the
//!   change log goes through the core
//!   [`Tracker`](hexe_core::graph::overlay::Tracker), stored rows whose
//!   entity now exists are attached (a second, never-echoed apply), and the
//!   resulting row writes are handed to the writer task.
//! - The **writer task** owns the store handle. It joins queued batches
//!   into one transaction, in order, on the blocking pool.
//!
//! Locking: [`Overlay::apply`] is synchronous. It takes the tracker's mutex
//! (only the world's one writer ever does), then the world's write lock
//! once for the change and the rows it lets attach (readers see both or
//! neither), never across an `.await`, and hands the writes over with a
//! `try_send`: SQLite is never touched under either lock, and neither the
//! history insert task nor the UI thread ever waits for an overlay write.
//!
//! **A failed write is never dropped.** It is retried ([`RETRY`]); if it
//! still fails its rows are kept as a *backlog* (one op per row, the last
//! one wins, so it holds at most one entry per row the session touched),
//! the error is logged and the coverage's overlay part carries it
//! ([`OverlayLoad::write_error`]). The backlog is written ahead of the next
//! batch, every [`DEGRADED_RETRY`] while nothing new comes, and once more at
//! shutdown; the first success clears `write_error`. A full queue
//! ([`QUEUE`] batches: the disk is slow) does not drop a batch either: it
//! goes to an overflow list the writer takes after the queue, so the order
//! of writes to one row is kept. Nothing here panics, and neither ingest
//! nor the world task ever waits for the disk.
//!
//! **The last flush** (quit, project close). Once the world task has ended
//! ([`Status::close`]) the writer stops pausing between tries and gets
//! [`FINAL_TRIES`] more failed tries in all, each of which waits for the
//! database lock for the store's busy timeout. The caller waits for it
//! [`final_flush_wait`] (those tries and [`FINAL_SLACK`]), so a lock held
//! for about one busy timeout at quit loses nothing, while a writer with
//! nothing to write ends at once. What still cannot be saved is reported
//! with its row count (never its content) and as `write_error`.
//!
//! **Rows the tracker has not read** (a load a cap cut short; see "A row
//! is read before it is written" in [`hexe_core::graph::overlay`]). A
//! transaction that runs into one writes nothing and hands the row back.
//! The writer drops the group's writes to that row, lets the tracker take
//! the row in as a loaded one ([`read_late`]: the tracker's mutex, then the
//! world's write lock, as [`Overlay::apply`] does; no I/O under either) and
//! writes the group again with what the tracker now asks for, in one
//! transaction.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock, PoisonError};
use std::time::Duration;

use hexe_core::actions::replay::CancellationToken;
use hexe_core::graph::overlay::{
    Applied, GraphOverlayStore, Limits, StoredComponent, Tracker, WriteOp,
};
use hexe_core::graph::world::{ChangeLog, Commands, PersistRegistry};
use hexe_core::graph::{OverlayCover, OverlayLoad, SharedWorld};
use hexe_core::history::HistoryStore;
use tokio::sync::{mpsc, Notify};

/// Write batches that may wait for the writer task. Only tags, notes and
/// plugin data produce any, so this is far above what a session queues.
pub(super) const QUEUE: usize = 1024;
/// Most row writes joined into one transaction.
const WRITE_BATCH: usize = 2_000;
/// The pauses before a failed transaction is tried again.
const RETRY: [Duration; 3] = [
    Duration::from_millis(100),
    Duration::from_millis(500),
    Duration::from_secs(2),
];
/// How long a statement waits for the database lock (the history writer
/// holds it in short bursts).
const BUSY: Duration = Duration::from_secs(5);
/// How often a backlog of failed writes is tried again while nothing new
/// is queued.
const DEGRADED_RETRY: Duration = Duration::from_secs(30);
/// Failed tries the writer still makes once the world task has ended: the
/// one that waits out a lock, and one retry.
const FINAL_TRIES: u32 = 2;
/// What the last flush gets on top of its tries' lock waits (the
/// transactions themselves, late rows, scheduling).
const FINAL_SLACK: Duration = Duration::from_secs(1);
/// Most rounds of late rows one write goes through before it is kept as a
/// failed one (each round reads at least one more stored row).
const LATE_ROUNDS: usize = 32;

#[cfg(test)]
tokio::task_local! {
    /// A shorter lock wait for the overlay an engine started in this scope
    /// opens (tests of the last flush).
    pub(super) static TEST_BUSY: Duration;
}

/// How long the overlay's connection waits for the database lock.
fn busy() -> Duration {
    #[cfg(test)]
    if let Ok(busy) = TEST_BUSY.try_with(|busy| *busy) {
        return busy;
    }
    BUSY
}

/// How long a quit waits for the writer's last flush, from the moment the
/// world task has ended: [`FINAL_TRIES`] lock waits of `busy` each, and
/// [`FINAL_SLACK`]. Only a writer that has something to save uses any of it.
pub(super) fn final_flush_wait(busy: Duration) -> Duration {
    busy.saturating_mul(FINAL_TRIES).saturating_add(FINAL_SLACK)
}

/// The overlay store of a project, or why there is none.
pub(super) type Opened = Result<GraphOverlayStore, String>;

/// Opens the overlay beside `history`: in the same file, or in memory when
/// history itself is (no data directory, or a database that would not open).
pub(super) async fn open(history: Option<&HistoryStore>) -> Opened {
    let Some(history) = history else {
        return Err("no project database".to_owned());
    };
    let opened = match history.path() {
        Some(path) => open_file(path).await,
        None => GraphOverlayStore::open_in_memory().await,
    };
    opened.map_err(|e| {
        tracing::warn!(error = %e, "graph overlay unavailable; tags, notes and plugin data are not saved");
        e.to_string()
    })
}

async fn open_file(
    path: &Path,
) -> Result<GraphOverlayStore, hexe_core::graph::overlay::OverlayError> {
    GraphOverlayStore::open(path, busy()).await
}

/// The tracker, shared by the world's writer and (for late rows only) the
/// overlay's writer task.
type SharedTracker = Arc<StdMutex<Tracker>>;

/// What the world task and the writer task share about the overlay.
pub(super) struct Status {
    /// The store's lock wait (what [`final_flush_wait`] is derived from).
    busy: Duration,
    /// Cancelled when no more batches will come (the world task ended).
    closing: CancellationToken,
    /// Rows the writer has taken from the queue and not saved yet.
    holding: AtomicU64,
    /// The tracker, once the overlay is loaded.
    tracker: OnceLock<SharedTracker>,
    /// The coverage record's overlay part, kept here too because a rebuild
    /// resets the whole record.
    cover: StdMutex<OverlayLoad>,
    /// Batches handed to the writer.
    queued: AtomicU64,
    /// Batches the writer is done with (written, or kept in its backlog).
    done: AtomicU64,
    /// Rows of batches that did not fit the queue (folded per row, oldest
    /// batch first), and how many batches they came from.
    overflow: StdMutex<(Vec<WriteOp>, u64)>,
    /// Wakes the writer for the overflow list.
    overflow_wake: Notify,
    /// Rows the writer holds after a failed write.
    backlog: AtomicU64,
    /// Batches that found the queue full (tests read it).
    overflows: AtomicU64,
    /// Wakes the world task after the writer changed the world (a stored
    /// row read late), so its graph-changed notice goes out (EG5).
    pub(super) world_wake: Notify,
}

impl Default for Status {
    fn default() -> Self {
        Self {
            busy: busy(),
            closing: CancellationToken::new(),
            holding: AtomicU64::new(0),
            tracker: OnceLock::new(),
            cover: StdMutex::default(),
            queued: AtomicU64::new(0),
            done: AtomicU64::new(0),
            overflow: StdMutex::default(),
            overflow_wake: Notify::new(),
            backlog: AtomicU64::new(0),
            overflows: AtomicU64::new(0),
            world_wake: Notify::new(),
        }
    }
}

impl Status {
    /// No more batches will come: the writer makes its last tries without
    /// pausing. Returns how long to wait for it ([`final_flush_wait`]).
    pub(super) fn close(&self) -> Duration {
        self.closing.cancel();
        final_flush_wait(self.busy)
    }

    /// Rows that were not saved when the writer ended or was given up on.
    pub(super) fn unsaved(&self) -> u64 {
        self.holding
            .load(Ordering::Acquire)
            .max(self.backlog.load(Ordering::Acquire))
    }

    /// Batches handed to the writer that it has not dealt with.
    pub(super) fn waiting(&self) -> u64 {
        self.queued
            .load(Ordering::Acquire)
            .saturating_sub(self.done.load(Ordering::Acquire))
    }

    /// The last flush was given up on: recorded in the coverage.
    pub(super) fn gave_up(&self, shared: &SharedWorld) {
        self.degrade(
            shared,
            "changes could not be saved before shutdown".to_owned(),
        );
    }

    /// Rows the writer is trying to save right now (tests: the writer is
    /// parked on a locked database).
    #[cfg(test)]
    pub(super) fn holding(&self) -> u64 {
        self.holding.load(Ordering::Acquire)
    }

    /// True when every batch handed to the writer has been dealt with.
    #[cfg(test)]
    pub(super) fn idle(&self) -> bool {
        self.queued.load(Ordering::Acquire) == self.done.load(Ordering::Acquire)
    }

    /// Rows that failed to save and wait to be tried again.
    #[cfg(test)]
    pub(super) fn backlog(&self) -> u64 {
        self.backlog.load(Ordering::Acquire)
    }

    /// Batches that found the queue full.
    #[cfg(test)]
    pub(super) fn overflows(&self) -> u64 {
        self.overflows.load(Ordering::Acquire)
    }

    /// Records a failed write and shows it in the coverage.
    fn degrade(&self, shared: &SharedWorld, why: String) {
        self.set_error(shared, Some(why));
    }

    /// The backlog was saved: the overlay is current again.
    fn recover(&self, shared: &SharedWorld) {
        self.set_error(shared, None);
    }

    /// The tracker found more kept rows (a stored row read late, 1c of the
    /// EG5b fix): the coverage names them, so the card shows that those
    /// tags or notes are not saved and a next edit is refused.
    fn set_kept(&self, shared: &SharedWorld, kept: Arc<hexe_core::graph::KeptRows>) {
        let load = {
            let mut cover = self.cover.lock().unwrap_or_else(PoisonError::into_inner);
            if Arc::ptr_eq(&cover.kept_rows, &kept) {
                return;
            }
            cover.kept_rows = kept;
            cover.clone()
        };
        let touched = hexe_core::graph::ComponentMask::new()
            .with::<hexe_core::graph::world::components::Tags>()
            .with::<hexe_core::graph::world::components::Note>();
        shared.cover_announcing(&touched, |_, coverage| {
            coverage.overlay = OverlayCover::Loaded(load);
        });
    }

    fn set_error(&self, shared: &SharedWorld, why: Option<String>) {
        let load = {
            let mut cover = self.cover.lock().unwrap_or_else(PoisonError::into_inner);
            cover.write_error = why;
            cover.clone()
        };
        shared.cover(|_, coverage| coverage.overlay = OverlayCover::Loaded(load));
    }

    fn overflowing(&self) -> bool {
        !self
            .overflow
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .0
            .is_empty()
    }

    /// Takes the overflow list and how many batches it holds.
    fn take_overflow(&self) -> (Vec<WriteOp>, u64) {
        std::mem::take(&mut *self.overflow.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// The row one op writes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum RowId {
    Component(String, String),
    Relation(String, String, String),
}

fn row_of(op: &WriteOp) -> RowId {
    match op {
        WriteOp::ReadFirst { op, .. } => row_of(op),
        WriteOp::PutComponent { key, component, .. }
        | WriteOp::DeleteComponent { key, component } => {
            RowId::Component(key.clone(), component.clone())
        }
        WriteOp::PutRelation { from, kind, to } | WriteOp::DeleteRelation { from, kind, to } => {
            RowId::Relation(from.clone(), kind.clone(), to.clone())
        }
    }
}

/// Folds `ops` (in order) to one op per row, the last. Every plain op
/// writes exactly one row whatever that row held (an upsert, a delete, an
/// insert-or-ignore), so applying the result in one transaction leaves the
/// file as applying all of `ops` in order would. A read-first op only runs
/// when the row is what the tracker held **before the first** op on that
/// row, so the folded op keeps the first one's condition: after a plain op
/// none (that op would have written whatever was there), after a
/// read-first one that op's.
pub(super) fn coalesce(ops: Vec<WriteOp>) -> Vec<WriteOp> {
    let mut last: BTreeMap<RowId, WriteOp> = BTreeMap::new();
    for op in ops {
        let row = row_of(&op);
        let write = match op {
            WriteOp::ReadFirst { op, .. } if last.contains_key(&row) => *op,
            other => other,
        };
        let folded = match last.remove(&row) {
            Some(WriteOp::ReadFirst { held, .. }) => WriteOp::ReadFirst {
                op: Box::new(write),
                held,
            },
            Some(_) | None => write,
        };
        last.insert(row, folded);
    }
    last.into_values().collect()
}

/// Lets the tracker take in stored rows a write ran into (rows it had not
/// read), as loaded rows. Returns the writes that replace the ones the
/// writer dropped. Synchronous: the tracker's mutex, then the world's
/// write lock, never across an `.await`.
fn read_late(shared: &SharedWorld, status: &Status, rows: Vec<StoredComponent>) -> Vec<WriteOp> {
    let Some(tracker) = status.tracker.get() else {
        // No loaded overlay hands out read-first writes; nothing to redo.
        return Vec::new();
    };
    let mut tracker = tracker.lock().unwrap_or_else(PoisonError::into_inner);
    let mut changed = false;
    let ops = shared.with_world_noting(|world, touched| {
        let attach = tracker.read_late(world, rows);
        let log = attach.map(|commands| world.apply(commands));
        if let Some(log) = &log {
            touched.note_log(log);
            changed = log.changed();
        }
        tracker.finish(world, log.as_ref())
    });
    let kept = tracker.kept();
    drop(tracker);
    // A row read late may be one the tracker keeps untouched: a write to it
    // is skipped, so say so where the user looks (QA-EG5b-1 sweep).
    let before = status
        .cover
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .kept_rows
        .len();
    if kept.len() != before {
        tracing::warn!(
            kept = kept.len(),
            "graph overlay: a stored row read before a write is kept untouched; that change is not saved"
        );
        status.set_kept(shared, kept);
        changed = true;
    }
    if changed {
        status.world_wake.notify_one();
    }
    ops
}

/// One transaction for `ops`. When it runs into rows the tracker has not
/// read, nothing is written: the writes aimed at those rows are dropped
/// from `ops`, the tracker reads the rows and what it then asks for joins
/// `ops`, which is tried again at once.
async fn write_once(
    store: &GraphOverlayStore,
    ops: &mut Vec<WriteOp>,
    shared: &SharedWorld,
    status: &Status,
) -> Result<(), String> {
    let value_bytes = Limits::default().value_bytes;
    for _ in 0..LATE_ROUNDS {
        match store.apply_read_first(ops.clone(), value_bytes).await {
            Ok(Applied::Done(_)) => return Ok(()),
            Ok(Applied::Unread(rows)) => {
                tracing::info!(
                    rows = rows.len(),
                    "graph overlay: stored rows that had not been read are read before a write"
                );
                let found: Vec<RowId> = rows
                    .iter()
                    .map(|row| RowId::Component(row.key.clone(), row.component.clone()))
                    .collect();
                ops.retain(|op| !found.contains(&row_of(op)));
                ops.extend(read_late(shared, status, rows));
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("stored rows kept turning up unread".to_owned())
}

/// Writes `ops` in one transaction, with the [`RETRY`] pauses. Once the
/// queue is closing there are no pauses: a try that fails after that counts
/// against `late` ([`FINAL_TRIES`] in all), and one that was already under
/// way ends here so that its rows join the last group. The last error on
/// failure.
async fn write_with_retries(
    store: &GraphOverlayStore,
    ops: &mut Vec<WriteOp>,
    shared: &SharedWorld,
    status: &Status,
    late: &mut u32,
) -> Result<(), String> {
    let mut attempt = 0;
    loop {
        if *late >= FINAL_TRIES {
            return Err("the project database stayed locked".to_owned());
        }
        let closing = status.closing.is_cancelled();
        status.holding.store(ops.len() as u64, Ordering::Release);
        let e = match write_once(store, ops, shared, status).await {
            Ok(()) => {
                status.holding.store(0, Ordering::Release);
                return Ok(());
            }
            Err(e) => e,
        };
        if status.closing.is_cancelled() {
            *late += 1;
            if !closing || *late >= FINAL_TRIES {
                return Err(e);
            }
            tracing::warn!(error = %e, "graph overlay: the last write failed; trying once more");
            continue;
        }
        let Some(pause) = RETRY.get(attempt) else {
            return Err(e);
        };
        tracing::warn!(error = %e, attempt, "graph overlay: write failed; retrying");
        attempt += 1;
        tokio::select! {
            () = tokio::time::sleep(*pause) => {}
            () = status.closing.cancelled() => {}
        }
    }
}

/// The writer task: applies queued batches in order, each group in one
/// transaction, until every sender is gone and the queue is empty. A group
/// that keeps failing becomes the backlog (see the module documentation),
/// written ahead of the next group; at the end it is tried once more.
pub(super) async fn write_loop(
    store: GraphOverlayStore,
    mut rx: mpsc::Receiver<Vec<WriteOp>>,
    shared: Arc<SharedWorld>,
    status: Arc<Status>,
) {
    let mut backlog: Vec<WriteOp> = Vec::new();
    let mut closed = false;
    // Failed tries since the queue began to close.
    let mut late = 0u32;
    while !closed {
        let mut ops: Vec<WriteOp> = Vec::new();
        let mut batches = 0u64;
        if !status.overflowing() {
            // Wait for work: a batch, the overflow list, or (with a backlog)
            // the next retry.
            let degraded = !backlog.is_empty();
            let retry = async move {
                if degraded {
                    tokio::time::sleep(DEGRADED_RETRY).await;
                } else {
                    std::future::pending::<()>().await;
                }
            };
            tokio::select! {
                msg = rx.recv() => match msg {
                    Some(batch) => {
                        ops = batch;
                        batches = 1;
                    }
                    None => closed = true,
                },
                () = status.overflow_wake.notified() => {}
                () = retry => {}
            }
        }
        // Join what else is queued. The overflow list is newer than every
        // queued batch (nothing is queued while it is non-empty), so it is
        // taken only once the queue is empty.
        let mut drained = closed;
        while !closed && ops.len() < WRITE_BATCH {
            match rx.try_recv() {
                Ok(more) => {
                    ops.extend(more);
                    batches += 1;
                }
                Err(mpsc::error::TryRecvError::Empty) => {
                    drained = true;
                    break;
                }
                Err(mpsc::error::TryRecvError::Disconnected) => {
                    drained = true;
                    closed = true;
                    break;
                }
            }
        }
        if drained {
            let (more, count) = status.take_overflow();
            ops.extend(more);
            batches += count;
        }
        if closed {
            // However the queue closed (a world task that ended by
            // itself too), these are the last tries.
            status.closing.cancel();
        }
        let degraded = !backlog.is_empty();
        let mut group = if degraded {
            let mut all = std::mem::take(&mut backlog);
            all.extend(ops);
            coalesce(all)
        } else {
            ops
        };
        if !group.is_empty() {
            match write_with_retries(&store, &mut group, &shared, &status, &mut late).await {
                Ok(()) => {
                    if degraded {
                        tracing::info!(
                            rows = group.len(),
                            "graph overlay: the changes that had failed to save are saved"
                        );
                        status.recover(&shared);
                    }
                    status.backlog.store(0, Ordering::Release);
                }
                Err(e) => {
                    if closed {
                        tracing::error!(
                            error = %e,
                            rows = group.len(),
                            "graph overlay: changes could not be saved before shutdown"
                        );
                    } else {
                        tracing::error!(
                            error = %e,
                            rows = group.len(),
                            "graph overlay: a write failed; the changes are kept and tried again"
                        );
                    }
                    status.backlog.store(group.len() as u64, Ordering::Release);
                    status.holding.store(0, Ordering::Release);
                    backlog = group;
                    status.degrade(&shared, e);
                }
            }
        }
        status.done.fetch_add(batches, Ordering::AcqRel);
    }
}

/// The overlay of a running world task.
pub(super) struct Overlay {
    shared: Arc<SharedWorld>,
    /// Locked by the world's one writer and, for a late row, by the
    /// overlay's writer task; always in synchronous sections, always before
    /// the world's lock.
    tracker: SharedTracker,
    tx: mpsc::Sender<Vec<WriteOp>>,
    status: Arc<Status>,
    /// What attaching the stored rows at load changed (nothing in an empty
    /// world), until the world task hands it to the systems.
    load_log: StdMutex<Option<ChangeLog>>,
}

impl Overlay {
    /// The change log of the load's attach, once.
    pub(super) fn take_load_log(&self) -> Option<ChangeLog> {
        self.load_log
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    /// Reads the stored rows and starts tracking `shared`. On a failed read
    /// the overlay is unavailable for the session: the reason is returned.
    pub(super) async fn load(
        store: &GraphOverlayStore,
        shared: Arc<SharedWorld>,
        tx: mpsc::Sender<Vec<WriteOp>>,
        status: Arc<Status>,
    ) -> Result<Self, String> {
        let loaded = store.load(Limits::default()).await.map_err(|e| {
            tracing::warn!(error = %e, "graph overlay could not be read; it is off for this session");
            e.to_string()
        })?;
        let truncated = loaded.truncated;
        let skipped = loaded.skipped;
        if truncated {
            tracing::warn!("graph overlay: more rows than one load reads; the rest stay on disk");
        }
        let mut tracker = Tracker::new(PersistRegistry::builtin());
        // The world task loads before it builds, so the world is empty and
        // every row waits; a non-empty world is handled all the same.
        let (ops, load_log) = shared.with_world_noting(|world, touched| {
            let attach = tracker.install(world, loaded);
            let log = attach.map(|commands| world.apply(commands));
            if let Some(log) = &log {
                touched.note_log(log);
            }
            (tracker.finish(world, log.as_ref()), log)
        });
        let stats = tracker.stats();
        *status.cover.lock().unwrap_or_else(PoisonError::into_inner) = OverlayLoad {
            components: stats.components,
            relations: stats.relations,
            kept: stats.frozen + stats.unknown + stats.invalid + skipped,
            truncated,
            write_error: None,
            kept_rows: tracker.kept(),
        };
        let tracker = Arc::new(StdMutex::new(tracker));
        // One overlay per status: a second `set` cannot happen, and would
        // only leave late rows to the first tracker.
        let _ = status.tracker.set(Arc::clone(&tracker));
        let overlay = Self {
            shared,
            tracker,
            tx,
            status,
            load_log: StdMutex::new(load_log),
        };
        overlay.cover();
        overlay.send(ops);
        Ok(overlay)
    }

    /// Writes the overlay part of the coverage record.
    fn cover(&self) {
        let load = self
            .status
            .cover
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        self.shared
            .cover(|_, coverage| coverage.overlay = OverlayCover::Loaded(load));
    }

    /// Hands a batch to the writer task without waiting. When the queue is
    /// full (or has overflowed already) the batch joins the overflow list,
    /// which the writer takes after every batch queued before it: never
    /// dropped, never reordered.
    fn send(&self, ops: Vec<WriteOp>) {
        if ops.is_empty() {
            return;
        }
        self.status.queued.fetch_add(1, Ordering::AcqRel);
        let mut overflow = self
            .status
            .overflow
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let ops = if overflow.0.is_empty() {
            match self.tx.try_send(ops) {
                Ok(()) => return,
                Err(mpsc::error::TrySendError::Full(ops)) => {
                    tracing::warn!(
                        "graph overlay: the write queue is full; changes wait in memory"
                    );
                    ops
                }
                Err(mpsc::error::TrySendError::Closed(_)) => {
                    // Only once the writer has ended: nothing can be saved.
                    drop(overflow);
                    self.status.done.fetch_add(1, Ordering::AcqRel);
                    tracing::error!("graph overlay: the writer is gone; a change was not saved");
                    self.status
                        .degrade(&self.shared, "the overlay writer stopped".to_owned());
                    return;
                }
            }
        } else {
            ops
        };
        // Folded per row, so a stalled disk cannot make the list grow past
        // one entry per row this session touched.
        let mut list = std::mem::take(&mut overflow.0);
        list.extend(ops);
        overflow.0 = coalesce(list);
        overflow.1 += 1;
        drop(overflow);
        self.status.overflows.fetch_add(1, Ordering::AcqRel);
        self.status.overflow_wake.notify_one();
    }

    /// Applies `commands` to the world and keeps the overlay in step: the
    /// one way the world task (and its blocking asset job) writes the world.
    pub(super) fn apply(&self, commands: Commands) -> ChangeLog {
        let mut tracker = self.tracker.lock().unwrap_or_else(PoisonError::into_inner);
        // One write lock for the change and the rows it lets attach, so no
        // reader ever sees an entity without its saved data (QA, EG3: a
        // reader between two applies saw a returning endpoint without its
        // note). The tracker's part is bookkeeping only, bounded by the
        // batch: no I/O under the lock.
        let (log, ops) = self.shared.with_world_noting(|world, touched| {
            let log = world.apply(commands);
            touched.note_log(&log);
            if !tracker.wants(&log) {
                return (log, Vec::new());
            }
            let attach = tracker.observe(world, &log);
            // Stored rows whose entity appeared: loading them is not a
            // change to save, so this log goes to `finish`, never back to
            // `observe`.
            let attached = attach.map(|commands| world.apply(commands));
            if let Some(attached) = &attached {
                touched.note_log(attached);
            }
            let ops = tracker.finish(world, attached.as_ref());
            // The caller gets both applies as one log (EG4): the systems
            // must see a stored tag or note arrive like any other change.
            let log = match attached {
                Some(attached) => ChangeLog::join(vec![log, attached]),
                None => log,
            };
            (log, ops)
        });
        drop(tracker);
        self.send(ops);
        log
    }

    /// The world was thrown away for a rebuild: every stored row waits for
    /// its entity again (from memory; nothing is read or written).
    pub(super) fn reset(&self) {
        self.tracker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .reset();
        self.cover();
    }
}
