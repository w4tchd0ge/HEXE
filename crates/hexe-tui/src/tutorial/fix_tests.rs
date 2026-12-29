//! Regression tests of the third real-app pass (QA-2050, QA-2051, QA-2056)
//! over the real example project: the demo shop on loopback.

use std::time::Duration;

use super::headless_tests::{fixture_with, lit_anchor, settle, USER_CONFIG};
use crate::action::Action;
use crate::app::Overlay;
use crate::testkit::{App, RealEngine};
use crate::tools::ToolId;
use crate::tutorial::{model, TutorialCmd};

/// The index of chapter `id`.
fn chapter(id: &str) -> usize {
    model::builtin()
        .and_then(|t| t.chapters.iter().position(|c| c.id == id))
        .unwrap_or_else(|| panic!("no chapter {id}"))
}

/// Where the tutorial is.
fn at(app: &App) -> Option<(usize, usize)> {
    app.state
        .tutorial
        .runner
        .as_ref()
        .and_then(|r| r.at)
        .map(|p| (p.chapter, p.step))
}

/// Pumps the engine until the tutorial leaves `(ci, si)` or `rounds` pass.
async fn until_moved(app: &mut App, rig: &mut RealEngine, from: (usize, usize), rounds: usize) {
    for _ in 0..rounds {
        if at(app) != Some(from) {
            return;
        }
        app.pump(rig, Duration::from_millis(100)).await;
        app.tick(100);
        app.settle();
    }
}

/// Pumps until the shown Recast item holds `n` attempts with a response.
async fn until_attempts(app: &mut App, rig: &mut RealEngine, n: usize) {
    for _ in 0..crate::testkit::engine::polls(100) {
        let p = app.state.tutorial_probe();
        if p.tool.attempts == Some(n) && p.tool.response.is_some() {
            return;
        }
        app.pump(rig, Duration::from_millis(100)).await;
        app.tick(100);
        app.settle();
    }
    panic!("no attempt {n}:\n{}", app.screen());
}

/// In the shown request editor, selects the first `from` and types `to`
/// over it (a double click on the token, then typing).
fn retype(app: &mut App, from: &str, to: &str) {
    let active = app.state.active;
    let selected = app
        .state
        .tools
        .view_mut(active)
        .and_then(|t| t.sources_mut())
        .and_then(|s| s.insertion_host())
        .is_some_and(|(_, ed)| {
            let i = ed
                .message()
                .as_bytes()
                .windows(from.len())
                .position(|w| w == from.as_bytes());
            i.map(|i| ed.set_selection(hexe_core::http::Span::new(i, i + from.len())))
                .is_some()
        });
    assert!(selected, "no {from:?} in the request:\n{}", app.screen());
    app.type_text(to);
}

/// The Content-Length header's value and the body's length of `raw`.
fn lengths(raw: &[u8]) -> (Option<usize>, usize) {
    let text = String::from_utf8_lossy(raw);
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let declared = head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.eq_ignore_ascii_case("content-length")
            .then(|| v.trim().parse().ok())
            .flatten()
    });
    (declared, body.len())
}

/// Chapter 4 up to its edit step, by `[ Show me ]` (select, send to
/// Recast, the first cast): the edit step on screen.
async fn to_the_edit_step(app: &mut App, rig: &mut RealEngine) -> usize {
    let ci = chapter("recast");
    app.act(Action::Tutorial(TutorialCmd::Chapter(ci)));
    settle(app, rig).await;
    for si in 0..3 {
        assert_eq!(at(app), Some((ci, si)), "{}", app.screen());
        app.act(Action::Tutorial(TutorialCmd::ShowMe));
        settle(app, rig).await;
        until_moved(app, rig, (ci, si), 30).await;
    }
    assert_eq!(at(app), Some((ci, 3)), "the edit step\n{}", app.screen());
    ci
}

