//! The tag and note dialogs' state (EG5b): what each key and click does,
//! what is sent, and the validation line.

use hexe_core::graph::view::{EditState, EntityRef, ViewKind};
use hexe_core::graph::NodeId;

use super::*;
use crate::keymap::KeyChord;

fn host() -> EntityRef {
    EntityRef::from_node(NodeId::Host("shop.acme.test".into()))
}

fn state(tags: &[&str], note: &str) -> EditState {
    EditState {
        title: "shop.acme.test".into(),
        kind: Some(ViewKind::Host),
        tags: tags.iter().map(|t| (*t).to_owned()).collect(),
        note: note.into(),
    }
}

/// A dialog that loaded `tags` and `note`.
fn loaded(cmd: GraphEditCmd, tags: &[&str], note: &str) -> EditDialog {
    let mut d = EditDialog::new(cmd, host());
    d.waiting = Some((1, Waiting::Load));
    d.landed(&state(tags, note));
    d
}

fn key(spec: &str) -> Action {
    Action::Key(
        spec.parse::<KeyChord>()
            .unwrap_or_else(|e| panic!("{spec}: {e}")),
    )
}

fn typed(d: &mut EditDialog, text: &str) {
    for c in text.chars() {
        let spec = match c {
            ' ' => "space".to_owned(),
            c => c.to_string(),
        };
        let _ = d.handle(&key(&spec));
    }
}

#[test]
fn a_valid_tag_is_sent_and_the_field_clears_when_it_lands() {
    let mut d = loaded(GraphEditCmd::TagAdd, &["prod"], "");
    assert_eq!(d.heading(), "Tags · shop.acme.test");
    typed(&mut d, "Login-Flow");
    assert_eq!(
        d.handle(&key("enter")),
        Outcome::Send(Send::TagAdd("Login-Flow".into()))
    );
    d.waiting = Some((2, Waiting::Add("Login-Flow".into())));
    // Keys while it is out do nothing but the way out.
    assert_eq!(d.handle(&key("x")), Outcome::Edited);
    d.landed(&state(&["login-flow", "prod"], ""));
    assert_eq!(d.add.text(), "");
    assert_eq!(d.tags[d.sel], "login-flow");
    assert_eq!(
        d.tag_hint(),
        (
            "free text · a comma between two · 2 of 256 tags".to_owned(),
            false
        )
    );
}

#[test]
fn a_bad_tag_shows_why_live_and_is_never_sent() {
    let mut d = loaded(GraphEditCmd::TagAdd, &["prod"], "");
    for (text, why) in [
        (
            "a\u{202e}b",
            "A tag holds no comma, control or invisible character",
        ),
        ("PROD", "Tag already set"),
    ] {
        d.add = LineInput::default();
        typed(&mut d, text);
        assert_eq!(d.tag_hint(), (why.to_owned(), true), "{text}");
        assert_eq!(d.handle(&key("enter")), Outcome::Edited, "{text}");
        // Enter on a tag already set selects its row and says so, plainly.
        let said = if text == "PROD" {
            ALREADY_SELECTED
        } else {
            why
        };
        assert_eq!(d.error.as_deref(), Some(said));
        assert_eq!(d.tag_hint(), (said.to_owned(), text != "PROD"));
    }
    d.add = LineInput::default();
    typed(&mut d, &"a".repeat(65));
    assert_eq!(d.tag_hint().0, "A tag is 1 to 64 characters");
    // The 257th.
    let full: Vec<String> = (0..256).map(|i| format!("t{i}")).collect();
    let refs: Vec<&str> = full.iter().map(String::as_str).collect();
    let mut d = loaded(GraphEditCmd::TagAdd, &refs, "");
    typed(&mut d, "one-more");
    assert_eq!(d.tag_hint(), ("256 tags is the limit".to_owned(), true));
    assert_eq!(d.handle(&key("enter")), Outcome::Edited);
}

#[test]
fn esc_closes_with_nothing_sent() {
    let mut d = loaded(GraphEditCmd::TagAdd, &[], "");
    typed(&mut d, "keep");
    assert_eq!(d.handle(&Action::Cancel), Outcome::Close);
    let mut d = loaded(GraphEditCmd::NoteEdit, &[], "old");
    assert_eq!(d.handle(&key("esc")), Outcome::Close);
}

