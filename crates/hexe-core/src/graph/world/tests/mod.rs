//! Tests of the world core: shared helpers and the invariant checker the
//! unit and property tests use.

mod core;
mod keys;
mod merge;
mod props;
mod read;
mod regress;

use std::collections::HashSet;

use super::components::Seen;
use super::*;
use crate::assets::Proto;

/// A host key from an address or name.
fn hk(raw: &str) -> HostKey {
    HostKey::parse(raw).unwrap()
}

/// A method.
fn m(raw: &str) -> Method {
    Method::new(raw.as_bytes())
}

/// A normalised path.
fn p(raw: &str) -> EndpointPath {
    EndpointPath::new(raw.as_bytes()).unwrap()
}

/// A query parameter name.
fn q(raw: &str) -> ParamName {
    ParamName::new(ParamLocation::Query, raw.as_bytes()).unwrap()
}

/// A port number.
fn n(number: u16) -> std::num::NonZeroU16 {
    std::num::NonZeroU16::new(number).unwrap()
}

/// Applies one upsert and returns the entity (panics when it was refused).
fn up(world: &mut World, key: impl Into<KeySpec>) -> EntityId {
    let mut c = Commands::new();
    let h = c.upsert(key);
    let log = world.apply(c);
    assert!(log.rejected().is_empty(), "{:?}", log.rejected());
    log.entity(h).unwrap()
}

/// Upserts host → port → endpoint and returns the three entities.
fn site(world: &mut World, host: &str, port: u16, path: &str) -> (EntityId, EntityId, EntityId) {
    let mut c = Commands::new();
    let h = c.host(hk(host));
    let pt = c.port(h, Proto::Tcp, n(port));
    let e = c.endpoint(pt, m("GET"), p(path));
    let log = world.apply(c);
    assert!(log.rejected().is_empty(), "{:?}", log.rejected());
    (
        log.entity(h).unwrap(),
        log.entity(pt).unwrap(),
        log.entity(e).unwrap(),
    )
}

/// Runs one closure's commands.
fn run(world: &mut World, f: impl FnOnce(&mut Commands)) -> ChangeLog {
    let mut c = Commands::new();
    f(&mut c);
    world.apply(c)
}

/// The structural invariants every sequence of commands must keep.
fn check_invariants(world: &World) {
    let out: HashSet<Relation> = world.relations().iter(Dir::Out).collect();
    let inc: HashSet<Relation> = world.relations().iter(Dir::In).collect();
    assert_eq!(out, inc, "outgoing and incoming maps mirror each other");
    assert_eq!(out.len(), world.relations().len());
    for rel in &out {
        assert!(world.is_alive(rel.from), "relation source alive: {rel:?}");
        assert!(world.is_alive(rel.to), "relation target alive: {rel:?}");
        assert_ne!(rel.from, rel.to, "no self-relation");
        assert!(world
            .neighbors(rel.from, &rel.kind, Dir::Out)
            .contains(&rel.to));
        assert!(world
            .neighbors(rel.to, &rel.kind, Dir::In)
            .contains(&rel.from));
    }
    for (key, id) in world.key_index().iter() {
        assert!(world.is_alive(id), "key resolves to a live entity: {key:?}");
        assert!(world.keys_of(id).contains(key));
        if let Some(parent) = key.parent() {
            assert!(world.is_alive(*parent), "key parent alive: {key:?}");
            assert_eq!(world.kind_of(*parent), key.kind().parent_kind());
            assert!(world.key_index().children(*parent).contains(key));
        }
    }
    let mut live = 0;
    for id in world.entities() {
        live += 1;
        let keys = world.keys_of(id);
        assert!(!keys.is_empty(), "every entity has a key: {id:?}");
        for key in keys {
            assert_eq!(world.lookup(key), Some(id));
            assert_eq!(Some(key.kind()), world.kind_of(id), "one kind per entity");
        }
        let durable = world.durable_key(id).unwrap();
        assert_eq!(world.lookup_durable(&durable), Some(id));
        assert_eq!(durable.to_string().parse::<DurableKey>().unwrap(), durable);
    }
    assert_eq!(live, world.len());
    for (id, _) in world.iter::<Seen>() {
        assert!(world.is_alive(id));
    }
}
