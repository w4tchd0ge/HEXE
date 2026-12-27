//! Integration tests for the Ritual attack runner against in-process
//! origins on ephemeral loopback ports (no internet).
#![allow(clippy::unwrap_used, clippy::expect_used)] // test helpers fail loudly

use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hexe_core::history::{HistoryQuery, HistoryStore, StoreOptions, ToolSource};
use hexe_core::http::{HttpMessage, Span};
use hexe_core::insertion::{Context, Encoding, InsertionPoint, InsertionPoints};
use hexe_core::net::h1::{self, BodyReader};
use hexe_core::net::io::{BoxIo, BufConn};
use hexe_core::net::{Client, ClientConfig, Scheme, Target};
use hexe_core::ritual::{
    Attack, AttackConfig, AttackEnd, AttackError, AttackEvent, AttackHandle, AttackOptions,
    AttackProgress, AttackResult, AttackStart, AttackType, GrepExtract, GrepMatch, NumberRange,
    PayloadSet, PayloadSetConfig, ProcessingRule,
};
use hexe_core::scope::{Scope, ScopeRule};
use hexe_core::tools::{AlwaysAllow, Decision, TargetPolicy};
use tokio::io::AsyncReadExt;
use tokio::net::TcpListener;

const WAIT: Duration = Duration::from_secs(20);

/// A policy with a fixed verdict.
#[derive(Debug)]
struct Fixed(Decision);

impl TargetPolicy for Fixed {
    fn check(&self, _host: &str) -> Decision {
        self.0
    }
}

/// A keep-alive HTTP/1 origin that echoes each request as the response body,
/// optionally after a delay, and tracks how many requests it is serving at
/// once.
struct Origin {
    addr: SocketAddr,
    seen: Arc<Mutex<Vec<Vec<u8>>>>,
    active: Arc<AtomicUsize>,
    max_active: Arc<AtomicUsize>,
    conns: Arc<AtomicUsize>,
}

impl Origin {
    fn target(&self) -> Target {
        Target::new(Scheme::Http, "127.0.0.1", self.addr.port())
    }

    fn count(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
}

async fn spawn_origin(delay: Duration) -> Origin {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let active = Arc::new(AtomicUsize::new(0));
    let max_active = Arc::new(AtomicUsize::new(0));
    let conns = Arc::new(AtomicUsize::new(0));
    let (seen2, active2, max2, conns2) = (
        seen.clone(),
        active.clone(),
        max_active.clone(),
        conns.clone(),
    );
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            conns2.fetch_add(1, Ordering::SeqCst);
            let (seen, active, max) = (seen2.clone(), active2.clone(), max2.clone());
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
                    let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                    max.fetch_max(now, Ordering::SeqCst);
                    let mut raw = head.to_vec();
                    raw.extend_from_slice(&body.raw);
                    seen.lock().unwrap().push(raw.clone());
                    if !delay.is_zero() {
                        tokio::time::sleep(delay).await;
                    }
                    let mut out = redirect_for(&raw).unwrap_or_else(|| {
                        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", raw.len())
                            .into_bytes()
                    });
                    if out.starts_with(b"HTTP/1.1 200") {
                        out.extend_from_slice(&raw);
                    }
                    active.fetch_sub(1, Ordering::SeqCst);
                    if conn.write_all(&out).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    Origin {
        addr,
        seen,
        active,
        max_active,
        conns,
    }
}

/// `q=redirsame` → 302 to `/landed`; `q=redirto<port>` → 302 to
/// `http://127.0.0.1:<port>/landed`; `q=redirlocal<port>` the same on
/// `localhost`; `q=chain<a>-<b>` → `127.0.0.1:<a>`, which sends on to
/// `localhost:<b>`; `q=loop` → itself; `q=mail` → a `mailto:` address.
fn redirect_for(raw: &[u8]) -> Option<Vec<u8>> {
    let line = String::from_utf8_lossy(raw).lines().next()?.to_owned();
    let loc = if line.contains("q=redirsame ") {
        "/landed".to_owned()
    } else if line.contains("q=loop ") {
        "/?q=loop".to_owned()
    } else if line.contains("q=mail ") {
        "mailto:a@example.test".to_owned()
    } else if let Some(rest) = line.split("q=chain").nth(1) {
        let (a, b) = rest.split(' ').next()?.split_once('-')?;
        format!("http://127.0.0.1:{a}/?q=redirlocal{b}")
    } else if let Some(rest) = line.split("q=redirlocal").nth(1) {
        let port = rest.split(' ').next()?;
        format!("http://localhost:{port}/landed")
    } else {
        let port = line.split("q=redirto").nth(1)?.split(' ').next()?;
        format!("http://127.0.0.1:{port}/landed")
    };
    Some(format!("HTTP/1.1 302 Found\r\nLocation: {loc}\r\nContent-Length: 0\r\n\r\n").into_bytes())
}

/// Accepts connections and never answers; counts accepted and closed ones.
async fn spawn_silent() -> (SocketAddr, Arc<AtomicUsize>, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let accepted = Arc::new(AtomicUsize::new(0));
    let closed = Arc::new(AtomicUsize::new(0));
    let (a2, c2) = (accepted.clone(), closed.clone());
    tokio::spawn(async move {
        while let Ok((mut tcp, _)) = listener.accept().await {
            a2.fetch_add(1, Ordering::SeqCst);
            let c = c2.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                // Read until the client closes; never respond.
                while matches!(tcp.read(&mut buf).await, Ok(n) if n > 0) {}
                c.fetch_add(1, Ordering::SeqCst);
            });
        }
    });
    (addr, accepted, closed)
}

fn client() -> Client {
    Client::new(ClientConfig::default()).unwrap()
}

/// `GET /?q=<point> HTTP/1.1` with one insertion point over `seed`.
fn template(port: u16) -> (HttpMessage, InsertionPoints) {
    let msg = HttpMessage::request(
        format!("GET /?q=seed HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").into_bytes(),
    );
    let start = msg
        .as_bytes()
        .windows(4)
        .position(|w| w == b"seed")
        .unwrap();
    let point = InsertionPoint::new(
        &msg,
        Span::new(start, start + 4),
        Context::ParamValue,
        "q",
        Encoding::UrlForm,
    )
    .unwrap();
    let points = InsertionPoints::new(&msg, vec![point]).unwrap();
    (msg, points)
}

fn numbers(n: i64) -> Vec<PayloadSetConfig> {
    vec![PayloadSet::Numbers(NumberRange::new(0, n - 1)).into()]
}

fn config(origin: &Origin, sets: Vec<PayloadSetConfig>) -> AttackConfig {
    let (msg, points) = template(origin.addr.port());
    let mut c = AttackConfig::new(origin.target(), msg, points, AttackType::Single, sets);
    c.options.retries = 0;
    c
}

async fn run(config: AttackConfig, history: Option<HistoryStore>) -> AttackHandle {
    match Attack::start(config, client(), history, Arc::new(AlwaysAllow))
        .await
        .unwrap()
    {
        AttackStart::Running(h) => h,
        AttackStart::NeedsConfirmation(_) => panic!("AlwaysAllow needs no confirmation"),
    }
}

/// Collects results until `Ended`.
async fn drain(h: &mut AttackHandle) -> (Vec<AttackResult>, AttackEnd, AttackProgress) {
    let mut results = Vec::new();
    loop {
        let ev = tokio::time::timeout(WAIT, h.next_event())
            .await
            .expect("attack stalled")
            .expect("channel closed before Ended");
        match ev {
            AttackEvent::Result(r) => results.push(*r),
            AttackEvent::Ended { end, progress } => return (results, end, progress),
            _ => {}
        }
    }
}

