//! `Client::connect_addr` and `Connection::send_streaming` (AP6 step 2)
//! against a scripted HTTP/1 server on 127.0.0.1: bodies arrive piece by
//! piece (chunked and `Content-Length`), early close, oversize head, body cap,
//! idle/head timeouts, cancellation, and that `connect_addr` never resolves.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use hexe_core::http::HttpMessage;
use hexe_core::net::{Client, ClientConfig, FrameError, NetError, Scheme, StreamOptions, Target};

const REQUEST: &[u8] =
    b"POST /v1/chat/completions HTTP/1.1\r\nHost: model\r\nContent-Length: 2\r\n\r\n{}";

/// Accepts one connection and reads the request head + 2-byte body.
async fn accept(listener: &TcpListener) -> TcpStream {
    let (mut sock, _) = listener.accept().await.unwrap();
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    while !buf.ends_with(b"\r\n\r\n{}") {
        let n = sock.read(&mut tmp).await.unwrap();
        assert!(n > 0, "client closed before the request was read");
        buf.extend_from_slice(&tmp[..n]);
    }
    sock
}

async fn listener() -> (TcpListener, SocketAddr) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    (l, addr)
}

/// A target whose name cannot resolve: `connect_addr` must not try.
fn target(addr: SocketAddr) -> Target {
    Target::new(Scheme::Http, "model.invalid", addr.port())
}

fn client() -> Client {
    Client::new(ClientConfig::default()).unwrap()
}

fn request() -> HttpMessage {
    HttpMessage::request(REQUEST.to_vec())
}

#[tokio::test]
async fn chunked_body_arrives_in_pieces() {
    let (l, addr) = listener().await;
    let (go_tx, go_rx) = oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let mut s = accept(&l).await;
        s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n")
            .await
            .unwrap();
        // The second chunk is only written once the client has the first,
        // so the client cannot have buffered the whole body.
        go_rx.await.unwrap();
        s.write_all(b"6\r\n world\r\n0\r\n\r\n").await.unwrap();
        // Keep the socket open: the body ends by framing, not by close.
        let mut tmp = [0u8; 16];
        let _ = s.read(&mut tmp).await;
    });
    let conn = client().connect_addr(&target(addr), addr).await.unwrap();
    assert_eq!(conn.target().host, "model.invalid", "SNI/Host name kept");
    let mut stream = conn
        .send_streaming(&request(), &StreamOptions::default())
        .await
        .unwrap();
    assert_eq!(stream.status(), Some(200));
    assert_eq!(
        stream.head().header_value("content-type"),
        Some(&b"text/event-stream"[..])
    );
    assert_eq!(&stream.next_data().await.unwrap().unwrap()[..], b"hello");
    go_tx.send(()).unwrap();
    assert_eq!(&stream.next_data().await.unwrap().unwrap()[..], b" world");
    assert!(stream.next_data().await.unwrap().is_none());
    assert!(stream.is_done());
    assert_eq!(stream.received(), 11);
    assert!(stream.into_connection().is_some(), "keep-alive kept");
    server.abort();
}

#[tokio::test]
async fn content_length_body_arrives_in_pieces() {
    let (l, addr) = listener().await;
    let (go_tx, go_rx) = oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let mut s = accept(&l).await;
        s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nabcd")
            .await
            .unwrap();
        go_rx.await.unwrap();
        s.write_all(b"efghij").await.unwrap();
        let mut tmp = [0u8; 16];
        let _ = s.read(&mut tmp).await;
    });
    let conn = client().connect_addr(&target(addr), addr).await.unwrap();
    let mut stream = conn
        .send_streaming(&request(), &StreamOptions::default())
        .await
        .unwrap();
    assert_eq!(&stream.next_data().await.unwrap().unwrap()[..], b"abcd");
    go_tx.send(()).unwrap();
    assert_eq!(&stream.next_data().await.unwrap().unwrap()[..], b"efghij");
    assert!(stream.next_data().await.unwrap().is_none());
    server.abort();
}

#[tokio::test]
async fn early_close_is_unexpected_eof() {
    let (l, addr) = listener().await;
    let server = tokio::spawn(async move {
        let mut s = accept(&l).await;
        s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nabc")
            .await
            .unwrap();
        s.shutdown().await.unwrap();
    });
    let conn = client().connect_addr(&target(addr), addr).await.unwrap();
    let mut stream = conn
        .send_streaming(&request(), &StreamOptions::default())
        .await
        .unwrap();
    assert_eq!(&stream.next_data().await.unwrap().unwrap()[..], b"abc");
    let err = stream.next_data().await.unwrap_err();
    assert!(
        matches!(err, NetError::Frame(FrameError::UnexpectedEof)),
        "{err:?}"
    );
    // A failed stream stays failed and its connection is not reused.
    assert!(stream.next_data().await.is_err());
    assert!(stream.into_connection().is_none());
    server.await.unwrap();
}

