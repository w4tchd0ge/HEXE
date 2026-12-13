//! SC8.c wiring tests that need the crate's insides: the runner fills
//! `{{canary}}`, leaves its watch in the [`TracerBook`] and never judges the
//! plant's own response; the book's insert-time path reads only in-scope
//! responses; plants survive the task book's round trip.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use super::check::{Check, NoFileResolver};
use super::outcome::Verdict;
use super::runner::{InsertionTarget, ScanRunner};
use super::task::{ScanId, ScanSpec, TaskBook};
use super::tracer::{StoredInputTracer, TracerBook, TracerPlant, TRACER_MATCHER_ID};
use crate::canary::{Canary, CanaryEngine, CanaryId, HitCursor};
use crate::findings::Severity;
use crate::history::{HistoryId, ToolSource};
use crate::http::{HttpMessage, Span};
use crate::insertion::{Context, InsertionPoint};
use crate::matcher::{PayloadView, TransactionId};
use crate::net::{Client, ClientConfig, Scheme, Target};
use crate::scope::{Scope, ScopeRule};
use crate::send::SendEngine;

fn tracer_check() -> Check {
    Check::from_toml(
        super::check::STORED_INPUT_TRACER_CHECK.as_bytes(),
        &NoFileResolver,
    )
    .expect("the tracer check loads")
}

/// A server that echoes each request's first line in its body (so the plant
/// is reflected in band) and counts requests holding `hexeTRACE:cnry_`.
async fn echo_server() -> (std::net::SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let hits = Arc::new(AtomicUsize::new(0));
    let counted = hits.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let counted = counted.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let got = buf.get(..n).unwrap_or_default();
                let marker = b"hexeTRACE:cnry_";
                if got.windows(marker.len()).any(|w| w == marker) {
                    counted.fetch_add(1, Ordering::SeqCst);
                }
                let line = got.split(|b| *b == b'\r').next().unwrap_or_default();
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    line.len()
                );
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.write_all(line).await;
            });
        }
    });
    (addr, hits)
}

fn runner() -> ScanRunner {
    ScanRunner::new(SendEngine::new(
        Client::new(ClientConfig::default()).expect("client"),
    ))
}

fn at(addr: std::net::SocketAddr) -> InsertionTarget {
    InsertionTarget::template(
        Target::new(Scheme::Http, addr.ip().to_string(), addr.port()),
        HttpMessage::request(
            b"GET /?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\r\n".to_vec(),
        ),
    )
}

fn shop() -> Target {
    Target::new(Scheme::Http, "shop.test", 80)
}

fn scope_of(host: &str) -> Scope {
    Scope::new().include(ScopeRule::host(host).expect("rule"))
}

fn page_with(payload: &[u8]) -> Vec<u8> {
    let mut resp = b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<li>".to_vec();
    resp.extend_from_slice(payload);
    resp.extend_from_slice(b"</li>");
    resp
}

/// Without a tracer attached nothing is planted: no watch could ever see
/// the marker, so nothing is sent.
#[tokio::test]
async fn a_canary_check_without_a_tracer_sends_nothing() {
    let (addr, sent) = echo_server().await;
    let id = ScanId::generate();
    let report = runner()
        .run(
            &tracer_check(),
            &at(addr),
            id.as_str(),
            &CancellationToken::new(),
        )
        .await
        .expect("runs");
    assert!(report.verdict.inconclusive(), "{:?}", report.verdict);
    assert_eq!(report.requests_sent, 0);
    assert_eq!(sent.load(Ordering::SeqCst), 0);
}

