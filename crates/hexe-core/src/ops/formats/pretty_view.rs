//! Where a pretty view breaks the lines of a JSON or XML body, without
//! writing a byte of it: the reformatters behind `json-beautify` and
//! `xml-beautify`, asked for their line starts instead of their output.
//!
//! A viewer that draws these lines over the original bytes shows an
//! indented document in which every glyph is still the byte it was, so a
//! caret, a selection or a search hit needs no translation back.
//!
//! The lines tile the body: each starts where the one before it ended,
//! counting the whitespace the document already had between them (which a
//! viewer hides, as it hides a line end).

use thiserror::Error;

use super::json_fmt::{self, JsonError};
use super::xml_fmt;
use crate::ops::OpError;

/// Largest body laid out.
pub const MAX_PRETTY_BYTES: usize = 4 * 1024 * 1024;
/// Most lines a layout may have.
pub const MAX_PRETTY_LINES: usize = 200_000;

/// The languages a pretty view knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrettyKind {
    /// Strict RFC 8259 JSON.
    Json,
    /// XML; an element that holds text is left as written.
    Xml,
}

/// One line of the view, as offsets into the body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrettyLine {
    /// First byte shown.
    pub start: usize,
    /// End of the bytes shown.
    pub end: usize,
    /// End of the whitespace after them: where the next line starts.
    pub next: usize,
    /// Nesting level.
    pub depth: usize,
}

/// Why a body has no pretty view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum PrettyError {
    /// Malformed at this offset of the body.
    #[error("malformed at byte {0}")]
    Broken(usize),
    /// It ends before it is complete.
    #[error("cut off")]
    CutOff,
    /// Nested deeper than the reformatters accept.
    #[error("nested too deep")]
    TooDeep,
    /// Over [`MAX_PRETTY_BYTES`] or [`MAX_PRETTY_LINES`].
    #[error("too large")]
    TooLarge,
}

/// The lines of `body` read as `kind`. One linear scan; the caller keeps
/// it off the UI thread for a large body.
pub fn pretty_lines(kind: PrettyKind, body: &[u8]) -> Result<Vec<PrettyLine>, PrettyError> {
    if body.len() > MAX_PRETTY_BYTES {
        return Err(PrettyError::TooLarge);
    }
    let breaks = match kind {
        PrettyKind::Json => json_fmt::breaks(body, MAX_PRETTY_LINES),
        PrettyKind::Xml => xml_fmt::breaks(body, MAX_PRETTY_LINES),
    }
    .map_err(|e| refusal(&e, body))?;
    let mut lines = Vec::with_capacity(breaks.len() + 1);
    let (mut start, mut depth) = (0, 0);
    for (at, level) in breaks {
        push(&mut lines, body, (start, at), depth, kind)?;
        (start, depth) = (at, level);
    }
    push(&mut lines, body, (start, body.len()), depth, kind)?;
    Ok(lines)
}

fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n')
}

/// Adds the bytes `start..next` at `depth`: one line, or more where they
/// hold a line end of their own (JSON whitespace around a `:`, the text of
/// an XML element; there the document's own indentation is kept).
fn push(
    lines: &mut Vec<PrettyLine>,
    body: &[u8],
    (mut start, next): (usize, usize),
    depth: usize,
    kind: PrettyKind,
) -> Result<(), PrettyError> {
    let seg = body.get(start..next).unwrap_or_default();
    let shown = seg.iter().rposition(|b| !is_ws(*b)).map_or(0, |i| i + 1);
    let end = start + shown;
    let mut own = false;
    while let Some(i) = body
        .get(start..end)
        .and_then(|s| s.iter().position(|b| *b == b'\n'))
    {
        let lf = start + i;
        let line_end = if lf > start && body.get(lf - 1) == Some(&b'\r') {
            lf - 1
        } else {
            lf
        };
        let mut after = lf + 1;
        if kind == PrettyKind::Json {
            while after < end && body.get(after).copied().is_some_and(is_ws) {
                after += 1;
            }
        }
        add(lines, start, line_end, after, if own { 0 } else { depth })?;
        own = kind == PrettyKind::Xml;
        start = after;
    }
    add(lines, start, end, next, if own { 0 } else { depth })
}

fn add(
    lines: &mut Vec<PrettyLine>,
    start: usize,
    end: usize,
    next: usize,
    depth: usize,
) -> Result<(), PrettyError> {
    if lines.len() > MAX_PRETTY_LINES {
        return Err(PrettyError::TooLarge);
    }
    lines.push(PrettyLine {
        start,
        end,
        next,
        depth,
    });
    Ok(())
}

