//! "Your colours" through the real input path (keyboard and mouse): the
//! first-start order, the live preview and `Esc` putting the theme back,
//! the snapshots at 80×24 and 120×40 (colour, 16 colours, none), whole
//! words at every width, `theme.choose`, and the write into `config.toml`.

use super::*;
use crate::app::Overlay;
use crate::onboarding::colours::ColoursChoice;
use crate::testkit::App;
use crate::theme::accent::Preset;
use crate::theme::{PaletteId, ThemeChoice};

/// A config that only fixes the depth, so the preview's colours are exact.
const TRUECOLOR: &str = "[ui]\ncolor = \"truecolor\"\n";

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

fn card(app: &App) -> &ColoursChoice {
    match &app.state.overlay {
        Some(Overlay::Colours(c)) => c,
        other => panic!("no colours card: {other:?}"),
    }
}

fn colours_up(app: &App) -> bool {
    matches!(app.state.overlay, Some(Overlay::Colours(_)))
}

/// The first start up to the card: the statement acknowledged, "Your
/// terminal" skipped.
fn first_start(w: u16, h: u16) -> (App, tempfile::TempDir) {
    let (mut app, dir) = app_with(w, h, TRUECOLOR);
    app.state.chain_before_setup = true;
    app.state.start_walkthrough(true);
    app.settle();
    app.keys("enter");
    if matches!(app.state.overlay, Some(Overlay::Terminal(_))) {
        app.keys("esc");
    }
    app.settle();
    (app, dir)
}

#[cfg(target_os = "linux")]
#[test]
fn snapshots_at_80x24_and_120x40_in_colour_16_and_none() {
    for (w, h) in [(80, 24), (120, 40)] {
        let (mut app, _dir) = first_start(w, h);
        assert!(colours_up(&app), "{}", app.screen());
        insta::assert_snapshot!(format!("colours_card_{w}x{h}"), app.screen());
        for (tag, depth) in [("16", Depth::C16), ("none", Depth::None)] {
            insta::assert_snapshot!(
                format!("colours_card_{w}x{h}_styled_{tag}"),
                app.styled_at(depth)
            );
        }
        insta::assert_snapshot!(format!("colours_card_{w}x{h}_styled"), app.styled());
    }
    // Custom… chosen: the field and its note.
    let (mut app, _dir) = first_start(80, 24);
    app.keys("down down");
    app.act(Action::Colours(ColCmd::Accent(7)));
    app.type_text("ffee00");
    insta::assert_snapshot!("colours_card_custom_80x24", app.screen());
    // 60×16: everything that matters still fits.
    let (app, _dir) = first_start(60, 16);
    insta::assert_snapshot!("colours_card_60x16", app.screen());
}

#[test]
fn the_card_follows_your_terminal_and_precedes_the_question() {
    let (mut app, _dir) = app_with(80, 24, "");
    app.state.chain_before_setup = true;
    app.state.start_walkthrough(true);
    app.settle();
    app.keys("enter");
    assert!(matches!(app.state.overlay, Some(Overlay::Terminal(_))));
    app.keys("esc");
    let c = card(&app);
    assert!(c.first_start);
    assert!(c.resume.is_some(), "the walkthrough waits under it");
    let screen = app.screen();
    assert!(screen.contains("Your colours"), "{screen}");
    assert!(screen.contains("▸ Match my terminal"), "{screen}");
    assert!(screen.contains("(detected: dark)"), "{screen}");
    assert!(screen.contains("Colours │ first start"), "{screen}");
    for name in [
        "Graphite light",
        "Nightshade",
        "High contrast light",
        "Default",
        "Plum",
        "Moss",
        "Custom…",
    ] {
        assert!(screen.contains(name), "{name}\n{screen}");
    }
    // Keys from the live keymap in the border.
    assert!(screen.contains("Enter use"), "{screen}");
    assert!(screen.contains("Esc skip"), "{screen}");
    // Esc: nothing changes, the tutorial question comes next.
    let before = app.state.theme;
    app.keys("esc");
    assert_eq!(app.state.theme, before);
    assert!(
        matches!(app.state.overlay, Some(Overlay::Tutorial(_))),
        "{}",
        app.screen()
    );
}

