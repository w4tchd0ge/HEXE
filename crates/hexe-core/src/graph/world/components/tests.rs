//! The registry of the built-in components, and the claim of design
//! section 11: a component with its system and its pivot provider is one
//! module and one `register` call.

use super::*;
use crate::graph::world::systems::Scheduler;
use crate::graph::world::{Commands, HostKey, PivotRegistry, World};

/// A component defined entirely here: its struct, merge rule, a
/// change-driven system, an ingest system, a pivot provider and the
/// `register` function, exactly the shape of a `components/<name>.rs`.
mod throwaway {
    use crate::graph::world::systems::{Ingest, Registry};
    use crate::graph::world::{
        ChangeLog, Commands, CompName, Component, EntityId, PivotCx, PivotProvider, World,
    };
    use crate::graph::{Pivot, PivotAction, PivotGroup};

    use super::super::host::Host;

    /// How many times a host was greeted. `merge` adds.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(super) struct Greeted(pub u32);

    impl Component for Greeted {
        const NAME: &'static str = "test_greeted";

        fn merge(&mut self, newer: Self) {
            self.0 += newer.0;
        }
    }

    /// Greets every host whose `Host` was set.
    fn greet(world: &World, changes: &ChangeLog, cmds: &mut Commands) {
        for id in changes.set_of::<Host>() {
            if world.has::<Host>(id) {
                cmds.set(id, Greeted(1));
            }
        }
    }

    /// Greets the port of every exchange to port 8080.
    fn from_traffic(msg: &Ingest<'_>, cmds: &mut Commands) {
        if msg.port == 8080 {
            if let Some(port) = msg.port_entity(cmds) {
                cmds.set(port, Greeted(100));
            }
        }
    }

    struct GreetedPivots([CompName; 1]);

    impl PivotProvider for GreetedPivots {
        fn id(&self) -> &str {
            "test.greeted"
        }

        fn requires(&self) -> &[CompName] {
            &self.0
        }

        fn pivots(&self, cx: &PivotCx<'_>, id: EntityId) -> Vec<Pivot> {
            let times = cx.world.get::<Greeted>(id).map_or(0, |g| g.0);
            vec![Pivot::new(
                PivotGroup::Related,
                format!("greeted {times}"),
                PivotAction::OpenInTransmuter(String::new()),
            )]
        }
    }

    pub(super) fn register(r: &mut Registry) {
        r.component::<Greeted>().titled("Greeted");
        r.system(greet).after_set::<Host>();
        r.ingest_system(from_traffic);
        r.pivot_provider(GreetedPivots([CompName::of::<Greeted>()]));
    }
}

