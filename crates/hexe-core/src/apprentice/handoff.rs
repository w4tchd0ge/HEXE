//! Typed **handoffs** (AP1, `docs/ux/apprentice.md` §2): everything the
//! Apprentice hands the operator, as a record HEXE builds from a typed tool
//! result — never from model text.
//!
//! | Kind | Made from | States | Needs the operator while |
//! |---|---|---|---|
//! | [`Recipe`](HandoffKind::Recipe) | `cook_recipe` ok | `new`, `imported`, `dismissed` | `new` |
//! | [`Cast`](HandoffKind::Cast) | `propose_cast` ok (QC4) | `new`, `opened`, `dismissed` | `new` |
//! | [`Note`](HandoffKind::Note) | `add_note` ok | `quarantined`, `accepted`, `discarded` | `quarantined` |
//! | [`Send`](HandoffKind::Send) | `send_request` held for confirm | `pending`, `approved`, `sent`, `denied`, `expired` | `pending` |
//! | [`Check`](HandoffKind::Check) | `run_check` (held or not) | `pending`, `approved`, `ran`, `denied`, `expired` | `pending` |
//! | [`Refusal`](HandoffKind::Refusal) | any refused / failed tool call | `refused`, `dismissed` | never |
//! | [`Task`](HandoffKind::Task) | `task_start` ok (AP6) | `started`, `dismissed` | never |
//! | [`Memory`](HandoffKind::Memory) | `memory_write`/`memory_delete` (AP6) | `written`, `dismissed`; `review`: `proposed`, `accepted`, `discarded`, `expired` | `proposed` |
//!
//! *Needs me* is the unread dot: viewing never clears it, only a decision
//! does (§2), so there is no separate unread flag.
//!
//! A **Note** handoff only references its note ([`Payload::Note`]); the body
//! stays in the agent-notes layer ([`super::notes`]), the one source of truth.
//! A **Refusal** is written in HEXE's words and always says what exists
//! instead (built from the live ops registry / tool tables, [`refusal`]).
//!
//! The log ([`HandoffLog`]) is an `Arc`-shared, mutex-guarded vector with the
//! §2.1 bounds ([`MAX_KEPT`] kept, oldest finished first; past [`HARD_CAP`]
//! again only finished ones go). A handoff that still needs the operator, or
//! whose request is in flight, is never evicted (QA-1606): the note, the
//! confirm queue and the card would disagree. Pending/in-flight requests and
//! Note handoffs are bounded by their own layer (the confirm queue,
//! [`MAX_NOTES`]); when `new` recipes fill the rest of the hard cap, a new
//! Recipe or Refusal is refused and counted ([`HandoffLog::cap_refused`]),
//! never silently dropped. It is persisted as JSON lines
//! ([`HandoffLog::to_jsonl`] / [`HandoffLog::from_jsonl_bytes`]) next to the
//! notes; loading is hostile-safe (caps before allocation, a bad line is
//! skipped and counted) and a saved `pending` Send/Check loads as `expired`.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::notes::{NoteSource, NoteStatus, MAX_NOTES};
use super::role::Offer;
use super::tier::Tier;
use super::tools::{self, ToolError};
use crate::recipe::{self, Recipe};

/// Handoffs kept: past this the oldest **finished** one goes first.
pub const MAX_KEPT: usize = 500;
/// Hard cap: past this the oldest finished one goes; when none is finished a
/// new Recipe or Refusal is refused (never one that needs the operator goes).
pub const HARD_CAP: usize = 1000;
/// Longest share string a Recipe handoff carries; a longer one is a Refusal.
pub const MAX_SHARE: usize = 32 * 1024;
/// Longest `handoffs.jsonl` line read back.
pub const MAX_LINE: usize = 64 * 1024;
/// Largest `handoffs.jsonl` read back (a larger one is set aside, not read).
pub const MAX_FILE: u64 = 8 * 1024 * 1024;
/// Longest stored prompt ("Asked").
pub const MAX_PROMPT: usize = 4 * 1024;
/// Longest stored `about` line.
pub const MAX_ABOUT: usize = 512;
/// Most "Did" lines per handoff (the oldest go first).
pub const MAX_DID: usize = 8;
/// Longest "Did" detail.
pub const MAX_DID_DETAIL: usize = 256;
/// Longest client-originated name (tool, operation, check, point) stored.
pub const MAX_NAME: usize = 128;
/// Longest stored URL.
pub const MAX_URL: usize = 2 * 1024;
/// Longest stored refusal sentence.
pub const MAX_TEXT: usize = 512;
/// Most arguments stored per recipe step.
pub const MAX_STEP_ARGS: usize = 16;
/// Longest stored argument value (its compact JSON form).
pub const MAX_ARG_VALUE: usize = 256;
/// The fixed sample every Recipe card runs (a HEXE constant, never model text).
pub const SAMPLE: &str = "<script>";
/// Longest sample result stored (the run itself is capped at [`SAMPLE_RUN_CAP`]).
pub const MAX_SAMPLE_RESULT: usize = 1024;
/// Output cap of the sample run (every intermediate step).
pub const SAMPLE_RUN_CAP: usize = 64 * 1024;
/// Wall-clock budget of the sample run (checked between steps).
pub const SAMPLE_RUN_BUDGET: std::time::Duration = std::time::Duration::from_millis(250);
/// Most names listed in a refusal's "instead" line before `+N more`.
pub const MAX_INSTEAD: usize = 8;
/// Largest handoff id or confirm id read back (2^53, the JSON-safe integer
/// range): a hand-edited `u64::MAX` made the next id overflow (a panic in a
/// debug build) or saturate into duplicate ids, so one card's approval could
/// reach another request (QA-1600).
pub const MAX_ID: u64 = 1 << 53;
/// The handoff log's own drops kept for the cage view, newest last.
pub const MAX_CAP_EVENTS: usize = 50;

/// SHA-256 of `bytes`, lower-case hex: the digest a pending request's
/// approval names (QA-2350), so the bytes approved are the bytes shown.
pub fn request_digest(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

/// What kind of thing was handed over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandoffKind {
    /// A cooked recipe (`cook_recipe`).
    Recipe,
    /// A proposed Cast (`propose_cast`, QC4): opened in Quick Cast's
    /// configurator on the operator's key, never run or saved by itself.
    Cast,
    /// A quarantined agent note (`add_note`).
    Note,
    /// A Tier-2 request held for the operator's confirm (`send_request`).
    Send,
    /// A Tier-2 check (`run_check`).
    Check,
    /// A tool call HEXE refused or that failed.
    Refusal,
    /// A task thread the main agent started (`task_start`, AP6 §16).
    Task,
    /// A write to project memory (`memory_write` / `memory_delete`, AP6
    /// §14): a record in `on` mode, a proposal the operator accepts in
    /// `review` mode.
    Memory,
}

impl HandoffKind {
    /// The card's kind word (`Refused` for a refusal, §4.4).
    pub const fn label(self) -> &'static str {
        match self {
            Self::Recipe => "Recipe",
            Self::Cast => "Cast",
            Self::Note => "Note",
            Self::Send => "Send",
            Self::Check => "Check",
            Self::Refusal => "Refused",
            Self::Task => "Task",
            Self::Memory => "Memory",
        }
    }
}

/// Why a pending Send/Check was denied (the card says who, §4.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DenyReason {
    /// The operator denied it.
    User,
    /// The window was hidden while it waited (AP2).
    WindowHidden,
    /// The Apprentice was halted / the server stopped.
    Halted,
    /// HEXE quit.
    AppClosed,
    /// The confirm queue was full; the oldest pending was denied.
    QueueFull,
    /// Approved, but the scope cage dropped it before it left the box (the
    /// scope changed while it waited).
    Cage,
    /// The answer of the built-in driver that proposed it was stopped
    /// (AP6, design note §4.6).
    Stopped,
    /// The user left the Apprentice lens while it waited (AP3: a request
    /// only waits while a surface that shows it is open).
    LensLeft,
    /// The MCP client that asked for it closed its connection while it
    /// waited (CQ-10): nobody is left to take the answer.
    ClientGone,
    /// The MCP client queued more requests behind the held one than the
    /// server reads ahead, so its hang-up could no longer be noticed
    /// (QA-CQ3-1): a held send never waits unwatched.
    ClientBacklog,
}

impl DenyReason {
    /// The card's muted line (`denied by you`, `denied · halted`, …).
    pub const fn label(self) -> &'static str {
        match self {
            Self::User => "denied by you",
            Self::WindowHidden => "denied · window hidden",
            Self::Halted => "denied · halted",
            Self::AppClosed => "denied · app closed",
            Self::QueueFull => "denied · queue full",
            Self::Cage => "denied · the scope cage dropped it after approval",
            Self::Stopped => "denied · answer stopped",
            Self::LensLeft => "denied · lens left",
            Self::ClientGone => "denied · client disconnected",
            Self::ClientBacklog => "denied · client backlog",
        }
    }
}

