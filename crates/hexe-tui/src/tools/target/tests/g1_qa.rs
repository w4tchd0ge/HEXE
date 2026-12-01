//! QA review [G1]: scope rules made from site map items are exactly the
//! item (literal hosts, no sibling paths, no widening), the empty-scope
//! notes count enabled rules, the Contents filter is the tree selection,
//! and filter Esc/Enter.

use crate::tools::tab::TabId;
use hexe_core::scope::{HostMatcher, PathMatcher, UrlParts};

use super::*;

fn tree_of(rows: &[HistorySummary]) -> Target {
    let mut t = Target::default();
    t.tree.set_map(map_of(rows, &everything()));
    t
}

fn expand_all(t: &mut Target, api: &Fake, origin: &str) {
    select(t, origin);
    cmd(t, api, TargetCmd::ExpandAll);
}

/// Hosts recorded from traffic are not rule syntax: an origin whose host
/// reads as a pattern (`*`, `*.test`, empty) can never become a rule that
/// takes in other hosts.
#[test]
fn hostile_hosts_never_become_wildcards() {
    for host in ["*", "*.test", "", "re:.*", "10.0.0.0/8"] {
        let api = Fake::default();
        let mut t = tree_of(&[row(1, Scheme::Http, host, 80, "/x")]);
        t.tree.select(0);
        for c in [
            TargetCmd::IncludeHost,
            TargetCmd::Include,
            TargetCmd::ExcludeHost,
            TargetCmd::Exclude,
        ] {
            let reqs = cmd(&mut t, &api, c);
            assert_eq!(
                toasts(&reqs),
                ["This item cannot be a scope rule"],
                "{host:?} {c:?}"
            );
        }
        assert!(api.calls().iter().all(|c| !matches!(c, Call::SetScope(_))));
    }
}

#[test]
fn ipv6_and_mixed_case_hosts_become_exact_rules() {
    let api = Fake::default();
    let mut t = tree_of(&[
        row(1, Scheme::Http, "::1", 8080, "/a"),
        row(2, Scheme::Https, "Shop.TEST", 443, "/"),
    ]);
    select(&mut t, "http://[::1]:8080");
    cmd(&mut t, &api, TargetCmd::Include);
    select(&mut t, "https://shop.test");
    cmd(&mut t, &api, TargetCmd::IncludeHost);
    let s = api.last_scope();
    assert_eq!(s.include[0].host.to_string(), "::1");
    assert!(matches!(s.include[0].host, HostMatcher::Ip(_)));
    assert_eq!(s.include[0].port.to_string(), "8080");
    assert_eq!(s.include[1], ScopeRule::host("shop.test").unwrap());
    assert!(s.url_in_scope("http://[::1]:8080/a"));
    assert!(!s.url_in_scope("http://[::2]:8080/a"));
    assert!(s.url_in_scope("http://SHOP.test:81/z"));
}

