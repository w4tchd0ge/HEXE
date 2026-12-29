//! QA review tests for C3 (qa-engineer): byte fidelity of every edit path
//! against a reference model, terminal safety of every rendered cell
//! (hostile bodies and headers), panic fuzzing over viewports and input,
//! and a release-mode timing report for pathological input
//! (`cargo test --release -p hexe-tui qa_perf -- --ignored --nocapture`).

use std::time::{Duration, Instant};

use hexe_core::http::{Glyphs, HttpMessage, LineEnding, LineIndex, Region, Span};
use proptest::prelude::*;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use unicode_width::UnicodeWidthChar;

use super::handle::normalise_paste;
use super::highlight;
use super::*;
use crate::action::{Action, MouseAt, ScrollDir};
use crate::keymap::chord::Key;
use crate::keymap::{KeyChord, Mods};
use crate::theme::Theme;

// ---- helpers ------------------------------------------------------------------

fn mods(ctrl: bool, alt: bool, shift: bool) -> Mods {
    Mods {
        ctrl,
        alt,
        shift,
        super_: false,
    }
}

fn key_m(m: Mods, k: Key) -> Action {
    Action::Key(KeyChord::new(m, k))
}

fn key(k: Key) -> Action {
    key_m(Mods::NONE, k)
}

fn at_m(column: u16, row: u16, shift: bool) -> MouseAt {
    MouseAt {
        column,
        row,
        target: None,
        mods: mods(false, false, shift),
    }
}

fn draw(e: &mut Editor, area: Rect) -> Buffer {
    // The buffer is larger than the area so off-origin areas are exercised.
    let outer = Rect::new(0, 0, area.right().max(1), area.bottom().max(1));
    let mut buf = Buffer::empty(outer);
    let v = e.render(area, &mut buf, &Theme::dark(), true);
    if let Some(c) = v.cursor {
        assert!(v.text.contains(c), "caret {c:?} outside {:?}", v.text);
    }
    e.set_view(v);
    buf
}

fn splice(buf: &[u8], s: Span, ins: &[u8]) -> Vec<u8> {
    let mut out = buf.get(..s.start).unwrap_or_default().to_vec();
    out.extend_from_slice(ins);
    out.extend_from_slice(buf.get(s.end..).unwrap_or_default());
    out
}

fn tiles(runs: &highlight::Runs, len: usize) -> bool {
    let mut pos = 0;
    for (s, _) in runs {
        if s.start != pos || s.is_empty() {
            return false;
        }
        pos = s.end;
    }
    pos == len
}

// ---- 1. byte fidelity: reference model -----------------------------------------

#[derive(Debug, Clone)]
enum Op {
    Type(char),
    Enter,
    Backspace,
    Delete,
    WordBack,
    WordForward,
    Move { k: Key, ctrl: bool, shift: bool },
    Paste(String),
    Undo,
    Redo,
    SelectAll,
    Expand,
    Shrink,
    Click { col: u16, row: u16, shift: bool },
    Double { col: u16, row: u16 },
    Triple { col: u16, row: u16 },
    Drag { c0: u16, r0: u16, c1: u16, r1: u16 },
    SetCursor(usize),
    ApplyEdit { a: usize, b: usize, ins: Vec<u8> },
}

fn arb_paste() -> impl Strategy<Value = String> {
    let atom = proptest::sample::select(vec![
        "a", "\r", "\n", "\r\n", "日", "\u{202e}", "\x1b", "x=y&", " ", "\t", "é", "",
    ]);
    proptest::collection::vec(atom, 0..8).prop_map(|v| v.concat())
}

fn arb_op() -> impl Strategy<Value = Op> {
    let keys = proptest::sample::select(vec![
        Key::Left,
        Key::Right,
        Key::Up,
        Key::Down,
        Key::Home,
        Key::End,
        Key::PageUp,
        Key::PageDown,
    ]);
    prop_oneof![
        6 => proptest::sample::select(vec!['a', ' ', '日', '=', '\t', 'é', '😀', '\u{301}', '\u{7f}'])
            .prop_map(Op::Type),
        1 => Just(Op::Enter),
        3 => Just(Op::Backspace),
        2 => Just(Op::Delete),
        1 => Just(Op::WordBack),
        1 => Just(Op::WordForward),
        5 => (keys, any::<bool>(), any::<bool>())
            .prop_map(|(k, ctrl, shift)| Op::Move { k, ctrl, shift }),
        2 => arb_paste().prop_map(Op::Paste),
        2 => Just(Op::Undo),
        1 => Just(Op::Redo),
        1 => Just(Op::SelectAll),
        1 => Just(Op::Expand),
        1 => Just(Op::Shrink),
        1 => (0u16..40, 0u16..10, any::<bool>())
            .prop_map(|(col, row, shift)| Op::Click { col, row, shift }),
        1 => (0u16..40, 0u16..10).prop_map(|(col, row)| Op::Double { col, row }),
        1 => (0u16..40, 0u16..10).prop_map(|(col, row)| Op::Triple { col, row }),
        1 => (0u16..40, 0u16..12, 0u16..40, 0u16..12)
            .prop_map(|(c0, r0, c1, r1)| Op::Drag { c0, r0, c1, r1 }),
        1 => (0usize..400).prop_map(Op::SetCursor),
        1 => (0usize..200, 0usize..200, proptest::collection::vec(any::<u8>(), 0..4))
            .prop_map(|(a, b, ins)| Op::ApplyEdit { a, b, ins }),
    ]
}

/// What the bytes must look like after an op, computed from the state
/// before it without the editor's own edit code.
#[derive(Debug)]
enum Expect {
    /// Exactly these bytes.
    Exact(Vec<u8>),
    /// `pre` minus one display unit (a glyph, `\n` or `\r\n`) ending at
    /// (`before`) or starting at (`!before`) the caret.
    OneUnit { before: bool },
    /// `pre` minus some range ending at / starting at the caret.
    Range { before: bool },
    /// One of the byte states seen so far (undo/redo).
    Seen,
}

fn head_eol(m: &HttpMessage) -> &'static [u8] {
    m.preferred_line_ending().as_bytes()
}

fn body_eol(m: &HttpMessage) -> &'static [u8] {
    let body = m.body();
    match body.iter().position(|b| *b == b'\n') {
        Some(i) if i > 0 && body.get(i - 1) == Some(&b'\r') => LineEnding::Crlf.as_bytes(),
        Some(_) => LineEnding::Lf.as_bytes(),
        None => head_eol(m),
    }
}

fn expected(e: &Editor, op: &Op) -> Expect {
    let pre = e.message().as_bytes();
    let target = e.selection().unwrap_or(Span::empty(e.cursor()));
    let hex = e.body.hex_start;
    let blocked = |s: Span| hex.is_some_and(|h| s.start >= h || s.end > h);
    let replace = |ins: &[u8]| {
        if blocked(target) || (target.is_empty() && ins.is_empty()) {
            Expect::Exact(pre.to_vec())
        } else {
            Expect::Exact(splice(pre, target, ins))
        }
    };
    let in_head = |o: usize| e.message().region_at(o) != Region::Body;
    match op {
        Op::Type(c) => {
            let mut b = [0u8; 4];
            replace(c.encode_utf8(&mut b).as_bytes())
        }
        Op::Enter => {
            let eol = if in_head(target.start) {
                head_eol(e.message())
            } else {
                body_eol(e.message())
            };
            replace(eol)
        }
        Op::Paste(s) if s.is_empty() => Expect::Exact(pre.to_vec()),
        Op::Paste(s) => {
            let lay = e.layout();
            let line = lay.line_of(target.start);
            let at_start = lay
                .text_line(line)
                .is_some_and(|l| l.content.start == target.start);
            let bytes = normalise_paste(
                s,
                in_head(target.start),
                at_start,
                head_eol(e.message()),
                body_eol(e.message()),
            );
            replace(&bytes)
        }
        Op::Backspace | Op::Delete | Op::WordBack | Op::WordForward if !target.is_empty() => {
            replace(b"")
        }
        Op::Backspace => Expect::OneUnit { before: true },
        Op::Delete => Expect::OneUnit { before: false },
        Op::WordBack => Expect::Range { before: true },
        Op::WordForward => Expect::Range { before: false },
        Op::Undo | Op::Redo => Expect::Seen,
        Op::ApplyEdit { a, b, ins } => {
            let s = Span::new(*a.min(b), *a.max(b));
            if s.end > pre.len() {
                Expect::Exact(pre.to_vec())
            } else {
                Expect::Exact(splice(pre, s, ins))
            }
        }
        _ => Expect::Exact(pre.to_vec()),
    }
}

