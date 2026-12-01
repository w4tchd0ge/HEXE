//! [`Tracker`]: which stored overlay row feeds which entity, the rows that
//! wait for their entity, and the writes a world change calls for.
//!
//! Pure bookkeeping (no I/O, no lock, no runtime). The world's one writer
//! drives it around every [`World::apply`]:
//!
//! ```text
//! log    = world.apply(commands)
//! attach = tracker.observe(&world, &log)        // rows that can attach now
//! alog   = attach.map(|c| world.apply(c))       // loading: never echoed
//! ops    = tracker.finish(&world, alog.as_ref())
//! store.apply(ops)                              // off the lock, batched
//! ```
//!
//! The rules it implements are in the [module documentation](super).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::Value;

use super::store::{Held, Loaded, StoredComponent, StoredRelation, WriteOp};
use crate::graph::shared::{KeptRows, KeptWhy};
use crate::graph::world::{
    is_dynamic, ChangeLog, Commands, CompName, DurableKey, DynComponent, EntityId, GraphChange,
    PersistRegistry, RelKind, Relation, Target, World, DYN_VERSION,
};

/// Most rows (components and relations together) that wait in memory for
/// their entity. Past it a row is dropped from memory only: it stays on disk
/// and is read again on the next open.
pub const PENDING_MAX: usize = 200_000;

/// Most durable spellings of one entity that are looked up one by one; an
/// entity with more (a host with dozens of aliases) is matched by scanning
/// the rows that wait under its root instead.
const SPELLINGS_MAX: usize = 32;

/// Most `(key, component)` pairs remembered as read late
/// ([`Tracker::read_late`]). Past it a second report of the same row is
/// taken for a first one: its value is combined again, never lost.
const READ_LATE_MAX: usize = 100_000;

/// Counters of a [`Tracker`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TrackerStats {
    /// Component rows read that this build understands.
    pub components: u64,
    /// Plugin relation rows read.
    pub relations: u64,
    /// Rows of a known component that are kept untouched: a newer version,
    /// JSON that does not deserialise, or an oversized value.
    pub frozen: u64,
    /// Rows no loaded code claims (kept untouched, never read).
    pub unknown: u64,
    /// Rows whose key text is not a durable key (kept untouched).
    pub invalid: u64,
    /// Rows now waiting for their entity.
    pub pending: u64,
    /// Rows dropped from memory at [`PENDING_MAX`] (still on disk).
    pub pending_dropped: u64,
    /// Writes skipped because the row on disk is frozen.
    pub suppressed: u64,
}

/// A stored row that feeds a value in the world.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SRow {
    key_text: String,
    version: u32,
    value: String,
}

impl SRow {
    /// This row as a read-first write names it; `None` (no copy) when every
    /// stored row was read and writes are plain.
    fn held(&self, partial: bool) -> Option<Held> {
        partial.then(|| Held {
            version: self.version,
            value: self.value.clone(),
        })
    }
}

/// What the tracker may not have read of the file. Never cleared within a
/// session.
#[derive(Debug, Clone, Copy, Default)]
struct Unread {
    /// Any row may be unknown (a load a cap cut short, a waiting row
    /// dropped from memory): every component write is read-first.
    partial: bool,
    /// Rows whose key or name is longer than this many bytes were left out
    /// of the load: a write under such a key is read-first.
    longer_than: Option<usize>,
}

impl Unread {
    /// True when a row under `key` may sit in the file unread.
    fn at(self, key: &str) -> bool {
        self.partial || self.longer_than.is_some_and(|bytes| key.len() > bytes)
    }
}

/// `op` as the tracker hands it out: plain when every stored row was read,
/// read-first (with the row held under that key) otherwise.
fn emit(partial: bool, op: WriteOp, held: Option<Held>) -> WriteOp {
    if partial {
        WriteOp::ReadFirst {
            op: Box::new(op),
            held,
        }
    } else {
        op
    }
}

/// The stored rows of one component of one entity.
#[derive(Debug, Default)]
struct Slot {
    /// Rows whose value is (part of) the world's value.
    rows: Vec<SRow>,
    /// Dynamic rows that lost to another row of the same entity; kept on
    /// disk, never read into the world.
    shadows: Vec<SRow>,
    /// Key texts of frozen rows (kept on disk, never read or written).
    frozen: Vec<String>,
    /// A write to this slot was skipped and reported.
    warned: bool,
}

impl Slot {
    fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.shadows.is_empty() && self.frozen.is_empty()
    }
}

/// What a waiting component row carries.
#[derive(Debug)]
enum Body {
    /// A value this build can read.
    Live { version: u32, value: String },
    /// A frozen row: only its place (and why) matters.
    Frozen(KeptWhy),
}

/// A row that waits for its entity.
#[derive(Debug)]
enum Item {
    Comp {
        key: DurableKey,
        key_text: String,
        component: CompName,
        body: Body,
    },
    Rel {
        from: DurableKey,
        from_text: String,
        kind: RelKind,
        to: DurableKey,
        to_text: String,
    },
}

