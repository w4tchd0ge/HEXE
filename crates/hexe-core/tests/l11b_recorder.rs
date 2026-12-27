//! L11b: the private, per-job ffuf recorder.
//!
//! Exercises the recorder end to end over loopback with a fake "ffuf"
//! (a plain HTTP-proxy client) and a local upstream: an in-origin, in-scope
//! hit is forwarded and recorded `tool:ffuf`; an off-origin request and an
//! out-of-scope one are dropped (never forwarded); a `CONNECT` is refused
//! cleanly; and the listener is gone once the recorder is torn down.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use hexe_core::cert::CertAuthority;
use hexe_core::history::{HistoryQuery, HistoryStore, StoreOptions, ToolSource};
use hexe_core::net::Scheme;
use hexe_core::recorder::{Recorder, RecorderOrigin};
use hexe_core::tools::{Decision, TargetPolicy};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// A scope that allows only one host (by string).
#[derive(Debug)]
struct Only(&'static str);
impl TargetPolicy for Only {
    fn check(&self, host: &str) -> Decision {
        if host == self.0 {
            Decision::Allowed
        } else {
            Decision::NeedsConfirmation
        }
    }
}

/// A scope that allows nothing.
#[derive(Debug)]
struct DenyAll;
impl TargetPolicy for DenyAll {
    fn check(&self, _host: &str) -> Decision {
        Decision::NeedsConfirmation
    }
}

/// A minimal upstream that answers `200 OK` to every request line it reads
/// and counts the requests it received.
async fn upstream(hits: Arc<AtomicUsize>) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let hits = Arc::clone(&hits);
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                // Read until the end of the request head.
                let mut got = Vec::new();
                loop {
                    match sock.read(&mut buf).await {
                        Ok(0) => break,
                        Ok(n) => {
                            got.extend_from_slice(&buf[..n]);
                            if got.windows(4).any(|w| w == b"\r\n\r\n") {
                                break;
                            }
                        }
                        Err(_) => return,
                    }
                }
                if got.is_empty() {
                    return;
                }
                hits.fetch_add(1, Ordering::SeqCst);
                let _ = sock
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi",
                    )
                    .await;
            });
        }
    });
    addr
}

/// Sends `request` to the recorder as a proxy and returns the raw reply
/// (empty when the recorder dropped the connection).
async fn through(proxy: SocketAddr, request: &[u8]) -> Vec<u8> {
    let mut sock = TcpStream::connect(proxy).await.unwrap();
    sock.write_all(request).await.unwrap();
    let mut reply = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(2), sock.read_to_end(&mut reply)).await;
    reply
}

fn ca() -> Arc<CertAuthority> {
    let dir = tempfile::tempdir().unwrap();
    Arc::new(CertAuthority::load_or_create(dir.path()).unwrap())
}

async fn history() -> HistoryStore {
    HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap()
}

