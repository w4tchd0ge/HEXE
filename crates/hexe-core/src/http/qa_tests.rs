//! QA review tests [C1]: span exactness at parser edge cases, the exact
//! token-aware selection gestures of spec §10, mutation semantics, and a
//! linear-time guard for large messages.

use super::*;

fn req(s: &str) -> HttpMessage {
    HttpMessage::request(s.as_bytes().to_vec())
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

fn rl(m: &HttpMessage) -> RequestLine {
    m.request_line()
        .cloned()
        .unwrap_or_else(|| panic!("request line"))
}

/// Offset of the `n`th occurrence (0-based) of `needle` in `m`, plus `delta`.
fn off(m: &HttpMessage, needle: &str, n: usize, delta: usize) -> usize {
    let hay = m.as_bytes();
    let nb = needle.as_bytes();
    let pos = (0..=hay.len().saturating_sub(nb.len()))
        .filter(|&i| hay.get(i..i + nb.len()) == Some(nb))
        .nth(n)
        .unwrap_or_else(|| panic!("{needle:?} #{n} not found"));
    pos + delta
}

/// Kind and text of the token under `offset`.
fn tok(m: &HttpMessage, offset: usize) -> Option<(TokenKind, String)> {
    m.token_at(offset).map(|tk| (tk.kind, t(m, tk.span)))
}

/// Successive `expand_selection` results starting from `sel`.
fn expansions(m: &HttpMessage, mut sel: Span, steps: usize) -> Vec<String> {
    let mut out = Vec::new();
    for _ in 0..steps {
        let next = m.expand_selection(sel);
        if next == sel {
            break;
        }
        out.push(t(m, next));
        sel = next;
    }
    out
}

/// The E1 gesture: double-click selects the token under the pointer, then
/// each further expand grows the selection.
fn double_click_then_expand(m: &HttpMessage, offset: usize, steps: usize) -> Vec<String> {
    let first = m
        .token_at(offset)
        .unwrap_or_else(|| panic!("no token at {offset}"));
    let mut out = vec![t(m, first.span)];
    out.extend(expansions(m, first.span, steps));
    out
}

const FORM: &str = "POST /shop/cart/items?ref=home&utm=x HTTP/1.1\r\n\
Host: shop.example\r\n\
Cookie: sid=deadbeef==; pref=dark\r\n\
Content-Type: application/x-www-form-urlencoded\r\n\
\r\n\
item=widget&qty=12";

// ---- spec §10 gestures, clicked mid-token -----------------------------------

#[test]
fn gesture_cookie_value_middle_selects_whole_value() {
    let m = req(FORM);
    let o = off(&m, "deadbeef", 0, 3);
    assert_eq!(
        tok(&m, o),
        Some((TokenKind::CookieValue, "deadbeef==".into()))
    );
    // The trailing `=` padding is part of the value.
    assert_eq!(
        tok(&m, off(&m, "==;", 0, 1)),
        Some((TokenKind::CookieValue, "deadbeef==".into()))
    );
    assert_eq!(
        double_click_then_expand(&m, o, 6),
        vec![
            "deadbeef==".to_string(),
            "sid=deadbeef==; pref=dark".into(),
            "Cookie: sid=deadbeef==; pref=dark".into(),
            "Host: shop.example\r\nCookie: sid=deadbeef==; pref=dark\r\n\
             Content-Type: application/x-www-form-urlencoded\r\n"
                .into(),
            FORM.into(),
        ]
    );
    // A cursor (empty selection) expands the same way.
    assert_eq!(
        expansions(&m, Span::empty(o), 1),
        vec!["deadbeef==".to_string()]
    );
}

#[test]
fn gesture_cookie_name_selects_whole_name() {
    let m = req(FORM);
    assert_eq!(
        tok(&m, off(&m, "pref", 0, 2)),
        Some((TokenKind::CookieName, "pref".into()))
    );
}

#[test]
fn gesture_query_param_name_and_value() {
    let m = req(FORM);
    assert_eq!(
        tok(&m, off(&m, "ref=", 0, 1)),
        Some((TokenKind::QueryParamName, "ref".into()))
    );
    assert_eq!(
        tok(&m, off(&m, "home", 0, 2)),
        Some((TokenKind::QueryParamValue, "home".into()))
    );
    // Delimiters are not part of any token.
    assert_eq!(tok(&m, off(&m, "=home", 0, 0)), None);
    assert_eq!(tok(&m, off(&m, "&utm", 0, 0)), None);
    let start_line = "POST /shop/cart/items?ref=home&utm=x HTTP/1.1";
    assert_eq!(
        double_click_then_expand(&m, off(&m, "home", 0, 2), 4),
        vec![
            "home".to_string(),
            start_line.into(),
            format!("{start_line}\r\n"),
            FORM.into(),
        ]
    );
}

#[test]
fn gesture_body_param_name_and_value() {
    let m = req(FORM);
    assert_eq!(
        tok(&m, off(&m, "item=", 0, 2)),
        Some((TokenKind::BodyParamName, "item".into()))
    );
    assert_eq!(
        tok(&m, off(&m, "widget", 0, 3)),
        Some((TokenKind::BodyParamValue, "widget".into()))
    );
    assert_eq!(
        tok(&m, off(&m, "12", 0, 1)),
        Some((TokenKind::BodyParamValue, "12".into()))
    );
    // Single-line body: line and section coincide, so one step is skipped.
    assert_eq!(
        double_click_then_expand(&m, off(&m, "widget", 0, 3), 4),
        vec![
            "widget".to_string(),
            "item=widget&qty=12".into(),
            FORM.into()
        ]
    );
}

#[test]
fn gesture_header_value_selects_whole_trimmed_value() {
    let m = req("GET / HTTP/1.1\r\nUser-Agent:   Mozilla/5.0 (X11; Linux)  \r\n\r\n");
    let o = off(&m, "(X11", 0, 2);
    assert_eq!(
        tok(&m, o),
        Some((TokenKind::HeaderValue, "Mozilla/5.0 (X11; Linux)".into()))
    );
    assert_eq!(
        double_click_then_expand(&m, o, 1),
        vec![
            "Mozilla/5.0 (X11; Linux)".to_string(),
            "User-Agent:   Mozilla/5.0 (X11; Linux)  ".into(),
        ]
    );
    assert_eq!(
        tok(&m, off(&m, "Agent", 0, 1)),
        Some((TokenKind::HeaderName, "User-Agent".into()))
    );
}

#[test]
fn gesture_path_segment_selects_segment() {
    let m = req(FORM);
    assert_eq!(
        tok(&m, off(&m, "cart", 0, 2)),
        Some((TokenKind::PathSegment, "cart".into()))
    );
    assert_eq!(
        tok(&m, off(&m, "items", 0, 4)),
        Some((TokenKind::PathSegment, "items".into()))
    );
    assert_eq!(tok(&m, off(&m, "/cart", 0, 0)), None);
}

#[test]
fn gesture_line_then_region_in_multiline_body() {
    let m = req("POST / HTTP/1.1\r\nContent-Type: text/plain\r\n\r\nalpha beta\r\ngamma\n");
    let o = off(&m, "beta", 0, 1);
    assert_eq!(m.line_at(o).map(|s| t(&m, s)), Some("alpha beta".into()));
    assert_eq!(t(&m, m.section_at(o)), "alpha beta\r\ngamma\n");
    assert_eq!(
        expansions(&m, Span::empty(o), 2),
        vec!["alpha beta".to_string(), "alpha beta\r\ngamma\n".into()]
    );
    let o = off(&m, "gamma", 0, 1);
    assert_eq!(m.line_at(o).map(|s| t(&m, s)), Some("gamma".into()));
}

// ---- parser leniency vs. correctness ----------------------------------------

#[test]
fn header_value_trimming_is_tabs_and_spaces_only() {
    let m = req("GET / HTTP/1.1\r\nX-A:\t v \t\r\nX-B:v\r\n\r\n");
    let h = m.headers();
    assert_eq!(t(&m, h[0].value), "v");
    assert_eq!(t(&m, h[0].separator.unwrap_or_default()), ":\t ");
    assert_eq!(t(&m, h[1].value), "v");
    assert_eq!(t(&m, h[1].separator.unwrap_or_default()), ":");
}

#[test]
fn whitespace_before_colon_is_separator_not_name() {
    let m = req("GET / HTTP/1.1\r\nHost \t: x\r\n\r\n");
    let h = m.headers()[0];
    assert_eq!(t(&m, h.name), "Host");
    assert_eq!(t(&m, h.separator.unwrap_or_default()), " \t: ");
    assert_eq!(m.header_value("host"), Some(&b"x"[..]));
}

#[test]
fn mixed_line_endings_are_recorded_per_line() {
    let m = req("GET / HTTP/1.1\nA: 1\r\nB: 2\n\r\nbody");
    let p = m.parsed();
    assert_eq!(p.line_ending_style, LineEndingStyle::Mixed);
    assert_eq!(p.start_line.line_ending, LineEnding::Lf);
    assert_eq!(p.headers[0].line_ending, LineEnding::Crlf);
    assert_eq!(p.headers[1].line_ending, LineEnding::Lf);
    assert_eq!(t(&m, p.blank_line.unwrap_or_default()), "\r\n");
    assert_eq!(m.body(), b"body");
    assert_eq!(m.preferred_line_ending(), LineEnding::Lf);
}

#[test]
fn lone_cr_is_line_content_not_a_terminator() {
    let m = req("GET / HTTP/1.1\r\nA: 1\r2\r\n\r\n");
    assert_eq!(m.headers().len(), 1);
    assert_eq!(m.header_value("a"), Some(&b"1\r2"[..]));
}

#[test]
fn missing_blank_line_with_lf_only() {
    let m = req("GET / HTTP/1.1\nHost: h\n");
    assert!(m.parsed().blank_line.is_none());
    assert_eq!(m.body_span(), Span::empty(m.len()));
    assert_eq!(m.header_value("host"), Some(&b"h"[..]));
}

#[test]
fn asterisk_form_target() {
    let m = req("OPTIONS * HTTP/1.1\r\nHost: h\r\n\r\n");
    let r = rl(&m);
    assert_eq!(r.target.map(|s| t(&m, s)), Some("*".into()));
    assert_eq!(t(&m, r.path), "*");
    assert!(r.query.is_none());
    assert!(r.authority.is_none());
}

#[test]
fn absolute_form_without_path_and_with_query() {
    let m = req("GET http://user@h:8080?x=1#f HTTP/1.1\r\n\r\n");
    let r = rl(&m);
    assert_eq!(r.scheme.map(|s| t(&m, s)), Some("http".into()));
    assert_eq!(r.authority.map(|s| t(&m, s)), Some("user@h:8080".into()));
    assert!(r.path.is_empty());
    assert!(r.path_segments.is_empty());
    assert_eq!(
        names_values(&m, &r.query_params),
        vec![("x".into(), Some("1".into()))]
    );
    assert_eq!(r.fragment.map(|s| t(&m, s)), Some("f".into()));
}

#[test]
fn connect_case_insensitive_and_origin_form_fallback() {
    let m = req("connect h:443 HTTP/1.1\r\n\r\n");
    let r = rl(&m);
    assert_eq!(r.authority.map(|s| t(&m, s)), Some("h:443".into()));
    assert!(r.path_segments.is_empty());
    let m = req("CONNECT /x HTTP/1.1\r\n\r\n");
    let r = rl(&m);
    assert!(r.authority.is_none());
    assert_eq!(t(&m, r.path), "/x");
}

#[test]
fn query_edge_cases() {
    // `?` only: an empty query, no params.
    let m = req("GET /p? HTTP/1.1\r\n\r\n");
    let r = rl(&m);
    assert_eq!(r.query, Some(Span::empty(off(&m, "?", 0, 1))));
    assert!(r.query_params.is_empty());
    // Fragment before any `?`: the `?` belongs to the fragment.
    let m = req("GET /p#a?b=1 HTTP/1.1\r\n\r\n");
    let r = rl(&m);
    assert!(r.query.is_none());
    assert_eq!(r.fragment.map(|s| t(&m, s)), Some("a?b=1".into()));
    // `;` does not split query params; `%26` is not a separator.
    let m = req("GET /p?a=1;b=2&c=x%26y=z HTTP/1.1\r\n\r\n");
    assert_eq!(
        names_values(&m, m.query_params()),
        vec![
            ("a".into(), Some("1;b=2".into())),
            ("c".into(), Some("x%26y=z".into())),
        ]
    );
    // A second `?` is part of the value.
    let m = req("GET /p?a=?b HTTP/1.1\r\n\r\n");
    assert_eq!(
        names_values(&m, m.query_params()),
        vec![("a".into(), Some("?b".into()))]
    );
    // `;` in the path stays in its segment (matrix params).
    let m = req("GET /a;jsessionid=1/b HTTP/1.1\r\n\r\n");
    let segs: Vec<String> = rl(&m).path_segments.iter().map(|s| t(&m, *s)).collect();
    assert_eq!(segs, vec!["a;jsessionid=1", "b"]);
}

#[test]
fn cookie_edge_cases() {
    let m = req("GET / HTTP/1.1\r\nCookie: a=\"x y\";b=2 ;  =v; c=; d\r\n\r\n");
    let pairs: Vec<Param> = m.cookies().iter().map(|c| c.pair).collect();
    assert_eq!(
        names_values(&m, &pairs),
        vec![
            ("a".into(), Some("\"x y\"".into())),
            ("b".into(), Some("2".into())),
            ("".into(), Some("v".into())),
            ("c".into(), Some("".into())),
            ("d".into(), None),
        ]
    );
    assert_eq!(
        tok(&m, off(&m, "=v", 0, 1)),
        Some((TokenKind::CookieValue, "v".into()))
    );
}

#[test]
fn multiple_cookie_headers_are_all_parsed_with_their_header_index() {
    let m = req("GET / HTTP/1.1\r\nCookie: a=1\r\nHost: h\r\ncookie: b=2; c=3\r\n\r\n");
    let got: Vec<(usize, String)> = m
        .cookies()
        .iter()
        .map(|c| (c.header_index, t(&m, c.pair.name)))
        .collect();
    assert_eq!(got, vec![(0, "a".into()), (2, "b".into()), (2, "c".into())]);
    assert_eq!(
        tok(&m, off(&m, "c=3", 0, 2)),
        Some((TokenKind::CookieValue, "3".into()))
    );
}

#[test]
fn folded_cookie_header_does_not_leak_line_break_into_names() {
    let m = req("GET / HTTP/1.1\r\nCookie: a=1;\r\n b=2\r\n\r\n");
    let pairs: Vec<Param> = m.cookies().iter().map(|c| c.pair).collect();
    assert_eq!(
        names_values(&m, &pairs),
        vec![
            ("a".into(), Some("1".into())),
            ("b".into(), Some("2".into()))
        ]
    );
}

// ---- mutation ---------------------------------------------------------------

#[test]
fn set_header_inserts_crlf_verbatim_for_injection_tests() {
    let mut m = req("GET / HTTP/1.1\r\nX-A: 1\r\n\r\n");
    assert!(m.set_header("X-A", b"1\r\nX-Injected: yes").is_ok());
    assert_eq!(
        m.as_bytes(),
        b"GET / HTTP/1.1\r\nX-A: 1\r\nX-Injected: yes\r\n\r\n"
    );
    assert_eq!(m.header_value("x-injected"), Some(&b"yes"[..]));
}

#[test]
fn mutations_invalidate_every_cached_view() {
    let mut m = req("GET /a?x=1 HTTP/1.1\r\nCookie: s=1\r\n\r\n");
    let _ = (m.tokens().len(), m.regions().len(), m.cookies().len());
    assert!(m.set_header("Cookie", b"s=22; t=3").is_ok());
    assert_eq!(m.cookies().len(), 2);
    assert_eq!(
        tok(&m, off(&m, "22", 0, 1)),
        Some((TokenKind::CookieValue, "22".into()))
    );
    assert_eq!(m.regions().last().map(|(s, _)| s.end), Some(m.len()));
    assert!(m.remove_header("cookie").is_ok());
    assert!(m.cookies().is_empty());
    m.body_mut().extend_from_slice(b"q=1");
    assert_eq!(m.body(), b"q=1");
    assert_eq!(m.regions().last().map(|(s, _)| s.end), Some(m.len()));
}

#[test]
fn replace_spans_applies_batch_against_original_offsets() {
    let mut m = req("GET /a?x=1&y=2 HTTP/1.1\r\n\r\n");
    let vals: Vec<Span> = m.query_params().iter().filter_map(|p| p.value).collect();
    assert!(m
        .replace_spans(vec![(vals[1], b"BB".to_vec()), (vals[0], b"AAA".to_vec())])
        .is_ok());
    assert_eq!(m.as_bytes(), b"GET /a?x=AAA&y=BB HTTP/1.1\r\n\r\n");
    let overlapping = vec![(Span::new(0, 3), Vec::new()), (Span::new(2, 4), Vec::new())];
    assert!(matches!(
        m.replace_spans(overlapping),
        Err(HttpError::OverlappingEdits { .. })
    ));
}

#[test]
fn content_length_with_transfer_encoding_is_left_alone() {
    let raw =
        "POST / HTTP/1.1\r\nContent-Length: 99\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n";
    let m = req(raw);
    let u = m
        .with_updated_content_length()
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(u.as_bytes(), raw.as_bytes());
}

#[test]
fn content_length_duplicates_collapse_to_first_position() {
    let m = req("POST / HTTP/1.1\r\ncontent-length: 1\r\nHost: h\r\nContent-Length: 2\r\n\r\nabc");
    let u = m
        .with_updated_content_length()
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        u.as_bytes(),
        b"POST / HTTP/1.1\r\ncontent-length: 3\r\nHost: h\r\n\r\nabc"
    );
}

