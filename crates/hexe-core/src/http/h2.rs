//! HTTP/2 messages as synthesised HTTP/1-style text.
//!
//! HTTP/2 is binary-framed, so there are no "raw bytes" to show. Following the
//! reference model (§5.6), an HTTP/2 message is rendered into the same textual
//! layout as HTTP/1 (`METHOD path HTTP/2`, `name: value` lines, blank line,
//! body) and stored in an ordinary [`HttpMessage`]. That text is then
//! authoritative like any other: editors, tokens and insertion points work
//! unchanged, and the wire layer maps it back to pseudo-headers
//! (`:method`, `:path`, `:authority` from `Host`) and frames when sending.
//! The scheme is not part of the text; it belongs to the target service.

use super::message::HttpMessage;

fn push_headers(out: &mut Vec<u8>, headers: &[(&[u8], &[u8])]) {
    for (name, value) in headers {
        out.extend_from_slice(name);
        out.extend_from_slice(b": ");
        out.extend_from_slice(value);
        out.extend_from_slice(b"\r\n");
    }
}

impl HttpMessage {
    /// Synthesises an HTTP/2 request. `authority` becomes a leading `Host`
    /// header unless `headers` already carries one.
    pub fn h2_request(
        method: &[u8],
        authority: &[u8],
        path: &[u8],
        headers: &[(&[u8], &[u8])],
        body: &[u8],
    ) -> Self {
        let mut out = Vec::with_capacity(64 + body.len());
        out.extend_from_slice(method);
        out.push(b' ');
        out.extend_from_slice(path);
        out.extend_from_slice(b" HTTP/2\r\n");
        if !authority.is_empty() && !headers.iter().any(|(n, _)| n.eq_ignore_ascii_case(b"host")) {
            push_headers(&mut out, &[(b"Host", authority)]);
        }
        push_headers(&mut out, headers);
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(body);
        Self::request(out)
    }

    /// Synthesises an HTTP/2 response (`HTTP/2 <status>`; HTTP/2 has no
    /// reason phrase).
    pub fn h2_response(status: u16, headers: &[(&[u8], &[u8])], body: &[u8]) -> Self {
        let mut out = Vec::with_capacity(64 + body.len());
        out.extend_from_slice(format!("HTTP/2 {status}\r\n").as_bytes());
        push_headers(&mut out, headers);
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(body);
        Self::response(out)
    }
}

#[cfg(test)]
mod tests {
    use super::super::HttpVersion;
    use super::*;

    #[test]
    fn h2_request_round_trips_through_parser() {
        let m = HttpMessage::h2_request(
            b"POST",
            b"example.com",
            b"/a?x=1",
            &[(b"content-type", b"text/plain")],
            b"hi",
        );
        assert_eq!(m.version(), Some(HttpVersion::Http2));
        assert_eq!(m.method(), Some(&b"POST"[..]));
        assert_eq!(m.header_value("host"), Some(&b"example.com"[..]));
        assert_eq!(m.query_params().len(), 1);
        assert_eq!(m.body(), b"hi");
    }

    #[test]
    fn h2_request_keeps_explicit_host() {
        let m = HttpMessage::h2_request(b"GET", b"a", b"/", &[(b"host", b"b")], b"");
        assert_eq!(m.headers_named("host").count(), 1);
        assert_eq!(m.header_value("host"), Some(&b"b"[..]));
    }

    #[test]
    fn h2_response_has_status_and_no_reason() {
        let m = HttpMessage::h2_response(404, &[], b"");
        assert_eq!(m.status_code(), Some(404));
        assert_eq!(m.version(), Some(HttpVersion::Http2));
        assert_eq!(m.status_line().and_then(|s| s.reason), None);
    }
}
