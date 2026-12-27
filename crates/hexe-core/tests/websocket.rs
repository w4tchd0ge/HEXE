//! Integration tests for WebSocket relaying, recording and interception
//! (B5) through the real proxy, against in-process WebSocket origins on
//! loopback ports: a `tokio-tungstenite` echo server, and raw servers for
//! compression and malformed frames.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test helpers fail loudly

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use flate2::{Compress, Compression, FlushCompress};
use futures_util::{SinkExt, StreamExt};
use hexe_core::cert::CertAuthority;
use hexe_core::history::{HistoryRecorder, HistoryStore, StoreOptions, WsQuery};
use hexe_core::http::{HttpMessage, MessageKind};
use hexe_core::intercept::{
    InterceptConfig, InterceptController, InterceptHandle, InterceptId, InterceptKind,
    InterceptSummary, PassRule,
};
use hexe_core::net::h1;
use hexe_core::net::io::{BoxIo, BufConn};
use hexe_core::net::tls::{self as ntls, UpstreamTls, ALPN_HTTP11};
use hexe_core::proxy::{
    ExchangeOutcome, PassThrough, ProxyConfig, ProxyHandle, ProxyHooks, ProxyServer,
};
use hexe_core::websocket::frame::{self, encode_frame};
use hexe_core::websocket::{Opcode, WsClosed, WsDirection, WsMessage};
use hexe_core::EngineEvent;
use rustls::pki_types::ServerName;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_rustls::{TlsAcceptor, TlsConnector};
use tokio_tungstenite::tungstenite::Message;

const WAIT: Duration = Duration::from_secs(10);

// ---- setup -------------------------------------------------------------------

struct Pki {
    _dirs: (tempfile::TempDir, tempfile::TempDir),
    hexe: Arc<CertAuthority>,
    origin: Arc<CertAuthority>,
}

fn pki() -> Pki {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    Pki {
        hexe: Arc::new(CertAuthority::load_or_create(a.path()).unwrap()),
        origin: Arc::new(CertAuthority::load_or_create(b.path()).unwrap()),
        _dirs: (a, b),
    }
}

async fn start_proxy(
    pki: &Pki,
    hooks: Arc<dyn ProxyHooks>,
    tweak: impl FnOnce(&mut ProxyConfig),
) -> (ProxyHandle, mpsc::UnboundedReceiver<EngineEvent>) {
    let mut config = ProxyConfig {
        listen: "127.0.0.1:0".parse().unwrap(),
        ..ProxyConfig::default()
    };
    config.client.tls = UpstreamTls::Verify {
        extra_roots: vec![pki.origin.cert_der().clone()],
    };
    config.client.connect_timeout = Duration::from_secs(3);
    tweak(&mut config);
    let (tx, rx) = mpsc::unbounded_channel();
    let handle = ProxyServer::start(config, pki.hexe.clone(), hooks, tx)
        .await
        .unwrap();
    (handle, rx)
}

