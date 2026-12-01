//! The entity-graph world (design `docs/arch/entity-graph-ecs.md` §5): an
//! in-memory entity/component/relation store with natural-key identity.
//!
//! - [`EntityId`]: a generational, session-local handle; a stale id never
//!   resolves.
//! - [`Component`]: typed data in one [`SparseSet`] per type;
//!   [`DynComponent`]: runtime-named JSON values for plugins.
//! - [`Relation`]/[`RelKind`]: typed edges, indexed in both directions.
//! - [`EntityKey`]: the natural key an entity is found by; `upsert` is
//!   idempotent and several keys (aliases) may name one entity.
//! - [`Commands`] → [`World::apply`] → [`ChangeLog`]: the only way to change
//!   a world. Commands run in push order; a failing command is skipped and
//!   reported, never a panic.
//! - Queries ([`World::query`]), traversal ([`World::ancestors`],
//!   [`World::path`]) and [`PivotProvider`]s read it.
//!
//! Derived data is written by **systems** ([`systems`]): functions over
//! the world driven by the [`ChangeLog`], registered by the component
//! modules in [`components`].
//!
//! Pure data and logic: no I/O, no async runtime, no SQLite, no terminal.
//! The engine owns one instance per open project (EG2): see
//! [`crate::graph::SharedWorld`] and [`crate::graph::feed`].

mod apply;
mod change;
mod commands;
mod component;
pub mod components;
mod entity;
mod key;
mod key_index;
mod key_parts;
mod key_text;
mod persist;
mod pivot;
mod query;
mod relation;
mod storage;
mod stores;
pub mod systems;

#[cfg(test)]
mod tests;

use std::fmt;

use serde_json::Value;

pub use change::{ChangeLog, GraphChange, RejectReason, Rejected};
pub use commands::{Commands, Handle, KeySpec, Target};
pub use component::{
    CompName, Component, ComponentRegistry, DynComponent, DynError, NameError, RegistryError,
    DYN_MAX_BYTES, DYN_MAX_DEPTH, DYN_NAMESPACE, MAX_NAME_LEN,
};
pub use entity::EntityId;
pub use key::{
    EndpointPath, EntityKey, HostKey, Key, KeyError, KeyKind, Label, Method, ParamLocation,
    ParamName, MAX_LABEL_LEN, MAX_METHOD_LEN, MAX_PARAM_NAME_LEN, MAX_PATH_LEN,
};
pub use key_index::KeyIndex;
pub use key_text::DurableKey;
pub use persist::{is_dynamic, PersistEntry, PersistRegistry, Persistent, DYN_VERSION};
pub use pivot::{
    AssetRows, PivotCx, PivotEnv, PivotProvider, PivotRegistry, ProviderFailure, MAX_WANTED_COUNTS,
};
pub use query::{Hit, PathOutcome, Query, QuerySet};
pub use relation::{Dir, RelKind, RelName, Relation, RelationIndex};
pub use storage::SparseSet;

use entity::Allocator;
use stores::Stores;

/// Hard limits of a world. Past a child cap the child is not created and the
/// parent gets a [`components::Truncated`] marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorldCaps {
    /// Most endpoint keys under one port.
    pub endpoints_per_port: usize,
    /// Most parameter keys under one endpoint.
    pub params_per_endpoint: usize,
    /// Largest serialized dynamic component value, in bytes.
    pub dyn_bytes: usize,
    /// Deepest nesting of a dynamic component value.
    pub dyn_depth: usize,
    /// Longest path [`World::path`] looks for (a larger request is clamped).
    pub path_depth: usize,
    /// Most entities [`World::path`] visits before giving up.
    pub path_visits: usize,
    /// Most endpoint entities in the whole world (unique paths are
    /// otherwise unbounded: 5,000 per port times any number of ports). Past
    /// it no endpoint is created and the world is marked
    /// ([`World::endpoints_truncated`]).
    pub endpoints_total: usize,
}

impl Default for WorldCaps {
    fn default() -> Self {
        Self {
            endpoints_per_port: 5_000,
            params_per_endpoint: 64,
            dyn_bytes: DYN_MAX_BYTES,
            dyn_depth: DYN_MAX_DEPTH,
            path_depth: 6,
            path_visits: 10_000,
            endpoints_total: 200_000,
        }
    }
}

impl WorldCaps {
    /// The cap on children of kind `kind` under one parent, if it has one.
    pub fn child_cap(&self, kind: KeyKind) -> Option<usize> {
        match kind {
            KeyKind::Endpoint => Some(self.endpoints_per_port),
            KeyKind::Param => Some(self.params_per_endpoint),
            _ => None,
        }
    }
}

/// One project's entity graph, in memory.
#[derive(Default)]
pub struct World {
    alloc: Allocator,
    stores: Stores,
    relations: RelationIndex,
    keys: KeyIndex,
    caps: WorldCaps,
    version: u64,
    /// Live endpoint entities (kept by `apply`; see
    /// [`WorldCaps::endpoints_total`]).
    endpoints: usize,
    /// Set once the world-wide endpoint cap refused an endpoint.
    endpoints_truncated: bool,
}

impl fmt::Debug for World {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("World")
            .field("entities", &self.alloc.len())
            .field("relations", &self.relations.len())
            .field("keys", &self.keys.len())
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

impl World {
    /// An empty world with the default caps.
    pub fn new() -> Self {
        Self::default()
    }

    /// An empty world with these caps.
    pub fn with_caps(caps: WorldCaps) -> Self {
        Self {
            caps,
            ..Self::default()
        }
    }

