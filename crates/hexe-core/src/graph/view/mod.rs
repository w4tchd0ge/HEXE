//! The world read API (EG5, design `docs/arch/entity-graph-ecs.md` §5.11,
//! spec `docs/ux/entity-graph.md` P1–P6): the one way every screen and the
//! Apprentice read the entity graph. The questions are answered from the
//! engine's in-memory [`World`], with the store asked only for what the
//! world never holds (requests, values, JWTs, insertion points, sessions)
//! and, while the world is still building, for what it does not hold yet.
//!
//! A [`WorldGraph`] is built over the project's stores (the traffic store,
//! then `with_*` the findings and asset stores, scope, credentials and
//! catalogue), the [`SharedWorld`] built from them and the
//! [`PivotRegistry`] whose providers give the pivot rows (the engine passes
//! the world task's live one, plugins included). Its store half is the
//! module-private `Graph` (`super::derive`).
//!
//! - [`EntityRef`]: what is asked about (a durable key, or an old node).
//! - [`WorldGraph::resolve`], [`WorldGraph::roots`], [`WorldGraph::facets`],
//!   [`WorldGraph::neighbors`], [`WorldGraph::pivots`], [`WorldGraph::card`],
//!   [`WorldGraph::enrich`], [`WorldGraph::select`], [`WorldGraph::digest`].
//!
//! Locking: every read of the world is one short synchronous section through
//! [`SharedWorld::read`] that copies what it needs out; store queries and
//! `.await`s happen after it. Entity ids never leave a call. Every count is
//! bounded by the [`Caps`] (`Count::AtLeast` past a cap) and every
//! network- or file-supplied text is kept raw and capped (the TUI escapes).
//!
//! **Scope.** The world's `InScope`/`Excluded` markers are shown (the card's
//! `Scope` fact) and gate nothing: Orchestrate rows are gated by
//! [`crate::scope`] exactly as before.

mod card;
mod digest;
mod edit;
mod enrich;
pub mod entity_ref;
mod model;
mod neighbors;
mod pivots;

#[cfg(test)]
mod tests;

use std::sync::OnceLock;

use crate::assets::{AssetStore, Proto};
use crate::findings::FindingsStore;
use crate::history::{HistoryQuery, HistoryStore};
use crate::scope::SharedScope;

use super::derive::{Caps, CredRef, Graph, GraphResult, Orchestration};
use super::edge::Count;
use super::node::NodeId;
use super::pivot::HistoryFilter;
use super::shared::SharedWorld;
use super::world::components::{
    self, endpoint::EndpointPlace, host::host_spelling, host::host_spellings, param, Credential,
    Endpoint, Finding, Host, Param, Port, Service,
};
use super::world::systems::Registry;
use super::world::{
    EndpointPath, EntityId, EntityKey, HostKey, Key, KeyKind, PivotRegistry, World,
};

pub use card::location_label;
pub use digest::{CanaryDigest, EntityDigest, DIGEST_ROWS};
pub use edit::{
    edit_state, edit_state_for, editable_kind, plan_edit, plan_retag, ref_may_edit, tag_names,
    tagged_entities, EditBlock, EditPart, EditRefused, EditState, EntityEdit,
};
pub use entity_ref::{EntityRef, RefError};
pub use model::{
    AnnotationKind, BrowserCookieFact, CanaryFact, CookieRow, ElsewhereRow, EntityAnnotation,
    EntityAnnotationKind, EntityCard, EntityEnrichment, EntityFacets, EntityFact, EntityFocus,
    EntityGroup, EntityNeighbors, EntityNode, EntityRow, EntitySection, EntitySectionKind,
    EntityView, FocusFacts, GroupKind, MethodRow, NameFact, ParamRow, ScopeState, SelectionRef,
    StorageRow, TechFact, Tracked, ViewKind, NOTE_PREVIEW,
};

/// The built-in component registry, built once: its pivot providers are
/// what [`WorldGraph`] asks when the caller has no registry of its own (the
/// engine's scheduler owns the live one, plugins included).
pub fn builtin_registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(components::registry)
}

