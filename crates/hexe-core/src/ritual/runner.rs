//! The attack runner (checklist F4).
//!
//! [`Attack::prepare`] validates an [`AttackConfig`], compiles processing and
//! grep rules, counts the payload sets and asks the [`TargetPolicy`] about
//! the target host. `Denied` is an error; `NeedsConfirmation` yields a
//! [`PreparedAttack`] that only runs after an explicit
//! [`PreparedAttack::confirm`] (the same handshake as
//! [`ToolRunner`](crate::tools::ToolRunner)). Nothing is sent before that.
//!
//! A running attack is three kinds of task:
//!
//! - a **producer** on a blocking thread walks the [`AttackPlan`] from the
//!   start index, processes payloads and builds each request, feeding a
//!   bounded job queue (file-backed payload sets do blocking reads there,
//!   never on the async runtime);
//! - **workers** (exactly [`AttackOptions::concurrency`] of them) take jobs
//!   in order, honour the pause gate and the inter-request delay, send with
//!   a per-request timeout and retries, optionally follow redirects (only to
//!   hosts the policy allows), run grep rules and emit one
//!   [`AttackEvent::Result`] per request; each keeps one upstream connection
//!   alive between requests where the server allows it;
//! - a **coordinator** reports progress, pause/resume and the end of the
//!   attack, and cancels everything on request.
//!
//! **Bounded memory.** Results are summaries (status, length, time, grep
//! outcomes, payloads); full request and response bytes go to the
//! [`HistoryStore`] as [`ToolSource::Ritual`] rows (batched, see
//! `record.rs`) and results carry the row id. The event channel is bounded
//! ([`AttackOptions::event_capacity`]): workers wait for room rather than
//! buffer, so a consumer that stops reading stops the attack. Progress
//! events are coalesced and dropped when the channel is full.
//!
//! **Resource safety.** Cancelling aborts the workers, which drops in-flight
//! requests and their connections at once; dropping the [`AttackHandle`]
//! cancels. The producer notices the closed queue and exits.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use tokio::sync::{mpsc, watch};
use tokio::task::{JoinHandle, JoinSet};
use tokio_util::sync::{CancellationToken, DropGuard};

use super::attack::{AttackPlan, AttackType, PlanError, PlannedRequest};
use super::grep::{Grep, GrepError, GrepExtract, GrepMatch};
use super::metrics::{
    analysis_body, reflection, reflection_haystack_with, BaselineDiff, BaselineRef, Reflection,
    ResponseMetrics,
};
use super::oracle::{request_note, OraclePayloads, PayloadMinter, RECORD_BATCH, RECORD_LINGER};
use super::payload::{PayloadError, PayloadSet};
use super::process::{Processed, ProcessingError, ProcessingRule, Processor};
use super::record::Recorder;
use crate::history::{EntryTimings, HistoryId, HistoryOutcome, HistoryStore, NewEntry, ToolSource};
use crate::http::HttpMessage;
use crate::insertion::{build_request, BuildOptions, InsertionError, InsertionPoints};
use crate::net::{h2conv, Client, Connection, Exchange, NetError, SendOptions, Target, Upstream};
use crate::oast::{PayloadId, PayloadRecord};
use crate::recast::redirect;
use crate::recast::RedirectPolicy;
use crate::scope::UrlParts;
use crate::send::{Pace, Throttle};
use crate::tools::{Decision, TargetPolicy};

/// Default number of requests in flight.
pub const DEFAULT_CONCURRENCY: usize = 8;
/// Default event channel capacity.
pub const DEFAULT_EVENT_CAPACITY: usize = 1024;
/// Largest accepted [`AttackOptions::concurrency`].
pub const MAX_CONCURRENCY: usize = 1024;
/// Largest accepted [`AttackOptions::event_capacity`].
pub const MAX_EVENT_CAPACITY: usize = 1 << 20;
/// Longest payload kept in a result row (bytes); history has the full request.
pub const MAX_RESULT_PAYLOAD: usize = 4096;
/// How often coalesced progress is reported.
const PROGRESS_EVERY: Duration = Duration::from_millis(250);

/// Engine settings of an attack (concurrency, pacing and request options).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttackOptions {
    /// Requests in flight at once (1..=[`MAX_CONCURRENCY`]).
    pub concurrency: usize,
    /// Send pacing between request starts, across all workers (RT1): a base
    /// delay plus optional jitter, shared with the Scanner through
    /// [`crate::send::Throttle`].
    pub throttle: Throttle,
    /// Bound on one attempt (connect + send + response); `None` leaves only
    /// the client's own connect/read timeouts.
    pub timeout: Option<Duration>,
    /// Extra attempts after a network failure. Failures before the request
    /// could have reached the server (DNS, TCP connect, TLS handshake) are
    /// always retried, but not an upstream proxy's refusal; failures after it may have been sent (I/O error,
    /// timeout, no response) are retried only for idempotent methods
    /// (`GET`, `HEAD`, `OPTIONS`, `TRACE`, `PUT`, `DELETE`) unless
    /// [`retry_non_idempotent`](Self::retry_non_idempotent) is set, so a
    /// `POST` that the server did process is not silently sent twice.
    /// Protocol errors are never retried.
    pub retries: u32,
    /// Also retry non-idempotent requests (`POST`, `PATCH`, …) after
    /// failures that happen once the request may have been sent. Off by
    /// default: the server may already have acted on the first attempt.
    pub retry_non_idempotent: bool,
    /// Pause before each retry.
    pub retry_delay: Duration,
    /// Redirect handling; never by default. Hops to URLs the policy does
    /// not allow (host, port, scheme and path) are never followed, whatever
    /// the setting; on a target the user confirmed out of scope, hops on
    /// its own origin are followed unless they are excluded.
    pub redirects: RedirectPolicy,
    /// Most redirects followed per request.
    pub max_redirects: u32,
    /// Rewrite `Content-Length` after inserting payloads (C5; on by default
    /// since the 2026-12 playtest, B7, and switched off per attack).
    pub update_content_length: bool,
    /// Keep connections alive between requests where the server allows.
    pub reuse_connections: bool,
    /// Event channel capacity (1..=[`MAX_EVENT_CAPACITY`]).
    pub event_capacity: usize,
    /// Overrides the client's response body cap.
    pub max_response_body: Option<usize>,
    /// Send the unmodified template once first, as the **baseline** row
    /// (QC3): every result is then compared with it ([`AttackResult::diff`],
    /// reflection counts). It goes to the same target after the same scope
    /// decision, is recorded in history like any row, and is not counted in
    /// [`AttackProgress`]. Off in the library default (callers opt in; the
    /// Ritual tab and Quick Cast turn it on).
    pub baseline: bool,
}

impl Default for AttackOptions {
    fn default() -> Self {
        Self {
            concurrency: DEFAULT_CONCURRENCY,
            throttle: Throttle::off(),
            timeout: Some(Duration::from_secs(30)),
            retries: 3,
            retry_non_idempotent: false,
            retry_delay: Duration::from_secs(1),
            redirects: RedirectPolicy::Never,
            max_redirects: 10,
            update_content_length: true,
            reuse_connections: true,
            event_capacity: DEFAULT_EVENT_CAPACITY,
            max_response_body: None,
            baseline: false,
        }
    }
}

/// A payload set plus its processing rules.
#[derive(Debug, Clone)]
pub struct PayloadSetConfig {
    /// The generator.
    pub set: PayloadSet,
    /// Processing rules, applied in order to each payload.
    pub processing: Vec<ProcessingRule>,
}

impl From<PayloadSet> for PayloadSetConfig {
    fn from(set: PayloadSet) -> Self {
        Self {
            set,
            processing: Vec::new(),
        }
    }
}

/// Everything that defines an attack.
#[derive(Debug, Clone)]
pub struct AttackConfig {
    /// Where requests go (fixed for the whole attack).
    pub target: Target,
    /// The base request.
    pub template: HttpMessage,
    /// Insertion points in `template`.
    pub points: InsertionPoints,
    /// How payloads are distributed.
    pub attack_type: AttackType,
    /// One set for Single / Mirror, one per point otherwise.
    pub payload_sets: Vec<PayloadSetConfig>,
    /// Grep-match rules (one flag per rule in each result).
    pub grep_match: Vec<GrepMatch>,
    /// Grep-extract rules (one string per rule in each result).
    pub grep_extract: Vec<GrepExtract>,
    /// Run grep rules on the response body only.
    pub grep_body_only: bool,
    /// Engine settings.
    pub options: AttackOptions,
    /// First request number to send (resume after a pause or restart).
    pub start_index: u64,
    /// Mints the payloads of [`PayloadSet::Oracle`] sets (K6);
    /// required when the attack uses one.
    pub oracle: Option<Arc<dyn PayloadMinter>>,
    /// Where minted payloads say they went (`Ritual #2`); each payload's
    /// note adds ` · request <n>`.
    pub oracle_note: Option<String>,
}

