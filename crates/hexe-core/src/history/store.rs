//! [`HistoryStore`]: the SQLite-backed history database.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use rusqlite::types::Value;
use rusqlite::{
    params, params_from_iter, Connection, OpenFlags, OptionalExtension, Row, TransactionBehavior,
};
use tokio::sync::broadcast;

use super::entry::{derive, Derived, NewEntry};
use super::facets::{
    FacetBuilder, FacetCancel, FacetRow, HistoryFacets, RowCount, Tally, TallyRow,
    FACET_MEMORY_BATCH,
};
use super::migrate_pieces::MigrationProgress;
use super::piecestore::{
    apply_packed, opt_blob, pack_batch, pending_batch, read_prefix_with, read_recipe,
    read_recipe_with, work_ahead, HeadMemo, PieceCache, PieceTx,
};
use super::query::{CountGroup, MARKED, NOTED};
use super::schema;
use super::textsearch::{register_text_hit, HitSlot, Scan, TextSearch};
use super::{
    EntryTimings, Highlight, HistoryCursor, HistoryError, HistoryEvent, HistoryId, HistoryOutcome,
    HistoryQuery, HistoryRecord, HistoryResult, HistorySummary, HistoryTally, MimeKind, ToolSource,
};
use super::{SortColumn, SortDir};
use crate::http::HttpMessage;
use crate::net::Scheme;
use crate::pieces::template::endpoint_key;
use crate::proxy::WireFacts;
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
    /// Shared by the handles only: when the last one goes, the background
    /// packer is told to stop.
    _handle: Arc<Handle>,
    pub(super) inner: Arc<Inner>,
}

/// What the store's handles share besides the store (see
/// [`HistoryStore`]'s `_handle`).
struct Handle {
    stop: Arc<AtomicBool>,
}

impl Drop for Handle {
    /// Never waits (it may run on an async worker): the packer looks at
    /// `stop` before every piece and every step, and holds the store only
    /// through a strong reference of its own while it works, so the
    /// connections live until it lets go and are then closed on its
    /// blocking thread.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// The background packer's state (`piecestore`: packing is deferred). At
/// most one job runs; a job that finds nothing more to do ends, and the
/// next write that leaves pending pieces starts another.
struct Packer {
    /// Set when the last handle is dropped: the job lets go of the store.
    stop: Arc<AtomicBool>,
    /// Background packing is switched off
    /// ([`HistoryStore::set_background_packing`]).
    off: AtomicBool,
    /// Pieces may be pending.
    dirty: AtomicBool,
    /// Free pages are worth handing back though nothing is pending: rows
    /// were deleted, or the file opened with many (QA-PS3-4, QA-PS3-5).
    reclaim: AtomicBool,
    /// A job is scheduled or running.
    scheduled: Mutex<bool>,
    /// When the store was opened, and the last write since then (ms).
    opened: Instant,
    last_write_ms: AtomicU64,
}

/// A write this recent means a burst may be under way: the packer waits
/// this long before its next batch.
const PACK_DEBOUNCE: Duration = Duration::from_millis(20);
/// The packer's pause after a failed batch, and how many it takes before
/// the job gives up (the next write, or the next open, starts another).
const PACK_RETRY_PAUSE: Duration = Duration::from_millis(500);
const PACK_RETRIES: u32 = 3;
/// Pages one `incremental_vacuum` step hands back (256 KiB of 4 KiB
/// pages: a hold of the writer of a few milliseconds).
const RECLAIM_PAGES: i64 = 64;
/// Steps between passive checkpoints, so the log the moved pages go
/// through starts over instead of growing by all of them.
const RECLAIM_CHECKPOINT_EVERY: u32 = 16;
/// Most steps of one reclaim (64 GiB of 4 KiB pages; it ends when nothing
/// is free long before).
const RECLAIM_STEPS: u32 = 1 << 20;
/// A file opened with more free pages than this share of its pages
/// (one in four) and [`RECLAIM_AT_OPEN_BYTES`] gives them back
/// (QA-PS3-4): in the background when it is laid out for it, else by
/// finishing the compaction an interrupted upgrade left undone.
const RECLAIM_AT_OPEN_SHARE: i64 = 4;
/// See [`RECLAIM_AT_OPEN_SHARE`].
const RECLAIM_AT_OPEN_BYTES: i64 = 8 * 1024 * 1024;
/// The write-ahead log is cut back to this size when it starts over, so
/// the pages a reclaim moved through it do not stay on the disk as a
/// large log.
pub(super) const WAL_SIZE_LIMIT: i64 = 8 * 1024 * 1024;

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
    /// The writer's memory of piece rows (see [`PieceCache`]). Locked after
    /// `writer`, never before it.
    pieces: Mutex<PieceCache>,
    /// The background packer.
    packer: Packer,
    /// Text search: the write generation and the cached hit sets.
    text: TextSearch,
    /// The hit set each connection's running statement tests against
    /// (`hexe_text_hit`): the writer's, the reader's, the bulk reader's.
    hits: [HitSlot; 3],
}

/// Index into [`Inner::hits`]: the writer connection.
const WRITER: usize = 0;
/// Index into [`Inner::hits`]: the read connection.
const READER: usize = 1;
/// Index into [`Inner::hits`]: the bulk read connection.
const BULK: usize = 2;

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

    /// A row whose exchange has no proper answer. `outcome` is
    /// [`HistoryOutcome::Failed`], `RequestDropped` or `RespondedByHook`
    /// (observed as any other row, unless this is implemented), or `Pending`:
    /// a row stored while its exchange waits (CQ-5), whose full observation
    /// follows with the same id; nothing happens for it by default.
    #[allow(clippy::too_many_arguments)] // `observe_insert_at` and how it ended
    fn observe_unanswered(
        &self,
        id: HistoryId,
        source: &ToolSource,
        target: &crate::net::Target,
        started_ms: i64,
        request: &[u8],
        response: Option<&[u8]>,
        outcome: HistoryOutcome,
    ) {
        if outcome != HistoryOutcome::Pending {
            self.observe_insert_at(id, source, target, started_ms, request, response);
        }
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

    fn observe_unanswered(
        &self,
        id: HistoryId,
        source: &ToolSource,
        target: &crate::net::Target,
        started_ms: i64,
        request: &[u8],
        response: Option<&[u8]>,
        outcome: HistoryOutcome,
    ) {
        for obs in &self.0 {
            let ran = crate::contain::contained(|| {
                obs.observe_unanswered(id, source, target, started_ms, request, response, outcome);
            });
            if let Err(e) = ran {
                tracing::warn!(error = %e, "a history insert observer panicked");
            }
        }
    }
}

