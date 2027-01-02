//! Surface tree tests (U8): the rows of mocks 9–12's data, compact folders,
//! unseen rows, the severity badge rule, scope markers, the first open,
//! memory, the filter, the caps, hostile labels, timing at 100k hosts, the
//! snapshots against the mocks' tree, and interaction by key and click.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};

use hexe_core::assets::{
    Host, HostId, Hostname, HostnameSource, ImportId, Proto, Service, ServiceId,
};
use hexe_core::findings::Severity;
use hexe_core::history::{
    EntryTimings, HistoryId, HistoryOutcome, HistorySummary, MimeKind, ToolSource,
};
use hexe_core::net::Scheme;
use hexe_core::scope::{Scope, ScopeRule};
use hexe_core::sitemap::{Origin, ScopeView, SiteMap};
use hexe_core::surface::{DiscoveredNode, FindingOwner, SurfaceExtras};

use super::super::{Target, View};
use super::*;
use crate::action::{Action, TargetCmd};
use crate::app::AppState;
use crate::keymap::Keymap;
use crate::shell::Shell;
use crate::testkit::{assert_screen, App};
use crate::theme::Depth;
use crate::tools::ToolId;

// ---- fixtures ---------------------------------------------------------------

fn at(s: u64) -> std::time::SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_795_000_000 + s)
}

fn summary(
    id: i64,
    host: &str,
    method: &str,
    url: &str,
    status: u16,
    mime: MimeKind,
) -> HistorySummary {
    HistorySummary {
        id: HistoryId(id),
        source: ToolSource::Proxy,
        exchange_id: None,
        started: at(id as u64),
        completed: None,
        timings: EntryTimings::default(),
        client_addr: None,
        scheme: Scheme::Https,
        host: host.to_owned(),
        port: 443,
        method: method.to_owned(),
        url: url.to_owned(),
        http_version: Some("HTTP/1.1".to_owned()),
        status: Some(status),
        request_len: 80,
        response_len: Some(200),
        mime: Some(mime),
        media_type: None,
        title: None,
        has_params: url.contains('?'),
        tls: true,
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

fn host(id: i64, ip: &str, name: &str, source: HostnameSource) -> Host {
    Host {
        id: HostId(id),
        addresses: ip.parse::<IpAddr>().ok().into_iter().collect(),
        mac: None,
        hostnames: vec![Hostname {
            name: name.to_owned(),
            source,
            validated: true,
        }],
        os: Some("Linux 5.0 - 6.2".to_owned()),
        os_accuracy: Some(95),
        os_cpe: Vec::new(),
        state: "up".to_owned(),
        scripts: Vec::new(),
        first_seen: at(0),
        last_seen: at(60),
        last_import: Some(ImportId(1)),
        notes: String::new(),
    }
}

fn service(
    id: i64,
    host: i64,
    port: u16,
    name: &str,
    product: Option<&str>,
    version: Option<&str>,
) -> Service {
    Service {
        source: None,
        id: ServiceId(id),
        host_id: HostId(host),
        proto: Proto::Tcp,
        port,
        state: "open".to_owned(),
        name: Some(name.to_owned()),
        product: product.map(str::to_owned),
        version: version.map(str::to_owned),
        extrainfo: None,
        ostype: None,
        tunnel: None,
        cpe: Vec::new(),
        scripts: Vec::new(),
        first_seen: at(0),
        last_seen: at(60),
        last_import: Some(ImportId(1)),
        seen_in_last_import: true,
    }
}

/// Mock 9's session: `shop.acme.test` (16/1/5/1 of 23), the CDN (12).
fn rows() -> Vec<HistorySummary> {
    let shop = "shop.acme.test";
    let mut out = Vec::new();
    let mut id = 0;
    let mut add = |host: &str, method: &str, url: &str, status: u16, mime: MimeKind| {
        id += 1;
        out.push(summary(id, host, method, url, status, mime));
    };
    use MimeKind::{Css, Html, Image, Json, Script};
    add(shop, "GET", "/", 200, Html);
    add(shop, "GET", "/account", 200, Html);
    add(shop, "GET", "/account", 200, Html);
    add(shop, "GET", "/admin", 403, Html);
    for st in [201, 201, 400, 201] {
        add(shop, "POST", "/api/v1/cart", st, Json);
    }
    add(shop, "GET", "/api/v1/export?fmt=csv&from=1", 500, Json);
    add(shop, "GET", "/api/v1/orders", 200, Json);
    add(shop, "GET", "/api/v1/orders", 200, Json);
    add(shop, "GET", "/api/v1/users/1", 404, Json);
    for m in ["GET", "PUT", "DELETE"] {
        add(shop, m, "/api/v1/users/42", 200, Json);
    }
    add(shop, "GET", "/api/v1/users/9001", 404, Json);
    add(shop, "GET", "/favicon.ico", 404, Image);
    add(shop, "POST", "/login", 302, Html);
    for _ in 0..3 {
        add(shop, "GET", "/search?q=a&sort=x&page=1", 200, Html);
    }
    add(shop, "GET", "/static/app.js", 200, Script);
    add(shop, "GET", "/static/site.css", 200, Css);
    for i in 0..12 {
        add(
            "cdn.acme.test",
            "GET",
            &format!("/assets/x{i}.js"),
            200,
            Script,
        );
    }
    out
}

/// The scope of the fixture: the lab's range and the domain, the CDN
/// excluded.
fn scope() -> Scope {
    Scope::new()
        .include(ScopeRule::host("192.0.2.0/24").unwrap())
        .include(ScopeRule::host("*.acme.test").unwrap())
        .exclude(ScopeRule::host("cdn.acme.test").unwrap())
}

fn extras() -> SurfaceExtras {
    let shop = Origin::new(Scheme::Https, "shop.acme.test", 443);
    SurfaceExtras {
        discovered: vec![
            DiscoveredNode {
                described: Vec::new(),
                origin: shop.clone(),
                path: "/api/v1/debug".to_owned(),
                status: Some(403),
                source: "ffuf".to_owned(),
            },
            DiscoveredNode {
                described: Vec::new(),
                origin: shop,
                path: "/backup".to_owned(),
                status: Some(200),
                source: "ffuf".to_owned(),
            },
        ],
        discovered_capped: false,
        owners: vec![
            FindingOwner::at(Severity::High, "shop.acme.test", 443, "/api/v1/cart"),
            FindingOwner::at(Severity::Medium, "shop.acme.test", 443, "/api/v1/export"),
            FindingOwner {
                severity: Severity::High,
                host: "192.0.2.20".to_owned(),
                port: Some(445),
                path: None,
                method: None,
            },
        ],
        owners_capped: false,
        shares: Vec::new(),
    }
}

/// Mocks 9–12's Target: the map, the scanned hosts, the extras, the lens.
pub(crate) fn mock_target() -> Target {
    let mut t = Target::default();
    let view = ScopeView::new(Arc::new(scope()), true);
    let mut map = SiteMap::new();
    for r in rows() {
        map.insert(&r, &view);
    }
    t.tree.set_map(map);
    t.tree.on_scope(view, None);
    t.services.set_data(
        vec![
            host(1, "192.0.2.10", "shop.acme.test", HostnameSource::Cert),
            host(2, "192.0.2.20", "fs01.corp.acme.test", HostnameSource::Scan),
        ],
        vec![
            service(1, 1, 22, "ssh", Some("OpenSSH"), Some("9.7p1")),
            service(2, 1, 80, "http", Some("nginx"), None),
            service(3, 1, 443, "https", Some("nginx"), Some("1.24.0")),
            service(4, 1, 8080, "http", Some("Jetty"), Some("11")),
            service(5, 2, 445, "smb", Some("Windows Server 2016"), None),
            service(6, 2, 3389, "rdp", None, None),
            service(7, 2, 5985, "winrm", None, None),
        ],
    );
    let x = Arc::new(extras());
    t.surface.set_extras(x.clone());
    t.tree.discover(
        x.discovered
            .iter()
            .map(|d| (d.origin.clone(), d.path.clone())),
    );
    // As if a frame drew the tab: live traffic rebuilds the rows.
    t.drawn = true;
    t.surface_refresh();
    t
}

/// A Target with an empty map built (no engine): the lens draws its
/// `No hosts yet` empty state instead of `Loading the map…`.
pub(crate) fn empty_target() -> Target {
    let mut t = Target::default();
    t.tree.set_map(SiteMap::new());
    t.drawn = true;
    t.surface_refresh();
    t
}

fn labels(t: &Target) -> Vec<String> {
    t.surface
        .rows()
        .iter()
        .map(|r| format!("{}{}", "  ".repeat(usize::from(r.depth)), r.label))
        .collect()
}

fn row<'a>(t: &'a Target, label: &str) -> &'a Row {
    t.surface
        .rows()
        .iter()
        .find(|r| r.label == label)
        .unwrap_or_else(|| panic!("no row {label}: {:?}", labels(t)))
}