impl AttackConfig {
    /// An attack on `template` with default options, no grep rules,
    /// starting at request 0.
    pub fn new(
        target: Target,
        template: HttpMessage,
        points: InsertionPoints,
        attack_type: AttackType,
        payload_sets: Vec<PayloadSetConfig>,
    ) -> Self {
        Self {
            target,
            template,
            points,
            attack_type,
            payload_sets,
            grep_match: Vec::new(),
            grep_extract: Vec::new(),
            grep_body_only: false,
            options: AttackOptions::default(),
            start_index: 0,
            oracle: None,
            oracle_note: None,
        }
    }
}

/// Why an attack could not be prepared or started.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum AttackError {
    /// The scope policy excludes the target host.
    #[error("{host} is excluded from scope; the attack was not started")]
    Denied {
        /// The target host.
        host: String,
    },
    /// The target is not in scope and the attack was not confirmed.
    #[error("{host} is not in scope; confirm the attack to start it")]
    NeedsConfirmation {
        /// The target host.
        host: String,
    },
    /// Options out of range.
    #[error("invalid attack options: {0}")]
    InvalidOptions(String),
    /// Insertion points do not fit the template.
    #[error(transparent)]
    Insertion(#[from] InsertionError),
    /// The plan could not be built.
    #[error(transparent)]
    Plan(#[from] PlanError),
    /// A processing rule does not compile.
    #[error("payload set {}: {source}", super::ordinal(.set))]
    Processing {
        /// The payload set.
        set: usize,
        /// The rule error.
        #[source]
        source: ProcessingError,
    },
    /// A grep rule does not compile.
    #[error(transparent)]
    Grep(#[from] GrepError),
    /// Not called inside a tokio runtime.
    #[error("no tokio runtime to run the attack on")]
    NoRuntime,
    /// An Oracle payload set cannot mint payloads (Oracle off,
    /// no consent, client not registered).
    #[error("Oracle payloads unavailable: {0}")]
    Oracle(String),
}

/// Why a redirect was left as the row's `3xx` (P-DE-21).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HeldReason {
    /// The policy is same origin, and the redirect leaves it.
    OtherOrigin,
    /// The project scope does not cover the address.
    OutOfScope,
    /// A scope rule excludes the address.
    Excluded,
    /// The request already followed [`AttackOptions::max_redirects`].
    HopLimit,
    /// No `Location`, or one that is not an http(s) address.
    NoAddress,
}

impl HeldReason {
    /// The reason in words.
    pub fn label(self) -> &'static str {
        match self {
            Self::OtherOrigin => "other origin",
            Self::OutOfScope => "out of scope",
            Self::Excluded => "excluded from scope",
            Self::HopLimit => "hop limit",
            Self::NoAddress => "no usable address",
        }
    }
}

/// A redirect that the options or the scope did not let the attack follow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldRedirect {
    /// Why.
    pub reason: HeldReason,
    /// Where it pointed (`http://host:port`), at most [`MAX_HELD_TARGET`]
    /// characters. The server wrote it: escape it before drawing.
    pub target: Option<String>,
}

impl HeldRedirect {
    fn new(reason: HeldReason, target: Option<&Target>) -> Self {
        Self {
            reason,
            target: target.map(|t| t.to_string().chars().take(MAX_HELD_TARGET).collect()),
        }
    }
}

/// Most characters of a [`HeldRedirect::target`] (a DNS name has 253).
pub const MAX_HELD_TARGET: usize = 280;

/// One request's outcome: a summary only (full bytes are in history).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttackResult {
    /// Request number.
    pub index: u64,
    /// The point that got the payload (Single only).
    pub position: Option<usize>,
    /// Processed payloads, one per payload set used (before point
    /// encoding), each capped at [`MAX_RESULT_PAYLOAD`] bytes.
    pub payloads: Vec<Vec<u8>>,
    /// Final status code, if a response arrived.
    pub status: Option<u16>,
    /// Final response length in bytes.
    pub length: Option<usize>,
    /// Wall-clock time of the successful attempt (connect + exchange), ms.
    pub time_ms: Option<u64>,
    /// Why the request failed (network, timeout, processing), if it did.
    pub error: Option<String>,
    /// The failure was a timeout.
    pub timed_out: bool,
    /// One flag per grep-match rule.
    pub matched_grep: Vec<bool>,
    /// One value per grep-extract rule (empty when not found).
    pub extracted: Vec<String>,
    /// History row of the request as sent (first hop).
    pub history_id: Option<HistoryId>,
    /// Redirects followed.
    pub redirects: u32,
    /// The redirect that was not followed, and why; `None` with
    /// [`RedirectPolicy::Never`], where nobody asked for it.
    pub held: Option<HeldRedirect>,
    /// Retries needed.
    pub retries: u32,
    /// Oracle payloads minted for this request (K6), one per
    /// Oracle set used: interactions with these ids belong to this
    /// row.
    pub oracle: Vec<PayloadId>,
    /// This is the baseline row (the unmodified template; QC3), not a
    /// payload request: `index` is 0 and `payloads` is empty.
    pub baseline: bool,
    /// Word and line counts of the final response's body.
    pub metrics: Option<ResponseMetrics>,
    /// How the final response compares with the baseline's; `None` when
    /// the attack sends no baseline.
    pub diff: Option<BaselineDiff>,
    /// Whether the payload came back in the final response.
    pub reflected: Reflection,
}

impl AttackResult {
    /// An empty result for request `index` (no response yet).
    pub fn new(index: u64) -> Self {
        Self {
            index,
            position: None,
            payloads: Vec::new(),
            status: None,
            length: None,
            time_ms: None,
            error: None,
            timed_out: false,
            matched_grep: Vec::new(),
            extracted: Vec::new(),
            history_id: None,
            redirects: 0,
            held: None,
            retries: 0,
            oracle: Vec::new(),
            baseline: false,
            metrics: None,
            diff: None,
            reflected: Reflection::default(),
        }
    }
}

/// Counters of a running attack.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct AttackProgress {
    /// Requests the attack will send in total (whole plan, not just from
    /// the start index).
    pub total: u64,
    /// Request numbers handled so far in this run (results + skips).
    pub done: u64,
    /// Results with an error.
    pub errors: u64,
    /// Payloads skipped by a processing rule.
    pub skipped: u64,
    /// Every request number below this one is done: start a new attack
    /// here ([`AttackConfig::start_index`]) to resume.
    pub resume_index: u64,
    /// Requests being sent or waited for right now (at most
    /// [`AttackOptions::concurrency`]; the baseline is not counted).
    pub in_flight: usize,
}

/// How an attack ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttackEnd {
    /// Every request was handled.
    Finished,
    /// Cancelled (or the handle was dropped).
    Cancelled,
    /// A payload source failed mid-attack.
    Failed(String),
}

/// Something that happened in a running attack (engine → UI).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum AttackEvent {
    /// The attack started.
    Started {
        /// Requests in the whole plan.
        total: u64,
        /// The first request number sent in this run.
        start_index: u64,
    },
    /// One request finished (or failed).
    Result(Box<AttackResult>),
    /// A processing rule skipped this request number.
    Skipped {
        /// Request number.
        index: u64,
    },
    /// Coalesced progress (at most every 250 ms; dropped when the channel
    /// is full).
    Progress(AttackProgress),
    /// No new requests start until resumed; `in_flight` ones still finish.
    Paused {
        /// Progress at the pause.
        progress: AttackProgress,
        /// Requests still in flight.
        in_flight: usize,
        /// Why the attack paused itself (an upstream proxy refused the
        /// login); `None`: the user paused it.
        reason: Option<Arc<str>>,
        /// The refused request may have reached the target all the same,
        /// and a resume sends it once more.
        may_have_arrived: bool,
    },
    /// Requests start again.
    Resumed,
    /// The attack ended: always the last event.
    Ended {
        /// Why.
        end: AttackEnd,
        /// Final counters.
        progress: AttackProgress,
    },
}

/// Entry points of the attack runner.
#[derive(Debug, Clone, Copy)]
pub struct Attack;

/// Result of [`Attack::start`].
#[derive(Debug)]
pub enum AttackStart {
    /// The target was in scope: the attack is running.
    Running(AttackHandle),
    /// The target is out of scope: show the user, then
    /// [`PreparedAttack::confirm`] or drop.
    NeedsConfirmation(Box<PreparedAttack>),
}

