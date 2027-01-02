//! Traffic's page on the left bar (`docs/ux/proxy-history.md` §19).

use hexe_core::tree::{NodeState, Origin, Role};

use super::super::page::{self, host_key};
use super::lens_u3::proxy_over;
use super::*;
use crate::shell::bars::EntryDef;
use crate::shell::context_line::FilterSlot;
use crate::tree::{Tree, TreeBuilder};

/// Two hosts (12 and 8 rows) over every status class; row 3 is marked and
/// row 5 has a note. One host's name carries a control character.
fn rows() -> Vec<HistorySummary> {
    (1..=20)
        .map(|i| {
            let mut r = row(i);
            r.host = if i <= 12 {
                "shop.test"
            } else {
                "a\u{1b}pi.test"
            }
            .into();
            r.status = Some(match i % 4 {
                0 => 404,
                1 => 302,
                _ => 200,
            });
            r.highlight = (i == 3).then_some(Highlight::Red);
            r.comment = (i == 5).then(|| "look".to_owned());
            r
        })
        .collect()
}

fn app_over(w: u16, h: u16) -> App {
    let (_, p) = proxy_over(&rows(), 3, true);
    let mut app = App::with_state(state_with(p), w, h);
    app.lens();
    app
}

/// The page's entry `id` as a tree of its own.
fn entry_tree(p: &Proxy, id: &str) -> Tree {
    let mut resolve = Vec::new();
    let key = hexe_core::tree::NodeKey::slot("root");
    let at = hexe_core::tree::NodeId::root(&key);
    let Some(spec) = p.side_entry(id, at, &mut resolve) else {
        panic!("no entry {id}");
    };
    let spec = hexe_core::tree::NodeSpec { key, ..spec };
    TreeBuilder::new().build(spec)
}

fn entries(p: &Proxy) -> Vec<EntryDef> {
    p.side_page().map(|s| s.entries).unwrap_or_default()
}

#[test]
fn a_host_is_picked_in_place_of_another_and_a_second_pick_clears_it() {
    let all = rows();
    let (fake, mut p) = proxy_over(&all, 3, true);
    let host = |h: &str| Action::History(HistoryAction::Host(host_key(h)));
    act(&mut p, &fake, host("shop.test"));
    assert_eq!(p.table.filter.hosts(), ["shop.test"]);
    act(&mut p, &fake, host("a\u{1b}pi.test"));
    assert_eq!(p.table.filter.hosts().len(), 1, "{}", p.table.filter.text);
    act(&mut p, &fake, host("shop.test"));
    assert_eq!(p.table.filter.hosts(), ["shop.test"]);
    act(&mut p, &fake, host("shop.test"));
    assert!(!p.table.filter.narrows_hosts(), "{}", p.table.filter.text);
    // A host that is not there any more changes nothing.
    act(&mut p, &fake, host("gone.test"));
    assert!(!p.table.filter.narrows_hosts());
    // The rest of the filter stays.
    p.table.filter.text = "login -host:cdn.test host:shop.test".into();
    act(&mut p, &fake, Action::History(HistoryAction::AllHosts));
    assert!(p.table.filter.text.contains("login"));
    assert!(p.table.filter.text.contains("-host:cdn.test"));
    assert!(!p.table.filter.narrows_hosts());
}

#[test]
fn the_page_is_a_tree_of_checks_and_untrusted_hosts() {
    let (_, p) = proxy_over(&rows(), 3, true);
    assert_eq!(entries(&p).len(), 2, "the head and the filters");
    for e in entries(&p) {
        assert_eq!(entry_tree(&p, e.id).problems(), [], "{}", e.id);
    }
    let tree = entry_tree(&p, "traffic-filters");
    let by = |label: &str| {
        tree.nodes()
            .iter()
            .find(|n| n.label.text == label)
            .unwrap_or_else(|| panic!("no {label}"))
    };
    let host = by("shop.test");
    assert_eq!(host.role, Role::ListItem);
    assert_eq!(host.label.origin, Origin::Target);
    assert_eq!(host.value.as_ref().map(|v| v.text.as_str()), Some("12"));
    assert!(by("all").state.contains(NodeState::SELECTED));
    assert!(
        tree.nodes().iter().any(|n| n.label.text == "a·pi.test"),
        "a control character is drawn as a dot"
    );
    let marked = by("marked");
    assert_eq!(marked.role, Role::CheckBox);
    assert_eq!(marked.value.as_ref().map(|v| v.text.as_str()), Some("off"));
    assert!(
        !tree
            .nodes()
            .iter()
            .any(|n| n.state.contains(NodeState::FOCUSED)),
        "the list has the keys"
    );
}

