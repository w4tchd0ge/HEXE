//! Plugin tab tests (TV3, TV4): every rendered surface at 80x24 and one
//! wide size under both shells, the registry following the engine's set
//! of views, stale targets, hostile text, layouts, and the real engine's
//! demo view end to end; then the interaction: keys and the mouse as
//! events, the actions in every place they show, the effects on hexe's
//! own paths, the view's keymap table, the waiting state.

use std::sync::Arc;

use hexe_core::plugin::view::{
    config_key, Column, LensName, PaneDecl, PaneKind, PaneModel, SplitDecl, StyleRole, StyledLine,
    Truncation, ViewId, ViewModel, ViewSpec, MAX_ROWS,
};

use super::*;
use crate::action::Action;
use crate::engine::plugin_views::{RefusedRow, ViewRow, ViewUpdate, ViewsUpdate};
use crate::engine::EngineNotice;
use crate::hit::HitTarget;
use crate::testkit::{assert_screen, App, RealEngine};
use crate::tools::tab::{TabId, TabKey};
use crate::tools::ToolId;
use crate::tools::ToolView as _;

const PLUGIN: &str = "host-notes";
const VIEW: &str = "hosts";

fn spec(view: &str, title: &str, panes: &[(&str, PaneKind)], shares: &[u16]) -> ViewSpec {
    let mut spec = ViewSpec::new(
        ViewId::new(view).unwrap(),
        title,
        panes.iter().map(|(t, k)| PaneDecl::new(*t, *k)).collect(),
    );
    spec.split = SplitDecl::cols(shares);
    spec
}

fn row(plugin: &str, spec: ViewSpec) -> ViewRow {
    ViewRow {
        plugin: plugin.to_owned(),
        view: spec.id.as_str().to_owned(),
        key: config_key(plugin, spec.id.as_str()).unwrap(),
        spec,
        fault: None,
        generation: 0,
    }
}

fn views(rows: Vec<ViewRow>) -> EngineNotice {
    EngineNotice::PluginViews(Box::new(ViewsUpdate {
        views: rows,
        refused: Vec::new(),
    }))
}

fn update(plugin: &str, view: &str, model: ViewUpdate) -> EngineNotice {
    EngineNotice::PluginView {
        plugin: plugin.to_owned(),
        view: view.to_owned(),
        request: None,
        model,
    }
}

fn model(plugin: &str, view: &str, model: ViewModel) -> EngineNotice {
    update(plugin, view, ViewUpdate::Model(Arc::new(model)))
}

/// The list + detail view of the mockups.
fn notes_spec() -> ViewSpec {
    spec(
        VIEW,
        "Host notes",
        &[("Hosts", PaneKind::List), ("Notes", PaneKind::KeyValue)],
        &[40, 60],
    )
}

fn host_rows() -> Vec<StyledLine> {
    [
        ("api.shop.test", 3),
        ("www.shop.test", 1),
        ("cdn.shop.test", 0),
        ("admin.shop.test", 2),
        ("mail.shop.test", 0),
    ]
    .into_iter()
    .map(|(h, n)| StyledLine::plain(h).then(format!("  {n}"), StyleRole::Muted))
    .collect()
}

fn notes_model(rev: u64) -> ViewModel {
    let mut m = ViewModel::new(
        rev,
        vec![
            PaneModel::list(host_rows()),
            PaneModel::key_value(vec![
                (
                    "host".to_owned(),
                    StyledLine::role("api.shop.test", StyleRole::Accent),
                ),
                (
                    "scope".to_owned(),
                    StyledLine::role("in scope", StyleRole::Ok),
                ),
                ("notes".to_owned(), StyledLine::plain("3")),
                ("owner".to_owned(), StyledLine::default()),
                (
                    "first".to_owned(),
                    StyledLine::plain(
                        "token in the URL of /v1/export, seen twice on Monday and once more later",
                    ),
                ),
            ]),
        ],
    );
    m.status = Some(
        StyledLine::plain("5 hosts")
            .then(", ", StyleRole::Muted)
            .then("2 flagged", StyleRole::Warn),
    );
    m
}

/// The tab of `plugin`'s `view`, which must be registered.
fn tab_of(app: &App, plugin: &str, view: &str) -> TabId {
    app.state
        .tools
        .by_key(&TabKey::plugin(plugin, view).unwrap())
        .unwrap_or_else(|| panic!("no tab for {plugin}/{view}"))
}

/// An app showing the plugin tab of `spec` (no model yet).
fn opened(w: u16, h: u16, lens: bool, spec: ViewSpec) -> (App, TabId) {
    let mut app = App::sized(w, h);
    if lens {
        app.lens();
    } else {
        // ST0.b: classic-only, delete with the classic shell (`lens`
        // false is the classic half of a shell-comparing test).
        app.classic();
    }
    let view = spec.id.as_str().to_owned();
    app.notice(views(vec![row(PLUGIN, spec)]));
    let id = tab_of(&app, PLUGIN, &view);
    app.act(Action::SelectTab(id));
    app.settle();
    (app, id)
}

/// The same with `model` on screen.
fn shown(w: u16, h: u16, lens: bool, spec: ViewSpec, m: ViewModel) -> (App, TabId) {
    let view = spec.id.as_str().to_owned();
    let (mut app, id) = opened(w, h, lens, spec);
    app.notice(model(PLUGIN, &view, m));
    app.settle();
    (app, id)
}

/// [`shown`] under the classic shell. ST0.b: classic-only, delete with the
/// classic shell.
fn classic_shown(w: u16, h: u16, spec: ViewSpec, m: ViewModel) -> (App, TabId) {
    shown(w, h, false, spec, m)
}

fn tab(app: &App, id: TabId) -> &PluginTab {
    app.state.plugin_tab(id).expect("a plugin tab")
}

// ---- snapshots: list + detail ---------------------------------------------------

#[test]
fn list_and_detail_classic_80x24() {
    // ST0.b: classic-only, delete with the classic shell
    let (app, _) = classic_shown(80, 24, notes_spec(), notes_model(1));
    let screen = app.screen();
    assert!(screen.contains("◇ Host notes"), "tab bar: {screen}");
    assert!(
        screen.contains("◇ host-notes · 5 hosts, 2 flagged"),
        "{screen}"
    );
    assert!(screen.contains("Hosts · 5 rows"), "{screen}");
    assert!(screen.contains("▸ api.shop.test  3"), "{screen}");
    // The status line names the owner: `◇ <plugin>: <Title> › <Pane>`.
    assert!(
        screen.contains("◇ host-notes: Host notes › Hosts"),
        "{screen}"
    );
    // An empty value reads as a dash.
    assert!(screen.contains("owner   –"), "{screen}");
    assert_screen!(app, "plugin_list_detail_classic");
}

#[test]
fn list_and_detail_classic_120x30() {
    // ST0.b: classic-only, delete with the classic shell
    let (app, _) = classic_shown(120, 30, notes_spec(), notes_model(1));
    assert_screen!(app, "plugin_list_detail_classic");
}

#[test]
fn list_and_detail_lens_80x24_stacks() {
    let (app, _) = shown(80, 24, true, notes_spec(), notes_model(1));
    let screen = app.screen();
    // The context line: the chip, the plugin id, the status, the count.
    let first = screen.lines().nth(1).unwrap_or_default().to_owned();
    assert!(first.contains("◇ Host notes"), "{first}");
    assert!(first.contains("host-notes · 5 hosts, 2 flagged"), "{first}");
    // A bare count: the pane rule below has the noun.
    assert!(first.trim_end().ends_with(" 5"), "{first}");
    assert!(!first.contains("rows"), "{first}");
    // Under 100 cells the panes stack: Notes is below Hosts.
    let hosts = screen.lines().position(|l| l.contains("Hosts · 5 rows"));
    let notes = screen.lines().position(|l| l.contains("─ Notes"));
    assert!(hosts < notes && notes.is_some(), "{screen}");
    assert_screen!(app, "plugin_list_detail_lens");
}

#[test]
fn list_and_detail_lens_160x40_has_the_rail_and_the_split() {
    let (app, _) = shown(160, 40, true, notes_spec(), notes_model(1));
    let screen = app.screen();
    // Side by side: one row holds both pane rules.
    assert!(
        screen
            .lines()
            .any(|l| l.contains("Hosts · 5 rows") && l.contains("Notes")),
        "{screen}"
    );
    assert_screen!(app, "plugin_list_detail_lens");
}

// ---- snapshots: table, key/value, text -------------------------------------------

fn table_spec() -> ViewSpec {
    spec(VIEW, "Host notes", &[("Hosts", PaneKind::Table)], &[100])
}

fn table_model() -> ViewModel {
    let cell = StyledLine::plain;
    let rows = vec![
        vec![
            cell("api.shop.test"),
            cell("3"),
            cell("2026-11-27 09:14"),
            cell("platform"),
            StyledLine::role("yes", StyleRole::Warn),
            cell("eu-west"),
        ],
        vec![
            cell("www.shop.test"),
            cell("1"),
            cell("2026-11-27 09:02"),
            cell("web"),
            StyledLine::default(),
            cell("eu-west"),
        ],
        vec![
            cell("admin.shop.test"),
            cell("12"),
            cell("2026-11-26 17:40"),
            cell("platform and a team name that goes on and on"),
            StyledLine::role("yes", StyleRole::Warn),
            cell("us-east"),
        ],
    ];
    ViewModel::new(
        2,
        vec![PaneModel::table(
            vec![
                Column::new("Host"),
                Column::new("Open ports").right(),
                Column::new("Last seen"),
                Column::new("Owner"),
                Column::new("Flag"),
                Column::new("Region"),
            ],
            rows,
        )],
    )
}

#[test]
fn table_pane_classic_80x24_shrinks_then_drops_columns_from_the_right() {
    // ST0.b: classic-only, delete with the classic shell
    // More columns than fit even at six cells each: they drop whole from
    // the right, counted in the header; the first never does.
    let columns: Vec<Column> = (0..12).map(|c| Column::new(format!("h{c:02}"))).collect();
    let cells: Vec<StyledLine> = (0..12)
        .map(|c| StyledLine::plain(format!("value-{c:02}")))
        .collect();
    let wide = ViewModel::new(1, vec![PaneModel::table(columns, vec![cells; 3])]);
    let (narrow, _) = classic_shown(80, 24, table_spec(), wide);
    let screen = narrow.screen();
    assert!(screen.contains("h00"), "{screen}");
    assert!(screen.contains("value…"), "{screen}");
    assert!(!screen.contains("h11"), "{screen}");
    let dropped = screen
        .lines()
        .find_map(|l| l.split('+').nth(1).filter(|r| r.contains(" cols")))
        .and_then(|r| r.split(' ').next().and_then(|n| n.parse::<usize>().ok()))
        .expect("the `+N cols` cell");
    assert!((1..12).contains(&dropped), "{screen}");
    // The header names exactly the columns that stayed.
    assert!(
        screen.contains(&format!("h{:02}", 11 - dropped)),
        "{screen}"
    );
    assert!(
        !screen.contains(&format!("h{:02}", 12 - dropped)),
        "{screen}"
    );

    // At 80 the widest columns shrink (their cells end in `…`) and every
    // column still shows.
    let (app, _) = classic_shown(80, 24, table_spec(), table_model());
    let screen = app.screen();
    assert!(screen.contains("Host"), "{screen}");
    assert!(screen.contains("Region"), "{screen}");
    assert!(screen.contains('…'), "{screen}");
    assert!(!screen.contains(" cols"), "{screen}");
    // Right-aligned numbers end in the same column.
    let col = |needle: &str| {
        screen
            .lines()
            .find(|l| l.contains(needle))
            .and_then(|l| l.find("  2026").map(|at| l[..at].chars().count()))
    };
    assert_eq!(col("api.shop.test"), col("admin.shop.test"), "{screen}");
    // No cell touches the right border: one cell of padding before it.
    for l in screen.lines().filter(|l| l.ends_with('┃')) {
        assert!(l.ends_with(" ┃"), "{l}");
    }
    assert!(screen.contains("us-east ┃"), "{screen}");
    assert_screen!(app, "plugin_table_classic");
}

#[test]
fn table_pane_classic_120x30() {
    // ST0.b: classic-only, delete with the classic shell
    let (app, _) = classic_shown(120, 30, table_spec(), table_model());
    let screen = app.screen();
    assert!(screen.contains("Region"), "every column fits: {screen}");
    assert!(!screen.contains(" cols"), "{screen}");
    assert_screen!(app, "plugin_table_classic");
}

#[test]
fn table_pane_lens_80x24() {
    let (app, _) = shown(80, 24, true, table_spec(), table_model());
    assert_screen!(app, "plugin_table_lens");
}

fn details_spec() -> ViewSpec {
    spec(
        VIEW,
        "Host notes",
        &[("Details", PaneKind::KeyValue), ("Log", PaneKind::Text)],
        &[50, 50],
    )
}

fn details_model() -> ViewModel {
    ViewModel::new(
        3,
        vec![
            PaneModel::key_value(vec![
                ("host".to_owned(), StyledLine::plain("api.shop.test")),
                (
                    "state".to_owned(),
                    StyledLine::role("reachable", StyleRole::Ok),
                ),
                (
                    "a label that is far too long to fit".to_owned(),
                    StyledLine::role("cut label", StyleRole::Muted),
                ),
                (
                    "notes".to_owned(),
                    StyledLine::plain(
                        "CORS allows any origin; an old build id leaks in /health; \
                         the export keeps a token in its URL",
                    ),
                ),
                ("empty".to_owned(), StyledLine::default()),
            ]),
            PaneModel::text(vec![
                StyledLine::role("Log", StyleRole::Heading),
                StyledLine::default(),
                StyledLine::plain("09:14 ").then("GET /v1/export", StyleRole::Code),
                StyledLine::role("failed twice, then answered 200", StyleRole::Error),
                StyledLine::plain(
                    "a long line that has to wrap at a word boundary when the pane is narrow",
                ),
            ]),
        ],
    )
}

#[test]
fn key_value_and_text_panes_classic_80x24() {
    // ST0.b: classic-only, delete with the classic shell
    let (app, _) = classic_shown(80, 24, details_spec(), details_model());
    let screen = app.screen();
    assert!(screen.contains("empty"), "{screen}");
    assert!(screen.contains("…"), "the long label is cut: {screen}");
    assert_screen!(app, "plugin_key_value_text_classic");
}

#[test]
fn key_value_and_text_panes_lens_120x30() {
    let (app, _) = shown(120, 30, true, details_spec(), details_model());
    assert_screen!(app, "plugin_key_value_text_lens");
}

// ---- snapshots: states -------------------------------------------------------------

#[test]
fn loading_before_the_first_model() {
    for lens in [false, true] {
        let (app, _) = opened(80, 24, lens, notes_spec());
        let screen = app.screen();
        assert!(screen.contains("Loading Host notes"), "{screen}");
        assert!(
            screen.contains("host-notes has not sent this view yet"),
            "{screen}"
        );
        // The owner is on screen before anything of the plugin's is.
        assert!(screen.contains("host-notes"), "{screen}");
        assert_screen!(
            app,
            if lens {
                "plugin_loading_lens"
            } else {
                "plugin_loading_classic"
            }
        );
    }
    let (app, _) = opened(120, 30, false, notes_spec());
    assert_screen!(app, "plugin_loading_classic");
}

#[test]
fn empty_panes_and_an_empty_view() {
    let empty = ViewModel::new(
        1,
        vec![
            PaneModel::list(Vec::new()),
            PaneModel::key_value(Vec::new()),
        ],
    );
    for lens in [false, true] {
        let (app, _) = shown(80, 24, lens, notes_spec(), empty.clone());
        let screen = app.screen();
        assert!(screen.contains("Nothing to show"), "{screen}");
        // A narrow pane wraps the line; nothing of it is cut.
        assert!(screen.contains("host-notes sent no rows for"), "{screen}");
        assert!(
            screen.contains("host-notes sent no details for this pane"),
            "{screen}"
        );
        assert_screen!(
            app,
            if lens {
                "plugin_empty_lens"
            } else {
                "plugin_empty_classic"
            }
        );
    }
    let (app, _) = shown(120, 30, false, notes_spec(), empty);
    assert!(
        app.screen()
            .contains("host-notes sent no rows for this pane"),
        "{}",
        app.screen()
    );
    assert_screen!(app, "plugin_empty_classic");

    // A model with no pane at all, and one with fewer panes than declared.
    let (app, _) = shown(80, 24, false, notes_spec(), ViewModel::new(1, Vec::new()));
    assert!(
        app.screen().contains("host-notes sent an empty view"),
        "{}",
        app.screen()
    );
    let one = ViewModel::new(1, vec![PaneModel::list(host_rows())]);
    let (app, _) = shown(80, 24, false, notes_spec(), one);
    let screen = app.screen();
    assert!(screen.contains("api.shop.test"), "{screen}");
    assert!(screen.contains("sent no rows for this pane"), "{screen}");
}

#[test]
fn the_error_pane_replaces_the_body() {
    let fault = "index out of bounds: the len is 3 but the index is 7";
    for lens in [false, true] {
        let (mut app, _) = shown(80, 24, lens, notes_spec(), notes_model(1));
        app.notice(update(PLUGIN, VIEW, ViewUpdate::Failed(fault.to_owned())));
        app.settle();
        let screen = app.screen();
        assert!(screen.contains("✗ host-notes failed"), "{screen}");
        assert!(screen.contains(fault), "{screen}");
        assert!(screen.contains("Extensions"), "{screen}");
        // The model is gone from the screen; the owner is not.
        assert!(!screen.contains("api.shop.test"), "{screen}");
        assert!(!screen.contains("2 flagged"), "{screen}");
        assert!(screen.contains("host-notes"), "{screen}");
        assert_screen!(
            app,
            if lens {
                "plugin_error_lens"
            } else {
                "plugin_error_classic"
            }
        );
    }
    // Wide, and from the set of views (a faulted plugin's rows carry it).
    let mut faulted = row(PLUGIN, notes_spec());
    faulted.fault = Some(format!("{fault} {}", "and more ".repeat(60)));
    let mut app = App::sized(120, 30);
    // ST0.b: classic-only, delete with the classic shell (`plugin_error_classic`).
    app.classic();
    app.notice(views(vec![faulted]));
    let id = tab_of(&app, PLUGIN, VIEW);
    app.act(Action::SelectTab(id)).settle();
    let screen = app.screen();
    assert!(screen.contains("✗ host-notes failed"), "{screen}");
    // Three lines of it at most, ending in `…`.
    let fault_rows = screen.lines().filter(|l| l.contains("and more")).count();
    assert!((1..=3).contains(&fault_rows), "{fault_rows}: {screen}");
    assert!(screen.contains('…'), "{screen}");
    assert_screen!(app, "plugin_error_classic");

    // Reloaded: the fault clears and the tab asks again (the next model
    // shows).
    app.notice(views(vec![row(PLUGIN, notes_spec())]));
    app.notice(model(PLUGIN, VIEW, notes_model(9)));
    app.settle();
    assert!(app.screen().contains("api.shop.test"), "{}", app.screen());
}

/// An app whose keymap is the defaults plus `keymap` (user file text).
fn app_with_keymap(w: u16, h: u16, lens: bool, keymap: &str) -> App {
    let config = match crate::config::from_sources(
        std::path::Path::new("/nonexistent/hexe-tv3-test"),
        &crate::config::Sources {
            config: Some(String::new()),
            keymap: Some(keymap.to_owned()),
            theme: None,
        },
    ) {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    };
    let mut app = App::with_state(crate::app::AppState::from_config(&config), w, h);
    if lens {
        app.lens();
    } else {
        app.classic();
    }
    app
}

/// A key for `extensions.show` in every context, as a user would bind it
/// (no default binds it outside the menus).
const SHOW_BOUND: &str = "[global]\n\"extensions.show\" = \"f7\"\n";

/// UX review 1: the error pane names the live key that opens Extensions
/// when one is bound. TV4: its two buttons are the ways out whether or
/// not a key is bound, and a bound key for reloading is named too.
#[test]
fn the_error_pane_names_the_live_key_for_extensions() {
    let fault = "index out of bounds: the len is 3 but the index is 7";
    for lens in [false, true] {
        let mut app = app_with_keymap(80, 24, lens, SHOW_BOUND);
        app.notice(views(vec![row(PLUGIN, notes_spec())]));
        let id = tab_of(&app, PLUGIN, VIEW);
        app.act(Action::SelectTab(id)).settle();
        app.notice(update(PLUGIN, VIEW, ViewUpdate::Failed(fault.to_owned())));
        app.settle();
        let screen = app.screen();
        assert!(screen.contains("F7 opens Extensions"), "{screen}");
        // Reloading has no key here: the pane does not name one, its
        // button is there. (Under the lens shell the first error pane also
        // brings its live tip, which is another line.)
        let line = screen
            .lines()
            .find(|l| l.contains("opens Extensions"))
            .unwrap_or_default();
        assert!(!line.contains("reloads it"), "{screen}");
        assert!(
            screen.contains("[ Reload plugin ] [ Open Extensions ]"),
            "{screen}"
        );
        assert_screen!(
            app,
            if lens {
                "plugin_error_bound_lens"
            } else {
                "plugin_error_bound_classic"
            }
        );
        // The key is the live one: it opens Extensions.
        app.keys("f7").settle();
        assert_eq!(app.active(), ToolId::Extensions);
    }
    // Unbound (the default): the buttons, and no key.
    let (mut app, _) = shown(80, 24, false, notes_spec(), notes_model(1));
    app.notice(update(PLUGIN, VIEW, ViewUpdate::Failed(fault.to_owned())));
    app.settle();
    let screen = app.screen();
    assert!(
        screen.contains("[ Reload plugin ] [ Open Extensions ]"),
        "{screen}"
    );
    assert!(!screen.contains("opens Extensions"), "{screen}");
    assert!(!screen.contains("reloads it"), "{screen}");
    // Both bound: both named, the live keys.
    let mut app = app_with_keymap(
        80,
        24,
        false,
        "[global]\n\"extensions.show\" = \"f7\"\n\"plugin_view.reload\" = \"f10\"\n",
    );
    app.notice(views(vec![row(PLUGIN, notes_spec())]));
    let id = tab_of(&app, PLUGIN, VIEW);
    app.act(Action::SelectTab(id)).settle();
    app.notice(update(PLUGIN, VIEW, ViewUpdate::Failed(fault.to_owned())));
    app.settle();
    let screen = app.screen();
    assert!(
        screen.contains("F10 reloads it · F7 opens Extensions"),
        "{screen}"
    );
    // The key is the live one: it reaches this tab's reload (no engine
    // here, so it says so).
    app.keys("f10");
    assert_eq!(app.toast(), "Plugins unavailable · hexe is still starting");
}

/// UX review 5: the refused-views toast ends in the live key for
/// Extensions; where the toast would be too long the plugin's name is
/// cut, never the key.
#[test]
fn the_refused_views_toast_keeps_its_key() {
    let refused = |plugin: &str, n: usize| {
        EngineNotice::PluginViews(Box::new(ViewsUpdate {
            views: Vec::new(),
            refused: (0..n)
                .map(|i| RefusedRow {
                    plugin: plugin.to_owned(),
                    view: format!("v{i}"),
                    reason: "no panes".to_owned(),
                })
                .collect(),
        }))
    };
    let mut app = app_with_keymap(100, 24, false, SHOW_BOUND);
    app.notice(refused(PLUGIN, 1));
    assert_eq!(app.toast(), "◇ host-notes: 1 view refused · F7");
    // A long chord and a long name: the name gives way.
    let mut app = app_with_keymap(
        100,
        24,
        false,
        "[global]\n\"extensions.show\" = \"ctrl+alt+shift+f12\"\n",
    );
    app.notice(refused("acme.very-long-name.plugin", 12));
    let toast = app.toast();
    assert!(toast.starts_with("◇ a"), "{toast}");
    assert!(toast.contains("…: 12 views refused · "), "{toast}");
    assert!(toast.ends_with(" · Ctrl+Alt+Shift+F12"), "{toast}");
    assert!(crate::ui::width(&toast) <= TOAST_CELLS, "{toast}");
    // No key bound: the part is left out, nothing dangles.
    let mut app = App::sized(100, 24);
    app.notice(refused(PLUGIN, 2));
    assert_eq!(app.toast(), "◇ host-notes: 2 views refused");
}

