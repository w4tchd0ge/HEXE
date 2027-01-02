//! Conversions between [`HttpMessage`] text and HTTP/2 (`http` crate) parts.
//!
//! HTTP/2 messages are stored as synthesised HTTP/1-style text (see
//! [`HttpMessage::h2_request`]); this module maps that text to pseudo-headers
//! and header fields for the `h2` codec and back, and translates between
//! HTTP/1.1 and HTTP/2 when the two sides of the proxy disagree. Connection-
//! specific fields (`Connection`, `Keep-Alive`, `Transfer-Encoding`, …) are
//! dropped on the way into HTTP/2 because the protocol forbids them.

use std::collections::HashSet;

use bytes::Bytes;
use http::header::{HeaderName, HeaderValue};

use super::h1::{decoded_body, header_tokens};
use super::{NetError, Scheme};
use crate::http::{HttpMessage, HttpVersion};

/// Header fields that are connection-specific in HTTP/1 and illegal in HTTP/2.
const HOP_BY_HOP: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-connection",
    "transfer-encoding",
    "upgrade",
];

/// True if `name` must not be forwarded into HTTP/2; `connection` holds the
/// message's `Connection` tokens.
fn is_connection_specific(connection: &HashSet<Vec<u8>>, name: &[u8], value: &[u8]) -> bool {
    let lower = name.to_ascii_lowercase();
    if HOP_BY_HOP.iter().any(|h| h.as_bytes() == lower.as_slice()) {
        return true;
    }
    if lower == b"te" {
        return !value.trim_ascii().eq_ignore_ascii_case(b"trailers");
    }
    connection.contains(&lower)
}

/// True if the message's start-line names `HTTP/2`.
pub fn is_h2(msg: &HttpMessage) -> bool {
    msg.version() == Some(HttpVersion::Http2)
}

fn header_map(
    msg: &HttpMessage,
    skip: impl Fn(&[u8]) -> bool,
) -> Result<http::HeaderMap, NetError> {
    let mut map = http::HeaderMap::new();
    // Read once: per header it would make the work quadratic in a peer's
    // header count.
    let connection: HashSet<_> = header_tokens(msg, "connection").into_iter().collect();
    for h in msg.headers() {
        let name = msg.span_bytes(h.name);
        let value = msg.span_bytes(h.value);
        if skip(name) || is_connection_specific(&connection, name, value) {
            continue;
        }
        let name = HeaderName::from_bytes(name).map_err(|_| {
            NetError::InvalidH2(format!(
                "invalid header name {:?}",
                String::from_utf8_lossy(name)
            ))
        })?;
        let value = HeaderValue::from_bytes(value)
            .map_err(|_| NetError::InvalidH2(format!("invalid value for header {name}")))?;
        // `append` panics once the map is full; the names are a peer's.
        map.try_append(name, value)
            .map_err(|_| NetError::InvalidH2("too many different header names".into()))?;
    }
    Ok(map)
}

/// Builds HTTP/2 request parts from message text. `:authority` comes from
/// `Host` (or `default_authority`), `:path` from the request target; the
/// body is de-chunked if the text says `chunked`.
pub fn request_parts(
    msg: &HttpMessage,
    scheme: Scheme,
    default_authority: &str,
) -> Result<(http::Request<()>, Bytes), NetError> {
    let line = msg
        .request_line()
        .ok_or_else(|| NetError::InvalidH2("not a request".into()))?;
    let method = http::Method::from_bytes(msg.span_bytes(line.method))
        .map_err(|_| NetError::InvalidH2("invalid method".into()))?;
    let target = line.target.map(|t| msg.span_bytes(t)).unwrap_or(b"/");
    // Absolute-form targets carry their own authority; the path starts at
    // the parsed path span.
    let (target_authority, path) = match line.authority {
        Some(a) if line.scheme.is_some() => {
            let path_start = line.path.start;
            let end = line.target.map_or(path_start, |t| t.end);
            let p = msg.span_bytes(crate::http::Span::new(path_start, end));
            (Some(msg.span_bytes(a).to_vec()), p.to_vec())
        }
        _ => (None, target.to_vec()),
    };
    let path = if path.is_empty() { b"/".to_vec() } else { path };
    let authority = msg
        .header_value("host")
        .map(<[u8]>::to_vec)
        .or(target_authority)
        .unwrap_or_else(|| default_authority.as_bytes().to_vec());
    let uri = http::Uri::builder()
        .scheme(scheme.as_str())
        .authority(authority)
        .path_and_query(path)
        .build()
        .map_err(|e| NetError::InvalidH2(format!("invalid request target: {e}")))?;
    let headers = header_map(msg, |n| n.eq_ignore_ascii_case(b"host"))?;
    let mut req = http::Request::new(());
    *req.method_mut() = method;
    *req.uri_mut() = uri;
    *req.version_mut() = http::Version::HTTP_2;
    *req.headers_mut() = headers;
    Ok((req, Bytes::from(decoded_body(msg))))
}

