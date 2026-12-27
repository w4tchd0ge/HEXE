//! The upstream proxy end to end (`docs/ux/upstream-proxy.md`), through
//! small HTTP and SOCKS5 proxies of its own on 127.0.0.1. Targets have
//! names under `.test`, which only those proxies can resolve: a request
//! that arrives went through one.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test helpers fail loudly

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use bytes::Bytes;
use hexe_core::actions::replay::{CancellationToken, ReplayItem};
use hexe_core::actions::{replay, ReplayOptions, ReplayPlan, ReplayReport};
use hexe_core::browser::listener::{ListenerOptions, ManagedListener, FIRST_EXCHANGE_ID};
use hexe_core::browser::policy::{judge_address, LandingInfo, OwnListeners};
use hexe_core::canary::{Canary, CanaryEngine};
use hexe_core::cert::CertAuthority;
use hexe_core::creds::Secret;
use hexe_core::history::{
    HistoryId, HistoryOutcome, HistoryQuery, HistoryStore, HistorySummary, NewEntry, StoreOptions,
    ToolSource,
};
use hexe_core::http::{HttpMessage, Span};
use hexe_core::insertion::{Context, Encoding, InsertionPoint, InsertionPoints};
use hexe_core::net::tls::{self as ntls, UpstreamTls, ALPN_H2, ALPN_HTTP11};
use hexe_core::net::upstream::{ProxyAddr, Upstream, UpstreamConfig};
use hexe_core::net::{
    AddrGuard, Client, ClientConfig, ConnectPolicy, DialProbe, NetError, Protocol, ProxyFailure,
    Scheme, SendOptions, Target,
};
use hexe_core::proxy::{PassThrough, ProxyConfig, ProxyErrorKind, ProxyHandle, ProxyServer};
use hexe_core::recast::{RecastEngine, RecastSet};
use hexe_core::ritual::{
    Attack, AttackConfig, AttackEvent, AttackHandle, AttackResult, AttackStart, AttackType,
    NumberRange, PayloadSet,
};
use hexe_core::scanner::{
    Check, InsertionTarget, LoginPause, NoFileResolver, ScanError, ScanRunner,
};
use hexe_core::scope::{Scope, ScopeRule, SharedScope};
use hexe_core::send::{SendEngine, SendParams, SendPlan, Step, Sync as RaceSync};
use hexe_core::signals::{self, Cause, Sources};
use hexe_core::tools::AlwaysAllow;
use hexe_core::EngineEvent;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_rustls::{TlsAcceptor, TlsConnector};

const WAIT: Duration = Duration::from_secs(10);
/// The longest wait for an attack's next step: it only ends a hang.
const HANG: Duration = Duration::from_secs(60);
const PASSWORD: &str = "CANARY-pw-1";

// ---- targets ---------------------------------------------------------------

/// A target that notes what it gets.
struct Origin {
    port: u16,
    conns: Arc<AtomicUsize>,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Origin {
    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
    fn conns(&self) -> usize {
        self.conns.load(Ordering::SeqCst)
    }
}

async fn read_head<S: AsyncRead + Unpin>(io: &mut S) -> Option<String> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut b = [0u8; 1];
        if io.read(&mut b).await.ok()? == 0 {
            return None;
        }
        head.push(b[0]);
    }
    Some(String::from_utf8_lossy(&head).into_owned())
}

async fn serve_h1<S: AsyncRead + AsyncWrite + Unpin>(mut io: S, seen: Arc<Mutex<Vec<String>>>) {
    while let Some(head) = read_head(&mut io).await {
        let upgrade = head.to_ascii_lowercase().contains("upgrade: websocket");
        seen.lock().unwrap().push(head);
        if upgrade {
            let _ = io
                .write_all(
                    b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\
                      Connection: Upgrade\r\nSec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n\r\n",
                )
                .await;
            let (mut r, mut w) = tokio::io::split(io);
            let _ = tokio::io::copy(&mut r, &mut w).await;
            return;
        }
        if io
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi")
            .await
            .is_err()
        {
            return;
        }
    }
}

async fn serve_h2<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(
    io: S,
    seen: Arc<Mutex<Vec<String>>>,
) {
    let mut conn = h2::server::handshake(io).await.unwrap();
    while let Some(Ok((req, mut respond))) = conn.accept().await {
        seen.lock().unwrap().push(format!("h2 {}", req.uri()));
        let mut s = respond
            .send_response(http::Response::new(()), false)
            .unwrap();
        s.send_data(Bytes::from_static(b"two"), true).unwrap();
    }
}

async fn origin(tls: Option<Arc<rustls::ServerConfig>>) -> Origin {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let conns = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (c, s) = (conns.clone(), seen.clone());
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            c.fetch_add(1, Ordering::SeqCst);
            let (tls, seen) = (tls.clone(), s.clone());
            tokio::spawn(async move {
                let Some(tls) = tls else {
                    return serve_h1(tcp, seen).await;
                };
                let Ok(io) = TlsAcceptor::from(tls).accept(tcp).await else {
                    return;
                };
                if io.get_ref().1.alpn_protocol() == Some(ALPN_H2) {
                    serve_h2(io, seen).await;
                } else {
                    serve_h1(io, seen).await;
                }
            });
        }
    });
    Origin { port, conns, seen }
}

// ---- proxies ---------------------------------------------------------------

/// A proxy that notes the heads (HTTP) or names (SOCKS5) it gets.
struct Relay {
    addr: SocketAddr,
    seen: Arc<Mutex<Vec<String>>>,
    /// Takes no login any more (HTTP only).
    expired: Arc<AtomicBool>,
}

impl Relay {
    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

/// How a test proxy behaves.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Open,
    /// Wants `me` and [`PASSWORD`].
    Login,
    /// Refuses every connection to a target.
    Refuse,
    /// Refuses connections to this address (SOCKS5 only).
    Not(&'static str),
    /// Accepts and says nothing.
    Mute,
}

/// Every name is this machine.
async fn to_target(host_port: &str) -> TcpStream {
    let port: u16 = host_port.rsplit(':').next().unwrap().parse().unwrap();
    TcpStream::connect(("127.0.0.1", port)).await.unwrap()
}

async fn http_proxy(mode: Mode) -> Relay {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    let expired = Arc::new(AtomicBool::new(false));
    let ended = expired.clone();
    let login = base64::engine::general_purpose::STANDARD.encode(format!("me:{PASSWORD}"));
    tokio::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            let (seen, login, ended) = (s.clone(), login.clone(), ended.clone());
            tokio::spawn(async move {
                while let Some(head) = read_head(&mut client).await {
                    seen.lock().unwrap().push(head.clone());
                    let answer: &[u8] = match mode {
                        Mode::Mute => {
                            tokio::time::sleep(WAIT * 6).await;
                            return;
                        }
                        Mode::Refuse => b"HTTP/1.1 403 CANARY-reason\r\nContent-Length: 0\r\n\r\n",
                        Mode::Login
                            if ended.load(Ordering::SeqCst)
                                || !head.contains(&format!("Basic {login}\r\n")) =>
                        {
                            b"HTTP/1.1 407 Login\r\nProxy-Authenticate: Basic\r\nContent-Length: 0\r\n\r\n"
                        }
                        _ => b"",
                    };
                    if !answer.is_empty() {
                        client.write_all(answer).await.unwrap();
                        continue;
                    }
                    let target = head.split(' ').nth(1).unwrap().to_owned();
                    if head.starts_with("CONNECT ") {
                        let mut up = to_target(&target).await;
                        client
                            .write_all(b"HTTP/1.1 200 Connected\r\n\r\n")
                            .await
                            .unwrap();
                        let _ = tokio::io::copy_bidirectional(&mut client, &mut up).await;
                        return;
                    }
                    let rest = target.strip_prefix("http://").expect("absolute form");
                    let (authority, path) = rest.split_once('/').unwrap();
                    let mut up = to_target(authority).await;
                    // As RFC 9112 §3.2.2 has it: what the client says in
                    // `Host` is replaced by the name in the URL.
                    let head: String = head
                        .replacen(&target, &format!("/{path}"), 1)
                        .split_inclusive("\r\n")
                        .filter(|l| !l.starts_with("Proxy-Authorization"))
                        .filter(|l| !l.to_ascii_lowercase().starts_with("host:"))
                        .collect();
                    let head = head.replacen("\r\n", &format!("\r\nHost: {authority}\r\n"), 1);
                    up.write_all(head.as_bytes()).await.unwrap();
                    let head = read_head(&mut up).await.unwrap();
                    client.write_all(head.as_bytes()).await.unwrap();
                    let mut body = [0u8; 2];
                    up.read_exact(&mut body).await.unwrap();
                    client.write_all(&body).await.unwrap();
                }
            });
        }
    });
    Relay {
        addr,
        seen,
        expired,
    }
}

