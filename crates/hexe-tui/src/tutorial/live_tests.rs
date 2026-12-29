//! Q8 through the whole app: the first-start question's paths, live tips
//! (moments, three showings, `Don't show again`, never over an overlay or
//! in the tutorial, any key carries on and still does its job), first-visit
//! tours (only with content, once, by mode), practice ticking off, chapter
//! 7's preview layer (restored on a panic, the file untouched), Settings ›
//! Tutorial, and the snapshots of storyboards A and E.

use super::*;
use crate::testkit::App;
use crate::theme::Depth;
use crate::tutorial::model::{tours, Moment};
use crate::tutorial::{Card, CardButton, CardKind, Mode, Position};

/// The lens app on a real config directory holding `text`, drawn.
fn app_with(w: u16, h: u16, text: &str) -> (App, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(dir.path().join(crate::config::CONFIG_FILE), text)
        .unwrap_or_else(|e| panic!("{e}"));
    let config = crate::config::load(dir.path()).unwrap_or_else(|e| panic!("{e}"));
    let mut app = App::sized(w, h);
    let _ = app.state.config_loaded(&std::sync::Arc::new(config), true);
    app.lens();
    app.state.live_share();
    // These tests offer moments directly: the user has acted already (the
    // QA-2013 rule, no tip before the first action, has its own test).
    app.state.tutorial.user_acted = true;
    app.settle();
    (app, dir)
}

fn question_up(app: &App) -> bool {
    matches!(
        app.state.overlay,
        Some(Overlay::Tutorial(Card {
            kind: CardKind::Question,
            ..
        }))
    )
}

fn walk_up(app: &App) -> bool {
    matches!(app.state.overlay, Some(Overlay::Walkthrough(_)))
}

/// The first start up to the question: the statement acknowledged, "Your
/// terminal" and "Your colours" closed.
fn to_question(app: &mut App) {
    app.state.open_walkthrough();
    app.settle();
    app.act(Action::Walkthrough(crate::onboarding::WalkCmd::Next));
    app.settle();
    // FIRSTRUN: "Your setup" stands between the statement and the
    // question (where a config directory can remember it).
    if matches!(app.state.overlay, Some(Overlay::Setup(_))) {
        app.keys("esc");
        // Its closing toast (held under the question) is not what these
        // tests are about.
        app.state.setup_toast_later = None;
        app.settle();
    }
    if matches!(app.state.overlay, Some(Overlay::Terminal(_))) {
        app.keys("esc");
        app.settle();
    }
    // "Your colours" comes between "Your terminal" and the question.
    if matches!(app.state.overlay, Some(Overlay::Colours(_))) {
        app.keys("esc");
        app.settle();
    }
}

// ---- the first-start question ---------------------------------------------

#[test]
fn the_question_follows_the_statement_and_your_terminal() {
    let (mut app, _dir) = app_with(80, 24, "");
    to_question(&mut app);
    assert!(question_up(&app), "{}", app.screen());
    let screen = app.screen();
    assert!(screen.contains("Welcome to HEXE"), "{screen}");
    assert!(screen.contains("decide later"), "{screen}");
    assert!(app.state.tutorial.progress.question_pending);
}

#[test]
fn tips_only_writes_the_mode_and_goes_on_with_the_walkthrough() {
    let (mut app, _dir) = app_with(80, 24, "");
    to_question(&mut app);
    app.keys("down enter");
    app.settle();
    assert_eq!(app.state.tutorial.mode, Mode::Tips);
    assert!(app.state.tutorial.mode_set);
    assert!(app.state.tutorial.progress.answered);
    assert!(!app.state.tutorial.progress.question_pending);
    assert!(walk_up(&app), "the certificate steps follow");
    // No engine yet: the write waits for it (J5 queue, never the UI thread).
    assert_eq!(
        app.state.tutorial.mode_write,
        Some(tutorial_app::ModeWrite::Pending(Mode::Tips))
    );
}

#[test]
fn no_tutorial_turns_tips_and_tours_off_and_never_asks_again() {
    let (mut app, _dir) = app_with(80, 24, "");
    to_question(&mut app);
    // The row's number chooses (storyboard A), then the button.
    app.keys("3");
    app.settle();
    let (x, y) = app.find(|t| {
        *t == HitTarget::Button(Box::new(Action::Tutorial(TutorialCmd::Card(
            CardButton::Start,
        ))))
    });
    app.click(x, y);
    app.settle();
    assert_eq!(app.state.tutorial.mode, Mode::Off);
    assert!(!app.state.question_due());
    app.state.overlay = None;
    app.state.offer_tip(Moment::DeadKeys);
    assert_eq!(app.state.tutorial.tip, None, "no tips in mode off");
}

#[test]
fn full_asks_to_restart_into_the_example_project() {
    let (mut app, _dir) = app_with(80, 24, "");
    to_question(&mut app);
    app.keys("enter");
    app.settle();
    assert_eq!(app.state.tutorial.mode, Mode::Full);
    let Some(Overlay::Dialog(d)) = &app.state.overlay else {
        panic!("the switch question: {}", app.screen());
    };
    assert_eq!(d.title, "Start the tutorial?");
    assert!(
        !walk_up(&app),
        "the certificate steps wait for the last card"
    );
}

#[test]
fn esc_decides_later_and_the_question_returns_at_the_next_start() {
    let (mut app, _dir) = app_with(80, 24, "");
    to_question(&mut app);
    app.keys("esc");
    app.settle();
    assert!(walk_up(&app), "the walkthrough goes on");
    assert!(app.state.tutorial.mode_write.is_none(), "nothing written");
    let progress = app.state.tutorial.progress.clone();
    // The next start: no walkthrough (seen), the question again.
    let (mut next, _dir2) = app_with(80, 24, "[startup]\nwalkthrough_seen = true\n");
    next.state.tutorial.progress = progress;
    next.state.question_at_start();
    assert!(question_up(&next));
}

#[test]
fn an_existing_user_is_not_asked_and_behaves_as_tips() {
    let (mut app, _dir) = app_with(80, 24, "[startup]\nwalkthrough_seen = true\n");
    app.state.question_at_start();
    assert!(!question_up(&app));
    assert_eq!(app.state.tutorial.mode, Mode::Tips);
    // Reopening the walkthrough and acknowledging asks nothing either.
    to_question(&mut app);
    assert!(!question_up(&app));
}

// ---- live tips ------------------------------------------------------------------

fn tip_id(app: &App) -> Option<&'static str> {
    app.state
        .tutorial
        .tip
        .and_then(|i| crate::tutorial::model::tips().get(i))
        .map(|t| t.id.as_str())
}

#[test]
fn a_tip_shows_at_most_three_times_and_never_after_dont_show_again() {
    let (mut app, _dir) = app_with(80, 24, "");
    for n in 1..=3u8 {
        app.state.offer_tip(Moment::InterceptOn);
        assert_eq!(tip_id(&app), Some("held"), "showing {n}");
        app.settle(); // drawn: counted
        app.act(Action::Tutorial(TutorialCmd::TipOk));
        assert_eq!(app.state.tutorial.progress.tips["held"].shown, n);
    }
    app.state.offer_tip(Moment::InterceptOn);
    assert_eq!(tip_id(&app), None, "a fourth time never");
    // Don't show again by keyboard: the palette route the strip names.
    // Opening the palette keeps the tip, and the action hides that tip.
    app.state.offer_tip(Moment::DeadKeys);
    app.act(Action::CommandPalette);
    assert!(matches!(app.state.overlay, Some(Overlay::Palette(_))));
    assert_eq!(tip_id(&app), Some("dead-keys"), "under the palette");
    app.act(Action::Tutorial(TutorialCmd::TipNever));
    assert!(app.state.tutorial.progress.tips["dead-keys"].dismissed);
    app.state.offer_tip(Moment::DeadKeys);
    assert_eq!(tip_id(&app), None);
}

/// QA-1934: `tip.dismiss_forever` acts on the tip on screen only, never
/// on one shown and closed earlier.
#[test]
fn dont_show_again_never_hides_a_tip_that_is_gone() {
    let (mut app, _dir) = app_with(80, 24, "");
    app.state.offer_tip(Moment::CurlPasted);
    app.keys("down");
    assert_eq!(tip_id(&app), None, "a key carried on");
    app.act(Action::Tutorial(TutorialCmd::TipNever));
    assert!(
        app.state
            .tutorial
            .progress
            .tips
            .get("curl")
            .is_none_or(|m| !m.dismissed),
        "the closed tip stays"
    );
}

