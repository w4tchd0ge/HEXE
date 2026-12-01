//! The mark of an endpoint a tool found (ffuf) rather than traffic.

use crate::graph::world::component::Component;
use crate::graph::world::systems::Registry;

/// An endpoint a tool found (ffuf). `merge` replaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discovered {
    /// The status the tool recorded.
    pub status: Option<u16>,
    /// The tool or import that stored it.
    pub source: String,
}

impl Component for Discovered {
    const NAME: &'static str = "discovered";
}

/// Registers [`Discovered`].
pub(super) fn register(r: &mut Registry) {
    r.component::<Discovered>().titled("Discovered");
}
