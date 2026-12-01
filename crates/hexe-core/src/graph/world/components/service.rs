//! What listens on a port, as a scan reported it. `merge` is
//! field-keeping (see [`super::keep`]).

use super::keep;
use crate::graph::world::component::Component;
use crate::graph::world::systems::Registry;

/// What listens on a port. `merge` updates only the fields the newer value
/// carries.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Service {
    /// Service name (`http`, `ssh`).
    pub name: Option<String>,
    /// Product.
    pub product: Option<String>,
    /// Version.
    pub version: Option<String>,
    /// Extra information.
    pub extra: Option<String>,
    /// Tunnel (`ssl`), if any; http and https on one port are one port.
    pub tunnel: Option<String>,
}

impl Component for Service {
    const NAME: &'static str = "service";

    fn merge(&mut self, newer: Self) {
        keep(&mut self.name, newer.name);
        keep(&mut self.product, newer.product);
        keep(&mut self.version, newer.version);
        keep(&mut self.extra, newer.extra);
        keep(&mut self.tunnel, newer.tunnel);
    }
}

/// Registers [`Service`].
pub(super) fn register(r: &mut Registry) {
    r.component::<Service>().titled("Service");
}
