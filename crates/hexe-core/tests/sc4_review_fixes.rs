//! SC4 review fixes (ad357136): regression tests written for the fix round.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::{Duration, Instant};

use hexe_core::http::HttpMessage;
use hexe_core::insertion::{discover_with, Context, DiscoverOptions, MAX_STRUCTURAL_PER_FAMILY};

fn structural(msg: &HttpMessage) -> Vec<hexe_core::insertion::InsertionPoint> {
    discover_with(
        msg,
        DiscoverOptions {
            headers: true,
            host: true,
            structural: true,
        },
    )
    .structural
}

fn count(points: &[hexe_core::insertion::InsertionPoint], ctx: &Context) -> usize {
    points
        .iter()
        .filter(|p| std::mem::discriminant(&p.context) == std::mem::discriminant(ctx))
        .count()
}

/// Review item 2: 100k distinct parameter names must not cost a quadratic
/// scan on the UI thread, and each structural family is capped.
#[test]
fn a_hundred_thousand_names_are_linear_and_capped() {
    let query: Vec<String> = (0..100_000).map(|i| format!("p{i}=1")).collect();
    let raw = format!(
        "GET /a?{} HTTP/1.1\r\nHost: h.test\r\n\r\n",
        query.join("&")
    );
    let msg = HttpMessage::request(raw.into_bytes());
    let started = Instant::now();
    let points = structural(&msg);
    // A quadratic scan of 100k names is ~5e9 comparisons (minutes); the
    // linear pass is well under this generous bound even in a debug build.
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "took {:?}",
        started.elapsed()
    );
    assert_eq!(
        count(&points, &Context::ParamAppend),
        MAX_STRUCTURAL_PER_FAMILY
    );
    assert_eq!(
        count(&points, &Context::ParamName),
        MAX_STRUCTURAL_PER_FAMILY
    );
    // The single points are still there.
    assert_eq!(count(&points, &Context::Method), 1);
    assert_eq!(count(&points, &Context::PathFull), 1);
}

/// Same for a form body: `body.form.name` and `body.form.append`.
#[test]
fn a_hundred_thousand_form_names_are_capped() {
    let body: Vec<String> = (0..100_000).map(|i| format!("f{i}=1")).collect();
    let body = body.join("&");
    let raw = format!(
        "POST /a HTTP/1.1\r\nHost: h.test\r\nContent-Type: application/x-www-form-urlencoded\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let points = structural(&HttpMessage::request(raw.into_bytes()));
    assert!(count(&points, &Context::BodyFormName) <= MAX_STRUCTURAL_PER_FAMILY);
    assert!(count(&points, &Context::BodyFormAppend) <= MAX_STRUCTURAL_PER_FAMILY);
}

/// Repeated names still collapse to one append point each.
#[test]
fn repeated_names_give_one_append_point_each() {
    let msg = HttpMessage::request(b"GET /a?x=1&y=2&x=3 HTTP/1.1\r\nHost: h\r\n\r\n".to_vec());
    let names: Vec<String> = structural(&msg)
        .into_iter()
        .filter(|p| p.context == Context::ParamAppend)
        .map(|p| p.name)
        .collect();
    assert_eq!(names, ["x", "y"]);
}

use hexe_core::insertion::{build_request, BuildOptions, ContextQuery, Encoding, InsertionError};

fn point_at(msg: &HttpMessage, ctx: &Context) -> hexe_core::insertion::InsertionPoint {
    structural(msg)
        .into_iter()
        .find(|p| std::mem::discriminant(&p.context) == std::mem::discriminant(ctx))
        .unwrap_or_else(|| panic!("no {ctx:?} point"))
}

/// Items 5/6: a payload is sent only where its shape fits the point.
#[test]
fn payload_shapes_fit_only_their_point() {
    let header = Encoding::HeaderLine;
    assert!(header.fits(b"X-HTTP-Method-Override: HEAD"));
    assert!(!header.fits(b"_method=HEAD"), "no colon-less header line");
    let pair = Encoding::AppendPair {
        name: b"q".to_vec(),
        lead: "&".into(),
    };
    assert!(pair.fits(b"_method=HEAD"));
    assert!(pair.fits(b"hexeMassKey=hexeMassVal9"));
    assert!(pair.fits(b"plainmarker"), "a plain value repeats the name");
    assert!(pair.fits(b"http://example.test/x"), "a URL is a value");
    assert!(!pair.fits(b"X-HTTP-Method-Override: HEAD"));
    assert!(!pair.fits(b"\"hexeMassKey\":\"hexeMassVal9\""));
    let member = Encoding::JsonMember { comma: true };
    assert!(member.fits(b"\"hexeMassKey\":\"hexeMassVal9\""));
    assert!(!member.fits(b"hexeMassKey=hexeMassVal9"));
    // Other encodings take anything; an empty payload fits everywhere.
    assert!(Encoding::UrlForm.fits(b"a: b"));
    assert!(header.fits(b""));
}

/// Item 7: an appended `Content-Length` / `Transfer-Encoding` is refused.
#[test]
fn an_appended_framing_header_is_refused() {
    let msg = HttpMessage::request(b"GET /a HTTP/1.1\r\nHost: h\r\n\r\n".to_vec());
    let p = point_at(&msg, &Context::HeaderAppend);
    for payload in [
        &b"Content-Length: 5"[..],
        b"transfer-encoding: chunked",
        b" Transfer-Encoding : chunked",
    ] {
        assert!(!Encoding::HeaderLine.fits(payload), "{payload:?}");
        assert!(
            matches!(
                build_request(&msg, &[(&p, payload)], BuildOptions::default()),
                Err(InsertionError::FramingHeader { .. })
            ),
            "{payload:?}"
        );
    }
    let ok = build_request(&msg, &[(&p, &b"X-Probe: 1"[..])], BuildOptions::default())
        .expect("an ordinary header line builds");
    assert!(ok.header("X-Probe").is_some());
}

/// Item 10: a repeated name is repeated byte for byte (non-UTF-8 too).
#[test]
fn a_repeated_name_is_byte_exact() {
    let msg = HttpMessage::request(b"GET /a?n\xffm=1 HTTP/1.1\r\nHost: h\r\n\r\n".to_vec());
    let p = point_at(&msg, &Context::ParamAppend);
    assert!(matches!(&p.encoding, Encoding::AppendPair { name, .. } if name == b"n\xffm"));
    let out = build_request(&msg, &[(&p, &b"v"[..])], BuildOptions::default()).expect("builds");
    // The line-unsafe byte is escaped from the raw byte, never from U+FFFD.
    assert!(
        out.as_bytes()
            .starts_with(b"GET /a?n\xffm=1&n%FFm=v HTTP/1.1"),
        "{:?}",
        String::from_utf8_lossy(out.as_bytes())
    );
}

/// Item 9: broad queries never match names, keys or `path.full`.
#[test]
fn broad_queries_never_match_names_keys_or_the_whole_path() {
    for (broad, ctx) in [
        ("param", Context::ParamName),
        ("body.form", Context::BodyFormName),
        ("body.json", Context::BodyJsonKey),
        ("cookie", Context::CookieName),
        ("path", Context::PathFull),
    ] {
        assert!(
            !ContextQuery::parse(broad).matches(&ctx),
            "{broad} matched {ctx:?}"
        );
        assert!(
            ContextQuery::parse(&ctx.taxonomy()).matches(&ctx),
            "{ctx:?} by its label"
        );
    }
    // Value contexts still match broadly.
    assert!(ContextQuery::parse("param").matches(&Context::ParamValue));
    assert!(ContextQuery::parse("path").matches(&Context::PathSegment));
}
