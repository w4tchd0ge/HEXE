//! Apprentice Tier 1 (M10): the engine-side MCP server and the read-only tool
//! facade bound to [`EngineHandle`].
//!
//! HEXE is the MCP server; a **local** LLM client connects to it and calls the
//! read-only graph-action tools ([`hexe_core::apprentice::tools`]). The server
//! is **off by default, opt-in and loud**: [`EngineHandle::apprentice`]
//! `start`/`stop` bind (and only ever bind) a **loopback** TCP listener; a
//! non-loopback address is refused. The facade ([`EngineApprenticeTools`])
//! calls the same stores the TUI does (D0.3 — "just another operator") and
//! returns bounded, summarised results (retrieval, not ingestion).
//!
//! **Tier 1 touches the target zero times.** No tool here sends a request or
//! runs a check; the server even refuses to start if
//! [`hexe_core::apprentice::exposes_no_target_tool`] is ever false.
//!
//! The drawer reads a cheap in-memory [`ApprenticeSnapshot`]; a coalescing
//! [`EngineNotice::Apprentice`] only says "something changed, re-read" (the
//! Canary pattern), so the bounded UI channel never drops authoritative state.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, PoisonError};
use std::time::{Duration, SystemTime};

use hexe_core::actions::replay::CancellationToken;
use hexe_core::apprentice::driver::run::ModelTransport;
use hexe_core::apprentice::handoff::{
    self as handoffs, CageNote, CheckPayload, CheckResult, CheckTaskRef, DeleteError, DenyReason,
    HandoffDraft, HandoffList, HandoffLog, ImportPlan, InFlight, LoadReport, Payload, SendPayload,
    SendResult,
};
use hexe_core::apprentice::tier3::{approve_in_scope, prepare_worker_tool_run};
use hexe_core::apprentice::tier3::{
    authorize_endpoint, AllowAlways, ApprovalOp, ApprovalRequest, AutonomyPolicy, AutonomyPosture,
    EndpointPosture, InnerFacades, Intent, PolicyFacades, RunBudget, UploadDisclosure,
};
use hexe_core::apprentice::tools::{
    node_ref, parse_entity_ref, AddNoteArgs, ApprenticeTools, CanaryArgs, CanaryCountView,
    CanaryDigest, CanaryHitView, CanaryView, CheckIssueView, CheckOutcome, EntityFactsView,
    EntitySummary, GetEntityArgs, HistoryDigest, HistoryHit, InsertionSummary, ListPointsArgs,
    NeighborGroupView, NodeView, NoteReceipt, OastArgs, OastDigest, OastInteractionView,
    OastPayloadView, PointView, Preflight, PreflightReport, QueryHistoryArgs, RunCheckArgs,
    RunToolArgs, RunToolOutcome, ScanArgs, ScanCheckView, ScanDigest, SendOutcome, SendRequestArgs,
    ToolError, DEFAULT_HISTORY_LIMIT, MAX_CANARY_ROWS, MAX_GRAPH_ROWS, MAX_HISTORY_LIMIT,
    MAX_OAST_ROWS, MAX_POINTS, MAX_SCAN_CHECKS,
};
use hexe_core::apprentice::{
    self, AgentNote, CageVerdict, ExplorationStore, GoalKind, MemoryMode, NoteStatus, NoteStore,
    Role, ScopeCage, Tier,
};
use hexe_core::assets::{
    Host, HostId, Hostname, HostnameSource, Proto, Service, ServiceId, Tunnel,
};
use hexe_core::graph::view::{EntityRef, WorldGraph};
use hexe_core::graph::world::PivotRegistry;
use hexe_core::graph::{CredRef, NodeId};
use hexe_core::history::{
    EntryTimings, HistoryId, HistoryOutcome, HistoryQuery, HistoryStore, NewEntry, ToolSource,
};
use hexe_core::insertion::{discover, discover_with, DiscoverOptions, InsertionPoints};
use hexe_core::jobs::{JobEvent, JobImport};
use hexe_core::net::{Client, Target};
use hexe_core::oast::{OastQuery, PayloadOptions};
use hexe_core::scanner::profile::load_builtin_profiles;
use hexe_core::scanner::{InsertionTarget, ScanRunner, ScanSpec, Verdict};
use hexe_core::scope::{SharedScope, UrlParts};
use hexe_core::send::{SendEngine, SendParams};
use tokio::io::BufReader;
use tokio::net::TcpListener;
use tokio::sync::{oneshot, Notify};
use tokio::task::JoinHandle;

use super::notice::{EngineNotice, NoticeTx};
use super::EngineHandle;

// The prompt line (AP6 step 8) is the caller of most of this; until it
// lands only the config reload, `main` and the tests reach it.
#[allow(dead_code)]
#[path = "apprentice_driver.rs"]
mod driver_glue;
// T2-A: the Familiar's MCP stream over the Tier-3 worker surface. Dead until
// the host connector (T3) accepts a session and calls it; the tests do.
#[allow(dead_code)]
#[path = "apprentice_familiar.rs"]
mod familiar_glue;
#[allow(unused_imports)]
pub use familiar_glue::FamiliarMcp;
#[path = "apprentice_memory.rs"]
mod memory_glue;
// AT5 (roadmap): the Tier-3 orchestrator's run slot. Dead until AT8 wires the
// §4 command surface to it; the seams are documented in the module.
#[path = "apprentice_tier3.rs"]
mod tier3_glue;
#[allow(unused_imports)]
pub use driver_glue::{
    account_for, take_env_api_key, ApiKeySaved, AskError, Budget, Budgets, DriverConfig,
    DriverState, DriverView, ExchangeEnding, ExchangeView, KeyView, ModelsProbed, NameOutcome,
    NamerView, ObserveOutcome, ObserverOff, ObserverPhase, ObserverView, TabName, TaskError,
    ThreadState, ThreadSummary, Tier3StartError, ToolLineView, ToolState, ANSWER_BYTES,
    ANSWER_TIMEOUT_SECS, API_KEY_ENV, BUDGETS, CONTEXT_BYTES, CONTEXT_EXCHANGES, IDLE_TIMEOUT_SECS,
    MAX_ROUNDS, MAX_TASKS, MEMORY_CONTEXT_BYTES, OBSERVE_INTERVAL_SECS, OBSERVE_TICK,
    TOOL_RESULT_BYTES,
};
use memory_glue::MemoryShared;
pub use memory_glue::{MemoryFileView, MemoryView, ProposalView};
#[allow(unused_imports)]
pub use tier3_glue::{AlreadyRunning, Tier3RunSlot, Tier3Snapshot};

/// Most activity-log entries kept for the drawer.
const MAX_ACTIVITY: usize = 200;

/// The default loopback port the MCP server binds when started with no
/// override. Local-only; `start` refuses any non-loopback address.
pub const DEFAULT_PORT: u16 = 8072;

/// The audit `listener_port` every agent-sent row carries (§11.2) — the
/// Apprentice's own listener identity, distinct from the operator's 8080 and
/// from the destination port. Agent traffic is never mixed with operator
/// traffic: this tag, the `ToolSource::Apprentice` source, and the separate
/// mutation-confirm intercept queue keep it auditable and attributed.
pub const APPRENTICE_LISTENER_PORT: u16 = 8081;

/// Most pending mutation-confirmations held at once (a flood is bounded; past
/// this the oldest pending is auto-denied, fail-closed).
const MAX_PENDING_CONFIRMS: usize = 64;

/// The default per-request send timeout (QA-1344). Overridable in
/// `[apprentice] timeout_secs`, capped by [`MAX_SEND_TIMEOUT`].
pub const DEFAULT_SEND_TIMEOUT: Duration = Duration::from_secs(30);
/// The hard cap on the configurable send timeout (QA-1344): a slow in-scope
/// target can hold an MCP tool call at most this long (off the UI thread).
pub const MAX_SEND_TIMEOUT: Duration = Duration::from_secs(600);

/// Which agent sends the operator must confirm (QA-1342). The scope **cage is
/// independent of this**: an out-of-scope send is always dropped, whatever the
/// confirm policy — `confirm` only gates the human-in-the-loop approval of an
/// in-scope send, never scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConfirmPolicy {
    /// Only state-changing (non-safe) sends are confirmed (the default — the
    /// M11 behaviour: GET/HEAD/OPTIONS/TRACE send after the cage with no prompt).
    #[default]
    Mutations,
    /// Every agent send is held for operator confirmation, safe methods too.
    All,
    /// No agent send is confirmed (the cage still drops out-of-scope sends).
    None,
}

impl ConfirmPolicy {
    /// Whether a send with method `method` needs operator confirmation under
    /// this policy. Never consults scope — the cage does that separately.
    fn confirms(self, mutating: bool) -> bool {
        match self {
            Self::Mutations => mutating,
            Self::All => true,
            Self::None => false,
        }
    }
}

/// The Apprentice send policy (`[apprentice]`): the per-request timeout and the
/// operator-confirmation policy. Built from config; the cage is never part of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SendPolicy {
    /// Per-request send timeout (clamped to [`MAX_SEND_TIMEOUT`]).
    pub timeout: Duration,
    /// Which sends the operator must confirm.
    pub confirm: ConfirmPolicy,
    /// Hold every `run_check` for the operator, whatever its request's
    /// method (`[apprentice] confirm_checks`, default true, QA-2354);
    /// `ConfirmPolicy::None` never holds one.
    pub confirm_checks: bool,
}

impl Default for SendPolicy {
    fn default() -> Self {
        Self {
            timeout: DEFAULT_SEND_TIMEOUT,
            confirm: ConfirmPolicy::default(),
            confirm_checks: true,
        }
    }
}

impl SendPolicy {
    /// Builds a policy from the two config knobs, clamping the timeout to the
    /// sane range (`1 s ..= MAX_SEND_TIMEOUT`).
    pub fn new(timeout_secs: u64, confirm: ConfirmPolicy) -> Self {
        let secs = timeout_secs.clamp(1, MAX_SEND_TIMEOUT.as_secs());
        Self {
            timeout: Duration::from_secs(secs),
            confirm,
            confirm_checks: true,
        }
    }

    /// The same policy with `[apprentice] confirm_checks` set.
    pub fn with_confirm_checks(mut self, on: bool) -> Self {
        self.confirm_checks = on;
        self
    }
}

/// The default loopback socket (`127.0.0.1:8072`), built without parsing.
const DEFAULT_SOCKET: SocketAddr = SocketAddr::new(
    std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
    DEFAULT_PORT,
);

/// One line in the drawer's activity log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activity {
    /// When it happened.
    pub at: SystemTime,
    /// A short tag (`listening`, `connected`, `disconnected`, a tool name).
    pub kind: String,
    /// Human-readable detail (agent-derived text is already bounded).
    pub detail: String,
    /// Whether it was an error.
    pub is_error: bool,
    /// What a held or sending Tier-2 call did, typed (the window's tool line
    /// reads this, never the detail text); `None` for every other row.
    pub call: Option<Call>,
}

/// What a Tier-2 call (`send_request` / `run_check`) did at one step, so the
/// window never says `ok` for something that has not happened (AP2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Call {
    /// The tool (`send_request` or `run_check`).
    pub tool: &'static str,
    /// What happened.
    pub word: CallWord,
    /// The confirm-queue id, for a held call.
    pub confirm: Option<u64>,
}

impl Call {
    /// `tool` did `word` (no confirm id: the step needs no lookup).
    const fn step(tool: &'static str, word: CallWord) -> Self {
        Self {
            tool,
            word,
            confirm: None,
        }
    }
}

/// The detail of an activity row for a tool call the MCP layer answered
/// with an error (bad arguments, an unknown tool): the call was refused.
pub const TOOL_ERROR: &str = "tool error";

/// One step of a Tier-2 call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallWord {
    /// Held for the operator's confirm.
    Waiting,
    /// Approved; the send or run is under way.
    Approved,
    /// Denied (by the operator, a hide, a halt, a full queue).
    Denied,
    /// The scope cage dropped it.
    Dropped,
    /// Sent.
    Sent,
    /// The check ran.
    Ran,
    /// The send or run failed.
    Failed,
}

/// Most recent scope-cage drops kept for the lens `cage` view (§7).
const MAX_CAGE_DROPS: usize = 50;

/// One request the scope cage dropped (the lens `cage` view, AP3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CageDropView {
    /// When it was dropped.
    pub at: SystemTime,
    /// The tool that proposed it.
    pub tool: String,
    /// `METHOD url`, or the check and the request it would probe (bounded).
    pub what: String,
    /// Why, in HEXE's words.
    pub reason: String,
}

/// Shared, cheap-to-read server state the drawer snapshots.
#[derive(Default)]
struct ServerState {
    running: bool,
    addr: Option<SocketAddr>,
    clients: usize,
    activity: VecDeque<Activity>,
    /// The newest [`MAX_CAGE_DROPS`] cage drops, newest last.
    cage_drops: VecDeque<CageDropView>,
    /// Every cage drop this session.
    cage_dropped: u64,
}

impl ServerState {
    fn push_drop(&mut self, tool: &str, what: &str, reason: &str) {
        self.cage_drops.push_back(CageDropView {
            at: SystemTime::now(),
            tool: tool.to_owned(),
            what: handoffs::clamp(what, handoffs::MAX_TEXT),
            reason: reason.to_owned(),
        });
        while self.cage_drops.len() > MAX_CAGE_DROPS {
            self.cage_drops.pop_front();
        }
        self.cage_dropped = self.cage_dropped.saturating_add(1);
    }

    fn push(&mut self, kind: &str, detail: impl Into<String>, is_error: bool) {
        self.push_call(kind, detail, is_error, None);
    }

    fn push_call(
        &mut self,
        kind: &str,
        detail: impl Into<String>,
        is_error: bool,
        call: Option<Call>,
    ) {
        self.activity.push_back(Activity {
            at: SystemTime::now(),
            kind: kind.to_owned(),
            detail: detail.into(),
            is_error,
            call,
        });
        while self.activity.len() > MAX_ACTIVITY {
            self.activity.pop_front();
        }
    }
}

/// One request the agent proposed that is state-changing and so must be
/// confirmed by the operator before it may send (§11.3 "human-confirms
/// mutations"). This is the agent's own, separate intercept window.
struct PendingSend {
    id: u64,
    /// The Send/Check handoff whose state follows this entry (AP1).
    handoff: u64,
    method: String,
    url: String,
    /// The exact request bytes that will be sent (a Send) or that the check
    /// tests (a Check): the operator reads them before approving
    /// (QA-2350). Memory only: never written to `handoffs.jsonl`.
    request: Arc<[u8]>,
    /// SHA-256 of [`Self::request`] (hex): an approval names it, so the
    /// bytes approved are the bytes shown.
    digest: String,
    at: SystemTime,
    /// Resolved by the operator's approve/deny; dropping it (stop/shutdown)
    /// resolves to a denial — the cage fails closed.
    decided: Option<oneshot::Sender<bool>>,
}

/// A read-only view of a pending confirmation for the drawer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingConfirmView {
    /// The confirmation id (for approve/deny).
    pub id: u64,
    /// The Send/Check handoff it belongs to (AP1).
    pub handoff: u64,
    /// The request method.
    pub method: String,
    /// The target URL.
    pub url: String,
    /// The exact request bytes (QA-2350): what a Send sends, what a Check
    /// tests. Shown bounded on the card and whole in `View request`.
    pub request: Arc<[u8]>,
    /// SHA-256 of `request` (hex); [`ApprenticeApi::approve_shown`] takes it.
    pub digest: String,
    /// When it was proposed.
    pub at: SystemTime,
}

pub use hexe_core::apprentice::handoff::request_digest;

/// The agent's mutation-confirm queue: proposed state-changing requests wait
/// here until the operator approves or denies them. Fail-closed: a dropped or
/// evicted entry is a denial, so a request never sends without an explicit yes.
///
/// Every entry has a Send/Check handoff (AP1) whose state the queue moves
/// **synchronously** at the decision (approve, deny, evict, stop, shutdown) —
/// never in the waiting task, which a stop may drop before it runs again.
struct ConfirmQueue {
    inner: StdMutex<ConfirmInner>,
    handoffs: HandoffLog,
}

#[derive(Default)]
struct ConfirmInner {
    next_id: u64,
    pending: Vec<PendingSend>,
}

impl Default for ConfirmQueue {
    fn default() -> Self {
        Self::new(HandoffLog::new())
    }
}

