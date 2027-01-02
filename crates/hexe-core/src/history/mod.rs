//! History: a persistent, searchable log of every recorded exchange, from
//! every tool.
//!
//! **One store, many views (G3).** The proxy, Recast and Ritual all
//! record here, each row tagged with its [`ToolSource`]. Proxy history is
//! the view over `source = proxy`; the Logger is the view over every
//! source. A view is a [`HistoryBase`] on its queries: its tally's total
//! counts only its rows. Nothing is stored twice.
//!
//! [`HistoryStore`] keeps one SQLite file per project (or an in-memory
//! database for tests and throwaway sessions). Each row holds the metadata the
//! history table shows (tool source, timings, host, method, URL, status,
//! lengths, MIME kind, HTML title, flags, user annotations) plus the raw
//! request and response bytes. The bytes are authoritative and read back
//! exactly as received; nothing is re-serialised.
//!
//! **Storage: pieces and recipes (schema v9, `docs/design/piece-store.md`).**
//! A message is stored as a *recipe* (`messages.req_recipe` /
//! `resp_recipe`): the ordered ids of immutable, content-addressed pieces
//! (SHA-256), one per head line (`head_pieces`) and the body cut by a
//! content-defined chunker (`pieces`). Pieces are shared between messages
//! and reference counted; a piece nothing names any more is removed. Ids are
//! `AUTOINCREMENT`, so an id is never handed out twice, not after a delete
//! or a clear either. Reassembly is concatenation, checked against the
//! row's recorded length, so every read gives the stored bytes or a
//! [`HistoryError::Corrupt`] for a damaged file, never other bytes; a
//! capped read loads only the pieces its cap needs.
//!
//! **The packer.** An insert never compresses: new body pieces are stored as
//! they came (*pending*) and a background pass behind the inserts packs them
//! (zstd where it pays, raw otherwise). Packing changes how a piece is
//! stored, never its bytes; [`HistoryStore::pack_pending`] drains the to-do
//! list at once (shutdown, benchmarks, tests).
//!
//! **Migration.** A file from an older build (whole-message `blobs`, v8 and
//! earlier) is migrated on open, in one transaction, after a copy of it was
//! put beside it (`<name>.pre-pieces`); every message is read back and
//! compared with its old SHA-256 before the migration commits, and one
//! mismatch rolls it all back ([`MigrationFailure`]). Progress is reported
//! through [`HistoryStore::open_with_progress`] ([`MigrationProgress`]).
//!
//! [`HistoryRecorder`] consumes [`EngineEvent`](crate::EngineEvent)s and
//! inserts proxy exchanges in batched transactions (up to 256 rows or 50 ms
//! each), so a burst of traffic does not cost one fsync per request. Every
//! change is announced on a broadcast channel of [`HistoryEvent`]s.
//!
//! Queries ([`HistoryQuery`]) return [`HistorySummary`] rows without bodies;
//! [`HistoryStore::get`] loads one full [`HistoryRecord`]. Pagination is
//! keyset-based ([`HistoryCursor`]) so pages stay stable while rows arrive.
//!
//! **Text search.** The URL and host of each row (`entries_fts`) and each
//! distinct head line (`head_fts`, contentless: the line's text lives in its
//! piece) are indexed in FTS5 tables with the `trigram` tokenizer, which
//! gives case-insensitive *substring* matching (what a pentester expects when
//! searching for `sessionid=` or `/admin`), not word matching. A text filter
//! is answered by a *prepass* that works out the set of matching row ids
//! before the query's SQL runs, which then only tests membership, so pages,
//! counts, tallies and facets share one path. Needles shorter than three
//! characters (or with NUL or a line break) cannot use the trigram index and
//! scan the head-line pieces instead. Body search
//! ([`HistoryQuery::search_bodies`]) scans the pieces with an ASCII
//! case-insensitive byte search, each distinct piece once (in parallel, with
//! a cheap filter first) and matches across piece seams included, so it finds
//! exactly what a scan of the whole messages would, also in binary or
//! non-UTF-8 bodies; bodies are not indexed because a trigram index over
//! every body would be several times the size of the traffic itself. The
//! last few hit sets are kept and extended as rows arrive.
//!
//! **Threading.** Every database operation runs on `spawn_blocking`; nothing
//! here blocks the async runtime. File databases use WAL with one writer and
//! one read connection so UI queries proceed while a batch commits. The
//! packer reads a batch of pending pieces, compresses it holding no lock,
//! and writes the result in one short transaction on the writer; it waits
//! while inserts keep coming. A migration runs inside the (blocking) open.
//!
//! **WebSockets (B5).** Messages of upgraded connections live in their own
//! tables, linked to the upgrade row (see [`HistoryStore::ws_insert`]); the
//! recorder maps each connection's exchange id to that row.
//!
//! **Privacy.** Traffic never reaches the tracing log: this module logs only
//! ids, counts and error classes.

