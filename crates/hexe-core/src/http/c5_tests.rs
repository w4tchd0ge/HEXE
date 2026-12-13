//! Round-trip safety [C5]: raw bytes survive parsing and edits byte for
//! byte, and the opt-in `Content-Length` fix changes nothing but the
//! `Content-Length` line(s), keeping the head's line endings.

use proptest::prelude::*;

use super::*;

fn req(s: &str) -> HttpMessage {
    HttpMessage::request(s.as_bytes().to_vec())
}

fn mismatch(s: &str) -> Option<LengthMismatch> {
    req(s).content_length_mismatch()
}

/// Playtest B7 review: the fix is on by default in Recast and Ritual, so
/// what it does to a repeated `Content-Length` is pinned: the first is
/// rewritten to the body length and the others are removed, nothing else
/// moves. (The request pane says so before the cast; the per-tab switch
/// keeps both as written.)
#[test]
fn the_fix_collapses_repeated_content_lengths_into_one() {
    let m = req("POST / HTTP/1.1\r\nContent-Length: 3\r\nHost: h\r\nContent-Length: 99\r\ncontent-length: 0\r\n\r\nabcde");
    assert_eq!(
        m.content_length_mismatch().map(|x| x.declared),
        Some(DeclaredLength::Repeated)
    );
    let u = m.with_updated_content_length().unwrap();
    assert_eq!(
        u.as_bytes(),
        b"POST / HTTP/1.1\r\nContent-Length: 5\r\nHost: h\r\n\r\nabcde"
    );
    // Two that agree with the body are still two: collapsed as well.
    let m = req("POST / HTTP/1.1\r\nContent-Length: 3\r\nContent-Length: 3\r\n\r\nabc");
    let u = m.with_updated_content_length().unwrap();
    assert_eq!(
        u.as_bytes(),
        b"POST / HTTP/1.1\r\nContent-Length: 3\r\n\r\nabc"
    );
}

/// Playtest B7 review: a head that names `Transfer-Encoding` in any
/// spelling keeps every length as written. These are the spellings servers
/// disagree about; a tester writes them on purpose, and a rewritten or
/// added `Content-Length` would spoil the test.
#[test]
fn any_spelling_of_transfer_encoding_leaves_lengths_alone() {
    let spellings = [
        "Transfer-Encoding: chunked",
        "transfer-encoding:chunked",
        "Transfer-Encoding : chunked",
        "Transfer-Encoding\t: chunked",
        " Transfer-Encoding: chunked",
        "\tTransfer-Encoding: chunked",
        "Transfer_Encoding: chunked",
        "Transfer-Encoding\x0b: chunked",
        "Transfer-Encoding\x00: chunked",
        "X: y\r\n Transfer-Encoding: chunked",
        "Transfer-Encoding",
        "Transfer-Encoding: xchunked",
        "Transfer-Encoding: identity",
        "Transfer-\r\n Encoding: chunked",
    ];
    for te in spellings {
        for cl in [
            "",
            "Content-Length: 4\r\n",
            "Content-Length: 4\r\nContent-Length: 6\r\n",
        ] {
            let raw =
                format!("POST / HTTP/1.1\r\nHost: h\r\n{cl}{te}\r\n\r\n3\r\nabc\r\n0\r\n\r\n");
            let m = req(&raw);
            // The last one is not one name on one line: the only spelling
            // listed here that is not recognised, kept as a known limit.
            let known = !te.starts_with("Transfer-\r");
            assert_eq!(m.names_transfer_encoding(), known, "{te:?}");
            if known {
                assert_eq!(m.content_length_mismatch(), None, "{te:?} {cl:?}");
                let u = m.with_updated_content_length().unwrap();
                assert_eq!(u.as_bytes(), raw.as_bytes(), "{te:?} {cl:?}");
            }
        }
    }
    // Not a name: a value or a body that says it changes nothing.
    for raw in [
        "POST / HTTP/1.1\r\nX-Note: transfer-encoding\r\nContent-Length: 1\r\n\r\nabc",
        "POST /?transfer-encoding=1 HTTP/1.1\r\nContent-Length: 1\r\n\r\nabc",
        "POST / HTTP/1.1\r\nContent-Length: 1\r\n\r\nTransfer-Encoding: chunked",
    ] {
        let m = req(raw);
        assert!(!m.names_transfer_encoding(), "{raw:?}");
        assert!(m.content_length_mismatch().is_some(), "{raw:?}");
    }
}

