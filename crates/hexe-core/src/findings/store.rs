//! [`FindingsStore`]: the project's `findings.sqlite`.
//!
//! # Schema
//!
//! - `findings`: one row per finding; columns for what lists filter and
//!   sort by (status, severity rank, CVSS score, first host, timestamps,
//!   version), the rest of the model as a JSON `body`.
//! - `finding_hosts`, `finding_tags`, `finding_cwes`: lookup tables for the
//!   host / tag filters and duplicate hints.
//! - `evidence`: one row per item (JSON body), ordered by `position`;
//!   `evidence_blobs` lists the blobs each item references.
//! - `findings_blobs (hash PK, len, bytes, refcount)`: content-addressed
//!   (SHA-256) and deduplicated; an item referencing a blob adds one to its
//!   count, removing the item subtracts one, and a blob at zero is deleted.
//! - `findings_fts`: FTS5 with the `trigram` tokenizer over title,
//!   description and tags (case-insensitive substring search, as history).
//! - `findings_note_fts`: the same over the user's notes; a row only for a
//!   finding that has one (v4).
//! - `counters`: the per-project `F-n` sequence, never reused.
//!
//! **Store convergence (F5).** These tables live in the one engagement DB
//! (the traffic store, `PRAGMA application_id = "hxhi"`), alongside history and
//! assets; `FindingsStore` opens its own connection on that shared file. Its
//! schema version is kept per-subsystem in a shared `subsystem_schema(name,
//! version)` table (history keeps `PRAGMA user_version`), so the three
//! subsystems migrate independently without clobbering one another. The lone
//! history↔findings table-name collision (`blobs`) is disambiguated as
//! `findings_blobs`; every other findings table name is already unique in the
//! file. A pre-F5 standalone `findings.sqlite` (`"hxfi"`) is absorbed once (see
//! [`FindingsStore::absorb_legacy`]) and then retired. A foreign or newer file
//! is refused, never migrated.
//!
//! Every write is one immediate transaction and is announced as a
//! [`FindingsEvent`] after it commits (still under the connection lock, so
//! events arrive in commit order). Every method runs on
//! `spawn_blocking` and needs a tokio runtime. Content never reaches the
//! log: only ids, counts and error classes.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, Connection, OpenFlags, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use super::cutout::{self, CutSide, PlaceCut};
use super::cvss::Cvss4;
use super::evidence::{
    validate_highlights, BlobRef, Evidence, EvidenceKind, Highlight, NewEvidence, NewEvidenceKind,
    Side,
};
use super::id::{EvidenceId, FindingId, IdError};
use super::json::{Bundle, BundledFinding, MAX_FINDINGS};
use super::model::{
    bigrams, check_line, dice, dice_bound, normalise_title, Asset, Finding, FindingDraft, Origin,
    Reference, Severity, Status, ValidationError,
};
use super::{FindingsEvent, MAX_EVIDENCE_PER_FINDING, MAX_LINE_BYTES};
use crate::history::{HistoryError, HistoryId, HistoryStore};
use crate::net::Target;

/// File name of the findings database in a project directory.
pub const DB_FILE: &str = "findings.sqlite";
/// Default [`DuplicateProbe::threshold`].
pub const DEFAULT_TITLE_SIMILARITY: f32 = 0.75;
/// Default page size of [`FindingsQuery`].
pub const DEFAULT_PAGE: usize = 10_000;
/// Largest page a query returns.
pub const MAX_PAGE: usize = 100_000;
/// Most hints [`FindingsStore::duplicates`] returns.
pub const MAX_DUPLICATE_HINTS: usize = 20;
/// Highest `F-n` an import keeps (V5): a file naming `F-4294967295` would
/// otherwise leave the counter no number for the next finding.
pub const MAX_KEPT_SEQ: u32 = 1_000_000_000;
/// `PRAGMA application_id` of the one engagement DB (`"hxhi"`, the traffic
/// store) the findings tables now live in (F5 convergence). Stamped on the
/// shared file and on a fresh in-memory database.
const APPLICATION_ID: i32 = 0x6878_6869;
/// `PRAGMA application_id` of a pre-F5 standalone `findings.sqlite` (`"hxfi"`).
/// Accepted on open (tolerated) and recognised by [`FindingsStore::absorb_legacy`]
/// when folding such a file into the engagement DB.
const LEGACY_APPLICATION_ID: i32 = 0x6878_6669;
/// Name of this subsystem's row in the shared `subsystem_schema` table.
const SUBSYSTEM: &str = "findings";

/// Schema migrations; index `n` upgrades version `n` → `n + 1`.
const MIGRATIONS: &[&str] = &[
    // v1
    "CREATE TABLE counters (
        name  TEXT PRIMARY KEY,
        value INTEGER NOT NULL
    );
    CREATE TABLE findings (
        rid        INTEGER PRIMARY KEY,
        id         TEXT    NOT NULL UNIQUE,
        seq        INTEGER NOT NULL UNIQUE,
        title      TEXT    NOT NULL,
        title_norm TEXT    NOT NULL,
        status     TEXT    NOT NULL,
        severity   INTEGER NOT NULL,
        cvss       TEXT,
        cvss_score INTEGER,
        host       TEXT,
        author     TEXT    NOT NULL,
        created_us INTEGER NOT NULL,
        updated_us INTEGER NOT NULL,
        version    INTEGER NOT NULL,
        body       TEXT    NOT NULL
    );
    CREATE INDEX findings_status   ON findings(status);
    CREATE INDEX findings_severity ON findings(severity);
    CREATE INDEX findings_updated  ON findings(updated_us);
    CREATE TABLE finding_hosts (
        rid  INTEGER NOT NULL REFERENCES findings(rid) ON DELETE CASCADE,
        host TEXT    NOT NULL,
        PRIMARY KEY (rid, host)
    ) WITHOUT ROWID;
    CREATE INDEX finding_hosts_host ON finding_hosts(host);
    CREATE TABLE finding_tags (
        rid INTEGER NOT NULL REFERENCES findings(rid) ON DELETE CASCADE,
        tag TEXT    NOT NULL,
        PRIMARY KEY (rid, tag)
    ) WITHOUT ROWID;
    CREATE INDEX finding_tags_tag ON finding_tags(tag);
    CREATE TABLE finding_cwes (
        rid INTEGER NOT NULL REFERENCES findings(rid) ON DELETE CASCADE,
        cwe INTEGER NOT NULL,
        PRIMARY KEY (rid, cwe)
    ) WITHOUT ROWID;
    CREATE INDEX finding_cwes_cwe ON finding_cwes(cwe);
    CREATE TABLE evidence (
        rid        INTEGER PRIMARY KEY,
        id         TEXT    NOT NULL UNIQUE,
        finding    INTEGER NOT NULL REFERENCES findings(rid) ON DELETE CASCADE,
        position   INTEGER NOT NULL,
        kind       TEXT    NOT NULL,
        created_us INTEGER NOT NULL,
        body       TEXT    NOT NULL
    );
    CREATE INDEX evidence_finding ON evidence(finding, position);
    CREATE TABLE findings_blobs (
        hash     BLOB    PRIMARY KEY,
        len      INTEGER NOT NULL,
        bytes    BLOB    NOT NULL,
        refcount INTEGER NOT NULL
    );
    CREATE TABLE evidence_blobs (
        evidence INTEGER NOT NULL REFERENCES evidence(rid) ON DELETE CASCADE,
        hash     BLOB    NOT NULL
    );
    CREATE INDEX evidence_blobs_evidence ON evidence_blobs(evidence);
    CREATE VIRTUAL TABLE findings_fts USING fts5(title, description, tags, tokenize = 'trigram');",
    // v2 (V4): duplicate hints the user dismissed, one row per pair of
    // finding ids (`a < b` as text, so a pair has one row).
    "CREATE TABLE duplicate_dismissals (
        a TEXT NOT NULL,
        b TEXT NOT NULL,
        PRIMARY KEY (a, b)
    ) WITHOUT ROWID;
    CREATE INDEX duplicate_dismissals_b ON duplicate_dismissals(b);",
    // v3 (F5): index the on-demand entity graph's findings↔host pivot
    // (storage.md "for M9 pivots"). `finding_hosts.host` already indexes the
    // multi-host join; `findings.host` indexes the primary-host pivot that the
    // graph derives a `finding → host` edge from without a lookup-table join.
    "CREATE INDEX IF NOT EXISTS findings_host ON findings(host);",
    // v4: the user's own note. A column, not a field of `body`: an older
    // hexe rewrites `body` whole and would drop the note without a word,
    // so it has to refuse the file instead. FTS5 has no ADD COLUMN; the
    // notes get an index of their own, empty because every note starts
    // empty, which spares rebuilding `findings_fts`. Only findings with a
    // note have a row there.
    "ALTER TABLE findings ADD COLUMN note TEXT NOT NULL DEFAULT '';
    CREATE VIRTUAL TABLE findings_note_fts USING fts5(note, tokenize = 'trigram');",
];

/// Why a findings operation failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum FindingsError {
    /// The database file could not be opened or created.
    #[error("cannot open findings database {}: {source}", path.display())]
    Open {
        /// The file.
        path: PathBuf,
        /// Why.
        source: rusqlite::Error,
    },
    /// The file belongs to another application.
    #[error("{} is not a findings database this hexe can use", path.display())]
    Foreign {
        /// The file.
        path: PathBuf,
    },
    /// The findings were written by a newer hexe; the file is untouched.
    #[error(
        "the findings in {} were written by a newer hexe (format {found}, this one reads up to \
         {known}) · update hexe to open them",
        path.display()
    )]
    Newer {
        /// The file.
        path: PathBuf,
        /// Its findings format.
        found: i64,
        /// The newest format this hexe reads.
        known: i64,
    },
    /// Another process holds the database lock.
    #[error("findings database is locked by another process")]
    Locked,
    /// Any other SQLite error.
    #[error("findings database error: {0}")]
    Database(rusqlite::Error),
    /// File-system error preparing the database file.
    #[error("{}: {}", path.display(), crate::project::fsutil::io_reason(source))]
    Io {
        /// The path.
        path: PathBuf,
        /// Why.
        source: io::Error,
    },
    /// The blocking task died or there is no runtime.
    #[error("findings task failed: {0}")]
    Worker(String),
    /// No randomness for an id.
    #[error(transparent)]
    Id(#[from] IdError),
    /// Input over a cap or malformed; nothing was written.
    #[error(transparent)]
    Invalid(#[from] ValidationError),
    /// No finding with that id.
    #[error("finding {0} not found")]
    NotFound(FindingId),
    /// No evidence item with that id.
    #[error("evidence {0} not found")]
    EvidenceNotFound(EvidenceId),
    /// The finding changed since it was read (optimistic concurrency).
    #[error("finding changed meanwhile (now version {found}, edit based on {expected})")]
    Conflict {
        /// The version the edit was based on.
        expected: u64,
        /// The stored version.
        found: u64,
    },
    /// The finding already holds [`MAX_EVIDENCE_PER_FINDING`] items.
    #[error("a finding holds at most {MAX_EVIDENCE_PER_FINDING} evidence items")]
    TooMuchEvidence,
    /// A new evidence order that is not a permutation of the current one.
    #[error("the evidence order must list each of the finding's items once")]
    BadOrder,
    /// The history row to pin is gone.
    #[error("history row {0} not found")]
    HistoryMissing(HistoryId),
    /// Reading history failed.
    #[error(transparent)]
    History(#[from] HistoryError),
    /// A stored row no longer decodes, or a blob fails its hash.
    #[error("findings database is damaged: {0}")]
    Corrupt(String),
    /// An import names a finding or evidence id this project already has
    /// (the file was imported before, or comes from this project); nothing
    /// was imported.
    #[error(
        "{label} is already in this project{} · nothing changed",
        if *what == "evidence id" { " (same evidence id)" } else { "" }
    )]
    ImportCollision {
        /// The finding's number in the file (`F-3`).
        label: String,
        /// `finding id` or `evidence id`.
        what: &'static str,
    },
    /// An import whose evidence bytes were left out of the file (exported
    /// without evidence bytes); nothing was imported.
    #[error("{label} has no evidence bytes · re-export with Evidence on")]
    ImportWithoutBytes {
        /// The finding's number in the file.
        label: String,
    },
    /// A merge of a finding into itself.
    #[error("a finding cannot be merged into itself")]
    SelfMerge,
    /// An import document was refused.
    #[error(transparent)]
    Json(#[from] super::json::JsonError),
    /// An export wrote nothing.
    #[error(transparent)]
    Export(#[from] super::export::ExportError),
}

impl From<rusqlite::Error> for FindingsError {
    fn from(e: rusqlite::Error) -> Self {
        match e.sqlite_error_code() {
            Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) => {
                Self::Locked
            }
            _ => Self::Database(e),
        }
    }
}

/// Result alias of this module.
pub type FindingsResult<T> = Result<T, FindingsError>;

/// Store settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreOptions {
    /// How long a statement waits for a lock before [`FindingsError::Locked`].
    pub busy_timeout: Duration,
    /// Capacity of the [`FindingsEvent`] channel.
    pub event_capacity: usize,
}

