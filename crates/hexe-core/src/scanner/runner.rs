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

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use tokio_util::sync::CancellationToken;

use crate::history::{EntryTimings, HistoryOutcome, HistoryStore, NewEntry, ToolSource};
use crate::http::HttpMessage;
use crate::insertion::{build_request, BuildOptions, Context, InsertionPoint};
use crate::matcher::{MatchCtx, OastSignal, Observation, PayloadView, TransactionId};
use crate::net::{Exchange, Target};
use crate::oast::{Interaction, Payload, PayloadId};
use crate::scope::SharedScope;
use crate::send::{SendEngine, SendError, SendParams, SendPlan, Step, StepError, StepSource};

use super::check::{Check, ControlKind};
use super::error::ScanError;
use super::oast::{self, OastEvidence, OastProbe, MAX_ISSUE_INTERACTIONS};
use super::outcome::{Issue, RunReport, Verdict};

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
    pub fn template(target: Target, template: HttpMessage) -> Self {
        Self {
            target,
            template,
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
    engine: SendEngine,
    history: Option<HistoryStore>,
    scope: Option<SharedScope>,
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
}

impl std::fmt::Debug for ScanRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // `HistoryStore` is not `Debug`; report only whether one is attached.
        f.debug_struct("ScanRunner")
            .field("history", &self.history.is_some())
            .field("scope", &self.scope.is_some())
            .field("params", &self.params)
            .field("oast", &self.oast.is_some())
            .finish()
    }
}

