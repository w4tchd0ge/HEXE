//! Every start at Tier 2 asks (user decision 2026-12-06): `Start the
//! Apprentice at Tier 2? It can send requests to in-scope hosts.`, `[ Start
//! at Tier 2 ]` · `[ Cancel ]` with Cancel the default — from the palette,
//! the action from anywhere, inside the window and Settings' row, by key
//! and by mouse. Cancel and Esc start nothing; Tier 1 never asks.

use super::*;
use crate::apprentice::{TIER2_BODY, TIER2_START, TIER2_TITLE};

/// The question is open (title and body on screen, Cancel selected).
fn asks(app: &App) -> bool {
    let screen = app.screen();
    let open = screen.contains(TIER2_TITLE) && screen.contains(TIER2_BODY);
    if open {
        let Some(Overlay::Dialog(d)) = &app.state.overlay else {
            panic!("not a dialog: {screen}");
        };
        assert_eq!(d.selected, crate::dialog::Button::Cancel, "Cancel default");
        assert!(screen.contains(&format!("[ {TIER2_START} ]")), "{screen}");
        assert!(screen.contains("[ Cancel ]"), "{screen}");
    }
    open
}

/// Nothing was started: no start ran (without an engine a start says
/// `No project is open`).
fn not_started(app: &App) -> bool {
    app.state.apprentice.unavailable.is_none()
}

#[test]
fn the_action_from_anywhere_asks_and_esc_or_enter_starts_nothing() {
    let mut app = App::sized(120, 40);
    app.act(Action::Apprentice(ApprenticeCmd::StartTier2));
    assert!(asks(&app), "{}", app.screen());
    app.keys("esc");
    assert!(!asks(&app));
    assert!(not_started(&app), "Esc starts nothing");
    app.act(Action::Apprentice(ApprenticeCmd::StartTier2));
    app.keys("enter");
    assert!(not_started(&app), "Enter keeps (Cancel default)");
}

#[test]
fn confirming_by_key_or_click_starts_it() {
    let mut app = App::sized(120, 40);
    app.act(Action::Apprentice(ApprenticeCmd::StartTier2));
    app.keys("y");
    assert_eq!(
        app.state.apprentice.unavailable.as_deref(),
        Some("No project is open"),
        "the start ran"
    );
    let mut app = App::sized(120, 40);
    app.act(Action::Apprentice(ApprenticeCmd::StartTier2));
    let (x, y) = app.find_text(&format!("[ {TIER2_START} ]"));
    app.click(x + 2, y);
    assert!(!not_started(&app), "the click started it");
}

#[test]
fn the_palette_row_asks() {
    let mut app = App::sized(120, 40);
    app.keys("ctrl+shift+p");
    app.type_text("Tier 2, scope-caged");
    app.keys("enter");
    assert!(asks(&app), "{}", app.screen());
    app.keys("esc");
    assert!(not_started(&app));
}

#[test]
fn inside_the_window_it_asks() {
    let mut app = open(120, 40, ApprenticeSnapshot::default());
    app.act(Action::Apprentice(ApprenticeCmd::StartTier2));
    assert!(asks(&app), "{}", app.screen());
    app.keys("esc");
    assert!(not_started(&app));
}

#[test]
fn the_settings_row_asks_by_click() {
    let mut app = App::sized(120, 40);
    app.act(Action::Settings(crate::action::SettingsCmd::GoSection(
        crate::config::schema::SectionId::Apprentice,
    )));
    let (x, y) = app.find_text("[ Start · Tier 2, scope-caged send… ]");
    app.click(x + 2, y);
    assert!(asks(&app), "{}", app.screen());
    app.keys("esc");
    assert!(not_started(&app));
}

#[test]
fn tier_one_never_asks() {
    let mut app = App::sized(120, 40);
    app.act(Action::Apprentice(ApprenticeCmd::Start));
    assert!(!asks(&app));
    assert!(!not_started(&app), "Tier 1 started at once");
}

#[test]
fn snapshot_the_tier2_question() {
    for (w, h) in [(80, 24), (120, 40)] {
        let mut app = App::sized(w, h);
        app.act(Action::Apprentice(ApprenticeCmd::StartTier2));
        insta::assert_snapshot!(format!("apprentice_tier2_confirm_{w}x{h}"), app.screen());
    }
}

/// QA review: "already running" is never a way around the question. The
/// running state (here, without an engine, the snapshot's) only says so;
/// no Tier 2 start is attempted.
#[test]
fn while_it_runs_nothing_starts_unasked() {
    let mut app = App::sized(120, 40);
    app.state.apprentice_snapshot.running = true;
    app.act(Action::Apprentice(ApprenticeCmd::StartTier2));
    assert!(!asks(&app));
    assert!(not_started(&app), "no start was attempted");
    assert!(app.toast().contains("already running"), "{}", app.toast());
}