impl Attack {
    /// Validates `config`, counts the payload sets (off the runtime) and
    /// checks the target host against `policy`. `Denied` is an error;
    /// nothing is sent either way.
    pub async fn prepare(
        config: AttackConfig,
        client: Client,
        history: Option<HistoryStore>,
        policy: Arc<dyn TargetPolicy>,
    ) -> Result<PreparedAttack, AttackError> {
        let host = scope_host(&config.target);
        let decision = policy.check(&host);
        if decision == Decision::Denied {
            return Err(AttackError::Denied { host });
        }
        let o = &config.options;
        if !(1..=MAX_CONCURRENCY).contains(&o.concurrency) {
            return Err(AttackError::InvalidOptions(format!(
                "concurrency must be between 1 and {MAX_CONCURRENCY}"
            )));
        }
        if !(1..=MAX_EVENT_CAPACITY).contains(&o.event_capacity) {
            return Err(AttackError::InvalidOptions(format!(
                "event capacity must be between 1 and {MAX_EVENT_CAPACITY}"
            )));
        }
        // The throttle (base/jitter) needs no validation: `Throttle` clamps
        // both fields to a safe range at construction (RT1).
        // Re-validate: the points may have been built for another template.
        let points = InsertionPoints::new(&config.template, config.points.as_slice().to_vec())?;
        let processors = config
            .payload_sets
            .iter()
            .enumerate()
            .map(|(set, c)| {
                Processor::new(&c.processing)
                    .map_err(|source| AttackError::Processing { set, source })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let grep = Grep::new(
            &config.grep_match,
            &config.grep_extract,
            config.grep_body_only,
        )?;
        let (kind, n_points) = (config.attack_type, points.len());
        let sets: Vec<PayloadSet> = config.payload_sets.iter().map(|c| c.set.clone()).collect();
        for s in &sets {
            s.validate().map_err(PlanError::from)?;
        }
        if sets.iter().any(|s| matches!(s, PayloadSet::Oracle(_))) {
            match &config.oracle {
                None => return Err(AttackError::Oracle("Oracle is not configured".into())),
                Some(m) => m.ready().map_err(|e| AttackError::Oracle(e.to_string()))?,
            }
        }
        let plan = tokio::task::spawn_blocking(move || AttackPlan::new(kind, n_points, sets))
            .await
            .map_err(|_| AttackError::NoRuntime)??;
        // CQ-11: a count no run can finish is refused here, before the
        // scope question and before anything is sent.
        plan.check_sendable()?;
        Ok(PreparedAttack {
            host,
            decision,
            plan,
            inner: Prepared {
                config: AttackConfig { points, ..config },
                client,
                history,
                policy,
                processors,
                grep,
            },
        })
    }

    /// [`prepare`](Self::prepare), then start at once if the target is in
    /// scope; otherwise hand back the prepared attack for confirmation.
    pub async fn start(
        config: AttackConfig,
        client: Client,
        history: Option<HistoryStore>,
        policy: Arc<dyn TargetPolicy>,
    ) -> Result<AttackStart, AttackError> {
        let prepared = Self::prepare(config, client, history, policy).await?;
        match prepared.decision {
            Decision::Allowed => prepared.start().map(AttackStart::Running),
            _ => Ok(AttackStart::NeedsConfirmation(Box::new(prepared))),
        }
    }
}

/// The host string a [`TargetPolicy`] is asked about (lower-case, no
/// trailing dot, no brackets or port).
fn scope_host(target: &Target) -> String {
    target.host.trim_end_matches('.').to_ascii_lowercase()
}

struct Prepared {
    config: AttackConfig,
    client: Client,
    history: Option<HistoryStore>,
    policy: Arc<dyn TargetPolicy>,
    processors: Vec<Processor>,
    grep: Grep,
}

/// A validated, counted attack waiting to start. Its scope verdict can only
/// come from [`Attack::prepare`], and the configuration cannot be changed
/// after it was checked.
pub struct PreparedAttack {
    host: String,
    decision: Decision,
    plan: AttackPlan,
    inner: Prepared,
}

impl fmt::Debug for PreparedAttack {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PreparedAttack")
            .field("host", &self.host)
            .field("decision", &self.decision)
            .field("total", &self.plan.total())
            .finish()
    }
}

impl PreparedAttack {
    /// The scope verdict for the target host (`Allowed` or
    /// `NeedsConfirmation`).
    pub fn decision(&self) -> Decision {
        self.decision
    }

    /// The host the verdict is for.
    pub fn host(&self) -> &str {
        &self.host
    }

    /// The target requests go to.
    pub fn target(&self) -> &Target {
        &self.inner.config.target
    }

    /// Requests in the whole plan.
    pub fn total(&self) -> u64 {
        self.plan.total()
    }

    /// Requests this run will send (from the start index on).
    pub fn remaining(&self) -> u64 {
        self.plan
            .total()
            .saturating_sub(self.inner.config.start_index)
    }

    /// Starts an in-scope attack; an out-of-scope one needs
    /// [`confirm`](Self::confirm) instead.
    pub fn start(self) -> Result<AttackHandle, AttackError> {
        match self.decision {
            Decision::Allowed => self.launch(),
            _ => Err(AttackError::NeedsConfirmation { host: self.host }),
        }
    }

    /// Starts the attack after the user explicitly confirmed it.
    pub fn confirm(self) -> Result<AttackHandle, AttackError> {
        match self.decision {
            Decision::Allowed | Decision::NeedsConfirmation => self.launch(),
            Decision::Denied => Err(AttackError::Denied { host: self.host }),
        }
    }

    fn launch(self) -> Result<AttackHandle, AttackError> {
        let rt = tokio::runtime::Handle::try_current().map_err(|_| AttackError::NoRuntime)?;
        let Prepared {
            config,
            client,
            history,
            policy,
            processors,
            grep,
        } = self.inner;
        let opts = config.options.clone();
        let total = self.plan.total();
        let start_index = config.start_index.min(total);
        let (events_tx, events_rx) = mpsc::channel(opts.event_capacity);
        let (gate, pause_rx) = watch::channel(Gate::Open);
        let gate = Arc::new(gate);
        let cancel = CancellationToken::new();
        let stats = Arc::new(Stats::new(total, start_index));
        let recorder = {
            let _guard = rt.enter();
            history.map(Recorder::spawn)
        };
        let shared = Arc::new(Shared {
            client,
            target: config.target.clone(),
            policy,
            confirmed: self.decision == Decision::NeedsConfirmation,
            grep,
            opts: opts.clone(),
            recorder,
            pace: Pace::new(opts.throttle),
            events: events_tx,
            stats: stats.clone(),
            cancel: cancel.clone(),
            gate: gate.clone(),
            baseline: OnceLock::new(),
        });
        let (jobs_tx, jobs_rx) = mpsc::channel(opts.concurrency);
        let oracle = config.oracle.clone().and_then(|minter| {
            let sets: Vec<Option<OraclePayloads>> = config
                .payload_sets
                .iter()
                .map(|c| match &c.set {
                    PayloadSet::Oracle(p) => Some(*p),
                    _ => None,
                })
                .collect();
            sets.iter().any(Option::is_some).then(|| Oracle {
                minter,
                sets,
                note: config.oracle_note.clone(),
                pending: std::cell::RefCell::new(Vec::new()),
            })
        });
        let producer = Producer {
            oracle,
            plan: self.plan,
            template: config.template,
            points: config.points,
            processors,
            build: BuildOptions {
                update_content_length: opts.update_content_length,
            },
            start: start_index,
            cancel: cancel.clone(),
        };
        let upstream = shared.client.config().upstream.clone();
        let join = rt.spawn(coordinate(shared, producer, jobs_tx, jobs_rx, pause_rx));
        Ok(AttackHandle {
            events: events_rx,
            gate,
            upstream,
            cancel: cancel.clone(),
            guard: Some(cancel.drop_guard()),
            total,
            join: Some(join),
        })
    }
}

/// A running attack: its event stream and controls. Dropping the handle
/// cancels the attack.
#[derive(Debug)]
pub struct AttackHandle {
    events: mpsc::Receiver<AttackEvent>,
    gate: Arc<watch::Sender<Gate>>,
    upstream: Upstream,
    cancel: CancellationToken,
    guard: Option<DropGuard>,
    total: u64,
    join: Option<JoinHandle<AttackProgress>>,
}

impl AttackHandle {
    /// Next event; `None` once the attack has ended and every event was read.
    pub async fn next_event(&mut self) -> Option<AttackEvent> {
        self.events.recv().await
    }

    /// The event receiver, for `select!` loops.
    pub fn events_mut(&mut self) -> &mut mpsc::Receiver<AttackEvent> {
        &mut self.events
    }

    /// Requests in the whole plan.
    pub fn total(&self) -> u64 {
        self.total
    }

    /// Stops starting new requests (in-flight ones finish).
    pub fn pause(&self) {
        self.gate.send_if_modified(|gate| {
            let open = *gate == Gate::Open;
            if open {
                *gate = Gate::Paused(None);
            }
            open
        });
    }

    /// Starts requests again after [`pause`](Self::pause), or after the
    /// attack paused itself ([`AttackEvent::Paused`]): the login that the
    /// upstream proxy refused may then be sent once more.
    pub fn resume(&self) {
        if let Gate::Paused(Some(refused)) = self.gate.borrow().clone() {
            self.upstream.allow_login_again(&refused.proxy);
        }
        self.gate.send_replace(Gate::Open);
    }

    /// True while paused.
    pub fn is_paused(&self) -> bool {
        *self.gate.borrow() != Gate::Open
    }

