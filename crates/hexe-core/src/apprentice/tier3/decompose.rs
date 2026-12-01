//! Apprentice **Tier 3** — the goal-decomposition / task-seeding stage
//! (`docs/design/apprentice-tier3.md` §2.1/§2.2, roadmap AT4).
//!
//! This is the **setup** stage: it turns an operator's authorized goal into
//! seeded planning state — verifiable **goals**, operation **constraints**
//! (allow/deny) and an explicit, minimal **test scope** — *before anything
//! runs*. It calls the model in a short, bounded loop
//! ([`DECOMPOSE_MAX_ROUNDS`], the §2.2 "~8 turns") over a strictly confined
//! toolset: only [`set_goals`/`set_constraints`/`add_test_scope`](tools::DECOMPOSE_TOOLS)
//! are advertised, so this stage can neither read traffic, send a request, nor
//! touch the target.
//!
//! Safety posture (roadmap §2):
//! - **No send tool, no scope-mutating power.** The three tools write planning
//!   state only. Recording test scope here never authorizes a send — the
//!   in-code [`ScopeCage`](crate::apprentice::ScopeCage) remains the one gate
//!   that lets a request leave the box. The orchestrator (AT5) hands this
//!   recorded scope *to* the cage; it is never a bypass.
//! - **Conservative extraction.** Nothing is invented. The stage records only
//!   what the model explicitly passes through a tool call; a goal or constraint
//!   the operator did not state is never fabricated by this code, and an
//!   unstated constraint kind defaults to the conservative `deny`
//!   ([`ConstraintKind::parse`]).
//! - **Never panic on model output.** Malformed/oversized/garbage replies end
//!   the stage with a typed [`DecomposeStop`], never a crash.
//!
//! The decompose system prompt is the real product (roadmap §6). Until AT1
//! lands the verbatim §2.2 text in `tier3::prompts`, this module carries a
//! confinement-only placeholder with an explicit `AT1 prompt` seam
//! ([`DECOMPOSE_SYSTEM_PLACEHOLDER`]).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use crate::apprentice::driver::run::{ModelBody, ModelTransport, TransportError};
use crate::apprentice::driver::sse::{SseItem, SseParser};
use crate::apprentice::driver::wire::{self, Assembler, CallArgs, CallName, Message};
use crate::apprentice::role::Role;
use crate::apprentice::tier::Tier;
use crate::apprentice::tools::{
    self, AddTestScopeArgs, ApprenticeTools, ConstraintInput, ConstraintsReceipt, GoalInput,
    GoalsReceipt, SetConstraintsArgs, SetGoalsArgs, TestScopeReceipt, ToolError,
};

use super::store::{ExplorationStore, Goal, GoalKind};

// ---------------------------------------------------------------------------
// Bounds (roadmap §2.2 "~8 turns"; §7.3 caps are copied, not reused from AP6)
// ---------------------------------------------------------------------------

/// Turn bound for the decompose stage (roadmap §2.2: "a handful of turns …
/// documented as ~8"). Each round is one model request.
pub const DECOMPOSE_MAX_ROUNDS: u32 = 8;
/// Stream bytes read for one round before the stage gives up.
pub const DECOMPOSE_ROUND_BYTES: usize = 256 * 1024;
/// Request body cap.
pub const DECOMPOSE_REQUEST_BYTES: usize = 128 * 1024;
/// One tool result handed back to the model.
pub const DECOMPOSE_TOOL_RESULT_BYTES: usize = 4 * 1024;
/// Idle time between stream bytes before the endpoint is called unresponsive.
pub const DECOMPOSE_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// Most operation constraints one run records.
pub const MAX_CONSTRAINTS: usize = 256;
/// Most test-scope entries one run records.
pub const MAX_TEST_SCOPE: usize = 256;
/// Prose kept per round (not surfaced; just bounded).
const DECOMPOSE_PROSE_BYTES: usize = 8 * 1024;
/// Longest goal/description text sent in the user message.
const MAX_GOAL_TEXT: usize = 4 * 1024;
/// Longest constraint/scope value recorded.
const MAX_SEED_VALUE: usize = 2 * 1024;

/// The exact names the decompose stage advertises and will dispatch; a call to
/// anything else is refused *before* dispatch, so the stage cannot be widened
/// by model output (roadmap §3.2 confinement).
pub const DECOMPOSE_TOOL_NAMES: [&str; 3] = ["set_goals", "set_constraints", "add_test_scope"];

