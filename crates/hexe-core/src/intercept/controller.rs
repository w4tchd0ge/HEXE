//! [`InterceptController`] (the hook layer) and [`InterceptHandle`] (the
//! commands the UI sends to it).
//!
//! All state lives behind one `std::sync::Mutex` that is never held across
//! an `.await`. Every queue mutation and the event announcing it happen
//! under that lock, so `InterceptQueued` always precedes the matching
//! `InterceptResolved` on the event channel and exactly one party (a
//! command, the timeout, or the drop guard) resolves each item.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::oneshot;

use super::rules::{url, AlwaysInScope, CompiledRules, InterceptRules, RuleError, RuleInput};
use super::{
    update_forward_length, InterceptAction, InterceptConfig, InterceptError, InterceptId,
    InterceptKind, InterceptSummary, LengthUpdate, Pass, PassId, PassRule, RequestKind, ScopeCheck,
    SeenKind,
};
use crate::http::{HttpMessage, MessageKind};
use crate::proxy::{
    BoxFuture, ConnectContext, ConnectDecision, ExchangeContext, ExchangeId, ProxyHooks,
    RequestDecision, ResponseDecision, UpgradeDecision, WsContext, WsDecision, WsIntercepted,
};
use crate::websocket::WsDirection;
use crate::EngineEvent;

/// Exchanges remembered as "request was intercepted" until their response
/// arrives. Requests whose response never comes would otherwise accumulate;
/// past this many the oldest are forgotten.
const MAX_REMEMBERED_EXCHANGES: usize = 4096;

/// Shown when a response the rules hold was too large to hold.
const NOT_HELD: &str = "Large response sent on, not held · see Traffic";

/// Least time between two [`NOT_HELD`] notices, so a flood of large
/// responses gives one.
const NOT_HELD_EVERY: Duration = Duration::from_secs(60);

/// Most kinds of request remembered for [`InterceptHandle::seen_kinds`]; the
/// one not seen for longest makes room.
const MAX_SEEN_KINDS: usize = 200;

/// Most pass rules at a time.
const MAX_PASSES: usize = 100;

/// The user's verdict on a parked item.
#[derive(Debug)]
enum Verdict {
    Forward(HttpMessage),
    Drop,
}

/// One parked item.
struct Pending {
    summary: InterceptSummary,
    message: HttpMessage,
    /// The request a parked response answers, as it was sent.
    request: Option<HttpMessage>,
    reply: oneshot::Sender<Verdict>,
}

/// What is remembered of a parked request until its response arrives.
#[derive(Debug, Clone)]
struct Origin {
    since: SystemTime,
    kind: RequestKind,
}

/// How often and how recently a kind of request was seen.
#[derive(Debug, Clone, Copy)]
struct Seen {
    count: u64,
    /// [`State::tally`] at its last request.
    last: u64,
}

struct State {
    enabled: bool,
    requests: bool,
    responses: bool,
    timeout: Option<Duration>,
    ws_to_server: bool,
    ws_to_client: bool,
    ws_in_scope_only: bool,
    /// [`InterceptConfig::update_content_length`].
    update_content_length: bool,
    rules: Arc<CompiledRules>,
    scope: Arc<dyn ScopeCheck>,
    next_id: u64,
    /// Ordered by id, which is FIFO order.
    queue: BTreeMap<InterceptId, Pending>,
    /// Exchanges whose request was parked and whose response has not been
    /// evaluated yet.
    intercepted: BTreeMap<ExchangeId, Origin>,
    /// Exchanges whose response stops whatever [`State::responses`] says
    /// ([`InterceptHandle::forward_with`]). Cleared when intercept goes off.
    stop_response: BTreeSet<ExchangeId>,
    /// What passes although intercept is on, in the order it was added.
    passes: Vec<Pass>,
    next_pass: u64,
    /// The kinds that stop, when only those do (`None`: new ones too).
    only: Option<BTreeSet<RequestKind>>,
    /// Requests that passed because their kind was not in [`State::only`].
    passed_new: u64,
    /// Requests the rules let pass (static files, by default).
    passed_by_rules: u64,
    /// The kinds of request seen lately.
    seen: HashMap<RequestKind, Seen>,
    /// Requests counted into [`State::seen`].
    tally: u64,
    /// When [`NOT_HELD`] was last said.
    not_held_said: Option<Instant>,
}

impl State {
    /// Counts a request of `kind` among those seen.
    fn note_seen(&mut self, kind: &RequestKind) {
        self.tally += 1;
        let last = self.tally;
        if let Some(seen) = self.seen.get_mut(kind) {
            seen.count += 1;
            seen.last = last;
            return;
        }
        if self.seen.len() >= MAX_SEEN_KINDS {
            let oldest = self.seen.iter().min_by_key(|(_, s)| s.last);
            if let Some(k) = oldest.map(|(k, _)| k.clone()) {
                self.seen.remove(&k);
            }
        }
        self.seen.insert(kind.clone(), Seen { count: 1, last });
    }

    /// True if messages of `kind` stop, as far as the user's choice of
    /// kinds goes.
    fn stops(&self, kind: &RequestKind) -> bool {
        !self.passes.iter().any(|p| p.rule.matches(kind)) && self.chosen(kind)
    }

    /// True unless only chosen kinds stop and this is not one. The choice
    /// is about requests: socket messages have switches of their own
    /// ([`State::ws_to_server`]), and are never among the kinds seen.
    fn chosen(&self, kind: &RequestKind) -> bool {
        kind.ws || self.only.as_ref().is_none_or(|only| only.contains(kind))
    }

    /// [`Self::stops`], counting the message where it passes.
    fn stops_counting(&mut self, kind: &RequestKind) -> bool {
        if let Some(p) = self.passes.iter_mut().find(|p| p.rule.matches(kind)) {
            p.passed += 1;
            return false;
        }
        let stops = self.chosen(kind);
        if !stops {
            self.passed_new += 1;
        }
        stops
    }

    /// True if items of `kind` are intercepted when intercept is on.
    fn switched_on(&self, kind: InterceptKind) -> bool {
        match kind {
            InterceptKind::Request => self.requests,
            InterceptKind::Response => self.responses,
            InterceptKind::WsToServer => self.ws_to_server,
            InterceptKind::WsToClient => self.ws_to_client,
        }
    }
}

/// The queue kind for WebSocket messages going `dir`.
fn ws_kind(dir: WsDirection) -> InterceptKind {
    match dir {
        WsDirection::ToServer => InterceptKind::WsToServer,
        WsDirection::ToClient => InterceptKind::WsToClient,
    }
}

