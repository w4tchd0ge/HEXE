//! Tests for body content detection and structural tokens (C2).

use super::super::*;
use super::*;
use proptest::prelude::*;

/// A response with optional `Content-Type` and extra headers.
fn resp_with(ct: Option<&str>, extra: &str, body: &[u8]) -> HttpMessage {
    let mut raw = b"HTTP/1.1 200 OK\r\n".to_vec();
    if let Some(ct) = ct {
        raw.extend_from_slice(format!("Content-Type: {ct}\r\n").as_bytes());
    }
    raw.extend_from_slice(extra.as_bytes());
    raw.extend_from_slice(b"\r\n");
    raw.extend_from_slice(body);
    HttpMessage::response(raw)
}

fn post(ct: &str, body: &[u8]) -> HttpMessage {
    let mut raw =
        format!("POST /up HTTP/1.1\r\nHost: x\r\nContent-Type: {ct}\r\n\r\n").into_bytes();
    raw.extend_from_slice(body);
    HttpMessage::request(raw)
}

fn kind(ct: Option<&str>, body: &str) -> BodyKind {
    resp_with(ct, "", body.as_bytes()).body_detection().kind
}

fn t(m: &HttpMessage, s: Span) -> String {
    m.span_text(s).into_owned()
}

/// Offset of the `n`th occurrence of `needle` in the message, plus `delta`.
fn off(m: &HttpMessage, needle: &str, delta: usize) -> usize {
    let hay = m.as_bytes();
    hay.windows(needle.len())
        .position(|w| w == needle.as_bytes())
        .map(|p| p + delta)
        .unwrap_or_else(|| panic!("{needle:?} not found"))
}

fn tok(m: &HttpMessage, at: usize) -> Option<(TokenKind, String)> {
    m.token_at(at).map(|tk| (tk.kind, t(m, tk.span)))
}

fn body_toks(m: &HttpMessage) -> Vec<(BodyTokenKind, String)> {
    m.body_tokens()
        .tokens
        .iter()
        .map(|tk| (tk.kind, t(m, tk.span)))
        .collect()
}

// ---- detection: Content-Type ---------------------------------------------

#[test]
fn content_type_matrix() {
    use BodyKind as K;
    let cases: &[(&str, BodyKind)] = &[
        ("application/json", K::Json),
        ("Application/JSON; charset=UTF-8", K::Json),
        ("application/problem+json", K::Json),
        ("application/vnd.api+json", K::Json),
        ("application/x-ndjson", K::Json),
        ("text/html; charset=utf-8", K::Html),
        ("application/xhtml+xml", K::Html),
        ("text/xml", K::Xml),
        ("application/xml", K::Xml),
        ("application/soap+xml", K::Xml),
        ("image/svg+xml", K::Xml),
        ("application/x-www-form-urlencoded", K::FormUrlEncoded),
        ("text/javascript", K::JavaScript),
        ("application/javascript", K::JavaScript),
        ("application/x-javascript", K::JavaScript),
        ("application/ecmascript", K::JavaScript),
        ("text/css", K::Css),
        ("text/plain", K::PlainText),
        ("text/csv", K::PlainText),
        ("image/png", K::Binary(BinaryKind::Image)),
        ("font/woff2", K::Binary(BinaryKind::Font)),
        ("application/font-woff", K::Binary(BinaryKind::Font)),
        ("video/mp4", K::Binary(BinaryKind::Media)),
        ("application/octet-stream", K::Binary(BinaryKind::Other)),
        ("application/grpc+proto", K::Binary(BinaryKind::Other)),
    ];
    for (ct, want) in cases {
        let d = resp_with(Some(ct), "", b"x").body_detection().clone();
        assert_eq!(d.declared, Some(*want), "{ct}");
        assert_eq!(d.kind, *want, "{ct}");
    }
}

#[test]
fn multipart_content_type_carries_unquoted_boundary() {
    let m = post("multipart/form-data; boundary=\"a;b\"", b"--a;b\r\n");
    match m.body_detection().kind {
        BodyKind::Multipart { boundary: Some(b) } => assert_eq!(t(&m, b), "a;b"),
        k => panic!("{k:?}"),
    }
}

