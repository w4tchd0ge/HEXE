//! [`World::apply`]: the one mutation entry point (design 5.6), with the
//! private mutators behind it — upsert, despawn (cascading to key-children)
//! and entity merge (design 5.5, "Merging").

use std::collections::{HashMap, VecDeque};

use super::change::{coalesce, ChangeLog, GraphChange, RejectReason, Rejected};
use super::commands::{Command, Commands, KeySpec, Target};
use super::component::CompName;
use super::components::Truncated;
use super::entity::EntityId;
use super::key::{EntityKey, KeyKind};
use super::relation::{RelKind, Relation};
use super::World;

/// The state of one `apply` call.
struct Run {
    raw: Vec<GraphChange>,
    handles: Vec<Option<EntityId>>,
    /// A change with no `GraphChange` of its own happened (a new alias key).
    touched: bool,
    /// The entities that gained an alias key, in order.
    aliased: Vec<EntityId>,
}

impl World {
    /// Runs `commands` in push order and returns what changed. A command
    /// that fails (stale id, cap exceeded, …) is skipped and listed in
    /// [`ChangeLog::rejected`]; the rest of the batch still runs.
    pub fn apply(&mut self, commands: Commands) -> ChangeLog {
        let mut run = Run {
            raw: Vec::new(),
            handles: vec![None; commands.handles as usize],
            touched: false,
            aliased: Vec::new(),
        };
        let mut rejected = Vec::new();
        for (index, command) in commands.list.into_iter().enumerate() {
            if let Err(reason) = self.run_command(command, &mut run) {
                rejected.push(Rejected { index, reason });
            }
        }
        let changed = run.touched || !run.raw.is_empty();
        if changed {
            self.version = self.version.saturating_add(1);
        }
        ChangeLog {
            version: self.version,
            changed,
            changes: coalesce(run.raw),
            aliased: run.aliased,
            rejected,
            handles: run.handles,
        }
    }

    /// The live entity `target` names.
    fn resolve(&self, target: Target, run: &Run) -> Result<EntityId, RejectReason> {
        let id = match target {
            Target::Id(id) => id,
            Target::Handle(handle) => run
                .handles
                .get(handle.slot())
                .copied()
                .flatten()
                .ok_or(RejectReason::UnresolvedHandle)?,
        };
        if self.alloc.is_alive(id) {
            Ok(id)
        } else {
            Err(RejectReason::StaleEntity)
        }
    }

    /// A spec with its parent target resolved to a live entity.
    fn resolve_key(&self, spec: KeySpec, run: &Run) -> Result<EntityKey, RejectReason> {
        spec.try_map_parent(|parent| self.resolve(parent, run))
    }

    fn run_command(&mut self, command: Command, run: &mut Run) -> Result<(), RejectReason> {
        match command {
            Command::Upsert { spec, handle } => {
                let key = self.resolve_key(spec, run)?;
                let id = self.upsert_key(key, run)?;
                if let Some(slot) = run.handles.get_mut(handle.slot()) {
                    *slot = Some(id);
                }
            }
            Command::Set { target, name, op } => {
                let entity = self.resolve(target, run)?;
                if op(&mut self.stores, entity.index())? {
                    run.raw.push(GraphChange::ComponentSet {
                        entity,
                        component: CompName::from_static(name),
                    });
                }
            }
            Command::SetDyn {
                target,
                name,
                value,
            } => {
                let entity = self.resolve(target, run)?;
                let (bytes, depth) = (self.caps.dyn_bytes, self.caps.dyn_depth);
                if self
                    .stores
                    .set_dyn(entity.index(), name.clone(), value, bytes, depth)?
                {
                    run.raw.push(GraphChange::ComponentSet {
                        entity,
                        component: name,
                    });
                }
            }
            Command::Remove { target, ty, name } => {
                let entity = self.resolve(target, run)?;
                if self.stores.remove(ty, entity.index()) {
                    run.raw.push(GraphChange::ComponentRemoved {
                        entity,
                        component: CompName::from_static(name),
                    });
                }
            }
            Command::RemoveDyn { target, name } => {
                let entity = self.resolve(target, run)?;
                if self.stores.remove_dyn(&name, entity.index()) {
                    run.raw.push(GraphChange::ComponentRemoved {
                        entity,
                        component: name,
                    });
                }
            }
            Command::Relate { from, kind, to } => {
                let rel = Relation::new(self.resolve(from, run)?, kind, self.resolve(to, run)?);
                if rel.from == rel.to {
                    return Err(RejectReason::SelfReference);
                }
                self.relate(rel, run);
            }
            Command::Unrelate { from, kind, to } => {
                let rel = Relation::new(self.resolve(from, run)?, kind, self.resolve(to, run)?);
                if self.relations.remove(&rel) {
                    run.raw.push(GraphChange::RelationRemoved(rel));
                }
            }
            Command::AddAlias { target, spec } => {
                let entity = self.resolve(target, run)?;
                let key = self.resolve_key(spec, run)?;
                self.add_alias(entity, key, run)?;
            }
            Command::Merge { from, into } => {
                let (from, into) = (self.resolve(from, run)?, self.resolve(into, run)?);
                self.merge_entities(from, into, run)?;
            }
            Command::Despawn { target } => {
                let entity = self.resolve(target, run)?;
                self.despawn(entity, run);
            }
        }
        Ok(())
    }

