//! Which request carried which Oracle payload (the Signals view: a hit leads
//! back to the request that planted it).
//!
//! [`PlantedRecorder`] is one more [`InsertObserver`] of the history store:
//! every sender already records its requests there, so nothing is sent and no
//! send path changes. It looks for the project's own payload ids in the raw
//! request bytes and queues a [`Planting`] for the Oracle store.
//!
//! It is also the clients' [`SendObserver`]: most rows are stored when the
//! answer is in, and a target may fetch the payload before it answers. Until
//! a link is written the request is in [`PlantedRecorder::unlinked`], so that
//! no hit is put down to the request before it.
//!
//! # Decisions
//!
//! - **One pattern per Oracle client**, not per payload: an id starts with its
//!   client's 20-character correlation id, so a Ritual run with tens of
//!   thousands of payloads never rebuilds the matcher ([`KnownClients`]).
//! - **A send never waits.** The observer runs after the row is committed and
//!   only does a `try_send`; one task writes in batches. What does not fit the
//!   queue is counted as dropped ([`PlantedTotals`]), never waited for.
//! - Scanner probes are left out: their hits belong to their scan (Jobs). The
//!   exception is a payload that has a link already: a probe that repeats it
//!   can be behind its next hit.
//! - The stored path has its **query values removed** ([`redact_path`]): they
//!   may be secrets, and the row itself stays in the history.
//! - A payload is found as it was sent. One the sender encoded (base64, a
//!   case-changing filter is fine) is not recognised.

use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aho_corasick::AhoCorasick;
use tokio::sync::{mpsc, oneshot};

use super::payload::{CORRELATION_LEN, ID_LEN};
use super::store::OastStore;
use super::PayloadId;
use crate::canary::HitExchange;
use crate::history::{HistoryId, HistoryOutcome, InsertObserver, ToolSource};
use crate::net::{SendObserver, Target};

#[path = "planted_sends.rs"]
mod sends;

use sends::Sends;
pub use sends::Unlinked;

/// Most different payloads recorded for one request.
pub const MAX_PER_REQUEST: usize = 64;
/// Newest requests kept for one payload.
pub const MAX_PER_PAYLOAD: usize = 64;
/// Most links kept in a project.
pub const MAX_LINKS: usize = 50_000;
/// Plantings queued for the writer; more are dropped (and counted).
const QUEUE: usize = 8192;
/// Most plantings written in one transaction.
const BATCH: usize = 1024;
/// Longest stored path (chars).
const MAX_PATH_CHARS: usize = 200;

/// One request that carried a payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planting {
    /// The payload.
    pub payload: PayloadId,
    /// The history row. The row may be gone: check it with [`carries`]
    /// before showing it.
    pub entry: HistoryId,
    /// The tool that sent it.
    pub source: ToolSource,
    /// Request method (target text, one line).
    pub method: String,
    /// `host[:port]` it went to (target text, one line).
    pub host: String,
    /// Path with its query values removed (target text, one line).
    pub path: String,
    /// When the request started.
    pub at: SystemTime,
    /// Where the id first stands in the raw request.
    pub span: Range<usize>,
    /// It was answered with a 407 that the upstream proxy or the target may
    /// have written: whether the target got it is not known.
    pub refused: bool,
}

impl Planting {
    /// Whether the request went *to* the payload's own host: HEXE opened the
    /// address itself, so this is no planting (it feeds the self-trigger
    /// guard, see [`crate::canary::pairing::self_triggered`]).
    pub fn is_own_load(&self) -> bool {
        self.host
            .to_ascii_lowercase()
            .contains(self.payload.as_str())
    }
}

/// How complete the recorded links are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PlantedTotals {
    /// Links dropped by a cap (or a full queue) since recording began.
    pub dropped: u64,
    /// When this project began to record them (`None`: unknown).
    pub since: Option<SystemTime>,
}

/// The correlation ids of a project's Oracle clients, old and current.
#[derive(Debug, Default)]
pub struct KnownClients(RwLock<Known>);

#[derive(Debug, Default)]
struct Known {
    ids: HashSet<String>,
    matcher: Option<AhoCorasick>,
}

impl KnownClients {
    /// Learns the client of `payload` (cheap when it is known already).
    pub fn learn(&self, payload: &PayloadId) {
        self.learn_all([payload.correlation().to_owned()]);
    }

