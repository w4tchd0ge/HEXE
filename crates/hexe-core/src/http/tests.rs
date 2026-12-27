//! Unit and property tests for the HTTP message model.

use super::*;
use proptest::prelude::*;

fn req(s: &str) -> HttpMessage {
    HttpMessage::request(s.as_bytes().to_vec())
}

fn resp(s: &str) -> HttpMessage {
    HttpMessage::response(s.as_bytes().to_vec())
}

/// Text under a span, for compact assertions.
fn t(m: &HttpMessage, s: Span) -> String {
    m.span_text(s).into_owned()
}

fn names_values(m: &HttpMessage, ps: &[Param]) -> Vec<(String, Option<String>)> {
    ps.iter()
        .map(|p| (t(m, p.name), p.value.map(|v| t(m, v))))
        .collect()
}

const GET: &str = "GET /api/v1/users?id=42&name=bob HTTP/1.1\r\n\
Host: example.com\r\n\
Cookie: session=abc; theme=dark\r\n\
\r\n";

// ---- request-line --------------------------------------------------------

#[test]
fn request_line_fields() {
    let m = req(GET);
    let rl = m
        .request_line()
        .cloned()
        .unwrap_or_else(|| panic!("request line"));
    assert_eq!(t(&m, rl.method), "GET");
    assert_eq!(
        rl.target.map(|s| t(&m, s)).as_deref(),
        Some("/api/v1/users?id=42&name=bob")
    );
    assert_eq!(rl.version.map(|s| t(&m, s)).as_deref(), Some("HTTP/1.1"));
    assert_eq!(t(&m, rl.path), "/api/v1/users");
    let segs: Vec<_> = rl.path_segments.iter().map(|s| t(&m, *s)).collect();
    assert_eq!(segs, ["api", "v1", "users"]);
    assert_eq!(rl.query_delimiter.map(|s| t(&m, s)).as_deref(), Some("?"));
    assert_eq!(
        rl.query.map(|s| t(&m, s)).as_deref(),
        Some("id=42&name=bob")
    );
    assert_eq!(
        names_values(&m, &rl.query_params),
        [
            ("id".into(), Some("42".into())),
            ("name".into(), Some("bob".into()))
        ]
    );
    let seps: Vec<_> = rl.query_separators.iter().map(|s| t(&m, *s)).collect();
    assert_eq!(seps, ["&"]);
    assert_eq!(
        rl.query_params[0].eq.map(|s| t(&m, s)).as_deref(),
        Some("=")
    );
    assert_eq!(m.version(), Some(HttpVersion::Http11));
    assert_eq!(m.method(), Some(&b"GET"[..]));
    assert_eq!(m.path(), Some(&b"/api/v1/users"[..]));
}

#[test]
fn query_params_without_values_and_empty_pieces() {
    let m = req("GET /?flag&a=&&b=1=2 HTTP/1.1\r\n\r\n");
    assert_eq!(
        names_values(&m, m.query_params()),
        [
            ("flag".into(), None),
            ("a".into(), Some(String::new())),
            ("b".into(), Some("1=2".into())),
        ]
    );
    let rl = m.request_line().cloned().unwrap_or_else(|| panic!());
    assert_eq!(rl.query_separators.len(), 3);
}

#[test]
fn percent_encoding_is_left_raw() {
    let m = req("GET /a%2Fb?q=%20x+y HTTP/1.1\r\n\r\n");
    let rl = m.request_line().cloned().unwrap_or_else(|| panic!());
    assert_eq!(rl.path_segments.len(), 1);
    assert_eq!(t(&m, rl.path_segments[0]), "a%2Fb");
    assert_eq!(
        names_values(&m, m.query_params()),
        [("q".into(), Some("%20x+y".into()))]
    );
}

#[test]
fn absolute_form_target() {
    let m = req("GET http://h.test:8080/x/y?z=1#frag HTTP/1.1\r\n\r\n");
    let rl = m.request_line().cloned().unwrap_or_else(|| panic!());
    assert_eq!(rl.scheme.map(|s| t(&m, s)).as_deref(), Some("http"));
    assert_eq!(
        rl.authority.map(|s| t(&m, s)).as_deref(),
        Some("h.test:8080")
    );
    assert_eq!(t(&m, rl.path), "/x/y");
    assert_eq!(rl.query.map(|s| t(&m, s)).as_deref(), Some("z=1"));
    assert_eq!(rl.fragment.map(|s| t(&m, s)).as_deref(), Some("frag"));
}

