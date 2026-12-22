//! `Content-Length` kept right when an edited held message is forwarded
//! (user request 2026-12-15; [`InterceptConfig::update_content_length`],
//! on by default).
//!
//! The rewrite is [`HttpMessage::with_updated_content_length`], the one
//! Recast and Ritual use on cast. It only runs on *edited* messages (an
//! unedited forward is byte-identical) and only when the message already
//! names a `Content-Length` (one is never added: a GET stays bare, and a
//! body typed without one stays as written, as the editor's framing caveat
//! says). It leaves the length alone when a `Transfer-Encoding` frames the
//! body (chunked framing is relayed as written, including a wrong chunk
//! size) and on responses that never carry a body (HEAD, 1xx, 204, 304),
//! whose `Content-Length` describes the representation. Repeated
//! `Content-Length` headers become one correct header. The length is the
//! body's size in bytes, whatever the bytes are. HTTP/2 messages are
//! updated the same way when they carry the header.
//!
//! [`InterceptConfig::update_content_length`]: super::InterceptConfig::update_content_length

use crate::http::{DeclaredLength, HttpError, HttpMessage, MessageKind};

/// A `Content-Length` rewritten on forward, for the UI's note
/// (`Content-Length 42 → 57`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LengthUpdate {
    /// What the edited head declared.
    pub from: DeclaredLength,
    /// The body's length in bytes, now declared.
    pub to: usize,
}

impl LengthUpdate {
    /// `Content-Length 42 → 57` (`repeated` / `invalid` for a head that had
    /// no single number).
    pub fn note(&self) -> String {
        let from = match self.from {
            DeclaredLength::Value(n) => n.to_string(),
            DeclaredLength::Repeated => "repeated".to_owned(),
            DeclaredLength::Invalid => "invalid".to_owned(),
            DeclaredLength::Missing => "none".to_owned(),
        };
        format!("Content-Length {from} → {}", self.to)
    }
}

/// What updating `Content-Length` on forward would change in `msg`, or
/// `None` when it is left as written (see the module header). `method` is
/// the request method (for a response: the one it answers). Reads the head
/// only, so the editor can ask on every keystroke.
pub fn forward_length_update(msg: &HttpMessage, method: &str) -> Option<LengthUpdate> {
    msg.headers_named("content-length").next()?;
    if msg.kind() == MessageKind::Response && bodiless_response(msg, method) {
        return None;
    }
    let m = msg.content_length_mismatch()?;
    Some(LengthUpdate {
        from: m.declared,
        to: m.body,
    })
}

/// `msg` with its `Content-Length` updated per [`forward_length_update`],
/// and what changed; `msg` itself when nothing does.
pub fn update_forward_length(
    msg: HttpMessage,
    method: &str,
) -> Result<(HttpMessage, Option<LengthUpdate>), HttpError> {
    match forward_length_update(&msg, method) {
        Some(update) => Ok((msg.with_updated_content_length()?, Some(update))),
        None => Ok((msg, None)),
    }
}

