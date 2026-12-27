//! The example graph plugin of `tests/graph_plugin/example.rs` (EG6), the
//! very file the integration test builds, run through a real engine: a
//! finding on a host gives the host its risk component, the row is saved
//! in the project, and the host offers the plugin's pivot. The Rhai
//! example (`docs/examples/plugins/graph-risk.rhai`) has its saved row
//! checked across two reopens, with and without the script.

#[path = "../../tests/graph_plugin/example.rs"]
mod example;

use std::sync::Arc;
use std::time::Duration;

use hexe_core::findings::{Asset, FindingDraft};
use hexe_core::graph::overlay::{GraphOverlayStore, Limits};
use hexe_core::graph::world::DurableKey;
use hexe_core::graph::PivotAction;
use serde_json::json;

use crate::testkit::engine::RealEngine;

const WAIT: Duration = Duration::from_secs(30);
const HOST: &str = "host:ip:192.0.2.10";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_example_plugin_runs_in_a_real_engine_and_its_row_is_saved() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let path = rig.db_path();
    handle
        .inner
        .plugins
        .host()
        .lock()
        .unwrap()
        .load(Arc::new(example::RiskPlugin))
        .unwrap();
    let mut draft = FindingDraft::titled("Reflected XSS");
    draft.assets = vec![Asset::host("192.0.2.10")];
    handle
        .inner
        .findings
        .clone()
        .unwrap()
        .create(draft, Vec::new())
        .await
        .unwrap();

    let world = handle.inner.world.shared();
    let key: DurableKey = HOST.parse().unwrap();
    let want = json!({ "findings": 1, "level": "low" });
    let deadline = tokio::time::Instant::now() + WAIT;
    while world.read(|w, _| {
        w.lookup_durable(&key)
            .and_then(|id| w.get_dyn(id, example::RISK).cloned())
            != Some(want.clone())
    }) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "no risk on the host"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    // The pivot, offered as data on the host.
    let registry = handle.inner.plugins.registry();
    let rows = world.read(|w, _| registry.graph_pivots(w, w.lookup_durable(&key).unwrap()));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].label, "Explain risk (low, 1 findings)");
    assert!(matches!(
        &rows[0].action,
        PivotAction::Plugin { plugin, item, entity_key }
            if plugin == example::ID && item == "explain" && entity_key == HOST
    ));

    // The row in the project.
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let store = GraphOverlayStore::open(&path, Duration::from_secs(5))
            .await
            .unwrap();
        let loaded = store.load(Limits::default()).await.unwrap();
        let row = loaded
            .components
            .iter()
            .find(|c| c.key == HOST && c.component == example::RISK);
        if let Some(row) = row {
            assert_eq!(
                row.value.as_deref(),
                Some(r#"{"findings":1,"level":"low"}"#)
            );
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the row was never saved"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The Rhai example's id, as the Extensions tab names a script file.
const RHAI_ID: &str = "script.graph-risk";
/// Its component.
const RHAI_RISK: &str = "plugin.script.graph-risk.risk";

/// `docs/examples/plugins/graph-risk.rhai`, loaded as the Extensions tab
/// loads a script.
fn rhai_example() -> Arc<dyn hexe_core::plugin::Plugin> {
    use hexe_core::plugin::rhai_bridge::{load_rhai, Budget};
    let source = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/examples/plugins/graph-risk.rhai"
    ))
    .unwrap();
    load_rhai(
        hexe_core::plugin::PluginMeta {
            id: RHAI_ID.to_owned(),
            name: "graph-risk".to_owned(),
            version: "—".to_owned(),
            api_version: hexe_core::plugin::API_VERSION,
            description: String::new(),
        },
        &source,
        // Time to spare: a busy machine must not stop a call here.
        Budget {
            max_time: Duration::from_secs(20),
            ..Budget::default()
        },
    )
    .unwrap()
}

/// Every saved component row: key, component, version, value text.
async fn saved_rows(path: &std::path::Path) -> Vec<(String, String, i64, Option<String>)> {
    let store = GraphOverlayStore::open(path, Duration::from_secs(5))
        .await
        .unwrap();
    store
        .load(Limits::default())
        .await
        .unwrap()
        .components
        .into_iter()
        .map(|c| (c.key, c.component, c.version, c.value))
        .collect()
}

async fn until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + WAIT;
    while !ready() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for: {what}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// The risk the world holds on [`HOST`].
