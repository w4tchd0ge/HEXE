//! Round-trip safety [C5]: an unedited message comes back byte for byte,
//! edits never turn CRLF into LF (or leave a lone CR or LF) in a CRLF
//! message, an edit changes only its own bytes, and Fix Content-Length is
//! one undoable edit over the `Content-Length` bytes alone.

use hexe_core::http::{HttpMessage, Span};
use proptest::prelude::*;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::*;
use crate::action::Action;
use crate::keymap::chord::Key;
use crate::keymap::{KeyChord, Mods};
use crate::theme::Theme;

fn ed(raw: &[u8]) -> Editor {
    Editor::new(HttpMessage::detect(raw.to_vec()))
}

fn chord(ctrl: bool, shift: bool, k: Key) -> Action {
    Action::Key(KeyChord::new(
        Mods {
            ctrl,
            alt: false,
            shift,
            super_: false,
        },
        k,
    ))
}

fn key(k: Key) -> Action {
    chord(false, false, k)
}

/// Lays the editor out once so vertical motion and paging have geometry.
fn lay_out(e: &mut Editor, w: u16, h: u16) {
    let area = Rect::new(0, 0, w, h);
    let mut buf = Buffer::empty(area);
    let v = e.render(area, &mut buf, &Theme::dark(), true);
    e.set_view(v);
}

/// LFs without a CR before them, and CRs without an LF after them.
fn bare_breaks(b: &[u8]) -> usize {
    b.iter()
        .enumerate()
        .filter(|(i, c)| match **c {
            b'\n' => *i == 0 || b.get(i - 1) != Some(&b'\r'),
            b'\r' => b.get(i + 1) != Some(&b'\n'),
            _ => false,
        })
        .count()
}

const POST: &[u8] = b"POST /login HTTP/1.1\r\nHost: a.test\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 4\r\nX-After: 1\r\n\r\nuser=alice&pass=x";

// ---- Fix Content-Length ----------------------------------------------------------

#[test]
fn fix_rewrites_only_the_length_and_undoes_byte_exactly() {
    let mut e = ed(POST);
    let body = POST.len() - b"user=alice&pass=x".len();
    e.set_cursor(body + 4);
    assert_eq!(e.handle(&Action::FixContentLength), EditorOutcome::Edited);
    let want =
        String::from_utf8_lossy(POST).replace("Content-Length: 4\r\n", "Content-Length: 17\r\n");
    assert_eq!(e.message().as_bytes(), want.as_bytes());
    // The caret stays on the same body byte (shifted by the longer value).
    assert_eq!(e.cursor(), body + 5);
    assert_eq!(e.message().content_length_mismatch(), None);
    // One undo step restores every byte, CRLFs included.
    assert_eq!(e.handle(&Action::Undo), EditorOutcome::Edited);
    assert_eq!(e.message().as_bytes(), POST);
    assert_eq!(e.handle(&Action::Redo), EditorOutcome::Edited);
    assert_eq!(e.message().as_bytes(), want.as_bytes());
}

#[test]
fn fix_adds_a_missing_length_with_the_heads_line_ending() {
    let mut e = ed(b"POST / HTTP/1.1\nHost: h\n\nabc");
    assert_eq!(e.handle(&Action::FixContentLength), EditorOutcome::Edited);
    assert_eq!(
        e.message().as_bytes(),
        b"POST / HTTP/1.1\nHost: h\nContent-Length: 3\n\nabc"
    );
    let mut e = ed(b"POST / HTTP/1.1\r\nHost: h\r\n\r\nabc");
    assert_eq!(e.handle(&Action::FixContentLength), EditorOutcome::Edited);
    assert_eq!(
        e.message().as_bytes(),
        b"POST / HTTP/1.1\r\nHost: h\r\nContent-Length: 3\r\n\r\nabc"
    );
}

#[test]
fn fix_keeps_a_selection_outside_the_length() {
    let mut e = ed(POST);
    let user = POST.len() - b"alice&pass=x".len();
    e.set_selection(Span::new(user, user + 5));
    e.handle(&Action::FixContentLength);
    let sel = e.selection().unwrap_or_else(|| panic!("selection kept"));
    assert_eq!(e.message().span_bytes(sel), b"alice");
}

