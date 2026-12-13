//! G1 fix round (`target.md` §13, T1–T16): one scope reading for every
//! consumer, the first-include confirm, undo, "already covered", the rule
//! list selection and box clicks, the hints, the chips' toasts and the
//! decks.

use hexe_core::history::{HistoryStore, StoreOptions};
use hexe_core::intercept::ScopeCheck;
use hexe_core::scope::{SharedScope, UrlParts};
use hexe_core::sitemap::Origin;
use hexe_core::tools::{Decision, TargetPolicy};

use super::*;
use crate::engine::EmptyMeansEverything;
use crate::tools::proxy::actions::FilterToggle;
use crate::tools::tab::TabId;

fn expanded() -> Target {
    let api = Fake::default();
    let mut t = loaded();
    select(&mut t, "https://shop.test");
    cmd(&mut t, &api, TargetCmd::ExpandAll);
    t
}

// ---- T1 -----------------------------------------------------------------------

/// T1 regression: intercept, the history's `in_scope_only`, the site map
/// marks and the core helper agree on a matrix of rules × URLs; tools
/// deny what an exclude takes out, and never allow without an include.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_consumer_reads_the_scope_the_same_way() {
    let urls = [
        ("shop.test", "/"),
        ("shop.test", "/admin"),
        ("shop.test", "/admin/x"),
        ("shop.test", "/api/users"),
        ("shop.test", "/logout"),
        ("prod.example", "/"),
        ("other.example", "/admin"),
    ];
    let host = |h: &str| ScopeRule::host(h).unwrap();
    let path = |p: &str| ScopeRule::default().with_path(p).unwrap();
    let scopes = [
        Scope::new(),
        Scope::new().exclude(path("/admin")),
        Scope::new().exclude(host("prod.example")),
        Scope::new()
            .include(host("shop.test").enabled(false))
            .exclude(path("/logout")),
        Scope::new().include(host("shop.test")),
        Scope::new()
            .include(host("shop.test"))
            .exclude(path("/admin")),
        Scope::new()
            .include(ScopeRule::default())
            .exclude(host("prod.example")),
        Scope::new().exclude(path("/admin").enabled(false)),
    ];
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    let rows = store
        .insert(urls.iter().map(|(h, p)| entry(h, p)).collect())
        .await
        .unwrap();
    let shared = SharedScope::new(Scope::new());
    store.set_scope(shared.clone(), true);
    for scope in scopes {
        shared.set(scope.clone());
        let kept: Vec<HistoryId> = store
            .query(HistoryQuery {
                in_scope_only: true,
                ..HistoryQuery::default()
            })
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.id)
            .collect();
        let view = ScopeView::new(Arc::new(scope.clone()), true);
        let intercept = EmptyMeansEverything(shared.clone());
        for ((h, p), row) in urls.iter().zip(&rows) {
            let core = scope.in_scope_or_everything(&UrlParts::new(Scheme::Https, h, 443, p));
            let target = hexe_core::net::Target::new(Scheme::Https, *h, 443);
            let req =
                HttpMessage::request(format!("GET {p} HTTP/1.1\r\nHost: {h}\r\n\r\n").into_bytes());
            let origin = Origin {
                host: (*h).to_owned(),
                port: 443,
                scheme: Scheme::Https,
            };
            let what = format!("{h}{p} under {scope:?}");
            assert_eq!(intercept.in_scope(&target, &req), core, "intercept: {what}");
            assert_eq!(kept.contains(&row.id), core, "history: {what}");
            assert_eq!(view.in_scope(&origin, p), core, "site map: {what}");
            let tool = scope.check(h);
            if tool == Decision::Denied {
                assert!(!core, "tools deny, the rest must agree: {what}");
            }
            if scope.is_empty() {
                assert_ne!(tool, Decision::Allowed, "no include: tools ask: {what}");
            }
        }
    }
    // The spec's case: exclude-only, `/admin` is out for all of them.
    let only = Scope::new().exclude(path("/admin"));
    assert!(!only.in_scope_or_everything(&UrlParts::new(
        Scheme::Https,
        "shop.test",
        443,
        "/admin"
    )));
}

