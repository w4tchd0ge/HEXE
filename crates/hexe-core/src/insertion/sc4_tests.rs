//! SC4.a (plan §3 SC4, §7 "SC4 enabler acceptance"): the structural points.
//! Behind [`DiscoverOptions::structural`] (off by default), in
//! [`Discovery::structural`]; each valid on its own (rule 7: an empty or a
//! whole span); built byte-exact; an append adds exactly one header,
//! parameter, field or member; the method point keeps body and framing.
//!
//! Failure reasons: `unimplemented label` (taxonomy), `not discovered` (no
//! structural point), `build` (bytes differ).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use proptest::prelude::*;

use super::*;

const LABELS: &[&str] = &[
    "param.name",
    "body.form.name",
    "body.json.key",
    "method",
    "path.full",
    "path.suffix",
    "header.append",
    "param.append",
    "body.form.append",
    "body.json.append",
    "body.json.raw",
];

fn req(s: &str) -> HttpMessage {
    HttpMessage::request(s.as_bytes().to_vec())
}

fn structural_on() -> DiscoverOptions {
    DiscoverOptions {
        headers: true,
        host: true,
        structural: true,
    }
}

/// The structural points of `msg` labelled `label`.
fn structural(msg: &HttpMessage, label: &str) -> Vec<InsertionPoint> {
    discover_with(msg, structural_on())
        .structural
        .into_iter()
        .filter(|p| p.context.taxonomy() == label)
        .collect()
}

/// The single structural point `label` (named `name`, if given).
fn one(msg: &HttpMessage, label: &str, name: Option<&str>) -> InsertionPoint {
    let all = structural(msg, label);
    let found: Vec<_> = all
        .iter()
        .filter(|p| name.is_none_or(|n| p.name == n))
        .cloned()
        .collect();
    assert_eq!(
        found.len(),
        1,
        "not discovered: want one `{label}` point{} in {:?}, got {:?}",
        name.map(|n| format!(" named {n:?}")).unwrap_or_default(),
        String::from_utf8_lossy(msg.as_bytes()).lines().next(),
        all.iter().map(|p| &p.name).collect::<Vec<_>>()
    );
    found.into_iter().next().unwrap()
}

/// Builds `payload` at `p` (with `Content-Length` fixed) and returns the text.
fn build(msg: &HttpMessage, p: &InsertionPoint, payload: &str) -> String {
    let out = build_request(
        msg,
        &[(p, payload.as_bytes())],
        BuildOptions {
            update_content_length: true,
        },
    )
    .unwrap_or_else(|e| panic!("build: {} {payload:?}: {e}", p.context.taxonomy()));
    String::from_utf8_lossy(out.as_bytes()).into_owned()
}

fn body_of(text: &str) -> &str {
    text.split_once("\r\n\r\n").map_or("", |(_, b)| b)
}

// --- taxonomy -----------------------------------------------------------------

#[test]
fn new_labels_round_trip_and_are_not_plugin_labels() {
    for label in LABELS {
        let ctx = Context::from_taxonomy(label)
            .unwrap_or_else(|| panic!("unimplemented label: `{label}` does not parse"));
        assert!(
            !matches!(ctx, Context::Plugin(_)),
            "unimplemented label: `{label}` parses as a plugin label"
        );
        assert_eq!(ctx.taxonomy(), *label, "unimplemented label: `{label}`");
    }
}

