//! The Tier-3 **exploration store** — goals, intents, facts, coverage and an
//! append-only activity log (roadmap §1 item 3).
//!
//! This is genuinely new durable **planning** memory, distinct from the AP6
//! conversational memory ([`super::super::memory`]): it is not derivable from
//! traffic, so it does not violate "the graph is a view" (D0.2). Evidence and
//! activity reference the transaction store **by id**
//! ([`crate::matcher::TransactionId`]) — never inline bytes (retrieval, not
//! ingestion). A finding keeps its identity in `hxfi`; an exploration
//! finding-reference only points at the finding id.
//!
//! # Persistence (roadmap D-T3.5, the F5 pattern)
//!
//! The store is **DB-backed in the one engagement DB** (the traffic store,
//! `PRAGMA application_id = "hxhi"`). [`ExplorationStore::open`] opens its own
//! connection on that shared file (WAL, 0600), adds the `exploration_*` tables
//! alongside history/findings/assets, and keeps its schema version in the shared
//! `subsystem_schema(name, version)` table (history keeps `PRAGMA
//! user_version`) — so a pre-existing file still opens and the three subsystems
//! migrate independently. A run is therefore **resumable after a restart**:
//! reopening the engagement DB restores every goal/intent/fact/coverage/activity
//! row verbatim, and the shared id counter persists, so new records never
//! collide with a restored one. A claim that outlived the process is reclaimed
//! by the ordinary TTL sweep ([`ExplorationStore::sweep_stale_claims`]), since a
//! dead worker's heartbeat predates the restart.
//!
//! [`ExplorationStore::new`] opens a private **in-memory** SQLite database
//! (same SQL, no file), used by the quality gates and the unit tests — the
//! in-memory backend the creds layer keeps for tests. The whole store still
//! round-trips through [`ExplorationStore::to_json`] /
//! [`ExplorationStore::from_json`] (bodies and hard caps preserved), and nothing
//! here panics on a hostile or corrupt row.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::findings::Severity;
use crate::matcher::TransactionId;

use super::now_ms;

/// Most goals a single run holds.
pub const MAX_GOALS: usize = 256;
/// Most intents a single run holds (the planner is debounced, but a long run
/// accumulates; oldest terminal intents drop first).
pub const MAX_INTENTS: usize = 4096;
/// Most facts a single run holds.
pub const MAX_FACTS: usize = 8192;
/// Most activity-log rows kept (append-only ring).
pub const MAX_ACTIVITY: usize = 8192;
/// Most coverage markers kept.
pub const MAX_COVERAGE: usize = 8192;
/// Most evidence references on one fact (bounded, like a [`crate::matcher::HitRecord`]).
pub const MAX_EVIDENCE: usize = 64;
/// Longest free-text field stored (goal/intent/fact text).
pub const MAX_TEXT: usize = 4 * 1024;
/// Longest short label (coverage key, kind label).
pub const MAX_LABEL: usize = 512;
/// Default worker claim time-to-live, in milliseconds: an intent claimed longer
/// than this without a heartbeat is swept back to [`IntentStatus::Pending`].
pub const DEFAULT_CLAIM_TTL_MS: u64 = 5 * 60 * 1000;

/// `PRAGMA application_id` of the one engagement DB (`"hxhi"`, the traffic
/// store, F5 convergence) the exploration tables live in. Stamped on a fresh
/// file and on the in-memory database.
const APPLICATION_ID: i32 = 0x6878_6869;
/// Name of this subsystem's row in the shared `subsystem_schema` table.
const SUBSYSTEM: &str = "exploration";

/// Schema migrations; index `n` upgrades version `n` → `n + 1`. All names are
/// `exploration_*`-prefixed so they never collide with the history, findings or
/// assets tables that share the engagement DB (F5).
const MIGRATIONS: &[&str] = &[
    // v1
    "CREATE TABLE exploration_seq (
        name  TEXT    PRIMARY KEY,
        value INTEGER NOT NULL
    );
    INSERT INTO exploration_seq (name, value) VALUES ('next_id', 1);
    CREATE TABLE exploration_goals (
        id              INTEGER PRIMARY KEY,
        created_unix_ms INTEGER NOT NULL,
        text            TEXT    NOT NULL,
        kind            TEXT    NOT NULL,
        target_count    INTEGER NOT NULL,
        status          TEXT    NOT NULL
    );
    CREATE TABLE exploration_intents (
        id                 INTEGER PRIMARY KEY,
        created_unix_ms    INTEGER NOT NULL,
        goal_id            INTEGER,
        text               TEXT    NOT NULL,
        status             TEXT    NOT NULL,
        claimed_by         INTEGER,
        claim_heartbeat_ms INTEGER,
        result             TEXT
    );
    CREATE INDEX exploration_intents_status ON exploration_intents(status);
    CREATE TABLE exploration_facts (
        id              INTEGER PRIMARY KEY,
        created_unix_ms INTEGER NOT NULL,
        intent_id       INTEGER,
        text            TEXT    NOT NULL,
        source          TEXT    NOT NULL,
        confidence      TEXT    NOT NULL,
        provenance      TEXT    NOT NULL,
        finding_ref     INTEGER
    );
    CREATE TABLE exploration_fact_evidence (
        fact_id INTEGER NOT NULL REFERENCES exploration_facts(id) ON DELETE CASCADE,
        pos     INTEGER NOT NULL,
        txn     INTEGER NOT NULL,
        PRIMARY KEY (fact_id, pos)
    ) WITHOUT ROWID;
    CREATE TABLE exploration_activity (
        id              INTEGER PRIMARY KEY,
        created_unix_ms INTEGER NOT NULL,
        kind            TEXT    NOT NULL,
        summary         TEXT    NOT NULL
    );
    CREATE TABLE exploration_activity_txns (
        activity_id INTEGER NOT NULL REFERENCES exploration_activity(id) ON DELETE CASCADE,
        pos         INTEGER NOT NULL,
        txn         INTEGER NOT NULL,
        PRIMARY KEY (activity_id, pos)
    ) WITHOUT ROWID;
    CREATE INDEX exploration_activity_txns_txn ON exploration_activity_txns(txn);
    CREATE TABLE exploration_coverage (
        seq                INTEGER PRIMARY KEY,
        key                TEXT    NOT NULL UNIQUE,
        first_seen_unix_ms INTEGER NOT NULL,
        hits               INTEGER NOT NULL
    );",
    // v2 (QA-3094): the severity a worker gave a reported finding
    "ALTER TABLE exploration_facts ADD COLUMN severity TEXT;",
    // v3 (QA-3078): who set a goal. Goals from before count as a model's.
    "ALTER TABLE exploration_goals ADD COLUMN set_by TEXT NOT NULL DEFAULT 'model';",
];

/// Why an exploration-store operation failed. Only [`ExplorationStore::open`]
/// is fallible; the sync accessors never surface an error (a corrupt row is
/// skipped, never a panic).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ExplorationStoreError {
    /// The database file could not be opened or created.
    #[error("cannot open exploration store {}: {source}", path.display())]
    Open {
        /// The file.
        path: PathBuf,
        /// Why.
        source: rusqlite::Error,
    },
    /// A filesystem error tightening or creating the file.
    #[error("exploration store i/o on {}: {source}", path.display())]
    Io {
        /// The file.
        path: PathBuf,
        /// Why.
        source: io::Error,
    },
    /// A newer HEXE wrote the exploration tables; this build cannot read them.
    #[error("{} was written by a newer HEXE; this version cannot read its Tier 3 data", path.display())]
    Newer {
        /// The file.
        path: PathBuf,
    },
    /// The file is not a hexe engagement DB (wrong `application_id`).
    #[error("{} is not a hexe engagement database for the exploration store", path.display())]
    Foreign {
        /// The file.
        path: PathBuf,
    },
    /// A SQLite error during migration or a write.
    #[error("exploration store database error: {0}")]
    Database(#[from] rusqlite::Error),
}

/// Result alias for exploration-store operations.
pub type ExplorationResult<T> = Result<T, ExplorationStoreError>;

/// Where a [`Fact`] came from. Server-attached from the writing role, never the
/// model's say-so.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FactSource {
    /// Directly observed in a recorded request/response the worker sent.
    Observation,
    /// The worker's inference drawn from observations (weaker than a raw
    /// observation; cannot alone verify provenance).
    Inference,
    /// Output of an external tool run (nmap/ffuf/nxc), ingested into assets.
    ToolOutput,
    /// Entered or confirmed by the operator.
    Operator,
}

impl FactSource {
    /// The stable lowercase tag used in the activity view, logs and the DB.
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Observation => "observation",
            Self::Inference => "inference",
            Self::ToolOutput => "tool_output",
            Self::Operator => "operator",
        }
    }

    /// Parses a stored [`Self::tag`]; an unknown tag is `None` (a corrupt row is
    /// skipped, never panicked on).
    fn from_tag(tag: &str) -> Option<Self> {
        match tag {
            "observation" => Some(Self::Observation),
            "inference" => Some(Self::Inference),
            "tool_output" => Some(Self::ToolOutput),
            "operator" => Some(Self::Operator),
            _ => None,
        }
    }

    /// Whether a fact from this source can, on its own, carry *verifiable*
    /// provenance. An inference references no single transaction of its own, so
    /// it never verifies by itself.
    pub const fn can_verify(self) -> bool {
        matches!(self, Self::Observation | Self::ToolOutput | Self::Operator)
    }
}