/// The decompose stage **system prompt** — a **placeholder** until AT1.
///
/// It states only the stage's confinement (distinguish a goal from an attack
/// step, extract constraints first, register only explicitly stated scope,
/// invent nothing) and carries no operational attack guidance. The real
/// controls are the three-tool-only offer and the cage, both in code.
///
// AT1 prompt: replace [`decompose_system_prompt`]'s body with the verbatim
// §2.2 text once it lands in `super::prompts` (e.g. `super::prompts::DECOMPOSE`).
// The goal text always goes in the user message, never here, so a prompt that
// references a variable cannot inject the goal twice (§2.2 wording point).
pub const DECOMPOSE_SYSTEM_PLACEHOLDER: &str = "You are setting up an authorized web application security test. \
From the operator's goal, record three things and nothing else. \
(1) The verifiable goals — the deliverables to prove, each a deliverable and not an attack step or a recon action — with set_goals. \
(2) The operation constraints that bound what the run may touch, with set_constraints: register only constraints the goal explicitly states, invent none, and when you are unsure of the type use deny (more conservative). \
(3) The explicit, minimal test scope — only the assets the operator explicitly authorized — with add_test_scope. \
You have no other tools: you cannot read traffic, send a request, or touch the target. When the goals, constraints and scope are recorded, stop.";

/// The decompose stage system prompt (the AT1 seam is documented on
/// [`DECOMPOSE_SYSTEM_PLACEHOLDER`]).
pub fn decompose_system_prompt() -> &'static str {
    DECOMPOSE_SYSTEM_PLACEHOLDER
}

// ---------------------------------------------------------------------------
// Recorded planning state (goals land in the store; constraints/scope here)
// ---------------------------------------------------------------------------

/// Whether an operation constraint allows or denies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConstraintKind {
    /// The named surface / host / operation is in bounds.
    Allow,
    /// The named surface / host / operation is out of bounds — the conservative
    /// default when the kind is unstated (roadmap §2.2).
    Deny,
}

impl ConstraintKind {
    /// Reads the model's `kind` string. An absent or unrecognised value is
    /// [`Self::Deny`] — the conservative choice (§2.2: "when unsure about the
    /// type, use deny").
    pub fn parse(kind: Option<&str>) -> Self {
        match kind.map(|k| k.trim().to_ascii_lowercase()).as_deref() {
            Some("allow") => Self::Allow,
            _ => Self::Deny,
        }
    }

    /// The stable lowercase tag.
    pub const fn tag(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Deny => "deny",
        }
    }
}

/// One recorded operation constraint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Constraint {
    /// Allow or deny.
    pub kind: ConstraintKind,
    /// What the rule names (a host, path, surface or operation).
    pub value: String,
}

/// The decompose stage's write-back sink — the "shared structured state" of
/// setup (roadmap §3.1). Goals land in the shared [`ExplorationStore`] through
/// its existing API; operation constraints and the recorded test scope are held
/// here until the orchestrator (AT5) wires them to the project scope cage and
/// the engagement DB (roadmap D-T3.5).
///
/// Recording test scope here **never authorizes a send**: it is operator-stated
/// scope the cage will read; the in-code [`ScopeCage`](crate::apprentice::ScopeCage)
/// remains the only gate that lets a request leave the box.
#[derive(Debug)]
pub struct SeedStore {
    store: Arc<ExplorationStore>,
    constraints: Mutex<Vec<Constraint>>,
    test_scope: Mutex<Vec<String>>,
}

impl SeedStore {
    /// A sink seeding into `store`.
    pub fn new(store: Arc<ExplorationStore>) -> Self {
        Self {
            store,
            constraints: Mutex::new(Vec::new()),
            test_scope: Mutex::new(Vec::new()),
        }
    }

    /// The exploration store goals are seeded into.
    pub fn store(&self) -> &Arc<ExplorationStore> {
        &self.store
    }

    /// Records goals into the exploration store, returning their assigned ids.
    /// A missing/unrecognised kind reads as qualitative (no quantitative target
    /// to meet); `target_count` defaults to 0 (the store floors it to 1).
    pub fn record_goals(&self, goals: &[GoalInput]) -> Vec<u64> {
        goals
            .iter()
            .map(|g| {
                let kind = match g
                    .kind
                    .as_deref()
                    .map(|k| k.trim().to_ascii_lowercase())
                    .as_deref()
                {
                    Some("quantitative") => GoalKind::Quantitative,
                    _ => GoalKind::Qualitative,
                };
                self.store
                    .add_goal(g.text.trim(), kind, g.target_count.unwrap_or(0))
                    .id
            })
            .collect()
    }

