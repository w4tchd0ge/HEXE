//! A host: its addresses and names.
//!
//! Written by more than one source (a scan and traffic), so `merge` is a
//! union: a newer value never erases what an older one carried.

use std::net::IpAddr;

use crate::assets::Proto;
use crate::graph::derive::{generic_orchestrate, orchestrate_rank};
use crate::graph::node::NodeId;
use crate::graph::pivot::{HistoryFilter, OrchestrateTarget, Pivot, PivotAction, PivotGroup};
use crate::graph::world::component::{CompName, Component};
use crate::graph::world::entity::EntityId;
use crate::graph::world::key::Key;
use crate::graph::world::pivot::{PivotCx, PivotEnv, PivotProvider};
use crate::graph::world::relation::{Dir, RelKind};
use crate::graph::world::systems::Registry;
use crate::graph::world::World;

use super::port::Port;
use super::service::Service;

/// One name of a host, with where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostName {
    /// The normalised name.
    pub name: String,
    /// Who supplied it (`user`, `scan`, `certificate`, `ptr`, `traffic`).
    pub source: String,
    /// Whether it is validated for this host.
    pub validated: bool,
}

/// A host: its addresses and names. `merge` is a union.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Host {
    /// Known addresses, canonical.
    pub addresses: Vec<IpAddr>,
    /// Known names.
    pub names: Vec<HostName>,
}

impl Component for Host {
    const NAME: &'static str = "host";

    fn merge(&mut self, newer: Self) {
        for addr in newer.addresses {
            if !self.addresses.contains(&addr) {
                self.addresses.push(addr);
            }
        }
        for name in newer.names {
            match self.names.iter_mut().find(|n| n.name == name.name) {
                // A name once validated stays validated; its first source
                // stays, except that a recorded source (a scan, a
                // certificate, a PTR) replaces `traffic`, so the card names
                // the source whichever came first (EG5, spec P1 `Joined`).
                Some(known) => {
                    known.validated |= name.validated;
                    if known.source == TRAFFIC && name.source != TRAFFIC {
                        known.source = name.source;
                    }
                }
                None => self.names.push(name),
            }
        }
    }
}

/// Registers [`Host`] and its pivot provider.
pub(super) fn register(r: &mut Registry) {
    r.component::<Host>().titled("Host");
    r.pivot_provider(HostPivots {
        requires: [CompName::of::<Host>()],
    });
}

/// The source name of a host name traffic supplied ([`crate::graph::feed::TRAFFIC`]).
const TRAFFIC: &str = crate::graph::feed::TRAFFIC;

/// The built-in pivots of a host (moved from the store derivation, EG5):
/// requests to it, its open ports, then the Orchestrate rows, exactly the
/// rows, labels and order `Graph::pivots(NodeId::Host)` gives.
struct HostPivots {
    requires: [CompName; 1],
}

impl PivotProvider for HostPivots {
    fn id(&self) -> &str {
        "builtin.host"
    }

    fn requires(&self) -> &[CompName] {
        &self.requires
    }

    fn pivots(&self, cx: &PivotCx<'_>, id: EntityId) -> Vec<Pivot> {
        // Built-in rows need the stores: without an environment, none.
        if cx.env.is_none() {
            return Vec::new();
        }
        let spelling = match cx.env.and_then(|e| e.subject()) {
            Some(NodeId::Host(h)) => h.clone(),
            _ => match host_spelling(cx.world, id) {
                Some(h) => h,
                None => return Vec::new(),
            },
        };
        let services = scanned_ports(cx.world, id);
        host_pivots(cx, &spelling, &services)
    }
}

/// One scanned port of a host, as its pivot and enrichment rows name it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannedPort {
    /// Port number.
    pub port: u16,
    /// Transport protocol.
    pub proto: Proto,
    /// The service name a scan gave it, if any.
    pub name: Option<String>,
}

impl ScannedPort {
    /// `443 tcp` (the store derivation's label).
    pub fn label(&self) -> String {
        format!("{} {}", self.port, self.proto.as_str())
    }

    /// The service name, else the protocol (the store derivation's detail).
    pub fn detail(&self) -> String {
        self.name
            .clone()
            .unwrap_or_else(|| self.proto.as_str().to_owned())
    }
}

/// The ports a scan reported on host `id` (they carry a [`Service`]),
/// TCP and UDP only, in the asset store's order (protocol, then number).
/// A port whose reported state is neither `open` nor `filtered` (a closed
/// one) is not listed (QA-EG2-4: it read `→ 22 tcp open (ssh)`; the Map
/// hides closed ports, user decision 2026-11-20). A port with no reported
/// state still shows.
pub fn scanned_ports(world: &World, id: EntityId) -> Vec<ScannedPort> {
    let mut out: Vec<ScannedPort> = world
        .neighbors(id, &RelKind::Contains, Dir::Out)
        .iter()
        .filter(|port| world.has::<Service>(**port))
        .filter_map(|port| {
            let p = world.get::<Port>(*port)?;
            if let Some(state) = &p.state {
                if !crate::surface::state_has(state, "open")
                    && !crate::surface::state_has(state, "filtered")
                {
                    return None;
                }
            }
            matches!(p.proto, Proto::Tcp | Proto::Udp).then(|| ScannedPort {
                port: p.number,
                proto: p.proto,
                name: world.get::<Service>(*port).and_then(|s| s.name.clone()),
            })
        })
        .collect();
    out.sort_by(|a, b| (a.proto.as_str(), a.port).cmp(&(b.proto.as_str(), b.port)));
    out
}

