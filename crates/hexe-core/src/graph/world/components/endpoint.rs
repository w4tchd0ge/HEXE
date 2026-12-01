//! An endpoint (method + normalised path on a port), and the **traffic
//! ingest** system that makes hosts, ports, endpoints and parameters out
//! of every recorded exchange (design 5.10).

use crate::graph::feed;
use crate::graph::pivot::{HistoryFilter, Pivot, PivotAction, PivotGroup};
use crate::graph::world::commands::Commands;
use crate::graph::world::component::{CompName, Component};
use crate::graph::world::entity::EntityId;
use crate::graph::world::key::{EndpointPath, Key, Method};
use crate::graph::world::pivot::{PivotCx, PivotProvider};
use crate::graph::world::systems::{Ingest, Registry};
use crate::graph::world::World;

use super::host::host_spellings;

/// A method + normalised path. `merge` replaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    /// The method.
    pub method: Method,
    /// The normalised path.
    pub path: EndpointPath,
}

impl Component for Endpoint {
    const NAME: &'static str = "endpoint";
}

/// Traffic ingest: upserts the exchange's host, port, endpoint and
/// parameters and stamps them `Seen` and `Provenance`
/// ([`feed::exchange_into`]).
fn from_traffic(msg: &Ingest<'_>, commands: &mut Commands) {
    feed::exchange_into(msg, commands);
}

/// Registers [`Endpoint`], the traffic ingest system and its pivot
/// provider.
pub(super) fn register(r: &mut Registry) {
    r.component::<Endpoint>().titled("Endpoint");
    r.ingest_system(from_traffic);
    r.pivot_provider(EndpointPivots {
        requires: [CompName::of::<Endpoint>()],
    });
}

/// Where an endpoint entity sits: its host's spellings and its port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndpointPlace {
    /// Every spelling of its host (names, then addresses).
    pub hosts: Vec<String>,
    /// Its port number.
    pub port: u16,
    /// Its method (`*` for the cookie root).
    pub method: Method,
    /// Its normalised path.
    pub path: EndpointPath,
}

impl EndpointPlace {
    /// The place of endpoint `id`, read from its key chain.
    pub fn of(world: &World, id: EntityId) -> Option<Self> {
        let (port_id, method, path) = world.keys_of(id).iter().find_map(|k| match k {
            Key::Endpoint { port, method, path } => Some((*port, *method, path.clone())),
            _ => None,
        })?;
        let (host_id, port) = world.keys_of(port_id).iter().find_map(|k| match k {
            Key::Port { host, number, .. } => Some((*host, number.get())),
            _ => None,
        })?;
        Some(Self {
            hosts: host_spellings(world, host_id),
            port,
            method,
            path,
        })
    }

    /// True for the cookie root (`*`, `/`), which stands for no request.
    pub fn is_cookie_root(&self) -> bool {
        self.method == Method::any()
    }

    /// "Requests under" this endpoint (G7/QA-2222's one builder), narrowed
    /// to its method.
    pub fn requests(&self) -> HistoryFilter {
        let mut filter =
            HistoryFilter::requests_under(&self.hosts, Some(self.port), Some(self.path.as_str()));
        if !self.is_cookie_root() {
            filter.method = Some(self.method.as_str().to_owned());
        }
        filter
    }
}

/// The built-in pivots of a method endpoint (EG5, spec P2): the path's
/// `→ requests under <path>` row of the store derivation, narrowed to the
/// endpoint's method (a path with two methods is two endpoints).
struct EndpointPivots {
    requires: [CompName; 1],
}

impl PivotProvider for EndpointPivots {
    fn id(&self) -> &str {
        "builtin.endpoint"
    }

    fn requires(&self) -> &[CompName] {
        &self.requires
    }

    fn pivots(&self, cx: &PivotCx<'_>, id: EntityId) -> Vec<Pivot> {
        let Some(env) = cx.env else {
            return Vec::new();
        };
        let Some(place) = EndpointPlace::of(cx.world, id) else {
            return Vec::new();
        };
        if place.is_cookie_root() {
            return Vec::new();
        }
        let filter = place.requests();
        let shown = filter.path_prefix.clone().unwrap_or_default();
        let label = format!("→ requests under {shown}");
        let action = PivotAction::FilterHistory(filter.clone());
        vec![match cx.count(&filter, env.caps.count_cap) {
            Some(n) => Pivot::counted(PivotGroup::Related, label, action, n),
            None => Pivot::new(PivotGroup::Related, label, action),
        }]
    }
}