impl Default for StoreOptions {
    fn default() -> Self {
        Self {
            busy_timeout: Duration::from_secs(5),
            event_capacity: 1024,
        }
    }
}

/// Column a [`FindingsQuery`] sorts by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FindingSort {
    /// `F-n`.
    #[default]
    Seq,
    /// Severity rank.
    Severity,
    /// Workflow order (Draft … Retest).
    Status,
    /// Title, case-insensitive.
    Title,
    /// First asset host.
    Host,
    /// CVSS score (findings without one first when ascending).
    Cvss,
    /// Last change.
    Updated,
    /// Creation.
    Created,
}

/// Sort direction (the one every table shares).
pub use crate::tree::SortDir;

/// Filter, sort and page of [`FindingsStore::list`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindingsQuery {
    /// Any of these severities (empty: all).
    pub severities: Vec<Severity>,
    /// Any of these statuses (empty: all).
    pub statuses: Vec<Status>,
    /// None of these statuses.
    pub hidden: Vec<Status>,
    /// A host containing this (ASCII case-insensitive).
    pub host: Option<String>,
    /// Exactly this tag.
    pub tag: Option<String>,
    /// Title, description, tags or note containing this (case-insensitive).
    pub text: Option<String>,
    /// Sort column; ties break by `F-n` in the same direction.
    pub sort: FindingSort,
    /// Sort direction.
    pub dir: SortDir,
    /// Severities first (most severe on top), `sort` inside each; sorting by
    /// severity itself turns the groups with `dir`.
    pub grouped: bool,
    /// Rows to skip.
    pub offset: usize,
    /// Rows to return (at most [`MAX_PAGE`]).
    pub limit: usize,
}

impl Default for FindingsQuery {
    fn default() -> Self {
        Self {
            severities: Vec::new(),
            statuses: Vec::new(),
            hidden: Vec::new(),
            host: None,
            tag: None,
            text: None,
            sort: FindingSort::Seq,
            dir: SortDir::Asc,
            grouped: false,
            offset: 0,
            limit: DEFAULT_PAGE,
        }
    }
}

/// One row of the findings list (no text, no evidence).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindingSummary {
    /// Its id.
    pub id: FindingId,
    /// Its number.
    pub seq: u32,
    /// Title.
    pub title: String,
    /// Status.
    pub status: Status,
    /// Severity.
    pub severity: Severity,
    /// CVSS score × 10, if a vector is set.
    pub cvss_tenths: Option<u8>,
    /// First asset host.
    pub host: Option<String>,
    /// Tags, sorted.
    pub tags: Vec<String>,
    /// Evidence items.
    pub evidence_count: u32,
    /// Exchanges among them: the requests the finding was seen at.
    pub exchange_count: u32,
    /// Created.
    pub created_at: SystemTime,
    /// Last change.
    pub updated_at: SystemTime,
    /// Version.
    pub version: u64,
}

impl FindingSummary {
    /// `F-12`.
    pub fn label(&self) -> String {
        format!("F-{}", self.seq)
    }

    /// The CVSS score, if any.
    pub fn cvss_score(&self) -> Option<f32> {
        self.cvss_tenths.map(|t| f32::from(t) / 10.0)
    }
}

/// How many findings share a severity and a status
/// ([`FindingsStore::tally`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FindingTally {
    /// The severity.
    pub severity: Severity,
    /// The status.
    pub status: Status,
    /// How many.
    pub count: u64,
}

/// Where one finding sits ([`FindingsStore::owners`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindingPlace {
    /// The finding (U9: the Map card lists it).
    pub id: FindingId,
    /// Its number (`F-12`).
    pub seq: u32,
    /// Its title.
    pub title: String,
    /// Its severity.
    pub severity: Severity,
    /// Its first asset host.
    pub host: Option<String>,
    /// The history row its origin names, if any.
    pub history: Option<HistoryId>,
    /// The history rows its exchange evidence was copied from (QA-2221),
    /// in evidence order, without duplicates, at most
    /// [`MAX_PLACE_EVIDENCE`].
    pub evidence: Vec<HistoryId>,
}

/// Most evidence rows [`FindingsStore::owners`] reads per finding.
pub const MAX_PLACE_EVIDENCE: usize = 8;

/// One finding's origin row ([`FindingsStore::origins`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindingOrigin {
    /// The finding.
    pub id: FindingId,
    /// Its number (`F-12`).
    pub seq: u32,
    /// Its title.
    pub title: String,
    /// The history row its origin names, if any.
    pub history: Option<HistoryId>,
}

/// What [`FindingsStore::duplicates`] compares against.
#[derive(Debug, Clone, PartialEq)]
pub struct DuplicateProbe {
    /// The finding being edited (never its own duplicate).
    pub exclude: Option<FindingId>,
    /// Its asset hosts.
    pub hosts: Vec<String>,
    /// Its CWE numbers.
    pub cwes: Vec<u32>,
    /// Its title.
    pub title: String,
    /// Least title similarity (0.0–1.0) that counts.
    pub threshold: f32,
}

impl DuplicateProbe {
    /// The probe for `draft` (default threshold, nothing excluded).
    pub fn of(draft: &FindingDraft) -> Self {
        Self {
            exclude: None,
            hosts: draft.assets.iter().map(|a| a.host.clone()).collect(),
            cwes: draft.cwes().collect(),
            title: draft.title.clone(),
            threshold: DEFAULT_TITLE_SIMILARITY,
        }
    }
}

/// Why a finding may be a duplicate.
#[derive(Debug, Clone, PartialEq)]
pub enum DuplicateReason {
    /// Same host and same CWE.
    SameCwe {
        /// The shared host.
        host: String,
        /// The shared CWE.
        cwe: u32,
    },
    /// A similar title (on a shared host, when the probe has hosts).
    SimilarTitle {
        /// The shared host, if the probe had hosts.
        host: Option<String>,
        /// Title similarity, 0.0–1.0.
        similarity: f32,
    },
}

/// A possible duplicate. Hints only: nothing is ever merged automatically.
#[derive(Debug, Clone, PartialEq)]
pub struct DuplicateHint {
    /// The other finding.
    pub id: FindingId,
    /// Its number.
    pub seq: u32,
    /// Its title.
    pub title: String,
    /// Why.
    pub reason: DuplicateReason,
}

/// The findings database of one project. Cheap to clone (shared handle).
#[derive(Clone)]
pub struct FindingsStore {
    inner: Arc<Inner>,
}

struct Inner {
    conn: Mutex<Connection>,
    events: broadcast::Sender<FindingsEvent>,
    path: Option<PathBuf>,
    /// Moves on every announced change ([`FindingsStore::generation`]).
    generation: crate::generation::Generation,
}

impl fmt::Debug for FindingsStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FindingsStore")
            .field("path", &self.inner.path)
            .finish_non_exhaustive()
    }
}

impl FindingsStore {
    /// Opens (creating if needed, 0600) the database file at `path`,
    /// enables WAL and migrates the schema.
    pub async fn open(path: impl Into<PathBuf>, options: StoreOptions) -> FindingsResult<Self> {
        let path = path.into();
        run_blocking(move || Self::open_file(path, options)).await
    }

    /// A private in-memory database (tests, throwaway sessions).
    pub async fn open_in_memory(options: StoreOptions) -> FindingsResult<Self> {
        run_blocking(move || {
            let mut conn = Connection::open_in_memory()?;
            configure(&conn, options.busy_timeout)?;
            migrate(&mut conn, Path::new(":memory:"))?;
            Ok(Self::from_parts(conn, None, &options))
        })
        .await
    }