/// How sure the writer is of a [`Fact`] (mirrors the matcher confidence bands).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    /// A weak signal worth recording but not acting on alone.
    Low,
    /// A plausible result backed by at least one observation.
    Medium,
    /// A strong, evidence-bound result.
    High,
}

impl Confidence {
    /// The stable lowercase tag.
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    fn from_tag(tag: &str) -> Option<Self> {
        match tag {
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            _ => None,
        }
    }
}

/// Whether a fact's evidence matches recorded activity (server-attached by
/// [`super::gates::check_provenance`]). A model cannot set this.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provenance {
    /// Every evidence reference resolves to a recorded activity transaction.
    Verified,
    /// The evidence references no recorded activity (or the source cannot
    /// verify on its own): provisional, never proof.
    Unverified,
}

impl Provenance {
    /// The stable lowercase tag used in receipts, the activity view and the DB.
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Unverified => "unverified",
        }
    }

    fn from_tag(tag: &str) -> Option<Self> {
        match tag {
            "verified" => Some(Self::Verified),
            "unverified" => Some(Self::Unverified),
            _ => None,
        }
    }
}

/// Whether a goal is qualitative ("find an IDOR") or quantitative ("find at
/// least N users' records"); the quantitative kind drives the `unmet
/// quantitative` refusal in [`super::gates::prove_goal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalKind {
    /// Proven by one bound, verified, accepted finding.
    Qualitative,
    /// Proven only when at least [`Goal::target_count`] bound findings clear the
    /// bar.
    Quantitative,
}

impl GoalKind {
    const fn tag(self) -> &'static str {
        match self {
            Self::Qualitative => "qualitative",
            Self::Quantitative => "quantitative",
        }
    }

    fn from_tag(tag: &str) -> Option<Self> {
        match tag {
            "qualitative" => Some(Self::Qualitative),
            "quantitative" => Some(Self::Quantitative),
            _ => None,
        }
    }
}

/// The lifecycle of a [`Goal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalStatus {
    /// Still being explored.
    Open,
    /// Proven: the `prove_goal` gate accepted bound, verified evidence.
    Proven,
    /// The operator or the run marked it unreachable.
    Abandoned,
}

impl GoalStatus {
    const fn tag(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Proven => "proven",
            Self::Abandoned => "abandoned",
        }
    }

    fn from_tag(tag: &str) -> Option<Self> {
        match tag {
            "open" => Some(Self::Open),
            "proven" => Some(Self::Proven),
            "abandoned" => Some(Self::Abandoned),
            _ => None,
        }
    }
}

/// Who set a [`Goal`]. Only the operator's goals instruct a run (QA-3078).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GoalAuthor {
    /// The operator typed it, or confirmed a proposed one.
    Operator,
    /// A model proposed it; also the reading of a record that does not say.
    #[default]
    Model,
}

impl GoalAuthor {
    /// The stable tag.
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Operator => "operator",
            Self::Model => "model",
        }
    }

    /// Reads a stored tag; anything unknown is a model's.
    fn from_tag(tag: &str) -> Self {
        match tag {
            "operator" => Self::Operator,
            _ => Self::Model,
        }
    }
}

/// A verifiable objective for the run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Goal {
    /// Stable id within the run.
    pub id: u64,
    /// When it was seeded (ms since epoch).
    pub created_unix_ms: u64,
    /// The objective, in the operator's / decomposer's words.
    pub text: String,
    /// Qualitative or quantitative.
    pub kind: GoalKind,
    /// For [`GoalKind::Quantitative`], how many bound findings prove it (≥ 1);
    /// ignored for qualitative goals.
    pub target_count: u32,
    /// Current status.
    pub status: GoalStatus,
    /// Who set it.
    #[serde(default)]
    pub set_by: GoalAuthor,
}

/// The lifecycle of an [`Intent`] (roadmap §1 items 1–2: the planner emits them,
/// a worker claims exactly one, executes, and writes results back).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntentStatus {
    /// Emitted by the planner, not yet claimed.
    Pending,
    /// Claimed by a worker; `claimed_by`/`claim_heartbeat_ms` are set.
    Claimed,
    /// The worker finished and wrote its result back.
    Observed,
    /// The worker could not complete it.
    Failed,
}

impl IntentStatus {
    const fn tag(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Claimed => "claimed",
            Self::Observed => "observed",
            Self::Failed => "failed",
        }
    }

    fn from_tag(tag: &str) -> Option<Self> {
        match tag {
            "pending" => Some(Self::Pending),
            "claimed" => Some(Self::Claimed),
            "observed" => Some(Self::Observed),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

/// One planned action the planner emits for a worker to execute (roadmap §1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Intent {
    /// Stable id within the run.
    pub id: u64,
    /// When the planner emitted it.
    pub created_unix_ms: u64,
    /// The goal this intent serves, if any.
    pub goal_id: Option<u64>,
    /// What to do, in the planner's words (one concrete step).
    pub text: String,
    /// Current status.
    pub status: IntentStatus,
    /// The worker id that holds the claim, if [`IntentStatus::Claimed`].
    pub claimed_by: Option<u64>,
    /// The last claim heartbeat (ms since epoch); drives the TTL sweep.
    pub claim_heartbeat_ms: Option<u64>,
    /// The worker's short result once [`IntentStatus::Observed`]/`Failed`.
    pub result: Option<String>,
}

/// How the result of a step starts when none of its actions left HEXE.
pub const NOTHING_SENT: &str = "nothing sent";

impl Intent {
    /// The worker finished, but everything it tried to send or run was dropped
    /// or denied: the step observed nothing on the target (QA-3082).
    pub fn nothing_sent(&self) -> bool {
        self.status == IntentStatus::Observed
            && self
                .result
                .as_deref()
                .is_some_and(|r| r.starts_with(NOTHING_SENT))
    }
}

/// An observed, provenance-checked result. Evidence references
/// the transaction store by id; a `finding_ref` links to a `hxfi` finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fact {
    /// Stable id within the run.
    pub id: u64,
    /// When it was written.
    pub created_unix_ms: u64,
    /// The intent that produced it, if any.
    pub intent_id: Option<u64>,
    /// The claim, in the worker's words.
    pub text: String,
    /// Where it came from (server-attached).
    pub source: FactSource,
    /// How sure the writer is.
    pub confidence: Confidence,
    /// Transactions that back it (by id; retrieval, not ingestion).
    pub evidence: Vec<TransactionId>,
    /// Server-attached by [`super::gates::check_provenance`]; starts
    /// [`Provenance::Unverified`] until the gate verifies it.
    pub provenance: Provenance,
    /// The `hxfi` finding this fact is the evidence for, if it became a finding.
    pub finding_ref: Option<i64>,
    /// How severe the worker judged it, for a reported finding that said so.
    /// The model's opinion, not HEXE's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub severity: Option<Severity>,
}

/// What kind of activity an [`Activity`] row records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityKind {
    /// A planner round ran.
    Planned,
    /// A worker executed an intent.
    Worked,
    /// A fact was written.
    FactWritten,
    /// A goal changed status.
    GoalStatus,
    /// An operator action (approval, injection, control).
    Operator,
    /// A note for the activity feed (errors, sweeps, budget).
    Note,
}

impl ActivityKind {
    const fn tag(self) -> &'static str {
        match self {
            Self::Planned => "planned",
            Self::Worked => "worked",
            Self::FactWritten => "fact_written",
            Self::GoalStatus => "goal_status",
            Self::Operator => "operator",
            Self::Note => "note",
        }
    }

    fn from_tag(tag: &str) -> Option<Self> {
        match tag {
            "planned" => Some(Self::Planned),
            "worked" => Some(Self::Worked),
            "fact_written" => Some(Self::FactWritten),
            "goal_status" => Some(Self::GoalStatus),
            "operator" => Some(Self::Operator),
            "note" => Some(Self::Note),
            _ => None,
        }
    }
}

/// One append-only activity-log row (roadmap §1 item 3: the activity log). The
/// store projects these to the live view through the single coalescing notice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Activity {
    /// Stable, monotonically increasing id.
    pub id: u64,
    /// When it happened.
    pub created_unix_ms: u64,
    /// What kind.
    pub kind: ActivityKind,
    /// A short, bounded human summary.
    pub summary: String,
    /// Transactions referenced by this activity (by id), if any. A fact's
    /// provenance is verified against the union of these.
    pub txns: Vec<TransactionId>,
}

/// One coverage marker: a thing the run has touched (an endpoint, a parameter,
/// an insertion point), so the planner does not re-cover it (roadmap §1 item 3).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Coverage {
    /// A stable key the planner dedupes on (e.g. `GET /api/users?id`).
    pub key: String,
    /// When first covered.
    pub first_seen_unix_ms: u64,
    /// How many times it was covered.
    pub hits: u32,
}

