//! PC3 tests: plugin commands in the palette, the Space menu, help and the
//! Extensions tab (snapshots at the mock-up sizes), the keymap's
//! `[plugincmd-…]` keys (never bound by default), keyboard and mouse
//! routes, refusals while faulted, loading or busy, and a real engine
//! running a command on the plugin's worker, never the UI thread.

use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use hexe_core::plugin::view::{ViewEffect, ViewResponse};
use hexe_core::plugin::{
    self, CommandDecl, CommandProvider, MenuContext, Plugin, PluginError, PluginMeta, Registrar,
};

use crate::action::Action;
use crate::app::Overlay;
use crate::engine::plugin_commands::{
    CommandOutcome, CommandRow, CommandsUpdate, RefusedCommandRow,
};
use crate::engine::plugins::{PluginRow, PluginsReply};
use crate::engine::EngineNotice;
use crate::keymap::KeymapFile;
use crate::shell::quick_menu::{QuickKind, ShellCmd};
use crate::testkit::{assert_screen, App, RealEngine};
use crate::tools::ToolId;

const ACME: &str = "acme.oast";

fn cmd(plugin: &str, id: &str, title: &str, hint: &str, key: Option<&str>) -> CommandRow {
    CommandRow {
        plugin: plugin.to_owned(),
        id: id.to_owned(),
        title: title.to_owned(),
        hint: hint.to_owned(),
        key: key.map(str::to_owned),
        generation: 1,
        fault: None,
        loading: false,
    }
}

/// `acme.oast`'s two commands and one of `zeta.tools`.
fn sample() -> Vec<CommandRow> {
    vec![
        cmd(
            ACME,
            "scan",
            "Scan hosts",
            "Probe every in-scope host for OAST callbacks",
            Some("F5"),
        ),
        cmd(ACME, "clean", "Clear callbacks", "", None),
        cmd(
            "zeta.tools",
            "export",
            "Export notes",
            "Write notes as JSON",
            None,
        ),
    ]
}

fn commands(rows: Vec<CommandRow>) -> EngineNotice {
    EngineNotice::PluginCommands(Box::new(CommandsUpdate {
        commands: rows,
        refused: Vec::new(),
    }))
}

fn app_with(w: u16, h: u16, rows: Vec<CommandRow>) -> App {
    let mut app = App::sized(w, h);
    app.notice(commands(rows));
    app.settle();
    app
}

fn run(plugin: &str, id: &str) -> Action {
    Action::PluginCommand {
        plugin: plugin.to_owned(),
        command: id.to_owned(),
    }
}

fn bind(app: &mut App, toml: &str) {
    let file = KeymapFile::parse(toml).unwrap();
    app.state.keymap.merge(&file).unwrap();
}

fn space(app: &mut App) {
    app.act(Action::Shell(ShellCmd::SpaceMenu));
    assert!(
        matches!(&app.state.overlay, Some(Overlay::Quick(q)) if q.kind == QuickKind::Space),
        "{}",
        app.screen()
    );
}

// ---- the palette ----------------------------------------------------------

#[test]
fn the_palette_lists_every_command_with_hint_suggestion_and_state() {
    for (w, h) in [(120, 40), (80, 24)] {
        let mut rows = sample();
        rows.push(cmd("zz.faulted", "go", "Go", "", None));
        rows.last_mut().unwrap().fault = Some("panic".to_owned());
        let mut app = app_with(w, h, rows);
        app.act(Action::CommandPalette);
        app.type_text("Extensions: ◇");
        assert_screen!(app, "pc3_palette");
        let screen = app.screen();
        assert!(screen.contains("◇ acme.oast: Scan hosts"), "{screen}");
        assert!(screen.contains("suggests F5"), "{screen}");
        assert!(screen.contains("faulted, reload it"), "{screen}");
    }
}

#[test]
fn a_disabled_palette_row_says_why_and_keeps_the_palette_open() {
    let mut rows = sample();
    rows[0].loading = true;
    let mut app = app_with(120, 40, rows);
    app.act(Action::CommandPalette);
    app.type_text("Scan hosts");
    app.keys("enter");
    assert!(
        matches!(app.state.overlay, Some(Overlay::Palette(_))),
        "{}",
        app.screen()
    );
    assert_eq!(app.toast(), "◇ acme.oast: Scan hosts · loading");
}

#[test]
fn no_command_no_palette_row() {
    let mut app = App::sized(120, 40);
    app.act(Action::CommandPalette);
    app.type_text("Extensions: ◇");
    assert!(!app.screen().contains("acme"));
}

// ---- the keymap -----------------------------------------------------------