fn select(t: &mut Target, label: &str) {
    let i = t
        .surface
        .rows()
        .iter()
        .position(|r| r.label == label)
        .unwrap_or_else(|| panic!("no row {label}"));
    t.surface.select(i);
    t.sync_pins();
}

// ---- the model --------------------------------------------------------------

#[test]
fn the_first_open_matches_mock_9s_tree() {
    let t = mock_target();
    assert_eq!(
        labels(&t),
        [
            "shop.acme.test",
            "  22 ssh",
            "  80 http",
            "  443 https",
            "    /",
            "    /account",
            "    /admin",
            "    /api/v1",
            "      cart",
            "      debug",
            "      export",
            "      orders",
            "      users",
            "        1",
            "        42",
            "        9001",
            "    /backup",
            "    /favicon.ico",
            "    /login",
            "    /search",
            "    /static",
            "  8080 http",
            "fs01.corp.acme.test",
            "  445 smb",
            "  3389 rdp",
            "  5985 winrm",
            "cdn.acme.test",
        ]
    );
    // The first host is selected.
    assert_eq!(t.surface.selected(), Some(0));
}

#[test]
fn rows_carry_mock_9s_counts_details_and_badges() {
    let t = mock_target();
    let shop = row(&t, "shop.acme.test");
    assert_eq!(shop.req, Some(23));
    assert_eq!(shop.bar, Some([16, 1, 5, 1]));
    assert_eq!(shop.detail, "192.0.2.10");
    assert_eq!(shop.mark, Some(Mark::In));
    assert!(shop.sev.is_none(), "expanded: the badge sits on its owners");
    let https = row(&t, "443 https");
    assert_eq!(https.detail, "nginx 1.24.0");
    assert_eq!(https.mark, None, "same scope as its host: no marker");
    assert_eq!(row(&t, "80 http").detail, "nginx · not browsed");
    assert_eq!(row(&t, "8080 http").detail, "Jetty 11 · not browsed");
    let api = row(&t, "/api/v1");
    assert_eq!((api.req, api.bar), (Some(12), Some([8, 0, 3, 1])));
    let cart = row(&t, "cart");
    assert_eq!(cart.detail, "POST");
    assert_eq!(cart.sev, Some(Severity::High));
    assert_eq!(row(&t, "export").detail, "GET  ?fmt ?from");
    assert_eq!(row(&t, "export").sev, Some(Severity::Medium));
    assert_eq!(row(&t, "42").detail, "GET PUT DELETE");
    let debug = row(&t, "debug");
    assert!(debug.unseen);
    assert_eq!(debug.detail, "found by ffuf 403");
    assert_eq!((debug.req, debug.bar, debug.sev), (None, None, None));
    assert_eq!(row(&t, "/backup").detail, "found by ffuf 200");
    let stat = row(&t, "/static");
    assert_eq!(stat.detail, "2 files");
    assert!(
        stat.has_children && !stat.expanded,
        "static folders start closed"
    );
    assert_eq!(row(&t, "/search").detail, "GET  ?page ?q ?sort");
    // The service owns its finding.
    assert_eq!(row(&t, "445 smb").sev, Some(Severity::High));
    // The excluded CDN: `×`, muted, collapsed with its ports inline.
    let cdn = row(&t, "cdn.acme.test");
    assert_eq!(cdn.mark, Some(Mark::Excluded));
    assert!(cdn.muted);
    assert!(!cdn.expanded);
    assert_eq!(cdn.detail, "443 https");
    assert_eq!(cdn.req, Some(12));
}

