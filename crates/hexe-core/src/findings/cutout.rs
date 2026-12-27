//! Cut-outs of a message: the few lines around a mark that prove a
//! finding, for its page and for a Markdown copy.
//!
//! A cut-out is a byte range into the pinned bytes, so marks, line numbers
//! and copies keep mapping back exactly. Bytes are hostile: a message can
//! be one line of 32 MiB, so every cut-out has a byte cap as well as a line
//! count. Making one counts the lines above it, which reads the message:
//! never on the UI thread ([`super::FindingsStore::places`]).

use std::ops::Range;

use bytes::Bytes;

use super::evidence::{BlobRef, Exchange, Side};
use super::id::EvidenceId;
use crate::net::Target;

/// Lines above and below the mark a [`PlaceCut`] carries; a page shows as
/// many of them as it has room for.
pub const PLACE_CONTEXT: usize = 12;
/// Bytes of one side of a [`PlaceCut`].
pub const PLACE_BYTES: usize = 8 * 1024;
/// Longest request path of a [`PlaceCut`], in bytes.
const PATH_BYTES: usize = 2 * 1024;

/// One place of a finding: an exchange, cut to what proves it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaceCut {
    /// The exchange evidence it is.
    pub evidence: EvidenceId,
    /// Where the request went.
    pub target: Target,
    /// The method on the request line (lossy; empty when there is none).
    pub method: String,
    /// The request target on it (lossy, cut at 2 KiB).
    pub path: String,
    /// The status code on the response's start line.
    pub status: Option<u16>,
    /// The request.
    pub request: CutSide,
    /// The response.
    pub response: CutSide,
}

impl PlaceCut {
    /// The side the proof is on: that of the first mark, else the request.
    pub fn proof(&self) -> Side {
        let marked = |s: &CutSide| matches!(s, CutSide::Cut(c) if !c.marks.is_empty());
        if marked(&self.response) && !marked(&self.request) {
            Side::Response
        } else {
            Side::Request
        }
    }
}

/// One side of a [`PlaceCut`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CutSide {
    /// No such message was recorded.
    NotRecorded,
    /// It was recorded, but its bytes cannot be read any more.
    Lost,
    /// The lines around the mark.
    Cut(SideCut),
}

/// The cut of one message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SideCut {
    /// The bytes shown.
    pub bytes: Bytes,
    /// Where they start in the message.
    pub offset: usize,
    /// The number of the first line, from 1.
    pub first_line: usize,
    /// The marks in `bytes`, as ranges into it, in order.
    pub marks: Vec<Range<usize>>,
    /// Length of the whole message.
    pub total: usize,
}

/// Cuts one side of `x` out of its `bytes`.
pub(super) fn side(x: &Exchange, side: Side, bytes: &Bytes) -> SideCut {
    let ranges = || {
        x.highlights
            .iter()
            .filter(|h| h.side == side)
            .map(|h| h.range.start as usize..h.range.end as usize)
            .filter(|r| r.start < r.end && r.end <= bytes.len())
    };
    let cut = around(
        bytes,
        ranges().min_by_key(|r| r.start),
        PLACE_CONTEXT,
        PLACE_BYTES,
    );
    let mut marks: Vec<Range<usize>> = ranges()
        .filter(|r| r.start < cut.range.end && r.end > cut.range.start)
        .map(|r| {
            r.start.max(cut.range.start) - cut.range.start
                ..r.end.min(cut.range.end) - cut.range.start
        })
        .collect();
    marks.sort_by_key(|r| (r.start, r.end));
    marks.dedup();
    SideCut {
        // A copy: a slice would keep up to 32 MiB alive for a few lines.
        bytes: Bytes::copy_from_slice(bytes.get(cut.range.clone()).unwrap_or_default()),
        offset: cut.range.start,
        first_line: cut.first_line,
        marks,
        total: bytes.len(),
    }
}

/// The method and request target on a request's first line.
pub(super) fn request_line(bytes: &[u8]) -> (String, String) {
    let line = bytes.get(first_line(bytes, PATH_BYTES)).unwrap_or_default();
    let line = String::from_utf8_lossy(line);
    let mut words = line.split_ascii_whitespace();
    let method = words.next().unwrap_or_default().to_owned();
    (method, words.next().unwrap_or_default().to_owned())
}

