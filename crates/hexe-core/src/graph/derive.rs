//! The store half of the graph (EG5): what the world never holds, derived
//! by querying the one engagement store at call time. Every method queries
//! the [`HistoryStore`] (+ the findings and asset tables of the same DB),
//! over the F5 indexes, with hard caps so a pivot on a param that appears in
//! 100k rows cannot hang the UI.
//!
//! Only [`super::view::WorldGraph`] calls [`Graph`]: for virtual nodes
//! (requests, lineage, sessions, values, cookies, JWTs, insertion points, a
//! path, a project-wide param name), and for a host, service, credential or
//! finding the world does not hold (yet). Pivots of a host or a service are
//! the world's pivot providers', never asked here.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::actions::{ActionRegistry, Availability};
use crate::assets::{AssetStore, AssetsError, Proto};
use crate::findings::{FindingsError, FindingsQuery, FindingsStore};
use crate::history::{
    HistoryError, HistoryId, HistoryQuery, HistoryRecord, HistoryStore, HistorySummary,
};
use crate::http::HttpMessage;
use crate::insertion::{discover, Context};
use crate::scope::SharedScope;

use super::edge::{Count, Edge, EdgeGroup, EdgeKind, Neighbors};
use super::node::{Node, NodeId};
use super::pivot::{HistoryFilter, Pivot, PivotAction, PivotGroup};

/// Hard caps that keep every derivation query bounded. Overridable in tests.
#[derive(Debug, Clone, Copy)]
pub struct Caps {
    /// Max neighbours shown per edge group.
    pub neighbor_sample: usize,
    /// Probe limit for a bounded count (reports `cap+` beyond it).
    pub count_cap: usize,
    /// Max params/cookies derived from one request.
    pub param_cap: usize,
    /// Max findings scanned when matching a finding's origin to a request.
    pub findings_scan: usize,
}

impl Default for Caps {
    fn default() -> Self {
        Self {
            neighbor_sample: 25,
            count_cap: 500,
            param_cap: 24,
            findings_scan: 300,
        }
    }
}

/// The service-action catalogue + tool availability the graph needs to derive
/// [`PivotAction::Orchestrate`] rows (M9c). Supplied by the engine from the
/// same [`ActionRegistry`] and availability cache the Target › Services "Run ▸"
/// menu uses — so the mapping (445 → nxc, 80/443 → ffuf) and the
/// "only offer available tools" rule are the *existing* ones, not a parallel
/// catalogue.
#[derive(Clone)]
pub struct Orchestration {
    /// The loaded service actions (built-in + user `[[actions]]`).
    registry: Arc<ActionRegistry>,
    /// Tool availability by tool id (only `Present` tools are offered).
    availability: BTreeMap<String, Availability>,
}

impl Orchestration {
    /// A catalogue over `registry` with the tools' `availability`.
    pub fn new(
        registry: Arc<ActionRegistry>,
        availability: BTreeMap<String, Availability>,
    ) -> Self {
        Self {
            registry,
            availability,
        }
    }

    /// The action catalogue (U9: the card's Next rows).
    pub fn registry(&self) -> &ActionRegistry {
        &self.registry
    }

    /// What the availability probe found for `tool` (`None`: not probed).
    pub fn availability_of(&self, tool: &str) -> Option<&Availability> {
        self.availability.get(tool)
    }

    /// Whether `tool` is installed (and so offerable).
    pub(crate) fn available(&self, tool: &str) -> bool {
        matches!(
            self.availability.get(tool),
            Some(Availability::Present { .. })
        )
    }
}

impl std::fmt::Debug for Orchestration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Orchestration")
            .field("actions", &self.registry.actions().len())
            .field("tools", &self.availability.len())
            .finish()
    }
}

/// A credential, as the graph sees it (decoupled from the TUI creds backend).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredRef {
    /// Opaque key ([`NodeId::Cred`]).
    pub key: String,
    /// Display label (`alice@CORP`).
    pub label: String,
    /// Hosts this credential applies to.
    pub hosts: Vec<String>,
    /// `kind · who` (`password · CORP\\alice`): never a secret (U9).
    pub detail: String,
}

/// Errors from graph derivation (just the underlying store errors).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum GraphError {
    /// A history query failed.
    #[error(transparent)]
    History(#[from] HistoryError),
    /// A findings query failed.
    #[error(transparent)]
    Findings(#[from] FindingsError),
    /// An assets query failed.
    #[error(transparent)]
    Assets(#[from] AssetsError),
}

/// Result of a graph derivation.
pub type GraphResult<T> = Result<T, GraphError>;

/// The store half of the graph. Holds borrowed store handles; builds
/// virtual nodes, typed edges and pivots by querying them at call time.
pub(crate) struct Graph<'a> {
    history: &'a HistoryStore,
    findings: Option<&'a FindingsStore>,
    assets: Option<&'a AssetStore>,
    scope: Option<SharedScope>,
    creds: Vec<CredRef>,
    orchestration: Option<Orchestration>,
    caps: Caps,
}

impl std::fmt::Debug for Graph<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Graph")
            .field("findings", &self.findings.is_some())
            .field("assets", &self.assets.is_some())
            .field("scope", &self.scope.is_some())
            .field("creds", &self.creds.len())
            .field("orchestration", &self.orchestration)
            .field("caps", &self.caps)
            .finish_non_exhaustive()
    }
}

impl<'a> Graph<'a> {
    /// A graph over just the traffic store.
    pub fn new(history: &'a HistoryStore) -> Self {
        Self {
            history,
            findings: None,
            assets: None,
            scope: None,
            creds: Vec::new(),
            orchestration: None,
            caps: Caps::default(),
        }
    }

    /// Attaches the findings store (finding nodes/edges).
    pub fn with_findings(mut self, findings: &'a FindingsStore) -> Self {
        self.findings = Some(findings);
        self
    }

    /// Attaches the asset store (host/service/port nodes).
    pub fn with_assets(mut self, assets: &'a AssetStore) -> Self {
        self.assets = Some(assets);
        self
    }

