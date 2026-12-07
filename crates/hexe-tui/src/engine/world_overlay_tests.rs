//! The graph overlay through a real engine (EG3): saved data across a
//! restart (an entity that only appears later, one addressed by an alias),
//! unknown rows byte for byte, a despawn and a rebuild against an explicit
//! remove, a merge, a newer file, failed writes, writes against a locked
//! database and a history burst, and the rebuild timing on a large project.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use hexe_core::assets::{AssetOptions, AssetStore};
use hexe_core::findings::{Asset, FindingDraft, FindingsStore, StoreOptions as FindingOptions};
use hexe_core::graph::overlay::{GraphOverlayStore, Limits, WriteOp};
use hexe_core::graph::view::{EntityRef, Tracked, WorldGraph};
use hexe_core::graph::world::components as comp;
use hexe_core::graph::world::{
    Commands, CompName, Dir, DurableKey, EntityId, EntityKey, HostKey, RelKind, RelName, World,
};
use hexe_core::graph::{Coverage, NodeId, OverlayCover, SharedWorld};
use hexe_core::history::{HistoryStore, NewEntry, StoreOptions, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use serde_json::json;

use crate::engine::{notice, DataPaths, Engine, EngineHandle};
use crate::testkit::engine::RealEngine;

const WAIT: Duration = Duration::from_secs(30);

/// One host with a validated name and an open port.
const SCAN: &str = r#"<?xml version="1.0"?>
<nmaprun scanner="nmap" args="nmap -sV 192.0.2.10" start="1700000000" version="7.94">
<host starttime="1700000000" endtime="1700000100"><status state="up"/>
<address addr="192.0.2.10" addrtype="ipv4"/>
<hostnames><hostname name="shop.example" type="user"/></hostnames>
<ports><port protocol="tcp" portid="443"><state state="open"/><service name="https"/></port></ports>
</host></nmaprun>"#;

fn get(host: &str, port: u16, target: &str) -> NewEntry {
    let req = format!("GET {target} HTTP/1.1\r\nHost: {host}\r\nCookie: sid=1\r\n\r\n");
    NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Https, host, port),
        HttpMessage::request(req.into_bytes()),
        Some(HttpMessage::response(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<p>ok".to_vec(),
        )),
    )
}

fn tags(list: &[&str]) -> comp::Tags {
    comp::Tags {
        tags: list
            .iter()
            .map(|t| (*t).to_owned())
            .collect::<BTreeSet<_>>(),
    }
}

fn name(text: &str) -> CompName {
    CompName::new(text).unwrap()
}

fn link() -> RelKind {
    RelKind::Plugin(RelName::new("plugin.demo.link").unwrap())
}

fn host(world: &World, key: &str) -> Option<EntityId> {
    world.lookup(&EntityKey::Host(HostKey::parse(key).unwrap()))
}

fn at(world: &World, key: &str) -> Option<EntityId> {
    world.lookup_durable(&key.parse::<DurableKey>().unwrap())
}

fn shared(handle: &EngineHandle) -> Arc<SharedWorld> {
    handle.inner.world.shared()
}

async fn until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + WAIT;
    while !ready() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for: {what}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// True when every part of the world mirrors its store as it is now.
fn current(handle: &EngineHandle, coverage: &Coverage) -> bool {
    let inner = &handle.inner;
    coverage.assets == inner.assets.as_ref().map(AssetStore::generation)
        && coverage.findings == inner.findings.as_ref().map(FindingsStore::generation)
        && coverage.creds.is_some()
        && coverage.history.complete
        && coverage.overlay != OverlayCover::NotLoaded
}

/// Waits until the world is current, has folded in every history row and
/// every queued overlay write is on disk.
async fn settled(handle: &EngineHandle) {
    let history = handle.inner.history.clone().expect("history");
    let rows = history.len().await.unwrap();
    let world = shared(handle);
    until("the world to be current", || {
        world.read(|world, coverage| {
            let seen: u64 = world
                .iter::<comp::Host>()
                .filter_map(|(id, _)| world.get::<comp::Seen>(id))
                .map(|s| s.count)
                .sum();
            current(handle, coverage) && seen == rows
        }) && handle.inner.world.overlay_idle()
    })
    .await;
}

/// Runs `plan` on the world task and waits until it is applied and saved.
async fn change(handle: &EngineHandle, plan: impl FnOnce(&World, &mut Commands) + Send + 'static) {
    assert!(handle.inner.world.submit(move |world| {
        let mut commands = Commands::new();
        plan(world, &mut commands);
        commands
    }));
    until("the change to be applied and saved", || {
        handle.inner.world.overlay_idle()
    })
    .await;
}

type Rows = Vec<(String, String, i64, Option<String>)>;
type Relations = Vec<(String, String, String)>;

/// The overlay's rows as stored, read through a connection of its own.
async fn stored(path: &Path) -> (Rows, Relations) {
    let store = GraphOverlayStore::open(path, Duration::from_secs(5))
        .await
        .unwrap();
    let loaded = store.load(Limits::default()).await.unwrap();
    (
        loaded
            .components
            .into_iter()
            .map(|c| (c.key, c.component, c.version, c.value))
            .collect(),
        loaded
            .relations
            .into_iter()
            .map(|r| (r.from, r.kind, r.to))
            .collect(),
    )
}

fn row(
    key: &str,
    component: &str,
    version: i64,
    value: &str,
) -> (String, String, i64, Option<String>) {
    (
        key.to_owned(),
        component.to_owned(),
        version,
        Some(value.to_owned()),
    )
}

fn raw(path: &Path) -> rusqlite::Connection {
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.busy_timeout(Duration::from_secs(5)).unwrap();
    conn
}

fn put(path: &Path, key: &str, component: &str, version: i64, value: &str) {
    raw(path)
        .execute(
            "INSERT INTO graph_components (entity_key, component, version, value)
             VALUES (?, ?, ?, ?)",
            rusqlite::params![key, component, version, value],
        )
        .unwrap();
}

async fn import_scan(handle: &EngineHandle) {
    handle
        .inner
        .assets
        .clone()
        .unwrap()
        .import_bytes("scan.xml", SCAN.as_bytes().to_vec())
        .await
        .unwrap();
}

