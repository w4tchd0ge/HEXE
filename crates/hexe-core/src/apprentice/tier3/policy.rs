//! Apprentice **Tier 3** — the autonomy / approval policy
//! (`docs/design/apprentice-tier3.md` §3 D-T3.3, §7 AT7).
//!
//! An autonomous run must not drown the operator in a per-mutation confirm
//! prompt (the Tier-2 [`ConfirmQueue`] holds *every* mutation, one at a time —
//! unusable for a loop). This module adds a **policy layer above** that
//! fail-closed confirm substrate: for each in-scope send it decides whether the
//! send **proceeds freely**, is **auto-approved by an operator rule**, or
//! **parks for the operator** ([`AutonomyPolicy::decide`]).
//!
//! # The cage stays unconditional and underneath
//!
//! The policy is layered **above** the [`ScopeCage`](crate::apprentice::ScopeCage),
//! never beside or below it. [`PolicyFacade`] wraps the engine's real,
//! scope-caged [`ApprenticeTools`] facade and **only ever delegates a send to
//! it** — it never grows a send path of its own. So every send the policy lets
//! through still passes the cage in the inner facade: an out-of-scope or
//! excluded request is dropped **regardless of the posture or any
//! [`AllowAlways`] rule** (a rule can only make an *in-scope* send skip the
//! operator prompt; it can never put an out-of-scope request on the wire). This
//! is proven by [`tests::allow_always_cannot_defeat_the_cage`]. The policy may
//! only make an in-scope send **more** restrictive, never less.
//!
//! # Scope first: out of scope never prompts
//!
//! D-T3.3: *"out-of-scope never prompts, always drops"*. Before
//! [`AutonomyPolicy::decide`] is consulted, [`PolicyFacade`] asks the inner
//! facade's own cage through [`ApprenticeTools::preflight`]: a send, check or
//! tool run the cage drops comes back as a drop **without an approval
//! request** (the operator is never asked to approve what could not be sent
//! anyway), and a call that cannot be made at all is an error. The
//! pre-flight only ever removes requests from what is asked; everything the
//! policy lets through still passes the cage in the inner facade, again,
//! after any approval.
//!
//! # The default posture confirms every mutation
//!
//! [`AutonomyPosture::FreeSafeConfirmMutations`] (the [`Default`]) lets a
//! safe-method send (`GET`/`HEAD`/`OPTIONS`/`TRACE`, per
//! [`is_mutating_method`](crate::apprentice::is_mutating_method)) proceed to the
//! cage, and **parks every mutating send** for the operator — unless an explicit
//! [`AllowAlways`] rule the operator set this run matches it, or a
//! [`AutonomyPosture::UnattendedMutationBudget`] still has budget. A mutation is
//! never auto-sent by default without an explicit operator yes.
//!
//! # Fail-closed everywhere
//!
//! The policy mirrors the Tier-2 [`ConfirmQueue`] contract: a parked send that
//! cannot be resolved **denies**. Deny, evict (queue full), run-stop
//! ([`AutonomyPolicy::shutdown`]), ambiguity and a dropped resolver all resolve
//! a parked send to *not sent*. [`AutonomyPolicy::decide`] returns
//! [`PolicyDecision::Deny`] once the run is stopped, so classification itself
//! fails closed too.
//!
//! # Engine only
//!
//! This is `hexe-core`: no ratatui, no UI thread. The side-channel
//! ([`ApprovalRequest`]) and the operator operations
//! ([`ApprovalOp`]/`approve`/`deny`/`batch`/`allow_always`) are data + minimal
//! entry points — enough to drive and test the policy. The full
//! `EngineHandle::apprentice()` command surface is **AT8** and the approval UI
//! is **AT9**; this module leaves their seams (`requests()` for the view,
//! `apply()` for a command) and builds neither.
//!
//! ## Wiring seam (AT8)
//!
//! [`PolicyFacades`] wraps an [`InnerFacades`] factory so the orchestrator's
//! `inner.make()` yields a [`PolicyFacade`] over the engine's caged facade; the
//! shared [`Arc<AutonomyPolicy>`] is held by the engine to drive approvals from
//! the window/lens. Because the policy now owns the autonomous approval
//! decision, the engine builds the autonomous worker's inner facade with its own
//! Tier-2 confirm turned **off** (so a mutation is confirmed once, by the
//! policy, never twice); the cage stays on. That build lives with the AT8 glue;
//! this module is agnostic to it.
//!
//! [`ConfirmQueue`]: the Tier-2 mutation-confirm queue in `engine::apprentice`.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use crate::apprentice::handoff::{Asked, DenyReason, HandoffLog};
use crate::apprentice::role::{MemoryMode, Role};
use crate::apprentice::tools::{
    is_mutating_method, AddNoteArgs, ApprenticeTools, CanaryArgs, CanaryDigest, CheckOutcome,
    DetailLine, EntitySummary, GetEntityArgs, HistoryDigest, InsertionSummary, ListPointsArgs,
    NoteReceipt, OastArgs, OastDigest, Preflight, PreflightReport, QueryHistoryArgs, RunCheckArgs,
    RunToolArgs, RunToolOutcome, ScanArgs, ScanDigest, SendOutcome, SendRequestArgs, ToolError,
};
use crate::scope::UrlParts;

use super::orchestrator::InnerFacades;

/// The most pending approvals the queue holds before it evicts (denies) the
/// oldest. Fail-closed: a flood of parks cannot grow memory unbounded, and the
/// evicted send is *not* sent. Mirrors the Tier-2 `MAX_PENDING_CONFIRMS`.
pub const MAX_PENDING_APPROVALS: usize = 64;

/// A coalescing "the pending-approval set changed" callback the engine sets so a
/// park / resolve / stop fires one `EngineNotice::Apprentice(Changed)` for the
/// window and lens to re-read (AT8). Cheap and non-blocking — it only *offers* a
/// coalescable notice; it never carries bytes and runs outside the state lock so
/// it can never re-enter the policy.
pub type ApprovalChangeFn = Arc<dyn Fn() + Send + Sync>;

// ---------------------------------------------------------------------------
// Posture
// ---------------------------------------------------------------------------

/// The per-run autonomy posture (D-T3.3). Chosen by the operator when a run
/// starts; **not** persisted across runs. [`Default`] is the settled posture:
/// free safe-method sends, confirm mutations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AutonomyPosture {
    /// The settled default: a safe-method send proceeds to the cage; **every**
    /// mutating send parks for the operator (unless a rule or budget allows it).
    #[default]
    FreeSafeConfirmMutations,
    /// Confirm **every** send, safe or mutating — the most cautious posture (a
    /// rule may still auto-approve a specific matching send).
    ConfirmAll,
    /// Safe-method sends proceed; the first `n` mutating sends proceed
    /// unattended, then every further mutation parks. A budget of `0` is
    /// equivalent to the default for mutations.
    UnattendedMutationBudget(u32),
}