/// The spelling a host entity is named by when nobody addressed it: its
/// first recorded name that is one of its keys (the [`Host`] component's
/// order, names a PTR or certificate only claims last), else its first
/// name key, else its first address key.
pub fn host_spelling(world: &World, id: EntityId) -> Option<String> {
    let keys = world.keys_of(id);
    let host = |k: &Key<EntityId>| match k {
        Key::Host(h) => Some(h.clone()),
        _ => None,
    };
    let as_key = |name: &str| {
        keys.iter().filter_map(host).find_map(|h| {
            h.dns_name()
                .filter(|d| d.eq_ignore_ascii_case(name.trim_end_matches('.')))
                .map(str::to_owned)
        })
    };
    // A name the target side only claims (PTR, certificate) comes last.
    let claimed = |n: &HostName| matches!(n.source.as_str(), "ptr" | "cert" | "certificate");
    world
        .get::<Host>(id)
        .and_then(|h| {
            h.names
                .iter()
                .filter(|n| !claimed(n))
                .chain(h.names.iter().filter(|n| claimed(n)))
                .find_map(|n| as_key(&n.name))
        })
        .or_else(|| {
            keys.iter()
                .filter_map(host)
                .find_map(|h| h.dns_name().map(str::to_owned))
        })
        .or_else(|| {
            keys.iter()
                .filter_map(host)
                .find_map(|h| h.ip().map(|ip| ip.to_string()))
        })
}

/// Every spelling of host `id` (names, then addresses), as traffic rows
/// store a host.
pub fn host_spellings(world: &World, id: EntityId) -> Vec<String> {
    let keys = world.keys_of(id);
    let mut names: Vec<String> = keys
        .iter()
        .filter_map(|k| match k {
            Key::Host(h) => h.dns_name().map(str::to_owned),
            _ => None,
        })
        .collect();
    names.extend(keys.iter().filter_map(|k| match k {
        Key::Host(h) => h.ip().map(|ip| ip.to_string()),
        _ => None,
    }));
    names
}

/// The host pivots for `spelling` with its scanned ports `services` (also
/// the fallback for a host the world does not hold).
pub(crate) fn host_pivots(cx: &PivotCx<'_>, spelling: &str, services: &[ScannedPort]) -> Vec<Pivot> {
    let caps = cx.env.map(|e| e.caps).unwrap_or_default();
    let filter = HistoryFilter {
        host: Some(spelling.to_owned()),
        ..Default::default()
    };
    let label = format!("→ requests to {spelling}");
    let action = PivotAction::FilterHistory(filter.clone());
    let mut out = vec![match cx.count(&filter, caps.count_cap) {
        Some(n) => Pivot::counted(PivotGroup::Related, label, action, n),
        None => Pivot::new(PivotGroup::Related, label, action),
    }];
    for s in services.iter().take(caps.neighbor_sample) {
        out.push(Pivot::new(
            PivotGroup::Enrich,
            format!("→ {} open ({})", s.label(), s.detail()),
            PivotAction::FocusNode(NodeId::Service {
                host: spelling.to_owned(),
                port: s.port,
            }),
        ));
    }
    if let Some(env) = cx.env {
        if orchestrate_allowed(env, spelling) {
            out.extend(host_orchestrate(env, spelling));
        }
    }
    out
}

/// Scope gate for Orchestrate rows: [`crate::scope`] itself, never the
/// world's markers (always allowed without a scope, as before).
pub(crate) fn orchestrate_allowed(env: &PivotEnv, host: &str) -> bool {
    env.scope
        .as_ref()
        .is_none_or(|s| s.get().host_in_scope(host))
}

/// The host's Orchestrate rows (M9c): concrete rows for every matching,
/// available action across its services, ranked and bounded; else the
/// generic "run a tool" row.
fn host_orchestrate(env: &PivotEnv, host: &str) -> Vec<Pivot> {
    if let (Some(cat), Some((h, services))) = (&env.orchestration, &env.asset) {
        let collect_cap = env.caps.neighbor_sample.saturating_mul(8).max(8);
        let mut ranked: Vec<(u8, usize, Pivot)> = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        'outer: for svc in services {
            for p in orchestrate_pivots(cat, h, svc) {
                let port = if let PivotAction::Orchestrate(t) = &p.action {
                    if !seen.insert((t.action_id.clone(), t.service.port)) {
                        continue;
                    }
                    t.service.port
                } else {
                    svc.port
                };
                ranked.push((orchestrate_rank(port), ranked.len(), p));
                if ranked.len() >= collect_cap {
                    break 'outer;
                }
            }
        }
        if !ranked.is_empty() {
            ranked.sort_by_key(|(rank, idx, _)| (*rank, *idx));
            return ranked
                .into_iter()
                .map(|(_, _, p)| p)
                .take(env.caps.neighbor_sample)
                .collect();
        }
    }
    vec![generic_orchestrate(host, None)]
}

/// One Orchestrate row per matching, available service action.
pub(crate) fn orchestrate_pivots(
    cat: &crate::graph::Orchestration,
    host: &crate::assets::Host,
    service: &crate::assets::Service,
) -> Vec<Pivot> {
    cat.registry()
        .matching(service)
        .into_iter()
        .filter(|def| cat.available(&def.tool))
        .map(|def| {
            Pivot::new(
                PivotGroup::Orchestrate,
                format!("→ run {} ({})", def.label, def.tool),
                PivotAction::Orchestrate(Box::new(OrchestrateTarget {
                    action_id: def.id.clone(),
                    tool: def.tool.clone(),
                    label: def.label.clone(),
                    host: host.clone(),
                    service: service.clone(),
                    class: def.class,
                })),
            )
        })
        .collect()
}
