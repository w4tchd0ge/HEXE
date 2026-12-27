//! Whitespace-only XML reformatter behind `xml-beautify` and `xml-minify`.
//!
//! `quick-xml` only *tokenises*: every token is re-emitted from the raw
//! input bytes, so text, attribute values, CDATA, comments, processing
//! instructions and the DOCTYPE are kept byte for byte. Nothing is
//! unescaped, no entity is expanded and no DTD is read (the DOCTYPE is
//! copied as text), so external entities and entity-expansion bombs cannot
//! happen by construction. Bytes need not be UTF-8: names and text are
//! compared and copied as bytes.
//!
//! **Insignificant whitespace** is (1) a text node that is only whitespace
//! (space, tab, CR, LF) in an element that holds no other text and no
//! CDATA, or outside the root element, and (2) the whitespace between a tag's
//! name and attributes (minify only). An element that holds text or CDATA
//! directly is *mixed content*: its whole content is copied as written
//! (whitespace there is data), only comments may be dropped by the minifier
//! and tags normalised.
//!
//! Two passes over the input: the first marks which elements hold text and
//! which hold anything at all, and enforces [`MAX_XML_DEPTH`]; the second
//! writes the output through the cap. A document cut short (open elements
//! at the end) is formatted as far as it goes; a mismatched end tag or a
//! broken tag is an error with its byte offset.

use quick_xml::events::Event;
use quick_xml::Reader;

use super::common::{invalid, to_usize};
use crate::ops::{Capped, Cost, OpCx, OpError};

/// Deepest element nesting accepted.
pub(super) const MAX_XML_DEPTH: usize = 256;

/// Longest error message taken from the tokeniser (it may quote names).
const MAX_MESSAGE: usize = 120;

/// The UTF-8 byte-order mark.
const BOM: &[u8] = b"\xEF\xBB\xBF";

/// Bytes of input between two cancellation checks.
const CHECK_EVERY: usize = 64 * 1024;

/// Two linear passes, holding the element shapes (at most one per three
/// input bytes) and the tokeniser's stack of open names (at most the input).
pub(super) fn cost(input_len: usize) -> Cost {
    let linear = Cost::linear(input_len);
    Cost {
        work: linear.work.saturating_mul(2),
        memory: u64::try_from(input_len).unwrap_or(u64::MAX),
    }
}

/// What the reformatter writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode<'u> {
    /// One child per line, indented by this unit per level.
    Beautify(&'u [u8]),
    /// No insignificant whitespace; comments kept or dropped.
    Minify {
        /// Keep `<!-- … -->` comments.
        keep_comments: bool,
    },
}

/// What the first pass learnt about one element (by start-tag order).
#[derive(Debug, Clone, Copy, Default)]
struct Shape {
    /// Holds non-whitespace text or CDATA directly (mixed content).
    text: bool,
    /// Holds anything but whitespace text.
    children: bool,
}

/// One token: its kind and its raw span in the input.
struct Token<'a> {
    event: Event<'a>,
    start: usize,
    end: usize,
}

/// Tokenises `input`, calling `f` for every token in order. Fails on a
/// tokeniser error (offset and message) or nesting past [`MAX_XML_DEPTH`].
fn tokens<'a>(
    input: &'a [u8],
    cx: &OpCx<'_>,
    mut f: impl FnMut(Token<'a>, usize) -> Result<(), OpError>,
) -> Result<(), OpError> {
    // The tokeniser skips a UTF-8 byte-order mark and counts positions
    // after it; it is handed the bytes after every leading mark, so `base`
    // maps its positions back to the input's (the marks are a gap the
    // caller copies).
    let mut base = 0;
    while input.get(base..).is_some_and(|rest| rest.starts_with(BOM)) {
        base += BOM.len();
    }
    let mut reader = Reader::from_reader(input.get(base..).unwrap_or_default());
    let pos = |p: u64| to_usize(p).saturating_add(base);
    let mut depth = 0usize;
    let mut next_check = CHECK_EVERY;
    loop {
        let start = pos(reader.buffer_position());
        if start >= next_check {
            cx.check()?;
            next_check = start.saturating_add(CHECK_EVERY);
        }
        let event = match reader.read_event() {
            Ok(Event::Eof) => return Ok(()),
            Ok(event) => event,
            Err(e) => {
                let message: String = format!("not well-formed XML: {e}")
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(MAX_MESSAGE)
                    .collect();
                return Err(invalid(pos(reader.error_position()), message));
            }
        };
        let end = pos(reader.buffer_position());
        match event {
            Event::Start(_) => {
                depth += 1;
                if depth > MAX_XML_DEPTH {
                    return Err(invalid(
                        start,
                        format!("XML nested deeper than {MAX_XML_DEPTH}"),
                    ));
                }
            }
            Event::End(_) => depth = depth.saturating_sub(1),
            _ => {}
        }
        f(Token { event, start, end }, depth)?;
    }
}

