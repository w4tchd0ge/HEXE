//! E8 in the running app (lens shell, real keymap): every one-line field
//! deletes a word back and forward and selects all, by the same keys.
//! Fields that cannot be reached without an engine (Oracle's custom data,
//! the API key, the Apprentice prompt) have their tests beside them.

use crate::action::{Action, CanaryCmd};
use crate::testkit::App;
use crate::tools::ToolId;

/// A lens-shell app with one field opened by `open`.
fn opened(open: &[Action]) -> App {
    let mut app = App::sized(120, 30);
    app.lens();
    for a in open {
        app.act(a.clone());
        app.settle();
    }
    app
}

/// Types into the open field and runs the three operations, reading the
/// result off the screen (the field shows what it holds).
fn exercise(name: &str, app: &mut App) {
    app.type_text("kappa lambda.omega");
    app.settle();
    assert!(
        app.screen().contains("kappa lambda.omega"),
        "{name}: typed\n{}",
        app.screen()
    );
    // Word before the caret.
    app.keys("ctrl+backspace").settle();
    let s = app.screen();
    assert!(
        s.contains("kappa lambda.") && !s.contains("omega"),
        "{name}: ctrl+backspace\n{s}"
    );
    // Word after the caret: one word left, then delete forward.
    app.keys("ctrl+left ctrl+delete").settle();
    let s = app.screen();
    assert!(
        s.contains("kappa .") && !s.contains("lambda"),
        "{name}: ctrl+delete\n{s}"
    );
    // Select all: typing replaces everything.
    app.keys("ctrl+a").settle();
    app.type_text("zq7");
    app.settle();
    let s = app.screen();
    assert!(
        s.contains("zq7") && !s.contains("kappa"),
        "{name}: ctrl+a then typing\n{s}"
    );
    // Select all: Backspace deletes everything.
    app.type_text(" rho");
    app.keys("ctrl+a backspace").settle();
    let s = app.screen();
    assert!(
        !s.contains("zq7") && !s.contains("rho"),
        "{name}: ctrl+a then backspace\n{s}"
    );
    // The legacy spellings: Ctrl+H (byte 0x08) and Alt+Backspace.
    app.type_text("sigma tau upsilon");
    app.keys("ctrl+h").settle();
    assert!(!app.screen().contains("upsilon"), "{name}: ctrl+h");
    app.keys("alt+backspace").settle();
    let s = app.screen();
    assert!(
        s.contains("sigma") && !s.contains("tau"),
        "{name}: alt+bs\n{s}"
    );
}

#[test]
fn every_filter_field_has_the_word_keys_and_select_all() {
    for (name, tool) in [
        ("proxy filter", ToolId::Proxy),
        ("logger filter", ToolId::Logger),
        ("target filter", ToolId::Target),
        ("findings filter", ToolId::Findings),
    ] {
        let mut app = opened(&[Action::SelectTab(tool.tab()), Action::Search]);
        // A page's field is as wide as the left panel.
        app.state.rail.width = Some(40);
        app.settle();
        exercise(name, &mut app);
    }
}

#[test]
fn the_palette_help_and_project_picker_have_the_word_keys_and_select_all() {
    for (name, open) in [
        ("palette", Action::CommandPalette),
        ("help", Action::Help),
        ("project picker", Action::ProjectOpen),
    ] {
        let mut app = opened(&[open]);
        exercise(name, &mut app);
    }
}

#[test]
fn the_canary_field_has_the_word_keys_and_select_all() {
    let mut app = opened(&[
        Action::SelectTab(ToolId::Oast.tab()),
        Action::Canary(CanaryCmd::New),
    ]);
    exercise("canary label", &mut app);
}

/// The selection is drawn with the theme's selection tokens (not only
/// held): a selected filter text is styled, an unselected one is not.
#[test]
fn a_selected_filter_text_is_drawn_selected() {
    let mut app = opened(&[Action::SelectTab(ToolId::Proxy.tab()), Action::Search]);
    app.type_text("kappa");
    app.settle();
    let look = |app: &App| {
        let (x, y) = app.find_text("kappa");
        app.buffer().cell((x, y)).map(|c| (c.fg, c.bg, c.modifier))
    };
    let plain = look(&app);
    app.keys("ctrl+a").settle();
    let selected = look(&app);
    assert_ne!(
        plain,
        selected,
        "selected text is drawn apart\n{}",
        app.screen()
    );
    // Typing replaces it, and the new text is plain again.
    app.type_text("z");
    app.settle();
    let (x, y) = app.find_text("z");
    assert!(!app.screen().contains("kappa"), "{}", app.screen());
    assert_eq!(
        app.buffer().cell((x, y)).map(|c| (c.fg, c.bg, c.modifier)),
        plain
    );
}