/// T1 in the site map: an exclude alone marks its items out and shows the
/// legend; with no rule enabled, no marks and `No rules · all in scope`
/// (T6).
#[test]
fn an_exclude_alone_marks_items_out_and_shows_the_legend() {
    // The Site map half: ST0.b: classic-only, delete with the classic
    // shell (the lens draws Map › surface, map.md §1).
    let screen_of = |t: Target| {
        let mut app = App::sized(120, 40);
        if t.view != View::Scope {
            app.classic();
        }
        app.install(Box::new(t));
        app.act(Action::SelectTab(TabId(4)));
        app.screen()
    };
    let screen = screen_of(expanded());
    assert!(screen.contains("No rules · all in scope"), "{screen}");
    assert!(!screen.contains("●"), "{screen}");
    let excluded = || {
        let api = Fake::default();
        let mut t = expanded();
        select(&mut t, "missing");
        let reqs = cmd(&mut t, &api, TargetCmd::Exclude);
        assert_eq!(toasts(&reqs), ["Excluded · shop.test/missing · u undoes"]);
        t
    };
    let t = excluded();
    let mark = |t: &Target, l: &str| {
        let row = t
            .tree
            .rows()
            .iter()
            .find(|r| t.tree.map().node(r.id).unwrap().label() == l)
            .unwrap()
            .id;
        t.tree.map().node(row).unwrap().scope
    };
    assert_eq!(mark(&t, "missing"), ScopeMark::Out);
    assert_eq!(mark(&t, "api"), ScopeMark::In);
    let screen = screen_of(t);
    assert!(screen.contains("● in scope · ○ partly"), "{screen}");
    assert!(!screen.contains("No rules"), "{screen}");
    // The Scope view states the rule; the old warning is gone.
    let mut t = excluded();
    t.view = View::Scope;
    let screen = screen_of(t);
    assert!(
        screen.contains("None · everything not excluded is in scope"),
        "{screen}"
    );
    assert!(!screen.contains("Excludes apply once"), "{screen}");
}

// ---- T2 -----------------------------------------------------------------------

#[test]
fn the_first_include_asks_once_and_sends_nothing() {
    let api = Fake::default();
    let mut t = expanded();
    select(&mut t, "api");
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::Include));
    let [AppRequest::Confirm(d)] = reqs.as_slice() else {
        panic!("{reqs:?}")
    };
    assert_eq!(d.title, START);
    assert!(!d.destructive, "non-destructive: the accent style");
    assert_eq!(d.selected, crate::dialog::Button::Confirm, "Enter adds");
    assert_eq!(
        d.trigger.as_deref(),
        Some(&Action::Target(TargetCmd::Include)),
        "a a confirms"
    );
    assert_eq!(d.confirm, "Add to scope");
    assert_eq!(
        d.message,
        [
            "Only shop.test/api will be in scope",
            "Intercept and the scope filters follow it at once",
            "Tools may run there without asking",
        ]
    );
    assert_eq!(d.keys, "Enter or Y adds it · Esc cancels", "unarmed");
    assert!(api.calls().iter().all(|c| !matches!(c, Call::SetScope(_))));
    // Cancel: nothing changes, and nothing to undo.
    let mut cx = cx_at(Instant::now());
    t.on_dialog_with(d.id, false, Some(&api), &mut cx);
    assert!(api.last_scope().include.is_empty());
    assert!(t.undo.is_empty());
    // An answer for a dialog that was already answered does nothing.
    t.on_dialog_with(d.id, true, Some(&api), &mut cx);
    assert!(api.last_scope().include.is_empty());
    // Yes: added.
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::Include));
    let [AppRequest::Confirm(d)] = reqs.as_slice() else {
        panic!("{reqs:?}")
    };
    t.on_dialog_with(d.id, true, Some(&api), &mut cx);
    assert_eq!(
        toasts(&cx.take_requests()),
        ["In scope · shop.test/api · u undoes"]
    );
    assert_eq!(api.last_scope().include.len(), 1);
    // The second include, and excludes, do not ask.
    select(&mut t, "https://cdn.test");
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::IncludeHost));
    assert_eq!(toasts(&reqs), ["In scope · cdn.test · u undoes"]);
    // After the includes are gone (or disabled), it asks again.
    let mut off = api.last_scope();
    for r in &mut off.include {
        r.enabled = false;
    }
    *api.scope.borrow_mut() = off;
    select(&mut t, "missing");
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::Exclude));
    assert_eq!(toasts(&reqs), ["Excluded · shop.test/missing · u undoes"]);
    let reqs = act(&mut t, &api, Action::Target(TargetCmd::IncludeHost));
    assert!(
        matches!(reqs.as_slice(), [AppRequest::Confirm(d)] if d.title == START),
        "{reqs:?}"
    );
    // Armed with the live key, it reads as the spec's line.
    let mut d = crate::dialog::Dialog::affirm(
        ToolId::Target,
        START,
        Vec::new(),
        ("adds it", "cancels"),
        "Add to scope",
        Action::Target(TargetCmd::Include),
    );
    d.arm(Vec::new(), Some("a".to_owned()));
    assert_eq!(d.keys, "Enter or A adds it · Esc cancels");
}