    /// Cancels the attack: in-flight requests are dropped at once.
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    /// True once the attack has ended (events may still be queued).
    pub fn is_finished(&self) -> bool {
        self.join.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Reads (and discards) the remaining events until the attack ends,
    /// returning the final counters. Cancels only an attack that paused
    /// itself, as nobody is left to resume it.
    pub async fn wait(mut self) -> AttackProgress {
        while let Some(event) = self.events.recv().await {
            if matches!(
                event,
                AttackEvent::Paused {
                    reason: Some(_),
                    ..
                }
            ) {
                self.cancel.cancel();
            }
        }
        if let Some(guard) = self.guard.take() {
            guard.disarm();
        }
        match self.join.take() {
            Some(j) => j.await.unwrap_or_default(),
            None => AttackProgress::default(),
        }
    }
}

// ---- shared state ----------------------------------------------------------

/// Whether requests may start.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Gate {
    Open,
    /// By the user, or by the attack itself for this reason.
    Paused(Option<LoginRefused>),
}

/// An upstream proxy that refused the login.
#[derive(Debug, Clone, PartialEq, Eq)]
struct LoginRefused {
    /// The proxy's label.
    proxy: Arc<str>,
    /// The error, as the user reads it.
    reason: Arc<str>,
    /// The request that waits for the resume was written before the refusal
    /// came, so the target may have got it.
    may_have_arrived: bool,
}

/// Counters plus the contiguous-completion watermark used for resuming.
#[derive(Debug)]
struct Stats {
    total: u64,
    done: AtomicU64,
    errors: AtomicU64,
    skipped: AtomicU64,
    in_flight: AtomicUsize,
    /// Held while a worker admits a request (pause check plus the
    /// `in_flight` increment), while it moves one from in flight to done,
    /// and while the pause event reads both, so `Paused`'s `done +
    /// in_flight` is exact: a request is counted once at the pause or waits
    /// for the resume, never sent uncounted after `Paused`.
    admit: Mutex<()>,
    watermark: Mutex<Watermark>,
    failure: Mutex<Option<String>>,
}

/// Lowest request number not yet done, given out-of-order completions.
#[derive(Debug)]
struct Watermark {
    next: u64,
    ahead: BTreeSet<u64>,
}

impl Watermark {
    fn complete(&mut self, index: u64) {
        if index < self.next {
            return;
        }
        self.ahead.insert(index);
        while self.ahead.remove(&self.next) {
            self.next += 1;
        }
    }
}

impl Stats {
    fn new(total: u64, start: u64) -> Self {
        Self {
            total,
            done: AtomicU64::new(0),
            errors: AtomicU64::new(0),
            skipped: AtomicU64::new(0),
            in_flight: AtomicUsize::new(0),
            admit: Mutex::new(()),
            watermark: Mutex::new(Watermark {
                next: start,
                ahead: BTreeSet::new(),
            }),
            failure: Mutex::new(None),
        }
    }

    fn finish(&self, index: u64) {
        if let Ok(mut w) = self.watermark.lock() {
            w.complete(index);
        }
        self.done.fetch_add(1, Ordering::Relaxed);
    }

    fn snapshot(&self) -> AttackProgress {
        AttackProgress {
            total: self.total,
            done: self.done.load(Ordering::Relaxed),
            errors: self.errors.load(Ordering::Relaxed),
            skipped: self.skipped.load(Ordering::Relaxed),
            resume_index: self.watermark.lock().map_or(0, |w| w.next),
            in_flight: self.in_flight.load(Ordering::Relaxed),
        }
    }
}

struct Shared {
    client: Client,
    target: Target,
    policy: Arc<dyn TargetPolicy>,
    /// The target was out of scope and the user confirmed the run.
    confirmed: bool,
    grep: Grep,
    opts: AttackOptions,
    recorder: Option<Recorder>,
    pace: Pace,
    events: mpsc::Sender<AttackEvent>,
    stats: Arc<Stats>,
    cancel: CancellationToken,
    gate: Arc<watch::Sender<Gate>>,
    /// The baseline's response once it was sent (`None` inside: it got
    /// none); unset when the attack sends no baseline. Set before any
    /// worker starts, so every payload row reads the same one.
    baseline: OnceLock<Option<BaselineRef>>,
}

impl Shared {
    /// Pauses the attack because an upstream proxy refused the login of a
    /// request admitted under `generation` of the upstream setting. If the
    /// setting changed since, the refusal is about the old login and the
    /// attack goes on, unless the request may have arrived: only the user
    /// sends that one again.
    fn pause_for_login(&self, generation: u64, refused: &LoginRefused) {
        let stale = self.client.upstream_generation() != generation;
        if stale && !refused.may_have_arrived {
            return;
        }
        self.gate.send_if_modified(|gate| {
            if let Gate::Paused(Some(first)) = gate {
                // The first refusal stands; a later one can only add that
                // its request may have arrived.
                let adds = refused.may_have_arrived && !first.may_have_arrived;
                first.may_have_arrived |= adds;
                return adds;
            }
            *gate = Gate::Paused(Some(refused.clone()));
            true
        });
    }

    /// Sends an event, waiting for room; false if cancelled or nobody listens.
    async fn emit(&self, event: AttackEvent) -> bool {
        tokio::select! {
            biased;
            _ = self.cancel.cancelled() => false,
            r = self.events.send(event) => {
                if r.is_err() {
                    // The handle is gone: nobody wants the rest.
                    self.cancel.cancel();
                }
                r.is_ok()
            }
        }
    }
}

// ---- producer ----------------------------------------------------------------

/// A unit of work for the workers, in request-number order.
enum Job {
    Send {
        index: u64,
        position: Option<usize>,
        payloads: Vec<Vec<u8>>,
        oracle: Vec<PayloadId>,
        request: HttpMessage,
        /// Each inserted payload as processed and as encoded into its
        /// point (capped), for the reflection check.
        inserted: Vec<(Vec<u8>, Vec<u8>)>,
    },
    Skip {
        index: u64,
    },
    Invalid {
        index: u64,
        position: Option<usize>,
        payloads: Vec<Vec<u8>>,
        oracle: Vec<PayloadId>,
        error: String,
    },
    SourceFailed(PayloadError),
}

/// Oracle minting for the producer (K6).
struct Oracle {
    minter: Arc<dyn PayloadMinter>,
    /// Per payload set: its Oracle settings, if it is one.
    sets: Vec<Option<OraclePayloads>>,
    note: Option<String>,
    /// Minted payloads not recorded yet (flushed every [`RECORD_BATCH`]
    /// and when the producer stops). The producer is one thread.
    pending: std::cell::RefCell<Vec<PayloadRecord>>,
}

impl Oracle {
    /// A fresh payload of set `set` for request `index`, as injected bytes
    /// and id; `None` if `set` is not an Oracle set.
    fn mint(&self, set: usize, index: u64) -> Option<Result<(Vec<u8>, PayloadId), String>> {
        let cfg = self.sets.get(set).copied().flatten()?;
        let custom = cfg.custom_for(index);
        Some(match self.minter.mint(custom.as_deref()) {
            Ok(payload) => {
                let out = (payload.to_string().into_bytes(), payload.id().clone());
                let full = {
                    let mut pending = self.pending.borrow_mut();
                    pending.push(PayloadRecord {
                        payload,
                        created: SystemTime::now(),
                        note: Some(request_note(self.note.as_deref(), index)),
                    });
                    pending.len() >= RECORD_BATCH
                };
                if full {
                    self.flush();
                }
                Ok(out)
            }
            Err(e) => Err(format!("oracle payload: {e}")),
        })
    }

    /// Whether minted payloads wait to be recorded.
    fn has_pending(&self) -> bool {
        !self.pending.borrow().is_empty()
    }

    fn flush(&self) {
        let batch = std::mem::take(&mut *self.pending.borrow_mut());
        if !batch.is_empty() {
            self.minter.record(batch);
        }
    }
}

impl Drop for Oracle {
    fn drop(&mut self) {
        // Payloads already sent (or about to be) are listed even when the
        // attack stops early.
        self.flush();
    }
}

struct Producer {
    oracle: Option<Oracle>,
    plan: AttackPlan,
    template: HttpMessage,
    points: InsertionPoints,
    processors: Vec<Processor>,
    build: BuildOptions,
    start: u64,
    cancel: CancellationToken,
}

impl Producer {
    /// Runs on a blocking thread until the plan is exhausted, the queue
    /// closes or the attack is cancelled.
    fn run(self, jobs: mpsc::Sender<Job>) {
        let iter = match self.plan.requests_from(self.start) {
            Ok(it) => it,
            Err(e) => {
                let _ = jobs.blocking_send(Job::SourceFailed(e));
                return;
            }
        };
        for item in iter {
            if self.cancel.is_cancelled() {
                return;
            }
            let job = match item {
                Ok(req) => self.job(req),
                Err(e) => Job::SourceFailed(e),
            };
            let last = matches!(job, Job::SourceFailed(_));
            if !self.send(&jobs, job) || last {
                return;
            }
        }
    }