    /// Adds `rel`, logging it when it is new.
    fn relate(&mut self, rel: Relation, run: &mut Run) {
        if self.relations.add(rel.clone()) {
            run.raw.push(GraphChange::RelationAdded(rel));
        }
    }

    /// A child key must sit under a live parent of the kind above its own.
    fn check_parent(&self, key: &EntityKey) -> Result<(), RejectReason> {
        let Some(parent) = key.parent() else {
            return Ok(());
        };
        if !self.alloc.is_alive(*parent) {
            return Err(RejectReason::StaleEntity);
        }
        if self.keys.kind_of(*parent) != key.kind().parent_kind() {
            return Err(RejectReason::KindMismatch);
        }
        Ok(())
    }

    /// Finds or creates the entity `key` names (idempotent).
    fn upsert_key(&mut self, key: EntityKey, run: &mut Run) -> Result<EntityId, RejectReason> {
        if let Some(id) = self.keys.get(&key) {
            return Ok(id);
        }
        self.check_parent(&key)?;
        self.check_child_cap(&key, run)?;
        let endpoint = key.kind() == KeyKind::Endpoint;
        if endpoint && self.endpoints >= self.caps.endpoints_total {
            // The world-wide cap (EG4): no entity, and the world says so.
            if !self.endpoints_truncated {
                self.endpoints_truncated = true;
                run.touched = true;
            }
            return Err(RejectReason::CapExceeded {
                kind: KeyKind::Endpoint,
                max: self.caps.endpoints_total,
            });
        }
        let parent = key.parent().copied();
        let id = self.alloc.alloc().ok_or(RejectReason::Exhausted)?;
        if endpoint {
            self.endpoints += 1;
        }
        self.keys.insert(key, id);
        run.raw.push(GraphChange::EntityAdded(id));
        if let Some(parent) = parent {
            self.relate(Relation::new(parent, RelKind::Contains, id), run);
        }
        Ok(id)
    }

    /// Keeps the endpoint count when `entity` is about to be freed (call it
    /// before its keys are taken). An entity whose last key was taken away
    /// earlier in the same call has its kind in `keyless`, recorded then:
    /// the count drops **only when an entity is freed**, never when it
    /// goes keyless, because a keyless child can get keys back from a
    /// later merge in the same cascade and survive or be freed later (QA,
    /// EG4 review: counting at both points dropped one endpoint twice).
    fn forget_endpoint(&mut self, entity: EntityId, keyless: &HashMap<EntityId, KeyKind>) {
        let kind = self
            .keys
            .kind_of(entity)
            .or_else(|| keyless.get(&entity).copied());
        if kind == Some(KeyKind::Endpoint) {
            self.endpoints = self.endpoints.saturating_sub(1);
        }
    }

    /// Refuses a new child key past its parent's cap (design 5.5, "Caps"),
    /// marking the parent [`Truncated`]. Upserts and aliases both add child
    /// keys, so both go through here.
    fn check_child_cap(&mut self, key: &EntityKey, run: &mut Run) -> Result<(), RejectReason> {
        let (Some(parent), Some(max)) = (key.parent().copied(), self.caps.child_cap(key.kind()))
        else {
            return Ok(());
        };
        if self.keys.children(parent).len() < max {
            return Ok(());
        }
        if self.stores.set(parent.index(), Truncated)? {
            run.raw.push(GraphChange::ComponentSet {
                entity: parent,
                component: CompName::of::<Truncated>(),
            });
        }
        Err(RejectReason::CapExceeded {
            kind: key.kind(),
            max,
        })
    }

