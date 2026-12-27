//! The driver loop (design note §4.3, §4.4, §4.6, §6).
//!
//! [`run`] answers one prompt: up to [`MAX_ROUNDS`] requests to the model,
//! each streamed through [`sse`](super::sse) and the
//! [`Assembler`](super::wire::Assembler); the tool calls of a round run in
//! order, one at a time, through [`tools::call_tool`], the **one dispatch
//! path** the MCP server uses too (argument parsing, the tier gate, the cage,
//! the confirm queue and handoff recording all live there). The loop is
//! generic over the facade (`T: ApprenticeTools`), the model connection
//! ([`ModelTransport`]) and the [`Tier`] it is given; nothing here names a
//! tier.
//!
//! Two endings only (§6): a **refusal card** for tool-shaped failures,
//! recorded into the facade's [`HandoffLog`](crate::apprentice::HandoffLog)
//! (by `call_tool` itself where it can express the failure, otherwise with
//! the same `handoff` builders), and a **clean stop** ([`Stop`]) for
//! transport and model failures. HEXE never retries.
//!
//! Cancellation: one [`CancellationToken`] per answer. The model stream is
//! dropped at once (which closes the connection, the OpenAI-compatible way to
//! stop generation); a tool call that is already executing runs to its own
//! result so its handoff reaches a final state, and the result is discarded.

use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use bytes::Bytes;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::apprentice::handoff::{self, HandoffDraft, RefusalPayload};
use crate::apprentice::role::Offer;
use crate::apprentice::tier::Tier;
use crate::apprentice::tools::{self, ApprenticeTools, CallOutput, ToolError};

use super::convo::{self, Ask, Earlier, EarlierCall};
use super::sse::{SseItem, SseParser};
use super::wire::{self, Assembler, CallArgs, CallName, Message, StreamError, ToolCall, ToolText};

/// Rounds (model requests) per answer. The note's proposal (§4.4).
pub const MAX_ROUNDS: u32 = 8;
/// Tool calls per answer. The note's proposal.
pub const MAX_ANSWER_CALLS: usize = 16;
/// Answer time, excluding tool calls (`answer_timeout_secs`). The note's
/// proposal.
pub const DEFAULT_ANSWER_TIMEOUT: Duration = Duration::from_secs(120);
/// Idle time between stream bytes. The note's proposal.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// Connect timeout a [`ModelTransport`] should use. The note's proposal.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Response head a [`ModelTransport`] should accept. The note's proposal.
pub const MAX_RESPONSE_HEAD: usize = 16 * 1024;
/// Stream bytes per round. The note's proposal.
pub const MAX_ROUND_BYTES: usize = 1024 * 1024;
/// Prose per answer. The note's proposal.
pub const MAX_PROSE: usize = 16 * 1024;
/// Tool result given to the model; larger results become their summary
/// text. The note's proposal.
pub const MAX_TOOL_RESULT: usize = 8 * 1024;
/// Request body, hard. The note's proposal.
pub const MAX_REQUEST_BODY: usize = 512 * 1024;
/// Error body read from the endpoint. The note's proposal.
pub const MAX_ERROR_BODY: usize = 2 * 1024;
/// Characters of a server message shown in a stop line. The note's proposal.
pub const MAX_ERROR_SHOWN: usize = 160;
/// The same call (name and canonical arguments) this many times stops.
pub const REPEAT_LIMIT: usize = 3;
/// This many rounds in a row with only refused calls stops.
pub const REFUSED_ROUNDS_LIMIT: u32 = 3;

/// Appended to a tool result's summary when the structured result is too
/// large for the model.
const RESULT_CAPPED: &str = " · result too large · narrow the query";

/// What one answer runs with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunConfig {
    /// The model id sent in every request.
    pub model: String,
    /// The tier whose tools are offered and dispatched.
    pub tier: Tier,
    /// `host:port` of the endpoint, for messages.
    pub endpoint_label: String,
    /// The request path (`/v1/chat/completions`), for messages.
    pub chat_path: String,
    /// Answer time budget (time waiting on the model only).
    pub answer_timeout: Duration,
    /// Idle time between stream bytes.
    pub idle_timeout: Duration,
    /// Context budget per request, in bytes.
    pub context_bytes: usize,
    /// Secrets to mask in any endpoint text shown (an API key).
    pub scrub: Vec<String>,
    /// Rounds per answer (`max_rounds`).
    pub max_rounds: u32,
    /// Prose per answer (`answer_bytes`).
    pub prose_bytes: usize,
    /// Stream bytes per round.
    pub round_bytes: usize,
    /// One tool result given to the model (`tool_result_bytes`).
    pub tool_result_bytes: usize,
    /// Request body, hard.
    pub request_body_bytes: usize,
    /// Earlier exchanges in the context (`context_exchanges`).
    pub context_exchanges: usize,
    /// `MEMORY.md` for this answer (§14.6): sent as the result of a
    /// synthetic `memory_read` call before the user message, never in the
    /// system message. `None` with memory off.
    pub memory: Option<convo::MemoryBlock>,
}

