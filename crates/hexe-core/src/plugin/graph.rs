//! The entity graph's plugin surface (EG6, design `docs/arch/entity-graph-ecs.md`
//! §6): what a plugin may read and write in the engine's world.
//!
//! Four surfaces, all on the [`Registration`](super::Registration)-handle
//! boundary (rule 8; unloading a plugin drops them all):
//!
//! - **components**: [`Registrar::graph_component`](super::Registrar::graph_component)
//!   declares a dynamic component `plugin.<plugin id>.<name>` (optionally
//!   titled) and returns a typed [`GraphComponent`] handle;
//! - **relation kinds**: [`Registrar::graph_relation`](super::Registrar::graph_relation)
//!   declares `plugin.<plugin id>.<name>` and returns a [`GraphRelation`];
//! - **systems**: [`GraphSystem`]: subscribes to component names, relation
//!   kinds and entity events ([`GraphInterest`]), receives the coalesced
//!   changes as [`PluginChange`]s and answers with [`GraphOps`];
//! - **pivot providers**: [`GraphPivotProvider`]: "entities with component
//!   X offer action Y", as data ([`PivotItem`]).
//!
//! **Keys, never ids.** A plugin names an entity by the text of its
//! durable key (`host:ip:10.0.0.5`, `port:ip:10.0.0.5/tcp/443`, see
//! [`DurableKey`]); the session-local `EntityId` never crosses this
//! boundary.
//!
//! **What a plugin may write** ([`validate`]): only components and
//! relation kinds it declared, in its own namespace, on entities that exist,
//! within [`MAX_BATCH_OPS`] operations and [`MAX_BATCH_BYTES`] bytes per
//! batch and the world's value caps (64 KiB, depth 32). It cannot create,
//! despawn, merge or alias an entity, and cannot touch a built-in
//! component or relation. A refused operation is counted and its batch
//! costs the plugin a strike (see [`super::graph_driver`]); nothing panics.
//!
//! A plugin never draws, never gets a `net` client or an `oast` handle and
//! never decides scope: the world is for display and filtering.

use std::collections::HashSet;
use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

use crate::graph::world::{
    Commands, CompName, Dir, DurableKey, DynComponent, EntityId, RelKind, RelName, World,
};
use crate::graph::{PivotGroup, SharedWorld};

use super::surface::{PluginEffect, SurfaceMeta};

/// Most dynamic components one plugin may declare.
pub const MAX_GRAPH_COMPONENTS: usize = 64;
/// Most relation kinds one plugin may declare.
pub const MAX_GRAPH_RELATIONS: usize = 32;
/// Most graph systems one plugin may register.
pub const MAX_GRAPH_SYSTEMS: usize = 8;
/// Most graph pivot providers one plugin may register.
pub const MAX_GRAPH_PIVOT_PROVIDERS: usize = 8;
/// Most operations one batch of a plugin may carry; a longer batch is
/// refused as a whole.
pub const MAX_BATCH_OPS: usize = 1024;
/// Most bytes (key text, names and serialized values) one batch may carry;
/// a larger batch is refused as a whole.
pub const MAX_BATCH_BYTES: usize = 1024 * 1024;
/// Most changes handed to one system run; past it the run gets one
/// [`ChangeKind::Resync`] instead.
pub const MAX_CHANGES_PER_RUN: usize = 2048;
/// Most entries one listing read returns ([`GraphCx::keys_with`],
/// [`GraphCx::neighbors`]).
pub const MAX_LIST: usize = 1000;
/// Most component names [`GraphCx::components`] returns.
pub const MAX_COMPONENT_NAMES: usize = 64;
/// Most pivot rows one provider may offer for one entity.
pub const MAX_PIVOT_ITEMS: usize = 16;
/// Longest pivot label (characters); longer ones are cut.
pub const MAX_PIVOT_LABEL: usize = 80;
/// Longest pivot item id (bytes); a longer id drops the row.
pub const MAX_PIVOT_ITEM_ID: usize = 64;
/// Longest key text a plugin may name (a longer one is not a key: paths
/// are capped at 4,096 bytes and a parameter name escapes each byte).
pub const MAX_KEY_TEXT: usize = 16 * 1024;
/// How long one native system run may take before it is a strike (a
/// native system cannot be interrupted, so it is timed).
pub const NATIVE_RUN_BUDGET: Duration = Duration::from_millis(250);
/// Strikes after which a plugin is disabled.
pub const STRIKES_TO_DISABLE: u32 = 3;
/// Cascade cuts caused by a plugin within [`CUT_WINDOW`] that make one
/// strike (whatever its other batches did in between).
pub const CUTS_PER_STRIKE: u32 = 3;
/// The sliding window [`CUTS_PER_STRIKE`] cuts are counted over. A chain
/// is only cut after [`MAX_PLUGIN_DEPTH`] reactions, which an honest
/// plugin all but never reaches, so the window is long: a plugin that
/// loops on every outside change is struck once three such changes land
/// within it, and one that loops slower than that costs at most a chain
/// per change. Counting by time, not by the plugin's batches, means a
/// second system that comes to rest cannot dilute the count.
pub const CUT_WINDOW: Duration = Duration::from_secs(10 * 60);
/// How many plugin batches may follow each other, each a reaction to the
/// one before, before the chain is cut (the scheduler's own round limit).
pub const MAX_PLUGIN_DEPTH: u32 = crate::graph::world::systems::MAX_ROUNDS as u32;