#[test]
fn fix_is_refused_when_there_is_nothing_to_fix() {
    let mut e = ed(b"POST / HTTP/1.1\r\nContent-Length: 3\r\n\r\nabc");
    assert_eq!(
        e.handle(&Action::FixContentLength),
        EditorOutcome::Rejected(Rejection::LengthMatches)
    );
    let mut e = ed(b"POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\n");
    assert_eq!(
        e.handle(&Action::FixContentLength),
        EditorOutcome::Rejected(Rejection::TransferEncoded)
    );
    let mut e = ed(POST).with_options(EditorOptions {
        read_only: true,
        ..EditorOptions::default()
    });
    assert_eq!(
        e.handle(&Action::FixContentLength),
        EditorOutcome::Rejected(Rejection::ReadOnly)
    );
    assert_eq!(e.message().as_bytes(), POST);
    // Plain bytes are not an HTTP message: nothing to do here.
    let mut e = ed(POST).with_options(EditorOptions {
        mode: ViewMode::Text,
        ..EditorOptions::default()
    });
    assert_eq!(e.handle(&Action::FixContentLength), EditorOutcome::Ignored);
}

#[test]
fn fix_works_over_a_hex_body_without_touching_it() {
    let mut raw =
        b"POST /u HTTP/1.1\r\nContent-Type: image/png\r\nContent-Length: 1\r\n\r\n".to_vec();
    raw.extend_from_slice(b"\x89PNG\r\n\x1a\n\x00\x00\xff");
    let body = raw.len() - 11;
    let mut e = ed(&raw);
    assert_eq!(e.handle(&Action::FixContentLength), EditorOutcome::Edited);
    assert_eq!(e.message().header_value("content-length"), Some(&b"11"[..]));
    assert_eq!(e.message().body(), &raw[body..]);
}

#[test]
fn fix_never_merges_with_typing_on_either_side() {
    // QA C5: typing before and after the fix stays three separate undo
    // steps, and redo replays them in order.
    let mut e = ed(POST);
    let end = POST.len();
    e.set_cursor(end);
    for c in ['y', 'z'] {
        e.handle(&key(Key::Char(c)));
    }
    let typed = e.message().as_bytes().to_vec();
    assert_eq!(e.handle(&Action::FixContentLength), EditorOutcome::Edited);
    let fixed = e.message().as_bytes().to_vec();
    assert_eq!(e.message().header_value("content-length"), Some(&b"19"[..]));
    e.handle(&key(Key::Char('q')));
    let last = e.message().as_bytes().to_vec();
    assert!(last.ends_with(b"pass=xyzq"));
    e.handle(&Action::Undo);
    assert_eq!(e.message().as_bytes(), &fixed[..]);
    e.handle(&Action::Undo);
    assert_eq!(e.message().as_bytes(), &typed[..]);
    e.handle(&Action::Undo);
    assert_eq!(e.message().as_bytes(), POST);
    for want in [&typed, &fixed, &last] {
        e.handle(&Action::Redo);
        assert_eq!(e.message().as_bytes(), &want[..]);
    }
}

#[test]
fn fix_collapses_repeated_lengths_and_keeps_the_lines_between() {
    let raw = b"POST / HTTP/1.1\r\nContent-Length: 3\r\nX-Mid: 1\r\nContent-Length: 3\r\nX-End: 2\r\n\r\nabc";
    let mut e = ed(raw);
    // The caret inside the doomed second header lands on a byte that stays.
    let second = raw
        .windows(16)
        .rposition(|w| w == b"Content-Length: ")
        .unwrap_or_else(|| panic!("second header"));
    e.set_cursor(second + 3);
    assert_eq!(e.handle(&Action::FixContentLength), EditorOutcome::Edited);
    assert_eq!(
        e.message().as_bytes(),
        b"POST / HTTP/1.1\r\nContent-Length: 3\r\nX-Mid: 1\r\nX-End: 2\r\n\r\nabc"
    );
    assert!(e.cursor() <= e.message().len());
    assert_eq!(e.message().content_length_mismatch(), None);
    e.handle(&Action::Undo);
    assert_eq!(e.message().as_bytes(), raw);
}

#[test]
fn fix_over_a_large_binary_body_keeps_it_byte_exact() {
    let mut raw = b"PUT /blob HTTP/1.1\r\nContent-Length: 0\r\n\r\n".to_vec();
    let head = raw.len();
    raw.extend((0..4 * 1024 * 1024u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8));
    let mut e = ed(&raw);
    e.set_cursor(raw.len());
    assert_eq!(e.handle(&Action::FixContentLength), EditorOutcome::Edited);
    assert_eq!(
        e.message().header_value("content-length"),
        Some(b"4194304".as_slice())
    );
    assert_eq!(e.message().body(), &raw[head..]);
    assert_eq!(e.cursor(), e.message().len());
    e.handle(&Action::Undo);
    assert_eq!(e.message().as_bytes(), &raw[..]);
}

