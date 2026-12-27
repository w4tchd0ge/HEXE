//! "Your setup" against a real engine: what `Enter` and `Esc` write (and
//! what they leave alone), that the engine's gate follows the card at
//! once, and the menus' row while active checks are off.

use std::time::Duration;

use crate::action::Action;
use crate::app::{AppState, Overlay};
use crate::menu::{Entry, Item, Menu};
use crate::setup::{Row, SetupCmd};
use crate::testkit::engine::RealEngine;
use crate::testkit::App;

/// The app on `dir`'s config, at the first start's card.
fn at_the_card(dir: &std::path::Path, rig: &RealEngine) -> App {
    let config = crate::config::load(dir).unwrap_or_else(|e| panic!("{e}"));
    let mut app = App::with_state(AppState::from_config(&config), 100, 30);
    app.attach(rig);
    app.state.start_walkthrough(true);
    app.settle();
    app.keys("enter");
    assert!(
        matches!(app.state.overlay, Some(Overlay::Setup(_))),
        "{}",
        app.screen()
    );
    // A held `Enter` does not answer the card (review 6): the same key
    // right away changes nothing.
    app.keys("enter");
    assert!(
        matches!(app.state.overlay, Some(Overlay::Setup(_))),
        "{}",
        app.screen()
    );
    app.tick(500);
    app
}

/// An app on `dir`'s config as HEXE starts it (a config that does not
/// load runs on its defaults), the engine attached, the first start begun.
fn started(dir: &std::path::Path, rig: &RealEngine) -> App {
    let config = crate::config::load_lenient(dir).unwrap_or_else(|e| panic!("{e}"));
    let mut app = App::with_state(AppState::from_config(&config), 100, 30);
    app.attach(rig);
    app.state.config_broken_at_start(&config);
    app.state.start_walkthrough(true);
    app.settle();
    app
}

/// Loads `dir` again, as the watcher does after the file changed.
fn reload(app: &mut App, dir: &std::path::Path) {
    let config = crate::config::load_lenient(dir).unwrap_or_else(|e| panic!("{e}"));
    let _ = app.state.config_loaded(&std::sync::Arc::new(config), true);
    app.settle();
}

fn write(dir: &std::path::Path, text: &str) {
    std::fs::write(dir.join(crate::config::CONFIG_FILE), text).unwrap_or_else(|e| panic!("{e}"));
}

fn read(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join(crate::config::CONFIG_FILE)).unwrap_or_default()
}

/// Pumps until `config.toml` in `dir` satisfies `done`.
async fn until(
    app: &mut App,
    rig: &mut RealEngine,
    dir: &std::path::Path,
    done: impl Fn(&str) -> bool,
) -> String {
    let file = dir.join(crate::config::CONFIG_FILE);
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        app.pump(rig, Duration::from_millis(200)).await;
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        if done(&text) {
            return text;
        }
        assert!(std::time::Instant::now() < deadline, "not written:\n{text}");
    }
}

/// `Enter` on the untouched card writes the two seen flags and
/// `active_checks = false`, nothing else, comments kept; the engine's gate
/// is off at once; the card is not due again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn enter_writes_only_what_changes_and_the_gate_follows() {
    let cfg = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let file = cfg.path().join(crate::config::CONFIG_FILE);
    std::fs::write(&file, "# mine\n[ui]\nkey_labels = \"physical\" # keep\n")
        .unwrap_or_else(|e| panic!("{e}"));
    let mut rig = RealEngine::start().await;
    let mut app = at_the_card(cfg.path(), &rig);
    // Nobody was asked yet: off from the moment the config is applied.
    assert!(!rig.engine.handle().active_checks());
    app.keys("enter");
    // At once, before the file is written.
    assert!(!rig.engine.handle().active_checks());
    let text = until(&mut app, &mut rig, cfg.path(), |t| {
        t.contains("setup_seen = true") && t.contains("active_checks = false")
    })
    .await;
    // The statement's acknowledgement is saved with the answer.
    assert!(text.contains("walkthrough_seen = true"), "{text}");
    assert!(text.contains("# mine") && text.contains("# keep"), "{text}");
    assert!(text.contains("terminal_seen = true"), "{text}");
    for untouched in ["eyecandy", "passive", "intrusive_checks", "theme", "accent"] {
        assert!(
            !text.contains(untouched),
            "{untouched} was written:\n{text}"
        );
    }
    let again = crate::config::load(cfg.path()).unwrap_or_else(|e| panic!("{e}"));
    assert!(again.warnings.is_empty(), "{:?}", again.warnings);
    assert!(!again.settings.scanner.active_checks);
    assert!(!AppState::from_config(&again).setup_step_due());
    rig.shutdown(Duration::from_secs(5)).await;
}

