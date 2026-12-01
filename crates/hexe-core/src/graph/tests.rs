//! Tests for the store half of the graph: node derivation per kind, each
//! typed edge, the virtual nodes' pivots, and bounded (capped) queries over
//! a large synthetic store; plus, through the world read API over a world
//! that holds nothing yet, the host and service rows (Orchestrate, scope)
//! and reverse enrichment the store answers then.

use crate::assets::{AssetOptions, AssetStore};
use crate::findings::{
    Asset, FindingDraft, FindingsStore, Origin, OriginKind, StoreOptions as FindingsOptions,
};
use crate::history::{HistoryId, HistoryStore, NewEntry, StoreOptions, ToolSource};
use crate::http::HttpMessage;
use crate::net::{Scheme, Target};

use super::derive::Graph;
use super::view::{builtin_pivots, EntityAnnotationKind, EntityRef, WorldGraph};
use super::*;

// -- seeding helpers --------------------------------------------------------

async fn history() -> HistoryStore {
    HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap()
}

fn req(method: &str, host: &str, target: &str, cookie: Option<&str>) -> HttpMessage {
    let mut s = format!("{method} {target} HTTP/1.1\r\nHost: {host}\r\n");
    if let Some(c) = cookie {
        s.push_str(&format!("Cookie: {c}\r\n"));
    }
    s.push_str("\r\n");
    HttpMessage::request(s.into_bytes())
}

fn entry(host: &str, target: &str, cookie: Option<&str>) -> NewEntry {
    let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<p>ok";
    NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Https, host, 443),
        req("GET", host, target, cookie),
        Some(HttpMessage::response(resp.as_bytes().to_vec())),
    )
}

async fn insert_one(store: &HistoryStore, e: NewEntry) -> HistoryId {
    store.insert(vec![e]).await.unwrap()[0].id
}

// A tiny gnmap seeding host `shop.example` (at 192.0.2.10) with :445 and :443.
const GNMAP: &[u8] = b"# Nmap 7.94 scan initiated as: nmap -sV -oA s 192.0.2.10\n\
Host: 192.0.2.10 (shop.example)\tStatus: Up\n\
Host: 192.0.2.10 (shop.example)\tPorts: 445/open/tcp//microsoft-ds///, 443/open/tcp//ssl|http//nginx 1.24.0/\tIgnored State: closed (0)\n\
# Nmap done at -- 1 IP address (1 host up) scanned in 1.00 seconds\n";

async fn assets_with_port() -> AssetStore {
    let store = AssetStore::open_in_memory(AssetOptions::default())
        .await
        .unwrap();
    store.import_bytes("s.gnmap", GNMAP.to_vec()).await.unwrap();
    store
}

async fn findings() -> FindingsStore {
    FindingsStore::open_in_memory(FindingsOptions::default())
        .await
        .unwrap()
}

// -- node derivation --------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn derives_a_request_node_and_its_fields() {
    let store = history().await;
    let id = insert_one(
        &store,
        entry(
            "shop.example",
            "/api/login?user=alice&id=7",
            Some("sid=abc; tok=1"),
        ),
    )
    .await;
    let g = Graph::new(&store);

    let node = g.node(&NodeId::Request(id)).await.unwrap().unwrap();
    assert_eq!(node.kind(), NodeKind::Request);
    assert!(node.label.starts_with("GET /api/login"), "{}", node.label);

    let n = g.neighbors(&NodeId::Request(id)).await.unwrap();
    // Param names (both query params) and cookie names derive as nodes.
    let params = group(&n, EdgeKind::CarriesParam);
    let names: Vec<&str> = params.iter().map(|e| e.to.label.as_str()).collect();
    assert!(
        names.contains(&"user") && names.contains(&"id"),
        "{names:?}"
    );
    let cookies = group(&n, EdgeKind::CarriesCookie);
    let cnames: Vec<&str> = cookies.iter().map(|e| e.to.label.as_str()).collect();
    assert!(
        cnames.contains(&"sid") && cnames.contains(&"tok"),
        "{cnames:?}"
    );
    // On-host edge.
    assert_eq!(
        group(&n, EdgeKind::OnHost)[0].to.id,
        NodeId::Host("shop.example".into())
    );
    // Insertion points derive.
    assert!(!group(&n, EdgeKind::HasInsertionPoint).is_empty());
}