mod entry;
pub mod facets;
pub mod filter_lang;
mod headmap;
mod migrate_pieces;
mod piecestore;
mod query;
mod recorder;
mod schema;
mod store;
pub mod tags;
mod textsearch;
mod websocket;

use std::fmt;
use std::net::SocketAddr;
use std::time::{Duration, SystemTime};

use crate::http::{BinaryKind, BodyKind, HttpMessage};
use crate::net::Scheme;
use crate::proxy::WireFacts;

pub(crate) use entry::find_ci;
pub use entry::{NewEntry, TITLE_MAX_CHARS};
pub use facets::{
    Facet, FacetCancel, FacetCounts, HistoryFacets, HostCount, RowCount, StatusMark, TagCount,
    FACET_SCAN_CAP,
};
pub use migrate_pieces::{FailureCause, MigrationFailure, MigrationProgress};
pub use query::{
    CursorKey, HideClass, HideSet, HistoryBase, HistoryCursor, HistoryQuery, HistoryTally,
    SortColumn, SortDir, MAX_ALSO_HOSTS,
};
pub use recorder::{EventSource, HistoryRecorder, RecorderConfig, RecorderStats, TryRecv};
pub use store::{
    ExchangePage, HistoryStore, InsertObserver, InsertObservers, StoreOptions, StoredExchange,
    StoredMessage, INTERRUPTED,
};
pub use websocket::{
    NewWsMessage, WsConnection, WsKinds, WsMessageId, WsQuery, WsRecord, WsSummary,
};

/// Id of one history row. Assigned by the store, never reused (not even after
/// [`HistoryStore::clear`]), and increasing in insertion order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HistoryId(pub i64);

impl fmt::Display for HistoryId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// Which tool produced a history row.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ToolSource {
    /// The intercepting proxy.
    Proxy,
    /// A Recast send.
    Recast,
    /// A Ritual attack request.
    Ritual,
    /// A Scanner probe.
    Scanner,
    /// The local-LLM Apprentice agent (§11): traffic through the agent's own
    /// listener, kept auditable by `source` + `listener_port`.
    Apprentice,
    /// An extension.
    Extension,
    /// An external or other named tool.
    Tool(String),
}

impl ToolSource {
    /// The stored tag: `proxy`, `recast`, …, or `tool:<name>`.
    pub fn as_db(&self) -> String {
        match self {
            Self::Proxy => "proxy".into(),
            Self::Recast => "recast".into(),
            Self::Ritual => "ritual".into(),
            Self::Scanner => "scanner".into(),
            Self::Apprentice => "apprentice".into(),
            Self::Extension => "extension".into(),
            Self::Tool(name) => format!("tool:{name}"),
        }
    }

    /// Parses a stored tag; anything unrecognised becomes [`ToolSource::Tool`].
    pub fn from_db(s: &str) -> Self {
        match s {
            "proxy" => Self::Proxy,
            // `repeater`: rows written before the Repeater → Recast rename
            // (schema v3 rewrites them; still read in case one slips by).
            "recast" | "repeater" => Self::Recast,
            // `intruder`: rows written before the Intruder → Ritual rename
            // (schema v4 rewrites them; still read in case one slips by).
            "ritual" | "intruder" => Self::Ritual,
            "scanner" => Self::Scanner,
            "apprentice" => Self::Apprentice,
            "extension" => Self::Extension,
            other => Self::Tool(other.strip_prefix("tool:").unwrap_or(other).to_owned()),
        }
    }
}

