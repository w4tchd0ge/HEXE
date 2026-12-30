//! U8 real-app test fixes (QA-2220..2229): an import reads the discovered
//! URLs again, "requests under" opens what it counts, merged paths sort as
//! one list, details keep their useful part, `r` says what is missing, the
//! root's pivot has a name, the service scope dot follows the tools.

use crate::tools::Sources as _;
use hexe_core::assets::{BatchOutcome, FileOutcome, ImportFormat};
use hexe_core::graph::{Count, HistoryFilter, NodeId, Pivot, PivotAction, PivotGroup};

use super::super::super::tests::{Call, Fake};
use super::*;
use crate::engine::assets::AssetsReply;
use crate::engine::EngineNotice;
use crate::tools::{AppRequest, ToolCx, ToolView};

fn shop() -> Origin {
    Origin::new(Scheme::Https, "shop.acme.test", 443)
}

/// QA-2220: an ffuf report import asks for the discovered endpoints again
/// (through the same off-thread read), and its URLs show as unseen rows
/// without a restart; a change while a read runs asks once more after it.
#[test]
fn an_ffuf_import_shows_its_unseen_rows_at_once() {
    let api = Fake::default();
    let mut t = mock_target();
    assert!(t.surface_on());
    let mut rec = crate::tools::target::services::fixture::imports().remove(0);
    rec.format = ImportFormat::FfufJson;
    rec.file_name = "ffuf.json".into();
    t.services.importing.push(9_000);
    let mut cx = ToolCx::default();
    t.on_notice(
        &EngineNotice::Assets {
            request: 9_000,
            result: Ok(AssetsReply::Imported(Box::new(BatchOutcome {
                files: vec![FileOutcome::Imported(rec)],
            }))),
        },
        Some(&api),
        &mut cx,
    );
    assert!(
        api.calls().contains(&Call::SurfaceExtras),
        "{:?}",
        api.calls()
    );
    let first = t.surface.pending.unwrap();
    // A job finishing while that read runs: asked again once it lands.
    t.surface.extras_stale();
    let mut x = extras();
    x.discovered.push(DiscoveredNode {
        described: Vec::new(),
        origin: shop(),
        path: "/hidden".to_owned(),
        status: Some(403),
        source: "ffuf import".to_owned(),
    });
    let before = api.calls().len();
    t.on_notice(
        &EngineNotice::Surface {
            request: first,
            result: Ok(Arc::new(x)),
        },
        Some(&api),
        &mut cx,
    );
    let hidden = row(&t, "/hidden");
    assert!(hidden.unseen);
    assert_eq!(hidden.detail, "found by ffuf import 403");
    assert_eq!(
        api.calls()[before..]
            .iter()
            .filter(|c| **c == Call::SurfaceExtras)
            .count(),
        1,
        "the change during the read asks once more"
    );
    // While the Map is hidden, a finished job only marks them stale; the
    // next show asks.
    let shown = t.view;
    t.view = View::Scope;
    t.surface.pending = None;
    t.on_notice(
        &EngineNotice::JobImported {
            id: hexe_core::jobs::JobId(1),
            result: Err("x".into()),
        },
        Some(&api),
        &mut cx,
    );
    t.view = shown;
    let before = api.calls().len();
    t.surface.want_extras(Some(&api));
    assert_eq!(api.calls().get(before), Some(&Call::SurfaceExtras));
}

/// QA-2222: the pivot "requests under <path>" opens exactly what Show in
/// Traffic opens (one builder), every traffic name included, and with
/// several names its count is the row's.
#[test]
fn requests_under_a_path_opens_what_show_in_traffic_opens() {
    let mut t = mock_target();
    let view = ScopeView::new(Arc::new(scope()), true);
    let mut map = (*t.tree.map_arc()).clone();
    for i in 0..3 {
        map.insert(
            &summary(
                500 + i,
                "192.0.2.10",
                "GET",
                "/account",
                200,
                MimeKind::Html,
            ),
            &view,
        );
    }
    t.tree.set_map(map);
    t.surface_refresh();
    select(&mut t, "/account");
    let node = t.graph_node().unwrap();
    // What the engine derives for the node's own origin.
    let derived =
        HistoryFilter::requests_under(&["192.0.2.10".to_owned()], Some(443), Some("/account"));
    let mut pivots = vec![Pivot::counted(
        PivotGroup::Related,
        "→ requests under /account",
        PivotAction::FilterHistory(derived),
        Count::Exact(3),
    )];
    t.adjust_pivots(&node, &mut pivots);
    let mut cx = ToolCx::default();
    t.command(TargetCmd::MapShowInTraffic, None, &mut cx);
    let shown = cx
        .take_requests()
        .into_iter()
        .find_map(|r| match r {
            AppRequest::ShowLoggerFilter(t) => Some(t),
            _ => None,
        })
        .unwrap();
    let PivotAction::FilterHistory(f) = &pivots[0].action else {
        panic!()
    };
    assert_eq!(f.logger_text(), shown);
    assert_eq!(
        shown,
        "host:192.0.2.10,shop.acme.test port:443 path:/account"
    );
    let req = row(&t, "/account").req.unwrap();
    assert_eq!(pivots[0].count, Some(Count::Exact(req as usize)));
    // Another node's pivots are left alone.
    let mut other = pivots.clone();
    t.adjust_pivots(
        &hexe_core::graph::view::EntityRef::from_node(NodeId::Host("x".into())),
        &mut other,
    );
    assert_eq!(other, pivots);
}