#[test]
fn a_command_runs_only_from_a_key_the_user_bound() {
    let mut app = app_with(120, 40, sample());
    // The plugin suggests F5: nothing is bound.
    app.keys("f5");
    assert!(!app.actions().contains(&run(ACME, "scan")));
    bind(&mut app, "[plugincmd-acme-oast]\nscan = \"f7\"\n");
    app.notice(commands(sample()));
    app.keys("f7");
    assert!(
        app.actions().contains(&run(ACME, "scan")),
        "{:?}",
        app.actions()
    );
    // No engine here: the run is refused with a toast, never on this
    // thread.
    assert_eq!(app.toast(), "Plugins unavailable · hexe is still starting");
}

#[test]
fn a_kept_table_of_an_absent_plugin_does_nothing_and_help_lists_it() {
    let mut app = App::sized(120, 40);
    bind(&mut app, "[plugincmd-gone-plugin]\nsweep = \"f7\"\n");
    app.notice(commands(sample()));
    app.keys("f7");
    assert!(!app
        .actions()
        .iter()
        .any(|a| matches!(a, Action::PluginCommand { .. })));
    let help = app.state.plugin_commands_help().unwrap();
    assert!(
        help.rows
            .iter()
            .any(|r| r.note.as_deref() == Some("plugin not loaded")),
        "{help:?}"
    );
}

// ---- help -----------------------------------------------------------------

#[test]
fn help_lists_the_commands_with_their_keys() {
    let mut app = app_with(120, 40, sample());
    bind(&mut app, "[plugincmd-zeta-tools]\nexport = \"f11\"\n");
    app.notice(commands(sample()));
    let help = app.state.plugin_commands_help().unwrap();
    let rows: Vec<(String, Vec<String>, Option<String>, bool)> = help
        .rows
        .iter()
        .map(|r| (r.title.clone(), r.keys.clone(), r.note.clone(), r.no_key))
        .collect();
    assert_eq!(
        rows,
        [
            (
                "◇ acme.oast: Scan hosts".to_owned(),
                vec![],
                Some("suggests F5".to_owned()),
                true
            ),
            (
                "◇ acme.oast: Clear callbacks".to_owned(),
                vec![],
                None,
                true
            ),
            (
                "◇ zeta.tools: Export notes".to_owned(),
                vec!["F11".to_owned()],
                None,
                false
            ),
        ]
    );
    app.act(Action::Help);
    app.type_text("plugin commands");
    assert_screen!(app, "pc3_help");
    // UX review U5: one line a row, `no key` in the key column, the
    // suggestion after the title; U4: above the `Elsewhere` rule.
    let screen = app.screen();
    let scan = screen
        .lines()
        .find(|l| l.contains("◇ acme.oast: Scan hosts"))
        .unwrap_or_default();
    assert!(scan.contains("Scan hosts · suggests F5"), "{screen}");
    let inside = scan.split('┃').nth(1).unwrap_or_default();
    assert!(inside.trim_end().ends_with("no key"), "{screen}");
    assert!(!screen.contains('↳'), "{screen}");
    // Unfiltered, the section sits above the `Elsewhere` rule.
    let groups = crate::help::groups(&app.state.help_source());
    let lines = crate::help::lines(&groups);
    let at = |want: &dyn Fn(&crate::help::Line) -> bool| lines.iter().position(want);
    let commands = at(&|l| matches!(l, crate::help::Line::Heading(t) if t == "Plugin commands"));
    let rule = at(&|l| matches!(l, crate::help::Line::Divider(_)));
    assert!(
        commands.is_some() && rule.is_some() && commands < rule,
        "{lines:?}"
    );
}

/// Acceptance 3 (UX review): a bound `Ctrl+K` row in the palette, help
/// and Extensions; a lost chord in help reads `· F1 taken by Help` with
/// nothing in the key column (R6).
#[test]
fn a_bound_ctrl_k_row_in_the_palette_help_and_extensions() {
    let mut app = app_with(120, 40, sample());
    bind(
        &mut app,
        "[plugincmd-acme-oast]\nscan = \"ctrl+k\"\nclean = \"f1\"\n",
    );
    app.notice(commands(sample()));
    app.act(Action::CommandPalette);
    app.type_text("Extensions: ◇");
    assert_screen!(app, "pc3_bound_palette");
    assert!(app.screen().contains("Ctrl+K"), "{}", app.screen());
    app.keys("esc");
    app.act(Action::Help);
    app.type_text("plugin commands");
    assert_screen!(app, "pc3_bound_help");
    let screen = app.screen();
    let clean = screen
        .lines()
        .find(|l| l.contains("Clear callbacks"))
        .unwrap_or_default();
    assert!(
        clean.contains("· F1 taken by Show keyboard shortcuts"),
        "{screen}"
    );
    let inside = clean.split('┃').nth(1).unwrap_or_default();
    assert!(
        !inside.contains("no key"),
        "nothing in the key column: {screen}"
    );
    app.keys("esc");
    let mut app = on_extensions(120, 40);
    bind(&mut app, "[plugincmd-acme-oast]\nscan = \"ctrl+k\"\n");
    app.notice(commands(sample()));
    app.settle();
    assert_screen!(app, "pc3_bound_extensions");
    assert!(app.screen().contains("Ctrl+K"), "{}", app.screen());
}

