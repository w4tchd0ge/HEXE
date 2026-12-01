//! The scanner's out-of-band hook (H4 / M8) against a local HTTP target and
//! the in-process [`MemoryBackend`] (the real `hexe-oracle` server is covered
//! end to end in `crates/hexe-oracle/tests/e2e.rs`): a target that "looks up"
//! the planted payload fires the `callback` matcher and the issue carries the
//! interaction; a silent target is inconclusive, never not-matched; no Oracle
//! means inconclusive with nothing sent; scope and the budget still hold.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use hexe_core::http::HttpMessage;
use hexe_core::insertion::Context;
use hexe_core::net::{Client, ClientConfig, Scheme, Target};
use hexe_core::oast::{InteractionKind, MemoryBackend, OastBackend as _, Payload, ServerLocation};
use hexe_core::scanner::{
    Check, CheckRegistry, ClientProbe, InsertionTarget, NoFileResolver, ScanRunner, Verdict,
};
use hexe_core::scope::{Scope, ScopeRule, SharedScope};
use hexe_core::send::SendEngine;

type Handler = Arc<dyn Fn(&[u8]) + Send + Sync>;

/// A target that answers 200 to everything and calls `on_request` first.
async fn target_server(on_request: Handler) -> (std::net::SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = Arc::new(AtomicUsize::new(0));
    let count = served.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = listener.accept().await else {
                break;
            };
            let on_request = on_request.clone();
            let count = count.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut tmp).await {
                        Ok(0) | Err(_) => return,
                        Ok(n) => buf.extend_from_slice(&tmp[..n]),
                    }
                }
                count.fetch_add(1, Ordering::SeqCst);
                on_request(&buf);
                let _ = s
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            });
        }
    });
    (addr, served)
}

fn engine() -> SendEngine {
    SendEngine::new(Client::new(ClientConfig::default()).unwrap())
}

fn insertion(addr: std::net::SocketAddr) -> InsertionTarget {
    InsertionTarget::template(
        Target::new(Scheme::Http, addr.ip().to_string(), addr.port()),
        HttpMessage::request(
            b"GET /fetch?url={{payload.transformed}} HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec(),
        ),
    )
    .with_context(Context::ParamValue)
}

/// The built-in proof check with a short wait (tests).
fn oob_check() -> Check {
    let src = hexe_core::scanner::builtin_check_files()
        .iter()
        .find(|(name, _)| *name == "oob-interaction-probe.toml")
        .map(|(_, src)| *src)
        .expect("shipped");
    let src = src.replace("oast_wait_secs = 10", "oast_wait_secs = 1");
    Check::from_toml(src.as_bytes(), &NoFileResolver).unwrap()
}

fn scope_for_loopback() -> SharedScope {
    SharedScope::new(Scope::new().include(ScopeRule::host("127.0.0.1").unwrap()))
}

