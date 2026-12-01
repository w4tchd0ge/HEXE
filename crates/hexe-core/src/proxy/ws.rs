//! The WebSocket relay (B5): frame-by-frame forwarding after a `101`, with
//! recording and optional interception. See [`crate::websocket`] for the
//! byte-fidelity, compression and memory policies.
//!
//! Each direction runs its own pump, so a message parked in the intercept
//! queue never holds up the other direction. A pump reads one header at a
//! time; payload bytes are written on as they arrive (or, for a message
//! being intercepted, buffered up to [`WsConfig::max_message`]), so neither
//! a slow peer nor a frame that claims a huge length makes it buffer more
//! than one read. A direction that reaches EOF half-closes the other side
//! and the relay ends when both have, when either fails, or on shutdown.
//! Once either side hangs up or sends a Close frame the connection is
//! winding down: if no message moves for `idle_timeout` the relay ends.
//!
//! [`WsConfig::max_message`]: crate::websocket::WsConfig::max_message

use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use bytes::{Bytes, BytesMut};
use ring::rand::{SecureRandom, SystemRandom};
use tokio::io::{AsyncReadExt, AsyncWriteExt, ReadHalf, WriteHalf};
use tokio::sync::Notify;

use super::hooks::{WsContext, WsDecision, WsIntercepted};
use super::Shared;
use crate::http::HttpMessage;
use crate::net::io::{BoxIo, BufConn};
use crate::websocket::deflate::{self, DeflateParams, Inflater, Negotiated};
use crate::websocket::frame::{self, FrameHeader};
use crate::websocket::{Opcode, WsClosed, WsDirection, WsMessage};
use crate::EngineEvent;

/// Bytes a pump reads ahead while a message waits in the intercept queue
/// (to notice the sender leaving); past this it stops reading.
const PARKED_READ_AHEAD: usize = 64 * 1024;

/// Read size.
const READ_CHUNK: usize = 16 * 1024;

/// Everything the relay needs, decided at the `101`.
#[derive(Debug)]
pub(super) struct WsSetup {
    /// Hook context.
    pub ctx: WsContext,
    /// Extensions the server accepted.
    pub negotiated: Negotiated,
}

impl WsSetup {
    /// The setup for an upgrade exchange.
    pub fn new(
        exchange: super::ExchangeContext,
        request: &HttpMessage,
        response: &HttpMessage,
    ) -> Self {
        let url = ws_url(&exchange.target.to_string(), request);
        Self {
            ctx: WsContext {
                exchange,
                request: request.clone(),
                url,
            },
            negotiated: deflate::negotiated(response),
        }
    }
}

/// `ws://authority/path` from the target origin (`http://…`) and the
/// request's origin-form target.
fn ws_url(origin: &str, request: &HttpMessage) -> String {
    let origin = origin
        .strip_prefix("https://")
        .map(|r| format!("wss://{r}"))
        .or_else(|| origin.strip_prefix("http://").map(|r| format!("ws://{r}")))
        .unwrap_or_else(|| origin.to_owned());
    let path = request
        .request_line()
        .and_then(|l| l.target)
        .map(|t| request.span_text(t).into_owned())
        .unwrap_or_default();
    let sep = if path.starts_with('/') { "" } else { "/" };
    format!("{origin}{sep}{path}")
}

/// A read half with its buffer.
struct Reader {
    io: ReadHalf<BoxIo>,
    buf: BytesMut,
}

impl Reader {
    /// Reads more bytes; `Ok(0)` at EOF.
    async fn fill(&mut self) -> io::Result<usize> {
        self.buf.reserve(READ_CHUNK);
        self.io.read_buf(&mut self.buf).await
    }

    /// Reads until a full header is buffered; `Ok(None)` at EOF.
    async fn header(&mut self) -> Result<Option<FrameHeader>, String> {
        loop {
            match frame::parse_header(&self.buf) {
                Ok(Some(h)) => return Ok(Some(h)),
                Ok(None) => {}
                Err(e) => return Err(e.to_string()),
            }
            match self.fill().await {
                Ok(0) => {
                    if !self.buf.is_empty() {
                        return Err("connection closed inside a frame header".into());
                    }
                    return Ok(None);
                }
                Ok(_) => {}
                Err(e) => return Err(e.to_string()),
            }
        }
    }

