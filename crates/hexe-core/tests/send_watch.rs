//! A client's watcher ([`hexe_core::net::SendWatch`]) hears of a request
//! before it is answered, by HEXE's own client and through the proxy, and of
//! nothing that got no connection or was refused by the upstream proxy.
//! Loopback only.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test helpers fail loudly

use std::any::Any;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hexe_core::cert::CertAuthority;
use hexe_core::creds::Secret;
use hexe_core::http::HttpMessage;
use hexe_core::net::upstream::{Upstream, UpstreamConfig};
use hexe_core::net::{
    Client, ClientConfig, NetError, Scheme, SendObserver, SendOptions, SendWatch, Target,
};
use hexe_core::proxy::{PassThrough, ProxyConfig, ProxyServer};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Notify};
use tokio_util::sync::CancellationToken;

const WAIT: Duration = Duration::from_secs(10);

/// Requests begun, over, and refused by the upstream proxy.
#[derive(Clone, Default)]
struct Log(Arc<(AtomicUsize, AtomicUsize, AtomicUsize)>);

struct Way(Log);

impl Drop for Way {
    fn drop(&mut self) {
        self.0 .0 .1.fetch_add(1, Ordering::SeqCst);
    }
}

impl SendObserver for Log {
    fn sending(&self, request: &[u8]) -> Option<Arc<dyn Any + Send + Sync>> {
        assert!(request.starts_with(b"GET /slow HTTP/1.1\r\n"));
        self.0 .0.fetch_add(1, Ordering::SeqCst);
        Some(Arc::new(Way(self.clone())))
    }

    fn refused(&self, sent: &(dyn Any + Send + Sync)) {
        assert!(sent.is::<Way>(), "what `sending` gave");
        self.0 .2.fetch_add(1, Ordering::SeqCst);
    }
}

impl Log {
    fn seen(&self) -> (usize, usize) {
        let n = |a: &AtomicUsize| a.load(Ordering::SeqCst);
        (n(&self.0 .0), n(&self.0 .1))
    }

    fn refusals(&self) -> usize {
        self.0 .2.load(Ordering::SeqCst)
    }

    async fn until(&self, want: (usize, usize)) {
        let wait = async {
            while self.seen() != want {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        };
        let done = tokio::time::timeout(WAIT, wait).await;
        assert!(done.is_ok(), "{:?}, not {want:?}", self.seen());
    }

    fn config(&self) -> ClientConfig {
        ClientConfig {
            watch: SendWatch::new(Arc::new(self.clone())),
            ..ClientConfig::default()
        }
    }
}

/// An origin that answers one request per connection, each when told to.
async fn origin(gate: Arc<Notify>) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            let gate = gate.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                let _ = tcp.read(&mut buf).await;
                gate.notified().await;
                let _ = tcp
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await;
            });
        }
    });
    addr
}

fn slow(addr: SocketAddr) -> (Target, HttpMessage) {
    let raw = format!("GET /slow HTTP/1.1\r\nHost: {addr}\r\n\r\n");
    (
        Target::new(Scheme::Http, addr.ip().to_string(), addr.port()),
        HttpMessage::request(raw.into_bytes()),
    )
}

#[tokio::test]
async fn a_clients_request_is_known_before_its_answer() {
    let (log, gate) = (Log::default(), Arc::new(Notify::new()));
    let (to, request) = slow(origin(gate.clone()).await);
    let client = Client::new(log.config()).unwrap();
    let cancel = CancellationToken::new();
    let options = SendOptions {
        cancel: Some(cancel.clone()),
        ..SendOptions::default()
    };
    let cast = || {
        let (client, to, request, options) =
            (client.clone(), to.clone(), request.clone(), options.clone());
        tokio::spawn(async move { client.send(&to, &request, &options).await })
    };
    let first = cast();
    log.until((1, 0)).await;
    gate.notify_one();
    first.await.unwrap().unwrap();
    assert_eq!(log.seen(), (1, 1));
    // A cancelled one is over too, though nothing else tells of it.
    let second = cast();
    log.until((2, 1)).await;
    cancel.cancel();
    assert!(matches!(second.await.unwrap(), Err(NetError::Cancelled)));
    log.until((2, 2)).await;
}

