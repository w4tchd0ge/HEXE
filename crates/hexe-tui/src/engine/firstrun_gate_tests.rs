//! FIRSTRUN: `[scanner] active_checks` is one gate in the engine. Off, no
//! entry point offers or starts a check that sends: the insertion
//! dropdown, Quick Cast, the out-of-band list, the profiles' runner, a
//! quick scan, a rerun. A missing key means on; intrusive needs active;
//! the example project keeps its own; the switch applies at once. And the
//! catalogue the first-start card counts from.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use hexe_core::http::HttpMessage;
use hexe_core::insertion::{discover_with, DiscoverOptions, InsertionPoint};
use hexe_core::net::{Scheme, Target};
use hexe_core::scanner::{ScanTask, TaskState};
use hexe_core::scope::{Scope, ScopeRule};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::{
    CheckClass, EngineNotice, RequestId, ScanRequest, ScanUpdate, ACTIVE_OFF, INTRUSIVE_OFF,
};
use crate::testkit::engine::{RealEngine, WAIT};

const SEARCH: &[u8] = b"GET /search?q=shoes HTTP/1.1\r\nHost: t.test\r\n\r\n";
const REDEEM: &[u8] = b"POST /api/1/coupons/redeem HTTP/1.1\r\nHost: t.test\r\n\
Content-Type: application/x-www-form-urlencoded\r\nContent-Length: 14\r\n\r\ncode=WELCOME10";

fn point(raw: &[u8], name: &str) -> (HttpMessage, InsertionPoint) {
    let msg = HttpMessage::request(raw.to_vec());
    let d = discover_with(
        &msg,
        DiscoverOptions {
            headers: true,
            host: true,
            structural: true,
        },
    );
    let p = match name.strip_prefix('@') {
        Some(label) => d
            .structural
            .into_iter()
            .find(|p| p.context.taxonomy() == label),
        None => d.points.into_iter().find(|p| p.name == name),
    }
    .unwrap_or_else(|| panic!("no point `{name}`"));
    (msg, p)
}

async fn engine() -> RealEngine {
    let rig = RealEngine::start().await;
    let deadline = tokio::time::Instant::now() + WAIT;
    while rig
        .engine
        .handle()
        .scanner_registry()
        .get("reflected-input")
        .is_none()
    {
        assert!(tokio::time::Instant::now() < deadline, "no checks");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    rig
}

/// A loopback origin counting requests.
async fn origin() -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let h = h.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match sock.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(chunk.get(..n).unwrap_or_default()),
                    }
                }
                h.fetch_add(1, Ordering::SeqCst);
                let _ = sock
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            });
        }
    });
    (port, hits)
}

async fn wait_end(rig: &mut RealEngine, id: RequestId) -> (Option<ScanTask>, Option<String>) {
    let deadline = tokio::time::Instant::now() + WAIT;
    let mut last = None;
    loop {
        let n = match tokio::time::timeout_at(deadline, rig.rx.recv()).await {
            Ok(Some(n)) => n,
            Ok(None) => panic!("channel closed"),
            Err(_) => panic!("scan {id} never ended"),
        };
        if let EngineNotice::Scan { scan, update } = n {
            if scan != id {
                continue;
            }
            match update {
                ScanUpdate::Task(t) => last = Some(*t),
                ScanUpdate::Rejected(r) => return (last, Some(r)),
                ScanUpdate::Ended { .. } => return (last, None),
                _ => {}
            }
        }
    }
}

