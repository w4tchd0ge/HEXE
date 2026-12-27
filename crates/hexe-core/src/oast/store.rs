//! [`OastStore`]: per-project persistence of the Oracle client (K4).
//!
//! # Layout
//!
//! ```text
//! <project>/oast/                 0700
//! <project>/oast/client.json      0600  ClientState (secret key, backend material)
//! <project>/oast/client-<t>.json.bak    0600  a state set aside (mismatch / failed deregister)
//! <project>/oast/oast.sqlite      0600  payloads + interactions (+ -wal/-shm, same mode)
//! ```
//!
//! # Decisions
//!
//! - **The client state is a file of its own**, never a row in a database:
//!   it is a credential (the key reads every interaction of its payloads;
//!   interactsh state holds an RSA private key), so it lives in an
//!   owner-only file written atomically (temp file created 0600, fsync,
//!   rename). The bytes are zeroed after use. A state that cannot be used
//!   (another backend or server, corrupt) is never deleted: callers move it
//!   aside with [`OastStore::backup_client`].
//! - **Payloads and interactions go to a sibling `oast.sqlite`**, not the
//!   history database: history may run in memory (locked file) while OAST
//!   persistence still works, history's schema and migrations belong to B4,
//!   and the OAST data (target IPs, request bodies hitting the payloads) gets
//!   owner-only permissions regardless of the history file's.
//! - Interactions are **deduplicated by [`InteractionId`]** (a `UNIQUE`
//!   column, `INSERT OR IGNORE`), so a re-delivered interaction (a retried
//!   poll, a restart) is stored and reported once.
//! - **Time skew**: every interaction keeps the server's timestamp
//!   (`Interaction::at`, possibly skewed or forged) and the local time it
//!   was received; queries filter on either ([`TimeBasis`]).
//!
//! Every method runs its SQLite and file work on `spawn_blocking`; it needs a
//! tokio runtime. Secrets never reach the log or error messages.

use std::fmt;
use std::fs;
use std::io::{self, Read as _, Write as _};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{
    params, params_from_iter, Connection, OpenFlags, OptionalExtension, Row, TransactionBehavior,
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

mod correlate;
mod extra;
mod planted;
mod responses;
pub use correlate::{PayloadHit, MAX_HIT_IDS, MAX_HIT_ROWS};
pub use extra::PayloadSummary;
pub use planted::Ends;

use super::planted::KnownClients;
use super::responses::ResponseBook;
use super::{
    ClientState, CustomDataPlacement, Interaction, InteractionId, InteractionKind, Payload,
    PayloadId, ServerLocation,
};

/// Directory under the project that holds everything OAST.
pub const OAST_DIR: &str = "oast";
/// The client state file.
pub const CLIENT_FILE: &str = "client.json";
/// The payload / interaction database.
pub const DB_FILE: &str = "oast.sqlite";
/// Default page size of [`OastQuery`].
pub const DEFAULT_PAGE: usize = 500;
/// Largest page a query returns.
pub const MAX_PAGE: usize = 10_000;
/// Longest note kept with a payload (chars).
pub const MAX_NOTE_CHARS: usize = 200;
/// Longest [`InteractionSummary::detail`] (chars).
pub const MAX_DETAIL_CHARS: usize = 120;
/// Longest [`InteractionSummary::custom_data`] (chars; payloads carry at
/// most 16, but the field comes from the server).
pub const MAX_CUSTOM_CHARS: usize = 64;
/// Largest client file read (a state is a few KiB).
const MAX_CLIENT_FILE: u64 = 1 << 20;
/// `PRAGMA application_id` of hexe OAST databases (`"hxoa"`).
const APPLICATION_ID: i32 = 0x6878_6f61;
/// Format tag of the client file.
const CLIENT_FORMAT: &str = "hexe-oast-client";
/// Client file version this build writes and reads.
const CLIENT_VERSION: u32 = 1;

/// Schema migrations; index `n` upgrades version `n` → `n + 1`.
const MIGRATIONS: &[&str] = &[
    // v1
    "CREATE TABLE payloads (
        seq          INTEGER PRIMARY KEY AUTOINCREMENT,
        id           TEXT    NOT NULL UNIQUE,
        custom_data  TEXT,
        server       TEXT,
        created_us   INTEGER NOT NULL,
        note         TEXT
    );
    CREATE TABLE interactions (
        seq          INTEGER PRIMARY KEY AUTOINCREMENT,
        id           TEXT    NOT NULL UNIQUE,
        kind         TEXT    NOT NULL,
        payload_id   TEXT    NOT NULL,
        server_us    INTEGER NOT NULL,
        received_us  INTEGER NOT NULL,
        body         TEXT    NOT NULL
    );
    CREATE INDEX interactions_payload  ON interactions(payload_id);
    CREATE INDEX interactions_kind     ON interactions(kind);
    CREATE INDEX interactions_server   ON interactions(server_us);
    CREATE INDEX interactions_received ON interactions(received_us);",
    // v2: where a payload carries its custom data (K2 live fixes). NULL
    // (rows written by v1) is the default, `suffix`.
    "ALTER TABLE payloads ADD COLUMN placement TEXT;",
    // v3: which request carried which payload (the Signals view).
    planted::MIGRATION,
    // v4: what the user set each payload's link to answer (K10).
    responses::MIGRATION,
];

/// Errors of the OAST store.
#[derive(Debug, thiserror::Error)]
pub enum OastStoreError {
    /// A file or directory operation failed.
    #[error("{}: {source}", path.display())]
    Io {
        /// The file or directory.
        path: PathBuf,
        /// The cause.
        #[source]
        source: io::Error,
    },
    /// The database failed.
    #[error("oracle database: {0}")]
    Db(String),
    /// The saved client state cannot be read (never quotes its content).
    #[error("saved oracle client {} is unusable: {reason}", path.display())]
    Corrupt {
        /// The client file.
        path: PathBuf,
        /// What is wrong, without secret material.
        reason: String,
    },
    /// Something in the store's folder is a link, not a plain file or
    /// folder, or somebody else's: it is neither used nor changed.
    #[error("{what}; hexe does not use it ({})", path.display())]
    Refused {
        /// The file or directory.
        path: PathBuf,
        /// Which part, and what is wrong with it (`oast/ is a link`).
        what: String,
    },
    /// The database file belongs to something else or a newer hexe.
    #[error("{} is not a hexe oracle database this version can use", path.display())]
    Foreign {
        /// The database file.
        path: PathBuf,
    },
    /// The blocking worker failed (panicked or no runtime).
    #[error("oracle storage worker failed: {0}")]
    Worker(String),
}

impl From<rusqlite::Error> for OastStoreError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Db(e.to_string())
    }
}

/// Result alias of the store.
pub type StoreResult<T> = Result<T, OastStoreError>;

/// Row id of a stored interaction: assigned in arrival order, never reused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OastSeq(pub i64);

impl fmt::Display for OastSeq {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// An interaction as stored: its arrival number and the local receive time
/// next to the server's own timestamp (`interaction.at`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredInteraction {
    /// Arrival number.
    pub seq: OastSeq,
    /// When this hexe received it (local clock).
    pub received_at: SystemTime,
    /// The interaction.
    pub interaction: Interaction,
}

impl StoredInteraction {
    /// The lightweight row for lists and UI notices.
    pub fn summary(&self) -> InteractionSummary {
        let i = &self.interaction;
        InteractionSummary {
            no_server_time: i.no_server_time,
            seq: self.seq,
            id: i.id.clone(),
            kind: i.kind,
            payload_id: i.payload_id.clone(),
            custom_data: i
                .custom_data
                .as_deref()
                .map(|c| cap_chars(&sanitize_line(c), MAX_CUSTOM_CHARS)),
            client_ip: i.client_ip,
            client_port: i.client_port,
            server_at: i.at,
            received_at: self.received_at,
            server: i.server.clone(),
            detail: detail(i),
        }
    }

    /// How far the server's clock was ahead of ours for this interaction
    /// (negative: behind; includes polling delay), in milliseconds.
    pub fn skew_ms(&self) -> i64 {
        to_micros(self.interaction.at).saturating_sub(to_micros(self.received_at)) / 1000
    }
}

/// One interaction without its full details, for tables and notices.
/// Text fields are server-controlled: control characters are replaced and
/// lengths capped, but renderers must still treat them as untrusted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InteractionSummary {
    /// Arrival number (load the full row with [`OastStore::get`]).
    pub seq: OastSeq,
    /// Server-assigned id.
    pub id: InteractionId,
    /// Protocol.
    pub kind: InteractionKind,
    /// The payload that was hit.
    pub payload_id: PayloadId,
    /// Custom data carried in the payload label.
    pub custom_data: Option<String>,
    /// Source address.
    pub client_ip: IpAddr,
    /// Source port.
    pub client_port: u16,
    /// The server's timestamp (its clock).
    pub server_at: SystemTime,
    /// The server gave none: `server_at` is a stand-in.
    pub no_server_time: bool,
    /// When hexe received it (local clock).
    pub received_at: SystemTime,
    /// The server that recorded it.
    pub server: Option<ServerLocation>,
    /// One line: `A query`, the HTTP request line, the first SMTP line.
    pub detail: String,
}

