//! Regression tests for the EG1 review findings: alias caps, merge-chain
//! coalescing, path fixed points, scope-equal host names, net-change
//! reporting in coalesced logs.

use super::super::components::{Seen, Tags, Truncated};
use super::*;

#[test]
fn aliases_respect_child_caps() {
    let caps = WorldCaps {
        endpoints_per_port: 1,
        params_per_endpoint: 1,
        ..WorldCaps::default()
    };
    let mut w = World::with_caps(caps);
    let (host, port, endpoint) = site(&mut w, "alias-cap.test", 80, "/a");
    let other = up(&mut w, EntityKey::port(host, Proto::Tcp, 81).unwrap());
    let stray = up(
        &mut w,
        EntityKey::Endpoint {
            port: other,
            method: m("GET"),
            path: p("/b"),
        },
    );
    // `port` is full: an alias may not add a second endpoint key under it.
    let log = run(&mut w, |c| {
        c.add_alias(
            stray,
            EntityKey::Endpoint {
                port,
                method: m("GET"),
                path: p("/c"),
            },
        );
    });
    assert_eq!(
        log.rejected()[0].reason,
        RejectReason::CapExceeded {
            kind: KeyKind::Endpoint,
            max: 1
        }
    );
    assert_eq!(w.key_index().children(port).len(), 1);
    assert!(w.has::<Truncated>(port));
    assert!(!w
        .neighbors(port, &RelKind::Contains, Dir::Out)
        .contains(&stray));

    // Same for parameters.
    let p1 = up(
        &mut w,
        EntityKey::Param {
            endpoint,
            location: ParamLocation::Query,
            name: q("a"),
        },
    );
    let p2 = up(
        &mut w,
        EntityKey::Param {
            endpoint: stray,
            location: ParamLocation::Query,
            name: q("b"),
        },
    );
    let log = run(&mut w, |c| {
        c.add_alias(
            p2,
            EntityKey::Param {
                endpoint,
                location: ParamLocation::Query,
                name: q("c"),
            },
        );
        // An alias the entity already holds is still fine.
        c.add_alias(
            p1,
            EntityKey::Param {
                endpoint,
                location: ParamLocation::Query,
                name: q("a"),
            },
        );
    });
    assert_eq!(log.rejected().len(), 1);
    assert_eq!(w.key_index().children(endpoint).len(), 1);
    check_invariants(&w);
}

#[test]
fn merge_into_a_short_lived_entity_reports_the_final_survivor() {
    let mut w = World::new();
    let old = up(&mut w, EntityKey::Host(hk("old.test")));
    let keep = up(&mut w, EntityKey::Host(hk("10.0.0.7")));
    run(&mut w, |c| c.set(old, Seen::once(3)));

    // old → tmp (created in this batch) → keep.
    let mut c = Commands::new();
    let tmp = c.host(hk("tmp.test"));
    c.merge(old, tmp);
    c.merge(tmp, keep);
    let log = w.apply(c);
    assert!(log.rejected().is_empty(), "{:?}", log.rejected());
    assert_eq!(log.merged().collect::<Vec<_>>(), vec![(old, keep)]);
    assert_eq!(log.removed().count(), 0, "{:?}", log.changes());
    assert_eq!(w.get::<Seen>(keep), Some(&Seen::once(3)));
    assert_eq!(w.lookup(&EntityKey::Host(hk("old.test"))), Some(keep));

    // old2 → tmp (created, then despawned): only the removal is left.
    let old2 = up(&mut w, EntityKey::Host(hk("old2.test")));
    let mut c = Commands::new();
    let tmp = c.host(hk("tmp2.test"));
    c.merge(old2, tmp);
    c.despawn(tmp);
    let log = w.apply(c);
    assert_eq!(log.changes(), &[GraphChange::EntityRemoved(old2)]);
    check_invariants(&w);
}

