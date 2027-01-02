//! **Scan tasks** (Q5, `docs/design/scan-tasks.md`): a scan keeps what it ran
//! so it can run again — as it was, or with changes.
//!
//! A [`ScanTask`] holds a [`ScanSpec`]: a **copy of the base request bytes**
//! (plus the history row id when there is one; the row may be deleted and its
//! body GC'd, so the copy is what a rerun uses), the insertion point, the
//! check **as run** (with a SHA-256 of its TOML source), the recipe choice,
//! the per-run [`RunOverrides`] and the target. The task also keeps a unique
//! [`ScanId`] (its probes carry `session_id = scan:<id>`), its parent for a
//! rerun, the counts and the state.
//!
//! The [`TaskBook`] is the project's bounded task list. It is persisted as
//! JSON lines (`<project>/scanner/tasks.jsonl`, 0600, by the engine, off the
//! UI thread) as an **append log** (QA-1745): the book records which tasks
//! changed ([`TaskBook::take_changes`]); the engine appends one line per
//! changed task (a later line of the same id replaces the earlier one, a
//! `{"v":1,"gone":"q-…"}` line removes it) and rewrites the whole file
//! atomically only to compact it. **The stored request bytes may contain
//! secrets** (cookies, tokens) — the same exposure as the history store in
//! the same project directory. Loading is hostile-safe: caps before
//! allocation, a bad line is skipped and counted, every field is re-capped,
//! the check is recompiled through the ordinary compiler, and a task that was
//! `running` loads as `interrupted` (never running). Nothing panics.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use serde::{Deserialize, Serialize};

use crate::findings::Severity;
use crate::http::HttpMessage;
use crate::insertion::{InsertionPoint, InsertionPoints};
use crate::net::{parse_authority, Scheme, Target};
use crate::recipe::Recipe;
use crate::scope::Scope;

use super::check::{Check, OverrideError, RunOverrides};

/// Tasks kept per project (proposal, `scan-tasks.md` §7): past this the
/// oldest finished task goes first; a running one is never evicted.
pub const MAX_TASKS: usize = 200;
/// Transaction ids kept per task (proposal, §7).
pub const MAX_TXNS: usize = 256;
/// Largest base request kept with a task, in memory and on disk (QA-1745);
/// a larger one is not kept: a rerun then reads the task's history row, if
/// it has one and it still exists, else it is refused with the reason.
pub const MAX_STORED_BASE: usize = 1 << 20;
/// Largest `@file` payload list kept with a task (summed bytes).
pub const MAX_STORED_PAYLOADS: usize = 256 * 1024;
/// Longest `tasks.jsonl` line read back.
pub const MAX_LINE: usize = 3 << 20;
/// Largest `tasks.jsonl` read back; a larger one is set aside, not read.
pub const MAX_FILE: u64 = 48 << 20;
/// Longest stored reason / name.
pub const MAX_TEXT: usize = 512;
/// The record format version.
pub const FORMAT: u32 = 1;
/// The prefix of a scan id.
pub const SCAN_ID_PREFIX: &str = "q-";
/// Random base62 characters in a scan id.
const SCAN_ID_LEN: usize = 12;
const BASE62: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// A scan's unique id (`q-<12 base62>`), unique across sessions so its rows
/// (`session_id = scan:<id>`) are never confused with another run's.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ScanId(String);

impl ScanId {
    /// A fresh id from the system CSPRNG (falls back to the clock if the
    /// CSPRNG fails, which only makes the id guessable, never repeated in
    /// practice).
    pub fn generate() -> Self {
        use ring::rand::SecureRandom;
        let mut raw = [0u8; SCAN_ID_LEN];
        if ring::rand::SystemRandom::new().fill(&mut raw).is_err() {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            for (i, b) in raw.iter_mut().enumerate() {
                *b = (nanos >> ((i % 16) * 8)) as u8 ^ (i as u8).wrapping_mul(31);
            }
        }
        let mut s = String::with_capacity(SCAN_ID_PREFIX.len() + SCAN_ID_LEN);
        s.push_str(SCAN_ID_PREFIX);
        for b in raw {
            s.push(char::from(BASE62[usize::from(b) % 62]));
        }
        Self(s)
    }

    /// Wraps a stored id: `q-` and 1 to 32 base62 characters.
    pub fn parse(s: &str) -> Option<Self> {
        let body = s.strip_prefix(SCAN_ID_PREFIX)?;
        (!body.is_empty() && body.len() <= 32 && body.bytes().all(|b| BASE62.contains(&b)))
            .then(|| Self(s.to_owned()))
    }

    /// The id text (`q-…`).
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The `session_id` every row of this run carries (`scan:q-…`).
    pub fn session(&self) -> String {
        format!("scan:{}", self.0)
    }
}