    /// Records operation constraints (bounded by [`MAX_CONSTRAINTS`]). Returns
    /// `(recorded, allow, deny)`. An empty value is skipped.
    pub fn record_constraints(&self, constraints: &[ConstraintInput]) -> (usize, usize, usize) {
        let mut guard = self.constraints.lock().unwrap_or_else(|p| p.into_inner());
        let (mut recorded, mut allow, mut deny) = (0usize, 0usize, 0usize);
        for c in constraints {
            let value = c.value.trim();
            if value.is_empty() {
                continue;
            }
            if guard.len() >= MAX_CONSTRAINTS {
                break;
            }
            let kind = ConstraintKind::parse(c.kind.as_deref());
            match kind {
                ConstraintKind::Allow => allow += 1,
                ConstraintKind::Deny => deny += 1,
            }
            guard.push(Constraint {
                kind,
                value: clamp(value, MAX_SEED_VALUE),
            });
            recorded += 1;
        }
        (recorded, allow, deny)
    }

    /// Records test-scope entries (bounded by [`MAX_TEST_SCOPE`], de-duplicated,
    /// empties skipped). Returns `(recorded_this_call, whole_scope)`.
    pub fn record_test_scope(&self, scope: &[String]) -> (usize, Vec<String>) {
        let mut guard = self.test_scope.lock().unwrap_or_else(|p| p.into_inner());
        let mut recorded = 0usize;
        for s in scope {
            let s = s.trim();
            if s.is_empty() {
                continue;
            }
            if guard.len() >= MAX_TEST_SCOPE {
                break;
            }
            let value = clamp(s, MAX_SEED_VALUE);
            if !guard.iter().any(|e| e == &value) {
                guard.push(value);
                recorded += 1;
            }
        }
        (recorded, guard.clone())
    }

    /// A snapshot of the seeded goals.
    pub fn goals(&self) -> Vec<Goal> {
        self.store.goals()
    }

    /// A snapshot of the recorded operation constraints.
    pub fn constraints(&self) -> Vec<Constraint> {
        self.constraints
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// A snapshot of the recorded test scope.
    pub fn test_scope(&self) -> Vec<String> {
        self.test_scope
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }
}

// ---------------------------------------------------------------------------
// The confined tool facade
// ---------------------------------------------------------------------------

/// The decompose stage's tool facade: an [`ApprenticeTools`] that implements
/// **only** the three decompose tools, writing through a [`SeedStore`]. The
/// read tools refuse (they are never advertised), so this facade can neither
/// read nor send.
///
/// It reports [`Role::Planner`] purely so the shared [`tools::call_tool`]
/// dispatch admits the three planning tools (they are in
/// [`tools::PLANNER_PLAN_TOOLS`]); the *only-three* confinement is enforced by
/// [`run_decompose`], which advertises nothing else and refuses any other call
/// before dispatch.
#[derive(Debug)]
pub struct DecomposeFacade {
    seed: Arc<SeedStore>,
}

impl DecomposeFacade {
    /// A facade writing into `seed`.
    pub fn new(seed: Arc<SeedStore>) -> Self {
        Self { seed }
    }

    /// The write-back sink (read snapshots after a run).
    pub fn seed(&self) -> &Arc<SeedStore> {
        &self.seed
    }
}

impl ApprenticeTools for DecomposeFacade {
    async fn query_history(
        &self,
        _args: tools::QueryHistoryArgs,
    ) -> Result<tools::HistoryDigest, ToolError> {
        Err(ToolError::Unavailable(STAGE_READS_NOTHING.into()))
    }

    async fn get_entity(
        &self,
        _args: tools::GetEntityArgs,
    ) -> Result<tools::EntitySummary, ToolError> {
        Err(ToolError::Unavailable(STAGE_READS_NOTHING.into()))
    }

    async fn list_insertion_points(
        &self,
        _args: tools::ListPointsArgs,
    ) -> Result<tools::InsertionSummary, ToolError> {
        Err(ToolError::Unavailable(STAGE_READS_NOTHING.into()))
    }

    async fn add_note(&self, _args: tools::AddNoteArgs) -> Result<tools::NoteReceipt, ToolError> {
        Err(ToolError::Unavailable(STAGE_READS_NOTHING.into()))
    }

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

    fn role(&self) -> Role {
        Role::Planner
    }
}

/// What the decompose facade answers for any read/send tool (none is ever
/// advertised, so a well-behaved model never reaches this).
const STAGE_READS_NOTHING: &str = "the decompose stage reads nothing and sends nothing";

// ---------------------------------------------------------------------------
// The stage driver
// ---------------------------------------------------------------------------

/// What the operator hands the decompose stage.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DecomposeGoal {
    /// The free-text authorized goal.
    pub goal: String,
    /// An optional longer description.
    pub description: Option<String>,
}

