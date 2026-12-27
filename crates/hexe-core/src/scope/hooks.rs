//! [`ScopeHooks`]: proxy hooks that keep out-of-scope traffic away from the
//! inner hooks (intercept, rules) and optionally out of TLS interception.

use std::collections::HashSet;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use super::SharedScope;
use crate::http::HttpMessage;
use crate::proxy::{
    BoxFuture, ConnectContext, ConnectDecision, ExchangeContext, ExchangeId, ProxyHooks,
    RequestDecision, ResponseDecision, UpgradeDecision, WsContext, WsDecision, WsIntercepted,
};
use crate::websocket::WsDirection;

/// Wraps inner [`ProxyHooks`] with a scope check.
///
/// With `passthrough_out_of_scope` off (the default) everything is delegated
/// unchanged. With it on:
///
/// - `CONNECT`s not [in scope](super::Scope::connect_in_scope) get
///   [`ConnectDecision::Tunnel`]: bytes are relayed untouched, no TLS is
///   intercepted, and the proxy records nothing for them.
/// - Plain-HTTP (or in-tunnel) requests not [in scope](super::Scope::is_in_scope)
///   are forwarded without calling the inner `on_request`/`on_response`
///   (so they are never held for intercept). The proxy still reports them
///   as exchanges; history filters them with
///   [`Scope::exchange_in_scope`](super::Scope::exchange_in_scope).
///
/// The scope is read fresh for every decision, so edits apply immediately;
/// a response always takes the same path as its request (decided once in
/// `on_request`), so a toggle mid-exchange never splits one between the
/// pass-through and the inner hooks. Tunnels already opened stay as they
/// were decided.
///
/// # Composition with intercept (B3)
///
/// `ScopeHooks` goes **outermost**: `ScopeHooks → InterceptController →
/// inner hooks`, with the same [`SharedScope`] handed to the controller via
/// `InterceptController::with_scope` for its "in target scope" rule. That
/// way pass-through traffic never reaches the controller (it can never be
/// parked, even if the intercept rules do not mention scope), and the
/// controller's own in-scope rule still applies when pass-through is off.
/// The reverse order would let the controller park a request before the
/// scope check could wave it through.
pub struct ScopeHooks {
    inner: Arc<dyn ProxyHooks>,
    scope: SharedScope,
    mode: ScopeMode,
    passthrough: AtomicBool,
    /// Exchanges whose request bypassed `inner`: their response does too,
    /// even if the scope or pass-through changed in between (otherwise the
    /// inner hooks see half an exchange and, e.g., intercept leaks state).
    bypassed: Mutex<HashSet<ExchangeId>>,
}

/// Whose listener these hooks guard — the operator's (port 8080) or the
/// Apprentice agent's (port 8081). This is the one place the two listeners
/// differ on an out-of-scope target, and it is decided **in code**, not by any
/// prompt (M11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeMode {
    /// The operator's own proxy. Out-of-scope `CONNECT`s are blind-tunnelled
    /// (intended browsing UX) when pass-through is on; out-of-scope requests
    /// are forwarded (bypassing intercept). Today's behaviour, unchanged.
    Operator,
    /// The Apprentice agent's cage. An out-of-scope `CONNECT` is **refused**
    /// (never dialled or relayed) and an out-of-scope request is **dropped**
    /// before it leaves the box — deterministically, regardless of the
    /// pass-through toggle. The agent is caged by HEXE, not by a prompt.
    AgentCage,
    /// The managed browser's own listener (Q10). A `CONNECT` is **never**
    /// tunnelled, whatever the pass-through toggle says: every TLS
    /// connection is intercepted (in scope or not), so the browser only
    /// ever sees chains HEXE minted and its key pin cannot be satisfied by
    /// a server presenting the CA certificate itself (design note §4.2).
    /// Requests follow the operator's rules; refusing self-traffic and
    /// out-of-scope hosts is the browser policy layered on top
    /// ([`crate::browser::policy`]).
    ManagedBrowser,
}

/// Most in-flight bypassed exchanges remembered. Requests that never get a
/// response (upstream errors) would otherwise pile up; past the cap the set
/// is cleared, and those late responses go to the inner hooks (which apply
/// their own scope rule).
const MAX_BYPASSED: usize = 16_384;

impl ScopeHooks {
    /// Wraps `inner` as the **operator's** listener; pass-through starts off.
    pub fn new(inner: Arc<dyn ProxyHooks>, scope: SharedScope) -> Self {
        Self {
            inner,
            scope,
            mode: ScopeMode::Operator,
            passthrough: AtomicBool::new(false),
            bypassed: Mutex::new(HashSet::new()),
        }
    }

    /// Wraps `inner` as the **Apprentice agent's** listener (M11): out-of-scope
    /// `CONNECT`s are refused and out-of-scope requests dropped, deterministically.
    pub fn agent_cage(inner: Arc<dyn ProxyHooks>, scope: SharedScope) -> Self {
        Self {
            inner,
            scope,
            mode: ScopeMode::AgentCage,
            passthrough: AtomicBool::new(false),
            bypassed: Mutex::new(HashSet::new()),
        }
    }

    /// Wraps `inner` for the **managed browser's** listener (Q10): CONNECTs
    /// are never tunnelled (see [`ScopeMode::ManagedBrowser`]).
    pub fn managed_browser(inner: Arc<dyn ProxyHooks>, scope: SharedScope) -> Self {
        Self {
            inner,
            scope,
            mode: ScopeMode::ManagedBrowser,
            passthrough: AtomicBool::new(false),
            bypassed: Mutex::new(HashSet::new()),
        }
    }

    /// Whose listener this guards.
    pub fn mode(&self) -> ScopeMode {
        self.mode
    }

