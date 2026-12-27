//! Per-connection HTTP/1.1 handling: forward proxying, `CONNECT`, TLS
//! interception, raw tunnels and upgrades.

use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use bytes::BytesMut;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio_rustls::LazyConfigAcceptor;

use super::events::{ExchangeOutcome, ProxyErrorEvent, ProxyErrorKind, ProxyExchange, WireFacts};
use super::hooks::{
    ConnectContext, ConnectDecision, ExchangeContext, RequestDecision, ResponseDecision,
    UpgradeDecision,
};
use super::pages::error_page;
use super::ws::{self, WsSetup};
use super::{h2srv, mitm_target, Shared};
use crate::cert::CertError;
use crate::http::{HttpMessage, Span};
use crate::net::client::{read_h1_response_head, H1ResponseHead, HeadError, Wire};
use crate::net::h1::{self, BodyReader, FrameError, Framing};
use crate::net::io::{BoxIo, BufConn, Rewind};
use crate::net::tls::{self, ALPN_H2, ALPN_HTTP11};
use crate::net::{
    parse_authority, Connection, NetError, Protocol, Scheme, SendWatch, Target, Timings,
};
use crate::websocket::deflate::{self, is_websocket_upgrade};

/// How requests on a connection find their upstream.
enum Mode {
    /// Plain proxy listener: absolute-form targets, `CONNECT` allowed.
    Forward,
    /// Inside an intercepted `CONNECT` tunnel (TLS, or plain HTTP such as
    /// `ws://`): every request goes to this target.
    Mitm(Target),
}

/// Why [`serve_h1`] returned.
enum Exit {
    /// The connection is finished.
    Done,
    /// The client sent `CONNECT`; the caller takes over the connection.
    Connect {
        client: BufConn<BoxIo>,
        head: HttpMessage,
    },
}

/// What to do with the client connection after an exchange.
enum Flow {
    KeepAlive,
    Close,
    /// `101`: relay between the client and this upstream, as WebSocket
    /// frames when set up for it, else raw bytes.
    Upgrade(Box<Connection>, Option<Box<WsSetup>>),
}

/// Entry point for one accepted socket.
pub(super) async fn serve_client(shared: Arc<Shared>, stream: TcpStream, peer: SocketAddr) {
    // Every byte to and from the client is counted here, whatever runs
    // over the stream later (TLS, a tunnel, HTTP/2, WebSockets).
    let stream = super::Counted::new(stream, shared.counters.clone());
    let conn = BufConn::new(Box::new(stream) as BoxIo, Some(shared.config.idle_timeout));
    if let Exit::Connect { client, head } = serve_h1(&shared, conn, peer, Mode::Forward, None).await
    {
        handle_connect(&shared, client, peer, head).await;
    }
}

/// Writes an error page to the client and emits the matching event.
async fn fail(shared: &Shared, client: &mut BufConn<BoxIo>, error: ProxyErrorEvent) {
    fail_with(shared, client, error, None).await;
}

/// [`fail`]; for an upstream failure `cause` is the error itself, which the
/// page is built from (what kind of TLS failure it was), not only the
/// event's text.
async fn fail_with(
    shared: &Shared,
    client: &mut BufConn<BoxIo>,
    mut error: ProxyErrorEvent,
    cause: Option<&NetError>,
) {
    if let Some(e) = cause {
        error.wire.note_failure(e);
    }
    let page = error_page(&shared.config.pages, &error, cause);
    let _ = client.write_all(page.as_bytes()).await;
    shared.emit_error(error);
}

fn client_error(peer: SocketAddr, kind: ProxyErrorKind, message: String) -> ProxyErrorEvent {
    ProxyErrorEvent {
        id: None,
        client_addr: Some(peer),
        target: None,
        request: None,
        request_truncated: false,
        response: None,
        kind,
        message,
        wire: WireFacts::default(),
    }
}

/// The client left while `request` waited in a hook (held for intercept):
/// nothing was sent upstream.
pub(super) fn client_gone(ctx: &ExchangeContext, request: &HttpMessage) -> ProxyErrorEvent {
    ProxyErrorEvent {
        id: Some(ctx.id),
        client_addr: Some(ctx.client_addr),
        target: Some(ctx.target.clone()),
        request: Some(request.clone()),
        request_truncated: false,
        response: None,
        kind: ProxyErrorKind::ClientGone,
        message: format!(
            "{}: the client closed the connection before the request was sent",
            ctx.target
        ),
        wire: WireFacts::default(),
    }
}

/// The exchange went upstream and ended before its answer was relayed:
/// the client left, or HEXE is stopping.
pub(super) fn not_relayed(
    ctx: &ExchangeContext,
    request: &HttpMessage,
    shared: &Shared,
) -> ProxyErrorEvent {
    let (kind, why) = if shared.cancel.is_cancelled() {
        (
            ProxyErrorKind::Io,
            "HEXE stopped before the answer was relayed",
        )
    } else {
        (
            ProxyErrorKind::ClientGone,
            "the client closed the connection before the answer was relayed",
        )
    };
    ProxyErrorEvent {
        kind,
        message: format!("{}: {why}", ctx.target),
        ..client_gone(ctx, request)
    }
}

fn upstream_error(ctx: &ExchangeContext, request: &HttpMessage, e: &NetError) -> ProxyErrorEvent {
    ProxyErrorEvent {
        id: Some(ctx.id),
        client_addr: Some(ctx.client_addr),
        target: Some(ctx.target.clone()),
        request: Some(request.clone()),
        request_truncated: false,
        response: None,
        kind: ProxyErrorKind::from_net(e),
        message: format!("{}: {e}", ctx.target),
        wire: WireFacts::default(),
    }
}

/// What a server sent of a response that cannot be relayed, as received;
/// `None` if that is nothing.
pub(super) fn as_received(bytes: impl Into<bytes::Bytes>) -> Option<HttpMessage> {
    Some(HttpMessage::response(bytes)).filter(|m| !m.is_empty())
}

/// The event for a client that broke off while sending `request`: nothing
/// more of it came, and nothing was sent on to the server unless
/// `message` says so.
fn cut_off(
    peer: SocketAddr,
    target: Target,
    request: HttpMessage,
    message: String,
) -> ProxyErrorEvent {
    ProxyErrorEvent {
        target: Some(target),
        request: Some(request),
        request_truncated: true,
        ..client_error(peer, ProxyErrorKind::ClientGone, message)
    }
}

/// Most bytes after a refused head kept on its history row (QA-1885).
const REFUSED_TAIL: usize = 64 * 1024;

/// The note on a refused request's row: why it was not forwarded.
fn not_forwarded(e: &FrameError) -> String {
    format!("not forwarded · {e}")
}

