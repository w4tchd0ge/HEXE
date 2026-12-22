//! HTTP/2 towards the client on intercepted TLS connections.
//!
//! Each stream is translated into an [`HttpMessage`] (synthesised HTTP/2
//! text), passed through the hooks, and sent upstream: over a shared HTTP/2
//! connection if the server negotiated `h2`, otherwise as HTTP/1.1 on a fresh
//! connection per stream (no pooling yet). Responses are translated back to
//! HTTP/2 frames. Request bodies must fit in the in-memory limit (`413`
//! otherwise); response bodies beyond it are streamed and recorded truncated.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use bytes::{Bytes, BytesMut};
use h2::client::SendRequest;
use h2::server::SendResponse;
use h2::{Reason, RecvStream, SendStream};
use tokio::sync::Mutex;
use tokio::task::JoinSet;

use super::events::{ExchangeOutcome, ProxyErrorEvent, ProxyErrorKind, ProxyExchange};
use super::hooks::{ExchangeContext, RequestDecision, ResponseDecision};
use super::Shared;
use crate::http::HttpMessage;
use crate::net::client::{
    h2_recv_limited, h2_round_trip, h2_send_all, read_h1_response_head, Wire,
};
use crate::net::h1::BodyReader;
use crate::net::io::{BoxIo, BufConn};
use crate::net::{h2conv, Connection, NetError, Protocol, Target, Timings, TlsInfo};

/// Streams a client may have open at once (SETTINGS_MAX_CONCURRENT_STREAMS),
/// and the bound on stream handler tasks alive per connection. Handlers keep
/// running after the client resets a stream, so the second bound is what
/// stops a rapid-reset client (CVE-2023-44487) from piling up upstream work.
const MAX_STREAMS: usize = 128;

/// Serves HTTP/2 on an intercepted TLS stream until the client goes away.
///
/// Stream handlers live in a [`JoinSet`] owned by this task, so they are
/// aborted when the connection ends or the proxy shuts down (and the
/// accept loop aborts this task).
pub(super) async fn serve(shared: Arc<Shared>, io: BoxIo, peer: SocketAddr, target: Target) {
    let max_header_list = u32::try_from(shared.config.max_head).unwrap_or(u32::MAX);
    let mut conn = match h2::server::Builder::new()
        .max_concurrent_streams(MAX_STREAMS as u32)
        .max_header_list_size(max_header_list)
        .handshake::<_, Bytes>(io)
        .await
    {
        Ok(c) => c,
        Err(e) => {
            tracing::debug!(%peer, error = %e, "client h2 handshake failed");
            return;
        }
    };
    let upstream = Arc::new(UpstreamCache::default());
    let idle = shared.config.idle_timeout;
    let mut shutting_down = false;
    let mut streams: JoinSet<()> = JoinSet::new();
    loop {
        // Reap finished handlers so the in-flight count stays accurate.
        while streams.try_join_next().is_some() {}
        let next = if shutting_down {
            conn.accept().await
        } else {
            tokio::select! {
                _ = shared.cancel.cancelled() => {
                    conn.graceful_shutdown();
                    shutting_down = true;
                    continue;
                }
                Some(_) = streams.join_next(), if !streams.is_empty() => continue,
                r = tokio::time::timeout(idle, conn.accept()) => match r {
                    Ok(next) => next,
                    Err(_) => {
                        if !conn.has_streams() {
                            conn.graceful_shutdown();
                            shutting_down = true;
                        }
                        continue;
                    }
                },
            }
        };
        match next {
            None => break,
            Some(Err(e)) => {
                tracing::debug!(%peer, error = %e, "client h2 connection error");
                break;
            }
            Some(Ok((req, mut respond))) => {
                if streams.len() >= MAX_STREAMS {
                    // Keep polling the connection (in-flight streams need it),
                    // but take on no more work until handlers finish.
                    respond.send_reset(Reason::REFUSED_STREAM);
                    continue;
                }
                let ctx = StreamCtx {
                    shared: shared.clone(),
                    upstream: upstream.clone(),
                    peer,
                    target: target.clone(),
                };
                streams.spawn(ctx.handle(req, respond));
            }
        }
    }
    // Dropping the set aborts handlers whose client is gone.
    streams.shutdown().await;
}