impl std::fmt::Display for ScanId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Which recipe a run uses.
#[derive(Debug, Clone, PartialEq)]
pub enum RecipeChoice {
    /// Whatever the check declares (or none).
    CheckDefault,
    /// No recipe, even if the check declares one.
    None,
    /// A saved recipe, resolved when it was picked and kept with the task.
    Named {
        /// Its file stem / name.
        name: String,
        /// The recipe.
        recipe: Recipe,
    },
}

impl RecipeChoice {
    /// The form's word for it (`check default`, `none`, the name).
    pub fn label(&self) -> &str {
        match self {
            Self::CheckDefault => "check default",
            Self::None => "none",
            Self::Named { name, .. } => name,
        }
    }
}

/// Which identity a scan replays a chosen request as (SC8.b, the
/// authorization differential). Only [`Identity::None`] (anonymous: every
/// credential header stripped before replay — [`crate::redact::SECRET_HEADERS`])
/// resolves in this pass; the donor-row and stored-credential identities are
/// later passes (SC8.d), parsed here but not yet resolvable.
///
/// Ids only, never bytes: an identity names a history row or a credential by
/// id, so the spec and the task book never carry a secret.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Identity {
    /// Replay with every credential header stripped (anonymous; B =
    /// unauthenticated). The only identity resolved in SC8.b.
    #[default]
    None,
    /// Replay as the credentials of a donor history row (SC8.d; the row id,
    /// never its bytes). Parsed now, not yet resolvable.
    Row(i64),
    /// Replay as a stored credential, by id (SC8.d; never its bytes, and
    /// never offered to the Apprentice). Parsed now, not yet resolvable.
    Cred(String),
}

impl Identity {
    /// Parses `none`, `row:<history-id>` or `cred:<credential-id>`; any other
    /// spelling is `None` (the caller rejects it, never a silent fallback).
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        if s == "none" {
            return Some(Self::None);
        }
        if let Some(id) = s.strip_prefix("row:") {
            return id.trim().parse().ok().map(Self::Row);
        }
        if let Some(id) = s.strip_prefix("cred:") {
            let id = id.trim();
            return (!id.is_empty()).then(|| Self::Cred(id.to_owned()));
        }
        None
    }

    /// Whether this identity resolves in this pass. Only [`Identity::None`]
    /// does; a donor-row or credential identity is refused until SC8.d, never
    /// treated as anonymous.
    pub fn resolved(&self) -> bool {
        matches!(self, Self::None)
    }
}

/// Everything needed to start the same scan again.
#[derive(Debug, Clone)]
pub struct ScanSpec {
    /// Where the probes go.
    pub target: Target,
    /// The request under test, as run (`None`: not kept — too large — so the
    /// task cannot be rerun after a restart).
    pub base: Option<HttpMessage>,
    /// The history row it came from, if any (display and pivot only; never
    /// the source of the bytes).
    pub base_row: Option<i64>,
    /// Where the payload went (its span belongs to `base`).
    pub point: InsertionPoint,
    /// The check as run (`None`: a stored task whose check could not be
    /// recompiled; the registry's current check is offered instead).
    pub check: Option<Check>,
    /// The check's id.
    pub check_id: String,
    /// The check's display name.
    pub check_name: String,
    /// The check's severity.
    pub check_severity: Severity,
    /// SHA-256 of the check's TOML source as run.
    pub check_digest: [u8; 32],
    /// The recipe choice.
    pub recipe: RecipeChoice,
    /// The per-run options (empty: the check's own `[check.run]`).
    pub overrides: RunOverrides,
    /// The scan-time parameter values it ran with (`[check.params]`, SC5.a);
    /// a rerun keeps them, and the task book keeps them (a parameter the
    /// check marks `secret` is never written).
    pub params: super::CheckParams,
    /// Which identity the probes replay as (SC8.b). Defaults to
    /// [`Identity::None`] (anonymous); set by `scan_rows` for an
    /// authorization-differential batch.
    pub identity: Identity,
}

/// Why a spec cannot run.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SpecError {
    /// The base request was not kept.
    #[error("the request is no longer available")]
    NoRequest,
    /// The check is not available (not kept, not loaded).
    #[error("check {0} not found")]
    NoCheck(String),
    /// The point does not belong to the base request.
    #[error("the insertion point does not fit the request")]
    StalePoint,
    /// An override value is out of range.
    #[error(transparent)]
    Override(#[from] OverrideError),
    /// The chosen recipe did not build.
    #[error("recipe did not build: {0}")]
    Recipe(String),
}

impl ScanSpec {
    /// A first run: `check` at `point` on `base`, sent to `target`, as the
    /// check declares.
    pub fn new(target: Target, base: HttpMessage, point: InsertionPoint, check: Check) -> Self {
        Self {
            target,
            base: Some(base),
            base_row: None,
            point,
            check_id: check.id().to_owned(),
            check_name: check.name().to_owned(),
            check_severity: check.severity(),
            check_digest: check.source_digest(),
            check: Some(check),
            recipe: RecipeChoice::CheckDefault,
            overrides: RunOverrides::default(),
            params: super::CheckParams::new(),
            identity: Identity::None,
        }
    }

