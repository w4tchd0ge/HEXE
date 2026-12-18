//! The bridge server: listener, handshake and dispatch (`docs/design/hexglass.md` §5).
//!
//! - [`BridgeListener::start`] binds `127.0.0.1:0` and accepts loopback peers only.
//! - Each connection passes the [`gate`](super::gate) (Host, Origin) before the
//!   upgrade, then the mutual [`auth`](super::auth) handshake within
//!   [`HELLO_TIMEOUT`].
//! - **One live session.** A newly authenticated session replaces the old one,
//!   which is closed with 1001 `replaced` (an MV3 worker that restarted may
//!   leave its old socket looking open).
//! - The session answers every request: [`Handler`] for the typed ones, the
//!   session itself for `ping`; over [`RATE_PER_SEC`] or past
//!   [`ANSWER_BUDGET`] gets `rate_limited` / `busy`. Nothing is a silent no-op.
//! - The engine pushes events with [`BridgeListener::push`], or with a
//!   [`Pusher`] it keeps after handing the listener away.
//! - Requests are answered one at a time inside the session loop, so a slow
//!   one delays pushes and a replace by up to [`ANSWER_BUDGET`]. Every
//!   answer is immediate or bounded by the handler; a question for the
//!   operator (`scope.add_host`) replies `pending_operator` at once and ends
//!   with a push through a [`Pusher`], never holding the loop.

use std::future::Future;
use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot, Semaphore};
use tokio::task::JoinHandle;

use super::auth::{self, Nonce, Secret};
use super::gate::{self, Refusal};
use super::protocol::{self, ErrorCode, Request, RequestType, VERSION};
use super::ws::{self, close, Incoming, TextReader, TextWriter};

/// How long a client has, after the upgrade, to answer the challenge.
pub const HELLO_TIMEOUT: Duration = Duration::from_secs(10);
/// Longest time a request may take to answer before `busy`.
pub const ANSWER_BUDGET: Duration = Duration::from_secs(10);
/// Most requests per second per session.
pub const RATE_PER_SEC: u32 = 50;
/// Most connections in their handshake at once (a local flood waits).
pub const MAX_PENDING: usize = 8;
/// Pushes queued for a slow session before new ones are dropped (each push is
/// a state snapshot; the next one corrects a dropped one).
pub const PUSH_QUEUE: usize = 64;
/// How long the first `event.status` may take before the session is closed
/// with 1011 (the handler is stuck; the extension reconnects).
const STATUS_BUDGET: Duration = if cfg!(test) {
    Duration::from_millis(300)
} else {
    ANSWER_BUDGET
};
/// Close code: HEXE could not answer (RFC 6455 "internal error").
const INTERNAL_ERROR: u16 = 1011;

/// A failed request: the `error` reply's parts.
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    /// The code.
    pub code: ErrorCode,
    /// A short reason.
    pub message: String,
    /// Structured detail (`{}` when none).
    pub detail: Value,
}

impl Failure {
    /// A failure with no detail.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            detail: json!({}),
        }
    }
}

/// A successful answer: the reply type (`ok`, `pending_operator`, …) and body.
pub type Answer = (&'static str, Value);

/// What HEXE does for each request. Implemented by the engine over
/// `EngineHandle`; tests use a fake.
pub trait Handler: Send + Sync + 'static {
    /// The `event.status` body, pushed right after `welcome`.
    fn status(&self) -> impl Future<Output = Value> + Send;

    /// Answer one authenticated request (never `hello` or `ping`).
    fn handle(&self, req: Request) -> impl Future<Output = Result<Answer, Failure>> + Send;
}

/// The listener's fixed parameters.
#[derive(Clone, Debug)]
pub struct BridgeConfig {
    /// The per-launch secret (also written to `bridge.json`).
    pub secret: Secret,
    /// Hexglass's extension id (32 × `a`–`p`).
    pub extension_id: String,
}

/// What the bridge refused or ended, for the browser's Jobs item.
#[derive(Debug, Default)]
pub struct BridgeCounters {
    /// Upgrades refused by the gate or as malformed.
    pub refused_upgrade: AtomicU64,
    /// Handshakes that failed (bad MAC, no hello, wrong version).
    pub refused_auth: AtomicU64,
    /// Sessions authenticated.
    pub sessions: AtomicU64,
    /// Requests answered with an error.
    pub errors: AtomicU64,
}