/// The upstream side shared by all streams of one client connection.
#[derive(Default)]
struct UpstreamCache {
    state: Mutex<Option<UpState>>,
}

enum UpState {
    /// The server speaks h2: multiplex every stream over this connection.
    H2(SendRequest<Bytes>, Option<TlsInfo>),
    /// The server only speaks HTTP/1.1: one connection per stream.
    H1,
}

/// An upstream ready for one stream, plus fresh connect/TLS timings.
enum Up {
    H2(SendRequest<Bytes>, Option<TlsInfo>, FreshTimings),
    H1(Box<Connection>, FreshTimings),
}

type FreshTimings = (Option<Duration>, Option<Duration>);

impl UpstreamCache {
    async fn acquire(&self, shared: &Shared, target: &Target) -> Result<Up, NetError> {
        let mut state = self.state.lock().await;
        match &*state {
            Some(UpState::H2(sender, tls)) => {
                return Ok(Up::H2(sender.clone(), tls.clone(), (None, None)));
            }
            Some(UpState::H1) => {
                drop(state);
                let mut conn = shared.client.connect(target, false).await?;
                let t = conn.take_fresh_timings();
                return Ok(Up::H1(Box::new(conn), t));
            }
            None => {}
        }
        let mut conn = shared.client.connect(target, true).await?;
        let t = conn.take_fresh_timings();
        match &conn.wire {
            Wire::H2(sender) => {
                let tls = conn.tls().cloned();
                *state = Some(UpState::H2(sender.clone(), tls.clone()));
                Ok(Up::H2(sender.clone(), tls, t))
            }
            Wire::H1(_) => {
                *state = Some(UpState::H1);
                Ok(Up::H1(Box::new(conn), t))
            }
        }
    }

    async fn invalidate(&self) {
        *self.state.lock().await = None;
    }
}

/// True for a response that carries no body regardless of headers.
fn bodiless(method: &[u8], status: u16) -> bool {
    method.eq_ignore_ascii_case(b"HEAD")
        || status == 204
        || status == 304
        || (100..200).contains(&status)
}

/// Sends a complete response message as HTTP/2.
async fn send_message(
    respond: &mut SendResponse<Bytes>,
    msg: &HttpMessage,
    method: &[u8],
) -> Result<(), NetError> {
    let no_body = bodiless(method, msg.status_code().unwrap_or(200));
    let (parts, body) = h2conv::response_parts(msg, no_body)?;
    let mut stream = respond.send_response(parts, body.is_empty())?;
    if !body.is_empty() {
        h2_send_all(&mut stream, body, true).await?;
    }
    Ok(())
}

/// The body source of an upstream response.
enum Source {
    H2(http::response::Parts, RecvStream),
    H1 {
        conn: Box<Connection>,
        head: HttpMessage,
        reader: BodyReader,
    },
}

/// A response read into memory (or its first part, if too large).
struct Collected {
    /// Recorded response (raw HTTP/1 bytes or HTTP/2 text).
    response: HttpMessage,
    /// The de-chunked payload read so far.
    data: Bytes,
    complete: bool,
}

struct StreamCtx {
    shared: Arc<Shared>,
    upstream: Arc<UpstreamCache>,
    peer: SocketAddr,
    target: Target,
}

impl StreamCtx {
    fn error_event(
        &self,
        ctx: Option<&ExchangeContext>,
        request: Option<&HttpMessage>,
        kind: ProxyErrorKind,
        message: String,
    ) -> ProxyErrorEvent {
        ProxyErrorEvent {
            id: ctx.map(|c| c.id),
            client_addr: Some(self.peer),
            target: Some(self.target.clone()),
            request: request.cloned(),
            kind,
            message,
        }
    }

    /// Awaits a hook unless the client resets the stream or the proxy shuts
    /// down first (then the hook future is dropped, releasing any intercept
    /// item it parked). A ready hook always wins. A closed connection aborts
    /// the whole handler, which drops the hook future too.
    async fn await_hook<T>(
        &self,
        respond: &mut SendResponse<Bytes>,
        hook: impl std::future::Future<Output = T>,
    ) -> Option<T> {
        tokio::select! {
            biased;
            decision = hook => Some(decision),
            _ = self.shared.cancel.cancelled() => {
                respond.send_reset(Reason::CANCEL);
                None
            }
            _ = std::future::poll_fn(|cx| respond.poll_reset(cx)) => None,
        }
    }

