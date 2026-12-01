//! Property tests: random command sequences never panic and keep the
//! world's invariants; key constructors and the key-text parser never panic
//! on arbitrary input.

use std::collections::HashSet;

use proptest::prelude::*;
use serde_json::json;

use super::super::components::{InScope, Seen, Tags};
use super::*;

/// One step of a random session. Small numbers pick among a few hosts,
/// ports, paths and names so that collisions (the interesting case) are
/// common; entity picks index everything seen so far, dead ids included.
#[derive(Debug, Clone)]
enum Op {
    Host(u8),
    Port(u8, u8),
    Endpoint(u8, u8),
    Param(u8, u8),
    Cred(u8),
    SetSeen(u8, i8),
    SetScope(u8),
    RemoveSeen(u8),
    SetDyn(u8, u8),
    RemoveDyn(u8),
    Relate(u8, u8, u8),
    Unrelate(u8, u8, u8),
    Alias(u8, u8),
    Merge(u8, u8),
    Despawn(u8),
    Flush,
}

fn op() -> impl Strategy<Value = Op> {
    let b = any::<u8>;
    prop_oneof![
        4 => b().prop_map(Op::Host),
        4 => (b(), b()).prop_map(|(a, x)| Op::Port(a, x)),
        4 => (b(), b()).prop_map(|(a, x)| Op::Endpoint(a, x)),
        4 => (b(), b()).prop_map(|(a, x)| Op::Param(a, x)),
        1 => b().prop_map(Op::Cred),
        2 => (b(), any::<i8>()).prop_map(|(a, x)| Op::SetSeen(a, x)),
        1 => b().prop_map(Op::SetScope),
        1 => b().prop_map(Op::RemoveSeen),
        1 => (b(), b()).prop_map(|(a, x)| Op::SetDyn(a, x)),
        1 => b().prop_map(Op::RemoveDyn),
        3 => (b(), b(), b()).prop_map(|(a, k, x)| Op::Relate(a, k, x)),
        1 => (b(), b(), b()).prop_map(|(a, k, x)| Op::Unrelate(a, k, x)),
        2 => (b(), b()).prop_map(|(a, x)| Op::Alias(a, x)),
        3 => (b(), b()).prop_map(|(a, x)| Op::Merge(a, x)),
        2 => b().prop_map(Op::Despawn),
        2 => Just(Op::Flush),
    ]
}

fn host_key(pick: u8) -> HostKey {
    match pick % 6 {
        i @ 0..=2 => hk(&format!("10.0.0.{i}")),
        i => hk(&format!("h{i}.test")),
    }
}

fn rel_kind(pick: u8) -> RelKind {
    match pick % 5 {
        0 => RelKind::Contains,
        1 => RelKind::FoundOn,
        2 => RelKind::AuthenticatesTo,
        3 => RelKind::Reflects,
        _ => RelKind::Plugin(RelName::new("plugin.prop.link").unwrap()),
    }
}

/// The targets a command may name: every id ever seen plus the handles of
/// the buffer being built.
struct Session {
    known: Vec<EntityId>,
    pending: Vec<Handle>,
}

impl Session {
    fn pick(&self, pick: u8) -> Option<Target> {
        let total = self.known.len() + self.pending.len();
        if total == 0 {
            return None;
        }
        let at = usize::from(pick) % total;
        Some(match self.known.get(at) {
            Some(id) => Target::Id(*id),
            None => Target::Handle(self.pending[at - self.known.len()]),
        })
    }
}

