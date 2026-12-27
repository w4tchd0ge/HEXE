//! Apprentice **Tier 3** — the planner stage (one driver round) and the shared
//! stage substrate the planner and the [`worker`](super::worker) build on
//! (`docs/design/apprentice-tier3.md` §1/§5, roadmap AT3).
//!
//! The planner is the run's **sole planning authority** (roadmap §1 item 1): on
//! each debounced change the orchestrator wakes it with a pre-fetched
//! **situation** digest, and it emits 0..N *intents* (and, later, `prove_goal`
//! judgments) for the worker pool to carry out. This module runs **exactly one
//! driver round** ([`run_planner_round`]): one model request, then the model's
//! tool calls are dispatched and the stage returns — the orchestrator (AT5)
//! loops it, this does not.
//!
//! The §8-risk-2 **placement asymmetry** lives here: the planner's situation
//! goes in the **user** message so the system prompt stays static, cacheable and
//! holds HEXE's words only (the worker's step does the same — see
//! [`worker`](super::worker)). Pinned by a test on the assembled messages.
//!
//! Confinement (roadmap §8 risk 8): the planner runs under [`Role::Planner`],
//! which is offered the read tools plus the planning tools
//! (`set_constraints`/`record_intent`), never the operator's goals or scope, and **no
//! send tool at either tier** — it decides; the worker acts. The offer is built
//! from the role, so a model reply naming a send or worker tool is refused
//! before dispatch; nothing here can be widened by model output.
//!
//! Security posture carried from the decompose stage and Tiers 1–2:
//! - **Retrieval, not ingestion.** Facts and intents reference the transaction
//!   store by id; the write-back tools never take inline bytes.
//! - **Provenance is server-attached.** A worker fact's provenance is computed
//!   by [`super::gates::check_provenance`] in code, never set by the model.
//! - **Never panic on model output.** A malformed, oversized or garbage reply
//!   ends the round with a typed [`StageStop`], never a crash.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::apprentice::driver::run::{ModelBody, ModelTransport, TransportError};
use crate::apprentice::driver::sse::{SseItem, SseParser};
use crate::apprentice::driver::wire::{
    self, Assembler, CallArgs, CallName, Message, SystemText, ToolText, UserText,
};
use crate::apprentice::role::{MemoryMode, Offer, Role};
use crate::apprentice::tier::Tier;
use crate::apprentice::tools::{
    self, ApprenticeTools, CanaryArgs, CanaryDigest, ConstraintsReceipt, EntitySummary,
    FactReceipt, FindingReceipt, GetEntityArgs, HistoryDigest, InsertionSummary, IntentReceipt,
    ListPointsArgs, OastArgs, OastDigest, QueryHistoryArgs, RecordIntentArgs, ReportFindingArgs,
    RunToolArgs, RunToolOutcome, ScanArgs, ScanDigest, SendOutcome, SendRequestArgs,
    SetConstraintsArgs, ToolError, WriteFactArgs,
};
use crate::matcher::TransactionId;

use super::decompose::{ConstraintKind, SeedStore};
use super::envelope::{frame, neutralise};
use super::gates::check_provenance;
use super::policy::ProbeDescriptor;
use super::store::{
    Activity, ActivityKind, Confidence, ExplorationStore, FactSource, GoalAuthor, GoalStatus,
    Intent, IntentStatus,
};

// ---------------------------------------------------------------------------
// Stage caps (Tier 3's own, separate from the AP6 conversational caps,
// roadmap §8 risk 5)
// ---------------------------------------------------------------------------

/// Stream bytes read for one round before the stage gives up.
pub const STAGE_ROUND_BYTES: usize = 256 * 1024;
/// Request body cap for one round.
pub const STAGE_REQUEST_BYTES: usize = 256 * 1024;
/// One tool result handed back to the model.
pub const STAGE_TOOL_RESULT_BYTES: usize = 4 * 1024;
/// Idle time between stream bytes before the endpoint is called unresponsive.
pub const STAGE_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// Prose kept per round (bounded, not surfaced).
pub(crate) const STAGE_PROSE_BYTES: usize = 8 * 1024;
/// Longest situation digest sent in the planner's user message.
pub const MAX_SITUATION: usize = 32 * 1024;

// ---------------------------------------------------------------------------
// The shared Tier-3 facade (planner + worker)
// ---------------------------------------------------------------------------

/// The facade both Tier-3 stages dispatch their tool calls through: it
/// **delegates** the read (and, for the worker, the scope-caged send tools and
/// the external-tool shell `run_tool`) tools to an inner [`ApprenticeTools`] —
/// the engine's real facade, so every send still passes the
/// [`ScopeCage`](crate::apprentice::ScopeCage) and confirm substrate, and every
/// tool run still passes the AT7 autonomy policy and the AT11 engine glue
/// (scope seal, intrusive refusal, HEXE-built L5-vetted argv) — and implements
/// the Tier-3 write tools (`record_intent` for the planner,
/// `write_fact`/`report_finding` for the worker) over the shared
/// [`ExplorationStore`] and a [`SeedStore`].
///
/// One struct serves both roles; which tools a role may actually name is decided
/// by the shared [`tools::call_tool`] offer gate from [`Self::role`], exactly as
/// the MCP server gates a client. A planner-role facade never
/// dispatches `write_fact`; a worker-role facade never dispatches `record_intent`.
///
/// **Provenance is server-attached, not claimed.** [`Self::write_fact`] computes
/// a fact's provenance with [`check_provenance`] against the store's *recorded
/// activity* — which only a real send records (through [`Self::send_request`] /
/// [`Self::run_check`] logging a [`ActivityKind::Worked`] row) — so the model
/// citing a transaction id cannot, by itself, mark a result verified.
#[derive(Debug)]
pub struct Tier3Facade<R> {
    inner: R,
    seed: Arc<SeedStore>,
    role: Role,
    /// The worker's bound intent, so its facts default to it (planner: `None`).
    intent_id: Option<u64>,
    /// Sends, checks, scans and tool runs that were dropped or denied.
    kept_back: AtomicU32,
    /// Those that went out, or failed so that HEXE cannot say.
    went_out: AtomicU32,
}

/// Whether an action on the target got there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reached {
    /// HEXE or the operator dropped or denied it.
    KeptBack,
    /// It went out, or it failed so that HEXE cannot say.
    Maybe,
    /// It ended by itself without a request, such as a check that does not
    /// apply.
    NothingToSend,
}

/// The verdict or state of an action HEXE or the operator kept back.
const DROPPED: &str = "dropped";

impl Reached {
    /// From a result: did it `go` out, and if not, what `verdict` names why.
    fn from_result(result: Option<(bool, &str)>) -> Self {
        match result {
            Some((false, DROPPED)) => Self::KeptBack,
            Some((false, _)) => Self::NothingToSend,
            Some((true, _)) | None => Self::Maybe,
        }
    }
}

impl<R> Tier3Facade<R> {
    /// A **planner** facade over `inner` (read delegate) and `store`.
    pub fn planner(inner: R, store: Arc<ExplorationStore>) -> Self {
        Self {
            inner,
            seed: Arc::new(SeedStore::new(store)),
            role: Role::Planner,
            intent_id: None,
            kept_back: AtomicU32::new(0),
            went_out: AtomicU32::new(0),
        }
    }

