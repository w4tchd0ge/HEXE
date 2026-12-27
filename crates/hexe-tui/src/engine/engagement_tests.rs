//! The full example project end to end (`docs/design/tour-demo.md` §15):
//! what every view gets, how long it takes, which checks find the planted
//! flaws, that a folder or a file asked for is answered without a tool, and
//! that nothing but the shop is ever dialled.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use hexe_core::demo::browsing::{CHAT, VISITS};
use hexe_core::findings::FindingsQuery;
use hexe_core::history::{HistoryQuery, WsQuery};
use hexe_core::net::{DialProbe, NetError, Scheme, SendOptions, Target};
use hexe_core::oast::OastQuery;
use hexe_core::rtree::RootKind;

use super::example::{ExampleInfo, ExampleOptions, ExampleUpdate};
use super::example_tests::{free_play, Sinks};
use super::rtree::{Ask, BrowseAs, RtreeReply, Want};
use super::{EngineNotice, RequestId};
use crate::testkit::engine::RealEngine;

/// How long the engagement may take in a loaded test run.
const LONG: Duration = Duration::from_secs(60);

async fn full(probe: &DialProbe) -> (RealEngine, ExampleInfo, Duration) {
    let probe = probe.clone();
    let begun = Instant::now();
    let mut rig = RealEngine::start_with(super::notice::UI_CHANNEL_CAPACITY, move |o| {
        o.example = Some(ExampleOptions {
            shop_port: 0,
            seed: true,
            probe: Some(probe),
            full: true,
        });
    })
    .await;
    let seeded = rig
        .wait_for("the engagement's traffic", |n| {
            matches!(
                n,
                EngineNotice::Example(ExampleUpdate::Seeded(_) | ExampleUpdate::Degraded(_))
            )
        })
        .await;
    let took = begun.elapsed();
    let EngineNotice::Example(u) = seeded else {
        panic!("{seeded:?}");
    };
    (rig, u.info().clone(), took)
}