// ---- properties ------------------------------------------------------------------

/// One editing or motion step.
#[derive(Debug, Clone)]
enum Op {
    Type(char),
    Enter,
    Backspace,
    Delete,
    WordBackspace,
    WordDelete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    ShiftLeft,
    ShiftRight,
    ShiftDown,
    WordLeft,
    Cut,
    Paste(&'static str),
    SelectAll,
    Expand,
    FixLength,
    Undo,
    Redo,
}

fn arb_op() -> impl Strategy<Value = Op> {
    prop_oneof![
        4 => prop::sample::select(vec!['a', ' ', ':', '=', '\t', 'é', '日']).prop_map(Op::Type),
        2 => Just(Op::Enter),
        2 => Just(Op::Backspace),
        2 => Just(Op::Delete),
        1 => Just(Op::WordBackspace),
        1 => Just(Op::WordDelete),
        2 => Just(Op::Left),
        2 => Just(Op::Right),
        1 => Just(Op::Up),
        1 => Just(Op::Down),
        1 => Just(Op::Home),
        1 => Just(Op::End),
        1 => Just(Op::ShiftLeft),
        1 => Just(Op::ShiftRight),
        1 => Just(Op::ShiftDown),
        1 => Just(Op::WordLeft),
        1 => Just(Op::Cut),
        // Terminal pastes: CRLF, a lone CR (what terminals send for a
        // newline), and a CR-only multi-line paste.
        1 => prop::sample::select(vec!["a\r\nb", "\r", "x\ry\r", "\r\n\r\n"]).prop_map(Op::Paste),
        1 => Just(Op::SelectAll),
        1 => Just(Op::Expand),
        1 => Just(Op::FixLength),
        1 => Just(Op::Undo),
        1 => Just(Op::Redo),
    ]
}

/// Motion and view steps only: they must never change a byte.
fn arb_motion() -> impl Strategy<Value = Op> {
    prop_oneof![
        Just(Op::Left),
        Just(Op::Right),
        Just(Op::Up),
        Just(Op::Down),
        Just(Op::Home),
        Just(Op::End),
        Just(Op::ShiftLeft),
        Just(Op::ShiftRight),
        Just(Op::ShiftDown),
        Just(Op::WordLeft),
        Just(Op::SelectAll),
        Just(Op::Expand),
        Just(Op::Undo),
        Just(Op::Redo),
    ]
}

fn apply(e: &mut Editor, op: &Op) -> EditorOutcome {
    let a = match op {
        Op::Type(c) => key(Key::Char(*c)),
        Op::Enter => key(Key::Enter),
        Op::Backspace => key(Key::Backspace),
        Op::Delete => key(Key::Delete),
        Op::WordBackspace => chord(true, false, Key::Backspace),
        Op::WordDelete => chord(true, false, Key::Delete),
        Op::Left => key(Key::Left),
        Op::Right => key(Key::Right),
        Op::Up => key(Key::Up),
        Op::Down => key(Key::Down),
        Op::Home => key(Key::Home),
        Op::End => key(Key::End),
        Op::ShiftLeft => chord(false, true, Key::Left),
        Op::ShiftRight => chord(false, true, Key::Right),
        Op::ShiftDown => chord(false, true, Key::Down),
        Op::WordLeft => chord(true, false, Key::Left),
        Op::Cut => Action::Cut,
        Op::Paste(s) => Action::Paste((*s).to_owned()),
        Op::SelectAll => Action::SelectAll,
        Op::Expand => Action::ExpandSelection,
        Op::FixLength => Action::FixContentLength,
        Op::Undo => Action::Undo,
        Op::Redo => Action::Redo,
    };
    e.handle(&a)
}

/// A message whose every line break is CRLF: a request or response head
/// and an optional body of CRLF-separated text lines.
fn crlf_message() -> impl Strategy<Value = Vec<u8>> {
    (
        prop::bool::ANY,
        prop::collection::vec("[A-Za-z-]{1,8}: [ -~]{0,10}", 0..4),
        prop::bool::ANY,
        prop::collection::vec("[ -~]{0,12}", 0..4),
    )
        .prop_map(|(response, headers, blank, body)| {
            let mut s = if response {
                "HTTP/1.1 200 OK\r\n".to_owned()
            } else {
                "POST /a?b=c HTTP/1.1\r\n".to_owned()
            };
            for h in headers {
                s.push_str(&h);
                s.push_str("\r\n");
            }
            if blank {
                s.push_str("\r\n");
                s.push_str(&body.join("\r\n"));
            }
            s.into_bytes()
        })
}

/// Anything: CRLF, LF, mixed, lone CRs, invalid UTF-8, binary.
fn any_message() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        crlf_message(),
        Just(POST.to_vec()),
        Just(b"GET / HTTP/1.1\nA: b\n\nbody\nmore".to_vec()),
        Just(b"GET / HTTP/1.1\r\nA: b\n\r\nx\r\ry\n".to_vec()),
        prop::collection::vec(
            prop::sample::select(b"ab:\t\r\n\xc3\xa9\xff ".to_vec()),
            0..48
        ),
        prop::collection::vec(any::<u8>(), 0..48),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    /// Opening a message and moving around (motion, selection, expansion,
    /// undo with nothing to undo) never changes a byte, whatever the bytes.
    #[test]
    fn unedited_messages_round_trip_byte_exactly(
        raw in any_message(),
        ops in prop::collection::vec(arb_motion(), 0..30),
        wrap: bool,
    ) {
        let mut e = ed(&raw);
        if wrap {
            e.handle(&Action::ToggleWrap);
        }
        lay_out(&mut e, 24, 6);
        for op in &ops {
            prop_assert_ne!(apply(&mut e, op), EditorOutcome::Edited);
        }
        prop_assert_eq!(e.message().as_bytes(), &raw[..]);
    }

