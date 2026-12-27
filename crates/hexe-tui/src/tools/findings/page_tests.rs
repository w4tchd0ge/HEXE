//! The finding as a page (`docs/ux/findings.md` §5–§6): what stands on it,
//! the places and their verbs, the note's autosave and its two ways to
//! fail, `Copy as Markdown`, and the list on the left bar.

use std::time::Duration;

use hexe_core::findings::{CutSide, SideCut};

use super::super::note::{Trouble, SAVE_AFTER};
use super::*;
use crate::hit::HitTarget;
use crate::tree::{snapshot, TreeBuilder};

fn cut(bytes: &'static [u8], mark: std::ops::Range<usize>) -> CutSide {
    CutSide::Cut(SideCut {
        bytes: bytes::Bytes::from_static(bytes),
        offset: 0,
        first_line: 1,
        marks: vec![mark],
        total: bytes.len(),
    })
}

/// A place whose proof is in its response, or in its request when no
/// response was recorded.
fn place(n: u32, path: &str, response: CutSide) -> PlaceCut {
    let mut request = cut(b"POST /login HTTP/1.1\r\n\r\nuser=admin'--", 29..37);
    if let (CutSide::Cut(c), true) = (&mut request, response != CutSide::NotRecorded) {
        c.marks.clear();
    }
    PlaceCut {
        evidence: eid(n),
        target: Target::new(Scheme::Https, "api.shop.test", 443),
        method: "POST".into(),
        path: path.into(),
        status: (response != CutSide::NotRecorded).then_some(500),
        request,
        response,
    }
}

/// The sample grouped by severity, F-3 with two places.
fn world() -> World {
    let mut w = World::sample();
    w.grouped = true;
    let Some(first) = w.evidence.get(&id(3)).and_then(|e| e.first()).cloned() else {
        panic!("no evidence")
    };
    let second = Evidence {
        id: eid(2),
        ..first.clone()
    };
    w.evidence.insert(id(3), vec![first, second]);
    w.places.insert(
        id(3),
        vec![
            place(1, "/login", cut(b"SQLSTATE[42000]: syntax error\n", 0..15)),
            place(2, "/reset?u=1", CutSide::NotRecorded),
        ],
    );
    w
}

/// F-3's page, as opened from the list.
fn page(w: &mut World, fake: &Fake) -> Findings {
    let mut f = Findings::default();
    f.refresh(Some(fake));
    serve(&mut f, fake, w);
    open_seq(&mut f, fake, w, 3);
    act(&mut f, fake, Action::Confirm);
    serve(&mut f, fake, w);
    assert_eq!(f.panes.focus(), PAGE);
    f
}

/// Lets `after` pass for the tool's timers.
fn tick(f: &mut Findings, fake: &Fake, after: Duration) {
    f.tick_with(std::time::Instant::now() + after, Some(fake));
}

fn write(f: &mut Findings, fake: &Fake, text: &str) {
    act(f, fake, Action::Findings(FindingsCmd::Note));
    assert!(f.page.note_keys);
    for c in text.chars() {
        act(f, fake, key(Key::Char(c)));
    }
}

fn trouble(f: &Findings) -> Option<&Trouble> {
    f.page.note.as_ref()?.trouble.as_ref()
}

fn note_text(f: &Findings) -> String {
    f.page.note.as_ref().map(|n| n.text()).unwrap_or_default()
}

#[test]
fn the_list_is_by_severity_and_leaves_out_what_is_not_real() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = Findings::default();
    f.refresh(Some(&fake));
    serve(&mut f, &fake, &mut w);
    let seqs = |f: &Findings| f.rows.iter().map(|r| r.seq).collect::<Vec<_>>();
    assert!(!seqs(&f).contains(&5), "{:?}", seqs(&f));
    assert_eq!((f.total, f.rejected()), (Some(4), 1));
    let ranks: Vec<_> = f.rows.iter().map(|r| r.severity.rank()).collect();
    assert!(ranks.windows(2).all(|w| w[0] >= w[1]), "{ranks:?}");
    act(&mut f, &fake, Action::Findings(FindingsCmd::ShowRejected));
    serve(&mut f, &fake, &mut w);
    assert_eq!(f.total, Some(5));
    assert!(seqs(&f).contains(&5));
}

#[test]
fn page_snapshots_at_four_sizes() {
    for (w_, h_) in [(80, 24), (100, 30), (120, 40), (200, 60)] {
        let mut w = world();
        let fake = Fake::default();
        let f = page(&mut w, &fake);
        let mut app = App::with_state(state_with(f), w_, h_);
        app.settle();
        let screen = app.screen();
        for want in [
            "SQL injection in login",
            "Copy as Markdown",
            "Places · 2",
            "SQLSTATE",
        ] {
            assert!(screen.contains(want), "{want} at {w_}x{h_}:\n{screen}");
        }
        assert_eq!(screen.contains("← Places"), w_ >= 100, "{screen}");
        insta::assert_snapshot!(format!("findings_page_{w_}x{h_}"), screen);
        for want in [
            FindingsCmd::CopyMarkdown,
            FindingsCmd::Details,
            FindingsCmd::SetStatus(Status::Confirmed),
            FindingsCmd::Place {
                at: 0,
                verb: actions::PlaceVerb::Recast,
            },
        ] {
            let want = HitTarget::Button(Box::new(Action::Findings(want)));
            app.find(|t| *t == want);
        }
    }
}

#[test]
fn the_page_as_a_tree_keeps_the_note_private() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    write(&mut f, &fake, "private words");
    let t = TreeBuilder::new().build(super::super::tree::build(&f, true).spec);
    let text = snapshot(&t);
    assert_eq!(t.problems(), []);
    assert!(!text.contains("private words"), "{text}");
    insta::assert_snapshot!("tree__findings__page", text);
}