/// Esc and Cancel ask before typed text is lost; the safe answer has the
/// keyboard, and a second Esc keeps the text too.
#[test]
fn leaving_a_changed_note_asks() {
    for way in [
        key("esc"),
        Action::Cancel,
        Action::EntityEditClick(EditClick::Cancel),
    ] {
        let mut d = loaded(GraphEditCmd::NoteEdit, &[], "old");
        // The caret stands at its end, to type on.
        typed(&mut d, "er");
        assert_eq!(d.handle(&way), Outcome::Edited, "{way:?}");
        assert!(d.confirm_discard && d.asks());
        assert_eq!(d.handle(&key("esc")), Outcome::Edited);
        assert!(!d.asks());
        assert_eq!(d.note.text(), "older");
        let _ = d.handle(&way);
        assert_eq!(d.handle(&key("enter")), Outcome::Edited, "keep editing");
        let _ = d.handle(&way);
        let _ = d.handle(&key("tab"));
        assert_eq!(d.handle(&key("enter")), Outcome::Close);
    }
    // Typed and taken back, or only white space: nothing to lose.
    let mut d = loaded(GraphEditCmd::NoteEdit, &[], "");
    typed(&mut d, " ");
    assert_eq!(d.handle(&key("esc")), Outcome::Close);
}

/// A click outside saves; it never answers a question, never closes over a
/// note that is too long, and never drops a tag being typed.
#[test]
fn a_click_outside_the_note_saves() {
    let mut d = loaded(GraphEditCmd::NoteEdit, &[], "old");
    assert_eq!(d.click_outside(), Outcome::Close, "nothing changed");
    typed(&mut d, "er");
    assert_eq!(
        d.click_outside(),
        Outcome::Send(Send::NoteSet("older".into()))
    );
    let _ = d.handle(&key("esc"));
    assert_eq!(d.click_outside(), Outcome::Edited);
    assert!(d.confirm_discard, "the question stays");
    let _ = d.handle(&key("esc"));
    let _ = d.handle(&key("ctrl+u"));
    assert_eq!(d.click_outside(), Outcome::Edited);
    assert!(d.confirm_clear, "clearing asks");
    let mut d = loaded(GraphEditCmd::NoteEdit, &[], "");
    let _ = d.handle(&Action::Paste("n".repeat(MAX_NOTE_BYTES + 1)));
    assert_eq!(d.click_outside(), Outcome::Edited);
    let mut d = loaded(GraphEditCmd::TagAdd, &[], "");
    typed(&mut d, "half");
    assert_eq!(d.click_outside(), Outcome::Edited);
    assert_eq!(d.add.text(), "half");
}

#[test]
fn remove_works_by_key_action_and_click() {
    let mut d = loaded(GraphEditCmd::TagRemove, &["keep", "prod"], "");
    // `graph.tag_remove` opens with the list focused.
    assert_eq!(d.focus, Focus::List);
    let _ = d.handle(&key("down"));
    assert_eq!(d.sel, 1);
    assert_eq!(
        d.handle(&key("enter")),
        Outcome::Send(Send::TagRemove("prod".into()))
    );
    assert_eq!(
        d.handle(&key("delete")),
        Outcome::Send(Send::TagRemove("prod".into()))
    );
    assert_eq!(
        d.handle(&Action::GraphEdit(GraphEditCmd::TagRemove)),
        Outcome::Send(Send::TagRemove("prod".into()))
    );
    let _ = d.handle(&Action::EntityEditClick(EditClick::Tag(0)));
    assert_eq!(d.sel, 0);
    assert_eq!(
        d.handle(&Action::EntityEditClick(EditClick::Remove)),
        Outcome::Send(Send::TagRemove("keep".into()))
    );
    d.waiting = Some((3, Waiting::Remove("keep".into())));
    d.landed(&state(&[], ""));
    assert_eq!(d.focus, Focus::Field);
    assert_eq!(
        d.handle(&Action::EntityEditClick(EditClick::Done)),
        Outcome::Close
    );
}

