//! The example entity-graph plugin, outside `hexe-core` (EG6 acceptance:
//! "adds a component, a system and a pivot without changes to hexe-core").
//!
//! Both versions, the native one in `graph_plugin/example.rs` and the Rhai
//! one in `docs/examples/plugins/graph-risk.rhai`, are loaded through the
//! public plugin boundary into a world built the way the engine builds it:
//! a finding is created in a findings store, turned into the world's
//! commands by the findings sync's own function, applied and settled by
//! the built-in scheduler; the plugin's system then runs off that settled
//! log, its commands are validated and applied, and its pivot is offered.
//! (Both are also run through the real engine, with the saved row checked
//! across a reopen, by the engine's own tests.)

#![allow(clippy::expect_used, clippy::unwrap_used)] // test code: fail loudly

#[path = "graph_plugin/example.rs"]
mod example;

use std::sync::Arc;
use std::time::Duration;

use hexe_core::findings::{Asset, FindingDraft, FindingsStore, StoreOptions};
use hexe_core::graph::feed;
use hexe_core::graph::world::systems::Scheduler;
use hexe_core::graph::world::{ChangeLog, DurableKey, EntityId, World};
use hexe_core::graph::{PivotAction, SharedWorld};
use hexe_core::plugin::rhai_bridge::{load_rhai, Budget};
use hexe_core::plugin::{
    GraphDriver, Plugin, PluginEffect, PluginHost, PluginMeta, PluginRegistry, API_VERSION,
};
use serde_json::json;

const HOST: &str = "host:ip:192.0.2.10";

/// A world, its scheduler and a plugin host whose graph systems a driver
/// runs, as the engine wires them.
struct Rig {
    world: Arc<SharedWorld>,
    scheduler: Scheduler,
    host: PluginHost,
    driver: GraphDriver,
    findings: FindingsStore,
}

impl Rig {
    async fn new() -> Self {
        let registry = PluginRegistry::new();
        let mut scheduler = Scheduler::builtin();
        scheduler.pivot_provider(registry.graph_pivot_adapter());
        Self {
            world: Arc::new(SharedWorld::new()),
            scheduler,
            host: PluginHost::new(registry.clone()),
            driver: GraphDriver::new(registry),
            findings: FindingsStore::open_in_memory(StoreOptions::default())
                .await
                .unwrap(),
        }
    }

    fn registry(&self) -> &PluginRegistry {
        self.driver.registry()
    }

    /// Settles `log` with the built-in systems and hands the result to the
    /// plugins, as the world task does.
    fn settle(&mut self, log: ChangeLog) {
        let scheduler = &mut self.scheduler;
        let settled = self.world.with_world(|w| scheduler.run(w, log));
        self.driver
            .offer(&settled.log, self.world.resets(), None, false);
    }

    /// Runs the plugins' systems until they have nothing more to do,
    /// applying their validated commands as the world task would.
    fn run_plugins(&mut self) {
        self.driver.sync_slots();
        for _ in 0..8 {
            let subs = self.driver.step(&self.world);
            if subs.is_empty() {
                return;
            }
            for sub in subs {
                let origin = sub.origin();
                let plan = sub.plan(self.registry().clone());
                let commands = self.world.read(|w, _| plan(w));
                let log = self.world.apply(commands);
                let scheduler = &mut self.scheduler;
                let settled = self.world.with_world(|w| scheduler.run(w, log));
                self.driver
                    .offer(&settled.log, self.world.resets(), Some(&origin), false);
            }
        }
    }

    /// Creates a finding on `host` (port `port`) and folds it into the
    /// world through the findings sync's own commands.
    async fn finding_on(&mut self, title: &str, host: &str, port: Option<u16>) {
        let mut draft = FindingDraft::titled(title);
        let mut asset = Asset::host(host);
        asset.port = port;
        draft.assets = vec![asset];
        let finding = self.findings.create(draft, Vec::new()).await.unwrap();
        let place = self.findings.place(finding.id).await.unwrap();
        let commands = self
            .world
            .read(|w, _| feed::finding(w, &finding, place.as_ref(), &[]));
        let log = self.world.apply(commands);
        self.settle(log);
    }

    fn entity(&self, key: &str) -> Option<EntityId> {
        self.world
            .read(|w: &World, _| w.lookup_durable(&key.parse::<DurableKey>().unwrap()))
    }
}

async fn check(mut rig: Rig, component: &str, plugin: &str) {
    // Loaded before anything exists: the first run is a resync.
    rig.run_plugins();
    rig.finding_on("Reflected XSS", "192.0.2.10", None).await;
    rig.run_plugins();
    let host = rig.entity(HOST).expect("the host");
    rig.world.read(|w, _| {
        assert_eq!(
            w.get_dyn(host, component),
            Some(&json!({ "findings": 1, "level": "low" }))
        );
    });

    // A second finding, on one of the host's ports.
    rig.finding_on("Open redirect", "192.0.2.10", Some(443))
        .await;
    rig.run_plugins();
    rig.world.read(|w, _| {
        assert_eq!(
            w.get_dyn(host, component),
            Some(&json!({ "findings": 2, "level": "medium" }))
        );
    });
    let stats = rig.registry().graph_stats(plugin);
    assert_eq!(stats.strikes, 0, "{stats:?}");

    // The pivot is offered on the host, as data, and routed back.
    let rows = rig
        .world
        .read(|w, _| rig.scheduler.registry().pivots().pivots(w, host).0);
    let row = rows
        .iter()
        .find(|p| matches!(&p.action, PivotAction::Plugin { plugin: p, .. } if p == plugin))
        .expect("the plugin's pivot");
    assert_eq!(row.label, "Explain risk (medium, 2 findings)");
    let PivotAction::Plugin {
        plugin: id,
        item,
        entity_key,
    } = &row.action
    else {
        unreachable!();
    };
    assert_eq!(entity_key, HOST);
    assert_eq!(
        rig.registry().invoke_graph_pivot(id, item, entity_key),
        vec![PluginEffect::Notice(format!(
            "Risk of {HOST}: counted from its findings"
        ))]
    );
    // An entity without the component is offered nothing by it.
    let port = rig.entity("port:ip:192.0.2.10/tcp/443").unwrap();
    let rows = rig
        .world
        .read(|w, _| rig.scheduler.registry().pivots().pivots(w, port).0);
    assert!(rows
        .iter()
        .all(|p| !matches!(&p.action, PivotAction::Plugin { .. })));
}

#[tokio::test]
async fn the_native_example_adds_a_component_a_system_and_a_pivot() {
    let mut rig = Rig::new().await;
    rig.host.load(Arc::new(example::RiskPlugin)).unwrap();
    assert_eq!(
        rig.registry()
            .graph_component_title(example::RISK)
            .as_deref(),
        Some("Risk")
    );
    check(rig, example::RISK, example::ID).await;
}

#[tokio::test]
async fn the_rhai_example_does_the_same() {
    let source = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/examples/plugins/graph-risk.rhai"
    ))
    .unwrap();
    let plugin: Arc<dyn Plugin> = load_rhai(
        PluginMeta {
            id: "script.graph-risk".to_owned(),
            name: "graph-risk".to_owned(),
            version: "—".to_owned(),
            api_version: API_VERSION,
            description: String::new(),
        },
        &source,
        // Time to spare: a busy machine must not stop a call here.
        Budget {
            max_time: Duration::from_secs(20),
            ..Budget::default()
        },
    )
    .unwrap();
    let mut rig = Rig::new().await;
    rig.host.load(plugin).unwrap();
    check(rig, "plugin.script.graph-risk.risk", "script.graph-risk").await;
}
