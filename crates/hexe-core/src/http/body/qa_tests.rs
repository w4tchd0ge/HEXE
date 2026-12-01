//! QA review tests [C2]: multipart delimiter strictness and memory bounds,
//! `filename*`, part-body exactness for insertion points, detection false
//! positives and mismatch flags, deep nesting, and limit-driven cache
//! invalidation.

use super::super::multipart::{MAX_PARTS, MAX_PART_HEADERS};
use super::super::*;
use super::*;

fn post(ct: &str, body: &[u8]) -> HttpMessage {
    let mut raw =
        format!("POST /up HTTP/1.1\r\nHost: x\r\nContent-Type: {ct}\r\n\r\n").into_bytes();
    raw.extend_from_slice(body);
    HttpMessage::request(raw)
}

fn resp(ct: Option<&str>, extra: &str, body: &[u8]) -> HttpMessage {
    let mut raw = b"HTTP/1.1 200 OK\r\n".to_vec();
    if let Some(ct) = ct {
        raw.extend_from_slice(format!("Content-Type: {ct}\r\n").as_bytes());
    }
    raw.extend_from_slice(extra.as_bytes());
    raw.extend_from_slice(b"\r\n");
    raw.extend_from_slice(body);
    HttpMessage::response(raw)
}

fn t(m: &HttpMessage, s: Span) -> String {
    m.span_text(s).into_owned()
}

fn mp(m: &HttpMessage) -> Multipart {
    m.parsed()
        .multipart
        .clone()
        .unwrap_or_else(|| panic!("multipart"))
}

fn bodies(m: &HttpMessage) -> Vec<String> {
    mp(m).parts.iter().map(|p| t(m, p.body)).collect()
}

/// Values of the body params, as F1 insertion points would see them.
fn values(m: &HttpMessage) -> Vec<String> {
    m.body_params()
        .iter()
        .map(|p| p.value.map(|v| t(m, v)).unwrap_or_default())
        .collect()
}

// ---- multipart delimiters ------------------------------------------------

#[test]
fn boundary_as_line_prefix_inside_a_part_does_not_split_it() {
    // Regression: `--XyZabc` used to count as a delimiter, truncating the
    // value to "v1" and inventing an empty second part.
    let body = b"--XyZ\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nv1\r\n--XyZabc\r\nmore\r\n--XyZ--\r\n";
    let m = post("multipart/form-data; boundary=XyZ", body);
    assert_eq!(bodies(&m), ["v1\r\n--XyZabc\r\nmore"]);
    assert_eq!(values(&m), ["v1\r\n--XyZabc\r\nmore"]);
    assert!(mp(&m).closed);

    // `--XyZ--suffix` is not a close delimiter either.
    let body = b"--XyZ\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nx\r\n--XyZ--not-the-end\r\n--XyZ--";
    let m = post("multipart/form-data; boundary=XyZ", body);
    assert_eq!(values(&m), ["x\r\n--XyZ--not-the-end"]);
}

#[test]
fn transport_padding_preamble_and_epilogue() {
    let body = b"preamble --b\r\n--b \t\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nv\r\n--b--  \r\nepilogue\r\n--b\r\nignored";
    let m = post("multipart/form-data; boundary=b", body);
    let p = mp(&m);
    let delims: Vec<_> = p.delimiters.iter().map(|d| t(&m, *d)).collect();
    assert_eq!(delims, ["--b \t", "--b--  "]);
    assert!(p.closed && !p.truncated);
    assert_eq!(values(&m), ["v"]);
    // A delimiter at the very end of the body with a lone CR is accepted.
    let m = post(
        "multipart/form-data; boundary=b",
        b"--b\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nv\r\n--b--\r",
    );
    assert!(mp(&m).closed);
}