    /// Queues `job`, waiting for room; false once the queue is closed.
    ///
    /// With Oracle payloads minted but not recorded yet, a wait
    /// longer than [`RECORD_LINGER`] (a paused or throttled attack) records
    /// them first: they are sent, or about to be, and their interactions
    /// should name their request in the Oracle tab now, not after
    /// another [`RECORD_BATCH`] requests (or never, if hexe is killed
    /// meanwhile). A fast attack never waits that long, so it still
    /// records in full batches (QA K6).
    fn send(&self, jobs: &mpsc::Sender<Job>, job: Job) -> bool {
        let job = match jobs.try_send(job) {
            Ok(()) => return true,
            Err(mpsc::error::TrySendError::Closed(_)) => return false,
            Err(mpsc::error::TrySendError::Full(job)) => job,
        };
        if let Some(oracle) = self.oracle.as_ref().filter(|c| c.has_pending()) {
            if let Ok(rt) = tokio::runtime::Handle::try_current() {
                // On the producer's blocking thread, like blocking_send.
                let room = rt.block_on(tokio::time::timeout(RECORD_LINGER, jobs.reserve()));
                match room {
                    Ok(Ok(permit)) => {
                        permit.send(job);
                        return true;
                    }
                    Ok(Err(_)) => return false,
                    Err(_) => oracle.flush(),
                }
            }
        }
        jobs.blocking_send(job).is_ok()
    }

    fn job(&self, req: PlannedRequest) -> Job {
        let index = req.index;
        let single = self.plan.kind() == AttackType::Single;
        let position = single
            .then(|| req.assignments.first().map(|a| a.point))
            .flatten();
        let mut processed: Vec<(usize, Vec<u8>)> = Vec::with_capacity(req.assignments.len());
        // The generator's payload before processing, per processed entry.
        let mut raws: Vec<Vec<u8>> = Vec::with_capacity(req.assignments.len());
        let mut shown: Vec<Vec<u8>> = Vec::new();
        let mut seen_sets: Vec<usize> = Vec::new();
        // Oracle sets: one fresh payload per set and request, minted
        // before processing (Mirror reuses it in every position).
        let mut minted: Vec<(usize, Vec<u8>)> = Vec::new();
        let mut oracle: Vec<PayloadId> = Vec::new();
        for a in &req.assignments {
            let Some(point) = self.points.get(a.point) else {
                continue;
            };
            let mut raw = &a.payload;
            if let Some(minter) = &self.oracle {
                if !minted.iter().any(|(s, _)| *s == a.set) {
                    match minter.mint(a.set, index) {
                        None => {}
                        Some(Ok((bytes, id))) => {
                            oracle.push(id);
                            minted.push((a.set, bytes));
                        }
                        Some(Err(error)) => {
                            return Job::Invalid {
                                index,
                                position,
                                payloads: shown,
                                oracle,
                                error,
                            }
                        }
                    }
                }
                if let Some((_, bytes)) = minted.iter().find(|(s, _)| *s == a.set) {
                    raw = bytes;
                }
            }
            let proc = self.processors.get(a.set).cloned().unwrap_or_default();
            match proc.process(raw, &point.base_value) {
                Ok(Processed::Use(v)) => {
                    if !seen_sets.contains(&a.set) {
                        seen_sets.push(a.set);
                        shown.push(cap(&v));
                    }
                    processed.push((a.point, v));
                    raws.push(cap(raw));
                }
                Ok(Processed::Skip) => return Job::Skip { index },
                Err(e) => {
                    return Job::Invalid {
                        index,
                        position,
                        payloads: req
                            .assignments
                            .iter()
                            .map(|a| {
                                minted
                                    .iter()
                                    .find(|(s, _)| *s == a.set)
                                    .map_or_else(|| cap(&a.payload), |(_, b)| cap(b))
                            })
                            .collect(),
                        oracle,
                        error: format!("payload processing: {e}"),
                    }
                }
            }
        }
        let assignments: Vec<_> = processed
            .iter()
            .filter_map(|(p, v)| Some((self.points.get(*p)?, v.as_slice())))
            .collect();
        // Reflection forms: the generator's payload and the processed one
        // (`raw`), each with what was inserted (after the point's encoding).
        let mut inserted: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
        for ((p, v), raw) in processed.iter().zip(&raws) {
            let Some(point) = self.points.get(*p) else {
                continue;
            };
            let enc = cap(&point.encode(v));
            for form in [(raw.clone(), enc.clone()), (cap(v), enc.clone())] {
                if !inserted.contains(&form) {
                    inserted.push(form);
                }
            }
        }
        match build_request(&self.template, &assignments, self.build) {
            Ok(request) => Job::Send {
                index,
                position,
                payloads: shown,
                oracle,
                request,
                inserted,
            },
            Err(e) => Job::Invalid {
                index,
                position,
                payloads: shown,
                oracle,
                error: format!("building request: {e}"),
            },
        }
    }
}

fn cap(p: &[u8]) -> Vec<u8> {
    p.get(..p.len().min(MAX_RESULT_PAYLOAD))
        .unwrap_or_default()
        .to_vec()
}

// ---- coordinator and workers -----------------------------------------------

async fn coordinate(
    shared: Arc<Shared>,
    producer: Producer,
    jobs_tx: mpsc::Sender<Job>,
    jobs_rx: mpsc::Receiver<Job>,
    mut pause: watch::Receiver<Gate>,
) -> AttackProgress {
    let cancel = shared.cancel.clone();
    let stats = shared.stats.clone();
    let started = AttackEvent::Started {
        total: stats.total,
        start_index: producer.start,
    };
    if !shared.emit(started).await {
        return stats.snapshot();
    }
    if shared.opts.baseline {
        // Before the producer and the workers: every payload row compares
        // with the same baseline. A cancel here falls through to the loop,
        // which reports it.
        let template = producer.template.clone();
        if !send_baseline(&shared, &template, &mut pause).await && !cancel.is_cancelled() {
            return stats.snapshot();
        }
    }
    let producer_task = tokio::task::spawn_blocking(move || producer.run(jobs_tx));
    let jobs = Arc::new(tokio::sync::Mutex::new(jobs_rx));
    let mut workers = JoinSet::new();
    for _ in 0..shared.opts.concurrency {
        workers.spawn(worker(shared.clone(), jobs.clone(), pause.clone()));
    }
    drop(jobs);
    let mut tick = tokio::time::interval(PROGRESS_EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut last = stats.snapshot();
    let mut pause_open = true;
    let end = loop {
        tokio::select! {
            _ = cancel.cancelled() => {
                workers.abort_all();
                // A worker panic cancels too; report it as a failure.
                let failure = stats.failure.lock().ok().and_then(|mut f| f.take());
                break failure.map_or(AttackEnd::Cancelled, AttackEnd::Failed);
            }
            changed = pause.changed(), if pause_open => {
                if changed.is_err() {
                    pause_open = false;
                    continue;
                }
                let gate = pause.borrow_and_update().clone();
                let event = if let Gate::Paused(refused) = gate {
                    // Under the admit lock: every worker past it either saw
                    // the pause or is counted here.
                    let _admit = stats.admit.lock().unwrap_or_else(PoisonError::into_inner);
                    AttackEvent::Paused {
                        may_have_arrived: refused.as_ref().is_some_and(|r| r.may_have_arrived),
                        progress: stats.snapshot(),
                        in_flight: stats.in_flight.load(Ordering::Relaxed),
                        reason: refused.map(|r| r.reason),
                    }
                } else {
                    AttackEvent::Resumed
                };
                shared.emit(event).await;
            }
            _ = tick.tick() => {
                let now = stats.snapshot();
                if now != last {
                    // Coalescible: drop it rather than wait when the UI lags.
                    let _ = shared.events.try_send(AttackEvent::Progress(now));
                    last = now;
                }
            }
            joined = workers.join_next() => {
                if let Some(Err(e)) = &joined {
                    if e.is_panic() {
                        record_failure_once(&stats, "an attack worker panicked");
                        cancel.cancel();
                    }
                }
                if joined.is_none() {
                    let failure = stats.failure.lock().ok().and_then(|mut f| f.take());
                    break match failure {
                        Some(e) => AttackEnd::Failed(e),
                        None if cancel.is_cancelled() => AttackEnd::Cancelled,
                        None => AttackEnd::Finished,
                    };
                }
            }
        }
    };
    // Make sure the producer stops (it also notices the closed queue).
    cancel_if(&end, &cancel);
    while workers.join_next().await.is_some() {}
    // "Finished" also needs the producer to have walked the whole plan: a
    // panicking payload generator or processor closes the queue early too.
    let end = match end {
        AttackEnd::Finished => match producer_task.await {
            Err(e) if e.is_panic() => {
                AttackEnd::Failed("a payload generator or processor panicked".into())
            }
            _ => AttackEnd::Finished,
        },
        other => {
            drop(producer_task);
            other
        }
    };
    let progress = stats.snapshot();
    // The final event is delivered even after a cancel, unless nobody
    // listens any more.
    let _ = shared
        .events
        .send(AttackEvent::Ended { end, progress })
        .await;
    progress
}

fn record_failure_once(stats: &Stats, message: &str) {
    if let Ok(mut f) = stats.failure.lock() {
        f.get_or_insert_with(|| message.to_owned());
    }
}

fn cancel_if(end: &AttackEnd, cancel: &CancellationToken) {
    if !matches!(end, AttackEnd::Finished) {
        cancel.cancel();
    }
}

/// Waits until not paused; false if cancelled.
async fn unpaused(pause: &mut watch::Receiver<Gate>, cancel: &CancellationToken) -> bool {
    loop {
        if *pause.borrow_and_update() == Gate::Open {
            return true;
        }
        tokio::select! {
            _ = cancel.cancelled() => return false,
            r = pause.changed() => if r.is_err() { return !cancel.is_cancelled(); },
        }
    }
}

async fn worker(
    shared: Arc<Shared>,
    jobs: Arc<tokio::sync::Mutex<mpsc::Receiver<Job>>>,
    mut pause: watch::Receiver<Gate>,
) {
    let cancel = shared.cancel.clone();
    let mut conn: Option<Connection> = None;
    loop {
        if !unpaused(&mut pause, &cancel).await {
            return;
        }
        let job = {
            let mut rx = jobs.lock().await;
            tokio::select! {
                _ = cancel.cancelled() => return,
                j = rx.recv() => j,
            }
        };
        let Some(job) = job else {
            return;
        };
        // A job taken just as the attack was paused waits for the resume.
        if !unpaused(&mut pause, &cancel).await {
            return;
        }
        let event = match job {
            Job::SourceFailed(e) => {
                record_failure_once(&shared.stats, &e.to_string());
                return;
            }
            Job::Skip { index } => {
                shared.stats.skipped.fetch_add(1, Ordering::Relaxed);
                shared.stats.finish(index);
                AttackEvent::Skipped { index }
            }
            Job::Invalid {
                index,
                position,
                payloads,
                oracle,
                error,
            } => {
                shared.stats.errors.fetch_add(1, Ordering::Relaxed);
                shared.stats.finish(index);
                let diff = shared.baseline.get().map(|b| {
                    b.as_ref()
                        .map_or_else(BaselineDiff::unknown, |b| b.compare(None))
                });
                AttackEvent::Result(Box::new(AttackResult {
                    position,
                    payloads,
                    error: Some(error),
                    oracle,
                    diff,
                    ..AttackResult::new(index)
                }))
            }
            Job::Send {
                index,
                position,
                payloads,
                oracle,
                request,
                inserted,
            } => {
                let (mut result, response) = loop {
                    // Admitted (and counted in flight) only while not paused,
                    // checked under the lock the pause event reads under.
                    loop {
                        {
                            let _admit = shared
                                .stats
                                .admit
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner);
                            if *pause.borrow() == Gate::Open {
                                shared.stats.in_flight.fetch_add(1, Ordering::Relaxed);
                                break;
                            }
                        }
                        if !unpaused(&mut pause, &cancel).await {
                            return;
                        }
                    }
                    let generation = shared.client.upstream_generation();
                    let Some(sent) = execute(&shared, &mut conn, &request).await else {
                        shared.stats.in_flight.fetch_sub(1, Ordering::Relaxed);
                        return; // cancelled
                    };
                    if let Some(refused) = &sent.refused {
                        let _admit = shared
                            .stats
                            .admit
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
                        shared.pause_for_login(generation, &refused.login);
                        if refused.again {
                            // No answer to keep: this payload waits for the
                            // resume and is sent then (a second time, if
                            // `may_have_arrived`).
                            shared.stats.in_flight.fetch_sub(1, Ordering::Relaxed);
                            continue;
                        }
                    }
                    break (sent.result, sent.response);
                };
                analyze(&shared, &mut result, response.as_ref(), &inserted);
                result.index = index;
                result.position = position;
                result.payloads = payloads;
                result.oracle = oracle;
                if result.error.is_some() {
                    shared.stats.errors.fetch_add(1, Ordering::Relaxed);
                }
                {
                    // Out of flight and done in one step for the pause
                    // event's snapshot: `done + in_flight` is exact there.
                    let _admit = shared
                        .stats
                        .admit
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    shared.stats.in_flight.fetch_sub(1, Ordering::Relaxed);
                    shared.stats.finish(index);
                }
                AttackEvent::Result(Box::new(result))
            }
        };
        if !shared.emit(event).await {
            return;
        }
    }
}

/// Why one attempt failed.
enum Failure {
    Net(NetError),
    Timeout(Duration),
    Cancelled,
}

impl Failure {
    /// True if the failure happened before any request byte could have
    /// reached the server (resolve, TCP connect, TLS handshake). An upstream
    /// proxy that said no will say it again, so that does not count.
    fn before_send(&self) -> bool {
        match self {
            Self::Net(NetError::UpstreamProxy { why, .. }) => why.may_pass(),
            Self::Net(e) => {
                e.is_connect()
                    || matches!(
                        e,
                        NetError::Tls { .. } | NetError::Timeout("connecting" | "in TLS handshake")
                    )
            }
            Self::Timeout(_) | Self::Cancelled => false,
        }
    }