/// Where a handoff is (§2's state set; which states a kind may take is
/// [`HandoffState::allowed_for`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "state", content = "reason")]
pub enum HandoffState {
    /// Recipe: not decided yet.
    New,
    /// Recipe: written to the library.
    Imported,
    /// Recipe or Refusal: put away.
    Dismissed,
    /// Note: awaiting review.
    Quarantined,
    /// Note: kept.
    Accepted,
    /// Note: rejected.
    Discarded,
    /// Send/Check: waiting in the confirm queue.
    Pending,
    /// Send/Check: approved; the send or run is under way (or the session ended
    /// before its result was recorded).
    Approved,
    /// Send: sent.
    Sent,
    /// Check: ran.
    Ran,
    /// Send/Check: denied (and why).
    Denied(DenyReason),
    /// Send/Check: the session ended while it was pending; nothing was sent and
    /// it can never be approved.
    Expired,
    /// Refusal: the call was refused.
    Refused,
    /// Task: the main agent started it (AP6).
    Started,
    /// Memory (`on` mode): written; the operator reviews afterwards.
    Written,
    /// Memory (`review` mode): proposed; the file changes only on accept.
    Proposed,
    /// Cast: opened in Quick Cast's configurator (QC4).
    Opened,
}

impl HandoffState {
    /// A short label (`new`, `quarantined`, `denied`, …).
    pub const fn label(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Imported => "imported",
            Self::Dismissed => "dismissed",
            Self::Quarantined => "quarantined",
            Self::Accepted => "accepted",
            Self::Discarded => "discarded",
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Sent => "sent",
            Self::Ran => "ran",
            Self::Denied(_) => "denied",
            Self::Expired => "expired",
            Self::Refused => "refused",
            Self::Started => "started",
            Self::Written => "written",
            Self::Proposed => "proposed",
            Self::Opened => "opened",
        }
    }

    /// Whether a decision of the operator still resolves it (the unread dot
    /// and every "N new" count, §2).
    pub const fn needs_me(self) -> bool {
        matches!(
            self,
            Self::New | Self::Quarantined | Self::Pending | Self::Proposed
        )
    }

    /// Whether `kind` may be in this state.
    pub const fn allowed_for(self, kind: HandoffKind) -> bool {
        match kind {
            HandoffKind::Recipe => matches!(self, Self::New | Self::Imported | Self::Dismissed),
            HandoffKind::Cast => matches!(self, Self::New | Self::Opened | Self::Dismissed),
            HandoffKind::Note => {
                matches!(self, Self::Quarantined | Self::Accepted | Self::Discarded)
            }
            HandoffKind::Send => matches!(
                self,
                Self::Pending | Self::Approved | Self::Sent | Self::Denied(_) | Self::Expired
            ),
            HandoffKind::Check => matches!(
                self,
                Self::Pending | Self::Approved | Self::Ran | Self::Denied(_) | Self::Expired
            ),
            HandoffKind::Refusal => matches!(self, Self::Refused | Self::Dismissed),
            HandoffKind::Task => matches!(self, Self::Started | Self::Dismissed),
            HandoffKind::Memory => matches!(
                self,
                Self::Written
                    | Self::Dismissed
                    | Self::Proposed
                    | Self::Accepted
                    | Self::Discarded
                    | Self::Expired
            ),
        }
    }

    /// The note review state a Note handoff mirrors.
    pub const fn from_note(status: NoteStatus) -> Self {
        match status {
            NoteStatus::Quarantined => Self::Quarantined,
            NoteStatus::Accepted => Self::Accepted,
            NoteStatus::Discarded => Self::Discarded,
        }
    }
}

/// What the operator asked, when HEXE knows it (an external MCP client keeps
/// its prompt to itself: then this is absent).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Asked {
    /// The prompt (at most [`MAX_PROMPT`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// The `about` references (at most [`MAX_ABOUT`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// The built-in driver's exchange that asked (AP6), so the window can
    /// group an exchange's cards; absent for an MCP client.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exchange: Option<u64>,
    /// The built-in driver's thread that asked (AP6 §16.6), so a card says
    /// `asked by main` or `asked by task #3 · …`; absent for an MCP client.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<ThreadRef>,
    /// The step of an autonomous run whose worker asked (Tier 3, QA-3081), in
    /// the planner's words (at most [`MAX_PROMPT`]); absent for anyone else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
}

/// Which thread of the built-in driver asked (AP6 §16.6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct ThreadRef {
    /// The thread id (`main`, `task-3`).
    pub id: String,
    /// Its title (at most [`MAX_NAME`]).
    pub title: String,
}

impl ThreadRef {
    /// `main`, or `task #3 · map the cart API`.
    pub fn label(&self) -> String {
        match self.id.strip_prefix("task-") {
            Some(n) if self.title.is_empty() => format!("task #{n}"),
            Some(n) => format!("task #{n} · {}", self.title),
            None => self.id.clone(),
        }
    }
}

/// One tool call that led to a handoff ("Did").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DidLine {
    /// The tool name (bounded; a refused unknown name is client text).
    pub tool: String,
    /// Whether the call succeeded.
    pub ok: bool,
    /// When (Unix milliseconds).
    pub at_unix_ms: u64,
    /// One muted detail HEXE built from the typed result.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

/// One argument of a recipe step, as `key=value` (value in compact JSON).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepArg {
    /// The argument key.
    pub key: String,
    /// Its value, compact JSON (strings unquoted), at most [`MAX_ARG_VALUE`].
    pub value: String,
}

/// One recipe step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepView {
    /// The operation id (`url-encode`).
    pub op: String,
    /// Its explicit arguments (at most [`MAX_STEP_ARGS`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<StepArg>,
    /// Whether the step is on.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

fn is_true(b: &bool) -> bool {
    *b
}

/// What the real engine made of [`SAMPLE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "result")]
pub enum SampleResult {
    /// Every step ran.
    Ok {
        /// The output, lossy UTF-8, at most [`MAX_SAMPLE_RESULT`] bytes.
        text: String,
        /// Whether the output was cut (or held non-UTF-8 bytes).
        #[serde(default)]
        truncated: bool,
    },
    /// The sample did not run (its blocking task was cancelled or panicked):
    /// the card is kept, without a sample (QA-1605).
    NotRun {
        /// Why, in HEXE's words.
        reason: String,
    },
    /// A step failed (`becomes  step 3 failed: <reason>`).
    Failed {
        /// 1-based step.
        step: usize,
        /// Its operation id.
        op: String,
        /// Why, in HEXE's words.
        reason: String,
    },
}

/// A cooked recipe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipePayload {
    /// The recipe name (validated by the recipe model, at most 80 chars).
    pub name: String,
    /// The steps, in order.
    pub steps: Vec<StepView>,
    /// The whole `hexe:transmutation:v1:` share string (at most [`MAX_SHARE`]).
    pub share: String,
    /// The sample (always [`SAMPLE`]).
    pub sample: String,
    /// The sample's result.
    pub result: SampleResult,
    /// The library file it was imported as, once imported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported_as: Option<String>,
}

/// A proposed Cast (QC4): HEXE's view of the validated Cast, built from
/// [`super::cast_tool::CastProposal`], never from model prose. The TOML is
/// validated again ([`crate::cast::Cast::from_toml`]) whenever the operator
/// opens it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CastPayload {
    /// The Cast's name (at most 80 characters).
    pub name: String,
    /// Its id (the slug).
    pub id: String,
    /// Why it suits the point, if the model said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rationale: Option<String>,
    /// Requests one run sends.
    pub requests: u64,
    /// The payload source in one line (`bytes 0x00–0xff`).
    pub payloads: String,
    /// The insert mode.
    pub insert: String,
    /// The encoding choice.
    pub encoding: String,
    /// The encode chain.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub encode: Vec<String>,
    /// The first payload, escaped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<String>,
    /// The last payload, escaped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<String>,
    /// The Cast as TOML (at most [`super::cast_tool::MAX_TOML`]).
    pub toml: String,
}

impl From<super::cast_tool::CastProposal> for CastPayload {
    fn from(p: super::cast_tool::CastProposal) -> Self {
        Self {
            name: p.name,
            id: p.id,
            rationale: p.rationale,
            requests: p.requests,
            payloads: p.payloads,
            insert: p.insert,
            encoding: p.encoding,
            encode: p.encode,
            first: p.first,
            last: p.last,
            toml: p.toml,
        }
    }
}

/// The cage's verdict on a request that reached a card (only requests the
/// cage let through can wait; a drop is a Refusal).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CageNote {
    /// In scope when it was proposed.
    InScope,
}

/// A send that went out after approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendResult {
    /// The response status, if one came back.
    #[serde(default)]
    pub status: Option<u16>,
    /// The history row it was recorded as.
    #[serde(default)]
    pub history_id: Option<i64>,
}

/// A Tier-2 send (method + URL only: no headers, no body, §2.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SendPayload {
    /// The request method.
    pub method: String,
    /// The absolute URL (bounded).
    pub url: String,
    /// Whether the method is state-changing.
    pub mutating: bool,
    /// The cage's verdict.
    pub cage: CageNote,
    /// The confirm-queue id while it waits (never valid after a restart).
    pub confirm_id: u64,
    /// What came back, once sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<SendResult>,
}