#[test]
fn structural_contexts_render_their_labels() {
    let pairs = [
        (Context::Method, "method"),
        (Context::PathFull, "path.full"),
        (Context::PathSuffix, "path.suffix"),
        (Context::HeaderAppend, "header.append"),
        (Context::ParamAppend, "param.append"),
        (Context::BodyFormAppend, "body.form.append"),
        (Context::BodyJsonAppend("user".into()), "body.json.append"),
        (Context::BodyJsonRaw("user.id".into()), "body.json.raw"),
    ];
    for (ctx, label) in pairs {
        assert_eq!(ctx.taxonomy(), label);
        assert!(ContextQuery::parse(label).matches(&ctx), "{label}");
    }
    assert_eq!(
        Context::BodyJsonRaw("user.id".into()).json_path(),
        Some("user.id"),
        "unimplemented label: body.json.raw carries its json-path"
    );
    assert_eq!(
        Context::BodyJsonAppend("user".into()).json_path(),
        Some("user"),
        "unimplemented label: body.json.append carries its json-path"
    );
    assert_ne!(
        Context::HeaderAppend.display_label(),
        Context::ParamAppend.display_label(),
        "unimplemented label: structural points need their own display labels"
    );
}

/// A value check (`param.value`, `header`, `body.json`) must never be offered
/// at a structural point: its payloads are values, not header lines,
/// `name=value` pairs or JSON members.
#[test]
fn broad_value_queries_do_not_match_structural_points() {
    let structural = [
        Context::Method,
        Context::PathSuffix,
        Context::HeaderAppend,
        Context::ParamAppend,
        Context::BodyFormAppend,
        Context::BodyJsonAppend(String::new()),
        Context::BodyJsonRaw(String::new()),
    ];
    for q in [
        "param",
        "header",
        "header.value",
        "body",
        "body.json",
        "body.form",
        "path",
    ] {
        for c in &structural {
            assert!(
                !ContextQuery::parse(q).matches(c),
                "unimplemented label: broad query `{q}` matches structural `{}`",
                c.taxonomy()
            );
        }
    }
}

// --- discovery ------------------------------------------------------------------

const POST_FORM: &str = "POST /shop/admin?x=1 HTTP/1.1\r\nHost: shop.test\r\n\
    Content-Type: application/x-www-form-urlencoded\r\nContent-Length: 17\r\n\r\nuser=alice&role=u";

#[test]
fn structural_points_are_off_by_default_and_never_join_points() {
    let msg = req(POST_FORM);
    let plain = discover(&msg);
    assert!(plain.structural.is_empty());
    let with_headers = discover_with(
        &msg,
        DiscoverOptions {
            headers: true,
            host: true,
            structural: false,
        },
    );
    assert!(with_headers.structural.is_empty());
    let on = discover_with(&msg, structural_on());
    assert_eq!(
        on.points, with_headers.points,
        "structural points must not change the value points"
    );
    assert!(InsertionPoints::new(&msg, on.points.clone()).is_ok());
    assert!(
        !on.structural.is_empty(),
        "not discovered: no structural point with the flag on"
    );
}

#[test]
fn every_structural_point_is_valid_alone() {
    let samples = [
        POST_FORM.to_owned(),
        "GET /p HTTP/1.1\r\nHost: h\r\n\r\n".to_owned(),
        "POST /api HTTP/1.1\r\nHost: h\r\nContent-Type: application/json\r\n\
         Content-Length: 28\r\n\r\n{\"a\":\"x\",\"u\":{\"n\":1},\"l\":[]}"
            .to_owned(),
    ];
    let mut labels = std::collections::BTreeSet::new();
    for s in &samples {
        let msg = req(s);
        for p in discover_with(&msg, structural_on()).structural {
            labels.insert(p.context.taxonomy());
            assert!(
                p.matches(&msg),
                "{}: stale base value",
                p.context.taxonomy()
            );
            assert!(
                InsertionPoints::new(&msg, vec![p.clone()]).is_ok(),
                "{}: invalid span {:?}",
                p.context.taxonomy(),
                p.span
            );
        }
    }
    for l in LABELS {
        assert!(
            labels.contains(*l),
            "not discovered: no `{l}` point in the samples"
        );
    }
}

// --- method -----------------------------------------------------------------------

