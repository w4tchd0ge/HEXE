#![allow(clippy::unwrap_used, clippy::expect_used)]

use proptest::prelude::*;

use super::*;

fn req(s: &str) -> HttpMessage {
    HttpMessage::request(s.as_bytes().to_vec())
}

fn find(msg: &HttpMessage, needle: &str) -> Span {
    let hay = msg.as_bytes();
    let start = hay
        .windows(needle.len())
        .position(|w| w == needle.as_bytes())
        .unwrap();
    Span::new(start, start + needle.len())
}

fn point(msg: &HttpMessage, span: Span, encoding: Encoding) -> InsertionPoint {
    InsertionPoint::new(msg, span, Context::Custom, "p", encoding).unwrap()
}

/// True if `p`'s context is a JSON leaf value.
fn is_json(p: &InsertionPoint) -> bool {
    matches!(p.context, Context::BodyJsonValue(_))
}

/// True if `p`'s context is a header value.
fn is_header(p: &InsertionPoint) -> bool {
    matches!(p.context, Context::HeaderValue(_))
}

#[test]
fn validate_rejects_bounds_overlap_order_and_duplicates() {
    let buf = b"0123456789";
    assert!(validate(buf, &[Span::new(0, 2), Span::new(2, 4), Span::empty(10)]).is_ok());
    assert!(matches!(
        validate(buf, &[Span::new(5, 11)]),
        Err(InsertionError::OutOfBounds { len: 10, .. })
    ));
    assert!(matches!(
        validate(buf, &[Span::new(0, 3), Span::new(2, 4)]),
        Err(InsertionError::Overlap { .. })
    ));
    assert!(matches!(
        validate(buf, &[Span::new(4, 5), Span::new(0, 1)]),
        Err(InsertionError::Unsorted { .. })
    ));
    assert!(matches!(
        validate(buf, &[Span::empty(3), Span::empty(3)]),
        Err(InsertionError::Overlap { .. })
    ));
    // An empty point strictly inside another overlaps it.
    assert!(matches!(
        validate(buf, &[Span::new(2, 6), Span::empty(4)]),
        Err(InsertionError::Overlap { .. })
    ));
    // Empty point right before a non-empty one at the same offset is fine.
    assert!(validate(buf, &[Span::empty(2), Span::new(2, 4)]).is_ok());
}

#[test]
fn boundaries_respect_crlf_and_utf8() {
    let buf = "a\r\nb\u{e9}c\u{1F600}".as_bytes();
    assert!(is_boundary(buf, 0));
    assert!(is_boundary(buf, 1));
    assert!(!is_boundary(buf, 2)); // between CR and LF
    assert!(is_boundary(buf, 3));
    assert!(is_boundary(buf, 4)); // before é
    assert!(!is_boundary(buf, 5)); // inside é
    assert!(is_boundary(buf, 6));
    assert!(!is_boundary(buf, 8)); // inside the emoji
    assert!(is_boundary(buf, buf.len()));
    assert!(!is_boundary(buf, buf.len() + 1));
    // Invalid UTF-8 is per byte.
    assert!(is_boundary(b"\xc3\x28", 1));
    assert!(is_boundary(b"\x80\x80", 1));
    assert!(matches!(
        validate(buf, &[Span::new(5, 6)]),
        Err(InsertionError::NotOnBoundary { offset: 5, .. })
    ));
}

#[test]
fn set_sorts_validates_and_checks_base_values() {
    let msg = req("GET /a?x=1&y=2 HTTP/1.1\r\nHost: h\r\n\r\n");
    let x = point(&msg, find(&msg, "1"), Encoding::None);
    let y = point(&msg, find(&msg, "2"), Encoding::None);
    let set = InsertionPoints::new(&msg, vec![y.clone(), x.clone()]).unwrap();
    assert_eq!(set.as_slice(), &[x.clone(), y.clone()]);

    let mut set2 = InsertionPoints::new(&msg, vec![x.clone()]).unwrap();
    assert_eq!(set2.insert(&msg, y.clone()).unwrap(), 1);
    assert!(set2.insert(&msg, x.clone()).is_err());
    assert_eq!(set2.len(), 2);
    assert_eq!(set2.remove(0), Some(x.clone()));
    assert_eq!(set2.remove(5), None);

    let other = req("GET /a?x=9&y=2 HTTP/1.1\r\nHost: h\r\n\r\n");
    assert!(matches!(
        InsertionPoints::new(&other, vec![x]),
        Err(InsertionError::StaleTemplate { .. })
    ));
}

