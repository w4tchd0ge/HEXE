//! Read-time syntax runs: a flat, sorted, non-overlapping list of
//! `(span, token)` covering the whole message, built from core regions,
//! head tokens and C2 body tokens. Never touches the bytes.
//!
//! Layers, later wins: regions (start-line, header name / separator /
//! value, blank line, body) → head tokens (method, path, query, version,
//! status, cookies) → body tokens (JSON / markup / form / multipart) →
//! multipart filenames.

use hexe_core::http::{BodyTokenKind, HttpMessage, Region, Span, StartLine, Token, TokenKind};

use crate::theme::Syn;

/// Flat syntax runs.
pub(super) type Runs = Vec<(Span, Syn)>;

fn region_syn(r: Region) -> Syn {
    match r {
        Region::StartLine | Region::Body => Syn::Plain,
        Region::HeaderName => Syn::HttpHeaderName,
        Region::HeaderSeparator => Syn::HttpHeaderSeparator,
        Region::HeaderValue => Syn::HttpHeaderValue,
        Region::BlankLine => Syn::HttpBlankLine,
    }
}

fn status_syn(code: &[u8]) -> Syn {
    match code.first() {
        Some(b'1') => Syn::HttpStatus1xx,
        Some(b'2') => Syn::HttpStatus2xx,
        Some(b'3') => Syn::HttpStatus3xx,
        Some(b'5') => Syn::HttpStatus5xx,
        _ => Syn::HttpStatus4xx,
    }
}

fn head_syn(msg: &HttpMessage, t: &Token) -> Option<Syn> {
    Some(match t.kind {
        TokenKind::Method => Syn::HttpMethod,
        TokenKind::PathSegment => Syn::HttpPath,
        TokenKind::QueryParamName => Syn::HttpQueryName,
        TokenKind::QueryParamValue => Syn::HttpQueryValue,
        TokenKind::Version => Syn::HttpVersion,
        TokenKind::StatusCode => status_syn(msg.span_bytes(t.span)),
        TokenKind::CookieName => Syn::HttpCookieName,
        TokenKind::CookieValue => Syn::HttpCookieValue,
        _ => return None,
    })
}

/// The theme token of a body token kind (also the Render view's HTML
/// source, R4).
pub(crate) fn body_syn(k: BodyTokenKind) -> Syn {
    match k {
        BodyTokenKind::JsonKey => Syn::JsonKey,
        BodyTokenKind::JsonString => Syn::JsonString,
        BodyTokenKind::JsonNumber => Syn::JsonNumber,
        BodyTokenKind::JsonLiteral => Syn::JsonLiteral,
        BodyTokenKind::JsonPunctuation => Syn::JsonPunctuation,
        BodyTokenKind::JsonInvalid => Syn::JsonInvalid,
        BodyTokenKind::MarkupPunctuation => Syn::MarkupPunctuation,
        BodyTokenKind::MarkupTagName => Syn::MarkupTagName,
        BodyTokenKind::MarkupAttrName => Syn::MarkupAttrName,
        BodyTokenKind::MarkupAttrValue => Syn::MarkupAttrValue,
        BodyTokenKind::MarkupText => Syn::MarkupText,
        BodyTokenKind::MarkupComment => Syn::MarkupComment,
        BodyTokenKind::MarkupCData => Syn::MarkupCData,
        BodyTokenKind::MarkupDeclaration => Syn::MarkupDeclaration,
        BodyTokenKind::FormName => Syn::FormName,
        BodyTokenKind::FormValue => Syn::FormValue,
        BodyTokenKind::FormDelimiter => Syn::FormDelimiter,
        BodyTokenKind::MultipartBoundary => Syn::MultipartBoundary,
        BodyTokenKind::PartHeaderName => Syn::PartHeaderName,
        BodyTokenKind::PartHeaderSeparator => Syn::PartHeaderSeparator,
        BodyTokenKind::PartHeaderValue => Syn::PartHeaderValue,
        BodyTokenKind::PartParamValue => Syn::PartParamValue,
        BodyTokenKind::PartBody => Syn::PartBody,
        _ => Syn::Plain,
    }
}

