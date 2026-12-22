//! Integration tests for the upstream client and the MITM proxy, against
//! in-process origin servers on ephemeral loopback ports (no internet).
#![allow(clippy::unwrap_used, clippy::expect_used)] // test helpers fail loudly

use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use hexe_core::cert::CertAuthority;
use hexe_core::http::HttpMessage;
use hexe_core::net::h1::{self, BodyReader};
use hexe_core::net::io::{BoxIo, BufConn};
use hexe_core::net::tls::{self as ntls, UpstreamTls, ALPN_H2, ALPN_HTTP11};
use hexe_core::net::{Client, ClientConfig, Protocol, Scheme, SendOptions, Target};
use hexe_core::proxy::{
    BoxFuture, ConnectContext, ConnectDecision, ExchangeContext, ExchangeOutcome, PassThrough,
    ProxyConfig, ProxyErrorKind, ProxyExchange, ProxyHandle, ProxyHooks, ProxyServer,
    RequestDecision,
};
use hexe_core::EngineEvent;
use rustls::pki_types::ServerName;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_rustls::{TlsAcceptor, TlsConnector};
use x509_parser::extensions::GeneralName;
use x509_parser::prelude::*;

const WAIT: Duration = Duration::from_secs(10);

// ---- origin servers ----------------------------------------------------

type Handler = Arc<dyn Fn(&HttpMessage) -> Vec<u8> + Send + Sync>;

/// An origin that records every request it receives, byte for byte.
struct Origin {
    addr: SocketAddr,
    seen: Arc<Mutex<Vec<Vec<u8>>>>,
    conns: Arc<AtomicUsize>,
}

impl Origin {
    fn seen(&self) -> Vec<Vec<u8>> {
        self.seen.lock().unwrap().clone()
    }
}

/// `200 OK` whose body is the raw request the origin received.
fn echo() -> Handler {
    Arc::new(|req: &HttpMessage| {
        let mut out = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nX-Origin: h1\r\n\r\n",
            req.len()
        )
        .into_bytes();
        out.extend_from_slice(req.as_bytes());
        out
    })
}

fn fixed(resp: &'static [u8]) -> Handler {
    Arc::new(move |_| resp.to_vec())
}

async fn spawn_origin(tls: Option<Arc<rustls::ServerConfig>>, handler: Handler) -> Origin {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let conns = Arc::new(AtomicUsize::new(0));
    let (seen2, conns2) = (seen.clone(), conns.clone());
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            conns2.fetch_add(1, Ordering::SeqCst);
            let (seen, handler, tls) = (seen2.clone(), handler.clone(), tls.clone());
            tokio::spawn(async move {
                let (io, is_h2): (BoxIo, bool) = match tls {
                    None => (Box::new(tcp), false),
                    Some(cfg) => {
                        let Ok(s) = TlsAcceptor::from(cfg).accept(tcp).await else {
                            return;
                        };
                        let h2 = s.get_ref().1.alpn_protocol() == Some(ALPN_H2);
                        (Box::new(s), h2)
                    }
                };
                if is_h2 {
                    serve_h2_origin(io, seen).await;
                } else {
                    serve_h1_origin(io, seen, handler).await;
                }
            });
        }
    });
    Origin { addr, seen, conns }
}

async fn serve_h1_origin(io: BoxIo, seen: Arc<Mutex<Vec<Vec<u8>>>>, handler: Handler) {
    let mut conn = BufConn::new(io, None);
    loop {
        let Ok(head) = h1::read_head(&mut conn, 1 << 20, true).await else {
            return;
        };
        let msg = HttpMessage::request(head.clone());
        let mut reader = BodyReader::new(h1::request_framing(&msg).unwrap(), 1 << 20);
        let body = h1::read_body_limited(&mut conn, &mut reader, usize::MAX)
            .await
            .unwrap();
        let mut raw = head.to_vec();
        raw.extend_from_slice(&body.raw);
        seen.lock().unwrap().push(raw.clone());
        let resp = handler(&HttpMessage::request(raw));
        if conn.write_all(&resp).await.is_err() {
            return;
        }
        if resp.starts_with(b"HTTP/1.1 101") {
            // Echo raw bytes from now on.
            let (mut io, buffered) = conn.into_parts();
            let _ = io.write_all(&buffered).await;
            let mut buf = [0u8; 1024];
            while let Ok(n) = io.read(&mut buf).await {
                if n == 0 || io.write_all(&buf[..n]).await.is_err() {
                    return;
                }
            }
            return;
        }
        let resp_msg = HttpMessage::response(resp);
        if h1::wants_close(&resp_msg)
            || h1::response_framing(&resp_msg, msg.method().unwrap()).unwrap()
                == h1::Framing::UntilClose
        {
            conn.shutdown().await;
            return;
        }
    }
}

/// HTTP/2 origin: answers `200` with `x-origin: h2` and a body describing
/// the request.
async fn serve_h2_origin(io: BoxIo, seen: Arc<Mutex<Vec<Vec<u8>>>>) {
    let Ok(mut conn) = h2::server::handshake(io).await else {
        return;
    };
    while let Some(Ok((req, mut respond))) = conn.accept().await {
        let seen = seen.clone();
        tokio::spawn(async move {
            let (parts, mut body) = req.into_parts();
            let mut data = Vec::new();
            while let Some(Ok(chunk)) = body.data().await {
                let _ = body.flow_control().release_capacity(chunk.len());
                data.extend_from_slice(&chunk);
            }
            let desc = format!(
                "{} {} body={}",
                parts.method,
                parts.uri,
                String::from_utf8_lossy(&data)
            );
            seen.lock().unwrap().push(desc.clone().into_bytes());
            let resp = http::Response::builder()
                .status(200)
                .header("x-origin", "h2")
                .body(())
                .unwrap();
            let mut stream = respond.send_response(resp, false).unwrap();
            stream.send_data(Bytes::from(desc), true).unwrap();
        });
    }
}

struct Pki {
    _dirs: (tempfile::TempDir, tempfile::TempDir),
    /// The hexe CA the proxy intercepts with.
    hexe: Arc<CertAuthority>,
    /// A separate CA that signs the HTTPS origin's certificate.
    origin: Arc<CertAuthority>,
}

fn pki() -> Pki {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let hexe = Arc::new(CertAuthority::load_or_create(a.path()).unwrap());
    let origin = Arc::new(CertAuthority::load_or_create(b.path()).unwrap());
    Pki {
        _dirs: (a, b),
        hexe,
        origin,
    }
}

fn origin_tls(pki: &Pki, alpn: &[&[u8]]) -> Arc<rustls::ServerConfig> {
    let leaf = pki.origin.leaf_for("localhost").unwrap();
    Arc::new(ntls::server_config(&leaf, alpn).unwrap())
}

// ---- proxy + client helpers ----------------------------------------------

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

async fn connect(addr: SocketAddr) -> BufConn<BoxIo> {
    let tcp = TcpStream::connect(addr).await.unwrap();
    BufConn::new(Box::new(tcp), Some(WAIT))
}

/// Reads one response (head + raw body) from `conn`.
async fn read_response(conn: &mut BufConn<BoxIo>, method: &[u8]) -> HttpMessage {
    let head = h1::read_head(conn, 1 << 20, false).await.unwrap();
    let msg = HttpMessage::response(head.clone());
    let mut reader = BodyReader::new(h1::response_framing(&msg, method).unwrap(), 1 << 20);
    let body = h1::read_body_limited(conn, &mut reader, usize::MAX)
        .await
        .unwrap();
    let mut raw = BytesMut::from(&head[..]);
    raw.extend_from_slice(&body.raw);
    HttpMessage::response(raw.freeze())
}

async fn next_exchange(rx: &mut mpsc::UnboundedReceiver<EngineEvent>) -> ProxyExchange {
    loop {
        match tokio::time::timeout(WAIT, rx.recv())
            .await
            .unwrap()
            .unwrap()
        {
            EngineEvent::ProxyExchange(x) => return *x,
            other => eprintln!("skipping {other:?}"),
        }
    }
}

async fn next_error(
    rx: &mut mpsc::UnboundedReceiver<EngineEvent>,
) -> hexe_core::proxy::ProxyErrorEvent {
    loop {
        match tokio::time::timeout(WAIT, rx.recv())
            .await
            .unwrap()
            .unwrap()
        {
            EngineEvent::ProxyError(e) => return *e,
            other => eprintln!("skipping {other:?}"),
        }
    }
}

/// Sends `CONNECT authority`, expects 200, and returns the stream.
async fn tunnel_io(proxy: SocketAddr, authority: &str) -> TcpStream {
    let mut tcp = TcpStream::connect(proxy).await.unwrap();
    tcp.write_all(format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n\r\n").as_bytes())
        .await
        .unwrap();
    // Read exactly the head byte by byte so nothing after it is consumed.
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut b = [0u8; 1];
        assert_eq!(
            tcp.read(&mut b).await.unwrap(),
            1,
            "proxy closed during CONNECT"
        );
        head.push(b[0]);
    }
    assert!(
        head.starts_with(b"HTTP/1.1 200"),
        "{:?}",
        String::from_utf8_lossy(&head)
    );
    tcp
}