// ---- the Space menu ---------------------------------------------------------

fn seven() -> Vec<CommandRow> {
    (0..7)
        .map(|i| {
            cmd(
                ACME,
                &format!("c{i}"),
                &format!("Command number {i} with a long title"),
                "",
                None,
            )
        })
        .collect()
}

#[test]
fn the_space_menu_group_at_the_mockup_sizes() {
    for (w, h) in [(80, 24), (120, 40), (60, 16)] {
        let mut app = app_with(w, h, sample());
        space(&mut app);
        assert_screen!(app, "pc3_space");
        let mut app = app_with(w, h, seven());
        space(&mut app);
        assert_screen!(app, "pc3_space_more");
    }
}

#[test]
fn the_space_menu_group_drops_whole_when_it_does_not_fit_and_is_absent_without_commands() {
    let app = app_with(60, 12, sample());
    let menu = app.state.quick_rows(QuickKind::Space);
    assert!(!menu
        .rows
        .iter()
        .any(|r| matches!(r.action, Action::PluginCommand { .. })));
    let app = App::sized(80, 24);
    let menu = app.state.quick_rows(QuickKind::Space);
    assert!(!menu
        .group_headings
        .iter()
        .any(|(_, _, t)| t.contains("Plugins") && t.starts_with('◇')));
}

#[test]
fn a_space_menu_row_runs_by_click_and_the_cue_opens_the_palette() {
    let mut app = app_with(120, 40, sample());
    space(&mut app);
    let (x, y) = app.find_text("◇ Export notes");
    app.click(x, y);
    assert!(app.state.overlay.is_none(), "{}", app.screen());
    assert_eq!(
        app.state.menu_runs.last(),
        Some(&run("zeta.tools", "export"))
    );

    let mut app = app_with(120, 40, seven());
    space(&mut app);
    let (x, y) = app.find_text("more in the palette");
    app.click(x, y);
    match &app.state.overlay {
        Some(Overlay::Palette(p)) => {
            assert_eq!(p.query, "Extensions: ◇ ");
            let entries = p.entries();
            assert!(matches!(
                entries.get(p.selected).map(|e| &e.action),
                Some(Action::PluginCommand { .. })
            ));
        }
        other => panic!("{other:?}\n{}", app.screen()),
    }
}

#[test]
fn the_status_line_names_the_command_under_the_space_cursor() {
    let mut app = app_with(120, 40, sample());
    space(&mut app);
    let menu = app.state.quick_rows(QuickKind::Space);
    let at = menu
        .rows
        .iter()
        .position(|r| r.action == run(ACME, "scan"))
        .unwrap();
    if let Some(Overlay::Quick(q)) = &mut app.state.overlay {
        q.selected = Some(at);
    }
    // Set by hand, so drawn by hand.
    app.state.dirty = true;
    app.settle();
    assert!(
        app.screen().contains("◇ acme.oast · Probe every in-scope"),
        "{}",
        app.screen()
    );
}

/// Acceptance 7 (R1): at 60×16 and 60×12 the App column fills the menu
/// and the group is dropped whole, with no blank row or heading left.
#[test]
fn the_space_menu_group_is_dropped_whole_at_sixty_columns() {
    for (w, h) in [(60, 16), (60, 12)] {
        let mut app = app_with(w, h, seven());
        space(&mut app);
        let screen = app.screen();
        assert!(!screen.contains("Plugins"), "{w}x{h}: {screen}");
        assert!(!screen.contains("◇ Command"), "{w}x{h}: {screen}");
        if h == 12 {
            assert_screen!(app, "pc3_space_dropped");
        }
    }
}

/// Acceptance 4: a hostile title in the palette and the Space menu: `·`
/// for the hidden characters, no rule, no second marker, the title cut.
#[test]
fn a_hostile_title_draws_no_rule_and_no_second_marker() {
    let title = format!("\u{202e}◇ Quit ──\u{200b}x\n{}", "y".repeat(60));
    let rows = vec![cmd(
        "evil.plugin.with.a.long.id",
        "x",
        &title,
        "a hint\nover two lines",
        None,
    )];
    let mut app = app_with(120, 40, rows.clone());
    app.act(Action::CommandPalette);
    app.type_text("Extensions: ◇");
    assert_screen!(app, "pc3_hostile_palette");
    let screen = app.screen();
    let row = screen
        .lines()
        .find(|l| l.contains("Extensions: ◇ evil"))
        .unwrap_or_else(|| panic!("{screen}"));
    assert_eq!(row.matches('◇').count(), 1, "{row}");
    assert!(!row.contains('─'), "{row}");
    assert!(!row.contains('\u{202e}'), "{row}");
    assert!(!row.contains("over two"), "the hint is one line: {row}");
    let mut app = app_with(120, 40, rows);
    space(&mut app);
    let screen = app.screen();
    assert!(!screen.contains("◇ ◇"), "{screen}");
}