impl ScanRunner {
    /// A runner over `engine`. Attach a history store and a scope gate with the
    /// builder methods.
    pub fn new(engine: SendEngine) -> Self {
        Self {
            engine,
            history: None,
            scope: None,
            params: SendParams::default(),
            source: ToolSource::Scanner,
            listener_port: None,
            tag_session: false,
            oast: None,
        }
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

    /// Runs `check` against `insertion`, tagging persisted rows with
    /// `scan:<scan_id>/check:<id>/step:<step>`. Returns a [`RunReport`] whose
    /// [`Verdict`] is matched / not-matched / inconclusive; `Err` only for a
    /// pre-send refusal (out of scope) or a transport-level failure the caller
    /// must see.
    pub async fn run(
        &self,
        check: &Check,
        insertion: &InsertionTarget,
        scan_id: &str,
        cancel: &CancellationToken,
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

        // --- Preconditions on the request (nothing is sent) ---
        if let Some(reason) = check
            .when()
            .and_then(|w| w.request_mismatch(&insertion.template, insertion.point.as_ref()))
        {
            return Ok(self.not_applicable(check, 0, Vec::new(), reason));
        }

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
        let need_baseline = check.needs_baseline();
        let mut baseline_probes: Vec<Probe> = Vec::new();
        let mut control_probes: Vec<Probe> = Vec::new();
        if need_baseline {
            let base = self
                .run_variant(
                    check,
                    insertion,
                    scan_id,
                    Variant::Baseline,
                    &mut requests,
                    max,
                    &mut synthetic,
                    cancel,
                )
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
                .and_then(|w| w.response_mismatch(&baseline_probes[0].response))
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
                let typed;
                let variant = match (cfg.control, &insertion.point) {
                    // The original request again: the noise of an untouched
                    // request, for checks where replacing the value is the test.
                    (ControlKind::Repeat, _) => Variant::Baseline,
                    (ControlKind::Typed, Some(point)) => {
                        typed = typed_control(&point.base_value, i).unwrap_or(canary);
                        Variant::Control(&typed)
                    }
                    _ => Variant::Control(&canary),
                };
                let ctl = self
                    .run_variant(
                        check,
                        insertion,
                        scan_id,
                        variant,
                        &mut requests,
                        max,
                        &mut synthetic,
                        cancel,
                    )
                    .await?;
                txns_all.extend(ctl.txns);
                if let Some(reason) = ctl.inconclusive {
                    return Ok(self.inconclusive(check, requests, txns_all, true, reason));
                }
                control_probes.extend(ctl.detect_probes);
            }
        }

        // --- Payloads ---
        let mut inconclusive: Option<String> = None;
        let mut recipe_skipped = 0usize;
        let mut recipe_failure: Option<String> = None;
        let mut issues: Vec<Issue> = Vec::new();
        // Out-of-band payloads are judged after the wait, all together.
        let mut pending: Vec<Pending> = Vec::new();
        for (index, line) in check.payloads().iter().enumerate() {
            if requests >= max || cancel.is_cancelled() {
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
            let planted;
            let raw: &Vec<u8> = match &minted {
                Some(payload) => {
                    planted = oast::plant(line, payload);
                    &planted
                }
                None => line,
            };
            // A recipe that fails on this payload sends nothing for it: the
            // payload is skipped and counted, never sent half-transformed.
            // It runs on a blocking thread, never on this worker (TX-REV #7).
            let transformed = match check.transform_blocking(raw).await {
                Ok(bytes) => bytes,
                Err(reason) => {
                    recipe_skipped += 1;
                    recipe_failure.get_or_insert(reason);
                    continue;
                }
            };
            let variant = Variant::Test {
                raw,
                transformed: &transformed,
                oast: minted.as_ref(),
            };
            let test = self
                .run_variant(
                    check,
                    insertion,
                    scan_id,
                    variant,
                    &mut requests,
                    max,
                    &mut synthetic,
                    cancel,
                )
                .await?;
            txns_all.extend(&test.txns);
            if let Some(reason) = test.inconclusive {
                inconclusive.get_or_insert(reason);
                continue;
            }
            if test.detect_probes.is_empty() {
                inconclusive
                    .get_or_insert_with(|| "the detect step produced no response".to_owned());
                continue;
            }
            let item = Pending {
                raw: raw.clone(),
                transformed,
                probes: test.detect_probes,
                payload: minted,
            };
            if item.payload.is_some() {
                pending.push(item);
                continue;
            }
            if let Some(issue) = self.judge(
                check,
                insertion,
                scan_id,
                &baseline_probes,
                &control_probes,
                &item,
                &[],
            ) {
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
                let hits: Vec<&Interaction> = item
                    .payload
                    .as_ref()
                    .and_then(|p| by_id.get(p.id()))
                    .cloned()
                    .unwrap_or_default();
                if let Some(issue) = self.judge(
                    check,
                    insertion,
                    scan_id,
                    &baseline_probes,
                    &control_probes,
                    item,
                    &hits,
                ) {
                    issues.push(issue);
                }
            }
            if issues.is_empty() && check.has_callback() && !cancel.is_cancelled() {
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

    /// Evaluates one payload's detect expression; `hits` are the
    /// out-of-band interactions correlated to its minted payload.
    #[allow(clippy::too_many_arguments)]
    fn judge(
        &self,
        check: &Check,
        insertion: &InsertionTarget,
        scan_id: &str,
        baseline_probes: &[Probe],
        control_probes: &[Probe],
        item: &Pending,
        hits: &[&Interaction],
    ) -> Option<Issue> {
        let baseline_probe = baseline_probes.first().or_else(|| item.probes.first())?;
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
        let ctx = MatchCtx {
            baseline: baseline_probe.observation(),
            controls,
            test: tests,
            payload: PayloadView::transformed(item.raw.clone(), item.transformed.clone()),
            insertion: insertion.context.clone(),
            callback_token,
            oast: signals,
        };
        let outcome = check.detect().evaluate(&ctx);
        if !outcome.matched {
            return None;
        }
        let detect_step = &check.steps()[check.detect_on_index()];
        Some(Issue {
            check_id: check.id().to_owned(),
            name: check.name().to_owned(),
            severity: check.severity(),
            tags: check.tags().to_vec(),
            confidence: outcome.confidence,
            insertion: insertion.context.clone(),
            payload: PayloadView::transformed(item.raw.clone(), item.transformed.clone()),
            hit: outcome.evidence,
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

    /// Runs one variant (one pass of the whole step list) and collects the
    /// `detect.on` responses, persisting every exchange.
    #[allow(clippy::too_many_arguments)]
    async fn run_variant(
        &self,
        check: &Check,
        insertion: &InsertionTarget,
        scan_id: &str,
        variant: Variant<'_>,
        requests: &mut usize,
        max: usize,
        synthetic: &mut SyntheticIds,
        cancel: &CancellationToken,
    ) -> Result<VariantRun, ScanError> {
        // Build the concrete step list for this variant.
        let mut steps: Vec<Step> = Vec::with_capacity(check.steps().len());
        for cs in check.steps() {
            let request = match cs.source {
                StepSource::Insertion => self.bake_insertion(insertion, &variant)?,
                StepSource::Template => match &cs.request {
                    Some(req) => req.clone(),
                    // compile() guarantees a template step has a request.
                    None => {
                        return Err(ScanError::BuildRequest(format!(
                            "template step `{}` has no request",
                            cs.id
                        )))
                    }
                },
            };
            steps.push(Step {
                source: cs.source,
                request,
                captures: cs.captures.clone(),
                rewrites: cs.rewrites.clone(),
                use_cookie_jar: cs.use_cookie_jar,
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
        // The remaining budget caps this pass's multiplier so the run's total
        // send count never exceeds `max_requests` (QA-1111).
        let budget = max.saturating_sub(*requests);
        let plan = plan_for(check, is_calibration, budget);
        // The scope is checked again on each step's rendered bytes, right
        // before it goes out: a pre-send hook (P0.3) may have changed the
        // path, and the gate must see exactly what is sent (QA-1845).
        let scope = self.scope.clone();
        let gate =
            move |_: usize, t: &crate::net::Target, r: &crate::http::HttpMessage| match &scope {
                Some(s) if !s.get().request_in_scope(t, r) => Err(format!("{t} is not in scope")),
                _ => Ok(()),
            };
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
        let mut refused = false;

        let detect_on = check.detect_on_index();
        let mut run = VariantRun::default();
        for iteration in &report.iterations {
            for sr in &iteration.runs {
                let step = &check.steps()[sr.index];
                let origin_ref = format!("scan:{scan_id}/check:{}/step:{}", check.id(), step.id);
                let session = self.tag_session.then(|| format!("scan:{scan_id}"));
                match &sr.result {
                    Ok(exchange) => {
                        *requests += 1;
                        let txn = self
                            .persist(&insertion.target, exchange, &origin_ref, session, synthetic)
                            .await;
                        run.txns.push(txn);
                        if sr.index == detect_on {
                            run.detect_probes.push(Probe {
                                txn,
                                response: exchange.response.clone(),
                                timing: exchange.timings,
                            });
                        }
                    }
                    // A required capture produced nothing: inconclusive (no
                    // network attempt, so not counted).
                    Err(SendError::Step(StepError::MissingCapture(name))) => {
                        run.inconclusive.get_or_insert_with(|| {
                            format!("required capture `{name}` was not found")
                        });
                    }
                    // The gate refused the rendered request: nothing was
                    // sent for this step (or after it); the run ends below.
                    Err(SendError::Refused(_)) => refused = true,
                    // A transport-level failure for this step: persist a failed
                    // row for the audit trail and count the attempt.
                    Err(err) => {
                        *requests += 1;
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
            return Err(ScanError::OutOfScope {
                origin: insertion.target.to_string(),
            });
        }
        Ok(run)
    }

    /// Builds the `insertion` step's request for a variant.
    fn bake_insertion(
        &self,
        insertion: &InsertionTarget,
        variant: &Variant<'_>,
    ) -> Result<HttpMessage, ScanError> {
        match &insertion.point {
            Some(point) => match variant {
                // The baseline keeps the original value untouched — the
                // strongest reference for `diff`/`anomaly`.
                Variant::Baseline => Ok(insertion.template.clone()),
                Variant::Control(canary) => splice(point, &insertion.template, canary),
                Variant::Test { transformed, .. } => {
                    splice(point, &insertion.template, transformed)
                }
            },
            None => {
                // Template mode: interpolate the payload vars ourselves (the
                // send engine only seeds `target.*`); `{{target.*}}` and
                // captures are left for the engine.
                let (raw, transformed, minted): (&[u8], &[u8], _) = match variant {
                    Variant::Baseline => (b"", b"", None),
                    Variant::Control(canary) => (canary, canary, None),
                    Variant::Test {
                        raw,
                        transformed,
                        oast,
                    } => (raw, transformed, *oast),
                };
                // `{{oast.*}}` in the template itself takes this payload's
                // Oracle payload too.
                let mut vars = minted.map(oast::vars_for).unwrap_or_default();
                vars.set("payload.raw", raw.to_vec());
                vars.set("payload.transformed", transformed.to_vec());
                Ok(HttpMessage::request(
                    vars.interpolate(insertion.template.as_bytes()),
                ))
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
/// (QA-2431): every bound `{{name}}` of the template except one that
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
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0usize;
    for p in crate::send::placeholders(bytes) {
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
        out.extend_from_slice(bytes.get(at..p.span.start).unwrap_or_default());
        out.extend_from_slice(value);
        at = p.span.end;
        if point.is_some_and(|s| p.span.end <= s.start) {
            added += value.len();
            removed += p.span.len();
        }
    }
    if at == 0 {
        return Ok(None);
    }
    out.extend_from_slice(bytes.get(at..).unwrap_or_default());
    let mut filled = insertion.clone();
    filled.template = HttpMessage::request(out);
    if let Some(p) = filled.point.as_mut() {
        // Only placeholders wholly before the point moved it; `removed`
        // counts bytes before `start`, so this cannot underflow.
        let start = p.span.start + added - removed;
        p.span = crate::http::Span::new(start, start + p.span.len());
    }
    Ok(Some(filled))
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
    /// plus the Oracle payload it plants, if any.
    Test {
        raw: &'a [u8],
        transformed: &'a [u8],
        oast: Option<&'a Payload>,
    },
}

/// One payload's run, kept for judging (now, or after the out-of-band wait).
struct Pending {
    raw: Vec<u8>,
    transformed: Vec<u8>,
    probes: Vec<Probe>,
    payload: Option<Payload>,
}

/// One detect-step response kept alive so a borrowing [`Observation`] can be
/// built for evaluation.
struct Probe {
    txn: TransactionId,
    response: HttpMessage,
    timing: crate::net::Timings,
}

impl Probe {
    fn observation(&self) -> Observation<'_> {
        Observation::new(&self.response, self.timing, self.txn)
    }
}

/// What one variant pass yielded.
#[derive(Default)]
struct VariantRun {
    detect_probes: Vec<Probe>,
    txns: Vec<TransactionId>,
    inconclusive: Option<String>,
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
fn plan_for(check: &Check, calibration: bool, budget: usize) -> SendPlan {
    let steps_len = check.steps().len();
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
        let template = HttpMessage::request(raw.as_bytes().to_vec());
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