/// A run check's result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckResult {
    /// `matched` / `not_matched` / `inconclusive` / `not_applicable`.
    pub verdict: String,
    /// How many probes were sent.
    pub requests_sent: usize,
    /// The scan task the run is (QA-2402): the Check card's `[ Open task ]`
    /// goes to it in the Scanner (Jobs › scans).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<CheckTaskRef>,
}

/// The scan task an agent check ran as (QA-2402).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckTaskRef {
    /// The task id (`q-…`).
    pub id: String,
    /// Its number in the project's task list (`#3`).
    pub number: u32,
}

/// A Tier-2 check (check + point only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckPayload {
    /// The check id.
    pub check_id: String,
    /// The insertion point's name.
    pub point: String,
    /// The history row of the request under test.
    pub request_id: i64,
    /// The cage's verdict.
    pub cage: CageNote,
    /// The confirm-queue id when it was held for a confirm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm_id: Option<u64>,
    /// What the run found, once it ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<CheckResult>,
    /// The check's parameters as approved (SC5 §6: `name = value · …`, a
    /// secret as `•••`, values escaped and cut), `None` for a check that
    /// declares none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<String>,
}

/// What was refused, why, and what exists instead — HEXE's words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefusalPayload {
    /// The tool that was called (bounded; may be an unknown name).
    pub tool: String,
    /// The headline (`No operation named base32-encode`).
    pub what: String,
    /// Why, when the headline does not say it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// What exists instead (`HEXE has base64-encode, …`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instead: Option<String>,
    /// How many identical refusals in a row this folds (`×3`).
    #[serde(default = "one")]
    pub repeat: u32,
}

fn one() -> u32 {
    1
}

/// A task the main agent started (AP6 §16.2): which thread, what it works on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskPayload {
    /// The task's thread id (`task-3`).
    pub thread: String,
    /// Its title (at most [`MAX_NAME`]).
    pub title: String,
    /// The start of its brief (at most [`MAX_TEXT`]).
    pub prompt: String,
}

/// A write to project memory (AP6 §14.5): name, sizes, version and a line
/// diff summary. Never the content (that lives in the memory folder; a
/// `review` proposal's content is held by the engine until accepted).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryPayload {
    /// The file (`MEMORY.md`, `auth.md`).
    pub file: String,
    /// Bytes before (`None`: a new file).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes_before: Option<u64>,
    /// Bytes after (0 for a delete).
    pub bytes_after: u64,
    /// The version written (or proposed): a short content hash.
    pub version: String,
    /// Lines added.
    pub added: u32,
    /// Lines removed.
    pub removed: u32,
    /// The file was deleted (its last version is kept).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deleted: bool,
    /// Who wrote it (`main`).
    pub writer: String,
}

/// The typed thing handed over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Payload {
    /// A recipe card.
    Recipe(RecipePayload),
    /// A proposed Cast (QC4).
    Cast(CastPayload),
    /// A reference to a note in the agent-notes layer (never its body).
    Note {
        /// The note's id.
        note_id: u64,
    },
    /// A send card.
    Send(SendPayload),
    /// A check card.
    Check(CheckPayload),
    /// A refusal card.
    Refusal(RefusalPayload),
    /// A task the main agent started.
    Task(TaskPayload),
    /// A memory write (or proposal).
    Memory(MemoryPayload),
}

impl Payload {
    /// The kind this payload makes.
    pub const fn kind(&self) -> HandoffKind {
        match self {
            Self::Recipe(_) => HandoffKind::Recipe,
            Self::Cast(_) => HandoffKind::Cast,
            Self::Note { .. } => HandoffKind::Note,
            Self::Send(_) => HandoffKind::Send,
            Self::Check(_) => HandoffKind::Check,
            Self::Refusal(_) => HandoffKind::Refusal,
            Self::Task(_) => HandoffKind::Task,
            Self::Memory(_) => HandoffKind::Memory,
        }
    }
}

/// One handoff: attributed, timestamped, typed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handoff {
    /// Monotonic id within the project's handoff log.
    pub id: u64,
    /// Always the Apprentice (type-enforced attribution).
    pub source: NoteSource,
    /// Where it is.
    #[serde(flatten)]
    pub state: HandoffState,
    /// When it was made (Unix milliseconds).
    pub created_unix_ms: u64,
    /// When its state last changed.
    pub updated_unix_ms: u64,
    /// What was asked, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked: Option<Asked>,
    /// The tool calls that led to it (at most [`MAX_DID`]).
    #[serde(default)]
    pub did: Vec<DidLine>,
    /// What was handed over.
    pub payload: Payload,
}

impl Handoff {
    /// The handoff's kind.
    pub const fn kind(&self) -> HandoffKind {
        self.payload.kind()
    }

    /// Whether a decision of the operator still resolves it.
    pub const fn needs_me(&self) -> bool {
        self.state.needs_me()
    }

    /// The confirm-queue id of a pending Send/Check.
    pub fn confirm_id(&self) -> Option<u64> {
        match &self.payload {
            Payload::Send(s) => Some(s.confirm_id),
            Payload::Check(c) => c.confirm_id,
            _ => None,
        }
    }

    /// Re-applies every field cap (a hand-edited file within the line cap can
    /// still hold a field over its own cap).
    fn clamp_fields(&mut self) {
        if let Some(a) = &mut self.asked {
            a.prompt = a.prompt.as_deref().map(|p| clamp(p, MAX_PROMPT));
            a.about = a.about.as_deref().map(|p| clamp(p, MAX_ABOUT));
            a.step = a.step.as_deref().map(|p| clamp(p, MAX_PROMPT));
            if let Some(t) = &mut a.thread {
                t.id = clamp(&t.id, MAX_NAME);
                t.title = clamp(&t.title, MAX_NAME);
            }
        }
        if self.did.len() > MAX_DID {
            let extra = self.did.len() - MAX_DID;
            self.did.drain(..extra);
        }
        for d in &mut self.did {
            d.tool = clamp(&d.tool, MAX_NAME);
            d.detail = clamp(&d.detail, MAX_DID_DETAIL);
        }
        match &mut self.payload {
            Payload::Recipe(r) => {
                r.name = clamp(&r.name, MAX_NAME);
                r.steps.truncate(tools::MAX_RECIPE_STEPS);
                for s in &mut r.steps {
                    s.op = clamp(&s.op, MAX_NAME);
                    s.args.truncate(MAX_STEP_ARGS);
                    for a in &mut s.args {
                        a.key = clamp(&a.key, MAX_NAME);
                        a.value = clamp(&a.value, MAX_ARG_VALUE);
                    }
                }
                r.sample = clamp(&r.sample, MAX_SAMPLE_RESULT);
                match &mut r.result {
                    SampleResult::Ok { text, .. } => *text = clamp(text, MAX_SAMPLE_RESULT),
                    SampleResult::NotRun { reason } => *reason = clamp(reason, MAX_TEXT),
                    SampleResult::Failed { op, reason, .. } => {
                        *op = clamp(op, MAX_NAME);
                        *reason = clamp(reason, MAX_TEXT);
                    }
                }
                r.imported_as = r.imported_as.as_deref().map(|f| clamp(f, MAX_NAME));
            }
            Payload::Cast(c) => {
                c.name = clamp(&c.name, MAX_NAME);
                c.id = clamp(&c.id, MAX_NAME);
                c.rationale = c
                    .rationale
                    .as_deref()
                    .map(|r| clamp(r, super::cast_tool::MAX_RATIONALE * 4));
                c.payloads = clamp(&c.payloads, MAX_NAME);
                c.insert = clamp(&c.insert, MAX_NAME);
                c.encoding = clamp(&c.encoding, MAX_NAME);
                c.encode.truncate(crate::cast::MAX_ENCODE_STEPS);
                for e in &mut c.encode {
                    *e = clamp(e, MAX_NAME);
                }
                c.first = c.first.as_deref().map(|f| clamp(f, MAX_NAME));
                c.last = c.last.as_deref().map(|f| clamp(f, MAX_NAME));
                // A cut TOML would not parse: the card then says so when
                // opened, never runs a different Cast.
                c.toml = clamp(&c.toml, super::cast_tool::MAX_TOML);
            }
            Payload::Note { .. } => {}
            Payload::Send(s) => {
                s.method = clamp(&s.method, MAX_NAME);
                s.url = clamp(&s.url, MAX_URL);
            }
            Payload::Check(c) => {
                c.check_id = clamp(&c.check_id, MAX_NAME);
                c.point = clamp(&c.point, MAX_NAME);
                if let Some(r) = &mut c.result {
                    r.verdict = clamp(&r.verdict, MAX_NAME);
                }
            }
            Payload::Refusal(r) => {
                r.tool = clamp(&r.tool, MAX_NAME);
                r.what = clamp(&r.what, MAX_TEXT);
                r.why = r.why.as_deref().map(|w| clamp(w, MAX_TEXT));
                r.instead = r.instead.as_deref().map(|w| clamp(w, MAX_TEXT));
                r.repeat = r.repeat.max(1);
            }
            Payload::Task(t) => {
                t.thread = clamp(&t.thread, MAX_NAME);
                t.title = clamp(&t.title, MAX_NAME);
                t.prompt = clamp(&t.prompt, MAX_TEXT);
            }
            Payload::Memory(m) => {
                m.file = clamp(&m.file, MAX_NAME);
                m.version = clamp(&m.version, MAX_NAME);
                m.writer = clamp(&m.writer, MAX_NAME);
            }
        }
    }
}

