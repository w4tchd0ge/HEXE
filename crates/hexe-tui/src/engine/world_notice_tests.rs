//! The graph-changed notice (EG5): what it carries, the rate limit at the
//! source, the last notice after the last change, nothing when nothing
//! changed, a full channel neither losing it nor counting as a drop, and a
//! real engine announcing live traffic and the end of its build.

use std::sync::Arc;
use std::time::Duration;

use hexe_core::graph::world::components as comp;
use hexe_core::graph::world::{Commands, Component, HostKey};
use hexe_core::history::{NewEntry, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use tokio::sync::mpsc;

use super::*;
use crate::engine::notice;
use crate::testkit::engine::RealEngine;

const WAIT: Duration = Duration::from_secs(30);

fn noted(shared: &SharedWorld, host: &str) {
    let mut commands = Commands::new();
    let id = commands.host(HostKey::parse(host).unwrap());
    commands.set(id, comp::Note::new("n"));
    shared.apply(commands);
}

fn graph(n: &EngineNotice) -> Option<(u64, ComponentMask, bool)> {
    match n {
        EngineNotice::GraphChanged {
            version,
            touched,
            building,
        } => Some((*version, touched.clone(), *building)),
        _ => None,
    }
}

fn notifier(capacity: usize) -> (Notifier, NoticeTx, mpsc::Receiver<EngineNotice>) {
    let (ui, rx) = notice::channel(capacity);
    let notifier = Notifier {
        ui: Some(ui.clone()),
        ..Notifier::default()
    };
    (notifier, ui, rx)
}

#[test]
fn nothing_changed_nothing_sent() {
    let shared = SharedWorld::new();
    let (mut n, _ui, mut rx) = notifier(8);
    let now = Instant::now();
    assert_eq!(n.poll(&shared, true, now), None);
    assert_eq!(
        n.poll(&shared, false, now),
        None,
        "a building flip alone, before any news"
    );
    assert!(rx.try_recv().is_err());
    assert_eq!(n.sent, 0);
}

#[test]
fn changes_inside_the_gap_wait_and_go_out_together() {
    let shared = SharedWorld::new();
    let (mut n, _ui, mut rx) = notifier(8);
    let t0 = Instant::now();
    noted(&shared, "a.example");
    assert_eq!(n.poll(&shared, true, t0), None, "sent at once");
    let (v1, mask, building) = graph(&rx.try_recv().unwrap()).unwrap();
    assert_eq!(v1, shared.version());
    assert!(mask.has_component(comp::Note::NAME) && mask.has_entities());
    assert!(building);
    // Two more changes inside the gap: held, with the time to come back.
    let mut port = Commands::new();
    let host = port.host(HostKey::parse("a.example").unwrap());
    port.set(host, comp::Tags::default());
    shared.apply(port);
    let due = n.poll(&shared, true, t0 + Duration::from_millis(100));
    assert_eq!(due, Some(t0 + NOTICE_GAP));
    noted(&shared, "b.example");
    assert_eq!(
        n.poll(&shared, true, t0 + Duration::from_millis(200)),
        Some(t0 + NOTICE_GAP)
    );
    assert!(rx.try_recv().is_err(), "rate-limited at the source");
    // The gap passes: one notice with everything since the last.
    assert_eq!(n.poll(&shared, true, t0 + NOTICE_GAP), None);
    let (v2, mask, _) = graph(&rx.try_recv().unwrap()).unwrap();
    assert!(v2 > v1);
    assert_eq!(v2, shared.version(), "the last change's version");
    assert!(mask.has_component(comp::Tags::NAME) && mask.has_component(comp::Note::NAME));
    assert!(rx.try_recv().is_err());
    assert_eq!(n.poll(&shared, true, t0 + NOTICE_GAP * 4), None);
    assert!(rx.try_recv().is_err(), "nothing new, nothing sent");
}

#[test]
fn the_end_of_the_build_is_announced_once() {
    let shared = SharedWorld::new();
    let (mut n, _ui, mut rx) = notifier(8);
    let t0 = Instant::now();
    noted(&shared, "a.example");
    n.poll(&shared, true, t0);
    let _ = rx.try_recv();
    let later = t0 + NOTICE_GAP;
    assert_eq!(n.poll(&shared, false, later), None);
    let (version, mask, building) = graph(&rx.try_recv().unwrap()).unwrap();
    assert_eq!(version, shared.version());
    assert!(mask.is_empty() && !building);
    assert_eq!(n.poll(&shared, false, later + NOTICE_GAP), None);
    assert!(rx.try_recv().is_err());
}

#[test]
fn a_full_channel_keeps_the_news_and_counts_no_drop() {
    let shared = SharedWorld::new();
    let (mut n, ui, mut rx) = notifier(1);
    assert!(ui.offer(EngineNotice::FindingsResync), "the one slot taken");
    let t0 = Instant::now();
    noted(&shared, "a.example");
    assert_eq!(n.poll(&shared, true, t0), Some(t0 + NOTICE_GAP));
    noted(&shared, "b.example");
    assert_eq!(ui.dropped(), 0, "not a dropped notice");
    let _ = rx.try_recv();
    assert_eq!(n.poll(&shared, true, t0 + NOTICE_GAP), None);
    let (version, mask, _) = graph(&rx.try_recv().unwrap()).unwrap();
    assert_eq!(version, shared.version());
    assert!(mask.has_component(comp::Note::NAME));
    // A closed channel ends it.
    drop(rx);
    noted(&shared, "c.example");
    assert_eq!(n.poll(&shared, true, t0 + NOTICE_GAP * 3), None);
    assert!(n.ui.is_none());
}

#[test]
fn a_rebuild_is_a_change_of_everything() {
    let shared = SharedWorld::new();
    let (mut n, _ui, mut rx) = notifier(8);
    noted(&shared, "a.example");
    let t0 = Instant::now();
    n.poll(&shared, true, t0);
    let (before, _, _) = graph(&rx.try_recv().unwrap()).unwrap();
    shared.reset();
    n.poll(&shared, true, t0 + NOTICE_GAP);
    let (after, mask, _) = graph(&rx.try_recv().unwrap()).unwrap();
    assert!(after > before && mask.is_everything());
}

fn get(host: &str, path: &str) -> NewEntry {
    let req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n");
    let resp = "HTTP/1.1 200 OK\r\nServer: probe\r\nContent-Length: 0\r\n\r\n";
    NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Https, host, 443),
        HttpMessage::request(req.into_bytes()),
        Some(HttpMessage::response(resp.as_bytes().to_vec())),
    )
}

