//! Hostile input for the code that decodes and searches traffic: work and
//! output must stay in proportion to the input, and the insertion detectors
//! must hold their rules on any mix of their own syntax.
//!
//! The growth tests count bytes the code returns, on inputs of a few tens
//! of KiB, so they need neither a clock nor much memory. The peak-memory
//! cases are in `crash_decode_memory.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "../src/test_clock.rs"]
mod test_clock;

use std::time::Duration;

use proptest::prelude::*;

use hexe_core::find::{Mode, Pattern};
use hexe_core::http::{HttpMessage, Span};
use hexe_core::insertion::{discover, discover_with, validate, DiscoverOptions};
use hexe_core::plugin::{
    discover_all_points_with_builtins, GraphqlDetector, InsertionDetector, JwtDetector,
    MultipartMetaDetector, NestedEncodingDetector, XmlDetector, MAX_DETECTED_POINTS,
};
use hexe_core::recast::convert::{convert_body, BodyFormat, ConvertOptions};

const OPTS: DiscoverOptions = DiscoverOptions {
    headers: true,
    host: true,
    structural: true,
};

/// Most name and path bytes the points of a request of some 30 KiB may
/// hold together: 1 KiB for each of 8192 points.
const NAMES_MAX: usize = 8 << 20;

fn post(ctype: &str, body: &[u8]) -> HttpMessage {
    let mut raw = format!(
        "POST /x HTTP/1.1\r\nHost: h.test\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    raw.extend_from_slice(body);
    HttpMessage::request(raw)
}

/// `{"KKK…":[0,0,…]}` with a key of `key` bytes and `leaves` numbers.
fn long_key_many_leaves(key: usize, leaves: usize) -> String {
    format!(
        "{{\"{}\":[{}0]}}",
        "K".repeat(key),
        "0,".repeat(leaves.saturating_sub(1))
    )
}

/// The bytes the names and json-paths of `msg`'s points take.
fn name_bytes(msg: &HttpMessage) -> usize {
    discover(msg)
        .points
        .iter()
        .map(|p| p.name.len() + p.context.json_path().map_or(0, str::len))
        .sum()
}

// --- JSON insertion points -------------------------------------------------

/// Every array element gets a copy of the whole path, the long key included:
/// a 16 KiB body becomes 32 MiB of paths, and a 2 MiB one hundreds of GiB.
#[test]
fn json_point_paths_do_not_multiply_a_long_key_by_the_leaves() {
    let msg = post(
        "application/json",
        long_key_many_leaves(8192, 4096).as_bytes(),
    );
    let total = name_bytes(&msg);
    assert!(
        total <= NAMES_MAX,
        "a {} byte body gave {total} bytes of point names and paths",
        msg.body().len()
    );
}

/// `[0,[0,[0,…`: the path grows with the depth and every level has a leaf.
#[test]
fn json_point_paths_do_not_multiply_depth_by_the_leaves() {
    let msg = post("application/json", "[0,".repeat(4096).as_bytes());
    let total = name_bytes(&msg);
    assert!(
        total <= NAMES_MAX,
        "a {} byte body gave {total} bytes of point names and paths",
        msg.body().len()
    );
}

// --- XML insertion points --------------------------------------------------

/// Each attribute point is named `<element>@<attr>`: a 64 KiB element name
/// is copied into all 256 of them.
#[test]
fn xml_point_names_do_not_multiply_a_long_element_name() {
    let body = format!("<{} {}/>", "E".repeat(64 * 1024), "a=\"1\" ".repeat(400));
    let msg = post("application/xml", body.as_bytes());
    let found = XmlDetector::new().detect(&msg, OPTS);
    assert!(found.len() <= MAX_DETECTED_POINTS, "{}", found.len());
    let total: usize = found.iter().map(|p| p.name.len()).sum();
    assert!(
        total <= 1 << 20,
        "a {} byte body gave {total} bytes of point names",
        body.len()
    );
}

/// The name is still built for every attribute after the 256-point cap:
/// a 1 MiB body copies about 45 GiB. Slow (seconds) while it fails.
#[test]
fn xml_attributes_past_the_point_cap_cost_no_name() {
    let body = format!("<{} {}/>", "E".repeat(512 * 1024), "a=\"\" ".repeat(90_000));
    let msg = post("application/xml", body.as_bytes());
    let work = test_clock::thread_cpu();
    let found = XmlDetector::new().detect(&msg, OPTS);
    let took = test_clock::thread_cpu().saturating_sub(work);
    assert!(found.len() <= MAX_DETECTED_POINTS, "{}", found.len());
    assert!(
        took < Duration::from_secs(1),
        "a {} byte body took {took:?} of CPU",
        body.len()
    );
}

// --- body conversion -------------------------------------------------------

/// An array becomes one field per element, each with a copy of the name: a
/// conversion must refuse or bound that, not write 32 MiB for 16 KiB.
#[test]
fn converting_a_json_array_bounds_the_repeated_name() {
    let msg = post(
        "application/json",
        long_key_many_leaves(8192, 4096).as_bytes(),
    );
    if let Ok((out, _)) = convert_body(&msg, BodyFormat::Form, &ConvertOptions::default()) {
        assert!(
            out.body().len() <= NAMES_MAX,
            "a {} byte body became {} bytes",
            msg.body().len(),
            out.body().len()
        );
    }
}

// --- find with a user regex ------------------------------------------------

/// The least CPU time of three runs of `f`.
fn best_of_three(mut f: impl FnMut()) -> Duration {
    (0..3)
        .map(|_| {
            let start = test_clock::thread_cpu();
            f();
            test_clock::thread_cpu().saturating_sub(start)
        })
        .min()
        .unwrap()
}

/// The `find` module promises linear time. A pattern whose first branch
/// reads on to the end of the text before the second one matches reads the
/// rest of the text again for every match: four times the text costs
/// sixteen times the work.
#[test]
#[ignore = "open finding CRASHDECODE-6: find_all is quadratic for a pattern that reads ahead"]
fn find_all_stays_linear_when_each_match_reads_ahead() {
    let p = Pattern::compile("x[^z]*z|x", Mode::Regex, true).unwrap();
    let small = vec![b'x'; 2_000];
    let large = vec![b'x'; 8_000];
    assert_eq!(p.find_all(&small, None).spans.len(), small.len());
    let a = best_of_three(|| drop(p.find_all(&small, None)));
    let b = best_of_three(|| drop(p.find_all(&large, None)));
    assert!(
        b < a.saturating_mul(9),
        "2 000 bytes took {a:?}, 8 000 bytes {b:?}"
    );
}

// --- properties of the insertion detectors ---------------------------------

/// Pieces of every syntax the detectors read, whole and broken.
fn fragment() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        4 => prop::sample::select(vec![
            // JSON
            "{", "}", "[", "]", ":", ",", "\"", "\\", "\\u00e9", "\\ud800", "\"k\":", "\"v\"",
            "1e9", "-", "true", "null",
            // GraphQL
            "{\"query\":\"", "query=", "query Q($a: Int = 1) ", "mutation ", "a(b: \\\"c\\\") ",
            "a(b: \"c\")", "\"\"\"", "...", "@include(if: $x)", "# c\n", "$", "(", ")", "!",
            // XML
            "<?xml version=\"1.0\"?>", "<!DOCTYPE a [<!ENTITY b \"c\">]>", "<a>", "</a>", "<a/>",
            "<a b=\"c\">", "<a b='", "<![CDATA[", "]]>", "<!--", "-->", "&amp;", "&#x0;", "&b;",
            // JWT, base64 and percent-encoding
            "eyJhbGciOiJub25lIn0", ".", "eyJhIjoxfQ", "eyJhIjoiYiJ9", "=", "==", "&", ";", "%",
            "%7B%22a%22%3A1%7D", "%25", "%zz", "+", "YT0xJmI9Mg==",
            // multipart
            "--B\r\n", "--B--", "\r\n\r\n", "\r\n", "Content-Type: text/plain\r\n",
            "Content-Disposition: form-data; name=\"a\"; filename=\"b\"\r\n",
            "Content-Disposition: form-data; name=\"a\\\"; filename=\"",
            // text at character boundaries
            "é", "\u{feff}", "🧙", " ",
        ])
        .prop_map(|s| s.as_bytes().to_vec()),
        1 => prop::collection::vec(any::<u8>(), 0..6),
    ]
}