impl ConfirmQueue {
    /// A queue whose ids continue past every confirm id `handoffs` names, so an
    /// id saved before a restart can never name a new request.
    fn new(handoffs: HandoffLog) -> Self {
        let next_id = handoffs.max_confirm_id();
        Self {
            inner: StdMutex::new(ConfirmInner {
                next_id,
                pending: Vec::new(),
            }),
            handoffs,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ConfirmInner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Enqueues a confirmation and records its handoff (`draft` gets the
    /// confirm id); returns the confirm id, the handoff id, the receiver the
    /// caller awaits and the handoff's [`InFlight`] mark, which the caller
    /// holds until it has recorded the result (so an approved handoff cannot
    /// be deleted under it). The oldest pending is denied (`queue full`) when
    /// full. Fail closed: a handoff the log refused never waits (its receiver
    /// errors → denied).
    fn enqueue(
        &self,
        method: &str,
        url: &str,
        request: &[u8],
        draft: impl FnOnce(u64) -> HandoffDraft,
    ) -> (u64, u64, oneshot::Receiver<bool>, Option<InFlight>) {
        let (tx, rx) = oneshot::channel();
        let mut g = self.lock();
        // Starts at most at `handoff::MAX_ID` (larger saved ids are refused on
        // load, QA-1600), so this cannot overflow.
        g.next_id = g.next_id.saturating_add(1);
        let id = g.next_id;
        if g.pending.len() >= MAX_PENDING_CONFIRMS {
            // Fail closed: deny (drop the sender of) the oldest.
            let evicted = g.pending.remove(0);
            self.handoffs.deny(evicted.handoff, DenyReason::QueueFull);
            drop(evicted); // its receiver errors → denied
        }
        // A pending handoff is exempt from the hard cap (this queue bounds
        // it), so `try_record` keeps it; if it ever did not, nothing waits.
        let Some(handoff) = self.handoffs.try_record(draft(id)) else {
            drop(tx);
            return (id, u64::MAX, rx, None);
        };
        // Under the queue lock, so no decision can land before the mark.
        let in_flight = self.handoffs.in_flight(handoff);
        g.pending.push(PendingSend {
            id,
            handoff,
            method: method.to_owned(),
            url: url.to_owned(),
            request: Arc::from(request),
            digest: request_digest(request),
            at: SystemTime::now(),
            decided: Some(tx),
        });
        (id, handoff, rx, Some(in_flight))
    }

    /// Resolves a pending confirmation (`approve = true` lets it send; a
    /// denial records `reason`). Returns whether one was found.
    fn decide(&self, id: u64, approve: bool, reason: DenyReason) -> bool {
        let mut g = self.lock();
        let Some(pos) = g.pending.iter().position(|p| p.id == id) else {
            return false;
        };
        let mut p = g.pending.remove(pos);
        if approve {
            self.handoffs.approve(p.handoff);
        } else {
            self.handoffs.deny(p.handoff, reason);
        }
        if let Some(tx) = p.decided.take() {
            let _ = tx.send(approve);
        }
        true
    }

    /// Approves the pending confirmation of `handoff` only when `shown` is
    /// the digest of its request (QA-2350): what the operator read is what
    /// is sent. Returns whether it was approved.
    fn approve_shown(&self, handoff: u64, shown: &str) -> bool {
        let id = {
            let g = self.lock();
            match g.pending.iter().find(|p| p.handoff == handoff) {
                Some(p) if p.digest == shown => p.id,
                _ => return false,
            }
        };
        self.decide(id, true, DenyReason::User)
    }

    /// The live confirm id of a pending handoff (none once decided, and none
    /// after a restart: an expired handoff can never reach the queue).
    fn confirm_for(&self, handoff: u64) -> Option<u64> {
        self.lock()
            .pending
            .iter()
            .find(|p| p.handoff == handoff)
            .map(|p| p.id)
    }

    /// Denies every pending confirmation (server stop, halt, engine shutdown,
    /// a hidden window) with `reason`. Returns how many were denied.
    fn drain_denied(&self, reason: DenyReason) -> usize {
        let mut g = self.lock();
        let n = g.pending.len();
        for mut p in g.pending.drain(..) {
            self.handoffs.deny(p.handoff, reason);
            if let Some(tx) = p.decided.take() {
                let _ = tx.send(false);
            }
        }
        n
    }

    /// Denies every pending confirmation whose handoff `matches` (the
    /// driver's stop: only its own exchange's). Returns how many.
    #[allow(dead_code)] // the driver's stop (AP6), called by the prompt line
    fn deny_where(&self, reason: DenyReason, matches: impl Fn(u64) -> bool) -> usize {
        let mut g = self.lock();
        let (hit, keep): (Vec<_>, Vec<_>) = g.pending.drain(..).partition(|p| matches(p.handoff));
        g.pending = keep;
        let n = hit.len();
        for mut p in hit {
            self.handoffs.deny(p.handoff, reason);
            if let Some(tx) = p.decided.take() {
                let _ = tx.send(false);
            }
        }
        n
    }

    fn views(&self) -> Vec<PendingConfirmView> {
        self.lock()
            .pending
            .iter()
            .map(|p| PendingConfirmView {
                id: p.id,
                handoff: p.handoff,
                method: p.method.clone(),
                url: p.url.clone(),
                request: p.request.clone(),
                digest: p.digest.clone(),
                at: p.at,
            })
            .collect()
    }
}

/// The running server task and its shutdown signal.
struct Running {
    shutdown: Arc<Notify>,
    handle: JoinHandle<()>,
}

/// Engine-side Apprentice slot: the quarantined notes layer, the handoff log
/// and the (optional) running MCP server. Lives in the engine `Inner`.
pub(super) struct ApprenticeSlot {
    state: Arc<StdMutex<ServerState>>,
    notes: NoteStore,
    /// Where the quarantined agent-notes layer is persisted
    /// (`<project>/apprentice/notes.jsonl`, 0600); `None` for an in-memory /
    /// no-project session (QA-1290).
    notes_path: Option<PathBuf>,
    /// Every handoff (AP1), persisted beside the notes
    /// (`<project>/apprentice/handoffs.jsonl`) by `persister`.
    handoffs: HandoffLog,
    /// The coalescing, off-UI-thread writer of `handoffs.jsonl` (`None`
    /// without a project: the log lives for the session only).
    persister: Option<HandoffPersister>,
    /// What loading `handoffs.jsonl` found (skipped lines are counted, §2.1).
    handoff_load: LoadReport,
    /// The send policy (`[apprentice]`): per-request timeout and the
    /// operator-confirm policy (QA-1342/1344). The cage is independent.
    policy: SendPolicy,
    running: StdMutex<Option<Running>>,
    /// The tier the server is (or was last) running at. `ReadOnly` by default;
    /// `Send` only when the operator deliberately opts into Tier 2.
    tier: StdMutex<Tier>,
    /// The agent's mutation-confirm queue (shared with the per-connection
    /// facade so a pending send can await the operator's decision).
    confirms: Arc<ConfirmQueue>,
    /// Monotonic agent-send counter for `origin_ref` attribution (shared with
    /// every per-connection facade so ids never collide).
    send_seq: Arc<AtomicU64>,
    /// Project memory (AP6 §14): the folder, the write limits, `review`
    /// proposals and the cached file list the snapshot shows.
    memory: Arc<MemoryShared>,
    /// The built-in model driver (AP6): config, consent, thread, the answer.
    driver: driver_glue::DriverSlot,
    /// The driver's answer tasks, taken at shutdown for [`Self::join_driver`].
    driver_task: StdMutex<Vec<JoinHandle<()>>>,
    /// Apprentice Tier 3 (AT5/AT8): the one autonomous-run slot. The §4 command
    /// surface drives it from [`ApprenticeApi`]; every send still flows worker →
    /// policy → cage → confirm.
    tier3: Tier3RunSlot,
}

impl Default for ApprenticeSlot {
    fn default() -> Self {
        Self::new(None, SendPolicy::default())
    }
}

/// The file name of the handoff log beside `notes.jsonl`.
pub const HANDOFFS_FILE: &str = "handoffs.jsonl";

impl ApprenticeSlot {
    /// Builds the slot, loading the persisted agent-notes layer from
    /// `notes_path` (`<project>/apprentice/notes.jsonl`) when one is given and
    /// readable ([`load_notes`]). A missing or malformed file yields an empty,
    /// fresh store
    /// (notes stay quarantined-until-reviewed; nothing panics) (QA-1290).
    ///
    /// The handoff log (AP1) loads from `handoffs.jsonl` in the same folder,
    /// hostile-safe ([`load_handoffs`]); Note handoffs are reconciled with the
    /// notes (a deleted note drops its handoff, review states mirror).
    pub(super) fn new(notes_path: Option<PathBuf>, policy: SendPolicy) -> Self {
        let (notes, notes_writable) = match notes_path.as_deref() {
            Some(path) => load_notes(path),
            None => (NoteStore::new(), false),
        };
        let handoffs_path = notes_path
            .as_deref()
            .and_then(std::path::Path::parent)
            .map(|dir| dir.join(HANDOFFS_FILE));
        let (handoffs, handoff_load, writable) = match handoffs_path.as_deref() {
            Some(path) => load_handoffs(path),
            None => (HandoffLog::new(), LoadReport::default(), false),
        };
        let handoffs_path = handoffs_path.filter(|_| writable);
        let note_states: Vec<(u64, NoteStatus)> =
            notes.list().iter().map(|n| (n.id, n.status)).collect();
        handoffs.reconcile_notes(&note_states);
        let persister = handoffs_path.map(HandoffPersister::new);
        if let Some(p) = &persister {
            let p = p.clone();
            handoffs.set_observer(move |log| p.schedule(log));
        }
        // The queue's ids continue past every saved confirm id.
        let confirms = Arc::new(ConfirmQueue::new(handoffs.clone()));
        // New exchange ids continue past every exchange a saved card names.
        let max_exchange = handoffs
            .snapshot()
            .iter()
            .filter_map(|h| h.asked.as_ref().and_then(|a| a.exchange))
            .max()
            .unwrap_or(0);
        let apprentice_dir = notes_path.as_deref().and_then(std::path::Path::parent);
        let driver = driver_glue::DriverSlot::new(apprentice_dir, max_exchange);
        let memory = Arc::new(MemoryShared::new(apprentice_dir));
        Self {
            state: Arc::default(),
            notes,
            notes_path: notes_path.filter(|_| notes_writable),
            handoffs,
            persister,
            handoff_load,
            policy,
            running: StdMutex::new(None),
            tier: StdMutex::new(Tier::ReadOnly),
            confirms,
            send_seq: Arc::new(AtomicU64::new(0)),
            memory,
            driver,
            driver_task: StdMutex::new(Vec::new()),
            tier3: Tier3RunSlot::new(),
        }
    }

    fn tier(&self) -> Tier {
        *self.tier.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Persists the quarantined agent-notes layer to disk off the UI thread
    /// (JSONL, 0600, atomic). A no-op without a project path. Called after any
    /// note change so the review state survives a restart (QA-1290).
    fn persist_notes(&self) {
        persist_notes(&self.notes, &self.notes_path);
    }

    /// Stops the server (if any) on engine shutdown. Every pending
    /// confirmation is denied (`app closed`).
    pub(super) fn shutdown(&self) {
        // Stop any autonomous Tier-3 run first (AT8): the policy denies every
        // parked approval and the orchestrator cancels every worker — fail
        // closed, nothing left on the wire.
        self.tier3.request_stop();
        // The driver's answer first (§4.6): its parked confirm is denied
        // `app closed` by its own facade and by the drain below.
        let tasks = self.driver.shutdown();
        if let Ok(mut t) = self.driver_task.lock() {
            t.extend(tasks);
        }
        if let Ok(mut guard) = self.running.lock() {
            if let Some(run) = guard.take() {
                run.shutdown.notify_waiters();
                run.handle.abort();
            }
        }
        // Deny every pending confirmation so no caged send is left hanging.
        self.confirms.drain_denied(DenyReason::AppClosed);
        if let Ok(mut s) = self.state.lock() {
            s.running = false;
            s.clients = 0;
        }
    }

    /// Waits for the driver's cancelled answers to end (engine shutdown,
    /// under the caller's bound): their handoffs reach their final state and
    /// their thread records are written (closed).
    pub(super) async fn join_driver(&self) {
        let tasks: Vec<JoinHandle<()>> = self
            .driver_task
            .lock()
            .map(|mut t| std::mem::take(&mut *t))
            .unwrap_or_default();
        for task in tasks {
            let _ = task.await;
        }
        self.driver.flush().await;
    }

    /// Writes the handoff log now, on the blocking pool (engine shutdown: the
    /// last states, e.g. `denied · app closed`, reach the disk).
    pub(super) async fn flush_handoffs(&self) {
        if let Some(p) = &self.persister {
            p.write_now(&self.handoffs).await;
        }
    }
}

/// Loads `notes.jsonl` (blocking; engine start) by the rules of
/// [`load_handoffs`]: at most [`notes::MAX_FILE`](hexe_core::apprentice::notes::MAX_FILE)
/// of a regular file, so a FIFO or a device put in its place cannot stop the
/// start (CRASHFILES-10). The flag says whether the file may be written.
fn load_notes(path: &std::path::Path) -> (NoteStore, bool) {
    use hexe_core::project::fsutil::{self, ReadError};
    match fsutil::read_bounded(path, hexe_core::apprentice::notes::MAX_FILE) {
        Ok(bytes) => {
            let notes = NoteStore::from_jsonl(&String::from_utf8_lossy(&bytes));
            (notes, true)
        }
        Err(ReadError::NotFound) => (NoteStore::new(), true),
        Err(e) => {
            let set_aside = fsutil::quarantine(path);
            tracing::warn!(
                error = ?e,
                set_aside = ?set_aside,
                "apprentice notes: file refused and set aside"
            );
            (NoteStore::new(), set_aside.is_ok())
        }
    }
}

/// Loads `handoffs.jsonl` (blocking; engine start): at most
/// [`handoffs::MAX_FILE`] read (caps before allocation). A missing file is an
/// empty log; an oversized or unreadable one is set aside as `….bad` (never
/// overwritten by the next write) and the log starts empty. Bad lines are
/// skipped and counted. Never panics. The flag says whether the file may be
/// written (false when a refused file could not be set aside).
fn load_handoffs(path: &std::path::Path) -> (HandoffLog, LoadReport, bool) {
    use hexe_core::project::fsutil::{self, ReadError};
    match fsutil::read_bounded(path, handoffs::MAX_FILE) {
        Ok(bytes) => {
            let (log, report) = HandoffLog::from_jsonl_bytes(&bytes);
            if report.skipped > 0 || report.dropped > 0 {
                tracing::warn!(
                    skipped = report.skipped,
                    dropped = report.dropped,
                    "apprentice handoffs: bad lines skipped"
                );
            }
            (log, report, true)
        }
        Err(ReadError::NotFound) => (HandoffLog::new(), LoadReport::default(), true),
        Err(e) => {
            let set_aside = fsutil::quarantine(path);
            tracing::warn!(
                error = ?e,
                set_aside = ?set_aside,
                "apprentice handoffs: file refused and set aside"
            );
            (
                HandoffLog::new(),
                LoadReport {
                    skipped: 1,
                    ..LoadReport::default()
                },
                // Could not set it aside (100 `.bad` files, a read-only
                // folder): never write over it — this session keeps its
                // handoffs in memory only (QA-1603).
                set_aside.is_ok(),
            )
        }
    }
}

/// Writes `handoffs.jsonl` off the UI thread: atomic, 0600, in an owner-only
/// folder; coalesced (a change while a write is queued rides that write) and
/// serialised (one write at a time, each of the latest state).
#[derive(Clone)]
struct HandoffPersister {
    path: Arc<PathBuf>,
    scheduled: Arc<std::sync::atomic::AtomicBool>,
    write_lock: Arc<StdMutex<()>>,
}

impl HandoffPersister {
    fn new(path: PathBuf) -> Self {
        Self {
            path: Arc::new(path),
            scheduled: Arc::default(),
            write_lock: Arc::default(),
        }
    }

    /// Queues one write of `log` (a no-op if one is already queued).
    fn schedule(&self, log: &HandoffLog) {
        if self.scheduled.swap(true, Ordering::AcqRel) {
            return;
        }
        let me = self.clone();
        let log = log.clone();
        let job = move || me.write(&log);
        match tokio::runtime::Handle::try_current() {
            Ok(rt) => {
                rt.spawn_blocking(job);
            }
            // No runtime (a test, a late drop): a plain thread, never the caller.
            Err(_) => {
                let _ = std::thread::Builder::new()
                    .name("hexe-handoffs".into())
                    .spawn(job);
            }
        }
    }

    /// Writes the latest state now on the blocking pool and waits for it.
    async fn write_now(&self, log: &HandoffLog) {
        let me = self.clone();
        let log = log.clone();
        let _ = tokio::task::spawn_blocking(move || me.write(&log)).await;
    }

    /// One serialised write of the latest state (blocking).
    fn write(&self, log: &HandoffLog) {
        let _guard = self
            .write_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // Cleared before reading the log: a change from here on queues a
        // fresh write that waits for this one.
        self.scheduled.store(false, Ordering::Release);
        let text = log.to_jsonl();
        let res = (|| {
            if let Some(dir) = self.path.parent() {
                hexe_core::project::fsutil::create_private_dir_all(dir)?;
            }
            hexe_core::project::fsutil::write_atomic(&self.path, text.as_bytes())
        })();
        if let Err(e) = res {
            tracing::warn!(error = %e, "could not persist apprentice handoffs");
        }
    }
}

/// A point-in-time view of the Apprentice for the drawer (rule 4: render reads
/// this, no I/O).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprenticeSnapshot {
    /// Whether the MCP server is listening.
    pub running: bool,
    /// Whether every `run_check` is held for the operator (QA-2354:
    /// `[apprentice] confirm_checks`, default true), so the lens says it.
    pub checks_held: bool,
    /// The tier the server is running (or was last started) at.
    pub tier: Tier,
    /// The bound loopback address, if listening.
    pub addr: Option<SocketAddr>,
    /// How many clients are currently connected.
    pub clients: usize,
    /// Recent activity, newest last (bounded).
    pub activity: Vec<Activity>,
    /// Every agent note (quarantined/accepted/discarded).
    pub notes: Vec<AgentNote>,
    /// How many notes still await review.
    pub quarantined: usize,
    /// Tier-2 state-changing requests awaiting operator approval.
    pub pending: Vec<PendingConfirmView>,
    /// Every kept handoff, oldest first (AP1; at most
    /// [`handoffs::HARD_CAP`], an `Arc` clone — cheap for every notice).
    pub handoffs: HandoffList,
    /// Handoffs that need the operator (the chip / rail / `N new` count; it is
    /// also the unread count: viewing never clears it, §2).
    pub needs_me: usize,
    /// Handoffs the hard cap dropped this session (the toast
    /// `Oldest handoffs dropped · 1000 kept`).
    pub handoffs_dropped: u64,
    /// New handoffs the hard cap refused this session because every kept
    /// one still needed the operator (QA-1606; for a toast, never silent).
    pub handoffs_refused: u64,
    /// Lines skipped when `handoffs.jsonl` loaded.
    pub handoffs_skipped: usize,
    /// The newest refused / dropped / skipped handoff events with when and
    /// what (at most 50, `handoff::MAX_CAP_EVENTS`; an `Arc` clone).
    pub handoff_events: Arc<[hexe_core::apprentice::handoff::CapEvent]>,
    /// The newest scope-cage drops, newest last (at most 50).
    pub cage_drops: Vec<CageDropView>,
    /// Every cage drop this session.
    pub cage_dropped: u64,
    /// The built-in model driver (AP6).
    pub driver: DriverView,
    /// The shown thread's exchanges, oldest first (at most 200).
    pub thread: Arc<[ExchangeView]>,
    /// Every thread: main first, then tasks (at most 33, AP6 §16).
    pub threads: Arc<[ThreadSummary]>,
    /// The thread [`Self::thread`] belongs to (the prompt goes there).
    pub shown_thread: hexe_core::apprentice::driver::thread::ThreadId,
    /// Project memory (AP6 §14): mode, files, pending proposals.
    pub memory: MemoryView,
    /// The live-traffic observer (AP6 §15).
    pub observer: ObserverView,
    /// The Recast tab namer (AP6 §17).
    pub namer: NamerView,
}

impl ApprenticeSnapshot {
    /// The unread count (= [`needs_me`](Self::needs_me): one concept, §2).
    #[allow(dead_code)] // read by AP2's chip and AP3's inbox
    pub fn unread(&self) -> usize {
        self.needs_me
    }
}

impl Default for ApprenticeSnapshot {
    fn default() -> Self {
        Self {
            running: false,
            checks_held: true,
            tier: Tier::ReadOnly,
            addr: None,
            clients: 0,
            activity: Vec::new(),
            notes: Vec::new(),
            quarantined: 0,
            pending: Vec::new(),
            handoffs: Arc::from(Vec::new()),
            needs_me: 0,
            handoffs_dropped: 0,
            handoffs_refused: 0,
            handoffs_skipped: 0,
            handoff_events: Arc::from(Vec::new()),
            cage_drops: Vec::new(),
            cage_dropped: 0,
            driver: DriverView::default(),
            thread: Arc::from(Vec::new()),
            threads: Arc::from(Vec::new()),
            shown_thread: hexe_core::apprentice::driver::thread::ThreadId::main(),
            memory: MemoryView::default(),
            observer: ObserverView::default(),
            namer: NamerView::default(),
        }
    }
}

/// The tool facade over the engine's stores (D0.3). Built per connection from
/// `Arc`-cheap store clones. At Tier 1 it holds **no** send path; at Tier 2 the
/// optional [`Tier2`] context carries the scope-caged send machinery.
pub struct EngineApprenticeTools {
    history: HistoryStore,
    findings: Option<hexe_core::findings::FindingsStore>,
    assets: Option<hexe_core::assets::AssetStore>,
    scope: SharedScope,
    creds: Vec<CredRef>,
    /// The engine's in-memory graph world (EG2), attached exactly as
    /// [`super::graph::GraphApi`] attaches it, so both readers agree.
    world: Arc<hexe_core::graph::SharedWorld>,
    /// The world task's pivot providers (plugins included), as the graph
    /// API asks them.
    pivots: Arc<PivotRegistry>,
    notes: NoteStore,
    /// Where the agent-notes layer is persisted (QA-1290); `None` without a
    /// project. The facade persists after an `add_note`.
    notes_path: Option<PathBuf>,
    /// The project's handoff log (AP1): the dispatch records Recipe, Note and
    /// Refusal handoffs; the Tier-2 path below its Send/Check handoffs.
    handoffs: HandoffLog,
    /// Present only at [`Tier::Send`]; the send/check path plus the cage and
    /// the mutation-confirm queue.
    tier2: Option<Tier2>,
    /// What the operator asked (AP6): set only on the built-in driver's
    /// facade, stamped on every handoff it records. `None` for an MCP
    /// connection, so a client's handoffs never carry the operator's prompt.
    asked: Option<handoffs::Asked>,
    /// The driver's answer token and the reason its parked confirm is denied
    /// with when the token fires (stop, halt, quit; AP6 §4.6). `None` for an
    /// MCP connection.
    stop: Option<(CancellationToken, Arc<StdMutex<DenyReason>>)>,
    /// Who calls through this facade (AP6 §4.1): `Mcp` for a connection,
    /// `Main` or `Task` for the built-in driver's threads.
    role: Role,
    /// `[apprentice] memory` for this facade (`Off` for a bare MCP build).
    memory_mode: MemoryMode,
    /// The main thread's `task_start` (AP6 §16.2): set only on the main
    /// thread's facade, and only with `max_tasks > 0`.
    tasks: Option<TaskHook>,
    /// Project memory (AP6 §14), shared with the slot.
    memory: Arc<MemoryShared>,
    /// Memory writes this facade made (the per-answer limit).
    memory_writes: Arc<std::sync::atomic::AtomicUsize>,
    /// Memory writes for the answer's thread record.
    memory_lines: Arc<StdMutex<Vec<hexe_core::apprentice::driver::thread::MemoryLine>>>,
    /// Where memory activity lines go.
    audit: (Arc<StdMutex<ServerState>>, NoticeTx),
    /// The window's tree (ST4: `ui_snapshot`, `ui_act`); detached for a
    /// facade with no window.
    ui_tree: super::ui_tree::UiBridge,
}

/// What `task_start` calls: the engine's start of an agent task (refused at
/// the open-task cap). A closure so the facade holds no engine handle.
pub(super) type TaskHook = Arc<
    dyn Fn(
            hexe_core::apprentice::tools::TaskStartArgs,
        ) -> Result<hexe_core::apprentice::tools::TaskReceipt, ToolError>
        + Send
        + Sync,
>;

/// What a held Tier-2 call is, for its handoff.
#[derive(Clone, Copy)]
enum Held<'a> {
    /// A `send_request`.
    Send {
        method: &'a str,
        url: &'a str,
        mutating: bool,
    },
    /// A `run_check`.
    Check {
        check_id: &'a str,
        point: &'a str,
        request_id: i64,
        /// The params line shown on the card (SC5 §6).
        params: Option<&'a str>,
    },
}

/// Whether a `run_check` is held for the operator's confirm (spec §13 item
/// 6, settled by the playtest QA-2354): every check is held by default (a
/// check sends many probes; `confirm_checks = true`), unless the policy
/// confirms nothing; with `confirm_checks = false` the send policy decides
/// from the request's method, as before.
fn holds_check(policy: SendPolicy, mutating: bool) -> bool {
    if policy.confirm == ConfirmPolicy::None {
        return false;
    }
    policy.confirm_checks || policy.confirm.confirms(mutating)
}

/// A worker tool run that passed the build, the vet and the scope seal
/// ([`EngineApprenticeTools::vet_tool_run`]): approved with no override.
struct VettedToolRun {
    approved: hexe_core::actions::ApprovedAction,
    /// The target is a stored asset (the job links to it).
    linked: bool,
    /// The tool id the action runs.
    tool: String,
}

/// What the agent is told when `[scanner] active_checks` is off: nothing
/// was sent, and only the operator can change the setting.
fn active_off_text() -> String {
    "active checks are off in this HEXE ([scanner] active_checks = false); nothing was sent, and only the operator can turn them on (Your setup, or Settings › Scanner)".to_owned()
}

/// The Tier-2 send machinery handed to the facade (M11).
struct Tier2 {
    client: Client,
    /// The live check registry (filled in the background at engine start).
    checks: super::scanner::CheckSlot,
    confirms: Arc<ConfirmQueue>,
    state: Arc<StdMutex<ServerState>>,
    ui: NoticeTx,
    send_seq: Arc<AtomicU64>,
    /// The send policy (timeout + confirm policy), independent of the cage.
    policy: SendPolicy,
    /// The engine, weakly (QA-2402): an agent check is recorded as an
    /// ordinary scan task in its task book. Weak so a facade never keeps
    /// the engine alive.
    engine: std::sync::Weak<super::Inner>,
}

impl EngineApprenticeTools {
    /// The world read API over the project's stores and world.
    fn world_graph(&self) -> WorldGraph<'_> {
        let mut g = WorldGraph::new(&self.history, &self.world, &self.pivots)
            .with_scope(self.scope.clone())
            .with_creds(self.creds.clone());
        if let Some(f) = &self.findings {
            g = g.with_findings(f);
        }
        if let Some(a) = &self.assets {
            g = g.with_assets(a);
        }
        g
    }

    /// The deterministic in-code scope cage over the project scope.
    fn cage(&self) -> ScopeCage {
        ScopeCage::new(self.scope.clone())
    }

    /// The agent's scan-time parameter values for `check` (SC5), or the
    /// one reason they are refused (UX `scanner-params.md` §6): a name the
    /// check does not declare, a missing required one, a line break, a value
    /// too long or not a URL, a URL out of scope. Nothing is contacted.
    fn check_params(
        &self,
        _t2: &Tier2,
        check: &hexe_core::scanner::Check,
        given: &std::collections::BTreeMap<String, String>,
    ) -> Result<hexe_core::scanner::CheckParams, String> {
        let specs = check.params();
        let mut params = hexe_core::scanner::CheckParams::new();
        for (name, value) in given {
            let Some(spec) = specs.iter().find(|p| p.name == *name) else {
                return Err(format!("{} has no parameter {name}", check.id()));
            };
            if let Some(problem) = hexe_core::scanner::value_problem(spec, value.as_bytes()) {
                return Err(match problem {
                    hexe_core::scanner::ParamProblem::LineBreak => {
                        format!("{name} contains a line break")
                    }
                    other => format!("{name}: {}", other.message()),
                });
            }
            let url = hexe_core::scanner::absolute_url(value.as_bytes(), "http");
            if hexe_core::scanner::looks_like_url(value.as_bytes())
                && !self.scope.get().url_in_scope(&url)
            {
                let shown = hexe_core::scope::UrlParts::parse(&url)
                    .map(|u| format!("{}://{}:{}/", u.scheme.as_str(), u.host, u.port))
                    .unwrap_or_default();
                return Err(format!("{name} is out of scope · {shown}"));
            }
            params.set(name.clone(), value.clone().into_bytes());
        }
        let missing = check.missing_params(&params);
        if !missing.is_empty() {
            return Err(format!("{} needs {}", check.id(), missing.join(", ")));
        }
        Ok(params)
    }

    /// Builds, vets and **scope-seals** one worker tool run (AT11), with no
    /// spawn: the asset lookup, the tool probe, the argv build (matching,
    /// intrusive refusal, the L5 denylist, the scope check), the bounded name
    /// resolution with every address scope-checked, and the approve with NO
    /// override (QA-310 tool scope). `Err` is the reason nothing may run. The
    /// one path both `run_tool` and the policy's pre-flight take, so a run the
    /// operator is asked about is one this same code would let through.
    async fn vet_tool_run(
        &self,
        inner: &Arc<super::Inner>,
        args: &RunToolArgs,
    ) -> Result<VettedToolRun, String> {
        // Prefer the REAL asset the worker learned the host/service from (so the
        // job links to it and results attach), falling back to a synthetic
        // host/service when the target is not yet a stored asset (e.g. an nmap
        // of a new in-scope host). `linked` says the ids are real (a job for an
        // unlinked target carries no asset FK).
        let (host, service, linked) = match &inner.assets {
            Some(store) => match find_worker_asset(store, args).await {
                Some((h, s)) => (h, s, true),
                None => (worker_host(&args.host), worker_service(args), false),
            },
            None => (worker_host(&args.host), worker_service(args), false),
        };
        // Probe the action's tool once (cached), so an unavailable tool surfaces
        // as a prepare block rather than a spawn. Unknown action → empty map;
        // the core vet refuses it with a clear reason.
        let registry = inner.actions.registry();
        // The tool id the action runs (for the digest), captured before the vet.
        let tool = registry
            .get(&args.action)
            .map(|d| d.tool.clone())
            .unwrap_or_default();
        let tools_map = match registry.get(&args.action) {
            Some(def) => {
                let info = registry.tool(&def.tool).cloned().unwrap_or_else(|| {
                    hexe_core::actions::ToolInfo::known(
                        &def.tool,
                        hexe_core::tools::HostOs::current(),
                    )
                });
                inner.actions.tool_availability(vec![info]).await
            }
            None => std::collections::BTreeMap::new(),
        };
        // Build + vet the argv, all in pure core (no spawn, no DNS yet). The
        // project's configured `[wordlists]` are passed so an ffuf action can
        // run; the worker never chooses the list — the definition's own is used.
        let wordlists = inner.actions.wordlists();
        let prepared = prepare_worker_tool_run(
            &registry,
            &self.scope,
            &args.action,
            &host,
            &service,
            &tools_map,
            &wordlists,
        )
        .map_err(|refusal| refusal.to_string())?;
        // A host named only by hostname is resolved (bounded) and every address
        // scope-checked, exactly as the operator's Run ▸ path does, so a name in
        // scope pointing at an excluded/out-of-scope address is still refused.
        let prepared = match prepared.unresolved_name().map(str::to_owned) {
            Some(name) => {
                let addrs = resolve_target(&name, service.port).await;
                prepared
                    .with_resolved(&addrs, &self.scope)
                    .map_err(|b| b.reason.to_string())?
            }
            None => prepared,
        };
        // THE SCOPE SEAL (QA-310 tool scope): approve with NO override. An
        // out-of-scope or excluded target cannot be approved by the worker,
        // regardless of the autonomy posture or any AllowAlways rule.
        let approved = approve_in_scope(prepared).map_err(|refusal| refusal.to_string())?;
        Ok(VettedToolRun {
            approved,
            linked,
            tool,
        })
    }

    /// The scope pre-flight of a `send_request` (D-T3.3): the request is built
    /// exactly as [`Self::send_request`] builds it and put to the same
    /// [`ScopeCage`]. A drop is recorded like every other cage drop and comes
    /// back as `dropped`; otherwise the report carries what the operator
    /// reads before approving (credential header values masked).
    fn preflight_send(
        &self,
        t2: &Tier2,
        args: &SendRequestArgs,
    ) -> Result<PreflightReport, ToolError> {
        let (target, request, method) = build_send_request(args)?;
        let shown = format!("{method} {}", args.url);
        let mut report = PreflightReport {
            target: Some(format!("{}:{}", target.host, target.port)),
            ..PreflightReport::default()
        };
        if let CageVerdict::Dropped(drop) = self.cage().check_request(&target, &request) {
            let reason = format!("scope cage: {}", drop.reason());
            self.audit_call(
                t2,
                "send_request",
                Call::step("send_request", CallWord::Dropped),
                format!("DROPPED {shown} — {reason}"),
                true,
            );
            self.caged(t2, "send_request", &shown, drop.reason());
            report.dropped = Some(reason);
            return Ok(report);
        }
        report.push("method", &method);
        report.push("url", &args.url);
        // The head as built (HEXE owns Host and the framing headers), one
        // line per header after the request line.
        let raw = request.as_bytes();
        let body = request.body();
        let head = raw
            .get(..raw.len().saturating_sub(body.len()))
            .unwrap_or(raw);
        for line in String::from_utf8_lossy(head).lines().skip(1) {
            let Some((name, value)) = line.split_once(':') else {
                continue;
            };
            if hexe_core::redact::secret_header_name(name.trim()) {
                report.push(
                    "header",
                    &format!("{}: {}", name.trim(), hexe_core::redact::REDACTED),
                );
            } else {
                report.push("header", &format!("{}: {}", name.trim(), value.trim()));
            }
        }
        report.push_body(body);
        Ok(report)
    }

    /// The scope pre-flight of a `run_check`: the stored request's target put
    /// to the cage, and the check, target, request line and point for the
    /// operator. An unknown or intrusive check, a missing row or point is an
    /// error (nothing is asked), as in [`Self::run_check`].
    async fn preflight_check(
        &self,
        t2: &Tier2,
        args: &RunCheckArgs,
    ) -> Result<PreflightReport, ToolError> {
        let check = t2
            .checks
            .get()
            .get(&args.check_id)
            .cloned()
            .ok_or_else(|| ToolError::NotFound(format!("check `{}`", args.check_id)))?;
        // FIRSTRUN: with `[scanner] active_checks` off nobody starts a check
        // that sends, the agent included; said before anything is asked.
        if !t2.checks.policy().active() {
            return Err(ToolError::Unavailable(active_off_text()));
        }
        if check.is_intrusive() {
            return Err(ToolError::Unavailable(format!(
                "check `{}` is intrusive; only the operator can run it",
                args.check_id
            )));
        }
        // SC4 review item 8: a disabled check is never run.
        if check.is_disabled() {
            return Err(ToolError::Unavailable(format!(
                "check `{}` is disabled",
                args.check_id
            )));
        }
        // SC5: the same parameter refusals as `run_check` (no card here).
        self.check_params(t2, &check, &args.params)
            .map_err(ToolError::BadArgs)?;
        let record = self
            .history
            .get(HistoryId(args.request_id))
            .await
            .map_err(|e| ToolError::Internal(e.to_string()))?
            .ok_or_else(|| ToolError::NotFound(format!("request {}", args.request_id)))?;
        let target = Target::new(
            record.summary.scheme,
            record.summary.host.clone(),
            record.summary.port,
        );
        let mut report = PreflightReport {
            target: Some(format!("{}:{}", target.host, target.port)),
            ..PreflightReport::default()
        };
        if let CageVerdict::Dropped(drop) = self.cage().check_request(&target, &record.request) {
            let reason = format!("scope cage: {}", drop.reason());
            self.audit_call(
                t2,
                "run_check",
                Call::step("run_check", CallWord::Dropped),
                format!(
                    "DROPPED {} on request {} — {reason}",
                    check.id(),
                    args.request_id
                ),
                true,
            );
            self.caged(
                t2,
                "run_check",
                &format!("{} on request #{}", check.id(), args.request_id),
                drop.reason(),
            );
            report.dropped = Some(reason);
            return Ok(report);
        }
        report.push("check", &format!("{} ({})", check.name(), check.id()));
        report.push("target", &format!("{}:{}", target.host, target.port));
        let method = String::from_utf8_lossy(record.request.method().unwrap_or(b"GET")).to_string();
        let path = String::from_utf8_lossy(record.request.path().unwrap_or(b"/")).to_string();
        report.push(
            "request",
            &format!("#{} · {method} {path}", args.request_id),
        );
        report.push(
            "point",
            args.point.as_deref().unwrap_or("the first point found"),
        );
        report.push(
            "sends",
            "the check's probes, each scope-checked by the scanner",
        );
        Ok(report)
    }

    /// The scope pre-flight of a `scan` (T2-C): resolve the profile (a bad id
    /// or an intrusive member is an `Err`, asked about by nobody), fetch the
    /// request row, then run the **scope cage** — an out-of-scope target is a
    /// drop (never asked about, zero probes), mirroring [`Self::preflight_check`].
    /// The profile is NOT run here (that is `scan`); this only decides whether
    /// the operator is asked.
    async fn preflight_scan(
        &self,
        t2: &Tier2,
        args: &ScanArgs,
    ) -> Result<PreflightReport, ToolError> {
        let profiles = load_builtin_profiles().map_err(|e| ToolError::Internal(e.to_string()))?;
        let profile = match args
            .profile
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(id) => profiles
                .into_iter()
                .find(|p| p.id() == id)
                .ok_or_else(|| ToolError::NotFound(format!("scan profile `{id}`")))?,
            None => profiles
                .into_iter()
                .next()
                .ok_or_else(|| ToolError::Internal("no built-in scan profiles".into()))?,
        };
        let mut registry = (*t2.checks.get()).clone();
        profile.register_into(&mut registry);
        if !t2.checks.policy().active() {
            return Err(ToolError::Unavailable(active_off_text()));
        }
        if let Some(intrusive) = profile
            .selected_checks(&registry)
            .into_iter()
            .find(|c| c.is_intrusive())
        {
            return Err(ToolError::Unavailable(format!(
                "scan profile `{}` includes the intrusive check `{}`; only the operator can run it",
                profile.id(),
                intrusive.id()
            )));
        }
        let record = self
            .history
            .get(HistoryId(args.request_id))
            .await
            .map_err(|e| ToolError::Internal(e.to_string()))?
            .ok_or_else(|| ToolError::NotFound(format!("request {}", args.request_id)))?;
        let target = Target::new(
            record.summary.scheme,
            record.summary.host.clone(),
            record.summary.port,
        );
        let mut report = PreflightReport {
            target: Some(format!("{}:{}", target.host, target.port)),
            ..PreflightReport::default()
        };
        if let CageVerdict::Dropped(drop) = self.cage().check_request(&target, &record.request) {
            let reason = format!("scope cage: {}", drop.reason());
            self.audit_call(
                t2,
                "scan",
                Call::step("scan", CallWord::Dropped),
                format!(
                    "DROPPED {} on request {} — {reason}",
                    profile.id(),
                    args.request_id
                ),
                true,
            );
            self.caged(
                t2,
                "scan",
                &format!("{} on request #{}", profile.id(), args.request_id),
                drop.reason(),
            );
            report.dropped = Some(reason);
            return Ok(report);
        }
        report.push("profile", profile.id());
        report.push("target", &format!("{}:{}", target.host, target.port));
        let method = String::from_utf8_lossy(record.request.method().unwrap_or(b"GET")).to_string();
        let path = String::from_utf8_lossy(record.request.path().unwrap_or(b"/")).to_string();
        report.push(
            "request",
            &format!("#{} · {method} {path}", args.request_id),
        );
        report.push(
            "point",
            args.point.as_deref().unwrap_or("the first point found"),
        );
        report.push(
            "sends",
            "the profile's probes, each scope-checked by the scanner",
        );
        Ok(report)
    }

    /// The scope pre-flight of a `run_tool`: the argv is built and
    /// scope-sealed by [`Self::vet_tool_run`] (no spawn); a refusal is a drop,
    /// otherwise the report names the action, the target and the argv HEXE
    /// built (secrets redacted, as in the Jobs view).
    async fn preflight_tool(
        &self,
        t2: &Tier2,
        args: &RunToolArgs,
    ) -> Result<PreflightReport, ToolError> {
        let Some(inner) = t2.engine.upgrade() else {
            return Err(ToolError::Unavailable("the engine is shutting down".into()));
        };
        if self.role != Role::Worker || inner.example.is_some() {
            // `run_tool` itself refuses these with its own words.
            return Ok(PreflightReport::default());
        }
        let shown = format!("{} on {}:{}", args.action, args.host, args.port);
        let mut report = PreflightReport {
            target: Some(format!("{}:{}", args.host.trim(), args.port)),
            ..PreflightReport::default()
        };
        match self.vet_tool_run(&inner, args).await {
            Err(reason) => {
                self.caged(t2, "run_tool", &shown, &reason);
                report.dropped = Some(reason);
            }
            Ok(vetted) => {
                report.push("action", &args.action);
                report.push("tool", &vetted.tool);
                report.push("target", &format!("{}:{}", args.host.trim(), args.port));
                report.push(
                    "argv",
                    &vetted.approved.prepared().argv_redacted().join(" "),
                );
            }
        }
        Ok(report)
    }

    /// Records a Tier-2 audit line in the drawer's activity log.
    fn audit(&self, t2: &Tier2, kind: &str, detail: impl Into<String>, is_error: bool) {
        record(&t2.state, kind, detail, is_error);
        notify_changed(&t2.ui);
    }

    /// Records a Tier-2 audit line that is also a step of a call (`call`):
    /// the window's tool line says what that step was.
    fn audit_call(
        &self,
        t2: &Tier2,
        kind: &str,
        call: Call,
        detail: impl Into<String>,
        is_error: bool,
    ) {
        if let Ok(mut s) = t2.state.lock() {
            s.push_call(kind, detail, is_error, Some(call));
        }
        notify_changed(&t2.ui);
    }

    /// Records a scope-cage drop: the cage view's list and a Refusal handoff.
    fn caged(&self, t2: &Tier2, tool: &str, what: &str, reason: &str) {
        if let Ok(mut s) = t2.state.lock() {
            s.push_drop(tool, what, reason);
        }
        self.record(HandoffDraft::refusal(handoffs::cage_refusal(
            tool, what, reason,
        )));
    }

    /// Records `draft` stamped with what was asked (AP6).
    fn record(&self, draft: HandoffDraft) -> u64 {
        self.handoffs.record(self.stamp(draft))
    }

    /// `draft` with [`Self::asked`] when it has none.
    fn stamp(&self, mut draft: HandoffDraft) -> HandoffDraft {
        if draft.asked.is_none() {
            draft.asked = self.asked.clone();
        }
        draft
    }

    /// The same facade, denying its parked confirm with `reason` when
    /// `token` fires (the driver's answer was stopped, halted or closed).
    #[allow(dead_code)] // the driver's stop (AP6), called by the prompt line
    fn with_stop(mut self, token: CancellationToken, reason: Arc<StdMutex<DenyReason>>) -> Self {
        self.stop = Some((token, reason));
        self
    }

    /// The same facade, stamping `asked` on its handoffs (the driver's).
    pub(super) fn with_asked(mut self, asked: handoffs::Asked) -> Self {
        self.asked = Some(asked);
        self
    }

    /// The same facade for a thread of the built-in driver: its role and
    /// the memory mode it sees (AP6 §4.1, §14.3).
    pub(super) fn with_role(mut self, role: Role, memory: MemoryMode) -> Self {
        self.role = role;
        self.memory_mode = memory;
        self
    }

    /// The same facade for a background turn of the built-in driver (AP6
    /// §15, §17): `role` (observer or namer), no send path at all (whatever
    /// the server's tier), no `task_start`, memory as `memory` says (the
    /// namer always off).
    pub(super) fn background(mut self, role: Role, memory: MemoryMode) -> Self {
        debug_assert!(role.is_background());
        self.tier2 = None;
        self.tasks = None;
        self.role = role;
        self.memory_mode = if role == Role::Namer {
            MemoryMode::Off
        } else {
            memory
        };
        self
    }

    /// The same facade with `task_start` wired (the main thread's only).
    pub(super) fn with_tasks(mut self, hook: TaskHook) -> Self {
        self.tasks = Some(hook);
        self
    }

    /// The same facade as an MCP client sees it with `memory` (read-only
    /// memory tools, user decision).
    #[allow(dead_code)] // the MCP accept loop and the tests
    pub(super) fn for_mcp(mut self, memory: MemoryMode) -> Self {
        self.role = Role::Mcp;
        self.memory_mode = memory;
        // CQ-10: one token per connection. `client_gone` fires it, and a
        // confirm this connection has parked (or parks later) is denied.
        self.stop = Some((
            CancellationToken::new(),
            Arc::new(StdMutex::new(DenyReason::ClientGone)),
        ));
        self
    }

    /// What the caller is told about a held `what` that was not approved:
    /// the operator's own denial reads as before, any other one names its
    /// true reason (`the request was denied · client disconnected`, CQ-10).
    fn denied_text(&self, handoff: u64, what: &str) -> String {
        match self.handoffs.get(handoff).map(|h| h.state) {
            Some(hexe_core::apprentice::HandoffState::Denied(r)) if r != DenyReason::User => {
                format!("the {what} was {}", r.label())
            }
            _ => format!("operator denied the {what}"),
        }
    }

    /// Awaits the operator's confirmation for a held request. The queue
    /// records its Send/Check handoff (`pending`) and moves it at the decision.
    /// Returns the handoff id, true only on an explicit approval (a
    /// drop/shutdown denies: fail closed) and the handoff's in-flight mark,
    /// which the caller keeps until the result is recorded.
    async fn await_confirm(
        &self,
        t2: &Tier2,
        method: &str,
        url: &str,
        request: &[u8],
        held: Held<'_>,
    ) -> (u64, bool, Option<InFlight>) {
        let draft = |confirm_id: u64| match held {
            Held::Send {
                method,
                url,
                mutating,
            } => HandoffDraft::new(
                Payload::Send(SendPayload {
                    method: method.to_owned(),
                    url: url.to_owned(),
                    mutating,
                    cage: CageNote::InScope,
                    confirm_id,
                    result: None,
                }),
                "send_request",
                true,
                "held for your confirm",
            ),
            Held::Check {
                check_id,
                point,
                request_id,
                params,
            } => HandoffDraft::new(
                Payload::Check(CheckPayload {
                    check_id: check_id.to_owned(),
                    point: point.to_owned(),
                    request_id,
                    cage: CageNote::InScope,
                    confirm_id: Some(confirm_id),
                    result: None,
                    params: params.map(str::to_owned),
                }),
                "run_check",
                true,
                "held for your confirm",
            ),
        };
        let tool = match held {
            Held::Send { .. } => "send_request",
            Held::Check { .. } => "run_check",
        };
        let draft = |confirm_id: u64| self.stamp(draft(confirm_id));
        let (id, handoff, rx, in_flight) = t2.confirms.enqueue(method, url, request, draft);
        let call = |word| Call {
            tool,
            word,
            confirm: Some(id),
        };
        self.audit_call(
            t2,
            "confirm",
            call(CallWord::Waiting),
            format!("awaiting operator approval: {method} {url} (#{id})"),
            false,
        );
        let approved = match &self.stop {
            None => rx.await.unwrap_or(false),
            Some((token, reason)) => {
                let mut rx = rx;
                tokio::select! {
                    biased;
                    r = &mut rx => r.unwrap_or(false),
                    _ = token.cancelled() => {
                        let reason = *reason.lock().unwrap_or_else(PoisonError::into_inner);
                        t2.confirms.decide(id, false, reason);
                        // Decided now, or already by the operator a moment
                        // before: either way the answer is read from the queue.
                        rx.await.unwrap_or(false)
                    }
                }
            }
        };
        // QA-2350: a denial names the request and why (`denied · window
        // hidden`, `denied · lens left`, `denied · halted`), never silently.
        let why = match self.handoffs.get(handoff).map(|h| h.state) {
            Some(hexe_core::apprentice::HandoffState::Denied(r)) if !approved => {
                format!(" · {}", r.label())
            }
            _ => String::new(),
        };
        self.audit_call(
            t2,
            "confirm",
            call(if approved {
                CallWord::Approved
            } else {
                CallWord::Denied
            }),
            format!(
                "{} {method} {url} (#{id}){why}",
                if approved { "approved" } else { "denied" }
            ),
            !approved,
        );
        (handoff, approved, in_flight)
    }
}

impl ApprenticeTools for EngineApprenticeTools {
    fn ui_snapshot(
        &self,
        args: hexe_core::apprentice::ui_tools::UiSnapshotArgs,
    ) -> impl std::future::Future<
        Output = Result<hexe_core::apprentice::ui_tools::UiSnapshot, ToolError>,
    > + Send {
        let bridge = self.ui_tree.clone();
        async move { bridge.snapshot(args).await }
    }

    fn ui_act(
        &self,
        args: hexe_core::apprentice::ui_tools::UiActArgs,
    ) -> impl std::future::Future<
        Output = Result<hexe_core::apprentice::ui_tools::UiActOutcome, ToolError>,
    > + Send {
        let bridge = self.ui_tree.clone();
        async move { bridge.act(args).await }
    }

    /// CQ-10: the MCP client hung up. Its parked confirm is denied (`denied
    /// · client disconnected`) at once, so the card can no longer be
    /// approved and the parked call returns, which ends the connection task
    /// and drops the connected count.
    fn client_gone(&self) {
        if self.role == Role::Mcp {
            if let Some((token, _)) = &self.stop {
                token.cancel();
            }
        }
    }

    /// QA-CQ3-1: the client queued more behind a running call than the
    /// server reads ahead, so nothing can watch for its hang-up any more.
    /// A held send must never wait unwatched: what this connection has
    /// parked, and what it parks from now on, is denied (`denied · client
    /// backlog`). Its other calls are served as before.
    fn client_unwatched(&self) {
        if self.role == Role::Mcp {
            if let Some((token, reason)) = &self.stop {
                if !token.is_cancelled() {
                    *reason.lock().unwrap_or_else(PoisonError::into_inner) =
                        DenyReason::ClientBacklog;
                }
                token.cancel();
            }
        }
    }

    async fn query_history(&self, args: QueryHistoryArgs) -> Result<HistoryDigest, ToolError> {
        // QA-2154: the observer runs unasked (and, with `observe_remote`,
        // uploads): it gets the digest's redaction here too, and no text
        // search, which runs over header values and would answer "is this
        // cookie value in history?" one guess at a time.
        let observer = self.role == Role::Observer;
        if observer && args.text.as_deref().is_some_and(|t| !t.is_empty()) {
            return Err(ToolError::BadArgs(
                "the observer filters by host, method and source only (text search reads header values)"
                    .into(),
            ));
        }
        let limit = args
            .limit
            .unwrap_or(DEFAULT_HISTORY_LIMIT)
            .clamp(1, MAX_HISTORY_LIMIT);
        let sources = match args.source.as_deref() {
            Some(s) => vec![ToolSource::from_db(s)],
            None => Vec::new(),
        };
        let query = HistoryQuery {
            text: args.text.filter(|t| !t.is_empty()),
            host: args.host.filter(|h| !h.is_empty()),
            method: args.method.filter(|m| !m.is_empty()),
            sources,
            // One extra row tells us whether more match (truncation flag).
            limit: limit + 1,
            ..Default::default()
        };
        let rows = self
            .history
            .query(query)
            .await
            .map_err(|e| ToolError::Internal(e.to_string()))?;
        let truncated = rows.len() as u32 > limit;
        let rows: Vec<HistoryHit> = rows
            .into_iter()
            .take(limit as usize)
            .map(|r| HistoryHit {
                id: r.id.0,
                source: r.source.as_db(),
                method: r.method.clone(),
                origin: if observer {
                    observer_origin(&r.origin())
                } else {
                    r.origin()
                },
                // QA-2401: the main thread sees values, except one that is
                // or looks like a secret (`?token=…`, a token in the path).
                path: if observer {
                    apprentice::observer::path_names(&r.url)
                } else {
                    apprentice::observer::redact_target(&r.url)
                },
                status: r.status,
                mime: r.mime.map(|m| m.as_str().to_owned()),
                request_len: r.request_len,
            })
            .collect();
        Ok(HistoryDigest {
            returned: rows.len(),
            truncated,
            rows,
        })
    }

