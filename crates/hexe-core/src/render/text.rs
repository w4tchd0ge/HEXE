//! The `body` renderer ("Decoded body"): the R1-decoded body as text, or as
//! a hex dump when it is binary. Always available, renders every category;
//! it is what `auto` ends at and what an unavailable choice falls back to.
//!
//! Text is laid out with the editor's glyph rules ([`Glyphs`]): control
//! bytes, invalid UTF-8 and invisible or bidi characters become visible
//! escapes in [`TextStyle::Escape`], so a hostile body cannot emit terminal
//! sequences or reorder what is shown. At most [`TEXT_MAX_BYTES`] are shown
//! and lines are cut at [`MAX_LINE_BYTES`], each with a note.

use std::fmt::Write as _;

use tokio_util::sync::CancellationToken;

use super::{
    Availability, Category, Limits, RenderEnv, RenderError, RenderFuture, RenderInput,
    RenderOutput, Renderer, StyledText, TextLine, TextStyle, TEXT_MAX_BYTES,
};
use crate::http::display::{DisplayOptions, GlyphKind, Glyphs};
use crate::http::Span;

/// Id of the decoded-body renderer.
pub const TEXT_ID: &str = "body";

/// Longest line shown, bytes; the rest of the line is replaced by a note.
pub const MAX_LINE_BYTES: usize = 16 * 1024;

/// Bytes sniffed to tell text from binary.
const SNIFF: usize = 8 * 1024;

/// Bytes per hex dump row.
const HEX_ROW: usize = 16;

/// Lines between cancellation checks.
const CHECK_EVERY: usize = 1024;

/// Shows the decoded body as text or hex. See the [module docs](self).
#[derive(Debug, Clone, Copy, Default)]
pub struct TextRenderer;

impl Renderer for TextRenderer {
    fn id(&self) -> &'static str {
        TEXT_ID
    }

    fn name(&self) -> &'static str {
        "Decoded body"
    }

    fn categories(&self) -> &'static [Category] {
        &Category::ALL
    }

    fn needs_graphics(&self) -> bool {
        false
    }

    fn availability(&self, _env: &RenderEnv) -> Availability {
        Availability::Available
    }

    fn render(
        &self,
        input: RenderInput,
        _limits: &Limits,
        cancel: CancellationToken,
    ) -> RenderFuture {
        Box::pin(async move {
            let job = tokio::task::spawn_blocking(move || text_view(&input.body, &cancel));
            match job.await {
                Ok(Some(text)) => Ok(RenderOutput::Text(text)),
                Ok(None) => Err(RenderError::Cancelled),
                Err(e) => Err(RenderError::Failed(format!("text view failed: {e}"))),
            }
        })
    }
}

