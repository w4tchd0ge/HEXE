//! Span-exact, lenient `multipart/*` body parsing (RFC 2046 §5.1).
//!
//! A delimiter is `--boundary` at the start of a line (the body start or just
//! after an LF); the line break *before* it belongs to the delimiter, not to
//! the preceding part. `--boundary--` closes the body; anything after it is
//! epilogue and ignored. Malformed input degrades gracefully: a missing close
//! delimiter makes the last part run to the end of the body, a part without
//! a blank line is all headers with an empty body, and CRLF and bare-LF line
//! breaks are both accepted.
//!
//! A line only counts as a delimiter if `--boundary` is followed by nothing
//! but an optional `--`, transport padding (spaces/tabs) and the line break
//! (RFC 2046 grammar), so a line such as `--boundaryXYZ` inside a part body
//! does not split the part.
//!
//! Work is linear in the body length: delimiter candidates are only checked
//! at line starts and every comparison stops at the first mismatch. Memory is
//! bounded too, because this runs eagerly on untrusted proxy traffic of any
//! size: at most [`MAX_PARTS`] parts and [`MAX_PART_HEADERS`] part headers in
//! total are modelled, and [`Multipart::truncated`] says when more existed.

use super::parse::{
    at, fold_into, header_is, is_ws, parse_header, parse_header_params, split_header_value, Header,
    Line, LineEnding, Param,
};
use super::span::Span;
use super::token::TokenKind;

/// Boundaries longer than this are not searched for (RFC 2046 allows 70).
pub const MAX_BOUNDARY_LEN: usize = 256;
/// At most this many parts are modelled; further parts are not parsed.
pub const MAX_PARTS: usize = 1024;
/// At most this many part header fields are modelled across all parts;
/// further header lines are skipped (their part's body is still found).
pub const MAX_PART_HEADERS: usize = 8192;

/// A parsed `multipart/*` body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Multipart {
    /// The boundary value (quotes excluded), in the header or the body.
    pub boundary: Span,
    /// Every delimiter line (`--boundary`, `--boundary--`, plus any transport
    /// padding), excluding the terminator, in order.
    pub delimiters: Vec<Span>,
    /// The parts between delimiters, in order.
    pub parts: Vec<MultipartPart>,
    /// True if a close delimiter (`--boundary--`) was found.
    pub closed: bool,
    /// True if the body has more parts than [`MAX_PARTS`] or more part
    /// headers than [`MAX_PART_HEADERS`]; the excess is not modelled.
    pub truncated: bool,
}

/// One part of a multipart body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultipartPart {
    /// From the first header byte to the end of the part body.
    pub span: Span,
    /// The part's header fields (same model as message headers).
    pub headers: Vec<Header>,
    /// The empty line that ends the part headers, if present.
    pub blank_line: Option<Span>,
    /// The part body (empty when there is no blank line).
    pub body: Span,
    /// The `name` parameter of `Content-Disposition`, quotes excluded.
    pub name: Option<Span>,
    /// The `filename` parameter of `Content-Disposition`, quotes excluded;
    /// without one, the raw (still RFC 5987-encoded) `filename*` value.
    pub filename: Option<Span>,
    /// The value of the part's `Content-Type` header, if any.
    pub content_type: Option<Span>,
}

impl Multipart {
    /// Named parts as body parameters (see [`ParsedMessage::body_params`](super::ParsedMessage::body_params)).
    pub(crate) fn params(&self) -> Vec<Param> {
        self.parts
            .iter()
            .filter_map(|p| {
                let name = p.name?;
                Some(Param {
                    span: Span::new(name.start, p.body.end),
                    name,
                    eq: None,
                    value: Some(p.body),
                })
            })
            .collect()
    }

    /// Selection tokens other than the name/value pairs from [`params`](Self::params):
    /// part header names and values, and filenames.
    pub(crate) fn extra_tokens(&self) -> impl Iterator<Item = (TokenKind, Span)> + '_ {
        self.parts.iter().flat_map(|p| {
            p.headers
                .iter()
                .flat_map(|h| {
                    let name = h.separator.map(|_| (TokenKind::PartHeaderName, h.name));
                    name.into_iter()
                        .chain([(TokenKind::PartHeaderValue, h.value)])
                })
                .chain(p.filename.map(|f| (TokenKind::MultipartFilename, f)))
        })
    }
}

/// `raw` without one pair of surrounding double quotes.
pub(crate) fn unquote(buf: &[u8], raw: Span) -> Span {
    let b = raw.slice(buf);
    if b.len() >= 2 && b.first() == Some(&b'"') && b.last() == Some(&b'"') {
        Span::new(raw.start + 1, raw.end - 1)
    } else {
        raw
    }
}

/// The line starting at `from`, never reading at or past `end`.
fn line_within(buf: &[u8], from: usize, end: usize) -> Line {
    let rest = Span::new(from, end).slice(buf);
    match rest.iter().position(|&b| b == b'\n') {
        Some(p) => {
            let nl = from + p;
            if p > 0 && at(buf, nl - 1) == Some(b'\r') {
                Line {
                    content: Span::new(from, nl - 1),
                    ending: Span::new(nl - 1, nl + 1),
                    line_ending: LineEnding::Crlf,
                }
            } else {
                Line {
                    content: Span::new(from, nl),
                    ending: Span::new(nl, nl + 1),
                    line_ending: LineEnding::Lf,
                }
            }
        }
        None => {
            let end = end.max(from);
            Line {
                content: Span::new(from, end),
                ending: Span::empty(end),
                line_ending: LineEnding::Missing,
            }
        }
    }
}

