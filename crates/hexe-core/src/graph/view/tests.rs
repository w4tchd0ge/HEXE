//! Tests of the world read API: ref text (golden), the pivot differential
//! against the old derivation, and the spec P1–P5 data.

use crate::assets::{AssetOptions, AssetStore};
use crate::findings::{
    Asset, FindingDraft, FindingsQuery, FindingsStore, Origin, OriginKind, StoreOptions as FOpts,
};
use std::sync::Mutex;

use crate::graph::derive::Graph;
use crate::graph::feed::{self, Exchange};
use crate::graph::world::components::Tags;
use crate::graph::world::systems::{Ingest, Scheduler};
use crate::graph::world::{Commands, DurableKey, EntityKey, HostKey};
use crate::graph::{
    CredRef, EdgeKind, NodeId, Orchestration, Pivot, PivotAction, PivotGroup, SharedWorld,
};
use crate::history::{HistoryId, HistoryStore, NewEntry, StoreOptions, ToolSource};
use crate::http::{HttpMessage, Span};
use crate::net::{Scheme, Target as NetTarget};
use crate::scope::{Scope, ScopeRule, SharedScope};

use super::*;

const NMAP: &str = r#"<?xml version="1.0"?>
<nmaprun scanner="nmap" args="nmap -sV 192.0.2.0/24" start="1700000000" version="7.94">
<host starttime="1700000000" endtime="1700000100"><status state="up"/>
<address addr="192.0.2.10" addrtype="ipv4"/>
<address addr="2001:db8::10" addrtype="ipv6"/>
<hostnames><hostname name="shop.example" type="user"/><hostname name="ptr_10.isp.example" type="PTR"/></hostnames>
<ports>
<port protocol="tcp" portid="443"><state state="open"/><service name="https" product="nginx" version="1.24.0" tunnel="ssl"/></port>
<port protocol="tcp" portid="445"><state state="open"/><service name="microsoft-ds"/></port>
<port protocol="tcp" portid="22"><state state="open"/><service name="ssh"/></port>
<port protocol="udp" portid="53"><state state="open"/></port>
</ports></host>
<host starttime="1700000000" endtime="1700000100"><status state="up"/>
<address addr="192.0.2.11" addrtype="ipv4"/>
<hostnames><hostname name="lb.example" type="user"/></hostnames>
<ports><port protocol="tcp" portid="80"><state state="open"/><service name="http"/></port></ports></host>
</nmaprun>"#;

/// Requests every fixture has: two methods on `/login`, `q` on two
/// endpoints, a cookie, a repeat.
const TRAFFIC: &[(&str, &str)] = &[
    ("GET", "/login?next=/a"),
    ("POST", "/login"),
    ("GET", "/search?q=a"),
    ("GET", "/search?q=b"),
    ("GET", "/export?q=c"),
];

struct Rig {
    history: HistoryStore,
    assets: AssetStore,
    findings: FindingsStore,
    creds: Vec<CredRef>,
    world: SharedWorld,
    scheduler: Mutex<Scheduler>,
    scope: SharedScope,
    rows: Vec<HistoryId>,
}

