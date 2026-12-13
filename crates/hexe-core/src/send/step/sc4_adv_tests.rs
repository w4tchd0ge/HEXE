//! SC4 Phase 4 adversarial cases for `rewrite.point` (written before reading
//! the implementation): hostile values, degenerate labels, duplicate
//! targets, offsets shifted by `{{var}}` interpolation. Never a panic; never
//! a split line or an injected pair.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

fn req(s: &str) -> HttpMessage {
    HttpMessage::request(s.as_bytes().to_vec())
}

fn rw(label: &str, value: &str) -> Rewrite {
    Rewrite {
        point: PointLabel::new(label),
        value: value.into(),
    }
}

fn text(m: &HttpMessage) -> String {
    String::from_utf8_lossy(m.as_bytes()).into_owned()
}

const FORM: &str = "POST /login?id=7 HTTP/1.1\r\nHost: h\r\nCookie: session=old; theme=dark\r\n\
    Content-Type: application/x-www-form-urlencoded\r\nContent-Length: 25\r\n\r\nuser=alice&csrf=OLDTOKEN1";

const JSON: &str = "POST /api HTTP/1.1\r\nHost: h\r\nContent-Type: application/json\r\n\
    Content-Length: 15\r\n\r\n{\"token\":\"OLD\"}";

/// QA-2632: a label with no segment must not address the first point.
#[test]
fn degenerate_labels_are_reported_not_applied() {
    let labels = [
        "",
        ".",
        "...",
        ":",
        "param.value:",
        "body.form.",
        "cookie.",
        "header.value:",
    ];
    let mut step = Step::insertion(req(FORM));
    for l in labels {
        step = step.with_rewrite(rw(l, "X"));
    }
    let out = step.render(&Vars::new()).expect("renders");
    assert_eq!(text(&out), FORM, "a degenerate label changed the request");
    assert_eq!(step.unresolved_rewrites(&req(FORM)).len(), labels.len());
}

#[test]
fn method_and_path_rewrites_never_split_the_request_line() {
    for (label, value) in [
        ("method", "GET /evil HTTP/1.1\r\nX-Evil: 1\r\n"),
        ("method", ""),
        ("path.full", "/a b HTTP/1.0"),
        ("path.full", ""),
    ] {
        let step = Step::insertion(req(FORM)).with_rewrite(rw(label, value));
        if let Ok(out) = step.render(&Vars::new()) {
            let t = text(&out);
            let line = t.split("\r\n").next().unwrap_or_default();
            let parts: Vec<&str> = line.split(' ').collect();
            assert_eq!(parts.len(), 3, "QA-2631 {label}={value:?}: {line:?}");
            assert!(
                parts.iter().all(|p| !p.is_empty()),
                "QA-2631 {label}={value:?}: {line:?}"
            );
            assert!(out.header("X-Evil").is_none(), "{t:?}");
        }
    }
}

#[test]
fn header_append_rewrite_with_a_line_break_is_refused_or_single() {
    let step = Step::insertion(req(FORM)).with_rewrite(rw("header.append", "X-A: 1\r\nX-B: 2"));
    if let Ok(out) = step.render(&Vars::new()) {
        assert!(out.header("X-B").is_none(), "{}", text(&out));
    }
}

#[test]
fn cookie_rewrite_cannot_inject_a_second_cookie() {
    let step = Step::insertion(req(FORM)).with_rewrite(rw("cookie.session", "x; admin=1"));
    let out = step.render(&Vars::new()).expect("renders");
    let cookie =
        String::from_utf8_lossy(out.header_value("Cookie").unwrap_or_default()).into_owned();
    assert!(
        !cookie.contains("; admin=1"),
        "cookie pair injected: {cookie:?}"
    );
    assert!(cookie.ends_with("; theme=dark"), "{cookie:?}");
}

#[test]
fn form_rewrite_cannot_inject_a_second_field() {
    let step = Step::insertion(req(FORM)).with_rewrite(rw("body.form.csrf", "x&role=admin"));
    let out = step.render(&Vars::new()).expect("renders");
    assert!(!text(&out).contains("&role=admin"), "{}", text(&out));
}