    fn open_file(path: PathBuf, options: StoreOptions) -> FindingsResult<Self> {
        ensure_private_file(&path).map_err(|source| FindingsError::Io {
            path: path.clone(),
            source,
        })?;
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut conn =
            Connection::open_with_flags(&path, flags).map_err(|source| FindingsError::Open {
                path: path.clone(),
                source,
            })?;
        let not_ours = |e: FindingsError| match e {
            // Not SQLite at all (a misplaced file): refuse like a foreign one.
            FindingsError::Database(ref d)
                if d.sqlite_error_code() == Some(rusqlite::ErrorCode::NotADatabase) =>
            {
                FindingsError::Foreign { path: path.clone() }
            }
            other => other,
        };
        configure(&conn, options.busy_timeout).map_err(not_ours)?;
        // Ownership is checked (and the schema migrated) before anything
        // else touches the file, so a refused foreign database is left
        // exactly as it was (not even switched to WAL).
        migrate(&mut conn, &path).map_err(not_ours)?;
        // WAL: a crash never loses committed findings. SQLite gives the
        // -wal / -shm files the database file's mode (0600).
        let mode: String =
            conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            tracing::warn!(mode = %mode, "findings database did not switch to WAL");
        }
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        tracing::debug!("findings database opened");
        Ok(Self::from_parts(conn, Some(path), &options))
    }

    fn from_parts(conn: Connection, path: Option<PathBuf>, options: &StoreOptions) -> Self {
        let (events, _) = broadcast::channel(options.event_capacity.max(1));
        Self {
            inner: Arc::new(Inner {
                conn: Mutex::new(conn),
                events,
                path,
                generation: crate::generation::Generation::new(),
            }),
        }
    }

    /// The database file, or `None` in memory.
    pub fn path(&self) -> Option<&Path> {
        self.inner.path.as_deref()
    }

    /// Subscribes to change notifications.
    pub fn subscribe(&self) -> broadcast::Receiver<FindingsEvent> {
        self.inner.events.subscribe()
    }

    /// A number that moves with every [`FindingsEvent`] (and an absorbed
    /// legacy file): equal values mean no finding was created, changed or
    /// deleted in between. Values of two different stores are never equal.
    pub fn generation(&self) -> u64 {
        self.inner.generation.get()
    }

    /// Folds a pre-F5 standalone `findings.sqlite` (`"hxfi"`) at `legacy` into
    /// this (engagement-DB) store, once (F5 convergence).
    ///
    /// Every finding, its hosts/tags/CWEs, evidence items, deduped evidence
    /// blobs (byte-exact), FTS index rows, the `F-n` counter and dismissed
    /// duplicate pairs are copied with their ids and relationships intact, in
    /// one transaction. Returns [`LegacyAbsorb::absorbed`] true only when the
    /// copy happened, so the caller may then retire the old file. It is a
    /// no-op (and `absorbed` is false) when the legacy file is missing, is not
    /// a findings database, or this store already holds findings (so re-running
    /// never duplicates rows). No-op errors never touch either file.
    pub async fn absorb_legacy(&self, legacy: impl Into<PathBuf>) -> FindingsResult<LegacyAbsorb> {
        let legacy = legacy.into();
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            if !legacy.is_file() {
                return Ok(LegacyAbsorb::default());
            }
            let legacy_str = legacy.to_string_lossy().into_owned();
            let mut conn = lock(&inner.conn);
            // Already populated → treat as absorbed earlier; do not copy again.
            // The guard covers every table `absorb_findings` copies into, not
            // just `findings`: a legacy file whose findings were all deleted
            // still carries a `counters` row (the `F-n` sequence is never
            // reused) and may carry dismissed duplicate pairs, so checking
            // `findings` alone would let a crash-before-retire re-attempt the
            // copy and hit a `counters`/`duplicate_dismissals` primary-key
            // conflict (QA-1190). "Any findings-subsystem row present" is the
            // right pristine-subsystem test for a one-time absorb.
            let have: i64 = conn.query_row(
                "SELECT (SELECT count(*) FROM findings)
                      + (SELECT count(*) FROM counters)
                      + (SELECT count(*) FROM duplicate_dismissals)",
                [],
                |r| r.get(0),
            )?;
            if have > 0 {
                return Ok(LegacyAbsorb::default());
            }
            conn.execute("ATTACH DATABASE ? AS legacy", [legacy_str])?;
            let out = absorb_findings(&mut conn);
            // Always detach, even on error, so the connection stays usable.
            let _ = conn.execute("DETACH DATABASE legacy", []);
            // Copied rows have no event of their own; the counter still
            // moves. Here, on the blocking thread, so it moves even when the
            // caller's future was dropped mid-await (EG2).
            inner.generation.bump();
            out
        })
        .await
    }

    /// Creates a finding from `draft` (normalised and validated) with
    /// `evidence`, all in one transaction. Returns it as stored.
    pub async fn create(
        &self,
        draft: FindingDraft,
        evidence: Vec<NewEvidence>,
    ) -> FindingsResult<Finding> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let draft = draft.normalise()?;
            if evidence.len() > MAX_EVIDENCE_PER_FINDING {
                return Err(FindingsError::TooMuchEvidence);
            }
            let id = FindingId::generate()?;
            let now = now_trunc();
            let prepared = evidence
                .into_iter()
                .map(|e| Ok(e.prepare(EvidenceId::generate()?, id, now)?))
                .collect::<FindingsResult<Vec<_>>>()?;
            let mut conn = lock(&inner.conn);
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let seq: i64 = tx.query_row(
                "INSERT INTO counters (name, value) VALUES ('seq', 1)
                 ON CONFLICT(name) DO UPDATE SET value = value + 1 RETURNING value",
                [],
                |r| r.get(0),
            )?;
            let seq = u32::try_from(seq).map_err(|_| corrupt("finding counter out of range"))?;
            let finding = Finding {
                id,
                seq,
                draft,
                evidence: prepared.iter().map(|(e, _)| e.id).collect(),
                created_at: now,
                updated_at: now,
                version: 1,
            };
            let body = body_json(&finding.draft)?;
            tx.execute(
                "INSERT INTO findings (id, seq, title, title_norm, status, severity, cvss,
                     cvss_score, host, author, created_us, updated_us, version, body,
                     note)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                params![
                    id.to_string(),
                    seq,
                    finding.draft.title,
                    normalise_title(&finding.draft.title),
                    finding.draft.status.as_str(),
                    finding.draft.severity.rank(),
                    finding.draft.cvss.as_ref().map(Cvss4::vector),
                    finding.draft.cvss.as_ref().map(Cvss4::score_tenths),
                    finding.draft.assets.first().map(|a| a.host.as_str()),
                    finding.draft.author,
                    to_micros(now),
                    to_micros(now),
                    1i64,
                    body,
                    finding.draft.note,
                ],
            )?;
            let rid = tx.last_insert_rowid();
            write_lookups(&tx, rid, &finding.draft, false)?;
            for (position, (ev, blobs)) in prepared.into_iter().enumerate() {
                insert_evidence(&tx, rid, position as i64, &ev, blobs)?;
            }
            tx.commit()?;
            inner.notify(FindingsEvent::Created { id, seq });
            Ok(finding)
        })
        .await
    }

    /// Loads one finding.
    pub async fn get(&self, id: FindingId) -> FindingsResult<Option<Finding>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            load_finding(&conn, "id = ?", Value::Text(id.to_string()))
        })
        .await
    }

    /// Loads one finding by its number (`F-n`).
    pub async fn get_by_seq(&self, seq: u32) -> FindingsResult<Option<Finding>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            load_finding(&conn, "seq = ?", Value::Integer(i64::from(seq)))
        })
        .await
    }

    /// Replaces the editable fields of finding `id`, if it is still at
    /// `expected_version` ([`FindingsError::Conflict`] otherwise).
    pub async fn update(
        &self,
        id: FindingId,
        expected_version: u64,
        draft: FindingDraft,
    ) -> FindingsResult<Finding> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let draft = draft.normalise()?;
            let mut conn = lock(&inner.conn);
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let (rid, version) = row_version(&tx, id)?;
            if version != expected_version {
                return Err(FindingsError::Conflict {
                    expected: expected_version,
                    found: version,
                });
            }
            let now = now_trunc();
            let next = version.saturating_add(1);
            tx.execute(
                "UPDATE findings SET title = ?, title_norm = ?, status = ?, severity = ?,
                     cvss = ?, cvss_score = ?, host = ?, author = ?, updated_us = ?,
                     version = ?, body = ?, note = ?
                 WHERE rid = ?",
                params![
                    draft.title,
                    normalise_title(&draft.title),
                    draft.status.as_str(),
                    draft.severity.rank(),
                    draft.cvss.as_ref().map(Cvss4::vector),
                    draft.cvss.as_ref().map(Cvss4::score_tenths),
                    draft.assets.first().map(|a| a.host.as_str()),
                    draft.author,
                    to_micros(now),
                    to_i64(next),
                    body_json(&draft)?,
                    draft.note,
                    rid,
                ],
            )?;
            write_lookups(&tx, rid, &draft, true)?;
            let finding = load_finding(&tx, "rid = ?", Value::Integer(rid))?
                .ok_or(FindingsError::NotFound(id))?;
            tx.commit()?;
            inner.notify(FindingsEvent::Updated { id, version: next });
            Ok(finding)
        })
        .await
    }

    /// The places finding `id` was seen at: its exchanges in evidence order,
    /// each cut to the lines around its marks. Reads every pinned message
    /// once, one at a time, so memory holds one of them.
    pub async fn places(&self, id: FindingId) -> FindingsResult<Vec<PlaceCut>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let evidence = {
                let conn = lock(&inner.conn);
                let Some(finding) = load_finding(&conn, "id = ?", Value::Text(id.to_string()))?
                else {
                    return Err(FindingsError::NotFound(id));
                };
                evidence_of(&conn, &finding)?
            };
            let mut out = Vec::new();
            for e in &evidence {
                let EvidenceKind::Exchange(x) = &e.kind else {
                    continue;
                };
                // The lock is taken per message: a save must not wait for
                // 200 places. An item removed meanwhile reads as lost.
                let read = |side: Side| match cutout::blob_of(x, side) {
                    None => (CutSide::NotRecorded, None),
                    Some(blob) => match blob_bytes(&lock(&inner.conn), blob) {
                        Ok(bytes) => (CutSide::Cut(cutout::side(x, side, &bytes)), Some(bytes)),
                        Err(error) => {
                            tracing::warn!(%error, "a finding's pinned message cannot be read");
                            (CutSide::Lost, None)
                        }
                    },
                };
                let (request, bytes) = read(Side::Request);
                let (method, path) = bytes
                    .as_deref()
                    .map(cutout::request_line)
                    .unwrap_or_default();
                drop(bytes);
                let (response, bytes) = read(Side::Response);
                out.push(PlaceCut {
                    evidence: e.id,
                    target: x.target.clone(),
                    method,
                    path,
                    status: bytes.as_deref().and_then(cutout::status_code),
                    request,
                    response,
                });
            }
            Ok(out)
        })
        .await
    }

    /// Deletes finding `id` with its evidence (blobs no longer referenced
    /// go too). `false` if there was no such finding.
    pub async fn delete(&self, id: FindingId) -> FindingsResult<bool> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let mut conn = lock(&inner.conn);
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let rid: Option<i64> = tx
                .query_row(
                    "SELECT rid FROM findings WHERE id = ?",
                    [id.to_string()],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(rid) = rid else {
                return Ok(false);
            };
            let hashes: Vec<Vec<u8>> = {
                let mut stmt = tx.prepare(
                    "SELECT b.hash FROM evidence_blobs b JOIN evidence e ON e.rid = b.evidence
                     WHERE e.finding = ?",
                )?;
                let rows = stmt.query_map([rid], |r| r.get(0))?;
                rows.collect::<Result<_, _>>()?
            };
            for h in &hashes {
                release_blob(&tx, h)?;
            }
            tx.execute("DELETE FROM findings_fts WHERE rowid = ?", [rid])?;
            tx.execute("DELETE FROM findings_note_fts WHERE rowid = ?", [rid])?;
            tx.execute("DELETE FROM findings WHERE rid = ?", [rid])?;
            tx.execute(
                "DELETE FROM duplicate_dismissals WHERE a = ?1 OR b = ?1",
                [id.to_string()],
            )?;
            tx.commit()?;
            inner.notify(FindingsEvent::Deleted(id));
            Ok(true)
        })
        .await
    }

    /// The findings matching `query`, sorted and paged.
    pub async fn list(&self, query: FindingsQuery) -> FindingsResult<Vec<FindingSummary>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let (filter, mut values) = where_clause(&query);
            let dir = match query.dir {
                SortDir::Asc => "ASC",
                SortDir::Desc => "DESC",
            };
            let column = match query.sort {
                FindingSort::Seq => "f.seq",
                FindingSort::Severity => "f.severity",
                FindingSort::Status => STATUS_ORDER,
                FindingSort::Title => "f.title COLLATE NOCASE",
                FindingSort::Host => "coalesce(f.host, '')",
                FindingSort::Cvss => "coalesce(f.cvss_score, -1)",
                FindingSort::Updated => "f.updated_us",
                FindingSort::Created => "f.created_us",
            };
            let group = match (query.grouped, query.sort) {
                (true, FindingSort::Severity) | (false, _) => "",
                (true, _) => "f.severity DESC, ",
            };
            let sql = format!(
                "SELECT f.id, f.seq, f.title, f.status, f.severity, f.cvss_score, f.host,
                    f.created_us, f.updated_us, f.version,
                    (SELECT count(*) FROM evidence e WHERE e.finding = f.rid),
                    (SELECT json_group_array(tag) FROM
                        (SELECT tag FROM finding_tags t WHERE t.rid = f.rid ORDER BY tag)),
                    (SELECT count(*) FROM evidence e
                        WHERE e.finding = f.rid AND e.kind = 'exchange')
                 FROM findings f{filter}
                 ORDER BY {group}{column} {dir}, f.seq {dir}
                 LIMIT ? OFFSET ?"
            );
            values.push(Value::Integer(to_i64(query.limit.min(MAX_PAGE) as u64)));
            values.push(Value::Integer(to_i64(query.offset as u64)));
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(values), summary_row)?;
            let mut out = Vec::new();
            for row in rows {
                if let Some(s) = row? {
                    out.push(s);
                }
            }
            Ok(out)
        })
        .await
    }

    /// The origins of the findings `query` matches, in `F-n` order, in one
    /// query (QA-2262: the graph's request pivots used to load up to 300
    /// whole findings one by one to read this). Sort and offset are
    /// ignored; at most `query.limit` (capped at [`MAX_PAGE`]) rows.
    pub async fn origins(&self, query: FindingsQuery) -> FindingsResult<Vec<FindingOrigin>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let (filter, mut values) = where_clause(&query);
            let sql = format!(
                "SELECT f.id, f.seq, f.title, json_extract(f.body, '$.origin.kind'),
                    json_extract(f.body, '$.origin.ref')
                 FROM findings f{filter} ORDER BY f.seq LIMIT ?"
            );
            values.push(Value::Integer(to_i64(query.limit.min(MAX_PAGE) as u64)));
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(values), |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3).ok().flatten(),
                    r.get::<_, Option<String>>(4).ok().flatten(),
                ))
            })?;
            let mut out = Vec::new();
            for row in rows {
                let (fid, seq, title, kind, reference) = row?;
                let (Ok(id), Ok(seq)) = (fid.parse::<FindingId>(), u32::try_from(seq)) else {
                    continue;
                };
                let kind = kind.and_then(|k| {
                    serde_json::from_value::<super::OriginKind>(serde_json::Value::String(k)).ok()
                });
                let history = kind
                    .zip(reference.as_deref())
                    .and_then(|(k, r)| super::model::origin_history_row(k, r))
                    .map(HistoryId);
                out.push(FindingOrigin {
                    id,
                    seq,
                    title,
                    history,
                });
            }
            Ok(out)
        })
        .await
    }

    /// How many findings match `query`'s filters, by severity and status
    /// (only pairs that occur). [`FindingsQuery::hidden`] is not applied, so
    /// a list can say what it hides.
    pub async fn tally(&self, query: FindingsQuery) -> FindingsResult<Vec<FindingTally>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let query = FindingsQuery {
                hidden: Vec::new(),
                ..query
            };
            let conn = lock(&inner.conn);
            let (filter, values) = where_clause(&query);
            let mut stmt = conn.prepare(&format!(
                "SELECT f.severity, f.status, count(*) FROM findings f{filter}
                 GROUP BY f.severity, f.status ORDER BY f.severity DESC, f.status"
            ))?;
            let rows = stmt.query_map(params_from_iter(values), |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })?;
            let mut out = Vec::new();
            for row in rows {
                let (severity, status, count) = row?;
                let (Some(severity), Some(status)) =
                    (Severity::from_rank(severity), Status::from_tag(&status))
                else {
                    continue;
                };
                out.push(FindingTally {
                    severity,
                    status,
                    count: u64::try_from(count).unwrap_or(0),
                });
            }
            Ok(out)
        })
        .await
    }

    /// How many findings match `query`'s filters.
    pub async fn count(&self, query: FindingsQuery) -> FindingsResult<u64> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let (filter, values) = where_clause(&query);
            let n: i64 = conn.query_row(
                &format!("SELECT count(*) FROM findings f{filter}"),
                params_from_iter(values),
                |r| r.get(0),
            )?;
            Ok(u64::try_from(n).unwrap_or(0))
        })
        .await
    }

    /// How many findings recorded before `before` are still drafts, and the
    /// newest one with its title: what waits for a decision when a project
    /// is opened again. Scanner issues are not findings until recorded.
    pub async fn drafts_before(
        &self,
        before: SystemTime,
    ) -> FindingsResult<(u64, Option<(FindingId, String)>)> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let args = params![Status::Draft.as_str(), to_micros(before)];
            let n: i64 = conn.query_row(
                "SELECT count(*) FROM findings WHERE status = ?1 AND created_us < ?2",
                args,
                |r| r.get(0),
            )?;
            let newest = conn
                .query_row(
                    "SELECT id, title FROM findings WHERE status = ?1 AND created_us < ?2
                     ORDER BY seq DESC LIMIT 1",
                    args,
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                )
                .optional()?
                .and_then(|(id, title)| Some((id.parse::<FindingId>().ok()?, title)));
            Ok((u64::try_from(n).unwrap_or(0), newest))
        })
        .await
    }

    /// Every tag in use with its finding count, by tag.
    pub async fn tags(&self) -> FindingsResult<Vec<(String, u64)>> {
        self.counted("SELECT tag, count(*) FROM finding_tags GROUP BY tag ORDER BY tag")
            .await
    }

    /// Every asset host with its finding count, by host.
    pub async fn hosts(&self) -> FindingsResult<Vec<(String, u64)>> {
        self.counted("SELECT host, count(*) FROM finding_hosts GROUP BY host ORDER BY host")
            .await
    }

    /// Where findings sit, for the Map's severity roll-up (U8, `map.md`
    /// G6): one query, worst first, at most `cap` rows and whether more
    /// exist. False positives are left out (a dismissed finding draws no
    /// badge). The history rows are the one the origin names
    /// ([`super::Origin::history_row`]: `#N`, or `Proxy #N` for a history
    /// row, QA-2221) and the ones its exchange evidence was copied from
    /// (at most [`MAX_PLACE_EVIDENCE`] a finding).
    pub async fn owners(&self, cap: usize) -> FindingsResult<(Vec<FindingPlace>, bool)> {
        self.sites(cap, None).await
    }

    /// Where finding `id` sits: its row of [`Self::owners`], by the same
    /// rules (`None` for a false positive or an unknown id). The entity
    /// graph's finding sync reads one finding's place with this (EG2).
    pub async fn place(&self, id: FindingId) -> FindingsResult<Option<FindingPlace>> {
        Ok(self.sites(1, Some(id)).await?.0.into_iter().next())
    }

    /// [`Self::owners`], of every finding or of `only`.
    async fn sites(
        &self,
        cap: usize,
        only: Option<FindingId>,
    ) -> FindingsResult<(Vec<FindingPlace>, bool)> {
        let inner = Arc::clone(&self.inner);
        let only = only.map(|id| id.to_string());
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let mut stmt = conn.prepare(
                "SELECT f.severity, f.host, json_extract(f.body, '$.origin.kind'),
                    json_extract(f.body, '$.origin.ref'),
                    (SELECT group_concat(h, ',') FROM (
                        SELECT json_extract(e.body, '$.source_history') AS h
                        FROM evidence e
                        WHERE e.finding = f.rid AND e.kind = 'exchange'
                            AND json_extract(e.body, '$.source_history') IS NOT NULL
                        ORDER BY e.position LIMIT ?2)),
                    f.id, f.seq, f.title
                 FROM findings f WHERE f.status <> 'false_positive'
                    AND (?3 IS NULL OR f.id = ?3)
                 ORDER BY f.severity DESC, f.seq LIMIT ?1",
            )?;
            let limit = to_i64(cap.saturating_add(1) as u64);
            let per = to_i64(MAX_PLACE_EVIDENCE as u64);
            let rows = stmt.query_map(params![limit, per, only], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2).ok().flatten(),
                    r.get::<_, Option<String>>(3).ok().flatten(),
                    r.get::<_, Option<String>>(4).ok().flatten(),
                    r.get::<_, String>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, String>(7)?,
                ))
            })?;
            let mut out = Vec::new();
            let mut more = false;
            for row in rows {
                let (rank, host, kind, reference, evidence, fid, seq, title) = row?;
                if out.len() >= cap {
                    more = true;
                    break;
                }
                let (Some(severity), Ok(id), Ok(seq)) = (
                    Severity::from_rank(rank),
                    fid.parse::<FindingId>(),
                    u32::try_from(seq),
                ) else {
                    continue;
                };
                let kind = kind.and_then(|k| {
                    serde_json::from_value::<super::OriginKind>(serde_json::Value::String(k)).ok()
                });
                let history = kind
                    .zip(reference.as_deref())
                    .and_then(|(k, r)| super::model::origin_history_row(k, r))
                    .map(HistoryId);
                let mut rows: Vec<HistoryId> = Vec::new();
                for id in evidence.as_deref().unwrap_or_default().split(',') {
                    let Ok(id) = id.trim().parse::<i64>() else {
                        continue;
                    };
                    if !rows.contains(&HistoryId(id)) && rows.len() < MAX_PLACE_EVIDENCE {
                        rows.push(HistoryId(id));
                    }
                }
                out.push(FindingPlace {
                    id,
                    seq,
                    title,
                    severity,
                    host: host.filter(|h| !h.trim().is_empty()),
                    history,
                    evidence: rows,
                });
            }
            Ok((out, more))
        })
        .await
    }

    async fn counted(&self, sql: &'static str) -> FindingsResult<Vec<(String, u64)>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let mut stmt = conn.prepare(sql)?;
            let rows = stmt.query_map([], |r| {
                let n: i64 = r.get(1)?;
                Ok((r.get::<_, String>(0)?, u64::try_from(n).unwrap_or(0)))
            })?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
        .await
    }

    /// Adds `evidence` at the end of finding `finding`'s list.
    pub async fn add_evidence(
        &self,
        finding: FindingId,
        evidence: NewEvidence,
    ) -> FindingsResult<Evidence> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let (ev, blobs) = evidence.prepare(EvidenceId::generate()?, finding, now_trunc())?;
            let mut conn = lock(&inner.conn);
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let (rid, version) = row_version(&tx, finding)?;
            let (count, last): (i64, Option<i64>) = tx.query_row(
                "SELECT count(*), max(position) FROM evidence WHERE finding = ?",
                [rid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if usize::try_from(count).unwrap_or(usize::MAX) >= MAX_EVIDENCE_PER_FINDING {
                return Err(FindingsError::TooMuchEvidence);
            }
            let position = last.map_or(0, |p| p.saturating_add(1));
            insert_evidence(&tx, rid, position, &ev, blobs)?;
            let next = touch(&tx, rid, version)?;
            tx.commit()?;
            inner.notify(FindingsEvent::Updated {
                id: finding,
                version: next,
            });
            Ok(ev)
        })
        .await
    }

    /// Pins history row `row` as evidence of `finding`: the full request
    /// and response are read with [`HistoryStore::get`] and copied into the
    /// findings store, so the evidence outlives the row. The row id is kept
    /// as provenance only.
    pub async fn add_evidence_from_history(
        &self,
        finding: FindingId,
        history: &HistoryStore,
        row: HistoryId,
        highlights: Vec<Highlight>,
        caption: Option<String>,
    ) -> FindingsResult<Evidence> {
        let evidence = evidence_from_history(history, row, highlights, caption).await?;
        self.add_evidence(finding, evidence).await
    }

    /// The evidence of `finding`, in order.
    pub async fn evidence(&self, finding: FindingId) -> FindingsResult<Vec<Evidence>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let mut stmt = conn.prepare(
                "SELECT e.body FROM evidence e JOIN findings f ON f.rid = e.finding
                 WHERE f.id = ? ORDER BY e.position, e.rid",
            )?;
            let rows = stmt.query_map([finding.to_string()], |r| r.get::<_, String>(0))?;
            let mut out = Vec::new();
            for body in rows {
                out.push(decode_evidence(&body?)?);
            }
            Ok(out)
        })
        .await
    }

    /// One evidence item.
    pub async fn get_evidence(&self, id: EvidenceId) -> FindingsResult<Option<Evidence>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let body: Option<String> = conn
                .query_row(
                    "SELECT body FROM evidence WHERE id = ?",
                    [id.to_string()],
                    |r| r.get(0),
                )
                .optional()?;
            body.map(|b| decode_evidence(&b)).transpose()
        })
        .await
    }

    /// Sets (or with `None`, clears) an evidence item's caption.
    pub async fn set_evidence_caption(
        &self,
        id: EvidenceId,
        caption: Option<String>,
    ) -> FindingsResult<Evidence> {
        if let Some(c) = &caption {
            check_line("caption", c, MAX_LINE_BYTES)?;
        }
        self.edit_evidence(id, move |ev| {
            ev.caption = caption;
            Ok(())
        })
        .await
    }

    /// Replaces an exchange's highlights (validated against the pinned
    /// bytes' lengths).
    pub async fn set_highlights(
        &self,
        id: EvidenceId,
        highlights: Vec<Highlight>,
    ) -> FindingsResult<Evidence> {
        self.edit_evidence(id, move |ev| match &mut ev.kind {
            EvidenceKind::Exchange(x) => {
                validate_highlights(&highlights, x.request.len, x.response.map(|r| r.len))?;
                x.highlights = highlights;
                Ok(())
            }
            _ => Err(ValidationError::Invalid {
                what: "highlights",
                reason: "only exchanges have highlights",
            }),
        })
        .await
    }

    async fn edit_evidence<F>(&self, id: EvidenceId, edit: F) -> FindingsResult<Evidence>
    where
        F: FnOnce(&mut Evidence) -> Result<(), ValidationError> + Send + 'static,
    {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let mut conn = lock(&inner.conn);
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let row: Option<(i64, String, String, i64)> = tx
                .query_row(
                    "SELECT e.rid, e.body, f.id, f.version FROM evidence e
                     JOIN findings f ON f.rid = e.finding WHERE e.id = ?",
                    [id.to_string()],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()?;
            let Some((erid, body, fid, version)) = row else {
                return Err(FindingsError::EvidenceNotFound(id));
            };
            let finding: FindingId = fid.parse().map_err(|_| corrupt("finding id"))?;
            let mut ev = decode_evidence(&body)?;
            edit(&mut ev)?;
            ev.validate_meta()?;
            tx.execute(
                "UPDATE evidence SET body = ? WHERE rid = ?",
                params![evidence_json(&ev)?, erid],
            )?;
            let frid: i64 =
                tx.query_row("SELECT finding FROM evidence WHERE rid = ?", [erid], |r| {
                    r.get(0)
                })?;
            let next = touch(&tx, frid, u64::try_from(version).unwrap_or(0))?;
            tx.commit()?;
            inner.notify(FindingsEvent::Updated {
                id: finding,
                version: next,
            });
            Ok(ev)
        })
        .await
    }

    /// Removes an evidence item (its blobs go when nothing else uses
    /// them). `false` if there was no such item.
    pub async fn remove_evidence(&self, id: EvidenceId) -> FindingsResult<bool> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let mut conn = lock(&inner.conn);
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let row: Option<(i64, i64, String, i64)> = tx
                .query_row(
                    "SELECT e.rid, f.rid, f.id, f.version FROM evidence e
                     JOIN findings f ON f.rid = e.finding WHERE e.id = ?",
                    [id.to_string()],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()?;
            let Some((erid, frid, fid, version)) = row else {
                return Ok(false);
            };
            let finding: FindingId = fid.parse().map_err(|_| corrupt("finding id"))?;
            let hashes: Vec<Vec<u8>> = {
                let mut stmt = tx.prepare("SELECT hash FROM evidence_blobs WHERE evidence = ?")?;
                let rows = stmt.query_map([erid], |r| r.get(0))?;
                rows.collect::<Result<_, _>>()?
            };
            for h in &hashes {
                release_blob(&tx, h)?;
            }
            tx.execute("DELETE FROM evidence WHERE rid = ?", [erid])?;
            let next = touch(&tx, frid, u64::try_from(version).unwrap_or(0))?;
            tx.commit()?;
            inner.notify(FindingsEvent::Updated {
                id: finding,
                version: next,
            });
            Ok(true)
        })
        .await
    }

    /// Reorders `finding`'s evidence; `order` must list each of its items
    /// exactly once.
    pub async fn reorder_evidence(
        &self,
        finding: FindingId,
        order: Vec<EvidenceId>,
    ) -> FindingsResult<()> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let mut conn = lock(&inner.conn);
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let (rid, version) = row_version(&tx, finding)?;
            let current: BTreeMap<String, i64> = {
                let mut stmt = tx.prepare("SELECT id, rid FROM evidence WHERE finding = ?")?;
                let rows = stmt.query_map([rid], |r| Ok((r.get(0)?, r.get(1)?)))?;
                rows.collect::<Result<_, _>>()?
            };
            let wanted: Vec<String> = order.iter().map(ToString::to_string).collect();
            let unique: BTreeSet<&String> = wanted.iter().collect();
            if wanted.len() != current.len()
                || unique.len() != wanted.len()
                || !wanted.iter().all(|w| current.contains_key(w))
            {
                return Err(FindingsError::BadOrder);
            }
            for (position, id) in wanted.iter().enumerate() {
                if let Some(erid) = current.get(id) {
                    tx.execute(
                        "UPDATE evidence SET position = ? WHERE rid = ?",
                        params![position as i64, erid],
                    )?;
                }
            }
            let next = touch(&tx, rid, version)?;
            tx.commit()?;
            inner.notify(FindingsEvent::Updated {
                id: finding,
                version: next,
            });
            Ok(())
        })
        .await
    }

    /// The bytes of `blob`, checked against its hash.
    pub async fn blob(&self, blob: BlobRef) -> FindingsResult<Option<Bytes>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let bytes: Option<Vec<u8>> = conn
                .query_row(
                    "SELECT bytes FROM findings_blobs WHERE hash = ?",
                    [blob.sha256.as_slice()],
                    |r| r.get(0),
                )
                .optional()?;
            match bytes {
                Some(b) if BlobRef::of(&b) != blob => Err(corrupt("a blob fails its hash")),
                other => Ok(other.map(Bytes::from)),
            }
        })
        .await
    }

    /// Findings that may duplicate `probe`: with hosts, those sharing a
    /// host and a CWE, or a host and a similar normalised title; without
    /// hosts, those with a similar title. Strongest (then newest) first, at most
    /// [`MAX_DUPLICATE_HINTS`].
    pub async fn duplicates(&self, probe: DuplicateProbe) -> FindingsResult<Vec<DuplicateHint>> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            duplicates(&conn, &probe)
        })
        .await
    }
}