/// A `tokio-tungstenite` echo server: text and binary messages come back
/// unchanged; pings and closes are answered by the library.
async fn echo_origin(tls: Option<Arc<rustls::ServerConfig>>) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let tls = tls.clone();
            tokio::spawn(async move {
                let io: BoxIo = match tls {
                    None => Box::new(tcp),
                    Some(cfg) => match TlsAcceptor::from(cfg).accept(tcp).await {
                        Ok(s) => Box::new(s),
                        Err(_) => return,
                    },
                };
                let Ok(mut ws) = tokio_tungstenite::accept_async(io).await else {
                    return;
                };
                while let Some(Ok(m)) = ws.next().await {
                    if (m.is_text() || m.is_binary()) && ws.send(m).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    addr
}

/// What a raw origin does after its `101`.
#[derive(Clone, Copy)]
enum RawMode {
    /// Echo every byte back verbatim.
    Echo,
    /// Parse client frames, decompress, answer each data message with the
    /// same text compressed by its own (context-takeover) compressor.
    Deflate,
}

/// A hand-rolled WebSocket origin. Records the handshake request and every
/// byte received after it.
struct RawOrigin {
    addr: SocketAddr,
    handshake: Arc<Mutex<Vec<u8>>>,
    received: Arc<Mutex<Vec<u8>>>,
}

async fn raw_origin(extensions: Option<&'static str>, mode: RawMode) -> RawOrigin {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handshake = Arc::new(Mutex::new(Vec::new()));
    let received = Arc::new(Mutex::new(Vec::new()));
    let (hs, rc) = (handshake.clone(), received.clone());
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let (hs, rc) = (hs.clone(), rc.clone());
            tokio::spawn(async move {
                let mut conn = BufConn::new(Box::new(tcp) as BoxIo, None);
                let Ok(head) = h1::read_head(&mut conn, 1 << 16, true).await else {
                    return;
                };
                *hs.lock().unwrap() = head.to_vec();
                let ext = extensions
                    .map(|e| format!("Sec-WebSocket-Extensions: {e}\r\n"))
                    .unwrap_or_default();
                let resp = format!(
                    "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\
                     Connection: Upgrade\r\n{ext}\r\n"
                );
                if conn.write_all(resp.as_bytes()).await.is_err() {
                    return;
                }
                let (mut io, buffered) = conn.into_parts();
                let mut pending = buffered.to_vec();
                let mut zout = Compress::new(Compression::default(), false);
                let mut zin = flate2::Decompress::new(false);
                let mut buf = [0u8; 4096];
                loop {
                    rc.lock().unwrap().extend_from_slice(&pending);
                    match mode {
                        RawMode::Echo => {
                            if io.write_all(&pending).await.is_err() {
                                return;
                            }
                            pending.clear();
                        }
                        RawMode::Deflate => {
                            while let Ok(Some(h)) = frame::parse_header(&pending) {
                                let end = h.header_len + h.len as usize;
                                if pending.len() < end {
                                    break;
                                }
                                let mut payload = pending[h.header_len..end].to_vec();
                                if let Some(m) = h.mask {
                                    frame::apply_mask(&mut payload, m, 0);
                                }
                                pending.drain(..end);
                                if h.opcode.is_control() {
                                    continue;
                                }
                                payload.extend_from_slice(&[0, 0, 0xff, 0xff]);
                                let mut plain = Vec::with_capacity(4096);
                                zin.decompress_vec(
                                    &payload,
                                    &mut plain,
                                    flate2::FlushDecompress::Sync,
                                )
                                .unwrap();
                                let z = compress(&mut zout, &plain);
                                let out = encode_frame(true, frame::RSV1, Opcode::Text, None, &z);
                                if io.write_all(&out).await.is_err() {
                                    return;
                                }
                            }
                        }
                    }
                    match io.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => pending.extend_from_slice(&buf[..n]),
                    }
                }
            });
        }
    });
    RawOrigin {
        addr,
        handshake,
        received,
    }
}

/// permessage-deflate compression of one message: sync flush, tail cut.
fn compress(c: &mut Compress, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 64);
    c.compress_vec(data, &mut out, FlushCompress::Sync).unwrap();
    while out.capacity() == out.len() {
        out.reserve(64);
        c.compress_vec(&[], &mut out, FlushCompress::Sync).unwrap();
    }
    out.truncate(out.len() - 4);
    out
}

/// Opens a `CONNECT` tunnel through the proxy.
async fn tunnel(proxy: SocketAddr, authority: &str) -> TcpStream {
    let mut tcp = TcpStream::connect(proxy).await.unwrap();
    tcp.write_all(format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let head = read_head(&mut tcp).await;
    assert!(head.starts_with(b"HTTP/1.1 200"));
    tcp
}

/// Reads one head byte by byte (nothing after it is consumed).
async fn read_head(tcp: &mut TcpStream) -> Vec<u8> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut b = [0u8; 1];
        assert_eq!(tcp.read(&mut b).await.unwrap(), 1, "closed during head");
        head.push(b[0]);
    }
    head
}

/// A raw client: absolute-form handshake through the forward proxy.
async fn raw_client(proxy: SocketAddr, origin: SocketAddr, extra: &str) -> TcpStream {
    let mut tcp = TcpStream::connect(proxy).await.unwrap();
    let req = format!(
        "GET http://{origin}/ws HTTP/1.1\r\nHost: {origin}\r\nUpgrade: websocket\r\n\
         Connection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         Sec-WebSocket-Version: 13\r\n{extra}\r\n"
    );
    tcp.write_all(req.as_bytes()).await.unwrap();
    let head = read_head(&mut tcp).await;
    assert!(
        head.starts_with(b"HTTP/1.1 101"),
        "{}",
        String::from_utf8_lossy(&head)
    );
    tcp
}

/// Reads exactly `n` bytes.
async fn read_n(tcp: &mut TcpStream, n: usize) -> Vec<u8> {
    let mut buf = vec![0u8; n];
    tokio::time::timeout(WAIT, tcp.read_exact(&mut buf))
        .await
        .expect("timed out reading")
        .unwrap();
    buf
}

