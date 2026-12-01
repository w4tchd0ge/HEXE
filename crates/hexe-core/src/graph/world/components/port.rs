//! A port of a host.
//!
//! Written by a scan and by traffic, so `merge` is **field-keeping**: a
//! newer value updates only the fields it carries.

use crate::assets::Proto;
use crate::graph::derive::generic_orchestrate;
use crate::graph::node::NodeId;
use crate::graph::pivot::{HistoryFilter, Pivot, PivotAction, PivotGroup};
use crate::graph::world::component::{CompName, Component};
use crate::graph::world::entity::EntityId;
use crate::graph::world::pivot::{PivotCx, PivotEnv, PivotProvider};
use crate::graph::world::relation::RelKind;
use crate::graph::world::systems::Registry;

use super::host::{host_spelling, orchestrate_allowed, orchestrate_pivots};

/// A port of a host. `merge` keeps a known state the newer value lacks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Port {
    /// Port number.
    pub number: u16,
    /// Transport protocol.
    pub proto: Proto,
    /// State as a scanner reported it (`open`, `filtered`), if known.
    pub state: Option<String>,
}

impl Component for Port {
    const NAME: &'static str = "port";

    fn merge(&mut self, newer: Self) {
        // Number and protocol are the entity's key; only the state is data.
        if newer.state.is_some() {
            self.state = newer.state;
        }
    }
}

/// Registers [`Port`] and its pivot provider.
pub(super) fn register(r: &mut Registry) {
    r.component::<Port>().titled("Port");
    r.pivot_provider(PortPivots {
        requires: [CompName::of::<Port>()],
    });
}

/// The built-in pivots of a port (a service, moved from the store
/// derivation, EG5): requests to it, then its Orchestrate rows, exactly as
/// `Graph::pivots(NodeId::Service)` gives them.
struct PortPivots {
    requires: [CompName; 1],
}

impl PivotProvider for PortPivots {
    fn id(&self) -> &str {
        "builtin.port"
    }

    fn requires(&self) -> &[CompName] {
        &self.requires
    }

    fn pivots(&self, cx: &PivotCx<'_>, id: EntityId) -> Vec<Pivot> {
        // Built-in rows need the stores: without an environment, none.
        if cx.env.is_none() {
            return Vec::new();
        }
        let (host, port) = match cx.env.and_then(|e| e.subject()) {
            Some(NodeId::Service { host, port }) => (host.clone(), *port),
            _ => {
                let Some(number) = cx.world.get::<Port>(id).map(|p| p.number) else {
                    return Vec::new();
                };
                let host = cx
                    .world
                    .ancestors(id, &RelKind::Contains)
                    .first()
                    .and_then(|h| host_spelling(cx.world, *h));
                match host {
                    Some(h) => (h, number),
                    None => return Vec::new(),
                }
            }
        };
        port_pivots(cx, &host, port)
    }
}

/// The port pivots for `host:port` (also the fallback for a port the world
/// does not hold).
pub(crate) fn port_pivots(cx: &PivotCx<'_>, host: &str, port: u16) -> Vec<Pivot> {
    let mut out = vec![Pivot::new(
        PivotGroup::Related,
        format!("→ requests to {host}:{port}"),
        PivotAction::FilterHistory(HistoryFilter {
            host: Some(host.to_owned()),
            port: Some(port),
            ..Default::default()
        }),
    )];
    if let Some(env) = cx.env {
        if orchestrate_allowed(env, host) {
            out.extend(port_orchestrate(env, host, port));
        }
    }
    out
}

/// The port's Orchestrate rows: concrete rows when a catalogue and an
/// available tool apply, else the generic "run a tool" row.
fn port_orchestrate(env: &PivotEnv, host: &str, port: u16) -> Vec<Pivot> {
    if let (Some(cat), Some((h, services))) = (&env.orchestration, &env.asset) {
        if let Some(svc) = services.iter().find(|s| s.port == port) {
            let rows = orchestrate_pivots(cat, h, svc);
            if !rows.is_empty() {
                return rows;
            }
        }
    }
    vec![generic_orchestrate(host, Some(port))]
}
