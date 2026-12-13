//! Entity-graph UI (M9b): the pivot popup leading a context menu, pivot
//! dispatch (navigate / filter / send), the Target › Graph view with a focused
//! node and its typed neighbours, and the reverse-enrichment panel. Driven
//! through the real engine (graph queries run off the UI thread).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::tools::tab::TabId;
use std::time::Duration;

use hexe_core::graph::{HistoryFilter, NodeId, PivotAction};
use hexe_core::history::{NewEntry, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target as NetTarget};

use super::*;

/// A request with a `Cookie` carrying a JWT (for the enrichment test).
fn entry_with_cookie(host: &str, path: &str, cookie: &str) -> NewEntry {
    let req = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nCookie: {cookie}\r\n\r\n");
    NewEntry::new(
        ToolSource::Proxy,
        NetTarget::new(Scheme::Https, host, 443),
        HttpMessage::request(req.into_bytes()),
        Some(HttpMessage::response(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n<p>".to_vec(),
        )),
    )
}

/// The node the active tool's selection stands on.
fn node_under_cursor(app: &App) -> Option<NodeId> {
    app.state
        .tools
        .view(app.state.active)
        .and_then(|t| crate::tools::sources_of(t).graph_node())
        .and_then(|e| e.to_node())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pivot_popup_leads_the_context_menu_on_a_history_row() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let mut app = App::sized(90, 28);
    app.attach(&rig);
    app.act(Action::SelectTab(TabId(1))); // Proxy
    handle
        .history()
        .unwrap()
        .insert(vec![
            entry("shop.example", "/a?id=1"),
            entry("shop.example", "/b?id=2"),
        ])
        .await
        .unwrap();
    app.wait_for_screen(&mut rig, "shop.example").await;
    app.keys("g"); // select the first row
                   // The selected history row resolves to a request node (M9b).
    assert!(
        matches!(node_under_cursor(&app), Some(NodeId::Request(_))),
        "history row should be a request node"
    );
    // Open the context menu: the pivots lead it, loading then filled. (The
    // Proxy history behind it carries a live UTC column, so this is asserted by
    // content, not snapshotted; the deterministic visual is the Graph view's
    // `graph_host_focus` snapshot below.)
    app.keys("alt+m");
    app.wait_for_screen(&mut rig, "requests to shop.example")
        .await;
    let screen = app.screen();
    // The pivots are the menu's FIRST section, before the tool's own rows.
    // Playtest #7 (QA-2321): the Send pivots the row menu already has are
    // left out, so each command is listed once, under its own title.
    let pivot_at = screen
        .find("→ requests to shop.example")
        .expect("pivot row");
    let menu_at = screen.find("Send to Ritual").expect("tool menu row");
    assert!(pivot_at < menu_at, "pivots should lead the menu:\n{screen}");
    assert!(!screen.contains("→ Send to Recast"), "{screen}");
    assert!(!screen.contains("Cast in Recast"), "{screen}");
    assert!(!screen.contains("→ Open in Recast (for insertion points)"));
    assert_eq!(screen.matches("Send to Recast").count(), 1, "{screen}");
    // M9b: the menu names the node it stands on in its title.
    assert!(
        screen.contains("request #"),
        "pivot menu should title its node:\n{screen}"
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The menu row the last frame drew at `(x, y)`: its label.
fn menu_label_at(app: &App, x: u16, y: u16) -> Option<String> {
    let row = app
        .hits()
        .regions()
        .iter()
        .rev()
        .find_map(|(r, t)| match t {
            crate::hit::HitTarget::MenuRow { level: 0, row }
                if r.contains(ratatui::layout::Position::new(x, y)) =>
            {
                Some(*row)
            }
            _ => None,
        })?;
    match &app.state.overlay {
        Some(crate::app::Overlay::Menu(m)) => m.entries().get(row).map(|e| e.label().to_owned()),
        _ => None,
    }
}

/// Every root menu row the last frame drew: screen row and label.
fn menu_rows(app: &App) -> Vec<(u16, String)> {
    let rows: Vec<(u16, u16)> = app
        .hits()
        .regions()
        .iter()
        .filter_map(|(r, t)| match t {
            crate::hit::HitTarget::MenuRow { level: 0, .. } if r.width > 1 => Some((r.x + 1, r.y)),
            _ => None,
        })
        .collect();
    rows.into_iter()
        .filter_map(|(x, y)| Some((y, menu_label_at(app, x, y)?)))
        .collect()
}

/// QA-2262 / UX-01-08: a right press opens with `loading…` in a pivot
/// section of fixed height; when the pivots land every row the user saw
/// stays on its screen row (they fill the reserved rows in place), a click
/// on a row that appeared since the last frame runs nothing once, and a
/// click on a row that was there runs it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pivot_rows_landing_never_move_the_row_under_the_pointer() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    app.act(Action::SelectTab(TabId(1))); // Proxy
    handle
        .history()
        .unwrap()
        .insert(vec![
            entry("shop.example", "/a?id=1"),
            entry("shop.example", "/b?id=2"),
        ])
        .await
        .unwrap();
    app.wait_for_screen(&mut rig, "/b?id=2").await;
    let y = app
        .screen()
        .lines()
        .position(|l| l.contains("/b?id=2"))
        .and_then(|y| u16::try_from(y).ok())
        .expect("a history row");
    let x = 30;
    app.right_click(x, y);
    assert!(app.screen().contains("loading"), "{}", app.screen());
    let before = menu_rows(&app);
    let (ty, seen) = before
        .iter()
        .find(|(_, l)| !l.contains("loading"))
        .cloned()
        .expect("a tool row under the pivot section");
    app.wait_for_screen(&mut rig, "requests to shop.example")
        .await;
    let after = menu_rows(&app);
    for (by, bl) in before.iter().filter(|(_, l)| !l.contains("loading")) {
        assert!(
            after.iter().any(|(ay, al)| ay == by && al == bl),
            "`{bl}` moved off row {by}:\n{}",
            app.screen()
        );
    }
    // A row drawn where another (or nothing) was: one click runs nothing.
    let (cy, changed) = menu_rows(&app)
        .into_iter()
        .find(|(cy, l)| !before.iter().any(|(by, bl)| by == cy && bl == l))
        .expect("a row that appeared");
    app.click(x, cy);
    assert!(
        matches!(app.state.overlay, Some(crate::app::Overlay::Menu(_))),
        "a click on the new row `{changed}` ran it"
    );
    assert_eq!(
        app.state.toast.as_ref().map(|t| t.text.as_str()),
        Some(crate::menu::MENU_CHANGED_TOAST)
    );
    // A row that was there runs what it showed.
    assert_eq!(menu_label_at(&app, x, ty).as_deref(), Some(seen.as_str()));
    app.click(x, ty);
    assert!(
        !matches!(app.state.overlay, Some(crate::app::Overlay::Menu(_))),
        "the click on `{seen}` ran nothing:\n{}",
        app.screen()
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Stands on the host in the Graph view and opens its pivot popup (QA-1260:
/// the Graph view's own node pivots, deterministic — no live clock column).
async fn graph_host_pivot_popup(app: &mut App, rig: &mut RealEngine) {
    // ST0.b: classic-only, delete with the classic shell (the lens draws Map › surface for Site map, Services and Graph, map.md §1)
    app.classic();
    let handle = rig.engine.handle();
    app.attach(rig);
    handle
        .history()
        .unwrap()
        .insert(vec![
            entry("shop.example", "/a?id=1"),
            entry("shop.example", "/b?id=2"),
        ])
        .await
        .unwrap();
    app.act(Action::SelectTab(TabId(4))); // Target
    app.act(Action::Target(TargetCmd::ShowGraph));
    app.wait_for_screen(rig, "shop.example").await; // roots arrive
    app.keys("alt+m"); // open the pivot popup on the standing host
    app.wait_for_screen(rig, "requests to shop.example").await;
}

/// Masks the ephemeral `127.0.0.1:<port>` listener address so a snapshot that
/// shows it in the status bar stays deterministic across runs.
fn mask_ports(s: &str) -> String {
    const PREFIX: &str = "127.0.0.1:";
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find(PREFIX) {
        out.push_str(&rest[..i + PREFIX.len()]);
        rest = &rest[i + PREFIX.len()..];
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        out.push_str("PORT");
        rest = &rest[digits..];
    }
    out.push_str(rest);
    out
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pivot_popup_over_graph_host_80x24() {
    let mut rig = RealEngine::start().await;
    let mut app = App::sized(80, 24);
    graph_host_pivot_popup(&mut app, &mut rig).await;
    insta::assert_snapshot!("pivot_popup_graph_80x24", mask_ports(&app.screen()));
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pivot_popup_over_graph_host_120x40() {
    let mut rig = RealEngine::start().await;
    let mut app = App::sized(120, 40);
    graph_host_pivot_popup(&mut app, &mut rig).await;
    insta::assert_snapshot!("pivot_popup_graph_120x40", mask_ports(&app.screen()));
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_filter_history_pivot_opens_the_logger() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let mut app = App::sized(90, 28);
    app.attach(&rig);
    handle
        .history()
        .unwrap()
        .insert(vec![entry("shop.example", "/a")])
        .await
        .unwrap();
    app.act(Action::SelectTab(TabId(1)));
    app.wait_for_screen(&mut rig, "shop.example").await;
    // A "requests to host" pivot narrows the Logger to that host.
    app.act(Action::Pivot(Box::new(PivotAction::FilterHistory(
        HistoryFilter {
            host: Some("shop.example".to_owned()),
            ..Default::default()
        },
    ))));
    assert_eq!(app.active(), ToolId::Logger, "pivot should open the Logger");
    app.wait_for_screen(&mut rig, "host:shop.example").await;
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_focus_node_pivot_opens_the_graph_view() {
    // ST0.b: classic-only, delete with the classic shell (the lens draws Map › surface for Site map, Services and Graph, map.md §1)
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let mut app = App::sized(90, 28);
    app.classic();
    app.attach(&rig);
    handle
        .history()
        .unwrap()
        .insert(vec![
            entry("shop.example", "/a"),
            entry("shop.example", "/b"),
        ])
        .await
        .unwrap();
    app.act(Action::Pivot(Box::new(PivotAction::FocusNode(
        NodeId::Host("shop.example".to_owned()),
    ))));
    assert_eq!(app.active(), ToolId::Target, "should jump to Target");
    app.wait_for_screen(&mut rig, "request to").await;
    assert!(
        app.screen().contains("Graph · shop.example"),
        "the Graph view should show the host:\n{}",
        app.screen()
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_graph_view_shows_a_focused_host_and_its_neighbours() {
    // ST0.b: classic-only, delete with the classic shell (the lens draws Map › surface for Site map, Services and Graph, map.md §1)
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let mut app = App::sized(90, 28);
    app.classic();
    app.attach(&rig);
    handle
        .history()
        .unwrap()
        .insert(vec![
            entry("shop.example", "/a?id=1"),
            entry("shop.example", "/b?id=2"),
        ])
        .await
        .unwrap();
    app.act(Action::SelectTab(TabId(4))); // Target
    app.act(Action::Target(TargetCmd::ShowGraph));
    app.wait_for_screen(&mut rig, "shop.example").await; // roots arrive
    app.keys("enter"); // stand on the first host and drill in
    app.wait_for_screen(&mut rig, "request to").await; // focus arrives
                                                       // EG5 (P2): the world's method endpoints, once its ingest caught up.
    wait_live(&mut app, &mut rig, "endpoint (2)").await;
    assert_screen!(app, "graph_host_focus");
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn enrichment_renders_for_a_request_with_a_jwt_cookie() {
    // ST0.b: classic-only, delete with the classic shell (Graph view; the lens draws Map › surface, map.md §1)
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let mut app = App::sized(90, 28);
    app.classic();
    app.attach(&rig);
    // `alg=none` JWT in a cookie; the enrichment notes it on the request.
    let jwt = "eyJhbGciOiJub25lIn0.eyJhIjoxfQ.";
    let rows = handle
        .history()
        .unwrap()
        .insert(vec![entry_with_cookie(
            "shop.example",
            "/a",
            &format!("sid={jwt}"),
        )])
        .await
        .unwrap();
    let id = rows.first().expect("one inserted row").id;
    app.request(AppRequest::ShowGraphNode(Box::new(NodeId::Request(id))));
    assert_eq!(app.active(), ToolId::Target);
    app.wait_for_screen(&mut rig, "decodes as a JWT").await;
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Opens the Graph view and drills into the first host (so a node is focused).
async fn graph_focus_host(app: &mut App, rig: &mut RealEngine) {
    // ST0.b: classic-only, delete with the classic shell (the lens draws Map › surface for Site map, Services and Graph, map.md §1)
    app.classic();
    let handle = rig.engine.handle();
    app.attach(rig);
    handle
        .history()
        .unwrap()
        .insert(vec![
            entry("shop.example", "/a?id=1"),
            entry("shop.example", "/b?id=2"),
        ])
        .await
        .unwrap();
    app.act(Action::SelectTab(TabId(4))); // Target
    app.act(Action::Target(TargetCmd::ShowGraph));
    app.wait_for_screen(rig, "shop.example").await; // roots arrive
    app.keys("enter"); // stand on the first host and drill in
    app.wait_for_screen(rig, "request to").await; // focus arrives
                                                  // EG5 (P2): the world's method endpoints, once its ingest caught up.
    wait_live(app, rig, "endpoint (2)").await;
}

/// Pumps notices and ticks the fake clock until `text` shows (EG5: a live
/// refresh is applied by the view's tick), then lets the `+` marks expire
/// so the frame is the settled one.
async fn wait_live(app: &mut App, rig: &mut RealEngine, text: &str) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while !app.screen().contains(text) {
        assert!(
            tokio::time::Instant::now() < deadline,
            "{text:?} never appeared:\n{}",
            app.screen()
        );
        app.pump(rig, Duration::from_millis(50)).await;
        app.tick(600);
    }
    app.tick(9_000);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn graph_view_three_column_at_120x40() {
    let mut rig = RealEngine::start().await;
    let mut app = App::sized(120, 40);
    graph_focus_host(&mut app, &mut rig).await;
    // The wide three-column layout (QA-1243): a "Facets" column label appears.
    assert!(
        app.screen().contains("Facets"),
        "the wide layout shows a Facets column:\n{}",
        app.screen()
    );
    insta::assert_snapshot!("graph_focus_3col_120x40", mask_ports(&app.screen()));
    rig.shutdown(Duration::from_secs(3)).await;
}

/// EG5 (P6): new traffic reaches an open Graph view by itself, through the
/// world's graph-changed notice and a live re-ask (no re-select).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn new_traffic_reaches_an_open_graph_view_live() {
    let mut rig = RealEngine::start().await;
    let mut app = App::sized(90, 28);
    graph_focus_host(&mut app, &mut rig).await;
    rig.engine
        .handle()
        .history()
        .unwrap()
        .insert(vec![entry("shop.example", "/c?id=3")])
        .await
        .unwrap();
    wait_live(&mut app, &mut rig, "endpoint (3)").await;
    let screen = app.screen();
    assert!(screen.contains("GET /c  1 request"), "{screen}");
    assert!(screen.contains("Graph · shop.example"), "{screen}");
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn graph_view_stacked_at_80x24() {
    let mut rig = RealEngine::start().await;
    let mut app = App::sized(80, 24);
    graph_focus_host(&mut app, &mut rig).await;
    insta::assert_snapshot!("graph_focus_stacked_80x24", mask_ports(&app.screen()));
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn clicking_a_breadcrumb_crumb_navigates_back() {
    let mut rig = RealEngine::start().await;
    let mut app = App::sized(90, 28);
    graph_focus_host(&mut app, &mut rig).await;
    // Standing on the host (depth 1); the breadcrumb reads "Hosts › shop…".
    assert!(app.screen().contains("Graph · shop.example"));
    // Click the "Hosts" crumb → back to the roots list (QA-1266).
    let (x, y) = app.find_text("Hosts");
    app.click(x, y);
    app.wait_for_screen(&mut rig, "Hosts (").await;
    assert!(
        !app.screen().contains("Graph · shop.example"),
        "clicking the Hosts crumb returns to the roots list:\n{}",
        app.screen()
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pivot_popup_shows_group_headers() {
    let mut rig = RealEngine::start().await;
    let mut app = App::sized(90, 28);
    graph_host_pivot_popup(&mut app, &mut rig).await;
    // QA-1266: muted group headers label the pivot sections.
    let screen = app.screen();
    assert!(
        screen.contains("Related"),
        "pivot popup shows a 'Related' group header:\n{screen}"
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn proxy_request_detail_shows_enrichment() {
    // ST0.a: lens differs — the Traffic preview draws no muted `derived ·` enrichment line above the request (QA-2748)
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let mut app = App::sized(100, 30);
    app.classic();
    app.attach(&rig);
    let jwt = "eyJhbGciOiJub25lIn0.eyJhIjoxfQ.";
    handle
        .history()
        .unwrap()
        .insert(vec![entry_with_cookie(
            "shop.example",
            "/a",
            &format!("sid={jwt}"),
        )])
        .await
        .unwrap();
    app.act(Action::SelectTab(TabId(1))); // Proxy
    app.wait_for_screen(&mut rig, "shop.example").await;
    app.keys("g"); // select the row (loads the record, requests enrichment)
                   // QA-1246: the muted "derived" enrichment line shows in the detail.
    app.wait_for_screen(&mut rig, "decodes as a JWT").await;
    assert!(
        app.screen().contains("derived ·"),
        "enrichment line is led by 'derived ·':\n{}",
        app.screen()
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn editor_param_selection_resolves_to_a_node() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let mut app = App::sized(100, 30);
    app.attach(&rig);
    handle
        .history()
        .unwrap()
        .insert(vec![entry("shop.example", "/s?user=alice&id=7")])
        .await
        .unwrap();
    app.act(Action::SelectTab(TabId(1))); // Proxy
    app.wait_for_screen(&mut rig, "shop.example").await;
    app.keys("g"); // select the row and load its record
                   // Wait for the request editor to load (the request line, which
                   // the history table does not show).
    app.wait_for_screen(&mut rig, "HTTP/1.1").await;
    // Open the exchange: a click in the preview opens it (lens shell).
    app.keys("enter");
    // Locate `alice` within the request line (the one carrying `HTTP/1.1`),
    // not the history-table URL cell above it.
    let screen = app.screen();
    let (y, line) = screen
        .lines()
        .enumerate()
        .find(|(_, l)| l.contains("HTTP/1.1") && l.contains("alice"))
        .expect("the request line");
    let byte = line.find("alice").expect("alice in the request line");
    let x = unicode_width::UnicodeWidthStr::width(line.get(..byte).unwrap_or(""));
    let (x, y) = (u16::try_from(x).unwrap_or(0), u16::try_from(y).unwrap_or(0));
    // Double-click the param value in the request pane to select the token.
    app.dbl(x, y);
    // QA-1244: the selected value token resolves to a ParamValue node.
    assert_eq!(
        node_under_cursor(&app),
        Some(NodeId::ParamValue {
            name: "user".to_owned(),
            value: "alice".to_owned()
        }),
        "selected param value should be a graph node:\n{}",
        app.screen()
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

#[test]
fn graph_node_resolves_on_a_services_host_and_service() {
    use crate::tools::target::services::fixture;
    let mut t = Target {
        view: View::Services,
        ..Target::default()
    };
    let (hosts, svcs) = fixture::data();
    let first_host = hosts.first().expect("a fixture host").clone();
    t.services.set_data(hosts, svcs);
    // Stand on the first host row.
    t.services.select(0);
    match t.graph_node().and_then(|e| e.to_node()) {
        Some(NodeId::Host(name)) => {
            assert!(!name.is_empty(), "host node carries a name");
            let _ = &first_host;
        }
        other => panic!("expected a host node, got {other:?}"),
    }
}

/// EG5b review: the classic Services menu is an action list (`Run ▸`,
/// scope, copy), not an entity's own menu: it carries no `Edit` group,
/// though the palette's `graph.tag_add` still edits its host (the Graph
/// view's menu keeps it: `pivot_popup_graph_*`).
#[test]
fn the_services_menu_has_no_edit_group() {
    use crate::tools::target::services::fixture;
    let mut t = Target {
        view: View::Services,
        ..Target::default()
    };
    let (hosts, svcs) = fixture::data();
    t.services.set_data(hosts, svcs);
    t.services.select(0);
    assert!(t.edit_entity().is_some(), "the palette still edits it");
    assert_eq!(t.menu_edit(), None);
}

// ---- EG5: the Graph view reads the world (spec docs/ux/entity-graph.md) ----

mod world {
    use hexe_core::assets::Proto;
    use hexe_core::graph::view::{
        EntityCard, EntityFacets, EntityFact, EntityFocus, EntityGroup, EntityNeighbors,
        EntityNode, EntityRef, EntityRow, EntitySection, EntitySectionKind, EntityView, FocusFacts,
        GroupKind, ParamRow, Tracked, ViewKind,
    };
    use hexe_core::graph::world::{
        DurableKey, EndpointPath, HostKey, Method, ParamLocation, ParamName,
    };
    use hexe_core::graph::{ComponentMask, Count, EdgeKind, NodeId, SectionKind};

    use super::super::*;
    use crate::engine::graph::EntityReply;
    use crate::testkit::App;

    const HOST: &str = "shop.acme.test";
    const ORIGIN: &str = "https://shop.acme.test";

    fn target_mut(app: &mut App) -> &mut Target {
        match app
            .state
            .tools
            .get_mut(ToolId::Target.index())
            .and_then(|t| t.as_any_mut())
            .and_then(|a| a.downcast_mut::<Target>())
        {
            Some(t) => t,
            None => panic!("no Target"),
        }
    }

    fn host_ref() -> EntityRef {
        EntityRef::parse(&format!("host:{HOST}")).unwrap()
    }

    fn svc_ref(port: u16) -> EntityRef {
        EntityRef::parse(&format!("service:{HOST}:{port}")).unwrap()
    }

    fn ep_ref(method: &str, path: &str) -> EntityRef {
        EntityRef::parse(&format!("endpoint:{method} {ORIGIN}{path}")).unwrap()
    }

    fn path_ref(path: &str) -> EntityRef {
        EntityRef::parse(&format!("endpoint:{ORIGIN}{path}")).unwrap()
    }

    fn param_ref(method: &str, path: &str, loc: ParamLocation, name: &str) -> EntityRef {
        let key = DurableKey::host(HostKey::parse(HOST).unwrap())
            .port(Proto::Tcp, 443)
            .unwrap()
            .endpoint(
                Method::new(method.as_bytes()),
                EndpointPath::new(path.as_bytes()).unwrap(),
            )
            .unwrap()
            .param(loc, ParamName::new(loc, name.as_bytes()).unwrap())
            .unwrap();
        EntityRef::Entity(key)
    }

    fn req_ref(id: i64) -> EntityRef {
        EntityRef::from_node(NodeId::Request(hexe_core::history::HistoryId(id)))
    }

    fn node(r: EntityRef, label: &str, detail: Option<&str>) -> EntityNode {
        EntityNode::new(r, label, detail.map(str::to_owned))
    }

    fn group(kind: GroupKind, nodes: Vec<EntityNode>) -> EntityGroup {
        let total = Count::Exact(nodes.len());
        EntityGroup { kind, nodes, total }
    }

    fn requests(ids: std::ops::RangeInclusive<i64>, path: &str) -> EntityGroup {
        group(
            GroupKind::Edge(EdgeKind::RequestTo),
            ids.map(|i| {
                node(
                    req_ref(i),
                    &format!("GET {path}"),
                    Some(&format!("200 · #{i}")),
                )
            })
            .collect(),
        )
    }

    fn facets() -> EntityFacets {
        EntityFacets {
            hosts: Count::Exact(3),
            services: Count::Exact(4),
            endpoints: Count::Exact(5),
            requests: Count::Exact(23),
            ..EntityFacets::default()
        }
    }

    fn focus(standing: EntityNode, kind: ViewKind, groups: Vec<EntityGroup>) -> EntityFocus {
        EntityFocus {
            view: EntityView {
                entity: standing.entity.clone(),
                resolved: None,
                kind,
                node: standing.clone(),
                tracked: Tracked::Entity,
                components: Vec::new(),
                observed: None,
                building: false,
            },
            neighbors: EntityNeighbors {
                node: standing,
                groups,
            },
            pivots: Vec::new(),
            enrichment: None,
            facets: facets(),
            facts: None,
        }
    }

    fn card(entity: EntityRef, kind: ViewKind, sections: Vec<EntitySection>) -> EntityCard {
        EntityCard {
            entity,
            title: String::new(),
            kind,
            place: None,
            sections,
            building: false,
            edit_block: None,
        }
    }

    fn facts(rows: Vec<EntityFact>) -> EntitySection {
        EntitySection::new(
            EntitySectionKind::Base(SectionKind::Facts),
            rows.into_iter().map(EntityRow::Fact).collect(),
            None,
        )
    }

    fn param_row(r: EntityRef, loc: &str, name: &str, elsewhere: usize) -> EntityRow {
        EntityRow::Param(ParamRow {
            entity: Some(r),
            location: loc.to_owned(),
            name: name.to_owned(),
            values: Vec::new(),
            distinct: Count::Exact(1),
            elsewhere: Count::Exact(elsewhere),
        })
    }

    /// The Graph view, empty, at `w`×`h` (no engine: answers are fed).
    fn graph_app(w: u16, h: u16) -> App {
        // ST0.b: classic-only, delete with the classic shell (the lens draws Map › surface for Site map, Services and Graph, map.md §1)
        let mut app = App::sized(w, h);
        app.classic();
        app.act(Action::SelectTab(ToolId::Target.tab()));
        app.act(Action::Target(TargetCmd::ShowGraph));
        app
    }

    /// Stands on `focus`'s node and lands it as the engine would answer,
    /// carrying `card`'s facts (the engine reads them from the card).
    fn land(app: &mut App, mut focus: EntityFocus, card: Option<EntityCard>) {
        focus.facts = card.as_ref().map(FocusFacts::of);
        let g = &mut target_mut(app).graph;
        g.test_stand(focus.neighbors.node.clone());
        g.test_expect(1, false);
        app.notice(EngineNotice::Entity {
            request: 1,
            result: Ok(EntityReply::Focus(Box::new(focus))),
        });
    }

    fn snap(app: &App, name: &str) {
        let (w, h) = app.size();
        insta::assert_snapshot!(format!("{name}_{w}x{h}"), app.screen());
    }

    // -- P1: a merged host --------------------------------------------------

    fn merged_host() -> (EntityFocus, EntityCard) {
        let standing = node(host_ref(), HOST, Some("host"));
        let f = focus(
            standing,
            ViewKind::Host,
            vec![
                group(
                    GroupKind::Edge(EdgeKind::HasService),
                    vec![
                        node(svc_ref(22), "22 ssh", Some("OpenSSH 9.7p1")),
                        node(svc_ref(443), "443 https", Some("nginx 1.24.0")),
                    ],
                ),
                requests(23..=23, "/a?id=1"),
                group(
                    GroupKind::Endpoints,
                    vec![
                        node(ep_ref("GET", "/login"), "GET /login", Some("4 requests")),
                        node(ep_ref("POST", "/login"), "POST /login", Some("1 request")),
                    ],
                ),
            ],
        );
        let c = card(
            host_ref(),
            ViewKind::Host,
            vec![facts(vec![
                EntityFact::Joined {
                    name: HOST.to_owned(),
                    source: "certificate".to_owned(),
                    claimed: true,
                    kinds: vec!["scan".to_owned(), "traffic".to_owned()],
                },
                EntityFact::Tags(vec![
                    ("prod".to_owned(), true),
                    ("login-flow".to_owned(), true),
                ]),
                EntityFact::Note {
                    text: "Staging copy of prod.\nask Sam first".to_owned(),
                    bytes: 34,
                },
            ])],
        );
        (f, c)
    }

    #[test]
    fn a_merged_host_names_its_join_tags_and_note() {
        for (w, h) in [(80, 24), (160, 40)] {
            let mut app = graph_app(w, h);
            let (f, c) = merged_host();
            land(&mut app, f, Some(c));
            let screen = app.screen();
            if w < 120 {
                assert!(
                    screen.contains(
                        "joined by name shop.acme.test (certificate · claimed): scan + traffic"
                    ),
                    "{screen}"
                );
            }
            assert!(screen.contains("#prod #login-flow"), "{screen}");
            assert!(screen.contains("Staging copy of prod.…"), "{screen}");
            snap(&app, "eg5_merged_host");
        }
    }

    // -- P2: a path with several methods, and one of its endpoints ------------

    #[test]
    fn a_multi_method_path_lists_its_method_endpoints() {
        for (w, h) in [(80, 24), (160, 40)] {
            let mut app = graph_app(w, h);
            let path = "/api/v1/users/42";
            let standing = node(path_ref(path), path, Some(ORIGIN));
            let f = focus(
                standing,
                ViewKind::Path,
                vec![
                    group(
                        GroupKind::Edge(EdgeKind::OnHost),
                        vec![node(host_ref(), HOST, Some("host"))],
                    ),
                    requests(14..=15, path),
                    group(
                        GroupKind::Endpoints,
                        vec![
                            node(
                                ep_ref("DELETE", path),
                                &format!("DELETE {path}"),
                                Some("unseen · ffuf 403"),
                            ),
                            node(
                                ep_ref("GET", path),
                                &format!("GET {path}"),
                                Some("1 request"),
                            ),
                            node(
                                ep_ref("PUT", path),
                                &format!("PUT {path}"),
                                Some("1 request"),
                            ),
                        ],
                    ),
                ],
            );
            land(&mut app, f, None);
            let screen = app.screen();
            assert!(screen.contains("endpoint (3)"), "{screen}");
            assert!(
                screen.contains("DELETE /api/v1/users/42  unseen · ffuf 403"),
                "{screen}"
            );
            snap(&app, "eg5_multi_method_path");
        }
    }

    fn method_endpoint() -> (EntityFocus, EntityCard) {
        let path = "/api/v1/users/42";
        let me = ep_ref("PUT", path);
        let role = param_ref("PUT", path, ParamLocation::Json, "role");
        let standing = node(me.clone(), &format!("PUT {path}"), Some(ORIGIN));
        let f = focus(
            standing,
            ViewKind::Endpoint,
            vec![
                group(
                    GroupKind::Edge(EdgeKind::OnHost),
                    vec![node(host_ref(), HOST, Some("host"))],
                ),
                requests(15..=15, path),
                group(
                    GroupKind::Edge(EdgeKind::CarriesParam),
                    vec![node(role.clone(), "role", Some("json"))],
                ),
            ],
        );
        let c = card(
            me,
            ViewKind::Endpoint,
            vec![EntitySection::new(
                EntitySectionKind::Base(SectionKind::Params),
                vec![param_row(role, "json", "role", 2)],
                Some(Count::Exact(1)),
            )],
        );
        (f, c)
    }

    #[test]
    fn a_method_endpoint_shows_its_params_with_elsewhere_counts() {
        for (w, h) in [(80, 24), (160, 40)] {
            let mut app = graph_app(w, h);
            let (f, c) = method_endpoint();
            land(&mut app, f, Some(c));
            let screen = app.screen();
            assert!(screen.contains("Graph · PUT /api/v1/users/42"), "{screen}");
            assert!(screen.contains("+2 elsewhere"), "{screen}");
            snap(&app, "eg5_method_endpoint");
        }
    }

    // -- P3: a param with `+N elsewhere` --------------------------------------

    #[test]
    fn a_param_lists_where_its_name_appears_elsewhere() {
        for (w, h) in [(80, 24), (160, 40)] {
            let mut app = graph_app(w, h);
            let q = param_ref("GET", "/search", ParamLocation::Query, "q");
            let standing = node(q.clone(), "q", Some("query · GET /search"));
            let f = focus(
                standing,
                ViewKind::Param,
                vec![
                    group(
                        GroupKind::Edge(EdgeKind::AppearedIn),
                        vec![node(q.clone(), "GET /search", Some("query · 3 requests"))],
                    ),
                    group(
                        GroupKind::SameName,
                        vec![
                            node(
                                param_ref("GET", "/api/v1/export", ParamLocation::Query, "q"),
                                "GET /api/v1/export",
                                Some("query · 12 requests"),
                            ),
                            node(
                                param_ref("POST", "/login", ParamLocation::Form, "q"),
                                "POST /login",
                                Some("form · 1 request"),
                            ),
                        ],
                    ),
                ],
            );
            land(&mut app, f, None);
            let screen = app.screen();
            assert!(screen.contains("same name elsewhere (2)"), "{screen}");
            assert!(
                screen.contains("→ GET /search · query · 3 requests"),
                "{screen}"
            );
            snap(&app, "eg5_param_elsewhere");
        }
    }

    // -- P6: live refresh ---------------------------------------------------

    fn ports(list: &[(u16, &str)]) -> EntityGroup {
        group(
            GroupKind::Edge(EdgeKind::HasService),
            list.iter()
                .map(|(p, d)| node(svc_ref(*p), &format!("{p} http"), Some(d)))
                .collect(),
        )
    }

    fn live_focus(port_list: &[(u16, &str)], last_request: i64) -> EntityFocus {
        focus(
            node(host_ref(), HOST, Some("host")),
            ViewKind::Host,
            vec![ports(port_list), requests(1..=last_request, "/a")],
        )
    }

    /// A live answer to the view's re-ask (`request` 3).
    fn live_answer(app: &mut App, focus: EntityFocus) {
        target_mut(app).graph.test_expect(3, true);
        app.notice(EngineNotice::Entity {
            request: 3,
            result: Ok(EntityReply::Focus(Box::new(focus))),
        });
    }

    /// Lands the first answer, stands on `443`, then a live refresh adds a
    /// port above it and a request at the end of the list, while the world
    /// is still reading history.
    fn live_refresh(w: u16, h: u16) -> App {
        let mut app = graph_app(w, h);
        land(
            &mut app,
            live_focus(&[(22, "OpenSSH"), (443, "nginx")], 20),
            None,
        );
        let uid = target_mut(&mut app).graph.test_uid_of("443 http").unwrap();
        target_mut(&mut app).graph.select_row(uid);
        app.state.dirty = true;
        app.settle();
        let before = target_mut(&mut app).graph.test_selected_offset();
        // The world starts a build and changes: the view re-asks live.
        app.notice(EngineNotice::GraphChanged {
            version: 1,
            touched: ComponentMask::everything(),
            building: true,
        });
        live_answer(
            &mut app,
            live_focus(&[(22, "OpenSSH"), (80, "nginx"), (443, "nginx")], 21),
        );
        assert!(
            target_mut(&mut app).graph.test_pending(),
            "parked, not applied"
        );
        app.tick(600);
        let g = &target_mut(&mut app).graph;
        assert!(!g.test_pending(), "applied by the tick");
        assert_eq!(g.test_selected_label().as_deref(), Some("443 http"));
        assert_eq!(
            g.test_selected_offset(),
            before,
            "the selection kept its row"
        );
        app
    }

    #[test]
    fn a_live_refresh_marks_new_rows_and_shows_the_reading_history_hint() {
        for (w, h) in [(80, 24), (160, 40)] {
            let app = live_refresh(w, h);
            let screen = app.screen();
            assert!(screen.contains("+ → 80 http"), "{screen}");
            if h < 30 {
                assert!(screen.contains("1 new ↓"), "{screen}");
            }
            assert!(screen.contains("↻ reading history"), "{screen}");
            snap(&app, "eg5_live_new");
        }
    }

    #[test]
    fn a_key_clears_the_new_marks_and_eight_seconds_do_too() {
        let mut app = live_refresh(80, 24);
        app.keys("down");
        assert!(!app.screen().contains("+ → 80 http"), "{}", app.screen());
        let mut app = live_refresh(80, 24);
        app.tick(8_100);
        assert!(!app.screen().contains("+ → 80 http"), "{}", app.screen());
    }

    #[test]
    fn the_badge_click_scrolls_to_the_new_row_without_moving_the_selection() {
        let mut app = live_refresh(80, 24);
        let (x, y) = app.find_text("1 new ↓");
        app.click(x, y);
        let screen = app.screen();
        assert!(screen.contains("200 · #21"), "{screen}");
        assert!(!screen.contains("1 new ↓"), "{screen}");
        assert_eq!(
            target_mut(&mut app).graph.test_selected_label().as_deref(),
            Some("443 http")
        );
    }

    #[test]
    fn the_hint_waits_400_ms_and_goes_when_the_build_ends() {
        let mut app = graph_app(80, 24);
        land(&mut app, live_focus(&[(22, "OpenSSH")], 1), None);
        app.notice(EngineNotice::GraphChanged {
            version: 1,
            touched: ComponentMask::new().with_entities(),
            building: true,
        });
        assert!(
            !app.screen().contains("reading history"),
            "{}",
            app.screen()
        );
        assert!(app.screen().contains("facets (so far)"), "{}", app.screen());
        app.tick(450);
        assert!(
            app.screen().contains("↻ reading history"),
            "{}",
            app.screen()
        );
        app.notice(EngineNotice::GraphChanged {
            version: 2,
            touched: ComponentMask::new(),
            building: false,
        });
        assert!(
            !app.screen().contains("reading history"),
            "{}",
            app.screen()
        );
        assert!(
            app.screen().contains("facets (graph-wide)"),
            "{}",
            app.screen()
        );
    }

    #[test]
    fn a_dialog_holds_the_refresh_until_it_closes() {
        let mut app = graph_app(80, 24);
        land(&mut app, live_focus(&[(22, "OpenSSH")], 1), None);
        target_mut(&mut app).modal = Some(Modal::Cred(Box::default()));
        live_answer(&mut app, live_focus(&[(22, "OpenSSH"), (80, "nginx")], 1));
        app.tick(2_000);
        assert!(
            target_mut(&mut app).graph.test_pending(),
            "held by the dialog"
        );
        target_mut(&mut app).modal = None;
        app.tick(200);
        assert!(
            !target_mut(&mut app).graph.test_pending(),
            "applied after it"
        );
    }

    /// EG5 (P6 rule 4): what only the app sees holds the refresh too: the
    /// left button held down (the click tracker's word), and a menu open.
    #[test]
    fn a_held_button_and_an_open_menu_hold_the_refresh() {
        let mut app = graph_app(80, 24);
        land(&mut app, live_focus(&[(22, "OpenSSH")], 1), None);
        let (x, y) = app.find_text("22 http");
        live_answer(&mut app, live_focus(&[(22, "OpenSSH"), (80, "nginx")], 1));
        app.press(x, y);
        assert!(app.state.mouse_held, "the tracker says the button is down");
        app.tick(2_000);
        assert!(
            target_mut(&mut app).graph.test_pending(),
            "held by the button"
        );
        app.release(x, y);
        assert!(!app.state.mouse_held);
        app.tick(200);
        assert!(
            !target_mut(&mut app).graph.test_pending(),
            "applied after the release"
        );

        let mut app = graph_app(80, 24);
        land(&mut app, live_focus(&[(22, "OpenSSH")], 1), None);
        live_answer(&mut app, live_focus(&[(22, "OpenSSH"), (80, "nginx")], 1));
        app.state.overlay = Some(crate::app::Overlay::Menu(
            crate::menu::Menu::new(Vec::new()),
        ));
        app.tick(2_000);
        assert!(
            target_mut(&mut app).graph.test_pending(),
            "held by the menu"
        );
        app.state.overlay = None;
        app.tick(200);
        assert!(
            !target_mut(&mut app).graph.test_pending(),
            "applied after it closed"
        );
    }

    #[test]
    fn a_wheel_burst_holds_the_refresh() {
        let mut app = graph_app(80, 24);
        land(&mut app, live_focus(&[(22, "OpenSSH")], 1), None);
        let (x, y) = app.find_text("22 http");
        live_answer(&mut app, live_focus(&[(22, "OpenSSH"), (80, "nginx")], 1));
        app.wheel(x, y, 1);
        assert!(
            target_mut(&mut app).graph.test_pending(),
            "held by the wheel"
        );
        app.tick(400);
        assert!(
            !target_mut(&mut app).graph.test_pending(),
            "applied after the burst"
        );
    }

    #[test]
    fn a_click_acts_on_the_row_it_saw_even_after_an_update() {
        let mut app = graph_app(80, 24);
        land(
            &mut app,
            live_focus(&[(22, "OpenSSH"), (443, "nginx")], 1),
            None,
        );
        // The frame drew `22` at this screen row and recorded its hit id.
        let (x, y) = app.find_text("22 http");
        let drawn = app.hits().hit(x, y).cloned();
        // An update lands before the click: a port above it (rows shift).
        live_answer(
            &mut app,
            live_focus(&[(20, "ftp"), (22, "OpenSSH"), (443, "nginx")], 1),
        );
        app.tick(600);
        // The click as the last drawn frame resolved it acts on `22`.
        if let Some(crate::hit::HitTarget::Row { row, .. }) = drawn {
            target_mut(&mut app).graph.select_row(row);
        }
        assert_eq!(
            target_mut(&mut app).graph.test_selected_label().as_deref(),
            Some("22 http")
        );
    }

    #[test]
    fn a_hidden_graph_view_reads_again_when_shown() {
        let mut app = graph_app(80, 24);
        land(&mut app, live_focus(&[(22, "OpenSSH")], 1), None);
        target_mut(&mut app).view = View::SiteMap;
        app.notice(EngineNotice::GraphChanged {
            version: 1,
            touched: ComponentMask::everything(),
            building: false,
        });
        assert!(target_mut(&mut app).graph.test_stale());
        target_mut(&mut app).view = View::Graph;
        let mut cx = ToolCx::default();
        target_mut(&mut app).graph.show(&mut cx);
        assert!(!target_mut(&mut app).graph.test_stale());
    }

    /// EG5b review decision (g): with neither tags nor a note the Graph
    /// view says `click to edit` once, on one line; its `tags` word (and
    /// the rest of the line) opens the tags dialog, `note` the note's.
    #[test]
    fn an_entity_with_no_tags_or_note_says_click_to_edit_once() {
        use crate::entity_edit::GraphEditCmd;
        let mut app = graph_app(80, 24);
        let (f, mut c) = method_endpoint();
        for s in &mut c.sections {
            s.rows.retain(|r| {
                !matches!(
                    r,
                    EntityRow::Fact(EntityFact::Tags(_) | EntityFact::Note { .. })
                )
            });
        }
        land(&mut app, f, Some(c));
        let s = app.screen();
        assert_eq!(s.matches("click to edit").count(), 1, "{s}");
        assert!(s.contains("tags · note  none · click to edit"), "{s}");
        let at = |app: &App, cmd| {
            app.find(|t| matches!(t, HitTarget::Button(b) if **b == Action::GraphEdit(cmd)))
        };
        let (tx, ty) = at(&app, GraphEditCmd::TagAdd);
        let (nx, ny) = at(&app, GraphEditCmd::NoteEdit);
        assert_eq!(ty, ny, "one line");
        assert!(nx > tx, "`note` after `tags`");
    }

    /// QA-EG5b-1/3: the Graph view says why a part cannot be edited (an
    /// unavailable overlay, a row a newer HEXE saved) instead of `click to
    /// edit`.
    #[test]
    fn a_blocked_edit_says_why_on_the_graph_view() {
        use hexe_core::graph::view::EditBlock;
        use hexe_core::graph::KeptWhy;
        let empty = || {
            let (f, mut c) = method_endpoint();
            for s in &mut c.sections {
                s.rows.retain(|r| {
                    !matches!(
                        r,
                        EntityRow::Fact(EntityFact::Tags(_) | EntityFact::Note { .. })
                    )
                });
            }
            (f, c)
        };
        let mut app = graph_app(120, 30);
        let (f, mut c) = empty();
        c.edit_block = Some(EditBlock::Unavailable);
        land(&mut app, f, Some(c));
        let s = app.screen();
        assert!(s.contains("tags  tags unavailable"), "{s}");
        assert!(s.contains("note  note unavailable"), "{s}");
        assert!(!s.contains("click to edit"), "{s}");
        let mut app = graph_app(120, 30);
        let (f, mut c) = empty();
        c.edit_block = Some(EditBlock::Kept {
            tags: Some(KeptWhy::Newer),
            note: None,
        });
        land(&mut app, f, Some(c));
        let s = app.screen();
        assert!(s.contains("tags  saved by a newer HEXE"), "{s}");
        assert!(s.contains("note  none · click to edit"), "{s}");
    }

    #[test]
    fn graph_node_names_the_selected_rows_entity() {
        let mut app = graph_app(80, 24);
        let (f, c) = method_endpoint();
        land(&mut app, f, Some(c));
        // Standing on a method endpoint with the `on host` row selected.
        assert_eq!(
            target_mut(&mut app).graph_node().and_then(|e| e.to_node()),
            Some(NodeId::Host(HOST.to_owned()))
        );
        // The param row: the param of this endpoint itself (EG5: the most
        // specific ref), whose old node is the project-wide name.
        let uid = target_mut(&mut app).graph.test_uid_of("role").unwrap();
        target_mut(&mut app).graph.select_row(uid);
        let param = target_mut(&mut app).graph_node().expect("the param");
        assert!(param.durable().is_some(), "{param:?}");
        assert_eq!(param.to_node(), Some(NodeId::ParamName("role".to_owned())));
        // A method endpoint answers its path.
        let path = "/api/v1/users/42";
        assert_eq!(
            ep_ref("PUT", path).to_node(),
            Some(NodeId::Endpoint {
                origin: ORIGIN.to_owned(),
                path: path.to_owned()
            })
        );
    }

    #[test]
    fn hostile_labels_are_escaped() {
        let mut app = graph_app(80, 24);
        let standing = node(host_ref(), HOST, Some("host"));
        let f = focus(
            standing,
            ViewKind::Host,
            vec![group(
                GroupKind::Edge(EdgeKind::HasService),
                vec![node(
                    svc_ref(443),
                    "443 https",
                    Some("nginx/1.24.0\u{1b}[2J\u{202e}"),
                )],
            )],
        );
        land(&mut app, f, None);
        let screen = app.screen();
        assert!(screen.contains("\\x1b[2J"), "{screen}");
        assert!(
            !screen.contains('\u{1b}') && !screen.contains('\u{202e}'),
            "{screen}"
        );
    }

    #[test]
    fn keyboard_and_mouse_reach_every_row_kind() {
        let mut app = graph_app(80, 24);
        let (f, c) = merged_host();
        land(&mut app, f, Some(c));
        // Keyboard: down through every selectable row.
        let mut seen = Vec::new();
        for _ in 0..8 {
            if let Some(l) = target_mut(&mut app).graph.test_selected_label() {
                if !seen.contains(&l) {
                    seen.push(l);
                }
            }
            app.keys("down");
        }
        for want in [
            "22 ssh",
            "443 https",
            "GET /a?id=1",
            "GET /login",
            "POST /login",
        ] {
            assert!(
                seen.iter().any(|s| s == want),
                "{want} by keyboard: {seen:?}"
            );
            // Mouse: a click on the row selects it.
            let (x, y) = app.find_text(want);
            app.click(x, y);
            assert_eq!(
                target_mut(&mut app).graph.test_selected_label().as_deref(),
                Some(want)
            );
        }
    }

    // -- EG5 review fixes -----------------------------------------------------

    /// A focus whose facets count `endpoints` (the rest as [`facets`]).
    fn with_endpoints(mut f: EntityFocus, n: usize) -> EntityFocus {
        f.facets.endpoints = Count::Exact(n);
        f
    }

    /// QA-EG5-2: with the pivot menu open the groups hold, and so do the
    /// facets (one answer, never two counts on screen); both land together
    /// once it closes.
    #[test]
    fn the_facets_hold_with_the_groups() {
        let mut app = graph_app(160, 40);
        land(
            &mut app,
            with_endpoints(live_focus(&[(22, "OpenSSH")], 1), 12),
            None,
        );
        assert!(app.screen().contains("endpoints  12"), "{}", app.screen());
        app.state.overlay = Some(crate::app::Overlay::Menu(
            crate::menu::Menu::new(Vec::new()),
        ));
        live_answer(
            &mut app,
            with_endpoints(live_focus(&[(22, "OpenSSH"), (80, "nginx")], 1), 15),
        );
        app.tick(2_000);
        assert!(
            target_mut(&mut app).graph.test_pending(),
            "held by the menu"
        );
        let screen = app.screen();
        assert!(screen.contains("endpoints  12"), "{screen}");
        assert!(!screen.contains("endpoints  15"), "{screen}");
        assert!(!screen.contains("80 http"), "{screen}");
        app.state.overlay = None;
        app.tick(200);
        let screen = app.screen();
        assert!(screen.contains("endpoints  15"), "{screen}");
        assert!(screen.contains("+ → 80 http"), "{screen}");
    }

    /// QA-EG5-2: the command palette (text entry) holds the Graph view's
    /// refresh too, and it lands once the palette closes.
    #[test]
    fn the_palette_holds_the_refresh() {
        let mut app = graph_app(160, 40);
        land(
            &mut app,
            with_endpoints(live_focus(&[(22, "OpenSSH")], 1), 12),
            None,
        );
        app.act(Action::CommandPalette);
        assert!(matches!(
            app.state.overlay,
            Some(crate::app::Overlay::Palette(_))
        ));
        live_answer(
            &mut app,
            with_endpoints(live_focus(&[(22, "OpenSSH"), (80, "nginx")], 1), 15),
        );
        app.tick(2_000);
        assert!(
            target_mut(&mut app).graph.test_pending(),
            "held by the palette"
        );
        app.keys("esc");
        assert!(app.state.overlay.is_none());
        app.tick(200);
        assert!(!target_mut(&mut app).graph.test_pending(), "applied after");
        assert!(app.screen().contains("endpoints  15"), "{}", app.screen());
    }

    /// The endpoint `method path` on port 443 under `host` (a durable key).
    fn ep_under(host: &str, method: &str, path: &str) -> EntityRef {
        let key = DurableKey::host(HostKey::parse(host).unwrap())
            .port(Proto::Tcp, 443)
            .unwrap()
            .endpoint(
                Method::new(method.as_bytes()),
                EndpointPath::new(path.as_bytes()).unwrap(),
            )
            .unwrap();
        EntityRef::Entity(key)
    }

    /// The standing host as traffic made it (by name), then after a scan
    /// import merged it into the scanned host (resolved to its address):
    /// the same endpoints, re-keyed, plus the scan's ports.
    fn joined_host(host: &str, scanned: &[(u16, &str)]) -> EntityFocus {
        let endpoints = group(
            GroupKind::Endpoints,
            ["/a", "/b", "/c"]
                .iter()
                .map(|p| node(ep_under(host, "GET", p), &format!("GET {p}"), None))
                .collect(),
        );
        let mut groups = Vec::new();
        if !scanned.is_empty() {
            groups.push(ports(scanned));
        }
        groups.push(endpoints);
        let mut f = focus(node(host_ref(), HOST, Some("host")), ViewKind::Host, groups);
        f.view.resolved = Some(EntityRef::Entity(DurableKey::host(
            HostKey::parse(host).unwrap(),
        )));
        f
    }

    /// QA-EG5-1: a scan import that merges the traffic host into the scanned
    /// one re-keys every endpoint, yet only the rows the join added carry
    /// `+` and count as new.
    #[test]
    fn a_host_merge_marks_only_what_the_join_added() {
        let mut app = graph_app(160, 40);
        land(&mut app, joined_host(HOST, &[]), None);
        live_answer(
            &mut app,
            joined_host("192.0.2.10", &[(22, "OpenSSH"), (443, "nginx")]),
        );
        app.tick(600);
        let screen = app.screen();
        // The selection keeps its screen row, so the join's group lands
        // above it: the badge counts that group (its rule and two ports),
        // never the re-keyed endpoints.
        assert!(screen.contains("3 new ↑"), "{screen}");
        for p in ["/a", "/b", "/c"] {
            assert!(screen.contains(&format!("→ GET {p}")), "{screen}");
            assert!(!screen.contains(&format!("+ → GET {p}")), "{screen}");
        }
        assert_eq!(
            target_mut(&mut app).graph.test_marked(),
            ["22 http", "443 http"]
        );
    }
}
