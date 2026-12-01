//! `ConnectPolicy::LoopbackOnly` (Q7, tour-demo note §3): refuses every
//! non-loopback address without opening a socket and never resolves a name.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use hexe_core::http::HttpMessage;
use hexe_core::net::{Client, ClientConfig, ConnectPolicy, NetError, Scheme, SendOptions, Target};

fn client(policy: ConnectPolicy) -> Client {
    Client::new(ClientConfig {
        connect: policy,
        // Long enough that a real dial to a black-hole address would show.
        connect_timeout: Duration::from_secs(10),
        ..ClientConfig::default()
    })
    .unwrap()
}

fn request(host: &str) -> HttpMessage {
    HttpMessage::request(format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n").into_bytes())
}

#[test]
fn check_host_is_pure_and_strict() {
    let p = ConnectPolicy::LoopbackOnly;
    for ok in [
        "127.0.0.1",
        "127.8.9.10",
        "::1",
        "[::1]",
        "::ffff:127.0.0.1",
    ] {
        assert!(p.check_host(ok).unwrap().is_some(), "{ok}");
    }
    for bad in [
        "example.com",
        "localhost",
        "does-not-exist.invalid",
        "10.0.0.1",
        "::ffff:10.0.0.1",
        "0.0.0.0",
        "::",
        "192.0.2.1",
        "2001:db8::1",
        "127.0.0.1.nip.io",
        "",
    ] {
        assert!(
            matches!(p.check_host(bad), Err(NetError::Refused(_))),
            "{bad}"
        );
    }
    assert_eq!(ConnectPolicy::Any.check_host("example.com").unwrap(), None);
    assert_eq!(ConnectPolicy::default(), ConnectPolicy::Any);
    assert_eq!(ClientConfig::default().connect, ConnectPolicy::Any);
    assert!(p.check_addr("10.0.0.1:80".parse().unwrap()).is_err());
    assert!(p.check_addr("[::1]:80".parse().unwrap()).is_ok());
}

/// A name is refused before the resolver: an unresolvable name fails with
/// `Refused`, not `Resolve` (which is what `Any` gives for the same name).
#[tokio::test]
async fn names_are_never_resolved() {
    let target = Target::new(Scheme::Http, "does-not-exist.invalid", 80);
    let caged = client(ConnectPolicy::LoopbackOnly)
        .send(
            &target,
            &request("does-not-exist.invalid"),
            &SendOptions::default(),
        )
        .await
        .unwrap_err();
    assert!(matches!(caged, NetError::Refused(_)), "{caged}");
    // `localhost` would resolve; it is refused all the same.
    let target = Target::new(Scheme::Http, "localhost", 1);
    let err = client(ConnectPolicy::LoopbackOnly)
        .connect(&target, false)
        .await
        .unwrap_err();
    assert!(matches!(err, NetError::Refused(_)), "{err}");
}

/// A non-loopback literal is refused at once: a dial to the TEST-NET
/// black hole would take the connect timeout (or fail with `Connect`).
#[tokio::test]
async fn non_loopback_addresses_open_no_socket() {
    let c = client(ConnectPolicy::LoopbackOnly);
    for host in ["192.0.2.1", "10.0.0.1", "::ffff:10.0.0.1", "2001:db8::1"] {
        let start = Instant::now();
        let target = Target::new(Scheme::Https, host, 443);
        let err = c.connect(&target, true).await.unwrap_err();
        assert!(matches!(err, NetError::Refused(_)), "{host}: {err}");
        assert!(start.elapsed() < Duration::from_millis(500), "{host}");
    }
    let addr: SocketAddr = "192.0.2.1:80".parse().unwrap();
    let target = Target::new(Scheme::Http, "192.0.2.1", 80);
    let err = c.connect_addr(&target, addr).await.unwrap_err();
    assert!(matches!(err, NetError::Refused(_)), "{err}");
}

#[tokio::test]
async fn loopback_literals_connect() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let accepted = Arc::new(AtomicUsize::new(0));
    let seen = accepted.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            seen.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf).await;
                let _ = s
                    .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                    .await;
            });
        }
    });
    let target = Target::new(Scheme::Http, "127.0.0.1", addr.port());
    let ex = client(ConnectPolicy::LoopbackOnly)
        .send(
            &target,
            &request(&addr.to_string()),
            &SendOptions::default(),
        )
        .await
        .unwrap();
    assert_eq!(ex.response.status_code(), Some(204));
    assert_eq!(accepted.load(Ordering::SeqCst), 1);
}

/// `ConnectPolicy::Guarded` (QA-1770): every *resolved* address of a name
/// goes through the guard before it is dialled — a name (`localhost` here,
/// standing in for a public name rebound to a private address) whose
/// addresses are all refused opens no socket; the guard sees the name and
/// the address; an allowing guard connects.
#[tokio::test]
async fn a_guard_judges_every_resolved_address_before_dialling() {
    use hexe_core::net::AddrGuard;
    use std::sync::Mutex;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let accepted = Arc::new(AtomicUsize::new(0));
    let seen = accepted.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            seen.fetch_add(1, Ordering::SeqCst);
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf).await;
                let _ = s
                    .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                    .await;
            });
        }
    });
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    let refuse_loopback = AddrGuard::new(move |host, a| {
        log.lock().unwrap().push((host.to_owned(), a));
        if a.ip().to_canonical().is_loopback() {
            Err(format!("{host} resolves to {a}"))
        } else {
            Ok(())
        }
    });
    let policy = ConnectPolicy::Guarded {
        loopback_only: false,
        guard: refuse_loopback,
    };
    let target = Target::new(Scheme::Http, "localhost", addr.port());
    let err = client(policy.clone())
        .send(&target, &request("localhost"), &SendOptions::default())
        .await
        .unwrap_err();
    assert!(matches!(err, NetError::Refused(_)), "{err}");
    assert!(err.to_string().contains("localhost resolves to"), "{err}");
    let asked = asked.lock().unwrap().clone();
    assert!(!asked.is_empty());
    assert!(asked
        .iter()
        .all(|(h, a)| h == "localhost" && a.port() == addr.port()));
    // A literal is judged too, before and after dialling.
    let lit = Target::new(Scheme::Http, "127.0.0.1", addr.port());
    assert!(matches!(
        client(policy).connect(&lit, false).await,
        Err(NetError::Refused(_))
    ));
    assert_eq!(accepted.load(Ordering::SeqCst), 0, "never dialled");
    // An allowing guard connects; the policy compares by identity.
    let allow = ConnectPolicy::Guarded {
        loopback_only: true,
        guard: AddrGuard::new(|_, _| Ok(())),
    };
    assert_eq!(allow, allow.clone());
    let ex = client(allow)
        .send(&lit, &request(&addr.to_string()), &SendOptions::default())
        .await
        .unwrap();
    assert_eq!(ex.response.status_code(), Some(204));
    assert_eq!(accepted.load(Ordering::SeqCst), 1);
}