#[test]
fn part_body_excludes_only_the_line_break_before_the_delimiter() {
    // Insertion points (F1) replace exactly the part body: one CRLF (or LF)
    // before the next delimiter belongs to the delimiter, nothing more.
    let body = b"--b\r\nContent-Disposition: form-data; name=\"cr\"\r\n\r\nab\r\r\n--b\r\nContent-Disposition: form-data; name=\"blank\"\r\n\r\n\r\n\r\n--b\r\nContent-Disposition: form-data; name=\"empty\"\r\n\r\n\r\n--b\nContent-Disposition: form-data; name=\"lf\"\n\nz\n\n--b--";
    let m = post("multipart/form-data; boundary=b", body);
    assert_eq!(values(&m), ["ab\r", "\r\n", "", "z\n"]);
    // The empty value still has a position to insert at.
    let empty = m.body_params()[2]
        .value
        .unwrap_or_else(|| panic!("empty value"));
    assert!(empty.is_empty());
    assert_eq!(&m.as_bytes()[empty.start - 4..empty.start], b"\r\n\r\n");
    // Replacing a part body with a payload keeps the message well-formed.
    let v = m.body_params()[0].value.unwrap_or_else(|| panic!("value"));
    let mut edited = m.clone();
    edited
        .replace_span(v, b"PAYLOAD")
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(values(&edited), ["PAYLOAD", "\r\n", "", "z\n"]);
}

#[test]
fn param_semantics_for_multipart() {
    let body =
        b"--b\r\nContent-Disposition: form-data; name=\"f\"; filename=\"a.txt\"\r\n\r\nx\r\n--b--";
    let m = post("multipart/form-data; boundary=b", body);
    let p = m.body_params()[0];
    assert_eq!(p.eq, None);
    assert_eq!(t(&m, p.name), "f");
    assert_eq!(p.value.map(|v| t(&m, v)).as_deref(), Some("x"));
    // `span` runs from the name through the part body (headers included);
    // it is not a selection token.
    assert_eq!(p.span.start, p.name.start);
    assert_eq!(Some(p.span.end), p.value.map(|v| v.end));
    assert!(!m.tokens().iter().any(|tk| tk.span == p.span));
}

#[test]
fn uppercase_part_headers_and_ext_filename() {
    let body = b"--b\r\nCONTENT-DISPOSITION: FORM-DATA; NAME=\"f\"; FILENAME*=UTF-8''r%C3%A9.pdf\r\nCONTENT-TYPE: text/plain\r\n\r\nx\r\n--b--";
    let m = post("multipart/form-data; boundary=b", body);
    let part = mp(&m).parts[0].clone();
    assert_eq!(part.name.map(|s| t(&m, s)).as_deref(), Some("f"));
    assert_eq!(
        part.filename.map(|s| t(&m, s)).as_deref(),
        Some("UTF-8''r%C3%A9.pdf")
    );
    assert_eq!(
        part.content_type.map(|s| t(&m, s)).as_deref(),
        Some("text/plain")
    );
    // A plain `filename` wins over `filename*`, in either order.
    let body = b"--b\r\nContent-Disposition: form-data; name=\"f\"; filename*=UTF-8''x.bin; filename=\"plain.bin\"\r\n\r\nx\r\n--b--";
    let m = post("multipart/form-data; boundary=b", body);
    let part = mp(&m).parts[0].clone();
    assert_eq!(
        part.filename.map(|s| t(&m, s)).as_deref(),
        Some("plain.bin")
    );
}

// ---- multipart memory bounds (eager parse of untrusted traffic) ---------

#[test]
fn part_count_is_bounded() {
    // Regression: 8 MiB of `--b\n` produced two million parts (~300 MB)
    // from any head accessor, since multipart is parsed eagerly.
    let body: Vec<u8> = b"--b\n".iter().copied().cycle().take(1 << 20).collect();
    let m = post("multipart/form-data; boundary=b", &body);
    let _ = m.method();
    let p = mp(&m);
    assert_eq!(p.parts.len(), MAX_PARTS);
    assert!(p.truncated);
    // The last modelled part is bounded by the next delimiter, not the end.
    let last = p.parts.last().unwrap_or_else(|| panic!("parts"));
    assert!(last.span.end < m.len() - 4);
}

