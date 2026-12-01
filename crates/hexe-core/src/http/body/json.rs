//! Lenient, span-exact JSON lexing: tokens for highlighting and selection,
//! plus a quick structural validity check for sniffing.
//!
//! This is a tokenizer, not a parser: it never builds values, never recurses
//! (nesting is an explicit stack), and survives truncated or invalid input.
//! Strings end at an unescaped `"`, or, if unterminated, before the next raw
//! line feed or at the end of input, so one stray quote cannot swallow the
//! rest of a large body. Escapes are skipped as two bytes, which keeps spans
//! exact through `\"` and `\\`; multi-byte UTF-8 is just bytes.

use super::super::span::Span;
use super::super::token::TokenKind;
use super::{BodyTokenKind, Sink};

/// One lexeme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lex {
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Colon,
    Comma,
    Str { closed: bool },
    Number,
    Literal,
    Invalid,
}

struct Lexer<'a> {
    buf: &'a [u8],
    pos: usize,
    end: usize,
}

impl<'a> Lexer<'a> {
    fn new(buf: &'a [u8], span: Span) -> Self {
        let end = span.end.min(buf.len());
        let mut pos = span.start.min(end);
        if Span::new(pos, end)
            .slice(buf)
            .starts_with(&[0xEF, 0xBB, 0xBF])
        {
            pos += 3;
        }
        Self { buf, pos, end }
    }

    fn byte(&self, i: usize) -> Option<u8> {
        if i < self.end {
            self.buf.get(i).copied()
        } else {
            None
        }
    }

    fn eat_while(&mut self, pred: impl Fn(u8) -> bool) {
        while self.byte(self.pos).is_some_and(&pred) {
            self.pos += 1;
        }
    }
}

const fn is_structural(b: u8) -> bool {
    matches!(
        b,
        b'{' | b'}' | b'[' | b']' | b':' | b',' | b'"' | b' ' | b'\t' | b'\r' | b'\n'
    )
}

impl Iterator for Lexer<'_> {
    type Item = (Lex, Span);

    fn next(&mut self) -> Option<(Lex, Span)> {
        self.eat_while(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'));
        let start = self.pos;
        let b = self.byte(start)?;
        let lex = match b {
            b'{' | b'}' | b'[' | b']' | b':' | b',' => {
                self.pos += 1;
                match b {
                    b'{' => Lex::LBrace,
                    b'}' => Lex::RBrace,
                    b'[' => Lex::LBracket,
                    b']' => Lex::RBracket,
                    b':' => Lex::Colon,
                    _ => Lex::Comma,
                }
            }
            b'"' => {
                self.pos += 1;
                let mut closed = false;
                while let Some(c) = self.byte(self.pos) {
                    match c {
                        b'\\' if self.byte(self.pos + 1).is_some_and(|n| n != b'\n') => {
                            self.pos += 2
                        }
                        b'"' => {
                            self.pos += 1;
                            closed = true;
                            break;
                        }
                        b'\n' => break,
                        _ => self.pos += 1,
                    }
                }
                Lex::Str { closed }
            }
            b'-' | b'0'..=b'9' => {
                self.pos += 1;
                self.eat_while(|c| {
                    c.is_ascii_digit() || matches!(c, b'.' | b'e' | b'E' | b'+' | b'-')
                });
                Lex::Number
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' | b'$' => {
                self.eat_while(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'$');
                match Span::new(start, self.pos).slice(self.buf) {
                    b"true" | b"false" | b"null" => Lex::Literal,
                    _ => Lex::Invalid,
                }
            }
            _ => {
                self.pos += 1;
                self.eat_while(|c| !is_structural(c));
                Lex::Invalid
            }
        };
        Some((lex, Span::new(start, self.pos)))
    }
}

#[derive(Debug, Clone, Copy)]
enum Frame {
    Object { start: usize, expect_key: bool },
    Array { start: usize },
}

impl Frame {
    const fn start(self) -> usize {
        match self {
            Self::Object { start, .. } | Self::Array { start } => start,
        }
    }
}

/// The contents of a string lexeme (quotes excluded).
fn string_inner(span: Span, closed: bool) -> Span {
    let end = if closed && span.len() >= 2 {
        span.end - 1
    } else {
        span.end
    };
    Span::new(span.start + 1, end)
}

/// Tokenizes `body` into `sink`.
pub(super) fn tokenize(buf: &[u8], body: Span, sink: &mut Sink) {
    let mut stack: Vec<Frame> = Vec::new();
    let mut last_end = body.start;
    for (lex, span) in Lexer::new(buf, body) {
        last_end = span.end;
        match lex {
            Lex::LBrace | Lex::LBracket => {
                sink.tok(BodyTokenKind::JsonPunctuation, span);
                stack.push(if lex == Lex::LBrace {
                    Frame::Object {
                        start: span.start,
                        expect_key: true,
                    }
                } else {
                    Frame::Array { start: span.start }
                });
            }
            Lex::RBrace | Lex::RBracket => {
                sink.tok(BodyTokenKind::JsonPunctuation, span);
                // Lenient: a mismatched closer still closes the innermost
                // container, keeping container spans properly nested.
                if let Some(f) = stack.pop() {
                    sink.sel(TokenKind::JsonValue, Span::new(f.start(), span.end));
                }
            }
            Lex::Colon | Lex::Comma => {
                sink.tok(BodyTokenKind::JsonPunctuation, span);
                if let Some(Frame::Object { expect_key, .. }) = stack.last_mut() {
                    *expect_key = lex == Lex::Comma;
                }
            }
            Lex::Str { closed } => {
                let inner = string_inner(span, closed);
                match stack.last_mut() {
                    Some(Frame::Object { expect_key, .. }) if *expect_key => {
                        *expect_key = false;
                        sink.tok(BodyTokenKind::JsonKey, span);
                        sink.sel(TokenKind::JsonKey, inner);
                    }
                    _ => {
                        sink.tok(BodyTokenKind::JsonString, span);
                        sink.sel(TokenKind::JsonValue, inner);
                    }
                }
            }
            Lex::Number => {
                sink.tok(BodyTokenKind::JsonNumber, span);
                sink.sel(TokenKind::JsonValue, span);
            }
            Lex::Literal => {
                sink.tok(BodyTokenKind::JsonLiteral, span);
                sink.sel(TokenKind::JsonValue, span);
            }
            Lex::Invalid => sink.tok(BodyTokenKind::JsonInvalid, span),
        }
    }
    // Unclosed containers (truncated JSON) run to the last token.
    while let Some(f) = stack.pop() {
        sink.sel(TokenKind::JsonValue, Span::new(f.start(), last_end));
    }
}

