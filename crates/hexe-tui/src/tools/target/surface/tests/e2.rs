//! MAP-E2 (`docs/ux/map.md` §31): the hosts page on the left bar and its
//! one cursor with the rows, the service-kind checklist, visited against
//! found as a node state and as chips, the action row over the card, the
//! narrow layouts. By keyboard and by mouse, through the app.

use hexe_core::tree::{NodeState, Role};

use super::super::super::kinds::{Kind, Seen};
use super::super::super::{SURF_CARD, SURF_PREVIEW, SURF_TREE};
use super::*;
use crate::tools::{AppRequest, ToolCx};

fn target(a: &App) -> &Target {
    a.state.tools[ToolId::Target.index()]
        .as_any()
        .and_then(|t| t.downcast_ref::<Target>())
        .expect("the Target tool")
}

fn target_mut(a: &mut App) -> &mut Target {
    a.state.tools[ToolId::Target.index()]
        .as_any_mut()
        .and_then(|t| t.downcast_mut::<Target>())
        .expect("the Target tool")
}

/// The label of the host the rows pane lists.
fn shown_host(a: &App) -> String {
    let s = &target(a).surface;
    s.shown_top()
        .and_then(|i| s.rows().get(i))
        .map(|r| r.label.clone())
        .unwrap_or_default()
}

fn selected(a: &App) -> String {
    target(a)
        .surface
        .selected_row()
        .map(|r| r.label.clone())
        .unwrap_or_default()
}

fn act(a: &mut App, cmd: TargetCmd) {
    a.act(Action::Target(cmd));
    a.settle();
}

/// The whole window's tree (the Map and its page on the left bar).
fn window_tree(a: &App) -> String {
    let view = a.state.window_view().expect("a view");
    crate::tree::snapshot(view.tree())
}

#[test]
fn the_hosts_stand_on_the_left_bar_from_a_hundred_columns() {
    for (w, h) in [(100, 30), (173, 53)] {
        let a = lens_app(mock_on_cart(), w, h);
        let s = a.screen();
        assert!(s.contains("← Places") && s.contains("Map hosts"), "{s}");
        assert!(target(&a).surface.host_only(), "{w}x{h}");
        // The page names the Map's views: the line's switcher is gone.
        assert!(!s.contains("Map ▾ surface"), "{s}");
        assert!(
            s.contains("Scope rules") && s.contains("Credentials"),
            "{s}"
        );
        assert!(s.contains("[x] http(s)"), "{s}");
        // A host is a row of the page, not of the rows pane.
        assert!(!s.contains("▼ shop.acme.test"), "{s}");
        assert!(s.contains("● shop.acme.test"), "{s}");
        assert_screen!(a, "map_e2");
    }
    // Under 100 columns nothing stands on the bar: one column, as before.
    let a = lens_app(mock_on_cart(), 80, 24);
    let s = a.screen();
    assert!(!target(&a).surface.host_only());
    assert!(!s.contains("← Places"), "{s}");
    assert!(s.contains("▼ shop.acme.test"), "{s}");
    assert!(s.contains("Map ▾ surface"), "{s}");
}

#[test]
fn the_card_stands_beside_the_rows_from_118_columns_and_under_them_below() {
    let row_of = |s: &str, text: &str| {
        s.lines()
            .position(|l| l.contains(text))
            .unwrap_or_else(|| panic!("{text}:\n{s}"))
    };
    // 118 columns: the Map's area is 93 cells, the card beside the rows
    // (its line on the context line's row).
    let a = lens_app(mock_on_cart(), 118, 40);
    let s = a.screen();
    assert!(row_of(&s, "endpoint") < row_of(&s, "• visited"), "{s}");
    // One column less: the card under the rows, its line a rule.
    let a = lens_app(mock_on_cart(), 117, 40);
    let s = a.screen();
    assert!(row_of(&s, "• visited") < row_of(&s, "endpoint"), "{s}");
    assert!(s.contains("→ Recast"), "{s}");
    // 100×30: the rows, then the card with its action row.
    let a = lens_app(mock_on_cart(), 100, 30);
    let s = a.screen();
    assert!(row_of(&s, "• visited") < row_of(&s, "endpoint"), "{s}");
    assert!(row_of(&s, "endpoint") < row_of(&s, "→ Recast"), "{s}");
}

