//! The entity graph's place in the history store's insert path (design 5.8).
//!
//! [`GraphObserver`] is an [`InsertObserver`]: on the store's insert task it
//! makes **one bounded copy** of the row (where it went, the request head
//! plus at most [`REQUEST_BODY_CAP`] of body, and the response head, at
//! most [`RESPONSE_HEAD_CAP`]; one buffer) and pushes it on a bounded
//! queue. Nothing is parsed there and nothing waits. The world task on the
//! other end ([`IngestRx`]) parses and applies.
//!
//! The queue is a plain deque behind a mutex, built for a cheap producer:
//!
//! - **The consumer takes a whole burst at once.** It swaps the queue for
//!   its own empty one, so it touches the shared state once per burst, not
//!   once per row, and the insert task's lock is almost never contended.
//! - **Buffers go round.** The copy lands in a buffer the consumer handed
//!   back ([`IngestRx::recycle`]), so in steady state the insert task
//!   neither allocates nor has another thread free its memory.
//! - **The consumer lingers.** Waking a parked consumer is the dearest part
//!   of handing a row over, so only the push onto an *empty* queue signals,
//!   and after a burst the consumer should wait [`LINGER`] before it looks
//!   again: rows that arrive meanwhile queue without a wake-up.
//!
//! **A full queue loses nothing.** The observer then records the lowest
//! history id it could not deliver and wakes the consumer, which reads the
//! store from that id on ([`IngestRx::take_pending`]). The consumer keeps
//! the ids it has folded in as [`IdRanges`], so a row that arrives both ways
//! (queued and re-read) is counted once.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use tokio::sync::Notify;

use crate::history::{HistoryId, InsertObserver, ToolSource};
use crate::net::Target;

/// Most request-head bytes looked at for the end of the head (and copied
/// when no end is found).
pub const REQUEST_HEAD_CAP: usize = 64 * 1024;
/// Most request-body bytes copied.
pub const REQUEST_BODY_CAP: usize = 64 * 1024;
/// Most response bytes copied (the head, or its start).
pub const RESPONSE_HEAD_CAP: usize = 8 * 1024;
/// The largest response whose head is copied at all; a larger one is
/// treated as having no head, on the live path and on a re-read alike, so
/// both give the same world. What a port runs shows in its smaller
/// responses too. (The limit dates from when a stored response had to be
/// read whole to get at its head. The store now reads only the start,
/// [`crate::history::HistoryStore::exchanges`], so the limit no longer
/// bounds a cost; it stays because lifting it changes which responses
/// are sniffed.)
pub const RESPONSE_SNIFF_MAX: usize = 256 * 1024;
/// The largest request copy: what a store read for the graph is cut at too.
pub const REQUEST_COPY_CAP: usize = REQUEST_HEAD_CAP + REQUEST_BODY_CAP;
/// Default capacity of the observer's queue.
pub const DEFAULT_CAPACITY: usize = 2048;
/// How long a consumer should stay away from the queue after a burst (see
/// the module doc). The world is at most this far behind the store.
pub const LINGER: std::time::Duration = std::time::Duration::from_millis(2);

/// Most bytes the queue holds, whatever its row capacity: without it a
/// stalled consumer and large request bodies would let 2048 copies of up
/// to 136 KiB each (~280 MiB) pile up. Over it a row is refused (and read
/// from the store later) like on a full queue; a row onto an empty queue
/// is always taken.
pub const QUEUE_BYTES_MAX: usize = 16 * 1024 * 1024;

/// Most buffers kept for reuse.
const POOL_MAX: usize = 256;
/// The largest buffer kept for reuse (a larger one is freed).
const POOL_BUFFER_MAX: usize = 16 * 1024;

/// "No row is pending" in [`Shared::pending`].
const NONE: i64 = i64::MAX;

