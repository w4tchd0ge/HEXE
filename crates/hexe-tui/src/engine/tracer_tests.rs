//! Engine/TUI wiring for the stored-input tracer (SC8.c,
//! `docs/design/scanner-checks-plan.md` §31.1), retroactive tests against a
//! real engine and a loopback origin.
//!
//! The quick scan plants a benign marker (`<hexeTRACE:cnry_…>`); the origin
//! records the planted token and serves it back on a second URL, so a later
//! proxied row carries the surfacing. The tests assert the shipped wiring:
//! the plant rides the task, [`TracerSlot`](super::tracer) sits after Canary
//! on the insert chain and turns an in-scope surfacing into
//! [`EngineNotice::ScanLate`] keyed to the task (no request id), Clear
//! finished drops the watch, and scan-owned canaries stay out of the tab
//! views. Nothing leaves loopback.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use hexe_core::http::{HttpMessage, Span};
use hexe_core::insertion::InsertionPoint;
use hexe_core::net::{Scheme, Target};
use hexe_core::scanner::{Check, ScanTask};
use hexe_core::scope::{Scope, ScopeRule};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::notice::UI_CHANNEL_CAPACITY;
use super::{EngineNotice, RequestId, ScanRequest, ScanUpdate};
use crate::testkit::engine::{roundtrip, RealEngine, WAIT};

/// An engine with intrusive checks enabled (the tracer is intrusive, so the
/// quick-scan gate otherwise refuses to run it).
async fn intrusive_engine() -> RealEngine {
    RealEngine::start_with(UI_CHANNEL_CAPACITY, |o| o.intrusive_checks = true).await
}

/// The benign marker the tracer check plants.
const TRACE_MATCHER: &str = "builtin.stored-input-tracer";

/// A loopback origin that captures the first planted canary token it sees
/// (`cnry_<base62>`) from any request, and serves it back — wrapped in the
/// full `<hexeTRACE:…>` payload — on `/feed`, so a later fetch carries the
/// surfacing. Other paths answer a plain `ok`.
async fn tracer_origin() -> (u16, Arc<Mutex<Option<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let token: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let t = token.clone();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let t = t.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 2048];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match sock.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(chunk.get(..n).unwrap_or_default()),
                    }
                }
                if let Some(tok) = find_token(&buf) {
                    let mut g = t.lock().expect("lock");
                    if g.is_none() {
                        *g = Some(tok);
                    }
                }
                let wants_feed = buf
                    .split(|b| *b == b' ')
                    .nth(1)
                    .is_some_and(|u| u.windows(5).any(|w| w == b"/feed"));
                let body = match (&*t.lock().expect("lock"), wants_feed) {
                    (Some(tok), true) => {
                        format!(
                            "<html><body><p>latest: &lt;x&gt; <hexeTRACE:{tok}></p></body></html>"
                        )
                    }
                    _ => "ok".to_owned(),
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });
    (port, token)
}

/// Finds a `cnry_<base62>` token in a request's bytes (the planted anchor).
fn find_token(buf: &[u8]) -> Option<String> {
    const PRE: &[u8] = b"cnry_";
    let start = buf.windows(PRE.len()).position(|w| w == PRE)?;
    let mut end = start + PRE.len();
    while end < buf.len() && buf[end].is_ascii_alphanumeric() {
        end += 1;
    }
    (end > start + PRE.len()).then(|| String::from_utf8_lossy(&buf[start..end]).into_owned())
}

/// Puts `127.0.0.1:port` in scope.
fn scope_port(rig: &RealEngine, port: u16) {
    let rule = ScopeRule::host("127.0.0.1")
        .expect("rule")
        .with_ports(&port.to_string())
        .expect("ports");
    rig.engine.handle().scope().set(Scope::new().include(rule));
}

/// The built-in stored-input tracer check from the registry.
fn tracer_check(rig: &RealEngine) -> Check {
    rig.engine
        .handle()
        .scanner_registry()
        .get("stored-input-tracer")
        .cloned()
        .expect("the stored-input-tracer built-in is registered")
}