/// The part of `buffered` kept on a row (at most [`REFUSED_TAIL`]).
pub(super) fn tail_of(buffered: &[u8]) -> &[u8] {
    buffered
        .get(..buffered.len().min(REFUSED_TAIL))
        .unwrap_or_default()
}

/// A refused head plus the bytes the client had already sent after it
/// (capped): what was received, never re-framed. Its framing is not trusted,
/// so no body is read from the socket for it.
fn with_received_body(head: &HttpMessage, buffered: &[u8]) -> HttpMessage {
    let tail = tail_of(buffered);
    if tail.is_empty() {
        return head.clone();
    }
    let mut raw = BytesMut::from(head.as_bytes());
    raw.extend_from_slice(tail);
    HttpMessage::request(raw.freeze())
}

/// The target and request a refused head is recorded with: the tunnel's
/// target inside `CONNECT`, else the absolute-form request line's (`None`:
/// unreadable or addressed to the proxy itself, not recorded). The request
/// is the head as received plus [`with_received_body`].
fn refused_as_received(
    shared: &Shared,
    mode: &Mode,
    head: &HttpMessage,
    buffered: &[u8],
) -> (Option<Target>, HttpMessage) {
    let target = match mode {
        Mode::Mitm(t) => Some(t.clone()),
        Mode::Forward => match route_forward(shared, head) {
            Ok(Route::Upstream(t, _)) => Some(t),
            _ => None,
        },
    };
    (target, with_received_body(head, buffered))
}

/// True if a response must end the client connection after it is sent.
fn closes_after(request: &HttpMessage, response: &HttpMessage, method: &[u8]) -> bool {
    h1::wants_close(request)
        || h1::wants_close(response)
        || !matches!(
            h1::response_framing(response, method),
            Ok(Framing::Empty | Framing::Length(_) | Framing::Chunked)
        )
}

/// The proxy's own host names (`http://hexe/cert`).
const SELF_HOSTS: [&str; 1] = ["hexe"];

/// True if `host` is one of the proxy's own names ([`SELF_HOSTS`]).
fn is_self_name(host: &str) -> bool {
    SELF_HOSTS.iter().any(|h| host.eq_ignore_ascii_case(h))
}

/// True if the host names this proxy (so forwarding would loop).
fn is_self(shared: &Shared, host: &str, port: u16) -> bool {
    if is_self_name(host) {
        return true;
    }
    if port != shared.local_addr.port() {
        return false;
    }
    let local = shared.local_addr.ip();
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| {
            ip == local || (ip.is_loopback() && (local.is_loopback() || local.is_unspecified()))
        })
}

/// The proxy's own page: CA download at `/cert`, a short notice elsewhere.
/// `by_address`: an absolute-form request naming the listener's own
/// address rather than `hexe` (the hooks may refuse it, QA-1973).
fn landing_page(shared: &Shared, path: &[u8], by_address: bool) -> HttpMessage {
    if by_address {
        if let Some(page) = shared.hooks.own_address_page(path) {
            return page;
        }
    }
    if let Some(page) = shared.hooks.local_page(path) {
        return page;
    }
    let (ctype, extra, body) = if path == b"/cert" || path.starts_with(b"/cert?") {
        (
            "application/x-x509-ca-cert",
            "Content-Disposition: attachment; filename=\"hexe-ca.pem\"\r\n",
            shared.ca.cert_pem().to_owned(),
        )
    } else {
        (
            "text/plain; charset=utf-8",
            "",
            format!(
                "hexe proxy is running.\nDownload the CA certificate from http://{}/cert and \
                 trust it in your browser to intercept HTTPS.\n",
                shared.local_addr
            ),
        )
    };
    HttpMessage::response(
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\n{extra}Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .into_bytes(),
    )
}

/// Where a forward-proxy request goes.
enum Route {
    Upstream(Target, HttpMessage),
    /// Answered here: the path, and whether the request named the
    /// listener's own address (not `hexe`, not origin-form).
    Local(Vec<u8>, bool),
    /// Asked for one of HEXE's own pages under some other site's name.
    ForeignHost,
}

/// Whether an origin-form request's `Host` can only mean this listener:
/// none, an IP address, `localhost` or HEXE's own name. A web page that has
/// its own name resolve to this address (DNS rebinding) could otherwise read
/// the CA certificate and the managed browser's start page.
fn names_this_machine(msg: &HttpMessage) -> bool {
    let Some(value) = msg.header_value("host") else {
        return true;
    };
    parse_authority(value, 80).is_some_and(|(host, _)| {
        host.eq_ignore_ascii_case("localhost")
            || is_self_name(&host)
            || host.parse::<IpAddr>().is_ok()
    })
}

/// Resolves an absolute-form request to its target and rewrites the
/// request-target to origin-form; everything else is left untouched.
fn route_forward(shared: &Shared, msg: &HttpMessage) -> Result<Route, &'static str> {
    let line = msg.request_line().ok_or("no request line")?;
    let target_span = line.target.ok_or("missing request target")?;
    let (Some(scheme), Some(authority)) = (line.scheme, line.authority) else {
        // Origin-form: addressed to the proxy itself.
        if !names_this_machine(msg) {
            return Ok(Route::ForeignHost);
        }
        return Ok(Route::Local(msg.span_bytes(line.path).to_vec(), false));
    };
    let scheme = Scheme::from_bytes(msg.span_bytes(scheme)).ok_or("unsupported scheme")?;
    let (host, port) = parse_authority(msg.span_bytes(authority), scheme.default_port())
        .ok_or("invalid host in request target")?;
    if is_self(shared, &host, port) {
        let by_address = !is_self_name(&host);
        return Ok(Route::Local(msg.span_bytes(line.path).to_vec(), by_address));
    }
    let rest = msg.span_bytes(Span::new(line.path.start, target_span.end));
    let mut origin = Vec::with_capacity(rest.len() + 1);
    if !rest.starts_with(b"/") {
        origin.push(b'/');
    }
    origin.extend_from_slice(rest);
    let rewritten = msg
        .with_replaced_span(target_span, &origin)
        .map_err(|_| "invalid request target")?;
    Ok(Route::Upstream(Target::new(scheme, host, port), rewritten))
}