    /// Replaces the check (another one, or the current one of the same id).
    pub fn set_check(&mut self, check: Check) {
        self.check_id = check.id().to_owned();
        self.check_name = check.name().to_owned();
        self.check_severity = check.severity();
        self.check_digest = check.source_digest();
        self.check = Some(check);
    }

    /// The check that runs: the kept check with the recipe choice and the
    /// overrides applied, on a clone. Fails without a base request, a
    /// check, a fitting point, or with an invalid override.
    pub fn effective_check(&self) -> Result<Check, SpecError> {
        let base = self.base.as_ref().ok_or(SpecError::NoRequest)?;
        if InsertionPoints::new(base, vec![self.point.clone()]).is_err() {
            return Err(SpecError::StalePoint);
        }
        let check = self
            .check
            .as_ref()
            .ok_or_else(|| SpecError::NoCheck(self.check_id.clone()))?;
        let check = match &self.recipe {
            RecipeChoice::CheckDefault => check.clone(),
            RecipeChoice::None => check
                .with_recipe(None)
                .map_err(|e| SpecError::Recipe(e.to_string()))?,
            RecipeChoice::Named { recipe, .. } => check
                .with_recipe(Some(recipe.clone()))
                .map_err(|e| SpecError::Recipe(e.to_string()))?,
        };
        Ok(check.with_overrides(&self.overrides)?)
    }

    /// The run's request budget (the override, else the check's own).
    pub fn budget(&self) -> usize {
        self.overrides
            .max_requests
            .or_else(|| self.check.as_ref().map(|c| c.run_config().max_requests))
            .unwrap_or(0)
    }

    /// Whether the scope as it is now lets the base request go to the
    /// target (the runner checks every probe again before it is sent).
    pub fn in_scope(&self, scope: &Scope) -> bool {
        self.base
            .as_ref()
            .is_some_and(|b| scope.request_in_scope(&self.target, b))
    }
}

/// Where a task is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TaskState {
    /// Sending probes.
    Running,
    /// A check fired.
    Matched,
    /// Every payload ran and nothing fired.
    Clean,
    /// No confident decision.
    Inconclusive {
        /// Why.
        reason: String,
    },
    /// A precondition did not hold.
    NotApplicable {
        /// Why.
        reason: String,
    },
    /// The user stopped it part way.
    Cancelled,
    /// Never ran or stopped before a verdict (out of scope, no client).
    Rejected {
        /// Why.
        reason: String,
    },
    /// It was running when HEXE closed.
    Interrupted,
}

impl TaskState {
    /// True for every state but [`TaskState::Running`].
    pub fn finished(&self) -> bool {
        !matches!(self, Self::Running)
    }

    /// The task list's state word.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Matched | Self::Clean => "done",
            Self::Inconclusive { .. } => "inconclusive",
            Self::NotApplicable { .. } => "n/a",
            Self::Cancelled => "cancelled",
            Self::Rejected { .. } => "rejected",
            Self::Interrupted => "interrupted",
        }
    }

    /// The reason, for the states that carry one.
    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Inconclusive { reason }
            | Self::NotApplicable { reason }
            | Self::Rejected { reason } => Some(reason),
            _ => None,
        }
    }

    fn clamp(&mut self) {
        if let Self::Inconclusive { reason }
        | Self::NotApplicable { reason }
        | Self::Rejected { reason } = self
        {
            *reason = clamp_text(reason);
        }
    }
}

/// The task a rerun came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParentRef {
    /// Its id.
    pub id: ScanId,
    /// Its number in the list (`↻ from #3`).
    pub number: u32,
}

/// Who started a scan task (QA-2402): the operator (the default, and every
/// task stored before this field existed) or the Apprentice's Tier 2
/// `run_check`, after the cage and the operator's confirm.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskBy {
    /// The operator (Scanner, insertion points, a rerun).
    #[default]
    Operator,
    /// The Apprentice (`run_check`).
    Apprentice,
}

impl TaskBy {
    /// Whether this is the default (serde skips it).
    pub fn is_operator(&self) -> bool {
        *self == Self::Operator
    }
}