fn push(c: &mut Commands, s: &mut Session, op: &Op) {
    let note = CompName::new("plugin.prop.note").unwrap();
    match *op {
        Op::Host(h) => s.pending.push(c.host(host_key(h))),
        Op::Port(a, x) => {
            if let Some(t) = s.pick(a) {
                s.pending
                    .push(c.port(t, Proto::Tcp, n(u16::from(x % 3) + 1)));
            }
        }
        Op::Endpoint(a, x) => {
            if let Some(t) = s.pick(a) {
                s.pending
                    .push(c.endpoint(t, m("GET"), p(&format!("/p{}", x % 3))));
            }
        }
        Op::Param(a, x) => {
            if let Some(t) = s.pick(a) {
                let name = q(&format!("n{}", x % 4));
                s.pending.push(c.param(t, ParamLocation::Query, name));
            }
        }
        Op::Cred(x) => s
            .pending
            .push(c.upsert(KeySpec::credential(&format!("cred{}", x % 3)).unwrap())),
        Op::SetSeen(a, x) => {
            if let Some(t) = s.pick(a) {
                c.set(t, Seen::once(i64::from(x)));
                c.set(t, Tags::default());
            }
        }
        Op::SetScope(a) => {
            if let Some(t) = s.pick(a) {
                c.set(t, InScope);
            }
        }
        Op::RemoveSeen(a) => {
            if let Some(t) = s.pick(a) {
                c.remove::<Seen>(t);
            }
        }
        Op::SetDyn(a, x) => {
            if let Some(t) = s.pick(a) {
                c.set_dyn(t, note, json!({ "v": x % 3 }));
            }
        }
        Op::RemoveDyn(a) => {
            if let Some(t) = s.pick(a) {
                c.remove_dyn(t, note);
            }
        }
        Op::Relate(a, k, b) => {
            if let (Some(a), Some(b)) = (s.pick(a), s.pick(b)) {
                c.relate(a, rel_kind(k), b);
            }
        }
        Op::Unrelate(a, k, b) => {
            if let (Some(a), Some(b)) = (s.pick(a), s.pick(b)) {
                c.unrelate(a, rel_kind(k), b);
            }
        }
        Op::Alias(a, x) => {
            if let Some(t) = s.pick(a) {
                // Half host aliases, half child keys under another pick.
                match (x % 2, s.pick(x / 2)) {
                    (1, Some(parent)) => {
                        c.add_alias(t, KeySpec::port(parent, Proto::Tcp, 9).unwrap());
                    }
                    _ => c.add_alias(t, KeySpec::Host(host_key(x / 2))),
                }
            }
        }
        Op::Merge(a, b) => {
            if let (Some(a), Some(b)) = (s.pick(a), s.pick(b)) {
                c.merge(a, b);
            }
        }
        Op::Despawn(a) => {
            if let Some(t) = s.pick(a) {
                c.despawn(t);
            }
        }
        Op::Flush => {}
    }
}

/// What a subscriber can observe of a world: live entities, each one's
/// components with a value fingerprint, and the relations.
struct Snapshot {
    alive: HashSet<EntityId>,
    comps: std::collections::HashMap<(EntityId, CompName), String>,
    rels: HashSet<Relation>,
}

fn snapshot(world: &World) -> Snapshot {
    let mut comps = std::collections::HashMap::new();
    for id in world.entities() {
        for name in world.component_names(id) {
            let value = match name.as_str() {
                "seen" => format!("{:?}", world.get::<Seen>(id)),
                "tags" => format!("{:?}", world.get::<Tags>(id)),
                other => format!("{:?}", world.get_dyn(id, other)),
            };
            comps.insert((id, name), value);
        }
    }
    Snapshot {
        alive: world.entities().collect(),
        comps,
        rels: world.relations().iter(Dir::Out).collect(),
    }
}

