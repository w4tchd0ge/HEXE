//! Typed relations between entities and their two-way index (design 5.4).
//!
//! [`RelationIndex`] keeps every relation in an outgoing and a mirrored
//! incoming adjacency map, so `neighbors(id, kind, dir)` is a lookup in
//! either direction. Neighbour lists keep insertion order. Duplicates and
//! self-relations are ignored.
//!
//! "Observed in" (entity → transactions) is deliberately not a stored kind:
//! the query layer answers it from the history store (design 5.4).

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use super::component::{check_name, NameError};
use super::entity::EntityId;

/// The name of a plugin-defined relation kind (`plugin.<id>.<name>`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RelName(Arc<str>);

impl RelName {
    /// A validated relation name (same rules as a component name).
    pub fn new(name: &str) -> Result<Self, NameError> {
        check_name(name)?;
        Ok(Self(Arc::from(name)))
    }

    /// The name as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What a relation means.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RelKind {
    /// Parent → child: host → port → endpoint → param.
    Contains,
    /// Finding → the host, port, endpoint or param it was found on.
    FoundOn,
    /// Credential → the host or port it authenticates to.
    AuthenticatesTo,
    /// Param → the endpoint its value was seen reflected in.
    Reflects,
    /// A plugin's own relation kind.
    Plugin(RelName),
}

impl RelKind {
    /// Parses the text [`fmt::Display`] writes (`contains`, `plugin:<name>`).
    pub fn parse(text: &str) -> Option<Self> {
        Some(match text {
            "contains" => Self::Contains,
            "found_on" => Self::FoundOn,
            "authenticates_to" => Self::AuthenticatesTo,
            "reflects" => Self::Reflects,
            other => Self::Plugin(RelName::new(other.strip_prefix("plugin:")?).ok()?),
        })
    }
}

impl fmt::Display for RelKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Contains => f.write_str("contains"),
            Self::FoundOn => f.write_str("found_on"),
            Self::AuthenticatesTo => f.write_str("authenticates_to"),
            Self::Reflects => f.write_str("reflects"),
            Self::Plugin(name) => write!(f, "plugin:{}", name.as_str()),
        }
    }
}

/// One directed, typed relation.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Relation {
    /// The source entity.
    pub from: EntityId,
    /// What the relation means.
    pub kind: RelKind,
    /// The target entity.
    pub to: EntityId,
}

impl Relation {
    /// Builds a relation.
    pub fn new(from: EntityId, kind: RelKind, to: EntityId) -> Self {
        Self { from, kind, to }
    }

    /// True when `id` is either end.
    pub fn touches(&self, id: EntityId) -> bool {
        self.from == id || self.to == id
    }
}

/// Which way to read a relation from an entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dir {
    /// Relations leaving the entity (`from == id`).
    Out,
    /// Relations arriving at the entity (`to == id`).
    In,
}

/// Per entity: its relation kinds, each with the neighbours in insertion
/// order. An entity has a handful of kinds, so the inner scan is short.
type Adjacency = HashMap<EntityId, Vec<(RelKind, Vec<EntityId>)>>;

fn push(adj: &mut Adjacency, a: EntityId, kind: &RelKind, b: EntityId) {
    let kinds = adj.entry(a).or_default();
    match kinds.iter_mut().find(|(k, _)| k == kind) {
        Some((_, list)) => list.push(b),
        None => kinds.push((kind.clone(), vec![b])),
    }
}

fn pull(adj: &mut Adjacency, a: EntityId, kind: &RelKind, b: EntityId) {
    let Some(kinds) = adj.get_mut(&a) else {
        return;
    };
    if let Some((_, list)) = kinds.iter_mut().find(|(k, _)| k == kind) {
        if let Some(pos) = list.iter().position(|e| *e == b) {
            list.remove(pos);
        }
    }
    kinds.retain(|(_, list)| !list.is_empty());
    if kinds.is_empty() {
        adj.remove(&a);
    }
}

