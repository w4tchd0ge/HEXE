//! The intercepting MITM proxy.
//!
//! [`ProxyServer::start`] binds a listener and serves each client connection
//! on its own task:
//!
//! - **Plain HTTP** (absolute-form `GET http://host/…`): the target is taken
//!   from the request line, which is rewritten to origin-form (only the
//!   request-target bytes change) and forwarded through the shared upstream
//!   [`Client`]. Origin-form requests addressed to the proxy itself get a
//!   small landing page with the CA certificate at `/cert`.
//! - **`CONNECT host:port`**: answered `200`, then the first client byte is
//!   peeked. A TLS ClientHello is terminated with a leaf from the hexe CA
//!   (name from SNI, falling back to the CONNECT host) and served as HTTP/1.1
//!   or HTTP/2 per ALPN; anything else is tunnelled raw.
//! - **HTTP/2 to the browser** is translated per stream; upstream negotiates
//!   h2 when the server offers it and otherwise downgrades to HTTP/1.1.
//! - **Plain HTTP inside `CONNECT`** (what browsers send for `ws://`
//!   through a proxy) is served like an intercepted tunnel, without TLS.
//! - **WebSockets** (B5): after a `101` to a WebSocket handshake the
//!   connection is relayed frame by frame ([`crate::websocket`]); every
//!   message is reported as [`EngineEvent::WsMessage`] and may be held by
//!   [`ProxyHooks::on_ws_message`]. Other upgrades (and
//!   [`UpgradeDecision::Tunnel`]) become raw tunnels.
//!
//! # Framing policy (request smuggling)
//!
//! Bytes are relayed untouched, so the proxy never repairs framing; it
//! refuses it or isolates it:
//!
//! - **Rejected with 400** (client requests): bare CR / bare LF line endings,
//!   NUL, whitespace before a header colon, obsolete line folding, differing
//!   `Content-Length`s, a `Transfer-Encoding` that does not end in exactly one
//!   `chunked`, and lenient chunked framing (bare LF, junk after the size,
//!   control bytes in extensions/trailers; see [`h1::BodyReader::strict`]).
//! - **Relayed, then both connections closed**: `Transfer-Encoding` together
//!   with `Content-Length`, `Transfer-Encoding` on HTTP/1.0, framing headers
//!   folded or spaced in a *response*, and a hook-edited request whose body
//!   no longer matches its head ([`h1::framing_is_ambiguous`]).
//! - **Lenient on purpose**: upstream *responses* may use bare LF and loose
//!   chunk lines (real servers do); an upstream connection is only reused if
//!   nothing is left in its buffer after the response.
//! - Upstream connections are per client connection and per target; one
//!   client's bytes never reach another client's upstream connection.
//! - A request head must arrive completely within `idle_timeout`
//!   (slowloris); HTTP/2 clients get at most 128 concurrent stream handlers
//!   per connection, extra streams are refused (rapid reset).
//!
//! A panic while serving a connection or an HTTP/2 stream ends that
//! connection or stream only ([`crate::contain`]).
//!
//! HTTP/1 traffic is relayed byte-exactly (see [`crate::net::h1`]). Every
//! request/response pair gets a monotonically increasing [`ExchangeId`] and is
//! reported as [`EngineEvent::ProxyExchange`]; failures produce a short
//! `4xx`/`5xx` page for the client and an [`EngineEvent::ProxyError`].

mod budget;
mod counters;
mod events;
mod h2srv;
mod hooks;
mod pages;
mod session;
mod ws;

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::sync::mpsc::UnboundedSender;
use tokio::task::{JoinHandle, JoinSet};
use tokio_util::sync::CancellationToken;

pub(crate) use session::safe_to_repeat;

pub use counters::{Counted, ProxyCounters};
pub use events::{
    ExchangeId, ExchangeOutcome, ProxyErrorEvent, ProxyErrorKind, ProxyExchange, WireFacts,
};
pub use hooks::{
    BoxFuture, ConnectContext, ConnectDecision, ExchangeContext, PassThrough, ProxyHooks,
    RequestDecision, RequestRewriter, ResponseDecision, RewriterSlot, Rewritten, UpgradeDecision,
    WsContext, WsDecision, WsIntercepted,
};

