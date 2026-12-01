//! World-backed reverse enrichment and editor-selection resolution (EG5,
//! spec P3/P4).
//!
//! The enrichment keeps today's lines in today's order (lineage, open
//! ports, JWT cookies, params) with the param part as the spec's two
//! clauses (`id seen 41 times here · same name on 6 other endpoints`) and
//! one canary clause at the end. A param the world does not hold yet (the
//! history read is still running) keeps the old whole-project clause.

use std::collections::BTreeSet;
use std::num::NonZeroU16;

use crate::assets::Proto;
use crate::history::{HistoryId, HistoryQuery};
use crate::http::{HttpMessage, Span, TokenKind};
use crate::insertion::InsertionPoint;

use super::super::derive::{jwt_cookies, GraphResult};
use super::super::edge::Count;
use super::super::feed;
use super::super::node::NodeId;
use super::super::select::node_for_selection;
use super::super::world::components::{param, Param, Seen};
use super::super::world::{
    EndpointPath, EntityId, EntityKey, HostKey, Method, ParamLocation, ParamName, World,
};
use super::entity_ref::EntityRef;
use super::model::{
    AnnotationKind, EntityAnnotation, EntityAnnotationKind, EntityEnrichment, SelectionRef,
};
use super::neighbors::canary_marks;
use super::{endpoint_label, WorldGraph};

/// Most canary clauses one request gets.
const CANARY_LINES: usize = 3;

/// The endpoint entity of a request sent to `host:port`.
fn request_endpoint(world: &World, host: &str, port: u16, request: &[u8]) -> Option<EntityId> {
    let place = feed::row_place(host, port, request)?;
    let port = port_of(world, host, port)?;
    world.lookup(&EntityKey::Endpoint {
        port,
        method: place.method,
        path: place.path,
    })
}

/// The tcp port entity of `host:port`.
fn port_of(world: &World, host: &str, port: u16) -> Option<EntityId> {
    let h = world.lookup(&EntityKey::Host(HostKey::parse(host).ok()?))?;
    world.lookup(&EntityKey::Port {
        host: h,
        proto: Proto::Tcp,
        number: NonZeroU16::new(port)?,
    })
}

/// The cookie root endpoint (`*`, `/`) of `host:port`.
fn cookie_root(world: &World, host: &str, port: u16) -> Option<EntityId> {
    let port = port_of(world, host, port)?;
    world.lookup(&EntityKey::Endpoint {
        port,
        method: Method::any(),
        path: EndpointPath::root(),
    })
}

/// How many other endpoints carry a param of `id`'s name, bounded.
fn other_endpoints(world: &World, id: EntityId) -> Count {
    let (others, total) = param::same_name_elsewhere(world, id);
    let mine = param::param_endpoint(world, id);
    let distinct: BTreeSet<EntityId> = others
        .iter()
        .filter_map(|o| param::param_endpoint(world, *o))
        .filter(|e| Some(*e) != mine)
        .collect();
    match total {
        Count::AtLeast(_) => Count::AtLeast(distinct.len()),
        Count::Exact(_) => Count::Exact(distinct.len()),
    }
}

/// A param of the request as the world holds it.
struct HeldParam {
    name: String,
    entity: EntityRef,
    here: u64,
    elsewhere: Count,
}