/// Coalescing may drop or fold events but never hide a net change: every
/// difference between the two snapshots is reported by the log.
fn assert_log_complete(before: &Snapshot, after: &Snapshot, log: &ChangeLog) {
    let has = |change: &GraphChange| log.changes().contains(change);
    let gone: HashSet<EntityId> = log
        .removed()
        .chain(log.merged().map(|(from, _)| from))
        .collect();
    let added: HashSet<EntityId> = log.added().collect();
    for id in before.alive.difference(&after.alive) {
        assert!(gone.contains(id), "vanished silently: {id:?} in {log:?}");
    }
    for id in after.alive.difference(&before.alive) {
        assert!(added.contains(id), "appeared silently: {id:?} in {log:?}");
    }
    for ((id, name), value) in &after.comps {
        if before.comps.get(&(*id, name.clone())) != Some(value) {
            let set = GraphChange::ComponentSet {
                entity: *id,
                component: name.clone(),
            };
            assert!(has(&set), "unreported {set:?} in {log:?}");
        }
    }
    for (id, name) in before.comps.keys() {
        if after.alive.contains(id) && !after.comps.contains_key(&(*id, name.clone())) {
            let removed = GraphChange::ComponentRemoved {
                entity: *id,
                component: name.clone(),
            };
            assert!(has(&removed), "unreported {removed:?} in {log:?}");
        }
    }
    for rel in after.rels.difference(&before.rels) {
        let change = GraphChange::RelationAdded(rel.clone());
        assert!(has(&change), "unreported {change:?} in {log:?}");
    }
    for rel in before.rels.difference(&after.rels) {
        // A relation to an entity that is gone is implied by its removal.
        if after.alive.contains(&rel.from) && after.alive.contains(&rel.to) {
            let change = GraphChange::RelationRemoved(rel.clone());
            assert!(has(&change), "unreported {change:?} in {log:?}");
        }
    }
    // Every merge names a survivor or another merged-away entity.
    for (_, into) in log.merged() {
        assert!(after.alive.contains(&into) || gone.contains(&into));
    }
}

