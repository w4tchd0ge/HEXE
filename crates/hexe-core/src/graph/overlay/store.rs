//! [`GraphOverlayStore`]: the overlay's two tables in the engagement
//! database (design 9).
//!
//! ```sql
//! CREATE TABLE graph_components (
//!   entity_key TEXT NOT NULL, component TEXT NOT NULL,
//!   version INTEGER NOT NULL, value TEXT NOT NULL,
//!   PRIMARY KEY (entity_key, component)) WITHOUT ROWID;
//! CREATE TABLE graph_relations (
//!   from_key TEXT NOT NULL, kind TEXT NOT NULL, to_key TEXT NOT NULL,
//!   PRIMARY KEY (from_key, kind, to_key)) WITHOUT ROWID;
//! ```
//!
//! The store opens **its own connection** on the file the history store
//! created (`PRAGMA application_id = "hxhi"`), like the findings and asset
//! stores, and keeps its schema version in the shared
//! `subsystem_schema(name, version)` table under the name `graph`. It never
//! touches `PRAGMA user_version` (history's) or any other table. A file
//! whose `graph` version is newer than [`SCHEMA_VERSION`] is refused
//! ([`OverlayError::SchemaTooNew`]) with nothing written, so the caller runs
//! without an overlay rather than downgrade it.
//!
//! Every method runs its SQL on `spawn_blocking` and needs a tokio runtime.
//! Reads are bounded ([`Limits`]) and tolerate any column content (a value
//! that is not text, a version that is not an integer): no row of a hostile
//! file can make a read fail or panic. Row content never reaches the log.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rusqlite::types::ValueRef;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};

/// `PRAGMA application_id` of the engagement database (`"hxhi"`).
const APPLICATION_ID: i32 = 0x6878_6869;
/// Name of this subsystem's row in the shared `subsystem_schema` table.
pub const SUBSYSTEM: &str = "graph";
/// The overlay schema version this build reads and writes.
pub const SCHEMA_VERSION: i64 = 1;

/// The schema, version 1.
const SCHEMA_V1: &str = "
CREATE TABLE IF NOT EXISTS graph_components (
    entity_key TEXT    NOT NULL,
    component  TEXT    NOT NULL,
    version    INTEGER NOT NULL,
    value      TEXT    NOT NULL,
    PRIMARY KEY (entity_key, component)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS graph_relations (
    from_key TEXT NOT NULL,
    kind     TEXT NOT NULL,
    to_key   TEXT NOT NULL,
    PRIMARY KEY (from_key, kind, to_key)
) WITHOUT ROWID;";

/// Why the overlay could not be opened, read or written.
#[derive(Debug, thiserror::Error)]
pub enum OverlayError {
    /// The database file could not be opened.
    #[error("cannot open {path}: {source}")]
    Open {
        /// The file.
        path: PathBuf,
        /// SQLite's reason.
        source: rusqlite::Error,
    },
    /// The file could not be created or made private.
    #[error("cannot prepare {path}: {source}")]
    Io {
        /// The file.
        path: PathBuf,
        /// The system's reason.
        source: io::Error,
    },
    /// The file is not a hexe engagement database.
    #[error("{path} is not a hexe project database")]
    Foreign {
        /// The file.
        path: PathBuf,
    },
    /// The file's overlay was written by a newer hexe.
    #[error(
        "the graph overlay is schema version {found}, newer than this hexe understands ({supported})"
    )]
    SchemaTooNew {
        /// The version in the file.
        found: i64,
        /// The newest version this build understands.
        supported: i64,
    },
    /// Another connection held the database lock past the timeout.
    #[error("the project database is locked")]
    Locked,
    /// Any other SQLite failure.
    #[error("graph overlay database error: {0}")]
    Sqlite(rusqlite::Error),
    /// A [`WriteOp::ReadFirst`] found rows the tracker has not read; nothing
    /// was written ([`GraphOverlayStore::apply_read_first`] hands them back
    /// instead of failing).
    #[error("{0} stored graph overlay rows must be read before they are written")]
    Unread(usize),
    /// The blocking task failed or no runtime is running.
    #[error("graph overlay worker failed: {0}")]
    Worker(String),
}