fn list<'a>(adj: &'a Adjacency, id: EntityId, kind: &RelKind) -> &'a [EntityId] {
    adj.get(&id)
        .and_then(|kinds| kinds.iter().find(|(k, _)| k == kind))
        .map_or(&[], |(_, list)| list.as_slice())
}

/// Every stored relation, indexed from both ends.
#[derive(Debug, Default, Clone)]
pub struct RelationIndex {
    out: Adjacency,
    inc: Adjacency,
    all: HashSet<Relation>,
}

impl RelationIndex {
    /// Adds `rel`. False (and nothing changes) for a duplicate or a
    /// self-relation.
    pub(super) fn add(&mut self, rel: Relation) -> bool {
        if rel.from == rel.to || self.all.contains(&rel) {
            return false;
        }
        push(&mut self.out, rel.from, &rel.kind, rel.to);
        push(&mut self.inc, rel.to, &rel.kind, rel.from);
        self.all.insert(rel);
        true
    }

    /// Removes `rel` from both maps. False when it was not stored.
    pub(super) fn remove(&mut self, rel: &Relation) -> bool {
        if !self.all.remove(rel) {
            return false;
        }
        pull(&mut self.out, rel.from, &rel.kind, rel.to);
        pull(&mut self.inc, rel.to, &rel.kind, rel.from);
        true
    }

    /// Removes every relation touching `id`, in both maps, and returns them
    /// (outgoing first, each in insertion order).
    pub(super) fn remove_entity(&mut self, id: EntityId) -> Vec<Relation> {
        let touching = self.touching(id);
        for rel in &touching {
            self.remove(rel);
        }
        touching
    }

    /// Every relation with `id` at either end: outgoing first, then
    /// incoming, each in insertion order.
    pub fn touching(&self, id: EntityId) -> Vec<Relation> {
        let mut found = Vec::new();
        for (kind, to) in self.edges(id, Dir::Out) {
            found.push(Relation::new(id, kind.clone(), to));
        }
        for (kind, from) in self.edges(id, Dir::In) {
            found.push(Relation::new(from, kind.clone(), id));
        }
        found
    }

    /// The neighbours of `id` over `kind` in direction `dir`, in insertion
    /// order. One lookup.
    pub fn neighbors(&self, id: EntityId, kind: &RelKind, dir: Dir) -> &[EntityId] {
        match dir {
            Dir::Out => list(&self.out, id, kind),
            Dir::In => list(&self.inc, id, kind),
        }
    }

    /// Every `(kind, neighbour)` of `id` in direction `dir`.
    pub fn edges(&self, id: EntityId, dir: Dir) -> impl Iterator<Item = (&RelKind, EntityId)> {
        let adj = match dir {
            Dir::Out => &self.out,
            Dir::In => &self.inc,
        };
        adj.get(&id)
            .into_iter()
            .flatten()
            .flat_map(|(kind, list)| list.iter().map(move |e| (kind, *e)))
    }

    /// True when `rel` is stored.
    pub fn contains(&self, rel: &Relation) -> bool {
        self.all.contains(rel)
    }

    /// Number of stored relations.
    pub fn len(&self) -> usize {
        self.all.len()
    }

    /// True when no relation is stored.
    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// Every relation as the outgoing (`Dir::Out`) or the incoming map holds
    /// it; the two must agree (checked by the property tests).
    pub fn iter(&self, dir: Dir) -> impl Iterator<Item = Relation> + '_ {
        let adj = match dir {
            Dir::Out => &self.out,
            Dir::In => &self.inc,
        };
        adj.iter().flat_map(move |(id, kinds)| {
            kinds.iter().flat_map(move |(kind, list)| {
                list.iter().map(move |other| match dir {
                    Dir::Out => Relation::new(*id, kind.clone(), *other),
                    Dir::In => Relation::new(*other, kind.clone(), *id),
                })
            })
        })
    }
}
