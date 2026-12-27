//! Graph surfaces (EG6): names and namespaces, the bounded write buffer,
//! validation (namespace, declarations, existing entities, caps), reads by
//! key and changes spelled by key.

use std::collections::HashSet;
use std::num::NonZeroU16;

use serde_json::json;

use super::*;
use crate::assets::Proto;
use crate::findings::FindingId;
use crate::graph::world::{EntityKey, GraphChange, HostKey, Relation};

const HOST: &str = "host:ip:10.0.0.5";
const PORT: &str = "port:ip:10.0.0.5/tcp/443";

/// A world with one host, its port and one finding found on the host.
fn world() -> (World, EntityId, EntityId, EntityId) {
    let mut world = World::new();
    let mut c = Commands::new();
    let host = c.host(HostKey::parse("10.0.0.5").unwrap());
    let port = c.port(host, Proto::Tcp, NonZeroU16::new(443).unwrap());
    let finding = c.upsert(EntityKey::Finding(FindingId::from_bytes([1; 16])));
    c.relate(finding, RelKind::FoundOn, host);
    let log = world.apply(c);
    let (h, p, f) = (
        log.entity(host).unwrap(),
        log.entity(port).unwrap(),
        log.entity(finding).unwrap(),
    );
    (world, h, p, f)
}

fn declared() -> Declared {
    Declared {
        plugin: "example".to_owned(),
        components: HashSet::from(["plugin.example.risk".to_owned()]),
        relations: HashSet::from(["plugin.example.linked".to_owned()]),
    }
}

#[test]
fn names_live_in_the_plugins_own_namespace() {
    assert_eq!(namespace("acme.scan"), "plugin.acme.scan.");
    assert_eq!(
        own_name("acme", "risk").unwrap().as_str(),
        "plugin.acme.risk"
    );
    assert!(own_name("acme", "").is_err());
    assert!(own_name("acme", "plugin.other.x").is_err());
    // That would be `verdict` of the plugin `acme.notes`.
    assert!(own_name("acme", "notes.verdict").is_err());
    assert!(own_name("acme", "Risk").is_err(), "upper case is no name");
    assert_eq!(parse_relation("found_on"), Some(RelKind::FoundOn));
    let link = parse_relation("plugin.acme.link").unwrap();
    assert_eq!(relation_text(&link), "plugin.acme.link");
    assert_eq!(parse_relation("plugin:plugin.acme.link"), Some(link));
    assert_eq!(parse_relation("no such kind"), None);
}

#[test]
fn a_plugin_writes_its_own_declared_names_on_existing_entities() {
    let (world, host, port, _) = world();
    let mut ops = GraphOps::new();
    ops.set_value(HOST, "plugin.example.risk", json!({ "level": 3 }));
    ops.relate_named(HOST, "plugin.example.linked", PORT);
    ops.remove_named(PORT, "plugin.example.risk");
    let checked = validate(&declared(), ops, &world);
    assert_eq!((checked.refused, checked.missing), (0, 0));
    let mut world = world;
    let log = world.apply(checked.commands);
    assert!(log.rejected().is_empty(), "{:?}", log.rejected());
    assert_eq!(
        world.get_dyn(host, "plugin.example.risk"),
        Some(&json!({ "level": 3 }))
    );
    let linked = parse_relation("plugin.example.linked").unwrap();
    assert_eq!(world.neighbors(host, &linked, Dir::Out), &[port]);

    let mut ops = GraphOps::new();
    ops.unrelate_named(HOST, "plugin.example.linked", PORT);
    let checked = validate(&declared(), ops, &world);
    world.apply(checked.commands);
    assert!(world.neighbors(host, &linked, Dir::Out).is_empty());
}

#[test]
fn everything_a_plugin_may_not_do_is_refused_and_counted() {
    let (world, _, _, _) = world();
    let mut ops = GraphOps::new();
    // A built-in component, another plugin's, an undeclared own one.
    ops.set_value(HOST, "tags", json!({ "tags": ["x"] }));
    ops.set_value(HOST, "plugin.other.risk", json!(1));
    ops.set_value(HOST, "plugin.example.undeclared", json!(1));
    ops.remove_named(HOST, "note");
    // A built-in relation kind and another plugin's.
    ops.relate_named(HOST, "found_on", PORT);
    ops.relate_named(HOST, "plugin.other.linked", PORT);
    // Not a key, and a key text that is not canonical.
    ops.set_value("not a key", "plugin.example.risk", json!(1));
    ops.set_value("host:ip:010.0.0.5", "plugin.example.risk", json!(1));
    // A value past the depth cap.
    let mut deep = json!(1);
    for _ in 0..40 {
        deep = json!([deep]);
    }
    ops.set_value(HOST, "plugin.example.risk", deep);
    ops.invalid("does not serialize");
    // An entity that does not exist: skipped, not a violation.
    ops.set_value("host:ip:10.9.9.9", "plugin.example.risk", json!(1));
    let checked = validate(&declared(), ops, &world);
    assert_eq!(checked.refused, 10, "{:?}", checked.violations);
    assert_eq!(checked.missing, 1);
    assert!(checked.commands.is_empty());
    assert!(checked
        .violations
        .iter()
        .any(|v| matches!(v, Violation::Foreign(n) if n == "tags")));
    assert!(checked
        .violations
        .iter()
        .any(|v| matches!(v, Violation::Undeclared(_))));
    assert!(checked
        .violations
        .iter()
        .any(|v| matches!(v, Violation::BadValue(_))));
}