impl AutonomyPosture {
    /// A short, bounded label for the activity log / operator.
    pub const fn label(self) -> &'static str {
        match self {
            Self::FreeSafeConfirmMutations => "free safe · confirm mutations",
            Self::ConfirmAll => "confirm all sends",
            Self::UnattendedMutationBudget(_) => "unattended mutation budget",
        }
    }
}

// ---------------------------------------------------------------------------
// AllowAlways rule
// ---------------------------------------------------------------------------

/// A per-run operator rule that lets a **matching** send skip the approval
/// prompt (it still passes the cage). Scoped to one run — never persisted, never
/// shared across runs — and it **cannot broaden scope**: a rule only decides
/// whether a send *parks*, and the inner facade's [`ScopeCage`](crate::apprentice::ScopeCage)
/// still drops anything out of scope. An empty rule ([`AllowAlways::any`])
/// matches every send (the operator's "stop asking me this run" escape hatch),
/// still caged underneath.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AllowAlways {
    /// Match by method (case-insensitive). `None` matches any method.
    pub method: Option<String>,
    /// Match by host (case-insensitive, brackets stripped). `None` matches any
    /// host. A [`ProbeKind::Check`] has no host, so a host-constrained rule
    /// never matches a check.
    pub host: Option<String>,
    /// Match when the request path starts with this prefix. `None` matches any
    /// path.
    pub path_prefix: Option<String>,
}

impl AllowAlways {
    /// A wildcard rule matching every send (still caged underneath).
    pub fn any() -> Self {
        Self::default()
    }

    /// A rule matching any method/path on `host` (case-insensitive).
    pub fn host(host: &str) -> Self {
        Self {
            host: Some(normalise_host(host)),
            ..Self::default()
        }
    }

    /// A rule matching `method` on any host/path (case-insensitive).
    pub fn method(method: &str) -> Self {
        Self {
            method: Some(method.trim().to_ascii_uppercase()),
            ..Self::default()
        }
    }

    /// What the rule covers, in plain words, for the operator (the run
    /// panel shows every active rule). Bounded; the host and path are the
    /// operator's own, the view still escapes them.
    pub fn label(&self) -> String {
        if self.method.is_none() && self.host.is_none() && self.path_prefix.is_none() {
            return "every send, check and tool run".to_owned();
        }
        let mut out = match &self.method {
            Some(m) => format!("{m} requests"),
            None => "requests".to_owned(),
        };
        if let Some(h) = &self.host {
            out.push_str(" to ");
            out.push_str(h);
        }
        if let Some(p) = &self.path_prefix {
            out.push_str(" under ");
            out.push_str(p);
        }
        clamp(&out, 200)
    }

    /// Whether this rule matches `desc`. A constraint the descriptor cannot
    /// satisfy (e.g. a host rule against a [`ProbeKind::Check`], which carries no
    /// host) does **not** match — a rule never matches on a dimension it cannot
    /// check. Matching precision is not security-critical: a rule only decides
    /// whether a send parks, never whether it may leave the box (the cage does).
    pub fn matches(&self, desc: &ProbeDescriptor) -> bool {
        match &desc.kind {
            ProbeKind::Send {
                method, host, path, ..
            } => {
                if let Some(m) = &self.method {
                    if !method.trim().eq_ignore_ascii_case(m) {
                        return false;
                    }
                }
                if let Some(h) = &self.host {
                    match host {
                        Some(got) if got.eq_ignore_ascii_case(h) => {}
                        _ => return false,
                    }
                }
                if let Some(prefix) = &self.path_prefix {
                    match path {
                        Some(p) if p.starts_with(prefix.as_str()) => {}
                        _ => return false,
                    }
                }
                true
            }
            // A check or a scan has no method/host/path to match, so only a
            // fully-wildcard rule covers it (the operator's "allow all this run"
            // escape hatch).
            ProbeKind::Check { .. } | ProbeKind::Scan { .. } => {
                self.method.is_none() && self.host.is_none() && self.path_prefix.is_none()
            }
            // A tool run has a host but no method/path. A method- or path-
            // constrained rule never matches it; a host rule matches its host;
            // a wildcard rule matches. The cage + the in-code scope dominance
            // (AT11) still gate the run regardless of any rule.
            ProbeKind::Tool { host, .. } => {
                if self.method.is_some() || self.path_prefix.is_some() {
                    return false;
                }
                match &self.host {
                    None => true,
                    Some(h) => matches!(host, Some(got) if got.eq_ignore_ascii_case(h)),
                }
            }
        }
    }
}

/// Lower-cases and strips one layer of IPv6 brackets from a host for matching.
fn normalise_host(host: &str) -> String {
    host.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase()
}

// ---------------------------------------------------------------------------
// Probe descriptor (what `decide` classifies)
// ---------------------------------------------------------------------------

/// What a Tier-3 worker would send, reduced to what the policy needs to classify
/// and (if parked) to show the operator. Built from the tool args; carries **no
/// bytes** (retrieval, not ingestion).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeDescriptor {
    kind: ProbeKind,
    /// What the operator reads before approving, as far as the arguments
    /// alone say it (the engine's pre-flight replaces it with the request
    /// as built).
    detail: PreflightReport,
}

/// The two Tier-3 worker send paths the policy mediates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeKind {
    /// A direct `send_request` with a known method and (best-effort) host/path.
    Send {
        /// The request method (default `GET`), as the agent gave it.
        method: String,
        /// The absolute URL, as the agent gave it (shown to the operator).
        url: String,
        /// The host, if the URL parsed (for [`AllowAlways`] matching).
        host: Option<String>,
        /// The port, if the URL parsed (the scheme's default when the URL
        /// names none): shown on every waiting row.
        port: Option<u16>,
        /// The path, if the URL parsed (for [`AllowAlways`] matching).
        path: Option<String>,
    },
    /// A `run_check` probe. The underlying request's method lives in the stored
    /// template, not here, so the policy **cannot prove it safe** and treats it
    /// as mutating (conservative / fail-closed).
    Check {
        /// The check id.
        check_id: String,
        /// The history row id under test.
        request_id: i64,
    },
    /// A `scan` probe (T2-C): a bundle of scanner checks (a profile) run at one
    /// insertion point of a stored request. Like a [`ProbeKind::Check`] the
    /// underlying request's method is in the stored template, not here, so the
    /// policy **cannot prove it safe** and treats it as mutating (fail-closed);
    /// it carries no host, so a host-constrained rule never auto-allows it.
    Scan {
        /// The scan-profile id (or `the default profile` when none was given).
        profile: String,
        /// The history row id under test.
        request_id: i64,
    },
    /// A `run_tool` probe (AT11): an external tool run against one in-scope
    /// service. An active outbound action, so the policy **always** treats it as
    /// mutating (confirm by default) — HEXE, not the policy, builds and
    /// scope-gates the argv in the inner facade.
    Tool {
        /// The action id the worker named.
        action: String,
        /// The target host (for [`AllowAlways`] matching), case-folded.
        host: Option<String>,
        /// The target `host:port`, shown to the operator.
        target: String,
    },
}