/// UX review 3: the navigation menu lists four plugin tabs, then a row
/// that opens the palette (which lists every one).
#[test]
fn the_navigation_menu_lists_four_plugin_tabs_then_more() {
    use crate::shell::quick_menu::{QuickKind, ShellCmd};
    let rows: Vec<ViewRow> = (0..7)
        .map(|n| {
            row(
                PLUGIN,
                spec(
                    &format!("v{n}"),
                    &format!("View {n}"),
                    &[("Rows", PaneKind::List)],
                    &[100],
                ),
            )
        })
        .collect();
    for lens in [false, true] {
        let mut app = App::sized(80, 24);
        if lens {
            app.lens();
        } else {
            // ST0.b: classic-only, delete with the classic shell (the classic half).
            app.classic();
        }
        app.notice(views(rows.clone()));
        let menu = app.state.quick_rows(QuickKind::Go);
        let at = menu
            .rows
            .iter()
            .position(|r| r.action == Action::Shell(ShellCmd::Extensions))
            .expect("the Extensions row");
        let after: Vec<&str> = menu
            .rows
            .iter()
            .skip(at + 1)
            .take(5)
            .map(|r| r.name.as_str())
            .collect();
        assert_eq!(
            after,
            ["◇ View 0", "◇ View 1", "◇ View 2", "◇ View 3", "+3 more"]
        );
        let tabs = menu.rows.iter().filter(|r| r.name.starts_with('◇')).count();
        assert_eq!(tabs, MENU_PLACES);
        let more = &menu.rows[at + 5];
        assert_eq!(more.action, Action::CommandPalette);
        assert_eq!(more.disabled, None);
        // On screen, and the row opens the palette, where all seven are.
        app.act(Action::Shell(ShellCmd::GoMenu)).settle();
        let screen = app.screen();
        assert!(screen.contains("◇ View 3"), "{screen}");
        assert!(!screen.contains("◇ View 4"), "{screen}");
        assert!(screen.contains("+3 more"), "{screen}");
        let (x, y) = app.find_text("+3 more");
        app.click(x, y).settle();
        assert!(
            matches!(app.state.overlay, Some(crate::app::Overlay::Palette(_))),
            "the palette opens"
        );
        assert_eq!(app.state.plugin_palette_rows().len(), 7);
    }
    // Four or fewer: no such row.
    let mut app = App::sized(80, 24);
    app.notice(views(rows.into_iter().take(4).collect()));
    let menu = app.state.quick_rows(QuickKind::Go);
    assert!(menu.rows.iter().all(|r| !r.name.ends_with(" more")));
}

/// The status line's left segment of the frame on screen.
fn status_left(app: &App) -> String {
    let screen = app.screen();
    let last = screen.lines().last().unwrap_or_default();
    last.split('│').next().unwrap_or_default().trim().to_owned()
}

/// UX review 4: the status line names a plugin tab `◇ <plugin>: <Title> ›
/// <Pane>` with the title cut to 20 cells; when room is short `<plugin>: `
/// goes first, the pane crumb after it, the marker never.
#[test]
fn the_status_line_drops_the_plugin_before_the_pane() {
    // Room for everything.
    // ST0.b: classic-only, delete with the classic shell (the classic halves).
    let (app, _) = classic_shown(120, 30, notes_spec(), notes_model(1));
    assert_eq!(status_left(&app), "◇ host-notes: Host notes › Hosts");
    let (app, _) = shown(160, 40, true, notes_spec(), notes_model(1));
    assert_eq!(status_left(&app), "◇ host-notes: Host notes › Hosts");
    // Every width, both shells: one of the three forms, in the spec's
    // order (never the plugin without the pane), the marker always.
    // (Under the lens `› Pane` still gives way to a pinned hint, L12/U6:
    // at 80 cells the freed room goes to `mode`, not to the pane.)
    for lens in [false, true] {
        let mut seen = [false; 3];
        for w in (60..=170).rev() {
            let (app, _) = if lens {
                shown(w, 20, true, notes_spec(), notes_model(1))
            } else {
                classic_shown(w, 20, notes_spec(), notes_model(1))
            };
            let left = status_left(&app);
            let form = [
                "◇ host-notes: Host notes › Hosts",
                "◇ Host notes › Hosts",
                "◇ Host notes",
            ]
            .iter()
            .position(|f| *f == left);
            let Some(form) = form else {
                panic!("{w} lens={lens}: {left:?}");
            };
            seen[form] = true;
        }
        // The classic bar has room for the whole name from 60 cells on;
        // the lens line (which keeps its pinned hints first) shows all
        // three forms.
        assert_eq!(seen, [true, lens, lens], "lens={lens}");
    }
    let (mut app, _) = shown(80, 24, false, notes_spec(), notes_model(1));
    app.act(Action::FocusNext).settle();
    assert_eq!(status_left(&app), "◇ host-notes: Host notes › Notes");
    // Under a toast the name is the short one.
    let (mut app, _) = shown(120, 30, false, notes_spec(), notes_model(1));
    app.state.toast("Saved", crate::toast::ToastLevel::Info);
    app.settle();
    let last = app.screen().lines().last().unwrap_or_default().to_owned();
    assert!(last.trim_start().starts_with("◇ Host notes"), "{last}");
    assert!(!last.contains("host-notes:"), "{last}");

    // A long title: 20 cells of it, ending in `…`; the tab bar and the
    // chip keep their own 24.
    let long = spec(
        VIEW,
        "A very long title for one small view",
        &[("Hosts", PaneKind::List), ("Notes", PaneKind::KeyValue)],
        &[40, 60],
    );
    let (app, _) = shown(160, 30, false, long.clone(), notes_model(1));
    assert_eq!(
        status_left(&app),
        "◇ host-notes: A very long title f… › Hosts"
    );
    let (app, _) = shown(80, 24, true, long, notes_model(1));
    assert!(
        status_left(&app).starts_with("◇ A very long title f…"),
        "{}",
        status_left(&app)
    );
}

/// QA-2534: a title cannot draw a tab boundary of its own.
#[test]
fn a_title_cannot_fake_a_second_tab() {
    let fake = spec(
        VIEW,
        "Notes │ Proxy ┃ ◆ acme › x",
        &[("A │ B", PaneKind::List)],
        &[100],
    );
    for lens in [false, true] {
        let (app, id) = shown(120, 30, lens, fake.clone(), notes_model(1));
        let entry = app.state.tools.get(id).unwrap();
        assert_eq!(entry.desc.title, "Notes Proxy acme x");
        let screen = app.screen();
        assert!(screen.contains("◇ Notes Proxy acme x"), "{screen}");
        assert!(!screen.contains("Notes │"), "{screen}");
        assert!(!screen.contains("◆ acme"), "{screen}");
        assert!(screen.contains("A B"), "the pane title: {screen}");
        assert!(!screen.contains("A │ B"), "{screen}");
    }
}

#[test]
fn waiting_keeps_the_last_model_and_says_so() {
    for lens in [false, true] {
        let (mut app, id) = shown(80, 24, lens, notes_spec(), notes_model(1));
        app.notice(update(PLUGIN, VIEW, ViewUpdate::Waiting));
        app.settle();
        let screen = app.screen();
        assert!(screen.contains("waiting for host-notes…"), "{screen}");
        assert!(
            !screen.contains("2 flagged"),
            "the status gives way: {screen}"
        );
        assert!(
            screen.contains("api.shop.test"),
            "the model stays: {screen}"
        );
        assert!(screen.contains("5 rows · stale"), "{screen}");
        assert!(tab(&app, id).is_waiting());
        assert_screen!(
            app,
            if lens {
                "plugin_waiting_lens"
            } else {
                "plugin_waiting_classic"
            }
        );
        // The next answer clears it, silently.
        app.notice(model(PLUGIN, VIEW, notes_model(2)));
        app.settle();
        let screen = app.screen();
        assert!(!screen.contains("waiting for"), "{screen}");
        assert!(!screen.contains("stale"), "{screen}");
        assert!(screen.contains("2 flagged"), "{screen}");
    }
    // A first model that never comes: the loading text says who is slow.
    let (mut app, _) = opened(120, 30, false, notes_spec());
    app.notice(update(PLUGIN, VIEW, ViewUpdate::Waiting));
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("Loading Host notes"), "{screen}");
    assert!(screen.contains("waiting for host-notes…"), "{screen}");
    assert_screen!(app, "plugin_waiting_classic");
}

#[test]
fn an_unsupported_widget_is_a_placeholder_in_its_pane_only() {
    let unsupported = ViewModel::new(
        1,
        vec![
            PaneModel::list(host_rows()),
            PaneModel::Unsupported {
                title: Some("Graph".to_owned()),
                kind: "graph".to_owned(),
            },
        ],
    );
    for lens in [false, true] {
        let (app, _) = shown(80, 24, lens, notes_spec(), unsupported.clone());
        let screen = app.screen();
        assert!(screen.contains("Unsupported widget"), "{screen}");
        assert!(screen.contains("needs a newer hexe"), "{screen}");
        // Its chrome and the model's title stay; the other pane is whole.
        assert!(screen.contains("Graph"), "{screen}");
        assert!(screen.contains("api.shop.test"), "{screen}");
        assert_screen!(
            app,
            if lens {
                "plugin_unsupported_lens"
            } else {
                "plugin_unsupported_classic"
            }
        );
    }
    let (app, _) = shown(120, 30, false, notes_spec(), unsupported);
    assert_screen!(app, "plugin_unsupported_classic");
}

#[test]
fn a_clamped_pane_ends_in_a_fixed_notice() {
    let rows: Vec<StyledLine> = (0..MAX_ROWS + 20)
        .map(|n| StyledLine::plain(format!("host-{n:04}.shop.test")))
        .collect();
    let mut m = ViewModel::new(
        1,
        vec![
            PaneModel::list(rows),
            PaneModel::text(vec![StyledLine::plain("x".repeat(600)); 600]),
        ],
    );
    // What the engine does before a model leaves it.
    m.clamp();
    assert_eq!(m.panes[0].truncated(), Some(Truncation::Rows));
    assert_eq!(m.panes[1].truncated(), Some(Truncation::Text));
    let text_spec = spec(
        VIEW,
        "Host notes",
        &[("Hosts", PaneKind::List), ("Log", PaneKind::Text)],
        &[40, 60],
    );
    for lens in [false, true] {
        let (mut app, id) = shown(80, 24, lens, text_spec.clone(), m.clone());
        let screen = app.screen();
        assert!(screen.contains("! first 5000 rows shown"), "{screen}");
        assert!(screen.contains("! cut at 256 KiB"), "{screen}");
        assert!(screen.contains("5000+ rows"), "{screen}");
        // The position and (under the lens) the count say rows were
        // dropped: `1/5000+`, a bare `5000+`.
        assert!(screen.contains(" 1/5000+ "), "the position cue: {screen}");
        if lens {
            let first = screen.lines().nth(1).unwrap_or_default();
            assert!(first.trim_end().ends_with(" 5000+"), "{first}");
            assert!(!first.contains("rows"), "{first}");
        }
        assert_screen!(
            app,
            if lens {
                "plugin_truncated_lens"
            } else {
                "plugin_truncated_classic"
            }
        );
        // The notice is not scrolled away: at the end of the list it is
        // still the pane's last row.
        app.act(Action::ScrollBottom).settle();
        let screen = app.screen();
        assert_eq!(tab(&app, id).selected(0), MAX_ROWS - 1);
        assert!(screen.contains("host-4999.shop.test"), "{screen}");
        assert!(screen.contains("! first 5000 rows shown"), "{screen}");
        assert!(screen.contains(" 5000/5000+ "), "{screen}");
    }
    let (app, _) = shown(120, 30, false, text_spec, m);
    assert_screen!(app, "plugin_truncated_classic");

    // Long cells and too many columns say so too.
    let mut cells = ViewModel::new(
        1,
        vec![PaneModel::list(vec![StyledLine::plain("y".repeat(900))])],
    );
    cells.clamp();
    let (app, _) = shown(
        80,
        24,
        false,
        spec(VIEW, "Host notes", &[("Hosts", PaneKind::List)], &[100]),
        cells,
    );
    assert!(
        app.screen().contains("! long cells cut"),
        "{}",
        app.screen()
    );
}

// ---- the registry follows the engine ----------------------------------------------

#[test]
fn a_plugin_tab_goes_after_the_built_ins_and_is_reached_like_any_tab() {
    let mut app = App::sized(200, 24);
    let order_before: Vec<TabId> = app.state.tools.iter_ordered().map(|e| e.id()).collect();
    app.notice(views(vec![
        row(PLUGIN, notes_spec()),
        row(
            "acme.audit",
            spec("trail", "Audit trail", &[("Trail", PaneKind::Text)], &[100]),
        ),
    ]));
    let a = tab_of(&app, PLUGIN, VIEW);
    let b = tab_of(&app, "acme.audit", "trail");
    let order: Vec<TabId> = app.state.tools.iter_ordered().map(|e| e.id()).collect();
    assert_eq!(order[..order_before.len()], order_before[..]);
    assert_eq!(order[order_before.len()..], [a, b]);
    // Nothing became active by itself, and the built-ins' tab row is the
    // same with the two plugin tabs after it.
    assert_eq!(app.active(), ToolId::Proxy);
    // The tab bar: ST0.b: classic-only, delete with the classic shell.
    app.classic();
    let bar = app.screen().lines().next().unwrap_or_default().to_owned();
    let settings = bar.find("Apprentice").expect("the last built-in");
    let notes = bar.find("◇ Host notes").expect("the first plugin tab");
    let audit = bar.find("◇ Audit trail").expect("the second plugin tab");
    assert!(settings < notes && notes < audit, "{bar}");
    // The descriptor: the spec's title, the bare config key, a place.
    let entry = app.state.tools.get(a).unwrap();
    assert_eq!(entry.desc.title, "Host notes");
    assert_eq!(entry.desc.layout_key, "plugin-host-notes-hosts");
    assert_eq!(entry.desc.keymap_context, None);
    assert!(entry.desc.lens.is_empty());
    assert_eq!(
        entry
            .desc
            .palette
            .iter()
            .map(|p| p.action.clone())
            .collect::<Vec<_>>(),
        [Action::SelectTab(a)]
    );
    // Reached by Next/Previous tab, by a click on its label, by the
    // palette and the menus; never by a `tab.select.N` number.
    app.act(Action::SelectTab(ToolId::Apprentice.tab()));
    app.act(Action::TabNext);
    assert_eq!(app.active_tab(), a);
    app.act(Action::TabNext);
    assert_eq!(app.active_tab(), b);
    app.act(Action::TabNext);
    assert_eq!(app.active(), ToolId::Dashboard);
    app.act(Action::TabPrev);
    assert_eq!(app.active_tab(), b);
    let (x, y) = app.find(|t| *t == HitTarget::Tab(a));
    app.click(x, y);
    assert_eq!(app.active_tab(), a);
    assert!(!Action::SelectTab(a).is_bindable());
    assert_eq!(app.state.active_builtin(), None);
    // The palette lists it under its plugin; a search for the plugin id
    // finds it.
    let rows = app.state.plugin_palette_rows();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].0, Action::SelectTab(a));
    assert_eq!(rows[0].1, "◇ Plugin · host-notes: Go to Host notes");
    let mut palette = crate::palette::Palette::new().with_runtime(rows);
    palette.query = "host-notes".into();
    assert_eq!(palette.selected_action(), Some(Action::SelectTab(a)));
    // The navigation menu: after Extensions, with the plugin id, no key.
    let menu = app
        .state
        .quick_rows(crate::shell::quick_menu::QuickKind::Go);
    let at = menu
        .rows
        .iter()
        .position(|r| r.action == Action::Shell(crate::shell::quick_menu::ShellCmd::Extensions))
        .expect("the Extensions row");
    let next = &menu.rows[at + 1];
    assert_eq!(next.action, Action::SelectTab(a));
    assert_eq!(next.name, "◇ Host notes");
    assert_eq!(next.key, None);
    assert_eq!(menu.rows[at + 2].action, Action::SelectTab(b));
}

#[test]
fn unregistering_the_active_plugin_tab_focuses_extensions() {
    let (mut app, id) = shown(100, 24, true, notes_spec(), notes_model(1));
    assert_eq!(app.active_tab(), id);
    // The plugin was disabled or unloaded: the set no longer has the view.
    app.notice(views(Vec::new()));
    app.settle();
    assert_eq!(app.active(), ToolId::Extensions);
    assert!(app.state.tools.get(id).is_none());
    assert_eq!(app.state.tools.plugin_tabs(), 0);
    let screen = app.screen();
    assert!(!screen.contains("Host notes"), "{screen}");
    assert!(screen.contains("Extensions"), "{screen}");
    // The tab switch was an ordinary one: the keys are Extensions' now.
    assert!(app.chain().contains(&crate::keymap::Context::Extensions));

    // An inactive plugin tab that goes away changes nothing else.
    app.notice(views(vec![row(PLUGIN, notes_spec())]));
    let again = tab_of(&app, PLUGIN, VIEW);
    assert!(again > id, "a new slot, never the old one");
    app.act(Action::SelectTab(ToolId::Logger.tab()));
    app.notice(views(Vec::new()));
    assert_eq!(app.active(), ToolId::Logger);
    assert!(app.state.tools.get(again).is_none());
}

#[test]
fn stale_targets_and_actions_for_a_removed_plugin_tab_do_nothing() {
    let (mut app, id) = shown(100, 24, true, notes_spec(), notes_model(1));
    // Where a row and the tab's title were, in the last frame with the tab
    // (the title is on the context line).
    let row_at = app.find(|t| matches!(t, HitTarget::Row { tool, row: 2, .. } if *tool == id));
    let label_at = app.find_text("◇ Host notes");
    app.notice(views(Vec::new()));
    app.settle();
    assert_eq!(app.active(), ToolId::Extensions);
    let before = app.screen();
    // A queued action and old hit targets name a tab that is gone.
    app.act(Action::SelectTab(id));
    assert_eq!(app.active(), ToolId::Extensions);
    for stale in [
        HitTarget::Tab(id),
        HitTarget::Row {
            tool: id,
            pane: 0,
            row: 2,
        },
        HitTarget::Pane { tool: id, pane: 1 },
    ] {
        app.act(Action::Click(crate::action::MouseAt {
            column: row_at.0,
            row: row_at.1,
            target: Some(stale),
            mods: crate::keymap::Mods::NONE,
        }));
        assert_eq!(app.active(), ToolId::Extensions);
    }
    // The same cells, clicked for real, hit what is drawn there now.
    app.click(row_at.0, row_at.1);
    app.click(label_at.0, label_at.1);
    assert!(app.state.tools.get(id).is_none());
    assert!(app.state.plugin_tab(id).is_none());
    assert!(app.state.active_builtin().is_some());
    // The same key registered again is a different tab: the old id still
    // names nothing.
    app.notice(views(vec![row(PLUGIN, notes_spec())]));
    let again = tab_of(&app, PLUGIN, VIEW);
    assert_ne!(again, id);
    app.act(Action::SelectTab(id));
    assert_ne!(app.active_tab(), again);
    assert!(!before.is_empty());
}

#[test]
fn a_changed_declaration_replaces_the_tab_and_keeps_the_focus() {
    let (mut app, id) = shown(100, 24, true, notes_spec(), notes_model(1));
    // The same set again: the tab stays as it is, model and all.
    app.notice(views(vec![row(PLUGIN, notes_spec())]));
    assert_eq!(tab_of(&app, PLUGIN, VIEW), id);
    assert!(tab(&app, id).model().is_some());
    // Reloaded with another declaration: a new tab under the same key.
    let mut changed = notes_spec();
    changed.title = "Host notes 2".to_owned();
    app.notice(views(vec![row(PLUGIN, changed)]));
    let new = tab_of(&app, PLUGIN, VIEW);
    assert_ne!(new, id);
    assert_eq!(app.active_tab(), new);
    assert!(app.state.tools.get(id).is_none());
    assert!(app.screen().contains("◇ Host notes 2"), "{}", app.screen());
}

#[test]
fn a_model_for_another_view_or_an_older_rev_is_ignored() {
    let (mut app, id) = shown(100, 24, true, notes_spec(), notes_model(5));
    let mut other = notes_model(9);
    other.panes[0] = PaneModel::list(vec![StyledLine::plain("someone else's row")]);
    app.notice(model("other.plugin", VIEW, other.clone()));
    app.notice(model(PLUGIN, "other", other.clone()));
    // A late answer with an older `rev` than the one shown.
    other.rev = 4;
    app.notice(model(PLUGIN, VIEW, other));
    app.settle();
    assert_eq!(tab(&app, id).model().map(|m| m.rev), Some(5));
    assert!(!app.screen().contains("someone else"), "{}", app.screen());
}

#[test]
fn refused_views_are_said_once() {
    let mut app = App::sized(100, 24);
    let refused = || {
        EngineNotice::PluginViews(Box::new(ViewsUpdate {
            views: vec![row(PLUGIN, notes_spec())],
            refused: vec![
                RefusedRow {
                    plugin: PLUGIN.to_owned(),
                    view: "five".to_owned(),
                    reason: "more than 4 panes".to_owned(),
                },
                RefusedRow {
                    plugin: PLUGIN.to_owned(),
                    view: "none".to_owned(),
                    reason: "no panes".to_owned(),
                },
            ],
        }))
    };
    app.notice(refused());
    assert!(
        app.toast().starts_with("◇ host-notes: 2 views refused"),
        "{}",
        app.toast()
    );
    let shown = app.toasts_shown();
    app.notice(refused());
    assert_eq!(app.toasts_shown(), shown, "not again for the same refusals");
    // The Extensions detail lists the views and the refused ones.
    app.notice(EngineNotice::PluginsChanged(vec![
        crate::engine::plugins::PluginRow {
            id: PLUGIN.to_owned(),
            name: "Host notes".to_owned(),
            version: "1.0".to_owned(),
            source: "native",
            api_version: "1.0".to_owned(),
            state: "ENABLED",
            description: "Notes per host".to_owned(),
            surfaces: vec!["view"],
            fault: None,
            operations: Vec::new(),
            refused_operations: Vec::new(),
            pkg: None,
        },
    ]));
    app.act(Action::SelectTab(ToolId::Extensions.tab()))
        .settle();
    let screen = app.screen();
    assert!(screen.contains("views"), "{screen}");
    assert!(screen.contains("◇ hosts"), "{screen}");
    assert!(screen.contains("2 panes · place"), "{screen}");
    assert!(screen.contains("✗ five"), "{screen}");
    assert!(screen.contains("more than 4 panes"), "{screen}");
    assert!(screen.contains("no panes"), "{screen}");
    assert_screen!(app, "extensions_views");
}

/// One enabled plugin row for the Extensions tab.
fn enabled_row(id: &str, name: &str) -> crate::engine::plugins::PluginRow {
    crate::engine::plugins::PluginRow {
        id: id.to_owned(),
        name: name.to_owned(),
        version: "1.0".to_owned(),
        source: "native",
        api_version: "1.0".to_owned(),
        state: "ENABLED",
        description: String::new(),
        surfaces: vec!["view"],
        fault: None,
        operations: Vec::new(),
        refused_operations: Vec::new(),
        pkg: None,
    }
}