/// Paints `top` (sorted by start; overlapping items are clipped to what is
/// left) over `base` (sorted, non-overlapping). The result is sorted and
/// non-overlapping and covers exactly what `base` covered.
pub(super) fn paint(base: &[(Span, Syn)], top: &[(Span, Syn)]) -> Runs {
    let mut out = Vec::with_capacity(base.len() + 2 * top.len());
    let mut ti = 0;
    for &(bs, bk) in base {
        let mut pos = bs.start;
        while top.get(ti).is_some_and(|(s, _)| s.end <= pos) {
            ti += 1;
        }
        let mut j = ti;
        while pos < bs.end {
            match top.get(j) {
                Some(&(ts, tk)) if ts.start < bs.end => {
                    if ts.start > pos {
                        out.push((Span::new(pos, ts.start), bk));
                        pos = ts.start;
                    }
                    let e = ts.end.min(bs.end);
                    if e > pos {
                        out.push((Span::new(pos, e), tk));
                        pos = e;
                    }
                    if ts.end <= bs.end {
                        j += 1;
                    } else {
                        pos = bs.end;
                    }
                }
                _ => {
                    out.push((Span::new(pos, bs.end), bk));
                    pos = bs.end;
                }
            }
        }
        ti = j;
    }
    merge_adjacent(out)
}

/// Merges adjacent runs with the same token and drops empty ones.
pub(super) fn merge_adjacent(runs: Runs) -> Runs {
    let mut out: Runs = Vec::with_capacity(runs.len());
    for (s, k) in runs {
        match out.last_mut() {
            Some((ls, lk)) if *lk == k && ls.end == s.start => ls.end = s.end,
            _ if s.is_empty() => {}
            _ => out.push((s, k)),
        }
    }
    out
}

/// Builds the runs for `msg`. Body tokens are used only when
/// `body_tokens` is set (not for hex, chunked or encoded bodies). With
/// `body_tokens` off this is cheap (regions and head tokens only): the
/// region-only view shown while a large body is highlighted off-thread.
pub(super) fn build(msg: &HttpMessage, body_tokens: bool) -> Runs {
    let base: Runs = msg
        .regions()
        .iter()
        .map(|(s, r)| (*s, region_syn(*r)))
        .collect();
    let mut runs = paint(&base, &head_tokens(msg));

    if body_tokens {
        let bt = msg.body_tokens();
        let body: Runs = bt
            .tokens
            .iter()
            .map(|t| (t.span, body_syn(t.kind)))
            .collect();
        runs = paint(&runs, &body);
        let mut files: Runs = msg
            .tokens()
            .iter()
            .chain(&bt.selectable)
            .filter(|t| t.kind == TokenKind::MultipartFilename)
            .map(|t| (t.span, Syn::HttpMultipartFilename))
            .collect();
        if !files.is_empty() {
            files.sort_by_key(|(s, _)| (s.start, s.end));
            files.dedup();
            runs = paint(&runs, &files);
        }
    }
    runs
}

/// Runs of the head alone, covering exactly `[0, body start)`. Costs the
/// head, not the body.
pub(super) fn build_head(msg: &HttpMessage) -> Runs {
    let body_start = msg.body_span().start;
    let base: Runs = msg
        .regions()
        .iter()
        .take_while(|(s, _)| s.start < body_start)
        .map(|(s, r)| (Span::new(s.start, s.end.min(body_start)), region_syn(*r)))
        .collect();
    paint(&base, &head_tokens(msg))
}

/// Replaces the runs before `body_start` with `head` (which covers exactly
/// `[0, body_start)`); a run straddling `body_start` keeps its body part.
pub(super) fn replace_head(runs: &mut Runs, head: Runs, body_start: usize) {
    let i = runs.partition_point(|(s, _)| s.end <= body_start);
    if let Some((s, _)) = runs.get_mut(i) {
        if s.start < body_start {
            *s = Span::new(body_start, s.end);
        }
    }
    runs.splice(0..i, head);
}