#[test]
fn tab_walks_field_list_and_done() {
    let mut d = loaded(GraphEditCmd::TagAdd, &["prod"], "");
    assert_eq!(d.focus, Focus::Field);
    let _ = d.handle(&Action::FocusNext);
    assert_eq!(d.focus, Focus::List);
    let _ = d.handle(&key("tab"));
    assert_eq!(d.focus, Focus::Primary);
    assert_eq!(d.handle(&key("enter")), Outcome::Close);
    // Typing on a button goes to the field.
    let mut d = loaded(GraphEditCmd::TagAdd, &[], "");
    let _ = d.handle(&Action::FocusNext);
    assert_eq!(d.focus, Focus::Primary);
    typed(&mut d, "a");
    assert_eq!((d.focus, d.add.text()), (Focus::Field, "a"));
}

#[test]
fn the_note_counts_bytes_saves_and_asks_before_clearing() {
    let mut d = loaded(GraphEditCmd::NoteEdit, &[], "");
    assert_eq!(d.heading(), "Note · shop.acme.test");
    typed(&mut d, "Ask Sam");
    let _ = d.handle(&key("enter"));
    typed(&mut d, "first.");
    assert_eq!(d.note.text(), "Ask Sam\nfirst.");
    assert_eq!(d.note_counter(), (String::new(), false), "far from full");
    // Enter in the text is a new line; Save is a button.
    let _ = d.handle(&Action::FocusNext);
    assert_eq!(d.focus, Focus::Primary);
    assert_eq!(
        d.handle(&key("enter")),
        Outcome::Send(Send::NoteSet("Ask Sam\nfirst.".into()))
    );
    assert_eq!(
        d.handle(&Action::EntityEditClick(EditClick::Save)),
        Outcome::Send(Send::NoteSet("Ask Sam\nfirst.".into()))
    );
    // Clearing a saved note asks, Cancel the default.
    let mut d = loaded(GraphEditCmd::NoteEdit, &[], "old note");
    let _ = d.handle(&key("ctrl+u"));
    assert_eq!(d.note.text(), "");
    assert_eq!(
        d.handle(&Action::EntityEditClick(EditClick::Save)),
        Outcome::Edited
    );
    assert!(d.confirm_clear);
    assert_eq!(d.handle(&key("enter")), Outcome::Edited);
    assert!(!d.confirm_clear, "Enter is Cancel by default");
    let _ = d.handle(&Action::EntityEditClick(EditClick::Save));
    let _ = d.handle(&key("tab"));
    assert_eq!(
        d.handle(&key("enter")),
        Outcome::Send(Send::NoteSet(String::new()))
    );
    let _ = d.handle(&Action::EntityEditClick(EditClick::Save));
    assert_eq!(
        d.handle(&Action::EntityEditClick(EditClick::ConfirmClear)),
        Outcome::Send(Send::NoteSet(String::new()))
    );
}

#[test]
fn an_over_long_note_is_refused_with_its_overrun() {
    let mut d = loaded(GraphEditCmd::NoteEdit, &[], "");
    let _ = d.handle(&Action::Paste("n".repeat(MAX_NOTE_BYTES + 812)));
    assert_eq!(
        d.note_counter(),
        ("812 bytes over the limit".to_owned(), true)
    );
    assert!(!d.can_save());
    assert_eq!(
        d.handle(&Action::EntityEditClick(EditClick::Save)),
        Outcome::Edited
    );
    // Near the limit the counter warns, Save still works.
    let mut d = loaded(GraphEditCmd::NoteEdit, &[], "");
    let _ = d.handle(&Action::Paste("n".repeat(NOTE_NEAR + 1)));
    assert_eq!(
        d.note_counter(),
        (format!("{} of 16 384 bytes", grouped(NOTE_NEAR + 1)), true)
    );
    assert!(d.can_save());
}

#[test]
fn a_failed_save_keeps_the_text_and_says_why() {
    let mut d = loaded(GraphEditCmd::NoteEdit, &[], "");
    typed(&mut d, "keep me");
    d.waiting = Some((4, Waiting::Save));
    d.failed("disk full");
    assert_eq!(d.note.text(), "keep me");
    assert_eq!(d.note_counter(), ("disk full".to_owned(), true));
    typed(&mut d, "!");
    assert!(d.error.is_none());
}