/// The namespace prefix of plugin `plugin_id`: `plugin.<id>.`.
pub fn namespace(plugin_id: &str) -> String {
    format!("plugin.{plugin_id}.")
}

/// The full name `plugin.<plugin id>.<short>`, validated. A short name holds
/// no dot: a plugin id may, so `notes.verdict` of the plugin `acme` would be
/// the `verdict` of `acme.notes`.
pub fn own_name(plugin_id: &str, short: &str) -> Result<CompName, String> {
    if short.is_empty() || short.contains('.') {
        return Err(format!("{short:?} is not a short name"));
    }
    CompName::new(&format!("{}{short}", namespace(plugin_id))).map_err(|e| e.to_string())
}

/// Parses a relation kind as a plugin spells it: `contains`, `found_on`,
/// `authenticates_to`, `reflects`, or a plugin kind by its full name
/// (`plugin.<id>.<name>`; the persisted `plugin:<name>` form is accepted
/// too).
pub fn parse_relation(text: &str) -> Option<RelKind> {
    if text.starts_with("plugin.") {
        return RelName::new(text).ok().map(RelKind::Plugin);
    }
    RelKind::parse(text)
}

/// The text a plugin reads for a relation kind (the inverse of
/// [`parse_relation`]).
pub fn relation_text(kind: &RelKind) -> String {
    match kind {
        RelKind::Plugin(name) => name.as_str().to_owned(),
        other => other.to_string(),
    }
}

/// A declared dynamic component, typed through serde. The value is stored
/// as JSON under [`Self::name`]; `T` only shapes how this plugin reads and
/// writes it.
pub struct GraphComponent<T> {
    name: CompName,
    _value: PhantomData<fn() -> T>,
}

impl<T> GraphComponent<T> {
    pub(super) fn new(name: CompName) -> Self {
        Self {
            name,
            _value: PhantomData,
        }
    }

    /// The full name (`plugin.<id>.<name>`).
    pub fn name(&self) -> &CompName {
        &self.name
    }
}

impl<T> Clone for GraphComponent<T> {
    fn clone(&self) -> Self {
        Self::new(self.name.clone())
    }
}

impl<T> fmt::Debug for GraphComponent<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("GraphComponent").field(&self.name).finish()
    }
}

/// A declared relation kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphRelation {
    kind: RelKind,
}

impl GraphRelation {
    pub(super) fn new(kind: RelKind) -> Self {
        Self { kind }
    }

    /// The kind.
    pub fn kind(&self) -> &RelKind {
        &self.kind
    }

    /// Its full name (`plugin.<id>.<name>`).
    pub fn name(&self) -> String {
        relation_text(&self.kind)
    }
}

/// What a [`GraphSystem`] reacts to. Names are full names: a built-in
/// component (`finding`, `host`) or a dynamic one (`plugin.<id>.<name>`);
/// relation kinds as [`parse_relation`] reads them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GraphInterest {
    /// Components whose set or removal it reacts to.
    pub components: Vec<String>,
    /// Relation kinds whose addition or removal it reacts to.
    pub relations: Vec<String>,
    /// True: it reacts to entities being added, removed and merged.
    pub entities: bool,
}