struct Shared {
    state: Mutex<State>,
    events: UnboundedSender<EngineEvent>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        // Nothing under the lock can leave the state half-updated in a way
        // that matters more than serving traffic; recover from poisoning.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn emit(&self, event: EngineEvent) {
        // A closed receiver only means nobody is listening.
        let _ = self.events.send(event);
    }

    /// Removes `id` and replies with `verdict`; call with the lock held.
    fn resolve_locked(
        &self,
        st: &mut State,
        id: InterceptId,
        verdict: impl FnOnce(&Pending) -> (Verdict, InterceptAction),
    ) -> bool {
        let Some(item) = st.queue.remove(&id) else {
            return false;
        };
        let (verdict, action) = verdict(&item);
        if matches!(verdict, Verdict::Drop) {
            st.intercepted.remove(&item.summary.exchange_id);
        }
        // The parked side may have been cancelled a moment ago; its guard
        // then finds the item gone and stays silent.
        let _ = item.reply.send(verdict);
        self.emit(EngineEvent::InterceptResolved { id, action });
        true
    }

    /// Forwards every queued item unmodified; call with the lock held.
    fn release_all_locked(&self, st: &mut State) -> usize {
        let ids: Vec<InterceptId> = st.queue.keys().copied().collect();
        for &id in &ids {
            self.resolve_locked(st, id, |p| {
                (
                    Verdict::Forward(p.message.clone()),
                    InterceptAction::Forwarded,
                )
            });
        }
        ids.len()
    }

    fn set_enabled_locked(&self, st: &mut State, enabled: bool) {
        if st.enabled != enabled {
            st.enabled = enabled;
            self.emit(EngineEvent::InterceptToggled { enabled });
        }
        if !enabled {
            self.release_all_locked(st);
            st.stop_response.clear();
        }
    }

    /// Parks `item` until a verdict, the timeout, or cancellation (then the
    /// returned future is dropped and [`ParkGuard`] cleans up). Returns
    /// `None` if intercept was switched off in the meantime.
    async fn park(
        self: &Arc<Self>,
        item: Item,
        summary: impl FnOnce(InterceptId) -> InterceptSummary,
    ) -> Option<Verdict> {
        let Item {
            kind,
            exchange,
            message,
            request,
            marked,
        } = item;
        let (tx, mut rx) = oneshot::channel();
        let (id, timeout) = {
            let mut st = self.lock();
            let switched_on = marked || st.switched_on(kind);
            // Re-checked under the lock: a concurrent "intercept off" must
            // not leave a late item behind.
            if !st.enabled || !switched_on {
                return None;
            }
            let id = InterceptId(st.next_id);
            st.next_id += 1;
            let summary = summary(id);
            if kind == InterceptKind::Request {
                let origin = Origin {
                    since: summary.since,
                    kind: summary.request_kind.clone(),
                };
                st.intercepted.insert(exchange, origin);
                while st.intercepted.len() > MAX_REMEMBERED_EXCHANGES {
                    st.intercepted.pop_first();
                }
            }
            self.emit(EngineEvent::InterceptQueued {
                id,
                kind,
                summary: Box::new(summary.clone()),
            });
            st.queue.insert(
                id,
                Pending {
                    summary,
                    message: message.clone(),
                    request,
                    reply: tx,
                },
            );
            (id, st.timeout)
        };
        let mut guard = ParkGuard {
            shared: self.clone(),
            id,
            exchange,
            armed: true,
        };
        let received = match timeout {
            None => (&mut rx).await.ok(),
            Some(limit) => match tokio::time::timeout(limit, &mut rx).await {
                Ok(r) => r.ok(),
                Err(_) => {
                    let mut st = self.lock();
                    if st.queue.remove(&id).is_some() {
                        self.emit(EngineEvent::InterceptResolved {
                            id,
                            action: InterceptAction::TimedOut,
                        });
                        Some(Verdict::Forward(message.clone()))
                    } else {
                        // A command resolved it just as the timer fired; it
                        // sent its verdict under the lock we now hold.
                        rx.try_recv().ok()
                    }
                }
            },
        };
        guard.armed = false;
        // The sender is only ever consumed by sending, so `None` cannot
        // happen; forwarding the original is the safe fallback.
        Some(received.unwrap_or(Verdict::Forward(message)))
    }
}

/// What [`Shared::park`] parks.
struct Item {
    kind: InterceptKind,
    exchange: ExchangeId,
    message: HttpMessage,
    /// The request a response answers.
    request: Option<HttpMessage>,
    /// The user asked for this response: it parks although responses do not.
    marked: bool,
}

/// Removes a parked item whose hook future was dropped (client gone or proxy
/// shut down) and reports it.
struct ParkGuard {
    shared: Arc<Shared>,
    id: InterceptId,
    exchange: ExchangeId,
    armed: bool,
}

impl Drop for ParkGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let mut st = self.shared.lock();
        st.intercepted.remove(&self.exchange);
        st.stop_response.remove(&self.exchange);
        if st.queue.remove(&self.id).is_some() {
            self.shared.emit(EngineEvent::InterceptResolved {
                id: self.id,
                action: InterceptAction::ClientGone,
            });
        }
    }
}

fn summarize(
    id: InterceptId,
    kind: InterceptKind,
    ctx: &ExchangeContext,
    request: &HttpMessage,
    message: &HttpMessage,
    origin: Origin,
) -> InterceptSummary {
    InterceptSummary {
        id,
        kind,
        exchange_id: ctx.id,
        client_addr: ctx.client_addr,
        method: request
            .method()
            .map(|m| String::from_utf8_lossy(m).into_owned())
            .unwrap_or_default(),
        url: url(&ctx.target, request),
        host: ctx.target.host.clone(),
        target: ctx.target.clone(),
        status: match kind {
            InterceptKind::Response => message.status_code(),
            _ => None,
        },
        length: message.len(),
        queued_at: SystemTime::now(),
        since: origin.since,
        request_kind: origin.kind,
        rewritten_by: ctx.rewritten_by.clone(),
    }
}

/// Proxy hooks that park matching messages in the intercept queue, layered
/// over an inner hook chain (which runs first).
pub struct InterceptController {
    inner: Arc<dyn ProxyHooks>,
    shared: Arc<Shared>,
}

impl fmt::Debug for InterceptController {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InterceptController")
            .field("queued", &self.shared.lock().queue.len())
            .finish_non_exhaustive()
    }
}