/// A JSON data-transfer shape of the whole store, used only by
/// [`ExplorationStore::to_json`] / [`ExplorationStore::from_json`] so the
/// on-disk round-trip format is stable regardless of the backing store.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Inner {
    goals: Vec<Goal>,
    intents: Vec<Intent>,
    facts: Vec<Fact>,
    activity: Vec<Activity>,
    coverage: Vec<Coverage>,
    next_id: u64,
}

/// The exploration store (thread-safe; the engine owns one `Arc`). Backed by a
/// SQLite connection on the engagement DB (file) or a private in-memory
/// database (tests / the gates).
pub struct ExplorationStore {
    conn: Mutex<Connection>,
    path: Option<PathBuf>,
}

impl Default for ExplorationStore {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for ExplorationStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExplorationStore")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl ExplorationStore {
    /// An empty store backed by a private **in-memory** SQLite database (the
    /// gates and the unit tests; the creds-style memory backend). Runs the same
    /// SQL as the file-backed store.
    // Proven invariant (CLAUDE.md): opening a fresh in-memory database and
    // running our own static migrations cannot fail except on allocation
    // failure (`SQLITE_NOMEM`), which aborts the process anyway; an in-memory
    // store is infallible by construction, which keeps the sync, non-`Result`
    // constructor the gates and tests rely on.
    #[allow(clippy::expect_used)]
    pub fn new() -> Self {
        Self::new_in_memory().expect("fresh in-memory exploration store")
    }

    fn new_in_memory() -> ExplorationResult<Self> {
        let mut conn = Connection::open_in_memory()?;
        configure(&conn)?;
        migrate(&mut conn, Path::new(":memory:"))?;
        Ok(Self {
            conn: Mutex::new(conn),
            path: None,
        })
    }