// ---- T3 -----------------------------------------------------------------------

#[test]
fn every_scope_change_can_be_undone() {
    let api = Fake::default();
    let mut t = expanded();
    let reqs = cmd(&mut t, &api, TargetCmd::UndoScope);
    assert_eq!(toasts(&reqs), ["Nothing to undo"]);
    let mut seen = vec![api.last_scope()];
    select(&mut t, "api");
    cmd(&mut t, &api, TargetCmd::Include);
    seen.push(api.last_scope());
    select(&mut t, "missing");
    cmd(&mut t, &api, TargetCmd::Exclude);
    seen.push(api.last_scope());
    cmd(&mut t, &api, TargetCmd::ShowScope);
    cmd(&mut t, &api, TargetCmd::RuleToggle);
    seen.push(api.last_scope());
    let reqs = cmd(&mut t, &api, TargetCmd::RuleRemove);
    let [AppRequest::Confirm(d)] = reqs.as_slice() else {
        panic!("{reqs:?}")
    };
    let mut cx = cx_at(Instant::now());
    t.on_dialog_with(d.id, true, Some(&api), &mut cx);
    seen.push(api.last_scope());
    assert_eq!(seen.len(), 5);
    assert_eq!(t.undo.len(), 4);
    // Back through every state, from the Scope view and the site map.
    seen.pop();
    while let Some(want) = seen.pop() {
        let reqs = cmd(&mut t, &api, TargetCmd::UndoScope);
        assert_eq!(toasts(&reqs), ["Scope change undone"]);
        assert_eq!(api.last_scope(), want);
        assert_eq!(t.scope(), &want, "the view follows");
        if seen.is_empty() {
            break;
        }
    }
    assert_eq!(
        toasts(&cmd(&mut t, &api, TargetCmd::UndoScope)),
        ["Nothing to undo"]
    );
    // At most UNDO_DEPTH changes are kept.
    t.view = View::Scope;
    for i in 0..UNDO_DEPTH + 5 {
        let mut s = api.last_scope();
        s.exclude
            .push(ScopeRule::host(&format!("h{i}.test")).unwrap());
        *api.scope.borrow_mut() = s.clone();
        let mut cx = cx_at(Instant::now());
        assert!(t.commit(s, Some(&api), &mut cx));
    }
    assert_eq!(t.undo.len(), UNDO_DEPTH);
}

/// The undo key is bound in the tree and the rule list, and Undo is in
/// the palette and both menus.
#[test]
fn undo_is_on_u_in_both_views_and_in_the_menus() {
    let mut app = app_with(loaded(), 120, 40);
    app.keys("u");
    assert_eq!(app.toast(), "Nothing to undo");
    // The context line's `scope` view.
    let (x, y) =
        app.find(|h| *h == HitTarget::Button(Box::new(Action::Target(TargetCmd::ShowScope))));
    app.click(x, y);
    app.keys("u");
    assert_eq!(app.toast(), "Nothing to undo");
    app.keys("alt+m");
    assert!(
        app.screen().contains("Undo scope change"),
        "{}",
        app.screen()
    );
    assert!(app.screen().contains("nothing to undo"), "{}", app.screen());
    let all = crate::action::Action::all();
    assert!(all.contains(&Action::Target(TargetCmd::UndoScope)));
}

