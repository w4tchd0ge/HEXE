//! Entity merge: components, relations, keys and colliding children.

use std::collections::BTreeSet;
use std::net::IpAddr;

use super::super::components::{Host, HostName, Seen, Tags};
use super::*;

fn tags(list: &[&str]) -> Tags {
    Tags {
        tags: list
            .iter()
            .map(|t| (*t).to_owned())
            .collect::<BTreeSet<_>>(),
    }
}

#[test]
fn merge_repoints_keys_and_relations() {
    let mut w = World::new();
    let addr: IpAddr = "10.0.0.5".parse().unwrap();

    // The scanned, address-keyed host: 443 (GET /a ?id) and 22.
    let (a, a443, a_ep) = site(&mut w, "10.0.0.5", 443, "/a");
    let a22 = up(&mut w, EntityKey::port(a, Proto::Tcp, 22).unwrap());
    let a_id = up(
        &mut w,
        EntityKey::Param {
            endpoint: a_ep,
            location: ParamLocation::Query,
            name: q("id"),
        },
    );
    // The name-keyed host traffic made: 443 (GET /a ?id ?q, GET /b), 8080.
    let (b, b443, b_ep) = site(&mut w, "shop.example.com", 443, "/a");
    let (_, _, b_ep2) = site(&mut w, "shop.example.com", 443, "/b");
    let b8080 = up(&mut w, EntityKey::port(b, Proto::Tcp, 8080).unwrap());
    let mut c = Commands::new();
    let b_id = c.param(b_ep, ParamLocation::Query, q("id"));
    let b_q = c.param(b_ep, ParamLocation::Query, q("q"));
    let log = w.apply(c);
    let (b_id, b_q) = (log.entity(b_id).unwrap(), log.entity(b_q).unwrap());

    let finding = up(
        &mut w,
        EntityKey::Finding(crate::findings::FindingId::from_bytes([7; 16])),
    );
    let cred = up(&mut w, EntityKey::credential("deploy").unwrap());
    run(&mut w, |c| {
        c.set(
            a,
            Host {
                addresses: vec![addr],
                names: vec![],
            },
        );
        c.set(
            b,
            Host {
                addresses: vec![],
                names: vec![HostName {
                    name: "shop.example.com".into(),
                    source: "traffic".into(),
                    validated: false,
                }],
            },
        );
        c.set(
            a,
            Seen {
                first: 1,
                last: 5,
                count: 2,
            },
        );
        c.set(
            b,
            Seen {
                first: 3,
                last: 9,
                count: 4,
            },
        );
        c.set(b, tags(&["shop"]));
        c.set(b_id, Seen::once(8));
        c.set(a_id, tags(&["idor"]));
        c.set_dyn(
            b,
            CompName::new("plugin.demo.note").unwrap(),
            serde_json::json!("hi"),
        );
        c.relate(finding, RelKind::FoundOn, a);
        c.relate(finding, RelKind::FoundOn, b);
        c.relate(finding, RelKind::FoundOn, b_id);
        c.relate(cred, RelKind::AuthenticatesTo, b443);
        c.relate(b, RelKind::Reflects, a);
        c.relate(a, RelKind::Reflects, b);
    });
    check_invariants(&w);
    let before = w.len();

    let log = run(&mut w, |c| c.merge(b, a));
    assert!(log.rejected().is_empty(), "{:?}", log.rejected());
    check_invariants(&w);

    // Four merges: the host, the shared port, endpoint and param.
    let merged: Vec<(EntityId, EntityId)> = log.merged().collect();
    assert_eq!(
        merged,
        vec![(b, a), (b443, a443), (b_ep, a_ep), (b_id, a_id)]
    );
    assert_eq!(w.len(), before - 4);
    for gone in [b, b443, b_ep, b_id] {
        assert!(!w.is_alive(gone));
    }

    // Keys: the name is now an alias of the address-keyed host …
    assert_eq!(w.lookup(&EntityKey::Host(hk("shop.example.com"))), Some(a));
    assert_eq!(w.keys_of(a).len(), 2);
    assert_eq!(w.durable_key(a).unwrap().to_string(), "host:ip:10.0.0.5");
    // … child keys that embedded the merged id are re-pointed …
    assert_eq!(
        w.lookup(&EntityKey::port(a, Proto::Tcp, 8080).unwrap()),
        Some(b8080)
    );
    assert_eq!(
        w.lookup(&EntityKey::port(b, Proto::Tcp, 8080).unwrap()),
        None
    );
    assert_eq!(
        w.lookup(&EntityKey::port(a, Proto::Tcp, 443).unwrap()),
        Some(a443)
    );
    // … down to endpoints and params of the colliding port.
    assert_eq!(
        w.lookup(&EntityKey::Endpoint {
            port: a443,
            method: m("GET"),
            path: p("/b")
        }),
        Some(b_ep2)
    );
    assert_eq!(
        w.durable_key(b_q).unwrap().to_string(),
        "param:ip:10.0.0.5/tcp/443/GET /a?query:q"
    );
    assert_eq!(w.ancestors(b_q, &RelKind::Contains), vec![a_ep, a443, a]);

    // Components combine through `Component::merge`.
    assert_eq!(
        w.get::<Seen>(a),
        Some(&Seen {
            first: 1,
            last: 9,
            count: 6
        })
    );
    let host = w.get::<Host>(a).unwrap();
    assert_eq!(host.addresses, vec![addr]);
    assert_eq!(host.names.len(), 1);
    assert_eq!(w.get::<Tags>(a), Some(&tags(&["shop"])));
    assert_eq!(
        w.get_dyn(a, "plugin.demo.note"),
        Some(&serde_json::json!("hi"))
    );
    assert_eq!(w.get::<Seen>(a_id), Some(&Seen::once(8)));
    assert_eq!(w.get::<Tags>(a_id), Some(&tags(&["idor"])));
    assert!(log.set_of::<Seen>().any(|e| e == a));
    assert!(log.set_of::<Seen>().any(|e| e == a_id));
    assert!(log.set_of::<Tags>().all(|e| e != a_id), "unchanged there");

    // Relations: re-pointed, no duplicate, no self-loop.
    assert_eq!(
        w.neighbors(finding, &RelKind::FoundOn, Dir::Out),
        &[a, a_id]
    );
    assert_eq!(w.neighbors(a, &RelKind::FoundOn, Dir::In), &[finding]);
    assert_eq!(
        w.neighbors(cred, &RelKind::AuthenticatesTo, Dir::Out),
        &[a443]
    );
    assert!(w.neighbors(a, &RelKind::Reflects, Dir::Out).is_empty());
    assert!(w.neighbors(a, &RelKind::Reflects, Dir::In).is_empty());
    assert_eq!(
        w.neighbors(a, &RelKind::Contains, Dir::Out),
        &[a443, a22, b8080]
    );
    assert_eq!(
        w.neighbors(a443, &RelKind::Contains, Dir::Out),
        &[a_ep, b_ep2]
    );
    assert_eq!(
        w.neighbors(a_ep, &RelKind::Contains, Dir::Out),
        &[a_id, b_q]
    );
    assert!(log
        .changes()
        .contains(&GraphChange::RelationAdded(Relation::new(
            a,
            RelKind::Contains,
            b8080
        ))));

    // Upserting by the old name now lands on the survivor.
    assert_eq!(site(&mut w, "shop.example.com", 443, "/a"), (a, a443, a_ep));
    assert_eq!(w.len(), before - 4);
}

