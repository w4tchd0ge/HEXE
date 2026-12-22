//! The systems through a real engine (EG4): scope marking, finding
//! linking, Canary tracking and `Tech` written by the world task; the same
//! world live, after a rebuild and after a reopen; a rule change marked in
//! chunks while readers read; the overlay's attach log reaching a system.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use hexe_core::assets::{AssetStore, Proto};
use hexe_core::findings::{Asset, FindingDraft, Origin, OriginKind};
use hexe_core::graph::feed;
use hexe_core::graph::overlay::GraphOverlayStore;
use hexe_core::graph::world::components as comp;
use hexe_core::graph::world::components::canary_hit::CanaryHit;
use hexe_core::graph::world::components::tech::Tech;
use hexe_core::graph::world::{
    Commands, Dir, EndpointPath, EntityId, EntityKey, HostKey, Method, RelKind, World,
};
use hexe_core::graph::Coverage;
use hexe_core::history::{NewEntry, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use hexe_core::scope::ScopeRule;

use super::*;
use crate::engine::EngineHandle;
use crate::testkit::engine::RealEngine;

const WAIT: Duration = Duration::from_secs(60);

/// One host with a validated name; nginx on 443 behind TLS.
const SCAN: &str = r#"<?xml version="1.0"?>
<nmaprun scanner="nmap" args="nmap -sV 192.0.2.10" start="1700000000" version="7.94">
<host starttime="1700000000" endtime="1700000100"><status state="up"/>
<address addr="192.0.2.10" addrtype="ipv4"/>
<hostnames><hostname name="shop.example" type="user"/></hostnames>
<ports><port protocol="tcp" portid="443"><state state="open"/><service name="https" product="nginx" version="1.24.0" tunnel="ssl"/></port>
<port protocol="tcp" portid="22"><state state="open"/><service name="ssh" product="OpenSSH" version="9.6"/></port></ports>
</host></nmaprun>"#;

fn exchange(host: &str, request: String, response: &str) -> NewEntry {
    NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Https, host, 443),
        HttpMessage::request(request.into_bytes()),
        Some(HttpMessage::response(response.as_bytes().to_vec())),
    )
}

fn get(host: &str, target: &str, headers: &str, body: &str) -> NewEntry {
    exchange(
        host,
        format!("GET {target} HTTP/1.1\r\nHost: {host}\r\n\r\n"),
        &format!("HTTP/1.1 200 OK\r\n{headers}Content-Type: text/html\r\n\r\n{body}"),
    )
}

fn post(host: &str, path: &str, body: &str) -> NewEntry {
    exchange(
        host,
        format!(
            "POST {path} HTTP/1.1\r\nHost: {host}\r\n\
             Content-Type: application/x-www-form-urlencoded\r\n\
             Content-Length: {}\r\n\r\n{body}",
            body.len()
        ),
        "HTTP/1.1 302 Found\r\nLocation: /thread/5\r\n\r\n",
    )
}

fn shared_of(handle: &EngineHandle) -> Arc<SharedWorld> {
    handle.inner.world.shared()
}