impl RunConfig {
    /// A config with the note's default caps.
    pub fn new(
        model: impl Into<String>,
        tier: Tier,
        endpoint_label: impl Into<String>,
        chat_path: impl Into<String>,
    ) -> Self {
        Self {
            model: model.into(),
            tier,
            endpoint_label: endpoint_label.into(),
            chat_path: chat_path.into(),
            answer_timeout: DEFAULT_ANSWER_TIMEOUT,
            idle_timeout: IDLE_TIMEOUT,
            context_bytes: convo::DEFAULT_CONTEXT_BYTES,
            scrub: Vec::new(),
            max_rounds: MAX_ROUNDS,
            prose_bytes: MAX_PROSE,
            round_bytes: MAX_ROUND_BYTES,
            tool_result_bytes: MAX_TOOL_RESULT,
            request_body_bytes: MAX_REQUEST_BODY,
            context_exchanges: convo::MAX_EARLIER,
            memory: None,
        }
    }
}

// ---------------------------------------------------------------------------
// The model slot (§16.4)
// ---------------------------------------------------------------------------

/// The one model slot several threads share (§16.4): a round holds a
/// [`ModelGate::Permit`] while it streams and drops it before its tool
/// calls run, so a thread parked on a Tier-2 confirm holds no slot. Waiting
/// for the slot does not count as answer time; a stop while waiting ends the
/// answer at once.
pub trait ModelGate: Send + Sync {
    /// Held while one round streams.
    type Permit: Send;

    /// The slot now, if it is free.
    fn try_acquire(&self) -> Option<Self::Permit>;

    /// Waits for the slot (cancel-safe: dropping the future gives up the
    /// place in the queue).
    fn acquire(&self) -> impl Future<Output = Self::Permit> + Send;
}

/// A gate that is always free (one thread, or tests).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoGate;

impl ModelGate for NoGate {
    type Permit = ();

    fn try_acquire(&self) -> Option<()> {
        Some(())
    }

    async fn acquire(&self) {}
}

// ---------------------------------------------------------------------------
// Transport
// ---------------------------------------------------------------------------

/// Why the transport could not deliver a reply.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TransportError {
    /// No connection (refused, unreachable, TLS failure): the reason.
    #[error("not reachable: {0}")]
    Unreachable(String),
    /// The endpoint policy refused the connection (§3.2): HEXE's sentence.
    #[error("{0}")]
    Refused(String),
    /// A transport-level timeout (connect, head).
    #[error("timed out")]
    Timeout,
    /// A head or body over its cap.
    #[error("too much")]
    TooMuch,
    /// The connection closed mid-reply.
    #[error("closed")]
    Closed,
    /// Anything else.
    #[error("{0}")]
    Other(String),
}

/// A reply's head and its body.
#[derive(Debug)]
pub struct ModelReply<B> {
    /// HTTP status.
    pub status: u16,
    /// The `Content-Type` value, if any.
    pub content_type: Option<String>,
    /// The de-chunked body.
    pub body: B,
}

/// A reply body read piece by piece. `next` must be cancel-safe: the loop
/// drops it on a timeout or a stop, and dropping the body closes the
/// connection.
pub trait ModelBody: Send {
    /// The next piece, or `None` at the end of the body.
    fn next(&mut self) -> impl Future<Output = Result<Option<Bytes>, TransportError>> + Send;
}

/// One model connection: posts a request body to the endpoint's
/// `chat/completions` and returns the reply head. The real transport (engine
/// glue) connects to the checked address with its own client; tests script it.
pub trait ModelTransport: Send + Sync {
    /// The reply body type.
    type Body: ModelBody;

    /// Posts `body` (a JSON request) and waits for the reply head.
    fn post(
        &self,
        body: Vec<u8>,
    ) -> impl Future<Output = Result<ModelReply<Self::Body>, TransportError>> + Send;
}

// ---------------------------------------------------------------------------
// Outcome
// ---------------------------------------------------------------------------

