//! The check [`ScanRunner`]: the **one** execution path for both `single` and
//! `sequence` checks (a single check is a degenerate one-step sequence).
//!
//! For each payload the runner places it at the insertion point (or, in the
//! testable template mode, interpolates `{{payload.*}}`), runs the check's steps
//! in order through the F2 [`SendEngine`] (threading capture → rewrite and the
//! shared cookie jar), persists every exchange to history with
//! `ToolSource::Scanner` + an `origin_ref`, assembles a [`MatchCtx`] from the
//! `detect.on` step's response(s) and evaluates the check's matcher expression.
//! Calibration (baseline + benign controls) runs first when enabled, so
//! `diff`/`anomaly` ignore dynamic junk. A required capture that produces
//! nothing yields an `inconclusive` verdict.
//!
//! A check that plants `{{oast.*}}` (M8, [`super::oast`]) gets one freshly
//! minted Oracle payload per payload line; its detection is deferred until
//! the out-of-band wait is over, then every payload's context carries the
//! interactions correlated to its own payload id. Without an Oracle the run
//! is `inconclusive` before anything is sent.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::history::{EntryTimings, HistoryOutcome, HistoryStore, NewEntry, ToolSource};
use crate::http::HttpMessage;
use crate::insertion::{build_request, BuildOptions, Context, InsertionPoint};
use crate::matcher::builtins::signature::TOO_GENERIC;
use crate::matcher::builtins::time::TOO_NOISY;
use crate::matcher::builtins::DiffMatcher;
use crate::matcher::PLUGIN_UNAVAILABLE;
use crate::matcher::{
    MatchCtx, Matcher, MatcherExpr, MatcherKind, OastSignal, Observation, PayloadView,
    TransactionId,
};
use crate::net::upstream::ProxyAddr;
use crate::net::{Exchange, Target};
use crate::oast::{Interaction, Payload, PayloadId};
use crate::scope::{SharedScope, UrlParts};

use super::gate::{BudgetAccount, ScanGate};
use crate::send::{SendEngine, SendError, SendParams, SendPlan, Step, StepError, StepSource, Vars};

use super::check::{Check, ControlKind, PayloadKind, Scale, CORROBORATED_CONFIDENCE};
use super::error::ScanError;
use super::late::{LatePlant, LateWatch};
use super::oast::{self, OastEvidence, OastProbe, MAX_ISSUE_INTERACTIONS};
use super::outcome::{Issue, RunReport, Verdict};
use super::task::ScanId;
use super::tracer::{StoredInputTracer, TracerBook, TracerPlant};
use super::view::Judged;
use crate::canary::{CanaryEngine, CanaryId};

/// Largest request (raw bytes) an active scan will probe with (QA-1156).
///
/// A body past this is pathological for a scan: the runner splices the payload,
/// re-sends and persists a multi-megabyte request *per payload* (baseline +
/// controls + every payload), so a 47 MiB body makes the task look hung for
/// tens of seconds — with no detection gain, since a reflected/injected payload
/// is found near the insertion point, not spread across a huge body. An
/// oversized template short-circuits to an `inconclusive` verdict naming the
/// cap, so the scan completes promptly. Normal-size requests (well under this)
/// are unaffected. Matches HEXE's other 8 MiB body bounds (R1 zstd window,
/// image hard cap).
const MAX_SCAN_REQUEST: usize = 8 << 20;

/// How much earlier than the probe an out-of-band interaction may be
/// timestamped and still count (clock skew between this machine and the
/// Oracle server). Anything older was triggered before the probe was sent —
/// a replayed or stale label — and never confirms it (SC1).
pub(super) const OAST_CLOCK_SKEW: Duration = Duration::from_secs(30);

/// Why a run that ran out of `max_requests` with work left is inconclusive
/// (SC1 review R2): the payloads not sent were never tested.
const BUDGET_REASON: &str = "budget exhausted";

/// The built-in `signature` matcher's id (corroboration reads its markers).
const SIGNATURE_ID: &str = "builtin.signature";

/// Why a cut-off response is not judged (SC1, T9).
const TRUNCATED_REASON: &str =
    "a response was cut at the size limit · a partial body is not judged";

/// How often a run held up by a refused proxy login looks whether it was
/// corrected.
const LOGIN_POLL: Duration = Duration::from_millis(200);

/// A run that a refused proxy login holds up
/// ([`ScanRunner::with_login_pause`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginPause {
    /// Nothing more is sent until the login is corrected; why.
    Paused(String),
    /// It was corrected: the run goes on.
    Resumed,
}

/// What the payload lands in: a request template plus either an insertion point
/// (where the payload is spliced, context-encoded) or nothing (template mode,
/// where the template interpolates `{{payload.raw}}` / `{{payload.transformed}}`
/// — the testable path until M6 supplies a real point from insertion mode).
#[derive(Debug, Clone)]
pub struct InsertionTarget {
    /// The upstream service every step is sent to.
    pub target: Target,
    /// The request under test (the `insertion` step's base request).
    pub template: HttpMessage,
    /// Where the payload is placed; `None` for template mode.
    pub point: Option<InsertionPoint>,
    /// The context the payload lands in (for the matcher's `ctx.insertion`).
    pub context: Context,
}

impl InsertionTarget {
    /// A point-mode target: the payload is spliced at `point` (context-encoded).
    pub fn at_point(target: Target, template: HttpMessage, point: InsertionPoint) -> Self {
        let context = point.context.clone();
        Self {
            target,
            template,
            point: Some(point),
            context,
        }
    }

    /// A template-mode target: the `insertion` step's request is `template`,
    /// which interpolates `{{payload.transformed}}` (and `{{payload.raw}}`).
    /// It is the caller's own text, never a recorded request.
    pub fn template(target: Target, template: HttpMessage) -> Self {
        Self {
            target,
            template: template.typed(),
            point: None,
            context: Context::Custom,
        }
    }

    /// Sets the insertion context reported to the matcher.
    #[must_use]
    pub fn with_context(mut self, context: Context) -> Self {
        self.context = context;
        self
    }
}

/// Runs compiled [`Check`]s against a target. Cheap to clone.
#[derive(Clone)]
pub struct ScanRunner {
    /// Told when a refused proxy login holds a run up; `None`: such a run
    /// ends instead.
    login_pause: Option<mpsc::UnboundedSender<LoginPause>>,
    engine: SendEngine,
    history: Option<HistoryStore>,
    scope: Option<SharedScope>,
    /// The scan-level request budget, shared across every check of the scan
    /// (roadmap §2 G2). Each actual probe send debits it, so spend is counted
    /// even on an error path. `None` applies no scan-level ceiling (only each
    /// check's own `max_requests` bounds the run).
    budget: Option<BudgetAccount>,
    params: SendParams,
    /// History `source` tag on every persisted probe. `Scanner` by default
    /// (an operator scan); an agent-initiated runner overrides it so the audit
    /// trail shows who fired the probe (QA-1341).
    source: ToolSource,
    /// Optional listener-port tag on every persisted probe. `None` for an
    /// operator scan; the Apprentice sets its own listener identity (8081) so
    /// agent probes are attributable like its `send_request` rows (QA-1341).
    listener_port: Option<u16>,
    /// Tag every persisted probe with `session_id = scan:<scan_id>` (Q5: a
    /// task's rows are found exactly). Off by default; the operator's quick
    /// scan turns it on, the Apprentice's `run_check` leaves it off.
    tag_session: bool,
    /// Mints Oracle payloads and collects their interactions (M8); `None`
    /// makes every out-of-band check inconclusive.
    oast: Option<Arc<dyn OastProbe>>,
    /// Where a stored-input tracer run leaves its watch, and the canary
    /// engine that finds its tokens (SC8.c); `None` makes every check that
    /// plants `{{canary}}` inconclusive before anything is sent.
    tracer: Option<(Arc<TracerBook>, Arc<CanaryEngine>)>,
    /// Factor applied to the `threshold_ms` of `time` matchers (tests run
    /// time checks with scaled thresholds and scaled fixture delays; plan
    /// SC1, Q2). `1.0` by default.
    time_scale: f64,
    /// Which classes of probe checks may run ([`ClassPolicy`], FIRSTRUN);
    /// `None` runs every class (a runner built by a test or a tool that
    /// has no such setting).
    policy: Option<super::gate::ClassPolicy>,
}

impl std::fmt::Debug for ScanRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // `HistoryStore` is not `Debug`; report only whether one is attached.
        f.debug_struct("ScanRunner")
            .field("history", &self.history.is_some())
            .field("scope", &self.scope.is_some())
            .field("budget", &self.budget)
            .field("params", &self.params)
            .field("oast", &self.oast.is_some())
            .field("tracer", &self.tracer.is_some())
            .finish()
    }
}

impl ScanRunner {
    /// A runner over `engine`. Attach a history store and a scope gate with the
    /// builder methods.
    pub fn new(engine: SendEngine) -> Self {
        Self {
            login_pause: None,
            engine,
            history: None,
            scope: None,
            budget: None,
            params: SendParams::default(),
            source: ToolSource::Scanner,
            listener_port: None,
            tag_session: false,
            oast: None,
            tracer: None,
            time_scale: 1.0,
            policy: None,
        }
    }

    /// Attaches the class switches (`[scanner] active_checks` /
    /// `intrusive_checks`): a probe check of a class that is off is refused
    /// before anything is sent ([`ScanError::ActiveOff`],
    /// [`ScanError::IntrusiveOff`]).
    #[must_use]
    pub fn with_policy(mut self, policy: super::gate::ClassPolicy) -> Self {
        self.policy = Some(policy);
        self
    }

    /// True if the class switches are attached.
    pub fn has_policy(&self) -> bool {
        self.policy.is_some()
    }

    /// Makes a run wait when the upstream proxy refuses the login, until the
    /// user corrects it or cancels, and says so on `tx`. Without this the
    /// run ends with [`ScanError::ProxyLogin`]. Either way the login is not
    /// tried again: each wrong one can lock the user's account.
    #[must_use]
    pub fn with_login_pause(mut self, tx: mpsc::UnboundedSender<LoginPause>) -> Self {
        self.login_pause = Some(tx);
        self
    }

    /// After `proxy` refused the login for `target`: waits until it is
    /// corrected, or the user allows another try. False: cancelled.
    async fn login_corrected(
        &self,
        target: &Target,
        proxy: Option<&ProxyAddr>,
        reason: String,
        cancel: &CancellationToken,
    ) -> Result<bool, ScanError> {
        let Some(tx) = &self.login_pause else {
            return Err(ScanError::ProxyLogin(reason));
        };
        let client = self.engine.client();
        let corrected = || client.login_is_corrected(target, proxy);
        if !corrected() {
            let _ = tx.send(LoginPause::Paused(reason));
            while !corrected() {
                tokio::select! {
                    _ = cancel.cancelled() => return Ok(false),
                    _ = tokio::time::sleep(LOGIN_POLL) => {}
                }
            }
            let _ = tx.send(LoginPause::Resumed);
        }
        Ok(!cancel.is_cancelled())
    }

    /// Lets checks that plant `{{canary}}` run (the stored-input tracer,
    /// SC8.c): each probe carries a fresh scan-owned canary token, and the
    /// run leaves its watch in `book` and its tokens in `canaries`
    /// ([`TracerBook::register`]). Sends nothing itself.
    #[must_use]
    pub fn with_tracer(mut self, book: Arc<TracerBook>, canaries: Arc<CanaryEngine>) -> Self {
        self.tracer = Some((book, canaries));
        self
    }

    /// Scales the `threshold_ms` of every `time` matcher by `factor` (a
    /// test-visible seam, plan SC1 / Q2: fixtures scale their delays the same
    /// way so time checks run in milliseconds). A factor that is not finite
    /// and above zero is ignored (the scale stays `1.0`).
    #[must_use]
    pub fn with_time_scale(mut self, factor: f64) -> Self {
        if factor.is_finite() && factor > 0.0 {
            self.time_scale = factor;
        }
        self
    }

    /// The detect expression of `check` under this runner's time scale.
    fn detect_expr(&self, detect: &MatcherExpr) -> Option<MatcherExpr> {
        if (self.time_scale - 1.0).abs() < f64::EPSILON {
            return None;
        }
        detect.time_scaled(self.time_scale)
    }

    /// The factor set by [`Self::with_time_scale`] (`1.0` by default).
    pub fn time_scale(&self) -> f64 {
        self.time_scale
    }

    /// Mints Oracle payloads for checks that plant `{{oast.*}}` and collects
    /// their interactions through `probe` (M8). Sends nothing to the target
    /// itself, so scope and budgets are unchanged.
    #[must_use]
    pub fn with_oast(mut self, probe: Arc<dyn OastProbe>) -> Self {
        self.oast = Some(probe);
        self
    }

    /// Overrides the history `source` tag on persisted probes (default
    /// [`ToolSource::Scanner`]). Agent-initiated runs tag [`ToolSource::Apprentice`]
    /// so an audit never mistakes an agent probe for an operator scan (QA-1341).
    #[must_use]
    pub fn with_source(mut self, source: ToolSource) -> Self {
        self.source = source;
        self
    }

    /// Tags persisted probes with a listener port (default `None`). The
    /// Apprentice sets its own listener identity so agent probes are
    /// attributable like its `send_request` rows (QA-1341).
    #[must_use]
    pub fn with_listener_port(mut self, port: u16) -> Self {
        self.listener_port = Some(port);
        self
    }

    /// Tags every persisted probe with `session_id = scan:<scan_id>`, so a
    /// scan task's rows can be listed exactly ("Open its requests in
    /// Traffic", Q5).
    #[must_use]
    pub fn with_session_tag(mut self) -> Self {
        self.tag_session = true;
        self
    }