/// True if a delimiter line starts at `pos`: `--boundary`, an optional
/// `--`, optional spaces/tabs, then a line break or the end of the body.
fn delimiter_at(buf: &[u8], pos: usize, end: usize, boundary: &[u8]) -> bool {
    let dashes = pos + 2;
    let after = dashes + boundary.len();
    if !(Span::new(pos, dashes).slice(buf) == b"--"
        && after <= end
        && Span::new(dashes, after).slice(buf) == boundary)
    {
        return false;
    }
    let mut i = after;
    if Span::new(i, i + 2).slice(buf) == b"--" && i + 2 <= end {
        i += 2;
    }
    while i < end && at(buf, i).is_some_and(is_ws) {
        i += 1;
    }
    i >= end
        || matches!(at(buf, i), Some(b'\n'))
        || (at(buf, i) == Some(b'\r') && (i + 1 >= end || at(buf, i + 1) == Some(b'\n')))
}

/// Parses `body` as multipart with the given boundary. `None` if the boundary
/// is empty or implausibly long, or if no delimiter occurs in the body.
pub fn parse_multipart(buf: &[u8], body: Span, boundary: Span) -> Option<Multipart> {
    let b = boundary.slice(buf);
    if b.is_empty() || b.len() > MAX_BOUNDARY_LEN {
        return None;
    }
    let end = body.end.min(buf.len());

    // Delimiter starts, scanning line starts only. One delimiter beyond
    // MAX_PARTS is kept so the last modelled part is properly bounded.
    let mut starts = Vec::new();
    let mut truncated = false;
    let mut pos = body.start;
    while pos < end {
        if delimiter_at(buf, pos, end, b) {
            if starts.len() > MAX_PARTS {
                truncated = true;
                break;
            }
            starts.push(pos);
        }
        match Span::new(pos, end)
            .slice(buf)
            .iter()
            .position(|&c| c == b'\n')
        {
            Some(p) => pos += p + 1,
            None => break,
        }
    }
    if starts.is_empty() {
        return None;
    }

    let mut mp = Multipart {
        boundary,
        delimiters: Vec::new(),
        parts: Vec::new(),
        closed: false,
        truncated,
    };
    let mut header_budget = MAX_PART_HEADERS;
    for (i, &d) in starts.iter().enumerate() {
        let after = d + 2 + b.len();
        let is_close = Span::new(after, after + 2).slice(buf) == b"--";
        let line = line_within(buf, d, end);
        mp.delimiters.push(line.content);
        if is_close {
            mp.closed = true;
            break;
        }
        if line.line_ending == LineEnding::Missing {
            break;
        }
        if truncated && i + 1 == starts.len() {
            // The part after this delimiter is beyond MAX_PARTS.
            break;
        }
        let part_start = line.ending.end;
        let part_end = match starts.get(i + 1) {
            Some(&next) => {
                let mut e = next;
                if e > part_start && at(buf, e - 1) == Some(b'\n') {
                    e -= 1;
                    if e > part_start && at(buf, e - 1) == Some(b'\r') {
                        e -= 1;
                    }
                }
                e.max(part_start)
            }
            None => end,
        };
        let part = parse_part(buf, Span::new(part_start, part_end), &mut header_budget);
        mp.truncated |= part.1;
        mp.parts.push(part.0);
    }
    Some(mp)
}

/// Parses one part; `budget` is the number of header fields that may still
/// be modelled. Also returns whether any header line was skipped.
fn parse_part(buf: &[u8], span: Span, budget: &mut usize) -> (MultipartPart, bool) {
    let mut headers: Vec<Header> = Vec::new();
    let mut blank_line = None;
    let mut skipped = false;
    let mut pos = span.start;
    while pos < span.end {
        let line = line_within(buf, pos, span.end);
        pos = line.ending.end;
        if line.content.is_empty() {
            blank_line = Some(line.ending);
            break;
        }
        let continues = at(buf, line.content.start).is_some_and(is_ws);
        if skipped {
            // Over budget: keep scanning for the blank line only. (A
            // continuation must not fold into an earlier, kept header.)
        } else if let (true, Some(prev)) = (continues, headers.last_mut()) {
            fold_into(buf, prev, line);
        } else if *budget > 0 {
            *budget -= 1;
            headers.push(parse_header(buf, line));
        } else {
            skipped = true;
        }
        if line.line_ending == LineEnding::Missing {
            break;
        }
    }
    let body = match blank_line {
        Some(bl) => Span::new(bl.end, span.end),
        None => Span::empty(span.end),
    };
    let mut part = MultipartPart {
        span,
        headers,
        blank_line,
        body,
        name: None,
        filename: None,
        content_type: None,
    };
    for h in &part.headers {
        if header_is(buf, h, b"content-disposition") {
            let (_, params) = split_header_value(buf, h.value);
            let mut ext_filename = None;
            for p in parse_header_params(buf, params) {
                let n = p.name.slice(buf);
                if n.eq_ignore_ascii_case(b"name") && part.name.is_none() {
                    part.name = p.value.filter(|v| !v.is_empty());
                } else if n.eq_ignore_ascii_case(b"filename") && part.filename.is_none() {
                    part.filename = p.value.filter(|v| !v.is_empty());
                } else if n.eq_ignore_ascii_case(b"filename*") && ext_filename.is_none() {
                    ext_filename = p.value.filter(|v| !v.is_empty());
                }
            }
            part.filename = part.filename.or(ext_filename);
        } else if header_is(buf, h, b"content-type") && part.content_type.is_none() {
            part.content_type = Some(h.value);
        }
    }
    (part, skipped)
}