#[test]
fn a_batch_over_its_cap_is_refused_whole_and_memory_stays_bounded() {
    let (world, _, _, _) = world();
    let mut ops = GraphOps::new();
    for n in 0..(MAX_BATCH_OPS + 500) {
        ops.set_value(HOST, "plugin.example.risk", json!(n));
    }
    assert!(ops.is_over_cap());
    assert_eq!(ops.len(), MAX_BATCH_OPS, "nothing past the cap is kept");
    let checked = validate(&declared(), ops, &world);
    assert!(checked.commands.is_empty());
    assert_eq!(checked.violations, vec![Violation::OverCap]);

    // Bytes: 20 values of 60 KiB each pass the value cap but not the batch's.
    let mut ops = GraphOps::new();
    let big = "x".repeat(60 * 1024);
    for _ in 0..20 {
        ops.set_value(HOST, "plugin.example.risk", json!(big));
    }
    assert!(ops.is_over_cap());
    assert!(ops.len() < 20);
    assert!(validate(&declared(), ops, &world).commands.is_empty());
}

#[test]
fn reads_go_by_key_and_are_bounded() {
    let (mut world, host, _, finding) = world();
    let mut c = Commands::new();
    c.set_dyn(
        host,
        CompName::new("plugin.other.tag").unwrap(),
        json!("seen"),
    );
    world.apply(c);
    let cx = GraphCx::over(&world, "example");
    assert!(cx.exists(HOST) && cx.exists(PORT));
    assert!(!cx.exists("host:ip:10.9.9.9") && !cx.exists("garbage"));
    assert!(cx.has(HOST, "plugin.other.tag"));
    assert_eq!(cx.value(HOST, "plugin.other.tag"), Some(json!("seen")));
    assert_eq!(cx.value(HOST, "host"), None, "a built-in has no JSON value");
    assert!(cx.components(HOST).contains(&"plugin.other.tag".to_owned()));
    let fkey = world.durable_key(finding).unwrap().to_string();
    assert_eq!(cx.neighbors(&fkey, "found_on", Dir::Out, 10), vec![HOST]);
    assert_eq!(cx.neighbors(HOST, "found_on", Dir::In, 10), vec![fkey]);
    assert_eq!(cx.neighbors(PORT, "contains", Dir::In, 10), vec![HOST]);
    assert!(cx.neighbors(HOST, "found_on", Dir::In, 0).is_empty());
    assert_eq!(cx.keys_with("plugin.other.tag", 5), vec![HOST]);
    assert!(cx.keys_with("plugin.none.x", 5).is_empty());
    assert_eq!(
        cx.keys_with("plugin.other.tag", 9_999_999).len(),
        1,
        "the limit is clamped"
    );
    let risk: GraphComponent<u32> = GraphComponent::new(CompName::new("plugin.other.tag").unwrap());
    assert_eq!(cx.get(&risk, HOST), None, "not a u32: no value, no panic");
}

#[test]
fn changes_are_spelled_by_key_and_a_gone_entity_has_none() {
    let (world, host, port, finding) = world();
    let rel = Relation::new(finding, RelKind::FoundOn, host);
    let c = PluginChange::of(&world, &GraphChange::RelationAdded(rel));
    assert_eq!(c.kind, ChangeKind::RelationAdded);
    assert_eq!(c.relation.as_deref(), Some("found_on"));
    assert_eq!(c.other.as_deref(), Some(HOST));
    assert!(c.key.unwrap().starts_with("finding:"));
    let c = PluginChange::of(
        &world,
        &GraphChange::ComponentSet {
            entity: port,
            component: CompName::new("plugin.x.y").unwrap(),
        },
    );
    assert_eq!(c.key.as_deref(), Some(PORT));
    assert_eq!(c.component.as_deref(), Some("plugin.x.y"));
    let mut world = world;
    let mut d = Commands::new();
    d.despawn(port);
    world.apply(d);
    let c = PluginChange::of(&world, &GraphChange::EntityRemoved(port));
    assert_eq!((c.kind, c.key), (ChangeKind::EntityRemoved, None));
}

#[test]
fn interest_matches_only_what_was_asked_for() {
    let bad = GraphInterest::new().component("Not A Name");
    assert!(Interest::resolve(&bad).is_err());
    let bad = GraphInterest::new().relation("nonsense");
    assert!(Interest::resolve(&bad).is_err());
    let interest = Interest::resolve(
        &GraphInterest::new()
            .component("finding")
            .relation("found_on"),
    )
    .unwrap();
    let (_, host, _, finding) = world();
    let comp = |name: &str| GraphChange::ComponentSet {
        entity: host,
        component: CompName::new(name).unwrap(),
    };
    assert!(interest.wants(&comp("finding")));
    assert!(!interest.wants(&comp("host")));
    assert!(interest.wants(&GraphChange::RelationAdded(Relation::new(
        finding,
        RelKind::FoundOn,
        host
    ))));
    assert!(!interest.wants(&GraphChange::EntityAdded(host)));
    let entities = Interest::resolve(&GraphInterest::new().entities()).unwrap();
    assert!(entities.wants(&GraphChange::EntityAdded(host)));
}