/// Collects `n` WebSocket messages from the proxy events.
async fn ws_messages(rx: &mut mpsc::UnboundedReceiver<EngineEvent>, n: usize) -> Vec<WsMessage> {
    let mut out = Vec::new();
    while out.len() < n {
        match tokio::time::timeout(WAIT, rx.recv()).await {
            Ok(Some(EngineEvent::WsMessage(m))) => out.push(*m),
            Ok(Some(_)) => {}
            other => panic!("expected {n} messages, got {} ({other:?})", out.len()),
        }
    }
    out
}

/// Waits for the relay's close report.
async fn ws_closed(rx: &mut mpsc::UnboundedReceiver<EngineEvent>) -> WsClosed {
    loop {
        match tokio::time::timeout(WAIT, rx.recv()).await {
            Ok(Some(EngineEvent::WsClosed(c))) => return *c,
            Ok(Some(_)) => {}
            other => panic!("no WsClosed: {other:?}"),
        }
    }
}

/// The next intercept item queued.
async fn next_item(
    erx: &mut mpsc::UnboundedReceiver<EngineEvent>,
) -> (InterceptId, InterceptKind, InterceptSummary) {
    loop {
        match tokio::time::timeout(WAIT, erx.recv()).await {
            Ok(Some(EngineEvent::InterceptQueued { id, kind, summary })) => {
                return (id, kind, *summary)
            }
            Ok(Some(_)) => {}
            other => panic!("nothing queued: {other:?}"),
        }
    }
}

fn summary(m: &WsMessage) -> (WsDirection, Opcode, Vec<u8>) {
    (m.direction, m.opcode, m.payload.to_vec())
}

// ---- tests ---------------------------------------------------------------------

#[tokio::test]
async fn ws_through_connect_relays_and_records_every_kind_of_frame() {
    let pki = pki();
    let origin = echo_origin(None).await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    // Browsers tunnel ws:// through CONNECT; the proxy serves the plain
    // HTTP inside.
    let tcp = tunnel(proxy.local_addr(), &origin.to_string()).await;
    let (mut ws, resp) = tokio_tungstenite::client_async(format!("ws://{origin}/chat"), tcp)
        .await
        .unwrap();
    assert_eq!(resp.status(), 101);

    ws.send(Message::text("hello")).await.unwrap();
    assert_eq!(ws.next().await.unwrap().unwrap(), Message::text("hello"));
    ws.send(Message::binary(vec![0u8, 1, 2, 0xff]))
        .await
        .unwrap();
    assert_eq!(
        ws.next().await.unwrap().unwrap(),
        Message::binary(vec![0u8, 1, 2, 0xff])
    );
    ws.send(Message::Ping(Bytes::from_static(b"p")))
        .await
        .unwrap();
    assert_eq!(
        ws.next().await.unwrap().unwrap(),
        Message::Pong(Bytes::from_static(b"p"))
    );
    ws.close(None).await.unwrap();
    while let Some(Ok(_)) = ws.next().await {}
    drop(ws);

    // The upgrade exchange comes first.
    let x = loop {
        match tokio::time::timeout(WAIT, rx.recv())
            .await
            .unwrap()
            .unwrap()
        {
            EngineEvent::ProxyExchange(x) => break x,
            EngineEvent::WsMessage(_) => panic!("a message before its upgrade"),
            _ => {}
        }
    };
    assert_eq!(x.outcome, ExchangeOutcome::Upgraded);
    assert!(!x.client_tls);
    let msgs = ws_messages(&mut rx, 8).await;
    let got: Vec<_> = msgs.iter().map(summary).collect();
    use WsDirection::{ToClient as C, ToServer as S};
    assert_eq!(
        got,
        vec![
            (S, Opcode::Text, b"hello".to_vec()),
            (C, Opcode::Text, b"hello".to_vec()),
            (S, Opcode::Binary, vec![0, 1, 2, 0xff]),
            (C, Opcode::Binary, vec![0, 1, 2, 0xff]),
            (S, Opcode::Ping, b"p".to_vec()),
            (C, Opcode::Pong, b"p".to_vec()),
            (S, Opcode::Close, Vec::new()),
            (C, Opcode::Close, Vec::new()),
        ]
    );
    for (i, m) in msgs.iter().enumerate() {
        assert_eq!(m.seq, i as u64);
        assert_eq!(m.exchange, x.id);
        assert!(m.note.is_none(), "{m:?}");
        // Raw frames as relayed: client frames are masked.
        let h = frame::parse_header(&m.raw).unwrap().unwrap();
        assert_eq!(h.mask.is_some(), m.direction == S);
        assert_eq!(m.raw.len(), h.header_len + m.payload.len());
    }
    let closed = ws_closed(&mut rx).await;
    assert_eq!((closed.messages, closed.error), (8, None));
}

