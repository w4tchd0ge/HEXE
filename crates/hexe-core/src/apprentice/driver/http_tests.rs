//! The real transport against a loopback mock endpoint that speaks scripted
//! HTTP/1.1 and counts connections (design note §8.1).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io;
use std::net::IpAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use super::*;
use crate::apprentice::driver::convo::Ask;
use crate::apprentice::driver::endpoint::{OwnKind, OwnListener, SystemResolver};
use crate::apprentice::driver::run::{self, Ending, RunConfig, Stop};
use crate::apprentice::handoff::{HandoffKind, Payload};
use crate::apprentice::test_support::MockTools;
use crate::apprentice::tier::Tier;

// ---------------------------------------------------------------------------
// Mock endpoint
// ---------------------------------------------------------------------------

/// What the mock does on one connection.
#[derive(Clone)]
enum Reply {
    /// Writes these bytes, then closes.
    Bytes(Vec<u8>),
    /// Writes these bytes, then waits for the peer to close (records when).
    Hold(Vec<u8>),
    /// Reads the request and says nothing.
    Silent,
}

struct Mock {
    addr: SocketAddr,
    conns: Arc<AtomicUsize>,
    requests: Arc<Mutex<Vec<Vec<u8>>>>,
    eof: Arc<Mutex<Option<Instant>>>,
}

impl Mock {
    async fn start(replies: Vec<Reply>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let conns = Arc::new(AtomicUsize::new(0));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let eof = Arc::new(Mutex::new(None));
        let (c, r, e) = (conns.clone(), requests.clone(), eof.clone());
        tokio::spawn(async move {
            while let Ok((s, _)) = listener.accept().await {
                let n = c.fetch_add(1, Ordering::SeqCst);
                let reply = replies
                    .get(n)
                    .or(replies.last())
                    .cloned()
                    .unwrap_or(Reply::Silent);
                let (r, e) = (r.clone(), e.clone());
                tokio::spawn(serve(s, reply, r, e));
            }
        });
        Self {
            addr,
            conns,
            requests,
            eof,
        }
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.addr.port())
    }

    fn conns(&self) -> usize {
        self.conns.load(Ordering::SeqCst)
    }

    fn request(&self, i: usize) -> String {
        String::from_utf8_lossy(self.requests.lock().unwrap().get(i).unwrap()).into_owned()
    }
}