#[test]
fn a_decided_status_opens_its_menu_instead_of_being_undone() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    act(
        &mut f,
        &fake,
        Action::Findings(FindingsCmd::SetStatus(Status::Confirmed)),
    );
    serve(&mut f, &fake, &mut w);
    assert_eq!(w.findings[2].draft.status, Status::Confirmed);
    let b = super::super::tree::build(&f, true);
    let id = super::super::tree::Ids::page()
        .child(&hexe_core::tree::NodeKey::slot("decision"))
        .child(&hexe_core::tree::NodeKey::slot("confirmed"));
    assert!(b
        .resolve
        .iter()
        .any(|(n, _, a)| *n == id && *a == Action::Findings(FindingsCmd::SetStatusMenu)));
}

#[test]
fn keys_walk_the_places_and_a_verb_goes_to_its_place() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    assert_eq!(f.place_evidence(), Some(0));
    act(&mut f, &fake, Action::ScrollDown);
    assert_eq!(f.place_evidence(), Some(1));
    act(&mut f, &fake, Action::ScrollDown);
    assert_eq!(f.page.place, 1, "stops at the last");
    let reqs = act(
        &mut f,
        &fake,
        Action::Findings(FindingsCmd::Place {
            at: 0,
            verb: actions::PlaceVerb::Map,
        }),
    );
    assert_eq!(f.page.place, 0);
    assert!(
        reqs.iter()
            .any(|r| matches!(r, AppRequest::MapHost(h) if h == "api.shop.test")),
        "{reqs:?}"
    );
    // A stale press names a place that is gone.
    act(
        &mut f,
        &fake,
        Action::Findings(FindingsCmd::Place {
            at: 900,
            verb: actions::PlaceVerb::Whole,
        }),
    );
    assert_eq!((f.page.place, f.content), (0, Content::Page));
    // Enter: the whole message on the side with the proof; Esc: back.
    act(&mut f, &fake, Action::Confirm);
    serve(&mut f, &fake, &mut w);
    assert_eq!(f.content, Content::Whole);
    assert_eq!(f.viewer.shown, Some(Shown::Evidence(0, Side::Response)));
    act(&mut f, &fake, Action::Cancel);
    assert_eq!((f.panes.focus(), f.content), (PAGE, Content::Page));
    act(&mut f, &fake, Action::Cancel);
    assert_eq!(f.panes.focus(), LIST);
}

#[test]
fn details_and_back() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    act(&mut f, &fake, Action::Findings(FindingsCmd::Details));
    assert_eq!((f.panes.focus(), f.content), (DETAIL, Content::Details));
    act(&mut f, &fake, Action::Cancel);
    assert_eq!((f.panes.focus(), f.content), (PAGE, Content::Page));
}

#[test]
fn tab_goes_through_the_page() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    let mut seen = Vec::new();
    for _ in 0..3 {
        act(&mut f, &fake, Action::FocusNext);
        seen.push((f.panes.focus(), f.page.note_keys));
    }
    assert_eq!(seen, [(PAGE, true), (LIST, false), (PAGE, false)]);
}

#[test]
fn a_note_is_saved_after_a_pause() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    write(&mut f, &fake, "no quotes needed");
    assert!(updates(&fake.take()).is_empty(), "not on every key");
    tick(&mut f, &fake, SAVE_AFTER * 2);
    serve(&mut f, &fake, &mut w);
    assert_eq!(w.findings[2].draft.note, "no quotes needed");
    assert_eq!(trouble(&f), None);
    assert!(f.page.note_keys, "the keys stay in the note");
}

#[test]
fn leaving_the_note_or_the_finding_saves_it() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    write(&mut f, &fake, "one");
    act(&mut f, &fake, Action::Cancel);
    serve(&mut f, &fake, &mut w);
    assert_eq!(w.findings[2].draft.note, "one");
    write(&mut f, &fake, "two ");
    open_seq(&mut f, &fake, &mut w, 2);
    assert!(w.findings[2].draft.note.contains("two"));
    assert_eq!(note_text(&f), "", "F-2 has its own");
}

#[test]
fn a_failed_save_is_shown_and_can_be_repeated() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    write(&mut f, &fake, "keep me");
    tick(&mut f, &fake, SAVE_AFTER * 2);
    let Some((req, ..)) = updates(&fake.take()).first().cloned() else {
        panic!("no update")
    };
    reply(&mut f, &fake, req, Err("disk full".into()));
    assert!(matches!(trouble(&f), Some(Trouble::Failed(why)) if why.contains("disk full")));
    assert_eq!(note_text(&f), "keep me");
    // A copy without the note would lie about what is in it.
    let reqs = act(&mut f, &fake, Action::Findings(FindingsCmd::NoteKeep));
    assert!(toasts(&reqs).is_empty());
    serve(&mut f, &fake, &mut w);
    assert_eq!(w.findings[2].draft.note, "keep me");
    assert_eq!(trouble(&f), None);
}

#[test]
fn a_note_that_failed_after_leaving_comes_back() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    write(&mut f, &fake, "keep me");
    act(&mut f, &fake, Action::Cancel);
    let Some((req, ..)) = updates(&fake.take()).first().cloned() else {
        panic!("no update")
    };
    open_seq(&mut f, &fake, &mut w, 2);
    let reqs = reply(&mut f, &fake, req, Err("disk full".into()));
    assert!(
        toasts(&reqs).iter().any(|t| t.contains("note not saved")),
        "{reqs:?}"
    );
    open_seq(&mut f, &fake, &mut w, 3);
    assert_eq!(note_text(&f), "keep me");
    tick(&mut f, &fake, SAVE_AFTER * 2);
    serve(&mut f, &fake, &mut w);
    assert_eq!(w.findings[2].draft.note, "keep me");
}