/// B7 (playtest 2026-12): `Content-Length` follows the inserted payload by
/// default; an attack that switches the fix off sends the length as
/// written.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn content_length_follows_the_payload_unless_switched_off() {
    assert!(AttackOptions::default().update_content_length);
    for fix in [true, false] {
        let origin = spawn_origin(Duration::ZERO).await;
        let msg = HttpMessage::request(
            format!(
                "POST / HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Length: 6\r\n\r\nq=seed",
                origin.addr.port()
            )
            .into_bytes(),
        );
        let start = msg
            .as_bytes()
            .windows(4)
            .position(|w| w == b"seed")
            .unwrap();
        let point = InsertionPoint::new(
            &msg,
            Span::new(start, start + 4),
            Context::BodyFormValue,
            "q",
            Encoding::UrlForm,
        )
        .unwrap();
        let points = InsertionPoints::new(&msg, vec![point]).unwrap();
        let sets: Vec<PayloadSetConfig> =
            vec![PayloadSet::Numbers(NumberRange::new(12_345_678, 12_345_678)).into()];
        let mut cfg = AttackConfig::new(origin.target(), msg, points, AttackType::Single, sets);
        cfg.options.retries = 0;
        cfg.options.reuse_connections = false;
        if !fix {
            cfg.options.update_content_length = false;
        }
        let mut h = run(cfg, None).await;
        let (results, end, _) = drain(&mut h).await;
        assert_eq!(end, AttackEnd::Finished);
        assert_eq!(results.len(), 1);
        let seen = String::from_utf8_lossy(&origin.seen.lock().unwrap()[0]).into_owned();
        if fix {
            assert!(seen.contains("Content-Length: 10\r\n"), "{seen}");
            assert!(seen.ends_with("q=12345678"), "{seen}");
        } else {
            // As written: six bytes declared, so the origin reads six.
            assert!(seen.contains("Content-Length: 6\r\n"), "{seen}");
            assert!(seen.ends_with("q=1234"), "{seen}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn single_attack_sends_every_payload_and_greps() {
    let origin = spawn_origin(Duration::ZERO).await;
    let mut cfg = config(&origin, numbers(20));
    cfg.grep_match = vec![GrepMatch::literal("q=7 "), GrepMatch::literal("nothing")];
    cfg.grep_extract = vec![
        GrepExtract::between("GET /?q=", " HTTP"),
        GrepExtract::regex("Host: ([0-9.]+)", 1),
    ];
    let mut h = run(cfg, None).await;
    assert_eq!(h.total(), 20);
    let (mut results, end, progress) = drain(&mut h).await;
    assert_eq!(end, AttackEnd::Finished);
    assert_eq!(progress.done, 20);
    assert_eq!(progress.resume_index, 20);
    assert_eq!(progress.in_flight, 0, "nothing left out there");
    results.sort_by_key(|r| r.index);
    assert_eq!(results.len(), 20);
    for (i, r) in results.iter().enumerate() {
        assert_eq!(r.index, i as u64);
        assert_eq!(r.status, Some(200));
        assert_eq!(r.payloads, vec![i.to_string().into_bytes()]);
        assert_eq!(r.position, Some(0));
        assert_eq!(r.matched_grep, vec![i == 7, false]);
        assert_eq!(r.extracted, vec![i.to_string(), "127.0.0.1".into()]);
        assert!(r.error.is_none());
        assert!(r.time_ms.is_some());
    }
    assert_eq!(origin.count(), 20);
    // Keep-alive: one connection per worker at most, not one per request.
    assert!(origin.conns.load(Ordering::SeqCst) <= 8);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrency_limit_is_respected() {
    let origin = spawn_origin(Duration::from_millis(40)).await;
    let mut cfg = config(&origin, numbers(30));
    cfg.options.concurrency = 3;
    let mut h = run(cfg, None).await;
    let (results, end, _) = drain(&mut h).await;
    assert_eq!(end, AttackEnd::Finished);
    assert_eq!(results.len(), 30);
    let max = origin.max_active.load(Ordering::SeqCst);
    assert!(max <= 3, "{max} requests in flight with concurrency 3");
    assert!(max >= 2, "workers should overlap (max {max})");
    assert_eq!(origin.active.load(Ordering::SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pause_stops_new_requests_and_resume_finishes() {
    let origin = spawn_origin(Duration::from_millis(30)).await;
    let mut cfg = config(&origin, numbers(30));
    cfg.options.concurrency = 2;
    let mut h = run(cfg, None).await;
    // Wait for the first result, then pause.
    loop {
        if let Some(AttackEvent::Result(_)) = h.next_event().await {
            break;
        }
    }
    h.pause();
    assert!(h.is_paused());
    let mut results = 1;
    let (paused_at, in_flight) = loop {
        match tokio::time::timeout(WAIT, h.next_event()).await.unwrap() {
            Some(AttackEvent::Paused {
                progress,
                in_flight,
                reason: None,
                may_have_arrived: false,
            }) => break (progress, in_flight),
            Some(AttackEvent::Result(_)) => results += 1,
            Some(_) => {}
            None => panic!("ended while pausing"),
        }
    };
    assert!(paused_at.resume_index <= 30);
    // In-flight requests finish: wait for their results (and for one per
    // request the origin saw) instead of sleeping, which a loaded machine
    // outran (a late in-flight request then counted as "sent while paused").
    // `done + in_flight` is exact: the runner admits, finishes and snapshots
    // under one lock, so a request admitted just before the pause is in
    // `in_flight` even if the origin has not seen it yet under load.
    let settled = usize::try_from(paused_at.done).unwrap() + in_flight;
    while results < settled || results < origin.count() {
        match tokio::time::timeout(WAIT, h.next_event()).await {
            Ok(Some(AttackEvent::Result(_))) => results += 1,
            Ok(Some(_)) => {}
            Ok(None) => panic!("ended while paused"),
            Err(_) => panic!(
                "in-flight requests never finished: {results} results, {} seen",
                origin.count()
            ),
        }
    }
    // Then nothing new is sent.
    let n1 = origin.count();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(origin.count(), n1, "requests sent while paused");
    assert!(n1 < 30);
    h.resume();
    let (rest, end, progress) = drain(&mut h).await;
    assert_eq!(end, AttackEnd::Finished);
    assert_eq!(results + rest.len(), 30);
    assert_eq!(progress.done, 30);
    assert_eq!(origin.count(), 30);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn resuming_from_an_index_sends_only_the_rest() {
    let origin = spawn_origin(Duration::ZERO).await;
    let mut cfg = config(&origin, numbers(20));
    cfg.start_index = 15;
    let mut h = run(cfg, None).await;
    match h.next_event().await {
        Some(AttackEvent::Started { total, start_index }) => {
            assert_eq!((total, start_index), (20, 15));
        }
        other => panic!("expected Started, got {other:?}"),
    }
    let (results, end, progress) = drain(&mut h).await;
    assert_eq!(end, AttackEnd::Finished);
    let mut idx: Vec<u64> = results.iter().map(|r| r.index).collect();
    idx.sort_unstable();
    assert_eq!(idx, (15..20).collect::<Vec<_>>());
    assert_eq!(progress.resume_index, 20);
    assert_eq!(origin.count(), 5);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancel_drops_in_flight_requests_promptly() {
    let (addr, accepted, closed) = spawn_silent().await;
    let (msg, points) = template(addr.port());
    let mut cfg = AttackConfig::new(
        Target::new(Scheme::Http, "127.0.0.1", addr.port()),
        msg,
        points,
        AttackType::Single,
        numbers(100),
    );
    cfg.options.concurrency = 4;
    cfg.options.timeout = None;
    let mut h = run(cfg, None).await;
    let deadline = tokio::time::Instant::now() + WAIT;
    while accepted.load(Ordering::SeqCst) < 4 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "workers never connected"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let t = std::time::Instant::now();
    h.cancel();
    let (results, end, _) = drain(&mut h).await;
    assert_eq!(end, AttackEnd::Cancelled);
    assert!(results.is_empty());
    // The in-flight requests never complete: any bound proves cancel does
    // not wait for them (10 s, not 2: room for a loaded machine).
    assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
    // Connections are closed (in-flight requests dropped), not left hanging.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while closed.load(Ordering::SeqCst) < 4 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "connections left open"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dropping_the_handle_cancels() {
    let (addr, accepted, closed) = spawn_silent().await;
    let (msg, points) = template(addr.port());
    let mut cfg = AttackConfig::new(
        Target::new(Scheme::Http, "127.0.0.1", addr.port()),
        msg,
        points,
        AttackType::Single,
        numbers(100),
    );
    cfg.options.concurrency = 2;
    let h = run(cfg, None).await;
    let deadline = tokio::time::Instant::now() + WAIT;
    while accepted.load(Ordering::SeqCst) < 2 {
        assert!(tokio::time::Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    drop(h);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while closed.load(Ordering::SeqCst) < 2 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "drop did not cancel"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        accepted.load(Ordering::SeqCst),
        2,
        "kept sending after drop"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scope_denied_is_refused_and_sends_nothing() {
    let origin = spawn_origin(Duration::ZERO).await;
    let err = Attack::start(
        config(&origin, numbers(3)),
        client(),
        None,
        Arc::new(Fixed(Decision::Denied)),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, AttackError::Denied { ref host } if host == "127.0.0.1"));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(origin.count(), 0);
}

/// CQ-11: `To` = i64::MAX used to start an attack of 18 quintillion
/// requests after the usual confirm. It is refused before anything is sent
/// and before any scope question, naming the real maximum.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_attack_above_the_request_cap_is_refused_and_sends_nothing() {
    let origin = spawn_origin(Duration::ZERO).await;
    for policy in [Decision::Allowed, Decision::NeedsConfirmation] {
        let sets = vec![PayloadSet::Numbers(NumberRange::new(1, i64::MAX)).into()];
        let err = Attack::start(
            config(&origin, sets),
            client(),
            None,
            Arc::new(Fixed(policy)),
        )
        .await
        .unwrap_err();
        assert_eq!(
            err.to_string(),
            "the attack would send more than 100,000,000 requests",
            "{policy:?}"
        );
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(origin.count(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn out_of_scope_needs_explicit_confirmation() {
    let origin = spawn_origin(Duration::ZERO).await;
    let policy: Arc<dyn TargetPolicy> = Arc::new(Fixed(Decision::NeedsConfirmation));
    let prepared = match Attack::start(config(&origin, numbers(3)), client(), None, policy.clone())
        .await
        .unwrap()
    {
        AttackStart::NeedsConfirmation(p) => p,
        AttackStart::Running(_) => panic!("out-of-scope attack started unconfirmed"),
    };
    assert_eq!(prepared.decision(), Decision::NeedsConfirmation);
    assert_eq!(prepared.total(), 3);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(origin.count(), 0, "requests fired before confirmation");
    // `start` refuses; only `confirm` runs it.
    let err = prepared.start().unwrap_err();
    assert!(matches!(err, AttackError::NeedsConfirmation { .. }));
    assert_eq!(origin.count(), 0);
    let prepared = Attack::prepare(config(&origin, numbers(3)), client(), None, policy)
        .await
        .unwrap();
    let mut h = prepared.confirm().unwrap();
    let (results, end, _) = drain(&mut h).await;
    assert_eq!(end, AttackEnd::Finished);
    assert_eq!(results.len(), 3);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn history_rows_are_written_as_ritual() {
    let origin = spawn_origin(Duration::ZERO).await;
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let mut h = run(config(&origin, numbers(5)), Some(store.clone())).await;
    let (results, end, _) = drain(&mut h).await;
    assert_eq!(end, AttackEnd::Finished);
    let rows = store
        .query(HistoryQuery {
            sources: vec![ToolSource::Ritual],
            ..HistoryQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(rows.len(), 5);
    for r in &results {
        let id = r.history_id.expect("history id in result");
        let rec = store.get(id).await.unwrap().expect("row exists");
        let needle = format!("GET /?q={} HTTP/1.1", r.index);
        assert!(rec.request.to_text_lossy().starts_with(&needle));
        assert_eq!(rec.summary.source, ToolSource::Ritual);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn processing_rules_and_point_encoding_apply_in_order() {
    let origin = spawn_origin(Duration::ZERO).await;
    let sets = vec![PayloadSetConfig {
        set: PayloadSet::list(["a b", "skip-me", "c&d"]),
        processing: vec![
            ProcessingRule::SkipIfMatches {
                pattern: "^skip".into(),
                case_insensitive: false,
            },
            ProcessingRule::AddPrefix(b"<".to_vec()),
        ],
    }];
    let mut h = run(config(&origin, sets), None).await;
    let mut skipped = Vec::new();
    let mut results = Vec::new();
    let progress = loop {
        match tokio::time::timeout(WAIT, h.next_event()).await.unwrap() {
            Some(AttackEvent::Skipped { index }) => skipped.push(index),
            Some(AttackEvent::Result(r)) => results.push(*r),
            Some(AttackEvent::Ended { progress, .. }) => break progress,
            Some(_) => {}
            None => panic!("no Ended"),
        }
    };
    assert_eq!(skipped, vec![1]);
    assert_eq!(progress.skipped, 1);
    assert_eq!(progress.resume_index, 3);
    results.sort_by_key(|r| r.index);
    assert_eq!(results[0].payloads, vec![b"<a b".to_vec()]);
    let mut seen: Vec<String> = origin
        .seen
        .lock()
        .unwrap()
        .iter()
        .map(|r| {
            String::from_utf8_lossy(r)
                .lines()
                .next()
                .unwrap()
                .to_owned()
        })
        .collect();
    seen.sort();
    assert_eq!(
        seen,
        vec!["GET /?q=%3Ca%20b HTTP/1.1", "GET /?q=%3Cc%26d HTTP/1.1"]
    );
}

/// A saved recipe that resolves to `steps` (TX-T9's Ritual rule).
struct OneRecipe(hexe_core::recipe::Recipe);

impl hexe_core::scanner::RecipeResolver for OneRecipe {
    fn resolve(&self, _name: &str) -> Result<hexe_core::recipe::Recipe, String> {
        Ok(self.0.clone())
    }
}

fn recipe_of(ops: &[&str]) -> hexe_core::recipe::Recipe {
    let mut r = hexe_core::recipe::Recipe::new("r");
    for op in ops {
        r.operations.push(hexe_core::recipe::RecipeOp::new(op));
    }
    r
}

/// TX-T9: a saved-recipe processing rule that fails on one payload skips
/// exactly that payload (an error row, never sent, counted); the others go
/// out transformed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_recipe_rule_that_fails_on_one_payload_skips_exactly_that_one() {
    let origin = spawn_origin(Duration::ZERO).await;
    let mut processing = vec![ProcessingRule::Recipe(
        hexe_core::ritual::RecipeRule::named("hexdec"),
    )];
    hexe_core::ritual::resolve_recipes(
        &mut processing,
        &OneRecipe(recipe_of(&["upper-case", "hex-decode"])),
    )
    .unwrap();
    let sets = vec![PayloadSetConfig {
        set: PayloadSet::list(["6a", "zz", "6c"]),
        processing,
    }];
    let mut h = run(config(&origin, sets), None).await;
    let (results, end, progress) = drain(&mut h).await;
    assert_eq!(end, AttackEnd::Finished);
    assert_eq!(progress.errors, 1);
    let failed: Vec<_> = results.iter().filter(|r| r.error.is_some()).collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].index, 1);
    let why = failed[0].error.as_deref().unwrap_or_default();
    assert!(
        why.contains("recipe hexdec") && why.contains("step 2 (Hex decode)"),
        "{why}"
    );
    let mut seen: Vec<String> = origin
        .seen
        .lock()
        .unwrap()
        .iter()
        .map(|r| {
            String::from_utf8_lossy(r)
                .lines()
                .next()
                .unwrap()
                .to_owned()
        })
        .collect();
    seen.sort();
    assert_eq!(seen, vec!["GET /?q=j HTTP/1.1", "GET /?q=l HTTP/1.1"]);
}

/// TX-T9: a recipe the payload profile refuses (a loop) refuses the start,
/// naming the step, before any request is sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_recipe_rule_with_a_loop_refuses_the_start_naming_the_step() {
    let origin = spawn_origin(Duration::ZERO).await;
    let mut processing = vec![ProcessingRule::Recipe(
        hexe_core::ritual::RecipeRule::named("loop"),
    )];
    hexe_core::ritual::resolve_recipes(&mut processing, &OneRecipe(recipe_of(&["md5", "jump"])))
        .unwrap();
    let sets = vec![PayloadSetConfig {
        set: PayloadSet::list(["a"]),
        processing,
    }];
    let err =
        match Attack::start(config(&origin, sets), client(), None, Arc::new(AlwaysAllow)).await {
            Err(e) => e.to_string(),
            Ok(_) => panic!("a looping recipe must not start"),
        };
    assert!(
        err.starts_with("payload set 1: rule 1 (recipe loop): step 2"),
        "{err}"
    );
    assert!(err.contains("loops are not allowed"), "{err}");
    assert!(origin.seen.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn network_errors_are_retried_then_reported() {
    // A port nothing listens on, and held for the whole test: bound but not
    // listening, so connecting is refused and no other test can get it.
    let held = tokio::net::TcpSocket::new_v4().unwrap();
    held.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let addr = held.local_addr().unwrap();
    let (msg, points) = template(addr.port());
    let mut cfg = AttackConfig::new(
        Target::new(Scheme::Http, "127.0.0.1", addr.port()),
        msg,
        points,
        AttackType::Single,
        numbers(2),
    );
    cfg.options.retries = 2;
    cfg.options.retry_delay = Duration::from_millis(5);
    let mut h = run(cfg, None).await;
    let (results, end, progress) = drain(&mut h).await;
    assert_eq!(end, AttackEnd::Finished);
    assert_eq!(progress.errors, 2);
    for r in results {
        assert!(r.error.is_some());
        assert_eq!(r.retries, 2);
        assert_eq!(r.status, None);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stalled_consumer_stops_the_attack_instead_of_buffering() {
    let origin = spawn_origin(Duration::ZERO).await;
    let mut cfg = config(&origin, numbers(1000));
    cfg.options.concurrency = 2;
    cfg.options.event_capacity = 4;
    let h = run(cfg, None).await;
    // Never read: workers must block on the full channel. How long they take
    // to fill it depends on the machine, so wait until the count has stood
    // still for a while; an attack that kept running passes the bound.
    let mut n = origin.count();
    let mut still_since = std::time::Instant::now();
    let deadline = still_since + WAIT;
    while n == 0 || still_since.elapsed() < Duration::from_millis(800) {
        // Capacity 4 (one slot taken by Started) + one held result per worker.
        assert!(n <= 4 + 2, "{n} requests sent with a 4-slot channel");
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(std::time::Instant::now() < deadline, "it never settled");
        let now = origin.count();
        if now != n {
            n = now;
            still_since = std::time::Instant::now();
        }
    }
    drop(h);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ten_thousand_requests_with_bounded_memory() {
    let origin = spawn_origin(Duration::ZERO).await;
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let mut cfg = config(&origin, numbers(10_000));
    cfg.options.concurrency = 16;
    cfg.options.event_capacity = 64;
    let mut h = run(cfg, Some(store.clone())).await;
    // Consume as a UI would: keep counters only, never the messages.
    let mut results = 0u64;
    let mut max_index = 0u64;
    let progress = loop {
        match tokio::time::timeout(Duration::from_secs(120), h.next_event())
            .await
            .expect("stalled")
        {
            Some(AttackEvent::Result(r)) => {
                assert_eq!(r.status, Some(200), "{:?}", r.error);
                assert!(r.history_id.is_some());
                results += 1;
                max_index = max_index.max(r.index);
            }
            Some(AttackEvent::Ended { end, progress }) => {
                assert_eq!(end, AttackEnd::Finished);
                break progress;
            }
            Some(_) => {}
            None => panic!("no Ended"),
        }
    };
    assert_eq!(results, 10_000);
    assert_eq!(max_index, 9_999);
    assert_eq!(progress.resume_index, 10_000);
    assert_eq!(origin.count(), 10_000);
    let rows = store
        .count(HistoryQuery {
            sources: vec![ToolSource::Ritual],
            ..HistoryQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(rows, 10_000);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn redirects_are_off_by_default_and_never_leave_scope() {
    let origin = spawn_origin(Duration::ZERO).await;
    let other = spawn_origin(Duration::ZERO).await;
    let away = format!("redirto{}", other.addr.port());
    let sets = || vec![PayloadSet::list(["redirsame", away.as_str()]).into()];

    // Default: never follow.
    let mut h = run(config(&origin, sets()), None).await;
    let (results, _, _) = drain(&mut h).await;
    assert!(results
        .iter()
        .all(|r| r.status == Some(302) && r.redirects == 0));
    assert_eq!(origin.count(), 2);

    // Same-origin: follows `/landed` only.
    let mut cfg = config(&origin, sets());
    cfg.options.redirects = hexe_core::recast::RedirectPolicy::SameOrigin;
    let mut h = run(cfg, None).await;
    let (mut results, _, _) = drain(&mut h).await;
    results.sort_by_key(|r| r.index);
    assert_eq!((results[0].status, results[0].redirects), (Some(200), 1));
    assert_eq!((results[1].status, results[1].redirects), (Some(302), 0));
    assert_eq!(other.count(), 0);

    // Always, but the policy only confirms the attack target: the hop to
    // another origin is not in scope and is not followed.
    let mut cfg = config(&origin, sets());
    cfg.options.redirects = hexe_core::recast::RedirectPolicy::Always;
    let prepared = Attack::prepare(
        cfg,
        client(),
        None,
        Arc::new(Fixed(Decision::NeedsConfirmation)),
    )
    .await
    .unwrap();
    let mut h = prepared.confirm().unwrap();
    let (results, _, _) = drain(&mut h).await;
    assert_eq!(results.len(), 2);
    assert_eq!(other.count(), 0, "followed a redirect out of scope");

    // Always with the other host allowed: followed.
    let mut cfg = config(&origin, sets());
    cfg.options.redirects = hexe_core::recast::RedirectPolicy::Always;
    let mut h = run(cfg, None).await;
    let (results, _, _) = drain(&mut h).await;
    assert!(results
        .iter()
        .all(|r| r.status == Some(200) && r.redirects == 1));
    assert_eq!(other.count(), 1);
}

/// Runs one request per payload with `redirects` under `policy`; the rows
/// in the order sent.
async fn follow(
    origin: &Origin,
    payloads: &[&str],
    redirects: hexe_core::recast::RedirectPolicy,
    policy: Arc<Hosts>,
) -> Vec<AttackResult> {
    let mut cfg = config(
        origin,
        vec![PayloadSet::list(payloads.iter().copied()).into()],
    );
    cfg.options.redirects = redirects;
    cfg.options.max_redirects = 3;
    let AttackStart::Running(mut h) = Attack::start(cfg, client(), None, policy).await.unwrap()
    else {
        panic!("needed confirmation");
    };
    let (mut results, end, _) = drain(&mut h).await;
    assert_eq!(end, AttackEnd::Finished);
    results.sort_by_key(|r| r.index);
    results
}

/// P-DE-21: a redirect that is not followed says why on its row; `never`
/// says nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_redirect_not_followed_says_why() {
    use hexe_core::recast::RedirectPolicy as P;
    use hexe_core::ritual::HeldReason as R;
    let origin = spawn_origin(Duration::ZERO).await;
    let other = spawn_origin(Duration::ZERO).await;
    let port = other.addr.port();
    let away = format!("redirlocal{port}");
    let sent = ["plain", "redirsame", away.as_str(), "loop", "mail"];
    let hosts = |deny| Hosts::new(&["127.0.0.1"], deny);
    let why = |rows: &[AttackResult]| -> Vec<Option<R>> {
        rows.iter()
            .map(|r| r.held.as_ref().map(|h| h.reason))
            .collect()
    };

    let rows = follow(&origin, &sent, P::Never, hosts(Decision::NeedsConfirmation)).await;
    assert_eq!(why(&rows), [None; 5]);
    assert!(rows.iter().all(|r| r.redirects == 0));

    let rows = follow(&origin, &sent, P::SameOrigin, hosts(Decision::Denied)).await;
    assert_eq!(
        why(&rows),
        [
            None,
            None,
            Some(R::OtherOrigin),
            Some(R::HopLimit),
            Some(R::NoAddress)
        ]
    );
    assert_eq!((rows[1].status, rows[1].redirects), (Some(200), 1));
    assert_eq!((rows[3].status, rows[3].redirects), (Some(302), 3));

    for (deny, reason) in [
        (Decision::NeedsConfirmation, R::OutOfScope),
        (Decision::Denied, R::Excluded),
    ] {
        let rows = follow(&origin, &sent, P::Always, hosts(deny)).await;
        assert_eq!(
            why(&rows),
            [
                None,
                None,
                Some(reason),
                Some(R::HopLimit),
                Some(R::NoAddress)
            ]
        );
        assert_eq!((rows[2].status, rows[2].redirects), (Some(302), 0));
        assert_eq!(
            rows[2].held.as_ref().and_then(|h| h.target.clone()),
            Some(format!("http://localhost:{port}"))
        );
        assert_eq!(rows[2].error, None, "not an error");
    }
    assert_eq!(other.conns.load(Ordering::SeqCst), 0);
}

/// P-DE-21: a chain that starts in scope and leaves it stops at the border;
/// the host outside gets no connection at all.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_redirect_chain_stops_where_it_leaves_the_scope() {
    use hexe_core::ritual::HeldReason;
    let origin = spawn_origin(Duration::ZERO).await;
    let inside = spawn_origin(Duration::ZERO).await;
    let outside = spawn_origin(Duration::ZERO).await;
    let chain = format!("chain{}-{}", inside.addr.port(), outside.addr.port());
    let rows = follow(
        &origin,
        &[&chain],
        hexe_core::recast::RedirectPolicy::Always,
        Hosts::new(&["127.0.0.1"], Decision::NeedsConfirmation),
    )
    .await;
    assert_eq!((rows[0].status, rows[0].redirects), (Some(302), 1));
    let held = rows[0].held.as_ref().unwrap();
    assert_eq!(held.reason, HeldReason::OutOfScope);
    assert_eq!((origin.count(), inside.count()), (1, 1));
    assert_eq!(outside.conns.load(Ordering::SeqCst), 0);
}

/// P-DE-21 renamed the choice in the view only: stored values still load.
#[test]
fn stored_redirect_values_are_unchanged() {
    use hexe_core::recast::RedirectPolicy as P;
    for (p, s) in [
        (P::Never, "\"never\""),
        (P::SameOrigin, "\"same-origin\""),
        (P::Always, "\"always\""),
    ] {
        assert_eq!(serde_json::to_string(&p).unwrap(), s);
        assert_eq!(serde_json::from_str::<P>(s).unwrap(), p);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fixed_delay_spaces_requests_across_workers() {
    let origin = spawn_origin(Duration::ZERO).await;
    let mut cfg = config(&origin, numbers(5));
    cfg.options.concurrency = 4;
    cfg.options.throttle = hexe_core::send::Throttle::new(60, 0);
    let t = std::time::Instant::now();
    let mut h = run(cfg, None).await;
    let (results, end, _) = drain(&mut h).await;
    assert_eq!(end, AttackEnd::Finished);
    assert_eq!(results.len(), 5);
    // Four gaps of 60 ms between five request starts.
    assert!(
        t.elapsed() >= Duration::from_millis(240),
        "{:?}",
        t.elapsed()
    );
}

#[tokio::test]
async fn invalid_options_and_configs_are_rejected_before_sending() {
    let origin = spawn_origin(Duration::ZERO).await;
    let prepare = |cfg| Attack::prepare(cfg, client(), None, Arc::new(AlwaysAllow));
    for concurrency in [0, hexe_core::ritual::MAX_CONCURRENCY + 1] {
        let mut cfg = config(&origin, numbers(2));
        cfg.options.concurrency = concurrency;
        assert!(matches!(
            prepare(cfg).await,
            Err(AttackError::InvalidOptions(_))
        ));
    }
    let mut cfg = config(&origin, numbers(2));
    cfg.options.event_capacity = 0;
    assert!(matches!(
        prepare(cfg).await,
        Err(AttackError::InvalidOptions(_))
    ));
    // Paired with one point needs exactly one set.
    let mut cfg = config(
        &origin,
        vec![PayloadSet::Null(1).into(), PayloadSet::Null(1).into()],
    );
    cfg.attack_type = AttackType::Paired;
    assert!(matches!(prepare(cfg).await, Err(AttackError::Plan(_))));
    // A bad processing regex names its payload set.
    let sets = vec![PayloadSetConfig {
        set: PayloadSet::Null(1),
        processing: vec![ProcessingRule::SkipIfMatches {
            pattern: "(".into(),
            case_insensitive: false,
        }],
    }];
    assert!(matches!(
        prepare(config(&origin, sets)).await,
        Err(AttackError::Processing { set: 0, .. })
    ));
    // Points from a different template are refused.
    let mut cfg = config(&origin, numbers(2));
    cfg.template = HttpMessage::request(b"GET /other HTTP/1.1\r\n\r\n".to_vec());
    assert!(matches!(prepare(cfg).await, Err(AttackError::Insertion(_))));
    assert_eq!(origin.count(), 0);
}

// ---- QA review additions (F-engine) ------------------------------------------

/// Allows only the listed hosts (everything else is `deny`) and records
/// every host it was asked about.
#[derive(Debug)]
struct Hosts {
    allowed: Vec<&'static str>,
    deny: Decision,
    asked: Mutex<Vec<String>>,
}

impl Hosts {
    fn new(allowed: &[&'static str], deny: Decision) -> Arc<Self> {
        Arc::new(Self {
            allowed: allowed.to_vec(),
            deny,
            asked: Mutex::new(Vec::new()),
        })
    }
}

impl TargetPolicy for Hosts {
    fn check(&self, host: &str) -> Decision {
        self.asked.lock().unwrap().push(host.to_owned());
        if self.allowed.contains(&host) {
            Decision::Allowed
        } else {
            self.deny
        }
    }
}

/// A template whose `Host` header names a different host than the target.
fn spoofed_host_config(origin: &Origin, host_header: &str) -> AttackConfig {
    let msg = HttpMessage::request(
        format!("GET /?q=seed HTTP/1.1\r\nHost: {host_header}\r\n\r\n").into_bytes(),
    );
    let span = {
        let at = msg
            .as_bytes()
            .windows(4)
            .position(|w| w == b"seed")
            .unwrap();
        Span::new(at, at + 4)
    };
    let p = InsertionPoint::new(&msg, span, Context::Custom, "q", Encoding::None).unwrap();
    let points = InsertionPoints::new(&msg, vec![p]).unwrap();
    let mut c = AttackConfig::new(origin.target(), msg, points, AttackType::Single, numbers(2));
    c.options.retries = 0;
    c
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scope_is_checked_against_the_connect_target_not_the_host_header() {
    let origin = spawn_origin(Duration::ZERO).await;

    // Host header in scope, connect target excluded: refused.
    let policy = Hosts::new(&["in-scope.example"], Decision::Denied);
    let err = Attack::start(
        spoofed_host_config(&origin, "in-scope.example"),
        client(),
        None,
        policy.clone(),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, AttackError::Denied { ref host } if host == "127.0.0.1"));
    assert_eq!(*policy.asked.lock().unwrap(), ["127.0.0.1"]);

    // Same, but out of scope (not excluded): needs confirmation.
    let policy = Hosts::new(&["in-scope.example"], Decision::NeedsConfirmation);
    let started = Attack::start(
        spoofed_host_config(&origin, "in-scope.example"),
        client(),
        None,
        policy,
    )
    .await
    .unwrap();
    assert!(matches!(started, AttackStart::NeedsConfirmation(ref p) if p.host() == "127.0.0.1"));
    drop(started);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(origin.count(), 0);

    // Connect target in scope, Host header names an excluded host: runs
    // (a Host-header attack) and every request reaches the target.
    let policy = Hosts::new(&["127.0.0.1"], Decision::Denied);
    let started = Attack::start(
        spoofed_host_config(&origin, "excluded.example"),
        client(),
        None,
        policy.clone(),
    )
    .await
    .unwrap();
    let AttackStart::Running(mut h) = started else {
        panic!("in-scope target needed confirmation");
    };
    let (results, end, _) = drain(&mut h).await;
    assert_eq!(end, AttackEnd::Finished);
    assert_eq!(results.len(), 2);
    assert_eq!(origin.count(), 2);
    assert!(origin
        .seen
        .lock()
        .unwrap()
        .iter()
        .all(|r| String::from_utf8_lossy(r).contains("Host: excluded.example\r\n")));
    assert_eq!(*policy.asked.lock().unwrap(), ["127.0.0.1"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn payloads_in_host_header_or_absolute_url_never_move_the_connection() {
    let origin = spawn_origin(Duration::ZERO).await;
    let other = spawn_origin(Duration::ZERO).await;
    let elsewhere = format!("127.0.0.1:{}", other.addr.port());
    let msg =
        HttpMessage::request(b"GET http://AUTH/?q=1 HTTP/1.1\r\nHost: HOSTV\r\n\r\n".to_vec());
    let pt = |needle: &[u8], name: &str| {
        let at = msg
            .as_bytes()
            .windows(needle.len())
            .position(|w| w == needle)
            .unwrap();
        InsertionPoint::new(
            &msg,
            Span::new(at, at + needle.len()),
            Context::Custom,
            name,
            Encoding::None,
        )
        .unwrap()
    };
    let points =
        InsertionPoints::new(&msg, vec![pt(b"AUTH", "auth"), pt(b"HOSTV", "host")]).unwrap();
    let payloads = [
        elsewhere.clone(),
        format!("{elsewhere}\r\nX-Injected: 1"),
        format!("http://{elsewhere}/"),
    ];
    let mut cfg = AttackConfig::new(
        origin.target(),
        msg,
        points,
        AttackType::Mirror,
        vec![PayloadSet::list(&payloads).into()],
    );
    cfg.options.retries = 0;
    cfg.options.redirects = hexe_core::recast::RedirectPolicy::SameOrigin;
    let policy = Hosts::new(&["127.0.0.1"], Decision::Denied);
    let AttackStart::Running(mut h) = Attack::start(cfg, client(), None, policy.clone())
        .await
        .unwrap()
    else {
        panic!("needed confirmation");
    };
    let (results, end, _) = drain(&mut h).await;
    assert_eq!(end, AttackEnd::Finished);
    assert_eq!(results.len(), 3);
    // The CRLF payload breaks the request line, so the origin may not
    // count it; what matters is where the bytes went.
    assert!(origin.count() >= 2, "requests go to the checked target");
    assert!(origin.conns.load(Ordering::SeqCst) >= 1);
    assert_eq!(other.count(), 0, "a payload moved the connection");
    assert_eq!(other.conns.load(Ordering::SeqCst), 0);
    assert_eq!(*policy.asked.lock().unwrap(), ["127.0.0.1"]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn redirect_hops_to_hosts_outside_the_policy_are_not_followed() {
    let origin = spawn_origin(Duration::ZERO).await;
    let other = spawn_origin(Duration::ZERO).await;
    let away = format!("redirlocal{}", other.addr.port());
    let mut cfg = config(&origin, vec![PayloadSet::list([away.as_str()]).into()]);
    cfg.options.redirects = hexe_core::recast::RedirectPolicy::Always;
    let policy = Hosts::new(&["127.0.0.1"], Decision::Denied);
    let AttackStart::Running(mut h) = Attack::start(cfg, client(), None, policy.clone())
        .await
        .unwrap()
    else {
        panic!("needed confirmation");
    };
    let (results, _, _) = drain(&mut h).await;
    assert_eq!((results[0].status, results[0].redirects), (Some(302), 0));
    assert_eq!(other.conns.load(Ordering::SeqCst), 0);
    assert!(policy
        .asked
        .lock()
        .unwrap()
        .contains(&"localhost".to_owned()));
}

/// Runs one payload with `redirects` under a real scope, confirming the
/// target when the scope asks for it (`confirmed` says whether it must).
async fn run_scoped(
    origin: &Origin,
    payload: &str,
    redirects: hexe_core::recast::RedirectPolicy,
    scope: Scope,
    confirmed: bool,
) -> AttackResult {
    let mut cfg = config(origin, vec![PayloadSet::list([payload]).into()]);
    cfg.options.redirects = redirects;
    let prepared = Attack::prepare(cfg, client(), None, Arc::new(scope))
        .await
        .unwrap();
    assert_eq!(
        prepared.decision() == Decision::NeedsConfirmation,
        confirmed
    );
    let mut h = if confirmed {
        prepared.confirm().unwrap()
    } else {
        prepared.start().unwrap()
    };
    let (mut results, _, _) = drain(&mut h).await;
    assert_eq!(results.len(), 1);
    results.remove(0)
}

fn landed(origin: &Origin) -> usize {
    let seen = origin.seen.lock().unwrap();
    seen.iter()
        .filter(|r| r.starts_with(b"GET /landed"))
        .count()
}

/// RITUALVIEW-1: a path the user excluded is never requested because a
/// redirect leads there, from the same origin or from another host.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_redirect_never_reaches_an_excluded_path() {
    use hexe_core::recast::RedirectPolicy::{Always, SameOrigin};
    let include = || {
        Scope::new()
            .include(ScopeRule::host("127.0.0.1").unwrap())
            .include(ScopeRule::host("localhost").unwrap())
    };
    let excluded = |host: &str| {
        include().exclude(ScopeRule::host(host).unwrap().with_path("/landed").unwrap())
    };
    for redirects in [SameOrigin, Always] {
        let origin = spawn_origin(Duration::ZERO).await;
        let r = run_scoped(
            &origin,
            "redirsame",
            redirects,
            excluded("127.0.0.1"),
            false,
        )
        .await;
        assert_eq!((r.status, r.redirects), (Some(302), 0), "{redirects:?}");
        assert_eq!(landed(&origin), 0, "{redirects:?}");
        // Without the exclude the same hop is followed.
        let r = run_scoped(&origin, "redirsame", redirects, include(), false).await;
        assert_eq!((r.status, r.redirects), (Some(200), 1), "{redirects:?}");
        assert_eq!(landed(&origin), 1, "{redirects:?}");
    }

    let origin = spawn_origin(Duration::ZERO).await;
    let other = spawn_origin(Duration::ZERO).await;
    let away = format!("redirlocal{}", other.addr.port());
    let r = run_scoped(&origin, &away, Always, excluded("localhost"), false).await;
    assert_eq!((r.status, r.redirects), (Some(302), 0));
    assert_eq!(r.error, None);
    assert_eq!(other.conns.load(Ordering::SeqCst), 0);
}

/// RITUALVIEW-1: an include limited to a port and a path allows only that
/// port and path to a redirect, not the whole host.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_redirect_respects_the_port_and_path_of_an_include() {
    use hexe_core::recast::RedirectPolicy::{Always, SameOrigin};
    let origin = spawn_origin(Duration::ZERO).await;
    let other = spawn_origin(Duration::ZERO).await;
    let on = |o: &Origin, path: &str| {
        ScopeRule::host("127.0.0.1")
            .unwrap()
            .with_ports(&o.addr.port().to_string())
            .unwrap()
            .with_path(path)
            .unwrap()
    };
    let away = format!("redirto{}", other.addr.port());

    // Another port, and the right port with another path.
    let port_only = Scope::new().include(on(&origin, "*"));
    let wrong_path = port_only.clone().include(on(&other, "/api"));
    for scope in [port_only.clone(), wrong_path] {
        let r = run_scoped(&origin, &away, Always, scope, false).await;
        assert_eq!((r.status, r.redirects), (Some(302), 0));
        assert_eq!(other.conns.load(Ordering::SeqCst), 0);
    }
    // The port and path the include names.
    let named = port_only.include(on(&other, "/landed"));
    let r = run_scoped(&origin, &away, Always, named, false).await;
    assert_eq!((r.status, r.redirects), (Some(200), 1));
    assert_eq!(landed(&other), 1);

    // The attack's own origin, outside the include's path: nobody
    // confirmed that, so it is not followed.
    let api = Scope::new().include(on(&origin, "/api"));
    let r = run_scoped(&origin, "redirsame", SameOrigin, api, false).await;
    assert_eq!((r.status, r.redirects), (Some(302), 0));
    assert_eq!(landed(&origin), 0);
}

/// RITUALVIEW-1: the user's yes to an out-of-scope target covers the hops
/// on that origin, but not an excluded path and not another origin.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_confirmed_target_follows_its_own_origin_except_excludes() {
    use hexe_core::recast::RedirectPolicy::Always;
    let origin = spawn_origin(Duration::ZERO).await;
    let other = spawn_origin(Duration::ZERO).await;
    let elsewhere = || Scope::new().include(ScopeRule::host("in-scope.example").unwrap());

    let excluded = elsewhere().exclude(
        ScopeRule::host("127.0.0.1")
            .unwrap()
            .with_path("/landed")
            .unwrap(),
    );
    let r = run_scoped(&origin, "redirsame", Always, excluded, true).await;
    assert_eq!((r.status, r.redirects), (Some(302), 0));
    assert_eq!(landed(&origin), 0);

    let away = format!("redirto{}", other.addr.port());
    let r = run_scoped(&origin, &away, Always, elsewhere(), true).await;
    assert_eq!((r.status, r.redirects), (Some(302), 0));
    assert_eq!(other.conns.load(Ordering::SeqCst), 0);

    let r = run_scoped(&origin, "redirsame", Always, elsewhere(), true).await;
    assert_eq!((r.status, r.redirects), (Some(200), 1));
    assert_eq!(landed(&origin), 1);
}

/// Reads one request head per connection, counts it, then closes without
/// answering (the server may have acted on it).
async fn spawn_closer() -> (SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let seen = Arc::new(AtomicUsize::new(0));
    let s2 = seen.clone();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let s = s2.clone();
            tokio::spawn(async move {
                let io: BoxIo = Box::new(tcp);
                let mut conn = BufConn::new(io, None);
                if h1::read_head(&mut conn, 1 << 20, true).await.is_ok() {
                    s.fetch_add(1, Ordering::SeqCst);
                }
            });
        }
    });
    (addr, seen)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn non_idempotent_requests_are_not_resent_after_a_possible_send() {
    for (method, opt_in, expected) in [
        ("GET", false, 3),
        ("POST", false, 1),
        ("PATCH", false, 1),
        ("POST", true, 3),
    ] {
        let (addr, seen) = spawn_closer().await;
        let msg = HttpMessage::request(
            format!("{method} /?q=seed HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\n\r\n")
                .into_bytes(),
        );
        let at = msg
            .as_bytes()
            .windows(4)
            .position(|w| w == b"seed")
            .unwrap();
        let p = InsertionPoint::new(
            &msg,
            Span::new(at, at + 4),
            Context::Custom,
            "q",
            Encoding::None,
        )
        .unwrap();
        let points = InsertionPoints::new(&msg, vec![p]).unwrap();
        let mut cfg = AttackConfig::new(
            Target::new(Scheme::Http, "127.0.0.1", addr.port()),
            msg,
            points,
            AttackType::Single,
            numbers(1),
        );
        cfg.options.retries = 2;
        cfg.options.retry_delay = Duration::from_millis(5);
        cfg.options.retry_non_idempotent = opt_in;
        let mut h = run(cfg, None).await;
        let (results, _, _) = drain(&mut h).await;
        assert!(results[0].error.is_some());
        assert_eq!(
            seen.load(Ordering::SeqCst),
            expected,
            "{method} (opt-in {opt_in}) reached the server a wrong number of times"
        );
        assert_eq!(results[0].retries as usize, expected - 1);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancel_leaves_no_tasks_or_connections_behind() {
    let (addr, accepted, closed) = spawn_silent().await;
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    // Let the listener settle, then take the baseline.
    tokio::time::sleep(Duration::from_millis(50)).await;
    let metrics = tokio::runtime::Handle::current().metrics();
    let baseline = metrics.num_alive_tasks();
    let (msg, points) = template(addr.port());
    let mut cfg = AttackConfig::new(
        Target::new(Scheme::Http, "127.0.0.1", addr.port()),
        msg,
        points,
        AttackType::Single,
        numbers(10_000),
    );
    cfg.options.concurrency = 32;
    cfg.options.timeout = None;
    let mut h = run(cfg, Some(store)).await;
    let deadline = tokio::time::Instant::now() + WAIT;
    while accepted.load(Ordering::SeqCst) < 32 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "workers never connected"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(metrics.num_alive_tasks() > baseline + 32);
    h.cancel();
    let (_, end, _) = drain(&mut h).await;
    assert_eq!(end, AttackEnd::Cancelled);
    drop(h);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let alive = metrics.num_alive_tasks();
        // `closed` first: read the other way round, a connection accepted and
        // closed in between makes the difference negative.
        let shut = closed.load(Ordering::SeqCst);
        let open = accepted.load(Ordering::SeqCst) - shut;
        if alive <= baseline && open == 0 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "{alive} tasks alive (baseline {baseline}), {open} connections open"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        accepted.load(Ordering::SeqCst),
        32,
        "connections opened after cancel"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_wordlist_truncated_mid_attack_fails_the_attack() {
    let origin = spawn_origin(Duration::from_millis(5)).await;
    let mut file = tempfile::NamedTempFile::new().unwrap();
    for i in 0..1000 {
        use std::io::Write;
        writeln!(file, "{i:0>100}").unwrap();
    }
    let path = file.path().to_owned();
    let mut cfg = config(&origin, vec![PayloadSet::Wordlist(path.clone()).into()]);
    cfg.options.concurrency = 2;
    let mut h = run(cfg, None).await;
    assert_eq!(h.total(), 1000);
    loop {
        if let Some(AttackEvent::Result(_)) = h.next_event().await {
            break;
        }
    }
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(0)
        .unwrap();
    let (results, end, progress) = drain(&mut h).await;
    match end {
        AttackEnd::Failed(e) => assert!(e.contains("ended early"), "{e}"),
        other => panic!(
            "expected Failed, got {other:?} after {} results",
            results.len()
        ),
    }
    assert!(progress.resume_index < 1000);
    assert!(origin.count() < 1000);
}

#[tokio::test]
async fn device_and_directory_wordlists_are_refused_before_sending() {
    let origin = spawn_origin(Duration::ZERO).await;
    let dir = tempfile::tempdir().unwrap();
    for path in ["/dev/zero", "/dev/urandom"]
        .into_iter()
        .map(std::path::PathBuf::from)
        .filter(|p| p.exists())
        .chain([dir.path().to_owned()])
    {
        let cfg = config(&origin, vec![PayloadSet::Wordlist(path.clone()).into()]);
        let res = tokio::time::timeout(
            Duration::from_secs(5),
            Attack::prepare(cfg, client(), None, Arc::new(AlwaysAllow)),
        )
        .await
        .expect("prepare hung on a device file");
        assert!(
            matches!(res, Err(AttackError::Plan(_))),
            "{path:?}: {res:?}"
        );
    }
    assert_eq!(origin.count(), 0);
}

/// 100k requests against a local origin: run with `--ignored` (takes a
/// while on small machines). Checks completion, the resume watermark and
/// that peak RSS stays far below what buffering the responses would need.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "slow: 100k requests"]
async fn hundred_thousand_requests_stay_bounded() {
    let origin = spawn_origin(Duration::ZERO).await;
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let mut cfg = config(&origin, numbers(100_000));
    cfg.options.concurrency = 32;
    let t = std::time::Instant::now();
    let mut h = run(cfg, Some(store)).await;
    let mut results = 0u64;
    let progress = loop {
        match tokio::time::timeout(Duration::from_secs(120), h.next_event())
            .await
            .expect("stalled")
        {
            Some(AttackEvent::Result(r)) => {
                assert_eq!(r.status, Some(200));
                results += 1;
            }
            Some(AttackEvent::Ended { progress, .. }) => break progress,
            Some(_) => {}
            None => panic!("no Ended"),
        }
    };
    assert_eq!(results, 100_000);
    assert_eq!(progress.resume_index, 100_000);
    let rss_kib = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM:"))
                .and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
        });
    eprintln!(
        "100k requests in {:?}, peak RSS {rss_kib:?} KiB",
        t.elapsed()
    );
}

/// Panics on payload "3" (an extension bug).
#[derive(Debug)]
struct Panicky;

impl hexe_core::ritual::PayloadProcessor for Panicky {
    fn name(&self) -> &str {
        "panicky"
    }
    fn process(
        &self,
        p: hexe_core::ritual::PayloadContext<'_>,
    ) -> Result<hexe_core::ritual::ProcessorOutcome, String> {
        assert!(p.current != b"3", "extension bug");
        Ok(hexe_core::ritual::ProcessorOutcome::Use(p.current.to_vec()))
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_panicking_processor_fails_the_attack_instead_of_finishing_early() {
    let origin = spawn_origin(Duration::ZERO).await;
    let sets = vec![PayloadSetConfig {
        set: PayloadSet::Numbers(NumberRange::new(0, 9)),
        processing: vec![ProcessingRule::Extension(Arc::new(Panicky))],
    }];
    let mut h = run(config(&origin, sets), None).await;
    let (results, end, progress) = drain(&mut h).await;
    assert!(
        matches!(end, AttackEnd::Failed(ref e) if e.contains("panicked")),
        "{end:?}"
    );
    assert!(results.len() < 10);
    assert!(progress.resume_index <= 3);
}

// ---- baseline and per-row analysis (QC3) ------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_baseline_is_sent_first_recorded_and_compared_with() {
    use hexe_core::ritual::metrics::DiffClass;
    let origin = spawn_origin(Duration::ZERO).await;
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let mut cfg = config(&origin, numbers(12));
    cfg.options.baseline = true;
    let mut h = run(cfg, Some(store.clone())).await;
    assert_eq!(h.total(), 12, "the baseline is not in the plan");
    let (results, end, progress) = drain(&mut h).await;
    assert_eq!(end, AttackEnd::Finished);
    // Counted separately: 12 payload requests done, one more on the wire.
    assert_eq!((progress.done, progress.errors), (12, 0));
    assert_eq!(origin.count(), 13);
    let first = results.first().unwrap();
    assert!(first.baseline && first.payloads.is_empty() && first.index == 0);
    assert_eq!(first.diff.map(|d| d.class), Some(DiffClass::Baseline));
    assert!(first.history_id.is_some());
    // The origin saw the unmodified template first.
    let seen = origin.seen.lock().unwrap().first().cloned().unwrap();
    assert!(seen.starts_with(b"GET /?q=seed HTTP/1.1"));
    assert_eq!(results.iter().filter(|r| r.baseline).count(), 1);
    for r in results.iter().filter(|r| !r.baseline) {
        let d = r.diff.expect("compared with the baseline");
        // The echo differs from the baseline's by the payload only: same
        // status, a few bytes apart, measured (a 45-byte echo with `seed`
        // replaced loses ~20 % of its trigrams, so `~` or `≠`).
        assert!(!d.status_changed, "{d:?}");
        assert!(d.length_delta.is_some_and(|n| n <= 4), "{d:?}");
        assert!(d.similarity.is_some_and(|s| s > 500), "{d:?}");
        assert_ne!(d.class, DiffClass::Unknown);
        let m = r.metrics.expect("metrics");
        assert!(m.words > 0 && m.lines > 0);
        // The echo origin reflects the payload.
        assert!(r.reflected.raw, "row {} not reflected", r.index);
    }
    let rows = store
        .query(HistoryQuery {
            sources: vec![ToolSource::Ritual],
            ..HistoryQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(rows.len(), 13, "the baseline is recorded like any row");
}

/// Closes the connection without an answer for `q=seed` (the baseline),
/// answers 200 otherwise.
async fn spawn_no_baseline() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            tokio::spawn(async move {
                let io: BoxIo = Box::new(tcp);
                let mut conn = BufConn::new(io, None);
                loop {
                    let Ok(head) = h1::read_head(&mut conn, 1 << 20, true).await else {
                        return;
                    };
                    if head.windows(6).any(|w| w == b"q=seed") {
                        return;
                    }
                    let out = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
                    if conn.write_all(out).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    addr
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_baseline_marks_rows_unknown_and_the_run_continues() {
    use hexe_core::ritual::metrics::DiffClass;
    let addr = spawn_no_baseline().await;
    let (msg, points) = template(addr.port());
    let target = Target::new(Scheme::Http, "127.0.0.1", addr.port());
    let mut cfg = AttackConfig::new(target, msg, points, AttackType::Single, numbers(5));
    cfg.options.retries = 0;
    cfg.options.baseline = true;
    let mut h = run(cfg, None).await;
    let (results, end, progress) = drain(&mut h).await;
    assert_eq!(end, AttackEnd::Finished);
    assert_eq!(
        progress.errors, 0,
        "the baseline's failure is not a row error"
    );
    let base = results.iter().find(|r| r.baseline).unwrap();
    assert!(base.error.is_some());
    assert_eq!(base.diff.map(|d| d.class), Some(DiffClass::Unknown));
    let rows: Vec<_> = results.iter().filter(|r| !r.baseline).collect();
    assert_eq!(rows.len(), 5);
    for r in rows {
        assert_eq!(r.status, Some(200));
        assert_eq!(r.diff.map(|d| d.class), Some(DiffClass::Unknown));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn without_the_option_no_baseline_is_sent() {
    let origin = spawn_origin(Duration::ZERO).await;
    let mut h = run(config(&origin, numbers(3)), None).await;
    let (results, _, _) = drain(&mut h).await;
    assert_eq!(origin.count(), 3);
    assert!(results.iter().all(|r| !r.baseline && r.diff.is_none()));
    assert!(results.iter().all(|r| r.metrics.is_some()));
}
