//! Site map tests: tree shape, aggregates, bounds, scope marks, and the
//! store rebuild agreeing with the live feed.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::{Duration, UNIX_EPOCH};

use super::*;
use crate::history::{
    EntryTimings, HistoryEvent, HistoryOutcome, NewEntry, StoreOptions, ToolSource,
};
use crate::http::HttpMessage;
use crate::net::Target;
use crate::scope::ScopeRule;

fn row(id: i64, scheme: Scheme, host: &str, port: u16, url: &str) -> HistorySummary {
    HistorySummary {
        id: HistoryId(id),
        source: ToolSource::Proxy,
        exchange_id: None,
        started: UNIX_EPOCH + Duration::from_secs(1_700_000_000),
        completed: None,
        timings: EntryTimings::default(),
        client_addr: None,
        scheme,
        host: host.to_owned(),
        port,
        method: "GET".to_owned(),
        url: url.to_owned(),
        http_version: Some("HTTP/1.1".to_owned()),
        status: Some(200),
        request_len: 10,
        response_len: Some(10),
        mime: Some(MimeKind::Html),
        media_type: None,
        title: None,
        has_params: url.contains('?'),
        tls: scheme == Scheme::Https,
        outcome: HistoryOutcome::Completed,
        error: None,
        request_truncated: false,
        response_truncated: false,
        oversize: false,
        comment: None,
        highlight: None,
        uuid: None,
        parent_id: None,
        origin_ref: None,
        session_id: None,
        listener_port: None,
        rewritten_by: None,
        wire: Default::default(),
        tags: Vec::new(),
    }
}

fn https(id: i64, host: &str, url: &str) -> HistorySummary {
    row(id, Scheme::Https, host, 443, url)
}

fn with(mut r: HistorySummary, status: Option<u16>, mime: Option<MimeKind>) -> HistorySummary {
    r.status = status;
    r.mime = mime;
    r
}

fn everything() -> ScopeView {
    ScopeView::default()
}

fn map_of(rows: &[HistorySummary]) -> SiteMap {
    let mut m = SiteMap::new();
    for r in rows {
        assert!(m.insert(r, &everything()));
    }
    m
}