/// Serves HTTP/1.x requests on `client` until it closes or is handed off.
async fn serve_h1(
    shared: &Arc<Shared>,
    mut client: BufConn<BoxIo>,
    peer: SocketAddr,
    mode: Mode,
    mut upstream: Option<Connection>,
) -> Exit {
    let cfg = &shared.config;
    let client_tls = matches!(&mode, Mode::Mitm(t) if t.scheme == Scheme::Https);
    loop {
        // The idle timeout bounds each read; this bounds the whole head, so a
        // client trickling one byte per (timeout - ε) cannot pin the
        // connection (slowloris).
        let read = tokio::select! {
            _ = shared.cancel.cancelled() => return Exit::Done,
            r = tokio::time::timeout(
                cfg.idle_timeout,
                h1::read_head(&mut client, cfg.max_head, true),
            ) => r.unwrap_or(Err(FrameError::Timeout)),
        };
        let head = match read {
            Ok(head) => head,
            Err(FrameError::HeadTooLarge { limit }) => {
                let msg = format!("request head exceeds {limit} bytes");
                fail(
                    shared,
                    &mut client,
                    client_error(peer, ProxyErrorKind::HeadTooLarge, msg),
                )
                .await;
                return Exit::Done;
            }
            Err(e) => {
                tracing::debug!(%peer, error = %e, "client connection ended");
                return Exit::Done;
            }
        };
        let started = SystemTime::now();
        let msg = HttpMessage::request(head);
        if let Err(e) = h1::validate_request_head(&msg) {
            // QA-1885: refused, never forwarded, but recorded as received
            // (a `Failed` history row needs the target) so the tester can
            // see and replay the smuggling-shaped head.
            let (target, request) = refused_as_received(shared, &mode, &msg, client.buffer());
            let err = ProxyErrorEvent {
                target,
                request: Some(request),
                ..client_error(peer, ProxyErrorKind::BadRequest, not_forwarded(&e))
            };
            fail(shared, &mut client, err).await;
            return Exit::Done;
        }
        let is_connect = msg
            .method()
            .is_some_and(|m| m.eq_ignore_ascii_case(b"CONNECT"));
        let (target, msg) = match (&mode, is_connect) {
            (Mode::Forward, true) => return Exit::Connect { client, head: msg },
            (Mode::Mitm(_), true) => {
                let err = client_error(
                    peer,
                    ProxyErrorKind::BadRequest,
                    "CONNECT inside an intercepted tunnel".into(),
                );
                fail(shared, &mut client, err).await;
                return Exit::Done;
            }
            (Mode::Mitm(t), false) => (t.clone(), msg),
            (Mode::Forward, false) => match route_forward(shared, &msg) {
                Ok(Route::Upstream(t, m)) => (t, m),
                Ok(Route::Local(path, by_address)) => {
                    // Discard any body, then answer locally. A body we cannot
                    // frame ends the connection: carrying on would parse the
                    // rest of it as the next request.
                    let mut reader = match h1::request_framing(&msg) {
                        Ok(f) => BodyReader::strict(f, cfg.max_head),
                        Err(e) => {
                            let err = client_error(peer, ProxyErrorKind::BadRequest, e.to_string());
                            fail(shared, &mut client, err).await;
                            return Exit::Done;
                        }
                    };
                    loop {
                        match reader.next(&mut client).await {
                            Ok(Some(_)) => {}
                            Ok(None) => break,
                            Err(e) => {
                                let err =
                                    client_error(peer, ProxyErrorKind::BadRequest, e.to_string());
                                fail(shared, &mut client, err).await;
                                return Exit::Done;
                            }
                        }
                    }
                    if h1::framing_is_ambiguous(&msg) {
                        let page = landing_page(shared, &path, by_address);
                        let _ = client.write_all(page.as_bytes()).await;
                        return Exit::Done;
                    }
                    let page = landing_page(shared, &path, by_address);
                    if client.write_all(page.as_bytes()).await.is_err() || h1::wants_close(&msg) {
                        return Exit::Done;
                    }
                    continue;
                }
                Ok(Route::ForeignHost) => {
                    let why = "HEXE's own pages are served under the listener's address, \
                               localhost or hexe, not under another site's name";
                    let err = client_error(peer, ProxyErrorKind::Refused, why.into());
                    fail(shared, &mut client, err).await;
                    return Exit::Done;
                }
                Err(why) => {
                    let err = ProxyErrorEvent {
                        request: Some(msg),
                        ..client_error(peer, ProxyErrorKind::BadRequest, why.into())
                    };
                    fail(shared, &mut client, err).await;
                    return Exit::Done;
                }
            },
        };
        let framing = match h1::request_framing(&msg) {
            Ok(f) => f,
            Err(e) => {
                // QA-1885: recorded with its target and what else arrived.
                let request = with_received_body(&msg, client.buffer());
                let err = ProxyErrorEvent {
                    target: Some(target),
                    request: Some(request),
                    ..client_error(peer, ProxyErrorKind::BadRequest, not_forwarded(&e))
                };
                fail(shared, &mut client, err).await;
                return Exit::Done;
            }
        };
        if framing != Framing::Empty
            && h1::header_tokens(&msg, "expect")
                .iter()
                .any(|t| t == b"100-continue")
            && client.buffer().is_empty()
            && client
                .write_all(b"HTTP/1.1 100 Continue\r\n\r\n")
                .await
                .is_err()
        {
            return Exit::Done;
        }
        let mut reader = BodyReader::strict(framing, cfg.max_head);
        let mut raw = BytesMut::from(msg.as_bytes());
        let fits = |n| n <= cfg.max_body;
        let read = h1::read_body_into(&mut client, &mut reader, fits, &mut raw).await;
        let complete = match read {
            Ok(complete) => complete,
            Err(e) => {
                let kind = match e {
                    FrameError::InvalidChunk(_) => ProxyErrorKind::BadRequest,
                    _ => {
                        // Nobody is left to answer; what came is recorded.
                        tracing::debug!(%peer, error = %e, "client body read failed");
                        let request = HttpMessage::request(raw.freeze());
                        shared.emit_error(cut_off(peer, target, request, not_forwarded(&e)));
                        return Exit::Done;
                    }
                };
                raw.extend_from_slice(tail_of(client.buffer()));
                let err = ProxyErrorEvent {
                    target: Some(target),
                    request: Some(HttpMessage::request(raw.freeze())),
                    request_truncated: true,
                    ..client_error(peer, kind, not_forwarded(&e))
                };
                fail(shared, &mut client, err).await;
                return Exit::Done;
            }
        };
        let request = HttpMessage::request(raw.freeze());
        let ctx = ExchangeContext {
            id: shared.next_id(),
            client_addr: peer,
            target,
            client_protocol: Protocol::Http1,
            client_tls,
            rewritten_by: Vec::new(),
        };
        let pending = (!complete).then_some(reader);
        let flow = exchange_h1(
            shared,
            &ctx,
            &mut client,
            &mut upstream,
            request,
            pending,
            started,
        )
        .await;
        match flow {
            Flow::KeepAlive => {}
            Flow::Close => return Exit::Done,
            Flow::Upgrade(conn, setup) => {
                if let Wire::H1(up) = conn.wire {
                    match setup {
                        Some(setup) => ws::relay(shared, *setup, client, up).await,
                        // Never a blind relay on a no-tunnel listener (Q10):
                        // an upgrade HEXE cannot read ends here.
                        None if shared.config.no_tunnel => {
                            shared.emit_error(client_error(
                                peer,
                                ProxyErrorKind::Refused,
                                "refusing to relay a non-WebSocket upgrade".into(),
                            ));
                        }
                        None => tunnel(shared, client, up).await,
                    }
                }
                return Exit::Done;
            }
        }
    }
}

