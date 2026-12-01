//! Ids, upsert, relations, command order, coalescing, caps.

use serde_json::json;

use super::super::components::{Host, InScope, Provenance, Seen, Tags, Truncated};
use super::*;

#[test]
fn generational_id_reuse() {
    let mut w = World::new();
    let a = up(&mut w, EntityKey::Host(hk("10.0.0.1")));
    let b = up(&mut w, EntityKey::Host(hk("10.0.0.2")));
    run(&mut w, |c| {
        c.set(a, Seen::once(1));
        c.relate(a, RelKind::FoundOn, b);
    });
    let log = run(&mut w, |c| c.despawn(a));
    assert_eq!(log.removed().collect::<Vec<_>>(), vec![a]);

    let c_id = up(&mut w, EntityKey::Host(hk("10.0.0.3")));
    assert_eq!(c_id.index(), a.index(), "the freed slot is reused");
    assert!(c_id.generation() > a.generation());
    assert_ne!(c_id, a);

    // The stale id resolves to nothing, anywhere.
    assert!(!w.is_alive(a));
    assert!(w.get::<Seen>(a).is_none());
    assert!(!w.has::<Seen>(c_id), "the new entity starts clean");
    assert!(w.neighbors(a, &RelKind::FoundOn, Dir::Out).is_empty());
    assert!(w.neighbors(b, &RelKind::FoundOn, Dir::In).is_empty());
    assert!(w.keys_of(a).is_empty());
    assert_eq!(w.lookup(&EntityKey::Host(hk("10.0.0.1"))), None);
    assert!(w.durable_key(a).is_none());
    assert!(w.component_names(a).is_empty());

    let log = run(&mut w, |c| {
        c.set(a, Seen::once(2));
        c.relate(a, RelKind::FoundOn, b);
        c.relate(b, RelKind::FoundOn, a);
        c.upsert(EntityKey::port(a, Proto::Tcp, 80).unwrap());
    });
    assert_eq!(log.rejected().len(), 4);
    assert!(log
        .rejected()
        .iter()
        .all(|r| r.reason == RejectReason::StaleEntity));
    assert!(!log.changed());
    check_invariants(&w);
}

#[test]
fn upsert_deduplicates() {
    let mut w = World::new();
    let a = up(&mut w, EntityKey::Host(hk("10.0.0.5")));
    // The same key, however it is spelled.
    assert_eq!(up(&mut w, EntityKey::Host(hk("::ffff:10.0.0.5"))), a);
    assert_eq!(up(&mut w, EntityKey::Host(hk("[::ffff:a00:5]"))), a);
    assert_eq!(w.len(), 1);

    // Two alias keys, one entity.
    let log = run(&mut w, |c| {
        c.add_alias(a, EntityKey::Host(hk("Shop.Example.com.")));
        let again = c.host(hk("shop.example.com"));
        c.set(again, Tags::default());
    });
    assert!(log.rejected().is_empty());
    assert_eq!(w.lookup(&EntityKey::Host(hk("shop.example.com"))), Some(a));
    assert_eq!(w.keys_of(a).len(), 2);
    assert_eq!(w.len(), 1);

    // Two writers, two components, one entity.
    let log = run(&mut w, |c| {
        let by_scan = c.host(hk("10.0.0.5"));
        c.set(by_scan, Host::default());
        let by_proxy = c.host(hk("shop.example.com"));
        c.set(by_proxy, Seen::once(7));
    });
    assert!(log.rejected().is_empty());
    assert!(log.added().next().is_none(), "nothing new was created");
    assert!(w.has::<Host>(a) && w.has::<Seen>(a) && w.has::<Tags>(a));
    assert_eq!(w.len(), 1);

    // A child key is idempotent too.
    let (h, pt, e) = site(&mut w, "10.0.0.5", 443, "/a");
    assert_eq!((h, pt, e), site(&mut w, "shop.example.com", 443, "/x/../a"));
    assert_eq!(w.neighbors(h, &RelKind::Contains, Dir::Out), &[pt]);
    check_invariants(&w);
}

