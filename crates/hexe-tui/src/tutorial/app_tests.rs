//! The tutorial through the whole app (Q6): the gate at the choke point,
//! key and mouse completing a Press, the stuck ladder on the fake clock,
//! pause and resume across overlays, resize, the strip, the too-small
//! screen, panic containment, `Esc` always leaving, live keys, the
//! progress file, and the snapshots of a step of each kind, the map and the
//! last card.

use std::time::Duration;

use proptest::prelude::*;

use super::*;
use crate::testkit::App;
use crate::theme::Depth;
use crate::tutorial::headless_tests::settle;
use crate::tutorial::{Card, CardKind, Position};

/// The lens app (no engine) with the tutorial on chapter `ch`, step `step`
/// (0-based), drawn.
fn at(w: u16, h: u16, ch: usize, step: usize) -> App {
    let mut app = App::sized(w, h);
    app.lens();
    // In the example project (Q7): the tutorial's home.
    app.state.start_example(None, false);
    app.state.tutorial.label = Some("tutorial test".into());
    // The steps of every chapter, the sending ones too (the example
    // project's session).
    if let Some(r) = app.state.tutorial.runner.as_mut() {
        r.example = true;
    }
    jump(&mut app, ch, step);
    app
}

fn jump(app: &mut App, ch: usize, step: usize) {
    let now = app.now();
    let probe = app.state.tutorial_probe();
    if let Some(r) = app.state.tutorial.runner.as_mut() {
        r.go(Position { chapter: ch, step }, now, &probe);
    }
    app.state.dirty = true;
    app.settle();
}

fn on(app: &App) -> Option<(usize, usize)> {
    app.state
        .tutorial
        .runner
        .as_ref()
        .and_then(|r| r.at)
        .map(|a| (a.chapter, a.step))
}

fn find_button(app: &App, cmd: TutorialCmd) -> (u16, u16) {
    app.find(|t| *t == HitTarget::Button(Box::new(Action::Tutorial(cmd))))
}

#[test]
fn start_runs_chapter_one() {
    let mut app = App::sized(80, 24);
    app.lens();
    app.state.start_example(None, false);
    app.act(Action::Tutorial(TutorialCmd::Start));
    assert_eq!(on(&app), Some((0, 0)));
    let screen = app.screen();
    assert!(screen.contains("Tutorial · Look around"), "{screen}");
    assert!(screen.contains("Tutorial │"), "{screen}");
}

#[test]
fn a_gated_action_is_not_run_and_says_not_yet_without_a_toast() {
    let mut app = at(80, 24, 0, 0);
    let toasts = app.toasts_shown();
    app.act(Action::SwitchToRecast);
    assert_eq!(app.active(), crate::tools::ToolId::Proxy, "not run");
    assert_eq!(app.toasts_shown(), toasts, "no toast");
    assert!(app.screen().contains("Not yet · "), "{}", app.screen());
    // A click on a dimmed control is the same action, gated the same way.
    app.act(Action::SelectTab(crate::tools::ToolId::Recast.tab()));
    assert_eq!(app.active(), crate::tools::ToolId::Proxy);
    assert_eq!(on(&app), Some((0, 0)));
}

#[test]
fn scripted_actions_run_outside_the_tutorials_containment() {
    // QA-1862: `[ Show me ]` ran the app's own handling of its actions
    // under the tutorial's catch, so an app bug there was swallowed.
    // Chapter 1 step 5: `act app.help`.
    let mut app = at(80, 24, 0, 4);
    app.act(Action::Tutorial(TutorialCmd::ShowMe));
    assert_eq!(app.state.tutorial.scripts_contained, vec![false]);
    assert_eq!(on(&app), Some((0, 5)), "and the step still counted");
    assert!(matches!(app.state.overlay, Some(Overlay::Help(_))));
    // `[ Take me back ]` and a chapter's start state: the same.
    app.state.tutorial.scripts_contained.clear();
    app.act(Action::Tutorial(TutorialCmd::Chapter(1)));
    assert!(!app.state.tutorial.scripts_contained.is_empty());
    assert!(app.state.tutorial.scripts_contained.iter().all(|c| !c));
    assert_eq!(on(&app), Some((1, 0)));
}

#[test]
fn moving_help_and_esc_always_work() {
    let mut app = at(80, 24, 0, 0);
    app.keys("down pageup");
    assert_eq!(on(&app), Some((0, 0)));
    app.keys("?");
    assert!(matches!(app.state.overlay, Some(Overlay::Help(_))));
    assert!(app.state.tutorial_live(), "help is asked for, not a pause");
    app.keys("esc");
    assert!(app.state.overlay.is_none());
    assert!(app.state.tutorial.running(), "Esc closed help first");
    app.keys("esc");
    assert!(!app.state.tutorial.running(), "then Esc leaves");
    assert!(
        app.toast().starts_with("Tutorial paused"),
        "{}",
        app.toast()
    );
}

#[test]
fn a_press_completes_by_key_and_by_mouse() {
    // Chapter 1 step 5: `{app.help}` lists every key.
    let mut app = at(80, 24, 0, 4);
    app.keys("?");
    assert_eq!(on(&app), Some((0, 5)), "the key completed it");

    let mut app = at(80, 24, 0, 4);
    // The lit hint in the tutorial's status line is the step's key.
    let (x, y) = app.find(|t| *t == HitTarget::Button(Box::new(Action::Help)));
    assert_eq!(y, 23, "on the status line");
    // UX-03-01: the step's line just replaced the hints; it settles.
    app.tick(700);
    app.click(x, y);
    assert_eq!(on(&app), Some((0, 5)), "the click completed it");
}

#[test]
fn the_callout_buttons_click_like_their_keys() {
    let mut app = at(80, 24, 0, 0);
    let (x, y) = find_button(&app, TutorialCmd::Next);
    app.click(x, y);
    assert_eq!(on(&app), Some((0, 1)));
    let (x, y) = find_button(&app, TutorialCmd::Back);
    app.click(x, y);
    assert_eq!(on(&app), Some((0, 0)));
    let (x, y) = find_button(&app, TutorialCmd::Skip);
    app.click(x, y);
    assert_eq!(on(&app), Some((1, 0)), "Skip offers the next chapter");
    // `[tutorial]` binds Enter only on a Look step: here it is the list's.
    assert!(!app.chain().contains(&crate::keymap::Context::Tutorial));
}

#[test]
fn the_stuck_ladder_shows_the_plain_words_after_ten_seconds() {
    let mut app = at(80, 24, 0, 4);
    assert!(!app.screen().contains("or click the lit help hint"));
    app.tick(9_000);
    assert!(!app.screen().contains("or click the lit help hint"));
    app.tick(1_500);
    assert!(
        app.screen().contains("click the lit help hint"),
        "{}",
        app.screen()
    );
    assert_eq!(on(&app), Some((0, 4)), "timers change copy, never state");
}

#[test]
fn three_dead_keys_light_the_help_line() {
    let mut app = at(80, 24, 0, 0);
    app.act(Action::SwitchToRecast);
    app.act(Action::CastRequest);
    assert!(!app.screen().contains("lists the keys for this place"));
    app.act(Action::SendToRecast);
    assert!(
        app.screen().contains("lists the keys for this place"),
        "{}",
        app.screen()
    );
    // Outside the tutorial the counter lives on: the tip Q8 will show.
    let mut plain = App::sized(80, 24);
    plain.lens();
    plain.keys("ctrl+shift+f12 ctrl+shift+f12 ctrl+shift+f12");
    assert!(plain.state.tutorial.help_lit());
}