    /// Resolves once the peer closes or fails; reads ahead at most
    /// [`PARKED_READ_AHEAD`] bytes, then never resolves.
    async fn closed(&mut self) {
        loop {
            if self.buf.len() > PARKED_READ_AHEAD {
                return std::future::pending().await;
            }
            match self.fill().await {
                Ok(0) | Err(_) => return,
                Ok(_) => {}
            }
        }
    }
}

/// One message being relayed.
struct Assembly {
    opcode: Opcode,
    compressed: bool,
    /// Held back for intercept (nothing written yet).
    buffering: bool,
    raw: BytesMut,
    payload: BytesMut,
    wire_len: u64,
    truncated: bool,
    note: Option<String>,
}

impl Assembly {
    fn new(opcode: Opcode, compressed: bool, buffering: bool, note: Option<&str>) -> Self {
        Self {
            opcode,
            compressed,
            buffering,
            raw: BytesMut::new(),
            payload: BytesMut::new(),
            wire_len: 0,
            truncated: false,
            note: note.map(str::to_owned),
        }
    }

    fn note(&mut self, why: &str) {
        if self.note.is_none() {
            self.note = Some(why.to_owned());
        }
    }

    /// Appends up to `cap` bytes in total to `buf`, flagging a cut.
    fn push(buf: &mut BytesMut, bytes: &[u8], cap: usize, truncated: &mut bool) {
        let room = cap.saturating_sub(buf.len());
        let take = bytes.len().min(room);
        buf.extend_from_slice(bytes.get(..take).unwrap_or_default());
        if take < bytes.len() {
            *truncated = true;
        }
    }
}

/// State both pumps share.
struct Conn<'a> {
    shared: &'a Shared,
    ctx: &'a WsContext,
    deflate: Option<DeflateParams>,
    unknown_ext: bool,
    seq: AtomicU64,
    max_message: usize,
    /// Signalled when a Close frame has been relayed in either direction.
    close_seen: Notify,
}

impl Conn<'_> {
    /// True if compressed messages going `dir` share a window.
    fn takeover(&self, dir: WsDirection) -> bool {
        self.deflate.is_some_and(|p| match dir {
            WsDirection::ToServer => !p.client_no_context_takeover,
            WsDirection::ToClient => !p.server_no_context_takeover,
        })
    }

    /// True if a message going `dir` may be edited or dropped without
    /// breaking the connection.
    fn editable(&self, dir: WsDirection, compressed: bool) -> bool {
        !self.unknown_ext && !(compressed && self.takeover(dir))
    }

    async fn emit(&self, mut msg: WsMessage) {
        let n =
            msg.raw.len() + msg.payload.len() + msg.original.as_ref().map_or(0, Bytes::len) + 256;
        msg.charge = self.shared.ws_budget.charge(n).await;
        self.shared.emit(EngineEvent::WsMessage(Box::new(msg)));
    }
}

/// How a frame's payload transfer ended.
enum Transfer {
    Complete,
    /// The sender closed mid-frame (what arrived was relayed).
    Eof,
}

/// One direction of the relay.
struct Pump<'c, 'a> {
    conn: &'c Conn<'a>,
    dir: WsDirection,
    src: Reader,
    dst: WriteHalf<BoxIo>,
    inflater: Option<Inflater>,
}

impl Pump<'_, '_> {
    async fn write(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.dst
            .write_all(bytes)
            .await
            .map_err(|e| format!("write failed: {e}"))
    }