fn run(e: &mut Editor, op: &Op) {
    let action = match op {
        Op::Type(c) => key(Key::Char(*c)),
        Op::Enter => key(Key::Enter),
        Op::Backspace => key(Key::Backspace),
        Op::Delete => key(Key::Delete),
        Op::WordBack => key_m(mods(true, false, false), Key::Backspace),
        Op::WordForward => key_m(mods(true, false, false), Key::Delete),
        Op::Move { k, ctrl, shift } => key_m(mods(*ctrl, false, *shift), *k),
        Op::Paste(s) => Action::Paste(s.clone()),
        Op::Undo => Action::Undo,
        Op::Redo => Action::Redo,
        Op::SelectAll => Action::SelectAll,
        Op::Expand => Action::ExpandSelection,
        Op::Shrink => Action::ShrinkSelection,
        Op::Click { col, row, shift } => Action::Click(at_m(*col, *row, *shift)),
        Op::Double { col, row } => Action::DoubleClick(at_m(*col, *row, false)),
        Op::Triple { col, row } => Action::TripleClick(at_m(*col, *row, false)),
        Op::Drag { c0, r0, c1, r1 } => Action::Drag {
            from: at_m(*c0, *r0, false),
            to: at_m(*c1, *r1, false),
        },
        Op::SetCursor(o) => {
            e.set_cursor(*o);
            return;
        }
        Op::ApplyEdit { a, b, ins } => {
            let _ = e.apply_edit(Span::new(*a.min(b), *a.max(b)), ins);
            return;
        }
    };
    e.handle(&action);
}

fn check(pre: &[u8], post: &[u8], cursor_before: usize, exp: &Expect, seen: &[Vec<u8>]) -> bool {
    match exp {
        Expect::Exact(v) => post == v.as_slice(),
        Expect::Seen => seen.iter().any(|s| s.as_slice() == post),
        Expect::OneUnit { before } | Expect::Range { before } => {
            if post == pre {
                // Nothing to delete (document edge) or rejected (hex).
                return true;
            }
            let Some(n) = pre.len().checked_sub(post.len()) else {
                return false;
            };
            let removed = if *before {
                let Some(p) = cursor_before.checked_sub(n) else {
                    return false;
                };
                Span::new(p, cursor_before)
            } else {
                Span::new(cursor_before, cursor_before + n)
            };
            if removed.end > pre.len() || splice(pre, removed, b"") != post {
                return false;
            }
            if matches!(exp, Expect::Range { .. }) {
                return true;
            }
            let unit = &pre[removed.range()];
            unit == b"\n"
                || unit == b"\r\n"
                || n == 1
                || Glyphs::new(pre, removed, 0, Default::default()).count() == 1
        }
    }
}

fn arb_doc() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        Just(b"GET /a?x=1&y=2 HTTP/1.1\r\nHost: h\r\nCookie: a=b; c=d\r\n\r\n".to_vec()),
        Just(
            b"POST / HTTP/1.1\r\nContent-Type: application/json\r\n\r\n{\"k\": [1, \"v\"]}\n"
                .to_vec()
        ),
        Just(b"HTTP/1.1 200 OK\nContent-Type: text/plain\n\nline\r\nmixed\n".to_vec()),
        Just({
            let mut v =
                b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\n\r\n".to_vec();
            v.extend(0u8..=60);
            v
        }),
        proptest::collection::vec(
            proptest::sample::select(b"ab \t\r\n=&:\xc3\xa9\xe6\x97\xa5\xff\x00".to_vec()),
            0..60
        ),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    /// Every op changes exactly the bytes a reference model predicts; the
    /// caret stays on a boundary, the line index equals a rebuild, syntax
    /// runs tile the buffer, overlays stay in bounds and sorted, and an
    /// overlay not touched by an edit keeps its exact bytes.
    #[test]
    fn edits_match_reference_model(
        raw in arb_doc(),
        ops in proptest::collection::vec(arb_op(), 0..60),
        wrap: bool,
        w in 8u16..40,
    ) {
        let mut e = Editor::new(HttpMessage::detect(raw.clone()));
        if wrap {
            e.handle(&Action::ToggleWrap);
        }
        let area = Rect::new(0, 0, w, 10);
        draw(&mut e, area);
        let ov = Span::new(raw.len() / 3, raw.len() / 2);
        e.set_overlays(vec![Overlay { span: ov, kind: OverlayKind::Insertion }]);
        let mut seen = vec![raw.clone()];
        for op in &ops {
            let pre = e.message().as_bytes().to_vec();
            let cursor = e.cursor();
            let target = e.selection().unwrap_or(Span::empty(cursor));
            let ov_before: Vec<(Span, Vec<u8>)> = e
                .overlays()
                .iter()
                .map(|o| (o.span, pre[o.span.range()].to_vec()))
                .collect();
            let exp = expected(&e, op);
            run(&mut e, op);
            let post = e.message().as_bytes().to_vec();
            prop_assert!(
                check(&pre, &post, cursor, &exp, &seen),
                "op {:?}: expected {:?}\npre  {:?}\npost {:?}",
                op, exp, String::from_utf8_lossy(&pre), String::from_utf8_lossy(&post)
            );
            // Invariants.
            prop_assert!(e.cursor() <= post.len());
            if e.body.hex_start.is_none_or(|h| e.cursor() < h) {
                prop_assert_eq!(e.lines.snap(&post, e.cursor()), e.cursor());
            }
            if let Some(s) = e.selection() {
                prop_assert!(s.end <= post.len());
            }
            prop_assert_eq!(&e.lines, &LineIndex::new(&post));
            prop_assert!(tiles(&e.runs, post.len()), "runs do not tile");
            for w2 in e.overlays().windows(2) {
                prop_assert!(w2[0].span.start <= w2[1].span.start);
            }
            for o in e.overlays() {
                prop_assert!(o.span.end <= post.len());
            }
            // An exact single-span edit strictly away from an overlay leaves
            // the overlay's bytes alone.
            if let (Expect::Exact(_), Op::Type(_) | Op::Paste(_) | Op::Enter) = (&exp, op) {
                if post != pre {
                    for (span, bytes) in &ov_before {
                        let away = target.end < span.start || target.start > span.end;
                        if away {
                            let now = e.overlays().iter().find(|o| o.span.len() == span.len());
                            let now = now.map(|o| post[o.span.range()].to_vec());
                            prop_assert_eq!(now.as_ref(), Some(bytes), "overlay moved");
                        }
                    }
                }
            }
            if !seen.contains(&post) {
                seen.push(post);
            }
            draw(&mut e, area);
        }
        // Undo everything: the original bytes, exactly.
        for _ in 0..400 {
            e.handle(&Action::Undo);
        }
        prop_assert_eq!(e.message().as_bytes(), &raw[..]);
    }
}

/// Regression (proptest seed `cc 567a17b4…`): a drag with no `DragEnd`,
/// typing over its selection, then another drag from the same cell reused
/// the drag's pre-edit anchor offset, leaving the selection past the end.
#[test]
fn drag_after_edit_does_not_reuse_stale_anchor() {
    let raw = b"GET /a?x=1&y=2 HTTP/1.1\r\nHost: h\r\nCookie: a=b; c=d\r\n\r\n";
    let mut e = Editor::new(HttpMessage::detect(raw.to_vec()));
    let area = Rect::new(0, 0, 18, 10);
    draw(&mut e, area);
    let ov = Span::new(raw.len() / 3, raw.len() / 2);
    e.set_overlays(vec![Overlay {
        span: ov,
        kind: OverlayKind::Insertion,
    }]);
    let drag = Op::Drag {
        c0: 17,
        r0: 3,
        c1: 0,
        r1: 0,
    };
    for op in [drag.clone(), Op::Type('a'), Op::Type('a'), drag] {
        run(&mut e, &op);
        let len = e.message().len();
        assert!(e.cursor() <= len, "{op:?}: cursor past end");
        if let Some(s) = e.selection() {
            assert!(s.end <= len, "{op:?}: selection {s:?} past end {len}");
        }
        for o in e.overlays() {
            assert!(o.span.end <= len, "{op:?}: overlay past end");
        }
        draw(&mut e, area);
    }
    // The second drag starts from what is under (17, 3) now, not the
    // offset that was there before the edit.
    let under = e.offset_at_cell(17, 3, false);
    assert_eq!(e.selection().map(|s| s.end), under);
    for _ in 0..10 {
        e.handle(&Action::Undo);
    }
    assert_eq!(e.message().as_bytes(), &raw[..]);
}

