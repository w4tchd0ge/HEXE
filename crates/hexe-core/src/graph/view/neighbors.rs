//! Neighbour groups from the world (EG5). For each entity kind the old
//! groups come first, in the old order and with the old labels; the new
//! groups (`endpoint`, `same name elsewhere`, `reflects in`, `found on`)
//! follow. Requests stay a virtual relation answered by the store.

use std::collections::BTreeSet;

use crate::findings::Severity;

use super::super::derive::{host_node, request_node, GraphResult};
use super::super::edge::{Count, EdgeKind, Neighbors};
use super::super::node::NodeId;
use super::super::pivot::HistoryFilter;
use super::super::world::components::{
    canary_hit::CanaryHit as CanaryHitView, endpoint::EndpointPlace, host::host_spellings,
    host::scanned_ports, param, Credential, Discovered, Endpoint, Finding, Param, Port, Seen,
};
use super::super::world::{Dir, EntityId, KeyKind, ParamLocation, RelKind, World};
use super::entity_ref::EntityRef;
use super::model::{EntityGroup, EntityNeighbors, EntityNode, GroupKind};
use super::{endpoint_label, lookup, ref_host_spelling, Target, WorldGraph};

/// Most entities a walk under one host visits (ports and endpoints).
const WALK_CAP: usize = 20_000;

impl WorldGraph<'_> {
    /// The typed neighbours of a ref, grouped, bounded.
    pub async fn neighbors(&self, r: &EntityRef) -> GraphResult<EntityNeighbors> {
        let view = self.resolve(r).await?;
        let caps = self.caps();
        let plan = self.read(|world| {
            let target = lookup(world, r);
            plan(world, r, &target, caps.neighbor_sample)
        });
        let mut groups = Vec::new();
        match plan {
            Plan::Old => {
                if let Some(node) = r.to_node() {
                    return Ok(convert(self.graph.neighbors(&node).await?, view.node));
                }
            }
            Plan::Built {
                before,
                requests,
                after,
                old_first,
            } => {
                if old_first {
                    if let Some(node) = r.to_node() {
                        groups.extend(
                            convert(self.graph.neighbors(&node).await?, view.node.clone()).groups,
                        );
                    }
                }
                groups.extend(before);
                if let Some(filter) = requests {
                    let (rows, total) = self
                        .graph
                        .bounded_rows(filter.to_query(), caps.neighbor_sample)
                        .await?;
                    if !rows.is_empty() {
                        groups.push(EntityGroup {
                            kind: GroupKind::Edge(EdgeKind::RequestTo),
                            nodes: rows
                                .iter()
                                .map(|s| EntityNode::from_node(request_node(s)))
                                .collect(),
                            total,
                        });
                    }
                }
                groups.extend(after);
            }
        }
        groups.retain(|g| !g.nodes.is_empty());
        Ok(EntityNeighbors {
            node: view.node,
            groups,
        })
    }
}

/// What the world part of a neighbour answer is.
// Built once per call and moved out at once: its size does not matter.
#[allow(clippy::large_enum_variant)]
enum Plan {
    /// Ask the old derivation (store-derived nodes, a host the world does
    /// not hold).
    Old,
    /// Groups built from the world: `before` the requests group, the
    /// requests filter, then `after`; `old_first` prepends the old groups.
    Built {
        before: Vec<EntityGroup>,
        requests: Option<HistoryFilter>,
        after: Vec<EntityGroup>,
        old_first: bool,
    },
}

/// Turns old neighbour groups into entity groups.
fn convert(n: Neighbors, node: EntityNode) -> EntityNeighbors {
    EntityNeighbors {
        node,
        groups: n
            .groups
            .into_iter()
            .map(|g| EntityGroup {
                kind: GroupKind::Edge(g.kind),
                nodes: g
                    .edges
                    .into_iter()
                    .map(|e| EntityNode::from_node(e.to))
                    .collect(),
                total: g.total,
            })
            .collect(),
    }
}

/// A group of the first `cap` of `nodes` with the exact total.
fn group(kind: GroupKind, mut nodes: Vec<EntityNode>, cap: usize) -> EntityGroup {
    let total = Count::Exact(nodes.len());
    nodes.truncate(cap);
    EntityGroup { kind, nodes, total }
}

