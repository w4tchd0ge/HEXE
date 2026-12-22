//! The world task: the build, staying current, one host from two sources,
//! overflow catch-up and the rebuild after a delete.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use hexe_core::assets::AssetStore;
use hexe_core::graph::world::components as comp;
use hexe_core::graph::world::{EntityId, EntityKey, HostKey, World};
use hexe_core::graph::Coverage;
use hexe_core::history::{HistoryId, InsertObservers, NewEntry, StoreOptions, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};

use super::*;
use crate::engine::EngineHandle;
use crate::testkit::engine::RealEngine;

const WAIT: Duration = Duration::from_secs(30);

/// Two hosts: one with two addresses and names of every sort (a validated
/// one, an unvalidated PTR), one sharing a validated name with it.
const NMAP: &str = r#"<?xml version="1.0"?>
<nmaprun scanner="nmap" args="nmap -sV -O 192.0.2.0/24" start="1700000000" version="7.94">
<host starttime="1700000000" endtime="1700000100"><status state="up"/>
<address addr="192.0.2.10" addrtype="ipv4"/>
<address addr="2001:db8::10" addrtype="ipv6"/>
<hostnames><hostname name="shop.example" type="user"/><hostname name="ptr_10.isp.example" type="PTR"/>
<hostname name="lb.example" type="user"/></hostnames>
<ports>
<port protocol="tcp" portid="443"><state state="open"/><service name="https" product="nginx" version="1.24.0" tunnel="ssl"/></port>
<port protocol="tcp" portid="22"><state state="open"/><service name="ssh"/></port>
<port protocol="udp" portid="53"><state state="open"/></port>
</ports>
<os><osmatch name="Linux 5.15" accuracy="97"><osclass type="general purpose" vendor="Linux" osfamily="Linux" osgen="5.X" accuracy="97"><cpe>cpe:/o:linux:linux_kernel:5</cpe></osclass></osmatch></os>
</host>
<host starttime="1700000000" endtime="1700000100"><status state="up"/>
<address addr="192.0.2.11" addrtype="ipv4"/>
<hostnames><hostname name="lb.example" type="user"/></hostnames>
<ports><port protocol="tcp" portid="80"><state state="open"/><service name="http"/></port></ports></host>
</nmaprun>"#;

fn get(host: &str, port: u16, target: &str, cookie: Option<&str>) -> NewEntry {
    let cookie = cookie.map_or(String::new(), |c| format!("Cookie: {c}\r\n"));
    let req = format!("GET {target} HTTP/1.1\r\nHost: {host}\r\n{cookie}\r\n");
    let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<p>ok";
    NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Https, host, port),
        HttpMessage::request(req.into_bytes()),
        Some(HttpMessage::response(resp.as_bytes().to_vec())),
    )
}

fn post(host: &str, port: u16, path: &str, content_type: &str, body: &str) -> NewEntry {
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: {content_type}\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    NewEntry::new(
        ToolSource::Recast,
        Target::new(Scheme::Https, host, port),
        HttpMessage::request(req.into_bytes()),
        None,
    )
}

