//! Queries, traversal and pivot providers.

use std::sync::Arc;

use serde_json::json;

use super::super::components::{Endpoint, InScope, Seen, Tags};
use super::*;
use crate::graph::{Pivot, PivotAction, PivotGroup};

#[test]
fn query_intersection() {
    let mut w = World::new();
    let finding = up(
        &mut w,
        EntityKey::Finding(crate::findings::FindingId::from_bytes([1; 16])),
    );
    let (host, port, _) = site(&mut w, "q.test", 443, "/seed");
    let mut c = Commands::new();
    let mut endpoints = Vec::new();
    for i in 0..30u32 {
        let path = p(&format!("/e{i}"));
        let e = c.endpoint(port, m("GET"), path.clone());
        c.set(
            e,
            Endpoint {
                method: m("GET"),
                path,
            },
        );
        if i % 2 == 0 {
            c.set(e, InScope);
        }
        if i % 3 == 0 {
            c.relate(finding, RelKind::FoundOn, e);
        }
        if i % 5 == 0 {
            c.set(e, Seen::once(i64::from(i)));
        }
        endpoints.push(e);
    }
    c.set(host, InScope);
    c.set(host, Seen::once(0));
    let log = w.apply(c);
    let endpoints: Vec<EntityId> = endpoints.iter().map(|h| log.entity(*h).unwrap()).collect();
    let pick = |f: fn(usize) -> bool| -> Vec<EntityId> {
        endpoints
            .iter()
            .enumerate()
            .filter(|(i, _)| f(*i))
            .map(|(_, e)| *e)
            .collect()
    };
    let sorted = |mut v: Vec<EntityId>| {
        v.sort();
        v
    };

    // One type.
    assert_eq!(w.query::<(Endpoint,)>().count(), 30);
    assert_eq!(w.iter::<Endpoint>().count(), 30);
    // Two types: the host has InScope but no Endpoint, so it is not a hit.
    let hits: Vec<EntityId> = w.query::<(Endpoint, InScope)>().map(|e| e.id).collect();
    assert_eq!(sorted(hits), sorted(pick(|i| i % 2 == 0)));
    // The order of the type list does not change the answer.
    let flipped: Vec<EntityId> = w.query::<(InScope, Endpoint)>().map(|e| e.id).collect();
    assert_eq!(sorted(flipped), sorted(pick(|i| i % 2 == 0)));
    // "All in-scope endpoints with a finding" (design 5.11).
    let with_finding: Vec<EntityId> = w
        .query::<(Endpoint, InScope)>()
        .filter(|e| w.has_incoming(e.id, &RelKind::FoundOn))
        .map(|e| e.id)
        .collect();
    assert_eq!(sorted(with_finding), sorted(pick(|i| i % 6 == 0)));
    // Three types, with the data.
    let three: Vec<(EntityId, i64)> = w
        .query::<(Endpoint, InScope, Seen)>()
        .map(|e| {
            let (endpoint, _, seen) = e.data;
            assert!(endpoint.path.as_str().starts_with("/e"));
            (e.id, seen.first)
        })
        .collect();
    assert_eq!(three.len(), 3);
    assert_eq!(
        sorted(three.iter().map(|(id, _)| *id).collect()),
        sorted(pick(|i| i % 10 == 0))
    );
    assert!(three.iter().all(|(_, first)| first % 10 == 0));
    // A type nobody set: empty, not a panic.
    assert_eq!(w.query::<(Endpoint, Tags)>().count(), 0);
    assert_eq!(w.query::<(Tags,)>().count(), 0);
    assert_eq!(w.iter::<Tags>().count(), 0);

    // Removed components and despawned entities drop out.
    let first = endpoints[0];
    run(&mut w, |c| {
        c.remove::<InScope>(endpoints[2]);
        c.despawn(first);
    });
    let hits: Vec<EntityId> = w.query::<(Endpoint, InScope)>().map(|e| e.id).collect();
    assert_eq!(hits.len(), 13);
    assert!(!hits.contains(&first) && !hits.contains(&endpoints[2]));
    assert_eq!(w.count_named("endpoint"), 29);
    assert_eq!(
        w.component_names(endpoints[10])
            .iter()
            .map(CompName::as_str)
            .collect::<Vec<_>>(),
        vec!["endpoint", "in_scope", "seen"]
    );
    check_invariants(&w);
}