// ---- round trip ------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn saved_data_survives_a_restart_late_entities_and_aliases_included() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let path = rig.db_path();
    import_scan(&handle).await;
    handle
        .inner
        .history
        .clone()
        .unwrap()
        .insert(vec![get("api.other.test", 8443, "/v1/orders?id=1")])
        .await
        .unwrap();
    settled(&handle).await;
    assert!(shared(&handle).coverage().overlay.is_loaded());

    change(&handle, |world, c| {
        let scanned = host(world, "192.0.2.10").unwrap();
        let port = at(world, "port:ip:192.0.2.10/tcp/443").unwrap();
        let other = host(world, "api.other.test").unwrap();
        c.set(scanned, tags(&["prod", "idor"]));
        c.set(scanned, comp::Note::new("check the admin panel"));
        c.set_dyn(
            port,
            name("plugin.demo.banner"),
            json!({ "server": "nginx" }),
        );
        c.set(other, tags(&["api"]));
        c.relate(scanned, link(), other);
        // Derived data on the same entities is not saved.
        c.relate(other, RelKind::Reflects, scanned);
    })
    .await;
    let (rows, relations) = stored(&path).await;
    assert_eq!(
        rows,
        vec![
            row(
                "host:ip:192.0.2.10",
                "note",
                1,
                r#"{"text":"check the admin panel"}"#
            ),
            row(
                "host:ip:192.0.2.10",
                "tags",
                1,
                r#"{"tags":["idor","prod"]}"#
            ),
            row("host:name:api.other.test", "tags", 1, r#"{"tags":["api"]}"#),
            row(
                "port:ip:192.0.2.10/tcp/443",
                "plugin.demo.banner",
                1,
                r#"{"server":"nginx"}"#
            ),
        ]
    );
    assert_eq!(
        relations,
        vec![(
            "host:ip:192.0.2.10".to_owned(),
            "plugin:plugin.demo.link".to_owned(),
            "host:name:api.other.test".to_owned()
        )]
    );
    // Rows for an entity addressed by an alias key, and for one that does
    // not exist yet.
    put(
        &path,
        "host:name:shop.example",
        "plugin.demo.alias",
        1,
        r#""by name""#,
    );
    put(
        &path,
        "host:name:later.example",
        "note",
        1,
        r#"{"text":"arrives later"}"#,
    );
    raw(&path)
        .execute(
            "INSERT INTO graph_relations VALUES
             ('host:name:later.example', 'plugin:plugin.demo.link', 'host:name:shop.example')",
            [],
        )
        .unwrap();
    let before = stored(&path).await;

    // Close and reopen.
    let rig = rig.restart().await;
    let handle = rig.engine.handle();
    settled(&handle).await;
    let world = shared(&handle);
    world.read(|world, coverage| {
        let OverlayCover::Loaded(load) = &coverage.overlay else {
            panic!("{:?}", coverage.overlay);
        };
        assert_eq!((load.components, load.relations), (6, 2));
        assert!(!load.truncated && load.write_error.is_none());
        let scanned = host(world, "192.0.2.10").unwrap();
        assert_eq!(
            world.get::<comp::Tags>(scanned),
            Some(&tags(&["prod", "idor"]))
        );
        assert_eq!(
            world.get::<comp::Note>(scanned).map(|n| n.text.as_str()),
            Some("check the admin panel")
        );
        // Stored under the name, which is an alias of the scanned host.
        assert_eq!(
            world.get_dyn(scanned, "plugin.demo.alias"),
            Some(&json!("by name"))
        );
        let port = at(world, "port:ip:192.0.2.10/tcp/443").unwrap();
        assert_eq!(
            world.get_dyn(port, "plugin.demo.banner"),
            Some(&json!({ "server": "nginx" }))
        );
        // This host only exists once the history pass reached its row.
        let other = host(world, "api.other.test").unwrap();
        assert_eq!(world.get::<comp::Tags>(other), Some(&tags(&["api"])));
        assert_eq!(world.neighbors(scanned, &link(), Dir::Out), &[other]);
        assert!(host(world, "later.example").is_none());
    });
    let store = handle.inner.world.overlay_store().unwrap();
    assert_eq!(store.writes(), 0, "loading wrote nothing");

    // Traffic to a new host arrives: its saved rows attach.
    handle
        .inner
        .history
        .clone()
        .unwrap()
        .insert(vec![get("later.example", 443, "/")])
        .await
        .unwrap();
    until("the late host to get its note", || {
        world.read(|world, _| {
            host(world, "later.example")
                .and_then(|id| world.get::<comp::Note>(id))
                .is_some_and(|n| n.text == "arrives later")
        })
    })
    .await;
    world.read(|world, _| {
        let later = host(world, "later.example").unwrap();
        let scanned = host(world, "192.0.2.10").unwrap();
        assert_eq!(world.neighbors(later, &link(), Dir::Out), &[scanned]);
    });
    settled(&handle).await;
    assert_eq!(store.writes(), 0, "attaching wrote nothing");
    assert_eq!(stored(&path).await, before);
    // The coverage record is untouched by any of it.
    assert!(matches!(
        world.coverage().overlay,
        OverlayCover::Loaded(ref load) if load.write_error.is_none()
    ));
    rig.shutdown(Duration::from_secs(3)).await;
}