fn soup() -> impl Strategy<Value = Vec<u8>> {
    prop::collection::vec(fragment(), 0..24).prop_map(|v| v.concat())
}

fn detectors() -> Vec<Box<dyn InsertionDetector>> {
    vec![
        Box::new(NestedEncodingDetector::new()),
        Box::new(JwtDetector::new()),
        Box::new(XmlDetector::new()),
        Box::new(GraphqlDetector::new()),
        Box::new(MultipartMetaDetector::new()),
    ]
}

/// Every detector, the merged result and the built-in discovery on `msg`:
/// detectors stay within their cap and the message, and every point that is
/// offered is valid (rule 7).
fn check_points(msg: &HttpMessage) -> Result<(), TestCaseError> {
    for d in detectors() {
        let found = d.detect(msg, OPTS);
        prop_assert!(found.len() <= MAX_DETECTED_POINTS);
        for p in found {
            prop_assert!(
                p.span.start <= p.span.end && p.span.end <= msg.as_bytes().len(),
                "{}: {:?} ({})",
                d.meta().id,
                p.span,
                p.name
            );
        }
    }
    let all = discover_all_points_with_builtins(None, msg, OPTS);
    let spans: Vec<Span> = all.points.iter().map(|p| p.span).collect();
    prop_assert!(validate(msg.as_bytes(), &spans).is_ok());
    for p in &all.layered {
        prop_assert!(validate(msg.as_bytes(), &[p.span]).is_ok());
    }
    let found = discover_with(msg, OPTS);
    let spans: Vec<Span> = found.points.iter().map(|p| p.span).collect();
    prop_assert!(validate(msg.as_bytes(), &spans).is_ok());
    for p in &found.structural {
        prop_assert!(validate(msg.as_bytes(), &[p.span]).is_ok());
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    /// Any mix of the syntaxes as a body, under each declared type.
    #[test]
    fn detectors_hold_their_rules_on_any_body(
        body in soup(),
        ctype in prop::sample::select(vec![
            "application/json",
            "application/graphql",
            "application/xml",
            "application/soap+xml",
            "application/x-www-form-urlencoded",
            "multipart/form-data; boundary=B",
            "text/plain",
        ]),
    ) {
        check_points(&post(ctype, &body))?;
    }

    /// The same mix where a value sits in the head.
    #[test]
    fn detectors_hold_their_rules_on_any_head(query in soup(), cookie in soup(), auth in soup()) {
        let mut raw = b"GET /p?q=".to_vec();
        raw.extend_from_slice(&query);
        raw.extend_from_slice(b" HTTP/1.1\r\nHost: h.test\r\nCookie: s=");
        raw.extend_from_slice(&cookie);
        raw.extend_from_slice(b"\r\nAuthorization: Bearer ");
        raw.extend_from_slice(&auth);
        raw.extend_from_slice(b"\r\n\r\n");
        check_points(&HttpMessage::request(raw))?;
    }
}

// --- the limits themselves ---------------------------------------------------

fn paths(msg: &HttpMessage) -> Vec<String> {
    discover(msg)
        .points
        .iter()
        .filter_map(|p| p.context.json_path().map(str::to_owned))
        .collect()
}

#[test]
fn ordinary_json_keeps_every_full_path() {
    let body =
        r#"{"user":{"profile":{"emails":["a@h.test","b@h.test"]}},"":{"x":1},"n":[[1,2],[3]]}"#;
    let msg = post("application/json", body.as_bytes());
    assert!(!discover(&msg).json_omitted.any());
    let got = paths(&msg);
    assert_eq!(got.len(), 6, "{got:?}");
    assert_eq!(got[0], "user.profile.emails[0]");
    assert_eq!(got[1], "user.profile.emails[1]");
}

#[test]
fn a_json_path_is_whole_or_absent() {
    use hexe_core::insertion::MAX_JSON_PATH;
    for (len, listed) in [(MAX_JSON_PATH, true), (MAX_JSON_PATH + 1, false)] {
        let key = "k".repeat(len);
        let msg = post(
            "application/json",
            format!("{{\"{key}\":1,\"b\":2}}").as_bytes(),
        );
        let want: Vec<String> = if listed {
            vec![key, "b".into()]
        } else {
            vec!["b".into()]
        };
        assert_eq!(paths(&msg), want);
        assert_eq!(discover(&msg).json_omitted.long_paths, usize::from(!listed));
    }
}

#[test]
fn json_points_stop_at_the_count_limit_and_say_so() {
    use hexe_core::insertion::MAX_JSON_POINTS;
    for (values, truncated) in [(MAX_JSON_POINTS, false), (MAX_JSON_POINTS + 1, true)] {
        let body = format!("[{}0]", "0,".repeat(values - 1));
        let d = discover(&post("application/json", body.as_bytes()));
        assert_eq!(d.json_omitted.truncated, truncated, "{values}");
        assert_eq!(
            paths(&post("application/json", body.as_bytes())).len(),
            MAX_JSON_POINTS
        );
    }
}
