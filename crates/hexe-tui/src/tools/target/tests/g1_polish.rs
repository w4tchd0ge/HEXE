//! G1+ polish (`target.md` §14, QA-60..63): T9 coverage by rule shape,
//! `a` on an excluded item, the `no rule` reason, the bound notes beside
//! the legend, numeric host order, the legacy-keyboard Ritual hint, the
//! empty states and the dialog and deck snapshots.

use hexe_core::scope::PathMatcher;
use hexe_core::sitemap::MAX_DEPTH;

use super::*;
use crate::testkit::assert_styled;
use crate::theme::Theme;
use crate::tools::target::change::path_covers;

fn expanded() -> Target {
    let api = Fake::default();
    let mut t = loaded();
    select(&mut t, "https://shop.test");
    cmd(&mut t, &api, TargetCmd::ExpandAll);
    t
}

/// A rule on `shop.test` (any protocol and port) with path `path`.
fn shop_rule(path: &str) -> ScopeRule {
    ScopeRule::host("shop.test")
        .unwrap()
        .with_path(path)
        .unwrap()
}

fn with_scope(t: &mut Target, api: &Fake, scope: Scope) {
    *api.scope.borrow_mut() = scope;
    notice(t, api, EngineNotice::ScopeChanged);
}

// ---- T9 (§14 #1) ------------------------------------------------------------------

/// A hand-written regex that matches both sample paths (the item and one
/// path below it) never counts as covering: `re:/static(/x)?$` matches
/// `/static` and `/static/x` but not `/static/app.css`, so `e` must add
/// the exclude, never toast `Already excluded`.
#[test]
fn a_look_alike_regex_never_counts_as_covering() {
    let api = Fake::default();
    // `/static` as a row of its own on the Map (not folded into its file).
    let mut t = super::g1_fix::unfolded();
    with_scope(
        &mut t,
        &api,
        Scope::new()
            .include(ScopeRule::host("shop.test").unwrap())
            .exclude(shop_rule("re:/static(/x)?$")),
    );
    select(&mut t, "static");
    let reqs = cmd(&mut t, &api, TargetCmd::Exclude);
    assert_eq!(toasts(&reqs), ["Excluded · shop.test/static · u undoes"]);
    assert_eq!(api.last_scope().exclude.len(), 2);
    // Include side: the look-alike does not make `a` a no-op either.
    let api = Fake::default();
    let mut t = expanded();
    with_scope(
        &mut t,
        &api,
        Scope::new().include(shop_rule("re:/api(/x)?$")),
    );
    select(&mut t, "api");
    let reqs = cmd(&mut t, &api, TargetCmd::Include);
    assert_eq!(toasts(&reqs), ["In scope · shop.test/api · u undoes"]);
    // A real subtree rule still covers what is below it.
    select(&mut t, "users");
    let reqs = cmd(&mut t, &api, TargetCmd::Include);
    assert_eq!(toasts(&reqs), ["Already in scope · shop.test/api/users"]);
}

#[test]
fn path_coverage_goes_by_shape() {
    let p = |s: &str| -> PathMatcher { s.parse().unwrap() };
    let sub = |s: &str| PathMatcher::subtree(s).unwrap();
    // Any covers everything; nothing narrower covers Any.
    assert!(path_covers(&PathMatcher::Any, &sub("/api")));
    assert!(!path_covers(&p("/api"), &PathMatcher::Any));
    assert!(!path_covers(&sub("/api"), &PathMatcher::Any));
    // Prefix rules.
    assert!(path_covers(&p("/ap"), &sub("/api")));
    assert!(path_covers(&p("/api"), &p("/api/users")));
    assert!(!path_covers(&p("/api/"), &p("/api")));
    // Subtree rules: the root and below, never a sibling sharing the prefix.
    assert!(path_covers(&sub("/api"), &sub("/api")));
    assert!(path_covers(&sub("/api"), &sub("/api/users")));
    assert!(path_covers(&sub("/api"), &p("/api/users")));
    assert!(
        !path_covers(&sub("/api"), &p("/api")),
        "/api-x is not below"
    );
    assert!(!path_covers(&sub("/api"), &sub("/apis")));
    assert!(!path_covers(&sub("/api/users"), &sub("/api")));
    // Hand-written regexes never cover.
    for re in ["re:/static(/x)?$", "re:/.*", "re:/api(/.*)?$"] {
        assert!(!path_covers(&p(re), &sub("/static")), "{re}");
        assert!(!path_covers(&p(re), &p("/static")), "{re}");
    }
}

// ---- QA-60 ------------------------------------------------------------------------

#[test]
fn add_to_scope_on_an_excluded_item_says_the_exclude_wins() {
    let api = Fake::default();
    let mut t = expanded();
    select(&mut t, "api");
    cmd(&mut t, &api, TargetCmd::Include);
    cmd(&mut t, &api, TargetCmd::Exclude);
    let before = api.last_scope();
    let reqs = cmd(&mut t, &api, TargetCmd::Include);
    assert_eq!(toasts(&reqs), ["Excluded by a rule · remove it first"]);
    assert_eq!(api.last_scope(), before, "nothing added");
    // Below the excluded item too.
    select(&mut t, "users");
    let reqs = cmd(&mut t, &api, TargetCmd::Include);
    assert_eq!(toasts(&reqs), ["Excluded by a rule · remove it first"]);
    // A disabled exclude does not block.
    let mut s = api.last_scope();
    s.exclude[0].enabled = false;
    with_scope(&mut t, &api, s);
    select(&mut t, "api");
    let reqs = cmd(&mut t, &api, TargetCmd::Include);
    assert_eq!(toasts(&reqs), ["Already in scope · shop.test/api"]);
}