/// Failure while relaying a request upstream.
enum SendFail {
    /// The client side broke (nothing useful can be sent back).
    Client(FrameError),
    /// The upstream side failed, after sending these bytes of an answer.
    Upstream(HeadError),
}

impl SendFail {
    /// The upstream failed before anything of an answer arrived.
    fn silent(error: NetError) -> Self {
        Self::Upstream(HeadError::silent(error))
    }
}

/// Writes the request (streaming any remaining body from the client) and
/// reads the response head.
async fn send_request_h1(
    conn: &mut Connection,
    client: &mut BufConn<BoxIo>,
    request: &HttpMessage,
    pending: Option<&mut BodyReader>,
    max_head: usize,
    watch: &SendWatch,
) -> Result<H1ResponseHead, SendFail> {
    let bytes = conn.wire_bytes(request).map_err(SendFail::silent)?;
    let Wire::H1(up) = &mut conn.wire else {
        return Err(SendFail::silent(NetError::InvalidH2(
            "expected an HTTP/1 upstream".into(),
        )));
    };
    // Not before: a login the upstream proxy refused is not sent again.
    let sending = watch.begin(request.as_bytes());
    up.write_all(&bytes)
        .await
        .map_err(|e| SendFail::silent(NetError::Io(e)))?;
    if let Some(reader) = pending {
        while let Some(piece) = reader.next(client).await.map_err(SendFail::Client)? {
            up.write_all(&piece.raw)
                .await
                .map_err(|e| SendFail::silent(NetError::Io(e)))?;
        }
    }
    let method = request.method().unwrap_or(b"GET");
    let head = read_h1_response_head(up, method, max_head)
        .await
        .map_err(SendFail::Upstream)?;
    conn.check_answer(&head.head).map_err(|e| {
        sending.refused();
        SendFail::silent(e)
    })?;
    Ok(head)
}

/// Methods HEXE may send a second time on its own: they only read
/// (RFC 9110 §9.2.1). PUT and DELETE are idempotent, but repeating them is
/// still the user's call.
pub(super) fn safe_to_repeat(method: &[u8]) -> bool {
    matches!(method, b"GET" | b"HEAD" | b"OPTIONS" | b"TRACE")
}

/// True if a failure on a reused keep-alive connection looks like the
/// server having closed it while idle: the connection broke and nothing of
/// an answer arrived. The server may still have acted on the request, so
/// only a [safe](safe_to_repeat) one is sent again.
fn is_stale(e: &HeadError) -> bool {
    e.received.is_empty()
        && matches!(
            e.error,
            NetError::NoResponse | NetError::Io(_) | NetError::Frame(FrameError::Io(_))
        )
}