/// A clean stop (§6), with the note's wording in [`Stop::message`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Stop {
    /// The user stopped the answer.
    ByUser,
    /// [`MAX_ROUNDS`] reached.
    Rounds,
    /// The answer time ran out.
    AnswerTime(Duration),
    /// [`MAX_PROSE`] reached.
    ProseCap,
    /// The same call a [`REPEAT_LIMIT`]th time.
    Repeated,
    /// [`REFUSED_ROUNDS_LIMIT`] rounds of only refused calls.
    RefusedRounds,
    /// More than [`MAX_ANSWER_CALLS`] calls in the answer.
    TooManyCalls,
    /// The stream ended without `[DONE]` or a `finish_reason`.
    Dropped,
    /// No connection to the endpoint.
    Unreachable {
        /// `host:port`.
        label: String,
        /// Why.
        reason: String,
    },
    /// The endpoint policy refused the connection.
    Refused(String),
    /// No first byte, or idle too long.
    Slow,
    /// The model server accepted the request and sent nothing back within
    /// the idle timeout (QA-2360: it hung; the question is not the cause).
    Silent {
        /// `host:port` of the endpoint.
        label: String,
        /// The idle timeout waited, in seconds.
        secs: u64,
    },
    /// HTTP 401 or 403.
    Auth(u16),
    /// HTTP 404.
    NotFound {
        /// The request path.
        path: String,
        /// The model id.
        model: String,
    },
    /// HTTP 3xx (never followed).
    Redirect(u16),
    /// Another non-2xx status, with the server's message (escaped,
    /// scrubbed, at most [`MAX_ERROR_SHOWN`] characters).
    Http {
        /// The status.
        status: u16,
        /// The message.
        message: String,
    },
    /// An `error` event or object (escaped, scrubbed, capped).
    ServerError(String),
    /// A head, line, event or round over its cap.
    TooMuch,
    /// Replies that are not JSON.
    Unreadable,
    /// The request body would pass [`MAX_REQUEST_BODY`].
    RequestTooLarge,
    /// Any other transport failure (escaped, capped).
    Failed(String),
}

impl Stop {
    /// The one line the window shows.
    pub fn message(&self) -> String {
        match self {
            Self::ByUser => "Stopped by you".into(),
            Self::Rounds => format!("Stopped · {MAX_ROUNDS} rounds reached"),
            Self::AnswerTime(t) => format!("Stopped · no answer within {} s", t.as_secs()),
            Self::ProseCap => format!("Stopped · answer cut at {} KiB", MAX_PROSE / 1024),
            Self::Repeated => "Stopped · the model repeated the same call".into(),
            Self::RefusedRounds => "Stopped · the model kept making calls HEXE refuses".into(),
            Self::TooManyCalls => {
                format!("Stopped · the model made more than {MAX_ANSWER_CALLS} tool calls")
            }
            Self::Dropped => "Stopped · the model endpoint closed the stream".into(),
            Self::Unreachable { label, reason } => {
                format!("Model endpoint {label} is not reachable · {reason}")
            }
            Self::Refused(m) => m.clone(),
            Self::Slow => "Stopped · the model endpoint stopped responding".into(),
            Self::Silent { label, secs } => {
                format!("The model server at {label} did not answer in {secs} s")
            }
            Self::Auth(s) => format!(
                "The model endpoint refused the request · {s} · check the API key in Settings"
            ),
            Self::NotFound { path, model } => {
                format!("No chat-completions API at {path}, or no model named {model} · 404")
            }
            Self::Redirect(s) => format!("The model endpoint redirected · {s} · not followed"),
            Self::Http { status, message } if message.is_empty() => {
                format!("The model endpoint answered {status}")
            }
            Self::Http { status, message } => {
                format!("The model endpoint answered {status} · {message}")
            }
            Self::ServerError(m) => format!("The model endpoint reported an error · {m}"),
            Self::TooMuch => "Stopped · the model endpoint sent too much".into(),
            Self::Unreadable => "Stopped · the model endpoint sent a reply HEXE cannot read".into(),
            Self::RequestTooLarge => "Stopped · the conversation is too large to send".into(),
            Self::Failed(m) => format!("Stopped · the model endpoint failed · {m}"),
        }
    }