fn hexe_client_tls(pki: &Pki, alpn: &[&[u8]]) -> TlsConnector {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(pki.hexe.cert_der().clone()).unwrap();
    let mut cfg = rustls::ClientConfig::builder_with_provider(ntls::provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    cfg.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
    TlsConnector::from(Arc::new(cfg))
}

fn san_dns_names(der: &[u8]) -> Vec<String> {
    let (_, cert) = parse_x509_certificate(der).unwrap();
    let san = cert.subject_alternative_name().unwrap().unwrap();
    san.value
        .general_names
        .iter()
        .filter_map(|n| match n {
            GeneralName::DNSName(d) => Some((*d).to_owned()),
            _ => None,
        })
        .collect()
}

// ---- upstream client --------------------------------------------------------

#[tokio::test]
async fn client_send_puts_exact_bytes_on_the_wire() {
    let origin = spawn_origin(None, echo()).await;
    let client = Client::new(ClientConfig::default()).unwrap();
    let raw = b"GET /p?q=1 HTTP/1.1\r\nhOsT: x\r\nX-Dup: 1\r\nx-dup:2\r\nX-Dup:  3 \r\n\r\n";
    let target = Target::new(Scheme::Http, "127.0.0.1", origin.addr.port());
    let x = client
        .send(
            &target,
            &HttpMessage::request(raw.to_vec()),
            &SendOptions::default(),
        )
        .await
        .unwrap();
    assert_eq!(origin.seen(), vec![raw.to_vec()]);
    assert_eq!(x.request.as_bytes(), raw);
    assert_eq!(x.response.status_code(), Some(200));
    assert_eq!(x.response.body(), raw);
    assert_eq!(x.protocol, Protocol::Http1);
    assert!(x.timings.connect.is_some());
    assert!(x.timings.ttfb.is_some());
    assert!(x.timings.total >= x.timings.ttfb.unwrap());
    assert!(!x.response_truncated);
}

#[tokio::test]
async fn client_connection_reuse_and_truncation() {
    let origin = spawn_origin(None, echo()).await;
    let client = Client::new(ClientConfig::default()).unwrap();
    let target = Target::new(Scheme::Http, "127.0.0.1", origin.addr.port());
    let mut conn = client.connect(&target, false).await.unwrap();
    let req = HttpMessage::request(b"GET /1 HTTP/1.1\r\nHost: x\r\n\r\n".to_vec());
    let first = conn.send(&req, &SendOptions::default()).await.unwrap();
    assert!(first.timings.connect.is_some());
    assert!(conn.is_reusable());
    let opts = SendOptions {
        max_response_body: Some(4),
        ..SendOptions::default()
    };
    // The echoed body spans several reads, so the limit is hit mid-body.
    let pad = "a".repeat(100_000);
    let big = HttpMessage::request(format!("GET /2 HTTP/1.1\r\nX-Pad: {pad}\r\n\r\n").into_bytes());
    let second = conn.send(&big, &opts).await.unwrap();
    assert!(second.timings.connect.is_none());
    assert!(second.response_truncated);
    assert!(!conn.is_reusable());
    assert_eq!(origin.conns.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn client_send_is_cancellable() {
    // A server that accepts and never answers.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((s, _)) = listener.accept().await {
            held.push(s);
        }
    });
    let client = Client::new(ClientConfig::default()).unwrap();
    let token = tokio_util::sync::CancellationToken::new();
    let opts = SendOptions {
        cancel: Some(token.clone()),
        ..SendOptions::default()
    };
    let t = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        t.cancel();
    });
    let target = Target::new(Scheme::Http, "127.0.0.1", addr.port());
    let req = HttpMessage::request(b"GET / HTTP/1.1\r\n\r\n".to_vec());
    let err = client.send(&target, &req, &opts).await.unwrap_err();
    assert!(matches!(err, hexe_core::net::NetError::Cancelled), "{err}");
}