impl From<rusqlite::Error> for OverlayError {
    fn from(e: rusqlite::Error) -> Self {
        match e.sqlite_error_code() {
            Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) => {
                Self::Locked
            }
            _ => Self::Sqlite(e),
        }
    }
}

/// Result alias of this module.
pub type OverlayResult<T> = Result<T, OverlayError>;

/// How much one [`GraphOverlayStore::load`] reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Most component rows.
    pub rows: usize,
    /// Most relation rows.
    pub relations: usize,
    /// Largest value read, in bytes; a larger one is reported without its
    /// text ([`StoredComponent::value`] is `None`).
    pub value_bytes: usize,
    /// Longest key or name read, in bytes; a row with a longer one is
    /// skipped (and stays in the file).
    pub key_bytes: usize,
    /// Most bytes of text read in all.
    pub total_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            rows: 100_000,
            relations: 100_000,
            value_bytes: 256 * 1024,
            key_bytes: 16 * 1024,
            total_bytes: 64 * 1024 * 1024,
        }
    }
}

/// One `graph_components` row as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredComponent {
    /// `entity_key`: durable key text (not checked here).
    pub key: String,
    /// `component`: the component's name (not checked here).
    pub component: String,
    /// `version`; `i64::MAX` when the column does not hold an integer.
    pub version: i64,
    /// `value`; `None` when it is not text or is over [`Limits::value_bytes`].
    pub value: Option<String>,
}

/// One `graph_relations` row as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredRelation {
    /// `from_key`.
    pub from: String,
    /// `kind`: the relation kind's text.
    pub kind: String,
    /// `to_key`.
    pub to: String,
}

/// What a [`GraphOverlayStore::load`] read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Loaded {
    /// The component rows, in primary-key order.
    pub components: Vec<StoredComponent>,
    /// The relation rows, in primary-key order.
    pub relations: Vec<StoredRelation>,
    /// Rows left out because a key or name was not text or was too long.
    pub skipped: u64,
    /// True when a cap stopped the read: the file holds more rows.
    pub truncated: bool,
    /// Set when rows were skipped: [`Limits::key_bytes`] of this load. Of
    /// the skipped rows only one with a longer key or name can sit where
    /// this build writes (text that is not UTF-8, or not text, never does).
    pub longer_than: Option<usize>,
}

/// What the tracker believes a component row holds right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    /// The row's `version`.
    pub version: u32,
    /// The row's `value`, as stored.
    pub value: String,
}

/// What [`GraphOverlayStore::apply_read_first`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Applied {
    /// Every op ran and the transaction is committed; how many rows changed.
    Done(usize),
    /// **Nothing was written.** These rows sit where a
    /// [`WriteOp::ReadFirst`] would have written and are not what the
    /// tracker holds: it must read them (`Tracker::read_late`) first.
    Unread(Vec<StoredComponent>),
}

/// One row-level write. A batch of them is one transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteOp {
    /// A component write (`op` is a [`Self::PutComponent`] or a
    /// [`Self::DeleteComponent`]) from a tracker that may not have read
    /// every stored row. Inside the transaction the row is read first: the
    /// write runs only when there is no row or the row is exactly `held`.
    /// Any other row is one the tracker has never seen; the whole batch is
    /// rolled back and the row handed back ([`Applied::Unread`]).
    ReadFirst {
        /// The write.
        op: Box<WriteOp>,
        /// The row the tracker holds under that key, if it holds one.
        held: Option<Held>,
    },
    /// Insert or replace one component row. A stored row with a newer
    /// `version` (or one that is not an integer) is never replaced, even by
    /// a write the tracker did not know to refuse (a row past a load cap).
    PutComponent {
        /// Durable key text.
        key: String,
        /// Component name.
        component: String,
        /// The component's schema version.
        version: u32,
        /// JSON.
        value: String,
    },
    /// Delete one component row.
    DeleteComponent {
        /// Durable key text.
        key: String,
        /// Component name.
        component: String,
    },
    /// Insert one relation row (a duplicate is ignored).
    PutRelation {
        /// Durable key text of the source.
        from: String,
        /// Relation kind text.
        kind: String,
        /// Durable key text of the target.
        to: String,
    },
    /// Delete one relation row.
    DeleteRelation {
        /// Durable key text of the source.
        from: String,
        /// Relation kind text.
        kind: String,
        /// Durable key text of the target.
        to: String,
    },
}