    /// Opens (creating if needed, 0600) the exploration tables in the engagement
    /// DB at `path`, enabling WAL and migrating this subsystem's schema. The
    /// file must be the one hexe engagement DB (`"hxhi"`), a fresh/empty file,
    /// or it is refused as [`ExplorationStoreError::Foreign`]. A run is
    /// **resumable**: every stored row and the id counter survive a restart.
    ///
    /// This is synchronous (SQLite is synchronous), matching the store's sync
    /// API; callers should open it off the UI thread like the other stores.
    pub fn open(path: impl Into<PathBuf>) -> ExplorationResult<Self> {
        let path = path.into();
        ensure_private_file(&path).map_err(|source| ExplorationStoreError::Io {
            path: path.clone(),
            source,
        })?;
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut conn = Connection::open_with_flags(&path, flags).map_err(|source| {
            ExplorationStoreError::Open {
                path: path.clone(),
                source,
            }
        })?;
        let not_ours = |e: ExplorationStoreError| match e {
            ExplorationStoreError::Database(ref d)
                if d.sqlite_error_code() == Some(rusqlite::ErrorCode::NotADatabase) =>
            {
                ExplorationStoreError::Foreign { path: path.clone() }
            }
            other => other,
        };
        configure(&conn).map_err(not_ours)?;
        // Ownership is checked (and the schema migrated) before anything else
        // touches the file, so a refused foreign database is left as it was.
        migrate(&mut conn, &path).map_err(not_ours)?;
        // WAL: a crash never loses committed exploration rows. The -wal/-shm
        // files inherit the database file's 0600 mode.
        let mode: String =
            conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            tracing::warn!(mode = %mode, "exploration store did not switch to WAL");
        }
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        tracing::debug!("exploration store opened");
        Ok(Self {
            conn: Mutex::new(conn),
            path: Some(path),
        })
    }

    /// The engagement DB file, or `None` in memory.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Allocates the next shared, monotonically increasing id. Shared across
    /// goals/intents/facts/activity so an id is unique within the run.
    fn next_id(conn: &Connection) -> u64 {
        let id: i64 = conn
            .query_row(
                "SELECT value FROM exploration_seq WHERE name = 'next_id'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(1);
        let next = id.saturating_add(1);
        let _ = conn.execute(
            "UPDATE exploration_seq SET value = ?1 WHERE name = 'next_id'",
            params![next],
        );
        id.max(0) as u64
    }

    /// Bumps the id counter so it stays ahead of `at_least` (restore / import).
    fn bump_seq_to_at_least(conn: &Connection, at_least: u64) {
        let cur: i64 = conn
            .query_row(
                "SELECT value FROM exploration_seq WHERE name = 'next_id'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(1);
        let want = i64::try_from(at_least).unwrap_or(i64::MAX).max(cur).max(1);
        let _ = conn.execute(
            "UPDATE exploration_seq SET value = ?1 WHERE name = 'next_id'",
            params![want],
        );
    }

    // ---- goals ----------------------------------------------------------

    /// Adds a goal in the operator's own words, returning it with its id. At
    /// the cap the oldest goal drops, a proposed one first. Never for text a
    /// model wrote: that is [`Self::propose_goal`].
    pub fn add_operator_goal(&self, text: &str, kind: GoalKind, target_count: u32) -> Goal {
        self.insert_goal(text, kind, target_count, GoalAuthor::Operator)
    }

    /// Adds a goal a model worded. The planner is shown it as data, and it
    /// decides nothing, until [`Self::confirm_goal`].
    pub fn propose_goal(&self, text: &str, kind: GoalKind, target_count: u32) -> Goal {
        self.insert_goal(text, kind, target_count, GoalAuthor::Model)
    }

    /// The operator accepts a proposed goal as their own. Returns whether the
    /// goal exists.
    pub fn confirm_goal(&self, id: u64) -> bool {
        self.lock()
            .execute(
                "UPDATE exploration_goals SET set_by = ?1 WHERE id = ?2",
                params![GoalAuthor::Operator.tag(), id as i64],
            )
            .map(|n| n > 0)
            .unwrap_or(false)
    }

    fn insert_goal(
        &self,
        text: &str,
        kind: GoalKind,
        target_count: u32,
        set_by: GoalAuthor,
    ) -> Goal {
        let conn = self.lock();
        let id = Self::next_id(&conn);
        let goal = Goal {
            id,
            created_unix_ms: now_ms(),
            text: clamp(text, MAX_TEXT),
            kind,
            target_count: target_count.max(1),
            status: GoalStatus::Open,
            set_by,
        };
        let _ = conn.execute(
            "INSERT INTO exploration_goals
                (id, created_unix_ms, text, kind, target_count, status, set_by)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                id as i64,
                goal.created_unix_ms as i64,
                goal.text,
                goal.kind.tag(),
                goal.target_count as i64,
                goal.status.tag(),
                goal.set_by.tag(),
            ],
        );
        evict_goals(&conn, MAX_GOALS);
        goal
    }

    /// Sets a goal's status. Returns whether the goal existed.
    pub fn set_goal_status(&self, id: u64, status: GoalStatus) -> bool {
        let conn = self.lock();
        conn.execute(
            "UPDATE exploration_goals SET status = ?1 WHERE id = ?2",
            params![status.tag(), id as i64],
        )
        .map(|n| n > 0)
        .unwrap_or(false)
    }

    /// A snapshot of all goals, oldest first.
    pub fn goals(&self) -> Vec<Goal> {
        let conn = self.lock();
        query_all(&conn, GOAL_SELECT, "ORDER BY id ASC", row_to_goal)
    }

    /// One goal by id.
    pub fn goal(&self, id: u64) -> Option<Goal> {
        let conn = self.lock();
        query_one(&conn, GOAL_SELECT, "WHERE id = ?1", id, row_to_goal)
    }

    // ---- intents --------------------------------------------------------

    /// Emits a pending intent. Oldest **terminal** intent (observed/failed)
    /// drops at the cap, never a pending or claimed one.
    pub fn add_intent(&self, goal_id: Option<u64>, text: &str) -> Intent {
        let conn = self.lock();
        let id = Self::next_id(&conn);
        let intent = Intent {
            id,
            created_unix_ms: now_ms(),
            goal_id,
            text: clamp(text, MAX_TEXT),
            status: IntentStatus::Pending,
            claimed_by: None,
            claim_heartbeat_ms: None,
            result: None,
        };
        let _ = conn.execute(
            "INSERT INTO exploration_intents
                (id, created_unix_ms, goal_id, text, status,
                 claimed_by, claim_heartbeat_ms, result)
             VALUES (?1, ?2, ?3, ?4, ?5, NULL, NULL, NULL)",
            params![
                id as i64,
                intent.created_unix_ms as i64,
                intent.goal_id.map(|g| g as i64),
                intent.text,
                intent.status.tag(),
            ],
        );
        evict_intents(&conn, MAX_INTENTS);
        intent
    }

    /// Atomically claims one pending intent for `worker`, stamping a heartbeat.
    /// Returns the claimed intent, or `None` if `id` is missing or not pending.
    pub fn claim_intent(&self, id: u64, worker: u64) -> Option<Intent> {
        let conn = self.lock();
        let now = now_ms();
        let changed = conn
            .execute(
                "UPDATE exploration_intents
                 SET status = 'claimed', claimed_by = ?1, claim_heartbeat_ms = ?2
                 WHERE id = ?3 AND status = 'pending'",
                params![worker as i64, now as i64, id as i64],
            )
            .unwrap_or(0);
        if changed == 0 {
            return None;
        }
        query_one(&conn, INTENT_SELECT, "WHERE id = ?1", id, row_to_intent)
    }

    /// Refreshes a claimed intent's heartbeat. Returns whether it was refreshed
    /// (present, claimed by `worker`).
    pub fn heartbeat_intent(&self, id: u64, worker: u64) -> bool {
        let conn = self.lock();
        let now = now_ms();
        conn.execute(
            "UPDATE exploration_intents SET claim_heartbeat_ms = ?1
             WHERE id = ?2 AND status = 'claimed' AND claimed_by = ?3",
            params![now as i64, id as i64, worker as i64],
        )
        .map(|n| n > 0)
        .unwrap_or(false)
    }

    /// Records a worker's terminal result for an intent (observed or failed).
    pub fn finish_intent(&self, id: u64, success: bool, result: &str) -> bool {
        let conn = self.lock();
        let status = if success {
            IntentStatus::Observed
        } else {
            IntentStatus::Failed
        };
        conn.execute(
            "UPDATE exploration_intents
             SET status = ?1, result = ?2, claimed_by = NULL, claim_heartbeat_ms = NULL
             WHERE id = ?3",
            params![status.tag(), clamp(result, MAX_TEXT), id as i64],
        )
        .map(|n| n > 0)
        .unwrap_or(false)
    }

    /// Returns a **non-terminal** intent (pending, claimed or failed) to
    /// [`IntentStatus::Pending`], clearing its claim and result so a fresh
    /// worker can retry it (roadmap §1 item 7, the orchestrator's in-run stall
    /// reclaim). Refuses to resurrect an [`IntentStatus::Observed`] intent — a
    /// completed step is never re-run — and reports whether it reclaimed one.
    ///
    /// Unlike [`Self::sweep_stale_claims`] (heartbeat/TTL, for claims the
    /// orchestrator has lost track of across a restart), this reclaims **one**
    /// known intent the orchestrator has already stopped (cancelled and awaited),
    /// so it never races a live worker — the stalled worker's task has fully
    /// returned before its intent is reclaimed, keeping any single intent to at
    /// most one executing worker.
    pub fn reclaim_intent(&self, id: u64) -> bool {
        let conn = self.lock();
        conn.execute(
            "UPDATE exploration_intents
             SET status = 'pending', claimed_by = NULL, claim_heartbeat_ms = NULL, result = NULL
             WHERE id = ?1 AND status != 'observed'",
            params![id as i64],
        )
        .map(|n| n > 0)
        .unwrap_or(false)
    }

    /// Sweeps claimed intents idle for at least `ttl_ms` since their last
    /// heartbeat back to [`IntentStatus::Pending`] (roadmap §1 item 7: the claim
    /// sweep). `ttl_ms` is the maximum idle time a claim may hold without a
    /// heartbeat; `0` reclaims every current claim. Returns the reclaimed ids.
    pub fn sweep_stale_claims(&self, ttl_ms: u64) -> Vec<u64> {
        let conn = self.lock();
        let now = now_ms() as i64;
        let ttl = i64::try_from(ttl_ms).unwrap_or(i64::MAX);
        // A null heartbeat is always stale; ttl 0 reclaims every claim; else the
        // claim is stale once idle for at least ttl (clamped, matching the old
        // saturating_sub semantics).
        let select = "SELECT id FROM exploration_intents
             WHERE status = 'claimed'
               AND (claim_heartbeat_ms IS NULL
                    OR ?1 = 0
                    OR (?2 - claim_heartbeat_ms) >= ?1)";
        let ids: Vec<u64> = {
            let mut stmt = match conn.prepare(select) {
                Ok(s) => s,
                Err(_) => return Vec::new(),
            };
            let rows = stmt.query_map(params![ttl, now], |r| r.get::<_, i64>(0));
            match rows {
                Ok(rows) => rows
                    .filter_map(|r| r.ok())
                    .map(|v| v.max(0) as u64)
                    .collect(),
                Err(_) => Vec::new(),
            }
        };
        if !ids.is_empty() {
            let _ = conn.execute(
                "UPDATE exploration_intents
                 SET status = 'pending', claimed_by = NULL, claim_heartbeat_ms = NULL
                 WHERE status = 'claimed'
                   AND (claim_heartbeat_ms IS NULL
                        OR ?1 = 0
                        OR (?2 - claim_heartbeat_ms) >= ?1)",
                params![ttl, now],
            );
        }
        ids
    }

    /// A snapshot of all intents, oldest first.
    pub fn intents(&self) -> Vec<Intent> {
        let conn = self.lock();
        query_all(&conn, INTENT_SELECT, "ORDER BY id ASC", row_to_intent)
    }

    /// One intent by id.
    pub fn intent(&self, id: u64) -> Option<Intent> {
        let conn = self.lock();
        query_one(&conn, INTENT_SELECT, "WHERE id = ?1", id, row_to_intent)
    }

    // ---- facts ----------------------------------------------------------

    /// Writes a fact. Provenance starts [`Provenance::Unverified`]; call
    /// [`super::gates::check_provenance`] and [`Self::set_fact_provenance`] to
    /// verify it against recorded activity. Evidence is clamped to
    /// [`MAX_EVIDENCE`]. Oldest fact drops at the cap.
    pub fn add_fact(
        &self,
        intent_id: Option<u64>,
        text: &str,
        source: FactSource,
        confidence: Confidence,
        evidence: &[TransactionId],
    ) -> Fact {
        let conn = self.lock();
        let id = Self::next_id(&conn);
        let mut ev: Vec<TransactionId> = evidence.to_vec();
        ev.truncate(MAX_EVIDENCE);
        let fact = Fact {
            id,
            created_unix_ms: now_ms(),
            intent_id,
            text: clamp(text, MAX_TEXT),
            source,
            confidence,
            evidence: ev,
            provenance: Provenance::Unverified,
            finding_ref: None,
            severity: None,
        };
        let _ = conn.execute(
            "INSERT INTO exploration_facts
                (id, created_unix_ms, intent_id, text, source,
                 confidence, provenance, finding_ref)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL)",
            params![
                id as i64,
                fact.created_unix_ms as i64,
                fact.intent_id.map(|i| i as i64),
                fact.text,
                fact.source.tag(),
                fact.confidence.tag(),
                fact.provenance.tag(),
            ],
        );
        for (pos, txn) in fact.evidence.iter().enumerate() {
            let _ = conn.execute(
                "INSERT INTO exploration_fact_evidence (fact_id, pos, txn)
                 VALUES (?1, ?2, ?3)",
                params![id as i64, pos as i64, txn.0],
            );
        }
        // Deleting the oldest fact cascades its evidence (foreign_keys = ON).
        evict_oldest(&conn, "exploration_facts", "id", MAX_FACTS);
        fact
    }

    /// Stamps a fact's server-attached provenance. Returns whether it existed.
    pub fn set_fact_provenance(&self, id: u64, provenance: Provenance) -> bool {
        let conn = self.lock();
        conn.execute(
            "UPDATE exploration_facts SET provenance = ?1 WHERE id = ?2",
            params![provenance.tag(), id as i64],
        )
        .map(|n| n > 0)
        .unwrap_or(false)
    }

    /// Keeps the severity a worker reported with a finding. Returns whether the
    /// fact existed.
    pub fn set_fact_severity(&self, id: u64, severity: Severity) -> bool {
        let conn = self.lock();
        conn.execute(
            "UPDATE exploration_facts SET severity = ?1 WHERE id = ?2",
            params![severity.tag(), id as i64],
        )
        .map(|n| n > 0)
        .unwrap_or(false)
    }

    /// Links a fact to its `hxfi` finding id. Returns
    /// whether the fact existed.
    pub fn set_fact_finding(&self, id: u64, finding_ref: i64) -> bool {
        let conn = self.lock();
        conn.execute(
            "UPDATE exploration_facts SET finding_ref = ?1 WHERE id = ?2",
            params![finding_ref, id as i64],
        )
        .map(|n| n > 0)
        .unwrap_or(false)
    }

    /// A snapshot of all facts, oldest first.
    pub fn facts(&self) -> Vec<Fact> {
        let conn = self.lock();
        let map = evidence_map(&conn, "exploration_fact_evidence", "fact_id");
        query_all(&conn, FACT_SELECT, "ORDER BY id ASC", |r| {
            row_to_fact(r, &map)
        })
    }

    /// One fact by id.
    pub fn fact(&self, id: u64) -> Option<Fact> {
        let conn = self.lock();
        let ev = evidence_for(&conn, "exploration_fact_evidence", "fact_id", id);
        query_one(&conn, FACT_SELECT, "WHERE id = ?1", id, |r| {
            let mut map = BTreeMap::new();
            map.insert(id as i64, ev.clone());
            row_to_fact(r, &map)
        })
    }

    // ---- activity -------------------------------------------------------

    /// Appends an activity row. Oldest row drops at the cap (append-only ring).
    pub fn log(&self, kind: ActivityKind, summary: &str, txns: &[TransactionId]) -> Activity {
        let conn = self.lock();
        let id = Self::next_id(&conn);
        let mut t: Vec<TransactionId> = txns.to_vec();
        t.truncate(MAX_EVIDENCE);
        let row = Activity {
            id,
            created_unix_ms: now_ms(),
            kind,
            summary: clamp(summary, MAX_TEXT),
            txns: t,
        };
        let _ = conn.execute(
            "INSERT INTO exploration_activity (id, created_unix_ms, kind, summary)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                id as i64,
                row.created_unix_ms as i64,
                row.kind.tag(),
                row.summary,
            ],
        );
        for (pos, txn) in row.txns.iter().enumerate() {
            let _ = conn.execute(
                "INSERT INTO exploration_activity_txns (activity_id, pos, txn)
                 VALUES (?1, ?2, ?3)",
                params![id as i64, pos as i64, txn.0],
            );
        }
        evict_oldest(&conn, "exploration_activity", "id", MAX_ACTIVITY);
        row
    }

    /// A snapshot of the activity log, oldest first.
    pub fn activity(&self) -> Vec<Activity> {
        let conn = self.lock();
        let map = evidence_map(&conn, "exploration_activity_txns", "activity_id");
        query_all(&conn, ACTIVITY_SELECT, "ORDER BY id ASC", |r| {
            row_to_activity(r, &map)
        })
    }

    /// Every transaction id referenced by any recorded activity row — the set a
    /// fact's evidence must fall within to be [`Provenance::Verified`].
    pub fn recorded_txns(&self) -> BTreeSet<TransactionId> {
        let conn = self.lock();
        let mut stmt = match conn.prepare("SELECT DISTINCT txn FROM exploration_activity_txns") {
            Ok(s) => s,
            Err(_) => return BTreeSet::new(),
        };
        let rows = stmt.query_map([], |r| r.get::<_, i64>(0));
        match rows {
            Ok(rows) => rows.filter_map(|r| r.ok()).map(TransactionId).collect(),
            Err(_) => BTreeSet::new(),
        }
    }

    // ---- coverage -------------------------------------------------------

    /// Marks a coverage key seen (incrementing its hit count). Returns whether
    /// this was the first time the key was covered.
    pub fn cover(&self, key: &str) -> bool {
        let conn = self.lock();
        let key = clamp(key, MAX_LABEL);
        let bumped = conn
            .execute(
                "UPDATE exploration_coverage SET hits = hits + 1 WHERE key = ?1",
                params![key],
            )
            .unwrap_or(0);
        if bumped > 0 {
            return false;
        }
        let seq = Self::next_id(&conn);
        let _ = conn.execute(
            "INSERT INTO exploration_coverage (seq, key, first_seen_unix_ms, hits)
             VALUES (?1, ?2, ?3, 1)",
            params![seq as i64, key, now_ms() as i64],
        );
        evict_oldest(&conn, "exploration_coverage", "seq", MAX_COVERAGE);
        true
    }

    /// Whether a coverage key has been seen.
    pub fn is_covered(&self, key: &str) -> bool {
        let conn = self.lock();
        let key = clamp(key, MAX_LABEL);
        conn.query_row(
            "SELECT 1 FROM exploration_coverage WHERE key = ?1",
            params![key],
            |_| Ok(()),
        )
        .optional()
        .unwrap_or(None)
        .is_some()
    }

    /// A snapshot of all coverage markers, oldest first.
    pub fn coverage(&self) -> Vec<Coverage> {
        let conn = self.lock();
        query_all(
            &conn,
            "SELECT key, first_seen_unix_ms, hits FROM exploration_coverage",
            "ORDER BY seq ASC",
            row_to_coverage,
        )
    }

    // ---- persistence ----------------------------------------------------

    /// Serialises the whole store as one JSON object (stable key order via the
    /// struct). Round-trips with [`Self::from_json`].
    pub fn to_json(&self) -> String {
        let next_id = {
            let conn = self.lock();
            conn.query_row(
                "SELECT value FROM exploration_seq WHERE name = 'next_id'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .map(|v| v.max(1) as u64)
            .unwrap_or(1)
        };
        let inner = Inner {
            goals: self.goals(),
            intents: self.intents(),
            facts: self.facts(),
            activity: self.activity(),
            coverage: self.coverage(),
            next_id,
        };
        serde_json::to_string(&inner).unwrap_or_else(|_| "{}".to_string())
    }

    /// Restores a store (in-memory) from [`Self::to_json`] output. Malformed
    /// input yields an empty store (never panics, roadmap §2 non-negotiable 6).
    pub fn from_json(text: &str) -> Self {
        let inner: Inner = match serde_json::from_str(text) {
            Ok(i) => i,
            Err(_) => return Self::new(),
        };
        let store = Self::new();
        {
            let conn = store.lock();
            let max_id = inner
                .goals
                .iter()
                .map(|g| g.id)
                .chain(inner.intents.iter().map(|i| i.id))
                .chain(inner.facts.iter().map(|f| f.id))
                .chain(inner.activity.iter().map(|a| a.id))
                .max()
                .unwrap_or(0);
            for g in &inner.goals {
                let _ = conn.execute(
                    "INSERT OR REPLACE INTO exploration_goals
                        (id, created_unix_ms, text, kind, target_count, status, set_by)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        g.id as i64,
                        g.created_unix_ms as i64,
                        g.text,
                        g.kind.tag(),
                        g.target_count as i64,
                        g.status.tag(),
                        g.set_by.tag(),
                    ],
                );
            }
            for i in &inner.intents {
                let _ = conn.execute(
                    "INSERT OR REPLACE INTO exploration_intents
                        (id, created_unix_ms, goal_id, text, status,
                         claimed_by, claim_heartbeat_ms, result)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        i.id as i64,
                        i.created_unix_ms as i64,
                        i.goal_id.map(|g| g as i64),
                        i.text,
                        i.status.tag(),
                        i.claimed_by.map(|w| w as i64),
                        i.claim_heartbeat_ms.map(|h| h as i64),
                        i.result,
                    ],
                );
            }
            for f in &inner.facts {
                let _ = conn.execute(
                    "INSERT OR REPLACE INTO exploration_facts
                        (id, created_unix_ms, intent_id, text, source,
                         confidence, provenance, finding_ref, severity)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                    params![
                        f.id as i64,
                        f.created_unix_ms as i64,
                        f.intent_id.map(|i| i as i64),
                        f.text,
                        f.source.tag(),
                        f.confidence.tag(),
                        f.provenance.tag(),
                        f.finding_ref,
                        f.severity.map(Severity::tag),
                    ],
                );
                for (pos, txn) in f.evidence.iter().take(MAX_EVIDENCE).enumerate() {
                    let _ = conn.execute(
                        "INSERT OR REPLACE INTO exploration_fact_evidence (fact_id, pos, txn)
                         VALUES (?1, ?2, ?3)",
                        params![f.id as i64, pos as i64, txn.0],
                    );
                }
            }
            for a in &inner.activity {
                let _ = conn.execute(
                    "INSERT OR REPLACE INTO exploration_activity
                        (id, created_unix_ms, kind, summary)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![
                        a.id as i64,
                        a.created_unix_ms as i64,
                        a.kind.tag(),
                        a.summary,
                    ],
                );
                for (pos, txn) in a.txns.iter().take(MAX_EVIDENCE).enumerate() {
                    let _ = conn.execute(
                        "INSERT OR REPLACE INTO exploration_activity_txns (activity_id, pos, txn)
                         VALUES (?1, ?2, ?3)",
                        params![a.id as i64, pos as i64, txn.0],
                    );
                }
            }
            for c in &inner.coverage {
                let seq = Self::next_id(&conn);
                let _ = conn.execute(
                    "INSERT OR IGNORE INTO exploration_coverage
                        (seq, key, first_seen_unix_ms, hits)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![
                        seq as i64,
                        c.key,
                        c.first_seen_unix_ms as i64,
                        c.hits as i64
                    ],
                );
            }
            // Keep the counter ahead of every restored id and of the saved
            // next_id, so a new record never reuses one.
            Self::bump_seq_to_at_least(&conn, inner.next_id.max(max_id.saturating_add(1)));
        }
        store
    }

    /// A one-object-per-line JSONL of the activity log, for the append-only
    /// on-disk log (like the notes JSONL); the full store round-trips through
    /// [`Self::to_json`].
    pub fn activity_to_jsonl(&self) -> String {
        let mut out = String::new();
        for row in self.activity() {
            if let Ok(line) = serde_json::to_string(&row) {
                out.push_str(&line);
                out.push('\n');
            }
        }
        out
    }
}