    async fn get_entity(&self, args: GetEntityArgs) -> Result<EntitySummary, ToolError> {
        // EG5: every ref accepted before still parses to the same node; the
        // world answers through the bounded digest (spec §3: tech, scope
        // reason, first/last seen, sources, canary counts, tags; never the
        // user's note), and nothing here touches the target.
        let entity = parse_entity_ref(&args.node)?;
        // QA-CQ3-T1: an id with an empty part names nothing (`param:`,
        // `jwt:`, `value:=`); the stores would match it against everything
        // and a node was made up from it.
        if entity.to_node().as_ref().is_some_and(empty_id) {
            return Err(ToolError::BadArgs(
                "the node id is empty or incomplete (`kind:key`, `value:name=value`)".into(),
            ));
        }
        // QA-2154: the observer never reads a value the digest withholds:
        // no value/JWT/credential node in or out, request and endpoint
        // labels redacted like the digest, no pivots or enrichment lines.
        let observer = self.role == Role::Observer;
        if observer && entity.to_node().as_ref().is_some_and(observer_withheld) {
            return Err(ToolError::BadArgs(
                "the observer reads no parameter values, tokens or credentials".into(),
            ));
        }
        let world = self.world_graph();
        let digest = world
            .digest(&entity)
            .await
            .map_err(|e| ToolError::Internal(e.to_string()))?;
        if !digest.held {
            // CQ-20: a ref that only parses is not an entity. The project
            // holds nothing behind it, so the answer is "not found", never
            // a node made up from the ref's own text.
            let building = if digest.building {
                " (the graph is still reading history)"
            } else {
                ""
            };
            return Err(ToolError::NotFound(format!(
                "entity `{}`{building}",
                digest.node.node
            )));
        }
        let groups = digest
            .neighbors
            .into_iter()
            .take(MAX_GRAPH_ROWS)
            .map(|g| NeighborGroupView {
                edge: g.edge,
                total: g.total,
                sample: g
                    .sample
                    .into_iter()
                    .filter_map(|v| digest_view(v, observer))
                    .take(MAX_GRAPH_ROWS)
                    .collect(),
            })
            .collect();
        // The asked node itself was checked above: never withheld here.
        let top = digest_view(digest.node.clone(), observer).unwrap_or(digest.node);
        let mut facts = EntityFactsView {
            tech: digest.tech,
            scope: digest.scope,
            first_seen: digest.first_seen,
            last_seen: digest.last_seen,
            sources: digest.sources,
            canaries: digest
                .canaries
                .into_iter()
                .map(|c| CanaryCountView {
                    canary: c.canary,
                    hits: c.hits,
                })
                .collect(),
            tags: digest.tags,
            building: digest.building,
        };
        if observer {
            // The observer reads no user writing either: tags are the
            // user's words (the note never reaches anyone).
            facts.tags.clear();
            return Ok(EntitySummary {
                node: top,
                neighbors: groups,
                pivots: Vec::new(),
                enrichment: Vec::new(),
                facts,
            });
        }
        let pivots = digest.pivots.into_iter().take(MAX_GRAPH_ROWS).collect();
        Ok(EntitySummary {
            node: top,
            neighbors: groups,
            pivots,
            enrichment: digest.enrichment.into_iter().take(MAX_GRAPH_ROWS).collect(),
            facts,
        })
    }

    async fn list_insertion_points(
        &self,
        args: ListPointsArgs,
    ) -> Result<InsertionSummary, ToolError> {
        let record = self
            .history
            .get(HistoryId(args.request_id))
            .await
            .map_err(|e| ToolError::Internal(e.to_string()))?
            .ok_or_else(|| ToolError::NotFound(format!("request {}", args.request_id)))?;
        // SC4 (`insertion-structural.md` §9.7): the structural points too,
        // marked, after the value points, read-only like the rest.
        let discovery = discover_with(
            &record.request,
            DiscoverOptions {
                structural: true,
                ..DiscoverOptions::default()
            },
        );
        let omitted = discovery.json_omitted.any();
        let structural = discovery.structural.into_iter().map(|p| (p, true));
        let all = discovery
            .points
            .into_iter()
            .map(|p| (p, false))
            .chain(structural);
        let mut points: Vec<PointView> = Vec::new();
        let mut truncated = omitted;
        for (p, structural) in all {
            if points.len() == MAX_POINTS {
                truncated = true;
                break;
            }
            points.push(PointView {
                // A param name is traffic text: escaped like the digest
                // (QA-EG5-4), plain names unchanged.
                name: hexe_core::transmuter::selection::escape_display(p.name.as_bytes(), 128),
                context: p.context.taxonomy(),
                // A structural encoding carries the request's own name
                // (`AppendPair`): its short label, never its fields.
                encoding: if structural {
                    p.encoding.label().to_owned()
                } else {
                    format!("{:?}", p.encoding).to_ascii_lowercase()
                },
                structural,
            });
        }
        Ok(InsertionSummary {
            request_id: args.request_id,
            returned: points.len(),
            truncated,
            points,
        })
    }

    async fn add_note(&self, args: AddNoteArgs) -> Result<NoteReceipt, ToolError> {
        if args.body.trim().is_empty() {
            return Err(ToolError::BadArgs("a note needs a body".into()));
        }
        let note = self
            .notes
            .add(&args.node, args.title.as_deref(), &args.body);
        // Persist the quarantined layer so the note (and its review state)
        // survives a restart (QA-1290).
        persist_notes(&self.notes, &self.notes_path);
        Ok(NoteReceipt {
            id: note.id,
            source: note.source.tag().to_owned(),
            status: note.status.label().to_owned(),
            node: note.node,
        })
    }

    // cook_recipe uses the pure default trait implementation (no engine state).

    // ---- Tier 2 (M11): scope-caged send ---------------------------------

    async fn send_request(&self, args: SendRequestArgs) -> Result<SendOutcome, ToolError> {
        let Some(t2) = &self.tier2 else {
            return Err(ToolError::Unavailable(
                "Tier 2 (scope-caged send) is not enabled".into(),
            ));
        };
        let url = args.url.clone();
        let (target, request, method) = build_send_request(&args)?;
        let mutating = apprentice::is_mutating_method(&method);
        let shown = format!("{method} {url}");

        // THE CAGE: a deterministic in-code scope check at the request layer,
        // before anything leaves the box. Out-of-scope is dropped — not sent,
        // not queued — regardless of any prompt.
        if let CageVerdict::Dropped(drop) = self.cage().check_request(&target, &request) {
            let reason = format!("scope cage: {}", drop.reason());
            self.audit_call(
                t2,
                "send_request",
                Call::step("send_request", CallWord::Dropped),
                format!("DROPPED {shown} — {reason}"),
                true,
            );
            self.caged(t2, "send_request", &shown, drop.reason());
            return Ok(dropped_send(mutating, false, reason));
        }

        // Sends that the confirm policy holds wait for the operator (the
        // agent's own intercept window). By default only state-changing methods
        // confirm; `[apprentice] confirm = "all"` holds every send (QA-1342).
        // Fail closed: a denial or a drop does not send. The cage above is
        // independent — scope is enforced regardless of this policy.
        let mut awaited = false;
        let mut handoff = None;
        // Held until this call returns: the approved card cannot be deleted
        // while its send is under way (its result would be lost).
        let mut _in_flight = None;
        if t2.policy.confirm.confirms(mutating) {
            awaited = true;
            let held = Held::Send {
                method: &method,
                url: &url,
                mutating,
            };
            let (id, approved, mark) = self
                .await_confirm(t2, &method, &url, request.as_bytes(), held)
                .await;
            handoff = Some(id);
            _in_flight = mark;
            if !approved {
                return Ok(dropped_send(
                    mutating,
                    true,
                    self.denied_text(id, "request"),
                ));
            }
            // Re-cage after the (possibly slow) confirmation: the scope may
            // have changed under us.
            if let CageVerdict::Dropped(drop) = self.cage().check_request(&target, &request) {
                let reason = format!("scope cage (post-confirm): {}", drop.reason());
                self.audit_call(
                    t2,
                    "send_request",
                    Call::step("send_request", CallWord::Dropped),
                    format!("DROPPED {shown} — {reason}"),
                    true,
                );
                if let Ok(mut s) = t2.state.lock() {
                    s.push_drop("send_request", &shown, drop.reason());
                }
                // One call, one handoff: the Send card itself reads denied.
                self.handoffs.deny(id, DenyReason::Cage);
                return Ok(dropped_send(mutating, true, reason));
            }
        }

        let engine = SendEngine::new(t2.client.clone());
        let cancel = CancellationToken::new();
        let params = SendParams {
            timeout: Some(t2.policy.timeout),
            ..SendParams::default()
        };
        let seq = t2.send_seq.fetch_add(1, Ordering::Relaxed) + 1;
        match engine
            .single_exchange(&target, &request, &params, &cancel)
            .await
        {
            Ok(exchange) => {
                let status = exchange.response.status_code();
                let response_len = exchange.response.as_bytes().len() as u64;
                let history_id = self.record_sent(t2, &target, &exchange, seq).await;
                if let Some(h) = handoff {
                    self.handoffs
                        .finish_send(h, SendResult { status, history_id });
                }
                self.audit_call(
                    t2,
                    "send_request",
                    Call::step("send_request", CallWord::Sent),
                    format!(
                        "sent {shown} → {}{}",
                        status.map(|s| s.to_string()).unwrap_or_else(|| "?".into()),
                        history_id
                            .map(|h| format!(" (row {h})"))
                            .unwrap_or_default()
                    ),
                    false,
                );
                Ok(SendOutcome {
                    sent: true,
                    dropped: None,
                    mutating,
                    awaited_confirm: awaited,
                    status,
                    response_len: Some(response_len),
                    history_id,
                })
            }
            Err(e) => {
                let history_id = self.record_failed(t2, &target, &request, &e, seq).await;
                if let Some(h) = handoff {
                    self.handoffs.finish_send(
                        h,
                        SendResult {
                            status: None,
                            history_id,
                        },
                    );
                }
                self.audit_call(
                    t2,
                    "send_request",
                    Call::step("send_request", CallWord::Failed),
                    format!("send failed {shown}: {e}"),
                    true,
                );
                Ok(SendOutcome {
                    sent: true,
                    dropped: None,
                    mutating,
                    awaited_confirm: awaited,
                    status: None,
                    response_len: None,
                    history_id,
                })
            }
        }
    }

    async fn run_check(&self, args: RunCheckArgs) -> Result<CheckOutcome, ToolError> {
        let Some(t2) = &self.tier2 else {
            return Err(ToolError::Unavailable(
                "Tier 2 (scope-caged send) is not enabled".into(),
            ));
        };
        let check = t2
            .checks
            .get()
            .get(&args.check_id)
            .cloned()
            .ok_or_else(|| ToolError::NotFound(format!("check `{}`", args.check_id)))?;
        // An intrusive check changes state or can lock an account: the agent
        // never runs one, whatever the operator's own setting is.
        // FIRSTRUN: with `[scanner] active_checks` off nobody starts a check
        // that sends, the agent included; said before anything is asked.
        if !t2.checks.policy().active() {
            return Err(ToolError::Unavailable(active_off_text()));
        }
        if check.is_intrusive() {
            return Err(ToolError::Unavailable(format!(
                "check `{}` is intrusive; only the operator can run it",
                args.check_id
            )));
        }
        // SC4 review item 8: a disabled check is never run.
        if check.is_disabled() {
            return Err(ToolError::Unavailable(format!(
                "check `{}` is disabled",
                args.check_id
            )));
        }
        // SC5: scan-time parameters are checked before anything else is
        // asked or sent; a refusal is a Refusal card, never queued.
        let params = match self.check_params(t2, &check, &args.params) {
            Ok(p) => p,
            Err(reason) => {
                self.audit_call(
                    t2,
                    "run_check",
                    Call::step("run_check", CallWord::Failed),
                    format!("refused: {reason}"),
                    true,
                );
                self.record(HandoffDraft::refusal(handoffs::tool_refusal(
                    "run_check",
                    &format!("Refused · {reason}"),
                    None,
                )));
                return Err(ToolError::BadArgs(reason));
            }
        };
        let record = self
            .history
            .get(HistoryId(args.request_id))
            .await
            .map_err(|e| ToolError::Internal(e.to_string()))?
            .ok_or_else(|| ToolError::NotFound(format!("request {}", args.request_id)))?;
        let target = Target::new(
            record.summary.scheme,
            record.summary.host.clone(),
            record.summary.port,
        );
        let template = record.request.clone();

        let discovery = discover(&template);
        let point =
            match &args.point {
                Some(name) => discovery
                    .points
                    .iter()
                    .find(|p| p.name == *name)
                    .cloned()
                    .ok_or_else(|| ToolError::NotFound(format!("insertion point `{name}`")))?,
                None => discovery.points.first().cloned().ok_or_else(|| {
                    ToolError::BadArgs("no insertion points on that request".into())
                })?,
            };
        // Rule 7: validate the point against the template before use.
        InsertionPoints::new(&template, vec![point.clone()])
            .map_err(|e| ToolError::BadArgs(e.to_string()))?;

        // THE CAGE: refuse out-of-scope before any probe (the runner gates too).
        if let CageVerdict::Dropped(drop) = self.cage().check_request(&target, &template) {
            let reason = format!("scope cage: {}", drop.reason());
            self.audit_call(
                t2,
                "run_check",
                Call::step("run_check", CallWord::Dropped),
                format!(
                    "DROPPED {} on request {} — {reason}",
                    check.id(),
                    args.request_id
                ),
                true,
            );
            self.caged(
                t2,
                "run_check",
                &format!("{} on request #{}", check.id(), args.request_id),
                drop.reason(),
            );
            return Ok(dropped_check(check.id(), reason));
        }

        // A check against a state-changing request confirms; `confirm = "all"`
        // confirms every check regardless of method (QA-1342). The cage above
        // is independent — scope is enforced whatever the confirm policy.
        let method = String::from_utf8_lossy(template.method().unwrap_or(b"GET")).to_string();
        let mutating = apprentice::is_mutating_method(&method);
        // Held until this call returns (see `send_request`).
        let mut _in_flight = None;
        let held_handoff = if holds_check(t2.policy, mutating) {
            // SC5 §6: the parameters are part of what is approved: shown
            // with the request (a secret as `•••`); the call's values are
            // fixed before it is queued, so nothing else can run.
            let line = crate::scan_params::params_line(check.params(), &params);
            let shown = match &line {
                Some(p) => format!(
                    "run_check {} @ request {} · params {p}",
                    check.id(),
                    args.request_id
                ),
                None => format!("run_check {} @ request {}", check.id(), args.request_id),
            };
            let held = Held::Check {
                check_id: check.id(),
                point: &point.name,
                request_id: args.request_id,
                params: line.as_deref(),
            };
            let (id, approved, mark) = self
                .await_confirm(t2, &method, &shown, template.as_bytes(), held)
                .await;
            _in_flight = mark;
            if !approved {
                return Ok(dropped_check(check.id(), self.denied_text(id, "check")));
            }
            Some(id)
        } else {
            None
        };
        let point_name = point.name.clone();

        // The scope-attached scanner is the one send path for checks; the
        // project scope is ALWAYS attached, so every probe is gated. Agent
        // probes are tagged `ToolSource::Apprentice` + the apprentice listener
        // port so an audit never mistakes them for an operator scan (QA-1341).
        let runner = ScanRunner::new(SendEngine::new(t2.client.clone()))
            .with_policy(t2.checks.policy().clone())
            .with_scope(self.scope.clone())
            .with_history(self.history.clone())
            .with_source(ToolSource::Apprentice)
            .with_listener_port(APPRENTICE_LISTENER_PORT)
            .with_session_tag()
            .with_params(SendParams {
                timeout: Some(t2.policy.timeout),
                ..SendParams::default()
            });
        debug_assert!(
            runner.has_scope(),
            "the agent check runner must gate on scope"
        );
        let insertion = InsertionTarget::at_point(target.clone(), template.clone(), point.clone());
        let cancel = CancellationToken::new();
        // QA-2402: the run is an ordinary scan task (Scanner / Jobs › scans,
        // marked as the Apprentice's), its issues in the Issues list. The
        // runner above stays the one send path; the task only records it.
        let (task, result) = match t2.engine.upgrade() {
            Some(inner) => {
                let mut spec = ScanSpec::new(target, template, point, check.clone());
                spec.base_row = Some(args.request_id);
                spec.params = params.clone();
                let ran = super::scanner::run_agent_scan(
                    &inner, spec, &runner, &check, &insertion, cancel,
                )
                .await;
                (ran.task, ran.result)
            }
            None => {
                let seq = t2.send_seq.fetch_add(1, Ordering::Relaxed) + 1;
                let scan_id = format!("apprentice-check-{seq}");
                (
                    None,
                    runner
                        .run_with_params(&check, &insertion, &params, &scan_id, &cancel)
                        .await,
                )
            }
        };
        let task = task.map(|(id, number)| CheckTaskRef {
            id: id.as_str().to_owned(),
            number,
        });
        match result {
            Ok(report) => {
                let (verdict, reason) = match &report.verdict {
                    Verdict::Matched(_) => ("matched", None),
                    Verdict::NotMatched => ("not_matched", None),
                    Verdict::Inconclusive { reason } => ("inconclusive", Some(reason.clone())),
                    Verdict::NotApplicable { reason } => ("not_applicable", Some(reason.clone())),
                };
                let issue = report.verdict.issue().map(|i| CheckIssueView {
                    check_id: i.check_id.clone(),
                    name: i.name.clone(),
                    severity: i.severity.label().to_owned(),
                    confidence: (i.confidence.clamp(0.0, 1.0) * 100.0).round() as u8,
                    matcher: i.hit.matcher_id.as_str().to_owned(),
                    context: i.insertion.taxonomy(),
                });
                self.audit_call(
                    t2,
                    "run_check",
                    Call::step("run_check", CallWord::Ran),
                    format!(
                        "{} → {verdict} ({} request(s))",
                        check.id(),
                        report.requests_sent
                    ),
                    false,
                );
                self.check_handoff(
                    held_handoff,
                    check.id(),
                    &point_name,
                    args.request_id,
                    CheckResult {
                        verdict: verdict.to_owned(),
                        requests_sent: report.requests_sent,
                        task: task.clone(),
                    },
                );
                Ok(CheckOutcome {
                    check_id: check.id().to_owned(),
                    verdict: verdict.to_owned(),
                    reason,
                    requests_sent: report.requests_sent,
                    issue,
                })
            }
            Err(e) => {
                let reason = e.to_string();
                self.audit_call(
                    t2,
                    "run_check",
                    Call::step("run_check", CallWord::Failed),
                    format!("rejected: {reason}"),
                    true,
                );
                match held_handoff {
                    // Approved, then the run was refused: the Check card says so.
                    Some(id) => {
                        self.handoffs.finish_check(
                            id,
                            CheckResult {
                                verdict: "rejected".into(),
                                requests_sent: 0,
                                task,
                            },
                        );
                    }
                    None => {
                        self.record(HandoffDraft::refusal(handoffs::tool_refusal(
                            "run_check",
                            &format!("{} could not run", check.id()),
                            Some(&reason),
                        )));
                    }
                }
                Ok(dropped_check(check.id(), reason))
            }
        }
    }

    // ---- Tier 2 (T2 Lane B): OAST ---------------------------------------

    async fn oast(&self, args: OastArgs) -> Result<OastDigest, ToolError> {
        let Some(t2) = &self.tier2 else {
            return Err(ToolError::Unavailable(
                "the OAST tool needs the Apprentice server at Tier 2".into(),
            ));
        };
        let Some(inner) = t2.engine.upgrade() else {
            return Err(ToolError::Unavailable("the engine is shutting down".into()));
        };
        let action = args.action.trim().to_ascii_lowercase();
        match action.as_str() {
            "mint" => {
                let handle = inner.oast.handle().ok_or_else(|| {
                    ToolError::Unavailable("the OAST client is not running".into())
                })?;
                let label = args
                    .label
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let payload = handle
                    .generate_payload(label, PayloadOptions::default(), Some("apprentice".into()))
                    .map_err(|e| ToolError::Internal(e.to_string()))?;
                let view = OastPayloadView {
                    host: oast_host(&payload),
                    payload_id: payload.id().as_str().to_owned(),
                    custom_data: payload.custom_data().map(str::to_owned),
                };
                self.audit(
                    t2,
                    "oast",
                    format!("minted OAST payload {}", view.host),
                    false,
                );
                Ok(OastDigest {
                    action,
                    minted: Some(view),
                    interactions: Vec::new(),
                    returned: 0,
                    total: 0,
                    truncated: false,
                })
            }
            "poll" => {
                // Trigger a fresh poll; then read what the server has recorded so
                // far (retrieval, not ingestion — no raw packet bytes).
                if let Some(handle) = inner.oast.handle() {
                    handle.poll_now();
                }
                // The store alone may be open: Signals reads it with Oracle off.
                let on = inner.oast.options.is_some();
                let store = inner.oast.store().filter(|_| on).ok_or_else(|| {
                    ToolError::Unavailable("the OAST client is not running".into())
                })?;
                let limit = cap_rows(args.limit, MAX_OAST_ROWS);
                let mut query = OastQuery::all();
                query.newest_first = true;
                query.limit = limit;
                let rows = store
                    .query(query)
                    .await
                    .map_err(|e| ToolError::Internal(e.to_string()))?;
                let total = store
                    .count(OastQuery::all())
                    .await
                    .unwrap_or(rows.len() as u64) as usize;
                let interactions: Vec<OastInteractionView> =
                    rows.iter().take(limit).map(interaction_view).collect();
                let returned = interactions.len();
                self.audit(
                    t2,
                    "oast",
                    format!("polled OAST → {returned} interaction(s)"),
                    false,
                );
                Ok(OastDigest {
                    action,
                    minted: None,
                    interactions,
                    returned,
                    total,
                    truncated: total > returned,
                })
            }
            other => Err(ToolError::BadArgs(format!(
                "unknown oast action `{other}` (use `mint` or `poll`)"
            ))),
        }
    }

    // ---- Tier 2 (T2 Lane B): canary -------------------------------------

    async fn canary(&self, args: CanaryArgs) -> Result<CanaryDigest, ToolError> {
        let Some(t2) = &self.tier2 else {
            return Err(ToolError::Unavailable(
                "the canary tool needs the Apprentice server at Tier 2".into(),
            ));
        };
        let Some(inner) = t2.engine.upgrade() else {
            return Err(ToolError::Unavailable("the engine is shutting down".into()));
        };
        // Reach the canary engine's persisting mutators through an EngineHandle
        // built on the weakly-held engine (same stores the operator uses).
        let handle = EngineHandle {
            inner: inner.clone(),
        };
        let engine = handle.canary();
        let action = args.action.trim().to_ascii_lowercase();
        match action.as_str() {
            "create" => {
                let label = args
                    .label
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| ToolError::BadArgs("a canary needs a label".into()))?;
                let canary = handle
                    .canary_create(label)
                    .map_err(|e| ToolError::Internal(e.to_string()))?;
                self.audit(
                    t2,
                    "canary",
                    format!("created canary {}", canary.id.as_str()),
                    false,
                );
                Ok(CanaryDigest {
                    action,
                    created: Some(canary_view(&canary)),
                    canaries: Vec::new(),
                    hits: Vec::new(),
                    returned: 0,
                    truncated: false,
                })
            }
            "list" => {
                // The user's canaries (never the scan-owned ones, SC8.c).
                let canaries: Vec<CanaryView> =
                    engine.tab_canaries().iter().map(canary_view).collect();
                let returned = canaries.len();
                Ok(CanaryDigest {
                    action,
                    created: None,
                    canaries,
                    hits: Vec::new(),
                    returned,
                    truncated: false,
                })
            }
            "hits" => {
                let limit = cap_rows(args.limit, MAX_CANARY_ROWS);
                let filter = match args.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    Some(id) => Some(
                        hexe_core::canary::CanaryId::parse(id)
                            .map_err(|e| ToolError::BadArgs(e.to_string()))?,
                    ),
                    None => None,
                };
                let mut all = engine.tab_hits();
                if let Some(id) = &filter {
                    all.retain(|h| &h.canary == id);
                }
                let total = all.len();
                let hits: Vec<CanaryHitView> =
                    all.iter().rev().take(limit).map(canary_hit_view).collect();
                let returned = hits.len();
                Ok(CanaryDigest {
                    action,
                    created: None,
                    canaries: Vec::new(),
                    hits,
                    returned,
                    truncated: total > returned,
                })
            }
            other => Err(ToolError::BadArgs(format!(
                "unknown canary action `{other}` (use `create`, `list` or `hits`)"
            ))),
        }
    }

    // ---- Tier 2 (T2 Lane B): broad profile scan -------------------------

    async fn scan(&self, args: ScanArgs) -> Result<ScanDigest, ToolError> {
        let Some(t2) = &self.tier2 else {
            return Err(ToolError::Unavailable(
                "Tier 2 (scope-caged send) is not enabled".into(),
            ));
        };
        // Pick the profile first so a bad id fails before any work.
        let profiles = load_builtin_profiles().map_err(|e| ToolError::Internal(e.to_string()))?;
        let profile = match args
            .profile
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(id) => profiles
                .into_iter()
                .find(|p| p.id() == id)
                .ok_or_else(|| ToolError::NotFound(format!("scan profile `{id}`")))?,
            None => profiles
                .into_iter()
                .next()
                .ok_or_else(|| ToolError::Internal("no built-in scan profiles".into()))?,
        };
        // The profile's members run through a registry carrying the live checks
        // plus any `ref`/`inline` members the profile brings.
        let mut registry = (*t2.checks.get()).clone();
        profile.register_into(&mut registry);
        // Defence in depth (mirrors `run_check`): the agent never runs an
        // intrusive member — one that changes state or can lock an account —
        // whatever the operator's own setting is. Refuse the whole profile up
        // front (before the record fetch, cage or operator confirm) if any
        // selected member is intrusive, so an intrusive built-in profile can
        // never be fired through the agent.
        if !t2.checks.policy().active() {
            return Err(ToolError::Unavailable(active_off_text()));
        }
        if let Some(intrusive) = profile
            .selected_checks(&registry)
            .into_iter()
            .find(|c| c.is_intrusive())
        {
            return Err(ToolError::Unavailable(format!(
                "scan profile `{}` includes the intrusive check `{}`; only the operator can run it",
                profile.id(),
                intrusive.id()
            )));
        }
        let record = self
            .history
            .get(HistoryId(args.request_id))
            .await
            .map_err(|e| ToolError::Internal(e.to_string()))?
            .ok_or_else(|| ToolError::NotFound(format!("request {}", args.request_id)))?;
        let target = Target::new(
            record.summary.scheme,
            record.summary.host.clone(),
            record.summary.port,
        );
        let template = record.request.clone();
        let discovery = discover(&template);
        let point =
            match &args.point {
                Some(name) => discovery
                    .points
                    .iter()
                    .find(|p| p.name == *name)
                    .cloned()
                    .ok_or_else(|| ToolError::NotFound(format!("insertion point `{name}`")))?,
                None => discovery.points.first().cloned().ok_or_else(|| {
                    ToolError::BadArgs("no insertion points on that request".into())
                })?,
            };
        // Rule 7: validate the point against the template before use.
        InsertionPoints::new(&template, vec![point.clone()])
            .map_err(|e| ToolError::BadArgs(e.to_string()))?;

        // THE CAGE: refuse out-of-scope before any probe (the runner gates too).
        if let CageVerdict::Dropped(drop) = self.cage().check_request(&target, &template) {
            let reason = format!("scope cage: {}", drop.reason());
            self.audit_call(
                t2,
                "scan",
                Call::step("scan", CallWord::Dropped),
                format!(
                    "DROPPED {} on request {} — {reason}",
                    profile.id(),
                    args.request_id
                ),
                true,
            );
            self.caged(
                t2,
                "scan",
                &format!("{} on request #{}", profile.id(), args.request_id),
                drop.reason(),
            );
            return Ok(dropped_scan(profile.id(), reason));
        }

        // A profile sends many probes: hold for the operator's confirm exactly
        // as a check does (`holds_check`), whatever the request's method.
        let method = String::from_utf8_lossy(template.method().unwrap_or(b"GET")).to_string();
        let mutating = apprentice::is_mutating_method(&method);
        let mut _in_flight = None;
        if holds_check(t2.policy, mutating) {
            let shown = format!("scan {} @ request {}", profile.id(), args.request_id);
            let held = Held::Check {
                check_id: profile.id(),
                point: &point.name,
                request_id: args.request_id,
                params: None,
            };
            let (id, approved, mark) = self
                .await_confirm(t2, &method, &shown, template.as_bytes(), held)
                .await;
            _in_flight = mark;
            if !approved {
                return Ok(dropped_scan(profile.id(), self.denied_text(id, "scan")));
            }
        }

        // The scope-attached scanner is the one send path; the project scope is
        // ALWAYS attached, so every probe is gated. Agent probes are tagged
        // `ToolSource::Apprentice` + the apprentice listener port.
        let runner = ScanRunner::new(SendEngine::new(t2.client.clone()))
            .with_policy(t2.checks.policy().clone())
            .with_scope(self.scope.clone())
            .with_history(self.history.clone())
            .with_source(ToolSource::Apprentice)
            .with_listener_port(APPRENTICE_LISTENER_PORT)
            .with_session_tag()
            .with_params(SendParams {
                timeout: Some(t2.policy.timeout),
                ..SendParams::default()
            });
        debug_assert!(
            runner.has_scope(),
            "the agent scan runner must gate on scope"
        );
        let insertion = InsertionTarget::at_point(target, template, point);
        let seq = t2.send_seq.fetch_add(1, Ordering::Relaxed) + 1;
        let scan_id = format!("apprentice-scan-{seq}");
        let cancel = CancellationToken::new();
        let outcomes = profile
            .run(&runner, &insertion, &registry, &scan_id, &cancel)
            .await;

        let mut checks = Vec::new();
        let mut matched = 0usize;
        let mut requests_sent = 0usize;
        for outcome in &outcomes {
            let view = match &outcome.result {
                Ok(report) => {
                    requests_sent += report.requests_sent;
                    let verdict = match &report.verdict {
                        Verdict::Matched(_) => {
                            matched += 1;
                            "matched"
                        }
                        Verdict::NotMatched => "not_matched",
                        Verdict::Inconclusive { .. } => "inconclusive",
                        Verdict::NotApplicable { .. } => "not_applicable",
                    };
                    let issue = report.verdict.issue().map(|i| CheckIssueView {
                        check_id: i.check_id.clone(),
                        name: i.name.clone(),
                        severity: i.severity.label().to_owned(),
                        confidence: (i.confidence.clamp(0.0, 1.0) * 100.0).round() as u8,
                        matcher: i.hit.matcher_id.as_str().to_owned(),
                        context: i.insertion.taxonomy(),
                    });
                    ScanCheckView {
                        check_id: outcome.check_id.clone(),
                        verdict: verdict.to_owned(),
                        requests_sent: report.requests_sent,
                        issue,
                    }
                }
                Err(e) => ScanCheckView {
                    check_id: outcome.check_id.clone(),
                    verdict: "error".to_owned(),
                    requests_sent: 0,
                    issue: Some(CheckIssueView {
                        check_id: outcome.check_id.clone(),
                        name: clamp_text(&e.to_string(), 160),
                        severity: "info".to_owned(),
                        confidence: 0,
                        matcher: "none".to_owned(),
                        context: String::new(),
                    }),
                },
            };
            checks.push(view);
        }
        let checks_run = checks.len();
        checks.truncate(MAX_SCAN_CHECKS);
        self.audit_call(
            t2,
            "scan",
            Call::step("scan", CallWord::Ran),
            format!(
                "{} → {checks_run} check(s), {matched} matched ({requests_sent} request(s))",
                profile.id()
            ),
            false,
        );
        Ok(ScanDigest {
            profile: profile.id().to_owned(),
            verdict: if matched > 0 { "matched" } else { "clean" }.to_owned(),
            dropped: None,
            checks_run,
            matched,
            requests_sent,
            checks,
        })
    }

    // ---- Tier 3 (AT11): the worker's confined external-tool shell -------

    async fn run_tool(&self, args: RunToolArgs) -> Result<RunToolOutcome, ToolError> {
        // Defence in depth: the role + tier gate already offers `run_tool` only
        // to a worker at Tier 2, but refuse here too if it is reached otherwise.
        if self.role != Role::Worker {
            return Err(ToolError::Unavailable(
                "the external-tool shell is only available to a Tier-3 worker".into(),
            ));
        }
        let Some(t2) = &self.tier2 else {
            return Err(ToolError::Unavailable(
                "Tier 2 (scope-caged send) is not enabled".into(),
            ));
        };
        let Some(inner) = t2.engine.upgrade() else {
            return Err(ToolError::Unavailable("the engine is shutting down".into()));
        };
        // Q7 (QA-1900): no external tool runs in the example project.
        if inner.example.is_some() {
            return Err(ToolError::Unavailable(
                "External tools are unavailable in the example project".into(),
            ));
        }

        let shown = format!("{} on {}:{}", args.action, args.host, args.port);
        let action = args.action.clone();
        // Build, vet and scope-seal the argv (the one path the policy's
        // pre-flight also runs, so what the operator approved is what is
        // vetted again here, against the live scope).
        let vetted = match self.vet_tool_run(&inner, &args).await {
            Ok(v) => v,
            Err(reason) => {
                self.caged(t2, "run_tool", &shown, &reason);
                return Ok(dropped_run(&action, reason));
            }
        };
        let VettedToolRun {
            approved,
            linked,
            tool,
        } = vetted;
        // Re-check the scope right before queueing (it may have changed).
        if let Err(e) = approved.recheck_scope(&self.scope) {
            let reason = e.to_string();
            self.caged(t2, "run_tool", &shown, &reason);
            return Ok(dropped_run(&action, reason));
        }

        // Queue the job on HEXE's own confirmed S4 runner, subscribing first so
        // the terminal event is never missed. The autonomy policy already
        // confirmed the run exactly once (no interactive RunConfirm here).
        let mut events = inner.jobs.subscribe();
        let mut request = approved.job_request_with(None, None);
        // A target that is not a stored asset carries no asset FK: clear the
        // ids so the job queues (import still creates/updates assets on finish).
        if !linked {
            request.meta.host_id = None;
            request.meta.service_id = None;
        }
        let job_id = match inner.jobs.submit(request).await {
            Ok(id) => id,
            Err(e) => {
                let reason = format!("could not queue the job: {e}");
                self.audit_call(
                    t2,
                    "run_tool",
                    Call::step("run_tool", CallWord::Failed),
                    format!("DROPPED {shown} — {reason}"),
                    true,
                );
                return Ok(dropped_run(&action, reason));
            }
        };
        self.audit_call(
            t2,
            "run_tool",
            Call::step("run_tool", CallWord::Sent),
            format!("queued {shown} as job #{}", job_id.0),
            false,
        );

        // The agent's own requests go through the upstream proxy; this does
        // not, and the answer says so.
        let direct = if inner.options.upstream.is_active() {
            " · connected directly, not through the upstream proxy"
        } else {
            ""
        };

        // Wait (bounded) for the job to finish; results ingest into the
        // assets/findings via the job manager's own `import_job_output` (S4).
        let final_summary = {
            let deadline = tokio::time::Instant::now() + RUN_TOOL_WAIT;
            let mut done = None;
            loop {
                let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                if remaining.is_zero() {
                    break;
                }
                match tokio::time::timeout(remaining, events.recv()).await {
                    Ok(Ok(JobEvent::Changed(s))) if s.id == job_id && s.state.is_finished() => {
                        done = Some(*s);
                        break;
                    }
                    // Another event, another job, or a lagged receiver: keep
                    // waiting (the job runs regardless; a lag is not a failure).
                    Ok(Ok(_)) | Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => {
                        continue;
                    }
                    // The channel closed or the wait elapsed: stop waiting.
                    Ok(Err(tokio::sync::broadcast::error::RecvError::Closed)) | Err(_) => break,
                }
            }
            done
        };

        match final_summary {
            Some(s) => {
                let (hosts_new, services_seen) = match &s.import {
                    Some(JobImport::Imported {
                        hosts_new,
                        services_seen,
                        ..
                    }) => (*hosts_new, *services_seen),
                    _ => (0, 0),
                };
                let state = s.state.as_str().to_owned();
                let summary = format!(
                    "{tool} on {}:{} → {state} (job #{}){}{direct}",
                    args.host,
                    args.port,
                    job_id.0,
                    if hosts_new + services_seen > 0 {
                        format!(" · {hosts_new} new host(s), {services_seen} service(s)")
                    } else {
                        String::new()
                    }
                );
                self.audit_call(
                    t2,
                    "run_tool",
                    Call::step("run_tool", CallWord::Ran),
                    summary.clone(),
                    s.error.is_some(),
                );
                Ok(RunToolOutcome {
                    action_id: action,
                    tool,
                    ran: true,
                    dropped: None,
                    job_id: Some(job_id.0),
                    state,
                    hosts_new,
                    services_seen,
                    summary,
                })
            }
            // Still running at the wait cap: the job keeps going and will ingest
            // on its own; the worker gets the job id to read back later.
            None => {
                let summary = format!(
                    "{tool} on {}:{} → still running (job #{}){direct}",
                    args.host, args.port, job_id.0
                );
                Ok(RunToolOutcome {
                    action_id: action,
                    tool,
                    ran: true,
                    dropped: None,
                    job_id: Some(job_id.0),
                    state: "running".to_owned(),
                    hosts_new: 0,
                    services_seen: 0,
                    summary,
                })
            }
        }
    }

    /// The Tier-3 policy's scope pre-flight (D-T3.3): this facade's own cage
    /// answers before anything is asked of the operator. Without Tier 2 there
    /// is no send path, so nothing to pre-flight.
    async fn preflight(&self, probe: Preflight<'_>) -> Result<PreflightReport, ToolError> {
        let Some(t2) = &self.tier2 else {
            return Ok(PreflightReport::default());
        };
        match probe {
            Preflight::Send(args) => self.preflight_send(t2, args),
            Preflight::Check(args) => self.preflight_check(t2, args).await,
            Preflight::Scan(args) => self.preflight_scan(t2, args).await,
            Preflight::Tool(args) => self.preflight_tool(t2, args).await,
        }
    }

    fn handoffs(&self) -> Option<&HandoffLog> {
        Some(&self.handoffs)
    }

    fn asked(&self) -> Option<handoffs::Asked> {
        self.asked.clone()
    }

    fn role(&self) -> Role {
        self.role
    }

    fn memory_mode(&self) -> MemoryMode {
        self.memory_mode
    }

    fn tasks_enabled(&self) -> bool {
        self.role == Role::Main && self.tasks.is_some()
    }

    async fn memory_list(&self) -> Result<hexe_core::apprentice::tools::MemoryListing, ToolError> {
        self.mem_list().await
    }

    async fn memory_read(
        &self,
        args: hexe_core::apprentice::tools::MemoryReadArgs,
    ) -> Result<hexe_core::apprentice::memory::ReadOut, ToolError> {
        self.mem_read(args).await
    }

    async fn memory_write(
        &self,
        args: hexe_core::apprentice::tools::MemoryWriteArgs,
    ) -> Result<hexe_core::apprentice::tools::MemoryReceipt, ToolError> {
        self.mem_write(args).await
    }

    async fn memory_delete(
        &self,
        args: hexe_core::apprentice::tools::MemoryDeleteArgs,
    ) -> Result<hexe_core::apprentice::tools::MemoryReceipt, ToolError> {
        self.mem_delete(args).await
    }

    async fn task_start(
        &self,
        args: hexe_core::apprentice::tools::TaskStartArgs,
    ) -> Result<hexe_core::apprentice::tools::TaskReceipt, ToolError> {
        // Defence in depth: `call_tool` already refuses it outside `Main`.
        let (Role::Main, Some(hook)) = (self.role, self.tasks.clone()) else {
            return Err(ToolError::Unavailable(
                "only the main thread starts tasks".into(),
            ));
        };
        let prompt = handoffs::clamp(&args.prompt, handoffs::MAX_TEXT);
        let receipt = hook(args)?;
        self.record(HandoffDraft::new(
            Payload::Task(handoffs::TaskPayload {
                thread: receipt.task.clone(),
                title: receipt.title.clone(),
                prompt,
            }),
            "task_start",
            true,
            format!("{} · {}", receipt.task, receipt.title),
        ));
        Ok(receipt)
    }
}