/// The built-in pivot providers ([`builtin_registry`]'s).
pub fn builtin_pivots() -> &'static PivotRegistry {
    builtin_registry().pivots()
}

/// The world read API over one project's stores and world.
pub struct WorldGraph<'a> {
    graph: Graph<'a>,
    world: &'a SharedWorld,
    pivots: &'a PivotRegistry,
}

impl std::fmt::Debug for WorldGraph<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorldGraph")
            .field("graph", &self.graph)
            .field("providers", &self.pivots.len())
            .finish_non_exhaustive()
    }
}

/// What a ref names in the world, read in one section (ids are only used
/// inside the call that read them; a stale one resolves to nothing).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Target {
    /// One entity of this kind.
    One(EntityId, KeyKind),
    /// A path: the endpoints under it, and where it is.
    Path {
        /// The endpoint entities (method endpoints) under the path.
        endpoints: Vec<EntityId>,
        /// The host spelling of the origin.
        host: String,
        /// The port of the origin.
        port: Option<u16>,
    },
    /// A project-wide param name: the param entities named so.
    Name(Vec<EntityId>),
    /// The world would hold it but does not (yet), with why.
    Missing(String),
    /// The world never holds it.
    Store,
}

impl<'a> WorldGraph<'a> {
    /// A read API over the traffic store `history` and `world`, with the
    /// pivot providers of `pivots` (the world task's live registry, plugins
    /// included, or [`builtin_pivots`] where there is no world task).
    /// Attach the other stores with the `with_*` calls: `world` must be the
    /// one built from these stores.
    pub fn new(
        history: &'a HistoryStore,
        world: &'a SharedWorld,
        pivots: &'a PivotRegistry,
    ) -> Self {
        Self {
            graph: Graph::new(history),
            world,
            pivots,
        }
    }

    /// Attaches the findings store (finding rows, a finding's request).
    pub fn with_findings(mut self, findings: &'a FindingsStore) -> Self {
        self.graph = self.graph.with_findings(findings);
        self
    }

    /// Attaches the asset store (a host's asset rows, Orchestrate rows).
    pub fn with_assets(mut self, assets: &'a AssetStore) -> Self {
        self.graph = self.graph.with_assets(assets);
        self
    }

    /// Attaches the project scope (gates Orchestrate rows and host
    /// enrichment).
    pub fn with_scope(mut self, scope: SharedScope) -> Self {
        self.graph = self.graph.with_scope(scope);
        self
    }

    /// Attaches the project's credential references (a credential the
    /// world does not hold yet).
    pub fn with_creds(mut self, creds: Vec<CredRef>) -> Self {
        self.graph = self.graph.with_creds(creds);
        self
    }

    /// Attaches the service-action catalogue, so a host or service offers
    /// concrete Orchestrate rows (M9c).
    pub fn with_orchestration(mut self, orchestration: Orchestration) -> Self {
        self.graph = self.graph.with_orchestration(orchestration);
        self
    }

    /// Overrides the caps (tests use tiny caps to assert bounding).
    pub fn with_caps(mut self, caps: Caps) -> Self {
        self.graph = self.graph.with_caps(caps);
        self
    }

    /// The caps in force.
    pub fn caps(&self) -> Caps {
        self.graph.caps_ref()
    }

    /// True while the world is still reading history, or the asset or
    /// findings store is ahead of what the world mirrors: counts from the
    /// world are lower bounds (spec P6 rule 8).
    pub fn building(&self) -> bool {
        let coverage = self.world.coverage();
        if !coverage.history.complete {
            return true;
        }
        if let Some(a) = self.graph.assets_ref() {
            if coverage.assets != Some(a.generation()) {
                return true;
            }
        }
        if let Some(f) = self.graph.findings_ref() {
            if coverage.findings != Some(f.generation()) {
                return true;
            }
        }
        false
    }

    /// Runs `f` on the world under the read lock.
    pub(super) fn read<R>(&self, f: impl FnOnce(&World) -> R) -> R {
        self.world.read(|world, _| f(world))
    }