#[test]
fn one_cursor_walks_the_hosts_and_goes_into_their_rows() {
    let mut a = lens_app(mock_target(), 160, 45);
    let first = shown_host(&a);
    assert_eq!(first, "shop.acme.test");
    // The Map opens with the keys on the rows: down goes into them.
    assert!(!target(&a).keys_on_page());
    a.keys("down");
    a.settle();
    assert_eq!(selected(&a), "22 ssh", "{}", a.screen());
    // Left from a service row: its host, and the keys are on the page.
    a.keys("left");
    a.settle();
    assert_eq!(selected(&a), "shop.acme.test");
    assert!(target(&a).keys_on_page());
    assert_eq!(a.chain().first(), Some(&crate::keymap::Context::MapTree));
    // Down walks the hosts; the rows follow.
    a.keys("down");
    a.settle();
    assert_eq!(shown_host(&a), "fs01.corp.acme.test");
    let s = a.screen();
    assert!(s.contains("smb 445"), "{s}");
    assert!(!s.contains("https 443"), "the other host's rows: {s}");
    // Left folds nothing on the page.
    a.keys("left");
    a.settle();
    assert_eq!(selected(&a), "fs01.corp.acme.test");
    assert!(a.screen().contains("smb 445"), "{}", a.screen());
    // Right (and Enter) go into the shown host's rows.
    a.keys("right");
    a.settle();
    assert!(!target(&a).keys_on_page());
    assert_eq!(shown_host(&a), "fs01.corp.acme.test");
    assert_ne!(selected(&a), "fs01.corp.acme.test");
    // The rows never leave the shown host.
    a.keys("up up up up up up");
    a.settle();
    assert_eq!(shown_host(&a), "fs01.corp.acme.test");
    a.keys("end");
    a.settle();
    assert_eq!(shown_host(&a), "fs01.corp.acme.test");
}

#[test]
fn tab_goes_page_rows_preview_sections_and_round() {
    let mut a = lens_app(mock_on_cart(), 160, 45);
    {
        let t = target_mut(&mut a);
        t.card_sync(None);
        let c = super::card::cart_card();
        t.card_land_for_test(c);
        t.card_record_for_test(super::card::record(23));
    }
    a.state.dirty = true;
    a.settle();
    let stop = |a: &App| {
        let t = target(a);
        (t.keys_on_page(), t.surface_panes.focus())
    };
    assert_eq!(stop(&a), (false, SURF_TREE));
    let mut seen = Vec::new();
    for _ in 0..4 {
        a.keys("tab");
        a.settle();
        seen.push(stop(&a));
    }
    assert_eq!(
        seen,
        [
            (false, SURF_PREVIEW),
            (false, SURF_CARD),
            (true, SURF_TREE),
            (false, SURF_TREE)
        ]
    );
    // And back the other way; the selection never moved.
    a.keys("shift+tab");
    a.settle();
    assert_eq!(stop(&a), (true, SURF_TREE));
    assert_eq!(selected(&a), "cart");
}

#[test]
fn the_mouse_picks_a_host_a_kind_and_places() {
    let mut a = lens_app(mock_target(), 160, 45);
    let (x, y) = a.find_text("fs01.corp.acme.test");
    a.click(x, y);
    a.settle();
    assert_eq!(shown_host(&a), "fs01.corp.acme.test");
    assert!(target(&a).keys_on_page());
    assert!(a.screen().contains("smb 445"), "{}", a.screen());
    // A double click goes into its rows.
    a.dbl(x, y);
    a.settle();
    assert!(!target(&a).keys_on_page());
    assert_eq!(shown_host(&a), "fs01.corp.acme.test");
    // A row of the rows pane takes the keys back with a click.
    a.click(x, y);
    a.settle();
    let (rx, ry) = a.find_text("smb 445");
    a.click(rx, ry);
    a.settle();
    assert!(!target(&a).keys_on_page());
    assert_eq!(selected(&a), "445 smb");
    // The checklist: unchecking smb hides the smb services.
    let (kx, ky) = a.find_text("[x] smb");
    a.click(kx, ky);
    a.settle();
    assert_eq!(target(&a).tree.filter.kinds_off, Kind::Smb.bit());
    let s = a.screen();
    assert!(s.contains("[ ] smb"), "{s}");
    assert!(!s.contains("smb 445"), "{s}");
    let (kx, ky) = a.find_text("[ ] smb");
    a.click(kx, ky);
    a.settle();
    assert_eq!(target(&a).tree.filter.kinds_off, 0);
    a.click(x, y);
    a.settle();
    assert_eq!(shown_host(&a), "fs01.corp.acme.test");
    assert!(a.screen().contains("smb 445"), "{}", a.screen());
    // `← Places`: the places come back, the hosts go back into the rows.
    let (px, py) = a.find_text("← Places");
    a.click(px, py);
    a.settle();
    let s = a.screen();
    assert!(!s.contains("Map hosts"), "{s}");
    assert!(!target(&a).surface.host_only());
    assert!(s.contains("fs01.corp.acme.test"), "{s}");
    // The chips' row offers the way back.
    let (hx, hy) = a.find_text("‹ Hosts");
    a.click(hx, hy);
    a.settle();
    assert!(a.screen().contains("Map hosts"), "{}", a.screen());
    assert!(target(&a).surface.host_only());
    // The Map's other views are one click away at the page's bottom.
    let (sx, sy) = a.find_text("Scope rules");
    a.click(sx, sy);
    a.settle();
    assert_eq!(target(&a).view, View::Scope);
}