// ---- unknown rows ----------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unknown_rows_go_through_an_engine_session_byte_for_byte() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let path = rig.db_path();
    import_scan(&handle).await;
    settled(&handle).await;
    // A component no code claims, a plugin's value (no plugin is loaded)
    // and a known type from a newer build.
    put(
        &path,
        "host:ip:192.0.2.10",
        "acme_risk",
        3,
        r#"{"anything": [1, 2,3]}"#,
    );
    put(
        &path,
        "host:ip:192.0.2.10",
        "plugin.x.y",
        1,
        r#"{ "spaced":   true }"#,
    );
    put(
        &path,
        "host:ip:192.0.2.10",
        "tags",
        99,
        r#"{"labels":{"v2":["x"]}}"#,
    );
    let three = stored(&path).await;
    assert_eq!(three.0.len(), 3);

    let rig = rig.restart().await;
    let handle = rig.engine.handle();
    let history = handle.inner.history.clone().unwrap();
    let inserted = history
        .insert(vec![
            get("shop.example", 443, "/a?x=1"),
            get("api.other.test", 8443, "/b"),
        ])
        .await
        .unwrap();
    settled(&handle).await;
    let world = shared(&handle);
    world.read(|world, coverage| {
        let OverlayCover::Loaded(load) = &coverage.overlay else {
            panic!("{:?}", coverage.overlay);
        };
        assert_eq!((load.components, load.kept), (1, 2));
        let scanned = host(world, "192.0.2.10").unwrap();
        assert_eq!(
            world.get_dyn(scanned, "plugin.x.y"),
            Some(&json!({ "spaced": true }))
        );
        assert_eq!(
            world.get::<comp::Tags>(scanned),
            None,
            "a newer row is not read"
        );
    });

    // Set other components on the same entity and on others …
    change(&handle, |world, c| {
        let scanned = host(world, "192.0.2.10").unwrap();
        let port = at(world, "port:ip:192.0.2.10/tcp/443").unwrap();
        let other = host(world, "api.other.test").unwrap();
        c.set(scanned, comp::Note::new("mine"));
        c.set_dyn(scanned, name("plugin.x.other"), json!([1, 2]));
        c.set(port, tags(&["tls"]));
        c.set(other, tags(&["api"]));
        c.relate(scanned, link(), other);
    })
    .await;
    let (rows, relations) = stored(&path).await;
    assert_eq!(rows.len(), 7);
    assert_eq!(relations.len(), 1);
    for kept in &three.0 {
        assert!(rows.contains(kept), "{kept:?}");
    }

    // … a rebuild (a history delete throws the world away) …
    history.delete(vec![inserted[1].id]).await.unwrap();
    until("a rebuild", || world.resets() == 1).await;
    settled(&handle).await;
    world.read(|world, _| {
        let scanned = host(world, "192.0.2.10").unwrap();
        assert_eq!(
            world.get_dyn(scanned, "plugin.x.y"),
            Some(&json!({ "spaced": true }))
        );
        assert_eq!(
            world.get_dyn(scanned, "plugin.x.other"),
            Some(&json!([1, 2]))
        );
        assert!(host(world, "api.other.test").is_none());
    });
    let (rows, relations) = stored(&path).await;
    assert_eq!(
        (rows.len(), relations.len()),
        (7, 1),
        "a rebuild deletes nothing"
    );

    // … and remove them again.
    change(&handle, |world, c| {
        let scanned = host(world, "192.0.2.10").unwrap();
        let port = at(world, "port:ip:192.0.2.10/tcp/443").unwrap();
        c.remove::<comp::Note>(scanned);
        c.remove_dyn(scanned, name("plugin.x.other"));
        c.remove::<comp::Tags>(port);
        // A write and a remove aimed at the newer `tags` row leave it be.
        c.set(scanned, tags(&["mine"]));
    })
    .await;
    change(&handle, |world, c| {
        c.remove::<comp::Tags>(host(world, "192.0.2.10").unwrap());
    })
    .await;

    // Close; read the file again.
    let rig = rig.restart().await;
    let (rows, _) = stored(&path).await;
    for kept in &three.0 {
        assert!(rows.contains(kept), "changed or gone: {kept:?}\n{rows:#?}");
    }
    // What is left besides the three: the rows of the host that is gone
    // (its entity went away, which deletes nothing).
    let others: Vec<&str> = rows
        .iter()
        .filter(|r| !three.0.contains(r))
        .map(|r| r.0.as_str())
        .collect();
    assert_eq!(others, vec!["host:name:api.other.test"]);
    rig.shutdown(Duration::from_secs(3)).await;
}