/// Waits until `done` holds.
async fn until(what: &str, mut done: impl AsyncFnMut() -> bool) {
    let end = Instant::now() + LONG;
    while !done().await {
        assert!(Instant::now() < end, "never: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_view_of_the_full_example_has_something_to_show() {
    let probe = DialProbe::new();
    let begun = Instant::now();
    let (rig, info, took) = full(&probe).await;
    assert_eq!(info.degraded, None);
    assert!(info.full && info.loopback_only);
    // The twenty, the visits and the chat.
    assert_eq!(info.seeded, Some(20 + VISITS + 1));
    let h = rig.engine.handle();
    let store = h.history().cloned().unwrap_or_else(|| panic!("history"));

    // The chat is one connection with its messages; they are stored in a
    // transaction after their upgrade row's.
    until("the chat's messages", async || {
        store.ws_count(WsQuery::default()).await.unwrap() >= 2 * CHAT.len() as u64
    })
    .await;

    // Every scan of the list ran and every planted flaw it aims at is an
    // issue; the passive checks found theirs in the traffic.
    until("seven scan tasks", async || {
        h.scan_tasks().len() == 7 && h.scans_running() == 0
    })
    .await;
    h.passive_drain().await;
    eprintln!(
        "traffic after {took:?}, everything after {:?}",
        begun.elapsed()
    );
    let book = h.scan_issue_book();
    let found: BTreeSet<String> = book
        .entries()
        .iter()
        .map(|e| e.key.check_id.clone())
        .collect();
    eprintln!("checks with issues: {found:?}");
    for check in [
        "reflected-input",
        "error-dialect-sql",
        "open-redirect",
        "vcs-metadata-exposed",
        "crossdomain-policy-probe",
        "backup-file-probe",
        "error-text-in-traffic",
        "version-banner",
        "directory-listing",
        "secret-in-response",
        "cors-reflected-origin",
        "jwt-in-query",
        "credentials-in-url",
        "password-in-get",
        "form-without-csrf-token",
        "source-map-reference",
        "api-description-exposed",
        "broad-allow",
        "basic-auth-over-http",
    ] {
        assert!(found.contains(check), "{check} found nothing: {found:?}");
    }

    // Marks and notes, findings, canary, Oracle, jobs, Recast.
    let rows = store
        .query(HistoryQuery {
            limit: 2_000,
            ..HistoryQuery::default()
        })
        .await
        .unwrap_or_default();
    let marked = rows.iter().filter(|r| r.highlight.is_some()).count();
    assert_eq!(marked, 7);
    let findings = h
        .inner
        .findings
        .clone()
        .unwrap_or_else(|| panic!("findings"));
    assert_eq!(
        findings.count(FindingsQuery::default()).await.unwrap_or(0),
        4
    );
    assert_eq!(h.canary().tab_canaries().len(), 1);
    assert!(h.canary().tab_hits().len() >= 4);
    assert_eq!(h.sightings().len(), 1);
    until("three callbacks", async || {
        let Some(s) = h.inner.oast.store() else {
            return false;
        };
        s.count(OastQuery::all()).await.unwrap_or(0) == 3
    })
    .await;
    let tabs = h.take_restored_recast().unwrap_or_else(|| panic!("tabs"));
    assert_eq!((tabs.len(), tabs.groups().len()), (5, 1));

    // Nothing was resolved, and only loopback was dialled.
    assert!(probe.resolved().is_empty(), "{:?}", probe.resolved());
    assert!(probe.dialled().iter().all(|a| a.ip().is_loopback()));
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_full_example_reaches_nothing_but_the_shop() {
    let probe = DialProbe::new();
    let (mut rig, _, _) = full(&probe).await;
    let h = rig.engine.handle();
    until("the scans", async || {
        h.scan_tasks().len() == 7 && h.scans_running() == 0
    })
    .await;
    let client = h.client().cloned().unwrap_or_else(|| panic!("client"));
    let before = probe.dialled().len();
    // In scope for the views, and still out of reach.
    for host in ["192.0.2.20", "198.51.100.53", "www.acme.example"] {
        assert!(h.scope().get().host_in_scope(host), "{host}");
        let message = hexe_core::http::HttpMessage::request(
            format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n").into_bytes(),
        );
        let r = client
            .send(
                &Target::new(Scheme::Http, host, 80),
                &message,
                &SendOptions::default(),
            )
            .await;
        assert!(matches!(r, Err(NetError::Refused(_))), "{host}: {r:?}");
    }
    let sinks = Sinks::bind().await;
    let said = free_play(&mut rig, &sinks).await;
    assert!(sinks.untouched(), "a sink saw a connection: {said:#?}");
    assert!(probe.resolved().is_empty(), "{:?}", probe.resolved());
    assert_eq!(probe.dialled().len(), before, "{:?}", probe.dialled());
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The answer to an rtree request.
async fn reply(rig: &mut RealEngine, id: RequestId) -> Result<RtreeReply, String> {
    let n = rig
        .wait_for(
            "the browser's answer",
            |n| matches!(n, EngineNotice::Rtree { request, .. } if *request == id),
        )
        .await;
    match n {
        EngineNotice::Rtree { result, .. } => result,
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_folder_and_a_file_are_answered_without_a_tool() {
    let (mut rig, _, _) = full(&DialProbe::new()).await;
    let h = rig.engine.handle();
    let assets = h.inner.assets.clone().unwrap_or_else(|| panic!("assets"));
    let hosts = assets.hosts().await.unwrap_or_default();
    let host = hosts
        .iter()
        .find(|x| x.label() == "192.0.2.20")
        .unwrap_or_else(|| panic!("no file server"));
    let services = assets.services(Some(host.id)).await.unwrap_or_default();
    let service = services
        .iter()
        .find(|s| s.port == 445)
        .unwrap_or_else(|| panic!("no SMB"));
    let ask = |want: Want| Ask {
        host: host.clone(),
        service: service.clone(),
        kind: RootKind::SmbShare,
        share: "Backups".to_owned(),
        account: BrowseAs::Guest,
        want,
    };
    let laptops = vec!["Old laptops".to_owned()];
    let file = vec!["README - restore.txt".to_owned()];
    for (want, listing) in [
        (Want::List(laptops.clone()), true),
        (
            Want::Get {
                path: file,
                size: None,
            },
            false,
        ),
    ] {
        let id = h.rtree().prepare(ask(want));
        let Ok(RtreeReply::Prepared(p)) = reply(&mut rig, id).await else {
            panic!("not prepared");
        };
        assert!(p.notices().iter().any(|l| l.contains("nxc is not started")));
        // The gate still wants its confirmation.
        let id = h.rtree().submit((*p).clone(), false);
        assert!(reply(&mut rig, id).await.is_err());
        let id = h.rtree().submit(*p, true);
        let Ok(RtreeReply::Submitted { job, listing: l }) = reply(&mut rig, id).await else {
            panic!("not answered");
        };
        assert_eq!(l, listing);
        rig.wait_for(
            "the job's end",
            |n| matches!(n, EngineNotice::JobChanged(j) if j.id == job && j.state.is_finished()),
        )
        .await;
    }
    let roots = assets
        .rtree_roots(Some(service.id))
        .await
        .unwrap_or_default();
    let root = roots
        .iter()
        .find(|r| r.name == "Backups")
        .unwrap_or_else(|| panic!("no share"));
    let dir = assets
        .rtree_resolve(root.id, laptops)
        .await
        .ok()
        .flatten()
        .unwrap_or_else(|| panic!("no folder"));
    let rows = assets.rtree_children(dir, 0, 10).await.unwrap_or_default();
    assert_eq!(rows.len(), 2, "{rows:?}");
    let kept = rig
        .engine
        .handle()
        .inner
        .options
        .paths
        .as_ref()
        .map(|p| {
            p.project_dir
                .join("evidence/192.0.2.20/Backups/README - restore.txt")
        })
        .and_then(|p| std::fs::read(p).ok())
        .unwrap_or_default();
    assert!(kept.starts_with(b"EXAMPLE FILE"));
    rig.shutdown(Duration::from_secs(3)).await;
}