#[test]
fn visited_and_found_are_a_state_a_mark_and_a_filter() {
    let mut a = lens_app(mock_on_cart(), 160, 45);
    let s = a.screen();
    assert!(s.contains("• cart"), "{s}");
    assert!(s.contains("◌ debug  found by ffuf 403"), "{s}");
    // The chips count the shown host's paths.
    assert!(s.contains("• visited 14") && s.contains("◌ found 2"), "{s}");
    // In the tree it is a state, not text.
    let state_of = |a: &App, label: &str| {
        let view = a.state.window_view().expect("a view");
        view.tree()
            .nodes()
            .iter()
            .find(|n| n.role == Role::TreeItem && n.label.text == label)
            .map(|n| n.state)
            .unwrap_or_else(|| panic!("no {label}"))
    };
    assert!(state_of(&a, "cart").contains(NodeState::VISITED));
    assert!(!state_of(&a, "debug").contains(NodeState::VISITED));
    // A service is neither.
    assert!(!state_of(&a, "https 443").contains(NodeState::VISITED));
    // `◌ found`: only what a tool found, and the folders leading there.
    let (x, y) = a.find_text("◌ found 2");
    a.click(x, y);
    a.settle();
    assert_eq!(target(&a).tree.filter.seen, Seen::Found);
    let s = a.screen();
    assert!(s.contains("debug") && s.contains("/backup"), "{s}");
    assert!(!s.contains("orders") && !s.contains("/login"), "{s}");
    // `• visited`: the requested ones.
    act(&mut a, TargetCmd::MapSeen(Seen::Visited));
    let s = a.screen();
    assert!(s.contains("orders") && !s.contains("debug"), "{s}");
    assert!(!s.contains("/backup"), "{s}");
    // `all` again (the filter's clear resets it too).
    act(
        &mut a,
        TargetCmd::Filter(super::super::super::actions::TreeToggle::Clear),
    );
    assert_eq!(target(&a).tree.filter.seen, Seen::All);
    assert!(a.screen().contains("debug"), "{}", a.screen());
}

#[test]
fn the_marks_read_without_colour_and_with_plain_glyphs() {
    let mut a = lens_app(mock_on_cart(), 160, 45);
    let none = a.styled_at(Depth::None);
    assert!(
        none.contains("• cart") && none.contains("◌ debug"),
        "{none}"
    );
    insta::assert_snapshot!("map_e2_160x45_none", none);
    // Plain glyphs: `+` and `?` (the scope marks own `*` and `o`).
    assert_eq!(
        super::super::super::surface_render::seen_glyph(true, true),
        "+"
    );
    assert_eq!(
        super::super::super::surface_render::seen_glyph(false, true),
        "?"
    );
}

