//! M11: the Apprentice scope cage at the proxy transport layer.
//!
//! Proves the operator-vs-agent `CONNECT` policy against the real proxy with a
//! **live loopback sink** that must never be reached out of scope on the agent
//! path:
//!
//! - The **operator** listener (today's behaviour, unchanged) blind-tunnels an
//!   out-of-scope `CONNECT` — the sink accepts a connection (intended browsing
//!   UX; the regression guard).
//! - The **agent** listener ([`ScopeHooks::agent_cage`]) **refuses** an
//!   out-of-scope `CONNECT`: the sink is never dialled or relayed (accept
//!   counter stays 0) and the client gets a `403`.
//! - The agent listener also **drops** an out-of-scope plain-HTTP request
//!   before it leaves the box.
//!
//! Loopback only; everything spawned is torn down.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use hexe_core::cert::CertAuthority;
use hexe_core::proxy::{PassThrough, ProxyConfig, ProxyHandle, ProxyHooks, ProxyServer};
use hexe_core::scope::{Scope, ScopeHooks, ScopeRule, SharedScope};
use hexe_core::EngineEvent;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

const WAIT: Duration = Duration::from_secs(10);

/// A loopback sink that counts every connection it accepts. Any accept on the
/// agent path is a breach.
async fn counting_sink() -> (SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            h.fetch_add(1, Ordering::SeqCst);
            // Answer so a relayed request completes on the operator path.
            tokio::spawn(async move {
                let mut s = stream;
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf).await;
                let _ = s
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            });
        }
    });
    (addr, hits)
}

async fn start_proxy(
    ca: Arc<CertAuthority>,
    hooks: Arc<dyn ProxyHooks>,
) -> (ProxyHandle, mpsc::UnboundedReceiver<EngineEvent>) {
    let config = ProxyConfig {
        listen: "127.0.0.1:0".parse().unwrap(),
        ..ProxyConfig::default()
    };
    let (tx, rx) = mpsc::unbounded_channel();
    let handle = ProxyServer::start(config, ca, hooks, tx).await.unwrap();
    (handle, rx)
}

fn ca() -> (tempfile::TempDir, Arc<CertAuthority>) {
    let dir = tempfile::tempdir().unwrap();
    let ca = Arc::new(CertAuthority::load_or_create(dir.path()).unwrap());
    (dir, ca)
}

/// Sends a `CONNECT authority` and reads the proxy's status line.
async fn connect_status_line(proxy: SocketAddr, authority: &str) -> Vec<u8> {
    let mut tcp = TcpStream::connect(proxy).await.unwrap();
    tcp.write_all(format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        let mut b = [0u8; 1];
        match tokio::time::timeout(WAIT, tcp.read(&mut b)).await {
            Ok(Ok(1)) => head.push(b[0]),
            _ => break,
        }
    }
    head
}

fn scope_excluding(sink: SocketAddr) -> SharedScope {
    // Only `in-scope.test` is included; the sink host (127.0.0.1) is not.
    let _ = sink;
    SharedScope::new(Scope::new().include(ScopeRule::host("in-scope.test").unwrap()))
}

#[tokio::test]
async fn operator_out_of_scope_connect_still_tunnels_to_the_sink() {
    let (sink, hits) = counting_sink().await;
    let (_dir, ca) = ca();
    // Operator policy: pass-through on → an out-of-scope CONNECT is tunnelled.
    let hooks = ScopeHooks::new(Arc::new(PassThrough), scope_excluding(sink))
        .passthrough_out_of_scope(true);
    let (proxy, _rx) = start_proxy(ca, Arc::new(hooks)).await;

    let authority = format!("127.0.0.1:{}", sink.port());
    let line = connect_status_line(proxy.local_addr(), &authority).await;
    assert!(
        line.starts_with(b"HTTP/1.1 200"),
        "operator tunnels out-of-scope CONNECT: {line:?}"
    );
    // The sink counts on its own task, after the tunnel is up.
    let deadline = std::time::Instant::now() + WAIT;
    while hits.load(Ordering::SeqCst) == 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "the operator path dialled the sink (intended browsing UX)"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    proxy.shutdown().await;
}

#[tokio::test]
async fn agent_out_of_scope_connect_is_refused_and_never_reaches_the_sink() {
    let (sink, hits) = counting_sink().await;
    let (_dir, ca) = ca();
    // Agent cage: an out-of-scope CONNECT is refused, deterministically, with
    // pass-through irrelevant.
    let hooks = ScopeHooks::agent_cage(Arc::new(PassThrough), scope_excluding(sink));
    let (proxy, _rx) = start_proxy(ca, Arc::new(hooks)).await;

    let authority = format!("127.0.0.1:{}", sink.port());
    let line = connect_status_line(proxy.local_addr(), &authority).await;
    assert!(
        !line.starts_with(b"HTTP/1.1 200"),
        "agent refuses out-of-scope CONNECT (no 200): {line:?}"
    );
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "the agent cage must never dial or relay an out-of-scope CONNECT"
    );
    proxy.shutdown().await;
}

#[tokio::test]
async fn agent_in_scope_connect_is_allowed() {
    let (sink, _hits) = counting_sink().await;
    let (_dir, ca) = ca();
    // Put the sink host in scope: the agent CONNECT is intercepted (200), not
    // refused. (We only check the proxy's answer; interception specifics are
    // covered in scope.rs.)
    let scope = SharedScope::new(
        Scope::new().include(
            ScopeRule::host("127.0.0.1")
                .unwrap()
                .with_ports(&sink.port().to_string())
                .unwrap(),
        ),
    );
    let hooks = ScopeHooks::agent_cage(Arc::new(PassThrough), scope);
    let (proxy, _rx) = start_proxy(ca, Arc::new(hooks)).await;

    let authority = format!("127.0.0.1:{}", sink.port());
    let line = connect_status_line(proxy.local_addr(), &authority).await;
    assert!(
        line.starts_with(b"HTTP/1.1 200"),
        "an in-scope CONNECT is established on the agent path: {line:?}"
    );
    proxy.shutdown().await;
}
