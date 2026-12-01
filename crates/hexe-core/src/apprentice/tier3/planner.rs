//! Apprentice **Tier 3** — the planner stage (one driver round) and the shared
//! stage substrate the planner and the [`worker`](super::worker) build on
//! (`docs/design/apprentice-tier3.md` §1.1/§5, roadmap AT3).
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
//! compaction-tolerant (the worker's intent goes in its *system* message, the
//! other half of the asymmetry — see [`worker`](super::worker)). Pinned by a
//! test on the assembled messages.
//!
//! Confinement (roadmap §3.2, §7.8): the planner runs under [`Role::Planner`],
//! which is offered the read tools plus the planning tools
//! (`set_goals`/`set_constraints`/`add_test_scope`/`record_intent`) and **no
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

use std::sync::Arc;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::apprentice::driver::run::{ModelBody, ModelTransport, TransportError};
use crate::apprentice::driver::sse::{SseItem, SseParser};
use crate::apprentice::driver::wire::{self, Assembler, CallArgs, CallName, Message};
use crate::apprentice::driver::{self};
use crate::apprentice::role::{MemoryMode, Offer, Role};
use crate::apprentice::tier::Tier;
use crate::apprentice::tools::{
    self, AddTestScopeArgs, ApprenticeTools, CanaryArgs, CanaryDigest, ConstraintsReceipt,
    EntitySummary, FactReceipt, FindingReceipt, GetEntityArgs, GoalsReceipt, HistoryDigest,
    InsertionSummary, IntentReceipt, ListPointsArgs, OastArgs, OastDigest, QueryHistoryArgs,
    RecordIntentArgs, ReportFindingArgs, RunToolArgs, RunToolOutcome, ScanArgs, ScanDigest,
    SendOutcome, SendRequestArgs, SetConstraintsArgs, SetGoalsArgs, TestScopeReceipt, ToolError,
    WriteFactArgs,
};
use crate::matcher::TransactionId;

use super::decompose::SeedStore;
use super::gates::check_provenance;
use super::policy::ProbeDescriptor;
use super::store::{ActivityKind, Confidence, ExplorationStore, FactSource, Intent};

// ---------------------------------------------------------------------------
// Stage caps (roadmap §7.3/§7.5: the Tier-3 caps are the source's, kept
// separate from the AP6 conversational caps, not merged with them)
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
/// the MCP server gates a client (roadmap §3.2). A planner-role facade never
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
}

impl<R> Tier3Facade<R> {
    /// A **planner** facade over `inner` (read delegate) and `store`.
    pub fn planner(inner: R, store: Arc<ExplorationStore>) -> Self {
        Self {
            inner,
            seed: Arc::new(SeedStore::new(store)),
            role: Role::Planner,
            intent_id: None,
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
        }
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
        let out = self.inner.send_request(args).await?;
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
        let out = self.inner.run_check(args).await?;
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
        let out = self.inner.run_tool(args).await?;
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
        let out = self.inner.scan(args).await?;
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

    async fn set_goals(&self, args: SetGoalsArgs) -> Result<GoalsReceipt, ToolError> {
        let ids = self.seed.record_goals(&args.goals);
        Ok(GoalsReceipt {
            recorded: ids.len(),
            ids,
        })
    }

    async fn set_constraints(
        &self,
        args: SetConstraintsArgs,
    ) -> Result<ConstraintsReceipt, ToolError> {
        let (recorded, allow, deny) = self.seed.record_constraints(&args.constraints);
        Ok(ConstraintsReceipt {
            recorded,
            allow,
            deny,
        })
    }

    async fn add_test_scope(&self, args: AddTestScopeArgs) -> Result<TestScopeReceipt, ToolError> {
        let (recorded, entries) = self.seed.record_test_scope(&args.scope);
        Ok(TestScopeReceipt { recorded, entries })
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
        // A finding carries a High-confidence observation fact; the `hxfi`
        // finding identity (the "two identities", roadmap §2.0) is bound by the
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
        self.store().log(ActivityKind::FactWritten, &fact.text, &[]);
        Ok(FindingReceipt {
            fact_id: fact.id,
            status: "quarantined".to_owned(),
            provenance: provenance.tag().to_owned(),
        })
    }

    fn role(&self) -> Role {
        self.role
    }
}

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

/// What the orchestrator hands the planner each wake: the pre-fetched situation
/// digest (bounded retrieval, not the raw store).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Situation {
    /// The bounded situation digest (goals, coverage, recent facts, open
    /// intents) the orchestrator built. It is placed in the **user** message.
    pub digest: String,
}

impl Situation {
    /// A situation from a digest string.
    pub fn new(digest: impl Into<String>) -> Self {
        Self {
            digest: digest.into(),
        }
    }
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

/// Runs **one** planner round (roadmap §1.1, AT3): the static planner system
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

    let system = Message::System(driver::prompt::system_prompt(offer));
    let user = Message::User(clamp(situation.digest.trim(), MAX_SITUATION));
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
            Dispatched::OutOfRole => refused_out_of_role = true,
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
/// [`Dispatched::OutOfRole`]. Returns `(what-happened, tool-message-content)`.
pub(crate) async fn dispatch_call<T: ApprenticeTools>(
    facade: &T,
    tier: Tier,
    call: &wire::ToolCall,
) -> Dispatched {
    let (_content, outcome) = dispatch_call_content(facade, tier, call).await;
    outcome
}

/// [`dispatch_call`] that also returns the tool-message content, for the
/// worker's multi-round loop (which must feed results back to the model).
pub(crate) async fn dispatch_call_content<T: ApprenticeTools>(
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
        Situation::new("Open goals: find an IDOR on /api/users. No intents yet. Recent: GET /api/users?id=1 → 200.")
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
        assert!(
            !system.contains("IDOR on /api/users"),
            "situation must not be in the system prompt: {system}"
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
        for want in ["query_history", "record_intent", "set_goals"] {
            assert!(
                names.contains(&want.to_string()),
                "planner wants {want}: {names:?}"
            );
        }
        for forbidden in [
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
}