async fn socks_proxy(mode: Mode) -> Relay {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let s = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut c, _)) = listener.accept().await {
            let seen = s.clone();
            tokio::spawn(async move {
                let n = usize::from(c.read_u16().await.ok()?.to_be_bytes()[1]);
                let mut methods = vec![0u8; n];
                c.read_exact(&mut methods).await.ok()?;
                match mode {
                    Mode::Mute => tokio::time::sleep(WAIT * 6).await,
                    Mode::Login if !methods.contains(&2) => {
                        c.write_all(&[5, 0xff]).await.ok()?;
                        return None;
                    }
                    Mode::Login => {
                        c.write_all(&[5, 2]).await.ok()?;
                        c.read_u8().await.ok()?;
                        let mut parts = Vec::new();
                        for _ in 0..2 {
                            let mut part = vec![0u8; usize::from(c.read_u8().await.ok()?)];
                            c.read_exact(&mut part).await.ok()?;
                            parts.push(String::from_utf8(part).unwrap());
                        }
                        let ok = parts == ["me", PASSWORD];
                        c.write_all(&[1, u8::from(!ok)]).await.ok()?;
                    }
                    _ => c.write_all(&[5, 0]).await.ok()?,
                }
                let mut head = [0u8; 4];
                c.read_exact(&mut head).await.ok()?;
                let host = if head[3] == 3 {
                    let mut name = vec![0u8; usize::from(c.read_u8().await.ok()?)];
                    c.read_exact(&mut name).await.ok()?;
                    format!("name {}", String::from_utf8(name).unwrap())
                } else {
                    let mut ip = [0u8; 4];
                    c.read_exact(&mut ip).await.ok()?;
                    format!("ip {}", std::net::Ipv4Addr::from(ip))
                };
                let host = format!("{host}:{}", c.read_u16().await.ok()?);
                seen.lock().unwrap().push(host.clone());
                let refused = match mode {
                    Mode::Refuse => true,
                    Mode::Not(ip) => host.starts_with(&format!("ip {ip}:")),
                    _ => false,
                };
                if refused {
                    c.write_all(&[5, 2, 0, 1, 0, 0, 0, 0, 0, 0]).await.ok()?;
                    return None;
                }
                let mut up = to_target(&host).await;
                c.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await.ok()?;
                tokio::io::copy_bidirectional(&mut c, &mut up).await.ok()
            });
        }
    });
    Relay {
        addr,
        seen,
        expired: Arc::default(),
    }
}

// ---- helpers ---------------------------------------------------------------

struct Pki {
    _dir: tempfile::TempDir,
    ca: Arc<CertAuthority>,
}

fn pki() -> Pki {
    let dir = tempfile::tempdir().unwrap();
    let ca = Arc::new(CertAuthority::load_or_create(dir.path()).unwrap());
    Pki { _dir: dir, ca }
}

impl Pki {
    fn server(&self, name: &str, alpn: &[&[u8]]) -> Arc<rustls::ServerConfig> {
        Arc::new(ntls::server_config(&self.ca.leaf_for(name).unwrap(), alpn).unwrap())
    }
}

fn setting(http: &str, https: &str, rules: &[String]) -> Upstream {
    let up = Upstream::new(UpstreamConfig::read(http, https, rules, false));
    for (p, _) in up.passwords() {
        up.set_password(&p, Some(Secret::new(PASSWORD)));
    }
    up
}

/// A client whose resolver and sockets are watched.
fn client(up: &Upstream, pki: Option<&Pki>, connect: ConnectPolicy) -> (Client, DialProbe) {
    let probe = DialProbe::new();
    let client = Client::new(ClientConfig {
        connect_timeout: Duration::from_secs(2),
        tls: UpstreamTls::Verify {
            extra_roots: pki.iter().map(|p| p.ca.cert_der().clone()).collect(),
        },
        connect,
        probe: Some(probe.clone()),
        upstream: up.clone(),
        ..ClientConfig::default()
    })
    .unwrap();
    (client, probe)
}

fn get(host: &str) -> HttpMessage {
    HttpMessage::request(format!("GET /p HTTP/1.1\r\nHost: {host}\r\n\r\n"))
}

/// [`get`] with the `Host` a client writes for `target`.
fn get_from(target: &Target) -> HttpMessage {
    get(&target.authority())
}

async fn send(
    client: &Client,
    target: &Target,
    request: &HttpMessage,
) -> Result<hexe_core::net::Exchange, NetError> {
    tokio::time::timeout(WAIT, client.send(target, request, &SendOptions::default()))
        .await
        .unwrap()
}

fn why(r: Result<hexe_core::net::Exchange, NetError>) -> ProxyFailure {
    match r {
        Err(NetError::UpstreamProxy { why, .. }) => *why,
        other => panic!("{other:?}"),
    }
}

async fn hexe(up: &Upstream, pki: &Pki) -> (ProxyHandle, mpsc::UnboundedReceiver<EngineEvent>) {
    let mut config = ProxyConfig {
        listen: "127.0.0.1:0".parse().unwrap(),
        ..ProxyConfig::default()
    };
    config.client.upstream = up.clone();
    config.client.connect_timeout = Duration::from_secs(2);
    config.client.tls = UpstreamTls::Verify {
        extra_roots: vec![pki.ca.cert_der().clone()],
    };
    let (tx, rx) = mpsc::unbounded_channel();
    let handle = ProxyServer::start(config, pki.ca.clone(), Arc::new(PassThrough), tx)
        .await
        .unwrap();
    (handle, rx)
}

// ---- tests -----------------------------------------------------------------

#[tokio::test]
async fn http_goes_to_an_http_proxy_in_absolute_form_and_the_target_sees_no_login() {
    let (target, proxy) = (origin(None).await, http_proxy(Mode::Login).await);
    let up = setting(&format!("http://me@{}", proxy.addr), "", &[]);
    let (client, probe) = client(&up, None, ConnectPolicy::Any);
    let t = Target::new(Scheme::Http, "shop.test", target.port);
    let request = get_from(&t);
    let x = send(&client, &t, &request).await.unwrap();
    assert_eq!(x.response.body(), b"hi");
    assert_eq!(x.request.as_bytes(), request.as_bytes(), "what is recorded");
    assert_eq!(x.via.as_deref(), Some(&*format!("http://{}", proxy.addr)));
    let line = format!("GET http://shop.test:{}/p HTTP/1.1\r\n", target.port);
    assert!(proxy.seen()[0].starts_with(&line), "{:?}", proxy.seen());
    let got = target.seen().join("");
    assert!(
        got.starts_with("GET /p ") && !got.contains("Proxy-"),
        "{got}"
    );
    assert!(probe.resolved().is_empty(), "no local lookup");
    assert_eq!(probe.dialled(), [proxy.addr]);
    assert!(!format!("{x:?}{client:?}").contains("CANARY"));
}

#[tokio::test]
async fn a_request_the_proxy_could_not_pass_on_goes_through_a_tunnel() {
    let (target, proxy) = (origin(None).await, http_proxy(Mode::Login).await);
    let up = setting(&format!("http://me@{}", proxy.addr), "", &[]);
    let (client, _) = client(&up, None, ConnectPolicy::Any);
    let t = Target::new(Scheme::Http, "shop.test", target.port);
    // The target's own login, which the proxy would take for its own.
    let raw = format!(
        "GET /p HTTP/1.1\r\nHost: {}\r\nProxy-Authorization: Basic eA==\r\n\r\n",
        t.authority()
    );
    send(&client, &t, &HttpMessage::request(raw.clone()))
        .await
        .unwrap();
    assert!(proxy.seen()[0].starts_with(&format!("CONNECT shop.test:{} ", target.port)));
    assert_eq!(target.seen(), [raw], "byte for byte");
}

