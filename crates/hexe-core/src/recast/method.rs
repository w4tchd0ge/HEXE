//! Changing a request's method (playtest K1): the method token is swapped
//! and, between a method that carries its parameters in the query (`GET`,
//! `HEAD`, `OPTIONS`, `DELETE`) and one that carries them in a body (`POST`,
//! `PUT`, `PATCH`), a form-encoded payload moves with it.
//!
//! - **Query → body**: when the body is empty and the target has a query,
//!   the query becomes the body and `Content-Type:
//!   application/x-www-form-urlencoded` is added if the request names none.
//! - **Body → query**: when the body is form-encoded and holds only bytes a
//!   request-target may hold, it is appended to the query, the body is
//!   emptied and the form `Content-Type` is removed. A body of any other
//!   type stays where it is ([`MethodChange::BodyKept`]).
//! - `Content-Length` is added, rewritten or removed only while the tab's
//!   Auto length (`fix_length`) is on; off means the head is cast as
//!   written, so it is left alone.
//!
//! Any other pair of methods (a custom one included) swaps the token only,
//! and so does a request whose body is framed by `Transfer-Encoding`.
//! Every other byte of the request stays as it was (rule 2).

use crate::http::{HttpError, HttpMessage, Span};

/// The methods the picker offers, in its order.
pub const COMMON_METHODS: [&str; 7] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

/// The longest method [`change_method`] accepts.
pub const MAX_METHOD_LEN: usize = 64;

/// The content type of a form body.
const FORM: &str = "application/x-www-form-urlencoded";

/// What [`change_method`] did besides swapping the token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MethodChange {
    /// The request already has this method; nothing changed.
    Unchanged,
    /// Only the method token changed.
    TokenOnly,
    /// The query moved into a form body.
    QueryToBody,
    /// The form body moved into the query.
    BodyToQuery,
    /// The new method usually has no body, but this one is not a form (or
    /// holds bytes a target cannot), so it stays.
    BodyKept,
}

/// Why a method change was refused.
#[derive(Debug, thiserror::Error)]
pub enum MethodError {
    /// The message has no request line with a method to replace.
    #[error("the request has no request line")]
    NoRequestLine,
    /// The new method is empty.
    #[error("a method cannot be empty")]
    Empty,
    /// The new method is longer than [`MAX_METHOD_LEN`].
    #[error("a method is at most {MAX_METHOD_LEN} bytes")]
    TooLong,
    /// The new method holds a space or a control byte, which would end the
    /// token or the line.
    #[error("a method cannot hold spaces or control characters")]
    NotAToken,
    /// The edit could not be applied.
    #[error(transparent)]
    Http(#[from] HttpError),
}

/// Where a method's parameters travel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Carries {
    /// `GET`, `HEAD`, `OPTIONS`, `DELETE`: parameters in the query.
    Query,
    /// `POST`, `PUT`, `PATCH`: parameters in a body.
    Body,
    /// A method the conversion knows nothing about.
    Unknown,
}

/// Where `method`'s parameters travel (case-insensitive).
pub(crate) fn carries(method: &[u8]) -> Carries {
    const QUERY: [&[u8]; 4] = [b"GET", b"HEAD", b"OPTIONS", b"DELETE"];
    const BODY: [&[u8]; 3] = [b"POST", b"PUT", b"PATCH"];
    if QUERY.iter().any(|m| m.eq_ignore_ascii_case(method)) {
        Carries::Query
    } else if BODY.iter().any(|m| m.eq_ignore_ascii_case(method)) {
        Carries::Body
    } else {
        Carries::Unknown
    }
}

/// True if the request's `Content-Type` is the form type (parameters after
/// `;` allowed).
fn is_form(msg: &HttpMessage) -> bool {
    msg.header_value("content-type").is_some_and(|v| {
        let v = v.trim_ascii();
        let main = v.split(|b| *b == b';').next().unwrap_or(v).trim_ascii();
        main.eq_ignore_ascii_case(FORM.as_bytes())
    })
}

/// True if every byte of `bytes` may stand in a request-target: no space,
/// no control byte, no `#`.
pub(crate) fn target_safe(bytes: &[u8]) -> bool {
    bytes.iter().all(|b| *b > b' ' && *b != 0x7f && *b != b'#')
}

/// `bytes` with every byte 0x80-0xFF as `%XX`.
pub(crate) fn encode_high(bytes: &[u8]) -> Vec<u8> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = Vec::with_capacity(bytes.len());
    for &b in bytes {
        if b >= 0x80 {
            out.push(b'%');
            out.push(HEX[usize::from(b >> 4)]);
            out.push(HEX[usize::from(b & 0x0f)]);
        } else {
            out.push(b);
        }
    }
    out
}