#[test]
fn merge_in_the_batch_that_created_the_entity() {
    let mut w = World::new();
    let keep = up(&mut w, EntityKey::Host(hk("10.0.0.9")));
    let mut c = Commands::new();
    let tmp = c.host(hk("tmp.test"));
    let port = c.port(tmp, Proto::Tcp, n(80));
    c.set(tmp, Seen::once(4));
    c.merge(tmp, keep);
    // The handle now names a merged-away entity: stale, not redirected.
    c.set(tmp, Seen::once(5));
    let log = w.apply(c);
    assert_eq!(log.rejected().len(), 1);
    assert_eq!(log.rejected()[0].reason, RejectReason::StaleEntity);
    let port = log.entity(port).unwrap();

    // The short-lived entity leaves no trace; its effects on the survivor do.
    assert!(log.merged().next().is_none());
    assert_eq!(log.added().collect::<Vec<_>>(), vec![port]);
    assert_eq!(log.set_of::<Seen>().collect::<Vec<_>>(), vec![keep]);
    assert!(log
        .changes()
        .contains(&GraphChange::RelationAdded(Relation::new(
            keep,
            RelKind::Contains,
            port
        ))));
    assert_eq!(w.get::<Seen>(keep), Some(&Seen::once(4)));
    assert_eq!(w.lookup(&EntityKey::Host(hk("tmp.test"))), Some(keep));
    assert_eq!(
        w.lookup(&EntityKey::port(keep, Proto::Tcp, 80).unwrap()),
        Some(port)
    );
    check_invariants(&w);
}
