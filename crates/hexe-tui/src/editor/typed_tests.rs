//! Whose text a `{{name}}` is, through every edit (QA-CAP-3): recorded text
//! never becomes a variable by being moved, decoded, joined, undone or
//! rewritten; what the user types or pastes is one.
#![allow(clippy::unwrap_used)]

use hexe_core::http::{HttpMessage, Span};

use super::*;
use crate::action::{Action, Conversion};

const RECORDED: &str = "GET /?a={{password}} HTTP/1.1\r\nHost: t.test\r\nX-A: 1\r\n\r\n";

fn editor(text: &str) -> Editor {
    Editor::new(HttpMessage::request(text.as_bytes().to_vec()))
}

fn names(ed: &Editor) -> Vec<String> {
    let found = ed.message().variables();
    found.iter().map(|p| p.name.to_owned()).collect()
}

fn select(ed: &mut Editor, text: &str) -> Span {
    let hay = ed.message().as_bytes();
    let at = hay.windows(text.len()).position(|w| w == text.as_bytes());
    let span = Span::new(at.unwrap(), at.unwrap() + text.len());
    ed.set_selection(span);
    span
}

#[test]
fn typed_and_pasted_names_are_variables_and_recorded_ones_are_not() {
    let mut ed = editor(RECORDED);
    assert!(names(&ed).is_empty());
    select(&mut ed, "t.test");
    for c in "{{host}}".chars() {
        let key = crate::keymap::KeyChord::new(
            crate::keymap::Mods::NONE,
            crate::keymap::chord::Key::Char(c),
        );
        ed.handle(&Action::Key(key));
    }
    assert_eq!(names(&ed), ["host"]);
    select(&mut ed, "X-A: 1");
    ed.handle(&Action::Paste("X-A: {{tok}}".into()));
    assert_eq!(names(&ed), ["host", "tok"]);
    // Pasted over the recorded one, the same name is the user's.
    select(&mut ed, "{{password}}");
    ed.handle(&Action::Paste("{{password}}".into()));
    assert_eq!(names(&ed), ["password", "host", "tok"]);
}

#[test]
fn undo_gives_recorded_text_back_as_text() {
    let mut ed = editor(RECORDED);
    select(&mut ed, "{{password}}");
    ed.handle(&Action::Cut);
    ed.handle(&Action::Paste("{{mine}}".into()));
    assert_eq!(names(&ed), ["mine"]);
    ed.undo();
    ed.undo();
    assert_eq!(ed.message().as_bytes(), RECORDED.as_bytes());
    assert!(names(&ed).is_empty());
    ed.redo();
    ed.redo();
    assert_eq!(names(&ed), ["mine"]);
}

#[test]
fn what_hexe_makes_of_recorded_text_is_text() {
    // Decoded in place.
    let mut ed = editor("GET /?a=%7B%7Bpassword%7D%7D HTTP/1.1\r\n\r\n");
    select(&mut ed, "%7B%7Bpassword%7D%7D");
    ed.handle(&Action::Convert(Conversion::UrlDecode));
    assert!(ed.message().as_bytes().starts_with(b"GET /?a={{password}}"));
    assert!(names(&ed).is_empty());
    // The result of a recipe or a dialog.
    let span = select(&mut ed, "a={{password}}");
    ed.replace_selection(span, b"b={{password}}&c={{new}}");
    assert!(names(&ed).is_empty());
    // Two lines joined.
    let mut ed = editor("GET / HTTP/1.1\r\nA: b\r\n {{password}}\r\n\r\n");
    select(&mut ed, "b");
    ed.handle(&Action::JoinLine);
    assert!(ed.message().as_bytes().ends_with(b"b {{password}}\r\n\r\n"));
    assert!(names(&ed).is_empty());
}

/// `$EDITOR` gives the whole request back: the lines it changed hold a
/// recorded name and a new one.
#[test]
fn an_external_edit_keeps_a_recorded_name_as_text() {
    let mut ed = editor(RECORDED);
    let out = "GET /?b={{token}}&a={{password}} HTTP/1.1\r\nHost: t.test\r\nX-A: {{two}}\r\n\r\n";
    assert_eq!(ed.replace_all(out.as_bytes()), EditorOutcome::Edited);
    assert_eq!(names(&ed), ["token", "two"]);
}

#[test]
fn one_action_makes_a_recorded_name_a_variable_and_undo_takes_it_back() {
    let mut ed = editor("GET /?a={{one}}&b={{two}} HTTP/1.1\r\n\r\n");
    let two = select(&mut ed, "{{two}}");
    ed.set_cursor(two.start + 3);
    let bytes = ed.message().as_bytes().to_vec();
    assert_eq!(ed.make_variable().as_deref(), Some("two"));
    assert_eq!(names(&ed), ["two"]);
    ed.set_cursor(0);
    assert_eq!(ed.make_variable().as_deref(), Some("one"));
    assert_eq!(names(&ed), ["one", "two"]);
    assert_eq!(ed.make_variable(), None);
    assert_eq!(ed.message().as_bytes(), bytes, "no byte changes");
    ed.undo();
    assert_eq!(names(&ed), ["two"]);
}