/// Why the decompose stage stopped without the model finishing cleanly.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DecomposeStop {
    /// The turn bound was reached with the model still calling tools.
    Rounds,
    /// The operator cancelled the stage.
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

impl DecomposeStop {
    /// A short, bounded line for the activity log / operator.
    pub fn message(&self) -> String {
        match self {
            Self::Rounds => {
                format!("decomposition stopped at the {DECOMPOSE_MAX_ROUNDS}-turn bound")
            }
            Self::Cancelled => "decomposition cancelled".into(),
            Self::Transport(m) => format!("the model endpoint failed · {m}"),
            Self::Http(s) => format!("the model endpoint answered {s}"),
            Self::Unreadable => "the model endpoint sent a reply HEXE cannot read".into(),
            Self::TooMuch => "the model endpoint sent too much".into(),
        }
    }
}

/// The result of one decompose run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecomposeReport {
    /// True when the model finished on its own (a round with no tool calls)
    /// **and** at least one goal was seeded. On `false`, the run should still
    /// start, but the operator is told decomposition did not complete
    /// (roadmap §2.2 failure handling).
    pub complete: bool,
    /// Rounds (model requests) made.
    pub rounds: u32,
    /// The seeded goals (snapshot of the exploration store).
    pub goals: Vec<Goal>,
    /// The recorded operation constraints.
    pub constraints: Vec<Constraint>,
    /// The recorded test scope.
    pub test_scope: Vec<String>,
    /// Why it stopped early, if it did not finish cleanly.
    pub stop: Option<DecomposeStop>,
}

/// Runs the decompose/setup stage: the goal in the **user** message, the
/// decompose system prompt, **only** the three decompose tools advertised, and
/// a hard [`DECOMPOSE_MAX_ROUNDS`] turn bound. Each round streams through the
/// shared [`wire::Assembler`] and dispatches the model's tool calls through the
/// shared [`tools::call_tool`]; a call to anything but the three decompose tools
/// is refused before dispatch. Never panics on model output.
pub async fn run_decompose<M: ModelTransport>(
    facade: &DecomposeFacade,
    transport: &M,
    model: &str,
    goal: &DecomposeGoal,
    max_rounds: u32,
    cancel: &CancellationToken,
) -> DecomposeReport {
    let system = Message::System(decompose_system_prompt().to_string());
    let user = Message::User(user_message(goal));
    // The assistant tool-call echoes and tool results accumulated so far.
    let mut current: Vec<Message> = Vec::new();
    let max_rounds = max_rounds.max(1);
    let mut rounds = 0u32;
    let mut stop: Option<DecomposeStop> = None;
    let mut finished_clean = false;

    for round in 1..=max_rounds {
        if cancel.is_cancelled() {
            stop = Some(DecomposeStop::Cancelled);
            break;
        }
        rounds = round;
        let mut messages = Vec::with_capacity(2 + current.len());
        messages.push(system.clone());
        messages.push(user.clone());
        messages.extend(current.iter().cloned());
        let request = build_request(model, &messages);
        let body = match serde_json::to_vec(&request) {
            Ok(b) if b.len() <= DECOMPOSE_REQUEST_BYTES => b,
            _ => {
                stop = Some(DecomposeStop::TooMuch);
                break;
            }
        };
        let round_out = match read_round(transport, body, round, cancel).await {
            Ok(r) => r,
            Err(s) => {
                stop = Some(s);
                break;
            }
        };
        if round_out.calls.is_empty() {
            finished_clean = true;
            break;
        }
        current.push(Message::Assistant {
            content: round_out.text.clone(),
            tool_calls: round_out.calls.iter().map(|c| c.echo()).collect(),
        });
        let mut cancelled = false;
        for call in &round_out.calls {
            if cancel.is_cancelled() {
                cancelled = true;
                break;
            }
            let content = dispatch_call(facade, call).await;
            current.push(Message::Tool {
                call_id: call.id.clone(),
                content,
            });
        }
        if cancelled {
            stop = Some(DecomposeStop::Cancelled);
            break;
        }
    }
    if !finished_clean && stop.is_none() {
        // Ran out the turn bound with tool calls still happening.
        stop = Some(DecomposeStop::Rounds);
    }

    let goals = facade.seed().goals();
    let complete = stop.is_none() && !goals.is_empty();
    DecomposeReport {
        complete,
        rounds,
        goals,
        constraints: facade.seed().constraints(),
        test_scope: facade.seed().test_scope(),
        stop,
    }
}