struct Live {
    id: u64,
    stop: Option<oneshot::Sender<&'static str>>,
    events: mpsc::Sender<String>,
}

#[derive(Default)]
struct Shared {
    live: Mutex<Option<Live>>,
    next: AtomicU64,
    /// Set (under the `live` lock) by shutdown and Drop: a connection still in
    /// its handshake then never becomes live and never reaches the handler.
    closed: AtomicBool,
}

/// A running bridge listener. Dropping it stops accepting; [`shutdown`](Self::shutdown)
/// also says goodbye to the live session.
#[derive(Debug)]
pub struct BridgeListener {
    addr: SocketAddr,
    task: JoinHandle<()>,
    shared: Arc<SharedDebug>,
    counters: Arc<BridgeCounters>,
}

/// `Shared` behind a `Debug` that prints nothing secret.
struct SharedDebug(Shared);

impl std::fmt::Debug for SharedDebug {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BridgeShared")
    }
}

impl BridgeListener {
    /// Bind `127.0.0.1:0` and start accepting.
    pub async fn start<H: Handler>(config: BridgeConfig, handler: Arc<H>) -> io::Result<Self> {
        if !gate::is_extension_id(&config.extension_id) {
            return Err(io::Error::other("not an extension id"));
        }
        let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await?;
        let addr = listener.local_addr()?;
        let shared = Arc::new(SharedDebug(Shared::default()));
        let counters = Arc::new(BridgeCounters::default());
        let task = tokio::spawn(accept_loop(
            listener,
            addr.port(),
            Arc::new(config),
            handler,
            shared.clone(),
            counters.clone(),
        ));
        Ok(Self {
            addr,
            task,
            shared,
            counters,
        })
    }

    /// The bound address (always `127.0.0.1:<port>`).
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Refusal and session counts.
    pub fn counters(&self) -> &BridgeCounters {
        &self.counters
    }