#[test]
fn a_collapsed_ancestor_shows_its_subtree_worst_and_gives_it_back() {
    let mut t = mock_target();
    select(&mut t, "/api/v1");
    t.command_for_test(TargetCmd::Collapse);
    assert_eq!(row(&t, "/api/v1").sev, Some(Severity::High));
    assert!(t.surface.rows().iter().all(|r| r.label != "cart"));
    t.command_for_test(TargetCmd::Expand);
    assert_eq!(row(&t, "/api/v1").sev, None);
    assert_eq!(row(&t, "cart").sev, Some(Severity::High));
    // A collapsed host shows its ports inline.
    select(&mut t, "fs01.corp.acme.test");
    t.command_for_test(TargetCmd::Collapse);
    let fs = row(&t, "fs01.corp.acme.test");
    assert_eq!(fs.detail, "192.0.2.20  445 smb · 3389 rdp · 5985 winrm");
    assert_eq!(fs.sev, Some(Severity::High));
}

#[test]
fn single_child_chains_fold_and_unfold_when_a_node_earns_a_row() {
    let mut t = mock_target();
    assert!(t.surface.rows().iter().any(|r| r.label == "/api/v1"));
    // A request to `/api` itself unfolds the chain.
    let mut r = summary(500, "shop.acme.test", "GET", "/api", 200, MimeKind::Json);
    r.id = HistoryId(500);
    t.tree.on_added(&r, Instant::now());
    t.surface_refresh();
    assert!(t.surface.rows().iter().any(|r| r.label == "/api"));
    assert!(t.surface.rows().iter().all(|r| r.label != "/api/v1"));
}

#[test]
fn selection_and_expansion_survive_a_rebuild_and_a_filter() {
    let mut t = mock_target();
    select(&mut t, "orders");
    // A rebuilt map (new node ids) keeps the selection by key.
    let view = t.tree.view().clone();
    let mut map = SiteMap::new();
    for r in rows() {
        map.insert(&r, &view);
    }
    t.tree.set_map(map);
    t.surface_refresh();
    assert_eq!(
        t.surface.selected_row().map(|r| r.label.as_str()),
        Some("orders")
    );
    // The filter keeps matches with every row above them.
    t.tree.set_text("delete");
    t.surface_refresh();
    assert_eq!(
        labels(&t),
        [
            "shop.acme.test",
            "  443 https",
            "    /api/v1",
            "      users",
            "        42",
        ]
    );
    // Detail words match too (a method), `name:` keeps services by name.
    t.tree.set_text("name:win");
    t.surface_refresh();
    assert_eq!(labels(&t), ["fs01.corp.acme.test", "  5985 winrm"]);
    t.tree.set_text("");
    t.surface_refresh();
    assert!(labels(&t).len() > 20);
}

#[test]
fn no_marks_without_an_enabled_include_rule() {
    let mut t = mock_target();
    t.tree
        .on_scope(ScopeView::new(Arc::new(Scope::new()), true), None);
    t.surface_refresh();
    assert!(t
        .surface
        .rows()
        .iter()
        .all(|r| r.mark.is_none() && !r.muted));
}

#[test]
fn pins_follow_the_row_kind() {
    let mut t = mock_target();
    select(&mut t, "445 smb");
    assert_eq!(t.view, View::Services);
    assert_eq!(t.services.selection().1.map(|s| s.port), Some(445));
    select(&mut t, "cart");
    assert_eq!(t.view, View::SiteMap);
    let id = t.tree.selected_id().unwrap();
    assert_eq!(t.tree.map().path(id), "/api/v1/cart");
    // QA-2226: a path under a scanned service pins that service (Run ▸).
    assert_eq!(t.services.selection().1.map(|s| s.port), Some(443));
    select(&mut t, "cdn.acme.test");
    let id = t.tree.selected_id().unwrap();
    assert_eq!(t.tree.map().url(id), "https://cdn.acme.test/");
}

