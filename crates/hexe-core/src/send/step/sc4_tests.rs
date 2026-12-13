//! SC4.b (plan §3 SC4, roadmap N2/L5): `rewrite.point` addresses every
//! taxonomy label, by context and by name, not only `header.value:Name`.
//! Rewritten values are context-encoded like an insertion payload; an
//! unknown or absent label is skipped and reported, never faked.

use super::*;

fn req(s: &str) -> HttpMessage {
    HttpMessage::request(s.as_bytes().to_vec())
}

fn rewrite(label: &str, value: &str) -> Rewrite {
    Rewrite {
        point: PointLabel::new(label),
        value: value.into(),
    }
}

/// Renders `template` with one rewrite of `label` to `value`.
fn render_one(template: &str, label: &str, value: &str) -> (Step, String) {
    let step = Step::insertion(req(template)).with_rewrite(rewrite(label, value));
    let out = step
        .render(&Vars::new())
        .unwrap_or_else(|e| panic!("render {label}: {e}"));
    let text = String::from_utf8_lossy(out.as_bytes()).into_owned();
    (step, text)
}

const FORM: &str = "POST /login?id=7&next=%2Fhome HTTP/1.1\r\nHost: h\r\n\
    Cookie: session=old; theme=dark\r\nContent-Type: application/x-www-form-urlencoded\r\n\
    Content-Length: 25\r\n\r\nuser=alice&csrf=OLDTOKEN1";

const JSON: &str = "POST /api/items HTTP/1.1\r\nHost: h\r\nContent-Type: application/json\r\n\
    Content-Length: 46\r\n\r\n{\"token\":\"OLD\",\"user\":{\"role\":\"viewer\"},\"n\":1}";

#[test]
fn body_form_field_by_name() {
    let (step, out) = render_one(FORM, "body.form.csrf", "NEWTOKEN2");
    assert!(
        out.ends_with("user=alice&csrf=NEWTOKEN2"),
        "unimplemented label: body.form.csrf not rewritten: {out:?}"
    );
    assert!(step.unresolved_rewrites(&req(FORM)).is_empty());
}

#[test]
fn param_value_qualified_by_name() {
    let (_, out) = render_one(FORM, "param.value:id", "8");
    assert!(
        out.starts_with("POST /login?id=8&next=%2Fhome HTTP/1.1\r\n"),
        "unimplemented label: param.value:id not rewritten: {out:?}"
    );
}

#[test]
fn param_by_name() {
    let (_, out) = render_one(FORM, "param.id", "9");
    assert!(
        out.starts_with("POST /login?id=9&"),
        "unimplemented label: param.id not rewritten: {out:?}"
    );
}

#[test]
fn cookie_by_name() {
    let (_, out) = render_one(FORM, "cookie.session", "NEWSESS");
    assert!(
        out.contains("\r\nCookie: session=NEWSESS; theme=dark\r\n"),
        "unimplemented label: cookie.session not rewritten: {out:?}"
    );
}

#[test]
fn json_member_by_name_keeps_quotes() {
    let (_, out) = render_one(JSON, "body.json.token", "NEW");
    assert!(
        out.contains("{\"token\":\"NEW\",\"user\""),
        "unimplemented label: body.json.token not rewritten: {out:?}"
    );
}

#[test]
fn nested_json_member_by_name() {
    let (_, out) = render_one(JSON, "body.json.role", "editor");
    assert!(
        out.contains("{\"role\":\"editor\"}"),
        "unimplemented label: body.json.role not rewritten: {out:?}"
    );
}

#[test]
fn method_label() {
    let (_, out) = render_one(FORM, "method", "PUT");
    assert!(
        out.starts_with("PUT /login?id=7&next=%2Fhome HTTP/1.1\r\n"),
        "unimplemented label: method not rewritten: {out:?}"
    );
    // Body and framing untouched.
    assert!(
        out.ends_with("\r\n\r\nuser=alice&csrf=OLDTOKEN1"),
        "{out:?}"
    );
}