impl GraphInterest {
    /// Reacts to nothing (but a [`ChangeKind::Resync`]).
    pub fn new() -> Self {
        Self::default()
    }

    /// Also react to the component named `name`.
    pub fn component(mut self, name: impl Into<String>) -> Self {
        self.components.push(name.into());
        self
    }

    /// Also react to the relation kind `kind`.
    pub fn relation(mut self, kind: impl Into<String>) -> Self {
        self.relations.push(kind.into());
        self
    }

    /// Also react to entities being added, removed and merged.
    pub fn entities(mut self) -> Self {
        self.entities = true;
        self
    }
}

/// [`GraphInterest`] with its names checked, as the registry keeps it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Interest {
    pub(crate) components: HashSet<String>,
    pub(crate) relations: Vec<RelKind>,
    pub(crate) entities: bool,
}

impl Interest {
    /// Checks every name; the first bad one is the error.
    pub(crate) fn resolve(interest: &GraphInterest) -> Result<Self, String> {
        let mut out = Self {
            entities: interest.entities,
            ..Self::default()
        };
        for name in &interest.components {
            let name = CompName::new(name).map_err(|e| format!("component {name:?}: {e}"))?;
            out.components.insert(name.as_str().to_owned());
        }
        for text in &interest.relations {
            let kind = parse_relation(text).ok_or_else(|| format!("relation {text:?}"))?;
            if !out.relations.contains(&kind) {
                out.relations.push(kind);
            }
        }
        Ok(out)
    }

    /// True when `change` is one this interest asks for.
    pub(crate) fn wants(&self, change: &crate::graph::world::GraphChange) -> bool {
        use crate::graph::world::GraphChange as G;
        match change {
            G::EntityAdded(_) | G::EntityRemoved(_) | G::EntityMerged { .. } => self.entities,
            G::ComponentSet { component, .. } | G::ComponentRemoved { component, .. } => {
                self.components.contains(component.as_str())
            }
            G::RelationAdded(rel) | G::RelationRemoved(rel) => self.relations.contains(&rel.kind),
        }
    }
}

/// What kind of change a [`PluginChange`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChangeKind {
    /// An entity was added.
    EntityAdded,
    /// An entity was removed (its key is gone with it: `key` is `None`).
    EntityRemoved,
    /// An entity was merged into another (`other` names the survivor).
    EntityMerged,
    /// A component was set (added or changed).
    ComponentSet,
    /// A component was removed.
    ComponentRemoved,
    /// A relation was added (`key` → `other`).
    RelationAdded,
    /// A relation was removed (`key` → `other`).
    RelationRemoved,
    /// Changes were dropped (the plugin's queue overflowed, the world was
    /// rebuilt, or the plugin was just loaded): read what you need again.
    Resync,
}

impl ChangeKind {
    /// The label a script reads (`component_set`, `resync`, …).
    pub const fn label(self) -> &'static str {
        match self {
            Self::EntityAdded => "entity_added",
            Self::EntityRemoved => "entity_removed",
            Self::EntityMerged => "entity_merged",
            Self::ComponentSet => "component_set",
            Self::ComponentRemoved => "component_removed",
            Self::RelationAdded => "relation_added",
            Self::RelationRemoved => "relation_removed",
            Self::Resync => "resync",
        }
    }
}

/// One change as a plugin sees it: plain data, entities by key text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginChange {
    /// What changed.
    pub kind: ChangeKind,
    /// The entity (the relation's source), when it still has a key.
    pub key: Option<String>,
    /// The component, for a component change.
    pub component: Option<String>,
    /// The relation kind, for a relation change.
    pub relation: Option<String>,
    /// The relation's target, or a merge's survivor.
    pub other: Option<String>,
}

impl PluginChange {
    /// A [`ChangeKind::Resync`].
    pub fn resync() -> Self {
        Self {
            kind: ChangeKind::Resync,
            key: None,
            component: None,
            relation: None,
            other: None,
        }
    }