use crate::cert::CertAuthority;
use crate::http::HttpMessage;
use crate::net::{h1, Client, ClientConfig, NetError, Target};
use crate::page::SharedPageStyle;
use crate::websocket::{WsBudget, WsConfig};
use crate::EngineEvent;

/// Default listen address.
pub const DEFAULT_LISTEN: SocketAddr =
    SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 8080);

/// Proxy settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyConfig {
    /// Listen address (port 0 picks a free port).
    pub listen: SocketAddr,
    /// Bound on a request head; larger heads get `431`.
    pub max_head: usize,
    /// Bodies up to this size are buffered (and offered to hooks); larger
    /// ones are streamed through and recorded truncated.
    pub max_body: usize,
    /// Response bodies buffered at once, all connections together, in bytes
    /// (the first MiB of each does not count). Past it a larger response is
    /// streamed and recorded truncated, as one over `max_body` is.
    pub max_buffered: usize,
    /// Client connections idle longer than this are closed.
    pub idle_timeout: Duration,
    /// Offer HTTP/2 to clients on intercepted TLS connections.
    pub http2: bool,
    /// On shutdown, in-flight connections get this long before being aborted.
    pub shutdown_grace: Duration,
    /// Upstream client settings (timeouts, TLS verification).
    pub client: ClientConfig,
    /// WebSocket relay settings (B5).
    pub websocket: WsConfig,
    /// Never relay bytes blind (the managed browser's listener, Q10): a
    /// [`ConnectDecision::Tunnel`] is refused, a `CONNECT` tunnel that
    /// carries neither TLS nor HTTP is closed instead of relayed, the
    /// upstream is never dialled before the client speaks, and a non-WebSocket
    /// upgrade ends the connection. Every TLS connection then ends at HEXE,
    /// so the client only ever sees chains HEXE minted.
    pub no_tunnel: bool,
    /// Tag every exchange with this listener's port
    /// ([`ProxyExchange::listener_port`]), so history can tell a second
    /// listener's rows apart (Q10).
    pub tag_listener_port: bool,
    /// The first [`ExchangeId`] handed out. A second listener whose events
    /// share the main proxy's channel starts far from 1 so ids never collide.
    pub first_exchange_id: u64,
    /// Announce an exchange that has gone upstream and not ended
    /// ([`EngineEvent::ProxyPending`], CQ-5) once it is this old; at once
    /// when its request waited in a hook for [`HELD_AT_LEAST`]. `None`
    /// (the default): never, the exchange is reported only at its end.
    pub pending_after: Option<Duration>,
    /// The colours of the error pages this listener serves
    /// ([`crate::page`]); the front end keeps the shared value equal to its
    /// theme. The default is a handle of its own with the built-in look.
    pub pages: SharedPageStyle,
    /// Match and replace (MR): rewrites each buffered request before the
    /// hooks; none by default (the browser and agent listeners get none
    /// unless they ask).
    pub rewriter: RewriterSlot,
}

/// A request that waited this long in its hook was held (intercept): its
/// exchange is announced the moment it goes upstream.
pub const HELD_AT_LEAST: Duration = Duration::from_millis(50);

/// The operator proxy's [`ProxyConfig::pending_after`]: fast exchanges are
/// reported once, as before; a slow one has its row after this long.
pub const PENDING_AFTER: Duration = Duration::from_millis(300);

/// Where an exchange that went upstream stands (CQ-5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    /// Not announced: its end is its only report.
    Armed,
    /// Announced as pending: it owes exactly one end.
    Announced,
}

/// The marks of the exchanges gone upstream, by exchange id. Events about
/// an exchange are sent while this is locked, so its pending announcement
/// never follows its end.
type Marks = Arc<std::sync::Mutex<std::collections::HashMap<u64, Mark>>>;

fn lock_marks(marks: &Marks) -> std::sync::MutexGuard<'_, std::collections::HashMap<u64, Mark>> {
    marks
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// One exchange that went upstream. Dropped without an end reported (its
/// task was aborted, or the client broke off), it reports one itself: what
/// was sent has a row, and a pending row does not stay pending.
struct PendingMark {
    marks: Marks,
    events: UnboundedSender<EngineEvent>,
    timer: Option<JoinHandle<()>>,
    /// The exchange as sent: its request, no response.
    exchange: Box<ProxyExchange>,
    /// The proxy's stop signal: a mark dropped by a shutdown leaves its row
    /// pending, which the next open closes as interrupted.
    cancel: CancellationToken,
}