/// QA-1934: `[tip]` is on the key chain only while a tip or tour is on
/// screen; a key the user binds there dismisses the tip on screen and does
/// nothing otherwise. The strip names the keyboard route at 80 columns.
#[test]
fn the_tip_context_holds_only_while_a_tip_is_up() {
    use crate::keymap::Context;
    let (mut app, dir) = app_with(80, 24, "");
    assert!(!app.state.chain().contains(&Context::Tip));
    app.state.offer_tip(Moment::RailHidden);
    app.state.dirty = true;
    app.settle();
    assert_eq!(app.state.chain().first(), Some(&Context::Tip));
    let screen = app.screen();
    assert!(
        screen.contains("› Don't show again"),
        "the palette route at 80 columns:\n{screen}"
    );
    app.act(Action::Tutorial(TutorialCmd::TipOk));
    assert!(!app.state.chain().contains(&Context::Tip));
    // A user binding in `[tip]`.
    std::fs::write(
        dir.path().join(crate::config::KEYMAP_FILE),
        "[tip]\n\"tip.dismiss_forever\" = \"f7\"\n",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let config = crate::config::load(dir.path()).unwrap_or_else(|e| panic!("{e}"));
    let _ = app.state.config_loaded(&std::sync::Arc::new(config), true);
    app.lens();
    app.keys("f7");
    assert!(
        !app.state.tutorial.progress.tips["rail-hidden"].dismissed,
        "no tip up: the key does nothing"
    );
    app.state.offer_tip(Moment::RailHidden);
    app.state.dirty = true;
    app.settle();
    assert!(
        app.screen().contains("F7 don't show again"),
        "{}",
        app.screen()
    );
    app.keys("f7");
    assert!(app.state.tutorial.progress.tips["rail-hidden"].dismissed);
    assert_eq!(tip_id(&app), None);
}

#[test]
fn any_key_carries_on_and_still_does_its_job() {
    let (mut app, _dir) = app_with(80, 24, "");
    app.state.offer_tip(Moment::RailHidden);
    assert!(app.state.tip_up());
    app.state.dirty = true;
    app.settle();
    assert!(app.screen().contains("─ Tip "), "{}", app.screen());
    // `?` opens help as always, and the tip is gone (counted as OK).
    app.keys("?");
    assert!(matches!(app.state.overlay, Some(Overlay::Help(_))));
    assert_eq!(app.state.tutorial.tip, None);
    // The pointer does not carry on.
    app.keys("esc");
    app.state.tutorial.progress.tips.clear();
    app.state.offer_tip(Moment::RailHidden);
    app.act(Action::PointerMoved(crate::hit::PointerAt {
        column: 1,
        row: 1,
        region: None,
    }));
    assert!(app.state.tip_up());
}

#[test]
fn tips_never_show_over_an_overlay_or_during_the_tutorial() {
    let (mut app, _dir) = app_with(80, 24, "");
    app.keys("?");
    app.state.offer_tip(Moment::InterceptOn);
    assert_eq!(app.state.tutorial.tip, None, "over the help");
    assert!(
        !app.state.tutorial.progress.tips.contains_key("held"),
        "not counted"
    );
    app.keys("esc");
    app.state.start_example(None, false);
    app.act(Action::Tutorial(TutorialCmd::Start));
    app.settle();
    assert!(app.state.tutorial.running());
    app.state.offer_tip(Moment::InterceptOn);
    assert_eq!(app.state.tutorial.tip, None, "during the tutorial");
}

#[test]
fn the_moments_fire_from_actions() {
    let (mut app, _dir) = app_with(160, 45, "");
    // Intercept switched on.
    app.act(Action::ToggleIntercept);
    assert_eq!(tip_id(&app), Some("held"));
    app.act(Action::Tutorial(TutorialCmd::TipOk));
    app.act(Action::ToggleIntercept);
    // The places' rail hides when the window narrows below 100 columns.
    app.act(Action::History(crate::action::HistoryAction::Places))
        .settle();
    app.resize(99, 40);
    assert_eq!(tip_id(&app), Some("rail-hidden"));
    app.act(Action::Tutorial(TutorialCmd::TipOk));
    // A curl command pasted outside Recast.
    app.paste("curl https://example.test/");
    assert_eq!(tip_id(&app), Some("curl"));
    app.act(Action::Tutorial(TutorialCmd::TipOk));
    // Three keys in a row that do nothing.
    // (The paste above found nothing to act on: one dead key already.)
    app.state.tutorial.dead_keys = 0;
    app.keys("ctrl+shift+f12 ctrl+shift+f12 ctrl+shift+f12");
    assert_eq!(tip_id(&app), Some("dead-keys"));
    // A fourth carries on (counted as OK), and does not bring it back.
    app.keys("ctrl+shift+f12");
    assert_eq!(tip_id(&app), None);
    assert_eq!(app.state.tutorial.progress.tips["dead-keys"].shown, 1);
}

#[test]
fn every_tip_fits_one_line_at_80_columns_and_its_keys_resolve() {
    let (app, _dir) = app_with(80, 24, "");
    for t in crate::tutorial::model::tips() {
        let line = app.state.live_fill(&t.text);
        assert!(!line.contains('{'), "{}: {line}", t.id);
        assert!(crate::ui::width(&line) <= 78, "{}: {line}", t.id);
        let short = app.state.live_fill(&t.short);
        assert!(crate::ui::width(&short) <= 56, "{}: {short}", t.id);
    }
}

// ---- first-visit tours ------------------------------------------------------------

fn tour_id(app: &App) -> Option<&'static str> {
    app.state
        .tutorial
        .tour
        .and_then(|(i, _)| tours().get(i))
        .map(|t| t.id.as_str())
}

#[test]
fn a_tour_waits_for_content_shows_once_and_follows_the_mode() {
    let (mut app, _dir) = app_with(80, 24, "");
    // Held with nothing held: the ordinary empty state, no tour.
    app.act(Action::GoLens(crate::shell::lens::Lens::Held));
    app.settle();
    assert_eq!(tour_id(&app), None);
    // Transmuter has its tour on the first visit.
    app.act(Action::SelectTab(ToolId::Transmuter.tab()));
    app.settle();
    assert_eq!(tour_id(&app), Some("transmuter"));
    assert!(
        app.screen().contains("Tour · Transmuter"),
        "{}",
        app.screen()
    );
    // QA-2304: one card, never modal: `[tutorial]` is not on the chain,
    // and `Esc` carries on (it counts as OK: seen).
    assert!(app.screen().contains("[ OK ]"), "{}", app.screen());
    assert!(!app
        .state
        .chain()
        .contains(&crate::keymap::Context::Tutorial));
    app.keys("esc");
    assert_eq!(tour_id(&app), None);
    assert!(app.state.tutorial.progress.toured("transmuter"));
    // Seen: never again.
    app.act(Action::SelectTab(ToolId::Proxy.tab()));
    app.act(Action::SelectTab(ToolId::Transmuter.tab()));
    assert_eq!(tour_id(&app), None, "once");
    // Mode off: no tours.
    let (mut off, _d) = app_with(80, 24, "[tutorial]\nmode = \"off\"\n");
    off.act(Action::SelectTab(ToolId::Transmuter.tab()));
    assert_eq!(tour_id(&off), None);
}

/// A tour's `Don't show again` is per tour (brief §7); every tour at once
/// is the mode in Settings › Tutorial.
#[test]
fn a_tours_dont_show_again_ends_that_tour_only() {
    let (mut app, _dir) = app_with(80, 24, "");
    app.act(Action::SelectTab(ToolId::Transmuter.tab()));
    assert!(app.state.tutorial.tour.is_some());
    assert_eq!(
        app.state.chain().first(),
        Some(&crate::keymap::Context::Tip)
    );
    let (x, y) =
        app.find(|t| *t == HitTarget::Button(Box::new(Action::Tutorial(TutorialCmd::TipNever))));
    app.click(x, y);
    assert_eq!(tour_id(&app), None);
    assert!(app.state.tutorial.progress.toured("transmuter"));
    let others: Vec<_> = tours()
        .iter()
        .filter(|t| t.id != "transmuter" && app.state.tutorial.progress.toured(&t.id))
        .map(|t| t.id.clone())
        .collect();
    assert!(others.is_empty(), "{others:?}");
}

/// The Recast tour waits for an item and is not shown once chapter 4 is
/// done (it covers the same ground).
#[test]
fn the_recast_tour_needs_an_item_and_not_chapter_4() {
    let (mut app, _dir) = app_with(120, 40, "");
    app.act(Action::SelectTab(ToolId::Recast.tab()));
    assert_eq!(tour_id(&app), None, "no item yet");
    app.act(Action::RecastNewTab);
    assert_eq!(tour_id(&app), Some("recast"));
    let (mut done, _d) = app_with(120, 40, "");
    done.state
        .tutorial
        .progress
        .chapters_done
        .push("recast".to_owned());
    done.act(Action::SelectTab(ToolId::Recast.tab()));
    done.act(Action::RecastNewTab);
    assert_eq!(tour_id(&done), None, "chapter 4 done");
}