/// The status code on a response's first line.
pub(super) fn status_code(bytes: &[u8]) -> Option<u16> {
    let line = bytes.get(first_line(bytes, 64)).unwrap_or_default();
    std::str::from_utf8(line)
        .ok()?
        .split_ascii_whitespace()
        .nth(1)?
        .parse()
        .ok()
        .filter(|c| (100..1000).contains(c))
}

/// The blobs of `x`, by side.
pub(super) fn blob_of(x: &Exchange, side: Side) -> Option<BlobRef> {
    match side {
        Side::Request => Some(x.request),
        Side::Response => x.response,
    }
}

/// The part of a message to show.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Cutout {
    /// Its bytes.
    pub range: Range<usize>,
    /// The number of its first line in the message, from 1.
    pub first_line: usize,
}

/// The lines of `bytes` from `context` above `mark` to `context` below its
/// start (the top of the message without a mark), at most `max_bytes`. A
/// line too long for the cap is cut inside, near the mark, on a UTF-8
/// boundary where there is one.
pub fn around(
    bytes: &[u8],
    mark: Option<Range<usize>>,
    context: usize,
    max_bytes: usize,
) -> Cutout {
    let lines = context.saturating_mul(2).saturating_add(1);
    let mark = mark.filter(|m| m.start < bytes.len()).unwrap_or(0..0);
    let floor = mark.start.saturating_sub(max_bytes / 2);
    // Upwards: `context` line starts, not below the floor.
    let mut start = line_start(bytes, mark.start, floor);
    let mut above = 0;
    while above < context && start > floor {
        start = line_start(bytes, start.saturating_sub(1), floor);
        above += 1;
    }
    let start = char_start(bytes, start);
    let ceil = start.saturating_add(max_bytes).min(bytes.len());
    // Downwards: the rest of the lines.
    let mut end = mark.start.max(start);
    for _ in 0..lines.saturating_sub(above) {
        end = line_end(bytes, end, ceil);
        if end >= ceil {
            break;
        }
    }
    let end = if end < bytes.len() {
        char_start(bytes, end).max(start).max(mark.start.min(end))
    } else {
        end
    };
    Cutout {
        range: start..end,
        first_line: 1 + count_lines(bytes.get(..start).unwrap_or_default()),
    }
}

/// The first line of `bytes` with its line break, at most `max` bytes.
pub fn first_line(bytes: &[u8], max: usize) -> Range<usize> {
    let end = line_end(bytes, 0, max.min(bytes.len()));
    0..char_start(bytes, end)
}

fn count_lines(bytes: &[u8]) -> usize {
    bytes.iter().filter(|b| **b == b'\n').count()
}

/// Where the line holding `at` starts, not before `floor`.
fn line_start(bytes: &[u8], at: usize, floor: usize) -> usize {
    bytes
        .get(floor..at)
        .and_then(|s| s.iter().rposition(|b| *b == b'\n'))
        .map_or(floor.min(at), |i| floor + i + 1)
}

/// Past the line break of the line holding `at`, not after `ceil`.
fn line_end(bytes: &[u8], at: usize, ceil: usize) -> usize {
    bytes
        .get(at..ceil)
        .and_then(|s| s.iter().position(|b| *b == b'\n'))
        .map_or(ceil, |i| at + i + 1)
}