#[test]
fn undo_redo_with_selection_replacement_and_paste() {
    let raw = b"GET /a HTTP/1.1\r\nHost: example\r\n\r\n";
    let mut e = Editor::new(HttpMessage::detect(raw.to_vec()));
    let host = 23;
    e.set_selection(Span::new(host, host + 7));
    e.handle(&key(Key::Char('Z')));
    e.handle(&key(Key::Char('Z')));
    assert_eq!(
        e.message().as_bytes(),
        b"GET /a HTTP/1.1\r\nHost: ZZ\r\n\r\n"
    );
    // Paste over a selection: one record, never merged with typing.
    e.set_selection(Span::new(host, host + 2));
    e.handle(&Action::Paste("p\nq".into()));
    assert_eq!(
        e.message().as_bytes(),
        b"GET /a HTTP/1.1\r\nHost: p\r\nq\r\n\r\n"
    );
    e.handle(&Action::Undo);
    assert_eq!(
        e.message().as_bytes(),
        b"GET /a HTTP/1.1\r\nHost: ZZ\r\n\r\n"
    );
    assert_eq!(e.selection(), Some(Span::new(host, host + 2)));
    e.handle(&Action::Undo);
    assert_eq!(e.message().as_bytes(), &raw[..]);
    assert_eq!(e.selection(), Some(Span::new(host, host + 7)));
    e.handle(&Action::Redo);
    e.handle(&Action::Redo);
    assert_eq!(
        e.message().as_bytes(),
        b"GET /a HTTP/1.1\r\nHost: p\r\nq\r\n\r\n"
    );
    // A new edit after undo drops the redo stack.
    e.handle(&Action::Undo);
    e.handle(&key(Key::Char('!')));
    let now = e.message().as_bytes().to_vec();
    e.handle(&Action::Redo);
    assert_eq!(e.message().as_bytes(), &now[..]);
}

/// QA K6: `InsertText` is byte-exact (no paste normalisation of line
/// endings or controls), replaces the selection, never merges with the
/// typing around it (one undo step each way) and is refused like typing
/// in read-only editors and hex bodies.
#[test]
fn qa_insert_text_is_byte_exact_and_one_undo_step() {
    let raw = b"GET /a HTTP/1.1\r\nHost: example\r\n\r\n";
    let host = 23;
    let mut e = Editor::new(HttpMessage::detect(raw.to_vec()));
    e.set_cursor(host);
    e.handle(&key(Key::Char('x')));
    let payload = "a\nb\r\nc.oast.test";
    assert_eq!(
        e.handle(&Action::InsertText(payload.into())),
        EditorOutcome::Edited
    );
    e.handle(&key(Key::Char('y')));
    assert_eq!(
        e.message().as_bytes(),
        b"GET /a HTTP/1.1\r\nHost: xa\nb\r\nc.oast.testyexample\r\n\r\n"
    );
    e.handle(&Action::Undo);
    e.handle(&Action::Undo);
    assert_eq!(
        e.message().as_bytes(),
        b"GET /a HTTP/1.1\r\nHost: xexample\r\n\r\n",
        "the insert is its own step, apart from the typing before and after"
    );
    e.handle(&Action::Redo);
    assert_eq!(e.cursor(), host + 1 + payload.len());
    // Over a selection.
    let mut e = Editor::new(HttpMessage::detect(raw.to_vec()));
    e.set_selection(Span::new(host, host + 7));
    assert_eq!(e.insert_refusal(), None);
    e.handle(&Action::InsertText("p.oast.test".into()));
    assert_eq!(
        e.message().as_bytes(),
        b"GET /a HTTP/1.1\r\nHost: p.oast.test\r\n\r\n"
    );
    assert_eq!(e.selection(), None);
    e.handle(&Action::Undo);
    assert_eq!(e.message().as_bytes(), &raw[..]);
    assert_eq!(e.selection(), Some(Span::new(host, host + 7)));
    // Read-only: refused, untouched.
    let mut ro = Editor::new(HttpMessage::detect(raw.to_vec())).with_options(EditorOptions {
        read_only: true,
        ..EditorOptions::default()
    });
    assert_eq!(ro.insert_refusal(), Some(Rejection::ReadOnly));
    assert_eq!(
        ro.handle(&Action::InsertText("x".into())),
        EditorOutcome::Rejected(Rejection::ReadOnly)
    );
    assert_eq!(ro.message().as_bytes(), &raw[..]);
}

#[test]
fn history_stores_deltas_not_copies() {
    // 2 MiB body; 500 keystrokes must not hold 500 copies of the buffer.
    let mut raw = b"POST / HTTP/1.1\r\nContent-Type: text/plain\r\n\r\n".to_vec();
    raw.extend(std::iter::repeat_n(b'a', 2 * 1024 * 1024));
    let mut e = Editor::new(HttpMessage::detect(raw));
    e.set_cursor(40);
    for i in 0..500 {
        let c = if i % 7 == 0 { ' ' } else { 'x' };
        e.handle(&key(Key::Char(c)));
    }
    let held: usize = e.history.held_bytes();
    assert!(held < 4096, "history holds {held} bytes for 500 keystrokes");
}

// ---- 2. terminal safety -------------------------------------------------------

/// True for characters that must never reach a terminal cell raw: C0, DEL,
/// C1, bidi/format and zero-width characters, and anything without a
/// positive terminal width (combining marks, joiners, variation selectors).
fn unsafe_char(c: char) -> bool {
    let u = u32::from(c);
    u < 0x20
        || (0x7f..=0x9f).contains(&u)
        || matches!(
            u,
            0x00ad
                | 0x061c
                | 0x180e
                | 0x200b..=0x200f
                | 0x2028..=0x202e
                | 0x2060..=0x206f
                | 0xfe00..=0xfe0f
                | 0xfeff
                | 0xfff9..=0xfffb
                | 0xe0000..=0xe0fff
        )
        || c.width().unwrap_or(0) == 0
}

fn assert_cells_safe(buf: &Buffer, ctx: &str) {
    for (i, cell) in buf.content.iter().enumerate() {
        let sym = cell.symbol();
        assert!(
            sym.chars().count() <= 1,
            "{ctx}: cell {i} holds a multi-char grapheme {sym:?}"
        );
        if let Some(c) = sym.chars().find(|c| unsafe_char(*c)) {
            panic!("{ctx}: cell {i} holds unsafe char U+{:04X}", u32::from(c));
        }
    }
}

const HOSTILE: &[&[u8]] = &[
    b"\x1b[2J\x1b[31mred",
    b"\x1b]8;;https://evil.example/\x07click\x1b]8;;\x07",
    b"\x1b]52;c;ZXZpbA==\x07",
    b"\x1bP+q\x1b\\",
    "\u{9b}31m\u{9d}0;title\u{9c}".as_bytes(),
    b"\x9b\x9d\x90\x8d",
    "user\u{202e}gnp.exe\u{202c}".as_bytes(),
    "\u{2066}\u{2067}\u{2068}\u{2069}\u{200e}\u{200f}\u{061c}".as_bytes(),
    "a\u{200b}b\u{200d}c\u{2060}d\u{feff}e\u{00ad}".as_bytes(),
    "\u{2028}\u{2029}\u{85}".as_bytes(),
    "\u{e0041}\u{e007f}\u{fe0f}\u{fff9}".as_bytes(),
    b"\x07\x08\x7f\x00\r",
    "日本語😀😀😀".as_bytes(),
    "👍🏽🇩🇪".as_bytes(),
];

fn combining_run(n: usize) -> Vec<u8> {
    let mut v = b"Z".to_vec();
    for _ in 0..n {
        v.extend_from_slice("\u{301}\u{36f}".as_bytes());
    }
    v
}

fn hostile_message(parts: &[usize], filler: usize) -> Vec<u8> {
    let mut m = b"HTTP/1.1 200 \x1b]0;pwned\x07OK\r\n".to_vec();
    m.extend_from_slice(b"Content-Type: text/plain; charset=\"x\x1b[2Ju\xe2\x80\xaeft");
    m.extend(combining_run(40));
    m.extend_from_slice(b"\"\r\nContent-Encoding: \x1b]52;c;QQ==\x07, z\xcc\x81\xcc\x81\r\n");
    m.extend_from_slice(b"X-\x1b[5m: v\xc2\x9b\r\n\r\n");
    for (i, p) in parts.iter().enumerate() {
        m.extend_from_slice(HOSTILE[p % HOSTILE.len()]);
        m.extend(std::iter::repeat_n(b'w', filler % 23));
        if i % 3 == 2 {
            m.extend_from_slice(b"\n");
        }
    }
    m.extend(combining_run(3000));
    m
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    /// No control, C1, bidi, zero-width or combining character ever lands
    /// in a rendered cell, whatever the body, headers, width, wrap mode or
    /// horizontal scroll; every cell holds at most one character.
    #[test]
    fn hostile_bytes_never_reach_the_terminal(
        parts in proptest::collection::vec(0usize..64, 1..30),
        filler in 0usize..64,
        w in 1u16..100,
        h in 1u16..20,
        wrap: bool,
        scroll_right in 0u8..40,
    ) {
        let raw = hostile_message(&parts, filler);
        let mut e = Editor::new(HttpMessage::detect(raw));
        if wrap {
            e.handle(&Action::ToggleWrap);
        }
        let area = Rect::new(2, 1, w, h);
        let ctx = format!("w={w} h={h} wrap={wrap}");
        assert_cells_safe(&draw(&mut e, area), &ctx);
        for _ in 0..scroll_right {
            e.handle(&Action::Scroll { at: at_m(3, 2, true), dir: ScrollDir::Down });
        }
        assert_cells_safe(&draw(&mut e, area), &ctx);
        e.handle(&key_m(mods(true, false, false), Key::End));
        assert_cells_safe(&draw(&mut e, area), &ctx);
        e.handle(&Action::SelectAll);
        assert_cells_safe(&draw(&mut e, area), &ctx);
    }
}

