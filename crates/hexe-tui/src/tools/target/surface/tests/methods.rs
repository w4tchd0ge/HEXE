//! EG5 (`entity-graph.md` P2, answer `expand`): a path with two or more
//! methods expands into one row per method. The rows, their counts and
//! badges, the selection payload (path plus method) and its Traffic filter,
//! keys and clicks, compact folders, hostile methods and the snapshots.

use super::*;

/// The mock with `42` (GET PUT DELETE) selected.
fn on_42() -> Target {
    let mut t = mock_target();
    select(&mut t, "42");
    t
}

/// The mock with `42` open on its method rows.
fn open_42() -> Target {
    let mut t = on_42();
    t.command_for_test(TargetCmd::Expand);
    t.surface_refresh();
    t
}

/// The rows below the selected one while they are deeper.
fn below_selected(t: &Target) -> Vec<&Row> {
    let i = t.surface.selected().unwrap();
    let depth = t.surface.rows()[i].depth;
    t.surface.rows()[i + 1..]
        .iter()
        .take_while(|r| r.depth > depth)
        .collect()
}

fn method_of(r: &Row) -> Option<&str> {
    r.at.as_ref().and_then(|a| a.method.as_deref())
}

#[test]
fn only_a_path_with_several_methods_gets_an_arrow() {
    let t = mock_target();
    let r = row(&t, "42");
    assert!(r.has_children && !r.expanded, "{r:?}");
    // The detail is today's.
    assert_eq!(r.detail, "GET PUT DELETE");
    assert_eq!(r.req, Some(3));
    // One method: exactly as today (no arrow, the method as detail).
    for single in ["cart", "orders", "1", "9001", "/login"] {
        let r = row(&t, single);
        assert!(!r.has_children, "{single}: {r:?}");
        assert!(method_of(r).is_none());
    }
    // The first open leaves the method rows closed.
    assert!(!t.surface.rows().iter().any(|r| method_of(r).is_some()));
}

#[test]
fn an_open_path_lists_its_methods_with_their_own_counts() {
    let t = open_42();
    let path = t.surface.selected_row().unwrap().clone();
    assert!(path.expanded);
    // The path row keeps what it showed.
    assert_eq!(path.req, Some(3));
    assert_eq!(path.detail, "GET PUT DELETE");
    let kids = below_selected(&t);
    let names: Vec<&str> = kids.iter().map(|r| r.label.as_str()).collect();
    assert_eq!(names, ["GET", "PUT", "DELETE"]);
    for k in &kids {
        assert_eq!(k.depth, path.depth + 1);
        assert_eq!(k.req, Some(1));
        assert_eq!(k.bar, Some([1, 0, 0, 0]));
        assert!(!k.has_children && !k.unseen);
        assert_eq!(method_of(k), Some(k.label.as_str()));
        assert_eq!(k.at.as_ref().unwrap().path, "/api/v1/users/42");
        // The key is the path's plus the method.
        let key = k.key.as_ref().unwrap();
        assert_eq!(key.path.as_deref(), Some("/api/v1/users/42"));
        assert_eq!(key.method.as_deref(), Some(k.label.as_str()));
    }
}

#[test]
fn a_finding_sits_on_its_method_row() {
    let mut t = mock_target();
    let mut x = extras();
    x.owners.push(
        FindingOwner::at(Severity::Medium, "shop.acme.test", 443, "/api/v1/users/42")
            .with_method("PUT"),
    );
    t.surface.set_extras(Arc::new(x));
    select(&mut t, "42");
    t.command_for_test(TargetCmd::Expand);
    t.surface_refresh();
    let sev: Vec<(String, Option<Severity>)> = below_selected(&t)
        .iter()
        .map(|r| (r.label.clone(), r.sev))
        .collect();
    assert_eq!(
        sev,
        [
            ("GET".to_owned(), None),
            ("PUT".to_owned(), Some(Severity::Medium)),
            ("DELETE".to_owned(), None),
        ]
    );
    // The path row keeps its own badge (the sum of its methods).
    assert_eq!(
        t.surface.selected_row().unwrap().sev,
        Some(Severity::Medium)
    );
}