    /// Relays (or buffers) one frame's header and payload into `a`.
    async fn frame(
        &mut self,
        a: &mut Assembly,
        h: &FrameHeader,
        header: Bytes,
    ) -> Result<Transfer, String> {
        let cap = self.conn.max_message;
        if a.buffering {
            let total = (a.raw.len() + header.len()) as u64 + h.len;
            if total > cap as u64 {
                // Too large to hold: release what is held and stream on.
                let held = a.raw.clone();
                self.write(&held).await?;
                a.buffering = false;
                a.note("too large to intercept");
            }
        }
        Assembly::push(&mut a.raw, &header, cap, &mut a.truncated);
        let mut pending = (!a.buffering).then_some(header);
        let mut remaining = h.len;
        let mut offset = 0u64;
        while remaining > 0 {
            if self.src.buf.is_empty() {
                match self.src.fill().await {
                    Ok(0) => {
                        if let Some(head) = pending.take() {
                            self.write(&head).await?;
                        }
                        a.wire_len += offset;
                        return Ok(Transfer::Eof);
                    }
                    Ok(_) => {}
                    Err(e) => return Err(e.to_string()),
                }
            }
            let take = usize::try_from(remaining)
                .unwrap_or(usize::MAX)
                .min(self.src.buf.len());
            let chunk = self.src.buf.split_to(take);
            if !a.buffering {
                match pending.take() {
                    Some(head) => {
                        let mut out = Vec::with_capacity(head.len() + chunk.len());
                        out.extend_from_slice(&head);
                        out.extend_from_slice(&chunk);
                        self.write(&out).await?;
                    }
                    None => self.write(&chunk).await?,
                }
            }
            Assembly::push(&mut a.raw, &chunk, cap, &mut a.truncated);
            let room = cap.saturating_sub(a.payload.len());
            if room > 0 {
                let mut data = chunk.get(..take.min(room)).unwrap_or_default().to_vec();
                if let Some(mask) = h.mask {
                    frame::apply_mask(&mut data, mask, offset);
                }
                a.payload.extend_from_slice(&data);
            }
            if take > room {
                a.truncated = true;
            }
            remaining -= take as u64;
            offset += take as u64;
        }
        if let Some(head) = pending.take() {
            self.write(&head).await?;
        }
        a.wire_len += h.len;
        Ok(Transfer::Complete)
    }

    /// Finishes a message: decode, intercept if held, record. `Ok(false)`
    /// means the sender left while it was parked.
    async fn finish(&mut self, a: Assembly) -> Result<bool, String> {
        let cap = self.conn.max_message;
        let mut a = a;
        let mut payload = std::mem::take(&mut a.payload).freeze();
        let mut decoded = false;
        if a.compressed {
            if let Some(inf) = self.inflater.as_mut() {
                if a.truncated {
                    inf.skip();
                    a.note("compressed message too large to decode");
                } else {
                    match inf.inflate(&payload, cap) {
                        Ok(v) => {
                            payload = Bytes::from(v);
                            decoded = true;
                        }
                        Err(e) => a.note(&format!("permessage-deflate: {e}")),
                    }
                }
            }
        }
        if a.opcode == Opcode::Close && !a.truncated {
            if let Some(v) = frame::close_violation(&payload) {
                a.note(v);
            }
        }
        let raw = std::mem::take(&mut a.raw).freeze();
        let mut msg = WsMessage {
            exchange: self.conn.ctx.exchange.id,
            seq: 0,
            direction: self.dir,
            time: SystemTime::now(),
            opcode: a.opcode,
            wire_len: a.wire_len,
            raw: raw.clone(),
            payload: payload.clone(),
            compressed: a.compressed,
            decoded,
            truncated: a.truncated,
            edited: false,
            dropped: false,
            original: None,
            note: a.note.clone(),
            charge: Default::default(),
        };
        let seq = self.conn.seq.fetch_add(1, Ordering::Relaxed);
        msg.seq = seq;
        if a.buffering {
            // Undecodable compressed data cannot be edited: relay as is.
            let decision = if a.compressed && !decoded {
                WsDecision::Forward
            } else {
                let offered = WsIntercepted {
                    direction: self.dir,
                    opcode: a.opcode,
                    payload: payload.clone(),
                    compressed: a.compressed,
                    seq,
                };
                let hooks = &self.conn.shared.hooks;
                let parked = hooks.on_ws_message(self.conn.ctx, offered);
                let gone = tokio::select! {
                    biased;
                    d = parked => Some(d),
                    () = self.src.closed() => None,
                };
                let Some(d) = gone else {
                    // Recorded, so history shows what never went out.
                    msg.dropped = true;
                    msg.note = Some("sender closed while held for intercept".into());
                    msg.time = SystemTime::now();
                    self.conn.emit(msg).await;
                    return Ok(false);
                };
                d
            };
            match decision {
                WsDecision::Forward => self.write(&raw).await?,
                WsDecision::Edit(new) if new == payload => self.write(&raw).await?,
                WsDecision::Edit(new) => {
                    let mask = (self.dir == WsDirection::ToServer).then(mask_key);
                    let out = frame::encode_frame(true, 0, a.opcode, mask, &new);
                    self.write(&out).await?;
                    msg.raw = Bytes::from(out);
                    msg.payload = new;
                    msg.original = Some(payload);
                    msg.edited = true;
                    msg.compressed = false;
                    msg.decoded = false;
                    msg.wire_len = msg.payload.len() as u64;
                }
                WsDecision::Drop => msg.dropped = true,
            }
            msg.time = SystemTime::now();
        }
        let close = msg.opcode == Opcode::Close;
        self.conn.emit(msg).await;
        if close {
            self.conn.close_seen.notify_one();
        }
        Ok(true)
    }