/// A generated payload as recorded (K5's payload list, H4 correlation).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayloadRecord {
    /// The payload.
    pub payload: Payload,
    /// When it was generated.
    pub created: SystemTime,
    /// Where it went (`Recast #3`, `Ritual attack 2`), if known.
    pub note: Option<String>,
}

/// Which clock a time filter uses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TimeBasis {
    /// The local receive time (monotone with arrival; the default).
    #[default]
    Received,
    /// The server's timestamp.
    Server,
}

/// A page of stored interactions. Filters combine with AND.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OastQuery {
    /// Only this payload.
    pub payload: Option<PayloadId>,
    /// Only this kind.
    pub kind: Option<InteractionKind>,
    /// Lower time bound (inclusive).
    pub from: Option<SystemTime>,
    /// Upper time bound (exclusive).
    pub to: Option<SystemTime>,
    /// Clock of `from` / `to`.
    pub time: TimeBasis,
    /// Keyset cursor: only rows after this one in the sort order.
    pub after: Option<OastSeq>,
    /// Newest first (default: arrival order).
    pub newest_first: bool,
    /// Rows to skip after the cursor.
    pub offset: usize,
    /// Page size (`0` = [`DEFAULT_PAGE`]; at most [`MAX_PAGE`]).
    pub limit: usize,
}

impl Default for OastQuery {
    fn default() -> Self {
        Self {
            payload: None,
            kind: None,
            from: None,
            to: None,
            time: TimeBasis::Received,
            after: None,
            newest_first: false,
            offset: 0,
            limit: DEFAULT_PAGE,
        }
    }
}

impl OastQuery {
    /// Every interaction, in arrival order.
    pub fn all() -> Self {
        Self::default()
    }

    /// Only interactions with `payload`.
    pub fn by_payload(mut self, payload: PayloadId) -> Self {
        self.payload = Some(payload);
        self
    }

    /// Only interactions of `kind`.
    pub fn by_kind(mut self, kind: InteractionKind) -> Self {
        self.kind = Some(kind);
        self
    }

    /// Only interactions in `[from, to)` on the `time` clock.
    pub fn between(
        mut self,
        from: Option<SystemTime>,
        to: Option<SystemTime>,
        time: TimeBasis,
    ) -> Self {
        self.from = from;
        self.to = to;
        self.time = time;
        self
    }

    /// The SQL `WHERE` clause (without the cursor) and its parameters.
    fn filters(&self) -> (String, Vec<rusqlite::types::Value>) {
        use rusqlite::types::Value;
        let mut clauses: Vec<String> = Vec::new();
        let mut values = Vec::new();
        if let Some(p) = &self.payload {
            clauses.push("payload_id = ?".to_owned());
            values.push(Value::Text(p.as_str().to_owned()));
        }
        if let Some(k) = self.kind {
            clauses.push("kind = ?".to_owned());
            values.push(Value::Text(kind_tag(k).to_owned()));
        }
        let column = match self.time {
            TimeBasis::Received => "received_us",
            TimeBasis::Server => "server_us",
        };
        if let Some(f) = self.from {
            clauses.push(format!("{column} >= ?"));
            values.push(Value::Integer(to_micros(f)));
        }
        if let Some(t) = self.to {
            clauses.push(format!("{column} < ?"));
            values.push(Value::Integer(to_micros(t)));
        }
        let sql = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", clauses.join(" AND "))
        };
        (sql, values)
    }
}

/// The OAST store of one project. Cheap to clone (shared handle).
#[derive(Clone)]
pub struct OastStore {
    inner: Arc<Inner>,
}

struct Inner {
    conn: Mutex<Connection>,
    /// The `oast/` directory; `None` for an in-memory store.
    dir: Option<PathBuf>,
    /// The client state of an in-memory store.
    memory_client: Mutex<Option<ClientState>>,
    /// Told of each client written to `dir`.
    client_saved: Mutex<Option<ClientSaved>>,
    /// The clients whose payload ids are looked for in sent requests.
    clients: KnownClients,
    /// What the links answer, and what the server confirmed.
    responses: ResponseBook,
}

/// Called with each client HEXE made and wrote to the project folder
/// ([`OastStore::on_client_saved`]), on a blocking thread.
pub type ClientSaved = Arc<dyn Fn(&ClientState) + Send + Sync>;

impl fmt::Debug for OastStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OastStore")
            .field("dir", &self.inner.dir)
            .finish_non_exhaustive()
    }
}

impl OastStore {
    /// Opens (creating if needed) the store in `dir` (the project's `oast/`
    /// directory): the directory is made 0700, the database 0600.
    pub async fn open(dir: impl Into<PathBuf>) -> StoreResult<Self> {
        let dir = dir.into();
        run_blocking(move || Self::open_dir(dir)).await
    }

    /// A store that keeps everything in memory (no data directory, tests).
    pub async fn open_in_memory() -> StoreResult<Self> {
        run_blocking(|| {
            let mut conn = Connection::open_in_memory()?;
            migrate(&mut conn, Path::new(":memory:"))?;
            Ok(Self::from_parts(conn, None))
        })
        .await
    }

    fn open_dir(dir: PathBuf) -> StoreResult<Self> {
        // The folder may come from somebody else: every part of the store is
        // checked before anything is created or its mode changed (ORACLE-1).
        ensure_private_dir(&dir)?;
        for name in DB_FILES {
            check_real(&dir.join(name), &format!("{OAST_DIR}/{name}"), false)?;
        }
        ensure_private_file(&dir.join(DB_FILE), &format!("{OAST_DIR}/{DB_FILE}"))?;
        // SQLite's own check refuses a link anywhere in the path, and the
        // user may well reach their projects through one: resolve the
        // folder, which is a real one by now.
        let real = fs::canonicalize(&dir).map_err(|source| OastStoreError::Io {
            path: dir.clone(),
            source,
        })?;
        let db = real.join(DB_FILE);
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NOFOLLOW
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut conn = Connection::open_with_flags(&db, flags)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        // WAL: a crash mid-write never loses committed interactions. SQLite
        // gives the -wal / -shm files the database file's mode (0600).
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        migrate(&mut conn, &db)?;
        tracing::debug!(target: "hexe::oast", "oracle store opened");
        Ok(Self::from_parts(conn, Some(dir)))
    }

    fn from_parts(conn: Connection, dir: Option<PathBuf>) -> Self {
        let clients = KnownClients::default();
        match planted::correlations(&conn) {
            Ok(ids) => clients.learn_all(ids),
            Err(e) => {
                tracing::warn!(target: "hexe::oast", error = %e, "old payloads not looked for");
            }
        }
        let responses = ResponseBook::default();
        match responses::rows(&conn) {
            Ok(rows) => responses.load(rows),
            Err(e) => {
                tracing::warn!(target: "hexe::oast", error = %e, "saved responses not readable");
            }
        }
        Self {
            inner: Arc::new(Inner {
                conn: Mutex::new(conn),
                dir,
                memory_client: Mutex::new(None),
                client_saved: Mutex::new(None),
                clients,
                responses,
            }),
        }
    }

    /// Has `saved` called after each [`Self::save_client`] that wrote the
    /// client file, before that call returns: the caller remembers outside
    /// the project folder which clients were made here (QA-3105). An
    /// in-memory store never calls it.
    pub fn on_client_saved(&self, saved: ClientSaved) {
        *lock(&self.inner.client_saved) = Some(saved);
    }

    /// The Oracle clients whose payloads are looked for in sent requests.
    pub(crate) fn known_clients(&self) -> &KnownClients {
        &self.inner.clients
    }

    /// What the links of this project's payloads answer.
    pub fn responses(&self) -> &ResponseBook {
        &self.inner.responses
    }

    /// The `oast/` directory, or `None` for an in-memory store.
    pub fn dir(&self) -> Option<&Path> {
        self.inner.dir.as_deref()
    }

    /// The client state file, or `None` for an in-memory store.
    pub fn client_path(&self) -> Option<PathBuf> {
        self.inner.dir.as_ref().map(|d| d.join(CLIENT_FILE))
    }

