//! AT8 engine glue — the **command/event surface** over the Tier-3 run slot
//! (`docs/design/apprentice-tier3.md` §7, item AT8, building on AT5/AT7).
//!
//! The orchestration logic lives in `hexe-core`
//! ([`hexe_core::apprentice::tier3::Orchestrator`]); this file is the thin engine
//! side the TUI reaches through [`EngineHandle::apprentice`](crate::engine::EngineHandle):
//! it spawns the orchestrator as a tokio task (never on the UI thread — the TUI
//! only ever sends a command and renders a snapshot), keeps **one run at a time**
//! in a run slot, and exposes the typed command surface — start / pause /
//! resume / stop, per-work-item control, an injected goal, an operator message —
//! plus the AT7 approval operations, routed to the run's [`AutonomyPolicy`].
//!
//! **Signals.** Run-state, exploration-progress and approval-pending changes all
//! reach the UI through the existing coalescing `EngineNotice::Apprentice(Changed)`
//! (no raw request/response bytes ever ride the notice): the orchestrator loop
//! offers one per processed event through [`RunControl`]'s signal, the policy
//! offers one per park/resolve, and each command method offers one directly. The
//! TUI re-reads a cheap [`Tier3Snapshot`] (the AT9 seam) in response.
//!
//! **Caged, attributed and confirmed exactly once.** The slot never builds a send
//! path: it only hands the orchestrator a facade factory the engine assembles.
//! The autonomous worker's inner facade is built with its Tier-2 operator-confirm
//! **off** and wrapped in the AT7 [`PolicyFacades`](hexe_core::apprentice::tier3::policy::PolicyFacades)
//! **in one place** (`engine::apprentice`'s `tier3_worker_facades`), so a mutating
//! send is confirmed **exactly once** — by the policy — never twice and never
//! zero; every send still flows through the [`ScopeCage`](hexe_core::apprentice::ScopeCage).
//! Cancelling the run (stop or engine shutdown) denies any in-flight mutation
//! (the policy and the confirm substrate fail closed).
//!
//! **Views are AT9.** This file builds no rendering; [`Tier3Snapshot`] is the
//! read seam AT9 renders and the notice is the refresh seam.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hexe_core::actions::replay::CancellationToken;
use hexe_core::apprentice::driver::run::ModelTransport;
use hexe_core::apprentice::tier3::{
    default_situation, Activity, ActivityKind, ApprovalOp, ApprovalRequest, AutonomyPolicy,
    AutonomyPosture, Coverage, Fact, InnerFacades, Orchestrator, RunBudget, RunControl, RunReport,
    Situation, UploadDisclosure,
};
use hexe_core::apprentice::{ExplorationStore, Goal, GoalKind, Intent, Tier};
use tokio::sync::Notify;
use tokio::task::JoinHandle;

/// The engine's coalescing "Tier-3 state changed, re-read the snapshot" notifier
/// (it offers one `EngineNotice::Apprentice(Changed)`). Shared by the policy
/// (approvals), the orchestrator loop (progress) and the command methods.
pub type OnChange = Arc<dyn Fn() + Send + Sync>;

/// The most activity-log rows the AT9 snapshot carries for the live feed
/// (newest first). The store keeps far more; the live view never needs them
/// all, and the bound keeps the bytes-free snapshot cheap to clone.
pub const SNAP_ACTIVITY: usize = 100;
/// The most facts the AT9 snapshot carries for the findings/evidence view
/// (newest first).
pub const SNAP_FACTS: usize = 100;
/// The most coverage markers the AT9 snapshot carries for the coverage summary.
pub const SNAP_COVERAGE: usize = 100;

/// The most rows of one batch decision the activity log names one by one
/// (a larger batch is one line with its count).
const LOG_BATCH_ROWS: usize = 8;

/// Refused to start a run because one was already active — the engine runs at
/// most one autonomous Tier-3 run at a time (AT5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlreadyRunning;

impl std::fmt::Display for AlreadyRunning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("an autonomous run is already active")
    }
}

impl std::error::Error for AlreadyRunning {}

/// One in-slot run: its cancel token, the control surface, the shared store and
/// policy, the external planner wake, the supervised task and when it started.
struct Running {
    cancel: CancellationToken,
    control: Arc<RunControl>,
    store: Arc<ExplorationStore>,
    policy: Arc<AutonomyPolicy>,
    posture: AutonomyPosture,
    /// AT10 — what this run uploads to the model endpoint (the AT9 banner seam).
    disclosure: UploadDisclosure,
    /// The orchestrator's planner wake: new in-scope traffic or an injected goal
    /// fires it so the planner re-evaluates.
    wake: Arc<Notify>,
    handle: JoinHandle<RunReport>,
    /// When it started and how long it has been paused (shared with the
    /// run's own task, which reads the working time as it ends).
    clock: Arc<Mutex<RunClock>>,
}

