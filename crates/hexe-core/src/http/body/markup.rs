//! Lenient XML/HTML tag tokenizer: tags, attributes, text, comments, CDATA
//! and declarations. No DOM, no entity decoding, no nesting checks.
//!
//! Every loop iteration consumes at least one byte, and every search for a
//! terminator (`-->`, `]]>`, `>`, a closing quote, `</script`) starts where
//! the previous one stopped, so work is linear. Unterminated constructs run
//! to the end of the body. In HTML mode the contents of `<script>` and
//! `<style>` are raw text up to the matching end tag, so a `<` in JavaScript
//! does not start a tag.

use super::super::span::Span;
use super::super::token::TokenKind;
use super::{BodyTokenKind as B, Sink};

struct Cursor<'a> {
    buf: &'a [u8],
    end: usize,
}

impl Cursor<'_> {
    fn at(&self, i: usize) -> Option<u8> {
        if i < self.end {
            self.buf.get(i).copied()
        } else {
            None
        }
    }

    fn starts(&self, i: usize, p: &[u8]) -> bool {
        i + p.len() <= self.end && Span::new(i, i + p.len()).slice(self.buf) == p
    }

    fn starts_ci(&self, i: usize, p: &[u8]) -> bool {
        i + p.len() <= self.end
            && Span::new(i, i + p.len())
                .slice(self.buf)
                .eq_ignore_ascii_case(p)
    }

    /// First offset `>= from` where `p` starts (case-insensitively with
    /// `ci`), or `None`.
    fn find(&self, from: usize, p: &[u8], ci: bool) -> Option<usize> {
        let first = *p.first()?;
        let mut i = from;
        while i < self.end {
            let hay = Span::new(i, self.end).slice(self.buf);
            let off = if ci {
                hay.iter().position(|b| b.eq_ignore_ascii_case(&first))?
            } else {
                hay.iter().position(|&b| b == first)?
            };
            let cand = i + off;
            let hit = if ci {
                self.starts_ci(cand, p)
            } else {
                self.starts(cand, p)
            };
            if hit {
                return Some(cand);
            }
            i = cand + 1;
        }
        None
    }

    fn skip_ws(&self, mut i: usize) -> usize {
        while self.at(i).is_some_and(|b| b.is_ascii_whitespace()) {
            i += 1;
        }
        i
    }
}

const fn is_name_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b':' || b >= 0x80
}

/// Emits a text run, plus a trimmed selectable `MarkupText` token.
fn text(buf: &[u8], span: Span, sink: &mut Sink) {
    let s = span.slice(buf);
    let Some(first) = s.iter().position(|b| !b.is_ascii_whitespace()) else {
        return;
    };
    let last = s
        .iter()
        .rposition(|b| !b.is_ascii_whitespace())
        .map_or(first, |p| p + 1);
    sink.tok(B::MarkupText, span);
    sink.sel(
        TokenKind::MarkupText,
        Span::new(span.start + first, span.start + last),
    );
}

/// Tokenizes `body` as HTML (`html = true`) or XML into `sink`.
pub(super) fn tokenize(buf: &[u8], body: Span, html: bool, sink: &mut Sink) {
    let c = Cursor {
        buf,
        end: body.end.min(buf.len()),
    };
    let mut i = body.start;
    let mut text_start = i;
    while i < c.end {
        if c.at(i) != Some(b'<') {
            i += 1;
            continue;
        }
        let next = c.at(i + 1);
        let is_markup = c.starts(i, b"<!")
            || c.starts(i, b"<?")
            || next == Some(b'/')
            || next.is_some_and(is_name_start);
        if !is_markup {
            i += 1;
            continue;
        }
        text(buf, Span::new(text_start, i), sink);
        i = if c.starts(i, b"<!--") {
            let end = c.find(i + 4, b"-->", false).map_or(c.end, |e| e + 3);
            sink.tok(B::MarkupComment, Span::new(i, end));
            end
        } else if c.starts(i, b"<![CDATA[") {
            let inner = i + 9;
            let (inner_end, end) = c
                .find(inner, b"]]>", false)
                .map_or((c.end, c.end), |e| (e, e + 3));
            sink.tok(B::MarkupCData, Span::new(i, end));
            let s = Span::new(inner, inner_end);
            let t = s.slice(buf);
            if let Some(f) = t.iter().position(|b| !b.is_ascii_whitespace()) {
                let l = t
                    .iter()
                    .rposition(|b| !b.is_ascii_whitespace())
                    .map_or(f, |p| p + 1);
                sink.sel(TokenKind::MarkupText, Span::new(inner + f, inner + l));
            }
            end
        } else if c.starts(i, b"<!") || c.starts(i, b"<?") {
            let end = c.find(i + 2, b">", false).map_or(c.end, |e| e + 1);
            sink.tok(B::MarkupDeclaration, Span::new(i, end));
            end
        } else if next == Some(b'/') {
            end_tag(&c, i, sink)
        } else {
            start_tag(&c, i, html, sink)
        };
        text_start = i;
    }
    text(buf, Span::new(text_start, c.end), sink);
}

