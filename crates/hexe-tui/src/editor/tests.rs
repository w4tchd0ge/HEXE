//! Editor tests: style-aware snapshots, editing round-trips, selection and
//! expansion, undo/redo, mouse mapping, and the 2 MiB scroll budget.

use std::time::{Duration, Instant};

use hexe_core::http::{HttpMessage, Span};
use proptest::prelude::*;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use unicode_width::UnicodeWidthStr;

use super::*;
use crate::action::{Action, MouseAt, ScrollDir};
use crate::keymap::chord::Key;
use crate::keymap::{KeyChord, Mods};
use crate::theme::{Syn, Theme};

// ---- helpers ----------------------------------------------------------------

const GET: &[u8] = b"GET /api/users/42?id=7&debug=true HTTP/1.1\r\n\
Host: shop.example\r\n\
Cookie: session=abc123; theme=dark\r\n\
Accept: */*\r\n\
\r\n";

const JSON_POST: &[u8] = b"POST /api/login HTTP/1.1\r\n\
Host: shop.example\r\n\
Content-Type: application/json\r\n\
Content-Length: 61\r\n\
\r\n\
{\n  \"user\": \"alice\",\n  \"remember\": true,\n  \"tries\": 3,\n  \"x\": null\n}";

const MULTIPART: &[u8] = b"POST /upload HTTP/1.1\r\n\
Content-Type: multipart/form-data; boundary=XyZ\r\n\
\r\n\
--XyZ\r\n\
Content-Disposition: form-data; name=\"title\"\r\n\
\r\n\
hello\r\n\
--XyZ\r\n\
Content-Disposition: form-data; name=\"file\"; filename=\"a.txt\"\r\n\
Content-Type: text/plain\r\n\
\r\n\
data\r\n\
--XyZ--\r\n";

const HTML: &[u8] = b"HTTP/1.1 404 Not Found\r\n\
Content-Type: text/html; charset=utf-8\r\n\
\r\n\
<!DOCTYPE html>\n<p class=\"x\">Hi <b>there</b></p>\n<!-- note -->\n";

fn ed(raw: &[u8]) -> Editor {
    Editor::new(HttpMessage::detect(raw.to_vec()))
}

fn mods(ctrl: bool, alt: bool, shift: bool) -> Mods {
    Mods {
        ctrl,
        alt,
        shift,
        super_: false,
    }
}

fn key(k: Key) -> Action {
    Action::Key(KeyChord::new(Mods::NONE, k))
}

fn key_m(m: Mods, k: Key) -> Action {
    Action::Key(KeyChord::new(m, k))
}

fn type_str(e: &mut Editor, s: &str) {
    for c in s.chars() {
        let a = if c == '\n' {
            key(Key::Enter)
        } else {
            key(Key::Char(c))
        };
        e.handle(&a);
    }
}

fn at(column: u16, row: u16) -> MouseAt {
    MouseAt {
        column,
        row,
        target: None,
        mods: Mods::NONE,
    }
}

/// A theme whose every token has a unique colour, so cells can be traced
/// back to token names.
fn test_theme() -> Theme {
    let mut t = Theme::dark();
    for (i, s) in Syn::ALL.iter().enumerate() {
        let m = t.syntax.get(*s).add_modifier;
        let idx = u8::try_from(i).unwrap_or(u8::MAX);
        *t.syntax.get_mut(*s) = Style::new().fg(Color::Indexed(idx)).add_modifier(m);
    }
    t.bg = Color::Reset;
    t.text = Color::Indexed(200);
    t.text_muted = Color::Indexed(201);
    t.warn = Color::Indexed(202);
    t.selection = Color::Indexed(210);
    t.insertion = Color::Indexed(211);
    t.insertion_fg = Color::Indexed(212);
    t.match_bg = Color::Indexed(213);
    t.match_fg = Color::Indexed(214);
    t
}

fn style_name(st: Style) -> String {
    let fg = match st.fg {
        Some(Color::Indexed(i)) if usize::from(i) < Syn::ALL.len() => {
            Syn::ALL[usize::from(i)].name().to_owned()
        }
        Some(Color::Indexed(200)) => "text".into(),
        Some(Color::Indexed(201)) => "muted".into(),
        Some(Color::Indexed(202)) => "warn".into(),
        Some(Color::Indexed(212)) => "insertion_fg".into(),
        Some(Color::Indexed(214)) => "match_fg".into(),
        other => format!("{other:?}"),
    };
    let mut s = fg;
    match st.bg {
        Some(Color::Indexed(210)) => s.push_str("+sel"),
        Some(Color::Indexed(211)) => s.push_str("+ins"),
        Some(Color::Indexed(213)) => s.push_str("+match"),
        _ => {}
    }
    if st.add_modifier.contains(Modifier::BOLD) {
        s.push_str(" b");
    }
    if st.add_modifier.contains(Modifier::UNDERLINED) {
        s.push_str(" u");
    }
    if st.add_modifier.contains(Modifier::ITALIC) {
        s.push_str(" i");
    }
    s
}

/// Renders and returns the screen text, one line per row, each followed by
/// its style runs (blank default cells omitted). Also stores the view.
fn render_annotated(e: &mut Editor, w: u16, h: u16) -> String {
    let theme = test_theme();
    let area = Rect::new(0, 0, w, h);
    let mut buf = Buffer::empty(area);
    let view = e.render(area, &mut buf, &theme, true);
    e.set_view(view);
    let mut out = String::new();
    for y in 0..h {
        let mut line = String::new();
        let mut runs: Vec<(u16, u16, String)> = Vec::new();
        let mut hidden = 0;
        for x in 0..w {
            let cell = &buf[(x, y)];
            if hidden > 0 {
                hidden -= 1;
                continue;
            }
            hidden = UnicodeWidthStr::width(cell.symbol()).saturating_sub(1);
            line.push_str(cell.symbol());
            let blank = cell.symbol() == " " && cell.bg == Color::Reset;
            let name = style_name(cell.style());
            if blank {
                continue;
            }
            match runs.last_mut() {
                Some((_, end, n)) if *n == name && *end == x => *end = x + 1,
                _ => runs.push((x, x + 1, name)),
            }
        }
        out.push_str(line.trim_end());
        out.push('\n');
        if !runs.is_empty() {
            let r: Vec<String> = runs
                .iter()
                .map(|(a, b, n)| format!("{a}-{b} {n}"))
                .collect();
            out.push_str(&format!("    · {}\n", r.join(" | ")));
        }
    }
    if let Some(c) = view.cursor {
        out.push_str(&format!("cursor at ({}, {})\n", c.x, c.y));
    }
    out
}