/// Three dead keys in a row bring the tip; a key that works between them
/// starts the count again.
#[test]
fn the_dead_key_tip_needs_three_in_a_row() {
    let (mut app, _dir) = app_with(80, 24, "");
    app.state.tutorial.dead_keys = 0;
    app.keys("ctrl+shift+f12 ctrl+shift+f12");
    assert_eq!(tip_id(&app), None);
    app.keys("?");
    app.keys("esc");
    app.keys("ctrl+shift+f12 ctrl+shift+f12");
    assert_eq!(tip_id(&app), None, "the count started again");
    app.keys("ctrl+shift+f12");
    assert_eq!(tip_id(&app), Some("dead-keys"));
}

/// The selection tip comes on the first selection (the rising edge), not
/// on every later action while the selection stays; the scan-done tip
/// comes when a scan ends elsewhere, not in the Scanner.
#[test]
fn the_selection_and_scan_done_tips_fire_at_their_moment_only() {
    let (mut app, _dir) = app_with(120, 40, "");
    app.act(Action::SelectTab(ToolId::Recast.tab()));
    app.act(Action::RecastNewTab);
    app.act(Action::Tutorial(TutorialCmd::TourNext));
    app.type_text("GET / HTTP/1.1");
    assert_eq!(tip_id(&app), None);
    app.act(Action::SelectAll);
    assert_eq!(tip_id(&app), Some("selection"), "{}", app.screen());
    assert_eq!(app.state.tutorial.progress.tips["selection"].shown, 1);
    app.act(Action::Tutorial(TutorialCmd::TipOk));
    // The selection stays: later actions bring nothing.
    app.act(Action::SelectAll);
    app.act(Action::Help);
    app.keys("esc");
    assert_eq!(tip_id(&app), None);
    assert_eq!(app.state.tutorial.progress.tips["selection"].shown, 1);
    // A scan ends while the user is in the Scanner: no tip.
    let ended = || EngineNotice::Scan {
        scan: 1,
        update: crate::engine::ScanUpdate::Ended {
            verdict: crate::engine::ScanVerdictView::NotMatched,
            requests_sent: 1,
        },
    };
    app.act(Action::SelectTab(ToolId::Scanner.tab()));
    app.state.tutorial.tour = None;
    app.notice(ended());
    assert_eq!(tip_id(&app), None, "in the Scanner");
    app.act(Action::SelectTab(ToolId::Proxy.tab()));
    app.state.tutorial.tour = None;
    app.notice(ended());
    assert_eq!(tip_id(&app), Some("scan-done"));
    assert_eq!(app.state.tutorial.progress.tips["scan-done"].shown, 1);
}

/// The "scan finished elsewhere" tip under the lens shell (third pass:
/// the tester saw `scan-done` recorded but not the tip): a scan that ends
/// while Traffic (or Map) is in front puts the tip strip on screen with its
/// words, recorded once; one that ends on the Jobs lens brings none.
#[test]
fn the_scan_done_tip_shows_when_a_scan_ends_under_another_lens() {
    use crate::shell::lens::Lens;
    let (mut app, _dir) = app_with(160, 45, "");
    let ended = || EngineNotice::Scan {
        scan: 7,
        update: crate::engine::ScanUpdate::Ended {
            verdict: crate::engine::ScanVerdictView::NotMatched,
            requests_sent: 3,
        },
    };
    app.act(Action::GoLens(Lens::Jobs));
    app.state.tutorial.tour = None;
    app.notice(ended());
    assert_eq!(tip_id(&app), None, "on the Jobs lens");
    app.act(Action::GoLens(Lens::Traffic));
    app.state.tutorial.tour = None;
    app.settle();
    app.notice(ended());
    app.settle();
    assert_eq!(tip_id(&app), Some("scan-done"));
    assert!(app.state.tip_up(), "drawn, not only recorded");
    assert!(
        app.screen().contains("The scan is done"),
        "{}",
        app.screen()
    );
    assert_eq!(app.state.tutorial.progress.tips["scan-done"].shown, 1);
}

/// QA-1935: Full, then the restart question cancelled: the walkthrough's
/// certificate steps go on as for `tips`, the mode stays `full`.
#[test]
fn full_with_the_restart_cancelled_keeps_the_walkthrough() {
    let (mut app, _dir) = app_with(80, 24, "");
    to_question(&mut app);
    app.keys("enter");
    app.settle();
    assert!(matches!(app.state.overlay, Some(Overlay::Dialog(_))));
    app.keys("esc");
    app.settle();
    assert!(walk_up(&app), "{}", app.screen());
    assert_eq!(app.state.tutorial.mode, Mode::Full);
}

// ---- chapter 7's preview layer ------------------------------------------------------

const MINE: &str = "# mine\n[ui]\ntheme = \"dark\" # kept\n";

fn on_chapter_7(app: &mut App) {
    let ch = app
        .state
        .tutorial
        .runner
        .as_ref()
        .and_then(|r| r.data.chapters.iter().position(|c| c.id == "settings"))
        .unwrap_or(6);
    app.state.tutorial.here = true;
    app.act(Action::Tutorial(TutorialCmd::Chapter(ch)));
    // Step 1: Settings opens.
    app.act(Action::Settings(crate::action::SettingsCmd::Show));
    app.settle();
    let at = app.state.tutorial.runner.as_ref().and_then(|r| r.at);
    assert_eq!(
        at,
        Some(Position {
            chapter: ch,
            step: 1
        }),
        "{}",
        app.screen()
    );
}

#[test]
fn chapter_7_previews_and_puts_back_even_after_a_panic() {
    for how in ["skip", "panic", "leave"] {
        let (mut app, dir) = app_with(80, 24, MINE);
        on_chapter_7(&mut app);
        assert!(app.state.tutorial.preview.is_some(), "{how}: preview on");
        let found = crate::config::schema::find(&["ui"], "theme");
        assert!(found.is_some());
        // Select the theme row and change it.
        app.act(Action::Search);
        app.keys("t h e m e enter");
        app.act(Action::Settings(crate::action::SettingsCmd::Toggle));
        app.settle();
        let theme = |a: &App| a.state.config.as_ref().map(|c| c.settings.ui.theme.clone());
        assert_ne!(theme(&app).as_deref(), Some("dark"), "{how}: previewed");
        assert!(app.state.preview_changed().contains(&"ui.theme".to_owned()));
        match how {
            "skip" => {
                app.act(Action::Tutorial(TutorialCmd::Skip));
            }
            "leave" => {
                app.act(Action::Tutorial(TutorialCmd::Leave));
            }
            _ => {
                app.state.tutorial.panic_next = true;
                app.act(Action::Tutorial(TutorialCmd::Next));
            }
        }
        app.settle();
        assert!(app.state.tutorial.preview.is_none(), "{how}");
        assert_eq!(theme(&app).as_deref(), Some("dark"), "{how}: put back");
        let file = std::fs::read_to_string(dir.path().join(crate::config::CONFIG_FILE))
            .unwrap_or_default();
        assert_eq!(file, MINE, "{how}: config.toml untouched");
    }
}

#[test]
fn settings_finds_a_setting_by_typing_and_esc_goes_back() {
    let (mut app, _dir) = app_with(80, 24, "");
    app.act(Action::Settings(crate::action::SettingsCmd::Show));
    let before = app
        .state
        .active_tool()
        .and_then(|t| crate::tools::tutorial_facts_of(t).selection);
    app.act(Action::Search);
    app.keys("t h e m e");
    let sel = app
        .state
        .active_tool()
        .and_then(|t| crate::tools::tutorial_facts_of(t).selection);
    assert_eq!(sel.map(|s| s.label), Some("ui.theme".to_owned()));
    app.keys("esc");
    let back = app
        .state
        .active_tool()
        .and_then(|t| crate::tools::tutorial_facts_of(t).selection);
    assert_eq!(back, before);
}

#[test]
fn settings_tutorial_lists_the_tips_and_its_boxes_bring_one_back() {
    let (mut app, _dir) = app_with(80, 24, "");
    app.act(Action::Settings(crate::action::SettingsCmd::OpenSection(
        crate::config::schema::SectionId::Tutorial,
    )));
    app.settle();
    let s = app.screen();
    assert!(s.contains("Live tips") && s.contains("All tips"), "{s}");
    // Untick every tip, then tick one back.
    app.act(Action::Tutorial(TutorialCmd::TipsAll(false)));
    assert!(crate::tutorial::model::tips().iter().all(|t| !app
        .state
        .tutorial
        .progress
        .tip_may_show(&t.id, 3)));
    app.act(Action::Tutorial(TutorialCmd::TipBox(0)));
    let first = &crate::tutorial::model::tips()[0].id;
    assert!(app.state.tutorial.progress.tip_may_show(first, 3));
    // Reset asks first, Cancel the default.
    app.act(Action::Tutorial(TutorialCmd::Reset));
    let Some(Overlay::Dialog(d)) = &app.state.overlay else {
        panic!("asks first");
    };
    assert_eq!(d.selected, crate::dialog::Button::Cancel);
    app.keys("enter");
    assert!(app
        .state
        .tutorial
        .progress
        .tips
        .contains_key(&crate::tutorial::model::tips()[1].id));
}