/// `Esc` applies the same safe defaults, whatever was ticked before, and
/// the card does not return.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn esc_writes_the_safe_defaults() {
    let cfg = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(cfg.path().join(crate::config::CONFIG_FILE), "")
        .unwrap_or_else(|e| panic!("{e}"));
    let mut rig = RealEngine::start().await;
    let mut app = at_the_card(cfg.path(), &rig);
    app.act(Action::Setup(SetupCmd::Toggle(Row::Active)));
    app.act(Action::Setup(SetupCmd::Toggle(Row::Intrusive)));
    app.act(Action::Setup(SetupCmd::Toggle(Row::EyeCandy)));
    app.keys("esc");
    assert!(!rig.engine.handle().active_checks());
    let text = until(&mut app, &mut rig, cfg.path(), |t| {
        t.contains("setup_seen = true") && t.contains("active_checks = false")
    })
    .await;
    assert!(
        !text.contains("intrusive") && !text.contains("eyecandy"),
        "{text}"
    );
    rig.shutdown(Duration::from_secs(5)).await;
}

/// A value that is already in the file is shown and left exactly as it
/// is; ticking a row writes that row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_is_in_the_file_is_shown_and_not_rewritten() {
    let cfg = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let file = cfg.path().join(crate::config::CONFIG_FILE);
    let original = "[scanner]\nactive_checks = true   # I scan\npassive = false\n";
    std::fs::write(&file, original).unwrap_or_else(|e| panic!("{e}"));
    let mut rig = RealEngine::start().await;
    let mut app = at_the_card(cfg.path(), &rig);
    match &app.state.overlay {
        Some(Overlay::Setup(c)) => {
            assert!(
                c.values.active,
                "the file's `true` is proposed, not `false`"
            );
            assert!(!c.values.passive);
        }
        other => panic!("{other:?}"),
    }
    app.keys("down down down down");
    assert!(
        app.screen().contains("is set in config.toml."),
        "{}",
        app.screen()
    );
    // Intrusive on, the rest as found.
    app.act(Action::Setup(SetupCmd::Toggle(Row::Intrusive)));
    app.keys("enter");
    assert!(rig.engine.handle().intrusive_checks(), "applied at once");
    let text = until(&mut app, &mut rig, cfg.path(), |t| {
        t.contains("setup_seen = true") && t.contains("intrusive_checks = true")
    })
    .await;
    assert!(
        text.contains("active_checks = true   # I scan\npassive = false\n"),
        "{text}"
    );
    rig.shutdown(Duration::from_secs(5)).await;
}

/// While active checks are off a checks menu says so, in place of "No
/// checks match", and its row opens the card.
#[test]
fn the_checks_menu_says_active_checks_are_off() {
    use crate::tools::quick_cast::{mark_active_off, ACTIVE_OFF_LABEL};
    let mut menu = Menu::new(vec![
        Entry::Item(Item::new(Action::Copy).label("Copy")),
        Entry::Item(Item::new(Action::Redraw).label("No checks match")),
    ]);
    mark_active_off(&mut menu);
    let labels: Vec<&str> = menu.entries().iter().map(Entry::label).collect();
    assert_eq!(labels, ["Copy", ACTIVE_OFF_LABEL]);
    let open = Action::Setup(SetupCmd::Open);
    let item = menu.item(&open).unwrap_or_else(|| panic!("no row"));
    assert_eq!(item.disabled, Some("Your setup turns them on"));
    assert!(item.explains, "activating it opens the card");
    // No such row: it is added at the end.
    let mut menu = Menu::new(vec![Entry::Item(Item::new(Action::Copy).label("Copy"))]);
    mark_active_off(&mut menu);
    assert_eq!(
        menu.entries().last().map(Entry::label),
        Some(ACTIVE_OFF_LABEL)
    );
}