#[test]
fn method_point_keeps_body_and_framing() {
    let msg = req(POST_FORM);
    let p = one(&msg, "method", None);
    assert_eq!(p.base_value, b"POST");
    let out = build(&msg, &p, "PUT");
    assert_eq!(out, POST_FORM.replacen("POST", "PUT", 1), "build");
    let head = build(&msg, &p, "HEAD");
    assert!(
        head.starts_with("HEAD /shop/admin?x=1 HTTP/1.1\r\n"),
        "build"
    );
    assert_eq!(body_of(&head), "user=alice&role=u", "build: body kept");
    assert!(
        head.contains("\r\nContent-Length: 17\r\n"),
        "build: framing kept"
    );
}

#[test]
fn method_point_never_splits_the_request_line() {
    let msg = req(POST_FORM);
    let p = one(&msg, "method", None);
    if let Ok(out) = build_request(
        &msg,
        &[(&p, b"GET /x HTTP/1.1\r\nX-Evil: 1\r\n".as_slice())],
        BuildOptions::default(),
    ) {
        let text = String::from_utf8_lossy(out.as_bytes()).into_owned();
        let line = text.lines().next().unwrap_or_default();
        assert_eq!(
            line.split(' ').count(),
            3,
            "build: request line split: {line:?}"
        );
        assert!(
            !text.contains("X-Evil: 1\r\n"),
            "build: header injected: {text:?}"
        );
        assert_eq!(out.headers().len(), msg.headers().len(), "build");
    }
}

// --- path -----------------------------------------------------------------------------

#[test]
fn path_full_replaces_the_whole_path_keeping_slashes_and_dots() {
    let msg = req(POST_FORM);
    let p = one(&msg, "path.full", None);
    assert_eq!(
        p.base_value, b"/shop/admin",
        "path.full is the path, no query"
    );
    for spelling in [
        "/shop/admin/",
        "/SHOP/ADMIN",
        "/shop/./admin",
        "//shop/admin",
    ] {
        let out = build(&msg, &p, spelling);
        assert!(
            out.starts_with(&format!("POST {spelling}?x=1 HTTP/1.1\r\n")),
            "build: {spelling:?} → {:?}",
            out.lines().next()
        );
    }
}

#[test]
fn path_full_encodes_line_breaking_bytes() {
    let msg = req(POST_FORM);
    let p = one(&msg, "path.full", None);
    let out = build(&msg, &p, "/a b?c#d\r\nX-Evil: 1");
    let line = out.lines().next().unwrap_or_default();
    assert_eq!(line.split(' ').count(), 3, "build: {line:?}");
    assert!(
        line.ends_with("?x=1 HTTP/1.1"),
        "build: query kept: {line:?}"
    );
    assert!(!out.contains("\r\nX-Evil"), "build: {out:?}");
}

#[test]
fn path_suffix_appends_to_the_path() {
    let msg = req(POST_FORM);
    let p = one(&msg, "path.suffix", None);
    assert!(p.span.is_empty() && p.base_value.is_empty());
    assert!(
        build(&msg, &p, "/").starts_with("POST /shop/admin/?x=1 HTTP/1.1\r\n"),
        "build"
    );
    let no_query = req("GET /p HTTP/1.1\r\nHost: h\r\n\r\n");
    let q = one(&no_query, "path.suffix", None);
    assert_eq!(
        build(&no_query, &q, ".json"),
        "GET /p.json HTTP/1.1\r\nHost: h\r\n\r\n",
        "build"
    );
}

// --- header.append --------------------------------------------------------------------

#[test]
fn header_append_adds_exactly_one_header_before_the_blank_line() {
    let msg = req(POST_FORM);
    let p = one(&msg, "header.append", None);
    assert!(p.span.is_empty());
    let out = build(&msg, &p, "X-Forwarded-Host: hexe-marker.example");
    assert_eq!(
        out,
        POST_FORM.replace(
            "Content-Length: 17\r\n\r\n",
            "Content-Length: 17\r\nX-Forwarded-Host: hexe-marker.example\r\n\r\n"
        ),
        "build"
    );
    assert_eq!(req(&out).headers().len(), msg.headers().len() + 1);
}