    /// What the user can do next, when there is something (ux §6): the
    /// window appends it to [`Self::message`] as ` · <step>`. `None` when
    /// the message already says it (401/403, a policy refusal) or nothing
    /// the user does helps.
    pub fn next_step(&self) -> Option<&'static str> {
        match self {
            Self::Rounds | Self::Dropped => Some("ask again to go on"),
            Self::AnswerTime(_) | Self::RefusedRounds | Self::TooManyCalls => {
                Some("try a narrower question")
            }
            Self::ProseCap => Some("ask for a shorter answer"),
            Self::Repeated => Some("rephrase the question"),
            Self::Unreachable { .. } | Self::Slow => Some("check that the model server is running"),
            Self::Silent { .. } => Some("check the model server, then ask again (↑ recalls it)"),
            Self::NotFound { .. } => Some("check the endpoint and model in Settings"),
            Self::Redirect(_) | Self::Unreadable | Self::TooMuch => {
                Some("check the endpoint in Settings")
            }
            Self::ByUser
            | Self::RequestTooLarge
            | Self::Refused(_)
            | Self::Auth(_)
            | Self::Http { .. }
            | Self::ServerError(_)
            | Self::Failed(_) => None,
        }
    }
}

/// How an answer ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ending {
    /// The model answered without (more) tool calls.
    Done,
    /// A clean stop.
    Stopped(Stop),
}

/// One tool call's line in the exchange.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolLine {
    /// The tool name as shown (escaped when it was not a valid name).
    pub name: String,
    /// False when refused or failed (a refusal card was recorded).
    pub ok: bool,
    /// The result was too large and the model got its summary.
    pub capped: bool,
    /// The arguments later contexts replay (QA-2400, [`convo::replay_args`]):
    /// only for a call that ran and only for the tools listed there.
    pub args: Option<String>,
}

impl ToolLine {
    /// `cook_recipe · ok`, `x · refused`, `query_history · ok · result capped`.
    pub fn summary(&self) -> String {
        match (self.ok, self.capped) {
            (false, _) => format!("{} · refused", self.name),
            (true, false) => format!("{} · ok", self.name),
            (true, true) => format!("{} · ok · result capped", self.name),
        }
    }
}

/// Progress, in order, through the caller's callback.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriverEvent {
    /// The round waits for the model slot (another thread holds it).
    Queued,
    /// Round `n` (1-based) is being requested.
    Round(u32),
    /// New prose, raw (the UI escapes it; nothing here acts on it).
    Text(String),
    /// A tool call is about to run.
    ToolStarted(String),
    /// A tool call finished.
    ToolFinished(ToolLine),
    /// The answer ended.
    Ended(Ending),
}

/// The finished answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// How it ended.
    pub ending: Ending,
    /// All prose of the answer, raw.
    pub prose: String,
    /// The tool calls that ran or were refused, in order.
    pub tool_lines: Vec<ToolLine>,
    /// Rounds requested.
    pub rounds: u32,
    /// The answer stopped while prose was streaming.
    pub incomplete: bool,
}

impl Outcome {
    /// This exchange reduced for later contexts: a stopped answer keeps its
    /// prompt and tool lines, not its partial prose (§4.5).
    pub fn earlier(&self, prompt: &str) -> Earlier {
        Earlier {
            prompt: prompt.to_owned(),
            prose: match self.ending {
                Ending::Done => self.prose.clone(),
                Ending::Stopped(_) => String::new(),
            },
            calls: self
                .tool_lines
                .iter()
                .map(|l| EarlierCall {
                    name: l.name.clone(),
                    ok: l.ok,
                    args: l.args.clone(),
                })
                .collect(),
        }
    }
}

// ---------------------------------------------------------------------------
// The loop
// ---------------------------------------------------------------------------

#[derive(Default)]
struct State {
    prose: String,
    lines: Vec<ToolLine>,
    rounds: u32,
    incomplete: bool,
}

/// Answers `ask` (see the module docs). `earlier` are the thread's previous
/// exchanges (oldest first); `on_event` sees every step, ending with
/// [`DriverEvent::Ended`].
pub async fn run<T, M, F>(
    tools: &T,
    transport: &M,
    config: &RunConfig,
    earlier: &[Earlier],
    ask: &Ask,
    cancel: &CancellationToken,
    on_event: F,
) -> Outcome
where
    T: ApprenticeTools,
    M: ModelTransport,
    F: FnMut(DriverEvent) + Send,
{
    run_gated(
        tools, transport, &NoGate, config, earlier, ask, cancel, on_event,
    )
    .await
}

