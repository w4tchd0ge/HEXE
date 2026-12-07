//! [`HistoryStore`]: the SQLite-backed history database.

use std::fmt;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, Connection, OpenFlags, Row, TransactionBehavior};
use tokio::sync::broadcast;

use super::entry::{derive, Derived, NewEntry};
use super::facets::{FacetBuilder, FacetCancel, FacetRow, HistoryFacets, FACET_MEMORY_BATCH};
use super::schema;
use super::{
    EntryTimings, Highlight, HistoryCursor, HistoryError, HistoryEvent, HistoryId, HistoryOutcome,
    HistoryQuery, HistoryRecord, HistoryResult, HistorySummary, HistoryTally, MimeKind, ToolSource,
};
use super::{SortColumn, SortDir};
use crate::http::HttpMessage;
use crate::net::Scheme;
use crate::scope::SharedScope;

/// Store settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreOptions {
    /// How long a statement waits for a lock held by another connection
    /// before failing with [`HistoryError::Locked`].
    pub busy_timeout: Duration,
    /// Messages larger than this are flagged `oversize` (still stored inline).
    pub inline_body_limit: usize,
    /// Capacity of the [`HistoryEvent`] broadcast channel.
    pub event_capacity: usize,
    /// WebSocket messages kept per connection (B5); older ones are
    /// deleted and counted in the connection's `dropped`.
    pub ws_max_messages: usize,
}

impl Default for StoreOptions {
    fn default() -> Self {
        Self {
            busy_timeout: Duration::from_secs(5),
            inline_body_limit: 16 * 1024 * 1024,
            event_capacity: 4096,
            ws_max_messages: 100_000,
        }
    }
}

/// The history database. Cheap to clone (shared handle); every method runs
/// its SQLite work on `spawn_blocking` and needs a tokio runtime.
#[derive(Clone)]
pub struct HistoryStore {
    pub(super) inner: Arc<Inner>,
}

pub(super) struct Inner {
    /// The only connection that writes.
    pub(super) writer: Mutex<Connection>,
    /// A separate read connection for file databases (WAL lets it read while
    /// the writer commits); in-memory databases read through `writer`.
    reader: Option<Mutex<Connection>>,
    /// A second read connection for long background passes (U3 facets) on
    /// file databases, so a pass over 200k rows never queues the page,
    /// count and record reads behind it on `reader` (QA-1660).
    bulk: Option<Mutex<Connection>>,
    events: broadcast::Sender<HistoryEvent>,
    pub(super) options: StoreOptions,
    path: Option<PathBuf>,
    /// What `in_scope_only` checks against (see [`HistoryStore::set_scope`]).
    scope: schema::ScopeSlot,
    /// An optional observer called with each inserted row's raw bytes, after
    /// the transaction commits and outside the DB lock (see
    /// [`HistoryStore::set_insert_observer`]). The Canary matcher (M7) rides
    /// this hook; the store itself knows nothing of canaries.
    observer: std::sync::RwLock<Option<Arc<dyn InsertObserver>>>,
}

/// Which page [`HistoryStore::exchanges`] reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExchangePage {
    /// Rows with an id below this one (`None`: from the newest), newest
    /// first.
    Before(Option<HistoryId>),
    /// Rows with this id or a higher one, oldest first.
    From(HistoryId),
}

/// One stored exchange as [`HistoryStore::exchanges`] reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredExchange {
    /// The row.
    pub id: HistoryId,
    /// Which tool recorded it.
    pub source: ToolSource,
    /// The host it was sent to (the connection target, not the `Host`
    /// header).
    pub host: String,
    /// The port it was sent to.
    pub port: u16,
    /// When it started, Unix milliseconds.
    pub started_ms: i64,
    /// Its request bytes, cut at the page's cap.
    pub request: Vec<u8>,
    /// The start of its response (at most
    /// [`crate::graph::observe::RESPONSE_HEAD_CAP`] bytes: the head, cut by
    /// the reader); empty without a response, and for a response larger
    /// than [`crate::graph::observe::RESPONSE_SNIFF_MAX`] (not read: the
    /// live path leaves it out too).
    pub response_head: Vec<u8>,
    /// The exchange has not ended yet ([`HistoryOutcome::Pending`], CQ-5):
    /// no response so far. Its end reaches the insert observers later,
    /// once; a reader that folds rows in must leave it to that call.
    pub pending: bool,
}

/// One stored row as [`HistoryStore::for_each_message_with_target`] reads
/// it: where it went and its messages (each cut at the walk's cap).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredMessage {
    /// The row.
    pub id: HistoryId,
    /// Which tool recorded it.
    pub source: ToolSource,
    /// Where it was sent (the connection target).
    pub target: crate::net::Target,
    /// The request bytes.
    pub request: Vec<u8>,
    /// The response bytes, if any.
    pub response: Option<Vec<u8>>,
}

/// A hook called once per inserted history row, with the row's raw request and
/// response bytes in hand (the one place every producer's traffic enters the
/// store, F1). Implementations must be quick and must not block: the call runs
/// on the store's blocking insert task, after the commit and outside the DB
/// lock. The Canary engine (M7) implements this to run its Aho-Corasick pass at
/// insert time; the post-receive hooks (P0.3) to run their regexes.
pub trait InsertObserver: Send + Sync {
    /// Observes one just-inserted row (`target`: where it went).
    fn observe_insert(
        &self,
        id: HistoryId,
        source: &ToolSource,
        target: &crate::net::Target,
        request: &[u8],
        response: Option<&[u8]>,
    );

    /// [`Self::observe_insert`] with the row's start time (Unix
    /// milliseconds, as the store keeps it). This is what the store calls;
    /// an observer that has no use for the time need not implement it.
    fn observe_insert_at(
        &self,
        id: HistoryId,
        source: &ToolSource,
        target: &crate::net::Target,
        started_ms: i64,
        request: &[u8],
        response: Option<&[u8]>,
    ) {
        let _ = started_ms;
        self.observe_insert(id, source, target, request, response);
    }
}

/// Several [`InsertObserver`]s in the store's one slot (P0.3: Canary and
/// the post-receive hooks), each called in order for every row. A panic in
/// one is contained and logged; the others still run.
#[derive(Clone, Default)]
pub struct InsertObservers(Vec<Arc<dyn InsertObserver>>);

impl InsertObservers {
    /// No observers yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `observer` after the ones already there.
    #[must_use]
    pub fn with(mut self, observer: Arc<dyn InsertObserver>) -> Self {
        self.0.push(observer);
        self
    }

    /// How many observers it holds.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// True when it holds none.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for InsertObservers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("InsertObservers")
            .field(&self.0.len())
            .finish()
    }
}

impl InsertObserver for InsertObservers {
    fn observe_insert(
        &self,
        id: HistoryId,
        source: &ToolSource,
        target: &crate::net::Target,
        request: &[u8],
        response: Option<&[u8]>,
    ) {
        for obs in &self.0 {
            let ran = crate::contain::contained(|| {
                obs.observe_insert(id, source, target, request, response);
            });
            if let Err(e) = ran {
                tracing::warn!(error = %e, "a history insert observer panicked");
            }
        }
    }

    fn observe_insert_at(
        &self,
        id: HistoryId,
        source: &ToolSource,
        target: &crate::net::Target,
        started_ms: i64,
        request: &[u8],
        response: Option<&[u8]>,
    ) {
        for obs in &self.0 {
            let ran = crate::contain::contained(|| {
                obs.observe_insert_at(id, source, target, started_ms, request, response);
            });
            if let Err(e) = ran {
                tracing::warn!(error = %e, "a history insert observer panicked");
            }
        }
    }
}

impl fmt::Debug for HistoryStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HistoryStore")
            .field("path", &self.inner.path)
            .field("options", &self.inner.options)
            .finish_non_exhaustive()
    }
}

/// Columns of a [`HistorySummary`], in [`summary_from_row`] order.
const SUMMARY_COLS: &str = "e.id, e.source, e.exchange_id, e.started_us, e.completed_us, \
     e.connect_us, e.tls_us, e.ttfb_us, e.total_us, e.client_addr, e.scheme, e.host, e.port, \
     e.method, e.url, e.http_version, e.status, e.req_len, e.resp_len, e.mime, e.media_type, \
     e.title, e.has_params, e.tls, e.outcome, e.error, e.req_truncated, e.resp_truncated, \
     e.oversize, e.comment, e.highlight, e.uuid, e.parent_id, e.origin_ref, e.session_id, \
     e.listener_port";