fn request(method: &str, target: &str) -> String {
    let body = if method == "POST" {
        "user=a&pass=b"
    } else {
        ""
    };
    format!(
        "{method} {target} HTTP/1.1\r\nHost: shop.example\r\nCookie: sid=abc\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

impl Rig {
    async fn new() -> Self {
        let history = HistoryStore::open_in_memory(StoreOptions::default())
            .await
            .unwrap();
        let assets = AssetStore::open_in_memory(AssetOptions::default())
            .await
            .unwrap();
        assets
            .import_bytes("scan.xml", NMAP.as_bytes().to_vec())
            .await
            .unwrap();
        let findings = FindingsStore::open_in_memory(FOpts::default())
            .await
            .unwrap();
        let mut rows = Vec::new();
        for (method, target) in TRAFFIC {
            let ids = history
                .insert(vec![NewEntry::new(
                    ToolSource::Proxy,
                    NetTarget::new(Scheme::Https, "shop.example", 443),
                    HttpMessage::request(request(method, target).into_bytes()),
                    Some(HttpMessage::response(
                        b"HTTP/1.1 200 OK\r\nServer: nginx/1.24.0\r\n\r\n".to_vec(),
                    )),
                )])
                .await
                .unwrap();
            rows.extend(ids.into_iter().map(|s| s.id));
        }
        for (title, host) in [("XSS", "shop.example"), ("Weak TLS", "192.0.2.11")] {
            let mut draft = FindingDraft::titled(title);
            draft.assets = vec![Asset::host(host)];
            findings.create(draft, Vec::new()).await.unwrap();
        }
        // A scan issue's finding that names its request through evidence.
        let mut draft = FindingDraft::titled("Reflected input");
        draft.origin = Some(Origin {
            kind: OriginKind::ScanIssue,
            reference: "scan:q-1/check:x".to_owned(),
        });
        let f = findings.create(draft, Vec::new()).await.unwrap();
        findings
            .add_evidence_from_history(f.id, &history, rows[2], Vec::new(), None)
            .await
            .unwrap();
        let creds = vec![
            CredRef {
                key: "c1".into(),
                label: "alice@CORP".into(),
                hosts: vec!["shop.example".into(), "192.0.2.11".into()],
                detail: "password · alice".into(),
            },
            CredRef {
                key: "c2".into(),
                label: "root".into(),
                hosts: vec!["*.corp".into()],
                detail: "key".into(),
            },
        ];
        let scope = SharedScope::new(
            Scope::new()
                .include(ScopeRule::host("shop.example").unwrap())
                .include(ScopeRule::host("192.0.2.10").unwrap()),
        );
        let mut scheduler = Scheduler::builtin();
        scheduler.provide(scope.clone());
        Self {
            history,
            assets,
            findings,
            creds,
            world: SharedWorld::new(),
            scheduler: Mutex::new(scheduler),
            scope,
            rows,
        }
    }

    /// Applies `commands` and runs the systems (scope marking, Tech, …), as
    /// the world task does.
    fn apply(&self, commands: Commands) {
        let mut scheduler = self.scheduler.lock().unwrap();
        self.world.with_world(|w| scheduler.apply(w, commands));
    }

    /// What the world task does: assets, findings, credentials, traffic.
    async fn sync(&self) {
        let generation = self.assets.generation();
        let hosts = self.assets.hosts().await.unwrap();
        let services = self.assets.services(None).await.unwrap();
        let plan = self
            .world
            .read(|w, _| feed::assets(w, &hosts, &services, &[]));
        self.apply(plan.commands);
        self.world.cover(|w, c| {
            c.assets = feed::assets_mirrored(w, &hosts, &services).then_some(generation);
        });
        let generation = self.findings.generation();
        let listed = self.findings.list(FindingsQuery::default()).await.unwrap();
        for summary in &listed {
            let finding = self.findings.get(summary.id).await.unwrap().unwrap();
            let place = self.findings.place(summary.id).await.unwrap();
            let commands = self
                .world
                .read(|w, _| feed::finding(w, &finding, place.as_ref(), &[]));
            self.apply(commands);
        }
        self.world.cover(|w, c| {
            c.findings = feed::findings_mirrored(w, &listed).then_some(generation);
        });
        let commands = self.world.read(|w, _| feed::credentials(w, &self.creds));
        self.apply(commands);
        for (i, (method, target)) in TRAFFIC.iter().enumerate() {
            self.apply(feed::exchange(Exchange {
                host: "shop.example".into(),
                port: 443,
                source: "proxy".into(),
                at_ms: 1_700_000_000_000 + i64::try_from(i).unwrap(),
                request: request(method, target).into_bytes(),
            }));
        }
        self.world.cover(|_, c| c.history.complete = true);
    }

    /// The store half the view wraps (the virtual nodes' answers).
    fn graph(&self) -> Graph<'_> {
        Graph::new(&self.history)
            .with_assets(&self.assets)
            .with_findings(&self.findings)
            .with_creds(self.creds.clone())
            .with_scope(self.scope.clone())
            .with_orchestration(orchestration())
    }

    fn view(&self) -> WorldGraph<'_> {
        WorldGraph::new(&self.history, &self.world, builtin_pivots())
            .with_assets(&self.assets)
            .with_findings(&self.findings)
            .with_creds(self.creds.clone())
            .with_scope(self.scope.clone())
            .with_orchestration(orchestration())
    }

    async fn finding_ids(&self) -> Vec<crate::findings::FindingId> {
        self.findings
            .list(FindingsQuery::default())
            .await
            .unwrap()
            .into_iter()
            .map(|f| f.id)
            .collect()
    }
}

fn orchestration() -> Orchestration {
    use crate::actions::Availability;
    let mut t = std::collections::BTreeMap::new();
    for id in ["nxc", "sslscan", "ffuf", "nmap"] {
        t.insert(
            id.to_owned(),
            Availability::Present {
                path: std::path::PathBuf::from(format!("/usr/bin/{id}")),
                version: Some("1.0".to_owned()),
            },
        );
    }
    let registry = std::sync::Arc::new(crate::actions::ActionRegistry::builtin().unwrap());
    Orchestration::new(registry, t)
}

/// The spec's additions, which the old derivation never had.
/// One pivot as a line of the frozen table (`pivots_golden.txt`): what
/// the popup shows and what the row does, with finding ids numbered by
/// their order in the store and an Orchestrate target by its ids.
fn golden_line(p: &Pivot, fids: &[crate::findings::FindingId]) -> String {
    let action = match &p.action {
        PivotAction::Orchestrate(t) => format!(
            "Orchestrate({} · {} · {:?} · {:?})",
            t.action_id, t.tool, t.host.id, t.service.id
        ),
        other => format!("{other:?}"),
    };
    let mut s = format!(
        "{:?} | {} | {:?} | {:?} | {:?} | {action}",
        p.group, p.label, p.count, p.disabled, p.note
    );
    for (i, f) in fids.iter().enumerate() {
        s = s.replace(&format!("{f:?}"), &format!("F{i}"));
    }
    s
}

/// The frozen table of `nodes`' pivots as `pivots` answers them (the
/// spec's additions set aside): a `# node` line, then one line a row.
async fn golden_text<F, Fut>(rig: &Rig, nodes: &[NodeId], pivots: F) -> String
where
    F: Fn(NodeId) -> Fut,
    Fut: std::future::Future<Output = Vec<Pivot>>,
{
    let fids = rig.finding_ids().await;
    let mut out = String::new();
    for node in nodes {
        let mut head = format!("{node:?}");
        for (i, f) in fids.iter().enumerate() {
            head = head.replace(&format!("{f:?}"), &format!("F{i}"));
        }
        out.push_str(&format!("# {head}\n"));
        for p in pivots(node.clone()).await.iter().filter(|p| !added(p)) {
            out.push_str(&golden_line(p, &fids));
            out.push('\n');
        }
    }
    out
}