    /// The saved client state, `None` if there is none.
    /// [`OastStoreError::Corrupt`] if the file exists but cannot be used (it
    /// is left in place; see [`OastStore::backup_client`]).
    pub async fn load_client(&self) -> StoreResult<Option<ClientState>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || match &inner.dir {
            Some(dir) => read_client_file(&dir.join(CLIENT_FILE)),
            None => Ok(lock(&inner.memory_client).clone()),
        })
        .await
    }

    /// Saves `state` as the project's client (atomically, owner-only).
    pub async fn save_client(&self, state: &ClientState) -> StoreResult<()> {
        let inner = Arc::clone(&self.inner);
        let state = state.clone();
        run_blocking(move || match &inner.dir {
            Some(dir) => {
                write_client_file(dir, &state)?;
                let saved = lock(&inner.client_saved).clone();
                if let Some(saved) = saved {
                    saved(&state);
                }
                Ok(())
            }
            None => {
                *lock(&inner.memory_client) = Some(state);
                Ok(())
            }
        })
        .await
    }

    /// Moves the saved client state aside to `client-<unix time>.json.bak`
    /// (same owner-only mode) and returns the new path; `None` if there was
    /// no saved state. Used instead of deleting a state that is unusable now
    /// but still holds the only key to its payloads' interactions.
    pub async fn backup_client(&self) -> StoreResult<Option<PathBuf>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || match &inner.dir {
            Some(dir) => backup_client_file(dir),
            None => {
                lock(&inner.memory_client).take();
                Ok(None)
            }
        })
        .await
    }

    /// Stores the interactions in `batch` (each with its local receive
    /// time) that are not stored yet, in one transaction, and returns the
    /// new ones in input order. Duplicates (by [`InteractionId`], also
    /// within `batch`) are skipped.
    pub async fn insert_interactions(
        &self,
        batch: Vec<(Interaction, SystemTime)>,
    ) -> StoreResult<Vec<StoredInteraction>> {
        self.insert_shared(Arc::new(batch)).await
    }

    /// [`OastStore::insert_interactions`] without taking the batch: the
    /// caller keeps it (to retry after a failure) without copying it; only
    /// the new interactions are cloned. The worker's reference is released
    /// before this returns.
    pub(crate) async fn insert_shared(
        &self,
        batch: Arc<Vec<(Interaction, SystemTime)>>,
    ) -> StoreResult<Vec<StoredInteraction>> {
        if batch.is_empty() {
            return Ok(Vec::new());
        }
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let mut conn = lock(&inner.conn);
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let mut added = Vec::new();
            {
                let mut insert = tx.prepare_cached(
                    "INSERT OR IGNORE INTO interactions \
                     (id, kind, payload_id, server_us, received_us, body) \
                     VALUES (?, ?, ?, ?, ?, ?)",
                )?;
                let mut stored =
                    tx.prepare_cached("SELECT EXISTS (SELECT 1 FROM interactions WHERE id = ?)")?;
                for (interaction, received_at) in batch.iter() {
                    let body = serde_json::to_string(interaction)
                        .map_err(|e| OastStoreError::Db(format!("encoding interaction: {e}")))?;
                    let n = insert.execute(params![
                        interaction.id.as_str(),
                        kind_tag(interaction.kind),
                        interaction.payload_id.as_str(),
                        to_micros(interaction.at),
                        to_micros(*received_at),
                        body,
                    ])?;
                    if n == 1 {
                        added.push(StoredInteraction {
                            seq: OastSeq(tx.last_insert_rowid()),
                            received_at: from_micros(to_micros(*received_at)),
                            interaction: interaction.clone(),
                        });
                    } else if !stored
                        .query_row([interaction.id.as_str()], |r| r.get::<_, bool>(0))?
                    {
                        // Not a duplicate: the table itself refuses rows
                        // (a changed schema). Never lose a hit silently.
                        return Err(OastStoreError::Db(
                            "an interaction was not stored".to_owned(),
                        ));
                    }
                }
            }
            tx.commit()?;
            Ok(added)
        })
        .await
    }

    /// Interactions matching `query`, one page.
    pub async fn query(&self, query: OastQuery) -> StoreResult<Vec<StoredInteraction>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let (mut sql, mut values) = query.filters();
            if let Some(after) = query.after {
                sql.push_str(if sql.is_empty() { " WHERE " } else { " AND " });
                sql.push_str(if query.newest_first {
                    "seq < ?"
                } else {
                    "seq > ?"
                });
                values.push(rusqlite::types::Value::Integer(after.0));
            }
            let limit = match query.limit {
                0 => DEFAULT_PAGE,
                n => n.min(MAX_PAGE),
            };
            let order = if query.newest_first { "DESC" } else { "ASC" };
            let sql = format!(
                "SELECT seq, received_us, body FROM interactions{sql} \
                 ORDER BY seq {order} LIMIT {limit} OFFSET {}",
                query.offset.min(i64::MAX as usize)
            );
            let conn = lock(&inner.conn);
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(values), raw_row)?;
            let mut out = Vec::new();
            for row in rows {
                if let Some(s) = decode_row(row?) {
                    out.push(s);
                }
            }
            Ok(out)
        })
        .await
    }

    /// Number of interactions matching `query`'s filters (ignores the
    /// cursor and paging).
    pub async fn count(&self, query: OastQuery) -> StoreResult<u64> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let (sql, values) = query.filters();
            let conn = lock(&inner.conn);
            let n: i64 = conn.query_row(
                &format!("SELECT COUNT(*) FROM interactions{sql}"),
                params_from_iter(values),
                |r| r.get(0),
            )?;
            Ok(u64::try_from(n).unwrap_or(0))
        })
        .await
    }

    /// The newest interaction's arrival number (0: none yet).
    pub async fn newest_seq(&self) -> StoreResult<i64> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let n = conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM interactions", [], |r| {
                r.get(0)
            })?;
            Ok(n)
        })
        .await
    }

    /// How many payloads were called back by interactions that arrived
    /// after number `after` and up to `upto`, and the newest of those
    /// interactions. Arrival numbers, not times: the server's clock can be
    /// wrong.
    pub async fn called_back(
        &self,
        after: i64,
        upto: i64,
    ) -> StoreResult<(u64, Option<StoredInteraction>)> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let n: i64 = conn.query_row(
                "SELECT COUNT(DISTINCT payload_id) FROM interactions \
                 WHERE seq > ?1 AND seq <= ?2",
                params![after, upto],
                |r| r.get(0),
            )?;
            let newest = conn
                .query_row(
                    "SELECT seq, received_us, body FROM interactions \
                     WHERE seq > ?1 AND seq <= ?2 ORDER BY seq DESC LIMIT 1",
                    params![after, upto],
                    raw_row,
                )
                .optional()?
                .and_then(decode_row);
            Ok((u64::try_from(n).unwrap_or(0), newest))
        })
        .await
    }

    /// One interaction by arrival number.
    pub async fn get(&self, seq: OastSeq) -> StoreResult<Option<StoredInteraction>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let mut stmt = conn
                .prepare_cached("SELECT seq, received_us, body FROM interactions WHERE seq = ?")?;
            let mut rows = stmt.query_map([seq.0], raw_row)?;
            match rows.next() {
                Some(row) => Ok(decode_row(row?)),
                None => Ok(None),
            }
        })
        .await
    }

    /// Records a generated payload (a payload recorded twice keeps its
    /// first record).
    pub async fn record_payload(&self, record: PayloadRecord) -> StoreResult<()> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let note = record.note.as_deref().map(|n| cap_chars(n, MAX_NOTE_CHARS));
            let conn = lock(&inner.conn);
            conn.execute(
                "INSERT OR IGNORE INTO payloads \
                 (id, custom_data, server, created_us, note, placement) \
                 VALUES (?, ?, ?, ?, ?, ?)",
                params![
                    record.payload.id().as_str(),
                    record.payload.custom_data(),
                    record.payload.server().map(|s| s.address.as_str()),
                    to_micros(record.created),
                    note,
                    placement_tag(record.payload.placement()),
                ],
            )?;
            Ok(())
        })
        .await
    }

    /// Recorded payloads, newest first, one page (`limit` 0 =
    /// [`DEFAULT_PAGE`]).
    pub async fn payloads(&self, offset: usize, limit: usize) -> StoreResult<Vec<PayloadRecord>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let limit = match limit {
                0 => DEFAULT_PAGE,
                n => n.min(MAX_PAGE),
            };
            let conn = lock(&inner.conn);
            let mut stmt = conn.prepare(&format!(
                "SELECT id, custom_data, server, created_us, note, placement FROM payloads \
                 ORDER BY seq DESC LIMIT {limit} OFFSET {}",
                offset.min(i64::MAX as usize)
            ))?;
            let rows = stmt.query_map([], payload_row)?;
            let mut out = Vec::new();
            for row in rows {
                if let Some(p) = row? {
                    out.push(p);
                }
            }
            Ok(out)
        })
        .await
    }

    /// The record of payload `id`, if it was recorded.
    pub async fn payload(&self, id: PayloadId) -> StoreResult<Option<PayloadRecord>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let mut stmt = conn.prepare_cached(
                "SELECT id, custom_data, server, created_us, note, placement FROM payloads WHERE id = ?",
            )?;
            let mut rows = stmt.query_map([id.as_str()], payload_row)?;
            match rows.next() {
                Some(row) => Ok(row?),
                None => Ok(None),
            }
        })
        .await
    }
}