struct Inner {
    conn: Mutex<Connection>,
    path: Option<PathBuf>,
    /// Row statements committed through this handle.
    writes: AtomicU64,
    /// Write transactions committed through this handle.
    transactions: AtomicU64,
}

/// The overlay tables of one project. Cheap to clone (shared handle).
#[derive(Clone)]
pub struct GraphOverlayStore {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for GraphOverlayStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GraphOverlayStore")
            .field("path", &self.inner.path)
            .finish_non_exhaustive()
    }
}

impl GraphOverlayStore {
    /// Opens the overlay in the engagement database at `path` (which the
    /// history store has created), adding the two tables and the version
    /// row when the file has none.
    pub async fn open(path: impl Into<PathBuf>, busy_timeout: Duration) -> OverlayResult<Self> {
        let path = path.into();
        run_blocking(move || Self::open_file(path, busy_timeout)).await
    }

    /// A private in-memory overlay (tests, sessions without a project file).
    pub async fn open_in_memory() -> OverlayResult<Self> {
        run_blocking(|| {
            let mut conn = Connection::open_in_memory()?;
            migrate(&mut conn, None)?;
            Ok(Self::from_parts(conn, None))
        })
        .await
    }

    fn open_file(path: PathBuf, busy_timeout: Duration) -> OverlayResult<Self> {
        ensure_private_file(&path).map_err(|source| OverlayError::Io {
            path: path.clone(),
            source,
        })?;
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut conn =
            Connection::open_with_flags(&path, flags).map_err(|source| OverlayError::Open {
                path: path.clone(),
                source,
            })?;
        conn.busy_timeout(busy_timeout)?;
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        // The version check comes before anything that could write, so a
        // refused file is left exactly as it was.
        migrate(&mut conn, Some(&path))?;
        // The history store already switched the file to WAL; this is the
        // per-connection half of the same settings.
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        tracing::debug!("graph overlay opened");
        Ok(Self::from_parts(conn, Some(path)))
    }

    fn from_parts(conn: Connection, path: Option<PathBuf>) -> Self {
        Self {
            inner: Arc::new(Inner {
                conn: Mutex::new(conn),
                path,
                writes: AtomicU64::new(0),
                transactions: AtomicU64::new(0),
            }),
        }
    }

    /// The database file, or `None` in memory.
    pub fn path(&self) -> Option<&Path> {
        self.inner.path.as_deref()
    }

    /// How many row statements this handle has committed (tests count them
    /// to prove a load writes nothing).
    pub fn writes(&self) -> u64 {
        self.inner.writes.load(Ordering::Acquire)
    }

    /// How many write transactions this handle has committed.
    pub fn transactions(&self) -> u64 {
        self.inner.transactions.load(Ordering::Acquire)
    }

