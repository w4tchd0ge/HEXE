//! Regression tests of the tutorial confirmation pass (QA-2080..2084) over
//! the real example project: the demo shop on loopback.

use std::time::Duration;

use super::headless_tests::{fixture_with, settle};
use crate::action::{Action, InsertionCmd};
use crate::app::Overlay;
use crate::testkit::{App, RealEngine};
use crate::tutorial::{model, Runner, TutorialCmd};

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

fn closing(app: &App) -> bool {
    app.state
        .tutorial
        .runner
        .as_ref()
        .is_some_and(Runner::closing)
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

/// Pumps until `f` holds or `rounds` pass.
async fn until(app: &mut App, rig: &mut RealEngine, rounds: usize, f: impl Fn(&App) -> bool) {
    for _ in 0..rounds {
        if f(app) {
            return;
        }
        app.pump(rig, Duration::from_millis(100)).await;
        app.tick(100);
        app.settle();
    }
}

/// Plays chapter `ci` by `[ Show me ]` until step `stop` is on screen.
async fn show_me_to(app: &mut App, rig: &mut RealEngine, ci: usize, stop: usize) {
    app.act(Action::Tutorial(TutorialCmd::Chapter(ci)));
    settle(app, rig).await;
    settle(app, rig).await;
    for si in 0..stop {
        assert_eq!(at(app), Some((ci, si)), "{}", app.screen());
        app.act(Action::Tutorial(TutorialCmd::ShowMe));
        settle(app, rig).await;
        until_moved(app, rig, (ci, si), 30).await;
    }
    assert_eq!(at(app), Some((ci, stop)), "{}", app.screen());
}

/// The scan tasks the Scanner tool holds.
fn tasks(app: &App) -> usize {
    app.state
        .tools
        .get(crate::tools::ToolId::Scanner.index())
        .and_then(|t| crate::tools::tutorial_facts_of(t.as_ref()).tasks)
        .unwrap_or(0)
}

/// QA-2080: chapter 5's "Move to the value of q" completes on its own when
/// the `Tab` that finished the step before already landed on q.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_do_step_already_done_on_entry_completes() {
    let (mut app, mut rig) = fixture_with(80, 24, None).await;
    let ci = chapter("insertion-points");
    show_me_to(&mut app, &mut rig, ci, 2).await;
    app.act(Action::Insertion(InsertionCmd::Next));
    settle(&mut app, &mut rig).await;
    assert_eq!(
        app.state.tutorial_probe().point.as_deref(),
        Some("param.value q"),
        "one Tab lands on q (as in the QA run)\n{}",
        app.screen()
    );
    assert_eq!(
        at(&app),
        Some((ci, 4)),
        "steps 3 and 4 are both done\n{}",
        app.screen()
    );
}