// ---- SQL column lists and row mappers ----------------------------------

const GOAL_SELECT: &str = "SELECT id, created_unix_ms, text, kind, target_count, status, set_by \
     FROM exploration_goals";
const INTENT_SELECT: &str = "SELECT id, created_unix_ms, goal_id, text, status, \
     claimed_by, claim_heartbeat_ms, result FROM exploration_intents";
const FACT_SELECT: &str = "SELECT id, created_unix_ms, intent_id, text, source, \
     confidence, provenance, finding_ref, severity FROM exploration_facts";
const ACTIVITY_SELECT: &str = "SELECT id, created_unix_ms, kind, summary FROM exploration_activity";

fn row_to_goal(r: &rusqlite::Row<'_>) -> Option<Goal> {
    Some(Goal {
        id: r.get::<_, i64>(0).ok()?.max(0) as u64,
        created_unix_ms: r.get::<_, i64>(1).ok()?.max(0) as u64,
        text: r.get::<_, String>(2).ok()?,
        kind: GoalKind::from_tag(&r.get::<_, String>(3).ok()?)?,
        target_count: r.get::<_, i64>(4).ok()?.clamp(0, u32::MAX as i64) as u32,
        status: GoalStatus::from_tag(&r.get::<_, String>(5).ok()?)?,
        set_by: GoalAuthor::from_tag(&r.get::<_, String>(6).unwrap_or_default()),
    })
}