    /// `change` with its entities spelled by key (`None` for an entity that
    /// is gone).
    pub(crate) fn of(world: &World, change: &crate::graph::world::GraphChange) -> Self {
        use crate::graph::world::GraphChange as G;
        let key = |id: EntityId| world.durable_key(id).map(|k| k.to_string());
        let base = |kind, id| Self {
            kind,
            key: key(id),
            component: None,
            relation: None,
            other: None,
        };
        match change {
            G::EntityAdded(id) => base(ChangeKind::EntityAdded, *id),
            G::EntityRemoved(id) => base(ChangeKind::EntityRemoved, *id),
            G::EntityMerged { from, into } => Self {
                other: key(*into),
                ..base(ChangeKind::EntityMerged, *from)
            },
            G::ComponentSet { entity, component } => Self {
                component: Some(component.as_str().to_owned()),
                ..base(ChangeKind::ComponentSet, *entity)
            },
            G::ComponentRemoved { entity, component } => Self {
                component: Some(component.as_str().to_owned()),
                ..base(ChangeKind::ComponentRemoved, *entity)
            },
            G::RelationAdded(rel) | G::RelationRemoved(rel) => Self {
                kind: if matches!(change, G::RelationAdded(_)) {
                    ChangeKind::RelationAdded
                } else {
                    ChangeKind::RelationRemoved
                },
                key: key(rel.from),
                component: None,
                relation: Some(relation_text(&rel.kind)),
                other: key(rel.to),
            },
        }
    }
}

/// Where a [`GraphCx`] reads from.
#[derive(Clone, Copy)]
enum Source<'a> {
    /// A world the caller already holds (a pivot asked under the read
    /// lock, a test).
    World(&'a World),
    /// The engine's world: every read takes the read lock for itself and
    /// releases it, so a slow plugin never keeps the writer waiting.
    Shared(&'a Arc<SharedWorld>),
}

/// What a plugin may read: the world, by key, bounded. Every method is a
/// short in-memory read; none returns an `EntityId`.
#[derive(Clone, Copy)]
pub struct GraphCx<'a> {
    source: Source<'a>,
    plugin: &'a str,
}

impl fmt::Debug for GraphCx<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GraphCx")
            .field("plugin", &self.plugin)
            .finish_non_exhaustive()
    }
}

/// The entity `key` names, if it parses and exists.
pub(crate) fn resolve(world: &World, key: &str) -> Option<EntityId> {
    if key.len() > MAX_KEY_TEXT {
        return None;
    }
    world.lookup_durable(&key.parse::<DurableKey>().ok()?)
}

impl<'a> GraphCx<'a> {
    /// Reads `world` directly (the caller holds it).
    pub fn over(world: &'a World, plugin: &'a str) -> Self {
        Self {
            source: Source::World(world),
            plugin,
        }
    }

    /// Reads the engine's world, one short read-lock section per call.
    pub fn shared(world: &'a Arc<SharedWorld>, plugin: &'a str) -> Self {
        Self {
            source: Source::Shared(world),
            plugin,
        }
    }

    /// The plugin this context belongs to.
    pub fn plugin(&self) -> &str {
        self.plugin
    }

    /// The engine's world, when this context reads it (a script binding
    /// keeps a handle of its own).
    pub(crate) fn shared_world(&self) -> Option<Arc<SharedWorld>> {
        match self.source {
            Source::Shared(world) => Some(Arc::clone(world)),
            Source::World(_) => None,
        }
    }

    fn read<R>(&self, f: impl FnOnce(&World) -> R) -> R {
        match self.source {
            Source::World(world) => f(world),
            Source::Shared(world) => world.read(|world, _| f(world)),
        }
    }

    /// True when `key` names an entity.
    pub fn exists(&self, key: &str) -> bool {
        self.read(|w| resolve(w, key).is_some())
    }

    /// True when the entity `key` names has the component `name` (built-in
    /// or dynamic).
    pub fn has(&self, key: &str, name: &str) -> bool {
        self.read(|w| resolve(w, key).is_some_and(|id| w.has_named(id, name)))
    }