/// A run's clock: the wall time since Start, less the time spent paused, so
/// the panel never counts a pause as work (and says how long a pause lasts).
#[derive(Debug, Clone, Copy)]
struct RunClock {
    started: Instant,
    paused_at: Option<Instant>,
    paused_total: Duration,
}

impl RunClock {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            paused_at: None,
            paused_total: Duration::ZERO,
        }
    }

    /// Time spent working (not paused), whole seconds.
    fn working_secs(&self) -> u64 {
        self.started
            .elapsed()
            .saturating_sub(self.paused_total)
            .saturating_sub(
                self.paused_secs()
                    .map_or(Duration::ZERO, Duration::from_secs),
            )
            .as_secs()
    }

    /// How long the current pause has lasted, if paused.
    fn paused_secs(&self) -> Option<u64> {
        self.paused_at.map(|t| t.elapsed().as_secs())
    }

    fn pause(&mut self) {
        if self.paused_at.is_none() {
            self.paused_at = Some(Instant::now());
        }
    }

    fn resume(&mut self) {
        if let Some(t) = self.paused_at.take() {
            self.paused_total = self.paused_total.saturating_add(t.elapsed());
        }
    }
}

/// What stays of a run once it ended, until the next one starts: its store
/// (plan, activity, facts, coverage), posture, disclosure, rules, working
/// time and terminal report, so the operator can still review it.
struct Ended {
    store: Arc<ExplorationStore>,
    posture: AutonomyPosture,
    disclosure: UploadDisclosure,
    rules: Vec<String>,
    worked_secs: u64,
    report: RunReport,
}

/// The labels of a policy's allow-always rules, for the panel.
fn rule_labels(policy: &AutonomyPolicy) -> Vec<String> {
    policy.rules().iter().map(|r| r.label()).collect()
}

/// The store's part of a snapshot (the same for a live and an ended run):
/// newest first and bounded, since the views never need the whole store.
fn store_view(store: &ExplorationStore, snap: &mut Tier3Snapshot) {
    let facts = store.facts();
    let coverage = store.coverage();
    let mut activity = store.activity();
    activity.reverse();
    activity.truncate(SNAP_ACTIVITY);
    let mut recent_facts = facts.clone();
    recent_facts.reverse();
    recent_facts.truncate(SNAP_FACTS);
    let mut coverage_markers = coverage.clone();
    coverage_markers.truncate(SNAP_COVERAGE);
    snap.goals = store.goals();
    snap.intents = store.intents();
    snap.findings = facts.iter().filter(|f| f.finding_ref.is_some()).count();
    snap.facts = facts.len();
    snap.coverage = coverage.len();
    snap.activity = activity;
    snap.recent_facts = recent_facts;
    snap.coverage_markers = coverage_markers;
}

/// A cheap, bytes-free snapshot of the Tier-3 run for the Apprentice window /
/// lens (the **AT9 read seam**). Built synchronously from the shared store and
/// policy; never carries raw request/response bodies (retrieval, not ingestion).
#[derive(Debug, Clone, Default)]
pub struct Tier3Snapshot {
    /// Whether an autonomous run is active.
    pub running: bool,
    /// A start was accepted and the run is being brought up (the model
    /// transport is built off the UI thread); not yet running.
    pub starting: bool,
    /// Both `[apprentice] endpoint` and `model` are set (filled by the
    /// engine). `false` reads `not configured` in the banner, never `local`.
    pub endpoint_configured: bool,
    /// The configured endpoint is remote over plain `http` (filled by the
    /// engine): the banner says the upload is unencrypted.
    pub endpoint_plaintext: bool,
    /// `[apprentice] allow_remote` (filled by the engine): with a remote
    /// endpoint and this unset the banner says Start is refused.
    pub allow_remote: bool,
    /// Whether the active run is paused.
    pub paused: bool,
    /// No run is active and this is the **last run's** state, kept readable
    /// until the next Start (its goals, plan, activity, facts and coverage).
    pub ended: bool,
    /// How long the current pause has lasted (whole seconds), while paused.
    pub paused_secs: Option<u64>,
    /// The run's allow-always rules in plain words (empty: the posture
    /// decides every request).
    pub rules: Vec<String>,
    /// What the planner waits on when the model endpoint is not answering
    /// (`… · retry 2 of 3 in 4s`); `None` while all is well.
    pub planner_note: Option<String>,
    /// The active run's autonomy posture, if running.
    pub posture: Option<AutonomyPosture>,
    /// AT10 — the active run's upload disclosure (the AT9 banner seam): what a
    /// long autonomous run sends to the model endpoint and whether it leaves the
    /// box. `None` when nothing is running.
    pub upload_disclosure: Option<UploadDisclosure>,
    /// AT10 — the disclosure a run started **now** would carry, built from the
    /// configured model endpoint even while idle (set by the engine, not the
    /// run slot). The AT9 Start offer and terminal views show it so the
    /// operator sees where data would go **before** a run begins. `None` only
    /// when the engine could not read the endpoint.
    pub planned_disclosure: Option<UploadDisclosure>,
    /// How long the run has been **working** (whole seconds, pauses not
    /// counted): the active run's so far, or the ended run's in all.
    pub elapsed_secs: Option<u64>,
    /// The run's goals (status included).
    pub goals: Vec<Goal>,
    /// The run's intents (the plan + status).
    pub intents: Vec<Intent>,
    /// How many facts the workers have written.
    pub facts: usize,
    /// How many of those facts became `hxfi` findings (have a finding ref).
    pub findings: usize,
    /// How many coverage markers have been set.
    pub coverage: usize,
    /// The sends parked for the operator (the approval side-channel).
    pub approvals: Vec<ApprovalRequest>,
    /// The terminal report of the last finished run, if any.
    pub last_report: Option<RunReport>,
    /// The newest activity-log rows (capped at [`SNAP_ACTIVITY`], newest first)
    /// — the AT9 live feed. Same store as [`Self::facts`]; no raw bodies.
    pub activity: Vec<Activity>,
    /// The newest facts (capped at [`SNAP_FACTS`], newest first) — the AT9
    /// findings/evidence view. Each carries its evidence transaction ids (by
    /// id; retrieval, not ingestion) and a `finding_ref` when it became a
    /// `hxfi` finding.
    pub recent_facts: Vec<Fact>,
    /// The coverage markers (capped at [`SNAP_COVERAGE`]) — the AT9 coverage
    /// summary.
    pub coverage_markers: Vec<Coverage>,
}

