//! Display view of raw message bytes: byte offsets ↔ (line, display column).
//!
//! Raw bytes stay authoritative; this module only describes how they are
//! *shown*, so an editor can map a cursor, a click or a selection between the
//! screen and exact byte offsets (checklist C3, QA C1 #1).
//!
//! # Lines
//!
//! [`LineIndex`] splits a buffer on LF. A CR directly before the LF belongs to
//! the terminator ([`LineEnding::Crlf`]): CRLF is displayed as one line break
//! but stays in the bytes. A lone CR is ordinary content (shown escaped), as
//! in the HTTP parser.
//!
//! # Glyphs
//!
//! [`Glyphs`] walks one line's content and yields a [`Glyph`] per display
//! unit, each covering an exact byte span:
//!
//! * a printable character, drawn as itself, one or two cells wide
//!   (`unicode-width`; CJK and emoji are two);
//! * a tab, expanded to the next tab stop ([`DisplayOptions::tab_width`]);
//! * a byte that is not part of valid UTF-8, or an ASCII control byte, shown
//!   as the 4-cell escape `\xNN`, one glyph **per byte**;
//! * a valid but invisible or terminal-unsafe character (C1 controls,
//!   zero-width and bidi formatting characters, BOM, line/paragraph
//!   separators, combining marks), shown as `\u{XXXX}`.
//!
//! Escapes are chosen over U+FFFD on purpose: every byte keeps its own glyph,
//! so the byte ↔ glyph map is 1:1 and a security tester sees exactly which
//! bytes are on the wire (two different invalid bytes never look alike, and
//! a bidi override cannot reorder what the terminal shows). An escape is
//! distinguishable from the same literal text only by style (the editor
//! draws escapes in the `control` colour); the display text is never parsed
//! back, edits always go to the bytes.
//!
//! # Cursor positions
//!
//! Valid cursor offsets are glyph boundaries: glyph starts, line content ends
//! and line starts. An offset inside a multi-byte character or between the
//! CR and LF of a CRLF is not a boundary; [`LineIndex::snap`] moves it back to
//! the boundary before it. For every boundary `b`,
//! `offset_at(pos_of(b)) == b`.

use std::fmt;

use unicode_width::UnicodeWidthChar;

use super::parse::{Line, LineEnding};
use super::span::Span;

/// Default tab stop distance in cells.
pub const DEFAULT_TAB_WIDTH: usize = 4;

/// Largest accepted tab width; larger values are clamped.
pub const MAX_TAB_WIDTH: usize = 16;

/// Cells taken by a `\xNN` byte escape.
pub const BYTE_ESCAPE_WIDTH: usize = 4;

/// How bytes are laid out for display.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DisplayOptions {
    /// Distance between tab stops in cells (clamped to `1..=MAX_TAB_WIDTH`).
    pub tab_width: usize,
}

impl Default for DisplayOptions {
    fn default() -> Self {
        Self {
            tab_width: DEFAULT_TAB_WIDTH,
        }
    }
}

impl DisplayOptions {
    /// The tab width actually used.
    pub fn effective_tab_width(&self) -> usize {
        self.tab_width.clamp(1, MAX_TAB_WIDTH)
    }
}

/// What one [`Glyph`] shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GlyphKind {
    /// A printable character drawn as itself.
    Char(char),
    /// A tab, drawn as spaces up to the next tab stop.
    Tab,
    /// A byte that is not valid UTF-8, or an ASCII control byte: `\xNN`.
    Byte(u8),
    /// A valid but invisible or terminal-unsafe character: `\u{XXXX}`.
    Hidden(char),
}

impl GlyphKind {
    /// True for the escaped kinds ([`GlyphKind::Byte`], [`GlyphKind::Hidden`]).
    pub const fn is_escape(&self) -> bool {
        matches!(self, Self::Byte(_) | Self::Hidden(_))
    }
}

/// One display unit and the exact bytes it stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Glyph {
    /// The bytes shown (never empty).
    pub span: Span,
    /// Display column of the first cell, counted from the line start.
    pub col: usize,
    /// Cells taken (at least 1).
    pub width: usize,
    /// What is shown.
    pub kind: GlyphKind,
}

impl Glyph {
    /// The text drawn for this glyph: the character, `width` spaces for a
    /// tab, or the escape sequence.
    pub fn text(&self) -> GlyphText {
        GlyphText {
            kind: self.kind,
            width: self.width,
        }
    }

