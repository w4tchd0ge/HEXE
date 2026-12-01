//! The marker of a parent whose child cap refused a child.

use crate::graph::world::component::Component;
use crate::graph::world::systems::Registry;

/// Marker on a parent whose child cap refused a child (design 5.5, "Caps"):
/// counts under it read `N+`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Truncated;

impl Component for Truncated {
    const NAME: &'static str = "truncated";
}

/// Registers [`Truncated`].
pub(super) fn register(r: &mut Registry) {
    r.component::<Truncated>().titled("Truncated");
}