/// The text of the root (host, credential, …) a durable key sits under.
fn root_text(key: &DurableKey) -> String {
    let mut root = key;
    while let Some(parent) = root.parent() {
        root = parent;
    }
    root.to_string()
}

/// Rows waiting for their entity, findable by key text and by root.
#[derive(Debug)]
struct Pending {
    items: HashMap<u64, Item>,
    next: u64,
    /// Key text → the items that wait on it (may name items already taken).
    by_key: HashMap<String, Vec<u64>>,
    /// Root text → the key texts under it with waiters (may be stale).
    by_root: HashMap<String, HashSet<String>>,
    /// Most items held ([`PENDING_MAX`]; smaller in tests).
    max: usize,
}

impl Default for Pending {
    fn default() -> Self {
        Self::with_max(PENDING_MAX)
    }
}

impl Pending {
    fn with_max(max: usize) -> Self {
        Self {
            items: HashMap::new(),
            next: 0,
            by_key: HashMap::new(),
            by_root: HashMap::new(),
            max,
        }
    }

    fn len(&self) -> usize {
        self.items.len()
    }

    fn index(&mut self, key: &DurableKey, key_text: &str, id: u64) {
        let waiters = self.by_key.entry(key_text.to_owned()).or_default();
        if waiters.is_empty() {
            self.by_root
                .entry(root_text(key))
                .or_default()
                .insert(key_text.to_owned());
        }
        waiters.push(id);
    }

    /// Adds `item`; false (and nothing kept) at [`PENDING_MAX`].
    fn insert(&mut self, item: Item) -> bool {
        if self.items.len() >= self.max {
            return false;
        }
        let id = self.next;
        self.next = self.next.wrapping_add(1);
        match &item {
            Item::Comp { key, key_text, .. } => self.index(key, key_text, id),
            Item::Rel {
                from,
                from_text,
                to,
                to_text,
                ..
            } => {
                self.index(from, from_text, id);
                if to_text != from_text {
                    self.index(to, to_text, id);
                }
            }
        }
        self.items.insert(id, item);
        true
    }

    /// The items waiting on `key_text` (pruning the ones already taken).
    fn waiting_on(&mut self, key_text: &str, out: &mut Vec<u64>) {
        let Some(waiters) = self.by_key.get_mut(key_text) else {
            return;
        };
        waiters.retain(|id| self.items.contains_key(id));
        if waiters.is_empty() {
            self.by_key.remove(key_text);
        } else {
            out.extend_from_slice(waiters);
        }
    }

    /// The items waiting on any key under `root` (pruning as it goes).
    fn waiting_under(&mut self, root: &str, out: &mut Vec<u64>) {
        let Some(mut keys) = self.by_root.remove(root) else {
            return;
        };
        keys.retain(|key| {
            let before = out.len();
            self.waiting_on(key, out);
            out.len() > before
        });
        if !keys.is_empty() {
            self.by_root.insert(root.to_owned(), keys);
        }
    }

    fn clear(&mut self) {
        *self = Self::with_max(self.max);
    }
}

/// The overlay's bookkeeping for one world. See the module documentation of
/// [`crate::graph::overlay`] for the rules.
#[derive(Debug)]
pub struct Tracker {
    persist: PersistRegistry,
    pending: Pending,
    attached: HashMap<EntityId, HashMap<CompName, Slot>>,
    /// Tracked plugin relations and the `(from, to)` key texts of their rows.
    rels: HashMap<Relation, Vec<(String, String)>>,
    rels_of: HashMap<EntityId, Vec<Relation>>,
    dirty: Vec<(EntityId, CompName)>,
    dirty_rels: Vec<Relation>,
    /// Typed values an attach is about to combine with a value already in
    /// the world (between [`Self::observe`] and [`Self::finish`]).
    combined: HashSet<(EntityId, CompName)>,
    out: Vec<WriteOp>,
    stats: TrackerStats,
    /// Which stored rows may be unknown to this tracker.
    unread: Unread,
    /// The `(key text, component)` rows [`Self::read_late`] has read.
    read_late: HashSet<(String, CompName)>,
    /// The frozen rows of typed components and why (EG5b: an edit that
    /// would land on one is refused up front, QA-EG5b-1). Frozen rows are
    /// never written or deleted, so this only grows within a session.
    kept: Arc<KeptRows>,
}

/// The durable key of `id` under every combination of its own and its
/// ancestors' keys, or `None` past [`SPELLINGS_MAX`].
fn spellings(world: &World, id: EntityId) -> Option<Vec<DurableKey>> {
    let mut out = Vec::new();
    for key in world.keys_of(id) {
        match key.parent() {
            None => {
                // A root key has no parent, so the mapping is never asked.
                let root = key
                    .clone()
                    .try_map_parent(|_| Err::<Box<DurableKey>, ()>(()));
                out.extend(root.ok().and_then(|k| DurableKey::new(k).ok()));
            }
            Some(parent) => {
                for above in spellings(world, *parent)? {
                    let child = key.clone().with_parent(&Box::new(above));
                    out.extend(DurableKey::new(child).ok());
                }
            }
        }
        if out.len() > SPELLINGS_MAX {
            return None;
        }
    }
    Some(out)
}

