//! The response a check **judges** (QA-2596, QA-2597): the body as the
//! application meant it — chunk framing removed, then `Content-Encoding`
//! (gzip, deflate, br, zstd) undone through the R1 [`decode_body`] path —
//! behind the response's own head bytes, unchanged.
//!
//! The stored history row keeps the raw wire bytes (they stay
//! authoritative); matchers search the judged view, and every evidence span
//! they report is mapped back onto the **raw** response before it reaches an
//! issue, so a span always names bytes of the stored row:
//!
//! - head bytes are identical in both, so a head span is kept as is;
//! - a de-chunked (not compressed) body maps offset for offset onto the
//!   chunk data; a span across a chunk boundary covers the chunk framing
//!   between its pieces;
//! - a content-coded body has no byte-for-byte mapping: a body span names
//!   the **whole raw body** (the compressed bytes the match was decoded
//!   from), never a guessed slice of it.
//!
//! Decoding is bounded ([`JUDGE_DECODE_LIMIT`]); a body that decodes past it
//! is cut, and a cut body is not judged (the run is inconclusive, like a
//! response the client truncated). A body that does not decode (corrupt,
//! an unknown coding) is judged raw.

use std::ops::Range;

use crate::http::decode::chunk_data_spans;
use crate::http::{decode_body, DecodeLimits, DecodeStatus, DecodeStep, HttpMessage, Span};

/// The most bytes one judged body may decode to (8 MiB, like the scan
/// request cap): enough for any page a matcher reads.
pub const JUDGE_DECODE_LIMIT: u64 = 8 << 20;

/// How judged-view body offsets map back onto the raw response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum BodyMap {
    /// The view is the raw response.
    Identity,
    /// The body was only de-chunked: `(decoded start, raw data span)` per
    /// chunk, in order.
    Chunks(Vec<(usize, Span)>),
    /// The body was content-decoded: any body span names this whole raw
    /// body.
    Opaque(Span),
}

/// A response as a check judges it.
#[derive(Debug, Clone)]
pub(super) struct Judged {
    /// Raw head + decoded body.
    pub view: HttpMessage,
    /// Where the view's body bytes came from in the raw response.
    pub map: BodyMap,
    /// Decoding hit [`JUDGE_DECODE_LIMIT`]: the view's body is a prefix.
    pub truncated: bool,
}

impl Judged {
    /// The judged view of `raw`.
    pub fn of(raw: &HttpMessage) -> Self {
        Self::of_limited(raw, JUDGE_DECODE_LIMIT)
    }

    /// The judged view of `raw`, its body decoding to at most `max_output`
    /// bytes (passive checks read [`MAX_PASSIVE_BODY`](super::passive::MAX_PASSIVE_BODY)).
    pub fn of_limited(raw: &HttpMessage, max_output: u64) -> Self {
        let identity = || Self {
            view: raw.clone(),
            map: BodyMap::Identity,
            truncated: false,
        };
        let body = raw.body_span();
        if body.is_empty() {
            return identity();
        }
        let decoded = decode_body(raw, &DecodeLimits { max_output });
        if decoded.is_identity() {
            return identity();
        }
        let truncated = match &decoded.status {
            DecodeStatus::Complete => false,
            DecodeStatus::Truncated { .. } => true,
            // Corrupt or unsupported: what the client got is what we judge.
            DecodeStatus::Unsupported(_) | DecodeStatus::Failed(_) => return identity(),
        };
        let map = if decoded.steps == [DecodeStep::Dechunk] {
            match chunk_data_spans(raw.as_bytes(), body) {
                Some(spans) => {
                    let mut at = 0usize;
                    BodyMap::Chunks(
                        spans
                            .into_iter()
                            .map(|s| {
                                let start = at;
                                at += s.len();
                                (start, s)
                            })
                            .collect(),
                    )
                }
                None => BodyMap::Opaque(body),
            }
        } else {
            BodyMap::Opaque(body)
        };
        let head = raw.as_bytes().get(..body.start).unwrap_or_default();
        let mut bytes = Vec::with_capacity(head.len() + decoded.bytes.len());
        bytes.extend_from_slice(head);
        bytes.extend_from_slice(&decoded.bytes);
        Self {
            view: HttpMessage::response(bytes),
            map,
            truncated,
        }
    }