#[test]
fn ancestors() {
    let mut w = World::new();
    let (host, port, endpoint) = site(&mut w, "anc.test", 443, "/a");
    let param = up(
        &mut w,
        EntityKey::Param {
            endpoint,
            location: ParamLocation::Query,
            name: q("id"),
        },
    );
    assert_eq!(
        w.ancestors(param, &RelKind::Contains),
        vec![endpoint, port, host]
    );
    assert_eq!(w.ancestors(port, &RelKind::Contains), vec![host]);
    assert!(w.ancestors(host, &RelKind::Contains).is_empty());
    assert!(w.ancestors(param, &RelKind::FoundOn).is_empty());

    // A cycle over a plugin relation ends instead of spinning.
    let ring = RelKind::Plugin(RelName::new("plugin.demo.ring").unwrap());
    let other = up(&mut w, EntityKey::Host(hk("other.test")));
    run(&mut w, |c| {
        c.relate(host, ring.clone(), other);
        c.relate(other, ring.clone(), host);
    });
    assert_eq!(w.ancestors(host, &ring), vec![other]);

    run(&mut w, |c| c.despawn(host));
    assert!(w.ancestors(param, &RelKind::Contains).is_empty());
}

#[test]
fn bounded_path() {
    let caps = WorldCaps {
        path_visits: 50,
        ..WorldCaps::default()
    };
    let mut w = World::with_caps(caps);
    let (host, port, endpoint) = site(&mut w, "path.test", 443, "/a");
    let param = up(
        &mut w,
        EntityKey::Param {
            endpoint,
            location: ParamLocation::Query,
            name: q("id"),
        },
    );
    let finding = up(
        &mut w,
        EntityKey::Finding(crate::findings::FindingId::from_bytes([2; 16])),
    );
    let lonely = up(&mut w, EntityKey::Host(hk("lonely.test")));
    run(&mut w, |c| c.relate(finding, RelKind::FoundOn, param));

    assert_eq!(w.path(host, host, 6), PathOutcome::Found(vec![host]));
    assert_eq!(
        w.path(host, param, 6),
        PathOutcome::Found(vec![host, port, endpoint, param])
    );
    // Either direction, any relation kind.
    assert_eq!(
        w.path(finding, host, 6),
        PathOutcome::Found(vec![finding, param, endpoint, port, host])
    );
    // The depth limit is honoured exactly.
    assert_eq!(w.path(finding, host, 3), PathOutcome::NotFound);
    assert!(matches!(w.path(finding, host, 4), PathOutcome::Found(_)));
    assert_eq!(w.path(host, param, 0), PathOutcome::NotFound);
    assert_eq!(w.path(host, lonely, 6), PathOutcome::NotFound);

    // A chain longer than the hard depth cap is not found however much
    // depth the caller asks for.
    let link = RelKind::Plugin(RelName::new("plugin.demo.next").unwrap());
    let chain: Vec<EntityId> = (0..9)
        .map(|i| up(&mut w, EntityKey::Host(hk(&format!("c{i}.test")))))
        .collect();
    run(&mut w, |c| {
        for pair in chain.windows(2) {
            c.relate(pair[0], link.clone(), pair[1]);
        }
    });
    assert!(matches!(
        w.path(chain[0], chain[6], usize::MAX),
        PathOutcome::Found(p) if p.len() == 7
    ));
    assert_eq!(
        w.path(chain[0], chain[7], usize::MAX),
        PathOutcome::NotFound
    );

    // The visit cap ends a search through a wide graph early, and says so.
    let hub = up(&mut w, EntityKey::Host(hk("hub.test")));
    let mut c = Commands::new();
    for i in 0..200 {
        let spoke = c.host(hk(&format!("s{i}.test")));
        c.relate(hub, link.clone(), spoke);
        let leaf = c.host(hk(&format!("l{i}.test")));
        c.relate(spoke, link.clone(), leaf);
    }
    w.apply(c);
    assert_eq!(w.path(hub, lonely, 6), PathOutcome::Truncated);
    let s0 = w.lookup(&EntityKey::Host(hk("s0.test"))).unwrap();
    assert_eq!(w.path(hub, s0, 6), PathOutcome::Found(vec![hub, s0]));

    // Stale ends.
    run(&mut w, |c| c.despawn(lonely));
    assert_eq!(w.path(hub, lonely, 6), PathOutcome::NotFound);
    assert_eq!(w.path(lonely, lonely, 6), PathOutcome::NotFound);
}

/// A provider that offers one labelled row.
struct Rows {
    id: &'static str,
    requires: Vec<CompName>,
}