    /// Persists every probe exchange to `history` (`ToolSource::Scanner`).
    #[must_use]
    pub fn with_history(mut self, history: HistoryStore) -> Self {
        self.history = Some(history);
        self
    }

    /// Enforces `scope` strictly on every probe send (nothing in scope without
    /// an include rule).
    #[must_use]
    pub fn with_scope(mut self, scope: SharedScope) -> Self {
        self.scope = Some(scope);
        self
    }

    /// Attaches a scan-level [`BudgetAccount`] (roadmap §2 G2). Every probe
    /// this runner sends debits it, so a profile run shares one budget across
    /// all member checks and spend is counted even on an error path. Without
    /// one, only each check's own `max_requests` bounds a run.
    #[must_use]
    pub fn with_budget(mut self, budget: BudgetAccount) -> Self {
        self.budget = Some(budget);
        self
    }

    /// Attaches the shared [`ScanGate`] (roadmap §2 G1): the runner takes the
    /// gate's scope *and* its budget account, so the active runner and the
    /// passive runner driven by the same gate share one scope and one budget.
    /// Equivalent to [`Self::with_scope`] + [`Self::with_budget`] from the gate.
    #[must_use]
    pub fn with_gate(mut self, gate: &ScanGate) -> Self {
        self.scope = Some(gate.scope().clone());
        self.budget = Some(gate.budget().clone());
        self
    }

    /// The scan-level budget account, if one is attached.
    pub fn budget(&self) -> Option<&BudgetAccount> {
        self.budget.as_ref()
    }

    /// Requests still allowed by the scan-level budget, or `None` when no
    /// budget is attached or it is unlimited.
    pub fn budget_remaining(&self) -> Option<usize> {
        self.budget.as_ref().and_then(BudgetAccount::remaining)
    }

    /// Counts one actual probe send: bumps the run's local counter and debits
    /// the scan-level budget (if any). Debiting here, at the send, keeps the
    /// account true to real spend even when the run later returns an error.
    fn record_send(&self, requests: &mut usize) {
        *requests += 1;
        if let Some(budget) = &self.budget {
            budget.debit(1);
        }
    }

    /// Sets the per-request send parameters (timeout, body cap).
    #[must_use]
    pub fn with_params(mut self, params: SendParams) -> Self {
        self.params = params;
        self
    }

    /// True when a scope gate is attached. The M6 producer must always attach
    /// the project scope (a runner without one does **not** gate probe sends);
    /// the engine wiring asserts this.
    pub fn has_scope(&self) -> bool {
        self.scope.is_some()
    }

    /// Runs `check` with scan-time parameter values (`[check.params]`,
    /// SC5.a). A required parameter with no value refuses the run before any
    /// send ([`ScanError::MissingParams`], every missing name at once); a
    /// value too long or a URL on another origin is refused
    /// ([`ScanError::ParamRefused`]); a URL out of scope is
    /// [`ScanError::OutOfScope`]. Nothing is sent on a refusal.
    pub async fn run_with_params(
        &self,
        check: &Check,
        insertion: &InsertionTarget,
        params: &super::CheckParams,
        scan_id: &str,
        cancel: &CancellationToken,
    ) -> Result<RunReport, ScanError> {
        let mut watch = None;
        self.run_prepared(check, insertion, params, scan_id, cancel, &mut watch)
            .await
    }

    /// [`ScanRunner::run`], plus the [`LateWatch`] of a run that planted
    /// Oracle payloads and found no interaction inside its wait (SC3 late
    /// hits): the caller keeps listening with it after the run.
    pub async fn run_watched(
        &self,
        check: &Check,
        insertion: &InsertionTarget,
        scan_id: &str,
        cancel: &CancellationToken,
    ) -> Result<(RunReport, Option<LateWatch>), ScanError> {
        self.run_watched_with_params(
            check,
            insertion,
            &super::CheckParams::new(),
            scan_id,
            cancel,
        )
        .await
    }

    /// [`ScanRunner::run_watched`] with scan-time parameter values, as
    /// [`ScanRunner::run_with_params`] takes them.
    pub async fn run_watched_with_params(
        &self,
        check: &Check,
        insertion: &InsertionTarget,
        params: &super::CheckParams,
        scan_id: &str,
        cancel: &CancellationToken,
    ) -> Result<(RunReport, Option<LateWatch>), ScanError> {
        let mut watch = None;
        let report = self
            .run_prepared(check, insertion, params, scan_id, cancel, &mut watch)
            .await?;
        // Only a run that ended unsure listens on: a match needs no late hit
        // and a not-applicable or cancelled run planted nothing to wait for.
        let watch = watch.filter(|_| report.verdict.inconclusive() && !cancel.is_cancelled());
        Ok((report, watch))
    }

    /// Checks the parameters, then runs; `watch` receives the late watch of
    /// an out-of-band run that found nothing in its wait.
    async fn run_prepared(
        &self,
        check: &Check,
        insertion: &InsertionTarget,
        params: &super::CheckParams,
        scan_id: &str,
        cancel: &CancellationToken,
        watch: &mut Option<LateWatch>,
    ) -> Result<RunReport, ScanError> {
        // A passive check judges observed traffic (SC2): it has no steps to
        // run and sends nothing.
        if check.is_passive() {
            return Ok(self.not_applicable(
                check,
                0,
                Vec::new(),
                "a passive check reads observed traffic; it sends nothing".to_owned(),
            ));
        }
        // FIRSTRUN: the one gate for the class switches, before anything
        // else is looked at and long before a send (and again before every
        // request, in `run_variant`'s gate).
        if let Some(policy) = &self.policy {
            policy.permit(check)?;
        }
        let missing = check.missing_params(params);
        if !missing.is_empty() {
            return Err(ScanError::MissingParams {
                check: check.id().to_owned(),
                missing,
            });
        }
        let values = self.params_for_run(check, insertion, params)?;
        self.run_inner(check, insertion, &values, scan_id, cancel, watch)
            .await
    }

    /// Runs `check` against `insertion`, tagging persisted rows with
    /// `scan:<scan_id>/check:<id>/step:<step>`. Returns a [`RunReport`] whose
    /// [`Verdict`] is matched / not-matched / inconclusive; `Err` only for a
    /// pre-send refusal (out of scope, a required parameter with no value) or
    /// a transport-level failure the caller must see. A check that declares
    /// parameters runs with their defaults
    /// ([`run_with_params`](Self::run_with_params) passes values).
    pub async fn run(
        &self,
        check: &Check,
        insertion: &InsertionTarget,
        scan_id: &str,
        cancel: &CancellationToken,
    ) -> Result<RunReport, ScanError> {
        self.run_with_params(
            check,
            insertion,
            &super::CheckParams::new(),
            scan_id,
            cancel,
        )
        .await
    }

    /// The `{{params.*}}` values a run reads: given or default, checked
    /// (length; an absolute URL must be in scope and on the scanned origin,
    /// and is read as its path).
    fn params_for_run(
        &self,
        check: &Check,
        insertion: &InsertionTarget,
        given: &super::CheckParams,
    ) -> Result<Vars, ScanError> {
        let effective = given.effective(check.params());
        let mut vars = Vars::new();
        for (name, value) in effective.iter() {
            let refuse = |reason: String| ScanError::ParamRefused {
                check: check.id().to_owned(),
                name: name.to_owned(),
                reason,
            };
            if value.len() > super::MAX_PARAM_BYTES {
                return Err(refuse(super::ParamProblem::TooLong.message()));
            }
            // SC6: the check's own rule for the value (a success marker too
            // short to mean anything, `account_safe` that is not `true`).
            if let Some(why) = check
                .param_rules()
                .iter()
                .find(|r| r.name == name)
                .and_then(|r| r.refusal(value))
            {
                return Err(refuse(why));
            }
            let mut value = value.to_vec();
            if super::looks_like_url(&value) {
                let text = super::params::absolute_url(&value, insertion.target.scheme.as_str());
                let Some(url) = UrlParts::parse(&text).filter(|u| !u.host.is_empty()) else {
                    return Err(refuse(super::ParamProblem::NotAUrl.message()));
                };
                if let Some(scope) = &self.scope {
                    if !scope.get().url_in_scope(&text) {
                        return Err(ScanError::OutOfScope {
                            origin: format!("{}://{}:{}", url.scheme.as_str(), url.host, url.port),
                        });
                    }
                }
                let t = &insertion.target;
                let same_origin = url.scheme == t.scheme
                    && url.port == t.port
                    && url.host.eq_ignore_ascii_case(&t.host);
                if !same_origin {
                    return Err(refuse(format!(
                        "is on another origin · a check reads its URLs from {}",
                        t
                    )));
                }
                value = origin_form(&text).into_bytes();
            }
            vars.set(format!("params.{name}"), value);
        }
        Ok(vars)
    }