#[test]
fn a_discovered_get_beside_a_requested_post_is_an_unseen_method_row() {
    let mut t = mock_target();
    let mut x = extras();
    x.discovered.push(DiscoveredNode {
        origin: Origin::new(Scheme::Https, "shop.acme.test", 443),
        path: "/login".to_owned(),
        status: Some(405),
        source: "ffuf".to_owned(),
    });
    let x = Arc::new(x);
    t.surface.set_extras(x.clone());
    t.tree.discover(
        x.discovered
            .iter()
            .map(|d| (d.origin.clone(), d.path.clone())),
    );
    t.surface_refresh();
    let login = row(&t, "/login");
    assert!(login.has_children);
    // The detail names only the requested method (never a chip for GET).
    assert_eq!(login.detail, "POST");
    select(&mut t, "/login");
    t.command_for_test(TargetCmd::Expand);
    t.surface_refresh();
    let kids = below_selected(&t);
    let got: Vec<(&str, &str, bool, Option<u64>)> = kids
        .iter()
        .map(|r| (r.label.as_str(), r.detail.as_str(), r.unseen, r.req))
        .collect();
    assert_eq!(
        got,
        [
            ("GET", "unseen · ffuf 405", true, None),
            ("POST", "", false, Some(1)),
        ]
    );
}

#[test]
fn a_method_row_hands_the_path_and_its_method_to_target() {
    let mut t = open_42();
    let path_row = t.surface.selected_row().unwrap().clone();
    let path_node = t.surface_graph_node();
    let path_filter = t.surface_filter(&path_row).unwrap();
    assert_eq!(path_filter.method, None, "the path row stays as today");
    select(&mut t, "PUT");
    let r = t.surface.selected_row().unwrap().clone();
    assert_eq!(method_of(&r), Some("PUT"));
    // The old node is still the path's endpoint; the ref the card, the
    // popup and the Space menu ask about is the method's own (EG5).
    assert_eq!(t.surface_graph_node(), path_node);
    let asked = t.card_ref().expect("a ref");
    assert_eq!(
        asked.to_string(),
        "endpoint:PUT https://shop.acme.test/api/v1/users/42"
    );
    let f = t.surface_filter(&r).unwrap();
    assert_eq!(f.method.as_deref(), Some("PUT"));
    assert_eq!(f.path_prefix, path_filter.path_prefix);
    assert!(
        f.logger_text().ends_with("method:PUT"),
        "{}",
        f.logger_text()
    );
    // The selection pins the path (scope, Run ▸ act on it).
    assert_eq!(
        t.tree
            .selected_id()
            .map(|id| t.tree.map().path(id))
            .as_deref(),
        Some("/api/v1/users/42")
    );
    // The selection survives a rebuild by its key.
    t.surface_refresh();
    assert_eq!(method_of(t.surface.selected_row().unwrap()), Some("PUT"));
}