#[test]
fn header_append_payload_with_a_line_break_adds_at_most_one_header() {
    let msg = req("GET / HTTP/1.1\r\nHost: h\r\n\r\n");
    let p = one(&msg, "header.append", None);
    if let Ok(out) = build_request(
        &msg,
        &[(&p, b"X-A: 1\r\nX-B: 2".as_slice())],
        BuildOptions::default(),
    ) {
        assert_eq!(
            out.headers().len(),
            2,
            "build: {:?}",
            String::from_utf8_lossy(out.as_bytes())
        );
        assert!(
            out.header("X-B").is_none(),
            "build: a second header was injected"
        );
    }
}

// --- param.append / body.form.append ------------------------------------------------

#[test]
fn param_append_per_existing_name_and_a_new_pair() {
    let msg = req("GET /p?a=1&b=2 HTTP/1.1\r\nHost: h\r\n\r\n");
    let names: Vec<String> = structural(&msg, "param.append")
        .into_iter()
        .map(|p| p.name)
        .collect();
    assert_eq!(
        names,
        ["a", "b"],
        "not discovered: one param.append per distinct name"
    );
    let a = one(&msg, "param.append", Some("a"));
    // No `=`: a second copy of the point's parameter.
    assert!(
        build(&msg, &a, "hexeP0llute").starts_with("GET /p?a=1&b=2&a=hexeP0llute HTTP/1.1"),
        "build"
    );
    // `name=value`: a new pair; only the first `=` splits, each side form-encoded.
    assert!(
        build(&msg, &a, "hexe=a b&c=d").starts_with("GET /p?a=1&b=2&hexe=a%20b%26c%3Dd HTTP/1.1"),
        "build"
    );
}

#[test]
fn param_append_without_a_query_starts_one() {
    let msg = req("GET /p HTTP/1.1\r\nHost: h\r\n\r\n");
    let p = one(&msg, "param.append", Some(""));
    assert_eq!(
        build(&msg, &p, "hexe=1"),
        "GET /p?hexe=1 HTTP/1.1\r\nHost: h\r\n\r\n",
        "build"
    );
}

#[test]
fn body_form_append_adds_one_field_and_fixes_the_length() {
    let msg = req(POST_FORM);
    let role = one(&msg, "body.form.append", Some("role"));
    let out = build(&msg, &role, "hexeR0le");
    assert_eq!(body_of(&out), "user=alice&role=u&role=hexeR0le", "build");
    assert!(out.contains("\r\nContent-Length: 31\r\n"), "build: length");
    let out = build(&msg, &role, "hexeMass=1");
    assert_eq!(body_of(&out), "user=alice&role=u&hexeMass=1", "build");
}

// --- JSON -------------------------------------------------------------------------------

const JSON: &str = "POST /api/users HTTP/1.1\r\nHost: h\r\nContent-Type: application/json\r\n\
    Content-Length: 54\r\n\r\n{\"name\":\"alice\",\"pass\":\"pw1\",\"n\":5,\"user\":{\"ok\":true}}";

fn json_ok(text: &str) -> serde_json::Value {
    serde_json::from_str(body_of(text))
        .unwrap_or_else(|e| panic!("build: not JSON ({e}): {text:?}"))
}

#[test]
fn body_json_append_adds_one_member_per_object() {
    let msg = req(JSON);
    let paths: Vec<String> = structural(&msg, "body.json.append")
        .into_iter()
        .filter_map(|p| p.context.json_path().map(str::to_owned))
        .collect();
    assert_eq!(
        paths,
        ["", "user"],
        "not discovered: one append point per object"
    );
    let pts = structural(&msg, "body.json.append");
    let root = &pts[0];
    let v = json_ok(&build(&msg, root, "\"hexeMass\":\"hexe1\""));
    assert_eq!(v["hexeMass"], "hexe1");
    assert_eq!(v.as_object().unwrap().len(), 5);
    let nested = &pts[1];
    let v = json_ok(&build(&msg, nested, "\"hexeMass\":\"hexe1\""));
    assert_eq!(v["user"]["hexeMass"], "hexe1");
    assert_eq!(v["user"]["ok"], true);
}