fn plan(world: &World, r: &EntityRef, target: &Target, cap: usize) -> Plan {
    match target {
        Target::One(id, KeyKind::Host) => {
            let spelling = ref_host_spelling(world, r, target).unwrap_or_default();
            let ports: Vec<EntityNode> = scanned_ports(world, *id)
                .into_iter()
                .map(|p| {
                    EntityNode::new(
                        EntityRef::from_node(NodeId::Service {
                            host: spelling.clone(),
                            port: p.port,
                        }),
                        p.label(),
                        Some(p.detail()),
                    )
                })
                .collect();
            let mut hosts = host_spellings(world, *id);
            hosts.retain(|h| h != &spelling);
            hosts.insert(0, spelling);
            let under = descendants(world, *id);
            Plan::Built {
                before: vec![group(GroupKind::Edge(EdgeKind::HasService), ports, cap)],
                requests: Some(HistoryFilter::requests_under(&hosts, None, None)),
                after: vec![
                    group(
                        GroupKind::Edge(EdgeKind::HasFinding),
                        findings_on(world, &under),
                        cap,
                    ),
                    group(
                        GroupKind::Edge(EdgeKind::HasCredential),
                        creds_on(world, &under),
                        cap,
                    ),
                    endpoints_group(world, &under, cap),
                ],
                old_first: false,
            }
        }
        Target::One(id, KeyKind::Port) => {
            let host = world.ancestors(*id, &RelKind::Contains).first().copied();
            let hosts = host.map(|h| host_spellings(world, h)).unwrap_or_default();
            let spelling = ref_host_spelling(world, r, target)
                .or_else(|| hosts.first().cloned())
                .unwrap_or_default();
            let number = world.get::<Port>(*id).map(|p| p.number);
            let under = descendants(world, *id);
            let mut all = hosts.clone();
            all.retain(|h| h != &spelling);
            all.insert(0, spelling.clone());
            Plan::Built {
                before: vec![group(
                    GroupKind::Edge(EdgeKind::OnHost),
                    vec![EntityNode::from_node(host_node(&spelling))],
                    cap,
                )],
                requests: number.map(|n| HistoryFilter::requests_under(&all, Some(n), None)),
                after: vec![endpoints_group(world, &under, cap)],
                old_first: false,
            }
        }
        Target::One(id, KeyKind::Endpoint) => {
            let place = EndpointPlace::of(world, *id);
            let host = place
                .as_ref()
                .and_then(|p| p.hosts.first().cloned())
                .unwrap_or_default();
            let params: Vec<EntityNode> = world
                .neighbors(*id, &RelKind::Contains, Dir::Out)
                .iter()
                .filter_map(|p| param_node(world, *p, false))
                .collect();
            let reflected: Vec<EntityNode> = world
                .neighbors(*id, &RelKind::Reflects, Dir::In)
                .iter()
                .filter_map(|p| param_node(world, *p, true))
                .collect();
            Plan::Built {
                before: vec![group(
                    GroupKind::Edge(EdgeKind::OnHost),
                    vec![EntityNode::from_node(host_node(&host))],
                    cap,
                )],
                requests: place.as_ref().map(EndpointPlace::requests),
                after: vec![
                    group(GroupKind::Edge(EdgeKind::CarriesParam), params, cap),
                    group(GroupKind::Reflects, reflected, cap),
                    group(
                        GroupKind::Edge(EdgeKind::HasFinding),
                        findings_on(world, &[*id]),
                        cap,
                    ),
                ],
                old_first: false,
            }
        }
        Target::Path { endpoints, .. } => {
            // The old groups (on host, requests under the path) first.
            let methods: Vec<EntityNode> = endpoints
                .iter()
                .filter_map(|e| endpoint_node(world, *e))
                .collect();
            Plan::Built {
                before: Vec::new(),
                requests: None,
                after: vec![group(GroupKind::Endpoints, methods, cap)],
                old_first: true,
            }
        }
        Target::One(id, KeyKind::Param) => {
            let at = param::param_endpoint(world, *id)
                .and_then(|e| endpoint_node_with_param(world, e, *id));
            let (others, total) = param::same_name_elsewhere(world, *id);
            let mut same: Vec<EntityNode> = others
                .iter()
                .take(cap)
                .filter_map(|o| {
                    param::param_endpoint(world, *o)
                        .and_then(|e| endpoint_node_with_param(world, e, *o))
                })
                .collect();
            same.truncate(cap);
            let reflects: Vec<EntityNode> = world
                .neighbors(*id, &RelKind::Reflects, Dir::Out)
                .iter()
                .filter_map(|e| endpoint_node(world, *e))
                .collect();
            Plan::Built {
                before: vec![group(
                    GroupKind::Edge(EdgeKind::AppearedIn),
                    at.into_iter().collect(),
                    cap,
                )],
                requests: None,
                after: vec![
                    EntityGroup {
                        kind: GroupKind::SameName,
                        nodes: same,
                        total,
                    },
                    group(GroupKind::Reflects, reflects, cap),
                ],
                old_first: false,
            }
        }
        Target::Name(ids) => {
            let nodes: Vec<EntityNode> = ids
                .iter()
                .filter_map(|o| {
                    param::param_endpoint(world, *o)
                        .and_then(|e| endpoint_node_with_param(world, e, *o))
                })
                .collect();
            let total = if ids.len() >= param::ELSEWHERE_CAP {
                Count::AtLeast(ids.len())
            } else {
                Count::Exact(ids.len())
            };
            let mut nodes = nodes;
            nodes.truncate(cap);
            Plan::Built {
                before: Vec::new(),
                requests: None,
                after: vec![EntityGroup {
                    kind: GroupKind::SameName,
                    nodes,
                    total,
                }],
                old_first: true,
            }
        }
        Target::One(id, KeyKind::Credential) => match world.get::<Credential>(*id) {
            Some(c) => Plan::Built {
                before: vec![group(
                    GroupKind::Edge(EdgeKind::AppliesToHost),
                    c.hosts
                        .iter()
                        .map(|h| EntityNode::from_node(host_node(h)))
                        .collect(),
                    usize::MAX,
                )],
                requests: None,
                after: Vec::new(),
                old_first: false,
            },
            None => Plan::Old,
        },
        Target::One(id, KeyKind::Finding) => {
            let on: Vec<EntityNode> = world
                .neighbors(*id, &RelKind::FoundOn, Dir::Out)
                .iter()
                .filter_map(|t| any_node(world, *t))
                .collect();
            Plan::Built {
                before: Vec::new(),
                requests: None,
                after: vec![group(GroupKind::FoundOn, on, cap)],
                old_first: true,
            }
        }
        _ => Plan::Old,
    }
}