/// The entity at the top of `id`'s key chain (a host for a port, endpoint or
/// parameter; `id` itself otherwise).
fn root_entity(world: &World, id: EntityId) -> EntityId {
    let mut root = id;
    // host → port → endpoint → param: at most three steps up.
    for _ in 0..4 {
        match world.keys_of(root).first().and_then(|key| key.parent()) {
            Some(parent) => root = *parent,
            None => break,
        }
    }
    root
}

/// True when two JSON texts hold the same value.
fn same_json(a: &str, b: &str) -> bool {
    a == b
        || matches!(
            (serde_json::from_str::<Value>(a), serde_json::from_str::<Value>(b)),
            (Ok(a), Ok(b)) if a == b
        )
}

/// The primary durable key text of `id`.
fn primary_text(world: &World, id: EntityId) -> Option<String> {
    world.durable_key(id).map(|key| key.to_string())
}

impl Tracker {
    /// A tracker with nothing loaded, for these persistent types.
    pub fn new(persist: PersistRegistry) -> Self {
        Self {
            persist,
            pending: Pending::default(),
            attached: HashMap::new(),
            rels: HashMap::new(),
            rels_of: HashMap::new(),
            dirty: Vec::new(),
            dirty_rels: Vec::new(),
            combined: HashSet::new(),
            out: Vec::new(),
            stats: TrackerStats::default(),
            unread: Unread::default(),
            read_late: HashSet::new(),
            kept: Arc::default(),
        }
    }

    /// [`Self::new`] with a smaller waiting set than [`PENDING_MAX`].
    #[cfg(test)]
    pub(super) fn with_pending_max(persist: PersistRegistry, max: usize) -> Self {
        Self {
            pending: Pending::with_max(max),
            ..Self::new(persist)
        }
    }

    /// The counters.
    pub fn stats(&self) -> TrackerStats {
        TrackerStats {
            pending: self.pending.len() as u64,
            ..self.stats
        }
    }

    /// The frozen rows of typed components (tags, note) and why: the rows
    /// a write is skipped for ([`TrackerStats::suppressed`]). Cheap to call
    /// (a shared handle).
    pub fn kept(&self) -> Arc<KeptRows> {
        Arc::clone(&self.kept)
    }

    /// True once some stored row may be unknown to this tracker (see "A row
    /// is read before it is written" in the module documentation): its
    /// component writes are [`WriteOp::ReadFirst`].
    pub fn partial(&self) -> bool {
        self.unread.partial
    }

    fn pend(&mut self, item: Item) {
        if !self.pending.insert(item) {
            self.stats.pending_dropped += 1;
            // The row is on disk and no longer known here.
            self.unread.partial = true;
        }
    }

    /// Sorts one stored component row and lets it wait for its entity.
    fn classify(&mut self, row: StoredComponent) {
        if let Some(item) = self.sort(row, true) {
            self.pend(item);
        }
    }

    /// Sorts one stored component row: live or frozen (returned), unknown
    /// or invalid (`None`). `count` adds it to the counters.
    fn sort(&mut self, row: StoredComponent, count: bool) -> Option<Item> {
        let known = self.persist.get(&row.component).copied();
        if known.is_none() && !is_dynamic(&row.component) {
            self.stats.unknown += u64::from(count);
            return None;
        }
        let Ok(component) = CompName::new(&row.component) else {
            // A `plugin.` name no code could ever write.
            self.stats.unknown += u64::from(count);
            return None;
        };
        let Ok(key) = row.key.parse::<DurableKey>() else {
            self.stats.invalid += u64::from(count);
            return None;
        };
        let newest = known.map_or(DYN_VERSION, |entry| entry.version());
        let version = u32::try_from(row.version).ok().filter(|v| *v <= newest);
        // `i64::MAX` stands for a version that is not an integer.
        let newer = row.version != i64::MAX && row.version > i64::from(newest);
        let body = match (version, row.value) {
            (Some(version), Some(value)) => {
                let readable = match known {
                    Some(entry) => entry.check(&value).is_ok(),
                    None => serde_json::from_str::<Value>(&value)
                        .ok()
                        .and_then(|v| DynComponent::new(component.clone(), v).ok())
                        .is_some(),
                };
                if readable {
                    Body::Live { version, value }
                } else {
                    Body::Frozen(KeptWhy::Unreadable)
                }
            }
            _ if newer => Body::Frozen(KeptWhy::Newer),
            _ => Body::Frozen(KeptWhy::Unreadable),
        };
        match body {
            Body::Live { .. } => self.stats.components += u64::from(count),
            Body::Frozen(why) => {
                self.stats.frozen += u64::from(count);
                if known.is_some() {
                    Arc::make_mut(&mut self.kept)
                        .insert((row.key.clone(), row.component.clone()), why);
                }
            }
        }
        Some(Item::Comp {
            key,
            key_text: row.key,
            component,
            body,
        })
    }