#[test]
fn the_sockets_have_the_head_alone_and_held_its_kinds() {
    let mut p = Proxy {
        view: View::WebSockets,
        ..Proxy::default()
    };
    let ids: Vec<&str> = entries(&p).iter().map(|e| e.id).collect();
    assert_eq!(ids, ["traffic-head"]);
    p.view = View::Intercept;
    let ids: Vec<&str> = entries(&p).iter().map(|e| e.id).collect();
    assert_eq!(ids, ["held-back", "held-kinds", "held-all"]);
}

#[test]
fn places_hides_the_page_until_traffic_is_shown_again() {
    let (fake, mut p) = proxy_over(&rows(), 3, true);
    act(&mut p, &fake, Action::History(HistoryAction::Places));
    assert!(p.side_page().is_none());
    act(&mut p, &fake, Action::History(HistoryAction::Page));
    assert!(p.side_page().is_some());
    act(&mut p, &fake, Action::History(HistoryAction::Places));
    crate::tools::Lifecycle::on_show(&mut p, &mut ToolCx::default());
    assert!(p.side_page().is_some());
}

/// Beside the page the context line has the filter text and the count; its
/// chips stand on the page. Under 100 columns they are on the line, with
/// their counts and the hosts.
#[test]
fn the_filters_stand_on_the_page_or_on_the_line() {
    let app = app_over(120, 40);
    let screen = app.screen();
    for want in ["← Places", "Hosts", "shop.test", "[ ] 2xx", "● marked"] {
        assert!(screen.contains(want), "{want}\n{screen}");
    }
    assert_eq!(screen.matches("4xx").count(), 1, "{screen}");

    let app = app_over(80, 24);
    let screen = app.screen();
    assert!(!screen.contains("← Places"), "{screen}");
    assert!(screen.contains("2 hosts ▾"), "{screen}");
    // Two hosts and six counts are too much for 80 cells: the counts go.
    assert!(
        screen.contains("4xx") && !screen.contains("4xx 5"),
        "{screen}"
    );
    let screen = app_over(99, 24).screen();
    assert!(
        screen.contains("2 hosts ▾") && screen.contains("4xx 5"),
        "{screen}"
    );
}

/// The way back to the page outlasts a long filter and its `clear` beside
/// the exchange column (found in the real app: only a key brought it back).
#[test]
fn the_way_back_to_the_page_never_gives_way() {
    let mut p = proxy_over(&rows(), 3, true).1;
    p.table.filter.text = "host:a-long-name.shop.test status:4xx".into();
    let mut app = App::with_state(state_with(p), 120, 40);
    app.lens();
    app.act(Action::History(HistoryAction::Places)).settle();
    let (x, y) = app.find_text("filters");
    app.click(x, y).settle();
    assert!(app.screen().contains("← Places"), "{}", app.screen());
}

/// A click on a row writes its term; Tab reaches the page, Enter picks and
/// Esc goes back to the list.
#[test]
fn the_page_works_by_mouse_and_keyboard() {
    let mut app = app_over(120, 40);
    let filter = |app: &App| {
        let cx = app.state.render_cx(true);
        let line = app
            .state
            .active_tool()
            .and_then(|t| t.lens_data())
            .map(|l| l.context_line(&cx).filter);
        match line.flatten() {
            Some(FilterSlot::Active { text, .. }) => text,
            _ => String::new(),
        }
    };
    let (x, y) = app.find_text("[ ] 4xx");
    app.click(x + 5, y);
    assert_eq!(filter(&app), "status:4xx");
    let (x, y) = app.find_text("[x] 4xx");
    app.click(x + 5, y);
    assert_eq!(filter(&app), "");

    app.act(Action::History(HistoryAction::Page)).settle();
    app.keys("down").settle();
    app.keys("enter").settle();
    assert_eq!(filter(&app), "host:shop.test");
    // Back in the list the arrows move the selection, not the page.
    app.keys("esc").settle();
    app.keys("down").settle();
    app.keys("enter").settle();
    assert_eq!(filter(&app), "host:shop.test", "the page has no keys");
}