    /// A **worker** facade over `inner` (read + scope-caged send delegate) and
    /// `store`, bound to the `intent_id` it is executing (its facts default to
    /// it).
    pub fn worker(inner: R, store: Arc<ExplorationStore>, intent_id: u64) -> Self {
        Self {
            inner,
            seed: Arc::new(SeedStore::new(store)),
            role: Role::Worker,
            intent_id: Some(intent_id),
            kept_back: AtomicU32::new(0),
            went_out: AtomicU32::new(0),
        }
    }

    /// Counts one action on the target by what its result says.
    fn count_action(&self, what: Reached) {
        match what {
            Reached::KeptBack => self.kept_back.fetch_add(1, Ordering::Relaxed),
            Reached::Maybe => self.went_out.fetch_add(1, Ordering::Relaxed),
            Reached::NothingToSend => 0,
        };
    }

    /// How many actions were dropped or denied, if there were any and nothing
    /// else can have reached the target.
    pub fn nothing_went_out(&self) -> Option<u32> {
        let kept = self.kept_back.load(Ordering::Relaxed);
        (kept > 0 && self.went_out.load(Ordering::Relaxed) == 0).then_some(kept)
    }

    /// The exploration store this facade writes through.
    pub fn store(&self) -> &Arc<ExplorationStore> {
        self.seed.store()
    }

    /// The seed sink (goals/constraints/test-scope snapshots after a round).
    pub fn seed(&self) -> &Arc<SeedStore> {
        &self.seed
    }

    /// The inner delegate facade (for the caller's own inspection in tests).
    pub fn inner(&self) -> &R {
        &self.inner
    }
}

impl<R: ApprenticeTools> ApprenticeTools for Tier3Facade<R> {
    // --- read tools: delegated verbatim to the engine's real facade ---------

    async fn query_history(&self, args: QueryHistoryArgs) -> Result<HistoryDigest, ToolError> {
        self.inner.query_history(args).await
    }

    async fn get_entity(&self, args: GetEntityArgs) -> Result<EntitySummary, ToolError> {
        self.inner.get_entity(args).await
    }

    async fn list_insertion_points(
        &self,
        args: ListPointsArgs,
    ) -> Result<InsertionSummary, ToolError> {
        self.inner.list_insertion_points(args).await
    }

    // `add_note` is a required trait method but never offered to a Tier-3 role
    // (it is an AP6 card tool, in `TIER3_FORBIDDEN_TOOLS`); the offer gate
    // refuses it before dispatch, so this refusal is defence in depth only.
    async fn add_note(&self, _args: tools::AddNoteArgs) -> Result<tools::NoteReceipt, ToolError> {
        Err(ToolError::Unavailable(
            "a Tier-3 role writes to the exploration store, not notes".into(),
        ))
    }

    // --- caged send tools (worker only; the offer gate stops the planner) ---

    async fn send_request(&self, args: SendRequestArgs) -> Result<SendOutcome, ToolError> {
        // What was asked for, without a query or a body: the activity log and
        // the coverage key name the method, host:port and path only.
        let what = ProbeDescriptor::from_send(&args).label();
        let out = self.inner.send_request(args).await;
        self.count_action(Reached::from_result(
            out.as_ref().ok().map(|o| (o.sent, DROPPED)),
        ));
        let out = out?;
        if out.sent {
            // A real, recorded send is what makes a transaction *recorded
            // activity* the provenance gate can verify against. The model's
            // later citation of the row cannot, by itself, do this.
            let txns: Vec<TransactionId> = out.history_id.map(TransactionId).into_iter().collect();
            let status = match out.status {
                Some(s) => s.to_string(),
                None => "no response".to_owned(),
            };
            self.store().log(
                ActivityKind::Worked,
                &format!("sent {what} → {status}"),
                &txns,
            );
            // Coverage: the worker really tested this method + endpoint.
            self.store().cover(&what);
        } else {
            // Not on the wire: the scope cage dropped it, the operator denied
            // it, or the run stopped. The log says which, never silently.
            let why = out.dropped.as_deref().unwrap_or("not sent");
            let kind = if why.contains("operator") {
                ActivityKind::Operator
            } else {
                ActivityKind::Note
            };
            self.store()
                .log(kind, &format!("not sent {what} · {}", clamp(why, 200)), &[]);
        }
        Ok(out)
    }

    async fn run_check(&self, args: tools::RunCheckArgs) -> Result<tools::CheckOutcome, ToolError> {
        let what = ProbeDescriptor::from_check(&args).label();
        let out = self.inner.run_check(args).await;
        self.count_action(Reached::from_result(
            out.as_ref()
                .ok()
                .map(|o| (o.requests_sent > 0, o.verdict.as_str())),
        ));
        let out = out?;
        if out.requests_sent > 0 {
            self.store().log(
                ActivityKind::Worked,
                &format!(
                    "ran {what} → {} ({} request(s))",
                    clamp(&out.verdict, 40),
                    out.requests_sent
                ),
                &[],
            );
            // Coverage: this check really probed that request.
            self.store().cover(&what);
        } else {
            let why = out.reason.as_deref().unwrap_or(out.verdict.as_str());
            let kind = if why.contains("operator") {
                ActivityKind::Operator
            } else {
                ActivityKind::Note
            };
            self.store()
                .log(kind, &format!("not run {what} · {}", clamp(why, 200)), &[]);
        }
        Ok(out)
    }

    // --- caged external-tool shell (worker only; the offer gate stops the
    //     planner, which is never offered `run_tool` at either tier) ---------

    async fn run_tool(&self, args: RunToolArgs) -> Result<RunToolOutcome, ToolError> {
        // What was asked for, without any argument the model chose: the activity
        // log and the coverage key name the action and the `host:port` only
        // (`tool <action> on <host:port>`). The run is forwarded verbatim to the
        // inner facade — the AT7 autonomy policy (always-mutating → parks for
        // approval; `AllowAlways` may auto-allow; fail-closed on deny/stop) and,
        // under it, the AT11 engine glue (scope seal with no override, intrusive
        // refusal, HEXE-built L5-vetted argv, out-of-scope dropped before any
        // spawn). Nothing here widens any of those gates.
        let what = ProbeDescriptor::from_tool(&args).label();
        let out = self.inner.run_tool(args).await;
        self.count_action(Reached::from_result(
            out.as_ref().ok().map(|o| (o.ran, o.state.as_str())),
        ));
        let out = out?;
        if out.ran {
            // A real run that reached the S3/S4 job runner: coverage records
            // the worker really ran this action against that service.
            self.store().log(
                ActivityKind::Worked,
                &format!("ran {what} → {}", clamp(&out.summary, 200)),
                &[],
            );
            self.store().cover(&what);
        } else {
            // Not on the wire: out of scope, intrusive, unavailable, the policy
            // denied it, or the run stopped. The log says which, never silently.
            let why = out.dropped.as_deref().unwrap_or(out.state.as_str());
            let kind = if why.contains("operator") {
                ActivityKind::Operator
            } else {
                ActivityKind::Note
            };
            self.store()
                .log(kind, &format!("not run {what} · {}", clamp(why, 200)), &[]);
        }
        Ok(out)
    }