/// The Space menu's letters may be shared with classic-only rows only
/// because the Map's Act rows are lens-only and named in one list.
#[test]
fn the_act_rows_are_the_lens_only_list() {
    let t = mock_target();
    // UA2 (MAP-05): the shared sends (`recast`, `ritual`) are the generic
    // Act rows' own, drawn in both shells; the rest are the Map's.
    let shared: Vec<&str> = crate::shell::quick_menu::space_act_rows()
        .iter()
        .map(|(a, _)| a.id())
        .collect();
    let ids: Vec<&str> = t
        .surface_act_rows()
        .iter()
        .map(|(a, _)| a.id())
        .filter(|id| !shared.contains(id))
        .collect();
    assert_eq!(ids, crate::shell::quick_menu::MAP_ACT_IDS);
}

#[test]
fn folders_and_the_tree_are_capped() {
    let view = ScopeView::default();
    let mut map = SiteMap::new();
    for i in 0..(MAX_CHILDREN as i64 + 5) {
        map.insert(
            &summary(
                i + 1,
                "a.test",
                "GET",
                &format!("/d/f{i}"),
                200,
                MimeKind::Html,
            ),
            &view,
        );
    }
    let mut t = Target::default();
    t.tree.set_map(map);
    t.surface_refresh();
    // Open the host, the service and the folder.
    t.command_for_test(TargetCmd::ExpandAll);
    let last = t.surface.rows().last().unwrap();
    assert_eq!(last.kind, RowKind::More(5));
}

#[test]
fn hostile_labels_are_escaped_and_cut() {
    let view = ScopeView::default();
    let mut map = SiteMap::new();
    let long = "x".repeat(1000);
    map.insert(
        &summary(
            1,
            "a.test",
            "GET",
            "/\u{202e}evil\u{0007}/ok",
            200,
            MimeKind::Html,
        ),
        &view,
    );
    map.insert(
        &summary(2, "a.test", "GET", &format!("/{long}"), 200, MimeKind::Html),
        &view,
    );
    let mut t = Target::default();
    t.tree.set_map(map);
    t.surface_refresh();
    t.command_for_test(TargetCmd::ExpandAll);
    for r in t.surface.rows() {
        assert!(
            !r.label.chars().any(|c| c.is_control() || c == '\u{202e}'),
            "{:?}",
            r.label
        );
        assert!(r.label.chars().count() <= 400, "{}", r.label.len());
    }
    // Drawing it never panics, at the narrowest size too.
    for (w, h) in [(60, 16), (80, 24), (200, 60)] {
        let mut a = lens_app(t_clone_hostile(), w, h);
        a.settle();
        assert!(!a.screen().contains('\u{202e}'));
    }
}

fn t_clone_hostile() -> Target {
    let view = ScopeView::default();
    let mut map = SiteMap::new();
    map.insert(
        &summary(
            1,
            "a.test",
            "GET",
            "/\u{202e}evil\u{0007}/ok",
            200,
            MimeKind::Html,
        ),
        &view,
    );
    map.insert(
        &summary(
            2,
            "a.test",
            "GET",
            &format!("/{}", "y".repeat(1000)),
            200,
            MimeKind::Html,
        ),
        &view,
    );
    let mut t = Target::default();
    t.tree.set_map(map);
    t
}

/// 100k traffic hosts: the join and one refresh stay fast and the rows
/// stop at the cap with the `Map full` row.
#[test]
fn a_hundred_thousand_hosts_refresh_in_bounded_time() {
    let view = ScopeView::default();
    let mut map = SiteMap::new();
    for i in 0..100_000i64 {
        map.insert(
            &summary(
                i + 1,
                &format!("h{i}.test"),
                "GET",
                "/",
                200,
                MimeKind::Html,
            ),
            &view,
        );
    }
    let mut t = Target::default();
    t.tree.set_map(map);
    let start = crate::testkit::cpu::Work::start();
    t.surface_refresh();
    let took = start.cpu();
    assert_eq!(t.surface.host_count(), hexe_core::surface::MAX_HOSTS);
    assert!(t.surface.rows().len() <= MAX_ROWS + 1);
    assert_eq!(
        t.surface.rows().last().map(|r| r.kind),
        Some(RowKind::More(0)),
        "the flattened tree's cap row"
    );
    assert!(took < Duration::from_secs(10), "{took:?}");
    // A live insert's refresh reuses the join.
    let start = crate::testkit::cpu::Work::start();
    t.surface_refresh();
    assert!(start.cpu() < Duration::from_secs(5));
}