    /// Registers component type `C` up front (a first `set` registers it
    /// too). Refuses a name another type or a dynamic component uses.
    pub fn register<C: Component>(&mut self) -> Result<(), RegistryError> {
        self.stores.register::<C>()
    }

    /// The name ↔ type table.
    pub fn registry(&self) -> &ComponentRegistry {
        &self.stores.registry
    }

    /// The caps in force.
    pub fn caps(&self) -> &WorldCaps {
        &self.caps
    }

    /// Bumped once per [`Self::apply`] that changed something.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Number of live endpoint entities.
    pub fn endpoint_count(&self) -> usize {
        self.endpoints
    }

    /// True once [`WorldCaps::endpoints_total`] refused an endpoint: the
    /// world holds fewer endpoints than the project's traffic names, and
    /// counts of them read `N+` (the world-level twin of
    /// [`components::Truncated`]). Cleared only by a rebuild.
    pub fn endpoints_truncated(&self) -> bool {
        self.endpoints_truncated
    }

    /// Number of live entities.
    pub fn len(&self) -> usize {
        self.alloc.len()
    }

    /// True when the world holds no entity.
    pub fn is_empty(&self) -> bool {
        self.alloc.len() == 0
    }

    /// True while `id` names a live entity.
    pub fn is_alive(&self, id: EntityId) -> bool {
        self.alloc.is_alive(id)
    }

    /// Every live entity, in slot order.
    pub fn entities(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.alloc.iter()
    }

    /// Component `C` of `id`.
    pub fn get<C: Component>(&self, id: EntityId) -> Option<&C> {
        if !self.alloc.is_alive(id) {
            return None;
        }
        self.stores.typed::<C>()?.get(id.index())
    }

    /// True when `id` has component `C`.
    pub fn has<C: Component>(&self, id: EntityId) -> bool {
        self.get::<C>(id).is_some()
    }

    /// The dynamic component `name` of `id`.
    pub fn get_dyn(&self, id: EntityId, name: &str) -> Option<&Value> {
        if !self.alloc.is_alive(id) {
            return None;
        }
        self.stores.get_dyn(name, id.index())
    }

    /// True when `id` has the component (typed or dynamic) named `name`.
    pub fn has_named(&self, id: EntityId, name: &str) -> bool {
        self.alloc.is_alive(id) && self.stores.has_named(id.index(), name)
    }

    /// The names of every component of `id`, sorted.
    pub fn component_names(&self, id: EntityId) -> Vec<CompName> {
        if !self.alloc.is_alive(id) {
            return Vec::new();
        }
        self.stores.names_of(id.index())
    }

    /// Number of entities with the component named `name`.
    pub fn count_named(&self, name: &str) -> usize {
        self.stores.count_named(name)
    }

    /// Every `(entity, value)` of component `C`, in storage order.
    pub fn iter<C: Component>(&self) -> impl Iterator<Item = (EntityId, &C)> {
        self.stores
            .typed::<C>()
            .into_iter()
            .flat_map(SparseSet::iter)
            .filter_map(|(index, value)| Some((self.alloc.id_at(index)?, value)))
    }

    /// The entity `key` names.
    pub fn lookup(&self, key: &EntityKey) -> Option<EntityId> {
        self.keys.get(key)
    }

    /// The entity a durable key names (resolving its parents on the way).
    pub fn lookup_durable(&self, key: &DurableKey) -> Option<EntityId> {
        let parent = match key.parent() {
            Some(parent) => Some(self.lookup_durable(parent)?),
            None => None,
        };
        let key = key
            .key()
            .clone()
            .try_map_parent(|_| parent.ok_or(()))
            .ok()?;
        self.keys.get(&key)
    }

    /// Every key of `id`, in the order they were added.
    pub fn keys_of(&self, id: EntityId) -> &[EntityKey] {
        self.keys.keys(id)
    }

    /// What sort of entity `id` is (read from its keys).
    pub fn kind_of(&self, id: EntityId) -> Option<KeyKind> {
        self.keys.kind_of(id)
    }

    /// The session-independent key of `id`: its primary key with every
    /// parent spelled by the parent's primary key.
    pub fn durable_key(&self, id: EntityId) -> Option<DurableKey> {
        let key = self.keys.primary(id)?.clone();
        let key = key.try_map_parent(|parent| self.durable_key(parent).map(Box::new).ok_or(()));
        DurableKey::new(key.ok()?).ok()
    }

    /// The key index (read-only).
    pub fn key_index(&self) -> &KeyIndex {
        &self.keys
    }

    /// The relation index (read-only).
    pub fn relations(&self) -> &RelationIndex {
        &self.relations
    }

    /// The neighbours of `id` over `kind` in direction `dir`, in insertion
    /// order. A lookup; empty for a stale id.
    pub fn neighbors(&self, id: EntityId, kind: &RelKind, dir: Dir) -> &[EntityId] {
        self.relations.neighbors(id, kind, dir)
    }

    /// True when a `kind` relation arrives at `id`.
    pub fn has_incoming(&self, id: EntityId, kind: &RelKind) -> bool {
        !self.relations.neighbors(id, kind, Dir::In).is_empty()
    }

    /// True when a `kind` relation leaves `id`.
    pub fn has_outgoing(&self, id: EntityId, kind: &RelKind) -> bool {
        !self.relations.neighbors(id, kind, Dir::Out).is_empty()
    }

    /// The pivots every matching provider of `registry` offers on `id`.
    pub fn pivots(&self, registry: &PivotRegistry, id: EntityId) -> Vec<crate::graph::Pivot> {
        registry.pivots(self, id).0
    }
}