#[tokio::test]
async fn read_until_close_body_ends_at_close() {
    let (l, addr) = listener().await;
    let server = tokio::spawn(async move {
        let mut s = accept(&l).await;
        s.write_all(b"HTTP/1.1 200 OK\r\n\r\nall of it")
            .await
            .unwrap();
        s.shutdown().await.unwrap();
    });
    let conn = client().connect_addr(&target(addr), addr).await.unwrap();
    let mut stream = conn
        .send_streaming(&request(), &StreamOptions::default())
        .await
        .unwrap();
    let mut body = Vec::new();
    while let Some(piece) = stream.next_data().await.unwrap() {
        body.extend_from_slice(&piece);
    }
    assert_eq!(body, b"all of it");
    assert!(
        stream.into_connection().is_none(),
        "until-close never reused"
    );
    server.await.unwrap();
}

#[tokio::test]
async fn oversize_head_is_refused() {
    let (l, addr) = listener().await;
    let server = tokio::spawn(async move {
        let mut s = accept(&l).await;
        let mut head = b"HTTP/1.1 200 OK\r\n".to_vec();
        for i in 0..2000 {
            head.extend_from_slice(format!("X-Pad-{i}: aaaaaaaaaa\r\n").as_bytes());
        }
        let _ = s.write_all(&head).await;
        let mut tmp = [0u8; 16];
        let _ = s.read(&mut tmp).await;
    });
    let conn = client().connect_addr(&target(addr), addr).await.unwrap();
    let opts = StreamOptions {
        max_head: Some(16 * 1024),
        ..StreamOptions::default()
    };
    let err = conn.send_streaming(&request(), &opts).await.unwrap_err();
    assert!(
        matches!(
            err,
            NetError::Frame(FrameError::HeadTooLarge { limit: 16384 })
        ),
        "{err:?}"
    );
    server.abort();
}

#[tokio::test]
async fn body_cap_is_enforced_before_yielding() {
    let (l, addr) = listener().await;
    let server = tokio::spawn(async move {
        let mut s = accept(&l).await;
        s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n0123456789")
            .await
            .unwrap();
        let mut tmp = [0u8; 16];
        let _ = s.read(&mut tmp).await;
    });
    let conn = client().connect_addr(&target(addr), addr).await.unwrap();
    let opts = StreamOptions {
        max_body: Some(5),
        ..StreamOptions::default()
    };
    let mut stream = conn.send_streaming(&request(), &opts).await.unwrap();
    let err = stream.next_data().await.unwrap_err();
    assert!(
        matches!(err, NetError::BodyTooLarge { limit: 5 }),
        "{err:?}"
    );
    assert_eq!(stream.received(), 0);
    server.abort();
}

#[tokio::test]
async fn idle_and_head_timeouts() {
    // Head arrives, then the body idles.
    let (l, addr) = listener().await;
    let server = tokio::spawn(async move {
        let mut s = accept(&l).await;
        s.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n")
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_secs(60)).await;
    });
    let conn = client().connect_addr(&target(addr), addr).await.unwrap();
    let opts = StreamOptions {
        idle_timeout: Some(Duration::from_millis(100)),
        ..StreamOptions::default()
    };
    let mut stream = conn.send_streaming(&request(), &opts).await.unwrap();
    let started = Instant::now();
    let err = stream.next_data().await.unwrap_err();
    assert!(err.is_timeout(), "{err:?}");
    // The server holds the stream for 60 s: any bound well under that shows
    // the idle timeout ended it, with room for a loaded machine.
    assert!(started.elapsed() < Duration::from_secs(20));
    server.abort();

    // No head at all.
    let (l, addr) = listener().await;
    let server = tokio::spawn(async move {
        let _s = accept(&l).await;
        tokio::time::sleep(Duration::from_secs(5)).await;
    });
    let conn = client().connect_addr(&target(addr), addr).await.unwrap();
    let opts = StreamOptions {
        head_timeout: Some(Duration::from_millis(100)),
        ..StreamOptions::default()
    };
    let err = conn.send_streaming(&request(), &opts).await.unwrap_err();
    assert!(err.is_timeout(), "{err:?}");
    server.abort();
}