#[tokio::test]
async fn a_target_that_calls_back_fires_the_callback_matcher() {
    let backend = MemoryBackend::new(Some(ServerLocation::new("oast.test")));
    let client = backend.create_client().await.unwrap();
    let client: Arc<dyn hexe_core::oast::OastClient> = Arc::from(client);
    let probe = Arc::new(ClientProbe::new(client));

    // The "vulnerable" target resolves whatever host it was handed.
    let server_side = backend.clone();
    let (addr, served) = target_server(Arc::new(move |req: &[u8]| {
        let text = String::from_utf8_lossy(req);
        if let Some((id, _)) = Payload::parse_any(&text) {
            let p = Payload::new(id, None, Some(ServerLocation::new("oast.test"))).unwrap();
            server_side.simulate(&p, InteractionKind::Dns);
            server_side.simulate(&p, InteractionKind::Http);
        }
    }))
    .await;

    let runner = ScanRunner::new(engine())
        .with_scope(scope_for_loopback())
        .with_oast(probe.clone());
    let report = runner
        .run(
            &oob_check(),
            &insertion(addr),
            "s1",
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    let issue = report.issue().expect("matched");
    assert_eq!(issue.check_id, "oob-interaction");
    assert!(issue.confidence > 0.9);
    assert!(!issue.oast.is_empty(), "the interaction is evidence");
    assert!(issue.oast.iter().any(|e| e.kind == InteractionKind::Dns));
    // The probe's payload id is the planted one.
    let planted = String::from_utf8_lossy(&issue.payload.raw).into_owned();
    assert!(
        planted.contains(issue.oast[0].payload_id.as_str()),
        "{planted}"
    );
    assert!(planted.ends_with(".oast.test/"), "{planted}");
    // One minted payload per payload line, noted with scan · check · point.
    let notes = probe.notes();
    assert_eq!(notes.len(), 2);
    assert!(notes[0]
        .1
        .starts_with("Scan s1 · oob-interaction · param.value · payload 1"));
    // Both payloads were sent (budget unchanged: 2 ≤ max_requests).
    assert_eq!(served.load(Ordering::SeqCst), 2);
    assert_eq!(report.requests_sent, 2);
    // The finding draft names the interaction with typed fields only.
    let draft = issue.to_finding_draft();
    assert!(draft.description.contains("Out-of-band interactions"));
    assert!(draft.description.contains("192.0.2.10"));
}

#[tokio::test]
async fn a_silent_target_is_inconclusive_never_safe() {
    let backend = MemoryBackend::new(Some(ServerLocation::new("oast.test")));
    let client: Arc<dyn hexe_core::oast::OastClient> =
        Arc::from(backend.create_client().await.unwrap());
    let (addr, served) = target_server(Arc::new(|_req: &[u8]| {})).await;
    let runner = ScanRunner::new(engine())
        .with_scope(scope_for_loopback())
        .with_oast(Arc::new(ClientProbe::new(client)));
    let report = runner
        .run(
            &oob_check(),
            &insertion(addr),
            "s2",
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    match &report.verdict {
        Verdict::Inconclusive { reason } => {
            assert!(reason.contains("a miss does not mean"), "{reason}")
        }
        other => panic!("expected inconclusive, got {other:?}"),
    }
    assert_eq!(served.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn without_an_oracle_nothing_is_sent() {
    let (addr, served) = target_server(Arc::new(|_req: &[u8]| {})).await;
    let runner = ScanRunner::new(engine()).with_scope(scope_for_loopback());
    let report = runner
        .run(
            &oob_check(),
            &insertion(addr),
            "s3",
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert!(
        matches!(&report.verdict, Verdict::Inconclusive { reason } if reason.contains("Oracle is not running")),
        "{:?}",
        report.verdict
    );
    assert_eq!(report.requests_sent, 0);
    assert_eq!(served.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn scope_still_gates_out_of_band_checks() {
    let backend = MemoryBackend::new(Some(ServerLocation::new("oast.test")));
    let client: Arc<dyn hexe_core::oast::OastClient> =
        Arc::from(backend.create_client().await.unwrap());
    let (addr, served) = target_server(Arc::new(|_req: &[u8]| {})).await;
    let scope = SharedScope::new(Scope::new().include(ScopeRule::host("example.com").unwrap()));
    let runner = ScanRunner::new(engine())
        .with_scope(scope)
        .with_oast(Arc::new(ClientProbe::new(client)));
    let err = runner
        .run(
            &oob_check(),
            &insertion(addr),
            "s4",
            &CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(err.to_string().contains("not in scope"), "{err}");
    assert_eq!(served.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn the_proof_check_joins_ssrf_shaped_points() {
    let registry = CheckRegistry::builtin().unwrap();
    let ids: Vec<&str> = registry
        .checks_for(&Context::ParamValue)
        .iter()
        .map(|c| c.id())
        .collect();
    assert!(ids.contains(&"oob-interaction"), "{ids:?}");
    // Ships a benign shape only: an Oracle variable, no attack string.
    for p in oob_check().payloads() {
        let text = String::from_utf8_lossy(p);
        assert!(text.contains("{{oast.host}}"), "{text}");
    }
}