impl InterceptController {
    /// A controller over `inner`, reporting to `events`. Fails if a rule
    /// regex does not compile. The scope defaults to [`AlwaysInScope`].
    pub fn new(
        config: InterceptConfig,
        inner: Arc<dyn ProxyHooks>,
        events: UnboundedSender<EngineEvent>,
    ) -> Result<Self, RuleError> {
        let rules = Arc::new(config.rules.compile()?);
        let state = State {
            enabled: config.enabled,
            requests: config.requests,
            responses: config.responses,
            timeout: config.timeout,
            ws_to_server: config.ws_to_server,
            ws_to_client: config.ws_to_client,
            ws_in_scope_only: config.ws_in_scope_only,
            update_content_length: config.update_content_length,
            rules,
            scope: Arc::new(AlwaysInScope),
            next_id: 1,
            queue: BTreeMap::new(),
            intercepted: BTreeMap::new(),
            stop_response: BTreeSet::new(),
            passes: Vec::new(),
            next_pass: 1,
            only: None,
            passed_new: 0,
            passed_by_rules: 0,
            seen: HashMap::new(),
            tally: 0,
            not_held_said: None,
        };
        Ok(Self {
            inner,
            shared: Arc::new(Shared {
                state: Mutex::new(state),
                events,
            }),
        })
    }

    /// Uses `scope` for [`Condition::InScope`](super::Condition::InScope)
    /// rules.
    pub fn with_scope(self, scope: Arc<dyn ScopeCheck>) -> Self {
        self.shared.lock().scope = scope;
        self
    }

    /// A handle for driving the queue.
    pub fn handle(&self) -> InterceptHandle {
        InterceptHandle {
            shared: self.shared.clone(),
        }
    }

    /// Snapshot of what rule evaluation needs.
    fn snapshot(&self) -> (Arc<CompiledRules>, Arc<dyn ScopeCheck>) {
        let st = self.shared.lock();
        (st.rules.clone(), st.scope.clone())
    }

    /// Whether `response` is one to hold: when its exchange began and the
    /// kind it belongs to, and whether the user asked for this one
    /// ([`InterceptHandle::forward_with`]). Forgets the exchange: ask once.
    fn holds_response(
        &self,
        ctx: &ExchangeContext,
        request: &HttpMessage,
        response: &HttpMessage,
    ) -> Option<(Origin, bool)> {
        let (origin, marked, on) = {
            let mut st = self.shared.lock();
            (
                st.intercepted.remove(&ctx.id),
                st.stop_response.remove(&ctx.id) && st.enabled,
                st.enabled && st.switched_on(InterceptKind::Response),
            )
        };
        if !marked && !on {
            return None;
        }
        let request_intercepted = origin.is_some();
        let origin = origin.unwrap_or_else(|| Origin {
            since: SystemTime::now(),
            kind: RequestKind::of(&ctx.target, request),
        });
        // The user asked for this one: no rule lets it pass.
        if !marked {
            let (rules, scope) = self.snapshot();
            let input = RuleInput {
                target: &ctx.target,
                request,
                response: Some(response),
                request_intercepted,
                scope: &scope,
            };
            if !rules.intercept_response(&input) || !self.shared.lock().stops(&origin.kind) {
                return None;
            }
        }
        Some((origin, marked))
    }

    /// True if this controller parks WebSocket messages going `dir` on the
    /// connection `ctx` right now.
    fn ws_parks(&self, ctx: &WsContext, dir: WsDirection) -> bool {
        let (on, in_scope_only, scope) = {
            let st = self.shared.lock();
            (
                st.enabled && st.switched_on(ws_kind(dir)),
                st.ws_in_scope_only,
                st.scope.clone(),
            )
        };
        on && (!in_scope_only || scope.in_scope(&ctx.exchange.target, &ctx.request))
    }
}

