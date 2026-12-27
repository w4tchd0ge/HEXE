//! Regression tests of the 2026-11-20 fresh-eyes playtest (QA-2300..2319)
//! over the real example project: the demo shop on loopback.

use std::time::Duration;

use super::headless_tests::{fixture_with, settle};
use crate::action::Action;
use crate::app::Overlay;
use crate::testkit::{App, RealEngine};
use crate::tutorial::{model, words, TutorialCmd};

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

/// True once step `(ci, si)` was counted done.
fn completed(app: &App, ci: usize, si: usize) -> bool {
    app.state
        .tutorial
        .runner
        .as_ref()
        .is_some_and(|r| r.completed.contains(&(ci, si)))
}

/// Starts chapter `id` from its own start state.
async fn start(app: &mut App, rig: &mut RealEngine, id: &str) -> usize {
    let ci = chapter(id);
    app.act(Action::Tutorial(TutorialCmd::Chapter(ci)));
    settle(app, rig).await;
    assert_eq!(at(app), Some((ci, 0)), "{}", app.screen());
    ci
}

/// QA-2301: a "type X" step completes only on the whole word, applied
/// with `Enter`; every character typed before goes into the field (none
/// runs as a command), at both sizes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_typed_step_waits_for_the_whole_word_and_types_only_into_its_field() {
    for (w, h) in [(80, 24), (160, 45)] {
        let (mut app, mut rig) = fixture_with(w, h, None).await;
        // Traffic: `/`, then `export`, then Enter.
        let ci = start(&mut app, &mut rig, "traffic").await;
        app.keys("/");
        settle(&mut app, &mut rig).await;
        for (i, c) in "export".chars().enumerate() {
            app.type_text(&c.to_string());
            settle(&mut app, &mut rig).await;
            assert!(
                !completed(&app, ci, 0),
                "{w}x{h}: Traffic done after {} letters\n{}",
                i + 1,
                app.screen()
            );
        }
        let query = app
            .state
            .active_tool()
            .and_then(|t| crate::tools::tutorial_facts_of(t).list)
            .map(|l| l.query)
            .unwrap_or_default();
        assert_eq!(
            query, "export",
            "{w}x{h}: every letter typed into the filter"
        );
        app.keys("enter");
        settle(&mut app, &mut rig).await;
        assert!(completed(&app, ci, 0), "{w}x{h}\n{}", app.screen());

        // Settings: `/`, then `theme`, then Enter.
        let ci = start(&mut app, &mut rig, "settings").await;
        app.act(Action::Tutorial(TutorialCmd::ShowMe));
        settle(&mut app, &mut rig).await;
        assert_eq!(at(&app), Some((ci, 1)), "{w}x{h}\n{}", app.screen());
        app.keys("/");
        settle(&mut app, &mut rig).await;
        for (i, c) in "theme".chars().enumerate() {
            app.type_text(&c.to_string());
            settle(&mut app, &mut rig).await;
            assert!(
                !completed(&app, ci, 1),
                "{w}x{h}: Settings done after {} letters (it was on `th`)\n{}",
                i + 1,
                app.screen()
            );
            // Nothing ran as a command: no setting changed, no field open.
            let facts = app.state.tutorial_probe().tool;
            assert!(facts.settings_changed.is_empty(), "{w}x{h}: {facts:?}");
            assert!(
                facts.list.as_ref().is_some_and(|l| l.editing),
                "{w}x{h}: the search left the keyboard after {} letters",
                i + 1
            );
        }
        app.keys("enter");
        settle(&mut app, &mut rig).await;
        assert!(completed(&app, ci, 1), "{w}x{h}\n{}", app.screen());
        rig.shutdown(Duration::from_secs(3)).await;
    }
}

/// QA-2301: the key a step names stays the key of the place it is pressed
/// in when focus moves into a field first (`/` read `palette › Search or
/// filter` once the filter prompt had the keyboard).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_step_keeps_naming_its_key_once_a_prompt_has_the_keyboard() {
    let (mut app, mut rig) = fixture_with(160, 45, None).await;
    start(&mut app, &mut rig, "traffic").await;
    app.keys("/");
    settle(&mut app, &mut rig).await;
    let screen = app.screen();
    assert!(!screen.contains("palette ›"), "{screen}");
    assert!(screen.contains("press /,"), "{screen}");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-2303: on the Scan step another check is refused **before** it is