    /// In a message that is CRLF throughout, no edit (typing, Enter,
    /// deletes, cuts, terminal pastes, the length fix, undo, redo) ever
    /// leaves a bare LF or a lone CR; undoing everything restores the
    /// original byte for byte.
    #[test]
    fn edits_keep_crlf_messages_crlf(
        raw in crlf_message(),
        ops in prop::collection::vec(arb_op(), 0..40),
    ) {
        let mut e = ed(&raw);
        lay_out(&mut e, 30, 8);
        for op in &ops {
            apply(&mut e, op);
            let buf = e.message().as_bytes();
            prop_assert_eq!(bare_breaks(buf), 0, "after {:?}: {:?}", op, String::from_utf8_lossy(buf));
        }
        for _ in 0..200 {
            e.handle(&Action::Undo);
        }
        prop_assert_eq!(e.message().as_bytes(), &raw[..]);
    }

    /// Typing one character changes exactly one place: every byte before
    /// and after the caret is untouched, whatever the line endings.
    #[test]
    fn typing_touches_only_the_caret(
        raw in any_message(),
        at in any::<prop::sample::Index>(),
        c in prop::sample::select(vec!['x', ' ', 'é', '日', '\t']),
    ) {
        let mut e = ed(&raw);
        e.set_cursor(at.index(raw.len() + 1));
        let p = e.cursor();
        let out = e.handle(&key(Key::Char(c)));
        let mut want = raw[..p].to_vec();
        let mut b = [0u8; 4];
        want.extend_from_slice(c.encode_utf8(&mut b).as_bytes());
        want.extend_from_slice(&raw[p..]);
        match out {
            EditorOutcome::Edited => prop_assert_eq!(e.message().as_bytes(), &want[..]),
            _ => prop_assert_eq!(e.message().as_bytes(), &raw[..]),
        }
    }

    /// Enter in a CRLF head inserts exactly CRLF at the caret.
    #[test]
    fn enter_in_a_crlf_head_inserts_crlf(raw in crlf_message(), at in any::<prop::sample::Index>()) {
        let mut e = ed(&raw);
        let head = e.message().body_span().start;
        e.set_cursor(at.index(head + 1));
        let p = e.cursor();
        prop_assume!(p < head || e.message().body().is_empty());
        if e.handle(&key(Key::Enter)) == EditorOutcome::Edited {
            let mut want = raw[..p].to_vec();
            want.extend_from_slice(b"\r\n");
            want.extend_from_slice(&raw[p..]);
            prop_assert_eq!(e.message().as_bytes(), &want[..]);
        }
    }

    /// Fix Content-Length changes nothing but the `Content-Length` line(s)
    /// and undoes to the exact original.
    #[test]
    fn fix_length_is_one_exact_undo_step(raw in any_message()) {
        let mut e = ed(&raw);
        let before = e.message().clone();
        if e.handle(&Action::FixContentLength) == EditorOutcome::Edited {
            let want = before.with_updated_content_length().map_err(|x| TestCaseError::fail(format!("{x}")))?;
            prop_assert_eq!(e.message().as_bytes(), want.as_bytes());
            prop_assert_eq!(e.message().body(), before.body());
            e.handle(&Action::Undo);
        }
        prop_assert_eq!(e.message().as_bytes(), &raw[..]);
    }
}
