//! Integration tests for the intercept queue (B3) on top of the real proxy,
//! against an in-process echo origin on an ephemeral loopback port.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test helpers fail loudly

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use hexe_core::cert::CertAuthority;
use hexe_core::http::HttpMessage;
use hexe_core::intercept::{
    Field, InterceptAction, InterceptConfig, InterceptController, InterceptHandle, InterceptId,
    InterceptKind, InterceptRule, InterceptRules, InterceptSummary, MatchOp, PassRule,
};
use hexe_core::net::h1::{self, BodyReader};
use hexe_core::net::io::{BoxIo, BufConn};
use hexe_core::net::tls::{self as ntls, UpstreamTls, ALPN_H2, ALPN_HTTP11};
use hexe_core::proxy::{ExchangeOutcome, PassThrough, ProxyConfig, ProxyHandle, ProxyServer};
use hexe_core::EngineEvent;
use rustls::pki_types::ServerName;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_rustls::{TlsAcceptor, TlsConnector};

const WAIT: Duration = Duration::from_secs(10);

// ---- origin ----------------------------------------------------------------

/// An HTTP/1.1 origin (plain or TLS) that records every request byte for
/// byte and answers `200` with the raw request as the body.
struct Origin {
    addr: SocketAddr,
    seen: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl Origin {
    fn seen(&self) -> Vec<Vec<u8>> {
        self.seen.lock().unwrap().clone()
    }
}

async fn spawn_origin(tls: Option<Arc<rustls::ServerConfig>>) -> Origin {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let seen2 = seen.clone();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let (seen, tls) = (seen2.clone(), tls.clone());
            tokio::spawn(async move {
                let io: BoxIo = match tls {
                    None => Box::new(tcp),
                    Some(cfg) => match TlsAcceptor::from(cfg).accept(tcp).await {
                        Ok(s) => Box::new(s),
                        Err(_) => return,
                    },
                };
                serve_echo(io, seen).await;
            });
        }
    });
    Origin { addr, seen }
}

async fn serve_echo(io: BoxIo, seen: Arc<Mutex<Vec<Vec<u8>>>>) {
    let mut conn = BufConn::new(io, None);
    loop {
        let Ok(head) = h1::read_head(&mut conn, 1 << 20, true).await else {
            return;
        };
        let msg = HttpMessage::request(head.clone());
        let mut reader = BodyReader::new(h1::request_framing(&msg).unwrap(), 1 << 20);
        let Ok(body) = h1::read_body_limited(&mut conn, &mut reader, usize::MAX).await else {
            return;
        };
        let mut raw = head.to_vec();
        raw.extend_from_slice(&body.raw);
        seen.lock().unwrap().push(raw.clone());
        let mut resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: text/plain\r\n\r\n",
            raw.len()
        )
        .into_bytes();
        resp.extend_from_slice(&raw);
        if conn.write_all(&resp).await.is_err() {
            return;
        }
    }
}

// ---- proxy + client helpers --------------------------------------------------

struct Pki {
    _dirs: (tempfile::TempDir, tempfile::TempDir),
    hexe: Arc<CertAuthority>,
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

struct Rig {
    _pki: Pki,
    origin: Origin,
    proxy: ProxyHandle,
    handle: InterceptHandle,
    rx: mpsc::UnboundedReceiver<EngineEvent>,
}

impl Rig {
    fn addr(&self) -> SocketAddr {
        self.proxy.local_addr()
    }

    fn port(&self) -> u16 {
        self.origin.addr.port()
    }

    /// Waits for the next `InterceptQueued` event.
    async fn queued(&mut self) -> InterceptSummary {
        loop {
            match tokio::time::timeout(WAIT, self.rx.recv())
                .await
                .expect("timed out waiting for InterceptQueued")
                .unwrap()
            {
                EngineEvent::InterceptQueued { id, kind, summary } => {
                    assert_eq!((id, kind), (summary.id, summary.kind));
                    return *summary;
                }
                _ => continue,
            }
        }
    }

    /// Waits for the next `InterceptResolved` event.
    async fn resolved(&mut self) -> (InterceptId, InterceptAction) {
        loop {
            match tokio::time::timeout(WAIT, self.rx.recv())
                .await
                .expect("timed out waiting for InterceptResolved")
                .unwrap()
            {
                EngineEvent::InterceptResolved { id, action } => return (id, action),
                _ => continue,
            }
        }
    }