async fn wait_world(handle: &EngineHandle, what: &str, ready: impl Fn(&World, &Coverage) -> bool) {
    let shared = shared_of(handle);
    let deadline = tokio::time::Instant::now() + WAIT;
    while !shared.read(|world, coverage| ready(world, coverage)) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for the world: {what}; {:?}",
            shared.read(|world, _| dump(world))
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Waits until every part of the world mirrors its store, every stored
/// row is folded in, and nothing has written the world for a while (the
/// systems and the Canary follower are done).
async fn quiet(handle: &EngineHandle) {
    let inner = &handle.inner;
    let history = inner.history.clone().expect("history");
    let rows = history.len().await.unwrap();
    let shared = shared_of(handle);
    let deadline = tokio::time::Instant::now() + WAIT;
    let mut last = (u64::MAX, 0u32);
    loop {
        let (ready, version) = shared.read(|world, coverage| {
            let seen: u64 = world
                .iter::<comp::Host>()
                .filter_map(|(id, _)| world.get::<comp::Seen>(id))
                .map(|s| s.count)
                .sum();
            let ready = coverage.assets == inner.assets.as_ref().map(AssetStore::generation)
                && coverage.findings
                    == inner
                        .findings
                        .as_ref()
                        .map(hexe_core::findings::FindingsStore::generation)
                && coverage.creds.is_some()
                && coverage.history.complete
                && seen == rows;
            (ready, world.version())
        });
        last = if ready && version == last.0 {
            (version, last.1 + 1)
        } else {
            (version, 0)
        };
        if last.1 >= 30 {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the world did not come to rest: {shared:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A canonical dump: [`feed::fingerprint`] (entities by durable key with
/// their component names, times and sources; relations) plus the value of
/// every component a system writes.
fn dump(world: &World) -> Vec<String> {
    let registry = comp::registry();
    let mut lines = feed::fingerprint(world);
    for id in world.entities() {
        let Some(key) = world.durable_key(id) else {
            continue;
        };
        for name in ["tech", "canary_hit", "finding_targets"] {
            let shown = registry
                .component_info(name)
                .and_then(|info| info.show(world, id));
            if let Some(shown) = shown {
                lines.push(format!("{key} = {shown}"));
            }
        }
    }
    lines.push(format!("truncated = {}", world.endpoints_truncated()));
    lines.sort();
    lines
}

fn endpoint(world: &World, host: &str, method: &str, path: &str) -> Option<EntityId> {
    let host = world.lookup(&EntityKey::Host(HostKey::parse(host).ok()?))?;
    let port = world.lookup(&EntityKey::port(host, Proto::Tcp, 443).ok()?)?;
    world.lookup(&EntityKey::Endpoint {
        port,
        method: Method::new(method.as_bytes()),
        path: EndpointPath::new(path.as_bytes()).ok()?,
    })
}

fn relations(world: &World, kind: &RelKind) -> BTreeSet<String> {
    world
        .relations()
        .iter(Dir::Out)
        .filter(|rel| &rel.kind == kind)
        .map(|rel| {
            format!(
                "{} -> {}",
                world.durable_key(rel.from).unwrap(),
                world.durable_key(rel.to).unwrap()
            )
        })
        .collect()
}

async fn file_exists(path: &std::path::Path) {
    let deadline = tokio::time::Instant::now() + WAIT;
    while !path.exists() {
        assert!(tokio::time::Instant::now() < deadline, "{path:?} not saved");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_systems_give_one_world_live_after_a_rebuild_and_after_a_reopen() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let inner = &handle.inner;
    let (history, findings, assets) = (
        inner.history.clone().unwrap(),
        inner.findings.clone().unwrap(),
        inner.assets.clone().unwrap(),
    );
    let paths = inner.options.paths.clone().expect("project paths");

    // Scope, a canary, a scan, traffic, a finding: each through the
    // engine's own entry point.
    let rule = |spec: &str| ScopeRule::host(spec).unwrap();
    handle.set_scope(
        hexe_core::scope::Scope::new()
            .include(rule("shop.example"))
            .exclude(rule("shop.example").with_path("/admin").unwrap()),
    );
    let canary = handle.canary_create("probe").unwrap();
    let token = canary.id.as_str().to_owned();
    assets
        .import_bytes("scan.xml", SCAN.as_bytes().to_vec())
        .await
        .unwrap();
    let rows = history
        .insert(vec![
            // Reflected at once: carried by `q`, shown by the response.
            get(
                "shop.example",
                &format!("/search?q={token}&page=2"),
                "Server: nginx/1.24.0\r\nX-Powered-By: PHP/8.2.7\r\n",
                &format!("<p>results for {token}</p>"),
            ),
            // Stored: submitted here...
            post("shop.example", "/comment", &format!("text={token}&name=x")),
            // ...and shown there.
            get(
                "shop.example",
                "/thread/5",
                "Server: nginx/1.24.0\r\n",
                &format!("<li>{token}</li>"),
            ),
            get("shop.example", "/admin/users", "", "<p>admin"),
            get("other.example", "/", "Server: Caddy\r\n", "<p>other"),
        ])
        .await
        .unwrap();
    let mut draft = FindingDraft::titled("Reflected XSS");
    let mut asset = Asset::host("shop.example");
    asset.port = Some(443);
    draft.assets = vec![asset];
    draft.origin = Some(Origin {
        kind: OriginKind::History,
        reference: format!("#{}", rows[0].id.0),
    });
    let finding = findings.create(draft, Vec::new()).await.unwrap();
    wait_world(&handle, "the canary hits", |world, _| {
        world.count_named("canary_hit") == 5
    })
    .await;
    quiet(&handle).await;

    let shared = shared_of(&handle);
    let live = shared.read(|world, _| dump(world));
    shared.read(|world, _| {
        let search = endpoint(world, "shop.example", "GET", "/search").unwrap();
        let thread = endpoint(world, "shop.example", "GET", "/thread/5").unwrap();
        let admin = endpoint(world, "shop.example", "GET", "/admin/users").unwrap();
        let other = endpoint(world, "other.example", "GET", "/").unwrap();
        let host = world
            .lookup(&EntityKey::Host(HostKey::parse("shop.example").unwrap()))
            .unwrap();
        // The name is the scanned host's: one entity for both.
        assert_eq!(
            world.lookup(&EntityKey::Host(HostKey::parse("192.0.2.10").unwrap())),
            Some(host)
        );
        let port = world
            .lookup(&EntityKey::port(host, Proto::Tcp, 443).unwrap())
            .unwrap();

        // Scope marking: the host and its endpoints, the excluded path,
        // nothing on a port, nothing out of scope.
        assert!(world.has::<comp::InScope>(host));
        assert!(world.has::<comp::InScope>(search) && world.has::<comp::InScope>(thread));
        assert!(world.has::<comp::Excluded>(admin) && !world.has::<comp::InScope>(admin));
        assert!(!world.has::<comp::InScope>(port) && !world.has::<comp::InScope>(other));

        // Tech: the scan's product and both headers, on the port.
        let tech: Vec<String> = world
            .get::<Tech>(port)
            .unwrap()
            .items
            .iter()
            .map(|i| format!("{}/{}", i.name, i.version.as_deref().unwrap_or("-")))
            .collect();
        assert_eq!(tech, ["PHP/8.2.7", "nginx/1.24.0"]);
        assert_eq!(world.iter::<Tech>().count(), 3, "443, 22 and other.example");

        // Finding linking: its port (the asset) and its origin row's endpoint.
        let found = world
            .lookup(&EntityKey::Finding(finding.id))
            .map(|f| world.neighbors(f, &RelKind::FoundOn, Dir::Out).to_vec())
            .unwrap();
        assert_eq!(found.len(), 2);
        assert!(found.contains(&port) && found.contains(&search));

        // Canary tracking: both parameters that carried the token reflect
        // into both endpoints whose response showed it.
        let hit = world.get::<CanaryHit>(search).unwrap().of(&token).unwrap();
        assert!(hit.request && hit.response && hit.last_txn == rows[0].id.0);
        assert_eq!(relations(world, &RelKind::Reflects).len(), 4);

        // "In-scope endpoints with a finding" is one query.
        let hits: Vec<EntityId> = world
            .query::<(comp::Endpoint, comp::InScope)>()
            .filter(|e| world.has_incoming(e.id, &RelKind::FoundOn))
            .map(|e| e.id)
            .collect();
        assert_eq!(hits, [search]);
    });
    // The Canary tab's data is the Canary engine's own, untouched.
    let hit_count = handle.canary().hit_count();
    assert!(hit_count >= 4, "{hit_count}");

    // A history delete rebuilds the world: the same world again.
    let junk = history
        .insert(vec![get("junk.example", "/", "Server: junk\r\n", "")])
        .await
        .unwrap();
    wait_world(&handle, "the junk row", |world, _| {
        world.iter::<Tech>().count() == 4
    })
    .await;
    history.delete(vec![junk[0].id]).await.unwrap();
    wait_world(&handle, "a rebuild", |_, _| shared.resets() == 1).await;
    wait_world(&handle, "the canary hits again", |world, _| {
        world.count_named("canary_hit") == 5
    })
    .await;
    quiet(&handle).await;
    let rebuilt = shared.read(|world, _| dump(world));
    assert_eq!(rebuilt, live, "a rebuild gives the live world");
    assert_eq!(handle.canary().hit_count(), hit_count);

    // Reopened: the Canary engine sweeps the stored rows itself, the
    // world follows it, and the result is the same world once more.
    file_exists(&paths.scope_file).await;
    file_exists(&paths.canary_file()).await;
    drop((history, findings, assets));
    drop(handle);
    let rig = rig.restart().await;
    let handle = rig.engine.handle();
    wait_world(&handle, "the swept canary hits", |world, _| {
        world.count_named("canary_hit") == 5
    })
    .await;
    quiet(&handle).await;
    let shared = shared_of(&handle);
    let reopened = shared.read(|world, _| dump(world));
    assert_eq!(reopened, live, "a reopened project gives the live world");

    // A rule change marks everything again...
    handle.set_scope(hexe_core::scope::Scope::new().include(rule("other.example")));
    wait_world(&handle, "the new rules", |world, _| {
        world.count_named("in_scope") == 2 && world.count_named("excluded") == 0
    })
    .await;
    // ...also one made behind the engine's back, at the task's next turn.
    handle.scope().set(hexe_core::scope::Scope::new());
    handle
        .history()
        .unwrap()
        .insert(vec![get("other.example", "/again", "", "")])
        .await
        .unwrap();
    wait_world(&handle, "no rules", |world, _| {
        world.count_named("in_scope") == 0
    })
    .await;

    // Switching the canary off clears its data from the graph and leaves
    // the Canary engine's hits alone; switching it on brings them back.
    let before = handle.canary().hit_count();
    handle.canary_set_active(&canary.id, false);
    wait_world(&handle, "no canary data", |world, _| {
        world.count_named("canary_hit") == 0 && relations(world, &RelKind::Reflects).is_empty()
    })
    .await;
    assert_eq!(handle.canary().hit_count(), before);
    handle.canary_set_active(&canary.id, true);
    wait_world(&handle, "the canary data again", |world, _| {
        world.count_named("canary_hit") == 5 && relations(world, &RelKind::Reflects).len() == 4
    })
    .await;
    // Removed: gone from the graph for good.
    assert!(handle.canary_remove(&canary.id));
    wait_world(&handle, "the canary removed", |world, _| {
        world.count_named("canary_hit") == 0 && relations(world, &RelKind::Reflects).is_empty()
    })
    .await;
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_finding_made_before_its_traffic_is_linked_when_the_traffic_arrives() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let (history, findings) = (
        handle.inner.history.clone().unwrap(),
        handle.inner.findings.clone().unwrap(),
    );
    // A finding on a host nothing else knows yet.
    let mut draft = FindingDraft::titled("Open redirect");
    draft.assets = vec![Asset::host("late.example")];
    let finding = findings.create(draft, Vec::new()).await.unwrap();
    wait_world(&handle, "the finding", |world, _| {
        world.lookup(&EntityKey::Finding(finding.id)).is_some()
    })
    .await;
    // Traffic arrives later; no findings sync runs (the store's generation
    // does not move), and the finding stays found on the host the traffic
    // then describes.
    let generation = findings.generation();
    history
        .insert(vec![get("late.example", "/go?u=x", "", "")])
        .await
        .unwrap();
    quiet(&handle).await;
    assert_eq!(findings.generation(), generation);
    shared_of(&handle).read(|world, _| {
        let host = world
            .lookup(&EntityKey::Host(HostKey::parse("late.example").unwrap()))
            .unwrap();
        let entity = world.lookup(&EntityKey::Finding(finding.id)).unwrap();
        assert_eq!(world.neighbors(entity, &RelKind::FoundOn, Dir::Out), [host]);
        assert!(world.has::<comp::Seen>(host), "the traffic's host");
    });
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rule_change_is_marked_in_chunks_and_readers_are_let_in_between() {
    // A private task with a scope: 40,000 endpoints, then a rule change.
    let shared = Arc::new(SharedWorld::new());
    let (_observer, rx) = observe::channel(1);
    let mut task = Task::new(Arc::clone(&shared), rx);
    let scope = SharedScope::new(Scope::new());
    task.attach(scope.clone(), Arc::new(CanaryEngine::new()));
    let total = 40_000usize;
    let mut commands = Commands::new();
    for p in 0..10u16 {
        let host = commands.host(HostKey::parse("big.example").unwrap());
        let port = commands.port(
            host,
            Proto::Tcp,
            std::num::NonZeroU16::new(8000 + p).unwrap(),
        );
        for i in 0..total / 10 {
            let path = EndpointPath::new(format!("/p/{i}").as_bytes()).unwrap();
            let method = Method::new(b"GET");
            let e = commands.endpoint(port, method, path.clone());
            commands.set(e, comp::Endpoint { method, path });
        }
    }
    task.apply(commands);
    let sources = Sources {
        history: None,
        assets: None,
        findings: None,
        creds: Vec::new(),
        browser: Vec::new(),
    };
    task.work(&sources).await;
    assert!(!task.has_work());
    assert_eq!(shared.read(|w, _| w.count_named("in_scope")), 0);

    // A reader that keeps asking while the task marks.
    let stop = Arc::new(AtomicBool::new(false));
    let partial = Arc::new(StdMutex::new(BTreeSet::new()));
    let reader = {
        let (shared, stop, partial) =
            (Arc::clone(&shared), Arc::clone(&stop), Arc::clone(&partial));
        std::thread::spawn(move || {
            let mut slowest = Duration::ZERO;
            while !stop.load(Ordering::Acquire) {
                let asked = std::time::Instant::now();
                let marked = shared.read(|world, _| world.count_named("in_scope"));
                slowest = slowest.max(asked.elapsed());
                partial.lock().unwrap().insert(marked);
                std::thread::yield_now();
            }
            slowest
        })
    };
    scope.set(Scope::new().include(ScopeRule::host("big.example").unwrap()));
    assert!(task.has_work(), "the rules moved");
    task.work(&sources).await;
    assert!(!task.has_work());
    stop.store(true, Ordering::Release);
    let slowest = reader.join().unwrap();
    // The host and every endpoint are marked...
    assert_eq!(shared.read(|w, _| w.count_named("in_scope")), total + 1);
    // ...in more than one write section: the reader saw the world between
    // two of them (a count that is neither the start nor the end).
    let seen = partial.lock().unwrap().clone();
    assert!(
        seen.iter().any(|n| *n > 0 && *n < total + 1),
        "no intermediate state seen: {seen:?}"
    );
    // And it never waited for the whole re-mark (seconds in a debug build
    // would mean one long write section; this bound is generous).
    assert!(slowest < Duration::from_secs(5), "{slowest:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stored_row_attached_by_the_overlay_reaches_the_systems() {
    // A saved note for a host that does not exist yet.
    let store = GraphOverlayStore::open_in_memory().await.unwrap();
    store
        .put_component("host:name:shop.example", "note", 1, r#"{"text":"stored"}"#)
        .await
        .unwrap();
    let shared = Arc::new(SharedWorld::new());
    let (tx, _writes) = tokio::sync::mpsc::channel(overlay::QUEUE);
    let loaded = overlay::Overlay::load(&store, Arc::clone(&shared), tx, Arc::default())
        .await
        .unwrap();

    // A system that listens for notes, beside the built-in ones.
    let noted: Arc<StdMutex<Vec<String>>> = Arc::default();
    let mut registry = comp::registry();
    let seen = Arc::clone(&noted);
    registry
        .system_named("test.on-note", move |world, changes, _| {
            for id in changes.set_of::<comp::Note>() {
                let text = world.get::<comp::Note>(id).map(|n| n.text.clone());
                seen.lock().unwrap().extend(text);
            }
        })
        .after_set::<comp::Note>();
    let (_observer, rx) = observe::channel(1);
    let mut task = Task::new(Arc::clone(&shared), rx);
    task.scheduler = Arc::new(StdMutex::new(Scheduler::new(registry)));
    task.overlay = OverlayState::Up(Arc::new(loaded));
    task.take_load_log();

    // The host appears (traffic): the overlay attaches the note in a
    // second apply, and the task's log of the write holds both.
    let mut commands = Commands::new();
    commands.host(HostKey::parse("shop.example").unwrap());
    task.apply(commands);
    assert_eq!(task.unsettled.len(), 1);
    assert_eq!(task.unsettled[0].set_of::<comp::Note>().count(), 1);
    assert_eq!(task.unsettled[0].added().count(), 1);
    assert!(noted.lock().unwrap().is_empty(), "not before the settle");
    task.settle();
    assert_eq!(*noted.lock().unwrap(), ["stored"]);
    assert!(task.unsettled.is_empty() && !task.has_carry());
}

// ---- Canary rows whose history read fails ----------------------------------------------

/// A private project for a private task: `rows` requests that each carry
/// the canary's token in `q` (every third response shows it too), scanned
/// by a Canary engine.
async fn canary_project(rows: usize) -> (HistoryStore, Arc<CanaryEngine>) {
    let history = HistoryStore::open_in_memory(hexe_core::history::StoreOptions::default())
        .await
        .unwrap();
    let canary = hexe_core::canary::Canary::create("probe").unwrap();
    let token = canary.id.as_str().to_owned();
    let engine = Arc::new(CanaryEngine::new());
    engine.add_canary(canary);
    let entries: Vec<NewEntry> = (0..rows)
        .map(|n| {
            let body = if n % 3 == 0 {
                format!("<p>{token}</p>")
            } else {
                "<p>none</p>".to_owned()
            };
            get("shop.example", &format!("/r{n}?q={token}"), "", &body)
        })
        .collect();
    let scanned: Vec<(Vec<u8>, Vec<u8>)> = entries
        .iter()
        .map(|e| {
            (
                e.request.as_bytes().to_vec(),
                e.response.as_ref().unwrap().as_bytes().to_vec(),
            )
        })
        .collect();
    let stored = history.insert(entries).await.unwrap();
    for (row, (request, response)) in stored.iter().zip(&scanned) {
        engine.scan(row.id, &ToolSource::Proxy, request, Some(response));
    }
    (history, engine)
}

fn history_only(history: &HistoryStore) -> Sources {
    Sources {
        history: Some(history.clone()),
        assets: None,
        findings: None,
        creds: Vec::new(),
        browser: Vec::new(),
    }
}

/// A task over the private project whose next `faults` Canary reads fail.
fn canary_task(canary: &Arc<CanaryEngine>, faults: usize) -> (Task, Arc<SharedWorld>) {
    let shared = Arc::new(SharedWorld::new());
    let (_observer, rx) = observe::channel(1);
    let mut task = Task::new(Arc::clone(&shared), rx);
    task.attach(SharedScope::new(Scope::new()), Arc::clone(canary));
    task.canary_read_faults = faults;
    (task, shared)
}

/// Everything the task has to do at `now`: the pass and the due work.
async fn drive(task: &mut Task, sources: &Sources, now: Instant) {
    loop {
        while task.pass != Pass::Done {
            task.page(sources).await;
        }
        if !task.has_work_at(now) {
            break;
        }
        task.work_at(sources, now).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_canary_read_that_fails_once_gives_the_world_of_one_that_never_failed() {
    let (history, canary) = canary_project(7).await;
    let sources = history_only(&history);
    let now = Instant::now();

    let (mut plain, plain_world) = canary_task(&canary, 0);
    drive(&mut plain, &sources, now).await;
    assert!(plain.canary_retry.is_empty());
    let want = plain_world.read(|world, _| dump(world));
    assert!(want.iter().any(|line| line.contains("canary_hit")));

    let (mut task, world) = canary_task(&canary, 1);
    drive(&mut task, &sources, now).await;
    // One transaction waits; until its retry the counts are low.
    assert_eq!(task.canary_retry.len(), 1);
    assert_ne!(world.read(|world, _| dump(world)), want);
    assert!(!task.has_work_at(now), "nothing to do before the retry");
    assert_eq!(task.rebuild_at, None, "no rebuild for one failed read");

    let later = now + CANARY_RETRY_TICK;
    assert!(task.has_work_at(later), "the retry is due");
    drive(&mut task, &sources, later).await;
    assert!(task.canary_retry.is_empty());
    assert_eq!(task.canary_retry_at, None);
    assert_eq!(world.read(|world, _| dump(world)), want);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn retries_that_keep_failing_wait_longer_and_lose_nothing() {
    let (history, canary) = canary_project(7).await;
    let sources = history_only(&history);
    let mut now = Instant::now();
    let (mut plain, plain_world) = canary_task(&canary, 0);
    drive(&mut plain, &sources, now).await;
    let want = plain_world.read(|world, _| dump(world));

    // Every read fails for a while: four are tried per turn, the rest wait
    // unread; each failed retry doubles the wait.
    let (mut task, world) = canary_task(&canary, usize::MAX);
    drive(&mut task, &sources, now).await;
    assert_eq!(task.canary_retry.len(), 7);
    assert_eq!(task.canary_read_faults, usize::MAX - CANARY_FAILS_PER_TURN);
    let mut waits = Vec::new();
    for _ in 0..3 {
        let at = task.canary_retry_at.unwrap();
        waits.push(at - now);
        now = at;
        drive(&mut task, &sources, now).await;
        assert_eq!(task.canary_retry.len(), 7);
    }
    assert_eq!(
        waits,
        [
            CANARY_RETRY_TICK,
            CANARY_RETRY_TICK * 2,
            CANARY_RETRY_TICK * 4
        ]
    );
    // The store works again: the next retry lands every hit, once.
    task.canary_read_faults = 0;
    now = task.canary_retry_at.unwrap();
    drive(&mut task, &sources, now).await;
    assert!(task.canary_retry.is_empty());
    assert_eq!(task.canary_retry_wait, CANARY_RETRY_TICK);
    assert_eq!(world.read(|world, _| dump(world)), want);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn more_failed_canary_reads_than_the_list_holds_rebuild_the_world() {
    let (history, canary) = canary_project(CANARY_RETRY_MAX + 10).await;
    let sources = history_only(&history);
    let now = Instant::now();
    let (mut plain, plain_world) = canary_task(&canary, 0);
    drive(&mut plain, &sources, now).await;
    let want = plain_world.read(|world, _| dump(world));

    let (mut task, world) = canary_task(&canary, usize::MAX);
    drive(&mut task, &sources, now).await;
    // Past the bound nothing is kept; a rebuild is due instead.
    assert!(task.canary_retry.is_empty());
    assert_eq!(task.canary_retry_at, None);
    assert_eq!(task.rebuild_at, Some(now + CANARY_REBUILD_WAIT));
    assert!(!task.has_work_at(now));

    task.canary_read_faults = 0;
    drive(&mut task, &sources, now + CANARY_REBUILD_WAIT).await;
    assert_eq!(task.rebuild_at, None);
    assert!(task.canary_retry.is_empty());
    assert_eq!(world.read(|world, _| dump(world)), want);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_canary_reset_forgets_the_rows_that_wait_for_a_retry() {
    let (history, canary) = canary_project(5).await;
    let sources = history_only(&history);
    let now = Instant::now();
    let (mut task, world) = canary_task(&canary, 2);
    drive(&mut task, &sources, now).await;
    assert_eq!(task.canary_retry.len(), 2);
    // The canary is switched off: its hits no longer count, waiting or not.
    let id = canary.canaries()[0].id.clone();
    canary.set_active(&id, false);
    task.canary_dirty = true;
    drive(&mut task, &sources, now).await;
    assert!(task.canary_retry.is_empty());
    assert_eq!(task.canary_retry_at, None);
    assert_eq!(world.read(|world, _| world.count_named("canary_hit")), 0);
}