fn added(p: &Pivot) -> bool {
    p.label == "→ same name elsewhere"
        || p.label == "→ same param on this endpoint"
        || p.label.starts_with("→ requests mentioning ")
}

// ---- refs ----------------------------------------------------------------

#[test]
fn every_old_ref_text_parses_and_prints_back() {
    for s in [
        "host:shop.example",
        "host:192.0.2.10",
        "host:2001:db8::10",
        "host:web_01.corp.test",
        "request:42",
        "service:shop.example:443",
        "service:2001:db8::10:22",
        "param:id",
        "value:id=1",
        "cookie:session",
        "jwt:eyJx.eyJ.sig",
        "cred:c1",
        "finding:7f9c0a8e-63b6-4d8b-9e41-0a4b0c9d3e21",
        "session:flow-1",
        "endpoint:https://shop.example/login",
        "endpoint:http://shop.example:8080/a b",
        "point:42:param.value",
    ] {
        let r = EntityRef::parse(s).unwrap_or_else(|e| panic!("{s}: {e}"));
        assert_eq!(r.to_string(), s, "{s}");
    }
    // As `parse_node_ref`: a host is lower-cased.
    assert_eq!(
        EntityRef::parse("host:Shop.Example").unwrap().to_string(),
        "host:shop.example"
    );
    for bad in [
        "bogus",
        "mystery:thing",
        "request:x",
        "service:nope",
        "finding:1",
    ] {
        assert!(EntityRef::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn new_ref_shapes_are_golden_and_cannot_clash() {
    let ep = EntityRef::parse("endpoint:GET https://shop.example/login").unwrap();
    let EntityRef::Entity(key) = &ep else {
        panic!("{ep:?}")
    };
    assert_eq!(
        key.to_string(),
        "endpoint:name:shop.example/tcp/443/GET /login"
    );
    assert_eq!(ep.to_string(), "endpoint:GET https://shop.example/login");
    assert_eq!(
        EntityRef::parse("endpoint:POST http://192.0.2.10:8080/x")
            .unwrap()
            .to_string(),
        "endpoint:POST http://192.0.2.10:8080/x"
    );
    // The old endpoint ref is the path.
    assert!(matches!(
        EntityRef::parse("endpoint:https://shop.example/login").unwrap(),
        EntityRef::Node(NodeId::Endpoint { .. })
    ));
    let param = "entity:param:name:shop.example/tcp/443/GET /search?query:q";
    let p = EntityRef::parse(param).unwrap();
    assert_eq!(p.to_string(), param);
    assert_eq!(p.to_node(), Some(NodeId::ParamName("q".into())));
    let udp = EntityRef::Entity("port:ip:192.0.2.10/udp/53".parse().unwrap());
    assert_eq!(udp.to_string(), "entity:port:ip:192.0.2.10/udp/53");
    assert_eq!(EntityRef::parse(&udp.to_string()).unwrap(), udp);
    // Hosts, services, creds and findings print exactly as the old refs.
    let host = EntityRef::Entity(DurableKey::host(HostKey::parse("shop.example").unwrap()));
    assert_eq!(host.to_string(), "host:shop.example");
}

#[test]
fn node_to_ref_is_total_and_lossless() {
    let fid: crate::findings::FindingId = "7f9c0a8e-63b6-4d8b-9e41-0a4b0c9d3e21".parse().unwrap();
    for n in [
        NodeId::Host("shop.example".into()),
        NodeId::Host("SHOP.example".into()),
        NodeId::Host("[::1]".into()),
        NodeId::Host("bad host!".into()),
        NodeId::Host(String::new()),
        NodeId::Service {
            host: "192.0.2.10".into(),
            port: 443,
        },
        NodeId::Service {
            host: "x".into(),
            port: 0,
        },
        NodeId::Cred("c1".into()),
        NodeId::Cred("bad\ncred".into()),
        NodeId::Finding(fid),
        NodeId::Endpoint {
            origin: "https://shop.example".into(),
            path: "/a".into(),
        },
        NodeId::ParamName("id".into()),
        NodeId::Request(HistoryId(3)),
        NodeId::Jwt("t".into()),
        NodeId::Session("s".into()),
    ] {
        let r = EntityRef::from_node(n.clone());
        assert_eq!(r.to_node(), Some(n.clone()), "{n:?}");
    }
    assert!(matches!(
        EntityRef::from_node(NodeId::Host("shop.example".into())),
        EntityRef::Entity(_)
    ));
    assert!(matches!(
        EntityRef::from_node(NodeId::Host("SHOP.example".into())),
        EntityRef::Node(_)
    ));
}

// ---- the pivot differential --------------------------------------------------

/// For every host, service, finding and credential of the fixture the
/// pivots equal the old derivation's (frozen in `pivots_golden.txt`) once
/// the spec's additions are set aside; endpoints and params differ only by
/// the approved identity change.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn new_pivots_equal_the_old_derivation() {
    let rig = Rig::new().await;
    rig.sync().await;
    let old = rig.graph();
    let new = rig.view();
    let mut nodes: Vec<NodeId> = [
        "shop.example",
        "SHOP.EXAMPLE",
        "192.0.2.10",
        "2001:db8::10",
        "ptr_10.isp.example",
        "192.0.2.11",
        "nowhere.test",
        " shop.example ",
        "",
    ]
    .iter()
    .map(|h| NodeId::Host((*h).to_owned()))
    .collect();
    for (host, port) in [
        ("shop.example", 443),
        ("shop.example", 445),
        ("192.0.2.10", 22),
        ("192.0.2.10", 53),
        ("192.0.2.11", 80),
        ("nowhere.test", 80),
    ] {
        nodes.push(NodeId::Service {
            host: host.into(),
            port,
        });
    }
    for f in rig.finding_ids().await {
        nodes.push(NodeId::Finding(f));
    }
    nodes.extend(["c1", "c2", "gone"].map(|c| NodeId::Cred(c.into())));
    // The frozen table was taken from the old derivation's answers for
    // these very nodes (EG5, before it was deleted); the providers must
    // keep giving exactly those rows.
    let got = golden_text(&rig, &nodes, |n| {
        let new = &new;
        async move { new.pivots(&EntityRef::from_node(n)).await.unwrap() }
    })
    .await;
    let want = include_str!("pivots_golden.txt");
    for (i, (g, w)) in got.lines().zip(want.lines()).enumerate() {
        assert_eq!(g, w, "line {}", i + 1);
    }
    assert_eq!(got.lines().count(), want.lines().count());
    // The fixture exercises what matters: counted rows, open ports,
    // concrete and generic Orchestrate rows, a finding's request rows.
    let shop = new
        .pivots(&EntityRef::from_node(NodeId::Host("shop.example".into())))
        .await
        .unwrap();
    assert!(shop[0].count.is_some_and(|c| c.value() == TRAFFIC.len()));
    assert!(shop.iter().any(|p| p.group == PivotGroup::Enrich));
    assert!(shop
        .iter()
        .any(|p| matches!(p.action, PivotAction::Orchestrate(_))));
    let lb = new
        .pivots(&EntityRef::from_node(NodeId::Host("192.0.2.11".into())))
        .await
        .unwrap();
    assert!(
        lb.iter()
            .all(|p| !matches!(p.action, PivotAction::Orchestrate(_))),
        "out of scope: no Orchestrate row"
    );

    // Paths: the old node is answered exactly as before.
    let path = NodeId::Endpoint {
        origin: "https://shop.example".into(),
        path: "/login".into(),
    };
    assert_eq!(
        new.pivots(&EntityRef::from_node(path.clone()))
            .await
            .unwrap(),
        old.pivots(&path).await.unwrap()
    );
    // A method endpoint: the path's row, narrowed to its method (P2).
    let want = old.pivots(&path).await.unwrap();
    for method in ["GET", "POST"] {
        let r = EntityRef::parse(&format!("endpoint:{method} https://shop.example/login")).unwrap();
        let got = new.pivots(&r).await.unwrap();
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].label, want[0].label);
        let (PivotAction::FilterHistory(g), PivotAction::FilterHistory(w)) =
            (&got[0].action, &want[0].action)
        else {
            panic!("{got:?}")
        };
        assert_eq!(g.method.as_deref(), Some(method));
        assert_eq!((g.port, &g.path_prefix), (w.port, &w.path_prefix));
        assert_eq!(g.host, w.host);
        assert_eq!(got[0].count.map(|c| c.value()), Some(1), "{method}");
    }
    // A param entity: the old whole-project row first (same label, action
    // and count), then the two P3 rows last in Related.
    let q = EntityRef::parse("entity:param:name:shop.example/tcp/443/GET /search?query:q").unwrap();
    let got = new.pivots(&q).await.unwrap();
    let want = old.pivots(&NodeId::ParamName("q".into())).await.unwrap();
    assert_eq!(got[0], want[0]);
    let labels: Vec<&str> = got.iter().map(|p| p.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "→ requests carrying `q`",
            "→ same param on this endpoint",
            "→ same name elsewhere"
        ]
    );
    assert_eq!(got[1].count.map(|c| c.value()), Some(2));
    assert_eq!(got[2].count.map(|c| c.value()), Some(1), "q on /export");
}