#[test]
fn unknown_content_type_falls_back_to_sniffing() {
    let m = resp_with(Some("application/x-custom"), "", br#"{"a":1}"#);
    let d = m.body_detection();
    assert_eq!(d.declared, None);
    assert_eq!(d.kind, BodyKind::Json);
    assert_eq!(d.source, DetectionSource::Sniffed);
    assert_eq!(d.media_type.as_deref(), Some("application/x-custom"));
}

#[test]
fn agreement_is_both() {
    let d = resp_with(Some("application/json"), "", br#"{"a":1}"#)
        .body_detection()
        .clone();
    assert_eq!(d.source, DetectionSource::Both);
    assert!(!d.mismatch);
}

#[test]
fn charset_extraction() {
    let charset = |ct: &str| {
        resp_with(Some(ct), "", b"x")
            .body_detection()
            .charset
            .clone()
    };
    assert_eq!(
        charset("text/html; charset=UTF-8").as_deref(),
        Some("utf-8")
    );
    assert_eq!(
        charset("text/html;charset=\"ISO-8859-1\"").as_deref(),
        Some("iso-8859-1")
    );
    assert_eq!(
        charset("text/html; foo=\"x;y\"; charset=latin1").as_deref(),
        Some("latin1")
    );
    assert_eq!(charset("text/html").as_deref(), None);
    assert_eq!(charset("text/html; charset=").as_deref(), None);
}

// ---- detection: sniffing -------------------------------------------------

#[test]
fn sniff_matrix() {
    use BodyKind as K;
    let cases: &[(&str, BodyKind)] = &[
        ("", K::Empty),
        ("  {\"a\": [1, 2.5e3, true, null]}", K::Json),
        ("[1,2,3]", K::Json),
        ("{\"a\":1}\n{\"b\":2}\n", K::Json),
        ("[object Object]", K::PlainText),
        ("{not json}", K::PlainText),
        ("<?xml version=\"1.0\"?><a/>", K::Xml),
        ("<root attr=\"1\"><x/></root>", K::Xml),
        ("<!DOCTYPE html><html></html>", K::Html),
        ("<!doctype HTML>", K::Html),
        ("\n\n<HTML><body>hi</body></HTML>", K::Html),
        ("<!-- c --> <div>x</div>", K::Html),
        ("<!DOCTYPE svg PUBLIC>", K::Xml),
        ("a=1&b=two&c=%20", K::FormUrlEncoded),
        ("token=abc\r\n", K::FormUrlEncoded),
        ("a=1 b=2", K::PlainText),
        ("dGVzdA==", K::PlainText),
        ("abc=", K::PlainText),
        ("(function(){})()", K::JavaScript),
        ("\"use strict\";\nvar x = 1;", K::JavaScript),
        ("var x = 1;", K::JavaScript),
        ("const a=1", K::JavaScript),
        ("let me know what you think", K::PlainText),
        ("function foo() {}", K::JavaScript),
        ("import { a } from 'b'", K::JavaScript),
        ("@media screen { a {} }", K::Css),
        ("hello world", K::PlainText),
        ("1 < 2", K::PlainText),
    ];
    for (body, want) in cases {
        let d = resp_with(None, "", body.as_bytes())
            .body_detection()
            .clone();
        assert_eq!(d.kind, *want, "{body:?}");
        assert_eq!(d.source, DetectionSource::Sniffed, "{body:?}");
        assert_eq!(d.declared, None);
    }
}

#[test]
fn sniff_binary() {
    let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
    assert_eq!(
        resp_with(None, "", png).body_detection().kind,
        BodyKind::Binary(BinaryKind::Image)
    );
    assert_eq!(
        resp_with(None, "", b"wOF2\0\x01").body_detection().kind,
        BodyKind::Binary(BinaryKind::Font)
    );
    assert_eq!(
        resp_with(None, "", b"ab\0cd").body_detection().kind,
        BodyKind::Binary(BinaryKind::Other)
    );
    let noise: Vec<u8> = (0..400u32).map(|i| (i * 37 % 251) as u8 | 0x80).collect();
    assert_eq!(
        resp_with(None, "", &noise).body_detection().kind,
        BodyKind::Binary(BinaryKind::Other)
    );
    // Latin-1 prose stays text.
    assert_eq!(
        resp_with(None, "", b"caf\xe9 au lait, cr\xe8me br\xfbl\xe9e")
            .body_detection()
            .kind,
        BodyKind::PlainText
    );
    assert_eq!(
        kind(None, "plain UTF-8: caf\u{e9} \u{1f600}"),
        BodyKind::PlainText
    );
}

#[test]
fn sniff_multipart_boundary() {
    let m = resp_with(
        None,
        "",
        b"--XyZ\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\n1\r\n--XyZ--\r\n",
    );
    match m.body_detection().kind {
        BodyKind::Multipart { boundary: Some(b) } => assert_eq!(t(&m, b), "XyZ"),
        k => panic!("{k:?}"),
    }
    // Sniffed multipart is tokenized and its fields are selectable.
    let at = off(&m, "\n1\r", 1);
    assert_eq!(tok(&m, at), Some((TokenKind::BodyParamValue, "1".into())));
}

#[test]
fn boms() {
    let m = resp_with(None, "", b"\xEF\xBB\xBF{\"a\":1}");
    let d = m.body_detection();
    assert_eq!(d.bom, Some(Bom::Utf8));
    assert_eq!(d.kind, BodyKind::Json);
    // The tokenizer skips the BOM; the key span is exact.
    let at = off(&m, "\"a\"", 1);
    assert_eq!(tok(&m, at), Some((TokenKind::JsonKey, "a".into())));

    let utf16 = b"\xFF\xFE{\x00\"\x00a\x00\"\x00:\x001\x00}\x00";
    let m = resp_with(None, "", utf16);
    assert_eq!(m.body_detection().bom, Some(Bom::Utf16Le));
    assert_eq!(m.body_detection().kind, BodyKind::PlainText);
    let m = resp_with(Some("application/json"), "", utf16);
    assert_eq!(
        m.body_tokens().status,
        TokenizeStatus::Skipped(SkipReason::WideCharset)
    );
    assert_eq!(
        resp_with(None, "", b"\0\0\xFE\xFF").body_detection().bom,
        Some(Bom::Utf32Be)
    );
}

#[test]
fn sniff_reads_only_the_prefix() {
    // Valid JSON prefix, garbage after 8 KiB: still JSON.
    let mut body = b"[".to_vec();
    while body.len() < DEFAULT_SNIFF_BYTES + 100 {
        body.extend_from_slice(b"\"abcdefgh\",");
    }
    body.extend_from_slice(b"\0\0\0 not json");
    assert_eq!(
        resp_with(None, "", &body).body_detection().kind,
        BodyKind::Json
    );
    // A smaller sniff window cuts the prefix inside a string: still accepted.
    let m = resp_with(None, "", b"{\"long string value\"").with_body_limits(BodyLimits {
        sniff_bytes: 8,
        ..BodyLimits::default()
    });
    assert_eq!(m.body_detection().kind, BodyKind::Json);
}

// ---- detection: mismatches ----------------------------------------------

#[test]
fn mismatches_are_recorded_but_content_type_wins() {
    let cases: &[(&str, &str, BodyKind, bool)] = &[
        ("text/html", r#"{"a":1}"#, BodyKind::Json, true),
        (
            "application/json",
            "<html><body>x</body></html>",
            BodyKind::Html,
            true,
        ),
        ("text/plain", r#"{"a":1}"#, BodyKind::Json, true),
        (
            "application/x-www-form-urlencoded",
            r#"{"a":1}"#,
            BodyKind::Json,
            true,
        ),
        (
            "application/octet-stream",
            r#"{"a":1}"#,
            BodyKind::Json,
            true,
        ),
        (
            "text/html",
            "\0\x01\x02binary",
            BodyKind::Binary(BinaryKind::Other),
            true,
        ),
        // Compatible combinations are not flagged.
        (
            "application/json",
            "\"just a string\"",
            BodyKind::PlainText,
            false,
        ),
        (
            "text/html",
            "<?xml version=\"1.0\"?><html/>",
            BodyKind::Xml,
            false,
        ),
        ("application/javascript", "[1,2]", BodyKind::Json, false),
        (
            "application/octet-stream",
            "hello",
            BodyKind::PlainText,
            false,
        ),
    ];
    for (ct, body, sniffed, mismatch) in cases {
        let m = resp_with(Some(ct), "", body.as_bytes());
        let d = m.body_detection();
        assert_eq!(d.sniffed, Some(*sniffed), "{ct} / {body}");
        assert_eq!(d.mismatch, *mismatch, "{ct} / {body}");
        assert_eq!(d.source, DetectionSource::ContentType, "{ct} / {body}");
        assert_eq!(Some(d.kind), d.declared, "{ct} / {body}");
    }
}

#[test]
fn empty_body_is_empty_whatever_the_type() {
    let d = resp_with(Some("application/json"), "", b"")
        .body_detection()
        .clone();
    assert_eq!(d.kind, BodyKind::Empty);
    assert_eq!(d.declared, Some(BodyKind::Json));
    assert!(!d.mismatch);
    let m = HttpMessage::request(&b"GET / HTTP/1.1\r\nHost: x"[..]);
    assert_eq!(m.body_detection().kind, BodyKind::Empty);
}

// ---- detection: encodings -----------------------------------------------

#[test]
fn content_encoding_is_reported_not_decoded() {
    let gz = b"\x1f\x8b\x08\0\0\0\0\0\0\x03";
    let m = resp_with(Some("application/json"), "Content-Encoding: gzip\r\n", gz);
    let d = m.body_detection();
    assert_eq!(d.content_encoding, vec![ContentCoding::Gzip]);
    assert!(d.is_encoded());
    assert_eq!(d.kind, BodyKind::Json);
    assert_eq!(d.sniffed, None);
    assert!(!d.mismatch);
    assert_eq!(
        m.body_tokens().status,
        TokenizeStatus::Skipped(SkipReason::Encoded)
    );
    assert!(m.body_tokens().tokens.is_empty());

    let m = resp_with(
        None,
        "Content-Encoding: deflate, BR\r\nContent-Encoding: identity, x-custom\r\n",
        b"\x8b\x00",
    );
    let d = m.body_detection();
    assert_eq!(
        d.content_encoding,
        vec![
            ContentCoding::Deflate,
            ContentCoding::Brotli,
            ContentCoding::Other("x-custom".into())
        ]
    );
    assert_eq!(d.kind, BodyKind::Binary(BinaryKind::Other));
}

#[test]
fn chunked_body_with_declared_type_is_not_sniffed() {
    let m = resp_with(
        Some("application/json"),
        "Transfer-Encoding: gzip, Chunked\r\n",
        b"7\r\n{\"a\":1}\r\n0\r\n\r\n",
    );
    let d = m.body_detection();
    assert!(d.chunked);
    assert_eq!(d.sniffed, None);
    assert!(!d.mismatch);
    assert!(d.content_encoding.is_empty());
}

// ---- JSON tokens --------------------------------------------------------

#[test]
fn json_tokens_and_selection() {
    let m = resp_with(
        Some("application/json"),
        "",
        br#"{"name": "bob", "n": -1.5e3, "ok": true, "x": null, "list": [1, {"k": "v"}]}"#,
    );
    assert_eq!(m.body_tokens().status, TokenizeStatus::Tokenized);
    let toks = body_toks(&m);
    assert_eq!(
        toks.first(),
        Some(&(BodyTokenKind::JsonPunctuation, "{".into()))
    );
    assert!(toks.contains(&(BodyTokenKind::JsonKey, "\"name\"".into())));
    assert!(toks.contains(&(BodyTokenKind::JsonString, "\"bob\"".into())));
    assert!(toks.contains(&(BodyTokenKind::JsonNumber, "-1.5e3".into())));
    assert!(toks.contains(&(BodyTokenKind::JsonLiteral, "true".into())));
    assert!(toks.contains(&(BodyTokenKind::JsonLiteral, "null".into())));
    assert!(toks.contains(&(BodyTokenKind::JsonKey, "\"k\"".into())));
    assert!(toks.contains(&(BodyTokenKind::JsonString, "\"v\"".into())));

    assert_eq!(
        tok(&m, off(&m, "name", 1)),
        Some((TokenKind::JsonKey, "name".into()))
    );
    assert_eq!(
        tok(&m, off(&m, "bob", 1)),
        Some((TokenKind::JsonValue, "bob".into()))
    );
    assert_eq!(
        tok(&m, off(&m, "-1.5", 2)),
        Some((TokenKind::JsonValue, "-1.5e3".into()))
    );
    assert_eq!(
        tok(&m, off(&m, "true", 0)),
        Some((TokenKind::JsonValue, "true".into()))
    );
    // On a bracket: the whole container.
    assert_eq!(
        tok(&m, off(&m, "{\"k\"", 0)),
        Some((TokenKind::JsonValue, "{\"k\": \"v\"}".into()))
    );
    assert_eq!(
        tok(&m, off(&m, "[1", 0)),
        Some((TokenKind::JsonValue, "[1, {\"k\": \"v\"}]".into()))
    );
}

#[test]
fn json_escapes_and_unicode_keep_spans_exact() {
    let body =
        "{\"k\\\"ey\": \"a\\\\\", \"u\": \"\\u00e9 caf\u{e9} \u{1f600}\", \"q\": \"x\\\"y\"}";
    let m = resp_with(Some("application/json"), "", body.as_bytes());
    let sel: Vec<_> = m
        .body_tokens()
        .selectable
        .iter()
        .filter(|tk| tk.kind != TokenKind::JsonValue || !t(&m, tk.span).starts_with('{'))
        .map(|tk| (tk.kind, t(&m, tk.span)))
        .collect();
    assert_eq!(
        sel,
        [
            (TokenKind::JsonKey, "k\\\"ey".into()),
            (TokenKind::JsonValue, "a\\\\".into()),
            (TokenKind::JsonKey, "u".into()),
            (TokenKind::JsonValue, "\\u00e9 caf\u{e9} \u{1f600}".into()),
            (TokenKind::JsonKey, "q".into()),
            (TokenKind::JsonValue, "x\\\"y".into()),
        ]
    );
}

#[test]
fn truncated_and_invalid_json_survive() {
    let m = resp_with(Some("application/json"), "", br#"{"a": [1, "unterminated"#);
    let sel: Vec<_> = m
        .body_tokens()
        .selectable
        .iter()
        .map(|tk| (tk.kind, t(&m, tk.span)))
        .collect();
    assert!(sel.contains(&(TokenKind::JsonValue, "unterminated".into())));
    // Unclosed containers run to the last token.
    assert!(sel.contains(&(TokenKind::JsonValue, "{\"a\": [1, \"unterminated".into())));

    let m = resp_with(
        Some("application/json"),
        "",
        b"{foo: 'bar', ]]] \"x\n\"y\"}",
    );
    let toks = body_toks(&m);
    assert!(toks.contains(&(BodyTokenKind::JsonInvalid, "foo".into())));
    assert!(toks.contains(&(BodyTokenKind::JsonInvalid, "'bar'".into())));
    // An unterminated string stops at the line feed.
    assert!(toks.contains(&(BodyTokenKind::JsonString, "\"x".into())));
}

#[test]
fn json_expand_selection_goes_value_container_line_body() {
    let m = resp_with(
        Some("application/json"),
        "",
        b"{\n  \"user\": {\"id\": 42, \"name\": \"bob\"},\n  \"z\": 1\n}",
    );
    let start = Span::empty(off(&m, "bob", 1));
    let s1 = m.expand_selection(start);
    assert_eq!(t(&m, s1), "bob");
    let s2 = m.expand_selection(s1);
    assert_eq!(t(&m, s2), "{\"id\": 42, \"name\": \"bob\"}");
    let s3 = m.expand_selection(s2);
    assert_eq!(t(&m, s3), "  \"user\": {\"id\": 42, \"name\": \"bob\"},");
    let s4 = m.expand_selection(s3);
    assert_eq!(s4, m.body_span());
}

// ---- multipart ----------------------------------------------------------

const MP: &str = "--XyZ\r\n\
Content-Disposition: form-data; name=\"user\"\r\n\
\r\n\
alice\r\n\
--XyZ\r\n\
Content-Disposition: form-data; name=\"file\"; filename=\"a;b.png\"\r\n\
Content-Type: image/png\r\n\
\r\n\
\x01\x02\r\n--Xy\r\n\
--XyZ--\r\n\
epilogue\r\n";

#[test]
fn multipart_parts_and_params_crlf() {
    let m = post("multipart/form-data; boundary=XyZ", MP.as_bytes());
    let mp = m
        .parsed()
        .multipart
        .clone()
        .unwrap_or_else(|| panic!("multipart"));
    assert!(mp.closed);
    assert_eq!(t(&m, mp.boundary), "XyZ");
    let delims: Vec<_> = mp.delimiters.iter().map(|d| t(&m, *d)).collect();
    assert_eq!(delims, ["--XyZ", "--XyZ", "--XyZ--"]);
    assert_eq!(mp.parts.len(), 2);
    let p1 = &mp.parts[1];
    assert_eq!(p1.name.map(|s| t(&m, s)).as_deref(), Some("file"));
    assert_eq!(p1.filename.map(|s| t(&m, s)).as_deref(), Some("a;b.png"));
    assert_eq!(
        p1.content_type.map(|s| t(&m, s)).as_deref(),
        Some("image/png")
    );
    // Binary body with an embedded CRLF and a boundary prefix stays exact.
    assert_eq!(m.span_bytes(p1.body), b"\x01\x02\r\n--Xy");
    assert_eq!(p1.headers.len(), 2);

    let params: Vec<_> = m
        .body_params()
        .iter()
        .map(|p| (t(&m, p.name), p.value.map(|v| m.span_bytes(v).to_vec())))
        .collect();
    assert_eq!(
        params,
        [
            ("user".to_string(), Some(b"alice".to_vec())),
            ("file".to_string(), Some(b"\x01\x02\r\n--Xy".to_vec())),
        ]
    );
}

#[test]
fn multipart_token_at() {
    let m = post("multipart/form-data; boundary=XyZ", MP.as_bytes());
    assert_eq!(
        tok(&m, off(&m, "user\"", 1)),
        Some((TokenKind::BodyParamName, "user".into()))
    );
    assert_eq!(
        tok(&m, off(&m, "alice", 2)),
        Some((TokenKind::BodyParamValue, "alice".into()))
    );
    assert_eq!(
        tok(&m, off(&m, "a;b.png", 3)),
        Some((TokenKind::MultipartFilename, "a;b.png".into()))
    );
    assert_eq!(
        tok(&m, off(&m, "image/png", 0)),
        Some((TokenKind::PartHeaderValue, "image/png".into()))
    );
    assert_eq!(
        tok(&m, off(&m, "Content-Type: image", 3)),
        Some((TokenKind::PartHeaderName, "Content-Type".into()))
    );
    // Expansion: name -> header value -> line -> body.
    let s1 = m.expand_selection(Span::empty(off(&m, "user\"", 1)));
    assert_eq!(t(&m, s1), "user");
    let s2 = m.expand_selection(s1);
    assert_eq!(t(&m, s2), "form-data; name=\"user\"");
    let s3 = m.expand_selection(s2);
    assert_eq!(t(&m, s3), "Content-Disposition: form-data; name=\"user\"");
    assert_eq!(m.expand_selection(s3), m.body_span());
}

#[test]
fn multipart_highlight_tokens() {
    let m = post("multipart/form-data; boundary=XyZ", MP.as_bytes());
    let toks = body_toks(&m);
    let first: Vec<_> = toks.iter().take(8).cloned().collect();
    assert_eq!(
        first,
        [
            (BodyTokenKind::MultipartBoundary, "--XyZ".into()),
            (BodyTokenKind::PartHeaderName, "Content-Disposition".into()),
            (BodyTokenKind::PartHeaderSeparator, ": ".into()),
            (BodyTokenKind::PartHeaderValue, "form-data; name=\"".into()),
            (BodyTokenKind::PartParamValue, "user".into()),
            (BodyTokenKind::PartHeaderValue, "\"".into()),
            (BodyTokenKind::PartBody, "alice".into()),
            (BodyTokenKind::MultipartBoundary, "--XyZ".into()),
        ]
    );
}

#[test]
fn multipart_lf_only_and_missing_final_boundary() {
    let body = "preamble\n--b\nContent-Disposition: form-data; name=a\n\nline1\nline2\n--b\nContent-Disposition: form-data; name=\"c\"\n\ntail";
    let m = post("multipart/form-data; boundary=b", body.as_bytes());
    let mp = m
        .parsed()
        .multipart
        .clone()
        .unwrap_or_else(|| panic!("multipart"));
    assert!(!mp.closed);
    let bodies: Vec<_> = mp.parts.iter().map(|p| t(&m, p.body)).collect();
    assert_eq!(bodies, ["line1\nline2", "tail"]);
    let names: Vec<_> = mp
        .parts
        .iter()
        .filter_map(|p| p.name)
        .map(|s| t(&m, s))
        .collect();
    assert_eq!(names, ["a", "c"]);
}

#[test]
fn multipart_quoted_boundary_and_oddities() {
    let body = "--a b\r\nContent-Disposition: form-data; name=\"x\"\r\n\r\n1\r\n--a b--";
    let m = post("multipart/form-data; boundary=\"a b\"", body.as_bytes());
    assert_eq!(names_and_values(&m), [("x".to_string(), "1".to_string())]);

    // No blank line: all headers, empty body. No delimiter: no multipart.
    let m = post(
        "multipart/form-data; boundary=q",
        b"--q\r\nContent-Disposition: form-data; name=n",
    );
    let mp = m.parsed().multipart.clone().unwrap_or_else(|| panic!("mp"));
    assert_eq!(mp.parts.len(), 1);
    assert!(mp.parts[0].body.is_empty());
    let m = post("multipart/form-data; boundary=q", b"no delimiters here");
    assert!(m.parsed().multipart.is_none());
    assert_eq!(m.body_tokens().status, TokenizeStatus::Unstructured);

    // Missing boundary parameter: recovered from the body's first line.
    let m = post("multipart/form-data", MP.as_bytes());
    assert!(m.parsed().multipart.is_none());
    assert_eq!(m.body_tokens().status, TokenizeStatus::Tokenized);
    assert_eq!(
        tok(&m, off(&m, "alice", 0)),
        Some((TokenKind::BodyParamValue, "alice".into()))
    );
}

fn names_and_values(m: &HttpMessage) -> Vec<(String, String)> {
    m.body_params()
        .iter()
        .map(|p| (t(m, p.name), p.value.map(|v| t(m, v)).unwrap_or_default()))
        .collect()
}

// ---- markup -------------------------------------------------------------

#[test]
fn html_tokens() {
    let body =
        "<!DOCTYPE html><!-- note --><a href=\"/x?a=1\" class='c' disabled data-x=y>Hi there</a>\
<script>if (a < b) { x = '</div>'; }</script><![CDATA[ raw ]]>";
    let m = resp_with(Some("text/html"), "", body.as_bytes());
    let toks = body_toks(&m);
    use BodyTokenKind as B;
    for want in [
        (B::MarkupDeclaration, "<!DOCTYPE html>"),
        (B::MarkupComment, "<!-- note -->"),
        (B::MarkupTagName, "a"),
        (B::MarkupAttrName, "href"),
        (B::MarkupAttrValue, "\"/x?a=1\""),
        (B::MarkupAttrValue, "'c'"),
        (B::MarkupAttrName, "disabled"),
        (B::MarkupAttrValue, "y"),
        (B::MarkupText, "Hi there"),
        (B::MarkupText, "if (a < b) { x = '</div>'; }"),
        (B::MarkupTagName, "script"),
        (B::MarkupCData, "<![CDATA[ raw ]]>"),
    ] {
        assert!(
            toks.contains(&(want.0, want.1.into())),
            "{want:?} in {toks:?}"
        );
    }
    assert!(!toks.contains(&(B::MarkupTagName, "div".into())));
    assert_eq!(
        tok(&m, off(&m, "/x?a", 1)),
        Some((TokenKind::MarkupAttrValue, "/x?a=1".into()))
    );
    assert_eq!(
        tok(&m, off(&m, "href", 1)),
        Some((TokenKind::MarkupAttrName, "href".into()))
    );
    assert_eq!(
        tok(&m, off(&m, "there", 0)),
        Some((TokenKind::MarkupText, "Hi there".into()))
    );
    assert_eq!(
        tok(&m, off(&m, "raw", 0)),
        Some((TokenKind::MarkupText, "raw".into()))
    );
}

#[test]
fn xml_tokens_and_unterminated_constructs() {
    let m = resp_with(
        Some("application/xml"),
        "",
        b"<?xml version=\"1.0\"?>\n<r a=\"1\">\n  <v>t &amp; u</v>\n</r>",
    );
    let sel: Vec<_> = m
        .body_tokens()
        .selectable
        .iter()
        .map(|tk| (tk.kind, t(&m, tk.span)))
        .collect();
    assert_eq!(
        sel,
        [
            (TokenKind::MarkupTagName, "r".into()),
            (TokenKind::MarkupAttrName, "a".into()),
            (TokenKind::MarkupAttrValue, "1".into()),
            (TokenKind::MarkupTagName, "v".into()),
            (TokenKind::MarkupText, "t &amp; u".into()),
            (TokenKind::MarkupTagName, "v".into()),
            (TokenKind::MarkupTagName, "r".into()),
        ]
    );
    for body in [
        "<a b=\"unterminated",
        "<!-- open",
        "<![CDATA[ open",
        "<a <b>",
        "< a",
        "<",
    ] {
        let m = resp_with(Some("text/xml"), "", body.as_bytes());
        assert_eq!(m.body_tokens().status, TokenizeStatus::Tokenized, "{body}");
    }
}

// ---- form and statuses --------------------------------------------------

#[test]
fn form_tokens_declared_and_sniffed() {
    let m = post("application/x-www-form-urlencoded", b"a=1&b=2");
    use BodyTokenKind as B;
    assert_eq!(
        body_toks(&m),
        [
            (B::FormName, "a".into()),
            (B::FormDelimiter, "=".into()),
            (B::FormValue, "1".into()),
            (B::FormDelimiter, "&".into()),
            (B::FormName, "b".into()),
            (B::FormDelimiter, "=".into()),
            (B::FormValue, "2".into()),
        ]
    );
    // Declared: selection tokens already come from body_params.
    assert!(m.body_tokens().selectable.is_empty());
    // Sniffed: selection tokens come from the body tokens.
    let m = resp_with(None, "", b"x=1&y=22");
    assert_eq!(m.body_tokens().selectable.len(), 4);
    assert_eq!(
        tok(&m, off(&m, "22", 0)),
        Some((TokenKind::BodyParamValue, "22".into()))
    );
}

/// QA-35 (second half): a form body with no `Content-Type` (typed in
/// Recast) is sniffed; its last value must stop before a trailing line
/// break, as the declared form's does.
#[test]
fn sniffed_form_last_value_stops_before_a_trailing_line_break() {
    for tail in ["\r\n", "\n", "\r\n\r\n"] {
        let raw = format!("POST / HTTP/1.1\r\nHost: a.test\r\n\r\nk=v&n=%41%42{tail}");
        let m = HttpMessage::request(raw.into_bytes());
        assert_eq!(
            m.body_detection().kind,
            BodyKind::FormUrlEncoded,
            "{tail:?}"
        );
        let at = off(&m, "%41", 0);
        assert_eq!(
            tok(&m, at),
            Some((TokenKind::BodyParamValue, "%41%42".into())),
            "{tail:?}"
        );
        // The highlight tokens agree.
        let last = body_toks(&m).last().cloned();
        assert_eq!(last, Some((BodyTokenKind::FormValue, "%41%42".into())));
    }
}

#[test]
fn unstructured_and_oversized_bodies() {
    for (ct, body) in [
        ("text/plain", "hi"),
        ("application/javascript", "var a = 1;"),
        ("text/css", "a{}"),
        ("image/png", "\u{1}"),
    ] {
        let m = resp_with(Some(ct), "", body.as_bytes());
        assert_eq!(m.body_tokens().status, TokenizeStatus::Unstructured, "{ct}");
    }
    let m = resp_with(Some("application/json"), "", br#"{"a": [1, 2, 3]}"#).with_body_limits(
        BodyLimits {
            max_tokenize_bytes: 4,
            ..BodyLimits::default()
        },
    );
    assert_eq!(
        m.body_tokens().status,
        TokenizeStatus::Skipped(SkipReason::TooLarge { len: 16, limit: 4 })
    );
    assert!(m.body_tokens().tokens.is_empty());
    assert_eq!(m.body_detection().kind, BodyKind::Json);
}

#[test]
fn caches_are_invalidated_on_mutation() {
    let mut m = resp_with(Some("application/json"), "", br#"{"a":1}"#);
    assert!(!m.body_tokens().tokens.is_empty());
    let clone = m.clone();
    assert!(m.set_header("Content-Type", b"text/html").is_ok());
    assert_eq!(m.body_detection().kind, BodyKind::Html);
    assert!(m.body_detection().mismatch);
    assert!(m.set_body(b"").is_ok());
    assert_eq!(m.body_detection().kind, BodyKind::Empty);
    assert!(m.body_tokens().tokens.is_empty());
    // The clone kept its own cache.
    assert_eq!(clone.body_detection().kind, BodyKind::Json);
    assert_eq!(detect_body_kind(&clone).kind, BodyKind::Json);
}

#[test]
fn head_queries_do_not_tokenize_the_body() {
    let m = resp_with(Some("application/json"), "", br#"{"a":1}"#);
    let _ = m.token_at(2);
    let _ = m.expand_selection(Span::new(0, 3));
    assert!(!m.body_tokens_cached());
    let _ = m.token_at(m.body_span().start + 2);
    assert!(m.body_tokens_cached());
}

#[test]
fn large_json_tokenizes_within_budget() {
    let mut body = b"[".to_vec();
    let mut i = 0u32;
    while body.len() < DEFAULT_MAX_TOKENIZE_BYTES - 200 {
        body.extend_from_slice(
            format!("{{\"id\": {i}, \"name\": \"user \\\"{i}\\\" \u{e9}\", \"ok\": true, \"tags\": [\"a\", \"b\"]}},\n")
                .as_bytes(),
        );
        i += 1;
    }
    body.extend_from_slice(b"null]");
    assert!(body.len() <= DEFAULT_MAX_TOKENIZE_BYTES);
    let m = resp_with(Some("application/json"), "", &body);
    let started = crate::test_clock::Work::start();
    let bt = m.body_tokens();
    let elapsed = started.cpu();
    assert_eq!(bt.status, TokenizeStatus::Tokenized);
    assert!(bt.tokens.len() > 100_000);
    // Generous for unoptimised debug builds on a loaded CI machine; release
    // builds take a few milliseconds.
    assert!(elapsed.as_secs_f64() < 5.0, "took {elapsed:?}");
    let _ = m.token_at(m.len() / 2);
}

#[test]
fn adversarial_bodies_stay_linear() {
    let n = 1 << 20;
    let cases: &[(&str, &[u8])] = &[
        ("application/json", b"\"\\"),
        ("application/json", b"[{"),
        ("text/html", b"<a "),
        ("text/html", b"<!-"),
        ("text/html", b"<script>"),
        ("text/xml", b"<a b='"),
        ("multipart/form-data; boundary=bbbbbbbb", b"--bbbbbbb\n"),
        ("multipart/form-data; boundary=b", b"--b\n"),
        ("application/x-www-form-urlencoded", b"&="),
    ];
    for (ct, unit) in cases {
        let body: Vec<u8> = unit.iter().copied().cycle().take(n).collect();
        let started = crate::test_clock::Work::start();
        let m = post(ct, &body);
        let _ = (m.body_tokens(), m.token_at(m.len() / 2));
        let elapsed = started.cpu();
        assert!(elapsed.as_secs_f64() < 5.0, "{ct}: {elapsed:?}");
    }
}

// ---- properties ---------------------------------------------------------

const CONTENT_TYPES: &[&str] = &[
    "application/json",
    "text/html",
    "application/xml",
    "application/x-www-form-urlencoded",
    "multipart/form-data; boundary=b",
    "multipart/form-data; boundary=\"b\"",
    "multipart/mixed",
    "text/javascript",
    "text/plain",
    "application/octet-stream",
    "",
];

/// Bytes biased toward the syntax of every supported body format.
fn body_ish() -> impl Strategy<Value = Vec<u8>> {
    let atom = prop_oneof![
        Just(b"{".to_vec()),
        Just(b"}".to_vec()),
        Just(b"[".to_vec()),
        Just(b"]".to_vec()),
        Just(b"\"".to_vec()),
        Just(b"\\".to_vec()),
        Just(b":".to_vec()),
        Just(b",".to_vec()),
        Just(b"true".to_vec()),
        Just(b"-1.5e".to_vec()),
        Just(b"<".to_vec()),
        Just(b">".to_vec()),
        Just(b"</".to_vec()),
        Just(b"/>".to_vec()),
        Just(b"<!--".to_vec()),
        Just(b"-->".to_vec()),
        Just(b"<![CDATA[".to_vec()),
        Just(b"<script>".to_vec()),
        Just(b"a=\"".to_vec()),
        Just(b"'".to_vec()),
        Just(b"=".to_vec()),
        Just(b"&".to_vec()),
        Just(b"--b".to_vec()),
        Just(b"--b--".to_vec()),
        Just(b"\r\n".to_vec()),
        Just(b"\n".to_vec()),
        Just(b"Content-Disposition: form-data; name=\"".to_vec()),
        Just(b"; filename=".to_vec()),
        Just(b"\xEF\xBB\xBF".to_vec()),
        Just(b" ".to_vec()),
        proptest::collection::vec(any::<u8>(), 0..6),
    ];
    proptest::collection::vec(atom, 0..60).prop_map(|v| v.concat())
}

fn check_body_invariants(m: &HttpMessage) -> Result<(), TestCaseError> {
    let body = m.body_span();
    let bt = m.body_tokens();
    let mut prev_end = body.start;
    for tk in &bt.tokens {
        prop_assert!(!tk.span.is_empty(), "{tk:?}");
        prop_assert!(body.encloses(tk.span), "{tk:?} outside {body:?}");
        prop_assert!(tk.span.start >= prev_end, "{tk:?} overlaps previous");
        prev_end = tk.span.end;
    }
    for tk in &bt.selectable {
        prop_assert!(!tk.span.is_empty(), "{tk:?}");
        prop_assert!(body.encloses(tk.span), "{tk:?} outside {body:?}");
    }
    // Head tokens and body tokens together stay laminar.
    let all: Vec<Token> = m.tokens().iter().chain(&bt.selectable).copied().collect();
    for (i, a) in all.iter().enumerate() {
        for b in all.iter().skip(i + 1) {
            prop_assert!(
                !a.span.overlaps(b.span) || a.span.encloses(b.span) || b.span.encloses(a.span),
                "{a:?} crosses {b:?}"
            );
        }
    }
    if let Some(mp) = &bt.multipart {
        for p in &mp.parts {
            prop_assert!(body.encloses(p.span) && p.span.encloses(p.body));
            for s in p.name.iter().chain(&p.filename).chain(&p.content_type) {
                prop_assert!(p.span.encloses(*s));
            }
        }
        for d in &mp.delimiters {
            prop_assert!(body.encloses(*d));
        }
    }
    let d = m.body_detection();
    if let BodyKind::Multipart { boundary: Some(b) } = d.kind {
        prop_assert!(b.end <= m.len());
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(384))]

    #[test]
    fn arbitrary_bodies_never_panic_and_spans_stay_in_body(
        ct in proptest::sample::select(CONTENT_TYPES),
        body in prop_oneof![body_ish(), proptest::collection::vec(any::<u8>(), 0..300)],
        sniff in 1usize..64,
    ) {
        let ct = (!ct.is_empty()).then_some(ct);
        let m = resp_with(ct, "", &body);
        check_body_invariants(&m)?;
        let small = m.clone().with_body_limits(BodyLimits { sniff_bytes: sniff, max_tokenize_bytes: 1 << 20 });
        check_body_invariants(&small)?;
        for o in m.body_span().start..=m.len() {
            if let Some(tk) = m.token_at(o) {
                prop_assert!(tk.span.contains(o));
            }
        }
        let mut sel = Span::empty(m.body_span().start);
        for _ in 0..12 {
            let next = m.expand_selection(sel);
            prop_assert!(next.encloses(sel));
            if next == sel {
                break;
            }
            sel = next;
        }
    }
}