#[test]
fn json_rewrite_value_with_quotes_keeps_valid_json() {
    let step =
        Step::insertion(req(JSON)).with_rewrite(rw("body.json.token", "a\"},\"admin\":{\"x\":\"1"));
    let out = step.render(&Vars::new()).expect("renders");
    let v: serde_json::Value = serde_json::from_slice(out.body())
        .unwrap_or_else(|e| panic!("invalid JSON ({e}): {}", text(&out)));
    assert!(v.get("admin").is_none(), "member injected: {v}");
    assert_eq!(v["token"], "a\"},\"admin\":{\"x\":\"1");
}

#[test]
fn two_rewrites_of_one_point_do_not_garble() {
    let step = Step::insertion(req(FORM))
        .with_rewrite(rw("body.form.csrf", "AAA"))
        .with_rewrite(rw("body.form.csrf", "BBB"));
    if let Ok(out) = step.render(&Vars::new()) {
        let body = String::from_utf8_lossy(out.body()).into_owned();
        assert!(
            body == "user=alice&csrf=AAA" || body == "user=alice&csrf=BBB",
            "garbled: {body:?}"
        );
    }
}

/// A `{{var}}` before the point shifts every later offset; the rewrite must
/// still land on the field, not on stale offsets.
#[test]
fn rewrite_lands_after_interpolation_shifts_offsets() {
    let template = "POST /{{prefix}}/login HTTP/1.1\r\nHost: h\r\n\
        Content-Type: application/x-www-form-urlencoded\r\nContent-Length: 25\r\n\r\nuser=alice&csrf=OLDTOKEN1";
    let step = Step::insertion(req(template)).with_rewrite(rw("body.form.csrf", "NEW"));
    let mut vars = Vars::new();
    vars.set(
        "prefix",
        b"a-much-longer-prefix-than-the-placeholder".to_vec(),
    );
    let out = step.render(&vars).expect("renders");
    let t = text(&out);
    assert!(
        t.starts_with("POST /a-much-longer-prefix-than-the-placeholder/login "),
        "{t:?}"
    );
    assert!(t.ends_with("user=alice&csrf=NEW"), "{t:?}");
}

#[test]
fn absent_field_is_reported_and_request_unchanged() {
    let step = Step::insertion(req(FORM)).with_rewrite(rw("body.form.nope", "X"));
    assert_eq!(text(&step.render(&Vars::new()).expect("renders")), FORM);
    assert_eq!(step.unresolved_rewrites(&req(FORM)).len(), 1);
}

/// QA-2631 re-check: an empty method reached through a `{{var}}` (a capture
/// that came back empty), not a literal, still never empties the line.
#[test]
fn qa2631_empty_method_through_a_variable() {
    let step = Step::insertion(req(FORM)).with_rewrite(rw("method", "{{m}}"));
    let mut vars = Vars::new();
    vars.set("m", Vec::new());
    if let Ok(out) = step.render(&vars) {
        let t = text(&out);
        let line = t.split("\r\n").next().unwrap_or_default();
        assert!(
            line.split(' ').all(|p| !p.is_empty()) && line.split(' ').count() == 3,
            "QA-2631 via a variable: {line:?}"
        );
    }
}

/// QA-2632 re-check: whitespace around a segment-less label, and an empty
/// base with a name, resolve to nothing and leave the bytes alone.
#[test]
fn qa2632_padded_and_nameless_base_labels_resolve_to_nothing() {
    for label in ["  .  ", " ... ", ":csrf", ".:x", "\t"] {
        let step = Step::insertion(req(FORM)).with_rewrite(rw(label, "X"));
        let out = step.render(&Vars::new()).expect("renders");
        assert_eq!(text(&out), FORM, "QA-2632 {label:?} changed the request");
        assert_eq!(step.unresolved_rewrites(&req(FORM)).len(), 1, "{label:?}");
    }
}
