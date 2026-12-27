//! "Your setup" through the real input path (keyboard and mouse): the
//! first-start order, the snapshots at 80×24, 100×30, 120×40 and 60×16
//! (colour, 16 colours, none), every state, whole words at every width,
//! the hand-over to "Your terminal" and "Your colours", and what an
//! existing user sees.

use super::*;
use crate::app::Overlay;
use crate::setup::SetupCard;
use crate::testkit::App;
use crate::theme::Depth;

/// A config that only fixes the depth, so the colours are exact.
const TRUECOLOR: &str = "[ui]\ncolor = \"truecolor\"\n";
/// What a config from before the card has: the statement acknowledged.
const EXISTING: &str = "[startup]\nwalkthrough_seen = true\n";

/// The checks HEXE ships, as the engine's catalogue lists them: the
/// counts on the card are these, never numbers written into a test.
pub(crate) fn builtin_catalog() -> Vec<CatalogEntry> {
    use hexe_core::scanner::passive::PassiveRunner;
    let mut out: Vec<CatalogEntry> = hexe_core::scanner::load_builtin_checks()
        .unwrap_or_else(|e| panic!("{e}"))
        .iter()
        .filter(|c| !c.is_disabled())
        .map(|c| CatalogEntry {
            id: c.id().to_owned(),
            name: c.name().to_owned(),
            class: if c.is_intrusive() {
                CheckClass::Intrusive
            } else {
                CheckClass::Active
            },
            severity: Some(c.severity()),
            max_requests: Some(c.run_config().max_requests),
            builtin: true,
        })
        .collect();
    let passive = PassiveRunner::builtin().unwrap_or_else(|e| panic!("{e}"));
    out.extend(passive.checks().iter().map(|c| CatalogEntry {
        id: c.id().to_owned(),
        name: c.name().to_owned(),
        class: CheckClass::Passive,
        severity: Some(c.severity()),
        max_requests: None,
        builtin: true,
    }));
    out.extend(
        passive
            .native_checks()
            .into_iter()
            .map(|(id, name)| CatalogEntry {
                id,
                name,
                class: CheckClass::Passive,
                severity: None,
                max_requests: None,
                builtin: true,
            }),
    );
    out
}

fn count(class: CheckClass) -> usize {
    builtin_catalog()
        .iter()
        .filter(|e| e.class == class)
        .count()
}

/// The lens app on a real config directory holding `text`, drawn.
fn app_with(w: u16, h: u16, text: &str) -> (App, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(dir.path().join(crate::config::CONFIG_FILE), text)
        .unwrap_or_else(|e| panic!("{e}"));
    let config = crate::config::load(dir.path()).unwrap_or_else(|e| panic!("{e}"));
    let mut app = App::sized(w, h);
    let _ = app.state.config_loaded(&std::sync::Arc::new(config), true);
    app.lens();
    app.settle();
    (app, dir)
}

fn card(app: &App) -> &SetupCard {
    match &app.state.overlay {
        Some(Overlay::Setup(c)) => c,
        other => panic!("no setup card: {other:?}"),
    }
}

fn card_mut(app: &mut App) -> &mut SetupCard {
    match &mut app.state.overlay {
        Some(Overlay::Setup(c)) => c,
        other => panic!("no setup card: {other:?}"),
    }
}

/// The first start up to the card (the statement acknowledged), with the
/// shipped checks as its list.
fn first_start_with(w: u16, h: u16, text: &str) -> (App, tempfile::TempDir) {
    let (mut app, dir) = app_with(w, h, text);
    app.state.start_walkthrough(true);
    app.settle();
    app.keys("enter");
    card_mut(&mut app).facts.catalog = Some(builtin_catalog());
    app.state.dirty = true;
    app.settle();
    // Past the moment a held `Enter` is ignored (review 6).
    app.tick(500);
    (app, dir)
}

fn first_start(w: u16, h: u16) -> (App, tempfile::TempDir) {
    first_start_with(w, h, TRUECOLOR)
}

/// The cell of the first `needle` on screen.
fn find(app: &App, needle: &str) -> (u16, u16) {
    for (y, line) in app.screen().lines().enumerate() {
        if let Some(at) = line.find(needle) {
            let x = line.get(..at).map_or(0, |s| s.chars().count());
            return (u16::try_from(x).unwrap_or(0), u16::try_from(y).unwrap_or(0));
        }
    }
    panic!("`{needle}` is not on screen:\n{}", app.screen());
}