impl ProbeDescriptor {
    /// Classifies a `send_request` call. The URL is parsed best-effort for
    /// host/path; a URL that does not parse still yields a descriptor (the inner
    /// facade will reject it), it simply matches no host-constrained rule.
    pub fn from_send(args: &SendRequestArgs) -> Self {
        let method = args.method.as_deref().unwrap_or("GET").trim().to_owned();
        let (host, port, path) = match UrlParts::parse(&args.url) {
            Some(parts) => (
                Some(normalise_host(parts.host)),
                Some(parts.port),
                Some(parts.path.split('#').next().unwrap_or("/").to_owned()),
            ),
            None => (None, None, None),
        };
        let mut detail = PreflightReport::default();
        detail.push("method", &method);
        detail.push("url", &args.url);
        for h in &args.headers {
            // Credential values masked here too (the engine's pre-flight
            // masks the request as built; this is the fallback detail).
            let value = if crate::redact::secret_header_name(&h.name) {
                crate::redact::REDACTED
            } else {
                h.value.as_str()
            };
            detail.push("header", &format!("{}: {value}", h.name));
        }
        match (&args.body, &args.body_base64) {
            (Some(b), _) => detail.push_body(b.as_bytes()),
            (None, Some(b)) => detail.push("body", &format!("base64 · {} chars", b.len())),
            (None, None) => {}
        }
        Self {
            kind: ProbeKind::Send {
                method,
                url: args.url.clone(),
                host,
                port,
                path,
            },
            detail,
        }
    }

    /// Classifies a `run_check` call (always treated as mutating).
    pub fn from_check(args: &RunCheckArgs) -> Self {
        let mut detail = PreflightReport::default();
        detail.push("check", &args.check_id);
        detail.push("request", &format!("#{}", args.request_id));
        if let Some(p) = &args.point {
            detail.push("point", p);
        }
        Self {
            kind: ProbeKind::Check {
                check_id: args.check_id.clone(),
                request_id: args.request_id,
            },
            detail,
        }
    }

    /// Classifies a `scan` call (T2-C; always treated as mutating, like a
    /// check). The profile defaults to a readable label when the agent named
    /// none; the stored request's method is not resolved here, so the policy
    /// stays conservative and fail-closed.
    pub fn from_scan(args: &ScanArgs) -> Self {
        let profile = args
            .profile
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("the default profile")
            .to_owned();
        let mut detail = PreflightReport::default();
        detail.push("profile", &profile);
        detail.push("request", &format!("#{}", args.request_id));
        if let Some(p) = &args.point {
            detail.push("point", p);
        }
        Self {
            kind: ProbeKind::Scan {
                profile,
                request_id: args.request_id,
            },
            detail,
        }
    }

    /// Classifies a `run_tool` call (AT11; always treated as mutating — an
    /// active outbound tool run). The host is folded for [`AllowAlways`]
    /// matching; `target` is a bounded `host:port` label for the operator.
    pub fn from_tool(args: &RunToolArgs) -> Self {
        let host = args.host.trim();
        let target = format!("{host}:{}", args.port);
        let mut detail = PreflightReport::default();
        detail.push("action", &args.action);
        detail.push("target", &target);
        Self {
            kind: ProbeKind::Tool {
                action: args.action.clone(),
                host: (!host.is_empty()).then(|| normalise_host(host)),
                target,
            },
            detail,
        }
    }

    /// The target as `host:port`, when known: a send's parsed URL (the
    /// scheme's default port when it names none) or a tool run's target
    /// (`None` for a check, whose row the policy does not resolve).
    pub fn target(&self) -> Option<String> {
        match &self.kind {
            ProbeKind::Send {
                host: Some(h),
                port: Some(p),
                ..
            } => Some(format!("{h}:{p}")),
            ProbeKind::Tool { target, .. } => Some(target.clone()),
            _ => None,
        }
    }

    /// The request path **without its query and without `;param` path
    /// parameters** (query values and a `;jsessionid=…` can be secrets; the
    /// activity log and the coverage keys never carry them).
    pub fn path(&self) -> Option<String> {
        match &self.kind {
            ProbeKind::Send { path: Some(p), .. } => {
                let p = p.split('?').next().unwrap_or("/");
                // RFC 3986 §3.3: parameters hang off a segment after `;`.
                let p = p
                    .split('/')
                    .map(|seg| seg.split(';').next().unwrap_or_default())
                    .collect::<Vec<_>>()
                    .join("/");
                Some(if p.is_empty() { "/".to_owned() } else { p })
            }
            _ => None,
        }
    }

    /// One bounded line naming the probe without a query or a body:
    /// `POST 127.0.0.1:8080 /cart/add`, `check reflected-probe on request
    /// #7`, `tool tls.sslscan on 10.0.0.5:443`. The activity log, the
    /// coverage keys and the waiting rows all use it.
    pub fn label(&self) -> String {
        match &self.kind {
            ProbeKind::Send { method, url, .. } => match (self.target(), self.path()) {
                (Some(t), Some(p)) => clamp(&format!("{} {t} {p}", method.trim()), 512),
                // An unreadable URL: its text up to the query, as given.
                _ => clamp(
                    &format!(
                        "{} {}",
                        method.trim(),
                        url.split(['?', ';']).next().unwrap_or_default().trim()
                    ),
                    512,
                ),
            },
            ProbeKind::Check {
                check_id,
                request_id,
            } => clamp(
                &format!("check {} on request #{request_id}", check_id.trim()),
                512,
            ),
            ProbeKind::Scan {
                profile,
                request_id,
            } => clamp(
                &format!("scan {} on request #{request_id}", profile.trim()),
                512,
            ),
            ProbeKind::Tool { action, target, .. } => {
                clamp(&format!("tool {} on {}", action.trim(), target.trim()), 512)
            }
        }
    }

    /// The probe kind.
    pub fn kind(&self) -> &ProbeKind {
        &self.kind
    }

    /// Whether this probe is state-changing. A send is classified by its method
    /// ([`is_mutating_method`]); a check is always treated as mutating because
    /// the policy cannot see the stored request's method (fail-closed).
    pub fn mutating(&self) -> bool {
        match &self.kind {
            ProbeKind::Send { method, .. } => is_mutating_method(method),
            ProbeKind::Check { .. } | ProbeKind::Scan { .. } | ProbeKind::Tool { .. } => true,
        }
    }

