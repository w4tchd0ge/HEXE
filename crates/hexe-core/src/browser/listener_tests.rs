//! Managed-listener tests that cross sockets (note §11 T0/T7, no browser):
//! the chain is leaf + project CA; nothing is ever tunnelled (pass-through
//! on, a hostile origin that presents the CA certificate itself, raw bytes
//! in a CONNECT, a server-first protocol); refused hosts are never dialled;
//! the block page, plain refusal, landing, `/cert` and "no search engine"
//! pages; an allowed in-scope request is recorded with the listener's port.
//! The harness is shared with the browser tests ([`super::tests`]).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

use super::listener::{ListenerOptions, ManagedListener, FIRST_EXCHANGE_ID};
use super::policy::{LandingInfo, OwnListeners, Refusal};
use super::trust;
use crate::cert::CertAuthority;
use crate::history::{HistoryStore, NewEntry, StoreOptions, ToolSource};
use crate::net::{ClientConfig, UpstreamTls};
use crate::project::ProjectDir;
use crate::proxy::{ExchangeOutcome, PassThrough, ProxyExchange};
use crate::scope::{Scope, ScopeRule, SharedScope};
use crate::EngineEvent;

pub(super) const MARKER: &str = "hexe-origin-marker-7f3a";

// ---- harness -------------------------------------------------------------

pub(super) struct Harness {
    pub(super) _tmp: tempfile::TempDir,
    pub(super) project: ProjectDir,
    pub(super) ca: Arc<CertAuthority>,
    pub(super) scope: SharedScope,
    pub(super) listener: ManagedListener,
    pub(super) events: mpsc::UnboundedReceiver<EngineEvent>,
    /// The colours this listener's pages are drawn in.
    pub(super) pages: crate::page::SharedPageStyle,
}

impl Harness {
    pub(super) fn addr(&self) -> SocketAddr {
        self.listener.local_addr().unwrap()
    }

    /// Every exchange received so far.
    /// The recorded exchanges, once `n` are in: the proxy records one after
    /// it answered, on its own task. Panics after 60 s.
    async fn exchanges_once(&mut self, n: usize) -> Vec<ProxyExchange> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        let mut out = self.exchanges();
        while out.len() < n {
            assert!(
                tokio::time::Instant::now() < deadline,
                "{} of {n} exchanges recorded: {out:?}",
                out.len()
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
            out.extend(self.exchanges());
        }
        out
    }

    pub(super) fn exchanges(&mut self) -> Vec<ProxyExchange> {
        let mut out = Vec::new();
        while let Ok(ev) = self.events.try_recv() {
            if let EngineEvent::ProxyExchange(x) = ev {
                out.push(*x);
            }
        }
        out
    }
}

pub(super) async fn harness(scope: Scope, block: bool) -> Harness {
    harness_with(scope, block, UpstreamTls::InsecureNoVerify).await
}

/// [`harness`] with the upstream TLS policy `tls` (most tests talk to
/// self-signed local origins, as the product does by default).
pub(super) async fn harness_with(scope: Scope, block: bool, tls: UpstreamTls) -> Harness {
    harness_client(
        scope,
        block,
        ClientConfig {
            tls,
            ..ClientConfig::default()
        },
    )
    .await
}

/// [`harness`] with the upstream client settings `client` (a prior guard,
/// as the example project's, is kept and asked first).
pub(super) async fn harness_client(scope: Scope, block: bool, client: ClientConfig) -> Harness {
    let tmp = tempfile::tempdir().unwrap();
    let project = ProjectDir::new(tmp.path().join("proj"));
    std::fs::create_dir(project.path()).unwrap();
    let ca = trust::load_or_create(&project).unwrap();
    let scope = SharedScope::new(scope);
    let (tx, events) = mpsc::unbounded_channel();
    let pages = crate::page::SharedPageStyle::default();
    let listener = ManagedListener::start(
        ca.clone(),
        scope.clone(),
        Arc::new(PassThrough),
        tx,
        ListenerOptions {
            listen: "127.0.0.1:0".parse().unwrap(),
            block_out_of_scope: block,
            landing: LandingInfo {
                project: "Acme <test>".into(),
                ca_name: ca.common_name().into(),
                ca_pem: ca.cert_pem().into(),
            },
            client,
            first_exchange_id: FIRST_EXCHANGE_ID,
            own_listeners: OwnListeners::default(),
            pages: pages.clone(),
            rewriter: Default::default(),
        },
    )
    .await
    .unwrap();
    Harness {
        _tmp: tmp,
        project,
        ca,
        scope,
        listener,
        events,
        pages,
    }
}

pub(super) fn scope_of(hosts: &[&str]) -> Scope {
    hosts
        .iter()
        .fold(Scope::new(), |s, h| s.include(ScopeRule::host(h).unwrap()))
}

/// Counts accepted connections; answers nothing.
async fn sink(count: Arc<AtomicUsize>) -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            count.fetch_add(1, Ordering::SeqCst);
            drop(s);
        }
    });
    addr
}