/// What a reformatter's refusal means for a viewer.
fn refusal(e: &OpError, body: &[u8]) -> PrettyError {
    let at = match e {
        OpError::OutputTooLarge { .. } => return PrettyError::TooLarge,
        OpError::Json(JsonError::TooDeep { .. }) => return PrettyError::TooDeep,
        OpError::Json(JsonError::Syntax { offset, .. }) => *offset,
        OpError::Invalid { offset, message } => {
            if message.contains("nested deeper") {
                return PrettyError::TooDeep;
            }
            *offset
        }
        _ => 0,
    };
    let rest = body.get(at..).unwrap_or_default();
    let word_cut = !rest.is_empty()
        && [&b"true"[..], b"false", b"null"]
            .iter()
            .any(|w| w.starts_with(rest));
    if rest.is_empty() || word_cut {
        PrettyError::CutOff
    } else {
        PrettyError::Broken(at)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    /// The view as text, two spaces a level.
    fn drawn(kind: PrettyKind, body: &str) -> String {
        pretty_lines(kind, body.as_bytes())
            .unwrap()
            .iter()
            .map(|l| format!("{}{}", "  ".repeat(l.depth), &body[l.start..l.end]))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn json_err(body: &str) -> PrettyError {
        pretty_lines(PrettyKind::Json, body.as_bytes()).unwrap_err()
    }

    #[test]
    fn json_breaks_where_the_beautifier_does_and_adds_no_byte() {
        assert_eq!(
            drawn(PrettyKind::Json, r#"{"a":1,"b":[true,{}],"c":"x, {y}"}"#),
            "{\n  \"a\":1,\n  \"b\":[\n    true,\n    {}\n  ],\n  \"c\":\"x, {y}\"\n}"
        );
        // A document that is already indented looks the same, whatever its
        // own whitespace was.
        assert_eq!(
            drawn(PrettyKind::Json, "\r\n{\r\n\t\"a\":\n 1 ,\n\n\"b\":2}\n"),
            "\n{\n  \"a\":\n  1 ,\n  \"b\":2\n}"
        );
        assert_eq!(drawn(PrettyKind::Json, "42"), "42");
    }

    #[test]
    fn xml_breaks_between_elements_and_leaves_text_alone() {
        assert_eq!(
            drawn(
                PrettyKind::Xml,
                "<a><b x=\"1\">t <i>u</i></b><c/><d></d></a>"
            ),
            "<a>\n  <b x=\"1\">t <i>u</i></b>\n  <c/>\n  <d></d>\n</a>"
        );
        assert_eq!(
            drawn(PrettyKind::Xml, "<a><p>one\n   two</p></a>"),
            "<a>\n  <p>one\n   two</p>\n</a>"
        );
    }

    #[test]
    fn refusals_say_what_is_wrong() {
        assert_eq!(json_err(r#"{"a" 1}"#), PrettyError::Broken(5));
        for cut in ["", "{", r#"{"a":"#, r#"{"a":"b"#, r#"{"a":1"#, "[tr", "[1,"] {
            assert_eq!(json_err(cut), PrettyError::CutOff, "{cut}");
        }
        assert_eq!(json_err(&"[".repeat(300)), PrettyError::TooDeep);
        assert_eq!(
            json_err(&" ".repeat(MAX_PRETTY_BYTES + 1)),
            PrettyError::TooLarge
        );
        let many = format!("[{}1]", "1,".repeat(MAX_PRETTY_LINES));
        assert_eq!(json_err(&many), PrettyError::TooLarge);
        let deep = "<a>".repeat(300);
        assert_eq!(
            pretty_lines(PrettyKind::Xml, deep.as_bytes()),
            Err(PrettyError::TooDeep)
        );
    }

    /// Every byte belongs to exactly one line, and only whitespace is
    /// hidden: what makes an offset in the view an offset in the body.
    fn assert_tiles(body: &[u8], lines: &[PrettyLine]) {
        let mut at = 0;
        for l in lines {
            assert_eq!(l.start, at);
            assert!(l.start <= l.end && l.end <= l.next);
            assert!(body[l.end..l.next].iter().copied().all(is_ws));
            assert!(!body[l.start..l.end].contains(&b'\n'));
            at = l.next;
        }
        assert_eq!(at, body.len());
    }

    proptest! {
        #[test]
        fn lines_tile_whatever_is_accepted(
            json in "[\\[\\]{}\",:0-9a \\n\\r\\t]{0,40}",
            xml in "[<>/=\"' a-c\\-\n&;!?]{0,60}",
            raw in prop::collection::vec(any::<u8>(), 0..80),
        ) {
            for body in [json.as_bytes(), xml.as_bytes(), raw.as_slice()] {
                for kind in [PrettyKind::Json, PrettyKind::Xml] {
                    if let Ok(lines) = pretty_lines(kind, body) {
                        assert_tiles(body, &lines);
                    }
                }
            }
        }

        #[test]
        fn an_xml_document_tiles(
            parts in prop::collection::vec(
                ("[a-c]{1,3}", "[ \n\t]{0,3}", "[x-z &;]{0,4}", 0usize..5),
                0..10,
            ),
        ) {
            let inner: String = parts
                .iter()
                .map(|(name, ws, text, kind)| {
                    let text = text.replace('&', "&amp;");
                    match kind {
                        0 => format!("{ws}<{name}/>"),
                        1 => format!("{ws}<{name} k=\"{name}\">{text}</{name}>"),
                        2 => format!("<{name}>{ws}<b>{text}</b>{ws}</{name}>"),
                        3 => format!("{ws}<!-- {name} -->"),
                        _ => format!("<![CDATA[{name}{ws}<]]>"),
                    }
                })
                .collect();
            let body = format!("<?xml version=\"1.0\"?><r>{inner}</r>");
            let lines = pretty_lines(PrettyKind::Xml, body.as_bytes());
            prop_assert!(lines.is_ok(), "{body}: {lines:?}");
            assert_tiles(body.as_bytes(), &lines.unwrap_or_default());
        }

        #[test]
        fn a_document_tiles_and_matches_the_beautifier(
            items in prop::collection::vec(("[a-z]{1,4}", 0u32..999), 1..12),
        ) {
            let members: Vec<String> = items.iter().map(|(k, v)| format!("\"{k}\":[{v}]")).collect();
            let body = format!("{{{}}}", members.join(","));
            let lines = pretty_lines(PrettyKind::Json, body.as_bytes()).unwrap();
            assert_tiles(body.as_bytes(), &lines);
            let full = json_fmt::reformat(
                body.as_bytes(),
                json_fmt::Layout::Pretty(b"  "),
                usize::MAX,
            )
            .unwrap();
            let want = String::from_utf8(full).unwrap().replace("\": ", "\":");
            prop_assert_eq!(drawn(PrettyKind::Json, &body), want);
        }
    }
}