/// The words of the pair's header run the row's actions (100 to 149
/// columns: they stand on the list's line).
#[test]
fn the_pair_under_the_list_has_the_words_on_the_line() {
    let app = app_over(140, 40);
    let screen = app.screen();
    assert!(screen.contains("→ Recast"), "{screen}");
    assert!(app
        .hits()
        .regions()
        .iter()
        .any(|(_, t)| *t == HitTarget::Button(Box::new(Action::SendToRecast))));
}

/// The host's key is the same in any case, and FNV-1a (what the tree's
/// keys are made of).
#[test]
fn a_host_key_ignores_case() {
    assert_eq!(host_key(""), 0xcbf2_9ce4_8422_2325);
    assert_eq!(host_key("Shop.Test"), host_key("shop.test"));
    assert_ne!(host_key("shop.test"), host_key("shop.tesu"));
}

#[test]
fn counts_are_short_and_say_when_they_are_a_floor() {
    use hexe_core::history::RowCount;
    let text = |n, more| page::count_text(RowCount { n, more });
    assert_eq!(text(9_999, false), "9999");
    assert_eq!(text(0, false), "0");
    assert!(text(12_480, false).ends_with('k'));
    assert!(text(200_000, true).ends_with('+'));
}

/// TRAFFICVIEW-1 and -9: the wheel scrolls the page both ways, and stops
/// at its end, so the first notch back moves it.
#[test]
fn the_wheel_scrolls_the_page_both_ways() {
    let mut app = app_over(100, 18);
    let first = |app: &App| app.screen().contains("Hosts");
    let (x, y) = app.find_text("shop.test");
    assert!(first(&app), "{}", app.screen());
    let top = app.screen();
    app.wheel(x, y, 1).settle();
    let one = app.screen();
    assert_ne!(one, top, "the page is taller than its bar");
    app.wheel(x, y, 60).settle();
    let end = app.screen();
    app.wheel(x, y, -1).settle();
    assert_ne!(app.screen(), end, "no notches are owed at the end");
    app.wheel(x, y, -60).settle();
    assert!(first(&app), "{}", app.screen());
    assert_eq!(app.screen(), top);
}

/// TRAFFICVIEW-2: at 80x24 the hosts' menu has its word on the line, also
/// with a host picked.
#[test]
fn the_hosts_stay_on_the_line_at_80_columns() {
    let mut app = app_over(80, 24);
    app.act(Action::History(HistoryAction::Host(host_key("shop.test"))))
        .settle();
    let line = app
        .screen()
        .lines()
        .nth(app.below_bar(1))
        .unwrap_or_default()
        .to_owned();
    assert!(line.contains("hosts ▾"), "{line}");
    let (x, y) = app.find_text("hosts ▾");
    app.click(x, y);
    assert!(
        matches!(app.state.overlay, Some(crate::app::Overlay::Menu(_))),
        "{}",
        app.screen()
    );
}

/// TRAFFICVIEW-4: a stored mark asks for the counts again without any
/// traffic, and for the list while a filter names marks.
#[test]
fn a_mark_reads_the_counts_and_a_marked_list_again() {
    let mut all = rows();
    let (fake, mut p) = proxy_over(&all, 3, false);
    p.table.set_facets_wanted(true);
    let later = |s: u64| Instant::now() + Duration::from_secs(s);
    p.table.on_tick(later(5), Some(&fake));
    serve(&mut p, &fake, &all);
    let tell = |p: &mut Proxy, fake: &Fake| {
        p.on_notice(&EngineNotice::HistoryAnnotated, Some(fake), Instant::now());
    };
    let marked = |p: &Proxy| p.table.facets().map(|f| f.counts.marked);
    assert_eq!(marked(&p), Some(1));
    all[7].highlight = Some(Highlight::Red);
    tell(&mut p, &fake);
    p.table.on_tick(later(10), Some(&fake));
    let calls = serve(&mut p, &fake, &all);
    assert!(
        calls.iter().any(|c| matches!(c, Call::Facets(..))),
        "{calls:?}"
    );
    assert!(!calls.iter().any(|c| matches!(c, Call::Query(..))));
    assert_eq!(marked(&p), Some(2));
    act(
        &mut p,
        &fake,
        Action::History(HistoryAction::Filter(FilterToggle::Marked)),
    );
    serve(&mut p, &fake, &all);
    tell(&mut p, &fake);
    p.table.on_tick(later(20), Some(&fake));
    let calls = serve(&mut p, &fake, &all);
    assert!(
        calls.iter().any(|c| matches!(c, Call::Query(..))),
        "{calls:?}"
    );
}