    /// Column just past the glyph.
    pub const fn end_col(&self) -> usize {
        self.col + self.width
    }
}

/// [`fmt::Display`] of a glyph's drawn text (see [`Glyph::text`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlyphText {
    kind: GlyphKind,
    width: usize,
}

impl fmt::Display for GlyphText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            GlyphKind::Char(c) => write!(f, "{c}"),
            GlyphKind::Tab => write!(f, "{:1$}", "", self.width),
            GlyphKind::Byte(b) => write!(f, "\\x{b:02x}"),
            GlyphKind::Hidden(c) => write!(f, "\\u{{{:x}}}", u32::from(c)),
        }
    }
}

/// True for characters that must not be drawn raw: controls, zero-width,
/// bidi and other formatting characters, and anything without a terminal
/// width of 1 or 2.
pub fn is_hidden_char(c: char) -> bool {
    if c.is_control() {
        return true;
    }
    if is_invisible_format(c) {
        return true;
    }
    !matches!(c.width(), Some(1 | 2))
}

/// True for a combining mark: zero width, but neither a control nor a
/// zero-width, bidi or other formatting character. [`is_hidden_char`]
/// escapes these too (the editor maps bytes to glyphs 1:1); text views
/// may draw a few after a base character (R4 `html.text`).
pub fn is_combining_mark(c: char) -> bool {
    !c.is_control() && !is_invisible_format(c) && c.width() == Some(0)
}

/// Zero-width, bidi and other formatting characters that spoof or hide
/// text.
fn is_invisible_format(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{2028}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{E0000}'..='\u{E007F}'
    )
}

/// Cells taken by the `\u{…}` escape of `c`.
fn hidden_width(c: char) -> usize {
    let mut digits = 1;
    let mut v = u32::from(c) >> 4;
    while v > 0 {
        digits += 1;
        v >>= 4;
    }
    4 + digits
}

/// Length of the UTF-8 sequence a lead byte announces (0 if not a lead).
const fn utf8_len(lead: u8) -> usize {
    match lead {
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => 0,
    }
}

/// Decodes the character starting at `pos` if `buf[pos..end]` begins with a
/// complete, valid multi-byte UTF-8 sequence.
fn decode_at(buf: &[u8], pos: usize, end: usize) -> Option<(char, usize)> {
    let n = utf8_len(*buf.get(pos)?);
    if n == 0 || pos + n > end {
        return None;
    }
    let s = std::str::from_utf8(buf.get(pos..pos + n)?).ok()?;
    s.chars().next().map(|c| (c, n))
}

/// Iterator over the glyphs of one line's content (see the module docs).
#[derive(Debug, Clone)]
pub struct Glyphs<'a> {
    buf: &'a [u8],
    pos: usize,
    end: usize,
    col: usize,
    tab: usize,
}

impl<'a> Glyphs<'a> {
    /// Glyphs of `span` in `buf`, the first starting at display column
    /// `start_col`. `span` should lie within one line's content and start on
    /// a glyph boundary (a line start, or a position a previous walk
    /// reported, with the column it reported); it is clamped to the buffer.
    pub fn new(buf: &'a [u8], span: Span, start_col: usize, opts: DisplayOptions) -> Self {
        let end = span.end.min(buf.len());
        Self {
            buf,
            pos: span.start.min(end),
            end,
            col: start_col,
            tab: opts.effective_tab_width(),
        }
    }

    /// Byte offset of the next glyph (or the end).
    pub fn offset(&self) -> usize {
        self.pos
    }

    /// Display column of the next glyph (or of the end).
    pub fn col(&self) -> usize {
        self.col
    }
}

impl Iterator for Glyphs<'_> {
    type Item = Glyph;

    fn next(&mut self) -> Option<Glyph> {
        if self.pos >= self.end {
            return None;
        }
        let b = *self.buf.get(self.pos)?;
        let (len, width, kind) = if b < 0x80 {
            match b {
                b'\t' => (1, self.tab - self.col % self.tab, GlyphKind::Tab),
                0x00..=0x1F | 0x7F => (1, BYTE_ESCAPE_WIDTH, GlyphKind::Byte(b)),
                _ => (1, 1, GlyphKind::Char(char::from(b))),
            }
        } else {
            match decode_at(self.buf, self.pos, self.end) {
                Some((c, n)) if is_hidden_char(c) => (n, hidden_width(c), GlyphKind::Hidden(c)),
                Some((c, n)) => (n, c.width().unwrap_or(1).max(1), GlyphKind::Char(c)),
                None => (1, BYTE_ESCAPE_WIDTH, GlyphKind::Byte(b)),
            }
        };
        let g = Glyph {
            span: Span::new(self.pos, self.pos + len),
            col: self.col,
            width,
            kind,
        };
        self.pos += len;
        self.col += width;
        Some(g)
    }
}

