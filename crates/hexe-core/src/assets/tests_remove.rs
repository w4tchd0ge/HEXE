//! Removal tests (playtest J1, J2): a host, a service and a path go with
//! their children, the rules keep old traffic off the site map, one undo,
//! and what was removed comes back from a new scan or new traffic.
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code: failures should be loud

use std::sync::Arc;

use super::*;

const SCAN1_XML: &[u8] = include_bytes!("../../tests/fixtures/assets/scan1.xml");
const FFUF_WWW: &[u8] = include_bytes!("../../tests/fixtures/assets/ffuf_www.json");

/// scan1 (192.0.2.10 with 22, 80, 443, 8080; two more hosts) plus the ffuf
/// report: three URLs on 443, one on 80.
async fn store() -> (AssetStore, tempfile::TempDir) {
    let s = AssetStore::open_in_memory(AssetOptions::default())
        .await
        .unwrap();
    s.import_bytes("scan1.xml", SCAN1_XML.to_vec())
        .await
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("ffuf_www.json");
    std::fs::write(&f, FFUF_WWW).unwrap();
    s.import_spec(&f, OriginPolicy::skip_all()).await.unwrap();
    (s, dir)
}

async fn www(s: &AssetStore) -> Host {
    s.hosts()
        .await
        .unwrap()
        .into_iter()
        .find(|h| h.addresses.first() == Some(&"192.0.2.10".parse().unwrap()))
        .unwrap()
}

async fn svc(s: &AssetStore, host: HostId, port: u16) -> Option<Service> {
    s.services(Some(host))
        .await
        .unwrap()
        .into_iter()
        .find(|v| v.port == port)
}

async fn url_count(s: &AssetStore) -> usize {
    s.discovered_nodes(10_000).await.unwrap().0.len()
}

#[tokio::test]
async fn a_host_goes_with_its_services_urls_and_names() {
    let (s, _d) = store().await;
    let h = www(&s).await;
    let before = s.hosts().await.unwrap().len();
    let target = RemoveTarget::Host {
        asset: Some(h.id),
        names: vec![],
    };
    // The preview counts what would go and changes nothing.
    let seen = s.remove_preview(vec![target.clone()]).await.unwrap();
    assert_eq!((seen.hosts, seen.services, seen.urls), (1, 4, 4));
    assert_eq!(s.hosts().await.unwrap().len(), before);
    assert!(!s.can_restore_removed());

    let gen = s.generation();
    let took = s.remove(vec![target], 40).await.unwrap();
    assert_eq!((took.hosts, took.services, took.urls), (1, 4, 4));
    assert!(s.generation() > gen, "a removal is a write");
    assert_eq!(s.hosts().await.unwrap().len(), before - 1);
    assert!(s.services(Some(h.id)).await.unwrap().is_empty());
    assert_eq!(url_count(&s).await, 0);
    // The rules name its address and its validated name, not the PTR text.
    let rules = s.removed_set().await.unwrap();
    assert!(rules.hides("192.0.2.10", 443, "/admin", 40));
    assert!(rules.hides("www.example", 80, "", 1));
    assert!(!rules.hides("192.0.2.10", 443, "/admin", 41), "new traffic");
    assert!(!rules.hides("192.0.2.20", 25, "", 1), "another host");
    assert_eq!(took.rules, 2);
}

#[tokio::test]
async fn one_undo_puts_everything_back() {
    let (s, _d) = store().await;
    let h = www(&s).await;
    let hosts = s.hosts().await.unwrap();
    let services = s.services(None).await.unwrap();
    let urls = url_count(&s).await;
    let imports = s.imports().await.unwrap();
    s.remove(
        vec![RemoveTarget::Host {
            asset: Some(h.id),
            names: vec!["cdn.example".into()],
        }],
        7,
    )
    .await
    .unwrap();
    assert!(s.can_restore_removed());
    let back = s.restore_removed().await.unwrap().unwrap();
    assert_eq!(back.hosts, 1);
    assert_eq!(s.hosts().await.unwrap(), hosts);
    assert_eq!(s.services(None).await.unwrap(), services);
    assert_eq!(url_count(&s).await, urls);
    assert_eq!(
        s.imports().await.unwrap(),
        imports,
        "the duplicate guard too"
    );
    assert!(s.removed_set().await.unwrap().is_empty());
    // One level: nothing more to restore.
    assert!(!s.can_restore_removed());
    assert_eq!(s.restore_removed().await.unwrap(), None);
}