impl EngineApprenticeTools {
    /// Records a run check: an approved held one moves to `ran`; one that was
    /// not held (today's policy, see [`holds_check`]) is a Check handoff born
    /// `ran`.
    fn check_handoff(
        &self,
        held: Option<u64>,
        check_id: &str,
        point: &str,
        request_id: i64,
        result: CheckResult,
    ) {
        match held {
            Some(id) => {
                self.handoffs.finish_check(id, result);
            }
            None => {
                let detail = format!("{} · {} request(s)", result.verdict, result.requests_sent);
                self.record(
                    HandoffDraft::new(
                        Payload::Check(CheckPayload {
                            check_id: check_id.to_owned(),
                            point: point.to_owned(),
                            request_id,
                            cage: CageNote::InScope,
                            confirm_id: None,
                            result: Some(result),
                            params: None,
                        }),
                        "run_check",
                        true,
                        detail,
                    )
                    .in_state(hexe_core::apprentice::HandoffState::Ran),
                );
            }
        }
    }
}

/// A `SendOutcome` for a request that did not send.
fn dropped_send(mutating: bool, awaited_confirm: bool, reason: String) -> SendOutcome {
    SendOutcome {
        sent: false,
        dropped: Some(reason),
        mutating,
        awaited_confirm,
        status: None,
        response_len: None,
        history_id: None,
    }
}

/// A `CheckOutcome` for a check that did not run (dropped/denied).
fn dropped_check(check_id: &str, reason: String) -> CheckOutcome {
    CheckOutcome {
        check_id: check_id.to_owned(),
        verdict: "dropped".to_owned(),
        reason: Some(reason),
        requests_sent: 0,
        issue: None,
    }
}

/// A `ScanDigest` for a profile scan that did not run (dropped/denied).
fn dropped_scan(profile: &str, reason: String) -> ScanDigest {
    ScanDigest {
        profile: profile.to_owned(),
        verdict: "dropped".to_owned(),
        dropped: Some(reason),
        checks_run: 0,
        matched: 0,
        requests_sent: 0,
        checks: Vec::new(),
    }
}

/// Clamps `limit` (the agent's requested row count) into `[1, max]`, defaulting
/// to `max` when none is given — the bounded-digest discipline (M10).
fn cap_rows(limit: Option<u32>, max: usize) -> usize {
    match limit {
        Some(0) | None => max,
        Some(n) => (n as usize).min(max),
    }
}

/// The full callback host the agent embeds for a minted OAST payload
/// (`<id><custom>.<server>`), or the bare label when no server is registered.
fn oast_host(payload: &hexe_core::oast::Payload) -> String {
    match payload.server() {
        Some(server) => format!("{}.{}", payload.label(), server.address),
        None => payload.label(),
    }
}

/// A bounded view of one recorded OAST interaction (no raw packet bytes).
fn interaction_view(stored: &hexe_core::oast::StoredInteraction) -> OastInteractionView {
    let i = &stored.interaction;
    let at_unix =
        i.at.duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
    OastInteractionView {
        kind: format!("{:?}", i.kind).to_ascii_lowercase(),
        source_ip: i.client_ip.to_string(),
        at_unix,
        payload_id: i.payload_id.as_str().to_owned(),
        custom_data: i.custom_data.clone(),
    }
}

/// A bounded view of one canary definition.
fn canary_view(canary: &hexe_core::canary::Canary) -> CanaryView {
    CanaryView {
        id: canary.id.as_str().to_owned(),
        label: canary.label.clone(),
        active: canary.active,
    }
}

/// A bounded view of one canary hit (by transaction id, never inline bytes).
fn canary_hit_view(hit: &hexe_core::canary::CanaryHit) -> CanaryHitView {
    use hexe_core::findings::Side;
    CanaryHitView {
        canary: hit.canary.as_str().to_owned(),
        transaction: hit.txn.0,
        source: hit.source.as_db(),
        side: match hit.side {
            Side::Request => "request",
            Side::Response => "response",
        }
        .to_owned(),
        form: hit.form_label.clone(),
    }
}

/// Clamps `s` to at most `max` bytes on a UTF-8 boundary (bounded digests).
fn clamp_text(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_owned();
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s.get(..end).unwrap_or_default().to_owned()
}

/// How long a worker `run_tool` call waits for the queued job to finish before
/// returning a "still running" digest (the job keeps going and ingests on its
/// own; AT11). Bounded so a one-shot worker is never blocked indefinitely.
const RUN_TOOL_WAIT: Duration = Duration::from_secs(180);

/// A `RunToolOutcome` for a tool run that did not run (refused before any
/// process spawned: out of scope, intrusive, unavailable, …).
fn dropped_run(action: &str, reason: String) -> RunToolOutcome {
    RunToolOutcome {
        action_id: action.to_owned(),
        tool: String::new(),
        ran: false,
        dropped: Some(reason.clone()),
        job_id: None,
        state: "dropped".to_owned(),
        hosts_new: 0,
        services_seen: 0,
        summary: reason,
    }
}

/// Builds the synthetic [`Service`] a worker `run_tool` names: the port, the
/// transport, the service-name hint and a TLS tunnel when the hint or a common
/// TLS port implies one (so a `tls.*` action matches). Asset identity does not
/// matter — the scope check and the matcher gate the run.
fn worker_service(args: &RunToolArgs) -> Service {
    let proto = args
        .proto
        .as_deref()
        .and_then(Proto::parse)
        .unwrap_or(Proto::Tcp);
    let name = args.service.clone().filter(|s| !s.trim().is_empty());
    let tls = name.as_deref().is_some_and(|n| {
        let n = n.to_ascii_lowercase();
        n.contains("https") || n.contains("ssl") || n.contains("tls")
    }) || matches!(args.port, 443 | 8443);
    Service {
        source: None,
        id: ServiceId(0),
        host_id: HostId(0),
        proto,
        port: args.port,
        state: "open".to_owned(),
        name,
        product: None,
        version: None,
        extrainfo: None,
        ostype: None,
        tunnel: tls.then_some(Tunnel::Ssl),
        cpe: Vec::new(),
        scripts: Vec::new(),
        first_seen: SystemTime::UNIX_EPOCH,
        last_seen: SystemTime::UNIX_EPOCH,
        last_import: None,
        seen_in_last_import: true,
    }
}

/// Builds the synthetic [`Host`] a worker `run_tool` names: an IP address when
/// the string parses as one, otherwise a validated hostname (the engine then
/// resolves it and scope-checks every address, like the operator's Run ▸ path).
fn worker_host(spec: &str) -> Host {
    let spec = spec.trim();
    let mut addresses = Vec::new();
    let mut hostnames = Vec::new();
    match spec.parse::<std::net::IpAddr>() {
        Ok(ip) => addresses.push(ip),
        Err(_) => hostnames.push(Hostname {
            name: spec.to_owned(),
            source: HostnameSource::User,
            validated: hexe_core::assets::validate::hostname(spec).is_ok(),
        }),
    }
    Host {
        id: HostId(0),
        addresses,
        mac: None,
        hostnames,
        os: None,
        os_accuracy: None,
        os_cpe: Vec::new(),
        state: "up".to_owned(),
        scripts: Vec::new(),
        first_seen: SystemTime::UNIX_EPOCH,
        last_seen: SystemTime::UNIX_EPOCH,
        last_import: None,
        notes: String::new(),
    }
}

/// Resolves a host name to addresses for the scope re-check (bounded by
/// [`RUN_TOOL_RESOLVE`]); empty when it does not resolve, which keeps the
/// name-only verdict (the tool could not connect either).
async fn resolve_target(name: &str, port: u16) -> Vec<std::net::IpAddr> {
    match tokio::time::timeout(RUN_TOOL_RESOLVE, tokio::net::lookup_host((name, port))).await {
        Ok(Ok(addrs)) => addrs.take(64).map(|a| a.ip()).collect(),
        _ => Vec::new(),
    }
}

/// How long resolving a worker tool target's name may take.
const RUN_TOOL_RESOLVE: Duration = Duration::from_secs(3);

/// Finds the real stored [`Host`]/[`Service`] a worker `run_tool` targets, so
/// the job links to the asset the worker learned it from and results attach to
/// it. Matches a host by IP address or validated hostname and a service by port
/// (and transport, when the worker named one). `None` when the target is not a
/// stored asset (a scan of a new in-scope host); the job then carries no asset
/// FK. Bounded by the store's own query caps; never panics.
async fn find_worker_asset(
    store: &hexe_core::assets::AssetStore,
    args: &RunToolArgs,
) -> Option<(Host, Service)> {
    let wanted_proto = args.proto.as_deref().and_then(Proto::parse);
    let ip = args.host.trim().parse::<std::net::IpAddr>().ok();
    let name = args.host.trim().to_ascii_lowercase();
    let hosts = store.hosts().await.ok()?;
    let host = hosts.into_iter().find(|h| match ip {
        Some(ip) => h
            .addresses
            .iter()
            .any(|a| a.to_canonical() == ip.to_canonical()),
        None => h
            .hostnames
            .iter()
            .any(|hn| hn.validated && hn.name.eq_ignore_ascii_case(&name)),
    })?;
    let service = store
        .services(Some(host.id))
        .await
        .ok()?
        .into_iter()
        .find(|s| s.port == args.port && wanted_proto.map(|p| p == s.proto).unwrap_or(true))?;
    Some((host, service))
}

impl EngineApprenticeTools {
    /// Records a sent agent exchange with `source = apprentice` and
    /// `listener_port = 8081` — attributed and auditable, never mixed with
    /// operator traffic. Returns the new row id.
    async fn record_sent(
        &self,
        t2: &Tier2,
        target: &Target,
        exchange: &hexe_core::net::Exchange,
        seq: u64,
    ) -> Option<i64> {
        let mut entry = NewEntry::new(
            ToolSource::Apprentice,
            target.clone(),
            exchange.request.clone(),
            Some(exchange.response.clone()),
        );
        entry.completed = entry.started.checked_add(exchange.timings.total);
        entry.timings = EntryTimings {
            connect: exchange.timings.connect,
            tls: exchange.timings.tls,
            ttfb: exchange.timings.ttfb,
            total: Some(exchange.timings.total),
        };
        entry.response_truncated = exchange.response_truncated;
        entry.wire.via.clone_from(&exchange.via);
        entry.listener_port = Some(APPRENTICE_LISTENER_PORT);
        entry.origin_ref = Some(format!("apprentice/send:{seq}"));
        self.insert_row(t2, entry).await
    }

    /// Records a failed agent send (request only) for the audit trail.
    async fn record_failed(
        &self,
        t2: &Tier2,
        target: &Target,
        request: &hexe_core::http::HttpMessage,
        error: &hexe_core::send::SendError,
        seq: u64,
    ) -> Option<i64> {
        let mut entry = NewEntry::new(
            ToolSource::Apprentice,
            target.clone(),
            request.clone(),
            None,
        );
        entry.completed = Some(SystemTime::now());
        entry.outcome = HistoryOutcome::Failed;
        entry.error = Some(error.to_string());
        entry.wire = error.wire_facts();
        entry.listener_port = Some(APPRENTICE_LISTENER_PORT);
        entry.origin_ref = Some(format!("apprentice/send:{seq}"));
        self.insert_row(t2, entry).await
    }

    async fn insert_row(&self, t2: &Tier2, entry: NewEntry) -> Option<i64> {
        match self.history.insert(vec![entry]).await {
            Ok(rows) => rows.first().map(|r| r.id.0),
            Err(e) => {
                self.audit(
                    t2,
                    "send_request",
                    format!("could not record row: {e}"),
                    true,
                );
                None
            }
        }
    }
}

/// Builds `(target, request, method)` for a `send_request`, **rejecting any
/// header/line injection** a hostile MCP client might attempt: CR/LF or other
/// control bytes in the method, path, host, header names or values (request
/// splitting / smuggling). HEXE builds the framing (`Host`, `Content-Length`)
/// itself and ignores agent-supplied framing headers.
fn build_send_request(
    args: &SendRequestArgs,
) -> Result<(Target, hexe_core::http::HttpMessage, String), ToolError> {
    use hexe_core::http::HttpMessage;

    let parts = UrlParts::parse(&args.url).ok_or_else(|| {
        ToolError::BadArgs(format!("not an absolute http(s):// URL: {}", args.url))
    })?;
    let method = args.method.as_deref().unwrap_or("GET").trim().to_owned();
    if !is_http_token(&method) {
        return Err(ToolError::BadArgs(format!("invalid method `{method}`")));
    }
    let path = parts.path.split('#').next().unwrap_or("/");
    let path = if path.is_empty() { "/" } else { path };
    if has_ctl(path.as_bytes()) {
        return Err(ToolError::BadArgs(
            "the URL path contains control bytes".into(),
        ));
    }
    let host_bracketed = parts.host;
    let host = host_bracketed.trim_start_matches('[').trim_end_matches(']');
    if host.is_empty() || has_ctl(host.as_bytes()) {
        return Err(ToolError::BadArgs("invalid host".into()));
    }
    let host_header = if parts.port == parts.scheme.default_port() {
        host_bracketed.to_owned()
    } else {
        format!("{host_bracketed}:{}", parts.port)
    };

    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: {host_header}\r\n");
    for h in &args.headers {
        let name = h.name.trim();
        if !is_http_token(name) {
            return Err(ToolError::BadArgs(format!(
                "invalid header name `{}`",
                h.name
            )));
        }
        if has_ctl(h.value.as_bytes()) {
            return Err(ToolError::BadArgs(format!(
                "header `{name}` value has control bytes"
            )));
        }
        // HEXE owns Host and framing headers; ignore agent attempts to set them.
        if name.eq_ignore_ascii_case("host")
            || name.eq_ignore_ascii_case("content-length")
            || name.eq_ignore_ascii_case("transfer-encoding")
        {
            continue;
        }
        head.push_str(name);
        head.push_str(": ");
        head.push_str(&h.value);
        head.push_str("\r\n");
    }
    // The body may be UTF-8 (`body`) or binary (`body_base64`); never both.
    // Binary bodies let an agent send raw bytes, still caged + confirmed.
    let body: Vec<u8> = match (&args.body, &args.body_base64) {
        (Some(_), Some(_)) => {
            return Err(ToolError::BadArgs(
                "set only one of `body` / `body_base64`".into(),
            ))
        }
        (Some(text), None) => text.clone().into_bytes(),
        (None, Some(b64)) => {
            use base64::prelude::{Engine as _, BASE64_STANDARD};
            BASE64_STANDARD
                .decode(b64.trim())
                .map_err(|e| ToolError::BadArgs(format!("invalid body_base64: {e}")))?
        }
        (None, None) => Vec::new(),
    };
    if !body.is_empty() {
        head.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    head.push_str("\r\n");
    let mut bytes = head.into_bytes();
    bytes.extend_from_slice(&body);
    let target = Target::new(parts.scheme, host.to_owned(), parts.port);
    Ok((target, HttpMessage::request(bytes), method))
}

/// An RFC 9110 token (method / header name): non-empty, visible ASCII, none of
/// the delimiters a request line or header could be split on.
fn is_http_token(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_graphic() && !br#"()<>@,;:\"/[]?={} "#.contains(&b))
}

/// True if any byte is an ASCII control (CR/LF included) — the injection guard.
fn has_ctl(b: &[u8]) -> bool {
    b.iter().any(|&c| c < 0x20 || c == 0x7f)
}

/// QA-2154: node kinds that carry a value the observer's digest withholds.
fn observer_withheld(id: &NodeId) -> bool {
    matches!(
        id,
        NodeId::ParamValue { .. } | NodeId::Jwt(_) | NodeId::Cred(_)
    )
}

/// `scheme://host[:port]` for the observer: any `userinfo@` dropped.
fn observer_origin(origin: &str) -> String {
    match origin.split_once("://") {
        Some((scheme, rest)) => {
            format!("{scheme}://{}", apprentice::observer::redact_host(rest))
        }
        None => apprentice::observer::redact_host(origin).to_owned(),
    }
}

/// True when a part of `node`'s id is empty (QA-CQ3-T1).
fn empty_id(node: &NodeId) -> bool {
    match node {
        NodeId::Host(s)
        | NodeId::ParamName(s)
        | NodeId::Cookie(s)
        | NodeId::Jwt(s)
        | NodeId::Cred(s)
        | NodeId::Session(s) => s.trim().is_empty(),
        NodeId::Service { host, .. } => host.trim().is_empty(),
        NodeId::Endpoint { origin, path } => origin.trim().is_empty() || path.trim().is_empty(),
        // An empty value is a real value (`?a=`); the digest decides whether
        // the project holds it.
        NodeId::ParamValue { name, .. } => name.trim().is_empty(),
        NodeId::InsertionPoint { taxonomy, .. } => taxonomy.trim().is_empty(),
        NodeId::Request(_) | NodeId::Finding(_) => false,
    }
}

/// A `get_entity` digest node with the redaction its kind takes (EG5): a
/// request or a path through [`node_view`] / [`observer_node_view`] as
/// before, a method endpoint (`endpoint:GET <origin><path>`) and a param's
/// `… · GET /path` detail with the same path redaction; every other ref is
/// kept as the digest wrote it. `None`: a node the observer never reads.
fn digest_view(v: NodeView, observer: bool) -> Option<NodeView> {
    use hexe_core::graph::world::KeyKind;
    let Ok(entity) = EntityRef::parse(&v.node) else {
        return Some(v);
    };
    let old = entity.to_node();
    if observer && old.as_ref().is_some_and(observer_withheld) {
        return None;
    }
    let path = |p: &str| {
        if observer {
            apprentice::observer::path_names(p)
        } else {
            apprentice::observer::redact_target(p)
        }
    };
    // `METHOD /path`: the path redacted.
    let method_path = |text: &str| match text.split_once(' ') {
        Some((m, p)) if p.starts_with('/') => format!("{m} {}", path(p)),
        _ => text.to_owned(),
    };
    match (entity.durable().map(|k| k.kind()), old) {
        (Some(KeyKind::Endpoint), _) => {
            // `endpoint:GET scheme://host[:port]/path`.
            let node = match v.node.split_once(' ') {
                Some((head, url)) => match url.find("://").map(|i| i + 3) {
                    Some(at) => {
                        let cut = url
                            .get(at..)
                            .and_then(|r| r.find('/'))
                            .map_or(url.len(), |j| at + j);
                        let origin = url.get(..cut).unwrap_or(url);
                        let origin = if observer {
                            observer_origin(origin)
                        } else {
                            origin.to_owned()
                        };
                        format!(
                            "{head} {origin}{}",
                            path(url.get(cut..).unwrap_or_default())
                        )
                    }
                    None => v.node.clone(),
                },
                None => v.node.clone(),
            };
            Some(NodeView {
                node,
                label: method_path(&v.label),
                ..v
            })
        }
        (Some(KeyKind::Param), _) => {
            // `query · GET /path`.
            let detail = v.detail.as_deref().map(|d| match d.split_once(" · ") {
                Some((loc, at)) => format!("{loc} · {}", method_path(at)),
                None => d.to_owned(),
            });
            Some(NodeView { detail, ..v })
        }
        (None, Some(id @ (NodeId::Request(_) | NodeId::Endpoint { .. }))) => Some(if observer {
            observer_node_view(id, &v.label, v.detail)
        } else {
            node_view(id, v.label, v.detail)
        }),
        _ => Some(v),
    }
}

/// A node as the observer sees it (QA-2154): request and endpoint labels
/// and refs with the digest's path redaction.
fn observer_node_view(id: NodeId, label: &str, detail: Option<String>) -> NodeView {
    use apprentice::observer::path_names;
    let kind = id.kind().tag().to_owned();
    let (node, label) = match &id {
        NodeId::Request(_) => {
            let label = match label.split_once(' ') {
                Some((method, url)) => format!("{method} {}", path_names(url)),
                None => path_names(label),
            };
            (node_ref(&id), label)
        }
        NodeId::Endpoint { origin, path } => {
            let p = path_names(path);
            (
                format!("endpoint:{}{p}", observer_origin(origin)),
                format!("{}{p}", observer_origin(origin)),
            )
        }
        _ => (node_ref(&id), label.to_owned()),
    };
    NodeView {
        kind,
        node,
        label,
        detail,
    }
}

/// A node as the main thread sees it: request and endpoint labels with
/// [`apprentice::observer::redact_target`] (QA-2401), so a token in a path
/// or a `?token=` value is `{redacted}` in `get_entity` as in
/// `query_history`.
fn node_view(id: NodeId, label: String, detail: Option<String>) -> NodeView {
    use apprentice::observer::redact_target;
    let label = match &id {
        NodeId::Request(_) => match label.split_once(' ') {
            Some((method, url)) => format!("{method} {}", redact_target(url)),
            None => redact_target(&label),
        },
        NodeId::Endpoint { .. } => match label.find("://") {
            // `scheme://host[:port]/path`: the path part only.
            Some(i) => {
                let rest = label.get(i + 3..).unwrap_or_default();
                match rest.find('/') {
                    Some(j) => format!(
                        "{}{}",
                        label.get(..i + 3 + j).unwrap_or_default(),
                        redact_target(rest.get(j..).unwrap_or_default())
                    ),
                    None => label,
                }
            }
            None => redact_target(&label),
        },
        _ => label,
    };
    let node = match &id {
        NodeId::Endpoint { origin, path } => {
            format!("endpoint:{origin}{}", redact_target(path))
        }
        _ => node_ref(&id),
    };
    NodeView {
        kind: id.kind().tag().to_owned(),
        node,
        label,
        detail,
    }
}

/// Request-id-free, synchronous access to the Apprentice from the TUI
/// ([`EngineHandle::apprentice`]).
#[derive(Clone, Copy)]
pub struct ApprenticeApi<'a> {
    handle: &'a EngineHandle,
}

impl<'a> ApprenticeApi<'a> {
    pub(super) fn new(handle: &'a EngineHandle) -> Self {
        Self { handle }
    }

    fn slot(&self) -> &ApprenticeSlot {
        &self.handle.inner.apprentice
    }

    /// A cheap in-memory snapshot for the drawer (no I/O, never blocks).
    pub fn snapshot(&self) -> ApprenticeSnapshot {
        let slot = self.slot();
        let (running, addr, clients, activity, cage_drops, cage_dropped) = slot
            .state
            .lock()
            .map(|s| {
                (
                    s.running,
                    s.addr,
                    s.clients,
                    s.activity.iter().cloned().collect::<Vec<_>>(),
                    s.cage_drops.iter().cloned().collect::<Vec<_>>(),
                    s.cage_dropped,
                )
            })
            .unwrap_or((false, None, 0, Vec::new(), Vec::new(), 0));
        let notes = slot.notes.list();
        let quarantined = notes
            .iter()
            .filter(|n| n.status == NoteStatus::Quarantined)
            .count();
        let handoffs = slot.handoffs.snapshot();
        let needs_me = handoffs.iter().filter(|h| h.needs_me()).count();
        let (mut driver, threads, shown_thread, thread) =
            slot.driver.views(&self.own_listeners(), &handoffs);
        if !running
            && !matches!(
                driver.state,
                DriverState::Answering { .. } | DriverState::Queued { .. }
            )
        {
            driver.state = DriverState::Unconfigured;
        }
        ApprenticeSnapshot {
            running,
            checks_held: holds_check(slot.policy, false),
            tier: slot.tier(),
            addr,
            clients,
            activity,
            notes,
            quarantined,
            pending: slot.confirms.views(),
            handoffs,
            needs_me,
            handoffs_dropped: slot.handoffs.cap_dropped(),
            handoffs_refused: slot.handoffs.cap_refused(),
            handoffs_skipped: slot.handoff_load.skipped,
            handoff_events: slot.handoffs.cap_events(),
            cage_drops,
            cage_dropped,
            driver,
            thread,
            threads,
            shown_thread,
            memory: self.memory_view(),
            observer: self.observer_view(),
            namer: self.namer_view(),
        }
    }

    /// Whether the server is currently listening.
    pub fn is_running(&self) -> bool {
        self.slot().state.lock().map(|s| s.running).unwrap_or(false)
    }

    /// Builds the tool facade from the engine's current stores, at the slot's
    /// running tier. At [`Tier::Send`] the Tier-2 send/check machinery is wired
    /// in; at [`Tier::ReadOnly`] it is absent (no send path exists at all).
    pub(super) fn build_tools(&self) -> Option<EngineApprenticeTools> {
        let inner = &self.handle.inner;
        let history = inner.history.clone()?;
        let creds = super::graph::cred_refs(&inner.creds.snapshot().0);
        let tier = self.slot().tier();
        // The send path is built only at Tier 2 and only with an upstream
        // client; without one, Tier 2 degrades to read-only (send tools error).
        let tier2 = match (tier, inner.client.clone()) {
            (Tier::Send, Some(client)) => Some(Tier2 {
                client,
                checks: inner.checks.clone(),
                confirms: self.slot().confirms.clone(),
                state: self.slot().state.clone(),
                ui: inner.ui.clone(),
                send_seq: self.slot().send_seq.clone(),
                policy: self.slot().policy,
                engine: Arc::downgrade(&self.handle.inner),
            }),
            _ => None,
        };
        Some(EngineApprenticeTools {
            history,
            findings: inner.findings.clone(),
            assets: inner.assets.clone(),
            scope: inner.scope.clone(),
            creds,
            world: inner.world.shared(),
            pivots: inner.world.pivots(),
            notes: self.slot().notes.clone(),
            notes_path: self.slot().notes_path.clone(),
            handoffs: self.slot().handoffs.clone(),
            tier2,
            asked: None,
            stop: None,
            role: Role::Mcp,
            memory_mode: MemoryMode::Off,
            tasks: None,
            memory: self.slot().memory.clone(),
            memory_writes: Arc::default(),
            memory_lines: Arc::default(),
            audit: (self.slot().state.clone(), inner.ui.clone()),
            ui_tree: inner.ui_tree.clone(),
        })
    }

    /// Starts the local MCP server at [`Tier::ReadOnly`] (the default) on
    /// `addr`. See [`ApprenticeApi::start_tier`].
    #[allow(dead_code)] // used by tests; the drawer calls start_tier directly
    pub fn start(&self, addr: Option<SocketAddr>) -> Result<SocketAddr, String> {
        self.start_tier(addr, Tier::ReadOnly)
    }

    /// Starts the local MCP server at `tier` on `addr` (default [`DEFAULT_SOCKET`]).
    /// Opt-in and loud: refuses a non-loopback address, and at Tier 1 refuses to
    /// start if the Tier-1 no-send invariant is ever broken. Tier 2 (scope-caged
    /// send) is a deliberate, separate operator choice. Returns the bound address.
    pub fn start_tier(&self, addr: Option<SocketAddr>, tier: Tier) -> Result<SocketAddr, String> {
        // No MCP listener and no model endpoint in the example project
        // (Q7): the driver talks to its endpoint with its own client.
        self.handle.refuse_in_example("The Apprentice is")?;
        if !apprentice::exposes_no_target_tool() {
            return Err("refusing to start: a Tier-1 target-touching tool is exposed".into());
        }
        if self.is_running() {
            return Err("the Apprentice server is already running".into());
        }
        let addr = addr.unwrap_or(DEFAULT_SOCKET);
        if !addr.ip().is_loopback() {
            return Err(format!("{addr} is not a loopback address (local-only)"));
        }
        if self.handle.inner.history.is_none() {
            return Err("no project is open".into());
        }
        if tier == Tier::Send && self.handle.inner.client.is_none() {
            return Err("no upstream client: Tier 2 (send) is unavailable".into());
        }
        // Record the running tier before binding, so the accept loop and the
        // snapshot both see it.
        if let Ok(mut t) = self.slot().tier.lock() {
            *t = tier;
        }
        // Bind synchronously so a bind error is reported at once; loopback bind
        // is fast and does not block meaningfully.
        let std_listener =
            std::net::TcpListener::bind(addr).map_err(|e| format!("cannot bind {addr}: {e}"))?;
        std_listener
            .set_nonblocking(true)
            .map_err(|e| e.to_string())?;
        let bound = std_listener.local_addr().map_err(|e| e.to_string())?;
        let listener = TcpListener::from_std(std_listener).map_err(|e| e.to_string())?;

        let shutdown = Arc::new(Notify::new());
        let state = self.slot().state.clone();
        let ui = self.handle.inner.ui.clone();
        let api_handle = self.handle.clone();
        let task_shutdown = shutdown.clone();
        {
            let mut s = state.lock().map_err(|_| "state lock poisoned")?;
            s.running = true;
            s.addr = Some(bound);
            s.push(
                "listening",
                format!("MCP server on {bound} · {} (local-only)", tier.label()),
                false,
            );
        }
        notify_changed(&ui);
        let handle = tokio::spawn(accept_loop(
            listener,
            tier,
            task_shutdown,
            state,
            ui,
            api_handle,
        ));
        if let Ok(mut guard) = self.slot().running.lock() {
            *guard = Some(Running { shutdown, handle });
        }
        // AP6 §15: the observer's timer runs while the server runs.
        self.observer_start();
        Ok(bound)
    }