impl fmt::Display for ToolSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Proxy => f.write_str("Proxy"),
            Self::Recast => f.write_str("Recast"),
            Self::Ritual => f.write_str("Ritual"),
            Self::Scanner => f.write_str("Scanner"),
            Self::Apprentice => f.write_str("Apprentice"),
            Self::Extension => f.write_str("Extension"),
            Self::Tool(name) => f.write_str(name),
        }
    }
}

/// A user highlight colour (row highlight colours).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Highlight {
    /// Red.
    Red,
    /// Orange.
    Orange,
    /// Yellow.
    Yellow,
    /// Green.
    Green,
    /// Cyan.
    Cyan,
    /// Blue.
    Blue,
    /// Pink.
    Pink,
    /// Magenta.
    Magenta,
    /// Gray.
    Gray,
}

impl Highlight {
    /// Every colour, in menu order.
    pub const ALL: [Self; 9] = [
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Cyan,
        Self::Blue,
        Self::Pink,
        Self::Magenta,
        Self::Gray,
    ];

    /// Lowercase name, as stored.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Red => "red",
            Self::Orange => "orange",
            Self::Yellow => "yellow",
            Self::Green => "green",
            Self::Cyan => "cyan",
            Self::Blue => "blue",
            Self::Pink => "pink",
            Self::Magenta => "magenta",
            Self::Gray => "gray",
        }
    }

    /// Parses a stored name.
    pub fn from_db(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|h| h.as_str() == s)
    }
}

/// Coarse response content class for the MIME column and filter. Taken from
/// the C2 body detection: the declared `Content-Type` when present, otherwise
/// the sniffed kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MimeKind {
    /// No body bytes.
    Empty,
    /// HTML / XHTML.
    Html,
    /// JSON.
    Json,
    /// XML (incl. SVG).
    Xml,
    /// JavaScript.
    Script,
    /// CSS.
    Css,
    /// URL-encoded form.
    Form,
    /// `multipart/*`.
    Multipart,
    /// Unstructured text.
    Text,
    /// Images.
    Image,
    /// Fonts.
    Font,
    /// Audio / video.
    Media,
    /// Other binary content.
    Binary,
}

impl MimeKind {
    /// Every kind, in filter-menu order.
    pub const ALL: [Self; 13] = [
        Self::Html,
        Self::Json,
        Self::Xml,
        Self::Script,
        Self::Css,
        Self::Form,
        Self::Multipart,
        Self::Text,
        Self::Image,
        Self::Font,
        Self::Media,
        Self::Binary,
        Self::Empty,
    ];

    /// Lowercase tag, as stored and displayed.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Html => "html",
            Self::Json => "json",
            Self::Xml => "xml",
            Self::Script => "script",
            Self::Css => "css",
            Self::Form => "form",
            Self::Multipart => "multipart",
            Self::Text => "text",
            Self::Image => "image",
            Self::Font => "font",
            Self::Media => "media",
            Self::Binary => "binary",
        }
    }

    /// Parses a stored tag.
    pub fn from_db(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.as_str() == s)
    }

    /// Maps a detected body kind.
    pub fn from_body_kind(kind: &BodyKind) -> Self {
        match kind {
            BodyKind::Empty => Self::Empty,
            BodyKind::Json => Self::Json,
            BodyKind::Html => Self::Html,
            BodyKind::Xml => Self::Xml,
            BodyKind::FormUrlEncoded => Self::Form,
            BodyKind::Multipart { .. } => Self::Multipart,
            BodyKind::JavaScript => Self::Script,
            BodyKind::Css => Self::Css,
            BodyKind::PlainText => Self::Text,
            BodyKind::Binary(BinaryKind::Image) => Self::Image,
            BodyKind::Binary(BinaryKind::Font) => Self::Font,
            BodyKind::Binary(BinaryKind::Media) => Self::Media,
            BodyKind::Binary(BinaryKind::Other) => Self::Binary,
        }
    }
}