impl Drop for PendingMark {
    fn drop(&mut self) {
        if let Some(t) = self.timer.take() {
            t.abort();
        }
        let x = &self.exchange;
        let mut marks = lock_marks(&self.marks);
        let event = match marks.remove(&x.id.0) {
            // Its end was reported.
            None => return,
            Some(Mark::Announced) if self.cancel.is_cancelled() => return,
            Some(Mark::Armed) if self.cancel.is_cancelled() => EngineEvent::ProxyPending(x.clone()),
            Some(_) => EngineEvent::ProxyError(Box::new(ProxyErrorEvent {
                id: Some(x.id),
                client_addr: Some(x.client_addr),
                target: Some(x.target.clone()),
                request: Some(x.request.clone()),
                request_truncated: x.request_truncated,
                response: None,
                kind: ProxyErrorKind::ClientGone,
                message: format!(
                    "{}: the connection closed before the answer was relayed",
                    x.target
                ),
                wire: x.wire.clone(),
            })),
        };
        let _ = self.events.send(event);
    }
}

impl Default for ProxyConfig {
    fn default() -> Self {
        Self {
            listen: DEFAULT_LISTEN,
            max_head: h1::DEFAULT_MAX_HEAD,
            max_body: 64 * 1024 * 1024,
            max_buffered: 512 * 1024 * 1024,
            idle_timeout: Duration::from_secs(60),
            http2: true,
            shutdown_grace: Duration::from_secs(2),
            client: ClientConfig::default(),
            websocket: WsConfig::default(),
            no_tunnel: false,
            tag_listener_port: false,
            first_exchange_id: 1,
            pending_after: None,
            pages: SharedPageStyle::default(),
            rewriter: RewriterSlot::default(),
        }
    }
}

/// Errors starting the proxy.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ProxyStartError {
    /// The listen address could not be bound.
    #[error("could not listen on {addr}: {source}")]
    Bind {
        /// The address.
        addr: SocketAddr,
        /// Socket error.
        #[source]
        source: std::io::Error,
    },
    /// The upstream client could not be configured.
    #[error(transparent)]
    Client(#[from] NetError),
}

/// State shared by every connection task.
struct Shared {
    config: ProxyConfig,
    ca: Arc<CertAuthority>,
    hooks: Arc<dyn ProxyHooks>,
    events: UnboundedSender<EngineEvent>,
    client: Client,
    next_id: AtomicU64,
    cancel: CancellationToken,
    local_addr: SocketAddr,
    /// Backpressure for recorded WebSocket messages.
    ws_budget: WsBudget,
    /// Response bodies in memory.
    body_budget: Arc<budget::BodyBudget>,
    /// Exchanges gone upstream and not ended (CQ-5).
    marks: Marks,
    /// Bytes to and from this listener's clients.
    counters: Arc<ProxyCounters>,
}

impl Shared {
    fn next_id(&self) -> ExchangeId {
        ExchangeId(self.next_id.fetch_add(1, Ordering::Relaxed))
    }

    /// The port recorded on every exchange, when the config asks for it.
    fn listener_tag(&self) -> Option<u16> {
        self.config
            .tag_listener_port
            .then_some(self.local_addr.port())
    }

    /// The listener's match-and-replace step over `request` (MR), if it
    /// has one and a rule changed the request.
    ///
    /// A streamed body is relayed with the client's framing, so a rewrite
    /// that changes the head lines framing it (`Content-Length`,
    /// `Transfer-Encoding`) would desynchronise the upstream connection:
    /// such a rewrite is refused whole, logged, and the request goes as
    /// the client sent it (review finding 2; the rules skip such a rule
    /// themselves, this holds for any rewriter).
    fn rewrite(
        &self,
        ctx: &ExchangeContext,
        request: &HttpMessage,
        streamed: bool,
    ) -> Option<Rewritten> {
        let rw = self
            .config
            .rewriter
            .0
            .as_ref()
            .and_then(|r| r.rewrite(ctx, request, streamed))?;
        if streamed
            && crate::hooks::rules::framing_lines(request)
                != crate::hooks::rules::framing_lines(&rw.request)
        {
            tracing::warn!(
                id = %ctx.id,
                rules = ?rw.rules,
                "rewrite refused: it would change the framing of a streamed body"
            );
            return None;
        }
        Some(rw)
    }