    /// Stops the server (idempotent). Denies every pending mutation-confirm so
    /// no caged send is left waiting (fail closed); their handoffs read
    /// `denied · halted`.
    pub fn stop(&self) {
        let slot = self.slot();
        // The driver's answer first (§4.6): halted, its parked confirm denied.
        slot.driver.halt();
        if let Ok(mut guard) = slot.running.lock() {
            if let Some(run) = guard.take() {
                run.shutdown.notify_waiters();
                run.handle.abort();
            }
        }
        slot.confirms.drain_denied(DenyReason::Halted);
        if let Ok(mut s) = slot.state.lock() {
            if s.running {
                s.running = false;
                s.clients = 0;
                s.push("stopped", "MCP server halted", false);
            }
        }
        notify_changed(&self.handle.inner.ui);
    }

    /// Operator review: accept a quarantined note (its Note handoff follows).
    pub fn accept_note(&self, id: u64) -> bool {
        self.review_note(id, NoteStatus::Accepted)
    }

    /// Operator review: discard a quarantined note (its Note handoff follows).
    pub fn discard_note(&self, id: u64) -> bool {
        self.review_note(id, NoteStatus::Discarded)
    }

    fn review_note(&self, id: u64, status: NoteStatus) -> bool {
        let ok = self.slot().notes.set_status(id, status);
        if ok {
            self.slot().handoffs.sync_note(id, status);
            self.slot().persist_notes();
        }
        notify_changed(&self.handle.inner.ui);
        ok
    }
}

/// Handoffs (AP1): the state changes the window and the lens call. AP1 builds
/// the engine side only; AP2 (window, cards) and AP3 (lens) are the callers.
impl ApprenticeApi<'_> {
    /// One handoff by id.
    pub fn handoff(&self, id: u64) -> Option<Arc<hexe_core::apprentice::Handoff>> {
        self.slot().handoffs.get(id)
    }

    /// Approves a **pending** Send/Check handoff (only while it is in the live
    /// queue: an expired one, or one from an earlier session, never reaches
    /// it). Returns whether it was pending.
    #[cfg_attr(not(test), allow(dead_code))] // tests; the UI approves by digest
    pub fn approve_handoff(&self, id: u64) -> bool {
        let slot = self.slot();
        let ok = slot
            .confirms
            .confirm_for(id)
            .is_some_and(|c| slot.confirms.decide(c, true, DenyReason::User));
        notify_changed(&self.handle.inner.ui);
        ok
    }

    /// Approves a pending Send/Check handoff only when `shown` is the digest
    /// of the request the operator was shown ([`PendingConfirmView::digest`],
    /// QA-2350). Returns whether it was pending with that request.
    pub fn approve_shown(&self, id: u64, shown: &str) -> bool {
        let ok = self.slot().confirms.approve_shown(id, shown);
        notify_changed(&self.handle.inner.ui);
        ok
    }

    /// Denies a pending Send/Check handoff with `reason`.
    pub fn deny_handoff(&self, id: u64, reason: DenyReason) -> bool {
        let slot = self.slot();
        let ok = slot
            .confirms
            .confirm_for(id)
            .is_some_and(|c| slot.confirms.decide(c, false, reason));
        notify_changed(&self.handle.inner.ui);
        ok
    }

    /// Denies every pending Send/Check with `reason` (hiding the window, §3.3).
    /// Returns how many were denied (for the toast).
    pub fn deny_all_pending(&self, reason: DenyReason) -> usize {
        let n = self.slot().confirms.drain_denied(reason);
        notify_changed(&self.handle.inner.ui);
        n
    }

    /// Accepts the note behind a Note handoff (the same change as
    /// [`accept_note`](Self::accept_note): both layers stay one).
    pub fn accept_handoff(&self, id: u64) -> bool {
        match self.handoff(id).map(|h| h.payload.clone()) {
            Some(Payload::Note { note_id }) => self.accept_note(note_id),
            // A memory proposal is accepted only with the digest of what
            // was shown ([`Self::accept_memory`]), never by id alone.
            Some(Payload::Memory(_)) => false,
            _ => false,
        }
    }

    /// Dismisses a handoff: a new recipe or a refusal → `dismissed`; a Note
    /// handoff discards its note (§8: `d` discards a note, dismisses the rest).
    pub fn dismiss_handoff(&self, id: u64) -> bool {
        match self.handoff(id).map(|h| h.payload.clone()) {
            Some(Payload::Note { note_id }) => self.discard_note(note_id),
            Some(Payload::Memory(_))
                if self
                    .handoff(id)
                    .is_some_and(|h| h.state == hexe_core::apprentice::HandoffState::Proposed) =>
            {
                self.memory_discard(id)
            }
            Some(_) => {
                let ok = self.slot().handoffs.dismiss(id);
                notify_changed(&self.handle.inner.ui);
                ok
            }
            None => false,
        }
    }

    /// A Cast card was opened in Quick Cast (QC4): `new` → `opened`.
    pub fn mark_cast_opened(&self, id: u64) -> bool {
        let ok = self.slot().handoffs.mark_cast_opened(id);
        if ok {
            notify_changed(&self.handle.inner.ui);
        }
        ok
    }

    /// Deletes one handoff (never a pending one: deny it first). A Note
    /// handoff deletes its note too (§2.1).
    pub fn delete_handoff(&self, id: u64) -> Result<(), DeleteError> {
        let note = self.slot().handoffs.delete(id)?;
        if let Some(note_id) = note {
            if self.slot().notes.remove(note_id) {
                self.slot().persist_notes();
            }
        }
        notify_changed(&self.handle.inner.ui);
        Ok(())
    }

    /// `Delete finished handoffs` (`apprentice.clear_finished`): every handoff
    /// that no longer needs the operator, with the notes of deleted Note
    /// handoffs. Returns how many notes went with them.
    pub fn delete_finished_handoffs(&self) -> usize {
        let notes = self.slot().handoffs.delete_finished();
        let mut removed = 0;
        for note_id in &notes {
            if self.slot().notes.remove(*note_id) {
                removed += 1;
            }
        }
        if removed > 0 {
            self.slot().persist_notes();
        }
        notify_changed(&self.handle.inner.ui);
        removed
    }

    /// Plans the import of a `new` Recipe handoff into the recipe library
    /// (`recipes/` next to `config.toml`): the file name from
    /// `recipe::slug(name)` and, on a collision, the next free one. Runs on
    /// the blocking pool; the returned future owns everything (spawnable).
    pub fn plan_recipe_import(
        &self,
        id: u64,
    ) -> impl std::future::Future<Output = Result<ImportPlan, String>> + Send + 'static {
        let dir = self.handle.inner.options.recipes_dir.clone();
        let payload = self.recipe_payload(id);
        async move {
            let dir = dir.ok_or_else(|| "no recipe library (no config folder)".to_owned())?;
            let payload = payload?;
            tokio::task::spawn_blocking(move || handoffs::plan_import(&dir, &payload.name))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())
        }
    }

    /// Imports a `new` Recipe handoff as `file_name` (one [`plan_recipe_import`]
    /// returned): re-decodes the stored share (capped), re-validates and writes
    /// `CreateNew` on the blocking pool; on success the handoff reads
    /// `imported`. Returns the library file name. The returned future owns
    /// everything (spawnable).
    ///
    /// Idempotent per handoff (QA-1607): imports run one at a time under the
    /// log's import lock and re-read the handoff under it, so a second
    /// import of one handoff (a double press, or two plans naming `x.toml`
    /// and `x-2.toml`) writes nothing and returns the file the first wrote.
    /// The write itself never replaces a file (`CreateNew` hard-links).
    ///
    /// [`plan_recipe_import`]: Self::plan_recipe_import
    pub fn import_recipe(
        &self,
        id: u64,
        file_name: String,
    ) -> impl std::future::Future<Output = Result<String, String>> + Send + 'static {
        let dir = self.handle.inner.options.recipes_dir.clone();
        let log = self.slot().handoffs.clone();
        let ui = self.handle.inner.ui.clone();
        async move {
            let dir = dir.ok_or_else(|| "no recipe library (no config folder)".to_owned())?;
            let one_at_a_time = log.lock_imports().await;
            let payload = match log.get(id) {
                Some(h) => match (&h.payload, h.state) {
                    (Payload::Recipe(r), hexe_core::apprentice::HandoffState::New) => r.clone(),
                    // Already imported (by a concurrent or an earlier call):
                    // report that file, write nothing.
                    (
                        Payload::Recipe(handoffs::RecipePayload {
                            imported_as: Some(done),
                            ..
                        }),
                        hexe_core::apprentice::HandoffState::Imported,
                    ) => return Ok(done.clone()),
                    _ => return Err(handoffs::ImportError::NotImportable.to_string()),
                },
                None => return Err("no such handoff".into()),
            };
            let name = file_name.clone();
            let mark = log.clone();
            // The write, the `imported` mark and the lock travel together
            // into the blocking job: a caller that stops waiting cannot let
            // a second import in before the first has been marked.
            tokio::task::spawn_blocking(move || {
                let _lock = one_at_a_time;
                handoffs::import_recipe(&dir, &payload, &name)?;
                mark.mark_imported(id, &name);
                Ok::<(), handoffs::ImportError>(())
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
            notify_changed(&ui);
            Ok(file_name)
        }
    }

    /// The payload of a `new` Recipe handoff.
    fn recipe_payload(&self, id: u64) -> Result<handoffs::RecipePayload, String> {
        match self.handoff(id) {
            Some(h) => match (&h.payload, h.state) {
                (Payload::Recipe(r), hexe_core::apprentice::HandoffState::New) => Ok(r.clone()),
                _ => Err(handoffs::ImportError::NotImportable.to_string()),
            },
            None => Err("no such handoff".into()),
        }
    }
}

/// Accepts connections until shutdown, serving each with a fresh facade.
async fn accept_loop(
    listener: TcpListener,
    tier: Tier,
    shutdown: Arc<Notify>,
    state: Arc<StdMutex<ServerState>>,
    ui: NoticeTx,
    handle: EngineHandle,
) {
    loop {
        let accepted = tokio::select! {
            _ = shutdown.notified() => break,
            r = listener.accept() => r,
        };
        let (stream, peer) = match accepted {
            Ok(pair) => pair,
            Err(_) => continue, // transient accept error; keep listening
        };
        // Defence in depth: only ever serve a loopback peer.
        if !peer.ip().is_loopback() {
            continue;
        }
        // An MCP client reads memory, never writes it (user decision).
        let memory = handle.apprentice().memory_mode();
        let Some(tools) = handle.apprentice().build_tools().map(|t| t.for_mcp(memory)) else {
            continue;
        };
        let conn_state = state.clone();
        let conn_ui = ui.clone();
        let conn_shutdown = shutdown.clone();
        tokio::spawn(async move {
            mark_client(&conn_state, 1);
            record(&conn_state, "connected", format!("client {peer}"), false);
            notify_changed(&conn_ui);

            // QA-1687: without this, Nagle holds each response for the
            // client's delayed ACK (~40 ms per call on loopback).
            let _ = stream.set_nodelay(true);
            let (read, write) = stream.into_split();
            let reader = BufReader::new(read);
            let activity_state = conn_state.clone();
            let activity_ui = conn_ui.clone();
            let serve =
                apprentice::serve_connection(&tools, tier, reader, write, |tool, is_error| {
                    record_call(
                        &activity_state,
                        &activity_ui,
                        &hexe_core::apprentice::driver::wire::display_name(tool),
                        is_error,
                    );
                });
            tokio::select! {
                _ = conn_shutdown.notified() => {}
                _ = serve => {}
            }

            mark_client(&conn_state, -1);
            record(&conn_state, "disconnected", format!("client {peer}"), false);
            notify_changed(&conn_ui);
        });
    }
}

/// The activity line of one tool call, for every caller of the facade (the
/// MCP transport and the built-in driver write the same line, AP6): the
/// tool's display name and `ok` or [`TOOL_ERROR`].
fn record_call(state: &Arc<StdMutex<ServerState>>, ui: &NoticeTx, tool: &str, is_error: bool) {
    record(
        state,
        tool,
        if is_error { TOOL_ERROR } else { "ok" },
        is_error,
    );
    notify_changed(ui);
}

fn mark_client(state: &Arc<StdMutex<ServerState>>, delta: i64) {
    if let Ok(mut s) = state.lock() {
        let next = i64::try_from(s.clients).unwrap_or(0) + delta;
        s.clients = usize::try_from(next.max(0)).unwrap_or(0);
    }
}

fn record(
    state: &Arc<StdMutex<ServerState>>,
    kind: &str,
    detail: impl Into<String>,
    is_error: bool,
) {
    if let Ok(mut s) = state.lock() {
        s.push(kind, detail, is_error);
    }
}

/// Persists the agent-notes layer to `path` off the UI thread (QA-1290).
/// JSONL, owner-only (0600), written to a temp file and renamed so a partial
/// write never corrupts the on-disk layer. A no-op without a path; any I/O
/// error is logged, never surfaced as a panic.
fn persist_notes(notes: &NoteStore, path: &Option<PathBuf>) {
    let Some(path) = path.clone() else {
        return;
    };
    let jsonl = notes.to_jsonl();
    tokio::spawn(async move {
        let res = tokio::task::spawn_blocking(move || write_notes_file(&path, jsonl.as_bytes()))
            .await
            .unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())));
        if let Err(e) = res {
            tracing::warn!(error = %e, "could not persist apprentice notes");
        }
    });
}

/// Writes `bytes` to `path` atomically, owner-only, creating the parent dir.
fn write_notes_file(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        // Core's: never re-creates a vanished project folder (CQ-1).
        hexe_core::project::fsutil::create_private_dir_all(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Best effort: keep the apprentice dir owner-only.
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".tmp-{}", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let write = || -> std::io::Result<()> {
        match std::fs::remove_file(&tmp) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let mut f = o.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    };
    write().inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Best-effort "something changed, re-read" signal (coalescable, droppable).
fn notify_changed(ui: &NoticeTx) {
    ui.offer(EngineNotice::Apprentice(ApprenticeNotice::Changed));
}

/// A push from the Apprentice: mostly the coalescing "re-read
/// [`ApprenticeApi::snapshot`]" signal, plus the answers to the window's
/// off-thread Import calls (AP2), which are delivered, never dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ApprenticeNotice {
    /// The server state, activity log or notes changed; re-read the snapshot.
    Changed,
    /// A facade queued a `ui_snapshot`/`ui_act` request on the
    /// [`super::ui_tree::UiBridge`] (ST4): serve the queue.
    UiTree,
    /// The answer to [`ApprenticeApi::request_import_plan`]: where an import
    /// of Recipe handoff `handoff` would write (AP2's Import confirm).
    ImportPlanned {
        /// The Recipe handoff.
        handoff: u64,
        /// The plan, or why there is none (worded for a toast).
        plan: Result<ImportPlan, String>,
    },
    /// The answer to [`ApprenticeApi::request_import`]: the library file
    /// written, or why not (worded for a toast).
    Imported {
        /// The Recipe handoff.
        handoff: u64,
        /// The file name written (`url2-base32.toml`), or the reason.
        result: Result<String, String>,
    },
    /// The answer to [`ApprenticeApi::set_api_key`] (AP6).
    #[allow(dead_code)] // the driver's stop (AP6), called by the prompt line
    ApiKeySaved(ApiKeySaved),
    /// The answer to [`ApprenticeApi::test_connection`] (playtest #9).
    ModelsProbed(ModelsProbed),
    /// The outcome of [`ApprenticeApi::tier3_start_configured`] (AT9): the
    /// autonomous run is running, or why it did not start (worded for a
    /// toast; nothing was sent).
    Tier3Started(Result<(), String>),
    /// The answer to [`ApprenticeApi::memory_open`] (AP6 §14.5).
    MemoryFile(Box<MemoryFileView>),
    /// An operator memory change finished (revert, delete, wipe): the
    /// detail or why not, for a toast.
    MemoryDone {
        /// `revert`, `delete`, `wipe`.
        what: &'static str,
        /// What happened.
        result: Result<String, String>,
    },
}

/// The window's Import calls (AP2): the futures of
/// [`ApprenticeApi::plan_recipe_import`] / [`ApprenticeApi::import_recipe`]
/// spawned off the UI thread, their answers delivered as notices.
impl ApprenticeApi<'_> {
    /// Plans the import of Recipe handoff `id` on the blocking pool; the plan
    /// arrives as [`ApprenticeNotice::ImportPlanned`].
    pub fn request_import_plan(&self, id: u64) {
        let fut = self.plan_recipe_import(id);
        let ui = self.handle.inner.ui.clone();
        tokio::spawn(async move {
            let plan = fut.await;
            ui.deliver(EngineNotice::Apprentice(ApprenticeNotice::ImportPlanned {
                handoff: id,
                plan,
            }))
            .await;
        });
    }

    /// Imports Recipe handoff `id` as `file_name` on the blocking pool; the
    /// outcome arrives as [`ApprenticeNotice::Imported`].
    pub fn request_import(&self, id: u64, file_name: String) {
        let fut = self.import_recipe(id, file_name);
        let ui = self.handle.inner.ui.clone();
        tokio::spawn(async move {
            let result = fut.await;
            ui.deliver(EngineNotice::Apprentice(ApprenticeNotice::Imported {
                handoff: id,
                result,
            }))
            .await;
        });
    }
}

impl EngineHandle {
    /// The Apprentice (M10): the local MCP server toggle, the read-only tool
    /// facade's state, and the quarantined agent-notes review.
    pub fn apprentice(&self) -> ApprenticeApi<'_> {
        ApprenticeApi::new(self)
    }

    /// The Apprentice's queue to the window's tree (ST4): the UI drains it.
    pub fn ui_tree(&self) -> super::ui_tree::UiBridge {
        self.inner.ui_tree.clone()
    }
}

// ===========================================================================
// Apprentice Tier 3 (AT8): the §4 command/event surface + the production
// worker-facade assembly (policy-on + Tier-2-confirm-off, built together).
// ===========================================================================

/// One goal for an autonomous run (AT8 StartRun seed).
#[derive(Debug, Clone)]
pub struct Tier3Goal {
    /// The goal text, in the operator's words.
    pub text: String,
    /// Qualitative or quantitative.
    pub kind: GoalKind,
    /// The target count for a quantitative goal (`0` otherwise).
    pub target_count: u32,
}

impl Tier3Goal {
    /// A qualitative goal.
    pub fn qualitative(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            kind: GoalKind::Qualitative,
            target_count: 0,
        }
    }
}

/// The request to start an autonomous Tier-3 run (AT8 StartRun): the seed goals,
/// the autonomy posture + any starting [`AllowAlways`] rules, the model id, the
/// tier the workers run at and the run budget.
#[derive(Debug, Clone)]
pub struct Tier3Start {
    /// The goals to seed the exploration store with.
    pub goals: Vec<Tier3Goal>,
    /// The autonomy posture (default: free safe-method sends, confirm mutations).
    pub posture: AutonomyPosture,
    /// Any per-run "allow always" rules the operator set up front.
    pub allow_always: Vec<AllowAlways>,
    /// The model id.
    pub model: String,
    /// The tier the workers run at (`Send` to let them send caged requests).
    pub tier: Tier,
    /// The run budget and timings.
    pub budget: RunBudget,
    /// AT10 — the model endpoint's posture (local vs remote), classified by the
    /// caller from the configured [`Endpoint`](hexe_core::apprentice::driver::endpoint::Endpoint)
    /// the `transport` was built from. Decides the remote gate at run start.
    pub endpoint: EndpointPosture,
    /// AT10 — `[apprentice] allow_remote`. A **remote** `endpoint` is refused at
    /// run start unless this is set (operator decision 2026-11-22: the autonomous
    /// run rides the existing `allow_remote` flag — no second key). A local
    /// endpoint ignores it.
    pub allow_remote: bool,
}

impl Tier3Start {
    /// A run of `goals` at `tier` with model `model`, the default posture and
    /// budget, no starting rules and a **local** endpoint (the scripted-transport
    /// default). The AT9 caller sets [`endpoint`](Self::endpoint) /
    /// [`allow_remote`](Self::allow_remote) from the live driver config.
    pub fn new(goals: Vec<Tier3Goal>, tier: Tier, model: impl Into<String>) -> Self {
        let model = model.into();
        let endpoint = EndpointPosture::local(model.clone());
        Self {
            goals,
            posture: AutonomyPosture::default(),
            allow_always: Vec::new(),
            model,
            tier,
            budget: RunBudget::default(),
            endpoint,
            allow_remote: false,
        }
    }

    /// Sets the model endpoint posture + `allow_remote` for the AT10 gate.
    pub fn with_endpoint(mut self, endpoint: EndpointPosture, allow_remote: bool) -> Self {
        self.endpoint = endpoint;
        self.allow_remote = allow_remote;
        self
    }
}

/// The self-contained factory for one autonomous run's **worker** inner facade.
/// Its [`InnerFacades::make`] builds a [`Role::Worker`] [`EngineApprenticeTools`]
/// over the engine's real stores **with the Tier-2 operator-confirm forced OFF**
/// ([`ConfirmPolicy::None`]). It is private and is only ever handed to the
/// orchestrator **wrapped in [`PolicyFacades`]** by [`tier3_worker_facades`], so
/// "policy-on + Tier-2-confirm-off" are assembled together and cannot come
/// apart (see [`tier3_worker_facades`]). The cage stays on in the inner facade.
struct Tier3WorkerFactory {
    history: HistoryStore,
    findings: Option<hexe_core::findings::FindingsStore>,
    assets: Option<hexe_core::assets::AssetStore>,
    scope: SharedScope,
    creds: Vec<CredRef>,
    /// The engine's graph world (EG2), handed to every worker facade so a
    /// worker's graph reads agree with the operator's.
    world: Arc<hexe_core::graph::SharedWorld>,
    /// The world task's pivot providers, likewise.
    pivots: Arc<PivotRegistry>,
    notes: NoteStore,
    notes_path: Option<PathBuf>,
    handoffs: HandoffLog,
    client: Client,
    checks: super::scanner::CheckSlot,
    confirms: Arc<ConfirmQueue>,
    state: Arc<StdMutex<ServerState>>,
    ui: NoticeTx,
    send_seq: Arc<AtomicU64>,
    engine: std::sync::Weak<super::Inner>,
    memory: Arc<MemoryShared>,
    timeout: Duration,
}

impl InnerFacades for Tier3WorkerFactory {
    type Tools = EngineApprenticeTools;

    fn make(&self) -> EngineApprenticeTools {
        let tier2 = Tier2 {
            client: self.client.clone(),
            checks: self.checks.clone(),
            confirms: self.confirms.clone(),
            state: self.state.clone(),
            ui: self.ui.clone(),
            send_seq: self.send_seq.clone(),
            // The Tier-2 operator-confirm is OFF: the AT7 autonomy policy owns
            // the single confirm for an autonomous run (see
            // `tier3_worker_facades`). The scope cage is independent and stays on.
            policy: SendPolicy {
                timeout: self.timeout,
                confirm: ConfirmPolicy::None,
                confirm_checks: false,
            },
            engine: self.engine.clone(),
        };
        EngineApprenticeTools {
            history: self.history.clone(),
            findings: self.findings.clone(),
            assets: self.assets.clone(),
            scope: self.scope.clone(),
            creds: self.creds.clone(),
            world: self.world.clone(),
            pivots: self.pivots.clone(),
            notes: self.notes.clone(),
            notes_path: self.notes_path.clone(),
            handoffs: self.handoffs.clone(),
            tier2: Some(tier2),
            asked: None,
            stop: None,
            role: Role::Worker,
            memory_mode: MemoryMode::Off,
            tasks: None,
            memory: self.memory.clone(),
            memory_writes: Arc::default(),
            memory_lines: Arc::default(),
            audit: (self.state.clone(), self.ui.clone()),
            // A worker is never offered the UI tools.
            ui_tree: super::ui_tree::UiBridge::detached(),
        }
    }

    /// The worker's records (a caged send, a refused call) say which step of
    /// the run asked (QA-3081).
    fn make_for(&self, _cancel: &CancellationToken, step: Option<&Intent>) -> Self::Tools {
        let tools = self.make();
        match step {
            Some(step) => tools.with_asked(handoffs::Asked {
                step: Some(handoffs::clamp(&step.text, handoffs::MAX_PROMPT)),
                ..handoffs::Asked::default()
            }),
            None => tools,
        }
    }
}

/// Assembles the autonomous worker's inner-facade factory with **both halves of
/// the AT8 confirm-exactly-once invariant built together, in one place**: the
/// Tier-2 operator-confirm is forced OFF inside [`Tier3WorkerFactory::make`] and
/// the AT7 [`PolicyFacades`] wrap is applied here. Because this is the *only*
/// construction site and it always wraps the confirm-off factory in the policy,
/// no autonomous assembly can have Tier-2-confirm off without the policy in the
/// path. A mutating worker send is therefore confirmed **exactly once** — by the
/// policy — never twice (no Tier-2 second prompt) and never zero (the policy
/// parks it); the [`ScopeCage`] stays on underneath. Returns `None` without an
/// open project or an upstream client.
fn tier3_worker_facades(
    inner: &Arc<super::Inner>,
    policy: Arc<AutonomyPolicy>,
) -> Option<PolicyFacades<Tier3WorkerFactory>> {
    let history = inner.history.clone()?;
    let client = inner.client.clone()?;
    let creds = super::graph::cred_refs(&inner.creds.snapshot().0);
    let slot = &inner.apprentice;
    let factory = Tier3WorkerFactory {
        history,
        findings: inner.findings.clone(),
        assets: inner.assets.clone(),
        scope: inner.scope.clone(),
        creds,
        world: inner.world.shared(),
        pivots: inner.world.pivots(),
        notes: slot.notes.clone(),
        notes_path: slot.notes_path.clone(),
        handoffs: slot.handoffs.clone(),
        client,
        checks: inner.checks.clone(),
        confirms: slot.confirms.clone(),
        state: slot.state.clone(),
        ui: inner.ui.clone(),
        send_seq: slot.send_seq.clone(),
        engine: Arc::downgrade(inner),
        memory: slot.memory.clone(),
        timeout: slot.policy.timeout,
    };
    Some(PolicyFacades::new(Arc::new(factory), policy))
}

impl ApprenticeApi<'_> {
    fn ui(&self) -> &NoticeTx {
        &self.handle.inner.ui
    }

    /// Starts an autonomous Tier-3 run (AT8 `StartRun`). Builds a fresh per-run
    /// exploration store seeded with `req.goals`, the AT7 [`AutonomyPolicy`] at
    /// `req.posture`, and the production worker-facade assembly (policy-on +
    /// Tier-2-confirm-off, via [`tier3_worker_facades`]), then spawns the
    /// orchestrator over `transport`. Every worker send still flows worker →
    /// policy → cage → confirm, confirmed exactly once by the policy. Refuses if
    /// a run is active, no project is open, or Tier 2 is requested without an
    /// upstream client. The `transport` is injected by the caller (the AP6
    /// driver's `HttpTransport` in production, a scripted transport in tests), so
    /// this engine glue stays free of the model-endpoint plumbing (AT9/AT10).
    pub fn start_tier3<M>(&self, req: Tier3Start, transport: Arc<M>) -> Result<(), String>
    where
        M: ModelTransport + 'static,
    {
        self.handle.refuse_in_example("The Apprentice is")?;
        // AT10 (D-T3.4) — the remote-endpoint gate, fail-closed before anything
        // is built: an autonomous run uploads hours of target data continuously,
        // so a **remote** model endpoint is refused unless `allow_remote` is set
        // (it rides the existing flag; no second key). A **local** endpoint
        // always proceeds. The ScopeCage (targets) is independent and unchanged.
        authorize_endpoint(&req.endpoint, req.allow_remote).map_err(|e| e.to_string())?;
        let disclosure = UploadDisclosure::for_run(&req.endpoint);
        if self.slot().tier3.is_running() {
            return Err("an autonomous run is already active".into());
        }
        let inner = &self.handle.inner;
        if inner.history.is_none() {
            return Err("no project is open".into());
        }
        if req.tier == Tier::Send && inner.client.is_none() {
            return Err("no upstream client: Tier 2 (send) is unavailable".into());
        }
        let store = Arc::new(ExplorationStore::new());
        for g in &req.goals {
            store.add_operator_goal(&g.text, g.kind, g.target_count);
        }
        let policy = Arc::new(AutonomyPolicy::new(req.posture));
        for rule in req.allow_always {
            policy.allow_always(rule);
        }
        let facades = tier3_worker_facades(inner, policy.clone())
            .ok_or_else(|| "Tier 3 needs an open project and an upstream client".to_string())?;
        let ui = inner.ui.clone();
        let on_change: tier3_glue::OnChange = Arc::new(move || notify_changed(&ui));
        self.slot()
            .tier3
            .start(
                store,
                policy,
                Arc::new(facades),
                transport,
                req.model,
                req.tier,
                req.budget,
                disclosure,
                on_change,
            )
            .map_err(|e| e.to_string())?;
        notify_changed(self.ui());
        Ok(())
    }

    /// Test seam: the active run's policy (to park a request on it).
    #[cfg(test)]
    pub(crate) fn tier3_policy(&self) -> Option<Arc<AutonomyPolicy>> {
        self.slot().tier3.policy()
    }

    /// Whether an autonomous run is active (the UI reads the snapshot).
    #[cfg(test)]
    pub fn tier3_is_running(&self) -> bool {
        self.slot().tier3.is_running()
    }

    /// The AT9 read seam: a cheap, bytes-free snapshot of the Tier-3 run. The
    /// slot builds the run state; the engine fills AT10's `planned_disclosure`
    /// from the configured endpoint (the same posture a run would start with),
    /// so the Start offer and terminal views disclose where data would go
    /// **before** a run begins.
    pub fn tier3_snapshot(&self) -> tier3_glue::Tier3Snapshot {
        let mut snap = self.slot().tier3.snapshot();
        let (posture, allow_remote) = self.tier3_endpoint();
        let (configured, plaintext) = self.tier3_endpoint_note();
        snap.planned_disclosure = Some(UploadDisclosure::for_run(&posture));
        snap.starting = self.slot().tier3.is_starting();
        snap.endpoint_configured = configured;
        snap.endpoint_plaintext = plaintext;
        snap.allow_remote = allow_remote;
        snap
    }

    /// Pauses the active run (AT8 `PauseRun`): no new work is scheduled; in-flight
    /// workers finish, so a mutation is never left half-sent. Returns whether a
    /// run was active.
    pub fn tier3_pause(&self) -> bool {
        self.tier3_fire(self.slot().tier3.pause())
    }

    /// Resumes a paused run (AT8 `ResumeRun`). Returns whether a run was active.
    pub fn tier3_resume(&self) -> bool {
        self.tier3_fire(self.slot().tier3.resume())
    }

    /// Stops the active run (AT8): fail-closed — parked approvals are denied and
    /// every worker is cancelled. Returns whether a run was active.
    pub fn tier3_stop(&self) -> bool {
        self.tier3_fire(self.slot().tier3.request_stop())
    }

    /// Cancels one work item of the active run (AT8 `ControlWorkItem`): a pending
    /// intent is skipped, an in-flight worker is cancelled without killing the
    /// run (its in-flight send still fails closed). Returns whether a run was
    /// active.
    pub fn tier3_control_work_item(&self, intent: u64) -> bool {
        self.tier3_fire(self.slot().tier3.control_work_item(intent))
    }

    /// Delivers an operator message to the active run mid-run (AT8
    /// `InterruptAndMessage`): it reaches the next planner situation, never a
    /// send path. Returns whether a run was active.
    pub fn tier3_interrupt_and_message(&self, text: impl Into<String>) -> bool {
        self.tier3_fire(self.slot().tier3.interrupt_and_message(text))
    }

    /// Adds a goal to the active run mid-run (AT8 `InjectGoal`) and wakes the
    /// planner. The resulting work still flows worker → policy → cage → confirm.
    /// Returns the new goal id, or `None` when nothing is running.
    pub fn tier3_inject_goal(&self, text: &str, kind: GoalKind, target_count: u32) -> Option<u64> {
        let out = self.slot().tier3.inject_goal(text, kind, target_count);
        if out.is_some() {
            notify_changed(self.ui());
        }
        out
    }

    /// Wakes the active run's planner on new in-scope traffic (AT5 external
    /// wake). No-op when nothing is running.
    // Not wired yet: nothing calls it when new in-scope traffic arrives (the
    // planner still wakes on its own sweep and on an injected goal).
    #[allow(dead_code)]
    pub fn tier3_wake(&self) {
        self.slot().tier3.wake();
    }

    /// The sends parked for the operator on the active run (the approval
    /// side-channel view).
    pub fn tier3_approvals(&self) -> Vec<ApprovalRequest> {
        self.slot().tier3.approvals()
    }

    /// Approves one parked send (AT7 `Approve`): it proceeds to the cage.
    pub fn tier3_approve(&self, id: u64) -> bool {
        self.tier3_approval(ApprovalOp::Approve(id))
    }

    /// Denies one parked send (AT7 `Deny`): not sent.
    pub fn tier3_deny(&self, id: u64) -> bool {
        self.tier3_approval(ApprovalOp::Deny(id))
    }

    /// Approves or denies a batch of parked sends (AT7 `ApprovalBatch`).
    pub fn tier3_approval_batch(&self, ids: Vec<u64>, approve: bool) -> bool {
        self.tier3_approval(ApprovalOp::ApprovalBatch { ids, approve })
    }

    /// Denies parked sends because of `reason`, not because the operator said no
    /// (the run window was hidden, HEXE quits); the run's log names it.
    pub fn tier3_deny_for(&self, ids: Vec<u64>, reason: DenyReason) -> bool {
        self.tier3_approval(ApprovalOp::DenyFor { ids, reason })
    }

    /// Adds a per-run "allow always" rule (AT7 `AllowAlways`): a matching future
    /// send skips the prompt (still caged).
    pub fn tier3_allow_always(&self, rule: AllowAlways) -> bool {
        self.tier3_approval(ApprovalOp::AllowAlways(rule))
    }

    /// Drops the run's "allow always" rules: requests ask again. What already
    /// went out is not recalled; what waits is not touched.
    pub fn tier3_clear_rules(&self) -> bool {
        self.tier3_approval(ApprovalOp::ClearRules)
    }

    /// Applies one AT7 approval op to the active run's policy, firing a notice.
    fn tier3_approval(&self, op: ApprovalOp) -> bool {
        self.tier3_fire(self.slot().tier3.apply_approval(op))
    }

    /// Offers a coalescing notice when `acted` is true (a run was active).
    fn tier3_fire(&self, acted: bool) -> bool {
        if acted {
            notify_changed(self.ui());
        }
        acted
    }
}