/// One scan task: what it ran and how it went.
#[derive(Debug, Clone)]
pub struct ScanTask {
    /// Unique across sessions.
    pub id: ScanId,
    /// Its number in the project's list (`#3`).
    pub number: u32,
    /// The task this rerun came from.
    pub parent: Option<ParentRef>,
    /// When it started (Unix ms).
    pub created_ms: u64,
    /// When it ended (Unix ms).
    pub ended_ms: Option<u64>,
    /// Where it is.
    pub state: TaskState,
    /// Requests sent.
    pub requests_sent: usize,
    /// The request budget it ran with.
    pub budget: usize,
    /// Issues raised.
    pub issues: u32,
    /// The worst issue severity.
    pub worst: Option<Severity>,
    /// Its history rows (at most [`MAX_TXNS`]).
    pub txns: Vec<i64>,
    /// What it ran.
    pub spec: Arc<ScanSpec>,
    /// Who started it.
    pub by: TaskBy,
    /// Late out-of-band issues that reopened it (SC3).
    pub late: u32,
    /// When the last late issue arrived (Unix ms).
    pub late_ms: Option<u64>,
    /// An out-of-band task still listening for late hits: until when (Unix
    /// ms). `None` once nothing is listened for.
    pub listen_until_ms: Option<u64>,
    /// The markers a stored-input tracer run planted (SC8.c), at most
    /// [`MAX_PLANTS`](super::tracer::MAX_PLANTS): persisted, so the watch is
    /// rebuilt when the project opens
    /// ([`TracerBook::rebuild`](super::tracer::TracerBook::rebuild)).
    pub plants: Vec<super::tracer::PersistedPlant>,
}

/// Two snapshots are equal when they describe the same task in the same
/// state with the same counts; the spec (whose check is not comparable) is
/// compared by its digest, target and point.
impl PartialEq for ScanTask {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.number == other.number
            && self.parent == other.parent
            && self.state == other.state
            && self.requests_sent == other.requests_sent
            && self.budget == other.budget
            && self.issues == other.issues
            && self.worst == other.worst
            && self.txns == other.txns
            && self.ended_ms == other.ended_ms
            && self.spec.check_digest == other.spec.check_digest
            && self.spec.target == other.spec.target
            && self.spec.point == other.spec.point
            && self.spec.overrides == other.spec.overrides
            && self.by == other.by
            && self.late == other.late
            && self.late_ms == other.late_ms
            && self.listen_until_ms == other.listen_until_ms
            && self.plants == other.plants
    }
}

/// What loading `tasks.jsonl` found.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LoadReport {
    /// Tasks loaded.
    pub loaded: usize,
    /// Lines skipped (unreadable, too long, bad values).
    pub skipped: usize,
    /// Lines a later line of the same id replaced, or a `gone` line removed
    /// (the append log's history; a rewrite drops them).
    pub superseded: usize,
    /// `running` tasks that loaded as `interrupted`.
    pub interrupted: usize,
    /// Tasks dropped by the bound.
    pub dropped: usize,
}

/// The project's scan tasks, oldest first, bounded by [`MAX_TASKS`].
#[derive(Debug, Clone, Default)]
pub struct TaskBook {
    tasks: Vec<ScanTask>,
    next_number: u32,
    /// What changed since the last [`TaskBook::take_changes`].
    journal: Journal,
}

/// The book's changes since they were last taken (QA-1745).
#[derive(Debug, Clone, Default)]
struct Journal {
    /// Tasks added or changed, in the order they first changed.
    dirty: Vec<ScanId>,
    /// Tasks removed.
    removed: Vec<ScanId>,
    /// The file must be rewritten whole (cleared tasks, a messy load).
    rewrite: bool,
}

impl Journal {
    fn touch(&mut self, id: &ScanId) {
        if !self.dirty.contains(id) {
            self.dirty.push(id.clone());
        }
    }

    fn remove(&mut self, id: ScanId) {
        self.dirty.retain(|d| *d != id);
        if !self.removed.contains(&id) {
            self.removed.push(id);
        }
    }
}

/// What changed in a [`TaskBook`] since the changes were last taken: the
/// lines to append to `tasks.jsonl`, or a request to rewrite it whole.
#[derive(Debug, Clone, Default)]
pub struct TaskChanges {
    /// Rewrite the whole file ([`TaskBook::to_jsonl`]) rather than append.
    pub rewrite: bool,
    /// Tasks added or changed (as they are now), oldest first.
    pub upserts: Vec<ScanTask>,
    /// Tasks removed.
    pub removed: Vec<ScanId>,
}

impl TaskChanges {
    /// Nothing to write.
    pub fn is_empty(&self) -> bool {
        !self.rewrite && self.upserts.is_empty() && self.removed.is_empty()
    }

    /// The lines to append: a `gone` line per removed task, then one record
    /// per changed task (a record over [`MAX_LINE`] is left out, as in
    /// [`TaskBook::to_jsonl`]).
    pub fn to_jsonl(&self) -> String {
        let mut out = String::new();
        for id in &self.removed {
            let gone = GoneRecord {
                v: FORMAT,
                gone: id.as_str().to_owned(),
            };
            if let Ok(line) = serde_json::to_string(&gone) {
                out.push_str(&line);
                out.push('\n');
            }
        }
        for t in &self.upserts {
            let Ok(line) = serde_json::to_string(&TaskRecord::from_task(t)) else {
                continue;
            };
            if line.len() <= MAX_LINE {
                out.push_str(&line);
                out.push('\n');
            }
        }
        out
    }
}

impl TaskBook {
    /// An empty book.
    pub fn new() -> Self {
        Self {
            tasks: Vec::new(),
            next_number: 1,
            journal: Journal::default(),
        }
    }