    /// The run itself, with the parameter values already checked; `watch`
    /// receives the late watch of an out-of-band run that found nothing in
    /// its wait.
    async fn run_inner(
        &self,
        check: &Check,
        insertion: &InsertionTarget,
        params: &Vars,
        scan_id: &str,
        cancel: &CancellationToken,
        watch: &mut Option<LateWatch>,
    ) -> Result<RunReport, ScanError> {
        let cfg = check.run_config();
        let max = cfg.max_requests;
        let mut requests = 0usize;
        let mut txns_all: Vec<TransactionId> = Vec::new();
        let mut synthetic = SyntheticIds::default();

        // QA-1156: short-circuit an oversized request before any send, splice
        // or persist, so a 47 MiB body ends promptly (inconclusive) instead of
        // appearing to hang. Bounds the whole run to O(1) work for this check.
        let request_len = insertion.template.as_bytes().len();
        if request_len > MAX_SCAN_REQUEST {
            return Ok(self.inconclusive(
                check,
                0,
                Vec::new(),
                false,
                format!(
                    "request is too large to scan ({} MiB > {} MiB cap) · trim the body first",
                    request_len >> 20,
                    MAX_SCAN_REQUEST >> 20,
                ),
            ));
        }

        // QA-2431: the user's variables fill the user's own base request,
        // once, before any payload is placed; never a check's template step,
        // payload text, capture or rewrite (the engine fills no scanner
        // step).
        let filled = match self.engine.vars() {
            Some(user) => fill_base(user, insertion)?,
            None => None,
        };
        let insertion = filled.as_ref().unwrap_or(insertion);
        // SC6: a pattern that reads a parameter is filled with this run's
        // value before anything is sent.
        let with_params =
            check
                .detect_for_params(params)
                .map_err(|(name, reason)| ScanError::ParamRefused {
                    check: check.id().to_owned(),
                    name,
                    reason,
                })?;
        let unscaled = with_params.as_ref().unwrap_or_else(|| check.detect());
        let scaled = self.detect_expr(unscaled);
        let detect = scaled.as_ref().unwrap_or(unscaled);
        let ctx = RunCtx {
            check,
            insertion,
            scan_id,
            params,
            cancel,
        };

        // --- Preconditions on the request (nothing is sent) ---
        if let Some(reason) = check.when().and_then(|w| {
            w.scheme_mismatch(insertion.target.scheme)
                .or_else(|| w.request_mismatch(&insertion.template, insertion.point.as_ref()))
        }) {
            return Ok(self.not_applicable(check, 0, Vec::new(), reason));
        }
        // SC4 review items 5/6: a payload is sent only where the point can
        // carry its shape (a header line at `header.append`, a pair at an
        // append pair, a member at `body.json.append`). None fits: nothing
        // to send here, before any baseline goes out.
        let fits = |p: &[u8]| {
            insertion
                .point
                .as_ref()
                .is_none_or(|pt| pt.encoding.fits(p))
        };
        if !check.payloads().is_empty() && !check.payloads().iter().any(|p| fits(p)) {
            let label = insertion
                .point
                .as_ref()
                .map_or_else(String::new, |p| p.context.taxonomy());
            return Ok(self.not_applicable(
                check,
                0,
                Vec::new(),
                format!("no payload of this check has the shape {label} takes"),
            ));
        }

        // --- The probes this run sends, in order (SC5: `@base` is derived
        // from the point's value before anything is sent) ---
        let planned = match plan_probes(check, insertion).await {
            Ok(p) => p,
            Err(reason) => return Ok(self.not_applicable(check, 0, Vec::new(), reason)),
        };

        // --- Stored-input tracer (SC8.c): someone must watch for the marker
        // before it is planted ---
        let tracing = if check.uses_canary() {
            match (&self.tracer, ScanId::parse(scan_id)) {
                (Some((book, canaries)), Some(id)) => Some((book, canaries, id)),
                _ => {
                    return Ok(self.inconclusive(
                        check,
                        0,
                        Vec::new(),
                        false,
                        "no stored-input watch is attached to this run, so no marker was planted · nothing was sent".to_owned(),
                    ));
                }
            }
        } else {
            None
        };
        let mut tracer_plants: Vec<TracerPlant> = Vec::new();

        // --- Out-of-band: an Oracle must be there before anything is sent ---
        let probe = if check.uses_oast() {
            let ready = match &self.oast {
                None => Err(
                    "Oracle is not running · set an [oracle] backend (and turn it on) to run out-of-band checks".to_owned(),
                ),
                Some(p) => p
                    .ready()
                    .map(|()| p.clone())
                    .map_err(|e| format!("Oracle not ready · {e}")),
            };
            match ready {
                Ok(p) => Some(p),
                Err(reason) => return Ok(self.inconclusive(check, 0, Vec::new(), false, reason)),
            }
        } else {
            None
        };

        // --- Baseline: the unmodified request (calibration reference, the
        // response preconditions, and `new_only` signatures) ---
        let need_baseline = check.needs_baseline()
            || matches!(check.payload_kind(), PayloadKind::Pairs)
            || cfg.contrast;
        let mut baseline_probes: Vec<Probe> = Vec::new();
        let mut control_probes: Vec<Probe> = Vec::new();
        if need_baseline {
            let base = self
                .run_variant(&ctx, Variant::Baseline, &mut requests, max, &mut synthetic)
                .await?;
            txns_all.extend(base.txns);
            if let Some(reason) = base.inconclusive {
                return Ok(self.inconclusive(check, requests, txns_all, cfg.calibrate, reason));
            }
            if base.detect_probes.is_empty() {
                return Ok(self.inconclusive(
                    check,
                    requests,
                    txns_all,
                    cfg.calibrate,
                    "the baseline produced no response to calibrate on".into(),
                ));
            }
            baseline_probes = base.detect_probes;
            if let Some(reason) = check
                .when()
                .and_then(|w| w.response_mismatch(&baseline_probes[0].judged.view))
            {
                return Ok(self.not_applicable(check, requests, txns_all, reason));
            }
        }

        // --- Calibration controls ---
        if cfg.calibrate {
            for (i, canary) in make_canaries(cfg.control_samples).into_iter().enumerate() {
                if requests >= max || cancel.is_cancelled() {
                    break;
                }
                let value = control_value(check, insertion, i, canary);
                let variant = match &value {
                    Some(v) => Variant::Control(v),
                    None => Variant::Baseline,
                };
                let ctl = self
                    .run_variant(&ctx, variant, &mut requests, max, &mut synthetic)
                    .await?;
                txns_all.extend(ctl.txns);
                if let Some(reason) = ctl.inconclusive {
                    return Ok(self.inconclusive(check, requests, txns_all, true, reason));
                }
                control_probes.extend(ctl.detect_probes);
            }
        }

        // --- Contrast: a benign canary must change the response at all
        // (SC5; a negated `diff` would otherwise hold on a value nobody
        // reads) ---
        if cfg.contrast {
            if requests >= max || cancel.is_cancelled() {
                return Ok(self.inconclusive(
                    check,
                    requests,
                    txns_all,
                    cfg.calibrate,
                    format!("{BUDGET_REASON} · the contrast probe was not sent"),
                ));
            }
            let canary = format!("hexeCT{}", fresh_nonce()).into_bytes();
            let ct = self
                .run_variant(
                    &ctx,
                    Variant::Control(&canary),
                    &mut requests,
                    max,
                    &mut synthetic,
                )
                .await?;
            txns_all.extend(ct.txns);
            if let Some(reason) = ct.inconclusive {
                return Ok(self.inconclusive(check, requests, txns_all, cfg.calibrate, reason));
            }
            let Some(baseline) = baseline_probes.first() else {
                return Ok(self.inconclusive(
                    check,
                    requests,
                    txns_all,
                    cfg.calibrate,
                    "the baseline produced no response to contrast with".into(),
                ));
            };
            let mctx = MatchCtx {
                baseline: baseline.observation(),
                controls: control_probes.iter().map(Probe::observation).collect(),
                test: ct.detect_probes.iter().map(Probe::observation).collect(),
                payload: PayloadView::verbatim(canary.clone()),
                insertion: insertion.context.clone(),
                callback_token: None,
                oast: Vec::new(),
            };
            if !DiffMatcher::default_instance().evaluate(&mctx).matched {
                return Ok(self.not_applicable(
                    check,
                    requests,
                    txns_all,
                    "the value at the point does not change the response (a benign value \
                     answered like the original)"
                        .into(),
                ));
            }
        }

        // --- Payloads ---
        let mut inconclusive: Option<String> = None;
        let mut recipe_skipped = 0usize;
        let mut recipe_failure: Option<String> = None;
        let mut issues: Vec<Issue> = Vec::new();
        // Out-of-band payloads are judged after the wait, all together.
        let mut pending: Vec<Pending> = Vec::new();
        // The signature markers the current / the first matching payload
        // showed (`corroborate`).
        let mut found: BTreeSet<Vec<u8>> = BTreeSet::new();
        let mut first_markers: BTreeSet<Vec<u8>> = BTreeSet::new();
        // The `a` probe of the pair being sent (SC5.c).
        let mut pair_a: Option<Pending> = None;
        let steps_len = check.steps().len().max(1);
        let total = planned.len();
        for (index, plan) in planned.iter().enumerate() {
            found.clear();
            // A new pair starts clean: an `a` left from an earlier pair whose
            // `b` was skipped is never judged against this pair's `b`.
            if matches!(plan.kind, ProbeKind::PairA(_)) {
                pair_a = None;
            }
            if cancel.is_cancelled() {
                break;
            }
            // A payload of another context's shape is not for this point.
            if !fits(&plan.line) {
                continue;
            }
            // One probe is one pass of every step (a sequence is never cut
            // mid-pass), and a pair is sent whole or not at all: never judged
            // on one shape.
            let need = if matches!(plan.kind, ProbeKind::PairA(_)) {
                2 * steps_len
            } else {
                steps_len
            };
            if requests + need > max {
                // Payloads left and no budget: they were never tested.
                inconclusive.get_or_insert_with(|| match plan.kind {
                    ProbeKind::PairA(k) | ProbeKind::PairB(k) => format!(
                        "{BUDGET_REASON} · {k} of {} pairs sent within max_requests",
                        check.pairs().len()
                    ),
                    ProbeKind::Single => format!(
                        "{BUDGET_REASON} · {index} of {total} payloads sent within max_requests"
                    ),
                });
                break;
            }
            let minted = match &probe {
                Some(p) => {
                    let note = format!(
                        "Scan {scan_id} · {} · {} · payload {}",
                        check.id(),
                        insertion.context.taxonomy(),
                        index + 1
                    );
                    match p.mint(note) {
                        Ok(payload) => Some(payload),
                        Err(e) => {
                            inconclusive.get_or_insert_with(|| {
                                format!("no Oracle payload could be minted · {e}")
                            });
                            break;
                        }
                    }
                }
                None => None,
            };
            // One fresh nonce per probe, shared by its steps (SC5.a).
            let nonce = fresh_nonce();
            // One fresh scan-owned canary token per probe (SC8.c).
            let token = if tracing.is_some() {
                match CanaryId::generate() {
                    Ok(t) => Some(t),
                    Err(e) => {
                        inconclusive
                            .get_or_insert_with(|| format!("no marker could be minted · {e}"));
                        break;
                    }
                }
            } else {
                None
            };
            let raw: Vec<u8> = {
                let planted = match &minted {
                    Some(payload) => oast::plant(&plan.raw, payload),
                    None => plan.raw.clone(),
                };
                let filled = fill_text(&planted, params, &nonce);
                match &token {
                    Some(t) => fill_canary(&filled, t),
                    None => filled,
                }
            };
            // A recipe that fails on this payload sends nothing for it: the
            // payload is skipped and counted, never sent half-transformed.
            // It runs on a blocking thread, never on this worker (TX-REV #7).
            let transformed = match &plan.transformed {
                Some(t) => t.clone(),
                None => match check.transform_blocking(&raw).await {
                    Ok(bytes) => bytes,
                    Err(reason) => {
                        recipe_skipped += 1;
                        recipe_failure.get_or_insert(reason);
                        if matches!(plan.kind, ProbeKind::PairA(_)) {
                            pair_a = None;
                        }
                        continue;
                    }
                },
            };
            if matches!(plan.kind, ProbeKind::PairB(_)) && pair_a.is_none() {
                // Its `a` was not sent (a recipe failure): no pair to judge.
                continue;
            }
            let variant = Variant::Test {
                raw: &raw,
                transformed: &transformed,
                oast: minted.as_ref(),
                nonce: &nonce,
                canary: token.as_ref().map(CanaryId::as_str),
            };
            let sent_at = SystemTime::now();
            let before = requests;
            let test = self
                .run_variant(&ctx, variant, &mut requests, max, &mut synthetic)
                .await?;
            txns_all.extend(&test.txns);
            if let Some(token) = token {
                // The marker went out. Its own response is never judged (an
                // echo there is an in-band reflection, not a stored one):
                // the plant is kept for the watch, which judges later rows.
                if let Some(reason) = test.inconclusive.or(test.cut).or(test.unread) {
                    inconclusive.get_or_insert(reason);
                }
                let txn = test
                    .plant_txns
                    .first()
                    .or(test.txns.first())
                    .or(test.detect_probes.first().map(|p| &p.txn))
                    .copied();
                if let Some(txn) = txn {
                    tracer_plants.push(TracerPlant {
                        canary: token,
                        payload: PayloadView::transformed(raw, transformed),
                        insertion: insertion.context.clone(),
                        txn,
                        planted_at: sent_at,
                    });
                }
                continue;
            }
            // QA-2800: a race narrower than declared is no clean miss. A
            // detect that holds on what did *not* happen (a negated member:
            // "never throttled") cannot hold on a cut set either: fewer
            // attempts than declared prove nothing, so that pass is not
            // judged at all (SC6 review 2).
            if let Some(reason) = &test.cut {
                inconclusive.get_or_insert_with(|| reason.clone());
                if detect.of.iter().any(|m| m.negate) {
                    pair_a = None;
                    continue;
                }
            }
            if let Some(reason) = test.inconclusive {
                inconclusive.get_or_insert(reason);
                pair_a = None;
                continue;
            }
            if let Some(reason) = test.unread {
                inconclusive.get_or_insert(reason);
            }
            if test.detect_probes.is_empty() {
                inconclusive
                    .get_or_insert_with(|| "the detect step produced no response".to_owned());
                pair_a = None;
                continue;
            }
            let item = Pending {
                line: plan.line.clone(),
                // A recheck refills `{{nonce}}` from this (QA-2648); an
                // `@base` probe was shaped before the run, so it is kept.
                unfilled: plan.transformed.is_none().then(|| plan.raw.clone()),
                raw: raw.clone(),
                transformed,
                probes: test.detect_probes,
                plant_txns: test.plant_txns,
                payload: minted,
                sent_at,
            };
            if item.payload.is_some() {
                pending.push(item);
                continue;
            }
            let judged = match plan.kind {
                ProbeKind::PairA(_) => {
                    pair_a = Some(item);
                    continue;
                }
                ProbeKind::PairB(_) => {
                    let Some(a) = pair_a.take() else { continue };
                    self.judge_pair(&ctx, detect, &baseline_probes, &control_probes, &a, &item)
                }
                ProbeKind::Single => self.judge(
                    &ctx,
                    detect,
                    &baseline_probes,
                    &control_probes,
                    &item,
                    &[],
                    &mut inconclusive,
                    Some(&mut found),
                ),
            };
            if let Some(issue) = judged {
                let mut issue = issue;
                if cfg.recheck && matches!(plan.kind, ProbeKind::Single) {
                    let cost = (requests - before) + check.steps().len();
                    let again = self
                        .recheck(
                            &ctx,
                            detect,
                            &baseline_probes,
                            &mut control_probes,
                            &item,
                            cost,
                            &mut requests,
                            &mut synthetic,
                            &mut txns_all,
                        )
                        .await?;
                    match again {
                        Recheck::Held(txns) => {
                            for t in txns {
                                issue.hit.touch_txn(t);
                            }
                        }
                        Recheck::Lost => continue,
                        Recheck::Unsure(reason) => {
                            inconclusive.get_or_insert(reason);
                            continue;
                        }
                    }
                }
                if let Some(scale) = check.scale() {
                    // E9: a second shape asking for `factor` times the delay;
                    // the issue is certain only when the delay follows it.
                    let scaled = self
                        .scale_probe(
                            &ctx,
                            scale,
                            &baseline_probes,
                            &control_probes,
                            &item,
                            &mut requests,
                            &mut synthetic,
                            &mut txns_all,
                        )
                        .await?;
                    if let Some(txns) = scaled {
                        issue.confidence = issue.confidence.max(CORROBORATED_CONFIDENCE);
                        issue.hit.confidence = issue.confidence;
                        for t in txns {
                            issue.hit.touch_txn(t);
                        }
                    }
                }
                if cfg.stop_on_first && cfg.corroborate {
                    // A second matching payload corroborates the first issue
                    // only with a marker the first did not show (two shapes
                    // reading two files): raise it and stop. The same file
                    // read twice is one finding seen twice.
                    if let Some(first) = issues.first_mut() {
                        if !found.is_subset(&first_markers) {
                            corroborate(first, &issue);
                            break;
                        }
                        continue;
                    }
                    first_markers = std::mem::take(&mut found);
                    issues.push(issue);
                    continue;
                }
                issues.push(issue);
                if cfg.stop_on_first {
                    break;
                }
            }
        }

        // --- Out-of-band wait, then judge every planted payload ---
        if let (Some(p), false) = (&probe, pending.is_empty()) {
            let ids: Vec<PayloadId> = pending
                .iter()
                .filter_map(|i| i.payload.as_ref().map(|p| p.id().clone()))
                .collect();
            let interactions = p.collect(&ids, cfg.oast_wait, cancel).await;
            let mut by_id: HashMap<&PayloadId, Vec<&Interaction>> = HashMap::new();
            for i in &interactions {
                by_id.entry(&i.payload_id).or_default().push(i);
            }
            for item in &pending {
                if cfg.stop_on_first && !issues.is_empty() {
                    break;
                }
                // An interaction from before the probe was sent (a replayed
                // or stale label) says nothing about this probe.
                let not_before = item
                    .sent_at
                    .checked_sub(OAST_CLOCK_SKEW)
                    .unwrap_or(UNIX_EPOCH);
                let hits: Vec<&Interaction> = item
                    .payload
                    .as_ref()
                    .and_then(|p| by_id.get(p.id()))
                    .map(|v| v.iter().copied().filter(|i| i.at >= not_before).collect())
                    .unwrap_or_default();
                if let Some(issue) = self.judge(
                    &ctx,
                    detect,
                    &baseline_probes,
                    &control_probes,
                    item,
                    &hits,
                    &mut inconclusive,
                    None,
                ) {
                    issues.push(issue);
                }
            }
            if issues.is_empty() && check.has_callback() && !cancel.is_cancelled() {
                // Keep listening after the run (SC3): a target that calls
                // back later (a renderer, a queue) is judged by the watch.
                let plants: Vec<LatePlant> = pending
                    .iter()
                    .filter_map(|item| {
                        let payload = item.payload.as_ref()?;
                        Some(LatePlant {
                            id: payload.id().clone(),
                            label: payload.label(),
                            raw: item.raw.clone(),
                            transformed: item.transformed.clone(),
                            sent_at: item.sent_at,
                            txn: item.probes.first().map(|p| p.txn),
                        })
                    })
                    .collect();
                *watch = LateWatch::new(
                    check,
                    insertion.context.clone(),
                    scan_id,
                    plants,
                    SystemTime::now(),
                );
                inconclusive.get_or_insert_with(|| {
                    format!(
                        "no out-of-band interaction within {} s · a miss does not mean the target is safe",
                        cfg.oast_wait.as_secs()
                    )
                });
            }
        }
        if issues.is_empty() && check.has_callback() && cancel.is_cancelled() {
            inconclusive
                .get_or_insert_with(|| "cancelled before the out-of-band wait ended".into());
        }

        // --- Stored-input tracer: leave the watch (even when cancelled: the
        // markers that went out are on the target) ---
        if let Some((book, canaries, id)) = tracing {
            let planted = tracer_plants.len();
            let mut plants = tracer_plants.into_iter();
            let watch = plants.next().and_then(|first| {
                StoredInputTracer::from_check(check, id, first.canary.clone(), first)
            });
            if let Some(mut watch) = watch {
                for plant in plants {
                    watch.add_plant(plant);
                }
                book.register(watch, canaries);
                inconclusive.get_or_insert_with(|| {
                    format!(
                        "marker planted in {planted} request(s) · listening for it to surface in a later response"
                    )
                });
            } else if planted == 0 {
                inconclusive.get_or_insert_with(|| "no marker was planted".to_owned());
            }
        }

        if let Some(reason) = recipe_failure {
            inconclusive.get_or_insert_with(|| {
                format!("the recipe failed on {recipe_skipped} payload(s), which were not sent · {reason}")
            });
        }

        let mut issues = issues.into_iter();
        let verdict = match (issues.next(), inconclusive) {
            (Some(first), _) => Verdict::Matched(Box::new(first)),
            (None, Some(reason)) => Verdict::Inconclusive { reason },
            (None, None) => Verdict::NotMatched,
        };
        Ok(RunReport {
            check_id: check.id().to_owned(),
            verdict,
            requests_sent: requests,
            transactions: txns_all,
            calibrated: cfg.calibrate,
            more_issues: issues.collect(),
        })
    }