    /// Learns `correlations`; anything that is not a correlation id is
    /// ignored.
    pub fn learn_all(&self, correlations: impl IntoIterator<Item = String>) {
        let fresh: Vec<String> = {
            let known = self.0.read().unwrap_or_else(PoisonError::into_inner);
            correlations
                .into_iter()
                .filter(|c| {
                    c.len() == CORRELATION_LEN
                        && c.bytes().all(|b| b.is_ascii_alphanumeric())
                        && !known.ids.contains(c)
                })
                .collect()
        };
        if fresh.is_empty() {
            return;
        }
        let mut known = self.0.write().unwrap_or_else(PoisonError::into_inner);
        known.ids.extend(fresh);
        let built = AhoCorasick::builder()
            .ascii_case_insensitive(true)
            .build(&known.ids);
        match built {
            Ok(m) => known.matcher = Some(m),
            Err(e) => {
                tracing::warn!(target: "hexe::oast", error = %e, "payload matcher not built");
            }
        }
    }

    /// The payload ids in `bytes`, each once with its first position, in
    /// order; and how many different ones past [`MAX_PER_REQUEST`] were left
    /// out.
    pub fn find(&self, bytes: &[u8]) -> (Vec<(PayloadId, Range<usize>)>, usize) {
        let known = self.0.read().unwrap_or_else(PoisonError::into_inner);
        let Some(matcher) = known.matcher.as_ref() else {
            return (Vec::new(), 0);
        };
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        let mut over = 0;
        for m in matcher.find_iter(bytes) {
            let span = m.start()..m.start().saturating_add(ID_LEN);
            let Some(id) = bytes
                .get(span.clone())
                .and_then(|b| std::str::from_utf8(b).ok())
                .and_then(|s| PayloadId::parse(s).ok())
            else {
                continue;
            };
            if !seen.insert(id.clone()) {
                continue;
            }
            if out.len() < MAX_PER_REQUEST {
                out.push((id, span));
            } else {
                over += 1;
            }
        }
        (out, over)
    }
}

/// Where `request` carries `payload` (ASCII case-insensitive), if it does.
/// A stored link is followed only when this finds the payload, so it can
/// never lead to a different request.
pub fn carries(request: &[u8], payload: &PayloadId) -> Option<Range<usize>> {
    let needle = payload.as_str().as_bytes();
    request
        .windows(needle.len())
        .position(|w| w.eq_ignore_ascii_case(needle))
        .map(|start| start..start + needle.len())
}

/// `path` for display outside the project's history: query values become
/// `…` (their names stay), control and invisible characters are replaced,
/// the rest is capped.
pub fn redact_path(path: &str) -> String {
    let path = path.split('#').next().unwrap_or_default();
    let shown = match path.split_once('?') {
        None => path.to_owned(),
        Some((head, query)) => {
            let names: Vec<String> = query
                .split('&')
                .map(|pair| match pair.split_once('=') {
                    Some((name, _)) => format!("{name}=…"),
                    // No name: the whole of it may be the value.
                    None if pair.is_empty() => String::new(),
                    None => "…".to_owned(),
                })
                .collect();
            format!("{head}?{}", names.join("&"))
        }
    };
    super::store::one_line(&shown, MAX_PATH_CHARS)
}

/// What the writer task gets.
enum Msg {
    /// A link, and the sends it tells of.
    Row(Box<Planting>, Vec<u64>),
    /// The request of a row linked while it was pending was refused.
    Refused(HistoryId),
    Flush(oneshot::Sender<()>),
}

/// The history observer that records plantings. Cheap to clone.
#[derive(Clone)]
pub struct PlantedRecorder(Arc<Recorder>);

struct Recorder {
    /// Where links go now (`None`: Oracle never started).
    to: RwLock<Option<Attached>>,
    /// Writers of stores attached before, until they have written the rest.
    earlier: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    /// Dropped here and not yet added to the stored count.
    dropped: Arc<AtomicU64>,
    /// Changes of the links and of `sends` so far.
    written: Arc<AtomicU64>,
    /// Requests no link tells of yet.
    sends: Arc<Sends>,
    /// Rows linked while they were pending, with the sends they stood for
    /// that were not refused.
    /// Locked from the look at those sends until the link is queued, so that
    /// a refusal ([`SendObserver::refused`]) comes before both or after both.
    early: Mutex<HashMap<HistoryId, Vec<u64>>>,
}

struct Attached {
    store: OastStore,
    queue: mpsc::Sender<Msg>,
    writer: tokio::task::JoinHandle<()>,
}

impl std::fmt::Debug for PlantedRecorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlantedRecorder")
            .field("attached", &self.attached().is_some())
            .finish_non_exhaustive()
    }
}

impl Default for PlantedRecorder {
    fn default() -> Self {
        Self::new()
    }
}

impl PlantedRecorder {
    /// A recorder that ignores every row until a store is
    /// [attached](Self::attach).
    pub fn new() -> Self {
        Self(Arc::new(Recorder {
            to: RwLock::new(None),
            earlier: Mutex::new(Vec::new()),
            dropped: Arc::default(),
            written: Arc::default(),
            sends: Arc::default(),
            early: Mutex::default(),
        }))
    }

