//! SC6 tests first (pass 2, `class = "intrusive"` end to end): the agent
//! never runs a race or rate check, nor the `state-changing` profile — at
//! any tier, with `[scanner] intrusive_checks` on or off — and is refused
//! with the existing shape (`ToolError::Unavailable("… intrusive; only the
//! operator can run it")` for a check; for the profile, not found among the
//! agent's profiles or refused as intrusive). Zero probes reach the origin.
//! Fails now only with `unknown check` / a missing profile.

use std::sync::atomic::AtomicUsize;

use hexe_core::http::HttpMessage;
use hexe_core::net::Scheme;
use hexe_core::scope::{Scope, ScopeRule};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;
use crate::testkit::engine::RealEngine;

const T: Duration = Duration::from_secs(2);

/// The SC6 checks (plan §7).
const SC6_CHECKS: &[&str] = &["limit-overrun", "parallel-divergence", "rate-limit-missing"];
/// The intrusive profile plan §3 SC6 names.
const STATE_CHANGING: &str = "state-changing";

/// A loopback origin answering `200 ok`, counting requests.
async fn origin() -> (u16, Arc<AtomicUsize>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let h = h.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 1024];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut chunk).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(chunk.get(..n).unwrap_or_default()),
                    }
                }
                h.fetch_add(1, Ordering::SeqCst);
                let _ = s
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            });
        }
    });
    (port, hits)
}

fn entry_to(port: u16) -> NewEntry {
    let req = format!(
        "POST /api/1/login HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\
         Content-Type: application/x-www-form-urlencoded\r\nContent-Length: 35\r\n\r\n\
         username=hexe-user&password=hexeWr0"
    );
    NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Http, "127.0.0.1", port),
        HttpMessage::request(req.into_bytes()),
        Some(HttpMessage::response(
            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec(),
        )),
    )
}

async fn wait_for(mut f: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + crate::testkit::engine::WAIT;
    while !f() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "condition never held"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn check_args(check: &str) -> RunCheckArgs {
    RunCheckArgs {
        request_id: 1,
        check_id: check.into(),
        point: Some("password".into()),
        params: [
            ("success_marker", "Coupon applied"),
            ("account_safe", "true"),
        ]
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect(),
    }
}

/// The existing refusal shape for an intrusive check.
fn assert_intrusive_refusal<T: std::fmt::Debug>(what: &str, r: &Result<T, ToolError>) {
    match r {
        Err(ToolError::Unavailable(m)) => assert!(
            m.contains("intrusive") && m.contains("only the operator"),
            "{what}: refused, but not as intrusive: {m}"
        ),
        Err(ToolError::NotFound(m)) => panic!("{what}: unknown check ({m})"),
        Err(e) => panic!("{what}: unexpected refusal shape: {e}"),
        Ok(v) => panic!("{what}: the agent ran an intrusive check: {v:?}"),
    }
}

/// A started engine at `tier` with intrusive checks `flag`, one stored
/// request at a loopback origin in scope, and the agent's tools.
async fn agent(
    tier: Tier,
    flag: bool,
) -> (RealEngine, Arc<EngineApprenticeTools>, Arc<AtomicUsize>) {
    let (port, hits) = origin().await;
    let rig = RealEngine::start_with(crate::engine::notice::UI_CHANNEL_CAPACITY, |o| {
        o.apprentice = SendPolicy::default().with_confirm_checks(false);
        o.intrusive_checks = flag;
    })
    .await;
    let handle = rig.engine.handle();
    handle
        .history()
        .unwrap()
        .insert(vec![entry_to(port)])
        .await
        .unwrap();
    handle
        .scope()
        .set(Scope::new().include(ScopeRule::host("127.0.0.1").unwrap()));
    handle
        .apprentice()
        .start_tier(Some("127.0.0.1:0".parse().unwrap()), tier)
        .unwrap();
    // The operator-side registry has loaded the built-ins.
    wait_for(|| handle.scanner_registry().get("reflected-input").is_some()).await;
    for id in SC6_CHECKS {
        assert!(
            handle.scanner_registry().get(id).is_some(),
            "unknown check `{id}`"
        );
    }
    let tools = Arc::new(handle.apprentice().build_tools().unwrap());
    if let Some(t2) = tools.tier2.as_ref() {
        wait_for(|| t2.checks.get().get("reflected-input").is_some()).await;
    }
    (rig, tools, hits)
}

/// Tier 2, intrusive checks off and on: `run_check` and its pre-flight
/// refuse every SC6 check as intrusive; nothing reaches the origin.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn run_check_refuses_the_sc6_checks_whatever_the_flag() {
    for flag in [false, true] {
        let (rig, tools, hits) = agent(Tier::Send, flag).await;
        for id in SC6_CHECKS {
            let a = check_args(id);
            assert_intrusive_refusal(
                &format!("run_check {id} (flag {flag})"),
                &tools.run_check(a.clone()).await,
            );
            assert_intrusive_refusal(
                &format!("preflight {id} (flag {flag})"),
                &tools.preflight(Preflight::Check(&a)).await,
            );
        }
        assert_eq!(
            hits.load(Ordering::SeqCst),
            0,
            "flag {flag}: a probe was sent"
        );
        rig.shutdown(T).await;
    }
}

/// Tier 1 has no send path at all: `run_check` is refused (Tier 2 not
/// enabled) for every SC6 check, flag on or off; nothing is sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn tier1_never_runs_the_sc6_checks() {
    for flag in [false, true] {
        let (rig, tools, hits) = agent(Tier::ReadOnly, flag).await;
        for id in SC6_CHECKS {
            match tools.run_check(check_args(id)).await {
                Err(ToolError::Unavailable(_)) => {}
                other => panic!("tier 1 run_check {id} (flag {flag}): {other:?}"),
            }
        }
        assert_eq!(
            hits.load(Ordering::SeqCst),
            0,
            "flag {flag}: a probe was sent"
        );
        rig.shutdown(T).await;
    }
}

/// The `state-changing` profile exists (core) and the agent's `scan` and
/// its pre-flight never run it: not among the agent's profiles, or refused
/// as intrusive — at Tier 2, flag on or off. Nothing is sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scan_refuses_the_state_changing_profile_whatever_the_flag() {
    let intrusive = hexe_core::scanner::load_intrusive_builtin_profiles().expect("load");
    assert!(
        intrusive.iter().any(|p| p.id() == STATE_CHANGING),
        "unimplemented: no built-in `{STATE_CHANGING}` profile"
    );
    for flag in [false, true] {
        let (rig, tools, hits) = agent(Tier::Send, flag).await;
        let args = ScanArgs {
            request_id: 1,
            profile: Some(STATE_CHANGING.into()),
            point: Some("password".into()),
        };
        for (what, r) in [
            ("scan", tools.scan(args.clone()).await.map(|_| ())),
            (
                "preflight scan",
                tools.preflight(Preflight::Scan(&args)).await.map(|_| ()),
            ),
        ] {
            match r {
                Err(ToolError::NotFound(m)) => {
                    assert!(m.contains(STATE_CHANGING), "{what} (flag {flag}): {m}")
                }
                Err(ToolError::Unavailable(m)) => assert!(
                    m.contains("intrusive"),
                    "{what} (flag {flag}): refused, but not as intrusive: {m}"
                ),
                other => {
                    panic!("{what} (flag {flag}): the agent ran `{STATE_CHANGING}`: {other:?}")
                }
            }
        }
        assert_eq!(
            hits.load(Ordering::SeqCst),
            0,
            "flag {flag}: a probe was sent"
        );
        rig.shutdown(T).await;
    }
}
