//! The demo shop's listener: loopback only, HTTP/1.1 keep-alive, capped.
//!
//! Built on the proxy's own framing pieces ([`h1::read_head`],
//! [`BodyReader`]) — no HTTP server crate. Every request is read under the
//! [`ShopCaps`] (head and body size, a whole-request deadline on top of the
//! per-read idle timeout, a write deadline, a connection cap and a request
//! cap per connection), answered by a pure responder run under
//! [`contain::contained`] (a panic becomes a `500`, the server keeps
//! serving), and written back. Heads another parser could frame differently
//! (`Transfer-Encoding` with `Content-Length`, bare LF, obsolete folding, …)
//! are refused with `400` and the connection is closed.
//!
//! The bind address is always `127.0.0.1`; no parameter can change that.
//! [`DemoShop`] owns the accept task: cancelling its token (explicitly, via
//! a parent token, or by dropping the handle) closes the listener and every
//! connection.

use std::io;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use tokio::net::{TcpListener, TcpStream};
use tokio::task::{JoinHandle, JoinSet};
use tokio_util::sync::CancellationToken;

use super::shop::{self, Response, ShopState};
use super::DemoError;
use crate::contain;
use crate::http::HttpMessage;
use crate::net::h1::{self, BodyReader, FrameError, Framing};
use crate::net::io::BufConn;
use crate::net::{Scheme, Target};
use crate::websocket::frame::{apply_mask, encode_frame, parse_header};
use crate::websocket::Opcode;

/// The port tried first (the storyboards' `127.0.0.1:9000`).
pub const DEFAULT_PORT: u16 = 9000;

/// Ports tried after the preferred one: `port + 1 ..= port + 999`.
pub const MAX_PORT_OFFSET: u16 = 999;

/// The fixed `Date` the shop sends unless one is injected (tour-demo note §4).
pub const FIXED_DATE: &str = "Wed, 18 Nov 2026 13:46:10 GMT";

/// Produces the `Date` header value per response.
pub type DateFn = Arc<dyn Fn() -> String + Send + Sync>;

/// Answers one complete request (`port` is the shop's own).
type Responder = Arc<dyn Fn(&HttpMessage, u16) -> Response + Send + Sync>;

/// Limits that keep a local client from hanging or ballooning the shop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShopCaps {
    /// Bound on a request head (`431` beyond).
    pub max_head: usize,
    /// Bound on a request body, de-chunked or not (`413` beyond).
    pub max_body: usize,
    /// Connections served at once; more are refused with `503` and closed.
    pub max_connections: usize,
    /// Bound on one idle read (also between keep-alive requests).
    pub idle_timeout: Duration,
    /// Bound on reading one whole request (head and body), so a client that
    /// trickles bytes under the idle timeout still cannot hold a connection.
    pub request_timeout: Duration,
    /// Bound on writing one response.
    pub write_timeout: Duration,
    /// Requests served on one connection before it is closed.
    pub max_requests_per_connection: usize,
}

impl Default for ShopCaps {
    fn default() -> Self {
        Self {
            max_head: 16 * 1024,
            max_body: 64 * 1024,
            max_connections: 32,
            idle_timeout: Duration::from_secs(10),
            request_timeout: Duration::from_secs(10),
            write_timeout: Duration::from_secs(10),
            max_requests_per_connection: 1000,
        }
    }
}

/// How to start the shop. There is deliberately no address field: the shop
/// binds `127.0.0.1` only.
#[derive(Clone)]
pub struct ShopConfig {
    /// The port tried first; then `+1 ..= +999` ([`MAX_PORT_OFFSET`]).
    /// `0` asks the OS for any free port (one try).
    pub preferred_port: u16,
    /// Connection and request limits.
    pub caps: ShopCaps,
    /// The `Date` header source; `None` sends [`FIXED_DATE`].
    pub date: Option<DateFn>,
    /// A parent shutdown token (e.g. the engine's): cancelling it stops the
    /// shop as [`DemoShop::stop`] does.
    pub shutdown: Option<CancellationToken>,
}

impl Default for ShopConfig {
    fn default() -> Self {
        Self {
            preferred_port: DEFAULT_PORT,
            caps: ShopCaps::default(),
            date: None,
            shutdown: None,
        }
    }
}

impl std::fmt::Debug for ShopConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShopConfig")
            .field("preferred_port", &self.preferred_port)
            .field("caps", &self.caps)
            .field("date", &self.date.as_ref().map(|_| "<fn>"))
            .field("shutdown", &self.shutdown)
            .finish()
    }
}

/// A running demo shop. Dropping it stops the shop.
#[derive(Debug)]
pub struct DemoShop {
    addr: SocketAddr,
    token: CancellationToken,
    task: Option<JoinHandle<()>>,
    state: Arc<Mutex<ShopState>>,
}

impl DemoShop {
    /// Binds the shop on `127.0.0.1` (preferred port, then `+n` up to
    /// `+999`) and starts serving. Must be called inside a tokio runtime.
    pub fn start(config: ShopConfig) -> Result<Self, DemoError> {
        let state = Arc::new(Mutex::new(ShopState::new()));
        let shop_state = state.clone();
        let responder: Responder = Arc::new(move |msg, port| {
            let mut guard = lock(&shop_state);
            shop::respond(msg, &mut guard, port)
        });
        let mut shop = start_with(&config, responder, bind_std)?;
        shop.state = state;
        Ok(shop)
    }