#[test]
fn the_action_row_offers_what_the_row_can_do() {
    let labels = |a: &App| -> Vec<(String, bool)> {
        let view = a.state.window_view().expect("a view");
        let tree = view.tree();
        tree.nodes()
            .iter()
            .find(|n| n.role == Role::Toolbar && n.label.text == "Actions")
            .map(|bar| {
                tree.children(bar)
                    .iter()
                    .map(|n| (n.label.text.clone(), n.state.contains(NodeState::DISABLED)))
                    .collect()
            })
            .unwrap_or_default()
    };
    let on = |v: &[(&str, bool)]| -> Vec<(String, bool)> {
        v.iter().map(|(l, d)| ((*l).to_owned(), *d)).collect()
    };
    // A requested path.
    let a = lens_app(mock_on_cart(), 173, 53);
    assert_eq!(
        labels(&a),
        on(&[
            ("→ Recast", false),
            ("→ Ritual", false),
            ("Traffic", false),
            ("Copy URL", false),
            ("Exclude", false),
            ("Points", false),
        ])
    );
    let s = a.screen();
    for word in [
        "→ Recast",
        "→ Ritual",
        "Traffic",
        "Copy URL",
        "× Exclude",
        "Points",
    ] {
        assert!(s.contains(word), "{word}: {s}");
    }
    // A path a tool found: nothing to show in Traffic, no points.
    let mut t = mock_target();
    select(&mut t, "debug");
    let a = lens_app(t, 173, 53);
    let got = labels(&a);
    assert!(got.contains(&("Traffic".to_owned(), true)), "{got:?}");
    assert!(got.contains(&("Points".to_owned(), true)), "{got:?}");
    // A service that is not a web service: no URL to copy, Run instead.
    let mut t = mock_target();
    select(&mut t, "445 smb");
    let a = lens_app(t, 173, 53);
    let got: Vec<String> = labels(&a).into_iter().map(|(l, _)| l).collect();
    assert!(got.contains(&"Run…".to_owned()), "{got:?}");
    assert!(
        !got.iter().any(|l| l == "Copy URL" || l == "→ Recast"),
        "{got:?}"
    );
    // A host.
    let a = lens_app(mock_target(), 173, 53);
    let got: Vec<String> = labels(&a).into_iter().map(|(l, _)| l).collect();
    assert_eq!(got[..3], ["Traffic", "Exclude", "Run…"], "{}", a.screen());
}

#[test]
fn the_action_row_runs_by_mouse_and_never_sends() {
    // `Points`: the path's newest request opens in Recast with its
    // insertion points (a pivot; nothing is sent).
    let mut t = mock_on_cart();
    let mut cx = ToolCx::default();
    let _ = t.handle_with(
        &Action::Target(TargetCmd::MapInsertionPoints),
        None,
        &mut cx,
    );
    let reqs = cx.take_requests();
    let pivot = reqs.iter().find_map(|r| match r {
        AppRequest::Run(a) => match &**a {
            Action::Pivot(p) => Some((**p).clone()),
            _ => None,
        },
        _ => None,
    });
    assert!(
        matches!(
            pivot,
            Some(hexe_core::graph::PivotAction::RevealInsertion(_))
        ),
        "{reqs:?}"
    );
    // A host has no request to show points on: it says so.
    let mut t = mock_target();
    select(&mut t, "shop.acme.test");
    let mut cx = ToolCx::default();
    let _ = t.handle_with(
        &Action::Target(TargetCmd::MapInsertionPoints),
        None,
        &mut cx,
    );
    assert!(cx.take_requests().iter().any(
        |r| matches!(r, AppRequest::Toast(s, _) if s == "Select a path with a request first")
    ));
    // Every button of the row is a node whose press is its action.
    let a = lens_app(mock_on_cart(), 173, 53);
    for (word, want) in [
        ("→ Ritual", Action::SendToRitual),
        ("Copy URL", Action::CopyUrl),
        ("× Exclude", Action::Target(TargetCmd::Exclude)),
        ("Points", Action::Target(TargetCmd::MapInsertionPoints)),
    ] {
        let (x, y) = a.find_text(word);
        let hits = a.hits();
        assert!(hits.node_at(x, y).is_some(), "{word} is not a node");
        let hit = hits
            .lowered()
            .rev()
            .find(|(r, _)| r.contains(ratatui::layout::Position::new(x, y)))
            .map(|(_, t)| t.clone());
        assert_eq!(
            hit,
            Some(crate::hit::HitTarget::Button(Box::new(want))),
            "{word}"
        );
    }
}

#[test]
fn the_row_gives_way_and_recast_never_drops() {
    // 100×30: the card is under the rows, 75 cells wide.
    let a = lens_app(mock_on_cart(), 100, 30);
    let s = a.screen();
    assert!(s.contains("→ Recast"), "{s}");
    // A narrow card (the splitter dragged): the rare verbs go first.
    let mut t = mock_on_cart();
    t.surface_pct = Some(75);
    let a = lens_app(t, 150, 45);
    let s = a.screen();
    assert!(s.contains("→ Recast"), "{s}");
    assert!(!s.contains("Points"), "{s}");
}