/// The user message: the goal, then the description. The goal lives in the
/// **user** message, never the system prompt (roadmap §2.2 wording point).
fn user_message(goal: &DecomposeGoal) -> String {
    let mut out = clamp(goal.goal.trim(), MAX_GOAL_TEXT);
    if let Some(d) = goal
        .description
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
    {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&clamp(d, MAX_GOAL_TEXT));
    }
    out
}

/// The request body: the three decompose tools, `tool_choice: auto`, streamed.
fn build_request(model: &str, messages: &[Message]) -> Value {
    let msgs: Vec<Value> = messages.iter().map(Message::to_json).collect();
    json!({
        "model": model,
        "messages": msgs,
        "tools": decompose_tools_param(),
        "tool_choice": "auto",
        "stream": true,
    })
}

/// The three decompose tools as OpenAI `tools` entries, built from
/// [`tools::DECOMPOSE_TOOLS`] so the model is offered exactly these three and
/// nothing else (the stage's confinement is enforced here, not by a role).
pub fn decompose_tools_param() -> Value {
    let entries: Vec<Value> = tools::DECOMPOSE_TOOLS
        .iter()
        .map(|t| {
            json!({
                "type": "function",
                "function": {
                    "name": t.name,
                    "description": t.description,
                    "parameters": (t.schema)(),
                },
            })
        })
        .collect();
    Value::Array(entries)
}

/// Dispatches one assembled tool call. A call to anything but the three
/// decompose tools (or without a valid name / object args) is refused with a
/// tool-result line and **never** dispatched — the stage cannot be widened by
/// model output.
async fn dispatch_call(facade: &DecomposeFacade, call: &wire::ToolCall) -> String {
    let name = match &call.name {
        CallName::Valid(n) => n.as_str(),
        CallName::Invalid(shown) => {
            return refusal(&format!("{shown} is not a tool in the decompose stage"))
        }
        CallName::Missing => return refusal("a tool call without a name"),
    };
    if !DECOMPOSE_TOOL_NAMES.contains(&name) {
        return refusal(&format!(
            "{name} is not available in the decompose stage; only set_goals, set_constraints and add_test_scope are"
        ));
    }
    let args = match &call.args {
        CallArgs::Object(v) => v.clone(),
        CallArgs::Malformed => {
            return refusal(&format!("{name}: arguments were not a JSON object"))
        }
        CallArgs::TooLarge => return refusal(&format!("{name}: arguments were too large")),
    };
    // Dispatched through the shared path (the same one the MCP server uses).
    match tools::call_tool(facade, Tier::ReadOnly, name, args).await {
        Ok(out) => bounded(&out),
        // Unreachable: the name is one of the three the facade's role offers.
        Err(tools::Unknown) => refusal(&format!("{name} is not available")),
    }
}

/// The tool message for a finished call: the structured result when it fits the
/// cap, else the summary text; an error as its text.
fn bounded(out: &tools::CallOutput) -> String {
    if out.is_error {
        return clamp(&out.text, DECOMPOSE_TOOL_RESULT_BYTES);
    }
    let structured = serde_json::to_string(&out.structured).unwrap_or_default();
    if structured.len() <= DECOMPOSE_TOOL_RESULT_BYTES {
        structured
    } else {
        clamp(&out.text, DECOMPOSE_TOOL_RESULT_BYTES)
    }
}

/// A refusal tool-result line the model is told (data, not an action).
fn refusal(reason: &str) -> String {
    format!("HEXE refused the call: {}", clamp(reason, 512))
}