    /// Takes what changed since the last call (the engine's writer appends
    /// it, or rewrites the file when `rewrite` is set).
    pub fn take_changes(&mut self) -> TaskChanges {
        let journal = std::mem::take(&mut self.journal);
        let upserts = self
            .tasks
            .iter()
            .filter(|t| journal.dirty.contains(&t.id))
            .cloned()
            .collect();
        TaskChanges {
            rewrite: journal.rewrite,
            upserts,
            removed: journal.removed,
        }
    }

    /// Asks for a whole-file rewrite at the next write (a failed append).
    pub fn mark_rewrite(&mut self) {
        self.journal.rewrite = true;
    }

    /// The tasks, oldest first.
    pub fn tasks(&self) -> &[ScanTask] {
        &self.tasks
    }

    /// The task `id`.
    pub fn get(&self, id: &ScanId) -> Option<&ScanTask> {
        self.tasks.iter().find(|t| &t.id == id)
    }

    /// Adds a running task for `spec` (a rerun of `parent` when given) and
    /// returns a copy of it. Evicts the oldest finished tasks past the bound.
    /// A base request over [`MAX_STORED_BASE`] is not kept (QA-1745): the
    /// caller runs this run from its own copy; a rerun reads the history row.
    pub fn create(&mut self, spec: ScanSpec, parent: Option<&ScanId>, now_ms: u64) -> ScanTask {
        self.create_by(spec, parent, now_ms, TaskBy::Operator)
    }

    /// [`TaskBook::create`] for a task started by `by` (QA-2402).
    pub fn create_by(
        &mut self,
        mut spec: ScanSpec,
        parent: Option<&ScanId>,
        now_ms: u64,
        by: TaskBy,
    ) -> ScanTask {
        if spec
            .base
            .as_ref()
            .is_some_and(|b| b.as_bytes().len() > MAX_STORED_BASE)
        {
            spec.base = None;
        }
        let parent = parent.and_then(|p| {
            self.get(p).map(|t| ParentRef {
                id: t.id.clone(),
                number: t.number,
            })
        });
        let number = self.next_number.max(1);
        self.next_number = number.saturating_add(1);
        let task = ScanTask {
            id: ScanId::generate(),
            number,
            parent,
            created_ms: now_ms,
            ended_ms: None,
            state: TaskState::Running,
            requests_sent: 0,
            budget: spec.budget(),
            issues: 0,
            worst: None,
            txns: Vec::new(),
            spec: Arc::new(spec),
            by,
            late: 0,
            late_ms: None,
            listen_until_ms: None,
            plants: Vec::new(),
        };
        self.journal.touch(&task.id);
        self.tasks.push(task.clone());
        self.bound();
        task
    }

    /// Changes task `id` with `f`, returning a copy of it afterwards.
    pub fn update(&mut self, id: &ScanId, f: impl FnOnce(&mut ScanTask)) -> Option<ScanTask> {
        let task = self.tasks.iter_mut().find(|t| &t.id == id)?;
        f(task);
        task.txns.truncate(MAX_TXNS);
        task.state.clamp();
        let task = task.clone();
        self.journal.touch(&task.id);
        Some(task)
    }

    /// Drops every finished task; returns how many went. The file is
    /// rewritten (compacted) at the next write.
    pub fn clear_finished(&mut self) -> usize {
        let before = self.tasks.len();
        let journal = &mut self.journal;
        self.tasks.retain(|t| {
            let keep = !t.state.finished();
            if !keep {
                journal.remove(t.id.clone());
            }
            keep
        });
        let gone = before - self.tasks.len();
        if gone > 0 {
            self.journal.rewrite = true;
        }
        gone
    }

    /// Marks every running task interrupted (HEXE is closing).
    pub fn interrupt_running(&mut self, now_ms: u64) {
        for t in &mut self.tasks {
            if !t.state.finished() {
                t.state = TaskState::Interrupted;
                t.ended_ms = Some(now_ms);
                self.journal.touch(&t.id);
            }
        }
    }

    /// Drops the oldest finished tasks past [`MAX_TASKS`]; returns how many.
    fn bound(&mut self) -> usize {
        let mut dropped = 0;
        while self.tasks.len() > MAX_TASKS {
            let Some(i) = self.tasks.iter().position(|t| t.state.finished()) else {
                break;
            };
            let gone = self.tasks.remove(i);
            self.journal.remove(gone.id);
            dropped += 1;
        }
        dropped
    }