#[test]
fn connect_authority_form() {
    let m = req("CONNECT example.com:443 HTTP/1.1\r\n\r\n");
    let rl = m.request_line().cloned().unwrap_or_else(|| panic!());
    assert_eq!(
        rl.authority.map(|s| t(&m, s)).as_deref(),
        Some("example.com:443")
    );
    assert!(rl.path.is_empty());
    assert!(rl.path_segments.is_empty());
}

#[test]
fn target_with_spaces_is_kept_whole() {
    let m = req("GET /a b?c=d e HTTP/1.1\r\n\r\n");
    let rl = m.request_line().cloned().unwrap_or_else(|| panic!());
    assert_eq!(rl.target.map(|s| t(&m, s)).as_deref(), Some("/a b?c=d e"));
    assert_eq!(rl.version.map(|s| t(&m, s)).as_deref(), Some("HTTP/1.1"));
}

#[test]
fn request_line_without_version_or_target() {
    let m = req("GET /x\r\n\r\n");
    let rl = m.request_line().cloned().unwrap_or_else(|| panic!());
    assert_eq!(rl.version, None);
    assert_eq!(rl.target.map(|s| t(&m, s)).as_deref(), Some("/x"));
    let m = req("GET");
    let rl = m.request_line().cloned().unwrap_or_else(|| panic!());
    assert_eq!(t(&m, rl.method), "GET");
    assert_eq!(rl.target, None);
    assert!(m.headers().is_empty());
}

// ---- status-line ---------------------------------------------------------