#[test]
fn arrows_preview_live_and_esc_restores_the_theme() {
    let (mut app, _dir) = first_start(80, 24);
    let before = app.state.theme;
    app.keys("down down");
    assert_eq!(app.state.theme.palette(), PaletteId::GraphiteLight);
    // The default light accent is plum, drawn behind the card at once.
    assert_eq!(
        app.state.theme.accent,
        crate::theme::color::Rgb(0x7d, 0x2a, 0x9a).color()
    );
    app.keys("right right right");
    assert_eq!(card(&app).current_swatch(), Swatch::Preset(Preset::Berry));
    assert_eq!(
        app.state.theme.accent,
        Preset::Berry.value(Variant::Light).0.color()
    );
    app.keys("esc");
    assert_eq!(app.state.theme, before);
    assert_eq!(app.state.theme_inputs.choice, ThemeChoice::Auto);
    assert!(app.state.colours_write_is_none());
}

#[test]
fn the_mouse_previews_and_uses() {
    let (mut app, _dir) = first_start(80, 24);
    let (x, y) = app.find_text("Nightshade");
    app.click(x, y);
    assert_eq!(app.state.theme.palette(), PaletteId::Nightshade);
    let (x, y) = app.find_text("Berry");
    app.click(x, y);
    assert_eq!(
        app.state.theme.accent,
        Preset::Berry.value(Variant::Dark).0.color()
    );
    // A click outside does nothing.
    app.click(0, 0);
    assert!(colours_up(&app));
    // Buttons fire on release.
    let (x, y) = app.find_text("[ Use this ]");
    app.press(x + 2, y);
    assert!(colours_up(&app));
    app.release(x + 2, y);
    assert!(!colours_up(&app));
    assert_eq!(app.toast(), "Colours set · Settings › Display changes them");
    assert_eq!(
        app.state.theme_inputs.choice,
        ThemeChoice::Palette(PaletteId::Nightshade)
    );
    assert_eq!(
        app.state.theme_inputs.accent,
        AccentChoice::Preset(Preset::Berry)
    );
    // [ Skip ] restores.
    let (mut app, _dir) = first_start(80, 24);
    let before = app.state.theme;
    let (x, y) = app.find_text("High contrast light");
    app.click(x, y);
    let (x, y) = app.find_text("[ Skip ]");
    app.press(x + 2, y);
    app.release(x + 2, y);
    assert_eq!(app.state.theme, before);
}

#[test]
fn the_custom_field_types_validates_and_reports_the_adjustment() {
    let (mut app, _dir) = first_start(80, 24);
    app.keys("down down");
    let (x, y) = app.find_text("Custom…");
    app.click(x, y);
    assert_eq!(
        app.chain(),
        vec![crate::keymap::Context::TextInput],
        "the field types"
    );
    assert!(app.screen().contains("type a colour"), "{}", app.screen());
    // j and k type (they are list keys elsewhere): not a colour.
    app.type_text("jk");
    assert!(app.screen().contains("! not a colour"), "{}", app.screen());
    app.keys("backspace backspace");
    app.type_text("ffee00");
    let screen = app.screen();
    let note = app.state.theme.accent_note;
    let Some(n) = note else {
        panic!("a custom accent applies: {screen}");
    };
    assert_eq!(
        n.adjusted_from,
        Some(crate::theme::color::Rgb(0xff, 0xee, 0x00))
    );
    assert!(
        screen.contains(&format!("adjusted to {} for this palette", n.hex)),
        "{screen}"
    );
    assert_eq!(app.state.theme.accent, n.hex.color());
    app.keys("enter");
    assert!(!colours_up(&app));
    assert_eq!(
        app.state.theme_inputs.accent,
        AccentChoice::Custom(crate::theme::color::Rgb(0xff, 0xee, 0x00))
    );
}