    /// Records into `store` from now on. Oracle opens a new store each time it
    /// starts, and only that one knows the clients made since; what was queued
    /// for the one before is still written there. Needs a tokio runtime.
    pub fn attach(&self, store: OastStore) {
        let (queue, rx) = mpsc::channel(QUEUE);
        let writer = tokio::spawn(write_loop(
            store.clone(),
            rx,
            Arc::clone(&self.0.dropped),
            Arc::clone(&self.0.written),
            Arc::clone(&self.0.sends),
        ));
        let new = Attached {
            store,
            queue,
            writer,
        };
        let old = self
            .0
            .to
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .replace(new);
        if let Some(old) = old {
            let mut earlier = self
                .0
                .earlier
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            earlier.retain(|w| !w.is_finished());
            earlier.push(old.writer);
        }
        // Another store: whoever read before reads again.
        self.0.written.fetch_add(1, Ordering::Relaxed);
    }

    /// The store and queue in use.
    fn attached(&self) -> Option<(OastStore, mpsc::Sender<Msg>)> {
        let to = self.0.to.read().unwrap_or_else(PoisonError::into_inner);
        to.as_ref().map(|a| (a.store.clone(), a.queue.clone()))
    }

    /// Requests that carried a payload and have no link yet. Read it after
    /// the interactions and before [`OastStore::plantings`], or a request can
    /// be missed between the two.
    pub fn unlinked(&self) -> Unlinked {
        self.0.sends.unlinked()
    }

    /// Changes whenever links were written or a request with a payload went
    /// out: a view compares it to know that what it read is old.
    pub fn revision(&self) -> u64 {
        self.0.written.load(Ordering::Relaxed)
    }

    /// Waits until everything queued so far is written (shutdown).
    pub async fn flush(&self) {
        let earlier: Vec<_> = {
            let mut e = self
                .0
                .earlier
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            e.drain(..).collect()
        };
        for writer in earlier {
            let _ = writer.await;
        }
        let Some((_, queue)) = self.attached() else {
            return;
        };
        let (tx, rx) = oneshot::channel();
        if queue.send(Msg::Flush(tx)).await.is_ok() {
            let _ = rx.await;
        }
    }
}

impl InsertObserver for PlantedRecorder {
    fn observe_insert(
        &self,
        id: HistoryId,
        source: &ToolSource,
        target: &Target,
        request: &[u8],
        response: Option<&[u8]>,
    ) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
        self.observe_insert_at(id, source, target, now, request, response);
    }

    fn observe_insert_at(
        &self,
        id: HistoryId,
        source: &ToolSource,
        target: &Target,
        started_ms: i64,
        request: &[u8],
        _response: Option<&[u8]>,
    ) {
        let end = HistoryOutcome::Completed;
        self.link(id, source, target, started_ms, request, end);
    }

    fn observe_unanswered(
        &self,
        id: HistoryId,
        source: &ToolSource,
        target: &Target,
        started_ms: i64,
        request: &[u8],
        _response: Option<&[u8]>,
        outcome: HistoryOutcome,
    ) {
        match outcome {
            // It never left HEXE: nothing can come back from it.
            HistoryOutcome::RequestDropped | HistoryOutcome::RespondedByHook => {}
            // Nor did one that got no connection. One that waits for its
            // answer is linked now: its end may never come (HEXE is closed
            // first), and the target may call back before it answers.
            _ => self.link(id, source, target, started_ms, request, outcome),
        }
    }
}

/// A send under way; its end is noted when it is dropped.
struct UnderWay {
    sends: Arc<Sends>,
    written: Arc<AtomicU64>,
    ids: Vec<u64>,
}

impl Drop for UnderWay {
    fn drop(&mut self) {
        self.sends.end(&self.ids, SystemTime::now());
        self.written.fetch_add(1, Ordering::Relaxed);
    }
}

impl SendObserver for PlantedRecorder {
    fn sending(&self, request: &[u8]) -> Option<Arc<dyn Any + Send + Sync>> {
        let (store, _) = self.attached()?;
        let (found, _) = store.known_clients().find(request);
        if found.is_empty() {
            return None;
        }
        let payloads = found.into_iter().map(|(p, _)| p);
        let ids = self.0.sends.begin(payloads, request, SystemTime::now());
        self.0.written.fetch_add(1, Ordering::Relaxed);
        Some(Arc::new(UnderWay {
            sends: Arc::clone(&self.0.sends),
            written: Arc::clone(&self.0.written),
            ids,
        }))
    }