    /// The value of the dynamic component `name` on `key` (any plugin's;
    /// a built-in component has no JSON value: use [`Self::has`]).
    pub fn value(&self, key: &str, name: &str) -> Option<Value> {
        self.read(|w| w.get_dyn(resolve(w, key)?, name).cloned())
    }

    /// The value of a declared component on `key`, read as `T` (`None`
    /// when absent or when the stored JSON is not a `T`).
    pub fn get<T: DeserializeOwned>(&self, component: &GraphComponent<T>, key: &str) -> Option<T> {
        let value = self.value(key, component.name().as_str())?;
        serde_json::from_value(value).ok()
    }

    /// The names of the components of `key`, sorted (at most
    /// [`MAX_COMPONENT_NAMES`]).
    pub fn components(&self, key: &str) -> Vec<String> {
        self.read(|w| {
            resolve(w, key).map_or_else(Vec::new, |id| {
                w.component_names(id)
                    .into_iter()
                    .take(MAX_COMPONENT_NAMES)
                    .map(|n| n.as_str().to_owned())
                    .collect()
            })
        })
    }

    /// The keys of up to `limit` (at most [`MAX_LIST`]) entities that have
    /// the component `name`, in slot order.
    pub fn keys_with(&self, name: &str, limit: usize) -> Vec<String> {
        let limit = limit.min(MAX_LIST);
        self.read(|w| {
            if limit == 0 || w.count_named(name) == 0 {
                return Vec::new();
            }
            w.entities()
                .filter(|id| w.has_named(*id, name))
                .filter_map(|id| w.durable_key(id))
                .take(limit)
                .map(|k| k.to_string())
                .collect()
        })
    }

    /// The keys of up to `limit` (at most [`MAX_LIST`]) entities related to
    /// `key` by `relation` ([`parse_relation`]) in direction `dir`.
    pub fn neighbors(&self, key: &str, relation: &str, dir: Dir, limit: usize) -> Vec<String> {
        let Some(kind) = parse_relation(relation) else {
            return Vec::new();
        };
        let limit = limit.min(MAX_LIST);
        self.read(|w| {
            let Some(id) = resolve(w, key) else {
                return Vec::new();
            };
            w.neighbors(id, &kind, dir)
                .iter()
                .filter_map(|n| w.durable_key(*n))
                .take(limit)
                .map(|k| k.to_string())
                .collect()
        })
    }
}

/// One write a plugin asked for (by key; validated on apply).
#[derive(Debug, Clone, PartialEq)]
pub enum GraphOp {
    /// Set the dynamic component `name` on `key`.
    Set {
        /// The entity's key text.
        key: String,
        /// The component's full name.
        name: String,
        /// The value.
        value: Value,
    },
    /// Remove the dynamic component `name` from `key`.
    Remove {
        /// The entity's key text.
        key: String,
        /// The component's full name.
        name: String,
    },
    /// Relate `from` to `to` by the plugin kind `kind`.
    Relate {
        /// The source key.
        from: String,
        /// The kind's full name.
        kind: String,
        /// The target key.
        to: String,
    },
    /// Remove that relation.
    Unrelate {
        /// The source key.
        from: String,
        /// The kind's full name.
        kind: String,
        /// The target key.
        to: String,
    },
    /// A write that could not even be described (a value that does not
    /// serialize); always refused.
    Invalid(String),
}

/// The writes of one system run, bounded while they are collected: past
/// [`MAX_BATCH_OPS`] operations or [`MAX_BATCH_BYTES`] bytes nothing more
/// is kept and the batch is marked over its cap (it will be refused).
#[derive(Debug, Clone, Default)]
pub struct GraphOps {
    ops: Vec<GraphOp>,
    bytes: usize,
    over: bool,
}

impl GraphOps {
    /// An empty buffer.
    pub fn new() -> Self {
        Self::default()
    }

    /// Operations kept.
    pub fn len(&self) -> usize {
        self.ops.len()
    }