/// Posts one round and assembles its prose and tool calls. Supports both the
/// SSE and whole-document reply shapes, reusing the driver's
/// [`SseParser`](crate::apprentice::driver::sse) and
/// [`Assembler`](wire::Assembler) (no second parser).
async fn read_round<M: ModelTransport>(
    transport: &M,
    body: Vec<u8>,
    round: u32,
    cancel: &CancellationToken,
) -> Result<wire::Round, DecomposeStop> {
    let reply = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(DecomposeStop::Cancelled),
        r = transport.post(body) => r.map_err(transport_stop)?,
    };
    match reply.status {
        200..=299 => {}
        s => return Err(DecomposeStop::Http(s)),
    }
    let sse = is_event_stream(reply.content_type.as_deref());
    let mut raw: Vec<u8> = Vec::new();
    let mut body = reply.body;
    loop {
        let piece = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(DecomposeStop::Cancelled),
            p = tokio::time::timeout(DECOMPOSE_IDLE_TIMEOUT, body.next()) => match p {
                Err(_) => {
                    return Err(DecomposeStop::Transport(
                        "the model endpoint stopped responding".into(),
                    ))
                }
                Ok(Err(e)) => return Err(transport_stop(e)),
                Ok(Ok(None)) => break,
                Ok(Ok(Some(piece))) => piece,
            },
        };
        if piece.len() > DECOMPOSE_ROUND_BYTES.saturating_sub(raw.len()) {
            return Err(DecomposeStop::TooMuch);
        }
        raw.extend_from_slice(&piece);
    }
    let mut asm = Assembler::new(round, DECOMPOSE_PROSE_BYTES);
    let mut discard = String::new();
    if sse {
        let mut parser = SseParser::new();
        let mut items = Vec::new();
        parser
            .feed(&raw, &mut items)
            .map_err(|_| DecomposeStop::TooMuch)?;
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

fn is_event_stream(content_type: Option<&str>) -> bool {
    content_type
        .and_then(|ct| ct.split(';').next())
        .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("text/event-stream"))
}

fn transport_stop(e: TransportError) -> DecomposeStop {
    match e {
        TransportError::TooMuch => DecomposeStop::TooMuch,
        TransportError::Timeout => {
            DecomposeStop::Transport("the model endpoint stopped responding".into())
        }
        TransportError::Closed => DecomposeStop::Transport("the model endpoint closed".into()),
        TransportError::Unreachable(m) | TransportError::Refused(m) | TransportError::Other(m) => {
            DecomposeStop::Transport(clamp(&m, 512))
        }
    }
}