#[tokio::test]
async fn wss_through_mitm_and_fragmented_messages_are_reassembled() {
    let pki = pki();
    let leaf = pki.origin.leaf_for("localhost").unwrap();
    let origin = echo_origin(Some(Arc::new(
        ntls::server_config(&leaf, &[ALPN_HTTP11]).unwrap(),
    )))
    .await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let authority = format!("localhost:{}", origin.port());
    let tcp = tunnel(proxy.local_addr(), &authority).await;
    let mut roots = rustls::RootCertStore::empty();
    roots.add(pki.hexe.cert_der().clone()).unwrap();
    let mut cfg = rustls::ClientConfig::builder_with_provider(ntls::provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    cfg.alpn_protocols = vec![ALPN_HTTP11.to_vec()];
    let mut tls = TlsConnector::from(Arc::new(cfg))
        .connect(ServerName::try_from("localhost").unwrap(), tcp)
        .await
        .unwrap();
    // Handshake by hand, then two fragments of one text message.
    tls.write_all(
        format!(
            "GET /frag HTTP/1.1\r\nHost: {authority}\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
             Sec-WebSocket-Version: 13\r\n\r\n"
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut b = [0u8; 1];
        tls.read_exact(&mut b).await.unwrap();
        head.push(b[0]);
    }
    assert!(head.starts_with(b"HTTP/1.1 101"));
    let first = encode_frame(false, 0, Opcode::Text, Some([1, 2, 3, 4]), b"hello ");
    let ping = encode_frame(true, 0, Opcode::Ping, Some([5, 6, 7, 8]), b"mid");
    let last = encode_frame(true, 0, Opcode::Continuation, Some([9, 9, 9, 9]), b"world");
    tls.write_all(&[first.clone(), ping, last.clone()].concat())
        .await
        .unwrap();

    let msgs = ws_messages(&mut rx, 4).await;
    let to_server: Vec<_> = msgs
        .iter()
        .filter(|m| m.direction == WsDirection::ToServer)
        .collect();
    // The ping interleaved between the fragments is its own message.
    assert_eq!(to_server[0].opcode, Opcode::Ping);
    assert_eq!(&to_server[1].payload[..], b"hello world");
    assert_eq!(to_server[1].opcode, Opcode::Text);
    assert_eq!(to_server[1].raw, Bytes::from([first, last].concat()));
    assert_eq!(to_server[1].wire_len, 11);
    let echoed: Vec<_> = msgs
        .iter()
        .filter(|m| m.direction == WsDirection::ToClient)
        .map(summary)
        .collect();
    assert!(echoed.contains(&(WsDirection::ToClient, Opcode::Text, b"hello world".to_vec())));
    assert!(echoed.contains(&(WsDirection::ToClient, Opcode::Pong, b"mid".to_vec())));
}

#[tokio::test]
async fn deflate_is_relayed_compressed_and_recorded_decoded() {
    let pki = pki();
    let origin = raw_origin(Some("permessage-deflate"), RawMode::Deflate).await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let mut tcp = raw_client(
        proxy.local_addr(),
        origin.addr,
        "Sec-WebSocket-Extensions: permessage-deflate\r\n",
    )
    .await;
    // Without interception the offer is untouched.
    let hs = origin.handshake.lock().unwrap().clone();
    assert!(String::from_utf8_lossy(&hs).contains("permessage-deflate"));

    let mut z = Compress::new(Compression::default(), false);
    let mut sent = Vec::new();
    for text in ["compress me compress me", "compress me again"] {
        let f = encode_frame(
            true,
            frame::RSV1,
            Opcode::Text,
            Some([7, 7, 7, 7]),
            &compress(&mut z, text.as_bytes()),
        );
        tcp.write_all(&f).await.unwrap();
        sent.extend_from_slice(&f);
    }
    let msgs = ws_messages(&mut rx, 4).await;
    // Each direction is recorded by its own pump, so the two directions
    // interleave freely (both client frames may be recorded before the
    // first echo); within one direction the order is the wire order, and
    // with context takeover a reordered pair could not even be decoded.
    for dir in [WsDirection::ToServer, WsDirection::ToClient] {
        let one_way: Vec<_> = msgs.iter().filter(|m| m.direction == dir).collect();
        assert_eq!(one_way.len(), 2, "{dir:?}: {msgs:?}");
        for (m, want) in one_way
            .iter()
            .zip(["compress me compress me", "compress me again"])
        {
            assert!(m.compressed && m.decoded, "{m:?}");
            assert_eq!(std::str::from_utf8(&m.payload).unwrap(), want, "{dir:?}");
            assert!(m.note.is_none());
        }
        assert!(
            one_way[0].seq < one_way[1].seq,
            "{dir:?}: seq follows the wire"
        );
    }
    // Compressed bytes reached the server exactly as sent (the origin notes
    // them on its own task).
    let deadline = std::time::Instant::now() + WAIT;
    while origin.received.lock().unwrap().len() < sent.len() && std::time::Instant::now() < deadline
    {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(*origin.received.lock().unwrap(), sent);
}

#[tokio::test]
async fn ws_interception_strips_deflate_and_edits_drops_forwards() {
    let pki = pki();
    let origin = raw_origin(None, RawMode::Echo).await;
    let (etx, mut erx) = mpsc::unbounded_channel();
    let controller = InterceptController::new(
        InterceptConfig {
            enabled: true,
            requests: false,
            ws_to_server: true,
            ..InterceptConfig::default()
        },
        Arc::new(PassThrough),
        etx,
    )
    .unwrap();
    let handle: InterceptHandle = controller.handle();
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(controller), |_| {}).await;
    let mut tcp = raw_client(
        proxy.local_addr(),
        origin.addr,
        "Sec-WebSocket-Extensions: permessage-deflate; client_max_window_bits\r\n",
    )
    .await;
    let hs = String::from_utf8(origin.handshake.lock().unwrap().clone()).unwrap();
    assert!(
        !hs.to_ascii_lowercase().contains("permessage-deflate"),
        "{hs}"
    );

    // Edit.
    tcp.write_all(&encode_frame(
        true,
        0,
        Opcode::Text,
        Some([1; 4]),
        b"secret",
    ))
    .await
    .unwrap();
    let (id, kind, s) = next_item(&mut erx).await;
    assert_eq!(kind, InterceptKind::WsToServer);
    assert_eq!(s.method, "text");
    assert!(s.url.starts_with("ws://127.0.0.1:"), "{}", s.url);
    assert_eq!(
        handle.get(id).unwrap().as_bytes(),
        b"secret",
        "the payload is the parked message"
    );
    handle
        .forward(
            id,
            Some(HttpMessage::new(MessageKind::Request, b"edited!".to_vec())),
        )
        .unwrap();
    // The raw echo server returns the new client frame verbatim (masked;
    // the proxy notes that, and relays it).
    let back = read_n(&mut tcp, 2 + 4 + 7).await;
    let h = frame::parse_header(&back).unwrap().unwrap();
    let mut p = back[h.header_len..].to_vec();
    frame::apply_mask(&mut p, h.mask.unwrap(), 0);
    assert_eq!(p, b"edited!");

    // Drop, then forward unchanged.
    tcp.write_all(&encode_frame(true, 0, Opcode::Text, Some([2; 4]), b"gone"))
        .await
        .unwrap();
    let (id, ..) = next_item(&mut erx).await;
    handle.drop(id).unwrap();
    let keep = encode_frame(true, 0, Opcode::Binary, Some([3; 4]), b"\x00kept");
    tcp.write_all(&keep).await.unwrap();
    let (id, kind, s) = next_item(&mut erx).await;
    assert_eq!(
        (kind, s.method.as_str()),
        (InterceptKind::WsToServer, "binary")
    );
    handle.forward(id, None).unwrap();
    assert_eq!(read_n(&mut tcp, keep.len()).await, keep);

    let msgs: Vec<_> = ws_messages(&mut rx, 5)
        .await
        .into_iter()
        .filter(|m| m.direction == WsDirection::ToServer)
        .collect();
    assert_eq!(msgs.len(), 3);
    assert!(msgs[0].edited && !msgs[0].dropped);
    assert_eq!(msgs[0].original.as_deref(), Some(&b"secret"[..]));
    assert_eq!(&msgs[0].payload[..], b"edited!");
    assert!(msgs[1].dropped);
    assert!(!msgs[2].edited && !msgs[2].dropped);
    assert_eq!(msgs[2].raw, Bytes::from(keep));
    // Server → client was not intercepted (off by default).
    assert!(handle.pending().is_empty());
}

#[tokio::test]
async fn oversize_message_is_streamed_and_recorded_truncated() {
    let pki = pki();
    let origin = echo_origin(None).await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |c| {
        c.websocket.max_message = 1024;
    })
    .await;
    let tcp = tunnel(proxy.local_addr(), &origin.to_string()).await;
    let (mut ws, _) = tokio_tungstenite::client_async(format!("ws://{origin}/big"), tcp)
        .await
        .unwrap();
    let big: Vec<u8> = (0..5000u32).map(|i| (i % 251) as u8).collect();
    ws.send(Message::binary(big.clone())).await.unwrap();
    assert_eq!(
        ws.next().await.unwrap().unwrap(),
        Message::binary(big.clone())
    );
    let msgs = ws_messages(&mut rx, 2).await;
    for m in &msgs {
        assert!(m.truncated);
        assert_eq!(m.payload.len(), 1024);
        assert_eq!(&m.payload[..], &big[..1024]);
        assert_eq!(m.raw.len(), 1024);
        assert_eq!(m.wire_len, 5000);
    }
}

#[tokio::test]
async fn malformed_frames_are_relayed_with_notes_and_never_panic() {
    let pki = pki();
    let origin = raw_origin(None, RawMode::Echo).await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let mut tcp = raw_client(proxy.local_addr(), origin.addr, "").await;

    let bad_opcode = encode_frame(true, 0, Opcode::Reserved(0x3), Some([1; 4]), b"x");
    let unmasked = encode_frame(true, 0, Opcode::Text, None, b"plain");
    let both = [bad_opcode.clone(), unmasked.clone()].concat();
    tcp.write_all(&both).await.unwrap();
    // Relayed both ways untouched (the echo server is not picky).
    assert_eq!(read_n(&mut tcp, both.len()).await, both);
    let msgs = ws_messages(&mut rx, 4).await;
    let notes = |dir| -> Vec<Option<String>> {
        msgs.iter()
            .filter(|m| m.direction == dir)
            .map(|m| m.note.clone())
            .collect()
    };
    assert_eq!(
        notes(WsDirection::ToServer),
        vec![
            Some("reserved opcode".to_owned()),
            Some("unmasked client frame".to_owned())
        ]
    );
    // Echoed: the masked reserved frame, then the (fine) unmasked text.
    assert_eq!(
        notes(WsDirection::ToClient),
        vec![Some("reserved opcode".to_owned()), None]
    );

    // A length field with the top bit set cannot be framed: the relay
    // closes both sides.
    let mut overflow = vec![0x82, 0xff];
    overflow.extend_from_slice(&u64::MAX.to_be_bytes());
    overflow.extend_from_slice(&[0; 4]);
    tcp.write_all(&overflow).await.unwrap();
    let closed = ws_closed(&mut rx).await;
    assert!(closed.error.unwrap().contains("most significant bit"));
    // The client side is closed (EOF or reset), not left hanging.
    let mut rest = Vec::new();
    let _ = tokio::time::timeout(WAIT, tcp.read_to_end(&mut rest))
        .await
        .expect("connection left open");
}

#[tokio::test]
async fn huge_claimed_length_costs_nothing_and_is_recorded_truncated() {
    let pki = pki();
    let origin = raw_origin(None, RawMode::Echo).await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |c| {
        c.websocket.max_message = 4096;
    })
    .await;
    let mut tcp = raw_client(proxy.local_addr(), origin.addr, "").await;
    // Claims 2^40 bytes, sends 10 000, then hangs up.
    let mut f = vec![0x82, 0xff];
    f.extend_from_slice(&(1u64 << 40).to_be_bytes());
    f.extend_from_slice(&[0; 4]);
    f.extend_from_slice(&vec![0xab; 10_000]);
    tcp.write_all(&f).await.unwrap();
    let echoed = read_n(&mut tcp, f.len()).await;
    assert_eq!(echoed, f);
    drop(tcp);
    let msgs = ws_messages(&mut rx, 1).await;
    let m = &msgs[0];
    assert_eq!(m.direction, WsDirection::ToServer);
    assert!(m.truncated);
    assert_eq!(m.payload.len(), 4096);
    assert_eq!(m.note.as_deref(), Some("connection closed inside a frame"));
}