#[test]
fn build_request_encodes_and_replaces_in_one_pass() {
    let msg = req("POST /p?q=a HTTP/1.1\r\nHost: h\r\nContent-Length: 3\r\n\r\nb=c");
    let q = point(&msg, find(&msg, "q=a").offset_end(2), Encoding::UrlForm);
    let b = point(&msg, Span::new(msg.len() - 1, msg.len()), Encoding::UrlForm);
    let out = build_request(
        &msg,
        &[(&b, b"x y&z".as_slice()), (&q, b"1+1".as_slice())],
        BuildOptions::default(),
    )
    .unwrap();
    assert_eq!(
        out.as_bytes(),
        b"POST /p?q=1%2B1 HTTP/1.1\r\nHost: h\r\nContent-Length: 3\r\n\r\nb=x%20y%26z"
    );
    let out = build_request(
        &msg,
        &[(&b, b"x y&z".as_slice())],
        BuildOptions {
            update_content_length: true,
        },
    )
    .unwrap();
    assert!(out
        .as_bytes()
        .ends_with(b"Content-Length: 11\r\n\r\nb=x%20y%26z"));
    assert!(matches!(
        build_request(
            &msg,
            &[(&q, b"".as_slice()), (&q, b"".as_slice())],
            BuildOptions::default()
        ),
        Err(InsertionError::Overlap { .. })
    ));
}

trait SpanExt {
    fn offset_end(self, skip: usize) -> Span;
}
impl SpanExt for Span {
    /// The span minus its first `skip` bytes.
    fn offset_end(self, skip: usize) -> Span {
        Span::new(self.start + skip, self.end)
    }
}

/// `(context, name, base value)` of each discovered point.
fn described(d: &Discovery) -> Vec<(Context, String, String)> {
    d.points
        .iter()
        .map(|p| {
            (
                p.context.clone(),
                p.name.clone(),
                String::from_utf8_lossy(&p.base_value).into_owned(),
            )
        })
        .collect()
}

const DISCOVERY_REQ: &str = "POST /api/v1/item?id=7&flag HTTP/1.1\r\nHost: h\r\nUser-Agent: ua\r\n\
     Cookie: s=abc; t=\r\nContent-Type: application/x-www-form-urlencoded\r\n\
     Content-Length: 7\r\n\r\na=1&b=2";

/// Default discovery (Auto points, `ritual.md` §5): parameters, cookies and
/// path segments, but no header values.
#[test]
fn discovery_finds_params_cookies_path_but_no_headers() {
    let msg = req(DISCOVERY_REQ);
    let d = discover(&msg);
    let want = |k: Context, n: &str, v: &str| (k, n.to_owned(), v.to_owned());
    use Context as K;
    assert_eq!(
        described(&d),
        vec![
            want(K::PathSegment, "path[0]", "api"),
            want(K::PathSegment, "path[1]", "v1"),
            want(K::PathSegment, "path[2]", "item"),
            want(K::ParamValue, "id", "7"),
            want(K::CookieValue, "s", "abc"),
            want(K::CookieValue, "t", ""),
            want(K::BodyFormValue, "a", "1"),
            want(K::BodyFormValue, "b", "2"),
        ]
    );
    assert!(InsertionPoints::new(&msg, d.points.clone()).is_ok());
    assert_eq!(d.body_skipped, None);
    assert!(!d.multipart_truncated);
}

/// With headers turned on, header values join the set in span order.
#[test]
fn discovery_with_headers_adds_header_values() {
    let msg = req(DISCOVERY_REQ);
    let d = discover_with(
        &msg,
        DiscoverOptions {
            headers: true,
            host: false,
            structural: false,
        },
    );
    let got = described(&d);
    let ua = (
        Context::HeaderValue(HeaderClass::Standard),
        "User-Agent".to_owned(),
        "ua".to_owned(),
    );
    assert_eq!(got.get(4), Some(&ua), "{got:?}");
    assert_eq!(got.len(), discover(&msg).points.len() + 1);
    assert!(InsertionPoints::new(&msg, d.points.clone()).is_ok());
}

/// Regression (UX review request 10): a plain curl GET through a proxy
/// must not get `Proxy-Connection`, `Host` or other hop-by-hop headers as
/// points, with or without headers.
#[test]
fn discovery_never_marks_hop_by_hop_host_or_length() {
    let msg = req(
        "GET /a?q=1 HTTP/1.1\r\nHost: h\r\nUser-Agent: curl/8\r\nAccept: */*\r\n\
         Proxy-Connection: keep-alive\r\nConnection: keep-alive\r\nKeep-Alive: 5\r\n\
         TE: trailers\r\nTrailer: X\r\nUpgrade: h2c\r\nProxy-Authorization: Basic x\r\n\
         Content-Length: 0\r\nTransfer-Encoding: identity\r\n\r\n",
    );
    let names = |d: &Discovery| -> Vec<String> {
        d.points
            .iter()
            .filter(|p| is_header(p))
            .map(|p| p.name.to_ascii_lowercase())
            .collect()
    };
    assert!(names(&discover(&msg)).is_empty());
    assert_eq!(
        names(&discover_with(
            &msg,
            DiscoverOptions {
                headers: true,
                host: false,
                structural: false,
            }
        )),
        ["user-agent", "accept"]
    );
}