// -- lineage edge (parent_id) ----------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn derives_lineage_from_parent_id() {
    let store = history().await;
    let parent = insert_one(&store, entry("h.test", "/x", None)).await;
    let mut child = entry("h.test", "/x", None);
    child.parent_id = Some(parent);
    let child = insert_one(&store, child).await;
    let g = Graph::new(&store);

    // Child → ResendOf → parent.
    let cn = g.neighbors(&NodeId::Request(child)).await.unwrap();
    assert_eq!(
        group(&cn, EdgeKind::ResendOf)[0].to.id,
        NodeId::Request(parent)
    );
    // Parent → ResentAs → child.
    let pn = g.neighbors(&NodeId::Request(parent)).await.unwrap();
    assert_eq!(
        group(&pn, EdgeKind::ResentAs)[0].to.id,
        NodeId::Request(child)
    );
}

// -- produced-by edge (origin_ref) -----------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn derives_producer_siblings_from_origin_ref() {
    let store = history().await;
    let mut a = entry("h.test", "/a", None);
    a.origin_ref = Some("scan:1:check:sqli:step:0".into());
    let mut b = entry("h.test", "/b", None);
    b.origin_ref = Some("scan:1:check:sqli:step:0".into());
    let a = insert_one(&store, a).await;
    insert_one(&store, b).await;
    let g = Graph::new(&store);

    let n = g.neighbors(&NodeId::Request(a)).await.unwrap();
    let sibs = group(&n, EdgeKind::AlsoProduced);
    assert_eq!(sibs.len(), 1, "one sibling, self excluded");
}

// -- session edge (session_id) ---------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn derives_same_session() {
    let store = history().await;
    let mut a = entry("h.test", "/a", None);
    a.session_id = Some("flow-7".into());
    let mut b = entry("h.test", "/b", None);
    b.session_id = Some("flow-7".into());
    let a = insert_one(&store, a).await;
    insert_one(&store, b).await;
    let g = Graph::new(&store);

    let n = g.neighbors(&NodeId::Request(a)).await.unwrap();
    assert_eq!(group(&n, EdgeKind::SameSession).len(), 1);
    // Session node lists both members.
    let sn = g
        .neighbors(&NodeId::Session("flow-7".into()))
        .await
        .unwrap();
    assert_eq!(group(&sn, EdgeKind::SameSession).len(), 2);
}

// -- param → request appeared-in -------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn param_appears_in_requests() {
    let store = history().await;
    insert_one(&store, entry("h.test", "/a?id=1", None)).await;
    insert_one(&store, entry("h.test", "/b?id=2", None)).await;
    insert_one(&store, entry("h.test", "/c?other=3", None)).await;
    let g = Graph::new(&store);

    let n = g.neighbors(&NodeId::ParamName("id".into())).await.unwrap();
    let appeared = group(&n, EdgeKind::AppearedIn);
    assert_eq!(appeared.len(), 2, "two requests carry id=");
}

// -- host → port (assets) --------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn host_has_open_ports_from_assets() {
    let store = history().await;
    let assets = assets_with_port().await;
    let g = Graph::new(&store).with_assets(&assets);

    let n = g
        .neighbors(&NodeId::Host("shop.example".into()))
        .await
        .unwrap();
    let services = group(&n, EdgeKind::HasService);
    let ports: Vec<NodeId> = services.iter().map(|e| e.to.id.clone()).collect();
    assert!(ports.contains(&NodeId::Service {
        host: "shop.example".into(),
        port: 445
    }));
    assert!(ports.contains(&NodeId::Service {
        host: "shop.example".into(),
        port: 443
    }));
}

// -- finding → request -----------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn finding_links_to_its_request() {
    let store = history().await;
    let req_id = insert_one(&store, entry("shop.example", "/api/login", None)).await;
    let findings = findings().await;
    let mut draft = FindingDraft::titled("SQL injection in login");
    draft.origin = Some(Origin {
        kind: OriginKind::History,
        reference: format!("#{}", req_id.0),
    });
    draft.assets = vec![Asset::host("shop.example")];
    let finding = findings.create(draft, Vec::new()).await.unwrap();

    let g = Graph::new(&store).with_findings(&findings);

    // Finding node → FindingOf → request.
    let fn_ = g.neighbors(&NodeId::Finding(finding.id)).await.unwrap();
    assert_eq!(
        group(&fn_, EdgeKind::FindingOf)[0].to.id,
        NodeId::Request(req_id)
    );
    // Request node → HasFinding → finding.
    let rn = g.neighbors(&NodeId::Request(req_id)).await.unwrap();
    assert_eq!(
        group(&rn, EdgeKind::HasFinding)[0].to.id,
        NodeId::Finding(finding.id)
    );
}

