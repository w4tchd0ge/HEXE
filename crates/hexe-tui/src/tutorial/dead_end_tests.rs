//! What a user does beside the tutorial's path is no dead end (QA-TUT-1):
//! the key a card names works, or `[ Take me back ]` brings its place back.
//! Over the real example project, the demo shop on loopback.

use std::time::Duration;

use super::headless_tests::{fixture_with, lit_anchor, play_step, press_step, settle, wait_drawn};
use crate::action::Action;
use crate::app::tutorial_app::{CALLOUT_SLOT, TUTORIAL_NOTE};
use crate::app::Overlay;
use crate::hit::{HitTarget, LayoutNote};
use crate::testkit::{App, RealEngine};
use crate::tutorial::{model, CardButton, TutorialCmd};

const Q: Option<&str> = Some("param.value q");

/// Where the tutorial is: the chapter's id and the step.
fn at(app: &App) -> Option<(&'static str, usize)> {
    let r = app.state.tutorial.runner.as_ref()?;
    let at = r.at?;
    Some((r.data.chapters.get(at.chapter)?.id.as_str(), at.step))
}

async fn run(app: &mut App, rig: &mut RealEngine, cmd: TutorialCmd) {
    app.act(Action::Tutorial(cmd));
    settle(app, rig).await;
    settle(app, rig).await;
}

async fn keys(app: &mut App, rig: &mut RealEngine, keys: &str) {
    app.keys(keys);
    settle(app, rig).await;
}

/// The app at chapter `id`, brought to `step` by `[ Show me ]`.
async fn on(id: &str, step: usize, w: u16, h: u16) -> (App, RealEngine) {
    let (mut app, mut rig) = fixture_with(w, h, None).await;
    to(&mut app, &mut rig, id, step).await;
    (app, rig)
}

async fn to(app: &mut App, rig: &mut RealEngine, id: &str, step: usize) {
    let ci = model::builtin()
        .and_then(|t| t.chapters.iter().position(|c| c.id == id))
        .unwrap_or_else(|| panic!("no chapter {id}"));
    run(app, rig, TutorialCmd::Chapter(ci)).await;
    for si in 0..step {
        assert_eq!(at(app), Some((id, si)), "{}", app.screen());
        run(app, rig, TutorialCmd::ShowMe).await;
        wait_drawn(app, rig, |a| at(a) != Some((id, si))).await;
        assert!(!forced(app, si), "step {si}\n{}", app.screen());
    }
    assert_eq!(at(app), Some((id, step)), "{}", app.screen());
}

/// True if `[ Show me ]` counted step `si` as done although it was not.
fn forced(app: &App, si: usize) -> bool {
    let r = app.state.tutorial.runner.as_ref();
    r.is_some_and(|r| r.forced.iter().any(|(_, s)| *s == si))
}

async fn filter(app: &mut App, rig: &mut RealEngine, text: &str) {
    app.act(Action::GoLens(crate::shell::lens::Lens::Traffic));
    app.act(Action::Search).type_text(text);
    keys(app, rig, "enter").await;
    let rows = app.state.tutorial_probe().tool.list.and_then(|l| l.rows);
    let rows = rows.unwrap_or_default();
    assert!(
        !rows.is_empty() && rows.iter().all(|r| r.path.contains(text)),
        "{}",
        app.screen()
    );
}

fn point(app: &App) -> Option<String> {
    app.state.tutorial_probe().point
}

fn menu_open(app: &App) -> bool {
    matches!(app.state.overlay, Some(Overlay::Menu(_)))
}

/// The points of the chapter's scans so far.
fn scanned(rig: &RealEngine) -> Vec<String> {
    let tasks = rig.engine.handle().scan_tasks();
    let label =
        |t: &hexe_core::scanner::ScanTask| crate::app::tutorial_app::point_label(&t.spec.point);
    tasks.iter().map(label).collect()
}