    /// The bound address (always loopback).
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// `http://127.0.0.1:<port>` — the origin for the scope rule.
    pub fn origin(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// The shop as a client [`Target`].
    pub fn target(&self) -> Target {
        Target::new(Scheme::Http, self.addr.ip().to_string(), self.addr.port())
    }

    /// Forgets every session and token (a fresh shop, same port).
    pub fn reset(&self) {
        lock(&self.state).reset();
    }

    /// A token that stops the shop when cancelled.
    pub fn shutdown_token(&self) -> CancellationToken {
        self.token.clone()
    }

    /// Stops the shop and waits until the listener and every connection
    /// are closed.
    pub async fn stop(mut self) {
        self.token.cancel();
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for DemoShop {
    fn drop(&mut self) {
        self.token.cancel();
        if let Some(task) = self.task.take() {
            // Aborting drops the accept loop's JoinSet, which aborts every
            // connection task; the listener closes with the task.
            task.abort();
        }
    }
}

/// Locks the shop state; a poisoned lock (a panic elsewhere while held) is
/// taken over, since the state stays usable and resettable.
fn lock(state: &Mutex<ShopState>) -> MutexGuard<'_, ShopState> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}

fn bind_std(addr: SocketAddrV4) -> io::Result<std::net::TcpListener> {
    std::net::TcpListener::bind(addr)
}

/// Tries `127.0.0.1:preferred`, then `+1 ..= +999` while the port is taken
/// (or refused to this user), with `bind`. Any other bind error ends the
/// search with that reason. Every address passed to `bind` is loopback.
pub(crate) fn bind_first_free<T>(
    preferred: u16,
    mut bind: impl FnMut(SocketAddrV4) -> io::Result<T>,
) -> Result<T, DemoError> {
    let last = if preferred == 0 {
        0
    } else {
        preferred.saturating_add(MAX_PORT_OFFSET)
    };
    let mut port = preferred;
    loop {
        match bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)) {
            Ok(l) => return Ok(l),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied
                ) && port < last => {}
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied
                ) =>
            {
                return Err(DemoError::NoFreePort {
                    first: preferred,
                    last,
                })
            }
            Err(source) => return Err(DemoError::Bind { port, source }),
        }
        port += 1;
    }
}

/// Starts a server with `responder`, binding through `bind`.
fn start_with(
    config: &ShopConfig,
    responder: Responder,
    bind: impl FnMut(SocketAddrV4) -> io::Result<std::net::TcpListener>,
) -> Result<DemoShop, DemoError> {
    let runtime = tokio::runtime::Handle::try_current().map_err(|_| DemoError::NoRuntime)?;
    let std_listener = bind_first_free(config.preferred_port, bind)?;
    let addr = std_listener
        .local_addr()
        .map_err(|source| DemoError::Bind {
            port: config.preferred_port,
            source,
        })?;
    if !addr.ip().is_loopback() {
        // Unreachable through this API; checked so it can never be served.
        return Err(DemoError::NotLoopback(addr));
    }
    std_listener
        .set_nonblocking(true)
        .map_err(|source| DemoError::Bind {
            port: addr.port(),
            source,
        })?;
    let listener = {
        let _enter = runtime.enter();
        TcpListener::from_std(std_listener).map_err(|source| DemoError::Bind {
            port: addr.port(),
            source,
        })?
    };
    let token = config
        .shutdown
        .as_ref()
        .map(CancellationToken::child_token)
        .unwrap_or_default();
    let date = config
        .date
        .clone()
        .unwrap_or_else(|| Arc::new(|| FIXED_DATE.to_owned()));
    let ctx = Arc::new(ConnCtx {
        caps: config.caps,
        port: addr.port(),
        responder,
        date,
        token: token.clone(),
    });
    let task = runtime.spawn(accept_loop(listener, ctx));
    Ok(DemoShop {
        addr,
        token,
        task: Some(task),
        state: Arc::new(Mutex::new(ShopState::new())),
    })
}

/// What every connection task shares.
struct ConnCtx {
    caps: ShopCaps,
    port: u16,
    responder: Responder,
    date: DateFn,
    token: CancellationToken,
}

/// The answer beyond the connection cap: one short static write, and
/// hardened like every other response (`nosniff`, the CSP).
fn busy() -> Vec<u8> {
    format!(
        "HTTP/1.1 503 Service Unavailable\r\nServer: {}\r\nContent-Length: 0\r\n\
X-Content-Type-Options: nosniff\r\nContent-Security-Policy: {}\r\nConnection: close\r\n\r\n",
        shop::SERVER,
        shop::CSP
    )
    .into_bytes()
}