#[test]
fn relation_cleanup_on_delete() {
    let mut w = World::new();
    let a = up(&mut w, EntityKey::Host(hk("a.test")));
    let b = up(&mut w, EntityKey::Host(hk("b.test")));
    let f = up(&mut w, EntityKey::credential("cred-1").unwrap());
    run(&mut w, |c| {
        c.relate(f, RelKind::AuthenticatesTo, a);
        c.relate(f, RelKind::AuthenticatesTo, b);
        c.relate(a, RelKind::Reflects, b);
        c.relate(b, RelKind::Reflects, a);
    });
    assert_eq!(w.relations().len(), 4);

    run(&mut w, |c| c.despawn(a));
    // Outgoing and incoming entries of `a` are gone from the other ends.
    assert_eq!(w.neighbors(f, &RelKind::AuthenticatesTo, Dir::Out), &[b]);
    assert!(w.neighbors(b, &RelKind::Reflects, Dir::Out).is_empty());
    assert!(w.neighbors(b, &RelKind::Reflects, Dir::In).is_empty());
    assert!(w
        .neighbors(a, &RelKind::AuthenticatesTo, Dir::In)
        .is_empty());
    assert!(!w.has_incoming(b, &RelKind::Reflects));
    assert!(w.has_incoming(b, &RelKind::AuthenticatesTo));
    assert!(w.has_outgoing(f, &RelKind::AuthenticatesTo));
    assert_eq!(w.relations().len(), 1);
    assert!(w.relations().touching(a).is_empty());
    check_invariants(&w);
}

#[test]
fn relations_keep_insertion_order_and_ignore_duplicates() {
    let mut w = World::new();
    let f = up(&mut w, EntityKey::credential("c").unwrap());
    let hosts: Vec<EntityId> = ["c.test", "a.test", "b.test"]
        .iter()
        .map(|h| up(&mut w, EntityKey::Host(hk(h))))
        .collect();
    let plugin = RelKind::Plugin(RelName::new("plugin.demo.links").unwrap());
    let log = run(&mut w, |c| {
        for h in &hosts {
            c.relate(f, RelKind::AuthenticatesTo, *h);
        }
        c.relate(f, RelKind::AuthenticatesTo, hosts[0]);
        c.relate(f, plugin.clone(), hosts[1]);
        c.relate(f, RelKind::FoundOn, f);
    });
    assert_eq!(
        w.neighbors(f, &RelKind::AuthenticatesTo, Dir::Out),
        &hosts[..]
    );
    assert_eq!(w.neighbors(f, &plugin, Dir::Out), &[hosts[1]]);
    assert_eq!(w.relations().len(), 4);
    assert_eq!(log.rejected().len(), 1);
    assert_eq!(log.rejected()[0].reason, RejectReason::SelfReference);

    let log = run(&mut w, |c| {
        c.unrelate(f, RelKind::AuthenticatesTo, hosts[1]);
        c.unrelate(f, RelKind::AuthenticatesTo, hosts[1]);
    });
    assert_eq!(log.changes().len(), 1);
    assert_eq!(
        w.neighbors(f, &RelKind::AuthenticatesTo, Dir::Out),
        &[hosts[0], hosts[2]]
    );
    assert_eq!(RelKind::parse(&plugin.to_string()), Some(plugin));
    assert_eq!(RelKind::parse("found_on"), Some(RelKind::FoundOn));
    assert_eq!(RelKind::parse("plugin:Bad Name"), None);
    check_invariants(&w);
}