#[test]
fn coalescing_never_hides_a_net_change() {
    let mut w = World::new();
    let a = up(&mut w, EntityKey::Host(hk("a.test")));
    let b = up(&mut w, EntityKey::Host(hk("b.test")));
    run(&mut w, |c| {
        c.set(a, Tags::default());
        c.relate(a, RelKind::Reflects, b);
    });

    // A component that existed before: set then remove reports the removal.
    let log = run(&mut w, |c| {
        c.set(a, Seen::once(1));
        c.set(a, Tags::default());
        c.remove::<Tags>(a);
    });
    assert!(log.removed_of::<Tags>().any(|e| e == a));
    assert!(log.set_of::<Seen>().any(|e| e == a));

    // Removed then re-added: the relation is reported as present.
    let rel = Relation::new(a, RelKind::Reflects, b);
    let log = run(&mut w, |c| {
        c.unrelate(a, RelKind::Reflects, b);
        c.relate(a, RelKind::Reflects, b);
    });
    assert_eq!(log.changes(), &[GraphChange::RelationAdded(rel.clone())]);
    assert!(w.relations().contains(&rel));

    // An entity removed and its slot reused in one batch: the newcomer's
    // events are kept, under the newcomer's id.
    let mut c = Commands::new();
    c.despawn(b);
    let fresh = c.host(hk("fresh.test"));
    c.set(fresh, Seen::once(9));
    c.relate(a, RelKind::Reflects, fresh);
    let log = w.apply(c);
    let fresh = log.entity(fresh).unwrap();
    assert_eq!(fresh.index(), b.index(), "the slot was reused");
    assert_ne!(fresh, b);
    assert_eq!(
        log.changes(),
        &[
            GraphChange::EntityRemoved(b),
            GraphChange::EntityAdded(fresh),
            GraphChange::ComponentSet {
                entity: fresh,
                component: CompName::of::<Seen>()
            },
            GraphChange::RelationAdded(Relation::new(a, RelKind::Reflects, fresh)),
        ]
    );
    check_invariants(&w);
}

#[test]
fn path_keys_are_fixed_points() {
    // One pass of the scope's normaliser is not idempotent on nested
    // escapes; such paths get no endpoint rather than two keys.
    for nested in ["/%%361", "/%%%3636", "/x/%%32f"] {
        assert_eq!(
            EndpointPath::new(nested.as_bytes()),
            Err(KeyError::UnstablePath),
            "{nested:?}"
        );
    }
    // Ordinary escapes are still fine, and re-reading a key gives it back.
    for raw in ["/%2561", "/a%2fb", "/%7e/%41", "/a/%2e%2e/b", "/%25%32%66"] {
        let path = p(raw);
        assert_eq!(p(path.as_str()), path, "{raw:?}");
    }
    // The text form refuses well-formed text `new` never writes.
    for not_normal in ["/a/../b", "/a/./b", "//a", "/%61", "/a%2fb", "/x%7E"] {
        assert!(
            EndpointPath::from_canonical(not_normal).is_err(),
            "{not_normal:?}"
        );
        let text = format!("endpoint:ip:10.0.0.5/tcp/80/GET {not_normal}");
        assert!(text.parse::<DurableKey>().is_err(), "{text:?}");
    }
}

#[test]
fn hosts_the_scope_accepts_get_an_entity() {
    let mut w = World::new();
    let (host, _, endpoint) = site(&mut w, "My_App.corp.local", 8443, "/api");
    assert_eq!(
        w.durable_key(host).unwrap().to_string(),
        "host:name:my_app.corp.local"
    );
    let text = w.durable_key(endpoint).unwrap().to_string();
    assert_eq!(text, "endpoint:name:my_app.corp.local/tcp/8443/GET /api");
    let key: DurableKey = text.parse().unwrap();
    assert_eq!(key.to_string(), text);
    assert_eq!(w.lookup_durable(&key), Some(endpoint));
    // Identity agrees with the scope's own normal form.
    let scope = crate::scope::NormHost::parse("My_App.corp.local.").unwrap();
    assert_eq!(
        hk("My_App.corp.local.").dns_name().map(str::to_owned),
        Some(scope.to_string())
    );
    check_invariants(&w);
}

#[test]
fn ancestors_end_on_a_contains_cycle() {
    let mut w = World::new();
    let (host, port, endpoint) = site(&mut w, "cycle.test", 80, "/");
    // `relate` can close a Contains loop that no key implies.
    run(&mut w, |c| c.relate(endpoint, RelKind::Contains, host));
    assert_eq!(w.ancestors(endpoint, &RelKind::Contains), vec![port, host]);
    assert_eq!(w.ancestors(host, &RelKind::Contains), vec![endpoint, port]);
    check_invariants(&w);
}