// ---- QA-62 ------------------------------------------------------------------------

#[test]
fn remove_from_scope_says_no_rule_without_an_include() {
    let api = Fake::default();
    let mut t = expanded();
    with_scope(&mut t, &api, Scope::new().exclude(shop_rule("/missing")));
    select(&mut t, "api");
    let disabled = |t: &Target| {
        t.context_menu(&MenuTarget::Keyboard)
            .unwrap()
            .item(&Action::Target(TargetCmd::RemoveFromScope))
            .unwrap()
            .disabled
    };
    assert_eq!(disabled(&t), Some("no rule"));
    let reqs = cmd(&mut t, &api, TargetCmd::RemoveFromScope);
    assert_eq!(toasts(&reqs), ["No rule adds this item"]);
    // With a host include, the same item is in by a broader rule.
    with_scope(
        &mut t,
        &api,
        Scope::new()
            .include(ScopeRule::host("shop.test").unwrap())
            .exclude(shop_rule("/missing")),
    );
    assert_eq!(disabled(&t), Some("broader rule"));
}

// ---- QA-63 ------------------------------------------------------------------------

/// The Map header's note in `room` cells for `map` (ST0.d, QA-2776).
fn note_text(map: &SiteMap, unconstrained: bool, room: usize) -> String {
    let facts = crate::tools::target::surface_render::NoteFacts {
        unconstrained,
        clipped: map.is_clipped() && !map.is_truncated(),
        plain: false,
    };
    crate::tools::target::surface_render::map_note(&facts, room, &Theme::default())
        .iter()
        .map(|s| s.content.as_ref())
        .collect()
}

/// One deep or long path clips that path only: the map is not "full",
/// keeps growing, and the Map's header says so after the legend (ST0.d:
/// the classic Site map's bottom note, QA-2776).
#[test]
fn one_hostile_path_clips_itself_not_the_map() {
    let deep: String = (0..MAX_DEPTH + 40).map(|_| "/deep").collect();
    let long = format!("/{}", "x".repeat(5_000));
    let mut rows = fixture();
    rows.push(shop(20, &deep, 200, MimeKind::Html));
    rows.push(shop(21, &long, 200, MimeKind::Html));
    let mut map = map_of(&rows, &everything());
    assert!(map.is_clipped());
    assert!(!map.is_truncated(), "one request never fills the map");
    let before = map.len();
    map.insert(&shop(22, "/later", 200, MimeKind::Html), &everything());
    assert_eq!(map.len(), before + 1, "the map keeps growing");
    assert_eq!(
        note_text(&map, true, 54),
        "No rules · all in scope · Long paths cut"
    );
    assert_eq!(
        note_text(&map, true, 36),
        "No rules · all in scope · Paths cut"
    );
    assert_eq!(note_text(&map, true, 26), "No rules · all in scope");
    assert_eq!(note_text(&map, false, 26), "● in scope · ○ partly");
    assert_eq!(
        note_text(&map, false, 33),
        "● in scope · ○ partly · Paths cut"
    );
    // Too narrow for the legend: the short path note alone, then nothing.
    assert_eq!(note_text(&map, false, 12), "Paths cut");
    assert_eq!(note_text(&map, false, 8), "");
    // A full map says so on its own cap row (`Map full`), not here.
    let mut full = SiteMap::with_cap(5);
    for r in fixture() {
        full.insert(&r, &everything());
    }
    assert!(full.is_truncated());
    assert_eq!(note_text(&full, false, 60), "● in scope · ○ partly");
    // An unclipped map: the legend only.
    assert_eq!(
        note_text(&map_of(&fixture(), &everything()), true, 60),
        "No rules · all in scope"
    );
}

// ---- host order -------------------------------------------------------------------

#[test]
fn hosts_sort_numerically_v4_then_v6_then_names() {
    let hosts = [
        "b.test",
        "127.10.9.1",
        "::1",
        "127.10.5.50",
        "a.test",
        "127.10.5.5",
        "10.0.0.2",
        "fe80::1",
        "127.10.6.1",
    ];
    let rows: Vec<_> = hosts
        .iter()
        .enumerate()
        .map(|(i, h)| row(i as i64 + 1, Scheme::Http, h, 80, "/"))
        .collect();
    let mut t = Target::default();
    t.tree.set_map(map_of(&rows, &everything()));
    t.surface_refresh();
    // The Map's host rows.
    let hosts: Vec<&str> = t
        .surface
        .rows()
        .iter()
        .filter(|r| r.host)
        .map(|r| r.label.as_str())
        .collect();
    assert_eq!(
        hosts,
        [
            "10.0.0.2",
            "127.10.5.5",
            "127.10.5.50",
            "127.10.6.1",
            "127.10.9.1",
            "::1",
            "fe80::1",
            "a.test",
            "b.test",
        ]
    );
}

// ---- legacy keyboard hint ---------------------------------------------------------

// ---- empty states (§14 #3, #4) -----------------------------------------------------

// ---- snapshots (§14 #5) ------------------------------------------------------------

#[test]
fn snapshot_first_include_dialog() {
    let api = Fake::default();
    let mut t = expanded();
    select(&mut t, "api");
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::Include));
    let [AppRequest::Confirm(d)] = reqs.as_slice() else {
        panic!("{reqs:?}")
    };
    let d = d.clone();
    let mut app = app_with(t, 80, 24);
    app.request(AppRequest::Confirm(d));
    app.settle();
    assert!(app.screen().contains(START), "{}", app.screen());
    assert_styled!(app, "target_first_include");
}