    /// Whether another attempt may be made; `resend_ok` says whether a
    /// request that may already have reached the server may be sent again.
    fn retryable(&self, resend_ok: bool) -> bool {
        if self.before_send() {
            return true;
        }
        resend_ok
            && match self {
                Self::Timeout(_) => true,
                Self::Cancelled => false,
                Self::Net(e) => {
                    e.is_timeout() || matches!(e, NetError::Io(_) | NetError::NoResponse)
                }
            }
    }

    fn is_timeout(&self) -> bool {
        match self {
            Self::Timeout(_) => true,
            Self::Net(e) => e.is_timeout(),
            Self::Cancelled => false,
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Net(e) => write!(f, "{e}"),
            Self::Timeout(d) => write!(f, "timed out after {d:?}"),
            Self::Cancelled => f.write_str("cancelled"),
        }
    }
}

impl From<NetError> for Failure {
    fn from(e: NetError) -> Self {
        match e {
            NetError::Cancelled => Self::Cancelled,
            e => Self::Net(e),
        }
    }
}

/// Fills a result's metrics, baseline diff and reflection from its final
/// response (QC3): bounded work on the worker that has the response.
fn analyze(
    shared: &Shared,
    result: &mut AttackResult,
    response: Option<&HttpMessage>,
    inserted: &[(Vec<u8>, Vec<u8>)],
) {
    // Decoded once (de-chunked, content-decoded, bounded): the counts, the
    // similarity and the reflection all read the same body.
    let body = response.map(analysis_body);
    let body = body.as_deref().unwrap_or_default();
    result.metrics = response.map(|_| ResponseMetrics::of_body(body));
    let base = shared.baseline.get();
    result.diff = base.map(|b| {
        b.as_ref()
            .map_or_else(BaselineDiff::unknown, |b| b.compare_body(response, body))
    });
    if let Some(r) = response {
        let forms: Vec<(&[u8], &[u8])> = inserted
            .iter()
            .map(|(raw, enc)| (raw.as_slice(), enc.as_slice()))
            .collect();
        let hay = reflection_haystack_with(r, body);
        // The baseline's per-form counts are computed once for the run
        // (QA-2416), not rescanned per row.
        result.reflected = match base.and_then(Option::as_ref) {
            Some(b) => b.reflection(&hay, &forms),
            None => reflection(&hay, &forms, None),
        };
    }
}

/// Sends the unmodified template as the baseline row (QC3) before any
/// worker starts, and keeps its response for the payload rows. Honours
/// pause and cancel; `false` once cancelled or nobody listens. The
/// coordinator does not run yet, so a refused proxy login is reported here.
async fn send_baseline(
    shared: &Shared,
    template: &HttpMessage,
    pause: &mut watch::Receiver<Gate>,
) -> bool {
    let mut conn = None;
    let (mut result, response) = loop {
        if !unpaused(pause, &shared.cancel).await {
            return false;
        }
        let generation = shared.client.upstream_generation();
        let Some(sent) = execute(shared, &mut conn, template).await else {
            return false;
        };
        if let Some(refused) = &sent.refused {
            shared.pause_for_login(generation, &refused.login);
            if refused.again {
                let gate = pause.borrow_and_update().clone();
                if let Gate::Paused(refused) = gate {
                    let paused = AttackEvent::Paused {
                        may_have_arrived: refused.as_ref().is_some_and(|r| r.may_have_arrived),
                        progress: shared.stats.snapshot(),
                        in_flight: 0,
                        reason: refused.map(|r| r.reason),
                    };
                    if !shared.emit(paused).await
                        || !unpaused(pause, &shared.cancel).await
                        || !shared.emit(AttackEvent::Resumed).await
                    {
                        return false;
                    }
                }
                continue;
            }
        }
        break (sent.result, sent.response);
    };
    result.baseline = true;
    result.metrics = response.as_ref().map(ResponseMetrics::of_response);
    let reference = response
        .as_ref()
        .filter(|_| result.error.is_none())
        .map(BaselineRef::new);
    result.diff = Some(if reference.is_some() {
        BaselineDiff::baseline()
    } else {
        BaselineDiff::unknown()
    });
    let _ = shared.baseline.set(reference);
    shared.emit(AttackEvent::Result(Box::new(result))).await
}

/// What [`execute`] did.
struct Sent {
    result: AttackResult,
    /// The final response (none: it failed).
    response: Option<HttpMessage>,
    /// An upstream proxy refused the login.
    refused: Option<Refused>,
}

/// A login an upstream proxy refused.
struct Refused {
    login: LoginRefused,
    /// For the request itself, which is sent again on resume; false: for a
    /// redirect after it, which is not. Nothing reached the target if the
    /// proxy refused a tunnel (`CONNECT`, SOCKS5). Without one the `407`
    /// answers a request already written, and may be the target's own:
    /// [`LoginRefused::may_have_arrived`].
    again: bool,
}

impl Refused {
    fn of(e: &Failure, again: bool) -> Option<Self> {
        let Failure::Net(net) = e else {
            return None;
        };
        Some(Self {
            login: LoginRefused {
                proxy: net.login_refused_by()?.into(),
                reason: e.to_string().into(),
                may_have_arrived: again && after_send(net),
            },
            again,
        })
    }
}

/// True if the login was refused after the request was written. The error
/// does not say so yet, so the user is not told: its typed field goes here,
/// and the tests' stand-in goes then.
#[cfg(not(test))]
fn after_send(_: &NetError) -> bool {
    false
}

#[cfg(test)]
fn after_send(_: &NetError) -> bool {
    tests::AFTER_SEND.get()
}

/// Sends one request with retries and redirects; `None` if cancelled.
async fn execute(
    shared: &Shared,
    conn: &mut Option<Connection>,
    request: &HttpMessage,
) -> Option<Sent> {
    let mut result = AttackResult::new(0);
    let mut refused = None;
    if !shared.pace.wait(&shared.cancel).await {
        return None;
    }
    let resend_ok = shared.opts.retry_non_idempotent || is_idempotent(request);
    let at = SystemTime::now();
    let first = loop {
        let started = Instant::now();
        match attempt(shared, conn, request).await {
            Ok(x) => break Ok((x, started.elapsed())),
            Err(Failure::Cancelled) => return None,
            Err(e) if e.retryable(resend_ok) && result.retries < shared.opts.retries => {
                result.retries += 1;
                tokio::select! {
                    _ = shared.cancel.cancelled() => return None,
                    _ = tokio::time::sleep(shared.opts.retry_delay) => {}
                }
            }
            Err(e) => break Err(e),
        }
    };
    let (x, elapsed) = match first {
        Ok(v) => v,
        Err(e) => {
            result.history_id = record_failure(shared, &shared.target, request, at, &e).await;
            result.error = Some(e.to_string());
            result.timed_out = e.is_timeout();
            return Some(Sent {
                result,
                response: None,
                refused: Refused::of(&e, true),
            });
        }
    };
    result.time_ms = Some(u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX));
    result.history_id = record(shared, &shared.target, &x, at).await;
    let mut last = (shared.target.clone(), x.request, x.response);
    // Redirects: off by default; only to URLs the policy allows.
    loop {
        let loc = match next_hop(shared, &last, result.redirects) {
            Hop::Done => break,
            Hop::Held(held) => {
                result.held = Some(held);
                break;
            }
            Hop::Follow(loc) => loc,
        };
        let from = last.0.clone();
        let Ok(next) =
            redirect::next_request(&last.1, last.2.status_code().unwrap_or(0), &from, &loc)
        else {
            result.held = Some(HeldRedirect::new(HeldReason::NoAddress, Some(&loc.target)));
            break;
        };
        let at = SystemTime::now();
        match timed(
            shared,
            shared
                .client
                .send(&loc.target, &next, &send_options(shared)),
        )
        .await
        {
            Ok(x) => {
                record(shared, &loc.target, &x, at).await;
                result.redirects += 1;
                last = (loc.target, x.request, x.response);
            }
            Err(Failure::Cancelled) => return None,
            Err(e) => {
                record_failure(shared, &loc.target, &next, at, &e).await;
                result.error = Some(format!("following redirect to {}: {e}", loc.target));
                result.timed_out = e.is_timeout();
                refused = Refused::of(&e, false);
                break;
            }
        }
    }
    let response = last.2;
    result.status = response.status_code();
    result.length = Some(response.len());
    let (matched, extracted) = shared.grep.run(response.as_bytes(), response.body());
    result.matched_grep = matched;
    result.extracted = extracted;
    Some(Sent {
        result,
        response: Some(response),
        refused,
    })
}