/// Synthesises request text from received HTTP/2 parts.
pub fn request_from_parts(parts: &http::request::Parts, body: &[u8]) -> HttpMessage {
    let authority = parts.uri.authority().map_or("", |a| a.as_str());
    let path = parts.uri.path_and_query().map_or("/", |p| p.as_str());
    let headers: Vec<(&[u8], &[u8])> = parts
        .headers
        .iter()
        .map(|(n, v)| (n.as_str().as_bytes(), v.as_bytes()))
        .collect();
    HttpMessage::h2_request(
        parts.method.as_str().as_bytes(),
        authority.as_bytes(),
        path.as_bytes(),
        &headers,
        body,
    )
}

/// Builds HTTP/2 response parts from an HTTP/1 or HTTP/2 response message.
/// The body is de-chunked; a `Content-Length` that disagrees with the body
/// (e.g. after an edit) is dropped rather than sent as a lie, except for
/// bodiless responses where it describes the representation.
pub fn response_parts(
    msg: &HttpMessage,
    bodiless: bool,
) -> Result<(http::Response<()>, Bytes), NetError> {
    let status = msg
        .status_code()
        .and_then(|c| http::StatusCode::from_u16(c).ok())
        .ok_or_else(|| NetError::InvalidH2("invalid status code".into()))?;
    let body = if bodiless {
        Bytes::new()
    } else {
        Bytes::from(decoded_body(msg))
    };
    let mut headers = header_map(msg, |_| false)?;
    if !bodiless {
        let len_ok = headers
            .get_all(http::header::CONTENT_LENGTH)
            .iter()
            .all(|v| v.as_bytes() == body.len().to_string().as_bytes());
        if !len_ok {
            headers.remove(http::header::CONTENT_LENGTH);
        }
    }
    let mut resp = http::Response::new(());
    *resp.status_mut() = status;
    *resp.version_mut() = http::Version::HTTP_2;
    *resp.headers_mut() = headers;
    Ok((resp, body))
}

/// Synthesises response text from received HTTP/2 parts.
pub fn response_from_parts(parts: &http::response::Parts, body: &[u8]) -> HttpMessage {
    let headers: Vec<(&[u8], &[u8])> = parts
        .headers
        .iter()
        .map(|(n, v)| (n.as_str().as_bytes(), v.as_bytes()))
        .collect();
    HttpMessage::h2_response(parts.status.as_u16(), &headers, body)
}

/// The trailer fields of a chunked HTTP/1.1 message, for an HTTP/2 peer:
/// those HTTP/2 can carry. `None` when there are none.
pub fn chunked_trailers(msg: &HttpMessage) -> Option<http::HeaderMap> {
    let chunked = header_tokens(msg, "transfer-encoding")
        .last()
        .is_some_and(|t| t == b"chunked");
    chunked.then(|| trailer_fields(msg.body())).flatten()
}

/// [`chunked_trailers`] of a raw chunked body (or its end, from the last
/// chunk on).
pub(crate) fn trailer_fields(body: &[u8]) -> Option<http::HeaderMap> {
    let all = crate::http::Span::new(0, body.len());
    let mut map = http::HeaderMap::new();
    for t in crate::http::decode::dechunk(body, all, 0).info.trailers {
        let field = |s: crate::http::Span| body.get(s.start..s.end).unwrap_or_default();
        let (name, value) = (field(t.name), field(t.value));
        if is_connection_specific(&HashSet::new(), name, value) {
            continue;
        }
        if let (Ok(n), Ok(v)) = (HeaderName::from_bytes(name), HeaderValue::from_bytes(value)) {
            // Full: the rest is dropped, as every invalid one is.
            let _ = map.try_append(n, v);
        }
    }
    (!map.is_empty()).then_some(map)
}

/// Received trailers as `name: value` lines, for the history.
pub(crate) fn trailer_lines(trailers: Option<&http::HeaderMap>) -> Vec<String> {
    let line = |(n, v): (&HeaderName, &HeaderValue)| {
        // No line breaks in a header value; other bytes stay readable.
        let value = std::str::from_utf8(v.as_bytes())
            .map_or_else(|_| v.as_bytes().escape_ascii().to_string(), str::to_owned);
        format!("{n}: {value}")
    };
    trailers.into_iter().flatten().map(line).collect()
}

