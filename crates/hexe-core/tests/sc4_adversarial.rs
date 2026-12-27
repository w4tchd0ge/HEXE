//! SC4 Phase 4 adversarial cases for the structural points (written before
//! reading the implementation): line splitting, obs-fold, empty and odd
//! request lines, hostile JSON, huge and framed bodies, odd query strings.
//! Every case must not panic; the stated property must hold for any point
//! that is offered (a point may also simply not be offered).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "../src/test_clock.rs"]
mod test_clock;

use std::time::Duration;

use hexe_core::http::HttpMessage;
use hexe_core::insertion::{
    build_request, discover_with, BuildOptions, DiscoverOptions, InsertionPoint, InsertionPoints,
};

fn req(s: &str) -> HttpMessage {
    HttpMessage::request(s.as_bytes().to_vec())
}

fn on() -> DiscoverOptions {
    DiscoverOptions {
        headers: true,
        host: true,
        structural: true,
    }
}

fn structural(msg: &HttpMessage, label: &str) -> Vec<InsertionPoint> {
    discover_with(msg, on())
        .structural
        .into_iter()
        .filter(|p| p.context.taxonomy() == label)
        .collect()
}

fn first(msg: &HttpMessage, label: &str) -> Option<InsertionPoint> {
    structural(msg, label).into_iter().next()
}

/// Builds or returns `None` on a refused build.
fn try_build(msg: &HttpMessage, p: &InsertionPoint, payload: &[u8]) -> Option<HttpMessage> {
    build_request(
        msg,
        &[(p, payload)],
        BuildOptions {
            update_content_length: true,
        },
    )
    .ok()
}

fn text(m: &HttpMessage) -> String {
    String::from_utf8_lossy(m.as_bytes()).into_owned()
}

/// The request line split on single spaces.
fn line_parts(m: &HttpMessage) -> Vec<String> {
    let t = text(m);
    let line = t.split("\r\n").next().unwrap_or_default().to_owned();
    line.split(' ').map(str::to_owned).collect()
}

/// The request line is `METHOD SP target SP version` with non-empty parts.
fn assert_request_line_intact(m: &HttpMessage, what: &str) {
    let parts = line_parts(m);
    assert_eq!(parts.len(), 3, "{what}: request line split: {parts:?}");
    assert!(
        parts.iter().all(|p| !p.is_empty()),
        "{what}: empty request-line part: {parts:?}"
    );
    assert!(
        !text(m)
            .split("\r\n")
            .next()
            .unwrap_or_default()
            .contains(['\r', '\n', '\0']),
        "{what}: control byte in the request line"
    );
}

const GET: &str = "GET /a/b?x=1 HTTP/1.1\r\nHost: h\r\nUser-Agent: t\r\n\r\n";

// --- header.append -------------------------------------------------------------

/// A payload starting with SP/HTAB would be an obs-fold
/// continuation of the previous header (RFC 9112 §5.2), changing that
/// header's value instead of adding one.
#[test]
fn header_append_leading_whitespace_never_folds_into_the_previous_header() {
    let msg = req(GET);
    let p = first(&msg, "header.append").expect("header.append offered");
    for payload in [&b" X-Fold: 1"[..], b"\tX-Fold: 1", b"  "] {
        let Some(out) = try_build(&msg, &p, payload) else {
            continue;
        };
        let t = text(&out);
        assert!(
            !t.contains("\r\n ") && !t.contains("\r\n\t"),
            "obs-fold line produced for {payload:?}: {t:?}"
        );
        assert_eq!(out.header_value("User-Agent"), Some(&b"t"[..]), "{t:?}");
    }
}