/// Live rows are coalesced: a burst of inserts is one rebuild after
/// [`ROWS_DEBOUNCE`], never one per row; findings changes are one extras
/// read after [`FINDINGS_DEBOUNCE`].
#[test]
fn live_inserts_and_findings_changes_are_coalesced() {
    use super::super::tests::{Call, Fake};
    use crate::engine::EngineNotice;
    let api = Fake::default();
    let mut t = mock_target();
    // As after a cheap build: the one just now may have been slow (a busy
    // machine), and a costly build stretches the debounce, which has its own
    // test (`a_costly_rebuild_stretches_the_live_debounce`).
    t.surface.last_cost = Duration::ZERO;
    let now = Instant::now();
    let mut cx = crate::tools::ToolCx::at(None, now);
    // The lens asks for the extras once.
    t.surface.want_extras(Some(&api));
    t.surface.want_extras(Some(&api));
    let asked = |api: &Fake| {
        api.calls()
            .iter()
            .filter(|c| **c == Call::SurfaceExtras)
            .count()
    };
    assert_eq!(asked(&api), 1);
    let before = row(&t, "shop.acme.test").req;
    for i in 0..50 {
        let s = summary(
            1000 + i,
            "shop.acme.test",
            "GET",
            "/account",
            200,
            MimeKind::Html,
        );
        t.on_notice(
            &EngineNotice::HistoryAdded {
                summary: Box::new(s),
                total: 100,
            },
            Some(&api),
            &mut cx,
        );
    }
    assert_eq!(
        row(&t, "shop.acme.test").req,
        before,
        "no rebuild per insert"
    );
    assert!(t.surface.deadline().is_some());
    t.surface_tick(
        now + ROWS_DEBOUNCE + Duration::from_millis(1),
        Some(&api),
        None,
    );
    assert_eq!(row(&t, "shop.acme.test").req, before.map(|n| n + 50));
    // Three findings changes, one read.
    for _ in 0..3 {
        t.surface.findings_changed(now);
    }
    t.surface_tick(now + Duration::from_millis(100), Some(&api), None);
    assert_eq!(asked(&api), 1, "not before the debounce");
    // The first read is still in flight: the second waits for it.
    t.surface.set_extras(Arc::new(extras()));
    t.surface_tick(
        now + FINDINGS_DEBOUNCE + Duration::from_millis(1),
        Some(&api),
        None,
    );
    assert_eq!(asked(&api), 2);
}

// ---- snapshots and interaction -------------------------------------------------

fn lens_state() -> AppState {
    let mut s = match Keymap::defaults() {
        Ok(k) => AppState::new(k),
        Err(e) => panic!("{e}"),
    };
    s.theme_inputs.shell = Shell::Lens;
    s.theme = s.theme.with_shell(Shell::Lens);
    s
}

fn lens_app(t: Target, w: u16, h: u16) -> App {
    let mut s = lens_state();
    s.tools[ToolId::Target.index()] = Box::new(t);
    let mut a = App::with_state(s, w, h);
    a.act(Action::SelectTab(ToolId::Target.tab()));
    a.settle();
    a
}

/// Mock 11/9/10's selection: `cart` (the tree has focus).
fn mock_on_cart() -> Target {
    let mut t = mock_target();
    select(&mut t, "cart");
    t
}

#[test]
fn snapshots_at_the_mock_sizes() {
    for (w, h) in [(80, 24), (120, 40), (160, 45)] {
        let a = lens_app(mock_on_cart(), w, h);
        assert_screen!(a, "map_surface");
    }
    // 60x16 and 200x60, the check sizes.
    for (w, h) in [(60, 16), (200, 60)] {
        let a = lens_app(mock_on_cart(), w, h);
        assert_screen!(a, "map_surface");
    }
}

#[test]
fn snapshots_in_sixteen_colours_and_none() {
    for (w, h) in [(80, 24), (120, 40), (160, 45)] {
        let mut a = lens_app(mock_on_cart(), w, h);
        insta::assert_snapshot!(format!("map_surface_{w}x{h}_c16"), a.styled_at(Depth::C16));
        insta::assert_snapshot!(
            format!("map_surface_{w}x{h}_none"),
            a.styled_at(Depth::None)
        );
    }
    let mut a = lens_app(mock_on_cart(), 120, 40);
    insta::assert_snapshot!("map_surface_120x40_styled", a.styled());
}

/// Mock 12: 80×24, the peek on `445 smb`.
#[test]
fn the_peek_under_eighty_columns() {
    let mut t = mock_target();
    select(&mut t, "445 smb");
    let mut a = lens_app(t, 80, 24);
    a.keys("v");
    a.settle();
    assert_screen!(a, "map_surface_peek_smb");
    // The peek's way out is kept in the status line.
    assert!(a.screen().contains("close peek"), "{}", a.screen());
    a.keys("v");
    a.settle();
    assert!(!a.screen().contains("close peek"));
}

#[test]
fn keys_move_expand_collapse_and_open_the_card() {
    let mut a = lens_app(mock_on_cart(), 120, 40);
    assert_eq!(a.chain().first(), Some(&crate::keymap::Context::MapTree));
    // Left goes to the parent, then collapses it.
    a.keys("left");
    a.keys("left");
    a.settle();
    assert!(!a.screen().contains(" cart "), "{}", a.screen());
    a.keys("right");
    a.settle();
    assert!(a.screen().contains("cart"), "{}", a.screen());
    // Enter opens: the card takes focus (from 100 cells).
    a.keys("down enter");
    a.settle();
    assert_eq!(a.chain().first(), Some(&crate::keymap::Context::MapCard));
    a.keys("esc");
    a.settle();
    assert_eq!(a.chain().first(), Some(&crate::keymap::Context::MapTree));
}