#[tokio::test]
async fn cancel_cuts_the_stream_and_closes_the_socket() {
    let (l, addr) = listener().await;
    let (eof_tx, eof_rx) = oneshot::channel::<Duration>();
    let token = CancellationToken::new();
    let server = tokio::spawn(async move {
        let mut s = accept(&l).await;
        s.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n1\r\na\r\n")
            .await
            .unwrap();
        let mut tmp = [0u8; 16];
        let n = s.read(&mut tmp).await.unwrap_or(0);
        assert_eq!(n, 0, "the client only closes");
        let _ = eof_tx.send(Duration::ZERO);
    });
    let conn = client().connect_addr(&target(addr), addr).await.unwrap();
    let opts = StreamOptions {
        cancel: Some(token.clone()),
        ..StreamOptions::default()
    };
    let mut stream = conn.send_streaming(&request(), &opts).await.unwrap();
    assert_eq!(&stream.next_data().await.unwrap().unwrap()[..], b"a");
    let t = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        t.cancel();
    });
    let err = stream.next_data().await.unwrap_err();
    assert!(matches!(err, NetError::Cancelled), "{err:?}");
    drop(stream);
    // The connection has no timeout of its own, so only the cancel can end
    // it; the bound ends a hang (500 ms was a race against the machine).
    tokio::time::timeout(Duration::from_secs(20), eof_rx)
        .await
        .expect("server saw EOF")
        .unwrap();
    server.await.unwrap();
}

#[tokio::test]
async fn connect_addr_refused_is_a_connect_error() {
    // A port nothing listens on, and held for the whole test: bound but not
    // listening, so connecting is refused and no other test can get it.
    let held = tokio::net::TcpSocket::new_v4().unwrap();
    held.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let addr = held.local_addr().unwrap();
    let err = client()
        .connect_addr(&target(addr), addr)
        .await
        .unwrap_err();
    assert!(err.is_connect(), "{err:?}");
    assert!(err.to_string().contains(&addr.to_string()), "{err}");
}

/// Review of 878f3669: an endless run of `100 Continue` heads must not grow
/// the interim list without bound; together they count against `max_head`.
#[tokio::test]
async fn endless_interim_heads_hit_the_head_cap() {
    let (l, addr) = listener().await;
    let server = tokio::spawn(async move {
        let mut s = accept(&l).await;
        let interim = b"HTTP/1.1 100 Continue\r\n\r\n".repeat(64);
        // Writes until the client closes (the cap) or the test aborts.
        while s.write_all(&interim).await.is_ok() {}
    });
    let conn = client().connect_addr(&target(addr), addr).await.unwrap();
    let opts = StreamOptions {
        max_head: Some(4 * 1024),
        head_timeout: Some(Duration::from_secs(60)),
        ..StreamOptions::default()
    };
    let started = Instant::now();
    let err = conn.send_streaming(&request(), &opts).await.unwrap_err();
    assert!(
        matches!(
            err,
            NetError::Frame(FrameError::HeadTooLarge { limit: 4096 })
        ),
        "{err:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "cap, not the 60 s timeout"
    );
    server.abort();
}

/// A few interim heads under the cap are still collected (unchanged).
#[tokio::test]
async fn interim_heads_under_the_cap_are_kept() {
    let (l, addr) = listener().await;
    let server = tokio::spawn(async move {
        let mut s = accept(&l).await;
        s.write_all(
            b"HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 103 Early Hints\r\nLink: </a>\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
        )
        .await
        .unwrap();
        let mut tmp = [0u8; 16];
        let _ = s.read(&mut tmp).await;
    });
    let conn = client().connect_addr(&target(addr), addr).await.unwrap();
    let mut stream = conn
        .send_streaming(&request(), &StreamOptions::default())
        .await
        .unwrap();
    assert_eq!(stream.interim().len(), 2);
    assert_eq!(&stream.next_data().await.unwrap().unwrap()[..], b"ok");
    assert!(stream.next_data().await.unwrap().is_none());
    assert!(stream.into_connection().is_some());
    server.abort();
}

/// Review of 878f3669: bytes the peer sent past the end of the body would be
/// read as the next response on a reused connection (a desync), so such a
/// connection is not handed back.
#[tokio::test]
async fn bytes_past_the_body_make_the_connection_not_reusable() {
    let (l, addr) = listener().await;
    let server = tokio::spawn(async move {
        let mut s = accept(&l).await;
        s.write_all(
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nokHTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\nforged",
        )
        .await
        .unwrap();
        let mut tmp = [0u8; 16];
        let _ = s.read(&mut tmp).await;
    });
    let conn = client().connect_addr(&target(addr), addr).await.unwrap();
    let mut stream = conn
        .send_streaming(&request(), &StreamOptions::default())
        .await
        .unwrap();
    assert_eq!(&stream.next_data().await.unwrap().unwrap()[..], b"ok");
    assert!(stream.next_data().await.unwrap().is_none());
    assert!(stream.is_done());
    assert!(
        stream.into_connection().is_none(),
        "pre-staged bytes: closed"
    );
    server.abort();
}