// ---- practice -------------------------------------------------------------------------

#[test]
fn practice_outside_the_example_project_offers_to_open_it() {
    let (mut app, _dir) = app_with(80, 24, "");
    app.act(Action::Tutorial(TutorialCmd::Practice));
    assert!(app
        .screen()
        .contains("Practice runs in the example project"));
    assert!(app.screen().contains("[ Open example project ]"));
}

// ---- snapshots (storyboards A and E) ----------------------------------------------------

fn shots(app: &mut App, name: &str) {
    let (w, h) = app.size();
    insta::assert_snapshot!(format!("{name}_{w}x{h}"), app.screen());
    for (depth, tag) in [
        (Depth::TrueColor, "color"),
        (Depth::C16, "c16"),
        (Depth::None, "none"),
    ] {
        insta::assert_snapshot!(format!("{name}_{w}x{h}_{tag}"), app.styled_at(depth));
    }
}

#[test]
fn snapshots_of_the_question_and_a_tip() {
    for (w, h) in [(80, 24), (160, 45)] {
        let (mut app, _dir) = app_with(w, h, "");
        to_question(&mut app);
        app.state.overlay = Some(Overlay::Tutorial(Card {
            kind: CardKind::Question,
            row: 0,
        }));
        app.state.dirty = true;
        app.settle();
        shots(&mut app, "q8_question");
        app.state.overlay = None;
        app.state.offer_tip(Moment::RequestSelection);
        app.state.dirty = true;
        app.settle();
        shots(&mut app, "q8_tip");
        app.act(Action::Tutorial(TutorialCmd::TipOk));
        app.act(Action::SelectTab(ToolId::Transmuter.tab()));
        app.state.dirty = true;
        app.settle();
        shots(&mut app, "q8_tour");
    }
    // The strip at 60×16.
    let (mut app, _dir) = app_with(60, 16, "");
    app.state.offer_tip(Moment::DeadKeys);
    app.state.dirty = true;
    app.settle();
    insta::assert_snapshot!("q8_tip_60x16", app.screen());
}

/// The longest tip at 80 columns (its full line, the buttons and the key
/// line's palette route).
#[test]
fn snapshot_of_the_longest_tip_at_80_columns() {
    let (mut app, _dir) = app_with(80, 24, "");
    let Some(longest) = crate::tutorial::model::tips()
        .iter()
        .max_by_key(|t| crate::ui::width(&app.state.live_fill(&t.text)))
        .map(|t| t.moment)
    else {
        panic!("no tips");
    };
    app.state.offer_tip(longest);
    app.state.dirty = true;
    app.settle();
    shots(&mut app, "q8_tip_long");
}

/// At 60×16 the question, a tour and the practice card still fit (the
/// question and the practice card clip their rows, the tour its words to
/// two lines) and the tip is the strip form.
#[test]
fn snapshots_at_60x16_degrade() {
    let (mut app, _dir) = app_with(60, 16, "");
    app.state.overlay = Some(Overlay::Tutorial(Card {
        kind: CardKind::Question,
        row: 1,
    }));
    app.state.dirty = true;
    app.settle();
    shots(&mut app, "q8_question");
    app.state.overlay = None;
    app.act(Action::SelectTab(ToolId::Transmuter.tab()));
    app.state.dirty = true;
    app.settle();
    assert!(app.state.tutorial.tour.is_some());
    shots(&mut app, "q8_tour");
    app.act(Action::Tutorial(TutorialCmd::TourNext));
    app.state.start_example(None, false);
    app.act(Action::Tutorial(TutorialCmd::Practice));
    app.state.dirty = true;
    app.settle();
    shots(&mut app, "q8_practice");
}

/// Settings › Tutorial: the mode row, `All tips`, a tip box with `shown n
/// of 3` and a hidden one, the buttons down to Reset, the search prompt on
/// the context line.
#[test]
fn snapshots_of_settings_tutorial() {
    for (w, h) in [(80, 24), (200, 60)] {
        let (mut app, _dir) = app_with(w, h, "[tutorial]\nmode = \"tips\"\n");
        // Each tip is drawn before it is answered (a tip counts as shown
        // only once its strip was on a frame).
        app.state.offer_tip(Moment::RequestSelection);
        app.settle();
        app.act(Action::Tutorial(TutorialCmd::TipOk));
        app.state.offer_tip(Moment::RequestSelection);
        app.settle();
        app.act(Action::Tutorial(TutorialCmd::TipOk));
        app.state.offer_tip(Moment::CurlPasted);
        app.settle();
        app.act(Action::Tutorial(TutorialCmd::TipNever));
        app.act(Action::Settings(crate::action::SettingsCmd::OpenSection(
            crate::config::schema::SectionId::Tutorial,
        )));
        app.state.tutorial.tour = None;
        app.state.toast = None;
        app.state.dirty = true;
        app.settle();
        let s = app.screen();
        assert!(s.contains("shown 2 of 3"), "{s}");
        shots(&mut app, "q8_settings_tutorial");
    }
}

#[test]
fn practice_snapshot_in_the_example_project() {
    let (mut app, _dir) = app_with(80, 24, "");
    app.state.start_example(None, false);
    app.state.tutorial.progress.practice("redirect");
    app.act(Action::Tutorial(TutorialCmd::Practice));
    app.act(Action::Tutorial(TutorialCmd::PracticeHint(1)));
    app.state.dirty = true;
    app.settle();
    insta::assert_snapshot!("q8_practice_80x24", app.screen());
    insta::assert_snapshot!("q8_practice_80x24_none", app.styled_at(Depth::None));
    // 160×45.
    let (mut wide, _d) = app_with(160, 45, "");
    wide.state.start_example(None, false);
    wide.state.tutorial.progress.practice("redirect");
    wide.act(Action::Tutorial(TutorialCmd::Practice));
    wide.act(Action::Tutorial(TutorialCmd::PracticeHint(1)));
    wide.state.dirty = true;
    wide.settle();
    shots(&mut wide, "q8_practice");
}

#[test]
fn every_tour_and_practice_task_names_real_anchors_and_keys() {
    let (app, _dir) = app_with(80, 24, "");
    for t in tours() {
        for s in &t.steps {
            let w = app.state.live_fill(&s.words);
            assert!(!w.contains('{'), "{}: {w}", t.id);
            for a in &s.anchors {
                if let Some(m) = a.action() {
                    assert!(
                        Action::from_id(&m.id).is_some(),
                        "{}: no action {}",
                        t.id,
                        m.id
                    );
                }
            }
        }
    }
}

/// QA-2223: the Map tour names the tree's own preview key, never the
/// palette route.
#[test]
fn the_map_tours_preview_key_is_the_trees() {
    let (app, _dir) = app_with(80, 24, "");
    let map = tours().iter().find(|t| t.id == "map").unwrap();
    let w = app.state.live_fill(&map.steps[0].words);
    // Read anywhere (the tour may come up before the tree has focus).
    assert!(w.contains(", Enter its card."), "{w}");
}

/// QA-1930: while chapter 7 previews, no other path starts a config write
/// either: Render's "Save as default", a wordlist, a `[layout]` save and
/// "Your terminal"'s answer (reached from Settings › Display's button,
/// which runs past the step's gate) leave `config.toml` byte for byte.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn chapter_7_starts_no_config_write_of_any_kind() {
    use crate::onboarding::terminal::TermCmd;
    use crate::terminal::profile::TerminalId;
    let (mut app, dir) = app_with(120, 40, MINE);
    let file = dir.path().join(crate::config::CONFIG_FILE);
    app.state.config_file = Some(file.clone());
    let mut rig = crate::testkit::RealEngine::start().await;
    app.attach(&rig);
    on_chapter_7(&mut app);
    assert!(app.state.previewing());
    app.request(crate::tools::AppRequest::SaveRenderDefault {
        category: hexe_core::render::Category::Html,
        choice: hexe_core::render::Choice::Auto,
    });
    app.state
        .save_wordlist("common".to_owned(), "/nonexistent/w.txt".to_owned(), true);
    let proxy = ToolId::Proxy.tab();
    if let Some(t) = app.state.tools.view_mut(proxy) {
        t.resizable_mut().apply_split(None, Some(&[30, 50]));
    }
    app.state.save_tool_layout(proxy);
    app.state.apply_global(Action::Terminal(TermCmd::Choose));
    app.act(Action::Terminal(TermCmd::UseRow(TerminalId::Alacritty)));
    app.pump(&mut rig, std::time::Duration::from_millis(800))
        .await;
    assert_eq!(
        std::fs::read_to_string(&file).unwrap_or_default(),
        MINE,
        "config.toml untouched during chapter 7"
    );
    rig.shutdown(std::time::Duration::from_secs(3)).await;
}

