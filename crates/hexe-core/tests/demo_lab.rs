//! The example engagement's made-up network (`docs/design/tour-demo.md`
//! §15) through the real importers, parsers and stores: what the Map and
//! Jobs show, that it is the same on every run, that a second seeding adds
//! nothing, and that only reserved names and addresses are in it.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::{IpAddr, SocketAddr};
use std::path::Path;

use hexe_core::assets::{AssetOptions, AssetStore};
use hexe_core::demo::lab;
use hexe_core::jobs::JobState;
use hexe_core::rtree::store::Filter;
use hexe_core::rtree::{Change, Root, RootKind};
use hexe_core::scope::{Scope, ScopeRule};

const SHOP: ([u8; 4], u16) = ([127, 0, 0, 1], 9000);

async fn seeded(dir: &Path) -> AssetStore {
    let store = AssetStore::open(dir.join("assets.db"), AssetOptions::default())
        .await
        .unwrap();
    lab::seed(&store, SocketAddr::from(SHOP), Some(dir))
        .await
        .unwrap();
    store
}

async fn folder(store: &AssetStore, root: &Root, path: &[&str]) -> Vec<(char, String)> {
    let path = path.iter().map(|s| (*s).to_owned()).collect();
    let id = store.rtree_resolve(root.id, path).await.unwrap().unwrap();
    store
        .rtree_children(id, 0, 100)
        .await
        .unwrap()
        .into_iter()
        .map(|n| (n.change.map_or(' ', Change::mark), n.name))
        .collect()
}

#[tokio::test]
async fn the_network_is_filed_through_the_real_road() {
    let dir = tempfile::tempdir().unwrap();
    let store = seeded(dir.path()).await;

    let hosts = store.hosts().await.unwrap();
    let scope = lab::NETWORKS
        .iter()
        .fold(Scope::new(), |s, n| s.include(ScopeRule::host(n).unwrap()));
    for h in &hosts {
        for a in &h.addresses {
            assert!(
                a.is_loopback() || scope.host_in_scope(&a.to_string()),
                "{a} is not reserved for examples"
            );
        }
        for n in &h.hostnames {
            assert!(n.name.ends_with(".acme.example"), "{}", n.name);
        }
    }
    let services = store.services(None).await.unwrap();
    for state in ["open", "closed", "filtered"] {
        assert!(services.iter().any(|s| s.state == state), "no {state} port");
    }

    let roots = store.rtree_roots(None).await.unwrap();
    let count = |k: RootKind| roots.iter().filter(|r| r.kind == k).count();
    assert_eq!(count(RootKind::SmbShare), 8);
    assert_eq!(count(RootKind::NfsExport), 2);
    assert_eq!(count(RootKind::Ftp), 1);
    let root = |name: &str| roots.iter().find(|r| r.name == name).unwrap();

    // The second listing marks what changed.
    let top = folder(&store, root("Backups"), &[]).await;
    let mark =
        |rows: &[(char, String)], name: &str| rows.iter().find(|(_, n)| n == name).map(|(m, _)| *m);
    assert_eq!(mark(&top, "shop_2026-11-17.bak"), Some('+'), "{top:?}");
    assert_eq!(mark(&top, "shop_2026-11-10.bak"), Some('−'), "{top:?}");
    assert_eq!(mark(&top, "Config"), Some(' '), "{top:?}");
    let dbs = folder(&store, root("Backups"), &["Databases"]).await;
    assert_eq!(mark(&dbs, "erp_diff.bak"), Some('~'), "{dbs:?}");
    // Several folders deep, and a refused one says why.
    let certs = folder(&store, root("Backups"), &["Config", "web", "certs"]).await;
    assert_eq!(certs.len(), 3, "{certs:?}");
    for (share, dir) in [("Projects", "HR"), ("/", "incoming")] {
        let id = store
            .rtree_resolve(root(share).id, vec![dir.to_owned()])
            .await
            .unwrap()
            .unwrap();
        let node = store.rtree_node(id).await.unwrap().unwrap();
        assert!(node.denied.is_some(), "{share} {dir}: {node:?}");
    }
    let mut interesting = 0;
    for r in &roots {
        let hits = store.rtree_flat(Filter::Interesting(r.id), 200).await;
        interesting += hits.unwrap().len();
    }
    assert!(interesting >= 12, "{interesting}");

    // Jobs: all kinds of ends, every tool, each says that it is made up.
    let jobs = store.jobs(200).await.unwrap();
    for state in [JobState::Done, JobState::Failed, JobState::Cancelled] {
        assert!(jobs.iter().any(|j| j.state == state), "no {state:?} job");
    }
    for j in &jobs {
        if j.state == JobState::Done {
            assert_eq!(j.error, None, "{}", j.display_command);
        }
        let r = store.job(j.id, 1 << 20).await.unwrap().unwrap();
        let last = r.transcript.last().unwrap();
        assert!(last.text.contains("nothing was started"), "{last:?}");
    }

    // Two files were kept as evidence, and say what they are.
    let kept = dir
        .path()
        .join("evidence/192.0.2.20/Backups/Config/web/web.config");
    let text = std::fs::read_to_string(kept).unwrap();
    assert!(text.starts_with("EXAMPLE FILE"), "{text}");
}

#[tokio::test]
async fn seeding_is_repeatable_and_happens_once() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (one, two) = (seeded(a.path()).await, seeded(b.path()).await);
    let print = |s: AssetStore| async move {
        let mut out = String::new();
        for j in s.jobs(200).await.unwrap() {
            out.push_str(&format!("{j:?}\n"));
        }
        for mut h in s.hosts().await.unwrap() {
            // The store's own clock.
            h.first_seen = std::time::UNIX_EPOCH;
            h.last_seen = std::time::UNIX_EPOCH;
            out.push_str(&format!("{h:?}\n"));
        }
        out.push_str(&format!("{:?}", s.rtree_roots(None).await.unwrap()));
        out
    };
    let first = print(one.clone()).await;
    assert_eq!(first, print(two).await);
    lab::seed(&one, SocketAddr::from(SHOP), Some(a.path()))
        .await
        .unwrap();
    assert_eq!(
        first,
        print(one).await,
        "a second seeding changed something"
    );
}

#[tokio::test]
async fn names_found_by_subfinder_are_on_the_map() {
    let dir = tempfile::tempdir().unwrap();
    let store = seeded(dir.path()).await;
    let hosts = store.hosts().await.unwrap();
    assert!(hosts
        .iter()
        .any(|h| h.hostnames.iter().any(|n| n.name == "vpn.acme.example")));
    let shop: IpAddr = SHOP.0.into();
    let shop = hosts
        .iter()
        .find(|h| h.addresses.contains(&shop))
        .expect("the shop");
    let service = store.services(Some(shop.id)).await.unwrap();
    assert_eq!(service.len(), 1);
    let found = store.discovered_urls(service[0].id).await.unwrap();
    assert!(found.len() >= 4, "{found:?}");
}