#[test]
fn mismatch_reports_what_the_head_declares() {
    assert_eq!(
        mismatch("POST / HTTP/1.1\r\nContent-Length: 3\r\n\r\nabc"),
        None
    );
    assert_eq!(mismatch("GET / HTTP/1.1\r\nHost: h\r\n\r\n"), None);
    assert_eq!(
        mismatch("POST / HTTP/1.1\r\nContent-Length: 2\r\n\r\nabc"),
        Some(LengthMismatch {
            declared: DeclaredLength::Value(2),
            body: 3
        })
    );
    assert_eq!(
        mismatch("POST / HTTP/1.1\r\nHost: h\r\n\r\nabc").map(|m| m.declared),
        Some(DeclaredLength::Missing)
    );
    assert_eq!(
        mismatch("POST / HTTP/1.1\r\nContent-Length: 3x\r\n\r\nabc").map(|m| m.declared),
        Some(DeclaredLength::Invalid)
    );
    assert_eq!(
        mismatch("POST / HTTP/1.1\r\nContent-Length:\r\n\r\nabc").map(|m| m.declared),
        Some(DeclaredLength::Invalid)
    );
    assert_eq!(
        mismatch("POST / HTTP/1.1\r\nContent-Length: 99999999999999999999999\r\n\r\nabc")
            .map(|m| m.declared),
        Some(DeclaredLength::Invalid)
    );
    // Even two equal values are a smuggling vector worth showing.
    assert_eq!(
        mismatch("POST / HTTP/1.1\r\nContent-Length: 3\r\nContent-Length: 3\r\n\r\nabc")
            .map(|m| m.declared),
        Some(DeclaredLength::Repeated)
    );
    // A stale length over an empty body still mismatches.
    assert_eq!(
        mismatch("POST / HTTP/1.1\r\nContent-Length: 5\r\n\r\n"),
        Some(LengthMismatch {
            declared: DeclaredLength::Value(5),
            body: 0
        })
    );
    // Transfer-Encoding frames the body: nothing for Content-Length to fix.
    assert_eq!(
        mismatch(
            "POST / HTTP/1.1\r\nContent-Length: 1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n"
        ),
        None
    );
    // Value whitespace is not part of the value; leading zeros are a number.
    assert_eq!(
        mismatch("POST / HTTP/1.1\r\nContent-Length:  003 \r\n\r\nabc"),
        None
    );
}

#[test]
fn fix_leaves_an_equal_but_unusual_length_alone() {
    // The indicator says nothing is wrong, so the fix changes nothing.
    let raw = "POST / HTTP/1.1\r\nContent-Length: 003\r\n\r\nabc";
    let m = req(raw);
    let u = m
        .with_updated_content_length()
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(u.as_bytes(), raw.as_bytes());
}

#[test]
fn fix_keeps_an_lf_head_lf() {
    let m = req("POST / HTTP/1.1\nHost: h\n\nabc");
    let u = m
        .with_updated_content_length()
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        u.as_bytes(),
        b"POST / HTTP/1.1\nHost: h\nContent-Length: 3\n\nabc"
    );
}

#[test]
fn fix_on_a_response() {
    let m = HttpMessage::response(&b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\nhello"[..]);
    let u = m
        .with_updated_content_length()
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        u.as_bytes(),
        b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello"
    );
}

// ---- properties ---------------------------------------------------------------

/// Removes every `Content-Length` line (terminator included).
fn without_content_length(m: &HttpMessage) -> Vec<u8> {
    let mut m = m.clone();
    if let Err(e) = m.remove_header("content-length") {
        panic!("{e}");
    }
    m.as_bytes().to_vec()
}

/// Positions of LFs not preceded by CR, and of CRs not followed by LF.
fn bare_breaks(bytes: &[u8]) -> (usize, usize) {
    let lf = bytes
        .iter()
        .enumerate()
        .filter(|(i, b)| **b == b'\n' && (*i == 0 || bytes.get(i - 1) != Some(&b'\r')))
        .count();
    let cr = bytes
        .iter()
        .enumerate()
        .filter(|(i, b)| **b == b'\r' && bytes.get(i + 1) != Some(&b'\n'))
        .count();
    (lf, cr)
}

fn header_line() -> impl Strategy<Value = (String, String)> {
    let name = prop_oneof![
        Just("Host".to_owned()),
        Just("Content-Length".to_owned()),
        Just("content-length".to_owned()),
        Just("Content-Type".to_owned()),
        Just("X-Test".to_owned()),
        Just("Cookie".to_owned()),
    ];
    let value = prop_oneof![
        "[0-9]{1,4}",
        "[ -~]{0,12}",
        Just(" 12 ".to_owned()),
        Just(String::new()),
    ];
    (name, value)
}