#[test]
fn discovery_json_values_and_build_escapes() {
    let msg = req("POST / HTTP/1.1\r\nContent-Type: application/json\r\n\r\n\
         {\"name\":\"bob\",\"n\":42,\"ok\":true,\"tags\":[\"x\"]}");
    let d = discover(&msg);
    let json: Vec<_> = d
        .points
        .iter()
        .filter(|p| is_json(p))
        .map(|p| (p.name.as_str(), p.base_value.as_slice(), p.encoding.clone()))
        .collect();
    assert_eq!(
        json,
        vec![
            ("name", b"bob".as_slice(), Encoding::JsonString),
            ("n", b"42".as_slice(), Encoding::None),
            ("ok", b"true".as_slice(), Encoding::None),
            ("json[3]", b"x".as_slice(), Encoding::JsonString),
        ]
    );
    let name = d.points.iter().find(|p| p.name == "name").unwrap();
    let out = build_request(
        &msg,
        &[(name, b"a\"}\n".as_slice())],
        BuildOptions::default(),
    )
    .unwrap();
    assert!(out
        .as_bytes()
        .ends_with(br#"{"name":"a\"}\n","n":42,"ok":true,"tags":["x"]}"#));
    // The escaped body is still valid JSON.
    assert!(serde_json::from_slice::<serde_json::Value>(out.body()).is_ok());
}

const MULTIPART: &str = "POST /up HTTP/1.1\r\nHost: h\r\n\
    Content-Type: multipart/form-data; boundary=XX\r\n\r\n\
    --XX\r\nContent-Disposition: form-data; name=\"user\"\r\n\r\nalice\r\n\
    --XX\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.txt\"\r\n\
    Content-Type: text/plain\r\n\r\nhello\r\n--XX--\r\n";

#[test]
fn multipart_points_replace_the_part_body_only() {
    let msg = req(MULTIPART);
    let d = discover(&msg);
    let parts: Vec<_> = d
        .points
        .iter()
        .filter(|p| matches!(p.context, Context::BodyMultipartValue))
        .collect();
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0].name, "user");
    assert_eq!(parts[0].base_value, b"alice");
    assert_eq!(parts[1].base_value, b"hello");
    let out = build_request(
        &msg,
        &[(parts[0], b"<x>".as_slice())],
        BuildOptions::default(),
    )
    .unwrap();
    let expected = MULTIPART.replace("alice", "<x>");
    assert_eq!(out.as_bytes(), expected.as_bytes());
    // The part headers survive: the payload never replaced `Param::span`.
    assert!(out
        .to_text_lossy()
        .contains("Content-Disposition: form-data; name=\"user\"\r\n\r\n<x>\r\n"));
}

#[test]
fn multipart_truncation_is_surfaced() {
    let mut body = String::new();
    for i in 0..(crate::http::multipart::MAX_PARTS + 5) {
        body.push_str(&format!(
            "--B\r\nContent-Disposition: form-data; name=\"p{i}\"\r\n\r\nv\r\n"
        ));
    }
    body.push_str("--B--\r\n");
    let msg = req(&format!(
        "POST / HTTP/1.1\r\nContent-Type: multipart/form-data; boundary=B\r\n\r\n{body}"
    ));
    let d = discover(&msg);
    assert!(d.multipart_truncated);
    assert_eq!(
        d.points
            .iter()
            .filter(|p| matches!(p.context, Context::BodyMultipartValue))
            .count(),
        crate::http::multipart::MAX_PARTS
    );
}

#[test]
fn chunked_and_encoded_bodies_are_skipped() {
    let msg = req("POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\
         Content-Type: application/x-www-form-urlencoded\r\n\r\n3\r\na=1\r\n0\r\n\r\n");
    let d = discover(&msg);
    assert_eq!(d.body_skipped, Some(BodySkip::Chunked));
    assert!(d
        .points
        .iter()
        .all(|p| !matches!(p.context, Context::BodyFormValue)));
    let msg = req(
        "POST / HTTP/1.1\r\nContent-Encoding: gzip\r\nContent-Type: application/json\r\n\r\n{\"a\":1}",
    );
    assert_eq!(discover(&msg).body_skipped, Some(BodySkip::Encoded));
}

#[test]
fn from_selection_recognises_tokens() {
    let msg = req("GET /a/b?q=1 HTTP/1.1\r\nHost: h\r\nCookie: s=xyz\r\n\r\n");
    let p = InsertionPoint::from_selection(&msg, find(&msg, "xyz")).unwrap();
    assert_eq!(
        (p.context.clone(), p.name.as_str()),
        (Context::CookieValue, "s")
    );
    assert_eq!(p.encoding, Encoding::Cookie);
    let p = InsertionPoint::from_selection(&msg, find(&msg, "b?").offset_end(0)).unwrap();
    assert_eq!(p.context, Context::Custom);
    assert_eq!(p.encoding, Encoding::url_chars(DEFAULT_URL_ENCODE_CHARS));
    let host = find(&msg, "Host: h").offset_end(6);
    let p = InsertionPoint::from_selection(&msg, host).unwrap();
    // The Host header is its own address for Host injection.
    assert_eq!(p.context, Context::HeaderHost);
    let p = InsertionPoint::from_selection(&msg, Span::empty(3)).unwrap();
    assert_eq!(p.context, Context::Custom);
    assert!(InsertionPoint::from_selection(&msg, Span::new(0, 999)).is_err());
}