#[test]
fn part_header_count_is_bounded_and_body_still_found() {
    let mut body = b"--b\r\nContent-Disposition: form-data; name=\"a\"\r\n".to_vec();
    for _ in 0..MAX_PART_HEADERS + 10 {
        body.extend_from_slice(b"X: y\r\n \tfolded\r\n");
    }
    body.extend_from_slice(b"\r\nVALUE\r\n--b--");
    let m = post("multipart/form-data; boundary=b", &body);
    let p = mp(&m);
    assert!(p.truncated);
    assert_eq!(p.parts[0].headers.len(), MAX_PART_HEADERS);
    assert_eq!(values(&m), ["VALUE"]);
    // Kept headers are not stretched over skipped lines by folding.
    let last = p.parts[0].headers.last().unwrap_or_else(|| panic!("h"));
    assert!(last.line.len() < 32, "{:?}", t(&m, last.line));
}

#[test]
fn small_multipart_is_not_truncated() {
    let body = b"--b\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\n1\r\n--b--";
    let m = post("multipart/form-data; boundary=b", body);
    assert!(!mp(&m).truncated);
}

// ---- detection -------------------------------------------------------------

fn det(ct: Option<&str>, body: &str) -> Detection {
    resp(ct, "", body.as_bytes()).body_detection().clone()
}

#[test]
fn plain_text_false_positives() {
    for b in [
        "<3 you",
        "{not json",
        "see a=b and c",
        "Hello world",
        "1234",
        "[x]",
    ] {
        assert_eq!(det(None, b).kind, BodyKind::PlainText, "{b:?}");
    }
}

#[test]
fn security_relevant_mismatches_are_flagged() {
    let d = det(Some("text/html"), "{\"a\":1}");
    assert_eq!(
        (d.kind, d.sniffed, d.mismatch),
        (BodyKind::Html, Some(BodyKind::Json), true)
    );
    let d = det(Some("application/json"), "<html><body>x</body></html>");
    assert_eq!((d.kind, d.mismatch), (BodyKind::Json, true));
    let d = det(Some("application/javascript"), "[1,2]");
    assert!(!d.mismatch, "JSON is valid JavaScript");
}

#[test]
fn charset_parameter_forms() {
    let d = det(Some("TEXT/HTML; Charset=\"UTF-8\"; q=1"), "<p>");
    assert_eq!(
        (d.kind, d.charset.as_deref()),
        (BodyKind::Html, Some("utf-8"))
    );
    assert_eq!(d.media_type.as_deref(), Some("text/html"));
    let d = det(Some("text/html;foo=\"a;b\";charset=ISO-8859-1"), "<p>");
    assert_eq!(d.charset.as_deref(), Some("iso-8859-1"));
}

#[test]
fn hundred_thousand_nested_brackets_do_not_overflow() {
    let body = vec![b'['; 100_000];
    for ct in [None, Some("application/json")] {
        let m = resp(ct, "", &body);
        let bt = m.body_tokens();
        assert_eq!(bt.detection.kind, BodyKind::Json);
        assert_eq!(bt.selectable.len(), 100_000);
        let end = m.len() - 1;
        assert!(m.token_at(end).is_some());
        let _ = m.expand_selection(Span::empty(end));
    }
}

#[test]
fn changing_limits_invalidates_both_caches() {
    let mut m = resp(None, "", b"{\"a\":1}");
    assert_eq!(m.body_tokens().status, TokenizeStatus::Tokenized);
    m.set_body_limits(BodyLimits {
        sniff_bytes: 8,
        max_tokenize_bytes: 3,
    });
    assert_eq!(
        m.body_tokens().status,
        TokenizeStatus::Skipped(SkipReason::TooLarge { len: 7, limit: 3 })
    );
    // Sniffing a 1-byte prefix (`{`) is inconclusive: the detection cache
    // was rebuilt too.
    m.set_body_limits(BodyLimits {
        sniff_bytes: 1,
        max_tokenize_bytes: 1 << 20,
    });
    assert_eq!(m.body_detection().kind, BodyKind::Json);
    let m = m.with_body_limits(BodyLimits::default());
    assert_eq!(m.body_tokens().status, TokenizeStatus::Tokenized);
}
