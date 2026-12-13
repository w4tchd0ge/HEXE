//! The head cutter: one piece per head line.
//!
//! The head ends where the store's parser says it does
//! ([`crate::http::parse::head_end`], the rule behind
//! `HttpMessage::body_span` and so behind today's head index and head
//! reads): just past the first blank line after the start line, or at the
//! end of the bytes when there is no blank line.
//!
//! Each line is a piece *including* its terminator (`\r\n` or a bare
//! `\n`): the start line first, the blank separator line as a piece of its
//! own. A header line repeated across messages (`Host`, `User-Agent`,
//! `Server`, …) is therefore stored once.
//!
//! **Hostile heads.** A line longer than [`MAX_LINE`] is cut into
//! `MAX_LINE`-sized pieces, and after [`MAX_HEAD_PIECES`] pieces the cutter
//! stops: [`HeadLines::consumed`] says where, and the rest of the head goes
//! to the body chunker. No input creates an unbounded number of tiny pieces.

use std::ops::Range;

pub use crate::http::parse::head_end;

/// Longest head-line piece; a longer line is cut into pieces of this size.
pub const MAX_LINE: usize = 8 * 1024;
/// Most head pieces of one message; what follows is left to the body
/// chunker.
pub const MAX_HEAD_PIECES: usize = 512;

/// The head-line pieces of a message, as byte ranges. See [`head_lines`].
#[derive(Debug, Clone)]
pub struct HeadLines<'a> {
    head: &'a [u8],
    pos: usize,
    count: usize,
}

impl HeadLines<'_> {
    /// How many bytes the pieces yielded so far cover. After the iterator
    /// ends this is where the body chunker starts: the head's end, or
    /// earlier when the piece cap stopped the cutter.
    pub const fn consumed(&self) -> usize {
        self.pos
    }

    /// Where the head ends (and the body starts) in the message.
    pub const fn head_end(&self) -> usize {
        self.head.len()
    }
}

impl Iterator for HeadLines<'_> {
    type Item = Range<usize>;

    fn next(&mut self) -> Option<Range<usize>> {
        if self.count >= MAX_HEAD_PIECES {
            return None;
        }
        let rest = self.head.get(self.pos..).filter(|r| !r.is_empty())?;
        let window = rest.get(..rest.len().min(MAX_LINE)).unwrap_or(rest);
        let len = match window.iter().position(|&b| b == b'\n') {
            Some(p) => p + 1,
            None => window.len(),
        };
        let start = self.pos;
        self.pos = start + len;
        self.count += 1;
        Some(start..self.pos)
    }
}