    /// Runs this direction until EOF (`Ok`) or a failure.
    async fn run(mut self) -> Result<(), String> {
        let mut open: Option<Assembly> = None;
        loop {
            let Some(h) = self.src.header().await? else {
                if let Some(mut a) = open.take() {
                    if a.buffering {
                        let held = a.raw.clone();
                        self.write(&held).await?;
                        a.buffering = false;
                    }
                    a.note("connection closed inside a fragmented message");
                    self.finish(a).await?;
                }
                let _ = self.dst.shutdown().await;
                return Ok(());
            };
            let header = self.src.buf.split_to(h.header_len).freeze();
            let deflate = self.conn.deflate.is_some();
            let violation = h.violation(self.dir, deflate, open.is_some());
            let data = matches!(h.opcode, Opcode::Text | Opcode::Binary);
            let continuation = h.opcode == Opcode::Continuation && open.is_some();
            let mut a = if data {
                if let Some(mut prev) = open.take() {
                    if prev.buffering {
                        let held = prev.raw.clone();
                        self.write(&held).await?;
                        prev.buffering = false;
                    }
                    prev.note("cut short by a new message");
                    if !self.finish(prev).await? {
                        let _ = self.dst.shutdown().await;
                        return Ok(());
                    }
                }
                let compressed = deflate && h.rsv1();
                let intercept = violation.is_none()
                    && self.conn.editable(self.dir, compressed)
                    && self
                        .conn
                        .shared
                        .hooks
                        .ws_intercepts(self.conn.ctx, self.dir);
                Assembly::new(h.opcode, compressed, intercept, violation)
            } else if continuation {
                let mut a = open.take().unwrap_or_else(|| {
                    // Unreachable: `continuation` checked `open`.
                    Assembly::new(Opcode::Continuation, false, false, None)
                });
                if let Some(v) = violation {
                    a.note(v);
                }
                a
            } else {
                // A Close must not overtake fragments held for intercept:
                // the peer would then receive data after the Close. Pings
                // and pongs may (RFC 6455 §5.4 lets control frames be
                // injected anywhere).
                if h.opcode == Opcode::Close {
                    if let Some(prev) = open.as_mut().filter(|p| p.buffering) {
                        let held = prev.raw.clone();
                        self.write(&held).await?;
                        prev.buffering = false;
                        prev.note("released unintercepted by a close frame");
                    }
                }
                // Control frames, reserved opcodes and orphan continuations
                // are recorded on their own.
                Assembly::new(h.opcode, false, false, violation)
            };
            let transfer = self.frame(&mut a, &h, header).await?;
            if matches!(transfer, Transfer::Eof) {
                a.note("connection closed inside a frame");
                if a.buffering {
                    let held = a.raw.clone();
                    self.write(&held).await?;
                    a.buffering = false;
                }
                self.finish(a).await?;
                let _ = self.dst.shutdown().await;
                return Ok(());
            }
            let ends = h.fin || !(data || continuation);
            if ends {
                if !self.finish(a).await? {
                    let _ = self.dst.shutdown().await;
                    return Ok(());
                }
            } else {
                open = Some(a);
            }
        }
    }
}

/// A fresh masking key (RFC 6455 §5.3: unpredictable).
fn mask_key() -> [u8; 4] {
    let mut key = [0u8; 4];
    if SystemRandom::new().fill(&mut key).is_err() {
        // No OS randomness: still mask (the peer requires it), just
        // predictably; the key is not a secret.
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        key = nanos.to_le_bytes();
    }
    key
}