#[tokio::test]
async fn a_service_goes_alone_and_a_path_takes_its_urls() {
    let (s, _d) = store().await;
    let h = www(&s).await;
    let ssh = svc(&s, h.id, 22).await.unwrap();
    let took = s
        .remove(
            vec![RemoveTarget::Service {
                asset: Some(ssh.id),
                names: vec![],
                port: 22,
            }],
            5,
        )
        .await
        .unwrap();
    assert_eq!((took.hosts, took.services, took.urls), (0, 1, 0));
    assert!(svc(&s, h.id, 22).await.is_none());
    assert!(svc(&s, h.id, 443).await.is_some());
    let rules = s.removed_set().await.unwrap();
    assert!(rules.hides("192.0.2.10", 22, "", 5));
    assert!(!rules.hides("192.0.2.10", 443, "", 5));

    // A path: the URL on it goes, the service and the other URLs stay.
    let https = svc(&s, h.id, 443).await.unwrap();
    let before = s.discovered_urls(https.id).await.unwrap().len();
    let took = s
        .remove(
            vec![RemoveTarget::Path {
                names: vec!["www.example".into(), "192.0.2.10".into()],
                port: 443,
                path: "/admin".into(),
                subtree: true,
            }],
            9,
        )
        .await
        .unwrap();
    assert_eq!((took.hosts, took.services, took.urls), (0, 0, 1));
    assert_eq!(s.discovered_urls(https.id).await.unwrap().len(), before - 1);
    // The undo is the last removal's: the path comes back, the service
    // removed before it does not.
    s.restore_removed().await.unwrap().unwrap();
    assert_eq!(s.discovered_urls(https.id).await.unwrap().len(), before);
    assert!(svc(&s, h.id, 22).await.is_none());
    let rules = s.removed_set().await.unwrap();
    assert!(!rules.hides("www.example", 443, "/admin", 1));
    assert!(rules.hides("192.0.2.10", 22, "", 5), "the older rule stays");
}

#[tokio::test]
async fn a_removed_host_comes_back_from_the_same_scan_file() {
    let (s, _d) = store().await;
    let h = www(&s).await;
    s.remove(
        vec![RemoveTarget::Host {
            asset: Some(h.id),
            names: vec![],
        }],
        3,
    )
    .await
    .unwrap();
    // Without the removal this is a duplicate and imports nothing.
    let again = s
        .import_bytes("scan1.xml", SCAN1_XML.to_vec())
        .await
        .unwrap();
    assert!(matches!(again, ImportOutcome::Imported(_)), "{again:?}");
    let back = www(&s).await;
    assert_eq!(s.services(Some(back.id)).await.unwrap().len(), 4);
    // The restore would now collide with the host that came back.
    let e = s.restore_removed().await.unwrap_err();
    assert!(matches!(e, AssetsError::RestoreConflict), "{e}");
    assert!(!s.can_restore_removed());
}

#[tokio::test]
async fn everything_clears_the_map_and_replaces_older_rules() {
    let (s, _d) = store().await;
    s.remove(
        vec![RemoveTarget::Path {
            names: vec!["a.test".into()],
            port: 443,
            path: "/x".into(),
            subtree: false,
        }],
        4,
    )
    .await
    .unwrap();
    let took = s.remove(vec![RemoveTarget::Everything], 20).await.unwrap();
    assert_eq!(took.hosts, 3);
    assert_eq!(took.urls, 4);
    assert!(s.hosts().await.unwrap().is_empty());
    assert!(s.services(None).await.unwrap().is_empty());
    let rules = s.removed_set().await.unwrap();
    assert_eq!(rules.len(), 1, "the older path rule is covered");
    assert!(rules.hides("anything.test", 1, "/", 20));
    assert!(!rules.hides("anything.test", 1, "/", 21));
    // The undo brings the hosts and the older rule back.
    s.restore_removed().await.unwrap().unwrap();
    assert_eq!(s.hosts().await.unwrap().len(), 3);
    let rules = s.removed_set().await.unwrap();
    assert!(rules.hides("a.test", 443, "/x", 4));
    assert!(!rules.hides("anything.test", 1, "/", 20));
}

#[tokio::test]
async fn traffic_only_targets_file_rules_and_nothing_without_history() {
    let (s, _d) = store().await;
    let target = RemoveTarget::Host {
        asset: None,
        names: vec!["CDN.acme.test".into()],
    };
    // No history: nothing to hide, nothing removed, no undo.
    let took = s.remove(vec![target.clone()], 0).await.unwrap();
    assert!(took.is_empty());
    assert!(!s.can_restore_removed());
    let took = s.remove(vec![target], 12).await.unwrap();
    assert_eq!((took.hosts, took.rules), (0, 1));
    assert!(s
        .removed_set()
        .await
        .unwrap()
        .hides("cdn.acme.test", 443, "", 12));
}

#[tokio::test]
async fn too_many_targets_are_refused() {
    let (s, _d) = store().await;
    let many = vec![RemoveTarget::Everything; MAX_REMOVE_TARGETS + 1];
    let e = s.remove(many, 1).await.unwrap_err();
    assert!(matches!(e, AssetsError::TooManyToRemove { .. }), "{e}");
}