    fn emit(&self, event: EngineEvent) {
        // A closed receiver just means nobody is listening (e.g. shutdown).
        let _ = self.events.send(event);
    }

    fn emit_exchange(&self, exchange: ProxyExchange) {
        // The end of the exchange: its mark goes, under the lock the
        // pending announcement is sent under.
        let mut marks = lock_marks(&self.marks);
        marks.remove(&exchange.id.0);
        self.emit(EngineEvent::ProxyExchange(Box::new(exchange)));
    }

    fn emit_error(&self, error: ProxyErrorEvent) {
        tracing::debug!(kind = error.kind.as_str(), message = %error.message, "proxy error");
        let mut marks = lock_marks(&self.marks);
        if let Some(id) = error.id {
            marks.remove(&id.0);
        }
        self.emit(EngineEvent::ProxyError(Box::new(error)));
    }

    /// Marks `exchange` (its request as sent, no response) as gone
    /// upstream: announced as pending at once when the request `waited` in
    /// its hook, else once it is [`ProxyConfig::pending_after`] old and has
    /// not ended (never when that is `None`). Keep the mark until the
    /// exchange has reported its end.
    fn went_upstream(&self, exchange: &ProxyExchange, waited: Duration) -> PendingMark {
        let after = self.config.pending_after;
        let id = exchange.id;
        let held = after.is_some() && waited >= HELD_AT_LEAST;
        {
            let mut marks = lock_marks(&self.marks);
            if held {
                marks.insert(id.0, Mark::Announced);
                self.emit(EngineEvent::ProxyPending(Box::new(exchange.clone())));
            } else {
                marks.insert(id.0, Mark::Armed);
            }
        }
        let timer = after.filter(|_| !held).map(|after| {
            let marks = Arc::clone(&self.marks);
            let events = self.events.clone();
            let cancel = self.cancel.clone();
            let exchange = exchange.clone();
            tokio::spawn(async move {
                tokio::select! {
                    () = cancel.cancelled() => return,
                    () = tokio::time::sleep(after) => {}
                }
                let mut marks = lock_marks(&marks);
                if let Some(mark @ Mark::Armed) = marks.get_mut(&id.0) {
                    *mark = Mark::Announced;
                    let _ = events.send(EngineEvent::ProxyPending(Box::new(exchange)));
                }
            })
        });
        PendingMark {
            marks: Arc::clone(&self.marks),
            events: self.events.clone(),
            timer,
            exchange: Box::new(exchange.clone()),
            cancel: self.cancel.clone(),
        }
    }
}

/// Entry point for starting the proxy.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProxyServer;

impl ProxyServer {
    /// Binds `config.listen` and starts serving. Events (exchanges, errors)
    /// go to `events`; `hooks` see every request and response.
    pub async fn start(
        config: ProxyConfig,
        ca: Arc<CertAuthority>,
        hooks: Arc<dyn ProxyHooks>,
        events: UnboundedSender<EngineEvent>,
    ) -> Result<ProxyHandle, ProxyStartError> {
        Self::start_counted(config, ca, hooks, events, ProxyCounters::new()).await
    }

    /// [`Self::start`], counting client bytes into `counters` (several
    /// listeners may share one set, which then sums them).
    pub async fn start_counted(
        config: ProxyConfig,
        ca: Arc<CertAuthority>,
        hooks: Arc<dyn ProxyHooks>,
        events: UnboundedSender<EngineEvent>,
        counters: Arc<ProxyCounters>,
    ) -> Result<ProxyHandle, ProxyStartError> {
        let client = Client::new(config.client.clone())?;
        let listener =
            TcpListener::bind(config.listen)
                .await
                .map_err(|source| ProxyStartError::Bind {
                    addr: config.listen,
                    source,
                })?;
        let local_addr = listener
            .local_addr()
            .map_err(|source| ProxyStartError::Bind {
                addr: config.listen,
                source,
            })?;
        // An upstream proxy here would be a circle, for as long as it runs.
        let upstream = config.client.upstream.clone();
        upstream.add_own_listener(local_addr);
        let cancel = CancellationToken::new();
        let ws_budget = WsBudget::new(config.websocket.max_in_flight);
        let body_budget = budget::BodyBudget::new(config.max_buffered);
        let first_id = config.first_exchange_id.max(1);
        let shared = Arc::new(Shared {
            config,
            ca,
            hooks,
            events,
            client,
            next_id: AtomicU64::new(first_id),
            cancel: cancel.clone(),
            local_addr,
            ws_budget,
            body_budget,
            marks: Marks::default(),
            counters: counters.clone(),
        });
        tracing::info!(%local_addr, "proxy listening");
        let task = tokio::spawn(accept_loop(shared, listener));
        Ok(ProxyHandle {
            local_addr,
            cancel,
            task: Some(task),
            counters,
            upstream,
        })
    }
}