/// TV5 (the TV3 form of this test held that a hinted view stays a place
/// only): a view whose hint names a lens is also listed last in that
/// lens's view switcher; a name no lens has is said in Extensions and the
/// view is a place.
#[test]
fn a_lens_hint_lists_the_view_in_that_lens_and_an_unknown_one_is_said() {
    let mut known = notes_spec();
    known.lens_hint = Some(LensName::new("findings").unwrap());
    let mut unknown = spec("audit", "Audit", &[("Trail", PaneKind::Text)], &[100]);
    unknown.lens_hint = Some(LensName::new("Nowhere").unwrap());
    for (w, h) in [(80, 24), (160, 40)] {
        let mut app = App::sized(w, h);
        app.lens();
        app.notice(views(vec![
            row(PLUGIN, known.clone()),
            row(PLUGIN, unknown.clone()),
        ]));
        let id = tab_of(&app, PLUGIN, VIEW);
        let other = tab_of(&app, PLUGIN, "audit");
        // Still a place too: no lens placement of its own, one route.
        assert!(app.state.tools.get(id).unwrap().desc.lens.is_empty());
        app.notice(EngineNotice::PluginsChanged(vec![enabled_row(
            PLUGIN,
            "Host notes",
        )]));
        app.act(Action::SelectTab(ToolId::Extensions.tab()))
            .settle();
        let screen = app.screen();
        // Extensions says where each view shows.
        // (At 80 cells the pane wraps these lines.)
        assert!(screen.contains("· in Findings"), "{screen}");
        assert!(
            screen.contains("· place · lens \"Nowhere\" unknown"),
            "{screen}"
        );

        // The Findings lens: its switcher ends in the hinted view, and
        // only that one (the unknown hint is in no switcher).
        app.act(Action::SelectTab(ToolId::Findings.tab())).settle();
        let top: String = app.screen().lines().nth(1).unwrap_or_default().to_owned();
        assert!(top.contains("◇ Host notes"), "{w}x{h}: {top}");
        assert!(!top.contains("Audit"), "{top}");
        // A click on it goes to the tab: the one `Go to <Title>` route.
        let (x, y) = app.find_text("◇ Host notes");
        assert_eq!(y, 1, "the context line, under the stats bar");
        app.click(x + 2, y).settle();
        assert_eq!(app.active_tab(), id, "{}", app.screen());
        // The tab counts as that lens: the lens menu checks Findings.
        app.act(Action::LensMenu).settle();
        let screen = app.screen();
        let checked = screen
            .lines()
            .find(|l| l.contains("Go to Findings"))
            .unwrap_or_default();
        assert!(checked.contains('✓'), "{screen}");
        app.keys("esc").settle();
        // No other lens lists it.
        app.act(Action::SelectTab(ToolId::Proxy.tab())).settle();
        let top: String = app.screen().lines().nth(1).unwrap_or_default().to_owned();
        assert!(!top.contains('◇'), "{top}");
        // The place with the unknown hint is no lens's.
        app.act(Action::SelectTab(other)).settle();
        app.act(Action::LensMenu).settle();
        let screen = app.screen();
        assert!(
            !screen
                .lines()
                .any(|l| l.contains("Go to") && l.contains('✓')),
            "{screen}"
        );
        assert!(screen.contains("◇ Audit"), "{screen}");
        app.keys("esc").settle();
        // When the plugin goes, the switcher loses the item.
        app.notice(views(Vec::new()));
        app.act(Action::SelectTab(ToolId::Findings.tab())).settle();
        let top: String = app.screen().lines().nth(1).unwrap_or_default().to_owned();
        assert!(!top.contains('◇'), "{top}");
    }
    // Under the wide lens shell the rail marks the lens of a hinted tab.
    let mut app = App::sized(160, 40);
    app.lens();
    app.notice(views(vec![row(PLUGIN, known)]));
    app.act(Action::SelectTab(tab_of(&app, PLUGIN, VIEW)));
    app.notice(model(PLUGIN, VIEW, notes_model(1)));
    app.settle();
    assert_screen!(app, "plugin_hinted_lens");
    app.act(Action::SelectTab(ToolId::Findings.tab())).settle();
    assert_screen!(app, "findings_with_hinted_view_lens");
    app.resize(80, 24).settle();
    assert_screen!(app, "findings_with_hinted_view_lens");
}

/// TV5: the classic tab bar with 28 tabs (the 16 built-ins and 12 plugin
/// tabs) at 60, 80 and 120 columns. Whichever tab is active, the strip
/// scrolls to it, shows its `‹` / `›` markers on the sides that hide tabs,
/// and every label's hit target carries the `TabId` of the tab whose
/// title is drawn under it.
#[test]
fn twenty_eight_tabs_scroll_keep_the_active_one_and_hit_the_right_tab() {
    // ST0.b: classic-only, delete with the classic shell
    // Two plugins with six views each: within the cap of eight per plugin.
    let rows: Vec<ViewRow> = ["acme.one", "acme.two"]
        .into_iter()
        .flat_map(|plugin| {
            (0..6).map(move |n| {
                row(
                    plugin,
                    spec(
                        &format!("v{n}"),
                        &format!("{} view {n}", &plugin[5..]),
                        &[("Rows", PaneKind::List)],
                        &[100],
                    ),
                )
            })
        })
        .collect();
    for w in [60u16, 80, 120] {
        let mut app = App::sized(w, 24);
        app.classic();
        app.notice(views(rows.clone()));
        assert_eq!(app.state.tools.plugin_tabs(), 12);
        // Every tab, in tab-bar order, with the title its label shows.
        let tabs: Vec<(TabId, String)> = app
            .state
            .tools
            .iter_ordered()
            .map(|e| {
                let title = e.desc.title.to_string();
                let title = match e.key() {
                    TabKey::Plugin { .. } => format!("◇ {title}"),
                    TabKey::Builtin(_) => title,
                };
                (e.id(), title)
            })
            .collect();
        assert_eq!(tabs.len(), 28, "16 built-ins and 12 plugin tabs");
        let (first, last) = (tabs[0].0, tabs[27].0);
        for (id, title) in &tabs {
            app.act(Action::SelectTab(*id)).settle();
            assert_eq!(app.active_tab(), *id);
            let screen = app.screen();
            let bar: Vec<char> = screen.lines().next().unwrap_or_default().chars().collect();
            // The labels on screen, left to right: each hit target with
            // the text under it.
            let mut shown: Vec<(TabId, u16, String)> = app
                .hits()
                .regions()
                .iter()
                .filter_map(|(r, t)| match t {
                    HitTarget::Tab(tab) if r.y == 0 => Some((
                        *tab,
                        r.x,
                        bar.iter()
                            .skip(usize::from(r.x))
                            .take(usize::from(r.width))
                            .collect::<String>(),
                    )),
                    _ => None,
                })
                .collect();
            shown.sort_by_key(|(_, x, _)| *x);
            assert!(shown.len() < 28, "{w}: 28 tabs cannot all fit");
            // The active tab is one of them, with its whole title.
            let mine = shown
                .iter()
                .find(|(tab, _, _)| tab == id)
                .unwrap_or_else(|| panic!("{w}: {title} is not on screen\n{screen}"));
            assert_eq!(mine.2.trim(), title, "{w}\n{screen}");
            // Each target is over its own tab's label, and the visible
            // tabs are a run of neighbours in tab order.
            let order: Vec<usize> = shown
                .iter()
                .map(|(tab, _, text)| {
                    let at = tabs.iter().position(|(t, _)| t == tab).expect("a tab");
                    assert_eq!(text.trim(), tabs[at].1, "{w}: wrong label under {tab:?}");
                    at
                })
                .collect();
            assert!(order.windows(2).all(|p| p[1] == p[0] + 1), "{w}: {order:?}");
            // The markers say which sides hide tabs.
            let hides_left = !shown.iter().any(|(tab, _, _)| *tab == first);
            let hides_right = !shown.iter().any(|(tab, _, _)| *tab == last);
            assert!(hides_left || hides_right);
            assert_eq!(bar.first() == Some(&'‹'), hides_left, "{w}\n{screen}");
            assert_eq!(
                bar.iter().rev().find(|c| **c != ' ') == Some(&'›'),
                hides_right,
                "{w}\n{screen}"
            );
        }
        // A click on a label goes to the tab it names, built-in or
        // plugin, wherever the strip is scrolled to.
        for pick in [0usize, 9, 15, 16, 21, 27] {
            let (id, _) = tabs[pick];
            // Bring a neighbour on screen first, then click the target.
            let near = tabs[pick.saturating_sub(1)].0;
            app.act(Action::SelectTab(near)).settle();
            let (x, y) = app.find(|t| *t == HitTarget::Tab(id));
            app.click(x, y).settle();
            assert_eq!(app.active_tab(), id, "{w}: tab {pick}");
        }
        // Next and Previous walk all 28 and wrap.
        app.act(Action::SelectTab(first)).settle();
        for (id, _) in tabs.iter().skip(1) {
            app.act(Action::TabNext).settle();
            assert_eq!(app.active_tab(), *id);
        }
        app.act(Action::TabNext).settle();
        assert_eq!(app.active_tab(), first);
        app.act(Action::TabPrev).settle();
        assert_eq!(app.active_tab(), last);
        assert_screen!(app, "tab_bar_28_tabs_last_active");
        app.act(Action::SelectTab(tabs[16].0)).settle();
        assert_screen!(app, "tab_bar_28_tabs_first_plugin_active");
    }
    // Unloading one plugin while one of its tabs is active: the strip
    // follows to Extensions and the other plugin's six tabs stay.
    let mut app = App::sized(80, 24);
    app.classic();
    app.notice(views(rows.clone()));
    let gone = tab_of(&app, "acme.two", "v5");
    app.act(Action::SelectTab(gone)).settle();
    app.notice(views(rows.into_iter().take(6).collect()));
    app.settle();
    assert_eq!(app.active(), ToolId::Extensions);
    assert_eq!(app.state.tools.plugin_tabs(), 6);
    let (_, y) = app.find(|t| *t == HitTarget::Tab(ToolId::Extensions.tab()));
    assert_eq!(y, 0);
}

/// TV5: the plugin tabs of the navigation menu stand under a muted
/// `Plugins` heading; on a short screen the block gives way, heading and
/// all (the palette still lists every tab).
#[test]
fn the_navigation_menu_groups_plugin_tabs_under_a_heading() {
    use crate::shell::quick_menu::{QuickKind, ShellCmd};
    for lens in [false, true] {
        let mut app = App::sized(80, 24);
        if lens {
            app.lens();
        } else {
            // ST0.b: classic-only, delete with the classic shell (the classic half).
            app.classic();
        }
        // No plugin tab: no heading.
        let menu = app.state.quick_rows(QuickKind::Go);
        assert!(menu.group_headings.is_empty());
        app.notice(views(vec![row(PLUGIN, notes_spec())]));
        let id = tab_of(&app, PLUGIN, VIEW);
        let menu = app.state.quick_rows(QuickKind::Go);
        let (col, at, title) = menu.group_headings.first().expect("a heading").clone();
        assert_eq!((col, title.as_str()), (1, "Plugins"));
        assert_eq!(menu.rows[at].action, Action::SelectTab(id));
        assert_eq!(
            menu.rows[at - 1].action,
            Action::Shell(ShellCmd::Extensions),
            "right after Extensions"
        );
        // On screen: the heading, then the row; click and Enter both go.
        app.act(Action::Shell(ShellCmd::GoMenu)).settle();
        let screen = app.screen();
        let heading = screen
            .lines()
            .position(|l| l.contains("Plugins"))
            .unwrap_or_else(|| panic!("no heading: {screen}"));
        let tab_row = screen
            .lines()
            .position(|l| l.contains("◇ Host notes") && l.contains("host-notes"))
            .unwrap_or_else(|| panic!("no row: {screen}"));
        assert_eq!(tab_row, heading + 1, "{screen}");
        assert_screen!(
            app,
            if lens {
                "go_menu_plugins_lens"
            } else {
                "go_menu_plugins_classic"
            }
        );
        let (x, y) = app.find_text("◇ Host notes");
        app.click(x + 2, y).settle();
        assert_eq!(app.active_tab(), id);
        // 60x16: the block gives way as a whole.
        app.act(Action::SelectTab(ToolId::Proxy.tab()));
        app.resize(60, 16).settle();
        let menu = app.state.quick_rows(QuickKind::Go);
        assert!(menu.group_headings.is_empty());
        assert!(!menu.rows.iter().any(|r| r.action == Action::SelectTab(id)));
        assert_eq!(app.state.plugin_palette_rows().len(), 1);
    }
}

/// TV5: on a plugin tab the Space menu ends in the view's own actions,
/// under the plugin's name; on any other tab it has no plugin rows.
#[test]
fn the_space_menu_lists_the_views_actions_on_a_plugin_tab_only() {
    use crate::shell::quick_menu::QuickKind;
    for lens in [false, true] {
        let (mut app, id) = shown(120, 30, lens, keyed_spec(), actions_model(1));
        sent(&mut app, id);
        let menu = app.state.quick_rows(QuickKind::Space);
        let (col, at, title) = menu.group_headings.first().expect("a group").clone();
        assert_eq!((col, title.as_str()), (3, "◇ host-notes"));
        let names: Vec<&str> = menu.rows[at..].iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Refresh", "Add note", "Export"]);
        // No letters; the disabled one keeps its reason.
        assert!(menu.rows[at..].iter().all(|r| r.key.is_none()));
        assert_eq!(
            menu.rows[at + 2].disabled.as_deref(),
            Some("nothing to export")
        );
        app.act(Action::Shell(crate::shell::quick_menu::ShellCmd::SpaceMenu))
            .settle();
        assert!(
            matches!(&app.state.overlay, Some(crate::app::Overlay::Quick(q)) if q.kind == QuickKind::Space),
            "{}",
            app.screen()
        );
        assert_screen!(
            app,
            if lens {
                "space_menu_plugin_group_lens"
            } else {
                "space_menu_plugin_group_classic"
            }
        );
        // By mouse: a click on the row runs the action.
        let (x, y) = app.find_text("Add note  ");
        app.click(x, y).settle();
        assert_eq!(sent(&mut app, id), [invoke("add_note")], "{}", app.screen());
        assert!(app.state.overlay.is_none());
        // The disabled row says why in the plugin's attributed words and
        // the menu stays.
        app.act(Action::Shell(crate::shell::quick_menu::ShellCmd::SpaceMenu))
            .settle();
        let (x, y) = app.find_text("Export  ");
        app.click(x, y).settle();
        assert_eq!(sent(&mut app, id), []);
        assert_eq!(app.toast(), "◇ host-notes: Export · nothing to export");
        assert!(matches!(
            &app.state.overlay,
            Some(crate::app::Overlay::Quick(_))
        ));
        app.keys("esc").settle();
        // Another tab: no plugin rows.
        app.act(Action::SelectTab(ToolId::Proxy.tab())).settle();
        let menu = app.state.quick_rows(QuickKind::Space);
        // Only the tool's own rows (UX-01-05), no plugin heading.
        assert!(!menu
            .group_headings
            .iter()
            .any(|(_, _, h)| h.contains("Host notes")));
        assert!(!menu
            .rows
            .iter()
            .any(|r| matches!(r.action, Action::PluginView { .. })));
    }
    // More than a handful: the last row opens the actions menu.
    let mut m = notes_model(1);
    m.actions = (0..9)
        .map(|i| ActionDecl::new(format!("a{i}"), format!("Action {i}")))
        .collect();
    let (app, _) = shown(120, 30, true, notes_spec(), m);
    let menu = app.state.quick_rows(QuickKind::Space);
    let last = menu.rows.last().unwrap();
    assert_eq!(last.name, "+5 more");
    assert_eq!(last.action, Action::PluginViewActions);
}

/// PC3 acceptance 7: on a plugin tab with plugin commands registered, the
/// view's own group comes first and whole, then `◇ Plugins`.
#[test]
fn a_plugin_tabs_group_sits_above_the_plugin_commands() {
    use crate::engine::plugin_commands::{CommandRow, CommandsUpdate};
    use crate::shell::quick_menu::QuickKind;
    let (mut app, id) = shown(120, 40, true, keyed_spec(), actions_model(1));
    sent(&mut app, id);
    let cmd = |id: &str, title: &str| CommandRow {
        plugin: "acme.oast".to_owned(),
        id: id.to_owned(),
        title: title.to_owned(),
        hint: String::new(),
        key: None,
        generation: 1,
        fault: None,
        loading: false,
    };
    app.notice(EngineNotice::PluginCommands(Box::new(CommandsUpdate {
        commands: vec![cmd("scan", "Scan hosts"), cmd("clean", "Clear callbacks")],
        refused: Vec::new(),
    })));
    let menu = app.state.quick_rows(QuickKind::Space);
    let titles: Vec<&str> = menu
        .group_headings
        .iter()
        .map(|(_, _, t)| t.as_str())
        .collect();
    let view = titles.iter().position(|t| *t == "◇ host-notes");
    let cmds = titles.iter().position(|t| *t == "◇ Plugins");
    assert!(view.is_some() && view < cmds, "{titles:?}");
    let names: Vec<&str> = menu.rows.iter().map(|r| r.name.as_str()).collect();
    for name in ["Refresh", "Add note", "Export"] {
        assert!(names.contains(&name), "{names:?}");
    }
    app.act(Action::Shell(crate::shell::quick_menu::ShellCmd::SpaceMenu))
        .settle();
    assert_screen!(app, "pc3_space_with_plugin_tab");
}

/// TV5: a view's row in the Extensions detail is a hit target: a click
/// (or Enter) goes to its tab; with the plugin disabled there is no tab
/// and a toast says so.
#[test]
fn extensions_view_rows_go_to_their_tabs_by_click_and_enter() {
    for lens in [false, true] {
        let mut app = App::sized(120, 30);
        if lens {
            app.lens();
        } else {
            // ST0.b: classic-only, delete with the classic shell (the classic half).
            app.classic();
        }
        let audit = spec("audit", "Audit", &[("Trail", PaneKind::Text)], &[100]);
        app.notice(views(vec![row(PLUGIN, notes_spec()), row(PLUGIN, audit)]));
        app.notice(EngineNotice::PluginsChanged(vec![enabled_row(
            PLUGIN,
            "Host notes",
        )]));
        let hosts = tab_of(&app, PLUGIN, VIEW);
        let trail = tab_of(&app, PLUGIN, "audit");
        app.act(Action::SelectTab(ToolId::Extensions.tab()))
            .settle();
        // Both rows are hit targets of the detail pane.
        let rows: Vec<u64> = app
            .hits()
            .regions()
            .iter()
            .filter_map(|(_, t)| match t {
                HitTarget::Row { pane: 1, row, .. } => Some(*row),
                _ => None,
            })
            .collect();
        assert_eq!(rows, [0, 1], "{}", app.screen());
        // Click the second view's row.
        let (x, y) = app.find_text("Audit");
        app.click(x, y).settle();
        assert_eq!(app.active_tab(), trail, "{}", app.screen());
        // Enter on the plugin goes to its first view.
        app.act(Action::SelectTab(ToolId::Extensions.tab()))
            .settle();
        app.keys("enter").settle();
        assert_eq!(app.active_tab(), hosts);
        // Its views gone (the plugin was disabled): the row has no tab
        // to go to, and Enter says so instead of doing nothing.
        app.act(Action::SelectTab(ToolId::Extensions.tab()))
            .settle();
        app.notice(views(Vec::new()));
        app.keys("enter").settle();
        assert_eq!(app.active(), ToolId::Extensions);
        assert_eq!(app.toast(), "This plugin has no view to go to");
        // A stale request for a view without a tab is said, attributed.
        app.request(crate::tools::AppRequest::ShowPluginView {
            plugin: PLUGIN.to_owned(),
            view: VIEW.to_owned(),
        });
        assert_eq!(app.toast(), "◇ host-notes: hosts · plugin not enabled");
    }
}

#[test]
fn hostile_titles_and_cells_never_reach_a_cell_raw() {
    let bidi = '\u{202e}';
    let esc = '\u{1b}';
    let hostile = spec(
        VIEW,
        &format!("◇ ~Evil{bidi}tab{esc}[2J  Proxy\n\t!"),
        &[
            (&format!("{esc}]0;pwn{bidi}"), PaneKind::List),
            ("Notes", PaneKind::KeyValue),
        ],
        &[40, 60],
    );
    let m = ViewModel {
        status: Some(StyledLine::plain(format!("ok{esc}[31m{bidi}status"))),
        ..ViewModel::new(
            1,
            vec![
                PaneModel::list(vec![
                    StyledLine::plain(format!("row{esc}[2J{bidi}one\u{200b}\u{7}")),
                    StyledLine::role("a\tb\nc", StyleRole::Error),
                ]),
                PaneModel::key_value(vec![(
                    format!("key{esc}{bidi}"),
                    StyledLine::plain(format!("value{bidi}\u{0}")),
                )]),
            ],
        )
    };
    for lens in [false, true] {
        for (w, h) in [(80, 24), (160, 40)] {
            let (mut app, id) = shown(w, h, lens, hostile.clone(), m.clone());
            // Every cell of the frame: no control, bidi or zero-width
            // character anywhere, whatever the plugin sent.
            let buffer = app.buffer().clone();
            for cell in buffer.content() {
                for c in cell.symbol().chars() {
                    assert!(
                        !hexe_core::http::display::is_hidden_char(c),
                        "{c:?} reached a cell ({w}x{h}, lens {lens})"
                    );
                }
            }
            let screen = app.screen();
            // Escapes are shown, not obeyed.
            assert!(screen.contains("row\\x1b[2J\\u{202e}one"), "{screen}");
            assert!(screen.contains("\\x0a"), "a line break in a row: {screen}");
            // The title is cleaned for chrome: no fake marker, no fake
            // built-in name glued on by whitespace tricks.
            let title = &app.state.tools.get(id).unwrap().desc.title;
            assert_eq!(title, "Evil·tab·[2J Proxy !");
            if !lens {
                let bar = screen.lines().next().unwrap_or_default().to_owned();
                assert!(bar.contains("◇ Evil·tab·[2J Proxy !"), "{bar}");
                // Exactly one marker before it: hexe's.
                assert!(!bar.contains("◇ ◇") && !bar.contains("◇ ~"), "{bar}");
            }
            // The app keeps running on it.
            app.act(Action::ScrollDown).act(Action::FocusNext).settle();
        }
    }
    // An empty title falls back to the view id.
    let blank = spec(VIEW, " \u{200b}\n ", &[("", PaneKind::List)], &[100]);
    let (app, id) = opened(80, 24, true, blank);
    assert_eq!(app.state.tools.get(id).unwrap().desc.title, "·");
    let empty = spec(VIEW, "   ", &[("", PaneKind::List)], &[100]);
    let mut app2 = App::sized(80, 24);
    app2.notice(views(vec![row("other.plugin", empty)]));
    let id2 = tab_of(&app2, "other.plugin", VIEW);
    assert_eq!(app2.state.tools.get(id2).unwrap().desc.title, VIEW);
    // A long title is cut for the tab bar with `…`. ST0.b: classic-only,
    // delete with the classic shell (the tab bar).
    let long = spec(
        VIEW,
        &"Wide title ".repeat(5),
        &[("P", PaneKind::List)],
        &[100],
    );
    let (app, _) = opened(200, 24, false, long);
    let bar = app.screen().lines().next().unwrap_or_default().to_owned();
    let label = bar.split('◇').nth(1).unwrap_or_default().trim().to_owned();
    assert!(label.ends_with('…'), "{bar}");
    assert!(label.chars().count() <= 24, "{label}");
}

// ---- local state: focus, selection, scrolling ---------------------------------------

#[test]
fn keys_and_the_mouse_move_the_local_state_only() {
    let (mut app, id) = shown(120, 30, true, notes_spec(), notes_model(1));
    assert_eq!(tab(&app, id).selected(0), 0);
    assert_eq!(app.chain().first(), Some(&crate::keymap::Context::List));
    // The list keys move the selection.
    app.keys("down down");
    assert_eq!(tab(&app, id).selected(0), 2);
    assert!(app.screen().contains("▸ cdn.shop.test"), "{}", app.screen());
    app.keys("up");
    assert_eq!(tab(&app, id).selected(0), 1);
    app.act(Action::ScrollBottom);
    assert_eq!(tab(&app, id).selected(0), 4);
    app.act(Action::ScrollTop);
    assert_eq!(tab(&app, id).selected(0), 0);
    // A click on a row selects it; a click in the other pane focuses it.
    let (x, y) = app.find(|t| matches!(t, HitTarget::Row { tool, row: 3, .. } if *tool == id));
    app.click(x, y);
    assert_eq!(tab(&app, id).selected(0), 3);
    assert_eq!(tab(&app, id).panes().focus(), 0);
    let (x, y) = app.find(|t| *t == HitTarget::Pane { tool: id, pane: 1 });
    app.click(x, y);
    assert_eq!(tab(&app, id).panes().focus(), 1);
    assert!(
        app.screen().contains("Host notes › Notes"),
        "{}",
        app.screen()
    );
    // Focus cycles in declaration order.
    app.act(Action::FocusNext);
    assert_eq!(tab(&app, id).panes().focus(), 0);
    // The selection is kept by row index across a model update, clamped.
    app.act(Action::ScrollBottom);
    let mut shorter = notes_model(2);
    shorter.panes[0] = PaneModel::list(host_rows().into_iter().take(2).collect());
    app.notice(model(PLUGIN, VIEW, shorter));
    assert_eq!(tab(&app, id).selected(0), 1);
    // Nothing went to an engine: the tab is read-only (no engine here, and
    // no request was queued for one).
    assert!(app.state.engine.is_none());
}

