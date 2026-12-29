//! ST0.d (QA-2776): the Map's column header carries the classic Site
//! map's note: the scope legend (or `No rules · all in scope`) and `Paths
//! cut` when one path was too deep or long for the map, the column
//! title giving way where both do not fit; at 80×24 and 200×60.

use super::*;

/// Mocks 9–12's Target on `cart`, one hostile 5 000-byte path added (the
/// map clips that path only).
fn clipped() -> Target {
    let mut t = mock_target();
    let view = ScopeView::new(Arc::new(scope()), true);
    let mut map = SiteMap::new();
    let mut all = rows();
    let long = format!("/{}", "x".repeat(5_000));
    all.push(summary(
        99,
        "shop.acme.test",
        "GET",
        &long,
        200,
        MimeKind::Html,
    ));
    for r in all {
        map.insert(&r, &view);
    }
    assert!(map.is_clipped() && !map.is_truncated());
    t.tree.set_map(map);
    t.surface_refresh();
    select(&mut t, "cart");
    t
}

/// The screen's tree header line.
fn header(a: &App) -> String {
    a.screen()
        .lines()
        .find(|l| l.contains("• visited"))
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn the_header_says_the_legend_and_paths_cut() {
    for (w, h) in [(80, 24), (200, 60)] {
        let a = lens_app(clipped(), w, h);
        let line = header(&a);
        // One column: the legend and the note. Beside the hosts page
        // (which draws the marks and counts them) the note alone.
        assert!(
            line.contains("● in scope · ○ partly · Long paths cut")
                || (w >= 100 && line.contains("● in scope · ○ partly")),
            "{w}x{h}: {line}"
        );
        // MAP-E2: the chips stand where the title was.
        assert!(line.contains("◌ found"), "{line}");
        assert_screen!(a, "map_st0d_paths_cut");
    }
}

#[test]
fn without_a_rule_the_header_says_all_in_scope() {
    let mut t = clipped();
    t.tree
        .on_scope(ScopeView::new(Arc::new(Scope::new()), true), None);
    t.surface_refresh();
    let a = lens_app(t, 80, 24);
    let line = header(&a);
    assert!(
        line.contains("No rules · all in scope · Long paths cut"),
        "{line}"
    );
}

#[test]
fn an_unclipped_map_shows_the_legend_only() {
    let a = lens_app(mock_on_cart(), 80, 24);
    let line = header(&a);
    assert!(line.contains("● in scope · ○ partly"), "{line}");
    assert!(!line.contains("cut"), "{line}");
}