    /// True when nothing was asked for.
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty() && !self.over
    }

    /// True when the batch went past a cap.
    pub fn is_over_cap(&self) -> bool {
        self.over
    }

    /// The operations, in push order.
    pub fn ops(&self) -> &[GraphOp] {
        &self.ops
    }

    fn push(&mut self, op: GraphOp, bytes: usize) {
        if self.over {
            return;
        }
        let total = self.bytes.saturating_add(bytes);
        if self.ops.len() >= MAX_BATCH_OPS || total > MAX_BATCH_BYTES {
            self.over = true;
            return;
        }
        self.bytes = total;
        self.ops.push(op);
    }

    /// Sets the component `name` (a full name, or a short name of this
    /// plugin's: see [`Self::set_value_in`]) on `key` to `value`.
    pub fn set_value(&mut self, key: &str, name: &str, value: Value) {
        let left = MAX_BATCH_BYTES.saturating_sub(self.bytes);
        let size = json_size(&value, left);
        self.push(
            GraphOp::Set {
                key: key.to_owned(),
                name: name.to_owned(),
                value,
            },
            key.len() + name.len() + size,
        );
    }

    /// Sets a declared component on `key`.
    pub fn set<T: Serialize>(&mut self, component: &GraphComponent<T>, key: &str, value: &T) {
        match serde_json::to_value(value) {
            Ok(value) => self.set_value(key, component.name().as_str(), value),
            Err(e) => self.invalid(&e.to_string()),
        }
    }

    /// Records a write that could not be described (it is refused when
    /// the batch is checked).
    pub fn invalid(&mut self, why: &str) {
        self.push(GraphOp::Invalid(why.to_owned()), 0);
    }

    /// Removes the component `name` from `key`.
    pub fn remove_named(&mut self, key: &str, name: &str) {
        self.push(
            GraphOp::Remove {
                key: key.to_owned(),
                name: name.to_owned(),
            },
            key.len() + name.len(),
        );
    }

    /// Removes a declared component from `key`.
    pub fn remove<T>(&mut self, component: &GraphComponent<T>, key: &str) {
        self.remove_named(key, component.name().as_str());
    }

    /// Relates `from` to `to` by the kind named `kind`.
    pub fn relate_named(&mut self, from: &str, kind: &str, to: &str) {
        self.push(
            GraphOp::Relate {
                from: from.to_owned(),
                kind: kind.to_owned(),
                to: to.to_owned(),
            },
            from.len() + kind.len() + to.len(),
        );
    }

    /// Relates `from` to `to` by a declared kind.
    pub fn relate(&mut self, from: &str, relation: &GraphRelation, to: &str) {
        self.relate_named(from, &relation.name(), to);
    }

    /// Removes the relation `from` → `to` of the kind named `kind`.
    pub fn unrelate_named(&mut self, from: &str, kind: &str, to: &str) {
        self.push(
            GraphOp::Unrelate {
                from: from.to_owned(),
                kind: kind.to_owned(),
                to: to.to_owned(),
            },
            from.len() + kind.len() + to.len(),
        );
    }

    /// Removes a relation of a declared kind.
    pub fn unrelate(&mut self, from: &str, relation: &GraphRelation, to: &str) {
        self.unrelate_named(from, &relation.name(), to);
    }

    /// Moves `other`'s operations after these (the caps hold for the sum).
    pub fn append(&mut self, other: GraphOps) {
        if other.over {
            self.over = true;
        }
        for op in other.ops {
            let bytes = op_bytes(&op);
            self.push(op, bytes);
        }
    }
}

/// The bytes an operation counts against [`MAX_BATCH_BYTES`].
fn op_bytes(op: &GraphOp) -> usize {
    match op {
        GraphOp::Set { key, name, value } => {
            key.len() + name.len() + json_size(value, MAX_BATCH_BYTES)
        }
        GraphOp::Remove { key, name } => key.len() + name.len(),
        GraphOp::Relate { from, kind, to } | GraphOp::Unrelate { from, kind, to } => {
            from.len() + kind.len() + to.len()
        }
        GraphOp::Invalid(_) => 0,
    }
}

/// The serialized size of `value`, counted up to `cap + 1` (no buffer is
/// built; a value past the cap reads `cap + 1`).
fn json_size(value: &Value, cap: usize) -> usize {
    struct Counter {
        n: usize,
        cap: usize,
    }
    impl std::io::Write for Counter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.n = self.n.saturating_add(buf.len());
            if self.n > self.cap {
                Err(std::io::Error::other("over"))
            } else {
                Ok(buf.len())
            }
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut counter = Counter { n: 0, cap };
    match serde_json::to_writer(&mut counter, value) {
        Ok(()) => counter.n,
        Err(_) => cap.saturating_add(1),
    }
}