    /// Reads the overlay within `limits`.
    pub async fn load(&self, limits: Limits) -> OverlayResult<Loaded> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || read_all(&lock(&inner.conn), limits)).await
    }

    /// Applies `ops` in order in **one** transaction: all of them or none.
    /// Returns how many rows changed. A [`WriteOp::ReadFirst`] that finds an
    /// unread row fails the batch with [`OverlayError::Unread`]; a caller
    /// that emits such ops uses [`Self::apply_read_first`].
    pub async fn apply(&self, ops: Vec<WriteOp>) -> OverlayResult<usize> {
        match self
            .apply_read_first(ops, Limits::default().value_bytes)
            .await?
        {
            Applied::Done(changed) => Ok(changed),
            Applied::Unread(rows) => Err(OverlayError::Unread(rows.len())),
        }
    }

    /// [`Self::apply`], handing back the rows a [`WriteOp::ReadFirst`] found
    /// instead of failing. The read and the write are one transaction: when
    /// any such row is found nothing at all is written. `value_bytes` is the
    /// load's [`Limits::value_bytes`], so a late row is read by the same
    /// rule (a larger value comes back without its text). A batch without a
    /// `ReadFirst` op reads nothing.
    pub async fn apply_read_first(
        &self,
        ops: Vec<WriteOp>,
        value_bytes: usize,
    ) -> OverlayResult<Applied> {
        if ops.is_empty() {
            return Ok(Applied::Done(0));
        }
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let mut conn = lock(&inner.conn);
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let mut changed = 0usize;
            let mut unread: Vec<StoredComponent> = Vec::new();
            for op in &ops {
                if let WriteOp::ReadFirst { op, held } = op {
                    if let Some(row) = unread_row(&tx, op, held.as_ref(), value_bytes)? {
                        if !unread
                            .iter()
                            .any(|r| r.key == row.key && r.component == row.component)
                        {
                            unread.push(row);
                        }
                        continue;
                    }
                }
                changed += write_one(&tx, op)?;
            }
            if !unread.is_empty() {
                // Dropped without a commit: rolled back, nothing written.
                drop(tx);
                return Ok(Applied::Unread(unread));
            }
            tx.commit()?;
            inner.writes.fetch_add(ops.len() as u64, Ordering::AcqRel);
            inner.transactions.fetch_add(1, Ordering::AcqRel);
            Ok(Applied::Done(changed))
        })
        .await
    }

    /// Inserts or replaces one component row.
    pub async fn put_component(
        &self,
        key: &str,
        component: &str,
        version: u32,
        value: &str,
    ) -> OverlayResult<()> {
        self.apply(vec![WriteOp::PutComponent {
            key: key.to_owned(),
            component: component.to_owned(),
            version,
            value: value.to_owned(),
        }])
        .await
        .map(|_| ())
    }

    /// Deletes one component row. True when there was one.
    pub async fn delete_component(&self, key: &str, component: &str) -> OverlayResult<bool> {
        self.apply(vec![WriteOp::DeleteComponent {
            key: key.to_owned(),
            component: component.to_owned(),
        }])
        .await
        .map(|n| n > 0)
    }

    /// Inserts one relation row. True when it was new.
    pub async fn put_relation(&self, from: &str, kind: &str, to: &str) -> OverlayResult<bool> {
        self.apply(vec![WriteOp::PutRelation {
            from: from.to_owned(),
            kind: kind.to_owned(),
            to: to.to_owned(),
        }])
        .await
        .map(|n| n > 0)
    }

    /// Deletes one relation row. True when there was one.
    pub async fn delete_relation(&self, from: &str, kind: &str, to: &str) -> OverlayResult<bool> {
        self.apply(vec![WriteOp::DeleteRelation {
            from: from.to_owned(),
            kind: kind.to_owned(),
            to: to.to_owned(),
        }])
        .await
        .map(|n| n > 0)
    }
}

/// The row a read-first `op` would write over or delete, when there is one
/// and it is not `held`. Tolerates any column content, like a load.
fn unread_row(
    tx: &rusqlite::Transaction<'_>,
    op: &WriteOp,
    held: Option<&Held>,
    value_bytes: usize,
) -> OverlayResult<Option<StoredComponent>> {
    let (WriteOp::PutComponent { key, component, .. }
    | WriteOp::DeleteComponent { key, component }) = op
    else {
        // A relation row is its own key: there is nothing to read.
        return Ok(None);
    };
    let cap = i64::try_from(value_bytes).unwrap_or(i64::MAX);
    let mut stmt = tx.prepare_cached(
        "SELECT version,
                CASE WHEN typeof(value) = 'text' AND length(CAST(value AS BLOB)) <= ?3
                     THEN value END
         FROM graph_components WHERE entity_key = ?1 AND component = ?2",
    )?;
    let mut rows = stmt.query(params![key, component, cap])?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let version = match row.get_ref(0)? {
        ValueRef::Integer(v) => v,
        _ => i64::MAX,
    };
    let value = text_of(row.get_ref(1)?);
    if held.is_some_and(|h| i64::from(h.version) == version && value == Some(h.value.as_str())) {
        return Ok(None);
    }
    Ok(Some(StoredComponent {
        key: key.clone(),
        component: component.clone(),
        version,
        value: value.map(str::to_owned),
    }))
}

