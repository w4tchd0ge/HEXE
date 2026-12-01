//! Keeping hidden characters visible through `html2text` (R4).
//!
//! `html2text` silently drops characters without a display width (C0/C1
//! controls such as ESC and BEL) and zero-width spaces while it lays text
//! out. Dropping is safe, but a tester wants to *see* that a page carries
//! `ESC [2J` or a zero-width space. [`shield`] therefore swaps every
//! character the escape model hides ([`is_hidden_char`]; HTML whitespace
//! and combining marks excepted) for a stand-in from the Supplementary
//! Private Use Area-A ([`STANDS`]) before parsing, both raw and written as
//! a numeric character reference (`&#x1b;`, `&#155;`, `&#0;`) or as one of
//! the named references for U+200B. The renderer maps stand-ins back to
//! `\u{…}` escapes.
//!
//! Each stand-in is followed by [`FILLER`]s up to the width of its escape
//! (`\u{1b}` is 6 cells: a stand-in and 5 fillers), so `html2text` lays
//! tables and wrapping out for the width actually drawn; the renderer
//! drops the fillers (R4 UX review: escapes shifted table rules).
//!
//! Original code points in [`STANDS`] and in [`MARKERS`] get stand-ins
//! too, so a page can neither fake an escape nor a form row.
//!
//! Combining marks up to [`super::MAX_COMBINING`] after a base character
//! are left alone: `html2text` keeps them (zero width) and the renderer
//! draws them. A mark past that cap — or one with no base — is escaped by
//! the renderer, so it is given a stand-in and fillers here too, or the
//! wider escape would shift table rules and wrapping (QA-391).

use std::borrow::Cow;
use std::collections::HashMap;

use crate::http::display::{is_combining_mark, is_hidden_char};

/// Supplementary Private Use Area-A code points used as stand-ins.
pub const STANDS: std::ops::RangeInclusive<u32> = 0xF0000..=0xFFFFD;

/// Supplementary Private Use Area-B code points the HTML text pre-passes
/// insert: [`FILLER`] and the form markers.
pub const MARKERS: std::ops::RangeInclusive<u32> = 0x10_FFF0..=0x10_FFF4;

/// Pads a stand-in to its escape's width; never drawn.
pub const FILLER: char = '\u{10FFF0}';

/// Named references to U+200B (the only named references to a character
/// `html2text` drops).
const ZWSP_NAMES: &[&str] = &[
    "ZeroWidthSpace;",
    "NegativeVeryThinSpace;",
    "NegativeThinSpace;",
    "NegativeMediumSpace;",
    "NegativeThickSpace;",
];

/// The escape text of `c` (`\u{1b}`).
pub fn escape(c: char) -> String {
    format!("\\u{{{:x}}}", u32::from(c))
}

/// True if `c` is swapped for a stand-in.
fn needs(c: char) -> bool {
    let v = u32::from(c);
    STANDS.contains(&v)
        || MARKERS.contains(&v)
        || (is_hidden_char(c) && !is_combining_mark(c) && !matches!(c, '\t' | '\n' | '\r' | '\x0c'))
}

/// The stand-in table being built.
#[derive(Default)]
struct Table {
    chars: Vec<char>,
    index: HashMap<char, char>,
}

impl Table {
    /// Appends `c`'s stand-in and its fillers to `out` (its escape as text
    /// once the stand-ins run out).
    fn push(&mut self, c: char, out: &mut String) {
        let stand = match self.index.get(&c) {
            Some(&s) => Some(s),
            None => u32::try_from(self.chars.len())
                .ok()
                .and_then(|k| STANDS.start().checked_add(k))
                .filter(|v| STANDS.contains(v))
                .and_then(char::from_u32)
                .inspect(|&s| {
                    self.chars.push(c);
                    self.index.insert(c, s);
                }),
        };
        let esc = escape(c);
        match stand {
            Some(s) => {
                out.push(s);
                for _ in 1..esc.len() {
                    out.push(FILLER);
                }
            }
            None => out.push_str(&esc),
        }
    }
}