/// Why a plugin's write was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Violation {
    /// The batch went past [`MAX_BATCH_OPS`] or [`MAX_BATCH_BYTES`]; none
    /// of it was applied.
    #[error("the batch is over its cap ({MAX_BATCH_OPS} operations, {MAX_BATCH_BYTES} bytes)")]
    OverCap,
    /// A component or relation name outside the plugin's namespace
    /// (a built-in, or another plugin's).
    #[error("{0:?} is not in this plugin's namespace")]
    Foreign(String),
    /// A name in the plugin's namespace it never declared.
    #[error("{0:?} was not declared")]
    Undeclared(String),
    /// A key that is not the canonical text of a key.
    #[error("{0:?} is not a key")]
    BadKey(String),
    /// A value the world's caps refuse.
    #[error("bad value: {0}")]
    BadValue(String),
    /// A write that could not be described.
    #[error("invalid operation: {0}")]
    Invalid(String),
}

/// What [`validate`] made of a batch.
#[derive(Debug, Default)]
pub struct Validated {
    /// The commands to apply.
    pub commands: Commands,
    /// The operations refused, with why (the first 16).
    pub violations: Vec<Violation>,
    /// How many were refused in all.
    pub refused: usize,
    /// Operations skipped because their entity does not exist (not a
    /// violation: it may have gone away since the plugin read it).
    pub missing: usize,
}

/// What a plugin declared, as [`validate`] checks it.
#[derive(Debug, Clone, Default)]
pub struct Declared {
    /// The plugin's id.
    pub plugin: String,
    /// Its components' full names.
    pub components: HashSet<String>,
    /// Its relation kinds' full names.
    pub relations: HashSet<String>,
}

impl Declared {
    /// Checks a component or relation name against the namespace and the
    /// declarations in `declared`.
    fn check(&self, name: &str, declared: &HashSet<String>) -> Result<(), Violation> {
        if !name.starts_with(&namespace(&self.plugin)) {
            return Err(Violation::Foreign(cut(name)));
        }
        if !declared.contains(name) {
            return Err(Violation::Undeclared(cut(name)));
        }
        Ok(())
    }
}

/// A name or key shortened for a report.
fn cut(text: &str) -> String {
    text.chars().take(80).collect()
}

/// Turns a plugin's batch into world [`Commands`], refusing everything it
/// may not do (see the module doc). Runs on the world task with the world
/// as it is when the batch's turn comes; bounded by the batch caps.
pub fn validate(declared: &Declared, ops: GraphOps, world: &World) -> Validated {
    let mut out = Validated::default();
    if ops.over {
        out.refuse(Violation::OverCap);
        out.refused = ops.ops.len().max(1);
        return out;
    }
    for op in ops.ops {
        match op {
            GraphOp::Set { key, name, value } => {
                if let Err(v) = declared.check(&name, &declared.components) {
                    out.refuse(v);
                    continue;
                }
                let Ok(comp) = CompName::new(&name) else {
                    out.refuse(Violation::Foreign(cut(&name)));
                    continue;
                };
                let value = match DynComponent::new(comp, value) {
                    Ok(dc) => dc,
                    Err(e) => {
                        out.refuse(Violation::BadValue(e.to_string()));
                        continue;
                    }
                };
                match entity(world, &key) {
                    Ok(Some(id)) => out.commands.set_dyn(id, value.name, value.value),
                    Ok(None) => out.missing += 1,
                    Err(v) => out.refuse(v),
                }
            }
            GraphOp::Remove { key, name } => {
                if let Err(v) = declared.check(&name, &declared.components) {
                    out.refuse(v);
                    continue;
                }
                let Ok(comp) = CompName::new(&name) else {
                    out.refuse(Violation::Foreign(cut(&name)));
                    continue;
                };
                match entity(world, &key) {
                    Ok(Some(id)) => out.commands.remove_dyn(id, comp),
                    Ok(None) => out.missing += 1,
                    Err(v) => out.refuse(v),
                }
            }
            GraphOp::Relate { from, kind, to } => {
                relation(declared, world, &mut out, (&from, &kind, &to), true);
            }
            GraphOp::Unrelate { from, kind, to } => {
                relation(declared, world, &mut out, (&from, &kind, &to), false);
            }
            GraphOp::Invalid(why) => out.refuse(Violation::Invalid(cut(&why))),
        }
    }
    out
}