#[test]
fn the_wheel_scrolls_the_window_and_keys_bring_the_selection_back() {
    let rows: Vec<StyledLine> = (0..200)
        .map(|n| StyledLine::plain(format!("row {n:03}")))
        .collect();
    let lines: Vec<StyledLine> = (0..200)
        .map(|n| StyledLine::plain(format!("line {n:03} of the log")))
        .collect();
    let m = ViewModel::new(1, vec![PaneModel::list(rows), PaneModel::text(lines)]);
    let s = spec(
        VIEW,
        "Host notes",
        &[("Hosts", PaneKind::List), ("Log", PaneKind::Text)],
        &[40, 60],
    );
    let (mut app, id) = shown(80, 24, true, s, m);
    let (lx, ly) = app.find(|t| matches!(t, HitTarget::Row { tool, row: 1, .. } if *tool == id));
    // The wheel moves the window, not the selection.
    app.wheel(lx, ly, 2).settle();
    assert_eq!(tab(&app, id).selected(0), 0);
    let screen = app.screen();
    assert!(!screen.contains("row 000"), "{screen}");
    assert!(screen.contains("row 006"), "{screen}");
    // A key moves the selection and brings it back on screen.
    app.keys("down").settle();
    assert_eq!(tab(&app, id).selected(0), 1);
    assert!(app.screen().contains("▸ row 001"), "{}", app.screen());
    // Paging keeps the selection visible.
    app.act(Action::PageDown).act(Action::PageDown).settle();
    assert_eq!(tab(&app, id).selected(0), 21);
    assert!(app.screen().contains("▸ row 021"), "{}", app.screen());
    assert!(app.screen().contains("22/200"), "{}", app.screen());
    // The text pane scrolls by rows and shows how far.
    let (tx, ty) = app.find(|t| *t == HitTarget::Pane { tool: id, pane: 1 });
    app.wheel(tx, ty.saturating_add(3), 4).settle();
    let screen = app.screen();
    assert!(!screen.contains("line 000"), "{screen}");
    assert!(screen.contains("line 012"), "{screen}");
    assert!(screen.contains("Log · 6%"), "{screen}");
    app.click(tx, ty.saturating_add(3));
    app.act(Action::ScrollBottom).settle();
    let screen = app.screen();
    assert!(screen.contains("line 199"), "{screen}");
    assert!(screen.contains("Log · 100%"), "{screen}");
    app.act(Action::ScrollTop).settle();
    assert!(app.screen().contains("line 000"), "{}", app.screen());
    assert!(!app.screen().contains('%'), "{}", app.screen());
}

#[test]
fn a_short_terminal_shows_one_pane_at_a_time() {
    let four = spec(
        VIEW,
        "Host notes",
        &[
            ("One", PaneKind::List),
            ("Two", PaneKind::List),
            ("Three", PaneKind::Text),
            ("Four", PaneKind::KeyValue),
        ],
        &[25, 25, 25, 25],
    );
    let m = ViewModel::new(
        1,
        vec![
            PaneModel::list(vec![StyledLine::plain("first pane row")]),
            PaneModel::list(vec![StyledLine::plain("second pane row")]),
            PaneModel::text(vec![StyledLine::plain("third pane text")]),
            PaneModel::key_value(vec![(
                "k".to_owned(),
                StyledLine::plain("fourth pane value"),
            )]),
        ],
    );
    for lens in [false, true] {
        let (mut app, _) = shown(60, 16, lens, four.clone(), m.clone());
        let screen = app.screen();
        assert!(screen.contains("first pane row"), "{screen}");
        assert!(!screen.contains("second pane row"), "{screen}");
        assert!(screen.contains("pane 1 of 4"), "{screen}");
        app.act(Action::FocusNext).settle();
        let screen = app.screen();
        assert!(screen.contains("second pane row"), "{screen}");
        assert!(!screen.contains("first pane row"), "{screen}");
        // The meta names the pane and the live key to the next one.
        assert!(
            screen.contains("Two · 1 row · pane 2 of 4 · Tab"),
            "{screen}"
        );
        assert_screen!(
            app,
            if lens {
                "plugin_one_pane_lens"
            } else {
                "plugin_one_pane_classic"
            }
        );
    }
    // With room, all four show.
    let (app, _) = shown(160, 40, false, four, m);
    let screen = app.screen();
    for text in [
        "first pane row",
        "second pane row",
        "third pane text",
        "fourth pane value",
    ] {
        assert!(screen.contains(text), "{text}: {screen}");
    }
}

#[test]
fn table_columns_shrink_then_drop_and_the_first_stays() {
    use super::render::table_widths;
    // Everything fits: the last column takes the spare room.
    assert_eq!(table_widths(&[10, 5, 8], 40), (vec![10, 5, 21], 0));
    // Too wide: the widest shrink first, never below six.
    let (w, dropped) = table_widths(&[30, 30, 5], 50);
    assert_eq!(dropped, 0);
    assert_eq!(w.iter().sum::<u16>() + 4, 50);
    assert!(w.iter().all(|c| *c >= 5), "{w:?}");
    // Still too wide at six each: columns drop from the right.
    let (w, dropped) = table_widths(&[20; 16], 40);
    assert!(dropped > 0 && !w.is_empty(), "{w:?} {dropped}");
    assert_eq!(w.len() + dropped, 16);
    // No room at all: the first column is what is left, and nothing
    // panics.
    for avail in 0..12 {
        let (w, dropped) = table_widths(&[40, 40, 40], avail);
        assert_eq!(w.len(), 1, "{avail}");
        assert_eq!(dropped, 2, "{avail}");
    }
    assert_eq!(table_widths(&[], 10), (Vec::new(), 0));
}

#[test]
fn plain_glyphs_draw_the_tilde_marker() {
    let (mut app, _) = shown(160, 40, true, notes_spec(), notes_model(1));
    app.plain_glyphs();
    let screen = app.screen();
    assert!(screen.contains("~ Host notes"), "{screen}");
    assert!(screen.contains("~ host-notes"), "{screen}");
    assert!(!screen.contains('◇'), "{screen}");
}

/// UX review 8 and QA-2551: what the tab itself says and lists (its
/// toasts, the heading of the actions menu and of the row menu) carries
/// the marker of the glyphs in use, never a literal `◇`.
#[test]
fn plain_glyphs_mark_the_toasts_and_the_menu_headings_too() {
    let (mut app, id) = shown(100, 24, true, notes_spec(), actions_model(1));
    app.plain_glyphs();
    app.act(run(id, "export"));
    assert!(app.toast().starts_with("~ hos"), "{}", app.toast());
    app.act(Action::PluginViewActions).settle();
    let screen = app.screen();
    assert!(screen.contains("~ host-notes"), "{screen}");
    assert!(!screen.contains('◇'), "{screen}");
    app.keys("esc");
    app.act(Action::ContextMenu).settle();
    assert!(app.state.overlay.is_some(), "the row menu");
    let screen = app.screen();
    assert!(!screen.contains('◇'), "{screen}");
    app.keys("esc");
    // A notice of the plugin's own and hexe's word about it.
    app.notice(effects(vec![ViewEffect::Notify("noted".to_owned())]));
    assert_eq!(app.toast(), "~ host-notes: noted");
    app.notice(EngineNotice::PluginViewDropped {
        plugin: PLUGIN.to_owned(),
        view: VIEW.to_owned(),
        request: 4,
    });
    assert_eq!(app.toast(), "~ host-notes: busy · not run, try again");
}

/// QA-2551: the one form of a toast about a plugin. Over the budget the
/// id gives way first, then the label; the reason is cut last.
/// TV5 (the UX re-check's order; TV4 cut the id first and said
/// `unavailable` before every reason): the plugin id stays whole where it
/// can, the label is cut next, the reason is kept, the id goes last.
#[test]
fn a_toast_about_a_plugin_keeps_the_id_cuts_the_label_and_keeps_the_reason() {
    use super::{attributed, attributed_in};
    // The demo's own case: at the 44-cell toast budget all of it fits
    // (43 cells), in the wide form.
    let wide = "◇ hexe.demo: Note this host · select a host";
    assert_eq!(
        attributed("◇", "hexe.demo", Some("Note this host"), "· select a host"),
        wide
    );
    assert!(crate::ui::width(wide) <= TOAST_CELLS);
    // One cell short of the room, the label is what gives way: the id
    // and the reason are whole.
    assert_eq!(
        attributed_in(
            42,
            "◇",
            "hexe.demo",
            Some("Note this host"),
            "· select a host"
        ),
        "◇ hexe.demo: Note this ho… · select a host"
    );
    // The same at 44 cells with a longer label.
    let t = attributed(
        "◇",
        "hexe.demo",
        Some("Record as a finding"),
        "· select a host",
    );
    assert_eq!(t, "◇ hexe.demo: Record as a fi… · select a host");
    assert_eq!(crate::ui::width(&t), TOAST_CELLS);
    // No label: hexe's own words about the plugin.
    assert_eq!(
        attributed("~", "notes", None, "reloading…"),
        "~ notes: reloading…"
    );
    // The label goes down to four cells before the id loses anything.
    let t = attributed(
        "◇",
        "host-notes",
        Some("Record as a finding"),
        "· select a host and a row",
    );
    assert_eq!(t, "◇ host-notes: Rec… · select a host and a row");
    assert_eq!(crate::ui::width(&t), TOAST_CELLS);
    // Then the id, as far as needed; the reason is still whole.
    let t = attributed(
        "◇",
        "acme.a-very-long-plugin-name",
        Some("Record as a finding"),
        "· select a host first, then",
    );
    assert_eq!(t, "◇ acme.a-…: Rec… · select a host first, then");
    assert_eq!(crate::ui::width(&t), TOAST_CELLS);
    // A reason no cut can make room for ends in `…`; the marker, the
    // id's first letter and a few cells of the label stay.
    let t = attributed(
        "◇",
        "acme.a-very-long-plugin-name",
        Some("Record as a finding"),
        &format!("· {}", "why ".repeat(20)),
    );
    assert!(t.starts_with("◇ a…: Rec… · why why"), "{t}");
    assert!(t.ends_with('…'), "{t}");
    assert_eq!(crate::ui::width(&t), TOAST_CELLS);
    // The id is cleaned: it cannot bring a marker or a hidden character.
    let t = attributed("◇", "◇ fake\u{202e}", None, "x");
    assert!(!t.contains('\u{202e}') && !t.contains("◇ ◇"), "{t}");
}

/// QA-2560: what a plugin says in a toast follows the rule of the row the
/// words came from: the glyphs hexe draws as structure are escapes, every
/// run of blanks is one space.
#[test]
fn a_plugins_toast_text_gets_the_row_rule() {
    use super::notice;
    assert_eq!(
        notice("◇", "hexe.demo", "noted pipe│bar.test"),
        "◇ hexe.demo: noted pipe\\u{2502}bar.test"
    );
    assert_eq!(
        notice("◇", "hexe.demo", "noted dia◇mond.test"),
        "◇ hexe.demo: noted dia\\u{25c7}mond.test"
    );
    assert_eq!(
        notice(
            "◇",
            "hexe.demo",
            "noted nb\u{a0}\u{a0}\u{a0}\u{a0}sp.test\u{3000}\u{3000}\u{3000}99999"
        ),
        "◇ hexe.demo: noted nb sp.test 99999"
    );
    // Blanks at either end are not shown, runs of plain spaces are one.
    assert_eq!(
        notice("◇", "hexe.demo", "  a   b \u{3000}"),
        "◇ hexe.demo: a b"
    );
    // The rest of the escape model still holds, and the budget.
    let t = notice("◇", "hexe.demo", "x\u{202e}y\u{1b}[31m");
    assert!(!t.contains('\u{202e}') && !t.contains('\u{1b}'), "{t}");
    assert!(crate::ui::width(&notice("◇", "hexe.demo", &"│".repeat(60))) <= TOAST_CELLS);

    // Through the app: a `Notify` with a hostile host name.
    let (mut app, _) = shown(100, 24, true, notes_spec(), actions_model(1));
    app.notice(effects(vec![ViewEffect::Notify(
        "noted pipe│bar.test".to_owned(),
    )]));
    assert_eq!(app.toast(), "◇ host-notes: noted pipe\\u{2502}bar.test");
}

// ---- layouts ----------------------------------------------------------------------

fn config_from(text: &str) -> crate::config::Config {
    match crate::config::from_sources(
        std::path::Path::new("/nonexistent/hexe-tv3-test"),
        &crate::config::Sources {
            config: Some(text.to_owned()),
            keymap: Some(String::new()),
            theme: None,
        },
    ) {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    }
}

/// TV5 (the TV3 form of this test held the opposite, "not yet"): a plugin
/// tab reads and writes its own `[layout.plugin-<plugin>-<view>]` table
/// and nobody else's.
#[test]
fn a_plugin_tab_reads_and_writes_only_its_own_layout() {
    let (mut app, id) = shown(120, 30, true, notes_spec(), notes_model(1));
    let declared = tab(&app, id).panes().current_ratio();
    assert_eq!(declared, [40, 60]);
    // The declared split is the default: nothing to save.
    assert!(layout_tables(&app, id).iter().all(|(_, set)| !set));
    // A config with a layout for the built-in the tab's view answers
    // `id()` with, and one under the plugin tab's own key: each tab reads
    // its own.
    let config = config_from(
        "[layout.extensions]\nratio = [20, 80]\n\n\
         [layout.plugin-host-notes-hosts]\nratio = [70, 30]\n",
    );
    assert!(app.state.config_loaded(&Arc::new(config), true));
    app.settle();
    assert_eq!(tab(&app, id).panes().current_ratio(), [70, 30]);
    let ext = app.state.tools.builtin(ToolId::Extensions).unwrap();
    assert_eq!(ext.panes().current_ratio(), [20, 80]);
    // Resizing the plugin tab's split is saved under its own key only.
    app.act(Action::PaneGrow).settle();
    let resized = tab(&app, id).panes().current_ratio();
    assert_ne!(resized, [70, 30]);
    let tables = layout_tables(&app, id);
    assert!(tables.iter().any(|(_, set)| *set), "{tables:?}");
    for (table, _) in &tables {
        assert_eq!(table[0], "layout");
        assert_eq!(table[1], "plugin-host-notes-hosts", "{tables:?}");
    }
    // Extensions' own edits are untouched by the plugin tab's resize.
    let ext_edits = format!(
        "{:?}",
        app.state.tool_layout_edits(ToolId::Extensions.tab())
    );
    assert!(!ext_edits.contains("plugin-"), "{ext_edits}");
    assert_eq!(
        app.state
            .tools
            .builtin(ToolId::Extensions)
            .unwrap()
            .panes()
            .current_ratio(),
        [20, 80]
    );
    // The gutter of the plugin tab is its own hit target.
    assert!(app.hits().regions().iter().any(|(_, t)| matches!(
        t,
        HitTarget::PaneGutter { tool, boundary: 0 } if *tool == id
    )));
}

/// The tables tab `id`'s layout edits name, each with whether the edit
/// sets a value (false: it only removes keys).
fn layout_tables(app: &App, id: TabId) -> Vec<(Vec<String>, bool)> {
    app.state
        .tool_layout_edits(id)
        .into_iter()
        .map(|e| {
            let sets = !e.set.is_empty();
            (e.table, sets)
        })
        .collect()
}

/// Writes `edits` over `text` in a temporary `config.toml` and returns the
/// result.
fn written(text: &str, edits: &[crate::config::edit::LayoutEdit]) -> String {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("config.toml");
    std::fs::write(&path, text).expect("write");
    if let Err(e) = crate::config::edit::write_layout_edits(&path, edits) {
        panic!("{e}");
    }
    std::fs::read_to_string(&path).unwrap_or_default()
}

/// TV5: save, restart, restore. The layout a user gave a plugin tab comes
/// back when the tab registers in the next session (a plugin's tab is
/// never there at startup: the plugin is loaded later), in both of the
/// tab's forms.
#[test]
fn a_plugin_tabs_layout_is_saved_and_restored_when_the_tab_registers() {
    // Session one: resize the split (classic, wide), and the stack (lens,
    // narrow), by keyboard and by dragging the gutter.
    let (mut app, id) = shown(120, 30, false, notes_spec(), notes_model(1));
    app.act(Action::PaneGrow).settle();
    let (x, y) =
        app.find(|t| matches!(t, HitTarget::PaneGutter { tool, boundary: 0 } if *tool == id));
    app.drag((x, y), (x.saturating_add(6), y)).settle();
    let split = tab(&app, id).panes().current_ratio();
    assert_ne!(split, [40, 60]);
    app.lens();
    app.resize(80, 30).settle();
    let stacked_before = tab(&app, id).stacked.root_shares();
    assert_eq!(stacked_before, [40, 60]);
    // The stacked form has a gutter of its own now (the lower pane's
    // header rule), and the keys resize the stack, not the hidden split.
    let (x, y) =
        app.find(|t| matches!(t, HitTarget::PaneGutter { tool, boundary: 0 } if *tool == id));
    app.drag((x, y), (x, y.saturating_add(4))).settle();
    app.act(Action::PaneGrow).settle();
    let stacked = tab(&app, id).stacked.root_shares();
    assert_ne!(stacked, stacked_before, "{}", app.screen());
    assert_eq!(tab(&app, id).panes().current_ratio(), split);

    let edits = app.state.tool_layout_edits(id);
    let before =
        "# mine\n[ui]\nshell = \"classic\"  # keep\n\n[layout.extensions]\nratio = [20, 80]\n";
    let text = written(before, &edits);
    assert!(
        text.contains("[layout.plugin-host-notes-hosts.main]"),
        "{text}"
    );
    assert!(
        text.contains("[layout.plugin-host-notes-hosts.stacked]"),
        "{text}"
    );
    assert!(text.contains("tree = \"cols("), "{text}");
    assert!(text.contains("tree = \"rows("), "{text}");
    // Nothing else changed: the file starts with what was there.
    assert!(text.starts_with(before), "{text}");

    // Session two: the config is read at startup, when no plugin is
    // loaded; the tab registers later and takes its layout then.
    let config = config_from(&text);
    assert!(config.settings.layout.problems.is_empty());
    let mut next = App::sized(120, 30);
    assert!(next.state.config_loaded(&Arc::new(config), true));
    assert_eq!(next.state.tools.plugin_tabs(), 0);
    next.notice(views(vec![row(PLUGIN, notes_spec())]));
    let id2 = tab_of(&next, PLUGIN, VIEW);
    assert_eq!(tab(&next, id2).panes().current_ratio(), split);
    assert_eq!(tab(&next, id2).stacked.root_shares(), stacked);
    // Extensions kept its own.
    let ext = next.state.tools.builtin(ToolId::Extensions).unwrap();
    assert_eq!(ext.panes().current_ratio(), [20, 80]);

    // Back at the declared split, the tables are removed: nothing stale.
    next.act(Action::SelectTab(id2));
    next.notice(model(PLUGIN, VIEW, notes_model(1)));
    next.settle();
    if let Some(t) = next.state.tools.view_mut(id2) {
        t.resizable_mut().reset_split(0);
    }
    next.lens();
    next.resize(80, 30).settle();
    if let Some(t) = next.state.tools.view_mut(id2) {
        t.resizable_mut().reset_split(0);
    }
    assert_eq!(tab(&next, id2).panes().current_ratio(), [40, 60]);
    assert_eq!(tab(&next, id2).stacked.root_shares(), [40, 60]);
    let cleared = written(&text, &next.state.tool_layout_edits(id2));
    assert!(!cleared.contains("plugin-host-notes-hosts"), "{cleared}");
    assert!(cleared.starts_with(before), "{cleared}");
}

/// The first pane's share on the Resize panes status line (`NN/MM %`).
fn resize_figure(app: &App) -> u32 {
    let last = app.screen().lines().last().unwrap_or_default().to_owned();
    let at = last.find(" %").unwrap_or_else(|| panic!("{last}"));
    let head = &last[..at];
    let slash = head.rfind('/').unwrap_or_else(|| panic!("{last}"));
    head[..slash]
        .rsplit(' ')
        .next()
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("{last}"))
}

/// QA-2590: in the lens shell's stacked form (80 columns) the Resize
/// panes readout says the stack's real shares, and follows every key
/// that moves the lower pane's rule (it said `0/100 %` throughout).
#[test]
fn the_resize_readout_reads_the_stacked_form_of_a_plugin_tab() {
    let (mut app, id) = shown(80, 30, true, notes_spec(), notes_model(1));
    assert_eq!(tab(&app, id).stacked.root_shares(), [40, 60]);
    app.keys("f8 r");
    // The share of the rows above the rule, as the stack is drawn.
    let drawn = |app: &App| -> u32 {
        let area = app.state.screen_resize_area().unwrap_or_default();
        let y = app
            .state
            .gutters
            .iter()
            .filter(|(b, _)| *b == 0)
            .map(|(_, g)| g.y)
            .min()
            .unwrap_or_else(|| panic!("no gutter\n{}", app.screen()));
        u32::from(y.saturating_sub(area.y)) * 100 / u32::from(area.height.max(1))
    };
    let first = resize_figure(&app);
    assert_eq!(first, drawn(&app), "{}", app.screen());
    assert!((30..=50).contains(&first), "{first}\n{}", app.screen());
    let mut last = first;
    for _ in 0..2 {
        app.keys("down");
        let now = resize_figure(&app);
        assert_eq!(now, drawn(&app), "{}", app.screen());
        assert!(now > last, "{last} → {now}\n{}", app.screen());
        last = now;
    }
    assert_ne!(tab(&app, id).stacked.root_shares(), [40, 60]);
    app.keys("up up up");
    assert!(resize_figure(&app) < last, "{}", app.screen());
}

/// TV5: a table that is stale (another number of panes), from a newer
/// hexe, or simply broken is ignored whole; the declared split stays.
#[test]
fn a_stale_or_newer_plugin_layout_is_ignored() {
    for text in [
        // Three panes, where the view has two.
        "[layout.plugin-host-notes-hosts.main]\nversion = 1\ntree = \"cols(30:pane0, 30:pane1, 40:pane2)\"\n",
        // A pane the view does not have.
        "[layout.plugin-host-notes-hosts.main]\nversion = 1\ntree = \"cols(30:pane0, 70:details)\"\n",
        // From a newer hexe.
        "[layout.plugin-host-notes-hosts.main]\nversion = 99\ntree = \"cols(30:pane0, 70:pane1)\"\n",
        // Not a tree at all.
        "[layout.plugin-host-notes-hosts.main]\nversion = 1\ntree = \"((((\"\n",
        // A ratio of the wrong arity.
        "[layout.plugin-host-notes-hosts]\nratio = [10, 20, 70]\n",
    ] {
        let mut app = App::sized(120, 30);
        assert!(app.state.config_loaded(&Arc::new(config_from(text)), true));
        app.notice(views(vec![row(PLUGIN, notes_spec())]));
        let id = tab_of(&app, PLUGIN, VIEW);
        assert_eq!(tab(&app, id).panes().current_ratio(), [40, 60], "{text}");
        app.act(Action::SelectTab(id));
        app.notice(model(PLUGIN, VIEW, notes_model(1)));
        app.settle();
        assert!(app.screen().contains("api.shop.test"), "{text}");
    }
    // A good one of the same shape is read.
    let text =
        "[layout.plugin-host-notes-hosts.main]\nversion = 1\ntree = \"cols(30:pane0, 70:pane1)\"\n";
    let mut app = App::sized(120, 30);
    assert!(app.state.config_loaded(&Arc::new(config_from(text)), true));
    app.notice(views(vec![row(PLUGIN, notes_spec())]));
    let id = tab_of(&app, PLUGIN, VIEW);
    assert_eq!(tab(&app, id).panes().current_ratio(), [30, 70]);
}

