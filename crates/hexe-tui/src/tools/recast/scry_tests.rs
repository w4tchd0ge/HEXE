//! Scry on the lens shell's Recast (P0.6 merge): anchor A badged on the
//! attempts strip, the tab switcher and the bench while another tab is
//! shown, the response rule, and the group's position line when A is in
//! another member.

use super::*;

fn lens_at(r: Recast, w: u16, h: u16) -> App {
    let mut app = App::with_state(app_with(r), w, h);
    app.lens();
    app
}

/// [`tabs_for_scry`] with anchor A on tab 1's second attempt (the `404`).
fn anchored() -> Recast {
    let mut r = tabs_for_scry();
    r.scry_anchor_changed(Some("recast:1:1"));
    r
}

#[tokio::test]
async fn the_attempt_that_is_a_is_badged_in_the_strip_and_the_rule() {
    let mut r = anchored();
    let first = r.set.tabs().first().map(RecastTab::id);
    if let Some(id) = first {
        r.set.activate(id);
    }
    let strip = render::attempts_marked(active(&r), r.anchor_attempt(TabId(1)))
        .map(|a| a.items.iter().map(|i| i.anchor).collect::<Vec<_>>());
    assert_eq!(strip, Some(vec![false, true]));
    let app = lens_at(r, 120, 40);
    let screen = app.screen();
    assert!(screen.contains("2 404 A"), "{screen}");
    assert!(screen.contains("Response · A"), "{screen}");
}

#[tokio::test]
async fn another_tab_holding_a_is_badged_in_the_switcher_and_the_bench() {
    let r = anchored();
    // Tab 2 is shown; tab 1 holds A.
    assert!(r.holds_anchor_elsewhere(TabId(1)));
    assert!(!r.holds_anchor_elsewhere(TabId(2)));
    let bench = render::bench_items(&r);
    assert!(
        bench.first().is_some_and(|b| b.title.ends_with(" ·A")),
        "{bench:?}"
    );
    assert!(bench.get(1).is_some_and(|b| !b.title.contains("·A")));
    let app = lens_at(r, 120, 40);
    let line = app.screen().lines().next().unwrap_or_default().to_owned();
    assert!(line.contains("·A"), "{line}");
}

#[tokio::test]
async fn a_group_names_the_member_that_holds_a() {
    let mut r = anchored();
    let g = match r
        .set
        .new_group(Some("flow"), hexe_core::recast::group::GroupMode::AtOnce)
    {
        Ok(g) => g,
        Err(e) => panic!("{e}"),
    };
    for id in [TabId(1), TabId(2)] {
        assert!(r.set.add_to_group(g, id).is_ok());
    }
    r.set.activate(TabId(2));
    r.restore(r.set.clone());
    r.scry_anchor_changed(Some("recast:1:1"));
    let app = lens_at(r, 120, 40);
    let screen = app.screen();
    assert!(screen.contains("· A in 1"), "{screen}");
}

fn active(r: &Recast) -> &RecastTab {
    match r.set.active() {
        Some(t) => t,
        None => panic!("no tab"),
    }
}