/// Review 1: HEXE killed on the card (or the statement closed with `Esc`)
/// leaves nothing in the file that could be read as "an old setup, active
/// on": the next start asks again, and active checks are off meanwhile.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_first_start_cut_short_starts_over_with_active_off() {
    use crate::config::ActiveBasis;
    let cfg = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    write(cfg.path(), "# mine\n");
    let mut rig = RealEngine::start().await;

    // The statement closed with Esc: nothing recorded, nothing on.
    let mut app = started(cfg.path(), &rig);
    assert!(matches!(app.state.overlay, Some(Overlay::Walkthrough(_))));
    assert!(!rig.engine.handle().active_checks());
    app.keys("esc");
    app.pump(&mut rig, Duration::from_millis(400)).await;
    assert_eq!(read(cfg.path()), "# mine\n");
    assert!(!rig.engine.handle().active_checks());
    drop(app);

    // Acknowledged, then "killed" on the card: any write would have
    // landed by now, and there is none.
    let mut app = at_the_card(cfg.path(), &rig);
    assert!(!rig.engine.handle().active_checks());
    // Review 5: the counts on the card are the engine's, never zero.
    match &app.state.overlay {
        Some(Overlay::Setup(c)) => {
            let n = c.facts.count(crate::engine::CheckClass::Active);
            assert!(n.is_some_and(|n| n > 0), "{n:?}");
        }
        other => panic!("{other:?}"),
    }
    app.pump(&mut rig, Duration::from_millis(600)).await;
    assert_eq!(read(cfg.path()), "# mine\n", "nothing before the answer");
    // A reload while the card is open (any file change) turns nothing on.
    reload(&mut app, cfg.path());
    assert!(!rig.engine.handle().active_checks());
    drop(app);
    let again = crate::config::load(cfg.path()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        again.active_checks_basis(),
        (false, ActiveBasis::Unanswered)
    );

    // The next start: the statement again, the card again, still off.
    let mut app = at_the_card(cfg.path(), &rig);
    assert!(!rig.engine.handle().active_checks());
    // Answered with active on: all of it in the file, in one edit.
    app.act(Action::Setup(SetupCmd::Toggle(Row::Active)));
    app.keys("enter");
    assert!(
        rig.engine.handle().active_checks(),
        "the answer applies at once"
    );
    let text = until(&mut app, &mut rig, cfg.path(), |t| {
        t.contains("setup_seen = true")
    })
    .await;
    assert!(text.contains("walkthrough_seen = true"), "{text}");
    assert!(
        text.contains("active_checks = true"),
        "an answer is always written:\n{text}"
    );
    let done = crate::config::load(cfg.path()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(done.active_checks_basis(), (true, ActiveBasis::File));
    rig.shutdown(Duration::from_secs(5)).await;
}

/// The other side of reviews 1 to 3: a setup that worked before the key
/// existed keeps active checks on, sees no card, and stays on over
/// reloads.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_update_with_a_working_config_keeps_active_on() {
    use crate::config::ActiveBasis;
    for text in [
        "[startup]\nwalkthrough_seen = true\n",
        "[startup]\nwalkthrough_seen = true\nterminal_seen = true\n[ui]\neyecandy = false\n",
    ] {
        let cfg = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        write(cfg.path(), text);
        let config = crate::config::load(cfg.path()).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(config.active_checks_basis(), (true, ActiveBasis::Existing));
        let mut rig = RealEngine::start().await;
        let mut app = started(cfg.path(), &rig);
        assert!(app.state.overlay.is_none(), "{}", app.screen());
        assert!(rig.engine.handle().active_checks(), "{text}");
        reload(&mut app, cfg.path());
        assert!(rig.engine.handle().active_checks(), "{text}");
        app.pump(&mut rig, Duration::from_millis(300)).await;
        assert_eq!(read(cfg.path()), text, "nothing is written for them");
        rig.shutdown(Duration::from_secs(5)).await;
    }
    // The engine is started with the same answer (before the app applies it).
    let cfg = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    write(cfg.path(), "");
    let new = crate::config::load(cfg.path()).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(new.active_checks_basis(), (false, ActiveBasis::Unanswered));
}

/// Review 2: a `config.toml` that does not load runs on defaults, and the
/// default must not read as "on": a saved `false` stays off, so does an
/// old setup's missing key, and the notice says it. Off until the file
/// names the key again (or the card is answered).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_config_that_does_not_load_keeps_active_off_and_says_so() {
    use crate::config::ActiveBasis;
    for good in [
        "[startup]\nwalkthrough_seen = true\nsetup_seen = true\n[scanner]\nactive_checks = false\n",
        "[startup]\nwalkthrough_seen = true\n",
    ] {
        let cfg = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        write(cfg.path(), &format!("{good}[oops\n"));
        let config = crate::config::load_lenient(cfg.path()).unwrap_or_else(|e| panic!("{e}"));
        assert!(config.config_file_broken());
        assert!(config.settings.scanner.active_checks, "the default is on");
        assert_eq!(config.active_checks_basis(), (false, ActiveBasis::Broken));
        // Off as soon as the app applies the config to the engine.
        let rig = RealEngine::start().await;
        let mut app = started(cfg.path(), &rig);
        assert!(!rig.engine.handle().active_checks(), "{good}");
        assert!(
            app.screen()
                .contains("Active checks are off for this session"),
            "{}",
            app.screen()
        );
        app.keys("esc");
        // Repaired, the key not named: what it said meanwhile is unknown.
        write(
            cfg.path(),
            "[startup]\nwalkthrough_seen = true\nsetup_seen = true\n",
        );
        reload(&mut app, cfg.path());
        assert!(!rig.engine.handle().active_checks(), "{good}");
        // The file names it: that is a clear word.
        write(
            cfg.path(),
            "[startup]\nwalkthrough_seen = true\nsetup_seen = true\n[scanner]\nactive_checks = true\n",
        );
        reload(&mut app, cfg.path());
        assert!(rig.engine.handle().active_checks(), "{good}");
        rig.shutdown(Duration::from_secs(5)).await;
    }
}