#[test]
fn command_ordering() {
    let mut w = World::new();
    let mut c = Commands::new();
    // 0..: a set on a key upserted earlier in the same buffer.
    let h = c.host(hk("order.test"));
    c.set(h, Seen::once(10));
    c.set(h, Seen::once(30));
    let pt = c.port(h, Proto::Tcp, n(80));
    c.set(pt, Tags::default());
    // 5: despawn, then commands on the dead entity.
    c.despawn(pt);
    c.set(pt, Seen::once(1));
    c.relate(h, RelKind::Reflects, pt);
    c.endpoint(pt, m("GET"), p("/"));
    // 9: the batch carries on, and the key can be created again.
    let again = c.port(h, Proto::Tcp, n(80));
    c.set(again, Seen::once(5));
    let log = w.apply(c);

    let rejected: Vec<(usize, RejectReason)> = log
        .rejected()
        .iter()
        .map(|r| (r.index, r.reason.clone()))
        .collect();
    assert_eq!(
        rejected,
        vec![
            (6, RejectReason::StaleEntity),
            (7, RejectReason::StaleEntity),
            (8, RejectReason::StaleEntity),
        ]
    );
    let host = log.entity(h).unwrap();
    // Push order is apply order: the two sets merged in sequence.
    assert_eq!(
        w.get::<Seen>(host),
        Some(&Seen {
            first: 10,
            last: 30,
            count: 2
        })
    );
    let port = log.entity(again).unwrap();
    assert!(!w.is_alive(log.entity(pt).unwrap()));
    assert!(w.has::<Seen>(port) && !w.has::<Tags>(port));
    assert_eq!(w.neighbors(host, &RelKind::Contains, Dir::Out), &[port]);

    // A handle whose upsert failed rejects its dependents, not the batch.
    let mut c = Commands::new();
    let dead = c.port(log.entity(pt).unwrap(), Proto::Tcp, n(1));
    c.set(dead, Seen::once(1));
    c.set(host, Tags::default());
    let log = w.apply(c);
    assert_eq!(log.rejected()[0].reason, RejectReason::StaleEntity);
    assert_eq!(log.rejected()[1].reason, RejectReason::UnresolvedHandle);
    assert!(w.has::<Tags>(host));
    check_invariants(&w);
}

#[test]
fn change_coalescing() {
    let mut w = World::new();
    let host = up(&mut w, EntityKey::Host(hk("coalesce.test")));
    let v0 = w.version();

    // Several sets of one component fold to one ComponentSet.
    let log = run(&mut w, |c| {
        c.set(host, Seen::once(1));
        c.set(host, Seen::once(2));
        c.set(host, Seen::once(3));
        c.set(host, InScope);
    });
    assert_eq!(
        log.changes(),
        &[
            GraphChange::ComponentSet {
                entity: host,
                component: CompName::of::<Seen>()
            },
            GraphChange::ComponentSet {
                entity: host,
                component: CompName::of::<InScope>()
            },
        ]
    );
    assert_eq!(log.set_of::<Seen>().collect::<Vec<_>>(), vec![host]);
    assert_eq!(log.touched().len(), 2);
    assert_eq!(w.get::<Seen>(host).unwrap().count, 3);
    assert_eq!(w.version(), v0 + 1, "one bump per batch");
    assert_eq!(log.version(), v0 + 1);

    // A set that leaves the value equal emits nothing and bumps nothing.
    let log = run(&mut w, |c| {
        c.set(host, InScope);
        c.set(host, Provenance::default());
        c.set(host, Provenance::default());
        c.remove::<Tags>(host);
    });
    assert_eq!(
        log.set_of::<Provenance>().count(),
        1,
        "the first set adds it"
    );
    let log2 = run(&mut w, |c| {
        c.set(host, InScope);
        c.set(host, Provenance::default());
        c.set_dyn(host, CompName::new("plugin.x.note").unwrap(), json!(1));
    });
    assert_eq!(log2.changes().len(), 1, "only the dyn set is new");
    let before = w.version();
    let log3 = run(&mut w, |c| {
        c.set(host, InScope);
        c.set_dyn(host, CompName::new("plugin.x.note").unwrap(), json!(1));
        c.relate(host, RelKind::Reflects, host);
    });
    assert!(log3.changes().is_empty() && !log3.changed());
    assert_eq!(w.version(), before);
    assert_eq!(log.removed_of::<Tags>().count(), 0);

    // Add then remove of one entity in a batch folds to nothing.
    let log = run(&mut w, |c| {
        let tmp = c.host(hk("gone.test"));
        c.set(tmp, Seen::once(1));
        c.relate(host, RelKind::Reflects, tmp);
        let pt = c.port(tmp, Proto::Tcp, n(8080));
        c.set(pt, Seen::once(1));
        c.despawn(tmp);
    });
    assert!(log.changes().is_empty(), "{:?}", log.changes());
    assert!(log.changed(), "the world did work, so the version moved");
    assert_eq!(w.version(), before + 1);
    assert_eq!(w.len(), 1);

    // Set then remove keeps only the last word; a removed entity's earlier
    // component changes are dropped.
    let other = up(&mut w, EntityKey::Host(hk("other.test")));
    let log = run(&mut w, |c| {
        c.set(host, Tags::default());
        c.remove::<Tags>(host);
        c.set(other, Seen::once(1));
        c.despawn(other);
    });
    assert_eq!(
        log.changes(),
        &[
            GraphChange::ComponentRemoved {
                entity: host,
                component: CompName::of::<Tags>()
            },
            GraphChange::EntityRemoved(other),
        ]
    );
    check_invariants(&w);
}