#[tokio::test]
async fn client_https_verifies_and_negotiates_h2() {
    let pki = pki();
    let origin = spawn_origin(Some(origin_tls(&pki, &[ALPN_H2, ALPN_HTTP11])), echo()).await;
    let trusted = Client::new(ClientConfig {
        tls: UpstreamTls::Verify {
            extra_roots: vec![pki.origin.cert_der().clone()],
        },
        ..ClientConfig::default()
    })
    .unwrap();
    let target = Target::new(Scheme::Https, "localhost", origin.addr.port());

    // HTTP/1.1 text: only http/1.1 is offered, bytes are exact.
    let raw = b"GET /h1 HTTP/1.1\r\nHost: localhost\r\nX-Case: A\r\n\r\n";
    let x = trusted
        .send(
            &target,
            &HttpMessage::request(raw.to_vec()),
            &SendOptions::default(),
        )
        .await
        .unwrap();
    assert_eq!(x.protocol, Protocol::Http1);
    assert_eq!(x.response.body(), raw);
    let tls = x.tls.unwrap();
    assert_eq!(tls.alpn.as_deref(), Some("http/1.1"));
    assert!(x.timings.tls.is_some());

    // HTTP/2 text: h2 is negotiated and framed.
    let h2req = HttpMessage::h2_request(b"POST", b"localhost", b"/h2?a=1", &[], b"hi");
    let x = trusted
        .send(&target, &h2req, &SendOptions::default())
        .await
        .unwrap();
    assert_eq!(x.protocol, Protocol::Http2);
    assert_eq!(x.response.status_code(), Some(200));
    assert_eq!(x.response.header_value("x-origin"), Some(&b"h2"[..]));
    assert!(x
        .response
        .body()
        .starts_with(b"POST https://localhost/h2?a=1"));

    // The default (webpki roots) rejects the private origin CA.
    let strict = Client::new(ClientConfig::default()).unwrap();
    let err = strict
        .send(
            &target,
            &HttpMessage::request(raw.to_vec()),
            &SendOptions::default(),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, hexe_core::net::NetError::Tls { .. }), "{err}");

    // ... and the clearly-named insecure mode accepts it.
    let insecure = Client::new(ClientConfig {
        tls: UpstreamTls::InsecureNoVerify,
        ..ClientConfig::default()
    })
    .unwrap();
    insecure
        .send(
            &target,
            &HttpMessage::request(raw.to_vec()),
            &SendOptions::default(),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn client_downgrades_h2_text_for_h1_server() {
    let pki = pki();
    let origin = spawn_origin(Some(origin_tls(&pki, &[ALPN_HTTP11])), echo()).await;
    let client = Client::new(ClientConfig {
        tls: UpstreamTls::Verify {
            extra_roots: vec![pki.origin.cert_der().clone()],
        },
        ..ClientConfig::default()
    })
    .unwrap();
    let target = Target::new(Scheme::Https, "localhost", origin.addr.port());
    let h2req = HttpMessage::h2_request(b"GET", b"localhost", b"/d", &[(b"x-a", b"1")], b"");
    let x = client
        .send(&target, &h2req, &SendOptions::default())
        .await
        .unwrap();
    assert_eq!(x.protocol, Protocol::Http1);
    let expected = b"GET /d HTTP/1.1\r\nHost: localhost\r\nx-a: 1\r\n\r\n";
    assert_eq!(x.request.as_bytes(), expected);
    assert_eq!(origin.seen(), vec![expected.to_vec()]);
}

// ---- plain HTTP proxying ------------------------------------------------------

#[tokio::test]
async fn absolute_form_get_and_post_are_forwarded_byte_exact() {
    let pki = pki();
    let origin = spawn_origin(None, echo()).await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let port = origin.addr.port();
    let mut c = connect(proxy.local_addr()).await;

    let get = format!(
        "GET http://127.0.0.1:{port}/a/b?x=1&y=%20 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\
         USER-AGENT: t\r\nX-Dup: one\r\nx-dup: two\r\nX-Dup:three\r\n\r\n"
    );
    c.write_all(get.as_bytes()).await.unwrap();
    let resp = read_response(&mut c, b"GET").await;
    let expected_get = format!(
        "GET /a/b?x=1&y=%20 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\
         USER-AGENT: t\r\nX-Dup: one\r\nx-dup: two\r\nX-Dup:three\r\n\r\n"
    );
    assert_eq!(resp.body(), expected_get.as_bytes());

    let post = format!(
        "POST http://127.0.0.1:{port} HTTP/1.1\r\nHost: h\r\nContent-Length: 7\r\n\r\na=1&b=2"
    );
    c.write_all(post.as_bytes()).await.unwrap();
    let resp = read_response(&mut c, b"POST").await;
    assert_eq!(
        resp.body(),
        b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 7\r\n\r\na=1&b=2"
    );
    assert_eq!(origin.seen().len(), 2);
    // Keep-alive on both sides: one client connection, one upstream connection.
    assert_eq!(origin.conns.load(Ordering::SeqCst), 1);

    let x1 = next_exchange(&mut rx).await;
    let x2 = next_exchange(&mut rx).await;
    assert!(x2.id > x1.id);
    assert_eq!(x1.request.as_bytes(), expected_get.as_bytes());
    assert_eq!(x1.target, Target::new(Scheme::Http, "127.0.0.1", port));
    assert_eq!(x1.outcome, ExchangeOutcome::Completed);
    assert_eq!(x1.client_protocol, Protocol::Http1);
    assert_eq!(x1.response.as_ref().unwrap().status_code(), Some(200));
    assert!(x1.timings.connect.is_some());
    assert!(x2.timings.connect.is_none(), "upstream connection reused");
    proxy.shutdown().await;
}

#[tokio::test]
async fn chunked_bodies_round_trip_byte_exact() {
    let pki = pki();
    let chunked_resp: &'static [u8] = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n\
        4;name=val\r\nWiki\r\n5\r\npedia\r\n0\r\nX-Trailer: t\r\n\r\n";
    let origin = spawn_origin(None, fixed(chunked_resp)).await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let port = origin.addr.port();
    let mut c = connect(proxy.local_addr()).await;
    let req = format!(
        "POST http://127.0.0.1:{port}/c HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\n\
         3;x=y\r\nabc\r\nA\r\n0123456789\r\n0\r\n\r\n"
    );
    c.write_all(req.as_bytes()).await.unwrap();
    let resp = read_response(&mut c, b"POST").await;
    assert_eq!(resp.as_bytes(), chunked_resp);
    assert_eq!(
        origin.seen(),
        vec![
            b"POST /c HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\n\
               3;x=y\r\nabc\r\nA\r\n0123456789\r\n0\r\n\r\n"
                .to_vec()
        ]
    );
    let x = next_exchange(&mut rx).await;
    assert_eq!(x.response.unwrap().as_bytes(), chunked_resp);
    assert_eq!(
        h1::decode_chunked(x.request.body()).unwrap(),
        b"abc0123456789"
    );
}

#[tokio::test]
async fn read_until_close_head_and_204_responses() {
    let pki = pki();
    let close: &'static [u8] = b"HTTP/1.0 200 OK\r\nX: y\r\n\r\nall of this until EOF";
    let origin = spawn_origin(None, fixed(close)).await;
    let (proxy, _rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let mut c = connect(proxy.local_addr()).await;
    let req = format!(
        "GET http://127.0.0.1:{}/ HTTP/1.1\r\n\r\n",
        origin.addr.port()
    );
    c.write_all(req.as_bytes()).await.unwrap();
    let resp = read_response(&mut c, b"GET").await;
    assert_eq!(resp.as_bytes(), close);

    let head_resp: &'static [u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 1234\r\n\r\n";
    let origin = spawn_origin(None, fixed(head_resp)).await;
    let mut c = connect(proxy.local_addr()).await;
    for method in ["HEAD", "HEAD"] {
        let req = format!(
            "{method} http://127.0.0.1:{}/ HTTP/1.1\r\n\r\n",
            origin.addr.port()
        );
        c.write_all(req.as_bytes()).await.unwrap();
        let resp = tokio::time::timeout(WAIT, read_response(&mut c, b"HEAD"))
            .await
            .unwrap();
        assert_eq!(resp.as_bytes(), head_resp);
    }
}

#[tokio::test]
async fn expect_continue_is_answered() {
    let pki = pki();
    let origin = spawn_origin(None, echo()).await;
    let (proxy, _rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let mut c = connect(proxy.local_addr()).await;
    let head = format!(
        "PUT http://127.0.0.1:{}/u HTTP/1.1\r\nContent-Length: 3\r\nExpect: 100-continue\r\n\r\n",
        origin.addr.port()
    );
    c.write_all(head.as_bytes()).await.unwrap();
    let interim = h1::read_head(&mut c, 1 << 16, false).await.unwrap();
    assert_eq!(&interim[..], b"HTTP/1.1 100 Continue\r\n\r\n");
    c.write_all(b"xyz").await.unwrap();
    let resp = read_response(&mut c, b"PUT").await;
    assert!(resp.body().ends_with(b"\r\n\r\nxyz"));
}

#[tokio::test]
async fn large_bodies_stream_through_and_are_flagged() {
    let pki = pki();
    let big: Vec<u8> = (0..50_000u32).map(|i| (i % 251) as u8).collect();
    let origin = spawn_origin(None, echo()).await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |c| c.max_body = 1000).await;
    let mut c = connect(proxy.local_addr()).await;
    let mut req = format!(
        "POST http://127.0.0.1:{}/big HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
        origin.addr.port(),
        big.len()
    )
    .into_bytes();
    req.extend_from_slice(&big);
    let mut expected = format!(
        "POST /big HTTP/1.1\r\nContent-Length: {}\r\n\r\n",
        big.len()
    )
    .into_bytes();
    expected.extend_from_slice(&big);
    c.write_all(&req).await.unwrap();
    let resp = read_response(&mut c, b"POST").await;
    assert!(resp.body().ends_with(&big));
    let seen = origin.seen();
    assert_eq!(seen[0], expected);
    let x = next_exchange(&mut rx).await;
    assert!(x.request_truncated);
    assert!(x.response_truncated);
    assert!(x.request.len() < seen[0].len());
}

// ---- hooks ----------------------------------------------------------------------

struct AddHeader;

impl ProxyHooks for AddHeader {
    fn on_request<'a>(
        &'a self,
        _ctx: &'a ExchangeContext,
        mut request: HttpMessage,
    ) -> BoxFuture<'a, RequestDecision> {
        Box::pin(async move {
            if request.path() == Some(&b"/drop"[..]) {
                return RequestDecision::Drop;
            }
            if request.path() == Some(&b"/local"[..]) {
                return RequestDecision::Respond(HttpMessage::response(
                    b"HTTP/1.1 418 Teapot\r\nContent-Length: 2\r\n\r\nhi".to_vec(),
                ));
            }
            request.add_header("X-Hooked", b"yes").unwrap();
            RequestDecision::Forward(request)
        })
    }
}