/// Relays a WebSocket connection until both sides close, either fails, or
/// the proxy shuts down.
pub(super) async fn relay(
    shared: &Shared,
    setup: WsSetup,
    client: BufConn<BoxIo>,
    upstream: BufConn<BoxIo>,
) {
    let (client_io, client_buf) = client.into_parts();
    let (upstream_io, upstream_buf) = upstream.into_parts();
    let (client_r, client_w) = tokio::io::split(client_io);
    let (upstream_r, upstream_w) = tokio::io::split(upstream_io);
    let conn = Conn {
        shared,
        ctx: &setup.ctx,
        deflate: setup.negotiated.deflate,
        unknown_ext: setup.negotiated.unknown,
        seq: AtomicU64::new(0),
        max_message: shared.config.websocket.max_message.max(1),
        close_seen: Notify::new(),
    };
    let inflater = |dir| conn.deflate.map(|_| Inflater::new(conn.takeover(dir)));
    let to_server = Pump {
        conn: &conn,
        dir: WsDirection::ToServer,
        src: Reader {
            io: client_r,
            buf: BytesMut::from(&client_buf[..]),
        },
        dst: upstream_w,
        inflater: inflater(WsDirection::ToServer),
    }
    .run();
    let to_client = Pump {
        conn: &conn,
        dir: WsDirection::ToClient,
        src: Reader {
            io: upstream_r,
            buf: BytesMut::from(&upstream_buf[..]),
        },
        dst: client_w,
        inflater: inflater(WsDirection::ToClient),
    }
    .run();
    tokio::pin!(to_server, to_client);
    let (mut server_done, mut client_done) = (false, false);
    let mut error = None;
    // Once one side has hung up or sent a Close frame the connection is
    // over bar the closing handshake: from then on, `idle_timeout` without
    // a message ends the relay instead of pinning two sockets forever (a
    // client that keeps its socket open after the server closed, or a
    // server that sends Close but never drops TCP).
    let idle = shared.config.idle_timeout;
    let linger = tokio::time::sleep(std::time::Duration::MAX);
    tokio::pin!(linger);
    let (mut closing, mut lingering) = (false, false);
    let mut seen = 0;
    while !(server_done && client_done) {
        if (closing || server_done || client_done) && !lingering {
            lingering = true;
            seen = conn.seq.load(Ordering::Relaxed);
            if let Some(at) = tokio::time::Instant::now().checked_add(idle) {
                linger.as_mut().reset(at);
            }
        }
        let r = tokio::select! {
            () = shared.cancel.cancelled() => break,
            () = conn.close_seen.notified(), if !closing => {
                closing = true;
                continue;
            }
            () = &mut linger, if lingering => {
                // Messages still moving (a peer finishing what it was
                // sending before it answers the Close) keep it alive.
                let now = conn.seq.load(Ordering::Relaxed);
                if now != seen && !(server_done || client_done) {
                    seen = now;
                    if let Some(at) = tokio::time::Instant::now().checked_add(idle) {
                        linger.as_mut().reset(at);
                    }
                    continue;
                }
                tracing::debug!(id = %setup.ctx.exchange.id, "websocket peer did not close; ending relay");
                break;
            }
            r = &mut to_server, if !server_done => {
                server_done = true;
                r
            }
            r = &mut to_client, if !client_done => {
                client_done = true;
                r
            }
        };
        if let Err(e) = r {
            tracing::debug!(id = %setup.ctx.exchange.id, error = %e, "websocket relay failed");
            error = Some(e);
            break;
        }
    }
    shared.emit(EngineEvent::WsClosed(Box::new(WsClosed {
        exchange: setup.ctx.exchange.id,
        time: SystemTime::now(),
        messages: conn.seq.load(Ordering::Relaxed),
        error,
    })));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ws_urls() {
        let req = HttpMessage::request(b"GET /chat?x=1 HTTP/1.1\r\n\r\n".to_vec());
        assert_eq!(
            ws_url("https://a.example:8443", &req),
            "wss://a.example:8443/chat?x=1"
        );
        assert_eq!(ws_url("http://a", &req), "ws://a/chat?x=1");
    }
}