/// Answers every request with `200` and [`MARKER`]; counts requests.
async fn serve_marker<S: AsyncRead + AsyncWrite + Unpin>(mut s: S, hits: &AtomicUsize) {
    loop {
        let mut head = Vec::new();
        let mut b = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            match s.read(&mut b).await {
                Ok(1) => head.push(b[0]),
                _ => return,
            }
            if head.len() > 65536 {
                return;
            }
        }
        hits.fetch_add(1, Ordering::SeqCst);
        let body =
            format!("<html><head><title>{MARKER}</title></head><body>{MARKER}</body></html>");
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        if s.write_all(resp.as_bytes()).await.is_err() {
            return;
        }
    }
}

async fn http_origin(hits: Arc<AtomicUsize>) -> SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            let hits = hits.clone();
            tokio::spawn(async move { serve_marker(s, &hits).await });
        }
    });
    addr
}

/// A TLS origin presenting `chain`.
pub(super) async fn https_origin(
    hits: Arc<AtomicUsize>,
    chain: Vec<CertificateDer<'static>>,
    key: PrivateKeyDer<'static>,
) -> SocketAddr {
    let cfg = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(chain, key)
    .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(cfg));
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            let hits = hits.clone();
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                if let Ok(tls) = acceptor.accept(s).await {
                    serve_marker(tls, &hits).await;
                }
            });
        }
    });
    addr
}

/// A self-signed certificate for `127.0.0.1` (its own key).
pub(super) fn self_signed() -> (CertificateDer<'static>, PrivateKeyDer<'static>) {
    let ck = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_owned()]).unwrap();
    let key = PrivateKeyDer::Pkcs8(ck.signing_key.serialize_der().into());
    (ck.cert.der().clone(), key)
}

/// Reads one HTTP/1 response: `(status, head, body)` (Content-Length only).
async fn read_response<S: AsyncRead + Unpin>(s: &mut S) -> (u16, String, Vec<u8>) {
    let mut head = Vec::new();
    let mut b = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        let n = tokio::time::timeout(Duration::from_secs(10), s.read(&mut b))
            .await
            .expect("response in time")
            .unwrap_or(0);
        if n == 0 {
            break;
        }
        head.push(b[0]);
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let len = head
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse::<usize>().ok())?
        })
        .unwrap_or(0);
    let mut body = vec![0u8; len];
    if len > 0 {
        tokio::time::timeout(Duration::from_secs(10), s.read_exact(&mut body))
            .await
            .expect("body in time")
            .unwrap();
    }
    (status, head, body)
}

/// `GET <url>` through the proxy (absolute form).
async fn proxy_get(
    proxy: SocketAddr,
    url: &str,
    host: &str,
    extra: &str,
) -> (u16, String, Vec<u8>) {
    let mut s = TcpStream::connect(proxy).await.unwrap();
    let req = format!("GET {url} HTTP/1.1\r\nHost: {host}\r\n{extra}\r\n");
    s.write_all(req.as_bytes()).await.unwrap();
    read_response(&mut s).await
}

/// Accepts any server certificate and keeps the chain it saw.
#[derive(Debug, Default)]
struct Capture {
    chain: std::sync::Mutex<Vec<CertificateDer<'static>>>,
}