/// UPSTREAM-1: a proxy writes its own `Host`, so only a request that has
/// that one anyway goes to it in absolute form.
#[tokio::test]
async fn the_target_gets_the_host_that_hexe_shows() {
    let (target, proxy) = (origin(None).await, http_proxy(Mode::Open).await);
    let up = setting("", "", &[format!("* http://{}", proxy.addr)]);
    let (client, _) = client(&up, None, ConnectPolicy::Any);
    let t = Target::new(Scheme::Http, "127.0.0.1", target.port);
    let own = t.authority();
    for (hosts, absolute) in [
        (format!("Host: {own}\r\n"), true),
        ("Host: app.test\r\n".to_owned(), false),
        ("Host: 127.0.0.1\r\n".to_owned(), false),
        (format!("Host: {own}\r\nHost: app.test\r\n"), false),
        (String::new(), false),
    ] {
        let raw = format!("GET /p HTTP/1.1\r\n{hosts}\r\n");
        let x = send(&client, &t, &HttpMessage::request(raw.clone()))
            .await
            .unwrap();
        assert_eq!(x.request.as_bytes(), raw.as_bytes());
        assert_eq!(target.seen().last(), Some(&raw), "what HEXE shows");
        let asked = proxy.seen().pop().unwrap();
        assert_eq!(asked.starts_with("GET http://"), absolute, "{asked}");
    }
    // A kept connection of the first kind does not carry the second.
    let first = get_from(&t);
    let conn = client.connect_for(&t, &first, false).await.unwrap();
    assert!(conn.carries(&first) && !conn.carries(&get("app.test")));
    // No tunnel, no request.
    let strict = http_proxy(Mode::Refuse).await;
    up.set_config(UpstreamConfig::read(
        "",
        "",
        &[format!("* http://{}", strict.addr)],
        false,
    ));
    let before = target.conns();
    let r = send(&client, &t, &get("app.test")).await;
    assert_eq!(why(r), ProxyFailure::Status(403));
    assert_eq!(target.conns(), before);
}

/// UPSTREAM-3: a rule for a network and a name nobody looked up.
#[tokio::test]
async fn a_name_that_may_lead_into_a_rules_network_is_neither_looked_up_nor_dialled() {
    let (target, proxy) = (origin(None).await, socks_proxy(Mode::Open).await);
    let net = format!("127.0.0.0/8 socks5://{}", proxy.addr);
    let up = setting("", "", std::slice::from_ref(&net));
    let (client, probe) = client(&up, None, ConnectPolicy::Any);
    let named = Target::new(Scheme::Http, "intranet.test", target.port);
    let e = send(&client, &named, &get_from(&named)).await.unwrap_err();
    assert!(
        e.to_string().contains("intranet.test: upstream proxy"),
        "{e}"
    );
    assert!(probe.resolved().is_empty() && probe.dialled().is_empty());
    assert!(proxy.seen().is_empty() && target.conns() == 0);
    // A rule for the name decides it.
    let rules = [net, format!("*.test socks5://{}", proxy.addr)];
    up.set_config(UpstreamConfig::read("", "", &rules, false));
    send(&client, &named, &get_from(&named)).await.unwrap();
    assert!(probe.resolved().is_empty());
}

#[tokio::test]
async fn https_and_http2_go_through_connect_and_socks5_by_name() {
    let pki = pki();
    let target = origin(Some(pki.server("shop.test", &[ALPN_H2, ALPN_HTTP11]))).await;
    let t = Target::new(Scheme::Https, "shop.test", target.port);
    let http = http_proxy(Mode::Login).await;
    let socks = socks_proxy(Mode::Login).await;
    for proxy in [
        format!("http://me@{}", http.addr),
        format!("socks5://me@{}", socks.addr),
    ] {
        let up = setting("", &proxy, &[]);
        let (client, probe) = client(&up, Some(&pki), ConnectPolicy::Any);
        let x = send(&client, &t, &get("shop.test")).await.unwrap();
        assert_eq!(
            (x.protocol, x.response.body()),
            (Protocol::Http1, &b"hi"[..])
        );
        let h2 = HttpMessage::request("GET /two HTTP/2\r\nHost: shop.test\r\n\r\n");
        let x = send(&client, &t, &h2).await.unwrap();
        assert_eq!(
            (x.protocol, x.response.body()),
            (Protocol::Http2, &b"two"[..])
        );
        assert!(x.via.is_some());
        assert!(probe.resolved().is_empty());
    }
    assert!(!target.seen().join("").contains("Proxy-"));
    assert_eq!(socks.seen()[0], format!("name shop.test:{}", target.port));
}

#[tokio::test]
async fn nothing_goes_direct_when_the_proxy_fails() {
    let target = origin(None).await;
    let dead = {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        l.local_addr().unwrap()
    };
    let t = Target::new(Scheme::Http, "127.0.0.1", target.port);
    let (h, s) = (
        http_proxy(Mode::Refuse).await,
        socks_proxy(Mode::Refuse).await,
    );
    let (hm, sm) = (http_proxy(Mode::Mute).await, socks_proxy(Mode::Mute).await);
    let (hl, sl) = (
        http_proxy(Mode::Login).await,
        socks_proxy(Mode::Login).await,
    );
    type Expected = fn(&ProxyFailure) -> bool;
    let cases: Vec<(String, Expected)> = vec![
        (format!("http://{dead}"), |f| {
            matches!(f, ProxyFailure::Connect(_))
        }),
        (format!("socks5://{dead}"), |f| {
            matches!(f, ProxyFailure::Connect(_))
        }),
        (format!("socks5://{}", s.addr), |f| {
            matches!(f, ProxyFailure::Socks(_))
        }),
        (format!("socks5://{}", sm.addr), |f| {
            *f == ProxyFailure::Timeout
        }),
        (format!("http://{}", hl.addr), |f| {
            *f == ProxyFailure::LoginWanted
        }),
        (format!("socks5://{}", sl.addr), |f| {
            *f == ProxyFailure::LoginWanted
        }),
        (format!("http://you@{}", hl.addr), |f| {
            *f == ProxyFailure::LoginRefused
        }),
        (format!("socks5://you@{}", sl.addr), |f| {
            *f == ProxyFailure::LoginRefused
        }),
        // Not a proxy at all: a SOCKS5 greeting to an HTTP server.
        (format!("socks5://{}", h.addr), |_| true),
        ("http://no-such-proxy.invalid".into(), |f| {
            *f == ProxyFailure::Resolve
        }),
    ];
    for (proxy, expected) in cases {
        let up = setting("", "", &[format!("* {proxy}")]);
        let (client, probe) = client(&up, None, ConnectPolicy::Any);
        let r = send(&client, &t, &get_from(&t)).await;
        let shown = format!("{}", r.as_ref().unwrap_err());
        let label = proxy.parse::<ProxyAddr>().unwrap().label();
        assert!(shown.contains(&label), "names the proxy: {shown}");
        assert!(
            !shown.contains("CANARY") && !shown.contains("you@"),
            "{shown}"
        );
        let f = why(r);
        assert!(expected(&f), "{proxy}: {f:?}");
        // A proxy that says it cannot reach the target works.
        assert_eq!(up.is_failing(), !matches!(f, ProxyFailure::Socks(_)));
        assert!(probe.dialled().iter().all(|a| a.port() != target.port));
    }
    // CONNECT refused, or never answered.
    let https = Target::new(Scheme::Https, "127.0.0.1", target.port);
    for (addr, expected) in [
        (h.addr, ProxyFailure::Status(403)),
        (hm.addr, ProxyFailure::Timeout),
    ] {
        let up = setting("", "", &[format!("* http://{addr}")]);
        let (client, _) = client(&up, None, ConnectPolicy::Any);
        assert_eq!(why(send(&client, &https, &get("x")).await), expected);
    }
    assert_eq!(target.conns(), 0, "nothing went direct");
}

#[tokio::test]
async fn the_first_rule_decides_and_a_change_ends_kept_connections() {
    let target = origin(None).await;
    let (a, b) = (http_proxy(Mode::Open).await, socks_proxy(Mode::Open).await);
    let up = setting(
        "",
        "",
        &[
            format!("one.test http://{}", a.addr),
            format!("*.test socks5://{}", b.addr),
        ],
    );
    let (client, probe) = client(&up, None, ConnectPolicy::Any);
    let one = Target::new(Scheme::Http, "one.test", target.port);
    let two = Target::new(Scheme::Http, "two.test", target.port);
    let request = get("x");
    send(&client, &one, &request).await.unwrap();
    send(&client, &two, &request).await.unwrap();
    assert_eq!((a.seen().len(), b.seen().len()), (1, 1));
    let mut conn = client.connect(&two, false).await.unwrap();
    conn.send(&request, &SendOptions::default()).await.unwrap();
    assert!(conn.is_reusable());
    up.set_config(UpstreamConfig::read(
        "",
        "",
        &["two.test direct".into()],
        false,
    ));
    assert!(!conn.is_reusable(), "opened under the old setting");
    // And a direct target is dialled as ever.
    let local = Target::new(Scheme::Http, "127.0.0.1", target.port);
    let x = send(&client, &local, &request).await.unwrap();
    assert_eq!(x.via, None);
    assert_eq!(probe.dialled().last().unwrap().port(), target.port);
}