/// TRAFFICR2-3: after a slow pass a mark waits as long as a live row does.
#[test]
fn marks_wait_after_a_slow_count() {
    let all = rows();
    let asked = |cost: Duration| {
        let (fake, mut p) = proxy_over(&all, 3, false);
        p.table.set_facets_wanted(true);
        let start = Instant::now();
        p.table.on_tick(start + Duration::from_secs(5), Some(&fake));
        serve(&mut p, &fake, &all);
        p.table.set_facet_cost_for_test(cost);
        p.on_notice(&EngineNotice::HistoryAnnotated, Some(&fake), start);
        p.table
            .on_tick(start + Duration::from_millis(300), Some(&fake));
        fake.take().iter().any(|c| matches!(c, Call::Facets(..)))
    };
    assert!(asked(Duration::ZERO), "a cheap pass runs at once");
    assert!(!asked(Duration::from_secs(2)), "a dear one waits");
}

/// TRAFFICR2-2: the old scope's numbers are not the new one's.
#[test]
fn a_scope_change_takes_the_numbers_away_until_the_answer() {
    let all = rows();
    let (fake, mut p) = proxy_over(&all, 3, false);
    p.table.set_facets_wanted(true);
    act(
        &mut p,
        &fake,
        Action::History(HistoryAction::Filter(FilterToggle::InScope)),
    );
    let settle = |p: &mut Proxy| {
        p.table
            .on_tick(Instant::now() + Duration::from_secs(5), Some(&fake));
        serve(p, &fake, &all);
    };
    settle(&mut p);
    assert!(p.table.counts_exact());
    p.on_notice(&EngineNotice::ScopeChanged, Some(&fake), Instant::now());
    assert!(!p.table.counts_exact());
    settle(&mut p);
    assert!(p.table.counts_exact());
}

/// TRAFFICVIEW-6: under `last:` no number holds, also when the counts are
/// this filter's.
#[test]
fn last_shows_the_hosts_without_numbers() {
    let all = rows();
    let (_, mut p) = proxy_over(&all, 3, true);
    let read = p.table.facets().cloned().expect("facets");
    p.table.filter.text = "last:3".into();
    p.table.set_facets_for_test(read);
    assert!(!p.table.counts_exact());
    let tree = entry_tree(&p, "traffic-filters");
    let hosts: Vec<_> = tree
        .nodes()
        .iter()
        .filter(|n| n.role == Role::ListItem && n.label.origin == Origin::Target)
        .collect();
    assert_eq!(hosts.len(), 2);
    assert!(hosts.iter().all(|n| n.value.is_none()), "{hosts:?}");
}

/// TRAFFICVIEW-11: the keys stay where they are when their host leaves the
/// counts, instead of jumping to `all`.
#[test]
fn the_cursor_keeps_its_place_when_its_host_is_gone() {
    let mut all = rows();
    for (i, r) in all.iter_mut().enumerate() {
        r.host = ["a.test", "b.test", "c.test"][i % 3].into();
    }
    let (fake, mut p) = proxy_over(&all, 3, true);
    act(&mut p, &fake, Action::History(HistoryAction::Page));
    // As the first frame tells it.
    p.traffic.page.on_rail = true;
    p.traffic.page.rows = 30;
    let focused = |p: &Proxy| {
        let tree = entry_tree(p, "traffic-filters");
        let node = tree
            .nodes()
            .iter()
            .find(|n| n.state.contains(NodeState::FOCUSED) && n.role == Role::ListItem);
        node.map(|n| n.label.text.clone())
    };
    // `all`, a, b, c.
    for _ in 0..2 {
        act(&mut p, &fake, Action::ScrollDown);
    }
    assert_eq!(focused(&p).as_deref(), Some("b.test"));
    all.retain(|r| r.host != "b.test");
    p.table.set_facets_for_test(super::lens_u3::facets_of(&all));
    assert_eq!(
        focused(&p).as_deref(),
        Some("c.test"),
        "the one in its place"
    );
}