const SUMMARY_COL_COUNT: usize = 36;

const INSERT_ENTRY: &str = "INSERT INTO entries (source, exchange_id, started_us, completed_us, \
     connect_us, tls_us, ttfb_us, total_us, client_addr, scheme, host, port, method, url, \
     http_version, status, req_len, resp_len, mime, media_type, title, has_params, tls, outcome, \
     error, req_truncated, resp_truncated, oversize, uuid, parent_id, origin_ref, session_id, \
     listener_port) VALUES \
     (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, \
     ?, ?, ?)";

/// The error of a row that was still pending when the file was opened.
pub const INTERRUPTED: &str = "interrupted: hexe closed before the answer arrived";

/// Closes the rows left pending, on open. A pending row never has a
/// status, so `status IS NULL` lets SQLite use the `entries_status` index
/// and touch only the rows without one (failed, dropped, pending) instead
/// of reading every row of a large project (QA-CQ4-10; the plan is checked
/// by `closing_pending_rows_on_open_uses_the_status_index`).
pub(crate) const CLOSE_PENDING: &str =
    "UPDATE entries SET outcome = 'failed', error = ?, completed_us = NULL \
     WHERE status IS NULL AND outcome = 'pending'";

impl HistoryStore {
    /// Opens (creating if needed) the history file at `path`, enables WAL
    /// and migrates the schema.
    pub async fn open(path: impl Into<PathBuf>, options: StoreOptions) -> HistoryResult<Self> {
        let path = path.into();
        run_blocking(move || Self::open_file(path, options)).await
    }

    /// A private in-memory database (lost when the last handle drops).
    pub async fn open_in_memory(options: StoreOptions) -> HistoryResult<Self> {
        run_blocking(move || {
            let scope = schema::ScopeSlot::default();
            let mut conn = Connection::open_in_memory()?;
            schema::configure(&conn, options.busy_timeout)?;
            schema::register_in_scope(&conn, scope.clone())?;
            schema::migrate(&mut conn)?;
            Ok(Self::from_parts(conn, None, None, options, None, scope))
        })
        .await
    }