#[test]
fn status_line_fields() {
    let m = resp("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
    let sl = *m.status_line().unwrap_or_else(|| panic!());
    assert_eq!(t(&m, sl.version), "HTTP/1.1");
    assert_eq!(sl.status_code.map(|s| t(&m, s)).as_deref(), Some("404"));
    assert_eq!(sl.reason.map(|s| t(&m, s)).as_deref(), Some("Not Found"));
    assert_eq!(m.status_code(), Some(404));
    assert!(m.request_line().is_none());
}

#[test]
fn status_line_without_reason_or_numeric_code() {
    let m = resp("HTTP/2 200\r\n\r\n");
    assert_eq!(m.status_line().and_then(|s| s.reason), None);
    assert_eq!(m.status_code(), Some(200));
    let m = resp("HTTP/1.1 abc\r\n\r\n");
    assert_eq!(m.status_code(), None);
}

#[test]
fn detect_kind() {
    assert_eq!(
        HttpMessage::detect(&b"HTTP/1.1 200 OK\r\n\r\n"[..]).kind(),
        MessageKind::Response
    );
    assert_eq!(
        HttpMessage::detect(&b"GET / HTTP/1.1\r\n\r\n"[..]).kind(),
        MessageKind::Request
    );
}

// ---- headers -------------------------------------------------------------

#[test]
fn header_spans_are_exact() {
    let m = req("GET / HTTP/1.1\r\nX-A :  v1  \r\nB:v2\r\n\r\n");
    let h = m.headers()[0];
    assert_eq!(t(&m, h.name), "X-A");
    assert_eq!(h.separator.map(|s| t(&m, s)).as_deref(), Some(" :  "));
    assert_eq!(t(&m, h.value), "v1");
    assert_eq!(t(&m, h.line), "X-A :  v1  ");
    assert_eq!(t(&m, h.ending), "\r\n");
    let h = m.headers()[1];
    assert_eq!(h.separator.map(|s| t(&m, s)).as_deref(), Some(":"));
    assert_eq!(t(&m, h.value), "v2");
}

#[test]
fn no_headers_and_empty_body() {
    let m = req("GET / HTTP/1.1\r\n\r\n");
    assert!(m.headers().is_empty());
    assert_eq!(m.parsed().blank_line, Some(Span::new(16, 18)));
    assert!(m.body().is_empty());
    assert_eq!(m.body_span(), Span::empty(18));
}

#[test]
fn duplicate_headers_are_kept_in_order() {
    let m = req("GET / HTTP/1.1\r\nX: 1\r\nx: 2\r\nY: 3\r\n\r\n");
    let vals: Vec<_> = m.headers_named("X").map(|h| t(&m, h.value)).collect();
    assert_eq!(vals, ["1", "2"]);
    assert_eq!(m.header_value("x"), Some(&b"1"[..]));
}

#[test]
fn empty_header_value() {
    let m = req("GET / HTTP/1.1\r\nX-Empty:\r\nY:   \r\n\r\n");
    assert!(m.headers()[0].value.is_empty());
    assert!(m.headers()[1].value.is_empty());
    assert_eq!(
        m.headers()[1].separator.map(|s| t(&m, s)).as_deref(),
        Some(":   ")
    );
}

#[test]
fn header_without_colon() {
    let m = req("GET / HTTP/1.1\r\ngarbage line\r\n\r\n");
    let h = m.headers()[0];
    assert_eq!(t(&m, h.name), "garbage line");
    assert_eq!(h.separator, None);
    assert!(h.value.is_empty());
}

#[test]
fn obsolete_line_folding_extends_value() {
    let m = req("GET / HTTP/1.1\r\nX: a\r\n  b\r\n\tc\r\nY: d\r\n\r\n");
    assert_eq!(m.headers().len(), 2);
    let h = m.headers()[0];
    assert!(h.folded);
    assert_eq!(t(&m, h.value), "a\r\n  b\r\n\tc");
    assert_eq!(t(&m, h.line), "X: a\r\n  b\r\n\tc");
    assert_eq!(t(&m, m.headers()[1].value), "d");
}

#[test]
fn folding_after_empty_value_starts_value_at_continuation() {
    let m = req("GET / HTTP/1.1\r\nX:\r\n  b\r\n\r\n");
    assert_eq!(t(&m, m.headers()[0].value), "b");
}

#[test]
fn bare_lf_line_endings_are_recorded() {
    let m = req("GET / HTTP/1.1\nHost: h\n\nbody");
    assert_eq!(m.parsed().line_ending_style, LineEndingStyle::Lf);
    assert_eq!(m.headers()[0].line_ending, LineEnding::Lf);
    assert_eq!(t(&m, m.headers()[0].value), "h");
    assert_eq!(m.body(), b"body");
    assert_eq!(m.preferred_line_ending(), LineEnding::Lf);

    let m = req("GET / HTTP/1.1\r\nHost: h\n\r\nbody");
    assert_eq!(m.parsed().line_ending_style, LineEndingStyle::Mixed);
    assert_eq!(m.body(), b"body");

    let m = req(GET);
    assert_eq!(m.parsed().line_ending_style, LineEndingStyle::Crlf);
}

#[test]
fn missing_final_blank_line() {
    let m = req("GET / HTTP/1.1\r\nHost: h\r\n");
    assert_eq!(m.headers().len(), 1);
    assert_eq!(m.parsed().blank_line, None);
    assert_eq!(m.body_span(), Span::empty(m.len()));

    let m = req("GET / HTTP/1.1\r\nHost: h");
    assert_eq!(m.headers()[0].line_ending, LineEnding::Missing);
    assert_eq!(t(&m, m.headers()[0].value), "h");

    let m = req("GET / HTTP/1.1");
    assert_eq!(m.parsed().line_ending_style, LineEndingStyle::None);
}

#[test]
fn very_long_header_line() {
    let long = "a".repeat(200_000);
    let m = req(&format!("GET / HTTP/1.1\r\nX-Long: {long}\r\n\r\n"));
    assert_eq!(m.headers()[0].value.len(), 200_000);
    assert_eq!(
        m.token_at(100_030).map(|t| t.kind),
        Some(TokenKind::HeaderValue)
    );
}

// ---- cookies -------------------------------------------------------------

#[test]
fn cookie_header_pairs() {
    let m = req("GET / HTTP/1.1\r\nCookie: a=1; b=x=y==; c;  d = 4 \r\nCookie: e=5\r\n\r\n");
    let got: Vec<_> = m
        .cookies()
        .iter()
        .map(|c| {
            (
                c.header_index,
                t(&m, c.pair.name),
                c.pair.value.map(|v| t(&m, v)),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            (0, "a".into(), Some("1".into())),
            (0, "b".into(), Some("x=y==".into())),
            (0, "c".into(), None),
            (0, "d".into(), Some("4".into())),
            (1, "e".into(), Some("5".into())),
        ]
    );
}

#[test]
fn set_cookie_with_attributes() {
    let m = resp("HTTP/1.1 200 OK\r\nSet-Cookie: sid=a=b; Path=/; HttpOnly; Max-Age=60\r\n\r\n");
    let sc = m.set_cookies()[0].clone();
    assert_eq!(t(&m, sc.pair.name), "sid");
    assert_eq!(sc.pair.value.map(|v| t(&m, v)).as_deref(), Some("a=b"));
    assert_eq!(
        names_values(&m, &sc.attributes),
        [
            ("Path".into(), Some("/".into())),
            ("HttpOnly".into(), None),
            ("Max-Age".into(), Some("60".into())),
        ]
    );
}

// ---- body ----------------------------------------------------------------

#[test]
fn urlencoded_body_params() {
    let m = req(
        "POST /login HTTP/1.1\r\nContent-Type: Application/X-WWW-Form-Urlencoded; charset=utf-8\r\n\r\nuser=a%40b&pw=&remember",
    );
    assert_eq!(
        m.parsed().body_param_format,
        Some(BodyParamFormat::UrlEncoded)
    );
    assert_eq!(
        names_values(&m, m.body_params()),
        [
            ("user".into(), Some("a%40b".into())),
            ("pw".into(), Some(String::new())),
            ("remember".into(), None),
        ]
    );
    assert_eq!(m.parsed().body_param_separators.len(), 2);
}

/// QA-35: a trailing line break after the form data (as many tools send)
/// is not part of the last value, so a double-click, Convert selection or
/// an insertion point on it never takes the CRLF along.
#[test]
fn form_body_trailing_line_break_is_not_in_the_last_value() {
    for tail in ["\r\n", "\n", "\r\n\r\n"] {
        let m = req(&format!(
            "POST / HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded\r\n\r\nk=v&n=%41%42{tail}"
        ));
        assert_eq!(
            names_values(&m, m.body_params()),
            [
                ("k".into(), Some("v".into())),
                ("n".into(), Some("%41%42".into())),
            ],
            "{tail:?}"
        );
        let last = m.body_params().last().map(|p| p.span);
        assert_eq!(
            last.map(|s| m.span_text(s).into_owned()).as_deref(),
            Some("n=%41%42")
        );
        // The token under a double-click is the value alone.
        let at = m.as_bytes().len() - tail.len() - 3;
        let tok = m.token_at(at).map(|t| m.span_text(t.span).into_owned());
        assert_eq!(tok.as_deref(), Some("%41%42"), "{tail:?}");
    }
    // A body of only line breaks has no params.
    let m = req("POST / HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded\r\n\r\n\r\n");
    assert!(m.body_params().is_empty());
}

#[test]
fn non_form_body_has_no_params() {
    let m = req("POST / HTTP/1.1\r\nContent-Type: application/json\r\n\r\n{\"a\":1}");
    assert!(m.body_params().is_empty());
    assert_eq!(m.parsed().body_param_format, None);
}

#[test]
fn multipart_hook_locates_boundary() {
    let m =
        req("POST / HTTP/1.1\r\nContent-Type: multipart/form-data; boundary=XyZ\r\n\r\n--XyZ--");
    match m.parsed().body_param_format {
        Some(BodyParamFormat::Multipart { boundary: Some(b) }) => assert_eq!(t(&m, b), "XyZ"),
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn binary_body_is_byte_exact() {
    let mut raw = b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\n\r\n".to_vec();
    let body: Vec<u8> = (0..=255u8).collect();
    raw.extend_from_slice(&body);
    let m = HttpMessage::response(raw);
    assert_eq!(m.body(), &body[..]);
    assert!(m.to_text_lossy().contains('\u{fffd}'));
}

// ---- regions and tokens --------------------------------------------------

#[test]
fn regions_classify_offsets() {
    let m = req("GET / HTTP/1.1\r\nHost: h\r\n\r\nbody");
    let at = |s: &str| {
        let i = m.to_text_lossy().find(s).unwrap_or_else(|| panic!("{s}"));
        m.region_at(i)
    };
    assert_eq!(m.region_at(0), Region::StartLine);
    assert_eq!(m.region_at(15), Region::StartLine); // the LF of the start-line
    assert_eq!(at("Host"), Region::HeaderName);
    assert_eq!(at(": "), Region::HeaderSeparator);
    assert_eq!(at("h\r"), Region::HeaderValue);
    assert_eq!(m.region_at(24), Region::HeaderValue); // header LF
    assert_eq!(m.region_at(25), Region::BlankLine);
    assert_eq!(at("body"), Region::Body);
    assert_eq!(m.region_at(m.len()), Region::Body);
    assert_eq!(m.region_at(usize::MAX), Region::Body);
}

#[test]
fn region_past_end_without_blank_line() {
    assert_eq!(
        req("GET / HTTP/1.1\r\nX: y").region_at(999),
        Region::HeaderValue
    );
    assert_eq!(req("").region_at(0), Region::StartLine);
}

#[test]
fn tokens_by_offset() {
    let m = req(
        "POST /a/bc?q=1 HTTP/1.1\r\nCookie: s=v=w\r\nContent-Type: application/x-www-form-urlencoded\r\n\r\nk=val",
    );
    let text = m.to_text_lossy().into_owned();
    let tok = |needle: &str, delta: usize| {
        let i = text.find(needle).unwrap_or_else(|| panic!("{needle}")) + delta;
        m.token_at(i).map(|tk| (tk.kind, t(&m, tk.span)))
    };
    assert_eq!(tok("POST", 2), Some((TokenKind::Method, "POST".into())));
    assert_eq!(tok("bc", 1), Some((TokenKind::PathSegment, "bc".into())));
    assert_eq!(tok("q=", 0), Some((TokenKind::QueryParamName, "q".into())));
    assert_eq!(tok("=1", 1), Some((TokenKind::QueryParamValue, "1".into())));
    assert_eq!(
        tok("HTTP/1.1", 4),
        Some((TokenKind::Version, "HTTP/1.1".into()))
    );
    assert_eq!(tok("s=v", 0), Some((TokenKind::CookieName, "s".into())));
    assert_eq!(tok("v=w", 2), Some((TokenKind::CookieValue, "v=w".into())));
    assert_eq!(
        tok("Cookie", 1),
        Some((TokenKind::HeaderName, "Cookie".into()))
    );
    assert_eq!(
        tok("application/", 3),
        Some((
            TokenKind::HeaderValue,
            "application/x-www-form-urlencoded".into()
        ))
    );
    assert_eq!(tok("k=", 0), Some((TokenKind::BodyParamName, "k".into())));
    assert_eq!(
        tok("val", 2),
        Some((TokenKind::BodyParamValue, "val".into()))
    );
    // Delimiters are not tokens.
    assert_eq!(tok("?q", 0), None);
    assert_eq!(tok("/a", 0), None);
}

#[test]
fn status_code_token() {
    let m = resp("HTTP/1.1 302 Found\r\n\r\n");
    assert_eq!(m.token_at(10).map(|t| t.kind), Some(TokenKind::StatusCode));
    assert_eq!(m.token_at(2).map(|t| t.kind), Some(TokenKind::Version));
}

#[test]
fn expansion_goes_token_line_section_whole() {
    let m = req("GET / HTTP/1.1\r\nHost: h\r\nCookie: a=xyz; b=2\r\n\r\nbody\r\nline2");
    let text = m.to_text_lossy().into_owned();
    let i = text.find("xyz").unwrap_or_else(|| panic!()) + 1;
    let s0 = m.token_at(i).map(|t| t.span).unwrap_or_else(|| panic!());
    assert_eq!(t(&m, s0), "xyz");
    let s1 = m.expand_selection(s0);
    assert_eq!(t(&m, s1), "a=xyz; b=2"); // the HeaderValue token
    let s2 = m.expand_selection(s1);
    assert_eq!(t(&m, s2), "Cookie: a=xyz; b=2"); // line
    let s3 = m.expand_selection(s2);
    assert_eq!(t(&m, s3), "Host: h\r\nCookie: a=xyz; b=2\r\n"); // header block
    let s4 = m.expand_selection(s3);
    assert_eq!(s4, Span::new(0, m.len()));
    assert_eq!(m.expand_selection(s4), s4);

    let j = text.find("line2").unwrap_or_else(|| panic!());
    assert_eq!(m.line_at(j).map(|s| t(&m, s)).as_deref(), Some("line2"));
    assert_eq!(m.line_at(j - 3).map(|s| t(&m, s)).as_deref(), Some("body"));
}

#[test]
fn line_at_edges() {
    let m = req("GET / HTTP/1.1\r\nA: 1\r\n\r\nab\r\ncd");
    let line = |o: usize| m.line_at(o).map(|s| t(&m, s));
    assert_eq!(line(0).as_deref(), Some("GET / HTTP/1.1"));
    assert_eq!(line(15).as_deref(), Some("GET / HTTP/1.1")); // start-line LF
    assert_eq!(line(20).as_deref(), Some("A: 1"));
    assert_eq!(m.line_at(22), Some(Span::empty(22))); // blank line
    assert_eq!(line(26).as_deref(), Some("ab")); // body CR
    assert_eq!(line(27).as_deref(), Some("ab")); // body LF
    assert_eq!(line(m.len()).as_deref(), Some("cd"));
    assert_eq!(m.line_at(m.len() + 1), None);

    let m = req("GET / HTTP/1.1\r\nA: 1");
    assert_eq!(
        m.line_at(m.len()).map(|s| t(&m, s)).as_deref(),
        Some("A: 1")
    );
    let m = req("GET / HTTP/1.1\r\n");
    assert_eq!(
        m.line_at(m.len()).map(|s| t(&m, s)).as_deref(),
        Some("GET / HTTP/1.1")
    );
}

// ---- mutation ------------------------------------------------------------

#[test]
fn replace_span_invalidates_cache() {
    let mut m = req(GET);
    assert_eq!(m.method(), Some(&b"GET"[..]));
    let span = m.request_line().map(|r| r.method).unwrap_or_default();
    m.replace_span(span, b"DELETE")
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(m.method(), Some(&b"DELETE"[..]));
    assert!(m.as_bytes().starts_with(b"DELETE /api"));
    assert_eq!(
        m.replace_span(Span::new(0, m.len() + 1), b""),
        Err(HttpError::SpanOutOfBounds {
            span: Span::new(0, m.len() + 1),
            len: m.len()
        })
    );
}

#[test]
fn with_replaced_span_leaves_original() {
    let m = req(GET);
    let n = m
        .with_replaced_span(Span::new(0, 3), b"PUT")
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(m.method(), Some(&b"GET"[..]));
    assert_eq!(n.method(), Some(&b"PUT"[..]));
}

#[test]
fn set_header_replaces_first_and_keeps_casing() {
    let mut m = req("GET / HTTP/1.1\r\nhOsT:  old  \r\nHost: second\r\n\r\n");
    m.set_header("Host", b"new")
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        m.as_bytes(),
        b"GET / HTTP/1.1\r\nhOsT:  new\r\nHost: second\r\n\r\n"
    );
}

#[test]
fn set_header_replaces_folded_value() {
    let mut m = req("GET / HTTP/1.1\r\nX: a\r\n b\r\n\r\n");
    m.set_header("x", b"c").unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(m.as_bytes(), b"GET / HTTP/1.1\r\nX: c\r\n\r\n");
}

#[test]
fn set_header_appends_with_matching_line_ending() {
    let mut m = req("GET / HTTP/1.1\nA: 1\n\nbody");
    m.set_header("B", b"2").unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(m.as_bytes(), b"GET / HTTP/1.1\nA: 1\nB: 2\n\nbody");

    let mut m = req("GET / HTTP/1.1\r\nA: 1");
    m.set_header("B", b"2").unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(m.as_bytes(), b"GET / HTTP/1.1\r\nA: 1\r\nB: 2\r\n");

    let mut m = req("garbage");
    m.set_header("B", b"2").unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(m.header_value("b"), Some(&b"2"[..]));
}

#[test]
fn set_header_on_colonless_line() {
    let mut m = req("GET / HTTP/1.1\r\nX\r\n\r\n");
    m.set_header("x", b"1").unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(m.as_bytes(), b"GET / HTTP/1.1\r\nX: 1\r\n\r\n");
}

#[test]
fn remove_header_removes_all_matches() {
    let mut m = req("GET / HTTP/1.1\r\nA: 1\r\nB: 2\r\na: 3\r\n\r\n");
    assert_eq!(m.remove_header("a"), Ok(2));
    assert_eq!(m.as_bytes(), b"GET / HTTP/1.1\r\nB: 2\r\n\r\n");
    assert_eq!(m.remove_header("zzz"), Ok(0));
}

#[test]
fn body_mut_writes_back_on_drop() {
    let mut m = req("POST / HTTP/1.1\r\nContent-Length: 2\r\n\r\nhi");
    m.body_mut().extend_from_slice(b" there");
    assert_eq!(m.body(), b"hi there");
    // Content-Length is never touched implicitly.
    assert_eq!(m.header_value("content-length"), Some(&b"2"[..]));
}

#[test]
fn set_body_adds_missing_blank_line() {
    let mut m = req("POST / HTTP/1.1\r\nA: 1");
    m.set_body(b"x").unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(m.as_bytes(), b"POST / HTTP/1.1\r\nA: 1\r\n\r\nx");
    assert_eq!(m.body(), b"x");
}

#[test]
fn content_length_update_is_explicit() {
    let m = req("POST / HTTP/1.1\r\ncontent-length: 1\r\nContent-Length: 9\r\n\r\nabcd");
    let u = m
        .with_updated_content_length()
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        u.as_bytes(),
        b"POST / HTTP/1.1\r\ncontent-length: 4\r\n\r\nabcd"
    );
    // Original untouched.
    assert_eq!(m.headers_named("content-length").count(), 2);

    let m = req("POST / HTTP/1.1\r\nHost: h\r\n\r\nabc");
    let u = m
        .with_updated_content_length()
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(u.header_value("Content-Length"), Some(&b"3"[..]));

    let m = req("GET / HTTP/1.1\r\nHost: h\r\n\r\n");
    assert_eq!(m.with_updated_content_length(), Ok(m.clone()));

    let m = req("POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\n");
    assert_eq!(m.with_updated_content_length(), Ok(m.clone()));
}

#[test]
fn clone_and_eq_ignore_cache() {
    let a = req(GET);
    let _ = a.headers();
    let b = req(GET);
    assert_eq!(a, b);
    assert_eq!(a.clone().headers().len(), 2);
    assert!(format!("{a:?}").contains("GET /api"));
}

// ---- properties ----------------------------------------------------------

/// Bytes biased toward HTTP structure so the parser's branches get exercised.
fn http_ish() -> impl Strategy<Value = Vec<u8>> {
    let atom = prop_oneof![
        Just(b"\r\n".to_vec()),
        Just(b"\n".to_vec()),
        Just(b"\r".to_vec()),
        Just(b": ".to_vec()),
        Just(b" ".to_vec()),
        Just(b"\t".to_vec()),
        Just(b"=".to_vec()),
        Just(b"&".to_vec()),
        Just(b";".to_vec()),
        Just(b"?".to_vec()),
        Just(b"#".to_vec()),
        Just(b"/".to_vec()),
        Just(b"://".to_vec()),
        Just(b"HTTP/1.1".to_vec()),
        Just(b"GET".to_vec()),
        Just(b"CONNECT".to_vec()),
        Just(b"Cookie".to_vec()),
        Just(b"Set-Cookie".to_vec()),
        Just(b"Content-Type: application/x-www-form-urlencoded".to_vec()),
        Just(b"Content-Type: multipart/form-data; boundary=x".to_vec()),
        Just(b"Content-Length".to_vec()),
        Just(b"Transfer-Encoding".to_vec()),
        proptest::collection::vec(any::<u8>(), 0..6),
    ];
    proptest::collection::vec(atom, 0..40).prop_map(|v| v.concat())
}

fn any_message() -> impl Strategy<Value = HttpMessage> {
    (
        prop_oneof![http_ish(), proptest::collection::vec(any::<u8>(), 0..200)],
        any::<bool>(),
    )
        .prop_map(|(b, is_req)| {
            if is_req {
                HttpMessage::request(b)
            } else {
                HttpMessage::response(b)
            }
        })
}

fn all_spans(p: &ParsedMessage) -> Vec<Span> {
    let mut v = vec![p.start_line.content, p.start_line.ending, p.body];
    v.extend(p.blank_line);
    let pairs = |v: &mut Vec<Span>, ps: &[Param]| {
        for x in ps {
            v.push(x.span);
            v.push(x.name);
            v.extend(x.eq);
            v.extend(x.value);
        }
    };
    match &p.start {
        StartLine::Request(r) => {
            v.push(r.method);
            v.push(r.path);
            v.extend(r.target);
            v.extend(r.version);
            v.extend(r.scheme);
            v.extend(r.authority);
            v.extend(r.query_delimiter);
            v.extend(r.query);
            v.extend(r.fragment);
            v.extend(&r.path_segments);
            v.extend(&r.query_separators);
            pairs(&mut v, &r.query_params);
        }
        StartLine::Response(s) => {
            v.push(s.version);
            v.extend(s.status_code);
            v.extend(s.reason);
        }
    }
    for h in &p.headers {
        v.extend([h.line, h.name, h.value, h.ending]);
        v.extend(h.separator);
    }
    for c in &p.cookies {
        pairs(&mut v, std::slice::from_ref(&c.pair));
    }
    for c in &p.set_cookies {
        pairs(&mut v, std::slice::from_ref(&c.pair));
        pairs(&mut v, &c.attributes);
    }
    pairs(&mut v, &p.body_params);
    v.extend(&p.body_param_separators);
    if let Some(BodyParamFormat::Multipart { boundary: Some(b) }) = p.body_param_format {
        v.push(b);
    }
    v.extend(p.regions.iter().map(|(s, _)| *s));
    v.extend(p.tokens.iter().map(|t| t.span));
    v
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn arbitrary_bytes_never_panic_and_spans_in_bounds(m in any_message()) {
        let p = m.parsed();
        for s in all_spans(p) {
            prop_assert!(s.start <= s.end && s.end <= m.len(), "{s:?} vs {}", m.len());
        }
        for tk in &p.tokens {
            prop_assert!(!tk.span.is_empty());
        }
        let _ = (m.version(), m.status_code(), m.method(), m.path(), format!("{m:?}"));
        for o in 0..=m.len() + 1 {
            let _ = (m.token_at(o), m.line_at(o), m.section_at(o));
        }
    }

    #[test]
    fn regions_tile_the_buffer(m in any_message()) {
        let regions = m.regions();
        let mut pos = 0;
        for (s, _) in regions {
            prop_assert_eq!(s.start, pos);
            prop_assert!(!s.is_empty());
            pos = s.end;
        }
        prop_assert_eq!(pos, m.len());
        for (s, r) in regions {
            for o in s.range() {
                prop_assert_eq!(m.region_at(o), *r);
            }
        }
    }

    #[test]
    fn every_offset_has_a_line_and_section(m in any_message()) {
        for o in 0..m.len() {
            let line = m.line_at(o);
            prop_assert!(line.is_some());
            let section = m.section_at(o);
            prop_assert!(section.contains(o), "offset {o} not in section {section:?}");
            if let Some(tk) = m.token_at(o) {
                prop_assert!(tk.span.contains(o));
            }
        }
    }

    #[test]
    fn expand_selection_grows_monotonically(m in any_message(), at in any::<usize>()) {
        prop_assume!(!m.is_empty());
        let o = at % m.len();
        let mut sel = Span::empty(o);
        for _ in 0..8 {
            let next = m.expand_selection(sel);
            prop_assert!(next.encloses(sel));
            prop_assert!(next.end <= m.len());
            if next == sel {
                prop_assert_eq!(sel, Span::new(0, m.len()));
                break;
            }
            sel = next;
        }
    }

    #[test]
    fn replace_span_round_trips(
        m in any_message(),
        a in any::<usize>(),
        b in any::<usize>(),
        insert in proptest::collection::vec(any::<u8>(), 0..20),
    ) {
        let len = m.len();
        let (x, y) = (a % (len + 1), b % (len + 1));
        let span = Span::new(x.min(y), x.max(y));
        let original = span.slice(m.as_bytes()).to_vec();
        let mut edited = m.clone();
        prop_assert!(edited.replace_span(span, &insert).is_ok());
        prop_assert_eq!(edited.len(), len - span.len() + insert.len());
        let _ = edited.parsed();
        let back = Span::new(span.start, span.start + insert.len());
        prop_assert_eq!(edited.span_bytes(back), &insert[..]);
        prop_assert!(edited.replace_span(back, &original).is_ok());
        prop_assert_eq!(edited.as_bytes(), m.as_bytes());
        prop_assert_eq!(edited.parsed(), m.parsed());
    }

    #[test]
    fn header_mutations_never_panic(m in any_message(), v in "[a-z0-9]{0,8}") {
        let mut m2 = m.clone();
        prop_assert!(m2.set_header("X-Test", v.as_bytes()).is_ok());
        prop_assert!(m2.remove_header("X-Test").is_ok());
        prop_assert!(m.with_updated_content_length().is_ok());
        let mut m3 = m.clone();
        m3.body_mut().push(b'z');
        prop_assert!(m3.body().ends_with(b"z"));
    }
}

/// Bodies are parsed eagerly on proxied traffic, so what is modelled of a
/// url-encoded one is bounded (review 2026-12-22, QA-PX-3).
#[test]
fn form_body_parameters_are_capped() {
    use super::parse::MAX_BODY_PARAMS;
    let head = b"HTTP/1.1 200 OK\r\nContent-Type: application/x-www-form-urlencoded\r\n\r\n";
    for piece in [&b"a&"[..], b"&"] {
        let mut raw = head.to_vec();
        raw.extend_from_slice(&piece.repeat(200_000));
        let msg = HttpMessage::response(raw);
        let p = msg.parsed();
        assert!(p.body_params_truncated);
        assert!(p.body_params.len() <= MAX_BODY_PARAMS);
        assert!(p.body_param_separators.len() <= MAX_BODY_PARAMS);
        assert_eq!(
            msg.body().len(),
            piece.len() * 200_000,
            "every byte is kept"
        );
    }
    // Exactly the cap is not cut.
    let mut raw = head.to_vec();
    raw.extend_from_slice(&b"a&".repeat(MAX_BODY_PARAMS - 1));
    raw.extend_from_slice(b"last=1");
    let msg = HttpMessage::response(raw);
    assert!(!msg.parsed().body_params_truncated);
    assert_eq!(msg.body_params().len(), MAX_BODY_PARAMS);
}