    /// A bounded count of `filter`'s rows (probing `cap + 1`).
    pub(super) async fn count(&self, filter: &HistoryFilter, cap: usize) -> GraphResult<Count> {
        let (_, n) = self.graph.bounded_rows(filter.to_query(), cap).await?;
        Ok(n)
    }

    /// A bounded sample of `filter`'s rows, newest first, and the total.
    pub(super) async fn sample(
        &self,
        filter: &HistoryFilter,
    ) -> GraphResult<(Vec<crate::history::HistorySummary>, Count)> {
        let caps = self.caps();
        let mut q: HistoryQuery = filter.to_query();
        q.sort = (
            crate::history::SortColumn::Id,
            crate::history::SortDir::Desc,
        );
        let (rows, _) = self.graph.bounded_rows(q, caps.neighbor_sample).await?;
        let total = self.count(filter, caps.count_cap).await?;
        Ok((rows, total))
    }

    /// Resolves a ref to a labelled view (title, detail, its components,
    /// whether the world holds it) and the requests observed in it.
    pub async fn resolve(&self, r: &EntityRef) -> GraphResult<EntityView> {
        let building = self.building();
        let read = self.read(|world| {
            let target = lookup(world, r);
            let (kind, node, tracked) = label(world, r, &target);
            let (components, resolved) = match &target {
                Target::One(id, _) => (
                    world
                        .component_names(*id)
                        .into_iter()
                        .map(|c| c.as_str().to_owned())
                        .collect(),
                    world
                        .durable_key(*id)
                        .map(EntityRef::Entity)
                        .filter(|k| k != r),
                ),
                _ => (Vec::new(), None),
            };
            let observed = observed_filter(world, r, &target);
            (kind, node, tracked, components, resolved, observed)
        });
        let (kind, node, tracked, components, resolved, observed) = read;
        let node = match (kind, node) {
            (ViewKind::Virtual, None) | (ViewKind::Finding, None) => {
                let old = match r.to_node() {
                    Some(n) => self.graph.node(&n).await?,
                    None => None,
                };
                match old {
                    Some(n) => EntityNode::from_node(n),
                    None => EntityNode::new(r.clone(), format!("{} (gone)", r.kind_word()), None),
                }
            }
            (_, Some(node)) => node,
            (_, None) => EntityNode::new(r.clone(), r.to_string(), None),
        };
        let observed = match observed {
            Some(filter) => {
                let n = self.count(&filter, self.caps().count_cap).await?;
                Some((filter, n))
            }
            None => None,
        };
        Ok(EntityView {
            entity: r.clone(),
            resolved,
            kind,
            node,
            tracked,
            components,
            observed,
            building,
        })
    }

    /// Entry points: one row per host entity (scanned hosts first, then the
    /// rest, each by label; at most 200). While the world is still
    /// building, recent traffic hosts it does not hold yet are added as the
    /// old graph listed them.
    pub async fn roots(&self) -> GraphResult<Vec<EntityNode>> {
        const ROOTS: usize = 200;
        let mut nodes = self.read(|world| {
            let mut rows: Vec<(bool, String, EntityRef)> = Vec::new();
            for (id, _) in world.iter::<Host>() {
                let Some(label) = host_spelling(world, id) else {
                    continue;
                };
                let Ok(key) = HostKey::parse(&label) else {
                    continue;
                };
                let scanned = !components::host::scanned_ports(world, id).is_empty();
                rows.push((
                    !scanned,
                    label,
                    EntityRef::Entity(super::world::DurableKey::host(key)),
                ));
            }
            rows.sort();
            rows.into_iter()
                .take(ROOTS)
                .map(|(_, label, r)| EntityNode::new(r, label, Some("host".to_owned())))
                .collect::<Vec<_>>()
        });
        if self.building() && nodes.len() < ROOTS {
            let rows = self
                .graph
                .history_ref()
                .query(HistoryQuery {
                    limit: 200,
                    ..Default::default()
                })
                .await?;
            for row in rows {
                let held = self.read(|world| {
                    HostKey::parse(&row.host)
                        .ok()
                        .and_then(|k| world.lookup(&EntityKey::Host(k)))
                        .is_some()
                });
                let r = EntityRef::from_node(NodeId::Host(row.host.clone()));
                if held || nodes.iter().any(|n| n.entity == r) {
                    continue;
                }
                nodes.push(EntityNode::new(r, row.host, Some("host".to_owned())));
                if nodes.len() >= ROOTS {
                    break;
                }
            }
        }
        Ok(nodes)
    }