/// Strict JSON number syntax.
fn is_number(b: &[u8]) -> bool {
    let mut i = 0;
    let at = |i: usize| b.get(i).copied();
    if at(i) == Some(b'-') {
        i += 1;
    }
    match at(i) {
        Some(b'0') => i += 1,
        Some(b'1'..=b'9') => {
            while at(i).is_some_and(|c| c.is_ascii_digit()) {
                i += 1;
            }
        }
        _ => return false,
    }
    if at(i) == Some(b'.') {
        i += 1;
        let s = i;
        while at(i).is_some_and(|c| c.is_ascii_digit()) {
            i += 1;
        }
        if i == s {
            return false;
        }
    }
    if matches!(at(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(at(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let s = i;
        while at(i).is_some_and(|c| c.is_ascii_digit()) {
            i += 1;
        }
        if i == s {
            return false;
        }
    }
    i == b.len()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Expect {
    /// A value (or, in a fresh array, `]`).
    Value {
        or_close: bool,
    },
    /// A key (or, in a fresh object, `}`).
    Key {
        or_close: bool,
    },
    Colon,
    CommaOrClose,
    /// Between top-level values (NDJSON allows another `{`/`[`).
    End,
}

/// Quick structural check of a sniffing prefix starting with `{` or `[`.
/// With `truncated`, a lexeme cut off by the end of the prefix is accepted.
pub(super) fn looks_valid(t: &[u8], truncated: bool) -> bool {
    let whole = Span::new(0, t.len());
    let mut stack: Vec<bool> = Vec::new(); // true = object
    let mut expect = Expect::Value { or_close: false };
    let mut seen = false;
    for (lex, span) in Lexer::new(t, whole) {
        seen = true;
        let at_end = span.end == t.len();
        let after_value = |stack: &Vec<bool>| {
            if stack.is_empty() {
                Expect::End
            } else {
                Expect::CommaOrClose
            }
        };
        expect = match (expect, lex) {
            (Expect::Value { .. } | Expect::End, Lex::LBrace) => {
                stack.push(true);
                Expect::Key { or_close: true }
            }
            (Expect::Value { .. } | Expect::End, Lex::LBracket) => {
                stack.push(false);
                Expect::Value { or_close: true }
            }
            (Expect::Value { .. }, Lex::Str { closed }) => {
                if !closed && !(truncated && at_end) {
                    return false;
                }
                after_value(&stack)
            }
            (Expect::Value { .. }, Lex::Number) => {
                if !is_number(span.slice(t)) && !(truncated && at_end) {
                    return false;
                }
                after_value(&stack)
            }
            (Expect::Value { .. }, Lex::Literal) => after_value(&stack),
            (Expect::Key { .. }, Lex::Str { closed }) => {
                if !closed && !(truncated && at_end) {
                    return false;
                }
                Expect::Colon
            }
            (Expect::Colon, Lex::Colon) => Expect::Value { or_close: false },
            (Expect::CommaOrClose, Lex::Comma) => match stack.last() {
                Some(true) => Expect::Key { or_close: false },
                _ => Expect::Value { or_close: false },
            },
            (Expect::Key { or_close: true } | Expect::CommaOrClose, Lex::RBrace)
                if stack.last() == Some(&true) =>
            {
                stack.pop();
                after_value(&stack)
            }
            (Expect::Value { or_close: true } | Expect::CommaOrClose, Lex::RBracket)
                if stack.last() == Some(&false) =>
            {
                stack.pop();
                after_value(&stack)
            }
            // A literal cut off by the prefix end (`tru`).
            (Expect::Value { .. }, Lex::Invalid) if truncated && at_end => after_value(&stack),
            _ => return false,
        };
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_syntax() {
        for ok in ["0", "-1", "1.5", "1e10", "-0.5E-3", "123"] {
            assert!(is_number(ok.as_bytes()), "{ok}");
        }
        for bad in ["01", "-", "1.", ".5", "1e", "1-2", "--1"] {
            assert!(!is_number(bad.as_bytes()), "{bad}");
        }
    }

    #[test]
    fn validity_check() {
        assert!(looks_valid(br#"{"a": [1, true, null, "x"]}"#, false));
        assert!(looks_valid(b"[]", false));
        assert!(looks_valid(b"{}\n{\"a\":1}\n", false));
        assert!(looks_valid(br#"{"a": "unterminated"#, true));
        assert!(looks_valid(br#"{"a": tr"#, true));
        assert!(!looks_valid(br#"{"a": tr"#, false));
        assert!(!looks_valid(b"[object Object]", false));
        assert!(!looks_valid(b"{foo}", false));
        assert!(!looks_valid(b"[1,]", false));
        assert!(!looks_valid(br#"{"a" 1}"#, false));
        assert!(!looks_valid(b"[1] x", false));
    }
}