#[tokio::test]
async fn on_request_can_modify_drop_and_respond() {
    let pki = pki();
    let origin = spawn_origin(None, echo()).await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(AddHeader), |_| {}).await;
    let port = origin.addr.port();

    let mut c = connect(proxy.local_addr()).await;
    c.write_all(format!("GET http://127.0.0.1:{port}/m HTTP/1.1\r\nHost: h\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let resp = read_response(&mut c, b"GET").await;
    assert!(String::from_utf8_lossy(resp.body()).contains("X-Hooked: yes\r\n"));
    assert!(next_exchange(&mut rx)
        .await
        .request
        .header("x-hooked")
        .is_some());

    c.write_all(format!("GET http://127.0.0.1:{port}/local HTTP/1.1\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let resp = read_response(&mut c, b"GET").await;
    assert_eq!(resp.status_code(), Some(418));
    assert_eq!(
        next_exchange(&mut rx).await.outcome,
        ExchangeOutcome::RespondedByHook
    );

    c.write_all(format!("GET http://127.0.0.1:{port}/drop HTTP/1.1\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let x = next_exchange(&mut rx).await;
    assert_eq!(x.outcome, ExchangeOutcome::RequestDropped);
    assert!(x.response.is_none());
    // The client connection is closed without a response.
    assert_eq!(c.fill().await.unwrap(), 0);
    assert_eq!(
        origin.seen().len(),
        1,
        "dropped/answered requests never reach the origin"
    );
}

// ---- errors ------------------------------------------------------------------------

#[tokio::test]
async fn upstream_connect_failure_is_502_with_event() {
    let pki = pki();
    let dead = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap()
        .local_addr()
        .unwrap();
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let mut c = connect(proxy.local_addr()).await;
    c.write_all(format!("GET http://127.0.0.1:{}/ HTTP/1.1\r\n\r\n", dead.port()).as_bytes())
        .await
        .unwrap();
    let resp = read_response(&mut c, b"GET").await;
    assert_eq!(resp.status_code(), Some(502));
    assert_eq!(
        resp.header_value("x-hexe-error"),
        Some(&b"upstream-connect"[..])
    );
    assert!(String::from_utf8_lossy(resp.body()).contains("could not connect"));
    let e = next_error(&mut rx).await;
    assert_eq!(e.kind, ProxyErrorKind::UpstreamConnect);
    assert!(e.request.is_some());
}

#[tokio::test]
async fn upstream_timeout_is_504() {
    let pki = pki();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((s, _)) = listener.accept().await {
            held.push(s);
        }
    });
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |c| {
        c.client.read_timeout = Duration::from_millis(200);
    })
    .await;
    let mut c = connect(proxy.local_addr()).await;
    c.write_all(format!("GET http://127.0.0.1:{}/ HTTP/1.1\r\n\r\n", addr.port()).as_bytes())
        .await
        .unwrap();
    let resp = read_response(&mut c, b"GET").await;
    assert_eq!(resp.status_code(), Some(504));
    assert_eq!(
        next_error(&mut rx).await.kind,
        ProxyErrorKind::UpstreamTimeout
    );
}

#[tokio::test]
async fn malformed_requests_get_400_and_431() {
    let pki = pki();
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |c| c.max_head = 1024).await;
    for garbage in [
        &b"\x16\x03\x01\x00\xa5\x01\x00\x00\xa1\x03\x03\r\n\r\n"[..],
        b"GET http://a/ HTTP/9.9\r\n\r\n",
        b"GET http://a/ HTTP/1.1\r\nno colon here\r\n\r\n",
        b"POST http://a/ HTTP/1.1\r\nContent-Length: nope\r\n\r\n",
        b"GET ftp://a/ HTTP/1.1\r\n\r\n",
        b"POST http://127.0.0.1:1/ HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n",
    ] {
        let mut c = connect(proxy.local_addr()).await;
        c.write_all(garbage).await.unwrap();
        let resp = read_response(&mut c, b"GET").await;
        assert_eq!(
            resp.status_code(),
            Some(400),
            "{:?}",
            String::from_utf8_lossy(garbage)
        );
        assert_eq!(next_error(&mut rx).await.kind, ProxyErrorKind::BadRequest);
    }
    let mut c = connect(proxy.local_addr()).await;
    let mut huge = b"GET http://a/ HTTP/1.1\r\n".to_vec();
    huge.extend(std::iter::repeat_n(b"X-Pad: aaaaaaaaaaaaaaaaaaaaa\r\n", 100).flatten());
    c.write_all(&huge).await.unwrap();
    let resp = read_response(&mut c, b"GET").await;
    assert_eq!(resp.status_code(), Some(431));
    assert_eq!(next_error(&mut rx).await.kind, ProxyErrorKind::HeadTooLarge);

    // Binary noise followed by EOF never panics and the proxy keeps serving.
    let mut c = connect(proxy.local_addr()).await;
    c.write_all(&[0u8, 255, 13, 10, 13, 10, 7]).await.unwrap();
    let _ = c.fill().await;
    let mut c = connect(proxy.local_addr()).await;
    c.write_all(b"GET /cert HTTP/1.1\r\n\r\n").await.unwrap();
    let resp = read_response(&mut c, b"GET").await;
    assert_eq!(resp.status_code(), Some(200));
    assert_eq!(resp.body(), pki.hexe.cert_pem().as_bytes());
}

// ---- CONNECT ----------------------------------------------------------------------

#[tokio::test]
async fn connect_mitm_tls_to_https_origin() {
    let pki = pki();
    let origin = spawn_origin(Some(origin_tls(&pki, &[ALPN_HTTP11])), echo()).await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let authority = format!("localhost:{}", origin.addr.port());
    let tcp = tunnel_io(proxy.local_addr(), &authority).await;
    let tls = hexe_client_tls(&pki, &[ALPN_HTTP11])
        .connect(ServerName::try_from("localhost").unwrap(), tcp)
        .await
        .unwrap();
    let leaf = tls.get_ref().1.peer_certificates().unwrap()[0].clone();
    assert_eq!(san_dns_names(&leaf), vec!["localhost".to_owned()]);

    let mut c = BufConn::new(Box::new(tls) as BoxIo, Some(WAIT));
    let raw = b"GET /secure?x=1 HTTP/1.1\r\nHost: localhost\r\nX-A: 1\r\nx-a: 2\r\n\r\n";
    c.write_all(raw).await.unwrap();
    let resp = read_response(&mut c, b"GET").await;
    assert_eq!(resp.body(), raw);
    c.write_all(raw).await.unwrap();
    let resp = read_response(&mut c, b"GET").await;
    assert_eq!(resp.body(), raw);
    assert_eq!(origin.seen(), vec![raw.to_vec(), raw.to_vec()]);

    let x = next_exchange(&mut rx).await;
    assert!(x.client_tls);
    assert_eq!(x.target.scheme, Scheme::Https);
    assert_eq!(x.target.host, "localhost");
    assert_eq!(x.tls.unwrap().alpn.as_deref(), Some("http/1.1"));
}

#[tokio::test]
async fn connect_to_ip_uses_sni_for_leaf() {
    let pki = pki();
    let origin = spawn_origin(Some(origin_tls(&pki, &[ALPN_HTTP11])), echo()).await;
    let (proxy, _rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    // CONNECT names the IP; the client verifies "localhost" via SNI, and the
    // proxy forwards that SNI upstream so the origin's cert matches too.
    let tcp = tunnel_io(
        proxy.local_addr(),
        &format!("127.0.0.1:{}", origin.addr.port()),
    )
    .await;
    let tls = hexe_client_tls(&pki, &[ALPN_HTTP11])
        .connect(ServerName::try_from("localhost").unwrap(), tcp)
        .await
        .unwrap();
    let leaf = tls.get_ref().1.peer_certificates().unwrap()[0].clone();
    assert_eq!(san_dns_names(&leaf), vec!["localhost".to_owned()]);
    let mut c = BufConn::new(Box::new(tls) as BoxIo, Some(WAIT));
    c.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .await
        .unwrap();
    assert_eq!(read_response(&mut c, b"GET").await.status_code(), Some(200));
}

#[tokio::test]
async fn connect_to_non_tls_port_tunnels_raw() {
    let pki = pki();
    // A raw echo server (not HTTP).
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut r, mut w) = s.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    let (proxy, _rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let mut tcp = tunnel_io(proxy.local_addr(), &addr.to_string()).await;
    tcp.write_all(b"\x00raw bytes \xff not http").await.unwrap();
    let mut buf = vec![0u8; 21];
    tcp.read_exact(&mut buf).await.unwrap();
    assert_eq!(buf, b"\x00raw bytes \xff not http");
}

/// A raw TCP echo server (not HTTP).
async fn raw_echo() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut r, mut w) = s.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    addr
}

/// Regression (B5 QA): the plaintext-in-CONNECT sniffer took any upper-case
/// word and a space for HTTP, so client-first protocols (IRC, Redis inline
/// commands, h2c prior knowledge) were parsed as HTTP heads and broke
/// instead of being tunnelled. Only a full HTTP/1 request line counts.
#[tokio::test]
async fn connect_tunnels_http_lookalikes_raw() {
    let pki = pki();
    let addr = raw_echo().await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    for probe in [
        &b"NICK hexe\r\nUSER hexe 0 * :t\r\n"[..],
        b"SET key value\r\n",
        b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n",
        b"GET /\r\n",
    ] {
        let mut tcp = tunnel_io(proxy.local_addr(), &addr.to_string()).await;
        tcp.write_all(probe).await.unwrap();
        let mut buf = vec![0u8; probe.len()];
        tokio::time::timeout(WAIT, tcp.read_exact(&mut buf))
            .await
            .unwrap_or_else(|_| panic!("{:?} not tunnelled", String::from_utf8_lossy(probe)))
            .unwrap();
        assert_eq!(buf, probe);
    }
    // Nothing was served as HTTP.
    assert!(rx.try_recv().is_err());
}

/// A server-first origin (SMTP-like): greets on accept, then echoes.
async fn greeting_origin(greeting: &'static [u8]) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            tokio::spawn(async move {
                if s.write_all(greeting).await.is_err() {
                    return;
                }
                let (mut r, mut w) = s.split();
                let _ = tokio::io::copy(&mut r, &mut w).await;
            });
        }
    });
    addr
}

/// Out of scope: every `CONNECT` is a blind tunnel.
struct TunnelAll;

impl ProxyHooks for TunnelAll {
    fn on_connect(&self, _ctx: &ConnectContext) -> ConnectDecision {
        ConnectDecision::Tunnel
    }
}

/// Regression (QA-120): after the `200`, the proxy waited for the client's
/// first byte to sniff the protocol, so a server-first protocol (SMTP, FTP,
/// IMAP, MySQL greetings) hung: the client waits for the greeting, the
/// proxy for the client. The client here only reads; nothing depends on
/// timing except that the greeting must beat the 60 s idle timeout by far.
#[tokio::test]
async fn connect_server_first_greeting_reaches_a_silent_client() {
    let pki = pki();
    let addr = greeting_origin(b"220 ready\r\n").await;
    let idle = |c: &mut ProxyConfig| c.idle_timeout = Duration::from_secs(60);
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), idle).await;
    let (blind, _blind_rx) = start_proxy(&pki, Arc::new(TunnelAll), idle).await;
    for (what, proxy) in [("in scope", &proxy), ("out of scope", &blind)] {
        let mut tcp = tunnel_io(proxy.local_addr(), &addr.to_string()).await;
        let mut banner = [0u8; 11];
        tokio::time::timeout(WAIT, tcp.read_exact(&mut banner))
            .await
            .unwrap_or_else(|_| panic!("greeting not relayed ({what})"))
            .unwrap();
        assert_eq!(&banner, b"220 ready\r\n");
        // The tunnel is raw both ways afterwards, in order.
        tcp.write_all(b"EHLO hexe\r\n").await.unwrap();
        let mut echo = [0u8; 11];
        tokio::time::timeout(WAIT, tcp.read_exact(&mut echo))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&echo, b"EHLO hexe\r\n");
    }
    // Nothing was served as HTTP.
    assert!(rx.try_recv().is_err());
}