    /// Judges one `[[check.pair]]` (SC5.c): `b` must match the check's
    /// detect expression while `a` does not, and no `diff` member diverges
    /// on `a` (it behaves like the baseline). The issue names `b`; its
    /// evidence names both probes (and the baseline).
    fn judge_pair(
        &self,
        ctx: &RunCtx<'_>,
        detect: &MatcherExpr,
        baseline_probes: &[Probe],
        control_probes: &[Probe],
        a: &Pending,
        b: &Pending,
    ) -> Option<Issue> {
        let baseline = baseline_probes.first()?;
        let a_ctx = MatchCtx {
            baseline: baseline.observation(),
            controls: control_probes.iter().map(Probe::observation).collect(),
            test: a.probes.iter().map(Probe::observation).collect(),
            payload: PayloadView::transformed(a.raw.clone(), a.transformed.clone()),
            insertion: ctx.insertion.context.clone(),
            callback_token: None,
            oast: Vec::new(),
        };
        if detect.evaluate(&a_ctx).matched {
            return None;
        }
        let a_diverges = detect
            .of
            .iter()
            .filter(|m| !m.negate && m.matcher.meta().kind == MatcherKind::Diff)
            .any(|m| m.matcher.evaluate(&a_ctx).matched);
        if a_diverges {
            return None;
        }
        // `b` must differ from `a` itself, not only from the baseline (a
        // page that drifts between the two shapes is not a differential):
        // the check's own `diff` members, else the default diff, with `a`
        // as the reference.
        let a_ref = a.probes.first()?;
        let b_vs_a = MatchCtx {
            baseline: a_ref.observation(),
            controls: control_probes.iter().map(Probe::observation).collect(),
            test: b.probes.iter().map(Probe::observation).collect(),
            payload: PayloadView::transformed(b.raw.clone(), b.transformed.clone()),
            insertion: ctx.insertion.context.clone(),
            callback_token: None,
            oast: Vec::new(),
        };
        let mut diffs = detect
            .of
            .iter()
            .filter(|m| !m.negate && m.matcher.meta().kind == MatcherKind::Diff)
            .peekable();
        let b_differs_from_a = if diffs.peek().is_some() {
            diffs.any(|m| m.matcher.evaluate(&b_vs_a).matched)
        } else {
            DiffMatcher::default_instance().evaluate(&b_vs_a).matched
        };
        if !b_differs_from_a {
            return None;
        }
        let mut unsure = None;
        let mut issue = self.judge(
            ctx,
            detect,
            baseline_probes,
            control_probes,
            b,
            &[],
            &mut unsure,
            None,
        )?;
        // Evidence order: baseline, a, b.
        let mut txns: Vec<TransactionId> = Vec::new();
        txns.push(baseline.txn);
        txns.extend(a.probes.iter().map(|p| p.txn));
        txns.extend(a.plant_txns.iter().copied());
        for t in std::mem::take(&mut issue.hit.txns) {
            if !txns.contains(&t) {
                txns.push(t);
            }
        }
        issue.hit.txns = txns;
        Some(issue)
    }

    /// E9 delay scaling: sends the check's scaled shape (as many samples as
    /// the first payload took) and returns its transactions when its delay
    /// over the baseline is at least `0.8 × factor` times the first one's
    /// (a constant-slow endpoint does not scale). `None` when it does not
    /// scale, or when there is no budget or time to ask.
    #[allow(clippy::too_many_arguments)]
    async fn scale_probe(
        &self,
        ctx: &RunCtx<'_>,
        scale: &Scale,
        baseline_probes: &[Probe],
        control_probes: &[Probe],
        first: &Pending,
        requests: &mut usize,
        synthetic: &mut SyntheticIds,
        txns_all: &mut Vec<TransactionId>,
    ) -> Result<Option<Vec<TransactionId>>, ScanError> {
        let max = ctx.check.run_config().max_requests;
        let cost = first.probes.len().max(1) * ctx.check.steps().len().max(1);
        if max.saturating_sub(*requests) < cost || ctx.cancel.is_cancelled() {
            return Ok(None);
        }
        let nonce = fresh_nonce();
        let raw = fill_text(&scale.payload, ctx.params, &nonce);
        let Ok(transformed) = ctx.check.transform_blocking(&raw).await else {
            return Ok(None);
        };
        let run = self
            .run_variant(
                ctx,
                Variant::Test {
                    raw: &raw,
                    transformed: &transformed,
                    oast: None,
                    nonce: &nonce,
                    canary: None,
                },
                requests,
                max,
                synthetic,
            )
            .await?;
        txns_all.extend(&run.txns);
        if run.inconclusive.is_some() || run.detect_probes.is_empty() {
            return Ok(None);
        }
        let floor = baseline_probes
            .iter()
            .chain(control_probes)
            .map(|p| p.timing.total)
            .max()
            .unwrap_or_default();
        let fastest = |ps: &[Probe]| ps.iter().map(|p| p.timing.total).min();
        let (Some(d1), Some(d2)) = (fastest(&first.probes), fastest(&run.detect_probes)) else {
            return Ok(None);
        };
        let delta1 = d1.saturating_sub(floor).as_secs_f64();
        let delta2 = d2.saturating_sub(floor).as_secs_f64();
        let scales = delta1 > 0.0 && delta2 >= delta1 * scale.factor * 0.8;
        Ok(scales.then_some(run.txns))
    }

    /// Evaluates one payload's detect expression; `hits` are the
    /// out-of-band interactions correlated to its minted payload.
    #[allow(clippy::too_many_arguments)]
    fn judge(
        &self,
        ctx: &RunCtx<'_>,
        detect: &MatcherExpr,
        baseline_probes: &[Probe],
        control_probes: &[Probe],
        item: &Pending,
        hits: &[&Interaction],
        unsure: &mut Option<String>,
        markers: Option<&mut BTreeSet<Vec<u8>>>,
    ) -> Option<Issue> {
        let (check, insertion, scan_id) = (ctx.check, ctx.insertion, ctx.scan_id);
        // SR2: sibling controls (random names where the payloads point) are
        // the reference, not the unmodified request: the first is the
        // baseline the matchers compare with, the others its noise.
        let (baseline_probe, control_probes) = match control_probes.split_first() {
            Some((first, rest)) if check.run_config().control == ControlKind::Sibling => {
                (first, rest)
            }
            _ => (
                baseline_probes.first().or_else(|| item.probes.first())?,
                control_probes,
            ),
        };
        let controls: Vec<Observation<'_>> =
            control_probes.iter().map(Probe::observation).collect();
        let tests: Vec<Observation<'_>> = item.probes.iter().map(Probe::observation).collect();
        let (callback_token, signals) = match &item.payload {
            Some(payload) => {
                let token = payload.label();
                let txn = item.probes.first().map(|p| p.txn);
                let signals: Vec<OastSignal> = hits
                    .iter()
                    .filter_map(|i| OastSignal::from_interaction(i, token.clone()))
                    .map(|s| match txn {
                        Some(t) => s.with_txn(t),
                        None => s,
                    })
                    .collect();
                (Some(token), signals)
            }
            None => (None, Vec::new()),
        };
        let mctx = MatchCtx {
            baseline: baseline_probe.observation(),
            controls,
            test: tests,
            payload: PayloadView::transformed(item.raw.clone(), item.transformed.clone()),
            insertion: insertion.context.clone(),
            callback_token,
            oast: signals,
        };
        let outcome = detect.evaluate(&mctx);
        // SC7.b: a plugin matcher that could not judge (panicked, unloaded)
        // leaves the expression unable to decide, matched or not (a negated
        // member would otherwise hold on its absence).
        let plugin_gone = outcome.ranked.iter().any(|(_, v)| {
            v.evidence
                .set_summary
                .as_ref()
                .and_then(|s| s.note.as_deref())
                == Some(PLUGIN_UNAVAILABLE)
        });
        if plugin_gone {
            unsure.get_or_insert_with(|| {
                format!("{PLUGIN_UNAVAILABLE} (panicked or unloaded) · the check cannot judge")
            });
            return None;
        }
        if !outcome.matched {
            // A `time` member that could not judge (its baseline was as wide
            // as the threshold) makes this miss unsure, not "no delay".
            let note_of = |prefix: &str| {
                outcome.ranked.iter().find_map(|(_, v)| {
                    v.evidence
                        .set_summary
                        .as_ref()
                        .and_then(|s| s.note.as_deref())
                        .filter(|n| n.starts_with(prefix))
                        .map(str::to_owned)
                })
            };
            if let Some(note) = note_of(TOO_NOISY) {
                unsure.get_or_insert_with(|| {
                    format!("{note} · the delay cannot be told from the noise")
                });
            }
            // SC6 `refuse_generic`: the marker matched success and refusal
            // alike, so the race says nothing either way.
            if let Some(note) = note_of(TOO_GENERIC) {
                unsure.get_or_insert_with(|| {
                    format!("{note} · too generic to tell success from refusal")
                });
            }
            return None;
        }
        // Grade raises: floors for the severity and the confidence.
        let mut severity = check.severity();
        let mut confidence = outcome.confidence;
        for raise in check.raises() {
            if raise.applies_to(&item.line) && raise.when.evaluate(&mctx).matched {
                if let Some(s) = raise.severity {
                    severity = severity.max(s);
                }
                if let Some(c) = raise.confidence {
                    confidence = confidence.max(c);
                }
            }
        }
        // The text each matching signature member found (the file or error
        // marker), from the judged views: `corroborate` needs a new one.
        if let Some(markers) = markers {
            let views: HashMap<TransactionId, &HttpMessage> = item
                .probes
                .iter()
                .map(|p| (p.txn, &p.judged.view))
                .collect();
            for (_, v) in &outcome.ranked {
                if !v.matched || v.matcher.as_str() != SIGNATURE_ID {
                    continue;
                }
                for span in &v.evidence.spans {
                    let text = views.get(&span.txn).and_then(|m| {
                        m.as_bytes()
                            .get(span.byte_range.start as usize..span.byte_range.end as usize)
                    });
                    if let Some(t) = text {
                        markers.insert(t.to_vec());
                    }
                }
            }
        }
        let mut hit = outcome.evidence;
        hit.confidence = confidence;
        // SC5 decision 1: a sequence that reads a later step also names the
        // probe that planted what it found (the insertion step's request).
        if check.detect_on_index() != check.insertion_index() {
            for t in &item.plant_txns {
                hit.touch_txn(*t);
            }
        }
        // Matchers saw the judged (decoded) views: name the stored raw bytes.
        let all = baseline_probes
            .iter()
            .chain(std::iter::once(baseline_probe))
            .chain(control_probes)
            .chain(&item.probes);
        let maps: HashMap<TransactionId, &Judged> = all.map(|p| (p.txn, &p.judged)).collect();
        for span in &mut hit.spans {
            if span.which == crate::findings::Side::Response {
                if let Some(j) = maps.get(&span.txn) {
                    span.byte_range = j.to_raw(span.byte_range.clone());
                }
            }
        }
        let detect_step = &check.steps()[check.detect_on_index()];
        Some(Issue {
            check_id: check.id().to_owned(),
            name: check.name().to_owned(),
            severity,
            tags: check.tags().to_vec(),
            confidence,
            insertion: insertion.context.clone(),
            // A `secret` parameter's value never reaches the issue text
            // (the wire bytes in history are what was sent).
            payload: {
                let (raw, transformed) = mask_payload(&item.raw, &item.transformed, ctx);
                PayloadView::transformed(raw, transformed)
            },
            hit,
            origin_ref: format!(
                "scan:{scan_id}/check:{}/step:{}",
                check.id(),
                detect_step.id
            ),
            info: check.info_arc(),
            oast: hits
                .iter()
                .take(MAX_ISSUE_INTERACTIONS)
                .map(|i| OastEvidence::of(i))
                .collect(),
        })
    }