/// True if `bytes` look binary: a NUL, or more than one in ten bytes that
/// are control bytes (other than tab, LF, CR, FF, ESC) or invalid UTF-8.
pub fn looks_binary(bytes: &[u8]) -> bool {
    let sample = bytes.get(..SNIFF.min(bytes.len())).unwrap_or(bytes);
    if sample.contains(&0) {
        return true;
    }
    let mut odd = sample
        .iter()
        .filter(|&&b| (b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r' | 0x0c | 0x1b)) || b == 0x7f)
        .count();
    let mut chunks = sample.utf8_chunks().peekable();
    while let Some(chunk) = chunks.next() {
        let bad = chunk.invalid().len();
        // A character cut by the sample's end is not invalid.
        let cut = chunks.peek().is_none() && sample.len() < bytes.len();
        if !cut {
            odd += bad;
        }
    }
    odd * 10 > sample.len()
}

/// The text or hex view of `body` (first [`TEXT_MAX_BYTES`]); `None` if
/// cancelled.
pub fn text_view(body: &[u8], cancel: &CancellationToken) -> Option<StyledText> {
    if body.is_empty() {
        let mut l = TextLine::default();
        l.push("(empty body)", TextStyle::Muted);
        return Some(StyledText {
            lines: vec![l],
            cut: None,
            tabular: false,
        });
    }
    let shown = body.get(..TEXT_MAX_BYTES.min(body.len())).unwrap_or(body);
    let mut out = if looks_binary(body) {
        hex_view(shown, cancel)?
    } else {
        plain_view(shown, cancel)?
    };
    if body.len() > shown.len() {
        let mut l = TextLine::default();
        l.push(
            &format!(
                "… showing the first {} KiB of {} bytes",
                TEXT_MAX_BYTES / 1024,
                body.len()
            ),
            TextStyle::Muted,
        );
        l.shrink_to_fit();
        out.lines.push(l);
        out.cut = Some(format!(
            "{} of {}",
            super::human_size(TEXT_MAX_BYTES),
            super::human_size(body.len())
        ));
    }
    Some(out)
}

fn plain_view(text: &[u8], cancel: &CancellationToken) -> Option<StyledText> {
    styled_view(text, cancel, |_| TextStyle::Plain)
}

/// `text` as lines like the decoded-body view, each character in
/// `style_at(its byte offset)` (escapes always in [`TextStyle::Escape`]);
/// `None` if cancelled. No size cap of its own: callers cut first.
pub(super) fn styled_view(
    text: &[u8],
    cancel: &CancellationToken,
    mut style_at: impl FnMut(usize) -> TextStyle,
) -> Option<StyledText> {
    let mut lines = Vec::new();
    let opts = DisplayOptions::default();
    let mut start = 0;
    let mut n = 0usize;
    while start <= text.len() {
        n += 1;
        if n.is_multiple_of(CHECK_EVERY) && cancel.is_cancelled() {
            return None;
        }
        let rest = text.get(start..).unwrap_or_default();
        let len = rest.iter().position(|&b| b == b'\n').unwrap_or(rest.len());
        let next = start + len + 1;
        // CRLF: the CR belongs to the line break.
        let crlf = len > 0 && next <= text.len() && text.get(start + len - 1) == Some(&b'\r');
        let content = if crlf { len - 1 } else { len };
        let shown = content.min(MAX_LINE_BYTES);
        let mut line = TextLine::default();
        let mut cut = None;
        for g in Glyphs::new(text, Span::new(start, start + shown), 0, opts) {
            if g.span.end > start + shown {
                break;
            }
            match g.kind {
                GlyphKind::Char(c) => {
                    let mut buf = [0u8; 4];
                    line.push(c.encode_utf8(&mut buf), style_at(g.span.start));
                }
                GlyphKind::Tab => line.push(&" ".repeat(g.width), style_at(g.span.start)),
                GlyphKind::Byte(_) | GlyphKind::Hidden(_) => {
                    line.push(&g.text().to_string(), TextStyle::Escape);
                }
            }
            cut = Some(g.span.end);
        }
        let used = cut.map_or(0, |e| e - start);
        if content > used {
            line.push(
                &format!("  … {} more bytes on this line", content - used),
                TextStyle::Muted,
            );
        }
        line.shrink_to_fit();
        lines.push(line);
        if next > text.len() {
            break;
        }
        start = next;
    }
    // A final line break does not open an empty line.
    if text.ends_with(b"\n") && lines.last().is_some_and(TextLine::is_empty) {
        lines.pop();
    }
    lines.shrink_to_fit();
    Some(StyledText {
        lines,
        cut: None,
        tabular: false,
    })
}

fn hex_view(bytes: &[u8], cancel: &CancellationToken) -> Option<StyledText> {
    let mut lines = Vec::with_capacity(bytes.len().div_ceil(HEX_ROW));
    for (i, row) in bytes.chunks(HEX_ROW).enumerate() {
        if i.is_multiple_of(CHECK_EVERY) && cancel.is_cancelled() {
            return None;
        }
        let mut line = TextLine::default();
        line.push(&format!("{:08x}  ", i * HEX_ROW), TextStyle::Muted);
        let mut hex = String::with_capacity(HEX_ROW * 3 + 1);
        for (j, b) in row.iter().enumerate() {
            if j == HEX_ROW / 2 {
                hex.push(' ');
            }
            let _ = write!(hex, "{b:02x} ");
        }
        let pad = HEX_ROW * 3 + 1 - hex.len();
        hex.push_str(&" ".repeat(pad));
        line.push(&hex, TextStyle::Plain);
        let ascii: String = row
            .iter()
            .map(|&b| {
                if b.is_ascii_graphic() || b == b' ' {
                    char::from(b)
                } else {
                    '.'
                }
            })
            .collect();
        line.push(&format!(" |{ascii}|"), TextStyle::Muted);
        line.shrink_to_fit();
        lines.push(line);
    }
    // QA-141: a hex row is fixed-width and must not wrap in a narrow pane.
    Some(StyledText {
        lines,
        cut: None,
        tabular: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::display::is_hidden_char;
    use proptest::prelude::*;

    fn text(lines: &StyledText) -> Vec<String> {
        lines
            .lines
            .iter()
            .map(|l| l.spans.iter().map(|s| s.text.as_str()).collect())
            .collect()
    }

    fn view(b: &[u8]) -> StyledText {
        text_view(b, &CancellationToken::new()).expect("not cancelled")
    }

    #[test]
    fn text_lines_and_escapes() {
        let v = view(b"<h1>hi</h1>\r\nline\ttwo\n\x1b[31mred\xff\n");
        assert_eq!(
            text(&v),
            ["<h1>hi</h1>", "line    two", "\\x1b[31mred\\xff",]
        );
        let escapes: Vec<_> = v.lines[2]
            .spans
            .iter()
            .filter(|s| s.style == TextStyle::Escape)
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(escapes, ["\\x1b", "\\xff"]);
        // Bidi overrides are shown, not obeyed.
        let v = view("a\u{202e}b".as_bytes());
        assert_eq!(text(&v), ["a\\u{202e}b"]);
    }

    #[test]
    fn binary_is_hex() {
        let v = view(b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x01");
        assert_eq!(
            text(&v),
            [
                "00000000  89 50 4e 47 0d 0a 1a 0a  00 00 00 0d 49 48 44 52  |.PNG........IHDR|",
                "00000010  00 00 00 01                                       |....|",
            ]
        );
        assert!(!looks_binary(b"plain text\n\twith tab"));
        assert!(!looks_binary("ümlaut ✓".as_bytes()));
        assert!(looks_binary(b"\x01\x02\x03abcdefg"));
    }

    #[test]
    fn caps_and_notes() {
        let long = vec![b'a'; MAX_LINE_BYTES + 10];
        let v = view(&long);
        assert_eq!(v.lines.len(), 1);
        assert!(text(&v)[0].ends_with("… 10 more bytes on this line"));
        let big = vec![b'x'; TEXT_MAX_BYTES + 1];
        let v = view(&big);
        assert!(text(&v)
            .last()
            .is_some_and(|l| l.starts_with("… showing the first 256 KiB")));
        assert_eq!(text(&view(b"")), ["(empty body)"]);
        assert_eq!(text(&view(b"a\n\nb\n")), ["a", "", "b"]);
    }

    #[test]
    fn cancelled_views_stop() {
        let c = CancellationToken::new();
        c.cancel();
        let many = b"x\n".repeat(CHECK_EVERY * 2);
        assert!(text_view(&many, &c).is_none());
    }

    /// QA R2: the terminal attacks a body can carry come out as visible
    /// escapes, in text and in hex: CSI colours, OSC 52 clipboard writes
    /// (BEL and ST terminated), 8-bit C1 CSI (raw byte and as UTF-8), bidi
    /// overrides and isolates, zero-width characters.
    #[test]
    fn hostile_sequences_are_escaped() {
        let body = "a\x1b[2J\x1b]52;c;cGF3bmVk\x07b\x1b]52;p;eA==\x1b\\c\
                    \u{9b}31m\u{202e}d\u{2066}e\u{2069}\u{200b}f\u{feff}\r\n"
            .as_bytes()
            .iter()
            .copied()
            .chain(*b"\x9b2Jraw-c1\n")
            .collect::<Vec<u8>>();
        let v = view(&body);
        let all: String = text(&v).join("\n");
        for raw in ['\x1b', '\x07', '\u{9b}', '\u{202e}', '\u{2066}', '\u{200b}'] {
            assert!(!all.contains(raw), "{raw:?} leaked: {all:?}");
        }
        for l in text(&v) {
            assert!(!l.chars().any(is_hidden_char), "{l:?}");
        }
        assert!(all.contains("\\x1b]52;c;cGF3bmVk\\x07"), "{all:?}");
        assert!(all.contains("\\x9b2Jraw-c1"), "{all:?}");
        // The same bytes forced into the hex view: the ASCII column is dots.
        let mut bin = body.clone();
        bin.insert(0, 0);
        let v = view(&bin);
        for l in text(&v) {
            assert!(l.chars().all(|c| c.is_ascii_graphic() || c == ' '), "{l:?}");
        }
    }

    /// QA R2: the worst shapes at the 256 KiB cap stay bounded: one huge
    /// line is cut at 16 KiB, a body of line breaks makes at most one line
    /// per byte, and what the cache is charged covers the allocations
    /// (a line costs far more than its one byte of text).
    #[test]
    fn worst_case_shapes_are_bounded() {
        let huge = vec![b'x'; TEXT_MAX_BYTES * 4];
        let v = view(&huge);
        assert_eq!(v.lines.len(), 2, "one cut line and the size note");
        assert!(v.lines[0].len() < MAX_LINE_BYTES + 64);

        let tiny = b"a\n".repeat(TEXT_MAX_BYTES);
        let v = view(&tiny);
        assert!(v.lines.len() <= TEXT_MAX_BYTES / 2 + 1, "{}", v.lines.len());
        let cost = RenderOutput::Text(v.clone()).cost();
        let floor = v.lines.len()
            * (std::mem::size_of::<TextLine>() + std::mem::size_of::<super::super::TextSpan>());
        assert!(cost >= floor + v.lines.len() * 2 * crate::render::ALLOC_OVERHEAD);
        // Capacity is trimmed: a one-span line holds one span.
        assert!(v.lines.iter().all(|l| l.spans.capacity() == l.spans.len()));

        let escapes = vec![0x01u8; TEXT_MAX_BYTES];
        let v = view(&escapes);
        assert_eq!(v.lines.len(), TEXT_MAX_BYTES / HEX_ROW, "hex rows");
    }

    proptest! {
        /// Whatever the bytes, no drawn text holds a character the
        /// terminal would interpret.
        #[test]
        fn output_is_always_safe(body in prop::collection::vec(any::<u8>(), 0..2048)) {
            let v = view(&body);
            for l in &v.lines {
                for s in &l.spans {
                    prop_assert!(!s.text.chars().any(is_hidden_char), "{:?}", s.text);
                }
            }
        }
    }
}
