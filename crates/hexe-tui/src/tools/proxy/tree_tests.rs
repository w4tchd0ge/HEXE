//! ST5: Traffic › proxy on the semantic tree (`tools/traffic_view.rs`,
//! schema in `docs/ux/proxy-history.md` "Tree schema"): the dispatcher's
//! chain is the pane chain in every state, every node action resolves,
//! the tree's snapshot, the table's nodes in the layout map and a heading
//! click sorting through its node.

use super::lens_u3::{mock_rows, proxy_over};
use super::*;
use crate::dispatch::View as TreeView;
use crate::line_input::LineInput;

fn view_of(p: &Proxy) -> TreeView {
    TreeView::ported(p.tree())
}

/// Behaviour unchanged (ST3's rule, ST5): in every state the tree's
/// focus path gives the keymap chain the pane chain gave.
#[test]
fn the_chain_is_the_pane_chain_in_every_state() {
    let all = mock_rows();
    let (_, mut p) = proxy_over(&all, 3, true);
    let check = |p: &Proxy, what: &str| {
        assert_eq!(view_of(p).chain(), p.focus_chain(), "{what}");
    };
    check(&p, "list");
    p.input = Some(Input::Filter(LineInput::with_text("get")));
    check(&p, "filter typed");
    p.input = Some(Input::Comment(HistoryId(4), LineInput::default()));
    check(&p, "comment typed");
    p.input = None;
    p.traffic.peek.open();
    check(&p, "peek open");
    p.traffic.peek.close();
    p.traffic.exchange = true;
    for pane in [REQUEST, RESPONSE, HISTORY] {
        p.panes.set_focus(pane);
        check(&p, &format!("exchange, pane {pane}"));
    }
    p.traffic.exchange = false;
    p.traffic.layout = crate::tools::traffic_layout::TrafficLayout::Bottom;
    p.panes.set_focus(RESPONSE);
    check(&p, "pair, response");
    // Held is drawn from its own tree (ST5 lane C).
    p.view = View::Intercept;
    assert_eq!(view_of(&p).chain(), p.focus_chain());
}

/// Every action a node offers resolves to an `Action` through the view,
/// and the focus path's deepest node is the selected row.
#[test]
fn every_node_action_resolves() {
    let all = mock_rows();
    let (_, p) = proxy_over(&all, 3, true);
    let v = view_of(&p);
    let tree = v.tree();
    assert_eq!(tree.problems(), [], "build problems");
    let mut n = 0;
    for node in tree.preorder() {
        for a in &node.actions {
            assert!(
                v.resolve(node.id, a.name.as_str()).is_some(),
                "{} on {:?}",
                a.name.as_str(),
                node.key
            );
            n += 1;
        }
    }
    assert!(n > 10, "sorts, layouts, divider ({n})");
    let focus = v.focus();
    let Some(last) = focus.last() else {
        panic!("empty focus path");
    };
    assert_eq!(last.key, hexe_core::tree::NodeKey::History(HistoryId(4)));
    assert!(last.state.contains(hexe_core::tree::NodeState::SELECTED));
}

/// The tree of the mock list, #4 selected, in the snapshot format.
#[test]
fn tree_snapshot() {
    let all = mock_rows();
    let (_, mut p) = proxy_over(&all, 3, true);
    p.table.set_view_rows(6, None);
    let v = view_of(&p);
    insta::assert_snapshot!("tree__traffic__proxy_list", crate::tree::snapshot(v.tree()));
}