/// How a recorded exchange ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HistoryOutcome {
    /// Sent upstream and a response came back.
    Completed,
    /// Dropped before it was sent upstream.
    RequestDropped,
    /// Answered by a hook / intercept edit without going upstream.
    RespondedByHook,
    /// The response was dropped before reaching the client.
    ResponseDropped,
    /// `101 Switching Protocols`; the connection became a tunnel.
    Upgraded,
    /// Sending failed (connect, TLS, timeout, protocol error).
    Failed,
    /// Sent upstream, not answered yet (CQ-5, `docs/design/pending-rows.md`):
    /// the row is completed in place, or marked failed, when the exchange
    /// ends. Left over from a quit or crash it becomes [`Self::Failed`] on
    /// the next open.
    Pending,
    /// Stored by a newer version with an outcome this one does not know.
    Unknown,
}

impl HistoryOutcome {
    /// Kebab-case tag, as stored.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::RequestDropped => "request-dropped",
            Self::RespondedByHook => "responded-by-hook",
            Self::ResponseDropped => "response-dropped",
            Self::Upgraded => "upgraded",
            Self::Failed => "failed",
            Self::Pending => "pending",
            Self::Unknown => "unknown",
        }
    }

    /// Parses a stored tag ([`HistoryOutcome::Unknown`] if unrecognised).
    pub fn from_db(s: &str) -> Self {
        match s {
            "completed" => Self::Completed,
            "request-dropped" => Self::RequestDropped,
            "responded-by-hook" => Self::RespondedByHook,
            "response-dropped" => Self::ResponseDropped,
            "upgraded" => Self::Upgraded,
            "failed" => Self::Failed,
            "pending" => Self::Pending,
            _ => Self::Unknown,
        }
    }
}

/// Timing breakdown of a recorded exchange (all optional: a hook-answered
/// request never went upstream).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct EntryTimings {
    /// DNS + TCP connect, if a new connection was opened.
    pub connect: Option<Duration>,
    /// TLS handshake, if a new TLS connection was opened.
    pub tls: Option<Duration>,
    /// Request written → first response byte.
    pub ttfb: Option<Duration>,
    /// The whole upstream exchange.
    pub total: Option<Duration>,
}

/// One history row without bodies: what the history table displays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistorySummary {
    /// Row id.
    pub id: HistoryId,
    /// The tool that produced it.
    pub source: ToolSource,
    /// The proxy's exchange id, for proxy rows.
    pub exchange_id: Option<u64>,
    /// When the request was received / sent (microsecond precision).
    pub started: SystemTime,
    /// When the exchange finished, if known.
    pub completed: Option<SystemTime>,
    /// Timing breakdown.
    pub timings: EntryTimings,
    /// The client socket, for proxy rows.
    pub client_addr: Option<SocketAddr>,
    /// Target scheme.
    pub scheme: Scheme,
    /// Target host (no brackets, no port).
    pub host: String,
    /// Target port.
    pub port: u16,
    /// Request method (lossy UTF-8).
    pub method: String,
    /// Path and query (lossy UTF-8).
    pub url: String,
    /// Request HTTP version token, e.g. `HTTP/1.1` (lossy UTF-8).
    pub http_version: Option<String>,
    /// Response status code.
    pub status: Option<u16>,
    /// Raw request length in bytes.
    pub request_len: u64,
    /// Raw response length in bytes.
    pub response_len: Option<u64>,
    /// Response content class.
    pub mime: Option<MimeKind>,
    /// Response `Content-Type` media type, lowercased, without parameters.
    pub media_type: Option<String>,
    /// HTML `<title>` of the response (bounded, whitespace-collapsed).
    pub title: Option<String>,
    /// The request has query or body parameters.
    pub has_params: bool,
    /// The target was HTTPS.
    pub tls: bool,
    /// How it ended.
    pub outcome: HistoryOutcome,
    /// Error class and message for failed exchanges.
    pub error: Option<String>,
    /// The request body was streamed and only its first part was recorded.
    pub request_truncated: bool,
    /// Same for the response body.
    pub response_truncated: bool,
    /// A message exceeded [`StoreOptions::inline_body_limit`] (still stored
    /// inline; see the module docs).
    pub oversize: bool,
    /// User comment.
    pub comment: Option<String>,
    /// User highlight.
    pub highlight: Option<Highlight>,
    /// Stable per-row UUID (v4), the spec's `id = monotonic + uuid`
    /// component. Present on every stored row; `None` only for a summary
    /// built outside the store (tests).
    pub uuid: Option<String>,
    /// The row this one is a resend/mutation of (lineage edge, §3/§4);
    /// `None` for an original.
    pub parent_id: Option<HistoryId>,
    /// The scan+check+step or Recast tab that produced the row (producer
    /// edge, §3/§4); a free-text reference, `None` for plain proxy traffic.
    pub origin_ref: Option<String>,
    /// Cookie-jar / flow grouping id (§3); groups the rows of one logical
    /// flow. `None` when ungrouped.
    pub session_id: Option<String>,
    /// Which local listener the row came through — operator (8080) vs
    /// Apprentice (8081) — distinct from the destination [`Self::port`].
    /// `None` for rows not produced through a listener.
    pub listener_port: Option<u16>,
    /// The match-and-replace rules that changed the request before it was
    /// sent (MR), comma-separated; `None` when none did.
    pub rewritten_by: Option<String>,
    /// What happened on the wire that the messages do not show.
    pub wire: WireFacts,
    /// The user's tags, sorted ([`tags`]).
    pub tags: Vec<String>,
}