/// Add to scope on `/api` takes the item and what is below it; siblings
/// that share the prefix (`/api-internal`, `/apiv2`) stay out. Exclude
/// keeps the wider prefix.
#[test]
fn add_to_scope_is_the_item_not_its_prefix_siblings() {
    let api = Fake::default();
    let rows = [
        shop(1, "/api", 200, MimeKind::Json),
        shop(2, "/api/users", 200, MimeKind::Json),
        shop(3, "/api-internal/keys", 200, MimeKind::Json),
        shop(4, "/apiv2", 200, MimeKind::Json),
        shop(5, "/a.b(c)[d]+*", 200, MimeKind::Json),
        shop(6, "/aXb(c)[d]+*", 200, MimeKind::Json),
    ];
    let mut t = tree_of(&rows);
    expand_all(&mut t, &api, "https://shop.test");
    select(&mut t, "api");
    cmd(&mut t, &api, TargetCmd::Include);
    let s = api.last_scope();
    for (url, inside) in [
        ("https://shop.test/api", true),
        ("https://shop.test/api/users", true),
        ("https://shop.test/api?x=1", true),
        ("https://shop.test/api-internal/keys", false),
        ("https://shop.test/apiv2", false),
        ("http://shop.test/api", false),
        ("https://shop.test:8443/api", false),
    ] {
        assert_eq!(s.url_in_scope(url), inside, "{url}");
    }
    // The marks agree with the rule.
    let mark = |t: &Target, l: &str| {
        let id = t
            .tree
            .rows()
            .iter()
            .find(|r| t.tree.map().node(r.id).unwrap().label() == l)
            .unwrap()
            .id;
        t.tree.map().node(id).unwrap().scope
    };
    assert_eq!(mark(&t, "api"), ScopeMark::In);
    assert_eq!(mark(&t, "users"), ScopeMark::In);
    assert_eq!(mark(&t, "api-internal"), ScopeMark::Out);
    assert_eq!(mark(&t, "apiv2"), ScopeMark::Out);
    // Regex metacharacters are literal.
    select(&mut t, "a.b(c)[d]+*");
    cmd(&mut t, &api, TargetCmd::Include);
    let s = api.last_scope();
    assert!(s.url_in_scope("https://shop.test/a.b(c)[d]+*"));
    assert!(!s.url_in_scope("https://shop.test/aXb(c)[d]+*"));
    assert_eq!(mark(&t, "aXb(c)[d]+*"), ScopeMark::Out);
    // Remove from scope finds exactly the rule it made.
    select(&mut t, "api");
    let reqs = cmd(&mut t, &api, TargetCmd::RemoveFromScope);
    let Some(AppRequest::Confirm(d)) = reqs.first() else {
        panic!("{reqs:?}");
    };
    let mut cx = cx_at(Instant::now());
    t.on_dialog_with(d.id, true, Some(&api), &mut cx);
    let s = api.last_scope();
    assert_eq!(s.include.len(), 1, "{s:?}");
    assert!(!s.url_in_scope("https://shop.test/api"));
    // Exclude takes the plain prefix (wider is the safe side).
    select(&mut t, "api");
    cmd(&mut t, &api, TargetCmd::Exclude);
    let s = api.last_scope();
    assert_eq!(s.exclude[0].path, PathMatcher::Prefix("/api".into()));
}

/// Items whose path is not a plain path are refused rather than turned
/// into a rule for the whole site (`OPTIONS *`, `/x/..` = `/`).
#[test]
fn bare_and_dot_items_are_refused_not_widened() {
    let api = Fake::default();
    let rows = [
        shop(1, "*", 200, MimeKind::Html),
        shop(2, "/x/../", 200, MimeKind::Html),
        shop(3, "/%2e%2e/admin", 200, MimeKind::Html),
        shop(4, "/ok", 200, MimeKind::Html),
    ];
    let mut t = tree_of(&rows);
    expand_all(&mut t, &api, "https://shop.test");
    select(&mut t, "*");
    for c in [TargetCmd::Include, TargetCmd::Exclude] {
        let reqs = cmd(&mut t, &api, c);
        assert_eq!(
            toasts(&reqs),
            ["This item has no path · select its origin instead"]
        );
    }
    for label in ["..", "%2e%2e"] {
        select(&mut t, label);
        for c in [TargetCmd::Include, TargetCmd::Exclude] {
            let reqs = cmd(&mut t, &api, c);
            assert_eq!(
                toasts(&reqs),
                ["This path is not canonical · add a rule in Scope"],
                "{label}"
            );
        }
    }
    assert!(api.calls().iter().all(|c| !matches!(c, Call::SetScope(_))));
    // The host rule is still available on such items.
    cmd(&mut t, &api, TargetCmd::IncludeHost);
    assert_eq!(
        api.last_scope().include,
        [ScopeRule::host("shop.test").unwrap()]
    );
}