#[test]
fn caps_and_truncated() {
    let caps = WorldCaps {
        endpoints_per_port: 3,
        params_per_endpoint: 2,
        ..WorldCaps::default()
    };
    let mut w = World::with_caps(caps);
    let (_, port, first) = site(&mut w, "caps.test", 80, "/0");
    let log = run(&mut w, |c| {
        for i in 1..6 {
            let e = c.endpoint(port, m("GET"), p(&format!("/{i}")));
            c.set(e, Seen::once(i));
        }
        // An existing endpoint is still found past the cap.
        let known = c.endpoint(port, m("GET"), p("/0"));
        c.set(known, Seen::once(9));
    });
    assert_eq!(w.neighbors(port, &RelKind::Contains, Dir::Out).len(), 3);
    assert!(w.has::<Truncated>(port));
    assert_eq!(log.set_of::<Truncated>().collect::<Vec<_>>(), vec![port]);
    let caps_hit = log
        .rejected()
        .iter()
        .filter(|r| {
            r.reason
                == RejectReason::CapExceeded {
                    kind: KeyKind::Endpoint,
                    max: 3,
                }
        })
        .count();
    assert_eq!(caps_hit, 3);
    // Each refused upsert also rejects the set that depended on it.
    assert_eq!(log.rejected().len(), 6);
    assert!(w.has::<Seen>(first));

    let log = run(&mut w, |c| {
        for name in ["a", "b", "c"] {
            c.param(first, ParamLocation::Query, q(name));
        }
    });
    assert_eq!(log.rejected().len(), 1);
    assert!(w.has::<Truncated>(first));
    assert_eq!(w.neighbors(first, &RelKind::Contains, Dir::Out).len(), 2);
    // Ports are not capped.
    assert_eq!(WorldCaps::default().child_cap(KeyKind::Port), None);
    assert_eq!(
        WorldCaps::default().child_cap(KeyKind::Endpoint),
        Some(5_000)
    );
    assert_eq!(WorldCaps::default().child_cap(KeyKind::Param), Some(64));
    check_invariants(&w);
}

