//! A store's change counter: a number that moves on every committed change,
//! so a cache derived from the store (the entity-graph world, EG2) can tell
//! "nothing changed since I read" from "I am behind" without a query.
//!
//! Each counter starts at a process-unique base, so two store instances
//! never report the same value: a cache built from one store can never be
//! taken for current against another.

use std::sync::atomic::{AtomicU64, Ordering};

/// The next counter's base. Bases are 2³² apart, so counters of different
/// stores do not meet within any realistic number of changes.
static NEXT_BASE: AtomicU64 = AtomicU64::new(1 << 32);

/// One store's change counter.
#[derive(Debug)]
pub struct Generation(AtomicU64);

impl Default for Generation {
    fn default() -> Self {
        Self::new()
    }
}

impl Generation {
    /// A counter no other store instance shares values with.
    pub fn new() -> Self {
        Self(AtomicU64::new(
            NEXT_BASE.fetch_add(1 << 32, Ordering::Relaxed),
        ))
    }

    /// The current value.
    pub fn get(&self) -> u64 {
        self.0.load(Ordering::Acquire)
    }

    /// Records one committed change. Call **after** the commit: a reader
    /// that sees the new value must be able to read the change.
    pub fn bump(&self) -> u64 {
        self.0.fetch_add(1, Ordering::AcqRel).wrapping_add(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_counters_never_share_a_value_and_a_bump_moves_one() {
        let (a, b) = (Generation::new(), Generation::new());
        assert_ne!(a.get(), b.get());
        let before = a.get();
        assert_eq!(a.bump(), before + 1);
        assert_eq!(a.get(), before + 1);
        assert_ne!(a.get(), b.get());
    }
}