/// A response that carries no body whatever its head says (RFC 9112
/// §6.3): to a HEAD, 1xx, 204 or 304.
fn bodiless_response(msg: &HttpMessage, method: &str) -> bool {
    let status = msg.status_code().unwrap_or(0);
    method.eq_ignore_ascii_case("HEAD")
        || (100..200).contains(&status)
        || matches!(status, 204 | 304)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(raw: &[u8]) -> HttpMessage {
        HttpMessage::request(raw.to_vec())
    }

    fn fixed(raw: &[u8]) -> (Vec<u8>, Option<LengthUpdate>) {
        let (m, u) = update_forward_length(req(raw), "POST").unwrap();
        (m.as_bytes().to_vec(), u)
    }

    #[test]
    fn a_longer_body_gets_its_length() {
        let (out, u) =
            fixed(b"POST /a HTTP/1.1\r\nHost: h\r\nContent-Length: 3\r\n\r\nhello world");
        assert_eq!(
            out,
            b"POST /a HTTP/1.1\r\nHost: h\r\nContent-Length: 11\r\n\r\nhello world"
        );
        let u = u.unwrap();
        assert_eq!(u.note(), "Content-Length 3 → 11");
    }

    #[test]
    fn a_body_edited_to_empty_declares_zero() {
        let (out, u) = fixed(b"POST /a HTTP/1.1\r\nContent-Length: 5\r\n\r\n");
        assert_eq!(out, b"POST /a HTTP/1.1\r\nContent-Length: 0\r\n\r\n");
        assert_eq!(u.unwrap().to, 0);
    }

    #[test]
    fn no_header_and_no_body_adds_nothing() {
        let raw = b"GET /a HTTP/1.1\r\nHost: h\r\n\r\n";
        assert_eq!(fixed(raw), (raw.to_vec(), None));
    }

    #[test]
    fn a_body_without_the_header_is_left_as_written() {
        let raw = b"GET /a HTTP/1.1\r\nHost: h\r\n\r\nbody";
        assert_eq!(fixed(raw), (raw.to_vec(), None));
    }

    #[test]
    fn chunked_framing_is_left_alone() {
        for raw in [
            &b"POST /a HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n2\r\nhello\r\n0\r\n\r\n"[..],
            b"POST /a HTTP/1.1\r\nTransfer-Encoding: chunked\r\nContent-Length: 1\r\n\r\n5\r\nhello\r\n0\r\n\r\n",
        ] {
            assert_eq!(fixed(raw), (raw.to_vec(), None));
        }
    }

    #[test]
    fn repeated_lengths_become_one_correct_header() {
        let (out, u) = fixed(
            b"POST /a HTTP/1.1\r\nContent-Length: 2\r\nX: y\r\nContent-Length: 9\r\n\r\nabcd",
        );
        let m = req(&out);
        let lengths: Vec<&[u8]> = m
            .headers_named("content-length")
            .map(|h| m.span_bytes(h.value))
            .collect();
        assert_eq!(lengths, vec![&b"4"[..]]);
        assert_eq!(m.body(), b"abcd");
        assert_eq!(u.unwrap().from, DeclaredLength::Repeated);
        assert_eq!(u.unwrap().note(), "Content-Length repeated → 4");
    }

    #[test]
    fn lf_line_endings_count_the_body_only() {
        let (out, u) = fixed(b"POST /a HTTP/1.1\nContent-Length: 1\n\nab\ncd");
        assert_eq!(out, b"POST /a HTTP/1.1\nContent-Length: 5\n\nab\ncd");
        assert_eq!(u.unwrap().to, 5);
    }

    #[test]
    fn crlf_typed_in_the_body_counts_both_bytes() {
        let (out, _) = fixed(b"POST /a HTTP/1.1\r\nContent-Length: 1\r\n\r\nab\r\ncd");
        assert_eq!(
            out,
            b"POST /a HTTP/1.1\r\nContent-Length: 6\r\n\r\nab\r\ncd"
        );
    }

    #[test]
    fn non_utf8_and_multibyte_bodies_count_bytes() {
        let mut raw = b"POST /a HTTP/1.1\r\nContent-Length: 1\r\n\r\n".to_vec();
        raw.extend_from_slice(&[0xff, 0x00, 0xfe]);
        raw.extend_from_slice("é€".as_bytes());
        let (out, u) = fixed(&raw);
        assert_eq!(u.unwrap().to, 8);
        assert!(out.starts_with(b"POST /a HTTP/1.1\r\nContent-Length: 8\r\n\r\n"));
    }

    #[test]
    fn a_matching_length_is_untouched() {
        let raw = b"POST /a HTTP/1.1\r\nContent-Length: 2\r\n\r\nok";
        assert_eq!(fixed(raw), (raw.to_vec(), None));
    }

    #[test]
    fn bodiless_responses_keep_their_length() {
        let head = HttpMessage::response(b"HTTP/1.1 200 OK\r\nContent-Length: 99\r\n\r\n".to_vec());
        assert_eq!(forward_length_update(&head, "HEAD"), None);
        let nm = HttpMessage::response(b"HTTP/1.1 304 NM\r\nContent-Length: 99\r\n\r\n".to_vec());
        assert_eq!(forward_length_update(&nm, "GET"), None);
        let ok = HttpMessage::response(b"HTTP/1.1 200 OK\r\nContent-Length: 99\r\n\r\nhi".to_vec());
        let (m, u) = update_forward_length(ok, "GET").unwrap();
        assert_eq!(
            m.as_bytes(),
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi"
        );
        assert_eq!(u.unwrap().to, 2);
    }

    #[test]
    fn http2_text_with_the_header_is_updated() {
        let raw = b"POST /a HTTP/2\r\n:authority: h\r\ncontent-length: 1\r\n\r\nhello";
        let (out, u) = fixed(raw);
        assert_eq!(u.unwrap().to, 5);
        let m = req(&out);
        let lengths: Vec<&[u8]> = m
            .headers_named("content-length")
            .map(|h| m.span_bytes(h.value))
            .collect();
        assert_eq!(lengths, vec![&b"5"[..]]);
        // And without one, nothing is added (DATA frames delimit it).
        let bare = b"POST /a HTTP/2\r\n:authority: h\r\n\r\nhello";
        assert_eq!(fixed(bare), (bare.to_vec(), None));
    }
}
