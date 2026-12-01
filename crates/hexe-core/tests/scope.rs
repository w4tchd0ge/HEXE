//! B6: `ScopeHooks` against the real B2 proxy. Out-of-scope `CONNECT`s are
//! tunnelled without TLS interception and leave no record; in-scope ones
//! are intercepted and reach the inner hooks. Loopback only.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test helpers fail loudly

use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use hexe_core::cert::CertAuthority;
use hexe_core::http::HttpMessage;
use hexe_core::intercept::{
    Condition, InterceptConfig, InterceptController, InterceptRule, InterceptRules, ScopeCheck,
};
use hexe_core::net::tls::{self as ntls, UpstreamTls, ALPN_HTTP11};
use hexe_core::net::{Scheme, Target};
use hexe_core::proxy::{
    BoxFuture, ConnectContext, ConnectDecision, ExchangeContext, PassThrough, ProxyConfig,
    ProxyHandle, ProxyHooks, ProxyServer, RequestDecision,
};
use hexe_core::scope::{Scope, ScopeHooks, ScopeRule, SharedScope};
use hexe_core::EngineEvent;
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_rustls::{TlsAcceptor, TlsConnector};

const WAIT: Duration = Duration::from_secs(10);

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

/// Answers every connection with one fixed response, then closes.
async fn serve_once<S: AsyncRead + AsyncWrite + Unpin>(mut s: S) {
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if !matches!(s.read(&mut b).await, Ok(1)) {
            return;
        }
        head.push(b[0]);
    }
    let _ = s
        .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
        .await;
    let _ = s.shutdown().await;
}

async fn spawn_origin(tls: Option<Arc<rustls::ServerConfig>>) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let tls = tls.clone();
            tokio::spawn(async move {
                match tls {
                    None => serve_once(tcp).await,
                    Some(cfg) => {
                        if let Ok(s) = TlsAcceptor::from(cfg).accept(tcp).await {
                            serve_once(s).await;
                        }
                    }
                }
            });
        }
    });
    addr
}

/// Inner hooks that count how often they are consulted.
#[derive(Default)]
struct Counting {
    requests: AtomicUsize,
    connects: AtomicUsize,
}

impl ProxyHooks for Counting {
    fn on_request<'a>(
        &'a self,
        _ctx: &'a ExchangeContext,
        request: HttpMessage,
    ) -> BoxFuture<'a, RequestDecision> {
        self.requests.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move { RequestDecision::Forward(request) })
    }

    fn on_connect(&self, _ctx: &ConnectContext) -> ConnectDecision {
        self.connects.fetch_add(1, Ordering::SeqCst);
        ConnectDecision::Intercept
    }
}

async fn start_proxy(
    pki: &Pki,
    hooks: Arc<dyn ProxyHooks>,
) -> (ProxyHandle, mpsc::UnboundedReceiver<EngineEvent>) {
    let mut config = ProxyConfig {
        listen: "127.0.0.1:0".parse().unwrap(),
        ..ProxyConfig::default()
    };
    config.client.tls = UpstreamTls::Verify {
        extra_roots: vec![pki.origin.cert_der().clone()],
    };
    config.client.connect_timeout = Duration::from_secs(3);
    let (tx, rx) = mpsc::unbounded_channel();
    let handle = ProxyServer::start(config, pki.hexe.clone(), hooks, tx)
        .await
        .unwrap();
    (handle, rx)
}

async fn tunnel_io(proxy: SocketAddr, authority: &str) -> TcpStream {
    let mut tcp = TcpStream::connect(proxy).await.unwrap();
    tcp.write_all(format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut b = [0u8; 1];
        assert_eq!(tcp.read(&mut b).await.unwrap(), 1, "proxy closed");
        head.push(b[0]);
    }
    assert!(head.starts_with(b"HTTP/1.1 200"));
    tcp
}