/// Creates/upgrades the schema; refuses foreign or newer files.
fn migrate(conn: &mut Connection, path: &Path) -> StoreResult<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let app: i32 = tx.query_row("PRAGMA application_id", [], |r| r.get(0))?;
    let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let fresh = app == 0 && version == 0;
    let known = i64::try_from(MIGRATIONS.len()).unwrap_or(i64::MAX);
    if (!fresh && app != APPLICATION_ID) || version > known {
        return Err(OastStoreError::Foreign {
            path: path.to_path_buf(),
        });
    }
    // HEXE makes neither here. In a received project a trigger could drop
    // every new hit without a word (ORACLE-2).
    let code: i64 = tx.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type IN ('trigger', 'view')",
        [],
        |r| r.get(0),
    )?;
    if code > 0 {
        return Err(OastStoreError::Foreign {
            path: path.to_path_buf(),
        });
    }
    if fresh {
        tx.pragma_update(None, "application_id", APPLICATION_ID)?;
    }
    let start = usize::try_from(version).unwrap_or(0);
    for step in MIGRATIONS.iter().skip(start) {
        tx.execute_batch(step)?;
    }
    tx.pragma_update(None, "user_version", known)?;
    tx.commit()?;
    Ok(())
}

/// The columns of an interaction row, decoded later.
type RawRow = (i64, i64, String);

fn raw_row(r: &Row<'_>) -> rusqlite::Result<RawRow> {
    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
}

/// Decodes a stored interaction; a row that no longer decodes (written by
/// a newer hexe, damaged) is skipped and logged.
fn decode_row((seq, received, body): RawRow) -> Option<StoredInteraction> {
    match serde_json::from_str::<Interaction>(&body) {
        Ok(interaction) => Some(StoredInteraction {
            seq: OastSeq(seq),
            received_at: from_micros(received),
            interaction,
        }),
        Err(e) => {
            tracing::warn!(target: "hexe::oast", seq, error = %e, "skipping undecodable interaction row");
            None
        }
    }
}

fn payload_row(r: &Row<'_>) -> rusqlite::Result<Option<PayloadRecord>> {
    let id: String = r.get(0)?;
    let custom: Option<String> = r.get(1)?;
    let server: Option<String> = r.get(2)?;
    let created: i64 = r.get(3)?;
    let note: Option<String> = r.get(4)?;
    let placement: Option<String> = r.get(5)?;
    let placement = match placement.as_deref() {
        Some("subdomain") => CustomDataPlacement::Subdomain,
        // NULL (a v1 row) or anything unknown: the default.
        _ => CustomDataPlacement::default(),
    };
    let payload = PayloadId::parse(&id).and_then(|id| {
        Payload::new(
            id,
            custom.as_deref(),
            server.as_deref().map(ServerLocation::new),
        )
        .map(|p| p.with_placement(placement))
    });
    Ok(match payload {
        Ok(payload) => Some(PayloadRecord {
            payload,
            created: from_micros(created),
            note,
        }),
        Err(e) => {
            tracing::warn!(target: "hexe::oast", error = %e, "skipping undecodable payload row");
            None
        }
    })
}

/// Stored tag of a custom-data placement.
fn placement_tag(p: CustomDataPlacement) -> &'static str {
    match p {
        CustomDataPlacement::Suffix => "suffix",
        CustomDataPlacement::Subdomain => "subdomain",
    }
}

/// Stored tag of a kind.
fn kind_tag(kind: InteractionKind) -> &'static str {
    match kind {
        InteractionKind::Dns => "dns",
        InteractionKind::Http => "http",
        InteractionKind::Smtp => "smtp",
    }
}

/// One line describing `i` (see [`InteractionSummary::detail`]).
fn detail(i: &Interaction) -> String {
    let line = match i.kind {
        InteractionKind::Dns => match &i.dns {
            Some(d) => format!("{} query", d.qtype),
            None => "DNS query".to_owned(),
        },
        InteractionKind::Http => match &i.http {
            Some(h) => {
                let raw = h.request.as_bytes();
                let end = raw
                    .iter()
                    .position(|b| *b == b'\r' || *b == b'\n')
                    .unwrap_or(raw.len());
                String::from_utf8_lossy(raw.get(..end.min(512)).unwrap_or_default()).into_owned()
            }
            None => "HTTP request".to_owned(),
        },
        InteractionKind::Smtp => match &i.smtp {
            Some(s) => s
                .conversation
                .lines()
                .find(|l| !l.trim().is_empty())
                .map_or_else(
                    || "SMTP session".to_owned(),
                    |l| l.chars().take(512).collect(),
                ),
            None => "SMTP session".to_owned(),
        },
    };
    cap_chars(&sanitize_line(&line), MAX_DETAIL_CHARS)
}

/// Replaces control characters (including line breaks), bidi controls and
/// zero-width / invisible format characters (visual spoofing) with U+FFFD.
fn sanitize_line(s: &str) -> String {
    s.chars()
        .map(|c| {
            let format = matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{2069}' | '\u{061c}' | '\u{feff}' | '\u{00ad}');
            if c.is_control() || format {
                char::REPLACEMENT_CHARACTER
            } else {
                c
            }
        })
        .collect()
}

/// `s` as one line of at most `max` chars, without spoofing characters.
pub(crate) fn one_line(s: &str, max: usize) -> String {
    cap_chars(&sanitize_line(s), max)
}

/// `s` cut to `max` chars plus `…`.
fn cap_chars(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((cut, _)) => format!("{}…", s.get(..cut).unwrap_or_default()),
        None => s.to_owned(),
    }
}

/// Microseconds since the Unix epoch (negative before it, saturating).
fn to_micros(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_micros()).unwrap_or(i64::MAX),
        Err(e) => i64::try_from(e.duration().as_micros()).map_or(i64::MIN, |m| -m),
    }
}

/// Inverse of [`to_micros`] (saturating at the representable range).
fn from_micros(us: i64) -> SystemTime {
    let d = Duration::from_micros(us.unsigned_abs());
    if us >= 0 {
        UNIX_EPOCH.checked_add(d).unwrap_or(UNIX_EPOCH)
    } else {
        UNIX_EPOCH.checked_sub(d).unwrap_or(UNIX_EPOCH)
    }
}

/// Runs `f` on the blocking pool.
async fn run_blocking<T, F>(f: F) -> StoreResult<T>
where
    T: Send + 'static,
    F: FnOnce() -> StoreResult<T> + Send + 'static,
{
    let handle =
        tokio::runtime::Handle::try_current().map_err(|e| OastStoreError::Worker(e.to_string()))?;
    handle
        .spawn_blocking(f)
        .await
        .map_err(|e| OastStoreError::Worker(e.to_string()))?
}

/// Locks a mutex; poisoning only means a closure panicked mid-operation (its
/// transaction rolled back on drop), so the data is still consistent.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The database and what SQLite keeps beside it.
const DB_FILES: [&str; 4] = [
    DB_FILE,
    "oast.sqlite-wal",
    "oast.sqlite-shm",
    "oast.sqlite-journal",
];

/// Refuses `path` when something is there that a received project folder
/// must not hand hexe: a link (it can lead anywhere the user can write), a
/// thing of another kind, or, for the folder, one of another user. Nothing
/// there is fine. `shown` names it to the user.
fn check_real(path: &Path, shown: &str, dir: bool) -> StoreResult<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(source) => {
            return Err(OastStoreError::Io {
                path: path.to_path_buf(),
                source,
            })
        }
    };
    let kind = meta.file_type();
    let why = if kind.is_symlink() {
        "is a link"
    } else if dir && !kind.is_dir() {
        "is not a folder"
    } else if !dir && !kind.is_file() {
        "is not a regular file"
    } else if dir && !owned_by_user(&meta) {
        "belongs to another user"
    } else {
        return Ok(());
    };
    Err(OastStoreError::Refused {
        path: path.to_path_buf(),
        what: format!("{shown} {why}"),
    })
}

#[allow(unused_variables)]
fn owned_by_user(meta: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.uid() == rustix::process::geteuid().as_raw()
    }
    #[cfg(not(unix))]
    true
}

/// Opens `path` without following a link at its end, nor waiting on a FIFO.
fn open_no_follow(opts: &mut fs::OpenOptions, path: &Path) -> io::Result<fs::File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let flags = rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOFOLLOW;
        // The flags are small positive bits; `as` keeps them exact.
        opts.mode(0o600).custom_flags(flags.bits() as i32);
    }
    opts.open(path)
}

/// Creates `dir` owner-only, or tightens the one that is there. A link in
/// its place is refused, never followed ([`check_real`]).
fn ensure_private_dir(dir: &Path) -> StoreResult<()> {
    let shown = format!("{OAST_DIR}/");
    check_real(dir, &shown, true)?;
    let made = || -> io::Result<()> {
        // The project helper: it never re-creates a vanished open project
        // folder (CQ-1).
        crate::project::fsutil::create_private_dir_all(dir)?;
        #[cfg(unix)]
        restrict_open(
            &open_no_follow(fs::OpenOptions::new().read(true), dir)?,
            dir,
            0o700,
        )?;
        Ok(())
    };
    made().map_err(|source| refused_or_io(dir, &shown, true, source))
}