    /// Builds the not-applicable report (a precondition did not hold).
    fn not_applicable(
        &self,
        check: &Check,
        requests: usize,
        txns: Vec<TransactionId>,
        reason: String,
    ) -> RunReport {
        RunReport {
            check_id: check.id().to_owned(),
            verdict: Verdict::NotApplicable { reason },
            requests_sent: requests,
            transactions: txns,
            calibrated: false,
            more_issues: Vec::new(),
        }
    }

    /// Builds the inconclusive report in one place.
    fn inconclusive(
        &self,
        check: &Check,
        requests: usize,
        txns: Vec<TransactionId>,
        calibrated: bool,
        reason: String,
    ) -> RunReport {
        RunReport {
            check_id: check.id().to_owned(),
            verdict: Verdict::Inconclusive { reason },
            requests_sent: requests,
            transactions: txns,
            calibrated,
            more_issues: Vec::new(),
        }
    }

    /// `[check.run] recheck`: after an in-band match, sends one more control
    /// and then the matching payload again, and judges the repeat alone
    /// (with the new control in the noise model). A value-independent
    /// failure that landed on the probe (and its repeats) is gone by then.
    #[allow(clippy::too_many_arguments)]
    async fn recheck(
        &self,
        ctx: &RunCtx<'_>,
        detect: &MatcherExpr,
        baseline_probes: &[Probe],
        control_probes: &mut Vec<Probe>,
        item: &Pending,
        cost: usize,
        requests: &mut usize,
        synthetic: &mut SyntheticIds,
        txns_all: &mut Vec<TransactionId>,
    ) -> Result<Recheck, ScanError> {
        let (check, insertion, cancel) = (ctx.check, ctx.insertion, ctx.cancel);
        let max = check.run_config().max_requests;
        if max.saturating_sub(*requests) < cost {
            return Ok(Recheck::Unsure(format!(
                "{BUDGET_REASON} · a match could not be re-checked within max_requests"
            )));
        }
        if cancel.is_cancelled() {
            return Ok(Recheck::Unsure(
                "cancelled before the match was re-checked".into(),
            ));
        }
        let cfg = check.run_config();
        let index = cfg.control_samples;
        let canary = make_canaries(index + 1).pop().unwrap_or_default();
        let value = control_value(check, insertion, index, canary);
        let variant = match &value {
            Some(v) => Variant::Control(v),
            None => Variant::Baseline,
        };
        let ctl = self
            .run_variant(ctx, variant, requests, max, synthetic)
            .await?;
        txns_all.extend(&ctl.txns);
        if let Some(reason) = ctl.inconclusive {
            return Ok(Recheck::Unsure(reason));
        }
        control_probes.extend(ctl.detect_probes);
        // QA-2648: the repeat is a new probe with its own nonce, so a
        // marker the first probe stored or cached can never confirm it.
        let nonce = fresh_nonce();
        let (raw, transformed) = match &item.unfilled {
            Some(unfilled) if check.uses_nonce() && item.payload.is_none() => {
                let raw = fill_text(unfilled, ctx.params, &nonce);
                match check.transform_blocking(&raw).await {
                    Ok(t) => (raw, t),
                    Err(reason) => {
                        return Ok(Recheck::Unsure(format!(
                            "the re-check payload could not be transformed · {reason}"
                        )))
                    }
                }
            }
            _ => (item.raw.clone(), item.transformed.clone()),
        };
        let again = self
            .run_variant(
                ctx,
                Variant::Test {
                    raw: &raw,
                    transformed: &transformed,
                    oast: None,
                    nonce: &nonce,
                    canary: None,
                },
                requests,
                max,
                synthetic,
            )
            .await?;
        txns_all.extend(&again.txns);
        if let Some(reason) = again.inconclusive {
            return Ok(Recheck::Unsure(reason));
        }
        if again.detect_probes.is_empty() {
            return Ok(Recheck::Unsure(
                "the re-check produced no response".to_owned(),
            ));
        }
        let txns = again.txns.clone();
        let repeat = Pending {
            line: item.line.clone(),
            unfilled: None,
            raw,
            transformed,
            probes: again.detect_probes,
            plant_txns: again.plant_txns,
            payload: None,
            sent_at: SystemTime::now(),
        };
        let mut unsure = None;
        let held = self.judge(
            ctx,
            detect,
            baseline_probes,
            control_probes,
            &repeat,
            &[],
            &mut unsure,
            None,
        );
        Ok(match (held, unsure) {
            (Some(_), _) => Recheck::Held(txns),
            (None, Some(reason)) => Recheck::Unsure(reason),
            (None, None) => Recheck::Lost,
        })
    }

    /// Runs one variant (one pass of the whole step list) and collects the
    /// `detect.on` responses, persisting every exchange.
    #[allow(clippy::too_many_arguments)]
    async fn run_variant(
        &self,
        ctx: &RunCtx<'_>,
        variant: Variant<'_>,
        requests: &mut usize,
        max: usize,
        synthetic: &mut SyntheticIds,
    ) -> Result<VariantRun, ScanError> {
        let (check, insertion, scan_id, cancel) =
            (ctx.check, ctx.insertion, ctx.scan_id, ctx.cancel);
        // The names a check's own text reads this pass (SC5): the probe's
        // nonce (fresh per pass, shared by its steps), the parameters and
        // the payload (empty for the baseline, the control value for a
        // control).
        let fresh;
        let (nonce, raw, transformed): (&str, &[u8], &[u8]) = match &variant {
            Variant::Baseline => {
                fresh = fresh_nonce();
                (&fresh, b"", b"")
            }
            Variant::Control(v) => {
                fresh = fresh_nonce();
                (&fresh, v, v)
            }
            Variant::Test {
                raw,
                transformed,
                nonce,
                ..
            } => (nonce, raw, transformed),
        };
        let mut vars = ctx.params.clone();
        vars.set("nonce", nonce.as_bytes().to_vec());
        if let Variant::Test {
            canary: Some(token),
            ..
        } = &variant
        {
            vars.set("canary", token.as_bytes().to_vec());
        }
        vars.set("payload.raw", raw.to_vec());
        vars.set("payload.transformed", transformed.to_vec());
        let mut run = VariantRun::default();
        // Build the concrete step list for this variant. A value with a line
        // break that would land in a step's head stops the list there: that
        // step and every later one are not sent.
        let mut steps: Vec<Step> = Vec::with_capacity(check.steps().len());
        for cs in check.steps() {
            let request = match cs.source {
                // A parameter value with CR/LF/NUL never reaches a head: a
                // payload carrying it spliced into a head point (a header
                // value has no encoding) is not sent (SC5 review item 1).
                StepSource::Insertion
                    if head_bound_param(insertion, transformed, ctx.params).is_some() =>
                {
                    let name =
                        head_bound_param(insertion, transformed, ctx.params).unwrap_or_default();
                    run.inconclusive = Some(head_break(&name, &cs.id));
                    break;
                }
                StepSource::Insertion => match self.bake_insertion(
                    insertion,
                    &variant,
                    &vars,
                    check.run_config().unmodified,
                )? {
                    Ok(r) => r,
                    Err(name) => {
                        run.inconclusive = Some(head_break(&name, &cs.id));
                        break;
                    }
                },
                StepSource::Template if cs.original => insertion.template.clone(),
                StepSource::Template => match &cs.request {
                    Some(req) => {
                        let unfilled = cs.fallback_original
                            && super::params::referenced(req.as_bytes())
                                .iter()
                                .any(|n| !vars.contains(&format!("params.{n}")));
                        if unfilled {
                            insertion.template.clone()
                        } else {
                            let bytes = req.as_bytes();
                            match vars.interpolate_checked(bytes, crate::vars::head_end(bytes)) {
                                Ok(filled) => HttpMessage::request(filled).typed(),
                                Err(name) => {
                                    run.inconclusive = Some(head_break(&name, &cs.id));
                                    break;
                                }
                            }
                        }
                    }
                    // compile() guarantees a template step has a request.
                    None => {
                        return Err(ScanError::BuildRequest(format!(
                            "template step `{}` has no request",
                            cs.id
                        )))
                    }
                },
            };
            let rewrites = cs
                .rewrites
                .iter()
                .map(|r| crate::send::Rewrite {
                    point: r.point.clone(),
                    value: String::from_utf8_lossy(&vars.interpolate(r.value.as_bytes()))
                        .into_owned(),
                })
                .collect();
            steps.push(Step {
                source: cs.source,
                request,
                captures: cs.captures.clone(),
                rewrites,
                // SC6 `unmodified`: every copy is byte for byte the request
                // under test, so the jar never tops up a repeat's cookies.
                use_cookie_jar: cs.use_cookie_jar
                    && !(check.run_config().unmodified && cs.source == StepSource::Insertion),
                // Scanner steps all go to the scope-checked insertion
                // target (the plan's); per-step targets are Recast's (Q3).
                target: None,
                timeout: None,
                fix_content_length: false,
                // QA-2431: a check never reads the user's variables; the
                // base request was filled before the run (`fill_base`).
                user_vars: false,
            });
        }

        if steps.is_empty() {
            return Ok(run);
        }

        // Scope gate — every step's target+path must be in scope.
        if let Some(scope) = &self.scope {
            let current = scope.get();
            for st in &steps {
                if !current.request_in_scope(&insertion.target, &st.request) {
                    return Err(ScanError::OutOfScope {
                        origin: insertion.target.to_string(),
                    });
                }
            }
        }

        let is_calibration = matches!(variant, Variant::Baseline | Variant::Control(_));
        // The scope is checked again on each step's rendered bytes, right
        // before it goes out: a pre-send hook (P0.3) may have changed the
        // path, and the gate must see exactly what is sent (QA-1845).
        // FIRSTRUN: so are the class switches, before every request, so
        // switching active (or intrusive) checks off stops a running check
        // at its next send and not only the checks started afterwards.
        let scope = self.scope.clone();
        let policy = self.policy.clone();
        let gate = move |_: usize, t: &crate::net::Target, r: &crate::http::HttpMessage| {
            if let Some(Err(e)) = policy.as_ref().map(|p| p.permit(check)) {
                return Err(e.to_string());
            }
            match &scope {
                Some(s) if !s.get().request_in_scope(t, r) => Err(format!("{t} is not in scope")),
                _ => Ok(()),
            }
        };
        let report = loop {
            // The remaining budget caps this pass's multiplier so the run's
            // total send count never exceeds `max_requests` (QA-1111).
            let budget = max.saturating_sub(*requests);
            let plan = plan_for(check, steps.len(), is_calibration, budget);
            if !is_calibration {
                run.cut = race_cut(check, steps.len(), &plan);
            }
            let proxy = self.engine.client().proxy_for(&insertion.target);
            let report = self
                .engine
                .execute_gated(
                    &plan,
                    &insertion.target,
                    &steps,
                    &self.params,
                    cancel,
                    &gate,
                    &mut |_| {},
                )
                .await?;
            let Some(reason) = report.login_refused() else {
                break report;
            };
            // The proxy refused the login. This pass is recorded but not
            // judged; it is sent again once the login is corrected.
            for sr in report.iterations.iter().flat_map(|it| &it.runs) {
                let step = &check.steps()[sr.index];
                let origin_ref = format!("scan:{scan_id}/check:{}/step:{}", check.id(), step.id);
                let session = self.tag_session.then(|| format!("scan:{scan_id}"));
                let target = &insertion.target;
                let txn = match &sr.result {
                    Ok(exchange) => {
                        self.record_send(requests);
                        self.persist(target, exchange, &origin_ref, session, synthetic)
                            .await
                    }
                    Err(err @ SendError::Net(_)) => {
                        let request = &steps[sr.index].request;
                        self.persist_failure(target, request, err, &origin_ref, session, synthetic)
                            .await
                    }
                    Err(_) => continue,
                };
                run.txns.push(txn);
            }
            if !self
                .login_corrected(&insertion.target, proxy.as_deref(), reason, cancel)
                .await?
            {
                return Ok(run);
            }
            if *requests >= max {
                run.inconclusive = Some(BUDGET_REASON.to_owned());
                return Ok(run);
            }
        };
        let mut refused = false;

        let detect_on = check.detect_on_index();
        let plant = check.insertion_index();
        for iteration in &report.iterations {
            for sr in &iteration.runs {
                let step = &check.steps()[sr.index];
                let origin_ref = format!("scan:{scan_id}/check:{}/step:{}", check.id(), step.id);
                let session = self.tag_session.then(|| format!("scan:{scan_id}"));
                if run.unread.is_none() {
                    run.unread = sr.unread.first().cloned();
                }
                match &sr.result {
                    Ok(exchange) => {
                        self.record_send(requests);
                        let txn = self
                            .persist(&insertion.target, exchange, &origin_ref, session, synthetic)
                            .await;
                        run.txns.push(txn);
                        if sr.index == plant && plant != detect_on {
                            run.plant_txns.push(txn);
                        }
                        if sr.index == detect_on && exchange.response_truncated {
                            // Judging a partial body against a whole one
                            // reads the cut as "changed" (or as nothing).
                            run.inconclusive
                                .get_or_insert_with(|| TRUNCATED_REASON.to_owned());
                        } else if sr.index == detect_on {
                            // Matchers judge the decoded body (QA-2596/2597).
                            let judged = Judged::of(&exchange.response);
                            if judged.truncated {
                                run.inconclusive
                                    .get_or_insert_with(|| TRUNCATED_REASON.to_owned());
                            } else {
                                run.detect_probes.push(Probe {
                                    txn,
                                    judged,
                                    timing: exchange.timings,
                                });
                            }
                        }
                    }
                    // A required capture produced nothing: inconclusive (no
                    // network attempt, so not counted).
                    Err(SendError::Step(StepError::MissingCapture(name))) => {
                        run.inconclusive.get_or_insert_with(|| {
                            format!("required capture `{name}` was not found")
                        });
                    }
                    // A required capture was too large to read, or a rewrite
                    // had no safe address: nothing more was sent.
                    Err(SendError::Step(
                        e @ (StepError::CaptureTooLarge { .. } | StepError::UnsafePoint(_)),
                    )) => {
                        run.inconclusive.get_or_insert_with(|| e.to_string());
                    }
                    // A value with a line break for the head: the step was
                    // not rendered, so nothing went out (QA-1840, SC5).
                    Err(SendError::Step(StepError::UnsafeValue(name))) => {
                        run.inconclusive
                            .get_or_insert_with(|| head_break(name, &step.id));
                    }
                    // The gate refused the rendered request: nothing was
                    // sent for this step (or after it); the run ends below.
                    Err(SendError::Refused(_)) => refused = true,
                    // A transport-level failure for this step: persist a failed
                    // row for the audit trail and count the attempt.
                    Err(err) => {
                        self.record_send(requests);
                        let txn = self
                            .persist_failure(
                                &insertion.target,
                                &steps[sr.index].request,
                                err,
                                &origin_ref,
                                session,
                                synthetic,
                            )
                            .await;
                        run.txns.push(txn);
                    }
                }
            }
        }
        if refused {
            // The class switch went off under the run: say that, not
            // "out of scope".
            if let Some(policy) = &self.policy {
                policy.permit(check)?;
            }
            return Err(ScanError::OutOfScope {
                origin: insertion.target.to_string(),
            });
        }
        Ok(run)
    }