/// QA-1931: a Settings field opened during the preview is closed when the
/// chapter ends, so it cannot be committed as a real write afterwards.
#[test]
fn a_settings_field_opened_in_the_preview_closes_when_it_ends() {
    let (mut app, _dir) = app_with(80, 24, MINE);
    on_chapter_7(&mut app);
    // A text field (the listen address): past the step's gate, as the
    // palette or a click reach it.
    app.act(Action::Search);
    app.keys("l i s t e n enter");
    app.state
        .apply_global(Action::Settings(crate::action::SettingsCmd::Edit));
    let editing = |a: &App| {
        a.state
            .active_tool()
            .map(|t| t.pane_chain(1).contains(&crate::keymap::Context::TextInput))
    };
    assert_eq!(editing(&app), Some(true), "{}", app.screen());
    app.act(Action::Tutorial(TutorialCmd::Skip));
    app.settle();
    assert!(!app.state.previewing());
    assert_eq!(
        editing(&app),
        Some(false),
        "the field closed with the preview"
    );
}

/// QA-1932: a symlinked `tutorial.toml` is never followed.
#[cfg(unix)]
#[test]
fn a_linked_progress_file_is_not_followed() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let target = dir.path().join("elsewhere.toml");
    std::fs::write(&target, "answered = true\n").unwrap_or_else(|e| panic!("{e}"));
    let link = dir.path().join("tutorial.toml");
    std::os::unix::fs::symlink(&target, &link).unwrap_or_else(|e| panic!("{e}"));
    assert!(matches!(
        crate::tutorial::progress::load(&link),
        crate::tutorial::progress::Loaded::Bad(_)
    ));
    assert_eq!(
        std::fs::read_to_string(&target).unwrap_or_default(),
        "answered = true\n"
    );
}

/// QA-1933, QA-2304: Ritual's tour comes up with the first attack (never
/// on the empty tool) and takes no key: the next one carries on (the tour
/// is seen) and is typed into the editor, `Enter` stays a newline.
#[test]
fn a_tour_over_a_text_editor_never_takes_a_typing_key() {
    let (mut app, _dir) = app_with(120, 40, "");
    app.act(Action::SelectTab(ToolId::Ritual.tab()));
    app.settle();
    assert_eq!(tour_id(&app), None);
    // Typing into the empty tool creates nothing, so no tour either.
    app.type_text("G");
    assert_eq!(tour_id(&app), None);
    assert_eq!(app.state.bench_total(), 0);
    app.act(Action::Ritual(crate::action::RitualCmd::TabNew));
    app.settle();
    assert_eq!(tour_id(&app), Some("ritual"));
    let msg = |a: &App| {
        a.state
            .active_tool()
            .and_then(|t| t.focused_editor())
            .map(|e| String::from_utf8_lossy(e.editor.message().as_bytes()).into_owned())
    };
    app.type_text("GET");
    assert_eq!(tour_id(&app), None, "a key carries on");
    assert!(app.state.tutorial.progress.toured("ritual"));
    app.keys("enter");
    assert_eq!(msg(&app).as_deref(), Some("GET\r\n"));
}

/// AP6 §16.2: the first Apprentice task (or memory write) brings its tip,
/// never over the window; it waits until the window is hidden, once.
#[test]
fn the_apprentice_tip_waits_for_the_window_to_hide() {
    use crate::engine::apprentice::{ApprenticeSnapshot, ThreadState, ThreadSummary};
    use hexe_core::apprentice::driver::thread::ThreadId;
    let (mut app, _dir) = app_with(120, 40, "");
    let t = |id, title: &str| ThreadSummary {
        id,
        title: std::sync::Arc::from(title),
        state: ThreadState::Idle,
        unread: false,
        closed: false,
        by_agent: true,
        exchanges: 1,
        ending: None,
    };
    let snap = ApprenticeSnapshot {
        threads: std::sync::Arc::from(vec![
            t(ThreadId::main(), "main"),
            t(ThreadId::task(1).unwrap_or_else(ThreadId::main), "cart"),
        ]),
        ..ApprenticeSnapshot::default()
    };
    app.keys("ctrl+shift+a");
    app.state.set_apprentice_snapshot(snap);
    app.act(Action::ScrollDown);
    assert_eq!(tip_id(&app), None, "never over the window");
    app.keys("ctrl+shift+a");
    assert!(app.state.overlay.is_none(), "hidden");
    // The hide itself brings it: checked after every action.
    assert_eq!(tip_id(&app), Some("apprentice-threads-memory"));
    app.act(Action::Tutorial(TutorialCmd::TipOk));
    app.act(Action::ScrollDown);
    assert_eq!(tip_id(&app), None, "once a session");
}

/// QA-2012 at the Action level: with an engine the intercept flag follows
/// the engine's notice, not the toggle, and the tip still comes, once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_intercept_tip_comes_when_the_engine_turns_it_on() {
    let (mut app, _dir) = app_with(160, 45, "[tutorial]\nmode = \"tips\"\n");
    let mut rig = crate::testkit::RealEngine::start().await;
    app.attach(&rig);
    app.pump(&mut rig, std::time::Duration::from_millis(200))
        .await;
    assert!(!app.state.proxy.intercept);
    app.act(Action::ToggleIntercept);
    app.pump(&mut rig, std::time::Duration::from_millis(400))
        .await;
    assert!(app.state.proxy.intercept, "the engine turned it on");
    assert_eq!(tip_id(&app), Some("held"), "{}", app.screen());
    assert_eq!(app.state.tutorial.progress.tips["held"].shown, 1);
    // Off makes no moment.
    app.act(Action::ToggleIntercept);
    app.pump(&mut rig, std::time::Duration::from_millis(400))
        .await;
    assert!(!app.state.proxy.intercept);
    assert_eq!(tip_id(&app), None);
    assert_eq!(app.state.tutorial.progress.tips["held"].shown, 1);
    rig.shutdown(std::time::Duration::from_secs(3)).await;
}

/// QA-2013: no tip before the user's first action (startup, a notice, an
/// example project's seeding), and none while the example project records
/// its session.
#[test]
fn no_tip_before_the_first_action_or_while_the_example_seeds() {
    let (mut app, _dir) = app_with(80, 24, "");
    app.state.tutorial.user_acted = false;
    app.state.offer_tip(Moment::OutOfScope);
    assert_eq!(tip_id(&app), None, "nothing acted yet");
    // A resize is not the user acting.
    app.act(Action::Resize {
        width: 80,
        height: 24,
    });
    app.state.offer_tip(Moment::OutOfScope);
    assert_eq!(tip_id(&app), None);
    app.keys("down");
    app.state.offer_tip(Moment::OutOfScope);
    assert_eq!(tip_id(&app), Some("out-of-scope"), "after a key it may");
    app.act(Action::Tutorial(TutorialCmd::TipOk));
    // The example project still recording its session: no moment.
    app.state.example = Some(crate::app::example_app::ExampleState {
        previous: None,
        info: Some(crate::engine::example::ExampleInfo {
            shop: "127.0.0.1:1".parse().ok(),
            proxy: None,
            seeded: None,
            degraded: None,
            loopback_only: true,
            full: false,
        }),
        tutorial_on_ready: false,
    });
    app.state.offer_tip(Moment::OutOfScope);
    assert_eq!(tip_id(&app), None, "seeding");
}

/// QA-2016: a first-visit tour (and a tip) waits while a tool's own dialog
/// is open: not drawn, no keys; `Esc` reaches the dialog, and the tour is
/// back once it closed.
#[test]
fn a_tour_waits_while_a_tool_dialog_is_open() {
    let (mut app, _dir) = app_with(160, 45, "");
    app.act(Action::SelectTab(ToolId::Recast.tab()));
    app.act(Action::RecastNewTab);
    app.state.tutorial.tour = None;
    app.act(Action::RecastRenameTab);
    let modal = |app: &App| {
        app.state
            .active_tool()
            .and_then(|t| t.modal())
            .is_some_and(|m| m.modal_open())
    };
    assert!(modal(&app), "the rename dialog is open");
    app.state.tutorial.tour = Some((0, 0));
    app.state.offer_tip(Moment::DeadKeys);
    assert_eq!(tip_id(&app), None, "no tip over the dialog");
    app.state.dirty = true;
    app.settle();
    assert!(!app.state.tour_up());
    assert!(!app.screen().contains("Tour ·"), "{}", app.screen());
    app.keys("esc");
    assert!(!modal(&app), "Esc closed the dialog");
    assert!(app.state.tutorial.tour.is_some(), "the tour waited");
    assert!(app.state.tour_up());
}