impl PivotProvider for Rows {
    fn id(&self) -> &str {
        self.id
    }

    fn requires(&self) -> &[CompName] {
        &self.requires
    }

    fn pivots(&self, cx: &PivotCx<'_>, id: EntityId) -> Vec<Pivot> {
        let keys = cx.world.keys_of(id).len();
        vec![Pivot::new(
            PivotGroup::Related,
            format!("{} ({keys})", self.id),
            PivotAction::OpenInTransmuter(self.id.to_owned()),
        )]
    }
}

/// A provider that panics when asked.
struct Faulty;

impl PivotProvider for Faulty {
    fn id(&self) -> &str {
        "faulty"
    }

    fn requires(&self) -> &[CompName] {
        &[]
    }

    fn pivots(&self, _: &PivotCx<'_>, _: EntityId) -> Vec<Pivot> {
        panic!("provider bug\nsecond line")
    }
}

fn rows(id: &'static str, requires: &[&str]) -> Arc<dyn PivotProvider> {
    Arc::new(Rows {
        id,
        requires: requires.iter().map(|r| CompName::new(r).unwrap()).collect(),
    })
}

#[test]
fn pivot_provider_selection_and_panic_containment() {
    let mut w = World::new();
    let (host, _, endpoint) = site(&mut w, "pivot.test", 443, "/a");
    run(&mut w, |c| {
        c.set(host, Seen::once(1));
        c.set(endpoint, Seen::once(1));
        c.set(endpoint, InScope);
        c.set_dyn(host, CompName::new("plugin.demo.note").unwrap(), json!(1));
    });

    let mut registry = PivotRegistry::new();
    assert!(registry.is_empty());
    registry.register(rows("any", &[]));
    registry.register(rows("seen", &["seen"]));
    registry.register(Arc::new(Faulty));
    registry.register(rows("scoped", &["seen", "in_scope"]));
    registry.register(rows("noted", &["plugin.demo.note"]));
    registry.register(rows("never", &["tags"]));
    assert_eq!(registry.len(), 6);

    let labels =
        |pivots: &[Pivot]| -> Vec<String> { pivots.iter().map(|p| p.label.clone()).collect() };
    // The faulty provider panics; the others still answer, in order.
    let (pivots, failures) = registry.pivots(&w, host);
    assert_eq!(labels(&pivots), vec!["any (1)", "seen (1)", "noted (1)"]);
    assert_eq!(
        failures,
        vec![ProviderFailure {
            provider: "faulty".to_owned(),
            message: "provider bug".to_owned(),
        }]
    );
    // It is disabled from then on: no second panic.
    let (pivots, failures) = registry.pivots(&w, endpoint);
    assert_eq!(labels(&pivots), vec!["any (1)", "seen (1)", "scoped (1)"]);
    assert!(failures.is_empty());
    assert_eq!(
        labels(&w.pivots(&registry, host)),
        vec!["any (1)", "seen (1)", "noted (1)"]
    );

    // A stale entity has no pivots.
    run(&mut w, |c| c.despawn(host));
    assert!(w.pivots(&registry, host).is_empty());
    assert!(w.pivots(&registry, endpoint).is_empty());
}

/// EG5: a clone of a registry asks the same providers and shares their
/// disabled flags (the engine's readers ask a clone of the world task's
/// registry); a provider registered on the original later is its own.
#[test]
fn a_cloned_registry_shares_providers_and_disabled_flags() {
    let mut w = World::new();
    let (host, _, _) = site(&mut w, "clone.test", 443, "/a");
    let mut registry = PivotRegistry::new();
    registry.register(rows("any", &[]));
    registry.register(Arc::new(Faulty));
    let copy = registry.clone();
    let labels =
        |pivots: &[Pivot]| -> Vec<String> { pivots.iter().map(|p| p.label.clone()).collect() };
    let (pivots, failures) = copy.pivots(&w, host);
    assert_eq!(labels(&pivots), vec!["any (1)"]);
    assert_eq!(failures.len(), 1, "the clone ran the faulty provider");
    // Disabled through the clone: the original does not run it again.
    let (_, failures) = registry.pivots(&w, host);
    assert!(failures.is_empty(), "{failures:?}");
    registry.register(rows("late", &[]));
    assert_eq!(
        labels(&registry.pivots(&w, host).0),
        vec!["any (1)", "late (1)"]
    );
    assert_eq!(labels(&copy.pivots(&w, host).0), vec!["any (1)"]);
}