fn row_to_intent(r: &rusqlite::Row<'_>) -> Option<Intent> {
    Some(Intent {
        id: r.get::<_, i64>(0).ok()?.max(0) as u64,
        created_unix_ms: r.get::<_, i64>(1).ok()?.max(0) as u64,
        goal_id: r.get::<_, Option<i64>>(2).ok()?.map(|g| g.max(0) as u64),
        text: r.get::<_, String>(3).ok()?,
        status: IntentStatus::from_tag(&r.get::<_, String>(4).ok()?)?,
        claimed_by: r.get::<_, Option<i64>>(5).ok()?.map(|w| w.max(0) as u64),
        claim_heartbeat_ms: r.get::<_, Option<i64>>(6).ok()?.map(|h| h.max(0) as u64),
        result: r.get::<_, Option<String>>(7).ok()?,
    })
}

fn row_to_fact(
    r: &rusqlite::Row<'_>,
    evidence: &BTreeMap<i64, Vec<TransactionId>>,
) -> Option<Fact> {
    let id = r.get::<_, i64>(0).ok()?;
    Some(Fact {
        id: id.max(0) as u64,
        created_unix_ms: r.get::<_, i64>(1).ok()?.max(0) as u64,
        intent_id: r.get::<_, Option<i64>>(2).ok()?.map(|i| i.max(0) as u64),
        text: r.get::<_, String>(3).ok()?,
        source: FactSource::from_tag(&r.get::<_, String>(4).ok()?)?,
        confidence: Confidence::from_tag(&r.get::<_, String>(5).ok()?)?,
        evidence: evidence.get(&id).cloned().unwrap_or_default(),
        provenance: Provenance::from_tag(&r.get::<_, String>(6).ok()?)?,
        finding_ref: r.get::<_, Option<i64>>(7).ok()?,
        // An unknown word (a hand-edited file) costs the word, not the fact.
        severity: r
            .get::<_, Option<String>>(8)
            .ok()
            .flatten()
            .and_then(|s| Severity::from_tag(&s)),
    })
}

fn row_to_activity(
    r: &rusqlite::Row<'_>,
    txns: &BTreeMap<i64, Vec<TransactionId>>,
) -> Option<Activity> {
    let id = r.get::<_, i64>(0).ok()?;
    Some(Activity {
        id: id.max(0) as u64,
        created_unix_ms: r.get::<_, i64>(1).ok()?.max(0) as u64,
        kind: ActivityKind::from_tag(&r.get::<_, String>(2).ok()?)?,
        summary: r.get::<_, String>(3).ok()?,
        txns: txns.get(&id).cloned().unwrap_or_default(),
    })
}

fn row_to_coverage(r: &rusqlite::Row<'_>) -> Option<Coverage> {
    Some(Coverage {
        key: r.get::<_, String>(0).ok()?,
        first_seen_unix_ms: r.get::<_, i64>(1).ok()?.max(0) as u64,
        hits: r.get::<_, i64>(2).ok()?.clamp(0, u32::MAX as i64) as u32,
    })
}

/// Runs `"<select> <tail>"` and maps each row with `f`, skipping any row that
/// fails to parse (a corrupt row is dropped, never panicked on).
fn query_all<T>(
    conn: &Connection,
    select: &str,
    tail: &str,
    f: impl Fn(&rusqlite::Row<'_>) -> Option<T>,
) -> Vec<T> {
    let sql = format!("{select} {tail}");
    let mut stmt = match conn.prepare(&sql) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let rows = match stmt.query_map([], |r| Ok(f(r))) {
        Ok(rows) => rows,
        Err(_) => return Vec::new(),
    };
    rows.filter_map(|r| r.ok().flatten()).collect()
}

/// Runs `"<select> <tail>"` with one `u64` id bind and maps the single row.
fn query_one<T>(
    conn: &Connection,
    select: &str,
    tail: &str,
    id: u64,
    f: impl Fn(&rusqlite::Row<'_>) -> Option<T>,
) -> Option<T> {
    let sql = format!("{select} {tail}");
    conn.query_row(&sql, params![id as i64], |r| Ok(f(r)))
        .optional()
        .ok()
        .flatten()
        .flatten()
}

/// Loads every `(parent_id → [txn])` list from a child evidence table, ordered
/// by position, into one map (one query instead of N+1).
fn evidence_map(conn: &Connection, table: &str, parent: &str) -> BTreeMap<i64, Vec<TransactionId>> {
    let sql = format!("SELECT {parent}, txn FROM {table} ORDER BY {parent} ASC, pos ASC");
    let mut map: BTreeMap<i64, Vec<TransactionId>> = BTreeMap::new();
    let mut stmt = match conn.prepare(&sql) {
        Ok(s) => s,
        Err(_) => return map,
    };
    let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)));
    if let Ok(rows) = rows {
        for (parent_id, txn) in rows.flatten() {
            map.entry(parent_id).or_default().push(TransactionId(txn));
        }
    }
    map
}

/// The evidence/txn list for one parent row, ordered by position.
fn evidence_for(conn: &Connection, table: &str, parent: &str, id: u64) -> Vec<TransactionId> {
    let sql = format!("SELECT txn FROM {table} WHERE {parent} = ?1 ORDER BY pos ASC");
    let mut stmt = match conn.prepare(&sql) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let rows = stmt.query_map(params![id as i64], |r| r.get::<_, i64>(0));
    match rows {
        Ok(rows) => rows.filter_map(|r| r.ok()).map(TransactionId).collect(),
        Err(_) => Vec::new(),
    }
}

/// Deletes the oldest rows of `table` (by `order_col` ascending) until at most
/// `cap` remain. Child rows cascade (`foreign_keys = ON`).
fn evict_oldest(conn: &Connection, table: &str, order_col: &str, cap: usize) {
    let count: i64 = conn
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap_or(0);
    let over = count - cap as i64;
    if over > 0 {
        let sql = format!(
            "DELETE FROM {table} WHERE {order_col} IN
                (SELECT {order_col} FROM {table} ORDER BY {order_col} ASC LIMIT ?1)"
        );
        let _ = conn.execute(&sql, params![over]);
    }
}

/// Goal eviction: proposed goals drop before the operator's, oldest first, so
/// no model can push the operator's goals out.
fn evict_goals(conn: &Connection, cap: usize) {
    let _ = conn.execute(
        "DELETE FROM exploration_goals WHERE id IN
            (SELECT id FROM exploration_goals
             ORDER BY set_by = 'operator' DESC, id DESC LIMIT -1 OFFSET ?1)",
        params![cap as i64],
    );
}

/// Intent eviction: the oldest **terminal** (observed/failed) intent drops
/// first, never a pending or claimed one; only if none is terminal does the
/// absolute oldest drop (matching the in-memory fallback).
fn evict_intents(conn: &Connection, cap: usize) {
    let count: i64 = conn
        .query_row("SELECT count(*) FROM exploration_intents", [], |r| r.get(0))
        .unwrap_or(0);
    let mut over = count - cap as i64;
    if over <= 0 {
        return;
    }
    let deleted = conn
        .execute(
            "DELETE FROM exploration_intents WHERE id IN
                (SELECT id FROM exploration_intents
                 WHERE status IN ('observed', 'failed')
                 ORDER BY id ASC LIMIT ?1)",
            params![over],
        )
        .unwrap_or(0) as i64;
    over -= deleted;
    if over > 0 {
        let _ = conn.execute(
            "DELETE FROM exploration_intents WHERE id IN
                (SELECT id FROM exploration_intents ORDER BY id ASC LIMIT ?1)",
            params![over],
        );
    }
}