#[tokio::test]
async fn hexes_own_listener_is_not_a_proxy() {
    let pki = pki();
    let (handle, _rx) = hexe(&Upstream::default(), &pki).await;
    let own = handle.local_addr();
    let up = setting(&format!("http://localhost:{}", own.port()), "", &[]);
    up.set_own_listeners(vec![own]);
    let (client, _) = client(&up, None, ConnectPolicy::Any);
    let t = Target::new(Scheme::Http, "shop.test", 80);
    assert_eq!(why(send(&client, &t, &get("x")).await), ProxyFailure::Loop);
    let proxy: ProxyAddr = format!("http://{own}").parse().unwrap();
    assert!(up.test(&proxy, WAIT).await.is_err());
}

/// UPSTREAM-2: an address counts as HEXE's for as long as HEXE listens there.
#[tokio::test]
async fn an_address_hexe_left_can_be_a_proxy() {
    let (pki, up) = (pki(), Upstream::default());
    let (handle, _rx) = hexe(&up, &pki).await;
    let own = handle.local_addr();
    let proxy: ProxyAddr = format!("http://{own}").parse().unwrap();
    let e = up.test(&proxy, WAIT).await.unwrap_err();
    assert!(e.to_string().contains("HEXE's own listener"), "{e}");
    handle.shutdown().await;
    let e = up.test(&proxy, WAIT).await.unwrap_err();
    assert!(e.to_string().contains("could not connect"), "{e}");
}

#[tokio::test]
async fn a_name_whose_address_would_be_checked_is_refused_until_the_user_accepts() {
    let (target, proxy) = (origin(None).await, socks_proxy(Mode::Open).await);
    let own = OwnListeners::default();
    let guard = AddrGuard::new(move |_, addr| match judge_address(&own, addr) {
        Some(why) => Err(why.label().to_owned()),
        None => Ok(()),
    });
    let policy = ConnectPolicy::Guarded {
        loopback_only: false,
        guard,
    };
    let rules = [format!("* socks5://{}", proxy.addr)];
    let up = setting("", "", &rules);
    let (guarded, probe) = client(&up, None, policy);
    let named = Target::new(Scheme::Http, "shop.test", target.port);
    let metadata = Target::new(Scheme::Http, "169.254.169.254", 80);
    let request = get("x");
    let e = send(&guarded, &named, &request).await.unwrap_err();
    assert!(e.to_string().contains("Allow unchecked names"), "{e}");
    assert!(send(&guarded, &metadata, &request).await.is_err());
    assert!(probe.dialled().is_empty() && proxy.seen().is_empty());
    up.set_config(UpstreamConfig::read("", "", &rules, true));
    send(&guarded, &named, &request).await.unwrap();
    // An address is still checked.
    let e = send(&guarded, &metadata, &request).await.unwrap_err();
    assert!(matches!(e, NetError::Refused(_)), "{e}");
    // A loopback-only client never uses a proxy, whatever is accepted.
    let (caged, probe) = client(&up, None, ConnectPolicy::LoopbackOnly);
    let local = Target::new(Scheme::Http, "127.0.0.1", target.port);
    assert!(send(&caged, &local, &request).await.is_err());
    assert!(probe.dialled().is_empty());
}

#[tokio::test]
async fn test_talks_to_the_proxy_only() {
    let socks = socks_proxy(Mode::Login).await;
    let http = http_proxy(Mode::Login).await;
    let good = format!("socks5://me@{}", socks.addr);
    let web = format!("http://me@{}", http.addr);
    let up = setting(&good, &web, &[]);
    assert!(up.test(&good.parse().unwrap(), WAIT).await.unwrap());
    assert!(!up.test(&web.parse().unwrap(), WAIT).await.unwrap());
    up.set_password(&good.parse().unwrap(), Some(Secret::new("wrong")));
    let e = up.test(&good.parse().unwrap(), WAIT).await.unwrap_err();
    assert!(e.to_string().contains("refused the user name"), "{e}");
    assert!(socks.seen().is_empty() && http.seen().is_empty());
}

// ---- through HEXE's own proxy ----------------------------------------------

#[tokio::test]
async fn proxied_requests_and_their_rows_say_the_way() {
    let pki = pki();
    let (target, proxy) = (origin(None).await, http_proxy(Mode::Login).await);
    let up = setting(&format!("http://me@{}", proxy.addr), "", &[]);
    let (handle, mut rx) = hexe(&up, &pki).await;
    let mut c = TcpStream::connect(handle.local_addr()).await.unwrap();
    let ask = format!(
        "GET http://shop.test:{0}/p HTTP/1.1\r\nHost: shop.test:{0}\r\n\r\n",
        target.port
    );
    for _ in 0..2 {
        c.write_all(ask.as_bytes()).await.unwrap();
        assert!(read_head(&mut c).await.unwrap().starts_with("HTTP/1.1 200"));
        c.read_exact(&mut [0u8; 2]).await.unwrap();
    }
    let mut rows = 0;
    while rows < 2 {
        let Some(EngineEvent::ProxyExchange(x)) =
            tokio::time::timeout(WAIT, rx.recv()).await.unwrap()
        else {
            continue;
        };
        rows += 1;
        assert!(!format!("{x:?}").contains("Proxy-Authorization"));
        let entry = NewEntry::from_exchange(*x);
        let via = format!("http://{}", proxy.addr);
        assert_eq!(entry.wire.via.as_deref(), Some(&*via), "no user name");
        let text = entry.wire.to_text().unwrap();
        assert_eq!(hexe_core::proxy::WireFacts::from_text(&text), entry.wire);
    }
    // The login is wrong now: the browser is not asked for one.
    let p: ProxyAddr = format!("http://me@{}", proxy.addr).parse().unwrap();
    up.set_password(&p, Some(Secret::new("CANARY-wrong")));
    c.write_all(ask.as_bytes()).await.unwrap();
    let head = read_head(&mut c).await.unwrap();
    assert!(head.starts_with("HTTP/1.1 502"), "{head}");
    assert!(head.contains("X-Hexe-Error: upstream-proxy"), "{head}");
    assert!(!head.contains("Proxy-Authenticate"));
    let e = loop {
        if let Some(EngineEvent::ProxyError(e)) =
            tokio::time::timeout(WAIT, rx.recv()).await.unwrap()
        {
            break e;
        }
    };
    assert_eq!(e.kind, ProxyErrorKind::UpstreamProxy);
    assert!(e.wire.refused, "it was written before the 407");
    assert!(e.wire.via.is_some() && !format!("{e:?}").contains("CANARY"));
    assert_eq!(target.seen().len(), 2);
}

#[tokio::test]
async fn a_websocket_and_a_raw_tunnel_go_through_connect() {
    let pki = pki();
    let (target, proxy) = (origin(None).await, http_proxy(Mode::Open).await);
    let way = format!("http://{}", proxy.addr);
    let up = setting(&way, &way, &[]);
    let (handle, _rx) = hexe(&up, &pki).await;
    let mut c = TcpStream::connect(handle.local_addr()).await.unwrap();
    let ask = format!(
        "GET http://shop.test:{0}/ws HTTP/1.1\r\nHost: shop.test:{0}\r\nUpgrade: websocket\r\n\
         Connection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
        target.port
    );
    c.write_all(ask.as_bytes()).await.unwrap();
    assert!(read_head(&mut c).await.unwrap().starts_with("HTTP/1.1 101"));
    let frame = [0x81, 0x82, 0, 0, 0, 0, b'h', b'i'];
    c.write_all(&frame).await.unwrap();
    let mut back = [0u8; 8];
    c.read_exact(&mut back).await.unwrap();
    assert_eq!(back, frame);
    // Neither TLS nor HTTP.
    let raw = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = raw.local_addr().unwrap().port();
    let mut c = TcpStream::connect(handle.local_addr()).await.unwrap();
    c.write_all(format!("CONNECT raw.test:{port} HTTP/1.1\r\n\r\n").as_bytes())
        .await
        .unwrap();
    read_head(&mut c).await.unwrap();
    c.write_all(b"\x00\x01ping").await.unwrap();
    let (mut server, _) = tokio::time::timeout(WAIT, raw.accept())
        .await
        .unwrap()
        .unwrap();
    let mut got = [0u8; 6];
    server.read_exact(&mut got).await.unwrap();
    assert_eq!(&got, b"\x00\x01ping");
    let seen = proxy.seen();
    assert_eq!(seen.len(), 2);
    assert!(seen[0].starts_with(&format!("CONNECT shop.test:{} ", target.port)));
    assert!(seen[1].starts_with(&format!("CONNECT raw.test:{port} ")));
}