/// Checks a method typed by the user.
pub fn validate_method(method: &[u8]) -> Result<(), MethodError> {
    if method.is_empty() {
        return Err(MethodError::Empty);
    }
    if method.len() > MAX_METHOD_LEN {
        return Err(MethodError::TooLong);
    }
    if method.iter().any(|b| *b <= b' ' || *b == 0x7f) {
        return Err(MethodError::NotAToken);
    }
    Ok(())
}

/// `request` with its method replaced by `method` (see the module docs for
/// what moves with it). `fix_length` is the tab's Auto length setting.
pub fn change_method(
    request: &HttpMessage,
    method: &[u8],
    fix_length: bool,
) -> Result<(HttpMessage, MethodChange), MethodError> {
    validate_method(method)?;
    let old = request
        .request_line()
        .map(|l| request.span_bytes(l.method).to_vec())
        .filter(|m| !m.is_empty())
        .ok_or(MethodError::NoRequestLine)?;
    if old == method {
        return Ok((request.clone(), MethodChange::Unchanged));
    }
    let mut out = request.clone();
    let change = if out.names_transfer_encoding() {
        // A framed body is not ours to move or to measure.
        MethodChange::TokenOnly
    } else {
        match (carries(&old), carries(method)) {
            (Carries::Query, Carries::Body) => query_to_body(&mut out, fix_length)?,
            (Carries::Body, Carries::Query) => body_to_query(&mut out, fix_length)?,
            _ => MethodChange::TokenOnly,
        }
    };
    let span = out
        .request_line()
        .map(|l| l.method)
        .ok_or(MethodError::NoRequestLine)?;
    out.replace_span(span, method)?;
    Ok((out, change))
}

fn query_to_body(out: &mut HttpMessage, fix_length: bool) -> Result<MethodChange, MethodError> {
    let Some(line) = out.request_line() else {
        return Err(MethodError::NoRequestLine);
    };
    let (Some(delimiter), Some(query)) = (line.query_delimiter, line.query) else {
        return Ok(MethodChange::TokenOnly);
    };
    let has_type = out.header("content-type").is_some();
    if query.is_empty() || !out.body().is_empty() || (has_type && !is_form(out)) {
        return Ok(MethodChange::TokenOnly);
    }
    let body = out.span_bytes(query).to_vec();
    out.replace_span(Span::new(delimiter.start, query.end), b"")?;
    if !has_type {
        out.add_header("Content-Type", FORM.as_bytes())?;
    }
    if fix_length {
        out.set_header("Content-Length", body.len().to_string().as_bytes())?;
    }
    out.set_body(&body)?;
    Ok(MethodChange::QueryToBody)
}

