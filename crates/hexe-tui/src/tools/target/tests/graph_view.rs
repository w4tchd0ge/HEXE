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
    // On the row's own path: a fixed column was the left panel's edge once
    // the panel got wider, and that press only asks about the selection.
    let x = app.find_text("/b?id=2").0;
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
async fn proxy_request_detail_shows_enrichment() {
    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let mut app = App::sized(120, 30);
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
    app.wait_for_screen(&mut rig, " /a ").await;
    app.keys("g"); // select the row (loads the record, requests enrichment)
                   // QA-1246: the muted "derived" enrichment line shows in the
                   // detail, once its word on the rule is pressed (§19).
    app.wait_for_screen(&mut rig, "1 derived").await;
    let (x, y) = app.find_text("1 derived");
    app.click(x + 3, y);
    app.wait_for_screen(&mut rig, "cookie `sid` decodes as a")
        .await;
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
    app.wait_for_screen(&mut rig, "/s?user=alice").await;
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
    t.services.set_data(hosts, svcs);
    // Stand on the first scanned host's row of the Map, then its service.
    super::s3::map_pick_where(&mut t, "a host", |h, s| h.is_some() && s.is_none());
    match t.graph_node().and_then(|e| e.to_node()) {
        Some(NodeId::Host(name)) => assert!(!name.is_empty(), "host node carries a name"),
        other => panic!("expected a host node, got {other:?}"),
    }
    super::s3::map_pick(&mut t, "443/tcp");
    match t.graph_node().and_then(|e| e.to_node()) {
        Some(NodeId::Service { port, .. }) => assert_eq!(port, 443),
        other => panic!("expected a service node, got {other:?}"),
    }
}