    fn refused(&self, sent: &(dyn Any + Send + Sync)) {
        let Some(sent) = sent.downcast_ref::<UnderWay>() else {
            return;
        };
        let mut early = self.early();
        self.0.sends.refused(&sent.ids);
        // A slow refusal: the pending row has a link. It stays as it is when
        // an earlier try of the same row was not refused.
        let mut late = Vec::new();
        for (row, sends) in early.iter_mut() {
            let before = sends.len();
            sends.retain(|id| !sent.ids.contains(id));
            if sends.is_empty() && before > 0 {
                late.push(*row);
            }
        }
        drop(early);
        let Some((_, queue)) = self.attached().filter(|_| !late.is_empty()) else {
            return;
        };
        for row in late {
            if queue.try_send(Msg::Refused(row)).is_err() {
                // The link looks better than it is.
                self.0.sends.doubt_all(SystemTime::now());
            }
        }
    }
}

impl PlantedRecorder {
    fn early(&self) -> std::sync::MutexGuard<'_, HashMap<HistoryId, Vec<u64>>> {
        self.0.early.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queues a link for every payload in `request`. One that is pending or
    /// failed must be known to have gone out.
    fn link(
        &self,
        id: HistoryId,
        source: &ToolSource,
        target: &Target,
        started_ms: i64,
        request: &[u8],
        outcome: HistoryOutcome,
    ) {
        let Some((store, queue)) = self.attached() else {
            return;
        };
        let scan = *source == ToolSource::Scanner;
        // Recast and Ritual date a row by its send, others when it ended.
        let dated_late = !matches!(source, ToolSource::Recast | ToolSource::Ritual);
        let pending = outcome == HistoryOutcome::Pending;
        let if_sent = pending || outcome == HistoryOutcome::Failed;
        if !pending && self.early().remove(&id).is_some() {
            return;
        }
        let (found, over) = store.known_clients().find(request);
        let mut dropped = over;
        if !found.is_empty() {
            let line = HitExchange::from_request(request, Some(target), None);
            let at = UNIX_EPOCH
                .checked_add(Duration::from_millis(
                    u64::try_from(started_ms).unwrap_or(0),
                ))
                .unwrap_or(UNIX_EPOCH);
            let mut early = self.early();
            for (payload, span) in found {
                let sends = self
                    .0
                    .sends
                    .of_row(&payload, request, started_ms, pending, dated_late);
                if if_sent && sends.at.is_none() {
                    continue;
                }
                let row = Planting {
                    payload,
                    entry: id,
                    source: source.clone(),
                    method: super::store::one_line(&line.method, 16),
                    host: super::store::one_line(&line.host, 260),
                    path: redact_path(&line.path),
                    at: sends.at.unwrap_or(at),
                    span,
                    refused: sends.refused(),
                };
                // A probe's payload is most often the scan's own: no loss.
                match queue.try_send(Msg::Row(Box::new(row), sends.ids)) {
                    Ok(()) if pending => early.entry(id).or_default().extend(sends.taken),
                    Err(_) if !scan => dropped += 1,
                    _ => {}
                }
            }
        }
        if dropped > 0 {
            self.0.dropped.fetch_add(
                u64::try_from(dropped).unwrap_or(u64::MAX),
                Ordering::Relaxed,
            );
        }
    }
}

/// Writes queued plantings in batches until every recorder is gone.
async fn write_loop(
    store: OastStore,
    mut rx: mpsc::Receiver<Msg>,
    dropped: Arc<AtomicU64>,
    written: Arc<AtomicU64>,
    sends: Arc<Sends>,
) {
    let mut batch = Vec::with_capacity(BATCH);
    while rx.recv_many(&mut batch, BATCH).await > 0 {
        let mut rows = Vec::with_capacity(batch.len());
        let mut linked = Vec::new();
        let mut waiting = Vec::new();
        let mut refused = Vec::new();
        for msg in batch.drain(..) {
            match msg {
                Msg::Row(r, of) => {
                    rows.push(*r);
                    linked.extend(of);
                }
                Msg::Refused(row) => refused.push(row),
                Msg::Flush(tx) => waiting.push(tx),
            }
        }
        let lost = dropped.swap(0, Ordering::Relaxed);
        if !rows.is_empty() || lost > 0 {
            let n = u64::try_from(rows.len()).unwrap_or(u64::MAX);
            match store.record_plantings(rows, lost).await {
                Ok(()) => {
                    sends.linked(&linked);
                    written.fetch_add(1, Ordering::Relaxed);
                }
                Err(e) => {
                    tracing::warn!(target: "hexe::oast", error = %e, "payload links not recorded");
                    dropped.fetch_add(lost.saturating_add(n), Ordering::Relaxed);
                }
            }
        }
        // After the rows: their link may be in this batch.
        if !refused.is_empty() {
            if let Err(e) = store.refuse_plantings(refused).await {
                tracing::warn!(target: "hexe::oast", error = %e, "links of refused requests not marked");
                sends.doubt_all(SystemTime::now());
            }
            written.fetch_add(1, Ordering::Relaxed);
        }
        for tx in waiting {
            let _ = tx.send(());
        }
    }
}

#[cfg(test)]
#[path = "planted_tests.rs"]
mod tests;
