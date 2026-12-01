//! [`HistoryRecorder`]: batches engine events into history transactions.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::time::{Duration, SystemTime};

use tokio::sync::{broadcast, mpsc};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::{
    HistoryError, HistoryEvent, HistoryId, HistoryOutcome, HistoryResult, HistoryStore,
    HistorySummary, NewEntry, NewWsMessage,
};
use crate::net::Scheme;
use crate::websocket::{WsClosed, WsMessage};
use crate::EngineEvent;

/// Open WebSocket connections remembered (exchange id → upgrade row).
/// Each is forgotten when its relay reports closing; past this many the
/// oldest are forgotten (their later messages are then not recorded).
const MAX_WS_LINKS: usize = 4096;

/// Result of a non-blocking receive.
#[derive(Debug)]
pub enum TryRecv {
    /// An event was ready.
    Event(EngineEvent),
    /// Nothing queued right now.
    Empty,
    /// Every sender is gone and the queue is drained.
    Closed,
}

/// A channel the recorder can consume: implemented for bounded and unbounded
/// `tokio::sync::mpsc` receivers of [`EngineEvent`].
pub trait EventSource: Send + 'static {
    /// Waits for the next event; `None` once closed and drained.
    fn recv(&mut self) -> impl Future<Output = Option<EngineEvent>> + Send;
    /// Takes an event if one is queued.
    fn try_recv(&mut self) -> TryRecv;
}

impl EventSource for mpsc::Receiver<EngineEvent> {
    fn recv(&mut self) -> impl Future<Output = Option<EngineEvent>> + Send {
        mpsc::Receiver::recv(self)
    }

    fn try_recv(&mut self) -> TryRecv {
        match mpsc::Receiver::try_recv(self) {
            Ok(e) => TryRecv::Event(e),
            Err(mpsc::error::TryRecvError::Empty) => TryRecv::Empty,
            Err(mpsc::error::TryRecvError::Disconnected) => TryRecv::Closed,
        }
    }
}

impl EventSource for mpsc::UnboundedReceiver<EngineEvent> {
    fn recv(&mut self) -> impl Future<Output = Option<EngineEvent>> + Send {
        mpsc::UnboundedReceiver::recv(self)
    }

    fn try_recv(&mut self) -> TryRecv {
        match mpsc::UnboundedReceiver::try_recv(self) {
            Ok(e) => TryRecv::Event(e),
            Err(mpsc::error::TryRecvError::Empty) => TryRecv::Empty,
            Err(mpsc::error::TryRecvError::Disconnected) => TryRecv::Closed,
        }
    }
}

/// Batching settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecorderConfig {
    /// Most rows per transaction.
    pub max_batch: usize,
    /// Longest a row waits for its batch to fill before it is committed.
    pub max_delay: Duration,
    /// Retries of a batch that failed with [`HistoryError::Locked`]. After
    /// a batch is lost the recorder is degraded: the next batches take
    /// everything queued and are tried once, until a commit succeeds.
    pub lock_retries: u32,
    /// First retry delay (doubles each retry).
    pub retry_backoff: Duration,
}

impl Default for RecorderConfig {
    fn default() -> Self {
        Self {
            max_batch: 256,
            max_delay: Duration::from_millis(50),
            lock_retries: 3,
            retry_backoff: Duration::from_millis(100),
        }
    }
}

/// Counters reported when the recorder exits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RecorderStats {
    /// Events received (of any kind).
    pub received: u64,
    /// Rows committed.
    pub recorded: u64,
    /// Rows lost because a batch could not be committed.
    pub failed: u64,
    /// Transactions committed.
    pub batches: u64,
}

/// A running recorder task. It records every
/// [`EngineEvent::ProxyExchange`], every [`EngineEvent::ProxyError`] that
/// carries a request (as a `Failed` row), and every
/// [`EngineEvent::WsMessage`] (linked to its upgrade row), and ignores
/// other events.
#[derive(Debug)]
pub struct HistoryRecorder {
    task: JoinHandle<RecorderStats>,
    stop: CancellationToken,
}

impl HistoryRecorder {
    /// Starts recording events from `rx` into `store` with default batching.
    /// Returns the handle and a subscription to the store's change events.
    pub fn spawn<R: EventSource>(
        store: HistoryStore,
        rx: R,
    ) -> (Self, broadcast::Receiver<HistoryEvent>) {
        Self::spawn_with(store, rx, RecorderConfig::default())
    }