/// [`run`] sharing the model slot through `gate` (§16.4): each round waits
/// for the slot (announced as [`DriverEvent::Queued`]) and holds it only
/// while it streams.
#[allow(clippy::too_many_arguments)]
pub async fn run_gated<T, M, G, F>(
    tools: &T,
    transport: &M,
    gate: &G,
    config: &RunConfig,
    earlier: &[Earlier],
    ask: &Ask,
    cancel: &CancellationToken,
    mut on_event: F,
) -> Outcome
where
    T: ApprenticeTools,
    M: ModelTransport,
    G: ModelGate,
    F: FnMut(DriverEvent) + Send,
{
    let mut st = State::default();
    let ending = drive(
        tools,
        transport,
        gate,
        config,
        earlier,
        ask,
        cancel,
        &mut on_event,
        &mut st,
    )
    .await;
    on_event(DriverEvent::Ended(ending.clone()));
    Outcome {
        ending,
        prose: st.prose,
        tool_lines: st.lines,
        rounds: st.rounds,
        incomplete: st.incomplete,
    }
}

#[allow(clippy::too_many_arguments)]
async fn drive<T, M, G, F>(
    tools: &T,
    transport: &M,
    gate: &G,
    config: &RunConfig,
    earlier: &[Earlier],
    ask: &Ask,
    cancel: &CancellationToken,
    on_event: &mut F,
    st: &mut State,
) -> Ending
where
    T: ApprenticeTools,
    M: ModelTransport,
    G: ModelGate,
    F: FnMut(DriverEvent) + Send,
{
    let stop = |s: Stop| Ending::Stopped(s);
    // The role and memory mode come from the facade, the tier from the
    // config: the same offer `call_tool` enforces below.
    let offer = tools::offer_of(tools, config.tier);
    let system = wire::SystemText::for_offer(offer);
    let prelude: Vec<Message> = config
        .memory
        .as_ref()
        .filter(|_| offer.memory.enabled())
        .map(|b| convo::memory_messages(b).to_vec())
        .unwrap_or_default();
    let user = convo::user_message(ask);
    let mut current: Vec<Message> = Vec::new();
    let mut spent = Duration::ZERO;
    let mut calls_total = 0usize;
    let mut refused_rounds = 0u32;
    let mut seen: HashMap<String, usize> = HashMap::new();

    for round in 1..=config.max_rounds.max(1) {
        if cancel.is_cancelled() {
            return stop(Stop::ByUser);
        }
        let messages = convo::build_full(
            &system,
            earlier,
            &prelude,
            &user,
            &current,
            config.context_bytes,
            config.context_exchanges,
        );
        let request = wire::build_request(&config.model, &messages, offer);
        let body = match serde_json::to_vec(&request) {
            Ok(b) if b.len() <= config.request_body_bytes => b,
            _ => return stop(Stop::RequestTooLarge),
        };
        let remaining = config.answer_timeout.saturating_sub(spent);
        if remaining.is_zero() {
            return stop(Stop::AnswerTime(config.answer_timeout));
        }
        // The model slot (§16.4): waiting for it is not answer time.
        let permit = match gate.try_acquire() {
            Some(p) => p,
            None => {
                on_event(DriverEvent::Queued);
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => return stop(Stop::ByUser),
                    p = gate.acquire() => p,
                }
            }
        };
        st.rounds = round;
        on_event(DriverEvent::Round(round));

        let prose_before = st.prose.len();
        let mut asm = Assembler::new(round, config.prose_bytes.saturating_sub(st.prose.len()));
        let started = Instant::now();
        let replied = AtomicBool::new(false);
        let streamed = {
            let work = stream_round(
                transport,
                config,
                body,
                &mut asm,
                &mut st.prose,
                on_event,
                &replied,
            );
            tokio::select! {
                biased;
                _ = cancel.cancelled() => Err(Stop::ByUser),
                r = tokio::time::timeout(remaining, work) => match r {
                    Ok(r) => r,
                    // QA-2360: a server that accepted the request and never
                    // sent a reply is named, not the question.
                    Err(_) if !replied.load(std::sync::atomic::Ordering::Relaxed) => {
                        Err(Stop::Silent {
                            label: config.endpoint_label.clone(),
                            secs: config.answer_timeout.as_secs(),
                        })
                    }
                    Err(_) => Err(Stop::AnswerTime(config.answer_timeout)),
                },
            }
        };
        spent += started.elapsed();
        // The slot is free while the round's tool calls run (a parked
        // Tier-2 confirm holds no slot).
        drop(permit);
        if let Err(s) = streamed {
            st.incomplete = st.prose.len() > prose_before;
            return stop(s);
        }
        let mut round_out = asm.finish();
        round_out.make_ids_fresh(round, &messages);
        if round_out.calls.is_empty() && round_out.excess.is_none() {
            return Ending::Done;
        }

        current.push(Message::Assistant {
            content: round_out.text.clone(),
            tool_calls: round_out.calls.iter().map(ToolCall::echo).collect(),
        });
        let mut any_ok = false;
        for call in &round_out.calls {
            if cancel.is_cancelled() {
                return stop(Stop::ByUser);
            }
            if calls_total >= MAX_ANSWER_CALLS {
                record(
                    tools,
                    handoff::tool_refusal(
                        call_card_name(call),
                        "Too many tool calls",
                        Some(&format!("at most {MAX_ANSWER_CALLS} in an answer")),
                    ),
                );
                return stop(Stop::TooManyCalls);
            }
            calls_total += 1;
            let key = call_key(call);
            let count = seen.entry(key).or_insert(0);
            *count += 1;
            if *count >= REPEAT_LIMIT {
                return stop(Stop::Repeated);
            }
            let name = call.shown_name().to_owned();
            on_event(DriverEvent::ToolStarted(name.clone()));
            // Not raced against `cancel`: a running call reaches its own
            // result (and its handoff a final state) before the stop.
            let done = execute(tools, offer, call, config.tool_result_bytes).await;
            let args = match &call.args {
                CallArgs::Object(v) if !done.refused => convo::replay_args(&name, v),
                _ => None,
            };
            let line = ToolLine {
                name,
                ok: !done.refused,
                capped: done.capped,
                args,
            };
            any_ok |= line.ok;
            st.lines.push(line.clone());
            on_event(DriverEvent::ToolFinished(line));
            if cancel.is_cancelled() {
                return stop(Stop::ByUser);
            }
            current.push(Message::Tool {
                call_id: call.id.clone(),
                content: ToolText::for_role(offer.role, call.shown_name(), done.content),
            });
        }
        if let Some(excess) = &round_out.excess {
            let name = if excess.first_name.is_empty() {
                "tool_calls"
            } else {
                excess.first_name.as_str()
            };
            record(
                tools,
                handoff::tool_refusal(
                    name,
                    "Too many tool calls",
                    Some(&format!("at most {} at once", wire::MAX_ROUND_CALLS)),
                ),
            );
            current.push(Message::User(wire::UserText::plain(format!(
                "HEXE: only the first {} tool calls of a turn run; {} more were refused.",
                wire::MAX_ROUND_CALLS,
                excess.count
            ))));
        }
        if any_ok {
            refused_rounds = 0;
        } else {
            refused_rounds += 1;
            if refused_rounds >= REFUSED_ROUNDS_LIMIT {
                return stop(Stop::RefusedRounds);
            }
        }
    }
    stop(Stop::Rounds)
}