    /// Takes in stored rows a [`WriteOp::ReadFirst`] found where it was
    /// about to write (`Applied::Unread`): rows this tracker had not read.
    /// Each is treated as a loaded row, now. Returns the commands that
    /// attach them; apply those and call [`Self::finish`] either way, which
    /// returns the writes that replace the ones that were rolled back.
    ///
    /// A row reported a second time (an older queued write ran into it) was
    /// read already: it is only noted as what the file holds, and
    /// [`Self::finish`] writes the world's value over it when they differ.
    pub fn read_late(&mut self, world: &World, rows: Vec<StoredComponent>) -> Option<Commands> {
        let mut commands = Commands::new();
        for row in rows {
            let Some(Item::Comp {
                key,
                key_text,
                component,
                body,
            }) = self.sort(row, false)
            else {
                // Not a row this build writes: nothing was aimed at it.
                continue;
            };
            let at = (key_text.clone(), component.clone());
            let again = self.read_late.contains(&at);
            if !again && self.read_late.len() < READ_LATE_MAX {
                self.read_late.insert(at);
            }
            let Some(entity) = world.lookup_durable(&key) else {
                // Its entity went away meanwhile: the row waits like any
                // other (when it was not taken in before).
                if !again {
                    match body {
                        Body::Live { .. } => self.stats.components += 1,
                        Body::Frozen(_) => self.stats.frozen += 1,
                    }
                    self.pend(Item::Comp {
                        key,
                        key_text,
                        component,
                        body,
                    });
                }
                continue;
            };
            // What was believed to sit under this key is not what does.
            let slot = self
                .attached
                .entry(entity)
                .or_default()
                .entry(component.clone())
                .or_default();
            slot.rows.retain(|row| row.key_text != key_text);
            slot.shadows.retain(|row| row.key_text != key_text);
            // Marked before the attach, so a dynamic value set this session
            // wins over the row; and `finish` looks at the slot either way.
            self.dirty.push((entity, component.clone()));
            match body {
                Body::Frozen(_) => {
                    if !slot.frozen.contains(&key_text) {
                        slot.frozen.push(key_text);
                        self.stats.frozen += 1;
                    }
                }
                Body::Live { version, value } if again => {
                    let row = SRow {
                        key_text,
                        version,
                        value,
                    };
                    if world.has_named(entity, component.as_str()) {
                        slot.rows.push(row);
                    } else {
                        // Read before, and removed on purpose since: the
                        // delete that ran into it is made again.
                        let guard = self.unread.at(&row.key_text);
                        let held = row.held(guard);
                        let op = WriteOp::DeleteComponent {
                            key: row.key_text,
                            component: component.as_str().to_owned(),
                        };
                        self.out.push(emit(guard, op, held));
                    }
                }
                body => {
                    self.stats.components += 1;
                    self.attach(world, entity, key_text, component, body, &mut commands);
                }
            }
        }
        (!commands.is_empty()).then_some(commands)
    }

    /// Sorts one stored relation row.
    fn classify_relation(&mut self, row: StoredRelation) {
        let Some(kind @ RelKind::Plugin(_)) = RelKind::parse(&row.kind) else {
            self.stats.unknown += 1;
            return;
        };
        let (Ok(from), Ok(to)) = (row.from.parse::<DurableKey>(), row.to.parse::<DurableKey>())
        else {
            self.stats.invalid += 1;
            return;
        };
        self.stats.relations += 1;
        self.pend(Item::Rel {
            from,
            from_text: row.from,
            kind,
            to,
            to_text: row.to,
        });
    }

    /// Takes in what a load read. Returns the commands that attach the rows
    /// whose entity exists already; apply them and pass the log to
    /// [`Self::finish`]. The rest wait.
    pub fn install(&mut self, world: &World, loaded: Loaded) -> Option<Commands> {
        if loaded.truncated {
            // The file holds rows that were not read.
            self.unread.partial = true;
        }
        if let Some(bytes) = loaded.longer_than {
            // And rows left out for a key longer than this.
            let known = self.unread.longer_than.unwrap_or(usize::MAX);
            self.unread.longer_than = Some(known.min(bytes));
        }
        for row in loaded.components {
            self.classify(row);
        }
        for row in loaded.relations {
            self.classify_relation(row);
        }
        let stats = self.stats;
        if stats.frozen + stats.unknown + stats.invalid + stats.pending_dropped > 0 {
            // Reported once per load; counts only, never row content.
            tracing::warn!(
                frozen = stats.frozen,
                unknown = stats.unknown,
                invalid = stats.invalid,
                dropped = stats.pending_dropped,
                "graph overlay: some stored rows are not understood by this build; \
                 they are kept untouched"
            );
        }
        if world.is_empty() {
            return None;
        }
        let ids: Vec<u64> = self.pending.items.keys().copied().collect();
        self.plan(world, ids)
    }

    /// The world was thrown away (a rebuild): every attached row waits for
    /// its entity again. Nothing is written.
    pub fn reset(&mut self) {
        let entities: Vec<EntityId> = self
            .attached
            .keys()
            .chain(self.rels_of.keys())
            .copied()
            .collect();
        for entity in entities {
            self.removed(entity);
        }
        self.dirty.clear();
        self.dirty_rels.clear();
        self.combined.clear();
    }