fn body_to_query(out: &mut HttpMessage, fix_length: bool) -> Result<MethodChange, MethodError> {
    let form = is_form(out);
    let body = out.body().to_vec();
    if body.is_empty() {
        // Nothing to move: a form type and a length describe no body now.
        if form {
            out.remove_header("content-type")?;
        }
        if fix_length {
            out.remove_header("content-length")?;
        }
        return Ok(MethodChange::TokenOnly);
    }
    let Some(line) = out.request_line() else {
        return Err(MethodError::NoRequestLine);
    };
    let at = match (line.fragment, line.query, line.query_delimiter, line.target) {
        // A fragment after the query: leave such a target alone.
        (Some(_), ..) => None,
        (None, Some(q), ..) => Some((q.end, !q.is_empty())),
        (None, None, Some(d), _) => Some((d.end, false)),
        (None, None, None, Some(t)) => Some((t.end, false)),
        (None, None, None, None) => None,
    };
    // Bytes 0x80-0xFF are percent-encoded on the way into the target (a
    // request-target is ASCII; the form decodes them back the same).
    let body = encode_high(&body);
    let (Some((at, joined)), true) = (at, form && target_safe(&body)) else {
        return Ok(MethodChange::BodyKept);
    };
    let has_delimiter = line.query_delimiter.is_some();
    let mut add = Vec::with_capacity(body.len() + 1);
    if joined {
        add.push(b'&');
    } else if !has_delimiter {
        add.push(b'?');
    }
    add.extend_from_slice(&body);
    // Tail first, so the target's offset stays valid.
    out.set_body(b"")?;
    out.remove_header("content-type")?;
    if fix_length {
        out.remove_header("content-length")?;
    }
    out.replace_span(Span::empty(at), &add)?;
    Ok(MethodChange::BodyToQuery)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(raw: &str, method: &str, fix: bool) -> (String, MethodChange) {
        let req = HttpMessage::request(raw.as_bytes().to_vec());
        let (m, c) = change_method(&req, method.as_bytes(), fix).expect("change");
        (String::from_utf8_lossy(m.as_bytes()).into_owned(), c)
    }

    #[test]
    fn get_with_a_query_becomes_a_form_post() {
        let (out, c) = change(
            "GET /search?q=a%20b&page=2 HTTP/1.1\r\nHost: h\r\n\r\n",
            "POST",
            true,
        );
        assert_eq!(c, MethodChange::QueryToBody);
        assert_eq!(
            out,
            "POST /search HTTP/1.1\r\nHost: h\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 14\r\n\r\nq=a%20b&page=2"
        );
    }

    #[test]
    fn auto_length_off_adds_no_content_length() {
        let (out, c) = change("GET /s?q=1 HTTP/1.1\r\nHost: h\r\n\r\n", "PUT", false);
        assert_eq!(c, MethodChange::QueryToBody);
        assert_eq!(
            out,
            "PUT /s HTTP/1.1\r\nHost: h\r\nContent-Type: application/x-www-form-urlencoded\r\n\r\nq=1"
        );
    }

    #[test]
    fn form_post_becomes_a_get_and_back_again() {
        let post = "POST /login?next=%2F HTTP/1.1\r\nHost: h\r\nContent-Type: application/x-www-form-urlencoded; charset=utf-8\r\nContent-Length: 15\r\nCookie: a=b\r\n\r\nuser=al&pass=x1";
        let (get, c) = change(post, "GET", true);
        assert_eq!(c, MethodChange::BodyToQuery);
        assert_eq!(
            get,
            "GET /login?next=%2F&user=al&pass=x1 HTTP/1.1\r\nHost: h\r\nCookie: a=b\r\n\r\n"
        );
        let (again, c) = change(&get, "POST", true);
        assert_eq!(c, MethodChange::QueryToBody);
        assert!(again.starts_with("POST /login HTTP/1.1\r\n"), "{again}");
        assert!(
            again.ends_with("\r\n\r\nnext=%2F&user=al&pass=x1"),
            "{again}"
        );
    }

    #[test]
    fn body_to_query_without_a_query_adds_the_question_mark() {
        let (out, _) = change(
            "POST /a HTTP/1.1\nContent-Type: application/x-www-form-urlencoded\n\nx=1",
            "GET",
            true,
        );
        assert_eq!(out, "GET /a?x=1 HTTP/1.1\n\n");
        let (out, _) = change(
            "POST /a? HTTP/1.1\nContent-Type: application/x-www-form-urlencoded\n\nx=1",
            "DELETE",
            true,
        );
        assert_eq!(out, "DELETE /a?x=1 HTTP/1.1\n\n");
    }

    /// QA (K1): a form body with raw UTF-8 bytes moves into the target
    /// percent-encoded, never as bytes 0x80-0xFF.
    #[test]
    fn high_bytes_are_percent_encoded_into_the_target() {
        let (out, c) = change(
            "POST /a HTTP/1.1\nContent-Type: application/x-www-form-urlencoded\n\nname=J\u{f6}rg",
            "GET",
            true,
        );
        assert_eq!(c, MethodChange::BodyToQuery);
        assert_eq!(out, "GET /a?name=J%C3%B6rg HTTP/1.1\n\n");
        assert!(out.is_ascii());
    }

    #[test]
    fn a_json_body_stays_where_it_is() {
        let raw = "POST /api HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: 7\r\n\r\n{\"a\":1}";
        let (out, c) = change(raw, "GET", true);
        assert_eq!(c, MethodChange::BodyKept);
        assert_eq!(out, raw.replacen("POST", "GET", 1));
    }

    #[test]
    fn a_form_body_a_target_cannot_hold_stays() {
        for body in ["a=1 2", "a=1\r\n", "a=1#x", "a=\u{0}"] {
            let raw = format!(
                "POST /a HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded\r\n\r\n{body}"
            );
            let (out, c) = change(&raw, "GET", true);
            assert_eq!(c, MethodChange::BodyKept, "{body:?}");
            assert_eq!(out, raw.replacen("POST", "GET", 1));
        }
    }

    #[test]
    fn auto_length_off_leaves_content_length_as_written() {
        let (out, c) = change(
            "POST /a HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 3\r\n\r\nx=1",
            "GET",
            false,
        );
        assert_eq!(c, MethodChange::BodyToQuery);
        assert_eq!(out, "GET /a?x=1 HTTP/1.1\r\nContent-Length: 3\r\n\r\n");
    }

    #[test]
    fn an_empty_body_loses_its_form_type_and_length() {
        let (out, c) = change(
            "POST /a HTTP/1.1\r\nHost: h\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 0\r\n\r\n",
            "GET",
            true,
        );
        assert_eq!(c, MethodChange::TokenOnly);
        assert_eq!(out, "GET /a HTTP/1.1\r\nHost: h\r\n\r\n");
    }

    #[test]
    fn query_stays_when_the_request_has_a_body_or_another_type() {
        let raw = "GET /a?x=1 HTTP/1.1\r\nContent-Type: application/json\r\n\r\n";
        let (out, c) = change(raw, "POST", true);
        assert_eq!(c, MethodChange::TokenOnly);
        assert_eq!(out, raw.replacen("GET", "POST", 1));
        let raw = "GET /a?x=1 HTTP/1.1\r\n\r\nbody";
        let (out, c) = change(raw, "POST", true);
        assert_eq!(c, MethodChange::TokenOnly);
        assert_eq!(out, raw.replacen("GET", "POST", 1));
    }

    #[test]
    fn same_class_and_custom_methods_swap_the_token_only() {
        let raw =
            "POST /a?x=1 HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded\r\n\r\ny=2";
        for m in ["PUT", "PATCH", "PROPFIND"] {
            let (out, c) = change(raw, m, true);
            assert_eq!(c, MethodChange::TokenOnly, "{m}");
            assert_eq!(out, raw.replacen("POST", m, 1));
        }
        // The class is read without case: a lower-case get still converts.
        let (out, c) = change(raw, "get", true);
        assert_eq!(c, MethodChange::BodyToQuery);
        assert_eq!(out, "get /a?x=1&y=2 HTTP/1.1\r\n\r\n");
        let (out, c) = change(raw, "POST", true);
        assert_eq!(c, MethodChange::Unchanged);
        assert_eq!(out, raw);
    }

    #[test]
    fn bytes_that_are_not_utf8_survive() {
        let mut raw = b"GET /a?x=1 HTTP/1.1\r\nX-Bin: \xff\xfe\r\n\r\n".to_vec();
        let (m, c) =
            change_method(&HttpMessage::request(raw.clone()), b"POST", false).expect("change");
        assert_eq!(c, MethodChange::QueryToBody);
        raw.splice(0..10, b"POST /a".iter().copied());
        let head_end = raw.len() - 2;
        raw.splice(
            head_end..head_end,
            b"Content-Type: application/x-www-form-urlencoded\r\n"
                .iter()
                .copied(),
        );
        raw.extend_from_slice(b"x=1");
        assert_eq!(m.as_bytes(), raw.as_slice());
    }

    #[test]
    fn a_fragment_keeps_the_body() {
        let raw =
            "POST /a#frag HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded\r\n\r\nx=1";
        let (out, c) = change(raw, "GET", true);
        assert_eq!(c, MethodChange::BodyKept);
        assert_eq!(out, raw.replacen("POST", "GET", 1));
    }

    #[test]
    fn refusals() {
        let req = HttpMessage::request(b"GET / HTTP/1.1\r\n\r\n".to_vec());
        assert!(matches!(
            change_method(&req, b"", true),
            Err(MethodError::Empty)
        ));
        assert!(matches!(
            change_method(&req, b"A B", true),
            Err(MethodError::NotAToken)
        ));
        assert!(matches!(
            change_method(&req, b"A\r\nX: 1", true),
            Err(MethodError::NotAToken)
        ));
        assert!(matches!(
            change_method(&req, &[b'A'; MAX_METHOD_LEN + 1], true),
            Err(MethodError::TooLong)
        ));
        let empty = HttpMessage::request(Vec::new());
        assert!(matches!(
            change_method(&empty, b"GET", true),
            Err(MethodError::NoRequestLine)
        ));
    }

    #[test]
    fn a_chunked_request_swaps_the_token_only() {
        let raw = "GET /a?x=1 HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n";
        let (out, c) = change(raw, "POST", true);
        assert_eq!(c, MethodChange::TokenOnly);
        assert_eq!(out, raw.replacen("GET", "POST", 1));
    }
}
