//! SC2 engine-level passive tests written by QA (Phase 4): the start-up
//! configuration is applied before the first row is judged, the off→on
//! switch tells the UI and sweeps, and a re-switch does not inflate the
//! occurrence counts (QA-2612). Each drives the real engine.

use std::time::Duration;

use hexe_core::history::{NewEntry, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use hexe_core::scope::{Scope, ScopeRule};

use super::notice::{self, EngineNotice, PassiveSweepUpdate};
use super::{Engine, PassiveConfig};
use crate::testkit::engine::WAIT;
use crate::testkit::RealEngine;

const BANNER: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nServer: Apache/2.4.57 (Unix)\r\nContent-Length: 4\r\n\r\nok!!";

fn row(path: &str, response: &str, extra: &str) -> NewEntry {
    NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Https, "shop.test", 443),
        HttpMessage::request(
            format!("GET {path} HTTP/1.1\r\nHost: shop.test\r\n{extra}\r\n").into_bytes(),
        ),
        Some(HttpMessage::response(response.as_bytes().to_vec())),
    )
}

async fn started(config: PassiveConfig) -> RealEngine {
    let dir = tempfile::tempdir().expect("tempdir");
    let opts = RealEngine::options(dir.path());
    let (tx, rx) = notice::channel(notice::UI_CHANNEL_CAPACITY);
    let engine = Engine::start_bounded(opts, tx, config)
        .await
        .expect("engine start");
    engine
        .handle()
        .scope()
        .set(Scope::new().include(ScopeRule::host("shop.test").expect("rule")));
    RealEngine {
        engine,
        rx,
        dir,
        seen: Vec::new(),
    }
}

fn banners(rig: &RealEngine) -> Vec<usize> {
    rig.engine
        .handle()
        .scan_issue_book()
        .entries()
        .iter()
        .filter(|e| e.key.check_id == "version-banner")
        .map(|e| e.occurrences)
        .collect()
}