impl ProxyHooks for InterceptController {
    fn on_request<'a>(
        &'a self,
        ctx: &'a ExchangeContext,
        request: HttpMessage,
    ) -> BoxFuture<'a, RequestDecision> {
        Box::pin(async move {
            let request = match self.inner.on_request(ctx, request).await {
                RequestDecision::Forward(m) => m,
                other => return other,
            };
            let (rules, scope) = self.snapshot();
            // The rules may search a path or ask the scope: not under the
            // lock.
            let wanted = rules.intercept_request(&RuleInput {
                target: &ctx.target,
                request: &request,
                response: None,
                request_intercepted: false,
                scope: &scope,
            });
            let kind = RequestKind::of(&ctx.target, &request);
            let stops = {
                let mut st = self.shared.lock();
                // Counted with intercept off too: the choice of what should
                // stop is made from what was seen before.
                if wanted {
                    st.note_seen(&kind);
                } else {
                    st.passed_by_rules += 1;
                }
                wanted
                    && st.enabled
                    && st.switched_on(InterceptKind::Request)
                    && st.stops_counting(&kind)
            };
            if !stops {
                return RequestDecision::Forward(request);
            }
            let item = Item {
                kind: InterceptKind::Request,
                exchange: ctx.id,
                message: request.clone(),
                request: None,
                marked: false,
            };
            let origin = Origin {
                since: SystemTime::now(),
                kind,
            };
            let row = |id| summarize(id, InterceptKind::Request, ctx, &request, &request, origin);
            let parked = self.shared.park(item, row).await;
            match parked {
                None => RequestDecision::Forward(request),
                Some(Verdict::Forward(m)) => RequestDecision::Forward(m),
                Some(Verdict::Drop) => RequestDecision::Drop,
            }
        })
    }

    fn on_response<'a>(
        &'a self,
        ctx: &'a ExchangeContext,
        request: &'a HttpMessage,
        response: HttpMessage,
    ) -> BoxFuture<'a, ResponseDecision> {
        Box::pin(async move {
            let response = match self.inner.on_response(ctx, request, response).await {
                ResponseDecision::Forward(m) => m,
                other => return other,
            };
            let Some((origin, marked)) = self.holds_response(ctx, request, &response) else {
                return ResponseDecision::Forward(response);
            };
            let item = Item {
                kind: InterceptKind::Response,
                exchange: ctx.id,
                message: response.clone(),
                request: Some(request.clone()),
                marked,
            };
            let row = |id| summarize(id, InterceptKind::Response, ctx, request, &response, origin);
            let parked = self.shared.park(item, row).await;
            match parked {
                None => ResponseDecision::Forward(response),
                Some(Verdict::Forward(m)) => ResponseDecision::Forward(m),
                Some(Verdict::Drop) => ResponseDecision::Drop,
            }
        })
    }

    fn on_response_streamed(
        &self,
        ctx: &ExchangeContext,
        request: &HttpMessage,
        response: &HttpMessage,
    ) {
        self.inner.on_response_streamed(ctx, request, response);
        let Some((_, marked)) = self.holds_response(ctx, request, response) else {
            return;
        };
        let now = Instant::now();
        let mut st = self.shared.lock();
        // One the user asked for is said each time.
        if !marked
            && st
                .not_held_said
                .is_some_and(|at| now.saturating_duration_since(at) < NOT_HELD_EVERY)
        {
            return;
        }
        st.not_held_said = Some(now);
        self.shared.emit(EngineEvent::Notice(NOT_HELD.to_owned()));
    }

    fn on_connect(&self, ctx: &ConnectContext) -> ConnectDecision {
        self.inner.on_connect(ctx)
    }

    fn on_upgrade(
        &self,
        ctx: &ExchangeContext,
        request: &HttpMessage,
        response: &HttpMessage,
    ) -> UpgradeDecision {
        self.inner.on_upgrade(ctx, request, response)
    }

    fn ws_strip_deflate(&self, ctx: &ExchangeContext, request: &HttpMessage) -> bool {
        if self.inner.ws_strip_deflate(ctx, request) {
            return true;
        }
        // Not tied to the master switch: intercept is often turned on
        // after the page (and its socket) loaded.
        let (wanted, in_scope_only, scope) = {
            let st = self.shared.lock();
            (
                st.ws_to_server || st.ws_to_client,
                st.ws_in_scope_only,
                st.scope.clone(),
            )
        };
        wanted && (!in_scope_only || scope.in_scope(&ctx.target, request))
    }

    fn ws_intercepts(&self, ctx: &WsContext, direction: WsDirection) -> bool {
        self.inner.ws_intercepts(ctx, direction) || self.ws_parks(ctx, direction)
    }

    fn on_ws_message<'a>(
        &'a self,
        ctx: &'a WsContext,
        message: WsIntercepted,
    ) -> BoxFuture<'a, WsDecision> {
        Box::pin(async move {
            let dir = message.direction;
            let mut payload = message.payload.clone();
            let mut edited = false;
            if self.inner.ws_intercepts(ctx, dir) {
                match self.inner.on_ws_message(ctx, message.clone()).await {
                    WsDecision::Forward => {}
                    WsDecision::Edit(p) => {
                        payload = p;
                        edited = true;
                    }
                    WsDecision::Drop => return WsDecision::Drop,
                }
            }
            let unchanged = |edited: bool, p: bytes::Bytes| {
                if edited {
                    WsDecision::Edit(p)
                } else {
                    WsDecision::Forward
                }
            };
            if !self.ws_parks(ctx, dir) {
                return unchanged(edited, payload);
            }
            let kind = ws_kind(dir);
            let request_kind = RequestKind::of_socket(&ctx.exchange.target, &ctx.request);
            if !self.shared.lock().stops_counting(&request_kind) {
                return unchanged(edited, payload);
            }
            let now = SystemTime::now();
            let shown = HttpMessage::new(MessageKind::Request, payload.clone());
            let opcode = message.opcode.name();
            let length = payload.len();
            let summary = |id| InterceptSummary {
                id,
                kind,
                exchange_id: ctx.exchange.id,
                client_addr: ctx.exchange.client_addr,
                method: opcode,
                url: ctx.url.clone(),
                host: ctx.exchange.target.host.clone(),
                target: ctx.exchange.target.clone(),
                status: None,
                length,
                queued_at: now,
                since: now,
                request_kind,
                rewritten_by: Vec::new(),
            };
            let item = Item {
                kind,
                exchange: ctx.exchange.id,
                message: shown,
                request: None,
                marked: false,
            };
            match self.shared.park(item, summary).await {
                None => unchanged(edited, payload),
                Some(Verdict::Forward(m)) if m.as_bytes() == &payload[..] => {
                    unchanged(edited, payload)
                }
                Some(Verdict::Forward(m)) => WsDecision::Edit(m.raw().clone()),
                Some(Verdict::Drop) => WsDecision::Drop,
            }
        })
    }
}

/// Cloneable command handle for the intercept queue. Every method is
/// synchronous and quick (a short lock, no I/O), so the UI thread may call
/// it directly.
#[derive(Clone)]
pub struct InterceptHandle {
    shared: Arc<Shared>,
}

impl fmt::Debug for InterceptHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InterceptHandle").finish_non_exhaustive()
    }
}

impl InterceptHandle {
    /// True if intercept is on.
    pub fn is_enabled(&self) -> bool {
        self.shared.lock().enabled
    }

    /// Turns intercept on or off. Turning it off forwards every pending item
    /// unmodified. Emits `InterceptToggled` if the state changed.
    pub fn set_enabled(&self, enabled: bool) {
        let mut st = self.shared.lock();
        self.shared.set_enabled_locked(&mut st, enabled);
    }

    /// Flips intercept on/off and returns the new state.
    pub fn toggle(&self) -> bool {
        let mut st = self.shared.lock();
        let enabled = !st.enabled;
        self.shared.set_enabled_locked(&mut st, enabled);
        enabled
    }

    /// Whether requests are intercepted (when intercept is on).
    pub fn intercepts_requests(&self) -> bool {
        self.shared.lock().requests
    }

    /// Enables or disables request interception. Pending items stay queued.
    pub fn set_intercept_requests(&self, on: bool) {
        self.shared.lock().requests = on;
    }

    /// Whether responses are intercepted (when intercept is on).
    pub fn intercepts_responses(&self) -> bool {
        self.shared.lock().responses
    }

    /// Enables or disables response interception. Pending items stay queued.
    pub fn set_intercept_responses(&self, on: bool) {
        self.shared.lock().responses = on;
    }

    /// Whether WebSocket messages going `dir` are intercepted (when
    /// intercept is on).
    pub fn intercepts_ws(&self, dir: WsDirection) -> bool {
        self.shared.lock().switched_on(ws_kind(dir))
    }

    /// Enables or disables WebSocket interception for `dir`. Takes effect
    /// for the next message; handshakes from now on lose their compression
    /// offer while either direction is on.
    pub fn set_intercept_ws(&self, dir: WsDirection, on: bool) {
        let mut st = self.shared.lock();
        match dir {
            WsDirection::ToServer => st.ws_to_server = on,
            WsDirection::ToClient => st.ws_to_client = on,
        }
    }