/// Streams one round into `asm`, appending prose to `prose` and announcing
/// it. Returns once the round's stream is over.
async fn stream_round<M, F>(
    transport: &M,
    config: &RunConfig,
    body: Vec<u8>,
    asm: &mut Assembler,
    prose: &mut String,
    on_event: &mut F,
    replied: &AtomicBool,
) -> Result<(), Stop>
where
    M: ModelTransport,
    F: FnMut(DriverEvent) + Send,
{
    let reply = transport
        .post(body)
        .await
        .map_err(|e| transport_stop(e, config))?;
    // QA-2360: the answer's time budget may still run out; whether the
    // server ever answered decides what the stop says.
    replied.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut body = reply.body;
    match reply.status {
        200..=299 => {}
        s @ 300..=399 => return Err(Stop::Redirect(s)),
        s @ (401 | 403) => return Err(Stop::Auth(s)),
        404 => {
            return Err(Stop::NotFound {
                path: sanitize(&config.chat_path, &config.scrub),
                model: sanitize(&config.model, &config.scrub),
            })
        }
        status => {
            let message = read_error_body(&mut body, config).await;
            return Err(Stop::Http { status, message });
        }
    }
    let sse = is_event_stream(reply.content_type.as_deref());
    let mut parser = SseParser::new();
    let mut items = Vec::new();
    let mut doc: Vec<u8> = Vec::new();
    let mut total = 0usize;
    let mut emit = |new: String, prose: &mut String| {
        if !new.is_empty() {
            prose.push_str(&new);
            on_event(DriverEvent::Text(new));
        }
    };
    loop {
        let piece = match tokio::time::timeout(config.idle_timeout, body.next()).await {
            Err(_) => return Err(Stop::Slow),
            Ok(Err(e)) => return Err(transport_stop(e, config)),
            Ok(Ok(None)) => break,
            Ok(Ok(Some(p))) => p,
        };
        if piece.len() > config.round_bytes.saturating_sub(total) {
            return Err(Stop::TooMuch);
        }
        total += piece.len();
        if !sse {
            if piece.len() > wire::MAX_DOCUMENT.saturating_sub(doc.len()) {
                return Err(Stop::TooMuch);
            }
            doc.extend_from_slice(&piece);
            continue;
        }
        parser.feed(&piece, &mut items).map_err(|_| Stop::TooMuch)?;
        for item in items.drain(..) {
            match item {
                SseItem::Data(data) => {
                    let mut new = String::new();
                    let r = asm.on_event(&data, &mut new);
                    emit(new, prose);
                    r.map_err(|e| stream_stop(e, config))?;
                }
                SseItem::Done => return Ok(()),
            }
        }
    }
    if sse {
        return if asm.finished() {
            Ok(())
        } else {
            Err(Stop::Dropped)
        };
    }
    let mut new = String::new();
    let r = asm.on_document(&doc, &mut new);
    emit(new, prose);
    r.map_err(|e| stream_stop(e, config))
}

