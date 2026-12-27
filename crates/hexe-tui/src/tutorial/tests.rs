//! The runner as a pure state machine (Q6).

use std::time::{Duration, Instant};

use super::check::Probe;
use super::model::{parse_tutorial, Tutorial};
use super::*;

fn data() -> &'static Tutorial {
    let t = parse_tutorial(
        r#"label = "test"
mission = "m"
left_for_you = "l"
[[chapter]]
id = "a"
title = "A"
minutes = 1
summary = "s"
learned = "Learned"
[[chapter.step]]
kind = "look"
anchors = ["region:list"]
words = "w"
plain = "p"
nudge = "n"
show_me_says = "s"
lead = 1
[[chapter.step]]
kind = "press"
anchors = ["hint:app.help"]
words = "w"
plain = "p"
nudge = "n"
action = "app.help"
show_me = ["act app.help"]
show_me_says = "s"
[[chapter.step]]
kind = "do"
anchors = ["region:list"]
words = "w"
plain = "p"
nudge = "n"
check = "view is help"
allowed = ["nav.search"]
show_me_says = "s"
[[chapter]]
id = "b"
title = "B"
minutes = 1
summary = "s"
learned = "Learned"
[[chapter.step]]
kind = "press"
anchors = ["region:list"]
words = "w"
plain = "p"
nudge = "n"
action = "nav.confirm"
then = "view is no overlay"
show_me_says = "s"
"#,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    Box::leak(Box::new(t))
}

#[test]
fn steps_advance_through_the_closing_line_to_the_end() {
    let mut r = Runner::new(data());
    let now = Instant::now();
    let p = Probe::default();
    r.start(0, now, &p);
    assert!(r.on_look());
    assert_eq!(r.count(), Some((1, 3)));
    assert_eq!(r.advance(now, &p), Moved::Step);
    assert_eq!(r.leads.iter().copied().collect::<Vec<_>>(), vec![1]);
    // A Press completes on its action.
    assert!(!r.on_action(&Action::Search));
    assert!(r.on_action(&Action::Help));
    r.advance(now, &p);
    // A Do completes on its check.
    let help = Probe {
        overlay: Some("help"),
        ..Probe::default()
    };
    assert!(!r.satisfied(&p));
    assert!(r.satisfied(&help));
    r.advance(now, &p);
    assert!(r.closing() && r.on_look() && r.count().is_none());
    // The closing line ends the chapter.
    assert_eq!(r.advance(now, &p), Moved::Step);
    assert!(r.done.contains(&0));
    // `A then C`: the action arms, the check completes.
    assert!(!r.on_action(&Action::Confirm));
    assert!(!r.satisfied(&help));
    assert!(r.satisfied(&p));
    r.advance(now, &p);
    assert_eq!(r.advance(now, &p), Moved::Finished);
    assert!(!r.running());
}

#[test]
fn the_gate_allows_the_steps_own_actions_and_the_always_ones() {
    let mut r = Runner::new(data());
    let now = Instant::now();
    let p = Probe::default();
    r.start(0, now, &p);
    r.advance(now, &p);
    r.advance(now, &p);
    // The Do step: its own `nav.search`, moving, help, Esc, quit.
    for ok in [
        Action::Search,
        Action::ScrollDown,
        Action::PageUp,
        Action::Help,
        Action::Cancel,
        Action::Quit,
        Action::Tutorial(TutorialCmd::Skip),
    ] {
        assert!(r.allows(&ok), "{ok:?}");
    }
    for no in [
        Action::CastRequest,
        Action::SendToRecast,
        Action::Key(crate::keymap::KeyChord::new(
            crate::keymap::Mods::NONE,
            crate::keymap::chord::Key::Char('x'),
        )),
        Action::Confirm,
    ] {
        assert!(!r.allows(&no), "{no:?}");
    }
}