/// One inserted row, as copied for the world task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngestMsg {
    /// The row.
    pub id: HistoryId,
    /// Which tool recorded it.
    pub source: ToolSource,
    /// The port it was sent to.
    pub port: u16,
    /// When the row started, Unix milliseconds, as the store keeps it (so
    /// a live row and the same row read back later carry one time). For a
    /// row handed over without a start time: when the consumer took it off
    /// the queue (the insert task reads no clock).
    pub at_ms: i64,
    /// The host, the request (its head and at most [`REQUEST_BODY_CAP`] of
    /// body) and the response head, one after the other: one buffer.
    bytes: Vec<u8>,
    /// Where the host ends in `bytes`.
    host_len: usize,
    /// Where the request ends in `bytes`.
    request_end: usize,
}

impl IngestMsg {
    /// The host it was sent to (the connection target, never the `Host`
    /// header).
    pub fn host(&self) -> &str {
        // Copied from a `String`, so this never falls back.
        std::str::from_utf8(self.bytes.get(..self.host_len).unwrap_or_default()).unwrap_or_default()
    }

    /// The request: its head and at most [`REQUEST_BODY_CAP`] of body.
    pub fn request(&self) -> &[u8] {
        self.bytes
            .get(self.host_len..self.request_end)
            .unwrap_or_default()
    }

    /// The row as an ingest system reads it (`source`: the tool's stored
    /// name, [`ToolSource::as_db`]).
    pub fn ingest<'a>(&'a self, source: &'a str) -> crate::graph::world::systems::Ingest<'a> {
        crate::graph::world::systems::Ingest {
            host: self.host(),
            port: self.port,
            source,
            at_ms: self.at_ms,
            request: self.request(),
            response_head: self.response_head(),
        }
    }

    /// The response head (through its blank line), or the first
    /// [`RESPONSE_HEAD_CAP`] bytes when it does not end within them; empty
    /// when there was no response or it was larger than
    /// [`RESPONSE_SNIFF_MAX`].
    pub fn response_head(&self) -> &[u8] {
        self.bytes.get(self.request_end..).unwrap_or_default()
    }
}

/// What the observer and the consumer share under the lock.
#[derive(Default)]
struct Queue {
    /// Rows waiting for the consumer, oldest first.
    rows: VecDeque<IngestMsg>,
    /// Buffers the consumer handed back, for the next copies.
    pool: Vec<Vec<u8>>,
    /// Bytes copied into `rows` (bounded by [`QUEUE_BYTES_MAX`]).
    bytes: usize,
    /// True once the observer is gone: no row will follow.
    closed: bool,
}

struct Shared {
    queue: Mutex<Queue>,
    /// Most rows the queue holds.
    capacity: usize,
    /// Signalled when a row lands on an empty queue, and on close.
    ready: Notify,
    /// The lowest history id a full queue refused, or [`NONE`].
    pending: AtomicI64,
    /// Wakes the consumer when `pending` is set.
    wake: Notify,
}

impl Shared {
    /// The queue. A poisoned lock only means a holder panicked between two
    /// pushes; the deque itself is intact.
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The insert-path half: copies and queues, never blocks, never parses.
pub struct GraphObserver {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for GraphObserver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GraphObserver")
            .field("capacity", &self.shared.capacity)
            .finish_non_exhaustive()
    }
}

impl Drop for GraphObserver {
    fn drop(&mut self) {
        self.shared.queue().closed = true;
        self.shared.ready.notify_one();
    }
}

/// The consumer half, owned by the world task.
pub struct IngestRx {
    shared: Arc<Shared>,
    /// The burst taken from the queue, not yet handed out.
    taken: VecDeque<IngestMsg>,
    /// Buffers of read messages, returned to the pool with the next burst.
    spent: Vec<Vec<u8>>,
}

impl std::fmt::Debug for IngestRx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IngestRx").finish_non_exhaustive()
    }
}

/// Resolves when the observer left a row behind; a clone-able handle so a
/// consumer can wait for it while it also waits on [`IngestRx::recv`].
#[derive(Clone)]
pub struct Overflow(Arc<Shared>);

impl std::fmt::Debug for Overflow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Overflow").finish_non_exhaustive()
    }
}

impl Overflow {
    /// Waits for the next recorded overflow (one wake-up is stored, so one
    /// recorded while nobody waited is not missed).
    pub async fn wait(&self) {
        self.0.wake.notified().await;
    }
}