    fn open_file(path: PathBuf, options: StoreOptions) -> HistoryResult<Self> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let open = || {
            Connection::open_with_flags(&path, flags).map_err(|e| {
                if e.sqlite_error_code() == Some(rusqlite::ErrorCode::CannotOpen) {
                    HistoryError::Open {
                        path: path.clone(),
                        source: e,
                    }
                } else {
                    HistoryError::classify(e)
                }
            })
        };
        let scope = schema::ScopeSlot::default();
        let mut writer = open()?;
        schema::configure(&writer, options.busy_timeout)?;
        schema::register_in_scope(&writer, scope.clone())?;
        schema::enable_wal(&writer)?;
        schema::migrate(&mut writer)?;
        // Nothing can still be on its way in a file just opened (the
        // project lock allows one hexe): a row left pending by a quit or a
        // crash is closed, never pending forever.
        let interrupted = writer.execute(CLOSE_PENDING, [INTERRUPTED])?;
        if interrupted > 0 {
            tracing::info!(
                rows = interrupted,
                "pending history rows closed as interrupted"
            );
        }
        let reader = open()?;
        schema::configure(&reader, options.busy_timeout)?;
        schema::register_in_scope(&reader, scope.clone())?;
        reader.pragma_update(None, "query_only", "ON")?;
        let bulk = open()?;
        schema::configure(&bulk, options.busy_timeout)?;
        schema::register_in_scope(&bulk, scope.clone())?;
        bulk.pragma_update(None, "query_only", "ON")?;
        // A single sequential pass gains little from a big page cache.
        bulk.pragma_update(None, "cache_size", -2_048)?;
        tracing::debug!("history database opened");
        Ok(Self::from_parts(
            writer,
            Some(reader),
            Some(bulk),
            options,
            Some(path),
            scope,
        ))
    }

    fn from_parts(
        writer: Connection,
        reader: Option<Connection>,
        bulk: Option<Connection>,
        options: StoreOptions,
        path: Option<PathBuf>,
        scope: schema::ScopeSlot,
    ) -> Self {
        let (events, _) = broadcast::channel(options.event_capacity.max(1));
        Self {
            inner: Arc::new(Inner {
                writer: Mutex::new(writer),
                reader: reader.map(Mutex::new),
                bulk: bulk.map(Mutex::new),
                events,
                options,
                path,
                scope,
                observer: std::sync::RwLock::new(None),
            }),
        }
    }

    /// Attaches the live target scope that [`HistoryQuery::in_scope_only`]
    /// filters by. Edits to `scope` apply to the next query. With
    /// `empty_means_everything` (the app's convention) a scope
    /// without enabled include rules keeps every row no enabled exclude
    /// rule matches ([`Scope::in_scope_or_everything`](crate::scope::Scope::in_scope_or_everything)).
    /// Until a scope is
    /// attached, `in_scope_only` keeps every row.
    pub fn set_scope(&self, scope: SharedScope, empty_means_everything: bool) {
        *self
            .inner
            .scope
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some((scope, empty_means_everything));
    }

    /// The database file, or `None` for an in-memory store.
    pub fn path(&self) -> Option<&Path> {
        self.inner.path.as_deref()
    }

    /// Subscribes to change notifications.
    pub fn subscribe(&self) -> broadcast::Receiver<HistoryEvent> {
        self.inner.events.subscribe()
    }

    /// Broadcasts `event` to subscribers.
    pub(crate) fn notify(&self, event: HistoryEvent) {
        self.inner.notify(event);
    }

    /// Registers (or with the same call, replaces) the per-insert
    /// [`InsertObserver`]. Called once at project open to attach the Canary
    /// matcher; passing a new observer drops the old one.
    pub fn set_insert_observer(&self, observer: Arc<dyn InsertObserver>) {
        *self
            .inner
            .observer
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(observer);
    }

    /// Removes the insert observer, if any.
    pub fn clear_insert_observer(&self) {
        *self
            .inner
            .observer
            .write()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Streams every stored row's id, source and raw request/response bytes to
    /// `f`, one row at a time (no full materialisation), oldest first. The
    /// retroactive Canary sweep (tier 2) feeds these through the engine; the
    /// store stays canary-agnostic.
    pub async fn for_each_message<F>(&self, f: F) -> HistoryResult<u64>
    where
        F: FnMut(HistoryId, ToolSource, Vec<u8>, Option<Vec<u8>>) + Send + 'static,
    {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || inner.for_each_message(f)).await
    }

    /// [`Self::for_each_message`] with each row's target (scheme, host,
    /// port: what scope and the scheme-bound passive checks read, SC2 / plan
    /// §17.9), each message cut at `cap` bytes, oldest first. Rows are read
    /// in pages of at most 200 rows or 8 MiB of messages, so the store is
    /// free between pages (inserts never wait for a whole sweep) and memory
    /// stays bounded; `f` returning [`std::ops::ControlFlow::Break`] stops
    /// the walk (a cancelled sweep). Returns the rows handed to `f`.
    pub async fn for_each_message_with_target<F>(&self, cap: usize, f: F) -> HistoryResult<u64>
    where
        F: FnMut(StoredMessage) -> std::ops::ControlFlow<()> + Send + 'static,
    {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || inner.for_each_message_with_target(cap, f)).await
    }

    /// One bounded page of stored exchanges for the entity graph (EG2):
    /// where each went, when, its request bytes (cut at `request_cap`) and
    /// the start of its response (EG4; see
    /// [`StoredExchange::response_head`]). [`ExchangePage::Before`] reads
    /// newest first below an id (or from the newest row), which is how a
    /// project's history is folded in at open; [`ExchangePage::From`] reads
    /// oldest first from an id, which is how a consumer that fell behind
    /// catches up. At most `limit` rows.
    pub async fn exchanges(
        &self,
        page: ExchangePage,
        limit: usize,
        request_cap: usize,
    ) -> HistoryResult<Vec<StoredExchange>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || inner.exchanges(page, limit, request_cap)).await
    }

    /// Inserts `entries` in one transaction and announces each as
    /// [`HistoryEvent::Added`]. Returns their summaries in input order.
    pub async fn insert(&self, entries: Vec<NewEntry>) -> HistoryResult<Vec<HistorySummary>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || inner.insert(entries)).await
    }

    /// Gives the pending row `id` ([`HistoryOutcome::Pending`]) its end: the
    /// messages, derived columns and outcome of `entry`, in place (same id,
    /// uuid, start time, comment and highlight). The insert observers see
    /// the row now, once; it is announced as [`HistoryEvent::Completed`].
    /// `None`, and nothing changed, when the row is gone or not pending.
    pub async fn complete(
        &self,
        id: HistoryId,
        entry: NewEntry,
    ) -> HistoryResult<Option<HistorySummary>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || inner.complete(id, &entry)).await
    }

    /// Rows matching `query` (filters, sort, cursor, offset, limit), without
    /// bodies.
    pub async fn query(&self, query: HistoryQuery) -> HistoryResult<Vec<HistorySummary>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || inner.query(&query)).await
    }

    /// Like [`Self::query`], plus the [`HistoryTally`] of `query`'s filters
    /// and sort (with the position of row `at`, a cursor taken for
    /// `query.sort.0`), read in the same snapshot as the page. A view
    /// placing offset pages can place them by the page's own count:
    /// `Added` events at or below [`HistoryTally::last_id`] are reflected
    /// in both, and a page counted from the end starts at
    /// `matched - offset - rows`.
    pub async fn query_seq(
        &self,
        query: HistoryQuery,
        at: Option<HistoryCursor>,
    ) -> HistoryResult<(Vec<HistorySummary>, HistoryTally)> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || inner.query_seq(&query, at.as_ref())).await
    }

    /// Number of rows matching `query`'s filters (ignores cursor and paging).
    pub async fn count(&self, query: HistoryQuery) -> HistoryResult<u64> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || inner.count(&query)).await
    }

    /// Total number of rows.
    pub async fn len(&self) -> HistoryResult<u64> {
        self.count(HistoryQuery::default()).await
    }

    /// Total number of rows and the highest row id ever assigned (`None`
    /// before the first insert), read in one statement so the pair is a
    /// consistent snapshot. Ids are never reused, so a subscriber that
    /// missed [`HistoryEvent`]s can recount with this and then ignore
    /// `Added` events for ids at or below the returned one: those rows are
    /// already in the count.
    pub async fn tally(&self) -> HistoryResult<(u64, Option<HistoryId>)> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || inner.tally()).await
    }

    /// The rows matching `query`'s filters, the whole history's size and
    /// the highest id ever assigned, plus the position of row `at` (a
    /// cursor taken for `query.sort.0`) among the matching rows in
    /// `query.sort`, all from one snapshot. A view that mirrors a filtered,
    /// sorted history recounts with this: `Added` events at or below
    /// [`HistoryTally::last_id`] are already counted (they may arrive after
    /// the answer), and the position finds a selected row again however
    /// far new rows moved it.
    pub async fn tally_matching(
        &self,
        query: HistoryQuery,
        at: Option<HistoryCursor>,
    ) -> HistoryResult<HistoryTally> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || inner.tally_matching(&query, at.as_ref())).await
    }

    /// Facets of the rows matching `query`'s filters, read in `query.sort`
    /// (cursor, offset and limit are ignored), at most `cap` rows (see
    /// [`super::facets`]; [`super::FACET_SCAN_CAP`] is the usual cap). One
    /// pass on the blocking pool, so a 100k-row history never holds up the
    /// caller.
    pub async fn facets(&self, query: HistoryQuery, cap: u64) -> HistoryResult<HistoryFacets> {
        self.facets_cancellable(query, cap, FacetCancel::new())
            .await
    }

    /// [`Self::facets`], stopped early with [`HistoryError::Cancelled`] once
    /// `cancel` is set (QA-1666: a newer filter's pass supersedes this one).
    /// File stores read in one snapshot on their own connection; the
    /// in-memory store reads in id batches of
    /// [`super::facets::FACET_MEMORY_BATCH`], taking the shared connection
    /// per batch so inserts never wait for the whole pass (QA-1665).
    pub async fn facets_cancellable(
        &self,
        query: HistoryQuery,
        cap: u64,
        cancel: FacetCancel,
    ) -> HistoryResult<HistoryFacets> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || inner.facets(&query, cap, &cancel)).await
    }

    /// True if the history is empty.
    pub async fn is_empty(&self) -> HistoryResult<bool> {
        Ok(self.len().await? == 0)
    }

    /// The full row with its raw messages.
    pub async fn get(&self, id: HistoryId) -> HistoryResult<Option<HistoryRecord>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || inner.get(id)).await
    }

    /// Rows `ids` with only the first `cap` bytes of each raw request (no
    /// response): enough for a request's head without loading large
    /// bodies (L7 request templates). Missing ids are left out; the order
    /// follows `ids`.
    pub async fn request_heads(
        &self,
        ids: Vec<HistoryId>,
        cap: usize,
    ) -> HistoryResult<Vec<(HistorySummary, Bytes)>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || inner.request_heads(&ids, cap)).await
    }

    /// The raw response of the newest completed 2xx exchange whose request
    /// went to this exact URL — scheme, host (case-insensitive), port and
    /// request-target path+query — or `None` when the URL was never seen
    /// with a stored 2xx response. The caller still has to decode the body
    /// and confirm it is really an image (magic bytes); this only serves
    /// the Chromium `history-only` image policy (R6, design §4.7) its
    /// exact-URL lookup. The `url` column is the request-target path+query
    /// (absolute-form targets keep their path only), so callers split the
    /// absolute image URL into these parts first.
    pub async fn newest_response_for_url(
        &self,
        scheme: Scheme,
        host: String,
        port: u16,
        path: String,
    ) -> HistoryResult<Option<HttpMessage>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || inner.newest_response_for_url(scheme, &host, port, &path)).await
    }

    /// Sets (or with `None` / empty, clears) a row's comment. Returns false
    /// if the row does not exist.
    pub async fn set_comment(&self, id: HistoryId, comment: Option<String>) -> HistoryResult<bool> {
        let comment = comment.filter(|c| !c.is_empty());
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            inner.update(
                id,
                "UPDATE entries SET comment = ? WHERE id = ?",
                comment.map(rusqlite::types::Value::Text),
            )
        })
        .await
    }

    /// Sets or clears a row's highlight. Returns false if the row does not
    /// exist.
    pub async fn set_highlight(
        &self,
        id: HistoryId,
        highlight: Option<Highlight>,
    ) -> HistoryResult<bool> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            inner.update(
                id,
                "UPDATE entries SET highlight = ? WHERE id = ?",
                highlight.map(|h| rusqlite::types::Value::Text(h.as_str().into())),
            )
        })
        .await
    }

    /// Deletes rows; returns how many existed.
    pub async fn delete(&self, ids: Vec<HistoryId>) -> HistoryResult<usize> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || inner.delete(&ids)).await
    }

    /// Deletes every row; returns how many there were. Ids are not reused.
    pub async fn clear(&self) -> HistoryResult<usize> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || inner.clear()).await
    }
}