/// QA-2227: the root row's node is `/`, so its pivot menu has a name.
#[test]
fn the_root_rows_node_is_slash() {
    let mut t = mock_target();
    select(&mut t, "/");
    assert_eq!(
        t.graph_node().and_then(|e| e.to_node()),
        Some(NodeId::Endpoint {
            origin: "https://shop.acme.test".into(),
            path: "/".into(),
        })
    );
}

/// QA-2224: the paths of two origins on one port are one sorted list.
#[test]
fn merged_paths_sort_as_one_list() {
    let mut t = mock_target();
    let view = ScopeView::new(Arc::new(scope()), true);
    let mut map = (*t.tree.map_arc()).clone();
    map.insert(
        &summary(600, "192.0.2.10", "GET", "/bbb", 200, MimeKind::Html),
        &view,
    );
    t.tree.set_map(map);
    t.surface_refresh();
    let l = labels(&t);
    let at = |s: &str| l.iter().position(|x| x.trim() == s).unwrap();
    assert!(
        at("/backup") < at("/bbb") && at("/bbb") < at("/favicon.ico"),
        "{l:?}"
    );
    assert!(at("/account") < at("/admin"), "{l:?}");
}

/// QA-2225: an unseen row keeps its status (its block cells are free) and
/// a `filtered` service keeps its note, cutting the detail before it.
#[test]
fn details_keep_the_status_and_the_filtered_note() {
    let mut t = mock_target();
    let mut x = extras();
    for d in &mut x.discovered {
        d.source = "ffuf import".to_owned();
    }
    t.surface.set_extras(Arc::new(x));
    let mut f = service(8, 2, 8443, "https", None, None);
    f.state = "filtered".to_owned();
    t.services.set_data(
        vec![
            host(1, "192.0.2.10", "shop.acme.test", HostnameSource::Cert),
            host(2, "192.0.2.20", "fs01.corp.acme.test", HostnameSource::Scan),
        ],
        vec![
            service(1, 1, 22, "ssh", Some("OpenSSH"), Some("9.7p1")),
            service(3, 1, 443, "https", Some("nginx"), Some("1.24.0")),
            service(5, 2, 445, "smb", Some("Windows Server 2016"), None),
            f,
        ],
    );
    t.surface_refresh();
    // One column (under 100 cells): every host's rows, at full width.
    let a = lens_app(t, 90, 40);
    let screen = a.screen();
    let line = |s: &str| {
        screen
            .lines()
            .find(|l| l.contains(s))
            .unwrap_or_else(|| panic!("{s}:\n{screen}"))
            .to_owned()
    };
    assert!(
        line("/backup").contains("found by ffuf import 200"),
        "{screen}"
    );
    let filtered = line("https 8443");
    assert!(filtered.contains("· filtered"), "{filtered}");
}

/// QA-2226: `r` on a path under a scanned service opens that service's
/// Run ▸; on a traffic-only row it says Run needs a scanned service, and
/// the hint is not offered there.
#[test]
fn run_on_a_path_acts_on_its_service_and_says_what_is_missing() {
    let mut t = mock_target();
    select(&mut t, "cart");
    let mut cx = ToolCx::default();
    t.command(TargetCmd::RunAction, None, &mut cx);
    let reqs = cx.take_requests();
    assert!(
        reqs.iter().any(|r| matches!(r, AppRequest::OpenOverlay(_))),
        "{:?}",
        reqs_toasts(&reqs)
    );
    assert!(t
        .hints()
        .iter()
        .any(|h| h.action == Action::Target(TargetCmd::RunAction)));
    select(&mut t, "cdn.acme.test");
    let mut cx = ToolCx::default();
    t.command(TargetCmd::RunAction, None, &mut cx);
    let toasts = reqs_toasts(&cx.take_requests());
    assert_eq!(
        toasts,
        ["Run needs a scanned service · scan or import this host first"]
    );
    assert!(!toasts[0].contains("Target › Services"));
    assert!(!t
        .hints()
        .iter()
        .any(|h| h.action == Action::Target(TargetCmd::RunAction)));
}

/// QA-2229 (decision 2): a service reads the tools' scope, which is its
/// host's; an include on `/foo` puts the host and so its service in, and
/// only the out-of-scope path differs (muted, no glyph).
#[test]
fn a_service_reads_its_hosts_tool_scope() {
    let mut t = Target::default();
    let sc = Scope::new().include(
        ScopeRule::host("127.0.0.2")
            .unwrap()
            .with_path("/foo")
            .unwrap(),
    );
    let view = ScopeView::new(Arc::new(sc), true);
    let mut map = SiteMap::new();
    for (i, p) in ["/foo", "/foo/bar", "/qux"].into_iter().enumerate() {
        let mut r = summary(i as i64 + 1, "127.0.0.2", "GET", p, 200, MimeKind::Html);
        r.scheme = Scheme::Http;
        r.port = 18081;
        map.insert(&r, &view);
    }
    t.tree.set_map(map);
    t.tree.on_scope(view, None);
    t.surface_refresh();
    assert_eq!(row(&t, "127.0.0.2").mark, Some(Mark::In));
    assert_eq!(row(&t, "18081 http").mark, None, "same as its host");
    assert_eq!(row(&t, "/foo").mark, None);
    let qux = row(&t, "/qux");
    assert!(
        qux.muted && qux.mark.and_then(|m| m.glyph(false)).is_none(),
        "{qux:?}"
    );
}