/// The engine's single Tier-3 run slot, driven by the AT8
/// [`EngineHandle::apprentice`](crate::engine::EngineHandle) command methods.
/// Thread-safe; every method is cheap and non-blocking (the orchestrator runs on
/// a tokio task the slot supervises).
#[derive(Default)]
pub struct Tier3RunSlot {
    state: Mutex<Option<Running>>,
    /// The last finished run, kept reviewable until the next one starts (so
    /// the snapshot can show why it ended and what it did after the slot has
    /// been reaped). Written by the run's own task as it finishes — not
    /// extracted from the join handle — so `reap` stays a cheap synchronous
    /// clear; cleared by the next successful Start, so a new run never shows
    /// the previous run's outcome.
    ended: Arc<Mutex<Option<Ended>>>,
    /// A start was accepted and its transport is being built off the UI
    /// thread (AT9): a second Start is refused and the panel says `starting`.
    starting: std::sync::atomic::AtomicBool,
}

impl std::fmt::Debug for Tier3RunSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tier3RunSlot")
            .field("running", &self.lock().is_some())
            .finish()
    }
}

impl Tier3RunSlot {
    /// An empty slot (no run active).
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Running>> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn lock_ended(&self) -> std::sync::MutexGuard<'_, Option<Ended>> {
        self.ended.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Clears the slot if its run has finished, so a finished run never blocks a
    /// new one (the run's own task has already recorded its terminal report into
    /// [`Self::ended`]).
    fn reap(&self) {
        let mut g = self.lock();
        if g.as_ref().map(|r| r.handle.is_finished()).unwrap_or(false) {
            *g = None;
        }
    }

    /// Marks a start as under way; `false` when one already is (the caller
    /// must not begin a second).
    pub fn begin_starting(&self) -> bool {
        !self
            .starting
            .swap(true, std::sync::atomic::Ordering::SeqCst)
    }

    /// The start under way ended (the run is in the slot, or it failed).
    pub fn end_starting(&self) {
        self.starting
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }

