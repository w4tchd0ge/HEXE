//! Recast groups (Q3) against in-process loopback origins: acceptance 6 of
//! Phase Q (three members cast as `sequence, one connection` record three
//! attempts in order on one connection, and a value captured from the
//! first response reaches the second request), mixed targets, the scope
//! check (all or nothing), a missing capture, failure, cancel and the race.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test helpers fail loudly

use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hexe_core::history::{HistoryQuery, HistoryStore, StoreOptions, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::net::h1::{self, BodyReader};
use hexe_core::net::io::{BoxIo, BufConn};
use hexe_core::net::{Client, ClientConfig, Scheme, Target};
use hexe_core::recast::{
    CaptureDef, CaptureWhere, GroupCastError, GroupId, GroupMode, RecastEngine, RecastEvent,
    RecastSet, TabId,
};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, Barrier};

/// The longest wait for an event: it only ends a hang.
const WAIT: Duration = Duration::from_secs(60);

/// What the origin saw: `(connection number, raw request)`.
type Seen = Arc<Mutex<Vec<(usize, Vec<u8>)>>>;

struct Origin {
    addr: SocketAddr,
    seen: Seen,
    conns: Arc<AtomicUsize>,
}

impl Origin {
    fn target(&self) -> Target {
        Target::new(Scheme::Http, "127.0.0.1", self.addr.port())
    }
    fn conns(&self) -> usize {
        self.conns.load(Ordering::SeqCst)
    }
    fn seen(&self) -> Vec<(usize, Vec<u8>)> {
        self.seen.lock().unwrap().clone()
    }
    fn lines(&self) -> Vec<(usize, String)> {
        self.seen()
            .into_iter()
            .map(|(c, raw)| {
                let text = String::from_utf8_lossy(&raw).into_owned();
                (c, text.lines().next().unwrap_or("").to_owned())
            })
            .collect()
    }
}