#[tokio::test]
async fn recorder_links_messages_to_the_upgrade_row() {
    let pki = pki();
    let origin = echo_origin(None).await;
    let (proxy, rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let (recorder, _events) = HistoryRecorder::spawn(store.clone(), rx);
    let tcp = tunnel(proxy.local_addr(), &origin.to_string()).await;
    let (mut ws, _) = tokio_tungstenite::client_async(format!("ws://{origin}/rec"), tcp)
        .await
        .unwrap();
    ws.send(Message::text("one")).await.unwrap();
    ws.next().await.unwrap().unwrap();
    ws.close(None).await.unwrap();
    while let Some(Ok(_)) = ws.next().await {}
    drop(ws);
    proxy.shutdown().await;
    recorder.join().await.unwrap();

    let rows = store.ws_query(WsQuery::default()).await.unwrap();
    assert_eq!(rows.len(), 4, "{rows:?}");
    let entry = rows[0].entry;
    assert!(rows.iter().all(|r| r.entry == entry));
    assert_eq!(rows[0].url, format!("ws://{origin}/rec"));
    let upgrade = store.get(entry).await.unwrap().unwrap();
    assert_eq!(upgrade.response.unwrap().status_code(), Some(101));
    let conn = store.ws_connection(entry).await.unwrap().unwrap();
    assert_eq!((conn.kept, conn.dropped), (4, 0));
    assert!(conn.closed.is_some());
    let first = rows.last().unwrap();
    let rec = store.ws_get(first.id).await.unwrap().unwrap();
    assert_eq!(&rec.payload[..], b"one");
}

// ---- QA regressions (B5 review) ----------------------------------------------

/// A controller intercepting client → server WebSocket messages only.
fn ws_controller() -> (
    InterceptController,
    InterceptHandle,
    mpsc::UnboundedReceiver<EngineEvent>,
) {
    let (etx, erx) = mpsc::unbounded_channel();
    let controller = InterceptController::new(
        InterceptConfig {
            enabled: true,
            requests: false,
            ws_to_server: true,
            ..InterceptConfig::default()
        },
        Arc::new(PassThrough),
        etx,
    )
    .unwrap();
    let handle = controller.handle();
    (controller, handle, erx)
}

/// Regression: with "anything new" unticked, socket messages passed although
/// their own switch was on, because a socket's kind is never among the kinds
/// of request seen. Both directions, on a socket that is open already and on
/// one opened after.
#[tokio::test]
async fn socket_messages_stop_although_new_kinds_of_request_pass() {
    for (to_server, to_client) in [(true, false), (false, true), (true, true)] {
        let pki = pki();
        let origin = echo_origin(None).await;
        let (etx, mut erx) = mpsc::unbounded_channel();
        let controller = InterceptController::new(
            InterceptConfig {
                enabled: true,
                requests: false,
                ws_to_server: to_server,
                ws_to_client: to_client,
                ..InterceptConfig::default()
            },
            Arc::new(PassThrough),
            etx,
        )
        .unwrap();
        let handle = controller.handle();
        let (proxy, _rx) = start_proxy(&pki, Arc::new(controller), |_| {}).await;
        let mut open = raw_client(proxy.local_addr(), origin, "").await;
        handle.set_stops_new(false);
        assert!(!handle.stops_new());
        let mut later = raw_client(proxy.local_addr(), origin, "").await;
        for tcp in [&mut open, &mut later] {
            let frame = encode_frame(true, 0, Opcode::Text, Some([7; 4]), b"held");
            tcp.write_all(&frame).await.unwrap();
            // The origin echoes, so one message meets both switches.
            for (on, want) in [
                (to_server, InterceptKind::WsToServer),
                (to_client, InterceptKind::WsToClient),
            ] {
                if on {
                    let (id, kind, summary) = next_item(&mut erx).await;
                    assert_eq!(kind, want);
                    assert!(summary.request_kind.ws);
                    handle.forward(id, None).unwrap();
                }
            }
        }
        assert_eq!(handle.passed_new(), 0);
        // A pass rule still lets a socket's messages pass.
        let (id, _, summary) = {
            let frame = encode_frame(true, 0, Opcode::Text, Some([7; 4]), b"last");
            later.write_all(&frame).await.unwrap();
            next_item(&mut erx).await
        };
        handle
            .add_pass(PassRule::Kind(summary.request_kind))
            .unwrap();
        handle.forward(id, None).unwrap();
        let frame = encode_frame(true, 0, Opcode::Text, Some([7; 4]), b"passes");
        open.write_all(&frame).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(handle.pending().is_empty());
    }
}

/// Regression: a Close arriving while the fragments of a message were
/// held for intercept was relayed first, so the peer got data after the
/// Close. The held fragments now go out first.
#[tokio::test]
async fn close_does_not_overtake_held_fragments() {
    let pki = pki();
    let origin = raw_origin(None, RawMode::Echo).await;
    let (controller, handle, _erx) = ws_controller();
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(controller), |_| {}).await;
    let mut tcp = raw_client(proxy.local_addr(), origin.addr, "").await;
    let first = encode_frame(false, 0, Opcode::Text, Some([4; 4]), b"part");
    let close = encode_frame(true, 0, Opcode::Close, Some([5; 4]), b"\x03\xe8");
    tcp.write_all(&first).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    tcp.write_all(&close).await.unwrap();
    let expect = [first.clone(), close.clone()].concat();
    assert_eq!(read_n(&mut tcp, expect.len()).await, expect);
    assert!(handle.pending().is_empty(), "nothing left parked");
    let close_msg = ws_messages(&mut rx, 2)
        .await
        .into_iter()
        .find(|m| m.direction == WsDirection::ToServer && m.opcode == Opcode::Close)
        .unwrap();
    assert!(close_msg.note.is_none(), "{close_msg:?}");
}