#[test]
fn content_length_empty_body() {
    let m = req("GET / HTTP/1.1\r\nHost: h\r\n\r\n");
    let u = m
        .with_updated_content_length()
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(u, m);
    let m = req("POST / HTTP/1.1\r\nContent-Length: 5\r\n\r\n");
    let u = m
        .with_updated_content_length()
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        u.as_bytes(),
        b"POST / HTTP/1.1\r\nContent-Length: 0\r\n\r\n"
    );
    // Bytes, not chars.
    let m = req("POST / HTTP/1.1\r\n\r\n\u{e9}");
    let u = m
        .with_updated_content_length()
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(u.header_value("content-length"), Some(&b"2"[..]));
}

// ---- performance ------------------------------------------------------------

/// Parsing, token lookup and edits must scale linearly. Budgets are generous
/// so the test is stable on slow CI, but a quadratic blow-up at these sizes
/// would take minutes.
#[test]
fn large_bodies_parse_and_lookup_in_linear_time() {
    use std::time::Duration;
    let budget = Duration::from_secs(if cfg!(debug_assertions) { 20 } else { 3 });

    let mut ten_mb = b"POST /u HTTP/1.1\r\nContent-Type: application/octet-stream\r\n\r\n".to_vec();
    ten_mb.resize(ten_mb.len() + 10 * 1024 * 1024, b'A');
    let mut form =
        b"POST /f HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded\r\n\r\n".to_vec();
    for i in 0..50_000 {
        if i > 0 {
            form.push(b'&');
        }
        form.extend_from_slice(format!("p{i}=v{i}").as_bytes());
    }

    let started = crate::test_clock::Work::start();
    let big = HttpMessage::request(ten_mb);
    assert_eq!(big.body().len(), 10 * 1024 * 1024);
    let mid = big.body_span().start + 5 * 1024 * 1024;
    let _ = (
        big.token_at(mid),
        big.line_at(mid),
        big.expand_selection(Span::empty(mid)),
    );

    let f = HttpMessage::request(form);
    assert_eq!(f.body_params().len(), 50_000);
    // method, 1 path segment, version, header name+value, 2 per param.
    assert_eq!(f.tokens().len(), 5 + 100_000);
    // A burst of hover lookups, as E1 would issue on mouse-move.
    let body = f.body_span();
    for k in 0..1_000 {
        let _ = f.token_at(body.start + (k * 997) % body.len());
    }
    let mut sel = Span::empty(body.end - 2);
    for _ in 0..4 {
        sel = f.expand_selection(sel);
    }
    let edited = f
        .with_updated_content_length()
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(edited.body_params().len(), 50_000);
    let elapsed = started.cpu();
    assert!(elapsed < budget, "took {elapsed:?}");
}