#[test]
fn two_different_notes_wait_for_a_choice() {
    for keep in [true, false] {
        let mut w = world();
        let fake = Fake::default();
        let mut f = page(&mut w, &fake);
        write(&mut f, &fake, "mine");
        w.findings[2].draft.note = "theirs".into();
        w.findings[2].version += 1;
        tick(&mut f, &fake, SAVE_AFTER * 2);
        serve(&mut f, &fake, &mut w);
        assert_eq!(trouble(&f), Some(&Trouble::Changed("theirs".into())));
        assert_eq!(w.findings[2].draft.note, "theirs", "not overwritten");
        assert_eq!(note_text(&f), "mine", "not lost");
        let cmd = if keep {
            FindingsCmd::NoteKeep
        } else {
            FindingsCmd::NoteTake
        };
        act(&mut f, &fake, Action::Findings(cmd));
        serve(&mut f, &fake, &mut w);
        let want = if keep { "mine" } else { "theirs" };
        assert_eq!(w.findings[2].draft.note, want);
        assert_eq!(note_text(&f), want);
        assert_eq!(trouble(&f), None);
    }
}

#[test]
fn a_change_of_another_field_elsewhere_does_not_stop_the_note() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    write(&mut f, &fake, "mine");
    w.findings[2].draft.risk = "written elsewhere".into();
    w.findings[2].version += 1;
    for _ in 0..2 {
        tick(&mut f, &fake, SAVE_AFTER * 2);
        serve(&mut f, &fake, &mut w);
    }
    assert_eq!(w.findings[2].draft.note, "mine");
    assert_eq!(w.findings[2].draft.risk, "written elsewhere");
}

#[test]
fn copy_waits_for_the_note() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    write(&mut f, &fake, "in the copy");
    act(&mut f, &fake, Action::Findings(FindingsCmd::CopyMarkdown));
    let calls = fake.take();
    assert!(
        !calls.iter().any(|(_, c)| matches!(c, Call::Markdown(_))),
        "the note is stored first: {calls:?}"
    );
    let mut reqs = Vec::new();
    for (req, call) in calls {
        let r = w.answer(&call);
        reqs.extend(reply(&mut f, &fake, req, r));
    }
    reqs.extend(serve(&mut f, &fake, &mut w));
    assert!(
        reqs.iter()
            .any(|r| matches!(r, AppRequest::Copy { text, .. } if text.contains("in the copy"))),
        "{reqs:?}"
    );
}

#[test]
fn hostile_places_are_drawn_as_text() {
    let mut w = world();
    let bad: &'static [u8] = b"\x1b[2J\x07\xff\xfe | `x` <b>\r\n\r\n";
    let mut p = place(1, "/\x1b]0;x\x07\u{202e}", cut(bad, 0..9999));
    p.method = "GET\x1b[31m".into();
    p.target = Target::new(Scheme::Http, format!("{}.test", "a".repeat(300)), 1);
    w.places.insert(id(3), vec![p]);
    let fake = Fake::default();
    for (w_, h_) in [(1, 1), (20, 5), (80, 24), (200, 60)] {
        let f = page(&mut w, &fake);
        let mut app = App::with_state(state_with(f), w_, h_);
        app.settle();
        let screen = app.screen();
        assert!(
            !screen.contains(['\x1b', '\x07', '\u{202e}']),
            "{w_}x{h_}: {screen:?}"
        );
    }
}

// ---- a note is never lost (review 2026-12-23) -----------------------------------

/// Another HEXE writes `note` on F-3.
fn elsewhere(w: &mut World, note: &str) {
    w.findings[2].draft.note = note.into();
    w.findings[2].version += 1;
}

/// HEXE closes: what the tool hands over, put into the store.
fn quit(f: &mut Findings, w: &mut World) {
    let call = Call::Keep(f.left_edits());
    if let Err(e) = w.answer(&call) {
        panic!("{e}");
    }
}

#[test]
fn quitting_keeps_a_conflicting_note_of_a_finding_that_was_left() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    write(&mut f, &fake, "mine");
    elsewhere(&mut w, "theirs");
    tick(&mut f, &fake, SAVE_AFTER * 2);
    serve(&mut f, &fake, &mut w);
    assert_eq!(trouble(&f), Some(&Trouble::Changed("theirs".into())));
    // Left without a choice: it is said, and both texts come back.
    let mut cx = ToolCx::default();
    let at = f.rows.iter().position(|r| r.seq == 2).unwrap_or(0);
    f.select(at, Some(&fake), &mut cx);
    let mut reqs = cx.take_requests();
    reqs.extend(serve(&mut f, &fake, &mut w));
    assert!(
        toasts(&reqs).iter().any(|t| t.contains("note not saved")),
        "{reqs:?}"
    );
    open_seq(&mut f, &fake, &mut w, 3);
    assert_eq!(note_text(&f), "mine");
    assert_eq!(trouble(&f), Some(&Trouble::Changed("theirs".into())));
    open_seq(&mut f, &fake, &mut w, 2);
    quit(&mut f, &mut w);
    assert_eq!(w.findings[2].draft.note, "theirs\n\nmine");
    assert_eq!(w.findings[2].draft.title, "SQL injection in login");
}

#[test]
fn quitting_keeps_both_notes_of_the_open_finding() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    write(&mut f, &fake, "mine");
    elsewhere(&mut w, "theirs");
    tick(&mut f, &fake, SAVE_AFTER * 2);
    serve(&mut f, &fake, &mut w);
    quit(&mut f, &mut w);
    assert_eq!(w.findings[2].draft.note, "theirs\n\nmine");
}