#[tokio::test]
async fn a_race_is_watched_from_the_first_byte() {
    let (log, gate) = (Log::default(), Arc::new(Notify::new()));
    let (to, request) = slow(origin(gate.clone()).await);
    let client = Client::new(log.config()).unwrap();
    let mut conn = client.connect(&to, false).await.unwrap();
    let tail = conn.prime_race(&request, 1).await.unwrap();
    assert_eq!(log.seen(), (1, 0));
    gate.notify_one();
    conn.finish_race(tail, 1024).await.unwrap();
    assert_eq!(log.seen(), (1, 1));
}

#[tokio::test]
async fn nothing_is_sent_without_a_connection() {
    let log = Log::default();
    let free = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (to, request) = slow(free.local_addr().unwrap());
    drop(free);
    let client = Client::new(log.config()).unwrap();
    let sent = client.send(&to, &request, &SendOptions::default()).await;
    assert!(sent.is_err());
    assert_eq!(log.seen(), (0, 0));
}

#[tokio::test]
async fn a_proxied_request_is_known_before_its_answer() {
    let (log, gate) = (Log::default(), Arc::new(Notify::new()));
    let origin = origin(gate.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let ca = Arc::new(CertAuthority::load_or_create(dir.path()).unwrap());
    let config = ProxyConfig {
        listen: "127.0.0.1:0".parse().unwrap(),
        client: log.config(),
        ..ProxyConfig::default()
    };
    let (events, _rx) = mpsc::unbounded_channel();
    let proxy = ProxyServer::start(config, ca, Arc::new(PassThrough), events)
        .await
        .unwrap();
    let mut tcp = TcpStream::connect(proxy.local_addr()).await.unwrap();
    let raw = format!("GET http://{origin}/slow HTTP/1.1\r\nHost: {origin}\r\n\r\n");
    tcp.write_all(raw.as_bytes()).await.unwrap();
    log.until((1, 0)).await;
    gate.notify_one();
    let mut answer = [0u8; 12];
    tokio::time::timeout(WAIT, tcp.read_exact(&mut answer))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&answer, b"HTTP/1.1 200");
    log.until((1, 1)).await;
    proxy.shutdown().await;
}

// ---- the upstream proxy --------------------------------------------------------