#[test]
fn show_in_traffic_and_the_pivot_from_a_method_row_add_the_method() {
    use crate::tools::{AppRequest, ToolCx};
    use hexe_core::graph::{Count, HistoryFilter, Pivot, PivotAction, PivotGroup};
    let shown = |t: &mut Target| {
        let mut cx = ToolCx::default();
        t.command(TargetCmd::MapShowInTraffic, None, &mut cx);
        cx.take_requests().into_iter().find_map(|r| match r {
            AppRequest::ShowLoggerFilter(t) => Some(t),
            _ => None,
        })
    };
    let mut t = open_42();
    // The path row: as today.
    assert_eq!(
        shown(&mut t).as_deref(),
        Some("host:shop.acme.test port:443 path:/api/v1/users/42")
    );
    select(&mut t, "DELETE");
    assert_eq!(
        shown(&mut t).as_deref(),
        Some("host:shop.acme.test port:443 path:/api/v1/users/42 method:DELETE")
    );
    // The pivot's "requests under" opens the same and counts the row's.
    let node = t.card_ref().unwrap();
    let derived = HistoryFilter::requests_under(
        &["shop.acme.test".to_owned()],
        Some(443),
        Some("/api/v1/users/42"),
    );
    let mut pivots = vec![Pivot::counted(
        PivotGroup::Related,
        "→ requests under 42",
        PivotAction::FilterHistory(derived),
        Count::Exact(3),
    )];
    t.surface_adjust_pivots(&node, &mut pivots);
    let PivotAction::FilterHistory(f) = &pivots[0].action else {
        panic!()
    };
    assert_eq!(f.method.as_deref(), Some("DELETE"));
    assert_eq!(pivots[0].count, Some(Count::Exact(1)));
    // Through the app: `t` opens the Logger.
    let mut a = lens_app(t, 120, 40);
    a.keys("t");
    a.settle();
    assert_eq!(a.active(), ToolId::Logger, "{}", a.screen());
}

#[test]
fn keys_open_and_close_the_methods_and_left_goes_back_to_the_path() {
    let mut a = lens_app(on_42(), 120, 40);
    a.keys("right");
    a.settle();
    assert!(a.screen().contains("▼ 42"), "{}", a.screen());
    // Right again goes to the first method row; left goes to the path.
    a.keys("right");
    a.settle();
    assert!(a.screen().contains("▸ ") && a.screen().contains("GET"));
    a.keys("left");
    a.settle();
    a.keys("left");
    a.settle();
    assert!(a.screen().contains("▶ 42"), "{}", a.screen());
}

#[test]
fn the_arrow_and_a_double_click_toggle_and_a_method_row_opens_its_card() {
    let mut a = lens_app(on_42(), 120, 40);
    let (x, y) = a.find_text("▶ 42");
    a.click(x, y);
    a.settle();
    assert!(a.screen().contains("▼ 42"), "{}", a.screen());
    let (x, y) = a.find_text("▼ 42");
    a.dbl(x + 2, y);
    a.settle();
    assert!(a.screen().contains("▶ 42"), "{}", a.screen());
    a.dbl(x + 2, y);
    a.settle();
    assert!(a.screen().contains("▼ 42"), "{}", a.screen());
    assert_eq!(a.chain().first(), Some(&crate::keymap::Context::MapTree));
    // A method row is a leaf: a double click opens the card.
    let t = open_42();
    let put = t
        .surface
        .rows()
        .iter()
        .position(|r| method_of(r) == Some("PUT"))
        .unwrap() as u64;
    let mut a = lens_app(t, 120, 40);
    let (mx, my) = a.find(|h| {
        matches!(h, crate::hit::HitTarget::Row { pane: crate::tools::target::SURF_TREE, row, .. } if *row == put)
    });
    a.dbl(mx + 12, my);
    a.settle();
    assert_eq!(
        a.chain().first(),
        Some(&crate::keymap::Context::MapCard),
        "{} at {mx},{my}",
        a.screen()
    );
}

#[test]
fn expand_all_opens_the_method_rows_too() {
    let mut t = mock_target();
    select(&mut t, "users");
    t.command_for_test(TargetCmd::ExpandAll);
    t.surface_refresh();
    let labels = labels(&t);
    let at = labels.iter().position(|l| l.trim() == "42").unwrap();
    let next: Vec<&str> = labels[at + 1..at + 4].iter().map(|l| l.trim()).collect();
    assert_eq!(next, ["GET", "PUT", "DELETE"]);
}