impl HistorySummary {
    /// `scheme://host[:port]`, omitting the default port.
    pub fn origin(&self) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        if self.port == self.scheme.default_port() {
            format!("{}://{host}", self.scheme.as_str())
        } else {
            format!("{}://{host}:{}", self.scheme.as_str(), self.port)
        }
    }
}

/// A full history row: summary plus the raw messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryRecord {
    /// The metadata.
    pub summary: HistorySummary,
    /// The request, byte-exact as recorded.
    pub request: HttpMessage,
    /// The response, byte-exact as recorded, if there was one.
    pub response: Option<HttpMessage>,
    /// The request as the client sent it, when a match-and-replace rule
    /// changed it before it was sent (MR); `request` is what was sent.
    pub request_original: Option<HttpMessage>,
}

/// A change to the history, broadcast to subscribers
/// ([`HistoryStore::subscribe`]). A receiver that lags (`RecvError::Lagged`)
/// should re-run its query.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum HistoryEvent {
    /// A row was inserted.
    Added(Box<HistorySummary>),
    /// A row was inserted for an exchange that has not ended yet
    /// ([`HistoryOutcome::Pending`]): no response yet, no observer call.
    Pending(Box<HistorySummary>),
    /// A pending row got its end (the response, or the failure): the same
    /// id, now complete.
    Completed(Box<HistorySummary>),
    /// A row's annotations changed.
    Updated(HistoryId),
    /// Rows got other tags: each with the tags it has now. Empty when there
    /// are too many to name ([`tags::EVENT_ROWS`]): read again.
    Tagged(Vec<tags::RowTags>),
    /// Rows were deleted.
    Deleted(Vec<HistoryId>),
    /// Every row was deleted.
    Cleared,
    /// A WebSocket message was stored (B5).
    WsAdded(Box<WsSummary>),
    /// The recorder could not store a batch (after retries); `count` rows
    /// were lost. `error` is the error text (no traffic content).
    IngestFailed {
        /// Rows lost.
        count: usize,
        /// Why.
        error: String,
    },
}