/// The tree as indented `label (requests/own)` lines.
fn outline(m: &SiteMap) -> Vec<String> {
    fn walk(m: &SiteMap, id: NodeId, depth: usize, out: &mut Vec<String>) {
        let n = m.node(id).unwrap();
        out.push(format!(
            "{}{} ({}/{})",
            "  ".repeat(depth),
            n.label(),
            n.stats.requests,
            n.stats.own
        ));
        for c in n.children() {
            walk(m, *c, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    for r in m.roots() {
        walk(m, *r, 0, &mut out);
    }
    out
}

#[test]
fn origins_paths_and_counts() {
    let m = map_of(&[
        https(1, "Shop.Test", "/"),
        https(2, "shop.test", "/api/users?id=1&x"),
        https(3, "shop.test", "/api/users?id=2&page=3"),
        https(4, "shop.test", "/api/"),
        row(5, Scheme::Http, "shop.test", 8080, "/login"),
        https(6, "a.test", "/static/app.js#frag"),
        https(7, "shop.test", "/api//x"),
        row(8, Scheme::Http, "shop.test", 80, "*"),
        row(9, Scheme::Https, "::1", 8443, "/v6"),
    ]);
    assert_eq!(
        outline(&m),
        [
            "https://[::1]:8443 (1/0)",
            "  v6 (1/1)",
            "https://a.test (1/0)",
            "  static (1/0)",
            "    app.js (1/1)",
            "http://shop.test (1/0)",
            "  * (1/1)",
            "https://shop.test (5/1)",
            "  api (4/0)",
            "     (2/1)",
            "      x (1/1)",
            "    users (2/2)",
            "http://shop.test:8080 (1/0)",
            "  login (1/1)",
        ]
    );
    let users = m
        .locate(&Origin::new(Scheme::Https, "shop.test", 443), "/api/users")
        .unwrap();
    assert_eq!(m.path(users), "/api/users");
    assert_eq!(m.url(users), "https://shop.test/api/users");
    assert_eq!(m.depth(users), 2);
    let n = m.node(users).unwrap();
    assert_eq!(n.stats.params, ["id", "page", "x"]);
    assert!(n.stats.has_params);
    let api = n.parent().unwrap();
    assert!(
        m.node(api).unwrap().stats.params.is_empty(),
        "params stay on their path"
    );
    assert!(
        m.node(api).unwrap().stats.has_params,
        "has-params aggregates up"
    );
    // Empty inner segment and bare paths round-trip through locate.
    let x = m
        .locate(&Origin::new(Scheme::Https, "shop.test", 443), "/api//x")
        .unwrap();
    assert_eq!(m.path(x), "/api//x");
    let star = m
        .locate(&Origin::new(Scheme::Http, "shop.test", 80), "*")
        .unwrap();
    assert_eq!(m.path(star), "*");
    let root = m
        .locate(&Origin::new(Scheme::Http, "shop.test", 8080), "")
        .unwrap();
    assert!(m.node(root).unwrap().is_origin());
    assert_eq!(m.url(root), "http://shop.test:8080/");
    assert_eq!(
        m.locate(&Origin::new(Scheme::Https, "x.test", 443), ""),
        None
    );
    assert_eq!(m.rows(), 9);
    assert_eq!(m.root_total().requests, 9);
}

#[test]
fn aggregates_status_mime_404_and_static() {
    let m = map_of(&[
        with(
            https(1, "s.test", "/a/x.png"),
            Some(404),
            Some(MimeKind::Image),
        ),
        with(
            https(2, "s.test", "/a/y.css"),
            Some(200),
            Some(MimeKind::Css),
        ),
        with(https(3, "s.test", "/b"), Some(404), Some(MimeKind::Html)),
        with(https(4, "s.test", "/c"), None, None),
        with(https(5, "s.test", "/c"), Some(302), Some(MimeKind::Empty)),
        with(https(6, "s.test", "/c"), Some(999), None),
    ]);
    let o = Origin::new(Scheme::Https, "s.test", 443);
    let get = |p: &str| m.node(m.locate(&o, p).unwrap()).unwrap().stats.clone();
    let root = get("");
    assert_eq!(root.requests, 6);
    assert_eq!(root.status.classes().collect::<Vec<_>>(), [2, 3, 4]);
    assert!(root.status.has_other());
    assert_eq!(
        root.mime.kinds().collect::<Vec<_>>(),
        [
            MimeKind::Html,
            MimeKind::Css,
            MimeKind::Image,
            MimeKind::Empty
        ]
    );
    assert_eq!(root.newest, Some(HistoryId(6)));
    let a = get("/a");
    assert!(a.all_static() && !a.all_not_found());
    assert!(get("/a/x.png").all_not_found());
    assert!(get("/b").all_not_found());
    let c = get("/c");
    assert_eq!((c.requests, c.own), (3, 3));
    assert!(!c.all_static() && !c.all_not_found());
}

/// QA-CQ4-6: a pending row (CQ-5) was counted as a "no status" response
/// with no MIME on every node above it, and its end was ignored. It is
/// counted as a request only; its end asks for a rebuild, and the rebuilt
/// map counts it whole.
#[test]
fn a_pending_row_is_a_request_without_a_response_until_the_map_is_rebuilt() {
    let mut slow = with(https(2, "s.test", "/a/app.js"), None, None);
    slow.outcome = HistoryOutcome::Pending;
    slow.response_len = None;
    let first = with(
        https(1, "s.test", "/a/x.css"),
        Some(200),
        Some(MimeKind::Css),
    );
    let mut m = SiteMap::new();
    assert_eq!(
        m.apply(&HistoryEvent::Added(Box::new(first.clone())), &everything()),
        Applied::Inserted
    );
    assert_eq!(
        m.apply(
            &HistoryEvent::Pending(Box::new(slow.clone())),
            &everything()
        ),
        Applied::Inserted
    );
    let o = Origin::new(Scheme::Https, "s.test", 443);
    let get = |m: &SiteMap, p: &str| m.node(m.locate(&o, p).unwrap()).unwrap().stats.clone();
    for path in ["", "/a"] {
        let s = get(&m, path);
        assert_eq!(s.requests, 2, "{path}: the request is there");
        assert_eq!(s.newest, Some(HistoryId(2)));
        assert!(!s.status.has_other(), "{path}: not a no-status response");
        assert_eq!(s.status_counts, [0, 1, 0, 0, 0, 0], "{path}");
        assert_eq!(s.mime.kinds().collect::<Vec<_>>(), [MimeKind::Css]);
        assert_eq!((s.not_found, s.static_rows), (0, 1), "{path}");
    }
    let own = get(&m, "/a/app.js");
    assert_eq!((own.requests, own.own), (1, 1));
    assert_eq!(own.status_counts, [0; 6]);
    let by_method = own.by_method.iter().next().copied().unwrap();
    assert_eq!(by_method.requests, 1);
    assert_eq!(by_method.status_counts, [0; 6]);

    // Its end: a 404 script. The map cannot take a row below its newest,
    // so it is built again.
    let done = with(
        https(2, "s.test", "/a/app.js"),
        Some(404),
        Some(MimeKind::Script),
    );
    assert_eq!(
        m.apply(
            &HistoryEvent::Completed(Box::new(done.clone())),
            &everything()
        ),
        Applied::Rebuild
    );
    let rebuilt = map_of(&[first, done]);
    let a = get(&rebuilt, "/a");
    assert_eq!(a.status_counts, [0, 1, 0, 1, 0, 0]);
    assert_eq!((a.not_found, a.static_rows), (1, 2));
    assert!(a.all_static());
    assert!(get(&rebuilt, "/a/app.js").all_not_found());
}

#[test]
fn a_row_seen_twice_counts_once() {
    let mut m = SiteMap::new();
    let r = https(5, "s.test", "/a");
    assert!(m.insert(&r, &everything()));
    assert!(!m.insert(&r, &everything()));
    assert!(!m.insert(&https(4, "s.test", "/older"), &everything()));
    assert_eq!(m.rows(), 1);
    let ev = HistoryEvent::Added(Box::new(https(6, "s.test", "/b")));
    assert_eq!(m.apply(&ev, &everything()), Applied::Inserted);
    assert_eq!(m.apply(&ev, &everything()), Applied::Ignored);
    assert_eq!(
        m.apply(&HistoryEvent::Updated(HistoryId(6)), &everything()),
        Applied::Ignored
    );
    assert_eq!(
        m.apply(&HistoryEvent::Deleted(vec![HistoryId(6)]), &everything()),
        Applied::Rebuild
    );
    assert_eq!(
        m.apply(&HistoryEvent::Cleared, &everything()),
        Applied::Rebuild
    );
}

#[test]
fn the_node_cap_truncates_and_still_counts() {
    let mut m = SiteMap::with_cap(4);
    for (i, p) in ["/a/b/c", "/a/b/d", "/e"].into_iter().enumerate() {
        m.insert(&https(i as i64 + 1, "s.test", p), &everything());
    }
    // Root, a, b, c fit; d and e do not.
    assert_eq!(m.len(), 4);
    assert!(m.is_truncated());
    assert!(!m.is_clipped(), "the cap is not a per-path bound");
    let o = Origin::new(Scheme::Https, "s.test", 443);
    let b = m.node(m.locate(&o, "/a/b").unwrap()).unwrap();
    assert_eq!((b.stats.requests, b.stats.own), (2, 0), "d counted at b");
    let root = m.node(m.locate(&o, "").unwrap()).unwrap();
    assert_eq!(root.stats.requests, 3, "e counted at the origin");
    assert_eq!(m.locate(&o, "/e"), None);
    // A new origin past the cap is counted nowhere but in rows.
    m.insert(&https(9, "t.test", "/"), &everything());
    assert_eq!(m.rows(), 4);
    assert_eq!(m.roots().len(), 1);
}

#[test]
fn hostile_labels_are_bounded_not_merged() {
    let long = format!("/{}", "x".repeat(MAX_LABEL_BYTES + 1));
    let deep: String = (0..MAX_DEPTH + 5).map(|_| "/d").collect();
    let m = map_of(&[
        https(1, "s.test", &long),
        https(2, "s.test", &deep),
        https(3, "s.test", "/\u{1b}[2J\u{202e}evil"),
        https(
            4,
            "s.test",
            &format!(
                "/p?{}",
                (0..100).map(|i| format!("n{i}=1&")).collect::<String>()
            ),
        ),
        https(5, "s.test", &format!("/q?{}=1", "é".repeat(200))),
    ]);
    // QA-63: hostile paths clip themselves; the map is not full.
    assert!(m.is_clipped());
    assert!(!m.is_truncated());
    let o = Origin::new(Scheme::Https, "s.test", 443);
    assert_eq!(m.locate(&o, &long), None, "too long: counted at the origin");
    let deepest = m.locate(&o, &deep[..2 * MAX_DEPTH]).unwrap();
    assert_eq!(m.depth(deepest), MAX_DEPTH);
    assert_eq!(m.node(deepest).unwrap().stats.own, 0);
    // Control and bidi characters are kept as data (the UI escapes them).
    let evil = m.locate(&o, "/\u{1b}[2J\u{202e}evil").unwrap();
    assert_eq!(m.node(evil).unwrap().label(), "\u{1b}[2J\u{202e}evil");
    let p = m.node(m.locate(&o, "/p").unwrap()).unwrap();
    assert_eq!(p.stats.params.len(), MAX_PARAMS);
    assert!(p.stats.params_truncated);
    let q = m.node(m.locate(&o, "/q").unwrap()).unwrap();
    assert_eq!(q.stats.params[0].chars().count(), MAX_PARAM_CHARS);
}

fn view(scope: Scope) -> ScopeView {
    ScopeView::new(Arc::new(scope), true)
}

fn marks(m: &SiteMap, o: &Origin, paths: &[&str]) -> Vec<ScopeMark> {
    paths
        .iter()
        .map(|p| m.node(m.locate(o, p).unwrap()).unwrap().scope)
        .collect()
}

#[test]
fn scope_marks_follow_rule_changes() {
    use ScopeMark::{In, Out, Partial};
    let rows = [
        https(1, "shop.test", "/"),
        https(2, "shop.test", "/api/users"),
        https(3, "shop.test", "/api/admin/x"),
        https(4, "cdn.test", "/lib.js"),
    ];
    let o = Origin::new(Scheme::Https, "shop.test", 443);
    let paths = ["", "/api", "/api/users", "/api/admin", "/api/admin/x"];

    // Empty scope, the app's rule: everything is in.
    let mut m = map_of(&rows);
    assert!(everything().is_unconstrained());
    assert_eq!(marks(&m, &o, &paths), [In; 5]);

    // Core's rule: nothing is.
    m.rescope(&ScopeView::new(Arc::new(Scope::new()), false));
    assert_eq!(marks(&m, &o, &paths), [Out; 5]);

    // Only /api: the origin and nothing else above it is partial.
    let api = Scope::new().include(
        ScopeRule::host("shop.test")
            .unwrap()
            .with_path("/api")
            .unwrap(),
    );
    m.rescope(&view(api.clone()));
    assert_eq!(marks(&m, &o, &paths), [Partial, In, In, In, In]);
    let cdn = Origin::new(Scheme::Https, "cdn.test", 443);
    assert_eq!(marks(&m, &cdn, &["", "/lib.js"]), [Out, Out]);

    // Exclude admin: it goes out, its parent stays in.
    let mut no_admin = api.clone();
    no_admin
        .exclude
        .push(ScopeRule::default().with_path("/api/admin").unwrap());
    m.rescope(&view(no_admin.clone()));
    assert_eq!(marks(&m, &o, &paths), [Partial, In, In, Out, Out]);

    // Live inserts use the view they are given, and lift ancestors.
    m.insert(&https(5, "cdn.test", "/x"), &view(no_admin.clone()));
    assert_eq!(marks(&m, &cdn, &["", "/x"]), [Out, Out]);
    let mut with_cdn = no_admin;
    with_cdn.include.push(
        ScopeRule::host("cdn.test")
            .unwrap()
            .with_path("/new")
            .unwrap(),
    );
    m.insert(&https(6, "cdn.test", "/new/a"), &view(with_cdn.clone()));
    assert_eq!(marks(&m, &cdn, &["", "/new", "/new/a"]), [Partial, In, In]);

    // A full rescope agrees with building under the final rules.
    m.rescope(&view(with_cdn.clone()));
    let mut fresh = SiteMap::new();
    for r in rows
        .iter()
        .cloned()
        .chain([https(5, "cdn.test", "/x"), https(6, "cdn.test", "/new/a")])
    {
        fresh.insert(&r, &view(with_cdn.clone()));
    }
    assert_eq!(m, fresh);
}

fn entry(host: &str, port: u16, path: &str, status: u16) -> NewEntry {
    let req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n");
    let resp = format!("HTTP/1.1 {status} X\r\nContent-Type: text/html\r\n\r\n<p>");
    NewEntry::new(
        ToolSource::Proxy,
        Target::new(Scheme::Https, host, port),
        HttpMessage::request(req.into_bytes()),
        Some(HttpMessage::response(resp.into_bytes())),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn build_pages_through_the_store_and_matches_the_live_feed() {
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let mut events = store.subscribe();
    // More than one page, several origins and depths.
    let n = BUILD_PAGE as usize * 2 + 37;
    let entries: Vec<NewEntry> = (0..n)
        .map(|i| {
            entry(
                &format!("h{}.test", i % 3),
                443 + (i % 2) as u16,
                &format!("/d{}/f{}?k{}=1", i % 7, i % 11, i % 5),
                if i % 13 == 0 { 404 } else { 200 },
            )
        })
        .collect();
    for chunk in entries.chunks(500) {
        store.insert(chunk.to_vec()).await.unwrap();
    }
    let built = build(&store, everything(), MAX_NODES).await.unwrap();
    assert_eq!(built.rows(), n as u64);
    assert_eq!(built.last_id(), Some(HistoryId(n as i64)));

    // The same rows through `apply` give the same map.
    let mut live = SiteMap::new();
    for _ in 0..n {
        let ev = events.recv().await.unwrap();
        assert_eq!(live.apply(&ev, &everything()), Applied::Inserted);
    }
    assert_eq!(live, built);
    assert_eq!(built.roots().len(), 6);

    // Overlap: a map built mid-stream ignores what it already has.
    let mut overlap = build(&store, everything(), MAX_NODES).await.unwrap();
    store
        .insert(vec![entry("h0.test", 443, "/late", 200)])
        .await
        .unwrap();
    let late = events.recv().await.unwrap();
    assert_eq!(overlap.apply(&late, &everything()), Applied::Inserted);
    let again = HistoryEvent::Added(Box::new(https(1, "h0.test", "/d0")));
    assert_eq!(overlap.apply(&again, &everything()), Applied::Ignored);

    // An empty store builds an empty map.
    let empty = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let m = build(&empty, everything(), MAX_NODES).await.unwrap();
    assert!(m.is_empty() && m.rows() == 0);
}

#[test]
fn node_paths_select_exactly_their_rows_in_the_store() {
    // The node path is the store's `path_prefix`: what the tree counts
    // under a node is what the Contents query returns.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let store = HistoryStore::open_in_memory(StoreOptions::default())
            .await
            .unwrap();
        let paths = [
            "/", "/a", "/a/", "/a/b", "/a/b?x=1", "/ab", "/a//c", "/a/b/c#f", "*", "/é/ü",
        ];
        store
            .insert(paths.iter().map(|p| entry("s.test", 443, p, 200)).collect())
            .await
            .unwrap();
        let m = build(&store, everything(), MAX_NODES).await.unwrap();
        let mut stack: Vec<NodeId> = m.roots().to_vec();
        while let Some(id) = stack.pop() {
            let node = m.node(id).unwrap();
            stack.extend(node.children());
            let o = m.origin_of(id).unwrap();
            let path = m.path(id);
            let q = HistoryQuery {
                host: Some(o.host.clone()),
                scheme: Some(o.scheme),
                port: Some(o.port),
                path_prefix: (!path.is_empty()).then_some(path.clone()),
                ..HistoryQuery::default()
            };
            let n = store.count(q).await.unwrap();
            assert_eq!(n, node.stats.requests, "node {path:?}");
        }
    });
}

/// QA-215: sibling path segments sort in natural order (`x6` before
/// `x16` before `x56` before `x526`), the same order the URL table uses —
/// not lexically (`x16`, `x526`, `x56`, `x6`).
#[test]
fn siblings_sort_in_natural_order() {
    let mut m = SiteMap::new();
    let o = Origin::new(Scheme::Https, "shop.test", 443);
    for name in ["x526", "x6", "x56", "x16", "x26"] {
        assert!(m
            .discover(&o, &format!("/api/{name}"), &everything())
            .is_some());
    }
    let labels: Vec<&str> = {
        let root = m.locate(&o, "/api").unwrap();
        m.node(root)
            .unwrap()
            .children()
            .iter()
            .map(|c| m.node(*c).unwrap().label())
            .collect()
    };
    assert_eq!(labels, ["x6", "x16", "x26", "x56", "x526"]);
}

// ---- discovered paths (L6) ---------------------------------------------------

#[test]
fn discovered_paths_are_nodes_without_requests_until_one_is_requested() {
    let mut m = map_of(&[https(1, "shop.test", "/api/users")]);
    let o = Origin::new(Scheme::Https, "shop.test", 443);
    let id = m
        .discover(&o, "/admin/login?next=/", &everything())
        .unwrap();
    assert_eq!(m.path(id), "/admin/login");
    assert!(!m.node(id).unwrap().is_requested());
    // A discovered URL on a new origin makes the origin too.
    let other = Origin::new(Scheme::Http, "192.0.2.10", 8080);
    let root = m.discover(&other, "/", &everything()).unwrap();
    assert_eq!(m.locate(&other, ""), Some(root));
    assert!(!m.node(root).unwrap().is_requested());
    assert_eq!(m.rows(), 1, "no row was counted");
    assert_eq!(
        outline(&m),
        [
            "http://192.0.2.10:8080 (0/0)",
            "https://shop.test (1/0)",
            "  admin (0/0)",
            "    login (0/0)",
            "  api (1/0)",
            "    users (1/1)",
        ]
    );
    // Discovering again is a no-op; requesting it counts it.
    assert_eq!(m.discover(&o, "/admin/login", &everything()), Some(id));
    assert!(m.insert(&https(2, "shop.test", "/admin/login"), &everything()));
    assert!(m.node(id).unwrap().is_requested());
    assert_eq!(m.node(id).unwrap().stats.own, 1);
}

#[test]
fn discovered_paths_have_a_budget_of_their_own() {
    // They never count toward the cap nor mark the map truncated or
    // clipped (L6 QA): requested rows still get the whole cap.
    let mut m = SiteMap::with_cap(2);
    let o = Origin::new(Scheme::Https, "shop.test", 443);
    let id = m.discover(&o, "/a/b/c", &everything()).unwrap();
    assert_eq!(m.path(id), "/a/b/c");
    assert!(!m.is_truncated() && !m.is_clipped());
    assert!(m.insert(&https(1, "other.test", "/x"), &everything()));
    assert_eq!(outline(&m)[..2], ["https://other.test (1/0)", "  x (1/1)"]);
    assert!(!m.is_truncated());
    // Too deep: cut at the depth limit, still no flag.
    let deep = format!("/{}", vec!["x"; MAX_DEPTH + 5].join("/"));
    let mut m = SiteMap::new();
    let id = m.discover(&o, &deep, &everything()).unwrap();
    assert_eq!(m.depth(id), MAX_DEPTH);
    assert!(!m.is_clipped());
    // Too long: refused whole.
    let long = format!("/{}", "a".repeat(MAX_DISCOVER_PATH));
    assert_eq!(m.discover(&o, &long, &everything()), None);
    // The node budget holds: past it nothing more is added.
    let mut m = SiteMap::new();
    for i in 0..MAX_DISCOVERED_NODES + 10 {
        m.discover(&o, &format!("/{i}"), &everything());
    }
    assert_eq!(m.len(), MAX_DISCOVERED_NODES);
    assert!(!m.is_truncated());
}

/// U8 (`map.md` G2, G3): per-class counts at and below a node, the own
/// rows' methods, and "no status" counted apart.
#[test]
fn status_counts_and_methods_follow_the_rows() {
    let mut post = https(3, "a.test", "/api/cart");
    post.method = "POST".to_owned();
    let mut odd = https(4, "a.test", "/api/cart");
    odd.method = "PROPFIND".to_owned();
    let m = map_of(&[
        with(https(1, "a.test", "/api/cart"), Some(200), None),
        with(https(2, "a.test", "/api/cart"), Some(404), None),
        with(post, Some(500), None),
        with(odd, None, None),
        with(https(5, "a.test", "/api"), Some(302), None),
    ]);
    let origin = Origin::new(Scheme::Https, "a.test", 443);
    let cart = m.locate(&origin, "/api/cart").unwrap();
    let api = m.locate(&origin, "/api").unwrap();
    let stats = &m.node(cart).unwrap().stats;
    assert_eq!(stats.status_counts, [0, 1, 0, 1, 1, 1]);
    let (named, rest) = stats.methods.shown();
    assert_eq!(named, ["GET", "POST"]);
    assert_eq!(rest, 1, "PROPFIND counts as one other");
    let api_stats = &m.node(api).unwrap().stats;
    assert_eq!(api_stats.status_counts, [0, 1, 1, 1, 1, 1]);
    // Methods are the node's own rows only.
    assert_eq!(api_stats.methods.shown().0, ["GET"]);
    let root = m.locate(&origin, "").unwrap();
    assert!(m.node(root).unwrap().stats.methods.is_empty());
}

mod g1_qa;

/// U8 (QA-2208): a path merged over several origins shows the methods of
/// all of them.
#[test]
fn method_sets_union() {
    let mut a = MethodSet::default();
    a.add("GET");
    let mut b = MethodSet::default();
    b.add("POST");
    b.add("BREW");
    let (named, rest) = a.union(b).shown();
    assert_eq!(named, ["GET", "POST"]);
    assert_eq!(rest, 1);
}

/// OPENAPI: `/users/{id}` was in traffic when `/users/42` was.
#[test]
fn a_described_path_is_seen_as_the_request_that_fills_it_in() {
    let o = Origin::new(Scheme::Https, "api.example", 443);
    let mut m = map_of(&[
        https(1, "api.example", "/users/42/orders"),
        https(2, "api.example", "/users/7"),
        https(3, "api.example", "/files/a.json"),
        https(4, "api.example", "/v1"),
    ]);
    let mut seen = |p: &str| {
        let id = m.discover(&o, p, &everything()).unwrap();
        m.seen_as(id).map(|s| m.path(s))
    };
    assert_eq!(seen("/users/{id}").as_deref(), Some("/users/7"));
    assert_eq!(
        seen("/users/{id}/orders").as_deref(),
        Some("/users/42/orders")
    );
    assert_eq!(seen("/files/{name}.json").as_deref(), Some("/files/a.json"));
    assert_eq!(seen("/files/{name}.xml"), None);
    assert_eq!(seen("/{version}").as_deref(), Some("/v1"));
    // `/users/42` itself was never asked for, and a plain path is itself.
    assert_eq!(seen("/users/{id}/orders/{n}"), None);
    assert_eq!(seen("/v1"), None);
}
