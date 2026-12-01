//! A host's operating system guess, from a scan.

use super::keep;
use crate::graph::world::component::Component;
use crate::graph::world::systems::Registry;

/// A host's operating system guess. `merge` is field-keeping.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Os {
    /// Best guess.
    pub name: Option<String>,
    /// Its accuracy in percent.
    pub accuracy: Option<u8>,
    /// CPEs of the guess.
    pub cpes: Vec<String>,
}

impl Component for Os {
    const NAME: &'static str = "os";

    fn merge(&mut self, newer: Self) {
        keep(&mut self.name, newer.name);
        keep(&mut self.accuracy, newer.accuracy);
        if !newer.cpes.is_empty() {
            self.cpes = newer.cpes;
        }
    }
}

/// Registers [`Os`].
pub(super) fn register(r: &mut Registry) {
    r.component::<Os>().titled("Operating system");
}