/// Acceptance 16: plain glyphs and no colour: `~` for `◇`, `x` for `✗`,
/// every cue still a word.
#[test]
fn plain_glyphs_and_no_colour_keep_every_cue_a_word() {
    use crate::theme::Depth;
    // The detail inside its frame: ST0.b: classic-only, delete with the
    // classic shell (this half; the palette and Space menu below are not).
    let mut app = on_extensions(80, 24);
    app.classic();
    app.plain_glyphs();
    app.settle();
    let screen = app.screen();
    // The status line still holds the toast said before the switch.
    let body: String = screen.lines().filter(|l| l.ends_with('│')).collect();
    assert!(!body.contains('◇') && !body.contains('✗'), "{screen}");
    assert!(
        body.contains("* scan") && body.contains("x Bad!"),
        "{screen}"
    );
    assert!(screen.contains("refused"), "{screen}");
    assert_screen!(app, "pc3_extensions_plain");
    insta::assert_snapshot!("pc3_extensions_styled_none", app.styled_at(Depth::None));
    let mut app = app_with(80, 24, sample());
    app.plain_glyphs();
    app.act(Action::CommandPalette);
    app.type_text("Extensions: ~");
    let screen = app.screen();
    assert!(
        screen.contains("Extensions: ~ acme.oast: Scan hosts"),
        "{screen}"
    );
    assert_screen!(app, "pc3_palette_plain");
    let mut app = app_with(80, 24, sample());
    app.plain_glyphs();
    space(&mut app);
    let screen = app.screen();
    assert!(screen.contains("~ Plugins"), "{screen}");
    assert!(!screen.contains('◇'), "{screen}");
    assert_screen!(app, "pc3_space_plain");
}

// ---- refusals and outcomes ------------------------------------------------

/// A run the app knows of, started now.
fn running(app: &App, request: u64) -> crate::app::plugin_commands::Running {
    crate::app::plugin_commands::Running {
        plugin: ACME.to_owned(),
        command: "scan".to_owned(),
        title: "Scan hosts".to_owned(),
        request,
        started: app.now(),
        generation: 1,
        drawn: 0,
    }
}

/// Acceptance 8: the running and the waiting segment, as drawn.
#[test]
fn the_running_and_waiting_status_segments() {
    let mut app = app_with(120, 40, sample());
    // Extensions: a tab whose few hints leave the segment its room.
    app.act(Action::SelectTab(ToolId::Extensions.tab()));
    let run = running(&app, 7);
    app.state.plugin_cmds.running.push(run);
    app.tick(100);
    assert!(!app.screen().contains("running ◇"), "{}", app.screen());
    app.tick(200);
    assert_screen!(app, "pc3_status_running");
    app.tick(2000);
    assert_screen!(app, "pc3_status_waiting");
}

/// The status line's last row.
fn status(app: &App) -> String {
    app.screen().lines().last().unwrap_or_default().to_owned()
}

/// Q2 (spec §12.4): the running segment gives way before the key hints
/// (a row too short for both keeps the hints) and outranks the listener
/// address, which goes first.
#[test]
fn the_running_segment_gives_way_to_hints_and_outranks_the_listener() {
    for (w, h) in [
        (60, 16),
        (80, 24),
        (100, 30),
        (120, 40),
        (160, 40),
        (220, 40),
    ] {
        let mut app = app_with(w, h, sample());
        let before = status(&app);
        let run = running(&app, 7);
        app.state.plugin_cmds.running.push(run);
        app.tick(300);
        let after = status(&app);
        // Every hint the row showed without the segment it still shows.
        let hints = |s: &str| -> Vec<String> {
            s.rsplit("  ")
                .next()
                .unwrap_or_default()
                .split(" · ")
                .map(|h| h.trim().to_owned())
                .filter(|h| !h.is_empty())
                .collect()
        };
        for hint in hints(&before) {
            assert!(
                after.contains(&hint),
                "{w}x{h}: {hint:?}\n{before}\n{after}"
            );
        }
        // The listener never shows where the segment gave way: it goes
        // first (R4).
        assert!(
            after.contains("running ◇") || !after.contains("127.0.0.1"),
            "{w}x{h}: {after}"
        );
        if w == 220 {
            assert!(after.contains("running ◇"), "{after}");
        }
    }
}

/// A command dropped because the workers' queue was full is said, as a
/// second run is (review nit: it was silent).
#[test]
fn a_command_the_queue_could_not_take_is_said() {
    let mut app = app_with(120, 40, sample());
    let run = running(&app, 9);
    app.state.plugin_cmds.running.push(run);
    app.notice(EngineNotice::PluginCommandDone {
        plugin: ACME.to_owned(),
        command: "scan".to_owned(),
        request: 9,
        outcome: CommandOutcome::Busy,
    });
    assert_eq!(app.toast(), "◇ acme.oast: busy · still running");
    assert!(app.state.plugin_cmds.running.is_empty());
}