/// Which findings [`FindingsStore::bundle`] takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selection {
    /// Every finding.
    All,
    /// Those matching the query's filters (its sort and page are ignored).
    Matching(FindingsQuery),
    /// These findings (unknown ids are skipped).
    Ids(Vec<FindingId>),
}

/// What [`FindingsStore::import`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportOutcome {
    /// Findings added.
    pub imported: usize,
    /// Of those, findings whose `F-n` was taken here and got the next
    /// free number instead.
    pub renumbered: usize,
}

/// What [`FindingsStore::merge_evidence`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MergeOutcome {
    /// Evidence items copied into the target.
    pub copied: usize,
    /// Items left out because the target already holds the same one.
    pub skipped: usize,
    /// The target's version after the merge.
    pub version: u64,
}

impl FindingsStore {
    /// The selected findings with `statuses` (empty: any), by `F-n`, with
    /// their evidence and, if `with_blobs`, the bytes it references (read
    /// in one go, so the bundle is consistent). For export (V5).
    pub async fn bundle(
        &self,
        selection: Selection,
        statuses: Vec<Status>,
        with_blobs: bool,
    ) -> FindingsResult<Bundle> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let conn = lock(&inner.conn);
            let ids: Vec<String> = match &selection {
                Selection::Ids(ids) => ids.iter().map(ToString::to_string).collect(),
                Selection::All | Selection::Matching(_) => {
                    let (filter, values) = match &selection {
                        Selection::Matching(q) => where_clause(q),
                        _ => (String::new(), Vec::new()),
                    };
                    let mut stmt = conn.prepare(&format!(
                        "SELECT f.id FROM findings f{filter} ORDER BY f.seq"
                    ))?;
                    let rows = stmt.query_map(params_from_iter(values), |r| r.get(0))?;
                    rows.collect::<Result<_, _>>()?
                }
            };
            let mut findings = Vec::new();
            let mut blobs = BTreeMap::new();
            for id in ids {
                let Some(finding) = load_finding(&conn, "id = ?", Value::Text(id))? else {
                    continue;
                };
                if !statuses.is_empty() && !statuses.contains(&finding.draft.status) {
                    continue;
                }
                if findings.len() >= MAX_FINDINGS {
                    return Err(ValidationError::TooMany {
                        what: "findings to export",
                        count: findings.len() + 1,
                        max: MAX_FINDINGS,
                    }
                    .into());
                }
                let evidence = evidence_of(&conn, &finding)?;
                if with_blobs {
                    for r in evidence.iter().flat_map(|e| e.kind.blobs()) {
                        if let std::collections::btree_map::Entry::Vacant(slot) =
                            blobs.entry(r.sha256)
                        {
                            slot.insert(blob_bytes(&conn, r)?);
                        }
                    }
                }
                findings.push(BundledFinding { finding, evidence });
            }
            findings.sort_by_key(|b| b.finding.seq);
            Ok(Bundle {
                exported_at: now_trunc(),
                findings,
                blobs,
            })
        })
        .await
    }

    /// Adds every finding of `bundle` (a validated `hexe.findings/v1`
    /// document, [`super::json::from_json`]) as it is: ids, timestamps,
    /// versions and evidence are kept, so an export imported into an empty
    /// project reads back equal. All or nothing, in one transaction:
    ///
    /// - a finding or evidence id this project already has refuses the
    ///   whole import ([`FindingsError::ImportCollision`]): importing the
    ///   same file twice must not make copies, and an id names one finding
    ///   everywhere (Coven relies on it);
    /// - an `F-n` already taken here, or above [`MAX_KEPT_SEQ`], gives the
    ///   finding the next free number (counted in
    ///   [`ImportOutcome::renumbered`]);
    /// - evidence whose bytes are not in the file is refused
    ///   ([`FindingsError::ImportWithoutBytes`]).
    pub async fn import(&self, bundle: Bundle) -> FindingsResult<ImportOutcome> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let mut conn = lock(&inner.conn);
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let exists = |sql: &str, key: Value| -> FindingsResult<bool> {
                Ok(tx.query_row(sql, [key], |_| Ok(())).optional()?.is_some())
            };
            for b in &bundle.findings {
                let label = b.finding.label();
                if exists(
                    "SELECT 1 FROM findings WHERE id = ?",
                    Value::Text(b.finding.id.to_string()),
                )? {
                    return Err(FindingsError::ImportCollision {
                        label,
                        what: "finding id",
                    });
                }
                if b.evidence.len() > MAX_EVIDENCE_PER_FINDING {
                    return Err(FindingsError::TooMuchEvidence);
                }
                b.finding.draft.validate()?;
                for e in &b.evidence {
                    if exists(
                        "SELECT 1 FROM evidence WHERE id = ?",
                        Value::Text(e.id.to_string()),
                    )? {
                        return Err(FindingsError::ImportCollision {
                            label,
                            what: "evidence id",
                        });
                    }
                    if e.kind
                        .blobs()
                        .iter()
                        .any(|r| !bundle.blobs.contains_key(&r.sha256))
                    {
                        return Err(FindingsError::ImportWithoutBytes { label });
                    }
                    e.validate_meta()?;
                }
            }
            let mut renumbered = 0;
            let mut events = Vec::with_capacity(bundle.findings.len());
            for b in &bundle.findings {
                let f = &b.finding;
                let taken = exists(
                    "SELECT 1 FROM findings WHERE seq = ?",
                    Value::Integer(i64::from(f.seq)),
                )?;
                // A number this high would push the counter (which every
                // new finding draws from) to the end of its range: renumber
                // it like a taken one.
                let seq = if taken || f.seq > MAX_KEPT_SEQ {
                    renumbered += 1;
                    let next: i64 = tx.query_row(
                        "INSERT INTO counters (name, value) VALUES ('seq', 1)
                         ON CONFLICT(name) DO UPDATE SET value = value + 1 RETURNING value",
                        [],
                        |r| r.get(0),
                    )?;
                    u32::try_from(next).map_err(|_| corrupt("finding counter out of range"))?
                } else {
                    f.seq
                };
                // The counter never hands out an imported number later.
                tx.execute(
                    "INSERT INTO counters (name, value) VALUES ('seq', ?1)
                     ON CONFLICT(name) DO UPDATE SET value = max(value, ?1)",
                    [i64::from(seq)],
                )?;
                tx.execute(
                    "INSERT INTO findings (id, seq, title, title_norm, status, severity, cvss,
                         cvss_score, host, author, created_us, updated_us, version, body,
                         note)
                     VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    params![
                        f.id.to_string(),
                        seq,
                        f.draft.title,
                        normalise_title(&f.draft.title),
                        f.draft.status.as_str(),
                        f.draft.severity.rank(),
                        f.draft.cvss.as_ref().map(Cvss4::vector),
                        f.draft.cvss.as_ref().map(Cvss4::score_tenths),
                        f.draft.assets.first().map(|a| a.host.as_str()),
                        f.draft.author,
                        to_micros(f.created_at),
                        to_micros(f.updated_at),
                        to_i64(f.version),
                        body_json(&f.draft)?,
                        f.draft.note,
                    ],
                )?;
                let rid = tx.last_insert_rowid();
                write_lookups(&tx, rid, &f.draft, false)?;
                for (position, e) in b.evidence.iter().enumerate() {
                    let bytes = e
                        .kind
                        .blobs()
                        .into_iter()
                        .filter_map(|r| bundle.blobs.get(&r.sha256).map(|b| (r, b.clone())))
                        .collect();
                    insert_evidence(&tx, rid, position as i64, e, bytes)?;
                }
                events.push(FindingsEvent::Created { id: f.id, seq });
            }
            tx.commit()?;
            let imported = events.len();
            for e in events {
                inner.notify(e);
            }
            tracing::info!(imported, renumbered, "findings imported");
            Ok(ImportOutcome {
                imported,
                renumbered,
            })
        })
        .await
    }

    /// Copies every evidence item of `from` to the end of `into`'s list
    /// (new evidence ids, the same pinned bytes, highlights and captions);
    /// items `into` already holds are skipped. `from` is left as it was:
    /// deleting it is the user's separate, confirmed step (V4). Nothing is
    /// copied when the result would exceed [`MAX_EVIDENCE_PER_FINDING`].
    pub async fn merge_evidence(
        &self,
        from: FindingId,
        into: FindingId,
    ) -> FindingsResult<MergeOutcome> {
        if from == into {
            return Err(FindingsError::SelfMerge);
        }
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let now = now_trunc();
            let mut conn = lock(&inner.conn);
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let (from_rid, _) = row_version(&tx, from)?;
            let (rid, version) = row_version(&tx, into)?;
            let theirs = evidence_rows(&tx, from_rid)?;
            let mine = evidence_rows(&tx, rid)?;
            let same = |a: &Evidence, b: &Evidence| a.kind == b.kind && a.caption == b.caption;
            let mut copy: Vec<Evidence> = Vec::new();
            let mut skipped = 0;
            for e in theirs {
                if mine.iter().chain(copy.iter()).any(|m| same(m, &e)) {
                    skipped += 1;
                } else {
                    copy.push(e);
                }
            }
            if mine.len() + copy.len() > MAX_EVIDENCE_PER_FINDING {
                return Err(FindingsError::TooMuchEvidence);
            }
            if copy.is_empty() {
                return Ok(MergeOutcome {
                    copied: 0,
                    skipped,
                    version,
                });
            }
            let last: Option<i64> = tx.query_row(
                "SELECT max(position) FROM evidence WHERE finding = ?",
                [rid],
                |r| r.get(0),
            )?;
            let mut position = last.map_or(0, |p| p.saturating_add(1));
            let copied = copy.len();
            for mut e in copy {
                e.id = EvidenceId::generate()?;
                e.finding = into;
                e.created_at = now;
                // The bytes are stored already (`from` holds them): only
                // their reference counts go up.
                insert_evidence(&tx, rid, position, &e, Vec::new())?;
                let erid = tx.last_insert_rowid();
                for r in e.kind.blobs() {
                    let hash = r.sha256.as_slice();
                    let bumped = tx.execute(
                        "UPDATE findings_blobs SET refcount = refcount + 1 WHERE hash = ?",
                        [hash],
                    )?;
                    if bumped == 0 {
                        return Err(corrupt("evidence names a missing blob"));
                    }
                    tx.execute(
                        "INSERT INTO evidence_blobs (evidence, hash) VALUES (?, ?)",
                        params![erid, hash],
                    )?;
                }
                position = position.saturating_add(1);
            }
            let next = touch(&tx, rid, version)?;
            tx.commit()?;
            inner.notify(FindingsEvent::Updated {
                id: into,
                version: next,
            });
            Ok(MergeOutcome {
                copied,
                skipped,
                version: next,
            })
        })
        .await
    }

    /// Remembers that `a` and `b` are not duplicates: neither is offered
    /// as the other's duplicate again ([`FindingsStore::duplicates`] with
    /// the other as [`DuplicateProbe::exclude`]). Kept until one of them
    /// is deleted.
    pub async fn dismiss_duplicate(&self, a: FindingId, b: FindingId) -> FindingsResult<()> {
        let inner = Arc::clone(&self.inner);
        run_blocking(move || {
            let mut conn = lock(&inner.conn);
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            row_version(&tx, a)?;
            row_version(&tx, b)?;
            let (a, b) = (a.to_string(), b.to_string());
            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
            tx.execute(
                "INSERT OR IGNORE INTO duplicate_dismissals (a, b) VALUES (?, ?)",
                params![lo, hi],
            )?;
            tx.commit()?;
            Ok(())
        })
        .await
    }
}