/// A filter hid the search request: the chapter started without a point,
/// `[ Take me back ]` changed nothing, and `[ Show me ]` went on to an issue
/// that no scan had found.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_filter_in_traffic_does_not_hide_the_search_request() {
    let (mut app, mut rig) = fixture_with(80, 24, None).await;
    filter(&mut app, &mut rig, "/export").await;
    to(&mut app, &mut rig, "scan", 0).await;
    assert_eq!(point(&app).as_deref(), Q, "{}", app.screen());
    keys(&mut app, &mut rig, "enter").await;
    assert_eq!(at(&app), Some(("scan", 1)), "{}", app.screen());

    run(&mut app, &mut rig, TutorialCmd::Leave).await;
    filter(&mut app, &mut rig, "/export").await;
    run(&mut app, &mut rig, TutorialCmd::Start).await;
    run(&mut app, &mut rig, TutorialCmd::Card(CardButton::Continue)).await;
    assert_eq!(at(&app), Some(("scan", 1)), "{}", app.screen());
    assert_eq!(point(&app).as_deref(), Q, "{}", app.screen());
    assert!(menu_open(&app), "{}", app.screen());
    assert!(lit_anchor(&app).is_some(), "{}", app.screen());

    keys(&mut app, &mut rig, "enter").await;
    wait_drawn(&mut app, &mut rig, |a| at(a) == Some(("scan", 2))).await;
    assert_eq!(scanned(&rig), ["param.value q"], "{}", app.screen());
    rig.shutdown(Duration::from_secs(3)).await;
}

/// `Esc`, which the status line offers, hides the points. The key the card
/// names is another one then, the line that refused it named it all the
/// same, and the button did nothing in chapter 6.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hidden_points_come_back_by_the_cards_button() {
    let two = "Not yet · the Take me back button shows the points again";
    for (id, step, before, key, says) in [
        ("insertion-points", 2, "", "f9", two),
        ("insertion-points", 3, "shift+tab shift+tab tab", "f9", two),
        (
            "scan",
            0,
            "",
            "enter",
            "Not yet · the Take me back button shows the point again",
        ),
    ] {
        let first = if id == "scan" { 0 } else { 2 };
        let (mut app, mut rig) = on(id, first, 80, 24).await;
        keys(&mut app, &mut rig, before).await;
        assert_eq!(at(&app), Some((id, step)), "{}", app.screen());
        keys(&mut app, &mut rig, "esc").await;
        assert_eq!(point(&app), None, "{}", app.screen());
        keys(&mut app, &mut rig, key).await;
        let screen = app.screen();
        assert_eq!(at(&app), Some((id, step)), "{screen}");
        assert!(screen.contains(says), "{id} {step}\n{screen}");
        let button = Action::Tutorial(TutorialCmd::TakeBack);
        let (x, y) = app.find(|t| *t == HitTarget::Button(Box::new(button.clone())));
        app.click(x, y);
        settle(&mut app, &mut rig).await;
        settle(&mut app, &mut rig).await;
        let screen = app.screen();
        assert_eq!(at(&app), Some((id, step)), "{screen}");
        assert!(point(&app).is_some(), "{id} {step}\n{screen}");
        assert!(!screen.contains("Not yet"), "{screen}");
        // The card's own key does its step now.
        let own = if id == "scan" { "enter" } else { "tab" };
        keys(&mut app, &mut rig, own).await;
        assert_ne!(at(&app), Some((id, step)), "{}", app.screen());
        rig.shutdown(Duration::from_secs(3)).await;
    }
}

/// `[ Show me ]` where the place was left goes back to it first: it went on
/// without showing anything.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn show_me_goes_back_to_a_place_that_was_left() {
    let (mut app, mut rig) = on("insertion-points", 2, 80, 24).await;
    keys(&mut app, &mut rig, "esc").await;
    assert_eq!(point(&app), None, "{}", app.screen());
    run(&mut app, &mut rig, TutorialCmd::ShowMe).await;
    wait_drawn(&mut app, &mut rig, |a| {
        at(a) != Some(("insertion-points", 2))
    })
    .await;
    assert_eq!(point(&app).as_deref(), Q, "{}", app.screen());
    assert!(!forced(&app, 2), "{}", app.screen());
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The chapter map, opened over the list of checks, closes the exchange. The
/// insertion mode outlived it: after `[ Continue ]`, `Enter` on the lit row
/// only closed the list, without a scan and without a word.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_map_over_the_list_of_checks_ends_its_mode() {
    let (mut app, mut rig) = on("scan", 1, 80, 24).await;
    assert!(menu_open(&app), "{}", app.screen());
    run(&mut app, &mut rig, TutorialCmd::Start).await;
    assert!(app.state.insertion.is_none(), "{}", app.screen());
    run(&mut app, &mut rig, TutorialCmd::Card(CardButton::Continue)).await;
    assert_eq!(at(&app), Some(("scan", 1)), "{}", app.screen());
    assert!(menu_open(&app), "{}", app.screen());
    keys(&mut app, &mut rig, "enter").await;
    wait_drawn(&mut app, &mut rig, |a| at(a) == Some(("scan", 2))).await;
    assert_eq!(scanned(&rig), ["param.value q"], "{}", app.screen());
    rig.shutdown(Duration::from_secs(3)).await;
}