async fn accept_loop(listener: TcpListener, ctx: Arc<ConnCtx>) {
    let mut conns: JoinSet<()> = JoinSet::new();
    loop {
        tokio::select! {
            _ = ctx.token.cancelled() => break,
            Some(_) = conns.join_next(), if !conns.is_empty() => {}
            accepted = listener.accept() => {
                let (stream, peer) = match accepted {
                    Ok(pair) => pair,
                    Err(_) => {
                        // Out of descriptors or similar: back off, keep listening.
                        tokio::time::sleep(Duration::from_millis(20)).await;
                        continue;
                    }
                };
                if !peer.ip().to_canonical().is_loopback() {
                    continue; // defence in depth: the socket is loopback-bound
                }
                while conns.try_join_next().is_some() {}
                if conns.len() >= ctx.caps.max_connections {
                    // Never waits on the client: one non-blocking write, then close.
                    let _ = stream.try_write(&busy());
                    continue;
                }
                let _ = stream.set_nodelay(true);
                let conn_ctx = ctx.clone();
                conns.spawn(async move {
                    tokio::select! {
                        _ = conn_ctx.token.cancelled() => {}
                        _ = serve_conn(stream, &conn_ctx) => {}
                    }
                });
            }
        }
    }
    drop(listener);
    conns.shutdown().await;
}

/// Why reading a request ended without one.
enum ReadEnd {
    /// The client went away (or idled out) between requests: close quietly.
    Closed,
    /// Answer this and close.
    Reply(Response),
}

fn refuse(status: u16, text: &str) -> ReadEnd {
    let title = match status {
        408 => "Request timeout",
        413 => "Request too large",
        431 => "Request head too large",
        501 => "Not implemented",
        _ => "Bad request",
    };
    ReadEnd::Reply(Response::page(status, title, text))
}

async fn serve_conn(stream: TcpStream, ctx: &ConnCtx) {
    let mut conn = BufConn::new(stream, Some(ctx.caps.idle_timeout));
    for served in 1..=ctx.caps.max_requests_per_connection.max(1) {
        let read = tokio::time::timeout(ctx.caps.request_timeout, read_request(&mut conn, ctx));
        let (msg, close_after) = match read.await {
            Ok(Ok(msg)) => {
                let close = h1::wants_close(&msg) || served >= ctx.caps.max_requests_per_connection;
                (msg, close)
            }
            Ok(Err(ReadEnd::Closed)) => return,
            Ok(Err(ReadEnd::Reply(resp))) => {
                write_response(&mut conn, ctx, &resp, false, true).await;
                return;
            }
            Err(_) => {
                // Bytes of an unfinished request: say so. Idle between
                // requests: just close.
                if !conn.buffer().is_empty() {
                    let resp = Response::page(408, "Request timeout", "The request took too long.");
                    write_response(&mut conn, ctx, &resp, false, true).await;
                }
                return;
            }
        };
        let head_only = msg.method() == Some(b"HEAD");
        let resp = match contain::contained(|| (ctx.responder)(&msg, ctx.port)) {
            Ok(resp) => resp,
            Err(why) => {
                tracing::warn!(panic = %why, "demo shop handler panicked; answered 500");
                Response::internal_error()
            }
        };
        // `426` is the chat's answer to a request that passed every check.
        if let (426, Some(key)) = (resp.status, chat_key(&msg)) {
            serve_chat(&mut conn, ctx, &key).await;
            return;
        }
        if !write_response(&mut conn, ctx, &resp, head_only, close_after).await || close_after {
            return;
        }
    }
}

/// Writes `resp`; false if the client did not take it in time.
async fn write_response(
    conn: &mut BufConn<TcpStream>,
    ctx: &ConnCtx,
    resp: &Response,
    head_only: bool,
    close: bool,
) -> bool {
    let bytes = resp.to_bytes(&(ctx.date)(), head_only, close);
    let ok = matches!(
        tokio::time::timeout(ctx.caps.write_timeout, conn.write_all(&bytes)).await,
        Ok(Ok(()))
    );
    if close {
        let _ = tokio::time::timeout(ctx.caps.write_timeout, conn.shutdown()).await;
        if ok {
            linger(conn).await;
        }
    }
    ok
}

/// The largest chat message read, and the most messages of one chat.
const CHAT_MESSAGE: usize = 4 * 1024;
const CHAT_MESSAGES: usize = 64;

/// The key of a WebSocket upgrade request.
fn chat_key(msg: &HttpMessage) -> Option<String> {
    let upgrade = h1::header_tokens(msg, "upgrade");
    if msg.method() != Some(b"GET") || !upgrade.iter().any(|t| t == b"websocket") {
        return None;
    }
    let key = msg.header_value("sec-websocket-key")?;
    (key.len() <= 64).then(|| String::from_utf8_lossy(key).into_owned())
}

