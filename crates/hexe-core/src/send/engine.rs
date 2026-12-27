//! The [`SendEngine`]: runs a [`SendPlan`] of [`Step`]s over
//! [`net::Client`](crate::net::Client).
//!
//! One engine, four modes, consumed twice (Recast binding and scanner
//! sequences). The engine owns no mutable state; it is cheap to clone and every
//! run is driven by its arguments, so it is safe to share.

use std::time::Duration;

use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::http::HttpMessage;
use crate::net::{Client, Connection, Exchange, NetError, SendOptions, Target};
use crate::proxy::WireFacts;

use super::cookies::CookieJar;
use super::plan::{PlanError, SendMode, SendPlan};
use super::race;
use super::step::{Step, StepError, StepSource};
use super::throttle::Pace;
use super::vars::Vars;

/// Why a send plan could not be run.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SendError {
    /// The plan's axes were invalid.
    #[error(transparent)]
    Plan(#[from] PlanError),
    /// A step count did not fit the mode (e.g. `single` with no step).
    #[error("{0}")]
    Mode(String),
    /// A step could not be rendered or its capture failed.
    #[error(transparent)]
    Step(#[from] StepError),
    /// The network layer failed.
    #[error(transparent)]
    Net(NetError),
    /// A per-request timeout elapsed.
    #[error("timed out after {0:?}")]
    Timeout(Duration),
    /// The run was cancelled.
    #[error("cancelled")]
    Cancelled,
    /// The caller's gate refused a step's **rendered** request (after
    /// captures, rewrites and the cookie jar) just before it was sent; the
    /// reason is the gate's. Nothing was sent for that step.
    #[error("{0}")]
    Refused(String),
}

/// A caller's last check on each step's **rendered** request, run right
/// before it is sent: `(step index, target, request)` → allowed, or why not
/// ([`SendError::Refused`]). Recast's group cast re-checks the scope here
/// (QA-1845: a captured value in the path can move a request out of scope).
pub type SendGate<'a> =
    &'a (dyn Fn(usize, &Target, &HttpMessage) -> Result<(), String> + Send + Sync);

/// The gate that lets everything through.
fn open_gate(_: usize, _: &Target, _: &HttpMessage) -> Result<(), String> {
    Ok(())
}

impl SendError {
    /// True for per-request and network-level timeouts.
    pub fn is_timeout(&self) -> bool {
        match self {
            Self::Timeout(_) => true,
            Self::Net(e) => e.is_timeout(),
            _ => false,
        }
    }

    /// What a history row of the failure says about the wire.
    pub fn wire_facts(&self) -> WireFacts {
        let mut facts = WireFacts::default();
        if let Self::Net(e) = self {
            facts.note_failure(e);
        }
        facts
    }
}

impl From<NetError> for SendError {
    fn from(e: NetError) -> Self {
        match e {
            NetError::Cancelled => Self::Cancelled,
            e => Self::Net(e),
        }
    }
}

/// Per-request knobs that apply to every exchange of a plan.
#[derive(Debug, Clone, Default)]
pub struct SendParams {
    /// Bound on one exchange (connect + send + response); `None` leaves only
    /// the client's own connect/read timeouts.
    pub timeout: Option<Duration>,
    /// Overrides the client's response body cap.
    pub max_response_body: Option<usize>,
}

/// One exchange of a plan: which step produced it and the outcome.
#[derive(Debug)]
pub struct StepRun {
    /// The step's index (always 0 for a race copy).
    pub index: usize,
    /// Whether the step was the request under test or a template.
    pub source: StepSource,
    /// The exchange, or why it failed.
    pub result: Result<Exchange, SendError>,
    /// The request before the pre-send hooks (P0.3), when they changed it:
    /// what a redirect hop of this exchange is built from (QA-2448).
    pub unhooked: Option<HttpMessage>,
    /// The `{{name}}`s of the step left as typed because its target is not
    /// in scope (QA-2431; only for a [`Step::user_vars`] step).
    pub withheld: Vec<String>,
    /// Why they were left as typed.
    pub withheld_why: Option<crate::vars::WithheldWhy>,
    /// Why optional captures of this step were not read (the value is there,
    /// the response is too large); the plan went on without them.
    pub unread: Vec<String>,
}

impl StepRun {
    /// The exchange, if the step succeeded.
    pub fn exchange(&self) -> Option<&Exchange> {
        self.result.as_ref().ok()
    }
}

/// One pass of the plan: a sequence's per-step runs, or a race's response-set.
#[derive(Debug, Default)]
pub struct Iteration {
    /// For a sequence, one run per step in order; for a race, one per copy.
    pub runs: Vec<StepRun>,
}

/// The result of running a whole [`SendPlan`] (`repeat` iterations).
#[derive(Debug, Default)]
pub struct SendReport {
    /// One entry per repeat.
    pub iterations: Vec<Iteration>,
}

impl SendReport {
    /// The single exchange of a one-iteration, one-step plan (Recast's single
    /// cast), if it succeeded.
    pub fn sole_exchange(&self) -> Option<&Exchange> {
        let [it] = &self.iterations[..] else {
            return None;
        };
        let [run] = &it.runs[..] else { return None };
        run.exchange()
    }

    /// Why an upstream proxy refused the login of one of the requests.
    pub(crate) fn login_refused(&self) -> Option<String> {
        let mut runs = self.iterations.iter().flat_map(|it| &it.runs);
        runs.find_map(|run| match &run.result {
            Err(SendError::Net(e)) if e.is_login_refused() => Some(e.to_string()),
            _ => None,
        })
    }

    /// Total exchanges attempted across every iteration.
    pub fn attempts(&self) -> usize {
        self.iterations.iter().map(|it| it.runs.len()).sum()
    }
}

/// The variable namespace and cookie jar threaded through one iteration's
/// steps.
struct Context {
    vars: Vars,
    /// One jar per target host (ASCII-lowercased): a mixed-target plan
    /// never hands one host's cookies to another (QA-1841). Ports and
    /// schemes share a host's jar, as cookies do (RFC 6265 §8.5).
    jars: std::collections::BTreeMap<String, CookieJar>,
}

impl Context {
    /// A fresh namespace for `target`: the engine's own names only
    /// (`target.*`, then captures). The user's variables never enter it:
    /// they are filled per step, for the step's own target, and only into a
    /// [`Step::user_vars`] step (QA-2431), so a check never reads one.
    fn new(target: &Target) -> Self {
        Self {
            vars: Vars::for_target(target),
            jars: std::collections::BTreeMap::new(),
        }
    }

    /// The jar of `target`'s host, if there is one yet.
    fn jar(&self, target: &Target) -> Option<&CookieJar> {
        self.jars.get(&target.host.to_ascii_lowercase())
    }

    /// The jar of `target`'s host, created empty on first use.
    fn jar_mut(&mut self, target: &Target) -> &mut CookieJar {
        self.jars
            .entry(target.host.to_ascii_lowercase())
            .or_default()
    }
}

/// Spaces request starts to honour a plan's `rate`, single-threaded.
struct Pacer {
    interval: Option<Duration>,
    next: Option<Instant>,
}

impl Pacer {
    fn new(interval: Option<Duration>) -> Self {
        Self {
            interval,
            next: None,
        }
    }

    /// Waits for the next allowed start; false if cancelled meanwhile.
    async fn tick(&mut self, cancel: &CancellationToken) -> bool {
        let Some(interval) = self.interval else {
            return !cancel.is_cancelled();
        };
        let now = Instant::now();
        if let Some(at) = self.next {
            if at > now {
                tokio::select! {
                    _ = cancel.cancelled() => return false,
                    _ = tokio::time::sleep_until(at) => {}
                }
            }
        }
        let base = self.next.unwrap_or(now).max(now);
        self.next = Some(base.checked_add(interval).unwrap_or(base));
        !cancel.is_cancelled()
    }
}

/// Runs [`SendPlan`]s over a shared [`Client`]. Cheap to clone.
#[derive(Debug, Clone)]
pub struct SendEngine {
    client: Client,
    /// The user's variables (P0.2) with the scope that gates them
    /// (QA-2431): filled into [`Step::user_vars`] steps only. `None`: only
    /// `target.*` and captures.
    vars: Option<crate::vars::UserVars>,
    /// The pre-send hooks (P0.3) and the tool they run as. `None`: no hooks
    /// (the Apprentice's engine, as it gets no variables).
    hooks: Option<(crate::hooks::SharedHooks, crate::history::ToolSource)>,
    /// Run-level send pacing (RT1), ticked before every request start and
    /// shared across every run on this engine (the scanner sets it so a whole
    /// scan paces as one; Recast leaves it `None`). The same [`Pace`] type
    /// Ritual's workers share.
    throttle: Option<std::sync::Arc<Pace>>,
}

impl SendEngine {
    /// An engine sending through `client`.
    pub fn new(client: Client) -> Self {
        Self {
            client,
            vars: None,
            hooks: None,
            throttle: None,
        }
    }

    /// This engine (its variables and hooks) over another `client`.
    #[must_use]
    pub fn with_client(&self, client: Client) -> Self {
        Self {
            client,
            ..self.clone()
        }
    }

    /// Runs the enabled pre-send hooks (P0.3) of `hooks` on every request
    /// this engine sends, as `tool` (what a hook's `tools` filter names):
    /// after `{{name}}` substitution and the cookie jar, before the
    /// `Content-Length` fix and before a [`SendGate`] sees the bytes.
    #[must_use]
    pub fn with_hooks(
        mut self,
        hooks: crate::hooks::SharedHooks,
        tool: crate::history::ToolSource,
    ) -> Self {
        self.hooks = Some((hooks, tool));
        self
    }

    /// Paces every request this engine sends through `pace` (RT1), shared so a
    /// whole scan spaces its probes as one. Ticked before each send and
    /// cancel-aware (an abort interrupts a pending delay). Left unset, the
    /// engine does not pace at all (Recast's casts).
    #[must_use]
    pub fn with_throttle(mut self, pace: std::sync::Arc<Pace>) -> Self {
        self.throttle = Some(pace);
        self
    }

    /// Waits out the run-level [`Throttle`] (RT1) before a send. `false` if the
    /// run was cancelled while it waited; `true` at once when no throttle is
    /// set (the cancel check then rides the per-plan `Pacer`).
    async fn paced(&self, cancel: &CancellationToken) -> bool {
        match &self.throttle {
            Some(pace) => pace.wait(cancel).await,
            None => true,
        }
    }

    /// `request` after the pre-send hooks for `target` (as it was when the
    /// engine has none, or none applies), with the ids of the hooks that
    /// changed it. A skipped hook is reported to the hooks' sink.
    pub fn hooked(&self, target: &Target, request: &HttpMessage) -> (HttpMessage, Vec<String>) {
        let Some((hooks, tool)) = &self.hooks else {
            return (request.clone(), Vec::new());
        };
        let scope = self.vars.as_ref().map(|v| v.scope().get());
        let cx = crate::hooks::HookCx {
            tool,
            target,
            vars: self.vars.as_ref().map(crate::vars::UserVars::store),
            scope: scope.as_deref(),
            streamed: false,
        };
        let out = hooks.pre_send(request, &cx);
        (out.request, out.applied)
    }

    /// `request`, sent to `from`, made fit for a hop to `to`: without the
    /// headers a `host`-filtered pre-send hook set for `from` that it would
    /// not set for `to` ([`HookSet::strip_for_hop`](crate::hooks::HookSet::strip_for_hop),
    /// QA-2444). As it was when the engine has no hooks.
    pub fn unhooked_for_hop(
        &self,
        from: &Target,
        to: &Target,
        request: &HttpMessage,
    ) -> Result<HttpMessage, crate::http::HttpError> {
        match &self.hooks {
            None => Ok(request.clone()),
            Some((hooks, tool)) => hooks
                .get()
                .strip_for_hop(request, tool, &from.host, &to.host),
        }
    }

    /// Fills the user's variables (P0.2) into every [`Step::user_vars`]
    /// step, for that step's own target, under `vars`' scope rule
    /// (QA-2431); a host-filtered pre-send hook reads them too (P0.3).
    #[must_use]
    pub fn with_vars(mut self, vars: crate::vars::UserVars) -> Self {
        self.vars = Some(vars);
        self
    }

    /// The user's variables this engine fills from, if any.
    pub fn vars(&self) -> Option<&crate::vars::UserVars> {
        self.vars.as_ref()
    }

    /// The underlying client.
    pub fn client(&self) -> &Client {
        &self.client
    }

    /// Sends one request and returns the exchange — the shared single-send
    /// that [`SendMode::Single`] runs. The pre-send hooks run first.
    pub async fn single_exchange(
        &self,
        target: &Target,
        request: &HttpMessage,
        params: &SendParams,
        cancel: &CancellationToken,
    ) -> Result<Exchange, SendError> {
        let (request, _) = self.hooked(target, request);
        self.exchange_once(target, &request, params, cancel).await
    }

    /// Sends `request` exactly as given (no hooks): for a caller that ran
    /// [`hooked`](Self::hooked) itself so it can record the bytes sent even
    /// when the send fails (Recast's single cast).
    pub async fn send_as_is(
        &self,
        target: &Target,
        request: &HttpMessage,
        params: &SendParams,
        cancel: &CancellationToken,
    ) -> Result<Exchange, SendError> {
        self.exchange_once(target, request, params, cancel).await
    }

    /// Runs `plan` over `steps` against `target`. Validates the plan and the
    /// step count for the mode first; nothing is sent on a validation error.
    pub async fn execute(
        &self,
        plan: &SendPlan,
        target: &Target,
        steps: &[Step],
        params: &SendParams,
        cancel: &CancellationToken,
    ) -> Result<SendReport, SendError> {
        self.execute_observed(plan, target, steps, params, cancel, &mut |_| {})
            .await
    }

    /// [`execute`](Self::execute), calling `on_run` with every [`StepRun`] as
    /// it lands (a sequence step as soon as its exchange ends; a race's runs
    /// once the race is over), so a caller can show each result before the
    /// plan finishes (Q3: each group member's attempt appears as it lands).
    ///
    /// A step's own [`Step::target`] overrides `target` (the `target.*`
    /// variables follow it). Under [`SendMode::SequenceSharedConn`] the kept
    /// connection is reused only while consecutive steps go to the same
    /// target; a step to another target opens a new connection (and that one
    /// is then kept). Under [`SendMode::ParallelSinglePacket`] the plan races
    /// either `parallel` copies of one step or, when `parallel` equals the
    /// step count, every step once, each on its own connection.
    pub async fn execute_observed(
        &self,
        plan: &SendPlan,
        target: &Target,
        steps: &[Step],
        params: &SendParams,
        cancel: &CancellationToken,
        on_run: &mut (dyn FnMut(&StepRun) + Send),
    ) -> Result<SendReport, SendError> {
        self.execute_gated(plan, target, steps, params, cancel, &open_gate, on_run)
            .await
    }

    /// [`execute_observed`](Self::execute_observed) with a [`SendGate`]:
    /// every step's rendered request passes `gate` immediately before it is
    /// sent. A refusal ends a sequence at that step (it and every later step
    /// unsent); a race renders and gates every request first, so one
    /// refusal sends none.
    #[allow(clippy::too_many_arguments)]
    pub async fn execute_gated(
        &self,
        plan: &SendPlan,
        target: &Target,
        steps: &[Step],
        params: &SendParams,
        cancel: &CancellationToken,
        gate: SendGate<'_>,
        on_run: &mut (dyn FnMut(&StepRun) + Send),
    ) -> Result<SendReport, SendError> {
        plan.validate()?;
        self.check_step_count(plan, steps)?;
        let mut pacer = Pacer::new(plan.min_interval());
        let mut report = SendReport::default();
        for _ in 0..plan.repeat {
            if cancel.is_cancelled() {
                break;
            }
            let iteration = match plan.mode {
                // `single` is a one-step `sequence.multi_conn`.
                SendMode::Single | SendMode::SequenceMultiConn => {
                    let mut seq = Sequence {
                        target,
                        steps,
                        params,
                        cancel,
                        shared: false,
                        gate,
                    };
                    seq.run(self, &mut pacer, on_run).await
                }
                SendMode::SequenceSharedConn => {
                    let mut seq = Sequence {
                        target,
                        steps,
                        params,
                        cancel,
                        shared: true,
                        gate,
                    };
                    seq.run(self, &mut pacer, on_run).await
                }
                SendMode::ParallelSinglePacket => {
                    let it = self
                        .run_parallel(plan, target, steps, params, cancel, gate, &mut pacer)
                        .await;
                    for run in &it.runs {
                        on_run(run);
                    }
                    it
                }
            };
            report.iterations.push(iteration);
            // Each repeat would be one more wrong login at the proxy.
            if report.login_refused().is_some() {
                break;
            }
        }
        Ok(report)
    }

    fn check_step_count(&self, plan: &SendPlan, steps: &[Step]) -> Result<(), SendError> {
        match plan.mode {
            SendMode::Single => (steps.len() == 1)
                .then_some(())
                .ok_or_else(|| SendError::Mode("single mode needs exactly one step".into())),
            // N copies of one step, or every step once (N distinct requests).
            SendMode::ParallelSinglePacket => (steps.len() == 1
                || (!steps.is_empty() && steps.len() == plan.parallel))
                .then_some(())
                .ok_or_else(|| {
                    SendError::Mode(
                        "parallel.single_packet races one step, or exactly `parallel` steps".into(),
                    )
                }),
            _ => (!steps.is_empty())
                .then_some(())
                .ok_or_else(|| SendError::Mode("a sequence needs at least one step".into())),
        }
    }

    /// Fires `plan.parallel` synchronised copies of the single step, or every
    /// step once when the plan names one copy per step (Q3 group race).
    #[allow(clippy::too_many_arguments)]
    async fn run_parallel(
        &self,
        plan: &SendPlan,
        target: &Target,
        steps: &[Step],
        params: &SendParams,
        cancel: &CancellationToken,
        gate: SendGate<'_>,
        pacer: &mut Pacer,
    ) -> Iteration {
        let Some(first) = steps.first() else {
            return Iteration::default();
        };
        if !pacer.tick(cancel).await || !self.paced(cancel).await {
            return Iteration {
                runs: vec![cancelled_run(0, first)],
            };
        }
        // Everything leaves together, so nothing captured can flow: each
        // step renders against a fresh namespace (its own target's
        // `target.*`).
        let distinct = steps.len() > 1;
        let mut jobs: Vec<race::RaceJob> = Vec::with_capacity(plan.parallel);
        let mut sources = Vec::with_capacity(plan.parallel);
        for (index, step) in steps.iter().enumerate() {
            let step_target = step.target.clone().unwrap_or_else(|| target.clone());
            let ctx = Context::new(&step_target);
            let rendered = self.render(step, &step_target, &ctx).and_then(|r| {
                gate(index, &step_target, &r.request).map_err(SendError::Refused)?;
                Ok(r)
            });
            let Rendered {
                request,
                unhooked,
                withheld,
                withheld_why,
            } = match rendered {
                Ok(r) => r,
                Err(e) => {
                    return Iteration {
                        runs: vec![StepRun {
                            index,
                            source: step.source,
                            result: Err(e),
                            unhooked: None,
                            withheld: Vec::new(),
                            withheld_why: None,
                            unread: Vec::new(),
                        }],
                    }
                }
            };
            let copies = if distinct { 1 } else { plan.parallel };
            let timeout = step.timeout.or(params.timeout);
            for _ in 0..copies {
                jobs.push(race::RaceJob {
                    target: step_target.clone(),
                    request: request.clone(),
                    timeout,
                });
                sources.push((
                    if distinct { index } else { 0 },
                    step.source,
                    unhooked.clone(),
                    (withheld.clone(), withheld_why),
                ));
            }
        }
        let results = race::run_race_jobs(&self.client, &jobs, plan.sync, params, cancel).await;
        Iteration {
            runs: results
                .into_iter()
                .zip(sources)
                .map(
                    |(result, (index, source, unhooked, (withheld, withheld_why)))| StepRun {
                        index,
                        source,
                        result,
                        unhooked,
                        withheld,
                        withheld_why,
                        unread: Vec::new(),
                    },
                )
                .collect(),
        }
    }

    /// Renders a step: `{{var}}` interpolation + rewrites, the cookie jar, the
    /// pre-send hooks, then the length fix. With the request before the
    /// hooks when they changed it.
    ///
    /// A [`Step::user_vars`] step reads the user's variables for `target`
    /// (the untargeted ones only when it is in scope, QA-2431) under the
    /// engine's names: `target.*` and captures win over a same-named
    /// variable. Any other step reads the engine's names only.
    ///
    /// The scope decision holds for the bytes sent (QA-2491): when the
    /// rendered request (a filled or captured value in the request line, a
    /// hook's `replace`) is no longer in scope, the step is rendered again
    /// with the target tables only.
    fn render(&self, step: &Step, target: &Target, ctx: &Context) -> Result<Rendered, SendError> {
        let first = self.render_with(step, target, ctx, None)?;
        match self.vars.as_ref().filter(|_| step.user_vars) {
            Some(user) if !user.may_carry(target, &step.request, &first.request) => {
                self.render_with(step, target, ctx, Some(&first.request))
            }
            _ => Ok(first),
        }
    }

    /// [`render`](Self::render), once. `left_scope`: the bytes a first
    /// render made, which are not in scope, so the untargeted variables
    /// stay out of this one.
    fn render_with(
        &self,
        step: &Step,
        target: &Target,
        ctx: &Context,
        left_scope: Option<&HttpMessage>,
    ) -> Result<Rendered, SendError> {
        let user = self.vars.as_ref().filter(|_| step.user_vars);
        let (mut rendered, withheld, withheld_why) = match user {
            Some(user) => {
                let resolved = match left_scope {
                    Some(_) => user.resolve_targeted(target),
                    None => user.resolve(target, &step.request),
                };
                let (withheld, why) = resolved.left_in(step.request.as_bytes());
                let mut vars = resolved.vars;
                vars.extend(&ctx.vars);
                (step.render(&vars)?, withheld, why)
            }
            None => (step.render(&ctx.vars)?, Vec::new(), None),
        };
        let jar = ctx.jar(target).filter(|j| !j.is_empty());
        if let Some(jar) = jar.filter(|_| step.use_cookie_jar) {
            rendered = jar
                .apply(&rendered)
                .map_err(|e| SendError::Step(StepError::Rewrite(e)))?;
        }
        // P0.3: the pre-send hooks see the request as rendered; the length
        // fix and the caller's gate then see what the hooks made of it.
        let (hooked, applied) = self.hooked(target, &rendered);
        let unhooked = (!applied.is_empty()).then(|| std::mem::replace(&mut rendered, hooked));
        if step.fix_content_length {
            // HTTP/2 and HTTP/3 frame the body themselves (QA-197).
            let framed = matches!(
                rendered.version(),
                Some(crate::http::HttpVersion::Http2 | crate::http::HttpVersion::Http3)
            );
            if !framed {
                rendered = rendered
                    .with_updated_content_length()
                    .map_err(|e| SendError::Step(StepError::Rewrite(e)))?;
            }
        }
        Ok(Rendered {
            request: rendered,
            unhooked,
            withheld,
            withheld_why,
        })
    }

    /// One exchange over a fresh connection, with the plan's timeout and cancel.
    async fn exchange_once(
        &self,
        target: &Target,
        request: &HttpMessage,
        params: &SendParams,
        cancel: &CancellationToken,
    ) -> Result<Exchange, SendError> {
        let opts = SendOptions {
            cancel: Some(cancel.clone()),
            max_response_body: params.max_response_body,
        };
        let fut = self.client.send(target, request, &opts);
        self.timed(params.timeout, fut).await
    }

    /// One exchange over the kept-alive connection if there is a usable one
    /// to the same `target` (falling back to a fresh one if it turns out
    /// stale), else a fresh one, which is then kept.
    async fn exchange_shared(
        &self,
        conn: &mut Option<(Target, Connection)>,
        target: &Target,
        request: &HttpMessage,
        params: &SendParams,
        cancel: &CancellationToken,
    ) -> Result<Exchange, SendError> {
        let opts = SendOptions {
            cancel: Some(cancel.clone()),
            max_response_body: params.max_response_body,
        };
        // A step to another target never rides the kept connection.
        if conn.as_ref().is_some_and(|(t, _)| t != target) {
            *conn = None;
        }
        let work = async {
            if let Some((_, c)) = conn
                .as_mut()
                .filter(|(_, c)| c.is_reusable() && c.carries(request))
            {
                match c.send(request, &opts).await {
                    Ok(x) => return Ok(x),
                    // The server closed the idle connection: retry fresh once.
                    Err(NetError::NoResponse | NetError::Io(_)) => {}
                    Err(e) => return Err(e),
                }
            }
            let mut fresh = self.client.connect_for(target, request, false).await?;
            let x = fresh.send(request, &opts).await?;
            *conn = Some((target.clone(), fresh));
            Ok(x)
        };
        let out = self.timed(params.timeout, work).await;
        if out.is_err() || !conn.as_ref().is_some_and(|(_, c)| c.is_reusable()) {
            *conn = None;
        }
        out
    }

    async fn timed(
        &self,
        timeout: Option<Duration>,
        fut: impl std::future::Future<Output = Result<Exchange, NetError>>,
    ) -> Result<Exchange, SendError> {
        match timeout {
            Some(t) => tokio::time::timeout(t, fut)
                .await
                .map_err(|_| SendError::Timeout(t))?
                .map_err(SendError::from),
            None => fut.await.map_err(SendError::from),
        }
    }
}

/// `params` with the step's own timeout, when it has one.
fn step_params(params: &SendParams, step: &Step) -> SendParams {
    SendParams {
        timeout: step.timeout.or(params.timeout),
        ..params.clone()
    }
}

fn cancelled_run(index: usize, step: &Step) -> StepRun {
    StepRun {
        index,
        source: step.source,
        result: Err(SendError::Cancelled),
        unhooked: None,
        withheld: Vec::new(),
        withheld_why: None,
        unread: Vec::new(),
    }
}

/// A step's request as it goes out ([`SendEngine::render`]).
struct Rendered {
    /// The bytes sent.
    request: HttpMessage,
    /// The request before the pre-send hooks, when they changed it.
    unhooked: Option<HttpMessage>,
    /// The `{{name}}`s left as typed because the target is out of scope.
    withheld: Vec<String>,
    /// Why they were left as typed.
    withheld_why: Option<crate::vars::WithheldWhy>,
}

/// One pass over the steps in order, optionally over one shared keep-alive
/// connection per target. Capture → rewrite and the cookie jar flow between
/// steps; a failed step stops the sequence.
struct Sequence<'a> {
    target: &'a Target,
    steps: &'a [Step],
    params: &'a SendParams,
    cancel: &'a CancellationToken,
    shared: bool,
    gate: SendGate<'a>,
}