#[test]
fn depth_notes_say_what_colour_can_show() {
    let (mut app, _dir) = first_start(80, 24);
    app.state.theme_inputs.color = crate::theme::ColorSetting::Fixed(Depth::C16);
    let _ = app.state.rebuild_theme();
    app.settle();
    assert!(
        app.screen()
            .contains("Your terminal shows 16 colours · palettes and accents differ only"),
        "{}",
        app.screen()
    );
    app.state.theme_inputs.color = crate::theme::ColorSetting::Fixed(Depth::None);
    let _ = app.state.rebuild_theme();
    app.settle();
    assert!(
        app.screen()
            .contains("Colour is off ([ui] color) · these apply when colour is on"),
        "{}",
        app.screen()
    );
    // Close to a status colour: said, and allowed.
    app.state.theme_inputs.color = crate::theme::ColorSetting::Fixed(Depth::TrueColor);
    app.keys("down down right");
    assert!(
        app.screen().contains("! Close to danger here"),
        "{}",
        app.screen()
    );
}

#[test]
fn not_shown_without_a_config_dir_for_temp_runs_or_once_set() {
    // No config directory (a run that cannot remember the answer).
    let mut app = App::sized(80, 24);
    app.state.chain_before_setup = true;
    app.state.start_walkthrough(true);
    app.settle();
    app.keys("enter");
    if matches!(app.state.overlay, Some(Overlay::Terminal(_))) {
        app.keys("esc");
    }
    assert!(!colours_up(&app));
    // `--temp`: no walkthrough, so no first-start steps at all.
    let (mut app, _dir) = app_with(80, 24, "");
    app.state.start_walkthrough(false);
    app.settle();
    assert!(app.state.overlay.is_none());
    // The example project restarts with the walkthrough seen.
    let (mut app, _dir) = app_with(80, 24, "[startup]\nwalkthrough_seen = true\n");
    app.state.chain_before_setup = true;
    app.state.start_walkthrough(true);
    assert!(app.state.overlay.is_none());
    // A theme already chosen: not asked.
    for text in [
        "[ui]\ntheme = \"nightshade\"\n",
        "[ui]\naccent = \"teal\"\n",
    ] {
        let (mut app, _dir) = app_with(80, 24, text);
        assert!(!app.state.colours_step_due(), "{text}");
        app.state.chain_before_setup = true;
        app.state.start_walkthrough(true);
        app.settle();
        app.keys("enter");
        if matches!(app.state.overlay, Some(Overlay::Terminal(_))) {
            app.keys("esc");
        }
        assert!(!colours_up(&app), "{text}");
    }
}

#[test]
fn theme_choose_reopens_from_the_palette_help_and_settings() {
    let (mut app, _dir) = app_with(80, 24, "[ui]\ntheme = \"nightshade\"\naccent = \"moss\"\n");
    app.act(Action::CommandPalette);
    app.type_text("choose your colours");
    app.keys("enter");
    let c = card(&app);
    assert!(!c.first_start);
    assert_eq!(c.row(), PaletteRow::Fixed(PaletteId::Nightshade));
    assert_eq!(c.current_swatch(), Swatch::Preset(Preset::Moss));
    let screen = app.screen();
    assert!(screen.contains("[ Cancel ]"), "{screen}");
    assert!(screen.contains("Esc cancel"), "{screen}");
    app.keys("esc");
    assert!(app.state.overlay.is_none());

    app.act(Action::Help);
    app.type_text("choose your colours");
    let (x, y) = app.find_text("Choose your colours");
    app.click(x + 2, y);
    assert!(!card(&app).first_start);
    app.keys("esc");
    // Settings › Display's button: `tools::settings` tests
    // (`display_reopens_the_colours_card`).
}