/// The evidence of `finding`, in its order.
fn evidence_of(conn: &Connection, finding: &Finding) -> FindingsResult<Vec<Evidence>> {
    let mut stmt = conn.prepare(
        "SELECT e.body FROM evidence e JOIN findings f ON f.rid = e.finding
         WHERE f.id = ? ORDER BY e.position, e.rid",
    )?;
    let rows = stmt.query_map([finding.id.to_string()], |r| r.get::<_, String>(0))?;
    let mut out = Vec::new();
    for body in rows {
        out.push(decode_evidence(&body?)?);
    }
    Ok(out)
}

/// The evidence of finding row `rid`, in its order.
fn evidence_rows(conn: &Connection, rid: i64) -> FindingsResult<Vec<Evidence>> {
    let mut stmt =
        conn.prepare("SELECT body FROM evidence WHERE finding = ? ORDER BY position, rid")?;
    let rows = stmt.query_map([rid], |r| r.get::<_, String>(0))?;
    let mut out = Vec::new();
    for body in rows {
        out.push(decode_evidence(&body?)?);
    }
    Ok(out)
}

/// The bytes of a referenced blob, checked against its hash.
fn blob_bytes(conn: &Connection, r: BlobRef) -> FindingsResult<Bytes> {
    let bytes: Option<Vec<u8>> = conn
        .query_row(
            "SELECT bytes FROM findings_blobs WHERE hash = ?",
            [r.sha256.as_slice()],
            |row| row.get(0),
        )
        .optional()?;
    match bytes {
        Some(b) if BlobRef::of(&b) == r => Ok(Bytes::from(b)),
        Some(_) => Err(corrupt("a blob fails its hash")),
        None => Err(corrupt("evidence names a missing blob")),
    }
}

