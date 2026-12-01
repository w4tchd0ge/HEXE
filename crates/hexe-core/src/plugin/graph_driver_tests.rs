//! The graph driver (EG6): registration through the host, the first resync,
//! queues and their overflow, runs that panic, run over budget or are
//! refused (strikes and the disable that follows), chain cuts, unload,
//! pivots from plugins and the Rhai bindings.

use std::num::NonZeroU16;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use super::*;
use crate::assets::Proto;
use crate::findings::FindingId;
use crate::graph::world::{Dir, EntityKey, HostKey, RelKind};
use crate::graph::{PivotAction, SharedWorld};
use crate::plugin::graph::{
    ChangeKind, GraphComponent, GraphCx, GraphInterest, GraphPivotProvider, GraphRelation,
    GraphSystem, PivotItem, MAX_PIVOT_ITEMS, STRIKES_TO_DISABLE,
};
use crate::plugin::rhai_bridge::{load_rhai, Budget};
use crate::plugin::{
    Plugin, PluginEffect, PluginError, PluginHost, PluginMeta, Registrar, Surface, SurfaceMeta,
    API_VERSION,
};

const HOST: &str = "host:ip:10.0.0.5";

type RunFn = dyn Fn(&GraphCx<'_>, &[PluginChange], &mut GraphOps) + Send + Sync;

/// A native system over a closure.
struct Sys {
    meta: SurfaceMeta,
    interest: GraphInterest,
    run: Box<RunFn>,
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

/// A plugin that declares `risk` and `linked` and registers one system.
struct Test {
    id: &'static str,
    interest: GraphInterest,
    run: Arc<RunFn>,
    pivots: bool,
}

impl Plugin for Test {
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
        let risk: GraphComponent<Value> = r.graph_component("risk", Some("Risk"))?;
        let _linked: GraphRelation = r.graph_relation("linked")?;
        let run = Arc::clone(&self.run);
        r.graph_system(Arc::new(Sys {
            meta: SurfaceMeta::current(format!("{}.sys", self.id), "sys"),
            interest: self.interest.clone(),
            run: Box::new(move |cx, ch, out| run(cx, ch, out)),
        }))?;
        if self.pivots {
            r.graph_pivot_provider(Arc::new(Pivots {
                meta: SurfaceMeta::current(format!("{}.pivots", self.id), "pivots"),
                risk: risk.name().as_str().to_owned(),
            }))?;
        }
        Ok(())
    }
}

struct Pivots {
    meta: SurfaceMeta,
    risk: String,
}

impl GraphPivotProvider for Pivots {
    fn meta(&self) -> &SurfaceMeta {
        &self.meta
    }
    fn requires(&self) -> Vec<String> {
        vec![self.risk.clone()]
    }
    fn pivots(&self, cx: &GraphCx<'_>, key: &str) -> Vec<PivotItem> {
        let level = cx.value(key, &self.risk).unwrap_or(Value::Null);
        // More than the cap, one with an empty label, one with a huge id.
        let mut rows: Vec<PivotItem> = (0..30)
            .map(|n| PivotItem::new(format!("item{n}"), format!("Risk {level} \u{1b}[31m#{n}")))
            .collect();
        rows.insert(0, PivotItem::new("x".repeat(100), "too long an id"));
        rows.insert(0, PivotItem::new("empty", "\u{7}"));
        rows
    }
    fn invoke(&self, item: &str, key: &str) -> Vec<PluginEffect> {
        vec![PluginEffect::Notice(format!("{item} on {key}"))]
    }
}

fn plugin(
    id: &'static str,
    interest: GraphInterest,
    run: impl Fn(&GraphCx<'_>, &[PluginChange], &mut GraphOps) + Send + Sync + 'static,
) -> Arc<dyn Plugin> {
    Arc::new(Test {
        id,
        interest,
        run: Arc::new(run),
        pivots: false,
    })
}

/// A world with a host, its port and a finding found on the host.
fn rig() -> (PluginHost, GraphDriver, Arc<SharedWorld>) {
    let registry = PluginRegistry::new();
    let host = PluginHost::new(registry.clone());
    let driver = GraphDriver::new(registry);
    let world = Arc::new(SharedWorld::new());
    let mut c = Commands::new();
    let h = c.host(HostKey::parse("10.0.0.5").unwrap());
    c.port(h, Proto::Tcp, NonZeroU16::new(443).unwrap());
    world.apply(c);
    (host, driver, world)
}

/// A batch: a finding found on the host (what the findings sync does).
fn finding_on_host(world: &SharedWorld, n: u8) -> crate::graph::world::ChangeLog {
    let mut c = Commands::new();
    let h = c.host(HostKey::parse("10.0.0.5").unwrap());
    let f = c.upsert(EntityKey::Finding(FindingId::from_bytes([n; 16])));
    c.relate(f, RelKind::FoundOn, h);
    world.apply(c)
}

/// Applies what `step` returned, as the world task would.
fn apply_all(driver: &GraphDriver, world: &SharedWorld, subs: Vec<Submission>) -> usize {
    let n = subs.len();
    for sub in subs {
        let plan = sub.plan(driver.registry().clone());
        let commands = world.read(|w, _| plan(w));
        world.apply(commands);
    }
    n
}

fn on_found_on() -> GraphInterest {
    GraphInterest::new().relation("found_on")
}

/// Sets `risk` on the host of each new `found_on`.
fn risk_system(cx: &GraphCx<'_>, changes: &[PluginChange], out: &mut GraphOps) {
    for c in changes {
        if c.kind == ChangeKind::RelationAdded {
            if let Some(to) = &c.other {
                let n = cx.neighbors(to, "found_on", Dir::In, 100).len();
                out.set_value(to, "plugin.example.risk", json!({ "findings": n }));
            }
        }
    }
}

#[test]
fn a_registered_system_starts_with_a_resync_then_sees_its_changes() {
    let (mut host, driver, world) = rig();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    host.load(plugin("example", on_found_on(), move |cx, ch, out| {
        log.lock().unwrap().extend(ch.iter().map(|c| c.kind));
        risk_system(cx, ch, out);
    }))
    .unwrap();
    let registry = driver.registry().clone();
    assert_eq!(registry.graph_system_count(), 1);
    assert_eq!(driver.sync_slots().len(), 1);
    assert!(driver.step(&world).is_empty(), "the resync wrote nothing");
    assert_eq!(*seen.lock().unwrap(), vec![ChangeKind::Resync]);

    // A change it did not ask for queues nothing.
    let mut c = Commands::new();
    c.host(HostKey::parse("10.0.0.9").unwrap());
    let quiet = world.apply(c);
    assert!(driver.offer(&quiet, world.resets(), None, false).is_empty());

    let log = finding_on_host(&world, 1);
    assert_eq!(driver.offer(&log, world.resets(), None, false).len(), 1);
    assert_eq!(apply_all(&driver, &world, driver.step(&world)), 1);
    world.read(|w, _| {
        let id = crate::plugin::graph::resolve(w, HOST).unwrap();
        assert_eq!(
            w.get_dyn(id, "plugin.example.risk"),
            Some(&json!({ "findings": 1 }))
        );
    });
    let stats = registry.graph_stats("example");
    assert_eq!((stats.runs, stats.applied, stats.strikes), (2, 1, 0));
    assert_eq!(
        registry
            .graph_component_title("plugin.example.risk")
            .as_deref(),
        Some("Risk")
    );

    // Unloading drops every graph registration.
    assert!(host.unload("example"));
    assert_eq!(registry.graph_system_count(), 0);
    assert!(registry.graph_declared("example").components.is_empty());
    assert!(driver.sync_slots().is_empty());
}

#[test]
fn a_full_queue_becomes_one_resync_and_a_rebuild_too() {
    let (mut host, driver, world) = rig();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    host.load(plugin("example", on_found_on(), move |_, ch, _| {
        log.lock().unwrap().push(ch.to_vec());
    }))
    .unwrap();
    driver.sync_slots();
    driver.step(&world);
    seen.lock().unwrap().clear();
    for n in 0..(super::QUEUE_LOGS as u8 + 5) {
        let log = finding_on_host(&world, n);
        driver.offer(&log, world.resets(), None, false);
    }
    driver.step(&world);
    let runs = std::mem::take(&mut *seen.lock().unwrap());
    assert_eq!(runs, vec![vec![PluginChange::resync()]]);

    // Logs made before a rebuild name nothing any more.
    let log = finding_on_host(&world, 200);
    driver.offer(&log, world.resets(), None, false);
    world.reset();
    driver.step(&world);
    assert_eq!(
        *seen.lock().unwrap(),
        vec![vec![PluginChange::resync()]],
        "stale ids are never spelled"
    );
}

#[test]
fn panics_slow_runs_and_refused_batches_are_strikes_and_three_disable() {
    let (mut host, driver, world) = rig();
    let registry = driver.registry().clone();
    // One panic per run.
    host.load(plugin("panics", on_found_on(), |_, _, _| panic!("boom")))
        .unwrap();
    driver.sync_slots();
    for n in 0..STRIKES_TO_DISABLE as u8 {
        assert!(!registry.is_disabled("panics"));
        driver.step(&world);
        let log = finding_on_host(&world, n);
        driver.offer(&log, world.resets(), None, false);
    }
    assert!(registry.is_disabled("panics"));
    assert_eq!(registry.graph_stats("panics").strikes, STRIKES_TO_DISABLE);
    let faults = registry.take_faults();
    assert_eq!(faults.len(), 1);
    assert_eq!(faults[0].surface, Surface::GraphSystem);
    assert!(faults[0].message.contains("boom"), "{}", faults[0].message);
    assert!(
        registry.graph_systems().is_empty(),
        "a disabled plugin's systems stop"
    );
    assert!(driver.step(&world).is_empty());
    // Re-enabling forgives the strikes.
    host.enable("panics").unwrap();
    assert_eq!(registry.graph_stats("panics").strikes, 0);
    host.unload("panics");

    // Over the native budget.
    host.load(plugin("slow", on_found_on(), |_, _, out| {
        std::thread::sleep(NATIVE_RUN_BUDGET + Duration::from_millis(30));
        out.set_value(HOST, "plugin.slow.risk", json!(1));
    }))
    .unwrap();
    driver.sync_slots();
    assert!(
        driver.step(&world).is_empty(),
        "an over-budget run's writes are dropped"
    );
    let stats = registry.graph_stats("slow");
    assert_eq!(stats.strikes, 1);
    assert!(stats.last_strike.unwrap().contains("over budget"));
    host.unload("slow");

    // Writing a built-in component.
    host.load(plugin("rogue", on_found_on(), |_, _, out| {
        out.set_value(HOST, "tags", json!({ "tags": ["owned"] }));
        out.set_value(HOST, "plugin.rogue.risk", json!(1));
    }))
    .unwrap();
    driver.sync_slots();
    let subs = driver.step(&world);
    assert_eq!(apply_all(&driver, &world, subs), 1);
    let stats = registry.graph_stats("rogue");
    assert_eq!((stats.strikes, stats.refused, stats.applied), (1, 1, 1));
    world.read(|w, _| {
        let id = crate::plugin::graph::resolve(w, HOST).unwrap();
        assert!(!w.has_named(id, "tags"), "a built-in is never touched");
        assert!(
            w.has_named(id, "plugin.rogue.risk"),
            "the rest of the batch lands"
        );
    });
}

#[test]
fn a_plugin_that_keeps_answering_itself_is_cut_and_struck() {
    let (mut host, driver, world) = rig();
    let registry = driver.registry().clone();
    let counter = Arc::new(AtomicUsize::new(0));
    let n = Arc::clone(&counter);
    // Reacts to its own component by changing it again: never at rest.
    host.load(plugin(
        "loop",
        GraphInterest::new().component("plugin.loop.risk"),
        move |_, _, out| {
            let v = n.fetch_add(1, Ordering::Relaxed);
            out.set_value(HOST, "plugin.loop.risk", json!(v));
        },
    ))
    .unwrap();
    driver.sync_slots();
    let mut chains = 0;
    while !registry.is_disabled("loop") && chains < 10 {
        chains += 1;
        // One chain: keep applying until the driver stops it.
        let mut origin: Option<GraphOrigin> = None;
        for _ in 0..(MAX_PLUGIN_DEPTH + 2) {
            let subs = driver.step(&world);
            let Some(sub) = subs.into_iter().next() else {
                break;
            };
            let o = sub.origin();
            let plan = sub.plan(registry.clone());
            let commands = world.read(|w, _| plan(w));
            let log = world.apply(commands);
            driver.offer(&log, world.resets(), Some(&o), false);
            origin = Some(o);
        }
        assert!(origin.is_some());
        // The next chain starts from outside.
        let mut c = Commands::new();
        let h = c.host(HostKey::parse("10.0.0.5").unwrap());
        c.set_dyn(
            h,
            crate::graph::world::CompName::new("plugin.loop.risk").unwrap(),
            json!("outside"),
        );
        let log = world.apply(c);
        driver.offer(&log, world.resets(), None, false);
    }
    let stats = registry.graph_stats("loop");
    assert!(registry.is_disabled("loop"), "{stats:?}");
    assert_eq!(
        stats.cuts,
        u64::from(super::super::graph::CUTS_PER_STRIKE * STRIKES_TO_DISABLE)
    );
    // A scheduler cut after a plugin's batch counts too; a batch that comes
    // to rest resets the run of cuts.
    registry.graph_cut("other", true);
    registry.graph_cut("other", false);
    registry.graph_cut("other", true);
    assert_eq!(registry.graph_stats("other").cuts_in_a_row, 1);
}

#[test]
fn pivots_from_plugins_are_data_capped_cleaned_and_routed_back() {
    let (mut host, driver, world) = rig();
    let registry = driver.registry().clone();
    host.load(Arc::new(Test {
        id: "example",
        interest: on_found_on(),
        run: Arc::new(risk_system),
        pivots: true,
    }))
    .unwrap();
    let id = world.read(|w, _| crate::plugin::graph::resolve(w, HOST).unwrap());
    assert!(
        world.read(|w, _| registry.graph_pivots(w, id)).is_empty(),
        "only entities with the required component are asked"
    );
    driver.sync_slots();
    driver.step(&world);
    let log = finding_on_host(&world, 1);
    driver.offer(&log, world.resets(), None, false);
    apply_all(&driver, &world, driver.step(&world));
    let rows = world.read(|w, _| registry.graph_pivots(w, id));
    assert_eq!(rows.len(), MAX_PIVOT_ITEMS - 2, "capped, bad rows dropped");
    let first = &rows[0];
    assert!(
        !first.label.contains('\u{1b}'),
        "control characters are stripped"
    );
    let PivotAction::Plugin {
        plugin,
        item,
        entity_key,
    } = &first.action
    else {
        panic!("{:?}", first.action);
    };
    assert_eq!((plugin.as_str(), entity_key.as_str()), ("example", HOST));
    let effects = registry.invoke_graph_pivot(plugin, item, entity_key);
    assert_eq!(
        effects,
        vec![PluginEffect::Notice(format!("{item} on {HOST}"))]
    );
    // The adapter answers through the world's own pivot registry.
    let mut pivots = crate::graph::world::PivotRegistry::new();
    pivots.register(Arc::new(registry.graph_pivot_adapter()));
    let (via, failures) = world.read(|w, _| pivots.pivots(w, id));
    assert_eq!(via.len(), rows.len());
    assert!(failures.is_empty());
}

/// The script used by the Rhai tests (the docs carry a fuller one).
const SCRIPT: &str = r#"
fn graph() {
    #{
        components: #{ risk: "Risk" },
        relations: ["linked"],
        subscribe: #{ relations: ["found_on"] },
        pivots: ["risk"],
    }
}

fn on_graph_change(changes) {
    for c in changes {
        if c.kind == "relation_added" && c.relation == "found_on" {
            let n = graph_neighbors(c.to, "found_on", "in", 100).len();
            graph_set(c.to, "risk", #{ findings: n, level: if n > 1 { "high" } else { "low" } });
            graph_relate(c.key, "linked", c.to);
        }
        if c.kind == "resync" {
            for h in graph_keys("host", 10) { graph_get(h, "risk"); }
        }
    }
}

fn graph_pivots(entity) {
    [#{ id: "explain", label: `Risk: ${entity.values.risk.level}` }]
}

fn graph_invoke(item, key) {
    [#{ effect: "notice", text: `${item} ${key}` }]
}
"#;

fn rhai(id: &str, source: &str, budget: Budget) -> Arc<dyn Plugin> {
    load_rhai(
        PluginMeta {
            id: id.to_owned(),
            name: id.to_owned(),
            version: "1".to_owned(),
            api_version: API_VERSION,
            description: String::new(),
        },
        source,
        budget,
    )
    .unwrap()
}

#[test]
fn a_rhai_script_declares_reacts_writes_and_offers_pivots() {
    let (mut host, driver, world) = rig();
    let registry = driver.registry().clone();
    host.load(rhai("script.risk", SCRIPT, Budget::default()))
        .unwrap();
    let surfaces = host.loaded()[0].surfaces().to_vec();
    assert_eq!(
        surfaces,
        vec![
            Surface::GraphComponent,
            Surface::GraphRelation,
            Surface::GraphSystem,
            Surface::GraphPivot
        ]
    );
    driver.sync_slots();
    assert!(driver.step(&world).is_empty());
    for n in 1..=2 {
        let log = finding_on_host(&world, n);
        driver.offer(&log, world.resets(), None, false);
        apply_all(&driver, &world, driver.step(&world));
    }
    assert_eq!(registry.graph_stats("script.risk").strikes, 0);
    let id = world.read(|w, _| {
        let id = crate::plugin::graph::resolve(w, HOST).unwrap();
        assert_eq!(
            w.get_dyn(id, "plugin.script.risk.risk"),
            Some(&json!({ "findings": 2, "level": "high" }))
        );
        let linked = crate::plugin::graph::parse_relation("plugin.script.risk.linked").unwrap();
        assert_eq!(w.neighbors(id, &linked, Dir::In).len(), 2);
        id
    });
    let rows = world.read(|w, _| registry.graph_pivots(w, id));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].label, "Risk: high");
    assert_eq!(
        registry.invoke_graph_pivot("script.risk", "explain", HOST),
        vec![PluginEffect::Notice(format!("explain {HOST}"))]
    );
}

#[test]
fn a_runaway_or_rogue_script_costs_strikes_never_a_crash() {
    let (mut host, driver, world) = rig();
    let registry = driver.registry().clone();
    let budget = Budget {
        max_operations: 50_000,
        max_time: Duration::from_millis(100),
        ..Budget::default()
    };
    host.load(rhai(
        "script.spin",
        "fn graph() { #{ subscribe: #{ relations: [\"found_on\"] } } }\n\
         fn on_graph_change(c) { loop { } }",
        budget,
    ))
    .unwrap();
    // Writes to a built-in name and to another plugin's.
    host.load(rhai(
        "script.rogue",
        "fn graph() { #{ components: [\"risk\"], subscribe: #{ relations: [\"found_on\"] } } }\n\
         fn on_graph_change(c) { graph_set(\"host:ip:10.0.0.5\", \"plugin.other.x\", 1); \
         graph_set(\"host:ip:10.0.0.5\", \"risk\", || 1); }",
        budget,
    ))
    .unwrap();
    driver.sync_slots();
    for n in 0..STRIKES_TO_DISABLE as u8 {
        apply_all(&driver, &world, driver.step(&world));
        let log = finding_on_host(&world, n);
        driver.offer(&log, world.resets(), None, false);
    }
    assert!(registry.is_disabled("script.spin"));
    assert!(registry.is_disabled("script.rogue"));
    let faults = registry.take_faults();
    assert_eq!(faults.len(), 2);
    assert!(faults.iter().all(|f| f.surface == Surface::GraphSystem));
    world.read(|w, _| {
        let id = crate::plugin::graph::resolve(w, HOST).unwrap();
        assert!(w
            .component_names(id)
            .iter()
            .all(|n| !n.as_str().starts_with("plugin.")));
    });
}

#[test]
fn a_script_with_only_graph_functions_loads_and_a_bad_declaration_fails() {
    let (mut host, _driver, _world) = rig();
    host.load(rhai(
        "script.decl",
        "fn graph() { #{ components: [\"a\"] } }",
        Budget::default(),
    ))
    .unwrap();
    let bad = rhai(
        "script.bad",
        "fn graph() { #{ components: [\"Not Ok\"] } }",
        Budget::default(),
    );
    assert!(host.load(bad).is_err());
    let throws = rhai(
        "script.throws",
        "fn graph() { throw \"no\"; }",
        Budget::default(),
    );
    assert!(host.load(throws).is_err());
}
