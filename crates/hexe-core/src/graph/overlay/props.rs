//! Review tests (EG3 QA): the set/absorb split of `Tags`/`Note`, a stale
//! shadow after a merge into a name-keyed host, the store's version guard,
//! values over a cap saved so they read back, and a property test over
//! random change logs: rows this build must not touch never change, and
//! what is on disk always reloads to exactly the world's saved state.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU16;

use proptest::prelude::*;
use serde_json::{json, Value};

use super::*;
use crate::assets::Proto;
use crate::graph::world::components::{Note, Tags, MAX_NOTE_BYTES, MAX_TAGS};
use crate::graph::world::{
    ChangeLog, Commands, CompName, EntityId, EntityKey, HostKey, PersistRegistry, RelKind, RelName,
    World,
};

fn tags(list: &[&str]) -> Tags {
    Tags {
        tags: list.iter().map(|t| (*t).to_owned()).collect(),
    }
}

fn hk(text: &str) -> HostKey {
    HostKey::parse(text).unwrap()
}

fn link() -> RelKind {
    RelKind::Plugin(RelName::new("plugin.demo.link").unwrap())
}

/// A world, its tracker and an in-memory store, driven like the world task.
struct Mem {
    world: World,
    tracker: Tracker,
    store: GraphOverlayStore,
}

impl Mem {
    async fn new() -> Self {
        Self {
            world: World::new(),
            tracker: Tracker::new(PersistRegistry::builtin()),
            store: GraphOverlayStore::open_in_memory().await.unwrap(),
        }
    }

    /// One round of the world task: apply, observe, attach, finish, write.
    /// Returns the writes too.
    async fn run(&mut self, commands: Commands) -> (ChangeLog, Vec<WriteOp>) {
        let log = self.world.apply(commands);
        let mut ops = Vec::new();
        if self.tracker.wants(&log) {
            let attach = self.tracker.observe(&self.world, &log);
            let alog = attach.map(|c| self.world.apply(c));
            ops = self.tracker.finish(&self.world, alog.as_ref());
            self.store.apply(ops.clone()).await.unwrap();
        }
        (log, ops)
    }

    async fn load(&mut self) -> Vec<WriteOp> {
        let loaded = self.store.load(Limits::default()).await.unwrap();
        self.tracker = Tracker::new(PersistRegistry::builtin());
        let attach = self.tracker.install(&self.world, loaded);
        let log = attach.map(|c| self.world.apply(c));
        let ops = self.tracker.finish(&self.world, log.as_ref());
        self.store.apply(ops.clone()).await.unwrap();
        ops
    }

    async fn host(&mut self, text: &str) -> EntityId {
        let mut c = Commands::new();
        let h = c.host(hk(text));
        let (log, _) = self.run(c).await;
        log.entity(h).unwrap()
    }

    async fn rows(&self) -> Vec<StoredComponent> {
        self.store.load(Limits::default()).await.unwrap().components
    }
}

// ---- 3a: `set` replaces, an entity merge combines ------------------------------