    /// Per-kind counts (`N+` while building or past a cap).
    pub async fn facets(&self) -> GraphResult<EntityFacets> {
        let building = self.building();
        let bound = |n: usize, open: bool| {
            if open {
                Count::AtLeast(n)
            } else {
                Count::Exact(n)
            }
        };
        let mut facets = self.read(|world| EntityFacets {
            hosts: bound(world.iter::<Host>().count(), building),
            services: bound(world.iter::<Service>().count(), building),
            endpoints: bound(
                world
                    .iter::<Endpoint>()
                    .filter(|(_, e)| e.method != super::world::Method::any())
                    .count(),
                building || world.endpoints_truncated(),
            ),
            params: bound(world.iter::<Param>().count(), building),
            requests: Count::Exact(0),
            findings: bound(world.iter::<Finding>().count(), building),
            credentials: Count::Exact(world.iter::<Credential>().count()),
        });
        let (_, requests) = self
            .graph
            .bounded_rows(HistoryQuery::default(), self.caps().count_cap)
            .await?;
        facets.requests = requests;
        Ok(facets)
    }

    /// Everything the Graph view shows around a ref: its view, neighbours,
    /// pivots, enrichment (a request), the facets, and for a host, port,
    /// endpoint or param the card facts it shows ([`FocusFacts`]).
    pub async fn focus(&self, r: &EntityRef) -> GraphResult<EntityFocus> {
        let view = self.resolve(r).await?;
        let neighbors = self.neighbors(r).await?;
        let pivots = self.pivots(r).await?;
        let enrichment = match r.node() {
            Some(NodeId::Request(id)) => Some(self.enrich(*id).await?),
            _ => None,
        };
        let facets = self.facets().await?;
        let carded = matches!(
            view.kind,
            ViewKind::Host | ViewKind::Port | ViewKind::Endpoint | ViewKind::Param
        );
        // The card's facts are extras: a card that cannot be read leaves
        // them out, never the focus (as the view's own card ask did).
        let facts = if carded {
            match self.card(r).await {
                Ok(card) => Some(FocusFacts::of(&card)),
                Err(e) => {
                    tracing::debug!(error = %e, "graph focus: no card facts");
                    None
                }
            }
        } else {
            None
        };
        Ok(EntityFocus {
            view,
            neighbors,
            pivots,
            enrichment,
            facets,
            facts,
        })
    }
}

// ---- resolution --------------------------------------------------------------

/// What `r` names in `world`.
pub(super) fn lookup(world: &World, r: &EntityRef) -> Target {
    match r {
        EntityRef::Entity(key) => match world.lookup_durable(key) {
            Some(id) => Target::One(id, key.kind()),
            None => Target::Missing(missing_reason(key.kind())),
        },
        EntityRef::Node(node) => lookup_node(world, node),
    }
}

fn missing_reason(kind: KeyKind) -> String {
    match kind {
        KeyKind::Host => "not in the graph yet".to_owned(),
        KeyKind::Endpoint | KeyKind::Param => "not tracked one by one".to_owned(),
        _ => "not in the graph".to_owned(),
    }
}

fn lookup_host(world: &World, spelling: &str) -> Result<EntityId, String> {
    let key = HostKey::parse(spelling).map_err(|e| e.to_string())?;
    world
        .lookup(&EntityKey::Host(key))
        .ok_or_else(|| missing_reason(KeyKind::Host))
}

/// The tcp port `number` of host `host` (a udp one when there is no tcp).
fn lookup_port(world: &World, host: EntityId, number: u16) -> Option<EntityId> {
    let n = std::num::NonZeroU16::new(number)?;
    [Proto::Tcp, Proto::Udp, Proto::Sctp]
        .into_iter()
        .find_map(|proto| {
            world.lookup(&EntityKey::Port {
                host,
                proto,
                number: n,
            })
        })
}