/// QA-2050: in the example project the Recast item starts with Cast
/// Settings' `Content-Length` fix on, so the `-3` the user types is cast
/// with its length right; the shop takes it (`201`, `"items": -3`) and only
/// then does the step say so.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_cart_edit_is_cast_with_its_length_right_and_the_shop_takes_it() {
    let (mut app, mut rig) = fixture_with(80, 24, None).await;
    let ci = to_the_edit_step(&mut app, &mut rig).await;
    // The option is the tab's own, shown in Cast Settings as anywhere.
    let auto = app
        .state
        .tools
        .get(ToolId::Recast.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<crate::tools::recast::Recast>())
        .and_then(|r| r.set().active())
        .is_some_and(|t| t.options().update_content_length);
    assert!(auto, "the example project's Recast item fixes the length");
    retype(&mut app, "\"qty\":3", "\"qty\":-3");
    app.keys("ctrl+space");
    until_attempts(&mut app, &mut rig, 2).await;
    let p = app.state.tutorial_probe();
    let request = p.tool.request.clone().unwrap_or_default();
    let (declared, body) = lengths(&request);
    assert_eq!(declared, Some(body), "the shown request's length is right");
    let response =
        String::from_utf8_lossy(p.tool.response.as_deref().unwrap_or_default()).into_owned();
    assert!(response.starts_with("HTTP/1.1 201"), "{response}");
    assert!(response.contains("\"items\": -3"), "{response}");
    until_moved(&mut app, &mut rig, (ci, 3), 10).await;
    assert_eq!(at(&app), Some((ci, 4)), "the lead step\n{}", app.screen());
    assert!(app.screen().contains("accepted -3"), "{}", app.screen());
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-2050: a cast the shop refuses (the length fix turned off, so the
/// edited body's `Content-Length` is stale: `400`) never reaches the card
/// claiming the lead; the callout says what went wrong and how to retry,
/// and the retry with the length right completes the step.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_cast_says_so_and_waits_for_the_retry() {
    let (mut app, mut rig) = fixture_with(80, 24, None).await;
    let ci = to_the_edit_step(&mut app, &mut rig).await;
    // The tab's fix off (the allowed action), then the edit and the cast.
    app.act(Action::RecastAutoContentLength);
    retype(&mut app, "\"qty\":3", "\"qty\":-3");
    app.keys("ctrl+space");
    until_attempts(&mut app, &mut rig, 2).await;
    app.settle();
    let p = app.state.tutorial_probe();
    let response =
        String::from_utf8_lossy(p.tool.response.as_deref().unwrap_or_default()).into_owned();
    assert!(response.starts_with("HTTP/1.1 400"), "{response}");
    assert_eq!(at(&app), Some((ci, 3)), "still the edit step");
    assert!(
        app.screen().contains("The shop refused it"),
        "{}",
        app.screen()
    );
    // Back on, cast again: the length is fixed, the shop takes it.
    app.act(Action::RecastAutoContentLength);
    app.keys("ctrl+space");
    until_attempts(&mut app, &mut rig, 3).await;
    until_moved(&mut app, &mut rig, (ci, 3), 10).await;
    assert_eq!(at(&app), Some((ci, 4)), "{}", app.screen());
    rig.shutdown(Duration::from_secs(3)).await;
}

/// Chapter 6's first step with its check list open (the chapter's start
/// state, whatever chapter 5 left).
async fn on_the_scan_step(app: &mut App, rig: &mut RealEngine) -> usize {
    let ci = chapter("scan");
    app.act(Action::Tutorial(TutorialCmd::Chapter(ci)));
    settle(app, rig).await;
    settle(app, rig).await;
    assert_eq!(at(app), Some((ci, 0)));
    // QA-2302: step 1 lists the checks by the user's own key; step 2 runs
    // one from the list.
    app.act(Action::Insertion(crate::action::InsertionCmd::Open));
    settle(app, rig).await;
    assert_eq!(at(app), Some((ci, 1)), "{}", app.screen());
    ci
}

fn menu_open(app: &App) -> bool {
    matches!(app.state.overlay, Some(Overlay::Menu(_)))
}

/// Pumps until the scan task runs or is done.
async fn until_scanned(app: &mut App, rig: &mut RealEngine, ci: usize) {
    until_moved(app, rig, (ci, 1), 40).await;
    assert_eq!(at(app), Some((ci, 2)), "the scan ran\n{}", app.screen());
    let state = app.state.tutorial_probe().tool.task_state;
    assert!(
        matches!(state.as_deref(), Some("running" | "done")),
        "{state:?}"
    );
}