/// One request/response through hooks and upstream.
#[allow(clippy::too_many_arguments)]
async fn exchange_h1(
    shared: &Shared,
    ctx: &ExchangeContext,
    client: &mut BufConn<BoxIo>,
    slot: &mut Option<Connection>,
    request: HttpMessage,
    mut pending: Option<BodyReader>,
    started: SystemTime,
) -> Flow {
    let t0 = Instant::now();
    let cfg = &shared.config;
    let mut rec = ProxyExchange {
        id: ctx.id,
        started,
        client_addr: ctx.client_addr,
        target: ctx.target.clone(),
        client_protocol: Protocol::Http1,
        upstream_protocol: None,
        client_tls: ctx.client_tls,
        request: request.clone(),
        response: None,
        outcome: ExchangeOutcome::Completed,
        timings: Timings::default(),
        tls: None,
        request_truncated: pending.is_some(),
        response_truncated: false,
        listener_port: shared.listener_tag(),
        request_original: None,
        rewritten_by: Vec::new(),
        wire: WireFacts::default(),
    };

    // MR: match and replace, before scope and the intercept hold, so a
    // held request shows the rewrite; history keeps what the client sent.
    let (request, rewritten_ctx) = match shared.rewrite(ctx, &request, pending.is_some()) {
        Some(rw) => {
            rec.request_original = Some(request);
            rec.request = rw.request.clone();
            rec.rewritten_by.clone_from(&rw.rules);
            let ctx = ExchangeContext {
                rewritten_by: rw.rules,
                ..ctx.clone()
            };
            (rw.request, Some(ctx))
        }
        None => (request, None),
    };
    let ctx = rewritten_ctx.as_ref().unwrap_or(ctx);
    // The client's own framing (before any rewrite) decides whether its
    // connection can be reused.
    let received_ambiguous = h1::framing_is_ambiguous(rec.received());

    // Hooks only see fully buffered requests.
    let hook_started = Instant::now();
    let request = if pending.is_none() {
        let Some(decision) =
            await_hook(shared, client, shared.hooks.on_request(ctx, request)).await
        else {
            tracing::debug!(id = %ctx.id, "client gone while the request hook was pending");
            // Still history (CQ-5): a request held until its client gave up
            // used to leave no trace at all. Not on shutdown.
            if !shared.cancel.is_cancelled() {
                shared.emit_error(client_gone(ctx, &rec.request));
            }
            return Flow::Close;
        };
        match decision {
            RequestDecision::Forward(m) => m,
            RequestDecision::Drop => {
                rec.outcome = ExchangeOutcome::RequestDropped;
                shared.emit_exchange(rec);
                return Flow::Close;
            }
            RequestDecision::Respond(resp) => {
                let method = rec.request.method().unwrap_or(b"GET").to_vec();
                let ok = client.write_all(resp.as_bytes()).await.is_ok();
                let close = !ok
                    || received_ambiguous
                    || h1::framing_is_ambiguous(&resp)
                    || !h1::response_body_matches_framing(&resp, &method)
                    || closes_after(&rec.request, &resp, &method);
                rec.outcome = ExchangeOutcome::RespondedByHook;
                rec.response = Some(resp);
                shared.emit_exchange(rec);
                return if close { Flow::Close } else { Flow::KeepAlive };
            }
        }
    } else {
        request
    };
    let request = strip_ws_deflate(shared, ctx, request);
    // Framing peers may resolve differently (or a hook edit that no longer
    // matches its own head) poisons both connections for later exchanges.
    let request_ambiguous = received_ambiguous
        || h1::framing_is_ambiguous(&rec.request)
        || h1::framing_is_ambiguous(&request)
        || (pending.is_none() && !h1::request_body_matches_framing(&request));
    rec.request = request.clone();
    let method = request.method().unwrap_or(b"GET").to_vec();
    // From here the request is on its way (CQ-5): held, or slow, it is
    // announced as pending; every return below reports its end, or the
    // mark does when it is dropped.
    rec.wire.via = shared.client.via_label(&ctx.target);
    let _upstream = shared.went_upstream(&rec, hook_started.elapsed());

    let (mut conn, head) = loop {
        let mut idle = slot
            .take()
            .filter(|c| c.target() == &ctx.target && c.is_reusable() && c.carries(&request));
        // A connection the server has closed (or written to unasked) since
        // the last answer is replaced before anything is sent on it.
        if let Some(Wire::H1(up)) = idle.as_mut().map(|c| &mut c.wire) {
            if !up.is_quiet().await {
                idle = None;
            }
        }
        let reused = idle.is_some();
        let mut conn = match idle {
            Some(c) => c,
            None => match shared
                .client
                .connect_for(&ctx.target, &request, false)
                .await
            {
                Ok(c) => c,
                Err(e) => {
                    let mut event = upstream_error(ctx, &request, &e);
                    event.wire = rec.wire;
                    event.request_truncated = rec.request_truncated;
                    fail_with(shared, client, event, Some(&e)).await;
                    return Flow::Close;
                }
            },
        };
        let sent = send_request_h1(
            &mut conn,
            client,
            &request,
            pending.as_mut(),
            cfg.max_head,
            &cfg.client.watch,
        );
        match sent.await {
            Ok(head) => break (conn, head),
            Err(SendFail::Upstream(e))
                if reused && pending.is_none() && safe_to_repeat(&method) && is_stale(&e) =>
            {
                tracing::debug!(error = %e.error, "stale upstream connection; sending again");
                rec.wire.resent = true;
                continue;
            }
            Err(SendFail::Upstream(e)) => {
                let mut event = upstream_error(ctx, &request, &e.error);
                event.wire = rec.wire;
                event.request_truncated = rec.request_truncated;
                event.response = as_received(e.received);
                fail_with(shared, client, event, Some(&e.error)).await;
                return Flow::Close;
            }
            Err(SendFail::Client(e)) => {
                tracing::debug!(error = %e, "client failed while streaming request body");
                let mut event = not_relayed(ctx, &request, shared);
                event.message = format!("{}: the client broke off its request: {e}", ctx.target);
                event.wire = rec.wire;
                event.request_truncated = true;
                shared.emit_error(event);
                return Flow::Close;
            }
        }
    };
    let (connect, tls_time) = conn.take_fresh_timings();
    rec.upstream_protocol = Some(Protocol::Http1);
    rec.wire.via = conn.via();
    rec.tls = conn.tls().cloned();
    rec.wire.note_tls(rec.tls.as_ref());
    rec.timings = Timings {
        connect,
        tls: tls_time,
        ttfb: Some(head.ttfb),
        total: t0.elapsed(),
    };

    if head.head.status_code() == Some(101) {
        // A `101` is only valid in answer to an `Upgrade` request (RFC 9110
        // §15.2.2). Honouring an unsolicited one would turn the rest of the
        // client connection into a blind tunnel: later requests would reach
        // the server unrecorded and past intercept and scope.
        if h1::header_tokens(&request, "upgrade").is_empty() {
            let e = NetError::Frame(FrameError::MalformedHead(
                "101 Switching Protocols to a request without Upgrade",
            ));
            let mut event = upstream_error(ctx, &request, &e);
            event.wire = rec.wire;
            event.response = Some(head.head);
            fail_with(shared, client, event, Some(&e)).await;
            return Flow::Close;
        }
        if client.write_all(head.head.as_bytes()).await.is_err() {
            rec.response = Some(head.head);
            shared.emit_exchange(rec);
            return Flow::Close;
        }
        let decision = shared.hooks.on_upgrade(ctx, &request, &head.head);
        let setup = (decision == UpgradeDecision::WebSocket
            && shared.config.websocket.enabled
            && is_websocket_upgrade(&request, &head.head))
        .then(|| Box::new(WsSetup::new(ctx.clone(), &request, &head.head)));
        rec.response = Some(head.head);
        rec.outcome = ExchangeOutcome::Upgraded;
        // Emitted before the relay starts, so history has the upgrade row
        // before any of its messages.
        shared.emit_exchange(rec);
        return Flow::Upgrade(Box::new(conn), setup);
    }

    let was_reusable = conn.is_reusable();
    let Wire::H1(up) = &mut conn.wire else {
        return Flow::Close;
    };
    let mut reader = BodyReader::new(head.framing, cfg.max_head);
    let mut raw = BytesMut::from(head.head.as_bytes());
    // Held until this exchange is over.
    let mut charge = shared.body_budget.open();
    let fits = |n| n <= cfg.max_body && charge.covers(n, 1);
    let complete = match h1::read_body_into(up, &mut reader, fits, &mut raw).await {
        Ok(complete) => complete,
        Err(e) => {
            // Cut short or misframed: recorded as far as it came.
            raw.extend_from_slice(tail_of(up.buffer()));
            let e = NetError::Frame(e);
            let mut event = upstream_error(ctx, &request, &e);
            event.wire = rec.wire;
            event.request_truncated = rec.request_truncated;
            event.response = as_received(raw.freeze());
            fail_with(shared, client, event, Some(&e)).await;
            return Flow::Close;
        }
    };
    let response_ambiguous = h1::framing_is_ambiguous(&head.head);
    // Bytes left over after the response are not ours to interpret: they
    // would be served as the answer to the next request.
    let upstream_reusable = was_reusable
        && complete
        && up.buffer().is_empty()
        && head.framing != Framing::UntilClose
        && !request_ambiguous
        && !response_ambiguous
        && !h1::wants_close(&request)
        && !h1::wants_close(&head.head);

    let upstream_raw = raw.freeze();
    let response = HttpMessage::response(upstream_raw.clone());
    // Set when a hook replaced the response with one whose body does not
    // match its own head: the client would frame it differently, so the
    // connection must not carry another exchange.
    let mut response_misframed = false;
    let final_response = if complete {
        let hook = shared.hooks.on_response(ctx, &request, response);
        let Some(decision) = await_hook(shared, client, hook).await else {
            tracing::debug!(id = %ctx.id, "client gone while the response hook was pending");
            let mut event = not_relayed(ctx, &request, shared);
            event.wire = rec.wire;
            event.request_truncated = rec.request_truncated;
            event.response = as_received(upstream_raw);
            shared.emit_error(event);
            return Flow::Close;
        };
        match decision {
            ResponseDecision::Drop => {
                rec.outcome = ExchangeOutcome::ResponseDropped;
                rec.timings.total = t0.elapsed();
                shared.emit_exchange(rec);
                return Flow::Close;
            }
            ResponseDecision::Forward(resp) => {
                response_misframed = resp.as_bytes() != &upstream_raw[..]
                    && !h1::response_body_matches_framing(&resp, &method);
                if client.write_all(resp.as_bytes()).await.is_err() {
                    // The client is gone, the answer is in hand: the
                    // exchange keeps it (QA-CQ4-11).
                    rec.response = Some(resp);
                    rec.timings.total = t0.elapsed();
                    shared.emit_exchange(rec);
                    return Flow::Close;
                }
                resp
            }
        }
    } else {
        // Too large to buffer: send what we have, then relay the rest.
        shared.hooks.on_response_streamed(ctx, &request, &response);
        if let Err(e) = relay_rest(client, up, &mut reader, response.as_bytes()).await {
            tracing::debug!(error = %e, "streaming response failed");
            rec.response = Some(response);
            rec.response_truncated = true;
            shared.emit_exchange(rec);
            return Flow::Close;
        }
        rec.response_truncated = true;
        response
    };
    rec.timings.total = t0.elapsed();
    let close = request_ambiguous
        || response_ambiguous
        || response_misframed
        || h1::framing_is_ambiguous(&final_response)
        || closes_after(&request, &final_response, &method);
    rec.response = Some(final_response);
    shared.emit_exchange(rec);
    if upstream_reusable {
        *slot = Some(conn);
    }
    if close {
        client.shutdown().await;
        Flow::Close
    } else {
        Flow::KeepAlive
    }
}