fn stream_stop(e: wire::StreamError) -> DecomposeStop {
    match e {
        wire::StreamError::Unreadable => DecomposeStop::Unreadable,
        wire::StreamError::Server(m) => DecomposeStop::Transport(clamp(&m, 512)),
        wire::StreamError::ProseCap | wire::StreamError::TooMuch => DecomposeStop::TooMuch,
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
    s.get(..end).unwrap_or_default().to_string()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use bytes::Bytes;

    use super::*;
    use crate::apprentice::driver::run::{ModelReply, TransportError};

    // -- A scripted model transport (mirrors driver/run_tests.rs) -----------

    /// One scripted reply: an HTTP status, a content type and the whole body.
    struct Reply {
        status: u16,
        content_type: Option<&'static str>,
        body: Vec<u8>,
    }

    /// Returns each queued [`Reply`] in turn, recording every request body.
    #[derive(Default)]
    struct Script {
        replies: Mutex<VecDeque<Reply>>,
        requests: Mutex<Vec<Value>>,
    }

    impl Script {
        fn new(replies: Vec<Reply>) -> Self {
            Self {
                replies: Mutex::new(replies.into()),
                requests: Mutex::new(Vec::new()),
            }
        }
        fn requests(&self) -> Vec<Value> {
            self.requests.lock().unwrap().clone()
        }
    }

    struct Body(Option<Vec<u8>>);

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

    // -- SSE body builders ---------------------------------------------------

    fn call_event(index: u64, id: &str, name: &str, args: &str) -> Value {
        json!({ "choices": [ { "index": 0, "delta": { "tool_calls": [
            { "index": index, "id": id, "function": { "name": name, "arguments": args } }
        ] } } ] })
    }

    fn finish_event() -> Value {
        json!({ "choices": [ { "index": 0, "delta": { "content": "done" }, "finish_reason": "stop" } ] })
    }

    fn sse(events: &[Value]) -> Reply {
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

    /// A round with the three decompose calls, then a clean finish round.
    fn seed_round() -> Reply {
        sse(&[
            call_event(
                0,
                "g0",
                "set_goals",
                r#"{"goals":[{"text":"Find an IDOR on /api/users","kind":"qualitative"}]}"#,
            ),
            call_event(
                1,
                "c0",
                "set_constraints",
                r#"{"constraints":[{"kind":"allow","value":"shop.example"},{"value":"admin.example"}]}"#,
            ),
            call_event(2, "s0", "add_test_scope", r#"{"scope":["shop.example"]}"#),
        ])
    }

    fn new_facade() -> DecomposeFacade {
        DecomposeFacade::new(Arc::new(SeedStore::new(Arc::new(ExplorationStore::new()))))
    }

    fn goal() -> DecomposeGoal {
        DecomposeGoal {
            goal: "Find an IDOR on /api/users on shop.example".into(),
            description: None,
        }
    }

    async fn run(facade: &DecomposeFacade, script: &Script) -> DecomposeReport {
        let cancel = CancellationToken::new();
        run_decompose(
            facade,
            script,
            "qwen-test",
            &goal(),
            DECOMPOSE_MAX_ROUNDS,
            &cancel,
        )
        .await
    }

    // -- Gate tests ----------------------------------------------------------

    #[tokio::test]
    async fn goal_decomposes_into_seeded_state() {
        // The decompose stage seeds goals, constraints and test scope (intents
        // are the planner loop's job, a later slice).
        let facade = new_facade();
        let script = Script::new(vec![seed_round(), sse(&[finish_event()])]);
        let report = run(&facade, &script).await;

        assert!(
            report.complete,
            "model finished and seeded goals: {report:?}"
        );
        assert!(report.stop.is_none());
        assert_eq!(report.goals.len(), 1);
        assert_eq!(report.goals[0].text, "Find an IDOR on /api/users");
        assert_eq!(report.goals[0].kind, GoalKind::Qualitative);
        // Two constraints: one explicit allow, one with no kind → deny.
        assert_eq!(report.constraints.len(), 2);
        assert_eq!(report.constraints[0].kind, ConstraintKind::Allow);
        assert_eq!(report.constraints[1].kind, ConstraintKind::Deny);
        assert_eq!(report.test_scope, vec!["shop.example".to_string()]);
        // The store itself holds the seeded goal.
        assert_eq!(facade.seed().store().goals().len(), 1);
    }

    #[tokio::test]
    async fn unstated_constraint_is_not_invented() {
        // The model records only a goal and no constraints; nothing is
        // fabricated.
        let facade = new_facade();
        let script = Script::new(vec![
            sse(&[call_event(
                0,
                "g0",
                "set_goals",
                r#"{"goals":[{"text":"Map the login flow"}]}"#,
            )]),
            sse(&[finish_event()]),
        ]);
        let report = run(&facade, &script).await;

        assert!(report.complete);
        assert_eq!(report.goals.len(), 1);
        assert!(
            report.constraints.is_empty(),
            "no constraint was stated, so none is recorded: {:?}",
            report.constraints
        );
        assert!(report.test_scope.is_empty());
    }

    #[tokio::test]
    async fn only_the_three_tools_are_offered() {
        let facade = new_facade();
        let script = Script::new(vec![seed_round(), sse(&[finish_event()])]);
        run(&facade, &script).await;

        let req = &script.requests()[0];
        let names: Vec<String> = req["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["function"]["name"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            names,
            vec![
                "set_goals".to_string(),
                "set_constraints".into(),
                "add_test_scope".into()
            ]
        );
        for forbidden in ["query_history", "send_request", "run_check", "get_entity"] {
            assert!(!names.contains(&forbidden.to_string()), "{forbidden}");
        }
        assert_eq!(decompose_tools_param().as_array().unwrap().len(), 3);
    }

    // -- Additional confinement / robustness --------------------------------

    #[tokio::test]
    async fn the_goal_is_in_the_user_message_not_the_system_prompt() {
        let facade = new_facade();
        let script = Script::new(vec![sse(&[finish_event()])]);
        run(&facade, &script).await;

        let req = &script.requests()[0];
        let messages = req["messages"].as_array().unwrap();
        let system = messages.iter().find(|m| m["role"] == "system").unwrap()["content"]
            .as_str()
            .unwrap();
        let user = messages.iter().find(|m| m["role"] == "user").unwrap()["content"]
            .as_str()
            .unwrap();
        assert!(user.contains("Find an IDOR on /api/users"));
        assert!(
            !system.contains("/api/users"),
            "goal must not be in the system prompt"
        );
    }

    #[tokio::test]
    async fn an_unknown_tool_call_is_refused_not_dispatched() {
        // The model tries a read tool; the stage refuses it before dispatch and
        // nothing is seeded.
        let facade = new_facade();
        let script = Script::new(vec![
            sse(&[call_event(0, "q0", "query_history", r#"{"text":"admin"}"#)]),
            sse(&[finish_event()]),
        ]);
        let report = run(&facade, &script).await;

        assert!(report.goals.is_empty());
        assert!(report.constraints.is_empty());
        // The model was told, as data, that the call was refused.
        let tool_msgs: Vec<String> = script.requests()[1]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["role"] == "tool")
            .map(|m| m["content"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(tool_msgs.len(), 1);
        assert!(tool_msgs[0].contains("not available in the decompose stage"));
        // Decomposition "completed" in the sense of a clean finish, but seeded
        // nothing, so it is not marked complete.
        assert!(!report.complete);
    }

    #[tokio::test]
    async fn the_turn_bound_is_respected() {
        // A model that always calls a tool and never finishes stops at the bound.
        let facade = new_facade();
        let replies: Vec<Reply> = (0..DECOMPOSE_MAX_ROUNDS + 2)
            .map(|i| {
                sse(&[call_event(
                    0,
                    &format!("g{i}"),
                    "set_goals",
                    r#"{"goals":[{"text":"keep going"}]}"#,
                )])
            })
            .collect();
        let script = Script::new(replies);
        let report = run(&facade, &script).await;

        assert_eq!(report.rounds, DECOMPOSE_MAX_ROUNDS);
        assert_eq!(report.stop, Some(DecomposeStop::Rounds));
        assert!(!report.complete);
    }

    #[tokio::test]
    async fn a_malformed_reply_does_not_panic() {
        let facade = new_facade();
        let script = Script::new(vec![Reply {
            status: 200,
            content_type: Some("application/json"),
            body: b"}{ not json at all".to_vec(),
        }]);
        let report = run(&facade, &script).await;
        assert!(report.stop.is_some());
        assert!(!report.complete);
        assert!(report.goals.is_empty());
    }

    #[tokio::test]
    async fn a_non_2xx_status_stops_cleanly() {
        let facade = new_facade();
        let script = Script::new(vec![Reply {
            status: 500,
            content_type: Some("application/json"),
            body: b"{\"error\":\"boom\"}".to_vec(),
        }]);
        let report = run(&facade, &script).await;
        assert_eq!(report.stop, Some(DecomposeStop::Http(500)));
    }

    #[tokio::test]
    async fn cancellation_stops_before_any_request() {
        let facade = new_facade();
        let script = Script::new(vec![seed_round()]);
        let cancel = CancellationToken::new();
        cancel.cancel();
        let report = run_decompose(
            &facade,
            &script,
            "m",
            &goal(),
            DECOMPOSE_MAX_ROUNDS,
            &cancel,
        )
        .await;
        assert_eq!(report.stop, Some(DecomposeStop::Cancelled));
        assert!(script.requests().is_empty());
        assert!(report.goals.is_empty());
    }

    // -- Pure unit tests -----------------------------------------------------

    #[test]
    fn constraint_kind_parse_defaults_to_deny() {
        assert_eq!(ConstraintKind::parse(Some("allow")), ConstraintKind::Allow);
        assert_eq!(ConstraintKind::parse(Some("ALLOW")), ConstraintKind::Allow);
        assert_eq!(ConstraintKind::parse(Some("deny")), ConstraintKind::Deny);
        // Unknown or missing → the conservative deny.
        assert_eq!(ConstraintKind::parse(Some("maybe")), ConstraintKind::Deny);
        assert_eq!(ConstraintKind::parse(None), ConstraintKind::Deny);
    }

    #[test]
    fn seed_store_records_through_the_exploration_store_and_dedupes_scope() {
        let store = Arc::new(ExplorationStore::new());
        let seed = SeedStore::new(store.clone());
        let ids = seed.record_goals(&[
            GoalInput {
                text: "a".into(),
                kind: Some("quantitative".into()),
                target_count: Some(3),
            },
            GoalInput {
                text: "b".into(),
                kind: None,
                target_count: None,
            },
        ]);
        assert_eq!(ids.len(), 2);
        assert_eq!(
            store.goals().len(),
            2,
            "goals landed in the exploration store"
        );
        assert_eq!(store.goals()[0].kind, GoalKind::Quantitative);
        assert_eq!(store.goals()[0].target_count, 3);
        assert_eq!(store.goals()[1].kind, GoalKind::Qualitative);

        let (recorded, allow, deny) = seed.record_constraints(&[
            ConstraintInput {
                kind: Some("allow".into()),
                value: "x".into(),
            },
            ConstraintInput {
                kind: None,
                value: "y".into(),
            },
            ConstraintInput {
                kind: Some("deny".into()),
                value: "   ".into(),
            },
        ]);
        assert_eq!((recorded, allow, deny), (2, 1, 1), "empty value skipped");

        let (n, scope) =
            seed.record_test_scope(&["h1".into(), "h1".into(), " ".into(), "h2".into()]);
        assert_eq!(n, 2, "duplicate and empty skipped");
        assert_eq!(scope, vec!["h1".to_string(), "h2".into()]);
    }
}