/// Clamps a string to at most `max` bytes without splitting a UTF-8 boundary.
fn clamp(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

/// Session pragmas (foreign keys for the evidence cascade, temp tables in
/// memory). Does not touch the journal mode (set per backend).
fn configure(conn: &Connection) -> ExplorationResult<()> {
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    Ok(())
}

/// Checks ownership and brings the exploration schema up to date in one
/// transaction (F5 dual-mode pattern, mirroring the findings store). The file
/// is the one engagement DB (`"hxhi"`), a fresh/empty file (adopted and
/// stamped), or it is refused as foreign. This subsystem's version lives in the
/// shared `subsystem_schema(name, version)` table.
fn migrate(conn: &mut Connection, path: &Path) -> ExplorationResult<()> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let foreign = || ExplorationStoreError::Foreign {
        path: path.to_path_buf(),
    };
    let app: i32 = tx.pragma_query_value(None, "application_id", |r| r.get(0))?;
    if app == 0 {
        // An unstamped file is adopted only when empty, then stamped "hxhi".
        let tables: i64 = tx.query_row(
            "SELECT count(*) FROM sqlite_schema WHERE type = 'table'",
            [],
            |r| r.get(0),
        )?;
        if tables > 0 {
            return Err(foreign());
        }
        tx.pragma_update(None, "application_id", APPLICATION_ID)?;
    } else if app != APPLICATION_ID {
        // A hexe file of another kind (findings/assets/OAST standalone) or a
        // foreign database: the exploration store only lives in the engagement
        // DB, so refuse.
        return Err(foreign());
    }
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS subsystem_schema (
            name    TEXT    PRIMARY KEY,
            version INTEGER NOT NULL
        );",
    )?;
    let known = MIGRATIONS.len() as i64;
    let version: i64 = tx
        .query_row(
            "SELECT version FROM subsystem_schema WHERE name = ?",
            [SUBSYSTEM],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0);
    if version > known {
        return Err(ExplorationStoreError::Newer {
            path: path.to_path_buf(),
        });
    }
    let start = usize::try_from(version).unwrap_or(0);
    for (step, sql) in MIGRATIONS.iter().enumerate().skip(start) {
        tx.execute_batch(sql)?;
        tx.execute(
            "INSERT INTO subsystem_schema (name, version) VALUES (?, ?)
             ON CONFLICT(name) DO UPDATE SET version = excluded.version",
            params![SUBSYSTEM, step as i64 + 1],
        )?;
        tracing::info!(to = step + 1, "exploration schema migrated");
    }
    tx.commit()?;
    Ok(())
}