/// Head tokens (start-line pieces, cookies) as runs, sorted.
fn head_tokens(msg: &HttpMessage) -> Runs {
    let body_start = msg.body_span().start;
    let mut head: Runs = msg
        .tokens()
        .iter()
        .take_while(|t| t.span.start < body_start)
        .filter(|t| t.span.end <= body_start)
        .filter_map(|t| head_syn(msg, t).map(|k| (t.span, k)))
        .collect();
    match &msg.parsed().start {
        StartLine::Request(r) => {
            head.extend(r.query_delimiter.map(|s| (s, Syn::HttpDelimiter)));
            head.extend(r.query_separators.iter().map(|s| (*s, Syn::HttpDelimiter)));
            head.extend(
                r.query_params
                    .iter()
                    .filter_map(|p| p.eq)
                    .map(|s| (s, Syn::HttpDelimiter)),
            );
        }
        StartLine::Response(s) => head.extend(s.reason.map(|r| (r, Syn::HttpReason))),
    }
    head.sort_by_key(|(s, _)| (s.start, s.end));
    head
}

/// Runs after `old` (pre-edit offsets) was replaced by `new_len` bytes,
/// without re-tokenizing: runs before the edit are kept, runs after it are
/// shifted, and the new bytes take the token of the run they were typed
/// into. Used while typing in large bodies (re-highlighting is deferred).
///
/// Works in place: only the runs around the edit are replaced and the tail
/// is offset, so a keystroke never reallocates the (possibly ~1M-entry)
/// list. Adjacent runs with the same token may result; that is harmless.
pub(super) fn shift(runs: &mut Runs, old: Span, new_len: usize) {
    let lo = runs.partition_point(|(s, _)| s.end <= old.start);
    let hi = runs.partition_point(|(s, _)| s.end <= old.end);
    let typed_into = runs
        .get(lo)
        .filter(|(s, _)| s.start <= old.start)
        .or_else(|| lo.checked_sub(1).and_then(|i| runs.get(i)))
        .map_or(Syn::Plain, |(_, k)| *k);
    // Offsets at or after old.end move by new_len - old.len().
    let moved = |p: usize| p + new_len - old.len();
    let mut repl: Runs = Vec::with_capacity(3);
    if let Some((s, k)) = runs.get(lo) {
        if s.start < old.start {
            repl.push((Span::new(s.start, old.start), *k));
        }
    }
    if new_len > 0 {
        repl.push((Span::new(old.start, old.start + new_len), typed_into));
    }
    let mut tail = hi;
    if let Some((s, k)) = runs.get(hi) {
        if s.start < old.end {
            repl.push((Span::new(moved(old.end), moved(s.end)), *k));
            tail = hi + 1;
        }
    }
    let n = repl.len();
    runs.splice(lo..tail, repl);
    if new_len != old.len() {
        for (s, _) in runs.iter_mut().skip(lo + n) {
            *s = Span::new(moved(s.start), moved(s.end));
        }
    }
}

/// Index of the run containing `offset`, searching from `from` (runs are
/// visited in increasing offset order while drawing a row).
pub(super) fn run_index(runs: &Runs, from: usize, offset: usize) -> usize {
    let mut i = from;
    while runs.get(i).is_some_and(|(s, _)| s.end <= offset) {
        i += 1;
    }
    i
}

/// First run that may contain `offset`.
pub(super) fn first_run(runs: &Runs, offset: usize) -> usize {
    runs.partition_point(|(s, _)| s.end <= offset)
}