/// TV5: the layout table of a plugin that is not loaded raises no warning
/// and survives a config write byte for byte, whoever writes.
#[test]
fn an_unloaded_plugins_layout_table_is_kept_byte_for_byte_and_is_no_warning() {
    let kept = "[layout.plugin-acme-audit]  # theirs\nratio = [33, 67]   # odd spacing\n\n\
                [layout.plugin-acme-audit.main]\nversion = 1\ntree   =   \"cols(33:pane0, 67:pane1)\"\n\n\
                [layout.plugin-acme-audit.stacked]\ntree = \"rows(50:pane0, 50:pane1)\"\n";
    let config = config_from(kept);
    assert!(
        config.settings.layout.problems.is_empty(),
        "{:?}",
        config.settings.layout.problems
    );
    assert!(config.warnings.is_empty(), "{:?}", config.warnings);

    let (mut app, id) = shown(120, 30, true, notes_spec(), notes_model(1));
    assert!(app.state.config_loaded(&Arc::new(config), true));
    // Another plugin's tab saves its layout...
    app.act(Action::PaneGrow).settle();
    let text = written(kept, &app.state.tool_layout_edits(id));
    assert!(text.starts_with(kept), "{text}");
    assert!(
        text.contains("[layout.plugin-host-notes-hosts.main]"),
        "{text}"
    );
    // ...and so does a built-in tab.
    app.act(Action::SelectTab(ToolId::Extensions.tab()));
    app.act(Action::PaneGrow).settle();
    let text = written(
        &text,
        &app.state.tool_layout_edits(ToolId::Extensions.tab()),
    );
    assert!(text.starts_with(kept), "{text}");
    assert!(text.contains("[layout.extensions"), "{text}");
    // Read again, still no complaint.
    let config = config_from(&text);
    assert!(config.settings.layout.problems.is_empty());
    assert!(config.warnings.is_empty(), "{:?}", config.warnings);
}

// ---- the real engine: the demo view end to end --------------------------------------

#[tokio::test]
async fn loading_the_demo_plugin_adds_its_tab_and_unloading_removes_it() {
    // ST0.b: classic-only, delete with the classic shell (the tab bar; the lens half is below)
    use crate::tools::extensions::actions::ExtensionsCmd;
    let mut rig = RealEngine::start().await;
    let mut app = App::sized(200, 30);
    app.classic();
    app.attach(&rig);
    // Nothing is loaded at start: no plugin tab appears on its own.
    app.pump(&mut rig, std::time::Duration::from_millis(300))
        .await;
    assert_eq!(app.state.tools.plugin_tabs(), 0);
    assert!(!app.screen().contains('◇'), "{}", app.screen());

    app.act(Action::SelectTab(ToolId::Extensions.tab()));
    app.act(Action::Extensions(ExtensionsCmd::Load));
    app.wait_for_screen(&mut rig, "◇ Hosts seen").await;
    let id = tab_of(&app, "hexe.demo", "hosts");
    assert_eq!(
        app.active(),
        ToolId::Extensions,
        "the tab does not steal focus"
    );
    // Extensions lists the view under its plugin.
    app.wait_for_screen(&mut rig, "2 panes · place").await;
    // UX review 4: none of the demo's suggested keys loses, so loading it
    // brings no `taken` row and no tip about one.
    assert!(!app.state.plugin_key_lost);
    assert!(!app.screen().contains("taken"), "{}", app.screen());

    // The tab: its model comes from the engine's view thread.
    app.act(Action::SelectTab(id));
    app.wait_for_screen(&mut rig, "hexe.demo sent no rows")
        .await;
    let screen = app.screen();
    assert!(
        screen.contains("◇ hexe.demo · 0 hosts, 0 requests"),
        "{screen}"
    );
    assert!(
        screen.contains("Every request the proxy records"),
        "{screen}"
    );
    // Under the lens shell too.
    app.lens();
    let screen = app.screen();
    assert!(screen.contains("◇ Hosts seen"), "{screen}");
    assert!(screen.contains("hexe.demo · 0 hosts"), "{screen}");
    app.classic();

    // Unloading the plugin removes the tab; Extensions takes over.
    rig.engine.handle().plugins().unload("hexe.demo".to_owned());
    app.pump(&mut rig, std::time::Duration::from_millis(500))
        .await;
    assert!(app.state.tools.get(id).is_none());
    assert_eq!(app.active(), ToolId::Extensions);
    assert!(!app.screen().contains("◇ Hosts seen"), "{}", app.screen());
    rig.shutdown(std::time::Duration::from_secs(5)).await;
}

// ---- regressions --------------------------------------------------------------------

/// A context-menu contributor whose items all ask for a notice.
struct Notifies(hexe_core::plugin::SurfaceMeta);

impl hexe_core::plugin::ContextMenuContributor for Notifies {
    fn meta(&self) -> &hexe_core::plugin::SurfaceMeta {
        &self.0
    }

    fn items(&self, _cx: &hexe_core::plugin::MenuContext) -> Vec<hexe_core::plugin::MenuItem> {
        Vec::new()
    }

    fn invoke(
        &self,
        _item: &str,
        _cx: &hexe_core::plugin::MenuContext,
    ) -> Vec<hexe_core::plugin::PluginEffect> {
        vec![hexe_core::plugin::PluginEffect::Notice(
            "effect ran".to_owned(),
        )]
    }
}

/// QA-2531: a plugin menu item's effects ran at a request depth of the
/// active tab's slot, so from Target (slot 4) up, and from every plugin
/// tab (slot 16 up), they were all dropped as a chain too deep.
#[test]
fn plugin_menu_effects_run_whatever_the_active_tab() {
    let registry = hexe_core::plugin::PluginRegistry::new();
    let _handle = registry
        .register_context_menu(
            "test.menu",
            Arc::new(Notifies(hexe_core::plugin::SurfaceMeta::current(
                "test.menu.item",
                "Item",
            ))),
        )
        .unwrap();
    let mut app = App::sized(100, 24);
    app.state.plugin_registry = Some(registry);
    // Transmuter is slot 6 and has an editor focused (the menu needs one).
    app.act(Action::SelectTab(ToolId::Transmuter.tab()));
    assert!(ToolId::Transmuter.tab().slot() >= 4);
    let before = app.toasts_shown();
    app.act(Action::PluginMenuItem {
        plugin: "test.menu".to_owned(),
        item: "go".to_owned(),
        label: "Go".to_owned(),
    });
    assert_eq!(app.toast(), "effect ran");
    assert!(app.toasts_shown() > before);
}

/// Every cell of `app`'s frame is free of control, bidi, zero-width and
/// combining characters.
fn no_hidden_cells(app: &App, what: &str) {
    for cell in app.buffer().content() {
        for c in cell.symbol().chars() {
            assert!(
                !hexe_core::http::display::is_hidden_char(c),
                "{c:?} reached a cell in {what}:\n{}",
                app.screen()
            );
        }
    }
}

/// Hostile text in the places the first hostile test does not visit: the
/// fault text of the error pane, the Extensions views block, the lens
/// menu, the navigation menu and the palette.
#[test]
fn hostile_text_in_menus_the_palette_extensions_and_the_error_pane_is_escaped() {
    let nasty = "\u{1b}]0;pwn\u{7}\u{202e}Proxy\u{200b}e\u{301}\u{0}\r\n\t";
    let title = format!("{nasty}Notes{nasty}");
    let mut faulted = row(
        PLUGIN,
        spec(
            VIEW,
            &title,
            &[(nasty, PaneKind::List), (nasty, PaneKind::Text)],
            &[50, 50],
        ),
    );
    faulted.fault = Some(format!("panicked at {nasty} {}", "x\u{1b}[2J".repeat(40)));
    for lens in [false, true] {
        let mut app = App::sized(120, 30);
        if lens {
            app.lens();
        } else {
            // ST0.b: classic-only, delete with the classic shell (the classic half).
            app.classic();
        }
        app.notice(views(vec![faulted.clone()]));
        let id = tab_of(&app, PLUGIN, VIEW);
        app.notice(EngineNotice::PluginsChanged(vec![
            crate::engine::plugins::PluginRow {
                id: PLUGIN.to_owned(),
                name: format!("Host{nasty}notes"),
                version: nasty.to_owned(),
                source: "native",
                api_version: "1.0".to_owned(),
                state: "FAULTED",
                description: title.clone(),
                surfaces: vec!["view"],
                fault: faulted.fault.clone(),
                operations: Vec::new(),
                refused_operations: Vec::new(),
                pkg: None,
            },
        ]));
        app.act(Action::SelectTab(id)).settle();
        assert!(
            app.screen().contains("host-notes failed"),
            "{}",
            app.screen()
        );
        no_hidden_cells(&app, "the error pane");
        app.act(Action::SelectTab(ToolId::Extensions.tab()))
            .settle();
        assert!(app.screen().contains("views"), "{}", app.screen());
        no_hidden_cells(&app, "the Extensions views block");
        app.act(Action::SelectTab(id)).settle();
        if lens {
            app.act(Action::LensMenu).settle();
            no_hidden_cells(&app, "the lens menu");
            app.act(Action::Cancel).settle();
        }
        app.act(Action::Shell(crate::shell::quick_menu::ShellCmd::GoMenu))
            .settle();
        no_hidden_cells(&app, "the navigation menu");
        app.act(Action::Cancel).settle();
        app.act(Action::CommandPalette).settle();
        app.type_text("host-notes").settle();
        assert!(
            app.screen().contains("Plugin · host-notes"),
            "{}",
            app.screen()
        );
        no_hidden_cells(&app, "the palette");
    }
}

// ---- TV4: events, actions, effects, keys, mouse ---------------------------------------

use hexe_core::plugin::view::{ActionDecl, ActionId, RecastRequest, ViewEffect, ViewEvent};

/// The mockups' view with three actions: two that run and one that
/// cannot, which says why.
fn actions_model(rev: u64) -> ViewModel {
    let mut m = notes_model(rev);
    m.actions = vec![
        ActionDecl::new("refresh", "Refresh"),
        ActionDecl::new("add_note", "Add note"),
        ActionDecl::new("export", "Export").disabled("nothing to export"),
    ];
    m
}

/// The mockups' view suggesting `r` for Refresh (free in a list), `g` for
/// Export (the list's Go to top) and `ctrl+e` for Add note (`[global]`'s
/// external editor).
fn keyed_spec() -> ViewSpec {
    notes_spec()
        .key("r", "refresh")
        .key("g", "export")
        .key("ctrl+e", "add_note")
}

fn invoke(id: &str) -> ViewEvent {
    ViewEvent::Invoke {
        action: ActionId(id.to_owned()),
    }
}

fn run(id: TabId, action: &str) -> Action {
    Action::PluginView {
        tab: id,
        action: action.to_owned(),
    }
}

/// The events the tab queued since the last call.
fn sent(app: &mut App, id: TabId) -> Vec<ViewEvent> {
    let tab = app
        .state
        .tools
        .view_mut(id)
        .and_then(|v| v.plugin_tab_mut())
        .expect("a plugin tab");
    std::mem::take(&mut tab.sent)
}

fn button(app: &App, action: &Action) -> (u16, u16) {
    let want = action.clone();
    app.find(move |t| matches!(t, HitTarget::Button(a) if **a == want))
}

fn effects(effects: Vec<ViewEffect>) -> EngineNotice {
    EngineNotice::PluginViewEffects {
        plugin: PLUGIN.to_owned(),
        view: VIEW.to_owned(),
        request: None,
        effects,
    }
}

fn plugin_row() -> crate::engine::plugins::PluginRow {
    crate::engine::plugins::PluginRow {
        id: PLUGIN.to_owned(),
        name: "Host notes".to_owned(),
        version: "1.0".to_owned(),
        source: "native",
        api_version: "1.0".to_owned(),
        state: "ENABLED",
        description: "Notes per host".to_owned(),
        surfaces: vec!["view"],
        fault: None,
        operations: Vec::new(),
        refused_operations: Vec::new(),
        pkg: None,
    }
}

#[test]
fn the_strip_shows_the_actions_as_buttons() {
    for (w, h, lens) in [
        (80, 24, false),
        (120, 30, false),
        (80, 24, true),
        (160, 40, true),
    ] {
        let (app, id) = shown(w, h, lens, notes_spec(), actions_model(1));
        let first = app.screen().lines().nth(1).unwrap_or_default().to_owned();
        assert!(first.contains("[ Refresh ]"), "{w}x{h} {lens}: {first}");
        assert!(first.contains("[ Add note ]"), "{first}");
        assert!(first.contains("[ Export ]"), "{first}");
        assert!(first.contains("[ ⋯ ]"), "{first}");
        // The owner and the status are still there.
        assert!(first.contains("host-notes"), "{first}");
        // Each is a hit target running the one plugin action; `[ ⋯ ]`
        // opens the menu.
        for a in ["refresh", "add_note", "export"] {
            button(&app, &run(id, a));
        }
        button(&app, &Action::PluginViewActions);
        assert_screen!(
            app,
            if lens {
                "plugin_actions_lens"
            } else {
                "plugin_actions_classic"
            }
        );
    }
}

#[test]
fn buttons_give_way_from_the_right_and_the_more_button_stays() {
    let mut m = actions_model(1);
    m.actions = (0..12)
        .map(|n| ActionDecl::new(format!("a{n}"), format!("Action {n}")))
        .collect();
    for lens in [false, true] {
        let (app, id) = shown(80, 24, lens, notes_spec(), m.clone());
        let row = app.screen().lines().nth(1).unwrap_or_default().to_owned();
        assert!(row.contains("[ Action 0 ]"), "{row}");
        assert!(!row.contains("[ Action 11 ]"), "{row}");
        assert!(row.contains("[ ⋯ ]"), "{row}");
        // Whole buttons only.
        assert_eq!(
            row.matches("[ ").count(),
            row.matches(" ]").count(),
            "{row}"
        );
        // What has no button is in the menu and the palette.
        assert_eq!(tab(&app, id).actions().len(), 12);
        let rows = app.state.plugin_palette_rows();
        assert!(rows.iter().any(|(a, _)| *a == run(id, "a11")), "{rows:?}");
    }
    // 60x16: the marker and `[ ⋯ ]` at least.
    for lens in [false, true] {
        let (app, _) = shown(60, 16, lens, notes_spec(), m.clone());
        let row = app.screen().lines().nth(1).unwrap_or_default().to_owned();
        assert!(row.contains('◇') && row.contains("[ ⋯ ]"), "{row}");
    }
    // A view with no action has no button at all.
    let (app, _) = shown(80, 24, true, notes_spec(), notes_model(1));
    assert!(!app.screen().contains("[ ⋯ ]"), "{}", app.screen());
}

#[test]
fn a_click_on_a_button_runs_the_action_and_a_disabled_one_says_why() {
    for lens in [false, true] {
        let (mut app, id) = shown(100, 24, lens, notes_spec(), actions_model(1));
        assert_eq!(sent(&mut app, id), [ViewEvent::Opened]);
        let (x, y) = button(&app, &run(id, "refresh"));
        app.click(x, y);
        assert_eq!(sent(&mut app, id), [invoke("refresh")]);
        // Disabled: nothing is sent; the toast names the action and why.
        let (x, y) = button(&app, &run(id, "export"));
        app.click(x, y);
        assert_eq!(sent(&mut app, id), []);
        // It starts with the marker and the plugin (QA-2551): the label
        // and the reason are the plugin's words. Without the word
        // `unavailable` (TV5) all three are whole at 44 cells.
        assert_eq!(app.toast(), "◇ host-notes: Export · nothing to export");
        // The same from the palette's row and from a key the user bound
        // to an id the view does not have.
        app.act(run(id, "export"));
        assert_eq!(sent(&mut app, id), []);
        app.act(run(id, "ghost"));
        assert_eq!(sent(&mut app, id), []);
        assert_eq!(app.toast(), "◇ host-notes: ghost · no such action");
    }
}

#[test]
fn the_actions_menu_lists_every_action_and_runs_the_chosen_one() {
    for lens in [false, true] {
        let (mut app, id) = shown(80, 24, lens, keyed_spec(), actions_model(1));
        sent(&mut app, id);
        // From the `[ ⋯ ]` button.
        let (x, y) = button(&app, &Action::PluginViewActions);
        app.click(x, y).settle();
        assert!(matches!(
            app.state.overlay,
            Some(crate::app::Overlay::Menu(_))
        ));
        let screen = app.screen();
        // Whose actions these are, in hexe's words.
        assert!(screen.contains("◇ host-notes"), "{screen}");
        for label in ["Refresh", "Add note", "Export"] {
            assert!(screen.contains(label), "{label}: {screen}");
        }
        // The disabled row carries its reason where a key would be.
        assert!(screen.contains("nothing to export"), "{screen}");
        assert_screen!(
            app,
            if lens {
                "plugin_actions_menu_lens"
            } else {
                "plugin_actions_menu_classic"
            }
        );
        // Enter runs the highlighted row (the first action).
        app.keys("enter").settle();
        assert!(app.state.overlay.is_none());
        assert_eq!(sent(&mut app, id), [invoke("refresh")]);
        // From the action (the palette, a key the user bound): arrows and
        // Enter reach the second.
        app.act(Action::PluginViewActions).settle();
        app.keys("down enter").settle();
        assert_eq!(sent(&mut app, id), [invoke("add_note")]);
        // The disabled row runs nothing and says why.
        app.act(Action::PluginViewActions).settle();
        // (The menu's row, not the strip's button of the same name.)
        let (x, y) = app.find_text("  Export  ");
        app.click(x, y).settle();
        assert_eq!(sent(&mut app, id), []);
        // The toast names the plugin (QA-2551 b): never the menu's own
        // `<label>: <reason>`.
        assert_eq!(app.toast(), "◇ host-notes: Export · nothing to export");
        // TV5: the menu stays open, as a built-in menu does when a
        // disabled row is chosen (interaction.md §8 #6).
        assert!(
            matches!(app.state.overlay, Some(crate::app::Overlay::Menu(_))),
            "the menu stays open"
        );
        app.keys("esc").settle();
        assert!(app.state.overlay.is_none());
        // By keys too: the disabled row can be reached and says why.
        let said = app.toasts_shown();
        app.act(Action::PluginViewActions).settle();
        app.keys("down down enter").settle();
        assert_eq!(sent(&mut app, id), []);
        assert!(app.toasts_shown() > said);
        assert_eq!(app.toast(), "◇ host-notes: Export · nothing to export");
        assert!(matches!(
            app.state.overlay,
            Some(crate::app::Overlay::Menu(_))
        ));
        // Another row can be run from the menu that stayed.
        app.keys("up enter").settle();
        assert!(app.state.overlay.is_none());
        assert_eq!(sent(&mut app, id), [invoke("add_note")]);
        // The same rule as a built-in menu's disabled row (Extensions:
        // `Enable plugin` on an enabled plugin): the reason is toasted
        // and the menu stays.
        app.notice(crate::engine::EngineNotice::PluginsChanged(vec![
            crate::engine::plugins::PluginRow {
                id: "hexe.demo".to_owned(),
                name: "Demo".to_owned(),
                version: "1.0".to_owned(),
                source: "native",
                api_version: "1.0".to_owned(),
                state: "ENABLED",
                description: String::new(),
                surfaces: Vec::new(),
                fault: None,
                operations: Vec::new(),
                refused_operations: Vec::new(),
                pkg: None,
            },
        ]));
        app.act(Action::SelectTab(ToolId::Extensions.tab()))
            .settle();
        app.act(Action::ContextMenu).settle();
        let (x, y) = app.find_text("Enable plugin");
        app.click(x, y).settle();
        assert_eq!(app.toast(), "Enable plugin: already enabled");
        assert!(matches!(
            app.state.overlay,
            Some(crate::app::Overlay::Menu(_))
        ));
        app.keys("esc").settle();
    }
    // No action, no menu: a toast says so.
    let (mut app, _) = shown(80, 24, false, notes_spec(), notes_model(1));
    app.act(Action::PluginViewActions);
    assert!(app.state.overlay.is_none());
    assert_eq!(app.toast(), "◇ host-notes: no actions · it offers none");
    // On a tab that is no plugin's, the action has nothing to list.
    app.act(Action::SelectTab(ToolId::Proxy.tab()));
    app.act(Action::PluginViewActions);
    assert_eq!(app.toast(), "No plugin tab here");
}

#[test]
fn the_row_menu_leads_with_the_plugins_actions_by_mouse_and_keys() {
    for lens in [false, true] {
        let (mut app, id) = shown(80, 24, lens, notes_spec(), actions_model(1));
        sent(&mut app, id);
        // A right press on a row selects it first, and says so to the
        // plugin, so the menu and the plugin agree on the row.
        let (x, y) = app.find(|t| matches!(t, HitTarget::Row { tool, row: 3, .. } if *tool == id));
        app.right_click(x, y).settle();
        assert_eq!(tab(&app, id).selected(0), 3);
        assert_eq!(sent(&mut app, id), [ViewEvent::Select { pane: 0, row: 3 }]);
        let screen = app.screen();
        assert!(screen.contains("◇ host-notes"), "{screen}");
        assert!(screen.contains("Add note"), "{screen}");
        assert!(screen.contains("Copy row text"), "{screen}");
        assert_screen!(
            app,
            if lens {
                "plugin_row_menu_lens"
            } else {
                "plugin_row_menu_classic"
            }
        );
        let (x, y) = app.find_text("  Add note  ");
        app.click(x, y).settle();
        assert_eq!(sent(&mut app, id), [invoke("add_note")]);
        // From the keyboard: the same menu; its copy row copies the row
        // as shown.
        app.act(Action::ContextMenu).settle();
        assert!(app.screen().contains("Copy row text"), "{}", app.screen());
        let (x, y) = app.find_text("Copy row text");
        app.click(x, y).settle();
        assert!(app.toast().contains("row text"), "{}", app.toast());
        assert_eq!(sent(&mut app, id), []);
        // The detail pane has no rows: the actions and the pane's text.
        app.act(Action::FocusNext);
        app.act(Action::ContextMenu).settle();
        let screen = app.screen();
        assert!(screen.contains("Copy pane text"), "{screen}");
        assert!(screen.contains("Refresh"), "{screen}");
        app.keys("esc");
    }
}