/// An observer and its consumer over a queue of `capacity` rows.
pub fn channel(capacity: usize) -> (Arc<GraphObserver>, IngestRx) {
    let shared = Arc::new(Shared {
        queue: Mutex::new(Queue::default()),
        capacity: capacity.max(1),
        ready: Notify::new(),
        pending: AtomicI64::new(NONE),
        wake: Notify::new(),
    });
    (
        Arc::new(GraphObserver {
            shared: Arc::clone(&shared),
        }),
        IngestRx {
            shared,
            taken: VecDeque::new(),
            spent: Vec::new(),
        },
    )
}

/// The length of `request`'s bounded copy: through the end of the head (if
/// it ends within [`REQUEST_HEAD_CAP`]) plus [`REQUEST_BODY_CAP`]. A search
/// for one byte pattern, not a parse.
pub fn request_cut(request: &[u8]) -> usize {
    let window = request.get(..REQUEST_HEAD_CAP).unwrap_or(request);
    let head = memchr::memmem::find(window, b"\r\n\r\n").map_or(window.len(), |at| at + 4);
    head.saturating_add(REQUEST_BODY_CAP).min(request.len())
}

/// The length of `response`'s bounded copy: through the end of its head,
/// at most [`RESPONSE_HEAD_CAP`].
pub fn response_cut(response: &[u8]) -> usize {
    let window = response.get(..RESPONSE_HEAD_CAP).unwrap_or(response);
    memchr::memmem::find(window, b"\r\n\r\n").map_or(window.len(), |at| at + 4)
}

/// Unix milliseconds now (0 for a clock before the epoch).
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

impl InsertObserver for GraphObserver {
    fn observe_insert(
        &self,
        id: HistoryId,
        source: &ToolSource,
        target: &Target,
        request: &[u8],
        response: Option<&[u8]>,
    ) {
        // No start time: the consumer stamps the row when it takes it.
        self.observe_insert_at(id, source, target, 0, request, response);
    }

    fn observe_insert_at(
        &self,
        id: HistoryId,
        source: &ToolSource,
        target: &Target,
        started_ms: i64,
        request: &[u8],
        response: Option<&[u8]>,
    ) {
        let response = response
            .filter(|r| r.len() <= RESPONSE_SNIFF_MAX)
            .unwrap_or_default();
        let request = request.get(..request_cut(request)).unwrap_or(request);
        let response = response.get(..response_cut(response)).unwrap_or(response);
        let host = target.host.as_bytes();

        // One short critical section: the consumer holds this lock only to
        // swap the queue out, so there is next to nothing to wait for, and
        // the copy (bounded above) is all that happens inside.
        let size = host.len() + request.len() + response.len();
        let mut queue = self.shared.queue();
        let over_bytes =
            !queue.rows.is_empty() && queue.bytes.saturating_add(size) > QUEUE_BYTES_MAX;
        if queue.rows.len() >= self.shared.capacity || over_bytes {
            drop(queue);
            // Full: remember the lowest row left behind (nothing is copied);
            // the consumer re-reads the store from it.
            self.shared.pending.fetch_min(id.0, Ordering::AcqRel);
            self.shared.wake.notify_one();
            return;
        }
        let mut bytes = queue.pool.pop().unwrap_or_default();
        bytes.reserve(size);
        queue.bytes = queue.bytes.saturating_add(size);
        bytes.extend_from_slice(host);
        bytes.extend_from_slice(request);
        bytes.extend_from_slice(response);
        let first = queue.rows.is_empty();
        queue.rows.push_back(IngestMsg {
            id,
            source: source.clone(),
            port: target.port,
            at_ms: started_ms,
            bytes,
            host_len: host.len(),
            request_end: host.len() + request.len(),
        });
        drop(queue);
        if first {
            // Only the row that ends a quiet spell signals.
            self.shared.ready.notify_one();
        }
    }
}

