//! Go to Recast / Ritual navigates only (user decision 2026-11-27): the
//! navigation menu's `r` and `i` rows, a tab click, `tab.select.N` and
//! next/prev tab keep the tool's tabs, its active tab, the Recast cursor and
//! the Ritual sub-view; a blank item comes only from `*.tab_new` /
//! `*.go_new`; with no tab the tool shows its empty state, naming the
//! new-tab key while one is bound.

use super::quick_menu::{QuickKind, ShellCmd};
use crate::action::{Action, RitualCmd};
use crate::app::{AppState, Overlay};
use crate::hit::HitTarget;
use crate::keymap::{Keymap, KeymapFile};
use crate::testkit::App;
use crate::tools::recast::Recast;
use crate::tools::ritual::actions::RitualView;
use crate::tools::ritual::Ritual;
use crate::tools::ToolId;

pub(crate) fn recast(app: &App) -> &Recast {
    match app
        .state
        .tools
        .get(ToolId::Recast.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Recast>())
    {
        Some(r) => r,
        None => panic!("no Recast"),
    }
}

fn ritual(app: &App) -> &Ritual {
    match app
        .state
        .tools
        .get(ToolId::Ritual.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Ritual>())
    {
        Some(r) => r,
        None => panic!("no Ritual"),
    }
}

/// Recast's tab count, active tab id and request cursor.
fn recast_state(app: &App) -> (usize, Option<u64>, Option<usize>) {
    let r = recast(app);
    (
        r.set().tabs().len(),
        r.set().active_id().map(|t| t.0),
        r.request_cursor(),
    )
}

fn app_on(extra: &str) -> App {
    let mut km = match Keymap::defaults() {
        Ok(k) => k,
        Err(e) => panic!("{e}"),
    };
    if !extra.is_empty() {
        let file = match KeymapFile::parse(extra) {
            Ok(f) => f,
            Err(e) => panic!("{e}"),
        };
        if let Err(e) = km.merge(&file) {
            panic!("{e}");
        }
    }
    let mut app = App::with_state(AppState::new(km), 120, 40);
    app.lens();
    app.settle();
    app
}

/// Two Recast tabs, the first active with its cursor moved off the end;
/// two Ritual tabs, the first active on Payloads; then Traffic (Proxy).
fn two_tabs_each() -> App {
    let mut app = app_on("");
    app.act(Action::SwitchToRecast)
        .act(Action::RecastNewTab)
        .act(Action::RecastNewTab)
        .act(Action::RecastTabPrev)
        .settle();
    app.type_text("abcdef");
    app.keys("left left").settle();
    app.act(Action::SelectTab(ToolId::Ritual.tab()))
        .act(Action::Ritual(RitualCmd::TabNew))
        .act(Action::Ritual(RitualCmd::TabNew))
        .act(Action::Ritual(RitualCmd::SelectTab(0)))
        .act(Action::Ritual(RitualCmd::Show(RitualView::Payloads)))
        .act(Action::SelectTab(ToolId::Proxy.tab()))
        .settle();
    assert_eq!(app.active(), ToolId::Proxy);
    app
}

const RECAST_BEFORE: (usize, Option<u64>, Option<usize>) = (2, Some(1), Some(4));
const RITUAL_BEFORE: (usize, usize, RitualView) = (2, 0, RitualView::Payloads);

#[test]
fn the_setup_is_what_the_tests_assume() {
    let app = two_tabs_each();
    assert_eq!(recast_state(&app), RECAST_BEFORE);
    assert_eq!(ritual(&app).nav_state(), RITUAL_BEFORE);
}

#[test]
fn go_r_and_go_i_keep_the_tabs_the_active_tab_cursor_and_view() {
    let mut app = two_tabs_each();
    app.keys("ctrl+g r").settle();
    assert_eq!(app.active(), ToolId::Recast);
    assert_eq!(recast_state(&app), RECAST_BEFORE);
    app.act(Action::SelectTab(ToolId::Proxy.tab()));
    app.keys("ctrl+g i").settle();
    assert_eq!(app.active(), ToolId::Ritual);
    assert_eq!(ritual(&app).nav_state(), RITUAL_BEFORE);
    assert_eq!(recast_state(&app), RECAST_BEFORE);
}