/// A cursor position on screen terms: logical line and display column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct DisplayPos {
    /// Zero-based line index.
    pub line: usize,
    /// Zero-based display column from the start of the line.
    pub col: usize,
}

/// Line starts of a buffer, kept in step with edits (see the module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineIndex {
    /// Offset of each line's first byte; always starts with 0.
    starts: Vec<usize>,
    /// Buffer length the index describes.
    len: usize,
}

/// Offsets just past every LF in `bytes`, shifted by `base`.
fn lf_starts(bytes: &[u8], base: usize) -> impl Iterator<Item = usize> + '_ {
    bytes
        .iter()
        .enumerate()
        .filter(|(_, b)| **b == b'\n')
        .map(move |(i, _)| base + i + 1)
}

impl LineIndex {
    /// Indexes `buf`.
    pub fn new(buf: &[u8]) -> Self {
        let mut starts = Vec::with_capacity(buf.len() / 32 + 1);
        starts.push(0);
        starts.extend(lf_starts(buf, 0));
        Self {
            starts,
            len: buf.len(),
        }
    }

    /// Number of lines (at least 1: an empty buffer is one empty line).
    pub fn line_count(&self) -> usize {
        self.starts.len()
    }

    /// Length of the buffer this index describes.
    pub fn buffer_len(&self) -> usize {
        self.len
    }

    /// Start offset of line `line`, if it exists.
    pub fn line_start(&self, line: usize) -> Option<usize> {
        self.starts.get(line).copied()
    }

    /// Line `line` of `buf` (content and terminator), if it exists.
    pub fn line(&self, buf: &[u8], line: usize) -> Option<Line> {
        let start = *self.starts.get(line)?;
        let len = self.len.min(buf.len());
        let next = self.starts.get(line + 1).copied().unwrap_or(len).min(len);
        if next > start && buf.get(next - 1) == Some(&b'\n') {
            let lf = next - 1;
            if lf > start && buf.get(lf - 1) == Some(&b'\r') {
                return Some(Line {
                    content: Span::new(start, lf - 1),
                    ending: Span::new(lf - 1, next),
                    line_ending: LineEnding::Crlf,
                });
            }
            return Some(Line {
                content: Span::new(start, lf),
                ending: Span::new(lf, next),
                line_ending: LineEnding::Lf,
            });
        }
        Some(Line {
            content: Span::new(start, next.max(start)),
            ending: Span::empty(next.max(start)),
            line_ending: LineEnding::Missing,
        })
    }

    /// The line containing `offset` (offsets past the end count as the last
    /// line). An offset inside a terminator belongs to that line.
    pub fn line_of(&self, offset: usize) -> usize {
        let offset = offset.min(self.len);
        self.starts
            .partition_point(|&s| s <= offset)
            .saturating_sub(1)
    }

    /// Updates the index after `old` (in the previous buffer) was replaced
    /// by `new_len` bytes; `new_buf` is the buffer after the edit. Costs
    /// `O(new_len + lines)`, not a rescan.
    pub fn apply_edit(&mut self, new_buf: &[u8], old: Span, new_len: usize) {
        let old_end = old.end.min(self.len);
        let old_start = old.start.min(old_end);
        // Starts inside (old_start, old_end] came from LFs in the removed
        // bytes; starts after old_end shift by the length change.
        let lo = self.starts.partition_point(|&s| s <= old_start);
        let hi = self.starts.partition_point(|&s| s <= old_end);
        let inserted = new_buf
            .get(old_start..old_start.saturating_add(new_len))
            .unwrap_or_default();
        let fresh: Vec<usize> = lf_starts(inserted, old_start).collect();
        let removed = old_end - old_start;
        let new_total = self.len - removed + new_len;
        let tail = self.starts.split_off(hi);
        self.starts.truncate(lo);
        self.starts.extend(fresh);
        self.starts
            .extend(tail.into_iter().map(|s| s - removed + new_len));
        self.len = new_total;
        if new_total != new_buf.len() {
            // The caller's arithmetic disagrees with the buffer: rebuild
            // rather than keep a wrong index.
            *self = Self::new(new_buf);
        }
    }