/// Compact folders never swallow a method row: `/a/b` (a chain) opens on
/// its methods.
#[test]
fn a_compact_folder_keeps_its_method_rows() {
    let view = ScopeView::default();
    let mut map = SiteMap::new();
    for (id, m) in [(1, "GET"), (2, "POST")] {
        map.insert(
            &summary(id, "a.test", m, "/a/b", 200, MimeKind::Json),
            &view,
        );
    }
    let mut t = Target::default();
    t.tree.set_map(map);
    t.lens = true;
    t.surface_refresh();
    select(&mut t, "/a/b");
    assert!(t.surface.selected_row().unwrap().has_children);
    t.command_for_test(TargetCmd::Expand);
    t.surface_refresh();
    let names: Vec<&str> = below_selected(&t)
        .iter()
        .map(|r| r.label.as_str())
        .collect();
    assert_eq!(names, ["GET", "POST"]);
}

/// Hostile methods: bucketed to `OTHER`, at most [`MAX_METHODS`] apart, and
/// never a control character on screen.
fn hostile_target() -> Target {
    let view = ScopeView::default();
    let mut map = SiteMap::new();
    let mut id = 0;
    let mut add = |m: &str| {
        id += 1;
        map.insert(
            &summary(id, "a.test", m, "/api", 200, MimeKind::Json),
            &view,
        );
    };
    for i in 0..20 {
        add(&format!("M{i:02}"));
    }
    add("GET\u{1b}[2J\u{7}");
    add(&"X".repeat(300));
    add("PO\u{202e}ST");
    add("GET");
    let mut t = Target::default();
    t.tree.set_map(map);
    t.lens = true;
    t.surface_refresh();
    select(&mut t, "/api");
    t.command_for_test(TargetCmd::Expand);
    t.surface_refresh();
    t
}

#[test]
fn hostile_methods_are_bucketed_and_capped() {
    let t = hostile_target();
    let kids = below_selected(&t);
    // GET (a standard method is always kept), M00..M15, then `OTHER`.
    assert_eq!(kids.len(), hexe_core::surface::MAX_METHODS + 2);
    assert_eq!(kids.first().map(|r| r.label.as_str()), Some("GET"));
    assert_eq!(kids.last().map(|r| r.label.as_str()), Some("OTHER"));
    let other = kids.iter().find(|r| r.label == "OTHER").unwrap();
    // M16..M19 and the three hostile ones.
    assert_eq!(other.req, Some(7));
    for k in &kids {
        assert!(
            k.label.chars().all(|c| c.is_ascii_graphic()),
            "{:?}",
            k.label
        );
    }
    let a = lens_app(t, 80, 24);
    assert!(!a.screen().contains('\u{1b}'));
}

// ---- snapshots ------------------------------------------------------------------

#[test]
fn snapshots_of_a_multi_method_path() {
    for (w, h) in [(80, 24), (120, 40), (160, 45)] {
        let a = lens_app(on_42(), w, h);
        insta::assert_snapshot!(format!("map_methods_collapsed_{w}x{h}"), a.screen());
        let a = lens_app(open_42(), w, h);
        insta::assert_snapshot!(format!("map_methods_expanded_{w}x{h}"), a.screen());
    }
    // Plain glyphs and no colour (`v` arrow, worst class as text).
    let mut a = lens_app(open_42(), 80, 24);
    insta::assert_snapshot!("map_methods_expanded_80x24_none", a.styled_at(Depth::None));
    // A method row selected: the status line names method and path.
    let mut t = open_42();
    select(&mut t, "PUT");
    let a = lens_app(t, 160, 45);
    insta::assert_snapshot!("map_methods_put_selected_160x45", a.screen());
    // Truncated: past the cap the rest is `OTHER`.
    let a = lens_app(hostile_target(), 80, 24);
    insta::assert_snapshot!("map_methods_capped_80x24", a.screen());
}

