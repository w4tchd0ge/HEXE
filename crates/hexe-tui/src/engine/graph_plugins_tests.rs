//! The plugins' graph systems through a real engine (EG6): ingest and the
//! built-in systems never wait on a slow or panicking plugin, a plugin's
//! writes reach the overlay and come back after a restart, and with the
//! plugin gone its rows stay untouched.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use hexe_core::graph::overlay::{GraphOverlayStore, Limits};
use hexe_core::graph::world::components as comp;
use hexe_core::graph::world::{Dir, DurableKey, World};
use hexe_core::graph::SharedWorld;
use hexe_core::history::{NewEntry, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use hexe_core::plugin::{
    GraphCx, GraphInterest, GraphOps, GraphSystem, Plugin, PluginChange, PluginError, PluginMeta,
    Registrar, SurfaceMeta, API_VERSION,
};
use serde_json::{json, Value};

use crate::engine::EngineHandle;
use crate::testkit::engine::RealEngine;

const WAIT: Duration = Duration::from_secs(30);

fn get(host: &str, n: usize) -> NewEntry {
    let req = format!("GET /item/{n}?id={n} HTTP/1.1\r\nHost: {host}\r\n\r\n");
    NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Https, host, 443),
        HttpMessage::request(req.into_bytes()),
        Some(HttpMessage::response(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<p>ok".to_vec(),
        )),
    )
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

fn shared(handle: &EngineHandle) -> Arc<SharedWorld> {
    handle.inner.world.shared()
}

/// Every request the world counted in `Seen` on its hosts.
fn seen(world: &World) -> u64 {
    world
        .iter::<comp::Host>()
        .filter_map(|(id, _)| world.get::<comp::Seen>(id))
        .map(|s| s.count)
        .sum()
}

fn load(handle: &EngineHandle, plugin: Arc<dyn Plugin>) {
    handle
        .inner
        .plugins
        .host()
        .lock()
        .unwrap()
        .load(plugin)
        .unwrap();
}

type RunFn = dyn Fn(&GraphCx<'_>, &[PluginChange], &mut GraphOps) + Send + Sync;

/// A native plugin with one system (and, when `declare`, a component
/// `mark` and a relation `link`).
struct Native {
    id: &'static str,
    interest: GraphInterest,
    run: Arc<RunFn>,
}

struct Sys {
    meta: SurfaceMeta,
    interest: GraphInterest,
    run: Arc<RunFn>,
}

impl GraphSystem for Sys {
    fn meta(&self) -> &SurfaceMeta {
        &self.meta
    }
    fn interest(&self) -> GraphInterest {
        self.interest.clone()
    }
    fn run(&self, cx: &GraphCx<'_>, changes: &[PluginChange], out: &mut GraphOps) {
        (self.run)(cx, changes, out);
    }
}

impl Plugin for Native {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: self.id.to_owned(),
            name: self.id.to_owned(),
            version: "1".to_owned(),
            api_version: API_VERSION,
            description: String::new(),
        }
    }
    fn register(&self, r: &Registrar<'_>) -> Result<(), PluginError> {
        r.graph_component::<Value>("mark", Some("Mark"))?;
        r.graph_relation("link")?;
        r.graph_system(Arc::new(Sys {
            meta: SurfaceMeta::current(format!("{}.sys", self.id), "sys"),
            interest: self.interest.clone(),
            run: Arc::clone(&self.run),
        }))
    }
}

