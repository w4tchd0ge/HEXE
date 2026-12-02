//! The few lexical rules of SQL that `sql-minify` and `sql-beautify` need,
//! read the way the `sqlformat` crate reads them so all three agree on what
//! is a string or a comment: `'…'` and `"…"` (a doubled quote or a
//! backslash before the quote escapes it), `` `…` `` (doubled backtick),
//! `-- …` and `# …` to the end of the line, `/* … */` (to the end of the
//! input when unterminated). An unterminated string runs to the end.

/// A token that is copied as written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Opaque {
    /// A quoted string or identifier.
    Quoted,
    /// `-- …` or `# …`, without its line break.
    LineComment,
    /// `/* … */`.
    BlockComment,
}

/// The opaque token starting at `i`, if one does, and where it ends.
pub(super) fn opaque_at(input: &[u8], i: usize) -> Option<(Opaque, usize)> {
    let next = input.get(i + 1).copied();
    match input.get(i)? {
        b'\'' => Some((Opaque::Quoted, quoted_end(input, i, b'\'', b"'\\"))),
        b'"' => Some((Opaque::Quoted, quoted_end(input, i, b'"', b"\"\\"))),
        b'`' => Some((Opaque::Quoted, quoted_end(input, i, b'`', b"`"))),
        b'#' => Some((Opaque::LineComment, line_end(input, i))),
        b'-' if next == Some(b'-') => Some((Opaque::LineComment, line_end(input, i))),
        b'/' if next == Some(b'*') => Some((Opaque::BlockComment, block_end(input, i))),
        _ => None,
    }
}

/// Just past the closing `quote` of the token opening at `start`, or the
/// end of the input. `escapes` are the bytes that, followed by the quote,
/// escape it.
fn quoted_end(input: &[u8], start: usize, quote: u8, escapes: &[u8]) -> usize {
    let mut i = start + 1;
    while let Some(&b) = input.get(i) {
        if escapes.contains(&b) && input.get(i + 1) == Some(&quote) {
            i += 2;
            continue;
        }
        if b == quote {
            return i + 1;
        }
        i += 1;
    }
    input.len()
}

/// The line break after `start` (not included), or the end of the input.
fn line_end(input: &[u8], start: usize) -> usize {
    input
        .get(start..)
        .and_then(|rest| rest.iter().position(|&b| b == b'\n' || b == b'\r'))
        .map_or(input.len(), |p| start + p)
}

/// Just past the `*/` closing the comment at `start`, or the end of the
/// input.
fn block_end(input: &[u8], start: usize) -> usize {
    input
        .get(start + 2..)
        .and_then(|rest| rest.windows(2).position(|w| w == b"*/"))
        .map_or(input.len(), |p| start + 2 + p + 2)
}

/// An ASCII word byte; a byte of a multi-byte character may be one too.
fn wordish(b: Option<&u8>) -> bool {
    b.is_some_and(|&b| b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80)
}

/// An upper bound of how deep `sqlformat` nests blocks in `input`: opening
/// `(` and `CASE`, closing `)` and `END`, outside strings and comments. It
/// errs high: `CASE` counts whatever comes before it, `END` only between
/// non-word bytes, and a close never takes the count below zero.
pub(super) fn max_depth(input: &[u8]) -> usize {
    let (mut depth, mut max) = (0usize, 0usize);
    let mut i = 0;
    while let Some(&b) = input.get(i) {
        if let Some((_, end)) = opaque_at(input, i) {
            i = end.max(i + 1);
            continue;
        }
        let word = |w: &[u8]| {
            input
                .get(i..i + w.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(w))
                && !wordish(input.get(i + w.len()))
        };
        if b == b'(' || word(b"case") {
            depth += 1;
            max = max.max(depth);
        } else if b == b')'
            || (word(b"end") && !wordish(i.checked_sub(1).and_then(|p| input.get(p))))
        {
            depth = depth.saturating_sub(1);
        }
        i += 1;
    }
    max
}