/// True when `bytes` is only XML whitespace (or empty).
fn blank(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
}

/// `bytes` without leading and trailing XML whitespace.
fn trim(bytes: &[u8]) -> &[u8] {
    let is_ws = |b: &u8| matches!(b, b' ' | b'\t' | b'\r' | b'\n');
    let start = bytes.iter().position(|b| !is_ws(b)).unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|b| !is_ws(b))
        .map_or(start, |e| e + 1);
    bytes.get(start..end).unwrap_or_default()
}

/// First pass: the shape of every element, in start-tag order.
fn shapes(input: &[u8], cx: &OpCx<'_>) -> Result<Vec<Shape>, OpError> {
    let mut shapes: Vec<Shape> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    tokens(input, cx, |token, _| {
        let parent = open.last().copied();
        let mark = |shapes: &mut Vec<Shape>, text: bool| {
            if let Some(shape) = parent.and_then(|p| shapes.get_mut(p)) {
                shape.children = true;
                shape.text |= text;
            }
        };
        match token.event {
            Event::Start(_) => {
                mark(&mut shapes, false);
                open.push(shapes.len());
                shapes.push(Shape::default());
            }
            Event::End(_) => {
                open.pop();
            }
            Event::Text(t) => {
                if !blank(&t) {
                    mark(&mut shapes, true);
                }
            }
            Event::CData(_) => mark(&mut shapes, true),
            _ => mark(&mut shapes, false),
        }
        Ok(())
    })?;
    Ok(shapes)
}

/// A start, empty or end tag with the whitespace between its name and
/// attributes collapsed: one space between items, none around `=`, before
/// `>` or `/>`, or after `</name`. Quoted values are copied as written.
fn compact_tag(tag: &[u8], out: &mut Capped) -> Result<(), OpError> {
    let is_ws = |b: u8| matches!(b, b' ' | b'\t' | b'\r' | b'\n');
    let mut quote: Option<u8> = None;
    let mut pending_space = false;
    let mut last = 0u8;
    for (i, &b) in tag.iter().enumerate() {
        if let Some(q) = quote {
            out.push_byte(b)?;
            if b == q {
                quote = None;
            }
            last = b;
            continue;
        }
        if is_ws(b) {
            pending_space = true;
            continue;
        }
        let closes = b == b'>' || (b == b'/' && tag.get(i + 1) == Some(&b'>'));
        if pending_space && !closes && b != b'=' && last != b'=' {
            out.push_byte(b' ')?;
        }
        pending_space = false;
        if b == b'"' || b == b'\'' {
            quote = Some(b);
        }
        out.push_byte(b)?;
        last = b;
    }
    Ok(())
}

/// Reformats `input` (see the module docs) into at most `cx.limit` bytes.
pub(super) fn reformat(input: &[u8], mode: Mode<'_>, cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
    write(input, mode, None, cx)
}

/// Where [`Mode::Beautify`] would break the lines of `input`: the offset
/// each new line starts at and its nesting level, in input order, at most
/// `max` of them.
pub(super) fn breaks(input: &[u8], max: usize) -> Result<Vec<(usize, usize)>, OpError> {
    let mut found = Vec::new();
    write(
        input,
        Mode::Beautify(b""),
        Some((&mut found, max)),
        &OpCx::capped(usize::MAX),
    )?;
    Ok(found)
}