#[test]
fn the_window_tree_has_the_page_the_chips_and_the_action_row() {
    let a = lens_app(mock_on_cart(), 160, 45);
    let tree = window_tree(&a);
    for want in [
        "Button \"Places\"",
        "Status \"Hosts\"",
        "CheckBox \"smb\"",
        "List \"Hosts\"",
        "Toolbar \"Paths shown\"",
        "Toolbar \"Actions\"",
        "map.seen.found",
        "map.kind.smb",
        "map.places",
        "map.insertion_points",
    ] {
        assert!(tree.contains(want), "{want}:\n{tree}");
    }
    insta::assert_snapshot!("tree__map__e2_window_160x45", tree);
}

#[test]
fn the_page_scrolls_by_the_wheel_and_follows_the_selection() {
    // The mock: three hosts fit; the window stays at the top.
    let t = mock_target();
    assert_eq!(t.surface.tops().len(), 3);
    assert_eq!(t.surface.tops_window(2), 0);
    let mut t = mock_target();
    select(&mut t, "cdn.acme.test");
    // The shown host is kept in view…
    assert_eq!(t.surface.tops_window(2), 1);
    // …until the wheel moves the page, which then stays put.
    t.surface.note_tops_drawn(1, 2);
    t.surface.scroll_tops(-1, 2);
    assert_eq!(t.surface.tops_window(2), 0);
    // A selection brings it back.
    select(&mut t, "cdn.acme.test");
    assert_eq!(t.surface.tops_window(2), 1);
}

#[test]
fn a_large_map_waits_for_a_key_before_it_opens_a_host() {
    use super::super::super::page::AUTO_OPEN_ROWS;
    let t = super::offthread::many_hosts(i64::try_from(AUTO_OPEN_ROWS).unwrap_or(0) + 50);
    let mut a = lens_app(t, 160, 45);
    assert!(target(&a).surface.host_only());
    assert!(target(&a).shown_host_closed(), "{}", a.screen());
    // The rows pane says how to open it.
    let s = a.screen();
    assert!(s.contains("opens this host"), "{s}");
    act(&mut a, TargetCmd::MapHosts);
    a.keys("enter");
    a.settle();
    assert!(!target(&a).shown_host_closed(), "{}", a.screen());
}

#[test]
fn the_card_puts_the_message_over_the_sections_from_a_hundred_columns() {
    use super::super::super::card_render::card_parts;
    let mut a = lens_app(mock_on_cart(), 160, 45);
    {
        let t = target_mut(&mut a);
        t.card_sync(None);
        let c = super::card::cart_card();
        t.card_land_for_test(c);
        t.card_record_for_test(super::card::record(23));
    }
    a.state.dirty = true;
    a.settle();
    let rect = ratatui::layout::Rect::new(0, 0, 80, 40);
    let p = card_parts(target(&a), rect);
    let preview = p.preview.expect("a preview");
    assert_eq!(p.bar.y, 1);
    assert!(preview.y < p.list.y, "{p:?}");
    assert!(u32::from(p.list.height) * 100 <= 38 * 35, "{p:?}");
    // Under 100 columns the opened card keeps its sections first.
    target_mut(&mut a).level = crate::shell::levels::Level::One;
    let p = card_parts(target(&a), rect);
    assert!(p.preview.expect("a preview").y > p.list.y, "{p:?}");
}

/// TRAFFICVIEW-1: the wheel over the page's hosts goes down and up (it
/// only went down: both actions had one name).
#[test]
fn the_wheel_scrolls_the_hosts_both_ways() {
    let mut a = lens_app(super::offthread::many_hosts(120), 160, 45);
    // The page alone: the card beside it fills in as its rows land.
    let page = |a: &App| -> Vec<String> {
        let screen = a.screen();
        screen
            .lines()
            .map(|l| l.chars().take(30).collect())
            .collect()
    };
    let top = page(&a);
    let (x, y) = a.find_text("Map hosts");
    a.wheel(x, y + 6, 3).settle();
    assert_ne!(page(&a), top, "down");
    a.wheel(x, y + 6, -3).settle();
    assert_eq!(page(&a), top, "and back up");
}