/// sent: the menu stays open, no scan task starts, the step says so; the
/// lit reflected-input row then runs and completes it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wrong_check_is_refused_before_anything_is_sent() {
    let (mut app, mut rig) = fixture_with(160, 45, None).await;
    let ci = start(&mut app, &mut rig, "scan").await;
    // Step 1: the checks are listed by the user's own key.
    app.act(Action::Tutorial(TutorialCmd::ShowMe));
    settle(&mut app, &mut rig).await;
    assert_eq!(at(&app), Some((ci, 1)), "{}", app.screen());
    let Some(Overlay::Menu(menu)) = &app.state.overlay else {
        panic!("no checks menu:\n{}", app.screen());
    };
    let wrong = menu.levels().first().and_then(|l| {
        l.entries.iter().position(|e| {
            matches!(e, crate::menu::Entry::Item(it)
                if it.action.id() == "insertion.scan"
                    && !it.label.to_lowercase().contains("reflect"))
        })
    });
    let Some(row) = wrong else {
        panic!("no other check in the menu:\n{}", app.screen());
    };
    let tasks = |app: &App| app.state.tutorial_probe().tool.tasks.unwrap_or(0);
    let before = tasks(&app);
    app.act(Action::ActivateMenuRow { level: 0, row });
    settle(&mut app, &mut rig).await;
    app.pump(&mut rig, Duration::from_millis(300)).await;
    settle(&mut app, &mut rig).await;
    assert_eq!(tasks(&app), before, "a scan started:\n{}", app.screen());
    assert!(
        matches!(app.state.overlay, Some(Overlay::Menu(_))),
        "the menu closed:\n{}",
        app.screen()
    );
    assert_eq!(at(&app), Some((ci, 1)));
    assert!(
        app.state
            .tutorial
            .runner
            .as_ref()
            .and_then(|r| r.step.as_ref())
            .is_some_and(|s| s.wrong),
        "the step does not say what went wrong"
    );
    assert!(app.screen().contains("Not that one"), "{}", app.screen());
    // The lit row runs.
    app.act(Action::Tutorial(TutorialCmd::ShowMe));
    for _ in 0..crate::testkit::engine::polls(100) {
        if completed(&app, ci, 1) {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(100)).await;
        app.tick(100);
        app.settle();
    }
    assert!(completed(&app, ci, 1), "{}", app.screen());
    assert_eq!(tasks(&app), before + 1);
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-2302: the Scan chapter's start state is drawn as soon as it is set:
/// its `wait` resumes inside a frame's layout, and the loop (and the test
/// driver, which draws as the loop does) draws again at once. Before, the
/// points stayed undrawn until the next wake — the insertion toast's
/// expiry, 4 s later.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_scan_steps_start_state_is_drawn_without_waiting_for_a_wake() {
    let (mut app, mut rig) = fixture_with(160, 45, None).await;
    let ci = chapter("scan");
    app.act(Action::Tutorial(TutorialCmd::Chapter(ci)));
    // Only the engine's answers (the opened request) and the frames they
    // draw: no tick, no extra settle.
    // Bounded by wall time, not rounds: the opened request is read off
    // the UI thread and comes late under a loaded run.
    let deadline = std::time::Instant::now() + super::headless_tests::LOADED_WAIT;
    while app.state.insertion.is_none() && std::time::Instant::now() < deadline {
        app.pump(&mut rig, Duration::from_millis(50)).await;
    }
    assert!(app.state.insertion.is_some(), "{}", app.screen());
    assert!(!app.state.dirty, "the change waits for the next wake");
    assert!(
        app.screen().contains("param.value"),
        "the points are not drawn:\n{}",
        app.screen()
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-2305: an action a step names is spelled as the palette shows it:
/// every name after "choose" (or in quotes) is a `{title:…}` placeholder
/// that resolves to a live title, never typed out by hand.
#[test]
fn every_action_a_step_names_is_its_live_title() {
    let data = model::builtin().unwrap_or_else(|| panic!("data"));
    let titles: Vec<&str> = Action::all().iter().map(|a| a.title()).collect();
    let mut bad = Vec::new();
    for (ci, ch) in data.chapters.iter().enumerate() {
        for (si, s) in ch.steps.iter().enumerate() {
            let at = format!("chapter {} step {}", ci + 1, si + 1);
            let texts = [&s.words, &s.plain, &s.nudge, &s.show_me_says]
                .into_iter()
                .chain(&s.nudge_lost)
                .chain(s.short.iter());
            for t in texts {
                for id in words::placeholders(t) {
                    if let Some(name) = id.strip_prefix(words::TITLE) {
                        if Action::from_id(name).is_none() {
                            bad.push(format!("{at}: no action `{name}`"));
                        }
                    }
                }
                // A name written out: after `choose`, or quoted.
                for cue in ["choose ", "\""] {
                    for (i, _) in t.match_indices(cue) {
                        let rest = t.get(i + cue.len()..).unwrap_or_default();
                        if rest.starts_with('{') {
                            continue;
                        }
                        let name: String = rest
                            .chars()
                            .take_while(|c| !matches!(c, '.' | ',' | '"' | ':'))
                            .collect();
                        let name = name.trim();
                        if cue == "\"" && name.is_empty() {
                            continue;
                        }
                        if !titles.contains(&name) && cue == "choose " {
                            bad.push(format!("{at}: `choose {name}` is not a live title"));
                        }
                        if cue == "\"" && titles.contains(&name) {
                            bad.push(format!("{at}: `{name}` written out: use {{title:…}}"));
                        }
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// QA-2305: the last card lists keys a chapter taught, each once (it had
/// `F8 modes`, never taught, and `v peek` twice).
#[test]
fn the_last_card_lists_only_taught_keys_each_once() {
    use crate::keymap::label::{KeyLabels, Labeler};
    use crate::keymap::{Context, Keymap};
    let data = model::builtin().unwrap_or_else(|| panic!("data"));
    let taught: Vec<String> = data
        .chapters
        .iter()
        .flat_map(|c| {
            c.steps
                .iter()
                .flat_map(|s| [&s.words, &s.plain])
                .chain(std::iter::once(&c.learned))
                .flat_map(|t| words::placeholders(t))
                .map(|p| p.split('@').next().unwrap_or_default().to_owned())
                .collect::<Vec<_>>()
        })
        // QA-2646 (coordinator decision, SC5): an action with no chapter
        // step may be taught by a first-visit tour or a live tip instead
        // (`scanner.evidence_diff`: the pair tip; its chapter step is `none`
        // because both param checks are intrusive and hidden by default).
        .chain(
            model::tours()
                .iter()
                .flat_map(|t| t.steps.iter().map(|s| &s.words))
                .chain(model::tips().iter().flat_map(|t| [&t.text, &t.short]))
                .flat_map(|t| words::placeholders(t))
                .map(|p| p.split('@').next().unwrap_or_default().to_owned()),
        )
        .collect();
    let keymap = Keymap::defaults().unwrap_or_else(|e| panic!("{e}"));
    let labels = Labeler::new(&keymap, true, KeyLabels::default());
    let mut keys = Vec::new();
    for (id, _) in &data.last_keys {
        assert!(
            taught.contains(id),
            "the last card's `{id}` is never taught (by a chapter, tour or tip)"
        );
        let action = Action::from_id(id).unwrap_or_else(|| panic!("{id}"));
        let key = labels
            .compact_preferring(&action, &[Context::List, Context::History], None)
            .or_else(|| {
                Context::ALL
                    .iter()
                    .find_map(|c| labels.compact_preferring(&action, &[*c], None))
            })
            .unwrap_or_default();
        // SC5: an action with no default chord (`scanner.evidence_diff`,
        // palette only until the user's keymap pass) is drawn `palette`;
        // several of those are not a repeated key.
        if key.is_empty() {
            continue;
        }
        assert!(
            !keys.contains(&key),
            "`{key}` twice on the last card ({id})"
        );
        keys.push(key);
    }
}

/// QA-2305: "Step back to the first one to compare" holds on attempt 1 and
/// a Look follows there (it went on at once and the next step went back
/// to the edited attempt).
#[test]
fn the_step_back_is_a_do_with_a_look_after_it() {
    use crate::tutorial::model::{Completes, Kind};
    let data = model::builtin().unwrap_or_else(|| panic!("data"));
    let ch = data
        .chapters
        .iter()
        .find(|c| c.id == "recast")
        .unwrap_or_else(|| panic!("recast"));
    let i = ch
        .steps
        .iter()
        .position(|s| s.words.contains("Step back"))
        .unwrap_or_else(|| panic!("no step back"));
    let back = &ch.steps[i];
    assert_eq!(back.kind, Kind::Do);
    assert!(matches!(back.completes, Completes::Check(_)));
    assert_eq!(ch.steps.get(i + 1).map(|s| s.kind), Some(Kind::Look));
    assert!(
        ch.steps[i + 1].setup.is_empty(),
        "the look stays on attempt 1"
    );
}

/// QA-2304: after the Full tutorial no tour shows for a lens a finished
/// chapter taught, none in the quiet minutes after the last card, each is
/// one card, and a key carries on past it (seen; never modal).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_the_tutorial_tours_are_few_quiet_and_one_card_each() {
    let tours = model::tours();
    assert!(tours.iter().all(|t| t.steps.len() == 1), "one card each");
    let data = model::builtin().unwrap_or_else(|| panic!("data"));
    for t in tours {
        if let Some(c) = &t.covered_by {
            assert!(
                data.chapters.iter().any(|ch| &ch.id == c),
                "tour {} names no chapter `{c}`",
                t.id
            );
        }
    }
    let (mut app, mut rig) = fixture_with(160, 45, None).await;
    // Every chapter done, the last card just shown.
    app.state.tutorial.progress.chapters_done =
        data.chapters.iter().map(|c| c.id.clone()).collect();
    let left: Vec<&str> = tours
        .iter()
        .filter(|t| !app.state.tour_covered(t))
        .map(|t| t.id.as_str())
        .collect();
    assert_eq!(
        left,
        [
            "held",
            "signals",
            // SC3: chapter 6 has no out-of-band card yet (`scanner-oast.md`
            // tutorial checklist: "none for now"), so this card stays.
            "scan-oast",
            "ritual",
            "transmuter",
            "transmuter-recipe",
            "apprentice",
            "recast-withheld",
            // TV4: no chapter loads a plugin, so its tab's card stays.
            "plugin-tab",
            // SC5: no chapter teaches scan params (both param checks are
            // intrusive and hidden by default), so this card stays.
            "params-check-row",
            // SC7: the tutorial's request has no encoded value, so no
            // chapter shows the Inside strip and its card stays.
            "insertion-inside",
            // G2: the example project runs no external tool, so no
            // chapter opens the Edit command and its card stays.
            "edit-command",
            // PT-E9.1: no chapter teaches the filter language (chapter 2
            // only clicks the 5xx chip), so the filter field's card stays.
            "traffic-filter",
            // MR: no chapter teaches match and replace, so its card stays.
            "match-replace",
        ],
        "the tours a post-tutorial user can still meet"
    );
    app.state.tutorial.quiet_until = Some(app.now() + crate::app::live_app::TOUR_QUIET);
    app.act(Action::GoLens(crate::shell::lens::Lens::Map));
    settle(&mut app, &mut rig).await;
    assert_eq!(
        app.state.tutorial.tour, None,
        "Map is taught by its chapter"
    );
    app.act(Action::GoLens(crate::shell::lens::Lens::Signals));
    settle(&mut app, &mut rig).await;
    assert_eq!(app.state.tutorial.tour, None, "quiet after the tutorial");
    // After the quiet minutes: Signals' one card, which a key carries on.
    app.state.tutorial.quiet_until = None;
    app.act(Action::GoLens(crate::shell::lens::Lens::Traffic));
    app.act(Action::GoLens(crate::shell::lens::Lens::Signals));
    settle(&mut app, &mut rig).await;
    assert!(app.state.tutorial.tour.is_some(), "{}", app.screen());
    assert!(app.screen().contains("[ OK ]"), "{}", app.screen());
    assert!(!app
        .state
        .chain()
        .contains(&crate::keymap::Context::Tutorial));
    app.keys("down");
    settle(&mut app, &mut rig).await;
    assert_eq!(app.state.tutorial.tour, None, "a key carries on");
    assert!(app.state.tutorial.progress.toured("signals"));
    // Once a session, once ever: back on Signals, nothing.
    app.act(Action::GoLens(crate::shell::lens::Lens::Traffic));
    app.act(Action::GoLens(crate::shell::lens::Lens::Signals));
    settle(&mut app, &mut rig).await;
    assert_eq!(app.state.tutorial.tour, None);
    rig.shutdown(Duration::from_secs(3)).await;
}
