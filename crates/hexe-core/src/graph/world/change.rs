//! What an applied batch changed: [`GraphChange`], the coalesced
//! [`ChangeLog`] and the commands it refused (design 5.6).

use std::collections::{BTreeSet, HashMap, HashSet};

use super::commands::Handle;
use super::component::{CompName, Component, DynError, RegistryError};
use super::entity::EntityId;
use super::key::KeyKind;
use super::relation::Relation;

/// One change to the world.
///
/// A removed or merged-away entity takes its components, keys and relations
/// with it: those are implied by [`GraphChange::EntityRemoved`] /
/// [`GraphChange::EntityMerged`] and not listed one by one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphChange {
    /// A new entity.
    EntityAdded(EntityId),
    /// An entity was despawned.
    EntityRemoved(EntityId),
    /// `from` was merged into `into` and no longer exists.
    EntityMerged {
        /// The entity that is gone.
        from: EntityId,
        /// The entity that now carries its components, keys and relations.
        into: EntityId,
    },
    /// A component was added or its value changed.
    ComponentSet {
        /// The entity.
        entity: EntityId,
        /// The component's name.
        component: CompName,
    },
    /// A component was removed.
    ComponentRemoved {
        /// The entity.
        entity: EntityId,
        /// The component's name.
        component: CompName,
    },
    /// A relation was added.
    RelationAdded(Relation),
    /// A relation was removed.
    RelationRemoved(Relation),
}

/// Why a command was skipped.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RejectReason {
    /// The target entity no longer exists.
    #[error("the entity no longer exists")]
    StaleEntity,
    /// The handle's upsert failed, or the handle is from another buffer.
    #[error("the handle did not resolve to an entity")]
    UnresolvedHandle,
    /// A child cap refused the upsert; the parent is marked `Truncated`.
    #[error("the parent already has {max} {kind:?} children")]
    CapExceeded {
        /// The child kind.
        kind: KeyKind,
        /// The cap in force.
        max: usize,
    },
    /// A child key under an entity of the wrong kind, an alias of another
    /// kind, or a merge of two entities of different kinds.
    #[error("key kind mismatch")]
    KindMismatch,
    /// The alias key already resolves to another entity (merge them).
    #[error("the key already names another entity")]
    KeyTaken,
    /// A relation or merge from an entity to itself.
    #[error("an entity cannot be related to or merged into itself")]
    SelfReference,
    /// The dynamic component value or name was refused.
    #[error(transparent)]
    Dyn(#[from] DynError),
    /// The component type could not be registered.
    #[error(transparent)]
    Registry(#[from] RegistryError),
    /// Every entity slot is in use.
    #[error("the world is full")]
    Exhausted,
}

/// A skipped command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejected {
    /// The command's position in its buffer (push order, from 0).
    pub index: usize,
    /// Why it was skipped.
    pub reason: RejectReason,
}

/// The result of one [`super::World::apply`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChangeLog {
    pub(super) version: u64,
    pub(super) changed: bool,
    pub(super) changes: Vec<GraphChange>,
    pub(super) aliased: Vec<EntityId>,
    pub(super) rejected: Vec<Rejected>,
    pub(super) handles: Vec<Option<EntityId>>,
}

impl ChangeLog {
    /// Several logs, in apply order, as one: the changes folded together
    /// as if they had been one batch (see [`coalesce`]: an entity added in
    /// one log and removed in a later one leaves no trace). The handles are
    /// those of the **first** log (a caller that applied a buffer and then
    /// follow-up batches can still resolve its own upserts); each rejection
    /// keeps the index it had in its own buffer.
    pub fn join(logs: Vec<ChangeLog>) -> ChangeLog {
        let mut logs = logs.into_iter();
        let Some(mut out) = logs.next() else {
            return ChangeLog::default();
        };
        let mut rest = logs.peekable();
        if rest.peek().is_none() {
            return out;
        }
        let mut raw = std::mem::take(&mut out.changes);
        let mut aliased: HashSet<EntityId> = out.aliased.iter().copied().collect();
        for log in rest {
            out.version = out.version.max(log.version);
            out.changed |= log.changed;
            raw.extend(log.changes);
            for id in log.aliased {
                if aliased.insert(id) {
                    out.aliased.push(id);
                }
            }
            out.rejected.extend(log.rejected);
        }
        out.changes = coalesce(raw);
        out
    }

    /// True when the log carries nothing a system could react to: no
    /// change and no new alias key.
    pub fn is_quiet(&self) -> bool {
        self.changes.is_empty() && self.aliased.is_empty()
    }

    /// The world's version after the batch.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// True when the batch changed the world (the version moved).
    pub fn changed(&self) -> bool {
        self.changed
    }

    /// The coalesced changes, in apply order.
    pub fn changes(&self) -> &[GraphChange] {
        &self.changes
    }

    /// The entities that gained an alias key in the batch (a new key has no
    /// [`GraphChange`] of its own). One of them may have been removed or
    /// merged away later in the same batch: check it is alive.
    pub fn aliased(&self) -> &[EntityId] {
        &self.aliased
    }

    /// The commands that were skipped, in push order.
    pub fn rejected(&self) -> &[Rejected] {
        &self.rejected
    }

    /// The entity an upsert of this batch resolved to.
    pub fn entity(&self, handle: Handle) -> Option<EntityId> {
        self.handles.get(handle.slot()).copied().flatten()
    }

    /// Entities added by the batch (and still alive after it).
    pub fn added(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.changes.iter().filter_map(|c| match c {
            GraphChange::EntityAdded(id) => Some(*id),
            _ => None,
        })
    }