/// Rewrites HTTP/2 request text as an HTTP/1.1 request for an upstream that
/// did not negotiate h2: version becomes `HTTP/1.1`, split `cookie` fields
/// are joined (RFC 9113 §8.2.3), and a `Content-Length` is added for a body
/// without framing. Already-HTTP/1 messages are returned unchanged.
pub fn downgrade_request(msg: &HttpMessage) -> HttpMessage {
    if !is_h2(msg) {
        return msg.clone();
    }
    let line = msg.parsed().start_line.content;
    let start = msg.span_bytes(line);
    let version_at = msg
        .version_span()
        .map_or(start.len(), |v| v.start.saturating_sub(line.start));
    let mut out = Vec::with_capacity(msg.len() + 32);
    out.extend_from_slice(start.get(..version_at).unwrap_or(start));
    out.extend_from_slice(b"HTTP/1.1\r\n");
    let mut cookies: Vec<&[u8]> = Vec::new();
    let mut has_framing = false;
    for h in msg.headers() {
        let name = msg.span_bytes(h.name);
        if name.eq_ignore_ascii_case(b"cookie") {
            cookies.push(msg.span_bytes(h.value));
            continue;
        }
        if name.eq_ignore_ascii_case(b"content-length")
            || name.eq_ignore_ascii_case(b"transfer-encoding")
        {
            has_framing = true;
        }
        out.extend_from_slice(msg.span_bytes(h.line));
        out.extend_from_slice(b"\r\n");
    }
    if !cookies.is_empty() {
        out.extend_from_slice(b"cookie: ");
        out.extend_from_slice(&cookies.join(&b"; "[..]));
        out.extend_from_slice(b"\r\n");
    }
    let body = msg.body();
    if !has_framing && !body.is_empty() {
        out.extend_from_slice(format!("content-length: {}\r\n", body.len()).as_bytes());
    }
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(body);
    HttpMessage::request(out).made_from(msg)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use proptest::prelude::*;

    use super::*;

    #[test]
    fn h2_text_to_parts_and_back() {
        let msg = HttpMessage::h2_request(
            b"POST",
            b"example.com",
            b"/a?b=1",
            &[(b"content-type", b"text/plain"), (b"connection", b"x")],
            b"hi",
        );
        let (req, body) = request_parts(&msg, Scheme::Https, "fallback").unwrap();
        assert_eq!(req.uri().to_string(), "https://example.com/a?b=1");
        assert_eq!(req.method(), http::Method::POST);
        assert!(req.headers().get("host").is_none());
        assert!(req.headers().get("connection").is_none());
        assert_eq!(body, &b"hi"[..]);
        let (parts, ()) = req.into_parts();
        let back = request_from_parts(&parts, &body);
        assert_eq!(back.header_value("host"), Some(&b"example.com"[..]));
        assert_eq!(back.body(), b"hi");
    }

    #[test]
    fn invalid_header_for_h2_is_error() {
        let msg = HttpMessage::request(b"GET / HTTP/2\r\nHost: a\r\nBad Name: x\r\n\r\n".to_vec());
        assert!(matches!(
            request_parts(&msg, Scheme::Https, "a"),
            Err(NetError::InvalidH2(_))
        ));
    }

    #[test]
    fn downgrade_joins_cookies_and_adds_length() {
        let msg = HttpMessage::h2_request(
            b"POST",
            b"a.com",
            b"/x",
            &[(b"cookie", b"a=1"), (b"cookie", b"b=2")],
            b"body",
        );
        let h1 = downgrade_request(&msg);
        assert_eq!(
            h1.as_bytes(),
            b"POST /x HTTP/1.1\r\nHost: a.com\r\ncookie: a=1; b=2\r\ncontent-length: 4\r\n\r\nbody"
        );
        let plain = HttpMessage::request(b"GET / HTTP/1.1\r\n\r\n".to_vec());
        assert_eq!(downgrade_request(&plain), plain);
    }

    #[test]
    fn response_parts_dechunk_and_fix_length() {
        let msg = HttpMessage::response(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: keep-alive\r\nX-A: 1\r\n\r\n3\r\nabc\r\n0\r\n\r\n"
                .to_vec(),
        );
        let (resp, body) = response_parts(&msg, false).unwrap();
        assert_eq!(body, &b"abc"[..]);
        assert!(resp.headers().get("transfer-encoding").is_none());
        assert!(resp.headers().get("connection").is_none());
        assert_eq!(resp.headers().get("x-a").unwrap(), "1");
        let stale =
            HttpMessage::response(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nab".to_vec());
        let (resp, _) = response_parts(&stale, false).unwrap();
        assert!(resp.headers().get("content-length").is_none());
        let head = HttpMessage::response(b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\n".to_vec());
        let (resp, body) = response_parts(&head, true).unwrap();
        assert_eq!(resp.headers().get("content-length").unwrap(), "9");
        assert!(body.is_empty());
    }

    /// The size limit of `HeaderMap` counts distinct names; its panicking
    /// methods must not see a peer's headers.
    #[test]
    fn more_header_names_than_the_map_holds_is_an_error() {
        let mut raw = b"HTTP/1.1 200 OK\r\n".to_vec();
        for i in 0..24_600 {
            raw.extend_from_slice(format!("{i:04x}:\r\n").as_bytes());
        }
        raw.extend_from_slice(b"\r\n");
        assert!(matches!(
            response_parts(&HttpMessage::response(raw), true),
            Err(NetError::InvalidH2(_))
        ));
    }

    /// Generous bound: linear work takes a fraction of it, one pass over
    /// all headers per header takes minutes.
    #[test]
    fn many_headers_convert_in_linear_time() {
        let mut raw = b"HTTP/1.1 200 OK\r\nConnection: x-hop\r\nX-Hop: 1\r\n".to_vec();
        for _ in 0..60_000 {
            raw.extend_from_slice(b"a:\r\n");
        }
        raw.extend_from_slice(b"\r\n");
        let started = std::time::Instant::now();
        let (resp, _) = response_parts(&HttpMessage::response(raw), true).unwrap();
        assert_eq!(resp.headers().get_all("a").iter().count(), 60_000);
        assert!(resp.headers().get("x-hop").is_none(), "still hop-by-hop");
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    /// A head line from a peer: anything but a line break, often one of the
    /// names the conversion treats specially.
    fn peer_line() -> impl Strategy<Value = Vec<u8>> {
        prop_oneof![
            Just(b"Connection: x-hop, te".to_vec()),
            Just(b"Transfer-Encoding: chunked".to_vec()),
            Just(b"Content-Length: 99999999999999999999".to_vec()),
            Just(b"TE: trailers".to_vec()),
            Just(b"Cookie: a=1".to_vec()),
            Just(b"Host: a b".to_vec()),
            "[a-zA-Z:-]{0,8}: ?[ -~]{0,12}".prop_map(String::into_bytes),
            proptest::collection::vec(any::<u8>(), 0..24),
        ]
        .prop_map(|mut l| {
            l.retain(|b| !matches!(b, b'\r' | b'\n'));
            l
        })
    }

    fn peer_message(start: &'static [&'static [u8]]) -> impl Strategy<Value = Vec<u8>> {
        (
            prop_oneof![
                proptest::sample::select(start).prop_map(<[u8]>::to_vec),
                peer_line()
            ],
            proptest::collection::vec(peer_line(), 0..8),
            prop_oneof![
                Just(b"3\r\nabc\r\n0\r\nX-T: 1\r\n\r\n".to_vec()),
                proptest::collection::vec(any::<u8>(), 0..64),
            ],
        )
            .prop_map(|(start, lines, body)| {
                let mut raw = start;
                for l in lines {
                    raw.extend_from_slice(b"\r\n");
                    raw.extend_from_slice(&l);
                }
                raw.extend_from_slice(b"\r\n\r\n");
                raw.extend_from_slice(&body);
                raw
            })
    }

    proptest! {
        #[test]
        fn hostile_requests_never_panic(raw in peer_message(&[
            b"GET / HTTP/2",
            b"POST http://a.test/x?y HTTP/2",
            b"CONNECT a.test:443 HTTP/1.1",
            b"OPTIONS * HTTP/2",
        ])) {
            let msg = HttpMessage::request(raw);
            if let Ok((req, body)) = request_parts(&msg, Scheme::Https, "a.test") {
                prop_assert!(!req.headers().contains_key("connection"));
                prop_assert!(!req.headers().contains_key("transfer-encoding"));
                let (parts, ()) = req.into_parts();
                let back = request_from_parts(&parts, &body);
                prop_assert_eq!(back.body(), &body[..]);
            }
            prop_assert!(!is_h2(&downgrade_request(&msg)));
            let _ = trailer_lines(chunked_trailers(&msg).as_ref());
        }

        #[test]
        fn hostile_responses_never_panic(
            raw in peer_message(&[b"HTTP/1.1 200 OK", b"HTTP/2 204", b"HTTP/1.1 999 x"]),
            bodiless in any::<bool>(),
        ) {
            let msg = HttpMessage::response(raw);
            if let Ok((resp, body)) = response_parts(&msg, bodiless) {
                prop_assert!(!resp.headers().contains_key("connection"));
                prop_assert!(!resp.headers().contains_key("transfer-encoding"));
                let (parts, ()) = resp.into_parts();
                let back = response_from_parts(&parts, &body);
                prop_assert_eq!(back.body(), &body[..]);
            }
            let _ = trailer_lines(chunked_trailers(&msg).as_ref());
        }
    }
}