fn entry(host: &str, path: &str) -> crate::history::NewEntry {
    use crate::http::HttpMessage;
    let req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n");
    let resp = "HTTP/1.1 200 X\r\nContent-Type: text/html\r\n\r\n<p>".to_owned();
    crate::history::NewEntry::new(
        crate::history::ToolSource::Proxy,
        crate::net::Target::new(crate::net::Scheme::Https, host, 443),
        HttpMessage::request(req.into_bytes()),
        Some(HttpMessage::response(resp.into_bytes())),
    )
}

/// The site map leaves out what the rules hide, and counts a request made
/// after the removal again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_site_map_leaves_removed_rows_out_until_new_traffic() {
    use crate::history::{HistoryStore, StoreOptions};
    use crate::sitemap::{self, Origin, ScopeView};
    let h = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let rows: Vec<_> = ["/", "/admin", "/admin/users", "/shop"]
        .iter()
        .map(|p| entry("a.test", p))
        .collect();
    h.insert(rows).await.unwrap();
    let everything = || ScopeView::new(Arc::new(crate::scope::Scope::default()), true);
    let whole = sitemap::build(&h, everything(), 1_000).await.unwrap();
    let last = whole.last_id().unwrap().0;
    assert_eq!(whole.rows(), 4);
    let (s, _d) = store().await;
    s.remove(
        vec![RemoveTarget::Path {
            names: vec!["a.test".into()],
            port: 443,
            path: "/admin".into(),
            subtree: true,
        }],
        last,
    )
    .await
    .unwrap();
    let removed = Arc::new(s.removed_set().await.unwrap());
    let map = sitemap::build_without(&h, everything(), 1_000, Arc::clone(&removed))
        .await
        .unwrap();
    let o = Origin::new(crate::net::Scheme::Https, "a.test", 443);
    assert!(map.locate(&o, "/shop").is_some());
    assert!(map.locate(&o, "/admin").is_none());
    assert!(map.locate(&o, "/admin/users").is_none());
    assert_eq!(map.rows(), 2, "the removed rows are not counted");
    assert_eq!(map.last_id(), whole.last_id(), "but they were read");
    // New traffic to the removed path brings it back.
    h.insert(vec![entry("a.test", "/admin")]).await.unwrap();
    let map = sitemap::build_without(&h, everything(), 1_000, removed)
        .await
        .unwrap();
    let node = map.locate(&o, "/admin").unwrap();
    assert_eq!(map.node(node).unwrap().stats.requests, 1);
    assert!(map.locate(&o, "/admin/users").is_none());
}

/// Playtest J1/J2 (QA): the removals outlive the session, so they are
/// listed and lifted from the store itself: one, then all, after a
/// restart; the rules' version moves with every change.
#[tokio::test]
async fn stored_removals_are_listed_and_lifted_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(DB_FILE);
    let s = AssetStore::open(&path, AssetOptions::default())
        .await
        .unwrap();
    let v0 = s.removed_version();
    let path_rule = RemoveTarget::Path {
        names: vec!["a.test".into()],
        port: 443,
        path: "/x".into(),
        subtree: true,
    };
    s.remove(vec![path_rule], 4).await.unwrap();
    let v1 = s.removed_version();
    assert!(v1 > v0, "a removal moves the version");
    // A second removal a little later (its own group).
    std::thread::sleep(std::time::Duration::from_millis(5));
    s.remove(
        vec![RemoveTarget::Host {
            asset: None,
            names: vec!["b.test".into(), "10.0.0.2".into()],
        }],
        9,
    )
    .await
    .unwrap();
    drop(s);

    // Restart: no undo, but both removals are listed, newest first.
    let s = AssetStore::open(&path, AssetOptions::default())
        .await
        .unwrap();
    assert!(!s.can_restore_removed());
    let listed = s.removals().await.unwrap();
    assert_eq!(listed.len(), 2, "{listed:?}");
    let (newest, oldest) = (&listed[0], &listed[1]);
    assert!(newest.removed_us >= oldest.removed_us);
    assert_eq!(newest.rules, 2);
    assert_eq!(oldest.rules, 1);
    assert_eq!(oldest.first.path.as_deref(), Some("/x"));
    assert!(s
        .removed_set()
        .await
        .unwrap()
        .hides("a.test", 443, "/x/y", 3));

    // Lift one: its traffic shows again, the other stays.
    let v = s.removed_version();
    assert_eq!(s.lift_removals(Some(oldest.removed_us)).await.unwrap(), 1);
    assert!(s.removed_version() > v);
    let rules = s.removed_set().await.unwrap();
    assert!(!rules.hides("a.test", 443, "/x/y", 3));
    assert!(rules.hides("b.test", 80, "/", 3));
    // Lift all.
    assert_eq!(s.lift_removals(None).await.unwrap(), 2);
    assert!(s.removed_set().await.unwrap().is_empty());
    assert!(s.removals().await.unwrap().is_empty());
    assert_eq!(s.lift_removals(None).await.unwrap(), 0);
}