/// `Sec-WebSocket-Accept` for `key` (RFC 6455 §4.2.2).
fn chat_accept(key: &str) -> String {
    use base64::Engine as _;
    use sha1::{Digest as _, Sha1};
    let mut h = Sha1::new();
    h.update(key.trim().as_bytes());
    h.update(b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    base64::engine::general_purpose::STANDARD.encode(h.finalize())
}

/// The support chat: one fixed answer per message until the customer
/// leaves. Small whole messages only; anything else ends it.
async fn serve_chat(conn: &mut BufConn<TcpStream>, ctx: &ConnCtx, key: &str) {
    let head = format!(
        "HTTP/1.1 101 Switching Protocols\r\nServer: {}\r\nDate: {}\r\nUpgrade: websocket\r\n\
Connection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
        shop::SERVER,
        (ctx.date)(),
        chat_accept(key)
    );
    let mut out = head.into_bytes();
    for _ in 0..CHAT_MESSAGES {
        let sent = tokio::time::timeout(ctx.caps.write_timeout, conn.write_all(&out)).await;
        if !matches!(sent, Ok(Ok(()))) {
            return;
        }
        let Some((opcode, payload)) = chat_message(conn).await else {
            break;
        };
        out = match opcode {
            Opcode::Text => {
                let answer = shop::chat_answer(&payload);
                encode_frame(true, 0, Opcode::Text, None, answer.as_bytes())
            }
            Opcode::Ping => encode_frame(true, 0, Opcode::Pong, None, &payload),
            Opcode::Pong => Vec::new(),
            _ => {
                let bye = encode_frame(true, 0, Opcode::Close, None, &1000u16.to_be_bytes());
                let _ = tokio::time::timeout(ctx.caps.write_timeout, conn.write_all(&bye)).await;
                break;
            }
        };
    }
    let _ = tokio::time::timeout(ctx.caps.write_timeout, conn.shutdown()).await;
}

/// One whole message from the customer, unmasked.
async fn chat_message(conn: &mut BufConn<TcpStream>) -> Option<(Opcode, Vec<u8>)> {
    loop {
        if let Some(h) = parse_header(conn.buffer()).ok()? {
            let len = usize::try_from(h.len).ok().filter(|n| *n <= CHAT_MESSAGE)?;
            let mask = h.mask.filter(|_| h.fin)?;
            let end = h.header_len + len;
            if conn.buffer().len() >= end {
                let mut payload = conn.buffer().get(h.header_len..end)?.to_vec();
                apply_mask(&mut payload, mask, 0);
                conn.discard(end);
                return Some((h.opcode, payload));
            }
        }
        match conn.fill().await {
            Ok(0) | Err(_) => return None,
            Ok(_) => {}
        }
    }
}

/// Bytes and time a closing connection may spend draining input.
const LINGER_BYTES: usize = 1024 * 1024;
const LINGER_TIME: Duration = Duration::from_secs(1);

/// Reads and drops what the client still sends, briefly, before closing:
/// closing a socket with unread input resets it, and the reset can destroy
/// the answer (a `413` or `431`) before the client has read it.
async fn linger(conn: &mut BufConn<TcpStream>) {
    let drain = async {
        let mut seen = 0usize;
        loop {
            let len = conn.buffer().len();
            conn.discard(len);
            seen = seen.saturating_add(len);
            if seen > LINGER_BYTES {
                break;
            }
            match conn.fill().await {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
        }
    };
    let _ = tokio::time::timeout(LINGER_TIME, drain).await;
}

/// Reads one complete request within the caps.
async fn read_request(
    conn: &mut BufConn<TcpStream>,
    ctx: &ConnCtx,
) -> Result<HttpMessage, ReadEnd> {
    let caps = &ctx.caps;
    let head = match h1::read_head(conn, caps.max_head, true).await {
        Ok(h) => h,
        Err(FrameError::HeadTooLarge { .. }) => {
            return Err(refuse(431, "The request head is too large."))
        }
        Err(FrameError::MalformedHead(why)) => return Err(refuse(400, why)),
        Err(_) => return Err(ReadEnd::Closed),
    };
    let head_msg = HttpMessage::request(head.clone());
    if let Err(e) = h1::validate_request_head(&head_msg) {
        return Err(refuse(400, &e.to_string()));
    }
    if h1::framing_is_ambiguous(&head_msg) {
        return Err(refuse(400, "The request's body framing is ambiguous."));
    }
    let framing = match h1::request_framing(&head_msg) {
        Ok(f) => f,
        Err(FrameError::UnsupportedTransferEncoding) => {
            return Err(refuse(501, "Only chunked transfer coding is supported."))
        }
        Err(e) => return Err(refuse(400, &e.to_string())),
    };
    if let Framing::Length(n) = framing {
        if usize::try_from(n).map_or(true, |n| n > caps.max_body) {
            return Err(refuse(413, "The request body is too large."));
        }
    }
    if framing != Framing::Empty
        && h1::header_tokens(&head_msg, "expect")
            .iter()
            .any(|t| t == b"100-continue")
    {
        let interim = b"HTTP/1.1 100 Continue\r\n\r\n";
        let sent = tokio::time::timeout(caps.write_timeout, conn.write_all(interim)).await;
        if !matches!(sent, Ok(Ok(()))) {
            return Err(ReadEnd::Closed);
        }
    }
    let mut reader = BodyReader::strict(framing, 4 * 1024);
    let mut raw = Vec::from(head.as_ref());
    let mut payload: usize = 0;
    loop {
        match reader.next(conn).await {
            Ok(Some(piece)) => {
                payload = payload.saturating_add(piece.data.len());
                // Chunk framing counts too, so many empty-extension chunks
                // cannot grow the buffer either.
                if payload > caps.max_body || raw.len() - head.len() > caps.max_body * 2 {
                    return Err(refuse(413, "The request body is too large."));
                }
                raw.extend_from_slice(&piece.raw);
            }
            Ok(None) => break,
            Err(
                e @ (FrameError::InvalidChunk(_)
                | FrameError::InvalidContentLength
                | FrameError::MalformedHead(_)),
            ) => return Err(refuse(400, &e.to_string())),
            Err(_) => return Err(ReadEnd::Closed),
        }
    }
    Ok(HttpMessage::request(raw))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use std::time::Instant;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn config() -> ShopConfig {
        ShopConfig {
            preferred_port: 0,
            ..ShopConfig::default()
        }
    }

    fn fast_caps() -> ShopCaps {
        ShopCaps {
            idle_timeout: Duration::from_millis(300),
            request_timeout: Duration::from_millis(600),
            write_timeout: Duration::from_millis(600),
            ..ShopCaps::default()
        }
    }

    /// Sends `raw` and reads until the server closes (or `limit` passes).
    async fn exchange(addr: SocketAddr, raw: &[u8], limit: Duration) -> Vec<u8> {
        let mut s = TcpStream::connect(addr).await.unwrap();
        s.write_all(raw).await.unwrap();
        let mut out = Vec::new();
        let _ = tokio::time::timeout(limit, s.read_to_end(&mut out)).await;
        out
    }

    fn statuses(bytes: &[u8]) -> Vec<String> {
        let text = String::from_utf8_lossy(bytes);
        text.match_indices("HTTP/1.1 ")
            .filter_map(|(i, _)| text.get(i + 9..i + 12).map(str::to_owned))
            .collect()
    }

    fn host(addr: SocketAddr) -> String {
        format!("Host: {addr}\r\n")
    }

    #[test]
    fn fallback_walks_up_from_the_preferred_port() {
        let mut tried = Vec::new();
        let got = bind_first_free(9000, |a| {
            tried.push(a);
            if a.port() < 9003 {
                Err(io::Error::from(io::ErrorKind::AddrInUse))
            } else {
                Ok(a.port())
            }
        })
        .unwrap();
        assert_eq!(got, 9003);
        assert_eq!(
            tried.iter().map(|a| a.port()).collect::<Vec<_>>(),
            [9000, 9001, 9002, 9003]
        );
        assert!(tried.iter().all(|a| *a.ip() == Ipv4Addr::LOCALHOST));
    }

    #[test]
    fn all_thousand_ports_taken_is_a_clear_error() {
        let mut n = 0;
        let err = bind_first_free::<()>(9000, |_| {
            n += 1;
            Err(io::Error::from(io::ErrorKind::AddrInUse))
        })
        .unwrap_err();
        assert_eq!(n, 1000);
        assert!(matches!(
            err,
            DemoError::NoFreePort {
                first: 9000,
                last: 9999
            }
        ));
        assert!(err.to_string().contains("9000") && err.to_string().contains("9999"));
        // Near the top of the range the search stops at 65535.
        let mut n = 0;
        let err = bind_first_free::<()>(65000, |_| {
            n += 1;
            Err(io::Error::from(io::ErrorKind::AddrInUse))
        })
        .unwrap_err();
        assert_eq!(n, 536);
        assert!(matches!(err, DemoError::NoFreePort { last: 65535, .. }));
        // Another failure (no loopback interface) stops at once with its reason.
        let err = bind_first_free::<()>(9000, |_| {
            Err(io::Error::from(io::ErrorKind::AddrNotAvailable))
        })
        .unwrap_err();
        assert!(matches!(err, DemoError::Bind { port: 9000, .. }));
    }

    #[tokio::test]
    async fn real_port_fallback_skips_a_taken_port() {
        let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = taken.local_addr().unwrap().port();
        let shop = DemoShop::start(ShopConfig {
            preferred_port: port,
            ..ShopConfig::default()
        });
        match shop {
            Ok(shop) => {
                assert!(shop.local_addr().port() > port);
                assert!(shop.local_addr().port() <= port.saturating_add(MAX_PORT_OFFSET));
            }
            // Only when every port above is busy, which a test box never has.
            Err(e) => panic!("fallback failed: {e}"),
        }
    }

    #[tokio::test]
    async fn binds_loopback_only() {
        let shop = DemoShop::start(config()).unwrap();
        assert!(shop.local_addr().ip().is_loopback());
        assert_eq!(shop.local_addr().ip(), Ipv4Addr::LOCALHOST);
        assert_eq!(
            shop.origin(),
            format!("http://127.0.0.1:{}", shop.local_addr().port())
        );
    }

    #[test]
    fn start_outside_a_runtime_is_an_error_not_a_panic() {
        assert!(matches!(
            DemoShop::start(config()),
            Err(DemoError::NoRuntime)
        ));
    }

    #[tokio::test]
    async fn keep_alive_and_pipelining_are_served_in_order() {
        let shop = DemoShop::start(config()).unwrap();
        let a = shop.local_addr();
        let h = host(a);
        let raw = format!(
            "GET / HTTP/1.1\r\n{h}\r\nGET /admin HTTP/1.1\r\n{h}\r\nGET /favicon.ico HTTP/1.1\r\n{h}Connection: close\r\n\r\n"
        );
        let out = exchange(a, raw.as_bytes(), Duration::from_secs(5)).await;
        assert_eq!(statuses(&out), ["200", "401", "404"]);
    }

    #[tokio::test]
    async fn a_handler_panic_is_a_500_and_the_server_keeps_serving() {
        let responder: Responder = Arc::new(|msg, _| {
            if msg.path() == Some(b"/boom") {
                panic!("handler bug");
            }
            Response::page(200, "ok", "ok")
        });
        let shop = start_with(&config(), responder, bind_std).unwrap();
        let a = shop.local_addr();
        let h = host(a);
        let raw = format!(
            "GET /boom HTTP/1.1\r\n{h}\r\nGET /fine HTTP/1.1\r\n{h}Connection: close\r\n\r\n"
        );
        let out = exchange(a, raw.as_bytes(), Duration::from_secs(5)).await;
        assert_eq!(statuses(&out), ["500", "200"]);
        let again = exchange(
            a,
            format!("GET / HTTP/1.1\r\n{h}Connection: close\r\n\r\n").as_bytes(),
            Duration::from_secs(5),
        )
        .await;
        assert_eq!(statuses(&again), ["200"]);
    }

    #[tokio::test]
    async fn oversize_head_and_body_are_refused() {
        let shop = DemoShop::start(config()).unwrap();
        let a = shop.local_addr();
        let h = host(a);
        let big_head = format!(
            "GET / HTTP/1.1\r\n{h}X-Pad: {}\r\n\r\n",
            "a".repeat(20 * 1024)
        );
        assert_eq!(
            statuses(&exchange(a, big_head.as_bytes(), Duration::from_secs(5)).await),
            ["431"]
        );
        // A never-ending head without a terminator is cut at the cap too.
        let endless = format!("GET / HTTP/1.1\r\n{h}X-Pad: {}", "a".repeat(40 * 1024));
        assert_eq!(
            statuses(&exchange(a, endless.as_bytes(), Duration::from_secs(5)).await),
            ["431"]
        );
        let big_cl = format!("POST /api/v1/cart HTTP/1.1\r\n{h}Content-Length: 99999999\r\n\r\n");
        assert_eq!(
            statuses(&exchange(a, big_cl.as_bytes(), Duration::from_secs(5)).await),
            ["413"]
        );
        let mut chunked =
            format!("POST /api/v1/cart HTTP/1.1\r\n{h}Transfer-Encoding: chunked\r\n\r\n")
                .into_bytes();
        for _ in 0..80 {
            chunked.extend_from_slice(b"400\r\n");
            chunked.extend(std::iter::repeat_n(b'x', 0x400));
            chunked.extend_from_slice(b"\r\n");
        }
        let out = exchange(a, &chunked, Duration::from_secs(5)).await;
        assert_eq!(statuses(&out), ["413"]);
        // Thousands of empty-extension chunk lines are bounded as well.
        let mut ext =
            format!("POST /api/v1/cart HTTP/1.1\r\n{h}Transfer-Encoding: chunked\r\n\r\n")
                .into_bytes();
        for _ in 0..20_000 {
            ext.extend_from_slice(b"1;e=aaaaaaaa\r\nx\r\n");
        }
        assert_eq!(
            statuses(&exchange(a, &ext, Duration::from_secs(5)).await),
            ["413"]
        );
    }

    #[tokio::test]
    async fn bad_chunking_and_smuggling_shapes_are_400_and_close() {
        let shop = DemoShop::start(config()).unwrap();
        let a = shop.local_addr();
        let h = host(a);
        for raw in [
            format!("POST /api/v1/cart HTTP/1.1\r\n{h}Transfer-Encoding: chunked\r\n\r\nzz\r\n\r\n"),
            format!("POST /api/v1/cart HTTP/1.1\r\n{h}Transfer-Encoding: chunked\r\n\r\n5\nhello\n0\n\n"),
            format!("POST /api/v1/cart HTTP/1.1\r\n{h}Transfer-Encoding: chunked\r\nContent-Length: 4\r\n\r\n0\r\n\r\n"),
            format!("POST /api/v1/cart HTTP/1.1\r\n{h}Content-Length: 4\r\nContent-Length: 5\r\n\r\nabcd"),
            format!("POST /api/v1/cart HTTP/1.1\r\n{h}Content-Length : 4\r\n\r\nabcd"),
            format!("POST /api/v1/cart HTTP/1.1\r\n{h}X-A: 1\r\n continued\r\n\r\n"),
            format!("GET / HTTP/1.1\n{h}\n"),
            format!("GET / HTTP/1.1\r\n{h}X: a\rb\r\n\r\n"),
            format!("GET / HTTP/2.0\r\n{h}\r\n"),
        ] {
            let raw = format!("{raw}GET / HTTP/1.1\r\n{h}\r\n");
            let out = exchange(a, raw.as_bytes(), Duration::from_secs(5)).await;
            assert_eq!(statuses(&out), ["400"], "{raw:?}");
        }
        let te = format!("POST /api/v1/cart HTTP/1.1\r\n{h}Transfer-Encoding: gzip\r\n\r\n");
        assert_eq!(
            statuses(&exchange(a, te.as_bytes(), Duration::from_secs(5)).await),
            ["501"]
        );
    }

    #[tokio::test]
    async fn chunked_and_expect_continue_bodies_are_read() {
        let shop = DemoShop::start(config()).unwrap();
        let a = shop.local_addr();
        let h = host(a);
        let raw = format!(
            "POST /api/v1/cart HTTP/1.1\r\n{h}Transfer-Encoding: chunked\r\nConnection: close\r\n\r\n\
5\r\n{{\"sku\r\n1d\r\n\":\"A-1001\",\"qty\":-3,\"x\":\"yy\"}}\r\n0\r\n\r\n"
        );
        let out = exchange(a, raw.as_bytes(), Duration::from_secs(5)).await;
        let text = String::from_utf8_lossy(&out);
        assert!(
            text.contains("201 Created") && text.ends_with("{\"ok\": true, \"items\": -3}"),
            "{text}"
        );
        let body = r#"{"sku":"A-1001","qty":2}"#;
        let raw = format!(
            "POST /api/v1/cart HTTP/1.1\r\n{h}Expect: 100-continue\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let out = exchange(a, raw.as_bytes(), Duration::from_secs(5)).await;
        assert_eq!(statuses(&out), ["100", "201"]);
    }

    #[tokio::test]
    async fn slow_clients_are_cut_off() {
        let shop = DemoShop::start(ShopConfig {
            caps: fast_caps(),
            ..config()
        })
        .unwrap();
        let a = shop.local_addr();
        // Trickles one byte every 100 ms: under the idle timeout, but the
        // whole-request deadline ends it.
        let (mut rd, mut wr) = TcpStream::connect(a).await.unwrap().into_split();
        const TRICKLE: &[u8] = b"GET / HTTP/1.1\r\nX-Slow: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let sent = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = Arc::clone(&sent);
        let writer = tokio::spawn(async move {
            for b in TRICKLE {
                if wr.write_all(&[*b]).await.is_err() {
                    break;
                }
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            wr
        });
        let mut out = Vec::new();
        // (These timeouts only end a hang; a loaded machine needs the room.)
        let _ = tokio::time::timeout(Duration::from_secs(20), rd.read_to_end(&mut out)).await;
        assert_eq!(statuses(&out), ["408"]);
        // Cut while the client was still trickling: counted in bytes, as a
        // loaded machine slows both sides alike.
        let sent = sent.load(std::sync::atomic::Ordering::SeqCst);
        assert!(sent < TRICKLE.len(), "the whole trickle was taken");
        writer.abort();
        // A silent connection is closed after the idle timeout, no answer.
        let mut s = TcpStream::connect(a).await.unwrap();
        let mut out = Vec::new();
        let r = tokio::time::timeout(Duration::from_secs(20), s.read_to_end(&mut out)).await;
        assert!(r.is_ok() && out.is_empty());
        // A client that never reads its responses is dropped after the write deadline.
        let mut s = TcpStream::connect(a).await.unwrap();
        let req = format!("GET /static/app.js HTTP/1.1\r\n{}\r\n", host(a));
        let start = Instant::now();
        let mut wrote = 0usize;
        while start.elapsed() < Duration::from_secs(3) {
            match tokio::time::timeout(Duration::from_millis(200), s.write_all(req.as_bytes()))
                .await
            {
                Ok(Ok(())) => wrote += 1,
                _ => break,
            }
        }
        assert!(wrote > 0);
        // The shop still serves others.
        let ok = exchange(
            a,
            format!("GET / HTTP/1.1\r\n{}Connection: close\r\n\r\n", host(a)).as_bytes(),
            Duration::from_secs(3),
        )
        .await;
        assert_eq!(statuses(&ok), ["200"]);
    }

    #[tokio::test]
    async fn connections_beyond_the_cap_are_refused_and_the_shop_recovers() {
        let caps = ShopCaps {
            max_connections: 4,
            ..ShopCaps::default()
        };
        let shop = DemoShop::start(ShopConfig { caps, ..config() }).unwrap();
        let a = shop.local_addr();
        let mut held = Vec::new();
        for _ in 0..4 {
            held.push(TcpStream::connect(a).await.unwrap());
        }
        // Connections are accepted in order: the held four come first.
        let out = exchange(a, b"", Duration::from_secs(20)).await;
        assert_eq!(statuses(&out), ["503"]);
        // QA: the refusal is hardened like every other answer.
        let text = String::from_utf8_lossy(&out);
        assert!(
            text.contains("X-Content-Type-Options: nosniff\r\n"),
            "{text}"
        );
        assert!(text.contains("Content-Security-Policy: default-src 'none'"));
        drop(held);
        // It notices the four closing in its own time; until then it is busy.
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let ok = exchange(
                a,
                format!("GET / HTTP/1.1\r\n{}Connection: close\r\n\r\n", host(a)).as_bytes(),
                Duration::from_secs(20),
            )
            .await;
            if statuses(&ok) == ["200"] {
                break;
            }
            assert_eq!(statuses(&ok), ["503"]);
            assert!(Instant::now() < deadline, "still busy after the four left");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn ten_thousand_connection_attempts_do_not_take_it_down() {
        let shop = DemoShop::start(config()).unwrap();
        let a = shop.local_addr();
        let mut done = 0usize;
        for _ in 0..(10_000 / 50) {
            let mut batch = Vec::with_capacity(50);
            for _ in 0..50 {
                batch.push(tokio::spawn(async move {
                    // Connect and hang up at once (or fail: both are fine).
                    TcpStream::connect(a).await.is_ok()
                }));
            }
            for t in batch {
                done += usize::from(t.await.unwrap_or(false));
            }
        }
        assert!(done > 0);
        // Still up: it answers. Under a loaded test machine the hung-up
        // connections may still hold the connection slots for a moment, so
        // a probe may meet the honest `503` busy reply first; every answer
        // is a 200 or that 503 (never silence, a reset or a crash), and a
        // 200 comes once the slots drain.
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut seen = Vec::new();
        loop {
            let got = exchange(
                a,
                format!("GET / HTTP/1.1\r\n{}Connection: close\r\n\r\n", host(a)).as_bytes(),
                Duration::from_secs(5),
            )
            .await;
            let st = statuses(&got);
            assert!(
                st == ["200"] || st == ["503"],
                "an answer, not {st:?} (after {seen:?})"
            );
            if st == ["200"] {
                break;
            }
            seen.push(st);
            assert!(
                Instant::now() < deadline,
                "still busy after the burst: {seen:?}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    #[tokio::test]
    async fn stop_closes_the_listener_and_every_connection() {
        let shop = DemoShop::start(config()).unwrap();
        let a = shop.local_addr();
        let mut idle = TcpStream::connect(a).await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        // Bounds under the shop's own idle timeout (else that could be what
        // closed the connection), with room for a loaded machine.
        let bound = ShopCaps::default().idle_timeout / 2;
        assert!(bound >= Duration::from_secs(5), "{bound:?}");
        tokio::time::timeout(bound, shop.stop())
            .await
            .expect("stop waited for the open connection");
        let mut buf = Vec::new();
        let r = tokio::time::timeout(bound, idle.read_to_end(&mut buf)).await;
        assert!(r.is_ok(), "an open connection is closed by stop");
        assert!(TcpStream::connect(a).await.is_err(), "the port is closed");
        // And free again.
        assert!(std::net::TcpListener::bind(a).is_ok());
    }

    #[tokio::test]
    async fn drop_and_the_parent_token_stop_it_too() {
        let shop = DemoShop::start(config()).unwrap();
        let a = shop.local_addr();
        drop(shop);
        let mut closed = false;
        for _ in 0..crate::test_clock::polls(20) {
            if TcpStream::connect(a).await.is_err() {
                closed = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(closed, "dropping the handle closes the listener");

        let parent = CancellationToken::new();
        let shop = DemoShop::start(ShopConfig {
            shutdown: Some(parent.clone()),
            ..config()
        })
        .unwrap();
        let a = shop.local_addr();
        parent.cancel();
        let mut closed = false;
        for _ in 0..crate::test_clock::polls(20) {
            if TcpStream::connect(a).await.is_err() {
                closed = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(closed, "the parent token stops the shop");
        drop(shop);
    }

    #[tokio::test]
    async fn non_utf8_and_odd_targets_never_panic() {
        let shop = DemoShop::start(config()).unwrap();
        let a = shop.local_addr();
        let h = host(a);
        let mut raw = b"GET /search?q=\xff\xfe\x80 HTTP/1.1\r\n".to_vec();
        raw.extend_from_slice(h.as_bytes());
        raw.extend_from_slice(b"\r\nGET /\xc3\x28 HTTP/1.1\r\n");
        raw.extend_from_slice(h.as_bytes());
        raw.extend_from_slice(b"Connection: close\r\n\r\n");
        let out = exchange(a, &raw, Duration::from_secs(5)).await;
        assert_eq!(statuses(&out), ["200", "404"]);
        // Garbage that is not HTTP at all.
        let out = exchange(
            a,
            b"\x16\x03\x01\x02\x00\x01\x00\x01\xfc\x03\x03\r\n\r\n",
            Duration::from_secs(5),
        )
        .await;
        assert_eq!(statuses(&out), ["400"]);
    }

    #[tokio::test]
    async fn injected_date_is_the_only_varying_header() {
        let n = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = n.clone();
        let shop = DemoShop::start(ShopConfig {
            date: Some(Arc::new(move || {
                format!(
                    "tick {}",
                    counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                )
            })),
            ..config()
        })
        .unwrap();
        let a = shop.local_addr();
        let req = format!("GET / HTTP/1.1\r\n{}Connection: close\r\n\r\n", host(a));
        let one = exchange(a, req.as_bytes(), Duration::from_secs(5)).await;
        let two = exchange(a, req.as_bytes(), Duration::from_secs(5)).await;
        assert_ne!(one, two);
        let strip = |b: &[u8]| {
            String::from_utf8_lossy(b)
                .replace("tick 0", "D")
                .replace("tick 1", "D")
        };
        assert_eq!(strip(&one), strip(&two));
    }
}