/// Whether the renderer escapes a combining mark `c` that follows `base`
/// with `marks` already drawn on it: the cap is reached, or there is no
/// base (matching [`super::push_text`]). Such a mark must be padded here
/// (QA-391).
fn mark_escaped(base: bool, marks: u8) -> bool {
    !base || marks >= super::MAX_COMBINING
}

/// True when `text` carries a combining mark the renderer would escape (so
/// the fast path must not keep it unpadded).
fn has_escaped_mark(text: &str) -> bool {
    let (mut base, mut marks) = (false, 0u8);
    for c in text.chars() {
        if is_combining_mark(c) {
            if mark_escaped(base, marks) {
                return true;
            }
            marks += 1;
        } else {
            base = !c.is_whitespace();
            marks = 0;
        }
    }
    false
}

/// `text` with stand-ins (see the [module docs](self)), and the
/// characters they stand for: stand-in `k` is `STANDS.start() + k`.
pub fn shield(text: &str) -> (Cow<'_, str>, Vec<char>) {
    if !text.contains('&') && !text.chars().any(needs) && !has_escaped_mark(text) {
        return (Cow::Borrowed(text), Vec::new());
    }
    let mut table = Table::default();
    let mut out = String::with_capacity(text.len() + 16);
    let mut rest = text;
    // The base character under the current run of combining marks, and how
    // many have been drawn on it, tracked as the renderer does.
    let (mut base, mut marks) = (false, 0u8);
    while let Some(c) = rest.chars().next() {
        if c == '&' {
            if let Some((ch, len)) = reference(rest) {
                if needs(ch) {
                    table.push(ch, &mut out);
                    (base, marks) = (false, 0);
                    rest = rest.get(len..).unwrap_or_default();
                    continue;
                }
            }
        }
        if needs(c) {
            table.push(c, &mut out);
            (base, marks) = (false, 0);
        } else if is_combining_mark(c) {
            if mark_escaped(base, marks) {
                // The renderer escapes this mark: pad its width now.
                table.push(c, &mut out);
                (base, marks) = (false, 0);
            } else {
                out.push(c);
                marks += 1;
            }
        } else {
            out.push(c);
            base = !c.is_whitespace();
            marks = 0;
        }
        rest = rest.get(c.len_utf8()..).unwrap_or_default();
    }
    if table.chars.is_empty() && out == text {
        return (Cow::Borrowed(text), Vec::new());
    }
    (Cow::Owned(out), table.chars)
}

/// The character a reference at the start of `s` (`&#…`, `&#x…`, a U+200B
/// name) decodes to, as the HTML tokenizer decodes it, and its length.
fn reference(s: &str) -> Option<(char, usize)> {
    let b = s.as_bytes();
    if let Some(name) = s.get(1..) {
        if let Some(n) = ZWSP_NAMES.iter().find(|n| name.starts_with(**n)) {
            return Some(('\u{200b}', 1 + n.len()));
        }
    }
    if b.get(1) != Some(&b'#') {
        return None;
    }
    let hex = matches!(b.get(2), Some(b'x' | b'X'));
    let start = if hex { 3 } else { 2 };
    let radix = if hex { 16 } else { 10 };
    let mut i = start;
    let mut value: u32 = 0;
    while let Some(d) = b.get(i).and_then(|&c| char::from(c).to_digit(radix)) {
        // Past the last code point it stays "too big".
        value = value.saturating_mul(radix).saturating_add(d).min(0x11_0000);
        i += 1;
    }
    if i == start {
        return None;
    }
    if b.get(i) == Some(&b';') {
        i += 1;
    }
    Some((numeric(value), i))
}

