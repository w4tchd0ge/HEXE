//! The Bench through the whole UI (`docs/design/lens-shell-bench-statsbar.md`
//! Part 1): one rail row per tool at zero on a fresh project, navigation
//! that creates nothing, the shared empty state with its clickable hints in
//! both shells, and the explicit create that replaces it.

use super::bench::BENCH;
use super::quick_menu::ShellCmd;
use crate::action::{Action, RitualCmd};
use crate::app::AppState;
use crate::hit::HitTarget;
use crate::keymap::{Keymap, KeymapFile};
use crate::testkit::{assert_screen, App};
use crate::tools::ToolId;

/// A fresh lens-shell app, wide enough for the rail.
fn fresh() -> App {
    let mut app = App::sized(160, 40);
    app.lens();
    // The bench stands on the places page.
    app.act(Action::History(crate::action::HistoryAction::Places))
        .settle();
    app
}

fn with_keymap(extra: &str) -> App {
    let mut km = match Keymap::defaults() {
        Ok(k) => k,
        Err(e) => panic!("{e}"),
    };
    let file = match KeymapFile::parse(extra) {
        Ok(f) => f,
        Err(e) => panic!("{e}"),
    };
    if let Err(e) = km.merge(&file) {
        panic!("{e}");
    }
    let mut app = App::with_state(AppState::new(km), 160, 40);
    app.lens();
    app
}

/// The rail's cells of every screen row.
fn rail_rows(app: &App) -> Vec<String> {
    app.panel_rows()
}

fn open(app: &mut App, tool: ToolId) {
    let n = BENCH.iter().position(|t| *t == tool).unwrap_or(usize::MAX);
    app.act(Action::Shell(ShellCmd::Bench(n)));
    assert_eq!(app.active(), tool);
}