#[test]
fn quitting_keeps_what_was_typed_behind_an_unanswered_save() {
    // The save in flight reached the store, or it did not; the finding is
    // still open, or it was left.
    for (stored, leave) in [(true, false), (false, false), (true, true), (false, true)] {
        let mut w = world();
        let fake = Fake::default();
        let mut f = page(&mut w, &fake);
        write(&mut f, &fake, "one");
        tick(&mut f, &fake, SAVE_AFTER * 2);
        let sent = fake.take();
        for c in " two".chars() {
            act(&mut f, &fake, key(Key::Char(c)));
        }
        if leave {
            open_seq(&mut f, &fake, &mut w, 2);
            assert_eq!(f.parked.len(), 1);
        }
        if stored {
            for (_, call) in &sent {
                let _ = w.answer(call);
            }
            assert_eq!(w.findings[2].draft.note, "one");
        }
        quit(&mut f, &mut w);
        assert_eq!(
            w.findings[2].draft.note, "one two",
            "stored {stored}, left {leave}"
        );
    }
}

#[test]
fn quitting_with_everything_saved_hands_nothing_over() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    write(&mut f, &fake, "saved");
    tick(&mut f, &fake, SAVE_AFTER * 2);
    serve(&mut f, &fake, &mut w);
    assert!(f.left_edits().is_empty());
}

#[test]
fn coming_back_during_a_save_that_then_conflicts_keeps_the_note() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    write(&mut f, &fake, "new");
    act(&mut f, &fake, Action::Cancel);
    let Some((req, ..)) = updates(&fake.take()).first().cloned() else {
        panic!("no update")
    };
    open_seq(&mut f, &fake, &mut w, 2);
    open_seq(&mut f, &fake, &mut w, 3);
    assert_eq!(note_text(&f), "new");
    w.findings[2].draft.risk = "written elsewhere".into();
    w.findings[2].version += 1;
    let conflict = "finding changed meanwhile (now version 2, edit based on 1)";
    reply(&mut f, &fake, req, Err(conflict.into()));
    serve(&mut f, &fake, &mut w);
    assert_eq!(note_text(&f), "new");
    tick(&mut f, &fake, SAVE_AFTER * 2);
    serve(&mut f, &fake, &mut w);
    assert_eq!(w.findings[2].draft.note, "new");
    assert_eq!(w.findings[2].draft.risk, "written elsewhere");
}

/// Deleted elsewhere: the typed note waits for the file quitting writes.
/// Deleted by an answer given here: it goes with its finding.
#[test]
fn a_note_outlives_a_finding_deleted_elsewhere() {
    for here in [false, true] {
        let mut w = world();
        let fake = Fake::default();
        let mut f = page(&mut w, &fake);
        write(&mut f, &fake, "keep me");
        if here {
            f.deleted_here.push(id(3));
        }
        w.findings.remove(2);
        let mut cx = ToolCx::default();
        f.on_notice(
            &EngineNotice::FindingsChanged(FindingsEvent::Deleted(id(3))),
            Some(&fake),
            &mut cx,
        );
        serve(&mut f, &fake, &mut w);
        assert_ne!(f.open.as_ref().map(|o| o.finding.seq), Some(3));
        let left: Vec<_> = f.left_edits().into_iter().map(|e| e.mine.note).collect();
        assert_eq!(left.is_empty(), here, "{left:?}");
        assert_eq!(toasts(&cx.take_requests()).is_empty(), here);
        if !here {
            assert_eq!(left, ["keep me"]);
        }
    }
}

#[test]
fn take_theirs_after_a_failed_save_leaves_the_note() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    write(&mut f, &fake, "keep me");
    tick(&mut f, &fake, SAVE_AFTER * 2);
    let Some((req, ..)) = updates(&fake.take()).first().cloned() else {
        panic!("no update")
    };
    reply(&mut f, &fake, req, Err("disk full".into()));
    act(&mut f, &fake, Action::Findings(FindingsCmd::NoteTake));
    assert_eq!(note_text(&f), "keep me");
    assert!(matches!(trouble(&f), Some(Trouble::Failed(_))));
}

// ---- the page stays (review 2026-12-23) -------------------------------------------

fn open_now(f: &Findings) -> Option<u32> {
    f.open.as_ref().map(|o| o.finding.seq)
}

#[test]
fn a_finding_that_leaves_the_list_stays_open() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    let was = f.selected;
    let reject = Action::Findings(FindingsCmd::SetStatus(Status::FalsePositive));
    act(&mut f, &fake, reject.clone());
    serve(&mut f, &fake, &mut w);
    f.refresh(Some(&fake));
    serve(&mut f, &fake, &mut w);
    assert!(!f.rows.iter().any(|r| r.seq == 3), "not listed any more");
    assert_eq!((open_now(&f), f.selected), (Some(3), None));
    // The second press of a double click lands on the same finding.
    act(&mut f, &fake, reject);
    serve(&mut f, &fake, &mut w);
    let rejected = |w: &World| {
        w.findings
            .iter()
            .filter(|f| f.draft.status == Status::FalsePositive)
            .map(|f| f.seq)
            .collect::<Vec<_>>()
    };
    assert_eq!(rejected(&w), [3, 5]);
    // The reason goes where it belongs.
    write(&mut f, &fake, "a test page");
    act(&mut f, &fake, Action::Cancel);
    serve(&mut f, &fake, &mut w);
    assert_eq!(w.findings[2].draft.note, "a test page");
    // Down goes to the row that took its place.
    f.focus(LIST);
    act(&mut f, &fake, Action::ScrollDown);
    serve(&mut f, &fake, &mut w);
    assert_eq!(f.selected, was);
    assert_eq!(open_now(&f), f.selected_row().map(|r| r.seq));
    assert_ne!(open_now(&f), Some(3));
}