#[cfg(target_os = "linux")]
#[test]
fn snapshots_at_every_size_in_colour_16_and_none() {
    for (w, h) in [(80, 24), (100, 30), (120, 40), (60, 16)] {
        let (mut app, _dir) = first_start(w, h);
        insta::assert_snapshot!(format!("setup_{w}x{h}"), app.screen());
        // The scanner rows: the sentence first, then the list.
        app.keys("down down down down");
        insta::assert_snapshot!(format!("setup_active_{w}x{h}"), app.screen());
    }
    let (mut app, _dir) = first_start(80, 24);
    app.keys("down down down down");
    for (tag, depth) in [("16", Depth::C16), ("none", Depth::None)] {
        insta::assert_snapshot!(
            format!("setup_active_80x24_styled_{tag}"),
            app.styled_at(depth)
        );
    }
    insta::assert_snapshot!("setup_active_80x24_styled", app.styled());
}

#[cfg(target_os = "linux")]
#[test]
fn snapshots_of_the_states() {
    // Eye candy: the preview.
    let (mut app, _dir) = first_start(80, 24);
    app.keys("down down");
    insta::assert_snapshot!("setup_eyecandy_80x24", app.screen());
    app.keys("space");
    insta::assert_snapshot!("setup_eyecandy_off_80x24", app.screen());
    // Held off, and values that are already in the file.
    let (mut app, _dir) = first_start_with(
        80,
        24,
        "[ui]\ncolor = \"truecolor\"\nreduced_motion = true\nterminal = \"wezterm\"\n\
         [scanner]\npassive = false\n",
    );
    insta::assert_snapshot!("setup_from_file_80x24", app.screen());
    app.keys("down down");
    insta::assert_snapshot!("setup_eyecandy_held_80x24", app.screen());
    app.keys("down");
    insta::assert_snapshot!("setup_passive_from_file_80x24", app.screen());
    // Everything on: the intrusive sentence warns.
    let (mut app, _dir) = first_start(80, 24);
    app.keys("down down down down space down space");
    insta::assert_snapshot!("setup_intrusive_on_80x24", app.styled());
    // The list focused, then filtered, then with no match.
    app.keys("up tab down down");
    insta::assert_snapshot!("setup_checks_focused_80x24", app.screen());
    app.keys("/");
    app.type_text("redirect");
    insta::assert_snapshot!("setup_checks_filtered_80x24", app.screen());
    app.type_text("zzz");
    insta::assert_snapshot!("setup_checks_no_match_80x24", app.screen());
    // The checks still loading.
    let (mut app, _dir) = first_start(80, 24);
    card_mut(&mut app).facts.catalog = None;
    app.keys("down down down");
    insta::assert_snapshot!("setup_loading_80x24", app.screen());
    // Reopened later.
    // A setup from before the card: active checks are on, as they were.
    let (mut app, _dir) = app_with(100, 30, &format!("{TRUECOLOR}{EXISTING}"));
    app.act(Action::Setup(SetupCmd::Open));
    card_mut(&mut app).facts.catalog = Some(builtin_catalog());
    app.state.dirty = true;
    app.settle();
    insta::assert_snapshot!("setup_reopened_100x30", app.screen());
    // 60×16: one pane at a time.
    let (mut app, _dir) = first_start(60, 16);
    app.keys("down down down down tab");
    insta::assert_snapshot!("setup_60x16_flipped", app.screen());
}

#[test]
fn it_follows_the_statement_and_stands_in_for_terminal_and_colours() {
    let (mut app, _dir) = first_start(80, 24);
    let c = card(&app);
    assert!(c.first_start);
    assert!(c.resume.is_some(), "the walkthrough waits under it");
    let screen = app.screen();
    assert!(screen.contains("Your setup"), "{screen}");
    assert!(screen.contains("Setup │ first start"), "{screen}");
    // Every row with its default; nothing that sends is on.
    for row in [
        "Terminal",
        "Colours    auto (dark)",
        "Eye candy  [x] on",
        "Passive    [x] on",
        "Active     [ ] off",
        "Intrusive  [ ] off",
    ] {
        assert!(screen.contains(row), "{row}\n{screen}");
    }
    // The line that is always there carries the catalogue's counts.
    let line = format!(
        "{} passive checks on · {} active off · {} intrusive off.",
        count(CheckClass::Passive),
        count(CheckClass::Active),
        count(CheckClass::Intrusive)
    );
    assert!(screen.contains(&line), "{line}\n{screen}");
    assert!(screen.contains("sends nothing"), "{screen}");
    // Keys from the live keymap in the border.
    assert!(screen.contains("Enter use these"), "{screen}");
    assert!(screen.contains("Esc keep defaults"), "{screen}");
    // Enter: the tutorial question comes next; neither "Your terminal"
    // nor "Your colours" opens by itself.
    app.keys("enter");
    assert!(
        matches!(app.state.overlay, Some(Overlay::Tutorial(_))),
        "{}",
        app.screen()
    );
    assert!(app.state.setup_seen && app.state.terminal_seen);
    // The toast waits until no dialog covers the status line.
    assert_eq!(app.toast(), "");
    app.state.overlay = None;
    assert!(app.state.next_deadline().is_some(), "the loop wakes for it");
    app.state.tick(std::time::Instant::now());
    assert_eq!(app.toast(), crate::app::SETUP_SAVED_TOAST);
}