    /// [`HistoryRecorder::spawn`] with explicit batching settings. Must be
    /// called within a tokio runtime.
    pub fn spawn_with<R: EventSource>(
        store: HistoryStore,
        rx: R,
        config: RecorderConfig,
    ) -> (Self, broadcast::Receiver<HistoryEvent>) {
        let events = store.subscribe();
        let stop = CancellationToken::new();
        let task = tokio::spawn(run(store, rx, config, stop.clone()));
        (Self { task, stop }, events)
    }

    /// True once the task has exited.
    pub fn is_finished(&self) -> bool {
        self.task.is_finished()
    }

    /// Waits for the recorder to exit (after every sender is dropped and the
    /// remaining rows are flushed).
    pub async fn join(self) -> HistoryResult<RecorderStats> {
        self.task
            .await
            .map_err(|e| HistoryError::Worker(e.to_string()))
    }

    /// Stops the recorder: everything already queued is recorded, then it
    /// exits.
    pub async fn shutdown(self) -> HistoryResult<RecorderStats> {
        self.stop.cancel();
        self.join().await
    }
}

/// Recorder state for one run.
struct Recorder {
    store: HistoryStore,
    config: RecorderConfig,
    batch: Vec<NewEntry>,
    /// WebSocket messages and closes, stored after `batch` (which holds
    /// their upgrade rows when they arrived together).
    ws: Vec<WsMessage>,
    ws_closed: Vec<WsClosed>,
    /// Open WebSocket connections: exchange id → (upgrade row, URL).
    ws_links: BTreeMap<u64, (HistoryId, String)>,
    stats: RecorderStats,
    /// The last batch was lost. Until a commit succeeds, batches take
    /// everything queued (no `max_batch` cap) and are tried once, so a
    /// database that stays locked costs one busy timeout per drain instead
    /// of one per 256 rows: the queue (and memory) cannot grow without
    /// bound and shutdown does not stall for minutes.
    degraded: bool,
    /// Stored pending rows (CQ-5): exchange id → the row its end completes.
    pending_rows: BTreeMap<u64, HistoryId>,
    /// Ends of stored pending rows, applied after `batch`.
    ends: Vec<(HistoryId, NewEntry)>,
    /// Pending rows still in `batch`: exchange id → index in it.
    batch_pending: HashMap<u64, usize>,
}

/// Most pending rows remembered; past it the oldest's end is recorded as a
/// row of its own (and the pending row is closed at the next open).
const MAX_PENDING_ROWS: usize = 8192;

impl Recorder {
    /// Queues the end of an exchange: in place of its pending row when
    /// there is one (still in the batch, or stored), else as a new row.
    /// `keep_start`: the entry does not know when the exchange began (an
    /// error event), so a pending row's start time is kept.
    fn end(&mut self, mut entry: NewEntry, keep_start: bool) {
        let Some(x) = entry.exchange_id else {
            self.batch.push(entry);
            return;
        };
        // By index, not by scanning: a degraded recorder's batch holds
        // everything queued (QA-CQ4-8).
        let queued = self
            .batch_pending
            .remove(&x)
            .and_then(|at| self.batch.get_mut(at));
        if let Some(slot) = queued {
            // Announced and ended within one batch: one plain row.
            if keep_start {
                entry.started = slot.started;
                entry.listener_port = slot.listener_port;
            }
            *slot = entry;
        } else if let Some(id) = self.pending_rows.remove(&x) {
            self.ends.push((id, entry));
        } else {
            self.batch.push(entry);
        }
    }

    /// Queues a pending row, remembering where it is in the batch.
    fn announce(&mut self, entry: NewEntry) {
        if let Some(x) = entry.exchange_id {
            self.batch_pending.insert(x, self.batch.len());
        }
        self.batch.push(entry);
    }