    /// The request method, when known (`None` for a check or tool run).
    pub fn method(&self) -> Option<&str> {
        match &self.kind {
            ProbeKind::Send { method, .. } => Some(method),
            ProbeKind::Check { .. } | ProbeKind::Scan { .. } | ProbeKind::Tool { .. } => None,
        }
    }

    /// The target URL, when known (`None` for a check or tool run).
    pub fn url(&self) -> Option<&str> {
        match &self.kind {
            ProbeKind::Send { url, .. } => Some(url),
            ProbeKind::Check { .. } | ProbeKind::Scan { .. } | ProbeKind::Tool { .. } => None,
        }
    }

    /// The target host, when known: a send's parsed URL host or a tool run's
    /// target host (`None` for a check — its host lives in the stored request
    /// row, which the policy does not resolve).
    pub fn host(&self) -> Option<String> {
        match &self.kind {
            ProbeKind::Send { host, .. } | ProbeKind::Tool { host, .. } => host.clone(),
            ProbeKind::Check { .. } | ProbeKind::Scan { .. } => None,
        }
    }

    /// A short, bounded one-line summary for the operator / activity log.
    pub fn summary(&self) -> String {
        match &self.kind {
            ProbeKind::Send { method, url, .. } => {
                clamp(&format!("{} {}", method.trim(), url.trim()), 512)
            }
            ProbeKind::Check {
                check_id,
                request_id,
            } => clamp(
                &format!("run_check {} on request #{request_id}", check_id.trim()),
                512,
            ),
            ProbeKind::Scan {
                profile,
                request_id,
            } => clamp(
                &format!("scan {} on request #{request_id}", profile.trim()),
                512,
            ),
            ProbeKind::Tool { action, target, .. } => clamp(
                &format!("run_tool {} on {}", action.trim(), target.trim()),
                512,
            ),
        }
    }
}

// ---------------------------------------------------------------------------
// Decision
// ---------------------------------------------------------------------------

/// What the policy decided for one send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolicyDecision {
    /// Proceed to the cage + inner facade. The cage may **still** drop it — a
    /// decision to allow is never a decision to send.
    Allow,
    /// Hold for the operator (park in the approval side-channel).
    Confirm,
    /// Refuse outright; the send never reaches the inner facade. Returned once
    /// the run is stopped (fail-closed classification).
    Deny,
}

// ---------------------------------------------------------------------------
// The approval side-channel (`approval_request`)
// ---------------------------------------------------------------------------

/// One parked send awaiting the operator — the `approval_request` the window /
/// lens (AT9) renders. It carries what the operator must read to decide (the
/// request as built, bounded: [`Self::detail`]), never a response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalRequest {
    /// The approval id (for [`ApprovalOp::Approve`]/[`ApprovalOp::Deny`]).
    pub id: u64,
    /// A short one-line summary (`POST http://shop.example/cart`).
    pub summary: String,
    /// The request method, when known (`None` for a check).
    pub method: Option<String>,
    /// The target URL, when known (`None` for a check).
    pub url: Option<String>,
    /// The target host, when known: the send's URL host or the tool run's
    /// target host (`None` for a check, whose host lives in the stored request
    /// row the policy does not resolve). The AT9 window shows it on every row.
    pub host: Option<String>,
    /// The target as `host:port`, when known (the port always shown, so two
    /// rows to different ports never look the same). A check's comes from
    /// the engine's pre-flight.
    pub target: Option<String>,
    /// One line naming it without a query or a body
    /// ([`ProbeDescriptor::label`]).
    pub label: String,
    /// What the operator reads before approving: the request as HEXE built
    /// it (method, URL, headers, body), or a check's / tool run's name,
    /// target and argv. Bounded; untrusted text the view escapes.
    pub detail: Vec<DetailLine>,
    /// Something of [`Self::detail`] was cut: the view says so.
    pub truncated: bool,
    /// Whether the held send is state-changing.
    pub mutating: bool,
    /// When it was parked.
    pub at: SystemTime,
}

/// An operator decision on the approval side-channel, as **data** (so AT8 can
/// map one `EngineHandle::apprentice()` command onto it). [`AutonomyPolicy::apply`]
/// executes one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalOp {
    /// Approve one parked send: it proceeds to the cage.
    Approve(u64),
    /// Deny one parked send: it is not sent.
    Deny(u64),
    /// Approve or deny a set of parked sends in one go.
    ApprovalBatch {
        /// The approval ids.
        ids: Vec<u64>,
        /// `true` approves them, `false` denies them.
        approve: bool,
    },
    /// Deny a set of parked sends without an answer of the operator, naming
    /// what happened instead (the window was hidden, HEXE quits).
    DenyFor {
        /// The approval ids.
        ids: Vec<u64>,
        /// Why.
        reason: DenyReason,
    },
    /// Add a per-run [`AllowAlways`] rule (future matching sends skip the
    /// prompt). Does **not** retroactively release already-parked sends — the
    /// operator decides those explicitly.
    AllowAlways(AllowAlways),
    /// Drop every [`AllowAlways`] rule of the run: from now on the posture
    /// decides again. Sends already let through are not recalled.
    ClearRules,
}

// ---------------------------------------------------------------------------
// The policy
// ---------------------------------------------------------------------------

/// The per-run autonomy policy: the posture, the operator's [`AllowAlways`]
/// rules, the remaining unattended-mutation budget, the stop flag and the parked
/// approvals. Shared across every worker in a run as `Arc<AutonomyPolicy>`; the
/// engine holds a clone to drive approvals from the UI.
pub struct AutonomyPolicy {
    state: Mutex<State>,
    /// Fired (outside [`Self::lock`]) whenever the pending-approval set changes,
    /// so the AT8 engine glue can offer one coalescing notice. `None` until the
    /// engine sets it ([`Self::set_change_notifier`]); every core test runs
    /// without one.
    notify: Mutex<Option<ApprovalChangeFn>>,
}

impl std::fmt::Debug for AutonomyPolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The change notifier is not `Debug`; show the policy's own shape.
        f.debug_struct("AutonomyPolicy")
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
struct State {
    posture: AutonomyPosture,
    rules: Vec<AllowAlways>,
    /// Remaining unattended mutations under
    /// [`AutonomyPosture::UnattendedMutationBudget`]; irrelevant otherwise.
    budget_remaining: u32,
    /// Once set, `decide` returns [`PolicyDecision::Deny`] and parking denies.
    stopped: bool,
    pending: Vec<Parked>,
}