/// The drawn table: its rows are nodes in the layout map, a heading's
/// click sorts through its node's gesture.
#[test]
fn the_drawn_table_places_rows_and_sorts_by_heading() {
    let all = mock_rows();
    let (_, p) = proxy_over(&all, 3, true);
    let mut state = state_with(p);
    let (screen, hits) = draw(&mut state, 120, 30);
    let header_y = screen
        .lines()
        .position(|l| l.contains("Path ") && l.contains("Status"))
        .unwrap_or_else(|| panic!("no header:\n{screen}"));
    let line = screen.lines().nth(header_y).unwrap_or_default();
    let x = line.find("Status").unwrap_or_default();
    let x = line[..x].chars().count();
    let y = u16::try_from(header_y).unwrap_or_default();
    assert_eq!(
        hits.hit(u16::try_from(x + 1).unwrap_or_default(), y),
        Some(&HitTarget::Button(Box::new(Action::History(
            HistoryAction::SortBy(HistoryColumn::Status)
        )))),
        "{screen}"
    );
    let rows = hits
        .layout()
        .iter()
        .filter(|(r, _, p)| *p == crate::ui::roles::Part::Body && r.height == 1 && r.y > y)
        .count();
    assert!(rows >= 10, "rows in the layout map ({rows})");
}

/// The header row of the lens list at 80×24 over the mock rows, sorted by
/// `sort` (ST5: the Table role draws it from the `ColumnHeader` values).
fn header_with(sort: Option<HistoryColumn>, plain: bool) -> String {
    let all = mock_rows();
    let (fake, mut p) = proxy_over(&all, 3, true);
    if let Some(c) = sort {
        p.table.sort_by(c, Some(&fake));
        serve(&mut p, &fake, &all);
    }
    let mut app = crate::testkit::App::with_state(state_with(p), 80, 24);
    app.lens();
    if plain {
        app.plain_glyphs();
    }
    let screen = app.screen();
    match screen
        .lines()
        .find(|l| l.contains("Method") && l.contains('#'))
    {
        Some(l) => l.to_owned(),
        None => panic!("no header:\n{screen}"),
    }
}

/// QA-2755 (moved from `lens_list_tests.rs`, ST5): the sorted column's
/// heading carries its arrow, the default order included; plain glyphs
/// draw `^`/`v`; a second click reverses.
#[test]
fn the_sort_arrow_marks_every_sort() {
    let home = header_with(None, false);
    assert!(home.contains("#▲") && !home.contains('▼'), "{home}");
    let s = header_with(Some(HistoryColumn::Status), false);
    assert!(s.contains("Status▲") || s.contains("Status▼"), "{s}");
    assert!(!s.contains("#▲") && !s.contains("#▼"), "{s}");
    let s = header_with(None, true);
    assert!(s.contains("#^"), "{s}");
}

/// Playtest B3 (moved, ST5): a newest-first table says so (`#▼`); the
/// Logger's keeps `#` ascending.
#[test]
fn a_newest_first_table_marks_the_descending_order() {
    use hexe_core::history::SortDir::{Asc, Desc};
    let all = mock_rows();
    let fake = Fake::default();
    let p = loaded_newest_first(&all, &fake);
    assert_eq!(p.table.sort(), (HistoryColumn::Id, Desc));
    let mut app = crate::testkit::App::with_state(state_with(p), 80, 24);
    app.lens();
    let screen = app.screen();
    let header = screen
        .lines()
        .find(|l| l.contains("Method") && l.contains('#'))
        .unwrap_or_default();
    assert!(header.contains("#▼") && !header.contains('▲'), "{screen}");
    assert_eq!(
        HistoryTable::default().default_sort(),
        (HistoryColumn::Id, Asc),
        "the Logger and Target's contents keep # ascending"
    );
}

/// NODASHBOARD-12: the tree offers HEXE's browser only while the screen
/// does: not while the proxy is stopped.
#[test]
fn a_stopped_proxy_offers_no_browser() {
    use crate::testkit::engine::notices;
    let mut p = Proxy::default();
    p.table.on_changed(0, None);
    let offered = |p: &Proxy| {
        view_of(p).tree().preorder().any(|n| {
            n.actions
                .iter()
                .any(|a| a.name.as_str() == "browser.launch")
        })
    };
    assert!(offered(&p));
    let now = Instant::now();
    p.on_notice(
        &notices::stopped("127.0.0.1:8080", "port in use"),
        None,
        now,
    );
    assert!(!offered(&p));
    p.on_notice(&notices::running("127.0.0.1:8080"), None, now);
    assert!(offered(&p));
}