    /// Whether only in-scope WebSocket connections are intercepted.
    pub fn ws_in_scope_only(&self) -> bool {
        self.shared.lock().ws_in_scope_only
    }

    /// Sets [`Self::ws_in_scope_only`].
    pub fn set_ws_in_scope_only(&self, on: bool) {
        self.shared.lock().ws_in_scope_only = on;
    }

    /// The current rules.
    pub fn rules(&self) -> InterceptRules {
        self.shared.lock().rules.source().clone()
    }

    /// Replaces the rules (for messages arriving from now on). On error the
    /// old rules stay in force.
    pub fn set_rules(&self, rules: InterceptRules) -> Result<(), RuleError> {
        let compiled = Arc::new(rules.compile()?);
        self.shared.lock().rules = compiled;
        Ok(())
    }

    /// Replaces the scope used by in-scope rules.
    pub fn set_scope(&self, scope: Arc<dyn ScopeCheck>) {
        self.shared.lock().scope = scope;
    }

    /// The auto-forward timeout for newly parked items.
    pub fn timeout(&self) -> Option<Duration> {
        self.shared.lock().timeout
    }

    /// Sets the auto-forward timeout for items parked from now on.
    pub fn set_timeout(&self, timeout: Option<Duration>) {
        self.shared.lock().timeout = timeout;
    }

    /// Whether an edited message's `Content-Length` is updated on forward.
    pub fn updates_content_length(&self) -> bool {
        self.shared.lock().update_content_length
    }

    /// Turns the `Content-Length` update on forward on or off.
    pub fn set_update_content_length(&self, on: bool) {
        self.shared.lock().update_content_length = on;
    }

    /// Forwards item `id`: unmodified, or as the bytes of `edited` (with
    /// its `Content-Length` updated when that is on, see
    /// [`forward_reporting`](Self::forward_reporting)).
    pub fn forward(
        &self,
        id: InterceptId,
        edited: Option<HttpMessage>,
    ) -> Result<(), InterceptError> {
        self.forward_reporting(id, edited).map(|_| ())
    }

    /// Forwards item `id` like [`forward`](Self::forward) and says how its
    /// `Content-Length` was updated, if it was. Only an edit that differs
    /// from the parked bytes is ever changed (an unedited forward is
    /// byte-identical); the rules are [`update_forward_length`].
    pub fn forward_reporting(
        &self,
        id: InterceptId,
        edited: Option<HttpMessage>,
    ) -> Result<Option<LengthUpdate>, InterceptError> {
        self.forward_with(id, edited, false)
    }

    /// Forwards item `id` like [`forward_reporting`](Self::forward_reporting)
    /// and, with `stop_response` on a request, parks the response to it when
    /// it arrives, whatever the response switch and the rules say. Turning
    /// intercept off takes that back. A response too large to buffer is
    /// streamed to the client and never stops.
    pub fn forward_with(
        &self,
        id: InterceptId,
        edited: Option<HttpMessage>,
        stop_response: bool,
    ) -> Result<Option<LengthUpdate>, InterceptError> {
        let mut st = self.shared.lock();
        let exchange = st
            .queue
            .get(&id)
            .filter(|p| p.summary.kind == InterceptKind::Request)
            .map(|p| p.summary.exchange_id);
        // An empty WebSocket message is valid; an empty HTTP message is not.
        let ws = st.queue.get(&id).is_some_and(|p| p.summary.kind.is_ws());
        if !ws && edited.as_ref().is_some_and(HttpMessage::is_empty) {
            return Err(InterceptError::EmptyEdit(id));
        }
        // Before the request leaves: its response may be quick. An item in
        // the queue is always resolved below.
        if let Some(exchange) = exchange.filter(|_| stop_response) {
            st.stop_response.insert(exchange);
            while st.stop_response.len() > MAX_REMEMBERED_EXCHANGES {
                st.stop_response.pop_first();
            }
        }
        let fix_length = st.update_content_length && !ws;
        let mut update = None;
        let resolved = self.shared.resolve_locked(&mut st, id, |p| match edited {
            Some(e) if e.as_bytes() != p.message.as_bytes() => {
                // Re-tag so a response edited as text is parsed as one.
                let kind = match p.summary.kind {
                    InterceptKind::Response => MessageKind::Response,
                    _ => MessageKind::Request,
                };
                let msg = if e.kind() == kind {
                    e
                } else {
                    HttpMessage::new(kind, e.into_bytes())
                };
                let msg = if fix_length {
                    match update_forward_length(msg.clone(), &p.summary.method) {
                        Ok((fixed, u)) => {
                            update = u;
                            fixed
                        }
                        Err(err) => {
                            tracing::warn!(error = %err, "Content-Length not updated on forward");
                            msg
                        }
                    }
                } else {
                    msg
                };
                (Verdict::Forward(msg), InterceptAction::ForwardedEdited)
            }
            _ => (
                Verdict::Forward(p.message.clone()),
                InterceptAction::Forwarded,
            ),
        });
        if resolved {
            Ok(update)
        } else {
            Err(InterceptError::NotQueued(id))
        }
    }

    /// Drops item `id`: nothing is forwarded and the client connection is
    /// closed.
    pub fn drop(&self, id: InterceptId) -> Result<(), InterceptError> {
        let mut st = self.shared.lock();
        if self
            .shared
            .resolve_locked(&mut st, id, |_| (Verdict::Drop, InterceptAction::Dropped))
        {
            Ok(())
        } else {
            Err(InterceptError::NotQueued(id))
        }
    }

    /// The request that the parked response `id` answers, as it was sent.
    pub fn request_of(&self, id: InterceptId) -> Option<HttpMessage> {
        self.shared.lock().queue.get(&id)?.request.clone()
    }

    /// Lets what `rule` matches pass from now on, until
    /// [`remove_pass`](Self::remove_pass) or the end of the session. What is
    /// queued stays queued. A rule that stands already keeps its id.
    pub fn add_pass(&self, rule: PassRule) -> Result<PassId, InterceptError> {
        let mut st = self.shared.lock();
        if let Some(p) = st.passes.iter().find(|p| p.rule == rule) {
            return Ok(p.id);
        }
        if st.passes.len() >= MAX_PASSES {
            return Err(InterceptError::TooManyPasses(MAX_PASSES));
        }
        let id = PassId(st.next_pass);
        st.next_pass += 1;
        st.passes.push(Pass {
            id,
            rule,
            passed: 0,
        });
        Ok(id)
    }