/// One parked send: its side-channel view and the resolver the awaiting send
/// holds the other end of.
#[derive(Debug)]
struct Parked {
    request: ApprovalRequest,
    /// Only [`Answer::Approved`] releases the send; dropping this (shutdown)
    /// denies it like a [`Answer::Denied`] (fail-closed).
    decided: Option<oneshot::Sender<Answer>>,
}

/// The answer a parked send gets. A closed channel means the run stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    /// The operator approved it: it goes on to the cage.
    Approved,
    /// It is not sent, and why ([`DenyReason::User`]: the operator said no).
    Denied(DenyReason),
}

/// The next approval id, unique for the whole process (never `0`, which a
/// stopped run returns). Per-run counters let a new run's first request reuse
/// the id of the last run's first one, so an answer (a key, a stale button,
/// an open detail) meant for the old request could land on the new one.
fn next_approval_id() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl AutonomyPolicy {
    /// A policy with the default posture ([`AutonomyPosture::FreeSafeConfirmMutations`])
    /// and no rules.
    pub fn new(posture: AutonomyPosture) -> Self {
        Self::with_rules(posture, Vec::new())
    }

    /// A policy with `posture` and a starting set of operator rules.
    pub fn with_rules(posture: AutonomyPosture, rules: Vec<AllowAlways>) -> Self {
        let budget_remaining = match posture {
            AutonomyPosture::UnattendedMutationBudget(n) => n,
            _ => 0,
        };
        Self {
            state: Mutex::new(State {
                posture,
                rules,
                budget_remaining,
                stopped: false,
                pending: Vec::new(),
            }),
            notify: Mutex::new(None),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sets the coalescing change notifier (AT8): the engine passes a closure
    /// that offers one `EngineNotice::Apprentice(Changed)`. Replaces any earlier
    /// one. Fired on every pending-approval change (park, resolve, evict, stop),
    /// always outside the state lock.
    pub fn set_change_notifier(&self, notifier: ApprovalChangeFn) {
        *self.notify.lock().unwrap_or_else(PoisonError::into_inner) = Some(notifier);
    }

    /// Fires the change notifier, if one is set, **outside** the state lock so it
    /// can never re-enter the policy (a notifier that touched the policy would
    /// otherwise deadlock). Best-effort and coalescing.
    fn fire_change(&self) {
        let notifier = self
            .notify
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(f) = notifier {
            f();
        }
    }

    /// The posture this run is at.
    pub fn posture(&self) -> AutonomyPosture {
        self.lock().posture
    }

    /// Whether the run has been stopped (every further send denies).
    pub fn is_stopped(&self) -> bool {
        self.lock().stopped
    }

    /// How many sends are parked right now.
    pub fn pending_count(&self) -> usize {
        self.lock().pending.len()
    }

    /// Decides one send **before** it reaches the cage. Consumes one unit of the
    /// unattended-mutation budget when that is the reason a mutation is allowed.
    /// A stopped run denies everything. An [`AllowAlways`] rule takes precedence
    /// over the posture for a matching send (the operator's explicit consent),
    /// but — crucially — a rule only yields [`PolicyDecision::Allow`]; the cage
    /// in the inner facade still gates scope.
    pub fn decide(&self, desc: &ProbeDescriptor) -> PolicyDecision {
        let mut s = self.lock();
        if s.stopped {
            return PolicyDecision::Deny;
        }
        // An explicit operator rule short-circuits the posture (still caged).
        if s.rules.iter().any(|r| r.matches(desc)) {
            return PolicyDecision::Allow;
        }
        let mutating = desc.mutating();
        match s.posture {
            AutonomyPosture::ConfirmAll => PolicyDecision::Confirm,
            AutonomyPosture::FreeSafeConfirmMutations => {
                if mutating {
                    PolicyDecision::Confirm
                } else {
                    PolicyDecision::Allow
                }
            }
            AutonomyPosture::UnattendedMutationBudget(_) => {
                if !mutating {
                    PolicyDecision::Allow
                } else if s.budget_remaining > 0 {
                    s.budget_remaining -= 1;
                    PolicyDecision::Allow
                } else {
                    PolicyDecision::Confirm
                }
            }
        }
    }

    /// Parks `desc` and returns the receiver the awaiting send blocks on. The
    /// receiver resolves to [`Answer::Approved`] on approval, and **anything else
    /// is a deny** (fail-closed): [`Answer::Denied`] or a closed channel
    /// (shutdown). A stopped run returns an already-closed receiver. When the
    /// queue is full the oldest parked send is evicted (denied) first.
    pub fn park(&self, desc: &ProbeDescriptor) -> oneshot::Receiver<Answer> {
        self.park_with(desc, &PreflightReport::default()).1
    }

    /// [`Self::park`] with the engine's pre-flight `report` (its detail and
    /// target replace what the arguments alone say), returning the approval
    /// id too so the awaiting send can [`withdraw`](Self::withdraw) it. A
    /// stopped run returns id `0` and a closed receiver.
    pub fn park_with(
        &self,
        desc: &ProbeDescriptor,
        report: &PreflightReport,
    ) -> (u64, oneshot::Receiver<Answer>) {
        let (tx, rx) = oneshot::channel();
        let id;
        {
            let mut s = self.lock();
            if s.stopped {
                // Dropping `tx` closes `rx` → the awaiting send reads a deny.
                return (0, rx);
            }
            if s.pending.len() >= MAX_PENDING_APPROVALS {
                // Fail-closed: deny the oldest to make room.
                if let Some(tx) = s.pending.remove(0).decided {
                    let _ = tx.send(Answer::Denied(DenyReason::QueueFull));
                }
            }
            id = next_approval_id();
            let shown = if report.detail.is_empty() {
                &desc.detail
            } else {
                report
            };
            let request = ApprovalRequest {
                id,
                summary: desc.summary(),
                method: desc.method().map(str::to_owned),
                url: desc.url().map(str::to_owned),
                host: desc.host(),
                target: report.target.clone().or_else(|| desc.target()),
                label: desc.label(),
                detail: shown.detail.clone(),
                truncated: shown.truncated,
                mutating: desc.mutating(),
                at: SystemTime::now(),
            };
            s.pending.push(Parked {
                request,
                decided: Some(tx),
            });
        }
        // A new parked send (and any fail-closed eviction above) changed the
        // side-channel: tell the UI to re-read.
        self.fire_change();
        (id, rx)
    }

    /// Takes parked send `id` out of the queue **without sending it**: the
    /// send that waited gave up (its work item was cancelled, its task was
    /// dropped). Returns whether it was still waiting. Fail-closed like every
    /// other way out: nothing is sent.
    pub fn withdraw(&self, id: u64) -> bool {
        let found = {
            let mut s = self.lock();
            match s.pending.iter().position(|p| p.request.id == id) {
                Some(pos) => {
                    drop(s.pending.remove(pos));
                    true
                }
                None => false,
            }
        };
        if found {
            self.fire_change();
        }
        found
    }

    /// The parked sends awaiting the operator — the `approval_request`
    /// side-channel view (AT9 renders this; AT8 refreshes it on the coalescing
    /// notice).
    pub fn requests(&self) -> Vec<ApprovalRequest> {
        self.lock()
            .pending
            .iter()
            .map(|p| p.request.clone())
            .collect()
    }

    /// Resolves one parked send. Returns whether a parked send with that id was
    /// found.
    fn resolve(&self, id: u64, answer: Answer) -> bool {
        {
            let mut s = self.lock();
            let Some(pos) = s.pending.iter().position(|p| p.request.id == id) else {
                return false;
            };
            let mut parked = s.pending.remove(pos);
            if let Some(tx) = parked.decided.take() {
                // A closed receiver (the send gave up) is fine: ignore the error.
                let _ = tx.send(answer);
            }
        }
        self.fire_change();
        true
    }

    /// Approves one parked send (it proceeds to the cage). Returns `false` if no
    /// such parked send exists.
    pub fn approve(&self, id: u64) -> bool {
        self.resolve(id, Answer::Approved)
    }

    /// Denies one parked send (not sent). Returns `false` if no such parked send
    /// exists.
    pub fn deny(&self, id: u64) -> bool {
        self.resolve(id, Answer::Denied(DenyReason::User))
    }

    /// Approves (`approve = true`) or denies a batch of parked sends; returns how
    /// many were found and resolved.
    pub fn batch(&self, ids: &[u64], approve: bool) -> usize {
        let answer = if approve {
            Answer::Approved
        } else {
            Answer::Denied(DenyReason::User)
        };
        ids.iter().filter(|id| self.resolve(**id, answer)).count()
    }

    /// Denies parked sends for a `reason` other than an answer of the operator
    /// (the window that showed them went away); returns how many were waiting.
    pub fn deny_for(&self, ids: &[u64], reason: DenyReason) -> usize {
        ids.iter()
            .filter(|id| self.resolve(**id, Answer::Denied(reason)))
            .count()
    }

    /// Denies **every** parked send (fail-closed bulk action); returns how many.
    pub fn deny_all(&self) -> usize {
        let drained: Vec<Parked> = {
            let mut s = self.lock();
            std::mem::take(&mut s.pending)
        };
        let n = drained.len();
        for mut parked in drained {
            if let Some(tx) = parked.decided.take() {
                let _ = tx.send(Answer::Denied(DenyReason::User));
            }
        }
        if n > 0 {
            self.fire_change();
        }
        n
    }

    /// Adds a per-run [`AllowAlways`] rule.
    pub fn allow_always(&self, rule: AllowAlways) {
        self.lock().rules.push(rule);
        self.fire_change();
    }

    /// The operator rules set this run (a snapshot).
    pub fn rules(&self) -> Vec<AllowAlways> {
        self.lock().rules.clone()
    }

    /// Drops every [`AllowAlways`] rule (the posture decides again); returns
    /// how many there were. Never touches what waits.
    pub fn clear_rules(&self) -> usize {
        let n = {
            let mut s = self.lock();
            let n = s.rules.len();
            s.rules.clear();
            n
        };
        if n > 0 {
            self.fire_change();
        }
        n
    }

    /// Executes one operator [`ApprovalOp`] (the AT8 command seam).
    pub fn apply(&self, op: ApprovalOp) {
        match op {
            ApprovalOp::Approve(id) => {
                self.approve(id);
            }
            ApprovalOp::Deny(id) => {
                self.deny(id);
            }
            ApprovalOp::ApprovalBatch { ids, approve } => {
                self.batch(&ids, approve);
            }
            ApprovalOp::DenyFor { ids, reason } => {
                self.deny_for(&ids, reason);
            }
            ApprovalOp::AllowAlways(rule) => self.allow_always(rule),
            ApprovalOp::ClearRules => {
                self.clear_rules();
            }
        }
    }

    /// Stops the run: denies every parked send and makes every further
    /// [`decide`](Self::decide)/[`park`](Self::park) fail closed. Idempotent;
    /// called on operator stop and engine shutdown.
    pub fn shutdown(&self) {
        let drained: Vec<Parked> = {
            let mut s = self.lock();
            s.stopped = true;
            std::mem::take(&mut s.pending)
        };
        // Dropping each resolver closes its receiver: the awaiting send reads
        // "the run stopped" (not "the operator denied it") and does not send.
        drop(drained);
        self.fire_change();
    }
}

// ---------------------------------------------------------------------------
// The facade
// ---------------------------------------------------------------------------

/// Wraps the engine's caged [`ApprenticeTools`] facade with the autonomy policy.
/// Every read tool is delegated verbatim; `send_request` and `run_check` are
/// filtered through [`AutonomyPolicy::decide`] first and then **still handed to
/// the inner facade**, so the cage always runs. The policy never sends anything
/// itself.
#[derive(Debug)]
pub struct PolicyFacade<R> {
    inner: R,
    policy: Arc<AutonomyPolicy>,
    /// The work item's own cancel token, when the facade serves one worker:
    /// cancelling it withdraws (denies) what that worker has waiting.
    cancel: Option<CancellationToken>,
}

/// How a parked send's wait ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Waited {
    /// The operator approved it.
    Approved,
    /// It was denied, and why.
    Denied(DenyReason),
    /// The run stopped.
    Stopped,
    /// The work item it belongs to was cancelled (by the operator, or
    /// because it took too long).
    Cancelled,
}

impl Waited {
    /// Why nothing was sent, for the tool result and the activity log.
    fn reason(self, what: &str) -> String {
        match self {
            Self::Approved => String::new(),
            Self::Denied(DenyReason::User) => format!("the operator denied the {what}"),
            Self::Denied(DenyReason::WindowHidden) => {
                format!("the {what} was not approved: the run window was hidden")
            }
            Self::Denied(DenyReason::AppClosed) => {
                format!("the {what} was not approved: HEXE was closed")
            }
            Self::Denied(DenyReason::QueueFull) => {
                format!("the {what} was not approved: too many requests were waiting")
            }
            Self::Denied(other) => format!("the {what} was {}", other.label()),
            Self::Stopped => format!("the {what} was not approved before the run stopped"),
            Self::Cancelled => {
                format!("the work item was cancelled, so the {what} was withdrawn")
            }
        }
    }
}

/// Withdraws a parked send when the future awaiting it goes away (a
/// cancelled work item, a dropped task): a row never outlives its send.
struct ParkGuard<'a> {
    policy: &'a AutonomyPolicy,
    id: u64,
}