/// Shows `obs` the row `id` made from `e`.
fn observe(obs: &dyn InsertObserver, id: HistoryId, e: &NewEntry, started_ms: i64) {
    let request = e.request.as_bytes();
    let response = e.response.as_ref().map(HttpMessage::as_bytes);
    match e.outcome {
        HistoryOutcome::Pending
        | HistoryOutcome::Failed
        | HistoryOutcome::RequestDropped
        | HistoryOutcome::RespondedByHook => obs.observe_unanswered(
            id, &e.source, &e.target, started_ms, request, response, e.outcome,
        ),
        _ => obs.observe_insert_at(id, &e.source, &e.target, started_ms, request, response),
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
const SUMMARY_FIXED: &str = "e.id, e.source, e.exchange_id, e.started_us, e.completed_us, \
     e.connect_us, e.tls_us, e.ttfb_us, e.total_us, e.client_addr, e.scheme, e.host, e.port, \
     e.method, e.url, e.http_version, e.status, e.req_len, e.resp_len, e.mime, e.media_type, \
     e.title, e.has_params, e.tls, e.outcome, e.error, e.req_truncated, e.resp_truncated, \
     e.oversize, e.comment, e.highlight, e.uuid, e.parent_id, e.origin_ref, e.session_id, \
     e.listener_port, (SELECT w.rules FROM rewrites w WHERE w.entry_id = e.id), \
     (SELECT f.facts FROM wire_facts f WHERE f.entry_id = e.id)";
/// [`SUMMARY_FIXED`] and the row's tags.
static SUMMARY_COLS: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| format!("{SUMMARY_FIXED}, {}", super::tags::ROW_TAGS));
const SUMMARY_COL_COUNT: usize = 39;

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

#[cfg(test)]
impl HistoryStore {
    /// Text-search hit sets kept right now.
    pub(crate) fn text_sets_kept(&self) -> usize {
        self.inner.text.cached()
    }

    /// The packer's job is asked to hand free pages back.
    pub(crate) fn reclaim_wanted(&self) -> bool {
        self.inner.packer.reclaim.load(Ordering::SeqCst)
    }

    /// The packer's job is scheduled or running (it clears this as its
    /// last act, after its final checkpoint).
    pub(crate) fn packer_busy(&self) -> bool {
        *self
            .inner
            .packer
            .scheduled
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Rows in the head map, `None` when it is not built or past its caps.
    pub(crate) fn head_map_rows(&self) -> Option<usize> {
        self.inner.text.head_map_rows()
    }

    /// Pieces the writer remembers right now.
    pub(crate) fn pieces_remembered(&self) -> usize {
        self.inner
            .pieces
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }

    /// Template bytes the writer read back so far (PS4 refinement).
    pub(crate) fn template_bytes_read(&self) -> u64 {
        self.inner
            .pieces
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .template_read
    }
}

impl HistoryStore {
    /// Opens (creating if needed) the history file at `path`, enables WAL
    /// and migrates the schema.
    pub async fn open(path: impl Into<PathBuf>, options: StoreOptions) -> HistoryResult<Self> {
        Self::open_with_progress(path, options, |_| {}).await
    }

    /// [`Self::open`], reporting what a migration to the piece store
    /// (schema v9) is doing. A file from an older build that holds
    /// messages is first copied to `<name>.pre-pieces` beside it (a fresh
    /// copy on every attempt; without one nothing is migrated and the open
    /// fails), then rewritten and checked in one transaction, then
    /// compacted. `progress` is called on the blocking thread, only when
    /// such a migration runs (or the compaction of one stopped earlier is
    /// finished: [`MigrationProgress::Compacting`] alone), with counts,
    /// sizes and paths, never traffic.
    pub async fn open_with_progress(
        path: impl Into<PathBuf>,
        options: StoreOptions,
        progress: impl Fn(MigrationProgress) + Send + 'static,
    ) -> HistoryResult<Self> {
        let path = path.into();
        let store =
            run_blocking(move || Self::open_file(path, options, &mut |p| progress(p))).await?;
        store.schedule_pack();
        Ok(store)
    }

    /// A private in-memory database (lost when the last handle drops).
    pub async fn open_in_memory(options: StoreOptions) -> HistoryResult<Self> {
        run_blocking(move || {
            let scope = schema::ScopeSlot::default();
            let hits: [HitSlot; 3] = Default::default();
            let mut conn = Connection::open_in_memory()?;
            schema::configure(&conn, options.busy_timeout)?;
            schema::register_in_scope(&conn, scope.clone())?;
            register_text_hit(&conn, hits[WRITER].clone())?;
            schema::migrate(&mut conn)?;
            Ok(Self::from_parts(
                conn, None, None, options, None, scope, hits,
            ))
        })
        .await
    }

    fn open_file(
        path: PathBuf,
        options: StoreOptions,
        progress: &mut dyn FnMut(MigrationProgress),
    ) -> HistoryResult<Self> {
        // Before anything reads the path: a received project may hold a
        // link here, and SQLite would write captured traffic through it.
        if let Some(bad) = crate::project::fsutil::irregular_database_file(&path) {
            return Err(HistoryError::NotAFile(bad));
        }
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
        let hits: [HitSlot; 3] = Default::default();
        let before_bytes = file_bytes(&path);
        let mut writer = open()?;
        // A new file is laid out for incremental vacuuming before its first
        // table, so the space the packer frees goes back to the disk
        // (`reclaim`). An existing file is left alone here (on one the
        // pragma asks for a write); the migration sets it before its
        // compaction.
        //
        // A file due for the upgrade that cannot even be set up or read (a
        // read-only folder refuses the files SQLite needs) failed its
        // upgrade; it is not a damaged file (QA-PS3-1). The header says
        // so before SQLite touches the file; SQLite's own answer wins
        // when it can give one. A lock stays a lock: the project is open
        // elsewhere, and the app says so.
        let header_due = schema::header_needs_pieces_upgrade(&path);
        let mut setup = |writer: &mut Connection| -> HistoryResult<schema::Migrated> {
            // Its page-cache pragma already reads the file.
            schema::configure(writer, options.busy_timeout)?;
            schema::register_in_scope(writer, scope.clone())?;
            register_text_hit(writer, hits[WRITER].clone())?;
            let pages: i64 = writer.query_row("PRAGMA page_count", [], |r| r.get(0))?;
            if pages == 0 {
                writer.pragma_update(None, "auto_vacuum", "INCREMENTAL")?;
            }
            schema::enable_wal(writer)?;
            writer.pragma_update(None, "journal_size_limit", WAL_SIZE_LIMIT)?;
            schema::migrate_with(writer, Some(&path), &mut *progress)
        };
        let migrated = setup(&mut writer).map_err(|e| {
            let due = schema::pieces_upgrade_due(&writer).unwrap_or(header_due);
            if due && !e.is_locked() {
                super::migrate_pieces::upgrade_failed(e)
            } else {
                e
            }
        })?;
        // A file not migrated now may hold free pages an earlier run left
        // (a stopped compaction, deletes): QA-PS3-4.
        let reclaim_due = migrated.rewritten == 0 && free_space_at_open(&writer, progress);
        if migrated.rewritten > 0 {
            // The old layout's pages are free now. Compacting is done here,
            // while this is the file's only connection: the read
            // connections below and the other stores on the file (findings,
            // assets) open later. A failure leaves a valid, larger file.
            progress(MigrationProgress::Compacting);
            compact(&writer);
            let after_bytes = file_bytes(&path);
            tracing::info!(
                rows = migrated.rewritten,
                before_bytes,
                after_bytes,
                "history moved to the piece store"
            );
            progress(MigrationProgress::Finished {
                before_bytes,
                after_bytes,
                backup: migrated.backup,
            });
        }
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
        register_text_hit(&reader, hits[READER].clone())?;
        reader.pragma_update(None, "query_only", "ON")?;
        let bulk = open()?;
        schema::configure(&bulk, options.busy_timeout)?;
        schema::register_in_scope(&bulk, scope.clone())?;
        register_text_hit(&bulk, hits[BULK].clone())?;
        bulk.pragma_update(None, "query_only", "ON")?;
        // A single sequential pass gains little from a big page cache.
        bulk.pragma_update(None, "cache_size", -2_048)?;
        // Pieces a previous run left unpacked (it quit or crashed first).
        let pending: bool = writer.query_row(
            "SELECT EXISTS (SELECT 1 FROM pieces WHERE codec = 2)",
            [],
            |r| r.get(0),
        )?;
        tracing::debug!("history database opened");
        let store = Self::from_parts(
            writer,
            Some(reader),
            Some(bulk),
            options,
            Some(path),
            scope,
            hits,
        );
        store.inner.packer.dirty.store(pending, Ordering::SeqCst);
        store
            .inner
            .packer
            .reclaim
            .store(reclaim_due, Ordering::SeqCst);
        Ok(store)
    }

    fn from_parts(
        writer: Connection,
        reader: Option<Connection>,
        bulk: Option<Connection>,
        options: StoreOptions,
        path: Option<PathBuf>,
        scope: schema::ScopeSlot,
        hits: [HitSlot; 3],
    ) -> Self {
        let (events, _) = broadcast::channel(options.event_capacity.max(1));
        let stop = Arc::new(AtomicBool::new(false));
        Self {
            _handle: Arc::new(Handle {
                stop: Arc::clone(&stop),
            }),
            inner: Arc::new(Inner {
                packer: Packer {
                    stop,
                    // The crate's own tests pack when they say so
                    // (`pack_pending`), so none depends on timing.
                    off: AtomicBool::new(cfg!(test)),
                    dirty: AtomicBool::new(false),
                    reclaim: AtomicBool::new(false),
                    scheduled: Mutex::new(false),
                    opened: Instant::now(),
                    last_write_ms: AtomicU64::new(0),
                },
                writer: Mutex::new(writer),
                reader: reader.map(Mutex::new),
                bulk: bulk.map(Mutex::new),
                events,
                options,
                path,
                scope,
                observer: std::sync::RwLock::new(None),
                pieces: Mutex::new(PieceCache::default()),
                text: TextSearch::default(),
                hits,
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
        let done = run_blocking(move || inner.insert(entries)).await;
        self.schedule_pack();
        done
    }

    /// Packs every body piece that is still stored as it came, now, and
    /// returns how many became zstd. Inserts never compress (it would
    /// dominate their cost): new body pieces are left *pending* and packed
    /// by a background pass shortly after. This drains that to-do list in
    /// the caller's time instead: before a clean shutdown, in a benchmark,
    /// in a test. Safe to call at any time and alongside the background
    /// pass; with nothing pending it does nothing.
    pub async fn pack_pending(&self) -> HistoryResult<u64> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || inner.pack_all()).await
    }

    /// Switches the background packing pass on or off (on by default). Off,
    /// pending pieces stay as they are (readable as ever) until
    /// [`Self::pack_pending`] or a later run packs them.
    pub fn set_background_packing(&self, on: bool) {
        self.inner.packer.off.store(!on, Ordering::SeqCst);
        if on {
            self.schedule_pack();
        }
    }

    /// Starts the background packer if pieces may be pending (or free
    /// pages are worth handing back) and none is running. Needs a tokio
    /// runtime (without one nothing is started; the next call tries again).
    fn schedule_pack(&self) {
        let p = &self.inner.packer;
        if p.off.load(Ordering::SeqCst)
            || !(p.dirty.load(Ordering::SeqCst) || p.reclaim.load(Ordering::SeqCst))
        {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        {
            let mut scheduled = p.scheduled.lock().unwrap_or_else(PoisonError::into_inner);
            if *scheduled {
                return;
            }
            *scheduled = true;
        }
        let store = Arc::downgrade(&self.inner);
        let stop = Arc::clone(&p.stop);
        // Detached: the job ends by itself (nothing pending, or the store
        // is gone).
        drop(runtime.spawn_blocking(move || pack_job(&store, &stop)));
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
        let done = run_blocking(move || inner.complete(id, &entry)).await;
        self.schedule_pack();
        done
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

    /// Which of the rows `ids` were answered with a 407 that the upstream
    /// proxy or the server may have written ([`WireFacts::refused`]).
    pub async fn refused_rows(&self, ids: Vec<HistoryId>) -> HistoryResult<HashSet<HistoryId>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || inner.refused_rows(&ids)).await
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

    /// Deletes rows; returns how many existed. The space they held goes
    /// back to the disk in the background (QA-PS3-5).
    pub async fn delete(&self, ids: Vec<HistoryId>) -> HistoryResult<usize> {
        let inner = Arc::clone(&self.inner);
        let done = run_blocking(move || inner.delete(&ids)).await;
        self.reclaim_after(&done);
        done
    }

    /// Deletes every row; returns how many there were. Ids are not reused.
    /// The space they held goes back to the disk in the background.
    pub async fn clear(&self) -> HistoryResult<usize> {
        let inner = Arc::clone(&self.inner);
        let done = run_blocking(move || inner.clear()).await;
        self.reclaim_after(&done);
        done
    }

    /// After a delete that removed rows, the packer's job hands the freed
    /// pages back ([`Inner::reclaim`]), off the caller's thread.
    fn reclaim_after(&self, done: &HistoryResult<usize>) {
        if matches!(done, Ok(n) if *n > 0) && self.inner.path.is_some() {
            self.inner.packer.reclaim.store(true, Ordering::SeqCst);
            self.schedule_pack();
        }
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
        // Cutting and hashing also happen before the lock, on several
        // threads for a batch. Nothing is packed here (`piecestore`).
        let messages: Vec<&[u8]> = entries
            .iter()
            .flat_map(|e| {
                std::iter::once(e.request.as_bytes())
                    .chain(e.response.as_ref().map(HttpMessage::as_bytes))
            })
            .collect();
        let ahead = work_ahead(&messages);
        self.write_tx(|tx, pieces| {
            {
                let mut plans = ahead.plans.into_iter();
                let mut ins_entry = tx.prepare_cached(INSERT_ENTRY)?;
                let mut ins_msg = tx.prepare_cached(
                    "INSERT INTO messages (id, req_recipe, resp_recipe) VALUES (?, ?, ?)",
                )?;
                let mut ins_fts = tx.prepare_cached(
                    "INSERT INTO entries_fts (rowid, url, host) VALUES (?, ?, ?)",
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
                    // Content-addressed pieces: a head line or body piece
                    // already present just gains a reference.
                    let request = pieces.store_planned(e.request.as_bytes(), plans.next(), None)?;
                    let response = match e.response.as_ref() {
                        Some(r) => Some(pieces.store_planned(
                            r.as_bytes(),
                            plans.next(),
                            endpoint_key(e.request.as_bytes()),
                        )?),
                        None => None,
                    };
                    ins_msg.execute(params![id, request, response])?;
                    ins_fts.execute(params![id, d.url, e.target.host])?;
                    // MR: the request as the client sent it, beside the
                    // bytes sent (inline: rewrites are rare and small).
                    if let (Some(orig), Some(rules)) = (&e.request_original, rules_text(e)) {
                        tx.prepare_cached(
                            "INSERT OR REPLACE INTO rewrites (entry_id, rules, original) \
                             VALUES (?, ?, ?)",
                        )?
                        .execute(params![id, rules, orig.as_bytes()])?;
                    }
                    store_wire_facts(tx, id, e)?;
                    summaries.push(summary_of(HistoryId(id), e, d, oversize, uuid.clone()));
                }
            }
            Ok(())
        })?;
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
            for (s, e) in summaries.iter().zip(&entries) {
                // The start as a later read of the row gives it (`exchanges`).
                observe(&*obs, s.id, e, to_micros(e.started) / 1000);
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
        let summary = self.write_tx(|tx, pieces| {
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
                return Ok(None);
            }
            let old: (Vec<u8>, Option<Vec<u8>>) = tx.query_row(
                "SELECT req_recipe, resp_recipe FROM messages WHERE id = ?",
                [id.0],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            // The new messages gain their references first and the counts
            // are written gains before losses, so a piece that did not
            // change (the request, most head lines) is never collected
            // between.
            let request = pieces.store_message(e.request.as_bytes())?;
            let response = match e.response.as_ref() {
                Some(r) => Some(pieces.store_planned(
                    r.as_bytes(),
                    None,
                    endpoint_key(e.request.as_bytes()),
                )?),
                None => None,
            };
            tx.execute(
                "UPDATE messages SET req_recipe = ?, resp_recipe = ? WHERE id = ?",
                params![request, response, id.0],
            )?;
            pieces.release(&old.0);
            if let Some(old) = &old.1 {
                pieces.release(old);
            }
            tx.execute("DELETE FROM entries_fts WHERE rowid = ?", [id.0])?;
            tx.execute(
                "INSERT INTO entries_fts (rowid, url, host) VALUES (?, ?, ?)",
                params![id.0, d.url, e.target.host],
            )?;
            store_wire_facts(tx, id.0, e)?;
            let summary = tx.query_row(
                &format!("SELECT {} FROM entries e WHERE e.id = ?", *SUMMARY_COLS),
                [id.0],
                summary_from_row,
            )?;
            // The row's bytes change in place: kept text-search results
            // evaluate it again (noted before and after the commit).
            self.text.row_changed(id.0);
            Ok(Some(summary))
        })?;
        self.text.row_changed(id.0);
        let Some(summary) = summary else {
            // Deleted meanwhile, or not pending: nothing was touched.
            return Ok(None);
        };
        // The row's one observer call (Canary, hooks, graph): now, with its
        // end in hand, as an ordinary insert gets it.
        if let Some(obs) = self
            .observer
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
        {
            observe(&*obs, id, e, to_micros(summary.started) / 1000);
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
            "SELECT e.id, e.source, e.req_len, e.resp_len, m.req_recipe, m.resp_recipe \
             FROM entries e JOIN messages m ON m.id = e.id \
             WHERE e.outcome != 'pending' \
             ORDER BY e.id ASC",
        )?;
        let mut rows = stmt.query([])?;
        let mut n = 0u64;
        let mut memo = HeadMemo::default();
        // The pieces are read while this statement is stepping, so a row
        // and its pieces come from the same snapshot of the file.
        while let Some(row) = rows.next()? {
            let id = HistoryId(row.get(0)?);
            let source = ToolSource::from_db(&row.get::<_, String>(1)?);
            let request =
                read_recipe_with(&conn, recipe_of(row, 4)?, recorded(row.get(2)?), &mut memo)?;
            let response = match opt_blob(row, 5)? {
                Some(recipe) => Some(read_recipe_with(
                    &conn,
                    recipe,
                    recorded(row.get(3)?),
                    &mut memo,
                )?),
                None => None,
            };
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
        let mut after = 0i64;
        let mut n = 0u64;
        loop {
            let page = {
                let conn = self.read();
                // Only the recipes come back with the row: under the piece
                // store (schema v9) a message is a recipe of pieces, never
                // one stored value. Each message is put together below
                // from as many pieces as `cap` needs, so a huge body is
                // never loaded for a capped read.
                let mut stmt = conn.prepare_cached(
                    "SELECT e.id, e.source, e.scheme, e.host, e.port, \
                     e.req_len, e.resp_len, m.req_recipe, m.resp_recipe \
                     FROM entries e \
                     JOIN messages m ON m.id = e.id \
                     WHERE e.outcome != 'pending' AND e.id > ?1 \
                     ORDER BY e.id ASC LIMIT ?2",
                )?;
                let mut rows = stmt.query(rusqlite::params![after, PAGE])?;
                // The pieces are read while the statement is still
                // stepping, so a row and its pieces come from the same
                // snapshot of the file.
                let mut memo = HeadMemo::default();
                let mut page = Vec::new();
                let mut held = 0usize;
                while held < PAGE_BYTES {
                    let Some(r) = rows.next()? else {
                        break;
                    };
                    let request = read_prefix_with(
                        &conn,
                        recipe_of(r, 7)?,
                        recorded(r.get(5)?),
                        cap,
                        &mut memo,
                    )?;
                    let response = match opt_blob(r, 8)? {
                        Some(recipe) => Some(read_prefix_with(
                            &conn,
                            recipe,
                            recorded(r.get(6)?),
                            cap,
                            &mut memo,
                        )?),
                        None => None,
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
        // Only the recipes come back with the row. The start of a message
        // is read below from as many pieces as its cap needs, so a huge
        // body is never loaded for a capped read. A response past the
        // sniff limit is not read at all (the rule the live path follows,
        // see `RESPONSE_SNIFF_MAX`).
        let mut stmt = conn.prepare_cached(&format!(
            "SELECT e.id, e.source, e.host, e.port, e.started_us, e.req_len, e.resp_len, \
             m.req_recipe, m.resp_recipe, e.outcome = 'pending' \
             FROM entries e \
             JOIN messages m ON m.id = e.id \
             WHERE {filter} ORDER BY e.id {order} LIMIT ?2"
        ))?;
        let head_cap = crate::graph::observe::RESPONSE_HEAD_CAP;
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let sniff = u64::try_from(crate::graph::observe::RESPONSE_SNIFF_MAX).unwrap_or(u64::MAX);
        let mut rows = stmt.query(rusqlite::params![bound, limit])?;
        // The pieces are read while the statement is still stepping, so
        // both read the same snapshot of the file.
        let mut out = Vec::new();
        let mut memo = HeadMemo::default();
        while let Some(r) = rows.next()? {
            let request = read_prefix_with(
                &conn,
                recipe_of(r, 7)?,
                recorded(r.get(5)?),
                request_cap,
                &mut memo,
            )?;
            let resp_len = recorded(r.get(6)?);
            let response_head = match opt_blob(r, 8)? {
                Some(recipe) if resp_len <= sniff => {
                    read_prefix_with(&conn, recipe, resp_len, head_cap, &mut memo)?
                }
                _ => Vec::new(),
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

    /// Runs `work` in one immediate write transaction with the pieces'
    /// write side: the reference counts are written before the commit, the
    /// writer's piece cache learns from it only after the commit and is
    /// emptied when anything fails (the transaction rolled back).
    fn write_tx<T>(
        &self,
        work: impl FnOnce(&rusqlite::Transaction<'_>, &mut PieceTx<'_>) -> HistoryResult<T>,
    ) -> HistoryResult<T> {
        let mut conn = lock(&self.writer);
        let mut cache = self.pieces.lock().unwrap_or_else(PoisonError::into_inner);
        let done = (|| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let mut pieces = PieceTx::new(&tx, &cache);
            let out = work(&tx, &mut pieces)?;
            pieces.flush()?;
            let changes = pieces.finish();
            tx.commit()?;
            Ok((out, changes))
        })();
        match done {
            Ok((out, changes)) => {
                let p = &self.packer;
                if changes.pending > 0 {
                    p.dirty.store(true, Ordering::SeqCst);
                }
                let now = u64::try_from(p.opened.elapsed().as_millis()).unwrap_or(u64::MAX);
                p.last_write_ms.store(now, Ordering::Relaxed);
                cache.apply(changes);
                Ok(out)
            }
            Err(e) => {
                cache.clear();
                Err(e)
            }
        }
    }

    /// One step of the packer: reads a batch of pending pieces (on the
    /// read connection), packs it holding no lock, and writes it back in
    /// one short transaction. `stop` is asked before each piece; once it
    /// says yes nothing more is packed or written. Returns how many pieces
    /// the batch held and how many became zstd.
    fn pack_step(&self, stop: &(dyn Fn() -> bool + Sync)) -> HistoryResult<(usize, u64)> {
        let batch = {
            let conn = self.read();
            pending_batch(&conn)?
        };
        if batch.is_empty() || stop() {
            return Ok((0, 0));
        }
        let done = pack_batch(&batch, stop);
        if done.is_empty() {
            return Ok((0, 0));
        }
        let mut conn = lock(&self.writer);
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (packed, _) = apply_packed(&tx, &done)?;
        tx.commit()?;
        Ok((batch.len(), packed))
    }

    /// Packs until nothing is pending ([`HistoryStore::pack_pending`]).
    fn pack_all(&self) -> HistoryResult<u64> {
        let mut packed = 0u64;
        loop {
            // Every piece of a batch is settled (or was collected
            // meanwhile), so the next batch is another one.
            let (seen, zstd) = self.pack_step(&|| false)?;
            if seen == 0 {
                self.reclaim(&|| false, false)?;
                return Ok(packed);
            }
            packed += zstd;
        }
    }

    /// Hands the file's free pages back to the disk after packing (a file
    /// laid out for it: `auto_vacuum = INCREMENTAL`, new files and migrated
    /// ones), [`RECLAIM_PAGES`] at a time, each step a short hold of the
    /// writer with a breath between, and stops when `stop` says so or, with
    /// `yield_to_writes` (the background pass), when a write came in just
    /// now (the next drain goes on). Then a passive checkpoint,
    /// so the main file shrinks. Returns how many pages were handed back.
    fn reclaim(&self, stop: &dyn Fn() -> bool, yield_to_writes: bool) -> HistoryResult<u64> {
        if self.path.is_none() {
            return Ok(0);
        }
        let free = |conn: &Connection| -> HistoryResult<i64> {
            Ok(conn.query_row("PRAGMA freelist_count", [], |r| r.get(0))?)
        };
        {
            let conn = lock(&self.writer);
            let mode: i64 = conn.query_row("PRAGMA auto_vacuum", [], |r| r.get(0))?;
            // 2: incremental. Any other file keeps its free pages for the
            // next inserts, as before.
            if mode != 2 || free(&conn)? == 0 {
                return Ok(0);
            }
        }
        let p = &self.packer;
        let mut handed = 0u64;
        for step in 1..=RECLAIM_STEPS {
            if stop() {
                break;
            }
            let now = u64::try_from(p.opened.elapsed().as_millis()).unwrap_or(u64::MAX);
            if yield_to_writes
                && now.saturating_sub(p.last_write_ms.load(Ordering::Relaxed))
                    < PACK_DEBOUNCE.as_millis() as u64
            {
                // A burst may be under way: the next drain goes on.
                break;
            }
            let (before, after) = {
                let conn = lock(&self.writer);
                let before = free(&conn)?;
                if before == 0 {
                    break;
                }
                // The pragma frees one page per step (a row each): run
                // it to the end, not one step as `execute_batch` does.
                let mut stmt =
                    conn.prepare_cached(&format!("PRAGMA incremental_vacuum({RECLAIM_PAGES})"))?;
                let mut rows = stmt.query([])?;
                while rows.next()?.is_some() {}
                (before, free(&conn)?)
            };
            if after >= before {
                break;
            }
            handed += before.abs_diff(after);
            if step % RECLAIM_CHECKPOINT_EVERY == 0 {
                let conn = lock(&self.writer);
                conn.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()))?;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        if handed > 0 {
            let conn = lock(&self.writer);
            conn.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()))?;
            tracing::debug!(pages = handed, "history free space handed back");
        }
        Ok(handed)
    }

    /// Which of [`Self::hits`] belongs to the connection [`Self::read`]
    /// hands out.
    fn read_slot(&self) -> usize {
        if self.reader.is_some() {
            READER
        } else {
            WRITER
        }
    }

    /// Works out the rows `q`'s text filter matches, on `conn` (whose hit
    /// slot is `slot`), for the statement that follows on it.
    fn text_ready(
        &self,
        conn: &Connection,
        slot: usize,
        q: &HistoryQuery,
        cancel: Option<&FacetCancel>,
    ) -> HistoryResult<()> {
        let Some(slot) = self.hits.get(slot) else {
            return Ok(());
        };
        self.text
            .prepare(conn, slot, q.text.as_deref(), q.search_bodies, &|| {
                cancel.is_some_and(FacetCancel::is_cancelled)
            })
    }

    /// [`Self::text_ready`] inside a read transaction on `conn`, returned
    /// for the caller to hold while its statement runs: the hit set and
    /// the statement then read the same snapshot of the file. `None`
    /// without a text filter (nothing to prepare, no transaction).
    fn text_snapshot<'c>(
        &self,
        conn: &'c Connection,
        slot: usize,
        q: &HistoryQuery,
        cancel: Option<&FacetCancel>,
    ) -> HistoryResult<Option<rusqlite::Transaction<'c>>> {
        if q.text.as_deref().is_none_or(str::is_empty) {
            return Ok(None);
        }
        let tx = conn.unchecked_transaction()?;
        self.text_ready(&tx, slot, q, cancel)?;
        Ok(Some(tx))
    }

    fn query(&self, q: &HistoryQuery) -> HistoryResult<Vec<HistorySummary>> {
        let (sql, params) = q.compile_page(&format!("SELECT {} FROM entries e", *SUMMARY_COLS))?;
        let conn = self.read();
        let _snapshot = self.text_snapshot(&conn, self.read_slot(), q, None)?;
        let mut stmt = conn.prepare_cached(&sql)?;
        let rows = stmt.query_map(params_from_iter(params), summary_from_row)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    fn count(&self, q: &HistoryQuery) -> HistoryResult<u64> {
        let filter = q.compile_filter();
        let sql = format!("SELECT count(*) FROM entries e{}", filter.where_sql);
        let conn = self.read();
        let _snapshot = self.text_snapshot(&conn, self.read_slot(), q, None)?;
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
        let (sql, params) = q.compile_page(&format!("SELECT {} FROM entries e", *SUMMARY_COLS))?;
        let (tally_sql, tally_params) = q.compile_tally(at)?;
        let mut conn = self.read();
        // One read transaction: both statements (and the text filter's
        // hit set) see the same snapshot.
        let slot = self.read_slot();
        let tx = conn.transaction()?;
        self.text_ready(&tx, slot, q, None)?;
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
                let out = facets_snapshot(&mut conn, q, cap, cancel, &|tx| {
                    self.text_ready(tx, BULK, q, Some(cancel))
                });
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
        // What the text filter's scan remembers from batch to batch.
        let mut scan: Option<Scan> = None;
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
                 e.tls, e.resp_len, {MARKED}, {NOTED}, {}, e.id FROM entries e{} ORDER BY e.id",
                column.expr(),
                filter.where_sql,
            );
            let conn = self.read();
            set_progress(&conn, cancel)?;
            let batch = (|| -> HistoryResult<()> {
                // The hits of this batch's rows only: the pass holds the
                // connection for a batch, never for a scan of the store.
                if let Some(slot) = self.hits.get(self.read_slot()) {
                    self.text.prepare_window(
                        &conn,
                        slot,
                        q.text.as_deref(),
                        q.search_bodies,
                        (lo, hi),
                        &mut scan,
                        &|| cancel.is_cancelled(),
                    )?;
                }
                let mut stmt = conn.prepare_cached(&sql)?;
                let mut rows = stmt.query(params_from_iter(filter.params))?;
                while let Some(r) = rows.next()? {
                    if b.len() >= cap {
                        complete = false;
                        break;
                    }
                    b.push(facet_row(r)?);
                    if column != SortColumn::Id {
                        keys.push((SortKey::of(r.get_ref(11)?), r.get(12)?));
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
        let mut facets = b.finish(complete, top.map(HistoryId));
        for (group, q) in q.count_passes() {
            let (tally, more) = self.tally_batched(&q, end, cap, cancel)?;
            write_group(group, tally, more, &mut facets);
        }
        facets.counts.set_tags(self.tags_batched(q, end, cancel)?);
        Ok(facets)
    }

    /// Rows per tag of `q` without its own tag terms, in id batches as
    /// [`Self::tally_batched`] reads.
    fn tags_batched(
        &self,
        q: &HistoryQuery,
        end: i64,
        cancel: &FacetCancel,
    ) -> HistoryResult<BTreeMap<String, u64>> {
        let mut counts = BTreeMap::new();
        if !super::tags::any_tagged(&self.read())? {
            return Ok(counts);
        }
        let q = q.without_tags();
        let mut lo: i64 = 0;
        let mut scan: Option<Scan> = None;
        while lo < end {
            if cancel.is_cancelled() {
                return Err(HistoryError::Cancelled);
            }
            let hi = lo.saturating_add(FACET_MEMORY_BATCH).min(end);
            let conn = self.read();
            if let Some(slot) = self.hits.get(self.read_slot()) {
                self.text.prepare_window(
                    &conn,
                    slot,
                    q.text.as_deref(),
                    q.search_bodies,
                    (lo, hi),
                    &mut scan,
                    &|| cancel.is_cancelled(),
                )?;
            }
            super::tags::count_tags(&conn, &q, Some((lo, hi)), &mut counts)?;
            drop(conn);
            lo = hi;
        }
        Ok(counts)
    }

    /// Counts the rows of `q` with ids up to `end`, in id batches with the
    /// lock taken per batch, as [`Self::facets_batched`] reads. The flag
    /// says it stopped at `cap`.
    fn tally_batched(
        &self,
        q: &HistoryQuery,
        end: i64,
        cap: u64,
        cancel: &FacetCancel,
    ) -> HistoryResult<(Tally, bool)> {
        let mut tally = Tally::default();
        let mut more = false;
        let mut lo: i64 = 0;
        let mut scan: Option<Scan> = None;
        while lo < end && !more {
            if cancel.is_cancelled() {
                return Err(HistoryError::Cancelled);
            }
            let hi = lo.saturating_add(FACET_MEMORY_BATCH).min(end);
            let filter = q.compile_filter_window(Some((lo, hi)));
            let sql = format!("{}{} ORDER BY e.id", tally_select(), filter.where_sql);
            let conn = self.read();
            set_progress(&conn, cancel)?;
            let batch = (|| -> HistoryResult<bool> {
                if let Some(slot) = self.hits.get(self.read_slot()) {
                    self.text.prepare_window(
                        &conn,
                        slot,
                        q.text.as_deref(),
                        q.search_bodies,
                        (lo, hi),
                        &mut scan,
                        &|| cancel.is_cancelled(),
                    )?;
                }
                tally_rows(&conn, &sql, filter.params, cap, cancel, &mut tally)
            })();
            clear_progress(&conn);
            drop(conn);
            more = batch.map_err(|e| cancelled_or(e, cancel))?;
            lo = hi;
            std::thread::sleep(BATCH_PAUSE);
        }
        Ok((tally, more))
    }

    fn tally_matching(
        &self,
        q: &HistoryQuery,
        at: Option<&HistoryCursor>,
    ) -> HistoryResult<HistoryTally> {
        let (sql, params) = q.compile_tally(at)?;
        let conn = self.read();
        let _snapshot = self.text_snapshot(&conn, self.read_slot(), q, None)?;
        read_tally(&conn, &sql, params)
    }

    fn refused_rows(&self, ids: &[HistoryId]) -> HistoryResult<HashSet<HistoryId>> {
        let conn = self.read();
        let mut stmt = conn.prepare_cached("SELECT facts FROM wire_facts WHERE entry_id = ?")?;
        let mut out = HashSet::new();
        for id in ids {
            let mut rows = stmt.query([id.0])?;
            if let Some(row) = rows.next()? {
                if WireFacts::from_text(&row.get::<_, String>(0)?).refused {
                    out.insert(*id);
                }
            }
        }
        Ok(out)
    }

    fn request_heads(
        &self,
        ids: &[HistoryId],
        cap: usize,
    ) -> HistoryResult<Vec<(HistorySummary, Bytes)>> {
        let sql = format!(
            "SELECT {}, m.req_recipe FROM entries e \
             JOIN messages m ON m.id = e.id WHERE e.id = ?",
            *SUMMARY_COLS
        );
        let conn = self.read();
        let mut stmt = conn.prepare_cached(&sql)?;
        let mut out = Vec::with_capacity(ids.len());
        let mut memo = HeadMemo::default();
        for id in ids {
            let mut rows = stmt.query([id.0])?;
            if let Some(row) = rows.next()? {
                let summary = summary_from_row(row)?;
                // Only the pieces the first `cap` bytes need are read.
                let recipe = recipe_of(row, SUMMARY_COL_COUNT)?;
                let head = read_prefix_with(&conn, recipe, summary.request_len, cap, &mut memo)?;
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
        let sql = "SELECT m.resp_recipe, e.resp_len FROM entries e JOIN messages m ON m.id = e.id \
             WHERE e.url = ?1 AND e.host = ?2 COLLATE NOCASE AND e.port = ?3 \
             AND e.scheme = ?4 AND e.status >= 200 AND e.status < 300 \
             AND m.resp_recipe IS NOT NULL ORDER BY e.started_us DESC LIMIT 1";
        let conn = self.read();
        let mut stmt = conn.prepare_cached(sql)?;
        let mut rows = stmt.query(params![path, host, i64::from(port), scheme.as_str()])?;
        match rows.next()? {
            Some(row) => {
                let resp = read_recipe(&conn, recipe_of(row, 0)?, recorded(row.get(1)?))?;
                Ok(Some(HttpMessage::response(Bytes::from(resp))))
            }
            None => Ok(None),
        }
    }

    fn get(&self, id: HistoryId) -> HistoryResult<Option<HistoryRecord>> {
        let sql = format!(
            "SELECT {}, m.req_recipe, m.resp_recipe FROM entries e \
             JOIN messages m ON m.id = e.id WHERE e.id = ?",
            *SUMMARY_COLS
        );
        let conn = self.read();
        let mut stmt = conn.prepare_cached(&sql)?;
        let mut rows = stmt.query([id.0])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let summary = summary_from_row(row)?;
        // Read while the statement is open: the row and its pieces come
        // from the same snapshot.
        let recipe = recipe_of(row, SUMMARY_COL_COUNT)?;
        let request = read_recipe(&conn, recipe, summary.request_len)?;
        let response = match opt_blob(row, SUMMARY_COL_COUNT + 1)? {
            Some(recipe) => Some(read_recipe(
                &conn,
                recipe,
                summary.response_len.unwrap_or(0),
            )?),
            None => None,
        };
        drop(rows);
        drop(stmt);
        let request_original = if summary.rewritten_by.is_some() {
            conn.query_row(
                "SELECT original FROM rewrites WHERE entry_id = ?",
                [id.0],
                |r| r.get::<_, Vec<u8>>(0),
            )
            .optional()?
            .map(|b| HttpMessage::request(Bytes::from(b)))
        } else {
            None
        };
        Ok(Some(HistoryRecord {
            summary,
            request: HttpMessage::request(Bytes::from(request)),
            response: response.map(|r| HttpMessage::response(Bytes::from(r))),
            request_original,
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
        self.write_tx(|tx, pieces| {
            let mut sel_recipes =
                tx.prepare_cached("SELECT req_recipe, resp_recipe FROM messages WHERE id = ?")?;
            let mut del_fts = tx.prepare_cached("DELETE FROM entries_fts WHERE rowid = ?")?;
            let mut del_msg = tx.prepare_cached("DELETE FROM messages WHERE id = ?")?;
            let mut del_entry = tx.prepare_cached("DELETE FROM entries WHERE id = ?")?;
            for id in ids {
                let recipes: Option<(Vec<u8>, Option<Vec<u8>>)> = sel_recipes
                    .query_row([id.0], |r| Ok((r.get(0)?, r.get(1)?)))
                    .ok();
                del_fts.execute([id.0])?;
                let had_messages = del_msg.execute([id.0])? > 0;
                if del_entry.execute([id.0])? > 0 {
                    deleted.push(*id);
                    // The head map drops the row (noted before and after
                    // the commit, as for `complete`).
                    self.text.row_changed(id.0);
                }
                // Pieces are refcounted: dropping a row's recipes drops
                // their references, and (when the counts are written) any
                // piece that no longer has one.
                if let (true, Some((request, response))) = (had_messages, recipes) {
                    pieces.release(&request);
                    if let Some(response) = &response {
                        pieces.release(response);
                    }
                }
            }
            Ok(())
        })?;
        let n = deleted.len();
        for id in &deleted {
            self.text.row_changed(id.0);
        }
        self.text.rows_removed(n);
        tracing::debug!(rows = n, "history rows deleted");
        if n > 0 {
            self.notify(HistoryEvent::Deleted(deleted));
        }
        Ok(n)
    }

    fn clear(&self) -> HistoryResult<usize> {
        let n = self.write_tx(|tx, pieces| {
            tx.execute("DELETE FROM entries_fts", [])?;
            tx.execute("INSERT INTO head_fts (head_fts) VALUES ('delete-all')", [])?;
            tx.execute("DELETE FROM messages", [])?;
            // Ids are AUTOINCREMENT: an emptied table never hands out an
            // old piece id again.
            tx.execute("DELETE FROM pieces", [])?;
            tx.execute("DELETE FROM head_pieces", [])?;
            pieces.forget_all();
            let n = tx.execute("DELETE FROM entries", [])?;
            // Before and after the commit: a search whose snapshot follows
            // it never uses a head map from before it.
            self.text.cleared();
            Ok(n)
        })?;
        self.text.cleared();
        tracing::debug!(rows = n, "history cleared");
        self.notify(HistoryEvent::Cleared);
        Ok(n)
    }
}

/// The recipe in column `at` of `row`.
fn recipe_of<'r>(row: &'r Row<'_>, at: usize) -> HistoryResult<&'r [u8]> {
    row.get_ref(at)?
        .as_blob()
        .map_err(|_| super::piecestore::damaged("a stored recipe is not bytes"))
}

/// A row's recorded message length (`req_len` / `resp_len`); 0 when absent.
fn recorded(len: Option<i64>) -> u64 {
    len.and_then(|l| u64::try_from(l).ok()).unwrap_or(0)
}

/// The size of the database file at `path` with its write-ahead log.
fn file_bytes(path: &Path) -> u64 {
    let len = |p: &Path| std::fs::metadata(p).map_or(0, |m| m.len());
    let mut wal = path.as_os_str().to_owned();
    wal.push("-wal");
    len(path).saturating_add(len(Path::new(&wal)))
}

/// Gives the pages a migration freed back to the file system: checkpoint,
/// `VACUUM`, checkpoint. Best effort: a failure (no disk space for the
/// rebuilt copy, a busy file) is logged by class and leaves a valid file.
fn compact(conn: &Connection) {
    let checkpoint =
        |conn: &Connection| conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
    let done = checkpoint(conn)
        .and_then(|()| conn.execute_batch("VACUUM"))
        .and_then(|()| checkpoint(conn));
    if let Err(e) = done {
        tracing::warn!(
            class = ?e.sqlite_error_code(),
            "history could not be compacted after its migration"
        );
    }
}

/// Whether the free pages of a file just opened (and not migrated now)
/// are worth handing back (QA-PS3-4): more than a quarter of its pages and
/// [`RECLAIM_AT_OPEN_BYTES`]. A file laid out for incremental vacuuming
/// leaves that to the packer's job (returns true); any other v9 file is one
/// whose upgrade was stopped during its compaction, which is finished here,
/// as the upgrade would have (a full `VACUUM`, on the open's blocking
/// thread, before anything else uses the file). Best effort: a failure is
/// logged and the file opens as it is.
fn free_space_at_open(conn: &Connection, progress: &mut dyn FnMut(MigrationProgress)) -> bool {
    let read = || -> rusqlite::Result<(i64, i64, i64, i64)> {
        let pragma = |name: &str| conn.query_row(&format!("PRAGMA {name}"), [], |r| r.get(0));
        Ok((
            pragma("page_count")?,
            pragma("freelist_count")?,
            pragma("page_size")?,
            pragma("auto_vacuum")?,
        ))
    };
    let (pages, free, page_size, mode) = match read() {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!(class = ?e.sqlite_error_code(), "history free space not read");
            return false;
        }
    };
    if !reclaim_due(pages, free, page_size) {
        return false;
    }
    // 2: incremental.
    if mode == 2 {
        tracing::info!(free_pages = free, pages, "history free space to hand back");
        return true;
    }
    tracing::info!(
        free_pages = free,
        pages,
        "history compaction left undone by an earlier run; finishing it"
    );
    progress(MigrationProgress::Compacting);
    if let Err(e) = conn.pragma_update(None, "auto_vacuum", "INCREMENTAL") {
        tracing::warn!(class = ?e.sqlite_error_code(), "history could not be compacted");
        return false;
    }
    compact(conn);
    false
}

/// [`free_space_at_open`]'s threshold: `free` of `pages` pages of
/// `page_size` bytes is more than a quarter and more than 8 MiB.
pub(super) fn reclaim_due(pages: i64, free: i64, page_size: i64) -> bool {
    free.saturating_mul(RECLAIM_AT_OPEN_SHARE) > pages
        && free.saturating_mul(page_size) > RECLAIM_AT_OPEN_BYTES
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

/// The background packer's job, on a blocking thread: packs batch after
/// batch until nothing is pending, yielding to writers (a pause after a
/// recent write, short transactions), and ends at once when the store's
/// last handle is dropped (`stop`). It holds the store (a strong
/// reference) only for one step at a time, never while it sleeps. Once
/// nothing is pending it hands the freed pages back to the disk
/// ([`Inner::reclaim`]). A failed batch is logged by its class and tried
/// again a few times; then the job ends and a later write or open starts a
/// new one.
fn pack_job(store: &std::sync::Weak<Inner>, stop: &AtomicBool) {
    let stopped = || stop.load(Ordering::SeqCst);
    let mut failures = 0u32;
    loop {
        let pause = {
            if stopped() {
                return;
            }
            let Some(inner) = store.upgrade() else { return };
            let p = &inner.packer;
            let give_up = |p: &Packer| {
                *p.scheduled.lock().unwrap_or_else(PoisonError::into_inner) = false;
            };
            if p.off.load(Ordering::SeqCst) {
                give_up(p);
                return;
            }
            let now = u64::try_from(p.opened.elapsed().as_millis()).unwrap_or(u64::MAX);
            let since_write = now.saturating_sub(p.last_write_ms.load(Ordering::Relaxed));
            if failures == 0 && since_write < PACK_DEBOUNCE.as_millis() as u64 {
                // A burst may be under way: let it pass.
                Some(PACK_DEBOUNCE)
            } else {
                match inner.pack_step(&stopped) {
                    Ok((0, _)) => {
                        // A delete from here on asks again.
                        p.reclaim.store(false, Ordering::SeqCst);
                        if let Err(e) = inner.reclaim(&stopped, true) {
                            tracing::warn!(
                                locked = e.is_locked(),
                                "history free space could not be handed back"
                            );
                        }
                        // Nothing pending, unless a write or a delete came
                        // in since.
                        let mut scheduled =
                            p.scheduled.lock().unwrap_or_else(PoisonError::into_inner);
                        let more = p.dirty.swap(false, Ordering::SeqCst)
                            | p.reclaim.load(Ordering::SeqCst);
                        if stopped() || !more {
                            *scheduled = false;
                            return;
                        }
                        None
                    }
                    Ok(_) => {
                        failures = 0;
                        // A breath between batches, for a waiting writer.
                        Some(Duration::from_millis(1))
                    }
                    Err(e) => {
                        failures += 1;
                        tracing::warn!(
                            locked = e.is_locked(),
                            corrupt = e.is_corrupt(),
                            attempt = failures,
                            "background piece packing failed"
                        );
                        if failures >= PACK_RETRIES {
                            give_up(p);
                            return;
                        }
                        Some(PACK_RETRY_PAUSE)
                    }
                }
            }
        };
        // Sleeps hold nothing, in slices, so a drop is noticed.
        let mut left = pause.unwrap_or_default();
        while !left.is_zero() && !stopped() {
            let slice = left.min(Duration::from_millis(20));
            std::thread::sleep(slice);
            left -= slice;
        }
    }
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
    text_ready: &dyn Fn(&Connection) -> HistoryResult<()>,
) -> HistoryResult<HistoryFacets> {
    let passes = q.count_passes();
    let q = HistoryQuery {
        after: None,
        offset: 0,
        // One more than the cap tells "complete" from "cut".
        limit: u32::try_from(cap + 1).unwrap_or(u32::MAX),
        ..q.clone()
    };
    let (sql, params) = q.compile_page(&format!(
        "SELECT e.scheme, e.host, e.port, e.method, e.status, e.mime, e.source, e.tls, \
         e.resp_len, {MARKED}, {NOTED} FROM entries e",
    ))?;
    let tx = conn.transaction()?;
    // The text filter's hit set, from this pass's snapshot.
    text_ready(&tx)?;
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
    let mut facets = b.finish(complete, seq.map(HistoryId));
    for (group, q) in passes {
        // Same snapshot, same text: the hit set prepared above serves
        // these too. One row past the cap tells "all" from "cut".
        let filter = q.compile_filter();
        let sql = format!("{}{} LIMIT ?", tally_select(), filter.where_sql);
        let mut params = filter.params;
        params.push(Value::Integer(i64::try_from(cap + 1).unwrap_or(i64::MAX)));
        let mut tally = Tally::default();
        let more = tally_rows(&tx, &sql, params, cap, cancel, &mut tally)?;
        write_group(group, tally, more, &mut facets);
    }
    if super::tags::any_tagged(&tx)? {
        let mut counts = BTreeMap::new();
        super::tags::count_tags(&tx, &q.without_tags(), None, &mut counts)?;
        facets.counts.set_tags(counts);
    }
    tx.commit()?;
    Ok(facets)
}

/// What a counting pass selects ([`tally_rows`] reads it).
fn tally_select() -> String {
    format!("SELECT e.host, e.status, {MARKED}, {NOTED} FROM entries e")
}

/// Counts the rows of `sql` into `tally`; true when it stopped at `cap`.
fn tally_rows(
    conn: &Connection,
    sql: &str,
    params: Vec<Value>,
    cap: u64,
    cancel: &FacetCancel,
    tally: &mut Tally,
) -> HistoryResult<bool> {
    let every = u64::try_from(FACET_MEMORY_BATCH).unwrap_or(256);
    let mut stmt = conn.prepare_cached(sql)?;
    let mut rows = stmt.query(params_from_iter(params))?;
    while let Some(r) = rows.next()? {
        if tally.rows() >= cap {
            return Ok(true);
        }
        if tally.rows().is_multiple_of(every) && cancel.is_cancelled() {
            return Err(HistoryError::Cancelled);
        }
        let host = match r.get_ref(0)? {
            rusqlite::types::ValueRef::Text(t) => std::str::from_utf8(t).unwrap_or(""),
            _ => "",
        };
        tally.push(TallyRow {
            host,
            status: r
                .get::<_, Option<i64>>(1)?
                .and_then(|s| u16::try_from(s).ok()),
            marked: r.get(2)?,
            noted: r.get(3)?,
        });
    }
    Ok(false)
}

/// Puts one group's own pass into the answer. What a hide switch leaves
/// out is the rows it lets in when off, less the rows shown.
fn write_group(group: CountGroup, tally: Tally, more: bool, f: &mut HistoryFacets) {
    // Both passes cut: the difference says nothing.
    let hidden = f.complete.then(|| RowCount {
        n: tally.rows().saturating_sub(f.scanned),
        more,
    });
    match group {
        CountGroup::Hosts => tally.write_hosts(more, &mut f.counts),
        CountGroup::Status => tally.write_status(more, &mut f.counts),
        CountGroup::Marked => tally.write_marked(more, &mut f.counts),
        CountGroup::Noted => tally.write_noted(more, &mut f.counts),
        CountGroup::Assets => f.counts.hidden_assets = hidden,
        CountGroup::Static => f.counts.hidden_static = hidden,
        CountGroup::Scope => f.counts.hidden_scope = hidden,
    }
}

/// One facet row from a `SELECT e.scheme, e.host, e.port, e.method,
/// e.status, e.mime, e.source, e.tls, e.resp_len, MARKED, NOTED …` row.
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
        marked: r.get(9)?,
        noted: r.get(10)?,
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
        rewritten_by: rules_text(e),
        wire: e.wire.clone(),
        tags: Vec::new(),
    }
}

/// Stores the wire facts of `e` for row `id`, if it has any.
fn store_wire_facts(tx: &Connection, id: i64, e: &NewEntry) -> HistoryResult<()> {
    if let Some(facts) = e.wire.to_text() {
        tx.prepare_cached("INSERT OR REPLACE INTO wire_facts (entry_id, facts) VALUES (?, ?)")?
            .execute(params![id, facts])?;
    }
    Ok(())
}

/// The `rewrites.rules` text of `e` (MR): its rule ids, comma-separated,
/// when it has an original.
fn rules_text(e: &NewEntry) -> Option<String> {
    e.request_original.as_ref()?;
    Some(e.rewritten_by.join(","))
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
        rewritten_by: r.get(36)?,
        wire: r
            .get::<_, Option<String>>(37)?
            .map(|t| WireFacts::from_text(&t))
            .unwrap_or_default(),
        tags: super::tags::parse_row_tags(r.get::<_, Option<String>>(38)?.as_deref()),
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
        assert_eq!(SUMMARY_FIXED.split(',').count() + 1, SUMMARY_COL_COUNT);
    }
}