    /// Moves `offset` back to the nearest glyph boundary at or before it
    /// (see the module docs). Offsets past the end clamp to the end.
    pub fn snap(&self, buf: &[u8], offset: usize) -> usize {
        let len = self.len.min(buf.len());
        let offset = offset.min(len);
        if offset == 0 {
            return 0;
        }
        // Between the CR and LF of a CRLF.
        if buf.get(offset - 1) == Some(&b'\r') && buf.get(offset) == Some(&b'\n') {
            return offset - 1;
        }
        // Inside a valid multi-byte character: a lead byte up to 3 back
        // whose sequence decodes and covers `offset`. Glyph segmentation
        // agrees: a valid sequence is always one glyph, and a lead byte is
        // never a continuation, so no earlier glyph can cover it.
        if buf.get(offset).is_some_and(|b| (0x80..0xC0).contains(b)) {
            for k in 1..=3 {
                let Some(p) = offset.checked_sub(k) else {
                    break;
                };
                if let Some((_, n)) = decode_at(buf, p, len) {
                    if p + n > offset {
                        return p;
                    }
                    break;
                }
            }
        }
        offset
    }

    /// Display position of `offset` (snapped to a boundary first).
    pub fn pos_of(&self, buf: &[u8], offset: usize, opts: DisplayOptions) -> DisplayPos {
        let offset = self.snap(buf, offset);
        let line = self.line_of(offset);
        let Some(l) = self.line(buf, line) else {
            return DisplayPos { line, col: 0 };
        };
        let until = offset.min(l.content.end);
        let mut g = Glyphs::new(buf, Span::new(l.content.start, until), 0, opts);
        g.by_ref().for_each(drop);
        DisplayPos { line, col: g.col() }
    }

    /// Offset shown at `pos`: the start of the glyph covering that column,
    /// or the line's content end if the column is past it. Lines past the
    /// end clamp to the last line.
    pub fn offset_at(&self, buf: &[u8], pos: DisplayPos, opts: DisplayOptions) -> usize {
        let line = pos.line.min(self.line_count().saturating_sub(1));
        let Some(l) = self.line(buf, line) else {
            return self.len.min(buf.len());
        };
        Glyphs::new(buf, l.content, 0, opts)
            .find(|g| g.end_col() > pos.col)
            .map_or(l.content.end, |g| g.span.start)
    }