#[test]
fn up_and_down_move_between_note_lines() {
    let mut d = loaded(GraphEditCmd::NoteEdit, &[], "abc\nde\nfghij");
    // The caret starts at the end, to type on.
    assert_eq!(d.note.cursor(), "abc\nde\nfghij".len());
    let _ = d.handle(&key("up"));
    let _ = d.handle(&key("up"));
    typed(&mut d, "X");
    // Column 5 clamps to the end of `de` (2), then lands at 2 of `abc`.
    assert_eq!(d.note.text(), "abXc\nde\nfghij");
    let _ = d.handle(&key("down"));
    typed(&mut d, "Y");
    assert_eq!(d.note.text(), "abXc\ndeY\nfghij");
}

#[test]
fn a_plugin_tag_that_breaks_the_grammar_shows_as_invalid_and_removes() {
    let mut d = loaded(GraphEditCmd::TagRemove, &["Bad Tag", "ok"], "");
    let rows: Vec<(&str, bool)> = d.tag_rows().collect();
    assert_eq!(rows, [("Bad Tag", false), ("ok", true)]);
    assert_eq!(
        d.handle(&key("enter")),
        Outcome::Send(Send::TagRemove("Bad Tag".into()))
    );
}

#[test]
fn the_byte_counter_groups_like_the_spec() {
    assert_eq!(grouped(16_384), "16 384");
    assert_eq!(grouped(77), "77");
    assert_eq!(grouped(1_234_567), "1 234 567");
}

/// `tags` as the engine would answer after `d`'s add landed.
fn land_add(d: &mut EditDialog, request: RequestId, tag: &str) {
    let mut tags: Vec<String> = d.tags.clone();
    tags.push(tag.to_lowercase());
    tags.sort();
    let refs: Vec<&str> = tags.iter().map(String::as_str).collect();
    d.waiting = Some((request, Waiting::Add(tag.to_owned())));
    d.landed(&state(&refs, ""));
}

/// Runs the dialog's pending steps the way the app does, answering every
/// add as the engine would. Returns the tags sent, in order.
fn run_steps(d: &mut EditDialog) -> Vec<String> {
    let mut sent = Vec::new();
    let mut request = 100;
    while let Some(step) = d.next_step() {
        let outcome = match step {
            Step::Outcome(o) => o,
            Step::Action(a) => d.handle(&a),
        };
        if let Outcome::Send(Send::TagAdd(tag)) = outcome {
            request += 1;
            land_add(d, request, &tag);
            sent.push(tag);
        }
    }
    sent
}

/// CQ-12: keys typed while a request was out were kept up to 256 and then
/// dropped without a word, so a fast burst lost tags and typed others
/// onto each other. The queue takes a burst of thousands of keys; if it
/// ever fills, the hint line counts what was not taken.
#[test]
fn a_full_queue_is_counted_and_said_never_silent() {
    let mut d = loaded(GraphEditCmd::TagAdd, &[], "");
    typed(&mut d, "first");
    assert_eq!(
        d.handle(&key("enter")),
        Outcome::Send(Send::TagAdd("first".into()))
    );
    d.waiting = Some((2, Waiting::Add("first".into())));
    // A burst far past the old cap is all kept.
    for _ in 0..4096 {
        let _ = d.handle(&key("x"));
    }
    assert_eq!(d.queued.len(), 4096);
    assert_eq!(d.dropped, 0);
    for _ in 4096..QUEUE_MAX + 7 {
        let _ = d.handle(&key("x"));
    }
    assert_eq!(d.queued.len(), QUEUE_MAX);
    assert_eq!(d.dropped, 7);
    assert_eq!(
        d.tag_hint(),
        (
            "7 keys typed while saving were lost · check the tag list".to_owned(),
            true
        )
    );
    // Pasted text is bounded by its size, and counted the same way.
    let mut d = loaded(GraphEditCmd::TagAdd, &[], "");
    d.waiting = Some((2, Waiting::Add("first".into())));
    let _ = d.handle(&Action::Paste("a".repeat(QUEUE_PASTE_BYTES)));
    let _ = d.handle(&Action::Paste("b".into()));
    assert_eq!((d.queued.len(), d.dropped), (1, 1));
}

