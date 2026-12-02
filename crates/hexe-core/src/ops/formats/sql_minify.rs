//! `sql-minify`: CyberChef's SQL minifier (every whitespace run becomes one
//! space, none before a parenthesis), made safe for literals and comments:
//! nothing but whitespace is ever removed, and a line comment keeps the
//! line break that ends it. Strings and comments are found with the rules
//! of `sql_lex` (those of the beautifier's crate).

use serde_json::Value;

use super::common::typed;
use super::sql_lex::{opaque_at, Opaque};
use crate::ops::{ArgsError, Capped, OpCx, OpError, OpGroup, OpSpec, Operation};

/// Bytes of input between two cancellation checks.
const CHECK_EVERY: usize = 64 * 1024;

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "sql-minify",
    help: "Put SQL on one line, whitespace collapsed",
    description: "Collapses every run of whitespace (JavaScript's \\s set, as CyberChef) to one space and removes the whitespace before each ( and ), as CyberChef's SQL Minify intends. Unlike CyberChef, quoted strings and identifiers and /* */ comments are copied as written, a -- or # line comment keeps its line break (on one line it would swallow the rest of the query, or an injection payload's tail), and every space before a parenthesis goes, not only the first. Leading and trailing whitespace is removed (CyberChef leaves one space). Bytes that are not UTF-8 are passed through.",
    title: "SQL minify",
    group: OpGroup::Formats,
    names: &["SQL Minify"],
    keywords: &["compact", "format", "whitespace", "query", "one line"],
    args: &[],
    build,
    summary: None,
};

/// A built `sql-minify`.
#[derive(Debug, Clone, Copy)]
struct Minify;

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    typed(SPEC.args, args)?;
    Ok(Box::new(Minify))
}

/// The length of the whitespace character at the start of `rest`, if it
/// is one of JavaScript's `\s`: ASCII TAB, LF, VT, FF, CR, space, and in
/// UTF-8 U+00A0, U+1680, U+2000–U+200A, U+2028, U+2029, U+202F, U+205F,
/// U+3000 and U+FEFF.
fn whitespace_len(rest: &[u8]) -> Option<usize> {
    match rest {
        [b'\t' | b'\n' | 0x0B | 0x0C | b'\r' | b' ', ..] => Some(1),
        [0xC2, 0xA0, ..] => Some(2),
        [0xE1, 0x9A, 0x80, ..]
        | [0xE2, 0x80, 0x80..=0x8A | 0xA8 | 0xA9 | 0xAF, ..]
        | [0xE2, 0x81, 0x9F, ..]
        | [0xE3, 0x80, 0x80, ..]
        | [0xEF, 0xBB, 0xBF, ..] => Some(3),
        _ => None,
    }
}

/// Where the whitespace run at `i` ends.
fn skip_whitespace(input: &[u8], mut i: usize) -> usize {
    while let Some(len) = whitespace_len(input.get(i..).unwrap_or_default()) {
        i += len;
    }
    i
}

impl Minify {
    fn go(input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut out = Capped::new(cx.limit, input.len());
        // A whitespace run waits here until the next token shows whether
        // it is written.
        let mut space = false;
        let mut i = 0;
        let mut next_check = CHECK_EVERY;
        while let Some(&b) = input.get(i) {
            if i >= next_check {
                cx.check()?;
                next_check = i.saturating_add(CHECK_EVERY);
            }
            let after = skip_whitespace(input, i);
            if after > i {
                space = true;
                i = after;
                continue;
            }
            let (kind, end) = opaque_at(input, i).map_or((None, i + 1), |(k, e)| (Some(k), e));
            // No space before a parenthesis or at the start.
            if std::mem::take(&mut space) && b != b'(' && b != b')' && out.len() > 0 {
                out.push_byte(b' ')?;
            }
            out.push(input.get(i..end).unwrap_or_default())?;
            i = end.max(i + 1);
            if kind == Some(Opaque::LineComment) {
                // The line break that ends the comment, as written; the
                // whitespace after it goes.
                let brk = match input.get(i..).unwrap_or_default() {
                    [b'\r', b'\n', ..] => 2,
                    [b'\r' | b'\n', ..] => 1,
                    _ => 0,
                };
                let next = skip_whitespace(input, i + brk);
                if next < input.len() {
                    out.push(input.get(i..i + brk).unwrap_or_default())?;
                }
                i = next;
            }
        }
        Ok(out.into_inner())
    }
}

impl Operation for Minify {
    fn id(&self) -> &'static str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        Self::go(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        Self::go(input, cx)
    }
}