    /// Attaches the project scope (gates Orchestrate pivots and host enrich).
    pub fn with_scope(mut self, scope: SharedScope) -> Self {
        self.scope = Some(scope);
        self
    }

    /// Attaches credential references (cred nodes).
    pub fn with_creds(mut self, creds: Vec<CredRef>) -> Self {
        self.creds = creds;
        self
    }

    /// Attaches the service-action catalogue + availability so a host/service
    /// node offers concrete `Orchestrate` pivots (M9c). Without it, a
    /// host/service node still offers the generic "open the Run menu" pivot.
    pub fn with_orchestration(mut self, orchestration: Orchestration) -> Self {
        self.orchestration = Some(orchestration);
        self
    }

    /// Overrides the caps (tests use tiny caps to assert bounding).
    pub fn with_caps(mut self, caps: Caps) -> Self {
        self.caps = caps;
        self
    }

    /// The active caps.
    pub(super) fn caps_ref(&self) -> Caps {
        self.caps
    }

    /// The traffic store.
    pub(super) fn history_ref(&self) -> &HistoryStore {
        self.history
    }

    /// The findings store, if attached.
    pub(super) fn findings_ref(&self) -> Option<&FindingsStore> {
        self.findings
    }

    /// The asset store, if attached.
    pub(super) fn assets_ref(&self) -> Option<&AssetStore> {
        self.assets
    }

    /// The scope, if attached.
    pub(super) fn scope_ref(&self) -> Option<&SharedScope> {
        self.scope.as_ref()
    }

    /// The credential references.
    pub(super) fn creds_ref(&self) -> &[CredRef] {
        &self.creds
    }

    /// The action catalogue, if attached.
    pub(super) fn orchestration_ref(&self) -> Option<&Orchestration> {
        self.orchestration.as_ref()
    }

    // -- helpers ------------------------------------------------------------

    /// Runs a history query capped at `cap` rows, reporting a bounded count.
    pub(super) async fn bounded_rows(
        &self,
        mut q: HistoryQuery,
        cap: usize,
    ) -> GraphResult<(Vec<HistorySummary>, Count)> {
        q.limit = u32::try_from(cap.saturating_add(1)).unwrap_or(u32::MAX);
        let mut rows = self.history.query(q).await?;
        let count = if rows.len() > cap {
            rows.truncate(cap);
            Count::AtLeast(cap)
        } else {
            Count::Exact(rows.len())
        };
        Ok((rows, count))
    }

    /// Summary of one row by id.
    async fn summary(&self, id: HistoryId) -> GraphResult<Option<HistorySummary>> {
        Ok(self.history.get(id).await?.map(|r| r.summary))
    }

    // -- node resolution ----------------------------------------------------

    /// Resolves an id into a labelled node (`None` if the row is gone).
    pub async fn node(&self, id: &NodeId) -> GraphResult<Option<Node>> {
        let node = match id {
            NodeId::Request(hid) => self.summary(*hid).await?.map(|s| request_node(&s)),
            NodeId::Host(h) => Some(host_node(h)),
            NodeId::Service { host, port } => Some(Node::with_detail(
                id.clone(),
                format!("{host}:{port}"),
                "service",
            )),
            NodeId::Endpoint { origin, path } => {
                Some(Node::with_detail(id.clone(), path.clone(), origin.clone()))
            }
            NodeId::ParamName(name) => Some(Node::new(id.clone(), name.clone())),
            NodeId::ParamValue { name, value } => Some(Node::with_detail(
                id.clone(),
                format!("{name}={value}"),
                "param value",
            )),
            NodeId::Cookie(name) => Some(Node::with_detail(id.clone(), name.clone(), "cookie")),
            NodeId::Jwt(token) => Some(jwt_node(token)),
            NodeId::Cred(key) => {
                let label = self
                    .creds
                    .iter()
                    .find(|c| &c.key == key)
                    .map(|c| c.label.clone())
                    .unwrap_or_else(|| key.clone());
                Some(Node::with_detail(id.clone(), label, "credential"))
            }
            NodeId::Finding(fid) => match self.findings {
                Some(store) => store
                    .get(*fid)
                    .await?
                    .map(|f| Node::with_detail(id.clone(), f.draft.title.clone(), f.label())),
                None => None,
            },
            NodeId::InsertionPoint { request, taxonomy } => Some(Node::with_detail(
                id.clone(),
                taxonomy.clone(),
                format!("on {request}"),
            )),
            NodeId::Session(sid) => Some(Node::with_detail(id.clone(), sid.clone(), "session")),
        };
        Ok(node)
    }

    // -- neighbours ---------------------------------------------------------

    /// Derives the typed neighbours of a node, grouped by edge kind, bounded.
    pub async fn neighbors(&self, id: &NodeId) -> GraphResult<Neighbors> {
        let node = self
            .node(id)
            .await?
            .unwrap_or_else(|| Node::new(id.clone(), format!("{} (gone)", id.kind().title())));
        let groups = match id {
            NodeId::Request(hid) => self.request_neighbors(*hid).await?,
            NodeId::Host(host) => self.host_neighbors(host).await?,
            NodeId::Service { host, port } => self.service_neighbors(host, *port).await?,
            NodeId::Endpoint { origin, path } => self.endpoint_neighbors(origin, path).await?,
            NodeId::ParamName(name) => self.param_name_neighbors(name).await?,
            NodeId::ParamValue { name, value } => self.param_value_neighbors(name, value).await?,
            NodeId::Cookie(name) => self.cookie_neighbors(name).await?,
            NodeId::Jwt(token) => self.jwt_neighbors(token).await?,
            NodeId::Cred(key) => self.cred_neighbors(key),
            NodeId::Finding(fid) => self.finding_neighbors(*fid).await?,
            NodeId::InsertionPoint { request, .. } => self.point_neighbors(*request).await?,
            NodeId::Session(sid) => self.session_neighbors(sid).await?,
        };
        Ok(Neighbors { node, groups })
    }