fn flush(world: &mut World, c: &mut Commands, s: &mut Session) {
    let before = world.version();
    let snap = snapshot(world);
    let log = world.apply(std::mem::take(c));
    assert_log_complete(&snap, &snapshot(world), &log);
    assert_eq!(world.version(), before + u64::from(log.changed()));
    assert_eq!(log.version(), world.version());
    if !log.changed() {
        assert!(log.changes().is_empty());
    }
    for handle in s.pending.drain(..) {
        if let Some(id) = log.entity(handle) {
            if !s.known.contains(&id) {
                s.known.push(id);
            }
        }
    }
    // What the log says is alive is alive; what it says is gone is gone.
    for id in log.added() {
        assert!(world.is_alive(id));
    }
    for id in log.removed().chain(log.merged().map(|(from, _)| from)) {
        assert!(!world.is_alive(id));
    }
    for change in log.changes() {
        match change {
            GraphChange::ComponentSet { entity, component } => {
                assert!(world.has_named(*entity, component.as_str()), "{change:?}");
            }
            GraphChange::ComponentRemoved { entity, component } => {
                assert!(world.is_alive(*entity));
                assert!(!world.has_named(*entity, component.as_str()), "{change:?}");
            }
            GraphChange::RelationAdded(rel) => {
                assert!(world.relations().contains(rel), "{change:?}");
            }
            GraphChange::RelationRemoved(rel) => {
                assert!(!world.relations().contains(rel), "{change:?}");
            }
            _ => {}
        }
    }
    check_invariants(world);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Random command sequences never panic and keep the invariants: every
    /// relation endpoint is alive, the outgoing and incoming maps mirror
    /// each other, every key resolves to a live entity.
    #[test]
    fn random_commands_keep_the_invariants(ops in prop::collection::vec(op(), 0..120)) {
        let caps = WorldCaps { endpoints_per_port: 2, params_per_endpoint: 3, ..WorldCaps::default() };
        let mut world = World::with_caps(caps);
        let mut session = Session { known: Vec::new(), pending: Vec::new() };
        let mut commands = Commands::new();
        for op in &ops {
            if matches!(op, Op::Flush) {
                flush(&mut world, &mut commands, &mut session);
            } else {
                push(&mut commands, &mut session, op);
            }
        }
        flush(&mut world, &mut commands, &mut session);
        // Tearing everything down leaves an empty, consistent world.
        let all: Vec<EntityId> = world.entities().collect();
        let mut teardown = Commands::new();
        for id in all {
            teardown.despawn(id);
        }
        world.apply(teardown);
        prop_assert!(world.is_empty());
        prop_assert!(world.relations().is_empty());
        prop_assert!(world.key_index().is_empty());
        check_invariants(&world);
    }

    /// Key constructors take any bytes without panicking, and what they
    /// accept survives the durable text form.
    #[test]
    fn key_parts_never_panic_and_round_trip(
        host in ".{0,40}",
        method in prop::collection::vec(any::<u8>(), 0..24),
        path in prop::collection::vec(any::<u8>(), 0..64),
        name in prop::collection::vec(any::<u8>(), 0..48),
        location in 0usize..6,
        port in any::<u16>(),
    ) {
        let location = ParamLocation::ALL[location];
        let method = Method::new(&method);
        let path = EndpointPath::new(&path);
        let name = ParamName::new(location, &name);
        let host = HostKey::parse(&host);
        // Short input is never refused, except a path whose normal form is
        // not a fixed point (nested escapes).
        prop_assert!(name.is_ok());
        prop_assert!(matches!(path, Ok(_) | Err(KeyError::UnstablePath)), "{:?}", path);
        let (Ok(host), Ok(path), Ok(name)) = (host, path, name) else {
            return Ok(());
        };
        prop_assert_eq!(&EndpointPath::from_canonical(path.as_str()), &Ok(path.clone()));
        // A key is a fixed point: its text, read as a raw path again (escapes
        // undone), names the same endpoint.
        if !path.as_str().contains('\\') {
            prop_assert_eq!(&EndpointPath::new(path.as_str().as_bytes()), &Ok(path.clone()));
        }
        let Ok(port) = DurableKey::host(host).port(Proto::Udp, port) else {
            prop_assert_eq!(port, 0);
            return Ok(());
        };
        let key = port.endpoint(method, path).unwrap().param(location, name).unwrap();
        let text = key.to_string();
        prop_assert_eq!(text.parse::<DurableKey>(), Ok(key.clone()), "{}", text);
        let parent = key.parent().unwrap();
        prop_assert_eq!(parent.to_string().parse::<DurableKey>(), Ok(parent.clone()));
    }

    /// Escape-heavy paths: an accepted path is a fixed point (re-reading
    /// its text gives the same key) and its durable text round-trips; a
    /// refused one is refused only as unstable.
    #[test]
    fn path_keys_are_fixed_points(raw in "[/%.\\\\a-fA-F0-9;~_-]{0,24}") {
        match EndpointPath::new(raw.as_bytes()) {
            Ok(path) => {
                prop_assert_eq!(&EndpointPath::new(path.as_str().as_bytes()), &Ok(path.clone()));
                prop_assert_eq!(&EndpointPath::from_canonical(path.as_str()), &Ok(path.clone()));
                let key = DurableKey::host(hk("10.0.0.5"))
                    .port(Proto::Tcp, 80)
                    .and_then(|k| k.endpoint(m("GET"), path.clone()))
                    .unwrap();
                prop_assert_eq!(key.to_string().parse::<DurableKey>(), Ok(key));
            }
            Err(e) => prop_assert_eq!(e, KeyError::UnstablePath),
        }
        // Text the parser accepts is exactly what `new` writes.
        if let Ok(path) = EndpointPath::from_canonical(&raw) {
            prop_assert_eq!(path.as_str(), raw.as_str());
            if !raw.contains('\\') {
                prop_assert_eq!(EndpointPath::new(raw.as_bytes()), Ok(path));
            }
        }
    }

    /// The parser takes any text without panicking; whatever it accepts is
    /// already canonical.
    #[test]
    fn key_text_parser_never_panics(
        prefix in prop::sample::select(vec!["host:", "port:", "endpoint:", "param:", "cred:", "finding:", "plugin:", ""]),
        body in ".{0,60}",
        tail in "(ip:10\\.0\\.0\\.5|name:a\\.test)?(/tcp/[0-9]{1,5})?(/GET /[a-z./%\\\\x0-9]{0,12})?(\\?query:[ -~]{0,8})?",
    ) {
        for text in [format!("{prefix}{body}"), format!("{prefix}{tail}"), format!("{prefix}{tail}{body}")] {
            if let Ok(key) = text.parse::<DurableKey>() {
                prop_assert_eq!(key.to_string(), text);
            }
        }
    }
}