/// RFC 9110 §9.2.2 idempotent methods (case-sensitive, as on the wire).
fn is_idempotent(request: &HttpMessage) -> bool {
    matches!(
        request.method(),
        Some(b"GET" | b"HEAD" | b"OPTIONS" | b"TRACE" | b"PUT" | b"DELETE")
    )
}

fn send_options(shared: &Shared) -> SendOptions {
    SendOptions {
        cancel: Some(shared.cancel.clone()),
        max_response_body: shared.opts.max_response_body,
    }
}

/// Applies the per-request timeout to `fut`.
async fn timed(
    shared: &Shared,
    fut: impl std::future::Future<Output = Result<Exchange, NetError>>,
) -> Result<Exchange, Failure> {
    match shared.opts.timeout {
        Some(t) => tokio::time::timeout(t, fut)
            .await
            .map_err(|_| Failure::Timeout(t))?
            .map_err(Failure::from),
        None => fut.await.map_err(Failure::from),
    }
}

/// One attempt: over the kept-alive connection if there is a usable one
/// (falling back to a fresh connection once if it turns out stale), else a
/// fresh connection.
async fn attempt(
    shared: &Shared,
    conn: &mut Option<Connection>,
    request: &HttpMessage,
) -> Result<Exchange, Failure> {
    let opts = send_options(shared);
    let work = async {
        if let Some(c) = conn
            .as_mut()
            .filter(|c| c.is_reusable() && c.carries(request))
        {
            match c.send(request, &opts).await {
                Ok(x) => return Ok((x, true)),
                // The server closed the idle connection: not a failure of
                // this request, try a fresh one.
                Err(NetError::NoResponse | NetError::Io(_)) => {}
                Err(e) => return Err(e),
            }
        }
        let mut fresh = shared
            .client
            .connect_for(&shared.target, request, h2conv::is_h2(request))
            .await?;
        let x = fresh.send(request, &opts).await?;
        *conn = Some(fresh);
        Ok((x, false))
    };
    let out = timed_pair(shared, work).await;
    match out {
        Ok((x, _)) => {
            if !shared.opts.reuse_connections || !conn.as_ref().is_some_and(Connection::is_reusable)
            {
                *conn = None;
            }
            Ok(x)
        }
        Err(e) => {
            *conn = None;
            Err(e)
        }
    }
}

async fn timed_pair(
    shared: &Shared,
    fut: impl std::future::Future<Output = Result<(Exchange, bool), NetError>>,
) -> Result<(Exchange, bool), Failure> {
    let fut = async {
        tokio::select! {
            _ = shared.cancel.cancelled() => Err(NetError::Cancelled),
            r = fut => r,
        }
    };
    match shared.opts.timeout {
        Some(t) => tokio::time::timeout(t, fut)
            .await
            .map_err(|_| Failure::Timeout(t))?
            .map_err(Failure::from),
        None => fut.await.map_err(Failure::from),
    }
}

/// What a response asks for next.
enum Hop {
    /// Not a redirect, or redirects are never followed.
    Done,
    /// A redirect the options or the scope do not allow.
    Held(HeldRedirect),
    /// A redirect to follow.
    Follow(redirect::Location),
}

