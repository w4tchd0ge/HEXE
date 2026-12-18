//! U7: the lens shell is the default. The app built from a config that
//! names no shell (a fresh config directory, an empty file) draws lens, and
//! everything a new user meets first works there: the first-start flow in
//! its order (statement → Your terminal → the tutorial question → the
//! certificate steps) at 80×24 and 60×16, the too-small state, the
//! navigation menu, the palette and help naming the lenses, and the
//! tutorial starting in the example project.

use crate::action::Action;
use crate::app::{AppState, Overlay};
use crate::testkit::App;
use crate::tutorial::{Card, CardKind, TutorialCmd};

/// The app on a fresh config directory (`text` as `config.toml`, `None`:
/// no file at all), with a neutral environment so the snapshots do not
/// depend on the machine.
fn fresh(w: u16, h: u16, text: Option<&str>) -> (App, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    if let Some(t) = text {
        std::fs::write(dir.path().join(crate::config::CONFIG_FILE), t)
            .unwrap_or_else(|e| panic!("{e}"));
    }
    let config = crate::config::load(dir.path()).unwrap_or_else(|e| panic!("{e}"));
    let mut state = AppState::from_config(&config);
    state.theme_inputs.env = crate::theme::detect::TermEnv::default();
    state.terminal.env = crate::terminal::profile::Snapshot::from_lookup(|_| None);
    let _ = state.rebuild_theme();
    state.tutorial_load(Some(dir.path().join("state").join("tutorial.toml")));
    (App::with_state(state, w, h), dir)
}

fn overlay_kind(app: &App) -> &'static str {
    match &app.state.overlay {
        Some(Overlay::Walkthrough(_)) => "walkthrough",
        Some(Overlay::Terminal(_)) => "terminal",
        Some(Overlay::Colours(_)) => "colours",
        Some(Overlay::Tutorial(Card {
            kind: CardKind::Question,
            ..
        })) => "question",
        Some(_) => "other",
        None => "none",
    }
}

#[test]
fn a_fresh_config_dir_and_an_empty_file_draw_the_lens_shell() {
    for text in [None, Some(""), Some("[ui]\n")] {
        let (app, _dir) = fresh(80, 24, text);
        assert_eq!(app.state.theme.shell, crate::shell::Shell::Lens, "{text:?}");
        let screen = app.screen();
        assert!(!screen.contains('┏'), "no frames:\n{screen}");
        assert!(screen.contains("Traffic"), "the lens chip:\n{screen}");
    }
}

/// ST0: an old config naming the removed classic shell still loads, with
/// no warning; hexe draws lens and says so once, at start.
#[test]
fn an_old_classic_config_loads_draws_lens_and_says_so_once() {
    let (mut app, _dir) = fresh(80, 24, Some("[ui]\nshell = \"classic\"\n"));
    let config = app.state.config.clone().expect("a config");
    assert!(config.warnings.is_empty(), "{:?}", config.warnings);
    assert!(config.broken.is_empty(), "{:?}", config.broken);
    assert_eq!(app.state.theme.shell, crate::shell::Shell::Lens);
    let screen = app.screen();
    assert!(!screen.contains('┏'), "no frames:\n{screen}");
    assert!(screen.contains("Traffic"), "the lens chip:\n{screen}");
    let shown = app.toasts_shown();
    app.state.classic_shell_notice(&config);
    assert_eq!(app.toast(), crate::shell::CLASSIC_REMOVED_NOTICE);
    assert_eq!(app.toasts_shown(), shown + 1);
    // Once per run: a second call (or a hot reload) says nothing more.
    app.state.toast = None;
    app.state.classic_shell_notice(&config);
    assert_eq!(app.toasts_shown(), shown + 1);
    // A config naming lens, or none, gets no notice.
    for text in [Some("[ui]\nshell = \"lens\"\n"), None] {
        let (mut app, _dir) = fresh(80, 24, text);
        let config = app.state.config.clone().expect("a config");
        let shown = app.toasts_shown();
        app.state.classic_shell_notice(&config);
        assert_eq!(app.toasts_shown(), shown, "{text:?}");
    }
}

#[test]
fn the_first_start_flows_in_order_under_the_default_at_80x24_and_60x16() {
    for (w, h) in [(80, 24), (60, 16)] {
        let (mut app, _dir) = fresh(w, h, None);
        app.state.start_walkthrough(true);
        app.settle();
        assert_eq!(overlay_kind(&app), "walkthrough");
        let screen = app.screen();
        assert!(screen.contains("Authorized use"), "{screen}");
        insta::assert_snapshot!(format!("u7_first_start_statement_{w}x{h}"), screen);
        app.keys("enter");
        assert_eq!(overlay_kind(&app), "terminal", "{}", app.screen());
        insta::assert_snapshot!(format!("u7_first_start_terminal_{w}x{h}"), app.screen());
        app.keys("esc");
        assert_eq!(overlay_kind(&app), "colours", "{}", app.screen());
        insta::assert_snapshot!(format!("u7_first_start_colours_{w}x{h}"), app.screen());
        app.keys("esc");
        assert_eq!(overlay_kind(&app), "question", "{}", app.screen());
        insta::assert_snapshot!(format!("u7_first_start_question_{w}x{h}"), app.screen());
        // Live tips only: the certificate steps follow.
        app.keys("down enter");
        assert_eq!(overlay_kind(&app), "walkthrough", "{}", app.screen());
        insta::assert_snapshot!(format!("u7_first_start_certificate_{w}x{h}"), app.screen());
    }
}

#[test]
fn the_too_small_state_under_the_default() {
    let (app, _dir) = fresh(59, 16, None);
    let screen = app.screen();
    assert!(screen.contains("Terminal too small"), "{screen}");
    insta::assert_snapshot!("u7_too_small_59x16", screen);
}

#[test]
fn the_navigation_menu_palette_and_help_name_the_lenses() {
    let (mut app, _dir) = fresh(120, 40, None);
    app.act(Action::Shell(crate::shell::quick_menu::ShellCmd::GoMenu));
    let screen = app.screen();
    for lens in ["Traffic", "Held", "Map", "Findings", "Signals", "Jobs"] {
        assert!(screen.contains(lens), "{lens}:\n{screen}");
    }
    app.keys("esc");
    app.act(Action::CommandPalette);
    app.type_text("go to traffic");
    let screen = app.screen();
    assert!(screen.contains("Go to Traffic"), "{screen}");
    app.keys("esc");
    app.act(Action::Help);
    app.type_text("Go to Signals");
    let screen = app.screen();
    assert!(screen.contains("Go to Signals"), "{screen}");
}

#[test]
fn the_tutorial_starts_by_default_in_the_example_project() {
    let (mut app, _dir) = fresh(80, 24, None);
    app.state.start_example(None, false);
    app.act(Action::Tutorial(TutorialCmd::Start));
    assert!(app.state.tutorial.running(), "{}", app.screen());
    assert!(!app.toast().contains("lens shell only"), "{}", app.toast());
}