/// Creates the database file empty with mode 0600 if missing; tightens an
/// existing one to 0600. A link in its place is refused, never followed.
fn ensure_private_file(path: &Path, shown: &str) -> StoreResult<()> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(false);
    open_no_follow(&mut opts, path)
        .and_then(|file| restrict_open(&file, path, 0o600))
        .map_err(|source| refused_or_io(path, shown, false, source))
}

/// Why making or opening `path` failed: put there after the first check, or
/// an ordinary failure.
fn refused_or_io(path: &Path, shown: &str, dir: bool, source: io::Error) -> OastStoreError {
    check_real(path, shown, dir)
        .err()
        .unwrap_or_else(|| OastStoreError::Io {
            path: path.to_path_buf(),
            source,
        })
}

/// Sets `mode` on `path` if its group/other bits are wider (unix only).
#[allow(unused_variables)]
fn restrict(path: &Path, mode: u32) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let current = fs::metadata(path)?.permissions().mode() & 0o777;
        if current != mode {
            if current & 0o077 != 0 {
                tracing::warn!(target: "hexe::oast", path = %path.display(), "tightening permissions of oracle storage to owner-only");
            }
            fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
        }
    }
    Ok(())
}

/// [`restrict`] through an open file (`path` only names it in the log).
#[allow(unused_variables)]
fn restrict_open(file: &fs::File, path: &Path, mode: u32) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let current = file.metadata()?.permissions().mode() & 0o777;
        if current != mode {
            if current & 0o077 != 0 {
                tracing::warn!(target: "hexe::oast", path = %path.display(), "tightening permissions of oracle storage to owner-only");
            }
            file.set_permissions(fs::Permissions::from_mode(mode))?;
        }
    }
    Ok(())
}

/// The temp file a save writes before renaming it over [`CLIENT_FILE`]:
/// one per process, so two hexe instances saving at once never write
/// into (or rename) each other's half-written file.
fn client_tmp_name() -> String {
    format!("{CLIENT_FILE}.{}.tmp", std::process::id())
}

/// On-disk envelope of the client state.
#[derive(Serialize, Deserialize)]
struct ClientFile {
    format: String,
    version: u32,
    state: ClientState,
}

fn read_client_file(path: &Path) -> StoreResult<Option<ClientState>> {
    let io_err = |source| OastStoreError::Io {
        path: path.to_path_buf(),
        source,
    };
    let corrupt = |reason: String| OastStoreError::Corrupt {
        path: path.to_path_buf(),
        reason,
    };
    // A symlink (or anything but a plain file) is not ours: never follow it
    // to read, or chmod, whatever it points at.
    match fs::symlink_metadata(path) {
        Ok(m) if !m.file_type().is_file() => {
            return Err(corrupt("not a regular file".into()));
        }
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_err(e)),
    }
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_err(e)),
    };
    // Through the open file, not the path (no swap in between).
    restrict_open(&file, path, 0o600).map_err(io_err)?;
    let mut bytes = Zeroizing::new(Vec::new());
    file.take(MAX_CLIENT_FILE + 1)
        .read_to_end(&mut bytes)
        .map_err(io_err)?;
    if bytes.len() as u64 > MAX_CLIENT_FILE {
        return Err(corrupt("file is too large".into()));
    }
    // serde_json errors can quote the offending value; report only the
    // position and class.
    let file: ClientFile = serde_json::from_slice(&bytes).map_err(|e| {
        corrupt(format!(
            "{:?} error at line {} column {}",
            e.classify(),
            e.line(),
            e.column()
        ))
    })?;
    if file.format != CLIENT_FORMAT {
        return Err(corrupt("not a hexe oracle client file".into()));
    }
    if file.version != CLIENT_VERSION {
        return Err(corrupt(format!(
            "format version {} is not supported",
            file.version
        )));
    }
    Ok(Some(file.state))
}

fn write_client_file(dir: &Path, state: &ClientState) -> StoreResult<()> {
    let io_err = |path: &Path| {
        let path = path.to_path_buf();
        move |source: io::Error| OastStoreError::Io { path, source }
    };
    ensure_private_dir(dir)?;
    let path = dir.join(CLIENT_FILE);
    let tmp = dir.join(client_tmp_name());
    let envelope = ClientFile {
        format: CLIENT_FORMAT.to_owned(),
        version: CLIENT_VERSION,
        state: state.clone(),
    };
    let bytes =
        Zeroizing::new(serde_json::to_vec_pretty(&envelope).map_err(|e| {
            OastStoreError::Db(format!("encoding client state: {:?}", e.classify()))
        })?);
    // A stale temp file (crash mid-write) is ours to replace.
    match fs::remove_file(&tmp) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(io_err(&tmp)(e)),
    }
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(&tmp).map_err(io_err(&tmp))?;
    let written = file
        .write_all(&bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| restrict_open(&file, &tmp, 0o600));
    drop(file);
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(io_err(&tmp)(e));
    }
    fs::rename(&tmp, &path).map_err(io_err(&path))?;
    // Persist the rename itself (best effort; not supported everywhere).
    if let Ok(d) = fs::File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