    /// Builds the `insertion` step's request for a variant (`unmodified`:
    /// the request under test itself, SC6).
    /// `Ok(Err(name))`: the value of `name` has a line break for the head
    /// (template mode), so the step is not sent.
    fn bake_insertion(
        &self,
        insertion: &InsertionTarget,
        variant: &Variant<'_>,
        run_vars: &Vars,
        unmodified: bool,
    ) -> Result<Result<HttpMessage, String>, ScanError> {
        match &insertion.point {
            // SC6 `unmodified`: every copy is the request under test, byte
            // for byte (never re-encoded through the point).
            Some(_) if unmodified => Ok(Ok(insertion.template.clone())),
            Some(point) => match variant {
                // The baseline keeps the original value untouched — the
                // strongest reference for `diff`/`anomaly`.
                Variant::Baseline => Ok(Ok(insertion.template.clone())),
                Variant::Control(canary) => splice(point, &insertion.template, canary).map(Ok),
                Variant::Test { transformed, .. } => {
                    splice(point, &insertion.template, transformed)
                        .map(|r| Ok(r.with_payload_names(transformed, &insertion.template)))
                }
            },
            None => {
                // Template mode: interpolate the payload vars ourselves (the
                // send engine only seeds `target.*`); `{{target.*}}` and
                // captures are left for the engine.
                let minted = match variant {
                    Variant::Test { oast, .. } => *oast,
                    _ => None,
                };
                // `{{oast.*}}` in the template itself takes this payload's
                // Oracle payload too; the payload, nonce and parameters are
                // the run's (SC5).
                let mut vars = minted.map(oast::vars_for).unwrap_or_default();
                vars.extend(run_vars);
                let head_end = crate::vars::head_end(insertion.template.as_bytes());
                Ok(vars.fill_request(&insertion.template, head_end))
            }
        }
    }

    /// Persists a successful exchange, returning its transaction id (a synthetic
    /// negative id when no store is attached, so matcher evidence still links).
    async fn persist(
        &self,
        target: &Target,
        exchange: &Exchange,
        origin_ref: &str,
        session: Option<String>,
        synthetic: &mut SyntheticIds,
    ) -> TransactionId {
        let Some(store) = &self.history else {
            return synthetic.next();
        };
        let mut entry = NewEntry::new(
            self.source.clone(),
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
        entry.origin_ref = Some(origin_ref.to_owned());
        entry.listener_port = self.listener_port;
        entry.session_id = session;
        self.insert(store, entry, synthetic).await
    }

    /// Persists a failed step (request only) for the audit trail.
    async fn persist_failure(
        &self,
        target: &Target,
        request: &HttpMessage,
        error: &SendError,
        origin_ref: &str,
        session: Option<String>,
        synthetic: &mut SyntheticIds,
    ) -> TransactionId {
        let Some(store) = &self.history else {
            return synthetic.next();
        };
        let mut entry = NewEntry::new(self.source.clone(), target.clone(), request.clone(), None);
        entry.completed = Some(SystemTime::now());
        entry.outcome = HistoryOutcome::Failed;
        entry.error = Some(error.to_string());
        entry.wire = error.wire_facts();
        entry.origin_ref = Some(origin_ref.to_owned());
        entry.listener_port = self.listener_port;
        entry.session_id = session;
        self.insert(store, entry, synthetic).await
    }

    async fn insert(
        &self,
        store: &HistoryStore,
        entry: NewEntry,
        synthetic: &mut SyntheticIds,
    ) -> TransactionId {
        match store.insert(vec![entry]).await {
            Ok(rows) => rows
                .first()
                .map(|r| TransactionId::from(r.id))
                .unwrap_or_else(|| synthetic.next()),
            Err(err) => {
                tracing::warn!(error = %err, "could not record scanner probe in history");
                synthetic.next()
            }
        }
    }
}

/// The user's variables filled into the base request of `insertion`
/// (QA-2431): every bound `{{name}}` the user wrote in the template (one
/// that came with a recorded request is text) except one that
/// overlaps the insertion point (the payload replaces those bytes), the
/// point's span moved to where its bytes now sit. Untargeted variables only
/// when the target is in scope ([`UserVars`](crate::vars::UserVars)). `None`
/// when nothing was filled; a value with a line break for a placeholder in
/// the request head is refused, as on any send.
fn fill_base(
    user: &crate::vars::UserVars,
    insertion: &InsertionTarget,
) -> Result<Option<InsertionTarget>, ScanError> {
    let resolved = user.resolve(&insertion.target, &insertion.template);
    let bytes = insertion.template.as_bytes();
    let head_end = crate::vars::head_end(bytes);
    let point = insertion.point.as_ref().map(|p| p.span);
    let (mut added, mut removed) = (0usize, 0usize);
    let mut edits = Vec::new();
    for p in insertion.template.variables() {
        let Some(value) = resolved.vars.get(p.name) else {
            continue;
        };
        if point.is_some_and(|s| p.span.start < s.end.max(s.start + 1) && s.start < p.span.end) {
            continue;
        }
        if p.span.start < head_end && value.iter().any(|b| matches!(b, b'\r' | b'\n')) {
            return Err(ScanError::BuildRequest(
                crate::vars::HeadBreak(p.name.to_owned()).to_string(),
            ));
        }
        edits.push((
            crate::http::Span::new(p.span.start, p.span.end),
            value.to_vec(),
        ));
        if point.is_some_and(|s| p.span.end <= s.start) {
            added += value.len();
            removed += p.span.len();
        }
    }
    if edits.is_empty() {
        return Ok(None);
    }
    let mut filled = insertion.clone();
    filled
        .template
        .replace_spans(edits)
        .map_err(|e| ScanError::BuildRequest(e.to_string()))?;
    if let Some(p) = filled.point.as_mut() {
        // Only placeholders wholly before the point moved it; `removed`
        // counts bytes before `start`, so this cannot underflow.
        let start = p.span.start + added - removed;
        p.span = crate::http::Span::new(start, start + p.span.len());
    }
    Ok(Some(filled))
}

/// Raises `first` to certain with `second`'s evidence folded in
/// (`[check.run] corroborate`: a second payload matched too).
fn corroborate(first: &mut Issue, second: &Issue) {
    first.confidence = first.confidence.max(CORROBORATED_CONFIDENCE);
    first.hit.confidence = first.confidence;
    for txn in &second.hit.txns {
        first.hit.touch_txn(*txn);
    }
    for span in &second.hit.spans {
        first.hit.add_span(span.clone());
    }
}

/// Splices `payload` (context-encoded by the point) into `template` at `point`,
/// fixing `Content-Length`.
fn splice(
    point: &InsertionPoint,
    template: &HttpMessage,
    payload: &[u8],
) -> Result<HttpMessage, ScanError> {
    build_request(
        template,
        &[(point, payload)],
        BuildOptions {
            update_content_length: true,
        },
    )
    .map_err(|e| ScanError::BuildRequest(e.to_string()))
}

/// Which value the `insertion` step carries this pass.
enum Variant<'a> {
    /// The original value, untouched (the calibration baseline).
    Baseline,
    /// A benign canary control (calibration noise model).
    Control(&'a [u8]),
    /// A real payload: `raw` (dumb) and `transformed` (after the recipe),
    /// plus the Oracle payload it plants, if any, and the probe's nonce.
    Test {
        raw: &'a [u8],
        transformed: &'a [u8],
        oast: Option<&'a Payload>,
        nonce: &'a str,
        /// The probe's scan-owned canary token (SC8.c), for a step or
        /// rewrite that reads `{{canary}}` itself.
        canary: Option<&'a str>,
    },
}

/// What every pass of one run shares.
struct RunCtx<'a> {
    check: &'a Check,
    insertion: &'a InsertionTarget,
    scan_id: &'a str,
    /// `params.<name>` → the value the run reads.
    params: &'a Vars,
    cancel: &'a CancellationToken,
}

/// What a planned probe is (SC5.c pairs are two probes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProbeKind {
    /// One payload judged on its own.
    Single,
    /// Pair `k`'s `a` shape (should behave like the baseline).
    PairA(usize),
    /// Pair `k`'s `b` shape (should diverge).
    PairB(usize),
}

/// One probe a run sends, in order.
#[derive(Debug, Clone)]
struct Planned {
    /// The payload as the check wrote it (what a raise's `payloads` names).
    line: Vec<u8>,
    /// The payload before the probe's nonce/params are filled.
    raw: Vec<u8>,
    /// The as-sent form when already computed (`@base`: derived and shaped
    /// before anything is sent).
    transformed: Option<Vec<u8>>,
    kind: ProbeKind,
}

/// The probes `check` sends at `insertion`, in order. `Err` (not
/// applicable) when `@base` has nothing to derive: an empty value, no
/// derivation that applies, or only derivations equal to the value.
async fn plan_probes(check: &Check, insertion: &InsertionTarget) -> Result<Vec<Planned>, String> {
    let single = |line: &Vec<u8>| Planned {
        line: line.clone(),
        raw: line.clone(),
        transformed: None,
        kind: ProbeKind::Single,
    };
    match check.payload_kind() {
        PayloadKind::Lines => Ok(check.payloads().iter().map(single).collect()),
        PayloadKind::Pairs => Ok(check
            .pairs()
            .iter()
            .enumerate()
            .flat_map(|(k, (a, b))| {
                [
                    Planned {
                        line: a.clone(),
                        raw: a.clone(),
                        transformed: None,
                        kind: ProbeKind::PairA(k),
                    },
                    Planned {
                        line: b.clone(),
                        raw: b.clone(),
                        transformed: None,
                        kind: ProbeKind::PairB(k),
                    },
                ]
            })
            .collect()),
        PayloadKind::Base(derive) => {
            let Some(point) = &insertion.point else {
                return Err("`@base` needs an insertion point with a value".into());
            };
            let base = super::derive::decode_value(&point.encoding, &point.base_value);
            if base.is_empty() {
                return Err("the value at the point is empty · nothing to derive from".into());
            }
            // SC6 `unmodified`: the one probe is the request as it is.
            if check.run_config().unmodified {
                return Ok(vec![Planned {
                    line: base.clone(),
                    raw: base.clone(),
                    transformed: Some(base),
                    kind: ProbeKind::Single,
                }]);
            }
            let derived: Vec<Vec<u8>> = if derive.is_empty() {
                vec![base.clone()]
            } else {
                derive.iter().filter_map(|d| d.apply(&base)).collect()
            };
            let mut out: Vec<Planned> = Vec::new();
            for raw in derived {
                let Ok(transformed) = check.transform_blocking(&raw).await else {
                    continue;
                };
                // A derived payload equal to the value it came from would
                // compare the request with itself.
                if transformed == base
                    || out
                        .iter()
                        .any(|p| p.transformed.as_ref() == Some(&transformed))
                {
                    continue;
                }
                out.push(Planned {
                    line: raw.clone(),
                    raw,
                    transformed: Some(transformed),
                    kind: ProbeKind::Single,
                });
            }
            if out.is_empty() {
                return Err(
                    "no payload derived from the value differs from it · nothing to send".into(),
                );
            }
            Ok(out)
        }
    }
}