#[test]
fn insertion_point_serde_round_trip() {
    let msg = req("GET /?a=1 HTTP/1.1\r\n\r\n");
    let p = discover(&msg).points.into_iter().last().unwrap();
    let json = serde_json::to_string(&p).unwrap();
    assert_eq!(serde_json::from_str::<InsertionPoint>(&json).unwrap(), p);
}

/// Reference: are these spans a valid set for a buffer of `len` ASCII bytes?
fn reference_valid(len: usize, spans: &[(usize, usize)]) -> bool {
    spans.iter().all(|&(s, e)| s <= e && e <= len)
        && spans.windows(2).all(|w| {
            let (a, b) = (w[0], w[1]);
            b.0 >= a.0 && b.0 >= a.1 && (a != b)
        })
}

proptest! {
    #[test]
    fn validate_matches_reference(
        len in 0usize..40,
        raw in prop::collection::vec((0usize..45, 0usize..45), 0..6),
    ) {
        let spans: Vec<(usize, usize)> = raw.iter().map(|&(a, b)| (a.min(b), a.max(b))).collect();
        let buf = vec![b'a'; len];
        let as_spans: Vec<Span> = spans.iter().map(|&(s, e)| Span::new(s, e)).collect();
        prop_assert_eq!(validate(&buf, &as_spans).is_ok(), reference_valid(len, &spans));
    }

    #[test]
    fn build_request_is_byte_exact(
        body in prop::collection::vec(any::<u8>(), 0..64),
        cuts in prop::collection::btree_set(0usize..64, 0..8),
        payloads in prop::collection::vec(prop::collection::vec(any::<u8>(), 0..6), 4),
    ) {
        // Raw bytes: every offset is a boundary unless it splits CRLF/UTF-8,
        // so use a body without CR and with only ASCII.
        let body: Vec<u8> = body.into_iter().map(|b| b'a' + b % 26).collect();
        let msg = HttpMessage::request(body.clone());
        let cuts: Vec<usize> = cuts.into_iter().filter(|&c| c <= body.len()).collect();
        let spans: Vec<Span> = cuts.chunks(2).filter(|c| c.len() == 2).map(|c| Span::new(c[0], c[1])).collect();
        let points: Vec<InsertionPoint> = spans.iter().map(|&s| point(&msg, s, Encoding::None)).collect();
        let assignments: Vec<(&InsertionPoint, &[u8])> = points
            .iter()
            .zip(payloads.iter().cycle())
            .map(|(p, v)| (p, v.as_slice()))
            .collect();
        let out = build_request(&msg, &assignments, BuildOptions::default()).unwrap();
        // Reference splice.
        let mut expect = Vec::new();
        let mut pos = 0;
        for (p, v) in &assignments {
            expect.extend_from_slice(&body[pos..p.span.start]);
            expect.extend_from_slice(v);
            pos = p.span.end;
        }
        expect.extend_from_slice(&body[pos..]);
        prop_assert_eq!(out.as_bytes(), expect.as_slice());
    }

    #[test]
    fn json_escape_round_trips_through_a_json_parser(s in "\\PC{0,20}|[\\x00-\\x1f\"\\\\]{0,8}") {
        let escaped = Encoding::JsonString.apply(s.as_bytes());
        let mut doc = b"\"".to_vec();
        doc.extend_from_slice(&escaped);
        doc.push(b'"');
        let back: String = serde_json::from_slice(&doc).unwrap();
        prop_assert_eq!(back, s);
    }
}

// ---- QA review additions (F1) ------------------------------------------------

/// Reference percent-decoder for the encoding round-trip properties.
fn percent_decode(s: &[u8]) -> Vec<u8> {
    let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() {
        if s[i] == b'%' && i + 2 < s.len() {
            if let (Some(h), Some(l)) = (hex(s[i + 1]), hex(s[i + 2])) {
                out.push(h << 4 | l);
                i += 3;
                continue;
            }
        }
        out.push(s[i]);
        i += 1;
    }
    out
}

/// The points with their encoding switched off.
fn raw_encoding(set: &InsertionPoints) -> Vec<InsertionPoint> {
    set.iter()
        .map(|p| InsertionPoint {
            encoding: Encoding::None,
            ..p.clone()
        })
        .collect()
}