    /// Completes the stored pending rows whose exchanges ended. A lock
    /// failure is retried with the batches' backoff (QA-CQ4-9: the answer
    /// is in hand, a busy database must not cost it); an end that still
    /// fails is lost like a batch (counted, announced, the recorder
    /// degraded) and its row is closed as interrupted at the next open.
    async fn flush_ends(&mut self) {
        for (id, entry) in std::mem::take(&mut self.ends) {
            let mut delay = self.config.retry_backoff;
            let mut attempt = 0;
            let retries = if self.degraded {
                0
            } else {
                self.config.lock_retries
            };
            loop {
                match self.store.complete(id, entry.clone()).await {
                    Ok(Some(summary)) => {
                        self.stats.recorded += 1;
                        self.link(std::slice::from_ref(&summary));
                        break;
                    }
                    // Deleted while it was pending: it stays deleted.
                    Ok(None) => break,
                    Err(e) if e.is_locked() && attempt < retries => {
                        attempt += 1;
                        tracing::debug!(row = id.0, attempt, "history locked; retrying an end");
                        tokio::time::sleep(delay).await;
                        delay = delay.saturating_mul(2);
                    }
                    Err(e) => {
                        self.degraded = true;
                        self.stats.failed += 1;
                        tracing::warn!(row = id.0, error = %e, "pending history row not completed");
                        self.store.notify(HistoryEvent::IngestFailed {
                            count: 1,
                            error: e.to_string(),
                        });
                        break;
                    }
                }
            }
        }
    }

    /// Rows per batch right now.
    fn batch_cap(&self, max_batch: usize) -> usize {
        if self.degraded {
            usize::MAX
        } else {
            max_batch
        }
    }

    /// Rows waiting for the next flush.
    fn pending(&self) -> usize {
        self.batch.len() + self.ws.len() + self.ws_closed.len() + self.ends.len()
    }

    fn accept(&mut self, event: EngineEvent) {
        self.stats.received += 1;
        match event {
            EngineEvent::ProxyExchange(x) => self.end(NewEntry::from_exchange(*x), false),
            EngineEvent::ProxyPending(x) => self.announce(NewEntry::pending(*x)),
            EngineEvent::WsMessage(m) => self.ws.push(*m),
            EngineEvent::WsClosed(c) => self.ws_closed.push(*c),
            EngineEvent::ProxyError(e) => {
                if let Some(entry) = NewEntry::from_proxy_error(*e, SystemTime::now()) {
                    self.end(entry, true);
                }
            }
            _ => {}
        }
    }

    /// Remembers the upgrade rows among `stored` for their messages, and
    /// the pending rows for their ends.
    fn link(&mut self, stored: &[HistorySummary]) {
        for s in stored {
            if s.outcome == HistoryOutcome::Pending {
                if let Some(x) = s.exchange_id {
                    self.pending_rows.insert(x, s.id);
                    while self.pending_rows.len() > MAX_PENDING_ROWS {
                        self.pending_rows.pop_first();
                    }
                }
                continue;
            }
            if s.outcome != HistoryOutcome::Upgraded {
                continue;
            }
            let Some(x) = s.exchange_id else { continue };
            let scheme = if s.scheme == Scheme::Https {
                "wss"
            } else {
                "ws"
            };
            let origin = s.origin();
            let rest = origin.split_once("://").map_or(origin.as_str(), |(_, r)| r);
            let sep = if s.url.starts_with('/') { "" } else { "/" };
            let url = format!("{scheme}://{rest}{sep}{}", s.url);
            self.ws_links.insert(x, (s.id, url));
            while self.ws_links.len() > MAX_WS_LINKS {
                self.ws_links.pop_first();
            }
        }
    }

    /// Stores queued WebSocket messages and closes (after their upgrade
    /// rows). A failure loses them (counted like lost rows); messages of
    /// connections without a known upgrade row are not recorded.
    async fn flush_ws(&mut self) {
        let msgs = std::mem::take(&mut self.ws);
        let closed = std::mem::take(&mut self.ws_closed);
        let rows: Vec<NewWsMessage> = msgs
            .into_iter()
            .filter_map(|m| {
                let (entry, url) = self.ws_links.get(&m.exchange.0)?.clone();
                Some(NewWsMessage {
                    entry,
                    url,
                    message: m,
                })
            })
            .collect();
        if !rows.is_empty() {
            let count = rows.len();
            match self.store.ws_insert(rows).await {
                Ok(_) => self.stats.recorded += count as u64,
                Err(e) => {
                    self.stats.failed += count as u64;
                    tracing::warn!(rows = count, error = %e, "websocket batch lost");
                    self.store.notify(HistoryEvent::IngestFailed {
                        count,
                        error: e.to_string(),
                    });
                }
            }
        }
        for c in closed {
            if let Some((entry, _)) = self.ws_links.remove(&c.exchange.0) {
                if let Err(e) = self.store.ws_closed(entry, c.time, c.error).await {
                    tracing::debug!(error = %e, "websocket close not stored");
                }
            }
        }
    }