/// The next redirect hop, if the options and the scope policy allow it.
fn next_hop(shared: &Shared, last: &(Target, HttpMessage, HttpMessage), followed: u32) -> Hop {
    let (target, request, response) = last;
    let opts = &shared.opts;
    if opts.redirects == RedirectPolicy::Never
        || !redirect::is_redirect(response.status_code().unwrap_or(0))
    {
        return Hop::Done;
    }
    let Some(loc) = response
        .header_value("location")
        .and_then(|l| redirect::resolve(target, request, l))
    else {
        return Hop::Held(HeldRedirect::new(HeldReason::NoAddress, None));
    };
    let same = redirect::same_origin(&loc.target, &shared.target);
    let refused = if !same && opts.redirects != RedirectPolicy::Always {
        Some(HeldReason::OtherOrigin)
    } else {
        // Every hop is asked about as a URL, the attack's own origin
        // included, so path, port and scheme rules hold (RITUALVIEW-1).
        let host = scope_host(&loc.target);
        let path = String::from_utf8_lossy(&loc.path);
        let url = UrlParts::new(loc.target.scheme, &host, loc.target.port, &path);
        match shared.policy.check_url(&url) {
            Decision::Allowed => None,
            // The user's yes to an out-of-scope target covers its origin
            // only.
            Decision::NeedsConfirmation if same && shared.confirmed => None,
            Decision::NeedsConfirmation => Some(HeldReason::OutOfScope),
            Decision::Denied => Some(HeldReason::Excluded),
        }
    };
    let refused = refused.or((followed >= opts.max_redirects).then_some(HeldReason::HopLimit));
    match refused {
        Some(reason) => Hop::Held(HeldRedirect::new(reason, Some(&loc.target))),
        None => Hop::Follow(loc),
    }
}

async fn record(
    shared: &Shared,
    target: &Target,
    x: &Exchange,
    at: SystemTime,
) -> Option<HistoryId> {
    let recorder = shared.recorder.as_ref()?;
    let mut entry = NewEntry::new(
        ToolSource::Ritual,
        target.clone(),
        x.request.clone(),
        Some(x.response.clone()),
    );
    entry.started = at;
    entry.completed = at.checked_add(x.timings.total);
    entry.timings = EntryTimings {
        connect: x.timings.connect,
        tls: x.timings.tls,
        ttfb: x.timings.ttfb,
        total: Some(x.timings.total),
    };
    entry.response_truncated = x.response_truncated;
    entry.wire.via.clone_from(&x.via);
    recorder.record(entry).await
}

async fn record_failure(
    shared: &Shared,
    target: &Target,
    request: &HttpMessage,
    at: SystemTime,
    e: &Failure,
) -> Option<HistoryId> {
    let recorder = shared.recorder.as_ref()?;
    let mut entry = NewEntry::new(ToolSource::Ritual, target.clone(), request.clone(), None);
    entry.started = at;
    entry.completed = Some(SystemTime::now());
    entry.outcome = HistoryOutcome::Failed;
    entry.error = Some(e.to_string());
    if let Failure::Net(e) = e {
        entry.wire.note_failure(e);
    }
    recorder.record(entry).await
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    use super::*;

    thread_local! {
        /// What [`after_send`] says on this test's thread.
        pub(super) static AFTER_SEND: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// The password is corrected while a request is out, and the refusal of
    /// the old one comes after that. A refused tunnel sent nothing: the
    /// attack goes on by itself. A request written without a tunnel may
    /// have arrived: it is sent again only when the user resumes.
    #[tokio::test]
    async fn a_request_that_may_have_arrived_waits_for_the_user() {
        use crate::http::Span;
        use crate::net::{ClientConfig, Scheme};
        use crate::ritual::NumberRange;
        const WAIT: Duration = Duration::from_secs(10);
        for (scheme, last) in [(Scheme::Https, "403 Forbidden"), (Scheme::Http, "200 OK")] {
            let arrived = scheme == Scheme::Http;
            AFTER_SEND.set(arrived);
            // Notes each request; answers the first when told to, with 407.
            let proxy = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let way = format!("http://me@{}", proxy.local_addr().unwrap());
            let (seen_tx, mut seen) = mpsc::unbounded_channel();
            let (refuse, refused) = tokio::sync::oneshot::channel::<()>();
            tokio::spawn(async move {
                let mut refused = Some(refused);
                while let Ok((mut io, _)) = proxy.accept().await {
                    let mut head = Vec::new();
                    while !head.ends_with(b"\r\n\r\n") {
                        head.push(io.read_u8().await.unwrap());
                    }
                    let _ = seen_tx.send(String::from_utf8(head).unwrap());
                    let status = match refused.take() {
                        Some(told) => {
                            told.await.unwrap();
                            "407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=p"
                        }
                        None => last,
                    };
                    let answer = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    io.write_all(answer.as_bytes()).await.unwrap();
                }
            });
            let password = |up: &Upstream, word: &str| {
                for (p, _) in up.passwords() {
                    up.set_password(&p, Some(crate::creds::Secret::new(word)));
                }
            };
            let up = Upstream::new(crate::net::upstream::UpstreamConfig::read(
                &way,
                &way,
                &[],
                false,
            ));
            password(&up, "old");
            let client = Client::new(ClientConfig {
                upstream: up.clone(),
                ..ClientConfig::default()
            })
            .unwrap();
            let target = Target::new(scheme, "shop.test", scheme.default_port());
            let template =
                HttpMessage::request(b"GET /?q=seed HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec());
            let point =
                crate::insertion::InsertionPoint::from_selection(&template, Span::new(8, 12))
                    .unwrap();
            let points = InsertionPoints::new(&template, vec![point]).unwrap();
            let one = PayloadSet::Numbers(NumberRange::new(0, 0)).into();
            let mut config =
                AttackConfig::new(target, template, points, AttackType::Single, vec![one]);
            config.options.baseline = false;
            let allow = Arc::new(crate::tools::AlwaysAllow);
            let started = Attack::start(config, client, None, allow).await;
            let Ok(AttackStart::Running(mut run)) = started else {
                panic!("needs no confirmation");
            };
            let first = tokio::time::timeout(WAIT, seen.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(first.starts_with("CONNECT "), !arrived, "{first}");
            password(&up, "new");
            refuse.send(()).unwrap();
            let mut pauses = 0;
            loop {
                match tokio::time::timeout(WAIT, run.next_event()).await.unwrap() {
                    Some(AttackEvent::Paused {
                        reason,
                        may_have_arrived,
                        ..
                    }) => {
                        assert!(reason.is_some() && may_have_arrived);
                        pauses += 1;
                        tokio::time::sleep(Duration::from_millis(300)).await;
                        assert!(seen.try_recv().is_err(), "sent again without the user");
                        run.resume();
                    }
                    Some(AttackEvent::Result(r)) => {
                        assert_eq!(r.status, arrived.then_some(200), "{r:?}");
                        break;
                    }
                    Some(AttackEvent::Ended { .. }) | None => panic!("no result"),
                    Some(_) => {}
                }
            }
            assert_eq!(pauses, usize::from(arrived));
            assert!(seen.try_recv().is_ok(), "sent once more");
            assert!(seen.try_recv().is_err());
        }
    }

    #[test]
    fn watermark_tracks_out_of_order_completion() {
        let mut w = Watermark {
            next: 5,
            ahead: BTreeSet::new(),
        };
        w.complete(7);
        w.complete(6);
        assert_eq!(w.next, 5);
        w.complete(5);
        assert_eq!(w.next, 8);
        assert!(w.ahead.is_empty());
        w.complete(3);
        assert_eq!(w.next, 8);
    }

    #[test]
    fn only_idempotent_requests_are_resent_after_a_possible_send() {
        let get = HttpMessage::request(b"GET / HTTP/1.1\r\n\r\n".to_vec());
        let post = HttpMessage::request(b"POST / HTTP/1.1\r\n\r\n".to_vec());
        let lower = HttpMessage::request(b"get / HTTP/1.1\r\n\r\n".to_vec());
        assert!(is_idempotent(&get));
        assert!(!is_idempotent(&post));
        assert!(!is_idempotent(&lower));
        let refused = Failure::Net(NetError::Connect {
            addr: "x:1".into(),
            source: std::io::Error::from(std::io::ErrorKind::ConnectionRefused),
        });
        let connect_timeout = Failure::Net(NetError::Timeout("connecting"));
        let reset = Failure::Net(NetError::Io(std::io::Error::from(
            std::io::ErrorKind::ConnectionReset,
        )));
        let silent = Failure::Net(NetError::NoResponse);
        let slow = Failure::Timeout(Duration::from_secs(1));
        // Nothing was sent: always safe to retry.
        assert!(refused.retryable(false) && connect_timeout.retryable(false));
        // The server may have acted: only when resending is allowed.
        for f in [&reset, &silent, &slow] {
            assert!(!f.retryable(false));
            assert!(f.retryable(true));
        }
        assert!(!Failure::Cancelled.retryable(true));
        // An upstream proxy that is away may come back; one that said no
        // says it again, and each login it refuses counts.
        let proxy = |why| {
            Failure::Net(NetError::UpstreamProxy {
                proxy: "p".into(),
                why: Box::new(why),
                after_send: false,
            })
        };
        use crate::net::ProxyFailure::{Closed, LoginRefused, NoPassword, Status, Timeout};
        for why in [Closed, Timeout] {
            assert!(proxy(why).retryable(false));
        }
        for why in [LoginRefused, NoPassword, Status(403)] {
            assert!(!proxy(why).retryable(true));
        }
    }

    #[test]
    fn scope_host_is_normalised() {
        let t = Target::new(crate::net::Scheme::Https, "Example.COM.", 443);
        assert_eq!(scope_host(&t), "example.com");
    }
}