/// Runs one op inside `tx`; returns how many rows it changed.
fn write_one(tx: &rusqlite::Transaction<'_>, op: &WriteOp) -> OverlayResult<usize> {
    Ok(match op {
        WriteOp::ReadFirst { op, .. } => write_one(tx, op)?,
        WriteOp::PutComponent {
            key,
            component,
            version,
            value,
        } => tx
            .prepare_cached(
                "INSERT INTO graph_components (entity_key, component, version, value)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(entity_key, component)
                 DO UPDATE SET version = excluded.version, value = excluded.value
                 WHERE graph_components.version <= excluded.version",
            )?
            .execute(params![key, component, version, value])?,
        WriteOp::DeleteComponent { key, component } => tx
            .prepare_cached(
                "DELETE FROM graph_components WHERE entity_key = ?1 AND component = ?2",
            )?
            .execute(params![key, component])?,
        WriteOp::PutRelation { from, kind, to } => tx
            .prepare_cached(
                "INSERT OR IGNORE INTO graph_relations (from_key, kind, to_key)
                 VALUES (?1, ?2, ?3)",
            )?
            .execute(params![from, kind, to])?,
        WriteOp::DeleteRelation { from, kind, to } => tx
            .prepare_cached(
                "DELETE FROM graph_relations WHERE from_key = ?1 AND kind = ?2 AND to_key = ?3",
            )?
            .execute(params![from, kind, to])?,
    })
}

/// The text of a column, when it is UTF-8 text.
fn text_of(value: ValueRef<'_>) -> Option<&str> {
    match value {
        ValueRef::Text(bytes) => std::str::from_utf8(bytes).ok(),
        _ => None,
    }
}

/// Reads both tables within `limits`. Tolerates any column content.
fn read_all(conn: &Connection, limits: Limits) -> OverlayResult<Loaded> {
    let mut out = Loaded::default();
    let mut budget = limits.total_bytes;
    let key_cap = i64::try_from(limits.key_bytes).unwrap_or(i64::MAX);
    let value_cap = i64::try_from(limits.value_bytes).unwrap_or(i64::MAX);
    let row_cap = i64::try_from(limits.rows).unwrap_or(i64::MAX);
    let rel_cap = i64::try_from(limits.relations).unwrap_or(i64::MAX);
    {
        // The value is only fetched when it is text within the cap, so an
        // oversized one is never copied out of the page cache.
        let mut stmt = conn.prepare(
            "SELECT entity_key, component, version,
                    CASE WHEN typeof(value) = 'text'
                              AND length(CAST(value AS BLOB)) <= ?2
                         THEN value END
             FROM graph_components
             WHERE typeof(entity_key) = 'text' AND typeof(component) = 'text'
               AND length(CAST(entity_key AS BLOB)) <= ?1
               AND length(CAST(component AS BLOB)) <= ?1
             ORDER BY entity_key, component
             LIMIT ?3",
        )?;
        let mut rows = stmt.query(params![key_cap, value_cap, row_cap.saturating_add(1)])?;
        while let Some(row) = rows.next()? {
            if out.components.len() >= limits.rows {
                out.truncated = true;
                break;
            }
            let (Some(key), Some(component)) = (text_of(row.get_ref(0)?), text_of(row.get_ref(1)?))
            else {
                // Text that is not UTF-8.
                out.skipped += 1;
                continue;
            };
            let version = match row.get_ref(2)? {
                ValueRef::Integer(v) => v,
                _ => i64::MAX,
            };
            let value = text_of(row.get_ref(3)?);
            let cost = key.len() + component.len() + value.map_or(0, str::len);
            let Some(left) = budget.checked_sub(cost) else {
                out.truncated = true;
                break;
            };
            budget = left;
            out.components.push(StoredComponent {
                key: key.to_owned(),
                component: component.to_owned(),
                version,
                value: value.map(str::to_owned),
            });
        }
    }
    {
        let mut stmt = conn.prepare(
            "SELECT from_key, kind, to_key
             FROM graph_relations
             WHERE typeof(from_key) = 'text' AND typeof(kind) = 'text'
               AND typeof(to_key) = 'text'
               AND length(CAST(from_key AS BLOB)) <= ?1
               AND length(CAST(kind AS BLOB)) <= ?1
               AND length(CAST(to_key AS BLOB)) <= ?1
             ORDER BY from_key, kind, to_key
             LIMIT ?2",
        )?;
        let mut rows = stmt.query(params![key_cap, rel_cap.saturating_add(1)])?;
        while let Some(row) = rows.next()? {
            if out.relations.len() >= limits.relations {
                out.truncated = true;
                break;
            }
            let (Some(from), Some(kind), Some(to)) = (
                text_of(row.get_ref(0)?),
                text_of(row.get_ref(1)?),
                text_of(row.get_ref(2)?),
            ) else {
                out.skipped += 1;
                continue;
            };
            let Some(left) = budget.checked_sub(from.len() + kind.len() + to.len()) else {
                out.truncated = true;
                break;
            };
            budget = left;
            out.relations.push(StoredRelation {
                from: from.to_owned(),
                kind: kind.to_owned(),
                to: to.to_owned(),
            });
        }
    }
    // Rows the WHERE clauses left out (a key that is not text, or too long).
    let total: i64 = conn.query_row(
        "SELECT (SELECT count(*) FROM graph_components) + (SELECT count(*) FROM graph_relations)",
        [],
        |r| r.get(0),
    )?;
    if !out.truncated {
        let read = (out.components.len() + out.relations.len()) as u64 + out.skipped;
        out.skipped += u64::try_from(total).unwrap_or(0).saturating_sub(read);
    }
    if out.skipped > 0 {
        out.longer_than = Some(limits.key_bytes);
    }
    Ok(out)
}