    /// Newline-delimited JSON, one task per line, oldest first. Never larger
    /// than [`MAX_FILE`]: the oldest lines are left out of the file (not the
    /// book) rather than writing a file the next load sets aside whole.
    pub fn to_jsonl(&self) -> String {
        let budget = usize::try_from(MAX_FILE).unwrap_or(usize::MAX);
        let mut lines: Vec<String> = Vec::with_capacity(self.tasks.len());
        let mut total = 0usize;
        for t in self.tasks.iter().rev() {
            let Ok(line) = serde_json::to_string(&TaskRecord::from_task(t)) else {
                continue;
            };
            if line.len() > MAX_LINE {
                continue;
            }
            let len = line.len().saturating_add(1);
            if total.saturating_add(len) > budget {
                break;
            }
            total += len;
            lines.push(line);
        }
        let mut out = String::with_capacity(total);
        for line in lines.iter().rev() {
            out.push_str(line);
            out.push('\n');
        }
        out
    }

    /// Parses a `tasks.jsonl` (an append log). Hostile-safe: a line over
    /// [`MAX_LINE`], unparsable, of another format version or with a bad id
    /// is skipped and counted; a later record of the same id replaces the
    /// earlier one in place and a `gone` line removes it (both counted as
    /// superseded); every field is re-capped; a `running` task loads as
    /// `interrupted`. A load that skipped or dropped anything
    /// asks for a rewrite at the next write (so junk or a torn last line is
    /// never appended to). Never panics.
    pub fn from_jsonl_bytes(bytes: &[u8]) -> (Self, LoadReport) {
        let mut report = LoadReport::default();
        let mut slots: Vec<Option<ScanTask>> = Vec::new();
        let mut at: std::collections::HashMap<ScanId, usize> = std::collections::HashMap::new();
        for line in bytes.split(|b| *b == b'\n') {
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            if line.len() > MAX_LINE {
                report.skipped += 1;
                continue;
            }
            if let Ok(gone) = serde_json::from_slice::<GoneRecord>(line) {
                match ScanId::parse(&gone.gone).filter(|_| gone.v == FORMAT) {
                    Some(id) => {
                        if let Some(slot) = at.remove(&id).and_then(|i| slots.get_mut(i)) {
                            *slot = None;
                        }
                        report.superseded += 1;
                    }
                    None => report.skipped += 1,
                }
                continue;
            }
            let Ok(record) = serde_json::from_slice::<TaskRecord>(line) else {
                report.skipped += 1;
                continue;
            };
            let Some(task) = record.into_task() else {
                report.skipped += 1;
                continue;
            };
            match at.get(&task.id).and_then(|i| slots.get_mut(*i)) {
                Some(slot) => {
                    *slot = Some(task);
                    report.superseded += 1;
                }
                None => {
                    at.insert(task.id.clone(), slots.len());
                    slots.push(Some(task));
                }
            }
        }
        let mut tasks: Vec<ScanTask> = slots.into_iter().flatten().collect();
        for task in &mut tasks {
            if task.state == TaskState::Running {
                task.state = TaskState::Interrupted;
                report.interrupted += 1;
            }
        }
        let next_number = tasks
            .iter()
            .map(|t| t.number)
            .max()
            .map_or(1, |n| n.saturating_add(1));
        let mut book = Self {
            tasks,
            next_number,
            journal: Journal::default(),
        };
        report.dropped = book.bound();
        report.loaded = book.tasks.len();
        // Start clean: only a messy file is rewritten at the next write.
        book.journal = Journal {
            rewrite: report.skipped > 0 || report.dropped > 0,
            ..Journal::default()
        };
        (book, report)
    }
}

/// The URL-ish spelling of a target (`http://127.0.0.1:9000`).
pub fn target_text(target: &Target) -> String {
    target.to_string()
}

/// Parses an edited target: `http://host[:port]` or `https://host[:port]`
/// (a trailing `/` is allowed; a path, query or user info is refused).
pub fn parse_target(text: &str) -> Result<Target, String> {
    let text = text.trim();
    let (scheme, rest) = if let Some(r) = text.strip_prefix("http://") {
        (Scheme::Http, r)
    } else if let Some(r) = text.strip_prefix("https://") {
        (Scheme::Https, r)
    } else {
        return Err("start with http:// or https://".into());
    };
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    if rest.is_empty() {
        return Err("type a host".into());
    }
    if rest.contains(['/', '?', '#', '@']) || rest.len() > 260 {
        return Err("only scheme://host:port".into());
    }
    let (host, port) =
        parse_authority(rest.as_bytes(), scheme.default_port()).ok_or("not a host:port")?;
    if port == 0 {
        return Err("port 0 is not a port".into());
    }
    Ok(Target::new(scheme, host, port))
}

fn clamp_text(s: &str) -> String {
    if s.len() <= MAX_TEXT {
        return s.to_owned();
    }
    let mut end = MAX_TEXT;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &s[..end])
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// The current time in Unix milliseconds (task timestamps).
pub fn unix_ms() -> u64 {
    now_ms()
}