impl IngestRx {
    /// Takes the queued burst (and hands the spent buffers back), under one
    /// lock. Returns whether the observer is gone.
    fn take(&mut self) -> bool {
        let mut queue = self.shared.queue();
        std::mem::swap(&mut self.taken, &mut queue.rows);
        queue.bytes = 0;
        while queue.pool.len() < POOL_MAX {
            match self.spent.pop() {
                Some(buffer) => queue.pool.push(buffer),
                None => break,
            }
        }
        let closed = queue.closed;
        drop(queue);
        self.spent.clear();
        // Only rows that came without a start time need the clock.
        if self.taken.iter().any(|msg| msg.at_ms == 0) {
            let now = now_ms();
            for msg in &mut self.taken {
                if msg.at_ms == 0 {
                    msg.at_ms = now;
                }
            }
        }
        closed
    }

    /// The next delivered row; `None` once the observer is gone and every
    /// row it queued was handed out.
    pub async fn recv(&mut self) -> Option<IngestMsg> {
        loop {
            if let Some(msg) = self.taken.pop_front() {
                return Some(msg);
            }
            let closed = self.take();
            if !self.taken.is_empty() {
                continue;
            }
            if closed {
                return None;
            }
            // A row pushed after the swap left a stored wake-up.
            self.shared.ready.notified().await;
        }
    }

    /// A delivered row if one is queued (never waits).
    pub fn try_recv(&mut self) -> Option<IngestMsg> {
        if self.taken.is_empty() {
            self.take();
        }
        self.taken.pop_front()
    }

    /// The queued rows, waiting [`LINGER`] at a time while there are none:
    /// for a consumer on a plain thread (the benchmark). Empty once the
    /// observer is gone and everything was handed out.
    pub fn blocking_burst(&mut self) -> Vec<IngestMsg> {
        loop {
            let closed = self.take();
            if !self.taken.is_empty() || closed {
                return self.taken.drain(..).collect();
            }
            std::thread::sleep(LINGER);
        }
    }

    /// Hands a read message's buffer back for the observer's next copy
    /// (it reaches the pool when the next burst is taken).
    pub fn recycle(&mut self, msg: IngestMsg) {
        let mut buffer = msg.bytes;
        if buffer.capacity() <= POOL_BUFFER_MAX && self.spent.len() < POOL_MAX {
            buffer.clear();
            self.spent.push(buffer);
        }
    }

    /// The overflow signal of this queue.
    pub fn overflow(&self) -> Overflow {
        Overflow(Arc::clone(&self.shared))
    }

    /// True while a refused row is recorded and not yet taken.
    pub fn has_pending(&self) -> bool {
        self.shared.pending.load(Ordering::Acquire) != NONE
    }

    /// The lowest history id a full queue refused since the last call,
    /// clearing it. The caller must then fold in every stored row from that
    /// id on (rows it already has are skipped by its [`IdRanges`]).
    pub fn take_pending(&self) -> Option<HistoryId> {
        match self.shared.pending.swap(NONE, Ordering::AcqRel) {
            NONE => None,
            id => Some(HistoryId(id)),
        }
    }
}

/// A set of history ids as sorted, non-touching inclusive ranges: which rows
/// the world has folded in. Ids come in runs, so this stays small.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IdRanges {
    /// `low → high`, inclusive; ranges neither overlap nor touch.
    ranges: BTreeMap<i64, i64>,
}

impl IdRanges {
    /// An empty set.
    pub fn new() -> Self {
        Self::default()
    }

    /// True when `id` is in the set.
    pub fn contains(&self, id: i64) -> bool {
        self.ranges
            .range(..=id)
            .next_back()
            .is_some_and(|(_, high)| *high >= id)
    }

    /// Adds `id`; false when it was already there.
    pub fn insert(&mut self, id: i64) -> bool {
        if self.contains(id) {
            return false;
        }
        self.insert_range(id, id);
        true
    }