    /// Waits for the next `ProxyExchange` event's outcome.
    async fn outcome(&mut self) -> ExchangeOutcome {
        loop {
            match tokio::time::timeout(WAIT, self.rx.recv())
                .await
                .unwrap()
                .unwrap()
            {
                EngineEvent::ProxyExchange(x) => return x.outcome,
                _ => continue,
            }
        }
    }
}

async fn rig(config: InterceptConfig, tls_origin: bool) -> Rig {
    let pki = pki();
    let origin_cfg = tls_origin.then(|| {
        let leaf = pki.origin.leaf_for("localhost").unwrap();
        Arc::new(ntls::server_config(&leaf, &[ALPN_HTTP11]).unwrap())
    });
    let origin = spawn_origin(origin_cfg).await;
    let mut proxy_config = ProxyConfig {
        listen: "127.0.0.1:0".parse().unwrap(),
        shutdown_grace: Duration::from_secs(5),
        ..ProxyConfig::default()
    };
    proxy_config.client.tls = UpstreamTls::Verify {
        extra_roots: vec![pki.origin.cert_der().clone()],
    };
    let (tx, rx) = mpsc::unbounded_channel();
    let controller = InterceptController::new(config, Arc::new(PassThrough), tx.clone()).unwrap();
    let handle = controller.handle();
    let proxy = ProxyServer::start(proxy_config, pki.hexe.clone(), Arc::new(controller), tx)
        .await
        .unwrap();
    Rig {
        _pki: pki,
        origin,
        proxy,
        handle,
        rx,
    }
}

fn on() -> InterceptConfig {
    InterceptConfig {
        enabled: true,
        ..InterceptConfig::default()
    }
}

async fn connect(addr: SocketAddr) -> BufConn<BoxIo> {
    let tcp = TcpStream::connect(addr).await.unwrap();
    BufConn::new(Box::new(tcp), Some(WAIT))
}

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

/// Sends one request on a fresh connection.
async fn send(addr: SocketAddr, raw: &str) -> BufConn<BoxIo> {
    let mut c = connect(addr).await;
    c.write_all(raw.as_bytes()).await.unwrap();
    c
}

/// True if the proxy closes `c` without sending anything.
async fn closed_silently(c: &mut BufConn<BoxIo>) -> bool {
    matches!(
        tokio::time::timeout(WAIT, c.fill()).await,
        Ok(Ok(0)) | Ok(Err(_))
    ) && c.buffer().is_empty()
}

fn get(port: u16, path: &str) -> String {
    format!("GET http://127.0.0.1:{port}{path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n")
}

fn origin_get(port: u16, path: &str) -> Vec<u8> {
    format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").into_bytes()
}

// ---- forward / edit / drop ---------------------------------------------------

#[tokio::test]
async fn forward_unmodified_is_byte_exact() {
    let mut r = rig(on(), false).await;
    let p = r.port();
    let raw = format!(
        "POST http://127.0.0.1:{p}/form?q=1 HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\nX-Odd:  spaced \r\n\
         Content-Length: 5\r\n\r\nhello"
    );
    let mut c = send(r.addr(), &raw).await;
    let item = r.queued().await;
    assert_eq!(item.kind, InterceptKind::Request);
    assert_eq!(item.method, "POST");
    assert_eq!(item.url, format!("http://127.0.0.1:{p}/form?q=1"));
    let expected = format!(
        "POST /form?q=1 HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\nX-Odd:  spaced \r\n\
         Content-Length: 5\r\n\r\nhello"
    );
    assert_eq!(
        r.handle.get(item.id).unwrap().as_bytes(),
        expected.as_bytes()
    );
    assert!(r.origin.seen().is_empty(), "origin saw a parked request");

    r.handle.forward(item.id, None).unwrap();
    let resp = read_response(&mut c, b"POST").await;
    assert_eq!(resp.body(), expected.as_bytes());
    assert_eq!(r.origin.seen(), vec![expected.into_bytes()]);
    assert_eq!(r.resolved().await, (item.id, InterceptAction::Forwarded));
    assert!(r.handle.pending().is_empty());
    r.proxy.shutdown().await;
}

#[tokio::test]
async fn forward_edited_sends_the_edit_byte_exactly() {
    let mut r = rig(on(), false).await;
    let p = r.port();
    let mut c = send(r.addr(), &get(p, "/orig")).await;
    let item = r.queued().await;
    // Odd spacing and header case survive untouched.
    let edited = format!(
        "PUT /edited?x=%41 HTTP/1.1\r\nhost: 127.0.0.1:{p}\r\nX-Added:\tyes\r\n\
         Content-Length: 4\r\n\r\nbody"
    );
    r.handle
        .forward(
            item.id,
            Some(HttpMessage::request(edited.clone().into_bytes())),
        )
        .unwrap();
    let resp = read_response(&mut c, b"PUT").await;
    assert_eq!(resp.body(), edited.as_bytes());
    assert_eq!(r.origin.seen(), vec![edited.into_bytes()]);
    assert_eq!(
        r.resolved().await,
        (item.id, InterceptAction::ForwardedEdited)
    );
    r.proxy.shutdown().await;
}

/// User request 2026-12-15: an edited held request goes out with its
/// `Content-Length` updated, and the origin reads the whole body; the
/// connection stays usable after.
#[tokio::test]
async fn edited_request_gets_its_content_length_updated_on_forward() {
    let mut r = rig(on(), false).await;
    let p = r.port();
    for (body, typed) in [
        ("a much longer body than before", "5"),
        ("ab", "5"),
        ("", "5"),
    ] {
        let raw = format!(
            "POST http://127.0.0.1:{p}/f HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\n\
             Content-Length: 5\r\n\r\nhello"
        );
        let mut c = send(r.addr(), &raw).await;
        let item = r.queued().await;
        let edited = format!(
            "POST /f HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\nContent-Length: {typed}\r\n\r\n{body}"
        );
        let update = r
            .handle
            .forward_reporting(item.id, Some(HttpMessage::request(edited.into_bytes())))
            .unwrap()
            .expect("the length was updated");
        assert_eq!(update.to, body.len());
        let sent = format!(
            "POST /f HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        assert_eq!(read_response(&mut c, b"POST").await.body(), sent.as_bytes());
        assert_eq!(r.origin.seen().last(), Some(&sent.into_bytes()));
        // Framing is consistent, so the client connection carries on.
        c.write_all(get(p, "/again").as_bytes()).await.unwrap();
        let again = r.queued().await;
        r.handle.forward(again.id, None).unwrap();
        assert_eq!(
            read_response(&mut c, b"GET").await.body(),
            origin_get(p, "/again")
        );
    }
    r.proxy.shutdown().await;
}

/// An "edit" that equals the parked bytes is forwarded unmodified, and the
/// switch off sends an edit exactly as typed.
#[tokio::test]
async fn unedited_forwards_stay_byte_identical_and_the_switch_turns_it_off() {
    let mut r = rig(on(), false).await;
    let p = r.port();
    let raw = format!(
        "POST http://127.0.0.1:{p}/f HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\nContent-Length: 5\r\n\r\nhello"
    );
    let mut c = send(r.addr(), &raw).await;
    let item = r.queued().await;
    let parked = r.handle.get(item.id).unwrap();
    assert_eq!(
        r.handle.forward_reporting(item.id, Some(parked.clone())),
        Ok(None)
    );
    assert_eq!(
        read_response(&mut c, b"POST").await.body(),
        parked.as_bytes()
    );
    assert_eq!(r.resolved().await, (item.id, InterceptAction::Forwarded));

    assert!(r.handle.updates_content_length());
    r.handle.set_update_content_length(false);
    let mut c = send(r.addr(), &raw).await;
    let item = r.queued().await;
    // Switched off, a stale length is sent as typed: the origin reads the
    // two declared bytes and no more.
    let typed = format!("POST /f HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\nContent-Length: 2\r\n\r\nok!!");
    assert_eq!(
        r.handle.forward_reporting(
            item.id,
            Some(HttpMessage::request(typed.clone().into_bytes()))
        ),
        Ok(None)
    );
    let _ = read_until_closed(&mut c, Duration::from_secs(5)).await;
    let first = format!("POST /f HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\nContent-Length: 2\r\n\r\nok");
    assert_eq!(r.origin.seen().last(), Some(&first.into_bytes()));
    r.proxy.shutdown().await;
}

/// A held response edited longer reaches the client with its length right.
#[tokio::test]
async fn edited_response_gets_its_content_length_updated_on_forward() {
    let mut r = rig(
        InterceptConfig {
            responses: true,
            ..on()
        },
        false,
    )
    .await;
    let mut c = send(r.addr(), &get(r.port(), "/page")).await;
    let req = r.queued().await;
    r.handle.forward(req.id, None).unwrap();
    let resp = r.queued().await;
    let edited = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nedited body";
    let update = r
        .handle
        .forward_reporting(resp.id, Some(HttpMessage::response(edited.to_vec())))
        .unwrap();
    assert_eq!(
        update.map(|u| u.note()),
        Some("Content-Length 2 → 11".to_owned())
    );
    let got = read_response(&mut c, b"GET").await;
    assert_eq!(
        got.as_bytes(),
        b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\nedited body"
    );
    r.proxy.shutdown().await;
}

#[tokio::test]
async fn drop_never_reaches_the_origin() {
    let mut r = rig(on(), false).await;
    let mut c = send(r.addr(), &get(r.port(), "/secret")).await;
    let item = r.queued().await;
    r.handle.drop(item.id).unwrap();
    assert!(closed_silently(&mut c).await);
    assert_eq!(r.resolved().await, (item.id, InterceptAction::Dropped));
    assert_eq!(r.outcome().await, ExchangeOutcome::RequestDropped);
    assert!(r.origin.seen().is_empty());
    r.proxy.shutdown().await;
}

#[tokio::test]
async fn edited_response_reaches_the_client() {
    let mut r = rig(
        InterceptConfig {
            responses: true,
            ..on()
        },
        false,
    )
    .await;
    let p = r.port();
    let mut c = send(r.addr(), &get(p, "/page")).await;
    let req = r.queued().await;
    r.handle.forward(req.id, None).unwrap();
    let resp = r.queued().await;
    assert_eq!(resp.kind, InterceptKind::Response);
    assert_eq!(resp.status, Some(200));
    assert_eq!(resp.exchange_id, req.exchange_id);
    let original = r.handle.get(resp.id).unwrap();
    assert!(original.body().ends_with(&origin_get(p, "/page")));
    let edited = b"HTTP/1.1 418 I'm a teapot\r\nX-Edited: 1\r\nContent-Length: 6\r\n\r\nedited";
    r.handle
        .forward(resp.id, Some(HttpMessage::response(edited.to_vec())))
        .unwrap();
    let got = read_response(&mut c, b"GET").await;
    assert_eq!(got.as_bytes(), edited);

    // Requests that were not intercepted (static assets) do not get their
    // response intercepted either.
    c.write_all(get(p, "/logo.png").as_bytes()).await.unwrap();
    let got = read_response(&mut c, b"GET").await;
    assert_eq!(got.status_code(), Some(200));
    assert!(r.handle.pending().is_empty());
    r.proxy.shutdown().await;
}

#[tokio::test]
async fn dropped_response_closes_the_client() {
    let mut r = rig(
        InterceptConfig {
            responses: true,
            ..on()
        },
        false,
    )
    .await;
    let mut c = send(r.addr(), &get(r.port(), "/x")).await;
    let req = r.queued().await;
    r.handle.forward(req.id, None).unwrap();
    let resp = r.queued().await;
    r.handle.drop(resp.id).unwrap();
    assert!(closed_silently(&mut c).await);
    assert_eq!(r.origin.seen().len(), 1);
    r.proxy.shutdown().await;
}

// ---- bulk release ------------------------------------------------------------------

#[tokio::test]
async fn forward_all_releases_every_parked_item_and_turns_intercept_off() {
    let mut r = rig(on(), false).await;
    let p = r.port();
    let mut clients = Vec::new();
    for i in 0..5 {
        clients.push(send(r.addr(), &get(p, &format!("/n{i}"))).await);
        r.queued().await;
    }
    assert_eq!(r.handle.pending().len(), 5);
    assert_eq!(r.handle.forward_all(), 5);
    assert!(!r.handle.is_enabled());
    for (i, c) in clients.iter_mut().enumerate() {
        let resp = read_response(c, b"GET").await;
        assert_eq!(resp.body(), origin_get(p, &format!("/n{i}")));
    }
    assert!(r.handle.pending().is_empty());
    // Off now: the next request goes straight through.
    let mut c = send(r.addr(), &get(p, "/after")).await;
    assert_eq!(read_response(&mut c, b"GET").await.status_code(), Some(200));
    r.proxy.shutdown().await;
}

#[tokio::test]
async fn toggling_off_releases_pending_items() {
    let mut r = rig(on(), false).await;
    let p = r.port();
    let mut a = send(r.addr(), &get(p, "/a")).await;
    let ia = r.queued().await;
    let mut b = send(r.addr(), &get(p, "/b")).await;
    let ib = r.queued().await;
    assert!(ia.id < ib.id);
    let order: Vec<_> = r.handle.pending().iter().map(|s| s.id).collect();
    assert_eq!(order, vec![ia.id, ib.id]);
    r.handle.set_enabled(false);
    assert_eq!(
        read_response(&mut a, b"GET").await.body(),
        origin_get(p, "/a")
    );
    assert_eq!(
        read_response(&mut b, b"GET").await.body(),
        origin_get(p, "/b")
    );
    let mut events = Vec::new();
    while let Ok(e) = r.rx.try_recv() {
        events.push(e);
    }
    assert!(events.contains(&EngineEvent::InterceptToggled { enabled: false }));
    for id in [ia.id, ib.id] {
        assert!(events.contains(&EngineEvent::InterceptResolved {
            id,
            action: InterceptAction::Forwarded
        }));
    }
    r.proxy.shutdown().await;
}

// ---- rules -------------------------------------------------------------------------------

#[tokio::test]
async fn static_assets_are_not_intercepted_by_default() {
    let r = rig(on(), false).await;
    let p = r.port();
    for path in ["/app.js", "/s/site.css?v=2", "/font.woff2"] {
        let mut c = send(r.addr(), &get(p, path)).await;
        let resp = read_response(&mut c, b"GET").await;
        assert_eq!(resp.body(), origin_get(p, path), "{path}");
    }
    assert!(r.handle.pending().is_empty());
    r.proxy.shutdown().await;
}

#[tokio::test]
async fn method_and_url_regex_rules() {
    let mut r = rig(on(), false).await;
    let p = r.port();
    r.handle
        .set_rules(InterceptRules {
            request: vec![InterceptRule::field(Field::Method, MatchOp::Equals, "post")],
            response: vec![],
        })
        .unwrap();
    let mut c = send(r.addr(), &get(p, "/g")).await;
    assert_eq!(read_response(&mut c, b"GET").await.status_code(), Some(200));
    let post = format!("POST http://127.0.0.1:{p}/p HTTP/1.1\r\nContent-Length: 0\r\n\r\n");
    let _pc = send(r.addr(), &post).await;
    let item = r.queued().await;
    assert_eq!(item.method, "POST");
    r.handle.forward(item.id, None).unwrap();

    r.handle
        .set_rules(InterceptRules {
            request: vec![InterceptRule::field(
                Field::Url,
                MatchOp::Regex,
                r"^http://127\.0\.0\.1:\d+/api/.*[?&]id=\d+",
            )],
            response: vec![],
        })
        .unwrap();
    let mut c = send(r.addr(), &get(p, "/api/user")).await;
    assert_eq!(read_response(&mut c, b"GET").await.status_code(), Some(200));
    let _hit = send(r.addr(), &get(p, "/api/user?x=1&id=42")).await;
    let item = r.queued().await;
    assert!(item.url.ends_with("/api/user?x=1&id=42"));
    r.proxy.shutdown().await;
}

// ---- nothing hangs forever --------------------------------------------------------------

#[tokio::test]
async fn client_disconnect_removes_the_item() {
    let mut r = rig(on(), false).await;
    let c = send(r.addr(), &get(r.port(), "/gone")).await;
    let item = r.queued().await;
    drop(c);
    assert_eq!(r.resolved().await, (item.id, InterceptAction::ClientGone));
    assert!(r.handle.pending().is_empty());
    assert!(r.handle.get(item.id).is_none());
    assert!(r.handle.forward(item.id, None).is_err());
    assert!(r.origin.seen().is_empty());
    r.proxy.shutdown().await;
}

/// CQ-5: a request held until its client gave up left no trace at all. It
/// is now reported as a failed exchange (`client-gone`), which history
/// records as a row; a shutdown with parked items reports nothing.
#[tokio::test]
async fn a_held_request_whose_client_left_is_still_recorded() {
    use hexe_core::history::{HistoryOutcome, NewEntry};
    use hexe_core::proxy::ProxyErrorKind;

    let mut r = rig(on(), false).await;
    let c = send(r.addr(), &get(r.port(), "/left")).await;
    let item = r.queued().await;
    drop(c);
    let error = loop {
        match tokio::time::timeout(WAIT, r.rx.recv())
            .await
            .expect("timed out waiting for the error")
            .unwrap()
        {
            EngineEvent::ProxyError(e) => break *e,
            _ => continue,
        }
    };
    assert_eq!(error.kind, ProxyErrorKind::ClientGone);
    assert_eq!(error.id, Some(item.exchange_id));
    assert!(error.message.ends_with("before the request was sent"));
    let entry = NewEntry::from_proxy_error(error, std::time::SystemTime::now()).unwrap();
    assert_eq!(entry.outcome, HistoryOutcome::Failed);
    assert!(entry.request.as_bytes().starts_with(b"GET "));
    assert!(entry.error.unwrap().starts_with("client-gone: "));
    assert!(r.origin.seen().is_empty(), "nothing was sent");

    // Shutdown is not the client leaving.
    let mut parked = send(r.addr(), &get(r.port(), "/parked")).await;
    r.queued().await;
    r.proxy.shutdown().await;
    assert!(closed_silently(&mut parked).await);
    while let Ok(e) = r.rx.try_recv() {
        assert!(!matches!(e, EngineEvent::ProxyError(_)), "{e:?}");
    }
}

#[tokio::test]
async fn half_closed_client_is_still_served_when_not_intercepted() {
    let r = rig(InterceptConfig::default(), false).await;
    let p = r.port();
    let mut c = send(r.addr(), &get(p, "/half")).await;
    c.shutdown().await;
    assert_eq!(
        read_response(&mut c, b"GET").await.body(),
        origin_get(p, "/half")
    );
    r.proxy.shutdown().await;
}

#[tokio::test]
async fn pipelined_bytes_while_parked_are_not_lost() {
    let mut r = rig(on(), false).await;
    let p = r.port();
    let mut c = send(r.addr(), &get(p, "/first")).await;
    let first = r.queued().await;
    // The proxy watches for disconnects while parked; a second request sent
    // meanwhile must stay buffered and be served next.
    c.write_all(get(p, "/second").as_bytes()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    r.handle.forward(first.id, None).unwrap();
    assert_eq!(
        read_response(&mut c, b"GET").await.body(),
        origin_get(p, "/first")
    );
    let second = r.queued().await;
    r.handle.forward(second.id, None).unwrap();
    assert_eq!(
        read_response(&mut c, b"GET").await.body(),
        origin_get(p, "/second")
    );
    r.proxy.shutdown().await;
}

#[tokio::test]
async fn timeout_auto_forwards() {
    let mut r = rig(
        InterceptConfig {
            timeout: Some(Duration::from_millis(200)),
            ..on()
        },
        false,
    )
    .await;
    let p = r.port();
    let mut c = send(r.addr(), &get(p, "/slow")).await;
    let item = r.queued().await;
    let resp = read_response(&mut c, b"GET").await;
    assert_eq!(resp.body(), origin_get(p, "/slow"));
    assert_eq!(r.resolved().await, (item.id, InterceptAction::TimedOut));
    assert!(r.handle.pending().is_empty());
    r.proxy.shutdown().await;
}

#[tokio::test]
async fn shutdown_releases_everything() {
    let mut r = rig(on(), false).await;
    let p = r.port();
    let mut clients = Vec::new();
    for i in 0..3 {
        clients.push(send(r.addr(), &get(p, &format!("/s{i}"))).await);
        r.queued().await;
    }
    // Well inside the 5 s grace: parked hooks give up at once on shutdown.
    tokio::time::timeout(Duration::from_secs(2), r.proxy.shutdown())
        .await
        .expect("shutdown waited for parked items");
    assert!(r.handle.pending().is_empty());
    let mut gone = 0;
    while let Ok(e) = r.rx.try_recv() {
        if let EngineEvent::InterceptResolved { action, .. } = e {
            assert_eq!(action, InterceptAction::ClientGone);
            gone += 1;
        }
    }
    assert_eq!(gone, 3);
    for c in &mut clients {
        assert!(closed_silently(c).await);
    }
    assert!(r.origin.seen().is_empty());
}

// ---- concurrency -------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fifty_parked_requests_forwarded_in_random_order() {
    const N: usize = 50;
    let mut r = rig(on(), false).await;
    let p = r.port();
    let addr = r.addr();
    let mut tasks = Vec::new();
    for i in 0..N {
        tasks.push(tokio::spawn(async move {
            let mut c = send(addr, &get(p, &format!("/c{i}"))).await;
            read_response(&mut c, b"GET").await
        }));
    }
    let mut items = Vec::new();
    for _ in 0..N {
        items.push(r.queued().await);
    }
    // Ids are unique, increasing, and the queue lists them in that order.
    let ids: Vec<_> = items.iter().map(|s| s.id).collect();
    assert!(ids.windows(2).all(|w| w[0] < w[1]));
    let pending: Vec<_> = r.handle.pending().iter().map(|s| s.id).collect();
    assert_eq!(pending, ids);
    // Deterministic shuffle (xorshift), so failures reproduce.
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    for i in (1..items.len()).rev() {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let j = usize::try_from(seed % (i as u64 + 1)).unwrap();
        items.swap(i, j);
    }
    for item in &items {
        // Every other one edited: the edit must reach only its own client.
        let edited = (item.id.0 % 2 == 0).then(|| {
            let path = item.url.rsplit('/').next().unwrap();
            HttpMessage::request(
                format!("GET /{path}?edited HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\n\r\n").into_bytes(),
            )
        });
        r.handle.forward(item.id, edited).unwrap();
    }
    let by_id: std::collections::HashMap<_, _> = items
        .iter()
        .map(|s| (s.url.rsplit('/').next().unwrap().to_owned(), s.id))
        .collect();
    for (i, t) in tasks.into_iter().enumerate() {
        let resp = tokio::time::timeout(WAIT, t).await.unwrap().unwrap();
        let path = format!("c{i}");
        let id = by_id[&path];
        let want = if id.0 % 2 == 0 {
            format!("GET /{path}?edited HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\n\r\n").into_bytes()
        } else {
            origin_get(p, &format!("/{path}"))
        };
        assert_eq!(resp.body(), want, "{path}");
    }
    assert!(r.handle.pending().is_empty());
    assert_eq!(r.origin.seen().len(), N);
    r.proxy.shutdown().await;
}

#[tokio::test]
async fn non_intercepted_traffic_flows_while_items_are_parked() {
    let mut r = rig(on(), false).await;
    let p = r.port();
    r.handle
        .set_rules(InterceptRules {
            request: vec![InterceptRule::field(Field::Method, MatchOp::Equals, "POST")],
            response: vec![],
        })
        .unwrap();
    let post = format!("POST http://127.0.0.1:{p}/hold HTTP/1.1\r\nContent-Length: 0\r\n\r\n");
    let mut parked = Vec::new();
    for _ in 0..3 {
        parked.push(send(r.addr(), &post).await);
        r.queued().await;
    }
    for i in 0..10 {
        let mut c = send(r.addr(), &get(p, &format!("/free{i}"))).await;
        let resp = tokio::time::timeout(Duration::from_secs(2), read_response(&mut c, b"GET"))
            .await
            .expect("non-intercepted request stalled behind parked ones");
        assert_eq!(resp.body(), origin_get(p, &format!("/free{i}")));
    }
    assert_eq!(r.handle.pending().len(), 3);
    r.handle.forward_all();
    for c in &mut parked {
        assert_eq!(read_response(c, b"POST").await.status_code(), Some(200));
    }
    r.proxy.shutdown().await;
}

// ---- HTTP/2 through the MITM ---------------------------------------------------------

async fn h2_sender(r: &Rig) -> h2::client::SendRequest<Bytes> {
    let port = r.port();
    let mut tcp = TcpStream::connect(r.addr()).await.unwrap();
    tcp.write_all(format!("CONNECT localhost:{port} HTTP/1.1\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut b = [0u8; 1];
        assert_eq!(tcp.read(&mut b).await.unwrap(), 1);
        head.push(b[0]);
    }
    assert!(head.starts_with(b"HTTP/1.1 200"));
    let mut roots = rustls::RootCertStore::empty();
    roots.add(r._pki.hexe.cert_der().clone()).unwrap();
    let mut cfg = rustls::ClientConfig::builder_with_provider(ntls::provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    cfg.alpn_protocols = vec![ALPN_H2.to_vec()];
    let tls = TlsConnector::from(Arc::new(cfg))
        .connect(ServerName::try_from("localhost").unwrap(), tcp)
        .await
        .unwrap();
    let (sender, conn) = h2::client::handshake(tls).await.unwrap();
    tokio::spawn(conn);
    sender
}

fn h2_get(port: u16, path: &str) -> http::Request<()> {
    http::Request::builder()
        .uri(format!("https://localhost:{port}{path}"))
        .body(())
        .unwrap()
}

#[tokio::test]
async fn h2_stream_reset_while_parked_removes_only_that_item() {
    let mut r = rig(on(), true).await;
    let port = r.port();
    let mut sender = h2_sender(&r).await.ready().await.unwrap();
    let (gone, _) = sender.send_request(h2_get(port, "/gone"), true).unwrap();
    let gone_item = r.queued().await;
    let mut sender = sender.ready().await.unwrap();
    let (kept, _) = sender.send_request(h2_get(port, "/kept"), true).unwrap();
    let kept_item = r.queued().await;
    // Dropping the response future resets the stream (RST_STREAM CANCEL).
    drop(gone);
    assert_eq!(
        r.resolved().await,
        (gone_item.id, InterceptAction::ClientGone)
    );
    assert_eq!(
        r.handle.pending().iter().map(|s| s.id).collect::<Vec<_>>(),
        vec![kept_item.id]
    );
    r.handle.forward(kept_item.id, None).unwrap();
    let resp = tokio::time::timeout(WAIT, kept).await.unwrap().unwrap();
    assert_eq!(resp.status(), 200);
    let seen = r.origin.seen();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].starts_with(b"GET /kept HTTP/1.1\r\n"));
    r.proxy.shutdown().await;
}

// ---- QA review (B3): framing after edits, pipelining past the bound ------------------

/// Everything the proxy sends on `c` until it closes the connection, or
/// `None` if it is still open after `limit`.
async fn read_until_closed(c: &mut BufConn<BoxIo>, limit: Duration) -> Option<Vec<u8>> {
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        match tokio::time::timeout_at(deadline, c.fill()).await {
            Err(_) => return None,
            Ok(Ok(0)) | Ok(Err(_)) => return Some(c.consume(c.buffer().len()).to_vec()),
            Ok(Ok(_)) => {}
        }
    }
}

#[tokio::test]
async fn edited_request_that_breaks_its_framing_closes_the_connection() {
    // The Content-Length update on forward would repair the framing.
    let as_written = InterceptConfig {
        update_content_length: false,
        ..on()
    };
    let mut r = rig(as_written, false).await;
    let p = r.port();
    let mut c = send(r.addr(), &get(p, "/orig")).await;
    let item = r.queued().await;
    // The edit smuggles a second request behind a too-short Content-Length.
    // It is sent byte-exactly (a testing tool), but the origin's answer to
    // the smuggled request must never reach this client, and the client
    // connection must not carry another exchange.
    let edited = format!(
        "POST /x HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\nContent-Length: 3\r\n\r\nhel\
         GET /smuggled HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\n\r\n"
    );
    r.handle
        .forward(item.id, Some(HttpMessage::request(edited.into_bytes())))
        .unwrap();
    let rest = read_until_closed(&mut c, Duration::from_secs(5))
        .await
        .expect("connection stayed open after a misframed edit");
    let first = format!("POST /x HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\nContent-Length: 3\r\n\r\nhel");
    let resp = HttpMessage::response(rest);
    assert_eq!(resp.status_code(), Some(200));
    assert_eq!(resp.body(), first.as_bytes(), "smuggled response leaked");
    r.proxy.shutdown().await;
}

#[tokio::test]
async fn edited_request_with_consistent_framing_keeps_the_connection() {
    let mut r = rig(on(), false).await;
    let p = r.port();
    let mut c = send(r.addr(), &get(p, "/orig")).await;
    let item = r.queued().await;
    let edited = format!("POST /x HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\nContent-Length: 2\r\n\r\nok");
    r.handle
        .forward(
            item.id,
            Some(HttpMessage::request(edited.clone().into_bytes())),
        )
        .unwrap();
    assert_eq!(
        read_response(&mut c, b"POST").await.body(),
        edited.as_bytes()
    );
    c.write_all(get(p, "/again").as_bytes()).await.unwrap();
    let again = r.queued().await;
    r.handle.forward(again.id, None).unwrap();
    assert_eq!(
        read_response(&mut c, b"GET").await.body(),
        origin_get(p, "/again")
    );
    r.proxy.shutdown().await;
}

#[tokio::test]
async fn edited_response_that_breaks_its_framing_closes_the_connection() {
    let responses = InterceptConfig {
        responses: true,
        update_content_length: false,
        ..on()
    };
    // Body longer than declared (the client would read "ited" as the start
    // of its next response), shorter (it would wait for bytes of the next
    // response), and an unterminated chunked body.
    for edited in [
        &b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nedited"[..],
        &b"HTTP/1.1 200 OK\r\nContent-Length: 50\r\n\r\nshort"[..],
        &b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nok\r\n"[..],
    ] {
        let mut r = rig(responses.clone(), false).await;
        let mut c = send(r.addr(), &get(r.port(), "/page")).await;
        let req = r.queued().await;
        r.handle.forward(req.id, None).unwrap();
        let resp = r.queued().await;
        r.handle
            .forward(resp.id, Some(HttpMessage::response(edited.to_vec())))
            .unwrap();
        let got = read_until_closed(&mut c, Duration::from_secs(5)).await;
        assert_eq!(
            got.as_deref(),
            Some(edited),
            "{}",
            String::from_utf8_lossy(edited)
        );
        r.proxy.shutdown().await;
    }
}

#[tokio::test]
async fn pipelined_bytes_past_the_head_limit_while_parked_do_not_hang() {
    let mut r = rig(on(), false).await;
    let p = r.port();
    let tcp = TcpStream::connect(r.addr()).await.unwrap();
    let (mut rd, mut wr) = tcp.into_split();
    wr.write_all(get(p, "/first").as_bytes()).await.unwrap();
    let item = r.queued().await;
    // Far more than max_head of an unterminated head: the parked watcher
    // stops reading at the bound, so this write may stall until forwarded.
    let writer = tokio::spawn(async move {
        let junk = vec![b'A'; 2 * h1::DEFAULT_MAX_HEAD];
        let _ = wr.write_all(&junk).await;
        wr
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(r.handle.pending().len(), 1, "item lost while flooded");
    r.handle.forward(item.id, None).unwrap();
    let want = origin_get(p, "/first");
    let mut got = Vec::new();
    let mut buf = [0u8; 4096];
    let done = tokio::time::timeout(WAIT, async {
        loop {
            match rd.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => got.extend_from_slice(&buf[..n]),
            }
        }
    })
    .await;
    assert!(done.is_ok(), "proxy kept a flooded connection open");
    assert_eq!(HttpMessage::response(got.clone()).status_code(), Some(200));
    assert!(
        got.windows(want.len()).any(|w| w == want.as_slice()),
        "first response missing"
    );
    assert_eq!(r.resolved().await, (item.id, InterceptAction::Forwarded));
    writer.abort();
    r.proxy.shutdown().await;
}

// ---- kinds and pass rules (Held, layout C) -----------------------------------------------

#[tokio::test]
async fn a_pass_rule_lets_its_kind_through_and_releases_nothing() {
    let mut r = rig(on(), false).await;
    let p = r.port();
    let mut held = send(r.addr(), &get(p, "/api/orders/7")).await;
    let first = r.queued().await;
    assert_eq!(first.request_kind.path, "/api/orders/*");
    assert_eq!(first.request_kind.origin, format!("http://127.0.0.1:{p}"));

    let id = r
        .handle
        .add_pass(PassRule::Kind(first.request_kind.clone()))
        .unwrap();
    // The same rule again is the same rule.
    let again = PassRule::Kind(first.request_kind.clone());
    assert_eq!(r.handle.add_pass(again).unwrap(), id);
    // What waits still waits; the next of its kind does not stop.
    assert!(r.handle.get(first.id).is_some());
    let mut c = send(r.addr(), &get(p, "/api/orders/8")).await;
    let body = read_response(&mut c, b"GET").await;
    assert_eq!(body.body(), origin_get(p, "/api/orders/8"));
    assert_eq!(r.origin.seen(), [origin_get(p, "/api/orders/8")]);
    let passes = r.handle.passes();
    assert_eq!((passes.len(), passes[0].passed), (1, 1));

    // Another kind stops, and so does this one once the rule is taken back.
    let _other = send(r.addr(), &get(p, "/api/cart")).await;
    assert_eq!(r.queued().await.request_kind.path, "/api/cart");
    assert!(r.handle.remove_pass(id));
    assert!(!r.handle.remove_pass(id));
    let _back = send(r.addr(), &get(p, "/api/orders/9")).await;
    assert_eq!(r.queued().await.request_kind, first.request_kind);

    r.handle.forward(first.id, None).unwrap();
    assert!(read_response(&mut held, b"GET").await.is_ok_status());
    r.proxy.shutdown().await;
}

/// `HttpMessage` helper of these tests.
trait IsOk {
    fn is_ok_status(&self) -> bool;
}

impl IsOk for HttpMessage {
    fn is_ok_status(&self) -> bool {
        self.status_code() == Some(200)
    }
}

#[tokio::test]
async fn a_passing_kind_does_not_stop_on_its_way_back_either() {
    let config = InterceptConfig {
        responses: true,
        ..on()
    };
    let mut r = rig(config, false).await;
    let mut c = send(r.addr(), &get(r.port(), "/a")).await;
    let item = r.queued().await;
    let rule = PassRule::Kind(item.request_kind.clone());
    r.handle.add_pass(rule).unwrap();
    r.handle.forward(item.id, None).unwrap();
    assert!(read_response(&mut c, b"GET").await.is_ok_status());
    assert!(r.handle.pending().is_empty());
    r.proxy.shutdown().await;
}

#[tokio::test]
async fn only_known_kinds_stop_when_new_ones_pass() {
    let mut r = rig(on(), false).await;
    let p = r.port();
    let mut c = send(r.addr(), &get(p, "/known")).await;
    let item = r.queued().await;
    r.handle.forward(item.id, None).unwrap();
    read_response(&mut c, b"GET").await;

    assert!(r.handle.stops_new());
    r.handle.set_stops_new(false);
    let mut c = send(r.addr(), &get(p, "/new")).await;
    assert!(read_response(&mut c, b"GET").await.is_ok_status());
    assert_eq!(r.handle.passed_new(), 1);
    let _held = send(r.addr(), &get(p, "/known")).await;
    assert_eq!(r.queued().await.request_kind.path, "/known");
    // The chooser's tick on the new kind.
    let new = r.handle.seen_kinds();
    let new = new.iter().find(|s| s.kind.path == "/new").unwrap();
    assert!(!new.stops);
    r.handle.stop_kind(new.kind.clone());
    let _held = send(r.addr(), &get(p, "/new")).await;
    assert_eq!(r.queued().await.request_kind.path, "/new");
    r.proxy.shutdown().await;
}

/// A kind whose message still waits is one the user knows, also when a
/// flood of others pushed it out of the kinds seen lately.
#[tokio::test]
async fn a_queued_kind_keeps_stopping_when_new_ones_pass() {
    let mut r = rig(on(), false).await;
    let p = r.port();
    let _held = send(r.addr(), &get(p, "/waits")).await;
    let waits = r.queued().await;
    let all = PassRule::Origin(waits.request_kind.origin.clone());
    let all = r.handle.add_pass(all).unwrap();
    for i in 0..210 {
        let mut c = send(r.addr(), &get(p, &format!("/k{i}x"))).await;
        read_response(&mut c, b"GET").await;
    }
    let seen = r.handle.seen_kinds();
    assert!(seen.iter().all(|s| s.kind != waits.request_kind));
    assert!(r.handle.remove_pass(all));
    r.handle.set_stops_new(false);
    let _again = send(r.addr(), &get(p, "/waits")).await;
    assert_eq!(r.queued().await.request_kind, waits.request_kind);
    r.proxy.shutdown().await;
}

#[tokio::test]
async fn kinds_are_counted_with_intercept_off_and_static_files_apart() {
    let mut r = rig(InterceptConfig::default(), false).await;
    let p = r.port();
    for path in ["/a/1", "/a/2", "/app.js", "/b"] {
        let mut c = send(r.addr(), &get(p, path)).await;
        read_response(&mut c, b"GET").await;
    }
    let seen: Vec<(String, u64)> = r
        .handle
        .seen_kinds()
        .into_iter()
        .map(|s| (s.kind.path, s.count))
        .collect();
    assert_eq!(seen, [("/b".to_owned(), 1), ("/a/*".to_owned(), 2)]);
    assert_eq!(r.handle.passed_by_rules(), 1);

    // Static files stop when the user says so.
    assert!(r.handle.static_files_pass());
    r.handle.set_static_files_pass(false).unwrap();
    assert!(!r.handle.static_files_pass());
    r.handle.set_enabled(true);
    let _held = send(r.addr(), &get(p, "/app.js")).await;
    assert_eq!(r.queued().await.request_kind.path, "/app.js");
    r.handle.set_static_files_pass(true).unwrap();
    assert_eq!(r.handle.rules(), InterceptRules::default());
    r.proxy.shutdown().await;
}

// ---- the response to one request ---------------------------------------------------------

#[tokio::test]
async fn one_requests_response_stops_with_its_request_beside_it() {
    let mut r = rig(on(), false).await;
    let p = r.port();
    let mut c = send(r.addr(), &get(p, "/price/1")).await;
    let req = r.queued().await;
    assert_eq!(
        r.handle.request_of(req.id),
        None,
        "a request answers nothing"
    );
    let edited = format!("GET /price/2 HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\nX: 1\r\n\r\n");
    let edit = HttpMessage::request(edited.clone().into_bytes());
    r.handle.forward_with(req.id, Some(edit), true).unwrap();
    // Responses do not stop in general; this one does.
    assert!(!r.handle.intercepts_responses());
    let resp = r.queued().await;
    assert_eq!(resp.kind, InterceptKind::Response);
    assert_eq!(resp.exchange_id, req.exchange_id);
    // It takes the request's place: its kind as held, its wait.
    assert_eq!(resp.request_kind, req.request_kind);
    assert_eq!(resp.since, req.since);
    assert!(resp.queued_at >= req.queued_at);
    let sent = r.handle.request_of(resp.id).unwrap();
    assert_eq!(sent.as_bytes(), edited.as_bytes(), "as it was sent");
    let parked = r.handle.get(resp.id).unwrap();
    r.handle.forward(resp.id, None).unwrap();
    let got = read_response(&mut c, b"GET").await;
    assert_eq!(got.as_bytes(), parked.as_bytes());

    // Only that one: the next on the same connection goes through.
    c.write_all(get(p, "/price/3").as_bytes()).await.unwrap();
    let next = r.queued().await;
    r.handle.forward(next.id, None).unwrap();
    assert!(read_response(&mut c, b"GET").await.is_ok_status());
    r.proxy.shutdown().await;
}

/// The user asked for this response, so a rule added meanwhile does not
/// swallow it.
#[tokio::test]
async fn a_marked_response_stops_although_its_kind_passes_now() {
    let mut r = rig(on(), false).await;
    let _c = send(r.addr(), &get(r.port(), "/a")).await;
    let req = r.queued().await;
    let rule = PassRule::Origin(req.request_kind.origin.clone());
    r.handle.add_pass(rule).unwrap();
    r.handle.forward_with(req.id, None, true).unwrap();
    assert_eq!(r.queued().await.kind, InterceptKind::Response);
    r.proxy.shutdown().await;
}

/// Marked, but intercept went off before it came: nothing holds the client.
#[tokio::test]
async fn intercept_off_takes_the_mark_on_a_response_back() {
    let mut r = rig(on(), false).await;
    let mut c = send(r.addr(), &get(r.port(), "/a")).await;
    let req = r.queued().await;
    r.handle.forward_with(req.id, None, true).unwrap();
    r.handle.set_enabled(false);
    // It either was not there yet (and passes) or was parked and released.
    assert!(read_response(&mut c, b"GET").await.is_ok_status());
    assert!(r.handle.pending().is_empty());
    // On again: the old mark is gone.
    r.handle.set_enabled(true);
    let mut c = send(r.addr(), &get(r.port(), "/b")).await;
    let req = r.queued().await;
    r.handle.forward(req.id, None).unwrap();
    assert!(read_response(&mut c, b"GET").await.is_ok_status());
    r.proxy.shutdown().await;
}

#[tokio::test]
async fn a_client_that_leaves_a_marked_response_leaves_no_row() {
    let mut r = rig(on(), false).await;
    let c = send(r.addr(), &get(r.port(), "/a")).await;
    let req = r.queued().await;
    r.handle.forward_with(req.id, None, true).unwrap();
    let resp = r.queued().await;
    drop(c);
    loop {
        let (id, action) = r.resolved().await;
        if id == resp.id {
            assert_eq!(action, InterceptAction::ClientGone);
            break;
        }
    }
    assert!(r.handle.pending().is_empty());
    assert_eq!(r.handle.request_of(resp.id), None);
    r.proxy.shutdown().await;
}

#[tokio::test]
async fn a_marked_response_times_out_like_any_other() {
    let config = InterceptConfig {
        timeout: Some(Duration::from_millis(200)),
        ..on()
    };
    let mut r = rig(config, false).await;
    let mut c = send(r.addr(), &get(r.port(), "/a")).await;
    let req = r.queued().await;
    r.handle.forward_with(req.id, None, true).unwrap();
    let resp = r.queued().await;
    assert!(read_response(&mut c, b"GET").await.is_ok_status());
    loop {
        let (id, action) = r.resolved().await;
        if id == resp.id {
            assert_eq!(action, InterceptAction::TimedOut);
            break;
        }
    }
    r.proxy.shutdown().await;
}