#[test]
fn body_json_append_into_an_empty_object_adds_no_comma() {
    let msg = req("POST /a HTTP/1.1\r\nHost: h\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}");
    let p = one(&msg, "body.json.append", None);
    assert_eq!(
        body_of(&build(&msg, &p, "\"hexeMass\":1")),
        "{\"hexeMass\":1}",
        "build"
    );
}

#[test]
fn body_json_raw_covers_the_whole_value_with_quotes() {
    let msg = req(JSON);
    let pass = one(&msg, "body.json.raw", Some("pass"));
    assert_eq!(
        pass.base_value, b"\"pw1\"",
        "the raw point includes the quotes"
    );
    assert_eq!(pass.context.json_path(), Some(""));
    let n = one(&msg, "body.json.raw", Some("n"));
    assert_eq!(n.base_value, b"5");
    let ok = one(&msg, "body.json.raw", Some("ok"));
    assert_eq!(ok.context.json_path(), Some("user"));
    // A scalar swapped for an object, verbatim.
    let v = json_ok(&build(&msg, &pass, "{\"hexeShape\":1}"));
    assert_eq!(v["pass"]["hexeShape"], 1);
    assert_eq!(v["name"], "alice");
}

// --- names and keys ----------------------------------------------------------------

/// "Names and keys" (plan §3 SC4 goal; `prototype-pollution-server` needs
/// `body.json.key`): existing labels, reused, emitted as structural points
/// so the default (Ritual) point set is unchanged.
#[test]
fn names_and_keys_are_structural_points() {
    let msg = req(POST_FORM);
    let pn = one(&msg, "param.name", Some("x"));
    assert_eq!(pn.base_value, b"x");
    let fname = one(&msg, "body.form.name", Some("role"));
    assert_eq!(fname.base_value, b"role");
    assert!(
        body_of(&build(&msg, &fname, "hexeN")).ends_with("&hexeN=u"),
        "build"
    );
    let json = req(JSON);
    let key = one(&json, "body.json.key", Some("pass"));
    assert_eq!(key.base_value, b"pass", "the key point excludes the quotes");
    let v = json_ok(&build(&json, &key, "hexeK3y"));
    assert_eq!(v["hexeK3y"], "pw1");
    assert!(
        !discover(&json)
            .points
            .iter()
            .any(|p| p.context == Context::BodyJsonKey),
        "key points stay out of the default set"
    );
}

// --- property ---------------------------------------------------------------------------

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Discovery with the flag on never panics on hostile bytes, and every
    /// structural point is valid alone and builds a benign marker.
    #[test]
    fn structural_discovery_never_panics(raw in prop::collection::vec(any::<u8>(), 0..300),
                                         prefix in prop::sample::select(vec![
                                             "GET /a?b=1 HTTP/1.1\r\nHost: h\r\n\r\n",
                                             "POST /a HTTP/1.1\r\nContent-Type: application/json\r\n\r\n{\"k\":",
                                             "POST /a HTTP/1.1\r\nContent-Type: application/x-www-form-urlencoded\r\n\r\na=",
                                         ])) {
        let mut bytes = prefix.as_bytes().to_vec();
        bytes.extend_from_slice(&raw);
        let msg = HttpMessage::request(bytes);
        for p in discover_with(&msg, structural_on()).structural {
            prop_assert!(InsertionPoints::new(&msg, vec![p.clone()]).is_ok());
            let _ = build_request(&msg, &[(&p, b"hexe1".as_slice())], BuildOptions { update_content_length: true });
        }
    }
}