/// A handoff not yet in the log (the log assigns id and time).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandoffDraft {
    /// Its first state (must be allowed for the payload's kind).
    pub state: HandoffState,
    /// What was asked, when known.
    pub asked: Option<Asked>,
    /// The call that made it.
    pub did: DidLine,
    /// What is handed over.
    pub payload: Payload,
}

impl HandoffDraft {
    /// A draft in the kind's first state, made by one call of `tool`.
    pub fn new(payload: Payload, tool: &str, ok: bool, detail: impl Into<String>) -> Self {
        let state = first_state(payload.kind());
        Self {
            state,
            asked: None,
            did: DidLine {
                tool: clamp(tool, MAX_NAME),
                ok,
                at_unix_ms: now_ms(),
                detail: clamp(&detail.into(), MAX_DID_DETAIL),
            },
            payload,
        }
    }

    /// The same in another first state.
    pub fn in_state(mut self, state: HandoffState) -> Self {
        self.state = state;
        self
    }

    /// A refusal draft.
    pub fn refusal(refusal: RefusalPayload) -> Self {
        let tool = refusal.tool.clone();
        let detail = refusal.what.clone();
        Self::new(Payload::Refusal(refusal), &tool, false, detail)
    }
}

/// The state a new handoff of `kind` starts in.
const fn first_state(kind: HandoffKind) -> HandoffState {
    match kind {
        HandoffKind::Recipe | HandoffKind::Cast => HandoffState::New,
        HandoffKind::Note => HandoffState::Quarantined,
        HandoffKind::Send | HandoffKind::Check => HandoffState::Pending,
        HandoffKind::Refusal => HandoffState::Refused,
        HandoffKind::Task => HandoffState::Started,
        HandoffKind::Memory => HandoffState::Written,
    }
}

/// Why a handoff could not be deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DeleteError {
    /// No handoff with that id.
    #[error("no such handoff")]
    NotFound,
    /// A pending Send/Check cannot be deleted (deny it first, §2.1).
    #[error("a pending request cannot be deleted · deny it first")]
    Pending,
    /// An approved Send/Check whose send or run is under way: deleting it
    /// would lose the result, so it is refused like a pending one.
    #[error("this request is being sent · wait for its result")]
    InFlight,
}

/// The cheap, shared view of every kept handoff, oldest first.
pub type HandoffList = Arc<[Arc<Handoff>]>;

/// What the handoff log itself let go of (the cage view lists them).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapEventKind {
    /// A new handoff refused at the hard cap (every kept one needed you).
    Refused,
    /// A kept handoff dropped to keep the cap.
    Dropped,
    /// A `handoffs.jsonl` line that could not be read when the log loaded.
    Skipped,
}

/// One of the handoff log's own drops: when, what kind, and what it was
/// (`#12 Recipe`, `line 7 · unreadable`); bounded to [`MAX_TEXT`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapEvent {
    /// When (Unix milliseconds).
    pub at_unix_ms: u64,
    /// Refused, dropped or skipped.
    pub kind: CapEventKind,
    /// What went.
    pub what: String,
}

/// What loading a `handoffs.jsonl` found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoadReport {
    /// Handoffs loaded.
    pub loaded: usize,
    /// Lines skipped (unparsable, oversized, invalid, duplicate).
    pub skipped: usize,
    /// Pending Send/Check records loaded as `expired`.
    pub expired: usize,
    /// Older handoffs dropped to the hard cap.
    pub dropped: usize,
}

/// Marks a Send/Check handoff **in flight** while the task that records its
/// result is alive (from the enqueue until the send or run resolves).
/// Dropping it — normally, or because that task was cancelled — ends the
/// mark; the handoff's state is not touched.
#[must_use = "the handoff is in flight only while the guard lives"]
pub struct InFlight {
    log: HandoffLog,
    id: u64,
}

impl std::fmt::Debug for InFlight {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InFlight").field("id", &self.id).finish()
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.log.lock().in_flight.remove(&self.id);
    }
}

type Observer = Arc<dyn Fn(&HandoffLog) + Send + Sync>;

/// The `Arc`-shared handoff log.
#[derive(Clone, Default)]
pub struct HandoffLog {
    inner: Arc<Mutex<LogInner>>,
    observer: Arc<Mutex<Option<Observer>>>,
    /// Serialises Recipe imports so one handoff is written at most once
    /// (QA-1607); held across the blocking write, hence a tokio mutex.
    imports: Arc<tokio::sync::Mutex<()>>,
}

#[derive(Default)]
struct LogInner {
    next_id: u64,
    items: Vec<Arc<Handoff>>,
    /// The last snapshot, rebuilt on the first read after a change.
    cached: Option<HandoffList>,
    /// Handoffs dropped at the hard cap this session (for the toast).
    cap_dropped: u64,
    /// New handoffs refused at the hard cap this session (every other kept
    /// one needed the operator; for the toast).
    cap_refused: u64,
    /// Handoffs whose result-recording task is alive ([`InFlight`]).
    in_flight: HashSet<u64>,
    /// The newest refused / dropped / skipped events (at most
    /// [`MAX_CAP_EVENTS`]), shared as built at the last change.
    events: Arc<[CapEvent]>,
}

impl std::fmt::Debug for HandoffLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HandoffLog").finish_non_exhaustive()
    }
}