    /// True when `log` holds something [`Self::observe`] acts on (a cheap
    /// test for the common batch that touches nothing persisted).
    pub fn wants(&self, log: &ChangeLog) -> bool {
        let pending = self.pending.len() > 0;
        let attached = !self.attached.is_empty() || !self.rels.is_empty();
        if pending && !log.aliased().is_empty() {
            return true;
        }
        log.changes().iter().any(|change| match change {
            GraphChange::EntityAdded(_) => pending,
            GraphChange::EntityMerged { .. } => pending || attached,
            GraphChange::EntityRemoved(_) => attached,
            GraphChange::ComponentSet { component, .. }
            | GraphChange::ComponentRemoved { component, .. } => {
                self.persist.persists(component.as_str())
            }
            GraphChange::RelationAdded(rel) | GraphChange::RelationRemoved(rel) => {
                matches!(rel.kind, RelKind::Plugin(_))
            }
        })
    }

    /// Takes in what one applied batch changed. `world` is the world right
    /// after that batch. Returns the commands that attach waiting rows whose
    /// entity now exists; apply them, then call [`Self::finish`] either way.
    pub fn observe(&mut self, world: &World, log: &ChangeLog) -> Option<Commands> {
        // Where each merged-away entity's data lives now (the last hop of a
        // chain of merges inside one batch).
        let merged: HashMap<EntityId, EntityId> = log.merged().collect();
        let survivor = |mut id: EntityId| {
            // Each hop is a distinct merged-away entity, so `len` bounds it.
            for _ in 0..merged.len() {
                match merged.get(&id) {
                    Some(next) => id = *next,
                    None => break,
                }
            }
            id
        };
        let mut added: Vec<EntityId> = Vec::new();
        let mut rekeyed: Vec<EntityId> = log.aliased().to_vec();
        for change in log.changes() {
            match change {
                GraphChange::EntityAdded(id) => added.push(*id),
                GraphChange::EntityRemoved(id) => self.removed(*id),
                GraphChange::EntityMerged { from, into } => {
                    let into = survivor(*into);
                    self.merged(world, *from, into);
                    rekeyed.push(into);
                }
                GraphChange::ComponentSet { entity, component } => {
                    if self.persist.persists(component.as_str()) {
                        self.dirty.push((*entity, component.clone()));
                    }
                }
                GraphChange::ComponentRemoved { entity, component } => {
                    if self.persist.persists(component.as_str()) {
                        self.component_removed(world, *entity, component);
                    }
                }
                GraphChange::RelationAdded(rel) => {
                    if matches!(rel.kind, RelKind::Plugin(_)) {
                        self.track_relation(rel.clone(), None);
                        self.dirty_rels.push(rel.clone());
                    }
                }
                GraphChange::RelationRemoved(rel) => {
                    if matches!(rel.kind, RelKind::Plugin(_)) {
                        self.relation_removed(world, rel);
                    }
                }
            }
        }
        if self.pending.len() == 0 {
            return None;
        }
        // The waiting rows these entities may now resolve.
        let mut ids: Vec<u64> = Vec::new();
        let mut roots: HashSet<EntityId> = HashSet::new();
        for id in added {
            if !world.is_alive(id) {
                continue;
            }
            match spellings(world, id) {
                Some(keys) => {
                    for key in keys {
                        self.pending.waiting_on(&key.to_string(), &mut ids);
                    }
                }
                None => {
                    roots.insert(root_entity(world, id));
                }
            }
        }
        // A new key on an entity also re-spells everything under it.
        for id in rekeyed {
            if world.is_alive(id) {
                roots.insert(root_entity(world, id));
            }
        }
        for root in roots {
            for key in spellings(world, root).unwrap_or_default() {
                self.pending.waiting_under(&key.to_string(), &mut ids);
            }
            if world.keys_of(root).len() > SPELLINGS_MAX {
                // More aliases than `spellings` lists: every root key.
                for key in world.keys_of(root) {
                    let key = key
                        .clone()
                        .try_map_parent(|_| Err::<Box<DurableKey>, ()>(()));
                    if let Some(key) = key.ok().and_then(|k| DurableKey::new(k).ok()) {
                        self.pending.waiting_under(&key.to_string(), &mut ids);
                    }
                }
            }
        }
        self.plan(world, ids)
    }

    /// Ends one round: `attach_log` is the log of the commands
    /// [`Self::observe`] (or [`Self::install`]) returned, if it returned
    /// any. Returns the writes that bring the file up to date, to be applied
    /// in order in one transaction.
    pub fn finish(&mut self, world: &World, attach_log: Option<&ChangeLog>) -> Vec<WriteOp> {
        if let Some(log) = attach_log {
            for change in log.changes() {
                if let GraphChange::ComponentSet { entity, component } = change {
                    // An attached row changed a value the world already had:
                    // the combination is new and is saved. Everything else
                    // in this log is the stored rows themselves.
                    let slot = (*entity, component.clone());
                    if self.combined.contains(&slot) {
                        self.dirty.push(slot);
                    }
                }
            }
        }
        self.combined.clear();
        let mut seen = HashSet::new();
        for (entity, component) in std::mem::take(&mut self.dirty) {
            if seen.insert((entity, component.clone())) {
                self.flush(world, entity, &component);
            }
        }
        let mut seen = HashSet::new();
        for rel in std::mem::take(&mut self.dirty_rels) {
            if seen.insert(rel.clone()) {
                self.flush_relation(world, &rel);
            }
        }
        std::mem::take(&mut self.out)
    }