/// A tag name starting at `i`; returns its end.
fn tag_name(c: &Cursor<'_>, mut i: usize) -> usize {
    while c
        .at(i)
        .is_some_and(|b| !b.is_ascii_whitespace() && !matches!(b, b'/' | b'>' | b'<'))
    {
        i += 1;
    }
    i
}

fn end_tag(c: &Cursor<'_>, i: usize, sink: &mut Sink) -> usize {
    sink.tok(B::MarkupPunctuation, Span::new(i, i + 2));
    let name_end = tag_name(c, i + 2);
    let name = Span::new(i + 2, name_end);
    sink.tok(B::MarkupTagName, name);
    sink.sel(TokenKind::MarkupTagName, name);
    let mut j = name_end;
    while let Some(b) = c.at(j) {
        match b {
            b'>' => {
                sink.tok(B::MarkupPunctuation, Span::new(j, j + 1));
                return j + 1;
            }
            b'<' => return j,
            _ => j += 1,
        }
    }
    j
}

fn start_tag(c: &Cursor<'_>, i: usize, html: bool, sink: &mut Sink) -> usize {
    sink.tok(B::MarkupPunctuation, Span::new(i, i + 1));
    let name_end = tag_name(c, i + 1);
    let name = Span::new(i + 1, name_end);
    sink.tok(B::MarkupTagName, name);
    sink.sel(TokenKind::MarkupTagName, name);
    let mut j = name_end;
    let mut closed = false;
    let mut self_closing = false;
    loop {
        j = c.skip_ws(j);
        let Some(b) = c.at(j) else { break };
        match b {
            b'>' => {
                sink.tok(B::MarkupPunctuation, Span::new(j, j + 1));
                j += 1;
                closed = true;
                break;
            }
            b'/' if c.at(j + 1) == Some(b'>') => {
                sink.tok(B::MarkupPunctuation, Span::new(j, j + 2));
                j += 2;
                closed = true;
                self_closing = true;
                break;
            }
            // Unterminated tag: let the outer loop restart at the new `<`.
            b'<' => break,
            b'/' | b'=' => j += 1,
            _ => j = attribute(c, j, sink),
        }
    }
    if html && closed && !self_closing {
        let n = name.slice(c.buf);
        for raw in [&b"script"[..], b"style"] {
            if n.eq_ignore_ascii_case(raw) {
                let mut close = Vec::with_capacity(raw.len() + 2);
                close.extend_from_slice(b"</");
                close.extend_from_slice(raw);
                let end = c.find(j, &close, true).unwrap_or(c.end);
                sink.tok(B::MarkupText, Span::new(j, end));
                return end;
            }
        }
    }
    j
}

/// An attribute starting at `j` (a non-space, non-delimiter byte); returns
/// the offset after it.
fn attribute(c: &Cursor<'_>, mut j: usize, sink: &mut Sink) -> usize {
    let name_start = j;
    while c
        .at(j)
        .is_some_and(|b| !b.is_ascii_whitespace() && !matches!(b, b'=' | b'>' | b'<' | b'/'))
    {
        j += 1;
    }
    let name = Span::new(name_start, j);
    sink.tok(B::MarkupAttrName, name);
    sink.sel(TokenKind::MarkupAttrName, name);
    let k = c.skip_ws(j);
    if c.at(k) != Some(b'=') {
        return j;
    }
    sink.tok(B::MarkupPunctuation, Span::new(k, k + 1));
    let v = c.skip_ws(k + 1);
    match c.at(v) {
        Some(q @ (b'"' | b'\'')) => {
            let close = c.find(v + 1, &[q], false);
            let end = close.map_or(c.end, |e| e + 1);
            sink.tok(B::MarkupAttrValue, Span::new(v, end));
            sink.sel(
                TokenKind::MarkupAttrValue,
                Span::new(v + 1, close.unwrap_or(c.end)),
            );
            end
        }
        Some(_) => {
            let mut e = v;
            while c
                .at(e)
                .is_some_and(|b| !b.is_ascii_whitespace() && !matches!(b, b'>' | b'<'))
            {
                e += 1;
            }
            let s = Span::new(v, e);
            sink.tok(B::MarkupAttrValue, s);
            sink.sel(TokenKind::MarkupAttrValue, s);
            e
        }
        None => v,
    }
}