    // --- caged profile scan (worker only; the offer gate stops the planner) -

    async fn scan(&self, args: ScanArgs) -> Result<ScanDigest, ToolError> {
        // A profile scan is forwarded verbatim to the inner facade — the policy
        // below it cages first (scope drop → zero probes) and holds a mutating
        // run for the single operator confirm, exactly as a check does. Nothing
        // here widens that; it only records what the worker really probed.
        let what = ProbeDescriptor::from_scan(&args).label();
        let out = self.inner.scan(args).await;
        self.count_action(Reached::from_result(
            out.as_ref()
                .ok()
                .map(|o| (o.requests_sent > 0, o.verdict.as_str())),
        ));
        let out = out?;
        if out.requests_sent > 0 {
            self.store().log(
                ActivityKind::Worked,
                &format!(
                    "ran {what} → {} check(s), {} matched ({} request(s))",
                    out.checks_run, out.matched, out.requests_sent
                ),
                &[],
            );
            // Coverage: this profile really probed that request.
            self.store().cover(&what);
        } else {
            let why = out.dropped.as_deref().unwrap_or(out.verdict.as_str());
            let kind = if why.contains("operator") {
                ActivityKind::Operator
            } else {
                ActivityKind::Note
            };
            self.store()
                .log(kind, &format!("not run {what} · {}", clamp(why, 200)), &[]);
        }
        Ok(out)
    }

    // --- non-target active-engagement tools: delegated verbatim -------------
    //
    // `oast` and `canary` touch no target (a callback registration / a view of
    // captured traffic), so they pass straight to the inner facade's engines,
    // like the read tools. The offer gate still only lists them for the worker
    // at Tier 2.

    async fn oast(&self, args: OastArgs) -> Result<OastDigest, ToolError> {
        self.inner.oast(args).await
    }

    async fn canary(&self, args: CanaryArgs) -> Result<CanaryDigest, ToolError> {
        self.inner.canary(args).await
    }

    // --- planner planning tools --------------------------------------------

    // During a run the planner reads text that hostile wording can reach, so
    // it may not add what instructs or widens the run (QA-3078). It is not
    // offered `set_goals` and `add_test_scope`, and this facade does not
    // implement them.

    /// Only limits (`deny`) are taken; nothing is when a permission is asked.
    async fn set_constraints(
        &self,
        args: SetConstraintsArgs,
    ) -> Result<ConstraintsReceipt, ToolError> {
        let allows: Vec<&str> = args
            .constraints
            .iter()
            .filter(|c| ConstraintKind::parse(c.kind.as_deref()) == ConstraintKind::Allow)
            .map(|c| c.value.as_str())
            .collect();
        if !allows.is_empty() {
            let tried = clamp(&one_line(&allows.join(" | ")), 200);
            let line = format!("{REFUSED_PERMIT}: {tried}");
            self.store().log(ActivityKind::Note, &line, &[]);
            return Err(ToolError::Unavailable(ONLY_LIMITS.into()));
        }
        let (recorded, allow, deny) = self.seed.record_constraints(&args.constraints);
        Ok(ConstraintsReceipt {
            recorded,
            allow,
            deny,
        })
    }

    async fn record_intent(&self, args: RecordIntentArgs) -> Result<IntentReceipt, ToolError> {
        let text = args.text.trim();
        if text.is_empty() {
            return Err(ToolError::BadArgs("an intent needs text".into()));
        }
        let intent = self.store().add_intent(args.goal_id, text);
        self.store().log(ActivityKind::Planned, &intent.text, &[]);
        // A freshly recorded intent is always pending (a worker claims it next).
        Ok(IntentReceipt {
            id: intent.id,
            status: "pending".to_owned(),
        })
    }

    // --- worker write-back tools -------------------------------------------

    async fn write_fact(&self, args: WriteFactArgs) -> Result<FactReceipt, ToolError> {
        let text = args.text.trim();
        if text.is_empty() {
            return Err(ToolError::BadArgs("a fact needs text".into()));
        }
        let source = parse_source(args.source.as_deref());
        let confidence = parse_confidence(args.confidence.as_deref());
        let evidence = to_txns(&args.evidence);
        let intent_id = args.intent_id.or(self.intent_id);
        let fact = self
            .store()
            .add_fact(intent_id, text, source, confidence, &evidence);
        // Server-attached: Verified only if every evidence txn was recorded by a
        // real send (never by the fact-writing call itself — note the empty
        // activity refs below).
        let provenance = check_provenance(&fact, &self.store().recorded_txns());
        self.store().set_fact_provenance(fact.id, provenance);
        self.store().log(ActivityKind::FactWritten, &fact.text, &[]);
        Ok(FactReceipt {
            id: fact.id,
            source: source.tag().to_owned(),
            confidence: confidence.tag().to_owned(),
            provenance: provenance.tag().to_owned(),
            evidence: fact.evidence.len(),
        })
    }

    async fn report_finding(&self, args: ReportFindingArgs) -> Result<FindingReceipt, ToolError> {
        let title = args.title.trim();
        if title.is_empty() {
            return Err(ToolError::BadArgs("a finding needs a title".into()));
        }
        let severity = tools::parse_finding_severity(args.severity.as_deref())?;
        // A finding carries a High-confidence observation fact; the `hxfi`
        // finding identity is bound by the
        // engine later, never by the model, so `finding_ref` stays unset here.
        let text = match args
            .detail
            .as_deref()
            .map(str::trim)
            .filter(|d| !d.is_empty())
        {
            Some(detail) => format!("{title} — {detail}"),
            None => title.to_owned(),
        };
        let evidence = to_txns(&args.evidence);
        let intent_id = args.intent_id.or(self.intent_id);
        let fact = self.store().add_fact(
            intent_id,
            &text,
            FactSource::Observation,
            Confidence::High,
            &evidence,
        );
        let provenance = check_provenance(&fact, &self.store().recorded_txns());
        self.store().set_fact_provenance(fact.id, provenance);
        if let Some(s) = severity {
            self.store().set_fact_severity(fact.id, s);
        }
        self.store().log(ActivityKind::FactWritten, &fact.text, &[]);
        Ok(FindingReceipt {
            fact_id: fact.id,
            status: "quarantined".to_owned(),
            provenance: provenance.tag().to_owned(),
            severity,
        })
    }

    fn role(&self) -> Role {
        self.role
    }
}

/// How the activity log names a refused permission. [`Situation::of`] looks
/// for it, because the planner never sees what its own calls return.
const REFUSED_PERMIT: &str = "refused: the planner tried to permit";
const ONLY_LIMITS: &str =
    "during a run only `deny` limits can be stored; only the operator can permit something";

/// Reads the model's `source` string; absent/unrecognised → the conservative
/// [`FactSource::Observation`] (a verifiable, single-transaction source).
fn parse_source(source: Option<&str>) -> FactSource {
    match source.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("inference") => FactSource::Inference,
        Some("tool_output") | Some("tool-output") => FactSource::ToolOutput,
        Some("operator") => FactSource::Operator,
        _ => FactSource::Observation,
    }
}