    /// Builder: sets `passthrough_out_of_scope`.
    pub fn passthrough_out_of_scope(self, on: bool) -> Self {
        self.set_passthrough_out_of_scope(on);
        self
    }

    /// Changes `passthrough_out_of_scope` at runtime (new connections and
    /// requests see it at once).
    pub fn set_passthrough_out_of_scope(&self, on: bool) {
        self.passthrough.store(on, Ordering::Relaxed);
    }

    /// Current `passthrough_out_of_scope`.
    pub fn is_passthrough_out_of_scope(&self) -> bool {
        self.passthrough.load(Ordering::Relaxed)
    }

    /// The scope these hooks consult.
    pub fn scope(&self) -> &SharedScope {
        &self.scope
    }

    /// True if this request should bypass the inner hooks.
    fn bypass(&self, ctx: &ExchangeContext, request: &HttpMessage) -> bool {
        self.is_passthrough_out_of_scope()
            && !self.scope.get().request_in_scope(&ctx.target, request)
    }

    pub(super) fn bypassed(&self) -> std::sync::MutexGuard<'_, HashSet<ExchangeId>> {
        // The set holds plain ids; a panicking holder cannot corrupt it.
        self.bypassed.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl fmt::Debug for ScopeHooks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScopeHooks")
            .field("scope", &self.scope)
            .field(
                "passthrough_out_of_scope",
                &self.is_passthrough_out_of_scope(),
            )
            .finish_non_exhaustive()
    }
}

impl ProxyHooks for ScopeHooks {
    fn on_request<'a>(
        &'a self,
        ctx: &'a ExchangeContext,
        request: HttpMessage,
    ) -> BoxFuture<'a, RequestDecision> {
        // Agent cage: an out-of-scope request is dropped before it leaves the
        // box (no forward, no intercept), independent of the pass-through toggle.
        if self.mode == ScopeMode::AgentCage
            && !self.scope.get().request_in_scope(&ctx.target, &request)
        {
            return Box::pin(async move { RequestDecision::Drop });
        }
        if self.bypass(ctx, &request) {
            let mut set = self.bypassed();
            if set.len() >= MAX_BYPASSED {
                set.clear();
            }
            set.insert(ctx.id);
            return Box::pin(async move { RequestDecision::Forward(request) });
        }
        self.inner.on_request(ctx, request)
    }

    fn on_response<'a>(
        &'a self,
        ctx: &'a ExchangeContext,
        request: &'a HttpMessage,
        response: HttpMessage,
    ) -> BoxFuture<'a, ResponseDecision> {
        // Follow the request's path, decided in `on_request`.
        if self.bypassed().remove(&ctx.id) {
            return Box::pin(async move { ResponseDecision::Forward(response) });
        }
        self.inner.on_response(ctx, request, response)
    }

    fn on_response_streamed(
        &self,
        ctx: &ExchangeContext,
        request: &HttpMessage,
        response: &HttpMessage,
    ) {
        if !self.bypassed().remove(&ctx.id) {
            self.inner.on_response_streamed(ctx, request, response);
        }
    }

    fn on_connect(&self, ctx: &ConnectContext) -> ConnectDecision {
        let in_scope = self.scope.get().connect_in_scope(&ctx.host, ctx.port);
        // Agent cage: an out-of-scope CONNECT is refused outright — never
        // dialled, never relayed, TLS or not (a Tunnel would forward its
        // bytes). This is the deterministic transport-layer half of the cage.
        if self.mode == ScopeMode::AgentCage && !in_scope {
            return ConnectDecision::Refuse;
        }
        // Managed browser: never a blind tunnel — intercept, or refuse what
        // the inner hooks refuse; a Tunnel from them is intercepted instead.
        if self.mode == ScopeMode::ManagedBrowser {
            return match self.inner.on_connect(ctx) {
                ConnectDecision::Refuse => ConnectDecision::Refuse,
                _ => ConnectDecision::Intercept,
            };
        }
        if self.is_passthrough_out_of_scope() && !in_scope {
            return ConnectDecision::Tunnel;
        }
        self.inner.on_connect(ctx)
    }

    fn local_page(&self, path: &[u8]) -> Option<HttpMessage> {
        self.inner.local_page(path)
    }

    fn own_address_page(&self, path: &[u8]) -> Option<HttpMessage> {
        self.inner.own_address_page(path)
    }

    fn on_upgrade(
        &self,
        ctx: &ExchangeContext,
        request: &HttpMessage,
        response: &HttpMessage,
    ) -> UpgradeDecision {
        // A `101` never reaches `on_response`: forget the bypass here.
        if self.bypassed().remove(&ctx.id) {
            return UpgradeDecision::WebSocket;
        }
        self.inner.on_upgrade(ctx, request, response)
    }

    fn ws_strip_deflate(&self, ctx: &ExchangeContext, request: &HttpMessage) -> bool {
        !self.bypass(ctx, request) && self.inner.ws_strip_deflate(ctx, request)
    }

    // Out-of-scope pass-through connections are still recorded, but their
    // messages never reach the inner hooks (so they are never parked).
    fn ws_intercepts(&self, ctx: &WsContext, direction: WsDirection) -> bool {
        !self.bypass(&ctx.exchange, &ctx.request) && self.inner.ws_intercepts(ctx, direction)
    }

    fn on_ws_message<'a>(
        &'a self,
        ctx: &'a WsContext,
        message: WsIntercepted,
    ) -> BoxFuture<'a, WsDecision> {
        if self.bypass(&ctx.exchange, &ctx.request) {
            return Box::pin(async { WsDecision::Forward });
        }
        self.inner.on_ws_message(ctx, message)
    }
}