/// A Close whose reason is not UTF-8 is relayed and noted.
#[tokio::test]
async fn close_with_invalid_reason_is_relayed_and_noted() {
    let pki = pki();
    let origin = raw_origin(None, RawMode::Echo).await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let mut tcp = raw_client(proxy.local_addr(), origin.addr, "").await;
    let close = encode_frame(true, 0, Opcode::Close, Some([6; 4]), b"\x03\xe8\xff\xfe");
    tcp.write_all(&close).await.unwrap();
    assert_eq!(read_n(&mut tcp, close.len()).await, close);
    let m = ws_messages(&mut rx, 1).await.remove(0);
    assert_eq!(m.opcode, Opcode::Close);
    assert_eq!(m.note.as_deref(), Some("close reason is not UTF-8"));
}

/// Regression: a message held for intercept whose sender then hung up
/// vanished from history; it is now recorded as dropped.
#[tokio::test]
async fn held_message_of_a_departed_sender_is_recorded_as_dropped() {
    let pki = pki();
    let origin = raw_origin(None, RawMode::Echo).await;
    let (controller, handle, mut erx) = ws_controller();
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(controller), |_| {}).await;
    let mut tcp = raw_client(proxy.local_addr(), origin.addr, "").await;
    tcp.write_all(&encode_frame(true, 0, Opcode::Text, Some([7; 4]), b"held"))
        .await
        .unwrap();
    let _ = next_item(&mut erx).await;
    drop(tcp);
    let m = ws_messages(&mut rx, 1).await.remove(0);
    assert!(m.dropped);
    assert_eq!(&m.payload[..], b"held");
    assert_eq!(
        m.note.as_deref(),
        Some("sender closed while held for intercept")
    );
    let _ = ws_closed(&mut rx).await;
    assert!(handle.pending().is_empty());
}