#[cfg(test)]
impl FindingsStore {
    /// Runs `f` on the connection (tests inspect the tables).
    pub(super) async fn with_conn<T, F>(&self, f: F) -> T
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> T + Send + 'static,
    {
        let inner = Arc::clone(&self.inner);
        let run = move || f(&lock(&inner.conn));
        match tokio::task::spawn_blocking(run).await {
            Ok(v) => v,
            Err(e) => std::panic::resume_unwind(e.into_panic()),
        }
    }
}

impl Inner {
    /// Broadcasts `event`. Callers send after `commit` but while they still
    /// hold the connection lock, so events arrive in commit order (a
    /// concurrent writer cannot slip its event in between); `send` never
    /// blocks.
    fn notify(&self, event: FindingsEvent) {
        // After the commit, before the event: whoever hears the event (or
        // reads the new generation) can read the change.
        self.generation.bump();
        // No subscriber is fine.
        let _ = self.events.send(event);
    }
}

/// Reads history row `row` in full (not the view cut) into an exchange to
/// pin; [`FindingsStore::add_evidence_from_history`] stores it.
pub async fn evidence_from_history(
    history: &HistoryStore,
    row: HistoryId,
    highlights: Vec<Highlight>,
    caption: Option<String>,
) -> FindingsResult<NewEvidence> {
    let record = history
        .get(row)
        .await?
        .ok_or(FindingsError::HistoryMissing(row))?;
    let s = &record.summary;
    Ok(NewEvidence {
        kind: NewEvidenceKind::Exchange {
            request: record.request.raw().clone(),
            response: record.response.as_ref().map(|r| r.raw().clone()),
            target: Target::new(s.scheme, s.host.clone(), s.port),
            source_history: Some(row),
            request_truncated: s.request_truncated,
            response_truncated: s.response_truncated,
            highlights,
        },
        caption,
    }
    // A message over the blob cap is pinned cut and marked, not refused
    // (QA-136).
    .capped())
}

/// Sort key of the status column: workflow order.
const STATUS_ORDER: &str = "CASE f.status WHEN 'draft' THEN 0 WHEN 'confirmed' THEN 1 \
     WHEN 'false_positive' THEN 2 WHEN 'fixed' THEN 3 WHEN 'retest' THEN 4 ELSE 5 END";

/// The JSON `body` of a finding row: the fields without columns.
#[derive(Serialize, Deserialize)]
struct Body {
    assets: Vec<Asset>,
    description: String,
    risk: String,
    remediation: String,
    references: Vec<Reference>,
    tags: BTreeSet<String>,
    origin: Option<Origin>,
}

fn body_json(d: &FindingDraft) -> FindingsResult<String> {
    serde_json::to_string(&Body {
        assets: d.assets.clone(),
        description: d.description.clone(),
        risk: d.risk.clone(),
        remediation: d.remediation.clone(),
        references: d.references.clone(),
        tags: d.tags.clone(),
        origin: d.origin.clone(),
    })
    .map_err(|e| {
        corrupt_owned(format!(
            "finding body does not encode: {}",
            e.classify_name()
        ))
    })
}

fn evidence_json(e: &Evidence) -> FindingsResult<String> {
    serde_json::to_string(e)
        .map_err(|e| corrupt_owned(format!("evidence does not encode: {}", e.classify_name())))
}

fn decode_evidence(body: &str) -> FindingsResult<Evidence> {
    serde_json::from_str(body).map_err(|e| {
        corrupt_owned(format!(
            "evidence row does not decode ({} at line {} column {})",
            e.classify_name(),
            e.line(),
            e.column()
        ))
    })
}

/// `serde_json::Error::classify` as a word (no content).
trait ClassifyName {
    fn classify_name(&self) -> &'static str;
}

impl ClassifyName for serde_json::Error {
    fn classify_name(&self) -> &'static str {
        match self.classify() {
            serde_json::error::Category::Io => "io error",
            serde_json::error::Category::Syntax => "syntax error",
            serde_json::error::Category::Data => "data error",
            serde_json::error::Category::Eof => "unexpected end",
        }
    }
}

/// Replaces (or with `replace == false`, writes) the lookup rows and the
/// FTS row of finding `rid`.
fn write_lookups(
    tx: &Transaction<'_>,
    rid: i64,
    d: &FindingDraft,
    replace: bool,
) -> FindingsResult<()> {
    if replace {
        tx.execute("DELETE FROM finding_hosts WHERE rid = ?", [rid])?;
        tx.execute("DELETE FROM finding_tags WHERE rid = ?", [rid])?;
        tx.execute("DELETE FROM finding_cwes WHERE rid = ?", [rid])?;
        tx.execute("DELETE FROM findings_fts WHERE rowid = ?", [rid])?;
    }
    // For a new finding too: a hexe before v4 with the project still open
    // deletes findings without knowing this index, and their row ids are
    // used again.
    tx.execute("DELETE FROM findings_note_fts WHERE rowid = ?", [rid])?;
    for a in &d.assets {
        tx.execute(
            "INSERT OR IGNORE INTO finding_hosts (rid, host) VALUES (?, ?)",
            params![rid, a.host],
        )?;
    }
    for t in &d.tags {
        tx.execute(
            "INSERT OR IGNORE INTO finding_tags (rid, tag) VALUES (?, ?)",
            params![rid, t],
        )?;
    }
    for c in d.cwes() {
        tx.execute(
            "INSERT OR IGNORE INTO finding_cwes (rid, cwe) VALUES (?, ?)",
            params![rid, c],
        )?;
    }
    let tags = d.tags.iter().cloned().collect::<Vec<_>>().join("\n");
    tx.execute(
        "INSERT INTO findings_fts (rowid, title, description, tags) VALUES (?, ?, ?, ?)",
        params![rid, d.title, d.description, tags],
    )?;
    if !d.note.is_empty() {
        tx.execute(
            "INSERT INTO findings_note_fts (rowid, note) VALUES (?, ?)",
            params![rid, d.note],
        )?;
    }
    Ok(())
}

