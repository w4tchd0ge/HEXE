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
    let mut t = expanded();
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

fn note_text(map: &SiteMap, unconstrained: bool, width: u16) -> String {
    render::tree_note(map, unconstrained, width, &Theme::default())
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
        .unwrap_or_default()
}

/// One deep or long path clips that path only: the map is not "full",
/// keeps growing, and the legend stays on the border.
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
        note_text(&map, true, 60),
        "No rules · all in scope · Long paths cut"
    );
    assert_eq!(
        note_text(&map, true, 42),
        "No rules · all in scope · Paths cut"
    );
    assert_eq!(note_text(&map, true, 32), "No rules · all in scope");
    assert_eq!(note_text(&map, false, 32), "● in scope · ○ partly");
    // The map's own cap is a different story, and says so where it fits.
    let mut full = SiteMap::with_cap(5);
    for r in fixture() {
        full.insert(&r, &everything());
    }
    assert!(full.is_truncated());
    assert_eq!(
        note_text(&full, false, 60),
        "● in scope · ○ partly · Truncated at 5 items"
    );
    assert_eq!(
        note_text(&full, false, 40),
        "● in scope · ○ partly · Map full"
    );
    assert_eq!(note_text(&full, false, 32), "● in scope · ○ partly");
    // An empty map has no line at all.
    assert_eq!(note_text(&SiteMap::new(), true, 60), "");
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
    assert_eq!(
        outline(&t),
        [
            "  http://10.0.0.2",
            "  http://127.10.5.5",
            "  http://127.10.5.50",
            "  http://127.10.6.1",
            "  http://127.10.9.1",
            "  http://[::1]",
            "  http://[fe80::1]",
            "  http://a.test",
            "  http://b.test",
        ]
    );
}

// ---- legacy keyboard hint ---------------------------------------------------------

/// Without the kitty protocol `ctrl+i` is Tab, so the Contents hint names
/// the deliverable `alt+i` (`M-I`); with it, `^I`.
#[test]
fn the_ritual_hint_names_a_deliverable_chord() {
    // ST0.b: classic-only, delete with the classic shell (Site map view; the lens draws Map › surface, map.md §1)
    let mut t = browsing();
    t.map_panes.set_focus(CONTENTS);
    let mut app = classic_app_with(t, 120, 40);
    app.state.enhanced_keyboard = false;
    app.settle();
    let status = app.screen().lines().last().unwrap_or_default().to_owned();
    assert!(status.contains("M-I Ritual"), "{status}");
    assert!(!status.contains("^I"), "{status}");
    app.state.enhanced_keyboard = true;
    app.state.dirty = true;
    app.settle();
    let status = app.screen().lines().last().unwrap_or_default().to_owned();
    assert!(status.contains("^I Ritual"), "{status}");
}

// ---- empty states (§14 #3, #4) -----------------------------------------------------

#[test]
fn empty_states_break_the_listener_and_say_no_hosts() {
    // ST0.b: classic-only, delete with the classic shell (Site map view; the lens draws Map › surface, map.md §1)
    let app = classic_app_with(Target::default(), 80, 24);
    let screen = app.screen();
    assert!(screen.contains("No hosts yet"), "{screen}");
    // 29 cells in a 30-cell pane: broken, so it keeps 1-cell gutters.
    assert!(
        !screen.contains("Browse through 127.0.0.1:8080"),
        "{screen}"
    );
    let lines: Vec<&str> = screen.lines().collect();
    let at = lines
        .iter()
        .position(|l| l.contains("Browse through"))
        .unwrap();
    assert!(lines[at + 1].contains("127.0.0.1:8080"), "{screen}");
    // Contents: nothing to select yet.
    assert_eq!(screen.matches("No hosts yet").count(), 2, "{screen}");
    assert!(!screen.contains("Select a host or path"), "{screen}");
    // Wide enough: one line, as before.
    let app = classic_app_with(Target::default(), 120, 40);
    assert!(
        app.screen().contains("Browse through 127.0.0.1:8080"),
        "{}",
        app.screen()
    );
}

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

#[test]
fn snapshot_deck_with_request_focused() {
    // ST0.b: classic-only, delete with the classic shell (Site map view; the lens draws Map › surface, map.md §1)
    let mut t = browsing();
    t.map_panes.set_focus(REQUEST);
    let mut app = classic_app_with(t, 60, 16);
    app.settle();
    assert!(app.screen().contains("▸ Request"), "{}", app.screen());
    assert_styled!(app, "target_deck_request_focused");
}