async fn serve(
    mut s: TcpStream,
    reply: Reply,
    requests: Arc<Mutex<Vec<Vec<u8>>>>,
    eof: Arc<Mutex<Option<Instant>>>,
) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        match s.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_ascii_lowercase();
    let len: usize = head
        .lines()
        .find_map(|l| l.strip_prefix("content-length:"))
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0);
    while buf.len() < head_end + len {
        match s.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    requests.lock().unwrap().push(buf);
    match reply {
        Reply::Bytes(b) => {
            let _ = s.write_all(&b).await;
        }
        Reply::Hold(b) => {
            let _ = s.write_all(&b).await;
            loop {
                match s.read(&mut chunk).await {
                    Ok(0) | Err(_) => {
                        *eof.lock().unwrap() = Some(Instant::now());
                        return;
                    }
                    Ok(_) => {}
                }
            }
        }
        Reply::Silent => {
            let _ = s.read(&mut chunk).await;
            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    }
}

fn sse_reply(events: &[Value]) -> Reply {
    let mut body = String::new();
    for e in events {
        body.push_str(&format!("data: {e}\n\n"));
    }
    body.push_str("data: [DONE]\n\n");
    Reply::Bytes(
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .into_bytes(),
    )
}

fn status_reply(status: &str, extra: &str, body: &str) -> Reply {
    Reply::Bytes(
        format!(
            "HTTP/1.1 {status}\r\n{extra}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .into_bytes(),
    )
}

fn text(s: &str) -> Value {
    json!({ "choices": [{ "index": 0, "delta": { "content": s } }] })
}

fn finish() -> Value {
    json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": "stop" }] })
}

fn tool_call(name: &str, args: &str) -> Value {
    json!({ "choices": [{ "index": 0, "delta": { "tool_calls": [
        { "index": 0, "id": "c1", "function": { "name": name, "arguments": args } }
    ] }, "finish_reason": "tool_calls" }] })
}

/// A resolver stub returning fixed addresses (counts its calls).
struct Fixed(Vec<IpAddr>, AtomicUsize);

impl Resolver for Fixed {
    async fn resolve(&self, _host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
        self.1.fetch_add(1, Ordering::SeqCst);
        Ok(self.0.iter().map(|ip| SocketAddr::new(*ip, port)).collect())
    }
}

impl Resolver for &Fixed {
    async fn resolve(&self, host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
        (**self).resolve(host, port).await
    }
}

fn transport_with<R: Resolver>(
    url: &str,
    policy: Policy,
    key: Option<&str>,
    cancel: CancellationToken,
    resolver: R,
) -> HttpTransport<R> {
    HttpTransport::new(
        HttpTransportConfig {
            client: model_client(None, Duration::from_secs(2)).unwrap(),
            endpoint: Endpoint::parse(url).unwrap(),
            policy,
            key: key.map(Secret::new),
            cancel,
            head_timeout: Duration::from_secs(2),
            idle_timeout: Duration::from_secs(2),
            max_body: run::MAX_ROUND_BYTES,
        },
        resolver,
    )
}

fn transport(
    url: &str,
    key: Option<&str>,
    cancel: CancellationToken,
) -> HttpTransport<SystemResolver> {
    transport_with(url, Policy::default(), key, cancel, SystemResolver)
}

fn cfg(scrub: &[&str]) -> RunConfig {
    let mut c = RunConfig::new(
        "qwen-test",
        Tier::ReadOnly,
        "127.0.0.1:1",
        "/v1/chat/completions",
    );
    c.idle_timeout = Duration::from_secs(1);
    c.answer_timeout = Duration::from_secs(5);
    c.scrub = scrub.iter().map(|s| (*s).to_owned()).collect();
    c
}

async fn answer<R: Resolver>(t: &HttpTransport<R>, c: &RunConfig) -> run::Outcome {
    let tools = MockTools::default();
    let ask = Ask {
        prompt: "hi".into(),
        ..Ask::default()
    };
    run::run(&tools, t, c, &[], &ask, &CancellationToken::new(), |_| {}).await
}

fn stop(o: &run::Outcome) -> Stop {
    match &o.ending {
        Ending::Stopped(s) => s.clone(),
        Ending::Done => panic!("done: {o:?}"),
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_tool_round_trip_over_the_wire_carries_the_key_to_the_endpoint_only() {
    let mock = Mock::start(vec![
        sse_reply(&[tool_call(
            "cook_recipe",
            r#"{"name":"x","steps":[{"op":"url-encode"}]}"#,
        )]),
        sse_reply(&[text("Here it "), text("is."), finish()]),
    ])
    .await;
    let t = transport(
        &mock.url(),
        Some("sk-CANARY-1234567890"),
        CancellationToken::new(),
    );
    let tools = MockTools::default();
    let ask = Ask {
        prompt: "encode".into(),
        ..Ask::default()
    };
    let out = run::run(
        &tools,
        &t,
        &cfg(&[]),
        &[],
        &ask,
        &CancellationToken::new(),
        |_| {},
    )
    .await;
    assert_eq!(out.ending, Ending::Done, "{out:?}");
    assert_eq!(out.prose, "Here it is.");
    assert_eq!(mock.conns(), 2, "one fresh connection per round");
    for i in 0..2 {
        let req = mock.request(i);
        assert!(
            req.starts_with("POST /v1/chat/completions HTTP/1.1\r\n"),
            "{req}"
        );
        assert!(req.contains("Authorization: Bearer sk-CANARY-1234567890\r\n"));
        assert!(req.contains("Connection: close\r\n"));
    }
    // The key is in no message the model got.
    assert!(!mock
        .request(1)
        .split("\r\n\r\n")
        .nth(1)
        .unwrap()
        .contains("CANARY"));
    let dialled = t.dialled().lock().unwrap().clone();
    assert_eq!(dialled, vec![mock.addr, mock.addr]);
    let kinds: Vec<_> = tools.handoffs.snapshot().iter().map(|h| h.kind()).collect();
    assert_eq!(kinds, vec![HandoffKind::Recipe]);
}

#[tokio::test]
async fn no_key_means_no_authorization_header() {
    let mock = Mock::start(vec![sse_reply(&[text("ok"), finish()])]).await;
    let t = transport(&mock.url(), None, CancellationToken::new());
    let out = answer(&t, &cfg(&[])).await;
    assert_eq!(out.ending, Ending::Done);
    assert!(!mock.request(0).contains("Authorization"));
}

/// QA-1742: a key holding CR/LF (or another control byte) would split the
/// request head — an injected header or a truncated head. It is refused
/// before any socket opens, and the refusal does not echo the key.
#[tokio::test]
async fn a_key_with_a_line_break_is_refused_before_any_socket() {
    for key in [
        "sk-CANARY\r\nX-Injected: 1",
        "sk-CANARY\n",
        "sk-CANARY\u{7f}",
        "sk-CANÄRY",
    ] {
        let mock = Mock::start(vec![sse_reply(&[text("ok"), finish()])]).await;
        let t = transport(&mock.url(), Some(key), CancellationToken::new());
        let out = answer(&t, &cfg(&[key])).await;
        let s = stop(&out);
        assert!(
            matches!(&s, Stop::Refused(m) if m.contains("API key") && !m.contains("CANARY")),
            "{key:?}: {s:?}"
        );
        assert_eq!(mock.conns(), 0, "{key:?}: no socket");
        assert!(t.dialled().lock().unwrap().is_empty());
    }
    // A plain token (and inner spaces some servers use) still goes out.
    let mock = Mock::start(vec![sse_reply(&[text("ok"), finish()])]).await;
    let t = transport(&mock.url(), Some("sk-ok_123.abc"), CancellationToken::new());
    assert_eq!(answer(&t, &cfg(&[])).await.ending, Ending::Done);
    assert!(mock
        .request(0)
        .contains("Authorization: Bearer sk-ok_123.abc\r\n"));
}

/// A predicate on how an answer stopped.
type Check = Box<dyn Fn(&Stop) -> bool>;

#[tokio::test]
async fn http_errors_redirects_and_echoed_keys() {
    let key = "sk-CANARY-1234567890";
    let (sink, sink_hits) = {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let a = l.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        tokio::spawn(async move {
            while let Ok(_s) = l.accept().await {
                h.fetch_add(1, Ordering::SeqCst);
            }
        });
        (a, hits)
    };
    let location = format!(
        "Location: http://127.0.0.1:{}/v1/chat/completions\r\n",
        sink.port()
    );
    let cases: Vec<(Reply, Check)> = vec![
        (
            status_reply("401 Unauthorized", "", "{}"),
            Box::new(|s| *s == Stop::Auth(401)),
        ),
        (
            status_reply("403 Forbidden", "", "{}"),
            Box::new(|s| *s == Stop::Auth(403)),
        ),
        (
            status_reply("404 Not Found", "", "{}"),
            Box::new(|s| matches!(s, Stop::NotFound { .. })),
        ),
        (
            status_reply("302 Found", &location, ""),
            Box::new(|s| *s == Stop::Redirect(302)),
        ),
        (
            status_reply(
                "500 Internal Server Error",
                "",
                &format!(r#"{{"error":{{"message":"bad key {key} rejected"}}}}"#),
            ),
            Box::new(
                |s| matches!(s, Stop::Http { status: 500, message } if !message.contains("CANARY") && message.contains("•••")),
            ),
        ),
    ];
    for (reply, want) in cases {
        let mock = Mock::start(vec![reply]).await;
        let t = transport(&mock.url(), Some(key), CancellationToken::new());
        let out = answer(&t, &cfg(&[key])).await;
        let s = stop(&out);
        assert!(want(&s), "{s:?}");
        assert!(!s.message().contains("CANARY"));
        assert_eq!(mock.conns(), 1);
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        sink_hits.load(Ordering::SeqCst),
        0,
        "a redirect is never followed"
    );
}

#[tokio::test]
async fn endpoint_down_slow_and_idle() {
    // Down: a port nothing listens on, and held for the whole test: bound but not
    // listening, so connecting is refused and no other test can get it.
    let held = tokio::net::TcpSocket::new_v4().unwrap();
    held.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let free = held.local_addr().unwrap().port();
    let t = transport(
        &format!("http://127.0.0.1:{free}/v1"),
        None,
        CancellationToken::new(),
    );
    let s = stop(&answer(&t, &cfg(&[])).await);
    assert!(
        matches!(&s, Stop::Unreachable { reason, .. } if reason == "connection refused"),
        "{s:?}"
    );
    assert!(s
        .message()
        .contains("is not reachable · connection refused"));

    // Slow: no first byte.
    let mock = Mock::start(vec![Reply::Silent]).await;
    let mut t = transport(&mock.url(), None, CancellationToken::new());
    t.cfg.head_timeout = Duration::from_millis(300);
    assert_eq!(stop(&answer(&t, &cfg(&[])).await), Stop::Slow);

    // Idle: a head and one event, then nothing.
    let head =
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n";
    let ev = format!("data: {}\n\n", text("hal"));
    let chunk = format!("{head}{:x}\r\n{ev}\r\n", ev.len());
    let mock = Mock::start(vec![Reply::Hold(chunk.into_bytes())]).await;
    let t = transport(&mock.url(), None, CancellationToken::new());
    let out = answer(&t, &cfg(&[])).await;
    assert_eq!(stop(&out), Stop::Slow);
    assert!(out.incomplete);
}

/// The 100 ms are the promise. A loaded machine can delay the mock's own
/// thread by more, so a slow round is measured again; a stop that is really
/// slower misses every time.
#[tokio::test]
async fn stop_closes_the_socket_within_100_ms() {
    let mut rounds = Vec::new();
    for _ in 0..10 {
        let took = stop_to_eof().await;
        if took < Duration::from_millis(100) {
            return;
        }
        rounds.push(took);
    }
    panic!("the socket closed too late every time: {rounds:?}");
}

/// Stops an answer that streams; how long until the server saw the close.
async fn stop_to_eof() -> Duration {
    let head =
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n";
    let ev = format!("data: {}\n\n", text("thinking"));
    let chunk = format!("{head}{:x}\r\n{ev}\r\n", ev.len());
    let mock = Mock::start(vec![Reply::Hold(chunk.into_bytes())]).await;
    let cancel = CancellationToken::new();
    let t = transport(&mock.url(), None, cancel.clone());
    let tools = MockTools::default();
    let ask = Ask {
        prompt: "hi".into(),
        ..Ask::default()
    };
    let c = cfg(&[]);
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut tx = Some(tx);
    let run = run::run(&tools, &t, &c, &[], &ask, &cancel, |ev| {
        if matches!(ev, run::DriverEvent::Text(_)) {
            if let Some(tx) = tx.take() {
                let _ = tx.send(());
            }
        }
    });
    let stopper = async {
        rx.await.unwrap();
        let at = Instant::now();
        cancel.cancel();
        at
    };
    let (out, at) = tokio::join!(run, stopper);
    assert_eq!(stop(&out), Stop::ByUser);
    let deadline = Instant::now() + Duration::from_secs(20);
    while mock.eof.lock().unwrap().is_none() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let closed = mock.eof.lock().unwrap().expect("the mock saw EOF");
    closed.duration_since(at)
}

#[tokio::test]
async fn remote_and_plaintext_endpoints_are_refused_before_any_socket() {
    let resolver = Fixed(vec!["127.0.0.1".parse().unwrap()], AtomicUsize::new(0));
    for url in [
        "http://10.0.0.5:11434/v1",
        "http://example.com/v1",
        "http://0.0.0.0:1",
        "http://2130706433",
        "http://foo.localhost",
    ] {
        let t = transport_with(
            url,
            Policy::default(),
            None,
            CancellationToken::new(),
            &resolver,
        );
        let s = stop(&answer(&t, &cfg(&[])).await);
        assert!(
            matches!(&s, Stop::Refused(m) if m.contains("not loopback")),
            "{url}: {s:?}"
        );
        assert!(t.dialled().lock().unwrap().is_empty());
    }
    assert_eq!(
        resolver.1.load(Ordering::SeqCst),
        0,
        "a remote name is never resolved"
    );
    // Plain http to a remote host needs its own key, even with allow_remote.
    let allow = Policy {
        allow_remote: true,
        ..Policy::default()
    };
    let t = transport_with(
        "http://10.0.0.5:11434/v1",
        allow,
        None,
        CancellationToken::new(),
        &resolver,
    );
    let s = stop(&answer(&t, &cfg(&[])).await);
    assert!(
        matches!(&s, Stop::Refused(m) if m.contains("plain http")),
        "{s:?}"
    );
    assert!(t.dialled().lock().unwrap().is_empty());
}

#[tokio::test]
async fn rebinding_and_own_listeners_are_refused() {
    let mock = Mock::start(vec![sse_reply(&[text("x"), finish()])]).await;
    let port = mock.addr.port();
    let rebound = Fixed(
        vec!["127.0.0.1".parse().unwrap(), "10.0.0.5".parse().unwrap()],
        AtomicUsize::new(0),
    );
    let t = transport_with(
        &format!("http://localhost:{port}/v1"),
        Policy::default(),
        None,
        CancellationToken::new(),
        &rebound,
    );
    let s = stop(&answer(&t, &cfg(&[])).await);
    assert!(
        matches!(&s, Stop::Refused(m) if m.contains("localhost resolved to 10.0.0.5")),
        "{s:?}"
    );
    let own = Policy {
        own: vec![OwnListener {
            addr: mock.addr,
            kind: OwnKind::Proxy,
        }],
        ..Policy::default()
    };
    let t = transport_with(
        &mock.url(),
        own,
        None,
        CancellationToken::new(),
        SystemResolver,
    );
    let s = stop(&answer(&t, &cfg(&[])).await);
    assert!(
        matches!(&s, Stop::Refused(m) if m.contains("own proxy listener")),
        "{s:?}"
    );
    assert_eq!(mock.conns(), 0);
}

#[test]
fn ca_files_are_checked() {
    assert_eq!(
        model_client(Some(b"not a pem"), Duration::from_secs(1)).err(),
        Some(ClientError::BadCa)
    );
    let big = vec![b'a'; MAX_CA_FILE + 1];
    assert_eq!(
        model_client(Some(&big), Duration::from_secs(1)).err(),
        Some(ClientError::CaTooLarge)
    );
    assert!(model_client(None, Duration::from_secs(1)).is_ok());
}

#[tokio::test]
async fn a_recipe_card_from_the_wire_names_the_slug_not_a_path() {
    let mock = Mock::start(vec![
        sse_reply(&[tool_call(
            "cook_recipe",
            r#"{"name":"../../.ssh/authorized_keys","steps":[{"op":"url-encode"}]}"#,
        )]),
        sse_reply(&[text("done"), finish()]),
    ])
    .await;
    let t = transport(&mock.url(), None, CancellationToken::new());
    let tools = MockTools::default();
    let ask = Ask {
        prompt: "x".into(),
        ..Ask::default()
    };
    run::run(
        &tools,
        &t,
        &cfg(&[]),
        &[],
        &ask,
        &CancellationToken::new(),
        |_| {},
    )
    .await;
    let snap = tools.handoffs.snapshot();
    let Payload::Recipe(card) = &snap[0].payload else {
        panic!("recipe");
    };
    let plan_name = crate::recipe::slug(&card.name);
    assert!(
        !plan_name.contains('/') && !plan_name.contains(".."),
        "{plan_name}"
    );
}

/// QA-1748: the keyed request is copied exactly once out of its wiped
/// build buffer, into an allocation the message owns without a further copy,
/// and that allocation is wiped once the send is done.
#[test]
fn the_keyed_request_lives_in_one_wiped_buffer() {
    let head = b"POST /v1 HTTP/1.1\r\nAuthorization: Bearer sk-QA1748\r\n\r\n".to_vec();
    // `Bytes::from` a full `Vec` keeps its allocation (no hidden copy).
    let mut exact = Vec::with_capacity(head.len());
    exact.extend_from_slice(&head);
    let ptr = exact.as_ptr();
    let m = HttpMessage::request(exact);
    assert_eq!(m.raw().as_ptr(), ptr, "the message owns that buffer");
    assert!(wipe_message(m));
    // Through the transport's own helper.
    let m = keyed_message(Zeroizing::new(head));
    assert!(m.as_bytes().ends_with(b"sk-QA1748\r\n\r\n"));
    let shared = m.clone();
    assert!(!wipe_message(m), "a shared buffer is reported, not faked");
    assert!(wipe_message(shared));
}

/// Playtest #9 (QA-2323): Settings' Test connection lists the server's
/// models over the same checked path: `GET <prefix>/models`, the key only
/// to the endpoint, both reply shapes read, a server without `/models`
/// answers its status and no ids, a refused endpoint never dials.
#[tokio::test]
async fn list_models_reads_both_shapes_and_keeps_the_rules() {
    let mock = Mock::start(vec![
        status_reply(
            "200 OK",
            "",
            r#"{"object":"list","data":[{"id":"qwen2.5:7b"},{"id":"bad\u0007id"},{"id":"llama3"}]}"#,
        ),
        status_reply("200 OK", "", r#"{"models":[{"name":"mistral"}]}"#),
        status_reply("404 Not Found", "", r#"{"error":"no"}"#),
    ])
    .await;
    let t = transport(&mock.url(), Some("sk-test"), CancellationToken::new());
    let got = t.list_models().await.unwrap();
    assert_eq!(got.status, 200);
    assert_eq!(
        got.models,
        ["qwen2.5:7b", "llama3"],
        "a control char is skipped"
    );
    let req = mock.request(0);
    assert!(req.starts_with("GET /v1/models HTTP/1.1\r\n"), "{req}");
    assert!(req.contains("Authorization: Bearer sk-test\r\n"), "{req}");
    let t = transport(&mock.url(), None, CancellationToken::new());
    assert_eq!(t.list_models().await.unwrap().models, ["mistral"]);
    assert!(!mock.request(1).contains("Authorization"));
    let none = t.list_models().await;
    // The transport resolved once and keeps its connection rules: a third
    // fresh connection.
    let none = none.unwrap();
    assert_eq!((none.status, none.models.len()), (404, 0));
    assert_eq!(mock.conns(), 3);
    // A remote endpoint without consent is refused before any socket.
    let refused = transport(
        "http://203.0.113.9:11434/v1",
        None,
        CancellationToken::new(),
    );
    assert!(matches!(
        refused.list_models().await,
        Err(TransportError::Refused(_))
    ));
    assert!(refused.dialled().lock().unwrap().is_empty());
}

#[test]
fn parse_models_is_bounded_and_never_panics() {
    let many: Vec<_> = (0..100).map(|i| json!({ "id": format!("m{i}") })).collect();
    let body = json!({ "data": many }).to_string();
    assert_eq!(parse_models(body.as_bytes()).len(), MAX_MODELS);
    for junk in [
        &b""[..],
        b"[]",
        b"{\"data\":5}",
        b"\xff\xfe",
        b"{\"data\":[{\"id\":7}]}",
    ] {
        assert!(parse_models(junk).is_empty());
    }
    let long = json!({ "data": [{ "id": "x".repeat(MAX_MODEL_ID + 1) }] }).to_string();
    assert!(parse_models(long.as_bytes()).is_empty());
}

/// Playtest #8 (QA-2322) against a real local model, by hand only:
/// `HEXE_REAL_MODEL_URL=http://127.0.0.1:11434/v1 HEXE_REAL_MODEL=dsv4-abl
/// cargo test -p hexe-core --lib real_model_cooks -- --ignored --nocapture`.
/// Prints every `cook_recipe` call the model made and the cards HEXE built.
#[tokio::test]
#[ignore = "needs a local model (HEXE_REAL_MODEL_URL, HEXE_REAL_MODEL)"]
async fn real_model_cooks_a_recipe() {
    use crate::apprentice::tools::{
        AddNoteArgs, CookRecipeArgs, EntitySummary, GetEntityArgs, HistoryDigest, InsertionSummary,
        ListPointsArgs, NoteReceipt, QueryHistoryArgs, RecipeShare,
    };
    use crate::apprentice::{ApprenticeTools, ToolError};
    struct Logged(MockTools);
    impl ApprenticeTools for Logged {
        async fn query_history(&self, a: QueryHistoryArgs) -> Result<HistoryDigest, ToolError> {
            self.0.query_history(a).await
        }
        async fn get_entity(&self, a: GetEntityArgs) -> Result<EntitySummary, ToolError> {
            self.0.get_entity(a).await
        }
        async fn list_insertion_points(
            &self,
            a: ListPointsArgs,
        ) -> Result<InsertionSummary, ToolError> {
            self.0.list_insertion_points(a).await
        }
        async fn add_note(&self, a: AddNoteArgs) -> Result<NoteReceipt, ToolError> {
            self.0.add_note(a).await
        }
        async fn cook_recipe(&self, a: CookRecipeArgs) -> Result<RecipeShare, ToolError> {
            eprintln!("MODEL SENT cook_recipe: {a:?}");
            let r = crate::apprentice::tools::cook_recipe(a);
            eprintln!("HEXE ANSWERED: {r:?}");
            r
        }
        fn handoffs(&self) -> Option<&crate::apprentice::handoff::HandoffLog> {
            Some(&self.0.handoffs)
        }
    }
    let Ok(url) = std::env::var("HEXE_REAL_MODEL_URL") else {
        return;
    };
    let model = std::env::var("HEXE_REAL_MODEL").unwrap_or_else(|_| "dsv4-abl".into());
    let ep = Endpoint::parse(&url).unwrap();
    let t = HttpTransport::new(
        HttpTransportConfig {
            client: model_client(None, Duration::from_secs(120)).unwrap(),
            endpoint: ep.clone(),
            policy: Policy::default(),
            key: None,
            cancel: CancellationToken::new(),
            head_timeout: Duration::from_secs(300),
            idle_timeout: Duration::from_secs(120),
            max_body: run::MAX_ROUND_BYTES,
        },
        SystemResolver,
    );
    let mut c = RunConfig::new(&model, Tier::ReadOnly, ep.label(), ep.chat_path());
    c.answer_timeout = Duration::from_secs(600);
    c.idle_timeout = Duration::from_secs(180);
    let tools = Logged(MockTools::default());
    let ask = Ask {
        prompt: "cook a recipe for url encoding the payload twice and then base32 encoding it"
            .into(),
        ..Ask::default()
    };
    let out = run::run(&tools, &t, &c, &[], &ask, &CancellationToken::new(), |_| {}).await;
    eprintln!("ENDING: {:?} rounds {}", out.ending, out.rounds);
    for line in &out.tool_lines {
        eprintln!("TOOL: {}", line.summary());
    }
    for h in tools.0.handoffs.snapshot().iter() {
        eprintln!("CARD: {:?} {:?}", h.kind(), h.state);
        if let Payload::Recipe(r) = &h.payload {
            let back = crate::recipe::share::decode_recipe(&r.share).unwrap();
            let ops: Vec<_> = back
                .operations
                .iter()
                .map(|o| (o.op.clone(), o.args.clone()))
                .collect();
            eprintln!("RECIPE: {ops:?}");
        }
        if let Payload::Refusal(r) = &h.payload {
            eprintln!("REFUSAL: {} | {:?} | {:?}", r.what, r.why, r.instead);
        }
    }
    eprintln!("PROSE: {}", out.prose);
}

/// QA-2400 against a real local model, by hand only: six recipe asks in one
/// thread with `context_exchanges = 6` (the default), each earlier exchange
/// replayed as HEXE replays it. Before the fix the model copied the replayed
/// `[tools: cook_recipe · ok]` marker and wrote a fake share string instead
/// of calling the tool. Prints `REAL TOOL CALLS: n/6`.
/// `HEXE_REAL_MODEL_URL=http://localhost:11434/v1 HEXE_REAL_MODEL=dsv4-abl
/// cargo test -p hexe-core --lib real_model_six_recipes -- --ignored --nocapture`.
#[tokio::test]
#[ignore = "needs a local model (HEXE_REAL_MODEL_URL, HEXE_REAL_MODEL)"]
async fn real_model_six_recipes_in_one_thread() {
    let Ok(url) = std::env::var("HEXE_REAL_MODEL_URL") else {
        return;
    };
    let model = std::env::var("HEXE_REAL_MODEL").unwrap_or_else(|_| "dsv4-abl".into());
    let ep = Endpoint::parse(&url).unwrap();
    let t = HttpTransport::new(
        HttpTransportConfig {
            client: model_client(None, Duration::from_secs(120)).unwrap(),
            endpoint: ep.clone(),
            policy: Policy::default(),
            key: None,
            cancel: CancellationToken::new(),
            head_timeout: Duration::from_secs(300),
            idle_timeout: Duration::from_secs(120),
            max_body: run::MAX_ROUND_BYTES,
        },
        SystemResolver,
    );
    let mut c = RunConfig::new(&model, Tier::ReadOnly, ep.label(), ep.chat_path());
    c.answer_timeout = Duration::from_secs(600);
    c.idle_timeout = Duration::from_secs(180);
    c.context_exchanges = 6;
    let asks = [
        "Make me a recipe that base64-encodes text.",
        "Make a recipe: hex encode, uppercase.",
        "sha256 of the input as lowercase hex",
        "base64 url-safe, no padding",
        "replace space with %20 and + with %2B only",
        "url-encode all characters, then base64",
    ];
    let tools = MockTools::default();
    let mut earlier = Vec::new();
    let mut real = 0;
    for (i, prompt) in asks.iter().enumerate() {
        let ask = Ask {
            prompt: (*prompt).into(),
            ..Ask::default()
        };
        let before = tools.handoffs.snapshot().len();
        let out = run::run(
            &tools,
            &t,
            &c,
            &earlier,
            &ask,
            &CancellationToken::new(),
            |_| {},
        )
        .await;
        let called = out.tool_lines.iter().any(|l| l.name == "cook_recipe");
        let cards = tools.handoffs.snapshot().len() - before;
        let fake = !called && out.prose.contains("hexe:transmutation:v1:");
        eprintln!(
            "ASK {}: {prompt:?} -> cook_recipe called: {called}, new cards: {cards}, fake share string in prose: {fake}, tools: {:?}",
            i + 1,
            out.tool_lines.iter().map(|l| l.summary()).collect::<Vec<_>>()
        );
        for h in tools.handoffs.snapshot().iter().skip(before) {
            if let Payload::Refusal(r) = &h.payload {
                eprintln!("  REFUSAL: {} | {:?}", r.what, r.why);
            }
        }
        if called {
            real += 1;
        }
        earlier.push(out.earlier(prompt));
    }
    eprintln!("REAL TOOL CALLS: {real}/{}", asks.len());
}