/// Disabled includes do not count: the scope is read as empty, and the
/// rule list says so (it used to say nothing when the includes existed
/// but were all off, while excludes silently did not apply).
#[test]
fn notes_count_enabled_includes_only() {
    let api = Fake::default();
    *api.scope.borrow_mut() = Scope::new()
        .include(ScopeRule::host("shop.test").unwrap().enabled(false))
        .exclude(ScopeRule::default().with_path("/logout").unwrap());
    let mut t = Target {
        view: View::Scope,
        ..Target::default()
    };
    notice(&mut t, &api, EngineNotice::ScopeChanged);
    // T1: the exclude applies, so not everything is in scope.
    assert!(!t.tree.view().is_unconstrained());
    assert!(t.tree.view().scope().is_empty(), "no enabled include");
    // Header, note, the include; blank, header, the exclude.
    assert_eq!((t.rule_line(0), t.rule_line(1)), (2, 5));
    let mut app = App::sized(100, 24);
    app.install(Box::new(t));
    app.act(Action::SelectTab(TabId(4)));
    let screen = app.screen();
    assert!(
        screen.contains("! All disabled · everything not excluded is in scope"),
        "{screen}"
    );
    assert!(!screen.contains("Excludes apply once"), "{screen}");
}

/// The Contents query is the selected item: origin and path prefix; the
/// rows it selects are the rows the tree counts there.
#[test]
fn contents_follow_every_selection() {
    let api = Fake::default();
    let mut t = loaded();
    expand_all(&mut t, &api, "https://shop.test");
    for i in 0..t.tree.rows().len() {
        t.tree.select(i);
        // Any notice syncs Contents to the selection.
        notice(&mut t, &api, EngineNotice::ScopeChanged);
        assert_eq!(t.tree.selected(), Some(i));
        let id = t.tree.selected_id().unwrap();
        let o = t.tree.map().origin_of(id).unwrap().clone();
        let path = t.tree.map().path(id);
        let want = NodeFilter {
            scheme: o.scheme,
            host: o.host.clone(),
            port: o.port,
            path: (!path.is_empty()).then_some(path.clone()),
        };
        assert_eq!(t.contents.node(), Some(&want), "row {i}");
        // What the tree counts there is what the filter selects.
        let n = t.tree.map().node(id).unwrap().stats.requests;
        let hits = fixture()
            .iter()
            .filter(|r| {
                r.scheme == o.scheme
                    && r.host.eq_ignore_ascii_case(&o.host)
                    && r.port == o.port
                    && (path.is_empty()
                        || r.url == path
                        || ['/', '?', '#']
                            .iter()
                            .any(|c| r.url.starts_with(&format!("{path}{c}"))))
            })
            .count() as u64;
        assert_eq!(hits, n, "{}", t.tree.map().url(id));
    }
}

/// `/` filters as you type; Esc brings back the text it opened with,
/// Enter keeps it; the selection stays on a shown row.
#[test]
fn filter_escape_restores_and_enter_keeps() {
    let api = Fake::default();
    let mut t = loaded();
    expand_all(&mut t, &api, "https://shop.test");
    act(&mut t, &api, Action::Search);
    type_in(&mut t, &api, "users");
    assert_eq!(t.tree.filter.text, "users");
    assert!(outline(&t).iter().any(|l| l.ends_with("users")));
    assert!(!outline(&t).iter().any(|l| l.ends_with("static")));
    act(&mut t, &api, Action::Cancel);
    assert_eq!(t.tree.filter.text, "", "Esc restores the empty filter");
    assert!(t.filter.is_none());
    act(&mut t, &api, Action::Search);
    type_in(&mut t, &api, "log");
    act(
        &mut t,
        &api,
        Action::Key(KeyChord::new(Mods::NONE, Key::Enter)),
    );
    assert!(t.filter.is_none());
    assert_eq!(t.tree.filter.text, "log", "Enter keeps it");
    // Reopen, edit, Esc: back to "log", not to empty.
    act(&mut t, &api, Action::Search);
    type_in(&mut t, &api, "zzz");
    assert!(t.tree.rows().is_empty());
    act(&mut t, &api, Action::Cancel);
    assert_eq!(t.tree.filter.text, "log");
    assert!(!t.tree.rows().is_empty());
    if let Some(i) = t.tree.selected() {
        assert!(i < t.tree.rows().len());
    }
}

