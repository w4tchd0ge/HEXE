//! The **decoded view** of a message (playtest E6): the head exactly as
//! received, then the body with chunk framing and content codings undone
//! ([`decode_body`]). It is what a reader wants to see of a gzipped
//! response, never bytes to send or store: the stored message is not
//! touched, and the view is marked
//! ([`HttpMessage::with_decoded_body`]) so nothing mistakes it for the
//! wire bytes.
//!
//! The head is not rewritten: `Content-Encoding`, `Transfer-Encoding` and
//! `Content-Length` still say what the wire carried, which is why every
//! surface that shows the view labels it. The decoded body is bounded by
//! [`DecodeLimits`] (a decompression bomb yields a prefix and
//! [`DecodeStatus::Truncated`]). CPU-heavy for large bodies: run it off
//! the UI thread.

use super::{decode_body, ContentCoding, DecodeLimits, DecodeStatus, DecodeStep};
use crate::http::HttpMessage;

/// The default bound on a decoded view's body (4 MiB): enough to read,
/// small enough to hold a few of.
pub const DEFAULT_VIEW_LIMIT: u64 = 4 * 1024 * 1024;

/// A message's decoded view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedView {
    /// Head as received, body decoded; marked as a decoded view. The
    /// message itself when nothing was decoded.
    pub message: HttpMessage,
    /// Layers undone, in application order (empty: nothing to decode, the
    /// view is the message).
    pub steps: Vec<DecodeStep>,
    /// Codings still on the body (decoding stopped early).
    pub remaining: Vec<ContentCoding>,
    /// Whether decoding completed.
    pub status: DecodeStatus,
}

impl DecodedView {
    /// True if the view's bytes differ from the message's (a layer was
    /// undone).
    pub fn differs(&self) -> bool {
        !self.steps.is_empty()
    }

    /// The layers undone, for a label: `chunked + gzip`.
    pub fn steps_text(&self) -> String {
        self.steps
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(" + ")
    }
}

/// Builds the decoded view of `msg` within `limits`. Never mutates `msg`.
pub fn decoded_view(msg: &HttpMessage, limits: &DecodeLimits) -> DecodedView {
    let decoded = decode_body(msg, limits);
    if decoded.is_identity() {
        return DecodedView {
            message: msg.clone(),
            steps: Vec::new(),
            remaining: decoded.remaining,
            status: decoded.status,
        };
    }
    let raw = msg.as_bytes();
    let head = raw.get(..msg.body_span().start).unwrap_or(raw);
    let mut bytes = Vec::with_capacity(head.len() + decoded.bytes.len());
    bytes.extend_from_slice(head);
    bytes.extend_from_slice(&decoded.bytes);
    DecodedView {
        message: HttpMessage::new(msg.kind(), bytes).with_decoded_body(),
        steps: decoded.steps,
        remaining: decoded.remaining,
        status: decoded.status,
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn gzip(data: &[u8]) -> Vec<u8> {
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(data).expect("write");
        enc.finish().expect("finish")
    }

    fn response(head: &str, body: &[u8]) -> HttpMessage {
        let mut raw = head.as_bytes().to_vec();
        raw.extend_from_slice(body);
        HttpMessage::response(raw)
    }

    #[test]
    fn a_gzip_response_keeps_its_head_and_shows_the_text() {
        let body = gzip(br#"{"ok":true,"user":"alice"}"#);
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        let msg = response(&head, &body);
        let before = msg.as_bytes().to_vec();
        let view = decoded_view(&msg, &DecodeLimits::default());
        assert!(view.differs());
        assert_eq!(view.steps_text(), "gzip");
        assert_eq!(view.status, DecodeStatus::Complete);
        let mut want = head.into_bytes();
        want.extend_from_slice(br#"{"ok":true,"user":"alice"}"#);
        assert_eq!(view.message.as_bytes(), want.as_slice());
        // The stored message is untouched; the view says what it is.
        assert_eq!(msg.as_bytes(), before.as_slice());
        assert!(view.message.body_is_decoded());
        assert!(!msg.body_is_decoded());
        // The view's body reads as JSON although the head names gzip.
        let d = view.message.body_detection();
        assert!(!d.is_encoded());
        assert_eq!(d.kind, crate::http::BodyKind::Json);
        assert!(msg.body_detection().is_encoded());
    }

    #[test]
    fn chunked_gzip_is_both_layers() {
        let gz = gzip(b"hello hello hello");
        let mut body = format!("{:x}\r\n", gz.len()).into_bytes();
        body.extend_from_slice(&gz);
        body.extend_from_slice(b"\r\n0\r\n\r\n");
        let msg = response(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Encoding: gzip\r\n\r\n",
            &body,
        );
        let view = decoded_view(&msg, &DecodeLimits::default());
        assert_eq!(view.steps_text(), "chunked + gzip");
        assert_eq!(view.message.body(), b"hello hello hello");
        assert!(!view.message.body_detection().chunked);
    }

    #[test]
    fn nothing_to_decode_is_the_message_itself() {
        let msg = response("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n", b"ok");
        let view = decoded_view(&msg, &DecodeLimits::default());
        assert!(!view.differs());
        assert_eq!(view.message, msg);
        assert!(!view.message.body_is_decoded());
    }

    #[test]
    fn a_bomb_is_cut_at_the_limit() {
        let body = gzip(&vec![b'a'; 1024 * 1024]);
        let msg = response("HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\n\r\n", &body);
        let view = decoded_view(&msg, &DecodeLimits { max_output: 4096 });
        assert_eq!(view.status, DecodeStatus::Truncated { limit: 4096 });
        let n = view.message.body().len();
        assert!(n > 0 && n <= 4096, "{n}");
    }

    #[test]
    fn a_corrupt_stream_is_reported_and_never_panics() {
        let mut body = gzip(b"some text that is long enough to have a body");
        body.truncate(body.len() / 2);
        let msg = response("HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\n\r\n", &body);
        let view = decoded_view(&msg, &DecodeLimits::default());
        assert!(matches!(view.status, DecodeStatus::Failed(_)));
        // A coding that is not there at all decodes nothing.
        let msg = response(
            "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\n\r\n",
            b"plain",
        );
        let view = decoded_view(&msg, &DecodeLimits::default());
        assert!(!view.differs());
        // An unknown coding is left alone.
        let msg = response(
            "HTTP/1.1 200 OK\r\nContent-Encoding: compress\r\n\r\n",
            b"xx",
        );
        let view = decoded_view(&msg, &DecodeLimits::default());
        assert!(!view.differs());
        assert!(matches!(view.status, DecodeStatus::Unsupported(_)));
    }
}