#[test]
fn findings_written_during_a_step_are_counted_and_an_unknown_count_is_none() {
    let mut r = Runner::new(data());
    let now = Instant::now();
    let with = |n: Option<usize>| Probe {
        tool: check::ToolFacts {
            findings: n,
            ..check::ToolFacts::default()
        },
        ..Probe::default()
    };
    // The count is not known at the start: nothing is claimed.
    r.start(0, now, &with(None));
    r.advance(now, &with(Some(4)));
    assert_eq!(r.findings_made, 0);
    // Known at the start: two more at the end are two written down.
    r.advance(now, &with(Some(4)));
    assert_eq!(r.findings_made, 0, "a step that wrote none");
    r.advance(now, &with(Some(6)));
    assert_eq!(r.findings_made, 2);
    // A finding deleted meanwhile never counts below zero.
    r.advance(now, &with(Some(1)));
    assert_eq!(r.findings_made, 2);
    r.start_over(now, &with(Some(1)));
    assert_eq!(r.findings_made, 0);
}

#[test]
fn the_stuck_ladder_runs_on_the_given_clock() {
    let mut r = Runner::new(data());
    let t0 = Instant::now();
    r.start(0, t0, &Probe::default());
    assert_eq!(r.deadline(), Some(t0 + STUCK_AFTER));
    assert!(!r.tick(t0 + Duration::from_secs(9)));
    assert!(r.tick(t0 + STUCK_AFTER));
    assert!(r.step.as_ref().is_some_and(|s| s.stuck));
    assert_eq!(r.deadline(), None, "once is enough");
}

#[test]
fn back_skip_leave_and_resume() {
    let mut r = Runner::new(data());
    let now = Instant::now();
    let p = Probe::default();
    r.start(0, now, &p);
    assert_eq!(r.back(now, &p), Moved::Stay);
    r.advance(now, &p);
    assert_eq!(r.back(now, &p), Moved::Step);
    assert_eq!(r.at.map(|a| a.step), Some(0));
    r.advance(now, &p);
    r.leave();
    assert!(!r.running());
    r.resume(now, &p);
    assert_eq!(
        r.at,
        Some(Position {
            chapter: 0,
            step: 1
        })
    );
    assert_eq!(r.skip(now, &p), Moved::Step);
    assert_eq!(
        r.at,
        Some(Position {
            chapter: 1,
            step: 0
        })
    );
    assert_eq!(r.skip(now, &p), Moved::Finished);
}

/// QA-TUT-1: the next cards go on about something that is not on the screen
/// when `[ Show me ]` could not do a step. The chapter's lead is not counted
/// then; started again and done, it is.
#[test]
fn a_chapter_with_a_step_that_could_not_be_shown_finds_no_lead() {
    let mut r = Runner::new(data());
    let now = Instant::now();
    let p = Probe::default();
    r.start(0, now, &p);
    r.forced.push((0, 0));
    r.advance(now, &p);
    assert!(r.leads.is_empty(), "{:?}", r.leads);
    r.start(0, now, &p);
    r.advance(now, &p);
    assert!(r.leads.contains(&1), "{:?}", r.leads);
}

/// QA-2907: a Do step's parts are done in order. A later part whose check
/// already holds as the step comes on (`back to brief` while the view is
/// brief) is not ticked before the earlier one, so the step waits for
/// both: `raw` alone does not complete it.
#[test]
fn parts_are_ticked_in_order_and_a_later_one_waits_its_turn() {
    let t = parse_tutorial(
        r#"label = "test"
mission = "m"
left_for_you = "l"
[[chapter]]
id = "a"
title = "A"
minutes = 1
summary = "s"
learned = "Learned"
[[chapter.step]]
kind = "do"
anchors = ["region:list"]
words = "w"
plain = "p"
nudge = "n"
show_me_says = "s"
[[chapter.step.parts]]
label = "open help"
check = "view is help"
[[chapter.step.parts]]
label = "close it"
check = "view is no overlay"
"#,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let mut r = Runner::new(Box::leak(Box::new(t)));
    let now = Instant::now();
    let closed = Probe::default();
    let help = Probe {
        overlay: Some("help"),
        ..Probe::default()
    };
    r.start(0, now, &closed);
    let done = |r: &Runner| r.step.as_ref().map(|s| s.parts_done.clone());
    // The second part holds already; it is not ticked, nothing completes.
    assert!(!r.satisfied(&closed));
    assert_eq!(done(&r), Some(vec![false, false]));
    // The first part alone does not complete the step.
    assert!(!r.satisfied(&help));
    assert_eq!(done(&r), Some(vec![true, false]));
    // Then the second, and a done part stays done.
    assert!(r.satisfied(&closed));
    assert_eq!(done(&r), Some(vec![true, true]));
    assert!(r.satisfied(&help));
}