async fn ffuf_rows(store: &HistoryStore) -> u64 {
    store
        .count(HistoryQuery {
            sources: vec![ToolSource::Tool("ffuf".into())],
            ..HistoryQuery::default()
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn in_origin_hits_are_forwarded_and_recorded_off_origin_dropped() {
    let hits = Arc::new(AtomicUsize::new(0));
    let up = upstream(Arc::clone(&hits)).await;
    let store = history().await;
    let origin = RecorderOrigin::new(Scheme::Http, "127.0.0.1", up.port());
    let rec = Recorder::start(
        ca(),
        store.clone(),
        Arc::new(Only("127.0.0.1")),
        origin,
        7,
        Default::default(),
    )
    .await
    .unwrap();
    let proxy: SocketAddr = rec
        .proxy_url()
        .strip_prefix("http://")
        .unwrap()
        .parse()
        .unwrap();

    // In-origin, in-scope: forwarded and answered.
    let reply = through(
        proxy,
        format!(
            "GET http://127.0.0.1:{}/hit HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
            up.port(),
            up.port()
        )
        .as_bytes(),
    )
    .await;
    assert!(
        String::from_utf8_lossy(&reply).contains("200 OK"),
        "{}",
        String::from_utf8_lossy(&reply)
    );
    assert_eq!(hits.load(Ordering::SeqCst), 1, "the hit reached upstream");

    // Off-origin (same host, a different port that is not the origin):
    // dropped, never forwarded.
    let off_port = up.port().wrapping_add(1).max(1);
    let reply = through(
        proxy,
        format!(
            "GET http://127.0.0.1:{off_port}/x HTTP/1.1\r\nHost: 127.0.0.1:{off_port}\r\nConnection: close\r\n\r\n"
        )
        .as_bytes(),
    )
    .await;
    assert!(
        !String::from_utf8_lossy(&reply).contains("200 OK"),
        "off-origin must not be forwarded: {}",
        String::from_utf8_lossy(&reply)
    );
    assert_eq!(hits.load(Ordering::SeqCst), 1, "no extra upstream request");

    // A CONNECT (the http origin never accepts one) is refused cleanly.
    let reply = through(
        proxy,
        format!(
            "CONNECT 127.0.0.1:{}  HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            up.port()
        )
        .as_bytes(),
    )
    .await;
    let reply = String::from_utf8_lossy(&reply);
    assert!(reply.contains("403"), "CONNECT refused with 403: {reply}");
    assert!(!reply.contains("200 Connection established"), "{reply}");

    // Draining (shutdown) stores the one kept hit, tagged tool:ffuf.
    let port = proxy.port();
    rec.shutdown().await;
    assert_eq!(ffuf_rows(&store).await, 1, "exactly the in-origin hit");

    // The listener is gone once the recorder is torn down.
    let gone = TcpStream::connect(("127.0.0.1", port)).await;
    assert!(gone.is_err(), "the recorder port is closed after shutdown");
}

#[tokio::test]
async fn out_of_scope_requests_are_dropped_even_on_origin() {
    let hits = Arc::new(AtomicUsize::new(0));
    let up = upstream(Arc::clone(&hits)).await;
    let store = history().await;
    // The origin matches, but the scope allows nothing.
    let origin = RecorderOrigin::new(Scheme::Http, "127.0.0.1", up.port());
    let rec = Recorder::start(
        ca(),
        store.clone(),
        Arc::new(DenyAll),
        origin,
        9,
        Default::default(),
    )
    .await
    .unwrap();
    let proxy: SocketAddr = rec
        .proxy_url()
        .strip_prefix("http://")
        .unwrap()
        .parse()
        .unwrap();

    let reply = through(
        proxy,
        format!(
            "GET http://127.0.0.1:{}/x HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
            up.port(),
            up.port()
        )
        .as_bytes(),
    )
    .await;
    assert!(
        !String::from_utf8_lossy(&reply).contains("200 OK"),
        "out of scope must not be forwarded"
    );
    assert_eq!(hits.load(Ordering::SeqCst), 0, "nothing reached upstream");
    rec.shutdown().await;
    assert_eq!(ffuf_rows(&store).await, 0, "no row for a dropped request");
}

/// The recorder routes by the absolute-form request target, not the
/// `Host:` header, so a request whose `Host:` names the origin but whose
/// target is off-origin is dropped — a spoofed `Host:` cannot smuggle an
/// off-origin request upstream.
#[tokio::test]
async fn a_spoofed_host_header_does_not_smuggle_off_origin() {
    let hits = Arc::new(AtomicUsize::new(0));
    let up = upstream(Arc::clone(&hits)).await;
    let store = history().await;
    let origin = RecorderOrigin::new(Scheme::Http, "127.0.0.1", up.port());
    let rec = Recorder::start(
        ca(),
        store.clone(),
        Arc::new(Only("127.0.0.1")),
        origin,
        3,
        Default::default(),
    )
    .await
    .unwrap();
    let proxy: SocketAddr = rec
        .proxy_url()
        .strip_prefix("http://")
        .unwrap()
        .parse()
        .unwrap();

    // Absolute target is an off-origin port; the Host header names the
    // origin. Routing is by the target, so this is dropped, not forwarded.
    let off_port = up.port().wrapping_add(1).max(1);
    let reply = through(
        proxy,
        format!(
            "GET http://127.0.0.1:{off_port}/x HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
            up.port()
        )
        .as_bytes(),
    )
    .await;
    assert!(
        !String::from_utf8_lossy(&reply).contains("200 OK"),
        "a spoofed Host must not smuggle an off-origin target upstream"
    );
    assert_eq!(hits.load(Ordering::SeqCst), 0, "nothing reached upstream");
    rec.shutdown().await;
    assert_eq!(ffuf_rows(&store).await, 0, "no row for the dropped request");
}

/// Two concurrent recorders get separate ephemeral ports, each confined to
/// its own origin: a request for recorder B's origin sent through recorder
/// A is dropped (never forwarded to B), so two live ffuf jobs cannot
/// cross-contaminate.
#[tokio::test]
async fn two_recorders_are_isolated() {
    let hits_a = Arc::new(AtomicUsize::new(0));
    let hits_b = Arc::new(AtomicUsize::new(0));
    let up_a = upstream(Arc::clone(&hits_a)).await;
    let up_b = upstream(Arc::clone(&hits_b)).await;
    let store_a = history().await;
    let store_b = history().await;
    let rec_a = Recorder::start(
        ca(),
        store_a.clone(),
        Arc::new(Only("127.0.0.1")),
        RecorderOrigin::new(Scheme::Http, "127.0.0.1", up_a.port()),
        10,
        Default::default(),
    )
    .await
    .unwrap();
    let rec_b = Recorder::start(
        ca(),
        store_b.clone(),
        Arc::new(Only("127.0.0.1")),
        RecorderOrigin::new(Scheme::Http, "127.0.0.1", up_b.port()),
        11,
        Default::default(),
    )
    .await
    .unwrap();
    let proxy_a: SocketAddr = rec_a
        .proxy_url()
        .strip_prefix("http://")
        .unwrap()
        .parse()
        .unwrap();
    let proxy_b: SocketAddr = rec_b
        .proxy_url()
        .strip_prefix("http://")
        .unwrap()
        .parse()
        .unwrap();
    assert_ne!(proxy_a.port(), proxy_b.port(), "separate ephemeral ports");

    // Recorder A is for up_a only: a request for up_b's origin is dropped
    // and never reaches up_b, even though up_b is a valid origin elsewhere.
    let reply = through(
        proxy_a,
        format!(
            "GET http://127.0.0.1:{}/cross HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
            up_b.port(),
            up_b.port()
        )
        .as_bytes(),
    )
    .await;
    assert!(
        !String::from_utf8_lossy(&reply).contains("200 OK"),
        "recorder A must not forward to recorder B's origin"
    );
    assert_eq!(hits_b.load(Ordering::SeqCst), 0, "up_b never hit via A");

    // Each recorder still forwards to its own origin.
    let reply = through(
        proxy_a,
        format!(
            "GET http://127.0.0.1:{}/ok HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
            up_a.port(),
            up_a.port()
        )
        .as_bytes(),
    )
    .await;
    assert!(String::from_utf8_lossy(&reply).contains("200 OK"));
    assert_eq!(hits_a.load(Ordering::SeqCst), 1);

    rec_a.shutdown().await;
    rec_b.shutdown().await;
    // A's cross-origin attempt left no row in either store.
    assert_eq!(ffuf_rows(&store_a).await, 1, "only A's own hit");
    assert_eq!(ffuf_rows(&store_b).await, 0, "B recorded nothing");
}

/// Dropping the recorder (no graceful shutdown — the kill / panic path)
/// also closes the listener.
#[tokio::test]
async fn dropping_the_recorder_closes_the_listener() {
    let hits = Arc::new(AtomicUsize::new(0));
    let up = upstream(hits).await;
    let store = history().await;
    let origin = RecorderOrigin::new(Scheme::Http, "127.0.0.1", up.port());
    let rec = Recorder::start(
        ca(),
        store,
        Arc::new(Only("127.0.0.1")),
        origin,
        1,
        Default::default(),
    )
    .await
    .unwrap();
    let port: u16 = rec.proxy_url().rsplit(':').next().unwrap().parse().unwrap();
    drop(rec);
    // The listener closes with its task, a moment after the drop. The bound
    // only ends a hang; it is long so that a test in another process that is
    // handed the freed port meanwhile has time to let go of it.
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
        assert!(
            std::time::Instant::now() < deadline,
            "the recorder port is closed after a drop"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