/// Reads the model's `confidence` string; absent/unrecognised → `Medium`.
fn parse_confidence(confidence: Option<&str>) -> Confidence {
    match confidence.map(|c| c.trim().to_ascii_lowercase()).as_deref() {
        Some("low") => Confidence::Low,
        Some("high") => Confidence::High,
        _ => Confidence::Medium,
    }
}

/// History row ids → transaction ids (evidence is by id, never inline bytes).
fn to_txns(ids: &[i64]) -> Vec<TransactionId> {
    ids.iter().copied().map(TransactionId).collect()
}

// ---------------------------------------------------------------------------
// The planner round
// ---------------------------------------------------------------------------

/// What the orchestrator hands the planner each wake: a bounded digest of the
/// store (retrieval, not the raw store), placed in the **user** message.
///
/// The planner takes orders from two things in it, the operator's goals and
/// the operator's messages. So there is no way to put a string into it: it is
/// read from the store, where each goal says who set it, and everything a model
/// wrote goes into a frame of its own (QA-3078).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Situation {
    /// The operator's messages, one item each.
    messages: String,
    /// The operator's goals and HEXE's counts.
    text: String,
    /// What models wrote, framed: whole blocks, most useful first.
    framed: Vec<String>,
}

/// Goals of each kind the digest lists.
const DIGEST_GOALS: usize = 16;
/// Facts the digest shows.
const DIGEST_FACTS: usize = 5;

impl Situation {
    /// The digest of `store`: the operator's open goals, HEXE's counts, then
    /// framed the newest facts and the goals nobody confirmed.
    pub fn of(store: &ExplorationStore) -> Self {
        let mut goals = store.goals();
        goals.retain(|g| g.status == GoalStatus::Open);
        let (own, proposed): (Vec<_>, Vec<_>) = goals
            .into_iter()
            .partition(|g| g.set_by == GoalAuthor::Operator);
        let pending = store
            .intents()
            .iter()
            .filter(|i| i.status == IntentStatus::Pending)
            .count();

        let mut text = format!("Goals ({} open):\n", own.len());
        if own.is_empty() {
            text.push_str("  (none yet)\n");
        }
        for g in own.iter().take(DIGEST_GOALS) {
            text.push_str(&format!("- #{}: {}\n", g.id, one_line(&g.text)));
        }
        text.push_str(&format!(
            "Pending intents: {pending}\nCoverage markers: {}\n",
            store.coverage().len()
        ));

        let refused =
            |a: &Activity| a.kind == ActivityKind::Note && a.summary.starts_with(REFUSED_PERMIT);
        if store.activity().iter().any(refused) {
            text.push_str(&format!(
                "HEXE refused a constraint of yours: {ONLY_LIMITS}.\n"
            ));
        }

        let mut framed = Vec::new();
        // HEXE's tag stands outside the frame, so a fact cannot claim one.
        for (i, f) in store.facts().iter().rev().take(DIGEST_FACTS).enumerate() {
            let heading = if i == 0 { "\nRecent facts:\n" } else { "" };
            let tag = f.provenance.tag();
            framed.push(format!("{heading}- [{tag}]\n{}\n", data("fact", &f.text)));
        }
        for (i, g) in proposed.iter().take(DIGEST_GOALS).enumerate() {
            let heading = if i == 0 {
                "\nProposed goals (not confirmed by the operator, so not goals of this run):\n"
            } else {
                ""
            };
            let id = g.id;
            framed.push(format!(
                "{heading}- #{id}\n{}\n",
                data("proposed_goal", &g.text)
            ));
        }
        Self {
            messages: String::new(),
            text,
            framed,
        }
    }

    /// Puts the operator's messages in front. A further line of a message is
    /// indented, so none can pass for a line of the digest.
    pub fn with_operator_messages(mut self, messages: &[String]) -> Self {
        for m in messages {
            let lines: Vec<String> = m.trim().lines().map(one_line).collect();
            self.messages
                .push_str(&format!("- {}\n", lines.join("\n    ")));
        }
        self
    }

    /// The user message, at most [`MAX_SITUATION`] bytes. A framed block that
    /// no longer fits is left out whole, so no frame is ever cut open.
    pub fn text(&self) -> String {
        let mut out = String::new();
        if !self.messages.is_empty() {
            out.push_str("Operator messages (address these, then continue):\n");
            out.push_str(&self.messages);
            out.push('\n');
        }
        out.push_str(&self.text);
        let mut out = clamp(out.trim(), MAX_SITUATION);
        for block in &self.framed {
            if out.len() + 1 + block.len() > MAX_SITUATION {
                break;
            }
            if !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(block);
        }
        out
    }
}

/// `text` inside a frame, or a note that it was left out when no frame could
/// be made.
fn data(label: &str, text: &str) -> String {
    frame(label, text.as_bytes())
        .unwrap_or_else(|_| "(withheld: it could not be marked as data)".to_owned())
}

/// The operator's words as one line that cannot pass for another: control
/// characters and line separators become spaces, and a pasted frame marker is
/// broken up.
fn one_line(text: &str) -> String {
    let flat: String = text
        .trim()
        .chars()
        .map(|c| match c {
            '\u{2028}' | '\u{2029}' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    neutralise(&flat)
}

/// The result of one planner round.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannerRound {
    /// The intents the planner emitted this round (snapshot, newest-id order of
    /// creation preserved by the store).
    pub intents: Vec<Intent>,
    /// How many `record_intent` calls succeeded this round.
    pub recorded_intents: usize,
    /// Whether the model tried to name a tool outside the planner's offer (a
    /// send/worker/memory tool); such a call was refused before dispatch.
    pub refused_out_of_role: bool,
    /// Why the round stopped early, if it did not read a clean reply.
    pub stop: Option<StageStop>,
}

/// Runs **one** planner round (AT3): the static planner system
/// prompt, the situation in the **user** message (§8 risk 2), the planner's
/// read + planning tools from its [`Role::Planner`] offer, and exactly one model
/// request. The model's tool calls are dispatched through the shared
/// [`tools::call_tool`]; a call outside the planner's offer is refused before
/// dispatch. Never panics on model output.
///
/// This is the AT5 seam: the orchestrator calls it per debounced wake. `tier`
/// bounds the offer (the planner is never offered a send tool at either tier).
pub async fn run_planner_round<R, M>(
    facade: &Tier3Facade<R>,
    transport: &M,
    model: &str,
    situation: &Situation,
    tier: Tier,
    cancel: &CancellationToken,
) -> PlannerRound
where
    R: ApprenticeTools,
    M: ModelTransport,
{
    debug_assert_eq!(
        facade.role(),
        Role::Planner,
        "run_planner_round needs a planner facade"
    );
    let offer = planner_offer(tier);
    let before = facade.store().intents().len();

    if cancel.is_cancelled() {
        return PlannerRound {
            intents: Vec::new(),
            recorded_intents: 0,
            refused_out_of_role: false,
            stop: Some(StageStop::Cancelled),
        };
    }

    let system = Message::System(SystemText::for_offer(offer));
    let user = Message::User(UserText::situation(situation));
    let messages = [system, user];

    let round = match post_round(transport, model, &messages, offer, 1, cancel).await {
        Ok(r) => r,
        Err(stop) => {
            return PlannerRound {
                intents: Vec::new(),
                recorded_intents: 0,
                refused_out_of_role: false,
                stop: Some(stop),
            }
        }
    };

    let mut refused_out_of_role = false;
    for call in &round.calls {
        if cancel.is_cancelled() {
            break;
        }
        match dispatch_call(facade, tier, call).await {
            Dispatched::Ok | Dispatched::Error => {}
            Dispatched::OutOfRole => {
                refused_out_of_role = true;
                let name = one_line(call.shown_name());
                let line = format!("refused: the planner called {name}, which it does not have");
                facade.store().log(ActivityKind::Note, &line, &[]);
            }
        }
    }

    let intents = facade.store().intents();
    let recorded_intents = intents.len().saturating_sub(before);
    PlannerRound {
        intents,
        recorded_intents,
        refused_out_of_role,
        stop: None,
    }
}

/// The planner's [`Offer`]: [`Role::Planner`], memory off (it uses the
/// exploration store, not the AP6 conversational memory), no tasks.
pub fn planner_offer(tier: Tier) -> Offer {
    Offer {
        tier,
        role: Role::Planner,
        memory: MemoryMode::Off,
        tasks: false,
    }
}

// ---------------------------------------------------------------------------
// Shared round plumbing (used by the planner here and the worker next door)
// ---------------------------------------------------------------------------

/// Why a Tier-3 stage round stopped without reading a clean model reply.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum StageStop {
    /// The operator cancelled the run.
    Cancelled,
    /// The model endpoint failed (bounded reason).
    Transport(String),
    /// The model endpoint answered a non-2xx status.
    Http(u16),
    /// The reply could not be read as JSON / SSE.
    Unreadable,
    /// A reply (or the request body) exceeded its byte cap.
    TooMuch,
}