    /// Sends an error page on the stream and emits the event.
    async fn fail(&self, respond: &mut SendResponse<Bytes>, error: ProxyErrorEvent) {
        self.fail_with(respond, error, None).await;
    }

    /// [`Self::fail`] with the upstream error behind the event, which the
    /// page is built from.
    async fn fail_with(
        &self,
        respond: &mut SendResponse<Bytes>,
        error: ProxyErrorEvent,
        cause: Option<&NetError>,
    ) {
        let page = super::pages::error_page(&self.shared.config.pages, &error, cause);
        if send_message(respond, &page, b"GET").await.is_err() {
            respond.send_reset(Reason::INTERNAL_ERROR);
        }
        self.shared.emit_error(error);
    }

    async fn handle(self, req: http::Request<RecvStream>, mut respond: SendResponse<Bytes>) {
        let started = SystemTime::now();
        let t0 = Instant::now();
        let cfg = &self.shared.config;
        let (parts, mut body) = req.into_parts();
        if parts.method == http::Method::CONNECT {
            let e = self.error_event(
                None,
                None,
                ProxyErrorKind::BadRequest,
                "CONNECT over HTTP/2 is not supported".into(),
            );
            self.fail(&mut respond, e).await;
            return;
        }
        let (body_bytes, complete) =
            match h2_recv_limited(&mut body, cfg.max_body, cfg.idle_timeout).await {
                Ok(x) => x,
                Err(e) => {
                    tracing::debug!(error = %e, "client h2 request body failed");
                    respond.send_reset(Reason::CANCEL);
                    return;
                }
            };
        let request = h2conv::request_from_parts(&parts, &body_bytes);
        let mut ctx = ExchangeContext {
            id: self.shared.next_id(),
            client_addr: self.peer,
            target: self.target.clone(),
            client_protocol: Protocol::Http2,
            client_tls: true,
            rewritten_by: Vec::new(),
        };
        if !complete {
            let msg = format!(
                "request body exceeds the {} byte in-memory limit",
                cfg.max_body
            );
            let e = self.error_event(
                Some(&ctx),
                Some(&request),
                ProxyErrorKind::BodyTooLarge,
                msg,
            );
            self.fail(&mut respond, e).await;
            return;
        }
        let mut rec = ProxyExchange {
            id: ctx.id,
            started,
            client_addr: self.peer,
            target: self.target.clone(),
            client_protocol: Protocol::Http2,
            upstream_protocol: None,
            client_tls: true,
            request: request.clone(),
            response: None,
            outcome: ExchangeOutcome::Completed,
            timings: Timings::default(),
            tls: None,
            request_truncated: false,
            response_truncated: false,
            listener_port: self.shared.listener_tag(),
            request_original: None,
            rewritten_by: Vec::new(),
        };
        // MR: match and replace on the HTTP/1-form message, before scope
        // and the intercept hold (as for HTTP/1).
        let request = match self.shared.rewrite(&ctx, &request, false) {
            Some(rw) => {
                rec.request_original = Some(request);
                rec.request = rw.request.clone();
                rec.rewritten_by.clone_from(&rw.rules);
                ctx.rewritten_by = rw.rules;
                rw.request
            }
            None => request,
        };
        let hook_started = std::time::Instant::now();
        let hook = self.shared.hooks.on_request(&ctx, request);
        let Some(decision) = self.await_hook(&mut respond, hook).await else {
            tracing::debug!(id = %ctx.id, "stream gone while the request hook was pending");
            // Still history (CQ-5), as for HTTP/1. Not on shutdown.
            if !self.shared.cancel.is_cancelled() {
                self.shared
                    .emit_error(super::session::client_gone(&ctx, &rec.request));
            }
            return;
        };
        let request = match decision {
            RequestDecision::Forward(m) => m,
            RequestDecision::Drop => {
                respond.send_reset(Reason::CANCEL);
                rec.outcome = ExchangeOutcome::RequestDropped;
                self.shared.emit_exchange(rec);
                return;
            }
            RequestDecision::Respond(resp) => {
                let method = rec.request.method().unwrap_or(b"GET").to_vec();
                if send_message(&mut respond, &resp, &method).await.is_err() {
                    respond.send_reset(Reason::INTERNAL_ERROR);
                }
                rec.outcome = ExchangeOutcome::RespondedByHook;
                rec.response = Some(resp);
                self.shared.emit_exchange(rec);
                return;
            }
        };
        rec.request = request.clone();
        let method = request.method().unwrap_or(b"GET").to_vec();
        // On its way (CQ-5), as for HTTP/1.
        let _upstream = self.shared.went_upstream(&rec, hook_started.elapsed());

        let (source, timings, tls) = match self.send_upstream(&request).await {
            Ok(x) => x,
            Err(e) => {
                let kind = ProxyErrorKind::from_net(&e);
                let ev = self.error_event(
                    Some(&ctx),
                    Some(&request),
                    kind,
                    format!("{}: {e}", self.target),
                );
                self.fail_with(&mut respond, ev, Some(&e)).await;
                return;
            }
        };
        rec.upstream_protocol = Some(match source {
            Source::H2(..) => Protocol::Http2,
            Source::H1 { .. } => Protocol::Http1,
        });
        rec.tls = tls;
        rec.timings = timings;

        let (collected, mut source) = match self.collect(source).await {
            Ok(x) => x,
            Err(e) => {
                let kind = ProxyErrorKind::from_net(&e);
                let ev = self.error_event(
                    Some(&ctx),
                    Some(&request),
                    kind,
                    format!("{}: {e}", self.target),
                );
                self.fail_with(&mut respond, ev, Some(&e)).await;
                return;
            }
        };
        if collected.complete {
            let hook = self
                .shared
                .hooks
                .on_response(&ctx, &request, collected.response);
            let Some(decision) = self.await_hook(&mut respond, hook).await else {
                tracing::debug!(id = %ctx.id, "stream gone while the response hook was pending");
                return;
            };
            match decision {
                ResponseDecision::Drop => {
                    respond.send_reset(Reason::CANCEL);
                    rec.outcome = ExchangeOutcome::ResponseDropped;
                }
                ResponseDecision::Forward(resp) => {
                    if let Err(e) = send_message(&mut respond, &resp, &method).await {
                        let ev = self.error_event(
                            Some(&ctx),
                            Some(&request),
                            ProxyErrorKind::UpstreamProtocol,
                            format!("cannot relay response as HTTP/2: {e}"),
                        );
                        self.fail(&mut respond, ev).await;
                        return;
                    }
                    rec.response = Some(resp);
                }
            }
        } else {
            rec.response_truncated = true;
            if let Err(e) = self
                .stream_rest(&mut respond, &collected, &mut source, &method)
                .await
            {
                tracing::debug!(error = %e, "streaming h2 response failed");
                respond.send_reset(Reason::INTERNAL_ERROR);
            }
            rec.response = Some(collected.response);
        }
        rec.timings.total = t0.elapsed();
        self.shared.emit_exchange(rec);
    }