/// CQ-12: a failed request dropped everything typed after it without a
/// word. It still drops it (it would be typed onto the text that stays),
/// and says how much.
#[test]
fn a_failed_add_says_how_many_keys_it_did_not_take() {
    let mut d = loaded(GraphEditCmd::TagAdd, &[], "");
    typed(&mut d, "alpha");
    let _ = d.handle(&key("enter"));
    d.waiting = Some((2, Waiting::Add("alpha".into())));
    typed(&mut d, "bravo");
    let _ = d.handle(&key("enter"));
    d.failed("the project is read-only");
    assert_eq!(
        d.error.as_deref(),
        Some("the project is read-only · 6 typed keys lost · check the tag list")
    );
    assert_eq!(d.add.text(), "alpha", "the text that failed stays");
    assert!(d.queued.is_empty());
    assert!(d.next_step().is_none());
}

/// CQ-12: `a⏎a⏎b⏎` typed fast gave the made-up tag `ab`: the refused
/// duplicate stayed in the field and the next tag was typed onto it. A tag
/// already set clears the field and selects its row; other refusals keep
/// the text to be fixed.
#[test]
fn a_tag_already_set_clears_the_field_and_selects_its_row() {
    let mut d = loaded(GraphEditCmd::TagAdd, &["alpha", "prod"], "");
    typed(&mut d, "Prod");
    assert_eq!(d.handle(&key("enter")), Outcome::Edited);
    assert_eq!(d.error.as_deref(), Some("Tag already set · selected"));
    assert!(!d.tag_hint().1, "not a warning: the row is selected");
    assert_eq!(d.add.text(), "");
    assert_eq!(d.tags[d.sel], "prod");
    typed(&mut d, "b");
    assert_eq!(
        d.handle(&key("enter")),
        Outcome::Send(Send::TagAdd("b".into()))
    );
    // A bad tag stays to be fixed.
    let mut d = loaded(GraphEditCmd::TagAdd, &["prod"], "");
    typed(&mut d, "a\u{202e}b");
    assert_eq!(d.handle(&key("enter")), Outcome::Edited);
    assert_eq!(d.add.text(), "a\u{202e}b");
}

/// CQ-12: five pasted lines became the one tag `p1p2p3p4p5` (the field
/// drops line breaks). A paste with line breaks is one tag per non-empty
/// line, in order, each through the same checks; what was typed joins the
/// first line; control characters never reach a tag.
#[test]
fn a_multi_line_paste_adds_one_tag_per_line() {
    let mut d = loaded(GraphEditCmd::TagAdd, &[], "");
    assert_eq!(
        d.handle(&Action::Paste("p1\np2\r\n\n  p3  \rp4\np5".into())),
        Outcome::Send(Send::TagAdd("p1".into()))
    );
    land_add(&mut d, 2, "p1");
    assert_eq!(run_steps(&mut d), ["p2", "p3", "p4", "p5"]);
    assert_eq!(d.tags, ["p1", "p2", "p3", "p4", "p5"]);
    assert_eq!(d.add.text(), "");
    assert_eq!(d.error, None);
    assert!(d.pasted.is_none());

    // Typed text joins the first line; refused lines are counted with the
    // first one's reason; a line is never glued across a control character.
    let mut d = loaded(GraphEditCmd::TagAdd, &["p2"], "");
    typed(&mut d, "x");
    let first = d.handle(&Action::Paste(
        "-one\nbad\u{202e}tag\np2\nle\u{7}ft\n\u{1b}[31mred\nlast\n".into(),
    ));
    assert_eq!(first, Outcome::Send(Send::TagAdd("x-one".into())));
    land_add(&mut d, 2, "x-one");
    assert_eq!(run_steps(&mut d), ["last"]);
    assert_eq!(d.tags, ["last", "p2", "x-one"]);
    assert_eq!(
        d.error.as_deref(),
        Some("Not added: 4 of 6 tags · bad\u{202e}tag: A tag holds no comma, control or invisible character")
    );
    assert!(d.tags.iter().all(|t| !t.chars().any(char::is_control)));
    // A key typed after the paste (queued behind it) runs after its lines.
    let mut d = loaded(GraphEditCmd::TagAdd, &[], "");
    let _ = d.handle(&Action::Paste("a1\na2\n".into()));
    d.waiting = Some((2, Waiting::Add("a1".into())));
    typed(&mut d, "z");
    let _ = d.handle(&key("enter"));
    land_add(&mut d, 2, "a1");
    assert_eq!(run_steps(&mut d), ["a2", "z"]);
}