fn lookup_node(world: &World, node: &NodeId) -> Target {
    match node {
        NodeId::Host(h) => match lookup_host(world, h) {
            Ok(id) => Target::One(id, KeyKind::Host),
            Err(why) => Target::Missing(why),
        },
        NodeId::Service { host, port } => match lookup_host(world, host) {
            Ok(h) => match lookup_port(world, h, *port) {
                Some(id) => Target::One(id, KeyKind::Port),
                None => Target::Missing("not in the graph yet".to_owned()),
            },
            Err(why) => Target::Missing(why),
        },
        NodeId::Cred(k) => match EntityKey::credential(k).ok().and_then(|k| world.lookup(&k)) {
            Some(id) => Target::One(id, KeyKind::Credential),
            None => Target::Missing(missing_reason(KeyKind::Credential)),
        },
        NodeId::Finding(f) => match world.lookup(&EntityKey::Finding(*f)) {
            Some(id) => Target::One(id, KeyKind::Finding),
            None => Target::Missing(missing_reason(KeyKind::Finding)),
        },
        NodeId::Endpoint { origin, path } => path_target(world, origin, path),
        NodeId::ParamName(name) => {
            // The world's by-name index: O(matches), never a walk of every
            // param under the read lock.
            let ids: Vec<EntityId> = world
                .key_index()
                .params_named(false, name)
                .into_iter()
                .filter(|id| world.get::<Param>(*id).is_some())
                .take(param::ELSEWHERE_CAP)
                .collect();
            Target::Name(ids)
        }
        _ => Target::Store,
    }
}

/// The method endpoints under `path` on the origin's port.
fn path_target(world: &World, origin: &str, path: &str) -> Target {
    let Some((host, port)) = entity_ref::origin_parts(origin) else {
        return Target::Path {
            endpoints: Vec::new(),
            host: super::derive::host_of_origin(origin),
            port: None,
        };
    };
    let endpoints = (|| {
        let h = lookup_host(world, &host).ok()?;
        let p = lookup_port(world, h, port)?;
        let want = EndpointPath::new(if path.is_empty() {
            b"/"
        } else {
            path.as_bytes()
        })
        .ok()?;
        let mut ids: Vec<(String, EntityId)> = world
            .neighbors(p, &super::world::RelKind::Contains, super::world::Dir::Out)
            .iter()
            .filter_map(|e| {
                let ep = world.get::<Endpoint>(*e)?;
                (ep.path == want && ep.method != super::world::Method::any())
                    .then(|| (ep.method.as_str().to_owned(), *e))
            })
            .collect();
        // The Map tree's method order (one order everywhere, UX review 5).
        ids.sort_by(|a, b| crate::surface::method_order(&a.0, &b.0));
        Some(ids.into_iter().map(|(_, id)| id).collect::<Vec<_>>())
    })()
    .unwrap_or_default();
    Target::Path {
        endpoints,
        host,
        port: Some(port),
    }
}

/// The spelling a ref addresses a host by (its own, or the entity's).
pub(super) fn ref_host_spelling(world: &World, r: &EntityRef, target: &Target) -> Option<String> {
    match r.to_node() {
        Some(NodeId::Host(h)) | Some(NodeId::Service { host: h, .. }) => Some(h),
        _ => match target {
            Target::One(id, KeyKind::Host) => host_spelling(world, *id),
            _ => None,
        },
    }
}