/// Review 3: the save fails (a read-only config directory): the choice
/// holds for the session over every reload, the user is told, and the
/// file's own word wins again once it says something new.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_save_keeps_the_choice_over_the_next_reload() {
    use std::os::unix::fs::PermissionsExt;
    let cfg = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let existing = "[startup]\nwalkthrough_seen = true\n";
    write(cfg.path(), existing);
    let mut rig = RealEngine::start().await;
    let mut app = started(cfg.path(), &rig);
    assert!(rig.engine.handle().active_checks());
    app.state.open_setup(false);
    app.tick(500);
    app.act(Action::Setup(SetupCmd::Toggle(Row::Active)));
    // Neither the directory nor the file can be written.
    let file = cfg.path().join(crate::config::CONFIG_FILE);
    let mode = |m: u32| {
        std::fs::set_permissions(cfg.path(), std::fs::Permissions::from_mode(m))
            .unwrap_or_else(|e| panic!("{e}"));
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(m & 0o666))
            .unwrap_or_else(|e| panic!("{e}"));
    };
    mode(0o555);
    app.keys("enter");
    assert!(!rig.engine.handle().active_checks(), "applied at once");
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while !app.toast().contains("Setup not saved") {
        app.pump(&mut rig, Duration::from_millis(200)).await;
        assert!(std::time::Instant::now() < deadline, "{}", app.screen());
    }
    assert!(
        app.toast().contains("holds until you quit"),
        "{}",
        app.toast()
    );
    mode(0o755);
    assert_eq!(read(cfg.path()), existing, "nothing was written");
    // The reload that used to turn active checks back on.
    reload(&mut app, cfg.path());
    assert!(!rig.engine.handle().active_checks(), "the choice holds");
    // Something else in the file changes: still the user's choice.
    write(cfg.path(), &format!("{existing}[ui]\neyecandy = false\n"));
    reload(&mut app, cfg.path());
    assert!(!rig.engine.handle().active_checks());
    // The file says something new about the key: the newer word wins.
    write(
        cfg.path(),
        &format!("{existing}[scanner]\nactive_checks = true\n"),
    );
    reload(&mut app, cfg.path());
    assert!(rig.engine.handle().active_checks());
    rig.shutdown(Duration::from_secs(5)).await;
}

/// PROJECT-1: `config.toml` turns active checks off while the card is open;
/// the user changes only the passive row. `Use` writes that row and leaves the
/// newer value alone, in the file and in the engine, also when the card
/// waited under "Your terminal" during the reload.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn use_does_not_write_an_untouched_row_over_a_newer_file() {
    let seen = "[startup]\nwalkthrough_seen = true\nsetup_seen = true\nterminal_seen = true\n";
    for parked in [false, true] {
        let cfg = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        write(
            cfg.path(),
            &format!("{seen}[scanner]\nactive_checks = true\n"),
        );
        let mut rig = RealEngine::start().await;
        let mut app = started(cfg.path(), &rig);
        app.state.open_setup(false);
        app.tick(500);
        if parked {
            app.act(Action::Setup(SetupCmd::Toggle(Row::Terminal)));
            assert!(!matches!(app.state.overlay, Some(Overlay::Setup(_))));
        }
        write(
            cfg.path(),
            &format!("{seen}[scanner]\nactive_checks = false # newer\n"),
        );
        reload(&mut app, cfg.path());
        assert!(!rig.engine.handle().active_checks());
        if parked {
            app.keys("esc");
        }
        match &app.state.overlay {
            Some(Overlay::Setup(c)) => assert!(!c.values.active, "the row follows the file"),
            other => panic!("{other:?}"),
        }
        app.act(Action::Setup(SetupCmd::Toggle(Row::Passive)));
        app.act(Action::Setup(SetupCmd::Use));
        let text = until(&mut app, &mut rig, cfg.path(), |t| {
            t.contains("passive = false")
        })
        .await;
        assert!(text.contains("active_checks = false # newer"), "{text}");
        assert!(!rig.engine.handle().active_checks());
        rig.shutdown(Duration::from_secs(5)).await;
    }
}
