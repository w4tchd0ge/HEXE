//! Component storage: one [`SparseSet`] per component type (design 5.3).
//!
//! A sparse set is a dense `Vec<(slot, value)>` plus a sparse `slot → dense
//! position` index: O(1) get/insert/remove and a cache-friendly walk of all
//! values. Sets are keyed by an entity's slot index only; the world checks
//! that an id is alive before it reads, and a despawn clears the slot in
//! every set, so a reused slot never sees an old value.
//!
//! [`ErasedStorage`] is the type-erased face the world keeps in its `TypeId`
//! map, so it can drop or merge all of an entity's components without knowing
//! their types.

use std::any::Any;

use super::component::Component;

/// "No value" in the sparse index (the allocator never issues this slot).
const ABSENT: u32 = u32::MAX;

/// A sparse set of `T` keyed by entity slot index.
#[derive(Debug, Clone)]
pub struct SparseSet<T> {
    dense: Vec<(u32, T)>,
    sparse: Vec<u32>,
}

impl<T> Default for SparseSet<T> {
    fn default() -> Self {
        Self {
            dense: Vec::new(),
            sparse: Vec::new(),
        }
    }
}

impl<T> SparseSet<T> {
    /// Dense position of `index`, if it has a value.
    fn pos(&self, index: u32) -> Option<usize> {
        match self.sparse.get(index as usize) {
            Some(&p) if p != ABSENT => Some(p as usize),
            _ => None,
        }
    }

    /// Number of values.
    pub fn len(&self) -> usize {
        self.dense.len()
    }

    /// True when the set holds nothing.
    pub fn is_empty(&self) -> bool {
        self.dense.is_empty()
    }

    /// True when slot `index` has a value.
    pub fn contains(&self, index: u32) -> bool {
        self.pos(index).is_some()
    }

    /// The value of slot `index`.
    pub fn get(&self, index: u32) -> Option<&T> {
        let pos = self.pos(index)?;
        self.dense.get(pos).map(|(_, v)| v)
    }

    /// The value of slot `index`, mutably.
    pub fn get_mut(&mut self, index: u32) -> Option<&mut T> {
        let pos = self.pos(index)?;
        self.dense.get_mut(pos).map(|(_, v)| v)
    }

    /// Stores `value` for slot `index`, returning the value it replaced.
    pub fn insert(&mut self, index: u32, value: T) -> Option<T> {
        if let Some(old) = self.get_mut(index) {
            return Some(std::mem::replace(old, value));
        }
        // The dense length fits `u32`: there are fewer than `u32::MAX` slots.
        let Ok(pos) = u32::try_from(self.dense.len()) else {
            return None;
        };
        let at = index as usize;
        if self.sparse.len() <= at {
            self.sparse.resize(at + 1, ABSENT);
        }
        if let Some(slot) = self.sparse.get_mut(at) {
            *slot = pos;
        }
        self.dense.push((index, value));
        None
    }

    /// Removes and returns the value of slot `index`.
    pub fn remove(&mut self, index: u32) -> Option<T> {
        let pos = self.pos(index)?;
        if let Some(slot) = self.sparse.get_mut(index as usize) {
            *slot = ABSENT;
        }
        let (_, value) = self.dense.swap_remove(pos);
        // The former last element now sits at `pos`: re-point its index.
        if let Some(&(moved, _)) = self.dense.get(pos) {
            if let Some(slot) = self.sparse.get_mut(moved as usize) {
                // `pos` came out of the sparse index, so it fits `u32`.
                *slot = pos as u32;
            }
        }
        Some(value)
    }

    /// The slot at dense position `pos` (query drivers walk these).
    pub fn index_at(&self, pos: usize) -> Option<u32> {
        self.dense.get(pos).map(|(i, _)| *i)
    }

    /// Every `(slot, value)`, in dense order.
    pub fn iter(&self) -> impl Iterator<Item = (u32, &T)> {
        self.dense.iter().map(|(i, v)| (*i, v))
    }
}

/// What the world needs from a component set without knowing its type.
pub(super) trait ErasedStorage: Send + Sync {
    /// The component's registered name.
    fn name(&self) -> &'static str;
    /// True when slot `index` has this component.
    fn contains(&self, index: u32) -> bool;
    /// Number of entities with this component.
    fn len(&self) -> usize;
    /// Drops slot `index`'s value. True when there was one.
    fn remove_index(&mut self, index: u32) -> bool;
    /// Entity merge: moves `from`'s value onto `into` through
    /// [`Component::absorb`]. True when `into`'s value changed.
    fn merge_move(&mut self, from: u32, into: u32) -> bool;
    /// For the typed downcast.
    fn as_any(&self) -> &dyn Any;
    /// For the typed downcast.
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

/// Merges `newer` into the set's value for `index` (or stores it). True when
/// the stored value changed.
pub(super) fn merge_into<C: Component>(set: &mut SparseSet<C>, index: u32, newer: C) -> bool {
    match set.get_mut(index) {
        Some(stored) => {
            let before = stored.clone();
            stored.merge(newer);
            *stored != before
        }
        None => {
            set.insert(index, newer);
            true
        }
    }
}

/// Joins `other` (an entity that turned out to be this one) into the set's
/// value for `index` through [`Component::absorb`] (or stores it). True when
/// the stored value changed.
pub(super) fn absorb_into<C: Component>(set: &mut SparseSet<C>, index: u32, other: C) -> bool {
    match set.get_mut(index) {
        Some(stored) => {
            let before = stored.clone();
            stored.absorb(other);
            *stored != before
        }
        None => {
            set.insert(index, other);
            true
        }
    }
}

impl<C: Component> ErasedStorage for SparseSet<C> {
    fn name(&self) -> &'static str {
        C::NAME
    }

    fn contains(&self, index: u32) -> bool {
        SparseSet::contains(self, index)
    }

    fn len(&self) -> usize {
        SparseSet::len(self)
    }

    fn remove_index(&mut self, index: u32) -> bool {
        self.remove(index).is_some()
    }

    fn merge_move(&mut self, from: u32, into: u32) -> bool {
        match self.remove(from) {
            Some(value) => absorb_into(self, into, value),
            None => false,
        }
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