/// The demo login flow: `/login` sets a cookie and carries a CSRF token in a
/// hidden field; `/account` wants it back in `X-Csrf`; `/nocsrf` has none.
fn respond(req: &HttpMessage) -> Vec<u8> {
    let path = String::from_utf8_lossy(req.path().unwrap_or_default()).into_owned();
    let (status, extra, body) = match path.as_str() {
        "/login" => (
            "200 OK",
            "Set-Cookie: sid=s1; Path=/\r\n",
            "<form><input type=hidden name=csrf value=abc123></form>".to_owned(),
        ),
        // A fresh token and cookie per request (QA-1920; only one test
        // asks for it).
        "/token" => {
            static N: AtomicUsize = AtomicUsize::new(0);
            let n = N.fetch_add(1, Ordering::SeqCst) + 1;
            let cookie = if n == 1 {
                "Set-Cookie: sid=t1; Path=/\r\n"
            } else {
                "Set-Cookie: sid=t2; Path=/\r\n"
            };
            ("200 OK", cookie, format!("{{\"token\":\"TOK{n}\"}}"))
        }
        "/account" => {
            let ok = req.header_value("x-csrf") == Some(&b"abc123"[..]);
            if ok {
                ("200 OK", "", "account".to_owned())
            } else {
                ("403 Forbidden", "", "no token".to_owned())
            }
        }
        _ => ("200 OK", "", "ok".to_owned()),
    };
    format!(
        "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

async fn spawn_origin() -> Origin {
    spawn_gated_origin(1).await
}

/// [`spawn_origin`] that holds its answers until `width` requests are in: a
/// cast that wide ends only if no member waits for the answer to another.
async fn spawn_gated_origin(width: usize) -> Origin {
    let gate = Arc::new(Barrier::new(width));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let conns = Arc::new(AtomicUsize::new(0));
    let (seen2, conns2) = (seen.clone(), conns.clone());
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let n = conns2.fetch_add(1, Ordering::SeqCst) + 1;
            let (seen, gate) = (seen2.clone(), gate.clone());
            tokio::spawn(async move {
                let io: BoxIo = Box::new(tcp);
                let mut conn = BufConn::new(io, None);
                loop {
                    let Ok(head) = h1::read_head(&mut conn, 1 << 20, true).await else {
                        return;
                    };
                    let msg = HttpMessage::request(head.clone());
                    let Ok(framing) = h1::request_framing(&msg) else {
                        return;
                    };
                    let mut reader = BodyReader::new(framing, 1 << 20);
                    let Ok(body) = h1::read_body_limited(&mut conn, &mut reader, usize::MAX).await
                    else {
                        return;
                    };
                    let mut raw = head.to_vec();
                    raw.extend_from_slice(&body.raw);
                    seen.lock().unwrap().push((n, raw.clone()));
                    gate.wait().await;
                    let resp = respond(&HttpMessage::request(raw));
                    if conn.write_all(&resp).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    Origin { addr, seen, conns }
}

/// Accepts connections and never answers.
async fn spawn_silent() -> (SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let conns = Arc::new(AtomicUsize::new(0));
    let c2 = conns.clone();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((tcp, _)) = listener.accept().await {
            c2.fetch_add(1, Ordering::SeqCst);
            held.push(tcp);
        }
    });
    (addr, conns)
}

fn client() -> Client {
    Client::new(ClientConfig::default()).unwrap()
}

async fn store() -> HistoryStore {
    HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap()
}

/// A request the user wrote.
fn get(path: &str, extra: &str) -> HttpMessage {
    HttpMessage::request(
        format!("GET {path} HTTP/1.1\r\nHost: shop.test\r\n{extra}\r\n").into_bytes(),
    )
    .typed()
}

/// A group of `paths` (each `(path, extra headers, target)`), in order.
fn group_of(
    set: &mut RecastSet,
    members: &[(&str, &str, Target)],
    mode: GroupMode,
) -> (GroupId, Vec<TabId>) {
    let g = set.new_group(Some("login flow"), mode).unwrap();
    let tabs: Vec<TabId> = members
        .iter()
        .map(|(p, extra, t)| {
            let id = set.open_message(get(p, extra), t.clone());
            set.add_to_group(g, id).unwrap();
            id
        })
        .collect();
    (g, tabs)
}

fn csrf_capture() -> Vec<CaptureDef> {
    vec![CaptureDef::new(
        "csrf",
        CaptureWhere::Regex,
        "name=csrf value=([a-z0-9]+)",
    )]
}

/// Applies events to `set` until every one of `n` members reported; returns
/// the reports (not `Started`) in arrival order.
async fn drain(
    set: &mut RecastSet,
    rx: &mut mpsc::UnboundedReceiver<RecastEvent>,
    n: usize,
) -> Vec<RecastEvent> {
    let mut out = Vec::new();
    while out.len() < n {
        let ev = tokio::time::timeout(WAIT, rx.recv())
            .await
            .expect("event in time")
            .expect("channel open");
        set.apply(&ev);
        if !matches!(ev, RecastEvent::Started { .. }) {
            out.push(ev);
        }
    }
    out
}

fn yes(_: TabId, _: &Target, _: &HttpMessage) -> bool {
    true
}

/// QA-1845: the scope is checked again on each member's **rendered**
/// request. A captured value placed in the path moves member 2 outside a
/// path-limited scope its template passed: it and every later member stay
/// unsent, and the origin sees only member 1.
#[tokio::test]
async fn a_captured_value_that_moves_the_path_out_of_scope_stops_the_cast() {
    let o = spawn_origin().await;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let engine = RecastEngine::new(client()).with_events(tx);
    let mut set = RecastSet::new();
    let (g, tabs) = group_of(
        &mut set,
        &[
            ("/login", "", o.target()),
            ("/{{csrf}}/panel", "", o.target()),
            ("/search", "", o.target()),
        ],
        GroupMode::SequenceOneConnection,
    );
    set.set_captures(tabs[0], csrf_capture()).unwrap();
    // The scope: anything but a path under `/abc123`.
    let allow = |_: TabId, _: &Target, r: &HttpMessage| {
        !r.path().unwrap_or_default().starts_with(b"/abc123")
    };
    let h = engine.send_group(&mut set, g, tabs[0], allow).unwrap();
    let reports = drain(&mut set, &mut rx, 3).await;
    h.wait().await;
    assert!(matches!(reports[0], RecastEvent::Completed { .. }));
    match &reports[1] {
        RecastEvent::NotSent { tab, reason, .. } => {
            assert_eq!(*tab, tabs[1]);
            assert!(
                reason.starts_with("out of scope as rendered · GET http://127.0.0.1:"),
                "{reason}"
            );
            assert!(reason.ends_with("/abc123/panel"), "{reason}");
        }
        e => panic!("member 2 must not be sent: {e:?}"),
    }
    match &reports[2] {
        RecastEvent::NotSent { tab, reason, .. } => {
            assert_eq!(*tab, tabs[2]);
            assert_eq!(reason, "GET /{{csrf}}/panel is out of scope as rendered");
        }
        e => panic!("member 3 must not be sent: {e:?}"),
    }
    let lines = o.lines();
    assert_eq!(
        lines.len(),
        1,
        "only member 1 reached the origin: {lines:?}"
    );
    assert!(set.tab(tabs[1]).unwrap().history().is_empty());
}

/// QA-1845, race: every rendered request is gated before any leaves, so
/// one refusal sends none.
#[tokio::test]
async fn at_once_a_refused_rendered_member_sends_nothing() {
    let o = spawn_origin().await;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let engine = RecastEngine::new(client()).with_events(tx);
    let mut set = RecastSet::new();
    let (g, tabs) = group_of(
        &mut set,
        &[("/a", "", o.target()), ("/{{target.host}}", "", o.target())],
        GroupMode::AtOnce,
    );
    let allow = |_: TabId, _: &Target, r: &HttpMessage| {
        !r.path().unwrap_or_default().starts_with(b"/127.0.0.1")
    };
    let h = engine.send_group(&mut set, g, tabs[0], allow).unwrap();
    let _ = drain(&mut set, &mut rx, 2).await;
    h.wait().await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        o.conns(),
        0,
        "nothing leaves when one raced member is refused"
    );
}

/// Acceptance 6.
#[tokio::test]
async fn three_members_on_one_connection_record_three_attempts_and_pass_the_token() {
    let origin = spawn_origin().await;
    let history = store().await;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let engine = RecastEngine::new(client())
        .with_history(history.clone())
        .with_events(tx);
    let mut set = RecastSet::new();
    let t = origin.target();
    let (g, tabs) = group_of(
        &mut set,
        &[
            ("/login", "", t.clone()),
            ("/account", "X-Csrf: {{csrf}}\r\n", t.clone()),
            ("/search?q=x", "", t.clone()),
        ],
        GroupMode::SequenceOneConnection,
    );
    set.set_captures(tabs[0], csrf_capture()).unwrap();
    let handle = engine.send_group(&mut set, g, tabs[0], yes).unwrap();
    assert!(tabs.iter().all(|t| set.tab(*t).unwrap().is_sending()));
    let reports = drain(&mut set, &mut rx, 3).await;
    handle.wait().await;
    // Three attempts, in member order, one per tab.
    let order: Vec<TabId> = reports.iter().map(RecastEvent::tab).collect();
    assert_eq!(order, tabs);
    assert!(reports
        .iter()
        .all(|e| matches!(e, RecastEvent::Completed { .. })));
    for t in &tabs {
        assert_eq!(set.tab(*t).unwrap().history().len(), 1);
    }
    // The server saw them on one connection, in order, the token in /account.
    let lines = origin.lines();
    assert_eq!(
        lines,
        vec![
            (1, "GET /login HTTP/1.1".to_owned()),
            (1, "GET /account HTTP/1.1".to_owned()),
            (1, "GET /search?q=x HTTP/1.1".to_owned()),
        ]
    );
    assert_eq!(origin.conns(), 1);
    let account = String::from_utf8_lossy(&origin.seen()[1].1).into_owned();
    assert!(account.contains("X-Csrf: abc123\r\n"), "{account}");
    assert!(
        account.contains("Cookie: sid=s1"),
        "the jar is shared: {account}"
    );
    let acc = set.tab(tabs[1]).unwrap().last_item().unwrap();
    assert_eq!(
        acc.final_response().and_then(|r| r.status_code()),
        Some(200)
    );
    // The editor bytes keep the placeholder; the attempt holds what was sent.
    assert!(
        String::from_utf8_lossy(set.tab(tabs[1]).unwrap().draft().as_bytes()).contains("{{csrf}}")
    );
    assert!(String::from_utf8_lossy(acc.request.as_bytes()).contains("X-Csrf: abc123"));
    // Three history rows sharing one session id, each naming its member.
    let rows = history
        .query(HistoryQuery {
            sources: vec![ToolSource::Recast],
            limit: 10,
            ..HistoryQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(rows.len(), 3);
    let mut sessions = Vec::new();
    let mut origins = Vec::new();
    for r in &rows {
        sessions.push(r.session_id.clone().unwrap());
        origins.push(r.origin_ref.clone().unwrap());
        assert_eq!(r.parent_id, None);
    }
    assert!(sessions.windows(2).all(|w| w[0] == w[1]), "{sessions:?}");
    assert!(sessions[0].starts_with("recast-group:"));
    origins.sort();
    for t in &tabs {
        let want = format!("recast/group:{}/cast:1/member:{}", g.0, t.0);
        assert!(origins.contains(&want), "{origins:?} lacks {want}");
    }
}

#[tokio::test]
async fn a_mixed_target_group_reconnects_where_the_target_changes() {
    let a = spawn_origin().await;
    let b = spawn_origin().await;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let engine = RecastEngine::new(client()).with_events(tx);
    let mut set = RecastSet::new();
    let (g, tabs) = group_of(
        &mut set,
        &[
            ("/login", "", a.target()),
            ("/account", "X-Csrf: {{csrf}}\r\n", a.target()),
            ("/api", "X-Csrf: {{csrf}}\r\n", b.target()),
        ],
        GroupMode::SequenceOneConnection,
    );
    set.set_captures(tabs[0], csrf_capture()).unwrap();
    engine.send_group(&mut set, g, tabs[0], yes).unwrap();
    let reports = drain(&mut set, &mut rx, 3).await;
    assert!(reports
        .iter()
        .all(|e| matches!(e, RecastEvent::Completed { .. })));
    assert_eq!(a.conns(), 1, "/login and /account share one connection");
    assert_eq!(b.conns(), 1);
    let api = String::from_utf8_lossy(&b.seen()[0].1).into_owned();
    assert!(
        api.contains("X-Csrf: abc123"),
        "captures cross targets: {api}"
    );
}

#[tokio::test]
async fn separate_connections_open_one_per_member() {
    let o = spawn_origin().await;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let engine = RecastEngine::new(client()).with_events(tx);
    let mut set = RecastSet::new();
    let (g, tabs) = group_of(
        &mut set,
        &[
            ("/login", "", o.target()),
            ("/account", "X-Csrf: {{csrf}}\r\n", o.target()),
        ],
        GroupMode::SequenceSeparateConnections,
    );
    set.set_captures(tabs[0], csrf_capture()).unwrap();
    engine.send_group(&mut set, g, tabs[0], yes).unwrap();
    drain(&mut set, &mut rx, 2).await;
    assert_eq!(o.conns(), 2);
    let acc = set.tab(tabs[1]).unwrap().last_item().unwrap();
    assert_eq!(
        acc.final_response().and_then(|r| r.status_code()),
        Some(200)
    );
}

#[tokio::test]
async fn an_out_of_scope_member_means_nothing_is_sent_to_any() {
    let a = spawn_origin().await;
    let b = spawn_origin().await;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let engine = RecastEngine::new(client()).with_events(tx);
    let mut set = RecastSet::new();
    let (g, tabs) = group_of(
        &mut set,
        &[
            ("/login", "", a.target()),
            ("/account", "", b.target()),
            ("/search", "", a.target()),
        ],
        GroupMode::SequenceSeparateConnections,
    );
    let b_port = b.addr.port();
    let err = engine
        .send_group(&mut set, g, tabs[0], move |_, t, _| t.port != b_port)
        .unwrap_err();
    assert_eq!(err, GroupCastError::OutOfScope(vec!["GET /account".into()]));
    assert_eq!(err.to_string(), "1 item is out of scope · GET /account");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(a.conns() + b.conns(), 0, "zero requests to any member");
    assert!(tabs.iter().all(|t| !set.tab(*t).unwrap().is_sending()));
    assert!(rx.try_recv().is_err(), "no event: nothing started");
}

#[tokio::test]
async fn a_missing_capture_stops_before_the_next_member() {
    let o = spawn_origin().await;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let engine = RecastEngine::new(client()).with_events(tx);
    let mut set = RecastSet::new();
    let (g, tabs) = group_of(
        &mut set,
        &[
            ("/nocsrf", "", o.target()),
            ("/account", "X-Csrf: {{csrf}}\r\n", o.target()),
            ("/search", "", o.target()),
        ],
        GroupMode::SequenceOneConnection,
    );
    set.set_captures(tabs[0], csrf_capture()).unwrap();
    engine.send_group(&mut set, g, tabs[0], yes).unwrap();
    let reports = drain(&mut set, &mut rx, 3).await;
    assert!(matches!(reports[0], RecastEvent::Completed { .. }));
    match &reports[1] {
        RecastEvent::NotSent { reason, tab, .. } => {
            assert_eq!(*tab, tabs[1]);
            assert_eq!(reason, "{{csrf}} not found in GET /nocsrf's response");
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(reports[2], RecastEvent::NotSent { .. }));
    // Only the producer went on the wire; `{{csrf}}` was never sent.
    assert_eq!(o.lines(), vec![(1, "GET /nocsrf HTTP/1.1".to_owned())]);
    assert_eq!(set.tab(tabs[0]).unwrap().history().len(), 1);
    assert!(set.tab(tabs[1]).unwrap().history().is_empty());
    assert!(!set.tab(tabs[1]).unwrap().is_sending());
}

#[tokio::test]
async fn a_failed_member_stops_the_sequence() {
    let o = spawn_origin().await;
    // A port nothing listens on, and held for the whole test: bound but not
    // listening, so connecting is refused and no other test can get it.
    let held = tokio::net::TcpSocket::new_v4().unwrap();
    held.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let dead = held.local_addr().unwrap().port();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let engine = RecastEngine::new(client()).with_events(tx);
    let mut set = RecastSet::new();
    let (g, tabs) = group_of(
        &mut set,
        &[
            ("/login", "", o.target()),
            ("/x", "", Target::new(Scheme::Http, "127.0.0.1", dead)),
            ("/search", "", o.target()),
        ],
        GroupMode::SequenceOneConnection,
    );
    engine.send_group(&mut set, g, tabs[0], yes).unwrap();
    let reports = drain(&mut set, &mut rx, 3).await;
    assert!(matches!(reports[0], RecastEvent::Completed { .. }));
    assert!(matches!(reports[1], RecastEvent::Failed { .. }));
    match &reports[2] {
        RecastEvent::NotSent { reason, .. } => assert_eq!(reason, "GET /x failed"),
        other => panic!("{other:?}"),
    }
    // The failed member keeps a failed attempt; the last has none.
    assert_eq!(set.tab(tabs[1]).unwrap().history().len(), 1);
    assert!(set.tab(tabs[2]).unwrap().history().is_empty());
    assert_eq!(o.lines().len(), 1);
}

#[tokio::test]
async fn cancel_ends_the_member_in_flight_and_skips_the_rest() {
    let o = spawn_origin().await;
    let (silent, hung) = spawn_silent().await;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let engine = RecastEngine::new(client()).with_events(tx);
    let mut set = RecastSet::new();
    let (g, tabs) = group_of(
        &mut set,
        &[
            ("/login", "", o.target()),
            (
                "/hang",
                "",
                Target::new(Scheme::Http, "127.0.0.1", silent.port()),
            ),
            ("/search", "", o.target()),
        ],
        GroupMode::SequenceSeparateConnections,
    );
    engine.send_group(&mut set, g, tabs[0], yes).unwrap();
    // The first lands; then cancel through any member's tab.
    let first = loop {
        let ev = tokio::time::timeout(WAIT, rx.recv())
            .await
            .unwrap()
            .unwrap();
        set.apply(&ev);
        if !matches!(ev, RecastEvent::Started { .. }) {
            break ev;
        }
    };
    assert!(matches!(first, RecastEvent::Completed { .. }));
    // The second is in flight once the silent origin has its connection.
    tokio::time::timeout(WAIT, async {
        while hung.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the second member never connected");
    assert!(set.tab(tabs[2]).unwrap().cancel_send());
    let rest = drain(&mut set, &mut rx, 2).await;
    assert!(matches!(rest[0], RecastEvent::Cancelled { .. }), "{rest:?}");
    match &rest[1] {
        RecastEvent::NotSent { reason, .. } => assert_eq!(reason, "cancelled"),
        other => panic!("{other:?}"),
    }
    assert!(tabs.iter().all(|t| !set.tab(*t).unwrap().is_sending()));
}

#[tokio::test]
async fn at_once_fires_every_member_together_on_its_own_connection() {
    let o = spawn_gated_origin(4).await;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let engine = RecastEngine::new(client()).with_events(tx);
    let mut set = RecastSet::new();
    let (g, tabs) = group_of(
        &mut set,
        &[
            ("/a", "", o.target()),
            ("/b", "", o.target()),
            ("/c", "", o.target()),
            ("/d", "", o.target()),
        ],
        GroupMode::AtOnce,
    );
    engine.send_group(&mut set, g, tabs[0], yes).unwrap();
    let reports = drain(&mut set, &mut rx, 4).await;
    assert!(reports
        .iter()
        .all(|e| matches!(e, RecastEvent::Completed { .. })));
    assert_eq!(o.conns(), 4, "one connection each");
    let mut paths: Vec<String> = o.lines().into_iter().map(|l| l.1).collect();
    paths.sort();
    assert_eq!(paths.len(), 4);
}

#[tokio::test]
async fn at_once_refuses_a_member_that_reads_a_capture() {
    let o = spawn_origin().await;
    let (tx, _rx) = mpsc::unbounded_channel();
    let engine = RecastEngine::new(client()).with_events(tx);
    let mut set = RecastSet::new();
    let (g, tabs) = group_of(
        &mut set,
        &[
            ("/login", "", o.target()),
            ("/account", "X-Csrf: {{ csrf }}\r\n", o.target()),
        ],
        GroupMode::AtOnce,
    );
    set.set_captures(tabs[0], csrf_capture()).unwrap();
    let err = engine.send_group(&mut set, g, tabs[0], yes).unwrap_err();
    assert_eq!(
        err.to_string(),
        "GET /account uses {{csrf}}: not available at once"
    );
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(o.conns(), 0);
}

#[tokio::test]
async fn one_request_casts_the_current_member_only() {
    let o = spawn_origin().await;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let engine = RecastEngine::new(client()).with_events(tx);
    let mut set = RecastSet::new();
    let (g, tabs) = group_of(
        &mut set,
        &[("/login", "", o.target()), ("/search", "", o.target())],
        GroupMode::OneRequest,
    );
    let h = engine.send_group(&mut set, g, tabs[1], yes).unwrap();
    assert_eq!(h.members().len(), 1);
    drain(&mut set, &mut rx, 1).await;
    assert_eq!(o.lines(), vec![(1, "GET /search HTTP/1.1".to_owned())]);
    assert!(set.tab(tabs[0]).unwrap().history().is_empty());
}

#[tokio::test]
async fn a_member_without_a_target_refuses_the_cast() {
    let o = spawn_origin().await;
    let engine = RecastEngine::new(client());
    let mut set = RecastSet::new();
    let (g, _tabs) = group_of(
        &mut set,
        &[("/login", "", o.target())],
        GroupMode::SequenceOneConnection,
    );
    let blank = set.open_blank();
    set.add_to_group(g, blank).unwrap();
    let err = engine.send_group(&mut set, g, blank, yes).unwrap_err();
    assert_eq!(err, GroupCastError::NoTarget("New request".into()));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(o.conns(), 0);
}

/// QA-1842: a member that reads a value only a *later* member (or itself)
/// captures would go out with a literal `{{csrf}}`: the cast is refused
/// and nothing is sent. Under `one request` no capture is ever available.
#[tokio::test]
async fn a_member_reading_a_later_capture_refuses_the_cast() {
    let o = spawn_origin().await;
    let engine = RecastEngine::new(client());
    let mut set = RecastSet::new();
    let (g, tabs) = group_of(
        &mut set,
        &[
            ("/account", "X-Csrf: {{csrf}}\r\n", o.target()),
            ("/login", "", o.target()),
        ],
        GroupMode::SequenceOneConnection,
    );
    set.set_captures(tabs[1], csrf_capture()).unwrap();
    let err = engine.send_group(&mut set, g, tabs[0], yes).unwrap_err();
    assert_eq!(
        err.to_string(),
        "GET /account uses {{csrf}}: no earlier item captures it"
    );
    // Its own capture is not earlier either.
    let mut set = RecastSet::new();
    let (g, tabs) = group_of(
        &mut set,
        &[("/login", "X-Csrf: {{csrf}}\r\n", o.target())],
        GroupMode::SequenceSeparateConnections,
    );
    set.set_captures(tabs[0], csrf_capture()).unwrap();
    assert!(matches!(
        engine.send_group(&mut set, g, tabs[0], yes),
        Err(GroupCastError::NotYetCaptured { .. })
    ));
    // `one request`: the shown member alone has nothing captured.
    let mut set = RecastSet::new();
    let (g, tabs) = group_of(
        &mut set,
        &[
            ("/login", "", o.target()),
            ("/account", "X-Csrf: {{csrf}}\r\n", o.target()),
        ],
        GroupMode::OneRequest,
    );
    set.set_captures(tabs[0], csrf_capture()).unwrap();
    assert!(matches!(
        engine.send_group(&mut set, g, tabs[1], yes),
        Err(GroupCastError::NotYetCaptured { .. })
    ));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(o.conns(), 0);
}

fn has_cookie(raw: &[u8]) -> bool {
    String::from_utf8_lossy(raw)
        .to_ascii_lowercase()
        .contains("\r\ncookie:")
}

/// QA-1920, the tester's flow: under `at once` a member that reads a value
/// another member captures refuses the cast before anything leaves — on a
/// fresh group, and after a sequence cast left the captured value in the
/// shown attempt (the next cast renders the template, never the old
/// bytes).
#[tokio::test]
async fn at_once_refuses_a_reader_even_after_a_sequence_left_the_value() {
    let a = spawn_origin().await;
    let b = spawn_origin().await;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let engine = RecastEngine::new(client()).with_events(tx);
    let mut set = RecastSet::new();
    let (g, tabs) = group_of(
        &mut set,
        &[
            ("/other/1", "", a.target()),
            ("/token", "", b.target()),
            ("/item/{{tok}}", "", b.target()),
        ],
        GroupMode::AtOnce,
    );
    let tok = CaptureDef::new("tok", CaptureWhere::Regex, "\"token\":\"([^\"]+)\"");
    set.set_captures(tabs[1], vec![tok]).unwrap();
    // 1. A fresh group: refused, nothing on either origin.
    let err = engine.send_group(&mut set, g, tabs[0], yes).unwrap_err();
    assert_eq!(
        err.to_string(),
        "GET /item/{{tok}} uses {{tok}}: not available at once"
    );
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(a.conns() + b.conns(), 0, "nothing sent");
    // 2. A sequence passes the value (and the cookie) on.
    set.set_group_mode(g, GroupMode::SequenceSeparateConnections);
    engine.send_group(&mut set, g, tabs[0], yes).unwrap();
    let reports = drain(&mut set, &mut rx, 3).await;
    assert!(reports
        .iter()
        .all(|e| matches!(e, RecastEvent::Completed { .. })));
    let item = String::from_utf8_lossy(&b.seen()[1].1).into_owned();
    assert!(item.starts_with("GET /item/TOK1 "), "{item}");
    assert!(
        item.contains("Cookie: sid=t1"),
        "the jar in a sequence: {item}"
    );
    // The shown attempt holds what was sent; its template still reads
    // `{{tok}}`, and that is what a later cast renders.
    let shown = set.tab(tabs[2]).unwrap();
    assert!(String::from_utf8_lossy(shown.request().as_bytes()).contains("/item/TOK1"));
    assert!(String::from_utf8_lossy(shown.cast_template().as_bytes()).contains("{{tok}}"));
    // 3. At once again: the value left from the sequence does not count.
    set.set_group_mode(g, GroupMode::AtOnce);
    let before = (a.conns(), b.conns());
    let err = engine.send_group(&mut set, g, tabs[0], yes).unwrap_err();
    assert!(
        matches!(err, GroupCastError::NotAtOnce { ref name, .. } if name == "tok"),
        "{err:?}"
    );
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!((a.conns(), b.conns()), before, "nothing sent");
    // 4. A sequence again renders the template afresh: the new token.
    set.set_group_mode(g, GroupMode::SequenceSeparateConnections);
    engine.send_group(&mut set, g, tabs[0], yes).unwrap();
    drain(&mut set, &mut rx, 3).await;
    let item = String::from_utf8_lossy(&b.seen()[3].1).into_owned();
    assert!(
        item.starts_with("GET /item/TOK2 "),
        "not the old TOK1: {item}"
    );
}

/// QA-1920, the jar: under `at once` no Set-Cookie of one member reaches
/// another (they leave together), and the cast does not start from an
/// earlier cast's jar either — every raced request goes out with exactly
/// the cookies written in it (none here), shared cookies on.
#[tokio::test]
async fn at_once_carries_no_cookie_between_members_or_from_an_earlier_cast() {
    let o = spawn_origin().await;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let engine = RecastEngine::new(client()).with_events(tx);
    let mut set = RecastSet::new();
    let (g, tabs) = group_of(
        &mut set,
        &[
            ("/login", "", o.target()),
            ("/search", "", o.target()),
            ("/account", "", o.target()),
        ],
        GroupMode::SequenceOneConnection,
    );
    assert!(set.group(g).unwrap().shared_cookies());
    // A sequence first: /login's cookie reaches the others.
    engine.send_group(&mut set, g, tabs[0], yes).unwrap();
    drain(&mut set, &mut rx, 3).await;
    assert!(o.seen()[1..].iter().all(|(_, raw)| has_cookie(raw)));
    // Then at once, twice: no member carries a cookie.
    set.set_group_mode(g, GroupMode::AtOnce);
    for _ in 0..2 {
        let from = o.seen().len();
        engine.send_group(&mut set, g, tabs[0], yes).unwrap();
        let reports = drain(&mut set, &mut rx, 3).await;
        assert!(reports
            .iter()
            .all(|e| matches!(e, RecastEvent::Completed { .. })));
        let raced = o.seen()[from..].to_vec();
        assert_eq!(raced.len(), 3);
        for (_, raw) in &raced {
            assert!(!has_cookie(raw), "{}", String::from_utf8_lossy(raw));
        }
    }
}

/// QA-2431 rule 4: each member of a mixed group is filled for its own
/// target. A member to an in-scope origin gets the untargeted variable; a
/// member to an out-of-scope origin keeps it as typed (its attempt names
/// it) but gets its own origin's table; neither gets the other's table.
#[tokio::test]
async fn a_mixed_group_fills_each_member_for_its_own_target() {
    use hexe_core::scope::{Scope, ScopeRule, SharedScope};
    use hexe_core::vars::{SharedVars, UserVars, VarFile, VarStore};
    let a = spawn_origin().await;
    let b = spawn_origin().await;
    let mut project = VarFile::default();
    project.set(None, "base", "BASEVAL").unwrap();
    project.set(Some(&a.target()), "tok", "A-SECRET").unwrap();
    project.set(Some(&b.target()), "btok", "B-TOK").unwrap();
    let store = SharedVars::new(VarStore {
        global: VarFile::default(),
        project,
    });
    let scope = Scope::new().include(
        ScopeRule::host("127.0.0.1")
            .unwrap()
            .with_ports(&a.addr.port().to_string())
            .unwrap(),
    );
    let (tx, mut rx) = mpsc::unbounded_channel();
    let engine = RecastEngine::new(client())
        .with_events(tx)
        .with_vars(UserVars::new(store, SharedScope::new(scope)));
    let extra = "X-Base: {{base}}\r\nX-Tok: {{tok}}\r\nX-Btok: {{btok}}\r\n";
    let mut set = RecastSet::new();
    let (g, tabs) = group_of(
        &mut set,
        &[("/one", extra, b.target()), ("/two", extra, a.target())],
        GroupMode::SequenceSeparateConnections,
    );
    engine.send_group(&mut set, g, tabs[0], yes).unwrap();
    let reports = drain(&mut set, &mut rx, 2).await;
    assert!(reports
        .iter()
        .all(|e| matches!(e, RecastEvent::Completed { .. })));
    let out_of_scope = String::from_utf8_lossy(&b.seen()[0].1).into_owned();
    assert!(
        out_of_scope.contains("X-Base: {{base}}\r\n"),
        "{out_of_scope}"
    );
    assert!(
        out_of_scope.contains("X-Tok: {{tok}}\r\n"),
        "{out_of_scope}"
    );
    assert!(out_of_scope.contains("X-Btok: B-TOK\r\n"), "{out_of_scope}");
    let in_scope = String::from_utf8_lossy(&a.seen()[0].1).into_owned();
    assert!(in_scope.contains("X-Base: BASEVAL\r\n"), "{in_scope}");
    assert!(in_scope.contains("X-Tok: A-SECRET\r\n"), "{in_scope}");
    assert!(in_scope.contains("X-Btok: {{btok}}\r\n"), "{in_scope}");
    let first = set.tab(tabs[0]).unwrap().shown_item().unwrap();
    assert_eq!(first.withheld, ["base", "tok"]);
    let second = set.tab(tabs[1]).unwrap().shown_item().unwrap();
    assert_eq!(
        second.withheld,
        ["btok"],
        "QA-2492: only B's table binds it"
    );
}

/// QA-2491: a group member whose rendered bytes leave a path-limited rule
/// (a `{{p}}` value in the path) is rendered again without the untargeted
/// values; the member's attempt names them.
#[tokio::test]
async fn a_member_whose_filled_path_leaves_the_scope_carries_no_untargeted_value() {
    use hexe_core::scope::{Scope, ScopeRule, SharedScope};
    use hexe_core::vars::{SharedVars, UserVars, VarFile, VarStore, WithheldWhy};
    let a = spawn_origin().await;
    let mut project = VarFile::default();
    project.set(None, "p", "../admin").unwrap();
    project.set(None, "secret", "S3CRET").unwrap();
    let store = SharedVars::new(VarStore {
        global: VarFile::default(),
        project,
    });
    let scope = Scope::new().include(
        ScopeRule::host("127.0.0.1")
            .unwrap()
            .with_ports(&a.addr.port().to_string())
            .unwrap()
            .with_path("/app")
            .unwrap(),
    );
    let (tx, mut rx) = mpsc::unbounded_channel();
    let engine = RecastEngine::new(client())
        .with_events(tx)
        .with_vars(UserVars::new(store, SharedScope::new(scope)));
    let extra = "X-Secret: {{secret}}\r\n";
    let mut set = RecastSet::new();
    let (g, tabs) = group_of(
        &mut set,
        &[
            ("/app/{{p}}", extra, a.target()),
            ("/app/ok", extra, a.target()),
        ],
        GroupMode::SequenceSeparateConnections,
    );
    engine.send_group(&mut set, g, tabs[0], yes).unwrap();
    let reports = drain(&mut set, &mut rx, 2).await;
    assert!(reports
        .iter()
        .all(|e| matches!(e, RecastEvent::Completed { .. })));
    let moved = String::from_utf8_lossy(&a.seen()[0].1).into_owned();
    assert!(
        !moved.contains("S3CRET") && !moved.contains("admin"),
        "{moved}"
    );
    assert!(moved.contains("X-Secret: {{secret}}\r\n"), "{moved}");
    let stayed = String::from_utf8_lossy(&a.seen()[1].1).into_owned();
    assert!(stayed.contains("X-Secret: S3CRET\r\n"), "{stayed}");
    let first = set.tab(tabs[0]).unwrap().shown_item().unwrap();
    assert_eq!(first.withheld, ["p", "secret"]);
    assert_eq!(first.withheld_why, Some(WithheldWhy::RequestOutOfScope));
    assert!(set
        .tab(tabs[1])
        .unwrap()
        .shown_item()
        .unwrap()
        .withheld
        .is_empty());
}