/// [`reformat`], noting every line start in `breaks` when it is given.
fn write(
    input: &[u8],
    mode: Mode<'_>,
    breaks: Option<(&mut Vec<(usize, usize)>, usize)>,
    cx: &OpCx<'_>,
) -> Result<Vec<u8>, OpError> {
    if input.is_empty() {
        return Ok(Vec::new());
    }
    let shapes = shapes(input, cx)?;
    let mut out = Capped::new(cx.limit, input.len());
    let mut w = Writer {
        out: &mut out,
        mode,
        first: true,
        breaks,
    };
    // Start-tag ordinal of the next element.
    let mut ordinal = 0usize;
    // Depth at which the current mixed-content element opened (copied as
    // written until it closes).
    let mut verbatim: Option<usize> = None;
    // For each open element outside mixed content: whether it holds
    // anything (an empty one closes on its own line).
    let mut open: Vec<bool> = Vec::new();
    let mut prev_end = 0usize;
    tokens(input, cx, |token, depth| {
        // Bytes the tokeniser skipped (a byte-order mark) are kept.
        if let Some(gap) = input.get(prev_end..token.start).filter(|g| !g.is_empty()) {
            w.out.push(gap)?;
        }
        prev_end = token.end;
        let raw = input.get(token.start..token.end).unwrap_or_default();
        if let Some(level) = verbatim {
            match token.event {
                Event::End(_) if depth < level => {
                    verbatim = None;
                    open.pop();
                    w.tag(raw)?;
                }
                Event::Start(_) => {
                    ordinal += 1;
                    w.tag(raw)?;
                }
                Event::Empty(_) | Event::End(_) => w.tag(raw)?,
                Event::Comment(_) if !w.keeps_comments() => {}
                _ => w.out.push(raw)?,
            }
            return Ok(());
        }
        match token.event {
            Event::Start(_) => {
                let shape = shapes.get(ordinal).copied().unwrap_or_default();
                ordinal += 1;
                w.line(depth.saturating_sub(1), token.start)?;
                w.tag(raw)?;
                open.push(shape.children);
                if shape.text {
                    verbatim = Some(depth);
                }
            }
            Event::End(_) => {
                if open.pop().unwrap_or(true) {
                    w.line(depth, token.start)?;
                }
                w.tag(raw)?;
            }
            Event::Empty(_) => {
                w.line(depth, token.start)?;
                w.tag(raw)?;
            }
            Event::Text(_) => {
                // Only outside the root (inside an element, text makes it
                // mixed content): whitespace there is insignificant.
                let text = trim(raw);
                if !text.is_empty() {
                    let lead = raw.len() - raw.trim_ascii_start().len();
                    w.line(depth, token.start.saturating_add(lead))?;
                    w.out.push(text)?;
                }
            }
            Event::Comment(_) if !w.keeps_comments() => {}
            _ => {
                w.line(depth, token.start)?;
                w.out.push(raw)?;
            }
        }
        Ok(())
    })?;
    if let Some(rest) = input.get(prev_end..).filter(|r| !r.is_empty()) {
        out.push(rest)?;
    }
    Ok(out.into_inner())
}

/// The output side of the second pass.
struct Writer<'o, 'u, 'b> {
    out: &'o mut Capped,
    mode: Mode<'u>,
    /// Nothing written yet (no line break before the first token).
    first: bool,
    /// The line starts found so far and how many are accepted.
    breaks: Option<(&'b mut Vec<(usize, usize)>, usize)>,
}

impl Writer<'_, '_, '_> {
    fn keeps_comments(&self) -> bool {
        match self.mode {
            Mode::Beautify(_) => true,
            Mode::Minify { keep_comments } => keep_comments,
        }
    }

    /// Starts a token at nesting `level`: a line break and indent when
    /// beautifying (none before the first token), nothing when minifying.
    /// `at` is the token's offset in the input.
    fn line(&mut self, level: usize, at: usize) -> Result<(), OpError> {
        if let Mode::Beautify(unit) = self.mode {
            if !self.first {
                if let Some((found, max)) = &mut self.breaks {
                    if found.len() >= *max {
                        return Err(OpError::OutputTooLarge { limit: *max });
                    }
                    found.push((at, level));
                }
                self.out.push_byte(b'\n')?;
                for _ in 0..level {
                    self.out.push(unit)?;
                }
            }
        }
        self.first = false;
        Ok(())
    }

    /// A tag: as written when beautifying, compacted when minifying.
    fn tag(&mut self, raw: &[u8]) -> Result<(), OpError> {
        self.first = false;
        match self.mode {
            Mode::Beautify(_) => self.out.push(raw),
            Mode::Minify { .. } => compact_tag(raw, self.out),
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    proptest! {
        /// The tokens tile the input after any leading byte-order marks:
        /// every byte is copied or dropped on purpose, never lost.
        #[test]
        fn token_spans_tile_the_input(
            boms in 0usize..3,
            body in prop_oneof![
                prop::collection::vec(any::<u8>(), 0..120),
                "[<>/=\"' a-z!?\\[\\]\\-\n&;]{0,80}".prop_map(String::into_bytes),
            ],
        ) {
            let mut input = BOM.repeat(boms);
            input.extend_from_slice(&body);
            let mut next = BOM.len() * boms;
            let ok = tokens(&input, &OpCx::capped(usize::MAX), |t, _| {
                assert_eq!(t.start, next, "a gap before a token");
                assert!(t.end > t.start, "an empty token");
                next = t.end;
                Ok(())
            });
            if ok.is_ok() {
                prop_assert_eq!(next, input.len());
            }
        }
    }
}