    /// Takes a pass rule back. False if it was gone.
    pub fn remove_pass(&self, id: PassId) -> bool {
        let mut st = self.shared.lock();
        let before = st.passes.len();
        st.passes.retain(|p| p.id != id);
        st.passes.len() != before
    }

    /// The pass rules in force, oldest first.
    pub fn passes(&self) -> Vec<Pass> {
        self.shared.lock().passes.clone()
    }

    /// The kinds of request seen lately, the most recent first (bounded).
    /// Requests the rules let pass are not among them.
    pub fn seen_kinds(&self) -> Vec<SeenKind> {
        let st = self.shared.lock();
        let mut seen: Vec<(&RequestKind, &Seen)> = st.seen.iter().collect();
        seen.sort_by_key(|(_, s)| std::cmp::Reverse(s.last));
        seen.into_iter()
            .map(|(kind, s)| SeenKind {
                kind: kind.clone(),
                count: s.count,
                stops: st.stops(kind),
            })
            .collect()
    }

    /// Makes requests of `kind` stop although new kinds pass
    /// ([`set_stops_new`](Self::set_stops_new)). Pass rules stay in force.
    pub fn stop_kind(&self, kind: RequestKind) {
        if let Some(only) = self.shared.lock().only.as_mut() {
            if only.len() < 2 * MAX_SEEN_KINDS {
                only.insert(kind);
            }
        }
    }

    /// Whether kinds nobody chose yet stop (the default).
    pub fn stops_new(&self) -> bool {
        self.shared.lock().only.is_none()
    }

    /// With `false`, only the kinds of request seen so far keep stopping
    /// (those of what is queued among them), and every other one passes;
    /// `true` makes everything stop again that no rule lets pass. Messages
    /// of a WebSocket are not affected: they have their own switch.
    pub fn set_stops_new(&self, on: bool) {
        let mut st = self.shared.lock();
        if on {
            st.only = None;
        } else if st.only.is_none() {
            // A flood of kinds may have pushed one that waits out of `seen`.
            let queued = st.queue.values().map(|p| &p.summary.request_kind);
            let only = st.seen.keys().chain(queued).filter(|k| !k.ws);
            let only = only.cloned().collect();
            st.only = Some(only);
        }
    }

    /// Requests that passed because their kind was new
    /// ([`set_stops_new`](Self::set_stops_new)).
    pub fn passed_new(&self) -> u64 {
        self.shared.lock().passed_new
    }

    /// Requests the rules let pass so far; with the default rules, static
    /// files.
    pub fn passed_by_rules(&self) -> u64 {
        self.shared.lock().passed_by_rules
    }

    /// Whether requests for static files pass.
    pub fn static_files_pass(&self) -> bool {
        self.shared.lock().rules.source().static_files_pass()
    }

    /// Lets requests for static files pass, or makes them stop.
    pub fn set_static_files_pass(&self, pass: bool) -> Result<(), RuleError> {
        self.set_rules(self.rules().with_static_files_passing(pass))
    }

    /// Forwards everything queued unmodified and turns intercept off
    /// ("Forward all"). Returns how many items were released.
    pub fn forward_all(&self) -> usize {
        let mut st = self.shared.lock();
        let n = self.shared.release_all_locked(&mut st);
        self.shared.set_enabled_locked(&mut st, false);
        n
    }

    /// Summaries of every queued item, oldest first.
    pub fn pending(&self) -> Vec<InterceptSummary> {
        self.shared
            .lock()
            .queue
            .values()
            .map(|p| p.summary.clone())
            .collect()
    }