#[test]
fn header_append_lone_cr_lf_and_nul_never_split_or_terminate_the_head() {
    let msg = req(GET);
    let p = first(&msg, "header.append").expect("header.append offered");
    for payload in [
        &b"X-A: 1\rX-B: 2"[..],
        b"X-A: 1\nX-B: 2",
        b"X-A: 1\r\n\r\nGET /smuggled HTTP/1.1",
        b"X-A: a\0b",
    ] {
        let Some(out) = try_build(&msg, &p, payload) else {
            continue;
        };
        let t = text(&out);
        assert!(
            out.header("X-B").is_none(),
            "second header from {payload:?}: {t:?}"
        );
        assert!(
            // Encoded into the value is fine; a line of its own is a second request.
            !t.split("\r\n").any(|l| l.starts_with("GET /smuggled")),
            "second request from {payload:?}: {t:?}"
        );
        assert!(out.headers().len() <= msg.headers().len() + 1, "{t:?}");
        let head = t.split("\r\n\r\n").next().unwrap_or_default();
        assert!(
            !head.contains(['\0']) && !head.contains("\r\r"),
            "{payload:?}: {t:?}"
        );
    }
}

#[test]
fn header_append_on_bare_lf_and_truncated_heads_does_not_panic() {
    for raw in [
        "GET / HTTP/1.1\nHost: h\n\n",
        "GET / HTTP/1.1\r\nHost: h\r\n",
        "GET / HTTP/1.1\r\nHost: h",
        "GET / HTTP/1.1",
        "",
    ] {
        let msg = req(raw);
        for p in discover_with(&msg, on()).structural {
            assert!(
                InsertionPoints::new(&msg, vec![p.clone()]).is_ok(),
                "{raw:?}"
            );
            if let Some(out) = try_build(&msg, &p, b"X-Hexe: 1") {
                assert!(out.headers().len() <= msg.headers().len() + 1, "{raw:?}");
            }
        }
    }
}

// --- method ----------------------------------------------------------------------

/// QA-2631: an empty or whitespace method must not leave an empty
/// request-line part (`" /a HTTP/1.1"`).
#[test]
fn method_point_refuses_or_repairs_empty_and_spaced_methods() {
    let msg = req(GET);
    let p = first(&msg, "method").expect("method offered");
    for payload in [&b""[..], b" ", b"GE T", b"GET\t", b"G\0T", b"HEAD\r\n"] {
        if let Some(out) = try_build(&msg, &p, payload) {
            assert_request_line_intact(&out, &format!("method {payload:?}"));
            assert_eq!(out.headers().len(), msg.headers().len());
        }
    }
}

// --- path ---------------------------------------------------------------------------

/// An empty `path.full` payload must not leave an empty target.
#[test]
fn path_full_refuses_or_repairs_an_empty_path() {
    let msg = req(GET);
    let p = first(&msg, "path.full").expect("path.full offered");
    for payload in [&b""[..], b" ", b"\r\n", b"/a b"] {
        if let Some(out) = try_build(&msg, &p, payload) {
            assert_request_line_intact(&out, &format!("path.full {payload:?}"));
        }
    }
}

#[test]
fn path_full_of_an_absolute_form_target_is_the_path_only() {
    let msg = req("GET http://h.test/a/b?x=1 HTTP/1.1\r\nHost: h.test\r\n\r\n");
    if let Some(p) = first(&msg, "path.full") {
        assert_eq!(
            p.base_value, b"/a/b",
            "path.full must not take the authority"
        );
        let out = try_build(&msg, &p, b"/A/B").expect("builds");
        assert!(
            text(&out).starts_with("GET http://h.test/A/B?x=1 HTTP/1.1"),
            "{}",
            text(&out)
        );
    }
    if let Some(p) = first(&msg, "path.suffix") {
        let out = try_build(&msg, &p, b"/").expect("builds");
        assert!(
            text(&out).starts_with("GET http://h.test/a/b/?x=1 HTTP/1.1"),
            "{}",
            text(&out)
        );
    }
}

#[test]
fn asterisk_and_fragment_targets_do_not_panic() {
    for raw in [
        "OPTIONS * HTTP/1.1\r\nHost: h\r\n\r\n",
        "GET /a#frag HTTP/1.1\r\nHost: h\r\n\r\n",
        "GET /a?b#c?d HTTP/1.1\r\nHost: h\r\n\r\n",
        "CONNECT h:443 HTTP/1.1\r\nHost: h:443\r\n\r\n",
    ] {
        let msg = req(raw);
        for p in discover_with(&msg, on()).structural {
            assert!(
                InsertionPoints::new(&msg, vec![p.clone()]).is_ok(),
                "{raw:?}"
            );
            if let Some(out) = try_build(&msg, &p, b"hexe1") {
                assert_request_line_intact(&out, &format!("{raw:?} {}", p.context.taxonomy()));
            }
        }
    }
}