/// Reads at most [`MAX_ERROR_BODY`] of an error reply and extracts the
/// server's message (escaped, scrubbed, capped). Failures read as no message.
async fn read_error_body<B: ModelBody>(body: &mut B, config: &RunConfig) -> String {
    let mut raw: Vec<u8> = Vec::new();
    while raw.len() < MAX_ERROR_BODY {
        match tokio::time::timeout(config.idle_timeout, body.next()).await {
            Ok(Ok(Some(p))) => {
                let room = MAX_ERROR_BODY - raw.len();
                raw.extend_from_slice(p.get(..room.min(p.len())).unwrap_or_default());
            }
            _ => break,
        }
    }
    let text = match serde_json::from_slice::<Value>(&raw) {
        Ok(v) => match v.get("error") {
            Some(e) if !e.is_null() => wire::error_text(e),
            _ => wire::error_text(&v),
        },
        Err(_) => String::from_utf8_lossy(&raw).into_owned(),
    };
    sanitize(text.trim(), &config.scrub)
}

fn is_event_stream(content_type: Option<&str>) -> bool {
    content_type
        .and_then(|ct| ct.split(';').next())
        .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("text/event-stream"))
}

fn transport_stop(e: TransportError, config: &RunConfig) -> Stop {
    match e {
        TransportError::Unreachable(reason) => Stop::Unreachable {
            label: config.endpoint_label.clone(),
            reason: sanitize(&reason, &config.scrub),
        },
        TransportError::Refused(m) => Stop::Refused(sanitize_long(&m, &config.scrub)),
        TransportError::Timeout => Stop::Slow,
        TransportError::TooMuch => Stop::TooMuch,
        TransportError::Closed => Stop::Dropped,
        TransportError::Other(m) => Stop::Failed(sanitize(&m, &config.scrub)),
    }
}

fn stream_stop(e: StreamError, config: &RunConfig) -> Stop {
    match e {
        StreamError::Unreadable => Stop::Unreadable,
        StreamError::Server(m) => Stop::ServerError(sanitize(&m, &config.scrub)),
        StreamError::ProseCap => Stop::ProseCap,
        StreamError::TooMuch => Stop::TooMuch,
    }
}

// ---------------------------------------------------------------------------
// One tool call
// ---------------------------------------------------------------------------

struct Executed {
    /// What the model is told.
    content: String,
    refused: bool,
    capped: bool,
}

impl Executed {
    fn refused(content: String) -> Self {
        Self {
            content,
            refused: true,
            capped: false,
        }
    }
}

/// Runs one assembled call through [`tools::call_tool`], or refuses it with
/// a card when the call cannot even be expressed to the facade.
async fn execute<T: ApprenticeTools>(
    tools: &T,
    offer: Offer,
    call: &ToolCall,
    result_cap: usize,
) -> Executed {
    let tier = offer.tier;
    let name = match &call.name {
        CallName::Missing => {
            let r = handoff::nameless_call_refusal(tier);
            let text = refusal_text(&r);
            record(tools, r);
            return Executed::refused(text);
        }
        CallName::Invalid(shown) => return unknown(tools, offer, shown).await,
        CallName::Valid(name) => name,
    };
    if tools::tool_offered(name, offer).is_none() || super::super::ui_tools::is_ui_tool(name) {
        return unknown(tools, offer, name).await;
    }
    match &call.args {
        CallArgs::TooLarge => {
            let r = handoff::tool_refusal(
                name,
                &format!("Arguments to {name} are too large"),
                Some(&format!("at most {} KiB", wire::MAX_ARGUMENTS / 1024)),
            );
            let text = refusal_text(&r);
            record(tools, r);
            Executed::refused(text)
        }
        CallArgs::Malformed => {
            let r = handoff::refusal(name, &ToolError::BadArgs("not valid JSON".into()));
            let text = refusal_text(&r);
            record(tools, r);
            Executed::refused(text)
        }
        CallArgs::Object(args) => match tools::call_tool(tools, tier, name, args.clone()).await {
            Ok(out) => bounded(&out, result_cap),
            // Unreachable: the name is offered. `call_tool` recorded it.
            Err(tools::Unknown) => {
                Executed::refused(refusal_text(&handoff::unoffered_tool_refusal(name, offer)))
            }
        },
    }
}