impl Inner {
    pub(super) fn read(&self) -> MutexGuard<'_, Connection> {
        lock(self.reader.as_ref().unwrap_or(&self.writer))
    }

    /// The connection for long background reads (facets): its own on file
    /// databases, else the same as [`Self::read`] (tests hold it).
    #[cfg(test)]
    pub(super) fn bulk_read(&self) -> MutexGuard<'_, Connection> {
        match &self.bulk {
            Some(b) => lock(b),
            None => self.read(),
        }
    }

    pub(super) fn notify(&self, event: HistoryEvent) {
        // No subscribers is fine.
        let _ = self.events.send(event);
    }

    fn insert(&self, entries: Vec<NewEntry>) -> HistoryResult<Vec<HistorySummary>> {
        if entries.is_empty() {
            return Ok(Vec::new());
        }
        // Parsing happens before taking the lock.
        let derived: Vec<Derived> = entries.iter().map(derive).collect();
        // A stable per-row uuid (v4); generated outside the lock.
        let uuids: Vec<String> = entries
            .iter()
            .map(|_| new_uuid())
            .collect::<HistoryResult<_>>()?;
        let limit = self.options.inline_body_limit;
        let mut summaries = Vec::with_capacity(entries.len());
        {
            let mut conn = lock(&self.writer);
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            {
                let mut ins_entry = tx.prepare_cached(INSERT_ENTRY)?;
                let mut ins_msg = tx.prepare_cached(
                    "INSERT INTO messages (id, req_hash, resp_hash) VALUES (?, ?, ?)",
                )?;
                // Content-addressed, deduped: a body already present just
                // gains a reference (spec §3). Two identical requests/
                // responses share one `blobs` row.
                let mut ins_blob = tx.prepare_cached(
                    "INSERT INTO blobs (hash, len, bytes, refcount) VALUES (?, ?, ?, 1) \
                     ON CONFLICT(hash) DO UPDATE SET refcount = refcount + 1",
                )?;
                let mut ins_fts = tx.prepare_cached(
                    "INSERT INTO entries_fts (rowid, url, host, heads) VALUES (?, ?, ?, ?)",
                )?;
                for ((e, d), uuid) in entries.iter().zip(&derived).zip(&uuids) {
                    let oversize = e.request.len() > limit
                        || e.response.as_ref().is_some_and(|r| r.len() > limit);
                    let started = to_micros(e.started);
                    let completed = e.completed.map(to_micros);
                    let t = &e.timings;
                    ins_entry.execute(params![
                        e.source.as_db(),
                        e.exchange_id.and_then(|i| i64::try_from(i).ok()),
                        started,
                        completed,
                        t.connect.map(dur_micros),
                        t.tls.map(dur_micros),
                        t.ttfb.map(dur_micros),
                        t.total.map(dur_micros),
                        e.client_addr.map(|a| a.to_string()),
                        e.target.scheme.as_str(),
                        e.target.host,
                        i64::from(e.target.port),
                        d.method,
                        d.url,
                        d.http_version,
                        d.status.map(i64::from),
                        len_i64(e.request.len()),
                        e.response.as_ref().map(|r| len_i64(r.len())),
                        d.mime.map(MimeKind::as_str),
                        d.media_type,
                        d.title,
                        d.has_params,
                        e.target.scheme == Scheme::Https,
                        e.outcome.as_str(),
                        e.error,
                        e.request_truncated,
                        e.response_truncated,
                        oversize,
                        uuid,
                        e.parent_id.map(|p| p.0),
                        e.origin_ref,
                        e.session_id,
                        e.listener_port.map(i64::from),
                    ])?;
                    let id = tx.last_insert_rowid();
                    let req_hash = store_blob(&mut ins_blob, e.request.as_bytes())?;
                    let resp_hash = match e.response.as_ref() {
                        Some(r) => Some(store_blob(&mut ins_blob, r.as_bytes())?),
                        None => None,
                    };
                    ins_msg.execute(params![id, req_hash, resp_hash])?;
                    ins_fts.execute(params![id, d.url, e.target.host, d.heads])?;
                    summaries.push(summary_of(HistoryId(id), e, d, oversize, uuid.clone()));
                }
            }
            tx.commit()?;
        }
        tracing::debug!(rows = summaries.len(), "history rows inserted");
        // The insert observer (Canary, M7) runs here: after the commit, outside
        // the DB lock, with the raw bytes still in hand (`entries` outlives the
        // transaction). A panic in the hook is contained to this task.
        if let Some(obs) = self
            .observer
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        {
            // A pending row is observed once, when it ends (`complete`).
            for (s, e) in summaries
                .iter()
                .zip(&entries)
                .filter(|(_, e)| e.outcome != HistoryOutcome::Pending)
            {
                obs.observe_insert_at(
                    s.id,
                    &e.source,
                    &e.target,
                    // As a later read of the row gives it (`exchanges`).
                    to_micros(e.started) / 1000,
                    e.request.as_bytes(),
                    e.response.as_ref().map(HttpMessage::as_bytes),
                );
            }
        }
        for s in &summaries {
            let s = Box::new(s.clone());
            self.notify(if s.outcome == HistoryOutcome::Pending {
                HistoryEvent::Pending(s)
            } else {
                HistoryEvent::Added(s)
            });
        }
        Ok(summaries)
    }

    /// See [`HistoryStore::complete`].
    fn complete(&self, id: HistoryId, e: &NewEntry) -> HistoryResult<Option<HistorySummary>> {
        let d = derive(e);
        let limit = self.options.inline_body_limit;
        let oversize =
            e.request.len() > limit || e.response.as_ref().is_some_and(|r| r.len() > limit);
        // Never back to pending: an end that calls itself pending is a
        // failure nobody described.
        let outcome = if e.outcome == HistoryOutcome::Pending {
            HistoryOutcome::Failed
        } else {
            e.outcome
        };
        let summary = {
            let mut conn = lock(&self.writer);
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let t = &e.timings;
            let changed = tx.execute(
                "UPDATE entries SET completed_us = ?, connect_us = ?, tls_us = ?, ttfb_us = ?, \
                 total_us = ?, method = ?, url = ?, http_version = ?, status = ?, req_len = ?, \
                 resp_len = ?, mime = ?, media_type = ?, title = ?, has_params = ?, outcome = ?, \
                 error = ?, req_truncated = ?, resp_truncated = ?, oversize = ? \
                 WHERE id = ? AND outcome = 'pending'",
                params![
                    e.completed.map(to_micros),
                    t.connect.map(dur_micros),
                    t.tls.map(dur_micros),
                    t.ttfb.map(dur_micros),
                    t.total.map(dur_micros),
                    d.method,
                    d.url,
                    d.http_version,
                    d.status.map(i64::from),
                    len_i64(e.request.len()),
                    e.response.as_ref().map(|r| len_i64(r.len())),
                    d.mime.map(MimeKind::as_str),
                    d.media_type,
                    d.title,
                    d.has_params,
                    outcome.as_str(),
                    e.error,
                    e.request_truncated,
                    e.response_truncated,
                    oversize,
                    id.0,
                ],
            )?;
            if changed == 0 {
                // Deleted meanwhile, or not pending: nothing is touched.
                return Ok(None);
            }
            let old: (Vec<u8>, Option<Vec<u8>>) = tx.query_row(
                "SELECT req_hash, resp_hash FROM messages WHERE id = ?",
                [id.0],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            {
                // The new messages gain their references first, so a
                // request that did not change is never collected between.
                let mut ins_blob = tx.prepare_cached(
                    "INSERT INTO blobs (hash, len, bytes, refcount) VALUES (?, ?, ?, 1) \
                     ON CONFLICT(hash) DO UPDATE SET refcount = refcount + 1",
                )?;
                let req_hash = store_blob(&mut ins_blob, e.request.as_bytes())?;
                let resp_hash = match e.response.as_ref() {
                    Some(r) => Some(store_blob(&mut ins_blob, r.as_bytes())?),
                    None => None,
                };
                tx.execute(
                    "UPDATE messages SET req_hash = ?, resp_hash = ? WHERE id = ?",
                    params![req_hash, resp_hash, id.0],
                )?;
            }
            for h in std::iter::once(old.0).chain(old.1) {
                tx.execute(
                    "UPDATE blobs SET refcount = refcount - 1 WHERE hash = ?",
                    [&h],
                )?;
                tx.execute("DELETE FROM blobs WHERE hash = ? AND refcount <= 0", [&h])?;
            }
            tx.execute("DELETE FROM entries_fts WHERE rowid = ?", [id.0])?;
            tx.execute(
                "INSERT INTO entries_fts (rowid, url, host, heads) VALUES (?, ?, ?, ?)",
                params![id.0, d.url, e.target.host, d.heads],
            )?;
            let summary = tx.query_row(
                &format!("SELECT {SUMMARY_COLS} FROM entries e WHERE e.id = ?"),
                [id.0],
                summary_from_row,
            )?;
            tx.commit()?;
            summary
        };
        // The row's one observer call (Canary, hooks, graph): now, with its
        // end in hand, as an ordinary insert gets it.
        if let Some(obs) = self
            .observer
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        {
            obs.observe_insert_at(
                id,
                &summary.source,
                &e.target,
                to_micros(summary.started) / 1000,
                e.request.as_bytes(),
                e.response.as_ref().map(HttpMessage::as_bytes),
            );
        }
        self.notify(HistoryEvent::Completed(Box::new(summary.clone())));
        Ok(Some(summary))
    }

    fn for_each_message<F>(&self, mut f: F) -> HistoryResult<u64>
    where
        F: FnMut(HistoryId, ToolSource, Vec<u8>, Option<Vec<u8>>),
    {
        let conn = self.read();
        let mut stmt = conn.prepare_cached(
            "SELECT e.id, e.source, rb.bytes, sb.bytes FROM entries e \
             JOIN messages m ON m.id = e.id \
             JOIN blobs rb ON rb.hash = m.req_hash \
             LEFT JOIN blobs sb ON sb.hash = m.resp_hash \
             WHERE e.outcome != 'pending' \
             ORDER BY e.id ASC",
        )?;
        let mut rows = stmt.query([])?;
        let mut n = 0u64;
        while let Some(row) = rows.next()? {
            let id = HistoryId(row.get(0)?);
            let source = ToolSource::from_db(&row.get::<_, String>(1)?);
            let request: Vec<u8> = row.get(2)?;
            let response: Option<Vec<u8>> = row.get(3)?;
            f(id, source, request, response);
            n += 1;
        }
        Ok(n)
    }

    fn for_each_message_with_target<F>(&self, cap: usize, mut f: F) -> HistoryResult<u64>
    where
        F: FnMut(StoredMessage) -> std::ops::ControlFlow<()>,
    {
        const PAGE: i64 = 200;
        // A page also ends once it holds this many message bytes (plan §19:
        // large bodies keep the sweep's memory bounded, not 200 × cap).
        const PAGE_BYTES: usize = 8 << 20;
        let cap_i = i64::try_from(cap).unwrap_or(i64::MAX);
        let mut after = 0i64;
        let mut n = 0u64;
        loop {
            let page = {
                let conn = self.read();
                let mut stmt = conn.prepare_cached(
                    "SELECT e.id, e.source, e.scheme, e.host, e.port, \
                     CASE WHEN rb.len <= ?2 THEN rb.bytes END, \
                     CASE WHEN rb.len > ?2 THEN rb.rowid END, \
                     CASE WHEN sb.len <= ?2 THEN sb.bytes END, \
                     CASE WHEN sb.len > ?2 THEN sb.rowid END \
                     FROM entries e \
                     JOIN messages m ON m.id = e.id \
                     JOIN blobs rb ON rb.hash = m.req_hash \
                     LEFT JOIN blobs sb ON sb.hash = m.resp_hash \
                     WHERE e.outcome != 'pending' AND e.id > ?1 \
                     ORDER BY e.id ASC LIMIT ?3",
                )?;
                let mut rows = stmt.query(rusqlite::params![after, cap_i, PAGE])?;
                let mut blob = None;
                let mut page = Vec::new();
                let mut held = 0usize;
                while held < PAGE_BYTES {
                    let Some(r) = rows.next()? else {
                        break;
                    };
                    let request = match (r.get::<_, Option<Vec<u8>>>(5)?, r.get(6)?) {
                        (Some(bytes), _) => bytes,
                        (None, Some(rowid)) => blob_start(&conn, &mut blob, rowid, cap)?,
                        (None, None) => Vec::new(),
                    };
                    let response = match (r.get::<_, Option<Vec<u8>>>(7)?, r.get(8)?) {
                        (Some(bytes), _) => Some(bytes),
                        (None, Some(rowid)) => Some(blob_start(&conn, &mut blob, rowid, cap)?),
                        (None, None) => None,
                    };
                    held = held
                        .saturating_add(request.len())
                        .saturating_add(response.as_ref().map_or(0, Vec::len));
                    let scheme: String = r.get(2)?;
                    page.push(StoredMessage {
                        id: HistoryId(r.get(0)?),
                        source: ToolSource::from_db(&r.get::<_, String>(1)?),
                        target: crate::net::Target::new(
                            crate::net::Scheme::from_bytes(scheme.as_bytes())
                                .unwrap_or(crate::net::Scheme::Http),
                            r.get::<_, String>(3)?,
                            u16::try_from(r.get::<_, i64>(4)?).unwrap_or(0),
                        ),
                        request,
                        response,
                    });
                }
                page
            };
            let Some(last) = page.last().map(|m| m.id.0) else {
                return Ok(n);
            };
            after = last;
            for m in page {
                n += 1;
                if f(m).is_break() {
                    return Ok(n);
                }
            }
        }
    }

    fn exchanges(
        &self,
        page: ExchangePage,
        limit: usize,
        request_cap: usize,
    ) -> HistoryResult<Vec<StoredExchange>> {
        let (filter, order, bound) = match page {
            ExchangePage::Before(None) => ("?1 IS NULL", "DESC", None),
            ExchangePage::Before(Some(id)) => ("e.id < ?1", "DESC", Some(id.0)),
            ExchangePage::From(id) => ("e.id >= ?1", "ASC", Some(id.0)),
        };
        let conn = self.read();
        // A message that fits its cap comes back with the row. Of a longer
        // one only the `blobs` rowid does (the length is its own column, so
        // the bytes are not touched), and its start is read below through
        // SQLite's incremental blob I/O: `substr()` would load the whole
        // value first. A response past the sniff limit is not read at all
        // (the rule the live path follows, see `RESPONSE_SNIFF_MAX`).
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT e.id, e.source, e.host, e.port, e.started_us, \
             CASE WHEN rb.len <= ?2 THEN substr(rb.bytes, 1, ?2) END, \
             CASE WHEN rb.len > ?2 THEN rb.rowid END, \
             CASE WHEN sb.len <= ?4 THEN substr(sb.bytes, 1, ?4) END, \
             CASE WHEN sb.len > ?4 AND sb.len <= ?5 THEN sb.rowid END, \
             e.outcome = 'pending' \
             FROM entries e \
             JOIN messages m ON m.id = e.id \
             JOIN blobs rb ON rb.hash = m.req_hash \
             LEFT JOIN blobs sb ON sb.hash = m.resp_hash \
             WHERE {filter} ORDER BY e.id {order} LIMIT ?3"
        ))?;
        let head_cap = crate::graph::observe::RESPONSE_HEAD_CAP;
        let cap = i64::try_from(request_cap).unwrap_or(i64::MAX);
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let head = i64::try_from(head_cap).unwrap_or(i64::MAX);
        let sniff = i64::try_from(crate::graph::observe::RESPONSE_SNIFF_MAX).unwrap_or(i64::MAX);
        let mut rows = stmt.query(rusqlite::params![bound, cap, limit, head, sniff])?;
        // One handle, moved from row to row. It is used while the statement
        // is still stepping, so both read the same snapshot of the file.
        let mut blob = None;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let request = match (r.get(5)?, r.get(6)?) {
                (Some(bytes), _) => bytes,
                (None, Some(rowid)) => blob_start(&conn, &mut blob, rowid, request_cap)?,
                (None, None) => Vec::new(),
            };
            let response_head = match (r.get(7)?, r.get(8)?) {
                (Some(bytes), _) => bytes,
                (None, Some(rowid)) => blob_start(&conn, &mut blob, rowid, head_cap)?,
                (None, None) => Vec::new(),
            };
            out.push(StoredExchange {
                id: HistoryId(r.get(0)?),
                source: ToolSource::from_db(&r.get::<_, String>(1)?),
                host: r.get(2)?,
                port: u16::try_from(r.get::<_, i64>(3)?).unwrap_or(0),
                started_ms: r.get::<_, i64>(4)? / 1000,
                request,
                response_head,
                pending: r.get(9)?,
            });
        }
        Ok(out)
    }

    fn query(&self, q: &HistoryQuery) -> HistoryResult<Vec<HistorySummary>> {
        let (sql, params) = q.compile_page(&format!("SELECT {SUMMARY_COLS} FROM entries e"))?;
        let conn = self.read();
        let mut stmt = conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(params_from_iter(params), summary_from_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    fn count(&self, q: &HistoryQuery) -> HistoryResult<u64> {
        let filter = q.compile_filter();
        let sql = format!("SELECT count(*) FROM entries e{}", filter.where_sql);
        let conn = self.read();
        let mut stmt = conn.prepare_cached(&sql)?;
        let n: i64 = stmt.query_row(params_from_iter(filter.params), |r| r.get(0))?;
        Ok(u64::try_from(n).unwrap_or(0))
    }

    fn tally(&self) -> HistoryResult<(u64, Option<HistoryId>)> {
        // `sqlite_sequence` holds the largest id AUTOINCREMENT ever handed
        // out (it survives deletes); it has no row before the first insert.
        let conn = self.read();
        let mut stmt = conn.prepare_cached(
            "SELECT (SELECT count(*) FROM entries), \
             (SELECT seq FROM sqlite_sequence WHERE name = 'entries')",
        )?;
        let (n, seq): (i64, Option<i64>) = stmt.query_row([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok((u64::try_from(n).unwrap_or(0), seq.map(HistoryId)))
    }

    fn query_seq(
        &self,
        q: &HistoryQuery,
        at: Option<&HistoryCursor>,
    ) -> HistoryResult<(Vec<HistorySummary>, HistoryTally)> {
        let (sql, params) = q.compile_page(&format!("SELECT {SUMMARY_COLS} FROM entries e"))?;
        let (tally_sql, tally_params) = q.compile_tally(at)?;
        let mut conn = self.read();
        // One read transaction: both statements see the same snapshot.
        let tx = conn.transaction()?;
        let rows = {
            let mut stmt = tx.prepare_cached(&sql)?;
            let rows = stmt.query_map(params_from_iter(params), summary_from_row)?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        let tally = read_tally(&tx, &tally_sql, tally_params)?;
        tx.commit()?;
        Ok((rows, tally))
    }

    fn facets(
        &self,
        q: &HistoryQuery,
        cap: u64,
        cancel: &FacetCancel,
    ) -> HistoryResult<HistoryFacets> {
        if cancel.is_cancelled() {
            return Err(HistoryError::Cancelled);
        }
        let cap = cap.min(u64::from(u32::MAX - 1));
        match &self.bulk {
            Some(bulk) => {
                let mut conn = lock(bulk);
                set_progress(&conn, cancel)?;
                let out = facets_snapshot(&mut conn, q, cap, cancel);
                clear_progress(&conn);
                out.map_err(|e| cancelled_or(e, cancel))
            }
            None => self.facets_batched(q, cap, cancel),
        }
    }

    /// The facet pass without a connection of its own (the in-memory store
    /// reads through the writer): rows in id batches of
    /// [`FACET_MEMORY_BATCH`] with the lock taken per batch, then sorted
    /// here into the query's order (the marks are positions in it). Rows
    /// that arrive during the pass (ids past the watermark read first) are
    /// left to the caller's live updates. Past `cap` the rows read are the
    /// first ones by id, whatever the sort (the answer is incomplete then).
    fn facets_batched(
        &self,
        q: &HistoryQuery,
        cap: u64,
        cancel: &FacetCancel,
    ) -> HistoryResult<HistoryFacets> {
        let (column, dir) = q.sort;
        let top = read_seq(&self.read())?;
        let mut b = FacetBuilder::new();
        // The sort key and id of each row read, when the order is not ids.
        let mut keys: Vec<(SortKey, i64)> = Vec::new();
        let mut complete = true;
        let mut lo: i64 = 0;
        let end = top.unwrap_or(0);
        while lo < end && complete {
            if cancel.is_cancelled() {
                return Err(HistoryError::Cancelled);
            }
            let hi = lo.saturating_add(FACET_MEMORY_BATCH).min(end);
            // The window reaches into the text subqueries, so a batch costs
            // its 256 ids even with a body-text filter.
            let filter = q.compile_filter_window(Some((lo, hi)));
            let sql = format!(
                "SELECT e.scheme, e.host, e.port, e.method, e.status, e.mime, e.source, \
                 e.tls, e.resp_len, {}, e.id FROM entries e{} ORDER BY e.id",
                column.expr(),
                filter.where_sql,
            );
            let conn = self.read();
            set_progress(&conn, cancel)?;
            let batch = (|| -> HistoryResult<()> {
                let mut stmt = conn.prepare_cached(&sql)?;
                let mut rows = stmt.query(params_from_iter(filter.params))?;
                while let Some(r) = rows.next()? {
                    if b.len() >= cap {
                        complete = false;
                        break;
                    }
                    b.push(facet_row(r)?);
                    if column != SortColumn::Id {
                        keys.push((SortKey::of(r.get_ref(9)?), r.get(10)?));
                    }
                }
                Ok(())
            })();
            clear_progress(&conn);
            drop(conn);
            batch.map_err(|e| cancelled_or(e, cancel))?;
            lo = hi;
            // `std` mutexes are not fair: without a pause the pass takes the
            // lock straight back and a waiting insert starves.
            std::thread::sleep(BATCH_PAUSE);
        }
        let desc = dir == SortDir::Desc;
        if column != SortColumn::Id || desc {
            let n = usize::try_from(b.len()).unwrap_or(usize::MAX);
            let mut order: Vec<usize> = (0..n).collect();
            if column == SortColumn::Id {
                order.reverse();
            } else {
                order.sort_by(|&x, &y| {
                    let o = keys.get(x).cmp(&keys.get(y));
                    if desc {
                        o.reverse()
                    } else {
                        o
                    }
                });
            }
            b.reorder(&order);
        }
        Ok(b.finish(complete, top.map(HistoryId)))
    }

    fn tally_matching(
        &self,
        q: &HistoryQuery,
        at: Option<&HistoryCursor>,
    ) -> HistoryResult<HistoryTally> {
        let (sql, params) = q.compile_tally(at)?;
        let conn = self.read();
        read_tally(&conn, &sql, params)
    }

    fn request_heads(
        &self,
        ids: &[HistoryId],
        cap: usize,
    ) -> HistoryResult<Vec<(HistorySummary, Bytes)>> {
        // `substr` of a BLOB counts bytes and returns a BLOB.
        let sql = format!(
            "SELECT {SUMMARY_COLS}, substr(rb.bytes, 1, ?) FROM entries e \
             JOIN messages m ON m.id = e.id JOIN blobs rb ON rb.hash = m.req_hash \
             WHERE e.id = ?"
        );
        let cap = i64::try_from(cap).unwrap_or(i64::MAX);
        let conn = self.read();
        let mut stmt = conn.prepare_cached(&sql)?;
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            let mut rows = stmt.query(params![cap, id.0])?;
            if let Some(row) = rows.next()? {
                let summary = summary_from_row(row)?;
                let head: Vec<u8> = row.get(SUMMARY_COL_COUNT)?;
                out.push((summary, Bytes::from(head)));
            }
        }
        Ok(out)
    }

    fn newest_response_for_url(
        &self,
        scheme: Scheme,
        host: &str,
        port: u16,
        path: &str,
    ) -> HistoryResult<Option<HttpMessage>> {
        let sql = "SELECT sb.bytes FROM entries e JOIN messages m ON m.id = e.id \
             JOIN blobs sb ON sb.hash = m.resp_hash \
             WHERE e.url = ?1 AND e.host = ?2 COLLATE NOCASE AND e.port = ?3 \
             AND e.scheme = ?4 AND e.status >= 200 AND e.status < 300 \
             AND m.resp_hash IS NOT NULL ORDER BY e.started_us DESC LIMIT 1";
        let conn = self.read();
        let mut stmt = conn.prepare_cached(sql)?;
        let mut rows = stmt.query(params![path, host, i64::from(port), scheme.as_str()])?;
        match rows.next()? {
            Some(row) => {
                let resp: Vec<u8> = row.get(0)?;
                Ok(Some(HttpMessage::response(Bytes::from(resp))))
            }
            None => Ok(None),
        }
    }

    fn get(&self, id: HistoryId) -> HistoryResult<Option<HistoryRecord>> {
        let sql = format!(
            "SELECT {SUMMARY_COLS}, rb.bytes, sb.bytes FROM entries e \
             JOIN messages m ON m.id = e.id JOIN blobs rb ON rb.hash = m.req_hash \
             LEFT JOIN blobs sb ON sb.hash = m.resp_hash WHERE e.id = ?"
        );
        let conn = self.read();
        let mut stmt = conn.prepare_cached(&sql)?;
        let mut rows = stmt.query([id.0])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let summary = summary_from_row(row)?;
        let request: Vec<u8> = row.get(SUMMARY_COL_COUNT)?;
        let response: Option<Vec<u8>> = row.get(SUMMARY_COL_COUNT + 1)?;
        Ok(Some(HistoryRecord {
            summary,
            request: HttpMessage::request(Bytes::from(request)),
            response: response.map(|r| HttpMessage::response(Bytes::from(r))),
        }))
    }

    fn update(
        &self,
        id: HistoryId,
        sql: &str,
        value: Option<rusqlite::types::Value>,
    ) -> HistoryResult<bool> {
        let changed = {
            let conn = lock(&self.writer);
            let mut stmt = conn.prepare_cached(sql)?;
            stmt.execute(params![value, id.0])?
        };
        if changed > 0 {
            self.notify(HistoryEvent::Updated(id));
        }
        Ok(changed > 0)
    }

    fn delete(&self, ids: &[HistoryId]) -> HistoryResult<usize> {
        let mut deleted = Vec::new();
        {
            let mut conn = lock(&self.writer);
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            {
                let mut sel_hashes =
                    tx.prepare_cached("SELECT req_hash, resp_hash FROM messages WHERE id = ?")?;
                let mut del_fts = tx.prepare_cached("DELETE FROM entries_fts WHERE rowid = ?")?;
                let mut del_msg = tx.prepare_cached("DELETE FROM messages WHERE id = ?")?;
                let mut del_entry = tx.prepare_cached("DELETE FROM entries WHERE id = ?")?;
                // Content-addressed bodies are refcounted: dropping a row
                // drops its references and any blob that no longer has one.
                let mut dec_blob =
                    tx.prepare_cached("UPDATE blobs SET refcount = refcount - 1 WHERE hash = ?")?;
                let mut gc_blob =
                    tx.prepare_cached("DELETE FROM blobs WHERE hash = ? AND refcount <= 0")?;
                for id in ids {
                    let hashes: Option<(Vec<u8>, Option<Vec<u8>>)> = sel_hashes
                        .query_row([id.0], |r| Ok((r.get(0)?, r.get(1)?)))
                        .ok();
                    del_fts.execute([id.0])?;
                    del_msg.execute([id.0])?;
                    if del_entry.execute([id.0])? > 0 {
                        deleted.push(*id);
                        if let Some((req, resp)) = hashes {
                            for h in std::iter::once(req).chain(resp) {
                                dec_blob.execute([&h])?;
                                gc_blob.execute([&h])?;
                            }
                        }
                    }
                }
            }
            tx.commit()?;
        }
        let n = deleted.len();
        tracing::debug!(rows = n, "history rows deleted");
        if n > 0 {
            self.notify(HistoryEvent::Deleted(deleted));
        }
        Ok(n)
    }

    fn clear(&self) -> HistoryResult<usize> {
        let n = {
            let mut conn = lock(&self.writer);
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute("DELETE FROM entries_fts", [])?;
            tx.execute("DELETE FROM messages", [])?;
            tx.execute("DELETE FROM blobs", [])?;
            let n = tx.execute("DELETE FROM entries", [])?;
            tx.commit()?;
            n
        };
        tracing::debug!(rows = n, "history cleared");
        self.notify(HistoryEvent::Cleared);
        Ok(n)
    }
}

/// Runs `f` on the blocking pool. Fails (instead of panicking) without a
/// tokio runtime.
pub(super) async fn run_blocking<T, F>(f: F) -> HistoryResult<T>
where
    T: Send + 'static,
    F: FnOnce() -> HistoryResult<T> + Send + 'static,
{
    let handle =
        tokio::runtime::Handle::try_current().map_err(|e| HistoryError::Worker(e.to_string()))?;
    handle
        .spawn_blocking(f)
        .await
        .map_err(|e| HistoryError::Worker(e.to_string()))?
}

/// Locks a connection. A poisoned mutex only means another closure panicked
/// mid-operation; its transaction rolled back on drop, so the connection is
/// still consistent.
/// One facet pass in a single read transaction on `conn` (a file store's
/// own facet connection): the rows and the id watermark agree. Checks
/// `cancel` every [`FACET_MEMORY_BATCH`] rows (the progress handler covers
/// the stretches that yield no row).
fn facets_snapshot(
    conn: &mut Connection,
    q: &HistoryQuery,
    cap: u64,
    cancel: &FacetCancel,
) -> HistoryResult<HistoryFacets> {
    let q = HistoryQuery {
        after: None,
        offset: 0,
        // One more than the cap tells "complete" from "cut".
        limit: u32::try_from(cap + 1).unwrap_or(u32::MAX),
        ..q.clone()
    };
    let (sql, params) = q.compile_page(
        "SELECT e.scheme, e.host, e.port, e.method, e.status, e.mime, e.source, e.tls, \
         e.resp_len FROM entries e",
    )?;
    let tx = conn.transaction()?;
    let mut b = FacetBuilder::new();
    let mut complete = true;
    let every = u64::try_from(FACET_MEMORY_BATCH).unwrap_or(256);
    {
        let mut stmt = tx.prepare_cached(&sql)?;
        let mut rows = stmt.query(params_from_iter(params))?;
        while let Some(r) = rows.next()? {
            if b.len() >= cap {
                complete = false;
                break;
            }
            if b.len().is_multiple_of(every) && cancel.is_cancelled() {
                return Err(HistoryError::Cancelled);
            }
            b.push(facet_row(r)?);
        }
    }
    let seq = read_seq(&tx)?;
    tx.commit()?;
    Ok(b.finish(complete, seq.map(HistoryId)))
}

/// One facet row from a `SELECT e.scheme, e.host, e.port, e.method,
/// e.status, e.mime, e.source, e.tls, e.resp_len …` row.
fn facet_row<'r>(r: &'r Row<'_>) -> rusqlite::Result<FacetRow<'r>> {
    let text = |i: usize| -> rusqlite::Result<&'r str> {
        match r.get_ref(i)? {
            rusqlite::types::ValueRef::Text(t) => Ok(std::str::from_utf8(t).unwrap_or("")),
            _ => Ok(""),
        }
    };
    let int = |i: usize| -> rusqlite::Result<Option<i64>> { r.get(i) };
    Ok(FacetRow {
        scheme: Scheme::from_bytes(text(0)?.as_bytes()).unwrap_or(Scheme::Http),
        host: text(1)?,
        port: int(2)?.and_then(|p| u16::try_from(p).ok()).unwrap_or(0),
        method: text(3)?,
        status: int(4)?.and_then(|s| u16::try_from(s).ok()),
        mime: MimeKind::from_db(text(5)?),
        source: text(6)?,
        tls: int(7)?.is_some_and(|t| t != 0),
        response_len: int(8)?.map(|l| u64::try_from(l).unwrap_or(0)),
    })
}

/// The highest id ever assigned (`None`: no row yet).
fn read_seq(conn: &Connection) -> HistoryResult<Option<i64>> {
    Ok(conn
        .prepare_cached("SELECT seq FROM sqlite_sequence WHERE name = 'entries'")?
        .query_row([], |r| r.get(0))
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            e => Err(e),
        })?)
}