/// Errors from the history store.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum HistoryError {
    /// The database file could not be opened or created.
    #[error("cannot open history database {}: {source}", path.display())]
    Open {
        /// The file.
        path: std::path::PathBuf,
        /// Cause.
        #[source]
        source: rusqlite::Error,
    },
    /// The database, or a file SQLite keeps beside it (`-wal`, `-shm`), is a
    /// link or not a regular file: nothing was opened (CRASHFILES-4).
    #[error("{} is a link or not a regular file; hexe does not write traffic through it", .0.display())]
    NotAFile(std::path::PathBuf),
    /// A tag was refused ([`crate::tag`]); nothing changed.
    #[error("{0}")]
    Tag(#[source] crate::tag::TagError),
    /// The file is not a SQLite database or is damaged.
    #[error("history database is corrupt or not a database: {0}")]
    Corrupt(#[source] rusqlite::Error),
    /// Another connection or process holds a conflicting lock (after the busy
    /// timeout expired).
    #[error("history database is locked: {0}")]
    Locked(#[source] rusqlite::Error),
    /// The file is a SQLite database of another application.
    #[error("not a hexe history database (application_id {0:#x})")]
    ForeignDatabase(i32),
    /// The file was written by a newer hexe with a newer schema.
    #[error("history schema version {found} is newer than this build supports ({supported})")]
    SchemaTooNew {
        /// Version in the file.
        found: i64,
        /// Newest version this build knows.
        supported: i64,
    },
    /// The query is inconsistent (e.g. a cursor for a different sort column).
    #[error("invalid history query: {0}")]
    InvalidQuery(&'static str),
    /// A file of an older build could not be brought to this build's
    /// layout. The file is unchanged (and not damaged: it is not set
    /// aside); [`MigrationFailure`] says what stopped it.
    #[error("history migration stopped, the file is unchanged: {0}")]
    Migration(#[source] MigrationFailure),
    /// Any other SQLite failure.
    #[error("history database error: {0}")]
    Sqlite(#[source] rusqlite::Error),
    /// No tokio runtime, or a worker task panicked / was cancelled.
    #[error("history worker failed: {0}")]
    Worker(String),
    /// A facet pass was stopped by its [`FacetCancel`] (a newer one
    /// superseded it).
    #[error("history facet pass cancelled")]
    Cancelled,
}

impl HistoryError {
    /// Classifies a SQLite error into corrupt / locked / other.
    pub(crate) fn classify(e: rusqlite::Error) -> Self {
        use rusqlite::ErrorCode;
        match e.sqlite_error_code() {
            Some(ErrorCode::NotADatabase | ErrorCode::DatabaseCorrupt) => Self::Corrupt(e),
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => Self::Locked(e),
            _ => Self::Sqlite(e),
        }
    }

    /// True for [`HistoryError::Locked`] (worth retrying).
    pub fn is_locked(&self) -> bool {
        matches!(self, Self::Locked(_))
    }

    /// True for [`HistoryError::Corrupt`]: the file is damaged or not a
    /// database at all ([`set_aside_corrupt`] keeps it, QA-2327).
    pub fn is_corrupt(&self) -> bool {
        matches!(self, Self::Corrupt(_))
    }
}

/// Moves a damaged database at `path` aside, never deleting it
/// (playtest B7, QA-2327): `history.sqlite` becomes
/// `history.sqlite.corrupt-<unix seconds>` (a `-N` suffix when that name
/// is taken), and its `-wal` / `-shm` files go with it under the same
/// name, so a fresh database at `path` can never pick up the old WAL.
/// Returns where the database went.
pub fn set_aside_corrupt(path: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let name = path.file_name().map_or_else(
        || "history.sqlite".into(),
        |n| n.to_string_lossy().into_owned(),
    );
    let dir = path.parent().unwrap_or(std::path::Path::new("."));
    let mut to = dir.join(format!("{name}.corrupt-{secs}"));
    let mut n = 1;
    while to.exists() {
        to = dir.join(format!("{name}.corrupt-{secs}-{n}"));
        n += 1;
        if n > 1000 {
            return Err(std::io::Error::other(
                "no free name to set the database aside",
            ));
        }
    }
    std::fs::rename(path, &to)?;
    for side in ["-wal", "-shm"] {
        let from = dir.join(format!("{name}{side}"));
        if from.exists() {
            let dest = std::path::PathBuf::from(format!("{}{side}", to.display()));
            let _ = std::fs::rename(&from, dest);
        }
    }
    Ok(to)
}

impl From<rusqlite::Error> for HistoryError {
    fn from(e: rusqlite::Error) -> Self {
        Self::classify(e)
    }
}

/// Result alias for history operations.
pub type HistoryResult<T> = Result<T, HistoryError>;

#[cfg(test)]
mod tests;