// ---------------------------------------------------------------------------
// The record (one JSON line)
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, Deserialize)]
struct TargetRecord {
    scheme: String,
    host: String,
    port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sni: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct CheckRecord {
    id: String,
    name: String,
    severity: Severity,
    /// Hex SHA-256 of `source`.
    digest: String,
    /// The TOML source as run (absent: not kept).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<String>,
    /// The `@file` payloads it resolved (base64), when it used one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    payloads: Option<Vec<String>>,
    /// The recipe it declared, resolved (when it declared one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recipe: Option<Recipe>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum RecipeRecord {
    CheckDefault,
    None,
    Named { name: String, recipe: Recipe },
}

/// A removed task in the append log (`{"v":1,"gone":"q-…"}`).
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GoneRecord {
    v: u32,
    gone: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct ParentRecord {
    id: String,
    number: u32,
}

#[derive(Debug, Serialize, Deserialize)]
struct TaskRecord {
    v: u32,
    id: String,
    number: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parent: Option<ParentRecord>,
    created_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ended_ms: Option<u64>,
    state: TaskState,
    requests_sent: usize,
    budget: usize,
    issues: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    worst: Option<Severity>,
    #[serde(default)]
    txns: Vec<i64>,
    target: TargetRecord,
    /// The base request (base64), when kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base: Option<String>,
    /// The variables the user wrote in `base`, as `[start, end]`; a record
    /// without them keeps every `{{name}}` of its base as text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    base_vars: Vec<[usize; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base_row: Option<i64>,
    point: InsertionPoint,
    check: CheckRecord,
    recipe: RecipeRecord,
    #[serde(default)]
    overrides: RunOverrides,
    /// The scan-time parameter values (SC5.a), secrets left out.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    params: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "TaskBy::is_operator")]
    by: TaskBy,
    #[serde(default, skip_serializing_if = "is_zero")]
    late: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    late_ms: Option<u64>,
    /// The stored-input tracer's plants (SC8.c): token, payload, plant row
    /// and time; never response bytes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    plants: Vec<super::tracer::PersistedPlant>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

fn hex(bytes: &[u8; 32]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 || !s.is_ascii() {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

impl TaskRecord {
    fn from_task(t: &ScanTask) -> Self {
        let spec = &t.spec;
        let base = spec
            .base
            .as_ref()
            .filter(|b| b.as_bytes().len() <= MAX_STORED_BASE)
            .map(|b| b64().encode(b.as_bytes()));
        let check = spec.check.as_ref();
        let payloads = check.filter(|c| c.payloads_from_file()).and_then(|c| {
            let total: usize = c.payloads().iter().map(Vec::len).sum();
            (total <= MAX_STORED_PAYLOADS)
                .then(|| c.payloads().iter().map(|p| b64().encode(p)).collect())
        });
        Self {
            v: FORMAT,
            id: t.id.as_str().to_owned(),
            number: t.number,
            parent: t.parent.as_ref().map(|p| ParentRecord {
                id: p.id.as_str().to_owned(),
                number: p.number,
            }),
            created_ms: t.created_ms,
            ended_ms: t.ended_ms,
            state: t.state.clone(),
            requests_sent: t.requests_sent,
            budget: t.budget,
            issues: t.issues,
            worst: t.worst,
            txns: t.txns.iter().take(MAX_TXNS).copied().collect(),
            target: TargetRecord {
                scheme: spec.target.scheme.as_str().to_owned(),
                host: spec.target.host.clone(),
                port: spec.target.port,
                sni: spec.target.sni_override.clone(),
            },
            base_vars: spec
                .base
                .as_ref()
                .filter(|_| base.is_some())
                .map(HttpMessage::variable_spans)
                .unwrap_or_default(),
            base,
            base_row: spec.base_row,
            point: spec.point.clone(),
            check: CheckRecord {
                id: spec.check_id.clone(),
                name: spec.check_name.clone(),
                severity: spec.check_severity,
                digest: hex(&spec.check_digest),
                source: check.map(|c| c.source_text().to_owned()),
                payloads,
                recipe: check.and_then(|c| c.recipe().cloned()),
            },
            recipe: match &spec.recipe {
                RecipeChoice::CheckDefault => RecipeRecord::CheckDefault,
                RecipeChoice::None => RecipeRecord::None,
                RecipeChoice::Named { name, recipe } => RecipeRecord::Named {
                    name: name.clone(),
                    recipe: recipe.clone(),
                },
            },
            overrides: spec.overrides,
            params: spec
                .params
                .iter()
                // Fail closed: without the check it ran, which parameter is
                // a secret is unknown, so none is written.
                // QA-2649: nor one whose name looks secret.
                .filter(|(name, _)| {
                    !super::params::secret_name(name)
                        && check.is_some_and(|c| {
                            !c.params().iter().any(|p| p.name == *name && p.secret)
                        })
                })
                .take(super::MAX_PARAMS)
                .map(|(name, value)| (name.to_owned(), String::from_utf8_lossy(value).into_owned()))
                .collect(),
            by: t.by,
            late: t.late,
            late_ms: t.late_ms,
            plants: t
                .plants
                .iter()
                .filter(|p| p.fits())
                .take(super::tracer::MAX_PLANTS)
                .cloned()
                .collect(),
        }
    }

    /// The task, or `None` when a field is unusable.
    fn into_task(self) -> Option<ScanTask> {
        if self.v != FORMAT || self.number == 0 {
            return None;
        }
        let id = ScanId::parse(&self.id)?;
        let parent = match self.parent {
            Some(p) => Some(ParentRef {
                id: ScanId::parse(&p.id)?,
                number: p.number,
            }),
            None => None,
        };
        let scheme = match self.target.scheme.as_str() {
            "http" => Scheme::Http,
            "https" => Scheme::Https,
            _ => return None,
        };
        // A stored host is shown in the task list and the form and dialled
        // on a rerun: visible ASCII only, no authority/path delimiters
        // (QA-1741; an IPv6 literal is kept without brackets).
        let host_ok = |h: &str| {
            !h.is_empty()
                && h.len() <= 255
                && h.bytes()
                    .all(|b| b.is_ascii_graphic() && !b"/?#@[]\\".contains(&b))
        };
        if !host_ok(&self.target.host) || self.target.port == 0 {
            return None;
        }
        let mut target = Target::new(scheme, self.target.host, self.target.port);
        target.sni_override = self.target.sni.filter(|s| host_ok(s));
        let base = match self.base {
            Some(text) => {
                let bytes = b64().decode(text.as_bytes()).ok()?;
                (bytes.len() <= MAX_STORED_BASE)
                    .then(|| HttpMessage::request(bytes).with_variable_spans(&self.base_vars))
            }
            None => None,
        };
        // The point must belong to the base request (rule 7); otherwise the
        // copy is unusable for a rerun and is dropped.
        let base = base.filter(|b| InsertionPoints::new(b, vec![self.point.clone()]).is_ok());
        let digest = unhex(&self.check.digest)?;
        let check = self.check.source.as_deref().and_then(|src| {
            let payloads = match self.check.payloads {
                Some(list) => {
                    let mut out = Vec::with_capacity(list.len().min(4096));
                    let mut total = 0usize;
                    for p in list {
                        let bytes = b64().decode(p.as_bytes()).ok()?;
                        total = total.saturating_add(bytes.len());
                        if total > MAX_STORED_PAYLOADS {
                            return None;
                        }
                        out.push(bytes);
                    }
                    Some(out)
                }
                None => None,
            };
            Check::from_stored(src, payloads, self.check.recipe)
                .ok()
                .filter(|c| c.id() == self.check.id && c.source_digest() == digest)
        });
        let recipe = match self.recipe {
            RecipeRecord::CheckDefault => RecipeChoice::CheckDefault,
            RecipeRecord::None => RecipeChoice::None,
            RecipeRecord::Named { name, recipe } => {
                if name.is_empty()
                    || name.len() > 128
                    || recipe
                        .build(
                            &crate::ops::OpRegistry::installed(),
                            crate::recipe::Profile::Payload,
                        )
                        .is_err()
                {
                    return None;
                }
                RecipeChoice::Named { name, recipe }
            }
        };
        self.overrides.validate().ok()?;
        if self.check.id.is_empty() || self.check.id.len() > 128 {
            return None;
        }
        let mut state = self.state;
        state.clamp();
        let spec = ScanSpec {
            target,
            base,
            base_row: self.base_row,
            point: self.point,
            check,
            check_id: self.check.id,
            check_name: clamp_text(&self.check.name),
            check_severity: self.check.severity,
            check_digest: digest,
            recipe,
            overrides: self.overrides,
            params: {
                // A hostile record keeps at most the bounded, one-line values.
                let mut params = super::CheckParams::new();
                for (name, value) in self.params.into_iter().take(super::MAX_PARAMS) {
                    let fine = !name.is_empty()
                        && name.len() <= 64
                        && value.len() <= super::MAX_PARAM_BYTES
                        && !value.bytes().any(|b| matches!(b, b'\r' | b'\n' | 0));
                    if fine {
                        params.set(name, value.into_bytes());
                    }
                }
                params
            },
            // SC8.b is not yet persisted to the task record; a reloaded task
            // replays as the default (anonymous) identity.
            identity: Identity::None,
        };
        let mut txns = self.txns;
        txns.truncate(MAX_TXNS);
        Some(ScanTask {
            id,
            number: self.number,
            parent,
            created_ms: self.created_ms,
            ended_ms: self.ended_ms,
            state,
            requests_sent: self.requests_sent,
            budget: self.budget,
            issues: self.issues,
            worst: self.worst,
            txns,
            spec: Arc::new(spec),
            by: self.by,
            late: self.late,
            late_ms: self.late_ms,
            // The watch (its planted labels) lives in memory only: after a
            // restart nothing listens any more (UX `scanner-oast.md` §9).
            listen_until_ms: None,
            plants: self
                .plants
                .into_iter()
                .filter(super::tracer::PersistedPlant::fits)
                .take(super::tracer::MAX_PLANTS)
                .collect(),
        })
    }
}