// ---- T9 -----------------------------------------------------------------------

#[test]
fn items_covered_by_a_broader_rule_add_nothing() {
    let api = Fake::default();
    let mut t = expanded();
    select(&mut t, "api");
    cmd(&mut t, &api, TargetCmd::Include);
    let before = api.last_scope();
    select(&mut t, "users");
    let reqs = cmd(&mut t, &api, TargetCmd::Include);
    assert_eq!(toasts(&reqs), ["Already in scope · shop.test/api/users"]);
    assert_eq!(api.last_scope(), before, "no redundant rule");
    // A host rule covers every item on the host; an origin rule does not
    // cover the host (other ports and protocols).
    select(&mut t, "https://shop.test");
    cmd(&mut t, &api, TargetCmd::Include);
    let reqs = cmd(&mut t, &api, TargetCmd::IncludeHost);
    assert_eq!(toasts(&reqs), ["In scope · shop.test · u undoes"]);
    select(&mut t, "http://shop.test:8080");
    let reqs = cmd(&mut t, &api, TargetCmd::Include);
    assert_eq!(toasts(&reqs), ["Already in scope · shop.test:8080"]);
    // Excludes too, from a broader exclude.
    select(&mut t, "static");
    cmd(&mut t, &api, TargetCmd::Exclude);
    select(&mut t, "app.css");
    let reqs = cmd(&mut t, &api, TargetCmd::Exclude);
    assert_eq!(
        toasts(&reqs),
        ["Already excluded · shop.test/static/app.c…"]
    );
    // A disabled identical rule is enabled again, not duplicated.
    let mut s = api.last_scope();
    s.exclude[0].enabled = false;
    *api.scope.borrow_mut() = s;
    select(&mut t, "static");
    cmd(&mut t, &api, TargetCmd::Exclude);
    let s = api.last_scope();
    assert_eq!(s.exclude.len(), 1);
    assert!(s.exclude[0].enabled);
}

// ---- T10, T11, T14 ---------------------------------------------------------------

#[test]
fn the_scope_view_selects_the_first_rule_and_boxes_toggle() {
    let api = Fake::default();
    let mut t = Target::default();
    *api.scope.borrow_mut() = Scope::new()
        .include(ScopeRule::host("a.test").unwrap())
        .exclude(ScopeRule::host("b.test").unwrap());
    notice(&mut t, &api, EngineNotice::ScopeChanged);
    cmd(&mut t, &api, TargetCmd::ShowScope);
    assert_eq!(t.rules.selected, Some(0));
    assert_eq!(t.hints(), RULE_HINTS);
    let reqs = cmd(&mut t, &api, TargetCmd::RuleToggleAt(1));
    assert_eq!(toasts(&reqs), ["Scope rule disabled · u undoes"]);
    assert_eq!(t.rules.selected, Some(1));
    assert!(!api.last_scope().exclude[0].enabled);
    assert_eq!(t.hints(), RULE_UNDO_HINTS);
    // The box is a click target in the real app.
    let mut app = app_with(with_rules(), 120, 40);
    let (x, y) =
        app.find(|h| *h == HitTarget::Button(Box::new(Action::Target(TargetCmd::RuleToggleAt(2)))));
    let line = app
        .screen()
        .lines()
        .nth(usize::from(y))
        .unwrap_or_default()
        .to_owned();
    assert!(line.contains("[ ] staging.shop.test"), "{line}");
    app.click(x, y);
    assert!(app.toast().contains("engine"), "{}", app.toast());
}

#[test]
fn hints_follow_the_spec_table() {
    let api = Fake::default();
    let mut t = expanded();
    assert_eq!(t.hints(), TREE_HINTS);
    let verbs = |h: &[Hint]| h.iter().map(|h| h.verb).collect::<Vec<_>>();
    assert_eq!(verbs(TREE_HINTS), ["filter", "include", "exclude"]);
    select(&mut t, "api");
    cmd(&mut t, &api, TargetCmd::Include);
    assert_eq!(verbs(t.hints()), ["filter", "include", "undo", "exclude"]);
    t.view = View::Scope;
    t.rules.selected = None;
    assert_eq!(verbs(t.hints()), ["include", "exclude", "undo"]);
    t.undo.clear();
    assert_eq!(verbs(t.hints()), ["include", "exclude"]);
    t.rules.selected = Some(0);
    assert_eq!(verbs(t.hints()), ["include", "exclude", "toggle", "remove"]);
}