impl HandoffLog {
    /// An empty log.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the callback run after every change (outside the lock): the engine
    /// schedules a coalesced write there.
    pub fn set_observer(&self, observer: impl Fn(&HandoffLog) + Send + Sync + 'static) {
        *self
            .observer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::new(observer));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, LogInner> {
        // A poisoned lock only means a prior panic mid-change; keep serving.
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn changed(&self) {
        let observer = self
            .observer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if let Some(f) = observer {
            f(self);
        }
    }

    /// Adds a handoff, applying the caps and the bounds; returns its id. A
    /// refusal identical to the newest handoff folds into it (`×N`). A record
    /// the hard cap refused ([`try_record`](Self::try_record) is `None`) still
    /// consumes its id, which then names no handoff.
    pub fn record(&self, draft: HandoffDraft) -> u64 {
        match self.record_inner(draft) {
            Ok(id) | Err(id) => id,
        }
    }

    /// [`record`](Self::record), but `None` when the hard cap refused it
    /// (counted in [`cap_refused`](Self::cap_refused)). A Send/Check or a
    /// Note is never refused: the confirm queue and the notes layer bound
    /// them, and their counterpart already exists.
    pub fn try_record(&self, draft: HandoffDraft) -> Option<u64> {
        self.record_inner(draft).ok()
    }

    fn record_inner(&self, draft: HandoffDraft) -> Result<u64, u64> {
        let out = {
            let mut g = self.lock();
            let out = g.record(draft);
            g.cached = None;
            out
        };
        self.changed();
        out
    }

    /// Every kept handoff, oldest first (cheap: an `Arc` clone after the first
    /// read following a change).
    pub fn snapshot(&self) -> HandoffList {
        let mut g = self.lock();
        if let Some(c) = &g.cached {
            return c.clone();
        }
        let list: HandoffList = g.items.iter().cloned().collect();
        g.cached = Some(list.clone());
        list
    }

    /// One handoff.
    pub fn get(&self, id: u64) -> Option<Arc<Handoff>> {
        self.lock().items.iter().find(|h| h.id == id).cloned()
    }

    /// How many handoffs need the operator.
    pub fn needs_me(&self) -> usize {
        self.lock().items.iter().filter(|h| h.needs_me()).count()
    }

    /// How many handoffs the hard cap dropped this session.
    pub fn cap_dropped(&self) -> u64 {
        self.lock().cap_dropped
    }

    /// How many new handoffs the hard cap refused this session (every kept
    /// one still needed the operator, QA-1606).
    pub fn cap_refused(&self) -> u64 {
        self.lock().cap_refused
    }

    /// The newest refused, dropped and skipped events, oldest first (at most
    /// [`MAX_CAP_EVENTS`]; an `Arc` clone).
    pub fn cap_events(&self) -> Arc<[CapEvent]> {
        self.lock().events.clone()
    }

    /// Marks handoff `id` in flight until the guard drops (the Send/Check's
    /// waiting task holds it): an approved one is then neither deleted nor
    /// evicted, so its result is never lost.
    pub fn in_flight(&self, id: u64) -> InFlight {
        self.lock().in_flight.insert(id);
        InFlight {
            log: self.clone(),
            id,
        }
    }

    /// Takes the import lock, held across one Recipe import so two imports
    /// of one handoff never both write (QA-1607). The guard owns the lock.
    pub async fn lock_imports(&self) -> tokio::sync::OwnedMutexGuard<()> {
        self.imports.clone().lock_owned().await
    }

    /// The largest confirm-queue id any kept handoff names (a restarted
    /// queue continues past it, so an old id can never name a new request).
    pub fn max_confirm_id(&self) -> u64 {
        self.lock()
            .items
            .iter()
            .filter_map(|h| h.confirm_id())
            .max()
            .unwrap_or(0)
    }

    /// Applies `f` to handoff `id`; keeps the change only if `f` returns true
    /// and the resulting state is allowed for its kind. Returns whether it
    /// changed.
    fn update(&self, id: u64, f: impl FnOnce(&mut Handoff) -> bool) -> bool {
        let changed = {
            let mut g = self.lock();
            let Some(slot) = g.items.iter_mut().find(|h| h.id == id) else {
                return false;
            };
            let mut next = Handoff::clone(slot);
            if !f(&mut next) || !next.state.allowed_for(next.kind()) {
                return false;
            }
            next.updated_unix_ms = now_ms();
            *slot = Arc::new(next);
            g.cached = None;
            true
        };
        if changed {
            self.changed();
        }
        changed
    }

    /// Recipe `new` → `imported` (as `file_name`).
    pub fn mark_imported(&self, id: u64, file_name: &str) -> bool {
        self.update(id, |h| match (&mut h.payload, h.state) {
            (Payload::Recipe(r), HandoffState::New) => {
                r.imported_as = Some(clamp(file_name, MAX_NAME));
                h.state = HandoffState::Imported;
                true
            }
            _ => false,
        })
    }

    /// Cast `new` → `opened`: the operator opened it in Quick Cast (QC4).
    /// An opened one stays opened (it can be opened again).
    pub fn mark_cast_opened(&self, id: u64) -> bool {
        self.update(id, |h| {
            if h.kind() == HandoffKind::Cast && h.state == HandoffState::New {
                h.state = HandoffState::Opened;
                true
            } else {
                false
            }
        })
    }

    /// Recipe or Cast `new` (a Cast also `opened`) / Refusal `refused` →
    /// `dismissed`.
    pub fn dismiss(&self, id: u64) -> bool {
        self.update(id, |h| match h.state {
            HandoffState::New
            | HandoffState::Opened
            | HandoffState::Refused
            | HandoffState::Started
            | HandoffState::Written => {
                h.state = HandoffState::Dismissed;
                true
            }
            _ => false,
        })
    }

    /// Resolves a `proposed` Memory handoff (`review` mode): `accepted` once
    /// the engine wrote the file, `discarded` when the operator said no,
    /// `expired` when the proposal can no longer apply. Returns whether it
    /// was proposed.
    pub fn resolve_memory(&self, id: u64, to: HandoffState) -> bool {
        if !matches!(
            to,
            HandoffState::Accepted | HandoffState::Discarded | HandoffState::Expired
        ) {
            return false;
        }
        self.update(id, |h| {
            if h.kind() == HandoffKind::Memory && h.state == HandoffState::Proposed {
                h.state = to;
                true
            } else {
                false
            }
        })
    }

    /// Mirrors a note's review state into its Note handoff(s).
    pub fn sync_note(&self, note_id: u64, status: NoteStatus) -> bool {
        let ids: Vec<u64> = self
            .lock()
            .items
            .iter()
            .filter(|h| matches!(h.payload, Payload::Note { note_id: n } if n == note_id))
            .map(|h| h.id)
            .collect();
        let mut any = false;
        for id in ids {
            any |= self.update(id, |h| {
                let next = HandoffState::from_note(status);
                if h.state == next {
                    return false;
                }
                h.state = next;
                true
            });
        }
        any
    }

    /// The Note handoff for `note_id`, if kept.
    pub fn for_note(&self, note_id: u64) -> Option<Arc<Handoff>> {
        self.lock()
            .items
            .iter()
            .find(|h| matches!(h.payload, Payload::Note { note_id: n } if n == note_id))
            .cloned()
    }

    /// Removes the Note handoff(s) of a deleted note.
    pub fn remove_note(&self, note_id: u64) -> bool {
        let removed = {
            let mut g = self.lock();
            let before = g.items.len();
            g.items
                .retain(|h| !matches!(h.payload, Payload::Note { note_id: n } if n == note_id));
            let removed = g.items.len() != before;
            if removed {
                g.cached = None;
            }
            removed
        };
        if removed {
            self.changed();
        }
        removed
    }

    /// Drops Note handoffs whose note no longer exists and mirrors the review
    /// state of the rest (`notes` = every note's id and state). Run at load.
    pub fn reconcile_notes(&self, notes: &[(u64, NoteStatus)]) {
        let changed = {
            let mut g = self.lock();
            let mut changed = false;
            g.items.retain(|h| match h.payload {
                Payload::Note { note_id } => {
                    let keep = notes.iter().any(|(id, _)| *id == note_id);
                    changed |= !keep;
                    keep
                }
                _ => true,
            });
            for slot in g.items.iter_mut() {
                if let Payload::Note { note_id } = slot.payload {
                    if let Some((_, status)) = notes.iter().find(|(id, _)| *id == note_id) {
                        let want = HandoffState::from_note(*status);
                        if slot.state != want {
                            Arc::make_mut(slot).state = want;
                            changed = true;
                        }
                    }
                }
            }
            if changed {
                g.cached = None;
            }
            changed
        };
        if changed {
            self.changed();
        }
    }

    /// A pending Send/Check was approved: `pending` → `approved`.
    pub fn approve(&self, id: u64) -> bool {
        self.update(id, |h| {
            if h.state != HandoffState::Pending {
                return false;
            }
            h.state = HandoffState::Approved;
            true
        })
    }

    /// A pending (or approved-then-caged) Send/Check was denied.
    pub fn deny(&self, id: u64, reason: DenyReason) -> bool {
        self.update(id, |h| {
            if !matches!(h.state, HandoffState::Pending | HandoffState::Approved) {
                return false;
            }
            h.state = HandoffState::Denied(reason);
            true
        })
    }

    /// An approved Send went out: `approved` → `sent`.
    pub fn finish_send(&self, id: u64, result: SendResult) -> bool {
        self.update(id, |h| match (&mut h.payload, h.state) {
            (Payload::Send(s), HandoffState::Approved) => {
                s.result = Some(result);
                h.state = HandoffState::Sent;
                h.did.push(DidLine {
                    tool: "send_request".into(),
                    ok: true,
                    at_unix_ms: now_ms(),
                    detail: match result.status {
                        Some(code) => format!("sent · {code}"),
                        None => "sent · no response".into(),
                    },
                });
                trim_did(&mut h.did);
                true
            }
            _ => false,
        })
    }

    /// An approved Check ran: `approved` → `ran`.
    pub fn finish_check(&self, id: u64, result: CheckResult) -> bool {
        self.update(id, |h| match (&mut h.payload, h.state) {
            (Payload::Check(c), HandoffState::Approved) => {
                h.did.push(DidLine {
                    tool: "run_check".into(),
                    ok: true,
                    at_unix_ms: now_ms(),
                    detail: clamp(
                        &format!("{} · {} request(s)", result.verdict, result.requests_sent),
                        MAX_DID_DETAIL,
                    ),
                });
                trim_did(&mut h.did);
                c.result = Some(result);
                h.state = HandoffState::Ran;
                true
            }
            _ => false,
        })
    }

    /// Deletes one handoff. A pending one is refused, and so is an approved
    /// one whose send or run is in flight. Returns the note id of a
    /// deleted Note handoff (the caller deletes the note too, §2.1).
    pub fn delete(&self, id: u64) -> Result<Option<u64>, DeleteError> {
        let note = {
            let mut g = self.lock();
            let pos = g
                .items
                .iter()
                .position(|h| h.id == id)
                .ok_or(DeleteError::NotFound)?;
            let h = g.items.get(pos).ok_or(DeleteError::NotFound)?;
            if h.state == HandoffState::Pending {
                return Err(DeleteError::Pending);
            }
            if is_busy(&g.in_flight, h) {
                return Err(DeleteError::InFlight);
            }
            let note = match h.payload {
                Payload::Note { note_id } => Some(note_id),
                _ => None,
            };
            g.items.remove(pos);
            g.cached = None;
            note
        };
        self.changed();
        Ok(note)
    }

    /// Deletes every finished handoff (none that needs the operator; never a
    /// pending or in-flight one). Returns the note ids of deleted Note
    /// handoffs.
    pub fn delete_finished(&self) -> Vec<u64> {
        let (notes, any) = {
            let mut guard = self.lock();
            let g = &mut *guard;
            let mut notes = Vec::new();
            let before = g.items.len();
            let in_flight = &g.in_flight;
            g.items.retain(|h| {
                if h.needs_me() || is_busy(in_flight, h) {
                    return true;
                }
                if let Payload::Note { note_id } = h.payload {
                    notes.push(note_id);
                }
                false
            });
            let any = g.items.len() != before;
            if any {
                g.cached = None;
            }
            (notes, any)
        };
        if any {
            self.changed();
        }
        notes
    }

    /// Newline-delimited JSON, one handoff per line, oldest first. Never
    /// larger than [`MAX_FILE`]: the oldest lines are left out of the file
    /// (not the log) rather than writing a file the next load sets aside
    /// whole (QA-1602). Serialises outside the lock.
    pub fn to_jsonl(&self) -> String {
        let items: Vec<Arc<Handoff>> = self.lock().items.clone();
        let budget = usize::try_from(MAX_FILE).unwrap_or(usize::MAX);
        let mut lines: Vec<String> = Vec::with_capacity(items.len());
        let mut total = 0usize;
        for h in items.iter().rev() {
            // In-memory structs always serialise; never panic — skip instead.
            let Ok(line) = serde_json::to_string(&**h) else {
                continue;
            };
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

    /// Parses a `handoffs.jsonl`. Hostile-safe: a line over [`MAX_LINE`],
    /// unparsable, of an invalid kind/state pair or a duplicate id is skipped
    /// and counted; every field is re-capped; a `pending` Send or Check loads
    /// as `expired` and so can never be approved; past [`HARD_CAP`] the
    /// oldest finished go first, then the oldest `new` recipes; a quarantined
    /// Note handoff stays while the notes layer can still hold its note
    /// (QA-1606). Never panics.
    pub fn from_jsonl_bytes(bytes: &[u8]) -> (Self, LoadReport) {
        let mut report = LoadReport::default();
        let mut items: Vec<Handoff> = Vec::new();
        // A set, not a scan of `items`: an 8 MiB file holds ~60k short lines
        // and the quadratic duplicate check stalled the engine start (QA-1601).
        let mut seen = std::collections::HashSet::new();
        let mut skipped: Vec<CapEvent> = Vec::new();
        let at = now_ms();
        let mut skip = |n: usize, why: &str| {
            if skipped.len() == MAX_CAP_EVENTS {
                skipped.remove(0);
            }
            skipped.push(CapEvent {
                at_unix_ms: at,
                kind: CapEventKind::Skipped,
                what: format!("line {} · {why}", n.saturating_add(1)),
            });
        };
        for (n, line) in bytes.split(|b| *b == b'\n').enumerate() {
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            if line.len() > MAX_LINE {
                report.skipped += 1;
                skip(n, "oversized");
                continue;
            }
            let Ok(mut h) = serde_json::from_slice::<Handoff>(line) else {
                report.skipped += 1;
                skip(n, "unreadable");
                continue;
            };
            if !h.state.allowed_for(h.kind())
                || h.id > MAX_ID
                || h.confirm_id().is_some_and(|c| c > MAX_ID)
            {
                report.skipped += 1;
                skip(n, "invalid");
                continue;
            }
            if !seen.insert(h.id) {
                report.skipped += 1;
                skip(n, "duplicate id");
                continue;
            }
            h.clamp_fields();
            // A memory proposal's content lived in the session that made it:
            // like a pending send, it can never be accepted after a restart.
            if matches!(h.state, HandoffState::Pending | HandoffState::Proposed) {
                h.state = HandoffState::Expired;
                report.expired += 1;
            }
            items.push(h);
        }
        items.sort_by_key(|h| h.id);
        // Past every id read (a dropped one included), so no id is reused.
        // Every id read is at most MAX_ID, so this never saturates.
        let next_id = items
            .iter()
            .map(|h| h.id)
            .max()
            .map_or(0, |m| m.saturating_add(1));
        let mut inner = LogInner {
            next_id,
            items: items.into_iter().map(Arc::new).collect(),
            events: skipped.into(),
            ..LogInner::default()
        };
        report.dropped = inner.bound_loaded();
        report.loaded = inner.items.len();
        let log = Self {
            inner: Arc::new(Mutex::new(inner)),
            observer: Arc::default(),
            imports: Arc::default(),
        };
        (log, report)
    }
}

/// Whether `h` is a Send/Check whose result-recording task is alive.
fn is_busy(in_flight: &HashSet<u64>, h: &Handoff) -> bool {
    matches!(h.state, HandoffState::Pending | HandoffState::Approved) && in_flight.contains(&h.id)
}

impl LogInner {
    /// Whether the bounds may drop `h`: it is finished (needs nobody) and no
    /// task is about to record its result.
    fn evictable(&self, h: &Handoff) -> bool {
        !h.needs_me() && !is_busy(&self.in_flight, h)
    }

    /// Whether `h` is outside the hard cap's count because its own layer
    /// bounds it: a pending or in-flight request (the confirm queue) or a
    /// quarantined Note (the notes layer; see [`Self::trim_stale_notes`]).
    fn exempt(&self, h: &Handoff) -> bool {
        h.state == HandoffState::Pending
            || is_busy(&self.in_flight, h)
            || (h.kind() == HandoffKind::Note && h.state == HandoffState::Quarantined)
    }

    /// Handoffs the hard cap counts.
    fn capped_len(&self) -> usize {
        self.items.iter().filter(|h| !self.exempt(h)).count()
    }

    /// Note handoffs past [`MAX_NOTES`]: the notes layer keeps only the newest
    /// [`MAX_NOTES`] notes, so the handoffs of older note ids name a note that
    /// is gone and may go. Returns how many went.
    /// Keeps `what` as the newest cap event (the oldest goes past
    /// [`MAX_CAP_EVENTS`]).
    fn note_event(&mut self, kind: CapEventKind, what: String) {
        let skip = (self.events.len() + 1).saturating_sub(MAX_CAP_EVENTS);
        let event = CapEvent {
            at_unix_ms: now_ms(),
            kind,
            what: clamp(&what, MAX_TEXT),
        };
        self.events = self
            .events
            .iter()
            .skip(skip)
            .cloned()
            .chain(std::iter::once(event))
            .collect();
    }

    fn trim_stale_notes(&mut self) -> usize {
        let mut ids: Vec<u64> = self
            .items
            .iter()
            .filter_map(|h| match h.payload {
                Payload::Note { note_id } => Some(note_id),
                _ => None,
            })
            .collect();
        if ids.len() <= MAX_NOTES {
            return 0;
        }
        ids.sort_unstable();
        let Some(&keep_from) = ids.get(ids.len() - MAX_NOTES) else {
            return 0;
        };
        let before = self.items.len();
        self.items
            .retain(|h| !matches!(h.payload, Payload::Note { note_id } if note_id < keep_from));
        before - self.items.len()
    }

    /// The load-time bound: stale Note handoffs, then the oldest finished,
    /// then (only a hand-edited file gets here) the oldest counted ones.
    /// Returns how many went.
    fn bound_loaded(&mut self) -> usize {
        let before = self.items.len();
        self.trim_stale_notes();
        let mut excess = self.capped_len().saturating_sub(HARD_CAP);
        if excess > 0 {
            // One pass per rule, oldest first (an 8 MiB file holds ~60k lines:
            // never a removal per line, QA-1601).
            let mut drop = vec![false; self.items.len()];
            for pass in 0..2 {
                for (i, h) in self.items.iter().enumerate() {
                    if excess == 0 {
                        break;
                    }
                    let pick = if pass == 0 {
                        self.evictable(h)
                    } else {
                        !self.exempt(h)
                    };
                    if pick && !drop.get(i).copied().unwrap_or(true) {
                        if let Some(d) = drop.get_mut(i) {
                            *d = true;
                        }
                        excess -= 1;
                    }
                }
            }
            let mut flags = drop.into_iter();
            self.items.retain(|_| !flags.next().unwrap_or(false));
        }
        before - self.items.len()
    }

    /// Records a draft: `Ok(id)` when kept, `Err(id)` when the hard cap
    /// refused it (the id is consumed and names nothing).
    fn record(&mut self, draft: HandoffDraft) -> Result<u64, u64> {
        let now = now_ms();
        // Fold a refusal identical to the newest handoff (§2: `×3`).
        if let Payload::Refusal(new) = &draft.payload {
            if let Some(last) = self.items.last_mut() {
                if let (Payload::Refusal(old), HandoffState::Refused) = (&last.payload, last.state)
                {
                    if old.tool == new.tool
                        && old.what == new.what
                        && old.why == new.why
                        && old.instead == new.instead
                    {
                        let h = Arc::make_mut(last);
                        if let Payload::Refusal(r) = &mut h.payload {
                            r.repeat = r.repeat.saturating_add(1);
                        }
                        h.did.push(draft.did);
                        trim_did(&mut h.did);
                        h.updated_unix_ms = now;
                        return Ok(h.id);
                    }
                }
            }
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let kind = draft.payload.kind();
        let state = if draft.state.allowed_for(kind) {
            draft.state
        } else {
            first_state(kind)
        };
        let mut h = Handoff {
            id,
            source: NoteSource::Apprentice,
            state,
            created_unix_ms: now,
            updated_unix_ms: now,
            asked: draft.asked,
            did: vec![draft.did],
            payload: draft.payload,
        };
        h.clamp_fields();
        // A handoff whose line the next load would skip (JSON escaping blows a
        // capped field up to 6×; 100 steps of capped arguments pass 64 KiB) is
        // a refusal now, not a card silently lost on restart (QA-1602).
        if serde_json::to_string(&h).map_or(true, |l| l.len() > MAX_LINE) {
            let kind = h.kind();
            let tool = h.did.first().map(|d| d.tool.clone()).unwrap_or_default();
            h.state = HandoffState::Refused;
            h.payload = Payload::Refusal(RefusalPayload {
                tool,
                what: format!("The {} is too large to hand over", kind.label()),
                why: None,
                instead: Some("Ask for a smaller one with fewer or shorter steps.".into()),
                repeat: 1,
            });
        }
        self.items.push(Arc::new(h));
        if self.enforce_bounds(id) {
            Ok(id)
        } else {
            Err(id)
        }
    }

    /// §2.1: past [`MAX_KEPT`] the oldest finished go; past [`HARD_CAP`]
    /// (counting what [`Self::exempt`] leaves) the oldest finished go too.
    /// A handoff that needs the operator or is in flight is never dropped
    /// (QA-1606): when only those are left, the newest handoff (`newest`) is
    /// refused instead — unless it is exempt, whose own layer bounds it.
    /// Returns whether `newest` was kept.
    fn enforce_bounds(&mut self, newest: u64) -> bool {
        // The soft bound never takes the new one: only the hard cap may refuse
        // it, and that is counted.
        while self.items.len() > MAX_KEPT {
            let Some(pos) = self
                .items
                .iter()
                .position(|h| h.id != newest && self.evictable(h))
            else {
                break;
            };
            self.items.remove(pos);
        }
        let stale = self.trim_stale_notes();
        self.cap_dropped = self.cap_dropped.saturating_add(stale as u64);
        if stale > 0 {
            let what = if stale == 1 {
                "the oldest Note handoff".to_owned()
            } else {
                format!("the {stale} oldest Note handoffs")
            };
            self.note_event(CapEventKind::Dropped, what);
        }
        let mut capped = self.capped_len();
        while capped > HARD_CAP {
            let Some(pos) = self.items.iter().position(|h| self.evictable(h)) else {
                break;
            };
            let gone = self.items.remove(pos);
            let what = format!("#{} {}", gone.id, gone.kind().label());
            if gone.id == newest {
                // Only the new (finished) one was left to drop: refused.
                self.cap_refused = self.cap_refused.saturating_add(1);
                self.note_event(CapEventKind::Refused, what);
                return false;
            }
            capped -= 1;
            self.cap_dropped = self.cap_dropped.saturating_add(1);
            self.note_event(CapEventKind::Dropped, what);
        }
        if capped > HARD_CAP {
            if let Some(pos) = self
                .items
                .iter()
                .rposition(|h| h.id == newest && !self.exempt(h))
            {
                let gone = self.items.remove(pos);
                self.cap_refused = self.cap_refused.saturating_add(1);
                let what = format!("#{} {}", gone.id, gone.kind().label());
                self.note_event(CapEventKind::Refused, what);
                return false;
            }
        }
        true
    }
}

fn trim_did(did: &mut Vec<DidLine>) {
    if did.len() > MAX_DID {
        let extra = did.len() - MAX_DID;
        did.drain(..extra);
    }
}

// ---------------------------------------------------------------------------
// Builders: recipe card and refusals (HEXE's words, from the live registries)
// ---------------------------------------------------------------------------

/// Builds the Recipe card for a cooked share string: decodes it (size-capped
/// before decoding), lists the steps and runs [`SAMPLE`] through the real
/// engine within [`SAMPLE_RUN_CAP`] / [`SAMPLE_RUN_BUDGET`]. A share over
/// [`MAX_SHARE`] or one that does not decode is a refusal, not a card.
pub fn recipe_card(share: &str) -> Result<RecipePayload, RefusalPayload> {
    let (mut card, recipe) = unsampled_card(share)?;
    card.result = run_sample(&recipe);
    Ok(card)
}

/// [`recipe_card`] for async callers (the MCP connection task): the bounded
/// sample run goes to the blocking pool, never a runtime worker (QA-1605). A
/// cancelled or panicked sample task leaves the card without a sample
/// ([`SampleResult::NotRun`]) — never a failed tool call.
pub async fn recipe_card_off_thread(share: &str) -> Result<RecipePayload, RefusalPayload> {
    let (mut card, recipe) = unsampled_card(share)?;
    card.result = sample_off_thread(move || run_sample(&recipe)).await;
    Ok(card)
}

/// Runs `sample` on the blocking pool (inline without a tokio runtime); a
/// task that is cancelled or panics yields [`SampleResult::NotRun`].
pub async fn sample_off_thread(
    sample: impl FnOnce() -> SampleResult + Send + 'static,
) -> SampleResult {
    match tokio::runtime::Handle::try_current() {
        Ok(rt) => rt
            .spawn_blocking(sample)
            .await
            .unwrap_or_else(|_| SampleResult::NotRun {
                reason: "the sample run did not finish".into(),
            }),
        Err(_) => sample(),
    }
}

/// The card without its sample result (decoded, size-capped first) and the
/// decoded recipe the sample runs through.
fn unsampled_card(share: &str) -> Result<(RecipePayload, Recipe), RefusalPayload> {
    if share.len() > MAX_SHARE {
        return Err(RefusalPayload {
            tool: "cook_recipe".into(),
            what: format!(
                "The recipe is too large to hand over ({} chars, at most {MAX_SHARE})",
                share.len()
            ),
            why: None,
            instead: Some("Cook it with fewer or smaller steps.".into()),
            repeat: 1,
        });
    }
    let recipe = recipe::share::decode_recipe(share).map_err(|e| RefusalPayload {
        tool: "cook_recipe".into(),
        what: "HEXE could not read back the recipe it cooked".into(),
        why: Some(clamp(&e.to_string(), MAX_TEXT)),
        instead: None,
        repeat: 1,
    })?;
    let steps = recipe.operations.iter().map(step_view).collect();
    let card = RecipePayload {
        name: clamp(&recipe.name, MAX_NAME),
        steps,
        share: share.to_owned(),
        sample: SAMPLE.to_owned(),
        result: SampleResult::NotRun {
            reason: "the sample has not run".into(),
        },
        imported_as: None,
    };
    Ok((card, recipe))
}

fn step_view(op: &recipe::RecipeOp) -> StepView {
    // A secret argument (a key, a passphrase) is never shown on a card.
    let def = crate::ops::OpRegistry::installed().resolve(&op.op);
    // A plugin operation that is not loaded may have secrets nobody can
    // see: every value of it is masked.
    let unknown_plugin = def.is_none() && crate::ops::plugin_of(&op.op).is_some();
    let secret = |key: &str| {
        unknown_plugin
            || def
                .as_ref()
                .is_some_and(|d| d.meta().args.iter().any(|a| a.secret && a.key == key))
    };
    StepView {
        op: clamp(&op.op, MAX_NAME),
        args: op
            .args
            .iter()
            .take(MAX_STEP_ARGS)
            .map(|(k, v)| StepArg {
                key: clamp(k, MAX_NAME),
                value: clamp(
                    &match v {
                        _ if secret(k) => crate::redact::REDACTED.to_owned(),
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    },
                    MAX_ARG_VALUE,
                ),
            })
            .collect(),
        enabled: op.enabled,
    }
}

/// Runs [`SAMPLE`] through `recipe` with the real engine, bounded.
pub fn run_sample(recipe: &Recipe) -> SampleResult {
    let built = match recipe.build(
        &crate::ops::OpRegistry::installed(),
        recipe::Profile::Sample,
    ) {
        Ok(b) => b,
        Err(e) => {
            let first = e.first();
            let step = first.position().unwrap_or(1);
            return SampleResult::Failed {
                step,
                op: op_at(recipe, step),
                reason: clamp(&first.to_string(), MAX_TEXT),
            };
        }
    };
    let limits = recipe::RunLimits {
        max_output: SAMPLE_RUN_CAP,
        deadline: std::time::Instant::now().checked_add(SAMPLE_RUN_BUDGET),
        ..recipe::RunLimits::default()
    };
    let out = built.run(SAMPLE.as_bytes(), &limits);
    match out.status {
        recipe::RunStatus::Failed {
            position, error, ..
        } => SampleResult::Failed {
            step: position,
            op: op_at(recipe, position),
            reason: clamp(&error.to_string(), MAX_TEXT),
        },
        recipe::RunStatus::TimedOut { position } | recipe::RunStatus::Cancelled { position } => {
            SampleResult::Failed {
                step: position,
                op: op_at(recipe, position),
                reason: "the sample run ran out of time".into(),
            }
        }
        _ => {
            let cut = out.output.len() > MAX_SAMPLE_RESULT;
            let bytes = out.output.get(..MAX_SAMPLE_RESULT).unwrap_or(&out.output);
            let lossy = String::from_utf8_lossy(bytes);
            let not_utf8 = matches!(lossy, std::borrow::Cow::Owned(_));
            SampleResult::Ok {
                text: clamp(&lossy, MAX_SAMPLE_RESULT),
                truncated: cut || not_utf8,
            }
        }
    }
}

fn op_at(recipe: &Recipe, step: usize) -> String {
    recipe
        .operations
        .get(step.saturating_sub(1))
        .map(|o| clamp(&o.op, MAX_NAME))
        .unwrap_or_default()
}

/// `a, b, c, … +N more` from `names` (the first [`MAX_INSTEAD`]).
fn list_names<'a>(names: impl Iterator<Item = &'a str>) -> String {
    let all: Vec<&str> = names.collect();
    let shown = all.iter().take(MAX_INSTEAD).copied().collect::<Vec<_>>();
    let mut out = shown.join(", ");
    if all.len() > MAX_INSTEAD {
        out.push_str(&format!(", +{} more", all.len() - MAX_INSTEAD));
    }
    out
}

/// `HEXE has …`, from the live ops registry: operations sharing the unknown
/// name's last word (`-encode`) first, then the rest, in catalog order.
pub fn existing_operations(unknown: &str) -> String {
    let suffix = unknown.rsplit('-').next().unwrap_or("");
    let matches = |id: &str| !suffix.is_empty() && id.ends_with(&format!("-{suffix}"));
    let ids: Vec<String> = crate::ops::OpRegistry::installed()
        .catalog()
        .into_iter()
        .map(|e| e.id)
        .collect();
    let near = ids.iter().filter(|id| matches(id));
    let rest = ids.iter().filter(|id| !matches(id));
    format!(
        "HEXE has {}",
        list_names(near.chain(rest).map(String::as_str))
    )
}

/// The refusal for a tool call that returned `err`, in HEXE's words.
pub fn refusal(tool: &str, err: &ToolError) -> RefusalPayload {
    let tool = clamp(tool, MAX_NAME);
    let (what, why, instead) = match err {
        ToolError::UnknownOperation { step, op } => (
            format!("No operation named {}", clamp(op, MAX_NAME)),
            Some(format!("step {step}")),
            Some(existing_operations(op)),
        ),
        // Playtest #8: the step, what is wrong, and (as the instead line)
        // the operation's real arguments with one corrected step.
        ToolError::BadStep {
            step,
            op,
            problem,
            hint,
        } => (
            format!("Bad arguments to {tool}"),
            Some(clamp(
                &format!("step {step} ({}): {problem}", clamp(op, MAX_NAME)),
                MAX_TEXT,
            )),
            Some(clamp(hint, MAX_TEXT)),
        ),
        ToolError::BadArgs(msg) => (
            format!("Bad arguments to {tool}"),
            Some(clamp(msg, MAX_TEXT)),
            None,
        ),
        ToolError::NotFound(what) => (format!("Not found: {}", clamp(what, MAX_TEXT)), None, None),
        ToolError::Unavailable(why) => (
            format!("{tool} is unavailable"),
            Some(clamp(why, MAX_TEXT)),
            None,
        ),
        ToolError::Internal(why) => (
            format!("HEXE could not serve {tool}"),
            Some(clamp(why, MAX_TEXT)),
            None,
        ),
    };
    RefusalPayload {
        tool,
        what,
        why,
        instead,
        repeat: 1,
    }
}

/// The refusal for a call of a tool the running `tier` does not offer.
pub fn unknown_tool_refusal(name: &str, tier: Tier) -> RefusalPayload {
    let shown = clamp(name, MAX_NAME);
    let offered = format!(
        "{} offers {}",
        tier_word(tier),
        list_names(tools::tools_for(tier).map(|t| t.name))
    );
    let what = match tools::tool(name) {
        Some(_) => format!(
            "{shown} is a Tier 2 tool · the Apprentice runs at {}",
            tier_word(tier)
        ),
        None => format!("No tool named {shown}"),
    };
    RefusalPayload {
        tool: shown,
        what,
        why: None,
        instead: Some(offered),
        repeat: 1,
    }
}

/// The refusal for a call of a tool `offer` does not include: outside the
/// tier (the same words as [`unknown_tool_refusal`]), or a revision-2 tool
/// outside the caller's role or memory mode (§4.1 point 4).
pub fn unoffered_tool_refusal(name: &str, offer: Offer) -> RefusalPayload {
    let known_elsewhere =
        tools::tool(name).is_some() && tools::tool_in_tier(name, Tier::Send).is_none();
    if !known_elsewhere {
        return unknown_tool_refusal(name, offer.tier);
    }
    let shown = clamp(name, MAX_NAME);
    RefusalPayload {
        tool: shown.clone(),
        what: format!("{shown} is not offered to {}", offer.role.label()),
        why: None,
        instead: Some(format!(
            "{} offers {}",
            tier_word(offer.tier),
            list_names(tools::offered(offer).map(|t| t.name))
        )),
        repeat: 1,
    }
}

/// The refusal for a `tools/call` that named no tool.
pub fn nameless_call_refusal(tier: Tier) -> RefusalPayload {
    RefusalPayload {
        tool: "tools/call".into(),
        what: "A tool call without a tool name".into(),
        why: None,
        instead: Some(format!(
            "{} offers {}",
            tier_word(tier),
            list_names(tools::tools_for(tier).map(|t| t.name))
        )),
        repeat: 1,
    }
}

/// The refusal for a request the scope cage dropped (`what` = `METHOD url` or
/// the check and request it would have probed).
pub fn cage_refusal(tool: &str, what: &str, reason: &str) -> RefusalPayload {
    RefusalPayload {
        tool: clamp(tool, MAX_NAME),
        what: clamp(&format!("cage dropped {what}"), MAX_TEXT),
        why: Some(clamp(reason, MAX_TEXT)),
        instead: Some(
            "Only requests inside the project scope can be sent. Nothing was sent.".into(),
        ),
        repeat: 1,
    }
}

/// The refusal for a Tier-2 call that HEXE refused for another reason (an
/// intrusive check, a failed run): `what` and `why` are HEXE's own text.
pub fn tool_refusal(tool: &str, what: &str, why: Option<&str>) -> RefusalPayload {
    RefusalPayload {
        tool: clamp(tool, MAX_NAME),
        what: clamp(what, MAX_TEXT),
        why: why.map(|w| clamp(w, MAX_TEXT)),
        instead: None,
        repeat: 1,
    }
}

const fn tier_word(tier: Tier) -> &'static str {
    match tier {
        Tier::ReadOnly => "Tier 1",
        Tier::Send => "Tier 2",
    }
}

// ---------------------------------------------------------------------------
// Import (AP2 calls this on the blocking pool)
// ---------------------------------------------------------------------------

/// Where an import would write: the file name (from `library::slug` only —
/// the model never chooses a path) and whether the plain name is taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportPlan {
    /// `slug(name).toml`.
    pub wanted: String,
    /// The name an import uses: `wanted`, or the next free `slug-N.toml`.
    pub file_name: String,
    /// Whether `wanted` already exists (the confirm offers `file_name`).
    pub taken: bool,
}

/// Why an import failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ImportError {
    /// The handoff is not a `new` recipe.
    #[error("only a new recipe can be imported")]
    NotImportable,
    /// The file name is not one [`plan_import`] could have produced.
    #[error("not a library file name for this recipe")]
    BadFileName,
    /// No free name left (10 000 tried).
    #[error("no free file name left in the recipe library")]
    NoFreeName,
    /// The share string is over [`MAX_SHARE`] or does not decode.
    #[error("the stored recipe could not be read back: {0}")]
    Share(String),
    /// The library refused the write (taken meanwhile, symlink, I/O).
    #[error(transparent)]
    Library(#[from] recipe::LibraryError),
    /// The recipe has a process step (`shell`, `python`): the Apprentice
    /// never hands one over (PT-L3.3).
    #[error("the recipe runs a program on this machine; it cannot come from the Apprentice")]
    ProcessStep,
}

/// Plans an import of recipe `name` into `dir` (blocking: reads the folder).
pub fn plan_import(dir: &std::path::Path, name: &str) -> Result<ImportPlan, ImportError> {
    let wanted = recipe::file_name_for(name);
    let file_name = recipe::next_free_file_name(dir, name).ok_or(ImportError::NoFreeName)?;
    Ok(ImportPlan {
        taken: file_name != wanted,
        wanted,
        file_name,
    })
}

/// Whether `file_name` is `slug(name).toml` or `slug(name)-N.toml`.
fn is_planned_name(name: &str, file_name: &str) -> bool {
    let stem = recipe::slug(name);
    let Some(rest) = file_name
        .strip_suffix(".toml")
        .and_then(|f| f.strip_prefix(stem.as_str()))
    else {
        return false;
    };
    rest.is_empty()
        || rest
            .strip_prefix('-')
            .is_some_and(|n| !n.is_empty() && n.len() <= 5 && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Imports a Recipe handoff's payload as `dir/file_name` (blocking): the file
/// name must be one [`plan_import`] produces for the recipe's name; the stored
/// share is re-decoded with the capped decoder and re-validated immediately
/// before a [`SaveMode::CreateNew`](recipe::SaveMode::CreateNew)
/// write (never a replace). Returns the written path.
pub fn import_recipe(
    dir: &std::path::Path,
    payload: &RecipePayload,
    file_name: &str,
) -> Result<std::path::PathBuf, ImportError> {
    if !is_planned_name(&payload.name, file_name) {
        return Err(ImportError::BadFileName);
    }
    if payload.share.len() > MAX_SHARE {
        return Err(ImportError::Share("too large".into()));
    }
    let recipe = recipe::share::decode_recipe(&payload.share)
        .map_err(|e| ImportError::Share(e.to_string()))?;
    if recipe.has_process_step() {
        return Err(ImportError::ProcessStep);
    }
    recipe::save(dir, file_name, &recipe, recipe::SaveMode::CreateNew)?;
    Ok(dir.join(file_name))
}

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

/// Truncates `s` to at most `max` bytes on a char boundary.
pub fn clamp(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_owned();
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s.get(..end).unwrap_or_default().to_owned()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
#[path = "handoff_tests.rs"]
mod tests;