async fn wait_registry(rig: &RealEngine) {
    let deadline = tokio::time::Instant::now() + WAIT;
    while rig.engine.handle().scanner_registry().is_empty() {
        assert!(tokio::time::Instant::now() < deadline, "no checks loaded");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Waits until the number of watched scan-owned canaries is as wanted.
async fn wait_owned(rig: &RealEngine, what: &str, want: impl Fn(usize) -> bool) {
    let deadline = tokio::time::Instant::now() + WAIT;
    while !want(rig.engine.handle().canary().scan_owned_count()) {
        assert!(tokio::time::Instant::now() < deadline, "{what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// A quick scan at `param.value q` against the origin, returning its final
/// task snapshot (the plant run ends inconclusive, leaving a watch).
async fn plant(rig: &mut RealEngine, port: u16) -> ScanTask {
    let msg = HttpMessage::request(b"GET /review?q=abc HTTP/1.1\r\nHost: t.test\r\n\r\n".to_vec());
    let point = InsertionPoint::from_selection(&msg, Span::new(10, 13)).expect("point");
    let req = ScanRequest::new(
        Target::new(Scheme::Http, "127.0.0.1", port),
        msg,
        point,
        tracer_check(rig),
    );
    let id = rig.engine.handle().scan_quick(req);
    wait_task_end(rig, id).await
}

async fn wait_task_end(rig: &mut RealEngine, id: RequestId) -> ScanTask {
    let deadline = tokio::time::Instant::now() + WAIT;
    let mut last: Option<ScanTask> = None;
    loop {
        let n = match tokio::time::timeout_at(deadline, rig.rx.recv()).await {
            Ok(Some(n)) => n,
            Ok(None) => panic!("channel closed"),
            Err(_) => panic!("scan {id} never ended; saw {last:?}"),
        };
        if let EngineNotice::Scan { scan, update } = n {
            if scan != id {
                continue;
            }
            match update {
                ScanUpdate::Task(t) => last = Some(*t),
                ScanUpdate::Ended { .. } | ScanUpdate::Rejected(_) => {
                    return last.expect("a task snapshot before the end");
                }
                _ => {}
            }
        }
    }
}

/// Fetches `/feed` through `proxy`, recording a Proxy row that carries the
/// surfacing of the planted marker. `proxy` is captured before the plant run,
/// which drains (and discards) the listener-running notice.
async fn fetch_feed(proxy: std::net::SocketAddr, origin_port: u16) {
    let origin = format!("127.0.0.1:{origin_port}");
    let req =
        format!("GET http://{origin}/feed HTTP/1.1\r\nHost: {origin}\r\nConnection: close\r\n\r\n");
    let raw = roundtrip(proxy, req.as_bytes()).await;
    assert!(
        raw.windows(5).any(|w| w == b"cnry_"),
        "HARNESS ERROR: the surfacing response did not carry the planted token"
    );
}

/// The plant rides the task and a later in-scope surfacing on a second URL
/// raises `ScanLate` keyed to the task, with both the plant and the surfacing
/// as evidence.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plant_rides_the_scan_and_a_surfacing_raises_scan_late() {
    let (port, _token) = tracer_origin().await;
    let mut rig = intrusive_engine().await;
    wait_registry(&rig).await;
    // Capture the proxy address before the plant run drains the notices.
    let proxy = rig.proxy_addr().await;
    scope_port(&rig, port);

    let task = plant(&mut rig, port).await;
    assert!(
        !task.plants.is_empty(),
        "no plant rode the task (the tracer never planted): {:?}",
        task.state
    );
    assert_eq!(task.spec.check_id, "stored-input-tracer");
    assert_eq!(task.late, 0, "the plant run must not be late yet");

    fetch_feed(proxy, port).await;

    let late = rig
        .wait_for("a stored-input late hit", |n| {
            matches!(n, EngineNotice::ScanLate { .. })
        })
        .await;
    let EngineNotice::ScanLate {
        task,
        issue,
        late_by_ms: _,
    } = late
    else {
        unreachable!()
    };
    assert_eq!(task.spec.check_id, "stored-input-tracer");
    assert!(task.late > 0, "the reopened task is not marked late");
    assert_eq!(
        issue.matcher, TRACE_MATCHER,
        "the late issue is not a stored-input surfacing"
    );
    assert!(
        issue.txns.len() >= 2,
        "the late issue names {} txns, want the plant and the surfacing",
        issue.txns.len()
    );
}

/// Clear finished drops the watch: a surfacing recorded after it no longer
/// raises a late hit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn clear_finished_drops_the_watch() {
    let (port, _token) = tracer_origin().await;
    let mut rig = intrusive_engine().await;
    wait_registry(&rig).await;
    let proxy = rig.proxy_addr().await;
    scope_port(&rig, port);

    let task = plant(&mut rig, port).await;
    assert!(!task.plants.is_empty(), "the tracer never planted");

    // Clear finished prunes the tracer watch (scanner.rs `prune`).
    rig.engine.handle().scan_tasks_clear_finished();
    wait_owned(&rig, "the watch is still there", |n| n == 0).await;

    fetch_feed(proxy, port).await;

    // No ScanLate within a bounded window (the watch is gone).
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        match tokio::time::timeout_at(deadline, rig.rx.recv()).await {
            Ok(Some(EngineNotice::ScanLate { .. })) => {
                panic!("a dropped watch still raised a late hit after Clear finished")
            }
            Ok(Some(_)) => {}
            Ok(None) => panic!("channel closed"),
            Err(_) => break,
        }
    }
}

/// The watch is rebuilt on project open: after a restart, a surfacing still
/// raises a late hit keyed to the stored task.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn restart_rebuilds_the_watch() {
    let (port, _token) = tracer_origin().await;
    let mut rig = intrusive_engine().await;
    wait_registry(&rig).await;
    scope_port(&rig, port);

    let task = plant(&mut rig, port).await;
    assert!(!task.plants.is_empty(), "the tracer never planted");

    let mut rig = rig.restart().await;
    wait_registry(&rig).await;
    // The restart re-emits the listener-running notice; capture it before the
    // fetch.
    let proxy = rig.proxy_addr().await;
    scope_port(&rig, port);
    // The open-time rebuild is spawned after the task book loads.
    wait_owned(&rig, "the watch was not rebuilt", |n| n > 0).await;

    fetch_feed(proxy, port).await;

    let late = rig
        .wait_for("a late hit after restart", |n| {
            matches!(n, EngineNotice::ScanLate { .. })
        })
        .await;
    let EngineNotice::ScanLate { task, issue, .. } = late else {
        unreachable!()
    };
    assert_eq!(task.spec.check_id, "stored-input-tracer");
    assert!(task.late > 0, "the rebuilt watch did not reopen the task");
    assert_eq!(issue.matcher, TRACE_MATCHER);
}

/// The scan-owned canary the plant left is in the matcher but hidden from the
/// tab views the Canary tab and the Apprentice read (`tab_canaries` /
/// `tab_hits`), so it never shows as a user canary.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scan_owned_canary_is_hidden_from_tab_views() {
    let (port, _token) = tracer_origin().await;
    let mut rig = intrusive_engine().await;
    wait_registry(&rig).await;
    scope_port(&rig, port);

    let task = plant(&mut rig, port).await;
    assert!(!task.plants.is_empty(), "the tracer never planted");

    let matcher = rig.engine.handle().canary();
    assert!(
        matcher.scan_owned_count() >= 1,
        "the plant registered no scan-owned canary"
    );
    assert!(
        matcher.canaries().iter().any(|c| c.is_scan_owned()),
        "the scan-owned canary is not in the matcher"
    );
    assert!(
        matcher.tab_canaries().iter().all(|c| !c.is_scan_owned()),
        "a scan-owned canary leaked into the Canary tab / Apprentice list"
    );
}