    /// Entities despawned by the batch.
    pub fn removed(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.changes.iter().filter_map(|c| match c {
            GraphChange::EntityRemoved(id) => Some(*id),
            _ => None,
        })
    }

    /// `(from, into)` of every merge in the batch.
    pub fn merged(&self) -> impl Iterator<Item = (EntityId, EntityId)> + '_ {
        self.changes.iter().filter_map(|c| match c {
            GraphChange::EntityMerged { from, into } => Some((*from, *into)),
            _ => None,
        })
    }

    /// Entities whose component named `name` was set.
    pub fn set_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = EntityId> + 'a {
        self.changes.iter().filter_map(move |c| match c {
            GraphChange::ComponentSet { entity, component } if component.as_str() == name => {
                Some(*entity)
            }
            _ => None,
        })
    }

    /// Entities whose component `C` was set.
    pub fn set_of<C: Component>(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.set_named(C::NAME)
    }

    /// Entities whose component `C` was removed.
    pub fn removed_of<C: Component>(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.changes.iter().filter_map(|c| match c {
            GraphChange::ComponentRemoved { entity, component }
                if component.as_str() == C::NAME =>
            {
                Some(*entity)
            }
            _ => None,
        })
    }

    /// Every component name the batch set or removed (what a coalescing
    /// "graph changed" notice would carry).
    pub fn touched(&self) -> BTreeSet<&CompName> {
        self.changes
            .iter()
            .filter_map(|c| match c {
                GraphChange::ComponentSet { component, .. }
                | GraphChange::ComponentRemoved { component, .. } => Some(component),
                _ => None,
            })
            .collect()
    }
}

/// Folds one batch's raw change list (design 5.6, "Coalescing"):
///
/// - an entity added and then removed (or merged away) in the batch leaves
///   no trace: every change naming it is dropped; a merge *into* such an
///   entity is reported as a merge into wherever that one was merged in
///   turn, or as a removal when it was despawned;
/// - for one component on one entity only the last set/removed survives, so
///   several sets fold to one `ComponentSet`; likewise the last
///   added/removed of one relation;
/// - component and relation changes on an entity the batch removed are
///   dropped (its id resolves to nothing by the time anyone reads the log).
pub(super) fn coalesce(raw: Vec<GraphChange>) -> Vec<GraphChange> {
    let mut added: HashSet<EntityId> = HashSet::new();
    let mut gone: HashSet<EntityId> = HashSet::new();
    let mut last_comp: HashMap<(EntityId, &CompName), usize> = HashMap::new();
    let mut last_rel: HashMap<&Relation, usize> = HashMap::new();
    for (i, change) in raw.iter().enumerate() {
        match change {
            GraphChange::EntityAdded(id) => {
                added.insert(*id);
            }
            GraphChange::EntityRemoved(id) | GraphChange::EntityMerged { from: id, .. } => {
                gone.insert(*id);
            }
            GraphChange::ComponentSet { entity, component }
            | GraphChange::ComponentRemoved { entity, component } => {
                last_comp.insert((*entity, component), i);
            }
            GraphChange::RelationAdded(rel) | GraphChange::RelationRemoved(rel) => {
                last_rel.insert(rel, i);
            }
        }
    }
    let ephemeral = |id: &EntityId| added.contains(id) && gone.contains(id);
    // Where each merged-away entity went (an id merges away at most once).
    let merged_to: HashMap<EntityId, EntityId> = raw
        .iter()
        .filter_map(|c| match c {
            GraphChange::EntityMerged { from, into } => Some((*from, *into)),
            _ => None,
        })
        .collect();
    let mut keep = vec![false; raw.len()];
    let mut rewrite: HashMap<usize, GraphChange> = HashMap::new();
    for (i, change) in raw.iter().enumerate() {
        let kept = match change {
            GraphChange::EntityAdded(id) | GraphChange::EntityRemoved(id) => !ephemeral(id),
            GraphChange::EntityMerged { from, into } if !ephemeral(from) && ephemeral(into) => {
                // Merged into something that came and went within the batch:
                // follow that one's own merges to where the data now lives.
                // Each hop is a distinct merged-away id, so `len` hops bound it.
                let mut target = *into;
                for _ in 0..merged_to.len() {
                    match merged_to.get(&target) {
                        Some(next) if ephemeral(&target) => target = *next,
                        _ => break,
                    }
                }
                let folded = if ephemeral(&target) {
                    // It ended in a removal: all a reader can use is that
                    // `from` is gone.
                    GraphChange::EntityRemoved(*from)
                } else {
                    GraphChange::EntityMerged {
                        from: *from,
                        into: target,
                    }
                };
                rewrite.insert(i, folded);
                true
            }
            GraphChange::EntityMerged { from, .. } => !ephemeral(from),
            GraphChange::ComponentSet { entity, component }
            | GraphChange::ComponentRemoved { entity, component } => {
                !gone.contains(entity) && last_comp.get(&(*entity, component)) == Some(&i)
            }
            GraphChange::RelationAdded(rel) | GraphChange::RelationRemoved(rel) => {
                !gone.contains(&rel.from)
                    && !gone.contains(&rel.to)
                    && last_rel.get(rel) == Some(&i)
            }
        };
        if let Some(slot) = keep.get_mut(i) {
            *slot = kept;
        }
    }
    drop(last_comp);
    drop(last_rel);
    raw.into_iter()
        .enumerate()
        .filter(|(i, _)| keep.get(*i).copied().unwrap_or(false))
        .map(|(i, change)| rewrite.remove(&i).unwrap_or(change))
        .collect()
}
