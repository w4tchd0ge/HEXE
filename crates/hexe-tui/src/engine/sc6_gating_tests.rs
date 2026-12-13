//! SC6 tests first (pass 2, `class = "intrusive"` end to end, operator
//! side): the three race and rate checks go through the existing intrusive
//! gates — hidden from the insertion dropdown and Quick Cast unless
//! `[scanner] intrusive_checks` is on (and counted in the `+ N intrusive`
//! row while off), refused by a quick scan and a Rerun while off with zero
//! requests — and the `state-changing` profile is offered only while the
//! flag is on and is never bundled into another offered profile. Fails now
//! only with `unknown check` / a missing profile.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use hexe_core::http::HttpMessage;
use hexe_core::insertion::{discover_with, DiscoverOptions, InsertionPoint};
use hexe_core::net::{Scheme, Target};
use hexe_core::scanner::{Check, ScanTask, TaskState};
use hexe_core::scope::{Scope, ScopeRule};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::{EngineNotice, RequestId, ScanRequest, ScanUpdate};
use crate::testkit::engine::{RealEngine, WAIT};

/// The SC6 checks (plan §7).
const SC6_CHECKS: &[&str] = &["limit-overrun", "parallel-divergence", "rate-limit-missing"];
/// The intrusive profile plan §3 SC6 names.
const STATE_CHANGING: &str = "state-changing";

const REDEEM: &[u8] = b"POST /api/1/coupons/redeem HTTP/1.1\r\nHost: t.test\r\n\
Content-Type: application/x-www-form-urlencoded\r\nContent-Length: 14\r\n\r\ncode=WELCOME10";
const LOGIN: &[u8] = b"POST /api/1/login HTTP/1.1\r\nHost: t.test\r\n\
Content-Type: application/x-www-form-urlencoded\r\nContent-Length: 40\r\n\r\n\
username=hexe-user&password=hexeWr0ngPass";

/// The point `name` of `raw` (`@<label>` = a structural point by label).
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
    .unwrap_or_else(|| panic!("HARNESS ERROR: no point `{name}`"));
    (msg, p)
}

/// Where each SC6 check is offered (defaults accepted from pass 1).
fn point_for(check: &str) -> (HttpMessage, InsertionPoint) {
    match check {
        "limit-overrun" => point(REDEEM, "@method"),
        _ => point(LOGIN, "password"),
    }
}

async fn wait_registry(rig: &RealEngine) {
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
}

fn sc6_check(rig: &RealEngine, id: &str) -> Check {
    rig.engine
        .handle()
        .scanner_registry()
        .get(id)
        .cloned()
        .unwrap_or_else(|| panic!("unknown check `{id}`"))
}

async fn engine(flag: bool) -> RealEngine {
    let rig = RealEngine::start_with(crate::engine::notice::UI_CHANNEL_CAPACITY, |o| {
        o.intrusive_checks = flag;
    })
    .await;
    wait_registry(&rig).await;
    rig
}

/// The dropdown (`scanner_checks`) and Quick Cast (`scanner_checks_any`)
/// hide every SC6 check while intrusive checks are off and count it in the
/// `+ N intrusive` row; with the flag on they offer it and hide nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_dropdown_offers_the_sc6_checks_only_with_intrusive_checks() {
    for flag in [false, true] {
        let rig = engine(flag).await;
        let h = rig.engine.handle();
        for id in SC6_CHECKS {
            let _ = sc6_check(&rig, id);
            let (_, p) = point_for(id);
            let offered = h.scanner_checks(&p).iter().any(|c| c.id() == *id);
            let any = h.scanner_checks_any().iter().any(|c| c.id() == *id);
            assert_eq!(
                offered, flag,
                "{id}: offered in the dropdown with the flag {flag}"
            );
            assert_eq!(
                any, flag,
                "{id}: offered by Quick Cast with the flag {flag}"
            );
            let hidden = h.scanner_intrusive_hidden(&p);
            if flag {
                assert_eq!(hidden, 0, "{id}: hidden count with the flag on");
            } else {
                assert!(hidden >= 1, "{id}: not counted in `+ N intrusive`");
            }
        }
        rig.shutdown(Duration::from_secs(3)).await;
    }
}

/// `state-changing` is offered only with intrusive checks on; no other
/// offered profile bundles an SC6 (or any intrusive) check either way.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn state_changing_is_offered_only_with_intrusive_checks() {
    for flag in [false, true] {
        let rig = engine(flag).await;
        let h = rig.engine.handle();
        let offered = h.scanner_profiles().expect("profiles load");
        let has = offered.iter().any(|p| p.id() == STATE_CHANGING);
        assert_eq!(
            has,
            flag,
            "unimplemented: `{STATE_CHANGING}` offered = {has} with the flag {flag}: {:?}",
            offered.iter().map(|p| p.id()).collect::<Vec<_>>()
        );
        for p in offered.iter().filter(|p| p.id() != STATE_CHANGING) {
            let mut reg = (*h.scanner_registry()).clone();
            p.register_into(&mut reg);
            for c in p.selected_checks(&reg) {
                assert!(
                    !c.is_intrusive() && !SC6_CHECKS.contains(&c.id()),
                    "profile `{}` bundles `{}`",
                    p.id(),
                    c.id()
                );
            }
        }
        rig.shutdown(Duration::from_secs(3)).await;
    }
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

/// Waits for scan `id` to end: its last task snapshot and the rejection
/// reason, if it was rejected.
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

/// With intrusive checks off, a quick scan of each SC6 check (a remembered
/// check id, `s` repeats the last one) and a Rerun of its task are refused
/// by the intrusive gate with zero requests.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn quick_scan_and_rerun_refuse_the_sc6_checks_while_off() {
    let (port, hits) = origin().await;
    let mut rig = engine(false).await;
    let rule = ScopeRule::host("127.0.0.1")
        .expect("rule")
        .with_ports(&port.to_string())
        .expect("ports");
    rig.engine.handle().scope().set(Scope::new().include(rule));
    for id in SC6_CHECKS {
        let check = sc6_check(&rig, id);
        let (msg, p) = point_for(id);
        let req = ScanRequest::new(Target::new(Scheme::Http, "127.0.0.1", port), msg, p, check);
        let scan = rig.engine.handle().scan_quick(req);
        let (task, why) = wait_end(&mut rig, scan).await;
        let why =
            why.unwrap_or_else(|| panic!("{id}: a quick scan ran while intrusive checks are off"));
        assert!(
            why.contains("Intrusive"),
            "{id}: refused, but not by the gate: {why}"
        );
        let task = task.unwrap_or_else(|| panic!("{id}: no task snapshot"));
        assert!(
            matches!(&task.state, TaskState::Rejected { reason } if reason.contains("Intrusive")),
            "{id}: {:?}",
            task.state
        );
        assert_eq!(task.requests_sent, 0, "{id}: probes sent");

        let again = rig
            .engine
            .handle()
            .scan_quick(ScanRequest::rerun((*task.spec).clone(), task.id.clone()));
        let (_, why) = wait_end(&mut rig, again).await;
        let why = why.unwrap_or_else(|| panic!("{id}: a Rerun ran while intrusive checks are off"));
        assert!(
            why.contains("Intrusive"),
            "{id}: rerun refused, but not by the gate: {why}"
        );
    }
    assert_eq!(hits.load(Ordering::SeqCst), 0, "a probe reached the origin");
    rig.shutdown(Duration::from_secs(3)).await;
}