impl Sequence<'_> {
    async fn run(
        &mut self,
        engine: &SendEngine,
        pacer: &mut Pacer,
        on_run: &mut (dyn FnMut(&StepRun) + Send),
    ) -> Iteration {
        let mut ctx = Context::new(self.target);
        let mut iteration = Iteration::default();
        let mut conn: Option<(Target, Connection)> = None;
        let mut push = |iteration: &mut Iteration, run: StepRun| {
            on_run(&run);
            iteration.runs.push(run);
        };
        for (index, step) in self.steps.iter().enumerate() {
            if !pacer.tick(self.cancel).await || !engine.paced(self.cancel).await {
                push(&mut iteration, cancelled_run(index, step));
                break;
            }
            let step_target = step.target.as_ref().unwrap_or(self.target);
            // Always rebind: a plan-target step after a step with its own
            // target gets the plan's `target.*` back.
            ctx.vars.seed_target(step_target);
            // The gate sees exactly the bytes that would go out (QA-1845).
            let rendered = engine.render(step, step_target, &ctx).and_then(|r| {
                (self.gate)(index, step_target, &r.request).map_err(SendError::Refused)?;
                Ok(r)
            });
            let Rendered {
                request,
                unhooked,
                withheld,
                withheld_why,
            } = match rendered {
                Ok(r) => r,
                Err(e) => {
                    let run = StepRun {
                        index,
                        source: step.source,
                        result: Err(e),
                        unhooked: None,
                        withheld: Vec::new(),
                        withheld_why: None,
                        unread: Vec::new(),
                    };
                    push(&mut iteration, run);
                    break;
                }
            };
            let params = step_params(self.params, step);
            let result = if self.shared {
                engine
                    .exchange_shared(&mut conn, step_target, &request, &params, self.cancel)
                    .await
            } else {
                engine
                    .exchange_once(step_target, &request, &params, self.cancel)
                    .await
            };
            let failed = result.is_err();
            let mut unread = Vec::new();
            if let Ok(exchange) = &result {
                if step.use_cookie_jar {
                    ctx.jar_mut(step_target).absorb(&exchange.response);
                }
                match step.capture_into(&exchange.response, &mut ctx.vars) {
                    Ok(notes) => unread = notes,
                    Err(e) => {
                        let got = StepRun {
                            index,
                            source: step.source,
                            result: Ok(exchange.clone()),
                            unhooked: unhooked.clone(),
                            withheld: withheld.clone(),
                            withheld_why,
                            unread: Vec::new(),
                        };
                        push(&mut iteration, got);
                        let missing = StepRun {
                            index,
                            source: step.source,
                            result: Err(SendError::Step(e)),
                            unhooked: None,
                            withheld: Vec::new(),
                            withheld_why: None,
                            unread: Vec::new(),
                        };
                        push(&mut iteration, missing);
                        break;
                    }
                }
            }
            let run = StepRun {
                index,
                source: step.source,
                result,
                unhooked,
                withheld,
                withheld_why,
                unread,
            };
            push(&mut iteration, run);
            if failed {
                break;
            }
        }
        iteration
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A plan's `rate`, start by start: none leaves before its slot, and a
    /// slot opens at least one interval after the one before. A late wake-up
    /// makes a start late, never early, so both hold on a busy machine. (Not
    /// promised: two *starts* an interval apart. The one after a late start
    /// is on time again.)
    #[tokio::test]
    async fn a_start_waits_for_its_slot_and_slots_are_an_interval_apart() {
        let interval = Duration::from_millis(20);
        let cancel = CancellationToken::new();
        let mut pacer = Pacer::new(Some(interval));
        assert!(pacer.tick(&cancel).await);
        for _ in 0..5 {
            let slot = pacer.next.unwrap();
            assert!(pacer.tick(&cancel).await);
            assert!(Instant::now() >= slot, "left before its slot");
            assert!(pacer.next.unwrap() >= slot + interval, "slots too close");
        }
    }
}