#[test]
fn hostile_headers_are_escaped_in_the_status_row() {
    let raw = hostile_message(&[0, 4, 6, 8], 3);
    let mut e = Editor::new(HttpMessage::detect(raw));
    let st = e.status();
    for s in [st.encoding(), st.hint.clone().unwrap_or_default()] {
        assert!(!s.chars().any(unsafe_char), "unsafe status text {s:?}");
    }
    assert!(st.encoding().contains("\\x1b") || st.encoding().contains("\\u{1b}"));
    let buf = draw(&mut e, Rect::new(0, 0, 200, 6));
    assert_cells_safe(&buf, "status");
}

#[test]
fn wide_chars_at_the_right_edge_never_overflow() {
    let raw = "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\nab日本語😀x\n日日日日日\n"
        .as_bytes()
        .to_vec();
    for wrap in [false, true] {
        for w in 1u16..16 {
            let mut e = Editor::new(HttpMessage::detect(raw.clone())).with_options(EditorOptions {
                line_numbers: false,
                wrap,
                show_status: false,
                ..EditorOptions::default()
            });
            // One column of slack to the right, which must stay untouched.
            let outer = Rect::new(0, 0, w + 1, 8);
            let mut buf = Buffer::empty(outer);
            for y in 0..8 {
                buf[(w, y)].set_symbol("#");
            }
            let v = e.render(Rect::new(0, 0, w, 8), &mut buf, &Theme::dark(), true);
            e.set_view(v);
            for y in 0..8 {
                assert_eq!(buf[(w, y)].symbol(), "#", "w={w} wrap={wrap} row {y}");
            }
            assert_cells_safe(&buf, "wide");
        }
    }
}

// ---- 3. panics ------------------------------------------------------------------

#[derive(Debug, Clone)]
enum Fz {
    Act(u8),
    Mouse {
        kind: u8,
        col: u16,
        row: u16,
    },
    Cursor(usize),
    Select(usize, usize),
    Overlay(usize, usize),
    Edit(usize, usize, Vec<u8>),
    Opts {
        wrap: bool,
        nums: bool,
        tab: usize,
        status: bool,
        ro: bool,
    },
}

fn arb_fz() -> impl Strategy<Value = Fz> {
    let coord = prop_oneof![0u16..80, Just(u16::MAX), Just(u16::MAX - 1)];
    prop_oneof![
        8 => any::<u8>().prop_map(Fz::Act),
        3 => (0u8..7, coord.clone(), coord).prop_map(|(kind, col, row)| Fz::Mouse { kind, col, row }),
        1 => prop_oneof![any::<usize>(), 0usize..600].prop_map(Fz::Cursor),
        1 => (0usize..600, prop_oneof![any::<usize>(), 0usize..600]).prop_map(|(a, b)| Fz::Select(a, b)),
        1 => (0usize..600, prop_oneof![any::<usize>(), 0usize..600]).prop_map(|(a, b)| Fz::Overlay(a, b)),
        1 => (0usize..600, 0usize..600, proptest::collection::vec(any::<u8>(), 0..6))
            .prop_map(|(a, b, v)| Fz::Edit(a, b, v)),
        1 => (any::<bool>(), any::<bool>(), prop_oneof![0usize..20, Just(usize::MAX)], any::<bool>(), any::<bool>())
            .prop_map(|(wrap, nums, tab, status, ro)| Fz::Opts { wrap, nums, tab, status, ro }),
    ]
}

fn fz_action(n: u8) -> Action {
    let keys = [
        Key::Left,
        Key::Right,
        Key::Up,
        Key::Down,
        Key::Home,
        Key::End,
        Key::PageUp,
        Key::PageDown,
        Key::Backspace,
        Key::Delete,
        Key::Enter,
        Key::Char('a'),
        Key::Char('日'),
        Key::Char('\u{0}'),
        Key::Char('\u{1b}'),
        Key::Char('\r'),
    ];
    let m = mods(n & 0x10 != 0, n & 0x20 != 0, n & 0x40 != 0);
    match n % 24 {
        i @ 0..=15 => key_m(m, keys[usize::from(i)]),
        16 => Action::Undo,
        17 => Action::Redo,
        18 => Action::ExpandSelection,
        19 => Action::ShrinkSelection,
        20 => Action::SelectAll,
        21 => Action::ToggleWrap,
        22 => Action::ToggleLineNumbers,
        _ => Action::Paste(String::from_utf8_lossy(&[n, b'\r', n ^ 0x80, b'\n']).into_owned()),
    }
}

fn fz_mouse(kind: u8, col: u16, row: u16) -> Action {
    let a = at_m(col, row, kind & 1 == 0);
    match kind {
        0 => Action::Click(a),
        1 => Action::DoubleClick(a),
        2 => Action::TripleClick(a),
        3 => Action::Drag {
            from: at_m(1, 1, false),
            to: a,
        },
        4 => Action::DragEnd {
            from: at_m(1, 1, false),
            to: a,
        },
        5 => Action::Scroll {
            at: a,
            dir: ScrollDir::Down,
        },
        _ => Action::Scroll {
            at: a,
            dir: ScrollDir::Left,
        },
    }
}

fn arb_bytes() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        proptest::collection::vec(any::<u8>(), 0..300),
        (
            proptest::collection::vec(any::<u8>(), 0..200),
            any::<bool>()
        )
            .prop_map(|(b, bin)| {
                let ct: &[u8] = if bin {
                    b"application/octet-stream"
                } else {
                    b"application/json"
                };
                let mut v = b"HTTP/1.1 200 OK\r\nContent-Type: ".to_vec();
                v.extend_from_slice(ct);
                v.extend_from_slice(b"\r\n\r\n");
                v.extend(b);
                v
            }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(192))]

    /// Arbitrary bytes × any viewport (including zero-sized and off-origin)
    /// × any option combination × any action or mouse cell: no panic.
    #[test]
    fn handle_and_render_never_panic(
        raw in arb_bytes(),
        steps in proptest::collection::vec(arb_fz(), 0..40),
        x in 0u16..5,
        y in 0u16..5,
        w in prop_oneof![0u16..3, 0u16..120],
        h in prop_oneof![0u16..3, 0u16..40],
    ) {
        let mut e = Editor::new(HttpMessage::detect(raw));
        let area = Rect::new(x, y, w, h);
        draw(&mut e, area);
        for s in &steps {
            match s {
                Fz::Act(n) => {
                    e.handle(&fz_action(*n));
                }
                Fz::Mouse { kind, col, row } => {
                    e.handle(&fz_mouse(*kind, *col, *row));
                }
                Fz::Cursor(o) => e.set_cursor(*o),
                Fz::Select(a, b) => e.set_selection(Span::new(*a, *b)),
                Fz::Overlay(a, b) => e.set_overlays(vec![
                    Overlay { span: Span::new(*a, *b), kind: OverlayKind::Match },
                    Overlay { span: Span::new(*b, *a), kind: OverlayKind::Insertion },
                ]),
                Fz::Edit(a, b, v) => {
                    let _ = e.apply_edit(Span::new(*a, *b), v);
                }
                Fz::Opts { wrap, nums, tab, status, ro } => e.set_options(EditorOptions {
                    wrap: *wrap,
                    line_numbers: *nums,
                    tab_width: *tab,
                    show_status: *status,
                    read_only: *ro,
                    modal: true,
                    scroll_lines: 3,
                    mode: super::ViewMode::Http,
                    mark_empty_points: true,
                    private: false,
                    pretty: *nums != *wrap,
                    plain_breaks: false,
                }),
            }
            let _ = e.status();
            draw(&mut e, area);
            prop_assert!(e.cursor() <= e.message().len());
        }
    }
}

// ---- 7. hex view ------------------------------------------------------------------