    /// `range` (into the view) as a range into the raw response.
    pub fn to_raw(&self, range: Range<u32>) -> Range<u32> {
        let head = self.view.body_span().start;
        let (start, end) = (range.start as usize, range.end as usize);
        if end <= head || self.map == BodyMap::Identity {
            return range;
        }
        let clamp = |v: usize| u32::try_from(v).unwrap_or(u32::MAX);
        match &self.map {
            BodyMap::Identity => range,
            BodyMap::Opaque(body) => {
                let s = if start < head { start } else { body.start };
                clamp(s)..clamp(body.end)
            }
            BodyMap::Chunks(pieces) => {
                // The raw offset of decoded body offset `d`.
                let raw_at = |d: usize| -> usize {
                    match pieces.iter().rev().find(|(s, _)| *s <= d) {
                        Some((s, span)) => (span.start + (d - s)).min(span.end),
                        None => pieces.first().map_or(head, |(_, sp)| sp.start),
                    }
                };
                let s = if start < head {
                    start
                } else {
                    raw_at(start - head)
                };
                let last = end.saturating_sub(1).max(head) - head;
                let e = raw_at(last).saturating_add(1).max(s);
                clamp(s)..clamp(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn resp(head: &str, body: &[u8]) -> HttpMessage {
        let mut b = head.as_bytes().to_vec();
        b.extend_from_slice(body);
        HttpMessage::response(b)
    }

    fn find(hay: &[u8], needle: &[u8]) -> usize {
        hay.windows(needle.len()).position(|w| w == needle).unwrap()
    }

    #[test]
    fn identity_is_the_raw_response() {
        let raw = resp("HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n", b"hello");
        let j = Judged::of(&raw);
        assert_eq!(j.map, BodyMap::Identity);
        assert_eq!(j.view.as_bytes(), raw.as_bytes());
        assert_eq!(j.to_raw(3..9), 3..9);
    }

    #[test]
    fn a_split_marker_maps_onto_its_raw_pieces() {
        let raw = resp(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n",
            b"6\r\nab MAR\r\n5\r\nKER z\r\n0\r\n\r\n",
        );
        let j = Judged::of(&raw);
        assert!(matches!(j.map, BodyMap::Chunks(_)));
        assert!(j.view.body().ends_with(b"ab MARKER z"));
        let at = find(j.view.as_bytes(), b"MARKER") as u32;
        let r = j.to_raw(at..at + 6);
        let slice = &raw.as_bytes()[r.start as usize..r.end as usize];
        assert!(
            slice.starts_with(b"MAR"),
            "{:?}",
            String::from_utf8_lossy(slice)
        );
        assert!(
            slice.ends_with(b"KER"),
            "{:?}",
            String::from_utf8_lossy(slice)
        );
        // A head span is untouched.
        assert_eq!(j.to_raw(0..8), 0..8);
    }

    #[test]
    fn a_gzip_body_is_judged_decoded_and_spans_the_whole_raw_body() {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        gz.write_all(&b"<p>lorem ipsum </p>".repeat(50)).unwrap();
        gz.write_all(b"MARKER").unwrap();
        let body = gz.finish().unwrap();
        let raw = resp(
            &format!(
                "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n",
                body.len()
            ),
            &body,
        );
        let j = Judged::of(&raw);
        assert!(!j.truncated);
        let at = find(j.view.as_bytes(), b"MARKER") as u32;
        let r = j.to_raw(at..at + 6);
        assert_eq!(r.start as usize, raw.body_span().start);
        assert_eq!(r.end as usize, raw.as_bytes().len());
    }

    #[test]
    fn a_corrupt_body_is_judged_raw() {
        let raw = resp(
            "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\n\r\n",
            b"not gzip at all MARKER",
        );
        let j = Judged::of(&raw);
        assert_eq!(j.map, BodyMap::Identity);
        assert!(!j.truncated);
    }
}