// ---- despawn, rebuild, explicit remove, merge ----------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_merge_rekeys_a_rebuild_keeps_and_only_a_remove_deletes() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let path = rig.db_path();
    let history = handle.inner.history.clone().unwrap();
    // Traffic first: the host is known by name only.
    let inserted = history
        .insert(vec![get("shop.example", 443, "/a?id=1")])
        .await
        .unwrap();
    settled(&handle).await;
    change(&handle, |world, c| {
        let named = host(world, "shop.example").unwrap();
        let endpoint = at(world, "endpoint:name:shop.example/tcp/443/GET /a").unwrap();
        c.set(named, tags(&["traffic"]));
        c.set_dyn(named, name("plugin.demo.k"), json!("v"));
        c.set(endpoint, comp::Note::new("idor?"));
    })
    .await;
    let (rows, _) = stored(&path).await;
    assert!(
        rows.iter().all(|r| r.0.contains("name:shop.example")),
        "{rows:?}"
    );

    // The scan validates the name for an address: the two hosts merge and
    // the merged-away host's rows move to the survivor's key. The endpoint
    // was not merged, only re-parented: its row stays where it is and still
    // resolves, because the name is now an alias.
    import_scan(&handle).await;
    settled(&handle).await;
    let world = shared(&handle);
    world.read(|world, _| {
        let scanned = host(world, "192.0.2.10").unwrap();
        assert_eq!(host(world, "shop.example"), Some(scanned));
        assert_eq!(world.get::<comp::Tags>(scanned), Some(&tags(&["traffic"])));
    });
    assert_eq!(world.resets(), 0, "a merge, not a rebuild");
    let merged = vec![
        row(
            "endpoint:name:shop.example/tcp/443/GET /a",
            "note",
            1,
            r#"{"text":"idor?"}"#,
        ),
        row("host:ip:192.0.2.10", "plugin.demo.k", 1, r#""v""#),
        row("host:ip:192.0.2.10", "tags", 1, r#"{"tags":["traffic"]}"#),
    ];
    assert_eq!(stored(&path).await.0, merged);

    // Every history row goes: the endpoint entity is despawned by the
    // rebuild. Nothing is deleted from the file.
    let store = handle.inner.world.overlay_store().unwrap();
    let writes = store.writes();
    history.delete(vec![inserted[0].id]).await.unwrap();
    until("a rebuild", || world.resets() == 1).await;
    settled(&handle).await;
    world.read(|world, _| {
        let scanned = host(world, "192.0.2.10").unwrap();
        assert_eq!(world.get::<comp::Tags>(scanned), Some(&tags(&["traffic"])));
        assert_eq!(world.get_dyn(scanned, "plugin.demo.k"), Some(&json!("v")));
        assert!(at(world, "endpoint:ip:192.0.2.10/tcp/443/GET /a").is_none());
    });
    assert_eq!(stored(&path).await.0, merged);
    assert_eq!(store.writes(), writes, "a rebuild writes nothing");

    // The endpoint comes back with new traffic, and its note with it.
    history
        .insert(vec![get("shop.example", 443, "/a?id=2")])
        .await
        .unwrap();
    settled(&handle).await;
    world.read(|world, _| {
        let endpoint = at(world, "endpoint:ip:192.0.2.10/tcp/443/GET /a").unwrap();
        assert_eq!(
            world.get::<comp::Note>(endpoint).map(|n| n.text.as_str()),
            Some("idor?")
        );
    });
    assert_eq!(store.writes(), writes);

    // Only an explicit remove deletes a row.
    change(&handle, |world, c| {
        let scanned = host(world, "192.0.2.10").unwrap();
        c.remove::<comp::Tags>(scanned);
        c.remove_dyn(scanned, name("plugin.demo.k"));
    })
    .await;
    assert_eq!(stored(&path).await.0, merged[..1].to_vec());
    rig.shutdown(Duration::from_secs(3)).await;
}

// ---- a newer file ---------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_newer_overlay_is_unavailable_and_everything_else_works() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let path = rig.db_path();
    import_scan(&handle).await;
    settled(&handle).await;
    change(&handle, |world, c| {
        c.set(host(world, "192.0.2.10").unwrap(), tags(&["kept"]));
    })
    .await;
    raw(&path)
        .execute(
            "UPDATE subsystem_schema SET version = 99 WHERE name = 'graph'",
            [],
        )
        .unwrap();
    let dump = |path: &Path| -> Vec<String> {
        let conn = raw(path);
        let mut out: Vec<String> = conn
            .prepare("SELECT entity_key || '|' || component || '|' || version || '|' || value FROM graph_components ORDER BY 1")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let version: i64 = conn
            .query_row(
                "SELECT version FROM subsystem_schema WHERE name = 'graph'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        out.push(format!("graph={version}"));
        out
    };
    let before = dump(&path);

    let rig = rig.restart().await;
    let handle = rig.engine.handle();
    let history = handle.inner.history.clone().unwrap();
    history
        .insert(vec![get("shop.example", 443, "/a")])
        .await
        .unwrap();
    settled(&handle).await;
    let world = shared(&handle);
    let OverlayCover::Unavailable(why) = world.coverage().overlay else {
        panic!("{:?}", world.coverage().overlay);
    };
    assert!(why.contains("newer"), "{why}");
    assert!(handle.inner.world.overlay_store().is_none());

    // The project is open and the graph answers, from the world too.
    world.read(|world, _| {
        let scanned = host(world, "192.0.2.10").unwrap();
        assert_eq!(world.get::<comp::Tags>(scanned), None, "nothing was read");
        assert!(at(world, "endpoint:ip:192.0.2.10/tcp/443/GET /a").is_some());
    });
    let assets = handle.inner.assets.clone().unwrap();
    let pivots = handle.inner.world.pivots();
    let graph = WorldGraph::new(&history, &world, &pivots).with_assets(&assets);
    let scanned = EntityRef::from_node(NodeId::Host("192.0.2.10".into()));
    let view = graph.resolve(&scanned).await.unwrap();
    assert_eq!(view.tracked, Tracked::Entity, "the world answers: {view:?}");
    let neighbors = graph.neighbors(&scanned).await.unwrap();
    assert!(!neighbors.groups.is_empty());

    // A change lives in memory for the session; nothing is written.
    change(&handle, |world, c| {
        c.set(host(world, "192.0.2.10").unwrap(), tags(&["session"]));
    })
    .await;
    world.read(|world, _| {
        let scanned = host(world, "192.0.2.10").unwrap();
        assert_eq!(world.get::<comp::Tags>(scanned), Some(&tags(&["session"])));
    });
    // A rebuild keeps saying why.
    let row = history
        .insert(vec![get("gone.example", 443, "/")])
        .await
        .unwrap();
    history.delete(vec![row[0].id]).await.unwrap();
    until("a rebuild", || world.resets() == 1).await;
    settled(&handle).await;
    assert!(matches!(
        world.coverage().overlay,
        OverlayCover::Unavailable(_)
    ));

    let rig = rig.restart().await;
    assert_eq!(dump(&path), before, "never downgraded, nothing written");
    rig.shutdown(Duration::from_secs(3)).await;
}

// ---- failed writes ----------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_write_that_keeps_failing_degrades_and_nothing_stops() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let path = rig.db_path();
    import_scan(&handle).await;
    settled(&handle).await;
    // The table goes away under the running engine: every write fails.
    raw(&path)
        .execute_batch("ALTER TABLE graph_components RENAME TO graph_components_gone")
        .unwrap();
    change(&handle, |world, c| {
        c.set(host(world, "192.0.2.10").unwrap(), tags(&["unsaved"]));
    })
    .await;
    let world = shared(&handle);
    let OverlayCover::Loaded(load) = world.coverage().overlay else {
        panic!("{:?}", world.coverage().overlay);
    };
    assert!(load.write_error.is_some(), "degraded, with the reason");
    world.read(|world, _| {
        let scanned = host(world, "192.0.2.10").unwrap();
        assert_eq!(world.get::<comp::Tags>(scanned), Some(&tags(&["unsaved"])));
    });
    // Ingest and the rest of the world are not affected.
    handle
        .inner
        .history
        .clone()
        .unwrap()
        .insert(vec![get("shop.example", 443, "/still")])
        .await
        .unwrap();
    settled(&handle).await;
    // The failed change is kept, not dropped (QA review EG3).
    assert!(handle.inner.world.overlay_backlog() > 0);
    // Once writes work again, the next write saves the backlog with it and
    // the degraded state clears.
    raw(&path)
        .execute_batch("ALTER TABLE graph_components_gone RENAME TO graph_components")
        .unwrap();
    change(&handle, |world, c| {
        c.set(host(world, "192.0.2.10").unwrap(), comp::Note::new("saved"));
    })
    .await;
    let (rows, _) = stored(&path).await;
    assert_eq!(
        rows,
        vec![
            row("host:ip:192.0.2.10", "note", 1, r#"{"text":"saved"}"#),
            row("host:ip:192.0.2.10", "tags", 1, r#"{"tags":["unsaved"]}"#),
        ]
    );
    assert_eq!(handle.inner.world.overlay_backlog(), 0);
    assert!(matches!(
        world.coverage().overlay,
        OverlayCover::Loaded(ref load) if load.write_error.is_none()
    ));
    rig.shutdown(Duration::from_secs(3)).await;
}

/// A backlog is saved at shutdown too, when nothing else was written after
/// the failure; and a change submitted right before quitting is applied
/// and saved before shutdown returns.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_write_and_a_last_change_are_saved_at_shutdown() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let path = rig.db_path();
    import_scan(&handle).await;
    settled(&handle).await;
    raw(&path)
        .execute_batch("ALTER TABLE graph_components RENAME TO graph_components_gone")
        .unwrap();
    change(&handle, |world, c| {
        c.set(host(world, "192.0.2.10").unwrap(), tags(&["kept"]));
    })
    .await;
    assert!(handle.inner.world.overlay_backlog() > 0);
    raw(&path)
        .execute_batch("ALTER TABLE graph_components_gone RENAME TO graph_components")
        .unwrap();
    // Submitted, not waited for: the quit comes straight after.
    assert!(handle.inner.world.submit(|world| {
        let mut c = Commands::new();
        c.set_dyn(
            host(world, "192.0.2.10").unwrap(),
            name("plugin.demo.last"),
            json!(1),
        );
        c
    }));
    let rig = rig.restart().await;
    let (rows, _) = stored(&path).await;
    assert_eq!(
        rows,
        vec![
            row("host:ip:192.0.2.10", "plugin.demo.last", 1, "1"),
            row("host:ip:192.0.2.10", "tags", 1, r#"{"tags":["kept"]}"#),
        ]
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// More batches than the queue holds while the disk is locked: none is
/// dropped, the order of writes to one row is kept, nothing waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_full_write_queue_drops_nothing_and_keeps_the_order() {
    const CHANGES: usize = super::overlay::QUEUE + 200;
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let path = rig.db_path();
    import_scan(&handle).await;
    settled(&handle).await;
    let blocker = raw(&path);
    blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
    let plan = |i: usize| {
        move |world: &World| {
            let mut c = Commands::new();
            let scanned = host(world, "192.0.2.10").unwrap();
            c.set(scanned, tags(&[&format!("t{i:04}")]));
            c.set_dyn(scanned, name(&format!("plugin.q.k{}", i % 7)), json!(i));
            c
        }
    };
    // Park the writer first (QA, 2026-12-06): it joins up to WRITE_BATCH
    // queued ops into one group before it blocks on the lock, so when it is
    // polled late (a loaded test run) its first group swallowed ~1,000 of
    // these batches and the queue never filled: "the queue overflowed"
    // failed though nothing was lost. With the writer already holding one
    // change against the lock, the queue fills and overflows every time.
    assert!(handle.inner.world.submit(plan(0)));
    until(
        "the writer to hold the first change against the lock",
        || handle.inner.world.overlay_holding() > 0,
    )
    .await;
    for i in 1..CHANGES {
        let deadline = tokio::time::Instant::now() + WAIT;
        // A full inbox refuses; the world task drains it quickly.
        while !handle.inner.world.submit(plan(i)) {
            assert!(tokio::time::Instant::now() < deadline, "the inbox is stuck");
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }
    until("every change to reach the world", || {
        handle.inner.world.inbox_empty()
    })
    .await;
    assert!(
        handle.inner.world.overlay_overflows() > 0,
        "the queue overflowed"
    );
    blocker.execute_batch("COMMIT").unwrap();
    drop(blocker);
    until("the writes to land", || {
        handle.inner.world.overlay_idle() && handle.inner.world.overlay_backlog() == 0
    })
    .await;
    let (rows, _) = stored(&path).await;
    let value = |component: &str| {
        rows.iter()
            .find(|r| r.1 == component)
            .and_then(|r| r.3.clone())
            .unwrap()
    };
    assert_eq!(
        value("tags"),
        format!(r#"{{"tags":["t{:04}"]}}"#, CHANGES - 1)
    );
    for k in 0..7 {
        let last = (0..CHANGES).rev().find(|i| i % 7 == k).unwrap();
        assert_eq!(value(&format!("plugin.q.k{k}")), last.to_string());
    }
    assert!(matches!(
        shared(&handle).coverage().overlay,
        OverlayCover::Loaded(ref load) if load.write_error.is_none()
    ));
    rig.shutdown(Duration::from_secs(3)).await;
}

// ---- concurrency -----------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_write_waits_for_the_database_without_holding_the_world() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let path = rig.db_path();
    import_scan(&handle).await;
    settled(&handle).await;
    let world = shared(&handle);

    // Another connection holds the write lock: the overlay's write waits.
    let blocker = raw(&path);
    blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert!(handle.inner.world.submit(|world| {
        let mut c = Commands::new();
        c.set(host(world, "192.0.2.10").unwrap(), tags(&["locked"]));
        c
    }));
    // The world has the change at once: applying never waits for SQLite.
    until("the change to reach the world", || {
        world.read(|world, _| {
            host(world, "192.0.2.10")
                .and_then(|id| world.get::<comp::Tags>(id))
                .is_some()
        })
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!handle.inner.world.overlay_idle(), "the write is waiting");
    // While it waits the world task keeps working and readers are served:
    // nothing is held across the wait.
    for i in 0..20 {
        assert!(handle.inner.world.submit(move |world| {
            let mut c = Commands::new();
            c.set(
                host(world, "192.0.2.10").unwrap(),
                comp::Seen::once(i64::from(i)),
            );
            c
        }));
    }
    until("the task to keep applying", || {
        world.read(|world, _| {
            host(world, "192.0.2.10")
                .and_then(|id| world.get::<comp::Seen>(id))
                .is_some_and(|seen| seen.count >= 20)
        })
    })
    .await;
    assert!(!handle.inner.world.overlay_idle());
    blocker.execute_batch("COMMIT").unwrap();
    drop(blocker);
    until("the write to land", || handle.inner.world.overlay_idle()).await;
    assert_eq!(
        stored(&path).await.0,
        vec![row(
            "host:ip:192.0.2.10",
            "tags",
            1,
            r#"{"tags":["locked"]}"#
        )]
    );
    assert!(matches!(
        world.coverage().overlay,
        OverlayCover::Loaded(ref load) if load.write_error.is_none()
    ));
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_history_burst_during_overlay_writes_loses_nothing() {
    const CHUNKS: usize = 20;
    const PER_CHUNK: usize = 100;
    const CHANGES: usize = 200;
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let path = rig.db_path();
    import_scan(&handle).await;
    settled(&handle).await;
    let history = handle.inner.history.clone().unwrap();

    let inserts = tokio::spawn({
        let history = history.clone();
        async move {
            for chunk in 0..CHUNKS {
                let rows: Vec<NewEntry> = (0..PER_CHUNK)
                    .map(|i| {
                        let n = chunk * PER_CHUNK + i;
                        get(
                            &format!("h{}.burst.test", n % 20),
                            443,
                            &format!("/p/{}?q={n}", n % 40),
                        )
                    })
                    .collect();
                history.insert(rows).await.unwrap();
            }
        }
    });
    for i in 0..CHANGES {
        // One row write per change, each its own batch for the writer.
        let accepted = handle.inner.world.submit(move |world| {
            let mut c = Commands::new();
            let scanned = host(world, "192.0.2.10").unwrap();
            c.set(scanned, tags(&[&format!("t{i:03}")]));
            c.set_dyn(
                scanned,
                name(&format!("plugin.burst.k{}", i % 10)),
                json!(i),
            );
            c
        });
        assert!(accepted, "the inbox took change {i}");
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    inserts.await.unwrap();
    settled(&handle).await;

    assert_eq!(history.len().await.unwrap(), (CHUNKS * PER_CHUNK) as u64);
    let world = shared(&handle);
    world.read(|world, coverage| {
        assert!(coverage.history.complete);
        let hosts = (0..20)
            .filter(|n| host(world, &format!("h{n}.burst.test")).is_some())
            .count();
        assert_eq!(hosts, 20);
        let scanned = host(world, "192.0.2.10").unwrap();
        // A `set` replaces: the last change is the value.
        assert_eq!(
            world.get::<comp::Tags>(scanned),
            Some(&tags(&[&format!("t{:03}", CHANGES - 1)]))
        );
    });
    let (rows, _) = stored(&path).await;
    assert_eq!(rows.len(), 11, "the tags row and ten plugin rows");
    let saved: comp::Tags = serde_json::from_str(
        rows.iter()
            .find(|r| r.1 == "tags")
            .and_then(|r| r.3.as_deref())
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        saved,
        tags(&[&format!("t{:03}", CHANGES - 1)]),
        "the last change was written last"
    );
    for k in 0..10 {
        let value = rows
            .iter()
            .find(|r| r.1 == format!("plugin.burst.k{k}"))
            .and_then(|r| r.3.clone())
            .unwrap();
        assert_eq!(value, (CHANGES - 10 + k).to_string(), "the last value won");
    }
    assert!(matches!(
        world.coverage().overlay,
        OverlayCover::Loaded(ref load) if load.write_error.is_none()
    ));
    rig.shutdown(Duration::from_secs(3)).await;
}

// ---- rebuild timing (design 5.9) -----------------------------------------------------

/// Resident set size of this process, in MiB.
fn rss_mib() -> f64 {
    let pages: f64 = std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|s| s.split_whitespace().nth(1).and_then(|p| p.parse().ok()))
        .unwrap_or(0.0);
    pages * 4096.0 / (1024.0 * 1024.0)
}

/// A request of the timing project: 50 hosts, 40 paths each (2,000
/// endpoints over three methods), query, form and JSON parameters, cookies.
fn timing_entry(n: usize) -> NewEntry {
    let host = format!("app{}.timing.test", n % 50);
    let path = format!("/section{}/item{}", (n / 50) % 8, (n / 400) % 5);
    let common = format!(
        "Host: {host}\r\nUser-Agent: Mozilla/5.0 timing/1.0\r\nAccept: */*\r\n\
         Cookie: session={n:016x}; theme=dark\r\n"
    );
    let request = match n % 3 {
        0 => format!(
            "GET {path}?page={}&q={n:x}&sort=price HTTP/1.1\r\n{common}\r\n",
            n % 50
        ),
        1 => {
            let body = format!("csrf={n:016x}&item={n}&comment={}", "lorem+".repeat(40));
            format!(
                "POST {path} HTTP/1.1\r\n{common}Content-Type: application/x-www-form-urlencoded\r\n\
                 Content-Length: {}\r\n\r\n{body}",
                body.len()
            )
        }
        _ => {
            let body = format!(
                "{{\"id\":{n},\"nonce\":\"{n:016x}\",\"items\":[{{\"sku\":\"a\"}}],\"text\":\"{}\"}}",
                "lorem ".repeat(30)
            );
            format!(
                "PUT {path} HTTP/1.1\r\n{common}Content-Type: application/json\r\n\
                 Content-Length: {}\r\n\r\n{body}",
                body.len()
            )
        }
    };
    let body = format!(
        "<!doctype html><title>{n}</title><p>{}",
        "lorem ".repeat(80)
    );
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Https, host, 443),
        HttpMessage::request(request.into_bytes()),
        Some(HttpMessage::response(response.into_bytes())),
    )
}

/// 2,000 hosts with 10 open services each.
fn timing_scan() -> String {
    let mut xml = String::from(
        "<?xml version=\"1.0\"?>\n<nmaprun scanner=\"nmap\" args=\"nmap -sV 10.20.0.0/16\" \
         start=\"1700000000\" version=\"7.94\">\n",
    );
    for h in 0..2_000u32 {
        xml.push_str(&format!(
            "<host starttime=\"1700000000\" endtime=\"1700000100\"><status state=\"up\"/>\
             <address addr=\"10.20.{}.{}\" addrtype=\"ipv4\"/>\
             <hostnames><hostname name=\"h{h}.corp.test\" type=\"user\"/></hostnames><ports>",
            h / 250,
            h % 250 + 1
        ));
        for port in [21, 22, 25, 53, 80, 110, 143, 443, 3306, 8080] {
            xml.push_str(&format!(
                "<port protocol=\"tcp\" portid=\"{port}\"><state state=\"open\"/>\
                 <service name=\"svc{port}\" product=\"prod\" version=\"1.{}\"/></port>",
                h % 9
            ));
        }
        xml.push_str("</ports></host>\n");
    }
    xml.push_str("</nmaprun>");
    xml
}

/// Design 5.9: how long the world takes to build when a large project
/// opens. Prints numbers; asserts only that the build completes.
///
/// `cargo test --release -p hexe-tui --bin hexe -- --ignored rebuild_timing --nocapture`
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "timing: builds a 100,000-row project; run in release with --nocapture"]
async fn rebuild_timing_on_a_hundred_thousand_rows() {
    const ROWS: usize = 100_000;
    const FINDINGS: usize = 500;
    const SAVED: usize = 1_000;
    let dir = tempfile::tempdir().unwrap();
    let paths = DataPaths::under(dir.path());
    std::fs::create_dir_all(paths.history_db.parent().unwrap()).unwrap();

    // The project, written by the stores themselves.
    let made = std::time::Instant::now();
    {
        let history = HistoryStore::open(&paths.history_db, StoreOptions::default())
            .await
            .unwrap();
        for start in (0..ROWS).step_by(1_000) {
            let rows: Vec<NewEntry> = (start..start + 1_000).map(timing_entry).collect();
            history.insert(rows).await.unwrap();
        }
        let assets = AssetStore::open(&paths.history_db, AssetOptions::default())
            .await
            .unwrap();
        assets
            .import_bytes("big.xml", timing_scan().into_bytes())
            .await
            .unwrap();
        let findings = FindingsStore::open(&paths.history_db, FindingOptions::default())
            .await
            .unwrap();
        for i in 0..FINDINGS {
            let mut draft = FindingDraft::titled(format!("Finding {i}"));
            draft.assets = vec![Asset::host(format!("10.20.{}.{}", i / 250, i % 250 + 1))];
            findings.create(draft, Vec::new()).await.unwrap();
        }
        let overlay = GraphOverlayStore::open(&paths.history_db, Duration::from_secs(5))
            .await
            .unwrap();
        // 500 tags rows on scanned hosts, 500 plugin values on traffic hosts.
        let ops: Vec<WriteOp> = (0..SAVED)
            .map(|i| {
                let n = i / 2;
                if i % 2 == 0 {
                    WriteOp::PutComponent {
                        key: format!("host:ip:10.20.{}.{}", n / 250, n % 250 + 1),
                        component: "tags".to_owned(),
                        version: 1,
                        value: format!("{{\"tags\":[\"t{n}\"]}}"),
                    }
                } else {
                    WriteOp::PutComponent {
                        key: format!("host:name:app{}.timing.test", n % 50),
                        component: format!("plugin.timing.k{}", n / 50),
                        version: 1,
                        value: n.to_string(),
                    }
                }
            })
            .collect();
        overlay.apply(ops).await.unwrap();
        assert_eq!(history.len().await.unwrap(), ROWS as u64);
        assert_eq!(assets.hosts().await.unwrap().len(), 2_000);
    }
    let size = std::fs::metadata(&paths.history_db).unwrap().len();
    println!(
        "project: {ROWS} history rows, 2000 hosts x 10 services, {FINDINGS} findings, \
         {SAVED} overlay rows; {:.0} MiB on disk; written in {:.1?}",
        size as f64 / (1024.0 * 1024.0),
        made.elapsed()
    );

    let rss_before = rss_mib();
    let (tx, mut rx) = notice::channel(notice::UI_CHANNEL_CAPACITY);
    tokio::spawn(async move { while rx.recv().await.is_some() {} });
    let opened = std::time::Instant::now();
    let engine = Engine::start(RealEngine::options(dir.path()), tx)
        .await
        .unwrap();
    let started = opened.elapsed();
    let handle = engine.handle();
    let world = shared(&handle);
    let mut at: [Option<Duration>; 5] = [None; 5];
    let labels = ["overlay", "assets", "findings", "credentials", "history"];
    let deadline = std::time::Instant::now() + Duration::from_secs(600);
    while at.iter().any(Option::is_none) {
        assert!(
            std::time::Instant::now() < deadline,
            "the build did not finish: {at:?}"
        );
        let coverage = world.coverage();
        let done = [
            coverage.overlay.is_loaded(),
            coverage.assets.is_some(),
            coverage.findings.is_some(),
            coverage.creds.is_some(),
            coverage.history.complete,
        ];
        for (slot, done) in at.iter_mut().zip(done) {
            if done && slot.is_none() {
                *slot = Some(opened.elapsed());
            }
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let rss_after = rss_mib();
    println!("engine start returned after {started:.1?}");
    for (label, at) in labels.iter().zip(at) {
        println!("  {label:<12} complete at {:.1?}", at.unwrap());
    }
    println!(
        "process RSS: {rss_before:.0} MiB before open, {rss_after:.0} MiB after the build \
         (+{:.0} MiB)",
        rss_after - rss_before
    );
    world.read(|world, coverage| {
        let count = |n: &str| world.count_named(n);
        println!(
            "world: {} entities ({} hosts, {} ports, {} endpoints, {} params), {} relations; \
             {} tags and {} plugin values attached",
            world.len(),
            count("host"),
            count("port"),
            count("endpoint"),
            count("param"),
            world.relations().len(),
            count("tags"),
            (0..10)
                .map(|k| count(&format!("plugin.timing.k{k}")))
                .sum::<usize>(),
        );
        assert!(coverage.history.complete);
        assert_eq!(count("tags"), SAVED / 2);
    });
    let store = handle.inner.world.overlay_store().unwrap();
    assert_eq!(store.writes(), 0, "the build wrote nothing to the overlay");
    engine.shutdown(Duration::from_secs(5)).await;
}

// ---- the last flush (quit under lock contention) -------------------------------------

/// The lock wait the last-flush tests give the overlay's connection.
const SHORT_BUSY: Duration = Duration::from_millis(400);

/// An engine whose overlay waits [`SHORT_BUSY`] for the database lock.
async fn start_with_short_busy() -> RealEngine {
    super::overlay::TEST_BUSY
        .scope(SHORT_BUSY, RealEngine::start())
        .await
}

#[test]
fn the_last_flush_waits_longer_than_a_lock_wait_and_one_retry() {
    for busy in [SHORT_BUSY, Duration::from_secs(5)] {
        let wait = super::overlay::final_flush_wait(busy);
        assert!(wait > busy * 2, "{wait:?} for a lock wait of {busy:?}");
        assert!(wait <= busy * 2 + Duration::from_secs(1));
    }
}

/// Another connection holds the write lock for longer than one lock wait
/// when the user quits: the first try fails, the retry lands the change.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_quit_under_lock_contention_still_saves_the_last_change() {
    let rig = start_with_short_busy().await;
    let handle = rig.engine.handle();
    let path = rig.db_path();
    import_scan(&handle).await;
    settled(&handle).await;
    let blocker = raw(&path);
    blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
    // Submitted, not waited for: the quit comes straight after.
    assert!(handle.inner.world.submit(|world| {
        let mut c = Commands::new();
        c.set(host(world, "192.0.2.10").unwrap(), tags(&["at quit"]));
        c
    }));
    let release = std::thread::spawn(move || {
        std::thread::sleep(SHORT_BUSY + SHORT_BUSY / 2);
        blocker.execute_batch("COMMIT").unwrap();
    });
    let RealEngine { engine, dir, .. } = rig;
    let report = engine.shutdown(Duration::from_secs(3)).await;
    release.join().unwrap();
    assert!(
        !report.cut_off.contains(&"graph overlay save"),
        "{report:?}"
    );
    assert_eq!(
        stored(&path).await.0,
        vec![row(
            "host:ip:192.0.2.10",
            "tags",
            1,
            r#"{"tags":["at quit"]}"#
        )]
    );
    drop(dir);
}

/// The lock outlasts the bound: the quit returns within it, nothing
/// panics, and the loss is reported (the log has the row count).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_quit_against_a_lock_that_stays_gives_up_within_the_bound_and_says_so() {
    let rig = start_with_short_busy().await;
    let handle = rig.engine.handle();
    let path = rig.db_path();
    import_scan(&handle).await;
    settled(&handle).await;
    let world = shared(&handle);
    let blocker = raw(&path);
    blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert!(handle.inner.world.submit(|world| {
        let mut c = Commands::new();
        c.set(host(world, "192.0.2.10").unwrap(), tags(&["lost"]));
        c
    }));
    drop(handle);
    let RealEngine { engine, dir, .. } = rig;
    let started = std::time::Instant::now();
    let report = engine.shutdown(Duration::from_secs(3)).await;
    let took = started.elapsed();
    // The world task's own stop wait, then the overlay's bound; the rest of
    // the shutdown runs beside it.
    let bound = Duration::from_secs(2) + super::overlay::final_flush_wait(SHORT_BUSY);
    assert!(
        took < bound + Duration::from_secs(1),
        "the quit took {took:?}"
    );
    assert!(report.cut_off.contains(&"graph overlay save"), "{report:?}");
    let OverlayCover::Loaded(load) = world.coverage().overlay else {
        panic!("{:?}", world.coverage().overlay);
    };
    assert!(load.write_error.is_some(), "the loss is recorded");
    blocker.execute_batch("COMMIT").unwrap();
    drop(blocker);
    assert!(stored(&path).await.0.is_empty());
    drop(dir);
}

/// A quit with nothing to save does not wait for anything.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_quit_with_nothing_to_save_does_not_wait_for_the_lock() {
    let rig = start_with_short_busy().await;
    let handle = rig.engine.handle();
    let path = rig.db_path();
    settled(&handle).await;
    drop(handle);
    // Readers do not block and are not blocked in WAL mode; a writer would
    // be. Nothing is queued, so the overlay's writer never asks.
    let blocker = raw(&path);
    blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
    let RealEngine { engine, dir, .. } = rig;
    let started = std::time::Instant::now();
    let report = engine.shutdown(Duration::from_secs(3)).await;
    let took = started.elapsed();
    assert!(
        !report.cut_off.contains(&"graph overlay save"),
        "{report:?}"
    );
    assert!(
        took < super::overlay::final_flush_wait(SHORT_BUSY),
        "the quit took {took:?}"
    );
    drop(blocker);
    drop(dir);
}

// ---- rows past the load cap ------------------------------------------------------------

#[test]
fn folding_keeps_the_first_condition_of_a_read_first_write() {
    use hexe_core::graph::overlay::Held;
    let put = |value: &str| WriteOp::PutComponent {
        key: "host:ip:192.0.2.10".into(),
        component: "tags".into(),
        version: 1,
        value: value.into(),
    };
    let first = |held: Option<&str>, op: WriteOp| WriteOp::ReadFirst {
        op: Box::new(op),
        held: held.map(|value| Held {
            version: 1,
            value: value.to_owned(),
        }),
    };
    // Two read-first writes: the last value, on the first one's condition.
    assert_eq!(
        super::overlay::coalesce(vec![first(None, put("a")), first(Some("a"), put("b"))]),
        vec![first(None, put("b"))]
    );
    assert_eq!(
        super::overlay::coalesce(vec![
            first(Some("x"), put("a")),
            first(Some("a"), put("b")),
            first(Some("b"), put("c")),
        ]),
        vec![first(Some("x"), put("c"))]
    );
    // After a plain write there is no condition left to keep.
    assert_eq!(
        super::overlay::coalesce(vec![put("a"), first(Some("a"), put("b"))]),
        vec![put("b")]
    );
    // A plain write after a read-first one still answers to its condition.
    assert_eq!(
        super::overlay::coalesce(vec![first(None, put("a")), put("b")]),
        vec![first(None, put("b"))]
    );
}

/// The file holds more rows than one load reads, and the row of the host
/// the user tags is among the unread ones: it is read before the write,
/// combined, and the rows this build cannot read stay as they are.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_row_past_the_load_cap_is_read_and_combined_not_overwritten() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let path = rig.db_path();
    import_scan(&handle).await;
    settled(&handle).await;
    {
        // As many rows as a load reads, all sorting before the host's own.
        let mut conn = raw(&path);
        let tx = conn.transaction().unwrap();
        {
            let mut insert = tx
                .prepare(
                    "INSERT INTO graph_components (entity_key, component, version, value)
                     VALUES (?, 'tags', 1, '{\"tags\":[\"f\"]}')",
                )
                .unwrap();
            for i in 0..Limits::default().rows {
                let key = format!("host:ip:10.{}.{}.{}", i >> 16, (i >> 8) & 255, i & 255);
                insert.execute([key]).unwrap();
            }
        }
        tx.commit().unwrap();
    }
    put(
        &path,
        "host:ip:192.0.2.10",
        "tags",
        1,
        r#"{"tags":["old"]}"#,
    );
    put(&path, "host:ip:192.0.2.10", "note", 1, "{not json");
    put(&path, "host:ip:192.0.2.10", "plugin.demo.k", 1, r#""old""#);

    let rig = rig.restart().await;
    let handle = rig.engine.handle();
    settled(&handle).await;
    let world = shared(&handle);
    assert!(matches!(
        world.coverage().overlay,
        OverlayCover::Loaded(ref load) if load.truncated
    ));
    world.read(|world, _| {
        let scanned = host(world, "192.0.2.10").unwrap();
        assert_eq!(world.get::<comp::Tags>(scanned), None, "not read at load");
    });
    change(&handle, |world, c| {
        let scanned = host(world, "192.0.2.10").unwrap();
        c.set(scanned, tags(&["new"]));
        c.set(scanned, comp::Note::new("typed today"));
        c.set_dyn(scanned, name("plugin.demo.k"), json!("new"));
    })
    .await;
    assert_eq!(handle.inner.world.overlay_backlog(), 0);
    world.read(|world, coverage| {
        let scanned = host(world, "192.0.2.10").unwrap();
        assert_eq!(
            world.get::<comp::Tags>(scanned),
            Some(&tags(&["new", "old"])),
            "the stored tags were read and joined"
        );
        assert_eq!(world.get_dyn(scanned, "plugin.demo.k"), Some(&json!("new")));
        assert!(matches!(
            coverage.overlay,
            OverlayCover::Loaded(ref load) if load.write_error.is_none()
        ));
    });
    let mine: Rows = stored_rows_of(&path, "host:ip:192.0.2.10");
    assert_eq!(
        mine,
        vec![
            // Not JSON: kept byte for byte, the new note is not saved.
            row("host:ip:192.0.2.10", "note", 1, "{not json"),
            row("host:ip:192.0.2.10", "plugin.demo.k", 1, r#""new""#),
            row("host:ip:192.0.2.10", "tags", 1, r#"{"tags":["new","old"]}"#),
        ]
    );
    // A remove of the unreadable note leaves its row alone too.
    change(&handle, |world, c| {
        c.remove::<comp::Note>(host(world, "192.0.2.10").unwrap());
    })
    .await;
    assert_eq!(stored_rows_of(&path, "host:ip:192.0.2.10").len(), 3);
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The stored component rows under `key`, read with plain SQL.
fn stored_rows_of(path: &Path, key: &str) -> Rows {
    let conn = raw(path);
    let mut stmt = conn
        .prepare(
            "SELECT entity_key, component, version, value FROM graph_components
             WHERE entity_key = ? ORDER BY component",
        )
        .unwrap();
    let rows = stmt
        .query_map([key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap();
    rows.map(Result::unwrap).collect()
}