    /// Commits the current batch, retrying lock failures with backoff.
    async fn flush(&mut self) {
        self.flush_entries().await;
        if !self.ends.is_empty() {
            self.flush_ends().await;
        }
        if !self.ws.is_empty() || !self.ws_closed.is_empty() {
            self.flush_ws().await;
        }
    }

    async fn flush_entries(&mut self) {
        if self.batch.is_empty() {
            return;
        }
        let rows = std::mem::take(&mut self.batch);
        self.batch_pending.clear();
        let count = rows.len();
        let mut delay = self.config.retry_backoff;
        let mut attempt = 0;
        let retries = if self.degraded {
            0
        } else {
            self.config.lock_retries
        };
        loop {
            match self.store.insert(rows.clone()).await {
                Ok(stored) => {
                    self.link(&stored);
                    self.degraded = false;
                    self.stats.recorded += count as u64;
                    self.stats.batches += 1;
                    return;
                }
                Err(e) if e.is_locked() && attempt < retries => {
                    attempt += 1;
                    tracing::debug!(rows = count, attempt, "history batch locked; retrying");
                    tokio::time::sleep(delay).await;
                    delay = delay.saturating_mul(2);
                }
                Err(e) => {
                    self.degraded = true;
                    self.stats.failed += count as u64;
                    tracing::warn!(rows = count, error = %e, "history batch lost");
                    self.store.notify(HistoryEvent::IngestFailed {
                        count,
                        error: e.to_string(),
                    });
                    return;
                }
            }
        }
    }
}

async fn run<R: EventSource>(
    store: HistoryStore,
    mut rx: R,
    config: RecorderConfig,
    stop: CancellationToken,
) -> RecorderStats {
    let max_batch = config.max_batch.max(1);
    let mut rec = Recorder {
        store,
        config,
        batch: Vec::new(),
        ws: Vec::new(),
        ws_closed: Vec::new(),
        ws_links: BTreeMap::new(),
        stats: RecorderStats::default(),
        degraded: false,
        pending_rows: BTreeMap::new(),
        ends: Vec::new(),
        batch_pending: HashMap::new(),
    };
    let mut stopping = false;
    'outer: loop {
        // Wait for the first row of a batch.
        if !stopping {
            tokio::select! {
                biased;
                ev = rx.recv() => match ev {
                    Some(ev) => rec.accept(ev),
                    None => break 'outer,
                },
                () = stop.cancelled() => stopping = true,
            }
        }
        if stopping {
            // Drain what is queued now, in batches, then exit.
            loop {
                match rx.try_recv() {
                    TryRecv::Event(ev) => {
                        rec.accept(ev);
                        if rec.pending() >= rec.batch_cap(max_batch) {
                            rec.flush().await;
                        }
                    }
                    TryRecv::Empty | TryRecv::Closed => break 'outer,
                }
            }
        }
        if rec.pending() == 0 {
            continue;
        }
        // Fill until the batch is full or the oldest row has waited long
        // enough.
        let deadline = Instant::now() + rec.config.max_delay;
        let mut closed = false;
        while rec.pending() < rec.batch_cap(max_batch) {
            match rx.try_recv() {
                TryRecv::Event(ev) => rec.accept(ev),
                TryRecv::Closed => {
                    closed = true;
                    break;
                }
                TryRecv::Empty => {
                    tokio::select! {
                        biased;
                        ev = rx.recv() => match ev {
                            Some(ev) => rec.accept(ev),
                            None => {
                                closed = true;
                                break;
                            }
                        },
                        () = tokio::time::sleep_until(deadline) => break,
                        () = stop.cancelled(), if !stopping => {
                            stopping = true;
                            break;
                        }
                    }
                }
            }
        }
        rec.flush().await;
        if closed {
            break;
        }
    }
    rec.flush().await;
    tracing::debug!(
        received = rec.stats.received,
        recorded = rec.stats.recorded,
        failed = rec.stats.failed,
        batches = rec.stats.batches,
        "history recorder stopped"
    );
    rec.stats
}
