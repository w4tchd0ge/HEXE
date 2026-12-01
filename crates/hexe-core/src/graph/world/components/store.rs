//! Components that record which asset-table row an entity came from
//! (design 5.3, 5.13): the asset sync's bookkeeping, nothing a reader
//! shows.
//!
//! [`AssetHost`] and [`AssetService`] let the sync ([`crate::graph::feed`])
//! find the entity of a row it saw before, see a row or a key that went
//! away (a rebuild), and prove the world mirrors the tables
//! ([`crate::graph::feed::assets_mirrored`]), which is what the coverage
//! record and so the `building` flag of every answer rest on. They are
//! written by one sync, so their `merge` replaces.

use crate::graph::world::component::Component;
use crate::graph::world::systems::Registry;

/// The asset-table host row an entity came from: the row's own addresses
/// and names (validated or not), verbatim. `merge` replaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetHost {
    /// The row id.
    pub row: i64,
    /// Its addresses, as the store prints them.
    pub addresses: Vec<String>,
    /// Every name of the row, as stored.
    pub names: Vec<String>,
}

impl Component for AssetHost {
    const NAME: &'static str = "asset_host";
}

/// The asset-table service row a port entity came from. `merge` replaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetService {
    /// The row id.
    pub row: i64,
}

impl Component for AssetService {
    const NAME: &'static str = "asset_service";
}

/// Registers the row components (no title: they never name an entity).
pub(super) fn register(r: &mut Registry) {
    r.component::<AssetHost>();
    r.component::<AssetService>();
}
