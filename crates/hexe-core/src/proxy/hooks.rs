//! Extension points for intercept (B3), history (B4), scope (B6) and
//! WebSockets (B5).
//!
//! [`ProxyHooks`] is object-safe: async methods return boxed futures so a
//! `Arc<dyn ProxyHooks>` can park a request while the user edits it in the
//! intercept queue. Every method has a pass-through default; [`PassThrough`]
//! is the no-op implementation.

use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;

use bytes::Bytes;

use super::events::ExchangeId;
use crate::http::HttpMessage;
use crate::net::{Protocol, Target};
use crate::websocket::{Opcode, WsDirection};

/// A boxed, sendable future (object-safe async trait methods).
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What the proxy knows about an exchange when calling a hook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExchangeContext {
    /// Exchange id (also on the emitted event).
    pub id: ExchangeId,
    /// The client socket address.
    pub client_addr: SocketAddr,
    /// The upstream service the request will go to.
    pub target: Target,
    /// Protocol the client is speaking.
    pub client_protocol: Protocol,
    /// True if the client connection is intercepted TLS.
    pub client_tls: bool,
    /// The match-and-replace rules that changed the request before the
    /// hooks saw it (MR), in order; empty when none did.
    pub rewritten_by: Vec<String>,
}

/// A request a [`RequestRewriter`] changed: the bytes now sent and the
/// rules that changed them, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rewritten {
    /// The request as rewritten.
    pub request: HttpMessage,
    /// The ids of the rules that changed it.
    pub rules: Vec<String>,
}

/// Match and replace (MR): rewrites each buffered request **before**
/// [`ProxyHooks::on_request`] (scope, intercept), so a held request shows
/// the rewrite and history records the original next to what was sent.
/// Synchronous and quick: it runs on the connection's task.
pub trait RequestRewriter: Send + Sync + std::fmt::Debug + 'static {
    /// `None` when nothing changed. `streamed`: the body went past the
    /// in-memory limit and `request` holds only its first part.
    fn rewrite(
        &self,
        ctx: &ExchangeContext,
        request: &HttpMessage,
        streamed: bool,
    ) -> Option<Rewritten>;
}

/// A listener's [`RequestRewriter`], if it has one ([`ProxyConfig::rewriter`]).
/// Two slots are equal when they hold the same rewriter.
///
/// [`ProxyConfig::rewriter`]: super::ProxyConfig::rewriter
#[derive(Debug, Clone, Default)]
pub struct RewriterSlot(pub Option<std::sync::Arc<dyn RequestRewriter>>);

impl PartialEq for RewriterSlot {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (None, None) => true,
            (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl Eq for RewriterSlot {}

/// What a `CONNECT` asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectContext {
    /// The client socket address.
    pub client_addr: SocketAddr,
    /// Host from the `CONNECT` line (no brackets, no port).
    pub host: String,
    /// Port from the `CONNECT` line.
    pub port: u16,
}

/// Verdict of [`ProxyHooks::on_request`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestDecision {
    /// Send this (possibly edited) request upstream.
    Forward(HttpMessage),
    /// Send nothing upstream and close the client connection.
    Drop,
    /// Send nothing upstream; answer the client with this response.
    Respond(HttpMessage),
}

/// Verdict of [`ProxyHooks::on_response`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResponseDecision {
    /// Return this (possibly edited) response to the client.
    Forward(HttpMessage),
    /// Return nothing and close the client connection.
    Drop,
}

/// Verdict of [`ProxyHooks::on_connect`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ConnectDecision {
    /// Decrypt TLS with a leaf from the hexe CA (non-TLS traffic is
    /// tunnelled regardless).
    Intercept,
    /// Pass the bytes through untouched (e.g. out of scope).
    Tunnel,
    /// Refuse the tunnel: answer the client `403` and close, forwarding
    /// nothing in either direction. Used by the private ffuf recorder
    /// (L11b) so an off-origin or out-of-scope `CONNECT` is never dialled
    /// or relayed (a [`Tunnel`](Self::Tunnel) would forward its bytes,
    /// TLS or not).
    Refuse,
}

/// Verdict of [`ProxyHooks::on_upgrade`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum UpgradeDecision {
    /// Relay raw bytes in both directions; nothing is recorded.
    Tunnel,
    /// For a WebSocket handshake: relay frame by frame, record every
    /// message and offer them to [`ProxyHooks::on_ws_message`]. Other
    /// upgrades are tunnelled regardless.
    WebSocket,
}

/// What the proxy knows about a WebSocket connection (B5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WsContext {
    /// The upgrade exchange.
    pub exchange: ExchangeContext,
    /// The handshake request as it was sent upstream.
    pub request: HttpMessage,
    /// `ws://` or `wss://` URL of the connection.
    pub url: String,
}