fn insert_evidence(
    tx: &Transaction<'_>,
    finding_rid: i64,
    position: i64,
    ev: &Evidence,
    blobs: Vec<(BlobRef, Bytes)>,
) -> FindingsResult<()> {
    tx.execute(
        "INSERT INTO evidence (id, finding, position, kind, created_us, body)
         VALUES (?, ?, ?, ?, ?, ?)",
        params![
            ev.id.to_string(),
            finding_rid,
            position,
            ev.kind.tag(),
            to_micros(ev.created_at),
            evidence_json(ev)?,
        ],
    )?;
    let erid = tx.last_insert_rowid();
    for (blob, bytes) in blobs {
        let hash = blob.sha256.as_slice();
        let bumped = tx.execute(
            "UPDATE findings_blobs SET refcount = refcount + 1 WHERE hash = ?",
            [hash],
        )?;
        if bumped == 0 {
            tx.execute(
                "INSERT INTO findings_blobs (hash, len, bytes, refcount) VALUES (?, ?, ?, 1)",
                params![hash, to_i64(blob.len), bytes.as_ref()],
            )?;
        }
        tx.execute(
            "INSERT INTO evidence_blobs (evidence, hash) VALUES (?, ?)",
            params![erid, hash],
        )?;
    }
    Ok(())
}

/// Drops one reference to blob `hash`; deletes it at zero.
fn release_blob(tx: &Transaction<'_>, hash: &[u8]) -> FindingsResult<()> {
    tx.execute(
        "UPDATE findings_blobs SET refcount = refcount - 1 WHERE hash = ?",
        [hash],
    )?;
    tx.execute(
        "DELETE FROM findings_blobs WHERE hash = ? AND refcount <= 0",
        [hash],
    )?;
    Ok(())
}

/// The rowid and version of finding `id`.
fn row_version(tx: &Transaction<'_>, id: FindingId) -> FindingsResult<(i64, u64)> {
    let row: Option<(i64, i64)> = tx
        .query_row(
            "SELECT rid, version FROM findings WHERE id = ?",
            [id.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let (rid, version) = row.ok_or(FindingsError::NotFound(id))?;
    Ok((rid, u64::try_from(version).unwrap_or(0)))
}

/// Bumps finding `rid` to the next version and stamps it; returns it.
fn touch(tx: &Transaction<'_>, rid: i64, version: u64) -> FindingsResult<u64> {
    let next = version.saturating_add(1);
    tx.execute(
        "UPDATE findings SET version = ?, updated_us = ? WHERE rid = ?",
        params![to_i64(next), to_micros(now_trunc()), rid],
    )?;
    Ok(next)
}

fn load_finding(conn: &Connection, filter: &str, key: Value) -> FindingsResult<Option<Finding>> {
    type Row = (
        i64,
        String,
        i64,
        String,
        String,
        i64,
        Option<String>,
        String,
        i64,
        i64,
        i64,
        String,
        String,
    );
    let row: Option<Row> = conn
        .query_row(
            &format!(
                "SELECT rid, id, seq, title, status, severity, cvss, author, created_us,
                    updated_us, version, body, note FROM findings WHERE {filter}"
            ),
            [key],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                    r.get(10)?,
                    r.get(11)?,
                    r.get(12)?,
                ))
            },
        )
        .optional()?;
    let Some((
        rid,
        id,
        seq,
        title,
        status,
        severity,
        cvss,
        author,
        created,
        updated,
        version,
        body,
        note,
    )) = row
    else {
        return Ok(None);
    };
    let body: Body = serde_json::from_str(&body).map_err(|e| {
        corrupt_owned(format!(
            "finding row does not decode ({})",
            e.classify_name()
        ))
    })?;
    let cvss = cvss
        .map(|v| Cvss4::parse(&v))
        .transpose()
        .map_err(|_| corrupt("a stored CVSS vector no longer validates"))?;
    let evidence = {
        let mut stmt =
            conn.prepare("SELECT id FROM evidence WHERE finding = ? ORDER BY position, rid")?;
        let rows = stmt.query_map([rid], |r| r.get::<_, String>(0))?;
        let mut ids = Vec::new();
        for id in rows {
            ids.push(id?.parse().map_err(|_| corrupt("evidence id"))?);
        }
        ids
    };
    Ok(Some(Finding {
        id: id.parse().map_err(|_| corrupt("finding id"))?,
        seq: u32::try_from(seq).map_err(|_| corrupt("finding number"))?,
        draft: FindingDraft {
            title,
            status: Status::from_tag(&status).ok_or_else(|| corrupt("status"))?,
            severity: Severity::from_rank(severity).ok_or_else(|| corrupt("severity"))?,
            cvss,
            assets: body.assets,
            description: body.description,
            note,
            risk: body.risk,
            remediation: body.remediation,
            references: body.references,
            tags: body.tags,
            author,
            origin: body.origin,
        },
        evidence,
        created_at: from_micros(created),
        updated_at: from_micros(updated),
        version: u64::try_from(version).unwrap_or(0),
    }))
}

/// A list row; `None` (logged) if it does not decode.
fn summary_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Option<FindingSummary>> {
    let id: String = r.get(0)?;
    let seq: i64 = r.get(1)?;
    let status: String = r.get(3)?;
    let severity: i64 = r.get(4)?;
    let cvss: Option<i64> = r.get(5)?;
    let tags: String = r.get(11)?;
    let count: i64 = r.get(10)?;
    let version: i64 = r.get(9)?;
    let exchanges: i64 = r.get(12)?;
    let parsed = (
        id.parse::<FindingId>().ok(),
        u32::try_from(seq).ok(),
        Status::from_tag(&status),
        Severity::from_rank(severity),
        serde_json::from_str::<Vec<String>>(&tags).ok(),
    );
    let (Some(id), Some(seq), Some(status), Some(severity), Some(tags)) = parsed else {
        tracing::warn!("skipping undecodable finding row");
        return Ok(None);
    };
    Ok(Some(FindingSummary {
        id,
        seq,
        title: r.get(2)?,
        status,
        severity,
        cvss_tenths: cvss.and_then(|c| u8::try_from(c).ok()),
        host: r.get(6)?,
        tags,
        evidence_count: u32::try_from(count).unwrap_or(u32::MAX),
        exchange_count: u32::try_from(exchanges).unwrap_or(u32::MAX),
        created_at: from_micros(r.get(7)?),
        updated_at: from_micros(r.get(8)?),
        version: u64::try_from(version).unwrap_or(0),
    }))
}

/// ` WHERE …` (or nothing) and its parameters.
fn where_clause(q: &FindingsQuery) -> (String, Vec<Value>) {
    let mut clauses = Vec::new();
    let mut values = Vec::new();
    let placeholders = |n: usize| vec!["?"; n].join(", ");
    if !q.severities.is_empty() {
        clauses.push(format!(
            "f.severity IN ({})",
            placeholders(q.severities.len())
        ));
        values.extend(
            q.severities
                .iter()
                .map(|s| Value::Integer(i64::from(s.rank()))),
        );
    }
    if !q.statuses.is_empty() {
        clauses.push(format!("f.status IN ({})", placeholders(q.statuses.len())));
        values.extend(
            q.statuses
                .iter()
                .map(|s| Value::Text(s.as_str().to_owned())),
        );
    }
    if !q.hidden.is_empty() {
        clauses.push(format!(
            "f.status NOT IN ({})",
            placeholders(q.hidden.len())
        ));
        values.extend(q.hidden.iter().map(|s| Value::Text(s.as_str().to_owned())));
    }
    if let Some(host) = q.host.as_deref().map(str::trim).filter(|h| !h.is_empty()) {
        clauses.push("f.rid IN (SELECT rid FROM finding_hosts WHERE instr(host, ?) > 0)".into());
        values.push(Value::Text(host.to_ascii_lowercase()));
    }
    if let Some(tag) = q.tag.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        clauses.push("f.rid IN (SELECT rid FROM finding_tags WHERE tag = ?)".into());
        values.push(Value::Text(tag.to_owned()));
    }
    if let Some(text) = q.text.as_deref().filter(|t| !t.trim().is_empty()) {
        if text.chars().count() >= 3 {
            // A quoted FTS5 string: trigram matches it as a substring.
            clauses.push(
                "f.rid IN (SELECT rowid FROM findings_fts WHERE findings_fts MATCH ? \
                 UNION ALL SELECT rowid FROM findings_note_fts WHERE findings_note_fts MATCH ?)"
                    .into(),
            );
            let needle = Value::Text(format!("\"{}\"", text.replace('"', "\"\"")));
            values.extend([needle.clone(), needle]);
        } else {
            // Too short for trigrams: scan the same columns.
            clauses.push(
                "f.rid IN (SELECT rowid FROM findings_fts WHERE instr(lower(title), ?) > 0 \
                 OR instr(lower(description), ?) > 0 OR instr(lower(tags), ?) > 0 \
                 UNION ALL SELECT rowid FROM findings_note_fts WHERE instr(lower(note), ?) > 0)"
                    .into(),
            );
            let needle = Value::Text(text.to_lowercase());
            values.extend([needle.clone(), needle.clone(), needle.clone(), needle]);
        }
    }
    let sql = if clauses.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", clauses.join(" AND "))
    };
    (sql, values)
}