#[test]
fn a_filter_that_stops_matching_leaves_the_keys_in_the_note() {
    let mut w = world();
    w.findings[2].draft.note = "zq".into();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    f.filter.text = "zq".into();
    f.refresh(Some(&fake));
    serve(&mut f, &fake, &mut w);
    assert_eq!((f.total, open_now(&f)), (Some(1), Some(3)));
    write(&mut f, &fake, "a");
    act(&mut f, &fake, Action::SelectAll);
    act(&mut f, &fake, key(Key::Char('x')));
    tick(&mut f, &fake, SAVE_AFTER * 2);
    serve(&mut f, &fake, &mut w);
    f.refresh(Some(&fake));
    serve(&mut f, &fake, &mut w);
    assert_eq!(w.findings[2].draft.note, "x");
    assert_eq!((f.total, open_now(&f)), (Some(0), Some(3)));
    assert!(f.page.note_keys);
}

#[test]
fn a_new_finding_opens_past_the_first_window() {
    let mut w = World {
        grouped: true,
        ..World::default()
    };
    for seq in 1..=300 {
        w.findings.push(finding(
            seq,
            &format!("Finding {seq}"),
            Severity::High,
            Status::Draft,
            "h.test",
        ));
    }
    let fake = Fake::default();
    let mut f = Findings::default();
    f.refresh(Some(&fake));
    serve(&mut f, &fake, &mut w);
    act(&mut f, &fake, Action::Findings(FindingsCmd::New));
    serve(&mut f, &fake, &mut w);
    assert_eq!(open_now(&f), Some(301));
    assert_eq!(f.edit_title_of, None);
    assert!(matches!(f.input, Some(Input::Field(Row::Title, _))));
}

#[test]
fn findings_picked_again_brings_the_list_back() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    for back in [Lifecycle::on_reselect as fn(&mut Findings), |f| {
        Lifecycle::on_show(f, &mut ToolCx::default());
    }] {
        act(&mut f, &fake, Action::Findings(FindingsCmd::Places));
        assert!(f.side_page().is_none());
        back(&mut f);
        assert!(f.side_page().is_some());
    }
}

// ---- who reads it (review 2026-12-23) ---------------------------------------------

/// What is selected in the note is nobody's but the user's; the same bytes
/// in another editor of the view may be read.
#[test]
fn a_selection_in_the_note_is_not_shared() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    write(&mut f, &fake, "private words");
    act(&mut f, &fake, Action::SelectAll);
    let app = App::with_state(state_with(f), 120, 40);
    let Some(ed) = app
        .state
        .active_tool()
        .and_then(|t| t.focused_editor())
        .map(|e| e.editor)
    else {
        panic!("no editor")
    };
    assert_eq!(ed.selected_bytes(), b"private words", "copy still works");
    assert_eq!(ed.shared_selection(), None);
    let Some(menu) = app.state.plugin_menu_context() else {
        panic!("no context")
    };
    assert!(menu.selection.is_none());
    assert!(app.state.apprentice_about().selection.is_none());
    let mut open = text_editor(b"public".to_vec(), false);
    let _ = open.handle(&Action::SelectAll);
    assert_eq!(
        open.shared_selection().map(|(_, b)| b),
        Some(&b"public"[..])
    );
}

/// A text the store gave back (`Take theirs`) is as private as a typed one.
#[test]
fn a_note_taken_from_elsewhere_stays_private() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    elsewhere(&mut w, "theirs");
    f.reload(Some(&fake));
    serve(&mut f, &fake, &mut w);
    assert_eq!(note_text(&f), "theirs");
    assert!(f
        .page
        .note
        .as_ref()
        .is_some_and(|n| n.editor.options().private));
}

#[test]
fn copy_saves_the_description_first() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    f.focus(DETAIL);
    f.select_detail(Row::Text(TextField::Description));
    act(&mut f, &fake, Action::Confirm);
    assert_eq!(f.panes.focus(), VIEWER);
    act(&mut f, &fake, key(Key::Char('Z')));
    fake.take();
    act(&mut f, &fake, Action::Findings(FindingsCmd::CopyMarkdown));
    let calls = fake.take();
    assert_eq!(updates(&calls).len(), 1, "{calls:?}");
    assert!(!calls.iter().any(|(_, c)| matches!(c, Call::Markdown(_))));
    for (req, call) in calls {
        let r = w.answer(&call);
        reply(&mut f, &fake, req, r);
    }
    assert!(fake
        .take()
        .iter()
        .any(|(_, c)| matches!(c, Call::Markdown(_))));
    assert!(w.findings[2].draft.description.contains('Z'));
}

#[test]
fn a_filtered_export_leaves_the_statuses_to_the_dialog() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    f.filter.text = "header".into();
    f.refresh(Some(&fake));
    serve(&mut f, &fake, &mut w);
    assert_eq!((f.total, f.rejected()), (Some(0), 1), "F-5 is not real");
    act(&mut f, &fake, Action::Findings(FindingsCmd::Export));
    act(&mut f, &fake, Action::Confirm);
    let calls = fake.take();
    let Some(q) = calls.iter().find_map(|(_, c)| match c {
        Call::Export(hexe_core::findings::Selection::Matching(q), ..) => Some(q),
        _ => None,
    }) else {
        panic!("{calls:?}")
    };
    assert_eq!(q.text.as_deref(), Some("header"));
    assert!(q.hidden.is_empty(), "{q:?}");
}

// ---- a conflict before its reload (review 2 of 2026-12-23) --------------------------