    /// Makes `key` another key of `entity`.
    fn add_alias(
        &mut self,
        entity: EntityId,
        key: EntityKey,
        run: &mut Run,
    ) -> Result<(), RejectReason> {
        if self.keys.kind_of(entity) != Some(key.kind()) {
            return Err(RejectReason::KindMismatch);
        }
        match self.keys.get(&key) {
            Some(holder) if holder == entity => return Ok(()),
            Some(_) => return Err(RejectReason::KeyTaken),
            None => {}
        }
        self.check_parent(&key)?;
        self.check_child_cap(&key, run)?;
        let parent = key.parent().copied();
        self.keys.insert(key, entity);
        run.touched = true;
        if !run.aliased.contains(&entity) {
            run.aliased.push(entity);
        }
        if let Some(parent) = parent {
            self.relate(Relation::new(parent, RelKind::Contains, entity), run);
        }
        Ok(())
    }

    /// Removes `id` and, transitively, every entity left without a key
    /// because its keys sat under a removed parent.
    fn despawn(&mut self, id: EntityId, run: &mut Run) {
        let mut work = vec![id];
        let mut keyless: HashMap<EntityId, KeyKind> = HashMap::new();
        while let Some(entity) = work.pop() {
            if !self.alloc.is_alive(entity) {
                continue;
            }
            for child_key in self.keys.take_children(entity) {
                if let Some(child) = self.keys.remove(&child_key) {
                    if self.keys.keys(child).is_empty() {
                        // Its kind can no longer be read from its keys.
                        keyless.insert(child, child_key.kind());
                        work.push(child);
                    }
                }
            }
            self.forget_endpoint(entity, &keyless);
            self.keys.take_entity(entity);
            self.relations.remove_entity(entity);
            self.stores.remove_all(entity.index());
            self.alloc.free(entity);
            run.raw.push(GraphChange::EntityRemoved(entity));
        }
    }

    /// Merges `from` into `into` (design 5.5): components, relations, keys,
    /// and — where both had a child under the same key — the children too.
    fn merge_entities(
        &mut self,
        from: EntityId,
        into: EntityId,
        run: &mut Run,
    ) -> Result<(), RejectReason> {
        if from == into {
            return Err(RejectReason::SelfReference);
        }
        // Same kind only: parents are always of the kind above (see
        // `check_parent`), so neither entity can be the other's ancestor.
        if self.keys.kind_of(from) != self.keys.kind_of(into) {
            return Err(RejectReason::KindMismatch);
        }
        // Where an entity merged away during this call went.
        let mut forward: HashMap<EntityId, EntityId> = HashMap::new();
        let follow = |forward: &HashMap<EntityId, EntityId>, mut id: EntityId| {
            // Each hop leads to an entity merged later, so this ends.
            while let Some(next) = forward.get(&id) {
                id = *next;
            }
            id
        };
        let mut work = VecDeque::from([(from, into)]);
        // Children whose last key was taken here, with their kind.
        let mut keyless: HashMap<EntityId, KeyKind> = HashMap::new();
        while let Some((a, b)) = work.pop_front() {
            let (a, b) = (follow(&forward, a), follow(&forward, b));
            if a == b || !self.alloc.is_alive(a) || !self.alloc.is_alive(b) {
                continue;
            }
            for component in self.stores.merge_move(a.index(), b.index()) {
                run.raw.push(GraphChange::ComponentSet {
                    entity: b,
                    component,
                });
            }
            for rel in self.relations.remove_entity(a) {
                let moved = Relation::new(
                    if rel.from == a { b } else { rel.from },
                    rel.kind,
                    if rel.to == a { b } else { rel.to },
                );
                // `add` drops what became a self-relation or a duplicate.
                self.relate(moved, run);
            }
            self.forget_endpoint(a, &keyless);
            for key in self.keys.take_entity(a) {
                self.keys.insert(key, b);
            }
            for child_key in self.keys.take_children(a) {
                let Some(child) = self.keys.remove(&child_key) else {
                    continue;
                };
                let moved = child_key.with_parent(&b);
                match self.keys.get(&moved) {
                    Some(twin) if twin == child => {}
                    // Both parents had this child: the two children merge.
                    Some(twin) => {
                        if self.keys.keys(child).is_empty() {
                            keyless.insert(child, moved.kind());
                        }
                        work.push_back((child, twin));
                    }
                    // Not capped: a merge never drops data, so the survivor
                    // may end above a child cap (only new keys are refused).
                    None => self.keys.insert(moved, child),
                }
            }
            self.stores.remove_all(a.index());
            self.alloc.free(a);
            forward.insert(a, b);
            run.raw.push(GraphChange::EntityMerged { from: a, into: b });
        }
        Ok(())
    }
}