/// UA1 (FINDINGS-01): a finding made from a scan issue records the scan's
/// `origin_ref` (no row), but its pinned evidence keeps the row: the
/// finding still links to and pivots to that request.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_scan_issue_finding_reaches_its_request_through_its_evidence() {
    let store = history().await;
    let req_id = insert_one(&store, entry("shop.example", "/search?q=probe", None)).await;
    let findings = findings().await;
    let mut draft = FindingDraft::titled("Reflected input");
    draft.origin = Some(Origin {
        kind: OriginKind::ScanIssue,
        reference: "scan:q-abc/check:reflection-context/step:probe".to_owned(),
    });
    assert_eq!(draft.origin.as_ref().and_then(Origin::history_row), None);
    let finding = findings.create(draft, Vec::new()).await.unwrap();
    findings
        .add_evidence_from_history(finding.id, &store, req_id, Vec::new(), None)
        .await
        .unwrap();

    let g = Graph::new(&store).with_findings(&findings);
    let pivots = g.pivots(&NodeId::Finding(finding.id)).await.unwrap();
    assert!(
        pivots.iter().any(|p| p.group == PivotGroup::Send
            && p.label == "→ Send its request to Recast"
            && matches!(p.action, PivotAction::SendToRecast(r) if r == req_id)),
        "{pivots:?}"
    );
    // UA2 (MENU-03): and a row that shows that exchange in Traffic.
    assert!(
        pivots.iter().any(|p| p.group == PivotGroup::Evidence
            && p.label == "→ its request in Traffic"
            && matches!(p.action, PivotAction::ShowInTraffic(r) if r == req_id)),
        "{pivots:?}"
    );
    let n = g.neighbors(&NodeId::Finding(finding.id)).await.unwrap();
    assert_eq!(
        group(&n, EdgeKind::FindingOf)[0].to.id,
        NodeId::Request(req_id)
    );

    // No exchange evidence and no row in the origin: no request row.
    let mut bare = FindingDraft::titled("Bare");
    bare.origin = Some(Origin {
        kind: OriginKind::ScanIssue,
        reference: "scan:q-abc".to_owned(),
    });
    let bare = findings.create(bare, Vec::new()).await.unwrap();
    let pivots = g.pivots(&NodeId::Finding(bare.id)).await.unwrap();
    assert!(
        !pivots
            .iter()
            .any(|p| matches!(p.action, PivotAction::SendToRecast(_))),
        "{pivots:?}"
    );

    // A manual (or imported) finding with pinned evidence but no row in
    // its origin keeps naming no request: the fallback is scan-only.
    for origin in [
        None,
        // A Recast tab names no row.
        Some(Origin {
            kind: OriginKind::Recast,
            reference: "Recast #1".to_owned(),
        }),
    ] {
        let mut manual = FindingDraft::titled("Manual");
        manual.origin = origin;
        let manual = findings.create(manual, Vec::new()).await.unwrap();
        findings
            .add_evidence_from_history(manual.id, &store, req_id, Vec::new(), None)
            .await
            .unwrap();
        let pivots = g.pivots(&NodeId::Finding(manual.id)).await.unwrap();
        assert!(
            !pivots
                .iter()
                .any(|p| matches!(p.action, PivotAction::SendToRecast(_))),
            "{pivots:?}"
        );
        let n = g.neighbors(&NodeId::Finding(manual.id)).await.unwrap();
        assert!(group(&n, EdgeKind::FindingOf).is_empty());
    }
}

// -- pivots ----------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn request_pivots_cover_send_scan_related() {
    let store = history().await;
    let id = insert_one(&store, entry("shop.example", "/api/login?id=1", None)).await;
    let g = Graph::new(&store);
    let pivots = g.pivots(&NodeId::Request(id)).await.unwrap();

    assert!(pivots
        .iter()
        .any(|p| matches!(p.action, PivotAction::SendToRecast(_))));
    assert!(pivots
        .iter()
        .any(|p| matches!(p.action, PivotAction::SendToRitual(_))));
    assert!(pivots
        .iter()
        .any(|p| matches!(p.action, PivotAction::RevealInsertion(_))));
    // A "requests to host" related pivot with a count.
    assert!(pivots.iter().any(|p| p.group == PivotGroup::Related
        && matches!(&p.action, PivotAction::FilterHistory(f) if f.host.as_deref() == Some("shop.example"))));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn param_pivot_filters_history() {
    let store = history().await;
    insert_one(&store, entry("h.test", "/a?id=1", None)).await;
    let g = Graph::new(&store);
    let pivots = g.pivots(&NodeId::ParamName("id".into())).await.unwrap();
    let p = &pivots[0];
    match &p.action {
        PivotAction::FilterHistory(f) => {
            assert_eq!(f.text.as_deref(), Some("id="));
            assert!(f.has_params);
        }
        other => panic!("{other:?}"),
    }
}