/// The view kind, the labelled node (when the world can label it) and
/// whether it is tracked.
fn label(world: &World, r: &EntityRef, target: &Target) -> (ViewKind, Option<EntityNode>, Tracked) {
    let node = |label: String, detail: &str| {
        Some(EntityNode::new(r.clone(), label, Some(detail.to_owned())))
    };
    match (r.to_node(), target) {
        (_, Target::Store) => (ViewKind::Virtual, None, Tracked::Store),
        (Some(NodeId::Endpoint { origin, path }), Target::Path { endpoints, .. }) => (
            ViewKind::Path,
            node(path, &origin),
            Tracked::Set(endpoints.len()),
        ),
        (Some(NodeId::ParamName(name)), Target::Name(ids)) => (
            ViewKind::ParamName,
            node(name, "param"),
            Tracked::Set(ids.len()),
        ),
        (_, Target::One(id, kind)) => {
            let (kind, n) = entity_label(world, r, *id, *kind);
            (kind, n, Tracked::Entity)
        }
        (old, Target::Missing(why)) => {
            let kind = match r.durable().map(|k| k.kind()) {
                Some(k) => kind_of_key(k),
                None => match old.as_ref().map(|n| n.kind()) {
                    Some(super::node::NodeKind::Host) => ViewKind::Host,
                    Some(super::node::NodeKind::Service) => ViewKind::Port,
                    Some(super::node::NodeKind::Cred) => ViewKind::Credential,
                    Some(super::node::NodeKind::Finding) => ViewKind::Finding,
                    _ => ViewKind::Virtual,
                },
            };
            let n = match old {
                Some(NodeId::Host(h)) => node(h, "host"),
                Some(NodeId::Service { host, port }) => node(format!("{host}:{port}"), "service"),
                Some(NodeId::Cred(k)) => node(k, "credential"),
                _ => None,
            };
            (kind, n, Tracked::NotTracked(why.clone()))
        }
        _ => (ViewKind::Virtual, None, Tracked::Store),
    }
}

fn kind_of_key(k: KeyKind) -> ViewKind {
    match k {
        KeyKind::Host => ViewKind::Host,
        KeyKind::Port => ViewKind::Port,
        KeyKind::Endpoint => ViewKind::Endpoint,
        KeyKind::Param => ViewKind::Param,
        KeyKind::Credential => ViewKind::Credential,
        KeyKind::Finding => ViewKind::Finding,
        KeyKind::Plugin => ViewKind::Plugin,
    }
}

/// `METHOD /path` of an endpoint entity.
pub(super) fn endpoint_label(world: &World, id: EntityId) -> Option<String> {
    let e = world.get::<Endpoint>(id)?;
    Some(format!("{} {}", e.method.as_str(), e.path.as_str()))
}

/// `host:port` of where an endpoint entity sits.
pub(super) fn place_text(place: &EndpointPlace) -> String {
    let host = place.hosts.first().cloned().unwrap_or_default();
    format!("{host}:{}", place.port)
}

/// The labelled node of one entity.
pub(super) fn entity_label(
    world: &World,
    r: &EntityRef,
    id: EntityId,
    kind: KeyKind,
) -> (ViewKind, Option<EntityNode>) {
    let node =
        |label: String, detail: Option<String>| Some(EntityNode::new(r.clone(), label, detail));
    match kind {
        KeyKind::Host => {
            let label = ref_host_spelling(world, r, &Target::One(id, kind))
                .or_else(|| host_spelling(world, id))
                .unwrap_or_default();
            (ViewKind::Host, node(label, Some("host".to_owned())))
        }
        KeyKind::Port => {
            let (host, port) = match r.to_node() {
                Some(NodeId::Service { host, port }) => (host, port),
                _ => (
                    world
                        .ancestors(id, &super::world::RelKind::Contains)
                        .first()
                        .and_then(|h| host_spelling(world, *h))
                        .unwrap_or_default(),
                    world.get::<Port>(id).map_or(0, |p| p.number),
                ),
            };
            (
                ViewKind::Port,
                node(format!("{host}:{port}"), Some("service".to_owned())),
            )
        }
        KeyKind::Endpoint => {
            let label = endpoint_label(world, id).unwrap_or_default();
            let detail = EndpointPlace::of(world, id)
                .map(|p| entity_ref::origin_of(p.hosts.first().map_or("", String::as_str), p.port));
            (ViewKind::Endpoint, node(label, detail))
        }
        KeyKind::Param => {
            let p = world.get::<Param>(id);
            let label = p.map(Param::display_name).unwrap_or_default();
            let at = param::param_endpoint(world, id).and_then(|e| endpoint_label(world, e));
            let detail = match (p, at) {
                (Some(p), Some(at)) => Some(format!("{} · {at}", p.location.as_str())),
                (Some(p), None) => Some(p.location.as_str().to_owned()),
                _ => None,
            };
            (ViewKind::Param, node(label, detail))
        }
        KeyKind::Credential => {
            let label = world
                .get::<Credential>(id)
                .map(|c| c.label.clone())
                .or_else(|| match r.to_node() {
                    Some(NodeId::Cred(k)) => Some(k),
                    _ => None,
                })
                .unwrap_or_default();
            (
                ViewKind::Credential,
                node(label, Some("credential".to_owned())),
            )
        }
        KeyKind::Finding => match world.get::<Finding>(id) {
            Some(f) => (
                ViewKind::Finding,
                node(f.title.clone(), Some(format!("F-{}", f.seq))),
            ),
            None => (ViewKind::Finding, None),
        },
        KeyKind::Plugin => {
            let label = world
                .keys_of(id)
                .iter()
                .find_map(|k| match k {
                    Key::Plugin { key, .. } => Some(key.as_str().to_owned()),
                    _ => None,
                })
                .unwrap_or_default();
            (ViewKind::Plugin, node(label, Some("entity".to_owned())))
        }
    }
}