#[test]
fn hex_view_offsets_alignment_and_rejection() {
    let mut raw = b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\n\r\n".to_vec();
    let h = raw.len();
    raw.extend(0u8..=40);
    let mut e = Editor::new(HttpMessage::detect(raw)).with_options(EditorOptions {
        line_numbers: false,
        show_status: true,
        ..EditorOptions::default()
    });
    let area = Rect::new(0, 0, 80, 8);
    let buf = draw(&mut e, area);
    let row = |y: u16| -> String { (0..80).map(|x| buf[(x, y)].symbol()).collect::<String>() };
    // Rows 0-2 are text (status line, header, blank); hex starts at row 3.
    let r0 = row(3);
    let r1 = row(4);
    let r2 = row(5);
    assert!(
        r0.starts_with("00000000  00 01 02 03 04 05 06 07  08 09"),
        "{r0}"
    );
    assert!(r1.starts_with("00000010  10 11"), "{r1}");
    assert!(
        r2.starts_with("00000020  20 21 22 23 24 25 26 27  28 "),
        "{r2}"
    );
    // The ascii column lines up on every row, including the short last one.
    for r in [&r0, &r1, &r2] {
        assert_eq!(r.find('|'), Some(59), "{r}");
    }
    assert_eq!(&r2[60..69], " !\"#$%&'(");
    assert_eq!(r2.get(68..70), Some("(|"));
    // Edits into the hex body are refused with a clear reason.
    e.set_cursor(h + 3);
    for a in [
        key(Key::Char('x')),
        key(Key::Backspace),
        key(Key::Delete),
        Action::Paste("zz".into()),
        key(Key::Enter),
    ] {
        assert_eq!(
            e.handle(&a),
            EditorOutcome::Rejected(Rejection::BinaryBody),
            "{a:?}"
        );
    }
    assert_eq!(Rejection::BinaryBody.message(), "The hex view is read-only");
    // A selection that straddles the head/body boundary is refused too.
    e.set_selection(Span::new(h - 4, h + 2));
    assert_eq!(
        e.handle(&key(Key::Char('x'))),
        EditorOutcome::Rejected(Rejection::BinaryBody)
    );
    // The status names the byte column in the hex row.
    e.set_cursor(h + 18);
    assert_eq!((e.status().line, e.status().col), (5, 3));
}

// ---- 8. mouse -----------------------------------------------------------------------

#[test]
fn click_maps_wide_chars_and_wrap_rows() {
    let raw = "HTTP/1.1 200 OK\r\n\r\n日本x日本y\n".as_bytes().to_vec();
    let body = raw.len() - "日本x日本y\n".len();
    let mut e = Editor::new(HttpMessage::detect(raw)).with_options(EditorOptions {
        line_numbers: false,
        wrap: true,
        show_status: false,
        ..EditorOptions::default()
    });
    // Width 4: the status line takes rows 0-3, the blank line row 4, and
    // the body "日本" | "x日" | "本y" rows 5-7 (日 would overflow after x).
    draw(&mut e, Rect::new(0, 0, 4, 10));
    let click = |e: &mut Editor, c: u16, r: u16| {
        e.handle(&Action::Click(at_m(c, r, false)));
        e.cursor()
    };
    // Both cells of a wide character map to its start.
    assert_eq!(click(&mut e, 0, 5), body);
    assert_eq!(click(&mut e, 1, 5), body);
    assert_eq!(click(&mut e, 2, 5), body + 3);
    assert_eq!(click(&mut e, 3, 5), body + 3);
    assert_eq!(click(&mut e, 0, 6), body + 6);
    assert_eq!(click(&mut e, 1, 6), body + 7);
    assert_eq!(click(&mut e, 2, 6), body + 7);
    // Past the end of a non-last wrapped row: its last glyph, same row.
    assert_eq!(click(&mut e, 3, 6), body + 7);
    assert_eq!(click(&mut e, 0, 7), body + 10);
    assert_eq!(click(&mut e, 2, 7), body + 13);
    // Past the end of the last row: the line's content end.
    assert_eq!(click(&mut e, 3, 7), body + 14);
}

#[test]
fn drag_below_the_view_auto_scrolls_and_extends() {
    let mut raw = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\n".to_vec();
    for i in 0..100 {
        raw.extend_from_slice(format!("line {i}\n").as_bytes());
    }
    let mut e = Editor::new(HttpMessage::detect(raw));
    let area = Rect::new(0, 0, 40, 10);
    draw(&mut e, area);
    let from = at_m(6, 0, false);
    let mut last = 0;
    for _ in 0..20 {
        e.handle(&Action::Drag {
            from: from.clone(),
            to: at_m(10, 30, false),
        });
        draw(&mut e, area);
        let sel = e.selection().expect("selection while dragging");
        assert_eq!(sel.start, 2);
        assert!(sel.end > last, "drag stalled at {last}");
        last = sel.end;
    }
    e.handle(&Action::DragEnd {
        from,
        to: at_m(10, 30, false),
    });
    assert!(e.drag.is_none());
}

#[test]
fn double_click_selects_spec_tokens() {
    let raw =
        b"GET /api/users?id=42&name=bob HTTP/1.1\r\nCookie: sess=abc.def; t=1\r\nX-H: some value\r\n\r\n";
    let mut e = Editor::new(HttpMessage::detect(raw.to_vec())).with_options(EditorOptions {
        line_numbers: false,
        ..EditorOptions::default()
    });
    draw(&mut e, Rect::new(0, 0, 80, 10));
    let sel = |e: &mut Editor, c: u16, r: u16| {
        e.handle(&Action::DoubleClick(at_m(c, r, false)));
        e.selected_bytes().to_vec()
    };
    assert_eq!(sel(&mut e, 6, 0), b"api"); // path segment
    assert_eq!(sel(&mut e, 15, 0), b"id"); // param name
    assert_eq!(sel(&mut e, 18, 0), b"42"); // param value
    assert_eq!(sel(&mut e, 14, 1), b"abc.def"); // cookie value, whole
    assert_eq!(sel(&mut e, 10, 1), b"sess"); // cookie name
    assert_eq!(sel(&mut e, 8, 2), b"some value"); // header value, whole
    e.handle(&Action::TripleClick(at_m(8, 2, false)));
    assert!(e.selected_bytes().starts_with(b"X-H: some value"));
}

// ---- 4. performance (release report) -----------------------------------------------

fn time<T>(f: impl FnOnce() -> T) -> (T, Duration) {
    let t = Instant::now();
    let v = f();
    (v, t.elapsed())
}

fn frame(e: &mut Editor) -> Duration {
    time(|| draw(e, Rect::new(0, 0, 120, 40))).1
}

fn keystrokes(e: &mut Editor, n: usize) -> Duration {
    let mut worst = Duration::ZERO;
    for i in 0..n {
        let c = if i % 5 == 4 { ' ' } else { 'q' };
        let d = time(|| e.handle(&key(Key::Char(c)))).1 + frame(e);
        worst = worst.max(d);
    }
    worst
}

/// UI-thread cost of a deferred re-highlight: the worst `tick` while the
/// background job is started, polled and installed. Waiting for the job
/// itself is not UI time and is not counted.
fn restyle(e: &mut Editor) -> Duration {
    if e.stale_since.is_none() {
        return Duration::ZERO;
    }
    e.stale_since = Some(Instant::now() - RESTYLE_AFTER);
    settle(e)
}