/// The P4 Tech rows join the Related group of a service, after its rows.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tech_rows_go_to_the_end_of_their_group() {
    let rig = Rig::new().await;
    rig.sync().await;
    let new = rig.view();
    let rows = new
        .pivots(&EntityRef::from_node(NodeId::Service {
            host: "shop.example".into(),
            port: 443,
        }))
        .await
        .unwrap();
    let mention = rows
        .iter()
        .position(|p| p.label == "→ requests mentioning nginx")
        .expect("a scan's product is tech");
    let last_related = rows
        .iter()
        .rposition(|p| p.group == PivotGroup::Related)
        .unwrap();
    assert_eq!(mention, last_related);
    assert!(rows[mention].note.is_some());
    assert_eq!(rows[mention].count.map(|c| c.value()), Some(TRAFFIC.len()));
}

// ---- resolve, neighbours, roots, facets ------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_host_whichever_name_or_address_is_asked() {
    let rig = Rig::new().await;
    rig.sync().await;
    let new = rig.view();
    let mut resolved = Vec::new();
    for h in [
        "shop.example",
        "192.0.2.10",
        "ptr_10.isp.example",
        "SHOP.EXAMPLE",
    ] {
        let v = new
            .resolve(&EntityRef::from_node(NodeId::Host(h.into())))
            .await
            .unwrap();
        assert_eq!(v.kind, ViewKind::Host);
        assert_eq!(v.tracked, Tracked::Entity, "{h}");
        assert!(v.components.iter().any(|c| c == "host"));
        // The requests observed in it: all names and addresses.
        assert_eq!(v.observed.as_ref().unwrap().1.value(), TRAFFIC.len(), "{h}");
        resolved.push(v.resolved.unwrap_or(v.entity));
    }
    // Every spelling resolves to the same entity key.
    let keys: Vec<String> = resolved
        .iter()
        .map(|r| {
            let id = rig.world.read(|w, _| lookup(w, r)).clone();
            format!("{id:?}")
        })
        .collect();
    assert!(keys.windows(2).all(|w| w[0] == w[1]), "{keys:?}");
    let gone = new
        .resolve(&EntityRef::from_node(NodeId::Host("bad host!".into())))
        .await
        .unwrap();
    assert!(matches!(gone.tracked, Tracked::NotTracked(_)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn host_groups_keep_the_old_order_then_the_new() {
    let rig = Rig::new().await;
    rig.sync().await;
    let n = rig
        .view()
        .neighbors(&EntityRef::from_node(NodeId::Host("shop.example".into())))
        .await
        .unwrap();
    let kinds: Vec<GroupKind> = n.groups.iter().map(|g| g.kind).collect();
    assert_eq!(
        kinds,
        [
            GroupKind::Edge(EdgeKind::HasService),
            GroupKind::Edge(EdgeKind::RequestTo),
            GroupKind::Edge(EdgeKind::HasFinding),
            GroupKind::Edge(EdgeKind::HasCredential),
            GroupKind::Endpoints,
        ]
    );
    let endpoints: Vec<&str> = n.groups[4].nodes.iter().map(|e| e.label.as_str()).collect();
    assert_eq!(
        endpoints,
        ["GET /export", "GET /login", "POST /login", "GET /search"]
    );
    // A param: appeared in its endpoint, the same name elsewhere.
    let q = EntityRef::parse("entity:param:name:shop.example/tcp/443/GET /search?query:q").unwrap();
    let n = rig.view().neighbors(&q).await.unwrap();
    assert_eq!(n.groups[0].kind, GroupKind::Edge(EdgeKind::AppearedIn));
    assert_eq!(
        n.groups[0].nodes[0].detail.as_deref(),
        Some("query · 2 requests")
    );
    assert_eq!(n.groups[1].kind, GroupKind::SameName);
    assert_eq!(n.groups[1].nodes[0].label, "GET /export");
    let roots = rig.view().roots().await.unwrap();
    let labels: Vec<&str> = roots.iter().map(|n| n.label.as_str()).collect();
    assert_eq!(
        labels,
        ["lb.example", "shop.example"],
        "scanned hosts by label"
    );
    let facets = rig.view().facets().await.unwrap();
    assert_eq!(facets.endpoints.value(), 4, "method + path");
}

// ---- cards -------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_host_card_names_who_joined_it_and_its_sources() {
    let rig = Rig::new().await;
    rig.sync().await;
    // A tag typed `Prod` is stored `prod`; a note.
    rig.apply({
        let mut c = Commands::new();
        let id = rig
            .world
            .read(|w, _| w.lookup(&EntityKey::Host(HostKey::parse("shop.example").unwrap())))
            .unwrap();
        c.set(id, Tags::from_typed(["Prod", "login-flow"]));
        c.set(
            id,
            crate::graph::world::components::Note::new("ask Sam first"),
        );
        c
    });
    let card = rig
        .view()
        .card(&EntityRef::from_node(NodeId::Host("shop.example".into())))
        .await
        .unwrap();
    let facts: Vec<&EntityFact> = card.facts().collect();
    let names = facts
        .iter()
        .find_map(|f| match f {
            EntityFact::Names(n) => Some(n),
            _ => None,
        })
        .unwrap();
    let ptr = names
        .iter()
        .find(|n| n.name == "ptr_10.isp.example")
        .unwrap();
    assert!(ptr.claimed && ptr.source == "ptr" && !ptr.seen_in_traffic);
    let shop = names.iter().find(|n| n.name == "shop.example").unwrap();
    assert!(shop.seen_in_traffic && !shop.claimed);
    assert!(facts.iter().any(|f| matches!(
        f,
        EntityFact::Joined { name, kinds, .. } if name == "shop.example" && kinds == &["scan", "traffic"]
    )), "{facts:?}");
    assert!(
        facts.iter().any(|f| matches!(
            f,
            EntityFact::Sources(s) if s == &["nmap", "proxy"]
        )),
        "{facts:?}"
    );
    assert!(facts.iter().any(|f| matches!(
        f,
        EntityFact::Scope { state: ScopeState::In, rule: Some(r), rules_enabled: true } if r == "shop.example"
    )), "{facts:?}");
    assert!(facts.iter().any(|f| matches!(
        f,
        EntityFact::Tags(t) if t == &[("login-flow".to_owned(), true), ("prod".to_owned(), true)]
    )), "{facts:?}");
    assert!(facts.iter().any(|f| matches!(
        f,
        EntityFact::Note { text, bytes: 13 } if text == "ask Sam first"
    )));
    assert!(facts
        .iter()
        .any(|f| matches!(f, EntityFact::Tech(t) if t.iter().any(|i| i.name == "nginx"))));
    // The old card's sections follow (services from the asset rows).
    assert!(card
        .section(EntitySectionKind::Base(crate::graph::SectionKind::Services))
        .is_some());
    // The digest carries the tags, never the note.
    let digest = rig
        .view()
        .digest(&EntityRef::from_node(NodeId::Host("shop.example".into())))
        .await
        .unwrap();
    assert_eq!(digest.tags, ["login-flow", "prod"]);
    assert_eq!(digest.node.node, "host:shop.example");
    let text = serde_json::to_string(&digest).unwrap();
    assert!(!text.contains("ask Sam"), "{text}");
    assert_eq!(digest.scope.as_deref(), Some("rule shop.example"));
    assert!(digest.sources.iter().any(|s| s == "proxy"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_path_with_two_methods_lists_them_and_a_single_one_is_its_endpoint() {
    let rig = Rig::new().await;
    rig.sync().await;
    let path = |p: &str| {
        EntityRef::from_node(NodeId::Endpoint {
            origin: "https://shop.example".into(),
            path: p.into(),
        })
    };
    let card = rig.view().card(&path("/login")).await.unwrap();
    assert_eq!(card.kind, ViewKind::Path);
    assert_eq!(card.sections[0].kind, EntitySectionKind::Methods);
    let methods: Vec<&str> = card.sections[0]
        .rows
        .iter()
        .filter_map(|r| match r {
            EntityRow::Method(m) => Some(m.method.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(methods, ["GET", "POST"]);
    let one = rig.view().card(&path("/export")).await.unwrap();
    assert_eq!(one.kind, ViewKind::Endpoint);
    assert_eq!(one.title, "GET /export");
    // The endpoint card's params carry `+N elsewhere`.
    let search = rig
        .view()
        .card(&EntityRef::parse("endpoint:GET https://shop.example/search").unwrap())
        .await
        .unwrap();
    let params = search
        .section(EntitySectionKind::Base(crate::graph::SectionKind::Params))
        .unwrap();
    let EntityRow::Param(q) = &params.rows[0] else {
        panic!("{params:?}")
    };
    assert_eq!((q.location.as_str(), q.name.as_str()), ("query", "q"));
    assert_eq!(q.elsewhere.value(), 1);
    assert_eq!(q.values.len(), 2, "{q:?}");
    assert_eq!(search.place.as_deref(), Some("shop.example:443"));
    // A param card: values, the other endpoint, its requests.
    let card = rig
        .view()
        .card(
            &EntityRef::parse("entity:param:name:shop.example/tcp/443/GET /search?query:q")
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        card.section(EntitySectionKind::Values).unwrap().rows.len(),
        2
    );
    let EntityRow::Elsewhere(e) = &card
        .section(EntitySectionKind::SameNameElsewhere)
        .unwrap()
        .rows[0]
    else {
        panic!()
    };
    assert_eq!((e.endpoint.as_str(), e.requests), ("GET /export", 1));
    // A port lists its cookies.
    let port = rig
        .view()
        .card(&EntityRef::from_node(NodeId::Service {
            host: "shop.example".into(),
            port: 443,
        }))
        .await
        .unwrap();
    let cookies = port.section(EntitySectionKind::PortCookies).unwrap();
    assert!(matches!(&cookies.rows[0], EntityRow::Cookie(c) if c.name == "sid" && c.requests == 5));
}

// ---- enrichment and selection ----------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn enrichment_says_where_a_param_was_seen_and_selection_finds_it() {
    let rig = Rig::new().await;
    rig.sync().await;
    let e = rig.view().enrich(rig.rows[3]).await.unwrap();
    let texts: Vec<&str> = e.lines.iter().map(|l| l.text.as_str()).collect();
    assert!(
        texts.contains(&"q seen 2 times here · same name on 1 other endpoint"),
        "{texts:?}"
    );
    assert!(texts
        .iter()
        .any(|t| t.starts_with("this host also has 22 tcp")));
    assert!(!e.building);
    // A selection of `q`'s value in that request: the param of its endpoint.
    let msg = HttpMessage::request(request("GET", "/search?q=b").into_bytes());
    let start = msg.as_bytes().windows(3).position(|w| w == b"q=b").unwrap() + 2;
    let span = Span::new(start, start + 1);
    let sel = rig
        .view()
        .select(&msg, Some(("shop.example", 443)), span)
        .unwrap();
    assert!(sel.this_endpoint, "{sel:?}");
    assert_eq!(sel.title, "q · GET /search");
    // An edited request to a URL never sent: the whole-project name.
    let msg = HttpMessage::request(request("GET", "/never?q=b").into_bytes());
    let start = msg.as_bytes().windows(3).position(|w| w == b"q=b").unwrap() + 2;
    let sel = rig
        .view()
        .select(
            &msg,
            Some(("shop.example", 443)),
            Span::new(start, start + 1),
        )
        .unwrap();
    assert!(!sel.this_endpoint);
    assert_eq!(sel.title, "q · any endpoint");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn while_building_the_store_answers_and_the_flag_says_so() {
    let rig = Rig::new().await;
    // Nothing synced: the world is empty and history not covered.
    let new = rig.view();
    assert!(new.building());
    let host = EntityRef::from_node(NodeId::Host("shop.example".into()));
    let v = new.resolve(&host).await.unwrap();
    assert!(v.building && matches!(v.tracked, Tracked::NotTracked(_)));
    // Pivots fall back to the provider functions over the ref: the old
    // derivation's rows without the open ports the world does not hold yet
    // (frozen: the requests row and the eleven Orchestrate rows).
    let got: Vec<Pivot> = new
        .pivots(&host)
        .await
        .unwrap()
        .into_iter()
        .filter(|p| !added(p))
        .collect();
    assert_eq!(got.len(), 12, "{got:?}");
    assert!(got.iter().all(|p| p.group != PivotGroup::Enrich), "{got:?}");
    // The card still lists the store's requests, and says not tracked.
    let card = new.card(&host).await.unwrap();
    assert!(card.facts().any(|f| matches!(f, EntityFact::NotTracked(_))));
    let roots = new.roots().await.unwrap();
    assert!(roots.iter().any(|r| r.label == "shop.example"), "{roots:?}");
}

// ---- EG5 review fixes ----------------------------------------------------------

/// Sends `method target` (with `response`) through the scheduler's ingest
/// systems, as the world task does (Tech reads the response head).
fn ingest(rig: &Rig, source: &str, at_ms: i64, method: &str, target: &str, response: &[u8]) {
    let req = request(method, target).into_bytes();
    let commands = rig.scheduler.lock().unwrap().ingest(&Ingest {
        host: "shop.example",
        port: 443,
        source,
        at_ms,
        request: &req,
        response_head: response,
    });
    rig.apply(commands);
}

/// QA-EG5-12: a path card's Methods row carries the status of its own
/// newest request, also when the card's newest sample no longer lists it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_methods_row_has_its_own_status_past_the_sample() {
    let rig = Rig::new().await;
    rig.sync().await;
    let row = |method: &str, status: &str| {
        NewEntry::new(
            ToolSource::Proxy,
            NetTarget::new(Scheme::Https, "shop.example", 443),
            HttpMessage::request(request(method, "/login").into_bytes()),
            Some(HttpMessage::response(
                format!("HTTP/1.1 {status}\r\n\r\n").into_bytes(),
            )),
        )
    };
    rig.history
        .insert(vec![row("get", "404 Not Found")])
        .await
        .unwrap();
    ingest(&rig, "proxy", 1_700_000_001_000, "get", "/login", b"");
    let more: Vec<NewEntry> = (0..30).map(|_| row("GET", "201 Created")).collect();
    rig.history.insert(more).await.unwrap();
    let card = rig
        .view()
        .card(&EntityRef::from_node(NodeId::Endpoint {
            origin: "https://shop.example".into(),
            path: "/login".into(),
        }))
        .await
        .unwrap();
    let listed = card
        .section(EntitySectionKind::Base(crate::graph::SectionKind::Requests))
        .unwrap();
    assert!(
        !listed.rows.iter().any(|r| matches!(
            r,
            EntityRow::Base(crate::graph::CardRow::Request { method, .. }) if method == "get"
        )),
        "the sample still lists `get`"
    );
    let status: Vec<(&str, Option<u16>)> = card
        .section(EntitySectionKind::Methods)
        .unwrap()
        .rows
        .iter()
        .filter_map(|r| match r {
            EntityRow::Method(m) => Some((m.method.as_str(), m.status)),
            _ => None,
        })
        .collect();
    assert!(status.contains(&("GET", Some(201))), "{status:?}");
    assert!(status.contains(&("get", Some(404))), "{status:?}");
    assert!(status.contains(&("POST", Some(200))), "{status:?}");
}

/// UX review 5: one method order everywhere: the path card's Methods and
/// the `endpoint (n)` groups follow the Map tree's
/// [`crate::surface::method_order`], not the alphabet.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn methods_come_in_the_map_trees_order() {
    let rig = Rig::new().await;
    rig.sync().await;
    for (i, method) in ["DELETE", "OPTIONS", "PUT", "PATCH", "HEAD", "BREW"]
        .into_iter()
        .enumerate()
    {
        let at = 1_700_000_001_000 + i64::try_from(i).unwrap();
        ingest(&rig, "proxy", at, method, "/login", b"");
    }
    let want = [
        "GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "BREW",
    ];
    let path = EntityRef::from_node(NodeId::Endpoint {
        origin: "https://shop.example".into(),
        path: "/login".into(),
    });
    let card = rig.view().card(&path).await.unwrap();
    let methods: Vec<&str> = card
        .section(EntitySectionKind::Methods)
        .unwrap()
        .rows
        .iter()
        .filter_map(|r| match r {
            EntityRow::Method(m) => Some(m.method.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(methods, want);
    let labels: Vec<String> = want.iter().map(|m| format!("{m} /login")).collect();
    let endpoints = |n: &EntityNeighbors| -> Vec<String> {
        n.groups
            .iter()
            .find(|g| g.kind == GroupKind::Endpoints)
            .unwrap()
            .nodes
            .iter()
            .map(|n| n.label.clone())
            .filter(|l| l.ends_with(" /login"))
            .collect()
    };
    assert_eq!(
        endpoints(&rig.view().neighbors(&path).await.unwrap()),
        labels
    );
    let host = EntityRef::from_node(NodeId::Host("shop.example".into()));
    let port = EntityRef::from_node(NodeId::Service {
        host: "shop.example".into(),
        port: 443,
    });
    for r in [host, port] {
        let n = rig.view().neighbors(&r).await.unwrap();
        if n.groups.iter().any(|g| g.kind == GroupKind::Endpoints) {
            assert_eq!(endpoints(&n), labels, "{r}");
        }
    }
}

/// UX review 12: a path card's Params use the same location words as the
/// endpoint card's (`query`, `form`, `json`), never a taxonomy spelling.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_card_names_param_locations_in_one_label_set() {
    let rig = Rig::new().await;
    rig.sync().await;
    assert_eq!(location_label("body.json.value"), "json");
    assert_eq!(location_label("body.form.value"), "form");
    assert_eq!(location_label("param.value"), "query");
    assert_eq!(location_label("cookie.value"), "cookie");
    assert_eq!(location_label("header.value:custom"), "param");
    let path = EntityRef::from_node(NodeId::Endpoint {
        origin: "https://shop.example".into(),
        path: "/login".into(),
    });
    let card = rig.view().card(&path).await.unwrap();
    let params = card
        .section(EntitySectionKind::Base(crate::graph::SectionKind::Params))
        .unwrap();
    let mut locations: Vec<&str> = params
        .rows
        .iter()
        .map(|r| match r {
            EntityRow::Param(p) => p.location.as_str(),
            other => panic!("an old param row is left: {other:?}"),
        })
        .collect();
    locations.sort_unstable();
    locations.dedup();
    assert_eq!(locations, ["form", "query"], "{params:?}");
}

/// QA-EG5-4: no text of a `get_entity` digest carries a raw control, ESC,
/// bidi or zero-width character; each leaves as a visible escape, bounded,
/// and the note still never appears.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_digest_escapes_hostile_world_text() {
    const HOSTILE: &str = "x\u{1b}[2J\u{202e}y\u{200b}z\u{7}\n";
    let rig = Rig::new().await;
    rig.sync().await;
    let host_id = rig
        .world
        .read(|w, _| w.lookup(&EntityKey::Host(HostKey::parse("shop.example").unwrap())))
        .unwrap();
    // Tags as a hostile project file could hold them, and a note.
    rig.apply({
        let mut c = Commands::new();
        let tags = Tags {
            tags: [HOSTILE.to_owned(), "a".repeat(400)].into_iter().collect(),
        };
        c.set(host_id, tags);
        c.set(
            host_id,
            crate::graph::world::components::Note::new(&format!("secret note {HOSTILE}")),
        );
        c
    });
    // A hostile tool source, param name and `Server` header (tech).
    let response = format!("HTTP/1.1 200 OK\r\nServer: nginx/1.24.0{HOSTILE}\r\n\r\n");
    ingest(
        &rig,
        &format!("proxy{HOSTILE}"),
        1_700_000_002_000,
        "GET",
        "/p?n%1b%e2%80%aeq=1",
        response.as_bytes(),
    );
    let raw = |s: &str| {
        s.chars()
            .any(|c| c.is_control() || crate::http::display::is_hidden_char(c))
    };
    for node in [
        EntityRef::from_node(NodeId::Host("shop.example".into())),
        EntityRef::from_node(NodeId::Service {
            host: "shop.example".into(),
            port: 443,
        }),
        EntityRef::parse("endpoint:GET https://shop.example/p").unwrap(),
        EntityRef::from_node(NodeId::ParamName("n\u{1b}\u{202e}q".into())),
    ] {
        let digest = rig.view().digest(&node).await.unwrap();
        let mut texts: Vec<&str> = vec![&digest.node.label, &digest.node.node, &digest.node.kind];
        texts.extend(digest.node.detail.as_deref());
        for g in &digest.neighbors {
            texts.push(&g.edge);
            for n in &g.sample {
                texts.extend([n.label.as_str(), n.node.as_str()]);
                texts.extend(n.detail.as_deref());
            }
        }
        for p in &digest.pivots {
            texts.extend([p.group.as_str(), p.label.as_str()]);
            texts.extend(p.count.as_deref());
        }
        texts.extend(digest.enrichment.iter().map(String::as_str));
        texts.extend(digest.tech.iter().map(String::as_str));
        texts.extend(digest.scope.as_deref());
        texts.extend(digest.sources.iter().map(String::as_str));
        texts.extend(digest.tags.iter().map(String::as_str));
        texts.extend(digest.canaries.iter().map(|c| c.canary.as_str()));
        for t in &texts {
            assert!(!raw(t), "raw text in the digest of {node}: {t:?}");
            assert!(t.chars().count() <= 512, "unbounded: {t:?}");
        }
        let json = serde_json::to_string(&digest).unwrap();
        assert!(!json.contains("secret note"), "{json}");
        if matches!(node.to_node(), Some(NodeId::Host(_))) {
            assert!(
                digest
                    .tags
                    .iter()
                    .any(|t| t.contains("\\x1b") && t.contains("\\u{202e}")),
                "{:?}",
                digest.tags
            );
            assert!(digest.tags.iter().all(|t| t.chars().count() <= 128));
            // QA-EG5-3: the `Server` value kept its ESC for the escape model.
            assert!(
                digest
                    .tech
                    .iter()
                    .any(|t| t.contains("nginx 1.24.0x\\x1b[2J\\u{202e}y\\u{200b}z\\x07")),
                "{:?}",
                digest.tech
            );
            assert!(
                digest.sources.iter().any(|s| s.starts_with("proxyx\\x1b")),
                "{:?}",
                digest.sources
            );
        }
    }
}