/// `id` and every entity under it (ports, endpoints, params), at most
/// [`WALK_CAP`].
pub(super) fn descendants(world: &World, id: EntityId) -> Vec<EntityId> {
    let mut out = vec![id];
    let mut i = 0;
    while let Some(&at) = out.get(i) {
        i += 1;
        for child in world.neighbors(at, &RelKind::Contains, Dir::Out) {
            if out.len() >= WALK_CAP {
                return out;
            }
            out.push(*child);
        }
    }
    out
}

/// The findings `FoundOn` any of `on`, by `F-n`.
pub(super) fn findings_on(world: &World, on: &[EntityId]) -> Vec<EntityNode> {
    let mut seen = BTreeSet::new();
    let mut found: Vec<&Finding> = Vec::new();
    for e in on {
        for f in world.neighbors(*e, &RelKind::FoundOn, Dir::In) {
            if seen.insert(*f) {
                if let Some(data) = world.get::<Finding>(*f) {
                    found.push(data);
                }
            }
        }
    }
    found.sort_by_key(|f| f.seq);
    found
        .into_iter()
        .map(|f| {
            EntityNode::new(
                EntityRef::from_node(NodeId::Finding(f.id)),
                f.title.clone(),
                Some(format!("F-{}", f.seq)),
            )
        })
        .collect()
}

/// The worst severity of the findings `FoundOn` `id`.
pub(super) fn worst_on(world: &World, id: EntityId) -> Option<Severity> {
    world
        .neighbors(id, &RelKind::FoundOn, Dir::In)
        .iter()
        .filter_map(|f| world.get::<Finding>(*f).map(|f| f.severity))
        .max()
}

/// The credentials that `AuthenticatesTo` any of `on`, in project order.
fn creds_on(world: &World, on: &[EntityId]) -> Vec<EntityNode> {
    let mut seen = BTreeSet::new();
    let mut creds: Vec<&Credential> = Vec::new();
    for e in on {
        for c in world.neighbors(*e, &RelKind::AuthenticatesTo, Dir::In) {
            if seen.insert(*c) {
                if let Some(data) = world.get::<Credential>(*c) {
                    creds.push(data);
                }
            }
        }
    }
    creds.sort_by_key(|c| c.order);
    creds
        .into_iter()
        .map(|c| {
            EntityNode::new(
                EntityRef::from_node(NodeId::Cred(c.key.clone())),
                c.label.clone(),
                Some("credential".to_owned()),
            )
        })
        .collect()
}