/// The kitty keyboard events `hexe launch` turns on: Ctrl alone (left and
/// right, press and release), key releases and lock keys.
fn kitty_only_events() -> Vec<crossterm::event::Event> {
    use crossterm::event::{
        Event, KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers, ModifierKeyCode,
    };
    let ev = |code, mods, kind| {
        Event::Key(KeyEvent::new_with_kind_and_state(
            code,
            mods,
            kind,
            KeyEventState::empty(),
        ))
    };
    let mut out = Vec::new();
    for m in [ModifierKeyCode::LeftControl, ModifierKeyCode::RightControl] {
        out.push(ev(
            KeyCode::Modifier(m),
            KeyModifiers::CONTROL,
            KeyEventKind::Press,
        ));
        out.push(ev(
            KeyCode::Modifier(m),
            KeyModifiers::CONTROL,
            KeyEventKind::Repeat,
        ));
        out.push(ev(
            KeyCode::Modifier(m),
            KeyModifiers::NONE,
            KeyEventKind::Release,
        ));
    }
    out.push(ev(KeyCode::Esc, KeyModifiers::NONE, KeyEventKind::Release));
    out.push(ev(
        KeyCode::Enter,
        KeyModifiers::NONE,
        KeyEventKind::Release,
    ));
    out.push(ev(
        KeyCode::CapsLock,
        KeyModifiers::NONE,
        KeyEventKind::Press,
    ));
    out
}

/// `hexe launch`: a modifier alone and key releases are neither dead keys
/// nor live ones (they do not reset the count), and never move the
/// tutorial or cancel it.
#[test]
fn modifier_keys_alone_and_releases_change_nothing() {
    let mut plain = App::sized(80, 24);
    plain.lens();
    plain.keys("ctrl+shift+f12 ctrl+shift+f12");
    for e in kitty_only_events() {
        plain.raw_event(e);
    }
    assert!(!plain.state.tutorial.help_lit(), "not a dead key");
    plain.keys("ctrl+shift+f12");
    assert!(plain.state.tutorial.help_lit(), "nor a reset of the count");

    let mut app = at(80, 24, 0, 4);
    let before = app.screen();
    for e in kitty_only_events() {
        app.raw_event(e);
    }
    assert_eq!(on(&app), Some((0, 4)));
    assert!(app.state.tutorial_live());
    assert!(app.state.overlay.is_none());
    assert_eq!(app.screen(), before);
}

#[test]
fn another_overlay_pauses_and_closing_it_resumes() {
    let mut app = at(80, 24, 0, 0);
    app.act(Action::Quit);
    assert!(matches!(app.state.overlay, Some(Overlay::Dialog(_))));
    assert!(app.state.tutorial_paused());
    assert!(!app.screen().contains("Tutorial · Look around"));
    app.keys("esc");
    assert!(app.state.overlay.is_none());
    assert!(app.state.tutorial_live());
    assert!(app.screen().contains("Tutorial · Look around"));
}

/// The Apprentice window's own menu pauses the tutorial as the window does,
/// so its rows run (the step refused every one of them). A pane's menu opened
/// over the window (QA-2173) is judged like any other, and leaving the
/// tutorial there keeps the window that waits beneath it.
#[test]
fn the_apprentice_windows_own_menu_pauses_and_a_panes_menu_does_not() {
    use crate::action::ApprenticeCmd;
    use crate::apprentice::Attach;
    let mut app = at(160, 45, 0, 0);
    // Recast's request pane at the left edge, beside the window.
    app.state.tutorial_leave();
    app.act(Action::SelectTab(crate::tools::ToolId::Recast.tab()));
    app.act(Action::RecastNewTab);
    app.act(Action::Shell(
        crate::shell::quick_menu::ShellCmd::RailToggle,
    ));
    jump(&mut app, 0, 0);
    app.act(Action::Apprentice(ApprenticeCmd::Toggle));
    app.act(Action::Apprentice(ApprenticeCmd::AboutMenu));
    let screen = app.screen();
    assert!(
        matches!(app.state.overlay, Some(Overlay::Menu(_))),
        "{screen}"
    );
    assert!(app.state.tutorial_paused(), "{screen}");
    assert_ne!(app.state.apprentice.attach, Attach::Nothing);
    app.keys("end enter");
    let screen = app.screen();
    assert_eq!(app.state.apprentice.attach, Attach::Nothing, "{screen}");
    assert!(
        matches!(app.state.overlay, Some(Overlay::Apprentice(_))),
        "the window is back\n{screen}"
    );
    assert!(app.state.tutorial.running() && app.state.tutorial_paused());

    app.right_click(30, 12);
    let screen = app.screen();
    assert!(app.state.apprentice.beneath.is_some(), "{screen}");
    assert!(app.state.tutorial_live(), "{screen}");
    let row = match &app.state.overlay {
        Some(Overlay::Menu(m)) => m
            .entries()
            .iter()
            .position(|e| matches!(e, crate::menu::Entry::Item(_)) && e.enabled()),
        _ => None,
    };
    let row = row.unwrap_or_else(|| panic!("no row to run\n{screen}"));
    let ran = app.state.menu_runs.len();
    app.act(Action::ActivateMenuRow { level: 0, row });
    let screen = app.screen();
    assert_eq!(app.state.menu_runs.len(), ran, "refused\n{screen}");
    assert!(
        matches!(app.state.overlay, Some(Overlay::Menu(_))),
        "the menu stays\n{screen}"
    );
    app.act(Action::Tutorial(TutorialCmd::Leave));
    app.keys("esc");
    assert!(
        matches!(app.state.overlay, Some(Overlay::Apprentice(_))),
        "the window is not lost\n{}",
        app.screen()
    );
}

#[test]
fn a_resize_keeps_the_step_the_strip_and_the_too_small_pause() {
    let mut app = at(80, 24, 0, 4);
    app.resize(160, 45);
    assert_eq!(on(&app), Some((0, 4)));
    assert!(app.screen().contains("Tutorial · Look around"));
    // 16 rows: the three-row strip right above the status line.
    app.resize(80, 16);
    assert_eq!(on(&app), Some((0, 4)));
    let screen = app.screen();
    let rows: Vec<&str> = screen.lines().collect();
    assert!(rows[12].contains("Tutorial · Look around"), "{screen}");
    assert!(rows[14].contains("[ Show me ]"), "{screen}");
    assert!(!screen.contains('┏'), "no frame in the strip: {screen}");
    // Below the minimum: paused behind the too-small screen.
    app.resize(50, 12);
    assert!(app.state.tutorial_paused());
    assert!(app.screen().contains("Terminal too small"));
    app.resize(80, 24);
    assert_eq!(on(&app), Some((0, 4)));
    assert!(app.state.tutorial_live());
}

#[test]
fn a_panic_in_tutorial_code_ends_it_with_a_toast() {
    let mut app = at(80, 24, 0, 0);
    app.state.tutorial.panic_next = true;
    app.keys("down");
    assert!(!app.state.tutorial.running());
    assert!(
        app.toast().starts_with("Tutorial stopped"),
        "{}",
        app.toast()
    );
    // The app goes on.
    app.keys("down");
    assert!(app.screen().contains("Traffic"));
}