/// Creates `path` empty with mode 0600 if missing and tightens an existing file
/// to 0600 (it holds captured traffic references). A symlink is refused.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goals_seed_and_change_status() {
        let s = ExplorationStore::new();
        let g = s.add_operator_goal("find an IDOR on /api/users", GoalKind::Qualitative, 0);
        assert_eq!(g.status, GoalStatus::Open);
        assert_eq!(g.target_count, 1, "target_count floors at 1");
        assert!(s.set_goal_status(g.id, GoalStatus::Proven));
        assert_eq!(s.goal(g.id).unwrap().status, GoalStatus::Proven);
        assert!(!s.set_goal_status(9999, GoalStatus::Proven));
    }

    #[test]
    fn intent_claim_is_exclusive_and_heartbeats() {
        let s = ExplorationStore::new();
        let i = s.add_intent(None, "probe id param with sequential ids");
        assert_eq!(i.status, IntentStatus::Pending);
        let claimed = s.claim_intent(i.id, 7).expect("first claim wins");
        assert_eq!(claimed.claimed_by, Some(7));
        // A second claim of the same intent is refused.
        assert!(s.claim_intent(i.id, 8).is_none());
        // Heartbeat only from the holder.
        assert!(s.heartbeat_intent(i.id, 7));
        assert!(!s.heartbeat_intent(i.id, 8));
        assert!(s.finish_intent(i.id, true, "observed 403 on other ids"));
        assert_eq!(s.intent(i.id).unwrap().status, IntentStatus::Observed);
    }

    #[test]
    fn stale_claims_are_swept_but_fresh_ones_kept() {
        let s = ExplorationStore::new();
        let stale = s.add_intent(None, "stale");
        let fresh = s.add_intent(None, "fresh");
        s.claim_intent(stale.id, 1);
        s.claim_intent(fresh.id, 2);
        // ttl 0 ⇒ anything older than "now" is stale; fresh was just claimed,
        // so a ttl of a full hour keeps it.
        let reclaimed = s.sweep_stale_claims(0);
        assert!(reclaimed.contains(&stale.id));
        assert!(reclaimed.contains(&fresh.id));
        // Re-claim fresh and sweep with a big ttl: kept.
        s.claim_intent(fresh.id, 2);
        let reclaimed = s.sweep_stale_claims(60 * 60 * 1000);
        assert!(reclaimed.is_empty());
        assert_eq!(s.intent(fresh.id).unwrap().status, IntentStatus::Claimed);
    }

    #[test]
    fn facts_clamp_evidence_and_start_unverified() {
        let s = ExplorationStore::new();
        let big: Vec<TransactionId> = (0..(MAX_EVIDENCE as i64 + 10)).map(TransactionId).collect();
        let f = s.add_fact(None, "x", FactSource::Observation, Confidence::High, &big);
        assert_eq!(f.evidence.len(), MAX_EVIDENCE);
        assert_eq!(f.provenance, Provenance::Unverified);
        assert_eq!(s.fact(f.id).unwrap().evidence.len(), MAX_EVIDENCE);
        assert!(s.set_fact_provenance(f.id, Provenance::Verified));
        assert_eq!(s.fact(f.id).unwrap().provenance, Provenance::Verified);
        assert!(s.set_fact_finding(f.id, 42));
        assert_eq!(s.fact(f.id).unwrap().finding_ref, Some(42));
    }

    #[test]
    fn coverage_dedupes_and_counts() {
        let s = ExplorationStore::new();
        assert!(s.cover("GET /a?id"));
        assert!(!s.cover("GET /a?id"));
        assert!(s.is_covered("GET /a?id"));
        assert_eq!(s.coverage()[0].hits, 2);
    }

    #[test]
    fn recorded_txns_is_the_union_of_activity_refs() {
        let s = ExplorationStore::new();
        s.log(
            ActivityKind::Worked,
            "sent probe",
            &[TransactionId(1), TransactionId(2)],
        );
        s.log(
            ActivityKind::Worked,
            "sent probe",
            &[TransactionId(2), TransactionId(5)],
        );
        let set = s.recorded_txns();
        assert!(set.contains(&TransactionId(1)));
        assert!(set.contains(&TransactionId(5)));
        assert_eq!(set.len(), 3);
    }

    #[test]
    fn json_round_trips_and_keeps_ids_monotonic() {
        let s = ExplorationStore::new();
        let g = s.add_operator_goal("g", GoalKind::Qualitative, 0);
        let i = s.add_intent(Some(g.id), "i");
        s.add_fact(
            Some(i.id),
            "f",
            FactSource::Observation,
            Confidence::Low,
            &[TransactionId(3), TransactionId(4)],
        );
        s.log(ActivityKind::Note, "n", &[TransactionId(9)]);
        s.cover("GET /a");
        let json = s.to_json();
        let back = ExplorationStore::from_json(&json);
        assert_eq!(back.goals(), s.goals());
        assert_eq!(back.intents(), s.intents());
        assert_eq!(back.facts(), s.facts());
        assert_eq!(back.activity(), s.activity());
        assert_eq!(back.coverage(), s.coverage());
        // A new record on the restored store does not reuse an id.
        let n = back.add_operator_goal("h", GoalKind::Qualitative, 0);
        assert!(n.id > g.id);
    }

    #[test]
    fn from_json_on_garbage_is_empty_not_panic() {
        let s = ExplorationStore::from_json("}{ not json");
        assert!(s.goals().is_empty());
        // Still usable.
        let g = s.add_operator_goal("g", GoalKind::Qualitative, 0);
        assert_eq!(g.id, 1);
    }

    #[test]
    fn text_is_clamped_to_the_cap() {
        let s = ExplorationStore::new();
        let g = s.add_operator_goal(&"x".repeat(MAX_TEXT * 2), GoalKind::Qualitative, 0);
        assert_eq!(g.text.len(), MAX_TEXT);
    }

    #[test]
    fn goal_cap_evicts_oldest() {
        let s = ExplorationStore::new();
        for n in 0..(MAX_GOALS + 5) {
            s.add_operator_goal(&format!("g{n}"), GoalKind::Qualitative, 0);
        }
        let goals = s.goals();
        assert_eq!(goals.len(), MAX_GOALS);
        // The first five were evicted; the oldest kept is "g5".
        assert_eq!(goals[0].text, "g5");
    }

    #[test]
    fn intent_cap_keeps_pending_over_terminal() {
        let s = ExplorationStore::new();
        // One pending intent first; then fill past the cap with terminal ones.
        let pending = s.add_intent(None, "keep me pending");
        for n in 0..(MAX_INTENTS + 5) {
            let i = s.add_intent(None, &format!("done{n}"));
            s.finish_intent(i.id, true, "done");
        }
        assert_eq!(s.intents().len(), MAX_INTENTS);
        // The pending intent survived even though it is the oldest.
        assert_eq!(s.intent(pending.id).unwrap().status, IntentStatus::Pending);
    }

    #[test]
    fn reclaim_intent_requeues_a_failed_claim_but_not_an_observed_one() {
        let s = ExplorationStore::new();
        // A claimed-then-failed intent is returned to pending, claim cleared.
        let i = s.add_intent(None, "probe");
        s.claim_intent(i.id, 7);
        s.finish_intent(i.id, false, "stalled");
        assert!(s.reclaim_intent(i.id));
        let back = s.intent(i.id).unwrap();
        assert_eq!(back.status, IntentStatus::Pending);
        assert_eq!(back.claimed_by, None);
        assert_eq!(back.claim_heartbeat_ms, None);
        assert_eq!(back.result, None);
        // A completed step is never resurrected.
        let done = s.add_intent(None, "done");
        s.finish_intent(done.id, true, "observed");
        assert!(!s.reclaim_intent(done.id));
        assert_eq!(s.intent(done.id).unwrap().status, IntentStatus::Observed);
        // A missing intent reclaims nothing.
        assert!(!s.reclaim_intent(99_999));
    }

    // ---- file-backed (F5) tests ----------------------------------------

    fn tmp_db(tag: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        let uniq = format!(
            "hexe-expl-{tag}-{}-{:?}.sqlite",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        p.push(uniq);
        p
    }

    struct TmpFile(PathBuf);
    impl Drop for TmpFile {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
            let _ = fs::remove_file(self.0.with_extension("sqlite-wal"));
            let _ = fs::remove_file(self.0.with_extension("sqlite-shm"));
        }
    }

    #[test]
    fn file_backed_persists_across_reopen_resumable() {
        let path = tmp_db("resume");
        let _guard = TmpFile(path.clone());
        let (gid, iid, fid) = {
            let s = ExplorationStore::open(&path).expect("open fresh");
            let g = s.add_operator_goal("find idor", GoalKind::Quantitative, 3);
            let i = s.add_intent(Some(g.id), "probe ids");
            s.claim_intent(i.id, 11);
            let f = s.add_fact(
                Some(i.id),
                "cross-user",
                FactSource::Observation,
                Confidence::High,
                &[TransactionId(7)],
            );
            s.log(ActivityKind::Worked, "sent", &[TransactionId(7)]);
            s.cover("GET /api/users?id");
            (g.id, i.id, f.id)
        };
        // Reopen: everything is restored, including the claim and the counter.
        let s = ExplorationStore::open(&path).expect("reopen");
        assert_eq!(s.goal(gid).unwrap().target_count, 3);
        let intent = s.intent(iid).unwrap();
        assert_eq!(intent.status, IntentStatus::Claimed);
        assert_eq!(intent.claimed_by, Some(11));
        assert_eq!(s.fact(fid).unwrap().evidence, vec![TransactionId(7)]);
        assert!(s.is_covered("GET /api/users?id"));
        assert!(s.recorded_txns().contains(&TransactionId(7)));
        // A new record does not reuse a restored id.
        let n = s.add_operator_goal("second", GoalKind::Qualitative, 0);
        assert!(n.id > fid);
        // A claim that outlived the process is reclaimed by the ordinary sweep.
        let reclaimed = s.sweep_stale_claims(0);
        assert!(reclaimed.contains(&iid));
    }

    #[cfg(unix)]
    #[test]
    fn file_backed_is_0600() {
        use std::os::unix::fs::PermissionsExt;
        let path = tmp_db("perms");
        let _guard = TmpFile(path.clone());
        let _s = ExplorationStore::open(&path).expect("open");
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn migrate_is_idempotent_on_reopen() {
        let path = tmp_db("migrate");
        let _guard = TmpFile(path.clone());
        let _a = ExplorationStore::open(&path).expect("first open migrates");
        drop(_a);
        // Reopening runs migrate again against the already-stamped file.
        let b = ExplorationStore::open(&path).expect("second open no-ops cleanly");
        assert!(b.goals().is_empty());
    }

    /// QA-3094: a project written before severities gains the column and keeps
    /// its facts; a stored severity survives a reopen and the JSON round trip.
    #[test]
    fn a_v1_file_gains_the_severity_column() {
        let path = tmp_db("severity");
        let _guard = TmpFile(path.clone());
        {
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "application_id", APPLICATION_ID)
                .unwrap();
            conn.execute_batch(MIGRATIONS[0]).unwrap();
            conn.execute_batch(
                "CREATE TABLE subsystem_schema (name TEXT PRIMARY KEY, version INTEGER NOT NULL);
                 INSERT INTO subsystem_schema VALUES ('exploration', 1);
                 INSERT INTO exploration_goals VALUES (3, 0, 'g', 'qualitative', 1, 'open');
                 INSERT INTO exploration_facts VALUES
                    (1, 0, NULL, 'old', 'observation', 'high', 'unverified', NULL);
                 UPDATE exploration_seq SET value = 4;",
            )
            .unwrap();
        }
        let s = ExplorationStore::open(&path).expect("migrates");
        assert_eq!(s.fact(1).unwrap().severity, None);
        assert_eq!(s.goal(3).unwrap().set_by, GoalAuthor::Model);
        let new = s.add_fact(None, "new", FactSource::Observation, Confidence::High, &[]);
        assert!(s.set_fact_severity(new.id, Severity::Critical));
        drop(s);
        let s = ExplorationStore::open(&path).expect("reopens");
        assert_eq!(s.fact(1).unwrap().text, "old");
        assert_eq!(s.fact(new.id).unwrap().severity, Some(Severity::Critical));
        let copy = ExplorationStore::from_json(&s.to_json());
        assert_eq!(copy.facts(), s.facts());
    }

    /// A newer schema is not a foreign file, and the message says so.
    #[test]
    fn a_file_of_a_newer_hexe_is_named_as_that() {
        let path = tmp_db("newer");
        let _guard = TmpFile(path.clone());
        drop(ExplorationStore::open(&path).unwrap());
        Connection::open(&path)
            .unwrap()
            .execute("UPDATE subsystem_schema SET version = 99", [])
            .unwrap();
        let err = ExplorationStore::open(&path).unwrap_err().to_string();
        assert!(err.contains("written by a newer HEXE"), "{err}");
    }

    /// QA-3078: a proposed goal stays the model's through a round trip until
    /// it is confirmed, and proposals never push out the operator's goals.
    #[test]
    fn a_proposed_goal_stays_proposed_and_never_evicts_the_operators() {
        let s = ExplorationStore::new();
        let mine = s.add_operator_goal("mine", GoalKind::Qualitative, 0);
        let last = (0..MAX_GOALS + 5)
            .map(|n| s.propose_goal(&format!("p{n}"), GoalKind::Qualitative, 0))
            .last()
            .unwrap();
        assert_eq!(s.goals().len(), MAX_GOALS);
        assert_eq!(s.goal(mine.id).unwrap().set_by, GoalAuthor::Operator);
        let copy = ExplorationStore::from_json(&s.to_json());
        assert_eq!(copy.goals(), s.goals());
        assert_eq!(copy.goal(last.id).unwrap().set_by, GoalAuthor::Model);
        assert!(copy.confirm_goal(last.id));
        assert_eq!(copy.goal(last.id).unwrap().set_by, GoalAuthor::Operator);
        assert!(!copy.confirm_goal(9999));
        // A record that does not name its author is not the operator's.
        let old = s.to_json().replace(r#","set_by":"operator""#, "");
        let old = ExplorationStore::from_json(&old);
        assert_eq!(old.goal(mine.id).unwrap().set_by, GoalAuthor::Model);
    }

    #[test]
    fn foreign_file_is_refused() {
        let path = tmp_db("foreign");
        let _guard = TmpFile(path.clone());
        // A non-empty, unstamped SQLite file is not ours.
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch("CREATE TABLE junk (x);").unwrap();
        }
        let err = ExplorationStore::open(&path).unwrap_err();
        assert!(matches!(err, ExplorationStoreError::Foreign { .. }));
    }

    #[test]
    fn shares_the_engagement_db_with_history() {
        // Simulate history opening the engagement DB first (stamps "hxhi"),
        // then the exploration store opening its own connection on the same
        // file — the F5 pattern.
        let path = tmp_db("shared");
        let _guard = TmpFile(path.clone());
        {
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "application_id", APPLICATION_ID)
                .unwrap();
            conn.execute_batch("CREATE TABLE entries (id INTEGER PRIMARY KEY);")
                .unwrap();
            conn.pragma_update(None, "user_version", 7_i64).unwrap();
        }
        let s = ExplorationStore::open(&path).expect("open alongside history");
        let g = s.add_operator_goal("g", GoalKind::Qualitative, 0);
        assert_eq!(s.goal(g.id).unwrap().text, "g");
        // History's own schema was left untouched.
        let conn = Connection::open(&path).unwrap();
        let uv: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(uv, 7);
    }

    #[test]
    fn corrupt_enum_row_is_skipped_not_panicked() {
        // Write a goal with an invalid status tag straight into the table and
        // ensure the accessors drop the bad row instead of panicking.
        let s = ExplorationStore::new();
        let good = s.add_operator_goal("good", GoalKind::Qualitative, 0);
        {
            let conn = s.lock();
            conn.execute(
                "INSERT INTO exploration_goals
                    (id, created_unix_ms, text, kind, target_count, status)
                 VALUES (9000, 0, 'bad', 'qualitative', 1, 'not-a-status')",
                [],
            )
            .unwrap();
        }
        let goals = s.goals();
        assert_eq!(goals.len(), 1);
        assert_eq!(goals[0].id, good.id);
        // The single-row getter on the corrupt id yields None, never a panic.
        assert!(s.goal(9000).is_none());
    }
}