/// A sort-key value ordered as SQLite orders [`SortColumn::expr`]: NULL,
/// then numbers, then text by bytes (the BINARY collation).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum SortKey {
    Null,
    Int(i64),
    Text(Vec<u8>),
}

impl SortKey {
    fn of(v: rusqlite::types::ValueRef<'_>) -> Self {
        use rusqlite::types::ValueRef;
        match v {
            ValueRef::Null => Self::Null,
            ValueRef::Integer(i) => Self::Int(i),
            // No sort expression is REAL; truncated, still orderable.
            ValueRef::Real(f) => Self::Int(f as i64),
            ValueRef::Text(t) | ValueRef::Blob(t) => Self::Text(t.to_vec()),
        }
    }
}

/// The pause between two batches of an in-memory facet pass, for a waiting
/// writer to take the lock.
const BATCH_PAUSE: Duration = Duration::from_micros(100);

/// VM steps between two looks at a facet pass's cancel flag.
const PROGRESS_STEPS: std::ffi::c_int = 4096;

/// Lets SQLite stop `conn`'s running statement once `cancel` is set (it
/// then fails with `SQLITE_INTERRUPT`, see [`cancelled_or`]); undone by
/// [`clear_progress`] before the lock is released.
fn set_progress(conn: &Connection, cancel: &FacetCancel) -> HistoryResult<()> {
    let flag = cancel.clone();
    conn.progress_handler(PROGRESS_STEPS, Some(move || flag.is_cancelled()))?;
    Ok(())
}