/// A request with a CRLF or LF head, random headers (some
/// `Content-Length`s, right, wrong or invalid) and a random body.
fn message() -> impl Strategy<Value = Vec<u8>> {
    (
        prop::bool::ANY,
        prop::collection::vec(header_line(), 0..6),
        prop::collection::vec(any::<u8>(), 0..64),
        prop::bool::ANY,
    )
        .prop_map(|(lf, headers, body, response)| {
            let eol: &[u8] = if lf { b"\n" } else { b"\r\n" };
            let mut out = if response {
                b"HTTP/1.1 200 OK".to_vec()
            } else {
                b"POST /p?q=1 HTTP/1.1".to_vec()
            };
            out.extend_from_slice(eol);
            for (n, v) in headers {
                out.extend_from_slice(n.as_bytes());
                out.extend_from_slice(b": ");
                out.extend_from_slice(v.as_bytes());
                out.extend_from_slice(eol);
            }
            out.extend_from_slice(eol);
            out.extend_from_slice(&body);
            out
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// Unedited messages round-trip byte-exactly, however malformed, and
    /// however much of the lazy parse has been read.
    #[test]
    fn any_bytes_round_trip_unchanged(bytes in prop::collection::vec(any::<u8>(), 0..512)) {
        let m = HttpMessage::detect(bytes.clone());
        let _ = (m.headers().len(), m.body().len(), m.tokens().len(), m.regions().len());
        let _ = (m.body_detection(), m.content_length_mismatch());
        prop_assert_eq!(m.as_bytes(), &bytes[..]);
        let owned = m.clone().into_bytes();
        prop_assert_eq!(owned.as_ref(), &bytes[..]);
    }

    /// An edit changes exactly its span, and replacing the new bytes with
    /// the old ones restores the original byte for byte.
    #[test]
    fn edits_touch_only_their_span_and_invert(
        bytes in prop::collection::vec(any::<u8>(), 0..256),
        a in any::<prop::sample::Index>(),
        b in any::<prop::sample::Index>(),
        insert in prop::collection::vec(any::<u8>(), 0..32),
    ) {
        let len = bytes.len() + 1;
        let (x, y) = (a.index(len), b.index(len));
        let span = Span::new(x.min(y), x.max(y));
        let mut m = HttpMessage::request(bytes.clone());
        let removed = m.span_bytes(span).to_vec();
        prop_assert!(m.replace_span(span, &insert).is_ok());
        let mut want = bytes[..span.start].to_vec();
        want.extend_from_slice(&insert);
        want.extend_from_slice(&bytes[span.end..]);
        prop_assert_eq!(m.as_bytes(), &want[..]);
        let back = Span::new(span.start, span.start + insert.len());
        prop_assert!(m.replace_span(back, &removed).is_ok());
        prop_assert_eq!(m.as_bytes(), &bytes[..]);
    }

    /// The fix rewrites `Content-Length` lines only: everything else is
    /// byte-identical, the body is untouched, the result matches, no bare
    /// LF or CR appears, and fixing twice changes nothing more.
    #[test]
    fn content_length_fix_changes_only_content_length(raw in message()) {
        let m = HttpMessage::detect(raw.clone());
        let u = match m.with_updated_content_length() {
            Ok(u) => u,
            Err(e) => return Err(TestCaseError::fail(format!("{e}"))),
        };
        prop_assert_eq!(u.body(), m.body());
        if m.content_length_mismatch().is_none() {
            prop_assert_eq!(u.as_bytes(), &raw[..]);
        }
        prop_assert_eq!(u.content_length_mismatch(), None);
        prop_assert_eq!(without_content_length(&u), without_content_length(&m));
        let head = |x: &HttpMessage| x.as_bytes()[..x.body_span().start].to_vec();
        prop_assert_eq!(bare_breaks(&head(&u)).1, bare_breaks(&head(&m)).1);
        let has_crlf = |h: &[u8]| h.windows(2).any(|w| w == b"\r\n".as_slice());
        if !has_crlf(&head(&m)) {
            prop_assert!(!has_crlf(&head(&u)));
        } else {
            prop_assert_eq!(bare_breaks(&head(&u)).0, 0);
        }
        let again = match u.with_updated_content_length() {
            Ok(a) => a,
            Err(e) => return Err(TestCaseError::fail(format!("{e}"))),
        };
        prop_assert_eq!(again.as_bytes(), u.as_bytes());
    }
}