/// CQ-12: a paste runs into the same limit as typing, and names it.
#[test]
fn a_paste_stops_at_the_tag_limit_and_names_it() {
    let have: Vec<String> = (0..MAX_TAGS - 2).map(|i| format!("h{i}")).collect();
    let refs: Vec<&str> = have.iter().map(String::as_str).collect();
    let mut d = loaded(GraphEditCmd::TagAdd, &refs, "");
    let lines: Vec<String> = (1..=10).map(|i| format!("n{i}")).collect();
    let first = d.handle(&Action::Paste(lines.join("\n")));
    assert_eq!(first, Outcome::Send(Send::TagAdd("n1".into())));
    land_add(&mut d, 2, "n1");
    assert_eq!(run_steps(&mut d), ["n2"]);
    assert_eq!(d.tags.len(), MAX_TAGS);
    assert_eq!(
        d.error.as_deref(),
        Some("Not added: 8 of 10 tags · n3: 256 tags is the limit")
    );
    // Far more lines than the dialog reads: counted, never worked through.
    let mut d = loaded(GraphEditCmd::TagAdd, &refs, "");
    let many: Vec<String> = (0..PASTE_LINES_MAX + 50).map(|i| format!("m{i}")).collect();
    let _ = d.handle(&Action::Paste(many.join("\n")));
    assert_eq!(d.pasted.as_ref().map(|r| r.unread), Some(50));
    // Its report names the limit.
    let mut full = loaded(GraphEditCmd::TagAdd, &refs, "");
    full.tags.push("z1".into());
    full.tags.push("z2".into());
    let _ = full.handle(&Action::Paste(many.join("\n")));
    assert_eq!(
        full.error.as_deref(),
        Some("Not added: 1 074 of 1 074 tags · m0: 256 tags is the limit · 50 more lines past the 1 024 limit")
    );
    // A failed line goes back to the field and the rest is counted.
    d.waiting = Some((2, Waiting::Add("m0".into())));
    d.failed("no");
    assert_eq!(d.add.text(), "m0");
    assert_eq!(
        d.error.as_deref(),
        Some(
            format!(
                "no · {} pasted lines lost · check the tag list",
                PASTE_LINES_MAX + 49
            )
            .as_str()
        )
    );
}