    /// The parked message for `id`, if still queued.
    pub fn get(&self, id: InterceptId) -> Option<HttpMessage> {
        self.shared.lock().queue.get(&id).map(|p| p.message.clone())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::net::{Protocol, Scheme, Target};
    use crate::proxy::PassThrough;
    use tokio::sync::mpsc;

    fn ctx(id: u64) -> ExchangeContext {
        ExchangeContext {
            id: ExchangeId(id),
            client_addr: "127.0.0.1:5555".parse().unwrap(),
            target: Target::new(Scheme::Http, "example.com", 80),
            client_protocol: Protocol::Http1,
            client_tls: false,
            rewritten_by: Vec::new(),
        }
    }

    fn get(path: &str) -> HttpMessage {
        HttpMessage::request(
            format!("GET {path} HTTP/1.1\r\nHost: example.com\r\n\r\n").into_bytes(),
        )
    }

    fn controller(
        config: InterceptConfig,
    ) -> (
        Arc<InterceptController>,
        InterceptHandle,
        mpsc::UnboundedReceiver<EngineEvent>,
    ) {
        let (tx, rx) = mpsc::unbounded_channel();
        let c = InterceptController::new(config, Arc::new(PassThrough), tx).unwrap();
        let h = c.handle();
        (Arc::new(c), h, rx)
    }

    fn on() -> InterceptConfig {
        InterceptConfig {
            enabled: true,
            ..InterceptConfig::default()
        }
    }

    async fn wait_queued(h: &InterceptHandle, n: usize) -> Vec<InterceptSummary> {
        for _ in 0..crate::test_clock::polls(2) {
            let p = h.pending();
            if p.len() >= n {
                return p;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        panic!("queue never reached {n}");
    }

    #[tokio::test]
    async fn off_by_default_passes_through() {
        let (c, h, mut rx) = controller(InterceptConfig::default());
        let d = c.on_request(&ctx(1), get("/")).await;
        assert_eq!(d, RequestDecision::Forward(get("/")));
        assert!(h.pending().is_empty());
        assert!(rx.try_recv().is_err());
    }

    #[tokio::test]
    async fn queued_then_forwarded_edited_with_events_in_order() {
        let (c, h, mut rx) = controller(on());
        let task = tokio::spawn({
            let c = c.clone();
            async move { c.on_request(&ctx(7), get("/a?b")).await }
        });
        let p = wait_queued(&h, 1).await;
        assert_eq!(p[0].url, "http://example.com/a?b");
        assert_eq!(p[0].target, ctx(7).target);
        assert_eq!(
            (p[0].kind, p[0].exchange_id),
            (InterceptKind::Request, ExchangeId(7))
        );
        assert_eq!(h.get(p[0].id), Some(get("/a?b")));
        // Edited as a "detect"-kind message still forwards as a request.
        let edited = HttpMessage::detect(b"GET /edited HTTP/1.1\r\n\r\n".to_vec());
        h.forward(p[0].id, Some(edited)).unwrap();
        let d = task.await.unwrap();
        let RequestDecision::Forward(m) = d else {
            panic!("{d:?}")
        };
        assert_eq!(m.as_bytes(), b"GET /edited HTTP/1.1\r\n\r\n");
        assert_eq!(m.kind(), MessageKind::Request);
        assert!(
            matches!(rx.try_recv(), Ok(EngineEvent::InterceptQueued { id, .. }) if id == p[0].id)
        );
        assert!(matches!(
            rx.try_recv(),
            Ok(EngineEvent::InterceptResolved {
                action: InterceptAction::ForwardedEdited,
                ..
            })
        ));
        assert_eq!(
            h.forward(p[0].id, None),
            Err(InterceptError::NotQueued(p[0].id))
        );
        assert_eq!(h.drop(p[0].id), Err(InterceptError::NotQueued(p[0].id)));
    }

    #[tokio::test]
    async fn unchanged_edit_counts_as_plain_forward_and_empty_edit_is_refused() {
        let (c, h, mut rx) = controller(on());
        let task = tokio::spawn({
            let c = c.clone();
            async move { c.on_request(&ctx(1), get("/")).await }
        });
        let id = wait_queued(&h, 1).await[0].id;
        assert_eq!(
            h.forward(id, Some(HttpMessage::request(Vec::new()))),
            Err(InterceptError::EmptyEdit(id))
        );
        h.forward(id, Some(get("/"))).unwrap();
        assert_eq!(task.await.unwrap(), RequestDecision::Forward(get("/")));
        let _queued = rx.try_recv();
        assert!(matches!(
            rx.try_recv(),
            Ok(EngineEvent::InterceptResolved {
                action: InterceptAction::Forwarded,
                ..
            })
        ));
    }

    #[tokio::test]
    async fn dropped_future_reports_client_gone() {
        let (c, h, mut rx) = controller(on());
        let task = tokio::spawn({
            let c = c.clone();
            async move { c.on_request(&ctx(1), get("/")).await }
        });
        let id = wait_queued(&h, 1).await[0].id;
        task.abort();
        let _ = task.await;
        assert!(h.pending().is_empty());
        let _queued = rx.try_recv();
        assert_eq!(
            rx.try_recv().ok(),
            Some(EngineEvent::InterceptResolved {
                id,
                action: InterceptAction::ClientGone
            })
        );
    }

    #[tokio::test]
    async fn timeout_forwards_the_original() {
        let (c, h, mut rx) = controller(InterceptConfig {
            timeout: Some(Duration::from_millis(30)),
            ..on()
        });
        let d = c.on_request(&ctx(1), get("/")).await;
        assert_eq!(d, RequestDecision::Forward(get("/")));
        assert!(h.pending().is_empty());
        let _queued = rx.try_recv();
        assert!(matches!(
            rx.try_recv(),
            Ok(EngineEvent::InterceptResolved {
                action: InterceptAction::TimedOut,
                ..
            })
        ));
    }

    #[tokio::test]
    async fn responses_follow_intercepted_requests() {
        let (c, h, _rx) = controller(InterceptConfig {
            responses: true,
            ..on()
        });
        let resp = HttpMessage::response(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec());
        // Static asset: request not intercepted, so neither is the response.
        let req = get("/x.png");
        let d = c.on_response(&ctx(1), &req, resp.clone()).await;
        assert_eq!(d, ResponseDecision::Forward(resp.clone()));

        let req = get("/page");
        let task = tokio::spawn({
            let (c, req) = (c.clone(), req.clone());
            async move { c.on_request(&ctx(2), req).await }
        });
        let id = wait_queued(&h, 1).await[0].id;
        h.forward(id, None).unwrap();
        task.await.unwrap();
        let task = tokio::spawn({
            let (c, resp) = (c.clone(), resp.clone());
            async move { c.on_response(&ctx(2), &req, resp).await }
        });
        let p = wait_queued(&h, 1).await;
        assert_eq!(
            (p[0].kind, p[0].status),
            (InterceptKind::Response, Some(200))
        );
        h.drop(p[0].id).unwrap();
        assert_eq!(task.await.unwrap(), ResponseDecision::Drop);
        assert!(h.shared.lock().intercepted.is_empty());
    }

    /// PROXY-1: a response the rules would have held, streamed past them, is
    /// said; a flood of them once. Nothing is said when it would not have
    /// been held.
    #[test]
    fn a_response_streamed_past_intercept_is_said_once() {
        let resp = HttpMessage::response(b"HTTP/1.1 200 OK\r\n\r\nxx".to_vec());
        let req = get("/big");
        let holds_all = || InterceptConfig {
            responses: true,
            rules: InterceptRules::match_all(),
            ..on()
        };
        let notices = |config: InterceptConfig, flood: u64| {
            let (c, _h, mut rx) = controller(config);
            for id in 0..flood {
                c.on_response_streamed(&ctx(id), &req, &resp);
            }
            let mut said = 0;
            while let Ok(e) = rx.try_recv() {
                assert!(matches!(&e, EngineEvent::Notice(t) if t == NOT_HELD));
                said += 1;
            }
            said
        };
        assert_eq!(notices(holds_all(), 200), 1);
        let off = InterceptConfig {
            enabled: false,
            ..holds_all()
        };
        assert_eq!(notices(off, 3), 0);
        let requests_only = InterceptConfig {
            responses: false,
            ..holds_all()
        };
        assert_eq!(notices(requests_only, 3), 0);
        // The default rule: only when the request was held, and it was not.
        let by_request = InterceptConfig {
            responses: true,
            ..on()
        };
        assert_eq!(notices(by_request, 3), 0);
    }

    /// The same decision as for a held response: a kind that passes says
    /// nothing, and one whose response the user asked for always does.
    #[test]
    fn a_streamed_response_is_said_by_kind_and_by_mark() {
        let resp = HttpMessage::response(b"HTTP/1.1 200 OK\r\n\r\nxx".to_vec());
        let req = get("/big");
        let (c, h, mut rx) = controller(InterceptConfig {
            responses: true,
            rules: InterceptRules::match_all(),
            ..on()
        });
        let kind = RequestKind::of(&ctx(1).target, &req);
        let pass = h.add_pass(PassRule::Kind(kind));
        assert!(pass.is_ok());
        c.on_response_streamed(&ctx(1), &req, &resp);
        assert!(rx.try_recv().is_err(), "it would have passed");
        for id in [2, 3] {
            h.shared.lock().stop_response.insert(ExchangeId(id));
            c.on_response_streamed(&ctx(id), &req, &resp);
            assert!(matches!(rx.try_recv(), Ok(EngineEvent::Notice(t)) if t == NOT_HELD));
        }
        assert!(h.shared.lock().stop_response.is_empty());
    }

    #[tokio::test]
    async fn toggle_and_forward_all_release_everything() {
        let (c, h, mut rx) = controller(on());
        let mut tasks = Vec::new();
        for i in 0..3 {
            let c = c.clone();
            tasks.push(tokio::spawn(async move {
                c.on_request(&ctx(i), get("/")).await
            }));
        }
        wait_queued(&h, 3).await;
        assert!(!h.toggle());
        for t in tasks {
            assert_eq!(t.await.unwrap(), RequestDecision::Forward(get("/")));
        }
        let events: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert!(events.contains(&EngineEvent::InterceptToggled { enabled: false }));
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(
                    e,
                    EngineEvent::InterceptResolved {
                        action: InterceptAction::Forwarded,
                        ..
                    }
                ))
                .count(),
            3
        );

        h.set_enabled(true);
        let t = tokio::spawn({
            let c = c.clone();
            async move { c.on_request(&ctx(9), get("/")).await }
        });
        wait_queued(&h, 1).await;
        assert_eq!(h.forward_all(), 1);
        assert!(!h.is_enabled());
        t.await.unwrap();
    }

    #[tokio::test]
    async fn bad_rules_keep_the_old_ones() {
        let (_c, h, _rx) = controller(on());
        let bad = InterceptRules {
            request: vec![super::super::InterceptRule::field(
                super::super::Field::Url,
                super::super::MatchOp::Regex,
                "[",
            )],
            response: vec![],
        };
        assert!(h.set_rules(bad).is_err());
        assert_eq!(h.rules(), InterceptRules::default());
        h.set_rules(InterceptRules::match_all()).unwrap();
        assert_eq!(h.rules(), InterceptRules::match_all());
    }

    /// Next `InterceptQueued` id (waits; the event is sent under the lock
    /// before the hook can be resolved).
    async fn next_queued(rx: &mut mpsc::UnboundedReceiver<EngineEvent>) -> InterceptId {
        loop {
            match tokio::time::timeout(Duration::from_secs(5), rx.recv()).await {
                Ok(Some(EngineEvent::InterceptQueued { id, .. })) => return id,
                Ok(Some(_)) => {}
                other => panic!("no InterceptQueued: {other:?}"),
            }
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn racing_forward_drop_and_timeout_resolve_each_item_exactly_once() {
        for round in 0..200u64 {
            let (c, h, mut rx) = controller(InterceptConfig {
                // Some rounds let the timer join the race.
                timeout: (round % 2 == 0).then(|| Duration::from_millis(1 + round % 3)),
                ..on()
            });
            let task = tokio::spawn({
                let c = c.clone();
                async move { c.on_request(&ctx(round), get("/")).await }
            });
            let id = next_queued(&mut rx).await;
            let (h1, h2) = (h.clone(), h.clone());
            let fwd = std::thread::spawn(move || h1.forward(id, None).is_ok());
            let drp = std::thread::spawn(move || h2.drop(id).is_ok());
            let (fwd, drp) = (fwd.join().unwrap(), drp.join().unwrap());
            assert!(!(fwd && drp), "round {round}: both forward and drop won");
            let decision = tokio::time::timeout(Duration::from_secs(5), task)
                .await
                .expect("hook never returned")
                .unwrap();
            let resolved: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok())
                .filter_map(|e| match e {
                    EngineEvent::InterceptResolved { id: rid, action } => {
                        assert_eq!(rid, id);
                        Some(action)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(resolved.len(), 1, "round {round}: {resolved:?}");
            let want = match resolved[0] {
                InterceptAction::Dropped => {
                    assert!(drp);
                    RequestDecision::Drop
                }
                InterceptAction::Forwarded => {
                    assert!(fwd);
                    RequestDecision::Forward(get("/"))
                }
                InterceptAction::TimedOut => {
                    assert!(!fwd && !drp);
                    RequestDecision::Forward(get("/"))
                }
                other => panic!("round {round}: {other:?}"),
            };
            assert_eq!(decision, want, "round {round}");
            assert!(h.pending().is_empty());
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn forward_all_racing_new_arrivals_strands_nothing() {
        let (c, h, mut rx) = controller(on());
        let mut tasks = Vec::new();
        for i in 0..64 {
            let c = c.clone();
            tasks.push(tokio::spawn(async move {
                c.on_request(&ctx(i), get("/")).await
            }));
            if i == 32 {
                h.forward_all();
            }
        }
        // Once off, everything still parked was released and nothing new
        // can park: every hook returns.
        h.forward_all();
        for t in tasks {
            let d = tokio::time::timeout(Duration::from_secs(5), t)
                .await
                .expect("a hook stayed parked after forward-all")
                .unwrap();
            assert_eq!(d, RequestDecision::Forward(get("/")));
        }
        assert!(h.pending().is_empty());
        let mut open = BTreeSet::new();
        while let Ok(e) = rx.try_recv() {
            match e {
                EngineEvent::InterceptQueued { id, .. } => assert!(open.insert(id)),
                EngineEvent::InterceptResolved { id, .. } => {
                    assert!(open.remove(&id), "{id} resolved before queued or twice")
                }
                _ => {}
            }
        }
        assert!(open.is_empty(), "never resolved: {open:?}");
    }

    #[tokio::test]
    async fn remembered_intercepted_requests_are_capped_oldest_first() {
        let (c, h, mut rx) = controller(on());
        let n = MAX_REMEMBERED_EXCHANGES as u64 + 10;
        for i in 0..n {
            let task = tokio::spawn({
                let c = c.clone();
                async move { c.on_request(&ctx(i), get("/")).await }
            });
            let id = next_queued(&mut rx).await;
            h.forward(id, None).unwrap();
            task.await.unwrap();
        }
        let st = h.shared.lock();
        assert_eq!(st.intercepted.len(), MAX_REMEMBERED_EXCHANGES);
        assert!(!st.intercepted.contains_key(&ExchangeId(0)));
        assert!(!st.intercepted.contains_key(&ExchangeId(9)));
        assert!(st.intercepted.contains_key(&ExchangeId(10)));
        assert!(st.intercepted.contains_key(&ExchangeId(n - 1)));
    }
}