#[test]
fn the_scope_chips_answer_when_they_change_nothing() {
    let api = Fake::default();
    let mut t = expanded();
    let reqs = cmd(&mut t, &api, TargetCmd::Filter(TreeToggle::InScope));
    assert_eq!(toasts(&reqs), ["No scope rules · every item stays"]);
    let reqs = cmd(&mut t, &api, TargetCmd::Filter(TreeToggle::InScope));
    assert!(toasts(&reqs).is_empty(), "turning it off says nothing");
    // The history chip says the same.
    use crate::tools::proxy::Proxy;
    let mut p = Proxy::default();
    let toggle = Action::History(crate::action::HistoryAction::Filter(FilterToggle::InScope));
    let mut cx = cx_at(Instant::now());
    p.handle_with(&toggle, Some(&api), &mut cx);
    assert_eq!(
        toasts(&cx.take_requests()),
        ["No scope rules · every row stays"]
    );
    // With a rule enabled, no toast.
    *api.scope.borrow_mut() = Scope::new().exclude(ScopeRule::host("x.test").unwrap());
    p.handle_with(&toggle, Some(&api), &mut cx);
    p.handle_with(&toggle, Some(&api), &mut cx);
    assert!(toasts(&cx.take_requests()).is_empty());
}

// ---- T5 -----------------------------------------------------------------------

#[test]
fn decks_hold_the_panes_that_would_be_too_short() {
    let body = |w, h| Rect::new(0, 2, w, h);
    // 80×24 (body 21): every pane apart.
    assert!(render::map_slots(body(80, 21)).iter().all(|s| !s.is_deck()));
    // 80×16 (body 13): Request and Response share a slot.
    let s = render::map_slots(body(80, 13));
    assert_eq!(s.last().unwrap().members, [REQUEST, RESPONSE]);
    // Below 80 columns: the tree and the detail deck.
    for (w, h) in [(79, 21), (60, 13)] {
        let s = render::map_slots(body(w, h));
        assert_eq!(s.len(), 2);
        assert_eq!(s[1].members, [CONTENTS, REQUEST, RESPONSE]);
    }
    // At 60×16 the shown pane keeps at least 4 content rows.
    let mut t = browsing();
    let area = Rect::new(0, 1, 60, 14);
    for pane in [CONTENTS, REQUEST, RESPONSE] {
        t.map_panes.set_focus(pane);
        let r = t.pane_rects(area);
        assert!(r[pane].height >= 6, "{pane}: {r:?}");
        let hidden = [CONTENTS, REQUEST, RESPONSE]
            .into_iter()
            .filter(|p| *p != pane);
        for h in hidden {
            assert_eq!(r[h].area(), 0, "{h} hidden");
        }
    }
    // Focus on the tree: the deck keeps the last shown member.
    t.map_panes.set_focus(TREE);
    assert!(t.pane_rects(area)[RESPONSE].height >= 6);
}

#[test]
fn deck_titles_show_and_focus_their_pane() {
    // ST0.b: classic-only, delete with the classic shell (Site map view; the lens draws Map › surface, map.md §1)
    let mut app = classic_app_with(browsing(), 80, 16);
    let screen = app.screen();
    assert!(screen.contains("│ Response"), "{screen}");
    let (x, y) = app.find(|h| {
        *h == HitTarget::Button(Box::new(Action::Target(TargetCmd::ShowPane(
            u8::try_from(RESPONSE).unwrap(),
        ))))
    });
    app.click(x, y);
    // Shown and focused: the marker sits on its title.
    assert!(app.screen().contains("HTTP/1.1 200 OK"), "{}", app.screen());
    assert!(app.screen().contains("│ ▸ Response"), "{}", app.screen());
    // Shift+Tab goes back to Request, in the same slot.
    app.keys("shift+tab");
    assert!(app.screen().contains("▸ Request"), "{}", app.screen());
    assert!(app.screen().contains("GET /api/users"), "{}", app.screen());
}