/// One HTTP/2 request of a browser, answered.
async fn get_h2(sender: &h2::client::SendRequest<Bytes>, authority: &str) {
    let mut sender = sender.clone().ready().await.unwrap();
    let request = http::Request::get(format!("https://{authority}/two"))
        .body(())
        .unwrap();
    let (answer, _) = sender.send_request(request, true).unwrap();
    let answer = tokio::time::timeout(WAIT, answer).await.unwrap().unwrap();
    assert_eq!(answer.status(), 200);
}

/// A browser's HTTP/2 connection to `authority` through HEXE.
async fn browser_h2(
    handle: &ProxyHandle,
    pki: &Pki,
    authority: &str,
) -> h2::client::SendRequest<Bytes> {
    let mut tcp = TcpStream::connect(handle.local_addr()).await.unwrap();
    tcp.write_all(format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n\r\n").as_bytes())
        .await
        .unwrap();
    assert!(read_head(&mut tcp)
        .await
        .unwrap()
        .starts_with("HTTP/1.1 200"));
    let mut roots = rustls::RootCertStore::empty();
    roots.add(pki.ca.cert_der().clone()).unwrap();
    let mut config = rustls::ClientConfig::builder_with_provider(ntls::provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![ALPN_H2.to_vec()];
    let name = rustls::pki_types::ServerName::try_from("shop.test").unwrap();
    let tls = TlsConnector::from(Arc::new(config))
        .connect(name, tcp)
        .await
        .unwrap();
    let (sender, conn) = h2::client::handshake(tls).await.unwrap();
    tokio::spawn(conn);
    sender
}

/// HTTP/2 streams of one browser connection share one upstream connection,
/// until the setting changes.
#[tokio::test]
async fn a_kept_http2_connection_ends_with_the_setting() {
    let pki = pki();
    let target = origin(Some(pki.server("shop.test", &[ALPN_H2]))).await;
    let (a, b) = (http_proxy(Mode::Open).await, socks_proxy(Mode::Open).await);
    let up = setting("", &format!("http://{}", a.addr), &[]);
    let (handle, _rx) = hexe(&up, &pki).await;
    let authority = format!("shop.test:{}", target.port);
    let sender = browser_h2(&handle, &pki, &authority).await;
    get_h2(&sender, &authority).await;
    get_h2(&sender, &authority).await;
    assert_eq!((target.conns(), a.seen().len()), (1, 1), "one is kept");
    up.set_config(UpstreamConfig::read(
        "",
        &format!("socks5://{}", b.addr),
        &[],
        false,
    ));
    get_h2(&sender, &authority).await;
    assert_eq!((target.conns(), a.seen().len()), (2, 1));
    assert_eq!(b.seen(), [format!("name {authority}")]);
}

/// An HTTP/2 stream needs a tunnel: a 407 to `CONNECT` came before the
/// request was written. The row names the proxy and has no mark.
#[tokio::test]
async fn an_http2_request_without_a_tunnel_was_not_sent() {
    let pki = pki();
    let target = origin(Some(pki.server("shop.test", &[ALPN_H2]))).await;
    let proxy = http_proxy(Mode::Open).await;
    let way = format!("http://me@{}", proxy.addr);
    let up = setting("", &way, &[]);
    let (handle, mut rx) = hexe(&up, &pki).await;
    let authority = format!("shop.test:{}", target.port);
    let sender = browser_h2(&handle, &pki, &authority).await;
    // From here on it takes no login, on a new connection.
    let refusing = http_proxy(Mode::Login).await;
    let way = format!("http://me@{}", refusing.addr);
    up.set_config(UpstreamConfig::read("", &way, &[], false));
    up.set_password(&way.parse().unwrap(), Some(Secret::new("CANARY-wrong")));
    let mut sender = sender.ready().await.unwrap();
    let request = http::Request::get(format!("https://{authority}/two"))
        .body(())
        .unwrap();
    let (answer, _) = sender.send_request(request, true).unwrap();
    let answer = tokio::time::timeout(WAIT, answer).await.unwrap().unwrap();
    assert_eq!(answer.status(), 502);
    let e = loop {
        if let Some(EngineEvent::ProxyError(e)) =
            tokio::time::timeout(WAIT, rx.recv()).await.unwrap()
        {
            break e;
        }
    };
    let via = format!("http://{}", refusing.addr);
    assert_eq!(
        (e.wire.via.as_deref(), e.wire.refused),
        (Some(&*via), false)
    );
    assert!(target.seen().is_empty());
}

// ---- the tools -------------------------------------------------------------

async fn replayed(client: &Client, port: u16, pin: &[&str]) -> ReplayReport {
    let target = Target::new(Scheme::Http, "app.test", port);
    let plan = ReplayPlan {
        items: vec![ReplayItem {
            url: format!("http://app.test:{port}/p"),
            request: get_from(&target),
            target,
            pin: pin.iter().map(|ip| ip.parse().unwrap()).collect(),
        }],
        skipped: Vec::new(),
    };
    let options = ReplayOptions {
        interval: Duration::ZERO,
        timeout: WAIT,
    };
    let cancel = CancellationToken::new();
    replay(client, None, plan, &AlwaysAllow, options, &cancel).await
}

#[tokio::test]
async fn a_replay_keeps_its_address_its_host_and_its_next_address() {
    let target = origin(None).await;
    let (web, socks) = (
        http_proxy(Mode::Open).await,
        socks_proxy(Mode::Not("127.0.0.2")).await,
    );
    // The rule goes by the name, the proxy is asked for the address.
    let up = setting("", "", &[format!("app.test http://{}", web.addr)]);
    let (client, probe) = client(&up, None, ConnectPolicy::Any);
    assert_eq!(replayed(&client, target.port, &["127.0.0.1"]).await.sent, 1);
    let line = format!("CONNECT 127.0.0.1:{} ", target.port);
    assert!(web.seen()[0].starts_with(&line), "{:?}", web.seen());
    let host = format!("Host: app.test:{}\r\n", target.port);
    assert!(target.seen()[0].contains(&host), "{:?}", target.seen());
    // The first address cannot be reached: the next one is tried.
    let rules = [format!("app.test socks5://{}", socks.addr)];
    up.set_config(UpstreamConfig::read("", "", &rules, false));
    let report = replayed(&client, target.port, &["127.0.0.2", "127.0.0.1"]).await;
    assert_eq!((report.sent, report.failed), (1, 0));
    assert_eq!(socks.seen().len(), 2);
    assert!(!up.is_failing(), "one dead address is not a dead proxy");
    // Without an address its name is refused until the user accepts that.
    assert_eq!(replayed(&client, target.port, &[]).await.failed, 1);
    assert_eq!((socks.seen().len(), target.conns()), (2, 2));
    up.set_config(UpstreamConfig::read("", "", &rules, true));
    assert_eq!(replayed(&client, target.port, &[]).await.sent, 1);
    let name = format!("name app.test:{}", target.port);
    assert_eq!(socks.seen().last(), Some(&name));
    assert!(probe.resolved().is_empty(), "never looked up here");
}

#[tokio::test]
async fn a_race_goes_through_the_proxy() {
    let target = origin(None).await;
    let (web, socks) = (
        http_proxy(Mode::Login).await,
        socks_proxy(Mode::Login).await,
    );
    let t = Target::new(Scheme::Http, "shop.test", target.port);
    // Absolute form, a tunnel for another `Host`, and SOCKS5.
    for (proxy, request) in [
        (format!("http://me@{}", web.addr), get_from(&t)),
        (format!("http://me@{}", web.addr), get("other.test")),
        (format!("socks5://me@{}", socks.addr), get("other.test")),
    ] {
        let up = setting(&proxy, "", &[]);
        let (client, probe) = client(&up, None, ConnectPolicy::Any);
        // The proxy knows the login, so the race may use the absolute form.
        send(&client, &t, &get_from(&t)).await.unwrap();
        let before = target.seen().len();
        let report = SendEngine::new(client)
            .execute(
                &SendPlan::parallel(3, RaceSync::LastByte),
                &t,
                &[Step::insertion(request.clone())],
                &SendParams::default(),
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        let runs = &report.iterations[0].runs;
        assert_eq!(runs.len(), 3);
        for run in runs {
            let x = run.exchange().unwrap();
            assert!(x.via.is_some());
            assert_eq!(x.request.as_bytes(), request.as_bytes());
        }
        let got = target.seen().split_off(before);
        assert_eq!(got.len(), 3);
        let host = String::from_utf8(request.as_bytes().to_vec()).unwrap();
        let host = host.lines().nth(1).unwrap();
        assert!(got.iter().all(|r| r.contains(host)), "{got:?}");
        assert!(got.iter().all(|r| !r.contains("Proxy-")), "{got:?}");
        assert!(probe.resolved().is_empty());
        assert!(probe.dialled().iter().all(|a| a.port() != target.port));
    }
}

/// Payloads `0..=last` at `target`, `concurrency` at once, two retries each.
async fn start_attack(
    client: Client,
    target: &Target,
    last: i64,
    concurrency: usize,
    baseline: bool,
) -> AttackHandle {
    start_recorded(client, None, target, (last, concurrency, baseline)).await
}

/// [`start_attack`] with its rows in `history`.
async fn start_recorded(
    client: Client,
    history: Option<HistoryStore>,
    target: &Target,
    (last, concurrency, baseline): (i64, usize, bool),
) -> AttackHandle {
    let message = HttpMessage::request(format!(
        "GET /?q=seed HTTP/1.1\r\nHost: {}\r\n\r\n",
        target.authority()
    ));
    let at = message
        .as_bytes()
        .windows(4)
        .position(|w| w == b"seed")
        .unwrap();
    let span = Span::new(at, at + 4);
    let point =
        InsertionPoint::new(&message, span, Context::ParamValue, "q", Encoding::UrlForm).unwrap();
    let points = InsertionPoints::new(&message, vec![point]).unwrap();
    let sets = vec![PayloadSet::Numbers(NumberRange::new(0, last)).into()];
    let mut config = AttackConfig::new(target.clone(), message, points, AttackType::Single, sets);
    config.options.concurrency = concurrency;
    config.options.baseline = baseline;
    config.options.retries = 2;
    config.options.retry_delay = Duration::ZERO;
    let started = Attack::start(config, client, history, Arc::new(AlwaysAllow)).await;
    let AttackStart::Running(run) = started.unwrap() else {
        panic!("needs no confirmation");
    };
    run
}

/// The results until the attack ends.
async fn rest(run: &mut AttackHandle) -> Vec<AttackResult> {
    let mut results = Vec::new();
    loop {
        match tokio::time::timeout(HANG, run.next_event()).await.unwrap() {
            Some(AttackEvent::Result(r)) => results.push(*r),
            Some(AttackEvent::Ended { .. }) | None => return results,
            Some(e @ AttackEvent::Paused { .. }) => panic!("{e:?}"),
            Some(_) => {}
        }
    }
}

/// Waits until the attack pauses itself; why. No result comes before it.
async fn paused(run: &mut AttackHandle) -> String {
    loop {
        match tokio::time::timeout(HANG, run.next_event()).await.unwrap() {
            Some(AttackEvent::Paused {
                reason: Some(why), ..
            }) => return why.to_string(),
            Some(AttackEvent::Started { .. } | AttackEvent::Progress(_)) => {}
            other => panic!("{other:?}"),
        }
    }
}

/// Gives every proxy of `up` the right password.
fn correct(up: &Upstream) {
    for (p, _) in up.passwords() {
        up.set_password(&p, Some(Secret::new(PASSWORD)));
    }
}

/// [`setting`] with a password the proxy does not take.
fn wrong_password(proxy: &str) -> Upstream {
    let up = setting(proxy, "", &[]);
    for (p, _) in up.passwords() {
        up.set_password(&p, Some(Secret::new("CANARY-wrong")));
    }
    up
}

#[tokio::test]
async fn ritual_goes_through_the_proxy() {
    let target = origin(None).await;
    let t = Target::new(Scheme::Http, "shop.test", target.port);
    let proxy = http_proxy(Mode::Login).await;
    let up = setting(&format!("http://me@{}", proxy.addr), "", &[]);
    let (good, probe) = client(&up, None, ConnectPolicy::Any);
    let results = rest(&mut start_attack(good, &t, 2, 1, false).await).await;
    assert_eq!(results.len(), 3);
    assert!(results.iter().all(|r| r.status == Some(200)), "{results:?}");
    assert_eq!((target.seen().len(), proxy.seen().len()), (3, 3));
    assert!(probe.resolved().is_empty());
}

/// Each refused login can lock the user's proxy account: the first one
/// pauses the attack, and no payload is lost.
#[tokio::test]
async fn a_refused_login_pauses_ritual_until_the_user_resumes() {
    let target = origin(None).await;
    let t = Target::new(Scheme::Http, "shop.test", target.port);
    for baseline in [false, true] {
        let proxy = http_proxy(Mode::Login).await;
        let before = target.seen().len();
        let up = wrong_password(&format!("http://me@{}", proxy.addr));
        let (client, probe) = client(&up, None, ConnectPolicy::Any);
        let mut run = start_attack(client, &t, 9, 1, baseline).await;
        let why = paused(&mut run).await;
        assert!(why.contains("refused the user name"), "{why}");
        assert!(!why.contains("CANARY"), "{why}");
        assert!(run.is_paused());
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(proxy.seen().len(), 1, "one wrong login");
        // Resumed without a correction: one more, and paused again.
        run.resume();
        loop {
            match tokio::time::timeout(WAIT, run.next_event()).await.unwrap() {
                Some(AttackEvent::Paused { .. }) => break,
                Some(AttackEvent::Resumed | AttackEvent::Progress(_)) => {}
                other => panic!("{other:?}"),
            }
        }
        assert_eq!((proxy.seen().len(), target.seen().len()), (2, before));
        correct(&up);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(proxy.seen().len(), 2, "the user resumes it, not HEXE");
        run.resume();
        let results = rest(&mut run).await;
        let all = 10 + usize::from(baseline);
        assert_eq!(results.len(), all);
        assert!(results.iter().all(|r| r.status == Some(200)), "{results:?}");
        assert_eq!(target.seen().len(), before + all);
        assert!(probe.dialled().iter().all(|a| *a == proxy.addr));
    }
}

/// The first worker tries the login, the others wait for its answer. The
/// same for SOCKS5.
#[tokio::test]
async fn a_refused_login_is_sent_once_by_all_workers() {
    let target = origin(None).await;
    let t = Target::new(Scheme::Http, "shop.test", target.port);
    let proxy = http_proxy(Mode::Login).await;
    let up = wrong_password(&format!("http://me@{}", proxy.addr));
    let (http, _) = client(&up, None, ConnectPolicy::Any);
    let mut run = start_attack(http, &t, 99, 4, false).await;
    paused(&mut run).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!((proxy.seen().len(), target.seen().len()), (1, 0));
    run.resume();
    tokio::time::timeout(HANG, async {
        while proxy.seen().len() < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("a resume allows one more");
    // And no third one after it.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(proxy.seen().len(), 2, "one more, not one per worker");
    run.cancel();
    let socks = socks_proxy(Mode::Login).await;
    let up = wrong_password(&format!("socks5://me@{}", socks.addr));
    let (socks, _) = client(&up, None, ConnectPolicy::Any);
    let mut run = start_attack(socks, &t, 2, 1, false).await;
    paused(&mut run).await;
    correct(&up);
    run.resume();
    assert_eq!(rest(&mut run).await.len(), 3);
}

/// Three payloads that match nothing.
const CHECK: &str = r#"
    [check]
    id = "marker"
    name = "Marker"
    kind = "single"
    severity = "low"
    payloads = ["one", "two", "three"]
    [check.detect]
    mode = "any"
      [[check.detect.of]]
      type = "signature"
      patterns = ["VULNMARK"]
    [check.run]
    calibrate = false
"#;

#[tokio::test]
async fn a_refused_login_holds_a_scan_until_it_is_corrected() {
    let target = origin(None).await;
    let t = Target::new(Scheme::Http, "shop.test", target.port);
    let check = Check::from_toml(CHECK.as_bytes(), &NoFileResolver).unwrap();
    let request = HttpMessage::request(format!(
        "GET /?q={{{{payload.transformed}}}} HTTP/1.1\r\nHost: {}\r\n\r\n",
        t.authority()
    ));
    let at = InsertionTarget::template(t.clone(), request);
    let cancel = CancellationToken::new();
    // Nobody to correct it: the run ends at the first refusal.
    let proxy = http_proxy(Mode::Login).await;
    let way = format!("http://me@{}", proxy.addr);
    let up = wrong_password(&way);
    let (alone, _) = client(&up, None, ConnectPolicy::Any);
    let runner = ScanRunner::new(SendEngine::new(alone));
    let end = runner.run(&check, &at, "scan-1", &cancel).await;
    let Err(ScanError::ProxyLogin(why)) = end else {
        panic!("{end:?}");
    };
    assert!(why.contains("refused the user name"), "{why}");
    assert_eq!((proxy.seen().len(), target.seen().len()), (1, 0));
    // With a user: it waits, sends nothing, and goes on with every payload.
    let (tx, mut rx) = mpsc::unbounded_channel();
    let runner = runner.with_login_pause(tx);
    let scan = {
        let (check, at, cancel) = (check.clone(), at.clone(), cancel.clone());
        tokio::spawn(async move { runner.run(&check, &at, "scan-2", &cancel).await })
    };
    let pause = tokio::time::timeout(WAIT, rx.recv()).await.unwrap();
    assert_eq!(pause, Some(LoginPause::Paused(why)));
    // The refusal is known: this run did not send the login again. Nor does
    // it after a change that has nothing to do with the login.
    let rules = ["other.test direct".to_owned()];
    up.set_config(UpstreamConfig::read(&way, "", &rules, true));
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!((proxy.seen().len(), target.seen().len()), (1, 0));
    assert!(rx.try_recv().is_err(), "still paused");
    // The Test button allows one more try, which is refused too.
    up.test(&way.parse().unwrap(), WAIT).await.unwrap();
    for paused in [false, true] {
        let pause = tokio::time::timeout(WAIT, rx.recv()).await.unwrap();
        assert_eq!(matches!(pause, Some(LoginPause::Paused(_))), paused);
    }
    // Without a password the login is not corrected yet.
    for (p, _) in up.passwords() {
        up.set_password(&p, None);
    }
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!((proxy.seen().len(), target.seen().len()), (2, 0));
    correct(&up);
    let pause = tokio::time::timeout(WAIT, rx.recv()).await.unwrap();
    assert_eq!(pause, Some(LoginPause::Resumed));
    let report = tokio::time::timeout(WAIT, scan).await.unwrap().unwrap();
    let sent = report.unwrap().requests_sent;
    let seen = target.seen();
    assert_eq!((seen.len(), proxy.seen().len()), (sent, sent + 2));
    for payload in ["one", "two", "three"] {
        assert!(seen.iter().any(|r| r.contains(payload)), "{seen:?}");
    }
}

/// A race opens its connections one by one: no copy repeats the login.
async fn memory() -> HistoryStore {
    HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap()
}

async fn rows(store: &HistoryStore) -> Vec<HistorySummary> {
    store.query(HistoryQuery::default()).await.unwrap()
}

/// Sends `request` once as an ffuf replay, with its row in `store`.
async fn replay_into(
    store: &HistoryStore,
    client: &Client,
    target: &Target,
    request: HttpMessage,
) -> ReplayReport {
    let plan = ReplayPlan {
        items: vec![ReplayItem {
            url: format!("http://{}/p", target.authority()),
            request,
            target: target.clone(),
            pin: Vec::new(),
        }],
        skipped: Vec::new(),
    };
    let options = ReplayOptions {
        interval: Duration::ZERO,
        timeout: WAIT,
    };
    let cancel = CancellationToken::new();
    replay(client, Some(store), plan, &AlwaysAllow, options, &cancel).await
}

/// Every tool's row of a request that got a 407 after it was written says
/// so, and names the proxy.
#[tokio::test]
async fn the_row_of_a_refused_request_says_so_in_every_tool() {
    let t = Target::new(Scheme::Http, "shop.test", 80);
    for tool in ["replay", "recast", "ritual", "scanner"] {
        let proxy = http_proxy(Mode::Login).await;
        let way = format!("http://me@{}", proxy.addr);
        let up = wrong_password(&way);
        // A replay sends to a name only the proxy resolves.
        up.set_config(UpstreamConfig::read(&way, "", &[], true));
        let (client, _) = client(&up, None, ConnectPolicy::Any);
        let store = memory().await;
        match tool {
            "replay" => {
                let sent = replay_into(&store, &client, &t, get_from(&t)).await;
                assert_eq!(sent.failed, 1);
            }
            "recast" => {
                let engine = RecastEngine::new(client.clone()).with_history(store.clone());
                let mut set = RecastSet::new();
                let tab = set.open_message(get_from(&t), t.clone());
                let cast = engine.send(&mut set, tab).unwrap();
                tokio::time::timeout(WAIT, cast.wait()).await.unwrap();
            }
            "ritual" => {
                let history = Some(store.clone());
                let mut run = start_recorded(client.clone(), history, &t, (2, 1, false)).await;
                paused(&mut run).await;
                run.cancel();
            }
            _ => {
                let check = Check::from_toml(CHECK.as_bytes(), &NoFileResolver).unwrap();
                let request = HttpMessage::request(
                    "GET /?q={{payload.transformed}} HTTP/1.1\r\nHost: shop.test\r\n\r\n",
                );
                let at = InsertionTarget::template(t.clone(), request);
                let runner = ScanRunner::new(SendEngine::new(client.clone()));
                let runner = runner.with_history(store.clone());
                let cancel = CancellationToken::new();
                let end = runner.run(&check, &at, "scan-1", &cancel).await;
                assert!(matches!(end, Err(ScanError::ProxyLogin(_))));
            }
        }
        let got = rows(&store).await;
        assert_eq!(got.len(), 1, "{tool}");
        assert_eq!(got[0].outcome, HistoryOutcome::Failed, "{tool}");
        assert!(got[0].wire.refused, "{tool}");
        let via = format!("http://{}", proxy.addr);
        assert_eq!(got[0].wire.via.as_deref(), Some(&*via), "{tool}");
        let refused = store.refused_rows(vec![got[0].id]).await.unwrap();
        assert!(refused.contains(&got[0].id), "{tool}");
        // The login is known to be wrong: the next one is not written.
        let again = replay_into(&store, &client, &t, get_from(&t)).await;
        assert_eq!((again.failed, proxy.seen().len()), (1, 1), "{tool}");
        let next = store.get(again.history_ids[0]).await.unwrap().unwrap();
        assert!(!next.summary.wire.refused, "{tool}: it was not sent");
        assert!(next.summary.wire.via.is_some(), "{tool}");
    }
}

/// Through a SOCKS5 tunnel a 407 is the target's own answer: the request
/// arrived, and is the certain cause of an echo. Without a tunnel it is a
/// doubt.
#[tokio::test]
async fn a_407_through_a_tunnel_is_the_targets_own() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            read_head(&mut tcp).await;
            let answer = b"HTTP/1.1 407 Mine\r\nContent-Length: 2\r\n\r\nno";
            let _ = tcp.write_all(answer).await;
        }
    });
    let t = Target::new(Scheme::Http, "shop.test", port);
    let (socks, web) = (socks_proxy(Mode::Open).await, http_proxy(Mode::Open).await);
    for (way, tunnel) in [
        (format!("socks5://{}", socks.addr), true),
        (format!("http://{}", web.addr), false),
    ] {
        // The user lets names go to the proxy unchecked.
        let up = Upstream::new(UpstreamConfig::read(&way, "", &[], true));
        let (client, _) = client(&up, None, ConnectPolicy::Any);
        let store = memory().await;
        let canaries = Arc::new(CanaryEngine::new());
        let canary = Canary::create("admin-id").unwrap();
        let token = canary.id.to_string();
        canaries.add_canary(canary);
        store.set_insert_observer(canaries.clone());
        let raw = format!("GET /{token} HTTP/1.1\r\nHost: {}\r\n\r\n", t.authority());
        let sent = replay_into(&store, &client, &t, HttpMessage::request(raw)).await;
        assert_eq!((sent.sent == 1, sent.failed == 1), (tunnel, !tunnel));
        let row = rows(&store).await.remove(0);
        assert_eq!(row.status, tunnel.then_some(407));
        assert_eq!(row.wire.refused, !tunnel);
        // Another page shows it later.
        let page = format!("HTTP/1.1 200 OK\r\n\r\n{token}");
        let echo = NewEntry::new(
            ToolSource::Proxy,
            t.clone(),
            get_from(&t),
            Some(HttpMessage::response(page)),
        );
        store.insert(vec![echo]).await.unwrap();
        let hits = canaries.tab_hits();
        let ids: Vec<HistoryId> = hits.iter().map(|h| HistoryId(h.txn.0)).collect();
        let snap = signals::build(Sources {
            canaries: canaries.tab_canaries(),
            canary_hits: hits,
            refused: store.refused_rows(ids).await.unwrap(),
            ..Sources::default()
        });
        let want = if tunnel {
            Cause::Request(0)
        } else {
            Cause::Unsure
        };
        assert_eq!(snap.hits[0].cause_of(0), want, "{way}");
        assert_eq!(snap.hits[0].candidates(0), [0], "{way}");
    }
}

#[tokio::test]
async fn a_refused_login_stops_a_race_at_the_first_connection() {
    let t = Target::new(Scheme::Http, "shop.test", 80);
    // Another `Host` than the target's needs `CONNECT`; the target's own
    // would go in absolute form, with the login in every copy.
    for request in [get("other.test"), get_from(&t)] {
        let proxy = http_proxy(Mode::Login).await;
        let up = wrong_password(&format!("http://me@{}", proxy.addr));
        let (client, _) = client(&up, None, ConnectPolicy::Any);
        let report = SendEngine::new(client)
            .execute(
                &SendPlan::parallel(3, RaceSync::LastByte).with_repeat(2),
                &t,
                &[Step::insertion(request)],
                &SendParams::default(),
                &CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!((report.iterations.len(), proxy.seen().len()), (1, 1));
    }
}

/// UPSTREAMR2-1: whoever sends it first, a refused login goes out once for
/// the whole engine; the browser gets HEXE's own page.
#[tokio::test]
async fn a_refused_login_is_sent_once_by_the_whole_engine() {
    let (pki, target) = (pki(), origin(None).await);
    let proxy = http_proxy(Mode::Login).await;
    let way = format!("http://me@{}", proxy.addr);
    let up = wrong_password(&way);
    let (listener, _rx) = hexe(&up, &pki).await;
    let shop = format!("shop.test:{}", target.port);
    // A page with twenty resources, all at once.
    let page = || async {
        let mut set = tokio::task::JoinSet::new();
        for _ in 0..20 {
            let (addr, shop) = (listener.local_addr(), shop.clone());
            set.spawn(async move { asked(addr, &shop).await });
        }
        set.join_all().await
    };
    for head in page().await {
        assert!(head.starts_with("HTTP/1.1 502"), "{head}");
        assert!(head.contains("X-Hexe-Error: upstream-proxy"), "{head}");
        assert!(!head.contains("CANARY") && !head.contains("Proxy-A"));
    }
    assert_eq!(proxy.seen().len(), 1);
    // The other tools share the memory.
    let (client, probe) = client(&up, None, ConnectPolicy::Any);
    // Not a loopback address: those go direct.
    let replay = replayed(&client, target.port, &["192.0.2.1"]).await;
    assert_eq!((replay.sent, replay.failed), (0, 1));
    let t = Target::new(Scheme::Http, "shop.test", target.port);
    let e = why(send(&client, &t, &get_from(&t)).await);
    assert_eq!(e, ProxyFailure::LoginRefused);
    assert!(probe.dialled().is_empty(), "the proxy is not even asked");
    assert_eq!(proxy.seen().len(), 1);
    // Test allows one more try, for all of them together.
    up.test(&way.parse().unwrap(), WAIT).await.unwrap();
    page().await;
    assert_eq!((proxy.seen().len(), target.seen().len()), (2, 0));
    correct(&up);
    for head in page().await {
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    }
    assert_eq!(target.seen().len(), 20);
}

/// A kept connection in absolute form repeats the login with each request:
/// it stops too once the login is refused elsewhere.
#[tokio::test]
async fn a_kept_connection_does_not_repeat_a_refused_login() {
    let target = origin(None).await;
    let proxy = http_proxy(Mode::Login).await;
    let up = setting(&format!("http://me@{}", proxy.addr), "", &[]);
    let (client, _) = client(&up, None, ConnectPolicy::Any);
    let t = Target::new(Scheme::Http, "shop.test", target.port);
    let request = get_from(&t);
    let opts = SendOptions::default();
    let mut kept = client.connect_for(&t, &request, false).await.unwrap();
    kept.send(&request, &opts).await.unwrap();
    assert!(kept.is_reusable());
    // The account's password ends at the proxy.
    proxy.expired.store(true, Ordering::SeqCst);
    let e = why(send(&client, &t, &request).await);
    assert_eq!((e, proxy.seen().len()), (ProxyFailure::LoginRefused, 2));
    assert!(!kept.is_reusable());
    let e = why(kept.send(&request, &opts).await);
    assert_eq!((e, proxy.seen().len()), (ProxyFailure::LoginRefused, 2));
}

/// The head of the answer to a request for `host` through the listener.
async fn asked(listener: SocketAddr, host: &str) -> String {
    let mut c = TcpStream::connect(listener).await.unwrap();
    let raw = format!("GET http://{host}/p HTTP/1.1\r\nHost: {host}\r\n\r\n");
    c.write_all(raw.as_bytes()).await.unwrap();
    let head = tokio::time::timeout(WAIT, read_head(&mut c)).await;
    head.unwrap().unwrap()
}

#[tokio::test]
async fn the_managed_browser_goes_through_the_proxy_and_keeps_its_checks() {
    let (pki, target) = (pki(), origin(None).await);
    let proxy = http_proxy(Mode::Open).await;
    let way = format!("http://{}", proxy.addr);
    let up = setting(&way, &way, &[]);
    let (tx, _rx) = mpsc::unbounded_channel();
    let scope = Scope::new().include(ScopeRule::host("shop.test").unwrap());
    let listener = ManagedListener::start(
        pki.ca.clone(),
        SharedScope::new(scope),
        Arc::new(PassThrough),
        tx,
        ListenerOptions {
            listen: "127.0.0.1:0".parse().unwrap(),
            block_out_of_scope: true,
            landing: LandingInfo {
                project: "test".into(),
                ca_name: "test".into(),
                ca_pem: String::new(),
            },
            client: ClientConfig {
                connect_timeout: Duration::from_secs(2),
                upstream: up.clone(),
                ..ClientConfig::default()
            },
            first_exchange_id: FIRST_EXCHANGE_ID,
            own_listeners: OwnListeners::default(),
            pages: Default::default(),
            rewriter: Default::default(),
        },
    )
    .await
    .unwrap();
    let addr = listener.local_addr().unwrap();
    let port = target.port;
    // The proxy would resolve the name: refused until the user accepts it.
    let shop = format!("shop.test:{port}");
    let refused = asked(addr, &shop).await;
    assert!(!refused.starts_with("HTTP/1.1 200"), "{refused}");
    assert!(proxy.seen().is_empty() && target.conns() == 0);
    up.set_config(UpstreamConfig::read(&way, &way, &[], true));
    let head = asked(addr, &shop).await;
    assert!(head.starts_with("HTTP/1.1 200"), "{head}");
    assert_eq!((proxy.seen().len(), target.seen().len()), (1, 1));
    // Scope and addresses are judged as before, whatever is accepted.
    for host in ["other.test", "169.254.169.254"] {
        let head = asked(addr, host).await;
        assert!(!head.starts_with("HTTP/1.1 200"), "{host}: {head}");
    }
    assert_eq!(proxy.seen().len(), 1);
    // Its own address is no proxy while it is open.
    let own: ProxyAddr = format!("http://{addr}").parse().unwrap();
    let e = up.test(&own, WAIT).await.unwrap_err();
    assert!(e.to_string().contains("HEXE's own listener"), "{e}");
    listener.shutdown().await;
    let e = up.test(&own, WAIT).await.unwrap_err();
    assert!(e.to_string().contains("could not connect"), "{e}");
}

/// Keeps every field of every span and event.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<String>>);

impl tracing::field::Visit for Log {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        use std::fmt::Write as _;
        let _ = writeln!(self.0.lock().unwrap(), "{field}={value:?}");
    }
}

impl tracing::Subscriber for Log {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        span.record(&mut self.clone());
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, values: &tracing::span::Record<'_>) {
        values.record(&mut self.clone());
    }
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        event.record(&mut self.clone());
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

/// Everything that is logged while logins are sent, wrong and right.
#[tokio::test(flavor = "current_thread")]
async fn no_password_reaches_the_log() {
    // A second dispatcher keeps callsite interest from being cached as
    // "never" by a test thread with no subscriber.
    static PIN: std::sync::OnceLock<tracing::Dispatch> = std::sync::OnceLock::new();
    PIN.get_or_init(|| tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default()));
    let sink = Log::default();
    let _on = tracing::subscriber::set_default(sink.clone());
    tracing::info!("log is on");
    let target = origin(None).await;
    let (h, s) = (
        http_proxy(Mode::Login).await,
        socks_proxy(Mode::Login).await,
    );
    for proxy in [
        format!("http://me@{}", h.addr),
        format!("socks5://me@{}", s.addr),
        format!("socks5://you@{}", s.addr),
    ] {
        let up = setting(&proxy, &proxy, &[]);
        let (client, _) = client(&up, None, ConnectPolicy::Any);
        for scheme in [Scheme::Http, Scheme::Https] {
            let t = Target::new(scheme, "shop.test", target.port);
            let _ = send(&client, &t, &get_from(&t)).await;
        }
    }
    let log = sink.0.lock().unwrap().clone();
    let encoded = base64::engine::general_purpose::STANDARD.encode(format!("me:{PASSWORD}"));
    assert!(log.contains("log is on"));
    assert!(!log.contains("CANARY") && !log.contains(&encoded));
}