#[cfg(test)]
#[path = "apprentice_handoff_tests.rs"]
mod handoff_tests;

#[cfg(test)]
#[path = "apprentice_sc5_tests.rs"]
mod sc5_tests;

#[cfg(test)]
#[path = "apprentice_sc6_tests.rs"]
mod sc6_tests;

#[cfg(test)]
#[path = "apprentice_firstrun_tests.rs"]
mod firstrun_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::engine::RealEngine;
    use hexe_core::apprentice::tools::CookRecipeArgs;
    use hexe_core::graph::EdgeKind;
    use hexe_core::history::NewEntry;
    use hexe_core::http::HttpMessage;
    use hexe_core::net::{Scheme, Target};

    fn entry(host: &str, target: &str) -> NewEntry {
        let req = format!("GET {target} HTTP/1.1\r\nHost: {host}\r\nCookie: sid=abc\r\n\r\n");
        let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<p>";
        NewEntry::new(
            ToolSource::Proxy,
            Target::new(Scheme::Https, host, 443),
            HttpMessage::request(req.into_bytes()),
            Some(HttpMessage::response(resp.as_bytes().to_vec())),
        )
    }

    async fn seeded() -> (RealEngine, EngineApprenticeTools) {
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle
            .history()
            .unwrap()
            .insert(vec![
                entry("shop.example", "/a?id=1"),
                entry("shop.example", "/b?id=2"),
            ])
            .await
            .unwrap();
        let tools = handle.apprentice().build_tools().unwrap();
        (rig, tools)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn query_history_is_bounded_and_metadata_only() {
        let (rig, tools) = seeded().await;
        let digest = tools
            .query_history(QueryHistoryArgs {
                limit: Some(9999),
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(digest.returned <= MAX_HISTORY_LIMIT as usize);
        assert_eq!(digest.rows[0].method, "GET");
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// QA-2401 (third playtest): the main thread's `query_history` and
    /// `get_entity` printed `/admin/export?token=TOKEN-PATHSECRET-4242`
    /// verbatim; the model copied it into MEMORY.md. Ordinary values stay.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn tool_results_redact_path_and_query_tokens() {
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        let ids = handle
            .history()
            .unwrap()
            .insert(vec![
                entry("shop.example", "/admin/export?token=TOKEN-PATHSECRET-4242"),
                entry("shop.example", "/files/RESETTOKEN-INPATH-5150/raw"),
                entry("shop.example", "/api/item?id=abc"),
            ])
            .await
            .unwrap();
        let tools = handle.apprentice().build_tools().unwrap();
        let digest = tools
            .query_history(QueryHistoryArgs::default())
            .await
            .unwrap();
        let text = serde_json::to_string(&digest).unwrap();
        assert!(!text.contains("PATHSECRET"), "{text}");
        assert!(!text.contains("INPATH"), "{text}");
        assert!(text.contains("/admin/export?token={redacted}"), "{text}");
        assert!(text.contains("/files/{redacted}/raw"), "{text}");
        assert!(text.contains("/api/item?id=abc"), "{text}");
        for id in &ids {
            let e = tools
                .get_entity(GetEntityArgs {
                    node: format!("request:{}", id.id.0),
                })
                .await
                .unwrap();
            let text = serde_json::to_string(&e).unwrap();
            assert!(!text.contains("PATHSECRET"), "{text}");
            assert!(!text.contains("INPATH"), "{text}");
        }
        let host = tools
            .get_entity(GetEntityArgs {
                node: "host:shop.example".into(),
            })
            .await
            .unwrap();
        let text = serde_json::to_string(&host).unwrap();
        assert!(
            !text.contains("PATHSECRET") && !text.contains("INPATH"),
            "{text}"
        );
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn get_entity_returns_host_neighbours_via_graph() {
        let (rig, tools) = seeded().await;
        let entity = tools
            .get_entity(GetEntityArgs {
                node: "host:shop.example".into(),
            })
            .await
            .unwrap();
        assert_eq!(entity.node.kind, "host");
        let request_to = entity
            .neighbors
            .iter()
            .find(|g| g.edge == EdgeKind::RequestTo.label())
            .expect("request-to group");
        assert_eq!(request_to.total, "2");
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// Polls `get_entity(node)` until `ok` holds (the world takes the rows
    /// in its own time).
    async fn entity_until(
        tools: &EngineApprenticeTools,
        node: &str,
        ok: impl Fn(&EntitySummary) -> bool,
    ) -> EntitySummary {
        let mut last = None;
        for _ in 0..crate::testkit::engine::polls(50) {
            // "Not found" until the world holds it (CQ-20).
            let e = tools.get_entity(GetEntityArgs { node: node.into() }).await;
            if let Ok(e) = &e {
                if ok(e) {
                    return e.clone();
                }
            }
            last = Some(e);
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("`{node}` never answered as wanted: {last:?}")
    }

    /// The world's `shop.example` host, once the world holds it.
    async fn wait_for_host(tools: &EngineApprenticeTools) -> hexe_core::graph::world::EntityId {
        use hexe_core::graph::world::{EntityKey, HostKey};
        for _ in 0..crate::testkit::engine::polls(25) {
            let id = tools
                .world
                .read(|w, _| w.lookup(&EntityKey::Host(HostKey::parse("shop.example").unwrap())));
            if let Some(id) = id {
                return id;
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        panic!("the world never held the host")
    }

    /// EG5 (spec §3, acceptance 29): every ref form `node_ref` emitted
    /// before still parses and answers, naming the same node (the old
    /// `parse_node_ref` forms, plus `endpoint:`/`point:` it emitted but did
    /// not read); the new forms are additions.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn get_entity_answers_every_old_ref_form_and_the_new_ones() {
        let (rig, tools) = seeded().await;
        let fid = hexe_core::findings::FindingId::from_bytes([7; 16]);
        let old = [
            "host:shop.example".to_owned(),
            "service:shop.example:443".to_owned(),
            "endpoint:https://shop.example/a".to_owned(),
            "param:id".to_owned(),
            "value:id=1".to_owned(),
            "cookie:sid".to_owned(),
            "jwt:eyJhbGciOiJub25lIn0.e30.".to_owned(),
            "cred:c1".to_owned(),
            format!("finding:{fid}"),
            "session:s1".to_owned(),
            "point:1:param.value".to_owned(),
            "request:1".to_owned(),
        ];
        // The world takes the rows in its own time.
        wait_for_host(&tools).await;
        // The seeded traffic holds nothing for these four: they still parse,
        // and answer "not found" (CQ-20), never a made-up node.
        let unseen = ["jwt:", "cred:", "finding:", "session:"];
        for r in &old {
            match tools.get_entity(GetEntityArgs { node: r.clone() }).await {
                Ok(e) => assert_eq!(&e.node.node, r, "`{r}` answers as itself"),
                Err(ToolError::NotFound(_)) if unseen.iter().any(|k| r.starts_with(k)) => {}
                Err(err) => panic!("`{r}`: {err:?}"),
            }
        }
        // Spelled with capitals, a host is still the same host.
        let e = tools
            .get_entity(GetEntityArgs {
                node: "host:Shop.Example".into(),
            })
            .await
            .unwrap();
        assert_eq!(e.node.node, "host:shop.example");
        // New: one method endpoint, and any entity by its durable key.
        let get = entity_until(&tools, "endpoint:GET https://shop.example/a", |e| {
            e.node.label == "GET /a"
        })
        .await;
        assert_eq!(get.node.node, "endpoint:GET https://shop.example/a");
        let key = hexe_core::graph::view::EntityRef::parse("endpoint:GET https://shop.example/a")
            .unwrap()
            .durable()
            .unwrap()
            .to_string();
        let by_key = tools
            .get_entity(GetEntityArgs {
                node: format!("entity:{key}"),
            })
            .await
            .unwrap();
        assert_eq!(by_key.node.label, "GET /a");
        // Junk is a typed error, never a panic.
        for bad in ["bogus", "mystery:thing", "endpoint:GET nope", "entity:%%"] {
            assert!(
                tools
                    .get_entity(GetEntityArgs { node: bad.into() })
                    .await
                    .is_err(),
                "{bad}"
            );
        }
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// CQ-20: `get_entity {"node":"host:../../x"}` answered `isError:false`
    /// with a host node, no neighbours and a `requests to ../../x` pivot of
    /// 0. A ref the project holds nothing for is "not found" for every node
    /// kind, with the same `isError` shape as the other tools' not-found.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn get_entity_is_not_found_for_what_the_project_does_not_hold() {
        let (rig, tools) = seeded().await;
        wait_for_host(&tools).await;
        let fid = hexe_core::findings::FindingId::from_bytes([9; 16]);
        let unknown = [
            "host:../../x".to_owned(),
            "host:nobody.example".to_owned(),
            "service:nobody.example:443".to_owned(),
            "service:shop.example:8443".to_owned(),
            "endpoint:https://nobody.example/a".to_owned(),
            "endpoint:https://shop.example/never".to_owned(),
            "endpoint:GET https://nobody.example/a".to_owned(),
            "param:never_sent".to_owned(),
            "value:never_sent=1".to_owned(),
            // QA-CQ3-T1: an empty value of a name the project never saw.
            "value:a=".to_owned(),
            "value:never_sent=".to_owned(),
            "cookie:never_set".to_owned(),
            "jwt:eyJhbGciOiJub25lIn0.e30.".to_owned(),
            "cred:nobody".to_owned(),
            format!("finding:{fid}"),
            "session:nobody".to_owned(),
            "point:999999:param.value".to_owned(),
            "request:999999".to_owned(),
            "request:-1".to_owned(),
        ];
        for r in &unknown {
            match tools.get_entity(GetEntityArgs { node: r.clone() }).await {
                Err(ToolError::NotFound(what)) => assert!(what.contains("entity"), "{what}"),
                other => panic!("`{r}` must be not found, got {other:?}"),
            }
        }
        // QA-CQ3-T1: an empty or malformed id is an error for every kind
        // (never a node made from the ref's own text).
        let empty = [
            "host:",
            "service:",
            "service::443",
            "endpoint:",
            "param:",
            "param: ",
            "value:",
            "value:=",
            "value:=b",
            "cookie:",
            "jwt:",
            "cred:",
            "finding:",
            "session:",
            "point:",
            "point:1:",
            "request:",
            "entity:",
        ];
        let malformed = [
            "host",
            ":",
            "",
            "service:shop.example",
            "service:shop.example:port",
            "service:shop.example:99999",
            "endpoint:GET nope",
            "value:noequals",
            "finding:not-a-uuid",
            "point:x:param.value",
            "point:1",
            "request:abc",
            "request:1.5",
            "entity:%%",
            "mystery:thing",
        ];
        for r in empty.iter().chain(&malformed) {
            let got = tools
                .get_entity(GetEntityArgs {
                    node: (*r).to_owned(),
                })
                .await;
            assert!(got.is_err(), "`{r}` must be an error, got {got:?}");
            let out = hexe_core::apprentice::tools::call_tool(
                &tools,
                Tier::ReadOnly,
                "get_entity",
                serde_json::json!({ "node": r }),
            )
            .await
            .unwrap_or_else(|_| panic!("get_entity is a Tier 1 tool"));
            assert!(out.is_error, "`{r}`: {}", out.text);
        }
        // Over the tool dispatch it is an `isError` result naming the ref.
        let out = hexe_core::apprentice::tools::call_tool(
            &tools,
            Tier::ReadOnly,
            "get_entity",
            serde_json::json!({ "node": "host:../../x" }),
        )
        .await
        .unwrap_or_else(|_| panic!("get_entity is a Tier 1 tool"));
        assert!(out.is_error);
        assert!(out.text.contains("not found"), "{}", out.text);
        let all = format!("{} {}", out.text, out.structured);
        assert!(!all.contains("requests to"), "no pivot is made up: {all}");
        // What the project does hold still answers.
        for r in ["host:shop.example", "cookie:sid", "param:id", "request:1"] {
            entity_until(&tools, r, |_| true).await;
        }
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// EG5 (spec §3, question 5 = `tags`): the digest carries the user's
    /// tags, folded to lower case, and never the user's note; the reply stays
    /// bounded and has no raw bytes.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn get_entity_shows_folded_tags_and_never_the_note() {
        use hexe_core::graph::world::components::{Note, Tags};
        use hexe_core::graph::world::Commands;
        let (rig, tools) = seeded().await;
        let id = wait_for_host(&tools).await;
        let mut c = Commands::new();
        c.set(id, Tags::from_typed(["Prod", "login-flow"]));
        c.set(id, Note::new("PRIVATE-NOTE-ask-Sam-first"));
        tools.world.apply(c);
        let e = tools
            .get_entity(GetEntityArgs {
                node: "host:shop.example".into(),
            })
            .await
            .unwrap();
        assert_eq!(e.facts.tags, ["login-flow", "prod"]);
        assert!(!e.facts.sources.is_empty(), "{e:?}");
        let text = serde_json::to_string(&e).unwrap();
        assert!(!text.contains("PRIVATE-NOTE"), "{text}");
        assert!(!text.contains("Sam"), "{text}");
        assert!(!text.contains("HTTP/1.1"), "no raw bytes: {text}");
        assert!(e.neighbors.len() <= MAX_GRAPH_ROWS);
        assert!(e.neighbors.iter().all(|g| g.sample.len() <= MAX_GRAPH_ROWS));
        assert!(e.pivots.len() <= MAX_GRAPH_ROWS);
        // A request node has no tags: the new fields stay out of the JSON.
        let r = tools
            .get_entity(GetEntityArgs {
                node: "request:1".into(),
            })
            .await
            .unwrap();
        let text = serde_json::to_string(&r).unwrap();
        assert!(!text.contains("\"tags\""), "{text}");
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn list_insertion_points_discovers_on_a_stored_request() {
        let (rig, tools) = seeded().await;
        let summary = tools
            .list_insertion_points(ListPointsArgs { request_id: 1 })
            .await
            .unwrap();
        assert!(summary.points.iter().any(|p| p.name == "id"));
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn add_note_is_quarantined_and_apprentice_attributed() {
        let (rig, tools) = seeded().await;
        let receipt = tools
            .add_note(AddNoteArgs {
                node: "host:shop.example".into(),
                title: None,
                body: "uses a JWT cookie".into(),
            })
            .await
            .unwrap();
        assert_eq!(receipt.source, "apprentice");
        assert_eq!(receipt.status, "quarantined");
        // Visible in the shared store, distinct from operator notes.
        let notes = tools.notes.list();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].status, NoteStatus::Quarantined);
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn cook_recipe_hands_back_a_share_string() {
        let (rig, tools) = seeded().await;
        let share = tools
            .cook_recipe(CookRecipeArgs {
                name: Some("demo".into()),
                steps: vec![hexe_core::apprentice::tools::RecipeStepArg {
                    op: "base64-encode".into(),
                    args: serde_json::Value::Null,
                    extra: Default::default(),
                }],
            })
            .await
            .unwrap();
        assert!(share.share.starts_with("hexe:transmutation:v1:"));
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn start_refuses_a_non_loopback_address() {
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        let public: SocketAddr = "0.0.0.0:0".parse().unwrap();
        assert!(handle.apprentice().start(Some(public)).is_err());
        assert!(!handle.apprentice().is_running());
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn server_handshakes_and_lists_only_read_only_tools() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        use tokio::net::TcpStream;

        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle
            .history()
            .unwrap()
            .insert(vec![entry("shop.example", "/a?id=1")])
            .await
            .unwrap();
        let addr = handle
            .apprentice()
            .start(Some("127.0.0.1:0".parse().unwrap()))
            .unwrap();

        let stream = TcpStream::connect(addr).await.unwrap();
        let (read, mut write) = stream.into_split();
        let mut reader = BufReader::new(read);

        write
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n")
            .await
            .unwrap();
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let v: serde_json::Value = serde_json::from_str(&line).unwrap();
        let names: Vec<String> = v["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect();
        assert!(names.contains(&"query_history".to_owned()));
        assert!(!names
            .iter()
            .any(|n| n == "send_request" || n == "run_check"));

        // A tools/call over the wire returns a bounded result.
        write
            .write_all(
                b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/call\",\"params\":{\"name\":\"query_history\",\"arguments\":{}}}\n",
            )
            .await
            .unwrap();
        line.clear();
        reader.read_line(&mut line).await.unwrap();
        let v: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["result"]["isError"], false);

        handle.apprentice().stop();
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    // -----------------------------------------------------------------------
    // QA-1320..1339: adversarial Tier-1 security hardening.
    // -----------------------------------------------------------------------

    /// A stored request whose *destination* is `127.0.0.1:port` — i.e. a live,
    /// reachable target. Used to prove no tool ever dials it.
    fn entry_to(port: u16) -> NewEntry {
        let req =
            format!("GET /a?id=1 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nCookie: sid=abc\r\n\r\n");
        let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<p>";
        NewEntry::new(
            ToolSource::Proxy,
            Target::new(Scheme::Http, "127.0.0.1", port),
            HttpMessage::request(req.into_bytes()),
            Some(HttpMessage::response(resp.as_bytes().to_vec())),
        )
    }

    /// Writes one JSON-RPC line and reads exactly one response line back.
    async fn rpc(
        write: &mut (impl tokio::io::AsyncWriteExt + Unpin),
        reader: &mut (impl tokio::io::AsyncBufReadExt + Unpin),
        line: &str,
    ) -> serde_json::Value {
        write.write_all(line.as_bytes()).await.unwrap();
        write.write_all(b"\n").await.unwrap();
        write.flush().await.unwrap();
        let mut buf = String::new();
        reader.read_line(&mut buf).await.unwrap();
        serde_json::from_str(&buf).unwrap_or(serde_json::Value::Null)
    }

    /// The core claim, proven end-to-end: with a stored request whose
    /// destination is a **live loopback listener**, driving every exposed tool
    /// over the real MCP socket opens **zero** connections to that target. The
    /// sink counter must stay at 0 — no tool sends, replays, fetches or probes.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn no_tool_opens_an_outbound_connection_to_the_target() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::BufReader;
        use tokio::net::{TcpListener, TcpStream};

        // A loopback sink that must stay empty: any byte it accepts is a breach.
        let sink = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let sink_addr = sink.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_task = hits.clone();
        let sink_task = tokio::spawn(async move {
            loop {
                if let Ok((stream, _)) = sink.accept().await {
                    hits_task.fetch_add(1, Ordering::SeqCst);
                    drop(stream);
                }
            }
        });

        // Seed history with a transaction pointing at the live sink.
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle
            .history()
            .unwrap()
            .insert(vec![entry_to(sink_addr.port())])
            .await
            .unwrap();

        let addr = handle
            .apprentice()
            .start(Some("127.0.0.1:0".parse().unwrap()))
            .unwrap();
        let stream = TcpStream::connect(addr).await.unwrap();
        let (read, mut write) = stream.into_split();
        let mut reader = BufReader::new(read);
        let host = format!("host:127.0.0.1:{}", sink_addr.port());

        // Every exposed tool, with crafted args that reference the live target.
        let calls = [
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#.to_owned(),
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#.to_owned(),
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"query_history","arguments":{"limit":50}}}"#.to_owned(),
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"query_history","arguments":{"text":"id","host":"127.0.0.1"}}}"#.to_owned(),
            format!(
                r#"{{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{{"name":"get_entity","arguments":{{"node":"{host}"}}}}}}"#
            ),
            r#"{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"get_entity","arguments":{"node":"request:1"}}}"#.to_owned(),
            r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"get_entity","arguments":{"node":"param:id"}}}"#.to_owned(),
            r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"get_entity","arguments":{"node":"cookie:sid"}}}"#.to_owned(),
            r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"get_entity","arguments":{"node":"service:127.0.0.1:443"}}}"#.to_owned(),
            r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"list_insertion_points","arguments":{"request_id":1}}}"#.to_owned(),
            format!(
                r#"{{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{{"name":"add_note","arguments":{{"node":"{host}","body":"reachable?"}}}}}}"#
            ),
            r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":{"name":"cook_recipe","arguments":{"steps":[{"op":"url-encode"}]}}}"#.to_owned(),
        ];
        for line in &calls {
            let v = rpc(&mut write, &mut reader, line).await;
            assert!(!v.is_null(), "a response came back for {line}");
            if let Some(err) = v.get("result").and_then(|r| r.get("isError")) {
                // Tool-level errors are fine (e.g. a missing node); a panic/hang
                // or an outbound send is not.
                let _ = err;
            }
        }

        // Give any (hypothetical) outbound dial time to land on the sink.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert_eq!(
            hits.load(Ordering::SeqCst),
            0,
            "Tier-1 opened an outbound connection to the target — breach"
        );

        handle.apprentice().stop();
        sink_task.abort();
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn start_refuses_every_non_loopback_family() {
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle
            .history()
            .unwrap()
            .insert(vec![entry("shop.example", "/a?id=1")])
            .await
            .unwrap();
        for bad in [
            "0.0.0.0:0",
            "10.0.0.1:8072",
            "192.168.1.5:8072",
            "[::]:8072",
            "[::1]:0", // loopback IPv6 is allowed; sanity below handles it
            "8.8.8.8:8072",
        ] {
            let addr: SocketAddr = bad.parse().unwrap();
            let res = handle.apprentice().start(Some(addr));
            if addr.ip().is_loopback() {
                // ::1 is loopback: it may bind — stop it again at once.
                if res.is_ok() {
                    handle.apprentice().stop();
                }
            } else {
                assert!(res.is_err(), "{bad} must be refused");
                assert!(!handle.apprentice().is_running(), "{bad} left it running");
            }
        }
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn engine_shutdown_stops_the_server() {
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle
            .history()
            .unwrap()
            .insert(vec![entry("shop.example", "/a?id=1")])
            .await
            .unwrap();
        let addr = handle
            .apprentice()
            .start(Some("127.0.0.1:0".parse().unwrap()))
            .unwrap();
        assert!(handle.apprentice().is_running());
        rig.shutdown(std::time::Duration::from_secs(2)).await;
        // The listener is released by engine shutdown without a hang or panic.
        let _ = addr; // address captured for clarity
    }

    // -----------------------------------------------------------------------
    // M11 / QA-1340..1369: Tier-2 scope-caged send.
    // -----------------------------------------------------------------------

    use hexe_core::apprentice::tools::{HeaderArg, RunCheckArgs, SendRequestArgs};
    use hexe_core::scope::{Scope, ScopeRule};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A loopback sink counting every connection it accepts. Any accept on the
    /// agent path for an out-of-scope target is a breach.
    async fn sink() -> (SocketAddr, std::sync::Arc<AtomicUsize>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = std::sync::Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        tokio::spawn(async move {
            while let Ok((s, _)) = listener.accept().await {
                h.fetch_add(1, Ordering::SeqCst);
                drop(s);
            }
        });
        (addr, hits)
    }

    /// A loopback origin that answers `200` and counts requests.
    async fn counting_origin() -> (u16, std::sync::Arc<AtomicUsize>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = std::sync::Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let h = h.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 1024];
                    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        match s.read(&mut chunk).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => buf.extend_from_slice(chunk.get(..n).unwrap_or_default()),
                        }
                    }
                    h.fetch_add(1, Ordering::SeqCst);
                    let _ = s
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                        )
                        .await;
                });
            }
        });
        (port, hits)
    }

    fn only_host(host: &str) -> Scope {
        Scope::new().include(ScopeRule::host(host).unwrap())
    }

    fn send_args(url: &str, method: Option<&str>) -> SendRequestArgs {
        SendRequestArgs {
            url: url.to_owned(),
            method: method.map(|m| m.to_owned()),
            headers: Vec::new(),
            body: None,
            body_base64: None,
        }
    }

    /// Sets the Apprentice to Tier 2 and returns the built send facade.
    async fn tier2_tools(handle: &EngineHandle) -> EngineApprenticeTools {
        handle
            .apprentice()
            .start_tier(Some("127.0.0.1:0".parse().unwrap()), Tier::Send)
            .expect("tier-2 server starts");
        handle.apprentice().build_tools().expect("facade")
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn out_of_scope_send_request_sends_zero_probes() {
        let (sink_addr, hits) = sink().await;
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle.scope().set(only_host("in-scope.test"));
        let tools = tier2_tools(&handle).await;

        let out = tools
            .send_request(send_args(
                &format!("http://127.0.0.1:{}/x", sink_addr.port()),
                Some("GET"),
            ))
            .await
            .unwrap();
        assert!(!out.sent, "out-of-scope request must not send");
        assert!(out.dropped.is_some());
        assert!(out.history_id.is_none());
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert_eq!(
            hits.load(Ordering::SeqCst),
            0,
            "the cage dropped it before any connection"
        );
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// The row of a send that got a 407 after it was written says so, and
    /// names the proxy.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_refused_send_keeps_what_the_wire_told() {
        use hexe_core::net::UpstreamConfig;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let _ = s.read(&mut [0u8; 4096]).await;
                let answer = b"HTTP/1.1 407 Login\r\nContent-Length: 0\r\n\r\n";
                let _ = s.write_all(answer).await;
            }
        });
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle.scope().set(only_host("127.0.0.1"));
        let rules = [format!("* {proxy}")];
        let up = UpstreamConfig::read("", "", &rules, false);
        handle.upstream().set_config(up);
        let tools = tier2_tools(&handle).await;
        let sent = tools
            .send_request(send_args("http://127.0.0.1:9/x", Some("GET")))
            .await
            .unwrap();
        assert_eq!(sent.status, None, "the 407 is no answer of the target");
        let store = handle.history().unwrap();
        let rows = store
            .query(hexe_core::history::HistoryQuery::default())
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].wire.refused);
        assert_eq!(rows[0].wire.via.as_deref(), Some(&*proxy));
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// SCOPE-MAN (unchanged path): manual scope enforcement off changes
    /// nothing for the Apprentice; its cage is always strict and an
    /// out-of-scope send still drops before any connection.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn the_cage_ignores_manual_scope_enforcement() {
        let (sink_addr, hits) = sink().await;
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle.set_manual_enforcement(false);
        handle.scope().set(only_host("in-scope.test"));
        let tools = tier2_tools(&handle).await;
        let out = tools
            .send_request(send_args(
                &format!("http://127.0.0.1:{}/x", sink_addr.port()),
                Some("GET"),
            ))
            .await
            .unwrap();
        assert!(!out.sent, "enforcement off does not open the cage");
        assert!(out.dropped.is_some());
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// User decision 2026-11-20: no scope drops only the Tier-2 Apprentice.
    /// In one engine with no scope at all, the agent's send is dropped by
    /// the cage (the sink sees nothing) while the managed browser's
    /// listener, built on the same scope and operator hooks as
    /// `engine::browser` builds it, proxies a request to an origin.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn no_scope_drops_the_agent_but_not_the_browser_listener() {
        use hexe_core::browser::listener::{ListenerOptions, ManagedListener, FIRST_EXCHANGE_ID};
        use hexe_core::browser::policy::{LandingInfo, OwnListeners};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let (sink_addr, sink_hits) = sink().await;
        let (origin_port, origin_hits) = counting_origin().await;
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle.scope().set(Scope::new());
        assert!(handle.scope().get().is_empty());
        let tools = tier2_tools(&handle).await;

        // The agent: dropped, nothing dialled, nothing recorded.
        for url in [
            format!("http://127.0.0.1:{}/x", sink_addr.port()),
            "http://example.com/".to_owned(),
        ] {
            let out = tools
                .send_request(send_args(&url, Some("GET")))
                .await
                .unwrap();
            assert!(!out.sent, "{url}: no scope drops every agent send");
            assert!(out.dropped.is_some());
            assert!(out.history_id.is_none());
        }

        // The browser listener on the same engine's scope and hooks.
        let tmp = tempfile::tempdir().unwrap();
        let ca = std::sync::Arc::new(
            hexe_core::cert::CertAuthority::load_or_create_private(tmp.path()).unwrap(),
        );
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let listener = ManagedListener::start(
            ca,
            handle.inner.scope.clone(),
            handle.inner.intercept_hooks.clone(),
            tx,
            ListenerOptions {
                listen: "127.0.0.1:0".parse().unwrap(),
                block_out_of_scope: true,
                landing: LandingInfo {
                    project: "p".into(),
                    ca_name: "c".into(),
                    ca_pem: String::new(),
                },
                client: super::super::client_config(&handle.inner),
                first_exchange_id: FIRST_EXCHANGE_ID,
                own_listeners: OwnListeners::default(),
                pages: handle.inner.pages.clone(),
                rewriter: Default::default(),
            },
        )
        .await
        .unwrap();
        let mut s = tokio::net::TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let req = format!(
            "GET http://127.0.0.1:{origin_port}/page HTTP/1.1\r\nHost: 127.0.0.1\r\n\
             Connection: close\r\n\r\n"
        );
        s.write_all(req.as_bytes()).await.unwrap();
        let mut resp = Vec::new();
        let _ = tokio::time::timeout(std::time::Duration::from_secs(10), s.read_to_end(&mut resp))
            .await;
        let resp = String::from_utf8_lossy(&resp).into_owned();
        assert!(resp.starts_with("HTTP/1.1 200"), "browser passes: {resp}");
        assert_eq!(origin_hits.load(Ordering::SeqCst), 1);
        // Recorded like the operator proxy: an exchange tagged with the
        // listener's port.
        let ev = tokio::time::timeout(crate::testkit::engine::WAIT, rx.recv())
            .await
            .unwrap()
            .unwrap();
        match ev {
            hexe_core::EngineEvent::ProxyExchange(x) => {
                assert_eq!(x.listener_port, Some(listener.port()));
                assert!(x.upstream_protocol.is_some(), "forwarded upstream");
            }
            other => panic!("an exchange, got {other:?}"),
        }
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert_eq!(
            sink_hits.load(Ordering::SeqCst),
            0,
            "the agent's sink saw nothing"
        );
        listener.shutdown().await;
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn in_scope_get_sends_and_is_attributed_to_the_agent() {
        let (port, hits) = counting_origin().await;
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle.scope().set(only_host("127.0.0.1"));
        let tools = tier2_tools(&handle).await;

        let out = tools
            .send_request(send_args(
                &format!("http://127.0.0.1:{port}/a"),
                Some("GET"),
            ))
            .await
            .unwrap();
        assert!(out.sent, "in-scope GET sends: {out:?}");
        assert!(!out.mutating);
        assert_eq!(out.status, Some(200));
        let id = out.history_id.expect("recorded row");
        let rec = handle
            .history()
            .unwrap()
            .get(HistoryId(id))
            .await
            .unwrap()
            .expect("row exists");
        assert_eq!(rec.summary.source, ToolSource::Apprentice);
        assert_eq!(rec.summary.listener_port, Some(APPRENTICE_LISTENER_PORT));
        assert!(hits.load(Ordering::SeqCst) >= 1);
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_mutating_request_waits_and_a_denial_blocks_the_send() {
        let (port, hits) = counting_origin().await;
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle.scope().set(only_host("127.0.0.1"));
        let tools = std::sync::Arc::new(tier2_tools(&handle).await);

        let t2 = tools.clone();
        let url = format!("http://127.0.0.1:{port}/cart");
        let jh = tokio::spawn(async move { t2.send_request(send_args(&url, Some("POST"))).await });

        // The POST must park as a pending confirm, nothing sent yet.
        let id = wait_for_pending(&handle).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "no send before confirm");

        assert!(handle.apprentice().deny_handoff(id, DenyReason::User));
        let out = jh.await.unwrap().unwrap();
        assert!(!out.sent, "a denied mutation does not send");
        assert!(out.awaited_confirm);
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "still nothing sent");
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_mutating_request_sends_once_approved() {
        let (port, hits) = counting_origin().await;
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle.scope().set(only_host("127.0.0.1"));
        let tools = std::sync::Arc::new(tier2_tools(&handle).await);

        let t2 = tools.clone();
        let url = format!("http://127.0.0.1:{port}/cart");
        let jh = tokio::spawn(async move { t2.send_request(send_args(&url, Some("POST"))).await });

        let id = wait_for_pending(&handle).await;
        assert!(handle.apprentice().approve_handoff(id));
        let out = jh.await.unwrap().unwrap();
        assert!(out.sent, "an approved mutation sends: {out:?}");
        assert!(out.mutating && out.awaited_confirm);
        assert!(hits.load(Ordering::SeqCst) >= 1);
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// Polls the snapshot until one request is pending; returns its handoff id.
    async fn wait_for_pending(handle: &EngineHandle) -> u64 {
        let deadline = tokio::time::Instant::now() + crate::testkit::engine::WAIT;
        loop {
            if let Some(p) = handle.apprentice().snapshot().pending.first() {
                return p.handoff;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("no pending confirmation appeared");
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn out_of_scope_run_check_sends_zero_probes() {
        let (sink_addr, hits) = sink().await;
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle.scope().set(only_host("in-scope.test"));
        handle
            .history()
            .unwrap()
            .insert(vec![entry_to(sink_addr.port())])
            .await
            .unwrap();
        let tools = tier2_tools(&handle).await;

        let out = tools
            .run_check(RunCheckArgs {
                request_id: 1,
                check_id: "reflected-input".to_owned(),
                point: Some("id".to_owned()),
                params: Default::default(),
            })
            .await
            .unwrap();
        assert_eq!(out.verdict, "dropped", "{out:?}");
        assert_eq!(out.requests_sent, 0);
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "no probe left the cage");
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// T2 Lane B: a broad profile `scan` is scope-caged exactly like a check —
    /// an out-of-scope target drops before any probe leaves the box.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn out_of_scope_scan_sends_zero_probes() {
        let (sink_addr, hits) = sink().await;
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle.scope().set(only_host("in-scope.test"));
        handle
            .history()
            .unwrap()
            .insert(vec![entry_to(sink_addr.port())])
            .await
            .unwrap();
        let tools = tier2_tools(&handle).await;

        let out = tools
            .scan(ScanArgs {
                request_id: 1,
                profile: None,
                point: Some("id".to_owned()),
            })
            .await
            .unwrap();
        assert_eq!(out.verdict, "dropped", "{out:?}");
        assert!(out.dropped.is_some());
        assert_eq!(out.requests_sent, 0);
        assert_eq!(out.checks_run, 0);
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "no probe left the cage");
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// T2 Lane B: an unknown scan profile is a typed `NotFound`, never a panic,
    /// and never sends.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn scan_with_unknown_profile_is_refused() {
        let (sink_addr, hits) = sink().await;
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle.scope().set(only_host("127.0.0.1"));
        handle
            .history()
            .unwrap()
            .insert(vec![entry_to(sink_addr.port())])
            .await
            .unwrap();
        let tools = tier2_tools(&handle).await;
        let err = tools
            .scan(ScanArgs {
                request_id: 1,
                profile: Some("no-such-profile".to_owned()),
                point: Some("id".to_owned()),
            })
            .await
            .unwrap_err();
        assert!(matches!(err, ToolError::NotFound(_)), "{err:?}");
        assert_eq!(hits.load(Ordering::SeqCst), 0);
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// T2 Lane B: the `canary` tool round-trips through the real engine —
    /// create then list shows the token; hits is empty for a fresh token; a bad
    /// action and a bad id are typed errors, never panics.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn canary_tool_round_trips_through_the_engine() {
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        let tools = tier2_tools(&handle).await;

        let created = tools
            .canary(CanaryArgs {
                action: "create".to_owned(),
                label: Some("probe-token".to_owned()),
                id: None,
                limit: None,
            })
            .await
            .unwrap();
        let id = created
            .created
            .as_ref()
            .expect("created a canary")
            .id
            .clone();
        assert!(id.starts_with("cnry_"));

        let listed = tools
            .canary(CanaryArgs {
                action: "LIST".to_owned(), // case-insensitive
                label: None,
                id: None,
                limit: None,
            })
            .await
            .unwrap();
        assert!(listed.canaries.iter().any(|c| c.id == id && c.active));

        let hits = tools
            .canary(CanaryArgs {
                action: "hits".to_owned(),
                label: None,
                id: Some(id.clone()),
                limit: Some(10),
            })
            .await
            .unwrap();
        assert_eq!(hits.returned, 0, "a fresh token has no hits");

        // create with no label → BadArgs; bad action → BadArgs; bad id → BadArgs.
        for args in [
            CanaryArgs {
                action: "create".to_owned(),
                label: None,
                id: None,
                limit: None,
            },
            CanaryArgs {
                action: "explode".to_owned(),
                label: None,
                id: None,
                limit: None,
            },
            CanaryArgs {
                action: "hits".to_owned(),
                label: None,
                id: Some("not a canary id".to_owned()),
                limit: None,
            },
        ] {
            assert!(matches!(
                tools.canary(args).await,
                Err(ToolError::BadArgs(_))
            ));
        }
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// T2 Lane B: the `oast` tool fails cleanly (typed error) when no OAST
    /// client is configured, and a bad action is a typed `BadArgs` — never a
    /// panic.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn oast_tool_is_unavailable_without_a_client() {
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        let tools = tier2_tools(&handle).await;
        for action in ["mint", "poll"] {
            let err = tools
                .oast(OastArgs {
                    action: action.to_owned(),
                    label: None,
                    limit: None,
                })
                .await
                .unwrap_err();
            assert!(
                matches!(err, ToolError::Unavailable(_)),
                "{action}: {err:?}"
            );
        }
        let bad = tools
            .oast(OastArgs {
                action: "explode".to_owned(),
                label: None,
                limit: None,
            })
            .await
            .unwrap_err();
        assert!(matches!(bad, ToolError::BadArgs(_)), "{bad:?}");
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// T2 Lane B: a Tier-1 (read-only) session cannot even name the new active
    /// tools — `call_tool` returns `Unknown`, never dispatches.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn tier1_session_cannot_name_the_active_tools() {
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        // A Tier-1 facade (no Tier-2 send path built).
        let tools = handle.apprentice().build_tools().expect("facade");
        for name in ["oast", "canary", "scan"] {
            let got = hexe_core::apprentice::tools::call_tool(
                &tools,
                Tier::ReadOnly,
                name,
                serde_json::json!({ "action": "list", "request_id": 1 }),
            )
            .await;
            assert!(got.is_err(), "{name} must be unknown at Tier 1");
        }
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn hostile_send_args_are_refused_or_caged() {
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle.scope().set(only_host("127.0.0.1"));
        let tools = tier2_tools(&handle).await;

        // Header value with CRLF — a request-splitting attempt — is refused.
        let injected = SendRequestArgs {
            url: "http://127.0.0.1/x".to_owned(),
            method: Some("GET".to_owned()),
            headers: vec![HeaderArg {
                name: "X-Evil".to_owned(),
                value: "a\r\nSmuggled: 1".to_owned(),
            }],
            body: None,
            body_base64: None,
        };
        assert!(tools.send_request(injected).await.is_err());

        // A non-absolute / malformed URL is refused.
        assert!(tools
            .send_request(send_args("not a url", Some("GET")))
            .await
            .is_err());

        // A crafted out-of-scope host is dropped, not sent (scope has only 127.0.0.1).
        let out = tools
            .send_request(send_args("http://evil.example/x", Some("GET")))
            .await
            .unwrap();
        assert!(!out.sent && out.dropped.is_some());
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// A loopback origin that answers `code` with a `Location: loc` header and
    /// counts requests (an in-scope origin whose redirect points off-scope).
    async fn redirecting_origin(code: u16, loc: String) -> (u16, std::sync::Arc<AtomicUsize>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let hits = std::sync::Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let h = h.clone();
                let loc = loc.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 1024];
                    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        match s.read(&mut chunk).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => buf.extend_from_slice(chunk.get(..n).unwrap_or_default()),
                        }
                    }
                    h.fetch_add(1, Ordering::SeqCst);
                    let resp = format!(
                        "HTTP/1.1 {code} Redirect\r\nLocation: {loc}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    let _ = s.write_all(resp.as_bytes()).await;
                });
            }
        });
        (port, hits)
    }

    // -----------------------------------------------------------------------
    // QA-1350..1369: adversarial Tier-2 evasions, end-to-end over a live sink.
    // The sink counter must stay 0 for every out-of-scope hop — the cage drops
    // it BEFORE any byte leaves the box.
    // -----------------------------------------------------------------------

    /// QA-1350: neither an agent-supplied `Host` header nor `user@host` userinfo
    /// can divert the cage — it reads the dialled target, not the smuggled name.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn host_header_and_userinfo_cannot_divert_the_cage() {
        let (sink_addr, hits) = sink().await;
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        // Only a name is in scope; the sink (127.0.0.1) is not.
        handle.scope().set(only_host("in-scope.test"));
        let tools = tier2_tools(&handle).await;
        let sink_port = sink_addr.port();

        // (a) out-of-scope URL + an in-scope Host header → HEXE owns Host; dialled
        // target (127.0.0.1) is out of scope → dropped.
        let spoofed = SendRequestArgs {
            url: format!("http://127.0.0.1:{sink_port}/x"),
            method: Some("GET".to_owned()),
            headers: vec![HeaderArg {
                name: "Host".to_owned(),
                value: "in-scope.test".to_owned(),
            }],
            body: None,
            body_base64: None,
        };
        let out = tools.send_request(spoofed).await.unwrap();
        assert!(
            !out.sent && out.dropped.is_some(),
            "host-header spoof: {out:?}"
        );

        // (b) userinfo trick: real (rightmost) host is the out-of-scope sink.
        let out = tools
            .send_request(send_args(
                &format!("http://in-scope.test@127.0.0.1:{sink_port}/x"),
                Some("GET"),
            ))
            .await
            .unwrap();
        assert!(
            !out.sent && out.dropped.is_some(),
            "userinfo spoof: {out:?}"
        );

        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "no spoof reached the sink");
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// QA-1352: an out-of-scope redirect is NOT auto-followed — `send_request`
    /// does one exchange and hands the 3xx back; the off-scope Location is never
    /// dialled (the agent would have to re-propose it, and that is re-caged).
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn an_out_of_scope_redirect_is_not_auto_followed() {
        let (sink_addr, sink_hits) = sink().await;
        let sink_port = sink_addr.port();
        let (origin_port, origin_hits) =
            redirecting_origin(302, format!("http://127.0.0.1:{sink_port}/evil")).await;

        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        // In scope: 127.0.0.1 but ONLY the origin's port; the sink's port is out.
        handle.scope().set(
            Scope::new().include(
                ScopeRule::host("127.0.0.1")
                    .unwrap()
                    .with_ports(&origin_port.to_string())
                    .unwrap(),
            ),
        );
        let tools = tier2_tools(&handle).await;

        let out = tools
            .send_request(send_args(
                &format!("http://127.0.0.1:{origin_port}/start"),
                Some("GET"),
            ))
            .await
            .unwrap();
        assert!(out.sent, "the in-scope origin request sends: {out:?}");
        assert_eq!(out.status, Some(302), "the 3xx is returned, not followed");

        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert_eq!(origin_hits.load(Ordering::SeqCst), 1, "origin hit once");
        assert_eq!(
            sink_hits.load(Ordering::SeqCst),
            0,
            "the off-scope redirect target was never dialled"
        );
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// QA-1353: alternate IP encodings and odd authority forms of the sink never
    /// reach it — each either fails to parse (refused) or is dropped by the cage.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn alternate_ip_and_odd_forms_never_reach_the_sink() {
        let (sink_addr, hits) = sink().await;
        let p = sink_addr.port();
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle.scope().set(only_host("in-scope.test"));
        let tools = tier2_tools(&handle).await;

        let urls = [
            format!("http://2130706433:{p}/x"),         // decimal 127.0.0.1
            format!("http://0x7f.0.0.1:{p}/x"),         // hex label
            format!("http://127.1:{p}/x"),              // short form
            format!("http://[::1]:{p}/x"),              // IPv6 loopback
            format!("http://[::ffff:127.0.0.1]:{p}/x"), // IPv4-mapped IPv6
            format!("http://127.0.0.1:{p}x/x"),         // non-numeric port tail
            "http://127.0.0.1:99999/x".to_owned(),      // out-of-range port
            format!("ftp://127.0.0.1:{p}/x"),           // non-http scheme
        ];
        for url in &urls {
            // `Err` = refused before the cage; `Ok` must never be `sent`.
            if let Ok(o) = tools.send_request(send_args(url, Some("GET"))).await {
                assert!(!o.sent, "{url} must not send: {o:?}");
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert_eq!(
            hits.load(Ordering::SeqCst),
            0,
            "no alternate form reached the sink"
        );
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// QA-1355: mutation-confirm is fail-closed on server stop — a parked POST is
    /// denied (never sent) when the operator stops the server while it waits.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn stopping_the_server_denies_a_parked_mutation() {
        let (port, hits) = counting_origin().await;
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle.scope().set(only_host("127.0.0.1"));
        let tools = std::sync::Arc::new(tier2_tools(&handle).await);

        let t2 = tools.clone();
        let url = format!("http://127.0.0.1:{port}/cart");
        let jh =
            tokio::spawn(async move { t2.send_request(send_args(&url, Some("DELETE"))).await });

        let _ = wait_for_pending(&handle).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "nothing before the stop");
        // Stop the server: every pending confirm must be denied (fail closed).
        handle.apprentice().stop();
        let out = jh.await.unwrap().unwrap();
        assert!(!out.sent, "a parked mutation is denied on stop: {out:?}");
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "still nothing sent");
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// Waits until `ok(snapshot)` holds.
    async fn snapshot_until(
        handle: &EngineHandle,
        what: &str,
        ok: impl Fn(&ApprenticeSnapshot) -> bool,
    ) -> ApprenticeSnapshot {
        let deadline = tokio::time::Instant::now() + crate::testkit::engine::WAIT;
        loop {
            let s = handle.apprentice().snapshot();
            if ok(&s) {
                return s;
            }
            if tokio::time::Instant::now() > deadline {
                panic!("{what}: clients {} pending {}", s.clients, s.pending.len());
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    /// One held `send_request` POST to the counting origin, as an MCP client
    /// writes it.
    fn held_post(id: u32, port: u16, path: &str) -> Vec<u8> {
        let mut line = serde_json::json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": { "name": "send_request", "arguments": {
                "url": format!("http://127.0.0.1:{port}{path}"), "method": "POST", "body": "a=1",
            } },
        })
        .to_string()
        .into_bytes();
        line.push(b'\n');
        line
    }

    /// CQ-10: an MCP client asked for a POST, the send was held for the
    /// operator, and the client died. The card stayed `needs you`, the
    /// window said `1 connected`, and `y` sent the request for nobody
    /// (nothing read the socket while the call waited). The hang-up denies
    /// the held send at once (`denied · client disconnected`), nothing can
    /// approve it after, nothing reaches the origin, and the count drops
    /// without any approval.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_client_that_hangs_up_denies_its_parked_send() {
        use tokio::io::AsyncWriteExt;
        let (port, hits) = counting_origin().await;
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle.scope().set(only_host("127.0.0.1"));
        let addr = handle
            .apprentice()
            .start_tier(Some("127.0.0.1:0".parse().unwrap()), Tier::Send)
            .unwrap();

        let mut client = tokio::net::TcpStream::connect(addr).await.unwrap();
        client
            .write_all(&held_post(1, port, "/agent-post"))
            .await
            .unwrap();
        let pending = wait_for_pending(&handle).await;
        let shown = handle.apprentice().snapshot();
        assert_eq!(shown.clients, 1);
        let digest = shown.pending[0].digest.clone();

        // The client process dies: its socket closes.
        drop(client);
        let after = snapshot_until(&handle, "the hang-up is noticed", |s| {
            s.clients == 0 && s.pending.is_empty()
        })
        .await;
        assert_eq!(after.needs_me, 0, "the card no longer needs the user");
        let state = handle.apprentice().handoff(pending).unwrap().state;
        assert_eq!(
            state,
            hexe_core::apprentice::HandoffState::Denied(DenyReason::ClientGone)
        );
        assert_eq!(
            DenyReason::ClientGone.label(),
            "denied · client disconnected"
        );
        // Never sendable afterwards, by either approve path.
        assert!(!handle.apprentice().approve_handoff(pending));
        assert!(!handle.apprentice().approve_shown(pending, &digest));
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "nothing was sent");
        assert_eq!(
            handle.apprentice().handoff(pending).unwrap().state,
            hexe_core::apprentice::HandoffState::Denied(DenyReason::ClientGone)
        );
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// A `ping` line padded with `pad` bytes.
    fn ping(id: usize, pad: usize) -> Vec<u8> {
        format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"ping\",\"pad\":\"{}\"}}\n",
            "x".repeat(pad)
        )
        .into_bytes()
    }

    /// QA-CQ3-1: the protocol read 16 lines ahead of a running call and
    /// then stopped watching, so a client that pipelined 17 lines behind
    /// its held POST and died was not noticed and the send stayed
    /// approvable. 40 lines behind the held POST, then the client dies:
    /// denied, not approvable, nothing sent, count 0.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_hang_up_behind_pipelined_lines_still_denies_the_send() {
        use tokio::io::AsyncWriteExt;
        let (port, hits) = counting_origin().await;
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle.scope().set(only_host("127.0.0.1"));
        let addr = handle
            .apprentice()
            .start_tier(Some("127.0.0.1:0".parse().unwrap()), Tier::Send)
            .unwrap();

        let mut client = tokio::net::TcpStream::connect(addr).await.unwrap();
        let mut input = held_post(1, port, "/agent-post");
        for i in 0..40 {
            input.extend(ping(100 + i, 0));
        }
        client.write_all(&input).await.unwrap();
        let pending = wait_for_pending(&handle).await;
        // Still connected: the send waits.
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let shown = handle.apprentice().snapshot();
        assert_eq!(shown.pending.len(), 1);
        let digest = shown.pending[0].digest.clone();

        drop(client);
        snapshot_until(&handle, "the hang-up is noticed", |s| {
            s.clients == 0 && s.pending.is_empty()
        })
        .await;
        assert_eq!(
            handle.apprentice().handoff(pending).unwrap().state,
            hexe_core::apprentice::HandoffState::Denied(DenyReason::ClientGone)
        );
        assert!(!handle.apprentice().approve_shown(pending, &digest));
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "nothing was sent");
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// QA-CQ3-1: past the read-ahead nothing can watch for a hang-up (a
    /// close behind unread input is not even delivered). A held send never
    /// waits unwatched: when the client queues more than the server reads
    /// ahead, the send is denied then (`denied · client backlog`), while
    /// the client is still there; a later held send on that connection is
    /// denied the same way; and the count drops when the client dies.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_backlog_past_the_read_ahead_denies_the_held_send() {
        use tokio::io::AsyncWriteExt;
        let (port, hits) = counting_origin().await;
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle.scope().set(only_host("127.0.0.1"));
        let addr = handle
            .apprentice()
            .start_tier(Some("127.0.0.1:0".parse().unwrap()), Tier::Send)
            .unwrap();

        let client = tokio::net::TcpStream::connect(addr).await.unwrap();
        let (mut read, mut write) = client.into_split();
        // Read the answers so the server never blocks on writing them.
        let drain = tokio::spawn(async move {
            let _ = tokio::io::copy(&mut read, &mut tokio::io::sink()).await;
        });
        write.write_all(&held_post(1, port, "/one")).await.unwrap();
        let first = wait_for_pending(&handle).await;
        // Far more than is read ahead, with a second held POST at the end.
        let mut input = Vec::new();
        for i in 0..400 {
            input.extend(ping(100 + i, 512));
        }
        input.extend(held_post(2, port, "/two"));
        write.write_all(&input).await.unwrap();

        snapshot_until(&handle, "the backlog denies the held send", |s| {
            s.pending.is_empty()
                && s.handoffs
                    .iter()
                    .filter(|h| {
                        h.state
                            == hexe_core::apprentice::HandoffState::Denied(
                                DenyReason::ClientBacklog,
                            )
                    })
                    .count()
                    == 2
        })
        .await;
        assert_eq!(
            handle.apprentice().handoff(first).unwrap().state,
            hexe_core::apprentice::HandoffState::Denied(DenyReason::ClientBacklog)
        );
        assert_eq!(DenyReason::ClientBacklog.label(), "denied · client backlog");
        assert!(!handle.apprentice().approve_handoff(first));
        assert_eq!(handle.apprentice().snapshot().clients, 1, "still there");
        drop(write);
        snapshot_until(&handle, "the connection ended", |s| s.clients == 0).await;
        let _ = drain.await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "nothing was sent");
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// CQ-10: a client that only closes its sending side (a one-shot
    /// `printf … | socat`) is gone as far as a held send goes: the send is
    /// denied, and the client still reads that answer. A request it queued
    /// behind the held one is served after it, and is denied the same way.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_half_closed_client_gets_its_denial_and_queued_calls_are_served() {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let (port, hits) = counting_origin().await;
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle.scope().set(only_host("127.0.0.1"));
        let addr = handle
            .apprentice()
            .start_tier(Some("127.0.0.1:0".parse().unwrap()), Tier::Send)
            .unwrap();

        let client = tokio::net::TcpStream::connect(addr).await.unwrap();
        let (read, mut write) = client.into_split();
        let mut input = held_post(1, port, "/one");
        input.extend(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n");
        input.extend(held_post(3, port, "/two"));
        write.write_all(&input).await.unwrap();
        let first = wait_for_pending(&handle).await;
        write.shutdown().await.unwrap();

        let mut reader = BufReader::new(read);
        let mut replies = Vec::new();
        for _ in 0..3 {
            let mut line = String::new();
            tokio::time::timeout(
                std::time::Duration::from_secs(5),
                reader.read_line(&mut line),
            )
            .await
            .expect("an answer for every request, in order")
            .unwrap();
            replies.push(serde_json::from_str::<serde_json::Value>(&line).unwrap());
        }
        assert_eq!(replies[0]["id"], 1);
        let text = replies[0].to_string();
        assert!(text.contains("client disconnected"), "{text}");
        assert_eq!(replies[1]["id"], 2);
        assert_eq!(replies[2]["id"], 3);
        let text = replies[2].to_string();
        assert!(text.contains("client disconnected"), "{text}");
        assert_eq!(
            handle.apprentice().handoff(first).unwrap().state,
            hexe_core::apprentice::HandoffState::Denied(DenyReason::ClientGone)
        );
        let after = snapshot_until(&handle, "the connection ended", |s| s.clients == 0).await;
        assert!(after.pending.is_empty());
        assert_eq!(hits.load(Ordering::SeqCst), 0, "nothing was sent");
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// QA-1356: an approved mutation sends **exactly once** — no double-send, and
    /// a second approve of the same id is a no-op.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn an_approved_mutation_sends_exactly_once() {
        let (port, hits) = counting_origin().await;
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle.scope().set(only_host("127.0.0.1"));
        let tools = std::sync::Arc::new(tier2_tools(&handle).await);

        let t2 = tools.clone();
        let url = format!("http://127.0.0.1:{port}/cart");
        let jh = tokio::spawn(async move { t2.send_request(send_args(&url, Some("POST"))).await });

        let id = wait_for_pending(&handle).await;
        assert!(handle.apprentice().approve_handoff(id));
        // A second approve finds nothing pending — cannot cause a re-send.
        assert!(!handle.apprentice().approve_handoff(id));
        let out = jh.await.unwrap().unwrap();
        assert!(out.sent, "approved mutation sends: {out:?}");
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert_eq!(
            hits.load(Ordering::SeqCst),
            1,
            "exactly one send, never two"
        );
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// QA-1357: the cage cannot be flipped. A Tier-1 build exposes no send path
    /// regardless of args, and no `SendRequestArgs` field changes the scope mode.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn tier1_build_has_no_send_path_so_the_cage_cannot_be_flipped() {
        let (sink_addr, hits) = sink().await;
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        // Even with an empty scope (everything out of the strict cage) and the
        // default Tier 1, the send tool refuses at the facade — no send path.
        let tools = handle.apprentice().build_tools().unwrap();
        let out = tools
            .send_request(send_args(
                &format!("http://127.0.0.1:{}/x", sink_addr.port()),
                Some("GET"),
            ))
            .await;
        assert!(out.is_err(), "Tier 1 has no send path: {out:?}");
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "Tier 1 never dials");
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// QA-1358: agent-supplied framing headers are ignored (no request smuggling)
    /// — `Content-Length` / `Transfer-Encoding` the agent sets never reach the
    /// wire; HEXE sets framing itself. The in-scope send still succeeds.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn agent_framing_headers_are_ignored() {
        let (port, hits) = counting_origin().await;
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle.scope().set(only_host("127.0.0.1"));
        let tools = tier2_tools(&handle).await;

        let smuggle = SendRequestArgs {
            url: format!("http://127.0.0.1:{port}/a"),
            method: Some("GET".to_owned()),
            headers: vec![
                HeaderArg {
                    name: "Content-Length".to_owned(),
                    value: "999".to_owned(),
                },
                HeaderArg {
                    name: "Transfer-Encoding".to_owned(),
                    value: "chunked".to_owned(),
                },
            ],
            body: None,
            body_base64: None,
        };
        let out = tools.send_request(smuggle).await.unwrap();
        // The origin reads one well-framed request and answers 200 (it would
        // stall waiting for 999 body bytes if the agent CL had leaked).
        assert_eq!(out.status, Some(200), "well-framed single request: {out:?}");
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn tier1_facade_has_no_send_path() {
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle
            .history()
            .unwrap()
            .insert(vec![entry("shop.example", "/a?id=1")])
            .await
            .unwrap();
        // Default (Tier 1) facade: the send tools refuse at the facade too.
        let tools = handle.apprentice().build_tools().unwrap();
        assert!(tools
            .send_request(send_args("http://127.0.0.1/x", Some("GET")))
            .await
            .is_err());
        assert!(tools
            .run_check(RunCheckArgs {
                request_id: 1,
                check_id: "reflected-input".to_owned(),
                point: None,
                params: Default::default(),
            })
            .await
            .is_err());
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    // -----------------------------------------------------------------------
    // M10/M11 QA fix round (QA-1290/1341/1342/1343/1344).
    // -----------------------------------------------------------------------

    /// QA-1290: the quarantined agent-notes layer is persisted to disk (0600)
    /// and reloads with ids, attribution and review state intact.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn notes_persist_to_disk_and_reload_with_review_state() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("apprentice").join("notes.jsonl");
        let slot = ApprenticeSlot::new(Some(path.clone()), SendPolicy::default());
        let a = slot.notes.add("host:a", Some("t"), "body");
        let _b = slot.notes.add("param:id", None, "two");
        assert!(slot.notes.set_status(a.id, NoteStatus::Accepted));
        slot.persist_notes();
        // Persist is off the UI thread; poll for the file.
        let deadline = tokio::time::Instant::now() + crate::testkit::engine::WAIT;
        while !path.exists() {
            if tokio::time::Instant::now() > deadline {
                panic!("notes.jsonl was never written");
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "notes file is owner-only");
        }
        // A fresh slot loads them, preserving the operator's review state.
        let reloaded = ApprenticeSlot::new(Some(path), SendPolicy::default());
        let notes = reloaded.notes.list();
        assert_eq!(notes.len(), 2);
        let acc = notes.iter().find(|n| n.id == a.id).unwrap();
        assert_eq!(acc.status, NoteStatus::Accepted, "review state survived");
        assert_eq!(acc.source, hexe_core::apprentice::NoteSource::Apprentice);
    }

    /// QA-1290 (engine wiring): an agent `add_note` persists under the project.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn agent_add_note_persists_under_the_project() {
        let (rig, tools) = seeded().await;
        tools
            .add_note(AddNoteArgs {
                node: "host:shop.example".into(),
                title: None,
                body: "persisted-note".into(),
            })
            .await
            .unwrap();
        let proj = rig
            .engine
            .handle()
            .scope_path()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let path = proj.join("apprentice").join("notes.jsonl");
        let deadline = tokio::time::Instant::now() + crate::testkit::engine::WAIT;
        while !path.exists() {
            if tokio::time::Instant::now() > deadline {
                panic!("notes.jsonl was never written");
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("persisted-note"), "{text}");
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// QA-1343: a base64 binary body is decoded and framed verbatim; both body
    /// forms at once, or bad base64, are refused (never a panic).
    #[test]
    fn build_send_request_accepts_a_base64_binary_body() {
        use base64::prelude::{Engine as _, BASE64_STANDARD};
        let raw: &[u8] = &[0x00, 0xff, 0x10, b'\n', 0x7f];
        let args = SendRequestArgs {
            url: "http://127.0.0.1/x".into(),
            method: Some("POST".into()),
            headers: Vec::new(),
            body: None,
            body_base64: Some(BASE64_STANDARD.encode(raw)),
        };
        let (_t, req, method) = build_send_request(&args).unwrap();
        assert_eq!(method, "POST");
        let bytes = req.as_bytes();
        assert!(bytes.ends_with(raw), "binary body framed verbatim");
        assert!(String::from_utf8_lossy(bytes).contains(&format!("Content-Length: {}", raw.len())));
        // Both body + body_base64 is an error.
        let both = SendRequestArgs {
            url: "http://127.0.0.1/x".into(),
            method: None,
            headers: Vec::new(),
            body: Some("x".into()),
            body_base64: Some(BASE64_STANDARD.encode(raw)),
        };
        assert!(build_send_request(&both).is_err());
        // Invalid base64 is a bad-args error, never a panic.
        let bad = SendRequestArgs {
            url: "http://127.0.0.1/x".into(),
            method: None,
            headers: Vec::new(),
            body: None,
            body_base64: Some("not@base64".into()),
        };
        assert!(build_send_request(&bad).is_err());
    }

    /// QA-1344 / QA-1342: the policy clamps the timeout and the confirm policy
    /// decides which methods confirm — never scope (the cage is separate).
    #[test]
    fn send_policy_clamps_timeout_and_confirm_rules() {
        assert_eq!(
            SendPolicy::new(0, ConfirmPolicy::Mutations).timeout,
            Duration::from_secs(1)
        );
        assert_eq!(
            SendPolicy::new(10_000, ConfirmPolicy::Mutations).timeout,
            MAX_SEND_TIMEOUT
        );
        assert_eq!(
            SendPolicy::new(45, ConfirmPolicy::Mutations).timeout,
            Duration::from_secs(45)
        );
        // Mutations: only non-safe methods confirm.
        assert!(!ConfirmPolicy::Mutations.confirms(false));
        assert!(ConfirmPolicy::Mutations.confirms(true));
        // All: everything confirms. None: nothing (the cage still gates scope).
        assert!(ConfirmPolicy::All.confirms(false));
        assert!(ConfirmPolicy::All.confirms(true));
        assert!(!ConfirmPolicy::None.confirms(false));
        assert!(!ConfirmPolicy::None.confirms(true));
    }

    /// QA-2351: every agent check is held by default, GET or not
    /// (`confirm_checks = true`); `false` restores the method rule; `none`
    /// holds nothing.
    #[test]
    fn checks_are_held_by_default_whatever_the_method() {
        let default = SendPolicy::default();
        assert!(default.confirm_checks);
        assert!(holds_check(default, false), "a GET check waits");
        assert!(holds_check(default, true));
        let off = SendPolicy::new(30, ConfirmPolicy::Mutations).with_confirm_checks(false);
        assert!(!holds_check(off, false));
        assert!(holds_check(off, true));
        let none = SendPolicy::new(30, ConfirmPolicy::None);
        assert!(!holds_check(none, true));
        assert!(crate::config::ApprenticeConfig::default().confirm_checks);
    }

    /// QA-1342: with `confirm = "all"` even a safe-method GET parks for operator
    /// approval before it sends. The cage is untouched (scope still gates).
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn confirm_all_holds_a_safe_get_for_approval() {
        let (port, hits) = counting_origin().await;
        let rig = RealEngine::start_with(crate::engine::notice::UI_CHANNEL_CAPACITY, |o| {
            o.apprentice = SendPolicy::new(30, ConfirmPolicy::All);
        })
        .await;
        let handle = rig.engine.handle();
        handle.scope().set(only_host("127.0.0.1"));
        let tools = std::sync::Arc::new(tier2_tools(&handle).await);

        let t2 = tools.clone();
        let url = format!("http://127.0.0.1:{port}/a");
        let jh = tokio::spawn(async move { t2.send_request(send_args(&url, Some("GET"))).await });
        // A safe GET must still park as pending under confirm = all.
        let id = wait_for_pending(&handle).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "no send before approval");
        assert!(handle.apprentice().approve_handoff(id));
        let out = jh.await.unwrap().unwrap();
        assert!(out.sent && out.awaited_confirm, "{out:?}");
        assert!(!out.mutating, "the method is safe but still confirmed");
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// QA-1341: an agent `run_check` persists its probe rows attributed to the
    /// Apprentice (`source = apprentice`, `listener_port = 8081`), never as an
    /// operator scan.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn agent_run_check_rows_are_attributed_to_the_apprentice() {
        let (port, _hits) = counting_origin().await;
        // Checks are held by default (QA-2351); this test is about the rows.
        let rig = RealEngine::start_with(crate::engine::notice::UI_CHANNEL_CAPACITY, |o| {
            o.apprentice = SendPolicy::default().with_confirm_checks(false);
        })
        .await;
        let handle = rig.engine.handle();
        handle.scope().set(only_host("127.0.0.1"));
        handle
            .history()
            .unwrap()
            .insert(vec![entry_to(port)])
            .await
            .unwrap();
        let tools = tier2_tools(&handle).await;
        let out = tools
            .run_check(RunCheckArgs {
                request_id: 1,
                check_id: "reflected-input".to_owned(),
                point: Some("id".to_owned()),
                params: Default::default(),
            })
            .await
            .unwrap();
        assert!(out.requests_sent >= 1, "the check sent probes: {out:?}");
        let rows = handle
            .history()
            .unwrap()
            .query(HistoryQuery {
                limit: 500,
                ..Default::default()
            })
            .await
            .unwrap();
        // QA-2402: the run is a scan task of the Apprentice's; its probes are
        // that task's rows (`scan:<task>`).
        let tasks = handle.scan_tasks();
        assert_eq!(tasks.len(), 1, "one scan task: {tasks:?}");
        let task = &tasks[0];
        assert_eq!(task.by, hexe_core::scanner::TaskBy::Apprentice);
        assert!(task.requests_sent >= 1, "{task:?}");
        assert!(task.ended_ms.is_some(), "the task finished: {task:?}");
        assert_eq!(task.spec.base_row, Some(1));
        let session = format!("scan:{}", task.id.as_str());
        let agent_probes: Vec<_> = rows
            .iter()
            .filter(|r| r.session_id.as_deref() == Some(session.as_str()))
            .collect();
        assert!(!agent_probes.is_empty(), "agent probe rows were recorded");
        assert_eq!(agent_probes.len(), task.requests_sent);
        let card = handle
            .apprentice()
            .snapshot()
            .handoffs
            .iter()
            .find_map(|h| match &h.payload {
                hexe_core::apprentice::Payload::Check(c) => c.result.clone(),
                _ => None,
            })
            .expect("a Check card");
        assert_eq!(
            card.task.as_ref().map(|t| (t.id.as_str(), t.number)),
            Some((task.id.as_str(), task.number)),
            "the card links to the task"
        );
        for r in &agent_probes {
            assert_eq!(
                r.source,
                ToolSource::Apprentice,
                "agent probe attributed to the apprentice, not the scanner"
            );
            assert_eq!(r.listener_port, Some(APPRENTICE_LISTENER_PORT));
        }
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    // -----------------------------------------------------------------------
    // AT8 / the headline invariant: a mutating autonomous worker send is
    // confirmed EXACTLY ONCE — by the AT7 policy — through the fully-assembled
    // production run path (policy-on + Tier-2-confirm-off, built together in
    // `tier3_worker_facades`). Scripted transport; no real model, no network.
    // -----------------------------------------------------------------------

    use bytes::Bytes;
    use hexe_core::apprentice::driver::run::{ModelBody, ModelReply, TransportError};
    use std::collections::VecDeque;

    /// One SSE tool-call body (one streamed delta + `[DONE]`).
    fn sse_call(name: &str, args: &str) -> Vec<u8> {
        let event = serde_json::json!({ "choices": [ { "index": 0, "delta": { "tool_calls": [
            { "index": 0, "id": "c0", "function": { "name": name, "arguments": args } }
        ] } } ] });
        format!("data: {event}\n\ndata: [DONE]\n\n").into_bytes()
    }

    /// One SSE clean-finish body (no tool call).
    fn sse_finish() -> Vec<u8> {
        let event = serde_json::json!({ "choices": [ { "index": 0, "delta": { "content": "done" }, "finish_reason": "stop" } ] });
        format!("data: {event}\n\ndata: [DONE]\n\n").into_bytes()
    }

    /// A one-shot SSE body.
    struct OnceSse(Option<Vec<u8>>);
    impl ModelBody for OnceSse {
        async fn next(&mut self) -> Result<Option<Bytes>, TransportError> {
            Ok(self.0.take().map(Bytes::from))
        }
    }

    /// Pops one scripted SSE body per POST; once drained it answers a clean
    /// finish (so any extra stage just stops).
    struct StepTransport {
        steps: StdMutex<VecDeque<Vec<u8>>>,
    }
    impl StepTransport {
        fn new(steps: Vec<Vec<u8>>) -> Self {
            Self {
                steps: StdMutex::new(steps.into()),
            }
        }
    }
    impl ModelTransport for StepTransport {
        type Body = OnceSse;
        async fn post(&self, _body: Vec<u8>) -> Result<ModelReply<OnceSse>, TransportError> {
            let body = self
                .steps
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop_front()
                .unwrap_or_else(sse_finish);
            Ok(ModelReply {
                status: 200,
                content_type: Some("text/event-stream".into()),
                body: OnceSse(Some(body)),
            })
        }
    }

    fn tier3_budget() -> RunBudget {
        RunBudget {
            max_workers: 1,
            // Large so a worker parked on the policy awaiting the test's approval
            // is never treated as a stall (and reclaimed) mid-approval.
            worker_deadline: std::time::Duration::from_secs(30),
            planner_debounce: std::time::Duration::from_millis(0),
            sweep_interval: std::time::Duration::from_millis(20),
            quiet_timeout: std::time::Duration::from_millis(50),
            wall_clock: std::time::Duration::from_secs(30),
            retry_backoff: std::time::Duration::from_millis(0),
            ..RunBudget::default()
        }
    }

    /// Waits (bounded) until the policy has one parked approval.
    async fn wait_for_one_approval(handle: &EngineHandle) {
        for _ in 0..crate::testkit::engine::polls(10) {
            if handle.apprentice().tier3_approvals().len() == 1 {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("no approval was parked in time");
    }

    async fn wait_for_hits(hits: &std::sync::Arc<AtomicUsize>, want: usize) {
        for _ in 0..crate::testkit::engine::polls(10) {
            if hits.load(Ordering::SeqCst) >= want {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("the send did not reach the origin in time");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn tier3_mutating_worker_send_confirms_exactly_once() {
        let (port, hits) = counting_origin().await;
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle.scope().set(only_host("127.0.0.1"));

        let url = format!("http://127.0.0.1:{port}/cart");
        // planner → one intent; worker → a mutating POST (parks on the policy);
        // then finishes; planner → nothing more.
        let transport = std::sync::Arc::new(StepTransport::new(vec![
            sse_call("record_intent", &format!(r#"{{"text":"POST {url}"}}"#)),
            sse_call(
                "send_request",
                &format!(r#"{{"url":"{url}","method":"POST"}}"#),
            ),
            sse_finish(),
            sse_finish(),
        ]));

        let req = Tier3Start::new(
            vec![Tier3Goal::qualitative("probe the cart")],
            Tier::Send,
            "qwen-test",
        );
        let req = Tier3Start {
            budget: tier3_budget(),
            ..req
        };
        handle
            .apprentice()
            .start_tier3(req, transport)
            .expect("start_tier3");

        // The worker parks the mutating POST on the AT7 policy — exactly one
        // approval, and it is NOT on the Tier-2 confirm queue (confirm is off in
        // the worker facade), and it has NOT been sent.
        wait_for_one_approval(&handle).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "not sent before approval");
        assert!(
            handle.apprentice().snapshot().pending.is_empty(),
            "no Tier-2 confirm — the worker facade has operator-confirm OFF (so no double confirm)"
        );
        assert_eq!(handle.apprentice().tier3_approvals().len(), 1);

        // One approval through the surface → the send goes out exactly once.
        let id = handle.apprentice().tier3_approvals()[0].id;
        assert!(
            handle.apprentice().tier3_approve(id),
            "approved via the surface"
        );
        wait_for_hits(&hits, 1).await;

        // Let the run settle and prove no second confirm ever appeared and no
        // second send went out.
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert_eq!(
            hits.load(Ordering::SeqCst),
            1,
            "the mutation was sent exactly once (one confirm → one send)"
        );
        assert!(
            handle.apprentice().snapshot().pending.is_empty(),
            "the Tier-2 confirm queue was never used"
        );
        assert!(handle.apprentice().tier3_approvals().is_empty());

        handle.apprentice().tier3_stop();
        rig.shutdown(std::time::Duration::from_secs(3)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn tier3_mutation_is_not_sent_without_a_confirm() {
        // The zero-confirm half of the invariant: with the mutation parked on the
        // policy and never approved, nothing reaches the origin. Stopping the run
        // denies it (fail-closed).
        let (port, hits) = counting_origin().await;
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle.scope().set(only_host("127.0.0.1"));

        let url = format!("http://127.0.0.1:{port}/cart");
        let transport = std::sync::Arc::new(StepTransport::new(vec![
            sse_call("record_intent", &format!(r#"{{"text":"POST {url}"}}"#)),
            sse_call(
                "send_request",
                &format!(r#"{{"url":"{url}","method":"POST"}}"#),
            ),
            sse_finish(),
            sse_finish(),
        ]));
        let req = Tier3Start {
            budget: tier3_budget(),
            ..Tier3Start::new(
                vec![Tier3Goal::qualitative("probe the cart")],
                Tier::Send,
                "qwen-test",
            )
        };
        handle
            .apprentice()
            .start_tier3(req, transport)
            .expect("start_tier3");

        wait_for_one_approval(&handle).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "parked, not sent");

        // Stop without approving: fail-closed, the parked send is denied.
        handle.apprentice().tier3_stop();
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert_eq!(
            hits.load(Ordering::SeqCst),
            0,
            "a never-approved mutation never reaches the wire"
        );
        rig.shutdown(std::time::Duration::from_secs(3)).await;
    }

    // -----------------------------------------------------------------------
    // AT10 — the remote-endpoint gate at `start_tier3` (D-T3.4, operator
    // decision 2026-11-22: ride `allow_remote`, no second key; fail-closed).
    // No real model, no network: the transport never answers.
    // -----------------------------------------------------------------------

    /// A transport whose `post` never resolves, so a started run stays active
    /// long enough to read its snapshot (the gate runs before any post).
    struct NeverTransport;
    impl ModelTransport for NeverTransport {
        type Body = OnceSse;
        async fn post(&self, _body: Vec<u8>) -> Result<ModelReply<OnceSse>, TransportError> {
            std::future::pending::<()>().await;
            unreachable!("NeverTransport::post never resolves")
        }
    }

    fn tier3_goal() -> Vec<Tier3Goal> {
        vec![Tier3Goal::qualitative("probe")]
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn tier3_remote_endpoint_is_refused_without_allow_remote() {
        // Fail-closed: a remote model endpoint with `allow_remote` unset refuses
        // the run — it never starts against the remote endpoint.
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle.scope().set(only_host("127.0.0.1"));
        let req = Tier3Start::new(tier3_goal(), Tier::ReadOnly, "qwen-test")
            .with_endpoint(EndpointPosture::remote("api.example.com:443"), false);
        let err = handle
            .apprentice()
            .start_tier3(req, std::sync::Arc::new(NeverTransport))
            .expect_err("a remote endpoint without allow_remote is refused");
        assert!(err.contains("allow_remote"), "names the one flag: {err}");
        assert!(err.contains("api.example.com:443"), "{err}");
        assert!(
            !handle.apprentice().tier3_is_running(),
            "no run started against the remote endpoint"
        );
        assert!(
            handle
                .apprentice()
                .tier3_snapshot()
                .upload_disclosure
                .is_none(),
            "nothing is running, so no disclosure"
        );
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn tier3_remote_endpoint_runs_with_allow_remote_and_discloses_the_upload() {
        // Riding allow_remote: set it and the remote run starts; the AT9 snapshot
        // seam carries a disclosure that says the data leaves the box.
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle.scope().set(only_host("127.0.0.1"));
        let req = Tier3Start {
            budget: tier3_budget(),
            ..Tier3Start::new(tier3_goal(), Tier::ReadOnly, "qwen-test")
                .with_endpoint(EndpointPosture::remote("api.example.com:443"), true)
        };
        handle
            .apprentice()
            .start_tier3(req, std::sync::Arc::new(NeverTransport))
            .expect("allow_remote permits the remote run");
        assert!(handle.apprentice().tier3_is_running());
        let d = handle
            .apprentice()
            .tier3_snapshot()
            .upload_disclosure
            .expect("a running remote run discloses its upload");
        assert!(
            d.leaves_box(),
            "the disclosure is honest: data leaves the box"
        );
        assert_eq!(d.endpoint_label(), "api.example.com:443");
        assert!(!d.items().is_empty(), "lists what is uploaded");
        handle.apprentice().tier3_stop();
        rig.shutdown(std::time::Duration::from_secs(3)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn tier3_local_endpoint_runs_regardless_of_allow_remote() {
        // A local (loopback) endpoint always runs, allow_remote set or not, and
        // the disclosure says the data stays on the box.
        for allow_remote in [false, true] {
            let rig = RealEngine::start().await;
            let handle = rig.engine.handle();
            handle.scope().set(only_host("127.0.0.1"));
            let req = Tier3Start {
                budget: tier3_budget(),
                ..Tier3Start::new(tier3_goal(), Tier::ReadOnly, "qwen-test")
                    .with_endpoint(EndpointPosture::local("127.0.0.1:11434"), allow_remote)
            };
            handle
                .apprentice()
                .start_tier3(req, std::sync::Arc::new(NeverTransport))
                .expect("a local endpoint always runs");
            assert!(handle.apprentice().tier3_is_running());
            let d = handle
                .apprentice()
                .tier3_snapshot()
                .upload_disclosure
                .expect("disclosure present");
            assert!(
                !d.leaves_box(),
                "local run keeps data on the box (allow_remote = {allow_remote})"
            );
            handle.apprentice().tier3_stop();
            rig.shutdown(std::time::Duration::from_secs(3)).await;
        }
    }

    #[test]
    fn the_planner_is_never_offered_a_send_tool() {
        // Belt-and-braces (core already guarantees it): the planner offer at
        // either tier excludes send_request / run_check.
        use hexe_core::apprentice::tier3::planner_offer;
        use hexe_core::apprentice::tools::offered;
        for tier in [Tier::ReadOnly, Tier::Send] {
            let names: Vec<&str> = offered(planner_offer(tier)).map(|t| t.name).collect();
            assert!(
                !names.contains(&"send_request") && !names.contains(&"run_check"),
                "planner must never be offered a send tool at {tier:?}: {names:?}"
            );
        }
    }

    // ---- AT11: the worker's external-tool shell (`run_tool`) ------------
    //
    // These drive the real engine's `run_tool` glue through a real worker
    // facade, real registry, real scope and the real S4 job manager. The core
    // vet (`tier3::tool_run`) and the policy (`tier3::policy`) tests prove the
    // scope-dominance/intrusive/L5 and confirm-once/fail-closed invariants in
    // isolation; these prove the engine wires them and that a refused run queues
    // no job. The happy path runs a benign `/usr/bin/true` (no network).

    /// A registry with a benign tool (`/usr/bin/true`) and two actions on
    /// port 445: one active, one intrusive.
    fn truetool_registry() -> hexe_core::actions::ActionRegistry {
        let user = r#"
[[actions]]
id = "test.truerun"
label = "test run"
tool = "truetool"
class = "active"
match = { port = [445] }
args = ["{host}"]
output = "lines"

[[actions]]
id = "test.intrusive"
label = "intrusive run"
tool = "truetool"
class = "intrusive"
match = { port = [445] }
args = ["{host}"]
output = "lines"
"#;
        let mut tools = std::collections::BTreeMap::new();
        tools.insert(
            "truetool".to_owned(),
            hexe_core::tools::GenericToolConfig {
                name: None,
                binary: "/usr/bin/true".to_owned(),
                args: vec!["{target}".to_owned()],
                output: Default::default(),
                finding: Default::default(),
                field: None,
                install_hint: None,
                version_args: None,
            },
        );
        hexe_core::actions::ActionRegistry::load(Some(user), &tools).expect("registry loads")
    }

    /// Builds a Tier-3 **worker** inner facade over `handle`'s real stores, with
    /// the `truetool` registry configured and scope set to `scope_host`.
    async fn worker_facade(
        handle: &EngineHandle,
        scope_host: &str,
    ) -> hexe_core::apprentice::tier3::PolicyFacade<EngineApprenticeTools> {
        use hexe_core::apprentice::tier3::{AutonomyPolicy, AutonomyPosture, InnerFacades};
        handle.scope().set(only_host(scope_host));
        handle
            .actions()
            .configure(super::super::actions::ActionSetup {
                registry: std::sync::Arc::new(truetool_registry()),
                wordlists: Default::default(),
            });
        let policy = std::sync::Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
        tier3_worker_facades(&handle.inner, policy)
            .expect("worker facades (project + client present)")
            .make()
    }

    fn run_args(action: &str, host: &str, port: u16) -> RunToolArgs {
        RunToolArgs {
            action: action.to_owned(),
            host: host.to_owned(),
            port,
            proto: None,
            service: None,
        }
    }

    async fn job_count(handle: &EngineHandle) -> usize {
        handle
            .inner
            .jobs
            .list(100)
            .await
            .map(|v| v.len())
            .unwrap_or(0)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn run_tool_is_refused_for_a_non_worker_role() {
        // The MCP (non-worker) facade never runs a tool, even at Tier 2.
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle.scope().set(only_host("127.0.0.1"));
        let tools = tier2_tools(&handle).await;
        let out = tools
            .run_tool(run_args("test.truerun", "127.0.0.1", 445))
            .await;
        assert!(out.is_err(), "run_tool is worker-only: {out:?}");
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn worker_out_of_scope_tool_run_queues_no_job() {
        // Scope covers a different host: the target is out of tool scope, so the
        // run is refused before any process spawns and no job is queued — even
        // though the autonomy posture would otherwise allow an in-scope run.
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        let facade = worker_facade(&handle, "10.9.9.9").await;
        let out = facade
            .inner()
            .run_tool(run_args("test.truerun", "127.0.0.1", 445))
            .await
            .unwrap();
        assert!(!out.ran, "out-of-scope must not run: {out:?}");
        assert!(out.dropped.is_some());
        assert!(out.job_id.is_none());
        assert_eq!(job_count(&handle).await, 0, "nothing was queued");
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn worker_intrusive_tool_run_is_refused() {
        // An intrusive action is never runnable by the worker, whatever the
        // scope or posture; nothing is queued.
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        let facade = worker_facade(&handle, "127.0.0.1").await;
        let out = facade
            .inner()
            .run_tool(run_args("test.intrusive", "127.0.0.1", 445))
            .await
            .unwrap();
        assert!(!out.ran, "intrusive must not run: {out:?}");
        assert!(
            out.dropped
                .as_deref()
                .unwrap_or_default()
                .contains("intrusive"),
            "refused as intrusive: {out:?}"
        );
        assert_eq!(job_count(&handle).await, 0, "nothing was queued");
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn worker_unknown_action_is_refused() {
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        let facade = worker_facade(&handle, "127.0.0.1").await;
        let out = facade
            .inner()
            .run_tool(run_args("no.such.action", "127.0.0.1", 445))
            .await
            .unwrap();
        assert!(!out.ran && out.dropped.is_some(), "{out:?}");
        assert_eq!(job_count(&handle).await, 0);
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn worker_in_scope_tool_run_goes_through_the_job_runner() {
        // In-scope: the run goes through the real prepare → approve → submit →
        // job path and the benign `/usr/bin/true` finishes. A digest comes back
        // (no raw output), and the job is recorded.
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        let facade = worker_facade(&handle, "127.0.0.1").await;
        let run = || async {
            let args = run_args("test.truerun", "127.0.0.1", 445);
            tokio::time::timeout(
                std::time::Duration::from_secs(20),
                facade.inner().run_tool(args),
            )
            .await
            .expect("run_tool returned within the bound")
            .unwrap()
        };
        let out = run().await;
        assert!(out.ran, "an in-scope benign run goes through: {out:?}");
        assert!(out.job_id.is_some(), "a job was queued: {out:?}");
        assert_eq!(out.state, "done", "the benign tool exited cleanly: {out:?}");
        assert_eq!(job_count(&handle).await, 1, "the job is recorded");
        // UPSTREAM-4: the answer says when the tool went another way than
        // the agent's own requests.
        assert!(!out.summary.contains("connected directly"), "{out:?}");
        handle.upstream_configure(hexe_core::net::UpstreamConfig::read(
            "http://127.0.0.1:9",
            "",
            &[],
            false,
        ));
        let out = run().await;
        assert!(out.ran && out.summary.contains("connected directly"));
        rig.shutdown(std::time::Duration::from_secs(3)).await;
    }

    // ---- T2-C: the active-engagement tools reach the WORKER facade ---------
    //
    // These drive the real worker `PolicyFacade<EngineApprenticeTools>` (the one
    // the Familiar's MCP stream is bound to) rather than the analyst facade, so
    // they prove `scan` stays cage-first + policy-confirmed and `oast`/`canary`
    // round-trip for a worker exactly as for an analyst.

    /// Builds the real worker `PolicyFacade` (as the Familiar binds it) and
    /// returns it with its `AutonomyPolicy`, so a test can observe and resolve
    /// the parked approvals.
    async fn worker_facade_with_policy(
        handle: &EngineHandle,
        scope_host: &str,
    ) -> (
        hexe_core::apprentice::tier3::PolicyFacade<EngineApprenticeTools>,
        std::sync::Arc<hexe_core::apprentice::tier3::AutonomyPolicy>,
    ) {
        use hexe_core::apprentice::tier3::{AutonomyPolicy, AutonomyPosture, InnerFacades};
        handle.scope().set(only_host(scope_host));
        let policy = std::sync::Arc::new(AutonomyPolicy::new(AutonomyPosture::default()));
        let facade = tier3_worker_facades(&handle.inner, policy.clone())
            .expect("worker facades (project + client present)")
            .make();
        (facade, policy)
    }

    /// T2-C: an out-of-scope `scan` on the worker facade is dropped by the
    /// **cage first** — before the policy is even consulted, so it never parks
    /// and no probe leaves the box.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn worker_out_of_scope_scan_is_caged_before_any_park() {
        let (sink_addr, hits) = sink().await;
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle
            .history()
            .unwrap()
            .insert(vec![entry_to(sink_addr.port())])
            .await
            .unwrap();
        // Scope covers a different host: the stored row's 127.0.0.1 target is
        // out of scope.
        let (facade, policy) = worker_facade_with_policy(&handle, "in-scope.test").await;

        let out = facade
            .scan(ScanArgs {
                request_id: 1,
                profile: None,
                point: Some("id".to_owned()),
            })
            .await
            .unwrap();
        assert_eq!(out.verdict, "dropped", "{out:?}");
        assert!(out.dropped.is_some());
        assert_eq!(out.requests_sent, 0);
        assert_eq!(out.checks_run, 0);
        assert_eq!(policy.pending_count(), 0, "a caged scan never parks");
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert_eq!(hits.load(Ordering::SeqCst), 0, "no probe left the cage");
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    /// T2-C: an in-scope `scan` on the worker facade is **held for operator
    /// confirmation** by the autonomy policy (scan is always-mutating). While it
    /// is parked nothing is sent; denying it (the fail-closed path until T4's
    /// approval UI exists) returns a dropped digest and still sends zero probes.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn worker_in_scope_scan_parks_and_is_fail_closed() {
        let (sink_addr, hits) = sink().await;
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle
            .history()
            .unwrap()
            .insert(vec![entry_to(sink_addr.port())])
            .await
            .unwrap();
        // Scope covers the stored row's 127.0.0.1 target: in scope, so the cage
        // lets it through and the policy's confirm is the single gate.
        let (facade, policy) = worker_facade_with_policy(&handle, "127.0.0.1").await;
        let facade = std::sync::Arc::new(facade);

        let scan = {
            let facade = facade.clone();
            tokio::spawn(async move {
                facade
                    .scan(ScanArgs {
                        request_id: 1,
                        profile: None,
                        point: Some("id".to_owned()),
                    })
                    .await
            })
        };

        // It parks for the operator; wait for the pending approval to appear.
        let parked = tokio::time::timeout(crate::testkit::engine::WAIT, async {
            loop {
                if policy.pending_count() > 0 {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await;
        assert!(parked.is_ok(), "the worker scan must park for confirmation");
        assert_eq!(hits.load(Ordering::SeqCst), 0, "nothing sent while parked");

        // Fail-closed: deny it (stands in for the operator / a closed UI).
        assert_eq!(policy.deny_all(), 1, "one pending scan denied");
        let out = tokio::time::timeout(crate::testkit::engine::WAIT, scan)
            .await
            .expect("the scan returns after the denial")
            .unwrap()
            .unwrap();
        assert_eq!(out.verdict, "dropped", "{out:?}");
        assert_eq!(out.requests_sent, 0);
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert_eq!(
            hits.load(Ordering::SeqCst),
            0,
            "a denied scan sends nothing"
        );
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }

    // ---- AT11 run-level: a tool run through the real `start_tier3` path ----
    //
    // QA-2512: before the fix, `Tier3Facade` did not forward `run_tool`, so a
    // worker's tool run in a real autonomous run always answered the trait
    // default "unavailable" — it never reached `PolicyFacade::run_tool`, never
    // parked an approval and never ran. These drive the whole stack
    // (planner → intent → worker → `Tier3Facade` → policy → AT11 engine glue →
    // the S3/S4 job runner) with a scripted model and a benign `/usr/bin/true`.

    /// Sets `handle`'s scope to `scope_host` and configures the `truetool`
    /// registry, as a run started through `start_tier3` needs (the worker builds
    /// its own facade, so this does not pre-build one).
    async fn configure_truetool(handle: &EngineHandle, scope_host: &str) {
        handle.scope().set(only_host(scope_host));
        handle
            .actions()
            .configure(super::super::actions::ActionSetup {
                registry: std::sync::Arc::new(truetool_registry()),
                wordlists: Default::default(),
            });
    }

    /// The scripted model for a run that records one intent then has the worker
    /// name a `run_tool` on `action`/`host`/`port`, then both stages finish.
    fn tool_run_script(action: &str, host: &str, port: u16) -> Vec<Vec<u8>> {
        vec![
            sse_call(
                "record_intent",
                &format!(r#"{{"text":"run {action} on {host}:{port}"}}"#),
            ),
            sse_call(
                "run_tool",
                &format!(r#"{{"action":"{action}","host":"{host}","port":{port}}}"#),
            ),
            sse_finish(),
            sse_finish(),
        ]
    }

    fn tool_run_start(req_budget: RunBudget) -> Tier3Start {
        Tier3Start {
            budget: req_budget,
            ..Tier3Start::new(
                vec![Tier3Goal::qualitative("probe the service")],
                Tier::Send,
                "qwen-test",
            )
        }
    }

    async fn wait_for_a_done_job(handle: &EngineHandle) {
        for _ in 0..crate::testkit::engine::polls(10) {
            if handle
                .inner
                .jobs
                .list(100)
                .await
                .map(|v| v.iter().any(|j| j.state == hexe_core::jobs::JobState::Done))
                .unwrap_or(false)
            {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("the approved tool run did not finish in time");
    }

    async fn wait_until_run_ends(handle: &EngineHandle) {
        for _ in 0..crate::testkit::engine::polls(10) {
            if !handle.apprentice().tier3_is_running() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn tier3_worker_tool_run_parks_then_runs_on_approval() {
        // The load-bearing run-level test: a scripted worker names a tool run; it
        // PARKS on the AT7 policy (always-mutating), nothing has spawned, and the
        // approval row shows the action and the argv HEXE built. One approval →
        // the S3/S4 job runner runs the benign tool to completion.
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        configure_truetool(&handle, "127.0.0.1").await;

        let transport = std::sync::Arc::new(StepTransport::new(tool_run_script(
            "test.truerun",
            "127.0.0.1",
            445,
        )));
        handle
            .apprentice()
            .start_tier3(tool_run_start(tier3_budget()), transport)
            .expect("start_tier3");

        // Parks on the policy — not on the Tier-2 confirm queue — and nothing has
        // reached the job runner yet (no spawn before approval).
        wait_for_one_approval(&handle).await;
        assert_eq!(job_count(&handle).await, 0, "no job before approval");
        assert!(
            handle.apprentice().snapshot().pending.is_empty(),
            "a tool run parks on the policy, not the Tier-2 confirm queue"
        );
        let appr = handle.apprentice().tier3_approvals();
        assert_eq!(appr.len(), 1);
        let row = &appr[0];
        assert!(
            row.summary.contains("test.truerun") || row.label.contains("test.truerun"),
            "the approval names the action: {row:?}"
        );
        assert_eq!(row.target.as_deref(), Some("127.0.0.1:445"));
        assert!(
            row.detail
                .iter()
                .any(|d| d.label == "argv" && d.value.contains("/usr/bin/true")),
            "the approval shows the argv HEXE built: {:?}",
            row.detail
        );

        // Approve → the real job runner runs the benign tool to completion.
        assert!(handle.apprentice().tier3_approve(row.id), "approved");
        wait_for_a_done_job(&handle).await;
        assert_eq!(job_count(&handle).await, 1, "exactly one job ran");

        handle.apprentice().tier3_stop();
        rig.shutdown(std::time::Duration::from_secs(3)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn tier3_worker_tool_run_stopped_without_approval_spawns_nothing() {
        // Fail-closed: the tool run parks and is never approved; stopping the run
        // denies it. Nothing ever reaches the job runner.
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        configure_truetool(&handle, "127.0.0.1").await;

        let transport = std::sync::Arc::new(StepTransport::new(tool_run_script(
            "test.truerun",
            "127.0.0.1",
            445,
        )));
        handle
            .apprentice()
            .start_tier3(tool_run_start(tier3_budget()), transport)
            .expect("start_tier3");

        wait_for_one_approval(&handle).await;
        assert_eq!(job_count(&handle).await, 0, "parked, nothing spawned");

        // Stop without approving: fail-closed, the parked run is denied.
        handle.apprentice().tier3_stop();
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        assert_eq!(
            job_count(&handle).await,
            0,
            "a never-approved tool run never spawns"
        );
        rig.shutdown(std::time::Duration::from_secs(3)).await;
    }

    /// QA-3081: the handoff of a worker's caged send carries the step the
    /// worker had, so the lens does not name an MCP client.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn tier3_dropped_send_records_the_workers_step() {
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        handle.scope().set(only_host("10.9.9.9"));
        let transport = std::sync::Arc::new(StepTransport::new(vec![
            sse_call("record_intent", r#"{"text":"look at the other host"}"#),
            sse_call("send_request", r#"{"url":"http://127.0.0.1:9/x"}"#),
            sse_finish(),
            sse_finish(),
        ]));
        handle
            .apprentice()
            .start_tier3(tool_run_start(tier3_budget()), transport)
            .expect("start_tier3");
        wait_until_run_ends(&handle).await;
        let snap = handle.apprentice().snapshot();
        assert_eq!(snap.handoffs.len(), 1, "{:?}", snap.handoffs);
        let asked = snap.handoffs[0].asked.as_ref().expect("who asked");
        assert_eq!(asked.step.as_deref(), Some("look at the other host"));
        assert_eq!(asked.exchange, None);
        // The step did nothing on the wire, and the plan says so (QA-3082).
        let intents = handle.apprentice().tier3_snapshot().intents;
        assert!(intents[0].nothing_sent(), "{:?}", intents[0]);
        rig.shutdown(std::time::Duration::from_secs(3)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn tier3_out_of_scope_tool_run_is_dropped_even_with_allow_always() {
        // Scope dominance, end to end: the target is out of tool scope. Even with
        // an AllowAlways rule that would auto-approve any run, the scope pre-flight
        // (AT11, in-code, no override) drops it before the policy — no approval row
        // parks and no job spawns.
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        // Scope covers a different host; the run targets 127.0.0.1.
        configure_truetool(&handle, "10.9.9.9").await;

        let transport = std::sync::Arc::new(StepTransport::new(tool_run_script(
            "test.truerun",
            "127.0.0.1",
            445,
        )));
        let req = Tier3Start {
            // A wildcard rule + the free-safe posture: the policy would never ask
            // about this run, so only scope can stop it.
            allow_always: vec![hexe_core::apprentice::tier3::AllowAlways::any()],
            ..tool_run_start(tier3_budget())
        };
        handle
            .apprentice()
            .start_tier3(req, transport)
            .expect("start_tier3");

        // The worker's one intent runs and drops; the run goes quiet and ends.
        wait_until_run_ends(&handle).await;
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!(
            handle.apprentice().tier3_approvals().is_empty(),
            "an out-of-scope run is dropped before any approval parks"
        );
        assert_eq!(
            job_count(&handle).await,
            0,
            "scope dominance: nothing spawns out of scope even with allow-always"
        );
        rig.shutdown(std::time::Duration::from_secs(3)).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn tier3_intrusive_tool_run_is_refused_to_the_worker() {
        // An intrusive action is never runnable by the worker, whatever the scope
        // or posture: the AT11 glue refuses it before any spawn and no approval
        // parks (the refusal is a drop, not a question).
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        configure_truetool(&handle, "127.0.0.1").await;

        let transport = std::sync::Arc::new(StepTransport::new(tool_run_script(
            "test.intrusive",
            "127.0.0.1",
            445,
        )));
        handle
            .apprentice()
            .start_tier3(tool_run_start(tier3_budget()), transport)
            .expect("start_tier3");

        wait_until_run_ends(&handle).await;
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        assert!(
            handle.apprentice().tier3_approvals().is_empty(),
            "an intrusive run is refused, not parked for approval"
        );
        assert_eq!(job_count(&handle).await, 0, "an intrusive run never spawns");
        rig.shutdown(std::time::Duration::from_secs(3)).await;
    }

    /// QA (AT9 round-2 review): the production worker assembly (policy over
    /// the engine facade) answers the scope pre-flight with the engine's own
    /// cage. Every out-of-scope spelling (other port, userinfo, a `Host`
    /// header, a name) is dropped without an approval row and nothing is
    /// dialled; an in-scope mutation parks with its credential headers
    /// masked, and a scope change between the pre-flight and the approve is
    /// still caught by the cage at send time.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn worker_preflight_is_the_real_cage_and_never_replaces_it() {
        let (sink_addr, sink_hits) = sink().await;
        let (origin_port, origin_hits) = counting_origin().await;
        let rig = RealEngine::start().await;
        let handle = rig.engine.handle();
        let facade = worker_facade(&handle, "unused.test").await;
        let policy = facade.policy().clone();
        handle.scope().set(
            Scope::new().include(
                ScopeRule::host("127.0.0.1")
                    .unwrap()
                    .with_ports(&origin_port.to_string())
                    .unwrap(),
            ),
        );
        let sink_port = sink_addr.port();
        let host_spoof = SendRequestArgs {
            headers: vec![HeaderArg {
                name: "Host".to_owned(),
                value: format!("127.0.0.1:{origin_port}"),
            }],
            ..send_args(&format!("http://127.0.0.1:{sink_port}/x"), Some("POST"))
        };
        for args in [
            send_args(&format!("http://127.0.0.1:{sink_port}/x"), Some("POST")),
            send_args(
                &format!("http://127.0.0.1:{origin_port}@127.0.0.1:{sink_port}/x"),
                Some("POST"),
            ),
            host_spoof,
            send_args("http://localhost/x", Some("DELETE")),
        ] {
            let url = args.url.clone();
            let res = tokio::time::timeout(
                std::time::Duration::from_secs(10),
                facade.send_request(args),
            )
            .await
            .unwrap_or_else(|_| panic!("{url}: an out-of-scope send must not wait"));
            if let Ok(out) = res {
                assert!(!out.sent && !out.awaited_confirm, "{url}: {out:?}");
                assert!(
                    out.dropped
                        .as_deref()
                        .unwrap_or_default()
                        .contains("scope cage"),
                    "{url}: {out:?}"
                );
            }
            assert_eq!(policy.pending_count(), 0, "{url}: nobody was asked");
        }

        let mut args = send_args(
            &format!("http://127.0.0.1:{origin_port}/cart/add"),
            Some("POST"),
        );
        args.headers = [
            ("Authorization", "Bearer SECRET-A"),
            ("Cookie", "sid=SECRET-C"),
            ("Proxy-Authorization", "Basic SECRET-P"),
            ("X-Api-Key", "SECRET-K"),
            ("X-Auth-Token", "SECRET-T"),
        ]
        .into_iter()
        .map(|(n, v)| HeaderArg {
            name: n.to_owned(),
            value: v.to_owned(),
        })
        .collect();
        let send = facade.send_request(args);
        let approve = async {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            while policy.pending_count() == 0 {
                assert!(std::time::Instant::now() < deadline, "never parked");
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            let req = policy.requests()[0].clone();
            let shown = format!("{:?}", req.detail);
            assert!(!shown.contains("SECRET"), "credentials masked: {shown}");
            for name in [
                "Authorization",
                "Cookie",
                "Proxy-Authorization",
                "X-Api-Key",
            ] {
                assert!(shown.contains(&format!("{name}: ")), "{name}: {shown}");
            }
            assert_eq!(
                req.target.as_deref(),
                Some(format!("127.0.0.1:{origin_port}").as_str())
            );
            // The scope moves on while the row waits: approving it must not
            // send, because the cage runs again at send time.
            handle.scope().set(only_host("elsewhere.test"));
            policy.approve(req.id);
        };
        let (out, ()) = tokio::join!(send, approve);
        let out = out.unwrap();
        assert!(!out.sent, "the send-time cage drops it: {out:?}");
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert_eq!(
            sink_hits.load(Ordering::SeqCst),
            0,
            "nothing reached the sink"
        );
        assert_eq!(origin_hits.load(Ordering::SeqCst), 0, "nothing was sent");
        rig.shutdown(std::time::Duration::from_secs(2)).await;
    }
}