/// A proxy that answers whatever it gets with `answer`, and notes it.
async fn answering(answer: &'static [u8]) -> (SocketAddr, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let notes = seen.clone();
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            let notes = notes.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                while let Ok(n @ 1..) = tcp.read(&mut buf).await {
                    let got = String::from_utf8_lossy(&buf[..n]).into_owned();
                    notes.lock().unwrap().push(got);
                    if tcp.write_all(answer).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    (addr, seen)
}

const LOGIN: &[u8] =
    b"HTTP/1.1 407 Login\r\nProxy-Authenticate: Basic\r\nContent-Length: 0\r\n\r\n";
const NO: &[u8] = b"HTTP/1.1 403 No\r\nContent-Length: 0\r\n\r\n";

/// Everything goes through `proxy`; a login has the password `pw`.
fn through(proxy: &str) -> Upstream {
    let up = Upstream::new(UpstreamConfig::read(proxy, proxy, &[], false));
    for (p, _) in up.passwords() {
        up.set_password(&p, Some(Secret::new("pw")));
    }
    up
}

/// A request to a name that only a proxy knows; `host` as its `Host`.
fn far(host: &str) -> (Target, HttpMessage) {
    let raw = format!("GET /slow HTTP/1.1\r\nHost: {host}\r\n\r\n");
    (
        Target::new(Scheme::Http, "shop.test", 80),
        HttpMessage::request(raw.into_bytes()),
    )
}

fn client_through(log: &Log, up: &Upstream) -> Client {
    Client::new(ClientConfig {
        upstream: up.clone(),
        ..log.config()
    })
    .unwrap()
}

#[tokio::test]
async fn a_request_in_absolute_form_is_known_before_its_answer() {
    let (log, gate) = (Log::default(), Arc::new(Notify::new()));
    // It answers in the target's place, as a proxy hands the answer on.
    let proxy = origin(gate.clone()).await;
    let client = client_through(&log, &through(&format!("http://{proxy}")));
    let (to, request) = far("shop.test");
    let cast =
        tokio::spawn(async move { client.send(&to, &request, &SendOptions::default()).await });
    log.until((1, 0)).await;
    gate.notify_one();
    assert!(cast.await.unwrap().unwrap().via.is_some());
    assert_eq!((log.seen(), log.refusals()), ((1, 1), 0));
}

/// Neither a refused tunnel nor a proxy that is not there gets the request.
#[tokio::test]
async fn a_request_that_got_no_tunnel_was_not_sent() {
    let (web, seen) = answering(NO).await;
    // No method of HEXE's will do.
    let (socks, _) = answering(&[5, 0xff]).await;
    let free = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gone = free.local_addr().unwrap();
    drop(free);
    for proxy in [
        format!("http://{web}"),
        format!("socks5://{socks}"),
        format!("http://{gone}"),
    ] {
        let log = Log::default();
        let client = client_through(&log, &through(&proxy));
        // Another `Host` than the target's needs `CONNECT`.
        let (to, request) = far("other.test");
        let sent = client.send(&to, &request, &SendOptions::default()).await;
        assert!(
            matches!(sent, Err(NetError::UpstreamProxy { .. })),
            "{proxy}: {sent:?}"
        );
        assert_eq!((log.seen(), log.refusals()), ((0, 0), 0), "{proxy}");
    }
    let seen = seen.lock().unwrap();
    assert!(seen.iter().all(|r| r.starts_with("CONNECT ")), "{seen:?}");
}

/// In absolute form the request is out before the 407, which the target may
/// have written too: it counts as sent, and is marked as refused. The same
/// login is not sent again, and neither is a request with it.
#[tokio::test]
async fn a_request_with_a_refused_login_is_marked() {
    let (proxy, seen) = answering(LOGIN).await;
    let log = Log::default();
    let client = client_through(&log, &through(&format!("http://me@{proxy}")));
    let (to, request) = far("shop.test");
    for _ in 0..2 {
        let sent = client.send(&to, &request, &SendOptions::default()).await;
        assert!(
            matches!(sent, Err(NetError::UpstreamProxy { .. })),
            "{sent:?}"
        );
        assert_eq!((log.seen(), log.refusals()), ((1, 1), 1));
    }
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_race_with_a_refused_login_is_marked() {
    let (proxy, _) = answering(LOGIN).await;
    let log = Log::default();
    let client = client_through(&log, &through(&format!("http://me@{proxy}")));
    let (to, request) = far("shop.test");
    let mut conn = client.connect_for(&to, &request, false).await.unwrap();
    let tail = conn.prime_race(&request, 1).await.unwrap();
    assert_eq!((log.seen(), log.refusals()), ((1, 0), 0));
    let end = conn.finish_race(tail, 1024).await;
    assert!(
        matches!(end, Err(NetError::UpstreamProxy { .. })),
        "{end:?}"
    );
    assert_eq!((log.seen(), log.refusals()), ((1, 1), 1));
}

/// The same for what a browser sends through HEXE.
#[tokio::test]
async fn hexes_proxy_marks_what_was_refused() {
    for (answer, proxy_login, want) in
        [(LOGIN, "me@", ((1, 1), 1)), (b"" as &[u8], "", ((1, 1), 0))]
    {
        let log = Log::default();
        let gate = Arc::new(Notify::new());
        let addr = if answer.is_empty() {
            gate.notify_one();
            origin(gate.clone()).await
        } else {
            answering(answer).await.0
        };
        let up = through(&format!("http://{proxy_login}{addr}"));
        let dir = tempfile::tempdir().unwrap();
        let ca = Arc::new(CertAuthority::load_or_create(dir.path()).unwrap());
        let config = ProxyConfig {
            listen: "127.0.0.1:0".parse().unwrap(),
            client: ClientConfig {
                upstream: up,
                ..log.config()
            },
            ..ProxyConfig::default()
        };
        let (events, _rx) = mpsc::unbounded_channel();
        let hexe = ProxyServer::start(config, ca, Arc::new(PassThrough), events)
            .await
            .unwrap();
        let mut tcp = TcpStream::connect(hexe.local_addr()).await.unwrap();
        tcp.write_all(b"GET http://shop.test/slow HTTP/1.1\r\nHost: shop.test\r\n\r\n")
            .await
            .unwrap();
        let mut head = [0u8; 9];
        tokio::time::timeout(WAIT, tcp.read_exact(&mut head))
            .await
            .unwrap()
            .unwrap();
        log.until(want.0).await;
        assert_eq!(log.refusals(), want.1);
        hexe.shutdown().await;
    }
}