/// The character a numeric reference to `value` produces (HTML standard:
/// surrogates and out-of-range become U+FFFD; 0x80–0x9F are read as
/// windows-1252). `&#0;` is NUL here, not the standard's U+FFFD, so it is
/// shown as `\u{0}` (R4 UX review).
fn numeric(value: u32) -> char {
    if (0x80..=0x9f).contains(&value) {
        let byte = [u8::try_from(value).unwrap_or(0)];
        let (s, _) = encoding_rs::WINDOWS_1252.decode_without_bom_handling(&byte);
        return s.chars().next().unwrap_or('\u{fffd}');
    }
    char::from_u32(value).unwrap_or('\u{fffd}')
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn stand(k: u32, c: char) -> String {
        let mut s = String::new();
        s.push(char::from_u32(STANDS.start() + k).unwrap_or('?'));
        for _ in 1..escape(c).len() {
            s.push(FILLER);
        }
        s
    }

    fn restore(out: &str, chars: &[char]) -> String {
        out.chars()
            .filter(|&c| c != FILLER)
            .map(|c| {
                if STANDS.contains(&u32::from(c)) {
                    chars[(u32::from(c) - STANDS.start()) as usize]
                } else {
                    c
                }
            })
            .collect()
    }

    #[test]
    fn raw_and_referenced_hidden_characters_get_stand_ins() {
        let (out, chars) = shield("a\u{1b}b&#x1b;c&#27d&#x9b;e&#155;f&#x9D;g&ZeroWidthSpace;h&#0;");
        // ESC raw, as hex and as decimal share one stand-in; &#x9b; is
        // `›` in windows-1252 (left as is); &#x9D; stays a C1 control;
        // &#0; is NUL.
        let esc = stand(0, '\u{1b}');
        assert_eq!(
            out,
            format!(
                "a{esc}b{esc}c{esc}d&#x9b;e&#155;f{}g{}h{}",
                stand(1, '\u{9d}'),
                stand(2, '\u{200b}'),
                stand(3, '\0'),
            )
        );
        assert_eq!(chars, ['\u{1b}', '\u{9d}', '\u{200b}', '\0']);
        // Stand-in plus fillers are as wide as the escape drawn.
        assert_eq!(esc.chars().count(), "\\u{1b}".len());
    }

    #[test]
    fn whitespace_text_combining_marks_and_lookalikes_are_left_alone() {
        for s in [
            "a\tb\nc\r\nd\x0ce",
            "&amp;#x1b;",
            "&#;",
            "&#x;",
            "&#65;",
            "plain ✓",
            "e\u{301} n\u{303}",
        ] {
            let (out, chars) = shield(s);
            assert!(matches!(out, Cow::Borrowed(_)), "{s:?}");
            assert!(chars.is_empty());
        }
        // A page's own private-use characters and markers cannot pose as
        // stand-ins or form rows.
        for own in ['\u{f0000}', FILLER, '\u{10fff1}'] {
            let text = own.to_string();
            let (out, chars) = shield(&text);
            assert_eq!(chars, [own]);
            assert_eq!(restore(&out, &chars), text);
        }
        // Out-of-range references are U+FFFD (visible): untouched.
        assert!(matches!(shield("&#x110000;&#xD800;").0, Cow::Borrowed(_)));
    }

    /// QA-391: a combining mark past the draw cap (or with no base) is
    /// given a stand-in and fillers, so its escape's width is laid out for.
    #[test]
    fn overflowing_combining_marks_are_padded() {
        // Two marks drawn, the third padded.
        let (out, chars) = shield("x\u{301}\u{302}\u{303}y");
        assert_eq!(chars, ['\u{303}']);
        assert_eq!(out, format!("x\u{301}\u{302}{}y", stand(0, '\u{303}')));
        // A leading mark (no base) is padded.
        let (out, chars) = shield("\u{301}z");
        assert_eq!(chars, ['\u{301}']);
        assert_eq!(out, format!("{}z", stand(0, '\u{301}')));
        // After a space a mark has no base either.
        let (_, chars) = shield("a \u{301}");
        assert_eq!(chars, ['\u{301}']);
        // Up to the cap: untouched.
        assert!(matches!(shield("e\u{301}\u{302}").0, Cow::Borrowed(_)));
    }

    proptest! {
        #[test]
        fn never_panics_and_round_trips(s in "[^&]{0,200}") {
            let (out, chars) = shield(&s);
            prop_assert_eq!(restore(&out, &chars), s);
        }

        #[test]
        fn references_never_panic(s in "(&|#|x|X|[0-9a-fA-F]|;|Zero|WidthSpace;){0,40}") {
            let _ = shield(&s);
        }
    }
}