fn risk_on_host(world: &hexe_core::graph::SharedWorld) -> Option<serde_json::Value> {
    let key: DurableKey = HOST.parse().unwrap();
    world.read(|w, _| {
        w.lookup_durable(&key)
            .and_then(|id| w.get_dyn(id, RHAI_RISK).cloned())
    })
}

/// EG6 review note 8: the Rhai example's saved row, end to end. The script
/// sets its component on a host in a real engine; the row is in
/// `graph_components` byte for byte and back on the entity after the
/// project is closed and reopened (with the script loaded again); reopened
/// once more without the script, the row is left untouched.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_rhai_example_row_is_saved_comes_back_and_is_left_alone_without_it() {
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let path = rig.db_path();
    handle
        .inner
        .plugins
        .host()
        .lock()
        .unwrap()
        .load(rhai_example())
        .unwrap();
    let mut draft = FindingDraft::titled("Reflected XSS");
    draft.assets = vec![Asset::host("192.0.2.10")];
    handle
        .inner
        .findings
        .clone()
        .unwrap()
        .create(draft, Vec::new())
        .await
        .unwrap();
    let want = json!({ "findings": 1, "level": "low" });
    let world = handle.inner.world.shared();
    until("the script's risk on the host", || {
        risk_on_host(&world).as_ref() == Some(&want)
    })
    .await;
    until("the overlay to be written", || {
        handle.inner.world.overlay_idle()
    })
    .await;
    let expected = (
        HOST.to_owned(),
        RHAI_RISK.to_owned(),
        r#"{"findings":1,"level":"low"}"#.to_owned(),
    );
    let deadline = tokio::time::Instant::now() + WAIT;
    let before = loop {
        let rows = saved_rows(&path).await;
        let ours: Vec<_> = rows
            .iter()
            .filter(|(_, c, _, _)| c.starts_with("plugin."))
            .collect();
        if let [(key, component, _, Some(value))] = ours.as_slice() {
            assert_eq!(
                (key.clone(), component.clone(), value.clone()),
                expected,
                "byte for byte"
            );
            break rows;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the row was never saved: {rows:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(
        handle.inner.plugins.registry().graph_stats(RHAI_ID).strikes,
        0
    );

    // Closed and reopened: the row comes back on the entity from the
    // project before the script runs again, and the script's own run over
    // it (a resync) writes nothing new.
    let rig = rig.restart().await;
    let handle = rig.engine.handle();
    let world = handle.inner.world.shared();
    until("the saved risk back on the host", || {
        risk_on_host(&world).as_ref() == Some(&want)
    })
    .await;
    assert_eq!(saved_rows(&path).await, before, "the row as it was saved");
    let registry = handle.inner.plugins.registry();
    handle
        .inner
        .plugins
        .host()
        .lock()
        .unwrap()
        .load(rhai_example())
        .unwrap();
    until("the script's first run after the reopen", || {
        registry.graph_stats(RHAI_ID).runs > 0
    })
    .await;
    until("the overlay to be idle", || {
        handle.inner.world.overlay_idle()
    })
    .await;
    assert_eq!(risk_on_host(&world), Some(want.clone()));
    assert_eq!(saved_rows(&path).await, before, "byte for byte");

    // Reopened without the script: loaded, shown, never rewritten.
    let rig = rig.restart().await;
    let handle = rig.engine.handle();
    assert_eq!(handle.inner.plugins.registry().graph_system_count(), 0);
    let world = handle.inner.world.shared();
    until("the saved risk back on the host", || {
        risk_on_host(&world).as_ref() == Some(&want)
    })
    .await;
    // Another finding on the host: without the script nobody counts it.
    let mut draft = FindingDraft::titled("Open redirect");
    draft.assets = vec![Asset::host("192.0.2.10")];
    handle
        .inner
        .findings
        .clone()
        .unwrap()
        .create(draft, Vec::new())
        .await
        .unwrap();
    let key: DurableKey = HOST.parse().unwrap();
    until("the second finding in the world", || {
        world.read(|w, _| {
            w.lookup_durable(&key)
                .is_some_and(|h| w.count_named("finding") == 2 && w.get_dyn(h, RHAI_RISK).is_some())
        })
    })
    .await;
    until("the overlay to be idle", || {
        handle.inner.world.overlay_idle()
    })
    .await;
    assert_eq!(risk_on_host(&world), Some(want));
    assert_eq!(saved_rows(&path).await, before, "untouched byte for byte");
    rig.shutdown(Duration::from_secs(3)).await;
}