/// A few hundred rows over three hosts: query, form and JSON parameters,
/// cookies, resends, a producer and a session.
fn traffic(n: usize) -> Vec<NewEntry> {
    (0..n)
        .map(|i| match i % 5 {
            0 => get(
                "shop.example",
                443,
                &format!("/catalog/{}?page={i}&q=x", i % 7),
                Some("sid=abc; theme=dark"),
            ),
            1 => post(
                "shop.example",
                443,
                "/login",
                "application/x-www-form-urlencoded",
                &format!("user=u{i}&csrf=t"),
            ),
            2 => post(
                "api.other.test",
                8443,
                "/v1/orders",
                "application/json",
                &format!(r#"{{"id":{i},"items":[{{"sku":"a"}}]}}"#),
            ),
            3 => get("192.0.2.11", 80, &format!("/status?probe={i}"), None),
            _ => get("lb.example", 80, "/health", Some("lb=1")),
        })
        .collect()
}

fn world_of(handle: &EngineHandle) -> Arc<SharedWorld> {
    handle.inner.world.shared()
}

/// Waits until `ready` holds for the engine's world.
async fn wait_world(handle: &EngineHandle, what: &str, ready: impl Fn(&World, &Coverage) -> bool) {
    let shared = world_of(handle);
    let deadline = tokio::time::Instant::now() + WAIT;
    while !shared.read(|world, coverage| ready(world, coverage)) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for the world: {what}; {shared:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// True when every part of the world mirrors its store as it is now.
fn current(handle: &EngineHandle, coverage: &Coverage) -> bool {
    let inner = &handle.inner;
    coverage.assets == inner.assets.as_ref().map(AssetStore::generation)
        && coverage.findings
            == inner
                .findings
                .as_ref()
                .map(hexe_core::findings::FindingsStore::generation)
        && coverage.creds.is_some()
        && coverage.history.complete
}

/// Waits for the whole world to be current and to have folded in every
/// stored history row.
async fn settle(handle: &EngineHandle) {
    let history = handle.inner.history.clone().expect("history");
    let rows = history.len().await.unwrap();
    wait_world(handle, "current and complete", |world, coverage| {
        let seen: u64 = world
            .iter::<comp::Host>()
            .filter_map(|(id, _)| world.get::<comp::Seen>(id))
            .map(|s| s.count)
            .sum();
        current(handle, coverage) && seen == rows
    })
    .await;
}

fn host_id(world: &World, key: &str) -> Option<EntityId> {
    world.lookup(&EntityKey::Host(HostKey::parse(key).unwrap()))
}

/// A world built from scratch from `inner`'s stores by the task's own
/// code, on a private instance (no live rows): what a fresh build gives.
async fn fresh_build(handle: &EngineHandle) -> Arc<SharedWorld> {
    let shared = Arc::new(SharedWorld::new());
    let (_observer, rx) = observe::channel(1);
    let mut task = Task::new(Arc::clone(&shared), rx);
    let sources = Sources::of(&handle.inner);
    run_to_idle(&mut task, &sources).await;
    shared
}

/// Drives a task by hand until it has nothing left to do.
async fn run_to_idle(task: &mut Task, sources: &Sources) {
    loop {
        task.work(sources).await;
        let mut did = false;
        while let Some(msg) = task.rx.try_recv() {
            task.live(msg);
            did = true;
        }
        if task.pass != Pass::Done {
            task.page(sources).await;
            did = true;
        }
        if !did {
            // A row left behind while the last turn ran is picked up here.
            task.work(sources).await;
            if task.rx.try_recv().is_none() {
                return;
            }
        }
    }
}

/// `Seen.count` of every entity that has one, by durable key.
fn counts(world: &World) -> BTreeMap<String, u64> {
    world
        .iter::<comp::Seen>()
        .filter_map(|(id, seen)| Some((world.durable_key(id)?.to_string(), seen.count)))
        .collect()
}

// ---- one host from two sources ---------------------------------------------

fn assert_one_host_from_both(world: &World) {
    let by_name = host_id(world, "shop.example").expect("the host, by name");
    assert_eq!(
        Some(by_name),
        host_id(world, "192.0.2.10"),
        "one entity answers to the address and to the validated name"
    );
    let named: Vec<EntityId> = world
        .iter::<comp::Host>()
        .filter(|(_, h)| h.names.iter().any(|n| n.name == "shop.example"))
        .map(|(id, _)| id)
        .collect();
    assert_eq!(named, vec![by_name], "exactly one host entity");
    // Scan data.
    let host = world.get::<comp::Host>(by_name).unwrap();
    assert!(host.addresses.contains(&"192.0.2.10".parse().unwrap()));
    assert!(host.addresses.contains(&"2001:db8::10".parse().unwrap()));
    assert!(host
        .names
        .iter()
        .any(|n| n.name == "shop.example" && n.validated));
    assert_eq!(world.get::<comp::Os>(by_name).unwrap().accuracy, Some(97));
    let (port, _) = world
        .iter::<comp::AssetService>()
        .find(|(id, _)| {
            world
                .get::<comp::Port>(*id)
                .is_some_and(|p| p.number == 443)
        })
        .expect("the scanned service");
    let service = world.get::<comp::Service>(port).unwrap();
    assert_eq!(service.product.as_deref(), Some("nginx"));
    assert_eq!(
        world.get::<comp::Port>(port).unwrap().state.as_deref(),
        Some("open")
    );
    // Traffic data, on the same entities.
    assert_eq!(world.get::<comp::Seen>(by_name).unwrap().count, 1);
    let sources: Vec<&str> = world
        .get::<comp::Provenance>(by_name)
        .unwrap()
        .sources
        .iter()
        .map(|s| s.source.as_str())
        .collect();
    assert!(
        sources.contains(&"proxy") && sources.contains(&feed::NMAP),
        "{sources:?}"
    );
    assert_eq!(world.get::<comp::Seen>(port).unwrap().count, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_scan_then_proxy_traffic_is_one_host_with_data_from_both() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let assets = handle.inner.assets.clone().unwrap();
    assets
        .import_bytes("scan.xml", NMAP.as_bytes().to_vec())
        .await
        .unwrap();
    wait_world(&handle, "the scanned host", |world, _| {
        host_id(world, "192.0.2.10").is_some()
    })
    .await;
    handle
        .history()
        .unwrap()
        .insert(vec![get(
            "shop.example",
            443,
            "/cart?item=1",
            Some("sid=1"),
        )])
        .await
        .unwrap();
    settle(&handle).await;
    world_of(&handle).read(|world, _| assert_one_host_from_both(world));
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn proxy_traffic_then_a_scan_merges_into_one_host() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    handle
        .history()
        .unwrap()
        .insert(vec![get(
            "shop.example",
            443,
            "/cart?item=1",
            Some("sid=1"),
        )])
        .await
        .unwrap();
    wait_world(&handle, "the traffic host", |world, _| {
        host_id(world, "shop.example").is_some()
    })
    .await;
    let shared = world_of(&handle);
    let traffic_host = shared.read(|world, _| host_id(world, "shop.example").unwrap());
    shared.read(|world, _| {
        assert!(host_id(world, "192.0.2.10").is_none());
        assert!(!world.has::<comp::AssetHost>(traffic_host));
    });

    let assets = handle.inner.assets.clone().unwrap();
    assets
        .import_bytes("scan.xml", NMAP.as_bytes().to_vec())
        .await
        .unwrap();
    settle(&handle).await;
    shared.read(|world, _| {
        assert_one_host_from_both(world);
        // The name-keyed traffic host was merged away (`EntityMerged`):
        // its id is dead and its name now resolves to the scanned host.
        assert!(!world.is_alive(traffic_host), "the traffic host is gone");
        assert_ne!(host_id(world, "shop.example"), Some(traffic_host));
    });
    assert_eq!(shared.resets(), 0, "a merge, not a rebuild");
    rig.shutdown(Duration::from_secs(3)).await;
}

// ---- overflow and catch-up -------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_full_channel_loses_no_row_and_counts_none_twice() {
    let history = hexe_core::history::HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    // A channel of four rows, and nobody draining while 300 are inserted.
    let (observer, rx) = observe::channel(4);
    history.set_insert_observer(Arc::new(InsertObservers::new().with(observer)));
    let shared = Arc::new(SharedWorld::new());
    let mut task = Task::new(Arc::clone(&shared), rx);
    let sources = Sources {
        history: Some(history.clone()),
        assets: None,
        findings: None,
        creds: Vec::new(),
        browser: Vec::new(),
    };
    for chunk in traffic(300).chunks(50) {
        history.insert(chunk.to_vec()).await.unwrap();
    }
    assert!(task.rx.has_pending(), "the channel overflowed");
    run_to_idle(&mut task, &sources).await;

    // Rows keep coming while the task is behind: delivered rows, re-read
    // rows and the opening pass all meet.
    history.insert(traffic(20)).await.unwrap();
    run_to_idle(&mut task, &sources).await;

    // A build that saw no live row at all is the reference.
    let (_observer, rx) = observe::channel(1);
    let reference = Arc::new(SharedWorld::new());
    let mut fresh = Task::new(Arc::clone(&reference), rx);
    run_to_idle(&mut fresh, &sources).await;

    let (got, want) = (
        shared.read(|w, _| counts(w)),
        reference.read(|w, _| counts(w)),
    );
    assert_eq!(got, want);
    let hosts: u64 = shared.read(|world, _| {
        world
            .iter::<comp::Host>()
            .filter_map(|(id, _)| world.get::<comp::Seen>(id))
            .map(|s| s.count)
            .sum()
    });
    assert_eq!(hosts, 320, "every row once");
    let cover = shared.coverage().history;
    assert!(cover.complete);
    assert_eq!((cover.low, cover.high), (Some(1), Some(320)));
    assert_eq!(task.covered.len(), 1, "one run of ids");
}

/// CQ-5 review: a build that reads a row while it is pending leaves it to
/// its end. Before, the pass covered the row without its response and then
/// ignored the end, so the response's facts (the Server header's Tech) were
/// missing until the next rebuild.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_row_read_while_pending_is_folded_in_at_its_end() {
    let history = hexe_core::history::HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let (observer, rx) = observe::channel(64);
    history.set_insert_observer(Arc::new(InsertObservers::new().with(observer)));
    let sources = Sources {
        history: Some(history.clone()),
        assets: None,
        findings: None,
        creds: Vec::new(),
        browser: Vec::new(),
    };
    history.insert(traffic(10)).await.unwrap();
    // On its way: the request, no response, no observer call.
    let mut on_its_way = get("slow.example", 443, "/wait", None);
    on_its_way.response = None;
    on_its_way.outcome = hexe_core::history::HistoryOutcome::Pending;
    on_its_way.exchange_id = Some(7);
    let id = history.insert(vec![on_its_way]).await.unwrap()[0].id;
    history.insert(traffic(5)).await.unwrap();

    // The build's pass reads the row while it is pending.
    let shared = Arc::new(SharedWorld::new());
    let mut task = Task::new(Arc::clone(&shared), rx);
    run_to_idle(&mut task, &sources).await;
    assert!(!task.covered.contains(id.0), "left to its end");

    // The end: a response that names its server (the Tech it gives).
    let mut end = get("slow.example", 443, "/wait", None);
    end.exchange_id = Some(7);
    end.response = Some(HttpMessage::response(
        b"HTTP/1.1 200 OK\r\nServer: nginx/1.25.3\r\nContent-Type: text/html\r\n\r\nok".to_vec(),
    ));
    assert!(history.complete(id, end).await.unwrap().is_some());
    run_to_idle(&mut task, &sources).await;
    assert!(task.covered.contains(id.0));
    assert!(
        shared.read(|w, _| w
            .iter::<hexe_core::graph::world::components::tech::Tech>()
            .next()
            .is_some()),
        "the end's Server header is in the world"
    );

    // The same world as a build that only ever saw the completed row.
    let (_observer, rx) = observe::channel(1);
    let reference = Arc::new(SharedWorld::new());
    let mut fresh = Task::new(Arc::clone(&reference), rx);
    run_to_idle(&mut fresh, &sources).await;
    assert_eq!(
        shared.read(|w, _| feed::fingerprint(w)),
        reference.read(|w, _| feed::fingerprint(w))
    );
    assert_eq!(
        shared.read(|w, _| counts(w)),
        reference.read(|w, _| counts(w))
    );
}

// ---- history deletes -------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_history_delete_or_clear_rebuilds_the_world_as_a_fresh_build() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let history = handle.inner.history.clone().unwrap();
    let assets = handle.inner.assets.clone().unwrap();
    assets
        .import_bytes("scan.xml", NMAP.as_bytes().to_vec())
        .await
        .unwrap();
    let inserted = history.insert(traffic(60)).await.unwrap();
    settle(&handle).await;
    let shared = world_of(&handle);
    assert!(shared.read(|world, _| host_id(world, "api.other.test").is_some()));

    // Every row to `api.other.test` goes.
    let gone: Vec<HistoryId> = inserted
        .iter()
        .filter(|s| s.host == "api.other.test")
        .map(|s| s.id)
        .collect();
    assert!(!gone.is_empty());
    history.delete(gone).await.unwrap();
    wait_world(&handle, "a rebuild", |_, _| shared.resets() == 1).await;
    settle(&handle).await;
    assert!(
        shared.read(|world, _| host_id(world, "api.other.test").is_none()),
        "an entity only deleted rows made is gone"
    );
    let fresh = fresh_build(&handle).await;
    assert_eq!(
        shared.read(|w, _| feed::fingerprint(w)),
        fresh.read(|w, _| feed::fingerprint(w))
    );

    // Cleared: only the scanned hosts are left.
    history.clear().await.unwrap();
    wait_world(&handle, "a second rebuild", |_, _| shared.resets() == 2).await;
    settle(&handle).await;
    let fresh = fresh_build(&handle).await;
    assert_eq!(
        shared.read(|w, _| feed::fingerprint(w)),
        fresh.read(|w, _| feed::fingerprint(w))
    );
    shared.read(|world, _| {
        assert_eq!(world.iter::<comp::Seen>().count(), 0);
        assert_eq!(world.iter::<comp::AssetHost>().count(), 2);
    });
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Playtest J1: traffic removed from the Map leaves the world too (the
/// Graph view and the world-backed cards read it), the other hosts stay,
/// a fresh build agrees, and the undo brings the host back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn traffic_removed_from_the_map_leaves_the_world_until_the_undo() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let history = handle.inner.history.clone().unwrap();
    let assets = handle.inner.assets.clone().unwrap();
    let inserted = history.insert(traffic(40)).await.unwrap();
    settle(&handle).await;
    let shared = world_of(&handle);
    assert!(shared.read(|world, _| host_id(world, "api.other.test").is_some()));

    let cut = inserted.iter().map(|s| s.id.0).max().unwrap();
    let removal = assets
        .remove(
            vec![hexe_core::assets::RemoveTarget::Host {
                asset: None,
                names: vec!["api.other.test".to_owned()],
            }],
            cut,
        )
        .await
        .unwrap();
    assert!(removal.rules > 0, "{removal:?}");
    wait_world(&handle, "the removed host gone", |world, coverage| {
        current(&handle, coverage) && host_id(world, "api.other.test").is_none()
    })
    .await;
    assert!(
        shared.read(|world, _| host_id(world, "shop.example").is_some()),
        "only the removed host goes"
    );
    let fresh = fresh_build(&handle).await;
    assert!(fresh.read(|world, _| host_id(world, "api.other.test").is_none()));
    assert_eq!(
        shared.read(|w, _| feed::fingerprint(w)),
        fresh.read(|w, _| feed::fingerprint(w))
    );

    // The undo lifts the rule: the stored traffic is folded in again.
    assets
        .restore_removed()
        .await
        .unwrap()
        .expect("a removal to undo");
    wait_world(&handle, "the host back", |world, coverage| {
        current(&handle, coverage) && host_id(world, "api.other.test").is_some()
    })
    .await;
    rig.shutdown(Duration::from_secs(3)).await;
}

// ---- lifetime --------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_task_stops_with_the_engine_and_start_does_not_wait_for_it() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let shared = world_of(&handle);
    handle.history().unwrap().insert(traffic(10)).await.unwrap();
    settle(&handle).await;
    drop(handle);
    rig.shutdown(Duration::from_secs(3)).await;
    // The task, its delete watcher and the engine have let go of the world.
    let deadline = tokio::time::Instant::now() + WAIT;
    while Arc::strong_count(&shared) > 1 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "{} holders left",
            Arc::strong_count(&shared)
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let version = shared.read(|world, _| world.version());
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(shared.read(|world, _| world.version()), version);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_project_reopened_builds_its_world_from_the_stores() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    handle
        .inner
        .assets
        .clone()
        .unwrap()
        .import_bytes("scan.xml", NMAP.as_bytes().to_vec())
        .await
        .unwrap();
    handle
        .history()
        .unwrap()
        .insert(traffic(700))
        .await
        .unwrap();
    settle(&handle).await;
    let live = world_of(&handle).read(|w, _| counts(w));
    drop(handle);

    // Reopened: nothing arrives live, everything comes from the stores
    // (newest first, in pages).
    let rig = rig.restart().await;
    let handle = rig.engine.handle();
    settle(&handle).await;
    let shared = world_of(&handle);
    assert_eq!(shared.read(|w, _| counts(w)), live);
    let cover = shared.coverage().history;
    assert_eq!(
        (cover.low, cover.high, cover.complete),
        (Some(1), Some(700), true)
    );
    shared.read(|world, _| assert_one_host_seen(world, 700));
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA (EG2 review): under steady live traffic (a row within every 2 ms
/// linger) the live branch won the biased `select!` whenever a row was
/// queued and the opening pass only moved in the gaps (here, 4 writers in
/// a debug build: ~3x slower; with commits more often than every linger,
/// never). A liveness check, not a strict guard: how often rows land
/// depends on the machine.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_opening_pass_finishes_under_steady_live_traffic() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    handle
        .history()
        .unwrap()
        .insert(traffic(20_000))
        .await
        .unwrap();
    drop(handle);
    let rig = rig.restart().await;
    let handle = rig.engine.handle();
    let history = handle.history().unwrap();
    let stop = CancellationToken::new();
    // Several writers, so a row lands within every linger even in a debug
    // build on a loaded machine.
    let feeders: Vec<_> = (0..4)
        .map(|_| {
            let (history, stop) = (history.clone(), stop.clone());
            tokio::spawn(async move {
                while !stop.is_cancelled() {
                    let _ = history
                        .insert(vec![get("feed.test", 443, "/tick", None)])
                        .await;
                }
            })
        })
        .collect();
    wait_world(
        &handle,
        "the opening pass under live traffic",
        |_, coverage| coverage.history.complete,
    )
    .await;
    stop.cancel();
    for feeder in feeders {
        feeder.await.unwrap();
    }
    settle(&handle).await;
    rig.shutdown(Duration::from_secs(3)).await;
}

fn assert_one_host_seen(world: &World, rows: u64) {
    let total: u64 = world
        .iter::<comp::Host>()
        .filter_map(|(id, _)| world.get::<comp::Seen>(id))
        .map(|s| s.count)
        .sum();
    assert_eq!(total, rows);
    // `shop.example` and `lb.example` traffic landed on the scanned hosts.
    assert_eq!(host_id(world, "shop.example"), host_id(world, "192.0.2.10"));
    assert!(host_id(world, "lb.example").is_some());
}

// ---- the asset sync: debounce, blocking job, chunks (EG2 fix round) --------

/// A task over an in-memory asset store alone (no engine, no history).
async fn asset_task(xml: String) -> (Task, Sources, Arc<GraphObserver>) {
    let assets = AssetStore::open_in_memory(hexe_core::assets::AssetOptions::default())
        .await
        .unwrap();
    assets
        .import_bytes("scan.xml", xml.into_bytes())
        .await
        .unwrap();
    let (observer, rx) = observe::channel(1);
    let task = Task::new(Arc::new(SharedWorld::new()), rx);
    let sources = Sources {
        history: None,
        assets: Some(assets),
        findings: None,
        creds: Vec::new(),
        browser: Vec::new(),
    };
    // The observer is kept so the channel stays open.
    (task, sources, observer)
}

/// nmap XML for `hosts` hosts with `ports` open TCP ports each, every host
/// with its own validated name.
fn big_scan(hosts: usize, ports: usize) -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\"?>\n<nmaprun scanner=\"nmap\" args=\"nmap -sV 10.0.0.0/16\" \
         start=\"1700000000\" version=\"7.94\">\n",
    );
    for h in 0..hosts {
        xml.push_str(&format!(
            "<host starttime=\"1700000000\" endtime=\"1700000100\"><status state=\"up\"/>\
             <address addr=\"10.0.{}.{}\" addrtype=\"ipv4\"/>\
             <hostnames><hostname name=\"h{h}.corp.example\" type=\"user\"/></hostnames><ports>",
            h / 250,
            h % 250 + 1
        ));
        for p in 0..ports {
            xml.push_str(&format!(
                "<port protocol=\"tcp\" portid=\"{}\"><state state=\"open\"/>\
                 <service name=\"svc{p}\"/></port>",
                8000 + p
            ));
        }
        xml.push_str("</ports></host>\n");
    }
    xml.push_str("</nmaprun>");
    xml
}