#[test]
fn a_click_on_the_go_row_keeps_them_too() {
    let mut app = two_tabs_each();
    app.keys("ctrl+g").settle();
    let at = app.find(|t| *t == HitTarget::Button(Box::new(Action::SwitchToRecast)));
    app.click(at.0, at.1).settle();
    assert_eq!(app.active(), ToolId::Recast);
    assert_eq!(recast_state(&app), RECAST_BEFORE);
    app.act(Action::SelectTab(ToolId::Proxy.tab()));
    app.keys("ctrl+g").settle();
    let ritual_row = Action::SelectTab(ToolId::Ritual.tab());
    let at = app.find(|t| *t == HitTarget::Button(Box::new(ritual_row.clone())));
    app.click(at.0, at.1).settle();
    assert_eq!(app.active(), ToolId::Ritual);
    assert_eq!(ritual(&app).nav_state(), RITUAL_BEFORE);
}

#[test]
fn with_no_tab_go_shows_the_empty_state_and_names_the_new_tab_key() {
    let mut app = app_on("");
    app.keys("ctrl+g r").settle();
    assert_eq!(app.active(), ToolId::Recast);
    assert_eq!(recast(&app).set().tabs().len(), 0);
    // The shared Bench empty state, with the live create key.
    let screen = app.screen();
    assert!(screen.contains("Recast is empty"), "{screen}");
    assert!(screen.contains("^N new request"), "{screen}");
    app.keys("ctrl+g i").settle();
    assert_eq!(app.active(), ToolId::Ritual);
    assert_eq!(ritual(&app).nav_state().0, 0);
    let screen = app.screen();
    assert!(screen.contains("Ritual is empty"), "{screen}");
    assert!(screen.contains("^N new attack"), "{screen}");
    assert_eq!(recast(&app).set().tabs().len(), 0);
}

#[test]
fn an_unbound_new_tab_action_drops_its_empty_state_line() {
    let extra = "[recast]\n\"recast.tab_new\" = []\n[ritual]\n\"ritual.tab_new\" = []\n";
    let mut app = app_on(extra);
    app.act(Action::SwitchToRecast).settle();
    // The shared Bench empty state drops the unbound action's hint.
    let screen = app.screen();
    assert!(screen.contains("Recast is empty"), "{screen}");
    assert!(!screen.contains("new request"), "{screen}");
    assert!(!screen.contains("(unbound)"), "{screen}");
    app.act(Action::SelectTab(ToolId::Ritual.tab())).settle();
    let screen = app.screen();
    assert!(screen.contains("Ritual is empty"), "{screen}");
    assert!(!screen.contains("new attack"), "{screen}");
    assert!(!screen.contains("(unbound)"), "{screen}");
}

#[test]
fn tab_new_and_go_new_each_make_exactly_one_tab() {
    let mut app = app_on("");
    app.act(Action::SwitchToRecast).act(Action::RecastNewTab);
    assert_eq!(recast(&app).set().tabs().len(), 1);
    app.act(Action::SelectTab(ToolId::Proxy.tab()))
        .act(Action::Shell(ShellCmd::RecastNew));
    assert_eq!(app.active(), ToolId::Recast);
    assert_eq!(recast(&app).set().tabs().len(), 2);
    app.act(Action::SelectTab(ToolId::Ritual.tab()))
        .act(Action::Ritual(RitualCmd::TabNew));
    assert_eq!(ritual(&app).nav_state().0, 1);
    app.act(Action::SelectTab(ToolId::Proxy.tab()))
        .act(Action::Shell(ShellCmd::RitualNew));
    assert_eq!(app.active(), ToolId::Ritual);
    assert_eq!(ritual(&app).nav_state().0, 2);
    assert_eq!(recast(&app).set().tabs().len(), 2);
}

#[test]
fn tab_select_and_next_prev_keep_them() {
    let mut app = two_tabs_each();
    // `tab.select.N`.
    app.act(Action::SelectTab(ToolId::Proxy.tab()))
        .act(Action::SelectTab(ToolId::Recast.tab()))
        .act(Action::SelectTab(ToolId::Ritual.tab()))
        .settle();
    assert_eq!(recast_state(&app), RECAST_BEFORE);
    assert_eq!(ritual(&app).nav_state(), RITUAL_BEFORE);
    // Next / previous tab: Recast sits between Proxy and Ritual.
    app.act(Action::TabPrev).settle();
    assert_eq!(app.active(), ToolId::Recast);
    app.act(Action::TabNext).settle();
    assert_eq!(app.active(), ToolId::Ritual);
    assert_eq!(recast_state(&app), RECAST_BEFORE);
    assert_eq!(ritual(&app).nav_state(), RITUAL_BEFORE);
}