/// QA-CQ3-T3: `Esc` right after a burst closed the dialog at once and the
/// tags still waiting were dropped without a word (30 typed, 1 kept). With
/// typed input waiting, the way out takes its turn behind it; with none it
/// closes at once; pressed twice it closes now.
#[test]
fn esc_behind_waiting_input_closes_in_its_turn() {
    let mut d = loaded(GraphEditCmd::TagAdd, &[], "");
    typed(&mut d, "t1");
    let _ = d.handle(&key("enter"));
    d.waiting = Some((2, Waiting::Add("t1".into())));
    // Nothing typed waits: the way out works at once.
    assert_eq!(d.clone().handle(&key("esc")), Outcome::Close);
    typed(&mut d, "t2");
    let _ = d.handle(&key("enter"));
    typed(&mut d, "t3");
    let _ = d.handle(&key("enter"));
    assert_eq!(d.handle(&key("esc")), Outcome::Edited, "not yet");
    assert!(d.closing);
    assert_eq!(d.unsaved(), 6);
    assert_eq!(
        d.tag_hint(),
        (
            "Saving what you typed · closes when done · Esc closes now".to_owned(),
            false
        )
    );
    // A second press closes now (the app says what was not saved).
    assert_eq!(d.clone().handle(&Action::Cancel), Outcome::Close);
    // Left alone, everything typed is sent, then the dialog closes.
    land_add(&mut d, 2, "t1");
    let mut sent = Vec::new();
    let mut closed = false;
    let mut request = 10;
    while let Some(step) = d.next_step() {
        let outcome = match step {
            Step::Outcome(o) => o,
            Step::Action(a) => d.handle(&a),
        };
        match outcome {
            Outcome::Send(Send::TagAdd(tag)) => {
                request += 1;
                land_add(&mut d, request, &tag);
                sent.push(tag);
            }
            Outcome::Close => closed = true,
            _ => {}
        }
    }
    assert_eq!(sent, ["t2", "t3"]);
    assert!(closed, "then it closes");

    // A tag refused on the way keeps the dialog open with the reason.
    let mut d = loaded(GraphEditCmd::TagAdd, &[], "");
    typed(&mut d, "ok");
    let _ = d.handle(&key("enter"));
    d.waiting = Some((2, Waiting::Add("ok".into())));
    typed(&mut d, "b\u{202e}ad");
    let _ = d.handle(&key("enter"));
    let _ = d.handle(&key("esc"));
    land_add(&mut d, 2, "ok");
    while let Some(step) = d.next_step() {
        if let Step::Action(a) = step {
            assert_ne!(d.handle(&a), Outcome::Close);
        }
    }
    assert_eq!(
        d.error.as_deref(),
        Some("A tag holds no comma, control or invisible character")
    );
    assert_eq!(d.add.text(), "b\u{202e}ad");
    assert!(!d.closing);
}

/// QA-CQ3-T5: a tag refused in the middle of a burst kept its text in the
/// field, the tags typed after it were typed onto it, and the `Esc` behind
/// them did nothing visible. What was typed behind a refusal is dropped
/// and counted with the reason; the dialog stays open on it.
#[test]
fn input_behind_a_refused_tag_is_dropped_and_counted() {
    let mut d = loaded(GraphEditCmd::TagAdd, &[], "");
    typed(&mut d, "m1");
    let _ = d.handle(&key("enter"));
    d.waiting = Some((2, Waiting::Add("m1".into())));
    typed(&mut d, &"q".repeat(65));
    let _ = d.handle(&key("enter"));
    typed(&mut d, "m4");
    let _ = d.handle(&key("enter"));
    let _ = d.handle(&key("esc"));
    land_add(&mut d, 2, "m1");
    assert!(run_steps(&mut d).is_empty(), "nothing more is sent");
    assert_eq!(d.tags, ["m1"]);
    assert_eq!(d.add.text(), "q".repeat(65), "only the refused text");
    assert_eq!(
        d.error.as_deref(),
        Some("A tag is 1 to 64 characters · 3 typed keys lost · check the tag list")
    );
    assert!(!d.closing && d.queued.is_empty());
    // Now `Esc` closes at once.
    assert_eq!(d.handle(&key("esc")), Outcome::Close);
}

fn suggesting(names: &[&str], tags: &[&str]) -> EditDialog {
    let mut d = loaded(GraphEditCmd::TagAdd, tags, "");
    d.suggest.names = names.iter().map(|n| (*n).to_owned()).collect();
    d
}