    /// Attaches every item of `ids` whose entity exists.
    fn plan(&mut self, world: &World, ids: Vec<u64>) -> Option<Commands> {
        let mut commands = Commands::new();
        let mut seen = HashSet::new();
        for id in ids {
            if !seen.insert(id) {
                continue;
            }
            let resolved = match self.pending.items.get(&id) {
                Some(Item::Comp { key, .. }) => world.lookup_durable(key).map(|e| (e, e)),
                Some(Item::Rel { from, to, .. }) => {
                    world.lookup_durable(from).zip(world.lookup_durable(to))
                }
                None => None,
            };
            let Some((first, second)) = resolved else {
                continue;
            };
            match self.pending.items.remove(&id) {
                Some(Item::Comp {
                    key_text,
                    component,
                    body,
                    ..
                }) => self.attach(world, first, key_text, component, body, &mut commands),
                Some(Item::Rel {
                    from_text,
                    kind,
                    to_text,
                    ..
                }) => {
                    // A relation both of whose ends became one entity is
                    // dead: its row stays on disk and is not tracked.
                    if first != second {
                        let rel = Relation::new(first, kind.clone(), second);
                        self.track_relation(rel, Some((from_text, to_text)));
                        commands.relate(first, kind, second);
                    }
                }
                None => {}
            }
        }
        (!commands.is_empty()).then_some(commands)
    }

    /// Attaches one stored component row to `entity`.
    fn attach(
        &mut self,
        world: &World,
        entity: EntityId,
        key_text: String,
        component: CompName,
        body: Body,
        commands: &mut Commands,
    ) {
        let unsaved = self
            .dirty
            .iter()
            .any(|(e, c)| *e == entity && c == &component);
        let in_world = world.has_named(entity, component.as_str());
        let slot = self
            .attached
            .entry(entity)
            .or_default()
            .entry(component.clone())
            .or_default();
        let Body::Live { version, value } = body else {
            slot.frozen.push(key_text);
            return;
        };
        let row = SRow {
            key_text,
            version,
            value,
        };
        if let Some(entry) = self.persist.get(component.as_str()) {
            // Typed: `set` merges with whatever the entity has.
            let had = in_world || !slot.rows.is_empty();
            match entry.load(&row.value, Target::Id(entity), commands) {
                Ok(()) => {
                    slot.rows.push(row);
                    if had {
                        self.combined.insert((entity, component));
                    }
                }
                // Checked when it was read, so this does not happen; if it
                // does the row is left alone.
                Err(_) => slot.frozen.push(row.key_text),
            }
            return;
        }
        // Dynamic: one row's value is the world's, the others are shadows.
        let Ok(parsed) = serde_json::from_str::<Value>(&row.value) else {
            slot.frozen.push(row.key_text);
            return;
        };
        let Some(current) = slot.rows.first() else {
            if in_world {
                // A value set this session that no row holds (yet) wins.
                slot.shadows.push(row);
            } else {
                slot.rows.push(row);
                commands.set_dyn(entity, component, parsed);
            }
            return;
        };
        if unsaved {
            slot.shadows.push(row);
        } else if current.value == row.value {
            slot.rows.push(row);
        } else {
            // The row under the entity's primary key wins, else the
            // smallest key text: the same answer on every load.
            let primary = primary_text(world, entity);
            let wins = primary.as_deref() == Some(row.key_text.as_str())
                || (primary.as_deref() != Some(current.key_text.as_str())
                    && row.key_text < current.key_text);
            if wins {
                let losers = std::mem::take(&mut slot.rows);
                slot.shadows.extend(losers);
                slot.rows.push(row);
                commands.set_dyn(entity, component, parsed);
            } else {
                slot.shadows.push(row);
            }
        }
    }

    /// Starts tracking `rel`, with the key texts of a stored row if any.
    fn track_relation(&mut self, rel: Relation, row: Option<(String, String)>) {
        if !self.rels.contains_key(&rel) {
            for end in [rel.from, rel.to] {
                self.rels_of.entry(end).or_default().push(rel.clone());
            }
        }
        let rows = self.rels.entry(rel).or_default();
        if let Some(row) = row {
            if !rows.contains(&row) {
                rows.push(row);
            }
        }
    }

    /// Stops tracking `rel` and returns the key texts of its rows.
    fn untrack_relation(&mut self, rel: &Relation) -> Vec<(String, String)> {
        for end in [rel.from, rel.to] {
            if let Some(list) = self.rels_of.get_mut(&end) {
                list.retain(|r| r != rel);
                if list.is_empty() {
                    self.rels_of.remove(&end);
                }
            }
        }
        self.rels.remove(rel).unwrap_or_default()
    }

