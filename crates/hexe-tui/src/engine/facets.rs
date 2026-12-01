//! The running history facet passes, one per table (U3, QA-1666): a new
//! request for a table cancels the pass still running for it, so a new
//! filter's facets start at once instead of after the old filter's pass.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use hexe_core::history::FacetCancel;

/// The cancel flag of each table's running pass, keyed by the table's slot.
#[derive(Debug, Default)]
pub(super) struct FacetPasses {
    running: Mutex<HashMap<u64, FacetCancel>>,
}

impl FacetPasses {
    /// A new pass for `slot`: the one running for it (if any) is cancelled.
    pub(super) fn begin(&self, slot: u64) -> FacetCancel {
        let cancel = FacetCancel::new();
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(old) = running.insert(slot, cancel.clone()) {
            old.cancel();
        }
        cancel
    }

    /// The pass `cancel` of `slot` ended; forgets it unless a newer one took
    /// its place.
    pub(super) fn end(&self, slot: u64, cancel: &FacetCancel) {
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        if running.get(&slot).is_some_and(|c| c.same(cancel)) {
            running.remove(&slot);
        }
    }

    /// Passes still registered (tests).
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_pass_cancels_the_running_one_of_its_table_only() {
        let p = FacetPasses::default();
        let a = p.begin(1);
        let other = p.begin(2);
        let b = p.begin(1);
        assert!(a.is_cancelled(), "superseded");
        assert!(!b.is_cancelled());
        assert!(!other.is_cancelled(), "another table's pass runs on");
        // The superseded pass ending does not forget the new one.
        p.end(1, &a);
        assert_eq!(p.len(), 2);
        let c = p.begin(1);
        assert!(b.is_cancelled());
        p.end(1, &c);
        p.end(2, &other);
        assert_eq!(p.len(), 0);
    }
}