#[test]
fn esc_keeps_the_safe_defaults_and_says_where_the_card_is() {
    let (mut app, _dir) = first_start(80, 24);
    // Changes made before `Esc` are dropped.
    app.keys("down down space esc");
    assert!(
        matches!(app.state.overlay, Some(Overlay::Tutorial(_))),
        "{}",
        app.screen()
    );
    assert!(app.state.setup_seen, "it is not shown again");
    // Said once the question is answered, where it can be read.
    assert_eq!(app.toast(), "");
    let question = app.state.overlay.take();
    app.state.tick(std::time::Instant::now());
    assert_eq!(app.toast(), crate::app::SETUP_DEFAULTS_TOAST);
    assert!(app.toast().contains("palette"), "{}", app.toast());
    app.state.overlay = question;
    assert!(app.state.eyecandy.configured() == crate::eyecandy::from_config());
    // A second acknowledgement (the walkthrough reopened) asks nothing.
    app.keys("esc");
    app.state.open_walkthrough();
    app.settle();
    app.keys("enter");
    assert!(
        !matches!(
            app.state.overlay,
            Some(Overlay::Setup(_) | Overlay::Terminal(_) | Overlay::Colours(_))
        ),
        "{}",
        app.screen()
    );
}

/// Review 7: `Esc` says "safe defaults" only when that is what was kept.
/// A file that has active checks on keeps them, and the toast says so.
#[test]
fn esc_says_what_is_true_when_the_file_has_active_on() {
    let text = format!("{TRUECOLOR}[scanner]\nactive_checks = true\n");
    let (mut app, _dir) = first_start_with(80, 24, &text);
    assert!(card(&app).values.active, "the file's value is proposed");
    app.keys("esc");
    app.state.overlay = None;
    app.state.tick(std::time::Instant::now());
    assert_eq!(app.toast(), crate::app::SETUP_KEPT_TOAST);
    assert!(!app.toast().contains("Safe"), "{}", app.toast());
}

/// Review 6 at the app: `Enter` held from the statement does not answer
/// the card; a moment later it does.
#[test]
fn a_held_enter_does_not_run_through_the_card() {
    let (mut app, _dir) = app_with(80, 24, TRUECOLOR);
    app.state.start_walkthrough(true);
    app.settle();
    app.keys("enter enter enter");
    assert!(
        matches!(app.state.overlay, Some(Overlay::Setup(_))),
        "{}",
        app.screen()
    );
    assert!(!app.state.setup_seen);
    app.tick(500);
    app.keys("enter");
    assert!(app.state.setup_seen);
}

#[test]
fn the_scanner_rows_say_what_they_mean_before_the_list() {
    let (mut app, _dir) = first_start(100, 30);
    app.keys("down down down");
    let screen = app.screen();
    // Passive checks run by themselves; the card must not say otherwise.
    assert!(screen.contains("Run by themselves on proxied"), "{screen}");
    assert!(screen.contains("They send nothing."), "{screen}");
    assert!(
        !screen.contains("You start every check yourself"),
        "{screen}"
    );
    let title = format!("Passive checks · {} · on", count(CheckClass::Passive));
    assert!(screen.contains(&title), "{title}\n{screen}");
    app.keys("down");
    let screen = app.screen();
    assert!(
        screen.contains("Send test requests to the target."),
        "{screen}"
    );
    assert!(
        screen.contains("Off: HEXE offers none and starts none"),
        "{screen}"
    );
    let at = |s: &str| find(&app, s).1;
    assert!(
        at("Send test requests") < at("filter the"),
        "the sentence comes before the list\n{screen}"
    );
    app.keys("down");
    let screen = app.screen();
    assert!(screen.contains("can leave a mark"), "{screen}");
    assert!(screen.contains("Needs active checks on."), "{screen}");
}