    async fn request_neighbors(&self, id: HistoryId) -> GraphResult<Vec<EdgeGroup>> {
        let Some(record) = self.history.get(id).await? else {
            return Ok(Vec::new());
        };
        let s = &record.summary;
        let mut groups = Vec::new();

        // Lineage: resend of (parent_id).
        if let Some(parent) = s.parent_id {
            if let Some(ps) = self.summary(parent).await? {
                groups.push(EdgeGroup::exact(
                    EdgeKind::ResendOf,
                    vec![Edge::new(EdgeKind::ResendOf, request_node(&ps))],
                ));
            }
        }
        // Lineage: resent as (reverse parent_id).
        let (children, cc) = self
            .bounded_rows(
                HistoryQuery {
                    parent_id: Some(id),
                    ..Default::default()
                },
                self.caps.neighbor_sample,
            )
            .await?;
        if !children.is_empty() {
            groups.push(EdgeGroup {
                kind: EdgeKind::ResentAs,
                edges: children
                    .iter()
                    .map(|r| Edge::new(EdgeKind::ResentAs, request_node(r)))
                    .collect(),
                total: cc,
            });
        }
        // Producer siblings (origin_ref).
        if let Some(origin) = &s.origin_ref {
            let (sibs, sc) = self
                .bounded_rows(
                    HistoryQuery {
                        origin_ref: Some(origin.clone()),
                        ..Default::default()
                    },
                    self.caps.neighbor_sample + 1,
                )
                .await?;
            let edges: Vec<Edge> = sibs
                .iter()
                .filter(|r| r.id != id)
                .take(self.caps.neighbor_sample)
                .map(|r| Edge::new(EdgeKind::AlsoProduced, request_node(r)))
                .collect();
            if !edges.is_empty() {
                groups.push(EdgeGroup {
                    kind: EdgeKind::AlsoProduced,
                    edges,
                    total: decrement(sc),
                });
            }
        }
        // On host.
        groups.push(EdgeGroup::exact(
            EdgeKind::OnHost,
            vec![Edge::new(EdgeKind::OnHost, host_node(&s.host))],
        ));
        // Same session.
        if let Some(sid) = &s.session_id {
            let (rows, total) = self
                .bounded_rows(
                    HistoryQuery {
                        session_id: Some(sid.clone()),
                        ..Default::default()
                    },
                    self.caps.neighbor_sample + 1,
                )
                .await?;
            let edges: Vec<Edge> = rows
                .iter()
                .filter(|r| r.id != id)
                .take(self.caps.neighbor_sample)
                .map(|r| Edge::new(EdgeKind::SameSession, request_node(r)))
                .collect();
            if !edges.is_empty() {
                groups.push(EdgeGroup {
                    kind: EdgeKind::SameSession,
                    edges,
                    total: decrement(total),
                });
            }
        }
        // Params and cookies carried.
        let (params, cookies) = request_fields(&record.request, self.caps.param_cap);
        if !params.is_empty() {
            groups.push(EdgeGroup::exact(
                EdgeKind::CarriesParam,
                params
                    .iter()
                    .map(|name| {
                        Edge::new(
                            EdgeKind::CarriesParam,
                            Node::new(NodeId::ParamName(name.clone()), name.clone()),
                        )
                    })
                    .collect(),
            ));
        }
        if !cookies.is_empty() {
            groups.push(EdgeGroup::exact(
                EdgeKind::CarriesCookie,
                cookies
                    .iter()
                    .map(|name| {
                        Edge::new(
                            EdgeKind::CarriesCookie,
                            Node::with_detail(NodeId::Cookie(name.clone()), name.clone(), "cookie"),
                        )
                    })
                    .collect(),
            ));
        }
        // Findings whose origin is this request.
        let finds = self.findings_of_request(id, &s.host).await?;
        if !finds.is_empty() {
            groups.push(EdgeGroup::exact(EdgeKind::HasFinding, finds));
        }
        // Insertion points.
        let points = self.insertion_points(id, &record.request);
        if !points.is_empty() {
            groups.push(EdgeGroup::exact(EdgeKind::HasInsertionPoint, points));
        }
        Ok(groups)
    }

    async fn host_neighbors(&self, host: &str) -> GraphResult<Vec<EdgeGroup>> {
        let mut groups = Vec::new();
        // Services / open ports from assets.
        let services = self.host_services(host).await?;
        if !services.is_empty() {
            groups.push(EdgeGroup::exact(EdgeKind::HasService, services));
        }
        // Requests to this host.
        let (rows, total) = self
            .bounded_rows(
                HistoryQuery {
                    host: Some(host.to_owned()),
                    ..Default::default()
                },
                self.caps.neighbor_sample,
            )
            .await?;
        if !rows.is_empty() {
            groups.push(EdgeGroup {
                kind: EdgeKind::RequestTo,
                edges: rows
                    .iter()
                    .map(|r| Edge::new(EdgeKind::RequestTo, request_node(r)))
                    .collect(),
                total,
            });
        }
        // Findings on this host.
        let finds = self.findings_on_host(host).await?;
        if !finds.is_empty() {
            groups.push(EdgeGroup::exact(EdgeKind::HasFinding, finds));
        }
        // Credentials applying to this host.
        let creds: Vec<Edge> = self
            .creds
            .iter()
            .filter(|c| c.hosts.iter().any(|h| h.eq_ignore_ascii_case(host)))
            .map(|c| {
                Edge::new(
                    EdgeKind::HasCredential,
                    Node::with_detail(NodeId::Cred(c.key.clone()), c.label.clone(), "credential"),
                )
            })
            .collect();
        if !creds.is_empty() {
            groups.push(EdgeGroup::exact(EdgeKind::HasCredential, creds));
        }
        Ok(groups)
    }