#[test]
fn keys_and_the_mouse_become_events() {
    let (mut app, id) = shown(80, 24, true, keyed_spec(), actions_model(1));
    // Shown: the plugin was told.
    assert_eq!(sent(&mut app, id), [ViewEvent::Opened]);
    // The selection moving is a Select, once per move.
    app.keys("down down");
    assert_eq!(
        sent(&mut app, id),
        [
            ViewEvent::Select { pane: 0, row: 1 },
            ViewEvent::Select { pane: 0, row: 2 }
        ]
    );
    // Against the end it does not move: nothing to say.
    app.act(Action::ScrollTop);
    assert_eq!(sent(&mut app, id), [ViewEvent::Select { pane: 0, row: 0 }]);
    app.keys("up");
    assert_eq!(sent(&mut app, id), []);
    // Enter activates the selected row.
    app.keys("down enter");
    assert_eq!(
        sent(&mut app, id),
        [
            ViewEvent::Select { pane: 0, row: 1 },
            ViewEvent::Activate { pane: 0, row: 1 }
        ]
    );
    // A click selects; a click on the selected row says nothing new.
    let (x, y) = app.find(|t| matches!(t, HitTarget::Row { tool, row: 3, .. } if *tool == id));
    app.click(x, y);
    assert_eq!(sent(&mut app, id), [ViewEvent::Select { pane: 0, row: 3 }]);
    app.tick(1000).click(x, y);
    assert_eq!(sent(&mut app, id), []);
    // A double click selects and activates.
    let (x, y) = app.find(|t| matches!(t, HitTarget::Row { tool, row: 4, .. } if *tool == id));
    app.tick(1000).dbl(x, y);
    let events = sent(&mut app, id);
    assert_eq!(events.first(), Some(&ViewEvent::Select { pane: 0, row: 4 }));
    assert_eq!(
        events.last(),
        Some(&ViewEvent::Activate { pane: 0, row: 4 })
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, ViewEvent::Activate { .. }))
            .count(),
        1
    );
    // The wheel scrolls the pane under the pointer: no selection, no
    // event.
    app.wheel(x, y, 2);
    assert_eq!(sent(&mut app, id), []);
    assert_eq!(tab(&app, id).selected(0), 4);
    // The detail pane has no rows: Enter there is not the plugin's.
    app.act(Action::FocusNext);
    app.keys("enter");
    assert_eq!(sent(&mut app, id), []);
    app.act(Action::FocusNext);
    // The plugin's suggested key runs its action.
    app.keys("r");
    assert_eq!(sent(&mut app, id), [invoke("refresh")]);
    // Leaving the tab and coming back.
    app.act(Action::SelectTab(ToolId::Proxy.tab()));
    assert_eq!(sent(&mut app, id), [ViewEvent::Closed]);
    // Its key is not live anywhere else.
    app.keys("r");
    assert_eq!(sent(&mut app, id), []);
    app.act(Action::SelectTab(id));
    assert_eq!(sent(&mut app, id), [ViewEvent::Opened]);
    // An action that names another tab is not this one's to run, whatever
    // tab it names; one for this tab from another tab does nothing.
    app.act(run(TabId(999), "refresh"));
    assert_eq!(sent(&mut app, id), []);
    app.act(Action::SelectTab(ToolId::Proxy.tab()));
    sent(&mut app, id);
    app.act(run(id, "refresh"));
    assert_eq!(sent(&mut app, id), [], "not the tab on screen");
}

#[test]
fn nothing_is_sent_to_a_faulted_plugin() {
    let (mut app, id) = shown(80, 24, true, keyed_spec(), actions_model(1));
    app.notice(update(PLUGIN, VIEW, ViewUpdate::Failed("boom".to_owned())));
    app.settle();
    sent(&mut app, id);
    app.keys("down enter r");
    app.act(run(id, "refresh"));
    app.act(Action::SelectTab(ToolId::Proxy.tab()));
    app.act(Action::SelectTab(id));
    assert_eq!(sent(&mut app, id), []);
    // No buttons of the view, no row menu; the error pane has its own.
    let screen = app.screen();
    assert!(!screen.contains("[ Refresh ]"), "{screen}");
    assert!(
        screen.contains("[ Reload plugin ] [ Open Extensions ]"),
        "{screen}"
    );
    assert!(tab(&app, id).actions().is_empty());
    // `[ Open Extensions ]` goes there; `[ Reload plugin ]` asks the
    // engine (none here: it says so and nothing breaks).
    let (x, y) = button(&app, &Action::PluginViewReload);
    app.click(x, y);
    assert_eq!(app.toast(), "Plugins unavailable · hexe is still starting");
    let (x, y) = button(
        &app,
        &Action::Shell(crate::shell::quick_menu::ShellCmd::Extensions),
    );
    app.click(x, y);
    assert_eq!(app.active(), ToolId::Extensions);
    // With no plugin tab on screen there is nothing to reload.
    app.act(Action::PluginViewReload);
    assert_eq!(app.toast(), "No plugin tab here");
}

#[test]
fn waiting_disables_the_actions_and_says_who_is_not_answering() {
    for lens in [false, true] {
        let (mut app, id) = shown(100, 24, lens, keyed_spec(), actions_model(1));
        sent(&mut app, id);
        app.notice(update(PLUGIN, VIEW, ViewUpdate::Waiting));
        app.settle();
        let screen = app.screen();
        assert!(screen.contains("waiting for host-notes…"), "{screen}");
        // The buttons stay where they are, drawn as unavailable.
        assert!(screen.contains("[ Refresh ]"), "{screen}");
        for a in tab(&app, id).actions() {
            assert_eq!(a.blocked.as_deref(), Some("host-notes is not answering"));
        }
        assert_screen!(
            app,
            if lens {
                "plugin_waiting_actions_lens"
            } else {
                "plugin_waiting_actions_classic"
            }
        );
        let disabled = app.state.theme.text_disabled;
        let (x, y) = button(&app, &run(id, "refresh"));
        // Two cells in: the label, past the bracket.
        let cell = app.buffer().cell((x + 2, y)).map(|c| c.fg);
        assert_eq!(cell, Some(disabled), "the label is drawn as unavailable");
        // By button, by key, by Enter: refused with the reason, nothing
        // queued behind the call that does not return.
        app.click(x, y);
        assert_eq!(app.toast(), "◇ host-notes: not answering");
        let said = app.toasts_shown();
        app.keys("r");
        app.keys("enter");
        assert_eq!(app.toast(), "◇ host-notes: not answering");
        assert!(app.toasts_shown() > said);
        assert_eq!(sent(&mut app, id), []);
        // The menu's rows carry the reason too.
        app.act(Action::PluginViewActions).settle();
        assert!(
            app.screen().contains("host-notes is not answering"),
            "{}",
            app.screen()
        );
        app.keys("esc");
        // Moving the selection still goes out (the newest replaces the
        // one waiting in the engine).
        app.keys("down");
        assert_eq!(sent(&mut app, id), [ViewEvent::Select { pane: 0, row: 1 }]);
        // Half a minute on, the strip names the way out (and keeps it
        // readable: the buttons give way to it).
        app.tick(31_000).settle();
        let first = app.screen();
        assert!(
            first.contains("waiting for host-notes… · open Extensions to disable it"),
            "{first}"
        );
        // An answer ends all of it.
        app.notice(model(PLUGIN, VIEW, actions_model(2)));
        app.settle();
        let screen = app.screen();
        assert!(!screen.contains("waiting"), "{screen}");
        assert!(tab(&app, id)
            .actions()
            .iter()
            .take(2)
            .all(|a| a.blocked.is_none()));
        app.keys("r");
        assert_eq!(sent(&mut app, id), [invoke("refresh")]);
    }
    // Not before half a minute has passed since it stopped answering.
    let (mut app, _) = shown(100, 24, false, notes_spec(), actions_model(1));
    app.notice(update(PLUGIN, VIEW, ViewUpdate::Waiting));
    app.settle();
    assert!(!app.screen().contains("to disable it"), "{}", app.screen());
    app.tick(29_000).settle();
    assert!(!app.screen().contains("to disable it"), "{}", app.screen());
    // Said again by the engine meanwhile: the clock does not start over.
    app.notice(update(PLUGIN, VIEW, ViewUpdate::Waiting));
    app.tick(1_500).settle();
    assert!(app.screen().contains("to disable it"), "{}", app.screen());
    // The key that opens Extensions is named when one is bound.
    let mut app = app_with_keymap(120, 24, false, SHOW_BOUND);
    app.notice(views(vec![row(PLUGIN, notes_spec())]));
    let id = tab_of(&app, PLUGIN, VIEW);
    app.act(Action::SelectTab(id));
    app.notice(model(PLUGIN, VIEW, actions_model(1)));
    app.notice(update(PLUGIN, VIEW, ViewUpdate::Waiting));
    app.tick(31_000).settle();
    assert!(
        app.screen()
            .contains("waiting for host-notes… · F7 opens Extensions to disable it"),
        "{}",
        app.screen()
    );
}

/// The surfaces of the interaction at 80x24 and one wide size, under
/// both shells: the actions menu, the row's context menu, the waiting
/// state with its disabled buttons, the Extensions keys block.
#[test]
fn snapshots_of_the_menus_the_waiting_state_and_the_keys_block() {
    for (w, h, lens) in [
        (80, 24, false),
        (80, 24, true),
        (120, 30, false),
        (120, 30, true),
    ] {
        let name = |what: &str| format!("{what}_{}", if lens { "lens" } else { "classic" });
        // The actions menu, opened by its action.
        let (mut app, id) = shown(w, h, lens, keyed_spec(), actions_model(1));
        app.act(Action::PluginViewActions).settle();
        assert!(
            app.screen().contains("nothing to export"),
            "{}",
            app.screen()
        );
        assert_screen!(app, name("plugin_actions_menu_open"));
        app.keys("esc").settle();
        // The row's context menu, by a right press on the third row.
        let (x, y) = app.find(|t| matches!(t, HitTarget::Row { tool, row: 2, .. } if *tool == id));
        app.right_click(x, y).settle();
        assert!(app.screen().contains("Copy row text"), "{}", app.screen());
        assert_screen!(app, name("plugin_row_menu_open"));
        app.keys("esc").settle();
        // The plugin stops answering: the buttons stay, as unavailable.
        app.notice(update(PLUGIN, VIEW, ViewUpdate::Waiting));
        app.settle();
        let screen = app.screen();
        assert!(screen.contains("waiting for host-notes…"), "{screen}");
        assert!(screen.contains("[ ⋯ ]"), "{screen}");
        assert_screen!(app, name("plugin_waiting_buttons"));
        // The Extensions detail: the view's keys, the lost ones.
        app.notice(model(PLUGIN, VIEW, actions_model(2)));
        app.notice(EngineNotice::PluginsChanged(vec![plugin_row()]));
        app.act(Action::SelectTab(ToolId::Extensions.tab()))
            .settle();
        let screen = app.screen();
        assert!(screen.contains("r → Refresh"), "{screen}");
        assert!(screen.contains("✗ g → Export"), "{screen}");
        assert_screen!(app, name("extensions_keys_block"));
    }
}

// ---- effects --------------------------------------------------------------------------

#[test]
fn a_notice_from_a_plugin_is_attributed_escaped_and_cut() {
    let (mut app, _) = shown(100, 24, true, notes_spec(), actions_model(1));
    app.notice(effects(vec![ViewEffect::Notify(
        "noted shop.test".to_owned(),
    )]));
    assert_eq!(app.toast(), "◇ host-notes: noted shop.test");
    // It cannot read as one of hexe's own, whatever it says, and what it
    // hides is shown as escapes.
    app.notice(effects(vec![ViewEffect::Notify(
        "Saved the project\u{202e}\u{1b}[2J\nSent to Recast #1".to_owned(),
    )]));
    let toast = app.toast();
    assert!(toast.starts_with("◇ host-notes: Saved"), "{toast}");
    assert!(toast.contains("\\u{202e}"), "{toast}");
    assert!(toast.contains("\\x1b"), "{toast}");
    assert!(!toast.contains('\u{202e}') && !toast.contains('\u{1b}') && !toast.contains('\n'));
    assert!(crate::ui::width(&toast) <= TOAST_CELLS, "{toast}");
    // A long plugin id is cut, the marker never.
    let long = "acme.a-very-long-plugin-name.for-notes";
    let mut app = App::sized(100, 24);
    app.notice(views(vec![row(long, notes_spec())]));
    let id = tab_of(&app, long, VIEW);
    app.act(Action::SelectTab(id));
    app.notice(EngineNotice::PluginViewEffects {
        plugin: long.to_owned(),
        view: VIEW.to_owned(),
        request: None,
        effects: vec![ViewEffect::Notify("x".repeat(200))],
    });
    let toast = app.toast();
    assert!(toast.starts_with("◇ acme.a-very-lon…: xxx"), "{toast}");
    assert!(crate::ui::width(&toast) <= TOAST_CELLS, "{toast}");
}

#[test]
fn effects_run_only_for_the_tab_on_screen() {
    let (mut app, id) = shown(100, 24, true, notes_spec(), actions_model(1));
    let shown_before = app.toasts_shown();
    // Another tab is on screen: the plugin cannot make hexe act.
    app.act(Action::SelectTab(ToolId::Proxy.tab()));
    app.notice(effects(vec![
        ViewEffect::Notify("look here".to_owned()),
        ViewEffect::OpenExchange(hexe_core::history::HistoryId(7)),
        ViewEffect::SendToRecast(RecastRequest {
            request: b"GET / HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec(),
            host: "shop.test".to_owned(),
            port: 443,
            tls: true,
        }),
    ]));
    assert_eq!(app.toasts_shown(), shown_before);
    assert_eq!(app.active(), ToolId::Proxy);
    // A view nobody registered, and one that was removed.
    app.act(Action::SelectTab(id));
    app.notice(EngineNotice::PluginViewEffects {
        plugin: "someone.else".to_owned(),
        view: VIEW.to_owned(),
        request: None,
        effects: vec![ViewEffect::Notify("hello".to_owned())],
    });
    app.notice(EngineNotice::PluginViewEffects {
        plugin: PLUGIN.to_owned(),
        view: "Not An Id".to_owned(),
        request: None,
        effects: vec![ViewEffect::Notify("hello".to_owned())],
    });
    assert_eq!(app.toasts_shown(), shown_before);
    app.notice(views(Vec::new()));
    // TV5: the tab that was on screen went: hexe says so, once (its own
    // words, not an effect of the plugin's).
    assert_eq!(app.toasts_shown(), shown_before + 1);
    assert_eq!(app.toast(), "◇ host-notes: stopped · its tab closed");
    app.notice(effects(vec![ViewEffect::Notify("late".to_owned())]));
    assert_eq!(app.toasts_shown(), shown_before + 1);
    assert_eq!(app.active(), ToolId::Extensions);
}

#[test]
fn send_to_recast_opens_a_preloaded_tab_and_sends_nothing() {
    let (mut app, id) = shown(100, 24, true, notes_spec(), actions_model(1));
    let raw = b"POST /cart HTTP/1.1\r\nHost: shop.test\r\n\r\nqty=1".to_vec();
    let request = |host: &str, port: u16, tls: bool| {
        ViewEffect::SendToRecast(RecastRequest {
            request: raw.clone(),
            host: host.to_owned(),
            port,
            tls,
        })
    };
    let before = app.actions().len();
    // Two in one answer: one tab.
    app.notice(effects(vec![
        request("shop.test", 8443, true),
        request("other.test", 80, false),
    ]));
    let toast = app.toast();
    assert!(toast.starts_with("Sent to Recast #"), "{toast}");
    // The user is where they were; nothing was cast.
    assert_eq!(app.active_tab(), id);
    assert!(
        !app.actions()[before..].contains(&Action::CastRequest),
        "send-to-tool never sends"
    );
    // The tab holds the bytes and the target the plugin named.
    app.act(Action::SelectTab(ToolId::Recast.tab())).settle();
    let screen = app.screen();
    assert!(screen.contains("POST /cart HTTP/1.1"), "{screen}");
    assert!(screen.contains("shop.test:8443"), "{screen}");
    assert!(!screen.contains("other.test"), "{screen}");
    // An invalid request never becomes a tab (core drops it; the app
    // checks again).
    app.act(Action::SelectTab(id));
    let shown_before = app.toasts_shown();
    app.notice(effects(vec![
        request("a b/c", 80, false),
        request("h", 0, false),
    ]));
    assert_eq!(app.toasts_shown(), shown_before);
}

#[test]
fn a_plugins_finding_title_is_no_template() {
    // QA-2550: the title was spliced into a toast that was then filled
    // with live keys and values, so `{app.quit}` read as hexe's own key
    // and `{ca_path}` as the CA's path. It is the plugin's text, as is.
    let (mut app, _) = shown(100, 24, true, notes_spec(), actions_model(1));
    for title in ["{app.quit}", "{ca_path}", "{nav.up} · x"] {
        app.notice(effects(vec![ViewEffect::EmitFinding(
            hexe_core::plugin::PluginFinding {
                title: title.to_owned(),
                severity: hexe_core::findings::Severity::Info,
                detail: "d".to_owned(),
                side: hexe_core::plugin::FindingSide::Request,
                span: None,
            },
        )]));
        assert_eq!(
            app.toast(),
            format!("◇ host-notes: finding draft · {title}"),
            "{title}"
        );
    }
}

#[test]
fn open_exchange_and_emit_finding_take_hexes_own_paths() {
    let (mut app, id) = shown(100, 24, true, notes_spec(), actions_model(1));
    // A finding is a draft in the Extensions activity log, said in a
    // toast that names the plugin.
    app.notice(effects(vec![ViewEffect::EmitFinding(
        hexe_core::plugin::PluginFinding {
            title: "Host seen: shop.test".to_owned(),
            severity: hexe_core::findings::Severity::Info,
            detail: "d".to_owned(),
            side: hexe_core::plugin::FindingSide::Request,
            span: None,
        },
    )]));
    let toast = app.toast();
    assert!(
        toast.starts_with("◇ host-notes: finding draft · Host seen"),
        "{toast}"
    );
    assert_eq!(app.active_tab(), id);
    app.notice(EngineNotice::PluginsChanged(vec![plugin_row()]));
    app.act(Action::SelectTab(ToolId::Extensions.tab()))
        .settle();
    let screen = app.screen();
    assert!(screen.contains("Activity"), "{screen}");
    assert!(screen.contains("1 finding"), "{screen}");
    // An exchange opens where exchanges are read (the every-tool list).
    app.act(Action::SelectTab(id));
    app.notice(effects(vec![
        ViewEffect::OpenExchange(hexe_core::history::HistoryId(7)),
        ViewEffect::OpenExchange(hexe_core::history::HistoryId(8)),
    ]));
    assert_eq!(app.active(), ToolId::Logger);
}

#[test]
fn a_refused_event_is_said_to_the_user_who_is_looking() {
    let (mut app, _) = shown(100, 24, true, notes_spec(), actions_model(1));
    let dropped = || EngineNotice::PluginViewDropped {
        plugin: PLUGIN.to_owned(),
        view: VIEW.to_owned(),
        request: 4,
    };
    app.notice(dropped());
    assert_eq!(app.toast(), "◇ host-notes: busy · not run, try again");
    let n = app.toasts_shown();
    app.act(Action::SelectTab(ToolId::Proxy.tab()));
    app.notice(dropped());
    assert_eq!(app.toasts_shown(), n);
}

// ---- the keymap ------------------------------------------------------------------------

#[test]
fn a_plugin_tab_has_its_own_keymap_context_behind_the_panes() {
    use crate::keymap::Context;
    let (mut app, id) = shown(80, 24, true, keyed_spec(), actions_model(1));
    let ctx = tab(&app, id).keymap_context().expect("a context");
    assert_eq!(ctx.name(), "plugin-host-notes-hosts");
    assert_eq!(app.chain(), [Context::List, ctx]);
    // Every context there is now: the built-ins, then the live plugin
    // views'.
    let all: Vec<Context> = app.state.keymap.contexts().collect();
    assert_eq!(all[..Context::ALL.len()], Context::ALL);
    assert!(all.contains(&ctx));
    // The suggested key that is free is live; the two that are not are
    // not, and the keys do what they did.
    sent(&mut app, id);
    app.keys("r");
    assert_eq!(sent(&mut app, id), [invoke("refresh")]);
    app.keys("down down g");
    assert_eq!(tab(&app, id).selected(0), 0, "`g` is still Go to top");
    assert!(!sent(&mut app, id).contains(&invoke("export")));
    let n = app.actions().len();
    app.keys("ctrl+e");
    assert_eq!(sent(&mut app, id), []);
    assert!(
        app.actions()[n..].contains(&Action::OpenExternalEditor),
        "`ctrl+e` is still [global]'s: {:?}",
        &app.actions()[n..]
    );
    // The lost ones are on the books, each with what has the key.
    let keys = app.state.keymap.plugin_keys(ctx).expect("its keys");
    let lost: Vec<(&str, &str)> = keys
        .lost
        .iter()
        .map(|l| (l.key.as_str(), l.action.as_str()))
        .collect();
    assert_eq!(lost, [("g", "export"), ("ctrl+e", "add_note")]);
    assert!(app.state.plugin_key_lost);
    // The tab gone, its context yields nothing and its key is dead.
    app.notice(views(Vec::new()));
    assert!(!app.state.keymap.contexts().any(|c| c == ctx));
    assert_eq!(app.state.keymap.plugin_keys(ctx), None);
}

/// The user's `[plugin-<plugin>-<view>]` table: an override wins over the
/// suggestion, a `[global]` key may be taken by the user (never by the
/// plugin), an id the view does not have is listed, not an error.
const USER_TABLE: &str = "[plugin-host-notes-hosts]\n\
    \"refresh\" = \"f7\"\n\
    \"add_note\" = \"ctrl+e\"\n\
    \"ghost\" = \"f10\"\n\
    \"plugin_view.actions\" = \"a\"\n";