#[test]
fn nested_json_and_arrays_are_discovered_with_names() {
    let msg = req("POST / HTTP/1.1\r\nContent-Type: application/json\r\n\r\n\
         {\"a\":{\"b\":[1,\"two\",{\"c\":null}],\"d\":\"\\\"q\\\\\"},\"e\":[[-1.5e3]]}");
    let d = discover(&msg);
    let json: Vec<_> = d
        .points
        .iter()
        .filter(|p| is_json(p))
        .map(|p| (p.name.as_str(), p.base_value.as_slice()))
        .collect();
    assert_eq!(
        json,
        vec![
            ("json[0]", b"1".as_slice()),
            ("json[1]", b"two".as_slice()),
            ("c", b"null".as_slice()),
            ("d", br#"\"q\\"#.as_slice()),
            ("json[4]", b"-1.5e3".as_slice()),
        ]
    );
    // Every discovered string point builds a valid JSON document with a
    // hostile payload.
    for p in d.points.iter().filter(|p| is_json(p)) {
        let out = build_request(
            &msg,
            &[(p, b"\"]}\\\x00\x1f".as_slice())],
            BuildOptions::default(),
        )
        .unwrap();
        if p.encoding == Encoding::JsonString {
            assert!(
                serde_json::from_slice::<serde_json::Value>(out.body()).is_ok(),
                "{}",
                out.to_text_lossy()
            );
        }
    }
}

#[test]
fn unterminated_json_string_ending_in_escaped_quote_keeps_the_escape() {
    // `"ab\"` at the end of the body: the final quote is escaped, so the
    // string is unterminated and the value runs to the end.
    let msg = req("POST / HTTP/1.1\r\nContent-Type: application/json\r\n\r\n{\"k\":\"ab\\\"");
    let d = discover(&msg);
    let p = d
        .points
        .iter()
        .find(|p| is_json(p))
        .expect("unterminated string is still a point");
    assert_eq!(p.base_value, b"ab\\\"");
    // A closed string ending in an escaped backslash keeps both.
    let msg = req("POST / HTTP/1.1\r\nContent-Type: application/json\r\n\r\n{\"k\":\"ab\\\\\"}");
    let d = discover(&msg);
    let p = d.points.iter().find(|p| is_json(p)).unwrap();
    assert_eq!(p.base_value, b"ab\\\\");
}

#[test]
fn cookie_and_query_discovery_with_odd_separators() {
    let msg = req("GET /a;x=1/b?u=1&&v=&w&=z HTTP/1.1\r\nHost: h\r\n\
         Cookie: s=1; t=; =v;  sp = x \r\nX-A: 1\r\n\r\n");
    let d = discover_with(
        &msg,
        DiscoverOptions {
            headers: true,
            host: false,
            structural: false,
        },
    );
    let names: Vec<_> = d
        .points
        .iter()
        .map(|p| (p.context.clone(), p.name.as_str(), p.base_value.clone()))
        .collect();
    // Host and Cookie headers are never points; cookie values are.
    assert!(!names
        .iter()
        .any(|(k, n, _)| matches!(k, Context::HeaderValue(_))
            && (n.eq_ignore_ascii_case("host") || n.eq_ignore_ascii_case("cookie"))));
    assert!(names.contains(&(Context::CookieValue, "s", b"1".to_vec())));
    assert!(names.contains(&(Context::ParamValue, "u", b"1".to_vec())));
    assert!(names.contains(&(Context::ParamValue, "v", b"".to_vec())));
    // `X-A` is a non-registered header, so it is classified custom.
    assert!(names.contains(&(
        Context::HeaderValue(HeaderClass::Custom),
        "X-A",
        b"1".to_vec()
    )));
    // The whole set is valid and builds the identity with base values
    // (inserted raw: base values are wire bytes, already encoded).
    let set = InsertionPoints::new(&msg, d.points.clone()).unwrap();
    let raw_points = raw_encoding(&set);
    let id: Vec<(&InsertionPoint, &[u8])> = raw_points
        .iter()
        .map(|p| (p, p.base_value.as_slice()))
        .collect();
    assert!(matches!(
        build_request(&msg, &id, BuildOptions::default()),
        Ok(ref m) if m.as_bytes() == msg.as_bytes()
    ));
}

#[test]
fn stale_points_are_refused_by_build() {
    let msg = req("GET /?q=seed HTTP/1.1\r\n\r\n");
    let p = point(&msg, find(&msg, "seed"), Encoding::None);
    let edited = req("GET /?q=SEED HTTP/1.1\r\n\r\n");
    assert!(matches!(
        build_request(&edited, &[(&p, b"x".as_slice())], BuildOptions::default()),
        Err(InsertionError::StaleTemplate { .. })
    ));
    let shorter = req("GET / HTTP/1.1");
    assert!(build_request(&shorter, &[(&p, b"x".as_slice())], BuildOptions::default()).is_err());
    // The same point twice is an overlap, not a double splice.
    assert!(matches!(
        build_request(
            &msg,
            &[(&p, b"a".as_slice()), (&p, b"b".as_slice())],
            BuildOptions::default()
        ),
        Err(InsertionError::Overlap { .. })
    ));
}

fn any_request() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        prop::collection::vec(any::<u8>(), 0..200),
        (
            "(GET|POST) /[a-z/;=%]{0,12}(\\?[a-z=&;%]{0,16})? HTTP/1\\.1",
            prop::collection::vec("[A-Za-z-]{1,8}: [ -~]{0,16}", 0..4),
            prop_oneof![
                Just("Content-Type: application/json".to_string()),
                Just("Content-Type: application/x-www-form-urlencoded".to_string()),
                Just("Content-Type: multipart/form-data; boundary=b".to_string()),
                Just("Cookie: a=1; b=\"2\"; c".to_string()),
            ],
            prop_oneof![
                "[\\[\\]{}\":,0-9a-z\\\\ ]{0,40}",
                "(--b\r\nContent-Disposition: form-data; name=\"[a-z]{1,3}\"\r\n\r\n[a-z\r\n]{0,8}\r\n){0,3}(--b--)?",
                "[a-z=&%+]{0,30}",
            ],
        )
            .prop_map(|(line, headers, ct, body)| {
                let mut s = line;
                s.push_str("\r\n");
                for h in headers {
                    s.push_str(&h);
                    s.push_str("\r\n");
                }
                s.push_str(&ct);
                s.push_str("\r\n\r\n");
                s.push_str(&body);
                s.into_bytes()
            }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn percent_encodings_round_trip_and_never_split_lines(p in prop::collection::vec(any::<u8>(), 0..64)) {
        for enc in [
            Encoding::UrlForm,
            Encoding::UrlPath,
            Encoding::Cookie,
            // Reversible only when `%` itself is in the set (the default
            // set leaves `%` raw on purpose, for double-encoding payloads).
            Encoding::url_chars("% \r\n"),
        ] {
            let out = enc.apply(&p);
            prop_assert_eq!(percent_decode(&out), p.clone(), "{:?}", enc);
        }
        for enc in [Encoding::UrlForm, Encoding::UrlPath, Encoding::Cookie] {
            let out = enc.apply(&p);
            prop_assert!(!out.iter().any(|b| b" \r\n\t\x00".contains(b)), "{:?}", enc);
            prop_assert!(out.is_ascii());
        }
        prop_assert!(!Encoding::Cookie.apply(&p).contains(&b';'));
        prop_assert!(!Encoding::UrlForm.apply(&p).iter().any(|b| b"&=+;".contains(b)));
        let path = Encoding::UrlPath.apply(&p);
        prop_assert!(!path.iter().any(|b| b"/?#".contains(b)));
    }

    #[test]
    fn json_string_escaping_of_arbitrary_text_parses_back(s in any::<String>()) {
        let escaped = Encoding::JsonString.apply(s.as_bytes());
        let mut doc = b"\"".to_vec();
        doc.extend_from_slice(&escaped);
        doc.push(b'"');
        let back: String = serde_json::from_slice(&doc).unwrap();
        prop_assert_eq!(back, s);
        prop_assert!(!escaped.iter().any(|&b| b < 0x20));
    }

    #[test]
    fn discovery_never_panics_and_yields_valid_identity_sets(raw in any_request()) {
        let msg = HttpMessage::request(raw.clone());
        // The header-including set is a superset: checking it covers both.
        let d = discover_with(&msg, DiscoverOptions {
            headers: true,
            host: false,
            structural: false,
        });
        let set = InsertionPoints::new(&msg, d.points.clone());
        prop_assert!(set.is_ok(), "{:?}", set.err());
        let set = set.unwrap();
        let raw_points = raw_encoding(&set);
        let id: Vec<(&InsertionPoint, &[u8])> =
            raw_points.iter().map(|p| (p, p.base_value.as_slice())).collect();
        let out = build_request(&msg, &id, BuildOptions::default()).unwrap();
        prop_assert_eq!(out.as_bytes(), raw.as_slice());
        // Every point accepts a hostile payload.
        for p in set.iter() {
            prop_assert!(build_request(&msg, &[(p, b"\r\n\"%\xff".as_slice())], BuildOptions::default()).is_ok());
        }
    }

    #[test]
    fn selections_never_panic_and_respect_boundaries(
        raw in any_request(),
        a in 0usize..260,
        b in 0usize..260,
    ) {
        let msg = HttpMessage::request(raw.clone());
        let span = Span::new(a.min(b), a.max(b));
        match InsertionPoint::from_selection(&msg, span) {
            Ok(p) => {
                prop_assert!(span.end <= raw.len());
                prop_assert!(is_boundary(&raw, span.start) && is_boundary(&raw, span.end));
                prop_assert_eq!(p.base_value.as_slice(), &raw[span.start..span.end]);
            }
            Err(_) => prop_assert!(
                span.end > raw.len() || !is_boundary(&raw, span.start) || !is_boundary(&raw, span.end)
            ),
        }
    }

    #[test]
    fn boundaries_match_char_boundaries_on_valid_utf8(s in "[a\r\nä€😀]{0,16}") {
        let buf = s.as_bytes();
        for off in 0..=buf.len() + 1 {
            let crlf_split = off > 0 && buf.get(off - 1) == Some(&b'\r') && buf.get(off) == Some(&b'\n');
            let want = off <= buf.len() && s.is_char_boundary(off) && !crlf_split;
            prop_assert_eq!(is_boundary(buf, off), want, "offset {}", off);
        }
    }
}

// ---- F3: hierarchical context taxonomy --------------------------------------

/// The canonical taxonomy label of the point named `name` (first match).
fn taxonomy_of(d: &Discovery, name: &str) -> Option<String> {
    d.points
        .iter()
        .find(|p| p.name == name)
        .map(|p| p.context.taxonomy())
}

#[test]
fn discover_tags_every_point_with_its_hierarchical_label() {
    let msg = req(
        "POST /api/item?id=7 HTTP/1.1\r\nHost: h\r\nUser-Agent: ua\r\nX-Custom: c\r\n\
         Cookie: sid=abc\r\nContent-Type: application/x-www-form-urlencoded\r\n\
         Content-Length: 3\r\n\r\na=1",
    );
    let d = discover_with(
        &msg,
        DiscoverOptions {
            headers: true,
            host: false,
            structural: false,
        },
    );
    assert_eq!(taxonomy_of(&d, "path[0]").as_deref(), Some("path.segment"));
    assert_eq!(taxonomy_of(&d, "id").as_deref(), Some("param.value"));
    assert_eq!(taxonomy_of(&d, "sid").as_deref(), Some("cookie.value"));
    assert_eq!(taxonomy_of(&d, "a").as_deref(), Some("body.form.value"));
    // A registered header is standard; `X-Custom` is custom.
    assert_eq!(
        taxonomy_of(&d, "User-Agent").as_deref(),
        Some("header.value:standard")
    );
    assert_eq!(
        taxonomy_of(&d, "X-Custom").as_deref(),
        Some("header.value:custom")
    );
    // Host is never discovered as a header-value point.
    assert!(!d.points.iter().any(|p| p.name.eq_ignore_ascii_case("host")));

    let msg = req(
        "POST /u HTTP/1.1\r\nContent-Type: multipart/form-data; boundary=XX\r\n\r\n\
         --XX\r\nContent-Disposition: form-data; name=\"f\"\r\n\r\nv\r\n--XX--\r\n",
    );
    let d = discover(&msg);
    assert_eq!(
        taxonomy_of(&d, "f").as_deref(),
        Some("body.multipart.value")
    );
}

#[test]
fn json_values_carry_their_json_path() {
    let msg = req("POST / HTTP/1.1\r\nContent-Type: application/json\r\n\r\n\
         {\"user\":{\"name\":\"bob\",\"roles\":[\"a\",\"b\"]},\"n\":[[1]]}");
    let d = discover(&msg);
    let paths: Vec<Option<&str>> = d
        .points
        .iter()
        .filter(|p| is_json(p))
        .map(|p| p.context.json_path())
        .collect();
    assert_eq!(
        paths,
        vec![
            Some("user.name"),
            Some("user.roles[0]"),
            Some("user.roles[1]"),
            Some("n[0][0]"),
        ]
    );
    // Every JSON point still reports the value taxonomy label.
    assert!(d
        .points
        .iter()
        .filter(|p| is_json(p))
        .all(|p| p.context.taxonomy() == "body.json.value"));
}

#[test]
fn context_query_matches_broad_and_narrow() {
    let custom = Context::HeaderValue(HeaderClass::Custom);
    let standard = Context::HeaderValue(HeaderClass::Standard);

    // A 403-bypass check `["header.value:custom"]` matches a custom header
    // value only.
    let q = ContextQuery::parse("header.value:custom");
    assert!(q.matches(&custom));
    assert!(!q.matches(&standard));
    assert!(!q.matches(&Context::HeaderHost));

    // Host injection `["header:Host"]` matches the Host header only.
    let host = ContextQuery::parse("header:Host");
    assert!(host.matches(&Context::HeaderHost));
    assert!(!host.matches(&custom));
    assert!(!host.matches(&standard));

    // A broad `header` query matches every header *value* context. Names
    // are structural (SC4 engine decision 3, 9c5cb6ce): a value payload
    // never lands in a header name, so only the exact `header.name` does.
    let broad = ContextQuery::parse("header");
    assert!(broad.matches(&custom));
    assert!(broad.matches(&standard));
    assert!(broad.matches(&Context::HeaderHost));
    assert!(!broad.matches(&Context::HeaderName(HeaderClass::Standard)));
    assert!(ContextQuery::parse("header.name").matches(&Context::HeaderName(HeaderClass::Standard)));

    // `body.json` matches values; keys are structural (decision 3), so only
    // the exact `body.json.key` reaches them. `.value` narrows to values.
    let any_json = ContextQuery::parse("body.json");
    let value = Context::BodyJsonValue("x".to_owned());
    assert!(any_json.matches(&value));
    assert!(!any_json.matches(&Context::BodyJsonKey));
    assert!(ContextQuery::parse("body.json.key").matches(&Context::BodyJsonKey));
    assert!(ContextQuery::parse("body.json.value").matches(&value));
    assert!(!ContextQuery::parse("body.json.value").matches(&Context::BodyJsonKey));

    // The `contexts ∩ point.context` join over a list of labels.
    assert!(contexts_match(
        ["param.value", "header:Host"],
        &Context::HeaderHost
    ));
    assert!(!contexts_match(["param.value", "cookie.value"], &custom));
}

#[test]
fn context_query_addresses_a_point_by_name() {
    // `rewrite.point = "body.form.csrf"` addresses the form value named csrf.
    let msg = req(
        "POST / HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded\r\n\
         Content-Length: 11\r\n\r\ncsrf=t&id=9",
    );
    let d = discover(&msg);
    let csrf = d.points.iter().find(|p| p.name == "csrf").unwrap();
    let id = d.points.iter().find(|p| p.name == "id").unwrap();
    let q = ContextQuery::parse("body.form.csrf");
    assert!(q.matches_point(csrf));
    assert!(!q.matches_point(id));
    // The broad label still matches every form value by context.
    assert!(ContextQuery::parse("body.form.value").matches_point(csrf));
    assert!(ContextQuery::parse("body.form.value").matches_point(id));
}

#[test]
fn reserved_plugin_contexts_have_stable_labels() {
    assert_eq!(Context::JwtClaim.taxonomy(), "jwt.claim");
    assert_eq!(Context::GraphqlField.taxonomy(), "graphql.field");
    assert_eq!(Context::ProtobufField.taxonomy(), "protobuf.field");
    let vendor = Context::Plugin("vendor.thing:q".to_owned());
    assert_eq!(vendor.taxonomy(), "vendor.thing:q");
    assert!(ContextQuery::parse("vendor.thing:q").matches(&vendor));
    assert!(ContextQuery::parse("vendor").matches(&vendor));
    assert!(!ContextQuery::parse("vendor.thing:other").matches(&vendor));
}

#[test]
fn from_taxonomy_round_trips_and_rejects_garbage() {
    // Every canonical, non-parameterised label round-trips through taxonomy.
    for ctx in [
        Context::PathSegment,
        Context::PathFull,
        Context::ParamName,
        Context::ParamValue,
        Context::BodyFormName,
        Context::BodyFormValue,
        Context::BodyJsonKey,
        Context::BodyXmlText,
        Context::BodyXmlAttr,
        Context::BodyMultipartName,
        Context::BodyMultipartValue,
        Context::HeaderName(HeaderClass::Standard),
        Context::HeaderName(HeaderClass::Custom),
        Context::HeaderValue(HeaderClass::Standard),
        Context::HeaderValue(HeaderClass::Custom),
        Context::HeaderHost,
        Context::CookieName,
        Context::CookieValue,
        Context::Custom,
        Context::JwtClaim,
        Context::GraphqlField,
        Context::ProtobufField,
    ] {
        let label = ctx.taxonomy();
        assert_eq!(
            Context::from_taxonomy(&label),
            Some(ctx.clone()),
            "round-trip failed for {label}"
        );
    }
    // JSON value parses with an empty (auxiliary) json-path.
    assert_eq!(
        Context::from_taxonomy("body.json.value"),
        Some(Context::BodyJsonValue(String::new()))
    );
    // A well-formed vendor label maps to Plugin; a bare/malformed one is None.
    assert_eq!(
        Context::from_taxonomy("vendor.token"),
        Some(Context::Plugin("vendor.token".to_owned()))
    );
    assert_eq!(Context::from_taxonomy("bogus"), None);
    assert_eq!(Context::from_taxonomy("not valid"), None);
    assert_eq!(Context::from_taxonomy(""), None);
    assert_eq!(Context::from_taxonomy("Header.Value"), None);
}

/// The scanner reveal asks for the `Host` value as its own `header:Host`
/// point (finding F2); Ritual's Auto never gets it.
#[test]
fn discovery_emits_the_host_point_only_when_asked() {
    let msg = req("GET /a?q=1 HTTP/1.1\r\nHost: site.test\r\nX-Custom: v\r\n\r\n");
    let hosts = |d: &Discovery| -> Vec<String> {
        d.points
            .iter()
            .filter(|p| p.context == Context::HeaderHost)
            .map(|p| String::from_utf8_lossy(&p.base_value).into_owned())
            .collect()
    };
    for headers in [false, true] {
        let with = discover_with(
            &msg,
            DiscoverOptions {
                headers,
                host: true,
                structural: false,
            },
        );
        assert_eq!(hosts(&with), ["site.test"], "headers={headers}");
        assert_eq!(with.points.iter().any(is_header), headers);
        assert!(InsertionPoints::new(&msg, with.points.clone()).is_ok());
        let without = discover_with(
            &msg,
            DiscoverOptions {
                headers,
                host: false,
                structural: false,
            },
        );
        assert!(hosts(&without).is_empty(), "headers={headers}");
    }
}

/// JSON declared `text/plain` (SC1, E): the body is walked as JSON; a real
/// text body and a JSON-looking text that does not sniff stay point-less.
#[test]
fn discovery_walks_json_declared_as_text_plain() {
    let msg = req(
        "POST / HTTP/1.1\r\nContent-Type: text/plain\r\nContent-Length: 13\r\n\r\n{\"q\":\"hello\"}",
    );
    let d = discover(&msg);
    let json: Vec<_> = d.points.iter().filter(|p| is_json(p)).collect();
    assert_eq!(json.len(), 1);
    assert_eq!(json[0].name, "q");
    assert_eq!(msg.span_bytes(json[0].span), b"hello");
    assert_eq!(json[0].encoding, Encoding::JsonString);

    let text = req("POST / HTTP/1.1\r\nContent-Type: text/plain\r\n\r\nhello {\"q\":1} world");
    assert!(discover(&text).points.iter().all(|p| !is_json(p)));
    let broken = req("POST / HTTP/1.1\r\nContent-Type: text/plain\r\n\r\n{not json at all");
    assert!(discover(&broken).points.iter().all(|p| !is_json(p)));
}