    /// Adds every id of `low..=high` (nothing when `low > high`).
    pub fn insert_range(&mut self, low: i64, high: i64) {
        if low > high {
            return;
        }
        let (mut low, mut high) = (low, high);
        // Swallow every range that overlaps or touches the new one.
        let from = self
            .ranges
            .range(..=low)
            .next_back()
            .filter(|(_, h)| **h >= low.saturating_sub(1))
            .map_or(low, |(l, _)| *l);
        let touching: Vec<i64> = self
            .ranges
            .range(from..=high.saturating_add(1))
            .map(|(l, _)| *l)
            .collect();
        for l in touching {
            if let Some(h) = self.ranges.remove(&l) {
                low = low.min(l);
                high = high.max(h);
            }
        }
        self.ranges.insert(low, high);
    }

    /// Takes `id` out; false when it was not there.
    pub fn remove(&mut self, id: i64) -> bool {
        let Some((&low, &high)) = self.ranges.range(..=id).next_back() else {
            return false;
        };
        if high < id {
            return false;
        }
        self.ranges.remove(&low);
        if low < id {
            self.ranges.insert(low, id - 1);
        }
        if id < high {
            self.ranges.insert(id + 1, high);
        }
        true
    }

    /// Number of ranges (not ids).
    pub fn len(&self) -> usize {
        self.ranges.len()
    }

    /// True when the set is empty.
    pub fn is_empty(&self) -> bool {
        self.ranges.is_empty()
    }

    /// The lowest id in the set.
    pub fn lowest(&self) -> Option<i64> {
        self.ranges.keys().next().copied()
    }