/// The run plants one marker, leaves its watch and its scan-owned canary,
/// and does not judge the plant's own echoing response. A later in-scope
/// row whose response holds the marker raw is a late issue naming both
/// rows; out of scope, or on the request side only, nothing.
#[tokio::test]
async fn the_runner_plants_and_the_book_judges_a_later_row() {
    let (addr, sent) = echo_server().await;
    let book = Arc::new(TracerBook::new());
    let canaries = Arc::new(CanaryEngine::new());
    let id = ScanId::generate();
    let check = tracer_check();
    let report = runner()
        .with_tracer(book.clone(), canaries.clone())
        .run(&check, &at(addr), id.as_str(), &CancellationToken::new())
        .await
        .expect("runs");
    assert_eq!(sent.load(Ordering::SeqCst), 1, "one marker went out");
    match &report.verdict {
        Verdict::Inconclusive { reason } => {
            assert!(
                reason.starts_with("marker planted in 1 request(s)"),
                "{reason}"
            );
        }
        other => panic!("the plant's own echo was judged: {other:?}"),
    }
    assert_eq!(book.len(), 1);
    assert_eq!(canaries.scan_owned_count(), 1);
    assert!(canaries.tab_canaries().is_empty(), "hidden from the tab");
    let plants = book.plants_of(&id);
    assert_eq!(plants.len(), 1);
    let payload = plants[0].transformed.clone();
    assert!(payload.starts_with(b"<hexeTRACE:cnry_") && payload.ends_with(b">"));

    // A later proxy row on another URL shows the stored value.
    let request = b"GET /profile/42 HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec();
    let response = page_with(&payload);
    let row = HistoryId(9_001);
    let later = SystemTime::now() + Duration::from_secs(1200);
    canaries.scan(row, &ToolSource::Proxy, &request, Some(&response));
    assert!(canaries.tab_hits().is_empty(), "not a tab hit");

    let out = book.observe(
        &canaries,
        &scope_of("other.test"),
        row,
        &ToolSource::Proxy,
        &shop(),
        later,
        &request,
        Some(&response),
    );
    assert!(out.is_empty(), "an out-of-scope row was judged");

    let out = book.observe(
        &canaries,
        &scope_of("shop.test"),
        row,
        &ToolSource::Proxy,
        &shop(),
        later,
        &request,
        Some(&response),
    );
    assert_eq!(out.len(), 1);
    let traced = &out[0];
    assert_eq!(traced.scan, id);
    assert_eq!(traced.issue.severity, Severity::Medium);
    assert!(traced.issue.is_late());
    assert_eq!(traced.issue.hit.matcher_id.as_str(), TRACER_MATCHER_ID);
    assert_eq!(traced.issue.hit.txns.len(), 2, "plant and surfacing");
    assert_eq!(traced.issue.hit.txns[1].0, 9_001);
    assert!(traced.late_by >= Duration::from_secs(1100));

    // The marker only in a later request: quiet.
    let mut resent = b"GET /search?q=".to_vec();
    resent.extend_from_slice(&payload);
    resent.extend_from_slice(b" HTTP/1.1\r\nHost: shop.test\r\n\r\n");
    let row = HistoryId(9_002);
    let plain = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec();
    canaries.scan(row, &ToolSource::Recast, &resent, Some(&plain));
    let out = book.observe(
        &canaries,
        &scope_of("shop.test"),
        row,
        &ToolSource::Recast,
        &shop(),
        later,
        &resent,
        Some(&plain),
    );
    assert!(out.is_empty(), "a marker in a request was judged");

    // The task is deleted: the watch and its canary go.
    assert!(book.remove(&id, &canaries));
    assert!(book.is_empty());
    assert_eq!(canaries.scan_owned_count(), 0);
}