#[test]
fn path_full_label() {
    let (_, out) = render_one(FORM, "path.full", "/signin");
    assert!(
        out.starts_with("POST /signin?id=7&next=%2Fhome HTTP/1.1\r\n"),
        "unimplemented label: path.full not rewritten: {out:?}"
    );
}

#[test]
fn header_append_adds_exactly_one_header() {
    let template = "GET / HTTP/1.1\r\nHost: h\r\nAccept: */*\r\n\r\n";
    let (_, out) = render_one(template, "header.append", "X-Hexe-Step: v1");
    assert_eq!(
        out, "GET / HTTP/1.1\r\nHost: h\r\nAccept: */*\r\nX-Hexe-Step: v1\r\n\r\n",
        "unimplemented label: header.append"
    );
}

#[test]
fn values_are_context_encoded() {
    // A captured value lands like a payload: form-encoded in a form field.
    let (_, out) = render_one(FORM, "body.form.csrf", "a b&c=d");
    assert!(
        out.ends_with("csrf=a%20b%26c%3Dd"),
        "unimplemented label: body.form.csrf value not form-encoded: {out:?}"
    );
}

#[test]
fn form_and_header_rewrites_apply_together() {
    let step = Step::insertion(req(FORM))
        .with_rewrite(rewrite("body.form.csrf", "{{csrf}}"))
        .with_rewrite(rewrite("header.value:Host", "h2"));
    let mut vars = Vars::new();
    vars.set("csrf", b"CAPTURED".to_vec());
    let out = step.render(&vars).expect("renders");
    let text = String::from_utf8_lossy(out.as_bytes());
    assert!(text.contains("\r\nHost: h2\r\n"), "{text:?}");
    assert!(
        text.ends_with("csrf=CAPTURED"),
        "unimplemented label: body.form.csrf with a capture: {text:?}"
    );
}

#[test]
fn line_break_in_a_body_rewrite_never_splits_the_head() {
    // A value with CR/LF either is refused or stays inside the body encoded.
    let step = Step::insertion(req(FORM)).with_rewrite(rewrite("body.form.csrf", "x\r\nX-Evil: 1"));
    if let Ok(out) = step.render(&Vars::new()) {
        let text = String::from_utf8_lossy(out.as_bytes()).into_owned();
        let head = text.split("\r\n\r\n").next().unwrap_or_default();
        assert!(!head.contains("X-Evil"), "{text:?}");
        assert_eq!(out.headers().len(), req(FORM).headers().len(), "{text:?}");
    }
}

#[test]
fn unknown_and_absent_labels_are_skipped_and_reported() {
    let step = Step::insertion(req(FORM))
        .with_rewrite(rewrite("body.form.csrf", "N"))
        .with_rewrite(rewrite("body.xml.text", "X")) // no XML body
        .with_rewrite(rewrite("cookie.missing", "X")) // no such cookie
        .with_rewrite(rewrite("nonsense", "X"));
    let out = step.render(&Vars::new()).expect("renders");
    let text = String::from_utf8_lossy(out.as_bytes()).into_owned();
    // Nothing faked: the only change is the resolvable rewrite, plus the
    // `Content-Length` it implies (54716747: a body rewrite keeps the length
    // right, or a kept connection would desync; 25 → 17 bytes).
    assert_eq!(
        text,
        FORM.replace("csrf=OLDTOKEN1", "csrf=N")
            .replace("Content-Length: 25", "Content-Length: 17"),
        "unimplemented label: body.form.csrf (or an unknown label was faked)"
    );
    let unresolved: Vec<&str> = step
        .unresolved_rewrites(&req(FORM))
        .into_iter()
        .map(PointLabel::as_str)
        .collect();
    assert_eq!(
        unresolved,
        vec!["body.xml.text", "cookie.missing", "nonsense"],
        "unimplemented label: body.form.csrf reported as unresolved"
    );
}