fn duplicates(conn: &Connection, probe: &DuplicateProbe) -> FindingsResult<Vec<DuplicateHint>> {
    let threshold = if probe.threshold.is_finite() {
        probe.threshold.clamp(0.0, 1.0)
    } else {
        DEFAULT_TITLE_SIMILARITY
    };
    let title = normalise_title(&probe.title);
    let exclude = probe.exclude.map(|id| id.to_string());
    let hosts: BTreeSet<String> = probe
        .hosts
        .iter()
        .map(|h| h.trim().to_ascii_lowercase())
        .filter(|h| !h.is_empty())
        .collect();
    let cwes: BTreeSet<u32> = probe.cwes.iter().copied().collect();
    // Pairs the user dismissed never hint again (V4).
    let dismissed: BTreeSet<String> = match &exclude {
        Some(me) => {
            let mut stmt = conn.prepare(
                "SELECT CASE WHEN a = ?1 THEN b ELSE a END FROM duplicate_dismissals
                 WHERE a = ?1 OR b = ?1",
            )?;
            let rows = stmt.query_map([me], |r| r.get::<_, String>(0))?;
            rows.collect::<Result<_, _>>()?
        }
        None => BTreeSet::new(),
    };
    // (rid, id, seq, title, title_norm, shared host)
    type Candidate = (i64, String, i64, String, String, Option<String>);
    let candidates: Vec<Candidate> = if hosts.is_empty() {
        let mut stmt = conn.prepare("SELECT rid, id, seq, title, title_norm FROM findings")?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, None))
        })?;
        rows.collect::<Result<_, _>>()?
    } else {
        let sql = format!(
            "SELECT f.rid, f.id, f.seq, f.title, f.title_norm, min(h.host)
             FROM finding_hosts h JOIN findings f ON f.rid = h.rid
             WHERE h.host IN ({}) GROUP BY f.rid",
            vec!["?"; hosts.len()].join(", ")
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(hosts.iter()), |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        })?;
        rows.collect::<Result<_, _>>()?
    };
    // Findings sharing one of the probe's CWEs (smallest shared CWE), in
    // one query rather than one per candidate.
    let shared_cwe: BTreeMap<i64, u32> = if cwes.is_empty() || hosts.is_empty() {
        BTreeMap::new()
    } else {
        let sql = format!(
            "SELECT rid, min(cwe) FROM finding_cwes WHERE cwe IN ({}) GROUP BY rid",
            vec!["?"; cwes.len()].join(", ")
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(cwes.iter()), |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
        rows.collect::<Result<_, _>>()?
    };
    // The probe's bigrams are built once; a candidate's only when its
    // length can still reach the threshold (a scan of n titles is O(n),
    // and most titles are ruled out by length alone).
    let probe_grams = bigrams(&title);
    let mut hints = Vec::new();
    for (rid, id, seq, other_title, other_norm, host) in candidates {
        if exclude.as_deref() == Some(id.as_str()) || dismissed.contains(&id) {
            continue;
        }
        let mut reason = None;
        if let (Some(h), Some(&cwe)) = (&host, shared_cwe.get(&rid)) {
            reason = Some(DuplicateReason::SameCwe {
                host: h.clone(),
                cwe,
            });
        }
        if reason.is_none() && !title.is_empty() {
            let similarity = if other_norm == title {
                1.0
            } else {
                let their_len = other_norm.chars().count().saturating_sub(1);
                if dice_bound(probe_grams.len(), their_len) >= threshold {
                    dice(&probe_grams, &bigrams(&other_norm))
                } else {
                    0.0
                }
            };
            if similarity >= threshold && similarity > 0.0 {
                reason = Some(DuplicateReason::SimilarTitle {
                    host: host.clone(),
                    similarity,
                });
            }
        }
        if let Some(reason) = reason {
            let (Ok(id), Ok(seq)) = (id.parse::<FindingId>(), u32::try_from(seq)) else {
                continue;
            };
            hints.push(DuplicateHint {
                id,
                seq,
                title: other_title,
                reason,
            });
        }
    }
    let strength = |h: &DuplicateHint| match h.reason {
        DuplicateReason::SameCwe { .. } => 2.0,
        DuplicateReason::SimilarTitle { similarity, .. } => similarity,
    };
    // Equal strength: the newest first (re-creating from the same
    // exchange is the common case, and the latest copy is the one to
    // compare with, QA-131).
    hints.sort_by(|a, b| strength(b).total_cmp(&strength(a)).then(b.seq.cmp(&a.seq)));
    hints.truncate(MAX_DUPLICATE_HINTS);
    Ok(hints)
}

/// Pragmas of every connection.
fn configure(conn: &Connection, busy_timeout: Duration) -> FindingsResult<()> {
    conn.busy_timeout(busy_timeout)?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    Ok(())
}

/// Checks ownership and brings the schema up to date in one transaction.
///
/// F5 (dual-mode). When the file is the one engagement DB (already stamped
/// `"hxhi"` — history opens and stamps it first), the findings tables are
/// added alongside the traffic tables and this subsystem's schema version is
/// kept in a shared `subsystem_schema(name, version)` table (history keeps
/// `PRAGMA user_version`). Otherwise the file is a standalone findings DB — a
/// fresh file or a tolerated pre-F5 `"hxfi"` file opened directly — and the
/// classic `PRAGMA user_version` scheme (stamped `"hxfi"`) is used, so a
/// standalone file still opens and migrates exactly as before convergence.
fn migrate(conn: &mut Connection, path: &Path) -> FindingsResult<()> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let app: i32 = tx.pragma_query_value(None, "application_id", |r| r.get(0))?;
    let known = MIGRATIONS.len() as i64;
    let foreign = || FindingsError::Foreign {
        path: path.to_path_buf(),
    };
    let newer = |found: i64| FindingsError::Newer {
        path: path.to_path_buf(),
        found,
        known,
    };
    if app != 0 && app != APPLICATION_ID && app != LEGACY_APPLICATION_ID {
        return Err(foreign());
    }
    if app == APPLICATION_ID {
        // Shared engagement DB: per-subsystem version; leave `"hxhi"` stamped.
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS subsystem_schema (
                name    TEXT    PRIMARY KEY,
                version INTEGER NOT NULL
            );",
        )?;
        let version: i64 = tx
            .query_row(
                "SELECT version FROM subsystem_schema WHERE name = ?",
                [SUBSYSTEM],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0);
        if version > known {
            return Err(newer(version));
        }
        let start = usize::try_from(version).unwrap_or(0);
        for (step, sql) in MIGRATIONS.iter().enumerate().skip(start) {
            tx.execute_batch(sql)?;
            tx.execute(
                "INSERT INTO subsystem_schema (name, version) VALUES (?, ?)
                 ON CONFLICT(name) DO UPDATE SET version = excluded.version",
                params![SUBSYSTEM, step as i64 + 1],
            )?;
            tracing::info!(to = step + 1, "findings schema migrated");
        }
    } else {
        // Standalone findings DB (fresh or pre-F5 `"hxfi"`): classic scheme.
        let version: i64 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
        // An unstamped file is adopted only when empty.
        if app == 0 {
            let tables: i64 = tx.query_row(
                "SELECT count(*) FROM sqlite_schema WHERE type = 'table'",
                [],
                |r| r.get(0),
            )?;
            if tables > 0 || version != 0 {
                return Err(foreign());
            }
        }
        if version > known {
            return Err(newer(version));
        }
        let start = usize::try_from(version).unwrap_or(0);
        for (step, sql) in MIGRATIONS.iter().enumerate().skip(start) {
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", step as i64 + 1)?;
            tracing::info!(to = step + 1, "findings schema migrated");
        }
        tx.pragma_update(None, "application_id", LEGACY_APPLICATION_ID)?;
    }
    tx.commit()?;
    Ok(())
}

/// Outcome of [`FindingsStore::absorb_legacy`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LegacyAbsorb {
    /// True when a legacy file was copied in (the caller should retire it).
    pub absorbed: bool,
    /// Findings copied.
    pub findings: u64,
    /// Evidence items copied.
    pub evidence: u64,
}

/// Copies every findings table from the attached `legacy` schema into `main`
/// (F5). Ids and relationships are preserved (verbatim column copy); evidence
/// blob bytes are byte-exact. The legacy file must be a `"hxfi"` findings DB.
fn absorb_findings(conn: &mut Connection) -> FindingsResult<LegacyAbsorb> {
    let app: i32 = conn.query_row("PRAGMA legacy.application_id", [], |r| r.get(0))?;
    if app != LEGACY_APPLICATION_ID && app != APPLICATION_ID {
        // Not a findings database we recognise: leave it untouched.
        return Ok(LegacyAbsorb::default());
    }
    // A pre-F5 file names its blob table `blobs`; a standalone file written by
    // a post-F5 build names it `findings_blobs`. Accept either as the source.
    let legacy_blobs: i64 = conn.query_row(
        "SELECT count(*) FROM legacy.sqlite_schema WHERE type = 'table' AND name = 'blobs'",
        [],
        |r| r.get(0),
    )?;
    let blob_src = if legacy_blobs > 0 {
        "legacy.blobs"
    } else {
        "legacy.findings_blobs"
    };
    // A file from before v4 has no notes. A newer one never gets here with
    // columns we do not know: they would be lost, so it is refused.
    let version: i64 = conn.query_row("PRAGMA legacy.user_version", [], |r| r.get(0))?;
    let known = MIGRATIONS.len() as i64;
    if app == LEGACY_APPLICATION_ID && version > known {
        let path: String = conn.query_row(
            "SELECT file FROM pragma_database_list WHERE name = 'legacy'",
            [],
            |r| r.get(0),
        )?;
        return Err(FindingsError::Newer {
            path: PathBuf::from(path),
            found: version,
            known,
        });
    }
    let has_note = conn.query_row(
        "SELECT count(*) FROM pragma_table_info('findings', 'legacy') WHERE name = 'note'",
        [],
        |r| r.get::<_, i64>(0),
    )? > 0;
    let note = if has_note { "note" } else { "''" };
    const COLUMNS: &str = "rid, id, seq, title, title_norm, status, severity, cvss, cvss_score, \
                           host, author, created_us, updated_us, version, body";
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    // Parents before children (foreign_keys = ON). Both schemas carry a
    // `findings` table, so every name is qualified. The lone renamed table is
    // `blobs` → `findings_blobs`; the FTS index needs its implicit rowid.
    tx.execute_batch(&format!(
        "INSERT INTO main.counters            SELECT * FROM legacy.counters;
         INSERT INTO main.findings ({COLUMNS}, note)
             SELECT {COLUMNS}, {note} FROM legacy.findings;
         INSERT INTO main.finding_hosts       SELECT * FROM legacy.finding_hosts;
         INSERT INTO main.finding_tags        SELECT * FROM legacy.finding_tags;
         INSERT INTO main.finding_cwes        SELECT * FROM legacy.finding_cwes;
         INSERT INTO main.evidence            SELECT * FROM legacy.evidence;
         INSERT INTO main.findings_blobs      SELECT * FROM {blob_src};
         INSERT INTO main.evidence_blobs      SELECT * FROM legacy.evidence_blobs;
         INSERT INTO main.findings_fts (rowid, title, description, tags)
             SELECT rowid, title, description, tags FROM legacy.findings_fts;
         INSERT INTO main.findings_note_fts (rowid, note)
             SELECT rid, note FROM main.findings WHERE note <> '';
         INSERT INTO main.duplicate_dismissals SELECT * FROM legacy.duplicate_dismissals;"
    ))?;
    let findings: i64 = tx.query_row("SELECT count(*) FROM main.findings", [], |r| r.get(0))?;
    let evidence: i64 = tx.query_row("SELECT count(*) FROM main.evidence", [], |r| r.get(0))?;
    tx.commit()?;
    Ok(LegacyAbsorb {
        absorbed: true,
        findings: findings.max(0) as u64,
        evidence: evidence.max(0) as u64,
    })
}

/// Creates `path` empty with mode 0600 if missing and tightens an existing
/// file to 0600 (it holds captured traffic). A symlink is refused.
fn ensure_private_file(path: &Path) -> io::Result<()> {
    // Its `-wal` and `-shm` too: SQLite writes through a link there.
    if crate::project::fsutil::irregular_database_file(path).is_some() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let file = opts.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = file.metadata()?.permissions().mode() & 0o777;
        if mode != 0o600 {
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
    }
    drop(file);
    Ok(())
}

fn corrupt(what: &str) -> FindingsError {
    FindingsError::Corrupt(what.to_owned())
}

fn corrupt_owned(what: String) -> FindingsError {
    FindingsError::Corrupt(what)
}

fn to_i64(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// Now, cut to whole microseconds (what the database keeps), so a value
/// returned from a write equals the one read back.
fn now_trunc() -> SystemTime {
    from_micros(to_micros(SystemTime::now()))
}

/// Microseconds since the Unix epoch (negative before it, saturating).
fn to_micros(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_micros()).unwrap_or(i64::MAX),
        Err(e) => i64::try_from(e.duration().as_micros()).map_or(i64::MIN, |m| -m),
    }
}

/// Inverse of [`to_micros`].
fn from_micros(us: i64) -> SystemTime {
    let d = Duration::from_micros(us.unsigned_abs());
    if us >= 0 {
        UNIX_EPOCH.checked_add(d).unwrap_or(UNIX_EPOCH)
    } else {
        UNIX_EPOCH.checked_sub(d).unwrap_or(UNIX_EPOCH)
    }
}

/// Runs `f` on the blocking pool.
async fn run_blocking<T, F>(f: F) -> FindingsResult<T>
where
    T: Send + 'static,
    F: FnOnce() -> FindingsResult<T> + Send + 'static,
{
    let handle =
        tokio::runtime::Handle::try_current().map_err(|e| FindingsError::Worker(e.to_string()))?;
    handle
        .spawn_blocking(f)
        .await
        .map_err(|e| FindingsError::Worker(e.to_string()))?
}

/// Locks a mutex; poisoning only means a closure panicked mid-operation
/// (its transaction rolled back on drop), so the data is consistent.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}