fn hint(app: &App, action: &Action) -> Option<(u16, u16)> {
    let (w, h) = app.size();
    (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        // The body only: the status line has hints of its own.
        .filter(|(_, y)| *y + 1 < h)
        .find(
            |(x, y)| matches!(app.hits().hit(*x, *y), Some(HitTarget::Button(a)) if **a == *action),
        )
}

#[test]
fn a_fresh_project_has_one_row_per_bench_tool_at_zero_in_order() {
    let app = fresh();
    assert_eq!(
        app.state.bench(),
        [
            (ToolId::Recast, 0),
            (ToolId::Ritual, 0),
            (ToolId::Scanner, 0)
        ]
    );
    let rows = rail_rows(&app);
    let Some(label) = rows.iter().position(|l| l.trim() == "Bench") else {
        panic!("{}", app.screen());
    };
    assert_eq!(rows[label + 1], "  Recast  0");
    assert_eq!(rows[label + 2], "  Ritual  0");
    assert_eq!(rows[label + 3], "  Scanner  0");
    // Nothing else under the label before the next block: no item, no
    // numbered or untitled placeholder, no duplicate.
    assert_eq!(rows[label + 4].trim(), "", "{}", app.screen());
    for name in ["Recast", "Ritual", "Scanner"] {
        assert_eq!(
            rows.iter().filter(|l| l.contains(name)).count(),
            1,
            "{name}"
        );
    }
    assert!(!app.screen().contains("nothing pinned"));
}

#[test]
fn opening_and_moving_across_the_bench_creates_nothing() {
    let mut app = fresh();
    // By mouse: each rail row.
    for (i, tool) in BENCH.into_iter().enumerate() {
        let row = HitTarget::Button(Box::new(Action::Shell(ShellCmd::Bench(i))));
        let (x, y) = app.find(|t| *t == row);
        app.click(x, y);
        assert_eq!(app.active(), tool);
        assert_eq!(app.state.bench_total(), 0, "click {:?}", tool);
    }
    // By the rail's arrows: down over every row, then back up.
    app.act(Action::Shell(ShellCmd::RailFocus));
    app.keys("home");
    for _ in 0..12 {
        app.keys("down");
        assert_eq!(app.state.bench_total(), 0);
    }
    for _ in 0..12 {
        app.keys("up");
        assert_eq!(app.state.bench_total(), 0);
    }
    app.keys("esc");
    // By the navigation menu's digits.
    for (key, tool) in ["1", "2", "3"].into_iter().zip(BENCH) {
        app.keys("ctrl+g");
        app.keys(key);
        assert_eq!(app.active(), tool, "{key}");
        assert_eq!(app.state.bench_total(), 0, "{key}");
    }
    // 4 to 9 keep their keys and answer that there is no such row.
    app.act(Action::Shell(ShellCmd::Bench(3)));
    assert_eq!(app.toast(), "No bench item 4");
    assert_eq!(app.active(), ToolId::Scanner);
    assert_eq!(app.state.bench_total(), 0);
}

#[test]
fn the_navigation_menu_lists_the_three_tools_with_counts() {
    let mut app = fresh();
    app.keys("ctrl+g");
    let screen = app.screen();
    assert!(screen.contains("Bench"), "{screen}");
    assert!(!screen.contains("nothing pinned"), "{screen}");
    assert_screen!(app, "bench_go_menu");
}

#[test]
fn every_empty_tool_shows_the_shared_empty_state() {
    for tool in BENCH {
        let d = super::bench::descriptor(tool).expect("entry");
        let mut app = fresh();
        open(&mut app, tool);
        let screen = app.screen();
        assert!(screen.contains(d.empty_title.as_ref()), "{screen}");
        assert!(!screen.contains("(unbound)"), "{screen}");
        assert!(!screen.contains('{'), "every key mark is filled\n{screen}");
        assert_screen!(app, format!("bench_empty_{}", tool.title().to_lowercase()));
    }
}

#[test]
fn the_empty_state_fits_the_smallest_terminal() {
    for tool in BENCH {
        let d = super::bench::descriptor(tool).expect("entry");
        let mut app = App::sized(60, 16);
        app.lens();
        app.act(Action::SelectTab(tool.tab()));
        let screen = app.screen();
        assert!(screen.contains(d.empty_title.as_ref()), "{screen}");
    }
}

#[test]
fn a_hint_click_creates_the_first_item_which_replaces_the_empty_state() {
    for (tool, create) in [
        (ToolId::Recast, Action::RecastNewTab),
        (ToolId::Ritual, Action::Ritual(RitualCmd::TabNew)),
    ] {
        let mut app = fresh();
        open(&mut app, tool);
        let Some((x, y)) = hint(&app, &create) else {
            panic!("no hint for {create:?}\n{}", app.screen());
        };
        app.click(x, y);
        assert_eq!(app.state.bench_total(), 1, "{tool:?}");
        let screen = app.screen();
        let d = super::bench::descriptor(tool).expect("entry");
        assert!(!screen.contains(d.empty_title.as_ref()), "{screen}");
        // Recast lists its item on the left bar and Ritual outlines its
        // attack there; `← Places` puts the places back.
        let (page, places) = if tool == ToolId::Recast {
            ("1 tab", Action::RecastList(crate::action::ListCmd::Places))
        } else {
            ("+ Add point", Action::Ritual(RitualCmd::Places))
        };
        assert!(screen.contains(page), "{screen}");
        app.act(places);
        let screen = app.screen();
        let row = format!("▸ {}  1", tool.title());
        assert!(rail_rows(&app).contains(&row), "{row:?}\n{screen}");
    }
}

#[test]
fn the_hint_key_does_what_the_click_does() {
    for tool in [ToolId::Recast, ToolId::Ritual] {
        let mut app = fresh();
        open(&mut app, tool);
        app.keys("ctrl+n");
        assert_eq!(app.state.bench(), {
            let mut want: Vec<(ToolId, usize)> = BENCH.iter().map(|t| (*t, 0)).collect();
            for w in &mut want {
                if w.0 == tool {
                    w.1 = 1;
                }
            }
            want
        });
        let d = super::bench::descriptor(tool).expect("entry");
        let screen = app.screen();
        assert!(!screen.contains(d.empty_title.as_ref()), "{screen}");
    }
}

/// Scanner has no action that starts a scan from the empty tool: no hint,
/// and the second line names the way in with the live key.
#[test]
fn scanner_shows_no_hint_and_names_the_way_in() {
    let mut app = fresh();
    open(&mut app, ToolId::Scanner);
    let screen = app.screen();
    assert!(
        screen.contains("Scans you start from a request (F9, then pick a check) and the issues passive checks find."),
        "{screen}"
    );
    let (w, h) = app.size();
    // Below the stats bar and the context line.
    let body_buttons = (app.state.context_row() + 1..h - 1)
        .flat_map(|y| (app.state.rail_cols(w)..w).map(move |x| (x, y)))
        .filter(|(x, y)| matches!(app.hits().hit(*x, *y), Some(HitTarget::Button(_))))
        .count();
    assert_eq!(body_buttons, 0, "{screen}");
}

#[test]
fn an_unbound_create_action_gets_no_hint_and_a_bound_one_does() {
    // Unbound: no hint.
    let mut app = with_keymap("[recast]\n\"recast.tab_new\" = []\n");
    open(&mut app, ToolId::Recast);
    assert!(
        hint(&app, &Action::RecastNewTab).is_none(),
        "{}",
        app.screen()
    );
    assert!(app.screen().contains("Recast is empty"));
    // `recast.paste_as_tab` has no default key: no hint until it is bound.
    let mut app = fresh();
    open(&mut app, ToolId::Recast);
    assert!(hint(&app, &Action::RecastPasteAsTab).is_none());
    let mut app = with_keymap("[recast]\n\"recast.paste_as_tab\" = \"f12\"\n");
    open(&mut app, ToolId::Recast);
    assert!(hint(&app, &Action::RecastNewTab).is_some());
    let Some((x, y)) = hint(&app, &Action::RecastPasteAsTab) else {
        panic!("{}", app.screen());
    };
    // Its click opens Recast's own paste prompt over the empty state; the
    // paste is what creates the item.
    app.click(x, y);
    assert_eq!(app.state.bench_total(), 0);
    app.paste("GET /pasted HTTP/1.1\r\nHost: shop.test\r\n\r\n");
    assert_eq!(app.state.bench_total(), 1, "{}", app.screen());
    assert!(!app.screen().contains("Recast is empty"));
}

#[test]
fn typing_plain_paste_and_edit_target_create_nothing() {
    for (tool, toast) in [
        (ToolId::Recast, "Recast is empty"),
        (ToolId::Ritual, "Ritual is empty"),
    ] {
        let mut app = fresh();
        open(&mut app, tool);
        app.type_text("x");
        assert_eq!(app.state.bench_total(), 0, "{tool:?} typing");
        assert!(app.toast().starts_with(toast), "{}", app.toast());
        assert!(app.toast().contains("Ctrl+N"), "{}", app.toast());
        assert!(
            crate::ui::width(&app.toast()) <= 48,
            "the toast fits: {}",
            app.toast()
        );
        app.paste("just some words");
        assert_eq!(app.state.bench_total(), 0, "{tool:?} paste");
        app.keys("ctrl+l");
        assert_eq!(app.state.bench_total(), 0, "{tool:?} edit target");
        assert!(app.toast().starts_with(toast), "{}", app.toast());
        assert!(app.screen().contains(toast), "{}", app.screen());
    }
}

#[test]
fn a_pasted_request_or_curl_command_still_opens_in_recast() {
    for text in [
        "GET /cart HTTP/1.1\r\nHost: shop.test\r\n\r\n",
        "curl https://shop.test/cart -H 'X-Test: 1'",
    ] {
        let mut app = fresh();
        open(&mut app, ToolId::Recast);
        app.paste(text);
        assert_eq!(
            app.state.bench(),
            [
                (ToolId::Recast, 1),
                (ToolId::Ritual, 0),
                (ToolId::Scanner, 0)
            ],
            "{text}"
        );
        assert!(
            !app.screen().contains("Recast is empty"),
            "{}",
            app.screen()
        );
    }
}