/// Removes the progress handler [`set_progress`] set.
fn clear_progress(conn: &Connection) {
    // Only fails on a connection that is not owned, which ours always are.
    let _ = conn.progress_handler(0, None::<fn() -> bool>);
}

/// `e`, or [`HistoryError::Cancelled`] when the pass was cancelled (an
/// interrupted statement fails with an ordinary SQLite error).
fn cancelled_or(e: HistoryError, cancel: &FacetCancel) -> HistoryError {
    if cancel.is_cancelled() {
        HistoryError::Cancelled
    } else {
        e
    }
}

pub(super) fn lock(m: &Mutex<Connection>) -> MutexGuard<'_, Connection> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Microseconds since the Unix epoch (negative before it, saturating).
pub(crate) fn to_micros(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_micros()).unwrap_or(i64::MAX),
        Err(e) => i64::try_from(e.duration().as_micros()).map_or(i64::MIN, |m| -m),
    }
}

/// Inverse of [`to_micros`] (saturating at the epoch if unrepresentable).
pub(crate) fn from_micros(us: i64) -> SystemTime {
    let d = Duration::from_micros(us.unsigned_abs());
    if us >= 0 {
        UNIX_EPOCH.checked_add(d)
    } else {
        UNIX_EPOCH.checked_sub(d)
    }
    .unwrap_or(UNIX_EPOCH)
}

