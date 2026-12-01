//! Entity ids and their generational allocator (design 5.2).
//!
//! An [`EntityId`] is an index plus a generation. A despawned index goes on a
//! free list and is handed out again with a higher generation, so an id kept
//! past its entity's life never resolves. Ids are session-local: they are
//! never persisted or shown to an agent; durable identity is the key
//! ([`super::key`]).

use std::fmt;

/// A session-local handle to one entity of a [`super::World`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EntityId {
    index: u32,
    generation: u32,
}

impl EntityId {
    /// The slot this id names (reused after a despawn).
    pub fn index(self) -> u32 {
        self.index
    }

    /// How many times the slot had been freed when this id was issued.
    pub fn generation(self) -> u32 {
        self.generation
    }
}

impl fmt::Debug for EntityId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "E{}v{}", self.index, self.generation)
    }
}

/// One allocator slot.
#[derive(Debug, Clone, Copy)]
struct Slot {
    generation: u32,
    alive: bool,
}

/// Hands out [`EntityId`]s and knows which are alive.
#[derive(Debug, Default)]
pub(super) struct Allocator {
    slots: Vec<Slot>,
    free: Vec<u32>,
    live: usize,
}

impl Allocator {
    /// A fresh id, reusing a freed slot when one exists. `None` only when
    /// all `u32` slots are in use.
    pub(super) fn alloc(&mut self) -> Option<EntityId> {
        if let Some(index) = self.free.pop() {
            let slot = self.slots.get_mut(index as usize)?;
            slot.alive = true;
            self.live += 1;
            return Some(EntityId {
                index,
                generation: slot.generation,
            });
        }
        let index = u32::try_from(self.slots.len()).ok()?;
        if index == u32::MAX {
            // `u32::MAX` is the sparse sets' "absent" mark.
            return None;
        }
        self.slots.push(Slot {
            generation: 0,
            alive: true,
        });
        self.live += 1;
        Some(EntityId {
            index,
            generation: 0,
        })
    }

    /// Frees `id`. False when it was stale already.
    pub(super) fn free(&mut self, id: EntityId) -> bool {
        if !self.is_alive(id) {
            return false;
        }
        let Some(slot) = self.slots.get_mut(id.index as usize) else {
            return false;
        };
        slot.alive = false;
        self.live = self.live.saturating_sub(1);
        // A slot whose generation would wrap is retired instead of reused,
        // so no stale id can ever match again.
        if let Some(next) = slot.generation.checked_add(1) {
            slot.generation = next;
            self.free.push(id.index);
        }
        true
    }

    /// True while `id` names a live entity.
    pub(super) fn is_alive(&self, id: EntityId) -> bool {
        self.slots
            .get(id.index as usize)
            .is_some_and(|s| s.alive && s.generation == id.generation)
    }

    /// The live id occupying slot `index`, if any.
    pub(super) fn id_at(&self, index: u32) -> Option<EntityId> {
        let slot = self.slots.get(index as usize)?;
        slot.alive.then_some(EntityId {
            index,
            generation: slot.generation,
        })
    }

    /// Number of live entities.
    pub(super) fn len(&self) -> usize {
        self.live
    }

    /// Every live id, in slot order.
    pub(super) fn iter(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.slots.iter().enumerate().filter_map(|(i, s)| {
            s.alive.then_some(EntityId {
                // Slots are only ever pushed below `u32::MAX` (see `alloc`).
                index: i as u32,
                generation: s.generation,
            })
        })
    }
}