fn native(
    id: &'static str,
    interest: GraphInterest,
    run: impl Fn(&GraphCx<'_>, &[PluginChange], &mut GraphOps) + Send + Sync + 'static,
) -> Arc<dyn Plugin> {
    Arc::new(Native {
        id,
        interest,
        run: Arc::new(run),
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ingest_and_built_in_systems_never_wait_on_a_slow_or_panicking_plugin() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let registry = handle.inner.plugins.registry();

    // Held until the test lets go: a system that never finishes on its own.
    let release = Arc::new(AtomicBool::new(false));
    // Let the held system go however the test ends (a failed assertion
    // must not leave the runtime waiting for its thread forever).
    struct Release(Arc<AtomicBool>);
    impl Drop for Release {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }
    let _guard = Release(Arc::clone(&release));
    let entered = Arc::new(AtomicUsize::new(0));
    let (hold, inside) = (Arc::clone(&release), Arc::clone(&entered));
    load(
        &handle,
        native("slow", GraphInterest::new().entities(), move |_, _, _| {
            inside.fetch_add(1, Ordering::AcqRel);
            while !hold.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(5));
            }
        }),
    );
    load(
        &handle,
        native("panics", GraphInterest::new().entities(), |_, _, _| {
            panic!("deliberate")
        }),
    );
    until("the slow system to be running", || {
        entered.load(Ordering::Acquire) > 0
    })
    .await;

    // A burst of inserts, in batches, each bounded.
    let history = handle.inner.history.clone().unwrap();
    let mut rows = 0u64;
    for batch in 0..20 {
        let entries: Vec<NewEntry> = (0..25)
            .map(|n| get(&format!("h{}.example", (batch * 25 + n) % 40), n))
            .collect();
        rows += entries.len() as u64;
        tokio::time::timeout(Duration::from_secs(10), history.insert(entries))
            .await
            .expect("the insert path never waits on a plugin")
            .unwrap();
    }
    let world = shared(&handle);
    until(
        "every row in the world, with the slow system still held",
        || world.read(|w, coverage| seen(w) == rows && coverage.history.complete),
    )
    .await;
    assert!(!release.load(Ordering::Acquire));
    assert_eq!(
        entered.load(Ordering::Acquire),
        1,
        "the slow system is still on its first run"
    );
    world.read(|w, _| {
        // The built-in systems ran too: the endpoints and their params.
        assert_eq!(w.iter::<comp::Host>().count(), 40);
        assert!(w.count_named("endpoint") >= 25);
    });

    // The panicking plugin is struck out (a strike per run; the burst may
    // have reached it as one batch, so more traffic follows until it is);
    // the Extensions tab hears of it.
    let deadline = tokio::time::Instant::now() + WAIT;
    let mut n = 0;
    while !registry.is_disabled("panics") {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the panicking plugin was never disabled"
        );
        n += 1;
        history
            .insert(vec![get(&format!("late{n}.example"), n)])
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(registry.graph_stats("panics").strikes, 3);
    assert!(
        !registry.is_disabled("slow"),
        "a slow plugin only delays itself"
    );
    let host = handle.inner.plugins.host();
    {
        let mut host = host.lock().unwrap();
        host.poll_faults();
        assert_eq!(
            host.state("panics"),
            Some(hexe_core::plugin::PluginState::Faulted)
        );
    }

    // Let go, past its budget: the slow run is a strike, nothing applied.
    tokio::time::sleep(hexe_core::plugin::graph::NATIVE_RUN_BUDGET).await;
    release.store(true, Ordering::Release);
    let deadline = tokio::time::Instant::now() + WAIT;
    while registry.graph_stats("slow").strikes == 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "no strike for the slow plugin: {:?}, entered {}",
            registry.graph_stats("slow"),
            entered.load(Ordering::Acquire)
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    rig.shutdown(Duration::from_secs(3)).await;
}

type Rows = Vec<(String, String, i64, Option<String>)>;
type Relations = Vec<(String, String, String)>;

async fn stored(path: &std::path::Path) -> (Rows, Relations) {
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

/// Marks every host and links the first two it sees.
fn marker(cx: &GraphCx<'_>, _: &[PluginChange], out: &mut GraphOps) {
    let mut hosts: Vec<String> = cx
        .keys_with("seen", 100)
        .into_iter()
        .filter(|k| k.starts_with("host:"))
        .collect();
    hosts.sort();
    for host in &hosts {
        out.set_value(host, "plugin.keeper.mark", json!({ "seen": true }));
    }
    if let [a, b, ..] = hosts.as_slice() {
        out.relate_named(a, "plugin.keeper.link", b);
    }
}

fn at(world: &World, key: &str) -> Option<hexe_core::graph::world::EntityId> {
    world.lookup_durable(&key.parse::<DurableKey>().unwrap())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plugin_data_is_saved_comes_back_and_is_left_alone_without_the_plugin() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let path = rig.db_path();
    load(
        &handle,
        native("keeper", GraphInterest::new().entities(), marker),
    );
    handle
        .inner
        .history
        .clone()
        .unwrap()
        .insert(vec![get("a.example", 1), get("b.example", 2)])
        .await
        .unwrap();
    let world = shared(&handle);
    let link = hexe_core::plugin::graph::parse_relation("plugin.keeper.link").unwrap();
    until("the plugin's marks and link", || {
        world.read(|w, _| {
            let (Some(a), Some(b)) = (at(w, "host:name:a.example"), at(w, "host:name:b.example"))
            else {
                return false;
            };
            w.has_named(a, "plugin.keeper.mark")
                && w.has_named(b, "plugin.keeper.mark")
                && w.neighbors(a, &link, Dir::Out) == [b]
        })
    })
    .await;
    until("the overlay to be written", || {
        handle.inner.world.overlay_idle()
    })
    .await;
    let mark = r#"{"seen":true}"#;
    let expected_rows = vec![
        (
            "host:name:a.example".to_owned(),
            "plugin.keeper.mark".to_owned(),
            1,
            Some(mark.to_owned()),
        ),
        (
            "host:name:b.example".to_owned(),
            "plugin.keeper.mark".to_owned(),
            1,
            Some(mark.to_owned()),
        ),
    ];
    let expected_relations = vec![(
        "host:name:a.example".to_owned(),
        "plugin:plugin.keeper.link".to_owned(),
        "host:name:b.example".to_owned(),
    )];
    let deadline = tokio::time::Instant::now() + WAIT;
    let before = loop {
        let now = stored(&path).await;
        if now == (expected_rows.clone(), expected_relations.clone()) {
            break now;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "rows on disk: {now:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };

    // Reopen without the plugin: the rows load, nothing rewrites them.
    let rig = rig.restart().await;
    let handle = rig.engine.handle();
    assert_eq!(handle.inner.plugins.registry().graph_system_count(), 0);
    handle
        .inner
        .history
        .clone()
        .unwrap()
        .insert(vec![get("c.example", 3)])
        .await
        .unwrap();
    let world = shared(&handle);
    until("the reopened world", || {
        world.read(|w, c| {
            c.history.complete && seen(w) == 3 && at(w, "host:name:c.example").is_some()
        })
    })
    .await;
    world.read(|w, _| {
        let a = at(w, "host:name:a.example").unwrap();
        let b = at(w, "host:name:b.example").unwrap();
        let c = at(w, "host:name:c.example").unwrap();
        assert_eq!(
            w.get_dyn(a, "plugin.keeper.mark"),
            Some(&json!({ "seen": true }))
        );
        assert_eq!(w.neighbors(a, &link, Dir::Out), &[b]);
        assert!(
            !w.has_named(c, "plugin.keeper.mark"),
            "no plugin, no new marks"
        );
    });
    until("the overlay to be idle", || {
        handle.inner.world.overlay_idle()
    })
    .await;
    assert_eq!(stored(&path).await, before, "untouched byte for byte");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// EG6 review: a native system that never returns pins a thread of its own
/// (not one of tokio's blocking pool, which the stores need), its plugin is
/// disabled once the run is out past the hung limit, and the system is never
/// started a second time while that run is out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hung_native_system_is_disabled_and_never_takes_the_blocking_pool() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let registry = handle.inner.plugins.registry();
    let runtime = {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            if let Some(runtime) = handle.inner.world.plugin_runtime() {
                break runtime;
            }
            assert!(tokio::time::Instant::now() < deadline, "no plugin runtime");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    runtime.set_hung_after(Duration::from_millis(300));

    let release = Arc::new(AtomicBool::new(false));
    struct Release(Arc<AtomicBool>);
    impl Drop for Release {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }
    let _guard = Release(Arc::clone(&release));
    let entered = Arc::new(AtomicUsize::new(0));
    let (hold, inside) = (Arc::clone(&release), Arc::clone(&entered));
    load(
        &handle,
        native("hangs", GraphInterest::new().entities(), move |_, _, _| {
            inside.fetch_add(1, Ordering::AcqRel);
            while !hold.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(5));
            }
        }),
    );
    until("the system to be running", || {
        entered.load(Ordering::Acquire) > 0
    })
    .await;
    assert_eq!(runtime.runs_out(), 1);
    until("the hung plugin to be disabled", || {
        registry.is_disabled("hangs")
    })
    .await;
    // The fault reaches the host (the supervisor settles it there).
    let host = handle.inner.plugins.host();
    until("the host to show the fault", || {
        let mut host = host.lock().unwrap();
        host.poll_faults();
        host.state("hangs") == Some(hexe_core::plugin::PluginState::Faulted)
    })
    .await;
    assert!(registry
        .graph_stats("hangs")
        .last_strike
        .is_some_and(|why| why.starts_with("system did not return")));

    // The stores' blocking pool is free, and ingest goes on.
    tokio::time::timeout(Duration::from_secs(10), tokio::task::spawn_blocking(|| ()))
        .await
        .expect("the blocking pool never waits on a plugin")
        .unwrap();
    let history = handle.inner.history.clone().unwrap();
    tokio::time::timeout(
        Duration::from_secs(10),
        history.insert(vec![get("after-hang.example", 1)]),
    )
    .await
    .expect("ingest never waits on a hung plugin")
    .unwrap();

    // Re-enabled while the run is still out: it is not started again.
    assert!(registry.clear_disabled("hangs"));
    history
        .insert(vec![get("after-enable.example", 2)])
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(entered.load(Ordering::Acquire), 1, "never two runs at once");

    // Let go: the thread and its permit come back.
    release.store(true, Ordering::Release);
    until("the run to return its permit", || runtime.runs_out() == 0).await;
    rig.shutdown(Duration::from_secs(3)).await;
}