#[test]
fn a_new_component_with_system_and_pivots_is_one_module_and_one_register_call() {
    // The built-ins, then the one line a new module costs.
    let mut r = registry();
    let before = (
        r.components().len(),
        r.system_names().len(),
        r.pivots().len(),
    );
    throwaway::register(&mut r);
    assert_eq!(
        (
            r.components().len(),
            r.system_names().len(),
            r.pivots().len()
        ),
        (before.0 + 1, before.1 + 1, before.2 + 1)
    );
    assert!(r.errors().is_empty(), "{:?}", r.errors());
    let info = r.component_info("test_greeted").unwrap();
    assert_eq!(info.title(), Some("Greeted"));
    assert!(!info.is_persistent());
    assert!(r
        .system_names()
        .last()
        .is_some_and(|name| name.ends_with("throwaway::greet")));

    // It runs: the change-driven system through the scheduler...
    let mut scheduler = Scheduler::new(r);
    let mut world = World::new();
    let mut c = Commands::new();
    let h = c.host(HostKey::parse("a.example").unwrap());
    c.set(h, Host::default());
    let log = world.apply(c);
    let host = log.entity(h).unwrap();
    assert!(world.get::<throwaway::Greeted>(host).is_none());
    let settled = scheduler.run(&mut world, log);
    assert_eq!(
        world.get::<throwaway::Greeted>(host),
        Some(&throwaway::Greeted(1))
    );
    assert!(settled.report.failures.is_empty());

    // ...the ingest system on an exchange...
    let commands = scheduler.ingest(&crate::graph::world::systems::Ingest {
        host: "a.example",
        port: 8080,
        source: "proxy",
        at_ms: 1,
        request: b"GET /x HTTP/1.1\r\n\r\n",
        response_head: b"",
    });
    // (The traffic ingest names the host, so `Host` is set again and the
    // change-driven system greets it a second time: a cascade.)
    scheduler.apply(&mut world, commands);
    let greeted: Vec<u32> = world
        .iter::<throwaway::Greeted>()
        .map(|(_, g)| g.0)
        .collect();
    assert_eq!(greeted, [2, 100]);

    // ...the pivot provider through the registry's providers, and the
    // generic formatter and title a card would use.
    let pivots: &PivotRegistry = scheduler.registry().pivots();
    let rows = world.pivots(pivots, host);
    assert!(rows.iter().any(|p| p.label == "greeted 2"), "{rows:?}");
    let info = scheduler.registry().component_info("test_greeted").unwrap();
    assert_eq!(info.show(&world, host).as_deref(), Some("Greeted(2)"));
    // A host is still called a host: `Host` was registered first.
    assert_eq!(scheduler.registry().title_of(&world, host), Some("Host"));
}

#[test]
fn the_builtin_registry_is_whole() {
    let r = registry();
    assert!(r.errors().is_empty(), "{:?}", r.errors());
    let names: Vec<&str> = r.components().iter().map(|c| c.name()).collect();
    assert_eq!(
        names,
        [
            "host",
            "port",
            "endpoint",
            "param",
            "credential",
            "finding",
            "finding_targets",
            "os",
            "service",
            "discovered",
            "seen",
            "provenance",
            "in_scope",
            "excluded",
            "tags",
            "note",
            "truncated",
            "asset_host",
            "asset_service",
            "canary_hit",
            "tech",
            "browser_cookie",
            "client_storage",
            "reach",
        ]
    );
    // No two components share a name, and a world takes them all.
    let unique: std::collections::BTreeSet<&str> = names.iter().copied().collect();
    assert_eq!(unique.len(), names.len());
    // Only the user's data is saved, and who a replay reached an endpoint as.
    let saved: Vec<&str> = r
        .components()
        .iter()
        .filter(|c| c.is_persistent())
        .map(|c| c.name())
        .collect();
    assert_eq!(saved, ["tags", "note", "reach"]);
    for name in &names {
        assert_eq!(r.persist().get(name).is_some(), saved.contains(name));
    }
    assert!(!r.persist().persists("tech") && !r.persist().persists("canary_hit"));
    // The same table the overlay reads rows with.
    let builtin = crate::graph::world::PersistRegistry::builtin();
    assert!(builtin.persists("tags") && builtin.persists("note"));
    assert!(builtin.persists("reach"));
    assert!(builtin.persists("plugin.acme.rating") && !builtin.persists("tech"));
    // The mirror components and a finding's targets never name an entity.
    for name in ["asset_host", "asset_service", "finding_targets"] {
        assert_eq!(r.component_info(name).unwrap().title(), None);
    }
    assert_eq!(
        r.component_info("tech").unwrap().title(),
        Some("Technology")
    );
    // Systems run in the modules' list order.
    let systems = r.system_names();
    let at = |needle: &str| {
        systems
            .iter()
            .position(|name| name.contains(needle))
            .unwrap_or_else(|| panic!("no system {needle} in {systems:?}"))
    };
    assert!(at("finding::link") < at("scope.mark"));
    assert!(at("scope.mark") < at("canary_hit::reflect"));
    assert!(at("canary_hit::reflect") < at("tech::from_service"));
    assert_eq!(systems.len(), 4);
    // EG5: the six built-in kinds register their providers, then Tech.
    assert_eq!(r.pivots().len(), 7);
}