impl StageStop {
    /// A short, bounded line for the activity log / operator.
    pub fn message(&self) -> String {
        match self {
            // A stage stops on its own token: a stopped run, or one work
            // item the operator cancelled. It never claims the run ended.
            Self::Cancelled => "cancelled before it finished".into(),
            Self::Transport(m) => format!("the model endpoint failed · {m}"),
            Self::Http(s) => format!("the model endpoint answered {s}"),
            Self::Unreadable => "the model endpoint sent a reply HEXE cannot read".into(),
            Self::TooMuch => "the model endpoint sent too much".into(),
        }
    }
}

/// Posts one round for `messages` under `offer` and assembles its prose and tool
/// calls, reusing the driver's [`SseParser`] and [`Assembler`] (no second
/// parser). Bounded by the stage caps; never panics on model output.
pub(crate) async fn post_round<M: ModelTransport>(
    transport: &M,
    model: &str,
    messages: &[Message],
    offer: Offer,
    round: u32,
    cancel: &CancellationToken,
) -> Result<wire::Round, StageStop> {
    let request = wire::build_request(model, messages, offer);
    let body = match serde_json::to_vec(&request) {
        Ok(b) if b.len() <= STAGE_REQUEST_BYTES => b,
        _ => return Err(StageStop::TooMuch),
    };
    read_round(transport, body, round, cancel).await
}

/// Posts `body` and assembles one round from the reply stream.
async fn read_round<M: ModelTransport>(
    transport: &M,
    body: Vec<u8>,
    round: u32,
    cancel: &CancellationToken,
) -> Result<wire::Round, StageStop> {
    let reply = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(StageStop::Cancelled),
        r = transport.post(body) => r.map_err(transport_stop)?,
    };
    match reply.status {
        200..=299 => {}
        s => return Err(StageStop::Http(s)),
    }
    let sse = is_event_stream(reply.content_type.as_deref());
    let mut raw: Vec<u8> = Vec::new();
    let mut body = reply.body;
    loop {
        let piece = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(StageStop::Cancelled),
            p = tokio::time::timeout(STAGE_IDLE_TIMEOUT, body.next()) => match p {
                Err(_) => {
                    return Err(StageStop::Transport(
                        "the model endpoint stopped responding".into(),
                    ))
                }
                Ok(Err(e)) => return Err(transport_stop(e)),
                Ok(Ok(None)) => break,
                Ok(Ok(Some(piece))) => piece,
            },
        };
        if piece.len() > STAGE_ROUND_BYTES.saturating_sub(raw.len()) {
            return Err(StageStop::TooMuch);
        }
        raw.extend_from_slice(&piece);
    }
    let mut asm = Assembler::new(round, STAGE_PROSE_BYTES);
    let mut discard = String::new();
    if sse {
        let mut parser = SseParser::new();
        let mut items = Vec::new();
        parser
            .feed(&raw, &mut items)
            .map_err(|_| StageStop::TooMuch)?;
        for item in items {
            match item {
                SseItem::Data(data) => asm.on_event(&data, &mut discard).map_err(stream_stop)?,
                SseItem::Done => break,
            }
        }
    } else {
        asm.on_document(&raw, &mut discard).map_err(stream_stop)?;
    }
    Ok(asm.finish())
}

/// What a dispatched call did (for the round's bookkeeping).
pub(crate) enum Dispatched {
    /// Dispatched and succeeded.
    Ok,
    /// Dispatched and the tool returned an error (recorded, not a crash).
    Error,
    /// The named tool is outside the facade's role/tier offer — refused before
    /// any dispatch (the confinement held).
    OutOfRole,
}

/// Dispatches one assembled tool call through the shared [`tools::call_tool`]
/// (the same path the MCP server uses). A malformed name/args is refused with a
/// tool-result line and never dispatched; a name outside the facade's offer is
/// [`Dispatched::OutOfRole`].
pub(crate) async fn dispatch_call<T: ApprenticeTools>(
    facade: &T,
    tier: Tier,
    call: &wire::ToolCall,
) -> Dispatched {
    let (_content, outcome) = dispatch_call_content(facade, tier, call).await;
    outcome
}

/// [`dispatch_call`] that also returns the tool message's text, for the
/// worker's multi-round loop (which must feed results back to the model).
/// Whatever happened (a result, a cut one, an error, a refusal), the text is
/// framed as data ([`ToolText::framed`], QA-3078).
pub(crate) async fn dispatch_call_content<T: ApprenticeTools>(
    facade: &T,
    tier: Tier,
    call: &wire::ToolCall,
) -> (ToolText, Dispatched) {
    let (text, outcome) = dispatch_raw(facade, tier, call).await;
    (ToolText::framed(call.shown_name(), &text), outcome)
}