    async fn service_neighbors(&self, host: &str, port: u16) -> GraphResult<Vec<EdgeGroup>> {
        let mut groups = vec![EdgeGroup::exact(
            EdgeKind::OnHost,
            vec![Edge::new(EdgeKind::OnHost, host_node(host))],
        )];
        let (rows, total) = self
            .bounded_rows(
                HistoryQuery {
                    host: Some(host.to_owned()),
                    port: Some(port),
                    ..Default::default()
                },
                self.caps.neighbor_sample,
            )
            .await?;
        if !rows.is_empty() {
            groups.push(EdgeGroup {
                kind: EdgeKind::RequestTo,
                edges: rows
                    .iter()
                    .map(|r| Edge::new(EdgeKind::RequestTo, request_node(r)))
                    .collect(),
                total,
            });
        }
        Ok(groups)
    }

    async fn endpoint_neighbors(&self, origin: &str, path: &str) -> GraphResult<Vec<EdgeGroup>> {
        let host = host_of_origin(origin);
        let mut groups = vec![EdgeGroup::exact(
            EdgeKind::OnHost,
            vec![Edge::new(EdgeKind::OnHost, host_node(&host))],
        )];
        let (rows, total) = self
            .bounded_rows(
                HistoryQuery {
                    host: Some(host),
                    path_prefix: Some(path.to_owned()),
                    ..Default::default()
                },
                self.caps.neighbor_sample,
            )
            .await?;
        if !rows.is_empty() {
            groups.push(EdgeGroup {
                kind: EdgeKind::RequestTo,
                edges: rows
                    .iter()
                    .map(|r| Edge::new(EdgeKind::RequestTo, request_node(r)))
                    .collect(),
                total,
            });
        }
        Ok(groups)
    }

    async fn param_name_neighbors(&self, name: &str) -> GraphResult<Vec<EdgeGroup>> {
        // Body-aware (QA-1215): a bare param node counts body occurrences too.
        let (rows, total) = self.appeared_in(name, None, true).await?;
        let mut groups = Vec::new();
        if !rows.is_empty() {
            groups.push(EdgeGroup {
                kind: EdgeKind::AppearedIn,
                edges: rows
                    .iter()
                    .map(|r| Edge::new(EdgeKind::AppearedIn, request_node(r)))
                    .collect(),
                total,
            });
        }
        Ok(groups)
    }

    async fn param_value_neighbors(&self, name: &str, value: &str) -> GraphResult<Vec<EdgeGroup>> {
        let mut groups = vec![EdgeGroup::exact(
            EdgeKind::OfParam,
            vec![Edge::new(
                EdgeKind::OfParam,
                Node::new(NodeId::ParamName(name.to_owned()), name.to_owned()),
            )],
        )];
        let (rows, total) = self.appeared_in(name, Some(value), true).await?;
        if !rows.is_empty() {
            groups.push(EdgeGroup {
                kind: EdgeKind::AppearedIn,
                edges: rows
                    .iter()
                    .map(|r| Edge::new(EdgeKind::AppearedIn, request_node(r)))
                    .collect(),
                total,
            });
        }
        Ok(groups)
    }

    async fn cookie_neighbors(&self, name: &str) -> GraphResult<Vec<EdgeGroup>> {
        // Cookies live in the Cookie header, not bodies: heads-only is enough.
        let (rows, total) = self.appeared_in(name, None, false).await?;
        let mut groups = Vec::new();
        if !rows.is_empty() {
            groups.push(EdgeGroup {
                kind: EdgeKind::AppearedIn,
                edges: rows
                    .iter()
                    .map(|r| Edge::new(EdgeKind::AppearedIn, request_node(r)))
                    .collect(),
                total,
            });
        }
        Ok(groups)
    }

    async fn jwt_neighbors(&self, token: &str) -> GraphResult<Vec<EdgeGroup>> {
        // Search by a bounded prefix of the token (the whole thing is long).
        let needle: String = token.chars().take(40).collect();
        let (rows, total) = self
            .bounded_rows(
                HistoryQuery {
                    text: Some(needle),
                    search_bodies: true,
                    ..Default::default()
                },
                self.caps.neighbor_sample,
            )
            .await?;
        let mut groups = Vec::new();
        if !rows.is_empty() {
            groups.push(EdgeGroup {
                kind: EdgeKind::AppearedIn,
                edges: rows
                    .iter()
                    .map(|r| Edge::new(EdgeKind::AppearedIn, request_node(r)))
                    .collect(),
                total,
            });
        }
        Ok(groups)
    }

    fn cred_neighbors(&self, key: &str) -> Vec<EdgeGroup> {
        let hosts: Vec<String> = self
            .creds
            .iter()
            .find(|c| c.key == key)
            .map(|c| c.hosts.clone())
            .unwrap_or_default();
        let edges: Vec<Edge> = hosts
            .iter()
            .map(|h| Edge::new(EdgeKind::AppliesToHost, host_node(h)))
            .collect();
        if edges.is_empty() {
            Vec::new()
        } else {
            vec![EdgeGroup::exact(EdgeKind::AppliesToHost, edges)]
        }
    }

    async fn finding_neighbors(
        &self,
        fid: crate::findings::FindingId,
    ) -> GraphResult<Vec<EdgeGroup>> {
        let Some(store) = self.findings else {
            return Ok(Vec::new());
        };
        let Some(finding) = store.get(fid).await? else {
            return Ok(Vec::new());
        };
        let mut groups = Vec::new();
        if let Some(req) = finding_request(store, &finding).await? {
            if let Some(s) = self.summary(req).await? {
                groups.push(EdgeGroup::exact(
                    EdgeKind::FindingOf,
                    vec![Edge::new(EdgeKind::FindingOf, request_node(&s))],
                ));
            }
        }
        if let Some(asset) = finding.draft.assets.first() {
            if !asset.host.is_empty() {
                groups.push(EdgeGroup::exact(
                    EdgeKind::OnHost,
                    vec![Edge::new(EdgeKind::OnHost, host_node(&asset.host))],
                ));
            }
        }
        Ok(groups)
    }

    async fn point_neighbors(&self, request: HistoryId) -> GraphResult<Vec<EdgeGroup>> {
        let Some(s) = self.summary(request).await? else {
            return Ok(Vec::new());
        };
        Ok(vec![EdgeGroup::exact(
            EdgeKind::OnRequest,
            vec![Edge::new(EdgeKind::OnRequest, request_node(&s))],
        )])
    }