impl Drop for ParkGuard<'_> {
    fn drop(&mut self) {
        // A resolved send is already out of the queue: this finds nothing.
        self.policy.withdraw(self.id);
    }
}

impl<R> PolicyFacade<R> {
    /// Wraps `inner` under the shared `policy`.
    pub fn new(inner: R, policy: Arc<AutonomyPolicy>) -> Self {
        Self {
            inner,
            policy,
            cancel: None,
        }
    }

    /// The same facade serving one work item: cancelling `cancel` withdraws
    /// what it has waiting for the operator (nothing is sent).
    pub fn with_cancel(mut self, cancel: CancellationToken) -> Self {
        self.cancel = Some(cancel);
        self
    }

    /// Parks `desc` and waits for the operator (or the run's stop, or the
    /// work item's cancel). Fail-closed: only [`Waited::Approved`] sends.
    async fn wait(&self, desc: &ProbeDescriptor, report: &PreflightReport) -> Waited {
        let (id, mut rx) = self.policy.park_with(desc, report);
        let _guard = ParkGuard {
            policy: &self.policy,
            id,
        };
        let decided = match &self.cancel {
            Some(token) => tokio::select! {
                biased;
                d = &mut rx => Some(d),
                () = token.cancelled() => None,
            },
            None => Some(rx.await),
        };
        // An approve and a cancel both ready at one poll (the operator
        // approved, then cancelled the work item before the worker ran
        // again): the cancel wins, fail-closed. Nothing is sent after
        // "cancelled by operator". A stop cancels every token too, and is
        // named as the stop it is (QA-3082).
        if self
            .cancel
            .as_ref()
            .is_some_and(CancellationToken::is_cancelled)
        {
            return if self.policy.is_stopped() {
                Waited::Stopped
            } else {
                Waited::Cancelled
            };
        }
        match decided {
            Some(Ok(Answer::Approved)) => Waited::Approved,
            Some(Ok(Answer::Denied(reason))) => Waited::Denied(reason),
            Some(Err(_)) => Waited::Stopped,
            None => Waited::Cancelled,
        }
    }