/// Reads graph-changed notices (with their arrival times) until `done`.
async fn graph_notices(
    rig: &mut RealEngine,
    done: impl Fn(&[(Instant, u64, ComponentMask, bool)]) -> bool,
) -> Vec<(Instant, u64, ComponentMask, bool)> {
    let deadline = Instant::now() + WAIT;
    let mut seen = Vec::new();
    while !done(&seen) {
        match tokio::time::timeout_at(deadline, rig.rx.recv()).await {
            Ok(Some(n)) => {
                if let Some((v, m, b)) = graph(&n) {
                    seen.push((Instant::now(), v, m, b));
                }
            }
            Ok(None) => panic!("notice channel closed"),
            Err(_) => panic!("timed out; graph notices so far: {seen:#?}"),
        }
    }
    seen
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_traffic_is_announced_rate_limited_with_a_last_notice() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let shared = handle.inner.world.shared();
    let history = handle.history().expect("history").clone();
    let started = Instant::now();
    // A burst of rows over a second and a half, in small inserts.
    let writer = tokio::spawn(async move {
        for i in 0..30 {
            history
                .insert(vec![get("shop.example", &format!("/p{i}?q={i}"))])
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    });
    let shared_done = Arc::clone(&shared);
    let seen = graph_notices(&mut rig, move |seen| {
        // Done once the writer's last change has been announced and the
        // build is over.
        let world_rows: u64 = shared_done.read(|world, _| {
            world
                .iter::<comp::Host>()
                .filter_map(|(id, _)| world.get::<comp::Seen>(id))
                .map(|s| s.count)
                .sum()
        });
        world_rows == 30
            && seen
                .last()
                .is_some_and(|(_, v, _, b)| *v == shared_done.version() && !*b)
    })
    .await;
    writer.await.unwrap();
    assert!(seen.len() >= 2, "{seen:#?}");
    assert!(
        seen.iter()
            .any(|(_, _, m, _)| m.has_component(comp::Endpoint::NAME) && m.has_entities()),
        "the endpoints were announced: {seen:#?}"
    );
    for pair in seen.windows(2) {
        assert!(pair[1].1 >= pair[0].1, "versions never go back");
    }
    // At most one per 250 ms at the source (arrival times can bunch up
    // under load, so the bound is on the count over the whole span).
    let span = seen
        .last()
        .map(|l| l.0.saturating_duration_since(started))
        .unwrap_or_default();
    let most = span.as_millis() / NOTICE_GAP.as_millis() + 2;
    assert!(
        seen.len() as u128 <= most,
        "{} notices in {span:?}",
        seen.len()
    );
    // Quiet now: no further notice without a change.
    let more = tokio::time::timeout(Duration::from_millis(700), async {
        loop {
            match rig.rx.recv().await {
                Some(n) if graph(&n).is_some() => return n,
                Some(_) => {}
                None => std::future::pending().await,
            }
        }
    })
    .await;
    assert!(more.is_err(), "nothing changed, nothing sent: {more:?}");
    rig.shutdown(Duration::from_secs(3)).await;
}