/// The handshake request with its compression offer removed when the
/// hooks ask for it (WebSocket interception; see [`crate::websocket`]).
fn strip_ws_deflate(shared: &Shared, ctx: &ExchangeContext, request: HttpMessage) -> HttpMessage {
    let websocket = h1::header_tokens(&request, "upgrade")
        .iter()
        .any(|t| t == b"websocket");
    if !websocket
        || !shared.config.websocket.enabled
        || !shared.hooks.ws_strip_deflate(ctx, &request)
    {
        return request;
    }
    deflate::strip_deflate_offer(&request).unwrap_or(request)
}

/// Awaits a hook unless the client goes away or the proxy shuts down first.
///
/// Losing the race drops the hook future, which is how a request parked in
/// the intercept queue learns that nobody is waiting for it any more. A hook
/// that is already ready always wins (`biased`), so a client that half-closes
/// after sending its request is still served by pass-through hooks.
async fn await_hook<T>(
    shared: &Shared,
    client: &mut BufConn<BoxIo>,
    hook: impl Future<Output = T>,
) -> Option<T> {
    tokio::select! {
        biased;
        decision = hook => Some(decision),
        _ = shared.cancel.cancelled() => None,
        _ = client_closed(client, shared.config.max_head) => None,
    }
}

/// Resolves once the client closes its side or the socket fails. Bytes that
/// arrive meanwhile (pipelined requests) stay buffered for the next read;
/// past `limit` buffered bytes it stops reading and never resolves.
async fn client_closed(client: &mut BufConn<BoxIo>, limit: usize) {
    loop {
        if client.buffer().len() > limit {
            return std::future::pending().await;
        }
        match client.fill().await {
            Ok(0) => return,
            Ok(_) => {}
            // Idle is not gone: a parked item may wait far longer than the
            // per-read timeout.
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {}
            Err(_) => return,
        }
    }
}

/// Writes `prefix` to the client, then relays the rest of the body.
async fn relay_rest(
    client: &mut BufConn<BoxIo>,
    up: &mut BufConn<BoxIo>,
    reader: &mut BodyReader,
    prefix: &[u8],
) -> Result<(), FrameError> {
    client.write_unflushed(prefix).await?;
    while let Some(piece) = reader.next(up).await? {
        client.write_unflushed(&piece.raw).await?;
    }
    client.flush().await?;
    Ok(())
}

/// Relays raw bytes both ways (after flushing anything already buffered).
async fn tunnel(shared: &Shared, client: BufConn<BoxIo>, upstream: BufConn<BoxIo>) {
    let (mut a, a_buf) = client.into_parts();
    let (mut b, b_buf) = upstream.into_parts();
    if !a_buf.is_empty() && b.write_all(&a_buf).await.is_err() {
        return;
    }
    if !b_buf.is_empty() && a.write_all(&b_buf).await.is_err() {
        return;
    }
    tokio::select! {
        _ = shared.cancel.cancelled() => {}
        r = tokio::io::copy_bidirectional(&mut a, &mut b) => {
            if let Err(e) = r {
                tracing::debug!(error = %e, "tunnel closed with error");
            }
        }
    }
}