    async fn session_neighbors(&self, sid: &str) -> GraphResult<Vec<EdgeGroup>> {
        let (rows, total) = self
            .bounded_rows(
                HistoryQuery {
                    session_id: Some(sid.to_owned()),
                    ..Default::default()
                },
                self.caps.neighbor_sample,
            )
            .await?;
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        Ok(vec![EdgeGroup {
            kind: EdgeKind::SameSession,
            edges: rows
                .iter()
                .map(|r| Edge::new(EdgeKind::SameSession, request_node(r)))
                .collect(),
            total,
        }])
    }

    /// Requests in which `name`(`=value`) appears. Query params and cookies
    /// live in the FTS-indexed heads; `search_bodies` adds a raw-body scan so a
    /// POST-body param pivots to other requests carrying it (QA-1215). The scan
    /// is the same shape as the value-qualified lookup and bounded the same way
    /// (`bounded_rows` probes only `neighbor_sample + 1` rows on the id-ordered
    /// scan, short-circuiting once the cap is reached).
    async fn appeared_in(
        &self,
        name: &str,
        value: Option<&str>,
        search_bodies: bool,
    ) -> GraphResult<(Vec<HistorySummary>, Count)> {
        let needle = match value {
            Some(v) => format!("{name}={v}"),
            None => format!("{name}="),
        };
        self.bounded_rows(
            HistoryQuery {
                text: Some(needle),
                search_bodies,
                ..Default::default()
            },
            self.caps.neighbor_sample,
        )
        .await
    }

    /// Open-port/service edges of a host, from the asset tables.
    pub(super) async fn host_services(&self, host: &str) -> GraphResult<Vec<Edge>> {
        let Some(assets) = self.assets else {
            return Ok(Vec::new());
        };
        let hosts = assets.hosts().await?;
        let mut edges = Vec::new();
        for h in hosts {
            let matches = h
                .addresses
                .iter()
                .any(|a| a.to_string().eq_ignore_ascii_case(host))
                || h.hostnames
                    .iter()
                    .any(|n| n.name.eq_ignore_ascii_case(host));
            if !matches {
                continue;
            }
            for svc in assets.services(Some(h.id)).await? {
                if svc.proto != Proto::Tcp && svc.proto != Proto::Udp {
                    continue;
                }
                let detail = svc
                    .name
                    .clone()
                    .unwrap_or_else(|| svc.proto.as_str().into());
                edges.push(Edge::new(
                    EdgeKind::HasService,
                    Node::with_detail(
                        NodeId::Service {
                            host: host.to_owned(),
                            port: svc.port,
                        },
                        format!("{} {}", svc.port, svc.proto.as_str()),
                        detail,
                    ),
                ));
                if edges.len() >= self.caps.neighbor_sample {
                    return Ok(edges);
                }
            }
        }
        Ok(edges)
    }

    /// Findings whose origin resolves to this request id.
    async fn findings_of_request(&self, id: HistoryId, host: &str) -> GraphResult<Vec<Edge>> {
        let Some(store) = self.findings else {
            return Ok(Vec::new());
        };
        // Narrow by host first (cheap, indexed), then confirm by origin: one
        // query reading the origins (QA-2262: not a whole finding loaded per
        // row, up to `findings_scan` of them, each queued on the store's
        // one connection).
        let origins = store
            .origins(FindingsQuery {
                host: Some(host.to_owned()),
                limit: self.caps.findings_scan,
                ..Default::default()
            })
            .await?;
        Ok(origins
            .into_iter()
            .filter(|o| o.history == Some(id))
            .map(|o| {
                Edge::new(
                    EdgeKind::HasFinding,
                    Node::with_detail(NodeId::Finding(o.id), o.title, format!("F-{}", o.seq)),
                )
            })
            .collect())
    }

    /// Findings tagged with this host.
    async fn findings_on_host(&self, host: &str) -> GraphResult<Vec<Edge>> {
        let Some(store) = self.findings else {
            return Ok(Vec::new());
        };
        let summaries = store
            .list(FindingsQuery {
                host: Some(host.to_owned()),
                limit: self.caps.neighbor_sample,
                ..Default::default()
            })
            .await?;
        Ok(summaries
            .iter()
            .map(|fs| {
                Edge::new(
                    EdgeKind::HasFinding,
                    Node::with_detail(
                        NodeId::Finding(fs.id),
                        fs.title.clone(),
                        format!("F-{}", fs.seq),
                    ),
                )
            })
            .collect())
    }

    /// Insertion-point nodes derived from a request's bytes (bounded).
    fn insertion_points(&self, request: HistoryId, msg: &HttpMessage) -> Vec<Edge> {
        let mut seen = BTreeSet::new();
        let mut edges = Vec::new();
        for p in discover(msg).points {
            let taxonomy = p.context.taxonomy();
            if !seen.insert(taxonomy.clone()) {
                continue;
            }
            edges.push(Edge::new(
                EdgeKind::HasInsertionPoint,
                Node::with_detail(
                    NodeId::InsertionPoint {
                        request,
                        taxonomy: taxonomy.clone(),
                    },
                    p.name.clone(),
                    taxonomy,
                ),
            ));
            if edges.len() >= self.caps.neighbor_sample {
                break;
            }
        }
        edges
    }
}

// -- label helpers ----------------------------------------------------------

/// A request node from a summary: `METHOD /url` + `status · host`.
pub(super) fn request_node(s: &HistorySummary) -> Node {
    let label = format!("{} {}", s.method, truncate(&s.url, 60));
    let status = s
        .status
        .map(|c| c.to_string())
        .unwrap_or_else(|| "—".into());
    Node::with_detail(
        NodeId::Request(s.id),
        label,
        format!("{status} · {}", s.host),
    )
}

pub(super) fn host_node(host: &str) -> Node {
    Node::with_detail(NodeId::Host(host.to_owned()), host.to_owned(), "host")
}