#[test]
fn dyn_component_caps() {
    let mut w = World::new();
    let host = up(&mut w, EntityKey::Host(hk("dyn.test")));
    let name = CompName::new("plugin.demo.note").unwrap();
    let big = json!("x".repeat(DYN_MAX_BYTES));
    let mut deep = json!(1);
    for _ in 0..=DYN_MAX_DEPTH {
        deep = json!([deep]);
    }
    let mut ok_depth = json!(1);
    for _ in 0..DYN_MAX_DEPTH {
        ok_depth = json!({ "k": ok_depth });
    }
    let fits = json!("x".repeat(DYN_MAX_BYTES - 2));

    w.register::<Seen>().unwrap();
    let log = run(&mut w, |c| {
        c.set_dyn(host, name.clone(), big.clone());
        c.set_dyn(host, name.clone(), deep.clone());
        c.set_dyn(host, CompName::of::<Seen>(), json!(1));
        c.set_dyn(host, name.clone(), ok_depth.clone());
        c.set_dyn(host, name.clone(), fits.clone());
    });
    let reasons: Vec<(usize, &RejectReason)> = log
        .rejected()
        .iter()
        .map(|r| (r.index, &r.reason))
        .collect();
    assert_eq!(
        reasons,
        vec![
            (
                0,
                &RejectReason::Dyn(DynError::TooLarge { max: DYN_MAX_BYTES })
            ),
            (
                1,
                &RejectReason::Dyn(DynError::TooDeep { max: DYN_MAX_DEPTH })
            ),
            (
                2,
                &RejectReason::Dyn(DynError::NotNamespaced("seen".to_owned()))
            ),
        ]
    );
    assert_eq!(w.get_dyn(host, "plugin.demo.note"), Some(&fits));
    assert!(w.has_named(host, "plugin.demo.note"));
    assert_eq!(w.count_named("plugin.demo.note"), 1);
    assert_eq!(
        log.set_named("plugin.demo.note").collect::<Vec<_>>(),
        vec![host]
    );

    assert!(DynComponent::new(name.clone(), big).is_err());
    assert!(DynComponent::new(name.clone(), deep).is_err());
    assert!(DynComponent::new(name.clone(), json!({"a": [1, 2]})).is_ok());

    let log = run(&mut w, |c| {
        c.remove_dyn(host, name.clone());
        c.remove_dyn(host, name.clone());
    });
    assert_eq!(log.changes().len(), 1);
    assert!(w.get_dyn(host, "plugin.demo.note").is_none());

    for bad in ["", "Upper", "1abc", "sp ace", &"a".repeat(MAX_NAME_LEN + 1)] {
        assert!(CompName::new(bad).is_err(), "{bad:?}");
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Impostor(u8);
impl Component for Impostor {
    const NAME: &'static str = "seen";
}

#[derive(Debug, Clone, PartialEq)]
struct BadName;
impl Component for BadName {
    const NAME: &'static str = "Bad Name";
}

#[test]
fn registry_refuses_duplicate_names() {
    let mut w = World::new();
    w.register::<Seen>().unwrap();
    w.register::<Seen>().unwrap();
    assert_eq!(
        w.register::<Impostor>(),
        Err(RegistryError::DuplicateName("seen"))
    );
    assert!(matches!(
        w.register::<BadName>(),
        Err(RegistryError::InvalidName { .. })
    ));
    let host = up(&mut w, EntityKey::Host(hk("reg.test")));
    let log = run(&mut w, |c| {
        c.set(host, Impostor(1));
        c.set(host, Seen::once(1));
    });
    assert_eq!(
        log.rejected()[0].reason,
        RejectReason::Registry(RegistryError::DuplicateName("seen"))
    );
    assert!(w.has::<Seen>(host) && !w.has::<Impostor>(host));
    assert_eq!(
        w.registry().type_of("seen"),
        Some(std::any::TypeId::of::<Seen>())
    );
    assert_eq!(
        w.registry().name_of(std::any::TypeId::of::<Seen>()),
        Some("seen")
    );
    assert_eq!(w.registry().names(), vec!["seen"]);

    // A dynamic value can never squat a built-in's name (it would lock the
    // typed component out for good): dynamic names are namespaced.
    let mut w = World::new();
    let host = up(&mut w, EntityKey::Host(hk("reg.test")));
    let log = run(&mut w, |c| {
        c.set_dyn(host, CompName::new("seen").unwrap(), json!(1))
    });
    assert_eq!(
        log.rejected()[0].reason,
        RejectReason::Dyn(DynError::NotNamespaced("seen".to_owned()))
    );
    let log = run(&mut w, |c| c.set(host, Seen::once(1)));
    assert!(log.rejected().is_empty());
    assert!(w.has::<Seen>(host));

    // A dynamic name in use cannot be taken over by a (plugin) type either.
    let log = run(&mut w, |c| {
        c.set_dyn(host, CompName::new("plugin.demo.typed").unwrap(), json!(1))
    });
    assert!(log.rejected().is_empty());
    let log = run(&mut w, |c| c.set(host, PluginTyped));
    assert_eq!(
        log.rejected()[0].reason,
        RejectReason::Registry(RegistryError::DuplicateName("plugin.demo.typed"))
    );
    // And the other way round: a typed name refuses a dynamic value.
    let mut w = World::new();
    let host = up(&mut w, EntityKey::Host(hk("reg.test")));
    w.register::<PluginTyped>().unwrap();
    let log = run(&mut w, |c| {
        c.set_dyn(host, CompName::new("plugin.demo.typed").unwrap(), json!(1))
    });
    assert_eq!(
        log.rejected()[0].reason,
        RejectReason::Dyn(DynError::TypedName("plugin.demo.typed".to_owned()))
    );
    for bad in ["plugin.", "plugins.x", "host"] {
        let name = CompName::new(bad).unwrap();
        assert!(DynComponent::new(name, json!(1)).is_err(), "{bad:?}");
    }
}

#[derive(Debug, Clone, PartialEq)]
struct PluginTyped;
impl Component for PluginTyped {
    const NAME: &'static str = "plugin.demo.typed";
}

#[test]
fn despawn_cascades_to_key_children() {
    let mut w = World::new();
    let (host, port, endpoint) = site(&mut w, "cascade.test", 443, "/a");
    let param = up(
        &mut w,
        EntityKey::Param {
            endpoint,
            location: ParamLocation::Query,
            name: q("id"),
        },
    );
    let (other, _, _) = site(&mut w, "keep.test", 443, "/a");
    let log = run(&mut w, |c| c.despawn(host));
    assert_eq!(log.removed().count(), 4);
    for id in [host, port, endpoint, param] {
        assert!(!w.is_alive(id));
    }
    assert!(w.is_alive(other));
    assert_eq!(w.len(), 3);
    check_invariants(&w);
}

#[test]
fn kind_rules_are_enforced() {
    let mut w = World::new();
    let (host, port, endpoint) = site(&mut w, "kinds.test", 80, "/");
    let log = run(&mut w, |c| {
        // An endpoint directly under a host, a port under a port.
        c.endpoint(host, m("GET"), p("/"));
        c.port(port, Proto::Tcp, n(1));
        // An alias of another kind, and one already taken.
        c.add_alias(host, EntityKey::credential("x").unwrap());
        c.add_alias(endpoint, EntityKey::Host(hk("kinds.test")));
        let other = c.host(hk("other.test"));
        c.add_alias(other, EntityKey::Host(hk("kinds.test")));
        c.merge(host, port);
        c.merge(host, host);
    });
    let reasons: Vec<RejectReason> = log.rejected().iter().map(|r| r.reason.clone()).collect();
    assert_eq!(
        reasons,
        vec![
            RejectReason::KindMismatch,
            RejectReason::KindMismatch,
            RejectReason::KindMismatch,
            RejectReason::KindMismatch,
            RejectReason::KeyTaken,
            RejectReason::KindMismatch,
            RejectReason::SelfReference,
        ]
    );
    check_invariants(&w);
}
