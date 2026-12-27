//! SC5 tests first (coordinator decision 3, 2026-12-07): the Apprentice's
//! `run_check` passes scan-time parameters (`[check.params]`). A check with
//! a required parameter is refused before any probe when the agent leaves
//! it out, and runs with it when given. Loopback only.

use std::sync::atomic::AtomicUsize;

use hexe_core::http::HttpMessage;
use hexe_core::net::Scheme;
use hexe_core::scope::{Scope, ScopeRule};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;
use crate::testkit::engine::RealEngine;

const T: Duration = Duration::from_secs(2);

/// A non-intrusive check with one required parameter read in its payload.
const PARAM_CHECK: &str = r#"
[check]
id = "sc5-agent-params"
kind = "single"
contexts = ["param.value"]
payloads = ["hexeAgent{{params.marker}}"]
[check.params.marker]
label = "Marker suffix"
required = true
[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "signature"
  patterns = ["never-there-sc5"]
[check.run]
calibrate = false
"#;

/// A loopback origin answering `200 ok`, counting requests and keeping
/// their request lines.
async fn origin() -> (u16, Arc<AtomicUsize>, Arc<StdMutex<Vec<String>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let lines = Arc::new(StdMutex::new(Vec::new()));
    let (h, l) = (hits.clone(), lines.clone());
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let (h, l) = (h.clone(), l.clone());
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
                let first = String::from_utf8_lossy(&buf)
                    .lines()
                    .next()
                    .unwrap_or("")
                    .to_owned();
                l.lock().unwrap().push(first);
                let _ = s
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            });
        }
    });
    (port, hits, lines)
}

fn entry_to(port: u16) -> NewEntry {
    let req = format!("GET /a?id=1 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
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

fn args(params: &[(&str, &str)]) -> RunCheckArgs {
    RunCheckArgs {
        request_id: 1,
        check_id: "sc5-agent-params".into(),
        point: Some("id".into()),
        params: params
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn run_check_without_a_required_param_is_refused_before_any_probe() {
    let check = hexe_core::scanner::Check::from_toml(
        PARAM_CHECK.as_bytes(),
        &hexe_core::scanner::NoFileResolver,
    )
    .unwrap_or_else(|e| panic!("unimplemented: [check.params] does not load: {e}"));
    let (port, hits, lines) = origin().await;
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
    let tools = Arc::new(handle.apprentice().build_tools().unwrap());
    let t2 = tools.tier2.as_ref().expect("tier 2");
    // Wait for the background registry, then add the test check to it.
    wait_for(|| t2.checks.get().get("reflected-input").is_some()).await;
    let mut reg = (*t2.checks.get()).clone();
    reg.push(check);
    t2.checks.set(reg);

    // Left out: refused, naming the parameter; nothing reaches the origin.
    let refused = tools.run_check(args(&[])).await;
    match &refused {
        Err(e) => assert!(
            format!("{e:?} {e}").contains("marker"),
            "the refusal names no parameter: {e}"
        ),
        Ok(out) => panic!("unimplemented: ran without a required parameter: {out:?}"),
    }
    assert_eq!(hits.load(Ordering::SeqCst), 0, "a probe was sent");

    // Given: the check runs with the agent's value.
    let out = tools
        .run_check(args(&[("marker", "XYZ")]))
        .await
        .expect("runs with its parameter");
    assert!(out.requests_sent >= 1, "{out:?}");
    assert!(
        lines
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("hexeAgentXYZ")),
        "unimplemented: the agent's value did not reach the payload: {:?}",
        lines.lock().unwrap()
    );
    rig.shutdown(T).await;
}