#[test]
fn the_mouse_does_what_the_keys_do() {
    let (mut app, _dir) = first_start(100, 30);
    // A click on a row's name focuses it; on its value changes it.
    let (x, y) = find(&app, "Passive ");
    app.click(x, y);
    assert_eq!(card(&app).row, Row::Passive);
    assert!(card(&app).values.passive);
    let (x, y) = find(&app, "[ ] off");
    app.click(x + 1, y);
    assert_eq!(card(&app).row, Row::Active);
    assert!(card(&app).values.active);
    // A double click on a name changes it too.
    let (x, y) = find(&app, "Eye candy");
    app.dbl(x, y);
    assert!(!card(&app).values.eyecandy);
    // A check, the filter line, the wheel.
    let (x, y) = find(&app, "Active ");
    app.click(x, y);
    let (x, y) = find(&app, "filter the");
    app.click(x, y);
    assert_eq!(card(&app).focus, Focus::Filter);
    app.type_text("header");
    assert!(card(&app).checks().len() < count(CheckClass::Active));
    app.keys("esc esc");
    let (x, y) = find(&app, "HIGH");
    app.click(x + 8, y + 2);
    assert_eq!(card(&app).focus, Focus::Checks);
    assert_eq!(card(&app).check, 2);
    app.wheel(x + 8, y, 1);
    assert!(card(&app).check > 2);
    // A click outside does nothing; the button fires on release.
    app.click(0, 0);
    assert!(matches!(app.state.overlay, Some(Overlay::Setup(_))));
    let (x, y) = find(&app, "[ Use these ]");
    app.click(x + 2, y);
    assert!(
        matches!(app.state.overlay, Some(Overlay::Tutorial(_))),
        "{}",
        app.screen()
    );
}

#[test]
fn terminal_and_colours_open_from_their_rows_and_come_back() {
    let (mut app, _dir) = first_start(80, 24);
    app.keys("space");
    match &app.state.overlay {
        Some(Overlay::Terminal(t)) => assert!(!t.first_start),
        other => panic!("{other:?}"),
    }
    app.keys("esc");
    assert_eq!(card(&app).row, Row::Terminal, "{}", app.screen());
    assert!(card(&app).resume.is_some(), "the walkthrough still waits");
    app.keys("down space");
    assert!(matches!(app.state.overlay, Some(Overlay::Colours(_))));
    // A palette picked there shows on the row.
    app.keys("down down down enter");
    let screen = app.screen();
    assert!(screen.contains("Colours    Nightshade"), "{screen}");
    // The first start goes on from the card.
    app.keys("enter");
    assert!(matches!(app.state.overlay, Some(Overlay::Tutorial(_))));
}

#[test]
fn what_holds_eye_candy_off_is_said() {
    for (text, why) in [
        (
            "[ui]\nreduced_motion = true\n",
            "reduced motion is set ([ui] reduced_motion)",
        ),
        ("[ui]\ncolor = \"none\"\n", "colour is off ([ui] color)"),
    ] {
        let (mut app, _dir) = first_start_with(100, 30, text);
        app.keys("down down");
        let screen = app.screen();
        assert!(
            screen.contains(&format!("! Off here: {why}.")),
            "{why}\n{screen}"
        );
        assert!(screen.contains("Eye candy  [ ] off"), "{screen}");
        assert!(!screen.contains("Preview"), "{screen}");
        // Space cannot tick it.
        app.keys("space");
        assert!(card(&app).values.eyecandy);
    }
    // A reduced-motion variable is named.
    let (mut app, _dir) = first_start(100, 30);
    app.state.eyecandy.set_env_reduced(true);
    app.state.setup_refresh_for_test();
    app.keys("down down");
    assert!(
        app.screen().contains("reduced motion is set ("),
        "{}",
        app.screen()
    );
}

#[test]
fn the_preview_plays_while_eye_candy_is_on() {
    crate::eyecandy::with_config_effects(|| {
        let (mut app, _dir) = first_start(100, 30);
        app.keys("down down");
        assert!(app
            .screen()
            .contains("a new row arrives like the first one"));
        assert!(
            app.state
                .eyecandy
                .live()
                .iter()
                .any(|l| l.kind == crate::eyecandy::Kind::NewRow),
            "arriving on the row plays the preview"
        );
        app.keys("space");
        assert!(app.state.eyecandy.live().is_empty(), "off: nothing moves");
        assert!(app.screen().contains("a new row just appears"));
        app.keys("space");
        assert!(!app.state.eyecandy.live().is_empty(), "on again: it plays");
        // A click on the sample row plays it again.
        app.tick(1000);
        let (x, y) = find(&app, "/api/v1/cart");
        app.click(x, y);
        assert!(!app.state.eyecandy.live().is_empty());
    });
}