    /// The shared policy (so the engine can drive approvals).
    pub fn policy(&self) -> &Arc<AutonomyPolicy> {
        &self.policy
    }

    /// The inner (caged) facade.
    pub fn inner(&self) -> &R {
        &self.inner
    }
}

/// A `SendOutcome` for a send the policy did not let through (never reached the
/// wire). Mirrors the engine's `dropped_send`.
fn not_sent_send(mutating: bool, awaited_confirm: bool, reason: &str) -> SendOutcome {
    SendOutcome {
        sent: false,
        dropped: Some(reason.to_owned()),
        mutating,
        awaited_confirm,
        status: None,
        response_len: None,
        history_id: None,
    }
}

/// A `CheckOutcome` for a check the policy did not let through. Mirrors the
/// engine's `dropped_check`.
fn not_sent_check(check_id: &str, reason: &str) -> CheckOutcome {
    CheckOutcome {
        check_id: check_id.to_owned(),
        verdict: "dropped".to_owned(),
        reason: Some(reason.to_owned()),
        requests_sent: 0,
        issue: None,
    }
}

/// A `ScanDigest` for a profile scan the policy did not let through (never
/// probed). Mirrors the engine's `dropped_scan` (T2-C).
fn not_sent_scan(profile: &str, reason: &str) -> ScanDigest {
    ScanDigest {
        profile: profile.to_owned(),
        verdict: "dropped".to_owned(),
        dropped: Some(reason.to_owned()),
        checks_run: 0,
        matched: 0,
        requests_sent: 0,
        checks: Vec::new(),
    }
}

/// A `RunToolOutcome` for a tool run the policy did not let through (never
/// spawned). Mirrors the engine's dropped run.
fn not_run_tool(action: &str, reason: &str) -> RunToolOutcome {
    RunToolOutcome {
        action_id: action.to_owned(),
        tool: String::new(),
        ran: false,
        dropped: Some(reason.to_owned()),
        job_id: None,
        state: "dropped".to_owned(),
        hosts_new: 0,
        services_seen: 0,
        summary: reason.to_owned(),
    }
}

impl<R: ApprenticeTools> ApprenticeTools for PolicyFacade<R> {
    // --- the served client went away (T2-A) ---------------------------------
    //
    // Only a facade served over a connection is told this (the Familiar's MCP
    // stream); an orchestrator worker never is. What the caller has parked
    // here is withdrawn through the same token a cancelled work item uses, so
    // a held send cannot be approved after its asker is gone. Fail-closed.

    fn client_gone(&self) {
        if let Some(cancel) = &self.cancel {
            cancel.cancel();
        }
        self.inner.client_gone();
    }

    fn client_unwatched(&self) {
        if let Some(cancel) = &self.cancel {
            cancel.cancel();
        }
        self.inner.client_unwatched();
    }

    // --- read tools: delegated verbatim to the inner caged facade -----------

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

    async fn add_note(&self, args: AddNoteArgs) -> Result<NoteReceipt, ToolError> {
        self.inner.add_note(args).await
    }

    // --- caged send tools: filtered through the policy, then delegated ------

    async fn send_request(&self, args: SendRequestArgs) -> Result<SendOutcome, ToolError> {
        let desc = ProbeDescriptor::from_send(&args);
        let mutating = desc.mutating();
        // Scope first (D-T3.3): what the cage drops is never asked about.
        // The facade's own cage answers and records the drop; the cage in
        // `inner.send_request` still runs for everything let through here.
        let report = self.inner.preflight(Preflight::Send(&args)).await?;
        if let Some(reason) = &report.dropped {
            return Ok(not_sent_send(mutating, false, reason));
        }
        match self.policy.decide(&desc) {
            PolicyDecision::Deny => Ok(not_sent_send(
                mutating,
                false,
                "autonomy policy denied the send (the run is stopping)",
            )),
            // Allow → the inner facade still cages and (if so configured)
            // confirms; a decision to allow is never a decision to send.
            PolicyDecision::Allow => self.inner.send_request(args).await,
            PolicyDecision::Confirm => match self.wait(&desc, &report).await {
                Waited::Approved => {
                    // The policy (not the inner facade) awaited the operator,
                    // so it marks the outcome as confirmed.
                    let mut out = self.inner.send_request(args).await?;
                    out.awaited_confirm = true;
                    Ok(out)
                }
                // Fail-closed: a deny, an evict, a shutdown, a cancelled work
                // item or a closed channel all mean the send does not happen.
                other => Ok(not_sent_send(mutating, true, &other.reason("send"))),
            },
        }
    }

