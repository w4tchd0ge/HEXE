#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use crate::websocket::frame::parse_header;
use crate::websocket::Opcode;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const ID: &str = "abcdefghijklmnopabcdefghijklmnop";

/// Answers every typed request with `ok {type}`, so a test can see that each
/// one reached it.
struct Echo;

impl Handler for Echo {
    async fn status(&self) -> Value {
        json!({ "project": "demo" })
    }

    async fn handle(&self, req: Request) -> Result<Answer, Failure> {
        if req.kind == RequestType::ScopeCheck {
            return Err(Failure::new(ErrorCode::OutOfScope, "nope"));
        }
        Ok(("ok", json!({ "type": req.kind.as_str() })))
    }
}

fn secret() -> Secret {
    Secret::from_bytes([7; 32])
}

async fn bridge() -> BridgeListener {
    BridgeListener::start(
        BridgeConfig {
            secret: secret(),
            extension_id: ID.into(),
        },
        Arc::new(Echo),
    )
    .await
    .unwrap()
}

/// A minimal client: raw upgrade, masked frames out, unmasked frames in.
struct Client {
    s: TcpStream,
    buf: Vec<u8>,
    /// Pongs received (skipped by `recv`).
    pongs: usize,
}

#[derive(Debug, PartialEq)]
enum Got {
    Text(Value),
    Close(u16),
    Eof,
}

impl Client {
    /// Connects and sends an upgrade with these extra header lines; returns
    /// the client and the response status line.
    async fn upgrade(port: u16, headers: &str) -> (Self, String) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let req = format!(
            "GET / HTTP/1.1\r\n{headers}Upgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
        );
        s.write_all(req.as_bytes()).await.unwrap();
        let mut buf = Vec::new();
        let mut c = [0u8; 4096];
        let end = loop {
            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break i + 4;
            }
            let n = s.read(&mut c).await.unwrap();
            if n == 0 {
                break buf.len();
            }
            buf.extend_from_slice(&c[..n]);
        };
        let status = String::from_utf8_lossy(&buf[..end])
            .lines()
            .next()
            .unwrap_or_default()
            .to_owned();
        let rest = buf.split_off(end.min(buf.len()));
        (
            Self {
                s,
                buf: rest,
                pongs: 0,
            },
            status,
        )
    }

    async fn good(port: u16) -> Self {
        let (c, status) = Self::upgrade(
            port,
            &format!("Host: 127.0.0.1:{port}\r\nOrigin: chrome-extension://{ID}\r\n"),
        )
        .await;
        assert!(status.contains("101"), "{status}");
        c
    }

    async fn send(&mut self, v: Value) {
        self.s
            .write_all(&ws::client_frame(
                true,
                Opcode::Text,
                v.to_string().as_bytes(),
            ))
            .await
            .unwrap();
    }

    async fn recv(&mut self) -> Got {
        loop {
            if let Some(h) = parse_header(&self.buf).unwrap() {
                let total = h.header_len + h.len as usize;
                if self.buf.len() >= total {
                    let payload: Vec<u8> = self.buf.drain(..total).skip(h.header_len).collect();
                    return match h.opcode {
                        Opcode::Text => Got::Text(serde_json::from_slice(&payload).unwrap()),
                        Opcode::Close => Got::Close(u16::from_be_bytes([payload[0], payload[1]])),
                        Opcode::Pong => {
                            self.pongs += 1;
                            continue;
                        }
                        _ => continue,
                    };
                }
            }
            let mut c = [0u8; 4096];
            let n = tokio::time::timeout(Duration::from_secs(5), self.s.read(&mut c))
                .await
                .unwrap()
                .unwrap();
            if n == 0 {
                return Got::Eof;
            }
            self.buf.extend_from_slice(&c[..n]);
        }
    }

    async fn text(&mut self) -> Value {
        match self.recv().await {
            Got::Text(v) => v,
            other => panic!("expected text, got {other:?}"),
        }
    }

    /// Runs the handshake with `secret`; returns `welcome` (or what came instead).
    async fn hello(&mut self, secret: &Secret, versions: Value) -> Got {
        let challenge = self.text().await;
        assert_eq!(challenge["type"], "challenge");
        let nonce = Nonce::from_hex(challenge["body"]["nonce"].as_str().unwrap(), "nonce").unwrap();
        let cn = Nonce::generate().unwrap();
        let mac = auth::client_mac(secret, &nonce, &cn);
        self.send(json!({"v":1,"id":1,"type":"hello","body":{"mac":mac,"client_nonce":cn.to_hex(),"versions":versions}}))
            .await;
        let got = self.recv().await;
        if let Got::Text(w) = &got {
            if w["type"] == "welcome" {
                assert_eq!(w["re"], 1);
                assert_eq!(
                    w["body"]["mac"],
                    auth::server_mac(secret, &nonce, &cn),
                    "HEXE proves itself"
                );
            }
        }
        got
    }

    async fn authed(port: u16) -> Self {
        let mut c = Self::good(port).await;
        assert!(
            matches!(c.hello(&secret(), json!([1])).await, Got::Text(w) if w["type"] == "welcome")
        );
        let status = c.text().await;
        assert_eq!(status["type"], "event.status");
        assert_eq!(status["body"]["project"], "demo");
        c
    }
}