/// Runs `work`, which serves (part of) the connection from `peer`. A panic
/// in it ends only that work: its sockets close or its stream is reset, the
/// log and one notice say so, and HEXE keeps running. The state it shares
/// with other connections is plain data behind locks that recover from
/// poisoning.
async fn contained(
    shared: Arc<Shared>,
    peer: SocketAddr,
    target: Option<Target>,
    work: impl std::future::Future<Output = ()>,
) {
    let Err(why) = crate::contain::contained_task(work).await else {
        return;
    };
    tracing::error!(%peer, panic = %why, "internal error; the connection was closed");
    shared.emit_error(ProxyErrorEvent {
        id: None,
        client_addr: Some(peer),
        target,
        request: None,
        request_truncated: false,
        response: None,
        kind: ProxyErrorKind::Internal,
        message: format!("internal error while serving a connection: {why}"),
        wire: WireFacts::default(),
    });
    shared.emit(EngineEvent::Notice(
        "HEXE failed on one proxy connection and closed it · details in the log".to_owned(),
    ));
}

async fn accept_loop(shared: Arc<Shared>, listener: TcpListener) {
    let mut conns = JoinSet::new();
    loop {
        tokio::select! {
            _ = shared.cancel.cancelled() => break,
            Some(_) = conns.join_next(), if !conns.is_empty() => {}
            accepted = listener.accept() => match accepted {
                Ok((stream, peer)) => {
                    let _ = stream.set_nodelay(true);
                    let work = session::serve_client(shared.clone(), stream, peer);
                    conns.spawn(contained(shared.clone(), peer, None, work));
                }
                Err(e) => {
                    // EMFILE and friends: back off instead of spinning.
                    tracing::debug!(error = %e, "accept failed");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            },
        }
    }
    drop(listener);
    let grace = shared.config.shutdown_grace;
    let drain = async { while conns.join_next().await.is_some() {} };
    if tokio::time::timeout(grace, drain).await.is_err() {
        conns.shutdown().await;
    }
    tracing::info!("proxy stopped");
}

/// A running proxy. Dropping it stops the listener; [`ProxyHandle::shutdown`]
/// also waits for connections to wind down.
#[derive(Debug)]
pub struct ProxyHandle {
    local_addr: SocketAddr,
    cancel: CancellationToken,
    task: Option<JoinHandle<()>>,
    counters: Arc<ProxyCounters>,
    /// Told when the address is no longer HEXE's.
    upstream: crate::net::Upstream,
}

impl ProxyHandle {
    /// The bound address (useful with port 0).
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// The listener's client byte counters.
    pub fn counters(&self) -> &Arc<ProxyCounters> {
        &self.counters
    }

    /// Stops accepting, lets idle connections close, aborts the rest after
    /// the grace period, and waits for all of it.
    pub async fn shutdown(mut self) {
        self.cancel.cancel();
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for ProxyHandle {
    fn drop(&mut self) {
        self.cancel.cancel();
        // The address is free for another program now, an upstream proxy too.
        self.upstream.remove_own_listener(self.local_addr);
    }
}

/// The CONNECT host as a [`Target`] for an intercepted connection.
fn mitm_target(host: &str, port: u16, sni: Option<&str>) -> Target {
    let mut t = Target::new(crate::net::Scheme::Https, host, port);
    t.sni_override = sni
        .filter(|s| !s.eq_ignore_ascii_case(host))
        .map(str::to_owned);
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mitm_target_keeps_distinct_sni() {
        assert_eq!(mitm_target("a.com", 443, Some("A.com")).sni_override, None);
        assert_eq!(
            mitm_target("1.2.3.4", 443, Some("a.com"))
                .sni_override
                .as_deref(),
            Some("a.com")
        );
    }
}