// --- param.append ---------------------------------------------------------------------

#[test]
fn param_append_on_an_empty_query_and_a_trailing_ampersand() {
    let msg = req("GET /p? HTTP/1.1\r\nHost: h\r\n\r\n");
    for p in structural(&msg, "param.append") {
        let out = try_build(&msg, &p, b"hexe=1").expect("builds");
        let target = line_parts(&out)[1].clone();
        assert_eq!(target, "/p?hexe=1", "empty query gets a stray separator");
    }
    let msg = req("GET /p?a=1& HTTP/1.1\r\nHost: h\r\n\r\n");
    for p in structural(&msg, "param.append") {
        let out = try_build(&msg, &p, b"hexe=1").expect("builds");
        let target = line_parts(&out)[1].clone();
        assert!(!target.contains("&&"), "double separator: {target}");
    }
}

#[test]
fn param_append_hostile_payloads_stay_in_the_query() {
    let msg = req(GET);
    for p in structural(&msg, "param.append") {
        for payload in [
            &b"a=b c"[..],
            b"a=#frag",
            b"a=1\r\nX-Evil: 1",
            b"=",
            b"",
            b"a==b",
        ] {
            if let Some(out) = try_build(&msg, &p, payload) {
                assert_request_line_intact(&out, &format!("param.append {payload:?}"));
                assert!(out.header("X-Evil").is_none());
                assert!(!line_parts(&out)[1].contains('#'), "fragment cut the query");
            }
        }
    }
}

/// The copy uses the parameter's name as sent, not a re-encoding of it.
#[test]
fn param_append_copy_keeps_the_raw_name() {
    let msg = req("GET /p?a%20b=1 HTTP/1.1\r\nHost: h\r\n\r\n");
    let pts = structural(&msg, "param.append");
    let Some(p) = pts.iter().find(|p| p.name.contains('a')) else {
        panic!("not discovered: param.append for an encoded name: {pts:?}");
    };
    let out = try_build(&msg, p, b"hexe1").expect("builds");
    let target = line_parts(&out)[1].clone();
    assert!(
        target.ends_with("&a%20b=hexe1"),
        "copy re-encodes the name: {target}"
    );
}

// --- JSON -----------------------------------------------------------------------------------