#[test]
fn the_users_table_overrides_the_suggestions() {
    // A plugin table is no error and no warning before its plugin loads.
    let config = crate::config::from_sources(
        std::path::Path::new("/nonexistent/hexe-tv4-test"),
        &crate::config::Sources {
            config: Some(String::new()),
            keymap: Some(USER_TABLE.to_owned()),
            theme: None,
        },
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert!(config.warnings.is_empty(), "{:?}", config.warnings);
    let mut app = app_with_keymap(100, 24, false, USER_TABLE);
    app.notice(views(vec![row(PLUGIN, keyed_spec())]));
    let id = tab_of(&app, PLUGIN, VIEW);
    app.act(Action::SelectTab(id));
    app.notice(model(PLUGIN, VIEW, actions_model(1)));
    app.settle();
    sent(&mut app, id);
    // The user's key runs it; the suggested one is no longer bound.
    app.keys("f7");
    assert_eq!(sent(&mut app, id), [invoke("refresh")]);
    app.keys("r");
    assert_eq!(sent(&mut app, id), []);
    // The user may give a `[global]` key to a plugin action in this tab.
    app.keys("ctrl+e");
    assert_eq!(sent(&mut app, id), [invoke("add_note")]);
    // A dotted id is one of hexe's actions.
    app.keys("a").settle();
    assert!(matches!(
        app.state.overlay,
        Some(crate::app::Overlay::Menu(_))
    ));
    // The menu shows the live keys beside the rows.
    let screen = app.screen();
    assert!(screen.contains("F7"), "{screen}");
    app.keys("esc");
    // The binding for an action the view does not have still resolves to
    // this tab, which says it has none.
    app.keys("f10");
    assert_eq!(app.toast(), "◇ host-notes: ghost · no such action");
    let ctx = tab(&app, id).keymap_context().expect("a context");
    assert_eq!(
        app.state.keymap.plugin_keys(ctx).map(|k| k.unresolved()),
        Some(vec!["ghost"])
    );
    // The buttons' hint and the palette name the user's key.
    let rows = app.state.plugin_palette_rows();
    assert!(
        rows.iter()
            .any(|(a, l)| *a == run(id, "refresh") && l.ends_with(": Refresh")),
        "{rows:?}"
    );
    assert_eq!(
        app.state
            .labeler()
            .primary_full(&run(id, "refresh"), &app.state.tool_chain())
            .as_deref(),
        Some("F7")
    );
}

#[test]
fn a_reloaded_keymap_keeps_the_plugin_tabs_keys() {
    let mut app = App::sized(100, 24);
    app.notice(views(vec![row(PLUGIN, keyed_spec())]));
    let id = tab_of(&app, PLUGIN, VIEW);
    app.act(Action::SelectTab(id));
    app.notice(model(PLUGIN, VIEW, actions_model(1)));
    sent(&mut app, id);
    // The user saves a keymap with a table for this view.
    let config = crate::config::from_sources(
        std::path::Path::new("/nonexistent/hexe-tv4-test"),
        &crate::config::Sources {
            config: Some(String::new()),
            keymap: Some(USER_TABLE.to_owned()),
            theme: None,
        },
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert!(config.warnings.is_empty(), "{:?}", config.warnings);
    app.state.apply_config(&config);
    app.keys("f7");
    assert_eq!(sent(&mut app, id), [invoke("refresh")]);
    app.keys("r");
    assert_eq!(sent(&mut app, id), []);
    // And back to the defaults: the suggestion is live again.
    let config = crate::config::from_sources(
        std::path::Path::new("/nonexistent/hexe-tv4-test"),
        &crate::config::Sources {
            config: Some(String::new()),
            keymap: Some(String::new()),
            theme: None,
        },
    )
    .unwrap_or_else(|e| panic!("{e}"));
    app.state.apply_config(&config);
    app.keys("r");
    assert_eq!(sent(&mut app, id), [invoke("refresh")]);
}

#[test]
fn extensions_lists_the_keys_the_lost_ones_and_the_unresolved() {
    let mut app = app_with_keymap(
        100,
        24,
        false,
        "[plugin-host-notes-hosts]\n\"ghost\" = \"f10\"\n\"no.such_action\" = \"f12\"\n",
    );
    app.notice(views(vec![row(PLUGIN, keyed_spec())]));
    app.notice(model(PLUGIN, VIEW, actions_model(1)));
    app.notice(EngineNotice::PluginsChanged(vec![plugin_row()]));
    app.act(Action::SelectTab(ToolId::Extensions.tab()))
        .settle();
    let screen = app.screen();
    assert!(screen.contains("keys"), "{screen}");
    // The live one, by the action's label, with who chose it.
    assert!(screen.contains("r → Refresh"), "{screen}");
    assert!(screen.contains("suggested"), "{screen}");
    // The lost ones, never silent: what has the key.
    assert!(screen.contains("✗ g → Export"), "{screen}");
    assert!(screen.contains("taken · used by Move"), "{screen}");
    assert!(screen.contains("✗ Ctrl+E → Add note"), "{screen}");
    // The user's bindings that name nothing.
    assert!(screen.contains("? F10 → ghost"), "{screen}");
    assert!(screen.contains("unresolved"), "{screen}");
    assert!(screen.contains("no.such_action"), "{screen}");
    assert_screen!(app, "extensions_keys");

    // A key the user rebinds reads `yours`.
    let mut app = app_with_keymap(100, 24, false, USER_TABLE);
    app.notice(views(vec![row(PLUGIN, keyed_spec())]));
    app.notice(model(PLUGIN, VIEW, actions_model(1)));
    app.notice(EngineNotice::PluginsChanged(vec![plugin_row()]));
    app.act(Action::SelectTab(ToolId::Extensions.tab()))
        .settle();
    let screen = app.screen();
    assert!(screen.contains("F7 → Refresh"), "{screen}");
    assert!(screen.contains("yours"), "{screen}");
}

#[test]
fn the_help_overlay_lists_the_plugin_tabs_keys() {
    let (mut app, _) = shown(100, 40, false, keyed_spec(), actions_model(1));
    app.act(Action::Help).settle();
    let screen = app.screen();
    assert!(screen.contains("◇ host-notes · Host notes"), "{screen}");
    // Its actions with their live keys; a suggestion says it is one.
    let refresh = screen
        .lines()
        .find(|l| l.contains("Refresh"))
        .unwrap_or_else(|| panic!("{screen}"));
    assert!(refresh.trim_end().ends_with("r ┃"), "{refresh}");
    assert!(screen.contains("suggested"), "{screen}");
    // An action without a key says where it is.
    assert!(screen.contains("Add note"), "{screen}");
    assert!(screen.contains("no key"), "{screen}");
    assert_screen!(app, "plugin_help_classic");
    // The keys that were asked for and are not bound: the key is in
    // the row's words, never in the key column, where it would read as
    // bound (UX review 6).
    let lost = screen
        .lines()
        .find(|l| l.contains("Export · g taken by Move to top"))
        .unwrap_or_else(|| panic!("{screen}"));
    assert!(!lost.contains("··"), "nothing in the key column: {lost}");
    assert!(!lost.contains(" g ┃"), "{lost}");
    assert!(!screen.contains("not bound"), "{screen}");
    assert!(
        screen.contains("Add note · Ctrl+E taken by Open in external editor"),
        "{screen}"
    );
    // Whose keys these are, once, under the heading.
    let lines: Vec<&str> = screen.lines().collect();
    let heading = lines
        .iter()
        .position(|l| l.contains("◇ host-notes · Host notes"))
        .unwrap_or_else(|| panic!("{screen}"));
    assert!(
        lines[heading + 1].contains("Keys here are the plugin's suggestions · yours win"),
        "{screen}"
    );
    assert!(screen.contains("List the view's actions"), "{screen}");
    // Another tab's help has no such section.
    app.keys("esc");
    app.act(Action::SelectTab(ToolId::Proxy.tab()));
    app.act(Action::Help).settle();
    assert!(!app.screen().contains("◇ host-notes"), "{}", app.screen());
}

/// QA-2541: plain `Space` opens the Space menu on a plugin tab under the
/// lens shell, like on every list.
#[test]
fn space_opens_the_space_menu_on_a_plugin_tab() {
    use crate::shell::quick_menu::QuickKind;
    let (mut app, _) = shown(120, 30, true, notes_spec(), actions_model(1));
    app.keys("space").settle();
    assert!(
        matches!(&app.state.overlay, Some(crate::app::Overlay::Quick(q)) if q.kind == QuickKind::Space),
        "{}",
        app.screen()
    );
    app.keys("esc");
    // A plugin that suggests `space` does not get it.
    let (mut app, id) = shown(
        120,
        30,
        true,
        notes_spec().key("space", "refresh"),
        actions_model(1),
    );
    sent(&mut app, id);
    app.keys("space").settle();
    assert_eq!(sent(&mut app, id), []);
    assert!(matches!(
        &app.state.overlay,
        Some(crate::app::Overlay::Quick(_))
    ));
}

#[test]
fn the_palette_lists_the_actions_of_the_tab_on_screen_only() {
    let (mut app, id) = shown(100, 24, true, keyed_spec(), actions_model(1));
    let rows = app.state.plugin_palette_rows();
    let label = |a: &Action| rows.iter().find(|(x, _)| x == a).map(|(_, l)| l.clone());
    assert_eq!(
        label(&run(id, "refresh")).as_deref(),
        Some("◇ Plugin · host-notes: Refresh")
    );
    assert_eq!(
        label(&run(id, "export")).as_deref(),
        Some("◇ Plugin · host-notes: Export (unavailable · nothing to export)")
    );
    // Found by the plugin's id or the action's label, and run from there.
    sent(&mut app, id);
    app.act(Action::CommandPalette);
    app.type_text("host-notes add note");
    app.settle();
    assert!(app.screen().contains("Add note"), "{}", app.screen());
    app.keys("enter").settle();
    assert_eq!(sent(&mut app, id), [invoke("add_note")]);
    // The two app actions are ordinary palette actions, unbound.
    for a in [Action::PluginViewActions, Action::PluginViewReload] {
        assert!(Action::all().contains(&a));
        assert!(a.is_bindable());
        for chain in crate::keymap::KNOWN_CHAINS {
            assert!(
                app.state.keymap.bindings_for(&a, chain).is_empty(),
                "{a:?} has a default key"
            );
        }
    }
    assert!(!run(id, "refresh").is_bindable());
    // Elsewhere: only the way to the tab.
    app.act(Action::SelectTab(ToolId::Proxy.tab()));
    let rows = app.state.plugin_palette_rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, Action::SelectTab(id));
}

// ---- untrusted text --------------------------------------------------------------------

/// QA-2540: a row cannot imitate the row's own structure.
#[test]
fn a_row_cannot_fake_chrome_or_a_second_column() {
    let rows = vec![
        StyledLine::plain("pipe│bar.test").then("  3", StyleRole::Muted),
        StyledLine::plain("◇ dia◇mond.test"),
        StyledLine::plain("▸ picked.test"),
        StyledLine::plain("x.test    99999"),
        StyledLine::plain("  indented").then("  7", StyleRole::Muted),
        StyledLine::plain("nb.test\u{a0}\u{a0}\u{a0}11111"),
        StyledLine::plain("cjk.test\u{3000}\u{3000}22222"),
        StyledLine::plain("mix.test \u{2003}\u{202f}\u{205f} 33333"),
    ];
    let table = PaneModel::table(
        vec![Column::new("Host"), Column::new("Note")],
        vec![
            vec![
                StyledLine::plain("a.test  │  b.test"),
                StyledLine::plain("ok"),
            ],
            vec![
                StyledLine::plain("t.test\u{3000}\u{a0}4\u{a0}\u{a0}x"),
                StyledLine::plain("ok"),
            ],
        ],
    );
    for lens in [false, true] {
        let m = ViewModel::new(1, vec![PaneModel::list(rows.clone()), table.clone()]);
        let spec = spec(
            VIEW,
            "Host notes",
            &[("Hosts", PaneKind::List), ("Table", PaneKind::Table)],
            &[50, 50],
        );
        let (app, _) = shown(120, 24, lens, spec, m);
        let screen = app.screen();
        // The glyphs hexe draws as structure read as escapes.
        assert!(screen.contains("pipe\\u{2502}bar.test  3"), "{screen}");
        assert!(
            screen.contains("\\u{25c7} dia\\u{25c7}mond.test"),
            "{screen}"
        );
        assert!(screen.contains("\\u{25b8} picked.test"), "{screen}");
        // A run of spaces inside a span is one space; the plugin's own
        // spacing between spans (and at a span's start) stays.
        assert!(screen.contains("x.test 99999"), "{screen}");
        assert!(!screen.contains("x.test  "), "{screen}");
        assert!(screen.contains("  indented  7"), "{screen}");
        assert!(screen.contains("a.test \\u{2502} b.test"), "{screen}");
        // QA-2552: the same for every blank there is, not only U+0020:
        // no-break and ideographic spaces (two cells each) and the thin
        // ones are one space, inside a span.
        assert!(screen.contains("nb.test 11111"), "{screen}");
        assert!(screen.contains("cjk.test 22222"), "{screen}");
        assert!(screen.contains("mix.test 33333"), "{screen}");
        assert!(screen.contains("t.test 4 x"), "{screen}");
        for blank in ['\u{a0}', '\u{3000}', '\u{2003}', '\u{202f}', '\u{205f}'] {
            assert!(!screen.contains(blank), "{blank:?} in {screen}");
        }
        // The only markers on a row are hexe's own.
        assert!(!screen.contains("▸ picked.test"), "{screen}");
        assert!(!screen.contains("◇ dia"), "{screen}");
        assert_eq!(screen.matches("▸ pipe").count(), 1, "{screen}");
    }
}

#[test]
fn hostile_action_labels_reasons_and_keys_are_cleaned() {
    let mut m = notes_model(1);
    m.actions = vec![
        ActionDecl::new("one", "Save ] [ Quit hexe"),
        ActionDecl::new("two", "\u{202e}evil\u{200b}\u{1b}[31m │ ◇ Proxy"),
        ActionDecl::new("three", "   ").disabled("no\u{202e}pe ] [ OK"),
        ActionDecl::new("four", "x".repeat(64)),
    ];
    let spec = notes_spec()
        .key("ctrl+\u{200b}q", "one")
        .key("not a key ] [", "two");
    for lens in [false, true] {
        let (mut app, id) = shown(160, 30, lens, spec.clone(), m.clone());
        no_hidden_cells(&app, "strip");
        let actions = tab(&app, id).actions();
        // No bracket of the plugin's: one button each.
        assert_eq!(actions[0].label, "Save Quit hexe");
        assert_eq!(actions[1].label, "·evil·· 31m Proxy");
        // An empty label reads as the id.
        assert_eq!(actions[2].label, "three");
        assert_eq!(actions[2].blocked.as_deref(), Some("no·pe OK"));
        let row = app.screen().lines().nth(1).unwrap_or_default().to_owned();
        assert!(row.contains("[ Save Quit hexe ]"), "{row}");
        // A long label is cut inside its button.
        assert!(row.contains("…"), "{row}");
        // The menu, the palette rows and the toast.
        app.act(Action::PluginViewActions).settle();
        no_hidden_cells(&app, "menu");
        app.keys("esc");
        for (_, label) in app.state.plugin_palette_rows() {
            assert!(
                !label.contains('\u{202e}') && !label.contains('\u{1b}'),
                "{label}"
            );
        }
        app.act(run(id, "three"));
        assert_eq!(app.toast(), "◇ host-notes: three · no·pe OK");
        // The suggested keys that are no keys are listed, escaped, and
        // bind nothing.
        let ctx = tab(&app, id).keymap_context().expect("a context");
        let keys = app.state.keymap.plugin_keys(ctx).expect("keys");
        assert!(keys.bound.is_empty(), "{:?}", keys.bound);
        assert_eq!(keys.lost.len(), 2);
        app.notice(EngineNotice::PluginsChanged(vec![plugin_row()]));
        app.act(Action::SelectTab(ToolId::Extensions.tab()))
            .settle();
        no_hidden_cells(&app, "extensions");
        assert!(app.screen().contains("not a key"), "{}", app.screen());
        app.act(Action::SelectTab(id));
        app.act(Action::Help).settle();
        no_hidden_cells(&app, "help");
    }
}

#[test]
fn copy_copies_what_the_pane_shows() {
    let mut m = notes_model(1);
    m.panes[0] = PaneModel::list(vec![
        StyledLine::plain("api.shop.test").then("  3", StyleRole::Muted),
        StyledLine::plain("evil\u{202e}.test"),
    ]);
    let (mut app, _) = shown(100, 24, true, notes_spec(), m);
    let copied = |app: &mut App| {
        let n = app.toasts_shown();
        app.act(Action::Copy);
        assert_eq!(app.toasts_shown(), n + 1, "{}", app.toast());
        app.toast()
    };
    assert!(copied(&mut app).contains("row text"), "{}", app.toast());
    assert_eq!(
        tab(&app, app.active_tab()).shown_text().map(|t| t.0),
        Some("api.shop.test  3".to_owned())
    );
    // Escapes are copied as text, never as the hidden character.
    app.keys("down");
    assert_eq!(
        tab(&app, app.active_tab()).shown_text().map(|t| t.0),
        Some("evil\\u{202e}.test".to_owned())
    );
    // A key/value pane: the whole pane, a pair a line.
    app.act(Action::FocusNext);
    let (text, what) = tab(&app, app.active_tab()).shown_text().expect("text");
    assert_eq!(what, "pane text");
    assert!(
        text.starts_with("host  api.shop.test\nscope  in scope\n"),
        "{text}"
    );
    assert!(copied(&mut app).contains("pane text"));
}

// ---- the tutorial data: the first-visit tour and the live tips --------------------------

#[test]
fn the_first_plugin_tab_brings_its_tour_and_the_tips_their_moments() {
    use crate::tutorial::model::{tips, tours, Moment, TourWhen};
    let tour = tours()
        .iter()
        .find(|t| t.when == TourWhen::PluginTab)
        .expect("the plugin tab's tour");
    assert_eq!(tour.id, "plugin-tab");
    // Its anchors are what the render records: the strip and the button
    // that lists the actions.
    let (app, _) = shown(100, 24, true, notes_spec(), actions_model(1));
    let scene = crate::tutorial::anchor::Scene {
        screen: ratatui::layout::Rect::new(0, 0, 100, 24),
        ..Default::default()
    };
    for lens in [false, true] {
        let (app, _) = shown(100, 24, lens, notes_spec(), actions_model(1));
        for a in &tour.steps[0].anchors {
            assert!(
                crate::tutorial::anchor::resolve(a, app.hits(), &scene).is_some(),
                "{a:?} resolves (lens: {lens})"
            );
        }
    }
    // No hard-coded key: every key is a placeholder the live keymap fills.
    let words = &tour.steps[0].words;
    assert!(words.contains("{plugin_view.actions}") && words.contains("{extensions.show}"));
    assert!(!app.state.live_fill(words).contains('{'));
    for moment in [Moment::PluginError, Moment::PluginKeyLost] {
        let tip = tips().iter().find(|t| t.moment == moment).expect("a tip");
        assert!(tip.text.contains("{extensions.show}"), "{}", tip.text);
    }
}

/// QA-2561: the tour card's tail points at `[ ⋯ ]` (the button its words
/// name), and under plain glyphs its words name the marker the tab shows
/// (`~`), not `◇`.
#[test]
fn the_tour_card_points_at_the_more_button_and_names_the_marker_on_screen() {
    use crate::ui::live::{LIVE_NOTE, TOUR_ANCHOR};
    for (w, h) in [(80, 24), (120, 40), (160, 45)] {
        for plain in [false, true] {
            let mut app = app_with_keymap(w, h, true, "");
            if plain {
                app.plain_glyphs();
            }
            app.notice(views(vec![row(PLUGIN, notes_spec())]));
            let id = tab_of(&app, PLUGIN, VIEW);
            app.act(Action::SelectTab(id)).settle();
            // The demo plugin's three buttons (QA-2561 was seen with them).
            let mut m = notes_model(1);
            m.actions = vec![
                ActionDecl::new("note", "Note this host"),
                ActionDecl::new("to_recast", "Send to Recast"),
                ActionDecl::new("flag", "Record as a finding"),
            ];
            app.notice(model(PLUGIN, VIEW, m));
            app.settle();
            let screen = app.screen();
            assert!(screen.contains("Tour · Plugin tab"), "{w}x{h}: {screen}");
            // The lit anchor is the `[ ⋯ ]` button, not the first button
            // of the strip and not the whole strip.
            let more = app
                .hits()
                .regions()
                .iter()
                .find_map(|(r, t)| {
                    matches!(t, HitTarget::Button(a) if **a == Action::PluginViewActions)
                        .then_some(*r)
                })
                .expect("the more button");
            let lit = app
                .hits()
                .notes_for(LIVE_NOTE)
                .find_map(|(slot, n)| match n {
                    crate::hit::LayoutNote::Area(r) if slot == TOUR_ANCHOR => Some(r),
                    _ => None,
                })
                .expect("a lit anchor");
            assert_eq!(lit, more, "{w}x{h} plain={plain}: {screen}");
            // The tail is in the card's edge, in a column of the button.
            let tail = if plain { '^' } else { '▲' };
            let at = screen
                .lines()
                .nth(usize::from(more.y) + 1)
                .and_then(|line| line.chars().position(|c| c == tail))
                .unwrap_or_else(|| {
                    panic!("{w}x{h} plain={plain}: no tail under the strip\n{screen}")
                });
            let at = u16::try_from(at).unwrap();
            assert!(
                at >= more.x && at < more.right(),
                "{w}x{h} plain={plain}: tail at {at}, button {more:?}\n{screen}"
            );
            // The words name the marker the tab draws.
            let said = if plain { "the ~ and" } else { "the ◇ and" };
            assert!(screen.contains(said), "{w}x{h} plain={plain}: {screen}");
            if plain {
                assert!(!screen.contains('◇'), "{screen}");
            }
        }
    }
}

/// The first-visit tour and the two live tips at their moments (lens
/// shell, the tutorial mode an app starts with): the tour the first time
/// a plugin tab shows its view; a tip at the first error pane of a plugin
/// tab on screen, and at the first suggested key that lost. Each is
/// offered once it can show, the tour before the tips.
#[test]
fn the_tour_and_the_live_tips_come_at_their_moments() {
    use crate::tutorial::model::{tips, Moment};
    let tip = |app: &App| {
        app.state
            .tutorial
            .tip
            .and_then(|i| tips().get(i))
            .map(|t| t.moment)
    };
    // An app as it starts (its tutorial mode from the config), under the
    // lens shell, showing the plugin tab of `spec`.
    let live = |spec: ViewSpec| {
        let mut app = app_with_keymap(100, 30, true, "");
        app.notice(views(vec![row(PLUGIN, spec)]));
        let id = tab_of(&app, PLUGIN, VIEW);
        app.act(Action::SelectTab(id)).settle();
        // Loading: nothing to point at yet.
        assert_eq!(app.state.tutorial.tour, None);
        app.notice(model(PLUGIN, VIEW, actions_model(1)));
        app.settle();
        // The view is there: its one card, with every key from the live
        // keymap and all of its words on it.
        let screen = app.screen();
        assert!(app.state.tutorial.tour.is_some(), "{screen}");
        assert!(screen.contains("Tour · Plugin tab"), "{screen}");
        assert!(screen.contains("state and keys."), "{screen}");
        assert!(!screen.contains('{'), "{screen}");
        // Any key carries on (and counts as seen).
        app.keys("esc").settle();
        assert_eq!(app.state.tutorial.tour, None);
        assert!(app.state.tutorial.progress.toured("plugin-tab"));
        app
    };
    // The error pane.
    let mut app = live(notes_spec());
    assert_eq!(tip(&app), None);
    app.notice(update(PLUGIN, VIEW, ViewUpdate::Failed("boom".to_owned())));
    app.settle();
    assert_eq!(tip(&app), Some(Moment::PluginError), "{}", app.screen());
    let screen = app.screen();
    assert!(screen.contains("reloads it · why:"), "{screen}");
    // Not offered a second time in the session.
    app.act(Action::Tutorial(crate::tutorial::TutorialCmd::TipOk));
    app.notice(update(PLUGIN, VIEW, ViewUpdate::Failed("boom".to_owned())));
    assert_eq!(tip(&app), None);
    // A faulted tab that is not on screen brings none.
    let mut app = live(notes_spec());
    app.act(Action::SelectTab(ToolId::Proxy.tab()));
    app.notice(update(PLUGIN, VIEW, ViewUpdate::Failed("boom".to_owned())));
    assert_eq!(tip(&app), None);

    // A suggested key that lost (`g` is the list's own).
    let mut app = live(keyed_spec());
    assert!(app.state.plugin_key_lost);
    app.notice(model(PLUGIN, VIEW, actions_model(2)));
    app.settle();
    assert_eq!(tip(&app), Some(Moment::PluginKeyLost), "{}", app.screen());
    assert!(
        app.screen()
            .contains("A key suggested by a plugin is taken"),
        "{}",
        app.screen()
    );
    assert!(!app.state.plugin_key_lost, "said once");
    // A view whose every suggestion is free brings none.
    let mut app = live(notes_spec().key("r", "refresh"));
    app.notice(model(PLUGIN, VIEW, actions_model(2)));
    assert_eq!(tip(&app), None);
}

// ---- the real engine: keys and the mouse drive the demo view ---------------------------

/// Rows in the engine's history (what a send would add to).
async fn history_rows(rig: &RealEngine) -> u64 {
    match rig.engine.handle().history() {
        Some(h) => h
            .count(hexe_core::history::HistoryQuery::default())
            .await
            .unwrap_or(0),
        None => 0,
    }
}

async fn wait_until(app: &mut App, rig: &mut RealEngine, what: &str, ready: impl Fn(&App) -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        app.pump(rig, std::time::Duration::from_millis(30)).await;
        if ready(app) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "never: {what}\n{}",
            app.screen()
        );
    }
}