#[test]
fn under_a_hundred_columns_enter_opens_the_whole_card() {
    let mut a = lens_app(mock_on_cart(), 80, 24);
    a.keys("enter");
    a.settle();
    assert!(a.screen().contains("endpoint"), "{}", a.screen());
    assert!(a.screen().contains("Card › cart"), "{}", a.screen());
    a.keys("esc");
    a.settle();
    assert!(a.screen().contains("• visited"), "{}", a.screen());
}

#[test]
fn clicks_select_the_arrow_toggles_and_a_double_click_toggles() {
    let mut a = lens_app(mock_on_cart(), 120, 40);
    // Click `orders`.
    let (x, y) = a.find_text("orders");
    a.click(x, y);
    a.settle();
    assert!(a.screen().contains("Map › ") || a.screen().contains("orders"));
    // The arrow of `users` collapses it.
    let (ux, uy) = a.find_text("▼ users");
    a.click(ux, uy);
    a.settle();
    assert!(!a.screen().contains("9001"), "{}", a.screen());
    // A double click on the row opens it again (and keeps the tree's
    // focus: it toggles, it does not open).
    let (ux, uy) = a.find_text("▶ users");
    a.dbl(ux + 2, uy);
    a.settle();
    assert!(a.screen().contains("9001"), "{}", a.screen());
    assert_eq!(a.chain().first(), Some(&crate::keymap::Context::MapTree));
}

#[test]
fn show_in_traffic_narrows_the_logger_to_the_path() {
    let mut a = lens_app(mock_on_cart(), 120, 40);
    a.keys("t");
    a.settle();
    assert_eq!(a.active(), ToolId::Logger, "{}", a.screen());
    assert!(
        // The menu marks (UX-01-01) leave the filter text `path:…` at 120.
        a.screen().contains("host:shop.acme.test port:443 path:"),
        "{}",
        a.screen()
    );
}

#[test]
fn the_minimap_marks_findings_and_scrolls_on_click() {
    let mut a = lens_app(mock_on_cart(), 80, 16);
    // A clipped tree draws the minimap in the last column.
    // It is the tree's scroll bar (playtest A3).
    let target = a.find(|t| t.scroll_bar().is_some());
    a.click(target.0, target.1 + 6);
    a.settle();
    assert!(a.screen().contains("▀"), "{}", a.screen());
}

// ---- QA review (U8): cost probes and regressions ------------------------------

/// Probes for large stores (`--ignored --nocapture`, best in `--release`):
/// they print the CPU time of the UI-thread refreshes the review measured.
mod qa_perf {
    use super::*;
    use crate::testkit::cpu::Work;

    pub(super) fn asset_hosts(n: i64) -> (Vec<Host>, Vec<Service>) {
        let mut hs = Vec::new();
        let mut ss = Vec::new();
        for i in 0..n {
            let ip = format!("10.{}.{}.{}", (i >> 16) & 255, (i >> 8) & 255, i & 255);
            let h = host(i + 1, &ip, &format!("h{i}.corp.test"), HostnameSource::Scan);
            hs.push(h);
            ss.push(service(i + 1, i + 1, 80, "http", Some("nginx"), None));
        }
        (hs, ss)
    }

    #[test]
    #[ignore]
    fn qa_measure_assets_100k() {
        let (hs, ss) = asset_hosts(100_000);
        let mut t = Target::default();
        t.tree.set_map(SiteMap::new());
        let sc = Scope::new()
            .include(ScopeRule::host("10.0.0.0/8").unwrap())
            .include(ScopeRule::host("*.corp.test").unwrap());
        t.tree.on_scope(ScopeView::new(Arc::new(sc), true), None);
        t.services.set_data(hs, ss);
        let w = Work::start();
        t.surface_refresh();
        eprintln!("assets100k first refresh cpu {:?}", w.cpu());
        let w = Work::start();
        t.surface_refresh();
        eprintln!("assets100k rebuild cpu {:?}", w.cpu());
    }

    pub(super) fn paths_target(rows: i64, leaves: i64) -> Target {
        let view = ScopeView::default();
        let mut map = SiteMap::new();
        for i in 0..rows {
            let l = i % leaves;
            let url = format!("/a{}/b{}/c{}", l % 50, l % 1000, l);
            map.insert(
                &summary(i + 1, "big.test", "GET", &url, 200, MimeKind::Html),
                &view,
            );
        }
        let mut t = Target::default();
        t.tree.set_map(map);
        t
    }

    #[test]
    #[ignore]
    fn qa_measure_paths_50k() {
        let w = Work::start();
        let mut t = paths_target(100_000, 50_000);
        eprintln!("build map cpu {:?}", w.cpu());
        let w = Work::start();
        t.surface_refresh();
        eprintln!(
            "paths first refresh cpu {:?} rows {}",
            w.cpu(),
            t.surface.rows().len()
        );
        let w = Work::start();
        t.command_for_test(TargetCmd::ExpandAll);
        eprintln!(
            "expand_all cpu {:?} rows {}",
            w.cpu(),
            t.surface.rows().len()
        );
        let w = Work::start();
        t.surface_refresh();
        eprintln!("rebuild expanded cpu {:?}", w.cpu());
        for q in ["c", "c1", "c12", "c123"] {
            let w = Work::start();
            t.tree.set_text(q);
            eprintln!("  classic tree set_text {q} cpu {:?}", w.cpu());
            let w = Work::start();
            t.surface_refresh();
            eprintln!(
                "  surface refresh {q} cpu {:?} rows {}",
                w.cpu(),
                t.surface.rows().len()
            );
        }
        // Live traffic: 50 rows (100 ms at 500 rows/s), then the tick.
        t.tree.set_text("");
        t.surface_refresh();
        let now = Instant::now();
        let w = Work::start();
        for i in 0..50 {
            let s = summary(
                900_000 + i,
                "big.test",
                "GET",
                &format!("/a1/b1/live{i}"),
                200,
                MimeKind::Html,
            );
            t.tree.on_added(&s, now);
        }
        eprintln!("  50 inserts cpu {:?}", w.cpu());
        let w = Work::start();
        t.tree.tick(now + ROWS_DEBOUNCE + Duration::from_millis(1));
        eprintln!("  classic tree tick cpu {:?}", w.cpu());
        let w = Work::start();
        t.surface_refresh();
        eprintln!("  surface rebuild after inserts cpu {:?}", w.cpu());
    }