fn jwt_node(token: &str) -> Node {
    let detail = crate::transmuter::jwt_decode(token)
        .ok()
        .and_then(|p| p.alg)
        .map(|alg| format!("alg={alg}"))
        .unwrap_or_else(|| "JWT".into());
    Node::with_detail(NodeId::Jwt(token.to_owned()), truncate(token, 40), detail)
}

/// Extracts up to `cap` distinct param names and cookie names from a request.
pub(super) fn request_fields(msg: &HttpMessage, cap: usize) -> (Vec<String>, Vec<String>) {
    let parsed = msg.parsed();
    let mut params = Vec::new();
    let mut seen_p = BTreeSet::new();
    let mut push_param = |name_span| {
        let name = String::from_utf8_lossy(msg.span_bytes(name_span)).into_owned();
        if !name.is_empty() && seen_p.insert(name.clone()) && params.len() < cap {
            params.push(name);
        }
    };
    if let Some(line) = parsed.request_line() {
        for p in &line.query_params {
            push_param(p.name);
        }
    }
    // Declared form / multipart bodies (`body.form.*`, `body.multipart.*`).
    for p in &parsed.body_params {
        push_param(p.name);
    }
    drop(push_param);
    // JSON body params (`body.json.*`, QA-1215): JSON keys are not in
    // `parsed.body_params`; derive them from insertion discovery, which walks
    // the json-value tokens and names each by its key. Positional `json[n]`
    // names (keyless array/scalar leaves) are not params, so they are skipped.
    for pt in discover(msg).points {
        if matches!(pt.context, Context::BodyJsonValue(_))
            && !pt.name.starts_with("json[")
            && !pt.name.is_empty()
            && seen_p.insert(pt.name.clone())
            && params.len() < cap
        {
            params.push(pt.name);
        }
    }
    let mut cookies = Vec::new();
    let mut seen_c = BTreeSet::new();
    for c in &parsed.cookies {
        let name = String::from_utf8_lossy(msg.span_bytes(c.pair.name)).into_owned();
        if !name.is_empty() && seen_c.insert(name.clone()) && cookies.len() < cap {
            cookies.push(name);
        }
    }
    (params, cookies)
}

/// The history id a finding's origin points at: `#N` on a traffic-producing
/// origin kind, or `Proxy #N` on a history row (QA-2221,
/// [`crate::findings::Origin::history_row`]).
pub(super) fn origin_history_id(finding: &crate::findings::Finding) -> Option<HistoryId> {
    finding.draft.origin.as_ref()?.history_row()
}

/// The history row a finding stands on: the one its origin names, else
/// the first pinned exchange that was copied from a row (UA1,
/// FINDINGS-01: a finding made from a scan issue records the scan's
/// `origin_ref`, which names no row, while its evidence keeps the row).
pub(super) async fn finding_request(
    store: &FindingsStore,
    finding: &crate::findings::Finding,
) -> GraphResult<Option<HistoryId>> {
    if let Some(id) = origin_history_id(finding) {
        return Ok(Some(id));
    }
    // Only a scan issue's finding: a manual or imported one keeps naming
    // no row (an imported `source_history` can name an unrelated local row).
    let scan = finding
        .draft
        .origin
        .as_ref()
        .is_some_and(|o| o.kind == crate::findings::OriginKind::ScanIssue);
    if !scan {
        return Ok(None);
    }
    Ok(store
        .evidence(finding.id)
        .await?
        .into_iter()
        .find_map(|e| match e.kind {
            crate::findings::EvidenceKind::Exchange(x) => x.source_history,
            _ => None,
        }))
}

/// The host inside a `scheme://host[:port]` origin.
pub(super) fn host_of_origin(origin: &str) -> String {
    let after = origin.split_once("://").map(|(_, r)| r).unwrap_or(origin);
    let host = after.split(['/', '?', '#']).next().unwrap_or(after);
    // Strip a trailing :port (but keep an IPv6 literal's brackets).
    if host.starts_with('[') {
        host.to_owned()
    } else {
        host.rsplit_once(':')
            .map(|(h, _)| h.to_owned())
            .unwrap_or_else(|| host.to_owned())
    }
}

/// The port of a `scheme://host[:port]` origin (the scheme's default when
/// none is written); `None` for an unknown scheme without one.
pub(super) fn port_of_origin(origin: &str) -> Option<u16> {
    let (scheme, after) = origin.split_once("://").unwrap_or(("", origin));
    let authority = after.split(['/', '?', '#']).next().unwrap_or(after);
    let tail = match authority.rfind(']') {
        Some(i) => authority.get(i + 1..).unwrap_or_default(),
        None => authority,
    };
    match tail.rsplit_once(':') {
        Some((_, p)) => p.parse().ok(),
        None if scheme.eq_ignore_ascii_case("https") => Some(443),
        None if scheme.eq_ignore_ascii_case("http") => Some(80),
        None => None,
    }
}

/// A bounded count minus one (for "excluding self" sibling groups).
pub(super) fn decrement(c: Count) -> Count {
    match c {
        Count::Exact(n) => Count::Exact(n.saturating_sub(1)),
        Count::AtLeast(n) => Count::AtLeast(n.saturating_sub(1)),
    }
}

/// Truncates a display string to `max` chars, adding `…` when cut.
pub(super) fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_owned()
    } else {
        let cut: String = s.chars().take(max.saturating_sub(1)).collect();
        format!("{cut}…")
    }
}