    /// `entity` is gone (a despawn): its rows wait again. Nothing is
    /// deleted: a derived entity going away is not the user's intent.
    fn removed(&mut self, entity: EntityId) {
        for (component, slot) in self.attached.remove(&entity).unwrap_or_default() {
            for row in slot.rows.into_iter().chain(slot.shadows) {
                if let Ok(key) = row.key_text.parse::<DurableKey>() {
                    self.pend(Item::Comp {
                        key,
                        key_text: row.key_text,
                        component: component.clone(),
                        body: Body::Live {
                            version: row.version,
                            value: row.value,
                        },
                    });
                }
            }
            for key_text in slot.frozen {
                if let Ok(key) = key_text.parse::<DurableKey>() {
                    // A dynamic row is not in `kept`: its reason is unused.
                    let why = self
                        .kept
                        .get(&(key_text.clone(), component.as_str().to_owned()))
                        .copied()
                        .unwrap_or(KeptWhy::Unreadable);
                    self.pend(Item::Comp {
                        key,
                        key_text,
                        component: component.clone(),
                        body: Body::Frozen(why),
                    });
                }
            }
        }
        for rel in self.rels_of.get(&entity).cloned().unwrap_or_default() {
            for (from_text, to_text) in self.untrack_relation(&rel) {
                if let (Ok(from), Ok(to)) = (from_text.parse(), to_text.parse()) {
                    self.pend(Item::Rel {
                        from,
                        from_text,
                        kind: rel.kind.clone(),
                        to,
                        to_text,
                    });
                }
            }
        }
        self.dirty.retain(|(e, _)| *e != entity);
        self.dirty_rels.retain(|rel| !rel.touches(entity));
    }

    /// `from` was merged into `into` (the entity that holds its data now).
    fn merged(&mut self, world: &World, from: EntityId, into: EntityId) {
        if from == into {
            return;
        }
        for (component, slot) in self.attached.remove(&from).unwrap_or_default() {
            let typed = self.persist.get(component.as_str()).is_some();
            let world_value = if typed {
                None
            } else {
                world.get_dyn(into, component.as_str())
            };
            let target = self
                .attached
                .entry(into)
                .or_default()
                .entry(component.clone())
                .or_default();
            target.frozen.extend(slot.frozen);
            target.shadows.extend(slot.shadows);
            for row in slot.rows {
                // A typed value was combined into the survivor's. A dynamic
                // one either became the survivor's (it had none) or lost.
                let feeds = typed
                    || world_value.is_some_and(|value| {
                        serde_json::from_str::<Value>(&row.value).ok().as_ref() == Some(value)
                    });
                if feeds {
                    target.rows.push(row);
                } else {
                    target.shadows.push(row);
                }
            }
            // Written under the survivor's primary key; the merged-away
            // rows that fed it are deleted in the same transaction.
            self.dirty.push((into, component));
        }
        for rel in self.rels_of.get(&from).cloned().unwrap_or_default() {
            let rows = self.untrack_relation(&rel);
            let moved = Relation::new(
                if rel.from == from { into } else { rel.from },
                rel.kind.clone(),
                if rel.to == from { into } else { rel.to },
            );
            if moved.from == moved.to {
                // Dead: the row stays on disk, untracked.
                continue;
            }
            self.track_relation(moved.clone(), None);
            if let Some(list) = self.rels.get_mut(&moved) {
                for row in rows {
                    if !list.contains(&row) {
                        list.push(row);
                    }
                }
            }
            self.dirty_rels.push(moved);
        }
        self.dirty.retain(|(e, _)| *e != from);
        self.dirty_rels.retain(|rel| !rel.touches(from));
    }

    /// The component was removed on purpose: its rows are deleted (the
    /// shadows too, or one would come back on the next load).
    fn component_removed(&mut self, world: &World, entity: EntityId, component: &CompName) {
        self.dirty
            .retain(|(e, c)| !(*e == entity && c == component));
        let slot = self
            .attached
            .get_mut(&entity)
            .and_then(|slots| slots.remove(component))
            .unwrap_or_default();
        let unread = self.unread;
        // Each row's key, with what the row is held to contain (sorted).
        let mut keys: std::collections::BTreeMap<String, Option<Held>> = slot
            .rows
            .into_iter()
            .chain(slot.shadows)
            .map(|row| {
                let held = row.held(unread.at(&row.key_text));
                (row.key_text, held)
            })
            .collect();
        // A row written this session that is not tracked (a write that is
        // still queued) sits under the primary key.
        if let Some(primary) = primary_text(world, entity) {
            keys.entry(primary).or_insert(None);
        }
        for (key, held) in keys {
            if slot.frozen.contains(&key) {
                continue;
            }
            let guard = unread.at(&key);
            let op = WriteOp::DeleteComponent {
                key,
                component: component.as_str().to_owned(),
            };
            self.out.push(emit(guard, op, held));
        }
        if !slot.frozen.is_empty() {
            // Frozen rows are never deleted; keep knowing where they are.
            self.attached.entry(entity).or_default().insert(
                component.clone(),
                Slot {
                    frozen: slot.frozen,
                    ..Slot::default()
                },
            );
        } else if self.attached.get(&entity).is_some_and(HashMap::is_empty) {
            self.attached.remove(&entity);
        }
    }