    #[test]
    #[ignore]
    fn qa_measure_extras_100k_discovered() {
        let mut t = paths_target(1_000, 1_000);
        t.surface_refresh();
        let o = Origin::new(Scheme::Https, "big.test", 443);
        let x = SurfaceExtras {
            discovered: (0..100_000)
                .map(|i| DiscoveredNode {
                    described: Vec::new(),
                    origin: o.clone(),
                    path: format!("/found/d{}/f{i}", i % 100),
                    status: Some(200),
                    source: "ffuf".to_owned(),
                })
                .collect(),
            discovered_capped: false,
            owners: (0..5_000)
                .map(|i| {
                    FindingOwner::at(
                        Severity::Low,
                        "big.test",
                        443,
                        &format!("/a{}/b{}", i % 50, i),
                    )
                })
                .collect(),
            owners_capped: false,
            shares: Vec::new(),
        };
        let x = Arc::new(x);
        let w = Work::start();
        t.surface.pending = Some(7);
        let found = t.surface.on_extras(7, &Ok(x)).unwrap();
        eprintln!("on_extras cpu {:?}", w.cpu());
        let w = Work::start();
        if let Some(x) = found {
            t.tree.discover_found(x, None);
        }
        eprintln!("tree.discover 100k cpu {:?}", w.cpu());
        let w = Work::start();
        t.surface_refresh();
        eprintln!("surface rejoin+rebuild cpu {:?}", w.cpu());
    }
}

fn reqs_toasts(reqs: &[crate::tools::AppRequest]) -> Vec<String> {
    reqs.iter()
        .filter_map(|r| match r {
            crate::tools::AppRequest::Toast(t, _) => Some(t.clone()),
            _ => None,
        })
        .collect()
}

/// QA-2200: the tools' scope reading of a host looked its asset row up by a
/// linear scan in every rebuild (O(hosts²): 5.7 s of CPU a rebuild at 100k
/// scanned hosts in a debug build, 33 s for the first open). The marks are
/// now cached per join and scope generation, the asset row found by id.
/// Counted, not timed (QA-3005: a CPU budget failed under load): the first
/// open reads each host's scope once, a rebuild reads none, a scope change
/// reads each once again.
#[test]
fn many_scanned_hosts_in_scope_rebuild_in_linear_time() {
    use super::scope_reads;
    const HOSTS: usize = 30_000;
    let (hs, ss) = qa_perf::asset_hosts(HOSTS as i64);
    let mut t = Target::default();
    t.tree.set_map(SiteMap::new());
    let sc = Scope::new()
        .include(ScopeRule::host("10.0.0.0/8").unwrap())
        .include(ScopeRule::host("*.corp.test").unwrap());
    t.tree.on_scope(ScopeView::new(Arc::new(sc), true), None);
    t.services.set_data(hs, ss);
    let before = scope_reads();
    t.surface_refresh();
    let first = scope_reads() - before;
    let before = scope_reads();
    t.surface_refresh();
    let again = scope_reads() - before;
    assert_eq!(first, HOSTS, "the first open reads each host once");
    assert_eq!(again, 0, "a rebuild reads the cached marks");
    assert_eq!(
        t.surface.rows().first().and_then(|r| r.mark),
        Some(Mark::In)
    );
    // A scope change reads the marks again, each host once.
    let sc = Scope::new().include(ScopeRule::host("192.0.2.0/24").unwrap());
    t.tree.on_scope(ScopeView::new(Arc::new(sc), true), None);
    let before = scope_reads();
    t.surface_refresh();
    assert_eq!(scope_reads() - before, HOSTS, "a scope change reads again");
    let first = t.surface.rows().first().unwrap();
    assert!(first.muted && first.mark.is_none(), "{first:?}");
}

/// QA-2201 (mitigation): live traffic waits longer for its rows when the
/// last rebuild was costly, so a large tree does not keep the UI thread
/// busy every 100 ms; a cheap tree keeps the 100 ms debounce.
#[test]
fn a_costly_rebuild_stretches_the_live_debounce() {
    let mut t = mock_target();
    let now = Instant::now();
    t.surface.last_cost = Duration::from_millis(1);
    t.surface.touch(now);
    assert_eq!(t.surface.deadline(), Some(now + ROWS_DEBOUNCE));
    t.surface.due = None;
    t.surface.last_cost = Duration::from_millis(60);
    t.surface.touch(now);
    assert_eq!(t.surface.deadline(), Some(now + Duration::from_millis(240)));
    t.surface.due = None;
    t.surface.last_cost = Duration::from_secs(3);
    t.surface.touch(now);
    assert_eq!(t.surface.deadline(), Some(now + ROWS_DEBOUNCE_MAX));
}