/// Handles a `CONNECT`: reply 200, then intercept TLS, serve plaintext
/// HTTP, or tunnel raw.
///
/// Scope is decided first, from the authority alone. Out of scope dials
/// the upstream at once and relays blind. In scope, the upstream is not
/// dialled up front, because a TLS tunnel (the common case) is intercepted
/// over its own upstream TLS connection. The client gets a short grace to
/// speak first (TLS and HTTP clients send at once). After that the upstream
/// is dialled, and whichever side speaks first decides: a server greeting
/// (SMTP, FTP, IMAP, MySQL…) means a raw tunnel. See [`open_tunnel`].
async fn handle_connect(
    shared: &Arc<Shared>,
    mut client: BufConn<BoxIo>,
    peer: SocketAddr,
    head: HttpMessage,
) {
    let authority = head
        .request_line()
        .and_then(|l| l.authority.or(l.target))
        .map(|s| head.span_bytes(s).to_vec())
        .unwrap_or_default();
    let Some((host, port)) = parse_authority(&authority, 443) else {
        let err = ProxyErrorEvent {
            request: Some(head),
            ..client_error(
                peer,
                ProxyErrorKind::BadRequest,
                "invalid CONNECT authority".into(),
            )
        };
        fail(shared, &mut client, err).await;
        return;
    };
    // Tunnelling into our own listener would only nest proxy connections
    // (each hop holding two sockets) for as long as the client keeps going.
    if is_self(shared, &host, port) {
        let err = ProxyErrorEvent {
            request: Some(head),
            ..client_error(
                peer,
                ProxyErrorKind::BadRequest,
                "refusing to CONNECT to the proxy itself".into(),
            )
        };
        fail(shared, &mut client, err).await;
        return;
    }
    // A CONNECT has no body, but a client may pipeline the TLS hello right
    // behind it; that stays in the buffer.
    let mut decision = shared.hooks.on_connect(&ConnectContext {
        client_addr: peer,
        host: host.clone(),
        port,
    });
    // A no-tunnel listener (Q10) never relays blind, whatever the hooks say.
    if shared.config.no_tunnel && decision == ConnectDecision::Tunnel {
        decision = ConnectDecision::Refuse;
    }
    // L11b: the private ffuf recorder refuses off-origin / out-of-scope
    // CONNECTs. Answer 403 and close, forwarding nothing either way (a raw
    // tunnel would relay the bytes, TLS or not).
    if decision == ConnectDecision::Refuse {
        let err = ProxyErrorEvent {
            request: Some(head),
            ..client_error(
                peer,
                ProxyErrorKind::Refused,
                format!("refusing to tunnel to {host}:{port}"),
            )
        };
        fail(shared, &mut client, err).await;
        return;
    }
    if client
        .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
        .await
        .is_err()
    {
        return;
    }
    // Scope was decided above, before any tunnel byte: out of scope is a raw
    // tunnel whatever it carries, so dial at once (server-first protocols
    // get their greeting through immediately).
    if decision == ConnectDecision::Tunnel {
        raw_tunnel(shared, client, peer, host, port).await;
        return;
    }
    let target = Target::new(Scheme::Http, host.clone(), port);
    let mut upstream = None;
    let opened = tokio::select! {
        _ = shared.cancel.cancelled() => return,
        r = tokio::time::timeout(
            shared.config.idle_timeout,
            open_tunnel(shared, &mut client, &mut upstream, &target, peer),
        ) => r,
    };
    // Nobody finished saying anything within the idle timeout: a partial
    // line goes on raw (as the sniffer always did), silence ends it.
    let opening = opened.unwrap_or(if client.buffer().is_empty() {
        Opening::Gone
    } else {
        Opening::Raw
    });
    match opening {
        Opening::Gone => {}
        Opening::Tls => intercept_tls(shared, client, peer, host, port).await,
        // Browsers tunnel `ws://` through CONNECT: serve it like an
        // intercepted tunnel, minus the TLS. A connection dialled while
        // waiting serves the first request.
        Opening::Http => {
            let _ = serve_h1(shared, client, peer, Mode::Mitm(target), upstream).await;
        }
        // A no-tunnel listener (Q10) reads every byte it relays: anything
        // that is neither TLS nor HTTP is refused, never passed through.
        Opening::Raw if shared.config.no_tunnel => {
            shared.emit_error(client_error(
                peer,
                ProxyErrorKind::Refused,
                format!("refusing a raw tunnel to {host}:{port}"),
            ));
        }
        Opening::Raw => match upstream {
            Some(Connection {
                wire: Wire::H1(up), ..
            }) => tunnel(shared, client, up).await,
            _ => raw_tunnel(shared, client, peer, host, port).await,
        },
    }
}

/// How long an intercepted `CONNECT` tunnel waits for the client to speak
/// before dialling the upstream to see whether the server speaks first
/// (SMTP, FTP, IMAP, MySQL greetings). TLS and HTTP clients send at once,
/// so the common case never opens a connection only to throw it away.
const CLIENT_FIRST_GRACE: Duration = Duration::from_millis(150);

/// What an intercepted `CONNECT` tunnel turned out to carry.
#[derive(Debug, PartialEq, Eq)]
enum Opening {
    /// A TLS ClientHello: intercept.
    Tls,
    /// A plaintext HTTP/1 request line: serve as HTTP.
    Http,
    /// Anything else, or the server spoke first: relay bytes untouched.
    Raw,
    /// The client left (or a side failed) before anything was decided.
    Gone,
}

/// The upstream's byte stream, if it is an HTTP/1 wire.
fn h1_wire(conn: &mut Connection) -> Option<&mut BufConn<BoxIo>> {
    match &mut conn.wire {
        Wire::H1(up) => Some(up),
        _ => None,
    }
}

/// Decides what a `CONNECT` tunnel carries from whichever side speaks
/// first. The client gets [`CLIENT_FIRST_GRACE`] alone; then the upstream
/// is dialled into `upstream`, and its first byte (or EOF) means a
/// server-first protocol, so the tunnel goes raw. Client bytes are
/// classified as they arrive: `0x16` is TLS, a full request line is HTTP
/// (see [`http1_request_line`]), anything else is raw.
///
/// Every read lands in a connection buffer and reads are cancel-safe, so
/// whatever either side said is still there, in order, for the tunnel,
/// the TLS acceptor or the HTTP server that takes over.
async fn open_tunnel(
    shared: &Shared,
    client: &mut BufConn<BoxIo>,
    upstream: &mut Option<Connection>,
    target: &Target,
    peer: SocketAddr,
) -> Opening {
    let max_line = shared.config.max_head;
    let dial_at = tokio::time::Instant::now() + CLIENT_FIRST_GRACE;
    loop {
        if let Some(&first) = client.buffer().first() {
            if first == 0x16 {
                return Opening::Tls;
            }
            match http1_request_line(client.buffer(), max_line) {
                Sniff::Http1 => return Opening::Http,
                Sniff::Other => return Opening::Raw,
                Sniff::More => {}
            }
        }
        let read = match upstream.as_mut() {
            Some(conn) => {
                let Some(up) = h1_wire(conn) else {
                    return Opening::Gone;
                };
                tokio::select! {
                    r = client.fill() => r,
                    r = up.fill() => {
                        // The server spoke (or hung up) before the client
                        // finished: not client-initiated HTTP.
                        return match r {
                            Ok(_) => Opening::Raw,
                            Err(_) => Opening::Gone,
                        };
                    }
                }
            }
            None => {
                // A no-tunnel listener (Q10) never dials before the client
                // speaks: server-first protocols are not relayed there, and
                // a refused host must never be reached.
                let no_tunnel = shared.config.no_tunnel;
                let dial = tokio::select! {
                    r = client.fill() => Some(r),
                    () = tokio::time::sleep_until(dial_at), if !no_tunnel => None,
                };
                match dial {
                    Some(r) => r,
                    None => {
                        match shared.client.connect_raw(target).await {
                            Ok(conn) => *upstream = Some(conn),
                            Err(e) => {
                                shared.emit_error(tunnel_error(peer, target, &e));
                                return Opening::Gone;
                            }
                        }
                        continue;
                    }
                }
            }
        };
        if !matches!(read, Ok(n) if n > 0) {
            // The client is done talking: what it said (and anything the
            // server has to say) goes through untouched.
            return if client.buffer().is_empty() && upstream.is_none() {
                Opening::Gone
            } else {
                Opening::Raw
            };
        }
    }
}

/// The event for a tunnel whose upstream could not be reached.
fn tunnel_error(peer: SocketAddr, target: &Target, e: &NetError) -> ProxyErrorEvent {
    ProxyErrorEvent {
        id: None,
        client_addr: Some(peer),
        target: Some(target.clone()),
        request: None,
        request_truncated: false,
        response: None,
        kind: ProxyErrorKind::from_net(e),
        message: format!("tunnel: {e}"),
        wire: WireFacts::default(),
    }
}