impl ServerCertVerifier for Capture {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let mut c = self.chain.lock().unwrap();
        c.push(end_entity.clone().into_owned());
        c.extend(intermediates.iter().map(|i| i.clone().into_owned()));
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _m: &[u8],
        _c: &CertificateDer<'_>,
        _d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _m: &[u8],
        _c: &CertificateDer<'_>,
        _d: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// `CONNECT host:port` through the proxy, then TLS: the stream and the
/// chain the client was shown.
async fn connect_tls(
    proxy: SocketAddr,
    host: &str,
    port: u16,
) -> Option<(
    tokio_rustls::client::TlsStream<TcpStream>,
    Vec<CertificateDer<'static>>,
)> {
    let mut s = TcpStream::connect(proxy).await.unwrap();
    let req = format!("CONNECT {host}:{port} HTTP/1.1\r\nHost: {host}:{port}\r\n\r\n");
    s.write_all(req.as_bytes()).await.unwrap();
    let (status, _, _) = read_response(&mut s).await;
    if status != 200 {
        return None;
    }
    let capture = Arc::new(Capture::default());
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .dangerous()
    .with_custom_certificate_verifier(capture.clone())
    .with_no_client_auth();
    let connector = tokio_rustls::TlsConnector::from(Arc::new(cfg));
    let name = ServerName::try_from(host.to_owned()).unwrap();
    let tls = connector.connect(name, s).await.ok()?;
    let chain = capture.chain.lock().unwrap().clone();
    Some((tls, chain))
}

async fn tls_get<S: AsyncRead + AsyncWrite + Unpin>(
    s: &mut S,
    host: &str,
    extra: &str,
) -> (u16, String, Vec<u8>) {
    let req = format!("GET / HTTP/1.1\r\nHost: {host}\r\n{extra}\r\n");
    s.write_all(req.as_bytes()).await.unwrap();
    read_response(s).await
}

fn spki(der: &[u8]) -> [u8; 32] {
    crate::cert::spki_sha256_of(der).unwrap()
}

// ---- the listener, no browser --------------------------------------------

#[tokio::test]
async fn the_chain_is_a_project_ca_leaf_plus_the_ca() {
    let h = harness(scope_of(&["shop.test"]), true).await;
    let (mut tls, chain) = connect_tls(h.addr(), "cdn.example", 443).await.unwrap();
    assert_eq!(chain.len(), 2, "leaf + CA");
    assert_eq!(
        chain[1].as_ref(),
        h.ca.cert_der().as_ref(),
        "the project CA"
    );
    assert_eq!(spki(&chain[1]), h.ca.spki_sha256());
    // The pin Chromium gets matches this chain (any certificate in it).
    let pin = h.ca.spki_sha256();
    assert!(chain.iter().any(|c| spki(c) == pin));
    // The leaf is not the CA and was minted for the host.
    assert_ne!(spki(&chain[0]), pin);
    let (_, x509) = x509_parser::parse_x509_certificate(&chain[0]).unwrap();
    let (_, ca) = x509_parser::parse_x509_certificate(&chain[1]).unwrap();
    assert_eq!(x509.issuer(), ca.subject());
    // Out of scope with block on: refused inside TLS with a page.
    let (status, head, _) = tls_get(&mut tls, "cdn.example", "Sec-Fetch-Mode: navigate\r\n").await;
    assert_eq!(status, 403);
    assert!(head
        .to_ascii_lowercase()
        .contains("x-hexe-refused: out-of-scope"));
}

#[tokio::test]
async fn nothing_is_tunnelled_even_with_pass_through_on() {
    let mut h = harness(scope_of(&["shop.test"]), false).await;
    h.listener.set_passthrough_out_of_scope(true);
    // A hostile origin that knows the (public) project CA certificate and
    // presents it in its own chain, hoping a pinned client accepts it.
    let hits = Arc::new(AtomicUsize::new(0));
    let (leaf, key) = self_signed();
    let hostile = https_origin(
        hits.clone(),
        vec![leaf.clone(), h.ca.cert_der().clone()],
        key,
    )
    .await;
    let (mut tls, chain) = connect_tls(h.addr(), "127.0.0.1", hostile.port())
        .await
        .unwrap();
    // The client never sees the hostile chain: HEXE terminated the TLS.
    assert_ne!(chain[0].as_ref(), leaf.as_ref(), "never the origin's leaf");
    assert_ne!(spki(&chain[0]), spki(&leaf));
    assert_eq!(chain[1].as_ref(), h.ca.cert_der().as_ref());
    // Block off: forwarded and intercepted (HEXE reads it; recorded).
    let (status, _, body) = tls_get(&mut tls, "127.0.0.1", "").await;
    assert_eq!(status, 200);
    assert!(String::from_utf8_lossy(&body).contains(MARKER));
    let xs = h.exchanges_once(1).await;
    assert!(
        xs.iter()
            .any(|x| x.client_tls && x.target.port == hostile.port()),
        "the exchange was intercepted, not tunnelled: {xs:?}"
    );

    // Raw (neither TLS nor HTTP) bytes in a CONNECT are refused, never
    // relayed, and the upstream is never dialled.
    let count = Arc::new(AtomicUsize::new(0));
    let s_addr = sink(count.clone()).await;
    let mut s = TcpStream::connect(h.addr()).await.unwrap();
    let req = format!(
        "CONNECT 127.0.0.1:{0} HTTP/1.1\r\nHost: 127.0.0.1:{0}\r\n\r\n",
        s_addr.port()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let (status, _, _) = read_response(&mut s).await;
    assert_eq!(status, 200);
    s.write_all(b"\x00\x01SSH-2.0-junk\r\n").await.unwrap();
    let mut buf = [0u8; 16];
    let n = tokio::time::timeout(Duration::from_secs(5), s.read(&mut buf))
        .await
        .expect("closed in time")
        .unwrap_or(0);
    assert_eq!(n, 0, "closed, nothing relayed");
    // A server-first protocol never gets dialled (no pre-dial grace here).
    let mut quiet = TcpStream::connect(h.addr()).await.unwrap();
    quiet.write_all(req.as_bytes()).await.unwrap();
    let _ = read_response(&mut quiet).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(
        count.load(Ordering::SeqCst),
        0,
        "the sink was never dialled"
    );
}

#[tokio::test]
async fn refused_hosts_are_never_dialled() {
    let h = harness(scope_of(&["shop.test"]), true).await;
    let count = Arc::new(AtomicUsize::new(0));
    let s_addr = sink(count.clone()).await;
    let url = format!("http://127.0.0.1:{}/", s_addr.port());
    // A navigation gets the block page …
    let (status, head, body) =
        proxy_get(h.addr(), &url, "127.0.0.1", "Sec-Fetch-Mode: navigate\r\n").await;
    assert_eq!(status, 403);
    assert!(head.contains("text/html"));
    let body = String::from_utf8_lossy(&body).into_owned();
    assert!(body.contains("Refused by HEXE"), "{body}");
    assert!(
        body.contains("is outside this project&#39;s scope"),
        "{body}"
    );
    // D2: both ways out are on the page.
    assert!(body.contains("Add it to the scope"), "{body}");
    assert!(
        body.contains("Settings › Browser › Refuse out of scope"),
        "{body}"
    );
    // … a sub-resource a plain refusal.
    let (status, head, body) =
        proxy_get(h.addr(), &url, "127.0.0.1", "Sec-Fetch-Mode: no-cors\r\n").await;
    assert_eq!(status, 403);
    assert!(head.contains("text/plain"));
    assert!(body.starts_with(b"Refused by HEXE"));
    // And over TLS.
    let (mut tls, _) = connect_tls(h.addr(), "127.0.0.1", s_addr.port())
        .await
        .unwrap();
    let (status, _, _) = tls_get(&mut tls, "127.0.0.1", "").await;
    assert_eq!(status, 403);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(count.load(Ordering::SeqCst), 0, "never dialled");
    let snap = h.listener.stats().snapshot();
    assert_eq!(snap.refused, 3);
    assert_eq!(snap.self_traffic, 0);
    assert_eq!(
        snap.hosts,
        vec![("127.0.0.1".to_owned(), Refusal::OutOfScope, 3)]
    );
}

#[tokio::test]
async fn self_traffic_is_refused_even_with_an_empty_scope() {
    let mut h = harness(Scope::new(), true).await;
    let (status, head, _) = proxy_get(
        h.addr(),
        "http://update.googleapis.com/service/update2/json",
        "update.googleapis.com",
        "",
    )
    .await;
    assert_eq!(status, 403);
    assert!(head
        .to_ascii_lowercase()
        .contains("x-hexe-refused: self-traffic"));
    let (mut tls, _) = connect_tls(h.addr(), "accounts.google.com", 443)
        .await
        .unwrap();
    let (status, _, _) = tls_get(
        &mut tls,
        "accounts.google.com",
        "Sec-Fetch-Dest: document\r\n",
    )
    .await;
    assert_eq!(status, 403);
    // Every refusal is an exchange (so history records it), answered by HEXE.
    let xs = h.exchanges_once(2).await;
    let snap = h.listener.stats().snapshot();
    assert_eq!(snap.self_traffic, 2);
    assert_eq!(xs.len(), 2);
    assert!(xs
        .iter()
        .all(|x| x.outcome == ExchangeOutcome::RespondedByHook
            && x.upstream_protocol.is_none()
            && x.listener_port == Some(h.addr().port())));
}

/// Zero telemetry with no scope (2026-11-20): the browser's own background
/// services stay refused and never dialled — the two Chromium 156 still
/// tries (QA-1970) and the rest of the listed service hosts — and so they
/// are with a scope that includes everything; a request to an arbitrary
/// host (here a loopback origin) passes.
#[tokio::test]
async fn browser_services_stay_refused_with_no_scope_or_any_scope() {
    let hits = Arc::new(AtomicUsize::new(0));
    let origin = http_origin(hits.clone()).await;
    let services = [
        (
            "accounts.google.com",
            "/ListAccounts?gpsia=1&source=ChromiumBrowser",
        ),
        ("update.googleapis.com", "/service/update2/json"),
        ("safebrowsing.googleapis.com", "/v4/threatListUpdates:fetch"),
        ("clientservices.googleapis.com", "/chrome-variations/seed"),
        ("optimizationguide-pa.googleapis.com", "/v1:GetHints"),
        ("translate.googleapis.com", "/translate_a/l"),
        ("mtalk.google.com", "/"),
        ("fcm.googleapis.com", "/"),
        ("clients2.google.com", "/time/1/current"),
        ("clients4.google.com", "/chrome-sync/command"),
        ("content-autofill.googleapis.com", "/v1/pages"),
        ("redirector.gvt1.com", "/edgedl/x.crx3"),
    ];
    let everything = Scope::new().include(ScopeRule::default());
    for scope in [Scope::new(), everything] {
        let mut h = harness(scope, true).await;
        for (host, path) in services {
            let url = format!("http://{host}{path}");
            let (status, head, _) = proxy_get(h.addr(), &url, host, "").await;
            assert_eq!(status, 403, "{host}");
            assert!(
                head.to_ascii_lowercase()
                    .contains("x-hexe-refused: self-traffic"),
                "{host}: {head}"
            );
        }
        let url = format!("http://127.0.0.1:{}/", origin.port());
        let (status, _, _) = proxy_get(h.addr(), &url, "127.0.0.1", "").await;
        assert_eq!(status, 200, "an arbitrary host passes");
        let xs = h.exchanges_once(services.len() + 1).await;
        let refused: Vec<_> = xs
            .iter()
            .filter(|x| x.outcome == ExchangeOutcome::RespondedByHook)
            .collect();
        assert_eq!(refused.len(), services.len());
        assert!(
            refused.iter().all(|x| x.upstream_protocol.is_none()),
            "never dialled"
        );
        assert_eq!(
            h.listener.stats().snapshot().self_traffic,
            services.len() as u64
        );
    }
    assert_eq!(hits.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn hexe_pages_landing_cert_and_no_search() {
    let h = harness(scope_of(&["shop.test"]), true).await;
    let (status, _, body) = proxy_get(h.addr(), "http://hexe/", "hexe", "").await;
    assert_eq!(status, 200);
    let body = String::from_utf8_lossy(&body).into_owned();
    assert!(
        body.contains("Acme &lt;test&gt;"),
        "escaped project name: {body}"
    );
    assert!(body.contains("outside the project scope are refused"));
    let (status, _, body) =
        proxy_get(h.addr(), "http://hexe/search?q=secret+words", "hexe", "").await;
    assert_eq!(status, 200);
    let body = String::from_utf8_lossy(&body).into_owned();
    assert!(body.contains("No search engine here"));
    assert!(
        !body.contains("secret"),
        "the typed words are not reflected"
    );
    let (status, _, body) = proxy_get(h.addr(), "http://hexe/cert", "hexe", "").await;
    assert_eq!(status, 200);
    assert_eq!(String::from_utf8_lossy(&body), h.ca.cert_pem());
    // The private key is served nowhere.
    let key =
        std::fs::read_to_string(h.project.browser_ca_dir().join(crate::cert::KEY_FILE)).unwrap();
    assert!(!String::from_utf8_lossy(&body).contains(key.trim()));
    let (status, _, _) = proxy_get(h.addr(), "http://hexe/favicon.ico", "hexe", "").await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn an_allowed_in_scope_request_is_recorded_with_the_listener_port() {
    let mut h = harness(scope_of(&["127.0.0.1"]), true).await;
    let hits = Arc::new(AtomicUsize::new(0));
    let origin = http_origin(hits.clone()).await;
    let url = format!("http://127.0.0.1:{}/page", origin.port());
    let (status, _, body) = proxy_get(h.addr(), &url, "127.0.0.1", "").await;
    assert_eq!(status, 200);
    assert!(String::from_utf8_lossy(&body).contains(MARKER));
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    let xs = h.exchanges_once(1).await;
    assert_eq!(xs.len(), 1);
    let x = xs.into_iter().next().unwrap();
    assert_eq!(x.listener_port, Some(h.addr().port()));
    assert!(
        x.id.0 >= FIRST_EXCHANGE_ID,
        "ids never collide with the main listener's"
    );
    // Into history: an ordinary proxy row carrying the listener's port.
    let db = h._tmp.path().join("history.sqlite");
    let store = HistoryStore::open(&db, StoreOptions::default())
        .await
        .unwrap();
    let rows = store
        .insert(vec![NewEntry::from_exchange(x)])
        .await
        .unwrap();
    let rec = store.get(rows[0].id).await.unwrap().unwrap();
    assert_eq!(rec.summary.source, ToolSource::Proxy);
    assert_eq!(rec.summary.listener_port, Some(h.addr().port()));
    let snap = h.listener.stats().snapshot();
    assert_eq!((snap.requests, snap.refused), (1, 0));
    drop(h.scope);
}

#[tokio::test]
async fn the_listener_is_loopback_only_and_closes_on_shutdown() {
    let tmp = tempfile::tempdir().unwrap();
    let ca = Arc::new(CertAuthority::load_or_create_private(tmp.path()).unwrap());
    let (tx, _rx) = mpsc::unbounded_channel();
    let opts = |listen: &str| ListenerOptions {
        listen: listen.parse().unwrap(),
        block_out_of_scope: true,
        landing: LandingInfo {
            project: "p".into(),
            ca_name: "c".into(),
            ca_pem: String::new(),
        },
        client: ClientConfig::default(),
        first_exchange_id: FIRST_EXCHANGE_ID,
        own_listeners: OwnListeners::default(),
        pages: crate::page::SharedPageStyle::default(),
        rewriter: Default::default(),
    };
    let err = ManagedListener::start(
        ca.clone(),
        SharedScope::new(Scope::new()),
        Arc::new(PassThrough),
        tx.clone(),
        opts("0.0.0.0:0"),
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("loopback"), "{err}");
    let l = ManagedListener::start(
        ca,
        SharedScope::new(Scope::new()),
        Arc::new(PassThrough),
        tx,
        opts("127.0.0.1:0"),
    )
    .await
    .unwrap();
    let addr = l.local_addr().unwrap();
    assert!(addr.ip().is_loopback());
    assert!(
        is_hexe_listener(addr).await,
        "it serves HEXE's landing page"
    );
    l.shutdown().await;
    assert!(!is_hexe_listener(addr).await, "listener closed");
}

/// True if `addr` answers `http://hexe/` with HEXE's landing page. QA-1775:
/// under parallel tests another test may bind the freed ephemeral port at
/// once, so "a connect fails" is not the proof that this listener closed —
/// "nothing there speaks as this listener" is.
pub(super) async fn is_hexe_listener(addr: SocketAddr) -> bool {
    let Ok(Ok(mut s)) =
        tokio::time::timeout(Duration::from_secs(2), TcpStream::connect(addr)).await
    else {
        return false;
    };
    if s.write_all(b"GET http://hexe/ HTTP/1.1\r\nHost: hexe\r\n\r\n")
        .await
        .is_err()
    {
        return false;
    }
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let read = async {
        while buf.len() < 64 * 1024 {
            match s.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    if String::from_utf8_lossy(&buf).contains("</html>") {
                        break;
                    }
                }
            }
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(2), read).await;
    String::from_utf8_lossy(&buf).contains("HEXE&#39;s browser")
}

/// No scope (user decision 2026-11-20, supersedes QA-1770's refusal): this
/// machine is proxied and recorded like any site, over plain HTTP and
/// CONNECT; HEXE's own listeners (a stand-in for the main proxy, and this
/// listener's own address, QA-1973) and link-local / metadata addresses
/// stay refused and are never dialled.
#[tokio::test]
async fn no_scope_proxies_loopback_but_refuses_own_ports_and_link_local() {
    let mut h = harness(Scope::new(), true).await;
    let hits = Arc::new(AtomicUsize::new(0));
    let origin = http_origin(hits.clone()).await;
    // A stand-in for the main proxy listener, registered as HEXE's own.
    let main_count = Arc::new(AtomicUsize::new(0));
    let main = sink(main_count.clone()).await;
    h.listener.set_other_listeners(vec![main]);
    let nav = "Sec-Fetch-Mode: navigate\r\n";

    // Allowed: loopback by literal and by `localhost`, recorded.
    for host in ["127.0.0.1", "localhost"] {
        let url = format!("http://{host}:{}/page", origin.port());
        let (status, _, body) = proxy_get(h.addr(), &url, host, nav).await;
        assert_eq!(status, 200, "{host}");
        assert!(String::from_utf8_lossy(&body).contains(MARKER), "{host}");
    }
    // And through a CONNECT (intercepted, never tunnelled).
    let tls_hits = Arc::new(AtomicUsize::new(0));
    let (leaf, key) = self_signed();
    let tls_origin = https_origin(tls_hits.clone(), vec![leaf], key).await;
    let (mut tls, _) = connect_tls(h.addr(), "127.0.0.1", tls_origin.port())
        .await
        .unwrap();
    let (status, _, body) = tls_get(&mut tls, "127.0.0.1", "").await;
    assert_eq!(status, 200);
    assert!(String::from_utf8_lossy(&body).contains(MARKER));
    assert_eq!(hits.load(Ordering::SeqCst), 2);
    assert_eq!(tls_hits.load(Ordering::SeqCst), 1);
    let xs = h.exchanges_once(3).await;
    let forwarded: Vec<_> = xs
        .iter()
        .filter(|x| x.outcome != ExchangeOutcome::RespondedByHook)
        .collect();
    assert_eq!(forwarded.len(), 3, "{xs:?}");
    assert!(forwarded
        .iter()
        .all(|x| x.listener_port == Some(h.addr().port())));
    assert!(forwarded.iter().any(|x| x.client_tls));

    // Still refused whatever the scope says.
    let me = h.addr();
    for (host, port, why) in [
        ("127.0.0.1", main.port(), "own-port"),
        ("localhost", main.port(), "own-port"),
        ("0.0.0.0", main.port(), "own-port"),
        // QA-1973: this listener's own address is refused, not served the
        // landing page (only `http://hexe/` is).
        ("127.0.0.1", me.port(), "own-port"),
        ("169.254.169.254", 80, "link-local"),
        ("[fe80::1]", 80, "link-local"),
        ("100.100.100.200", 80, "link-local"),
        ("metadata.google.internal", 80, "link-local"),
    ] {
        let url = format!("http://{host}:{port}/");
        let (status, head, body) = proxy_get(h.addr(), &url, host, nav).await;
        assert_eq!(status, 403, "{host}:{port}");
        assert!(
            head.to_ascii_lowercase()
                .contains(&format!("x-hexe-refused: {why}")),
            "{host}:{port}: {head}"
        );
        let body = String::from_utf8_lossy(&body).into_owned();
        assert!(body.contains("Refused by HEXE"), "{body}");
        assert!(
            !body.contains("HEXE&#39;s browser</h1>"),
            "never the landing page"
        );
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        main_count.load(Ordering::SeqCst),
        0,
        "HEXE's own port was never dialled"
    );
    let snap = h.listener.stats().snapshot();
    assert!(snap
        .hosts
        .iter()
        .any(|(host, why, _)| host == "169.254.169.254" && *why == Refusal::LinkLocal));
    assert!(snap
        .hosts
        .iter()
        .all(|(_, why, _)| *why != Refusal::OutOfScope));

    // With a scope the out-of-scope rule decides again (unchanged).
    h.scope.set(scope_of(&["shop.test"]));
    let url = format!("http://127.0.0.1:{}/", origin.port());
    let (status, head, _) = proxy_get(h.addr(), &url, "127.0.0.1", "").await;
    assert_eq!(status, 403);
    assert!(head
        .to_ascii_lowercase()
        .contains("x-hexe-refused: out-of-scope"));
    assert_eq!(hits.load(Ordering::SeqCst), 2, "not dialled out of scope");
}

/// Excludes bind with no include rule: the excluded origin is refused and
/// never dialled, another one passes.
#[tokio::test]
async fn an_excludes_only_scope_refuses_only_the_excluded_origin() {
    let hits_x = Arc::new(AtomicUsize::new(0));
    let excluded = http_origin(hits_x.clone()).await;
    let hits_ok = Arc::new(AtomicUsize::new(0));
    let other = http_origin(hits_ok.clone()).await;
    let scope = Scope::new().exclude(
        ScopeRule::host("127.0.0.1")
            .unwrap()
            .with_ports(&excluded.port().to_string())
            .unwrap(),
    );
    // QA-2904: with the out-of-scope switch off (the default), too.
    let h = harness(scope, false).await;
    let url = format!("http://127.0.0.1:{}/", excluded.port());
    // A sub-resource (or a tool): the plain refusal.
    let (status, head, body) = proxy_get(h.addr(), &url, "127.0.0.1", "").await;
    assert_eq!(status, 403);
    assert!(head
        .to_ascii_lowercase()
        .contains("x-hexe-refused: excluded"));
    assert!(head.contains("text/plain"), "{head}");
    assert_eq!(body, b"Refused by HEXE: excluded by this project's scope\n");
    // A navigation: the page.
    let (status, head, body) =
        proxy_get(h.addr(), &url, "127.0.0.1", "Sec-Fetch-Mode: navigate\r\n").await;
    assert_eq!(status, 403);
    assert!(head.contains("text/html"), "{head}");
    let body = String::from_utf8_lossy(&body).into_owned();
    assert!(
        body.contains("is excluded by this project&#39;s scope"),
        "{body}"
    );
    assert!(body.contains("does not depend on"), "{body}");
    let url = format!("http://127.0.0.1:{}/", other.port());
    let (status, _, _) = proxy_get(h.addr(), &url, "127.0.0.1", "").await;
    assert_eq!(status, 200);
    assert_eq!(hits_x.load(Ordering::SeqCst), 0, "excluded: never dialled");
    assert_eq!(hits_ok.load(Ordering::SeqCst), 1);
}

/// The example project's shop-only guard on the client (as
/// `engine::example` builds it) is kept with no scope: only the shop is
/// reached, any other loopback service is refused before dialling.
#[tokio::test]
async fn an_example_client_guard_stays_shop_only_with_no_scope() {
    let shop_hits = Arc::new(AtomicUsize::new(0));
    let shop = http_origin(shop_hits.clone()).await;
    let other_hits = Arc::new(AtomicUsize::new(0));
    let other = http_origin(other_hits.clone()).await;
    let guard = crate::net::AddrGuard::new(move |host, addr| {
        if addr == shop {
            Ok(())
        } else {
            Err(format!(
                "{host}: the example project reaches only the demo shop"
            ))
        }
    });
    let client = ClientConfig {
        tls: UpstreamTls::InsecureNoVerify,
        connect: crate::net::ConnectPolicy::Guarded {
            loopback_only: true,
            guard,
        },
        ..ClientConfig::default()
    };
    let h = harness_client(Scope::new(), true, client).await;
    let url = format!("http://127.0.0.1:{}/", shop.port());
    let (status, _, _) = proxy_get(h.addr(), &url, "127.0.0.1", "").await;
    assert_eq!(status, 200);
    let url = format!("http://127.0.0.1:{}/", other.port());
    let (status, _, body) = proxy_get(h.addr(), &url, "127.0.0.1", "").await;
    let body = String::from_utf8_lossy(&body).into_owned();
    assert_eq!(status, 403, "{body}");
    assert!(body.contains("only the demo shop"), "{body}");
    assert_eq!(shop_hits.load(Ordering::SeqCst), 1);
    assert_eq!(other_hits.load(Ordering::SeqCst), 0, "never dialled");
}

/// DNS rebinding with no scope: a name the request-time rule cannot judge
/// (not a literal, not `localhost`) that resolves to one of HEXE's own
/// listeners is refused at connect time, before a socket is opened. Uses
/// whichever local alias the machine's resolver knows (`/etc/hosts`);
/// skipped when there is none. (A name resolving to a link-local address
/// is refused by the same guard: `policy::tests::the_guard_refuses_rebound_names`.)
#[tokio::test]
async fn a_name_resolving_to_an_own_listener_is_refused_at_connect_time() {
    let mut names = vec!["ip6-localhost".to_owned(), "ip6-loopback".to_owned()];
    if let Ok(n) = std::fs::read_to_string("/proc/sys/kernel/hostname") {
        names.push(n.trim().to_owned());
    }
    let mut picked = None;
    for n in names {
        if super::policy::classify_host(&n).is_some() {
            continue;
        }
        let looked = tokio::net::lookup_host((n.as_str(), 80))
            .await
            .map(|a| a.collect::<Vec<_>>());
        if let Ok(addrs) = looked {
            if let Some(a) = addrs.iter().find(|a| a.ip().is_loopback()) {
                if addrs.iter().all(|b| b.ip() == a.ip()) {
                    picked = Some((n, a.ip()));
                    break;
                }
            }
        }
    }
    let Some((name, ip)) = picked else {
        eprintln!("skipped: no local alias resolves to one loopback address here");
        return;
    };
    let Ok(l) = TcpListener::bind((ip, 0)).await else {
        eprintln!("skipped: cannot bind {ip}");
        return;
    };
    let own = l.local_addr().unwrap();
    let count = Arc::new(AtomicUsize::new(0));
    let c = count.clone();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            c.fetch_add(1, Ordering::SeqCst);
            drop(s);
        }
    });
    let h = harness(Scope::new(), true).await;
    h.listener.set_other_listeners(vec![own]);
    let url = format!("http://{name}:{}/", own.port());
    let (status, head, body) = proxy_get(h.addr(), &url, &name, "").await;
    let body = String::from_utf8_lossy(&body).into_owned();
    assert_eq!(status, 403, "{name}: {head}{body}");
    assert!(
        head.to_ascii_lowercase().contains("x-hexe-error: refused"),
        "{head}"
    );
    assert!(body.contains("one of HEXE's own listeners"), "{body}");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(count.load(Ordering::SeqCst), 0, "never dialled");
    let snap = h.listener.stats().snapshot();
    assert!(
        snap.hosts
            .iter()
            .any(|(h, why, _)| h == &name.to_ascii_lowercase() && *why == Refusal::OwnPort),
        "{:?}",
        snap.hosts
    );
}

/// QA-1765: the pin never hides a real upstream certificate error. HEXE
/// verifies the upstream itself when `[proxy] upstream_tls_verify` is on
/// (off by default); a self-signed origin is answered with HEXE's own `502` naming
/// the TLS failure — inside the pinned TLS session, so the browser shows
/// that page instead of its interstitial — and the origin gets no request.
#[tokio::test]
async fn an_invalid_upstream_certificate_is_surfaced_not_hidden() {
    let mut h = harness_with(scope_of(&["127.0.0.1"]), true, UpstreamTls::default()).await;
    let hits = Arc::new(AtomicUsize::new(0));
    let (leaf, key) = self_signed();
    // Even a chain carrying the project CA certificate itself.
    let origin = https_origin(hits.clone(), vec![leaf, h.ca.cert_der().clone()], key).await;
    let (mut tls, chain) = connect_tls(h.addr(), "127.0.0.1", origin.port())
        .await
        .unwrap();
    assert_eq!(chain[1].as_ref(), h.ca.cert_der().as_ref(), "pinned chain");
    let (status, head, body) = tls_get(&mut tls, "127.0.0.1", "Sec-Fetch-Mode: navigate\r\n").await;
    let body = String::from_utf8_lossy(&body).into_owned();
    assert_eq!(status, 502, "{head}{body}");
    assert!(
        head.to_ascii_lowercase()
            .contains("x-hexe-error: upstream-tls"),
        "{head}{body}"
    );
    assert!(!body.contains(MARKER));
    // D1: the navigation gets the page, in parts: what failed, the
    // instruction block, the raw error apart.
    assert!(head.contains("text/html"), "{head}");
    assert!(
        body.contains("<h1>Secure connection to 127.0.0.1 failed</h1>"),
        "{body}"
    );
    assert!(body.contains("<h2>What you can do</h2>"), "{body}");
    assert!(
        body.contains(
            "Verify upstream TLS is on in this project. To test this host anyway, turn it \
             off in <code>Settings › Proxy</code> (HEXE ships with it off)."
        ),
        "{body}"
    );
    assert!(body.contains("<h2>Technical details</h2>"), "{body}");
    assert!(body.contains("<pre>invalid peer certificate"), "{body}");
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "no request reached the origin"
    );
    // It is reported, not silently dropped (the engine records the row).
    let reported = async {
        loop {
            if let EngineEvent::ProxyError(e) = h.events.recv().await.unwrap() {
                if e.kind == crate::proxy::ProxyErrorKind::UpstreamTls {
                    break;
                }
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(60), reported)
        .await
        .expect("an upstream-tls error event");
}

/// Playtest D1/D2: one shared style colours every page the listener serves
/// — its own (landing, refusal) and the proxy's error page — and a theme
/// change (the handle set again) re-colours the next answer.
#[tokio::test]
async fn every_page_follows_the_shared_style() {
    use crate::page::{PageStyle, Rgb};
    let h = harness(scope_of(&["127.0.0.1"]), true).await;
    // An in-scope port nobody listens on: the proxy's own error page. Held
    // for the whole test (bound, not listening), so no other test gets it.
    let held = tokio::net::TcpSocket::new_v4().unwrap();
    held.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let closed = held.local_addr().unwrap().port();
    let nav = "Sec-Fetch-Mode: navigate\r\n";
    let dead = format!("http://127.0.0.1:{closed}/");
    let pages = |h: &Harness| {
        let addr = h.addr();
        let dead = dead.clone();
        async move {
            let mut out = Vec::new();
            for (url, host, status) in [
                ("http://hexe/", "hexe", 200),
                ("http://out.test/", "out.test", 403),
                (dead.as_str(), "127.0.0.1", 502),
            ] {
                let (got, head, body) = proxy_get(addr, url, host, nav).await;
                assert_eq!(got, status, "{url}: {head}");
                assert!(head.contains("text/html"), "{url}: {head}");
                out.push(String::from_utf8_lossy(&body).into_owned());
            }
            out
        }
    };
    let dark = PageStyle::DARK.background.to_string();
    for body in pages(&h).await {
        assert!(body.contains(&format!("background:{dark}")), "{body}");
    }
    h.pages.set(PageStyle {
        background: Rgb(0x12, 0x34, 0x56),
        ..PageStyle::LIGHT
    });
    for body in pages(&h).await {
        assert!(body.contains("background:#123456"), "{body}");
        assert!(!body.contains(&dark), "{body}");
    }
    // The text bodies carry no colour at all.
    let (_, head, body) = proxy_get(h.addr(), &dead, "127.0.0.1", "Accept: */*\r\n").await;
    assert!(head.contains("text/plain"), "{head}");
    assert!(
        body.starts_with(b"hexe: "),
        "{}",
        String::from_utf8_lossy(&body)
    );
}