    /// The highest id in the set.
    pub fn highest(&self) -> Option<i64> {
        self.ranges.values().next_back().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::Scheme;

    fn observe(observer: &GraphObserver, id: i64, request: &[u8], response: Option<&[u8]>) {
        observer.observe_insert(
            HistoryId(id),
            &ToolSource::Proxy,
            &Target::new(Scheme::Https, "shop.example", 8443),
            request,
            response,
        );
    }

    #[test]
    fn the_copy_is_bounded_head_plus_64k_of_body_and_8k_of_response() {
        let (observer, mut rx) = channel(4);
        let mut request = b"POST /a HTTP/1.1\r\nHost: shop.example\r\n\r\n".to_vec();
        let head = request.len();
        request.extend(std::iter::repeat_n(b'x', 200 * 1024));
        let response = vec![b'r'; 100 * 1024];
        observe(&observer, 1, &request, Some(&response));
        let msg = rx.try_recv().expect("delivered");
        assert_eq!(msg.request().len(), head + REQUEST_BODY_CAP);
        assert_eq!(msg.response_head().len(), RESPONSE_HEAD_CAP);
        assert_eq!((msg.host(), msg.port), ("shop.example", 8443));
        assert!(msg.at_ms > 0, "stamped when taken");
        assert_eq!(msg.id, HistoryId(1));

        // A small exchange is copied whole; no response is an empty copy.
        observe(&observer, 2, b"GET / HTTP/1.1\r\n\r\n", None);
        let msg = rx.try_recv().expect("delivered");
        assert_eq!(msg.request(), b"GET / HTTP/1.1\r\n\r\n");
        assert!(msg.response_head().is_empty());

        // A response with a head: the head, not its body.
        let mut response = b"HTTP/1.1 200 OK\r\nServer: x\r\n\r\n".to_vec();
        let response_head = response.len();
        response.extend(std::iter::repeat_n(b'b', 5000));
        observe(&observer, 4, b"GET / HTTP/1.1\r\n\r\n", Some(&response));
        let msg = rx.try_recv().expect("delivered");
        assert_eq!(msg.response_head().len(), response_head);
        assert!(msg.response_head().ends_with(b"\r\n\r\n"));
        assert_eq!(msg.request(), b"GET / HTTP/1.1\r\n\r\n");

        // A buffer handed back is a later copy's buffer, read afresh (it
        // reaches the pool when the consumer next looks at the queue).
        let buffer = msg.bytes.as_ptr();
        rx.recycle(msg);
        assert_eq!(rx.try_recv(), None);
        observe(&observer, 5, b"GET /next HTTP/1.1\r\n\r\n", None);
        let msg = rx.try_recv().expect("delivered");
        assert_eq!(msg.bytes.as_ptr(), buffer, "the buffer went round");
        assert_eq!(msg.host(), "shop.example");
        assert_eq!(msg.request(), b"GET /next HTTP/1.1\r\n\r\n");
        assert!(msg.response_head().is_empty());

        // No end of head within the window: the copy stops at the caps.
        let endless = vec![b'h'; 300 * 1024];
        observe(&observer, 3, &endless, None);
        let msg = rx.try_recv().expect("delivered");
        assert_eq!(msg.request().len(), REQUEST_COPY_CAP);
    }

    #[test]
    fn a_full_channel_records_the_lowest_undelivered_id_and_never_blocks() {
        let (observer, mut rx) = channel(2);
        for id in 1..=6 {
            observe(&observer, id, b"GET / HTTP/1.1\r\n\r\n", None);
        }
        // Two fit; 3..=6 did not: the lowest of them is recorded, once.
        assert_eq!(rx.take_pending(), Some(HistoryId(3)));
        assert_eq!(rx.take_pending(), None);
        assert_eq!(rx.try_recv().map(|m| m.id), Some(HistoryId(1)));
        assert_eq!(rx.try_recv().map(|m| m.id), Some(HistoryId(2)));
        assert_eq!(rx.try_recv(), None);
        // Room again: delivered, nothing pending.
        observe(&observer, 7, b"GET / HTTP/1.1\r\n\r\n", None);
        assert_eq!(rx.take_pending(), None);
        assert_eq!(rx.try_recv().map(|m| m.id), Some(HistoryId(7)));
    }

    /// QA (EG2 review): the queue is bounded in bytes too, so a stalled
    /// consumer and large bodies cannot pin hundreds of MiB.
    #[test]
    fn large_rows_are_refused_by_bytes_long_before_the_row_capacity() {
        let (observer, mut rx) = channel(DEFAULT_CAPACITY);
        let mut big = b"POST /up HTTP/1.1\r\n\r\n".to_vec();
        big.extend(std::iter::repeat_n(b'x', REQUEST_BODY_CAP));
        let per_row = big.len() + "shop.example".len();
        let fit = QUEUE_BYTES_MAX / per_row;
        for id in 1..=(fit as i64 + 10) {
            observe(&observer, id, &big, None);
        }
        assert_eq!(rx.take_pending(), Some(HistoryId(fit as i64 + 1)));
        let mut delivered = 0usize;
        while rx.try_recv().is_some() {
            delivered += 1;
        }
        assert_eq!(delivered, fit);
        assert!(delivered < DEFAULT_CAPACITY);
        // Drained: room again; and a row onto an empty queue always fits.
        observe(&observer, 1000, &big, None);
        assert_eq!(rx.take_pending(), None);
        assert_eq!(rx.try_recv().map(|m| m.id), Some(HistoryId(1000)));
    }

    #[tokio::test]
    async fn an_overflow_wakes_a_consumer_that_was_not_waiting_yet() {
        let (observer, rx) = channel(1);
        observe(&observer, 1, b"GET / HTTP/1.1\r\n\r\n", None);
        observe(&observer, 2, b"GET / HTTP/1.1\r\n\r\n", None);
        // The wake-up was stored before anyone waited.
        tokio::time::timeout(std::time::Duration::from_secs(5), rx.overflow().wait())
            .await
            .expect("woken");
        assert_eq!(rx.take_pending(), Some(HistoryId(2)));
    }

    /// The two store reads the consumer leans on: the opening pass (newest
    /// first, below an id) and the catch-up (oldest first, from an id).
    #[tokio::test]
    async fn the_store_pages_exchanges_both_ways_with_a_bounded_request() {
        use crate::history::{ExchangePage, HistoryStore, NewEntry, StoreOptions};
        use crate::http::HttpMessage;
        let store = HistoryStore::open_in_memory(StoreOptions::default())
            .await
            .unwrap();
        let entries: Vec<NewEntry> = (0..7)
            .map(|i| {
                let mut request =
                    format!("POST /p{i} HTTP/1.1\r\nHost: h.test\r\n\r\n").into_bytes();
                request.extend(std::iter::repeat_n(b'b', 4000));
                NewEntry::new(
                    ToolSource::Recast,
                    Target::new(Scheme::Http, "h.test", 8080),
                    HttpMessage::request(request),
                    None,
                )
            })
            .collect();
        store.insert(entries).await.unwrap();
        store.delete(vec![HistoryId(4)]).await.unwrap();

        let ids = |rows: &[crate::history::StoredExchange]| -> Vec<i64> {
            rows.iter().map(|r| r.id.0).collect()
        };
        let newest = store
            .exchanges(ExchangePage::Before(None), 3, 100)
            .await
            .unwrap();
        assert_eq!(ids(&newest), [7, 6, 5]);
        let row = &newest[0];
        assert_eq!((row.host.as_str(), row.port), ("h.test", 8080));
        assert_eq!(row.source, ToolSource::Recast);
        assert_eq!(row.request.len(), 100, "cut at the cap");
        assert!(row.request.starts_with(b"POST /p6 "));
        assert!(row.started_ms > 0);
        let older = store
            .exchanges(ExchangePage::Before(Some(HistoryId(5))), 10, 100)
            .await
            .unwrap();
        assert_eq!(ids(&older), [3, 2, 1], "the deleted row is skipped");
        let from = store
            .exchanges(ExchangePage::From(HistoryId(3)), 3, 100)
            .await
            .unwrap();
        assert_eq!(ids(&from), [3, 5, 6]);
        assert!(store
            .exchanges(ExchangePage::From(HistoryId(8)), 3, 100)
            .await
            .unwrap()
            .is_empty());
    }

    #[test]
    fn id_ranges_merge_touching_runs_and_answer_membership() {
        let mut set = IdRanges::new();
        assert!(set.insert(5));
        assert!(!set.insert(5));
        assert!(set.insert(7));
        assert_eq!(set.len(), 2);
        assert!(set.insert(6));
        assert_eq!(set.len(), 1, "5, 6, 7 are one run");
        set.insert_range(10, 20);
        set.insert_range(1, 3);
        assert_eq!(set.len(), 3);
        set.insert_range(4, 9);
        assert_eq!(set.len(), 1, "1..=20 is one run");
        assert_eq!((set.lowest(), set.highest()), (Some(1), Some(20)));
        assert!(set.contains(1) && set.contains(13) && set.contains(20));
        assert!(!set.contains(0) && !set.contains(21));
        set.insert_range(9, 2);
        assert_eq!(set.len(), 1, "an inverted range adds nothing");
        set.insert_range(i64::MAX - 1, i64::MAX);
        assert!(set.contains(i64::MAX));
    }

    proptest::proptest! {
        #[test]
        fn id_ranges_agree_with_a_plain_set(
            ops in proptest::collection::vec((0i64..200, 0i64..12), 0..60),
        ) {
            let mut set = IdRanges::new();
            let mut plain = std::collections::BTreeSet::new();
            for (low, len) in ops {
                set.insert_range(low, low + len);
                plain.extend(low..=low + len);
            }
            for id in -2..220 {
                proptest::prop_assert_eq!(set.contains(id), plain.contains(&id));
            }
        }

        /// CQ-5 review: a pending row is taken out of a covered run.
        #[test]
        fn id_ranges_with_removals_agree_with_a_plain_set(
            ops in proptest::collection::vec((0i64..200, 0i64..12, proptest::bool::ANY), 0..60),
        ) {
            let mut set = IdRanges::new();
            let mut plain = std::collections::BTreeSet::new();
            for (low, len, remove) in ops {
                if remove {
                    proptest::prop_assert_eq!(set.remove(low), plain.remove(&low));
                } else {
                    set.insert_range(low, low + len);
                    plain.extend(low..=low + len);
                }
            }
            for id in -2..220 {
                proptest::prop_assert_eq!(set.contains(id), plain.contains(&id));
            }
            proptest::prop_assert_eq!(set.lowest(), plain.first().copied());
            proptest::prop_assert_eq!(set.highest(), plain.last().copied());
        }
    }
}

#[cfg(test)]
#[path = "observe_systems_tests.rs"]
mod systems_tests;