/// A tip counts toward its showings only once a frame drew its strip: not
/// when it closed before any frame, not while an overlay hid it (the
/// intrusive and scan-done tips reached 3 unseen).
#[test]
fn a_tip_counts_as_shown_only_when_its_strip_was_drawn() {
    let (mut app, _dir) = app_with(120, 40, "[tutorial]\nmode = \"tips\"\n");
    let id = crate::tutorial::model::tips()
        .iter()
        .find(|t| t.moment == Moment::RequestSelection)
        .map(|t| t.id.clone())
        .expect("the tip");
    let never_shown = |app: &App| app.state.tutorial.progress.tip_may_show(&id, 1);
    app.settle();
    app.state.tutorial.user_acted = true;
    // Offered and closed before any frame: not counted.
    app.state.offer_tip(Moment::RequestSelection);
    assert!(app.state.tutorial.tip.is_some());
    app.state.tutorial.tip = None;
    app.state.dirty = true;
    app.settle();
    assert!(never_shown(&app), "counted without a frame");
    // Offered, then hidden by an overlay for a frame: not counted yet.
    app.state.offer_tip(Moment::RequestSelection);
    app.state.overlay = Some(crate::app::Overlay::Menu(crate::menu::Menu::new(vec![
        crate::menu::Item::new(Action::Copy).label("Copy").into(),
    ])));
    app.state.dirty = true;
    app.settle();
    assert!(!app.state.tip_up());
    assert!(never_shown(&app), "counted while hidden");
    // The overlay closes and the strip is drawn: counted, once.
    app.state.overlay = None;
    app.state.dirty = true;
    app.settle();
    assert!(app.state.tip_up());
    assert!(!never_shown(&app), "drawn but not counted");
    assert!(
        app.state.tutorial.progress.tip_may_show(&id, 2),
        "counted twice"
    );
    app.state.dirty = true;
    app.settle();
    assert!(
        app.state.tutorial.progress.tip_may_show(&id, 2),
        "a second frame counted again"
    );
}

/// A hook activity notice for history row `row`: a flag (`finding`) or a
/// script's note.
fn hook_notice(row: i64, finding: bool) -> crate::engine::EngineNotice {
    use crate::engine::plugins::PluginActivity;
    use hexe_core::plugin::{FindingSide, PluginFinding};
    crate::engine::EngineNotice::PluginActivity(Box::new(PluginActivity {
        source: "hook",
        notes: if finding {
            Vec::new()
        } else {
            vec!["script failed · boom".to_owned()]
        },
        annotations: 0,
        findings: if finding {
            vec![PluginFinding {
                title: "Debug mode on".to_owned(),
                severity: hexe_core::findings::Severity::Medium,
                detail: String::new(),
                side: FindingSide::Response,
                span: None,
            }]
        } else {
            Vec::new()
        },
        hook: Some("debug-page".to_owned()),
        row: Some(hexe_core::history::HistoryId(row)),
    }))
}

/// P0.5 (`hooks.md` tutorial checklist): the first hook flag brings the
/// "a flag is a lead" tip, naming the key that opens Extensions; a
/// script's fault note does not; never over an overlay (it waits for the
/// next flag), once a session, never during the tutorial or in mode off.
#[test]
fn the_first_hook_flag_brings_its_tip_once() {
    let (mut app, _dir) = app_with(120, 40, "");
    app.state.live_notice(&hook_notice(1, false), false);
    assert_eq!(tip_id(&app), None, "a fault note is not a flag");
    app.act(Action::CommandPalette);
    app.state.live_notice(&hook_notice(2, true), false);
    assert_eq!(tip_id(&app), None, "never over an overlay");
    app.keys("esc");
    app.state.live_notice(&hook_notice(3, true), false);
    assert_eq!(tip_id(&app), Some("hook-flag"));
    app.settle();
    let screen = app.screen();
    assert!(
        screen.contains("A flag is a lead, not a finding"),
        "{screen}"
    );
    let key = app.state.live_fill("{extensions.show}").trim().to_owned();
    assert!(!key.is_empty() && screen.contains(&key), "{key}: {screen}");
    app.act(Action::Tutorial(TutorialCmd::TipOk));
    app.state.live_notice(&hook_notice(4, true), false);
    assert_eq!(tip_id(&app), None, "once a session");
    let (mut off, _d) = app_with(120, 40, "[tutorial]\nmode = \"off\"\n");
    off.state.live_notice(&hook_notice(1, true), false);
    assert_eq!(tip_id(&off), None, "mode off");
}

/// A finished Recast cast that left `withheld` as typed.
fn withheld_notice(withheld: &[&str]) -> EngineNotice {
    use hexe_core::recast::{HistoryItem, RecastEvent, RecastSet, SendId, SendSummary};
    let target = hexe_core::net::Target::new(hexe_core::net::Scheme::Http, "127.0.0.1", 9);
    let request = hexe_core::http::HttpMessage::request(b"GET / HTTP/1.1\r\n\r\n".to_vec());
    let mut set = RecastSet::new();
    let tab = set.open_message(request.clone(), target.clone());
    let mut item = HistoryItem::new(std::time::SystemTime::UNIX_EPOCH, target, request);
    item.withheld = withheld.iter().map(|w| (*w).to_owned()).collect();
    item.withheld_why = Some(hexe_core::vars::WithheldWhy::HostOutOfScope);
    EngineNotice::Recast(Box::new(RecastEvent::Completed {
        tab,
        send: SendId(1),
        summary: SendSummary {
            status: None,
            response_len: 0,
            elapsed: std::time::Duration::ZERO,
            redirects: 0,
        },
        item: Box::new(item),
        history_ids: Vec::new(),
    }))
}

/// P0.2 (`variables.md` tutorial checklist): the first cast of a session
/// that leaves a `{{name}}` as typed brings the "variables fill only
/// in-scope hosts" tip; a cast that filled everything does not; never over
/// an overlay (it waits for the next such cast), once a session, never in
/// mode off. (The first-visit card that takes its place the first time is
/// played in `headless_tests`.)
#[test]
fn the_first_withheld_cast_brings_its_tip_once() {
    let (mut app, _dir) = app_with(120, 40, "");
    app.state.live_notice(&withheld_notice(&[]), false);
    assert_eq!(tip_id(&app), None, "nothing was withheld");
    app.act(Action::CommandPalette);
    app.state.live_notice(&withheld_notice(&["token"]), false);
    assert_eq!(tip_id(&app), None, "never over an overlay");
    app.keys("esc");
    app.state.live_notice(&withheld_notice(&["token"]), false);
    assert_eq!(tip_id(&app), Some("vars-withheld"));
    app.settle();
    let screen = app.screen();
    assert!(
        screen.contains(
            "Variables fill only in-scope hosts. Add a scope rule or use a [target] table."
        ),
        "{screen}"
    );
    app.act(Action::Tutorial(TutorialCmd::TipOk));
    app.state.live_notice(&withheld_notice(&["token"]), false);
    assert_eq!(tip_id(&app), None, "once a session");
    let (mut off, _d) = app_with(120, 40, "[tutorial]\nmode = \"off\"\n");
    off.state.live_notice(&withheld_notice(&["token"]), false);
    assert_eq!(tip_id(&off), None, "mode off");
}
/// TX-T8: each Transmuter view has its own first-visit card (the panels
/// card names panel keys, so the recipe view never shows it), and the
/// panels chain reaching three transforms brings the from-panels tip once.
#[test]
fn the_recipe_view_has_its_own_card_and_the_chain_tip_comes_at_three() {
    use crate::action::TransmuterCmd;
    let (mut app, _dir) = app_with(100, 30, "");
    app.act(Action::Transmuter(TransmuterCmd::ShowRecipe));
    app.settle();
    assert_eq!(tour_id(&app), Some("transmuter-recipe"));
    app.keys("esc");
    // The panels view: its own card, then the chain.
    app.act(Action::Transmuter(TransmuterCmd::ShowPanels));
    app.settle();
    assert_eq!(tour_id(&app), Some("transmuter"));
    app.keys("esc");
    app.type_text("aGk=");
    for t in [
        hexe_core::transmuter::Transform::Base64Decode,
        hexe_core::transmuter::Transform::HexEncode,
    ] {
        app.act(Action::Transmuter(TransmuterCmd::Apply(t)));
        assert_eq!(tip_id(&app), None, "not before three");
    }
    app.act(Action::Transmuter(TransmuterCmd::Apply(
        hexe_core::transmuter::Transform::HexEncode,
    )));
    assert_eq!(tip_id(&app), Some("transmuter-chain"));
    let line = app.state.live_fill(
        &crate::tutorial::model::tips()
            .iter()
            .find(|t| t.id == "transmuter-chain")
            .expect("the tip")
            .text,
    );
    assert!(line.contains("Recipe from panels"), "{line}");
}