    /// Sends `request` upstream and returns the response head + body source.
    async fn send_upstream(
        &self,
        request: &HttpMessage,
    ) -> Result<(Source, Timings, Option<TlsInfo>), NetError> {
        let cfg = &self.shared.config;
        let mut retried = false;
        loop {
            let up = self.upstream.acquire(&self.shared, &self.target).await?;
            match up {
                Up::H2(sender, tls, (connect, tls_time)) => {
                    let (parts, body) = h2conv::request_parts(
                        request,
                        self.target.scheme,
                        &self.target.authority(),
                    )?;
                    let sent = Instant::now();
                    match h2_round_trip(sender, parts, body, cfg.client.read_timeout).await {
                        Ok(resp) => {
                            let timings = Timings {
                                connect,
                                tls: tls_time,
                                ttfb: Some(sent.elapsed()),
                                total: Duration::ZERO,
                            };
                            let (parts, recv) = resp.into_parts();
                            return Ok((Source::H2(parts, recv), timings, tls));
                        }
                        // The shared connection may have gone away (GOAWAY,
                        // reset): reconnect once.
                        Err(NetError::H2(e)) if !retried && (e.is_go_away() || e.is_io()) => {
                            self.upstream.invalidate().await;
                            retried = true;
                        }
                        Err(e) => return Err(e),
                    }
                }
                Up::H1(mut conn, (connect, tls_time)) => {
                    let h1_request = h2conv::downgrade_request(request);
                    let Wire::H1(up) = &mut conn.wire else {
                        return Err(NetError::InvalidH2("expected an HTTP/1 upstream".into()));
                    };
                    up.write_all(h1_request.as_bytes())
                        .await
                        .map_err(NetError::Io)?;
                    let method = h1_request.method().unwrap_or(b"GET");
                    let head = read_h1_response_head(up, method, cfg.max_head).await?;
                    if head.head.status_code() == Some(101) {
                        return Err(NetError::InvalidH2(
                            "upstream switched protocols on an HTTP/2 stream".into(),
                        ));
                    }
                    let timings = Timings {
                        connect,
                        tls: tls_time,
                        ttfb: Some(head.ttfb),
                        total: Duration::ZERO,
                    };
                    let tls = conn.tls().cloned();
                    let reader = BodyReader::new(head.framing, cfg.max_head);
                    return Ok((
                        Source::H1 {
                            conn,
                            head: head.head,
                            reader,
                        },
                        timings,
                        tls,
                    ));
                }
            }
        }
    }