/// Longest method token [`http1_request_line`] accepts.
const MAX_SNIFF_METHOD: usize = 24;

/// What the start of a tunnel's bytes says about HTTP/1.
#[derive(Debug, PartialEq, Eq)]
enum Sniff {
    /// A complete `METHOD SP target SP HTTP/1.x` line (CRLF or LF).
    Http1,
    /// Not an HTTP/1 request line.
    Other,
    /// Consistent with one so far; read more.
    More,
}

/// Classifies `buf` as the start of an HTTP/1 request or not. The whole
/// request line is required, not just a method-like token: client-first
/// protocols such as IRC (`NICK x`), Redis inline commands (`SET k v`) or
/// h2c prior knowledge (`PRI * HTTP/2.0`) also open with an upper-case
/// word and a space, and must stay raw tunnels.
fn http1_request_line(buf: &[u8], max_line: usize) -> Sniff {
    let token = buf.iter().take_while(|b| b.is_ascii_uppercase()).count();
    match buf.get(token) {
        Some(b' ') if token > 0 => {}
        None if token < MAX_SNIFF_METHOD => return Sniff::More,
        _ => return Sniff::Other,
    }
    let Some(eol) = buf.iter().position(|&b| b == b'\n') else {
        return if buf.len() >= max_line {
            Sniff::Other
        } else {
            Sniff::More
        };
    };
    let line = buf.get(..eol).unwrap_or_default();
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    let mut parts = line.split(|&b| b == b' ');
    let (Some(_method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Sniff::Other;
    };
    let version_ok = version.len() == 8
        && version.starts_with(b"HTTP/1.")
        && version.last().is_some_and(u8::is_ascii_digit);
    if !target.is_empty() && version_ok {
        Sniff::Http1
    } else {
        Sniff::Other
    }
}

async fn raw_tunnel(
    shared: &Shared,
    client: BufConn<BoxIo>,
    peer: SocketAddr,
    host: String,
    port: u16,
) {
    let target = Target::new(Scheme::Http, host, port);
    match shared.client.connect_raw(&target).await {
        Ok(conn) => {
            if let Wire::H1(up) = conn.wire {
                tunnel(shared, client, up).await;
            }
        }
        Err(e) => shared.emit_error(tunnel_error(peer, &target, &e)),
    }
}

async fn intercept_tls(
    shared: &Arc<Shared>,
    client: BufConn<BoxIo>,
    peer: SocketAddr,
    host: String,
    port: u16,
) {
    let idle = shared.config.idle_timeout;
    let tls_error = |kind, message: String| ProxyErrorEvent {
        id: None,
        client_addr: Some(peer),
        target: Some(Target::new(Scheme::Https, host.clone(), port)),
        request: None,
        request_truncated: false,
        response: None,
        kind,
        message,
        wire: WireFacts::default(),
    };
    let (io, buffered) = client.into_parts();
    let acceptor = LazyConfigAcceptor::new(
        rustls::server::Acceptor::default(),
        Rewind::new(buffered, io),
    );
    let start = match tokio::time::timeout(idle, acceptor).await {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => {
            shared.emit_error(tls_error(
                ProxyErrorKind::ClientTls,
                format!("invalid ClientHello: {e}"),
            ));
            return;
        }
        Err(_) => return,
    };
    let sni = start.client_hello().server_name().map(str::to_owned);
    // Prefer the name the client will verify (SNI); fall back to the CONNECT
    // host (always the case for IP literals without SNI).
    let leaf = match sni.as_deref().map(|s| shared.ca.leaf_for(s)) {
        Some(Ok(leaf)) => Ok(leaf),
        _ => shared.ca.leaf_for(&host),
    };
    let leaf = match leaf {
        Ok(l) => l,
        Err(CertError::CaExpired { not_after }) => {
            shared.emit_error(tls_error(
                ProxyErrorKind::CaExpired,
                format!(
                    "the hexe CA certificate expired on {not_after}; regenerate it and re-install \
                     it in the browser to intercept HTTPS"
                ),
            ));
            return;
        }
        Err(e) => {
            shared.emit_error(tls_error(
                ProxyErrorKind::Certificate,
                format!("cannot mint a certificate for {host}: {e}"),
            ));
            return;
        }
    };
    let alpn: &[&[u8]] = if shared.config.http2 {
        &[ALPN_H2, ALPN_HTTP11]
    } else {
        &[ALPN_HTTP11]
    };
    let server_cfg = match tls::server_config(&leaf, alpn) {
        Ok(c) => Arc::new(c),
        Err(e) => {
            shared.emit_error(tls_error(ProxyErrorKind::Certificate, e.to_string()));
            return;
        }
    };
    let stream = match tokio::time::timeout(idle, start.into_stream(server_cfg)).await {
        Ok(Ok(s)) => s,
        Ok(Err(e)) => {
            shared.emit_error(tls_error(
                ProxyErrorKind::ClientTls,
                format!("client TLS handshake failed (does it trust the hexe CA?): {e}"),
            ));
            return;
        }
        Err(_) => return,
    };
    let is_h2 = stream.get_ref().1.alpn_protocol() == Some(ALPN_H2);
    let target = mitm_target(&host, port, sni.as_deref());
    let io: BoxIo = Box::new(stream);
    if is_h2 {
        h2srv::serve(shared.clone(), io, peer, target).await;
    } else {
        let conn = BufConn::new(io, Some(idle));
        // CONNECT is refused inside a tunnel, so this never hands back.
        let _ = serve_h1(shared, conn, peer, Mode::Mitm(target), None).await;
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const MAX_LINE: usize = 256;

    proptest! {
        #[test]
        fn sniffing_hostile_bytes_never_panics(
            buf in proptest::collection::vec(any::<u8>(), 0..300),
        ) {
            let verdict = http1_request_line(&buf, MAX_LINE);
            // It may only ask for more while there is room for more.
            prop_assert!(verdict != Sniff::More || buf.len() < MAX_LINE);
        }

        /// However a request line is cut into reads, no part of it is taken
        /// for another protocol.
        #[test]
        fn a_split_request_line_is_never_called_raw(
            method in "[A-Z]{1,23}",
            target in "/[!-~]{0,40}",
            cr in any::<bool>(),
        ) {
            let end = if cr { "\r\n" } else { "\n" };
            let line = format!("{method} {target} HTTP/1.1{end}");
            for n in 0..line.len() {
                prop_assert_eq!(http1_request_line(&line.as_bytes()[..n], MAX_LINE), Sniff::More);
            }
            prop_assert_eq!(http1_request_line(line.as_bytes(), MAX_LINE), Sniff::Http1);
        }
    }
}