/// A config reload while the card is open keeps the preview on screen
/// (the walkthrough's own write reloads the file under it).
#[test]
fn a_reload_while_open_keeps_the_preview() {
    let (mut app, dir) = first_start(80, 24);
    app.keys("down down");
    let config = crate::config::load(dir.path()).unwrap_or_else(|e| panic!("{e}"));
    let _ = app.state.config_loaded(&std::sync::Arc::new(config), true);
    app.settle();
    assert_eq!(app.state.theme.palette(), PaletteId::GraphiteLight);
    app.keys("esc");
    assert_eq!(app.state.theme_inputs.choice, ThemeChoice::Auto);
}

/// No line of the card is cut inside a word at any width from 60 to 200.
#[test]
fn no_word_is_cut_at_any_width() {
    for w in (60..=200).step_by(9).chain([60, 61, 79, 80, 81, 200]) {
        for h in [16, 24, 40] {
            let (mut app, _dir) = first_start(w, h);
            for script in ["", "down down right", "end"] {
                app.keys(script);
                let screen = app.screen();
                // The card's rows (the shell's filter placeholder is not).
                for line in screen.lines().filter(|l| l.starts_with(['┃', '┗'])) {
                    let line = line.replace("Custom…", "Custom");
                    let mut prev = ' ';
                    for c in line.chars() {
                        assert!(
                            !(c == '…' && prev.is_alphanumeric()),
                            "{w}x{h}: cut word in\n{screen}"
                        );
                        prev = c;
                    }
                }
                assert!(screen.contains("[ Use this ]"), "{w}x{h}\n{screen}");
            }
        }
    }
}

/// `[ Use this ]` writes `[ui] theme` and `[ui] accent` through the J5
/// writer (comments kept); `Esc` writes nothing. Real engine.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn use_writes_both_keys_and_skip_writes_nothing() {
    use crate::app::AppState;
    use crate::testkit::engine::RealEngine;
    let cfg = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let file = cfg.path().join(crate::config::CONFIG_FILE);
    let original = "# mine\n[ui]\nkey_labels = \"physical\" # keep\n";
    std::fs::write(&file, original).unwrap_or_else(|e| panic!("{e}"));
    let config = crate::config::load(cfg.path()).unwrap_or_else(|e| panic!("{e}"));
    let mut rig = RealEngine::start().await;

    // Skip: nothing but the walkthrough's own key is written.
    let mut app = App::with_state(AppState::from_config(&config), 80, 24);
    app.state.chain_before_setup = true;
    app.state.start_walkthrough(true);
    app.settle();
    app.keys("enter");
    if matches!(app.state.overlay, Some(Overlay::Terminal(_))) {
        app.keys("esc");
    }
    assert!(colours_up(&app), "{}", app.screen());
    app.keys("down down right esc");
    app.attach(&rig);
    for _ in 0..5 {
        app.pump(&mut rig, std::time::Duration::from_millis(200))
            .await;
    }
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    assert!(!text.contains("accent"), "{text}");
    assert!(!text.contains("theme ="), "{text}");

    // Use: both keys, comments kept.
    let config = crate::config::load(cfg.path()).unwrap_or_else(|e| panic!("{e}"));
    let mut app = App::with_state(AppState::from_config(&config), 80, 24);
    app.attach(&rig);
    app.act(Action::Colours(ColCmd::Choose));
    app.keys("down down down right right right enter");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        app.pump(&mut rig, std::time::Duration::from_millis(200))
            .await;
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        if text.contains("theme = \"nightshade\"") && text.contains("accent = \"berry\"") {
            assert!(text.contains("# mine") && text.contains("# keep"), "{text}");
            break;
        }
        assert!(std::time::Instant::now() < deadline, "not written:\n{text}");
    }
    let again = crate::config::load(cfg.path()).unwrap_or_else(|e| panic!("{e}"));
    assert!(again.warnings.is_empty(), "{:?}", again.warnings);
    let next = AppState::from_config(&again);
    assert!(!next.colours_step_due());
    assert_eq!(
        next.theme_inputs.accent,
        AccentChoice::Preset(Preset::Berry)
    );
    rig.shutdown(std::time::Duration::from_secs(5)).await;
}