fn backup_client_file(dir: &Path) -> StoreResult<Option<PathBuf>> {
    let path = dir.join(CLIENT_FILE);
    if fs::symlink_metadata(&path).is_err() {
        return Ok(None);
    }
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut n = 0u32;
    let target = loop {
        let name = if n == 0 {
            format!("client-{secs}.json.bak")
        } else {
            format!("client-{secs}-{n}.json.bak")
        };
        let candidate = dir.join(name);
        if fs::symlink_metadata(&candidate).is_err() {
            break candidate;
        }
        n = n.saturating_add(1);
        if n > 10_000 {
            return Err(OastStoreError::Io {
                path: candidate,
                source: io::Error::new(io::ErrorKind::AlreadyExists, "no free backup name"),
            });
        }
    };
    fs::rename(&path, &target).map_err(|source| OastStoreError::Io {
        path: target.clone(),
        source,
    })?;
    // A symlink is moved aside as it is; what it points at is not ours.
    let is_file = fs::symlink_metadata(&target).is_ok_and(|m| m.file_type().is_file());
    if is_file {
        restrict(&target, 0o600).map_err(|source| OastStoreError::Io {
            path: target.clone(),
            source,
        })?;
    }
    if let Ok(d) = fs::File::open(dir) {
        let _ = d.sync_all();
    }
    tracing::info!(target: "hexe::oast", backup = %target.display(), "oracle client state set aside");
    Ok(Some(target))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oast::{
        BackendState, IdGenerator, InteractionFilter, MemoryBackend, OastBackend, PayloadOptions,
        SecretBytes, SecretKey,
    };

    fn interaction(
        id: &str,
        payload: &Payload,
        kind: InteractionKind,
        at: SystemTime,
    ) -> Interaction {
        Interaction {
            no_server_time: false,
            id: InteractionId::new(id),
            kind,
            at,
            client_ip: IpAddr::from([192, 0, 2, 7]),
            client_port: 4444,
            dns: None,
            http: None,
            smtp: None,
            payload_id: payload.id().clone(),
            custom_data: payload.custom_data().map(str::to_owned),
            server: payload.server().cloned(),
            provider: None,
        }
    }

    fn payload(custom: Option<&str>) -> Payload {
        let ids = IdGenerator::new(SecretKey::generate().unwrap().correlation_id()).unwrap();
        Payload::new(
            ids.next_id().unwrap(),
            custom,
            Some(ServerLocation::new("oast.test")),
        )
        .unwrap()
    }

    fn secs(n: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(n)
    }

    #[cfg(unix)]
    fn mode(p: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    fn interactsh_state() -> ClientState {
        ClientState {
            key: SecretKey::from_bytes(&[7; 32]).unwrap(),
            backend: BackendState::Interactsh {
                server_url: "https://oast.example".into(),
                secret_uuid: "0b5e2c6a-6d3c-4f1e-9a51-1f0c2b7d8e9f".into(),
                rsa_private_key_pkcs8: SecretBytes::new(vec![1, 2, 3]),
            },
        }
    }

    #[tokio::test]
    async fn dedups_by_id_across_batches_and_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let oast = dir.path().join("oast");
        let store = OastStore::open(&oast).await.unwrap();
        let p = payload(Some("x1"));
        let a = interaction("a", &p, InteractionKind::Dns, secs(100));
        let b = interaction("b", &p, InteractionKind::Http, secs(101));
        let got = store
            .insert_interactions(vec![
                (a.clone(), secs(200)),
                (a.clone(), secs(201)),
                (b.clone(), secs(202)),
            ])
            .await
            .unwrap();
        assert_eq!(got.len(), 2, "duplicate inside a batch is skipped");
        assert_eq!(got[0].interaction, a);
        assert_eq!(got[0].received_at, secs(200));
        assert!(got[0].seq < got[1].seq);
        assert!(store
            .insert_interactions(vec![(b.clone(), secs(300))])
            .await
            .unwrap()
            .is_empty());
        drop(store);

        let store = OastStore::open(&oast).await.unwrap();
        assert!(store
            .insert_interactions(vec![(a.clone(), secs(400))])
            .await
            .unwrap()
            .is_empty());
        let all = store.query(OastQuery::all()).await.unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].interaction, a);
        assert_eq!(all[0].received_at, secs(200), "first receive time kept");
        assert_eq!(all[1].interaction, b);
        assert_eq!(all[0].skew_ms(), -100_000);
    }

    #[tokio::test]
    async fn queries_filter_and_page() {
        let store = OastStore::open_in_memory().await.unwrap();
        let (p1, p2) = (payload(None), payload(Some("two")));
        let mut batch = Vec::new();
        for n in 0..10u64 {
            let (p, kind) = if n % 2 == 0 {
                (&p1, InteractionKind::Dns)
            } else {
                (&p2, InteractionKind::Http)
            };
            // Server time runs backwards: skewed server clock.
            batch.push((
                interaction(&format!("i{n}"), p, kind, secs(1000 - n)),
                secs(2000 + n),
            ));
        }
        store.insert_interactions(batch).await.unwrap();

        let ids = |v: &[StoredInteraction]| -> Vec<String> {
            v.iter().map(|s| s.interaction.id.to_string()).collect()
        };
        let by_p2 = store
            .query(OastQuery::all().by_payload(p2.id().clone()))
            .await
            .unwrap();
        assert_eq!(ids(&by_p2), ["i1", "i3", "i5", "i7", "i9"]);
        let dns = OastQuery::all().by_kind(InteractionKind::Dns);
        assert_eq!(store.count(dns.clone()).await.unwrap(), 5);
        let recv =
            OastQuery::all().between(Some(secs(2002)), Some(secs(2005)), TimeBasis::Received);
        assert_eq!(ids(&store.query(recv).await.unwrap()), ["i2", "i3", "i4"]);
        let server = OastQuery::all().between(Some(secs(995)), None, TimeBasis::Server);
        assert_eq!(store.count(server).await.unwrap(), 6);
        assert_eq!(store.count(OastQuery::all()).await.unwrap(), 10);

        // Keyset paging, both directions.
        let mut q = OastQuery {
            limit: 4,
            ..OastQuery::all()
        };
        let page1 = store.query(q.clone()).await.unwrap();
        assert_eq!(ids(&page1), ["i0", "i1", "i2", "i3"]);
        q.after = page1.last().map(|s| s.seq);
        assert_eq!(
            ids(&store.query(q.clone()).await.unwrap()),
            ["i4", "i5", "i6", "i7"]
        );
        q.offset = 2;
        assert_eq!(
            ids(&store.query(q).await.unwrap()),
            ["i6", "i7", "i8", "i9"]
        );
        let newest = OastQuery {
            newest_first: true,
            limit: 3,
            ..OastQuery::all()
        };
        let first = store.query(newest.clone()).await.unwrap();
        assert_eq!(ids(&first), ["i9", "i8", "i7"]);
        let next = OastQuery {
            after: Some(first[2].seq),
            ..newest
        };
        assert_eq!(ids(&store.query(next).await.unwrap()), ["i6", "i5", "i4"]);

        let one = store.get(first[0].seq).await.unwrap().unwrap();
        assert_eq!(one.interaction.id.as_str(), "i9");
        assert!(store.get(OastSeq(9999)).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn called_back_counts_payloads_by_arrival_not_by_clock() {
        let store = OastStore::open_in_memory().await.unwrap();
        assert_eq!(store.newest_seq().await.unwrap(), 0);
        let (a, b) = (payload(None), payload(None));
        // The server's clock is years off, before and after ours.
        store
            .insert_interactions(vec![
                (interaction("1", &a, InteractionKind::Dns, secs(1)), secs(9)),
                (
                    interaction("2", &a, InteractionKind::Http, secs(1)),
                    secs(9),
                ),
                (
                    interaction("3", &b, InteractionKind::Dns, secs(4_000_000_000)),
                    secs(9),
                ),
            ])
            .await
            .unwrap();
        let newest = store.newest_seq().await.unwrap();
        let (n, last) = store.called_back(0, newest).await.unwrap();
        assert_eq!(n, 2, "two payloads, three hits");
        assert_eq!(last.unwrap().seq, OastSeq(newest));
        let (n, last) = store.called_back(newest, newest).await.unwrap();
        assert_eq!((n, last.is_none()), (0, true));
        // Hits that arrive later are not in the count.
        assert_eq!(store.called_back(0, newest - 1).await.unwrap().0, 1);
    }

    #[tokio::test]
    async fn store_query_agrees_with_core_filters() {
        let backend = MemoryBackend::default();
        let client = backend.create_client().await.unwrap();
        let p = client
            .generate_payload(Some("abc"), PayloadOptions::default())
            .unwrap();
        backend.simulate(&p, InteractionKind::Dns);
        backend.simulate(&p, InteractionKind::Http);
        backend.simulate(&p, InteractionKind::Smtp);
        let got = client.poll().await.unwrap();
        let store = OastStore::open_in_memory().await.unwrap();
        let now = SystemTime::now();
        store
            .insert_interactions(got.iter().cloned().map(|i| (i, now)).collect())
            .await
            .unwrap();
        let http = store
            .query(OastQuery::all().by_kind(InteractionKind::Http))
            .await
            .unwrap();
        let filter = InteractionFilter::by_kind(InteractionKind::Http);
        let want: Vec<_> = got.iter().filter(|i| filter.matches(i)).cloned().collect();
        assert_eq!(
            http.into_iter().map(|s| s.interaction).collect::<Vec<_>>(),
            want
        );
        // Summaries carry a one-line detail.
        let all = store.query(OastQuery::all()).await.unwrap();
        let details: Vec<String> = all.iter().map(|s| s.summary().detail).collect();
        assert_eq!(details[0], "A query");
        assert_eq!(details[1], "GET / HTTP/1.1");
        assert!(details[2].starts_with("220 "), "{}", details[2]);
        assert_eq!(all[0].summary().custom_data.as_deref(), Some("abc"));
    }

    /// Query-minimising resolvers send an NS lookup for the bare id first:
    /// no custom data, a plain row.
    #[test]
    fn ns_hits_without_custom_data_summarise_plainly() {
        let p = payload(Some("tag"));
        let mut i = interaction("ns", &p, InteractionKind::Dns, secs(1));
        i.custom_data = None;
        i.dns = Some(crate::oast::DnsDetails {
            qtype: crate::oast::DnsQueryType::Ns,
            raw_query: Vec::new(),
        });
        let s = StoredInteraction {
            seq: OastSeq(1),
            received_at: secs(2),
            interaction: i,
        }
        .summary();
        assert_eq!(s.detail, "NS query");
        assert_eq!(s.custom_data, None);
        assert_eq!(s.payload_id, *p.id());
    }

    #[test]
    fn summaries_sanitise_server_text() {
        let p = payload(None);
        let mut i = interaction("x", &p, InteractionKind::Smtp, secs(1));
        i.smtp = Some(crate::oast::SmtpDetails {
            protocol: crate::oast::SmtpProtocol::Smtp,
            conversation: format!("\u{1b}[31mEHLO\u{202e}evil{}\r\nQUIT", "z".repeat(500)),
        });
        let s = StoredInteraction {
            seq: OastSeq(1),
            received_at: secs(2),
            interaction: i,
        }
        .summary();
        assert!(
            !s.detail.chars().any(|c| c.is_control() || c == '\u{202e}'),
            "{}",
            s.detail
        );
        assert_eq!(s.detail.chars().count(), MAX_DETAIL_CHARS + 1);
        assert!(s.detail.ends_with('…'));
    }

    /// QA K4: zero-width / invisible characters are replaced too, and a
    /// server-sent custom data field is capped.
    #[test]
    fn summaries_strip_invisible_characters_and_cap_custom_data() {
        let p = payload(None);
        let mut i = interaction("x", &p, InteractionKind::Smtp, secs(1));
        i.smtp = Some(crate::oast::SmtpDetails {
            protocol: crate::oast::SmtpProtocol::Smtp,
            conversation: "EH\u{200b}LO\u{2066}a\u{feff}b\u{061c}c\u{00ad}".to_owned(),
        });
        i.custom_data = Some(format!("\u{200d}{}", "q".repeat(5000)));
        let s = StoredInteraction {
            seq: OastSeq(1),
            received_at: secs(2),
            interaction: i,
        }
        .summary();
        assert_eq!(s.detail, "EH\u{fffd}LO\u{fffd}a\u{fffd}b\u{fffd}c\u{fffd}");
        let custom = s.custom_data.unwrap();
        assert!(custom.starts_with('\u{fffd}'), "{custom}");
        assert_eq!(custom.chars().count(), MAX_CUSTOM_CHARS + 1);
    }

    #[tokio::test]
    async fn payload_records_round_trip() {
        let store = OastStore::open_in_memory().await.unwrap();
        let (a, b) = (payload(Some("one")), payload(None));
        let ip = {
            let ids = IdGenerator::new(SecretKey::generate().unwrap().correlation_id()).unwrap();
            Payload::new(
                ids.next_id().unwrap(),
                None,
                Some(ServerLocation::new("[2001:db8::1]")),
            )
            .unwrap()
        };
        for (p, note) in [(&a, Some("Recast #1".to_owned())), (&b, None), (&ip, None)] {
            store
                .record_payload(PayloadRecord {
                    payload: p.clone(),
                    created: secs(5),
                    note,
                })
                .await
                .unwrap();
        }
        // Recording again keeps the first record.
        store
            .record_payload(PayloadRecord {
                payload: a.clone(),
                created: secs(9),
                note: Some("x".repeat(500)),
            })
            .await
            .unwrap();
        let list = store.payloads(0, 0).await.unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].payload, ip, "newest first");
        assert_eq!(list[2].payload, a);
        assert_eq!(list[2].note.as_deref(), Some("Recast #1"));
        assert_eq!(list[2].created, secs(5));
        let got = store.payload(a.id().clone()).await.unwrap().unwrap();
        assert_eq!(got.payload.to_string(), a.to_string());
        assert_eq!(store.payloads(1, 1).await.unwrap()[0].payload, b);
    }

    #[tokio::test]
    async fn payload_placement_round_trips_and_v1_rows_load_with_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let ids = IdGenerator::new(SecretKey::generate().unwrap().correlation_id()).unwrap();
        let server = Some(ServerLocation::new("oast.test"));
        let sub = Payload::new(ids.next_id().unwrap(), Some("tag"), server.clone())
            .unwrap()
            .with_placement(CustomDataPlacement::Subdomain);
        let v1_id = ids.next_id().unwrap();
        {
            // A v1 database with one payload row (no placement column).
            let c = Connection::open(dir.path().join(DB_FILE)).unwrap();
            c.pragma_update(None, "application_id", APPLICATION_ID)
                .unwrap();
            c.execute_batch(MIGRATIONS[0]).unwrap();
            c.pragma_update(None, "user_version", 1).unwrap();
            c.execute(
                "INSERT INTO payloads (id, custom_data, server, created_us, note) \
                 VALUES (?, 'old', 'oast.test', 0, NULL)",
                [v1_id.as_str()],
            )
            .unwrap();
        }
        let store = OastStore::open(dir.path()).await.unwrap();
        store
            .record_payload(PayloadRecord {
                payload: sub.clone(),
                created: secs(1),
                note: None,
            })
            .await
            .unwrap();
        let got = store.payload(sub.id().clone()).await.unwrap().unwrap();
        assert_eq!(got.payload, sub);
        assert_eq!(
            got.payload.to_string(),
            format!("tag.{}.oast.test", sub.id())
        );
        let old = store.payload(v1_id.clone()).await.unwrap().unwrap();
        assert_eq!(old.payload.placement(), CustomDataPlacement::Suffix);
        assert_eq!(old.payload.custom_data(), Some("old"));
    }

    /// A v2 file with one payload and one interaction on it.
    fn v2_file(dir: &Path, id: &PayloadId) {
        let c = Connection::open(dir.join(DB_FILE)).unwrap();
        c.pragma_update(None, "application_id", APPLICATION_ID)
            .unwrap();
        c.execute_batch(MIGRATIONS[0]).unwrap();
        c.execute_batch(MIGRATIONS[1]).unwrap();
        c.pragma_update(None, "user_version", 2).unwrap();
        c.execute(
            "INSERT INTO payloads (id, custom_data, server, created_us, note, placement) \
             VALUES (?, 'old', 'oast.test', 7, 'Recast #3', 'suffix')",
            [id.as_str()],
        )
        .unwrap();
        let p = Payload::new(id.clone(), Some("old"), None).unwrap();
        let hit = interaction("i1", &p, InteractionKind::Dns, secs(9));
        c.execute(
            "INSERT INTO interactions (id, kind, payload_id, server_us, received_us, body) \
             VALUES ('i1', 'dns', ?, 9000000, 9000000, ?)",
            [id.as_str(), &serde_json::to_string(&hit).unwrap()],
        )
        .unwrap();
    }

    #[tokio::test]
    async fn a_v2_file_gets_the_links_table_and_keeps_its_rows() {
        let dir = tempfile::tempdir().unwrap();
        let p = payload(None);
        v2_file(dir.path(), p.id());
        let store = OastStore::open(dir.path()).await.unwrap();
        let rows = store.payload_summaries(0, 0).await.unwrap();
        assert_eq!((rows.len(), rows[0].hits), (1, 1));
        assert_eq!(rows[0].record.note.as_deref(), Some("Recast #3"));
        assert_eq!(store.query(OastQuery::all()).await.unwrap().len(), 1);
        assert!(store.plantings().await.unwrap().is_empty());
        let totals = store.planted_totals().await.unwrap();
        assert_eq!(totals.dropped, 0);
        assert!(totals.since.is_some(), "the view can say since when");
    }

    #[tokio::test]
    async fn an_interrupted_migration_leaves_the_v2_file_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let p = payload(None);
        v2_file(dir.path(), p.id());
        // The migration fails halfway: `planted` is made, then the insert
        // into a table of other columns fails, so all of it rolls back.
        let c = Connection::open(dir.path().join(DB_FILE)).unwrap();
        c.execute_batch("CREATE TABLE settings (other TEXT)")
            .unwrap();
        assert!(OastStore::open(dir.path()).await.is_err());
        let version: i64 = c
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, 2);
        let n: i64 = c
            .query_row(
                "SELECT (SELECT COUNT(*) FROM payloads) + (SELECT COUNT(*) FROM interactions)",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 2);
        assert!(c.prepare("SELECT 1 FROM planted").is_err(), "rolled back");
        // Once the obstacle is gone it goes through.
        c.execute_batch("DROP TABLE settings").unwrap();
        drop(c);
        let store = OastStore::open(dir.path()).await.unwrap();
        assert_eq!(store.payload_count().await.unwrap(), 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn files_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let oast = dir.path().join("project").join(OAST_DIR);
        let store = OastStore::open(&oast).await.unwrap();
        store.save_client(&interactsh_state()).await.unwrap();
        assert_eq!(mode(&oast), 0o700);
        assert_eq!(mode(&oast.join(DB_FILE)), 0o600);
        assert_eq!(mode(&oast.join(CLIENT_FILE)), 0o600);
        for side in ["-wal", "-shm"] {
            let p = oast.join(format!("{DB_FILE}{side}"));
            if p.exists() {
                assert_eq!(mode(&p) & 0o077, 0, "{side}");
            }
        }
        drop(store);

        // Loosened by someone else: tightened again on open / load.
        fs::set_permissions(&oast, fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(oast.join(CLIENT_FILE), fs::Permissions::from_mode(0o644)).unwrap();
        fs::set_permissions(oast.join(DB_FILE), fs::Permissions::from_mode(0o644)).unwrap();
        let store = OastStore::open(&oast).await.unwrap();
        assert_eq!(mode(&oast), 0o700);
        assert_eq!(mode(&oast.join(DB_FILE)), 0o600);
        assert_eq!(store.load_client().await.unwrap(), Some(interactsh_state()));
        assert_eq!(mode(&oast.join(CLIENT_FILE)), 0o600);

        let backup = store.backup_client().await.unwrap().unwrap();
        assert_eq!(mode(&backup), 0o600);
        assert!(!oast.join(CLIENT_FILE).exists());
        assert!(!oast.join(client_tmp_name()).exists());
    }

    /// QA K4: a symlinked client file (or temp file) is never followed:
    /// not read, not chmod-ed, not written through.
    #[cfg(unix)]
    #[tokio::test]
    async fn symlinks_are_never_followed() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let dir = tempfile::tempdir().unwrap();
        let oast = dir.path().join(OAST_DIR);
        let store = OastStore::open(&oast).await.unwrap();
        let victim = dir.path().join("victim");
        let valid = serde_json::to_vec(&ClientFile {
            format: CLIENT_FORMAT.to_owned(),
            version: CLIENT_VERSION,
            state: interactsh_state(),
        })
        .unwrap();
        fs::write(&victim, &valid).unwrap();
        fs::set_permissions(&victim, fs::Permissions::from_mode(0o644)).unwrap();
        let client = oast.join(CLIENT_FILE);
        symlink(&victim, &client).unwrap();

        // Load: refused, the target is untouched.
        let err = store.load_client().await.unwrap_err();
        assert!(matches!(err, OastStoreError::Corrupt { .. }), "{err:?}");
        assert_eq!(mode(&victim), 0o644);

        // Backup: the link is moved aside as is, the target keeps its mode.
        let backup = store.backup_client().await.unwrap().unwrap();
        assert!(fs::symlink_metadata(&backup)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(mode(&victim), 0o644);

        // Save over a link (and a planted temp link): replaced, not
        // written through.
        symlink(&victim, &client).unwrap();
        symlink(&victim, oast.join(client_tmp_name())).unwrap();
        let other = ClientState::new(SecretKey::from_bytes(&[3; 32]).unwrap());
        store.save_client(&other).await.unwrap();
        assert!(fs::symlink_metadata(&client).unwrap().file_type().is_file());
        assert_eq!(fs::read(&victim).unwrap(), valid);
        assert_eq!(mode(&client), 0o600);
        assert_eq!(store.load_client().await.unwrap(), Some(other));
    }

    /// ORACLE-1: a received project's `oast/` or database can be a link. It
    /// is refused before anything is created or has its mode changed.
    #[cfg(unix)]
    #[tokio::test]
    async fn oast_store_refuses_linked_dir_and_db() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let tmp = tempfile::tempdir().unwrap();
        let refused = |r: StoreResult<OastStore>, want: &str| match r {
            Err(OastStoreError::Refused { what, .. }) => assert_eq!(what, want),
            other => panic!("{want}: {other:?}"),
        };

        // The folder: a link to somebody's 0755 directory.
        let victim = tmp.path().join("victim");
        fs::create_dir(&victim).unwrap();
        fs::set_permissions(&victim, fs::Permissions::from_mode(0o755)).unwrap();
        let linked = tmp.path().join("a").join(OAST_DIR);
        fs::create_dir(tmp.path().join("a")).unwrap();
        symlink(&victim, &linked).unwrap();
        refused(OastStore::open(&linked).await, "oast/ is a link");
        assert_eq!(mode(&victim), 0o755);
        assert_eq!(fs::read_dir(&victim).unwrap().count(), 0);

        // Each database file: a link to nothing, and to a 0644 text file.
        let text = tmp.path().join("text");
        fs::write(&text, "mine").unwrap();
        fs::set_permissions(&text, fs::Permissions::from_mode(0o644)).unwrap();
        let missing = tmp.path().join("missing");
        for (n, name) in DB_FILES.into_iter().enumerate() {
            for target in [&missing, &text] {
                let oast = tmp.path().join(format!("p{n}")).join(OAST_DIR);
                fs::create_dir_all(&oast).unwrap();
                let link = oast.join(name);
                symlink(target, &link).unwrap();
                refused(
                    OastStore::open(&oast).await,
                    &format!("oast/{name} is a link"),
                );
                assert!(!missing.exists(), "{name}");
                assert_eq!(mode(&text), 0o644, "{name}");
                assert_eq!(fs::read_to_string(&text).unwrap(), "mine", "{name}");
                assert_eq!(fs::read_dir(&oast).unwrap().count(), 1, "{name}");
                fs::remove_file(&link).unwrap();
            }
        }

        // The folder swapped for a link later: a new client is not saved
        // through it.
        let oast = tmp.path().join("later").join(OAST_DIR);
        let store = OastStore::open(&oast).await.unwrap();
        fs::rename(&oast, tmp.path().join("aside")).unwrap();
        symlink(&victim, &oast).unwrap();
        assert!(store.save_client(&interactsh_state()).await.is_err());
        assert_eq!(fs::read_dir(&victim).unwrap().count(), 0);
    }

    /// The user's own link above the project (a linked home or work folder)
    /// is no reason to refuse it.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_project_reached_through_a_link_opens() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("disk")).unwrap();
        std::os::unix::fs::symlink(tmp.path().join("disk"), tmp.path().join("work")).unwrap();
        let oast = tmp.path().join("work/acme").join(OAST_DIR);
        drop(OastStore::open(&oast).await.unwrap());
        assert!(tmp.path().join("disk/acme/oast").join(DB_FILE).is_file());
    }

    /// ORACLE-2: a received database must not hide hits: not with a trigger,
    /// and not with a table that ignores rows.
    #[tokio::test]
    async fn a_database_that_would_hide_hits_is_noticed() {
        let p = payload(None);
        let hit = |id: &str| (interaction(id, &p, InteractionKind::Dns, secs(1)), secs(1));
        let dir = tempfile::tempdir().unwrap();
        drop(OastStore::open(dir.path()).await.unwrap());
        let sql = |text: &str| {
            Connection::open(dir.path().join(DB_FILE))
                .unwrap()
                .execute_batch(text)
                .unwrap();
        };
        sql("CREATE TRIGGER t BEFORE INSERT ON interactions
             BEGIN SELECT RAISE(IGNORE); END;");
        assert!(matches!(
            OastStore::open(dir.path()).await.unwrap_err(),
            OastStoreError::Foreign { .. }
        ));
        sql("DROP TRIGGER t; CREATE UNIQUE INDEX u ON interactions(kind);");
        let store = OastStore::open(dir.path()).await.unwrap();
        let first = store.insert_interactions(vec![hit("one")]).await.unwrap();
        assert_eq!(first.len(), 1);
        // A real duplicate stays silent, a dropped hit does not.
        assert!(store
            .insert_interactions(vec![hit("one")])
            .await
            .unwrap()
            .is_empty());
        assert!(store.insert_interactions(vec![hit("two")]).await.is_err());
    }

    /// QA K4: a database written by a newer hexe (higher user_version) is
    /// refused, not downgraded.
    #[tokio::test]
    async fn newer_databases_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        drop(OastStore::open(dir.path()).await.unwrap());
        {
            let c = Connection::open(dir.path().join(DB_FILE)).unwrap();
            c.pragma_update(None, "user_version", MIGRATIONS.len() as i64 + 1)
                .unwrap();
        }
        assert!(matches!(
            OastStore::open(dir.path()).await.unwrap_err(),
            OastStoreError::Foreign { .. }
        ));
    }

    #[tokio::test]
    async fn client_state_save_load_backup() {
        let dir = tempfile::tempdir().unwrap();
        let store = OastStore::open(dir.path()).await.unwrap();
        assert_eq!(store.load_client().await.unwrap(), None);
        assert_eq!(store.backup_client().await.unwrap(), None);
        let state = interactsh_state();
        store.save_client(&state).await.unwrap();
        assert_eq!(store.load_client().await.unwrap(), Some(state.clone()));
        // Overwrite atomically.
        let other = ClientState::new(SecretKey::from_bytes(&[9; 32]).unwrap());
        store.save_client(&other).await.unwrap();
        assert_eq!(store.load_client().await.unwrap(), Some(other.clone()));

        let b1 = store.backup_client().await.unwrap().unwrap();
        store.save_client(&state).await.unwrap();
        let b2 = store.backup_client().await.unwrap().unwrap();
        assert_ne!(b1, b2, "backups never overwrite each other");
        assert_eq!(store.load_client().await.unwrap(), None);
        let kept = read_client_file(&b1).unwrap();
        assert_eq!(kept, Some(other));
    }

    #[tokio::test]
    async fn corrupt_client_files_are_errors_without_echo() {
        let dir = tempfile::tempdir().unwrap();
        let store = OastStore::open(dir.path()).await.unwrap();
        let path = dir.path().join(CLIENT_FILE);
        let secretish = "c2VjcmV0LXNlY3JldC1zZWNyZXQ";
        for text in [
            format!(
                r#"{{"format":"hexe-oast-client","version":1,"state":{{"key":"{secretish}"}}}}"#
            ),
            format!("not json {secretish}"),
            format!(
                r#"{{"format":"other","version":1,"state":{{"key":"{}"}}}}"#,
                SecretKey::from_bytes(&[1; 32]).unwrap().to_base64()
            ),
            r#"{"format":"hexe-oast-client","version":99,"state":{"key":"AAAA"}}"#.to_owned(),
        ] {
            fs::write(&path, &text).unwrap();
            let err = store.load_client().await.unwrap_err();
            assert!(matches!(err, OastStoreError::Corrupt { .. }), "{err:?}");
            let msg = err.to_string();
            assert!(!msg.contains(secretish), "{msg}");
            assert!(!msg.contains("AQEB"), "{msg}");
        }
        assert!(path.exists(), "a corrupt state is never deleted");
        fs::write(&path, vec![b' '; (MAX_CLIENT_FILE + 10) as usize]).unwrap();
        assert!(matches!(
            store.load_client().await.unwrap_err(),
            OastStoreError::Corrupt { .. }
        ));
    }

    #[tokio::test]
    async fn foreign_databases_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join(DB_FILE);
        {
            let c = Connection::open(&db).unwrap();
            c.execute_batch("PRAGMA application_id = 42; CREATE TABLE t(x);")
                .unwrap();
        }
        assert!(matches!(
            OastStore::open(dir.path()).await.unwrap_err(),
            OastStoreError::Foreign { .. }
        ));
    }

    #[tokio::test]
    async fn in_memory_store_keeps_the_client_in_memory() {
        let store = OastStore::open_in_memory().await.unwrap();
        assert!(store.dir().is_none() && store.client_path().is_none());
        let state = interactsh_state();
        store.save_client(&state).await.unwrap();
        assert_eq!(store.load_client().await.unwrap(), Some(state));
        assert_eq!(store.backup_client().await.unwrap(), None);
        assert_eq!(store.load_client().await.unwrap(), None);
    }

    #[test]
    fn micros_round_trip() {
        for t in [
            UNIX_EPOCH,
            secs(1_700_000_000),
            UNIX_EPOCH - Duration::from_secs(5),
        ] {
            assert_eq!(from_micros(to_micros(t)), t);
        }
    }
}