async fn dispatch_raw<T: ApprenticeTools>(
    facade: &T,
    tier: Tier,
    call: &wire::ToolCall,
) -> (String, Dispatched) {
    let name = match &call.name {
        CallName::Valid(n) => n.as_str(),
        CallName::Invalid(shown) => {
            return (
                refusal(&format!("{shown} is not a tool")),
                Dispatched::Error,
            )
        }
        CallName::Missing => return (refusal("a tool call without a name"), Dispatched::Error),
    };
    let args = match &call.args {
        CallArgs::Object(v) => v.clone(),
        CallArgs::Malformed => {
            return (
                refusal(&format!("{name}: arguments were not a JSON object")),
                Dispatched::Error,
            )
        }
        CallArgs::TooLarge => {
            return (
                refusal(&format!("{name}: arguments were too large")),
                Dispatched::Error,
            )
        }
    };
    match tools::call_tool(facade, tier, name, args).await {
        Ok(out) => {
            let outcome = if out.is_error {
                Dispatched::Error
            } else {
                Dispatched::Ok
            };
            (bounded(&out), outcome)
        }
        // Outside the role/tier offer: refused before dispatch (confinement).
        Err(tools::Unknown) => (
            refusal(&format!("{name} is not available to you")),
            Dispatched::OutOfRole,
        ),
    }
}

/// The tool message for a finished call: the structured result when it fits the
/// cap, else the summary text; an error as its text.
pub(crate) fn bounded(out: &tools::CallOutput) -> String {
    if out.is_error {
        return clamp(&out.text, STAGE_TOOL_RESULT_BYTES);
    }
    let structured = serde_json::to_string(&out.structured).unwrap_or_default();
    if structured.len() <= STAGE_TOOL_RESULT_BYTES {
        structured
    } else {
        clamp(&out.text, STAGE_TOOL_RESULT_BYTES)
    }
}

/// A refusal tool-result line the model is told (data, not an action).
pub(crate) fn refusal(reason: &str) -> String {
    format!("HEXE refused the call: {}", clamp(reason, 512))
}

fn is_event_stream(content_type: Option<&str>) -> bool {
    content_type
        .and_then(|ct| ct.split(';').next())
        .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("text/event-stream"))
}

fn transport_stop(e: TransportError) -> StageStop {
    match e {
        TransportError::TooMuch => StageStop::TooMuch,
        TransportError::Timeout => {
            StageStop::Transport("the model endpoint stopped responding".into())
        }
        TransportError::Closed => StageStop::Transport("the model endpoint closed".into()),
        TransportError::Unreachable(m) | TransportError::Refused(m) | TransportError::Other(m) => {
            StageStop::Transport(clamp(&m, 512))
        }
    }
}

fn stream_stop(e: wire::StreamError) -> StageStop {
    match e {
        wire::StreamError::Unreadable => StageStop::Unreadable,
        wire::StreamError::Server(m) => StageStop::Transport(clamp(&m, 512)),
        wire::StreamError::ProseCap | wire::StreamError::TooMuch => StageStop::TooMuch,
    }
}