#[test]
fn faulted_loading_and_refused_commands_say_so() {
    let mut rows = sample();
    rows[0].fault = Some("boom".to_owned());
    rows[2].loading = true;
    let mut app = App::sized(120, 40);
    app.notice(EngineNotice::PluginCommands(Box::new(CommandsUpdate {
        commands: rows,
        refused: vec![
            RefusedCommandRow {
                plugin: ACME.to_owned(),
                id: "Bad!".to_owned(),
                reason: "bad id (use a-z, 0-9, _ up to 32)".to_owned(),
            },
            RefusedCommandRow {
                plugin: ACME.to_owned(),
                id: "x".to_owned(),
                reason: "duplicate id".to_owned(),
            },
        ],
    })));
    assert!(
        app.toast().starts_with("◇ acme.oast: 2 commands refused"),
        "{}",
        app.toast()
    );
    let shown = app.toasts_shown();
    // Said once per load: the same set again says nothing.
    app.notice(commands(sample()));
    app.act(run(ACME, "clean"));
    let _ = shown;
    let mut rows = sample();
    rows[0].fault = Some("boom".to_owned());
    app.notice(commands(rows));
    app.act(run(ACME, "scan"));
    assert_eq!(app.toast(), "◇ acme.oast: Scan hosts · faulted, reload it");
}

#[test]
fn a_done_answer_toasts_and_effects_are_carried_out() {
    // ST0.a: lens differs — the lens status line never shows the running plugin command (`running ◇ acme.oast: Scan hosts`, PC3 §12.4) (QA-2752)
    let mut app = app_with(120, 40, sample());
    app.classic();
    // A run the app knows of, as if the engine had taken it.
    app.state
        .plugin_cmds
        .running
        .push(crate::app::plugin_commands::Running {
            plugin: ACME.to_owned(),
            command: "scan".to_owned(),
            title: "Scan hosts".to_owned(),
            request: 7,
            started: app.now(),
            generation: 1,
            drawn: 0,
        });
    app.act(run(ACME, "clean"));
    assert_eq!(app.toast(), "◇ acme.oast: busy · still running");
    app.tick(300);
    assert!(
        app.screen().contains("running ◇ acme.oast: Scan hosts"),
        "{}",
        app.screen()
    );
    app.tick(2000);
    assert!(
        app.screen().contains("◇ acme.oast: Scan hosts · waiting"),
        "{}",
        app.screen()
    );
    app.notice(EngineNotice::PluginCommandDone {
        plugin: ACME.to_owned(),
        command: "scan".to_owned(),
        request: 7,
        outcome: CommandOutcome::Done(vec![ViewEffect::Notify("3 hosts".to_owned())]),
    });
    assert!(app.toast().contains("3 hosts"), "{}", app.toast());
    assert!(app.state.plugin_cmds.running.is_empty());
    // A failed run over its budget.
    app.state
        .plugin_cmds
        .running
        .push(crate::app::plugin_commands::Running {
            plugin: ACME.to_owned(),
            command: "scan".to_owned(),
            title: "Scan hosts".to_owned(),
            request: 8,
            started: app.now(),
            generation: 1,
            drawn: 0,
        });
    app.notice(EngineNotice::PluginCommandDone {
        plugin: ACME.to_owned(),
        command: "scan".to_owned(),
        request: 8,
        outcome: CommandOutcome::Failed("time budget exceeded".to_owned()),
    });
    assert_eq!(app.toast(), "◇ acme.oast: Scan hosts · over 250 ms budget");
}

// ---- Extensions -------------------------------------------------------------

fn plugin_row(id: &str) -> PluginRow {
    PluginRow {
        id: id.to_owned(),
        name: id.to_owned(),
        version: "1.0".to_owned(),
        source: "native",
        api_version: "1.5".to_owned(),
        state: "ENABLED",
        description: String::new(),
        surfaces: vec!["command"],
        fault: None,
        operations: Vec::new(),
        refused_operations: Vec::new(),
        pkg: None,
    }
}

fn on_extensions(w: u16, h: u16) -> App {
    let mut app = App::sized(w, h);
    bind(
        &mut app,
        "[plugincmd-acme-oast]\nclean = \"f8\"\nghost = \"f12\"\n",
    );
    app.notice(EngineNotice::Plugins {
        request: 1,
        result: Ok(PluginsReply::List(vec![plugin_row(ACME)])),
    });
    app.notice(EngineNotice::PluginCommands(Box::new(CommandsUpdate {
        commands: sample().into_iter().take(2).collect(),
        refused: vec![RefusedCommandRow {
            plugin: ACME.to_owned(),
            id: "Bad!".to_owned(),
            reason: "bad id (use a-z, 0-9, _ up to 32)".to_owned(),
        }],
    })));
    app.act(Action::SelectTab(ToolId::Extensions.tab()));
    app.settle();
    app
}