/// A complete WebSocket data message offered to
/// [`ProxyHooks::on_ws_message`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WsIntercepted {
    /// Which way it is going.
    pub direction: WsDirection,
    /// Text or binary.
    pub opcode: Opcode,
    /// Application data (unmasked, reassembled, decompressed).
    pub payload: Bytes,
    /// It arrived compressed; an edit is sent uncompressed.
    pub compressed: bool,
    /// Per-connection sequence number.
    pub seq: u64,
}

/// Verdict of [`ProxyHooks::on_ws_message`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsDecision {
    /// Relay the frames as received.
    Forward,
    /// Relay this payload instead (one frame, same opcode).
    Edit(Bytes),
    /// Relay nothing (the connection stays open).
    Drop,
}

/// Callbacks the proxy invokes on every exchange. All defaults pass through.
///
/// Hooks are skipped for bodies that exceed the in-memory limit (they are
/// streamed, not buffered); the emitted exchange is flagged truncated. For a
/// response [`Self::on_response_streamed`] is called instead.
///
/// A pending `on_request`/`on_response` future is dropped (cancelled) if the
/// client disconnects or resets the stream, or the proxy shuts down, before
/// it resolves; the connection is then closed. A future that is ready when
/// first polled always wins, so pass-through hooks are never cancelled.
pub trait ProxyHooks: Send + Sync + 'static {
    /// Called with each complete request before it is sent upstream.
    fn on_request<'a>(
        &'a self,
        _ctx: &'a ExchangeContext,
        request: HttpMessage,
    ) -> BoxFuture<'a, RequestDecision> {
        Box::pin(async move { RequestDecision::Forward(request) })
    }

    /// Called with each complete response before it is returned.
    fn on_response<'a>(
        &'a self,
        _ctx: &'a ExchangeContext,
        _request: &'a HttpMessage,
        response: HttpMessage,
    ) -> BoxFuture<'a, ResponseDecision> {
        Box::pin(async move { ResponseDecision::Forward(response) })
    }

    /// Called in place of [`Self::on_response`] for a response too large to
    /// hold, before it is streamed to the client: nothing can change it any
    /// more. `response` is the head and the part of the body received so far.
    fn on_response_streamed(
        &self,
        _ctx: &ExchangeContext,
        _request: &HttpMessage,
        _response: &HttpMessage,
    ) {
    }

    /// Called for each `CONNECT` before anything is decrypted.
    fn on_connect(&self, _ctx: &ConnectContext) -> ConnectDecision {
        ConnectDecision::Intercept
    }

    /// The proxy's own page for request path `path` (a request to
    /// `http://hexe/…` or to the listener itself), or `None` for the default
    /// landing page and `/cert`. The managed browser's listener (Q10) serves
    /// its landing and "no search engine here" pages this way.
    fn local_page(&self, _path: &[u8]) -> Option<HttpMessage> {
        None
    }

    /// The answer to an absolute-form request naming this listener's own
    /// address (`http://127.0.0.1:<its port>/…`) rather than `hexe`, or
    /// `None` to serve [`local_page`](Self::local_page) as for `hexe`. The
    /// managed browser's listener refuses it (QA-1973: its own port is one
    /// of HEXE's listeners, refused whatever the scope says).
    fn own_address_page(&self, _path: &[u8]) -> Option<HttpMessage> {
        None
    }

    /// Called after a `101 Switching Protocols` response was returned.
    fn on_upgrade(
        &self,
        _ctx: &ExchangeContext,
        _request: &HttpMessage,
        _response: &HttpMessage,
    ) -> UpgradeDecision {
        UpgradeDecision::WebSocket
    }

    /// Called before a WebSocket handshake request goes upstream (after
    /// `on_request`); true removes the `permessage-deflate` offer so the
    /// connection's messages can be edited and dropped safely.
    fn ws_strip_deflate(&self, _ctx: &ExchangeContext, _request: &HttpMessage) -> bool {
        false
    }

    /// True if data messages going `direction` should be offered to
    /// [`Self::on_ws_message`] (cheap; asked once per message).
    fn ws_intercepts(&self, _ctx: &WsContext, _direction: WsDirection) -> bool {
        false
    }

    /// Called with each complete data message [`Self::ws_intercepts`]
    /// accepted, before it is relayed. Dropped (cancelled) if the sender
    /// disconnects or the proxy shuts down first.
    fn on_ws_message<'a>(
        &'a self,
        _ctx: &'a WsContext,
        _message: WsIntercepted,
    ) -> BoxFuture<'a, WsDecision> {
        Box::pin(async { WsDecision::Forward })
    }
}

/// Hooks that change nothing.
#[derive(Debug, Clone, Copy, Default)]
pub struct PassThrough;

impl ProxyHooks for PassThrough {}