/// An older scan that found nothing was the selected one: `Enter` said so,
/// and the next card spoke of evidence that was not on the screen.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_scan_without_an_issue_is_not_the_step() {
    let (mut app, mut rig) = fixture_with(80, 24, None).await;
    let mut older = super::headless_tests::listening_oob_task();
    // No two scans of a project share a number (a row is named by it).
    older.number = 900;
    app.notice(crate::engine::EngineNotice::Scan {
        scan: 901,
        update: crate::engine::ScanUpdate::Task(Box::new(older)),
    });
    to(&mut app, &mut rig, "scan", 4).await;
    wait_drawn(&mut app, &mut rig, |a| {
        let facts = a.state.tutorial_probe().tool;
        facts.task_state.as_deref() == Some("done") && a.screen().contains("Issues (1)")
    })
    .await;
    // The older one: nothing opens, the step stays.
    keys(&mut app, &mut rig, "up enter").await;
    assert_eq!(at(&app), Some(("scan", 4)), "{}", app.screen());
    // The chapter's own, which the step had selected.
    keys(&mut app, &mut rig, "down enter").await;
    wait_drawn(&mut app, &mut rig, |a| {
        at(a) == Some(("scan", 5)) && lit_anchor(a).is_some()
    })
    .await;
    assert_eq!(at(&app), Some(("scan", 5)), "{}", app.screen());
    assert!(lit_anchor(&app).is_some(), "{}", app.screen());
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The step's list opens on the search request only: over another one it
/// opened wherever the mode stood, and the named check went to that request.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_list_of_checks_opens_on_no_other_request() {
    let (mut app, mut rig) = on("scan", 1, 160, 45).await;
    keys(&mut app, &mut rig, "esc esc esc").await;
    let (x, y) = app.find_text("/account");
    app.click(x, y);
    settle(&mut app, &mut rig).await;
    keys(&mut app, &mut rig, "f9").await;
    let other = point(&app);
    assert!(other.is_some() && other.as_deref() != Q, "{}", app.screen());
    keys(&mut app, &mut rig, "enter").await;
    settle(&mut app, &mut rig).await;
    assert_eq!(at(&app), Some(("scan", 1)), "{}", app.screen());
    assert_eq!(point(&app).as_deref(), Q, "{}", app.screen());
    assert!(menu_open(&app), "{}", app.screen());
    assert!(scanned(&rig).is_empty(), "{:?}", scanned(&rig));
    rig.shutdown(Duration::from_secs(3)).await;
}

/// A click on the card's words is no click elsewhere: the points stay.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_click_on_the_cards_words_leaves_the_points_on() {
    let (mut app, mut rig) = on("scan", 0, 80, 24).await;
    let card = app
        .hits()
        .notes_for(TUTORIAL_NOTE)
        .find_map(|(slot, n)| match n {
            LayoutNote::Area(r) if slot == CALLOUT_SLOT => Some(r),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no card\n{}", app.screen()));
    let words = card
        .positions()
        .find(|p| app.hits().hit(p.x, p.y) == Some(&HitTarget::Overlay))
        .unwrap_or_else(|| panic!("no words\n{}", app.screen()));
    app.click(words.x, words.y);
    settle(&mut app, &mut rig).await;
    assert_eq!(point(&app).as_deref(), Q, "{}", app.screen());
    assert_eq!(at(&app), Some(("scan", 0)), "{}", app.screen());
    rig.shutdown(Duration::from_secs(3)).await;
}

/// `[ Skip ]` closes what the step asked for: the palette and the help stayed
/// open, over the next chapter's first card.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn skip_closes_the_palette_and_the_help() {
    for (id, step, opens, next) in [
        ("getting-around", 5, "app.palette", "map"),
        ("look-around", 4, "app.help", "traffic"),
    ] {
        let (mut app, mut rig) = on(id, step, 80, 24).await;
        let open = Action::from_id(opens).unwrap_or_else(|| panic!("no {opens}"));
        app.act(open);
        settle(&mut app, &mut rig).await;
        assert!(app.state.overlay.is_some(), "{}", app.screen());
        run(&mut app, &mut rig, TutorialCmd::Skip).await;
        assert!(app.state.overlay.is_none(), "{}", app.screen());
        assert_eq!(at(&app), Some((next, 0)), "{}", app.screen());
        rig.shutdown(Duration::from_secs(3)).await;
    }
}

