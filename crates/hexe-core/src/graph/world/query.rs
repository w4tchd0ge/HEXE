//! Typed queries and bounded traversal (design 5.11).
//!
//! `world.query::<(Endpoint, InScope)>()` walks the smaller of the sets and
//! probes the others, an O(1) lookup each, and is an ordinary iterator:
//!
//! ```ignore
//! world.query::<(Endpoint, InScope)>()
//!      .filter(|e| world.has_incoming(e.id, &RelKind::FoundOn))
//! ```
//!
//! Traversal is bounded by [`super::WorldCaps`], so a hostile or cyclic
//! graph cannot hang a reader.

use std::collections::{HashMap, HashSet, VecDeque};
use std::marker::PhantomData;

use super::component::Component;
use super::entity::EntityId;
use super::relation::{Dir, RelKind};
use super::storage::SparseSet;
use super::World;

/// Longest chain [`World::ancestors`] follows (the key hierarchy is 4 deep;
/// plugin relation kinds may be longer or cyclic).
const MAX_ANCESTORS: usize = 64;

/// One query result: an entity and the components asked for.
#[derive(Debug, Clone, Copy)]
pub struct Hit<T> {
    /// The entity.
    pub id: EntityId,
    /// Its components, in the order of the query's type list.
    pub data: T,
}

/// A list of component types a query asks for: `(A,)`, `(A, B)` or
/// `(A, B, C)`.
pub trait QuerySet {
    /// References to the component sets.
    type Sets<'w>: Copy;
    /// References to one entity's components.
    type Item<'w>;

    /// The sets, or `None` when one does not exist (the query is empty).
    fn sets(world: &World) -> Option<Self::Sets<'_>>;
    /// Which member has the fewest entities, and how many.
    fn driver(sets: &Self::Sets<'_>) -> (usize, usize);
    /// The slot at position `pos` of member `driver`'s set.
    fn index_at(sets: &Self::Sets<'_>, driver: usize, pos: usize) -> Option<u32>;
    /// Slot `index`'s components, when it has all of them.
    fn fetch<'w>(sets: &Self::Sets<'w>, index: u32) -> Option<Self::Item<'w>>;
}

macro_rules! query_set {
    ($(($ty:ident, $n:tt)),+) => {
        impl<$($ty: Component),+> QuerySet for ($($ty,)+) {
            type Sets<'w> = ($(&'w SparseSet<$ty>,)+);
            type Item<'w> = ($(&'w $ty,)+);

            fn sets(world: &World) -> Option<Self::Sets<'_>> {
                Some(($(world.stores.typed::<$ty>()?,)+))
            }

            fn driver(sets: &Self::Sets<'_>) -> (usize, usize) {
                let mut best = (0, usize::MAX);
                $(
                    if sets.$n.len() < best.1 {
                        best = ($n, sets.$n.len());
                    }
                )+
                best
            }

            fn index_at(sets: &Self::Sets<'_>, driver: usize, pos: usize) -> Option<u32> {
                match driver {
                    $($n => sets.$n.index_at(pos),)+
                    _ => None,
                }
            }

            fn fetch<'w>(sets: &Self::Sets<'w>, index: u32) -> Option<Self::Item<'w>> {
                Some(($(sets.$n.get(index)?,)+))
            }
        }
    };
}

query_set!((A, 0));
query_set!((A, 0), (B, 1));
query_set!((A, 0), (B, 1), (C, 2));

/// An iterator over the entities that have every component of `Q`.
pub struct Query<'w, Q: QuerySet> {
    world: &'w World,
    sets: Option<Q::Sets<'w>>,
    driver: usize,
    len: usize,
    pos: usize,
    _types: PhantomData<Q>,
}

impl<Q: QuerySet> std::fmt::Debug for Query<'_, Q> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Query")
            .field("driver", &self.driver)
            .field("len", &self.len)
            .field("pos", &self.pos)
            .finish_non_exhaustive()
    }
}

impl<'w, Q: QuerySet> Iterator for Query<'w, Q> {
    type Item = Hit<Q::Item<'w>>;