/// No navigation-menu row changes Recast's or Ritual's tabs (the Learn
/// block's tutorial and example project are not go-to targets and skipped).
#[test]
fn no_go_menu_row_changes_recast_or_ritual_tabs() {
    let learn = |a: &Action| {
        matches!(
            a,
            Action::Tutorial(_) | Action::ExampleOpen | Action::ExampleClose
        )
    };
    let rows = two_tabs_each().state.quick_rows(QuickKind::Go).rows;
    assert!(rows.len() > 10, "{} rows", rows.len());
    for row in rows.iter().filter(|r| !learn(&r.action)) {
        let mut app = two_tabs_each();
        let Some(key) = row.key else {
            // The one row without a letter (user decision 2026-12-30).
            let replay = Action::Replay(crate::action::ReplayCmd::Show);
            assert_eq!(row.action, replay, "{} has no letter", row.name);
            continue;
        };
        app.keys("ctrl+g").key(key).settle();
        if let Some(Overlay::Quick(_)) = &app.state.overlay {
            panic!("{} left the menu open", row.name);
        }
        let r = recast(&app);
        assert_eq!(r.set().tabs().len(), 2, "{}", row.name);
        assert_eq!(ritual(&app).nav_state().0, 2, "{}", row.name);
        // Every row, the Bench rows too, leaves the active tabs and view.
        assert_eq!(r.set().active_id().map(|t| t.0), Some(1), "{}", row.name);
        assert_eq!(ritual(&app).nav_state(), RITUAL_BEFORE, "{}", row.name);
    }
}

/// The navigation menu draws a Messages row (its `d`, the letter the
/// keymap declares for it) and the Space menu names it; QA-2767: the
/// help lists no navigation-menu letter of a row the menu does not draw,
/// and no title keeps the old `(tool N)`.
#[test]
fn the_messages_have_menu_rows_and_help_lists_only_drawn_letters() {
    let mut app = app_on("");
    app.act(Action::SelectTab(ToolId::Proxy.tab())).settle();
    app.keys("ctrl+g").settle();
    let screen = app.screen();
    assert!(screen.contains("Messages"), "{screen}");
    app.keys("d").settle();
    assert!(
        matches!(app.state.overlay, Some(crate::app::Overlay::Messages(_))),
        "the row opened the panel in place of the menu"
    );
    app.keys("esc").settle();
    assert_eq!(app.active(), ToolId::Proxy, "over the view, not instead");
    app.act(Action::SelectTab(ToolId::Proxy.tab())).settle();
    app.keys("space").settle();
    assert!(app.screen().contains("messages"), "{}", app.screen());
    app.keys("esc").settle();
    // The help, as the app builds it: under `Go to menu`, every listed
    // action is a row the menu draws.
    let drawn: Vec<(
        crate::keymap::Context,
        std::collections::HashSet<&'static str>,
    )> = app.state.quick_menu_ids();
    let groups = crate::help::groups(&app.state.help_source());
    for ctx in [
        crate::keymap::Context::GoMenu,
        crate::keymap::Context::Leader,
    ] {
        let ids = drawn
            .iter()
            .find(|(c, _)| *c == ctx)
            .map(|(_, ids)| ids.clone())
            .unwrap_or_default();
        let Some(g) = groups.iter().find(|g| g.title == ctx.title()) else {
            panic!("no {} group", ctx.title());
        };
        for row in &g.rows {
            assert!(!row.title.contains("(tool "), "{}", row.title);
            let listed = crate::action::Action::all()
                .iter()
                .filter(|a| a.title() == row.title)
                .any(|a| ids.contains(a.id()));
            assert!(
                listed
                    || row.title.starts_with("Move")
                    || row.title.contains("column")
                    || row.title == "Open Space menu",
                "{}: {} is not a drawn row",
                ctx.title(),
                row.title
            );
        }
    }
    // The Go menu letters that ran nothing before (Proxy `p`, Logger `g`)
    // are no longer listed there.
    let go = groups
        .iter()
        .find(|g| g.title == crate::keymap::Context::GoMenu.title())
        .map(|g| g.rows.iter().map(|r| r.title.clone()).collect::<Vec<_>>())
        .unwrap_or_default();
    assert!(go.iter().any(|t| t == "Show messages"), "{go:?}");
    assert!(
        !go.iter().any(|t| t == "Go to Proxy" || t == "Go to Logger"),
        "{go:?}"
    );
}