/// F-3 with "new" typed, its save refused because another field changed
/// elsewhere, and the reload asked for but not answered.
fn refused(w: &mut World, fake: &Fake) -> (Findings, Vec<(RequestId, Call)>) {
    let mut f = page(w, fake);
    write(&mut f, fake, "new");
    tick(&mut f, fake, SAVE_AFTER * 2);
    w.findings[2].draft.risk = "written elsewhere".into();
    w.findings[2].version += 1;
    for (req, call) in fake.take() {
        let r = w.answer(&call);
        if matches!(call, Call::Update(..)) {
            assert!(r.is_err(), "{call:?}");
        }
        reply(&mut f, fake, req, r);
    }
    let held = fake.take();
    assert!(held.iter().any(|(_, c)| *c == Call::Get(id(3))), "{held:?}");
    assert!(updates(&held).is_empty());
    (f, held)
}

/// Another finding is opened before the reload answers; the answer then
/// comes too late to be used.
fn go_on(f: &mut Findings, fake: &Fake, w: &mut World, held: Vec<(RequestId, Call)>) {
    let mut cx = ToolCx::default();
    let at = f.rows.iter().position(|r| r.seq == 2).unwrap_or(0);
    f.select(at, Some(fake), &mut cx);
    let mut reqs = cx.take_requests();
    for (req, call) in held {
        let r = w.answer(&call);
        reqs.extend(reply(f, fake, req, r));
    }
    reqs.extend(serve(f, fake, w));
    assert_eq!(open_now(f), Some(2));
    assert!(
        w.findings[2].draft.note == "new"
            || toasts(&reqs).iter().any(|t| t.contains("note not saved")),
        "saved or said: {reqs:?}"
    );
}

#[test]
fn a_note_survives_a_switch_before_the_reload() {
    let mut w = world();
    let fake = Fake::default();
    let (mut f, held) = refused(&mut w, &fake);
    go_on(&mut f, &fake, &mut w, held);
    open_seq(&mut f, &fake, &mut w, 3);
    assert_eq!(note_text(&f), "new");
    tick(&mut f, &fake, SAVE_AFTER * 2);
    serve(&mut f, &fake, &mut w);
    assert_eq!(w.findings[2].draft.note, "new");
    assert_eq!(w.findings[2].draft.risk, "written elsewhere");
}

#[test]
fn a_note_survives_a_switch_before_the_reload_and_then_a_quit() {
    let mut w = world();
    let fake = Fake::default();
    let (mut f, held) = refused(&mut w, &fake);
    go_on(&mut f, &fake, &mut w, held);
    quit(&mut f, &mut w);
    assert_eq!(w.findings[2].draft.note, "new");
    assert_eq!(w.findings[2].draft.risk, "written elsewhere");
}

/// The reload fails: the note says that it is not saved, and leaving,
/// trying again and quitting each keep it.
#[test]
fn a_note_survives_a_reload_that_fails() {
    for then in ["leave", "again", "quit"] {
        let mut w = world();
        let fake = Fake::default();
        let (mut f, held) = refused(&mut w, &fake);
        for (req, _) in held {
            reply(&mut f, &fake, req, Err("database is locked".into()));
        }
        assert!(
            matches!(trouble(&f), Some(Trouble::Failed(why)) if why.contains("locked")),
            "{:?}",
            trouble(&f)
        );
        assert_eq!(note_text(&f), "new");
        match then {
            "leave" => {
                go_on(&mut f, &fake, &mut w, Vec::new());
                quit(&mut f, &mut w);
            }
            "again" => {
                act(&mut f, &fake, Action::Findings(FindingsCmd::NoteKeep));
                serve(&mut f, &fake, &mut w);
                tick(&mut f, &fake, SAVE_AFTER * 2);
                serve(&mut f, &fake, &mut w);
            }
            _ => quit(&mut f, &mut w),
        }
        assert_eq!(w.findings[2].draft.note, "new", "{then}");
    }
}

/// Leaving the note's keys, or the autosave, before the reload: the text is
/// sent again, not taken for saved.
#[test]
fn a_refused_note_is_never_taken_for_saved() {
    let mut w = world();
    let fake = Fake::default();
    let (mut f, _) = refused(&mut w, &fake);
    act(&mut f, &fake, Action::Cancel);
    assert_eq!(updates(&fake.take()).len(), 1);
    assert_eq!(f.left_edits().len(), 1);
}

/// Text kept when its finding was left is newer than the save that fails
/// afterwards.
#[test]
fn a_late_failure_does_not_replace_newer_kept_text() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    write(&mut f, &fake, "one");
    tick(&mut f, &fake, SAVE_AFTER * 2);
    let Some((req, ..)) = updates(&fake.take()).first().cloned() else {
        panic!("no update")
    };
    // More than a note may hold: it cannot be queued, only kept.
    let long = "x".repeat(hexe_core::findings::MAX_TEXT_BYTES + 1);
    act(&mut f, &fake, Action::Paste(long.clone()));
    open_seq(&mut f, &fake, &mut w, 2);
    reply(&mut f, &fake, req, Err("disk full".into()));
    let left = f.left_edits();
    assert!(
        left.iter().any(|e| e.mine.note.contains(&long)),
        "{} left",
        left.len()
    );
}