    fn next(&mut self) -> Option<Self::Item> {
        let sets = self.sets.as_ref()?;
        while self.pos < self.len {
            let index = Q::index_at(sets, self.driver, self.pos);
            self.pos += 1;
            let Some(index) = index else { continue };
            let Some(data) = Q::fetch(sets, index) else {
                continue;
            };
            if let Some(id) = self.world.alloc.id_at(index) {
                return Some(Hit { id, data });
            }
        }
        None
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (0, Some(self.len.saturating_sub(self.pos)))
    }
}

/// What [`World::path`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathOutcome {
    /// The shortest chain of entities from the start to the goal, both
    /// included.
    Found(Vec<EntityId>),
    /// No chain within the depth limit; the search was complete.
    NotFound,
    /// The visit cap ended the search early: there may be a chain.
    Truncated,
}

impl World {
    /// Every entity that has all the components of `Q` (a tuple of one to
    /// three component types), with references to them.
    pub fn query<Q: QuerySet>(&self) -> Query<'_, Q> {
        let sets = Q::sets(self);
        let (driver, len) = sets.as_ref().map_or((0, 0), Q::driver);
        Query {
            world: self,
            sets,
            driver,
            len,
            pos: 0,
            _types: PhantomData,
        }
    }

    /// The chain reached by following incoming `kind` relations from `id`:
    /// nearest first (`param → endpoint → port → host` over
    /// [`RelKind::Contains`]). Where an entity has several parents the first
    /// related is followed. `id` itself is not included.
    pub fn ancestors(&self, id: EntityId, kind: &RelKind) -> Vec<EntityId> {
        let mut chain: Vec<EntityId> = Vec::new();
        let mut at = id;
        while chain.len() < MAX_ANCESTORS {
            let Some(&parent) = self.relations.neighbors(at, kind, Dir::In).first() else {
                break;
            };
            if parent == id || chain.contains(&parent) {
                break;
            }
            chain.push(parent);
            at = parent;
        }
        chain
    }

    /// The shortest chain of relations (any kind, either direction) from
    /// `from` to `to`, breadth-first. `max_depth` is the most relations in
    /// the chain, clamped to [`super::WorldCaps::path_depth`]; the search
    /// stops after [`super::WorldCaps::path_visits`] entities.
    pub fn path(&self, from: EntityId, to: EntityId, max_depth: usize) -> PathOutcome {
        if !self.is_alive(from) || !self.is_alive(to) {
            return PathOutcome::NotFound;
        }
        if from == to {
            return PathOutcome::Found(vec![from]);
        }
        let max_depth = max_depth.min(self.caps.path_depth);
        let mut came_from: HashMap<EntityId, EntityId> = HashMap::new();
        let mut seen: HashSet<EntityId> = HashSet::from([from]);
        let mut queue: VecDeque<(EntityId, usize)> = VecDeque::from([(from, 0)]);
        let mut visits = 0usize;
        while let Some((at, depth)) = queue.pop_front() {
            if depth >= max_depth {
                continue;
            }
            visits += 1;
            if visits > self.caps.path_visits {
                return PathOutcome::Truncated;
            }
            let out = self.relations.edges(at, Dir::Out);
            let inc = self.relations.edges(at, Dir::In);
            for (_, next) in out.chain(inc) {
                if !seen.insert(next) {
                    continue;
                }
                came_from.insert(next, at);
                if next == to {
                    return PathOutcome::Found(walk_back(&came_from, from, to));
                }
                queue.push_back((next, depth + 1));
            }
        }
        PathOutcome::NotFound
    }
}

/// Rebuilds the chain `from … to` out of the search's back-pointers.
fn walk_back(
    came_from: &HashMap<EntityId, EntityId>,
    from: EntityId,
    to: EntityId,
) -> Vec<EntityId> {
    let mut chain = vec![to];
    let mut at = to;
    // Every back-pointer leads one step closer to `from`; the length bound
    // is a belt against a malformed map.
    while at != from && chain.len() <= came_from.len() + 1 {
        match came_from.get(&at) {
            Some(prev) => {
                chain.push(*prev);
                at = *prev;
            }
            None => break,
        }
    }
    chain.reverse();
    chain
}