/// A fresh per-probe nonce: 12 lowercase ASCII alphanumerics (survives every
/// encoding unchanged; 36^12 ≈ 2^62 values) from the system's random
/// source. Uniqueness is probabilistic, about 62 bits: a repeat within one
/// project is vanishingly unlikely, not impossible. The process counter is
/// mixed into the last two characters, and stands in for the randomness if
/// the source ever fails (then nonces are predictable but still distinct
/// within a process for 65 536 probes).
fn fresh_nonce() -> String {
    use ring::rand::SecureRandom as _;
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    const ALPHABET: &[u8; 36] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut bytes = [0u8; 12];
    let random_ok = ring::rand::SystemRandom::new().fill(&mut bytes).is_ok();
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    if !random_ok {
        let mixed = (nanos as u64) ^ n.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        bytes[..8].copy_from_slice(&mixed.to_le_bytes());
    }
    // The counter's low bits make the last characters distinct per process.
    let tail = n.to_le_bytes();
    bytes[10] ^= tail[0];
    bytes[11] ^= tail[1];
    bytes
        .iter()
        .map(|b| char::from(ALPHABET[usize::from(*b) % ALPHABET.len()]))
        .collect()
}

/// `text` with the probe's `{{nonce}}` and the run's `{{params.*}}` filled
/// (any other placeholder is left for the send engine).
fn fill_text(text: &[u8], params: &Vars, nonce: &str) -> Vec<u8> {
    let mut vars = params.clone();
    vars.set("nonce", nonce.as_bytes().to_vec());
    vars.interpolate(text)
}

/// `text` with the probe's `{{canary}}` filled with its scan-owned token
/// (SC8.c; any other placeholder is kept).
fn fill_canary(text: &[u8], token: &CanaryId) -> Vec<u8> {
    let mut vars = Vars::new();
    vars.set("canary", token.as_bytes().to_vec());
    vars.interpolate(text)
}

/// An absolute URL's origin-form (`/path?query`, `/` when it has none).
fn origin_form(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let path = rest.find(['/', '?']).map_or("", |i| &rest[i..]);
    let path = path.split('#').next().unwrap_or_default();
    if path.is_empty() {
        "/".to_owned()
    } else if path.starts_with('?') {
        format!("/{path}")
    } else {
        path.to_owned()
    }
}

/// The shown mark for a masked secret.
const SECRET_MARK: &str = "•••";

/// An issue's payload pair with every `secret` parameter of this run
/// masked (SC5: secrets are masked on every surface but the wire). The raw
/// form has the secret's bytes replaced; the transformed form too when no
/// recipe changed it, else (the secret's encoded spelling is not known
/// here) the whole field. A secret shorter than [`MIN_MASKED_SECRET`] bytes
/// is never byte-masked (it would also hide unrelated bytes, and leave the
/// rest readable): any field that holds it is masked whole.
fn mask_payload(raw: &[u8], transformed: &[u8], ctx: &RunCtx<'_>) -> (Vec<u8>, Vec<u8>) {
    let secrets: Vec<&[u8]> = ctx
        .check
        .params()
        .iter()
        .filter(|p| p.secret)
        .filter_map(|p| ctx.params.get(&format!("params.{}", p.name)))
        .filter(|v| !v.is_empty())
        .collect();
    mask_with(raw, transformed, &secrets)
}

/// [`mask_payload`] over the given secret values.
fn mask_with(raw: &[u8], transformed: &[u8], secrets: &[&[u8]]) -> (Vec<u8>, Vec<u8>) {
    let holds = |hay: &[u8], s: &[u8]| hay.windows(s.len()).any(|w| w == s);
    if !secrets
        .iter()
        .any(|s| holds(raw, s) || holds(transformed, s))
    {
        return (raw.to_vec(), transformed.to_vec());
    }
    let whole = SECRET_MARK.as_bytes().to_vec();
    let short = secrets
        .iter()
        .any(|s| s.len() < MIN_MASKED_SECRET && holds(raw, s));
    let masked_raw = if short {
        whole.clone()
    } else {
        secrets
            .iter()
            .fold(raw.to_vec(), |acc, s| mask_bytes(&acc, s))
    };
    let masked_transformed = if transformed == raw {
        masked_raw.clone()
    } else {
        whole
    };
    (masked_raw, masked_transformed)
}

/// Shortest secret masked byte by byte.
const MIN_MASKED_SECRET: usize = 4;

/// `bytes` with every occurrence of `secret` shown as [`SECRET_MARK`].
fn mask_bytes(bytes: &[u8], secret: &[u8]) -> Vec<u8> {
    if secret.is_empty() {
        return bytes.to_vec();
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        if bytes.get(i..i + secret.len()) == Some(secret) {
            out.extend_from_slice(SECRET_MARK.as_bytes());
            i += secret.len();
        } else {
            out.push(b);
            i += 1;
        }
    }
    out
}

/// The parameter (`params.<name>`) whose value has CR, LF or NUL and is in
/// `payload`, when the insertion point sits in the request head; `None`
/// otherwise (a body point carries the bytes as the body allows).
fn head_bound_param(insertion: &InsertionTarget, payload: &[u8], params: &Vars) -> Option<String> {
    let point = insertion.point.as_ref()?;
    let bytes = insertion.template.as_bytes();
    if point.span.start >= crate::vars::head_end(bytes) {
        return None;
    }
    params.iter().find_map(|(name, value)| {
        let bad = value.iter().any(|b| matches!(b, b'\r' | b'\n' | 0));
        let present = !value.is_empty() && payload.windows(value.len()).any(|w| w == value);
        (name.starts_with("params.") && bad && present).then(|| name.to_owned())
    })
}

/// Why a step was not sent: a value with a line break for its head.
fn head_break(name: &str, step: &str) -> String {
    format!(
        "the value of `{name}` has a line break · step `{step}` was not sent (it would split the request head)"
    )
}

/// What re-checking a match (`[check.run] recheck`) found.
enum Recheck {
    /// The payload matched again: these exchanges join the evidence.
    Held(Vec<TransactionId>),
    /// It did not: the first match was not caused by the payload.
    Lost,
    /// The re-check could not be made (budget, cancel, no response).
    Unsure(String),
}

/// The value of calibration control `index`: `None` re-sends the original
/// request (`control = "repeat"`), else a canary, a typed look-alike, or a
/// random name shaped like one of the check's payloads (`sibling`).
fn control_value(
    check: &Check,
    insertion: &InsertionTarget,
    index: usize,
    canary: Vec<u8>,
) -> Option<Vec<u8>> {
    match (check.run_config().control, &insertion.point) {
        // The original request again: the noise of an untouched request,
        // for checks where replacing the value is the test.
        (ControlKind::Repeat, _) => None,
        (ControlKind::Typed, Some(point)) => {
            Some(typed_control(&point.base_value, index).unwrap_or(canary))
        }
        // SR2: a name that cannot exist, at the place the payloads ask for
        // (an `@base` check has no payload text: its point's value shapes
        // the control instead).
        (ControlKind::Sibling, point) => Some(
            sibling_control(check.payloads(), index)
                .or_else(|| {
                    point
                        .as_ref()
                        .and_then(|p| typed_control(&p.base_value, index))
                })
                .unwrap_or(canary),
        ),
        _ => Some(canary),
    }
}

/// A random name shaped like payload `index % len` (`control = "sibling"`,
/// SR2): the stem of its last path segment (the part before the last `.`,
/// or the whole segment when that part is empty, as in `.bak`) has every
/// letter and digit rotated within its class, so `/.git/HEAD` becomes
/// `/.git/IFBE` and `/crossdomain.xml` `/dspttepnbjo.xml`: the same place,
/// extension and length, a file that does not exist. A segment with no
/// letter or digit (`~`) has its last byte replaced by a letter instead
/// (`index.php~` → `index.phpa`). Later rounds over the payloads rotate
/// further. `None` when there is no payload or its last segment is empty.
fn sibling_control(payloads: &[Vec<u8>], index: usize) -> Option<Vec<u8>> {
    let n = payloads.len();
    let payload = payloads.get(index.checked_rem(n)?)?;
    let shift = ((index / n) % 7) as u8 + 1;
    let seg = payload
        .iter()
        .rposition(|&b| b == b'/')
        .map_or(0, |i| i + 1);
    let stem_end = payload[seg..]
        .iter()
        .rposition(|&b| b == b'.')
        .map(|d| seg + d)
        .filter(|&d| payload[seg..d].iter().any(u8::is_ascii_alphanumeric))
        .unwrap_or(payload.len());
    let mut out = payload.clone();
    for b in &mut out[seg..stem_end] {
        *b = rotate(*b, shift);
    }
    if out == *payload {
        // Nothing to rotate: the same length, one letter at the end.
        let last = out.len().checked_sub(1).filter(|&i| i >= seg)?;
        out[last] = b'a' + shift - 1;
    }
    (out != *payload).then_some(out)
}

/// `b` rotated `shift` places within its class (digit, lower, upper);
/// anything else unchanged.
fn rotate(b: u8, shift: u8) -> u8 {
    match b {
        b'0'..=b'9' => b'0' + (b - b'0' + shift) % 10,
        b'a'..=b'z' => b'a' + (b - b'a' + shift) % 26,
        b'A'..=b'Z' => b'A' + (b - b'A' + shift) % 26,
        other => other,
    }
}

/// One payload's run, kept for judging (now, or after the out-of-band wait).
struct Pending {
    /// The payload as the check wrote it (a raise's `payloads` name it).
    line: Vec<u8>,
    /// The payload before `{{nonce}}`/`{{params.*}}` were filled, when the
    /// as-sent form is computed per probe (not for a pre-shaped `@base`).
    unfilled: Option<Vec<u8>>,
    raw: Vec<u8>,
    transformed: Vec<u8>,
    probes: Vec<Probe>,
    /// The insertion step's transactions when detect reads a later step
    /// (the probe that planted what was found).
    plant_txns: Vec<TransactionId>,
    payload: Option<Payload>,
    /// When the payload's probe went out (stale interactions are older).
    sent_at: SystemTime,
}

/// One detect-step response kept alive so a borrowing [`Observation`] can be
/// built for evaluation.
struct Probe {
    txn: TransactionId,
    /// The response as matchers judge it (decoded body, raw head).
    judged: Judged,
    timing: crate::net::Timings,
}

impl Probe {
    fn observation(&self) -> Observation<'_> {
        Observation::new(&self.judged.view, self.timing, self.txn)
    }
}

/// What one variant pass yielded.
#[derive(Default)]
struct VariantRun {
    detect_probes: Vec<Probe>,
    txns: Vec<TransactionId>,
    /// The insertion step's transactions (when detect reads another step).
    plant_txns: Vec<TransactionId>,
    inconclusive: Option<String>,
    /// The budget cut the test pass's race (or its repeats) below what the
    /// check declares (QA-2800): the pass is still judged (a narrower race
    /// that matched is still an issue), but a miss is not a clean one.
    cut: Option<String>,
    /// An optional capture was too large to read, and the steps went on
    /// without it: a match still counts, a miss is not a clean one.
    unread: Option<String>,
}

/// Hands out monotonic negative transaction ids when no history store is
/// attached, so matcher evidence still links (real store ids are positive).
#[derive(Default)]
struct SyntheticIds {
    n: i64,
}

impl SyntheticIds {
    fn next(&mut self) -> TransactionId {
        self.n -= 1;
        TransactionId(self.n)
    }
}

/// The send plan for a variant: calibration never races or repeats; the test
/// pass uses the insertion step's send-plan fields (a single-step check can
/// race; multi-step per-step races are deferred to M6).
///
/// `budget` is the requests still allowed in the whole run (`max_requests`
/// minus what has already been sent). The insertion step's `parallel` × `repeat`
/// is clamped so **one variant pass cannot exceed the remaining budget** — this
/// is what makes `max_requests` a hard ceiling even against a hostile check that
/// declares an enormous `repeat`/`parallel` (QA-1111). Calibration passes carry
/// no multiplier (`repeat`/`parallel` = 1), so a pass costs `steps` requests.
fn plan_for(check: &Check, steps_len: usize, calibration: bool, budget: usize) -> SendPlan {
    if calibration {
        return if steps_len == 1 {
            SendPlan::single()
        } else {
            SendPlan::sequence_shared()
        };
    }
    let insertion = &check.steps()[check.insertion_index()];
    let budget = budget.max(1);
    let mut plan = if steps_len == 1 && insertion.parallel > 1 {
        // Race: cap concurrency to the budget, then repeat to what still fits,
        // so parallel × repeat ≤ budget.
        let parallel = insertion.parallel.min(budget);
        let repeat = insertion.repeat.max(1).min((budget / parallel).max(1));
        SendPlan::parallel(parallel, insertion.sync).with_repeat(repeat)
    } else if steps_len == 1 {
        SendPlan::single().with_repeat(insertion.repeat.max(1).min(budget))
    } else {
        // A sequence pass sends `steps_len` requests; repeat only as many whole
        // passes as the budget affords.
        let repeat = insertion.repeat.max(1).min((budget / steps_len).max(1));
        SendPlan::sequence_shared().with_repeat(repeat)
    };
    if let Some(rate) = insertion.rate {
        plan = plan.with_rate(rate);
    }
    plan
}