impl WorldGraph<'_> {
    /// The reverse enrichment of a stored request (spec P3/P4 lines).
    pub async fn enrich(&self, id: HistoryId) -> GraphResult<EntityEnrichment> {
        let building = self.building();
        let Some(record) = self.graph.history_ref().get(id).await? else {
            return Ok(EntityEnrichment {
                lines: Vec::new(),
                building,
            });
        };
        let s = &record.summary;
        let caps = self.caps();
        let mut lines = Vec::new();
        if let Some(parent) = s.parent_id {
            lines.push(EntityAnnotation {
                kind: EntityAnnotationKind::Old(AnnotationKind::Lineage),
                text: format!("resend/mutation of request {parent}"),
                target: EntityRef::from_node(NodeId::Request(parent)),
            });
        }
        let request = record.request.as_bytes();
        // What the world holds of this request: its host's ports, its
        // endpoint's params and canary marks.
        let read = self.read(|world| {
            let host = HostKey::parse(&s.host)
                .ok()
                .and_then(|k| world.lookup(&EntityKey::Host(k)));
            let ports =
                host.map(|h| super::super::world::components::host::scanned_ports(world, h));
            let endpoint = request_endpoint(world, &s.host, s.port, request);
            let mut held: Vec<(ParamLocation, ParamName, Option<HeldParam>)> = Vec::new();
            let msg = HttpMessage::request(request.to_vec());
            let mut seen = BTreeSet::new();
            for (location, name, _) in feed::request_params(&msg) {
                if location == ParamLocation::Cookie || !seen.insert((location, name.clone())) {
                    continue;
                }
                if held.len() >= caps.param_cap {
                    break;
                }
                let entity = endpoint.and_then(|e| {
                    world.lookup(&EntityKey::Param {
                        endpoint: e,
                        location,
                        name: name.clone(),
                    })
                });
                let found = entity.and_then(|p| {
                    Some(HeldParam {
                        name: world.get::<Param>(p)?.display_name(),
                        entity: EntityRef::Entity(world.durable_key(p)?),
                        here: world.get::<Seen>(p).map_or(0, |s| s.count),
                        elsewhere: other_endpoints(world, p),
                    })
                });
                held.push((location, name, found));
            }
            let canaries: Vec<String> = endpoint
                .map(|e| canary_marks(world, e))
                .unwrap_or_default()
                .into_iter()
                .filter(|m| m.response)
                .map(|m| m.canary)
                .take(CANARY_LINES)
                .collect();
            let endpoint_ref = endpoint
                .and_then(|e| world.durable_key(e))
                .map(EntityRef::Entity);
            (ports, held, canaries, endpoint_ref)
        });
        let (ports, held, canaries, endpoint_ref) = read;
        // Open ports (the world's when it holds the host, else the store's).
        match ports {
            Some(ports) => {
                for p in ports.into_iter().take(caps.neighbor_sample) {
                    lines.push(EntityAnnotation {
                        kind: EntityAnnotationKind::Old(AnnotationKind::OpenPort),
                        text: format!("this host also has {} open", p.label()),
                        target: EntityRef::from_node(NodeId::Service {
                            host: s.host.clone(),
                            port: p.port,
                        }),
                    });
                }
            }
            None => {
                for edge in self.graph.host_services(&s.host).await? {
                    lines.push(EntityAnnotation {
                        kind: EntityAnnotationKind::Old(AnnotationKind::OpenPort),
                        text: format!("this host also has {} open", edge.to.label),
                        target: EntityRef::from_node(edge.to.id),
                    });
                }
            }
        }
        for (name, token) in jwt_cookies(&record.request) {
            let detail = crate::transmuter::jwt_decode(&token)
                .ok()
                .and_then(|p| p.alg)
                .map(|alg| format!("alg={alg}"))
                .unwrap_or_else(|| "unparsed header".into());
            lines.push(EntityAnnotation {
                kind: EntityAnnotationKind::Old(AnnotationKind::JwtCookie),
                text: format!("cookie `{name}` decodes as a JWT ({detail})"),
                target: EntityRef::from_node(NodeId::Jwt(token)),
            });
        }
        for (location, name, found) in held {
            match found {
                Some(p) => {
                    if p.here <= 1 && p.elsewhere.value() == 0 {
                        continue;
                    }
                    // QA-EG5-10: `1 time`, `1 other endpoint`.
                    let times = if p.here == 1 { "time" } else { "times" };
                    let mut text = format!("{} seen {} {times} here", p.name, p.here);
                    if p.elsewhere.value() > 0 {
                        let one = matches!(p.elsewhere, Count::Exact(1));
                        text.push_str(&format!(
                            " · same name on {} other endpoint{}",
                            p.elsewhere.label(),
                            if one { "" } else { "s" }
                        ));
                    }
                    lines.push(EntityAnnotation {
                        kind: EntityAnnotationKind::ParamHere,
                        text,
                        target: p.entity,
                    });
                }
                None => {
                    // The old whole-project clause, from the store.
                    let shown = param::display_name(location, &name);
                    let (_, total) = self
                        .graph
                        .bounded_rows(
                            HistoryQuery {
                                text: Some(format!("{shown}=")),
                                has_params: true,
                                search_bodies: true,
                                ..Default::default()
                            },
                            caps.count_cap,
                        )
                        .await?;
                    let others = super::super::derive::decrement(total);
                    if others.value() > 0 {
                        lines.push(EntityAnnotation {
                            kind: EntityAnnotationKind::Old(AnnotationKind::ParamCrossRef),
                            text: format!(
                                "param `{shown}` appeared in {} other requests",
                                others.label()
                            ),
                            target: EntityRef::from_node(NodeId::ParamName(shown)),
                        });
                    }
                }
            }
        }
        for canary in canaries {
            lines.push(EntityAnnotation {
                kind: EntityAnnotationKind::Canary,
                text: format!("canary {canary} reflects here"),
                target: endpoint_ref
                    .clone()
                    .unwrap_or_else(|| EntityRef::from_node(NodeId::Request(id))),
            });
        }
        Ok(EntityEnrichment { lines, building })
    }

    /// What a request-editor selection stands on (spec P3): the param
    /// entity of the request's endpoint when `target` (`host`, `port`: where
    /// the request was sent) is known and the world holds it, a cookie
    /// under the port's root, else the old whole-project node. `None` when
    /// the selection is no param or cookie token.
    pub fn select(
        &self,
        msg: &HttpMessage,
        target: Option<(&str, u16)>,
        span: Span,
    ) -> Option<SelectionRef> {
        let old = node_for_selection(msg, span)?;
        let name = match &old {
            NodeId::ParamName(n) | NodeId::Cookie(n) => n.clone(),
            NodeId::ParamValue { name, .. } => name.clone(),
            _ => return None,
        };
        let held = target.and_then(|(host, port)| {
            let (location, raw) = selection_param(msg, span, &old)?;
            let key = ParamName::new(location, raw.as_bytes()).ok()?;
            self.read(|world| {
                let endpoint = if location == ParamLocation::Cookie {
                    cookie_root(world, host, port)?
                } else {
                    request_endpoint(world, host, port, msg.as_bytes())?
                };
                let p = world.lookup(&EntityKey::Param {
                    endpoint,
                    location,
                    name: key,
                })?;
                let at = if location == ParamLocation::Cookie {
                    format!("cookie on {host}:{port}")
                } else {
                    endpoint_label(world, endpoint)?
                };
                Some((EntityRef::Entity(world.durable_key(p)?), at))
            })
        });
        Some(match held {
            Some((entity, at)) => SelectionRef {
                entity,
                title: format!("{name} · {at}"),
                this_endpoint: true,
            },
            None => SelectionRef {
                entity: EntityRef::from_node(old),
                title: format!("{name} · any endpoint"),
                this_endpoint: false,
            },
        })
    }
}

/// The location and raw name of the param a selection stands on, as the
/// traffic ingest keys it.
fn selection_param(msg: &HttpMessage, span: Span, old: &NodeId) -> Option<(ParamLocation, String)> {
    if let Ok(point) = InsertionPoint::from_selection(msg, span) {
        if let Some(location) = ParamLocation::from_context(&point.context) {
            let raw = point
                .context
                .json_path()
                .map(str::to_owned)
                .unwrap_or_else(|| point.name.clone());
            return Some((location, raw));
        }
    }
    let token = msg.tokens().iter().find(|t| t.span == span)?;
    let text = String::from_utf8_lossy(msg.span_bytes(span)).into_owned();
    match (token.kind, old) {
        (TokenKind::QueryParamName, _) => Some((ParamLocation::Query, text)),
        (TokenKind::BodyParamName, _) => Some((ParamLocation::Form, text)),
        (TokenKind::CookieName, _) => Some((ParamLocation::Cookie, text)),
        _ => None,
    }
}