/// Playtest B8 / QA-2903: the first time Traffic › `proxy` shows rows
/// hidden by its hide list alone, the `assets` tip names the chip (a rising
/// edge; look only, it asks for nothing). Not while the user's own filter
/// narrows the list, and not with the list off.
#[test]
fn rows_hidden_by_the_list_bring_the_assets_tip() {
    use crate::shell::lens::{Lens, LensView};
    use crate::testkit::capture::fake::{shop_rows, History};
    let (mut app, _dir) = app_with(120, 40, "");
    let tip = crate::tutorial::model::tips()
        .iter()
        .find(|t| t.id == "assets-hidden")
        .expect("the tip");
    assert_eq!(tip.moment, Moment::AssetsHidden);
    // Harmless: it names a click on a chip that only changes what is
    // listed, and no key (the toggle ships unbound).
    assert!(
        !tip.text.contains('{') && !tip.short.contains('{'),
        "{tip:?}"
    );
    assert!(tip.text.contains("assets") && tip.text.contains("click"));

    let h = History::new(shop_rows());
    app.state.proxy.history = Some(h.len());
    app.install(Box::new(h.proxy()));
    assert_eq!(tip_id(&app), None, "installing is no action");
    app.act(LensView::Proxy.action());
    app.settle();
    let row = usize::from(app.state.context_row());
    let line = app.screen().lines().nth(row).unwrap_or_default().to_owned();
    assert!(
        app.screen().contains("[x] assets") && line.contains("19 of 20"),
        "{}",
        app.screen()
    );
    assert_eq!(tip_id(&app), Some("assets-hidden"));
    let screen = app.screen();
    assert!(screen.contains(&tip.text), "{screen}");
    app.act(Action::Tutorial(TutorialCmd::TipOk));
    // Still hidden: no second showing without a new edge.
    app.keys("down");
    assert_eq!(tip_id(&app), None);
    // Away and back: the edge again (at most three showings in all).
    app.act(Lens::Jobs.go_action());
    app.act(LensView::Proxy.action());
    assert_eq!(tip_id(&app), Some("assets-hidden"));
    app.act(Action::Tutorial(TutorialCmd::TipOk));

    // A Proxy with the list off never brings it.
    let (mut app, _dir) = app_with(120, 40, "[proxy]\nhistory_hide = []\n");
    let h = History::new(shop_rows());
    app.state.proxy.history = Some(h.len());
    let mut p = crate::tools::proxy::Proxy::default();
    {
        use crate::tools::Lifecycle as _;
        let cfg = crate::config::load(_dir.path()).unwrap_or_else(|e| panic!("{e}"));
        p.config_applied(
            &std::sync::Arc::new(cfg),
            &mut crate::tools::ToolCx::default(),
        );
    }
    app.install(Box::new(p));
    app.act(LensView::Proxy.action());
    assert_eq!(tip_id(&app), None);
}

/// Playtest E9: the first time Traffic › `proxy` is filtered by words
/// alone (the field closed), the `filter-terms` tip names a few terms. Not
/// while the filter has a term, not while the field is open.
#[test]
fn a_plain_text_filter_brings_the_terms_tip() {
    use crate::shell::lens::LensView;
    use crate::testkit::capture::fake::{shop_rows, History};
    let (mut app, _dir) = app_with(120, 40, "");
    let tip = crate::tutorial::model::tips()
        .iter()
        .find(|t| t.id == "filter-terms")
        .expect("the tip");
    assert_eq!(tip.moment, Moment::FilterPlainText);
    assert!(tip.text.contains("status:4xx") && !tip.text.contains('{'));
    let h = History::new(shop_rows());
    app.state.proxy.history = Some(h.len());
    app.install(Box::new(h.proxy()));
    app.act(LensView::Proxy.action());
    app.settle();
    // The assets tip comes first in a fresh project; out of the way.
    if tip_id(&app).is_some() {
        app.act(Action::Tutorial(TutorialCmd::TipOk));
    }
    // The filter tour comes with the field; carried on by typing.
    app.act(Action::Search);
    app.type_text("status:4xx");
    assert_eq!(tip_id(&app), None, "a term, the field open");
    app.keys("enter");
    assert_eq!(tip_id(&app), None, "a term is no plain text");
    app.act(Action::Search);
    app.keys("ctrl+u");
    app.type_text("login");
    assert_eq!(tip_id(&app), None, "the field is open");
    app.keys("enter");
    assert_eq!(tip_id(&app), Some("filter-terms"));
    assert!(app.screen().contains(&tip.text), "{}", app.screen());
}

/// Playtest E9: the first time Traffic › `proxy`'s filter field opens, the
/// `traffic-filter` card says what the filter reads; any key carries on and
/// types.
#[test]
fn the_filter_field_brings_its_tour() {
    use crate::shell::lens::LensView;
    use crate::testkit::capture::fake::{shop_rows, History};
    let (mut app, _dir) = app_with(120, 40, "[proxy]\nhistory_hide = []\n");
    let h = History::new(shop_rows());
    app.state.proxy.history = Some(h.len());
    app.install(Box::new(h.proxy()));
    app.act(LensView::Proxy.action());
    app.settle();
    assert_eq!(tour_id(&app), None, "the list alone brings no card");
    app.act(Action::Search);
    app.settle();
    assert_eq!(tour_id(&app), Some("traffic-filter"));
    let screen = app.screen();
    assert!(screen.contains("Tour · Filter"), "{screen}");
    assert!(screen.contains("status:4xx"), "{screen}");
    // The real-app run (PT-E9.1): the key is Tab, not the palette route,
    // and the last words are not clipped.
    assert!(screen.contains("Tab completes a field"), "{screen}");
    assert!(screen.contains("name."), "{screen}");
    // Typing carries on (seen) and still types.
    app.type_text("4");
    assert_eq!(tour_id(&app), None);
    assert!(app.state.tutorial.progress.toured("traffic-filter"));
    app.keys("esc");
    app.act(Action::Search);
    assert_eq!(tour_id(&app), None, "once");
}

/// TX-T17: an empty recipe over some input in the recipe view brings the
/// Suggest tip once (a rising edge); its key reads as the palette route
/// while it is unbound.
#[test]
fn an_empty_recipe_over_input_brings_the_suggest_tip() {
    use crate::action::TransmuterCmd;
    use crate::tools::AppRequest;
    let (mut app, _dir) = app_with(100, 30, "");
    app.act(Action::Transmuter(TransmuterCmd::ShowRecipe));
    app.settle();
    app.keys("esc");
    assert_eq!(tip_id(&app), None, "no input yet");
    app.request(AppRequest::SendToTransmuter {
        bytes: b"aGVsbG8=".to_vec(),
        from_transmuter: false,
    });
    app.act(Action::Transmuter(TransmuterCmd::ShowRecipe));
    assert_eq!(tip_id(&app), Some("transmuter-suggest"));
    let line = app.state.live_fill(
        &crate::tutorial::model::tips()
            .iter()
            .find(|t| t.id == "transmuter-suggest")
            .expect("the tip")
            .text,
    );
    assert!(line.contains("Suggest recipe"), "{line}");
}

/// BX3 (`hexglass.md` tutorial checklist): the first jump from HEXE's
/// browser brings the `browser-jump` tip once; its key is the browser's
/// (`[browser]`), and a second jump brings nothing new.
#[test]
fn a_jump_from_the_browser_brings_its_tip_once() {
    use crate::engine::bridge::{GoAnswer, GoReply, GoRequest, GoTo};
    let (mut app, _dir) = app_with(120, 40, "");
    let tip = crate::tutorial::model::tips()
        .iter()
        .find(|t| t.id == "browser-jump")
        .expect("the tip");
    assert_eq!(tip.moment, Moment::BrowserJump);
    let go = |app: &mut App, to: GoTo| {
        let (reply, mut rx) = GoReply::new();
        app.notice(EngineNotice::BrowserGo(Box::new(GoRequest {
            to,
            host: None,
            reply,
        })));
        app.settle();
        rx.try_recv().expect("an answer")
    };
    assert_eq!(tip_id(&app), None);
    assert_eq!(go(&mut app, GoTo::Held), GoAnswer::Moved("Held"));
    assert_eq!(tip_id(&app), Some("browser-jump"));
    let screen = app.screen();
    assert!(
        screen.contains("HEXE's browser moved you · nothing sent · Alt+G there"),
        "{screen}"
    );
    app.act(Action::Tutorial(TutorialCmd::TipOk));
    assert_eq!(go(&mut app, GoTo::Jobs), GoAnswer::Moved("Jobs"));
    assert_eq!(tip_id(&app), None, "a rising edge only");
}