    async fn run_check(&self, args: RunCheckArgs) -> Result<CheckOutcome, ToolError> {
        let desc = ProbeDescriptor::from_check(&args);
        // Scope first (D-T3.3), as for a send.
        let report = self.inner.preflight(Preflight::Check(&args)).await?;
        if let Some(reason) = &report.dropped {
            return Ok(not_sent_check(&args.check_id, reason));
        }
        match self.policy.decide(&desc) {
            PolicyDecision::Deny => Ok(not_sent_check(
                &args.check_id,
                "autonomy policy denied the check (the run is stopping)",
            )),
            PolicyDecision::Allow => self.inner.run_check(args).await,
            PolicyDecision::Confirm => match self.wait(&desc, &report).await {
                Waited::Approved => self.inner.run_check(args).await,
                other => Ok(not_sent_check(&args.check_id, &other.reason("check"))),
            },
        }
    }

    async fn scan(&self, args: ScanArgs) -> Result<ScanDigest, ToolError> {
        // T2-C: a profile scan is target-touching and sends many probes, so it
        // goes through the policy exactly like `run_check` — cage-FIRST (the
        // inner preflight resolves the profile, refuses an intrusive member and
        // runs the scope cage; a drop is never asked about), then the policy's
        // single confirm. The inner `scan` cages again and gates every probe
        // through the scope-attached scanner; nothing here widens that.
        let desc = ProbeDescriptor::from_scan(&args);
        let profile = match desc.kind() {
            ProbeKind::Scan { profile, .. } => profile.clone(),
            _ => String::new(),
        };
        // Scope first (D-T3.3), as for a check.
        let report = self.inner.preflight(Preflight::Scan(&args)).await?;
        if let Some(reason) = &report.dropped {
            return Ok(not_sent_scan(&profile, reason));
        }
        match self.policy.decide(&desc) {
            PolicyDecision::Deny => Ok(not_sent_scan(
                &profile,
                "autonomy policy denied the scan (the run is stopping)",
            )),
            PolicyDecision::Allow => self.inner.scan(args).await,
            PolicyDecision::Confirm => match self.wait(&desc, &report).await {
                Waited::Approved => self.inner.scan(args).await,
                other => Ok(not_sent_scan(&profile, &other.reason("scan"))),
            },
        }
    }

    // --- non-target active-engagement tools: no probe, delegated verbatim ----
    //
    // `oast` registers a callback / polls interactions and `canary` watches
    // already-captured traffic; neither touches the target, so neither is
    // policy-gated. They ride the facade only to reach the engine's engines and
    // return bounded digests (T2-C), exactly like the read tools above.

    async fn oast(&self, args: OastArgs) -> Result<OastDigest, ToolError> {
        self.inner.oast(args).await
    }

    async fn canary(&self, args: CanaryArgs) -> Result<CanaryDigest, ToolError> {
        self.inner.canary(args).await
    }

    async fn run_tool(&self, args: RunToolArgs) -> Result<RunToolOutcome, ToolError> {
        // AT11: a tool run is an active outbound action → the policy is its
        // single confirm (confirm-once). Deny/park/allow mirror the send tools;
        // on Allow the inner facade still builds, vets and scope-gates the argv,
        // so an AllowAlways rule can never run an out-of-scope tool.
        let desc = ProbeDescriptor::from_tool(&args);
        // Scope first (D-T3.3), as for a send: an out-of-scope target or an
        // argv HEXE refuses to build is dropped, never asked about.
        let report = self.inner.preflight(Preflight::Tool(&args)).await?;
        if let Some(reason) = &report.dropped {
            return Ok(not_run_tool(&args.action, reason));
        }
        match self.policy.decide(&desc) {
            PolicyDecision::Deny => Ok(not_run_tool(
                &args.action,
                "autonomy policy denied the tool run (the run is stopping)",
            )),
            PolicyDecision::Allow => self.inner.run_tool(args).await,
            PolicyDecision::Confirm => match self.wait(&desc, &report).await {
                Waited::Approved => self.inner.run_tool(args).await,
                other => Ok(not_run_tool(&args.action, &other.reason("tool run"))),
            },
        }
    }

    async fn preflight(&self, probe: Preflight<'_>) -> Result<PreflightReport, ToolError> {
        self.inner.preflight(probe).await
    }

    // --- accessor passthrough (keep the policy transparent) -----------------

    fn handoffs(&self) -> Option<&HandoffLog> {
        self.inner.handoffs()
    }

    fn asked(&self) -> Option<Asked> {
        self.inner.asked()
    }

    fn role(&self) -> Role {
        self.inner.role()
    }

    fn memory_mode(&self) -> MemoryMode {
        self.inner.memory_mode()
    }

    fn tasks_enabled(&self) -> bool {
        self.inner.tasks_enabled()
    }
}

// ---------------------------------------------------------------------------
// Orchestrator wiring adapter (the AT5 seam)
// ---------------------------------------------------------------------------

/// Wraps an [`InnerFacades`] factory so the orchestrator's `inner.make()` yields
/// a [`PolicyFacade`] over the engine's caged facade, every worker sharing the
/// same `Arc<AutonomyPolicy>`. This is the one line the AT8 engine glue swaps in
/// to put the policy on the worker send path.
pub struct PolicyFacades<F> {
    inner: Arc<F>,
    policy: Arc<AutonomyPolicy>,
}

impl<F> std::fmt::Debug for PolicyFacades<F> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The inner factory is not `Debug` (and has no printable state).
        f.debug_struct("PolicyFacades")
            .field("posture", &self.policy.posture())
            .finish_non_exhaustive()
    }
}

impl<F> PolicyFacades<F> {
    /// Wraps `inner` (the real caged-facade factory) under the shared `policy`.
    pub fn new(inner: Arc<F>, policy: Arc<AutonomyPolicy>) -> Self {
        Self { inner, policy }
    }

    /// The shared policy.
    pub fn policy(&self) -> &Arc<AutonomyPolicy> {
        &self.policy
    }
}

impl<F: InnerFacades> InnerFacades for PolicyFacades<F> {
    type Tools = PolicyFacade<F::Tools>;

    fn make(&self) -> Self::Tools {
        PolicyFacade::new(self.inner.make(), self.policy.clone())
    }

    fn make_for(
        &self,
        cancel: &CancellationToken,
        step: Option<&super::store::Intent>,
    ) -> Self::Tools {
        PolicyFacade::new(self.inner.make_for(cancel, step), self.policy.clone())
            .with_cancel(cancel.clone())
    }
}

/// Clamps a string to at most `max` bytes without splitting a UTF-8 boundary.
fn clamp(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_owned();
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s.get(..end).unwrap_or_default().to_owned()
}

#[cfg(test)]
#[path = "policy_tests.rs"]
mod tests;