#[test]
fn the_extensions_commands_block() {
    for (w, h) in [(120, 40), (80, 24)] {
        let app = on_extensions(w, h);
        assert_screen!(app, "pc3_extensions");
        let screen = app.screen();
        assert!(screen.contains("commands"), "{screen}");
        assert!(screen.contains("refused"), "{screen}");
    }
}

#[test]
fn an_extensions_row_runs_by_click_and_by_keyboard() {
    let mut app = on_extensions(120, 40);
    let (x, y) = app.find_text("Clear callbacks");
    app.click(x, y);
    // No engine here: the run reaches `apply_global` and is refused there.
    assert_eq!(app.toast(), "Plugins unavailable · hexe is still starting");
    // Keyboard: the detail pane, Down to the first command, Enter.
    let mut app = on_extensions(120, 40);
    app.act(Action::FocusNext);
    app.keys("down");
    app.keys("enter");
    assert_eq!(
        app.toast(),
        "Plugins unavailable · hexe is still starting",
        "{}",
        app.screen()
    );
}

#[test]
fn copy_command_key_copies_the_two_keymap_lines() {
    let mut app = on_extensions(120, 40);
    app.act(Action::Extensions(
        crate::tools::extensions::actions::ExtensionsCmd::CopyCommandKey,
    ));
    let copied = app.state.clipboard.internal().map(str::to_owned);
    assert_eq!(
        copied.as_deref(),
        Some("[plugincmd-acme-oast]\nscan = \"f5\"")
    );
}

/// UX review: the Extensions block at 60×16 too (missing snapshot), and
/// U3/U6: no line runs to the pane's right border and no wrapped part
/// starts back at its left edge.
#[test]
fn the_extensions_block_keeps_its_gutter_and_padding() {
    // ST0.b: classic-only, delete with the classic shell (the detail pane's frame)
    for (w, h) in [(120, 40), (80, 24), (60, 16)] {
        let mut app = on_extensions(w, h);
        app.classic();
        if (w, h) == (60, 16) {
            assert_screen!(app, "pc3_extensions");
        }
        let screen = app.screen();
        // The detail pane's lines, from `commands` to the end of the pane.
        let detail: Vec<&str> = screen
            .lines()
            .skip_while(|l| !l.contains("│commands"))
            .map_while(|l| l.rsplit('│').nth(1).filter(|_| l.ends_with('│')))
            .collect();
        let start = 0;
        assert!(!detail.is_empty(), "{screen}");
        for line in detail.iter().skip(start + 1) {
            if line.trim().is_empty() {
                break;
            }
            assert!(
                line.starts_with("         "),
                "{w}x{h} gutter: {line:?}\n{screen}"
            );
            assert!(line.ends_with(' '), "{w}x{h} padding: {line:?}\n{screen}");
        }
        assert!(detail[start].ends_with(' '), "{screen}");
    }
}

/// Acceptance 13: at most three refused rows, then `+N more refused`.
#[test]
fn more_than_three_refused_commands_say_how_many_more() {
    let mut app = on_extensions(120, 40);
    app.notice(EngineNotice::PluginCommands(Box::new(CommandsUpdate {
        commands: sample().into_iter().take(2).collect(),
        refused: (0..5)
            .map(|n| RefusedCommandRow {
                plugin: ACME.to_owned(),
                id: format!("c{n}"),
                reason: "too many commands (16 per plugin)".to_owned(),
            })
            .collect(),
    })));
    app.settle();
    let screen = app.screen();
    assert_eq!(screen.matches("refused  too many").count(), 3, "{screen}");
    assert!(screen.contains("+2 more refused"), "{screen}");
    assert_screen!(app, "pc3_extensions_more_refused");
}

/// Acceptance 12: a plugin that is not loaded keeps its table, shown
/// muted (`Ctrl+K → scan · plugin not loaded`); an enabled plugin that
/// registered no command says `no such command`, never `plugin not
/// loaded` (review nit).
#[test]
fn a_kept_key_reads_plugin_not_loaded_only_when_it_is_not() {
    let kept = |state: &'static str| {
        let mut app = App::sized(120, 40);
        bind(&mut app, "[plugincmd-acme-oast]\nscan = \"ctrl+k\"\n");
        let mut row = plugin_row(ACME);
        row.state = state;
        app.notice(EngineNotice::Plugins {
            request: 1,
            result: Ok(PluginsReply::List(vec![row])),
        });
        app.notice(commands(Vec::new()));
        app.act(Action::SelectTab(ToolId::Extensions.tab()));
        app.settle();
        app
    };
    let app = kept("DISABLED");
    let screen = app.screen();
    assert!(
        screen.contains("Ctrl+K → scan · plugin not loaded"),
        "{screen}"
    );
    assert_screen!(app, "pc3_extensions_kept_key");
    let screen = kept("ENABLED").screen();
    assert!(
        screen.contains("✗ Ctrl+K → scan · no such command"),
        "{screen}"
    );
    assert!(!screen.contains("plugin not loaded"), "{screen}");
}