/// No line of the card is cut inside a word at any width from 60 to 200.
#[test]
fn no_word_is_cut_at_any_width() {
    for w in (60..=200)
        .step_by(13)
        .chain([60, 61, 75, 76, 79, 80, 81, 96, 200])
    {
        for h in [16, 24, 40] {
            let (mut app, _dir) = first_start(w, h);
            for script in ["", "down down", "down", "down down", "tab"] {
                app.keys(script);
                let screen = app.screen();
                for line in screen.lines().filter(|l| l.starts_with(['┃', '┗'])) {
                    let mut prev = ' ';
                    for c in line.chars() {
                        assert!(
                            !(c == '┃' && prev.is_alphanumeric()),
                            "{w}x{h} `{script}`: a word runs into the frame\n{screen}"
                        );
                        prev = c;
                    }
                }
                // The line that is always there, and the way out.
                assert!(
                    screen.contains("Passive on") || screen.contains("passive checks on"),
                    "{w}x{h} `{script}`\n{screen}"
                );
                assert!(screen.contains("[ Use these ]"), "{w}x{h}\n{screen}");
            }
        }
    }
}

#[test]
fn an_existing_user_gets_one_toast_and_never_the_card() {
    let (mut app, dir) = app_with(80, 24, "[startup]\nwalkthrough_seen = true\n");
    app.state.start_walkthrough(true);
    // Nowhere to remember it: it would come at every start, so it does not.
    app.state.setup_hint_at_start();
    assert_eq!(app.toasts_shown(), 0);
    let progress = dir.path().join("tutorial.toml");
    app.state.tutorial.path = Some(progress.clone());
    // Another start toast shows ("Saved project …"): it waits for the
    // next start instead of covering it.
    app.state
        .toast("Saved project kept", crate::toast::ToastLevel::Info);
    app.state.setup_hint_at_start();
    assert_eq!(app.toast(), "Saved project kept");
    assert!(!app.state.tutorial.progress.setup_hint);
    app.state.toast = None;
    app.state.setup_hint_at_start();
    app.settle();
    assert!(app.state.overlay.is_none(), "{}", app.screen());
    assert_eq!(app.toast(), crate::app::SETUP_NEW_TOAST);
    assert!(app.state.tutorial.progress.setup_hint);
    // Remembered in the progress file, with or without a tutorial running.
    if let Some(done) = app.state.tutorial.writer.finish() {
        done.join().unwrap_or_else(|_| panic!("writer"));
    }
    let text = std::fs::read_to_string(&progress).unwrap_or_default();
    assert!(text.contains("setup_hint = true"), "{text}");
    // Once: the next start says nothing.
    let shown = app.toasts_shown();
    app.state.setup_hint_at_start();
    app.settle();
    assert_eq!(app.toasts_shown(), shown);
    // Nothing for a new user (the card itself comes), nor once it was seen.
    for text in [
        "",
        "[startup]\nwalkthrough_seen = true\nsetup_seen = true\n",
    ] {
        let (mut app, dir) = app_with(80, 24, text);
        app.state.tutorial.path = Some(dir.path().join("tutorial.toml"));
        app.state.setup_hint_at_start();
        app.settle();
        assert_eq!(app.toasts_shown(), 0, "{text}");
    }
    // Their settings are theirs: active checks stay on (the key is absent).
    let (app, _dir) = app_with(80, 24, "[startup]\nwalkthrough_seen = true\n");
    let scanner = &app
        .state
        .config
        .as_ref()
        .unwrap_or_else(|| panic!("config"))
        .settings
        .scanner;
    assert!(scanner.active_checks && scanner.passive && !scanner.intrusive_checks);
}

#[test]
fn it_is_in_the_palette_help_and_settings() {
    assert!(Action::all()
        .iter()
        .any(|a| a.id() == "setup.open" && a.title() == "Your setup: look and scanner"));
    // A setup from before the card: active checks are on, as they were.
    let (mut app, _dir) = app_with(100, 30, &format!("{TRUECOLOR}{EXISTING}"));
    app.act(Action::Setup(SetupCmd::Open));
    app.settle();
    let c = card(&app);
    assert!(!c.first_start);
    // A reopen shows what is in effect: on for a setup that had no key.
    assert!(c.values.active && c.values.passive && !c.values.intrusive);
    let screen = app.screen();
    assert!(
        screen.contains("[ Cancel ]") && screen.contains("Esc close"),
        "{screen}"
    );
    assert!(!screen.contains("first start"), "{screen}");
    app.keys("esc");
    assert!(app.state.overlay.is_none());
    assert_eq!(
        app.toasts_shown(),
        0,
        "closing a reopened card says nothing"
    );
}