#[test]
fn a_rebound_key_shows_in_the_callout_and_kitty_chords_give_way() {
    let mut app = at(80, 24, 0, 4);
    assert!(
        app.screen().contains("? lists every key"),
        "{}",
        app.screen()
    );
    let file = crate::keymap::KeymapFile::parse("[global]\n\"app.help\" = \"f2\"\n")
        .unwrap_or_else(|e| panic!("{e}"));
    app.state
        .keymap
        .merge(&file)
        .unwrap_or_else(|e| panic!("{e}"));
    app.state.dirty = true;
    app.settle();
    assert!(
        app.screen().contains("F2 lists every key"),
        "{}",
        app.screen()
    );
    // Chapter 3 step 1: without kitty, the first deliverable chord.
    let mut app = at(100, 30, 2, 0);
    app.state.enhanced_keyboard = false;
    app.state.dirty = true;
    app.settle();
    assert!(
        app.screen().contains("Ctrl+G goes anywhere"),
        "{}",
        app.screen()
    );
}

#[test]
fn the_map_and_the_last_card_answer_keys_and_clicks() {
    let mut app = at(80, 24, 1, 2);
    if let Some(r) = app.state.tutorial.runner.as_mut() {
        r.done.insert(0);
        r.leads.insert(1);
    }
    app.keys("esc");
    assert!(!app.state.tutorial.running());
    app.act(Action::Tutorial(TutorialCmd::Start));
    assert!(matches!(
        app.state.overlay,
        Some(Overlay::Tutorial(Card {
            kind: CardKind::Map,
            row: 1
        }))
    ));
    let screen = app.screen();
    assert!(screen.contains("leads found 1 of 3"), "{screen}");
    assert!(screen.contains("[ Continue ]"), "{screen}");
    // Enter on the current chapter continues where it was left.
    app.keys("enter");
    assert_eq!(on(&app), Some((1, 2)));
    // A click on a chapter row replays it.
    app.keys("esc");
    app.act(Action::Tutorial(TutorialCmd::Start));
    let (x, y) =
        app.find(|t| *t == HitTarget::Button(Box::new(Action::Tutorial(TutorialCmd::Chapter(2)))));
    app.click(x, y);
    assert_eq!(on(&app), Some((2, 0)));
    // The last card.
    app.state.overlay = Some(Overlay::Tutorial(Card {
        kind: CardKind::Last,
        row: 0,
    }));
    app.state.dirty = true;
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("Tutorial complete"), "{screen}");
    assert!(screen.contains("Left for you"), "{screen}");
    let (x, y) = find_button(&app, TutorialCmd::Card(CardButton::KeepExploring));
    app.click(x, y);
    assert!(app.state.overlay.is_none());
}

#[test]
fn progress_round_trips_and_a_hostile_file_never_panics() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let path = dir.path().join(crate::tutorial::progress::FILE);
    std::fs::write(
        &path,
        "chapters_done = [\"look-around\"]\ncurrent = \"recast\"\nleads = [1, 2]\n",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let mut app = App::sized(80, 24);
    app.lens();
    app.state.tutorial_load(Some(path.clone()));
    let r = app
        .state
        .tutorial
        .runner
        .as_ref()
        .unwrap_or_else(|| panic!());
    assert!(r.done.contains(&0));
    assert_eq!(r.left_at.map(|a| a.chapter), Some(4));
    assert_eq!(r.leads.len(), 2);
    std::fs::write(&path, [0xff, 0x00, 0x5b]).unwrap_or_else(|e| panic!("{e}"));
    let mut app = App::sized(80, 24);
    app.state.tutorial_load(Some(path.clone()));
    assert!(app.toast().contains("unreadable"), "{}", app.toast());
    assert!(dir.path().join("tutorial.toml.bad").exists());
    // Reset forgets it.
    app.lens();
    app.act(Action::Tutorial(TutorialCmd::Reset));
    assert_eq!(
        app.state.tutorial.progress,
        crate::tutorial::progress::Progress::default()
    );
}

#[test]
fn the_mode_follows_the_config_and_off_pauses_a_running_tutorial() {
    let mut app = at(80, 24, 0, 0);
    app.state.tutorial_mode(crate::tutorial::Mode::Off);
    assert!(!app.state.tutorial.running());
    // `tutorial.start` still works under `off`.
    app.act(Action::Tutorial(TutorialCmd::Start));
    assert!(app.state.tutorial.running() || app.state.overlay.is_some());
}

fn steps() -> Vec<(usize, usize)> {
    crate::tutorial::model::builtin()
        .map(|t| {
            t.chapters
                .iter()
                .enumerate()
                .flat_map(|(c, ch)| (0..=ch.steps.len()).map(move |s| (c, s)))
                .collect()
        })
        .unwrap_or_default()
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 24, ..ProptestConfig::default() })]

    /// It never traps: from any step (and any closing line), at any size,
    /// with any overlay it opened itself, `Esc` leaves within a few presses.
    #[test]
    fn esc_always_leaves(i in 0usize..64, w in 60u16..200, h in 16u16..60, help in any::<bool>()) {
        let all = steps();
        let (c, s) = all[i % all.len()];
        let mut app = at(w, h, c, s);
        if help {
            app.keys("?");
        }
        for _ in 0..6 {
            if !app.state.tutorial.running() {
                break;
            }
            app.keys("esc");
        }
        prop_assert!(!app.state.tutorial.running(), "trapped at {c}.{s} {w}x{h}");
    }
}

// ---- snapshots ----------------------------------------------------------------