/// QA-2083, QA-2303: chapter 6's run step wants the reflected input check:
/// another check is refused before it is sent (no scan task), the step
/// holds with a one-line nudge; the right one then completes it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_scan_step_waits_for_the_reflected_input_check() {
    let (mut app, mut rig) = fixture_with(80, 24, None).await;
    let ci = chapter("scan");
    app.act(Action::Tutorial(TutorialCmd::Chapter(ci)));
    settle(&mut app, &mut rig).await;
    settle(&mut app, &mut rig).await;
    assert_eq!(at(&app), Some((ci, 0)));
    // QA-2302: the list opens by the user's key (step 1).
    app.act(Action::Insertion(InsertionCmd::Open));
    settle(&mut app, &mut rig).await;
    assert_eq!(at(&app), Some((ci, 1)), "{}", app.screen());
    // The first row that is not the reflected input check.
    let other = match &app.state.overlay {
        Some(Overlay::Menu(m)) => m.levels().iter().enumerate().find_map(|(li, l)| {
            l.entries.iter().enumerate().find_map(|(ri, e)| match e {
                crate::menu::Entry::Item(it)
                    if it.action.id() == "insertion.scan"
                        && !it.label.to_lowercase().contains("reflected") =>
                {
                    Some((li, ri))
                }
                _ => None,
            })
        }),
        _ => None,
    };
    let Some((level, row)) = other else {
        panic!("no other check in the list\n{}", app.screen());
    };
    let before = tasks(&app);
    app.act(Action::ActivateMenuRow { level, row });
    until(&mut app, &mut rig, 10, |a| tasks(a) > before).await;
    settle(&mut app, &mut rig).await;
    assert_eq!(tasks(&app), before, "the other check was refused, not sent");
    assert_eq!(at(&app), Some((ci, 1)), "the step holds\n{}", app.screen());
    assert!(
        app.screen().contains("Not that one"),
        "the nudge\n{}",
        app.screen()
    );
    // The right one, by [ Show me ]: the step completes.
    app.act(Action::Tutorial(TutorialCmd::ShowMe));
    settle(&mut app, &mut rig).await;
    until_moved(&mut app, &mut rig, (ci, 1), 40).await;
    assert_eq!(at(&app), Some((ci, 2)), "{}", app.screen());
    let forced = app
        .state
        .tutorial
        .runner
        .as_ref()
        .is_some_and(|r| r.forced.contains(&(ci, 1)));
    assert!(
        !forced,
        "the reflected input scan completed it, not Show me"
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// CQ-16: `Quick scan for Reflected input: unencoded syntax characters`
/// completed "Run the Reflected input check", and step 4 then said `One
/// issue. Open it.` over a list of six. Only the row that ends in
/// "Reflected input" is taken and lit, and it reports the one issue.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_scan_step_takes_only_the_check_it_names_and_finds_one_issue() {
    let (mut app, mut rig) = fixture_with(80, 24, None).await;
    let ci = chapter("scan");
    app.act(Action::Tutorial(TutorialCmd::Chapter(ci)));
    settle(&mut app, &mut rig).await;
    settle(&mut app, &mut rig).await;
    app.act(Action::Insertion(InsertionCmd::Open));
    settle(&mut app, &mut rig).await;
    assert_eq!(at(&app), Some((ci, 1)), "{}", app.screen());
    let rows: Vec<(usize, usize, String)> = match &app.state.overlay {
        Some(Overlay::Menu(m)) => m
            .levels()
            .iter()
            .enumerate()
            .flat_map(|(li, l)| {
                l.entries
                    .iter()
                    .enumerate()
                    .filter_map(move |(ri, e)| match e {
                        crate::menu::Entry::Item(it) if it.action.id() == "insertion.scan" => {
                            Some((li, ri, it.label.clone()))
                        }
                        _ => None,
                    })
            })
            .collect(),
        _ => Vec::new(),
    };
    let named: Vec<&(usize, usize, String)> = rows
        .iter()
        .filter(|(_, _, l)| l.contains("Reflected input"))
        .collect();
    assert!(named.len() >= 2, "several rows carry the name: {rows:?}");
    let ends: Vec<&&(usize, usize, String)> = named
        .iter()
        .filter(|(_, _, l)| l.ends_with("Reflected input"))
        .collect();
    assert_eq!(ends.len(), 1, "one row ends there: {rows:?}");
    // The longer-named check is refused like any other.
    let Some((level, row, _)) = named
        .iter()
        .find(|(_, _, l)| !l.ends_with("Reflected input"))
    else {
        panic!("no longer-named row: {rows:?}");
    };
    let before = tasks(&app);
    app.act(Action::ActivateMenuRow {
        level: *level,
        row: *row,
    });
    until(&mut app, &mut rig, 10, |a| tasks(a) > before).await;
    settle(&mut app, &mut rig).await;
    assert_eq!(tasks(&app), before, "refused, not sent");
    assert_eq!(at(&app), Some((ci, 1)), "the step holds\n{}", app.screen());
    assert!(app.screen().contains("Not that one"), "{}", app.screen());
    // The card says why, and the named row is still on screen beside it
    // at 80×24.
    let screen = app.screen();
    assert!(screen.contains("another check"), "{screen}");
    assert!(
        screen.lines().any(
            |l| l.contains("Quick scan for Reflected input") && !l.contains("Reflected input:")
        ),
        "{screen}"
    );
    // The named row completes it.
    let (level, row, _) = **ends[0];
    app.act(Action::ActivateMenuRow { level, row });
    until_moved(&mut app, &mut rig, (ci, 1), 40).await;
    assert_eq!(at(&app), Some((ci, 2)), "{}", app.screen());
    // On to "One issue. Open it.": the list holds one.
    for step in 2..4 {
        app.act(Action::Tutorial(TutorialCmd::ShowMe));
        settle(&mut app, &mut rig).await;
        until_moved(&mut app, &mut rig, (ci, step), 40).await;
    }
    assert_eq!(at(&app), Some((ci, 4)), "{}", app.screen());
    until(&mut app, &mut rig, 40, |a| a.screen().contains("Issues (")).await;
    let screen = app.screen();
    assert!(screen.contains("One issue. Open it."), "{screen}");
    assert!(screen.contains("Issues (1)"), "{screen}");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// A busy disk: the Scan chapter's request is read later than its `wait`
/// lasts. The points open once it is there, not on the exchange shown before
/// (its point then stood in the wrong request, and the engine refused the
/// check), and not at all in another chapter.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_points_wait_for_the_chapters_own_request() {
    let (mut app, mut rig) = fixture_with(80, 24, None).await;
    let request = |app: &App| {
        let bytes = app.state.tutorial_probe().tool.request;
        bytes.map(|b| String::from_utf8_lossy(&b).into_owned())
    };
    let ci = chapter("scan");
    let start = |app: &mut App, ci: usize| {
        app.act(Action::Tutorial(TutorialCmd::Chapter(ci)));
        // Nothing the engine answers is taken in here, only time passes.
        for _ in 0..8 {
            app.tick(400);
            app.settle();
        }
    };
    app.act(Action::Tutorial(TutorialCmd::Chapter(chapter(
        "getting-around",
    ))));
    settle(&mut app, &mut rig).await;
    let before = request(&app).unwrap_or_default();
    assert!(!before.is_empty() && !before.contains("/search?q=hexe"));

    start(&mut app, ci);
    let screen = app.screen();
    assert_eq!(request(&app), None, "read already\n{screen}");
    assert!(app.state.insertion.is_none(), "{screen}");
    settle(&mut app, &mut rig).await;
    let screen = app.screen();
    let point = app.state.tutorial_probe().point;
    assert_eq!(point.as_deref(), Some("param.value q"), "{screen}");
    let view = app.state.insertion.as_ref();
    let in_request = view.map(|v| v.request().as_bytes().to_vec());
    assert_eq!(in_request, app.state.tutorial_probe().tool.request);

    // Left before it came: the other chapter starts without the points.
    app.act(Action::Tutorial(TutorialCmd::Chapter(chapter(
        "getting-around",
    ))));
    settle(&mut app, &mut rig).await;
    start(&mut app, ci);
    let other = chapter("traffic");
    start(&mut app, other);
    settle(&mut app, &mut rig).await;
    let screen = app.screen();
    assert_eq!(at(&app), Some((other, 0)), "{screen}");
    assert!(app.state.insertion.is_none(), "{screen}");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The Scan steps are about q: their list of checks opens there whatever
/// point `Tab` made hot. At a header it lit no row, and at `sort` the named
/// check found nothing, so the later steps spoke of an issue that was not
/// there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_scan_steps_list_opens_at_q_whatever_point_is_hot() {
    let (mut app, mut rig) = fixture_with(80, 24, None).await;
    let ci = chapter("scan");
    app.act(Action::Tutorial(TutorialCmd::Chapter(ci)));
    settle(&mut app, &mut rig).await;
    settle(&mut app, &mut rig).await;
    // Step 1 from a header, then step 2, its list closed, from `sort`.
    for (step, keys) in [(0, "tab tab tab tab"), (1, "esc tab")] {
        assert_eq!(at(&app), Some((ci, step)), "{}", app.screen());
        app.keys(keys);
        let hot = app.state.tutorial_probe().point;
        assert!(
            hot.as_deref().is_some_and(|p| p != "param.value q"),
            "{keys}: {hot:?}\n{}",
            app.screen()
        );
        app.keys("enter");
        settle(&mut app, &mut rig).await;
        assert_eq!(at(&app), Some((ci, 1)), "{keys}\n{}", app.screen());
        assert_eq!(
            app.state.tutorial_probe().point.as_deref(),
            Some("param.value q"),
            "{keys}\n{}",
            app.screen()
        );
        let row = match &app.state.overlay {
            Some(Overlay::Menu(m)) => m
                .levels()
                .last()
                .and_then(|l| l.entries.get(l.selected?))
                .map(|e| e.label().to_owned()),
            _ => None,
        };
        assert!(
            row.as_deref()
                .is_some_and(|l| l.ends_with("Reflected input")),
            "{keys}: {row:?} is highlighted\n{}",
            app.screen()
        );
    }
    // That row scans q, and the issue the steps go on about is there.
    app.keys("enter");
    settle(&mut app, &mut rig).await;
    until_moved(&mut app, &mut rig, (ci, 1), 40).await;
    assert_eq!(at(&app), Some((ci, 2)), "{}", app.screen());
    let scanned: Vec<String> = rig
        .engine
        .handle()
        .scan_tasks()
        .iter()
        .map(|t| crate::app::tutorial_app::point_label(&t.spec.point))
        .collect();
    assert_eq!(scanned, ["param.value q"]);
    for step in 2..4 {
        app.act(Action::Tutorial(TutorialCmd::ShowMe));
        settle(&mut app, &mut rig).await;
        until_moved(&mut app, &mut rig, (ci, step), 40).await;
    }
    assert_eq!(at(&app), Some((ci, 4)), "{}", app.screen());
    until(&mut app, &mut rig, 40, |a| a.screen().contains("Issues (")).await;
    let screen = app.screen();
    assert!(screen.contains("One issue. Open it."), "{screen}");
    assert!(screen.contains("Issues (1)"), "{screen}");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-2084: the chapter 1 closing line names the keys its steps named
/// (`?`, `Esc`), never `F1` or a palette route.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_closing_line_names_the_keys_the_steps_taught() {
    let (mut app, mut rig) = fixture_with(80, 24, None).await;
    let ci = chapter("look-around");
    app.act(Action::Tutorial(TutorialCmd::Chapter(ci)));
    settle(&mut app, &mut rig).await;
    let mut taught = Vec::new();
    for _ in 0..12 {
        if closing(&app) {
            break;
        }
        let Some(from) = at(&app) else { break };
        if let Some(step) = app.state.tutorial_step() {
            taught.push(app.state.tutorial_fill(&step.words));
        }
        app.act(Action::Tutorial(TutorialCmd::ShowMe));
        settle(&mut app, &mut rig).await;
        until_moved(&mut app, &mut rig, from, 20).await;
    }
    assert!(closing(&app), "chapter 1's closing line\n{}", app.screen());
    let learned = model::builtin()
        .and_then(|t| t.chapters.get(ci))
        .map(|c| app.state.tutorial_fill_learned(&c.learned))
        .unwrap_or_default();
    let help = app.state.tutorial_fill("{app.help}");
    let help_taught = taught
        .iter()
        .find(|w| w.contains("lists every key"))
        .and_then(|w| w.split(' ').next())
        .unwrap_or_default()
        .to_owned();
    assert!(
        learned.contains(&format!("{help_taught} keys")),
        "taught {help_taught:?} (now {help:?}), learned: {learned}"
    );
    assert!(!learned.contains("palette ›"), "{learned}");
    assert!(learned.contains("Esc back"), "{learned}");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-2084: chapter 2's peek step says to select the row first (the filter
/// selects nothing).
#[test]
fn the_peek_step_says_to_select_the_row() {
    let ch = model::builtin()
        .and_then(|t| t.chapters.get(chapter("traffic")))
        .unwrap_or_else(|| panic!("no chapter"));
    let step = ch.steps.get(1).unwrap_or_else(|| panic!("no step 2"));
    assert!(step.words.starts_with("Select it"), "{}", step.words);
    assert!(
        step.words.contains("{traffic.peek@history}"),
        "{}",
        step.words
    );
}

/// QA-2082: the reset dialog keeps Cancel the default, says so, and `y`
/// (named in its key line) forgets.
#[test]
fn the_reset_dialog_says_what_enter_does_and_y_forgets() {
    let mut app = App::sized(120, 40);
    app.lens();
    app.state.tutorial.progress.practice("redirect");
    app.act(Action::Tutorial(TutorialCmd::Reset));
    app.settle();
    let keys = match &app.state.overlay {
        Some(Overlay::Dialog(d)) => d.keys.clone(),
        other => panic!("no dialog: {other:?}"),
    };
    assert!(!keys.starts_with("Enter forgets"), "{keys}");
    assert!(keys.contains("Y or Tab, Enter forgets"), "{keys}");
    assert!(keys.contains("Enter or Esc stays"), "{keys}");
    // Enter: Cancel, the default; nothing is forgotten.
    app.keys("enter");
    app.settle();
    assert!(app.state.overlay.is_none());
    assert!(app.state.tutorial.progress.practiced("redirect"));
    // Tab, Enter: Forget.
    app.act(Action::Tutorial(TutorialCmd::Reset));
    app.settle();
    app.keys("tab enter");
    app.settle();
    assert!(!app.state.tutorial.progress.practiced("redirect"));
    assert!(app.screen().contains("Tutorial progress forgotten"));
    // Y: Forget.
    app.state.tutorial.progress.practice("redirect");
    app.act(Action::Tutorial(TutorialCmd::Reset));
    app.settle();
    app.keys("y");
    app.settle();
    assert!(app.state.overlay.is_none());
    assert!(!app.state.tutorial.progress.practiced("redirect"));
}

/// The Scanner tool.
fn scanner(app: &App) -> Option<&crate::tools::scanner::Scanner> {
    app.state
        .tools
        .get(crate::tools::ToolId::Scanner.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<crate::tools::scanner::Scanner>())
}

/// QA-2081: practice task 4 can be done in the example project: it ships
/// a recipe (in its own directory, never the user's config), the rerun
/// form offers it, and the rerun with it ticks the task.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn practice_task_4_reruns_the_scan_with_the_shipped_recipe() {
    use crate::tools::scanner::actions::ScannerCmd;
    use crate::tools::scanner::form::Field;
    let (mut app, mut rig) = fixture_with(160, 45, None).await;
    assert!(!app.state.tutorial.progress.practiced("recipe"));
    // The recipe is in the example project's own directory.
    let project = crate::engine::DataPaths::under(rig.dir.path()).project_dir;
    let file = project
        .join(hexe_core::recipe::RECIPES_DIR)
        .join(hexe_core::recipe::file_name_for(
            crate::engine::example::PRACTICE_RECIPE,
        ));
    assert!(file.is_file(), "{}", file.display());
    // A scan to rerun: chapter 6's run step, then out of the tutorial.
    let ci = chapter("scan");
    show_me_to(&mut app, &mut rig, ci, 2).await;
    app.act(Action::Tutorial(TutorialCmd::Leave));
    settle(&mut app, &mut rig).await;
    assert!(!app.state.tutorial.running());
    until(&mut app, &mut rig, 60, |a| {
        a.state.tutorial_probe().tool.task_state.as_deref() == Some("done")
    })
    .await;
    assert_eq!(tasks(&app), 1);
    // Jobs › scans, the task's Rerun with changes… form.
    let show = Action::from_id("scanner.show").unwrap_or_else(|| panic!("scanner.show"));
    app.act(show);
    settle(&mut app, &mut rig).await;
    app.act(Action::Scanner(ScannerCmd::RerunEdit));
    until(&mut app, &mut rig, 40, |a| {
        scanner(a)
            .and_then(|s| s.rerun_form())
            .is_some_and(|f| f.options.is_some())
    })
    .await;
    app.act(Action::Scanner(ScannerCmd::FormOpen(Field::Recipe.index())));
    settle(&mut app, &mut rig).await;
    let rows: Vec<String> = scanner(&app)
        .and_then(|s| s.rerun_form())
        .and_then(|f| f.picker.as_ref())
        .map(|p| p.rows.iter().map(|r| r.label.clone()).collect())
        .unwrap_or_default();
    let Some(at) = rows
        .iter()
        .position(|l| l == crate::engine::example::PRACTICE_RECIPE)
    else {
        panic!("the recipe is offered: {rows:?}\n{}", app.screen());
    };
    app.act(Action::Scanner(ScannerCmd::FormPick(
        u16::try_from(at).unwrap_or(0),
    )));
    app.act(Action::Scanner(ScannerCmd::FormButton(0)));
    until(&mut app, &mut rig, 80, |a| {
        a.state.tutorial.progress.practiced("recipe")
    })
    .await;
    assert!(
        app.state.tutorial.progress.practiced("recipe"),
        "tasks {}\n{}",
        tasks(&app),
        app.screen()
    );
    rig.shutdown(Duration::from_secs(3)).await;
}