/// TAGS: a name used before is two keys away (`↓`, `Enter`); `Tab`
/// completes it; the field keeps its own `Tab` when nothing goes on.
#[test]
fn a_name_used_before_is_picked_completed_or_typed_over() {
    let mut d = suggesting(&["pdf generator", "idor"], &["idor"]);
    assert_eq!(d.suggestions(), ["pdf generator"], "not what is set");
    let _ = d.handle(&key("down"));
    assert_eq!(
        d.handle(&key("enter")),
        Outcome::Send(Send::TagAdd("pdf generator".into()))
    );
    let mut d = suggesting(&["pdf generator", "idor"], &[]);
    typed(&mut d, "gen");
    let _ = d.handle(&Action::FocusNext);
    assert_eq!(d.add.text(), "pdf generator");
    assert_eq!(d.focus, Focus::Field, "still typing");
    let _ = d.handle(&Action::FocusNext);
    assert_ne!(d.focus, Focus::Field, "complete already: Tab moves on");
    // Typing after a pick drops it: Enter adds what is written.
    let mut d = suggesting(&["pdf generator"], &[]);
    let _ = d.handle(&key("down"));
    typed(&mut d, "xss");
    assert_eq!(
        d.handle(&key("enter")),
        Outcome::Send(Send::TagAdd("xss".into()))
    );
    // By mouse: a press on the row adds it.
    let mut d = suggesting(&["pdf generator", "idor"], &[]);
    assert_eq!(
        d.handle(&Action::EntityEditClick(EditClick::Suggest(1))),
        Outcome::Send(Send::TagAdd("idor".into()))
    );
}

/// TAGS: `Enter` is the last key: the dialog is done once the tag is in,
/// not while another waits, not after a refusal, not after a removal.
#[test]
fn the_dialog_is_done_once_what_was_typed_is_saved() {
    let mut d = suggesting(&[], &[]);
    assert!(!d.done());
    typed(&mut d, "idor, pdf generator");
    assert_eq!(
        d.handle(&key("enter")),
        Outcome::Send(Send::TagAdd("idor".into()))
    );
    d.waiting = Some((2, Waiting::Add("idor".into())));
    assert!(!d.done());
    land_add(&mut d, 2, "idor");
    assert!(!d.done(), "the second is still to come");
    assert_eq!(run_steps(&mut d), ["pdf generator"]);
    assert!(d.done());
    assert_eq!(d.added, ["idor", "pdf generator"]);
    let mut d = suggesting(&[], &["idor"]);
    let _ = d.handle(&Action::EntityEditClick(EditClick::Remove));
    d.waiting = Some((2, Waiting::Remove("idor".into())));
    d.landed(&state(&[], ""));
    assert!(!d.done(), "a removal keeps it open");
}

/// TAGS: of several rows a tag only some have can still be added.
#[test]
fn a_tag_on_some_of_the_rows_can_be_added_to_the_rest() {
    use hexe_core::history::HistoryId;
    let ids = vec![HistoryId(1), HistoryId(2)];
    let mut d = EditDialog::for_rows(TagTarget::rows(ids.clone()));
    d.waiting = Some((1, Waiting::Load));
    d.rows_landed(&[
        (ids[0], vec!["all".into(), "some".into()]),
        (ids[1], vec!["all".into()]),
    ]);
    assert_eq!(d.tags, ["all", "some"]);
    assert_eq!(d.partial.get("some"), Some(&1));
    assert_eq!(d.heading(), "Tags · 2 requests");
    typed(&mut d, "some");
    assert_eq!(
        d.handle(&key("enter")),
        Outcome::Send(Send::TagAdd("some".into()))
    );
    d.waiting = None;
    d.add = LineInput::new("all");
    assert_eq!(d.handle(&key("enter")), Outcome::Edited);
    assert_eq!(d.error.as_deref(), Some(ALREADY_SELECTED));
}

/// TAGS: a tag's own dialog renames it, says when two become one, and
/// deletes only after the question.
#[test]
fn a_tag_is_renamed_or_deleted_from_its_own_dialog() {
    let mut d = EditDialog::for_name("pfd", false);
    d.suggest.names = vec!["pfd".into(), "pdf".into()];
    assert_eq!(d.handle(&key("enter")), Outcome::Close, "the same name");
    d.add = LineInput::new("PDF");
    assert!(d.tag_hint().0.contains("become one"), "{:?}", d.tag_hint());
    assert_eq!(
        d.handle(&key("enter")),
        Outcome::Send(Send::Retag(Some("pdf".into())))
    );
    let mut d = EditDialog::for_name("pfd", true);
    assert_eq!(
        d.handle(&Action::EntityEditClick(EditClick::ConfirmClear)),
        Outcome::Send(Send::Retag(None))
    );
    let mut d = EditDialog::for_name("pfd", true);
    assert_eq!(d.handle(&key("esc")), Outcome::Close);
}