fn dur_micros(d: Duration) -> i64 {
    i64::try_from(d.as_micros()).unwrap_or(i64::MAX)
}

fn micros_dur(us: i64) -> Duration {
    Duration::from_micros(u64::try_from(us).unwrap_or(0))
}

fn len_i64(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// Content-addresses `bytes`: upserts the deduped [`blobs`] row (first copy
/// `refcount = 1`, later copies bump it) and returns its SHA-256 hash, which
/// the `messages` row references.
fn store_blob(stmt: &mut rusqlite::CachedStatement<'_>, bytes: &[u8]) -> HistoryResult<[u8; 32]> {
    use sha2::{Digest, Sha256};
    let hash: [u8; 32] = Sha256::digest(bytes).into();
    stmt.execute(params![&hash, len_i64(bytes.len()), bytes])?;
    Ok(hash)
}

/// The first `cap` bytes of the stored message in the `blobs` row `rowid`,
/// read through SQLite's incremental blob I/O, so only the pages that hold
/// them are read (`blobs` is a rowid table and its bytes are stored as
/// they came). `handle` is the caller's one handle, opened on first use and
/// moved to each next row.
fn blob_start<'c>(
    conn: &'c Connection,
    handle: &mut Option<rusqlite::blob::Blob<'c>>,
    rowid: i64,
    cap: usize,
) -> rusqlite::Result<Vec<u8>> {
    let blob = match handle.take() {
        // A handle whose move failed is dropped here (SQLite aborts it).
        Some(mut blob) => {
            blob.reopen(rowid)?;
            handle.insert(blob)
        }
        None => {
            handle.insert(conn.blob_open(rusqlite::MAIN_DB, c"blobs", c"bytes", rowid, true)?)
        }
    };
    let mut out = vec![0; blob.len().min(cap)];
    blob.read_at_exact(&mut out, 0)?;
    Ok(out)
}