/// Cuts the head of `message` into line pieces: consecutive, non-empty
/// ranges starting at 0. Empty input yields nothing; nothing is allocated.
pub fn head_lines(message: &[u8]) -> HeadLines<'_> {
    let end = head_end(message);
    HeadLines {
        head: message.get(..end).unwrap_or(message),
        pos: 0,
        count: 0,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::http::parse::{parse, MessageKind};

    fn lines(msg: &[u8]) -> (Vec<&[u8]>, usize) {
        let mut it = head_lines(msg);
        let mut out = Vec::new();
        for r in it.by_ref() {
            out.push(msg.get(r).unwrap());
        }
        (out, it.consumed())
    }

    #[test]
    fn one_piece_per_line_with_its_terminator() {
        let msg = b"GET / HTTP/1.1\r\nHost: a\r\nX: y\r\n\r\nbody\r\nmore";
        let (pieces, consumed) = lines(msg);
        assert_eq!(
            pieces,
            vec![
                &b"GET / HTTP/1.1\r\n"[..],
                b"Host: a\r\n",
                b"X: y\r\n",
                b"\r\n"
            ]
        );
        assert_eq!(consumed, msg.len() - b"body\r\nmore".len());
    }

    #[test]
    fn bare_lf_and_mixed_terminators() {
        let msg = b"HTTP/1.1 200 OK\nA: 1\r\nB: 2\n\nbody";
        let (pieces, consumed) = lines(msg);
        assert_eq!(
            pieces,
            vec![&b"HTTP/1.1 200 OK\n"[..], b"A: 1\r\n", b"B: 2\n", b"\n"]
        );
        assert_eq!(msg.get(consumed..), Some(&b"body"[..]));
    }

    #[test]
    fn no_blank_line_means_all_head() {
        let (pieces, consumed) = lines(b"GET / HTTP/1.1\r\nHost: a");
        assert_eq!(pieces, vec![&b"GET / HTTP/1.1\r\n"[..], b"Host: a"]);
        assert_eq!(consumed, 23);
        // No line terminator at all: one piece.
        let (pieces, consumed) = lines(b"no terminators here");
        assert_eq!(pieces, vec![&b"no terminators here"[..]]);
        assert_eq!(consumed, 19);
        assert_eq!(lines(b""), (Vec::new(), 0));
        assert_eq!(lines(b"x"), (vec![&b"x"[..]], 1));
    }

    #[test]
    fn a_leading_blank_line_is_the_start_line() {
        // The parser never treats the start line as the separator.
        let msg = b"\r\n\r\nbody";
        let (pieces, consumed) = lines(msg);
        assert_eq!(pieces, vec![&b"\r\n"[..], b"\r\n"]);
        assert_eq!(consumed, 4);
    }

    #[test]
    fn a_long_line_is_cut_into_capped_pieces() {
        let mut msg = b"GET /".to_vec();
        msg.extend(std::iter::repeat_n(b'a', 100 * 1024));
        msg.extend_from_slice(b" HTTP/1.1\r\nHost: a\r\n\r\n");
        let (pieces, consumed) = lines(&msg);
        assert_eq!(consumed, msg.len());
        assert!(pieces.iter().all(|p| p.len() <= MAX_LINE));
        assert_eq!(pieces.len(), 13 + 2);
        assert_eq!(pieces.last(), Some(&&b"\r\n"[..]));
    }

    #[test]
    fn the_piece_count_is_capped() {
        // 10,000 one-byte header lines: the cutter stops at the cap and
        // leaves the rest of the head to the body chunker.
        let mut msg = b"GET / HTTP/1.1\r\n".to_vec();
        for _ in 0..10_000 {
            msg.extend_from_slice(b"a\n");
        }
        msg.extend_from_slice(b"\nbody");
        let (pieces, consumed) = lines(&msg);
        assert_eq!(pieces.len(), MAX_HEAD_PIECES);
        assert_eq!(consumed, 16 + (MAX_HEAD_PIECES - 1) * 2);
        assert!(consumed < head_end(&msg));
        // A single huge line with no terminator is bounded the same way.
        let blob = vec![0u8; MAX_LINE * (MAX_HEAD_PIECES + 10)];
        let (pieces, consumed) = lines(&blob);
        assert_eq!(pieces.len(), MAX_HEAD_PIECES);
        assert_eq!(consumed, MAX_LINE * MAX_HEAD_PIECES);
    }

    /// Bytes biased towards line structure, so heads with many shapes turn
    /// up (blank lines, bare LF, CR without LF).
    pub(crate) fn messy_bytes() -> impl proptest::strategy::Strategy<Value = Vec<u8>> {
        use proptest::prelude::*;
        proptest::collection::vec(
            prop_oneof![
                4 => Just(b'\n'),
                3 => Just(b'\r'),
                2 => Just(b':'),
                2 => Just(b' '),
                6 => proptest::num::u8::ANY,
                6 => b'a'..=b'f',
            ],
            0..400,
        )
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(256))]

        #[test]
        fn head_end_is_the_parsers_body_start(data in messy_bytes()) {
            let end = head_end(&data);
            proptest::prop_assert_eq!(end, parse(&data, MessageKind::Request).body.start);
            proptest::prop_assert_eq!(end, parse(&data, MessageKind::Response).body.start);
        }

        #[test]
        fn head_pieces_concatenate_to_the_head(data in messy_bytes()) {
            let mut it = head_lines(&data);
            let mut joined = Vec::new();
            let mut at = 0;
            for r in it.by_ref() {
                proptest::prop_assert_eq!(r.start, at);
                proptest::prop_assert!(!r.is_empty() && r.len() <= MAX_LINE);
                at = r.end;
                joined.extend_from_slice(data.get(r).unwrap());
            }
            proptest::prop_assert_eq!(it.consumed(), at);
            proptest::prop_assert!(at <= it.head_end());
            joined.extend_from_slice(data.get(at..).unwrap());
            proptest::prop_assert_eq!(&joined, &data);
        }
    }
}
