//! The pretty view (P-DE-8): a layout of the same bytes. What is drawn,
//! that every offset maps back, and when the bytes are drawn as they are.

use hexe_core::http::{HttpMessage, Span};
use proptest::prelude::*;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

use super::{Editor, EditorOptions, EditorOutcome, Overlay, OverlayKind, PrettyMiss, Rejection};
use crate::action::Action;
use crate::theme::Theme;

const HEAD: &str = "POST / HTTP/1.1\r\nContent-Type: application/json\r\n\r\n";
const JSON: &str = r#"{"a":1,"b":[true,{"c":"x, y"}]}"#;

fn msg(body: &str) -> HttpMessage {
    HttpMessage::request(format!("{HEAD}{body}").into_bytes())
}

fn options(pretty: bool, wrap: bool) -> EditorOptions {
    EditorOptions {
        pretty,
        wrap,
        line_numbers: false,
        show_status: false,
        ..EditorOptions::default()
    }
}

fn pretty(body: &str) -> Editor {
    Editor::new(msg(body)).with_options(options(true, false))
}

fn rows(ed: &mut Editor, w: u16, h: u16) -> Vec<String> {
    let area = Rect::new(0, 0, w, h);
    let mut buf = Buffer::empty(area);
    let view = ed.render(area, &mut buf, &Theme::default(), true);
    ed.set_view(view);
    (0..h)
        .map(|y| {
            (0..w)
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect()
}

fn at(needle: &str) -> usize {
    HEAD.len() + JSON.find(needle).unwrap()
}

#[test]
fn json_is_drawn_indented_and_the_bytes_stay() {
    let mut ed = pretty(JSON);
    assert_eq!(
        rows(&mut ed, 40, 13)[3..],
        [
            "{",
            "  \"a\":1,",
            "  \"b\":[",
            "    true,",
            "    {",
            "      \"c\":\"x, y\"",
            "    }",
            "  ]",
            "}",
            "",
        ]
    );
    assert!(ed.pretty_shown());
    assert_eq!(ed.message().as_bytes(), msg(JSON).as_bytes());
    ed.set_options(options(false, false));
    assert_eq!(rows(&mut ed, 40, 5)[3], JSON);
}

#[test]
fn a_selection_is_the_same_bytes_in_both_views() {
    let mut ed = pretty(JSON);
    rows(&mut ed, 40, 13);
    // The cell of `"c"` in the pretty view is its byte in the message.
    let c = ed.offset_at_cell(6, 8, false).unwrap();
    assert_eq!(c, at("\"c\""));
    // The indentation is no byte: it points at the line's first.
    assert_eq!(ed.offset_at_cell(0, 8, false), Some(c));
    // Past the end of a line stays on the line.
    assert_eq!(ed.offset_at_cell(39, 4, false), Some(at(",\"b\"")));
    let sel = Span::new(at("\"b\""), at("true") + 4);
    ed.set_selection(sel);
    ed.set_options(options(false, false));
    assert_eq!(ed.selection(), Some(sel));
    assert_eq!(ed.selected_bytes(), br#""b":[true"#);
}

#[test]
fn a_span_covers_its_glyphs_and_not_the_indentation() {
    let mut ed = pretty(JSON);
    rows(&mut ed, 40, 13);
    let cells = ed.point_cells(&[Span::new(at("true"), at("true") + 4)]);
    assert_eq!(cells, [(0, Rect::new(4, 6, 4, 1))]);
}

#[test]
fn typing_is_refused_and_an_exact_replacement_is_not() {
    let mut ed = pretty(JSON);
    assert_eq!(
        ed.handle(&Action::Paste("x".into())),
        EditorOutcome::Rejected(Rejection::PrettyView)
    );
    assert_eq!(ed.message().as_bytes(), msg(JSON).as_bytes());
    let one = Span::new(at("1,"), at("1,") + 1);
    assert_eq!(ed.replace_selection(one, b"22"), EditorOutcome::Edited);
    assert!(rows(&mut ed, 40, 13).contains(&"  \"a\":22,".to_owned()));
    assert_eq!(ed.undo(), EditorOutcome::Edited);
    assert_eq!(ed.message().as_bytes(), msg(JSON).as_bytes());
}

#[test]
fn whitespace_of_its_own_is_hidden_and_stepped_over() {
    let body = "{\n\t\t\"a\": 1,\n\n\"b\": 2\n}\n";
    let mut ed = pretty(body);
    let drawn = rows(&mut ed, 40, 8);
    assert_eq!(drawn[3..7], ["{", "  \"a\": 1,", "  \"b\": 2", "}"]);
    let b = HEAD.len() + body.find("\"b\"").unwrap();
    let end_a = HEAD.len() + body.find(",").unwrap() + 1;
    ed.set_cursor(b);
    ed.handle(&Action::Key(crate::keymap::KeyChord::new(
        crate::keymap::Mods::NONE,
        crate::keymap::chord::Key::Left,
    )));
    assert_eq!(ed.cursor(), end_a);
    ed.handle(&Action::Key(crate::keymap::KeyChord::new(
        crate::keymap::Mods::NONE,
        crate::keymap::chord::Key::Right,
    )));
    assert_eq!(ed.cursor(), b);
}

#[test]
fn a_body_that_cannot_be_indented_is_drawn_raw_with_a_reason() {
    for (body, miss) in [
        (r#"{"a" 1}"#, PrettyMiss::Broken(HEAD.len() + 5)),
        (r#"{"a":"#, PrettyMiss::CutOff),
        ("", PrettyMiss::OtherKind),
    ] {
        let mut ed = pretty(body);
        assert_eq!(ed.pretty_miss(), Some(miss), "{body}");
        assert_eq!(rows(&mut ed, 40, 5)[3], body);
    }
    assert_eq!(
        pretty(r#"{"a":"#).status().hint.as_deref(),
        Some("Not pretty · the body is cut off")
    );
    let gz = HttpMessage::response(
        b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Encoding: gzip\r\n\r\n{}"
            .to_vec(),
    );
    let ed = Editor::new(gz).with_options(options(true, false));
    assert_eq!(ed.pretty_miss(), Some(PrettyMiss::Coded));
}

/// PLAYTESTFIX-5: a viewer that holds the first part of a long message says
/// that, and not that the body is cut off.
#[test]
fn a_viewers_part_is_not_called_a_cut_off_body() {
    let long = msg(&format!("[{}1]", "\"\\u00e9\",".repeat(400)));
    // Also where the cut lands inside an escape.
    for n in 1024..1040 {
        let ed = Editor::new(long.first_bytes(n)).with_options(options(true, false));
        assert_eq!(ed.pretty_miss(), Some(PrettyMiss::Part(n)));
        assert_eq!(
            ed.status().hint.as_deref(),
            Some("Not pretty · only the first 1 KiB are shown here")
        );
    }
}

/// A host asks for the deadline again when its timer fires: it is due then,
/// so the lines arrive without a key press (found in the real app).
#[tokio::test]
async fn the_deadline_of_a_running_layout_comes_due() {
    let mut ed = pretty(&format!("[{}1]", "1234567,".repeat(40_000)));
    for _ in 0..500 {
        let Some(at) = ed.next_deadline() else { break };
        tokio::time::sleep_until(at.into()).await;
        let now = std::time::Instant::now();
        assert!(ed.next_deadline().is_some_and(|d| d <= now), "never due");
        ed.tick();
    }
    assert!(ed.pretty_shown());
}

/// A large body is laid out by the background job and drawn raw until the
/// answer lands.
#[tokio::test]
async fn a_large_body_is_laid_out_off_the_ui_thread() {
    let body = format!("[{}1]", "1234567,".repeat(40_000));
    let mut ed = pretty(&body);
    assert!(!ed.pretty_shown());
    for _ in 0..500 {
        if ed.tick() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(ed.pretty_shown());
    // (The last column is the scroll bar's.)
    let row = rows(&mut ed, 40, 6)[4].clone();
    assert_eq!(row.trim_end_matches(['│', '█']).trim_end(), "  1234567,");
}

proptest! {
    /// Whatever the document, the width and the wrap: every glyph's cell
    /// maps back to its byte.
    #[test]
    fn every_cell_maps_back(
        keys in prop::collection::vec("[a-z]{1,12}", 1..6),
        wrap: bool,
        w in 6u16..60,
        // Empty insertion points take cells of their own and move no byte.
        points in prop::collection::vec(0usize..200, 0..6),
    ) {
        let members: Vec<String> = keys
            .iter()
            .map(|k| format!("\"{k}\":[\"{k}{k}\",{{\"n\":1}}]"))
            .collect();
        let body = format!("{{{}}}", members.join(","));
        let mut ed = Editor::new(msg(&body)).with_options(EditorOptions {
            mark_empty_points: true,
            ..options(true, wrap)
        });
        ed.set_overlays(
            points
                .iter()
                .map(|p| Overlay {
                    span: Span::empty(HEAD.len() + p % (body.len() + 1)),
                    kind: OverlayKind::Insertion,
                })
                .collect(),
        );
        let drawn = {
            let area = Rect::new(0, 0, w, 80);
            let mut buf = Buffer::empty(area);
            let view = ed.render(area, &mut buf, &Theme::default(), true);
            ed.set_view(view);
            buf
        };
        let bytes = ed.message().as_bytes().to_vec();
        let text = ed.view().text;
        for y in 0..80 {
            for x in 0..text.width {
                let symbol = drawn[(x, y)].symbol();
                if symbol == " " || !symbol.is_ascii() {
                    continue;
                }
                let off = ed.offset_at_cell(x, y, false).unwrap();
                prop_assert_eq!(symbol.as_bytes()[0], bytes[off], "cell {},{}", x, y);
            }
        }
    }
}