    /// Display width of line `line` in cells.
    pub fn line_width(&self, buf: &[u8], line: usize, opts: DisplayOptions) -> usize {
        let Some(l) = self.line(buf, line) else {
            return 0;
        };
        let mut g = Glyphs::new(buf, l.content, 0, opts);
        g.by_ref().for_each(drop);
        g.col()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const O: DisplayOptions = DisplayOptions { tab_width: 4 };

    fn glyphs(buf: &[u8]) -> Vec<(Span, usize, usize, String)> {
        Glyphs::new(buf, Span::new(0, buf.len()), 0, O)
            .map(|g| (g.span, g.col, g.width, g.text().to_string()))
            .collect()
    }

    fn texts(buf: &[u8]) -> String {
        Glyphs::new(buf, Span::new(0, buf.len()), 0, O)
            .map(|g| g.text().to_string())
            .collect()
    }

    #[test]
    fn ascii_tabs_and_controls() {
        assert_eq!(texts(b"a\tb"), "a   b");
        assert_eq!(texts(b"abcd\te"), "abcd    e");
        assert_eq!(texts(b"\x00\x1b[31m\x7f"), "\\x00\\x1b[31m\\x7f");
        let g = glyphs(b"a\tb");
        assert_eq!(g[1], (Span::new(1, 2), 1, 3, "   ".into()));
        assert_eq!(g[2].1, 4);
    }

    #[test]
    fn invalid_utf8_is_one_escape_per_byte() {
        // Truncated 3-byte sequence, overlong, surrogate, stray continuation.
        for bad in [
            &b"\xe2\x82"[..],
            b"\xc0\xaf",
            b"\xed\xa0\x80",
            b"\x80",
            b"\xff",
        ] {
            let g = glyphs(bad);
            assert_eq!(g.len(), bad.len(), "{bad:?}");
            for (i, (span, _, w, t)) in g.iter().enumerate() {
                assert_eq!(*span, Span::new(i, i + 1));
                assert_eq!(*w, 4);
                assert_eq!(*t, format!("\\x{:02x}", bad[i]));
            }
        }
        // A valid char right after an invalid byte still decodes.
        assert_eq!(texts("\u{ff}é".as_bytes()), "ÿé");
        assert_eq!(texts(b"\xffa\xc3\xa9"), "\\xffaé");
    }

    #[test]
    fn wide_and_hidden_chars() {
        let g = glyphs("日本".as_bytes());
        assert_eq!(g[0], (Span::new(0, 3), 0, 2, "日".into()));
        assert_eq!(g[1], (Span::new(3, 6), 2, 2, "本".into()));
        let g = glyphs("😀".as_bytes());
        assert_eq!((g[0].2, g.len()), (2, 1));
        // Bidi override, zero-width space, BOM, C1 control, combining mark.
        assert_eq!(texts("a\u{202e}b".as_bytes()), "a\\u{202e}b");
        assert_eq!(texts("\u{200b}".as_bytes()), "\\u{200b}");
        assert_eq!(texts("\u{feff}".as_bytes()), "\\u{feff}");
        assert_eq!(texts("\u{85}".as_bytes()), "\\u{85}");
        assert_eq!(texts("e\u{301}".as_bytes()), "e\\u{301}");
        assert_eq!(glyphs("\u{202e}".as_bytes())[0].2, 8);
        assert_eq!(glyphs("\u{e0001}".as_bytes())[0].2, 9);
    }

    #[test]
    fn crlf_is_one_break_and_lone_cr_is_content() {
        let buf = b"a\r\nb\nc\rd\r\n";
        let idx = LineIndex::new(buf);
        assert_eq!(idx.line_count(), 4);
        let l0 = idx.line(buf, 0).unwrap();
        assert_eq!((l0.content, l0.ending), (Span::new(0, 1), Span::new(1, 3)));
        assert_eq!(l0.line_ending, LineEnding::Crlf);
        let l1 = idx.line(buf, 1).unwrap();
        assert_eq!(l1.line_ending, LineEnding::Lf);
        let l2 = idx.line(buf, 2).unwrap();
        assert_eq!(l2.content, Span::new(5, 8));
        assert_eq!(texts(&buf[5..8]), "c\\x0dd");
        let l3 = idx.line(buf, 3).unwrap();
        assert_eq!(
            (l3.content, l3.line_ending),
            (Span::empty(10), LineEnding::Missing)
        );
        // Between CR and LF is not a cursor position.
        assert_eq!(idx.snap(buf, 2), 1);
        assert_eq!(idx.snap(buf, 9), 8);
        // A lone CR does not pair with anything.
        assert_eq!(idx.snap(buf, 7), 7);
        // "\r\n" alone: empty content, CRLF ending.
        let idx = LineIndex::new(b"\r\n");
        let l = idx.line(b"\r\n", 0).unwrap();
        assert_eq!(
            (l.content, l.line_ending),
            (Span::empty(0), LineEnding::Crlf)
        );
    }

    #[test]
    fn pos_and_offset_round_trip_simple() {
        let buf = "GET / HTTP/1.1\r\nX: 日\tz\r\n\r\n".as_bytes();
        let idx = LineIndex::new(buf);
        // "X: " = 3 cols, 日 = 2 → col 5, tab to 8, z at 8.
        let z = buf.iter().position(|b| *b == b'z').unwrap();
        assert_eq!(idx.pos_of(buf, z, O), DisplayPos { line: 1, col: 8 });
        assert_eq!(idx.offset_at(buf, DisplayPos { line: 1, col: 8 }, O), z);
        // Clicking either cell of 日 or any tab cell lands on its start.
        let hi = 19;
        assert_eq!(idx.offset_at(buf, DisplayPos { line: 1, col: 4 }, O), hi);
        assert_eq!(
            idx.offset_at(buf, DisplayPos { line: 1, col: 6 }, O),
            hi + 3
        );
        assert_eq!(
            idx.offset_at(buf, DisplayPos { line: 1, col: 7 }, O),
            hi + 3
        );
        // Past the end of the line → content end.
        assert_eq!(idx.offset_at(buf, DisplayPos { line: 0, col: 99 }, O), 14);
        assert_eq!(idx.line_width(buf, 1, O), 9);
        // Inside 日 snaps to its start.
        assert_eq!(idx.snap(buf, hi + 1), hi);
        assert_eq!(idx.snap(buf, hi + 2), hi);
    }

    #[test]
    fn apply_edit_matches_rebuild() {
        let mut buf = b"a\nb\r\nc\nd".to_vec();
        let mut idx = LineIndex::new(&buf);
        let edits: [(Span, &[u8]); 4] = [
            (Span::new(1, 2), b""),
            (Span::new(0, 0), b"x\ny\n"),
            (Span::new(3, 7), b"\r\n\n"),
            (Span::new(0, 3), b"q"),
        ];
        for (s, ins) in edits {
            buf.splice(s.range(), ins.iter().copied());
            idx.apply_edit(&buf, s, ins.len());
            assert_eq!(idx, LineIndex::new(&buf));
        }
    }

    fn arb_bytes() -> impl Strategy<Value = Vec<u8>> {
        // Bias towards the interesting bytes: tabs, CR, LF, UTF-8 leads and
        // continuations, plus whole wide/hidden characters.
        let atom = prop_oneof![
            4 => proptest::sample::select(b"ab \t\r\n\x00\x80\xbf\xc3\xe6\xf0\xff=".to_vec())
                .prop_map(|b| vec![b]),
            2 => proptest::sample::select(vec!["é", "日", "😀", "\u{202e}", "\u{301}", "\r\n"])
                .prop_map(|s| s.as_bytes().to_vec()),
            1 => any::<u8>().prop_map(|b| vec![b]),
        ];
        proptest::collection::vec(atom, 0..64).prop_map(|v| v.concat())
    }

    fn boundaries(buf: &[u8], idx: &LineIndex) -> Vec<usize> {
        let mut out = Vec::new();
        for line in 0..idx.line_count() {
            let l = idx.line(buf, line).unwrap();
            out.extend(Glyphs::new(buf, l.content, 0, O).map(|g| g.span.start));
            out.push(l.content.end);
        }
        out
    }

    proptest! {
        #[test]
        fn glyphs_tile_each_line(buf in arb_bytes(), tab in 1usize..9) {
            let opts = DisplayOptions { tab_width: tab };
            let idx = LineIndex::new(&buf);
            let mut covered = 0usize;
            for line in 0..idx.line_count() {
                let l = idx.line(&buf, line).unwrap();
                prop_assert_eq!(l.content.start, covered);
                let mut pos = l.content.start;
                let mut col = 0;
                for g in Glyphs::new(&buf, l.content, 0, opts) {
                    prop_assert_eq!(g.span.start, pos);
                    prop_assert_eq!(g.col, col);
                    prop_assert!(g.width >= 1 && !g.span.is_empty());
                    prop_assert_eq!(g.text().to_string().chars().count().max(1), match g.kind {
                        GlyphKind::Char(_) => 1,
                        _ => g.width,
                    });
                    if g.kind == GlyphKind::Tab {
                        prop_assert_eq!((g.col + g.width) % tab, 0);
                    }
                    pos = g.span.end;
                    col += g.width;
                }
                prop_assert_eq!(pos, l.content.end);
                covered = l.ending.end;
            }
            prop_assert_eq!(covered, buf.len());
        }

        #[test]
        fn map_unmap_identity(buf in arb_bytes()) {
            let idx = LineIndex::new(&buf);
            let bs = boundaries(&buf, &idx);
            let mut prev: Option<DisplayPos> = None;
            for &b in &bs {
                let pos = idx.pos_of(&buf, b, O);
                prop_assert_eq!(idx.offset_at(&buf, pos, O), b, "pos {:?}", pos);
                prop_assert_eq!(idx.snap(&buf, b), b);
                if let Some(p) = prev {
                    prop_assert!(pos > p, "{:?} !> {:?}", pos, p);
                }
                prev = Some(pos);
            }
            for o in 0..=buf.len() {
                let s = idx.snap(&buf, o);
                prop_assert!(s <= o);
                prop_assert!(bs.contains(&s), "snap({}) = {} not a boundary", o, s);
            }
        }

        #[test]
        fn incremental_index_matches_rebuild(
            buf in arb_bytes(),
            ins in arb_bytes(),
            a in 0usize..80,
            b in 0usize..80,
        ) {
            let mut buf = buf;
            let mut idx = LineIndex::new(&buf);
            let (s, e) = (a.min(b).min(buf.len()), a.max(b).min(buf.len()));
            buf.splice(s..e, ins.iter().copied());
            idx.apply_edit(&buf, Span::new(s, e), ins.len());
            prop_assert_eq!(idx, LineIndex::new(&buf));
        }
    }
}