/// Checks the file is an engagement database and brings the overlay schema
/// to [`SCHEMA_VERSION`], in one transaction. `path` is `None` for a private
/// in-memory database, which has no owner to check.
fn migrate(conn: &mut Connection, path: Option<&Path>) -> OverlayResult<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Some(path) = path {
        // History opens first and stamps the file; the overlay never adopts
        // or stamps one itself.
        let app: i32 = tx.pragma_query_value(None, "application_id", |r| r.get(0))?;
        if app != APPLICATION_ID {
            return Err(OverlayError::Foreign {
                path: path.to_path_buf(),
            });
        }
    }
    let has_table: bool = tx
        .query_row(
            "SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'subsystem_schema'",
            [],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    let version: i64 = if has_table {
        tx.query_row(
            "SELECT version FROM subsystem_schema WHERE name = ?",
            [SUBSYSTEM],
            // A version that is not an integer is not one this build wrote.
            |r| {
                Ok(match r.get_ref(0)? {
                    ValueRef::Integer(v) => v,
                    _ => i64::MAX,
                })
            },
        )
        .optional()?
        .unwrap_or(0)
    } else {
        0
    };
    if version > SCHEMA_VERSION {
        // The transaction is dropped: nothing was written.
        return Err(OverlayError::SchemaTooNew {
            found: version,
            supported: SCHEMA_VERSION,
        });
    }
    if version < SCHEMA_VERSION {
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS subsystem_schema (
                name    TEXT    PRIMARY KEY,
                version INTEGER NOT NULL
            );",
        )?;
        tx.execute_batch(SCHEMA_V1)?;
        tx.execute(
            "INSERT INTO subsystem_schema (name, version) VALUES (?, ?)
             ON CONFLICT(name) DO UPDATE SET version = excluded.version",
            params![SUBSYSTEM, SCHEMA_VERSION],
        )?;
        tracing::info!(to = SCHEMA_VERSION, "graph overlay schema created");
        tx.commit()?;
    }
    Ok(())
}

/// Tightens an existing database file to 0600. A missing file, a symlink or
/// another non-file is refused: the overlay never creates the database.
fn ensure_private_file(path: &Path) -> io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    // Its `-wal` and `-shm` too: SQLite writes through a link there.
    if crate::project::fsutil::irregular_database_file(path).is_some() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o777 != 0o600 {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
    }
    Ok(())
}

/// Runs `f` on the blocking pool.
async fn run_blocking<T, F>(f: F) -> OverlayResult<T>
where
    T: Send + 'static,
    F: FnOnce() -> OverlayResult<T> + Send + 'static,
{
    let handle =
        tokio::runtime::Handle::try_current().map_err(|e| OverlayError::Worker(e.to_string()))?;
    handle
        .spawn_blocking(f)
        .await
        .map_err(|e| OverlayError::Worker(e.to_string()))?
}

/// Locks a mutex; poisoning only means a closure panicked mid-operation
/// (its transaction rolled back on drop), so the data is consistent.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}