/// The filter of the requests "observed in" a ref (a virtual relation,
/// answered by the store), when it has one.
fn observed_filter(world: &World, r: &EntityRef, target: &Target) -> Option<HistoryFilter> {
    match target {
        Target::One(id, KeyKind::Host) => {
            let mut hosts = host_spellings(world, *id);
            if let Some(h) = ref_host_spelling(world, r, target) {
                hosts.retain(|x| x != &h);
                hosts.insert(0, h);
            }
            Some(HistoryFilter::requests_under(&hosts, None, None))
        }
        Target::One(id, KeyKind::Port) => {
            let host = world.ancestors(*id, &super::world::RelKind::Contains);
            let hosts = host.first().map(|h| host_spellings(world, *h))?;
            let port = world.get::<Port>(*id).map(|p| p.number).or_else(|| {
                world.keys_of(*id).iter().find_map(|k| match k {
                    Key::Port { number, .. } => Some(number.get()),
                    _ => None,
                })
            })?;
            Some(HistoryFilter::requests_under(&hosts, Some(port), None))
        }
        Target::One(id, KeyKind::Endpoint) => EndpointPlace::of(world, *id).map(|p| p.requests()),
        Target::One(id, KeyKind::Param) => {
            let p = world.get::<Param>(*id)?;
            let place =
                param::param_endpoint(world, *id).and_then(|e| EndpointPlace::of(world, e))?;
            let mut f = if place.is_cookie_root() {
                HistoryFilter::requests_under(&place.hosts, Some(place.port), None)
            } else {
                place.requests()
            };
            f.text = Some(format!("{}=", p.display_name()));
            f.search_bodies = !matches!(
                p.location,
                super::world::ParamLocation::Query | super::world::ParamLocation::Cookie
            );
            Some(f)
        }
        Target::Path { host, port, .. } => match r.to_node() {
            Some(NodeId::Endpoint { path, .. }) => Some(HistoryFilter::requests_under(
                std::slice::from_ref(host),
                *port,
                Some(&path),
            )),
            _ => None,
        },
        Target::Name(_) => match r.to_node() {
            Some(NodeId::ParamName(name)) => Some(HistoryFilter {
                text: Some(format!("{name}=")),
                search_bodies: true,
                has_params: true,
                ..Default::default()
            }),
            _ => None,
        },
        Target::Missing(_) => match r.to_node() {
            Some(NodeId::Host(h)) => Some(HistoryFilter {
                host: Some(h),
                ..Default::default()
            }),
            Some(NodeId::Service { host, port }) => Some(HistoryFilter {
                host: Some(host),
                port: Some(port),
                ..Default::default()
            }),
            _ => None,
        },
        _ => None,
    }
}