impl Validated {
    fn refuse(&mut self, v: Violation) {
        self.refused += 1;
        if self.violations.len() < 16 {
            self.violations.push(v);
        }
    }
}

/// Validates one relate (`add`) or unrelate into `out`.
fn relation(
    declared: &Declared,
    world: &World,
    out: &mut Validated,
    (from, kind, to): (&str, &str, &str),
    add: bool,
) {
    if let Err(v) = declared.check(kind, &declared.relations) {
        out.refuse(v);
        return;
    }
    let Some(rel) = parse_relation(kind) else {
        out.refuse(Violation::Foreign(cut(kind)));
        return;
    };
    let ends = entity(world, from).and_then(|a| Ok((a, entity(world, to)?)));
    match ends {
        Ok((Some(a), Some(b))) if add => out.commands.relate(a, rel, b),
        Ok((Some(a), Some(b))) => out.commands.unrelate(a, rel, b),
        Ok(_) => out.missing += 1,
        Err(v) => out.refuse(v),
    }
}

/// The entity `key` names: `Err` when it is not a key, `Ok(None)` when no
/// entity has it.
fn entity(world: &World, key: &str) -> Result<Option<EntityId>, Violation> {
    if key.len() > MAX_KEY_TEXT {
        return Err(Violation::BadKey(cut(key)));
    }
    let parsed = key
        .parse::<DurableKey>()
        .map_err(|_| Violation::BadKey(cut(key)))?;
    Ok(world.lookup_durable(&parsed))
}

/// A graph system: reacts to changes of the world and answers with writes.
///
/// Runs on a task of its own, never on the world task: it reads through a
/// [`GraphCx`] (each read a short lock section) and returns [`GraphOps`],
/// which are validated and applied as a later batch. One run is timed
/// against [`NATIVE_RUN_BUDGET`]; a run over it, a panic or a refused batch
/// is a strike, and [`STRIKES_TO_DISABLE`] strikes disable the plugin.
pub trait GraphSystem: Send + Sync {
    /// Surface metadata.
    fn meta(&self) -> &SurfaceMeta;

    /// What it reacts to (asked once, at registration).
    fn interest(&self) -> GraphInterest;

    /// Reacts to `changes` (the coalesced changes it asked for since its
    /// last run, or one [`ChangeKind::Resync`]).
    fn run(&self, cx: &GraphCx<'_>, changes: &[PluginChange], out: &mut GraphOps);
}

/// One pivot row a plugin offers: an action on an entity, by id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PivotItem {
    /// The plugin-local id handed back to [`GraphPivotProvider::invoke`].
    pub id: String,
    /// What the row says.
    pub label: String,
    /// The section it sits in (default [`PivotGroup::Related`]).
    pub group: PivotGroup,
}

impl PivotItem {
    /// A row in the Related section.
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            group: PivotGroup::Related,
        }
    }
}

/// "Entities with component X offer action Y": pivot rows from a plugin.
pub trait GraphPivotProvider: Send + Sync {
    /// Surface metadata.
    fn meta(&self) -> &SurfaceMeta;

    /// The components an entity must all have to be asked (full names;
    /// asked once, at registration). Empty: every entity.
    fn requires(&self) -> Vec<String>;

    /// The rows for the entity `entity_key` (at most [`MAX_PIVOT_ITEMS`]
    /// are kept).
    fn pivots(&self, cx: &GraphCx<'_>, entity_key: &str) -> Vec<PivotItem>;

    /// What selecting row `item` on `entity_key` does: effects the front
    /// end carries out (a notice, the clipboard, the Transmuter), exactly
    /// like a context-menu item's. Never a send.
    fn invoke(&self, item: &str, entity_key: &str) -> Vec<PluginEffect> {
        let _ = (item, entity_key);
        Vec::new()
    }
}

#[cfg(test)]
#[path = "graph_tests.rs"]
mod tests;