// ---- properties: oracle round-trip and token structure ----------------------

/// Components of a well-formed request, rendered with known boundaries so the
/// parsed spans can be checked against the generator (an oracle, not just
/// "in bounds").
#[derive(Debug, Clone)]
struct Spec {
    method: String,
    segments: Vec<String>,
    query: Vec<(String, String)>,
    headers: Vec<(String, String)>,
    cookies: Vec<(String, String)>,
    body_params: Vec<(String, String)>,
    lf_only: bool,
}

fn word() -> impl Strategy<Value = String> {
    "[A-Za-z0-9_.%~-]{1,8}"
}

fn spec() -> impl Strategy<Value = Spec> {
    (
        "[A-Z]{1,7}",
        proptest::collection::vec(word(), 0..4),
        proptest::collection::vec((word(), "[A-Za-z0-9_.%~=-]{0,8}"), 0..4),
        proptest::collection::vec(("X-[A-Za-z0-9-]{1,8}", "[ -~]{0,12}"), 0..4),
        proptest::collection::vec((word(), "[A-Za-z0-9_.%~=\"-]{0,8}"), 0..4),
        proptest::collection::vec((word(), "[A-Za-z0-9_.%~=+-]{0,8}"), 0..4),
        any::<bool>(),
    )
        .prop_map(
            |(method, segments, query, headers, cookies, body_params, lf_only)| Spec {
                method,
                segments,
                query,
                headers,
                cookies,
                body_params,
                lf_only,
            },
        )
}