#[tokio::test]
async fn keys_and_the_mouse_drive_the_demo_view_end_to_end() {
    use crate::tools::extensions::actions::ExtensionsCmd;
    use hexe_core::http::HttpMessage;
    use hexe_core::plugin::{PluginContext, Source};
    for lens in [false, true] {
        let mut rig = RealEngine::start().await;
        let mut app = App::sized(200, 30);
        if lens {
            app.lens();
        } else {
            // ST0.b: classic-only, delete with the classic shell (the classic half).
            app.classic();
        }
        app.attach(&rig);
        app.act(Action::SelectTab(ToolId::Extensions.tab()));
        app.act(Action::Extensions(ExtensionsCmd::Load));
        let key = TabKey::plugin("hexe.demo", "hosts").unwrap();
        wait_until(&mut app, &mut rig, "the demo tab", |a| {
            a.state.tools.by_key(&key).is_some()
        })
        .await;
        let id = tab_of(&app, "hexe.demo", "hosts");
        // Traffic for the demo's HTTP hook, as the proxy would hand it.
        let registry = app.state.plugin_registry.clone().expect("a registry");
        let get = |host: &str| {
            HttpMessage::request(format!("GET /cart HTTP/1.1\r\nHost: {host}\r\n\r\n").into_bytes())
        };
        let cx = PluginContext::new(Source::Proxy);
        registry.on_request(&get("shop.test"), &cx);
        registry.on_request(&get("api.shop.test:8080"), &cx);
        registry.on_request(&get("api.shop.test:8080"), &cx);
        app.act(Action::SelectTab(id));
        app.wait_for_screen(&mut rig, "api.shop.test:8080  2").await;
        // The first host is selected: the detail pane is about it, and the
        // strip has the view's three actions.
        app.wait_for_screen(&mut rig, "[ Note this host ]").await;
        let screen = app.screen();
        assert!(screen.contains("[ Send to Recast ]"), "{screen}");
        assert!(screen.contains("[ Record as a finding ]"), "{screen}");
        assert!(screen.contains("host      shop.test"), "{screen}");

        // Keyboard: Down selects the second host; the plugin answers with
        // a new model and the detail pane follows.
        app.keys("down");
        app.wait_for_screen(&mut rig, "host      api.shop.test:8080")
            .await;
        app.wait_for_screen(&mut rig, "requests  2").await;
        // Its suggested key `n`: Note this host. The row is marked and the
        // notice is the plugin's, attributed.
        app.keys("n");
        app.wait_for_screen(&mut rig, "api.shop.test:8080  2  noted")
            .await;
        wait_until(&mut app, &mut rig, "the notice", |a| {
            a.toast() == "◇ hexe.demo: noted api.shop.test:8080"
        })
        .await;
        app.wait_for_screen(&mut rig, "[ Clear the note ]").await;
        // Enter activates the row: the note flips back.
        app.keys("enter");
        // (A toast is cut at 44 cells: the plugin's id is never what goes.)
        wait_until(&mut app, &mut rig, "the note cleared", |a| {
            a.toast()
                .starts_with("◇ hexe.demo: note cleared on api.shop.test")
        })
        .await;

        // Mouse: a click on the first row selects it.
        let (x, y) = app.find(|t| matches!(t, HitTarget::Row { tool, row: 0, .. } if *tool == id));
        app.click(x, y);
        app.wait_for_screen(&mut rig, "host      shop.test").await;
        // A double click activates it.
        app.tick(1000).dbl(x, y);
        app.wait_for_screen(&mut rig, "shop.test  1  noted").await;
        // The button: Send to Recast. A tab is opened with
        // the request; nothing is sent to anyone.
        let history_before = history_rows(&rig).await;
        let (x, y) = button(&app, &run(id, hexe_core::plugin::demo::DEMO_ACTION_RECAST));
        app.click(x, y);
        wait_until(&mut app, &mut rig, "the Recast toast", |a| {
            a.toast().starts_with("Sent to Recast #")
        })
        .await;
        assert_eq!(app.active_tab(), id, "the user stays on the plugin tab");
        // The `[ ⋯ ]` menu, then its third row by keyboard: a finding
        // draft, said with the plugin's name.
        let (x, y) = button(&app, &Action::PluginViewActions);
        app.click(x, y).settle();
        assert!(
            app.screen().contains("Record as a finding"),
            "{}",
            app.screen()
        );
        app.keys("down down enter");
        wait_until(&mut app, &mut rig, "the finding toast", |a| {
            a.toast()
                .starts_with("◇ hexe.demo: finding draft · Host seen")
        })
        .await;
        // `g` was suggested for it and is the list's Go to top: listed in
        // Extensions as taken, and still Go to top here.
        app.keys("down g");
        assert_eq!(tab(&app, id).selected(0), 0);
        app.pump(&mut rig, std::time::Duration::from_millis(300))
            .await;
        assert_eq!(
            history_rows(&rig).await,
            history_before,
            "send-to-tool never sends"
        );
        // Recast holds the request the plugin handed over.
        app.act(Action::SelectTab(ToolId::Recast.tab())).settle();
        let screen = app.screen();
        assert!(screen.contains("GET /cart HTTP/1.1"), "{screen}");
        assert!(screen.contains("shop.test"), "{screen}");
        // Extensions: the keys, the lost one, the finding in the log.
        app.act(Action::SelectTab(ToolId::Extensions.tab()))
            .settle();
        let screen = app.screen();
        assert!(screen.contains("n → "), "{screen}");
        assert!(screen.contains("suggested"), "{screen}");
        // The shipped demo suggests no key that loses (UX review 4).
        assert!(!screen.contains('✗'), "{screen}");
        assert!(!screen.contains("taken"), "{screen}");
        assert!(!app.state.plugin_key_lost);
        assert!(screen.contains("1 finding"), "{screen}");
        rig.shutdown(std::time::Duration::from_secs(5)).await;
    }
}

/// A view with nothing in it: the demo's actions are there, disabled, and
/// each says why by button and by key.
#[tokio::test]
async fn the_demo_views_actions_are_disabled_with_a_reason_when_nothing_is_selected() {
    use crate::tools::extensions::actions::ExtensionsCmd;
    let mut rig = RealEngine::start().await;
    let mut app = App::sized(200, 30);
    app.attach(&rig);
    app.act(Action::SelectTab(ToolId::Extensions.tab()));
    app.act(Action::Extensions(ExtensionsCmd::Load));
    // The tab registers (the lens has no tab bar to show its label).
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
    while app.state.tools.plugin_tabs() == 0 {
        assert!(tokio::time::Instant::now() < deadline, "no plugin tab");
        app.pump(&mut rig, std::time::Duration::from_millis(50))
            .await;
    }
    let id = tab_of(&app, "hexe.demo", "hosts");
    app.act(Action::SelectTab(id));
    app.wait_for_screen(&mut rig, "[ Note this host ]").await;
    for a in tab(&app, id).actions() {
        assert_eq!(a.blocked.as_deref(), Some("select a host"), "{a:?}");
    }
    let (x, y) = button(&app, &run(id, hexe_core::plugin::demo::DEMO_ACTION_NOTE));
    app.click(x, y);
    // TV5: the id whole, the label, the reason; no `unavailable`.
    assert_eq!(app.toast(), "◇ hexe.demo: Note this host · select a host");
    app.keys("s");
    assert_eq!(app.toast(), "◇ hexe.demo: Send to Recast · select a host");
    rig.shutdown(std::time::Duration::from_secs(5)).await;
}

/// QA (TV4 review): a plugin's suggestions for the keys a user needs to
/// get out, find help or reach the menus never take them, in the chain a
/// plugin pane really has (overlay-free, both shells).
#[test]
fn a_plugin_cannot_suggest_its_way_onto_the_keys_that_get_you_out() {
    let keys = [
        "esc",
        "enter",
        "tab",
        "shift+tab",
        "?",
        "ctrl+q",
        "ctrl+c",
        "ctrl+g",
        "f8",
        "alt+;",
        "ctrl+shift+p",
        "space",
        "up",
        "down",
        "pageup",
        "pagedown",
        "home",
        "end",
        "f1",
    ];
    let mut s = notes_spec();
    for (i, k) in keys.iter().enumerate() {
        s = s.key(*k, format!("grab_{i}"));
    }
    for lens in [false, true] {
        let mut m = notes_model(1);
        m.actions = (0..keys.len())
            .map(|i| ActionDecl::new(format!("grab_{i}"), format!("Grab {i}")))
            .collect();
        let (app, id) = shown(100, 24, lens, s.clone(), m);
        let chain = app.chain();
        let mut taken = Vec::new();
        for k in keys {
            let c: crate::keymap::KeyChord = k.parse().unwrap();
            if matches!(
                app.state.keymap.lookup(&chain, &c),
                Some(Action::PluginView { tab, .. }) if *tab == id
            ) {
                taken.push(k);
            }
        }
        assert!(
            taken.is_empty(),
            "lens={lens}: a plugin took {taken:?} in {chain:?}"
        );
    }
}

/// QA (TV4 review): dragging the gutter between a plugin tab's panes
/// resizes them through the `HitMap` and tells the plugin nothing.
#[test]
fn dragging_the_gutter_resizes_the_panes_and_says_nothing() {
    let (mut app, id) = shown(100, 24, true, notes_spec(), actions_model(1));
    sent(&mut app, id);
    let before = app.state.tools.view(id).unwrap().panes().current_ratio();
    let (x, y) =
        app.find(|t| matches!(t, HitTarget::PaneGutter { tool, boundary: 0 } if *tool == id));
    app.drag((x, y), (x.saturating_add(10), y)).settle();
    let after = app.state.tools.view(id).unwrap().panes().current_ratio();
    assert_ne!(before, after, "the drag did not resize");
    assert!(after[0] > before[0], "{before:?} -> {after:?}");
    assert_eq!(sent(&mut app, id), [], "a drag is no event of the plugin's");
    assert_eq!(tab(&app, id).selected(0), 0);
}

// ---- TV5 review fix round ---------------------------------------------------

/// The hinted view of the mockups: `Host notes`, placed under Findings.
fn hinted_spec() -> ViewSpec {
    let mut spec = notes_spec();
    spec.lens_hint = Some(LensName::new("findings").unwrap());
    spec
}

/// UX review TV5 #3: a view its `lens_hint` placed under a lens names
/// that lens on its own context line (`in Findings`), and the crumb is a
/// hit target that opens the lens. An unhinted view has no crumb.
#[test]
fn a_hinted_tab_names_its_lens_and_a_click_on_the_crumb_goes_there() {
    for (w, h) in [(80, 24), (160, 40)] {
        let (mut app, id) = shown(w, h, true, hinted_spec(), notes_model(1));
        let top: String = app.screen().lines().nth(1).unwrap_or_default().to_owned();
        assert!(
            top.contains("◇ Host notes  in Findings"),
            "{w}x{h}: {top:?}"
        );
        // The count stays at the right edge.
        assert!(top.trim_end().ends_with(" 5"), "{top:?}");
        assert_screen!(app, "plugin_hinted_crumb_lens");
        // By mouse: the crumb is a button running `Go to Findings`.
        let (x, y) = app.find_text("in Findings");
        assert_eq!(y, 1, "the context line, under the stats bar");
        let target = app.hits().hit(x + 4, y).cloned();
        assert_eq!(
            target,
            Some(HitTarget::Button(Box::new(
                crate::shell::lens::Lens::Findings.go_action()
            ))),
            "{w}x{h}"
        );
        app.click(x + 4, y).settle();
        assert_eq!(app.active(), ToolId::Findings, "{}", app.screen());
        // And back: the lens's switcher lists the view.
        app.act(Action::SelectTab(id)).settle();
        assert_eq!(app.active_tab(), id);
    }
    // No hint, no crumb; the classic strip has none either.
    let (app, _) = shown(80, 24, true, notes_spec(), notes_model(1));
    assert!(!app.screen().contains("in Findings"), "{}", app.screen());
    let (app, _) = shown(80, 24, false, hinted_spec(), notes_model(1));
    let strip: String = app.screen().lines().nth(1).unwrap_or_default().to_owned();
    assert!(!strip.contains("in Findings"), "{strip:?}");
}

/// UX review TV5 #3, by keyboard: from the hinted tab the navigation menu
/// lists the lens, and choosing its row goes there.
#[test]
fn the_navigation_menu_lists_the_lens_from_a_hinted_tab() {
    use crate::shell::quick_menu::{QuickKind, ShellCmd};
    let (mut app, id) = shown(80, 24, true, hinted_spec(), notes_model(1));
    assert_eq!(app.active_tab(), id);
    let go = crate::shell::lens::Lens::Findings.go_action();
    let opens = crate::shell::lens::Lens::Findings.opens();
    let menu = app.state.quick_rows(QuickKind::Go);
    let row = menu
        .rows
        .iter()
        .find(|r| r.action == go || r.action == opens)
        .unwrap_or_else(|| panic!("no Findings row: {:?}", menu.rows));
    let action = row.action.clone();
    // On screen, opened by the menu's own action; Enter on the row goes.
    app.act(Action::Shell(ShellCmd::GoMenu)).settle();
    assert!(app.screen().contains("Findings"), "{}", app.screen());
    app.keys("esc").settle();
    app.act(action).settle();
    assert_eq!(app.active(), ToolId::Findings, "{}", app.screen());
}

/// The first row of plugin tab `id` drawn `w` cells wide (the app itself
/// draws nothing below 60 columns, and a pane beside the rail is never
/// narrower; this asks the tab's own row for less room than that).
fn top_row_at(app: &App, id: TabId, w: u16) -> String {
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;
    let cx = app.state.render_cx(true);
    let mut term = Terminal::new(TestBackend::new(w, 8)).unwrap();
    term.draw(|f| {
        let mut hits = crate::hit::HitMap::new();
        tab(app, id).render(id, f.area(), f, &mut hits, &cx);
    })
    .unwrap();
    crate::testkit::style::plain_text(term.backend().buffer())
        .lines()
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_owned()
}

/// The crumb gives way before the title and never costs the count: first
/// the status and the plugin id go, then the action buttons down to
/// `[ ⋯ ]`, then the crumb (whole), then nothing more of the chip's side.
#[test]
fn the_lens_crumb_gives_way_before_the_title_and_never_the_count() {
    let (app, id) = shown(100, 24, true, hinted_spec(), actions_model(1));
    let mut seen_without = false;
    let mut seen_with = false;
    for w in (22..=100).rev() {
        let top = top_row_at(&app, id, w);
        // The title and the count stay.
        assert!(top.contains("◇ Host notes"), "{w}: {top:?}");
        assert!(top.ends_with('5'), "{w}: {top:?}");
        if top.contains("in Findings") {
            seen_with = true;
            assert!(!seen_without, "{w}: the crumb came back: {top:?}");
            // Whole, never half a word, and `[ ⋯ ]` beside it.
            assert!(top.contains("◇ Host notes  in Findings"), "{w}: {top:?}");
            assert!(top.contains("[ ⋯ ]"), "{w}: {top:?}");
        } else {
            seen_without = true;
            assert!(!top.contains("in F"), "{w}: half a crumb: {top:?}");
        }
    }
    assert!(seen_with && seen_without, "the crumb never gave way");
    // At every width the app draws (60 and up) the crumb is there.
    for w in [60, 80, 100] {
        let (app, _) = shown(w, 24, true, hinted_spec(), actions_model(1));
        let top: String = app.screen().lines().nth(1).unwrap_or_default().to_owned();
        assert!(top.contains("in Findings"), "{w}: {top:?}");
    }
    // At 80 it stands between the chip and the plugin id.
    let (app, _) = shown(80, 24, true, hinted_spec(), notes_model(1));
    let top: String = app.screen().lines().nth(1).unwrap_or_default().to_owned();
    assert!(top.contains("in Findings   host-notes"), "{top:?}");
}

fn busy(plugin: &str) -> EngineNotice {
    EngineNotice::Plugins {
        request: 7,
        result: Err(crate::engine::plugins::PluginsFailure::Busy(
            plugin.to_owned(),
        )),
    }
}

/// UX review TV5 #1: the busy toast is attributed like every toast about
/// a plugin, with the theme's marker, and the id is cut as `attributed`
/// cuts it.
#[test]
fn the_busy_toast_is_attributed_to_the_plugin() {
    let mut app = App::sized(80, 24);
    app.notice(busy(PLUGIN)).settle();
    assert_eq!(app.toast(), "◇ host-notes: busy · still starting");
    let mut app = App::sized(80, 24);
    app.plain_glyphs();
    app.notice(busy(PLUGIN)).settle();
    assert_eq!(app.toast(), "~ host-notes: busy · still starting");
    // A long id is cut, the reason is not; one toast, not two.
    let long = "a-very-long-plugin-identifier.with.parts.and.more";
    let mut app = App::sized(80, 24);
    let before = app.toasts_shown();
    app.notice(busy(long)).settle();
    assert_eq!(app.toasts_shown(), before + 1);
    let toast = app.toast();
    assert!(toast.starts_with("◇ a-very"), "{toast}");
    assert!(toast.ends_with("…: busy · still starting"), "{toast}");
    assert!(crate::ui::width(&toast) <= TOAST_CELLS, "{toast}");
    // Any other failure keeps hexe's own wording.
    app.notice(EngineNotice::Plugins {
        request: 8,
        result: Err(crate::engine::plugins::PluginsFailure::Other(
            "no such thing".to_owned(),
        )),
    })
    .settle();
    assert_eq!(app.toast(), "Plugins · no such thing");
}

/// QA-2585: a disable refused as busy forgets why the tab was to close,
/// so a later close of that tab for another reason says `stopped`.
#[test]
fn a_busy_refusal_forgets_the_closing_reason() {
    use crate::tools::extensions::actions::ExtensionsCmd;
    // The control: asked for and carried out, it says `disabled`.
    let (mut app, _) = shown(80, 24, true, notes_spec(), notes_model(1));
    app.act(Action::Extensions(ExtensionsCmd::Disable)).settle();
    app.notice(views(Vec::new())).settle();
    assert_eq!(app.toast(), "◇ host-notes: disabled · its tab closed");

    // Refused as busy: the tab stays; when it later goes, nobody asked.
    let (mut app, id) = shown(80, 24, true, notes_spec(), notes_model(1));
    app.act(Action::Extensions(ExtensionsCmd::Disable)).settle();
    app.notice(busy(PLUGIN)).settle();
    assert_eq!(app.toast(), "◇ host-notes: busy · still starting");
    assert_eq!(app.active_tab(), id, "the tab stays");
    app.notice(views(Vec::new())).settle();
    assert_eq!(app.toast(), "◇ host-notes: stopped · its tab closed");

    // A reason is never kept past the tab it was about either: the tab
    // goes while the user is elsewhere (no toast), comes back, and its
    // next close is not blamed on the old request.
    let (mut app, id) = shown(80, 24, true, notes_spec(), notes_model(1));
    app.act(Action::Extensions(ExtensionsCmd::Unload)).settle();
    app.act(Action::SelectTab(ToolId::Proxy.tab())).settle();
    let toasts = app.toasts_shown();
    app.notice(views(Vec::new())).settle();
    assert_eq!(app.toasts_shown(), toasts, "{}", app.toast());
    assert!(app.state.tools.get(id).is_none());
    app.notice(views(vec![row(PLUGIN, notes_spec())]));
    app.act(Action::SelectTab(tab_of(&app, PLUGIN, VIEW)))
        .settle();
    app.notice(views(Vec::new())).settle();
    assert_eq!(app.toast(), "◇ host-notes: stopped · its tab closed");
}

/// QA-2585: Disable, Unload, Reload and Enable only act on a plugin the
/// user can see. From a built-in tab other than Extensions they go to
/// Extensions, leave its selection alone, run nothing and say to pick
/// the plugin there. (With no engine attached a command that ran would
/// say `Plugins unavailable`.)
#[test]
fn elsewhere_a_lifecycle_command_only_goes_to_extensions_and_says_to_pick() {
    use crate::tools::extensions::actions::ExtensionsCmd;
    let selected = |app: &App| -> Option<String> {
        let ext = app.state.tools.view(ToolId::Extensions.tab())?;
        let ext = ext
            .as_any()?
            .downcast_ref::<crate::tools::extensions::Extensions>()?;
        ext.selected_row().map(|r| r.id.clone())
    };
    for (cmd, title) in [
        (ExtensionsCmd::Disable, "Disable plugin"),
        (ExtensionsCmd::Unload, "Unload plugin"),
        (ExtensionsCmd::Reload, "Reload plugin"),
        (ExtensionsCmd::Enable, "Enable plugin"),
    ] {
        for from in [ToolId::Proxy, ToolId::Findings] {
            let mut app = App::sized(100, 30);
            app.notice(EngineNotice::PluginsChanged(vec![
                enabled_row("alpha", "Alpha"),
                enabled_row("beta", "Beta"),
            ]));
            app.act(Action::SelectTab(ToolId::Extensions.tab()));
            app.keys("down").settle();
            assert_eq!(selected(&app).as_deref(), Some("beta"));
            app.act(Action::SelectTab(from.tab())).settle();
            let before = app.toasts_shown();
            app.act(Action::Extensions(cmd)).settle();
            assert_eq!(app.active(), ToolId::Extensions, "{cmd:?}");
            assert_eq!(
                app.toast(),
                format!("{title}: select a plugin here first"),
                "{cmd:?}"
            );
            assert_eq!(app.toasts_shown(), before + 1, "one toast: {cmd:?}");
            assert_eq!(selected(&app).as_deref(), Some("beta"), "{cmd:?}");
            // On Extensions the same command acts on the selected row
            // (here: it gets as far as asking for the engine).
            app.act(Action::Extensions(cmd)).settle();
            assert_eq!(
                app.toast(),
                "Plugins unavailable · hexe is still starting",
                "{cmd:?}"
            );
        }
    }
    // `Load plugins` still runs where the user is.
    let mut app = App::sized(100, 30);
    app.act(Action::SelectTab(ToolId::Proxy.tab())).settle();
    app.act(Action::Extensions(ExtensionsCmd::Load)).settle();
    assert_eq!(app.active(), ToolId::Proxy);
    // On a plugin tab the command is for the plugin that owns the tab.
    let (mut app, _) = shown(80, 24, true, notes_spec(), notes_model(1));
    app.act(Action::Extensions(ExtensionsCmd::Reload)).settle();
    assert_ne!(app.toast(), "Reload plugin: select a plugin here first");
}

/// UX review TV5 #8: the `+N cols` cell of a table header is a count,
/// not a target: nothing is recorded under it that a press could run, and
/// a press there says and opens nothing.
#[test]
fn the_more_cols_cell_is_no_target() {
    let columns: Vec<Column> = (0..12).map(|c| Column::new(format!("h{c:02}"))).collect();
    let cells: Vec<StyledLine> = (0..12)
        .map(|c| StyledLine::plain(format!("value-{c:02}")))
        .collect();
    let wide = ViewModel::new(1, vec![PaneModel::table(columns, vec![cells; 3])]);
    for lens in [false, true] {
        let (mut app, id) = shown(80, 24, lens, table_spec(), wide.clone());
        let screen = app.screen();
        let (y, line) = screen
            .lines()
            .enumerate()
            .find(|(_, l)| l.contains(" cols"))
            .unwrap_or_else(|| panic!("no `+N cols`: {screen}"));
        let x = line
            .char_indices()
            .position(|(i, _)| line[i..].starts_with('+'))
            .expect("the cell");
        let (x, y) = (u16::try_from(x).unwrap(), u16::try_from(y).unwrap());
        let target = app.hits().hit(x + 1, y).cloned();
        assert!(
            !matches!(target, Some(HitTarget::Button(_) | HitTarget::Row { .. })),
            "{target:?}"
        );
        let toasts = app.toasts_shown();
        app.click(x + 1, y).settle();
        assert_eq!(app.toasts_shown(), toasts, "{}", app.toast());
        assert_eq!(app.active_tab(), id);
        assert!(app.state.overlay.is_none(), "{}", app.screen());
    }
}

/// UX review TV5 #4: the misbehaving demos say what they are: in the tab
/// title, in the plugin's name and in the first line of the view.
#[test]
fn the_debug_aids_say_they_are_test_aids() {
    use hexe_core::plugin::faulty::{self, faulty_demo_plugin_with};
    use hexe_core::plugin::{PluginHost, PluginRegistry};
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(faulty_demo_plugin_with(
        std::time::Duration::from_millis(1),
        std::time::Duration::from_millis(1),
    ))
    .unwrap();
    let view = registry.views().pop().expect("its view");
    let m = registry
        .view_model(faulty::FAULTY_ID, &view.spec.id)
        .unwrap();
    assert_eq!(host.views()[0].meta.name, "Demo faults (HEXE_DEMO_PLUGINS)");
    for lens in [false, true] {
        let mut app = App::sized(100, 24);
        if lens {
            app.lens();
        } else {
            // ST0.b: classic-only, delete with the classic shell (the classic half).
            app.classic();
        }
        app.notice(views(vec![row(faulty::FAULTY_ID, view.spec.clone())]));
        let id = tab_of(&app, faulty::FAULTY_ID, faulty::FAULTY_VIEW_ID);
        app.act(Action::SelectTab(id));
        app.notice(model(faulty::FAULTY_ID, faulty::FAULTY_VIEW_ID, m.clone()));
        app.settle();
        let screen = app.screen();
        assert!(screen.contains("Fault states · test aid"), "{screen}");
        // The body's first line, above the heading, in `warn`.
        let aid = screen
            .lines()
            .position(|l| l.contains("Test aid · panics and stalls on purpose"))
            .unwrap_or_else(|| panic!("no aid line: {screen}"));
        // The view's own heading comes right after it.
        let heading = screen.lines().nth(aid + 1).unwrap_or_default();
        assert!(heading.contains("Fault states"), "{screen}");
        // In the `warn` role (the style runs follow the text line).
        let styled = app.styled();
        let at = styled
            .lines()
            .position(|l| l.contains("Test aid · panics"))
            .unwrap_or_else(|| panic!("{styled}"));
        let runs = styled.lines().nth(at + 1).unwrap_or_default();
        assert!(runs.contains("warn"), "{runs}");
    }
}