/// Ticks until the highlight is no longer pending; returns the worst tick.
fn settle(e: &mut Editor) -> Duration {
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut worst = Duration::ZERO;
    while e.highlight_pending() && Instant::now() < deadline {
        worst = worst.max(time(|| e.tick()).1);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(!e.highlight_pending(), "highlight never arrived");
    worst
}

/// Worst UI-thread time per category for one pathological message.
#[derive(Debug, Default)]
struct Timings {
    open: Duration,
    first: Duration,
    resize: Duration,
    frame: Duration,
    key: Duration,
    restyle: Duration,
    undo: Duration,
    /// A click and a shift-drag in the middle of the view (mouse mapping).
    click: Duration,
    /// Wall time until the background highlight of the opened message
    /// arrived (not UI time; informational).
    ready: Duration,
}

fn report(name: &str, raw: Vec<u8>, at: usize, wrap: bool) -> Timings {
    let mut t = Timings::default();
    let opened = Instant::now();
    let (mut e, open) = time(|| Editor::new(HttpMessage::detect(raw)));
    t.open = open;
    if wrap {
        e.handle(&Action::ToggleWrap);
    }
    // The first frame at a size the editor has not seen (the host renders
    // before it can call set_view), then a resize to another width.
    t.first = frame(&mut e);
    t.resize = time(|| draw(&mut e, Rect::new(0, 0, 97, 40))).1;
    frame(&mut e);
    // Let the background highlight of the opened body land (the ticks
    // polling it count as restyle time).
    t.restyle = settle(&mut e);
    t.ready = opened.elapsed();
    for _ in 0..30 {
        let d = time(|| e.handle(&key(Key::PageDown))).1 + frame(&mut e);
        t.frame = t.frame.max(d);
    }
    let d = time(|| e.handle(&key_m(mods(true, false, false), Key::End))).1 + frame(&mut e);
    t.frame = t.frame.max(d);
    let d = time(|| e.handle(&key(Key::End))).1 + frame(&mut e);
    t.frame = t.frame.max(d);
    e.set_cursor(at);
    t.key = keystrokes(&mut e, 20);
    // Token-aware selection while the re-highlight is pending (the body's
    // tokens are cold): double-click and expand-selection at the caret.
    for action in [
        Action::DoubleClick(at_m(30, 10, false)),
        Action::ExpandSelection,
        Action::ExpandSelection,
    ] {
        let d = time(|| e.handle(&action)).1 + frame(&mut e);
        t.click = t.click.max(d);
    }
    e.set_cursor(at);
    t.restyle = t.restyle.max(restyle(&mut e));
    t.undo = time(|| e.handle(&Action::Undo)).1 + frame(&mut e);
    // Mouse mapping deep inside the long line / document.
    let from = at_m(60, 20, false);
    for action in [
        Action::Click(from.clone()),
        Action::Drag {
            from: from.clone(),
            to: at_m(100, 30, false),
        },
        Action::DragEnd {
            from,
            to: at_m(110, 35, false),
        },
        Action::DoubleClick(at_m(30, 10, false)),
    ] {
        let d = time(|| e.handle(&action)).1 + frame(&mut e);
        t.click = t.click.max(d);
    }
    eprintln!(
        "{name:<34} open {:>9.2?} | first {:>9.2?} | resize {:>9.2?} | frame {:>9.2?} \
         | key {:>9.2?} | restyle {:>9.2?} | undo {:>9.2?} | mouse {:>9.2?} | (bg ready {:>9.2?})",
        t.open, t.first, t.resize, t.frame, t.key, t.restyle, t.undo, t.click, t.ready
    );
    t
}

/// Prints worst-case timings for pathological input. Ignored by default
/// (debug timings are meaningless); run it in release.
#[test]
#[ignore = "timing report; run with --release -- --ignored --nocapture"]
fn qa_perf_report() {
    // As in the app: the UI runs inside a multi-threaded tokio runtime, so
    // large bodies are highlighted on its blocking pool.
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .build()
        .expect("runtime");
    let _rt = rt.enter();
    const MIB2: usize = 2 * 1024 * 1024;
    let head = |ct: &str| format!("HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\n\r\n").into_bytes();
    let mut rows = Vec::new();

    let mut one_line = head("text/plain");
    let hl = one_line.len();
    one_line.extend(std::iter::repeat_n(b'a', MIB2));
    rows.push(report(
        "2 MiB single line, wrap off",
        one_line.clone(),
        hl + MIB2 / 2,
        false,
    ));
    rows.push(report(
        "2 MiB single line, wrap on",
        one_line,
        hl + MIB2 / 2,
        true,
    ));

    let mut short = head("text/plain");
    for _ in 0..1_000_000 {
        short.extend_from_slice(b"a\n");
    }
    rows.push(report("1M short lines", short.clone(), hl + 1000, false));
    rows.push(report("1M short lines, wrap on", short, hl + 1000, true));

    let mut esc = head("text/plain");
    esc.extend(std::iter::repeat_n(0x01u8, MIB2));
    rows.push(report("2 MiB of \\x01 (escapes)", esc, hl + 1000, false));

    let mut deep = head("application/json");
    let hj = deep.len();
    deep.extend(std::iter::repeat_n(b'[', MIB2 / 2));
    deep.extend(std::iter::repeat_n(b']', MIB2 / 2));
    rows.push(report("deep JSON 1M nesting", deep, hj + 10, false));

    let mut json = head("application/json");
    json.extend_from_slice(b"[\n");
    while json.len() < MIB2 {
        json.extend_from_slice(b"  {\"id\": 1, \"name\": \"user\", \"tags\": [\"a\", \"b\"]},\n");
    }
    json.extend_from_slice(b"  {}\n]\n");
    let jl = json.len();
    rows.push(report(
        "2 MiB JSON, typing in body",
        json.clone(),
        jl - 20,
        false,
    ));
    rows.push(report("2 MiB JSON, typing in head", json, 5, false));

    let mut small = head("application/json");
    small.extend_from_slice(b"[\n");
    while small.len() < LIVE_HIGHLIGHT_BYTES - 64 {
        small.extend_from_slice(b"  {\"id\": 1, \"name\": \"user\"},\n");
    }
    small.extend_from_slice(b"  {}\n]\n");
    let sl = small.len();
    rows.push(report(
        "255 KiB JSON (live re-highlight)",
        small,
        sl - 20,
        false,
    ));

    // Hex views (read-only; typing is rejected, so "key" is the rejection).
    let mut bin = head("application/octet-stream");
    let hb = bin.len();
    bin.extend((0..MIB2).map(|i| (i % 251) as u8));
    rows.push(report("2 MiB binary (hex view)", bin, hb + MIB2 / 2, false));
    let mut gz =
        b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Encoding: gzip\r\n\r\n".to_vec();
    let hg = gz.len();
    gz.extend((0..MIB2).map(|i| (i * 7 % 256) as u8));
    rows.push(report("2 MiB gzip body (hex view)", gz, hg + 1000, true));

    // Budget: nothing on the UI thread may take more than ~50 ms.
    if !cfg!(debug_assertions) {
        let budget = Duration::from_millis(50);
        for t in rows {
            for (what, d) in [
                ("open", t.open),
                ("first frame", t.first),
                ("resize frame", t.resize),
                ("frame", t.frame),
                ("keystroke", t.key),
                ("restyle", t.restyle),
                ("undo", t.undo),
                ("mouse", t.click),
            ] {
                assert!(d < budget, "{what} {d:?} over {budget:?}");
            }
        }
    }
}

#[test]
fn deep_json_and_escape_bodies_render_without_overflow() {
    // Debug-friendly smoke version of the perf cases: no stack overflow on
    // deep nesting, and an all-escape line maps clicks correctly.
    let mut deep = b"POST / HTTP/1.1\r\nContent-Type: application/json\r\n\r\n".to_vec();
    deep.extend(std::iter::repeat_n(b'[', 200_000));
    deep.extend(std::iter::repeat_n(b']', 200_000));
    let mut e = Editor::new(HttpMessage::detect(deep));
    draw(&mut e, Rect::new(0, 0, 80, 20));
    e.handle(&key_m(mods(true, false, false), Key::End));
    draw(&mut e, Rect::new(0, 0, 80, 20));

    let mut esc = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\n".to_vec();
    let b = esc.len();
    esc.extend(std::iter::repeat_n(0x01u8, 64));
    let mut e = Editor::new(HttpMessage::detect(esc)).with_options(EditorOptions {
        line_numbers: false,
        show_status: false,
        ..EditorOptions::default()
    });
    draw(&mut e, Rect::new(0, 0, 40, 10));
    // Rows 0-2 are the head. Each \x01 takes 4 cells: column 9 is inside
    // the third escape.
    e.handle(&Action::Click(at_m(9, 3, false)));
    assert_eq!(e.cursor(), b + 2);
}

// ---- regressions for review fixes -------------------------------------------------

#[test]
fn empty_insertion_point_survives_unrelated_edits() {
    // A zero-width insertion point (Ritual "¤¤" with nothing between)
    // used to be dropped by any edit anywhere in the message.
    let raw = b"GET /a?x= HTTP/1.1\r\nHost: h\r\n\r\n";
    let mut e = Editor::new(HttpMessage::detect(raw.to_vec()));
    let point = 9; // just after "x="
    e.set_overlays(vec![Overlay {
        span: Span::empty(point),
        kind: OverlayKind::Insertion,
    }]);
    e.set_cursor(26); // in the Host value
    e.handle(&key(Key::Char('z')));
    assert_eq!(e.overlays().len(), 1);
    assert_eq!(e.overlays()[0].span, Span::empty(point));
    // An edit before it shifts it and keeps it empty.
    e.set_cursor(0);
    e.handle(&key(Key::Char('Q')));
    assert_eq!(e.overlays()[0].span, Span::empty(point + 1));
    // A replacement around it keeps it empty (never grows to cover text).
    e.set_selection(Span::new(point - 2, point + 2));
    e.handle(&Action::Paste("abc".into()));
    assert_eq!(e.overlays()[0].span, Span::empty(point - 2));
}

/// P-DE-18: a point with nothing in it is drawn, in a cell between its
/// bytes; the bytes do not change and none is hidden.
#[test]
fn an_empty_insertion_point_is_drawn() {
    let raw = b"GET /a?x= HTTP/1.1\r\nHost: h\r\n\r\n";
    // Only where the host asks: the reveal's text must not move.
    for (mark, want) in [(true, "GET /a?x=¤ HTTP/1.1"), (false, "GET /a?x= HTTP/1.1")] {
        let mut e = Editor::new(HttpMessage::detect(raw.to_vec())).with_options(EditorOptions {
            mark_empty_points: mark,
            ..EditorOptions::default()
        });
        e.set_overlays(vec![Overlay {
            span: Span::empty(9),
            kind: OverlayKind::Insertion,
        }]);
        let area = Rect::new(0, 0, 40, 8);
        let mut buf = Buffer::empty(area);
        e.render(area, &mut buf, &Theme::default(), true);
        let row: String = (0..area.width).map(|x| buf[(x, 0)].symbol()).collect();
        assert!(row.contains(want), "{row}");
        assert_eq!(e.message().as_bytes(), raw);
    }
}

#[test]
fn typing_over_a_selection_undoes_in_one_step() {
    let raw = b"GET / HTTP/1.1\r\nHost: example\r\n\r\n";
    let mut e = Editor::new(HttpMessage::detect(raw.to_vec()));
    e.set_selection(Span::new(22, 29));
    for c in "abc".chars() {
        e.handle(&key(Key::Char(c)));
    }
    assert_eq!(
        e.message().as_bytes(),
        b"GET / HTTP/1.1\r\nHost: abc\r\n\r\n"
    );
    e.handle(&Action::Undo);
    assert_eq!(e.message().as_bytes(), &raw[..]);
    assert_eq!(e.selection(), Some(Span::new(22, 29)));
}

#[test]
fn display_safe_escapes_every_unsafe_char() {
    use super::status::display_safe;
    assert_eq!(display_safe("utf-8 · CRLF"), "utf-8 · CRLF");
    assert_eq!(display_safe("a\x1b]52;\x07"), "a\\x1b]52;\\x07");
    assert_eq!(
        display_safe("x\u{202e}y\u{301}\u{9b}"),
        "x\\u{202e}y\\u{301}\\u{9b}"
    );
    assert!(!display_safe("\u{200d}\u{feff}\u{e0041}")
        .chars()
        .any(unsafe_char));
}

// ---- C3 re-review: the background highlight job -----------------------------------

/// A runtime whose only blocking-pool thread is held by a gate task until
/// [`open`](Gated::open), so highlight jobs queue up and run exactly when
/// the test says (no timing assumptions).
pub(super) struct Gated {
    // Declared first so it drops first: the runtime's drop waits for
    // blocking tasks, so the gate must be open by then (also on panic).
    gate: std::sync::Mutex<Option<std::sync::mpsc::Sender<()>>>,
    /// The runtime (enter it before creating editors).
    pub rt: tokio::runtime::Runtime,
}

impl Gated {
    /// Releases the blocking thread: queued jobs run from now on.
    pub fn open(&self) {
        *self.gate.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// See [`Gated`].
pub(super) fn gated_runtime() -> Gated {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .max_blocking_threads(1)
        .build()
        .expect("runtime");
    let (gate_tx, gate_rx) = std::sync::mpsc::channel::<()>();
    let (held_tx, held_rx) = std::sync::mpsc::channel::<()>();
    rt.spawn_blocking(move || {
        let _ = held_tx.send(());
        // Returns once the sender is dropped (or something is sent).
        let _ = gate_rx.recv();
    });
    held_rx.recv().expect("gate task started");
    Gated {
        gate: std::sync::Mutex::new(Some(gate_tx)),
        rt,
    }
}

/// A JSON body just over the background-highlight threshold, and the
/// offset of a string token in it.
fn large_json() -> (Vec<u8>, usize) {
    let mut raw = b"POST / HTTP/1.1\r\nContent-Type: application/json\r\n\r\n[\n".to_vec();
    let at = raw.len() + 1;
    while raw.len() < LIVE_HIGHLIGHT_BYTES + 2048 {
        raw.extend_from_slice(b"\"aaaaaaaa\",\n");
    }
    raw.extend_from_slice(b"1]\n");
    (raw, at)
}

fn syn_at(e: &Editor, o: usize) -> crate::theme::Syn {
    highlight::syn_of(&e.runs, highlight::first_run(&e.runs, o), o)
}

/// Pretends the typing pause is over.
fn skip_pause(e: &mut Editor) {
    e.stale_since = e.stale_since.map(|t| t.min(Instant::now() - RESTYLE_AFTER));
}

/// Ticks (skipping the typing pause) until the highlight lands.
fn settle_now(e: &mut Editor) {
    let deadline = Instant::now() + Duration::from_secs(120);
    while e.highlight_pending() {
        assert!(e.next_deadline().is_some(), "pending but no deadline");
        skip_pause(e);
        e.tick();
        assert!(Instant::now() < deadline, "highlight never arrived");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// True if the editor's derived state equals a fresh synchronous compute.
fn highlight_is_current(e: &Editor) -> bool {
    let fresh = job::compute(e.message(), false);
    e.runs == fresh.runs && e.body == fresh.body && e.detection == fresh.detection
}

#[test]
fn a_finished_job_for_an_older_generation_is_never_installed() {
    // Gated (flake fix): with a free blocking thread the job could finish
    // while `Editor::new` was still in its first `tick_highlight`, which
    // then installed it and cleared `e.job`; the wait below never saw a
    // job again and hit its deadline. Gated, the job is still queued when
    // `new` returns, and runs only once the gate opens.
    let gated = gated_runtime();
    let _g = gated.rt.enter();
    let (raw, at) = large_json();
    let mut e = Editor::new(HttpMessage::detect(raw));
    assert!(
        e.job.as_ref().is_some_and(|j| !j.is_finished()),
        "the job is queued behind the gate"
    );
    gated.open();
    // Let the job finish without ticking: its result sits in the slot.
    let deadline = Instant::now() + Duration::from_secs(120);
    while !e.job.as_ref().is_some_and(job::HighlightJob::is_finished) {
        assert!(e.job.is_some(), "nothing ticked, so the job stays");
        assert!(Instant::now() < deadline, "job never finished");
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(e.highlight_pending());
    assert_eq!(syn_at(&e, at), crate::theme::Syn::Plain);
    let old_gen = e.gen;
    // (`apply_edit`, not `handle`: `handle` ticks first and would install
    // the then-current result before editing, which is correct.)
    e.apply_edit(Span::empty(at + 2), b"z").expect("edit");
    for _ in 0..5 {
        e.tick();
    }
    assert_ne!(e.gen, old_gen);
    // The finished, stale result was discarded: still region-only.
    assert!(e.highlight_pending());
    assert_eq!(syn_at(&e, at), crate::theme::Syn::Plain);
    assert!(e.job.is_none(), "no new job before the typing pause");
    settle_now(&mut e);
    assert!(highlight_is_current(&e));
}

#[test]
fn at_most_one_job_is_in_flight_while_typing() {
    let gated = gated_runtime();
    let _g = gated.rt.enter();
    let (raw, at) = large_json();
    let mut e = Editor::new(HttpMessage::detect(raw));
    let first = e.job.as_ref().map(|j| j.gen).expect("job queued");
    e.set_cursor(at + 2);
    for i in 0..50 {
        e.handle(&key(Key::Char(if i % 2 == 0 { 'x' } else { ' ' })));
        // Every pause is "over", so a naive editor would start a job each
        // time; the queued stale one must be waited for instead.
        skip_pause(&mut e);
        e.tick();
        assert_eq!(e.job.as_ref().map(|j| j.gen), Some(first));
        assert!(e.next_deadline().is_some());
    }
    assert_eq!(syn_at(&e, at), crate::theme::Syn::Plain);
    gated.open();
    settle_now(&mut e);
    assert!(highlight_is_current(&e));
}

#[test]
fn set_message_while_a_job_is_queued_installs_only_the_new_message() {
    let gated = gated_runtime();
    let _g = gated.rt.enter();
    let (raw, at) = large_json();
    let mut e = Editor::new(HttpMessage::detect(raw.clone()));
    // Same length, other content type: the old job's runs would be JSON.
    let other = String::from_utf8(raw)
        .expect("ascii")
        .replace("application/json", "text/plain      ");
    e.set_message(HttpMessage::detect(other.into_bytes()));
    gated.open();
    settle_now(&mut e);
    assert!(highlight_is_current(&e));
    assert_ne!(syn_at(&e, at), crate::theme::Syn::JsonString);
}

#[test]
fn dropping_an_editor_with_a_queued_job_is_safe() {
    let gated = gated_runtime();
    {
        let _g = gated.rt.enter();
        let (raw, _) = large_json();
        let e = Editor::new(HttpMessage::detect(raw));
        assert!(e.job.is_some());
    }
    gated.open();
    // The cancelled job skips its work and the pool keeps working.
    let h = gated.rt.spawn_blocking(|| ());
    gated.rt.block_on(h).expect("blocking pool alive");
    let _g = gated.rt.enter();
    let (raw, _) = large_json();
    let mut e = Editor::new(HttpMessage::detect(raw));
    settle_now(&mut e);
    assert!(highlight_is_current(&e));
}

/// Regression (C3 re-review): double-click and expand-selection in a large
/// body called `token_at` / `expand_selection`, which tokenized the whole
/// body on the UI thread (2 MiB JSON: 50-180 ms in release) whenever the
/// background highlight had not landed: right after opening and after
/// every edit. Now they fall back to words/lines while the tokens are
/// cold, and the editor adopts the job's warmed snapshot afterwards.
#[test]
fn token_aware_selection_never_tokenizes_a_cold_large_body() {
    let gated = gated_runtime();
    let _g = gated.rt.enter();
    let (raw, at) = large_json();
    let mut e = Editor::new(HttpMessage::detect(raw)).with_options(EditorOptions {
        line_numbers: false,
        show_status: false,
        ..EditorOptions::default()
    });
    let area = Rect::new(0, 0, 80, 10);
    draw(&mut e, area);
    assert!(e.highlight_pending());
    let word = Span::new(at, at + 8); // aaaaaaaa
                                      // Row 4 is `"aaaaaaaa",`; column 3 is inside the word.
    e.handle(&Action::DoubleClick(at_m(3, 4, false)));
    assert_eq!(e.selection(), Some(word), "cold: word, not token");
    e.set_cursor(at + 2);
    e.handle(&Action::ExpandSelection);
    assert_eq!(e.selection(), Some(word));
    e.handle(&Action::ExpandSelection);
    let line = e.message().line_at(at).expect("line");
    assert_eq!(e.selection(), Some(line));
    // Once the highlight lands the tokens are warm: full token-aware
    // selection, identical to the core's.
    gated.open();
    settle_now(&mut e);
    draw(&mut e, area);
    let token = e.message().token_at(at + 2).map(|t| t.span);
    e.handle(&Action::DoubleClick(at_m(3, 4, false)));
    assert_eq!(e.selection(), token);
    e.set_cursor(at + 2);
    e.handle(&Action::ExpandSelection);
    assert_eq!(
        e.selection(),
        Some(e.message().expand_selection(Span::empty(at + 2)))
    );
    // An edit makes them cold again.
    e.set_cursor(at + 2);
    e.handle(&key(Key::Char('b')));
    e.set_cursor(at + 2);
    e.handle(&Action::ExpandSelection);
    assert_eq!(e.selection(), Some(Span::new(at, at + 9)));
}

#[test]
fn without_a_runtime_large_bodies_highlight_synchronously() {
    assert!(tokio::runtime::Handle::try_current().is_err());
    let (raw, at) = large_json();
    let mut e = Editor::new(HttpMessage::detect(raw));
    assert!(!e.highlight_pending());
    assert!(e.next_deadline().is_none());
    assert_eq!(syn_at(&e, at), crate::theme::Syn::JsonString);
    // Typing defers (shifted runs); the deferred restyle is synchronous.
    e.set_cursor(at + 2);
    e.handle(&key(Key::Char('q')));
    assert!(e.highlight_pending());
    skip_pause(&mut e);
    assert!(e.tick());
    assert!(!e.highlight_pending());
    assert!(highlight_is_current(&e));
}

#[derive(Debug, Clone)]
enum Race {
    /// Type a character at a fraction of the buffer (head or body).
    Type(u16, char),
    /// Delete backwards at a fraction of the buffer.
    Backspace(u16),
    Undo,
    /// Tick, optionally pretending the typing pause is over.
    Tick(bool),
    /// Let a running job make progress.
    Sleep(u8),
}

fn arb_race() -> impl Strategy<Value = Race> {
    prop_oneof![
        (
            any::<u16>(),
            prop::sample::select(vec!['a', '"', '{', '\n', ' ', ':'])
        )
            .prop_map(|(p, c)| Race::Type(p, c)),
        any::<u16>().prop_map(Race::Backspace),
        Just(Race::Undo),
        any::<bool>().prop_map(Race::Tick),
        (0u8..4).prop_map(Race::Sleep),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    /// Edits racing real background jobs (multi-threaded runtime, real
    /// timing): whenever the highlight stops being pending it equals a
    /// fresh compute of the current bytes, so a stale result is never
    /// installed; and once typing stops it always converges.
    #[test]
    fn edits_racing_jobs_never_install_a_stale_highlight(
        ops in proptest::collection::vec(arb_race(), 1..24),
    ) {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .max_blocking_threads(2)
            .build()
            .expect("runtime");
        let _g = rt.enter();
        let (raw, _) = large_json();
        let mut e = Editor::new(HttpMessage::detect(raw));
        for op in &ops {
            let was_pending = e.highlight_pending();
            match op {
                Race::Type(p, c) => {
                    let len = e.message().len();
                    e.set_cursor(len * usize::from(*p) / usize::from(u16::MAX));
                    e.handle(&key(Key::Char(*c)));
                }
                Race::Backspace(p) => {
                    let len = e.message().len();
                    e.set_cursor(len * usize::from(*p) / usize::from(u16::MAX));
                    e.handle(&key(Key::Backspace));
                }
                Race::Undo => {
                    e.handle(&Action::Undo);
                }
                Race::Tick(skip) => {
                    if *skip {
                        skip_pause(&mut e);
                    }
                    e.tick();
                }
                Race::Sleep(ms) => std::thread::sleep(Duration::from_millis(u64::from(*ms))),
            }
            if was_pending && !e.highlight_pending() {
                prop_assert!(highlight_is_current(&e), "installed a stale highlight");
            }
            prop_assert!(tiles(&e.runs, e.message().len()), "runs do not tile");
            if let Some(j) = &e.job {
                prop_assert!(j.gen <= e.gen);
            }
        }
        settle_now(&mut e);
        prop_assert!(highlight_is_current(&e));
        prop_assert!(e.next_deadline().is_none());
    }
}

// ---- QA-940: amortized long single-line input -------------------------------

/// A request whose plain-text body is already past the live-typing deferral
/// threshold, with the caret at its end (so every typed byte appends).
fn big_text_body() -> Editor {
    let mut raw = b"POST /a HTTP/1.1\r\nHost: h\r\nContent-Type: text/plain\r\n\r\n".to_vec();
    raw.extend(std::iter::repeat_n(b'x', LIVE_TYPING_DEFER_BYTES + 1024));
    let mut e = Editor::new(HttpMessage::detect(raw));
    e.set_cursor(e.message().len());
    e
}

/// Full body re-tokenizations on this thread so far.
fn tokenizes() -> u64 {
    TOKENIZE_CALLS.with(std::cell::Cell::get)
}

#[test]
fn long_single_line_input_is_amortized_linear() {
    // Regression for QA-940. Typing a long line used to re-tokenize — and
    // rebuild — the whole message on every keystroke: O(n) per key, O(n^2)
    // over the run, blocking the UI thread for tens of seconds. Now a run of
    // keystrokes shifts the runs and defers a single re-tokenize to the
    // typing pause, so the number of full re-tokenizations does not grow
    // with the number of keys. Asserts the algorithm (a counter), not a
    // wall-clock threshold, so it never flakes.
    const N: usize = 5_000;
    let mut e = big_text_body();
    let start = e.message().len();
    let before = tokenizes();
    for _ in 0..N {
        let at = e.cursor();
        assert_eq!(e.handle(&key(Key::Char('z'))), EditorOutcome::Edited);
        // Bytes are authoritative and exact at once, highlight pending or not.
        assert_eq!(e.cursor(), at + 1);
    }
    // Not one full re-tokenize per key: a fresh keystroke keeps restarting
    // the pause, so none fires during the run however many keys there are.
    assert_eq!(
        tokenizes() - before,
        0,
        "typing re-tokenized during the run (expected the deferred pause)"
    );
    assert_eq!(e.message().len(), start + N);
    assert!(e.message().as_bytes()[start..].iter().all(|b| *b == b'z'));
    // The whole run settles with a single re-tokenize, then exact.
    settle_now(&mut e);
    assert_eq!(
        tokenizes() - before,
        1,
        "settling the run cost more than one re-tokenize"
    );
    assert!(highlight_is_current(&e));
}

#[test]
fn char_by_char_input_equals_the_paste_fast_path() {
    // The amortized typing path must land on byte- and highlight-identical
    // state to the one-shot paste path (QA-940): raw bytes authoritative,
    // spans exact, runs equal once both settle.
    let line: String = std::iter::repeat_n('z', 3_000).collect();

    let mut typed = big_text_body();
    for c in line.chars() {
        assert_eq!(typed.handle(&key(Key::Char(c))), EditorOutcome::Edited);
    }

    let mut pasted = big_text_body();
    assert_eq!(
        pasted.handle(&Action::Paste(line.clone())),
        EditorOutcome::Edited
    );

    // Same bytes and caret before any highlight settles.
    assert_eq!(typed.message().as_bytes(), pasted.message().as_bytes());
    assert_eq!(typed.cursor(), pasted.cursor());

    settle_now(&mut typed);
    settle_now(&mut pasted);
    assert!(highlight_is_current(&typed));
    assert!(highlight_is_current(&pasted));
    assert_eq!(typed.runs, pasted.runs);
    assert_eq!(typed.body, pasted.body);

    // Overlays and selection spans stay byte-exact through the typed run:
    // selecting the typed line yields exactly the inserted bytes.
    let end = typed.message().len();
    typed.set_selection(Span::new(end - line.len(), end));
    assert_eq!(typed.selected_bytes(), line.as_bytes());
}