/// The other way to close: HEXE quits and switches projects through the
/// same `before_exit`, and the engine's shutdown waits for the note.
#[tokio::test]
async fn closing_the_project_stores_a_note_typed_a_moment_ago() {
    use crate::testkit::RealEngine;
    let mut rig = RealEngine::start().await;
    let made = rig
        .engine
        .handle()
        .findings()
        .create(FindingDraft::titled("Typed until the end"), Vec::new());
    let created =
        |n: &EngineNotice| matches!(n, EngineNotice::Findings { request, .. } if *request == made);
    let EngineNotice::Findings {
        result: Ok(FindingsReply::Saved(finding)),
        ..
    } = rig.wait_for("the finding", created).await
    else {
        panic!("not created")
    };
    let mut app = App::sized(120, 40);
    app.attach(&rig);
    app.act(Action::SelectTab(ToolId::Findings.tab()));
    app.wait_for_screen(&mut rig, "Copy as Markdown").await;
    app.act(Action::Findings(FindingsCmd::Note));
    app.type_text("last words");
    app.state.before_exit();
    let mut rig = rig.restart().await;
    let read = rig.engine.handle().findings().get(finding.id);
    let answer =
        |n: &EngineNotice| matches!(n, EngineNotice::Findings { request, .. } if *request == read);
    let EngineNotice::Findings {
        result: Ok(FindingsReply::Finding(Some(f))),
        ..
    } = rig.wait_for("the finding", answer).await
    else {
        panic!("gone")
    };
    assert_eq!(f.draft.note, "last words");

    // A folder that outlives the session may take a file, a temporary
    // project's may not.
    for temporary in [false, true] {
        let mut app = App::sized(120, 40);
        app.attach(&rig);
        app.state.project.temporary = temporary;
        app.state.before_exit();
        let dir = rig.engine.handle().findings().rescue_dir().clone();
        assert_eq!(dir.is_none(), temporary);
    }
    rig.shutdown(Duration::from_secs(3)).await;
}

#[test]
fn a_delete_that_failed_leaves_the_note_guarded() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    let reqs = act(&mut f, &fake, Action::Findings(FindingsCmd::Delete));
    let Some(ask) = reqs.iter().find_map(|r| match r {
        AppRequest::Confirm(d) => Some(d.id),
        _ => None,
    }) else {
        panic!("no question: {reqs:?}")
    };
    f.on_dialog_with(ask, true, Some(&fake));
    let calls = fake.take();
    let Some((req, _)) = calls.iter().find(|(_, c)| *c == Call::Delete(id(3))) else {
        panic!("{calls:?}")
    };
    let reqs = reply(&mut f, &fake, *req, Err("database is locked".into()));
    assert!(toasts(&reqs).iter().any(|t| t.contains("F-3 not deleted")));
    write(&mut f, &fake, "keep me");
    let mut cx = ToolCx::default();
    f.on_notice(
        &EngineNotice::FindingsChanged(FindingsEvent::Deleted(id(3))),
        Some(&fake),
        &mut cx,
    );
    assert!(f.left_edits().iter().any(|e| e.mine.note == "keep me"));
}

// ---- the waiting line's word (2026-12-23) -----------------------------------------

/// `Waiting for you · 1 new finding` was followed to finding `seq`.
fn follow(f: &mut Findings, fake: &Fake, w: &mut World, seq: u32) -> Vec<AppRequest> {
    let mut cx = ToolCx::default();
    f.show_new(id(seq), Some(fake), &mut cx);
    let mut reqs = cx.take_requests();
    reqs.extend(serve(f, fake, w));
    reqs
}

fn note_of(w: &World, seq: u32) -> &str {
    w.findings
        .iter()
        .find(|f| f.seq == seq)
        .map_or("", |f| f.draft.note.as_str())
}

/// The list comes with the finding selected at every width and with the
/// left bar hidden, and what was typed a moment ago is saved.
#[test]
fn a_typed_note_survives_the_way_to_the_new_finding() {
    for (width, height, hidden) in [
        (80, 24, false),
        (99, 30, false),
        (100, 30, false),
        (160, 45, true),
        (200, 60, false),
    ] {
        let mut w = world();
        let fake = Fake::default();
        let mut f = page(&mut w, &fake);
        act(&mut f, &fake, Action::Findings(FindingsCmd::Places));
        write(&mut f, &fake, "kept");
        assert!(toasts(&follow(&mut f, &fake, &mut w, 1)).is_empty());
        assert_eq!(note_of(&w, 3), "kept");
        assert_eq!(f.selected_row().map(|r| r.seq), Some(1));
        assert_eq!((open_now(&f), f.panes.focus()), (Some(1), LIST));
        let mut state = state_with(f);
        state.rail.hidden = hidden;
        let mut app = App::with_state(state, width, height);
        app.settle();
        let screen = app.screen();
        for row in ["Verbose err", "Default cre"] {
            assert!(screen.contains(row), "{row} at {width}x{height}:\n{screen}");
        }
    }
}

/// A save refused by a conflict, its reload still on the way, and the word
/// followed: the text is there when the user comes back.
#[test]
fn a_note_in_a_conflict_survives_the_way_to_the_new_finding() {
    let mut w = world();
    let fake = Fake::default();
    let (mut f, held) = refused(&mut w, &fake);
    let mut cx = ToolCx::default();
    f.show_new(id(1), Some(&fake), &mut cx);
    for (req, call) in held {
        let r = w.answer(&call);
        reply(&mut f, &fake, req, r);
    }
    serve(&mut f, &fake, &mut w);
    assert_eq!(open_now(&f), Some(1));
    open_seq(&mut f, &fake, &mut w, 3);
    assert_eq!(note_text(&f), "new");
    tick(&mut f, &fake, SAVE_AFTER * 2);
    serve(&mut f, &fake, &mut w);
    assert_eq!(note_of(&w, 3), "new");
}

