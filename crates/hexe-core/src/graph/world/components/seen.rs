//! When and how often something was seen.

use crate::graph::world::component::Component;
use crate::graph::world::systems::Registry;

/// When and how often something was seen. `merge` widens the time range and
/// adds the counts (so a writer sets the delta, not the total).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    /// First sighting, Unix milliseconds.
    pub first: i64,
    /// Latest sighting, Unix milliseconds.
    pub last: i64,
    /// Number of sightings.
    pub count: u64,
}

impl Seen {
    /// One sighting at `at` (Unix milliseconds).
    pub fn once(at: i64) -> Self {
        Self {
            first: at,
            last: at,
            count: 1,
        }
    }
}

impl Component for Seen {
    const NAME: &'static str = "seen";

    fn merge(&mut self, newer: Self) {
        self.first = self.first.min(newer.first);
        self.last = self.last.max(newer.last);
        self.count = self.count.saturating_add(newer.count);
    }
}

/// Registers [`Seen`].
pub(super) fn register(r: &mut Registry) {
    r.component::<Seen>().titled("Seen");
}