#[tokio::test]
async fn binds_loopback_and_refuses_ids_that_are_not_ids() {
    let b = bridge().await;
    assert!(b.local_addr().ip().is_loopback());
    let bad = BridgeListener::start(
        BridgeConfig {
            secret: secret(),
            extension_id: "nope".into(),
        },
        Arc::new(Echo),
    )
    .await;
    assert!(bad.is_err());
}

#[tokio::test]
async fn gate_refuses_pages_and_rebinding_names_with_403() {
    let b = bridge().await;
    let port = b.local_addr().port();
    for headers in [
        format!("Host: 127.0.0.1:{port}\r\n"),
        format!("Host: 127.0.0.1:{port}\r\nOrigin: https://evil.example\r\n"),
        format!("Host: evil.example:{port}\r\nOrigin: chrome-extension://{ID}\r\n"),
        format!("Origin: chrome-extension://{ID}\r\n"),
    ] {
        let (_, status) = Client::upgrade(port, &headers).await;
        assert!(status.contains("403"), "{headers:?} → {status}");
    }
    assert_eq!(b.counters().refused_upgrade.load(Ordering::Relaxed), 4);
    assert_eq!(b.counters().sessions.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn wrong_mac_closes_4003() {
    let b = bridge().await;
    let mut c = Client::good(b.local_addr().port()).await;
    assert_eq!(
        c.hello(&Secret::from_bytes([8; 32]), json!([1])).await,
        Got::Close(close::UNAUTHORIZED)
    );
    assert!(!b.connected());
}

#[tokio::test]
async fn request_before_hello_closes_4003() {
    let b = bridge().await;
    let mut c = Client::good(b.local_addr().port()).await;
    c.text().await;
    c.send(json!({"v":1,"id":3,"type":"status"})).await;
    assert_eq!(c.text().await["body"]["code"], "unauthorized");
    assert_eq!(c.recv().await, Got::Close(close::UNAUTHORIZED));
}

#[tokio::test]
async fn no_common_version_closes_4001() {
    let b = bridge().await;
    let mut c = Client::good(b.local_addr().port()).await;
    let got = c.hello(&secret(), json!([2])).await;
    assert!(matches!(got, Got::Text(e) if e["body"]["code"] == "unsupported_version"));
    assert_eq!(c.recv().await, Got::Close(close::UNSUPPORTED_VERSION));
}

#[tokio::test]
async fn every_type_gets_a_reply() {
    let b = bridge().await;
    let mut c = Client::authed(b.local_addr().port()).await;
    assert!(b.connected());
    for (i, t) in RequestType::ALL.iter().enumerate() {
        let id = 100 + i as u64;
        c.send(json!({"v":1,"id":id,"type":t.as_str(),"body":{}}))
            .await;
        let r = c.text().await;
        assert_eq!(r["re"], id, "{}", t.as_str());
        match t {
            RequestType::Hello => assert_eq!(r["body"]["code"], "bad_body"),
            RequestType::Ping => assert!(r["body"]["t"].as_u64().unwrap() > 0),
            RequestType::ScopeCheck => assert_eq!(r["body"]["code"], "out_of_scope"),
            _ => assert_eq!(r["body"]["type"], t.as_str()),
        }
    }
    c.send(json!({"v":1,"id":2,"type":"nope","body":{}})).await;
    let r = c.text().await;
    assert_eq!(
        (r["re"].clone(), r["body"]["code"].clone()),
        (json!(2), json!("unsupported_type"))
    );
    assert_eq!(b.counters().errors.load(Ordering::Relaxed), 3);
}

#[tokio::test]
async fn a_new_session_replaces_the_old() {
    let b = bridge().await;
    let port = b.local_addr().port();
    let mut first = Client::authed(port).await;
    let mut second = Client::authed(port).await;
    assert_eq!(first.recv().await, Got::Close(close::GOING_AWAY));
    second.send(json!({"v":1,"id":5,"type":"ping"})).await;
    assert_eq!(second.text().await["re"], 5);
    assert!(b.connected());
    assert_eq!(b.counters().sessions.load(Ordering::Relaxed), 2);
}

#[tokio::test]
async fn pushes_reach_the_session_and_shutdown_says_goodbye() {
    let b = bridge().await;
    let mut c = Client::authed(b.local_addr().port()).await;
    b.push("event.intercept", json!({"on": true, "pending": 2}));
    let p = c.text().await;
    assert_eq!(p["type"], "event.intercept");
    assert!(p.get("re").is_none());
    b.shutdown().await;
    assert_eq!(c.text().await["type"], "event.closing");
    assert_eq!(c.recv().await, Got::Close(close::GOING_AWAY));
}

#[tokio::test]
async fn over_the_rate_is_refused_not_dropped() {
    let b = bridge().await;
    let mut c = Client::authed(b.local_addr().port()).await;
    let n = RATE_PER_SEC as u64 + 10;
    for id in 1..=n {
        c.send(json!({"v":1,"id":id,"type":"ping"})).await;
    }
    let mut limited = 0;
    for id in 1..=n {
        let r = c.text().await;
        assert_eq!(r["re"], id);
        if r["body"]["code"] == "rate_limited" {
            limited += 1;
        }
    }
    assert!(limited >= 10, "{limited}");
}

#[tokio::test]
async fn a_dropped_client_frees_the_slot() {
    let b = bridge().await;
    let c = Client::authed(b.local_addr().port()).await;
    drop(c);
    for _ in 0..crate::test_clock::polls(20) {
        if !b.connected() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("session still live after the client went away");
}

/// Drives [`handshake`] over an in-memory stream; `client` acts on the raw
/// client side after reading the challenge nonce.
async fn handshake_with<F, Fut>(client: F) -> Result<(), AuthFail>
where
    F: FnOnce(tokio::io::DuplexStream, Nonce) -> Fut,
    Fut: std::future::Future<Output = tokio::io::DuplexStream>,
{
    let (mut c, s) = tokio::io::duplex(64 * 1024);
    let (r, w) = tokio::io::split(s);
    let (mut reader, mut writer) = (TextReader::new(r), TextWriter::new(w));
    let (shared, key) = (Shared::default(), secret());
    let server = handshake(
        &mut reader,
        &mut writer,
        &key,
        &shared,
        Duration::from_millis(200),
    );
    let client = async move {
        let mut buf = vec![0u8; 4096];
        let n = c.read(&mut buf).await.unwrap();
        let h = parse_header(&buf[..n]).unwrap().unwrap();
        let v: Value =
            serde_json::from_slice(&buf[h.header_len..h.header_len + h.len as usize]).unwrap();
        let nonce = Nonce::from_hex(v["body"]["nonce"].as_str().unwrap(), "nonce").unwrap();
        client(c, nonce).await
    };
    let (got, _keep) = tokio::join!(server, client);
    got
}

async fn send_hello(mut c: tokio::io::DuplexStream, body: Value) -> tokio::io::DuplexStream {
    let hello = json!({"v":1,"id":1,"type":"hello","body":body});
    c.write_all(&ws::client_frame(
        true,
        Opcode::Text,
        hello.to_string().as_bytes(),
    ))
    .await
    .unwrap();
    c
}

#[tokio::test]
async fn one_deadline_for_the_whole_handshake() {
    let got = handshake_with(|c, _| async move { c }).await;
    assert_eq!(got, Err(AuthFail::Close(close::UNAUTHORIZED, "no hello")));
}

#[tokio::test]
async fn a_ping_before_hello_is_refused_not_answered() {
    let got = handshake_with(|mut c, _| async move {
        c.write_all(&ws::client_frame(true, Opcode::Ping, b"keep me"))
            .await
            .unwrap();
        c
    })
    .await;
    assert_eq!(
        got,
        Err(AuthFail::Close(close::UNAUTHORIZED, "hello first"))
    );
}

#[tokio::test]
async fn a_reflected_nonce_or_bad_client_nonce_fails() {
    let got = handshake_with(|c, nonce| async move {
        let mac = auth::client_mac(&secret(), &nonce, &nonce);
        send_hello(
            c,
            json!({"mac": mac, "client_nonce": nonce.to_hex(), "versions": [1]}),
        )
        .await
    })
    .await;
    assert_eq!(got, Err(AuthFail::Close(close::UNAUTHORIZED, "bad mac")));
    let got = handshake_with(|c, _| async move {
        send_hello(
            c,
            json!({"mac": "00", "client_nonce": "xyz", "versions": [1]}),
        )
        .await
    })
    .await;
    assert_eq!(
        got,
        Err(AuthFail::Close(close::UNAUTHORIZED, "bad client nonce"))
    );
}

#[tokio::test]
async fn unauthenticated_connections_are_capped() {
    let b = bridge().await;
    let port = b.local_addr().port();
    let mut waiting = Vec::new();
    for _ in 0..MAX_PENDING {
        waiting.push(Client::good(port).await);
    }
    // One more: accepted by TCP, but not upgraded while all permits are held.
    let extra = tokio::spawn(Client::good(port));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !extra.is_finished(),
        "a ninth handshake ran while eight were pending"
    );
    drop(waiting.pop());
    let mut c = tokio::time::timeout(Duration::from_secs(5), extra)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(c.text().await["type"], "challenge");
}

#[tokio::test]
async fn a_handshake_finished_after_shutdown_never_goes_live() {
    let b = bridge().await;
    let mut c = Client::good(b.local_addr().port()).await;
    b.shutdown().await;
    assert_eq!(
        c.hello(&secret(), json!([1])).await,
        Got::Close(close::GOING_AWAY)
    );
}

/// BX1 follow-up: before `welcome` a message is capped at 4 KiB (a pre-auth
/// peer cannot make HEXE buffer a whole MiB); after it, the full size holds.
#[tokio::test]
async fn before_welcome_a_message_is_capped_at_4_kib() {
    let b = bridge().await;
    let mut c = Client::good(b.local_addr().port()).await;
    assert_eq!(c.text().await["type"], "challenge");
    let pad = "x".repeat(ws::MAX_PRE_AUTH_MESSAGE);
    c.send(json!({"v":1,"id":1,"type":"hello","body":{"pad": pad}}))
        .await;
    assert_eq!(c.recv().await, Got::Close(close::TOO_BIG));
    // Authenticated, an 8 KiB request is fine.
    let mut c = Client::authed(b.local_addr().port()).await;
    let pad = "x".repeat(2 * ws::MAX_PRE_AUTH_MESSAGE);
    c.send(json!({"v":1,"id":2,"type":"status","body":{"pad": pad}}))
        .await;
    assert_eq!(c.text().await["re"], 2);
}

/// A handler whose status never comes.
struct Stuck;

impl Handler for Stuck {
    async fn status(&self) -> Value {
        tokio::time::sleep(Duration::from_secs(60)).await;
        json!({})
    }

    async fn handle(&self, _req: Request) -> Result<Answer, Failure> {
        Err(Failure::new(ErrorCode::Internal, "stuck"))
    }
}

/// BX1 follow-up: a status that does not come within its budget closes the
/// session with 1011 instead of holding it (and its slot) silently.
#[tokio::test]
async fn a_stuck_status_closes_1011() {
    let b = BridgeListener::start(
        BridgeConfig {
            secret: secret(),
            extension_id: ID.into(),
        },
        Arc::new(Stuck),
    )
    .await
    .unwrap();
    let mut c = Client::good(b.local_addr().port()).await;
    assert!(matches!(c.hello(&secret(), json!([1])).await, Got::Text(w) if w["type"] == "welcome"));
    assert_eq!(c.recv().await, Got::Close(INTERNAL_ERROR));
    assert!(!b.connected());
}

/// A handler that records whether it was asked for anything.
#[derive(Default)]
struct Watch(std::sync::atomic::AtomicBool);

impl Handler for Arc<Watch> {
    async fn status(&self) -> Value {
        self.0.store(true, Ordering::SeqCst);
        json!({})
    }

    async fn handle(&self, _req: Request) -> Result<Answer, Failure> {
        self.0.store(true, Ordering::SeqCst);
        Err(Failure::new(ErrorCode::Internal, "no"))
    }
}

/// BX1 follow-up: a session whose handshake passed its own closed check but
/// reaches `serve` after a shutdown is closed with 1001 and never goes live
/// or reaches the handler.
#[tokio::test]
async fn serve_after_shutdown_never_goes_live() {
    let (mut c, s) = tokio::io::duplex(64 * 1024);
    let (r, w) = tokio::io::split(s);
    let shared = Shared::default();
    shared.closed.store(true, Ordering::Relaxed);
    let watch = Arc::new(Watch::default());
    let counters = BridgeCounters::default();
    serve(
        TextReader::new(r),
        TextWriter::new(w),
        Arc::new(watch.clone()),
        &shared,
        &counters,
    )
    .await;
    let mut buf = vec![0u8; 256];
    let n = c.read(&mut buf).await.unwrap();
    let h = parse_header(&buf[..n]).unwrap().unwrap();
    assert_eq!(h.opcode, Opcode::Close);
    let code = u16::from_be_bytes([buf[h.header_len], buf[h.header_len + 1]]);
    assert_eq!(code, close::GOING_AWAY);
    assert!(shared.live.lock().unwrap().is_none());
    assert_eq!(counters.sessions.load(Ordering::Relaxed), 0);
    assert!(
        !watch.0.load(Ordering::SeqCst),
        "the handler was never asked"
    );
}

/// BX1 follow-up: pings count toward the rate; a flood gets at most the
/// rate's worth of pongs, and the request after it is `rate_limited`.
#[tokio::test]
async fn pings_count_toward_the_rate() {
    let b = bridge().await;
    let mut c = Client::authed(b.local_addr().port()).await;
    let n = RATE_PER_SEC as usize + 20;
    let mut flood = Vec::new();
    for _ in 0..n {
        flood.extend(ws::client_frame(true, Opcode::Ping, b"p"));
    }
    c.s.write_all(&flood).await.unwrap();
    c.send(json!({"v":1,"id":9,"type":"ping"})).await;
    let r = c.text().await;
    assert_eq!(r["re"], 9);
    assert_eq!(r["body"]["code"], "rate_limited");
    assert!(c.pongs <= RATE_PER_SEC as usize, "{} pongs", c.pongs);
    assert!(c.pongs >= 1);
}

/// BX4: a `Pusher` kept after the listener was handed away reaches the
/// live session, and does nothing once the listener is gone.
#[tokio::test]
async fn a_pusher_reaches_the_session_until_the_listener_goes() {
    let b = bridge().await;
    let pusher = b.pusher();
    let mut c = Client::authed(b.local_addr().port()).await;
    pusher.push(
        "event.scope_decision",
        json!({"host": "shop.example", "accepted": true}),
    );
    let p = c.text().await;
    assert_eq!(p["type"], "event.scope_decision");
    assert_eq!(p["body"]["accepted"], true);
    b.shutdown().await;
    // Gone: a late decision is dropped, never a panic.
    pusher.push("event.scope_decision", json!({}));
    assert_eq!(c.text().await["type"], "event.closing");
}

/// Records the messages of the events it sees.
#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<String>>>);

struct Message<'a>(&'a mut String);

impl tracing::field::Visit for Message<'_> {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            *self.0 = format!("{value:?}");
        }
    }
}

impl tracing::Subscriber for Lines {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        let mut m = String::new();
        event.record(&mut Message(&mut m));
        self.0.lock().unwrap().push(m);
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

/// QA-2963: a session that connects leaves one line in HEXE's log.
#[tokio::test]
async fn a_connected_session_is_logged() {
    // A second dispatcher keeps callsite interest from being cached as
    // "never" by a test thread with no subscriber (see `creds_tests`).
    static PIN: std::sync::OnceLock<tracing::Dispatch> = std::sync::OnceLock::new();
    PIN.get_or_init(|| tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default()));
    let lines = Lines::default();
    let _guard = tracing::subscriber::set_default(lines.clone());
    let b = bridge().await;
    let mut c = Client::authed(b.local_addr().port()).await;
    c.send(json!({"v":1,"id":5,"type":"ping"})).await;
    assert_eq!(c.text().await["re"], 5);
    let got = lines.0.lock().unwrap().clone();
    assert!(
        got.iter()
            .any(|l| l.contains("Hexglass bridge: session connected")),
        "{got:?}"
    );
}