/// The `/` row (the root's own rows) opens on its methods like any path.
#[test]
fn the_root_row_opens_on_its_methods() {
    let view = ScopeView::default();
    let mut map = SiteMap::new();
    for (id, m, url) in [(1, "GET", "/"), (2, "POST", "/"), (3, "GET", "/x")] {
        map.insert(&summary(id, "a.test", m, url, 200, MimeKind::Html), &view);
    }
    let mut t = Target::default();
    t.tree.set_map(map);
    t.lens = true;
    t.surface_refresh();
    let root = row(&t, "/");
    assert!(
        root.has_children && !root.expanded,
        "{root:?} {:?}",
        labels(&t)
    );
    assert_eq!(root.req, Some(2));
    select(&mut t, "/");
    t.command_for_test(TargetCmd::Expand);
    t.surface_refresh();
    let kids: Vec<(&str, Option<u64>, u16)> = below_selected(&t)
        .iter()
        .map(|r| (r.label.as_str(), r.req, r.depth))
        .collect();
    assert_eq!(kids, [("GET", Some(1), 3), ("POST", Some(1), 3)]);
    select(&mut t, "POST");
    let f = t.surface_filter(t.surface.selected_row().unwrap()).unwrap();
    assert_eq!(f.logger_text(), "host:a.test port:443 path:/ method:POST");
}

/// A small map on `a.test` from `(id, method, url, status, mime)` rows.
fn small_target(rows: &[(i64, &str, &str, u16, MimeKind)]) -> Target {
    let view = ScopeView::default();
    let mut map = SiteMap::new();
    for (id, m, url, st, mime) in rows {
        map.insert(&summary(*id, "a.test", m, url, *st, *mime), &view);
    }
    let mut t = Target::default();
    t.tree.set_map(map);
    t.lens = true;
    t.surface_refresh();
    t
}

/// Opens the row `label` (if closed) and leaves it selected.
fn open_row(t: &mut Target, label: &str) {
    select(t, label);
    if !t.surface.selected_row().is_some_and(|r| r.expanded) {
        t.command_for_test(TargetCmd::Expand);
        t.surface_refresh();
        select(t, label);
    }
}

fn below_labels(t: &Target) -> Vec<String> {
    below_selected(t)
        .iter()
        .map(|r| r.label.trim().to_owned())
        .collect()
}

/// The chips hide a method row as they hide a path: `hide:404` a method
/// whose every row is a 404, `hide:static` one whose every row is a static
/// asset. The path row keeps its sums (every row, as a shown path counts
/// its hidden children today); a path whose method rows are all hidden is
/// hidden as a path is.
#[test]
fn the_chips_hide_a_method_row_whose_rows_they_all_hide() {
    use MimeKind::{Html, Json, Script};
    let mut t = small_target(&[
        (1, "GET", "/x", 404, Html),
        (2, "GET", "/x", 404, Html),
        (3, "PUT", "/x", 200, Json),
        (4, "DELETE", "/x", 404, Json),
        (5, "DELETE", "/x", 200, Json),
        (6, "GET", "/s", 200, Script),
        (7, "POST", "/s", 200, Json),
        (8, "GET", "/gone", 404, Html),
        (9, "POST", "/gone", 404, Json),
        (10, "GET", "/y", 200, Html),
    ]);
    open_row(&mut t, "/x");
    assert_eq!(below_labels(&t), ["GET", "PUT", "DELETE"]);
    open_row(&mut t, "/s");
    assert_eq!(below_labels(&t), ["GET", "POST"]);
    t.tree.filter.hide_404 = true;
    t.surface_refresh();
    // GET's rows are all 404: hidden; DELETE has a 200: kept.
    select(&mut t, "/x");
    assert_eq!(below_labels(&t), ["PUT", "DELETE"]);
    // The path row keeps every row in its sums and its detail.
    let x = row(&t, "/x");
    assert_eq!(x.req, Some(5));
    assert_eq!(x.detail, "GET PUT DELETE");
    assert!(x.has_children && x.expanded);
    // Every method all 404: the path is hidden, as today.
    assert!(!labels(&t).iter().any(|l| l.trim() == "/gone"));
    t.tree.filter.hide_404 = false;
    t.tree.filter.hide_static = true;
    t.surface_refresh();
    select(&mut t, "/s");
    assert_eq!(below_labels(&t), ["POST"]);
    select(&mut t, "/x");
    assert_eq!(below_labels(&t).len(), 3, "no static row at /x");
}