    /// Whether a start is under way.
    pub fn is_starting(&self) -> bool {
        self.starting.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Whether an autonomous run is active (a finished one is reaped first).
    pub fn is_running(&self) -> bool {
        self.reap();
        self.lock().is_some()
    }

    /// Starts one autonomous run (AT5/AT8). Spawns the orchestrator as a tokio
    /// task over the shared exploration `store`, the engine's assembled `inner`
    /// facade factory (policy-on + Tier-2-confirm-off, built together in the
    /// engine), the model `transport`, the `model` id, the run `tier`, the
    /// autonomy `posture`'s `policy` and the `budget`. `disclosure` is the AT10
    /// upload disclosure the AT9 banner reads (the remote gate itself is run by
    /// the engine's `start_tier3` before this). `on_change` is the coalescing
    /// notice offer; it is wired to the policy (approvals), the orchestrator loop
    /// (progress) and fired once more when the run ends. Refuses with
    /// [`AlreadyRunning`] if a run is already active.
    ///
    /// The orchestrator runs entirely off the UI thread; the caller never awaits
    /// it here (use [`Self::take_handle`] for shutdown / tests).
    #[allow(clippy::too_many_arguments)]
    pub fn start<F, M>(
        &self,
        store: Arc<ExplorationStore>,
        policy: Arc<AutonomyPolicy>,
        inner: Arc<F>,
        transport: Arc<M>,
        model: impl Into<String>,
        tier: Tier,
        budget: RunBudget,
        disclosure: UploadDisclosure,
        on_change: OnChange,
    ) -> Result<(), AlreadyRunning>
    where
        F: InnerFacades,
        M: ModelTransport + 'static,
    {
        self.reap();
        let mut g = self.lock();
        if g.is_some() {
            return Err(AlreadyRunning);
        }
        let posture = policy.posture();
        let cancel = CancellationToken::new();
        let wake = Arc::new(Notify::new());
        let control = Arc::new(RunControl::new(wake.clone()));
        // One coalescing notice per progress event, per approval change and once
        // at the terminal state — the single-writer-then-coalescing-notice
        // pattern, no bytes on the wire.
        control.set_signal(on_change.clone());
        policy.set_change_notifier(on_change.clone());

        // Fold any queued operator message (InterruptAndMessage) into the next
        // planner situation; otherwise the default bounded digest.
        let ctl_for_sit = control.clone();
        let situation = move |store: &ExplorationStore| merge_messages(&ctl_for_sit, store);

        let orch = Orchestrator {
            store: store.clone(),
            inner,
            transport,
            model: model.into(),
            tier,
            budget,
            wake: wake.clone(),
        };
        let run_cancel = cancel.clone();
        let run_control = control.clone();
        let end_notice = on_change.clone();
        let ended_slot = self.ended.clone();
        let clock = Arc::new(Mutex::new(RunClock::new()));
        // A new run starts clean: the previous run's outcome and views go.
        *self.lock_ended() = None;
        let (end_store, end_policy, end_clock, end_disclosure) = (
            store.clone(),
            policy.clone(),
            clock.clone(),
            disclosure.clone(),
        );
        let handle = tokio::spawn(async move {
            let report = orch
                .run_controlled(situation, run_control, run_cancel)
                .await;
            end_store.log(
                ActivityKind::Note,
                &format!(
                    "run ended · {} · {} steps",
                    report.outcome.message(),
                    report.steps
                ),
                &[],
            );
            // The run reached a terminal state: keep it reviewable for the
            // snapshot and fire one last coalescing notice so the UI re-reads.
            let worked_secs = end_clock
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .working_secs();
            *ended_slot.lock().unwrap_or_else(|p| p.into_inner()) = Some(Ended {
                rules: rule_labels(&end_policy),
                store: end_store,
                posture,
                disclosure: end_disclosure,
                worked_secs,
                report,
            });
            end_notice();
            report
        });
        *g = Some(Running {
            cancel,
            control,
            store,
            policy,
            posture,
            disclosure,
            wake,
            handle,
            clock,
        });
        Ok(())
    }

    /// Wakes the current run's planner (new in-scope traffic). No-op when nothing
    /// is running.
    pub fn wake(&self) {
        if let Some(r) = self.lock().as_ref() {
            r.wake.notify_one();
        }
    }

    /// Pauses the current run (stop scheduling new work; in-flight workers run to
    /// completion, so a mutation is never left half-sent). Returns whether a run
    /// was active.
    pub fn pause(&self) -> bool {
        self.with_running(|r| {
            if !r.control.is_paused() {
                r.store.log(ActivityKind::Operator, "run paused", &[]);
            }
            r.clock.lock().unwrap_or_else(|p| p.into_inner()).pause();
            r.control.pause();
        })
    }

    /// Resumes a paused run. Returns whether a run was active.
    pub fn resume(&self) -> bool {
        self.with_running(|r| {
            if r.control.is_paused() {
                r.store.log(ActivityKind::Operator, "run resumed", &[]);
            }
            r.clock.lock().unwrap_or_else(|p| p.into_inner()).resume();
            r.control.resume();
        })
    }

    /// Asks the current run to cancel one work item (intent `id`): a pending
    /// intent is skipped, an in-flight worker is cancelled (its in-flight send
    /// still fails closed) without killing the run. Returns whether a run was
    /// active.
    pub fn control_work_item(&self, id: u64) -> bool {
        self.with_running(|r| {
            r.store.log(
                ActivityKind::Operator,
                &format!("work item #{id} cancelled by the operator"),
                &[],
            );
            r.control.cancel_work_item(id);
        })
    }

    /// Delivers an operator message to the current run mid-run
    /// (`InterruptAndMessage`): it reaches the next planner situation, never a
    /// send path. Returns whether a run was active.
    pub fn interrupt_and_message(&self, text: impl Into<String>) -> bool {
        let text = text.into();
        self.with_running(move |r| {
            // The operator's own words, in the log as they were sent (the
            // store bounds the row; the view escapes it).
            r.store.log(
                ActivityKind::Operator,
                &format!("message to the planner: {}", text.trim()),
                &[],
            );
            r.control.push_message(text);
        })
    }

    /// Adds a goal to the current run mid-run (`InjectGoal`) and wakes the
    /// planner so it re-plans against it. The resulting work still flows worker →
    /// policy → cage → confirm. Returns the new goal id, or `None` when nothing
    /// is running.
    pub fn inject_goal(&self, text: &str, kind: GoalKind, target_count: u32) -> Option<u64> {
        self.reap();
        let g = self.lock();
        let r = g.as_ref()?;
        let goal = r.store.add_operator_goal(text, kind, target_count);
        r.store.log(
            ActivityKind::Operator,
            &format!("goal added: {}", text.trim()),
            &[],
        );
        r.wake.notify_one();
        Some(goal.id)
    }

    /// Applies one AT7 approval operation to the current run's policy
    /// (approve/deny/batch/allow-always). Returns whether a run was active.
    pub fn apply_approval(&self, op: ApprovalOp) -> bool {
        self.with_running(|r| {
            // The activity log records every operator decision, named by the
            // request's query-free label (method, host:port, path).
            let waiting = r.policy.requests();
            let label = |id: u64| waiting.iter().find(|a| a.id == id).map(|a| a.label.clone());
            let mut lines: Vec<String> = Vec::new();
            match &op {
                ApprovalOp::Approve(id) => {
                    lines.extend(label(*id).map(|l| format!("approved {l}")))
                }
                ApprovalOp::Deny(id) => lines.extend(label(*id).map(|l| format!("denied {l}"))),
                ApprovalOp::ApprovalBatch { ids, approve } => {
                    let word = if *approve { "approved" } else { "denied" };
                    let found: Vec<String> = ids.iter().filter_map(|id| label(*id)).collect();
                    if found.len() > LOG_BATCH_ROWS {
                        lines.push(format!("{word} {} waiting requests", found.len()));
                    } else {
                        lines.extend(found.into_iter().map(|l| format!("{word} {l}")));
                    }
                }
                ApprovalOp::DenyFor { .. } => {}
                ApprovalOp::AllowAlways(rule) => lines.push(format!(
                    "allow always set: {} · {} already waiting still need an answer",
                    rule.label(),
                    waiting.len()
                )),
                ApprovalOp::ClearRules => {
                    if !r.policy.rules().is_empty() {
                        lines.push("allow-always rules cleared · requests ask again".to_owned());
                    }
                }
            }
            // Not an answer of the operator, so not logged as one (QA-3082).
            if let ApprovalOp::DenyFor { ids, reason } = &op {
                let why = reason.label().trim_start_matches("denied · ");
                let found: Vec<String> = ids.iter().filter_map(|id| label(*id)).collect();
                if found.len() > LOG_BATCH_ROWS {
                    let n = found.len();
                    r.store.log(
                        ActivityKind::Note,
                        &format!("denied {n} waiting requests · {why}"),
                        &[],
                    );
                } else {
                    for l in found {
                        r.store
                            .log(ActivityKind::Note, &format!("denied {l} · {why}"), &[]);
                    }
                }
            }
            for line in lines {
                r.store.log(ActivityKind::Operator, &line, &[]);
            }
            r.policy.apply(op);
        })
    }

    /// The sends parked for the operator on the current run (the approval
    /// side-channel view), or empty when nothing is running.
    pub fn approvals(&self) -> Vec<ApprovalRequest> {
        self.reap();
        self.lock()
            .as_ref()
            .map(|r| r.policy.requests())
            .unwrap_or_default()
    }

    /// The current run's shared policy (so the engine's approval commands and the
    /// exactly-once test can reach it).
    #[cfg(test)]
    pub fn policy(&self) -> Option<Arc<AutonomyPolicy>> {
        self.reap();
        self.lock().as_ref().map(|r| r.policy.clone())
    }

    /// Cancels the current run (operator stop or engine shutdown). Returns
    /// whether a run was active. **Fail-closed:** cancellation propagates to
    /// every worker and the planner, the policy denies every parked approval
    /// ([`AutonomyPolicy::shutdown`]), and an in-flight mutation is denied by the
    /// confirm substrate — the slot never completes a send on its own.
    pub fn request_stop(&self) -> bool {
        match self.lock().as_ref() {
            Some(r) => {
                let waiting = r.policy.pending_count();
                r.store.log(
                    ActivityKind::Operator,
                    &match waiting {
                        0 => "run stopped".to_owned(),
                        n => format!("run stopped · {n} waiting denied"),
                    },
                    &[],
                );
                // Deny parked approvals first (fail-closed), then cancel the loop.
                r.policy.shutdown();
                r.cancel.cancel();
                true
            }
            None => false,
        }
    }

    /// Takes the current run's join handle, leaving the slot empty, so the caller
    /// can await its [`RunReport`] (engine shutdown waits for it; tests assert the
    /// terminal reason).
    #[cfg(test)]
    pub fn take_handle(&self) -> Option<JoinHandle<RunReport>> {
        self.lock().take().map(|r| r.handle)
    }

    /// A cheap, bytes-free [`Tier3Snapshot`] for the AT9 window / lens: the
    /// active run, else the last ended one (kept until the next Start).
    pub fn snapshot(&self) -> Tier3Snapshot {
        self.reap();
        let g = self.lock();
        let Some(r) = g.as_ref() else {
            let ended = self.lock_ended();
            let Some(e) = ended.as_ref() else {
                return Tier3Snapshot::default();
            };
            let mut snap = Tier3Snapshot {
                ended: true,
                posture: Some(e.posture),
                upload_disclosure: Some(e.disclosure.clone()),
                elapsed_secs: Some(e.worked_secs),
                rules: e.rules.clone(),
                last_report: Some(e.report),
                ..Tier3Snapshot::default()
            };
            store_view(&e.store, &mut snap);
            return snap;
        };
        let clock = *r.clock.lock().unwrap_or_else(|p| p.into_inner());
        let mut snap = Tier3Snapshot {
            running: true,
            // The engine fills `starting`, the three endpoint notes and
            // `planned_disclosure` from the configured endpoint after this
            // (the slot does not know the idle config).
            endpoint_configured: true,
            paused: r.control.is_paused(),
            paused_secs: clock.paused_secs().filter(|_| r.control.is_paused()),
            posture: Some(r.posture),
            upload_disclosure: Some(r.disclosure.clone()),
            elapsed_secs: Some(clock.working_secs()),
            rules: rule_labels(&r.policy),
            planner_note: r.control.planner_note(),
            approvals: r.policy.requests(),
            // A live run has no outcome yet (the previous run's went with
            // its views when this one started).
            last_report: None,
            ..Tier3Snapshot::default()
        };
        store_view(&r.store, &mut snap);
        snap
    }

    /// Runs `f` against the active run (reaping a finished one first) and reports
    /// whether one was active.
    fn with_running(&self, f: impl FnOnce(&Running)) -> bool {
        self.reap();
        match self.lock().as_ref() {
            Some(r) => {
                f(r);
                true
            }
            None => false,
        }
    }
}

/// The planner situation with any queued operator messages in front (drained).
fn merge_messages(control: &RunControl, store: &ExplorationStore) -> Situation {
    default_situation(store).with_operator_messages(&control.drain_messages())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use bytes::Bytes;
    use hexe_core::apprentice::driver::run::{ModelBody, ModelReply, TransportError};
    use hexe_core::apprentice::tier3::{AllowAlways, Answer, RunOutcome};
    use hexe_core::apprentice::tools::{
        AddNoteArgs, ApprenticeTools, EntitySummary, GetEntityArgs, HistoryDigest,
        InsertionSummary, ListPointsArgs, NoteReceipt, QueryHistoryArgs, ToolError,
    };

    /// A read-only facade whose tools are never called on these runs (the
    /// scripted planner makes no tool call), so each just refuses.
    #[derive(Default)]
    struct ReadFacade;

    impl ApprenticeTools for ReadFacade {
        async fn query_history(&self, _a: QueryHistoryArgs) -> Result<HistoryDigest, ToolError> {
            Err(ToolError::Unavailable("test".into()))
        }
        async fn get_entity(&self, _a: GetEntityArgs) -> Result<EntitySummary, ToolError> {
            Err(ToolError::Unavailable("test".into()))
        }
        async fn list_insertion_points(
            &self,
            _a: ListPointsArgs,
        ) -> Result<InsertionSummary, ToolError> {
            Err(ToolError::Unavailable("test".into()))
        }
        async fn add_note(&self, _a: AddNoteArgs) -> Result<NoteReceipt, ToolError> {
            Err(ToolError::Unavailable("test".into()))
        }
    }

    /// A one-shot body from raw bytes.
    struct OnceBody(Option<Bytes>);
    impl ModelBody for OnceBody {
        async fn next(&mut self) -> Result<Option<Bytes>, TransportError> {
            Ok(self.0.take())
        }
    }

    /// Always answers a clean SSE finish (no tool call), so a planner round
    /// completes with nothing to do and the run settles.
    struct FinishTransport;
    impl ModelTransport for FinishTransport {
        type Body = OnceBody;
        async fn post(&self, _body: Vec<u8>) -> Result<ModelReply<OnceBody>, TransportError> {
            let sse = b"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".to_vec();
            Ok(ModelReply {
                status: 200,
                content_type: Some("text/event-stream".into()),
                body: OnceBody(Some(Bytes::from(sse))),
            })
        }
    }

    /// Never answers (the post pends forever), so a run stays active until it is
    /// cancelled.
    struct HangTransport(Arc<Notify>);
    impl ModelTransport for HangTransport {
        type Body = OnceBody;
        async fn post(&self, _body: Vec<u8>) -> Result<ModelReply<OnceBody>, TransportError> {
            self.0.notified().await;
            Err(TransportError::Closed)
        }
    }

    fn quick_budget() -> RunBudget {
        RunBudget {
            quiet_timeout: std::time::Duration::from_millis(0),
            planner_debounce: std::time::Duration::from_millis(0),
            sweep_interval: std::time::Duration::from_millis(10),
            wall_clock: std::time::Duration::from_secs(10),
            ..RunBudget::default()
        }
    }

    fn noop_change() -> OnChange {
        Arc::new(|| {})
    }

    use hexe_core::apprentice::tier3::EndpointPosture;

    /// A local-endpoint disclosure for the scripted slot tests.
    fn disc() -> UploadDisclosure {
        UploadDisclosure::for_run(&EndpointPosture::local("scripted"))
    }

    fn policy() -> Arc<AutonomyPolicy> {
        Arc::new(AutonomyPolicy::new(AutonomyPosture::default()))
    }

    #[tokio::test]
    async fn start_runs_to_a_terminal_state() {
        let slot = Tier3RunSlot::new();
        let store = Arc::new(ExplorationStore::new());
        slot.start(
            store,
            policy(),
            Arc::new(ReadFacade::default as fn() -> ReadFacade),
            Arc::new(FinishTransport),
            "m",
            Tier::ReadOnly,
            quick_budget(),
            disc(),
            noop_change(),
        )
        .expect("start");
        let handle = slot.take_handle().expect("a run was active");
        let report = handle.await.unwrap();
        // No goals, planner has nothing to add → intents exhausted.
        assert_eq!(report.outcome, RunOutcome::IntentsExhausted, "{report:?}");
        assert!(!slot.is_running());
    }

    #[tokio::test]
    async fn only_one_run_at_a_time_and_stop_cancels() {
        let slot = Tier3RunSlot::new();
        let store = Arc::new(ExplorationStore::new());
        let hang = Arc::new(Notify::new());
        slot.start(
            store.clone(),
            policy(),
            Arc::new(ReadFacade::default as fn() -> ReadFacade),
            Arc::new(HangTransport(hang.clone())),
            "m",
            Tier::ReadOnly,
            quick_budget(),
            disc(),
            noop_change(),
        )
        .expect("first start");
        assert!(slot.is_running());

        // A second start is refused while the first is active.
        let second = slot.start(
            store,
            policy(),
            Arc::new(ReadFacade::default as fn() -> ReadFacade),
            Arc::new(FinishTransport),
            "m",
            Tier::ReadOnly,
            quick_budget(),
            disc(),
            noop_change(),
        );
        assert_eq!(second.err(), Some(AlreadyRunning));

        // Stop cancels the active run; it ends Cancelled.
        assert!(slot.request_stop());
        let handle = slot.take_handle().expect("a run was active");
        let report = handle.await.unwrap();
        assert_eq!(report.outcome, RunOutcome::Cancelled, "{report:?}");
        assert!(!slot.request_stop(), "no run is active now");
    }

    #[tokio::test]
    async fn commands_on_an_idle_slot_are_safe_noops() {
        // Every command method is a no-op (returns false / None) with no run,
        // and never panics.
        let slot = Tier3RunSlot::new();
        assert!(!slot.pause());
        assert!(!slot.resume());
        assert!(!slot.control_work_item(1));
        assert!(!slot.interrupt_and_message("hi"));
        assert!(slot.inject_goal("g", GoalKind::Qualitative, 0).is_none());
        assert!(!slot.apply_approval(ApprovalOp::Approve(1)));
        assert!(!slot.apply_approval(ApprovalOp::AllowAlways(AllowAlways::any())));
        assert!(slot.approvals().is_empty());
        assert!(slot.policy().is_none());
        assert!(!slot.request_stop());
        let snap = slot.snapshot();
        assert!(!snap.running);
    }

    #[tokio::test]
    async fn inject_goal_and_interrupt_reach_the_running_store() {
        // A hanging transport keeps the run alive; inject_goal adds a goal to the
        // shared store and interrupt_and_message queues a message, both without a
        // send path. The snapshot reflects the goal.
        let slot = Tier3RunSlot::new();
        let store = Arc::new(ExplorationStore::new());
        let hang = Arc::new(Notify::new());
        slot.start(
            store.clone(),
            policy(),
            Arc::new(ReadFacade::default as fn() -> ReadFacade),
            Arc::new(HangTransport(hang.clone())),
            "m",
            Tier::ReadOnly,
            quick_budget(),
            disc(),
            noop_change(),
        )
        .expect("start");

        let gid = slot.inject_goal("find an IDOR", GoalKind::Qualitative, 0);
        assert!(gid.is_some());
        assert!(slot.interrupt_and_message("look at the login form"));
        assert!(slot.pause());
        let snap = slot.snapshot();
        assert!(snap.running && snap.paused);
        assert_eq!(snap.goals.len(), 1);
        assert_eq!(snap.goals[0].text, "find an IDOR");

        slot.request_stop();
        let _ = slot.take_handle().unwrap().await;
    }

    #[tokio::test]
    async fn snapshot_carries_the_upload_disclosure() {
        // AT10 — the run's upload disclosure reaches the AT9 snapshot seam. A
        // remote disclosure says data leaves the box; an idle slot has none.
        let slot = Tier3RunSlot::new();
        assert!(slot.snapshot().upload_disclosure.is_none());
        let store = Arc::new(ExplorationStore::new());
        let hang = Arc::new(Notify::new());
        slot.start(
            store,
            policy(),
            Arc::new(ReadFacade::default as fn() -> ReadFacade),
            Arc::new(HangTransport(hang.clone())),
            "m",
            Tier::ReadOnly,
            quick_budget(),
            UploadDisclosure::for_run(&EndpointPosture::remote("api.example.com:443")),
            noop_change(),
        )
        .expect("start");
        let d = slot
            .snapshot()
            .upload_disclosure
            .expect("a running run has a disclosure");
        assert!(d.leaves_box(), "remote run leaves the box");
        assert_eq!(d.endpoint_label(), "api.example.com:443");
        assert!(!d.items().is_empty());

        slot.request_stop();
        let _ = slot.take_handle().unwrap().await;
    }

    #[tokio::test]
    async fn approval_ops_route_to_the_run_policy() {
        // With a run active, the approval operations apply to its policy; an
        // AllowAlways rule is recorded, and a park/approve round-trips.
        let slot = Tier3RunSlot::new();
        let store = Arc::new(ExplorationStore::new());
        let hang = Arc::new(Notify::new());
        let pol = policy();
        slot.start(
            store,
            pol.clone(),
            Arc::new(ReadFacade::default as fn() -> ReadFacade),
            Arc::new(HangTransport(hang.clone())),
            "m",
            Tier::ReadOnly,
            quick_budget(),
            disc(),
            noop_change(),
        )
        .expect("start");

        // Park a send directly on the shared policy (the facade would do this).
        use hexe_core::apprentice::tier3::ProbeDescriptor;
        use hexe_core::apprentice::tools::SendRequestArgs;
        let desc = ProbeDescriptor::from_send(&SendRequestArgs {
            url: "http://shop.example/cart".into(),
            method: Some("POST".into()),
            headers: Vec::new(),
            body: None,
            body_base64: None,
        });
        let rx = pol.park(&desc);
        assert_eq!(slot.approvals().len(), 1, "one parked send is visible");
        let id = slot.approvals()[0].id;

        // Approve through the surface; the awaiting send reads `true`.
        assert!(slot.apply_approval(ApprovalOp::Approve(id)));
        assert_eq!(rx.await, Ok(Answer::Approved), "approval released the send");
        assert!(slot.approvals().is_empty());

        // AllowAlways routes through too.
        assert!(slot.apply_approval(ApprovalOp::AllowAlways(AllowAlways::any())));
        assert_eq!(pol.rules().len(), 1);

        slot.request_stop();
        let _ = slot.take_handle().unwrap().await;
    }

    #[tokio::test]
    async fn stop_denies_a_parked_approval_fail_closed() {
        // A parked approval is denied when the run is stopped (fail-closed): the
        // awaiting send reads `false`, never sends.
        let slot = Tier3RunSlot::new();
        let store = Arc::new(ExplorationStore::new());
        let hang = Arc::new(Notify::new());
        let pol = policy();
        slot.start(
            store,
            pol.clone(),
            Arc::new(ReadFacade::default as fn() -> ReadFacade),
            Arc::new(HangTransport(hang.clone())),
            "m",
            Tier::ReadOnly,
            quick_budget(),
            disc(),
            noop_change(),
        )
        .expect("start");

        use hexe_core::apprentice::tier3::ProbeDescriptor;
        use hexe_core::apprentice::tools::SendRequestArgs;
        let desc = ProbeDescriptor::from_send(&SendRequestArgs {
            url: "http://shop.example/cart".into(),
            method: Some("POST".into()),
            headers: Vec::new(),
            body: None,
            body_base64: None,
        });
        let rx = pol.park(&desc);
        assert_eq!(slot.approvals().len(), 1);

        // Stop the run: the parked send is denied, not sent.
        assert!(slot.request_stop());
        assert!(
            rx.await != Ok(Answer::Approved),
            "a stopped run denies the parked send"
        );
        let _ = slot.take_handle().unwrap().await;
    }

    #[test]
    fn change_notifier_fires_on_a_park() {
        // The policy's change notifier (wired to the coalescing notice) fires on
        // a park and on a resolve.
        use hexe_core::apprentice::tier3::ProbeDescriptor;
        use hexe_core::apprentice::tools::SendRequestArgs;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let fired = Arc::new(AtomicUsize::new(0));
        let f2 = fired.clone();
        let pol = AutonomyPolicy::new(AutonomyPosture::default());
        pol.set_change_notifier(Arc::new(move || {
            f2.fetch_add(1, Ordering::SeqCst);
        }));
        let desc = ProbeDescriptor::from_send(&SendRequestArgs {
            url: "http://shop.example/cart".into(),
            method: Some("POST".into()),
            headers: Vec::new(),
            body: None,
            body_base64: None,
        });
        let _rx = pol.park(&desc);
        assert_eq!(fired.load(Ordering::SeqCst), 1, "park fired a notice");
        let id = pol.requests()[0].id;
        pol.deny(id);
        assert_eq!(fired.load(Ordering::SeqCst), 2, "deny fired a notice");
    }
}