    /// Reads the response body up to the in-memory limit.
    async fn collect(&self, source: Source) -> Result<(Collected, Source), NetError> {
        let cfg = &self.shared.config;
        match source {
            Source::H2(parts, mut recv) => {
                let (data, complete) =
                    h2_recv_limited(&mut recv, cfg.max_body, cfg.client.read_timeout).await?;
                let response = h2conv::response_from_parts(&parts, &data);
                Ok((
                    Collected {
                        response,
                        data,
                        complete,
                    },
                    Source::H2(parts, recv),
                ))
            }
            Source::H1 {
                mut conn,
                head,
                mut reader,
            } => {
                let mut raw = BytesMut::from(head.as_bytes());
                let mut data = BytesMut::new();
                let head_len = raw.len();
                if let Wire::H1(up) = &mut conn.wire {
                    while let Some(piece) = reader.next(up).await? {
                        raw.extend_from_slice(&piece.raw);
                        data.extend_from_slice(&piece.data);
                        if raw.len() - head_len > cfg.max_body && !reader.is_done() {
                            break;
                        }
                    }
                }
                let complete = reader.is_done();
                Ok((
                    Collected {
                        response: HttpMessage::response(raw.freeze()),
                        data: data.freeze(),
                        complete,
                    },
                    Source::H1 { conn, head, reader },
                ))
            }
        }
    }

    /// Sends the head and the collected prefix, then relays the rest.
    async fn stream_rest(
        &self,
        respond: &mut SendResponse<Bytes>,
        collected: &Collected,
        source: &mut Source,
        method: &[u8],
    ) -> Result<(), NetError> {
        let head = match source {
            Source::H2(parts, _) => h2conv::response_from_parts(parts, b""),
            Source::H1 { head, .. } => head.clone(),
        };
        let status = head.status_code().unwrap_or(200);
        let (parts, _) = h2conv::response_parts(&head, true)?;
        let mut stream: SendStream<Bytes> = respond.send_response(parts, false)?;
        if !bodiless(method, status) {
            h2_send_all(&mut stream, collected.data.clone(), false).await?;
        }
        let read_timeout = self.shared.config.client.read_timeout;
        match source {
            Source::H2(_, recv) => loop {
                let next = tokio::time::timeout(read_timeout, recv.data())
                    .await
                    .map_err(|_| NetError::Timeout("reading body"))?;
                match next {
                    None => break,
                    Some(chunk) => {
                        let chunk = chunk?;
                        let _ = recv.flow_control().release_capacity(chunk.len());
                        h2_send_all(&mut stream, chunk, false).await?;
                    }
                }
            },
            Source::H1 { conn, reader, .. } => {
                if let Wire::H1(up) = &mut conn.wire {
                    relay_h1_to_h2(up, reader, &mut stream).await?;
                }
            }
        }
        stream.send_data(Bytes::new(), true)?;
        Ok(())
    }
}

async fn relay_h1_to_h2(
    up: &mut BufConn<BoxIo>,
    reader: &mut BodyReader,
    stream: &mut SendStream<Bytes>,
) -> Result<(), NetError> {
    while let Some(piece) = reader.next(up).await? {
        if !piece.data.is_empty() {
            h2_send_all(stream, piece.data, false).await?;
        }
    }
    Ok(())
}