/// Live rows during an engine rescope do not copy the shared map on the
/// UI thread; they reach the rescoped copy (or, if it fails, the shown
/// map) through the replay.
#[test]
fn live_rows_during_a_rescope_do_not_copy_the_map() {
    let api = Fake::default();
    let big: Vec<HistorySummary> = (0..=INLINE_RESCOPE as i64)
        .map(|i| row(i + 1, Scheme::Https, "big.test", 443, &format!("/p{i}")))
        .collect();
    let next = big.len() as i64 + 1;
    for fails in [false, true] {
        let mut t = Target::default();
        t.tree.set_map(map_of(&big, &everything()));
        *api.scope.borrow_mut() = Scope::new().include(ScopeRule::host("big.test").unwrap());
        notice(&mut t, &api, EngineNotice::ScopeChanged);
        *api.scope.borrow_mut() = Scope::new();
        let id = api.next.get();
        let sent = t.tree.shared_map();
        let now = Instant::now();
        t.tree
            .on_added(&row(next, Scheme::Https, "big.test", 443, "/late"), now);
        assert!(Arc::ptr_eq(&sent, &t.tree.shared_map()), "not copied");
        let result = if fails {
            drop(sent);
            Err("boom".to_owned())
        } else {
            let mut back = SiteMap::clone(&sent);
            drop(sent);
            back.rescope(&everything());
            Ok(Arc::new(back))
        };
        assert!(t.tree.on_map(id, &result, Some(&api), now));
        drop(result);
        t.tree.tick(now);
        assert_eq!(t.tree.map().rows(), big.len() as u64 + 1, "fails={fails}");
        let o = hexe_core::sitemap::Origin::new(Scheme::Https, "big.test", 443);
        assert!(t.tree.map().locate(&o, "/late").is_some());
    }
}

/// Hostile labels in every place a label is shown: tree rows, the
/// Contents title, the scope toast, the scope rule list.
#[test]
fn hostile_labels_are_escaped_everywhere() {
    let api = Fake::default();
    let evil = "/\u{1b}]8;;http://x\u{7}c\u{1b}]8;;\u{7}\u{9b}31m\u{2066}";
    let mut t = tree_of(&[row(1, Scheme::Https, "evil.test", 443, evil)]);
    expand_all(&mut t, &api, "https://evil.test");
    t.tree.select(1);
    // Control characters cannot be a rule; the toast says so cleanly.
    let reqs = cmd(&mut t, &api, TargetCmd::Include);
    for m in toasts(&reqs) {
        assert!(!m.chars().any(char::is_control), "{m:?}");
    }
    let mut app = App::sized(120, 30);
    app.install(Box::new(t));
    app.act(Action::SelectTab(TabId(4)));
    let screen = app.screen();
    for bad in ['\u{1b}', '\u{7}', '\u{9b}', '\u{2066}'] {
        assert!(!screen.contains(bad), "{bad:?}:\n{screen}");
    }
}

/// A rule from the tree means what the history's `in_scope_only` and
/// the site map marks mean: one scope, three readers.
#[test]
fn item_rules_agree_with_url_parts() {
    let api = Fake::default();
    let mut t = loaded();
    expand_all(&mut t, &api, "https://shop.test");
    select(&mut t, "users");
    cmd(&mut t, &api, TargetCmd::Include);
    let s = api.last_scope();
    for r in fixture() {
        let want = r.host == "shop.test"
            && r.scheme == Scheme::Https
            && r.port == 443
            && r.url.starts_with("/api/users");
        assert_eq!(
            s.is_in_scope(&UrlParts::new(r.scheme, &r.host, r.port, &r.url)),
            want,
            "{}",
            r.url
        );
    }
}