/// Inserts `rows` and waits until every one is judged. The start replaces
/// the passive runner once more when it has read the check files, on a busy
/// machine only now: `passive_drain` asks the new runner, while the old one
/// may still hold rows.
pub(super) async fn insert(rig: &RealEngine, rows: Vec<NewEntry>) {
    let handle = rig.engine.handle();
    let before = handle.inner.passive.runner();
    handle
        .history()
        .expect("history")
        .insert(rows)
        .await
        .expect("insert");
    if let Some(runner) = before {
        runner.drain().await;
    }
    handle.passive_drain().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn passive_off_in_the_start_config_judges_no_row() {
    let mut rig = started(PassiveConfig {
        enabled: false,
        trusted_origins: Vec::new(),
        active: true,
    })
    .await;
    assert!(
        !rig.engine.handle().passive_enabled(),
        "config: start config not applied"
    );
    insert(&rig, vec![row("/", BANNER, "")]).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        banners(&rig).is_empty(),
        "config: a row was judged although the start config said passive = false"
    );
    // Switched on: the UI is told, the history is swept, the row is found.
    rig.engine.handle().configure_passive(true, Vec::new());
    rig.wait_for("PassiveSwitched on", |n| {
        matches!(n, EngineNotice::PassiveSwitched { enabled: true })
    })
    .await;
    let done = rig
        .wait_for("sweep done", |n| {
            matches!(
                n,
                EngineNotice::PassiveSweep {
                    update: PassiveSweepUpdate::Done { .. },
                    ..
                }
            )
        })
        .await;
    match done {
        EngineNotice::PassiveSweep {
            update: PassiveSweepUpdate::Done { new, cancelled, .. },
            ..
        } => {
            assert!(!cancelled, "sweep: cancelled");
            assert!(new >= 1, "sweep: the off→on sweep booked nothing new");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        banners(&rig),
        vec![1],
        "sweep: the banner row was not booked once"
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn trusted_origins_in_the_start_config_apply_to_the_first_row() {
    let rig = started(PassiveConfig {
        enabled: true,
        trusted_origins: vec!["https://partner.example".into()],
        active: true,
    })
    .await;
    let cors = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nAccess-Control-Allow-Origin: https://partner.example\r\nAccess-Control-Allow-Credentials: true\r\nContent-Length: 2\r\n\r\n{}";
    insert(
        &rig,
        vec![row("/api/me", cors, "Origin: https://partner.example\r\n")],
    )
    .await;
    let book = rig.engine.handle().scan_issue_book();
    assert!(
        book.entries()
            .iter()
            .all(|e| e.key.check_id != "cors-reflected-origin"),
        "config: the first row was judged without the start config's trusted origins"
    );
    // Sanity: an untrusted origin on the same engine does fire.
    let other = cors.replace("partner.example", "other-site.test");
    insert(
        &rig,
        vec![row(
            "/api/you",
            &other,
            "Origin: https://other-site.test\r\n",
        )],
    )
    .await;
    assert!(
        rig.engine
            .handle()
            .scan_issue_book()
            .entries()
            .iter()
            .any(|e| e.key.check_id == "cors-reflected-origin"),
        "HARNESS ERROR: the untrusted origin did not fire"
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-2612 through the engine: passive off, then on again, re-sweeps the
/// history; rows already booked must not become new occurrences.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn switching_passive_off_and_on_does_not_grow_the_counts() {
    let mut rig = started(PassiveConfig::default()).await;
    let rows: Vec<NewEntry> = (1..=5)
        .map(|i| row(&format!("/{i}/"), BANNER, ""))
        .collect();
    insert(&rig, rows).await;
    assert_eq!(banners(&rig), vec![5], "HARNESS ERROR: live dedup");
    rig.engine.handle().configure_passive(false, Vec::new());
    rig.engine.handle().configure_passive(true, Vec::new());
    let deadline = tokio::time::Instant::now() + WAIT;
    rig.wait_for("sweep done", |n| {
        matches!(
            n,
            EngineNotice::PassiveSweep {
                update: PassiveSweepUpdate::Done { .. },
                ..
            }
        )
    })
    .await;
    assert!(tokio::time::Instant::now() < deadline);
    assert_eq!(
        banners(&rig),
        vec![5],
        "dedup: passive off→on counted the same 5 rows again (×N doubles)"
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// SC2 (plan §18): a plugin passive check runs once per proxied in-scope
/// row. The engine must fill the dispatcher's passive gate, so the demo
/// plugin's "Missing X-Content-Type-Options" reaches the activity log once
/// (from the runner), not twice (runner + dispatcher). End to end: a real
/// request through the real proxy.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_proxied_in_scope_row_runs_plugin_passive_checks_once() {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let mut rig = RealEngine::start().await;
    rig.engine
        .handle()
        .scope()
        .set(Scope::new().include(ScopeRule::host("127.0.0.1").expect("rule")));
    let proxy = rig.proxy_addr().await;
    // The built-in samples (the demo plugin's passive check) load on demand.
    let load = rig.engine.handle().plugins().load();
    rig.wait_for(
        "plugins loaded",
        |n| matches!(n, EngineNotice::Plugins { request, .. } if *request == load),
    )
    .await;
    let origin = crate::testkit::engine::echo_origin().await;
    let mut s = tokio::net::TcpStream::connect(proxy)
        .await
        .expect("connect");
    let req =
        format!("GET http://{origin}/once HTTP/1.1\r\nHost: {origin}\r\nConnection: close\r\n\r\n");
    s.write_all(req.as_bytes()).await.expect("write");
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out).await;
    assert!(
        out.starts_with(b"HTTP/1.1 200"),
        "HARNESS ERROR: {}",
        String::from_utf8_lossy(&out)
    );
    rig.wait_for("history added", |n| {
        matches!(n, EngineNotice::HistoryAdded { .. })
    })
    .await;
    let told = |n: &EngineNotice| {
        matches!(n, EngineNotice::PluginActivity(a)
            if a.findings.iter().any(|f| f.title == "Missing X-Content-Type-Options"))
    };
    if !rig.seen.iter().any(told) {
        rig.wait_for("the passive finding", told).await;
    }
    // Collect every activity notice for a while: no second one comes.
    let mut seen = 0usize;
    let until = tokio::time::Instant::now() + Duration::from_secs(2);
    while let Ok(Some(n)) = tokio::time::timeout_at(until, rig.rx.recv()).await {
        if let EngineNotice::PluginActivity(a) = &n {
            seen += a
                .findings
                .iter()
                .filter(|f| f.title == "Missing X-Content-Type-Options")
                .count();
        }
    }
    for n in &rig.seen {
        if let EngineNotice::PluginActivity(a) = n {
            seen += a
                .findings
                .iter()
                .filter(|f| f.title == "Missing X-Content-Type-Options")
                .count();
        }
    }
    assert_eq!(
        seen, 1,
        "once per row: the demo plugin's passive finding was reported {seen} times"
    );
    rig.shutdown(Duration::from_secs(3)).await;
}