/// The filter is the user's: it stays, so does the finding shown with its
/// note, and a toast says what is hidden and how to clear it.
#[test]
fn a_filter_that_hides_the_new_finding_stays_and_says_so() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    // F-3's severity follows its CVSS vector to Critical (sample data), so a
    // Medium filter is the one that leaves exactly one finding in the list
    // (Confirmed F-2) while hiding both drafts (Info F-1 and Critical F-3).
    let only_medium = FindingsCmd::FilterSeverity(Severity::Medium);
    act(&mut f, &fake, Action::Findings(only_medium));
    serve(&mut f, &fake, &mut w);
    write(&mut f, &fake, "kept");
    let before = f.filter.clone();
    let said = toasts(&follow(&mut f, &fake, &mut w, 1));
    assert_eq!(
        said,
        ["The filter hides 2 new findings · {findings.filter.clear} clears it"]
    );
    assert_eq!(f.filter, before);
    assert_eq!((open_now(&f), f.panes.focus()), (Some(3), LIST));
    assert_eq!((f.seek, f.total), (None, Some(1)));
    assert_eq!(note_of(&w, 3), "kept");
    // Cleared, the same word goes there.
    act(&mut f, &fake, Action::Findings(FindingsCmd::ClearFilters));
    assert!(toasts(&follow(&mut f, &fake, &mut w, 1)).is_empty());
    assert_eq!(open_now(&f), Some(1));
    assert_eq!(note_of(&w, 3), "kept");
}

/// A filter that leaves the finding in the list is no reason to say
/// anything, nor is a finding that is gone.
#[test]
fn a_filter_that_shows_the_new_finding_is_quiet() {
    let mut w = world();
    let fake = Fake::default();
    let mut f = page(&mut w, &fake);
    let new = FindingsCmd::FilterStatus(Status::Draft);
    act(&mut f, &fake, Action::Findings(new));
    assert!(toasts(&follow(&mut f, &fake, &mut w, 1)).is_empty());
    assert_eq!(open_now(&f), Some(1));
    assert!(f.filter.is_active());
    assert!(toasts(&follow(&mut f, &fake, &mut w, 77)).is_empty());
    assert_eq!((open_now(&f), f.seek), (Some(1), None));
}

/// The finding may be far down the list: it is selected there, unless the
/// user goes elsewhere before it is found.
#[test]
fn the_new_finding_is_found_past_the_first_window() {
    for elsewhere in [false, true] {
        let mut w = World {
            grouped: true,
            ..World::default()
        };
        for seq in 1..=600 {
            let title = format!("Finding {seq}");
            let f = finding(seq, &title, Severity::High, Status::Draft, "h.test");
            w.findings.push(f);
        }
        let fake = Fake::default();
        let mut f = Findings::default();
        f.refresh(Some(&fake));
        serve(&mut f, &fake, &mut w);
        let mut cx = ToolCx::default();
        f.show_new(id(5), Some(&fake), &mut cx);
        if elsewhere {
            f.select(2, Some(&fake), &mut cx);
        }
        serve(&mut f, &fake, &mut w);
        // Newest first.
        let (at, seq) = if elsewhere { (2, 598) } else { (595, 5) };
        assert_eq!(f.selected, Some(at));
        assert_eq!(f.selected_row().map(|r| r.seq), Some(seq));
        assert_eq!(open_now(&f), Some(seq));
        assert!(cx.take_requests().is_empty());
    }
}

/// The word itself, in the app on a small terminal: from another view, with
/// a note typed a moment ago.
#[tokio::test]
async fn the_waiting_word_opens_the_list_on_the_finding() {
    use crate::shell::waiting::WaitingCmd;
    use crate::testkit::RealEngine;
    let mut rig = RealEngine::start().await;
    let mut ids = Vec::new();
    for title in ["Older one", "Newer one"] {
        let draft = FindingDraft::titled(title);
        let made = rig.engine.handle().findings().create(draft, Vec::new());
        let created = |n: &EngineNotice| matches!(n, EngineNotice::Findings { request, .. } if *request == made);
        let EngineNotice::Findings {
            result: Ok(FindingsReply::Saved(f)),
            ..
        } = rig.wait_for("the finding", created).await
        else {
            panic!("not created")
        };
        ids.push(f.id);
    }
    let mut app = App::sized(80, 24);
    app.attach(&rig);
    app.act(Action::SelectTab(ToolId::Findings.tab()));
    app.wait_for_screen(&mut rig, "1/2").await;
    app.act(Action::Confirm);
    app.wait_for_screen(&mut rig, "Copy as Markdown").await;
    app.act(Action::Findings(FindingsCmd::Note));
    app.type_text("kept");
    app.act(Action::SelectTab(ToolId::Proxy.tab()));
    app.state.waiting.counts.newest_finding = ids.first().copied();
    app.act(Action::Waiting(WaitingCmd::Findings));
    app.wait_for_screen(&mut rig, "2/2").await;
    let screen = app.screen();
    assert!(screen.contains("Older one") && screen.contains("Newer one"));
    app.act(Action::Confirm);
    app.wait_for_screen(&mut rig, "Copy as Markdown").await;
    assert!(app.screen().contains("Older one"), "{}", app.screen());
    app.state.before_exit();
    let mut rig = rig.restart().await;
    let read = rig.engine.handle().findings().get(ids[1]);
    let answer =
        |n: &EngineNotice| matches!(n, EngineNotice::Findings { request, .. } if *request == read);
    let EngineNotice::Findings {
        result: Ok(FindingsReply::Finding(Some(f))),
        ..
    } = rig.wait_for("the finding", answer).await
    else {
        panic!("gone")
    };
    assert_eq!(f.draft.note, "kept");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// One word, in two forms.
#[test]
fn the_word_for_a_new_finding_is_one() {
    use super::super::actions::new_word;
    assert_eq!(new_word!().to_lowercase(), new_word!(lower));
}