/// An unseen (tool-found) method row has no rows for a chip to hide.
#[test]
fn a_chip_keeps_an_unseen_method_row() {
    let mut t = mock_target();
    let mut x = extras();
    x.discovered.push(DiscoveredNode {
        origin: Origin::new(Scheme::Https, "shop.acme.test", 443),
        path: "/login".to_owned(),
        status: Some(404),
        source: "ffuf".to_owned(),
    });
    let x = Arc::new(x);
    t.surface.set_extras(x.clone());
    t.tree.discover(
        x.discovered
            .iter()
            .map(|d| (d.origin.clone(), d.path.clone())),
    );
    t.tree.filter.hide_404 = true;
    t.surface_refresh();
    open_row(&mut t, "/login");
    let kids: Vec<(&str, bool)> = below_selected(&t)
        .iter()
        .map(|r| (r.label.as_str(), r.unseen))
        .collect();
    assert_eq!(kids, [("GET", true), ("POST", false)]);
}

/// P2 ("a path with two or more methods gets an arrow"): a folder whose
/// own rows used several methods lists its method rows before its child
/// paths; a folder with one method of its own is as today.
#[test]
fn a_folder_lists_its_own_method_rows_before_its_child_paths() {
    use MimeKind::Json;
    let mut t = small_target(&[
        (1, "GET", "/users", 200, Json),
        (2, "POST", "/users", 201, Json),
        (3, "GET", "/users/1", 200, Json),
        (4, "PUT", "/users/2", 200, Json),
        (5, "GET", "/items", 200, Json),
        (6, "GET", "/items/1", 200, Json),
    ]);
    assert!(row(&t, "/users").has_children);
    open_row(&mut t, "/users");
    let depth = t.surface.selected_row().unwrap().depth + 1;
    let kids: Vec<(String, Option<String>, u16)> = below_selected(&t)
        .iter()
        .map(|r| {
            (
                r.label.trim().to_owned(),
                method_of(r).map(str::to_owned),
                r.depth,
            )
        })
        .collect();
    let k = |l: &str, m: Option<&str>| (l.to_owned(), m.map(str::to_owned), depth);
    assert_eq!(
        kids,
        [
            k("GET", Some("GET")),
            k("POST", Some("POST")),
            k("1", None),
            k("2", None),
        ]
    );
    // Own counts on the method rows; the folder keeps its sums.
    assert_eq!(below_selected(&t)[0].req, Some(1));
    assert_eq!(row(&t, "/users").req, Some(4));
    // One method of its own: no method rows.
    open_row(&mut t, "/items");
    assert_eq!(below_labels(&t), ["1"]);
}

/// A method sent in lower case is its own method row (the world keeps a
/// method as sent) and hands that case on (the Logger reads `method:=get`
/// exactly, while a typed `method:get` still reads `GET`).
#[test]
fn a_lower_case_method_row_keeps_its_case() {
    use MimeKind::Json;
    let mut t = small_target(&[(1, "GET", "/x", 200, Json), (2, "get", "/x", 200, Json)]);
    open_row(&mut t, "/x");
    assert_eq!(below_labels(&t), ["GET", "get"]);
    select(&mut t, "get");
    let r = t.surface.selected_row().unwrap().clone();
    assert_eq!(r.req, Some(1));
    let f = t.surface_filter(&r).unwrap();
    assert_eq!(f.method.as_deref(), Some("get"));
}