#[test]
fn asset_events_close_together_are_due_once_and_a_stream_cannot_starve_the_sync() {
    let t0 = Instant::now();
    let ms = Duration::from_millis;
    let mut wait = Debounce::default();
    assert!(!wait.is_due(t0 + Duration::from_secs(3600)), "no event");
    // A burst: due a fixed delay after the last event, not after each.
    for i in 0..8 {
        wait.note(t0 + ms(i * 20));
        assert!(!wait.is_due(t0 + ms(i * 20)));
    }
    let last = t0 + ms(140);
    assert!(!wait.is_due(last + ASSETS_DEBOUNCE - ms(1)));
    assert!(wait.is_due(last + ASSETS_DEBOUNCE));
    wait.clear();
    assert!(!wait.is_due(last + Duration::from_secs(3600)));

    // A continuous stream (an event every 50 ms for a minute): due at the
    // cap after the first event, however recent the last one is.
    let mut now = t0;
    let mut due_at = None;
    while now < t0 + Duration::from_secs(60) {
        wait.note(now);
        if wait.is_due(now) {
            due_at = Some(now);
            break;
        }
        now += ms(50);
    }
    assert_eq!(due_at, Some(t0 + ASSETS_MAX_WAIT));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_burst_of_asset_events_is_one_sync() {
    let (mut task, sources, _observer) = asset_task(NMAP.to_owned()).await;
    let assets = sources.assets.clone().unwrap();
    let t0 = Instant::now();
    task.work_at(&sources, t0).await;
    assert_eq!(task.asset_syncs, 1, "the opening sync");
    assert!(!task.has_work_at(t0));
    assert_eq!(
        task.shared.coverage().assets,
        Some(assets.generation()),
        "{:?}",
        task.shared
    );

    // The store changes (one more scan) and announces it many times over,
    // as a batch import or several finished jobs would.
    assets
        .import_bytes("more.xml", big_scan(3, 2).into_bytes())
        .await
        .unwrap();
    let ms = Duration::from_millis;
    for i in 0..10 {
        task.asset_event(t0 + ms(i * 10));
        // Not due while they keep coming: a turn of work syncs nothing.
        assert!(!task.has_work_at(t0 + ms(i * 10)));
        task.work_at(&sources, t0 + ms(i * 10)).await;
    }
    assert_eq!(task.asset_syncs, 1);
    let last = t0 + ms(90);
    assert!(!task.has_work_at(last + ASSETS_DEBOUNCE - ms(1)));
    assert!(task.has_work_at(last + ASSETS_DEBOUNCE));
    task.work_at(&sources, last + ASSETS_DEBOUNCE).await;
    assert_eq!(task.asset_syncs, 2, "ten events, one sync");
    assert!(!task.has_work_at(last + Duration::from_secs(3600)));
    assert_eq!(task.shared.coverage().assets, Some(assets.generation()));
    task.shared
        .read(|world, _| assert_eq!(world.iter::<comp::AssetHost>().count(), 5));

    // An event that arrives while a sync is already due for another reason
    // (a rebuild) is covered by that sync: no second one follows.
    task.asset_event(last + Duration::from_secs(10));
    task.rebuild();
    task.work_at(&sources, last + Duration::from_secs(10)).await;
    assert_eq!(task.asset_syncs, 3);
    assert!(!task.has_work_at(last + Duration::from_secs(3600)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_large_scan_syncs_through_the_chunked_path_and_mirrors_the_store() {
    const HOSTS: usize = 2_000;
    const PORTS: usize = 10;
    let (mut task, sources, _observer) = asset_task(big_scan(HOSTS, PORTS)).await;
    let assets = sources.assets.clone().unwrap();
    let rows = AssetRows::read(&assets).await.unwrap();
    assert_eq!(
        (rows.hosts.len(), rows.services.len()),
        (HOSTS, HOSTS * PORTS)
    );
    // The plan really is many write sections at the task's chunk size, none
    // much over it.
    let plan = feed::assets_chunked(
        &World::new(),
        &rows.hosts,
        &rows.services,
        &rows.urls,
        ASSET_CHUNK,
    );
    assert!(plan.chunks.len() >= 10, "{} chunks", plan.chunks.len());
    assert!(plan.chunks.iter().all(|c| c.len() < ASSET_CHUNK + 64));

    let started = std::time::Instant::now();
    run_to_idle(&mut task, &sources).await;
    eprintln!(
        "asset sync of {HOSTS} hosts x {PORTS} services: {:?}",
        started.elapsed()
    );
    assert_eq!(task.asset_syncs, 1);
    assert_eq!(
        task.shared.coverage().assets,
        Some(assets.generation()),
        "the mirror check passed"
    );

    // The differential: the chunked world is the world of the whole plan.
    let mut whole = World::new();
    let mut one = feed::assets(&whole, &rows.hosts, &rows.services, &rows.urls);
    whole.apply(std::mem::take(&mut one.commands));
    task.shared.read(|world, _| {
        assert!(feed::assets_mirrored(world, &rows.hosts, &rows.services));
        assert_eq!(world.iter::<comp::AssetHost>().count(), HOSTS);
        assert_eq!(world.iter::<comp::AssetService>().count(), HOSTS * PORTS);
        assert_eq!(
            host_id(world, "h1999.corp.example"),
            host_id(world, "10.0.7.250")
        );
        assert_eq!(feed::fingerprint(world), feed::fingerprint(&whole));
    });

    // A second sync of the same rows changes nothing and covers again.
    let now = Instant::now();
    task.asset_event(now);
    task.work_at(&sources, now + ASSETS_DEBOUNCE).await;
    assert_eq!(task.asset_syncs, 2);
    assert_eq!(task.shared.coverage().assets, Some(assets.generation()));
    task.shared
        .read(|world, _| assert_eq!(feed::fingerprint(world), feed::fingerprint(&whole)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_asset_part_is_uncovered_and_readable_between_chunks() {
    let (task, sources, _observer) = asset_task(NMAP.to_owned()).await;
    let assets = sources.assets.clone().unwrap();
    let rows = AssetRows::read(&assets).await.unwrap();
    let shared = Arc::clone(&task.shared);
    // As after an earlier sync: the part claims to be a mirror.
    shared.cover(|_, coverage| coverage.assets = Some(rows.generation));

    // One unit per chunk. Before every chunk: the part is uncovered, and a
    // reader on another thread gets the lock (the writer holds it only
    // inside a chunk).
    let mut chunks = 0usize;
    let mut hosts_seen = Vec::new();
    let outcome = apply_assets(&shared, &rows, 1, || {
        chunks += 1;
        assert_eq!(shared.coverage().assets, None, "before chunk {chunks}");
        let hosts = std::thread::scope(|scope| {
            scope
                .spawn(|| shared.read(|world, _| world.iter::<comp::AssetHost>().count()))
                .join()
                .unwrap()
        });
        hosts_seen.push(hosts);
        true
    });
    assert_eq!(outcome, AssetSync::Applied { mirrored: true });
    // Two hosts, four services: six chunks, the hosts first.
    assert_eq!(chunks, 6);
    assert_eq!(hosts_seen, [0, 1, 2, 2, 2, 2], "a reader saw each step");
    assert_eq!(shared.coverage().assets, Some(rows.generation));

    // Stopped half way (shutdown): what was a mirror is uncovered and stays
    // so, with the chunks not applied left out.
    let fresh = SharedWorld::new();
    fresh.cover(|_, coverage| coverage.assets = Some(rows.generation));
    let mut asked = 0usize;
    let outcome = apply_assets(&fresh, &rows, 1, || {
        asked += 1;
        asked <= 3
    });
    assert_eq!(outcome, AssetSync::Stopped);
    assert_eq!(fresh.coverage().assets, None);
    fresh.read(|world, _| {
        assert_eq!(world.iter::<comp::AssetHost>().count(), 2);
        assert_eq!(world.iter::<comp::AssetService>().count(), 1);
        assert!(!feed::assets_mirrored(world, &rows.hosts, &rows.services));
    });

    // Asset data that went away: nothing is written, the caller rebuilds.
    let mut fewer = AssetRows::read(&assets).await.unwrap();
    fewer.hosts.pop();
    let before = shared.read(|world, _| feed::fingerprint(world));
    assert_eq!(
        apply_assets(&shared, &fewer, 1, || true),
        AssetSync::Rebuild
    );
    assert_eq!(shared.read(|world, _| feed::fingerprint(world)), before);
}

/// The real loop: asset events through the engine still reach the world
/// (debounced), and a stop inside the debounce window ends the task.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn imports_in_a_row_reach_the_world_through_the_debounce() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let assets = handle.inner.assets.clone().unwrap();
    settle(&handle).await;
    for i in 0..4 {
        assets
            .import_bytes(format!("scan{i}.xml"), big_scan(i + 1, 2).into_bytes())
            .await
            .unwrap();
    }
    settle(&handle).await;
    world_of(&handle).read(|world, coverage| {
        assert_eq!(coverage.assets, Some(assets.generation()));
        assert_eq!(world.iter::<comp::AssetHost>().count(), 4);
        assert_eq!(world.iter::<comp::AssetService>().count(), 8);
    });
    // One more, and shut down inside its debounce window.
    assets
        .import_bytes("late.xml", big_scan(9, 1).into_bytes())
        .await
        .unwrap();
    rig.shutdown(Duration::from_secs(3)).await;
}