impl Graph<'_> {
    /// The pivots ("every sensible next action") for a node, computed on
    /// demand. The first section of the context menu (menu-layout §7.2).
    pub async fn pivots(&self, id: &NodeId) -> GraphResult<Vec<Pivot>> {
        match id {
            NodeId::Request(hid) => self.request_pivots(*hid).await,
            // A host or a service is the world's: its pivot providers
            // answer it (`view::pivots`), never this store half.
            NodeId::Host(_) | NodeId::Service { .. } => Ok(Vec::new()),
            NodeId::Endpoint { origin, path } => self.endpoint_pivots(origin, path).await,
            NodeId::ParamName(name) => self.param_pivots(name, None).await,
            NodeId::ParamValue { name, value } => self.param_pivots(name, Some(value)).await,
            NodeId::Cookie(name) => self.cookie_pivots(name).await,
            NodeId::Jwt(token) => Ok(self.jwt_pivots(token)),
            NodeId::Cred(key) => Ok(self.cred_pivots(key)),
            NodeId::Finding(fid) => self.finding_pivots(*fid).await,
            NodeId::InsertionPoint { request, .. } => Ok(Self::point_pivots(*request)),
            NodeId::Session(sid) => Ok(self.session_pivots(sid)),
        }
    }

    async fn request_pivots(&self, id: HistoryId) -> GraphResult<Vec<Pivot>> {
        self.request_pivots_given(id, None).await
    }

    /// A request's pivots, the host's open ports taken from `ports` when
    /// given (EG5: the world's), else from the asset tables.
    pub(super) async fn request_pivots_given(
        &self,
        id: HistoryId,
        ports: Option<Vec<Edge>>,
    ) -> GraphResult<Vec<Pivot>> {
        let Some(record) = self.history.get(id).await? else {
            return Ok(Vec::new());
        };
        let s = &record.summary;
        let mut out = vec![
            Pivot::new(
                PivotGroup::Send,
                "→ Send to Recast",
                PivotAction::SendToRecast(id),
            ),
            Pivot::new(
                PivotGroup::Send,
                "→ Send to Ritual",
                PivotAction::SendToRitual(id),
            ),
            Pivot::new(
                PivotGroup::Send,
                "→ Send to Comparer",
                PivotAction::SendToComparer(id),
            ),
            // QA-1242: this currently opens the request in Recast (insertion
            // mode on an arbitrary row is a follow-up), so it is labelled for
            // what it does.
            Pivot::new(
                PivotGroup::Scan,
                "→ Open in Recast (for insertion points)",
                PivotAction::RevealInsertion(id),
            ),
        ];
        // Related: same host.
        let same_host = self
            .count_rows(HistoryQuery {
                host: Some(s.host.clone()),
                ..Default::default()
            })
            .await?;
        out.push(Pivot::counted(
            PivotGroup::Related,
            format!("→ requests to {}", s.host),
            PivotAction::FilterHistory(HistoryFilter {
                host: Some(s.host.clone()),
                ..Default::default()
            }),
            same_host,
        ));
        // Related: lineage parent.
        if let Some(parent) = s.parent_id {
            out.push(Pivot::new(
                PivotGroup::Related,
                // UA2: it opens a Recast tab (OpenRequest), so it says so.
                format!("→ Send the original ({parent}) to Recast"),
                PivotAction::OpenRequest(parent),
            ));
            out.push(Pivot::new(
                PivotGroup::Related,
                format!("→ the original ({parent}) in Traffic"),
                PivotAction::ShowInTraffic(parent),
            ));
        }
        // Related: same session.
        if let Some(sid) = &s.session_id {
            let n = self
                .count_rows(HistoryQuery {
                    session_id: Some(sid.clone()),
                    ..Default::default()
                })
                .await?;
            out.push(Pivot::counted(
                PivotGroup::Related,
                "→ other requests in this session",
                PivotAction::FilterHistory(HistoryFilter {
                    session_id: Some(sid.clone()),
                    ..Default::default()
                }),
                n,
            ));
        }
        // Evidence: findings whose origin is this request.
        for edge in self.findings_of_request(id, &s.host).await? {
            if let NodeId::Finding(fid) = edge.to.id {
                out.push(Pivot::new(
                    PivotGroup::Evidence,
                    format!("→ finding: {}", edge.to.label),
                    PivotAction::OpenFinding(fid),
                ));
            }
        }
        // Enrich: cross-references over the store.
        out.extend(self.request_enrich_pivots(&record, ports).await?);
        Ok(out)
    }

    async fn endpoint_pivots(&self, origin: &str, path: &str) -> GraphResult<Vec<Pivot>> {
        // QA-2222: the count runs the very filter the row opens (host, port
        // and path; `/` is the bare root, QA-2227).
        let host = host_of_origin(origin);
        let filter = HistoryFilter::requests_under(&[host], port_of_origin(origin), Some(path));
        let n = self.count_rows(filter.to_query()).await?;
        let shown = filter.path_prefix.clone().unwrap_or_default();
        Ok(vec![Pivot::counted(
            PivotGroup::Related,
            format!("→ requests under {shown}"),
            PivotAction::FilterHistory(filter),
            n,
        )])
    }

    async fn param_pivots(&self, name: &str, value: Option<&str>) -> GraphResult<Vec<Pivot>> {
        // Body-aware (QA-1215): the count and the Logger filter both scan
        // bodies, so a POST-body param finds its siblings.
        let (_, total) = self.appeared_in(name, value, true).await?;
        let needle = match value {
            Some(v) => format!("{name}={v}"),
            None => format!("{name}="),
        };
        Ok(vec![Pivot::counted(
            PivotGroup::Related,
            format!("→ requests carrying `{name}`"),
            PivotAction::FilterHistory(HistoryFilter {
                text: Some(needle),
                search_bodies: true,
                has_params: true,
                ..Default::default()
            }),
            total,
        )])
    }

    async fn cookie_pivots(&self, name: &str) -> GraphResult<Vec<Pivot>> {
        let (_, total) = self.appeared_in(name, None, false).await?;
        Ok(vec![Pivot::counted(
            PivotGroup::Related,
            format!("→ requests carrying cookie `{name}`"),
            PivotAction::FilterHistory(HistoryFilter {
                text: Some(format!("{name}=")),
                ..Default::default()
            }),
            total,
        )])
    }

    fn jwt_pivots(&self, token: &str) -> Vec<Pivot> {
        vec![Pivot::new(
            PivotGroup::Send,
            "→ decode in Transmuter",
            PivotAction::OpenInTransmuter(token.to_owned()),
        )]
    }

    fn cred_pivots(&self, key: &str) -> Vec<Pivot> {
        self.creds
            .iter()
            .find(|c| c.key == key)
            .into_iter()
            .flat_map(|c| c.hosts.clone())
            .map(|h| {
                Pivot::new(
                    PivotGroup::Orchestrate,
                    format!("→ host {h}"),
                    PivotAction::FocusNode(NodeId::Host(h)),
                )
            })
            .collect()
    }

    async fn finding_pivots(&self, fid: crate::findings::FindingId) -> GraphResult<Vec<Pivot>> {
        let mut out = vec![Pivot::new(
            PivotGroup::Evidence,
            "→ open the finding",
            PivotAction::OpenFinding(fid),
        )];
        if let Some(store) = self.findings {
            if let Some(f) = store.get(fid).await? {
                if let Some(req) = finding_request(store, &f).await? {
                    // UA2 (MENU-03): it opens a Recast tab (never sends), so
                    // it says so and sits with the Send rows.
                    out.push(Pivot::new(
                        PivotGroup::Send,
                        "→ Send its request to Recast",
                        PivotAction::SendToRecast(req),
                    ));
                    // UA2 (MENU-03): the exchange itself, selected in Traffic.
                    out.push(Pivot::new(
                        PivotGroup::Evidence,
                        "→ its request in Traffic",
                        PivotAction::ShowInTraffic(req),
                    ));
                }
            }
        }
        Ok(out)
    }

    fn point_pivots(request: HistoryId) -> Vec<Pivot> {
        vec![
            // QA-1242: opens the request in Recast for now (see above).
            Pivot::new(
                PivotGroup::Scan,
                "→ Open in Recast (for insertion points)",
                PivotAction::RevealInsertion(request),
            ),
            Pivot::new(
                PivotGroup::Related,
                "→ Send the request it is on to Recast",
                PivotAction::OpenRequest(request),
            ),
            // UA2 (MENU-03): every pivot with a request behind it reaches
            // that exchange in Traffic too.
            Pivot::new(
                PivotGroup::Related,
                "→ the request it is on, in Traffic",
                PivotAction::ShowInTraffic(request),
            ),
        ]
    }

    fn session_pivots(&self, sid: &str) -> Vec<Pivot> {
        vec![Pivot::new(
            PivotGroup::Related,
            "→ requests in this session",
            PivotAction::FilterHistory(HistoryFilter {
                session_id: Some(sid.to_owned()),
                ..Default::default()
            }),
        )]
    }

    /// Bounded Enrich pivots for a request: open ports on its host, and a
    /// JWT-decoding cookie.
    async fn request_enrich_pivots(
        &self,
        record: &HistoryRecord,
        ports: Option<Vec<Edge>>,
    ) -> GraphResult<Vec<Pivot>> {
        let mut out = Vec::new();
        let host = &record.summary.host;
        let ports = match ports {
            Some(ports) => ports,
            None => self.host_services(host).await?,
        };
        for edge in ports {
            out.push(Pivot::new(
                PivotGroup::Enrich,
                format!("this host also has {} open", edge.to.label),
                PivotAction::FocusNode(edge.to.id),
            ));
        }
        for (name, token) in jwt_cookies(&record.request) {
            let detail = crate::transmuter::jwt_decode(&token)
                .ok()
                .and_then(|p| p.alg)
                .map(|alg| format!("alg={alg}"))
                .unwrap_or_else(|| "JWT".into());
            out.push(Pivot::new(
                PivotGroup::Enrich,
                format!("cookie `{name}` decodes as a JWT ({detail})"),
                PivotAction::FocusNode(NodeId::Jwt(token)),
            ));
        }
        Ok(out)
    }

    /// A bounded count of a query (probe `count_cap+1` rows).
    async fn count_rows(&self, q: HistoryQuery) -> GraphResult<Count> {
        let (_, c) = self.bounded_rows(q, self.caps.count_cap).await?;
        Ok(c)
    }
}