/// The filter this chapter's first step sets was still on when the chapter
/// was started again: halfway to its start state the step counted as done.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chapter_started_again_begins_at_its_first_step() {
    let list = |app: &App| {
        let list = app.state.tutorial_probe().tool.list.unwrap_or_default();
        (list.query, list.shown, list.total, list.list_only)
    };
    let (mut app, mut rig) = on("traffic", 0, 80, 24).await;
    wait_drawn(&mut app, &mut rig, |a| list(a).1.is_some()).await;
    let first = list(&app);
    assert!(first.0.is_empty(), "{first:?}\n{}", app.screen());
    run(&mut app, &mut rig, TutorialCmd::ShowMe).await;
    wait_drawn(&mut app, &mut rig, |a| at(a) == Some(("traffic", 1))).await;
    assert_ne!(list(&app), first, "{}", app.screen());
    to(&mut app, &mut rig, "traffic", 0).await;
    wait_drawn(&mut app, &mut rig, |a| list(a) == first).await;
    assert_eq!(list(&app), first, "{}", app.screen());
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The help, open over the step, took the moves of `[ Show me ]`: nothing was
/// filtered, and the tutorial went on to `Select it` over the whole list.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn show_me_works_under_the_open_help() {
    let (mut app, mut rig) = on("traffic", 0, 80, 24).await;
    app.act(Action::Help);
    settle(&mut app, &mut rig).await;
    assert!(app.state.overlay.is_some(), "{}", app.screen());
    run(&mut app, &mut rig, TutorialCmd::ShowMe).await;
    wait_drawn(&mut app, &mut rig, |a| at(a) != Some(("traffic", 0))).await;
    assert!(!forced(&app, 0), "{}", app.screen());
    let rows = app.state.tutorial_probe().tool.list.and_then(|l| l.rows);
    let paths: Vec<String> = rows.into_iter().flatten().map(|r| r.path).collect();
    assert!(
        paths.len() == 1 && paths[0].starts_with("/api/v1/export"),
        "{paths:?}\n{}",
        app.screen()
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// `[ Show me ]` on a step that cannot be done (here its Recast tab was
/// closed) goes on, so nobody is stuck, but does not say that it did it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_could_not_be_shown_is_not_claimed() {
    let (mut app, mut rig) = on("recast", 2, 80, 24).await;
    run(&mut app, &mut rig, TutorialCmd::Leave).await;
    app.act(Action::RecastCloseTab);
    run(&mut app, &mut rig, TutorialCmd::Start).await;
    run(&mut app, &mut rig, TutorialCmd::Card(CardButton::Continue)).await;
    assert_eq!(at(&app), Some(("recast", 2)), "{}", app.screen());
    app.act(Action::Tutorial(TutorialCmd::ShowMe));
    app.tick(crate::tutorial::SHOW_GRACE.as_millis() as u64 + 100);
    app.settle();
    let screen = app.screen();
    assert_eq!(at(&app), Some(("recast", 3)), "{screen}");
    assert!(forced(&app, 2), "{screen}");
    assert!(screen.contains("That did not work here"), "{screen}");
    assert!(!screen.contains("Cast it once ·"), "{screen}");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The button is on every card whose place was left, so every step needs
/// moves for it, in the wide layout too.
#[test]
fn every_step_has_a_way_back() {
    let data = model::builtin().unwrap_or_else(|| panic!("the tutorial does not load"));
    for ch in &data.chapters {
        assert!(!ch.restore.is_empty(), "{}", ch.id);
        for (si, step) in ch.steps.iter().enumerate().skip(1) {
            let wide = step.wide.as_deref().unwrap_or(step);
            let there = !step.restore.is_empty() && !wide.restore.is_empty();
            assert!(there, "{} step {}", ch.id, si + 1);
        }
    }
}

/// Every step, left in the middle: both lists are narrowed to other rows and
/// another tool is shown. Then `[ Continue ]` brings the step's place back and
/// the step is done there, or (`shown`) the place stays left and `[ Show me ]`
/// goes back to it first.
async fn places_come_back(w: u16, h: u16, shown: bool) {
    let data = model::builtin().unwrap_or_else(|| panic!("the tutorial does not load"));
    let (mut app, mut rig) = fixture_with(w, h, None).await;
    let mut lost = Vec::new();
    for (ci, ch) in data.chapters.iter().enumerate() {
        run(&mut app, &mut rig, TutorialCmd::Chapter(ci)).await;
        for si in 0..ch.steps.len() {
            let name = format!("{w}x{h} {} step {}", ch.id, si + 1);
            if at(&app) != Some((ch.id.as_str(), si)) {
                // A step whose check already held as it came on was done by
                // the move that finished the step before it (QA-2080, e.g.
                // one `insertion.next` lands straight on `param.value q`): it
                // was never a place to land on, so it is no dead end.
                let done_on_entry = app
                    .state
                    .tutorial
                    .runner
                    .as_ref()
                    .is_some_and(|r| r.completed.contains(&(ci, si)));
                if done_on_entry {
                    continue;
                }
                lost.push(format!("{name}: not there\n{}", app.screen()));
                break;
            }
            elsewhere(&mut app, &mut rig).await;
            let played = if shown {
                let (now, probe) = (app.now(), app.state.tutorial_probe());
                if let Some(r) = app.state.tutorial.runner.as_mut() {
                    r.resume(now, &probe);
                }
                app.state.tutorial_recheck();
                app.state.dirty = true;
                app.settle();
                press_step(&mut app, &mut rig, ci, si).await
            } else {
                app.act(Action::Tutorial(TutorialCmd::Start));
                app.act(Action::Tutorial(TutorialCmd::Card(CardButton::Continue)));
                settle(&mut app, &mut rig).await;
                play_step(&mut app, &mut rig, ci, si).await
            };
            if !(played.completed && !played.forced && (shown || played.anchored)) {
                lost.push(format!("{name}: {played:?}\n{}", app.screen()));
                break;
            }
        }
    }
    assert!(lost.is_empty(), "{}", lost.join("\n\n"));
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Leaves the tutorial, narrows Traffic and the Map to other rows, and shows
/// the findings.
async fn elsewhere(app: &mut App, rig: &mut RealEngine) {
    use crate::shell::lens::Lens;
    app.act(Action::Tutorial(TutorialCmd::Leave));
    // From the whole list: a filter opens with what it holds.
    let traffic = ["nav.cancel", "nav.cancel", "history.filter.reset"].as_slice();
    let map = ["target.show_site_map", "target.filter.clear"].as_slice();
    for (lens, whole) in [(Lens::Traffic, traffic), (Lens::Map, map)] {
        app.act(Action::GoLens(lens));
        for id in whole {
            app.act(Action::from_id(id).unwrap_or_else(|| panic!("no {id}")));
        }
        app.act(Action::Search).type_text("static").keys("enter");
        let narrow = wait_drawn(app, rig, |a| {
            let rows = a.state.tutorial_probe().tool.list.and_then(|l| l.rows);
            rows.is_some_and(|rows| {
                !rows.is_empty() && !rows.iter().any(|r| r.path.contains("/api/"))
            })
        })
        .await;
        assert!(narrow, "{lens:?} is not narrowed\n{}", app.screen());
    }
    app.act(Action::GoLens(Lens::Findings));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_place_comes_back_80x24() {
    places_come_back(80, 24, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_place_comes_back_160x45() {
    places_come_back(160, 45, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_step_is_shown_from_another_place() {
    places_come_back(80, 24, true).await;
}