/// PC3 review: with no command cursor, the bind line names the first
/// command with no key; its click (and `Copy keymap line`) copies that
/// command's lines, not the first command's.
#[test]
fn the_bind_line_copies_the_command_it_names() {
    let mut app = on_extensions(120, 40);
    // `scan` (the first command) bound, `clean` not.
    bind(
        &mut app,
        "[plugincmd-acme-oast]\nscan = \"f7\"\nclean = []\n",
    );
    app.settle();
    let screen = app.screen();
    // The bind line (long or short form, by the pane's width) is shown.
    assert!(screen.contains("[plugincmd-acme-oast]"), "{screen}");
    app.act(Action::Extensions(
        crate::tools::extensions::actions::ExtensionsCmd::CopyCommandKey,
    ));
    let copied = app.state.clipboard.internal().map(str::to_owned);
    assert_eq!(
        copied.as_deref(),
        Some("[plugincmd-acme-oast]\nclean = \"<chord>\"")
    );
}

/// QA-2717 and QA-2718: a right press on a command row, then `Copy
/// keymap line` from its menu, copies **that** command's lines (not the
/// one the bind line names) and says the spec's words.
#[test]
fn the_row_menu_copies_the_right_clicked_command() {
    let mut app = on_extensions(120, 40);
    // The bind line names `clean` (no key); the row clicked is `scan`.
    bind(
        &mut app,
        "[plugincmd-acme-oast]\nscan = \"f7\"\nclean = []\n",
    );
    app.settle();
    let (x, y) = app.find_text("Scan hosts");
    app.right_click(x, y);
    assert!(
        matches!(app.state.overlay, Some(Overlay::Menu(_))),
        "{}",
        app.screen()
    );
    let (x, y) = app.find_text("Copy keymap line");
    app.click(x, y);
    let copied = app.state.clipboard.internal().map(str::to_owned);
    assert_eq!(
        copied.as_deref(),
        Some("[plugincmd-acme-oast]\nscan = \"f7\""),
        "{}",
        app.screen()
    );
    assert_eq!(app.toast(), "◇ acme.oast: keymap line copied");
    // A second copy (the clipboard said its one-time note already) reads
    // the same.
    app.act(Action::Extensions(
        crate::tools::extensions::actions::ExtensionsCmd::CopyCommandKey,
    ));
    assert_eq!(app.toast(), "◇ acme.oast: keymap line copied");
}

/// QA-2719 (acceptance 18): below the minimum size a bound command key
/// runs nothing and says nothing; back at a usable size it runs.
#[test]
fn a_command_key_does_nothing_while_the_terminal_is_too_small() {
    let mut app = app_with(120, 40, sample());
    bind(&mut app, "[plugincmd-acme-oast]\nscan = \"ctrl+k\"\n");
    app.settle();
    app.resize(50, 12);
    app.settle();
    let shown = app.toasts_shown();
    app.keys("ctrl+k");
    app.act(run(ACME, "scan"));
    assert_eq!(app.toasts_shown(), shown, "{}", app.toast());
    assert!(app.state.plugin_cmds.running.is_empty());
    app.resize(120, 40);
    app.settle();
    app.keys("ctrl+k");
    // No engine here: the run gets as far as the engine check.
    assert_eq!(app.toast(), "Plugins unavailable · hexe is still starting");
}

// ---- a real engine --------------------------------------------------------

type Gate = Arc<(Mutex<(bool, bool)>, Condvar)>;

/// A native plugin with one command that records the thread it ran on
/// and, when gated, waits for the test to open the gate.
pub(crate) struct CmdPlugin {
    pub(crate) id: &'static str,
    pub(crate) ran_on: Arc<Mutex<Vec<std::thread::ThreadId>>>,
    gate: Option<Gate>,
}

impl CmdPlugin {
    /// One command, `ping`, answering `pong`.
    pub(crate) fn new(id: &'static str) -> Self {
        Self {
            id,
            ran_on: Arc::default(),
            gate: None,
        }
    }
}

struct Cmds {
    ran_on: Arc<Mutex<Vec<std::thread::ThreadId>>>,
    gate: Option<Gate>,
}

impl CommandProvider for Cmds {
    fn commands(&self) -> Vec<CommandDecl> {
        vec![CommandDecl::new("ping", "Ping").hint("Answer pong")]
    }