    /// The relation was removed on purpose: its rows are deleted.
    fn relation_removed(&mut self, world: &World, rel: &Relation) {
        self.dirty_rels.retain(|r| r != rel);
        let mut rows = self.untrack_relation(rel);
        if let (Some(from), Some(to)) = (primary_text(world, rel.from), primary_text(world, rel.to))
        {
            rows.push((from, to));
        }
        rows.sort();
        rows.dedup();
        let kind = rel.kind.to_string();
        for (from, to) in rows {
            self.out.push(WriteOp::DeleteRelation {
                from,
                kind: kind.clone(),
                to,
            });
        }
    }

    /// Brings the stored row of one component of one entity up to date: one
    /// row under the primary key, the other rows that fed the value deleted.
    fn flush(&mut self, world: &World, entity: EntityId, component: &CompName) {
        let Some(primary) = primary_text(world, entity) else {
            return;
        };
        let (version, json) = match self.persist.get(component.as_str()) {
            Some(entry) => (entry.version(), entry.save(world, entity)),
            None => (
                DYN_VERSION,
                world
                    .get_dyn(entity, component.as_str())
                    .and_then(|value| serde_json::to_string(value).ok()),
            ),
        };
        let Some(json) = json else {
            // No value (removed since): nothing to save.
            if let Some(slots) = self.attached.get_mut(&entity) {
                if slots.get(component).is_some_and(Slot::is_empty) {
                    slots.remove(component);
                }
            }
            return;
        };
        let unread = self.unread;
        let slot = self
            .attached
            .entry(entity)
            .or_default()
            .entry(component.clone())
            .or_default();
        if slot.frozen.contains(&primary) {
            // The row this write would replace is one this build must not
            // touch. The value lives in memory for this session only.
            self.stats.suppressed += 1;
            if !slot.warned {
                slot.warned = true;
                tracing::warn!(
                    component = component.as_str(),
                    "graph overlay: a stored row of this component is not understood by \
                     this build and is kept; the new value is not saved"
                );
            }
            return;
        }
        if let [only] = slot.rows.as_slice() {
            // The same value, however the stored text spells it: a row is
            // not rewritten for a difference in whitespace or key order.
            if only.key_text == primary && only.version == version && same_json(&only.value, &json)
            {
                return;
            }
        }
        // What is held to sit under the primary key now (the newest such
        // row), for a read-first write.
        let guard = unread.at(&primary);
        let held = slot
            .rows
            .iter()
            .chain(&slot.shadows)
            .rfind(|row| row.key_text == primary)
            .and_then(|row| row.held(guard));
        // A shadow under the primary key (the merged-away entity's key became
        // the primary) is overwritten now: forget it, or a rebuild would
        // attach its old value again beside the one on disk.
        slot.shadows.retain(|shadow| shadow.key_text != primary);
        let put = WriteOp::PutComponent {
            key: primary.clone(),
            component: component.as_str().to_owned(),
            version,
            value: json.clone(),
        };
        self.out.push(emit(guard, put, held));
        for row in slot.rows.drain(..) {
            if row.key_text != primary {
                let guard = unread.at(&row.key_text);
                let held = row.held(guard);
                let op = WriteOp::DeleteComponent {
                    key: row.key_text,
                    component: component.as_str().to_owned(),
                };
                self.out.push(emit(guard, op, held));
            }
        }
        slot.rows.push(SRow {
            key_text: primary,
            version,
            value: json,
        });
    }

    /// Brings the stored row of one plugin relation up to date.
    fn flush_relation(&mut self, world: &World, rel: &Relation) {
        let (Some(from), Some(to)) = (primary_text(world, rel.from), primary_text(world, rel.to))
        else {
            return;
        };
        let Some(rows) = self.rels.get_mut(rel) else {
            return;
        };
        let wanted = (from, to);
        if rows.as_slice() == std::slice::from_ref(&wanted) {
            return;
        }
        let kind = rel.kind.to_string();
        self.out.push(WriteOp::PutRelation {
            from: wanted.0.clone(),
            kind: kind.clone(),
            to: wanted.1.clone(),
        });
        for (from, to) in rows.drain(..) {
            if (&from, &to) != (&wanted.0, &wanted.1) {
                self.out.push(WriteOp::DeleteRelation {
                    from,
                    kind: kind.clone(),
                    to,
                });
            }
        }
        rows.push(wanted);
    }

    /// Forgets everything (the overlay became unavailable).
    pub fn clear(&mut self) {
        self.kept = Arc::default();
        self.pending.clear();
        self.attached.clear();
        self.rels.clear();
        self.rels_of.clear();
        self.dirty.clear();
        self.dirty_rels.clear();
        self.combined.clear();
        self.out.clear();
    }
}