/// Why a test pass was cut (QA-2800, SC6 review): the budget left fewer
/// copies (`parallel` × `repeat`) than the insertion step declares, so the
/// race was narrower, or the repeats fewer, than the check asked for (a
/// rate check must never report "never throttled" on fewer attempts than it
/// declares). `None` for a pass that was sent whole.
fn race_cut(check: &Check, steps_len: usize, plan: &SendPlan) -> Option<String> {
    let insertion = &check.steps()[check.insertion_index()];
    let race = steps_len == 1 && insertion.parallel > 1;
    let declared = if race { insertion.parallel } else { 1 };
    let want = declared.saturating_mul(insertion.repeat.max(1));
    let sent = if race { plan.parallel } else { 1 };
    let got = sent.saturating_mul(plan.repeat);
    (got < want).then(|| {
        let what = if race { "the race" } else { "the repeats" };
        format!("{BUDGET_REASON} · {what} sent {got} of {want} within max_requests")
    })
}

/// A benign control shaped like `base` (`control = "typed"`): every digit and
/// letter is rotated within its own class, everything else kept, so a number
/// stays a number and an id, UUID or e-mail keeps its format. `None` when
/// `base` has nothing to rotate (the caller falls back to a canary).
fn typed_control(base: &[u8], index: usize) -> Option<Vec<u8>> {
    let shift = (index % 7) as u8 + 1;
    let hexish = base.iter().all(|b| b.is_ascii_hexdigit() || *b == b'-');
    let out: Vec<u8> = base
        .iter()
        .map(|&b| match b {
            b'0'..=b'9' if !hexish => b'0' + (b - b'0' + shift) % 10,
            b'0'..=b'9' | b'a'..=b'f' | b'A'..=b'F' if hexish => {
                let v = (b as char).to_digit(16).unwrap_or(0) as u8;
                let digit = b"0123456789abcdef"[usize::from((v + shift) % 16)];
                if b.is_ascii_uppercase() {
                    digit.to_ascii_uppercase()
                } else {
                    digit
                }
            }
            b'a'..=b'z' => b'a' + (b - b'a' + shift) % 26,
            b'A'..=b'Z' => b'A' + (b - b'A' + shift) % 26,
            other => other,
        })
        .collect();
    (out != base).then_some(out)
}

/// Benign, context-neutral canary tokens for calibration (alphanumeric so they
/// survive most encodings unchanged and carry no payload semantics).
fn make_canaries(count: usize) -> Vec<Vec<u8>> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    (0..count)
        .map(|i| {
            let mix = nonce ^ (i as u32).wrapping_mul(2_654_435_761);
            format!("hexeCAL{mix:08x}{i:02x}").into_bytes()
        })
        .collect()
}

#[cfg(test)]
mod fill_base_tests {
    //! QA-2431 review: [`fill_base`] around the insertion point.
    use super::*;
    use crate::http::Span;
    use crate::insertion::Encoding;
    use crate::net::Scheme;
    use crate::scope::{Scope, ScopeRule};
    use crate::vars::{SharedVars, UserVars, VarFile, VarStore};

    fn target() -> Target {
        Target::new(Scheme::Http, "h.example", 80)
    }

    /// `a` = "LONGVALUE" (longer than `{{a}}`), `b` = "" (shorter), `nl` a
    /// line break; `h.example` in scope.
    fn user() -> UserVars {
        let mut project = VarFile::default();
        project.set(None, "a", "LONGVALUE").unwrap();
        project.set(None, "b", "").unwrap();
        project.set(None, "nl", "x\r\ny").unwrap();
        UserVars::new(
            SharedVars::new(VarStore {
                global: VarFile::default(),
                project,
            }),
            SharedScope::new(Scope::new().include(ScopeRule::host("h.example").unwrap())),
        )
    }

    fn at(raw: &str, start: usize, end: usize) -> InsertionTarget {
        let template = HttpMessage::request(raw.as_bytes().to_vec()).typed();
        let point = InsertionPoint::new(
            &template,
            Span::new(start, end),
            Context::Custom,
            "p",
            Encoding::None,
        )
        .unwrap();
        InsertionTarget::at_point(target(), template, point)
    }

    fn find(raw: &str, needle: &str) -> usize {
        raw.find(needle).unwrap()
    }

    /// Placeholders before (growing and shrinking) and after the point are
    /// filled; the point still covers its own base value.
    #[test]
    fn the_point_moves_with_placeholders_before_it() {
        let raw = "GET /{{a}}/{{b}}?q=ORIG&z={{a}} HTTP/1.1\r\nHost: h\r\n\r\n";
        let s = find(raw, "ORIG");
        let filled = fill_base(&user(), &at(raw, s, s + 4)).unwrap().unwrap();
        assert_eq!(
            filled.template.as_bytes(),
            b"GET /LONGVALUE/?q=ORIG&z=LONGVALUE HTTP/1.1\r\nHost: h\r\n\r\n"
        );
        let p = filled.point.unwrap();
        assert_eq!(filled.template.span_bytes(p.span), b"ORIG");
        assert!(p.matches(&filled.template));
    }

    /// A placeholder the point covers or touches is left as typed (the
    /// payload replaces it); a zero-length point inside one too.
    #[test]
    fn a_placeholder_under_the_point_is_not_filled() {
        let raw = "GET /?q={{a}}&r={{a}} HTTP/1.1\r\nHost: h\r\n\r\n";
        let s = find(raw, "{{a}}");
        let filled = fill_base(&user(), &at(raw, s, s + 5)).unwrap().unwrap();
        assert_eq!(
            filled.template.as_bytes(),
            b"GET /?q={{a}}&r=LONGVALUE HTTP/1.1\r\nHost: h\r\n\r\n"
        );
        let p = filled.point.unwrap();
        assert_eq!(filled.template.span_bytes(p.span), b"{{a}}");
        // Partly overlapping (the point ends inside the placeholder).
        let filled = fill_base(&user(), &at(raw, s - 2, s + 2)).unwrap().unwrap();
        assert!(filled
            .template
            .as_bytes()
            .starts_with(b"GET /?q={{a}}&r=LONGVALUE"));
        // Zero-length point inside the placeholder.
        let filled = fill_base(&user(), &at(raw, s + 2, s + 2)).unwrap().unwrap();
        assert!(filled
            .template
            .as_bytes()
            .starts_with(b"GET /?q={{a}}&r=LONGVALUE"));
        // Zero-length point right after it: filled, the point moves.
        let filled = fill_base(&user(), &at(raw, s + 5, s + 5)).unwrap().unwrap();
        let p = filled.point.unwrap();
        assert_eq!(p.span.start, s + "LONGVALUE".len());
        assert!(p.span.is_empty());
    }

    /// A line break for a head placeholder refuses the scan (nothing is
    /// sent); in the body it is filled.
    #[test]
    fn a_line_break_in_the_head_is_refused() {
        let raw = "GET /?q=ORIG HTTP/1.1\r\nX: {{nl}}\r\n\r\n";
        let s = find(raw, "ORIG");
        assert!(matches!(
            fill_base(&user(), &at(raw, s, s + 4)),
            Err(ScanError::BuildRequest(_))
        ));
        let raw = "POST /?q=ORIG HTTP/1.1\r\nHost: h\r\n\r\nb={{nl}}";
        let filled = fill_base(&user(), &at(raw, s + 1, s + 5)).unwrap().unwrap();
        assert!(filled.template.as_bytes().ends_with(b"b=x\r\ny"));
    }

    /// Out of scope an untargeted variable is not filled at all.
    #[test]
    fn out_of_scope_nothing_is_filled() {
        let raw = "GET /?q=ORIG&a={{a}} HTTP/1.1\r\nHost: h.example\r\n\r\n";
        let s = find(raw, "ORIG");
        let mut it = at(raw, s, s + 4);
        it.target = Target::new(Scheme::Http, "other.example", 80);
        assert!(fill_base(&user(), &it).unwrap().is_none());
    }
}

#[cfg(test)]
mod sc5_helper_tests {
    //! SC5: the per-probe nonce, origin-form and text filling.
    use super::*;

    #[test]
    fn nonces_are_alphanumeric_and_never_repeat() {
        let mut seen = BTreeSet::new();
        for _ in 0..500 {
            let n = fresh_nonce();
            assert_eq!(n.len(), 12);
            assert!(n
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()));
            assert!(seen.insert(n));
        }
    }

    #[test]
    fn origin_form_keeps_path_and_query() {
        assert_eq!(origin_form("http://h.test/a/b?x=1#f"), "/a/b?x=1");
        assert_eq!(origin_form("https://h.test"), "/");
        assert_eq!(origin_form("http://h.test?q"), "/?q");
    }

    #[test]
    fn a_param_line_break_never_reaches_a_head_point() {
        use crate::insertion::{discover_with, DiscoverOptions};
        let msg = HttpMessage::request(
            b"POST /a?q=1 HTTP/1.1\r\nHost: t.test\r\nX-Note: hi\r\n\r\nb=2".to_vec(),
        );
        let found = discover_with(
            &msg,
            DiscoverOptions {
                headers: true,
                ..DiscoverOptions::default()
            },
        );
        let at = |name: &str| {
            let p = found
                .points
                .iter()
                .find(|p| p.name == name)
                .cloned()
                .unwrap();
            InsertionTarget::at_point(
                Target::new(crate::net::Scheme::Http, "t.test", 80),
                msg.clone(),
                p,
            )
        };
        let mut params = Vars::new();
        params.set("params.v", b"a\r\nX-Evil: 1".to_vec());
        let payload = b"pre a\r\nX-Evil: 1";
        assert_eq!(
            head_bound_param(&at("X-Note"), payload, &params).as_deref(),
            Some("params.v")
        );
        assert_eq!(
            head_bound_param(&at("q"), payload, &params).as_deref(),
            Some("params.v")
        );
        assert_eq!(
            head_bound_param(&at("b"), payload, &params),
            None,
            "a body point"
        );
        assert_eq!(head_bound_param(&at("X-Note"), b"clean", &params), None);
    }

    #[test]
    fn secrets_are_masked_in_both_forms() {
        let (r, t) = mask_with(b"tok=s3cret!", b"tok=s3cret!", &[b"s3cret"]);
        assert_eq!(r, "tok=•••!".as_bytes());
        assert_eq!(t, r);
        // A recipe changed it: the transformed form is masked whole.
        let (r, t) = mask_with(b"tok=s3cret", b"dG9rPXMzY3JldA==", &[b"s3cret"]);
        assert_eq!(r, "tok=•••".as_bytes());
        assert_eq!(t, "•••".as_bytes());
        // A short secret masks the whole field.
        let (r, _) = mask_with(b"a=xy&b=1", b"a=xy&b=1", &[b"xy"]);
        assert_eq!(r, "•••".as_bytes());
        // No secret in it: unchanged.
        let (r, _) = mask_with(b"plain", b"plain", &[b"s3cret"]);
        assert_eq!(r, b"plain");
    }

    #[test]
    fn fill_text_fills_nonce_and_params_only() {
        let mut params = Vars::new();
        params.set("params.read_url", b"/p".to_vec());
        let out = fill_text(b"{{nonce}} {{params.read_url}} {{other}}", &params, "abc");
        assert_eq!(out, b"abc /p {{other}}");
    }
}

#[cfg(test)]
mod sibling_tests {
    //! SR2: the random names `control = "sibling"` asks for.
    use super::sibling_control;

    fn p(list: &[&str]) -> Vec<Vec<u8>> {
        list.iter().map(|s| s.as_bytes().to_vec()).collect()
    }

    #[test]
    fn the_stem_of_the_last_segment_is_rotated() {
        let ps = p(&["/.git/HEAD", "/crossdomain.xml", ".bak", "/a/v2.tar.gz"]);
        let got = |i| String::from_utf8(sibling_control(&ps, i).unwrap()).unwrap();
        assert_eq!(got(0), "/.git/IFBE");
        assert_eq!(got(1), "/dspttepnbjo.xml");
        assert_eq!(got(2), ".cbl");
        assert_eq!(got(3), "/a/w3.ubs.gz");
        // A second round over the payloads rotates further.
        assert_eq!(got(4), "/.git/JGCF");
    }

    #[test]
    fn a_segment_without_letters_gets_one_and_an_empty_one_is_none() {
        assert_eq!(sibling_control(&p(&["~"]), 0), Some(b"a".to_vec()));
        assert_eq!(sibling_control(&p(&["/x/~"]), 1), Some(b"/x/b".to_vec()));
        assert_eq!(sibling_control(&p(&["/"]), 0), None);
        assert_eq!(sibling_control(&p(&["/a/"]), 0), None);
        assert_eq!(sibling_control(&[], 0), None);
    }

    #[test]
    fn a_control_never_equals_its_payload_and_keeps_its_length() {
        let ps = p(&["/.hg/requires", ".old", "/x.php~", "/Z9"]);
        for i in 0..40 {
            if let Some(c) = sibling_control(&ps, i) {
                let src = &ps[i % ps.len()];
                assert_ne!(&c, src);
                assert_eq!(c.len(), src.len());
            }
        }
    }
}