/// Plain screen text (no styles).
fn screen(e: &mut Editor, w: u16, h: u16) -> String {
    let area = Rect::new(0, 0, w, h);
    let mut buf = Buffer::empty(area);
    let view = e.render(area, &mut buf, &Theme::dark(), true);
    e.set_view(view);
    let mut out = String::new();
    for y in 0..h {
        let mut line = String::new();
        for x in 0..w {
            line.push_str(buf[(x, y)].symbol());
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

fn layout_view(e: &mut Editor, w: u16, h: u16) {
    let _ = screen(e, w, h);
}

// ---- snapshots ----------------------------------------------------------------

#[test]
fn snapshot_get_with_cookies_and_params() {
    let mut e = ed(GET);
    insta::assert_snapshot!(render_annotated(&mut e, 64, 8));
}

#[test]
fn snapshot_json_post() {
    let mut e = ed(JSON_POST);
    insta::assert_snapshot!(render_annotated(&mut e, 60, 14));
}

#[test]
fn snapshot_multipart() {
    let mut e = ed(MULTIPART);
    insta::assert_snapshot!(render_annotated(&mut e, 72, 16));
}

#[test]
fn snapshot_html_response() {
    let mut e = ed(HTML);
    insta::assert_snapshot!(render_annotated(&mut e, 60, 8));
}

#[test]
fn snapshot_binary_hex_view() {
    let mut raw = b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\n\r\n".to_vec();
    raw.extend_from_slice(
        b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x10\x00\x00\x00\x10\x08\x06",
    );
    let mut e = ed(&raw);
    insta::assert_snapshot!(render_annotated(&mut e, 84, 8));
}

#[test]
fn snapshot_injection_overlay_and_selection() {
    let mut e = ed(GET);
    let id = find(GET, b"id=7") + 3;
    let sess = find(GET, b"abc123");
    e.set_overlays(vec![
        Overlay {
            span: Span::new(id, id + 1),
            kind: OverlayKind::Insertion,
        },
        Overlay {
            span: Span::new(sess, sess + 6),
            kind: OverlayKind::Insertion,
        },
        Overlay {
            span: Span::new(find(GET, b"debug"), find(GET, b"debug") + 5),
            kind: OverlayKind::Match,
        },
    ]);
    // Selection over the Host line, including its line break.
    let host = find(GET, b"Host");
    e.set_selection(Span::new(host, find(GET, b"Cookie")));
    insta::assert_snapshot!(render_annotated(&mut e, 64, 8));
}

#[test]
fn snapshot_wrap_off_and_on() {
    let raw = b"GET /search?q=aaaaaaaaaabbbbbbbbbbccccccccccdddddddddd&page=2 HTTP/1.1\r\nHost: a\r\n\r\n";
    let mut e = ed(raw);
    let off = screen(&mut e, 40, 6);
    e.handle(&Action::ToggleWrap);
    let on = screen(&mut e, 40, 6);
    insta::assert_snapshot!(format!("--- wrap off ---\n{off}--- wrap on ---\n{on}"));
}

/// Wrap off: `›` marks a line cut off on the right, `‹` a line cut off on
/// the left once scrolled right; a wide character under the right marker is
/// blanked rather than split. The marked cells still map to their bytes.
#[test]
fn snapshot_wrap_off_clip_markers() {
    let raw = "GET /search?q=aaaaaaaaaabbbbbbbbbbcccc日本ccdddddddddd&page=2 HTTP/1.1\r\nHost: a\r\nX: short\r\n\r\n"
        .as_bytes();
    let mut e = ed(raw);
    let start = render_annotated(&mut e, 40, 6);
    // Scroll right by a wheel notch (shift+wheel).
    e.handle(&Action::Scroll {
        at: MouseAt {
            mods: mods(false, false, true),
            ..at(5, 1)
        },
        dir: ScrollDir::Down,
    });
    assert_eq!(e.hcol, 6);
    let scrolled = render_annotated(&mut e, 40, 6);
    // Clicking the `›` cell still places the caret on the byte under it.
    e.handle(&Action::Click(at(39, 0)));
    let lay = e.layout();
    let row = lay.row_of(e.cursor());
    let x = lay.x_of(&row, e.cursor());
    assert!((e.hcol + 34..=e.hcol + 35).contains(&x), "x {x}");
    insta::assert_snapshot!(format!(
        "--- start ---\n{start}--- scrolled ---\n{scrolled}"
    ));
}

/// A horizontal wheel stops once the widest visible line's end reaches the
/// right edge.
#[test]
fn horizontal_wheel_stops_at_the_widest_visible_line() {
    let raw = b"GET /0123456789012345678901234567890123456789 HTTP/1.1\r\nHost: a\r\n\r\n";
    let mut e = ed(raw);
    layout_view(&mut e, 30, 6);
    for _ in 0..100 {
        e.handle(&Action::Scroll {
            at: at(5, 1),
            dir: ScrollDir::Right,
        });
    }
    // Line 1 is 54 cells; the text area is 26 cells after the gutter.
    let width = usize::from(e.view().text.width);
    assert_eq!(e.hcol, 54 + 1 - width);
    let s = screen(&mut e, 30, 6);
    assert!(s.lines().next().unwrap_or("").ends_with("HTTP/1.1"), "{s}");
}

/// A drag held still below the view keeps scrolling and extending the
/// selection on `tick`; releasing (or any other input) stops it.
#[test]
fn drag_held_outside_the_view_keeps_scrolling_on_tick() {
    let raw: String = (0..100).map(|i| format!("line {i}\n")).collect();
    let mut e = ed(raw.as_bytes());
    layout_view(&mut e, 30, 8);
    let from = at(6, 1);
    e.handle(&Action::Drag {
        from: from.clone(),
        to: at(6, 20),
    });
    let top = e.top;
    let cursor = e.cursor();
    assert!(e.next_deadline().is_some());
    // Not yet due: nothing happens.
    assert!(!e.tick());
    for i in 1..=3 {
        if let Some(d) = e.drag.as_mut() {
            d.scrolled_at = Instant::now() - AUTOSCROLL_EVERY;
        }
        assert!(e.tick(), "tick {i}");
    }
    assert_eq!(e.top.line, top.line + 3);
    assert!(e.cursor() > cursor);
    assert_eq!(
        e.selection().map(|s| s.start),
        Some(find(raw.as_bytes(), b"line 1") + 2)
    );
    // Moving back inside stops the auto-scroll.
    e.handle(&Action::Drag {
        from: from.clone(),
        to: at(6, 3),
    });
    if let Some(d) = e.drag.as_mut() {
        d.scrolled_at = Instant::now() - AUTOSCROLL_EVERY;
    }
    assert!(!e.tick());
    // So does the release.
    e.handle(&Action::Drag {
        from: from.clone(),
        to: at(6, 20),
    });
    e.handle(&Action::DragEnd {
        from: from.clone(),
        to: at(6, 20),
    });
    assert!(e.drag.is_none() && e.next_deadline().is_none());
}

/// Playtest A2: a drag event works the editor geometry out once (it was
/// built four to nine times per event), inside the view and past its edge,
/// with and without wrap, and selects exactly what it did before.
#[test]
fn a_drag_event_computes_the_geometry_once() {
    let calls = || super::GEOMETRY_CALLS.with(std::cell::Cell::get);
    let raw: String = (0..100)
        .map(|i| format!("line {i} of the body\n"))
        .collect();
    for wrap in [true, false] {
        let mut e = ed(raw.as_bytes());
        let mut o = e.options();
        o.wrap = wrap;
        o.line_numbers = true;
        e.set_options(o);
        layout_view(&mut e, 30, 8);
        let from = at(6, 1);
        // The first event (it finds the anchor), a move inside the view,
        // one past the bottom edge (it scrolls a row), and the release.
        for to in [at(9, 1), at(12, 3), at(12, 20)] {
            let before = calls();
            let action = Action::Drag {
                from: from.clone(),
                to,
            };
            e.handle(&action);
            assert_eq!(calls() - before, 1, "wrap {wrap}: {action:?}");
        }
        let before = calls();
        e.handle(&Action::DragEnd {
            from: from.clone(),
            to: at(12, 3),
        });
        assert_eq!(calls() - before, 1, "wrap {wrap}: release");
        // Line 1 from its 3rd cell (cell 6 after a 4-cell gutter) down to
        // the 9th cell of the row under the pointer, the view one row down.
        assert_eq!(e.top.line, 1);
        let sel = e.selection().unwrap_or_else(|| panic!("no selection"));
        let line1 = find(raw.as_bytes(), b"line 1 ");
        assert_eq!(sel.start, line1 + 2, "wrap {wrap}");
        let line4 = find(raw.as_bytes(), b"line 4 ");
        assert_eq!(sel.end, line4 + 8, "wrap {wrap}");
    }
}

/// The status row at 38 columns (a side-by-side Recast pane at 80×24),
/// and its absence below 6 rows.
#[test]
fn snapshot_status_row_narrow() {
    let raw = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n7\r\n{\"a\":1}\r\n0\r\n\r\n";
    let mut e = ed(raw);
    e.set_selection(Span::new(0, 8));
    let chunked = render_annotated(&mut e, 38, 6);
    let lf = b"GET / HTTP/1.1\nHost: a\n\n";
    let mut e = ed(lf).with_options(EditorOptions {
        read_only: true,
        ..EditorOptions::default()
    });
    let read_only_lf = render_annotated(&mut e, 38, 6);
    let short = render_annotated(&mut e, 38, 5);
    assert!(e.view().status.is_none());
    insta::assert_snapshot!(format!(
        "--- chunked, selection ---\n{chunked}--- read-only, LF ---\n{read_only_lf}--- 5 rows: no status ---\n{short}"
    ));
}

#[test]
fn snapshot_line_numbers_off_and_escapes() {
    let raw = "POST /x HTTP/1.1\r\nX-Tab:\ta\tb\r\nX-Bad: \u{1}\r\n\r\nk=\u{65e5}\u{672c}&v=\u{202e}evil\r\n\u{ff}"
        .as_bytes()
        .iter()
        .copied()
        .chain([0xff, 0xc3])
        .collect::<Vec<u8>>();
    let mut e = ed(&raw);
    e.handle(&Action::ToggleLineNumbers);
    insta::assert_snapshot!(render_annotated(&mut e, 48, 7));
}

fn find(hay: &[u8], needle: &[u8]) -> usize {
    hay.windows(needle.len())
        .position(|w| w == needle)
        .unwrap_or_else(|| panic!("{needle:?} not found"))
}

// ---- editing --------------------------------------------------------------------

#[test]
fn typing_inserts_exact_bytes_and_leaves_the_rest_alone() {
    let mut e = ed(GET);
    let at = find(GET, b"42");
    e.set_cursor(at);
    type_str(&mut e, "x日");
    let mut want = GET.to_vec();
    want.splice(at..at, "x日".bytes());
    assert_eq!(e.message().as_bytes(), &want[..]);
    assert_eq!(e.cursor(), at + 4);
}

#[test]
fn enter_uses_the_message_line_endings() {
    // CRLF head.
    let mut e = ed(GET);
    e.set_cursor(find(GET, b"Accept"));
    e.handle(&key(Key::Enter));
    assert!(e.message().as_bytes().windows(4).any(|w| w == b"\r\n\r\n"));
    assert_eq!(e.message().len(), GET.len() + 2);
    // LF head.
    let raw = b"GET / HTTP/1.1\nHost: a\n\n";
    let mut e = ed(raw);
    e.set_cursor(find(raw, b"Host"));
    e.handle(&key(Key::Enter));
    assert_eq!(e.message().as_bytes(), b"GET / HTTP/1.1\n\nHost: a\n\n");
    // LF body inside a CRLF head keeps LF.
    let mut e = ed(JSON_POST);
    e.set_cursor(JSON_POST.len() - 1);
    e.handle(&key(Key::Enter));
    assert!(e.message().as_bytes().ends_with(b"null\n\n}"));
}

#[test]
fn backspace_and_delete_remove_whole_units() {
    let raw = "GET / HTTP/1.1\r\nX: é\u{ff}\r\n\r\n".as_bytes().to_vec();
    let mut raw = raw;
    // Make the ÿ an invalid lone byte.
    let y = find(&raw, "\u{ff}".as_bytes());
    raw.splice(y..y + 2, [0xff]);
    let mut e = ed(&raw);
    // Backspace over the invalid byte: one byte.
    e.set_cursor(y + 1);
    e.handle(&key(Key::Backspace));
    assert_eq!(e.message().len(), raw.len() - 1);
    // Backspace over é: both bytes.
    e.handle(&key(Key::Backspace));
    assert_eq!(e.message().len(), raw.len() - 3);
    // Backspace at a line start joins lines, removing the whole CRLF.
    let mut e = ed(GET);
    let host = find(GET, b"Host");
    e.set_cursor(host);
    e.handle(&key(Key::Backspace));
    assert_eq!(e.cursor(), host - 2);
    assert_eq!(&e.message().as_bytes()[host - 3..host], b"1Ho");
    // Delete at a line end removes the CRLF.
    let mut e = ed(GET);
    e.set_cursor(host - 2);
    e.handle(&key(Key::Delete));
    assert_eq!(e.message().len(), GET.len() - 2);
}

#[test]
fn content_length_is_never_touched() {
    let mut e = ed(JSON_POST);
    e.set_cursor(JSON_POST.len() - 2);
    type_str(&mut e, "more bytes");
    assert_eq!(e.message().header_value("content-length"), Some(&b"61"[..]));
}

#[test]
fn paste_normalises_head_endings_and_keeps_body_bytes() {
    let mut e = ed(b"");
    e.handle(&Action::Paste(
        "POST / HTTP/1.1\nHost: a\n\n{\"a\":\n1}".into(),
    ));
    assert_eq!(
        e.message().as_bytes(),
        b"POST / HTTP/1.1\r\nHost: a\r\n\r\n{\"a\":\n1}"
    );
    // A paste replaces the selection and is one undo step.
    e.handle(&Action::SelectAll);
    e.handle(&Action::Paste("x".into()));
    assert_eq!(e.message().as_bytes(), b"x");
    e.handle(&Action::Undo);
    assert!(e.message().as_bytes().starts_with(b"POST"));
}

/// QA-64: a bracketed paste with invalid UTF-8 reaches the byte-exact editor
/// as its raw bytes (shown as `\xNN`), not the lossy U+FFFD the `Event::Paste`
/// string carries. Driven through the real decoder end to end.
#[test]
fn a_non_utf8_paste_keeps_its_raw_bytes_qa64() {
    use crate::terminal::decode::Decoder;
    let mut dec = Decoder::default();
    let mut seq = b"\x1b[200~ok".to_vec();
    seq.extend_from_slice(&[0xff, 0xfe, 0x9b]);
    seq.extend_from_slice(b"\x1b[201~");
    let events = dec.feed(&seq, false);
    let Some(crossterm::event::Event::Paste(text)) = events.into_iter().next() else {
        panic!("a paste event");
    };
    // The delivered string is lossy, but the editor recovers the raw bytes.
    assert!(text.contains('\u{fffd}'), "lossy string: {text:?}");
    let mut e = ed(b"");
    e.handle(&Action::Paste(text));
    assert_eq!(e.message().as_bytes(), b"ok\xff\xfe\x9b");
}

#[test]
fn altgr_and_shift_type_characters_and_alt_arrows_pass_through() {
    let mut e = ed(b"");
    e.handle(&key_m(mods(true, true, false), Key::Char('@')));
    e.handle(&key_m(mods(false, false, true), Key::Char('a')));
    assert_eq!(e.message().as_bytes(), b"@A");
    assert_eq!(
        e.handle(&key_m(mods(false, true, false), Key::Left)),
        EditorOutcome::Ignored
    );
    assert_eq!(
        e.handle(&key_m(mods(true, false, false), Key::Char('x'))),
        EditorOutcome::Ignored
    );
}

#[test]
fn read_only_and_hex_bodies_reject_edits() {
    let mut e = ed(GET).with_options(EditorOptions {
        read_only: true,
        ..EditorOptions::default()
    });
    assert_eq!(
        e.handle(&key(Key::Char('x'))),
        EditorOutcome::Rejected(Rejection::ReadOnly)
    );
    assert_eq!(e.message().as_bytes(), GET);
    // Navigation and selection still work.
    assert_eq!(e.handle(&key(Key::Right)), EditorOutcome::Handled);
    assert_eq!(e.cursor(), 1);

    let mut raw = b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\n\r\n".to_vec();
    let body = raw.len();
    raw.extend([0u8, 1, 2, 3, 0xff]);
    let mut e = ed(&raw);
    e.set_cursor(body + 2);
    assert_eq!(
        e.handle(&key(Key::Char('x'))),
        EditorOutcome::Rejected(Rejection::BinaryBody)
    );
    assert_eq!(
        e.handle(&key(Key::Backspace)),
        EditorOutcome::Rejected(Rejection::BinaryBody)
    );
    // The head stays editable.
    e.set_cursor(0);
    assert_eq!(e.handle(&key(Key::Char('X'))), EditorOutcome::Edited);
    // Hex rows move byte by byte.
    e.set_cursor(body);
    e.handle(&key(Key::Right));
    assert_eq!(e.cursor(), body + 1);
    assert_eq!(
        e.status().hint.as_deref(),
        Some("Binary body · read-only hex view")
    );
    // A read-only editor says `read-only` once, in the detection segment.
    let e = ed(&raw).with_options(EditorOptions {
        read_only: true,
        ..EditorOptions::default()
    });
    let st = e.status();
    assert_eq!(st.hint.as_deref(), Some("Binary body · hex view"));
    let line: String = st
        .line(200, &Theme::dark())
        .spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect();
    assert_eq!(line.matches("read-only").count(), 1, "{line}");
}

#[test]
fn encoded_and_chunked_bodies_get_hints_and_no_tokens() {
    let raw = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Encoding: gzip\r\n\r\n\x1f\x8b\x08\x00";
    let mut e = ed(raw);
    let st = e.status();
    assert_eq!(
        st.hint.as_deref(),
        Some("gzip body · hex view, not decompressed")
    );
    assert!(st.detection.starts_with("JSON (gzip)"));
    // Content-encoded bodies are shown in the read-only hex view.
    let body = find(raw, b"\x1f");
    assert_eq!(e.body.hex_start, Some(body));
    e.set_cursor(body + 1);
    assert_eq!(
        e.handle(&key(Key::Char('x'))),
        EditorOutcome::Rejected(Rejection::BinaryBody)
    );
    let raw = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n7\r\n{\"a\":1}\r\n0\r\n\r\n";
    let e = ed(raw);
    assert_eq!(
        e.status().hint.as_deref(),
        Some("Chunked body · framing shown as-is")
    );
    let body = find(raw, b"7\r\n");
    assert!(e
        .runs
        .iter()
        .filter(|(s, _)| s.start >= body)
        .all(|(_, k)| *k == Syn::Plain));
}

/// One random editing step.
#[derive(Debug, Clone)]
enum Op {
    Type(char),
    Enter,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    WordLeft,
    ShiftRight,
    Paste(String),
    Undo,
    Redo,
}

fn arb_op() -> impl Strategy<Value = Op> {
    prop_oneof![
        4 => proptest::sample::select(vec!['a', ' ', '日', '=', '\t', 'é']).prop_map(Op::Type),
        1 => Just(Op::Enter),
        2 => Just(Op::Backspace),
        1 => Just(Op::Delete),
        2 => Just(Op::Left),
        2 => Just(Op::Right),
        1 => Just(Op::Up),
        1 => Just(Op::Down),
        1 => Just(Op::WordLeft),
        1 => Just(Op::ShiftRight),
        1 => proptest::sample::select(vec!["x\ny", "a\r\nb", "\r", "😀"])
            .prop_map(|s| Op::Paste(s.to_owned())),
        1 => Just(Op::Undo),
        1 => Just(Op::Redo),
    ]
}

fn apply(e: &mut Editor, op: &Op) {
    let a = match op {
        Op::Type(c) => key(Key::Char(*c)),
        Op::Enter => key(Key::Enter),
        Op::Backspace => key(Key::Backspace),
        Op::Delete => key(Key::Delete),
        Op::Left => key(Key::Left),
        Op::Right => key(Key::Right),
        Op::Up => key(Key::Up),
        Op::Down => key(Key::Down),
        Op::WordLeft => key_m(mods(true, false, false), Key::Left),
        Op::ShiftRight => key_m(mods(false, false, true), Key::Right),
        Op::Paste(s) => Action::Paste(s.clone()),
        Op::Undo => Action::Undo,
        Op::Redo => Action::Redo,
    };
    e.handle(&a);
}

fn arb_message() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        Just(GET.to_vec()),
        Just(JSON_POST.to_vec()),
        Just(b"GET / HTTP/1.1\nA: b\n\nbody\nmore".to_vec()),
        proptest::collection::vec(
            proptest::sample::select(b"ab\t\r\n\xc3\xa9\xff ".to_vec()),
            0..40
        ),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    /// Every edit sequence keeps the caret on a glyph boundary, keeps the
    /// line index identical to a fresh one, and undoing everything restores
    /// the original bytes exactly.
    #[test]
    fn edits_round_trip_through_undo(raw in arb_message(), ops in proptest::collection::vec(arb_op(), 0..40)) {
        let mut e = ed(&raw);
        layout_view(&mut e, 30, 8);
        for op in &ops {
            apply(&mut e, op);
            let buf = e.message().as_bytes();
            prop_assert_eq!(&e.lines, &hexe_core::http::LineIndex::new(buf));
            // The hex view's caret is byte-granular by design.
            if e.body.hex_start.is_none_or(|h| e.cursor() < h) {
                prop_assert_eq!(e.lines.snap(buf, e.cursor()), e.cursor(), "caret off boundary");
            }
            prop_assert!(e.cursor() <= buf.len());
        }
        // Replay pending redos first so "redo all" has a fixed target.
        for _ in 0..200 {
            e.handle(&Action::Redo);
        }
        let edited = e.message().as_bytes().to_vec();
        for _ in 0..200 {
            e.handle(&Action::Undo);
        }
        prop_assert_eq!(e.message().as_bytes(), &raw[..]);
        for _ in 0..200 {
            e.handle(&Action::Redo);
        }
        prop_assert_eq!(e.message().as_bytes(), &edited[..]);
    }

    /// Rendering never panics and the caret is always inside the text area.
    #[test]
    fn render_any_state(raw in arb_message(), ops in proptest::collection::vec(arb_op(), 0..20), wrap: bool, w in 1u16..50, h in 1u16..12) {
        let mut e = ed(&raw);
        if wrap {
            e.handle(&Action::ToggleWrap);
        }
        layout_view(&mut e, w, h);
        for op in &ops {
            apply(&mut e, op);
            let area = Rect::new(0, 0, w, h);
            let mut buf = Buffer::empty(area);
            let v = e.render(area, &mut buf, &Theme::dark(), true);
            if let Some(c) = v.cursor {
                prop_assert!(v.text.contains(c));
            }
            e.set_view(v);
        }
    }
}

// ---- undo / redo ------------------------------------------------------------------

#[test]
fn undo_groups_typing_by_word_and_redo_replays() {
    let mut e = ed(b"");
    type_str(&mut e, "hello world");
    assert_eq!(e.message().as_bytes(), b"hello world");
    e.handle(&Action::Undo);
    assert_eq!(e.message().as_bytes(), b"hello");
    assert_eq!(e.cursor(), 5);
    e.handle(&Action::Undo);
    assert_eq!(e.message().as_bytes(), b"");
    e.handle(&Action::Redo);
    e.handle(&Action::Redo);
    assert_eq!(e.message().as_bytes(), b"hello world");
    // A cursor move closes the group.
    e.handle(&key(Key::Left));
    type_str(&mut e, "X");
    e.handle(&key(Key::End));
    type_str(&mut e, "Y");
    e.handle(&Action::Undo);
    assert_eq!(e.message().as_bytes(), b"hello worlXd");
    // A new edit clears redo.
    e.handle(&Action::Undo);
    type_str(&mut e, "Z");
    assert_eq!(e.handle(&Action::Redo), EditorOutcome::Handled);
}

// ---- selection --------------------------------------------------------------------

#[test]
fn shift_arrows_select_and_typing_replaces() {
    let mut e = ed(GET);
    let shift = mods(false, false, true);
    for _ in 0..3 {
        e.handle(&key_m(shift, Key::Right));
    }
    assert_eq!(e.selection(), Some(Span::new(0, 3)));
    assert_eq!(e.selected_bytes(), b"GET");
    type_str(&mut e, "PUT");
    assert!(e.message().as_bytes().starts_with(b"PUT /api"));
    assert_eq!(e.selection(), None);
    // Plain left collapses a selection to its start.
    e.handle(&key_m(shift, Key::Left));
    e.handle(&key(Key::Left));
    assert_eq!((e.cursor(), e.selection()), (2, None));
    // ctrl+shift+right selects to the end of the next word.
    e.set_cursor(5);
    e.handle(&key_m(mods(true, false, true), Key::Right));
    assert_eq!(e.selected_bytes(), b"api");
}

#[test]
fn expand_selection_walks_token_line_section_all_and_shrinks_back() {
    let mut e = ed(GET);
    let v = find(GET, b"abc123") + 2;
    e.set_cursor(v);
    let mut seen = Vec::new();
    for _ in 0..6 {
        e.handle(&Action::ExpandSelection);
        seen.push(String::from_utf8_lossy(e.selected_bytes()).into_owned());
    }
    assert_eq!(seen[0], "abc123");
    assert_eq!(seen[1], "session=abc123; theme=dark");
    assert_eq!(seen[2], "Cookie: session=abc123; theme=dark");
    assert!(seen[3].starts_with("Host:") && seen[3].ends_with("*/*\r\n"));
    assert_eq!(seen[4].as_bytes(), GET);
    assert_eq!(seen[5].as_bytes(), GET);
    e.handle(&Action::ShrinkSelection);
    e.handle(&Action::ShrinkSelection);
    assert_eq!(e.selected_bytes(), b"Cookie: session=abc123; theme=dark");
    for _ in 0..4 {
        e.handle(&Action::ShrinkSelection);
    }
    assert_eq!((e.selection(), e.cursor()), (None, v));
}

#[test]
fn double_and_triple_click_select_token_and_line() {
    let mut e = ed(GET);
    layout_view(&mut e, 80, 10);
    let g = e.view().text;
    // Line 0 is `GET /api/users/42?id=7&debug=true HTTP/1.1`; `debug` at col 23.
    let col = g.x + u16::try_from(find(GET, b"debug")).unwrap_or(0) + 1;
    e.handle(&Action::DoubleClick(at(col, g.y)));
    assert_eq!(e.selected_bytes(), b"debug");
    e.handle(&Action::TripleClick(at(col, g.y)));
    assert_eq!(
        e.selected_bytes(),
        b"GET /api/users/42?id=7&debug=true HTTP/1.1"
    );
    // Expanding a double-click selection continues from the token.
    e.handle(&Action::DoubleClick(at(g.x + 1, g.y + 2)));
    assert_eq!(e.selected_bytes(), b"Cookie");
}

/// QA-35, through the editor's own double-click path: the last form value
/// stops before a trailing line break, whether the form is declared or
/// only sniffed (a Recast body typed without `Content-Type`), and with
/// or without `Content-Length`.
#[test]
fn double_click_on_the_last_form_value_leaves_the_line_break() {
    for head in [
        "POST /login HTTP/1.1\r\nHost: shop.example\r\n",
        "POST /login HTTP/1.1\r\nHost: shop.example\r\nContent-Length: 14\r\n",
        "POST /login HTTP/1.1\r\nHost: shop.example\r\nContent-Type: application/x-www-form-urlencoded\r\n",
    ] {
        for tail in ["\r\n", "\n"] {
            let raw = format!("{head}\r\nk=v&n=%41%42{tail}");
            let mut e = ed(raw.as_bytes());
            layout_view(&mut e, 120, 12);
            let g = e.view().text;
            let lines = raw.split('\n').count();
            // The body line is the last non-empty one.
            let row = u16::try_from(lines - 2).unwrap_or(0);
            e.handle(&Action::DoubleClick(at(g.x + 6, g.y + row)));
            assert_eq!(
                String::from_utf8_lossy(e.selected_bytes()),
                "%41%42",
                "{head:?} {tail:?}"
            );
        }
    }
}

// ---- mouse ----------------------------------------------------------------------------

#[test]
fn click_maps_cells_to_offsets_without_wrap() {
    let mut e = ed(GET);
    layout_view(&mut e, 30, 8);
    let g = e.view().text;
    assert_eq!(g.x, 4, "3-digit gutter plus a space");
    e.handle(&Action::Click(at(g.x + 4, g.y + 1)));
    assert_eq!(e.cursor(), find(GET, b"Host") + 4);
    // Gutter click → line start.
    e.handle(&Action::Click(at(0, g.y + 2)));
    assert_eq!(e.cursor(), find(GET, b"Cookie"));
    // Past the end of a line → its end.
    e.handle(&Action::Click(at(g.x + 25, g.y + 1)));
    assert_eq!(e.cursor(), find(GET, b"Cookie") - 2);
    // Below the last line → end of message.
    e.handle(&Action::Click(at(g.x, g.y + 6)));
    assert_eq!(e.cursor(), GET.len());
    // Horizontal scroll is applied: move to the end of line 0 and click.
    e.set_cursor(find(GET, b"\r\n"));
    layout_view(&mut e, 30, 8);
    assert!(e.hcol > 0);
    let hcol = e.hcol;
    e.handle(&Action::Click(at(g.x, g.y)));
    assert_eq!(e.cursor(), hcol);
    // Outside the editor: ignored.
    assert_eq!(
        e.handle(&Action::Click(at(200, 200))),
        EditorOutcome::Ignored
    );
}

#[test]
fn click_maps_cells_to_offsets_on_wrapped_rows() {
    let raw = b"GET /0123456789012345678901234567890123456789 HTTP/1.1\r\n\r\n";
    let mut e = ed(raw);
    e.handle(&Action::ToggleWrap);
    layout_view(&mut e, 24, 8);
    let g = e.view().text;
    assert_eq!(g.width, 20);
    // Row 1 starts at byte 20 (rows are 20 cells wide).
    e.handle(&Action::Click(at(g.x + 3, g.y + 1)));
    assert_eq!(e.cursor(), 23);
    // Row 2, col 0 → byte 40.
    e.handle(&Action::Click(at(g.x, g.y + 2)));
    assert_eq!(e.cursor(), 40);
    // Past the end of a full wrapped row stays on that row.
    e.handle(&Action::Click(at(g.x + 19, g.y)));
    assert_eq!(e.cursor(), 19);
    // The caret on a wrap boundary renders at the start of the next row.
    e.set_cursor(20);
    let area = Rect::new(0, 0, 24, 8);
    let mut buf = Buffer::empty(area);
    let v = e.render(area, &mut buf, &Theme::dark(), true);
    assert_eq!(v.cursor.map(|c| (c.x, c.y)), Some((g.x, g.y + 1)));
    // Down keeps the column across wrapped rows.
    e.set_cursor(5);
    e.handle(&key(Key::Down));
    assert_eq!(e.cursor(), 25);
}

#[test]
fn drag_selects_and_wheel_scrolls_without_moving_the_caret() {
    let mut body = String::new();
    for i in 0..100 {
        body.push_str(&format!("line {i}\n"));
    }
    let raw = format!("POST / HTTP/1.1\r\nContent-Type: text/plain\r\n\r\n{body}");
    let mut e = ed(raw.as_bytes());
    layout_view(&mut e, 40, 10);
    let g = e.view().text;
    e.handle(&Action::Click(at(g.x, g.y)));
    e.handle(&Action::Drag {
        from: at(g.x, g.y),
        to: at(g.x + 3, g.y + 1),
    });
    e.handle(&Action::DragEnd {
        from: at(g.x, g.y),
        to: at(g.x + 3, g.y + 1),
    });
    assert_eq!(e.selected_bytes(), b"POST / HTTP/1.1\r\nCon");
    let caret = e.cursor();
    e.handle(&Action::Scroll {
        at: at(g.x, g.y),
        dir: ScrollDir::Down,
    });
    assert_eq!(e.top, layout::Anchor { line: 3, sub: 0 });
    assert_eq!(e.cursor(), caret);
    // Scrolling stops with the last row at the bottom.
    for _ in 0..100 {
        e.handle(&Action::Scroll {
            at: at(g.x, g.y),
            dir: ScrollDir::Down,
        });
    }
    let lines = e.line_count();
    assert_eq!(e.top.line, lines - usize::from(g.height));
    for _ in 0..100 {
        e.handle(&Action::Scroll {
            at: at(g.x, g.y),
            dir: ScrollDir::Up,
        });
    }
    assert_eq!(e.top, layout::Anchor::default());
}

#[test]
fn keyboard_paging_and_document_ends() {
    let mut body = String::new();
    for i in 0..100 {
        body.push_str(&format!("{i}\n"));
    }
    let raw = format!("POST / HTTP/1.1\r\n\r\n{body}");
    let mut e = ed(raw.as_bytes());
    layout_view(&mut e, 40, 10);
    e.handle(&key(Key::PageDown));
    assert_eq!(e.status().line, 9);
    e.handle(&key_m(mods(true, false, false), Key::End));
    assert_eq!(e.cursor(), raw.len());
    let top = e.top;
    assert!(top.line > 90);
    e.handle(&key_m(mods(true, false, false), Key::Home));
    assert_eq!((e.cursor(), e.top), (0, layout::Anchor::default()));
    e.handle(&key(Key::End));
    assert_eq!(e.cursor(), 15);
}

#[test]
fn overlays_follow_edits() {
    let mut e = ed(GET);
    let id = find(GET, b"id=7") + 3;
    e.set_overlays(vec![Overlay {
        span: Span::new(id, id + 1),
        kind: OverlayKind::Insertion,
    }]);
    // Typing before the marker shifts it; typing at its start does not
    // extend it; typing inside grows it.
    e.set_cursor(0);
    type_str(&mut e, "XX");
    assert_eq!(e.overlays()[0].span, Span::new(id + 2, id + 3));
    e.set_cursor(id + 2);
    type_str(&mut e, "a");
    assert_eq!(e.overlays()[0].span, Span::new(id + 3, id + 4));
    assert_eq!(e.message().span_bytes(e.overlays()[0].span), b"7");
}

#[test]
fn status_reports_position_and_detection() {
    let mut e = ed(JSON_POST);
    e.set_cursor(find(JSON_POST, b"alice"));
    let st = e.status();
    assert_eq!((st.line, st.col), (7, 12));
    assert_eq!(st.detection, "JSON · ascii · CRLF");
    assert_eq!(
        st.position(),
        format!("Ln 7, Col 12 · offset {}", st.offset)
    );
}

// ---- performance ----------------------------------------------------------------------

#[test]
fn large_body_typing_defers_rehighlight_until_a_pause() {
    let mut raw = b"POST / HTTP/1.1\r\nContent-Type: application/json\r\n\r\n[".to_vec();
    while raw.len() < LIVE_HIGHLIGHT_BYTES + 1024 {
        raw.extend_from_slice(b"\"aaaaaaaa\",");
    }
    raw.extend_from_slice(b"1]");
    let mut e = ed(&raw);
    // Inside the first string value.
    let at = find(&raw, b"aaaa") + 1;
    e.set_cursor(at);
    type_str(&mut e, "zz");
    assert!(e.highlight_pending());
    let typed = |e: &Editor| highlight::syn_of(&e.runs, highlight::first_run(&e.runs, at), at);
    assert_eq!(typed(&e), Syn::JsonString);
    // The shifted runs still tile the buffer and match a rebuild after tick.
    let shifted = highlight::merge_adjacent(e.runs.clone());
    e.stale_since = Some(Instant::now() - RESTYLE_AFTER);
    assert!(e.tick());
    assert!(!e.highlight_pending());
    assert_eq!(e.runs, shifted);
    // Head edits rebuild the head's runs at once and shift the body's.
    e.set_cursor(find(&raw, b"application"));
    let ct = e.cursor();
    type_str(&mut e, "Q");
    assert!(e.highlight_pending());
    let head_end = e.message().body_span().start;
    let head_now: highlight::Runs = e
        .runs
        .iter()
        .copied()
        .take_while(|(s, _)| s.end <= head_end)
        .collect();
    assert_eq!(
        highlight::merge_adjacent(head_now),
        highlight::merge_adjacent(highlight::build_head(e.message())),
    );
    let syn_at =
        |e: &Editor, o: usize| highlight::syn_of(&e.runs, highlight::first_run(&e.runs, o), o);
    assert_eq!(syn_at(&e, ct), Syn::HttpHeaderValue);
    assert_eq!(syn_at(&e, at + 1), Syn::JsonString);
    // The whole message is re-highlighted once the job ran.
    e.stale_since = Some(Instant::now() - RESTYLE_AFTER);
    assert!(e.tick());
    assert!(!e.highlight_pending());
    assert_eq!(e.runs, highlight::build(e.message(), e.body.tokens));
}

/// A large body opened inside a tokio runtime (as in the app) shows
/// region-only runs at once and gets its body tokens from the background
/// job via `tick`; an edit in between makes the job's result stale.
#[test]
fn large_body_highlights_in_the_background() {
    // The job must not finish before the region-only asserts: under load
    // a free blocking thread could highlight 256 KiB before `ed` returns
    // (the old flake). The gated runtime holds its only blocking thread
    // until `gated.open()`, so the job stays queued until then.
    let gated = super::qa_tests::gated_runtime();
    let _g = gated.rt.enter();
    let mut raw = b"POST / HTTP/1.1\r\nContent-Type: application/json\r\n\r\n[".to_vec();
    while raw.len() < LIVE_HIGHLIGHT_BYTES + 1024 {
        raw.extend_from_slice(b"\"aaaaaaaa\",");
    }
    raw.extend_from_slice(b"1]");
    let at = find(&raw, b"aaaa");
    let wait = |e: &mut Editor| {
        let deadline = Instant::now() + Duration::from_secs(30);
        while e.highlight_pending() {
            assert!(e.next_deadline().is_some());
            // Skip the typing pause.
            e.stale_since = e.stale_since.map(|t| t.min(Instant::now() - RESTYLE_AFTER));
            e.tick();
            assert!(Instant::now() < deadline, "highlight never arrived");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let mut e = ed(&raw);
    assert!(e.highlight_pending());
    let syn_at =
        |e: &Editor, o: usize| highlight::syn_of(&e.runs, highlight::first_run(&e.runs, o), o);
    // Region-only: the head is coloured, the body is plain.
    assert_eq!(syn_at(&e, 0), Syn::HttpMethod);
    assert_eq!(syn_at(&e, at), Syn::Plain);
    // Typing before the job lands discards its (stale) result.
    let gen = e.gen;
    e.set_cursor(at + 1);
    type_str(&mut e, "z");
    assert_ne!(e.gen, gen);
    e.tick();
    assert_eq!(syn_at(&e, at), Syn::Plain);
    gated.open();
    wait(&mut e);
    assert_eq!(syn_at(&e, at), Syn::JsonString);
    assert_eq!(e.runs, highlight::build(e.message(), true));
    assert!(e.next_deadline().is_none());
}

/// Always-on guard for the QA perf findings (the full report is the
/// ignored `qa_perf_report`): opening a 2 MiB message inside a runtime does
/// not tokenize on the calling thread, and the first frame and a resize of
/// a single wrapped 2 MiB line lay out only what is visible (they took
/// 1–2 s in release before the lazy row cache). Budgets are on the UI
/// thread's CPU time (see [`Cost`]).
#[test]
fn large_open_first_frame_and_resize_budget() {
    let budget = if cfg!(debug_assertions) {
        Duration::from_millis(400)
    } else {
        Duration::from_millis(50)
    };
    // Gated: the job stays queued, so `highlight_pending` below cannot race.
    let gated = super::qa_tests::gated_runtime();
    let _g = gated.rt.enter();
    let mut raw = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n".to_vec();
    raw.extend(std::iter::repeat_n(b'[', 1024 * 1024));
    raw.extend(std::iter::repeat_n(b']', 1024 * 1024));
    let (mut e, open) = cost(|| ed(&raw));
    assert!(e.highlight_pending());
    e.handle(&Action::ToggleWrap);
    let ((), first) = cost(|| layout_view(&mut e, 120, 40));
    let ((), resize) = cost(|| layout_view(&mut e, 97, 40));
    e.set_cursor(raw.len() / 2);
    let ((), keystroke) = cost(|| {
        e.handle(&key(Key::Char('x')));
        layout_view(&mut e, 97, 40);
    });
    for (what, c) in [
        ("open", open),
        ("first frame", first),
        ("resize", resize),
        ("keystroke", keystroke),
    ] {
        c.within(what, budget);
    }
    gated.open();
}

/// What one UI-thread step cost. The budget bounds `cpu`, this thread's
/// CPU time, which a loaded machine does not inflate (wall time did: a
/// 124 ms "frame" at load 8 for ~20 ms of work). `wall` is held only to
/// [`HANG`], so a step that blocks instead of computing (waiting on a
/// background job burns no CPU) still fails.
#[derive(Debug, Clone, Copy)]
struct Cost {
    cpu: Duration,
    wall: Duration,
}

/// Wall-time bound for one UI step: "did not block", not a budget.
const HANG: Duration = Duration::from_secs(5);

/// Runs `f` on this thread and measures it.
fn cost<T>(f: impl FnOnce() -> T) -> (T, Cost) {
    let w = crate::testkit::cpu::Work::start();
    let out = f();
    let c = Cost {
        cpu: w.cpu(),
        wall: w.wall(),
    };
    (out, c)
}

impl Cost {
    /// Asserts the CPU budget and the hang bound.
    fn within(self, what: &str, budget: Duration) {
        assert!(
            self.cpu < budget,
            "{what}: {:?} CPU over the {budget:?} budget ({:?} wall)",
            self.cpu,
            self.wall
        );
        assert!(self.wall < HANG, "{what}: {:?} wall: blocked?", self.wall);
    }
}

/// The step with the most CPU time.
fn worst(costs: &[Cost]) -> Cost {
    costs.iter().copied().max_by_key(|c| c.cpu).unwrap_or(Cost {
        cpu: Duration::ZERO,
        wall: Duration::ZERO,
    })
}

#[test]
fn editor_stays_send_and_sync() {
    fn check<T: Send + Sync>() {}
    check::<Editor>();
}

fn big_json(lines: usize) -> Vec<u8> {
    let mut raw = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n[\n".to_vec();
    let mut i = 0;
    while raw.len() < 2 * 1024 * 1024 - 64 && i < lines {
        raw.extend_from_slice(
            format!("  {{\"id\": {i}, \"name\": \"user{i}\", \"tags\": [\"a\", \"b\"]}},\n")
                .as_bytes(),
        );
        i += 1;
    }
    raw.extend_from_slice(b"  {}\n]\n");
    raw
}

/// Worst frame (action + render) while scrolling a 2 MiB body, in UI-thread
/// CPU time (see [`Cost`]). Measured on the reference machine: ~1 ms
/// release, ~18 ms debug; a cost that grew with the body (a re-layout or
/// re-tokenize of 2 MiB per frame) is hundreds of ms in debug.
const FRAME_BUDGET: Duration = if cfg!(debug_assertions) {
    Duration::from_millis(120)
} else {
    Duration::from_millis(16)
};

/// Worst keystroke (edit + render) in a 2 MiB body: ~55 ms debug.
const KEY_BUDGET: Duration = if cfg!(debug_assertions) {
    Duration::from_millis(250)
} else {
    Duration::from_millis(40)
};

/// 2 MiB bodies must scroll smoothly: paging through a 2 MiB JSON response
/// and through a single 2 MiB line (wrapped), rendering every frame, then
/// typing into the large body. Cost per frame is bounded by the visible
/// rows, not the body size.
#[test]
fn two_mib_scroll_budget() {
    let raw = big_json(usize::MAX);
    assert!(raw.len() >= 2 * 1024 * 1024 - 128);
    let mut e = ed(&raw);
    layout_view(&mut e, 120, 40);
    let area = Rect::new(0, 0, 120, 40);
    let theme = Theme::dark();
    // Actions, then a render: one frame.
    let frame = |e: &mut Editor, actions: &[Action]| {
        cost(|| {
            for a in actions {
                e.handle(a);
            }
            let mut buf = Buffer::empty(area);
            let v = e.render(area, &mut buf, &theme, true);
            e.set_view(v);
        })
        .1
    };
    let mut frames = Vec::new();
    for _ in 0..200 {
        frames.push(frame(&mut e, &[key(Key::PageDown)]));
    }
    frames.push(frame(&mut e, &[key_m(mods(true, false, false), Key::End)]));
    let worst_frame = worst(&frames);
    worst_frame.within("worst frame", FRAME_BUDGET);

    // Typing near the end of the 2 MiB body: bytes are spliced and runs
    // shifted; re-tokenizing waits for a pause. Keystroke + frame budget.
    let keys: Vec<_> = "typing"
        .chars()
        .map(|c| frame(&mut e, &[key(Key::Char(c))]))
        .collect();
    let worst_key = worst(&keys);
    eprintln!("2 MiB: worst scroll frame {worst_frame:?}, worst keystroke {worst_key:?}");
    worst_key.within("worst keystroke", KEY_BUDGET);
    assert!(e.highlight_pending());

    // One 2 MiB line, soft-wrapped: the wrap layout is built once, then
    // every frame only touches visible rows.
    let mut raw = b"POST / HTTP/1.1\r\nContent-Type: text/plain\r\n\r\n".to_vec();
    raw.extend(std::iter::repeat_n(b'a', 2 * 1024 * 1024));
    let mut e = ed(&raw);
    e.handle(&Action::ToggleWrap);
    layout_view(&mut e, 120, 40);
    let mut frames = Vec::new();
    for _ in 0..50 {
        let scroll = Action::Scroll {
            at: at(10, 10),
            dir: ScrollDir::Down,
        };
        frames.push(frame(&mut e, &[scroll, key(Key::PageDown)]));
    }
    // The first frame may build the wrap cache; the rest must be cheap.
    worst(frames.get(1..).unwrap_or_default()).within("worst wrapped frame", FRAME_BUDGET);
}

/// Q4: Cast Settings writes only through this edit path — exactly the span
/// changes, the new bytes stay selected, one undo restores the old bytes
/// and selection; read-only buffers refuse.
#[test]
fn replace_selection_is_one_undoable_edit_of_exactly_the_span() {
    let raw = b"GET /s?q=%3Cscript%3E&x=1 HTTP/1.1\r\nHost: a\r\n\r\n";
    let mut ed = Editor::new(HttpMessage::request(raw.to_vec()));
    let span = Span::new(9, 21);
    ed.set_selection(span);
    assert_eq!(
        ed.replace_selection(span, b"%3Cb%3E"),
        EditorOutcome::Edited
    );
    let want = b"GET /s?q=%3Cb%3E&x=1 HTTP/1.1\r\nHost: a\r\n\r\n";
    assert_eq!(ed.message().as_bytes(), want);
    assert_eq!(ed.selected_bytes(), b"%3Cb%3E");
    assert_eq!(ed.undo(), EditorOutcome::Edited);
    assert_eq!(ed.message().as_bytes(), raw);
    assert_eq!(
        ed.replace_selection(span, b"%3Cscript%3E"),
        EditorOutcome::Handled
    );
    assert_eq!(
        ed.replace_selection(Span::new(40, 99), b"x"),
        EditorOutcome::Handled,
        "past the end changes nothing"
    );
    let mut ro = Editor::new(HttpMessage::request(raw.to_vec())).with_options(EditorOptions {
        read_only: true,
        ..EditorOptions::default()
    });
    assert_eq!(
        ro.replace_selection(span, b"x"),
        EditorOutcome::Rejected(Rejection::ReadOnly)
    );
    assert_eq!(ro.message().as_bytes(), raw);
}
// ---- K3: delete line --------------------------------------------------------

/// K3: Delete line removes the caret's whole line with its line end, as
/// one undo step; the caret lands where the next line now starts.
#[test]
fn k3_delete_line_removes_the_carets_line_with_its_line_end() {
    let mut e = ed(GET);
    let host = GET.windows(5).position(|w| w == b"Host:").unwrap();
    e.set_cursor(host + 7);
    assert_eq!(e.handle(&Action::DeleteLine), EditorOutcome::Edited);
    let want: Vec<u8> = GET
        .split_inclusive(|b| *b == b'\n')
        .filter(|l| !l.starts_with(b"Host:"))
        .flatten()
        .copied()
        .collect();
    assert_eq!(e.message().as_bytes(), want.as_slice());
    assert_eq!(e.cursor(), host, "at the start of what was the next line");
    assert!(e.selection().is_none());
    // One undo step brings the line back, byte for byte.
    assert_eq!(e.handle(&Action::Undo), EditorOutcome::Edited);
    assert_eq!(e.message().as_bytes(), GET);
    // Typing before it is its own undo step, not merged with the delete.
    e.set_cursor(host);
    e.handle(&key(Key::Char('X')));
    e.handle(&Action::DeleteLine);
    e.handle(&Action::Undo);
    assert!(
        e.message().as_bytes().windows(6).any(|w| w == b"XHost:"),
        "only the line delete was undone"
    );
}

/// K3: with a selection every line it touches goes, whole; a selection
/// that ends right after a line end does not take the next line.
#[test]
fn k3_delete_line_takes_every_line_the_selection_touches() {
    let raw = b"one\ntwo\nthree\nfour\n";
    let plain = || {
        Editor::new(HttpMessage::detect(raw.to_vec())).with_options(EditorOptions {
            mode: ViewMode::Text,
            ..EditorOptions::default()
        })
    };
    // From inside `two` to inside `three`.
    let mut e = plain();
    e.set_selection(Span::new(5, 10));
    assert_eq!(e.handle(&Action::DeleteLine), EditorOutcome::Edited);
    assert_eq!(e.message().as_bytes(), b"one\nfour\n");
    assert_eq!(e.cursor(), 4);
    e.handle(&Action::Undo);
    assert_eq!(e.message().as_bytes(), raw, "one undo step");
    // `two\n` selected exactly: `three` stays.
    let mut e = plain();
    e.set_selection(Span::new(4, 8));
    e.handle(&Action::DeleteLine);
    assert_eq!(e.message().as_bytes(), b"one\nthree\nfour\n");
    // The caret on a line end deletes that line, not the next.
    let mut e = plain();
    e.set_cursor(3);
    e.handle(&Action::DeleteLine);
    assert_eq!(e.message().as_bytes(), b"two\nthree\nfour\n");
    // The last line has no line end: its text goes, the line end before
    // it stays; an empty last line is nothing to delete.
    let mut e = Editor::new(HttpMessage::detect(b"a\nlast".to_vec())).with_options(EditorOptions {
        mode: ViewMode::Text,
        ..EditorOptions::default()
    });
    e.set_cursor(4);
    assert_eq!(e.handle(&Action::DeleteLine), EditorOutcome::Edited);
    assert_eq!(e.message().as_bytes(), b"a\n");
    assert_eq!(e.handle(&Action::DeleteLine), EditorOutcome::Handled);
    assert_eq!(e.message().as_bytes(), b"a\n");
}

/// K3: byte-exact on a buffer that is not UTF-8, CRLF and bare LF alike.
#[test]
fn k3_delete_line_is_byte_exact_on_non_utf8() {
    let raw: &[u8] = b"\xff\xfe one\r\n\x80\x81\xc3\r\ntail \xf0\x9f\n\xe9";
    let mut e = Editor::new(HttpMessage::detect(raw.to_vec())).with_options(EditorOptions {
        mode: ViewMode::Text,
        ..EditorOptions::default()
    });
    let second = raw.iter().position(|b| *b == 0x80).unwrap();
    e.set_cursor(second + 1);
    assert_eq!(e.handle(&Action::DeleteLine), EditorOutcome::Edited);
    assert_eq!(
        e.message().as_bytes(),
        b"\xff\xfe one\r\ntail \xf0\x9f\n\xe9".as_slice()
    );
    e.handle(&Action::Undo);
    assert_eq!(e.message().as_bytes(), raw);
}

/// K3: refused with the usual message on a read-only buffer and in the hex
/// view; the bytes are untouched.
#[test]
fn k3_delete_line_is_refused_on_read_only_buffers() {
    let mut e = ed(GET).with_options(EditorOptions {
        read_only: true,
        ..EditorOptions::default()
    });
    e.set_cursor(20);
    assert_eq!(
        e.handle(&Action::DeleteLine),
        EditorOutcome::Rejected(Rejection::ReadOnly)
    );
    assert_eq!(Rejection::ReadOnly.message(), "Read-only message");
    assert_eq!(e.message().as_bytes(), GET);

    let mut raw = b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\n\r\n".to_vec();
    let body = raw.len();
    raw.extend([0u8, 1, 2, b'\n', 0xff]);
    let mut e = ed(&raw);
    e.set_cursor(body + 1);
    assert_eq!(
        e.handle(&Action::DeleteLine),
        EditorOutcome::Rejected(Rejection::BinaryBody)
    );
    assert_eq!(e.message().as_bytes(), raw.as_slice());
}

/// K3: the action is in the editor's context menu (disabled with the
/// reason on a read-only buffer) and in the palette, and is bound to
/// `ctrl+k` (the user's explicit decision, 2026-12; `keybindings.md`
/// §3.11, `editor-vim.md`).
#[test]
fn k3_delete_line_is_in_the_menu_and_the_palette_and_bound_to_ctrl_k() {
    let e = ed(GET);
    let entries = crate::menu::editor_entries(&e, None);
    let item = |entries: &[crate::menu::Entry]| {
        entries.iter().find_map(|en| match en {
            crate::menu::Entry::Item(i) if i.action == Action::DeleteLine => Some(i.disabled),
            _ => None,
        })
    };
    assert_eq!(item(&entries), Some(None), "listed and enabled");
    let ro = ed(GET).with_options(EditorOptions {
        read_only: true,
        ..EditorOptions::default()
    });
    assert!(
        matches!(item(&crate::menu::editor_entries(&ro, None)), Some(Some(_))),
        "disabled with a reason"
    );
    assert_eq!(Action::DeleteLine.id(), "editor.delete_line");
    assert_eq!(Action::DeleteLine.title(), "Delete line");
    assert!(Action::all().contains(&Action::DeleteLine));
    let keymap = crate::keymap::Keymap::defaults().unwrap();
    let ctrl_k = KeyChord::new(
        Mods {
            ctrl: true,
            ..Mods::NONE
        },
        Key::Char('k'),
    );
    for chain in [
        vec![crate::keymap::Context::Editor],
        vec![
            crate::keymap::Context::Editor,
            crate::keymap::Context::Recast,
        ],
    ] {
        assert!(
            keymap
                .bindings_for(&Action::DeleteLine, &chain)
                .contains(&ctrl_k),
            "ctrl+k (user decision 2026-12)"
        );
    }
}

/// QA-2775 regression: `point_cells` walks the rows once and still finds
/// exactly the cells `offset_at_cell` maps into each span, wrapped,
/// scrolled and past the last row.
#[test]
fn point_cells_matches_the_per_cell_mapping() {
    let raw = b"POST /a HTTP/1.1\r\nHost: x\r\nContent-Length: 40\r\n\r\nalpha=1&beta=22&gamma=333&delta=4444&e=5";
    for (w, h, scroll) in [(20u16, 12u16, 0usize), (40, 6, 2), (12, 30, 1)] {
        let mut e = ed(raw);
        layout_view(&mut e, w, h);
        for _ in 0..scroll {
            e.handle(&Action::Scroll {
                at: at(1, 1),
                dir: ScrollDir::Down,
            });
        }
        layout_view(&mut e, w, h);
        let spans = [Span::new(0, 4), Span::new(50, 63), Span::new(70, raw.len())];
        let text = e.view.text;
        let mut want: Vec<(usize, Rect)> = Vec::new();
        for y in text.y..text.bottom() {
            let mut run: Option<(usize, u16)> = None;
            for x in text.x..text.right() {
                let here = e.offset_at_cell(x, y, false).and_then(|off| {
                    spans
                        .iter()
                        .position(|s| !s.is_empty() && s.start <= off && off < s.end)
                });
                match (run, here) {
                    (Some((i, _)), Some(c)) if i == c => {}
                    (prev, cur) => {
                        if let Some((i, sx)) = prev {
                            want.push((i, Rect::new(sx, y, x - sx, 1)));
                        }
                        run = cur.map(|i| (i, x));
                    }
                }
            }
            if let Some((i, sx)) = run {
                want.push((i, Rect::new(sx, y, text.right() - sx, 1)));
            }
        }
        assert!(!want.is_empty());
        assert_eq!(e.point_cells(&spans), want, "{w}x{h} scroll {scroll}");
    }
}
