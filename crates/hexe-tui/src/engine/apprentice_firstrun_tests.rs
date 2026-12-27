//! FIRSTRUN: with `[scanner] active_checks` off the agent starts no check
//! either. `run_check`, `scan` and their pre-flights are refused before
//! anything is asked or sent, with words that say whose switch it is; with
//! it on the same check runs. Zero probes reach the origin while off.

use std::sync::atomic::AtomicUsize;

use hexe_core::http::HttpMessage;
use hexe_core::net::Scheme;
use hexe_core::scope::{Scope, ScopeRule};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;
use crate::testkit::engine::RealEngine;

const T: Duration = Duration::from_secs(2);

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
    let req = format!("GET /search?q=shoes HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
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
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !f() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "condition never held"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn assert_active_off<V: std::fmt::Debug>(what: &str, r: &Result<V, ToolError>) {
    match r {
        Err(ToolError::Unavailable(m)) => assert!(
            m.contains("active checks are off")
                && m.contains("nothing was sent")
                && m.contains("only the operator"),
            "{what}: refused, but not by the switch: {m}"
        ),
        other => panic!("{what}: not refused as active-off: {other:?}"),
    }
}

/// Tier 2, the operator's confirm off (so nothing but the switch stands
/// between the agent and a send).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_agent_starts_no_check_while_active_checks_are_off() {
    let (port, hits) = origin().await;
    let rig = RealEngine::start_with(crate::engine::notice::UI_CHANNEL_CAPACITY, |o| {
        o.apprentice = SendPolicy::default().with_confirm_checks(false);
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
        .start_tier(Some("127.0.0.1:0".parse().unwrap()), Tier::Send)
        .unwrap();
    wait_for(|| handle.scanner_registry().get("reflected-input").is_some()).await;
    let tools = Arc::new(handle.apprentice().build_tools().unwrap());
    let check = RunCheckArgs {
        request_id: 1,
        check_id: "reflected-input".into(),
        point: Some("q".into()),
        params: Default::default(),
    };
    let scan = ScanArgs {
        request_id: 1,
        profile: None,
        point: Some("q".into()),
    };

    handle.configure_scan_classes(false, false);
    assert_active_off("run_check", &tools.run_check(check.clone()).await);
    assert_active_off(
        "preflight check",
        &tools.preflight(Preflight::Check(&check)).await,
    );
    assert_active_off("scan", &tools.scan(scan.clone()).await);
    assert_active_off(
        "preflight scan",
        &tools.preflight(Preflight::Scan(&scan)).await,
    );
    assert_eq!(hits.load(Ordering::SeqCst), 0, "a probe was sent");

    // The switch is the engine's, live: tools built before it changed
    // follow it.
    handle.configure_scan_classes(true, false);
    let out = tools
        .run_check(check)
        .await
        .unwrap_or_else(|e| panic!("run_check with active checks on: {e}"));
    assert!(out.requests_sent > 0, "{out:?}");
    assert!(hits.load(Ordering::SeqCst) > 0);
    rig.shutdown(T).await;
}