#[tokio::test]
async fn a_set_replaces_a_note_and_tags_and_an_entity_merge_keeps_both() {
    let mut m = Mem::new().await;
    let a = m.host("10.0.0.5").await;
    let mut c = Commands::new();
    c.set(a, Note::new("first"));
    c.set(a, tags(&["x", "y"]));
    m.run(c).await;
    let mut c = Commands::new();
    c.set(a, Note::new("second"));
    c.set(a, tags(&["y"]));
    m.run(c).await;
    assert_eq!(
        m.world.get::<Note>(a).unwrap().text,
        "second",
        "an edit replaces"
    );
    assert_eq!(
        m.world.get::<Tags>(a),
        Some(&tags(&["y"])),
        "a tag can be taken off"
    );
    let rows = m.rows().await;
    assert_eq!(rows.len(), 2);
    assert!(rows
        .iter()
        .any(|r| r.component == "note" && r.value.as_deref() == Some(r#"{"text":"second"}"#)));

    // Two noted, tagged hosts turn out to be one: both notes, every tag.
    let b = m.host("shop.example").await;
    let mut c = Commands::new();
    c.set(b, Note::new("from the name"));
    c.set(b, tags(&["z"]));
    m.run(c).await;
    let mut c = Commands::new();
    c.merge(b, a);
    m.run(c).await;
    assert_eq!(
        m.world.get::<Note>(a).unwrap().text,
        "second\nfrom the name"
    );
    assert_eq!(m.world.get::<Tags>(a), Some(&tags(&["y", "z"])));
    // Saved once under the survivor's key; the merged-away rows are gone.
    let rows = m.rows().await;
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(rows.iter().all(|r| r.key == "host:ip:10.0.0.5"));
}

#[tokio::test]
async fn values_over_a_cap_are_saved_so_they_read_back() {
    let mut m = Mem::new().await;
    let a = m.host("10.0.0.5").await;
    let many: Vec<String> = (0..MAX_TAGS + 10).map(|i| format!("t{i:04}")).collect();
    let mut over = Tags {
        tags: many.iter().cloned().collect(),
    };
    over.tags.insert("l".repeat(1000));
    let mut c = Commands::new();
    c.set(a, over);
    // Built without `Note::new`, so nothing cut it.
    c.set(
        a,
        Note {
            text: "n".repeat(MAX_NOTE_BYTES + 5),
        },
    );
    m.run(c).await;

    // A new session reads both rows (neither is frozen) within the caps.
    m.world = World::new();
    m.load().await;
    let a = m.host("10.0.0.5").await;
    assert_eq!(m.tracker.stats().frozen, 0);
    assert_eq!(m.world.get::<Tags>(a).unwrap().tags.len(), MAX_TAGS);
    assert_eq!(m.world.get::<Note>(a).unwrap().text.len(), MAX_NOTE_BYTES);
    // So the next edit is saved, not refused.
    let mut c = Commands::new();
    c.set(a, tags(&["later"]));
    m.run(c).await;
    assert_eq!(m.tracker.stats().suppressed, 0);
    assert!(m
        .rows()
        .await
        .iter()
        .any(|r| r.value.as_deref() == Some(r#"{"tags":["later"]}"#)));
}

// ---- 3b: a merge into the name-keyed host --------------------------------------

/// The address-keyed host is merged INTO the name-keyed one, so the merged-away
/// key becomes the survivor's primary key and the survivor's value is written
/// over the loser's row. A rebuild must not bring the loser's value back.
#[tokio::test]
async fn a_shadow_overwritten_under_the_new_primary_key_never_comes_back() {
    let mut m = Mem::new().await;
    let ip = m.host("10.0.0.5").await;
    let named = m.host("shop.example").await;
    let both = CompName::new("plugin.demo.both").unwrap();
    let mut c = Commands::new();
    c.set_dyn(ip, both.clone(), json!("merged away"));
    c.set_dyn(named, both.clone(), json!("survivor"));
    m.run(c).await;
    let mut c = Commands::new();
    c.merge(ip, named);
    m.run(c).await;
    assert_eq!(
        m.world.durable_key(named).unwrap().to_string(),
        "host:ip:10.0.0.5"
    );
    assert_eq!(
        m.world.get_dyn(named, "plugin.demo.both"),
        Some(&json!("survivor"))
    );
    let rows = m.rows().await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].value.as_deref(), Some(r#""survivor""#));

    // A rebuild (same session) and a reopen agree with the world.
    for reopen in [false, true] {
        m.world = World::new();
        if reopen {
            m.load().await;
        } else {
            m.tracker.reset();
        }
        let mut c = Commands::new();
        let h = c.host(hk("10.0.0.5"));
        c.add_alias(h, EntityKey::Host(hk("shop.example")));
        let (log, ops) = m.run(c).await;
        let h = log.entity(h).unwrap();
        assert_eq!(
            m.world.get_dyn(h, "plugin.demo.both"),
            Some(&json!("survivor"))
        );
        assert!(ops.is_empty(), "loading wrote {ops:?}");
    }
}

// ---- the store's version guard ---------------------------------------------------

#[tokio::test]
async fn a_put_never_replaces_a_newer_or_odd_version() {
    let store = GraphOverlayStore::open_in_memory().await.unwrap();
    store
        .apply(vec![WriteOp::PutComponent {
            key: "host:ip:10.0.0.5".into(),
            component: "tags".into(),
            version: 9,
            value: "future".into(),
        }])
        .await
        .unwrap();
    store
        .put_component("host:ip:10.0.0.5", "tags", 1, "{}")
        .await
        .unwrap();
    let rows = store.load(Limits::default()).await.unwrap().components;
    assert_eq!(rows[0].version, 9);
    assert_eq!(rows[0].value.as_deref(), Some("future"));
    // An equal or older version is replaced as before.
    store
        .put_component("host:ip:10.0.0.6", "tags", 1, "{}")
        .await
        .unwrap();
    store
        .put_component("host:ip:10.0.0.6", "tags", 1, r#"{"tags":[]}"#)
        .await
        .unwrap();
    let rows = store.load(Limits::default()).await.unwrap().components;
    assert_eq!(rows[1].value.as_deref(), Some(r#"{"tags":[]}"#));
}

// ---- the property test -------------------------------------------------------------

const HOSTS: [&str; 4] = ["10.0.0.1", "10.0.0.2", "a.test", "b.test"];
const DYN: [&str; 2] = ["plugin.p.k0", "plugin.p.k1"];
/// The dynamic names ops write: [`DYN`] and the two seeded frozen names, which
/// a set or remove must never write over or delete (and which are left out
/// of the saved-state comparison: such a value lives in memory only).
const DYN_OPS: [&str; 4] = [
    "plugin.p.k0",
    "plugin.p.k1",
    "plugin.frozen.bad",
    "plugin.frozen.new",
];
const TAGS: [&str; 3] = ["t0", "t1", "t2"];

/// Rows seeded before the first load that no op may ever change: an unknown
/// component, a newer version, bad JSON, an invalid key, an unknown relation
/// kind, and a row whose entity never appears.
fn seeded() -> Vec<WriteOp> {
    let put = |key: &str, component: &str, version: u32, value: &str| WriteOp::PutComponent {
        key: key.into(),
        component: component.into(),
        version,
        value: value.into(),
    };
    vec![
        put("host:ip:10.0.0.1", "zzz.future", 1, r#"{"a":1}"#),
        put("host:ip:10.0.0.2", "plugin.frozen.new", 99, "1"),
        put("host:name:a.test", "plugin.frozen.bad", 1, "{not json"),
        put("host:ip:192.0.2.99", "tags", 99, "x"),
        put("not a key", "tags", 1, "{}"),
        put("host:name:never.test", "tags", 1, r#"{"tags":["p"]}"#),
        WriteOp::PutRelation {
            from: "host:ip:10.0.0.1".into(),
            kind: "found_on".into(),
            to: "host:ip:10.0.0.2".into(),
        },
    ]
}

fn is_seeded(key: &str, component: &str) -> bool {
    seeded().iter().any(|op| {
        matches!(op, WriteOp::PutComponent { key: k, component: c, .. } if k == key && c == component)
    })
}

#[derive(Debug, Clone)]
enum Op {
    /// Upsert host `i`.
    Host(u8),
    /// Upsert port 443 under host `i`.
    Port(u8),
    /// Give address host `i` (0..2) the name `j` (2..4) as an alias.
    Alias(u8, u8),
    /// Merge host `a` into host `b` (their ports merge with them).
    Merge(u8, u8),
    Despawn(u8),
    SetTags(u8, u8),
    RemoveTags(u8),
    SetNote(u8, u8),
    RemoveNote(u8),
    SetDyn(u8, u8, u8),
    RemoveDyn(u8, u8),
    Relate(u8, u8),
    Unrelate(u8, u8),
    Rebuild,
    /// Set then remove (two batches) a seeded frozen dynamic name.
    Poke(u8, u8),
    Reopen,
}

fn op() -> impl Strategy<Value = Op> {
    // Targets 0..4 are the hosts, 4..8 their port 443.
    let t = 0u8..8;
    prop_oneof![
        3 => (0u8..4).prop_map(Op::Host),
        2 => (0u8..4).prop_map(Op::Port),
        2 => ((0u8..2), (2u8..4)).prop_map(|(i, j)| Op::Alias(i, j)),
        2 => ((0u8..4), (0u8..4)).prop_map(|(a, b)| Op::Merge(a, b)),
        1 => t.clone().prop_map(Op::Despawn),
        3 => (t.clone(), 0u8..8).prop_map(|(t, m)| Op::SetTags(t, m)),
        1 => t.clone().prop_map(Op::RemoveTags),
        3 => (t.clone(), 0u8..4).prop_map(|(t, n)| Op::SetNote(t, n)),
        1 => t.clone().prop_map(Op::RemoveNote),
        3 => (t.clone(), 0u8..4, 0u8..3).prop_map(|(t, k, v)| Op::SetDyn(t, k, v)),
        1 => (t.clone(), 0u8..4).prop_map(|(t, k)| Op::RemoveDyn(t, k)),
        2 => (t.clone(), t.clone()).prop_map(|(a, b)| Op::Relate(a, b)),
        1 => (t.clone(), t).prop_map(|(a, b)| Op::Unrelate(a, b)),
        1 => Just(Op::Rebuild),
        2 => ((0u8..8), (0u8..2)).prop_map(|(t, k)| Op::Poke(t, k)),
        1 => Just(Op::Reopen),
    ]
}

fn target(world: &World, t: u8) -> Option<EntityId> {
    let host = world.lookup(&EntityKey::Host(hk(HOSTS[usize::from(t % 4)])))?;
    if t < 4 {
        Some(host)
    } else {
        world.lookup(&EntityKey::port(host, Proto::Tcp, 443).ok()?)
    }
}

/// The structural commands of `op` (what the stores would rebuild), or
/// `None` for a data op.
fn structure(world: &World, op: &Op) -> Option<Commands> {
    let mut c = Commands::new();
    match *op {
        Op::Host(i) => {
            c.host(hk(HOSTS[usize::from(i)]));
        }
        Op::Port(i) => {
            let h = c.host(hk(HOSTS[usize::from(i)]));
            c.port(h, Proto::Tcp, NonZeroU16::new(443)?);
        }
        Op::Alias(i, j) => {
            let h = target(world, i)?;
            c.add_alias(h, EntityKey::Host(hk(HOSTS[usize::from(j)])));
        }
        Op::Merge(a, b) => {
            let (a, b) = (target(world, a)?, target(world, b)?);
            if a == b {
                return None;
            }
            c.merge(a, b);
        }
        Op::Despawn(t) => c.despawn(target(world, t)?),
        _ => return None,
    }
    Some(c)
}

fn data(world: &World, op: &Op) -> Option<Commands> {
    let mut c = Commands::new();
    match *op {
        Op::SetTags(t, mask) => {
            let list: Vec<&str> = (0..3)
                .filter(|b| mask & (1 << b) != 0)
                .map(|b| TAGS[b])
                .collect();
            c.set(target(world, t)?, tags(&list));
        }
        Op::RemoveTags(t) => c.remove::<Tags>(target(world, t)?),
        Op::SetNote(t, n) => c.set(target(world, t)?, Note::new(&format!("note {n}"))),
        Op::RemoveNote(t) => c.remove::<Note>(target(world, t)?),
        Op::SetDyn(t, k, v) => c.set_dyn(
            target(world, t)?,
            CompName::new(DYN_OPS[usize::from(k)]).ok()?,
            json!({ "v": v }),
        ),
        Op::RemoveDyn(t, k) => c.remove_dyn(
            target(world, t)?,
            CompName::new(DYN_OPS[usize::from(k)]).ok()?,
        ),
        Op::Relate(a, b) => {
            let (a, b) = (target(world, a)?, target(world, b)?);
            if a == b {
                return None;
            }
            c.relate(a, link(), b);
        }
        Op::Unrelate(a, b) => c.unrelate(target(world, a)?, link(), target(world, b)?),
        _ => return None,
    }
    Some(c)
}

type Saved = BTreeMap<String, (Option<Tags>, Option<Note>, BTreeMap<String, Value>)>;

/// Everything the overlay saves, as the world holds it, by primary key.
fn saved(world: &World) -> (Saved, BTreeSet<(String, String)>) {
    let mut out = Saved::new();
    let mut rels = BTreeSet::new();
    let ids: BTreeSet<EntityId> = (0..8).filter_map(|t| target(world, t)).collect();
    for id in &ids {
        let Some(key) = world.durable_key(*id) else {
            continue;
        };
        let dynamic = DYN
            .iter()
            .filter_map(|name| Some(((*name).to_owned(), world.get_dyn(*id, name)?.clone())))
            .collect();
        out.insert(
            key.to_string(),
            (
                world.get::<Tags>(*id).cloned(),
                world.get::<Note>(*id).cloned(),
                dynamic,
            ),
        );
        for to in world.neighbors(*id, &link(), crate::graph::world::Dir::Out) {
            if let (Some(f), Some(t)) = (world.durable_key(*id), world.durable_key(*to)) {
                rels.insert((f.to_string(), t.to_string()));
            }
        }
    }
    (out, rels)
}

/// The world's derived shape: each host's keys (sorted) and whether it has
/// port 443. What a rebuild or the next session's stores would produce.
type Shape = Vec<(Vec<HostKey>, bool)>;

fn shape(world: &World) -> Shape {
    let hosts: BTreeSet<EntityId> = (0..4).filter_map(|t| target(world, t)).collect();
    let mut out: Shape = hosts
        .into_iter()
        .map(|host| {
            let mut keys: Vec<HostKey> = world
                .keys_of(host)
                .iter()
                .filter_map(|key| match key {
                    EntityKey::Host(key) => Some(key.clone()),
                    _ => None,
                })
                .collect();
            keys.sort();
            let port = EntityKey::port(host, Proto::Tcp, 443)
                .ok()
                .and_then(|key| world.lookup(&key))
                .is_some();
            (keys, port)
        })
        .collect();
    out.sort();
    out
}

/// Builds `shape` straight into its final form (every name already an
/// alias, nothing merged) through the tracker, one host per batch. Returns
/// what that would write.
async fn build(m: &mut Mem, shape: &Shape, write: bool) -> Result<Vec<WriteOp>, TestCaseError> {
    let mut written = Vec::new();
    for (keys, port) in shape {
        let mut c = Commands::new();
        let mut handle = None;
        for key in keys {
            match handle {
                None => handle = Some(c.host(key.clone())),
                Some(h) => c.add_alias(h, EntityKey::Host(key.clone())),
            }
        }
        let Some(h) = handle else { continue };
        if *port {
            c.port(h, Proto::Tcp, NonZeroU16::new(443).unwrap());
        }
        let log = m.world.apply(c);
        prop_assert!(log.rejected().is_empty(), "{:?}", log.rejected());
        if m.tracker.wants(&log) {
            let attach = m.tracker.observe(&m.world, &log);
            let alog = attach.map(|c| m.world.apply(c));
            let ops = m.tracker.finish(&m.world, alog.as_ref());
            if write {
                m.store.apply(ops.clone()).await.unwrap();
            }
            written.extend(ops);
        }
    }
    Ok(written)
}

async fn check(m: &Mem, seeds: &[StoredComponent]) -> Result<(), TestCaseError> {
    // 1. The rows this build must not touch are byte for byte as seeded.
    let loaded = m.store.load(Limits::default()).await.unwrap();
    for seed in seeds {
        prop_assert!(
            loaded.components.contains(seed),
            "seed changed or gone: {seed:?}"
        );
    }
    prop_assert!(loaded.relations.iter().any(|r| r.kind == "found_on"));
    // 2. What is on disk reloads, in a new session whose stores build the
    //    same hosts, to exactly the world's saved state; the check writes
    //    nothing to the file it checks.
    let mut next = Mem {
        world: World::new(),
        tracker: Tracker::new(PersistRegistry::builtin()),
        store: m.store.clone(),
    };
    prop_assert!(next.tracker.install(&next.world, loaded).is_none());
    build(&mut next, &shape(&m.world), false).await?;
    prop_assert_eq!(saved(&next.world), saved(&m.world));
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, ..ProptestConfig::default() })]

    /// Random change logs (structure, data, merges, despawns, rebuilds,
    /// reopens) over a few hosts and their ports: no seeded row (unknown,
    /// newer, unreadable, invalid key, waiting for an entity) is ever
    /// changed or deleted, and the file always reloads to the world's
    /// saved state.
    #[test]
    fn random_change_logs_keep_the_file_and_the_world_in_step(ops in proptest::collection::vec(op(), 1..40)) {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let mut m = Mem::new().await;
            m.store.apply(seeded()).await.unwrap();
            let seeds: Vec<StoredComponent> = m
                .store
                .load(Limits::default())
                .await
                .unwrap()
                .components
                .into_iter()
                .filter(|r| is_seeded(&r.key, &r.component))
                .collect();
            prop_assert_eq!(seeds.len(), 6);
            prop_assert!(m.load().await.is_empty());
            for op in &ops {
                match op {
                    Op::Poke(t, k) => {
                        // Set, then remove, a seeded frozen name on `t`.
                        for remove in [false, true] {
                            let Some(id) = target(&m.world, *t) else { break };
                            let name = CompName::new(DYN_OPS[2 + usize::from(*k)]).unwrap();
                            let mut c = Commands::new();
                            if remove {
                                c.remove_dyn(id, name);
                            } else {
                                c.set_dyn(id, name, json!("poke"));
                            }
                            m.run(c).await;
                        }
                    }
                    Op::Rebuild | Op::Reopen => {
                        let before = saved(&m.world);
                        let built = shape(&m.world);
                        m.world = World::new();
                        if matches!(op, Op::Reopen) {
                            prop_assert!(m.load().await.is_empty(), "a load wrote");
                        } else {
                            m.tracker.reset();
                        }
                        build(&mut m, &built, true).await?;
                        prop_assert_eq!(saved(&m.world), before, "a rebuild changed a value");
                    }
                    _ => {
                        if let Some(c) = structure(&m.world, op) {
                            m.run(c).await;
                        } else if let Some(c) = data(&m.world, op) {
                            m.run(c).await;
                        }
                    }
                }
                check(&m, &seeds).await?;
            }
            Ok(())
        })?;
    }
}

// ---- rows the tracker has not read (a load a cap cut short, a dropped waiter) ----

type RowTuple = (String, String, i64, Option<String>);
type RowSet = BTreeSet<RowTuple>;

fn as_set(rows: Vec<StoredComponent>) -> RowSet {
    rows.into_iter()
        .map(|r| (r.key, r.component, r.version, r.value))
        .collect()
}

fn op_row(op: &WriteOp) -> Option<(&str, &str)> {
    match op {
        WriteOp::ReadFirst { op, .. } => op_row(op),
        WriteOp::PutComponent { key, component, .. }
        | WriteOp::DeleteComponent { key, component } => Some((key, component)),
        _ => None,
    }
}

fn put_of(op: &WriteOp) -> Option<RowTuple> {
    match op {
        WriteOp::ReadFirst { op, .. } => put_of(op),
        WriteOp::PutComponent {
            key,
            component,
            version,
            value,
        } => Some((
            key.clone(),
            component.clone(),
            i64::from(*version),
            Some(value.clone()),
        )),
        _ => None,
    }
}

/// A world, a tracker that knows only part of the file, and the store,
/// driven like the engine's world task and overlay writer. It audits every
/// transaction: a row that was on disk and is changed or gone afterwards
/// must be one the tracker has read (at load or late) or wrote itself.
struct Part {
    world: World,
    tracker: Tracker,
    store: GraphOverlayStore,
    limits: Limits,
    pending_max: usize,
    /// Rows the session's tracker has read or written.
    known: RowSet,
    /// Rows a read-first write handed back that were not known.
    late: Vec<StoredComponent>,
    /// What went wrong, for the property test.
    broken: Option<String>,
}

impl Part {
    async fn new(limits: Limits, pending_max: usize) -> Self {
        Self {
            world: World::new(),
            tracker: Tracker::with_pending_max(PersistRegistry::builtin(), pending_max),
            store: GraphOverlayStore::open_in_memory().await.unwrap(),
            limits,
            pending_max,
            known: RowSet::new(),
            late: Vec::new(),
            broken: None,
        }
    }

    async fn disk(&self) -> RowSet {
        as_set(self.store.load(Limits::default()).await.unwrap().components)
    }

    fn fail(&mut self, why: String) {
        self.broken.get_or_insert(why);
    }

    /// The writer's part: one transaction, late rows read and the write
    /// made again until it goes through.
    async fn write(&mut self, mut ops: Vec<WriteOp>) {
        for _ in 0..64 {
            let before = self.disk().await;
            match self
                .store
                .apply_read_first(ops.clone(), self.limits.value_bytes)
                .await
                .unwrap()
            {
                Applied::Done(_) => {
                    let after = self.disk().await;
                    for row in before.difference(&after) {
                        if !self.known.contains(row) {
                            self.fail(format!("an unread row was changed or deleted: {row:?}"));
                        }
                    }
                    self.known.extend(ops.iter().filter_map(put_of));
                    return;
                }
                Applied::Unread(rows) => {
                    if self.disk().await != before {
                        self.fail("a rolled-back batch wrote".to_owned());
                    }
                    if !self.tracker.partial() {
                        self.fail("a fully loaded tracker read a row late".to_owned());
                    }
                    ops.retain(|op| {
                        op_row(op).is_none_or(|(key, component)| {
                            !rows
                                .iter()
                                .any(|r| r.key == key && r.component == component)
                        })
                    });
                    let mut fresh = Vec::new();
                    for row in &rows {
                        let first = self.known.insert((
                            row.key.clone(),
                            row.component.clone(),
                            row.version,
                            row.value.clone(),
                        ));
                        if first {
                            fresh.push(row.clone());
                        }
                    }
                    let attach = self.tracker.read_late(&self.world, rows);
                    let log = attach.map(|c| self.world.apply(c));
                    ops.extend(self.tracker.finish(&self.world, log.as_ref()));
                    self.combined(&fresh);
                    self.late.extend(fresh);
                }
            }
        }
        self.fail("the write never went through".to_owned());
    }

    /// A typed row read late is part of its entity's value from then on.
    fn combined(&mut self, rows: &[StoredComponent]) {
        for row in rows {
            let (Ok(key), Some(value)) = (row.key.parse(), row.value.as_deref()) else {
                continue;
            };
            let Some(entity) = self.world.lookup_durable(&key) else {
                continue;
            };
            if row.version != 1 {
                continue;
            }
            let ok = match row.component.as_str() {
                "tags" => serde_json::from_str::<Tags>(value).map_or(true, |t| {
                    self.world
                        .get::<Tags>(entity)
                        .is_some_and(|have| t.tags.is_subset(&have.tags))
                }),
                "note" => serde_json::from_str::<Note>(value).map_or(true, |n| {
                    self.world
                        .get::<Note>(entity)
                        .is_some_and(|have| have.text.contains(&n.text))
                }),
                _ => true,
            };
            if !ok {
                self.fail(format!("a late row was not combined: {row:?}"));
            }
        }
    }

    async fn run(&mut self, commands: Commands) -> ChangeLog {
        let log = self.world.apply(commands);
        if self.tracker.wants(&log) {
            let attach = self.tracker.observe(&self.world, &log);
            let alog = attach.map(|c| self.world.apply(c));
            let ops = self.tracker.finish(&self.world, alog.as_ref());
            self.write(ops).await;
        }
        log
    }

    /// A new session over the same file (the world is the caller's).
    async fn load(&mut self) {
        let loaded = self.store.load(self.limits).await.unwrap();
        self.known = as_set(loaded.components.clone());
        self.late.clear();
        self.tracker = Tracker::with_pending_max(PersistRegistry::builtin(), self.pending_max);
        let attach = self.tracker.install(&self.world, loaded);
        let log = attach.map(|c| self.world.apply(c));
        let ops = self.tracker.finish(&self.world, log.as_ref());
        self.write(ops).await;
    }

    async fn host(&mut self, text: &str) -> EntityId {
        let mut c = Commands::new();
        let h = c.host(hk(text));
        let log = self.run(c).await;
        log.entity(h).unwrap()
    }

    /// True when the file holds the world's value of `component` on `id`:
    /// in the rows stored under any key of that entity (a row under an
    /// alias key is only moved to the primary key by the next write). Also
    /// true when one of those rows is one this build cannot read, which
    /// keeps a new value in memory only.
    async fn holds(&self, id: EntityId, component: &str) -> bool {
        let rows: Vec<RowTuple> = self
            .disk()
            .await
            .into_iter()
            .filter(|row| {
                row.1 == component
                    && row
                        .0
                        .parse()
                        .is_ok_and(|key| self.world.lookup_durable(&key) == Some(id))
            })
            .collect();
        if rows.iter().any(untouchable) {
            return true;
        }
        let values = || rows.iter().filter_map(|row| row.3.as_deref());
        match component {
            "tags" => {
                let stored: BTreeSet<String> = values()
                    .filter_map(|v| serde_json::from_str::<Tags>(v).ok())
                    .flat_map(|t| t.tags)
                    .collect();
                self.world
                    .get::<Tags>(id)
                    .is_some_and(|have| have.tags.is_subset(&stored))
            }
            "note" => {
                let stored: Vec<Note> = values()
                    .filter_map(|v| serde_json::from_str::<Note>(v).ok())
                    .collect();
                self.world.get::<Note>(id).is_some_and(|have| {
                    have.text
                        .lines()
                        .all(|line| stored.iter().any(|n| n.text.lines().any(|l| l == line)))
                })
            }
            name => {
                let have = self.world.get_dyn(id, name);
                values().any(|v| serde_json::from_str::<Value>(v).ok().as_ref() == have)
            }
        }
    }

    async fn row(&self, key: &str, component: &str) -> Option<(i64, Option<String>)> {
        self.disk()
            .await
            .into_iter()
            .find(|r| r.0 == key && r.1 == component)
            .map(|r| (r.2, r.3))
    }
}

fn put(key: &str, component: &str, version: u32, value: &str) -> WriteOp {
    WriteOp::PutComponent {
        key: key.into(),
        component: component.into(),
        version,
        value: value.into(),
    }
}

/// A file of which a load reads only the first row (in key order).
async fn cut_short(rest: Vec<WriteOp>) -> Part {
    let limits = Limits {
        rows: 1,
        ..Limits::default()
    };
    let mut p = Part::new(limits, PENDING_MAX).await;
    let mut seed = vec![put("host:ip:10.0.0.1", "note", 1, r#"{"text":"first"}"#)];
    seed.extend(rest);
    p.store.apply(seed).await.unwrap();
    p.load().await;
    assert!(p.tracker.partial(), "the load was cut short");
    p
}

#[tokio::test]
async fn a_fully_loaded_tracker_writes_plain_ops_and_reads_nothing() {
    let mut m = Mem::new().await;
    m.store
        .apply(vec![put(
            "host:ip:10.0.0.5",
            "tags",
            1,
            r#"{"tags":["a"]}"#,
        )])
        .await
        .unwrap();
    m.load().await;
    assert!(!m.tracker.partial());
    let a = m.host("10.0.0.5").await;
    let mut c = Commands::new();
    c.set(a, tags(&["b"]));
    c.set(a, Note::new("n"));
    let (_, ops) = m.run(c).await;
    assert_eq!(ops.len(), 2);
    assert!(ops
        .iter()
        .all(|op| matches!(op, WriteOp::PutComponent { .. })));
    let mut c = Commands::new();
    c.remove::<Tags>(a);
    let (_, ops) = m.run(c).await;
    assert!(!ops.is_empty());
    assert!(ops
        .iter()
        .all(|op| matches!(op, WriteOp::DeleteComponent { .. })));
}

#[tokio::test]
async fn an_unread_typed_row_is_read_and_combined_before_the_write() {
    let mut p = cut_short(vec![
        put("host:ip:10.0.0.5", "note", 1, r#"{"text":"old note"}"#),
        put("host:ip:10.0.0.5", "tags", 1, r#"{"tags":["old"]}"#),
    ])
    .await;
    let a = p.host("10.0.0.5").await;
    assert_eq!(p.world.get::<Tags>(a), None, "the row was not read");
    let mut c = Commands::new();
    c.set(a, tags(&["new"]));
    c.set(a, Note::new("new note"));
    p.run(c).await;
    assert_eq!(p.late.len(), 2, "both rows were read first");
    assert_eq!(p.world.get::<Tags>(a), Some(&tags(&["new", "old"])));
    assert_eq!(p.world.get::<Note>(a).unwrap().text, "new note\nold note");
    assert_eq!(
        p.row("host:ip:10.0.0.5", "tags").await,
        Some((1, Some(r#"{"tags":["new","old"]}"#.to_owned())))
    );
    assert_eq!(
        p.row("host:ip:10.0.0.5", "note").await,
        Some((1, Some(r#"{"text":"new note\nold note"}"#.to_owned())))
    );
    // Read once: the next edit replaces, like an edit of a loaded value.
    let mut c = Commands::new();
    c.set(a, tags(&["only"]));
    p.run(c).await;
    assert_eq!(p.late.len(), 2);
    assert_eq!(
        p.row("host:ip:10.0.0.5", "tags").await,
        Some((1, Some(r#"{"tags":["only"]}"#.to_owned())))
    );
    assert_eq!(p.broken, None);
}

#[tokio::test]
async fn an_unread_dynamic_row_is_read_and_loses_to_the_value_set_this_session() {
    let mut p = cut_short(vec![put("host:ip:10.0.0.5", "plugin.p.k0", 1, r#""old""#)]).await;
    let a = p.host("10.0.0.5").await;
    let mut c = Commands::new();
    c.set_dyn(a, CompName::new("plugin.p.k0").unwrap(), json!("new"));
    p.run(c).await;
    assert_eq!(p.late.len(), 1, "read before it was replaced");
    assert_eq!(p.world.get_dyn(a, "plugin.p.k0"), Some(&json!("new")));
    assert_eq!(
        p.row("host:ip:10.0.0.5", "plugin.p.k0").await,
        Some((1, Some(r#""new""#.to_owned())))
    );
    assert_eq!(p.broken, None);
}

#[tokio::test]
async fn an_unread_row_this_build_cannot_read_survives_byte_for_byte() {
    let mut p = cut_short(vec![
        put("host:ip:10.0.0.5", "note", 1, "{not json"),
        put("host:ip:10.0.0.5", "plugin.p.k0", 1, "[broken"),
        put("host:ip:10.0.0.5", "tags", 7, r#"{"future":true}"#),
    ])
    .await;
    let before = p.disk().await;
    let a = p.host("10.0.0.5").await;
    for round in 0..2 {
        let mut c = Commands::new();
        c.set(a, tags(&["new"]));
        c.set(a, Note::new("new"));
        c.set_dyn(a, CompName::new("plugin.p.k0").unwrap(), json!(round));
        p.run(c).await;
        let mut c = Commands::new();
        c.remove::<Tags>(a);
        c.remove::<Note>(a);
        c.remove_dyn(a, CompName::new("plugin.p.k0").unwrap());
        p.run(c).await;
    }
    assert_eq!(p.disk().await, before, "frozen rows are never touched");
    assert!(p.tracker.stats().suppressed >= 3);
    assert_eq!(p.broken, None);
}

#[tokio::test]
async fn a_remove_does_not_delete_an_unread_row() {
    let mut p = cut_short(vec![put(
        "host:ip:10.0.0.5",
        "tags",
        1,
        r#"{"tags":["old"]}"#,
    )])
    .await;
    let a = p.host("10.0.0.5").await;
    // Set and removed in one batch: only a delete reaches the file.
    let mut c = Commands::new();
    c.set(a, tags(&["new"]));
    c.remove::<Tags>(a);
    p.run(c).await;
    assert_eq!(p.late.len(), 1);
    // The row is read instead: its value shows on the entity again.
    assert_eq!(p.world.get::<Tags>(a), Some(&tags(&["old"])));
    assert_eq!(
        p.row("host:ip:10.0.0.5", "tags").await,
        Some((1, Some(r#"{"tags":["old"]}"#.to_owned())))
    );
    // Now that it is read, a remove deletes it.
    let mut c = Commands::new();
    c.remove::<Tags>(a);
    p.run(c).await;
    assert_eq!(p.row("host:ip:10.0.0.5", "tags").await, None);
    assert_eq!(p.broken, None);
}

#[tokio::test]
async fn a_row_dropped_from_the_waiting_set_is_read_before_it_is_written() {
    // Everything is read, but only one row may wait in memory.
    let mut p = Part::new(Limits::default(), 1).await;
    p.store
        .apply(vec![
            put("host:ip:10.0.0.1", "note", 1, r#"{"text":"first"}"#),
            put("host:ip:10.0.0.5", "tags", 1, r#"{"tags":["old"]}"#),
        ])
        .await
        .unwrap();
    p.load().await;
    assert_eq!(p.tracker.stats().pending_dropped, 1);
    assert!(p.tracker.partial());
    // The audit only counts what the tracker still holds as known.
    p.known.retain(|row| row.0 == "host:ip:10.0.0.1");
    let a = p.host("10.0.0.5").await;
    let mut c = Commands::new();
    c.set(a, tags(&["new"]));
    p.run(c).await;
    assert_eq!(p.late.len(), 1);
    assert_eq!(p.world.get::<Tags>(a), Some(&tags(&["new", "old"])));
    assert_eq!(
        p.row("host:ip:10.0.0.5", "tags").await,
        Some((1, Some(r#"{"tags":["new","old"]}"#.to_owned())))
    );
    assert_eq!(p.broken, None);
}

#[tokio::test]
async fn a_read_first_write_runs_only_on_no_row_or_the_held_row() {
    let store = GraphOverlayStore::open_in_memory().await.unwrap();
    let first = |held: Option<Held>, op: WriteOp| WriteOp::ReadFirst {
        op: Box::new(op),
        held,
    };
    let held = |value: &str| {
        Some(Held {
            version: 1,
            value: value.to_owned(),
        })
    };
    let cap = Limits::default().value_bytes;
    // No row: it runs; and a later op of the batch sees what it wrote.
    let done = store
        .apply_read_first(
            vec![
                first(None, put("host:ip:10.0.0.5", "tags", 1, "a")),
                first(held("a"), put("host:ip:10.0.0.5", "tags", 1, "b")),
            ],
            cap,
        )
        .await
        .unwrap();
    assert_eq!(done, Applied::Done(2));
    // Another row than the held one: nothing of the batch is written.
    let writes = store.writes();
    let found = store
        .apply_read_first(
            vec![
                put("host:ip:10.0.0.6", "tags", 1, "plain"),
                first(held("a"), put("host:ip:10.0.0.5", "tags", 1, "c")),
                first(
                    None,
                    WriteOp::DeleteComponent {
                        key: "host:ip:10.0.0.5".into(),
                        component: "tags".into(),
                    },
                ),
            ],
            cap,
        )
        .await
        .unwrap();
    let Applied::Unread(rows) = found else {
        panic!("{found:?}");
    };
    assert_eq!(rows.len(), 1, "one row, reported once");
    assert_eq!(rows[0].value.as_deref(), Some("b"));
    assert_eq!(store.writes(), writes);
    let disk = store.load(Limits::default()).await.unwrap().components;
    assert_eq!(disk.len(), 1);
    assert_eq!(disk[0].value.as_deref(), Some("b"));
    // The plain call refuses such a batch as a whole.
    assert!(matches!(
        store
            .apply(vec![first(None, put("host:ip:10.0.0.5", "tags", 1, "d"))])
            .await,
        Err(OverlayError::Unread(1))
    ));
    // A value over the cap is handed back the way a load reads it.
    let small = store
        .apply_read_first(
            vec![first(None, put("host:ip:10.0.0.5", "tags", 1, "e"))],
            0,
        )
        .await
        .unwrap();
    assert!(matches!(small, Applied::Unread(ref rows) if rows[0].value.is_none()));
}

/// Rows in a file that tiny caps will not read: valid ones on the hosts the
/// ops use, and ones no build may touch.
fn unread_seeds() -> Vec<WriteOp> {
    let mut rows = seeded();
    rows.extend([
        put("host:ip:10.0.0.1", "tags", 1, r#"{"tags":["s1"]}"#),
        put("host:ip:10.0.0.1", "note", 1, r#"{"text":"seed one"}"#),
        put("host:ip:10.0.0.2", "tags", 1, r#"{"tags":["s2"]}"#),
        put("host:ip:10.0.0.2", "plugin.p.k0", 1, r#"{"v":9}"#),
        put("host:name:a.test", "tags", 1, r#"{"tags":["sa"]}"#),
        put("host:name:a.test", "note", 1, r#"{"text":"seed a"}"#),
        put("host:name:a.test", "plugin.p.k1", 1, r#"{"v":8}"#),
        put("host:name:b.test", "note", 1, r#"{"text":"seed b"}"#),
        put("host:name:b.test", "plugin.p.k0", 1, r#"{"v":7}"#),
        // Known names this build cannot read, past the cap.
        put("host:name:b.test", "tags", 1, "{broken"),
        put("host:ip:10.0.0.2", "note", 3, r#"{"text":"newer"}"#),
        put("host:name:b.test", "plugin.p.k1", 1, "nope"),
    ]);
    rows
}

/// The rows of [`unread_seeds`] that must stay byte for byte.
fn untouchable(row: &RowTuple) -> bool {
    is_seeded(&row.0, &row.1)
        || matches!(
            (row.0.as_str(), row.1.as_str()),
            ("host:name:b.test", "tags" | "plugin.p.k1") | ("host:ip:10.0.0.2", "note")
        )
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, ..ProptestConfig::default() })]

    /// The same random change logs against a tracker that knows only part
    /// of the file (a load of a few rows, a waiting set of a few rows): no
    /// stored row is ever changed or deleted unless the tracker read it (at
    /// load or late) or wrote it; a typed row read late is combined into
    /// its entity's value; rows this build cannot read stay byte for byte;
    /// and a value set this session is what the file then holds.
    #[test]
    fn a_tracker_with_partial_knowledge_never_writes_over_an_unread_row(
        ops in proptest::collection::vec(op(), 1..40),
        rows in 0usize..6,
        relations in 0usize..2,
        pending_max in 0usize..5,
    ) {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let limits = Limits { rows, relations, ..Limits::default() };
            let mut p = Part::new(limits, pending_max).await;
            p.store.apply(unread_seeds()).await.unwrap();
            let kept: RowSet = p.disk().await.into_iter().filter(untouchable).collect();
            prop_assert_eq!(kept.len(), 9);
            p.load().await;
            prop_assert!(p.tracker.partial());
            for op in &ops {
                match op {
                    Op::Poke(t, k) => {
                        for remove in [false, true] {
                            let Some(id) = target(&p.world, *t) else { break };
                            let name = CompName::new(DYN_OPS[2 + usize::from(*k)]).unwrap();
                            let mut c = Commands::new();
                            if remove {
                                c.remove_dyn(id, name);
                            } else {
                                c.set_dyn(id, name, json!("poke"));
                            }
                            p.run(c).await;
                        }
                    }
                    Op::Rebuild | Op::Reopen => {
                        let built = shape(&p.world);
                        p.world = World::new();
                        if matches!(op, Op::Reopen) {
                            p.load().await;
                        } else {
                            p.tracker.reset();
                        }
                        for (keys, port) in &built {
                            let mut c = Commands::new();
                            let mut handle = None;
                            for key in keys {
                                match handle {
                                    None => handle = Some(c.host(key.clone())),
                                    Some(h) => c.add_alias(h, EntityKey::Host(key.clone())),
                                }
                            }
                            let Some(h) = handle else { continue };
                            if *port {
                                c.port(h, Proto::Tcp, NonZeroU16::new(443).unwrap());
                            }
                            p.run(c).await;
                        }
                    }
                    _ => {
                        if let Some(c) = structure(&p.world, op) {
                            p.run(c).await;
                        } else if let Some(c) = data(&p.world, op) {
                            p.run(c).await;
                            // What was just set is in the file.
                            let set = match *op {
                                Op::SetTags(t, _) => Some((t, "tags")),
                                Op::SetNote(t, _) => Some((t, "note")),
                                Op::SetDyn(t, k, _) => Some((t, DYN_OPS[usize::from(k)])),
                                _ => None,
                            };
                            if let Some((t, component)) = set {
                                let id = target(&p.world, t).unwrap();
                                prop_assert!(
                                    p.holds(id, component).await,
                                    "{} of target {} is not in the file", component, t
                                );
                            }
                        }
                    }
                }
                prop_assert_eq!(p.broken.take(), None);
                let now: RowSet = p.disk().await.into_iter().filter(untouchable).collect();
                prop_assert_eq!(&now, &kept, "a row this build cannot read changed");
            }
            Ok(())
        })?;
    }
}