/// The method endpoints among `under` (spec P2 `endpoint (n)`), by path
/// then in [`crate::surface::method_order`]; the total says `N+` when a port is truncated.
fn endpoints_group(world: &World, under: &[EntityId], cap: usize) -> EntityGroup {
    let mut rows: Vec<((String, String), EntityNode)> = under
        .iter()
        .filter(|e| {
            world
                .get::<Endpoint>(**e)
                .is_some_and(|ep| ep.method != super::super::world::Method::any())
        })
        .filter_map(|e| {
            let ep = world.get::<Endpoint>(*e)?;
            let node = endpoint_node(world, *e)?;
            Some((
                (ep.path.as_str().to_owned(), ep.method.as_str().to_owned()),
                node,
            ))
        })
        .collect();
    // By path, then in the Map tree's method order (UX review 5).
    rows.sort_by(|(a, _), (b, _)| {
        a.0.cmp(&b.0)
            .then_with(|| crate::surface::method_order(&a.1, &b.1))
    });
    let truncated = under
        .iter()
        .any(|e| world.has::<super::super::world::components::Truncated>(*e))
        || world.endpoints_truncated();
    let n = rows.len();
    EntityGroup {
        kind: GroupKind::Endpoints,
        nodes: rows.into_iter().take(cap).map(|(_, n)| n).collect(),
        total: if truncated {
            Count::AtLeast(n)
        } else {
            Count::Exact(n)
        },
    }
}

/// An endpoint as a neighbour: `METHOD /path`, `N requests` or
/// `unseen · <tool> <status>` (spec P2: a discovered method is never a
/// method chip).
pub(super) fn endpoint_node(world: &World, id: EntityId) -> Option<EntityNode> {
    let label = endpoint_label(world, id)?;
    let detail = match (world.get::<Seen>(id), world.get::<Discovered>(id)) {
        (Some(s), _) => Some(requests_word(s.count)),
        (None, Some(d)) => Some(unseen_word(d)),
        (None, None) => None,
    };
    Some(EntityNode::new(
        EntityRef::Entity(world.durable_key(id)?),
        label,
        detail,
    ))
}

/// The endpoint `e` of param `p`: `METHOD /path · location · N requests`.
fn endpoint_node_with_param(world: &World, e: EntityId, p: EntityId) -> Option<EntityNode> {
    let label = endpoint_label(world, e)?;
    let param = world.get::<Param>(p)?;
    let n = world.get::<Seen>(p).map_or(0, |s| s.count);
    Some(EntityNode::new(
        EntityRef::Entity(world.durable_key(p)?),
        label,
        Some(format!(
            "{} · {}",
            param.location.as_str(),
            requests_word(n)
        )),
    ))
}

/// A param as a neighbour (`name`, `location`); cookies only when asked.
fn param_node(world: &World, id: EntityId, cookies: bool) -> Option<EntityNode> {
    let p = world.get::<Param>(id)?;
    if p.location == ParamLocation::Cookie && !cookies {
        return None;
    }
    Some(EntityNode::new(
        EntityRef::Entity(world.durable_key(id)?),
        p.display_name(),
        Some(p.location.as_str().to_owned()),
    ))
}

/// Any entity as a neighbour (a finding's targets).
fn any_node(world: &World, id: EntityId) -> Option<EntityNode> {
    let r = EntityRef::Entity(world.durable_key(id)?);
    let kind = world.kind_of(id)?;
    let (_, node) = super::entity_label(world, &r, id, kind);
    node
}

/// `1 request`, `N requests`.
pub(super) fn requests_word(n: u64) -> String {
    if n == 1 {
        "1 request".to_owned()
    } else {
        format!("{n} requests")
    }
}

/// `unseen · ffuf 403`.
pub(super) fn unseen_word(d: &Discovered) -> String {
    match d.status {
        Some(s) => format!("unseen · {} {s}", d.source),
        None => format!("unseen · {}", d.source),
    }
}

/// Canary marks on `id` (spec P4), as stored.
pub(super) fn canary_marks(world: &World, id: EntityId) -> Vec<super::model::CanaryFact> {
    world
        .get::<CanaryHitView>(id)
        .map(|c| {
            c.marks
                .iter()
                .map(|m| super::model::CanaryFact {
                    canary: m.canary.clone(),
                    hits: m.hits,
                    last: crate::history::HistoryId(m.last_txn),
                    request: m.request,
                    response: m.response,
                })
                .collect()
        })
        .unwrap_or_default()
}