fn json_req(body: &str) -> HttpMessage {
    req(&format!(
        "POST /j HTTP/1.1\r\nHost: h\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    ))
}

fn body_json(m: &HttpMessage) -> serde_json::Value {
    serde_json::from_slice(m.body()).unwrap_or_else(|e| panic!("not JSON ({e}): {}", text(m)))
}

#[test]
fn json_braces_inside_strings_are_not_objects() {
    let msg = json_req("{\"a\":\"{}\",\"b\":\"[{\\\"x\\\":1}]\"}");
    let pts = structural(&msg, "body.json.append");
    assert_eq!(pts.len(), 1, "only the root object: {pts:?}");
    let out = try_build(&msg, &pts[0], b"\"hexe\":1").expect("builds");
    let v = body_json(&out);
    assert_eq!(v["a"], "{}");
    assert_eq!(v["hexe"], 1);
}

#[test]
fn json_append_in_arrays_and_with_whitespace() {
    let msg = json_req("[ {\"a\":1} , { } ]\n");
    for p in structural(&msg, "body.json.append") {
        let out = try_build(&msg, &p, b"\"hexe\":1").expect("builds");
        let v = body_json(&out);
        assert!(v.is_array(), "{}", text(&out));
    }
    let msg = json_req("{ \"a\" : 1 }  ");
    let p = first(&msg, "body.json.append").expect("offered");
    let v = body_json(&try_build(&msg, &p, b"\"hexe\":1").expect("builds"));
    assert_eq!(v["hexe"], 1);
    assert_eq!(v["a"], 1);
}

#[test]
fn json_raw_keeps_escaped_quotes_inside_the_value() {
    let msg = json_req("{\"p\":\"a\\\"b\",\"n\":-1.5e3}");
    let p = structural(&msg, "body.json.raw")
        .into_iter()
        .find(|p| p.name == "p")
        .expect("raw p offered");
    assert_eq!(p.base_value, b"\"a\\\"b\"");
    let n = structural(&msg, "body.json.raw")
        .into_iter()
        .find(|p| p.name == "n")
        .expect("raw n offered");
    assert_eq!(n.base_value, b"-1.5e3");
}

#[test]
fn hostile_json_does_not_panic_and_points_stay_valid() {
    let deep = format!("{}{}", "[".repeat(20_000), "]".repeat(20_000));
    let deep_obj = format!("{}1{}", "{\"a\":".repeat(5_000), "}".repeat(5_000));
    for body in [
        "{\"a\":1",
        "{\"a\":1,\"a\":2}",
        "{\"a\":}",
        "{,}",
        "}{",
        "{\"\\u0000\":1}",
        deep.as_str(),
        deep_obj.as_str(),
    ] {
        let msg = json_req(body);
        let t = test_clock::Work::start();
        let d = discover_with(&msg, on());
        assert!(
            t.cpu() < Duration::from_secs(2),
            "slow on {} bytes",
            body.len()
        );
        for p in d.structural {
            assert!(InsertionPoints::new(&msg, vec![p.clone()]).is_ok());
            let _ = try_build(&msg, &p, b"\"hexe\":1");
        }
    }
}

#[test]
fn json_declared_as_text_plain_still_gets_structural_json_points() {
    let body = "{\"a\":\"x\"}";
    let msg = req(&format!(
        "POST /j HTTP/1.1\r\nHost: h\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    ));
    assert!(
        first(&msg, "body.json.append").is_some(),
        "JSON as text/plain (the content-type FN variant) gets no append point"
    );
}

// --- framing and size --------------------------------------------------------------------------

#[test]
fn huge_body_is_bounded() {
    let body = format!("{{\"a\":\"{}\"}}", "x".repeat(8 << 20));
    let msg = json_req(&body);
    let t = test_clock::Work::start();
    let d = discover_with(&msg, on());
    assert!(
        t.cpu() < Duration::from_secs(3),
        "discovery took {:?}",
        t.cpu()
    );
    // Head points still offered.
    assert!(d
        .structural
        .iter()
        .any(|p| p.context.taxonomy() == "method"));
}

#[test]
fn chunked_and_encoded_bodies_get_no_body_structural_points() {
    for raw in [
        "POST /a HTTP/1.1\r\nHost: h\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n9\r\n{\"a\":\"x\"}\r\n0\r\n\r\n",
        "POST /a HTTP/1.1\r\nHost: h\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Encoding: gzip\r\nContent-Length: 3\r\n\r\na=1",
    ] {
        let msg = req(raw);
        let d = discover_with(&msg, on());
        assert!(
            !d.structural.iter().any(|p| p.context.taxonomy().starts_with("body.")),
            "body point on a framed/encoded body: {raw:?}"
        );
        assert!(d.structural.iter().any(|p| p.context.taxonomy() == "header.append"));
    }
}

#[test]
fn form_append_on_an_empty_form_body_has_no_leading_separator() {
    let msg = req(
        "POST /a HTTP/1.1\r\nHost: h\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 0\r\n\r\n",
    );
    for p in structural(&msg, "body.form.append") {
        let out = try_build(&msg, &p, b"hexe=1").expect("builds");
        assert_eq!(out.body(), b"hexe=1", "leading separator: {}", text(&out));
        assert!(
            text(&out).contains("Content-Length: 6\r\n"),
            "{}",
            text(&out)
        );
    }
}

/// Structural points never change the value-point set Ritual uses.
#[test]
fn structural_flag_never_changes_value_points_on_odd_requests() {
    for raw in [
        GET,
        "GET /p? HTTP/1.1\r\nHost: h\r\n\r\n",
        "POST /a HTTP/1.1\r\nContent-Type: application/json\r\n\r\n[{\"a\":{}}]",
        "OPTIONS * HTTP/1.1\r\n\r\n",
    ] {
        let msg = req(raw);
        let off = DiscoverOptions {
            structural: false,
            ..on()
        };
        assert_eq!(
            discover_with(&msg, off).points,
            discover_with(&msg, on()).points,
            "{raw:?}"
        );
    }
}