/// `at`, moved back over at most three UTF-8 continuation bytes.
fn char_start(bytes: &[u8], at: usize) -> usize {
    let mut i = at;
    for _ in 0..3 {
        match bytes.get(i) {
            Some(b) if b & 0xC0 == 0x80 && i > 0 => i -= 1,
            _ => break,
        }
    }
    // Not a character after all (binary): cut where asked.
    match bytes.get(i) {
        Some(b) if b & 0xC0 == 0x80 => at,
        _ => i,
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const RESPONSE: &[u8] = b"HTTP/1.1 200 OK\r\nServer: x\r\n\r\none\ntwo\nthree\nfour\nfive\n";

    fn text(c: &Cutout) -> &'static str {
        std::str::from_utf8(&RESPONSE[c.range.clone()]).unwrap()
    }

    #[test]
    fn the_lines_around_a_mark_and_their_number() {
        let at = RESPONSE.windows(5).position(|w| w == b"three").unwrap();
        let c = around(RESPONSE, Some(at..at + 5), 1, 4096);
        assert_eq!(text(&c), "two\nthree\nfour\n");
        assert_eq!(c.first_line, 5);
    }

    #[test]
    fn a_mark_near_an_end_gets_what_there_is() {
        let c = around(RESPONSE, Some(0..4), 1, 4096);
        assert_eq!(c.first_line, 1);
        assert!(text(&c).starts_with("HTTP/1.1"));
        let at = RESPONSE.len() - 5;
        let c = around(RESPONSE, Some(at..at + 4), 1, 4096);
        assert_eq!(text(&c), "four\nfive\n");
    }

    #[test]
    fn no_mark_shows_the_top() {
        let c = around(RESPONSE, None, 1, 4096);
        assert_eq!(text(&c), "HTTP/1.1 200 OK\r\nServer: x\r\n\r\n");
        assert_eq!(
            around(b"", None, 3, 4096),
            Cutout {
                range: 0..0,
                first_line: 1
            }
        );
    }

    #[test]
    fn one_huge_line_is_cut_near_the_mark() {
        let mut bytes = vec![b'a'; 3 << 20];
        let at = 2 << 20;
        bytes[at..at + 4].copy_from_slice(b"MARK");
        let c = around(&bytes, Some(at..at + 4), 2, 1024);
        assert!(c.range.len() <= 1024, "{c:?}");
        assert!(c.range.start <= at && at + 4 <= c.range.end, "{c:?}");
    }

    fn exchange_with(request: &[u8], response: &[u8], marks: Vec<(Side, Range<u32>)>) -> Exchange {
        Exchange {
            request: BlobRef::of(request),
            response: Some(BlobRef::of(response)),
            target: Target::new(crate::net::Scheme::Https, "a.example", 443),
            source_history: None,
            request_truncated: false,
            response_truncated: false,
            highlights: marks
                .into_iter()
                .map(|(s, r)| crate::findings::Highlight::new(s, r))
                .collect(),
        }
    }

    #[test]
    fn marks_move_into_the_cut() {
        let at = u32::try_from(RESPONSE.windows(5).position(|w| w == b"three").unwrap()).unwrap();
        let x = exchange_with(
            b"GET / HTTP/1.1",
            RESPONSE,
            vec![(Side::Response, at..at + 5)],
        );
        let cut = side(&x, Side::Response, &Bytes::from_static(RESPONSE));
        assert_eq!(cut.marks.len(), 1);
        assert_eq!(&cut.bytes[cut.marks[0].clone()], b"three");
        assert_eq!(cut.total, RESPONSE.len());
        // The other side has none.
        assert!(
            side(&x, Side::Request, &Bytes::from_static(b"GET / HTTP/1.1"))
                .marks
                .is_empty()
        );
    }

    #[test]
    fn start_lines_are_read_from_hostile_bytes() {
        assert_eq!(
            request_line(b"GET /a?b HTTP/1.1\r\nHost: x\r\n"),
            ("GET".into(), "/a?b".into())
        );
        assert_eq!(request_line(b"\r\n\r\n"), (String::new(), String::new()));
        assert_eq!(request_line(&[0xff; 9000]).1, "");
        assert_eq!(status_code(b"HTTP/1.1 404 Not Found\r\n"), Some(404));
        assert_eq!(status_code(b"HTTP/2 999999"), None);
        assert_eq!(status_code(&[0xff, 0xfe]), None);
    }

    proptest! {
        /// Any bytes, any mark (also outside the message): in bounds, under
        /// the cap, and the mark's start is in it.
        #[test]
        fn a_cut_is_in_bounds_and_holds_the_mark(
            bytes in proptest::collection::vec(any::<u8>(), 0..400),
            start in 0usize..450,
            len in 0usize..60,
            context in 0usize..6,
            cap in 16usize..200,
        ) {
            let c = around(&bytes, Some(start..start + len), context, cap);
            prop_assert!(c.range.start <= c.range.end && c.range.end <= bytes.len());
            prop_assert!(c.range.len() <= cap + 3);
            prop_assert!(c.first_line >= 1);
            if start < bytes.len() {
                prop_assert!(c.range.start <= start);
                prop_assert!(start <= c.range.end);
            }
            let head = first_line(&bytes, cap);
            prop_assert!(head.end <= bytes.len());
        }
    }
}