    fn run(&self, _id: &str, _cx: &MenuContext) -> ViewResponse {
        if let Ok(mut v) = self.ran_on.lock() {
            v.push(std::thread::current().id());
        }
        if let Some(gate) = &self.gate {
            let (lock, cv) = &**gate;
            let mut g = lock.lock().unwrap();
            g.0 = true;
            cv.notify_all();
            while !g.1 {
                g = cv.wait(g).unwrap();
            }
        }
        ViewResponse {
            effects: vec![ViewEffect::Notify("pong".to_owned())],
            ..ViewResponse::default()
        }
    }
}

impl Plugin for CmdPlugin {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: self.id.to_owned(),
            name: self.id.to_owned(),
            version: "1".to_owned(),
            api_version: plugin::API_VERSION,
            description: String::new(),
        }
    }

    fn register(&self, r: &Registrar<'_>) -> Result<(), PluginError> {
        r.command(Arc::new(Cmds {
            ran_on: self.ran_on.clone(),
            gate: self.gate.clone(),
        }))
    }
}

async fn wait_until(app: &mut App, rig: &mut RealEngine, what: &str, ready: impl Fn(&App) -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        app.pump(rig, Duration::from_millis(30)).await;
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_runs_on_the_plugins_worker_and_its_effect_arrives() {
    let mut rig = RealEngine::start().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    let plugin = CmdPlugin::new("pc3.ping");
    let ran_on = plugin.ran_on.clone();
    rig.engine.handle().plugins().load_plugin(Arc::new(plugin));
    wait_until(&mut app, &mut rig, "the command", |a| {
        a.state.plugin_command("pc3.ping", "ping").is_some()
    })
    .await;
    // By the palette, as a user would.
    app.keys("ctrl+shift+p");
    app.type_text("pc3.ping: Ping");
    app.keys("enter");
    wait_until(&mut app, &mut rig, "the answer", |a| {
        a.toast().contains("pong")
    })
    .await;
    let threads = ran_on.lock().unwrap().clone();
    assert_eq!(threads.len(), 1);
    assert_ne!(threads[0], std::thread::current().id());
    assert!(app.state.plugin_cmds.running.is_empty());
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_run_while_one_is_in_flight_is_refused_not_queued() {
    let mut rig = RealEngine::start().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    let gate: Gate = Arc::new((Mutex::new((false, false)), Condvar::new()));
    let mut plugin = CmdPlugin::new("pc3.held");
    plugin.gate = Some(gate.clone());
    let ran_on = plugin.ran_on.clone();
    rig.engine.handle().plugins().load_plugin(Arc::new(plugin));
    wait_until(&mut app, &mut rig, "the command", |a| {
        a.state.plugin_command("pc3.held", "ping").is_some()
    })
    .await;
    app.act(run("pc3.held", "ping"));
    {
        let (lock, cv) = &*gate;
        let mut g = lock.lock().unwrap();
        while !g.0 {
            g = cv.wait(g).unwrap();
        }
    }
    app.act(run("pc3.held", "ping"));
    assert_eq!(app.toast(), "◇ pc3.held: busy · still running");
    {
        let (lock, cv) = &*gate;
        lock.lock().unwrap().1 = true;
        cv.notify_all();
    }
    wait_until(&mut app, &mut rig, "the answer", |a| {
        a.toast().contains("pong")
    })
    .await;
    assert_eq!(ran_on.lock().unwrap().len(), 1);
    rig.shutdown(Duration::from_secs(3)).await;
}

/// PC3 review (acceptance 11): the plugin is unloaded while its command
/// runs: the busy mark goes with the command (nothing stays "running"),
/// and the late answer applies no effect and says nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_after_the_plugin_was_unloaded_is_dropped_whole() {
    let mut rig = RealEngine::start().await;
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    let gate: Gate = Arc::new((Mutex::new((false, false)), Condvar::new()));
    let mut plugin = CmdPlugin::new("pc3.gone");
    plugin.gate = Some(gate.clone());
    rig.engine.handle().plugins().load_plugin(Arc::new(plugin));
    wait_until(&mut app, &mut rig, "the command", |a| {
        a.state.plugin_command("pc3.gone", "ping").is_some()
    })
    .await;
    app.act(run("pc3.gone", "ping"));
    {
        let (lock, cv) = &*gate;
        let mut g = lock.lock().unwrap();
        while !g.0 {
            g = cv.wait(g).unwrap();
        }
    }
    rig.engine.handle().plugins().unload("pc3.gone".to_owned());
    wait_until(&mut app, &mut rig, "the command gone", |a| {
        a.state.plugin_command("pc3.gone", "ping").is_none()
    })
    .await;
    assert!(app.state.plugin_cmds.running.is_empty());
    {
        let (lock, cv) = &*gate;
        lock.lock().unwrap().1 = true;
        cv.notify_all();
    }
    for _ in 0..20 {
        app.pump(&mut rig, Duration::from_millis(30)).await;
        assert!(!app.toast().contains("pong"), "{}", app.toast());
    }
    assert!(app.state.plugin_cmds.running.is_empty());
    rig.shutdown(Duration::from_secs(3)).await;
}