/// Plants ride the task book's JSONL and the watch (and its canary) is
/// rebuilt from the reloaded tasks.
#[test]
fn plants_survive_the_task_book_and_rebuild_the_watch() {
    let check = tracer_check();
    let msg = HttpMessage::request(b"GET /x?q=abc HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec());
    let point = InsertionPoint::from_selection(&msg, Span::new(9, 12)).expect("point");
    let spec = ScanSpec::new(shop(), msg, point, check);
    let mut tasks = TaskBook::default();
    let task = tasks.create(spec, None, 1_000);
    let token = crate::canary::CanaryId::generate().expect("token");
    let payload = format!("<hexeTRACE:{token}>").into_bytes();
    let plant = super::tracer::PersistedPlant {
        canary: token.to_string(),
        raw: payload.clone(),
        transformed: payload.clone(),
        txn: 7,
        planted_unix_ms: 1_700_000_000_000,
    };
    let huge = super::tracer::PersistedPlant {
        raw: vec![b'a'; super::tracer::MAX_PLANT_BYTES + 1],
        ..plant.clone()
    };
    tasks.update(&task.id, |t| {
        t.state = super::task::TaskState::Inconclusive {
            reason: "marker planted".to_owned(),
        };
        t.plants = vec![plant.clone(), huge];
    });

    let (reloaded, report) = TaskBook::from_jsonl_bytes(tasks.to_jsonl().as_bytes());
    assert_eq!(report.loaded, 1);
    let back = reloaded.get(&task.id).expect("the task");
    assert_eq!(back.plants, vec![plant], "an oversized plant is not kept");

    let book = TracerBook::new();
    let canaries = CanaryEngine::new();
    assert_eq!(book.rebuild(reloaded.tasks(), &canaries), 1);
    assert_eq!(canaries.scan_owned_count(), 1);
    assert_eq!(canaries.owner_of(&token), Some(task.id.clone()));

    let request = b"GET /profile/42 HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec();
    let response = page_with(&payload);
    let row = HistoryId(8);
    canaries.scan(row, &ToolSource::Proxy, &request, Some(&response));
    let out = book.observe(
        &canaries,
        &scope_of("shop.test"),
        row,
        &ToolSource::Proxy,
        &shop(),
        SystemTime::now(),
        &request,
        Some(&response),
    );
    assert_eq!(out.len(), 1, "the rebuilt watch traces");
    assert_eq!(out[0].scan, task.id);
}

/// The shipped check file is intrusive, plants a benign marker around the
/// token and stays within two requests.
#[test]
fn the_shipped_check_is_intrusive_and_benign() {
    let check = tracer_check();
    assert_eq!(check.id(), "stored-input-tracer");
    assert!(check.is_intrusive());
    assert!(check.uses_canary() && !check.uses_nonce());
    assert_eq!(check.payloads(), [b"<hexeTRACE:{{canary}}>".to_vec()]);
    assert_eq!(check.run_config().max_requests, 2);
}

/// A check that plants `{{canary}}` with nothing to grade a surfacing is a
/// load error.
#[test]
fn a_canary_check_needs_a_reflect_member() {
    let text = r#"
        [check]
        id = "t"
        kind = "single"
        class = "intrusive"
        payloads = ["<hexeTRACE:{{canary}}>"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["x"]
    "#;
    let err = Check::from_toml(text.as_bytes(), &NoFileResolver).expect_err("refused");
    assert!(
        err.to_string().contains("needs a `reflect` member"),
        "{err}"
    );
}

// --- regressions (SC8.c fix round) -------------------------------------------

/// A benign plant for `canary` at `txn` (the full `<hexeTRACE:…>` payload).
fn regression_plant(canary: CanaryId, txn: i64) -> TracerPlant {
    let payload = format!("<hexeTRACE:{}>", canary.as_str()).into_bytes();
    TracerPlant {
        canary,
        payload: PayloadView::transformed(payload.clone(), payload),
        insertion: Context::from_taxonomy("param.value").expect("context"),
        txn: TransactionId(txn),
        planted_at: SystemTime::UNIX_EPOCH,
    }
}

/// Completing (removing) a watch with many plants must rebuild the canary
/// automaton **once**, not once per plant. Fails today: `TracerBook::remove`
/// loops `remove_canary`, which rebuilds (and bumps `builds`) each time — on
/// the insert/proxy worker.
#[test]
fn batch_remove_triggers_one_rebuild() {
    let check = tracer_check();
    let scan = ScanId::generate();
    let first = regression_plant(CanaryId::generate().expect("token"), 0);
    let mut watch =
        StoredInputTracer::from_check(&check, scan.clone(), first.canary.clone(), first)
            .expect("the tracer check leaves a watch");
    for n in 1..64i64 {
        watch.add_plant(regression_plant(CanaryId::generate().expect("token"), n));
    }

    let engine = CanaryEngine::new();
    let book = TracerBook::new();
    book.register(watch, &engine);
    assert_eq!(
        engine.scan_owned_count(),
        64,
        "64 scan-owned canaries planted"
    );

    let before = engine.builds();
    assert!(book.remove(&scan, &engine), "the watch was removed");
    let rebuilds = engine.builds() - before;
    assert_eq!(
        rebuilds, 1,
        "batch remove rebuilt the automaton {rebuilds} times, want 1 (per-plant loop)"
    );
}

/// QA-2878: a scan-owned (tracer) canary surfacing must not light Ritual's
/// `◆` reflected flag — the `txns_hit_since` / `has_hits` / `hits_for` paths
/// must exclude it the way `hits_since` (the graph follower) already does.
/// Fails today: only `hits_since` filters scan-owned hits.
#[test]
fn scan_owned_hit_excluded_from_ritual_flag() {
    let engine = CanaryEngine::new();
    let user = Canary::create("user").expect("canary");
    let user_tok = user.id.clone();
    engine.add_canary(user);
    let owned_tok = CanaryId::generate().expect("token");
    engine.add_canaries(vec![Canary::scan_owned(
        owned_tok.clone(),
        ScanId::generate(),
    )]);

    let req = b"GET / HTTP/1.1\r\nHost: h\r\n\r\n";
    let user_resp = format!("HTTP/1.1 200 OK\r\n\r\n{}", user_tok.as_str());
    let owned_resp = format!("HTTP/1.1 200 OK\r\n\r\n{}", owned_tok.as_str());
    assert!(
        engine.scan(
            TransactionId(1),
            &ToolSource::Ritual,
            req,
            Some(user_resp.as_bytes())
        ) >= 1,
        "the user canary surfaced"
    );
    assert!(
        engine.scan(
            TransactionId(2),
            &ToolSource::Ritual,
            req,
            Some(owned_resp.as_bytes())
        ) >= 1,
        "the scan-owned canary surfaced"
    );

    // The graph follower already filters scan-owned (baseline for parity).
    let page = engine.hits_since(HitCursor::default(), 100);
    assert!(
        page.hits.iter().any(|h| h.txn == TransactionId(1)),
        "the user hit reaches the graph follower"
    );
    assert!(
        !page.hits.iter().any(|h| h.txn == TransactionId(2)),
        "the graph follower already drops scan-owned hits"
    );

    // Ritual's `◆` paths must drop the scan-owned hit the same way.
    assert!(
        engine.has_hits(TransactionId(1)),
        "a user hit lights the flag"
    );
    assert!(
        !engine.has_hits(TransactionId(2)),
        "QA-2878: a scan-owned hit lit Ritual's flag via has_hits"
    );
    assert!(
        engine.hits_for(TransactionId(2)).is_empty(),
        "QA-2878: hits_for returns a scan-owned hit"
    );
    let since = engine.txns_hit_since(HitCursor::default());
    assert!(
        since.txns.contains(&TransactionId(1)),
        "the user hit is reported to Ritual"
    );
    assert!(
        !since.txns.contains(&TransactionId(2)),
        "QA-2878: txns_hit_since reported a scan-owned hit to Ritual"
    );
}