    /// Whether an authenticated session is live.
    pub fn connected(&self) -> bool {
        self.shared
            .0
            .live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    /// Push an event (`event.*`) to the live session, if any. Never blocks.
    pub fn push(&self, kind: &str, body: Value) {
        push_shared(&self.shared.0, kind, body);
    }

    /// A handle that pushes to this listener's live session; it does nothing
    /// once the listener is gone.
    pub fn pusher(&self) -> Pusher {
        Pusher(Arc::downgrade(&self.shared))
    }

    /// Stop: the live session gets `event.closing` and a 1001 close.
    pub async fn shutdown(self) {
        self.task.abort();
        let live = close_shared(&self.shared.0);
        if let Some(mut l) = live {
            let _ = l
                .events
                .try_send(protocol::push("event.closing", json!({})));
            if let Some(stop) = l.stop.take() {
                let _ = stop.send("closing");
            }
        }
    }
}

impl Drop for BridgeListener {
    fn drop(&mut self) {
        self.task.abort();
        let live = close_shared(&self.shared.0);
        if let Some(mut l) = live {
            if let Some(stop) = l.stop.take() {
                let _ = stop.send("closing");
            }
        }
    }
}

/// Pushes events to a listener's live session (`event.scope_decision` after
/// the operator answered); a no-op once the listener has stopped.
#[derive(Clone, Debug)]
pub struct Pusher(std::sync::Weak<SharedDebug>);

impl Pusher {
    /// Push an event (`event.*`) to the live session, if any. Never blocks.
    pub fn push(&self, kind: &str, body: Value) {
        if let Some(shared) = self.0.upgrade() {
            if !shared.0.closed.load(Ordering::Relaxed) {
                push_shared(&shared.0, kind, body);
            }
        }
    }
}

/// Queues a push on the live session (dropped when its queue is full).
fn push_shared(shared: &Shared, kind: &str, body: Value) {
    let live = shared.live.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(l) = live.as_ref() {
        let _ = l.events.try_send(protocol::push(kind, body));
    }
}

/// Mark the bridge closed and take the live session, under one lock.
fn close_shared(shared: &Shared) -> Option<Live> {
    let mut live = shared.live.lock().unwrap_or_else(PoisonError::into_inner);
    shared.closed.store(true, Ordering::Relaxed);
    live.take()
}

async fn accept_loop<H: Handler>(
    listener: TcpListener,
    port: u16,
    config: Arc<BridgeConfig>,
    handler: Arc<H>,
    shared: Arc<SharedDebug>,
    counters: Arc<BridgeCounters>,
) {
    let pending = Arc::new(Semaphore::new(MAX_PENDING));
    loop {
        let Ok((stream, peer)) = listener.accept().await else {
            // Out of descriptors and the like: do not spin.
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        if !peer.ip().is_loopback() {
            continue;
        }
        let Ok(permit) = pending.clone().acquire_owned().await else {
            return;
        };
        let (config, handler, shared, counters) = (
            config.clone(),
            handler.clone(),
            shared.clone(),
            counters.clone(),
        );
        tokio::spawn(async move {
            let _ = stream.set_nodelay(true);
            // The permit is held until the handshake ends, so at most
            // MAX_PENDING unauthenticated connections exist at once.
            let Some((mut reader, mut writer)) = accept(stream, port, &config, &counters).await
            else {
                return;
            };
            let authed = handshake(
                &mut reader,
                &mut writer,
                &config.secret,
                &shared.0,
                HELLO_TIMEOUT,
            )
            .await;
            match authed {
                Ok(()) => {
                    drop(permit);
                    serve(reader, writer, handler, &shared.0, &counters).await;
                }
                Err(fail) => {
                    counters.refused_auth.fetch_add(1, Ordering::Relaxed);
                    tracing::info!(?fail, "Hexglass bridge: handshake failed");
                    if let AuthFail::Close(code, why) = fail {
                        let _ = writer.close(code, why).await;
                    }
                    // Only now: the close frame (bounded by the write
                    // timeout) is part of the unauthenticated connection.
                    drop(permit);
                }
            }
        });
    }
}

/// Upgrade (behind the gate) and split. `None`: refused, already answered.
async fn accept<S>(
    mut stream: S,
    port: u16,
    config: &BridgeConfig,
    counters: &BridgeCounters,
) -> Option<(
    TextReader<tokio::io::ReadHalf<S>>,
    TextWriter<tokio::io::WriteHalf<S>>,
)>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let refuse = |why: &str| {
        counters.refused_upgrade.fetch_add(1, Ordering::Relaxed);
        tracing::info!(why, "Hexglass bridge: upgrade refused");
        ws::forbidden(why)
    };
    let head = match ws::read_head(&mut stream).await {
        Ok(h) => h,
        Err(_) => {
            counters.refused_upgrade.fetch_add(1, Ordering::Relaxed);
            return None;
        }
    };
    let up = match ws::parse_upgrade(&head) {
        Ok(up) => up,
        Err(why) => {
            let _ = stream.write_all(refuse(why).as_bytes()).await;
            return None;
        }
    };
    let hosts: Vec<&[u8]> = up.hosts.iter().map(Vec::as_slice).collect();
    let origins: Vec<&[u8]> = up.origins.iter().map(Vec::as_slice).collect();
    if let Err(r) = gate::check_upgrade(&hosts, &origins, port, &config.extension_id) {
        let _ = stream
            .write_all(refuse(Refusal::as_str(r)).as_bytes())
            .await;
        return None;
    }
    let key = up.key.unwrap_or_default();
    stream
        .write_all(ws::switching_protocols(&key).as_bytes())
        .await
        .ok()?;
    stream.flush().await.ok()?;
    let (r, w) = tokio::io::split(stream);
    Some((TextReader::new(r), TextWriter::new(w)))
}

/// Why the handshake failed, and how to close.
#[derive(Debug, PartialEq, Eq)]
enum AuthFail {
    Gone,
    Close(u16, &'static str),
}

/// Challenge, `hello`, `welcome`, all within one `deadline` ([`HELLO_TIMEOUT`]).
/// Nothing but `hello` is accepted first (a ping is not answered: it would
/// let an unauthenticated peer keep the socket open).
async fn handshake<R, W>(
    reader: &mut TextReader<R>,
    writer: &mut TextWriter<W>,
    secret: &Secret,
    shared: &Shared,
    deadline: Duration,
) -> Result<(), AuthFail>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    // Before `welcome` a message is at most `hello`'s size.
    reader.set_limit(ws::MAX_PRE_AUTH_MESSAGE);
    let nonce =
        Nonce::generate().map_err(|_| AuthFail::Close(close::UNAUTHORIZED, "no randomness"))?;
    writer
        .send(&protocol::push(
            "challenge",
            json!({ "nonce": nonce.to_hex() }),
        ))
        .await
        .map_err(|_| AuthFail::Gone)?;
    let text = match tokio::time::timeout(deadline, reader.recv()).await {
        Err(_) => return Err(AuthFail::Close(close::UNAUTHORIZED, "no hello")),
        Ok(Err(_) | Ok(Incoming::Closed)) => return Err(AuthFail::Gone),
        Ok(Ok(Incoming::Violation(code, why))) => return Err(AuthFail::Close(code, why)),
        Ok(Ok(Incoming::Ping(_) | Incoming::Pong)) => {
            return Err(AuthFail::Close(close::UNAUTHORIZED, "hello first"))
        }
        Ok(Ok(Incoming::Text(t))) => t,
    };
    let req = match protocol::decode(&text) {
        Ok(r) if r.kind == RequestType::Hello => r,
        Ok(r) => {
            let _ = writer
                .send(&protocol::error(
                    Some(r.id),
                    ErrorCode::Unauthorized,
                    "hello first",
                    json!({}),
                ))
                .await;
            return Err(AuthFail::Close(close::UNAUTHORIZED, "hello first"));
        }
        Err(e) => {
            let _ = writer.send(&e.to_reply()).await;
            return Err(AuthFail::Close(close::UNAUTHORIZED, "bad hello"));
        }
    };
    let speaks_v1 = req
        .body
        .get("versions")
        .and_then(Value::as_array)
        .is_some_and(|vs| vs.iter().any(|v| v.as_u64() == Some(VERSION)));
    if !speaks_v1 {
        let _ = writer
            .send(&protocol::error(
                Some(req.id),
                ErrorCode::UnsupportedVersion,
                "HEXE speaks protocol v1 only",
                json!({ "versions": [VERSION] }),
            ))
            .await;
        return Err(AuthFail::Close(
            close::UNSUPPORTED_VERSION,
            "no common version",
        ));
    }
    let field = |k: &str| req.body.get(k).and_then(Value::as_str).unwrap_or_default();
    let Ok(client_nonce) = Nonce::from_hex(field("client_nonce"), "client_nonce") else {
        return Err(AuthFail::Close(close::UNAUTHORIZED, "bad client nonce"));
    };
    if client_nonce == nonce || !auth::verify_client(secret, &nonce, &client_nonce, field("mac")) {
        return Err(AuthFail::Close(close::UNAUTHORIZED, "bad mac"));
    }
    if shared.closed.load(Ordering::Relaxed) {
        return Err(AuthFail::Close(close::GOING_AWAY, "closing"));
    }
    let welcome =
        json!({ "version": VERSION, "mac": auth::server_mac(secret, &nonce, &client_nonce) });
    writer
        .send(&protocol::reply(req.id, "welcome", welcome))
        .await
        .map_err(|_| AuthFail::Gone)?;
    reader.set_limit(ws::MAX_MESSAGE);
    Ok(())
}

/// An authenticated session, until it ends or is replaced.
async fn serve<R, W, H>(
    mut reader: TextReader<R>,
    mut writer: TextWriter<W>,
    handler: Arc<H>,
    shared: &Shared,
    counters: &BridgeCounters,
) where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin,
    H: Handler,
{
    // Become the live session; the previous one is told to go.
    let id = shared.next.fetch_add(1, Ordering::Relaxed);
    let (stop_tx, mut stop_rx) = oneshot::channel();
    let (events_tx, mut events_rx) = mpsc::channel(PUSH_QUEUE);
    let old = {
        let mut live = shared.live.lock().unwrap_or_else(PoisonError::into_inner);
        if shared.closed.load(Ordering::Relaxed) {
            drop(live);
            let _ = writer.close(close::GOING_AWAY, "closing").await;
            return;
        }
        live.replace(Live {
            id,
            stop: Some(stop_tx),
            events: events_tx,
        })
    };
    counters.sessions.fetch_add(1, Ordering::Relaxed);
    let replaced = old.is_some();
    if let Some(stop) = old.and_then(|mut o| o.stop.take()) {
        let _ = stop.send("replaced");
    }
    // QA-2963: "is the extension connected?" is answerable from the log.
    tracing::info!(session = id, replaced, "Hexglass bridge: session connected");

    let Ok(status) = tokio::time::timeout(STATUS_BUDGET, handler.status()).await else {
        tracing::warn!("Hexglass bridge: the status did not come in time; closing");
        counters.errors.fetch_add(1, Ordering::Relaxed);
        let _ = writer.close(INTERNAL_ERROR, "status timed out").await;
        leave(shared, id);
        return;
    };
    if writer
        .send(&protocol::push("event.status", status))
        .await
        .is_err()
    {
        leave(shared, id);
        return;
    }

    // Reads run in their own task so a push never waits on a read.
    let (in_tx, mut in_rx) = mpsc::channel::<io::Result<Incoming>>(4);
    let read_task = tokio::spawn(async move {
        loop {
            let got = reader.recv().await;
            let end = !matches!(
                got,
                Ok(Incoming::Text(_) | Incoming::Ping(_) | Incoming::Pong)
            );
            if in_tx.send(got).await.is_err() || end {
                return;
            }
        }
    });

    let mut window = (Instant::now(), 0u32);
    let ending = loop {
        tokio::select! {
            why = &mut stop_rx => {
                break Some((close::GOING_AWAY, why.unwrap_or("closing")));
            }
            Some(event) = events_rx.recv() => {
                if writer.send(&event).await.is_err() {
                    break None;
                }
            }
            got = in_rx.recv() => {
                // Every frame counts toward the rate, pings too: a ping
                // flood costs a pong each.
                if window.0.elapsed() >= Duration::from_secs(1) {
                    window = (Instant::now(), 0);
                }
                window.1 += 1;
                let over = window.1 > RATE_PER_SEC;
                let text = match got {
                    Some(Ok(Incoming::Text(t))) => t,
                    Some(Ok(Incoming::Pong)) => continue,
                    Some(Ok(Incoming::Ping(_))) if over => continue,
                    Some(Ok(Incoming::Ping(p))) => {
                        if writer.pong(&p).await.is_err() { break None; }
                        continue;
                    }
                    Some(Ok(Incoming::Violation(code, why))) => break Some((code, why)),
                    Some(Ok(Incoming::Closed) | Err(_)) | None => break Some((close::NORMAL, "")),
                };
                let (reply, failed) = if over {
                    let re = protocol::decode(&text).ok().map(|r| r.id);
                    (protocol::error(re, ErrorCode::RateLimited, "over 50 messages a second", json!({})), true)
                } else {
                    answer(&text, handler.as_ref()).await
                };
                if failed {
                    counters.errors.fetch_add(1, Ordering::Relaxed);
                }
                if writer.send(&reply).await.is_err() {
                    break None;
                }
            }
        }
    };
    read_task.abort();
    if let Some((code, why)) = ending {
        if code == close::GOING_AWAY {
            // Drain a final `event.closing` the listener queued before stopping us.
            while let Ok(event) = events_rx.try_recv() {
                let _ = writer.send(&event).await;
            }
        }
        let _ = writer.close(code, why).await;
    }
    leave(shared, id);
}

/// Clear the live slot if it is still this session.
fn leave(shared: &Shared, id: u64) {
    let mut live = shared.live.lock().unwrap_or_else(PoisonError::into_inner);
    if live.as_ref().is_some_and(|l| l.id == id) {
        *live = None;
    }
}

/// The reply to one authenticated frame, and whether it is an `error`.
async fn answer<H: Handler>(text: &str, handler: &H) -> (String, bool) {
    let req = match protocol::decode(text) {
        Ok(r) => r,
        Err(e) => {
            tracing::info!(code = e.code.as_str(), message = %e.message, "Hexglass bridge: bad request");
            return (e.to_reply(), true);
        }
    };
    let id = req.id;
    let kind = req.kind;
    match kind {
        RequestType::Ping => {
            let t = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis());
            (protocol::ok(id, json!({ "t": t })), false)
        }
        RequestType::Hello => (
            protocol::error(
                Some(id),
                ErrorCode::BadBody,
                "already authenticated",
                json!({}),
            ),
            true,
        ),
        _ => match tokio::time::timeout(ANSWER_BUDGET, handler.handle(req)).await {
            Ok(Ok((reply_type, body))) => (protocol::reply(id, reply_type, body), false),
            Ok(Err(f)) => {
                tracing::info!(r#type = kind.as_str(), code = f.code.as_str(), message = %f.message, "Hexglass bridge: request failed");
                (
                    protocol::error(Some(id), f.code, &f.message, f.detail),
                    true,
                )
            }
            Err(_) => (
                protocol::error(
                    Some(id),
                    ErrorCode::Busy,
                    "HEXE did not answer in time",
                    json!({}),
                ),
                true,
            ),
        },
    }
}

#[cfg(test)]
#[path = "server_tests.rs"]
mod tests;
