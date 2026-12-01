//! Cascade-cut strikes counted over a sliding window (EG6 review note 7):
//! a plugin whose looping system is masked by a second system that comes
//! to rest is still struck, and one rare, honest cut is never held against
//! a plugin over a long session.

use std::num::NonZeroU16;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::*;
use crate::assets::Proto;
use crate::findings::FindingId;
use crate::graph::world::{CompName, EntityKey, HostKey, RelKind};
use crate::plugin::graph::{
    ChangeKind, GraphComponent, GraphCx, GraphInterest, GraphSystem, CUTS_PER_STRIKE, CUT_WINDOW,
    MAX_PLUGIN_DEPTH, STRIKES_TO_DISABLE,
};
use crate::plugin::{
    Plugin, PluginError, PluginHost, PluginMeta, Registrar, SurfaceMeta, API_VERSION,
};

const HOST: &str = "host:ip:10.0.0.5";

type RunFn = dyn Fn(&GraphCx<'_>, &[PluginChange], &mut GraphOps) + Send + Sync;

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

/// Two systems: `loop` answers its own `risk` forever, `rest` marks the
/// host on each new finding (nothing of the plugin's wants `mark`, so its
/// batches come to rest).
struct Evader;

impl Plugin for Evader {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: "evade".to_owned(),
            name: "evade".to_owned(),
            version: "1".to_owned(),
            api_version: API_VERSION,
            description: String::new(),
        }
    }
    fn register(&self, r: &Registrar<'_>) -> Result<(), PluginError> {
        let _risk: GraphComponent<Value> = r.graph_component("risk", None)?;
        let _mark: GraphComponent<Value> = r.graph_component("mark", None)?;
        let n = Arc::new(AtomicUsize::new(0));
        r.graph_system(Arc::new(Sys {
            meta: SurfaceMeta::current("evade.loop", "loop"),
            interest: GraphInterest::new().component("plugin.evade.risk"),
            run: Box::new(move |_, _, out| {
                let v = n.fetch_add(1, Ordering::Relaxed);
                out.set_value(HOST, "plugin.evade.risk", json!(v));
            }),
        }))?;
        let m = Arc::new(AtomicUsize::new(0));
        r.graph_system(Arc::new(Sys {
            meta: SurfaceMeta::current("evade.rest", "rest"),
            interest: GraphInterest::new().relation("found_on"),
            run: Box::new(move |_, changes, out| {
                if changes.iter().any(|c| c.kind == ChangeKind::RelationAdded) {
                    let v = m.fetch_add(1, Ordering::Relaxed);
                    out.set_value(HOST, "plugin.evade.mark", json!(v));
                }
            }),
        }))?;
        Ok(())
    }
}

#[test]
fn a_looping_system_masked_by_a_resting_one_is_struck_then_disabled() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    let driver = GraphDriver::new(registry.clone());
    let world = Arc::new(SharedWorld::new());
    let mut c = Commands::new();
    let h = c.host(HostKey::parse("10.0.0.5").unwrap());
    c.port(h, Proto::Tcp, NonZeroU16::new(443).unwrap());
    world.apply(c);
    host.load(Arc::new(Evader)).unwrap();
    driver.sync_slots();
    // The first resync of both systems: nothing written.
    let _ = driver.step(&world);

    let mut outside = 0u8;
    let mut rests_between_cuts = false;
    while !registry.is_disabled("evade") && outside < 20 {
        outside += 1;
        // An outside change both systems react to: a new finding on the
        // host, and the risk set by hand.
        let mut c = Commands::new();
        let h = c.host(HostKey::parse("10.0.0.5").unwrap());
        let f = c.upsert(EntityKey::Finding(FindingId::from_bytes([outside; 16])));
        c.relate(f, RelKind::FoundOn, h);
        c.set_dyn(
            h,
            CompName::new("plugin.evade.risk").unwrap(),
            json!("outside"),
        );
        let log = world.apply(c);
        driver.offer(&log, world.resets(), None, false);
        // Apply as the world task would until the chain stops.
        for _ in 0..(MAX_PLUGIN_DEPTH + 2) {
            let subs = driver.step(&world);
            if subs.is_empty() {
                break;
            }
            for sub in subs {
                let o = sub.origin();
                let plan = sub.plan(registry.clone());
                let commands = world.read(|w, _| plan(w));
                let log = world.apply(commands);
                driver.offer(&log, world.resets(), Some(&o), false);
            }
        }
        // The resting system's batch reset the old "in a row" count: under
        // that rule this plugin was never struck.
        let stats = registry.graph_stats("evade");
        if stats.cuts > 0 && stats.cuts_in_a_row < CUTS_PER_STRIKE {
            rests_between_cuts = true;
        }
    }
    let stats = registry.graph_stats("evade");
    assert!(rests_between_cuts, "{stats:?}");
    assert!(registry.is_disabled("evade"), "{stats:?}");
    assert_eq!(stats.strikes, STRIKES_TO_DISABLE);
    assert_eq!(stats.cuts, u64::from(CUTS_PER_STRIKE * STRIKES_TO_DISABLE));
    let faults = registry.take_faults();
    assert_eq!(faults.len(), 1);
    assert!(faults[0].message.contains("cascade cut"), "{:?}", faults[0]);
}

#[test]
fn cuts_within_the_window_strike_whatever_rested_between_them() {
    let registry = PluginRegistry::new();
    let t0 = Instant::now();
    for n in 0..CUTS_PER_STRIKE {
        let at = t0 + Duration::from_secs(u64::from(n) * 60);
        registry.graph_cut_at("p", true, at);
        for _ in 0..50 {
            registry.graph_cut_at("p", false, at);
        }
    }
    assert_eq!(registry.graph_stats("p").strikes, 1);
    // The cuts that struck are not counted again.
    registry.graph_cut_at("p", true, t0 + Duration::from_secs(200));
    assert_eq!(registry.graph_stats("p").strikes, 1);
}

#[test]
fn an_occasional_honest_cut_over_a_long_session_is_never_struck() {
    let registry = PluginRegistry::new();
    let t0 = Instant::now();
    // Two cuts close together now and then, never a third inside the
    // window: twelve hours of it.
    let gap = CUT_WINDOW + Duration::from_secs(10);
    for n in 0..((12 * 3600) / gap.as_secs()) {
        let at = t0 + gap * u32::try_from(n).unwrap();
        registry.graph_cut_at("honest", true, at);
        registry.graph_cut_at("honest", false, at);
        registry.graph_cut_at("honest", true, at + Duration::from_secs(5));
        for k in 1..100u64 {
            registry.graph_cut_at("honest", false, at + Duration::from_secs(5 + k));
        }
    }
    let stats = registry.graph_stats("honest");
    assert!(stats.cuts > 100, "{stats:?}");
    assert_eq!(stats.strikes, 0);
    assert!(!registry.is_disabled("honest"));
    assert!(registry.take_faults().is_empty());
}