/// QA-2222: "requests under /missing (N)" opens exactly the N rows it
/// counts: host, port and path, never the whole host; `/` is the root's
/// own rows (QA-2227).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn requests_under_a_path_opens_what_it_counts() {
    let store = history().await;
    for t in [
        "/missing",
        "/missing/a",
        "/missing?x=1",
        "/missingx",
        "/",
        "/?q=1",
        "/b",
    ] {
        insert_one(&store, entry("h.test", t, None)).await;
    }
    // Same host, another port: not under this endpoint.
    let other = NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Https, "h.test", 8443),
        req("GET", "h.test", "/missing", None),
        None,
    );
    insert_one(&store, other).await;
    let g = Graph::new(&store);
    for (path, want, text) in [
        ("/missing", 3, "host:h.test port:443 path:/missing"),
        ("/", 2, "host:h.test port:443 path:/"),
        ("", 2, "host:h.test port:443 path:/"),
    ] {
        let node = NodeId::Endpoint {
            origin: "https://h.test".into(),
            path: path.into(),
        };
        let pivots = g.pivots(&node).await.unwrap();
        let p = &pivots[0];
        let PivotAction::FilterHistory(f) = &p.action else {
            panic!("{p:?}");
        };
        let rows = store.query(f.to_query()).await.unwrap();
        assert_eq!(rows.len(), want, "{path}");
        assert_eq!(p.count, Some(Count::Exact(want)), "{path}");
        assert_eq!(f.logger_text(), text);
        assert!(!p.label.ends_with("under "), "{}", p.label);
    }
}

/// QA-2221: a finding made from a Proxy row (`Proxy #N`) links to it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_proxy_finding_links_to_its_request() {
    let store = history().await;
    let id = insert_one(&store, entry("h.test", "/x", None)).await;
    let f = findings().await;
    let mut d = FindingDraft::titled("IDOR");
    d.assets.push(Asset::host("h.test"));
    d.origin = Some(Origin {
        kind: OriginKind::History,
        reference: format!("Proxy {id}"),
    });
    let made = f.create(d, vec![]).await.unwrap();
    let g = Graph::new(&store).with_findings(&f);
    let n = g.neighbors(&NodeId::Finding(made.id)).await.unwrap();
    assert_eq!(group(&n, EdgeKind::FindingOf)[0].to.id, NodeId::Request(id));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn host_pivot_orchestrate_hidden_out_of_scope() {
    use crate::scope::{Scope, ScopeRule, SharedScope};
    let store = history().await;
    // Scope that only includes example.org — shop.example is out.
    let scope = Scope::new().include(ScopeRule::host("example.org").unwrap());
    let shared = SharedScope::new(scope);
    let world = SharedWorld::new();
    let g = WorldGraph::new(&store, &world, builtin_pivots()).with_scope(shared);

    let pivots = g
        .pivots(&EntityRef::from_node(NodeId::Host("shop.example".into())))
        .await
        .unwrap();
    assert!(
        !pivots.iter().any(|p| p.group == PivotGroup::Orchestrate),
        "orchestrate pivots are hidden for an out-of-scope host"
    );
}

// -- orchestration from a node (M9c) ---------------------------------------

/// `nxc` present, `ffuf` missing, `sslscan` present — a realistic probe
/// result the engine would pass in.
fn availability() -> std::collections::BTreeMap<String, crate::actions::Availability> {
    use crate::actions::Availability;
    let mut t = std::collections::BTreeMap::new();
    for id in ["nxc", "sslscan"] {
        t.insert(
            id.to_owned(),
            Availability::Present {
                path: std::path::PathBuf::from(format!("/usr/bin/{id}")),
                version: Some(format!("{id} 1.0")),
            },
        );
    }
    t.insert(
        "ffuf".to_owned(),
        Availability::Missing {
            hint: "go install ffuf".to_owned(),
        },
    );
    t
}