/// A fresh random v4 UUID (RFC 4122), lowercase hyphenated, from the
/// system CSPRNG. One is minted per inserted row (spec §3 `id = monotonic
/// + uuid`).
fn new_uuid() -> HistoryResult<String> {
    use ring::rand::SecureRandom;
    let mut b = [0u8; 16];
    ring::rand::SystemRandom::new()
        .fill(&mut b)
        .map_err(|_| HistoryError::Worker("no system randomness for uuid".to_owned()))?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = |r: std::ops::Range<usize>| b[r].iter().map(|x| format!("{x:02x}")).collect::<String>();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        h(0..4),
        h(4..6),
        h(6..8),
        h(8..10),
        h(10..16)
    ))
}

/// The summary of a just-inserted row, normalised exactly as a read-back
/// would produce it (microsecond times).
fn summary_of(
    id: HistoryId,
    e: &NewEntry,
    d: &Derived,
    oversize: bool,
    uuid: String,
) -> HistorySummary {
    let round = |t: SystemTime| from_micros(to_micros(t));
    let round_d = |d: Duration| micros_dur(dur_micros(d));
    HistorySummary {
        id,
        source: e.source.clone(),
        exchange_id: e.exchange_id.filter(|&i| i64::try_from(i).is_ok()),
        started: round(e.started),
        completed: e.completed.map(round),
        timings: EntryTimings {
            connect: e.timings.connect.map(round_d),
            tls: e.timings.tls.map(round_d),
            ttfb: e.timings.ttfb.map(round_d),
            total: e.timings.total.map(round_d),
        },
        client_addr: e.client_addr,
        scheme: e.target.scheme,
        host: e.target.host.clone(),
        port: e.target.port,
        method: d.method.clone(),
        url: d.url.clone(),
        http_version: d.http_version.clone(),
        status: d.status,
        request_len: e.request.len() as u64,
        response_len: e.response.as_ref().map(|r| r.len() as u64),
        mime: d.mime,
        media_type: d.media_type.clone(),
        title: d.title.clone(),
        has_params: d.has_params,
        tls: e.target.scheme == Scheme::Https,
        outcome: e.outcome,
        error: e.error.clone(),
        request_truncated: e.request_truncated,
        response_truncated: e.response_truncated,
        oversize,
        comment: None,
        highlight: None,
        uuid: Some(uuid),
        parent_id: e.parent_id,
        origin_ref: e.origin_ref.clone(),
        session_id: e.session_id.clone(),
        listener_port: e.listener_port,
    }
}

/// Decodes a row selected with [`SUMMARY_COLS`]. Unknown tags degrade to
/// defaults rather than failing, so a file from a newer minor version still
/// lists.
/// Runs a statement compiled by [`HistoryQuery::compile_tally`].
fn read_tally(conn: &Connection, sql: &str, params: Vec<Value>) -> HistoryResult<HistoryTally> {
    let mut stmt = conn.prepare_cached(sql)?;
    let (matched, total, seq, found, before): (i64, i64, Option<i64>, bool, i64) = stmt
        .query_row(params_from_iter(params), |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?;
    Ok(HistoryTally {
        matched: u64::try_from(matched).unwrap_or(0),
        total: u64::try_from(total).unwrap_or(0),
        last_id: seq.map(HistoryId),
        position: found.then(|| u64::try_from(before).unwrap_or(0)),
    })
}

fn summary_from_row(r: &Row<'_>) -> rusqlite::Result<HistorySummary> {
    let opt_dur = |i: usize| -> rusqlite::Result<Option<Duration>> {
        Ok(r.get::<_, Option<i64>>(i)?.map(micros_dur))
    };
    let source: String = r.get(1)?;
    let scheme: String = r.get(10)?;
    let client_addr: Option<String> = r.get(9)?;
    let mime: Option<String> = r.get(19)?;
    let outcome: String = r.get(24)?;
    let highlight: Option<String> = r.get(30)?;
    Ok(HistorySummary {
        id: HistoryId(r.get(0)?),
        source: ToolSource::from_db(&source),
        exchange_id: r
            .get::<_, Option<i64>>(2)?
            .and_then(|i| u64::try_from(i).ok()),
        started: from_micros(r.get(3)?),
        completed: r.get::<_, Option<i64>>(4)?.map(from_micros),
        timings: EntryTimings {
            connect: opt_dur(5)?,
            tls: opt_dur(6)?,
            ttfb: opt_dur(7)?,
            total: opt_dur(8)?,
        },
        client_addr: client_addr.and_then(|a| a.parse::<SocketAddr>().ok()),
        scheme: Scheme::from_bytes(scheme.as_bytes()).unwrap_or(Scheme::Http),
        host: r.get(11)?,
        port: u16::try_from(r.get::<_, i64>(12)?).unwrap_or(0),
        method: r.get(13)?,
        url: r.get(14)?,
        http_version: r.get(15)?,
        status: r
            .get::<_, Option<i64>>(16)?
            .and_then(|s| u16::try_from(s).ok()),
        request_len: u64::try_from(r.get::<_, i64>(17)?).unwrap_or(0),
        response_len: r
            .get::<_, Option<i64>>(18)?
            .map(|l| u64::try_from(l).unwrap_or(0)),
        mime: mime.as_deref().and_then(MimeKind::from_db),
        media_type: r.get(20)?,
        title: r.get(21)?,
        has_params: r.get(22)?,
        tls: r.get(23)?,
        outcome: HistoryOutcome::from_db(&outcome),
        error: r.get(25)?,
        request_truncated: r.get(26)?,
        response_truncated: r.get(27)?,
        oversize: r.get(28)?,
        comment: r.get(29)?,
        highlight: highlight.as_deref().and_then(Highlight::from_db),
        uuid: r.get(31)?,
        parent_id: r.get::<_, Option<i64>>(32)?.map(HistoryId),
        origin_ref: r.get(33)?,
        session_id: r.get(34)?,
        listener_port: r
            .get::<_, Option<i64>>(35)?
            .and_then(|p| u16::try_from(p).ok()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn micros_round_trip() {
        for us in [0, 1, -1, 1_700_000_000_123_456, -86_400_000_000] {
            assert_eq!(to_micros(from_micros(us)), us);
        }
    }

    #[test]
    fn summary_col_count_matches() {
        assert_eq!(SUMMARY_COLS.split(',').count(), SUMMARY_COL_COUNT);
    }
}
