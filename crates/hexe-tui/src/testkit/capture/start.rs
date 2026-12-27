//! First run and the tutorial: the walkthrough, "Your terminal", the
//! tutorial question, map, a running step, the last card and practice.
//! The example project is entered in memory only (no demo shop is
//! started, nothing is sent).

use super::shell::traffic;
use super::{sc, skip, Scenario, Skipped};
use crate::action::Action;
use crate::app::Overlay;
use crate::onboarding::terminal::TermCmd;
use crate::onboarding::{Platform, Step, WalkCmd, Walkthrough};
use crate::testkit::App;
use crate::tutorial::{Card, CardKind, Position, TutorialCmd};

fn walkthrough(app: &mut App) {
    app.act(Action::Walkthrough(WalkCmd::Open));
}

/// The walkthrough at `step`, the statement acknowledged.
fn walk_at(app: &mut App, step: Step) {
    let mut w = Walkthrough::new(true);
    w.step = step;
    w.platform = Platform::Firefox;
    app.state.overlay = Some(Overlay::Walkthrough(w));
    app.state.dirty = true;
    app.settle();
}

fn walkthrough_ca(app: &mut App) {
    walk_at(app, Step::TrustCa);
}

fn walkthrough_proxy(app: &mut App) {
    walk_at(app, Step::Proxy);
}

fn walkthrough_check(app: &mut App) {
    walk_at(app, Step::Check);
}

/// "Your terminal" in its first-start form. Since FIRSTRUN the chain no
/// longer opens it by itself (it is a row of "Your setup"); the form is
/// kept and captured as it was.
fn terminal_first(app: &mut App) {
    app.state.open_terminal_choice(true);
    app.state.dirty = true;
    app.settle();
}

fn terminal(app: &mut App) {
    app.act(Action::Terminal(TermCmd::Choose));
}

fn card(app: &mut App, kind: CardKind) {
    app.state.overlay = Some(Overlay::Tutorial(Card { kind, row: 0 }));
    app.state.dirty = true;
    app.settle();
}

fn question(app: &mut App) {
    card(app, CardKind::Question);
}

/// The example project entered in memory, as the tutorial tests do.
fn example(app: &mut App) {
    app.state.start_example(None, false);
    app.state.tutorial.label = Some("capture".into());
    if let Some(r) = app.state.tutorial.runner.as_mut() {
        r.example = true;
    }
}

fn step(app: &mut App, chapter: usize, step: usize) {
    traffic(app);
    example(app);
    app.act(Action::Tutorial(TutorialCmd::Start));
    let now = app.now();
    let probe = app.state.tutorial_probe();
    if let Some(r) = app.state.tutorial.runner.as_mut() {
        r.go(Position { chapter, step }, now, &probe);
    }
    app.state.dirty = true;
    app.settle();
}

fn look(app: &mut App) {
    step(app, 0, 0);
}

fn press(app: &mut App) {
    step(app, 0, 4);
}

fn chapter_two(app: &mut App) {
    step(app, 1, 0);
}

fn map(app: &mut App) {
    traffic(app);
    example(app);
    app.act(Action::Tutorial(TutorialCmd::Start));
    app.keys("esc");
    if let Some(r) = app.state.tutorial.runner.as_mut() {
        r.done.extend([0, 1]);
        r.leads.insert(1);
    }
    app.act(Action::Tutorial(TutorialCmd::Start));
}

fn last(app: &mut App) {
    example(app);
    card(app, CardKind::Last);
}

fn practice(app: &mut App) {
    example(app);
    app.act(Action::Tutorial(TutorialCmd::Practice));
}

pub fn scenarios() -> Vec<Scenario> {
    vec![
        sc(
            "onboarding",
            "walkthrough-authorized",
            "ovl-walkthrough",
            walkthrough,
        ),
        sc(
            "onboarding",
            "walkthrough-ca",
            "ovl-walkthrough",
            walkthrough_ca,
        ),
        sc(
            "onboarding",
            "walkthrough-proxy",
            "ovl-walkthrough",
            walkthrough_proxy,
        ),
        sc(
            "onboarding",
            "walkthrough-check",
            "ovl-walkthrough",
            walkthrough_check,
        ),
        sc(
            "onboarding",
            "terminal-first-start",
            "ovl-terminal",
            terminal_first,
        ),
        sc("onboarding", "terminal", "ovl-terminal", terminal),
        sc("tutorial", "question", "tut-question", question),
        sc("tutorial", "step-look", "tut-chapter", look),
        sc("tutorial", "step-press", "tut-chapter", press),
        sc("tutorial", "chapter-two", "tut-chapter", chapter_two),
        sc("tutorial", "map", "tut-map", map),
        sc("tutorial", "last-card", "tut-complete", last),
        sc("tutorial", "practice", "tut-practice", practice),
    ]
}

pub fn skipped() -> Vec<Skipped> {
    vec![
        skip(
            "startup",
            "prompt",
            "startup-prompt",
            "drawn before AppState exists (startup.rs), outside the App driver",
        ),
        skip(
            "cli",
            "errors",
            "cli-errors",
            "printed to stderr outside the TUI",
        ),
        skip(
            "tutorial",
            "tour-box",
            "tour-box",
            "first-visit tours need the progress file and a first visit; not set up in memory",
        ),
    ]
}
