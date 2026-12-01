//! Pivots through the providers (EG5, design 5.11).
//!
//! For a world entity the rows come from every [`PivotProvider`] whose
//! required components it has, through a [`PivotEnv`] the caller fills
//! off the lock: the asset row of a host or port (Orchestrate rows), the
//! request a finding stands on, and the bounded history counts the
//! providers asked for (two passes at most three times: ask, count, ask).
//! The first provider's rows keep their order; a later provider's rows go
//! to the end of their group.
//!
//! What the world does not hold is answered as before: store-derived nodes
//! by the old derivation (a request's open-port rows from the world), and
//! a host, service, credential or finding the world does not hold (yet)
//! by the same provider functions over what the ref itself says.
//!
//! [`PivotProvider`]: crate::graph::world::PivotProvider

use crate::assets::Proto;

use super::super::derive::{finding_request, GraphResult};
use super::super::edge::{Edge, EdgeKind};
use super::super::node::{Node, NodeId};
use super::super::pivot::Pivot;
use super::super::world::components::{
    credential::credential_pivots, finding::finding_pivots, host::host_pivots, host::scanned_ports,
    port::port_pivots, Credential, Finding, Host, Port,
};
use super::super::world::{EntityKey, HostKey, KeyKind, PivotCx, PivotEnv};
use super::entity_ref::EntityRef;
use super::{lookup, Target, WorldGraph};

/// Most ask/count rounds one pivot call runs.
const PASSES: usize = 3;

impl WorldGraph<'_> {
    /// The pivots of a ref: same groups, rows, labels, disabled reasons and
    /// order as the old derivation for the kinds it had, with the spec's
    /// additions at the end of their group.
    pub async fn pivots(&self, r: &EntityRef) -> GraphResult<Vec<Pivot>> {
        let target = self.read(|world| lookup(world, r));
        let node = r.to_node();
        match (&target, &node) {
            (Target::Store, Some(NodeId::Request(id))) => {
                let ports = self.request_ports(*id).await?;
                self.graph.request_pivots_given(*id, ports).await
            }
            (Target::Store | Target::Path { .. } | Target::Name(_), Some(n)) => {
                self.graph.pivots(n).await
            }
            (Target::One(..) | Target::Missing(_), _) => self.entity_pivots(r).await,
            _ => Ok(Vec::new()),
        }
    }

    /// The open ports of a request's host as the old enrich rows name them
    /// (from the world when it holds the host; `None`: ask the store).
    async fn request_ports(&self, id: crate::history::HistoryId) -> GraphResult<Option<Vec<Edge>>> {
        let Some(summary) = self.graph.history_ref().get(id).await?.map(|r| r.summary) else {
            return Ok(None);
        };
        let host = summary.host;
        Ok(self.read(|world| {
            let key = HostKey::parse(&host).ok()?;
            let entity = world.lookup(&EntityKey::Host(key))?;
            Some(
                scanned_ports(world, entity)
                    .into_iter()
                    .take(self.caps().neighbor_sample)
                    .map(|p| {
                        Edge::new(
                            EdgeKind::HasService,
                            Node::with_detail(
                                NodeId::Service {
                                    host: host.clone(),
                                    port: p.port,
                                },
                                p.label(),
                                p.detail(),
                            ),
                        )
                    })
                    .collect(),
            )
        }))
    }

    /// The environment for pivots on `r`: caps, scope, catalogue, the node
    /// as addressed, and the store rows the providers of its kind read.
    async fn env_for(&self, r: &EntityRef) -> GraphResult<PivotEnv> {
        let mut env = PivotEnv::new(self.caps());
        env.scope = self.graph.scope_ref().cloned();
        env.orchestration = self.graph.orchestration_ref().cloned();
        env.subject = r.to_node();
        match env.subject.clone() {
            Some(NodeId::Host(h)) | Some(NodeId::Service { host: h, .. })
                if env.orchestration.is_some() =>
            {
                env.asset = self.asset_rows(&h).await?;
            }
            Some(NodeId::Finding(fid)) => {
                if let Some(store) = self.graph.findings_ref() {
                    if let Some(f) = store.get(fid).await? {
                        env.finding_row = finding_request(store, &f).await?;
                    }
                }
            }
            _ => {}
        }
        Ok(env)
    }

    /// The first asset host whose address or any name is `host`, with its
    /// TCP/UDP services (what the old Orchestrate rows read).
    async fn asset_rows(&self, host: &str) -> GraphResult<Option<super::super::world::AssetRows>> {
        let Some(assets) = self.graph.assets_ref() else {
            return Ok(None);
        };
        for h in assets.hosts().await? {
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
            let services = assets
                .services(Some(h.id))
                .await?
                .into_iter()
                .filter(|s| s.proto == Proto::Tcp || s.proto == Proto::Udp)
                .collect();
            return Ok(Some((h, services)));
        }
        Ok(None)
    }

    /// Pivots of a host, port, endpoint, param, credential or finding.
    async fn entity_pivots(&self, r: &EntityRef) -> GraphResult<Vec<Pivot>> {
        let env = self.env_for(r).await?;
        let mut rows = Vec::new();
        for _ in 0..PASSES {
            rows = self.read(|world| {
                let cx = PivotCx::with_env(world, &env);
                // A key-only entity (named by a finding or a credential
                // before any scan or traffic) lacks its kind's component:
                // the kind's provider function answers over the ref.
                let held = match lookup(world, r) {
                    Target::One(id, kind) => {
                        let has = match kind {
                            KeyKind::Host => world.has::<Host>(id),
                            KeyKind::Port => world.has::<Port>(id),
                            KeyKind::Credential => world.has::<Credential>(id),
                            KeyKind::Finding => world.has::<Finding>(id),
                            _ => true,
                        };
                        has.then_some(id)
                    }
                    _ => None,
                };
                match held {
                    Some(id) => {
                        let (lists, _) = self.pivots.pivots_by_provider(cx, id);
                        merge_lists(lists)
                    }
                    None => self.fallback(&cx, r),
                }
            });
            let wanted = env.wanted();
            if wanted.is_empty() {
                break;
            }
            for (filter, cap) in wanted {
                let n = self.count(&filter, cap).await?;
                env.answer(filter, cap, n);
            }
        }
        Ok(rows)
    }

    /// The rows of a host, service, credential or finding the world does
    /// not hold, from what the ref says.
    fn fallback(&self, cx: &PivotCx<'_>, r: &EntityRef) -> Vec<Pivot> {
        match r.to_node() {
            Some(NodeId::Host(h)) => host_pivots(cx, &h, &[]),
            Some(NodeId::Service { host, port }) => port_pivots(cx, &host, port),
            Some(NodeId::Cred(key)) => {
                let hosts = self
                    .graph
                    .creds_ref()
                    .iter()
                    .find(|c| c.key == key)
                    .map(|c| c.hosts.clone())
                    .unwrap_or_default();
                credential_pivots(&hosts)
            }
            Some(NodeId::Finding(fid)) => finding_pivots(fid, cx.env.and_then(|e| e.finding_row)),
            _ => Vec::new(),
        }
    }
}

/// The first list as is; each later list's rows after the last row of
/// their group so far (at the end when the group is new).
pub(super) fn merge_lists(lists: Vec<Vec<Pivot>>) -> Vec<Pivot> {
    let mut lists = lists.into_iter();
    let mut out = lists.next().unwrap_or_default();
    for list in lists {
        for row in list {
            let at = out.iter().rposition(|p| p.group == row.group);
            match at {
                Some(i) => out.insert(i + 1, row),
                None => out.push(row),
            }
        }
    }
    out
}