/// Playtest E3: the first Traffic peek brings the `peek-resize` tip (a
/// rising edge; look only, it names the drag and the unbound layout
/// action by its palette route). The pair at the bottom is no peek.
#[test]
fn the_first_peek_brings_the_resize_tip() {
    use crate::action::ViewCmd;
    use crate::shell::lens::LensView;
    use crate::testkit::capture::fake::{shop_rows, History};
    let (mut app, _dir) = app_with(80, 24, "[proxy]\nhistory_hide = []\n");
    let tip = crate::tutorial::model::tips()
        .iter()
        .find(|t| t.id == "peek-resize")
        .expect("the tip");
    assert_eq!(tip.moment, Moment::PeekOpened);
    let h = History::new(shop_rows());
    app.state.proxy.history = Some(h.len());
    app.install(Box::new(h.proxy()));
    app.act(LensView::Proxy.action());
    app.settle();
    // The hide list's own tip comes first on this session; out of the way.
    if tip_id(&app) == Some("assets-hidden") {
        app.act(Action::Tutorial(TutorialCmd::TipNever));
        app.settle();
    }
    assert_eq!(tip_id(&app), None, "no peek yet");
    app.act(Action::View(ViewCmd::Peek));
    app.settle();
    assert_eq!(tip_id(&app), Some("peek-resize"), "{}", app.screen());
    let line = app.state.live_fill(&tip.text);
    assert!(line.contains("Drag the peek's rule"), "{line}");
    assert!(!line.contains('{'), "the unbound action is named: {line}");
    app.act(Action::Tutorial(TutorialCmd::TipOk));
    // Closing the peek is no edge.
    app.act(Action::View(ViewCmd::Peek));
    assert_eq!(tip_id(&app), None);
    // The pair at the bottom draws no peek: no edge.
    app.act(crate::tools::traffic_layout::TrafficLayout::Bottom.action());
    app.act(Action::View(ViewCmd::Peek));
    assert_eq!(tip_id(&app), None);
}

/// Playtest E3, Recast: the first time Recast draws the request above the
/// response brings the `recast-layout` tip, once a session, after the
/// Recast tour (look only: it names the drag and the unbound layout action
/// by its palette route).
#[test]
fn the_first_stacked_recast_brings_the_layout_tip() {
    use crate::tools::recast::layout::RecastLayout;
    let (mut app, _dir) = app_with(120, 40, "");
    let tip = crate::tutorial::model::tips()
        .iter()
        .find(|t| t.id == "recast-layout")
        .expect("the tip");
    assert_eq!(tip.moment, Moment::RecastStacked);
    app.act(Action::SelectTab(ToolId::Recast.tab()));
    app.act(Action::RecastNewTab);
    app.settle();
    // Side by side at 120 columns: no tip, the tour is up.
    assert_eq!(tour_id(&app), Some("recast"));
    assert_eq!(tip_id(&app), None);
    // Stacking carries on past the tour; the tip follows.
    app.act(RecastLayout::Stacked.action());
    app.settle();
    assert_eq!(tour_id(&app), None);
    assert_eq!(tip_id(&app), Some("recast-layout"), "{}", app.screen());
    let line = app.state.live_fill(&tip.text);
    assert!(line.contains("Drag the response rule"), "{line}");
    assert!(!line.contains('{'), "the unbound action is named: {line}");
    app.act(Action::Tutorial(TutorialCmd::TipOk));
    // Once a session: side by side and back brings nothing.
    app.act(RecastLayout::Side.action());
    app.act(RecastLayout::Stacked.action());
    assert_eq!(tip_id(&app), None);
    // Auto under 80 cells stacks: the tour goes first, the tip after it.
    let (mut app, _dir) = app_with(70, 24, "");
    app.act(Action::SelectTab(ToolId::Recast.tab()));
    assert_eq!(tip_id(&app), None, "no item yet");
    app.act(Action::RecastNewTab);
    app.settle();
    assert_eq!(tour_id(&app), Some("recast"));
    assert_eq!(tip_id(&app), None, "the tour first");
    app.act(Action::FocusNext);
    app.settle();
    assert_eq!(tip_id(&app), Some("recast-layout"), "{}", app.screen());
}

/// MR (`settings.md` §19 tutorial checklist): the first proxied request a
/// rule changed brings the `rule-rewrote` tip, once a session; it names
/// the unbound switch by its palette route. A request no rule changed
/// brings nothing.
#[test]
fn the_first_rewritten_request_brings_the_rule_tip() {
    let (mut app, _dir) = app_with(80, 24, "");
    let mut s = crate::tools::logger::tests::row(1);
    s.source = hexe_core::history::ToolSource::Proxy;
    let notice =
        |s: &hexe_core::history::HistorySummary| crate::engine::EngineNotice::HistoryAdded {
            summary: Box::new(s.clone()),
            total: 1,
        };
    app.notice(notice(&s));
    app.settle();
    assert_eq!(tip_id(&app), None, "nothing was rewritten");
    s.rewritten_by = Some("no-gzip".into());
    app.notice(notice(&s));
    app.settle();
    assert_eq!(tip_id(&app), Some("rule-rewrote"), "{}", app.screen());
    let tip = crate::tutorial::model::tips()
        .iter()
        .find(|t| t.id == "rule-rewrote")
        .expect("the tip");
    let line = app.state.live_fill(&tip.text);
    assert!(!line.contains('{'), "the unbound action is named: {line}");
    app.act(Action::Tutorial(TutorialCmd::TipOk));
    app.settle();
    app.notice(notice(&s));
    app.settle();
    assert_eq!(tip_id(&app), None, "once a session");
}

/// QA-2460: the `out-of-scope` tip reads the row's scope from the
/// summary's own scheme, host, port and path. Before the fix it parsed
/// the summary's path-only `url` as an absolute URL, which always
/// failed, so every proxied row looked out of scope and the tip fired
/// for in-scope rows (taking the `hook-flag` tip's slot). An in-scope
/// row brings no tip; an out-of-scope one does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn qa2460_the_out_of_scope_tip_reads_the_rows_own_parts() {
    let (mut app, _dir) = app_with(80, 24, "");
    let rig = crate::testkit::RealEngine::start().await;
    app.attach(&rig);
    rig.engine.handle().scope().set(
        hexe_core::scope::Scope::new()
            .include(hexe_core::scope::ScopeRule::host("127.0.0.1").expect("rule")),
    );
    let notice =
        |s: &hexe_core::history::HistorySummary| crate::engine::EngineNotice::HistoryAdded {
            summary: Box::new(s.clone()),
            total: 1,
        };
    let mut s = crate::tools::logger::tests::row(1);
    s.source = hexe_core::history::ToolSource::Proxy;
    // A row the include rule covers: no tip.
    s.scheme = hexe_core::net::Scheme::Http;
    s.host = "127.0.0.1".into();
    s.port = 18081;
    s.url = "/a1".into();
    app.notice(notice(&s));
    app.settle();
    assert_eq!(
        tip_id(&app),
        None,
        "an in-scope row brings no tip: {}",
        app.screen()
    );
    // A row outside the include rule: the tip.
    s.host = "example.com".into();
    app.notice(notice(&s));
    app.settle();
    assert_eq!(tip_id(&app), Some("out-of-scope"), "{}", app.screen());
    rig.shutdown(std::time::Duration::from_secs(3)).await;
}

/// BX-E (`browser.md` tutorial checklist): HEXE's browser started with
/// user extensions brings the `browser-extensions` tip; a launch without
/// them brings nothing. It names the unbound list by its palette route.
#[test]
fn a_launch_with_user_extensions_brings_the_extension_tip() {
    use crate::engine::browser::BrowserNotice;
    let (mut app, _dir) = app_with(80, 24, "");
    app.notice(crate::engine::EngineNotice::Browser(
        BrowserNotice::Started {
            port: 41873,
            extensions: 0,
        },
    ));
    app.settle();
    assert_eq!(tip_id(&app), None, "no user extension");
    app.notice(crate::engine::EngineNotice::Browser(
        BrowserNotice::Started {
            port: 41873,
            extensions: 2,
        },
    ));
    app.settle();
    assert_eq!(tip_id(&app), Some("browser-extensions"), "{}", app.screen());
    let tip = crate::tutorial::model::tips()
        .iter()
        .find(|t| t.id == "browser-extensions")
        .expect("the tip");
    let line = app.state.live_fill(&tip.text);
    assert!(!line.contains('{'), "the unbound action is named: {line}");
}

/// VIM: the first switch into vim mode brings its tip, once ever; the
/// switch back brings nothing.
#[test]
fn the_first_switch_into_vim_mode_brings_its_tip_once() {
    crate::editor::vim::seed(false);
    let (mut app, _dir) = app_with(80, 24, "");
    app.act(Action::EditorModeToggle);
    app.settle();
    assert_eq!(tip_id(&app), Some("vim-mode"), "{}", app.screen());
    app.act(Action::Tutorial(TutorialCmd::TipOk));
    app.act(Action::EditorModeToggle);
    app.settle();
    assert_eq!(tip_id(&app), None);
    app.act(Action::EditorModeToggle);
    app.settle();
    assert_eq!(tip_id(&app), None, "once ever");
    crate::editor::vim::seed(false);
}