/// QA-2051, QA-2302: chapter 6 starts on the points of `param.value q`
/// (chapter 5 no longer ends in a menu its closing line has to close); its
/// first step opens the check list by the user's own key; closing the list
/// leaves the run step on (the keys and the pointer open it again), and
/// choosing the check from the reopened list completes the step with a
/// real scan.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_check_list_closed_and_reopened_is_still_the_step() {
    let (mut app, mut rig) = fixture_with(80, 24, None).await;
    // Chapter 5 to its closing line: its list closes there (the closing
    // line's `Enter` is its own).
    let c5 = chapter("insertion-points");
    app.act(Action::Tutorial(TutorialCmd::Chapter(c5)));
    settle(&mut app, &mut rig).await;
    for _ in 0..8 {
        let on = at(&app);
        let closing = app
            .state
            .tutorial
            .runner
            .as_ref()
            .is_some_and(crate::tutorial::Runner::closing);
        if closing || on.is_none_or(|(c, _)| c != c5) {
            break;
        }
        app.act(Action::Tutorial(TutorialCmd::ShowMe));
        settle(&mut app, &mut rig).await;
        if let Some(from) = on {
            until_moved(&mut app, &mut rig, from, 20).await;
        }
    }
    let closing = app
        .state
        .tutorial
        .runner
        .as_ref()
        .is_some_and(crate::tutorial::Runner::closing);
    assert!(closing, "chapter 5's closing line\n{}", app.screen());
    assert!(!menu_open(&app), "the list closed for the closing line");
    app.keys("enter");
    settle(&mut app, &mut rig).await;
    settle(&mut app, &mut rig).await;
    let ci = chapter("scan");
    assert_eq!(at(&app), Some((ci, 0)), "{}", app.screen());
    assert!(!menu_open(&app), "no list before its key\n{}", app.screen());
    assert_eq!(
        app.state.tutorial_probe().point.as_deref(),
        Some("param.value q"),
        "{}",
        app.screen()
    );
    app.keys("enter");
    settle(&mut app, &mut rig).await;
    assert_eq!(at(&app), Some((ci, 1)), "{}", app.screen());
    assert!(menu_open(&app), "Enter listed the checks\n{}", app.screen());
    // Closed: the step stays, its anchor is gone, [ Take me back ] is offered.
    app.keys("esc");
    settle(&mut app, &mut rig).await;
    assert!(!menu_open(&app));
    assert_eq!(at(&app), Some((ci, 1)), "closing the list is not leaving");
    assert!(app.state.tutorial.running());
    assert!(
        app.screen().contains("[ Take me back ]"),
        "{}",
        app.screen()
    );
    // Reopened by its own key (insertion mode is still on: `Enter`).
    app.act(Action::Insertion(crate::action::InsertionCmd::Open));
    settle(&mut app, &mut rig).await;
    assert!(menu_open(&app), "reopened\n{}", app.screen());
    // The lit row, chosen with the mouse.
    let lit = app
        .hits()
        .notes_for(crate::app::tutorial_app::TUTORIAL_NOTE)
        .find_map(|(slot, n)| match (slot, n) {
            (crate::app::tutorial_app::ANCHOR_SLOT, crate::hit::LayoutNote::Area(r)) => Some(r),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no lit row\n{}", app.screen()));
    app.click(lit.x + 1, lit.y);
    settle(&mut app, &mut rig).await;
    until_scanned(&mut app, &mut rig, ci).await;
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-2051: `[ Take me back ]` with the list open and with it closed (and
/// insertion mode left) reopens it on `param.value q`; `[ Show me ]` from
/// the closed state runs the check for real.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn take_me_back_and_show_me_recover_the_check_list() {
    let (mut app, mut rig) = fixture_with(160, 45, None).await;
    let ci = on_the_scan_step(&mut app, &mut rig).await;
    assert!(menu_open(&app), "{}", app.screen());
    // With the list open.
    app.act(Action::Tutorial(TutorialCmd::TakeBack));
    settle(&mut app, &mut rig).await;
    settle(&mut app, &mut rig).await;
    assert!(menu_open(&app), "open again\n{}", app.screen());
    assert_eq!(at(&app), Some((ci, 1)));
    // Closed and insertion mode left (two `Esc`s; the second would leave
    // the tutorial only with nothing to close).
    app.keys("esc");
    settle(&mut app, &mut rig).await;
    app.act(Action::Insertion(crate::action::InsertionCmd::Toggle));
    settle(&mut app, &mut rig).await;
    assert!(!menu_open(&app) && app.state.insertion.is_none());
    app.act(Action::Tutorial(TutorialCmd::TakeBack));
    settle(&mut app, &mut rig).await;
    settle(&mut app, &mut rig).await;
    assert!(menu_open(&app), "reopened\n{}", app.screen());
    assert_eq!(
        app.state.tutorial_probe().point.as_deref(),
        Some("param.value q")
    );
    // Closed again: [ Show me ] reopens it and runs the check.
    app.keys("esc");
    settle(&mut app, &mut rig).await;
    app.act(Action::Tutorial(TutorialCmd::ShowMe));
    settle(&mut app, &mut rig).await;
    settle(&mut app, &mut rig).await;
    until_scanned(&mut app, &mut rig, ci).await;
    let forced = app
        .state
        .tutorial
        .runner
        .as_ref()
        .is_some_and(|r| r.forced.contains(&(ci, 1)));
    assert!(!forced, "a real scan, not a forced step");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// With the real checks: the list opens on the check the step names, so
/// one `Enter` runs it. Another row, run by key or by click, is refused
/// before anything is sent; the lit row has not moved and has the highlight
/// again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_enter_runs_the_named_check_after_a_refused_key_and_click() {
    let (mut app, mut rig) = fixture_with(80, 24, None).await;
    let ci = on_the_scan_step(&mut app, &mut rig).await;
    let tasks = |app: &App| app.state.tutorial_probe().tool.tasks.unwrap_or(0);
    let before = tasks(&app);
    let Some(lit) = lit_anchor(&app) else {
        panic!("no lit row\n{}", app.screen());
    };
    for by in ["key", "click"] {
        if by == "key" {
            app.keys("up enter");
        } else {
            let other = app.hits().lowered().find_map(|(r, t)| {
                let row = matches!(t, crate::hit::HitTarget::MenuRow { .. });
                (row && r.y != lit.y).then_some(r)
            });
            let other = other.unwrap_or_else(|| panic!("one row\n{}", app.screen()));
            app.click(other.x + 2, other.y);
        }
        settle(&mut app, &mut rig).await;
        let screen = app.screen();
        assert!(menu_open(&app), "{by}: the list stays\n{screen}");
        assert!(screen.contains("Not that one"), "{by}\n{screen}");
        assert_eq!(tasks(&app), before, "{by}: nothing was sent\n{screen}");
        assert_eq!(lit_anchor(&app), Some(lit), "{by}: it moved\n{screen}");
    }
    app.keys("enter");
    settle(&mut app, &mut rig).await;
    until_scanned(&mut app, &mut rig, ci).await;
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-MENU-1: where the arrow keys moved the page, a click on the lit row
/// runs that row. The press moved the page, and the release met the row that
/// had come under the pointer: another check, which the step refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_click_runs_the_named_check_where_the_arrow_keys_moved_the_page() {
    let (mut app, mut rig) = fixture_with(80, 24, None).await;
    let ci = on_the_scan_step(&mut app, &mut rig).await;
    let opened = lit_anchor(&app);
    let mut keys = 0;
    while keys < 10 || lit_anchor(&app) == opened {
        keys += 1;
        assert!(keys < 30, "the page never moves\n{}", app.screen());
        app.keys("up");
    }
    let Some(lit) = lit_anchor(&app) else {
        panic!("the lit row left the page\n{}", app.screen());
    };
    app.click(lit.x + 2, lit.y);
    settle(&mut app, &mut rig).await;
    until_scanned(&mut app, &mut rig, ci).await;
    rig.shutdown(Duration::from_secs(3)).await;
}

/// `Not that one … Run the lit row` is about the open list: once it is
/// closed there is no lit row, and the line goes with it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_the_list_ends_the_line_about_the_refused_check() {
    let (mut app, mut rig) = fixture_with(80, 24, None).await;
    on_the_scan_step(&mut app, &mut rig).await;
    app.keys("up enter");
    settle(&mut app, &mut rig).await;
    assert!(app.screen().contains("Not that one"), "{}", app.screen());
    app.keys("esc");
    settle(&mut app, &mut rig).await;
    let screen = app.screen();
    assert!(!menu_open(&app), "{screen}");
    assert!(!screen.contains("Not that one"), "{screen}");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// `[ Skip ]` and `Esc leave`, clicked over the open list of checks: the
/// chapter's insertion mode ends, and its list goes with it (it stayed, over
/// the next chapter or the app).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn skip_and_leave_close_the_list_of_checks() {
    for cmd in [TutorialCmd::Skip, TutorialCmd::Leave] {
        let (mut app, mut rig) = fixture_with(80, 24, None).await;
        on_the_scan_step(&mut app, &mut rig).await;
        assert!(menu_open(&app), "{}", app.screen());
        let button = crate::hit::HitTarget::Button(Box::new(Action::Tutorial(cmd)));
        let (x, y) = app.find(|t| *t == button);
        app.click(x, y);
        settle(&mut app, &mut rig).await;
        let screen = app.screen();
        assert!(app.state.overlay.is_none(), "{cmd:?}\n{screen}");
        assert!(app.state.insertion.is_none(), "{cmd:?}\n{screen}");
        rig.shutdown(Duration::from_secs(3)).await;
    }
}

/// QA-2056: a gutter drag and the resize keys during the tutorial (any
/// chapter) and in the example project after it leave the user's
/// `config.toml` byte for byte as it was; the layout applies for the
/// session. Out of the example project the same drag is written (the
/// route is live).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_layout_change_in_the_tutorial_never_writes_the_users_config() {
    use sha2::Digest;
    let (mut app, mut rig) = fixture_with(160, 45, None).await;
    let file = rig
        .dir
        .path()
        .join("user-config")
        .join(crate::config::CONFIG_FILE);
    let sum = |f: &std::path::Path| {
        let bytes = std::fs::read(f).unwrap_or_default();
        sha2::Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    // The file the app writes its layouts to, as a real start sets it.
    app.state.config_file = Some(file.clone());
    let before = sum(&file);
    let drag = |app: &mut App, by: i32| {
        let tool = app.state.active;
        let (x, y) = app.find(|t| t.gutter().is_some_and(|(t, b)| t == tool && b == 0));
        let to = u16::try_from(i32::from(x) + by).unwrap_or(x);
        app.drag((x, y), (to, y));
    };
    let ratio = |app: &App| {
        app.state
            .active_tool()
            .map(|t| t.resizable().split_ratio())
            .unwrap_or_default()
    };
    // Chapter 2 (Traffic), mid-step: a drag and the resize keys.
    app.act(Action::Tutorial(TutorialCmd::Chapter(chapter("traffic"))));
    settle(&mut app, &mut rig).await;
    let was = ratio(&app);
    drag(&mut app, -6);
    settle(&mut app, &mut rig).await;
    assert_ne!(ratio(&app), was, "the drag applies for the session");
    app.keys("shift+f11 ctrl+f11");
    settle(&mut app, &mut rig).await;
    // The tutorial left: still the example project.
    app.act(Action::Tutorial(TutorialCmd::Leave));
    app.state.overlay = None;
    drag(&mut app, 4);
    app.act(Action::PaneGrow);
    settle(&mut app, &mut rig).await;
    for _ in 0..5 {
        app.pump(&mut rig, Duration::from_millis(100)).await;
    }
    assert_eq!(sum(&file), before, "config.toml changed");
    assert_eq!(
        std::fs::read_to_string(&file).unwrap_or_default(),
        USER_CONFIG
    );
    // Control: out of the example project the drag is saved.
    app.state.example = None;
    drag(&mut app, -4);
    settle(&mut app, &mut rig).await;
    let mut written = false;
    for _ in 0..crate::testkit::engine::polls(100) {
        app.pump(&mut rig, Duration::from_millis(100)).await;
        if sum(&file) != before {
            written = true;
            break;
        }
    }
    assert!(written, "the control drag was never written");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-2057: insertion mode entered on Traffic's request is left when Held
/// (the same tool, another lens) comes to the front.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_lens_of_the_same_tool_leaves_insertion_mode() {
    let (mut app, mut rig) = fixture_with(160, 45, None).await;
    // Chapter 6's start state: the search request, its points shown.
    app.act(Action::Tutorial(TutorialCmd::Chapter(chapter("scan"))));
    settle(&mut app, &mut rig).await;
    settle(&mut app, &mut rig).await;
    app.act(Action::Tutorial(TutorialCmd::Leave));
    app.state.overlay = None;
    app.settle();
    // UX-03-06 #1: leaving the tutorial ends the mode it opened; the user
    // turns it on again themselves.
    assert!(app.state.insertion.is_none(), "{}", app.screen());
    app.act(Action::Insertion(
        crate::tools::insertion::InsertionCmd::Toggle,
    ));
    app.settle();
    assert!(app.state.insertion.is_some(), "{}", app.screen());
    app.act(Action::GoLens(crate::shell::lens::Lens::Held));
    settle(&mut app, &mut rig).await;
    assert!(app.state.insertion.is_none(), "{}", app.screen());
    assert!(!app.screen().contains("INSERTION"), "{}", app.screen());
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-2052: the help's ` Esc close ` is a button: a click closes it.
#[test]
fn the_helps_esc_close_is_a_button() {
    let mut app = App::sized(120, 40);
    app.lens();
    app.act(Action::Help);
    app.settle();
    assert!(matches!(app.state.overlay, Some(Overlay::Help(_))));
    let (x, y) = app.find(|t| *t == crate::hit::HitTarget::Button(Box::new(Action::Cancel)));
    app.click(x, y);
    assert!(app.state.overlay.is_none(), "{}", app.screen());
}