/// Regression: once the server hung up, a client that kept its socket open
/// pinned the relay (two sockets and a task) forever. The other side now
/// gets `idle_timeout` to follow.
#[tokio::test]
async fn relay_ends_when_one_side_lingers_after_the_other_closed() {
    let pki = pki();
    // Answers the handshake, then closes at once.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let mut conn = BufConn::new(Box::new(tcp) as BoxIo, None);
            if h1::read_head(&mut conn, 1 << 16, true).await.is_ok() {
                let _ = conn
                    .write_all(
                        b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\
                          Connection: Upgrade\r\n\r\n",
                    )
                    .await;
            }
        }
    });
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |c| {
        c.idle_timeout = Duration::from_millis(300);
    })
    .await;
    let mut tcp = raw_client(proxy.local_addr(), addr, "").await;
    // The client sees the server's EOF but keeps its own side open.
    let mut rest = Vec::new();
    tokio::time::timeout(WAIT, tcp.read_to_end(&mut rest))
        .await
        .expect("server EOF not relayed")
        .unwrap();
    let closed = ws_closed(&mut rx).await;
    assert_eq!(closed.error, None);
    drop(tcp);
}

/// Regression (QA-122): a server that sent Close but kept TCP open pinned
/// the relay indefinitely, because the linger timer only started at EOF.
/// A Close in either direction now starts it too.
#[tokio::test]
async fn relay_ends_when_a_close_is_never_followed_by_eof() {
    let pki = pki();
    // Answers the handshake, sends Close(1000), then holds the socket open.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut conn = BufConn::new(Box::new(tcp) as BoxIo, None);
                if h1::read_head(&mut conn, 1 << 16, true).await.is_ok() {
                    let mut out = b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\
                          Connection: Upgrade\r\n\r\n"
                        .to_vec();
                    out.extend(encode_frame(true, 0, Opcode::Close, None, b"\x03\xe8"));
                    let _ = conn.write_all(&out).await;
                }
                std::future::pending::<()>().await;
                drop(conn);
            });
        }
    });
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |c| {
        c.idle_timeout = Duration::from_millis(300);
    })
    .await;
    let mut tcp = raw_client(proxy.local_addr(), addr, "").await;
    // The client reads the Close and stays silent with its socket open.
    let close = encode_frame(true, 0, Opcode::Close, None, b"\x03\xe8");
    assert_eq!(read_n(&mut tcp, close.len()).await, close);
    let closed = ws_closed(&mut rx).await;
    assert_eq!(closed.error, None);
    assert_eq!(closed.messages, 1);
    // The relay let go of the client socket.
    let mut rest = Vec::new();
    tokio::time::timeout(WAIT, tcp.read_to_end(&mut rest))
        .await
        .expect("client socket not released")
        .unwrap();
}