fn render(s: &Spec) -> String {
    let nl = if s.lf_only { "\n" } else { "\r\n" };
    let join = |ps: &[(String, String)], sep: &str| {
        ps.iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(sep)
    };
    let mut out = format!("{} /{}", s.method, s.segments.join("/"));
    if !s.query.is_empty() {
        out.push('?');
        out.push_str(&join(&s.query, "&"));
    }
    out.push_str(" HTTP/1.1");
    out.push_str(nl);
    for (k, v) in &s.headers {
        out.push_str(&format!("{k}: {v}{nl}"));
    }
    if !s.cookies.is_empty() {
        out.push_str(&format!("Cookie: {}{nl}", join(&s.cookies, "; ")));
    }
    out.push_str(&format!(
        "Content-Type: application/x-www-form-urlencoded{nl}{nl}"
    ));
    out.push_str(&join(&s.body_params, "&"));
    out
}

fn pairs_text(m: &HttpMessage, ps: &[Param]) -> Vec<(String, String)> {
    ps.iter()
        .map(|p| (t(m, p.name), p.value.map(|v| t(m, v)).unwrap_or_default()))
        .collect()
}

use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Every generated component comes back with exactly the right bytes.
    #[test]
    fn well_formed_requests_parse_to_their_components(s in spec()) {
        let m = req(&render(&s));
        prop_assert_eq!(m.method(), Some(s.method.as_bytes()));
        let r = rl(&m);
        let segs: Vec<String> = r.path_segments.iter().map(|x| t(&m, *x)).collect();
        prop_assert_eq!(&segs, &s.segments);
        prop_assert_eq!(pairs_text(&m, &r.query_params), s.query.clone());
        let user_headers: Vec<(String, String)> = m
            .headers()
            .iter()
            .take(s.headers.len())
            .map(|h| (t(&m, h.name), t(&m, h.value)))
            .collect();
        let expected: Vec<(String, String)> = s
            .headers
            .iter()
            .map(|(k, v)| (k.clone(), v.trim_matches([' ', '\t']).to_string()))
            .collect();
        prop_assert_eq!(user_headers, expected);
        let cookies: Vec<Param> = m.cookies().iter().map(|c| c.pair).collect();
        prop_assert_eq!(pairs_text(&m, &cookies), s.cookies.clone());
        prop_assert_eq!(pairs_text(&m, m.body_params()), s.body_params.clone());
        let style = if s.lf_only { LineEndingStyle::Lf } else { LineEndingStyle::Crlf };
        prop_assert_eq!(m.parsed().line_ending_style, style);
        // A double-click mid-value returns exactly that value (inside the
        // quotes of a quoted one, E1).
        for c in m.cookies() {
            if let Some(v) = c.pair.value.filter(|v| !v.is_empty()) {
                let got = m.token_at(v.start + v.len() / 2).map(|tk| (tk.kind, tk.span));
                let b = m.span_bytes(v);
                let quoted = b.len() > 2 && b.first() == Some(&b'"') && b.last() == Some(&b'"');
                let want = if quoted {
                    (TokenKind::CookieValueContent, Span::new(v.start + 1, v.end - 1))
                } else {
                    (TokenKind::CookieValue, v)
                };
                prop_assert_eq!(got, Some(want));
            }
        }
        for p in m.body_params() {
            if let Some(v) = p.value.filter(|v| !v.is_empty()) {
                let got = m.token_at(v.start + v.len() / 2).map(|tk| (tk.kind, tk.span));
                prop_assert_eq!(got, Some((TokenKind::BodyParamValue, v)));
            }
        }
    }

    /// Tokens form a laminar family (any two are disjoint or nested); E1's
    /// "innermost token" and F1's non-overlapping insertion points rely on it.
    #[test]
    fn tokens_nest_or_are_disjoint(
        s in spec(),
        noise in proptest::collection::vec(any::<u8>(), 0..16),
        at in any::<usize>(),
    ) {
        let mut raw = render(&s).into_bytes();
        let pos = at % (raw.len() + 1);
        let tail = raw.split_off(pos);
        raw.extend_from_slice(&noise);
        raw.extend_from_slice(&tail);
        for m in [HttpMessage::request(raw.clone()), HttpMessage::response(raw)] {
            let tks = m.tokens();
            for (i, a) in tks.iter().enumerate() {
                for b in tks.iter().skip(i + 1) {
                    prop_assert!(
                        !a.span.overlaps(b.span)
                            || a.span.encloses(b.span)
                            || b.span.encloses(a.span),
                        "{a:?} crosses {b:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn appending_at_the_end_reuses_the_buffer() {
    // QA-940: a single edit at the end of a uniquely-owned buffer is applied
    // in place, so appending one byte at a time is amortized O(1) rather than
    // reallocating and copying the whole buffer every call. Reallocations are
    // counted by watching the buffer's base pointer; a quadratic rebuild
    // would move it on (almost) every append.
    let mut m = req("POST / HTTP/1.1\r\n\r\n");
    let start = m.len();
    let mut last = m.raw().as_ptr();
    let mut reallocs = 0usize;
    for _ in 0..20_000 {
        let at = m.len();
        m.replace_span(Span::new(at, at), b"z").expect("append");
        let p = m.raw().as_ptr();
        if p != last {
            reallocs += 1;
            last = p;
        }
    }
    assert_eq!(m.len(), start + 20_000);
    assert!(m.as_bytes()[start..].iter().all(|b| *b == b'z'));
    // Amortized growth doubles capacity, so a handful of reallocations cover
    // 20k appends — nowhere near one per append.
    assert!(
        reallocs < 64,
        "reallocated {reallocs} times for 20000 appends"
    );
}

#[test]
fn in_place_append_matches_a_full_rebuild() {
    // The in-place fast path and the allocate-and-copy path must be
    // byte-identical. A clone held across each edit keeps `shared` non-unique,
    // forcing the rebuild path; `unique` takes the fast path throughout. Both
    // land on the same bytes.
    let mut unique = req("GET /a HTTP/1.1\r\nHost: h\r\n\r\nbody");
    let mut shared = unique.clone();
    for i in 0..500u32 {
        let bytes = format!("{i},");
        let at_u = unique.len();
        unique
            .replace_span(Span::new(at_u, at_u), bytes.as_bytes())
            .expect("append");
        let hold = shared.clone(); // outstanding clone: rebuild path
        let at_s = shared.len();
        shared
            .replace_span(Span::new(at_s, at_s), bytes.as_bytes())
            .expect("append");
        drop(hold);
    }
    assert_eq!(unique.as_bytes(), shared.as_bytes());
}