/// A client-first protocol whose client takes its time (past the grace
/// before the upstream is dialled) is still sniffed from the client's
/// bytes: HTTP is served (on the connection dialled while waiting), and
/// lookalikes stay raw.
#[tokio::test]
async fn connect_slow_client_first_is_still_sniffed() {
    let pki = pki();
    let origin = spawn_origin(
        None,
        fixed(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"),
    )
    .await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let mut tcp = tunnel_io(proxy.local_addr(), &origin.addr.to_string()).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    tcp.write_all(b"GET /late HTTP/1.1\r\nHost: x\r\n\r\n")
        .await
        .unwrap();
    let mut c = BufConn::new(Box::new(tcp) as BoxIo, Some(WAIT));
    assert_eq!(read_response(&mut c, b"GET").await.status_code(), Some(200));
    let x = next_exchange(&mut rx).await;
    assert_eq!(x.request.path(), Some(&b"/late"[..]));
    assert_eq!(origin.seen().len(), 1);
    assert_eq!(
        origin.conns.load(Ordering::SeqCst),
        1,
        "the connection dialled while waiting serves the request"
    );

    let addr = raw_echo().await;
    for probe in [
        &b"NICK hexe\r\nUSER hexe 0 * :t\r\n"[..],
        b"SET key value\r\n",
        b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n",
    ] {
        let mut tcp = tunnel_io(proxy.local_addr(), &addr.to_string()).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        tcp.write_all(probe).await.unwrap();
        let mut buf = vec![0u8; probe.len()];
        tokio::time::timeout(WAIT, tcp.read_exact(&mut buf))
            .await
            .unwrap_or_else(|_| panic!("{:?} not tunnelled", String::from_utf8_lossy(probe)))
            .unwrap();
        assert_eq!(buf, probe);
    }
    assert!(rx.try_recv().is_err());
}

/// The method token and the rest of the request line may arrive in
/// separate segments; the request is still served (and recorded) as HTTP,
/// addressed to the CONNECT authority whatever its `Host` header says.
#[tokio::test]
async fn connect_plaintext_http_split_across_segments_uses_connect_target() {
    let pki = pki();
    let origin = spawn_origin(
        None,
        fixed(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok"),
    )
    .await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let mut tcp = tunnel_io(proxy.local_addr(), &origin.addr.to_string()).await;
    tcp.write_all(b"GE").await.unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;
    tcp.write_all(b"T /split HTTP/1.1\r\nHo").await.unwrap();
    tokio::time::sleep(Duration::from_millis(30)).await;
    tcp.write_all(b"st: in-scope.example\r\n\r\n")
        .await
        .unwrap();
    let mut c = BufConn::new(Box::new(tcp) as BoxIo, Some(WAIT));
    assert_eq!(read_response(&mut c, b"GET").await.status_code(), Some(200));
    let x = next_exchange(&mut rx).await;
    assert_eq!(x.target.host, "127.0.0.1");
    assert_eq!(x.target.port, origin.addr.port());
    assert!(!x.client_tls);
    assert_eq!(origin.seen.lock().unwrap().len(), 1);
}

/// Regression (B5 QA): a `101` to a request that asked for no upgrade was
/// honoured, turning the rest of the client connection into a blind
/// tunnel (later requests unrecorded, past intercept and scope).
#[tokio::test]
async fn unsolicited_101_is_refused() {
    let pki = pki();
    let origin = spawn_origin(
        None,
        fixed(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n"),
    )
    .await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let mut c = connect(proxy.local_addr()).await;
    let req = format!(
        "GET http://127.0.0.1:{}/ HTTP/1.1\r\nHost: x\r\n\r\n",
        origin.addr.port()
    );
    c.write_all(req.as_bytes()).await.unwrap();
    let resp = read_response(&mut c, b"GET").await;
    assert_eq!(resp.status_code(), Some(502));
    let e = next_error(&mut rx).await;
    assert!(e.message.contains("without Upgrade"), "{}", e.message);
    // The connection is closed, not a tunnel.
    let closed = tokio::time::timeout(WAIT, async {
        loop {
            match c.fill().await {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
        }
    })
    .await;
    assert!(closed.is_ok(), "client connection left open");
}

#[tokio::test]
async fn upgrade_becomes_a_tunnel() {
    let pki = pki();
    let origin = spawn_origin(
        None,
        fixed(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n"),
    )
    .await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let mut c = connect(proxy.local_addr()).await;
    let req = format!(
        "GET http://127.0.0.1:{}/ws HTTP/1.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n",
        origin.addr.port()
    );
    c.write_all(req.as_bytes()).await.unwrap();
    let head = h1::read_head(&mut c, 1 << 16, false).await.unwrap();
    assert!(head.starts_with(b"HTTP/1.1 101"));
    let x = next_exchange(&mut rx).await;
    assert_eq!(x.outcome, ExchangeOutcome::Upgraded);
    c.write_all(b"\x81\x05hello").await.unwrap();
    while c.buffer().len() < 7 {
        assert!(c.fill().await.unwrap() > 0);
    }
    assert_eq!(c.buffer(), b"\x81\x05hello");
}

// ---- HTTP/2 ------------------------------------------------------------------------

async fn h2_get_via_proxy(
    pki: &Pki,
    proxy: SocketAddr,
    origin_port: u16,
    path: &str,
) -> (http::response::Parts, Bytes) {
    let tcp = tunnel_io(proxy, &format!("localhost:{origin_port}")).await;
    let tls = hexe_client_tls(pki, &[ALPN_H2, ALPN_HTTP11])
        .connect(ServerName::try_from("localhost").unwrap(), tcp)
        .await
        .unwrap();
    assert_eq!(tls.get_ref().1.alpn_protocol(), Some(ALPN_H2));
    let (sender, conn) = h2::client::handshake(tls).await.unwrap();
    tokio::spawn(conn);
    let mut sender = sender.ready().await.unwrap();
    let req = http::Request::builder()
        .method("POST")
        .uri(format!("https://localhost:{origin_port}{path}"))
        .header("x-test", "1")
        .header("cookie", "a=1")
        .header("cookie", "b=2")
        .body(())
        .unwrap();
    let (resp, mut stream) = sender.send_request(req, false).unwrap();
    stream
        .send_data(Bytes::from_static(b"payload"), true)
        .unwrap();
    let resp = tokio::time::timeout(WAIT, resp).await.unwrap().unwrap();
    let (parts, mut body) = resp.into_parts();
    let mut out = BytesMut::new();
    while let Some(chunk) = body.data().await {
        let chunk = chunk.unwrap();
        let _ = body.flow_control().release_capacity(chunk.len());
        out.extend_from_slice(&chunk);
    }
    (parts, out.freeze())
}

#[tokio::test]
async fn h2_client_through_mitm_to_h1_origin() {
    let pki = pki();
    let origin = spawn_origin(Some(origin_tls(&pki, &[ALPN_HTTP11])), echo()).await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let (parts, body) =
        h2_get_via_proxy(&pki, proxy.local_addr(), origin.addr.port(), "/x?y=1").await;
    assert_eq!(parts.status, 200);
    assert_eq!(parts.headers.get("x-origin").unwrap(), "h1");
    let port = origin.addr.port();
    let expected = format!(
        "POST /x?y=1 HTTP/1.1\r\nHost: localhost:{port}\r\nx-test: 1\r\ncookie: a=1; b=2\r\n\
         content-length: 7\r\n\r\npayload"
    );
    assert_eq!(String::from_utf8_lossy(&body), expected);
    let x = next_exchange(&mut rx).await;
    assert_eq!(x.client_protocol, Protocol::Http2);
    assert_eq!(x.upstream_protocol, Some(Protocol::Http1));
    assert!(x.request.as_bytes().starts_with(b"POST /x?y=1 HTTP/2\r\n"));
    assert_eq!(x.request.body(), b"payload");
}

#[tokio::test]
async fn h2_client_through_mitm_to_h2_origin() {
    let pki = pki();
    let origin = spawn_origin(Some(origin_tls(&pki, &[ALPN_H2, ALPN_HTTP11])), echo()).await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let (parts, body) =
        h2_get_via_proxy(&pki, proxy.local_addr(), origin.addr.port(), "/two").await;
    assert_eq!(parts.status, 200);
    assert_eq!(parts.headers.get("x-origin").unwrap(), "h2");
    let port = origin.addr.port();
    assert_eq!(
        String::from_utf8_lossy(&body),
        format!("POST https://localhost:{port}/two body=payload")
    );
    let x = next_exchange(&mut rx).await;
    assert_eq!(x.upstream_protocol, Some(Protocol::Http2));
    assert!(x
        .response
        .unwrap()
        .as_bytes()
        .starts_with(b"HTTP/2 200\r\n"));
}

// ---- lifecycle -----------------------------------------------------------------------

#[tokio::test]
async fn shutdown_stops_listener() {
    let pki = pki();
    let (proxy, _rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let addr = proxy.local_addr();
    // An idle keep-alive client must not hold shutdown up.
    let _idle = connect(addr).await;
    tokio::time::timeout(WAIT, proxy.shutdown()).await.unwrap();
    assert!(TcpStream::connect(addr).await.is_err());
}

// ---- QA: smuggling / desync regressions [B2] -----------------------------------------

/// Sends `raw` on a fresh client connection and returns the proxy's answer
/// plus whether the proxy closed the connection afterwards.
async fn one_shot(proxy: SocketAddr, raw: &[u8], method: &[u8]) -> (HttpMessage, bool) {
    let mut c = connect(proxy).await;
    c.write_all(raw).await.unwrap();
    let resp = read_response(&mut c, method).await;
    let closed = matches!(
        tokio::time::timeout(Duration::from_secs(2), c.fill()).await,
        Ok(Ok(0)) | Ok(Err(_))
    );
    (resp, closed)
}

#[tokio::test]
async fn framing_tricks_in_request_heads_are_rejected() {
    let pki = pki();
    let origin = spawn_origin(None, echo()).await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let p = origin.addr.port();
    let u = format!("http://127.0.0.1:{p}/");
    let cases: Vec<(&str, String)> = vec![
        (
            "whitespace before colon",
            format!("POST {u} HTTP/1.1\r\nTransfer-Encoding : chunked\r\n\r\n0\r\n\r\n"),
        ),
        (
            "obs-fold TE",
            format!("POST {u} HTTP/1.1\r\nTransfer-Encoding:\r\n chunked\r\n\r\n0\r\n\r\n"),
        ),
        (
            "obs-fold CL",
            format!("POST {u} HTTP/1.1\r\nContent-Length:\r\n 1\r\n\r\nx"),
        ),
        (
            "obs-fold other header",
            format!("GET {u} HTTP/1.1\r\nX-A: a\r\n\tb\r\n\r\n"),
        ),
        (
            "bare CR hides TE",
            format!("POST {u} HTTP/1.1\r\nX: y\rTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n"),
        ),
        (
            "bare LF line endings",
            format!("POST {u} HTTP/1.1\nTransfer-Encoding: chunked\n\n0\r\n\r\n"),
        ),
        (
            "NUL in header value",
            format!("GET {u} HTTP/1.1\r\nX: a\0b\r\n\r\n"),
        ),
        (
            "chunked twice",
            format!("POST {u} HTTP/1.1\r\nTransfer-Encoding: chunked, chunked\r\n\r\n0\r\n\r\n"),
        ),
        (
            "chunked not last",
            format!("POST {u} HTTP/1.1\r\nTransfer-Encoding: chunked, identity\r\n\r\n0\r\n\r\n"),
        ),
        (
            "differing Content-Lengths",
            format!("POST {u} HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\nxy"),
        ),
        (
            "signed Content-Length",
            format!("POST {u} HTTP/1.1\r\nContent-Length: +1\r\n\r\nx"),
        ),
    ];
    for (what, raw) in cases {
        let (resp, closed) = one_shot(proxy.local_addr(), raw.as_bytes(), b"POST").await;
        assert_eq!(resp.status_code(), Some(400), "{what}");
        assert!(closed, "{what}: connection must close after a 400");
        let e = next_error(&mut rx).await;
        assert_eq!(e.kind, ProxyErrorKind::BadRequest, "{what}");
        // QA-1885: every refusal is recordable (target + request as received).
        assert_eq!(e.target.as_ref().map(|t| t.port), Some(p), "{what}");
        assert!(
            e.message.starts_with("not forwarded · "),
            "{what}: {}",
            e.message
        );
        assert!(
            hexe_core::history::NewEntry::from_proxy_error(e, std::time::SystemTime::now())
                .is_some(),
            "{what}: a history row"
        );
    }
    assert!(origin.seen().is_empty(), "nothing reached the origin");
    proxy.shutdown().await;
}

/// QA-1885: `Content-Length : 5` is refused with a 400 and never forwarded,
/// but recorded as received — the raw head and the body bytes that came with
/// it, no response, a `not forwarded · …` note — so Traffic shows it.
#[tokio::test]
async fn a_refused_smuggling_shaped_request_is_recorded_as_received() {
    let pki = pki();
    let origin = spawn_origin(None, echo()).await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let p = origin.addr.port();
    let raw = format!(
        "POST http://127.0.0.1:{p}/wscl HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\n\
         Content-Length : 5\r\nConnection: close\r\n\r\nhello"
    );
    let (resp, closed) = one_shot(proxy.local_addr(), raw.as_bytes(), b"POST").await;
    assert_eq!(resp.status_code(), Some(400));
    assert!(closed);
    let e = next_error(&mut rx).await;
    let target = e.target.clone().expect("target");
    assert_eq!((target.host.as_str(), target.port), ("127.0.0.1", p));
    let request = e.request.clone().expect("request");
    assert_eq!(request.as_bytes(), raw.as_bytes(), "byte-exact as received");
    let entry = hexe_core::history::NewEntry::from_proxy_error(e, std::time::SystemTime::now())
        .expect("a history row");
    assert!(entry.response.is_none());
    let note = entry.error.unwrap_or_default();
    assert!(
        note.contains("not forwarded") && note.contains("colon"),
        "{note}"
    );
    assert!(origin.seen().is_empty(), "nothing reached the origin");
    proxy.shutdown().await;
}

#[tokio::test]
async fn chunk_framing_tricks_in_request_bodies_are_rejected() {
    let pki = pki();
    let origin = spawn_origin(None, echo()).await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let p = origin.addr.port();
    let bodies: &[(&str, &[u8])] = &[
        ("junk after size", b"5 junk\r\nabcde\r\n0\r\n\r\n"),
        ("bare LF after size", b"5\nabcde\r\n0\r\n\r\n"),
        ("bare LF in extension", b"2;a\nxx\r\n0\r\n\r\n"),
        ("CR in extension", b"2;a\rb\r\nxx\r\n0\r\n\r\n"),
        ("bare LF after data", b"2\r\nxx\n0\r\n\r\n"),
        ("bare LF last chunk", b"0\n\r\n"),
        ("bare LF final blank line", b"0\r\n\n"),
        ("bare LF trailer", b"0\r\nX-T: 1\n\r\n"),
        ("size overflows u64", b"10000000000000000\r\n"),
        ("negative size", b"-1\r\n"),
        ("0x prefix", b"0x2\r\nxx\r\n0\r\n\r\n"),
    ];
    for (what, body) in bodies {
        let mut raw = format!(
            "POST http://127.0.0.1:{p}/ HTTP/1.1\r\nHost: h\r\nTransfer-Encoding: chunked\r\n\r\n"
        )
        .into_bytes();
        raw.extend_from_slice(body);
        let (resp, closed) = one_shot(proxy.local_addr(), &raw, b"POST").await;
        assert_eq!(resp.status_code(), Some(400), "{what}");
        assert!(closed, "{what}");
        assert_eq!(
            next_error(&mut rx).await.kind,
            ProxyErrorKind::BadRequest,
            "{what}"
        );
    }
    assert!(origin.seen().is_empty(), "nothing reached the origin");

    // Strictness does not reject what clients legitimately send: uppercase
    // hex, leading zeros, extensions with BWS, trailers.
    let mut c = connect(proxy.local_addr()).await;
    let body: &[u8] = b"0A ; name=\"v\"\r\n0123456789\r\n00002\r\nxy\r\n0\r\nX-T: 1\r\n\r\n";
    let mut raw =
        format!("POST http://127.0.0.1:{p}/ HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n")
            .into_bytes();
    raw.extend_from_slice(body);
    c.write_all(&raw).await.unwrap();
    let resp = read_response(&mut c, b"POST").await;
    assert_eq!(resp.status_code(), Some(200));
    assert!(resp.body().ends_with(body), "forwarded byte-exact");
    proxy.shutdown().await;
}

#[tokio::test]
async fn te_and_cl_together_is_forwarded_but_never_reused() {
    let pki = pki();
    let origin = spawn_origin(None, echo()).await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let p = origin.addr.port();
    // The proxy frames by Transfer-Encoding (RFC 9112 §6.3) and relays the
    // bytes untouched, but must close both connections afterwards so a
    // CL-preferring upstream cannot smuggle into a later exchange.
    let raw = format!(
        "POST http://127.0.0.1:{p}/ HTTP/1.1\r\nContent-Length: 4\r\n\
         Transfer-Encoding: chunked\r\n\r\n1\r\nx\r\n0\r\n\r\n"
    );
    let (resp, closed) = one_shot(proxy.local_addr(), raw.as_bytes(), b"POST").await;
    assert_eq!(resp.status_code(), Some(200));
    assert!(resp.body().ends_with(b"1\r\nx\r\n0\r\n\r\n"));
    assert!(
        closed,
        "client connection closed after an ambiguous request"
    );
    next_exchange(&mut rx).await;

    // HTTP/1.0 + Transfer-Encoding is faulty framing too (RFC 9112 §6.1).
    let raw = format!(
        "POST http://127.0.0.1:{p}/ HTTP/1.0\r\nConnection: keep-alive\r\n\
         Transfer-Encoding: chunked\r\n\r\n0\r\n\r\n"
    );
    let (resp, closed) = one_shot(proxy.local_addr(), raw.as_bytes(), b"POST").await;
    assert_eq!(resp.status_code(), Some(200));
    assert!(closed);
    proxy.shutdown().await;
}

#[tokio::test]
async fn upstream_leftover_bytes_are_never_served_as_the_next_response() {
    let pki = pki();
    // A hostile origin that appends a second, unsolicited response.
    let origin = spawn_origin(
        None,
        fixed(
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi\
              HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nEVIL!",
        ),
    )
    .await;
    let (proxy, _rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let p = origin.addr.port();
    let mut c = connect(proxy.local_addr()).await;
    for _ in 0..2 {
        c.write_all(format!("GET http://127.0.0.1:{p}/ HTTP/1.1\r\nHost: h\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let resp = read_response(&mut c, b"GET").await;
        assert_eq!(resp.body(), b"hi");
    }
    assert_eq!(origin.seen().len(), 2, "both requests reached the origin");
    proxy.shutdown().await;
}

#[tokio::test]
async fn ambiguous_response_framing_closes_the_client_connection() {
    let pki = pki();
    let origin = spawn_origin(
        None,
        fixed(
            b"HTTP/1.1 200 OK\r\nContent-Length: 50\r\nTransfer-Encoding: chunked\r\n\r\n\
              2\r\nhi\r\n0\r\n\r\n",
        ),
    )
    .await;
    let (proxy, _rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let p = origin.addr.port();
    let raw = format!("GET http://127.0.0.1:{p}/ HTTP/1.1\r\nHost: h\r\n\r\n");
    let (resp, closed) = one_shot(proxy.local_addr(), raw.as_bytes(), b"GET").await;
    assert_eq!(resp.body(), b"2\r\nhi\r\n0\r\n\r\n");
    assert!(
        closed,
        "a client that frames by Content-Length must not reuse this connection"
    );
    proxy.shutdown().await;
}

#[tokio::test]
async fn pipelined_requests_are_answered_in_order() {
    let pki = pki();
    let origin = spawn_origin(None, echo()).await;
    let (proxy, _rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let p = origin.addr.port();
    let mut c = connect(proxy.local_addr()).await;
    let both = format!(
        "POST http://127.0.0.1:{p}/one HTTP/1.1\r\nContent-Length: 3\r\n\r\nabc\
         GET http://127.0.0.1:{p}/two HTTP/1.1\r\n\r\n"
    );
    c.write_all(both.as_bytes()).await.unwrap();
    let a = read_response(&mut c, b"POST").await;
    let b = read_response(&mut c, b"GET").await;
    assert!(a.body().starts_with(b"POST /one ") && a.body().ends_with(b"\r\n\r\nabc"));
    assert!(b.body().starts_with(b"GET /two "));
    proxy.shutdown().await;
}

#[tokio::test]
async fn local_page_with_bad_body_closes_instead_of_desyncing() {
    let pki = pki();
    let (proxy, _rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let mut c = connect(proxy.local_addr()).await;
    c.write_all(
        b"POST /cert HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\nGET /x HTTP/1.1\r\n\r\n",
    )
    .await
    .unwrap();
    // A 400 then close; never a page for a request parsed out of the
    // broken body.
    let mut all = Vec::new();
    loop {
        match tokio::time::timeout(Duration::from_secs(2), c.fill()).await {
            Ok(Ok(0)) | Ok(Err(_)) => break,
            Ok(Ok(_)) => all.extend_from_slice(&c.consume(usize::MAX)),
            Err(_) => panic!("proxy kept the desynced connection open"),
        }
    }
    let text = String::from_utf8_lossy(&all);
    assert!(text.matches("HTTP/1.1 ").count() <= 1, "{text}");
    assert!(!text.contains("200 OK"), "{text}");
    proxy.shutdown().await;
}

// ---- QA: resource limits, loops, hooks, lifecycle [B2] -------------------------------

#[tokio::test]
async fn slowloris_head_is_cut_off() {
    let pki = pki();
    let (proxy, _rx) = start_proxy(&pki, Arc::new(PassThrough), |c| {
        c.idle_timeout = Duration::from_millis(400);
    })
    .await;
    let mut tcp = TcpStream::connect(proxy.local_addr()).await.unwrap();
    let started = std::time::Instant::now();
    let head = b"GET /cert HTTP/1.1\r\nX-Slow: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let mut closed = false;
    for b in head.iter() {
        // Each byte arrives well inside the per-read idle timeout.
        tokio::time::sleep(Duration::from_millis(100)).await;
        if tcp.write_all(&[*b]).await.is_err() {
            closed = true;
            break;
        }
        let mut probe = [0u8; 256];
        if let Ok(Ok(0) | Err(_)) =
            tokio::time::timeout(Duration::from_millis(1), tcp.read(&mut probe)).await
        {
            closed = true;
            break;
        }
    }
    assert!(closed, "a trickled head must not hold the connection open");
    assert!(started.elapsed() < Duration::from_secs(4));
    proxy.shutdown().await;
}

#[tokio::test]
async fn requests_addressed_to_the_proxy_itself_do_not_loop() {
    let pki = pki();
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |_| {}).await;
    let port = proxy.local_addr().port();
    for target in [
        format!("http://127.0.0.1:{port}/cert"),
        format!("http://localhost:{port}/cert"),
        format!("http://[::1]:{port}/cert"),
        "http://hexe/cert".to_owned(),
    ] {
        let raw = format!("GET {target} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n");
        let (resp, _) = one_shot(proxy.local_addr(), raw.as_bytes(), b"GET").await;
        assert_eq!(resp.status_code(), Some(200), "{target}");
        assert_eq!(resp.body(), pki.hexe.cert_pem().as_bytes(), "{target}");
    }
    // CONNECT to the proxy's own address is refused instead of tunnelling
    // back into ourselves.
    for authority in [format!("127.0.0.1:{port}"), format!("localhost:{port}")] {
        let raw = format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n\r\n");
        let (resp, closed) = one_shot(proxy.local_addr(), raw.as_bytes(), b"GET").await;
        assert_eq!(resp.status_code(), Some(400), "{authority}");
        assert!(closed);
        assert_eq!(next_error(&mut rx).await.kind, ProxyErrorKind::BadRequest);
    }
    proxy.shutdown().await;
}

/// Hooks that misbehave on purpose: `/panic` panics, `/hang` never returns.
/// Counts live hook futures so leaks are observable.
#[derive(Default)]
struct Hostile {
    alive: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
}

struct AliveGuard(Arc<AtomicUsize>);

impl Drop for AliveGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl ProxyHooks for Hostile {
    fn on_request<'a>(
        &'a self,
        _ctx: &'a ExchangeContext,
        request: HttpMessage,
    ) -> BoxFuture<'a, RequestDecision> {
        Box::pin(async move {
            let now = self.alive.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak.fetch_max(now, Ordering::SeqCst);
            let _guard = AliveGuard(self.alive.clone());
            let path = request.path().unwrap_or(b"/").to_vec();
            if path.starts_with(b"/panic") {
                panic!("hook panicked on purpose");
            }
            if path.starts_with(b"/hang") {
                std::future::pending::<()>().await;
            }
            RequestDecision::Forward(request)
        })
    }
}

#[tokio::test]
async fn misbehaving_hooks_only_affect_their_own_connection() {
    let pki = pki();
    let origin = spawn_origin(None, echo()).await;
    let hooks = Arc::new(Hostile::default());
    let (proxy, _rx) = start_proxy(&pki, hooks.clone(), |c| {
        c.shutdown_grace = Duration::from_millis(200);
    })
    .await;
    let p = origin.addr.port();

    let mut hung = connect(proxy.local_addr()).await;
    hung.write_all(format!("GET http://127.0.0.1:{p}/hang HTTP/1.1\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut panicked = connect(proxy.local_addr()).await;
    panicked
        .write_all(format!("GET http://127.0.0.1:{p}/panic HTTP/1.1\r\n\r\n").as_bytes())
        .await
        .unwrap();
    // The panicking connection is dropped, not the proxy.
    assert!(matches!(panicked.fill().await, Ok(0) | Err(_)));

    let raw = format!("GET http://127.0.0.1:{p}/ok HTTP/1.1\r\nConnection: close\r\n\r\n");
    let (resp, _) = one_shot(proxy.local_addr(), raw.as_bytes(), b"GET").await;
    assert_eq!(resp.status_code(), Some(200));

    // Shutdown aborts the hung hook after the grace period.
    tokio::time::timeout(WAIT, proxy.shutdown()).await.unwrap();
    assert_eq!(
        hooks.alive.load(Ordering::SeqCst),
        0,
        "hung hook was dropped"
    );
    drop(hung);
}

/// Opens an intercepted h2 connection to `localhost:port` via the proxy.
async fn h2_via_proxy(pki: &Pki, proxy: SocketAddr, port: u16) -> h2::client::SendRequest<Bytes> {
    let tcp = tunnel_io(proxy, &format!("localhost:{port}")).await;
    tcp.set_nodelay(true).unwrap();
    let tls = hexe_client_tls(pki, &[ALPN_H2])
        .connect(ServerName::try_from("localhost").unwrap(), tcp)
        .await
        .unwrap();
    let (sender, conn) = h2::client::handshake(tls).await.unwrap();
    tokio::spawn(conn);
    sender
}

async fn wait_until(what: &str, cond: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + WAIT;
    while !cond() {
        assert!(std::time::Instant::now() < deadline, "timed out: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn h2_stream_tasks_do_not_outlive_shutdown() {
    let pki = pki();
    let origin = spawn_origin(Some(origin_tls(&pki, &[ALPN_HTTP11])), echo()).await;
    let hooks = Arc::new(Hostile::default());
    let (proxy, _rx) = start_proxy(&pki, hooks.clone(), |c| {
        c.shutdown_grace = Duration::from_millis(200);
    })
    .await;
    let port = origin.addr.port();
    let sender = h2_via_proxy(&pki, proxy.local_addr(), port).await;
    let mut sender = sender.ready().await.unwrap();
    let req = http::Request::get(format!("https://localhost:{port}/hang"))
        .body(())
        .unwrap();
    let (_resp, _stream) = sender.send_request(req, true).unwrap();
    wait_until("hook runs", || hooks.alive.load(Ordering::SeqCst) == 1).await;
    tokio::time::timeout(WAIT, proxy.shutdown()).await.unwrap();
    wait_until("h2 stream task is dropped after shutdown", || {
        hooks.alive.load(Ordering::SeqCst) == 0
    })
    .await;
}

#[tokio::test]
async fn h2_rapid_reset_cannot_pile_up_stream_tasks() {
    let pki = pki();
    let origin = spawn_origin(Some(origin_tls(&pki, &[ALPN_HTTP11])), echo()).await;
    let hooks = Arc::new(Hostile::default());
    let (proxy, _rx) = start_proxy(&pki, hooks.clone(), |c| {
        c.shutdown_grace = Duration::from_millis(100);
    })
    .await;
    let port = origin.addr.port();
    let mut sender = h2_via_proxy(&pki, proxy.local_addr(), port).await;
    // Open-and-reset far more streams than SETTINGS_MAX_CONCURRENT_STREAMS
    // allows at once; every accepted one parks in a hanging hook.
    for _ in 0..400 {
        let Ok(ready) = sender.clone().ready().await else {
            break; // the proxy may GOAWAY an abusive connection: fine
        };
        sender = ready;
        let req = http::Request::get(format!("https://localhost:{port}/hang"))
            .body(())
            .unwrap();
        let Ok((_resp, mut stream)) = sender.send_request(req, true) else {
            break;
        };
        // Let HEADERS hit the wire before the RST_STREAM, or the client
        // library cancels the stream locally and the server never sees it.
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
        stream.send_reset(h2::Reason::CANCEL);
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let peak = hooks.peak.load(Ordering::SeqCst);
    assert!(peak > 0, "no stream reached the proxy: the test is vacuous");
    assert!(peak <= 128, "{peak} stream handlers in flight at once");
    proxy.shutdown().await;
}

// ---- match and replace (MR review, user 2026-12-15) ------------------------------------

/// A rewriter of the rules in `toml` (the user's file).
fn rules(toml: &str) -> hexe_core::proxy::RewriterSlot {
    use hexe_core::hooks::{rules::ProxyRules, HookFile, HookSet, SharedHooks};
    let hooks = SharedHooks::new(HookSet {
        global: HookFile::from_toml(toml).unwrap(),
        ..HookSet::default()
    });
    hexe_core::proxy::RewriterSlot(Some(Arc::new(ProxyRules::new(hooks, None))))
}

const FRAMING_RULES: &str = r#"
[[hook]]
id = "no-te"
on = "pre-send"
tools = ["proxy"]
remove_header = "Transfer-Encoding"

[[hook]]
id = "cl"
on = "pre-send"
tools = ["proxy"]
set_header = { name = "Content-Length", value = "4" }

[[hook]]
id = "tag"
on = "pre-send"
tools = ["proxy"]
set_header = { name = "X-Tag", value = "1" }
"#;

/// Review finding 2: a chunked upload past the in-memory limit is relayed
/// with the client's framing, so the rules that would drop
/// `Transfer-Encoding` or add a `Content-Length` are skipped for it; a
/// plain header rule still applies, and the next request on the same
/// connections reaches the origin whole (no desync).
#[tokio::test]
async fn a_streamed_chunked_upload_keeps_its_framing_under_header_rules() {
    let pki = pki();
    let origin = spawn_origin(None, echo()).await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |c| {
        c.max_body = 1000;
        c.rewriter = rules(FRAMING_RULES);
    })
    .await;
    let mut c = connect(proxy.local_addr()).await;
    let chunk = "x".repeat(4000);
    let port = origin.addr.port();
    let up = format!(
        "POST http://127.0.0.1:{port}/up HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\
         Transfer-Encoding: chunked\r\n\r\n{:x}\r\n{chunk}\r\n0\r\n\r\n",
        chunk.len()
    );
    c.write_all(up.as_bytes()).await.unwrap();
    let resp = read_response(&mut c, b"POST").await;
    assert_eq!(resp.status_code(), Some(200));
    let x = next_exchange(&mut rx).await;
    assert!(x.request_truncated, "the body was streamed");
    assert_eq!(x.rewritten_by, ["tag"]);
    // A second request on the same client connection (buffered: the
    // rules run on it; its length is already the `4` the rule sets).
    let next = format!(
        "POST http://127.0.0.1:{port}/next HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\
         Content-Length: 4\r\n\r\nabcd"
    );
    c.write_all(next.as_bytes()).await.unwrap();
    let resp = read_response(&mut c, b"POST").await;
    assert_eq!(resp.status_code(), Some(200));
    let seen = origin.seen();
    assert_eq!(
        seen.len(),
        2,
        "{:?}",
        seen.iter()
            .map(|s| String::from_utf8_lossy(&s[..s.len().min(120)]).into_owned())
            .collect::<Vec<_>>()
    );
    let first = String::from_utf8_lossy(&seen[0]).into_owned();
    assert!(
        first.contains("Transfer-Encoding: chunked\r\n"),
        "{first:.200}"
    );
    assert!(!first.contains("Content-Length"), "{first:.200}");
    assert!(first.contains("X-Tag: 1\r\n"), "{first:.200}");
    assert!(first.ends_with(&format!("{chunk}\r\n0\r\n\r\n")));
    let second = String::from_utf8_lossy(&seen[1]).into_owned();
    assert!(second.starts_with("POST /next HTTP/1.1\r\n"), "{second}");
    assert!(second.ends_with("\r\n\r\nabcd"), "{second}");
}

/// The rules act on an HTTP/2 client's request in its HTTP/1 form and the
/// origin gets the rewrite (header and body, length fixed).
#[tokio::test]
async fn a_rule_rewrites_an_http2_request() {
    let pki = pki();
    let origin = spawn_origin(Some(origin_tls(&pki, &[ALPN_HTTP11])), echo()).await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |c| {
        c.rewriter = rules(
            r#"
[[hook]]
id = "hdr"
on = "pre-send"
tools = ["proxy"]
set_header = { name = "x-test", value = "rewritten" }

[[hook]]
id = "body"
on = "pre-send"
tools = ["proxy"]
replace = { in = "body", pattern = "payload", with = "PAYLOAD!", literal = true }
"#,
        );
    })
    .await;
    let (parts, body) = h2_get_via_proxy(&pki, proxy.local_addr(), origin.addr.port(), "/r").await;
    assert_eq!(parts.status, 200);
    let echoed = String::from_utf8_lossy(&body).into_owned();
    assert!(echoed.contains("x-test: rewritten\r\n"), "{echoed}");
    assert!(echoed.contains("content-length: 8\r\n"), "{echoed}");
    assert!(echoed.ends_with("\r\n\r\nPAYLOAD!"), "{echoed}");
    let x = next_exchange(&mut rx).await;
    assert_eq!(x.client_protocol, Protocol::Http2);
    assert_eq!(x.rewritten_by, ["hdr", "body"]);
    assert_eq!(
        x.request_original.map(|m| m.body().to_vec()),
        Some(b"payload".to_vec())
    );
}

/// After an upgrade the bytes are a tunnel: a rule matching them never
/// touches the WebSocket frames.
#[tokio::test]
async fn rules_never_touch_websocket_frames() {
    let pki = pki();
    let origin = spawn_origin(
        None,
        fixed(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n"),
    )
    .await;
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(PassThrough), |c| {
        c.rewriter = rules(
            r#"
[[hook]]
id = "hello"
on = "pre-send"
tools = ["proxy"]
replace = { in = "request", pattern = "hello", with = "HELLO", literal = true }
"#,
        );
    })
    .await;
    let mut c = connect(proxy.local_addr()).await;
    let req = format!(
        "GET http://127.0.0.1:{}/ws HTTP/1.1\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n",
        origin.addr.port()
    );
    c.write_all(req.as_bytes()).await.unwrap();
    let head = h1::read_head(&mut c, 1 << 16, false).await.unwrap();
    assert!(head.starts_with(b"HTTP/1.1 101"));
    let x = next_exchange(&mut rx).await;
    assert_eq!(x.outcome, ExchangeOutcome::Upgraded);
    assert!(x.rewritten_by.is_empty());
    c.write_all(b"\x81\x05hello").await.unwrap();
    while c.buffer().len() < 7 {
        assert!(c.fill().await.unwrap() > 0);
    }
    assert_eq!(c.buffer(), b"\x81\x05hello");
}