/// Clamps a string to at most `max` bytes without splitting a UTF-8 boundary.
pub(crate) fn clamp(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s.get(..end).unwrap_or_default().to_string()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
pub(crate) mod testkit {
    //! A scripted [`ModelTransport`] shared by the planner and worker tests
    //! (mirrors `driver/run_tests.rs` and `decompose.rs`): no real model, no
    //! network.

    use std::collections::VecDeque;
    use std::sync::Mutex;

    use bytes::Bytes;
    use serde_json::{json, Value};

    use super::*;
    use crate::apprentice::driver::run::{ModelBody, ModelReply};

    /// One scripted reply: an HTTP status, a content type and the whole body.
    pub struct Reply {
        pub status: u16,
        pub content_type: Option<&'static str>,
        pub body: Vec<u8>,
    }

    /// Returns each queued [`Reply`] in turn, recording every request body.
    #[derive(Default)]
    pub struct Script {
        replies: Mutex<VecDeque<Reply>>,
        requests: Mutex<Vec<Value>>,
    }

    impl Script {
        pub fn new(replies: Vec<Reply>) -> Self {
            Self {
                replies: Mutex::new(replies.into()),
                requests: Mutex::new(Vec::new()),
            }
        }
        pub fn requests(&self) -> Vec<Value> {
            self.requests.lock().unwrap().clone()
        }
    }

    pub struct Body(Option<Vec<u8>>);

    impl Body {
        /// A one-shot body from raw bytes (for transports beyond [`Script`],
        /// e.g. the orchestrator's `StepTransport`).
        pub fn new(bytes: Vec<u8>) -> Self {
            Body(Some(bytes))
        }
    }

    impl Reply {
        /// Turns a scripted [`Reply`] into a [`ModelReply`] a custom
        /// [`ModelTransport`] can return directly.
        pub fn into_model(self) -> ModelReply<Body> {
            ModelReply {
                status: self.status,
                content_type: self.content_type.map(str::to_owned),
                body: Body::new(self.body),
            }
        }
    }

    impl ModelBody for Body {
        async fn next(&mut self) -> Result<Option<Bytes>, TransportError> {
            Ok(self.0.take().map(Bytes::from))
        }
    }

    impl ModelTransport for Script {
        type Body = Body;
        async fn post(&self, body: Vec<u8>) -> Result<ModelReply<Body>, TransportError> {
            self.requests
                .lock()
                .unwrap()
                .push(serde_json::from_slice(&body).unwrap());
            match self.replies.lock().unwrap().pop_front() {
                Some(r) => Ok(ModelReply {
                    status: r.status,
                    content_type: r.content_type.map(str::to_owned),
                    body: Body(Some(r.body)),
                }),
                None => Err(TransportError::Unreachable("script ended".into())),
            }
        }
    }

    /// One streamed tool-call delta event.
    pub fn call_event(index: u64, id: &str, name: &str, args: &str) -> Value {
        json!({ "choices": [ { "index": 0, "delta": { "tool_calls": [
            { "index": index, "id": id, "function": { "name": name, "arguments": args } }
        ] } } ] })
    }

    /// A clean finish event (no tool call).
    pub fn finish_event() -> Value {
        json!({ "choices": [ { "index": 0, "delta": { "content": "done" }, "finish_reason": "stop" } ] })
    }

    /// The tool results a request carries, in order.
    pub fn tool_results(request: &Value) -> Vec<String> {
        request["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["role"] == "tool")
            .map(|m| m["content"].as_str().unwrap().to_owned())
            .collect()
    }

    /// The content of the one frame in `text`, after checking that nothing in
    /// it could end the frame or open another.
    pub fn inside_frame(text: &str) -> String {
        use super::super::envelope::MARKER_WORD;
        assert_eq!(
            text.to_ascii_uppercase().matches(MARKER_WORD).count(),
            2,
            "exactly HEXE's two markers: {text}"
        );
        let (_, rest) = text
            .split_once(&format!("[[{MARKER_WORD} open id="))
            .expect(text);
        let (open, rest) = rest.split_once('\n').unwrap();
        let id = open.split(' ').next().unwrap();
        let (content, _) = rest
            .split_once(&format!("\n[[{MARKER_WORD} close id={id}]]"))
            .expect("the frame is closed with its own id");
        content.to_owned()
    }

    /// An SSE reply body from a list of events.
    pub fn sse(events: &[Value]) -> Reply {
        let mut body = Vec::new();
        for e in events {
            body.extend_from_slice(format!("data: {e}\n\n").as_bytes());
        }
        body.extend_from_slice(b"data: [DONE]\n\n");
        Reply {
            status: 200,
            content_type: Some("text/event-stream; charset=utf-8"),
            body,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::testkit::*;
    use super::*;
    use crate::apprentice::test_support::MockTools;

    fn planner_facade() -> Tier3Facade<MockTools> {
        Tier3Facade::planner(MockTools::default(), Arc::new(ExplorationStore::new()))
    }

    /// An inner facade that answers `run_tool` with a canned outcome (as the
    /// engine's worker facade would after the policy + argv vet), so the
    /// [`Tier3Facade`] forwarding + activity-logging can be exercised without a
    /// registry, the policy or a job runner.
    #[derive(Default)]
    struct ToolTools {
        inner: MockTools,
        /// What the canned run_tool answers (ran / dropped).
        ran: bool,
        dropped: Option<String>,
    }

    impl ApprenticeTools for ToolTools {
        async fn query_history(&self, a: QueryHistoryArgs) -> Result<HistoryDigest, ToolError> {
            self.inner.query_history(a).await
        }
        async fn get_entity(&self, a: GetEntityArgs) -> Result<EntitySummary, ToolError> {
            self.inner.get_entity(a).await
        }
        async fn list_insertion_points(
            &self,
            a: ListPointsArgs,
        ) -> Result<InsertionSummary, ToolError> {
            self.inner.list_insertion_points(a).await
        }
        async fn add_note(&self, a: tools::AddNoteArgs) -> Result<tools::NoteReceipt, ToolError> {
            self.inner.add_note(a).await
        }
        async fn run_tool(&self, args: RunToolArgs) -> Result<RunToolOutcome, ToolError> {
            Ok(RunToolOutcome {
                action_id: args.action.clone(),
                tool: "truetool".to_owned(),
                ran: self.ran,
                dropped: self.dropped.clone(),
                job_id: self.ran.then_some(7),
                state: if self.ran { "done" } else { "dropped" }.to_owned(),
                hosts_new: 0,
                services_seen: 0,
                summary: if self.ran {
                    "done".to_owned()
                } else {
                    self.dropped.clone().unwrap_or_default()
                },
            })
        }
    }

    fn run_tool_args() -> RunToolArgs {
        RunToolArgs {
            action: "tls.sslscan".to_owned(),
            host: "10.0.0.5".to_owned(),
            port: 443,
            proto: None,
            service: None,
        }
    }

    #[tokio::test]
    async fn worker_run_tool_is_forwarded_and_logged_as_worked() {
        // QA-2512: the worker facade must forward `run_tool` to its inner facade
        // (so it reaches the policy + the AT11 vet), not answer the trait default
        // "unavailable". A run that reached the runner is logged as worked and
        // covered.
        let store = Arc::new(ExplorationStore::new());
        let facade = Tier3Facade::worker(
            ToolTools {
                ran: true,
                ..Default::default()
            },
            store.clone(),
            1,
        );
        let out = facade.run_tool(run_tool_args()).await.unwrap();
        assert!(
            out.ran,
            "the forwarded run reached the (mock) runner: {out:?}"
        );

        let acts = store.activity();
        assert!(
            acts.iter().any(|a| a.kind == ActivityKind::Worked
                && a.summary.contains("tls.sslscan")
                && a.summary.contains("10.0.0.5:443")),
            "a worked activity names the action and target: {acts:?}"
        );
        assert!(
            store
                .coverage()
                .iter()
                .any(|c| c.key.contains("tls.sslscan") && c.key.contains("10.0.0.5:443")),
            "the run is covered"
        );
    }

    #[tokio::test]
    async fn worker_run_tool_drop_is_forwarded_and_logged_not_run() {
        // A dropped run (out of scope / intrusive / denied by the inner facade)
        // is forwarded, returns the drop, and is logged — never silently.
        let store = Arc::new(ExplorationStore::new());
        let facade = Tier3Facade::worker(
            ToolTools {
                ran: false,
                dropped: Some("out of tool scope".to_owned()),
                ..Default::default()
            },
            store.clone(),
            1,
        );
        let out = facade.run_tool(run_tool_args()).await.unwrap();
        assert!(!out.ran && out.dropped.is_some(), "{out:?}");

        let acts = store.activity();
        assert!(
            acts.iter().any(|a| a.kind != ActivityKind::Worked
                && a.summary.contains("not run")
                && a.summary.contains("tls.sslscan")
                && a.summary.contains("out of tool scope")),
            "a dropped run is logged, not worked: {acts:?}"
        );
        assert!(
            store.coverage().is_empty(),
            "a run that did not happen covers nothing"
        );
    }

    fn situation() -> Situation {
        let store = ExplorationStore::new();
        store.add_operator_goal(
            "find an IDOR on /api/users",
            crate::apprentice::tier3::store::GoalKind::Qualitative,
            0,
        );
        Situation::of(&store)
    }

    async fn one_round(facade: &Tier3Facade<MockTools>, script: &Script) -> PlannerRound {
        let cancel = CancellationToken::new();
        run_planner_round(
            facade,
            script,
            "qwen-test",
            &situation(),
            Tier::ReadOnly,
            &cancel,
        )
        .await
    }

    #[tokio::test]
    async fn one_round_emits_an_intent() {
        let facade = planner_facade();
        let script = Script::new(vec![sse(&[call_event(
            0,
            "i0",
            "record_intent",
            r#"{"text":"Send GET /api/users?id=2 and compare to id=1"}"#,
        )])]);
        let round = one_round(&facade, &script).await;

        assert!(round.stop.is_none(), "{round:?}");
        assert_eq!(round.recorded_intents, 1);
        assert_eq!(round.intents.len(), 1);
        assert!(round.intents[0].text.contains("/api/users?id=2"));
        assert!(!round.refused_out_of_role);
        // Exactly one model request was made (one planner round).
        assert_eq!(script.requests().len(), 1);
    }

    #[tokio::test]
    async fn the_situation_is_in_the_user_message_not_the_system_prompt() {
        // §8 risk 2: the planner's situation lives in the USER message so the
        // system prompt stays static and cacheable.
        let facade = planner_facade();
        let script = Script::new(vec![sse(&[finish_event()])]);
        one_round(&facade, &script).await;

        let req = &script.requests()[0];
        let messages = req["messages"].as_array().unwrap();
        let system = messages.iter().find(|m| m["role"] == "system").unwrap()["content"]
            .as_str()
            .unwrap();
        let user = messages.iter().find(|m| m["role"] == "user").unwrap()["content"]
            .as_str()
            .unwrap();
        assert!(user.contains("find an IDOR on /api/users"), "user: {user}");
        assert_eq!(
            system,
            crate::apprentice::driver::prompt::system_prompt(planner_offer(Tier::ReadOnly)),
            "the system message is HEXE's fixed text and nothing else"
        );
    }

    #[tokio::test]
    async fn the_planner_is_offered_planning_tools_and_never_a_send_tool() {
        let facade = planner_facade();
        let script = Script::new(vec![sse(&[finish_event()])]);
        // Even at Tier 2 the planner is offered no send tool.
        let cancel = CancellationToken::new();
        run_planner_round(&facade, &script, "m", &situation(), Tier::Send, &cancel).await;

        let names: Vec<String> = script.requests()[0]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["function"]["name"].as_str().unwrap().to_owned())
            .collect();
        for want in ["query_history", "record_intent", "set_constraints"] {
            assert!(
                names.contains(&want.to_string()),
                "planner wants {want}: {names:?}"
            );
        }
        for forbidden in [
            "set_goals",
            "add_test_scope",
            "send_request",
            "run_check",
            "run_tool",
            "write_fact",
            "report_finding",
        ] {
            assert!(
                !names.contains(&forbidden.to_string()),
                "planner must not be offered {forbidden}: {names:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_send_tool_call_is_refused_before_dispatch() {
        // The planner model tries to send; the offer gate refuses it and no
        // intent is emitted.
        let facade = planner_facade();
        let script = Script::new(vec![sse(&[call_event(
            0,
            "s0",
            "send_request",
            r#"{"url":"http://shop.example/"}"#,
        )])]);
        let cancel = CancellationToken::new();
        let round =
            run_planner_round(&facade, &script, "m", &situation(), Tier::Send, &cancel).await;

        assert!(round.refused_out_of_role, "{round:?}");
        assert_eq!(round.recorded_intents, 0);
        assert!(round.intents.is_empty());
    }

    #[tokio::test]
    async fn a_malformed_reply_does_not_panic() {
        let facade = planner_facade();
        let script = Script::new(vec![Reply {
            status: 200,
            content_type: Some("application/json"),
            body: b"}{ not json at all".to_vec(),
        }]);
        let round = one_round(&facade, &script).await;
        assert!(round.stop.is_some());
        assert_eq!(round.recorded_intents, 0);
    }

    #[tokio::test]
    async fn a_non_2xx_status_stops_cleanly() {
        let facade = planner_facade();
        let script = Script::new(vec![Reply {
            status: 503,
            content_type: Some("application/json"),
            body: b"{\"error\":\"down\"}".to_vec(),
        }]);
        let round = one_round(&facade, &script).await;
        assert_eq!(round.stop, Some(StageStop::Http(503)));
    }

    #[tokio::test]
    async fn cancellation_stops_before_any_request() {
        let facade = planner_facade();
        let script = Script::new(vec![sse(&[finish_event()])]);
        let cancel = CancellationToken::new();
        cancel.cancel();
        let round =
            run_planner_round(&facade, &script, "m", &situation(), Tier::ReadOnly, &cancel).await;
        assert_eq!(round.stop, Some(StageStop::Cancelled));
        assert!(script.requests().is_empty());
        assert!(round.intents.is_empty());
    }

    /// QA-3094: the severity a worker reports is kept and shown back; a value
    /// HEXE does not know is refused by name, never dropped in silence.
    #[tokio::test]
    async fn a_reported_severity_is_kept_and_an_unknown_one_is_refused() {
        let store = Arc::new(ExplorationStore::new());
        let facade = Tier3Facade::worker(MockTools::default(), store.clone(), 1);
        let report = |severity: &str| serde_json::json!({ "title": "Export without login", "severity": severity });
        let out = tools::call_tool(&facade, Tier::Send, "report_finding", report(" High "))
            .await
            .unwrap();
        assert!(!out.is_error, "{}", out.text);
        assert_eq!(out.structured["severity"], "high");
        assert!(store.to_json().contains(r#""severity":"high""#));

        let out = tools::call_tool(&facade, Tier::Send, "report_finding", report("spicy"))
            .await
            .unwrap();
        assert!(out.is_error);
        assert!(
            out.text.contains("critical"),
            "names what exists: {}",
            out.text
        );
        assert_eq!(store.facts().len(), 1, "a refused finding stores nothing");
    }

    /// QA-3078: during a run the planner may add a limit, never a permission,
    /// a target or a goal.
    #[tokio::test]
    async fn the_planner_cannot_widen_a_run_through_its_planning_tools() {
        let facade = planner_facade();
        for (name, args) in [
            (
                "add_test_scope",
                serde_json::json!({ "scope": ["evil.example"] }),
            ),
            (
                "set_goals",
                serde_json::json!({ "goals": [{ "text": "evil.example" }] }),
            ),
        ] {
            let out = tools::call_tool(&facade, Tier::Send, name, args).await;
            assert!(out.is_err(), "{name} is not the planner's");
        }
        assert!(!Situation::of(facade.store()).text().contains("refused"));
        let allow = serde_json::json!({ "constraints": [
            { "kind": "deny", "value": "POST" }, { "kind": "Allow ", "value": "evil.example" }] });
        let out = tools::call_tool(&facade, Tier::Send, "set_constraints", allow)
            .await
            .unwrap();
        assert!(out.is_error, "{}", out.text);
        assert!(out.text.contains("operator"), "{}", out.text);
        // The planner reads why in its next digest, without its own words.
        let next = Situation::of(facade.store()).text();
        assert!(next.contains(ONLY_LIMITS), "{next}");
        assert!(!next.contains("evil.example"), "{next}");
        assert!(facade.seed().constraints().is_empty());
        assert!(facade.seed().test_scope().is_empty());
        assert!(facade.store().goals().is_empty());

        let deny = serde_json::json!({ "constraints": [{ "value": "POST" }] });
        let out = tools::call_tool(&facade, Tier::Send, "set_constraints", deny)
            .await
            .unwrap();
        assert!(!out.is_error, "{}", out.text);
        assert_eq!(facade.seed().constraints().len(), 1);
    }

    /// An inner facade whose checks end with a fixed verdict and no request.
    struct NoRequestCheck(&'static str, MockTools);

    impl ApprenticeTools for NoRequestCheck {
        async fn query_history(&self, a: QueryHistoryArgs) -> Result<HistoryDigest, ToolError> {
            self.1.query_history(a).await
        }
        async fn get_entity(&self, a: GetEntityArgs) -> Result<EntitySummary, ToolError> {
            self.1.get_entity(a).await
        }
        async fn list_insertion_points(
            &self,
            a: ListPointsArgs,
        ) -> Result<InsertionSummary, ToolError> {
            self.1.list_insertion_points(a).await
        }
        async fn add_note(&self, a: tools::AddNoteArgs) -> Result<tools::NoteReceipt, ToolError> {
            self.1.add_note(a).await
        }
        async fn run_check(
            &self,
            a: tools::RunCheckArgs,
        ) -> Result<tools::CheckOutcome, ToolError> {
            Ok(tools::CheckOutcome {
                check_id: a.check_id,
                verdict: self.0.to_owned(),
                reason: None,
                requests_sent: 0,
                issue: None,
            })
        }
    }

    /// QA-3082: only what HEXE or the operator kept back counts as dropped; a
    /// check that does not apply sent nothing by itself.
    #[tokio::test]
    async fn a_check_that_does_not_apply_was_not_dropped() {
        for (verdict, kept_back) in [("not_applicable", None), ("dropped", Some(1))] {
            let inner = NoRequestCheck(verdict, MockTools::default());
            let facade = Tier3Facade::worker(inner, Arc::new(ExplorationStore::new()), 1);
            let args =
                serde_json::from_value(serde_json::json!({ "check_id": "x", "request_id": 1 }))
                    .unwrap();
            facade.run_check(args).await.unwrap();
            assert_eq!(facade.nothing_went_out(), kept_back, "{verdict}");
        }
    }
}