fn orchestration() -> Orchestration {
    let registry = std::sync::Arc::new(crate::actions::ActionRegistry::builtin().unwrap());
    Orchestration::new(registry, availability())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn service_node_offers_the_matching_available_tool() {
    let store = history().await;
    let assets = assets_with_port().await;
    let world = SharedWorld::new();
    let g = WorldGraph::new(&store, &world, builtin_pivots())
        .with_assets(&assets)
        .with_orchestration(orchestration());

    // The 445/microsoft-ds service maps to nxc (installed): offered.
    let pivots = g
        .pivots(&EntityRef::from_node(NodeId::Service {
            host: "192.0.2.10".into(),
            port: 445,
        }))
        .await
        .unwrap();
    let orch: Vec<_> = pivots
        .iter()
        .filter(|p| p.group == PivotGroup::Orchestrate)
        .collect();
    assert!(
        orch.iter().any(|p| matches!(
            &p.action,
            PivotAction::Orchestrate(t) if t.action_id == "smb.nxc.info" && t.tool == "nxc"
        )),
        "a 445 service should offer the nxc action: {orch:?}"
    );
    // The carried asset rows name the right service (no re-resolve needed).
    let nxc = orch
        .iter()
        .find_map(|p| match &p.action {
            PivotAction::Orchestrate(t) if t.action_id == "smb.nxc.info" => Some(t),
            _ => None,
        })
        .unwrap();
    assert_eq!(nxc.service.port, 445);
    assert!(nxc
        .host
        .addresses
        .iter()
        .any(|a| a.to_string() == "192.0.2.10"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unavailable_tool_is_not_offered() {
    let store = history().await;
    let assets = assets_with_port().await;
    let world = SharedWorld::new();
    let g = WorldGraph::new(&store, &world, builtin_pivots())
        .with_assets(&assets)
        .with_orchestration(orchestration());

    // The 443 ssl/http service matches ffuf (missing) and sslscan (present).
    let pivots = g
        .pivots(&EntityRef::from_node(NodeId::Service {
            host: "192.0.2.10".into(),
            port: 443,
        }))
        .await
        .unwrap();
    let orch: Vec<_> = pivots
        .iter()
        .filter(|p| p.group == PivotGroup::Orchestrate)
        .collect();
    assert!(
        !orch.iter().any(|p| matches!(
            &p.action,
            PivotAction::Orchestrate(t) if t.tool == "ffuf"
        )),
        "ffuf is missing and must not be offered: {orch:?}"
    );
    assert!(
        orch.iter().any(|p| matches!(
            &p.action,
            PivotAction::Orchestrate(t) if t.tool == "sslscan"
        )),
        "sslscan is installed and should be offered: {orch:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_catalogue_the_service_pivot_is_the_generic_nav() {
    let store = history().await;
    let assets = assets_with_port().await;
    let world = SharedWorld::new();
    let g = WorldGraph::new(&store, &world, builtin_pivots()).with_assets(&assets);
    let pivots = g
        .pivots(&EntityRef::from_node(NodeId::Service {
            host: "192.0.2.10".into(),
            port: 445,
        }))
        .await
        .unwrap();
    assert!(
        pivots.iter().any(|p| p.group == PivotGroup::Orchestrate
            && matches!(
                &p.action,
                PivotAction::FocusService {
                    port: Some(445),
                    ..
                }
            )),
        "the generic nav pivot stays when no catalogue is attached: {pivots:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn host_orchestrate_ranks_web_tools_before_smb() {
    // QA-1374: a host node's Orchestrate rows are ranked by usefulness, so the
    // web tool (sslscan on :443) comes before the SMB tool (nxc on :445),
    // whatever order the services were scanned in.
    let store = history().await;
    let assets = assets_with_port().await;
    let world = SharedWorld::new();
    let g = WorldGraph::new(&store, &world, builtin_pivots())
        .with_assets(&assets)
        .with_orchestration(orchestration());
    let pivots = g
        .pivots(&EntityRef::from_node(NodeId::Host("192.0.2.10".into())))
        .await
        .unwrap();
    let tools: Vec<&str> = pivots
        .iter()
        .filter(|p| p.group == PivotGroup::Orchestrate)
        .filter_map(|p| match &p.action {
            PivotAction::Orchestrate(t) => Some(t.tool.as_str()),
            _ => None,
        })
        .collect();
    let web = tools.iter().position(|t| *t == "sslscan");
    let smb = tools.iter().position(|t| *t == "nxc");
    assert!(web.is_some() && smb.is_some(), "both offered: {tools:?}");
    assert!(web < smb, "web before smb: {tools:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_finished_scan_result_reflects_as_graph_neighbours() {
    // Requirement 3: "run nmap from this host → its new open ports show as
    // neighbours." The graph is a pure view, so a fresh scan import shows on
    // the next derivation with no graph write of our own.
    let store = history().await;
    let assets = AssetStore::open_in_memory(AssetOptions::default())
        .await
        .unwrap();
    // A host is known but has no scanned services yet.
    assets
        .import_bytes(
            "up.gnmap",
            b"Host: 192.0.2.10 (shop.example)\tStatus: Up\n".to_vec(),
        )
        .await
        .unwrap();
    let before = Graph::new(&store)
        .with_assets(&assets)
        .neighbors(&NodeId::Host("192.0.2.10".into()))
        .await
        .unwrap();
    assert!(
        !before.groups.iter().any(|g| g.kind == EdgeKind::HasService),
        "no services before the scan: {before:?}"
    );

    // The (fake) nmap result ingests into the asset store.
    assets
        .import_bytes("s.gnmap", GNMAP.to_vec())
        .await
        .unwrap();

    let after = Graph::new(&store)
        .with_assets(&assets)
        .neighbors(&NodeId::Host("192.0.2.10".into()))
        .await
        .unwrap();
    let services = after
        .groups
        .iter()
        .find(|g| g.kind == EdgeKind::HasService)
        .expect("services appear as neighbours after the scan");
    let ports: Vec<u16> = services
        .edges
        .iter()
        .filter_map(|e| match &e.to.id {
            NodeId::Service { port, .. } => Some(*port),
            _ => None,
        })
        .collect();
    assert!(ports.contains(&445) && ports.contains(&443), "{ports:?}");
}

// -- reverse enrichment ----------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reverse_enrichment_annotates_from_cross_refs() {
    let store = history().await;
    let assets = assets_with_port().await;
    // Two requests sharing param `id`, plus a JWT cookie on the focused one.
    let jwt = "eyJhbGciOiJub25lIn0.eyJzdWIiOiIxIn0.";
    insert_one(&store, entry("shop.example", "/a?id=1", None)).await;
    let focus = insert_one(
        &store,
        entry("shop.example", "/b?id=2", Some(&format!("sess={jwt}"))),
    )
    .await;
    // A world that holds nothing yet: every line comes from the store.
    let world = SharedWorld::new();
    let g = WorldGraph::new(&store, &world, builtin_pivots()).with_assets(&assets);

    let e = g.enrich(focus).await.unwrap();
    let has = |kind: AnnotationKind, text: &str| {
        e.lines
            .iter()
            .any(|a| a.kind == EntityAnnotationKind::Old(kind) && a.text.contains(text))
    };
    assert!(has(AnnotationKind::OpenPort, "445"), "{e:?}");
    assert!(has(AnnotationKind::JwtCookie, "alg=none"), "{e:?}");
    assert!(has(AnnotationKind::ParamCrossRef, "`id`"), "{e:?}");
}

// -- bounded over a large store --------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pivots_stay_bounded_on_a_large_store() {
    let store = history().await;
    // 400 rows all carrying param `id` on the same host.
    let entries: Vec<NewEntry> = (0..400)
        .map(|i| entry("big.test", &format!("/p{i}?id={i}"), None))
        .collect();
    for chunk in entries.chunks(200) {
        store.insert(chunk.to_vec()).await.unwrap();
    }
    // Tiny caps so the probe is obviously capped well under 400.
    let caps = Caps {
        neighbor_sample: 10,
        count_cap: 25,
        param_cap: 8,
        findings_scan: 10,
    };
    let g = Graph::new(&store).with_caps(caps);

    // Neighbours: at most the sample, and the total is reported capped.
    let n = g.neighbors(&NodeId::ParamName("id".into())).await.unwrap();
    let appeared = group(&n, EdgeKind::AppearedIn);
    assert!(appeared.len() <= 10, "sample bounded to the cap");
    let total = n
        .groups
        .iter()
        .find(|gr| gr.kind == EdgeKind::AppearedIn)
        .map(|gr| gr.total)
        .unwrap();
    assert!(
        total.is_capped(),
        "the total is a bounded `+` estimate, not a full scan"
    );

    // Pivot count is likewise capped (never a 400-row count).
    let pivots = g.pivots(&NodeId::ParamName("id".into())).await.unwrap();
    let c = pivots[0].count.unwrap();
    assert!(c.is_capped() && c.value() <= 10, "{c:?}");

    // A host's requests row is bounded too.
    let world = SharedWorld::new();
    let w = WorldGraph::new(&store, &world, builtin_pivots()).with_caps(caps);
    let host_pivots = w
        .pivots(&EntityRef::from_node(NodeId::Host("big.test".into())))
        .await
        .unwrap();
    let hc = host_pivots[0].count.unwrap();
    assert!(hc.is_capped());
}

// -- POST-body param nodes + body-aware appeared-in (QA-1215) ---------------

/// Builds a POST request with a body and matching Content-Type/Length.
fn post(host: &str, target: &str, ctype: &str, body: &str) -> HttpMessage {
    let s = format!(
        "POST {target} HTTP/1.1\r\nHost: {host}\r\nContent-Type: {ctype}\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    HttpMessage::request(s.into_bytes())
}

fn post_entry(host: &str, target: &str, ctype: &str, body: &str) -> NewEntry {
    let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<p>ok";
    NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Https, host, 443),
        post(host, target, ctype, body),
        Some(HttpMessage::response(resp.as_bytes().to_vec())),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn post_body_params_are_nodes_form_and_json() {
    let store = history().await;
    let form = insert_one(
        &store,
        post_entry(
            "h.test",
            "/login",
            "application/x-www-form-urlencoded",
            "user=alice&id=3",
        ),
    )
    .await;
    let json = insert_one(
        &store,
        post_entry(
            "h.test",
            "/api",
            "application/json",
            r#"{"token":"x","id":9}"#,
        ),
    )
    .await;
    let g = Graph::new(&store);

    // A url-encoded body param is a CarriesParam node (QA-1215).
    let fn_ = g.neighbors(&NodeId::Request(form)).await.unwrap();
    let fg = group(&fn_, EdgeKind::CarriesParam);
    let names: Vec<&str> = fg.iter().map(|e| e.to.label.as_str()).collect();
    assert!(
        names.contains(&"user") && names.contains(&"id"),
        "{names:?}"
    );

    // A JSON body key is a CarriesParam node too.
    let jn = g.neighbors(&NodeId::Request(json)).await.unwrap();
    let jg = group(&jn, EdgeKind::CarriesParam);
    let jnames: Vec<&str> = jg.iter().map(|e| e.to.label.as_str()).collect();
    assert!(
        jnames.contains(&"token") && jnames.contains(&"id"),
        "{jnames:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bare_param_appeared_in_searches_bodies() {
    let store = history().await;
    // Two POSTs carry `id` only in the body; one unrelated request does not.
    insert_one(
        &store,
        post_entry("h.test", "/a", "application/x-www-form-urlencoded", "id=1"),
    )
    .await;
    insert_one(
        &store,
        post_entry("h.test", "/b", "application/x-www-form-urlencoded", "id=2"),
    )
    .await;
    insert_one(&store, entry("h.test", "/c?other=3", None)).await;
    let g = Graph::new(&store);

    // The bare param node pivots to the body-carrying requests (QA-1215).
    let n = g.neighbors(&NodeId::ParamName("id".into())).await.unwrap();
    let appeared = group(&n, EdgeKind::AppearedIn);
    assert_eq!(appeared.len(), 2, "both POST bodies carry id=");

    // Its pivot's Logger filter scans bodies, so the Logger shows them too.
    let pivots = g.pivots(&NodeId::ParamName("id".into())).await.unwrap();
    let PivotAction::FilterHistory(f) = &pivots[0].action else {
        panic!("expected a FilterHistory pivot");
    };
    assert!(
        f.search_bodies,
        "body-carrying param filter must scan bodies"
    );
}

// -- editor selection → node (QA-1244) -------------------------------------

#[test]
fn selection_resolves_to_param_cookie_and_value_nodes() {
    let msg = req("GET", "shop.example", "/s?user=alice&id=7", Some("sid=abc"));
    let bytes = msg.as_bytes();
    let find = |needle: &str| {
        let at = bytes
            .windows(needle.len())
            .position(|w| w == needle.as_bytes())
            .unwrap();
        crate::http::Span::new(at, at + needle.len())
    };

    // A query-param value → ParamValue keyed by its name.
    assert_eq!(
        node_for_selection(&msg, find("alice")),
        Some(NodeId::ParamValue {
            name: "user".into(),
            value: "alice".into()
        })
    );
    // A query-param name → bare ParamName.
    assert_eq!(
        node_for_selection(&msg, find("user")),
        Some(NodeId::ParamName("user".into()))
    );
    // A cookie value → Cookie node.
    assert_eq!(
        node_for_selection(&msg, find("abc")),
        Some(NodeId::Cookie("sid".into()))
    );
    // An empty selection, or a non-pivotable token (the method), is no node.
    assert_eq!(node_for_selection(&msg, crate::http::Span::empty(0)), None);
    assert_eq!(node_for_selection(&msg, find("GET")), None);
}

#[test]
fn selection_resolves_body_form_and_json_values() {
    let form = post(
        "h.test",
        "/login",
        "application/x-www-form-urlencoded",
        "user=alice&id=3",
    );
    let fb = form.as_bytes();
    let at = fb.windows(5).position(|w| w == b"alice").unwrap();
    assert_eq!(
        node_for_selection(&form, crate::http::Span::new(at, at + 5)),
        Some(NodeId::ParamValue {
            name: "user".into(),
            value: "alice".into()
        })
    );

    let json = post("h.test", "/api", "application/json", r#"{"token":"xyz"}"#);
    let jb = json.as_bytes();
    let at = jb.windows(3).position(|w| w == b"xyz").unwrap();
    assert_eq!(
        node_for_selection(&json, crate::http::Span::new(at, at + 3)),
        Some(NodeId::ParamValue {
            name: "token".into(),
            value: "xyz".into()
        })
    );
}

// -- helpers ---------------------------------------------------------------

/// The edges of a given kind in a neighbour set (empty if absent).
fn group(n: &Neighbors, kind: EdgeKind) -> Vec<Edge> {
    n.groups
        .iter()
        .find(|g| g.kind == kind)
        .map(|g| g.edges.clone())
        .unwrap_or_default()
}

/// QA-2262: a request's findings are read in one origins query, the
/// `#N` and `Proxy #N` spellings both, among many findings on its host.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn request_findings_come_from_one_origins_query() {
    let store = history().await;
    let mut ids = Vec::new();
    for i in 0..40 {
        ids.push(insert_one(&store, entry("shop.example", &format!("/p{i}"), None)).await);
    }
    let findings = findings().await;
    let mut want = Vec::new();
    for (i, id) in ids.iter().enumerate() {
        let mut draft = FindingDraft::titled(format!("finding {i}"));
        draft.origin = Some(Origin {
            kind: OriginKind::History,
            reference: if i % 2 == 0 {
                format!("#{}", id.0)
            } else {
                format!("Proxy #{}", id.0)
            },
        });
        draft.assets = vec![Asset::host("shop.example")];
        let f = findings.create(draft, Vec::new()).await.unwrap();
        if i == 7 || i == 30 {
            want.push((*id, f.id));
        }
    }
    let g = Graph::new(&store).with_findings(&findings);
    for (req, fid) in want {
        let p = g.pivots(&NodeId::Request(req)).await.unwrap();
        let found: Vec<_> = p
            .iter()
            .filter_map(|p| match p.action {
                PivotAction::OpenFinding(f) => Some(f),
                _ => None,
            })
            .collect();
        assert_eq!(found, vec![fid], "{p:?}");
    }
    let rows = findings
        .origins(crate::findings::FindingsQuery {
            host: Some("shop.example".into()),
            limit: 100,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(rows.len(), 40);
    assert!(rows.iter().all(|r| r.history.is_some()));
}

/// A method that is not all upper case reaches the Logger as the exact term
/// `method:=…` (the world keeps a method as sent, EG5), and an upper-case one
/// keeps today's `method:…` text, which the Logger reads the same way.
#[test]
fn logger_text_keeps_a_methods_case() {
    let f = |m: &str| HistoryFilter {
        host: Some("h.test".into()),
        method: Some(m.into()),
        ..HistoryFilter::default()
    };
    assert_eq!(f("GET").logger_text(), "host:h.test method:GET");
    assert_eq!(f("get").logger_text(), "host:h.test method:=get");
    assert_eq!(f("PoSt").logger_text(), "host:h.test method:=PoSt");
    assert_eq!(f("OTHER").logger_text(), "host:h.test method:OTHER");
}