/// QA-2203: the first open expands in-scope hosts only while the tree stays
/// under `SEED_ROWS` (it expanded every in-scope host of a large scan).
#[test]
fn the_first_open_stays_under_sixty_rows_with_many_in_scope_hosts() {
    let (hs, ss) = qa_perf::asset_hosts(40);
    let mut t = Target::default();
    t.tree.set_map(SiteMap::new());
    let sc = Scope::new()
        .include(ScopeRule::host("10.0.0.0/8").unwrap())
        .include(ScopeRule::host("*.corp.test").unwrap());
    t.tree.on_scope(ScopeView::new(Arc::new(sc), true), None);
    t.services.set_data(hs, ss);
    t.surface_refresh();
    let n = t.surface.rows().len();
    assert!(n < SEED_ROWS, "{n} rows");
    assert!(
        t.surface.rows().iter().any(|r| r.expanded),
        "the first host opens"
    );
}

/// QA-2204: `/` stands for the root's own rows, so Show in Traffic narrows
/// to `path:/`, not to the whole origin (its `Req` would not match).
#[test]
fn show_in_traffic_on_the_root_row_narrows_to_the_root() {
    let mut t = mock_target();
    select(&mut t, "/");
    let mut cx = crate::tools::ToolCx::default();
    t.command(TargetCmd::MapShowInTraffic, None, &mut cx);
    let reqs = cx.take_requests();
    let text = reqs
        .iter()
        .find_map(|r| match r {
            crate::tools::AppRequest::ShowLoggerFilter(t) => Some(t.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{:?}", reqs_toasts(&reqs)));
    assert_eq!(text, "host:shop.acme.test port:443 path:/");
}

/// QA-2206: a `Run ▸` row is an index into the rows of the service its
/// menu was built for; once the tree moved the selection to another
/// service under the open menu it must not fire there.
#[test]
fn a_run_row_from_a_stale_menu_never_fires_at_another_service() {
    let mut t = mock_target();
    select(&mut t, "445 smb");
    t.menu_refresh(None);
    // The tree rebuilt under the menu and the selection is another host's
    // service now.
    select(&mut t, "22 ssh");
    let mut cx = crate::tools::ToolCx::default();
    t.command(TargetCmd::RunEntry(0), None, &mut cx);
    let toasts = reqs_toasts(&cx.take_requests());
    assert!(
        toasts.iter().any(|m| m.contains("selection changed")),
        "{toasts:?}"
    );
    // The menu's own service still reaches the ordinary path.
    select(&mut t, "445 smb");
    let mut cx = crate::tools::ToolCx::default();
    t.command(TargetCmd::RunEntry(0), None, &mut cx);
    let toasts = reqs_toasts(&cx.take_requests());
    assert!(
        !toasts.iter().any(|m| m.contains("selection changed")),
        "{toasts:?}"
    );
}

mod api_import;
mod bx3;
mod bx6;
mod card;
mod card_wake;
mod card_world;
mod cert_names;
mod e2;
mod groups;
mod methods;
mod offthread;
mod remove;
mod remove_form;
mod shares;
mod st0d;
mod u8_qa;
mod ua1;
mod ua2;

#[test]
#[ignore]
fn qa_measure_expand_vs_expand_all() {
    use crate::testkit::cpu::Work;
    let mut t = qa_perf::paths_target(20_000, 5_000);
    t.surface_refresh();
    t.command_for_test(TargetCmd::CollapseAll);
    for _ in 0..3 {
        let w = Work::start();
        t.command_for_test(TargetCmd::Expand);
        eprintln!("expand cpu {:?} rows {}", w.cpu(), t.surface.rows().len());
        t.command_for_test(TargetCmd::Collapse);
        let w = Work::start();
        t.command_for_test(TargetCmd::ExpandAll);
        eprintln!(
            "expand_all cpu {:?} rows {}",
            w.cpu(),
            t.surface.rows().len()
        );
        t.command_for_test(TargetCmd::CollapseAll);
    }
}

/// F-KB-04 (ux-loop iter 2): the last rule removed while the Scope view
/// shows rebuilds the surface once it shows again; the host card then says
/// `not in scope` and the `in scope` chip goes (nothing for it to keep).
#[test]
fn removing_the_last_rule_drops_in_scope_from_the_map() {
    use super::super::tests::Fake;
    use crate::engine::EngineNotice;
    let api = Fake::default();
    let mut t = mock_target();
    let now = Instant::now();
    let mut cx = crate::tools::ToolCx::at(None, now);
    t.view = View::Scope;
    t.surface.due = None;
    // The Fake's scope is empty: the last rule went.
    t.on_notice(&EngineNotice::ScopeChanged, Some(&api), &mut cx);
    assert!(t.surface.deadline().is_some(), "rebuilt once shown");
    t.view = View::SiteMap;
    t.surface_tick(now + Duration::from_millis(1), None, None);
    let host = t
        .surface
        .rows()
        .iter()
        .position(|r| r.host)
        .unwrap_or_else(|| panic!("no host row"));
    t.surface.select(host);
    let card =
        crate::tools::target::surface_render::card_of(&t).unwrap_or_else(|| panic!("no card"));
    assert_eq!(card.scope, Some("not in scope"));
}