/// A TLS client trusting exactly one CA.
fn client_trusting(ca: &CertAuthority) -> TlsConnector {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(ca.cert_der().clone()).unwrap();
    let mut cfg = rustls::ClientConfig::builder_with_provider(ntls::provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    cfg.alpn_protocols = vec![ALPN_HTTP11.to_vec()];
    TlsConnector::from(Arc::new(cfg))
}

/// CONNECTs through the proxy, handshakes as `localhost` trusting `ca`,
/// sends one GET and returns the raw response.
async fn get_via_connect(proxy: SocketAddr, authority: &str, ca: &CertAuthority) -> Vec<u8> {
    let tcp = tunnel_io(proxy, authority).await;
    let mut tls = tokio::time::timeout(
        WAIT,
        client_trusting(ca).connect(ServerName::try_from("localhost").unwrap(), tcp),
    )
    .await
    .unwrap()
    .expect("TLS handshake with the expected certificate");
    tls.write_all(b"GET /x HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .await
        .unwrap();
    let mut out = Vec::new();
    let _ = tokio::time::timeout(WAIT, tls.read_to_end(&mut out)).await;
    out
}

/// Drains events for a short while; returns the number of exchanges.
async fn exchanges_within(rx: &mut mpsc::UnboundedReceiver<EngineEvent>, d: Duration) -> usize {
    let mut n = 0;
    let deadline = tokio::time::Instant::now() + d;
    while let Ok(Some(ev)) = tokio::time::timeout_at(deadline, rx.recv()).await {
        if matches!(ev, EngineEvent::ProxyExchange(_)) {
            n += 1;
        }
    }
    n
}

fn localhost_scope() -> SharedScope {
    SharedScope::new(Scope::new().include(ScopeRule::host("localhost").unwrap()))
}

#[tokio::test]
async fn out_of_scope_connect_is_tunnelled_untouched_and_unrecorded() {
    let pki = pki();
    let leaf = pki.origin.leaf_for("localhost").unwrap();
    let origin = spawn_origin(Some(Arc::new(
        ntls::server_config(&leaf, &[ALPN_HTTP11]).unwrap(),
    )))
    .await;
    let inner = Arc::new(Counting::default());
    let hooks = ScopeHooks::new(inner.clone(), localhost_scope()).passthrough_out_of_scope(true);
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(hooks)).await;

    // 127.0.0.1 is not `localhost` (no DNS): out of scope, so the client
    // sees the origin's own certificate, not one from the hexe CA.
    let resp = get_via_connect(
        proxy.local_addr(),
        &format!("127.0.0.1:{}", origin.port()),
        &pki.origin,
    )
    .await;
    assert!(resp.starts_with(b"HTTP/1.1 200"), "{resp:?}");
    assert!(resp.ends_with(b"ok"));
    assert_eq!(
        exchanges_within(&mut rx, Duration::from_millis(300)).await,
        0
    );
    assert_eq!(inner.connects.load(Ordering::SeqCst), 0);
    assert_eq!(inner.requests.load(Ordering::SeqCst), 0);

    // In scope: intercepted with a hexe leaf, recorded, inner hooks run.
    let resp = get_via_connect(
        proxy.local_addr(),
        &format!("localhost:{}", origin.port()),
        &pki.hexe,
    )
    .await;
    assert!(resp.starts_with(b"HTTP/1.1 200"), "{resp:?}");
    assert_eq!(exchanges_within(&mut rx, Duration::from_secs(2)).await, 1);
    assert_eq!(inner.connects.load(Ordering::SeqCst), 1);
    assert_eq!(inner.requests.load(Ordering::SeqCst), 1);
    proxy.shutdown().await;
}

#[tokio::test]
async fn passthrough_off_intercepts_everything() {
    let pki = pki();
    let leaf = pki.origin.leaf_for("localhost").unwrap();
    let origin = spawn_origin(Some(Arc::new(
        ntls::server_config(&leaf, &[ALPN_HTTP11]).unwrap(),
    )))
    .await;
    let inner = Arc::new(Counting::default());
    let hooks = Arc::new(ScopeHooks::new(inner.clone(), localhost_scope()));
    let (proxy, mut rx) = start_proxy(&pki, hooks.clone()).await;
    let resp = get_via_connect(
        proxy.local_addr(),
        &format!("127.0.0.1:{}", origin.port()),
        &pki.hexe,
    )
    .await;
    assert!(resp.starts_with(b"HTTP/1.1 200"), "{resp:?}");
    assert_eq!(exchanges_within(&mut rx, Duration::from_secs(2)).await, 1);
    assert_eq!(inner.requests.load(Ordering::SeqCst), 1);

    // Toggled at runtime: the next CONNECT passes through.
    hooks.set_passthrough_out_of_scope(true);
    let resp = get_via_connect(
        proxy.local_addr(),
        &format!("127.0.0.1:{}", origin.port()),
        &pki.origin,
    )
    .await;
    assert!(resp.starts_with(b"HTTP/1.1 200"), "{resp:?}");
    assert_eq!(
        exchanges_within(&mut rx, Duration::from_millis(300)).await,
        0
    );
    proxy.shutdown().await;
}

#[tokio::test]
async fn out_of_scope_plain_http_skips_inner_hooks_but_is_tagged() {
    let pki = pki();
    let origin = spawn_origin(None).await;
    let inner = Arc::new(Counting::default());
    let scope = localhost_scope();
    let hooks = ScopeHooks::new(inner.clone(), scope.clone()).passthrough_out_of_scope(true);
    let (proxy, mut rx) = start_proxy(&pki, Arc::new(hooks)).await;

    for (host, in_scope) in [("127.0.0.1", false), ("localhost", true)] {
        let mut tcp = TcpStream::connect(proxy.local_addr()).await.unwrap();
        let req = format!(
            "GET http://{host}:{port}/p HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n",
            port = origin.port()
        );
        tcp.write_all(req.as_bytes()).await.unwrap();
        let mut out = Vec::new();
        tokio::time::timeout(WAIT, tcp.read_to_end(&mut out))
            .await
            .unwrap()
            .unwrap();
        assert!(out.starts_with(b"HTTP/1.1 200"), "{out:?}");
        let x = loop {
            match tokio::time::timeout(WAIT, rx.recv())
                .await
                .unwrap()
                .unwrap()
            {
                EngineEvent::ProxyExchange(x) => break x,
                _ => continue,
            }
        };
        // History (B4) tags/filters with the same scope.
        assert_eq!(scope.get().exchange_in_scope(&x), in_scope, "{host}");
    }
    assert_eq!(inner.requests.load(Ordering::SeqCst), 1);
    proxy.shutdown().await;
}

/// Sends one absolute-form GET on a fresh connection; the task yields the
/// raw response.
async fn plain_get(proxy: SocketAddr, host: &str, port: u16) -> tokio::task::JoinHandle<Vec<u8>> {
    let mut tcp = TcpStream::connect(proxy).await.unwrap();
    let req = format!(
        "GET http://{host}:{port}/p HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n"
    );
    tcp.write_all(req.as_bytes()).await.unwrap();
    tokio::spawn(async move {
        let mut out = Vec::new();
        let _ = tokio::time::timeout(WAIT, tcp.read_to_end(&mut out)).await;
        out
    })
}

fn queued_count(rx: &mut mpsc::UnboundedReceiver<EngineEvent>) -> usize {
    let mut n = 0;
    while let Ok(ev) = rx.try_recv() {
        if matches!(ev, EngineEvent::InterceptQueued { .. }) {
            n += 1;
        }
    }
    n
}

/// Composition documented on `ScopeHooks`: ScopeHooks → InterceptController
/// → inner, sharing one `SharedScope`. Out-of-scope traffic passes through
/// unparked; with pass-through off the controller's "in scope" rule still
/// keeps out-of-scope requests out of the queue; in-scope ones are parked.
#[tokio::test]
async fn passthrough_composes_with_intercept_only_in_scope() {
    let pki = pki();
    let leaf = pki.origin.leaf_for("localhost").unwrap();
    let tls_origin = spawn_origin(Some(Arc::new(
        ntls::server_config(&leaf, &[ALPN_HTTP11]).unwrap(),
    )))
    .await;
    let plain_origin = spawn_origin(None).await;
    let scope = localhost_scope();
    let (itx, mut irx) = mpsc::unbounded_channel();
    let controller = InterceptController::new(
        InterceptConfig {
            enabled: true,
            rules: InterceptRules {
                request: vec![InterceptRule::new(Condition::InScope)],
                response: Vec::new(),
            },
            ..InterceptConfig::default()
        },
        Arc::new(PassThrough),
        itx,
    )
    .unwrap()
    .with_scope(Arc::new(scope.clone()));
    let queue = controller.handle();
    let hooks = Arc::new(
        ScopeHooks::new(Arc::new(controller), scope.clone()).passthrough_out_of_scope(true),
    );
    let (proxy, _rx) = start_proxy(&pki, hooks.clone()).await;

    // Out of scope, pass-through on: CONNECT tunnelled, plain HTTP waved by.
    let resp = get_via_connect(
        proxy.local_addr(),
        &format!("127.0.0.1:{}", tls_origin.port()),
        &pki.origin,
    )
    .await;
    assert!(resp.starts_with(b"HTTP/1.1 200"), "{resp:?}");
    let out = plain_get(proxy.local_addr(), "127.0.0.1", plain_origin.port())
        .await
        .await
        .unwrap();
    assert!(out.starts_with(b"HTTP/1.1 200"), "{out:?}");
    assert_eq!(queued_count(&mut irx), 0);

    // Pass-through off: the controller sees it, but its in-scope rule
    // (backed by the same scope) does not park it.
    hooks.set_passthrough_out_of_scope(false);
    let out = plain_get(proxy.local_addr(), "127.0.0.1", plain_origin.port())
        .await
        .await
        .unwrap();
    assert!(out.starts_with(b"HTTP/1.1 200"), "{out:?}");
    assert_eq!(queued_count(&mut irx), 0);

    // In scope: parked until forwarded, with pass-through off and on.
    for passthrough in [false, true] {
        hooks.set_passthrough_out_of_scope(passthrough);
        let pending = plain_get(proxy.local_addr(), "localhost", plain_origin.port()).await;
        let id = loop {
            match tokio::time::timeout(WAIT, irx.recv())
                .await
                .unwrap()
                .unwrap()
            {
                EngineEvent::InterceptQueued { id, .. } => break id,
                _ => continue,
            }
        };
        assert!(!pending.is_finished());
        queue.forward(id, None).unwrap();
        let out = pending.await.unwrap();
        assert!(out.starts_with(b"HTTP/1.1 200"), "{out:?}");
    }

    // Scope edits apply live to both layers.
    scope.set(Scope::new());
    let target = Target::new(Scheme::Http, "localhost", 80);
    let req = HttpMessage::request(&b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n"[..]);
    assert!(!scope.in_scope(&target, &req));
    let out = plain_get(proxy.local_addr(), "localhost", plain_origin.port())
        .await
        .await
        .unwrap();
    assert!(out.starts_with(b"HTTP/1.1 200"), "{out:?}");
    assert_eq!(queued_count(&mut irx), 0);
    proxy.shutdown().await;
}