/// A tool the offer does not include (outside the tier or the role):
/// `call_tool` refuses it before any dispatch and records the refusal
/// itself.
async fn unknown<T: ApprenticeTools>(tools: &T, offer: Offer, name: &str) -> Executed {
    let r = handoff::unoffered_tool_refusal(name, offer);
    let text = refusal_text(&r);
    if tools::tool_offered(name, offer).is_none() {
        let _ = tools::call_tool(tools, offer.tier, name, Value::Null).await;
    } else {
        // Never taken (callers only pass names outside the tier); refuse
        // without dispatching rather than trust that.
        record(tools, r);
    }
    Executed::refused(text)
}

/// The tool message for a finished call: the structured result when it
/// serialises within [`MAX_TOOL_RESULT`], else the summary text; an error as
/// its text.
fn bounded(out: &CallOutput, cap: usize) -> Executed {
    if out.is_error {
        return Executed::refused(handoff::clamp(&out.text, cap));
    }
    let structured = serde_json::to_string(&out.structured).unwrap_or_default();
    if structured.len() <= cap {
        return Executed {
            content: structured,
            refused: false,
            capped: false,
        };
    }
    let summary = handoff::clamp(&out.text, cap.saturating_sub(RESULT_CAPPED.len()));
    Executed {
        content: format!("{summary}{RESULT_CAPPED}"),
        refused: false,
        capped: true,
    }
}

/// `error: what · why · instead`.
fn refusal_text(r: &RefusalPayload) -> String {
    let mut out = format!("error: {}", r.what);
    for part in [&r.why, &r.instead].into_iter().flatten() {
        out.push_str(" · ");
        out.push_str(part);
    }
    out
}

/// Records a refusal card into the facade's log, if it has one, stamped
/// with what the facade says was asked.
fn record<T: ApprenticeTools>(tools: &T, refusal: RefusalPayload) {
    tools::record_draft(tools, HandoffDraft::refusal(refusal));
}

/// The name a card about `call` carries (`tool_calls` when it has none).
fn call_card_name(call: &ToolCall) -> &str {
    match call.shown_name() {
        "" => "tool_calls",
        n => n,
    }
}

/// Name and canonical arguments, for the repeat guard.
fn call_key(call: &ToolCall) -> String {
    let args = match &call.args {
        CallArgs::Object(v) => wire::canonical(v),
        CallArgs::Malformed => "<malformed>".into(),
        CallArgs::TooLarge => "<too large>".into(),
    };
    format!("{}\u{0}{args}", call.shown_name())
}

// ---------------------------------------------------------------------------
// Text from the endpoint
// ---------------------------------------------------------------------------

/// Masks `scrub` secrets, escapes the shared model's hidden characters
/// ([`crate::http::display::is_hidden_char`], the one `render::text`'s
/// styled view uses; QA-1684: the local list missed U+2028/U+2029,
/// U+00AD, U+180E, U+FFF9..FFFB and the tag characters) as `\u{..}`, and
/// caps at [`MAX_ERROR_SHOWN`] characters.
fn sanitize(text: &str, scrub: &[String]) -> String {
    sanitize_to(text, scrub, MAX_ERROR_SHOWN)
}

/// [`sanitize`] with room for HEXE's own refusal sentences.
fn sanitize_long(text: &str, scrub: &[String]) -> String {
    sanitize_to(text, scrub, 512)
}

fn sanitize_to(text: &str, scrub: &[String], max_chars: usize) -> String {
    let mut masked = text.to_owned();
    for secret in scrub.iter().filter(|s| !s.is_empty()) {
        masked = masked.replace(secret.as_str(), "•••");
    }
    let mut out = String::new();
    for (shown, c) in masked.chars().enumerate() {
        if shown >= max_chars {
            out.push('…');
            break;
        }
        if crate::http::display::is_hidden_char(c) {
            out.push_str(&format!("\\u{{{:x}}}", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