/// A missing key means on (nothing changes for a user who had HEXE
/// before); off, every list of offered checks is empty and the held-back
/// ones are counted for the menus' one greyed row; intrusive needs active.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn off_offers_no_check_anywhere() {
    let rig = engine().await;
    let h = rig.engine.handle();
    let (_, q) = point(SEARCH, "q");
    let (_, method) = point(REDEEM, "@method");
    assert!(h.active_checks() && !h.intrusive_checks());
    let offered = h.scanner_checks(&q).len();
    assert!(offered > 0 && !h.scanner_checks_any().is_empty());
    assert_eq!(h.scanner_active_hidden(&q), 0);

    h.configure_scan_classes(false, true);
    assert!(!h.active_checks());
    assert!(!h.intrusive_checks(), "an intrusive check is an active one");
    for p in [&q, &method] {
        assert!(
            h.scanner_checks(p).is_empty(),
            "the dropdown offers a check"
        );
        assert!(h.scanner_checks_need_oracle(p).is_empty());
        assert_eq!(h.scanner_intrusive_hidden(p), 0, "one row, not two");
    }
    assert!(
        h.scanner_checks_any().is_empty(),
        "Quick Cast offers a check"
    );
    assert!(h.scanner_active_hidden(&q) >= offered);
    assert!(h.scanner_active_hidden(&method) >= 1);
    let profiles = h.scanner_profiles().expect("profiles");
    assert!(profiles.iter().all(|p| p.id() != "state-changing"));

    // Applied at once, both ways.
    h.configure_scan_classes(true, false);
    assert!(h.active_checks() && !h.intrusive_checks());
    assert_eq!(h.scanner_checks(&q).len(), offered);
    h.configure_scan_classes(true, true);
    assert!(h.intrusive_checks());
    assert!(h.scanner_checks(&q).len() >= offered);
    assert_eq!(h.scanner_active_hidden(&q), 0);
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Off, a quick scan and a rerun are refused with zero requests and the
/// reason that says where the switch is; on again, the same check runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn off_starts_no_scan_and_on_starts_it_again() {
    let (port, hits) = origin().await;
    let mut rig = engine().await;
    let h = rig.engine.handle();
    let rule = ScopeRule::host("127.0.0.1")
        .expect("rule")
        .with_ports(&port.to_string())
        .expect("ports");
    h.scope().set(Scope::new().include(rule));
    let target = Target::new(Scheme::Http, "127.0.0.1", port);
    let check = h
        .scanner_registry()
        .get("reflected-input")
        .cloned()
        .expect("check");
    let (msg, q) = point(SEARCH, "q");
    let request = || ScanRequest::new(target.clone(), msg.clone(), q.clone(), check.clone());

    h.configure_scan_classes(false, false);
    let scan = h.scan_quick(request());
    let (task, why) = wait_end(&mut rig, scan).await;
    assert_eq!(why.as_deref(), Some(ACTIVE_OFF));
    assert!(ACTIVE_OFF.contains("Your setup") && ACTIVE_OFF.contains("Settings"));
    let task = task.expect("a task row");
    assert!(
        matches!(&task.state, TaskState::Rejected { reason } if reason == ACTIVE_OFF),
        "{:?}",
        task.state
    );
    assert_eq!(task.requests_sent, 0);
    let again = h.scan_quick(ScanRequest::rerun((*task.spec).clone(), task.id.clone()));
    let (_, why) = wait_end(&mut rig, again).await;
    assert_eq!(why.as_deref(), Some(ACTIVE_OFF), "a rerun is refused too");
    assert_eq!(hits.load(Ordering::SeqCst), 0, "a probe reached the origin");

    // An intrusive check with active on and intrusive off names its own
    // switch.
    h.configure_scan_classes(true, false);
    let intrusive = h
        .scanner_registry()
        .get("limit-overrun")
        .cloned()
        .expect("check");
    let (rmsg, m) = point(REDEEM, "@method");
    let scan = h.scan_quick(ScanRequest::new(target.clone(), rmsg, m, intrusive));
    let (_, why) = wait_end(&mut rig, scan).await;
    assert_eq!(why.as_deref(), Some(INTRUSIVE_OFF));
    assert_eq!(hits.load(Ordering::SeqCst), 0);

    // On: the active check runs.
    let scan = h.scan_quick(request());
    let (task, why) = wait_end(&mut rig, scan).await;
    assert_eq!(why, None, "refused with active checks on");
    assert!(task.expect("task").requests_sent > 0);
    assert!(hits.load(Ordering::SeqCst) > 0);
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The example project keeps active checks on whatever the config says:
/// the tutorial's Scan chapter runs against the demo shop on loopback.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_example_project_keeps_active_checks_on() {
    let rig = RealEngine::start_with(crate::engine::notice::UI_CHANNEL_CAPACITY, |o| {
        o.example = Some(crate::engine::example::ExampleOptions::default());
    })
    .await;
    let h = rig.engine.handle();
    h.configure_scan_classes(false, true);
    assert!(h.active_checks(), "the demo shop can be scanned");
    assert!(!h.intrusive_checks(), "and never intrusively");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The catalogue lists every loaded check once with its class; its counts
/// are the registry's and the passive runner's, and every shipped check is
/// marked built in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_catalogue_counts_what_is_loaded() {
    let rig = engine().await;
    let h = rig.engine.handle();
    let catalog = h.scanner_catalog();
    let count = |class| catalog.iter().filter(|e| e.class == class).count();
    let probes = hexe_core::scanner::load_builtin_checks().expect("built-ins");
    let intrusive = probes.iter().filter(|c| c.is_intrusive()).count();
    assert_eq!(count(CheckClass::Intrusive), intrusive);
    assert_eq!(count(CheckClass::Active), probes.len() - intrusive);
    let passive = hexe_core::scanner::passive::builtins::builtin_passive_ids().expect("ids");
    assert_eq!(count(CheckClass::Passive), passive.len());
    let mut ids: Vec<&str> = catalog.iter().map(|e| e.id.as_str()).collect();
    ids.sort_unstable();
    let n = ids.len();
    ids.dedup();
    assert_eq!(ids.len(), n, "a check is listed twice");
    assert!(catalog.iter().all(|e| e.builtin && !e.name.is_empty()));
    assert!(catalog
        .iter()
        .all(|e| (e.class == CheckClass::Passive) == e.max_requests.is_none()));
    // The switches do not change what is listed, only what may run.
    h.configure_scan_classes(false, false);
    assert_eq!(h.scanner_catalog().len(), n);
    rig.shutdown(Duration::from_secs(3)).await;
}