/// Usefulness rank of an Orchestrate row by its service port (QA-1374): web
/// services first (the most common pivot — spider/fuzz/sslscan), then SMB-ish
/// auth services, then remote-access, then everything else. A smaller number
/// sorts earlier. Keeps the ranking a pure function of the port so it is cheap
/// and testable; ties keep discovery (service/registry) order.
pub(crate) fn orchestrate_rank(port: u16) -> u8 {
    match port {
        // Plain and TLS web — ffuf / sslscan land here.
        80 | 443 | 8000 | 8008 | 8080 | 8443 | 8888 => 0,
        // SMB / NetBIOS — nxc and friends.
        139 | 445 => 1,
        // Remote access.
        22 | 3389 | 5985 | 5986 => 2,
        _ => 3,
    }
}

/// The generic "open the Run menu in Target" orchestrate pivot (M9b nav),
/// used when no action catalogue is attached or no available tool applies.
pub(crate) fn generic_orchestrate(host: &str, port: Option<u16>) -> Pivot {
    let target = match port {
        Some(p) => format!("{host}:{p}"),
        None => host.to_owned(),
    };
    Pivot::new(
        PivotGroup::Orchestrate,
        format!("→ run a tool on {target}"),
        PivotAction::FocusService {
            host: host.to_owned(),
            port,
        },
    )
}

/// Cookie `(name, value)` pairs whose value decodes as a JWT.
pub(super) fn jwt_cookies(msg: &HttpMessage) -> Vec<(String, String)> {
    use crate::transmuter::looks_like_jwt;
    let parsed = msg.parsed();
    let mut out = Vec::new();
    for c in &parsed.cookies {
        let Some(vspan) = c.pair.value else { continue };
        let value = String::from_utf8_lossy(msg.span_bytes(vspan)).into_owned();
        if looks_like_jwt(value.as_bytes()) {
            let name = String::from_utf8_lossy(msg.span_bytes(c.pair.name)).into_owned();
            out.push((name, value));
        }
    }
    out
}
