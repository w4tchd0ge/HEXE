//! The intercept queue (B3): park requests and responses for the user to
//! inspect, edit, forward or drop.
//!
//! [`InterceptController`] is a [`ProxyHooks`](crate::proxy::ProxyHooks)
//! layer that wraps an inner hook chain (scope, extensions, …): the inner
//! hooks run first, then, if intercept is on and the [rules](InterceptRules)
//! match, the message is parked on a oneshot and appended to a FIFO queue.
//! The UI drives the queue through a cloneable [`InterceptHandle`] (plain
//! synchronous methods that never block on the network) and learns about it
//! from [`EngineEvent::InterceptQueued`](crate::EngineEvent::InterceptQueued)
//! / [`EngineEvent::InterceptResolved`](crate::EngineEvent::InterceptResolved).
//!
//! WebSocket messages (B5) use the same queue: with WebSocket interception
//! switched on for a direction ([`InterceptConfig::ws_to_server`],
//! [`InterceptConfig::ws_to_client`]; off by default) and intercept on,
//! each complete text or binary message of an in-scope connection is
//! parked as a [`InterceptKind::WsToServer`] / [`InterceptKind::WsToClient`]
//! item whose "message" is the payload bytes. Forward relays it (edited:
//! as one new frame), Drop discards just that message.
//!
//! Two things narrow or widen what stops, for as long as the controller
//! lives (a session): [`PassRule`]s let a [`RequestKind`] through, and
//! [`InterceptHandle::forward_with`] can ask for the response of one
//! request alone.
//!
//! Nothing parks forever: turning intercept off or "forward all" releases
//! every item unmodified, an optional timeout auto-forwards, and when the
//! proxy stops waiting (the client disconnected, or the proxy shut down) the
//! hook future is dropped and a drop guard removes the item
//! ([`InterceptAction::ClientGone`]).

mod controller;
mod kind;
mod length;
mod rules;

use std::fmt;
use std::net::SocketAddr;
use std::time::{Duration, SystemTime};

pub use controller::{InterceptController, InterceptHandle};
pub use kind::{Pass, PassId, PassRule, RequestKind, SeenKind, MAX_KIND_PATH};
pub use length::{forward_length_update, update_forward_length, LengthUpdate};
pub use rules::{
    AlwaysInScope, CompiledRules, Condition, Field, InterceptRule, InterceptRules, Join, MatchOp,
    RuleError, RuleInput, RuleList, ScopeCheck, STATIC_ASSET_PATTERN,
};

use crate::net::Target;
use crate::proxy::ExchangeId;

/// Monotonically increasing id of one parked queue item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InterceptId(pub u64);

impl fmt::Display for InterceptId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "i{}", self.0)
    }
}

/// Whether a queue item is a request, a response or a WebSocket message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InterceptKind {
    /// A request on its way upstream.
    Request,
    /// A response on its way back to the client.
    Response,
    /// A WebSocket message from the client (B5).
    WsToServer,
    /// A WebSocket message from the server (B5).
    WsToClient,
}

impl InterceptKind {
    /// True for WebSocket messages.
    pub fn is_ws(self) -> bool {
        matches!(self, Self::WsToServer | Self::WsToClient)
    }
}

/// How a queue item left the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum InterceptAction {
    /// Forwarded unmodified (by the user, forward-all, or intercept off).
    Forwarded,
    /// Forwarded with the user's edits.
    ForwardedEdited,
    /// Dropped by the user; the client connection is closed.
    Dropped,
    /// Nobody acted within the configured timeout; forwarded unmodified.
    TimedOut,
    /// The proxy stopped waiting: the client disconnected or the proxy shut
    /// down. Nothing was forwarded.
    ClientGone,
}

/// One queued item, as listed in the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterceptSummary {
    /// Queue id.
    pub id: InterceptId,
    /// Request or response.
    pub kind: InterceptKind,
    /// The proxy exchange this item belongs to.
    pub exchange_id: ExchangeId,
    /// The client socket address.
    pub client_addr: SocketAddr,
    /// Request method (lossy UTF-8); for WebSocket messages the opcode
    /// (`text`, `binary`).
    pub method: String,
    /// Full request URL (`ws://…` / `wss://…` for WebSocket messages) (`scheme://authority/path?query`). For an
    /// absolute-form request this is the request-target as written, which
    /// inside a TLS tunnel need not be where the request goes: use
    /// [`target`](Self::target) for that.
    pub url: String,
    /// Upstream host.
    pub host: String,
    /// Where the request is sent (scheme, host, port and SNI override).
    pub target: Target,
    /// Response status (responses only).
    pub status: Option<u16>,
    /// Size of the parked message in bytes.
    pub length: usize,
    /// When the item was queued.
    pub queued_at: SystemTime,
    /// Since when the client has been kept waiting for this exchange: for
    /// the response of a held request, when that request was queued.
    pub since: SystemTime,
    /// The kind it belongs to (a response: its request's, as it was held).
    pub request_kind: RequestKind,
    /// The match-and-replace rules that changed the request before it was
    /// held (MR): the held bytes are already the rewrite.
    pub rewritten_by: Vec<String>,
}

/// Intercept settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InterceptConfig {
    /// Master switch ("Intercept is on").
    pub enabled: bool,
    /// Intercept requests (subject to the request rules).
    pub requests: bool,
    /// Intercept responses (subject to the response rules); off by default.
    pub responses: bool,
    /// Which messages are intercepted.
    pub rules: InterceptRules,
    /// Auto-forward items parked longer than this (`None`: wait forever).
    /// Applies to items parked after it is set.
    pub timeout: Option<Duration>,
    /// Intercept WebSocket messages from the client (B5; off by default).
    /// Switching either direction on also strips `permessage-deflate`
    /// offers from in-scope handshakes, so the messages stay editable.
    pub ws_to_server: bool,
    /// Intercept WebSocket messages from the server (B5; off by default).
    pub ws_to_client: bool,
    /// Only WebSocket connections whose handshake is in the target scope.
    pub ws_in_scope_only: bool,
    /// Rewrite `Content-Length` of an edited HTTP message on forward (on by
    /// default; user request 2026-12-15). Unedited forwards never change;
    /// what is left alone is listed in `length.rs`.
    pub update_content_length: bool,
}

impl Default for InterceptConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            requests: true,
            responses: false,
            rules: InterceptRules::default(),
            timeout: None,
            ws_to_server: false,
            ws_to_client: false,
            ws_in_scope_only: true,
            update_content_length: true,
        }
    }
}

/// Errors from [`InterceptHandle`] commands.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum InterceptError {
    /// The item is not (or no longer) queued: it was already resolved, timed
    /// out, or its client went away.
    #[error("intercepted item {0} is no longer queued")]
    NotQueued(InterceptId),
    /// The edited message is empty.
    #[error("edited message for {0} is empty")]
    EmptyEdit(InterceptId),
    /// No room for another pass rule.
    #[error("too many pass rules (at most {0})")]
    TooManyPasses(usize),
}