/// TRAFFICVIEW-6 and -7: numbers of another filter are not shown.
#[test]
fn stale_counts_are_not_shown_as_numbers() {
    let all = rows();
    let (fake, mut p) = proxy_over(&all, 3, true);
    assert!(p.table.counts_exact());
    act(
        &mut p,
        &fake,
        Action::History(HistoryAction::Host(host_key("shop.test"))),
    );
    assert!(!p.table.counts_exact(), "until the new pass lands");
    let tree = entry_tree(&p, "traffic-filters");
    let host = tree
        .nodes()
        .iter()
        .find(|n| n.label.text == "shop.test")
        .expect("still listed");
    assert!(host.value.is_none(), "{host:?}");
}

/// Three rows tagged, one with two tags and a path as wide as its column.
fn tagged_rows() -> Vec<HistorySummary> {
    let mut all = rows();
    for r in &mut all {
        match r.id.0 {
            18 => r.tags = vec!["pdf generator".into()],
            16 => r.tags = vec!["idor".into(), "pdf generator".into()],
            12 => {
                r.tags = vec!["query".into()];
                r.url = format!("/export?a={}", "long".repeat(30));
            }
            14 => {
                r.tags = vec!["login".into()];
                r.url = format!("/{}", "long/".repeat(30));
            }
            _ => {}
        }
    }
    all
}

/// TAGS: the group is there once something is tagged; a row picks its tag
/// alone, again clears it, and the last opens every tag.
#[test]
fn tags_are_a_group_of_picks() {
    let (_, p) = proxy_over(&rows(), 3, true);
    let labels = |p: &Proxy| -> Vec<String> {
        let tree = entry_tree(p, "traffic-filters");
        tree.nodes().iter().map(|n| n.label.text.clone()).collect()
    };
    assert!(!labels(&p).iter().any(|l| l == "Tags"));
    let (fake, mut p) = proxy_over(&tagged_rows(), 3, true);
    let tree = entry_tree(&p, "traffic-filters");
    assert_eq!(tree.problems(), []);
    let tag = tree
        .nodes()
        .iter()
        .find(|n| n.label.text == "pdf generator");
    let tag = tag.expect("the tag's row");
    assert_eq!(tag.role, Role::ListItem);
    assert_eq!(tag.value.as_ref().map(|v| v.text.as_str()), Some("2"));
    assert!(labels(&p).iter().any(|l| l == "edit tags…"));
    let pick = |t: &str| Action::Tag(crate::tags::TagCmd::Pick(t.into()));
    p.table.filter.text = "report".into();
    act(&mut p, &fake, pick("pdf generator"));
    assert_eq!(p.table.filter.text, "report tag:\"pdf generator\"");
    act(&mut p, &fake, pick("idor"));
    assert_eq!(p.table.filter.text, "report tag:idor");
    assert_eq!(p.table.filter.one_tag().as_deref(), Some("idor"));
    act(&mut p, &fake, pick("idor"));
    assert_eq!(p.table.filter.text, "report");
}

/// TAGS: a row's tags stand in the path's spare cells and never take one
/// of the path's; with no room the mark alone says there is one.
#[test]
fn tagged_row_snapshots() {
    for (w, h) in [(80, 24), (100, 60), (160, 45)] {
        let (_, p) = proxy_over(&tagged_rows(), 4, true);
        let mut app = App::with_state(state_with(p), w, h);
        app.lens();
        let s = app.screen();
        let row = |id: &str| {
            let own = |l: &&str| l.contains(&format!(" {id} GET "));
            s.lines().find(own).unwrap_or_default().to_owned()
        };
        assert!(row("18").contains("#pdf"), "{w}\n{s}");
        assert!(!row("14").contains("#login"), "{w}\n{s}");
        // A query gives way to the tag, its path does not.
        assert!(row("12").contains("/export?a="), "{w}\n{s}");
        assert!(row("12").contains("#query"), "{w}\n{s}");
        insta::assert_snapshot!(format!("traffic_tags_{w}x{h}"), s);
    }
}

#[test]
fn page_snapshots() {
    for (w, h) in [(80, 24), (100, 30), (120, 40), (160, 45), (200, 60)] {
        let app = app_over(w, h);
        insta::assert_snapshot!(format!("traffic_page_{w}x{h}"), app.screen());
    }
}