/// The token of run `i` if it contains `offset`, else plain.
pub(super) fn syn_of(runs: &Runs, i: usize, offset: usize) -> Syn {
    match runs.get(i) {
        Some((s, k)) if s.contains(offset) => *k,
        _ => Syn::Plain,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(a: usize, b: usize) -> Span {
        Span::new(a, b)
    }

    fn covers_exactly(runs: &Runs, len: usize) {
        let mut pos = 0;
        for (sp, _) in runs {
            assert_eq!(sp.start, pos, "{runs:?}");
            assert!(!sp.is_empty());
            pos = sp.end;
        }
        assert_eq!(pos, len);
    }

    #[test]
    fn paint_splits_and_spans_base_runs() {
        let base = vec![(s(0, 5), Syn::Plain), (s(5, 10), Syn::HttpHeaderValue)];
        let top = vec![
            (s(1, 2), Syn::JsonKey),
            (s(4, 7), Syn::JsonString),
            // Overlaps the previous one; only the uncovered part paints.
            (s(6, 8), Syn::JsonNumber),
        ];
        let r = paint(&base, &top);
        covers_exactly(&r, 10);
        assert_eq!(
            r,
            vec![
                (s(0, 1), Syn::Plain),
                (s(1, 2), Syn::JsonKey),
                (s(2, 4), Syn::Plain),
                (s(4, 7), Syn::JsonString),
                (s(7, 8), Syn::JsonNumber),
                (s(8, 10), Syn::HttpHeaderValue),
            ]
        );
    }

    #[test]
    fn build_covers_every_byte_for_any_message() {
        for raw in [
            &b""[..],
            b"GET /a/b?x=1&y=2 HTTP/1.1\r\nCookie: a=b; c=d\r\n\r\n",
            b"HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\n\r\n{\"a\":[1,true]}",
            b"\xff\x00garbage\n\n\n",
        ] {
            let msg = HttpMessage::detect(raw.to_vec());
            covers_exactly(&build(&msg, true), raw.len());
            covers_exactly(&build(&msg, false), raw.len());
        }
    }

    #[test]
    fn head_runs_splice_into_full_runs() {
        for raw in [
            &b""[..],
            b"GET /a/b?x=1&y=2 HTTP/1.1\r\nCookie: a=b; c=d\r\n\r\n",
            b"HTTP/1.1 404 Not Found\r\nContent-Type: application/json\r\n\r\n{\"a\":[1,true]}",
            b"POST / HTTP/1.1\r\nX: y",
            b"\xff\x00garbage\n\n\n",
        ] {
            let msg = HttpMessage::detect(raw.to_vec());
            let full = build(&msg, true);
            let body_start = msg.body_span().start;
            let head = build_head(&msg);
            covers_exactly(&head, body_start);
            // Replacing the head of the full runs with stale head runs and
            // then the fresh ones gives back the full runs.
            let mut runs = full.clone();
            let stale = merge_adjacent(vec![(s(0, body_start), Syn::Plain)]);
            replace_head(&mut runs, stale, body_start);
            replace_head(&mut runs, head, body_start);
            covers_exactly(&runs, raw.len());
            assert_eq!(merge_adjacent(runs), merge_adjacent(full));
        }
        // A run straddling the new body start keeps its body part.
        let mut runs = vec![(s(0, 10), Syn::JsonString)];
        replace_head(&mut runs, vec![(s(0, 4), Syn::HttpMethod)], 4);
        assert_eq!(
            runs,
            vec![(s(0, 4), Syn::HttpMethod), (s(4, 10), Syn::JsonString)]
        );
    }

    #[test]
    fn shift_keeps_runs_tiling() {
        let runs = vec![
            (s(0, 3), Syn::JsonKey),
            (s(3, 4), Syn::JsonPunctuation),
            (s(4, 9), Syn::JsonString),
        ];
        let shifted = |old: Span, n: usize| {
            let mut r = runs.clone();
            shift(&mut r, old, n);
            r
        };
        // Typing inside the string grows it.
        let r = shifted(s(6, 6), 2);
        covers_exactly(&r, 11);
        assert_eq!(merge_adjacent(r)[2], (s(4, 11), Syn::JsonString));
        // Deleting across a boundary.
        let r = shifted(s(2, 5), 0);
        covers_exactly(&r, 6);
        assert_eq!(
            merge_adjacent(r),
            vec![(s(0, 2), Syn::JsonKey), (s(2, 6), Syn::JsonString)]
        );
        // Replacing everything; deleting everything; appending at the end.
        covers_exactly(&shifted(s(0, 9), 1), 1);
        assert!(shifted(s(0, 9), 0).is_empty());
        let r = shifted(s(9, 9), 3);
        covers_exactly(&r, 12);
        assert_eq!(merge_adjacent(r).last(), Some(&(s(4, 12), Syn::JsonString)));
        let mut empty = Vec::new();
        shift(&mut empty, s(0, 0), 2);
        covers_exactly(&empty, 2);
    }

    #[test]
    fn status_classes() {
        assert_eq!(status_syn(b"204"), Syn::HttpStatus2xx);
        assert_eq!(status_syn(b"302"), Syn::HttpStatus3xx);
        assert_eq!(status_syn(b"503"), Syn::HttpStatus5xx);
        assert_eq!(status_syn(b"101"), Syn::HttpStatus1xx);
        assert_eq!(status_syn(b"x"), Syn::HttpStatus4xx);
    }
}