/// Masks a wall-clock stamp `MM-DD HH:MM UTC` (the exchange header of the
/// row the Traffic list selects for the user, UX-01-07) to `MM-DD HH:MM`
/// letters, so a snapshot does not depend on when it ran.
fn mask_clock(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let shape: Vec<Option<char>> = "dd-dd dd:dd UTC"
        .chars()
        .map(|c| (c != 'd').then_some(c))
        .collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        let hit = chars.get(i..i + shape.len()).is_some_and(|w| {
            w.iter().zip(&shape).all(|(c, want)| match want {
                Some(want) => c == want,
                None => c.is_ascii_digit(),
            })
        });
        if hit {
            out.push_str("MM-DD HH:MM UTC");
            i += shape.len();
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

/// The screen and the styled cells at `depth` (colour, 16 colours, none).
fn shots(app: &mut App, name: &str) {
    let (w, h) = app.size();
    // The shop takes real time to answer, and Traffic says how long: every
    // number is the same here, or a slow machine draws another picture.
    app.state
        .tools
        .view_mut(crate::tools::ToolId::Proxy.tab())
        .and_then(|t| t.as_any_mut())
        .and_then(|t| t.downcast_mut::<crate::tools::proxy::Proxy>())
        .expect("Traffic is there")
        .still_times_for_test();
    app.state.dirty = true;
    app.settle();
    // The rig's proxy listens on a free port; the rail shows it.
    let port = app
        .state
        .proxy
        .listener
        .rsplit_once(':')
        .map(|(_, p)| format!(":{p}"))
        .filter(|p| p.len() > 2);
    // Q7: the demo shop prefers 9000 and falls back to the next free
    // port; the shown address is the real one.
    let shop = app
        .state
        .example
        .as_ref()
        .and_then(|e| e.info.as_ref())
        .and_then(|i| i.shop)
        .map(|a| format!(":{}", a.port()));
    let steady = |s: String| {
        let s = match &port {
            Some(p) => s.replace(p.as_str(), &format!(":{}", "N".repeat(p.len() - 1))),
            None => s,
        };
        // The Traffic preview's `derived ·` line names the port without
        // the colon (`9001 tcp open`), so both forms are masked.
        let s = match &shop {
            Some(p) if p.len() == 5 => s
                .replace(p.as_str(), ":9000")
                .replace(&format!("{} tcp", &p[1..]), "9000 tcp"),
            _ => s,
        };
        mask_clock(&s)
    };
    insta::assert_snapshot!(format!("{name}_{w}x{h}"), steady(app.screen()));
    for (depth, tag) in [
        (Depth::TrueColor, "color"),
        (Depth::C16, "c16"),
        (Depth::None, "none"),
    ] {
        let styled = steady(app.styled_at(depth));
        insta::assert_snapshot!(format!("{name}_{w}x{h}_{tag}"), styled);
    }
}

async fn snapshot_steps(w: u16, h: u16) {
    // The storyboards' shop port (or the next free one: same width).
    let (mut app, mut rig) =
        crate::tutorial::headless_tests::fixture_at(w, h, None, hexe_core::demo::DEFAULT_PORT)
            .await;
    // Look: chapter 1 step 1.
    app.act(Action::Tutorial(TutorialCmd::Chapter(0)));
    settle(&mut app, &mut rig).await;
    shots(&mut app, "tutorial_look");
    // Press: chapter 1 step 5 (two lit: the hint is the anchor).
    jump(&mut app, 0, 4);
    settle(&mut app, &mut rig).await;
    shots(&mut app, "tutorial_press");
    // Do: chapter 2 step 1, its filter prompt and chip lit.
    app.act(Action::Tutorial(TutorialCmd::Chapter(1)));
    settle(&mut app, &mut rig).await;
    shots(&mut app, "tutorial_do");
    // The map.
    if let Some(r) = app.state.tutorial.runner.as_mut() {
        r.done.extend([0, 1]);
        r.leads.insert(1);
    }
    app.keys("esc");
    app.act(Action::Tutorial(TutorialCmd::Start));
    settle(&mut app, &mut rig).await;
    shots(&mut app, "tutorial_map");
    // The last card.
    if let Some(r) = app.state.tutorial.runner.as_mut() {
        r.leads.extend([2, 3]);
        r.findings_made = 2;
    }
    app.state.overlay = Some(Overlay::Tutorial(Card {
        kind: CardKind::Last,
        row: 0,
    }));
    app.state.dirty = true;
    settle(&mut app, &mut rig).await;
    shots(&mut app, "tutorial_last");
    rig.shutdown(Duration::from_secs(3)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn snapshots_at_80x24() {
    snapshot_steps(80, 24).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn snapshots_at_160x45() {
    snapshot_steps(160, 45).await;
}

/// The screen, then the styled cells in colour and without colour.
fn shots_color_none(app: &mut App, name: &str) {
    insta::assert_snapshot!(name.to_owned(), app.screen());
    for (depth, tag) in [(Depth::TrueColor, "color"), (Depth::None, "none")] {
        insta::assert_snapshot!(format!("{name}_{tag}"), app.styled_at(depth));
    }
}

/// UX review: the `Not yet · …` line, a Do step's `✓`/`○` parts with one
/// done, and the three-row strip under 16 rows.
#[test]
fn snapshots_of_not_yet_the_parts_and_the_strip() {
    // A gated action on chapter 1 step 1: the `Not yet ·` line.
    let mut app = at(80, 24, 0, 0);
    app.act(Action::SwitchToRecast);
    shots_color_none(&mut app, "tutorial_not_yet_80x24");

    // Chapter 4 step 4 (change 3 to -3, then cast) in Recast: the first
    // part done.
    let mut app = App::sized(80, 24);
    app.lens();
    app.state.tutorial.label = Some("tutorial test".into());
    if let Some(r) = app.state.tutorial.runner.as_mut() {
        r.example = true;
    }
    app.act(Action::SwitchToRecast);
    jump(&mut app, 4, 3);
    if let Some(s) = app
        .state
        .tutorial
        .runner
        .as_mut()
        .and_then(|r| r.step.as_mut())
    {
        s.parts_done = vec![true, false];
    }
    app.state.dirty = true;
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("✓ change 3 to -3"), "{screen}");
    assert!(screen.contains("○ cast it"), "{screen}");
    shots_color_none(&mut app, "tutorial_parts_80x24");

    // 80×16: the strip right above the status line.
    let mut app = at(80, 16, 0, 4);
    shots_color_none(&mut app, "tutorial_strip_80x16");
}

// ---- QA review (Q6) ----------------------------------------------------------

/// The lens app, the tutorial *not* in the example project (a user's own
/// project: Q7 has not wired the example project yet).
fn own_project(w: u16, h: u16) -> App {
    let mut app = App::sized(w, h);
    app.lens();
    app
}

/// CQ-15: `Start the tutorial?` said the temporary project "comes back
/// after" and, on the next line, "will be deleted" (it comes back); the
/// example project's quit dialog said `Quit hexe?` · `Enter or Ctrl+Q
/// quits` while Enter went back to the earlier project.
#[test]
fn the_example_dialogs_say_what_confirming_really_does() {
    use crate::app::{EXAMPLE_LOST, TEMPORARY_LOST};
    let mut app = own_project(80, 24);
    app.state.project.temporary = true;
    app.state.project.name = "temporary".into();
    app.act(Action::Tutorial(TutorialCmd::Start));
    let screen = app.screen();
    assert!(
        screen.contains("temporary is closed and comes back after."),
        "{screen}"
    );
    assert!(!screen.contains(TEMPORARY_LOST), "{screen}");
    app.keys("esc");

    let dialog = |app: &App| match &app.state.overlay {
        Some(Overlay::Dialog(d)) => d.clone(),
        other => panic!("the quit dialog: {other:?}"),
    };
    // Entered from a project: confirming goes back to it.
    let mut app = own_project(80, 24);
    app.state.project.temporary = true;
    app.state
        .start_example(Some("/d/temporary/20261129-ab12cd".into()), false);
    app.act(Action::Quit);
    let d = dialog(&app);
    assert_eq!(d.title, "Leave the example project?");
    assert_eq!(d.confirm, "Go back");
    assert!(d.keys.contains("goes back to temporary"), "{}", d.keys);
    assert!(!d.keys.contains("quits"), "{}", d.keys);
    assert!(d.message.iter().any(|m| m == EXAMPLE_LOST), "{d:?}");
    assert!(!d.message.iter().any(|m| m == TEMPORARY_LOST), "{d:?}");
    let screen = app.screen();
    assert!(screen.contains("Leave the example project?"), "{screen}");
    assert!(!screen.contains("Quit hexe?"), "{screen}");
    // And it does: the loop ends for `main` to restart into the way back.
    app.keys("enter");
    assert!(app.state.should_quit);
    app.state.example_on_quit();
    assert_eq!(
        app.state.example_exit,
        Some(crate::app::example_app::ExampleExit::Leave)
    );

    // Started with `hexe --example`: nothing to go back to, it quits.
    let mut app = own_project(80, 24);
    app.state.project.temporary = true;
    app.state.start_example(None, false);
    app.act(Action::Quit);
    let d = dialog(&app);
    assert_eq!(d.title, "Quit hexe?");
    assert_eq!(d.confirm, "Quit");
    assert!(d.keys.contains("quits"), "{}", d.keys);
    assert!(d.message.iter().any(|m| m == EXAMPLE_LOST), "{d:?}");
}

/// CQ-14: the example project runs its proxy on its own address
/// (`tour-demo.md` §2), whatever `[proxy] listen` says. Where the address
/// is named, that is now said.
#[test]
fn the_example_project_says_its_proxy_address_is_its_own() {
    use crate::engine::notice::{EngineNotice, ListenerState};
    let running = |port: u16| {
        EngineNotice::Listener(ListenerState::Running(std::net::SocketAddr::from((
            [127, 0, 0, 1],
            port,
        ))))
    };
    let mut app = own_project(80, 24);
    app.state.proxy.configured = "127.0.0.1:28080".into();
    app.state.project.temporary = true;
    app.state.start_example(None, false);
    app.state.handle_notice(running(8080));
    assert_eq!(
        app.state.proxy.status_line,
        "Proxy listening on 127.0.0.1:8080 · the example project's own, not [proxy] listen"
    );
    app.act(Action::Quit);
    let screen = app.screen();
    assert!(
        screen.contains("The example's own proxy on 127.0.0.1:8080 will stop"),
        "{screen}"
    );
    // The configured address, or no example project: nothing to say.
    let mut app = own_project(80, 24);
    app.state.proxy.configured = "127.0.0.1:8080".into();
    app.state.start_example(None, false);
    app.state.handle_notice(running(8080));
    assert_eq!(
        app.state.proxy.status_line,
        "Proxy listening on 127.0.0.1:8080"
    );
    let mut app = own_project(80, 24);
    app.state.proxy.configured = "127.0.0.1:28080".into();
    app.state.handle_notice(running(8080));
    assert!(!app.state.proxy.example_own);
}

#[test]
fn outside_the_example_project_the_sending_chapters_are_skipped() {
    // Replaying Recast (chapter 4) from the map: Insertion points instead,
    // and the user is told why. Nothing is cast at their own targets.
    let mut app = own_project(80, 24);
    app.act(Action::Tutorial(TutorialCmd::Chapter(4)));
    assert_eq!(on(&app), Some((5, 0)));
    assert!(
        app.toast().contains("Recast needs the example project"),
        "{}",
        app.toast()
    );
    // Skip from Insertion points does not land on Scan (chapter 6).
    app.act(Action::Tutorial(TutorialCmd::Skip));
    assert_eq!(on(&app), Some((7, 0)));
    assert!(app.toast().contains("Scan needs the example project"));
    // Continue from a remembered sending chapter: skipped too.
    let mut app = own_project(80, 24);
    if let Some(r) = app.state.tutorial.runner.as_mut() {
        r.left_at = Some(Position {
            chapter: 4,
            step: 2,
        });
    }
    app.act(Action::Tutorial(TutorialCmd::Card(
        crate::tutorial::CardButton::Continue,
    )));
    assert_eq!(on(&app), Some((5, 0)));
    // Finishing chapter 3 goes on to the Map (U9), never to Recast.
    let mut app = own_project(80, 24);
    app.act(Action::Tutorial(TutorialCmd::Chapter(2)));
    let steps = app
        .state
        .tutorial
        .runner
        .as_ref()
        .map_or(0, |r| r.data.chapters[2].steps.len());
    jump(&mut app, 2, steps);
    app.act(Action::Tutorial(TutorialCmd::Next));
    assert_eq!(on(&app), Some((3, 0)));
    // Finishing the Map goes on to Insertion points, not to Recast.
    let steps = app
        .state
        .tutorial
        .runner
        .as_ref()
        .map_or(0, |r| r.data.chapters[3].steps.len());
    jump(&mut app, 3, steps);
    app.act(Action::Tutorial(TutorialCmd::Next));
    assert_eq!(on(&app), Some((5, 0)));
}

#[test]
fn a_sending_script_is_refused_outside_the_example_project() {
    let mut app = own_project(80, 24);
    assert!(!app.state.tutorial_script_may_send("recast.cast"));
    assert!(!app.state.tutorial_script_may_send("insertion.scan"));
    assert!(app.state.tutorial_script_may_send("nav.down"));
    if let Some(r) = app.state.tutorial.runner.as_mut() {
        r.example = true;
    }
    assert!(app.state.tutorial_script_may_send("recast.cast"));
}

#[test]
fn the_keys_that_stop_something_are_never_gated() {
    use crate::action::ApprenticeCmd;
    let mut app = at(80, 24, 0, 0);
    for a in [
        Action::ToggleIntercept,
        Action::Apprentice(ApprenticeCmd::DenySend),
        Action::Apprentice(ApprenticeCmd::Halt),
    ] {
        assert!(!app.state.tutorial_blocks(&a), "{a:?} gated");
    }
    // The Apprentice window opens (where its sends are answered) and
    // pauses the tutorial; the window works normally.
    app.act(Action::Apprentice(ApprenticeCmd::Toggle));
    assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
    assert!(app.state.tutorial_paused());
    assert!(app.state.tutorial.running());
}

#[test]
fn after_a_panic_in_the_gate_the_gate_is_off() {
    let mut app = at(80, 24, 0, 0);
    app.state.tutorial.panic_next = true;
    // The gate's own check panics: contained, the action is not blocked.
    assert!(!app.state.tutorial_blocks(&Action::SwitchToRecast));
    assert!(!app.state.tutorial.running());
    assert!(app.toast().starts_with("Tutorial stopped"));
    // Nothing is left half-gated: a step-gated action runs now.
    app.act(Action::SwitchToRecast);
    assert_eq!(app.active(), crate::tools::ToolId::Recast);
}

#[test]
fn a_panic_drawing_the_callout_or_a_card_ends_the_tutorial_not_the_app() {
    let mut app = at(80, 24, 0, 0);
    app.state.tutorial.panic_render.set(true);
    app.state.dirty = true;
    app.settle();
    app.state.tutorial.panic_render.set(false);
    app.settle();
    assert!(!app.state.tutorial.running());
    assert!(
        app.toast().starts_with("Tutorial stopped"),
        "{}",
        app.toast()
    );
    app.act(Action::SwitchToRecast);
    assert_eq!(app.active(), crate::tools::ToolId::Recast, "not gated");

    // The map card.
    let mut app = own_project(80, 24);
    app.state.start_example(None, false);
    if let Some(r) = app.state.tutorial.runner.as_mut() {
        r.done.insert(0);
    }
    app.act(Action::Tutorial(TutorialCmd::Start));
    assert!(matches!(app.state.overlay, Some(Overlay::Tutorial(_))));
    app.state.tutorial.panic_render.set(true);
    app.state.dirty = true;
    app.settle();
    app.state.tutorial.panic_render.set(false);
    app.settle();
    assert!(app.state.overlay.is_none(), "the card closed");
    assert!(
        app.toast().starts_with("Tutorial stopped"),
        "{}",
        app.toast()
    );
}

// ---- Q7: the example project --------------------------------------------------

/// Outside the example project `tutorial.start` asks to switch there first
/// (`tour.md` §4.1); `Restart` ends the loop for `main` to restart into it
/// with the tutorial, `Without sending` runs it here with the sending
/// chapters skipped, `Cancel` does nothing.
#[test]
fn starting_outside_the_example_project_asks_to_switch() {
    use crate::app::example_app::ExampleExit;
    let mut app = own_project(80, 24);
    app.act(Action::Tutorial(TutorialCmd::Start));
    assert!(!app.state.tutorial.running());
    let screen = app.screen();
    assert!(screen.contains("Start the tutorial?"), "{screen}");
    assert!(screen.contains("Without sending"), "{screen}");
    // QA-2406: the button is explained where it appears, whole.
    for line in crate::app::example_app::WITHOUT_SENDING_LINES {
        assert!(screen.contains(line), "{line}: {screen}");
    }
    // Cancel: nothing.
    app.keys("esc");
    assert!(app.state.overlay.is_none());
    assert!(app.state.example_exit.is_none() && !app.state.should_quit);
    // Restart: into the example project, the tutorial there.
    app.act(Action::Tutorial(TutorialCmd::Start));
    app.keys("enter");
    assert_eq!(
        app.state.example_exit,
        Some(ExampleExit::Enter { tutorial: true })
    );
    assert!(app.state.should_quit);
    // Without sending: here, from chapter 1; Recast and Scan are skipped.
    let mut app = own_project(80, 24);
    app.act(Action::Tutorial(TutorialCmd::Start));
    app.keys("w");
    assert!(app.state.example_exit.is_none());
    assert_eq!(on(&app), Some((0, 0)));
    assert!(!app
        .state
        .tutorial
        .runner
        .as_ref()
        .is_some_and(|r| r.example));
}

/// The example project's engine notice switches the sending chapters on,
/// and the status line reads the example label, only while the shop runs
/// under the loopback-only policy.
#[test]
fn the_example_notice_switches_the_sending_chapters_on_only_when_caged() {
    use crate::engine::example::{ExampleInfo, ExampleUpdate, LABEL};
    use crate::engine::EngineNotice;
    let mut app = own_project(80, 24);
    app.state.start_example(None, false);
    let shop = std::net::SocketAddr::from(([127, 0, 0, 1], 9000));
    let mut info = ExampleInfo {
        shop: Some(shop),
        proxy: None,
        seeded: None,
        degraded: None,
        loopback_only: true,
        full: false,
    };
    let example = |app: &App| {
        app.state
            .tutorial
            .runner
            .as_ref()
            .is_some_and(|r| r.example)
    };
    app.state
        .handle_notice(EngineNotice::Example(ExampleUpdate::Ready(info.clone())));
    assert!(example(&app));
    assert_eq!(app.state.tutorial.label.as_deref(), Some(LABEL));
    assert_eq!(
        app.state.example_rail_name().as_deref(),
        Some("example :9000")
    );
    // No shop (it did not start): nothing sends.
    info.shop = None;
    app.state
        .handle_notice(EngineNotice::Example(ExampleUpdate::Degraded(info.clone())));
    assert!(!example(&app));
    // A policy that is not loopback-only never reads "nothing leaves".
    info.shop = Some(shop);
    info.loopback_only = false;
    app.state
        .handle_notice(EngineNotice::Example(ExampleUpdate::Ready(info)));
    assert_eq!(app.state.tutorial.label, None);
    assert!(!example(&app));
}

/// In the example project the features that could leave the machine say
/// why they do not run.
#[test]
fn the_example_project_refuses_what_could_leave_the_machine() {
    use crate::action::{ApprenticeCmd, JobsCmd, OastCmd};
    let mut app = own_project(80, 24);
    app.state.start_example(None, false);
    for a in [
        Action::Apprentice(ApprenticeCmd::Start),
        Action::Apprentice(ApprenticeCmd::StartTier2),
        Action::Oast(OastCmd::CopyPayload),
        Action::Jobs(JobsCmd::New),
        Action::ProjectSaveAs,
    ] {
        app.act(a.clone());
        assert!(
            app.toast().contains("unavailable in the example project"),
            "{a:?}: {}",
            app.toast()
        );
    }
    // Outside it, the same action does its usual thing (no such toast).
    let mut own = own_project(80, 24);
    own.act(Action::Jobs(JobsCmd::New));
    assert!(!own.toast().contains("example project"), "{}", own.toast());
}

/// `example.open` asks before restarting; `example.close` asks before going
/// back; quitting the example project leaves it (tour-demo note §1).
#[test]
fn opening_and_closing_the_example_project_ask_first() {
    use crate::app::example_app::ExampleExit;
    let back = std::path::PathBuf::from("/srv/projects/mine");
    let mut app = own_project(80, 24);
    app.act(Action::ExampleClose);
    assert!(app.toast().contains("not the example project"));
    app.act(Action::ExampleOpen);
    assert!(
        app.screen().contains("Open the example project?"),
        "{}",
        app.screen()
    );
    app.keys("enter");
    assert_eq!(
        app.state.example_exit,
        Some(ExampleExit::Enter { tutorial: false })
    );
    let mut ex = own_project(80, 24);
    ex.state.start_example(Some(back.clone()), false);
    ex.act(Action::ExampleOpen);
    assert!(ex.toast().contains("This is the example project"));
    ex.act(Action::ExampleClose);
    assert!(
        ex.screen().contains("Close the example project?"),
        "{}",
        ex.screen()
    );
    ex.keys("enter");
    assert_eq!(ex.state.example_exit, Some(ExampleExit::Leave));
    let mut q = own_project(80, 24);
    q.state.start_example(Some(back), false);
    q.state.example_on_quit();
    assert_eq!(q.state.example_exit, Some(ExampleExit::Leave));
}

/// The tutorial's small example project and the full one each offer to
/// restart into the other; the tutorial never runs on the full one's rows.
#[test]
fn the_two_example_projects_lead_to_each_other() {
    use crate::app::example_app::ExampleExit;
    use crate::engine::example::{ExampleInfo, ExampleUpdate};
    use crate::engine::EngineNotice;
    let inside = |full: bool| {
        let mut app = own_project(80, 24);
        app.state.start_example(None, false);
        app.state
            .handle_notice(EngineNotice::Example(ExampleUpdate::Ready(ExampleInfo {
                shop: Some(std::net::SocketAddr::from(([127, 0, 0, 1], 9000))),
                proxy: None,
                seeded: None,
                degraded: None,
                loopback_only: true,
                full,
            })));
        app
    };
    for (full, action, title) in [
        (
            true,
            Action::Tutorial(TutorialCmd::Start),
            "Start the tutorial?",
        ),
        (false, Action::ExampleOpen, "Open the example project?"),
    ] {
        let mut app = inside(full);
        app.act(action);
        assert!(!app.state.tutorial.running());
        let screen = app.screen();
        assert!(screen.contains(title), "{screen}");
        assert!(screen.contains("are discarded"), "{screen}");
        assert!(!screen.contains("Without sending"), "{screen}");
        app.keys("enter");
        assert_eq!(
            app.state.example_exit,
            Some(ExampleExit::Enter { tutorial: full })
        );
    }
    // Each one's own action stays here.
    let mut app = inside(true);
    app.act(Action::ExampleOpen);
    assert!(app.toast().contains("This is the example project"));
    let mut app = inside(false);
    app.act(Action::Tutorial(TutorialCmd::Start));
    assert!(app.state.example_exit.is_none());
    assert_eq!(on(&app), Some((0, 0)));
}

/// QA-2054 remainder: at 80×24 the navigation menu is taller than the room
/// above or below it, so the callout goes beside it or shrinks to one line
/// on a free row; it never covers the menu's rows or the lit anchor.
#[test]
fn the_callout_never_covers_the_navigation_menu_or_its_lit_row() {
    let ch = crate::tutorial::model::builtin()
        .and_then(|t| t.chapters.iter().position(|c| c.id == "getting-around"))
        .unwrap_or_else(|| panic!("no chapter getting-around"));
    for (w, h) in [
        (80, 24),
        (80, 20),
        (80, 18),
        (120, 18),
        (100, 30),
        (160, 45),
    ] {
        let mut app = at(w, h, ch, 0);
        app.keys("ctrl+g");
        assert_eq!(on(&app), Some((ch, 1)), "{w}x{h}:\n{}", app.screen());
        let named = |want: crate::tutorial::anchor::Region| {
            app.hits()
                .named()
                .iter()
                .rev()
                .find(|(_, n)| *n == want)
                .map(|(r, _)| *r)
        };
        let callout = named(crate::tutorial::anchor::Region::Callout)
            .unwrap_or_else(|| panic!("{w}x{h}: no callout:\n{}", app.screen()));
        // The menu's frame: the first overlay region drawn (the callout's
        // comes after it).
        let menu = app
            .hits()
            .regions()
            .iter()
            .find(|(r, t)| *t == HitTarget::Overlay && *r != callout)
            .map(|(r, _)| *r)
            .unwrap_or_else(|| panic!("{w}x{h}: no menu:\n{}", app.screen()));
        assert!(
            !callout.intersects(menu),
            "{w}x{h}: callout {callout:?} over menu {menu:?}:\n{}",
            app.screen()
        );
        let (mx, my) = app
            .find(|t| *t == HitTarget::Button(Box::new(crate::shell::lens::Lens::Map.go_action())));
        assert!(
            !callout.contains(ratatui::layout::Position::new(mx, my)),
            "{w}x{h}: the lit row is covered"
        );
        // The step still reads and its buttons still work by mouse.
        let screen = app.screen();
        assert!(screen.contains("Each name has one"), "{w}x{h}:\n{screen}");
        for cmd in [TutorialCmd::Back, TutorialCmd::Skip] {
            let _ = find_button(&app, cmd);
        }
        let _ = find_button(&app, TutorialCmd::ShowMe);
        if matches!((w, h), (80, 24) | (80, 18) | (120, 18)) {
            crate::testkit::assert_screen!(app, "tutorial_callout_and_the_go_menu");
        }
    }
}

/// Opens a list of `n` checks over the step on screen, as its key does;
/// row `lit` is the check the step names.
fn open_checks(app: &mut App, n: usize, lit: Option<usize>) {
    let rows: Vec<crate::menu::Entry> = (0..n)
        .map(|check| {
            let name = if lit == Some(check) {
                "Reflected input".to_owned()
            } else {
                format!("Another check, number {check}")
            };
            crate::menu::Item::new(Action::InsertionScan { check })
                .label(format!("Quick scan for {name}"))
                .into()
        })
        .collect();
    let mut menu = Menu::new(rows);
    menu.anchor = Some(ratatui::layout::Position::new(18, 3));
    menu.select_first();
    app.state.overlay = Some(Overlay::Menu(menu));
    app.state.tutorial_select_lit();
    app.state.dirty = true;
    app.settle();
}

/// The rows of the open list on screen: index and cells.
fn menu_rows(app: &App) -> Vec<(usize, ratatui::layout::Rect)> {
    app.hits()
        .lowered()
        .filter_map(|(r, t)| match t {
            HitTarget::MenuRow { level: 0, row } => Some((*row, r)),
            _ => None,
        })
        .collect()
}

/// Row `lit` of the open list is on screen, lit and highlighted (`Enter`
/// runs it); the callout covers no row and cuts none of its own words.
fn lit_row_in_sight(app: &App, lit: usize, case: &str) {
    let screen = app.screen();
    let note = |want: usize| {
        app.hits()
            .notes_for(TUTORIAL_NOTE)
            .find_map(|(slot, n)| match n {
                crate::hit::LayoutNote::Area(r) if slot == want => Some(r),
                _ => None,
            })
    };
    let drawn = menu_rows(app).into_iter().find(|(row, _)| *row == lit);
    assert!(drawn.is_some(), "{case}: off the page\n{screen}");
    let drawn = drawn.map(|(_, r)| r);
    assert_eq!(note(ANCHOR_SLOT), drawn, "{case}: not lit\n{screen}");
    let on = match &app.state.overlay {
        Some(Overlay::Menu(m)) => m.selected_action(),
        _ => None,
    };
    let want = Some(Action::InsertionScan { check: lit });
    assert_eq!(on, want, "{case}: not highlighted\n{screen}");
    let covered = crate::tutorial::headless_tests::callout_clear(app, case);
    assert!(covered.is_empty(), "{}", covered.join("\n"));
    let c = note(CALLOUT_SLOT).unwrap_or_default();
    let (x, w) = (usize::from(c.x), usize::from(c.width));
    let mut said = screen
        .lines()
        .skip(usize::from(c.y))
        .take(usize::from(c.height))
        .flat_map(|l| l.chars().skip(x).take(w));
    assert!(said.all(|ch| ch != '…'), "{case}: words cut\n{screen}");
}

/// The Scan step's list outgrew 80×24 (18 checks, then 22) and the callout
/// fell on the row to choose. At every size and length: the list opens with
/// that row in sight and highlighted; no row moves by one arrow key, under
/// the pointer (also where ten arrow keys or `Home` moved the page,
/// QA-MENU-1) or by a line the callout adds; a refused row, clicked or run
/// from the far end, brings the highlight back. A list with no lit row is
/// not covered either, and without the tutorial it has the whole height
/// (MENU-04).
#[test]
fn the_scan_list_shows_its_lit_row_at_every_size_and_length() {
    let ch = crate::tutorial::model::builtin()
        .and_then(|t| t.chapters.iter().position(|c| c.id == "scan"))
        .unwrap_or_else(|| panic!("no chapter scan"));
    for (w, h) in [
        (60, 16),
        (80, 18),
        (80, 20),
        (80, 24),
        (100, 30),
        (120, 40),
        (160, 45),
    ] {
        for n in [18, 22, 40] {
            let case = format!("{w}x{h}, {n} checks");
            // Last but one, where the built-in checks put it.
            let lit = n - 2;
            let mut app = at(w, h, ch, 1);
            open_checks(&mut app, n, Some(lit));
            lit_row_in_sight(&app, lit, &case);
            let rows = menu_rows(&app);
            let (Some((_, first)), Some((_, last))) = (rows.first(), rows.last()) else {
                panic!("{case}: no rows\n{}", app.screen());
            };
            app.keys("up");
            assert_eq!(menu_rows(&app), rows, "{case}: moved by a key");
            for r in [last, first] {
                app.hover(r.x + 2, r.y);
                assert_eq!(menu_rows(&app), rows, "{case}: moved by the pointer");
            }
            app.click(first.x + 2, first.y);
            let screen = app.screen();
            assert!(screen.contains("Not that one"), "{case}\n{screen}");
            lit_row_in_sight(&app, lit, &format!("{case}, a refused click"));
            for keys in ["up up up up up up up up up up", "home"] {
                app.keys(keys);
                let page = menu_rows(&app);
                for (row, r) in [page[page.len() - 1], page[page.len() / 2]] {
                    app.hover(r.x + 2, r.y);
                    assert_eq!(menu_rows(&app), page, "{case}: {keys}, hover on {row}");
                    app.press(r.x + 2, r.y);
                    assert_eq!(menu_rows(&app), page, "{case}: {keys}, press on {row}");
                    // Off the list: the release runs nothing.
                    app.release(0, 0);
                }
            }
            app.keys("home enter");
            lit_row_in_sight(&app, lit, &format!("{case}, a refused Enter"));
            let runner = app.state.tutorial.runner.as_mut();
            if let Some(s) = runner.and_then(|r| r.step.as_mut()) {
                s.said = Some("Listed the checks · that is Enter".to_owned());
                s.stuck = true;
            }
            app.state.tutorial.dead_keys = crate::tutorial::DEAD_KEYS;
            app.state.dirty = true;
            app.settle();
            lit_row_in_sight(&app, lit, &format!("{case}, every line"));
            assert_eq!(menu_rows(&app), rows, "{case}: moved by the callout");
        }
        // At a point the named check does not fit.
        let mut app = at(w, h, ch, 1);
        open_checks(&mut app, 40, None);
        let case = format!("{w}x{h}, no lit row");
        let covered = crate::tutorial::headless_tests::callout_clear(&app, &case);
        assert!(covered.is_empty(), "{}", covered.join("\n"));
        app.state.tutorial.runner = None;
        app.state.dirty = true;
        app.settle();
        let screen = ratatui::layout::Rect::new(0, 0, w, h);
        let area = crate::shell::top_panel::overlay_area(screen);
        // The status line and the list's frame.
        let whole = usize::from(area.height - 3).min(40);
        assert_eq!(menu_rows(&app).len(), whole, "{w}x{h}\n{}", app.screen());
    }
}

/// QA-2404 (third playtest): during the tutorial its own status line hid
/// every toast, so "Create finding from this" looked like it did nothing
/// (and a refused one said nothing). A live toast now takes the label's
/// place in the tutorial's line; when it expires the label is back.
#[test]
fn a_toast_shows_in_the_tutorial_status_line() {
    let mut app = at(120, 40, 0, 0);
    let (_, h) = app.size();
    let status = |app: &App| {
        app.screen()
            .lines()
            .nth(usize::from(h) - 1)
            .unwrap_or_default()
            .to_owned()
    };
    assert!(status(&app).contains("tutorial test"), "{}", status(&app));
    app.state.toast(
        "Created F-3 · Alt+Shift+F goes there",
        crate::toast::ToastLevel::Success,
    );
    app.state.dirty = true;
    app.settle();
    let line = status(&app);
    assert!(line.contains("Tutorial │ ✓ Created F-3"), "{line}");
    app.tick(10_000);
    app.settle();
    assert!(status(&app).contains("tutorial test"), "{}", status(&app));
}

/// UX-03-06 #1: skipping a chapter (or leaving the tutorial) ends any mode;
/// the status line never shows a mode outside it.
#[test]
fn a_skipped_chapter_leaves_no_mode_on() {
    use crate::shell::quick_menu::ShellMode;
    let mut app = own_project(120, 40);
    app.act(Action::Tutorial(TutorialCmd::Chapter(5)));
    app.state.mode = Some(ShellMode::MarkRows);
    app.act(Action::Tutorial(TutorialCmd::Skip));
    assert_eq!(app.state.mode, None);
    assert!(app.state.insertion.is_none());
    app.state.mode = Some(ShellMode::MarkRows);
    app.state.tutorial_leave();
    assert_eq!(app.state.mode, None);
}

/// Playtest B4: the last card offers HEXE's own browser first, the user's
/// own second; Tab walks the buttons and Enter runs the selected one.
#[test]
fn the_last_card_offers_hexes_browser_before_the_manual_setup() {
    use crate::onboarding::BrowserOffer;
    use crate::tutorial::{last_buttons, last_selected};
    let last = |app: &mut App| {
        app.state.overlay = Some(Overlay::Tutorial(Card {
            kind: CardKind::Last,
            row: 0,
        }));
        app.state.dirty = true;
        app.settle();
    };
    let mut app = at(80, 24, 0, 0);
    last(&mut app);
    let screen = app.screen();
    let own = screen.find("[ Open HEXE's browser ]");
    let manual = screen.find("[ Set up my own browser ]");
    let keep = screen.find("[ Keep exploring ]");
    assert!(
        matches!((own, manual, keep), (Some(a), Some(b), Some(c)) if a < b && b < c),
        "{screen}"
    );
    assert!(screen.contains("[ Open a project ]"), "{screen}");
    assert!(screen.contains("Enter keep exploring"), "{screen}");
    // Both offers are click targets.
    let _ = find_button(&app, TutorialCmd::Card(CardButton::OpenBrowser));
    let _ = find_button(&app, TutorialCmd::Card(CardButton::SetUpBrowser));
    // Tab: Open a project, then the offers, then back.
    let mut walked = Vec::new();
    for _ in 0..4 {
        app.keys("tab");
        let Some(Overlay::Tutorial(card)) = app.state.overlay else {
            panic!("the card closed");
        };
        walked.push(last_selected(card.row, true));
    }
    assert_eq!(
        walked,
        [
            CardButton::OpenProject,
            CardButton::OpenBrowser,
            CardButton::SetUpBrowser,
            CardButton::KeepExploring
        ]
    );
    app.keys("tab tab");
    assert!(
        app.screen().contains("Enter open HEXE's browser"),
        "{}",
        app.screen()
    );
    // Shift+Tab goes back.
    app.keys("shift+tab");
    assert!(
        app.screen().contains("Enter open a project"),
        "{}",
        app.screen()
    );
    // No browser to start: said plainly, the setup leads, no dead button.
    let mut app = at(80, 24, 0, 0);
    app.state.browser_offer =
        BrowserOffer::Unavailable("no Chromium found on this machine".to_owned());
    last(&mut app);
    let screen = app.screen();
    assert!(
        screen.contains("HEXE's own browser cannot start here: no Chromium found"),
        "{screen}"
    );
    assert!(!screen.contains("[ Open HEXE's browser ]"), "{screen}");
    assert!(screen.contains("[ Set up my own browser ]"), "{screen}");
    assert_eq!(
        last_buttons(false),
        (
            vec![
                CardButton::SetUpBrowser,
                CardButton::KeepExploring,
                CardButton::OpenProject
            ],
            1
        )
    );
    assert_eq!(last_selected(0, false), CardButton::KeepExploring);
    // The engine's answer is what sets the offer.
    let mut app = at(80, 24, 0, 0);
    app.state
        .handle_notice(crate::engine::EngineNotice::Browser(
            crate::engine::browser::BrowserNotice::Probed(Err("no graphical display".to_owned())),
        ));
    assert_eq!(
        app.state.browser_offer,
        BrowserOffer::Unavailable("no graphical display".to_owned())
    );
    app.state
        .handle_notice(crate::engine::EngineNotice::Browser(
            crate::engine::browser::BrowserNotice::Probed(Ok(())),
        ));
    assert_eq!(app.state.browser_offer, BrowserOffer::Available);
}
