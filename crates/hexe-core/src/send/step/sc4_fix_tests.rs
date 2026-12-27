//! SC4 review fixes for `rewrite.point`: a body rewrite keeps a correct
//! `Content-Length` correct (the scanner runs its steps without the
//! request-wide length fix, so a stale length would desync the connection).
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

const FORM: &str = "POST /login HTTP/1.1\r\nHost: h\r\n\
    Content-Type: application/x-www-form-urlencoded\r\nContent-Length: 25\r\n\r\nuser=alice&csrf=OLDTOKEN1";

fn content_length(m: &HttpMessage) -> usize {
    let v = m.header_value("Content-Length").expect("has a length");
    std::str::from_utf8(v)
        .expect("ascii")
        .parse()
        .expect("a number")
}

#[test]
fn a_body_rewrite_fixes_a_correct_content_length() {
    let step = Step::insertion(req(FORM)).with_rewrite(rw("body.form.csrf", "a-much-longer-token"));
    assert!(
        !step.fix_content_length,
        "the scanner's steps run without it"
    );
    let out = step.render(&Vars::new()).expect("renders");
    assert!(out.body().ends_with(b"csrf=a-much-longer-token"));
    assert_eq!(content_length(&out), out.body().len());
    assert!(out.content_length_mismatch().is_none());
    // Shorter too.
    let step = Step::insertion(req(FORM)).with_rewrite(rw("body.form.csrf", "x"));
    let out = step.render(&Vars::new()).expect("renders");
    assert_eq!(content_length(&out), out.body().len());
}

#[test]
fn a_head_rewrite_leaves_the_length_alone() {
    let step = Step::insertion(req(FORM)).with_rewrite(rw("header.value:Host", "other.test"));
    let out = step.render(&Vars::new()).expect("renders");
    assert_eq!(content_length(&out), 25);
}

#[test]
fn a_deliberately_wrong_length_is_kept_as_written() {
    // A framing test: the template's length is off on purpose.
    let raw = FORM.replace("Content-Length: 25", "Content-Length: 5");
    let step = Step::insertion(req(&raw)).with_rewrite(rw("body.form.csrf", "longer-token"));
    let out = step.render(&Vars::new()).expect("renders");
    assert_eq!(content_length(&out), 5);
}

// --- CRASHDECODE-1 and -4: limits never pick another value, never hide a miss ---

fn json_post(body: &str) -> HttpMessage {
    HttpMessage::request(
        format!(
            "POST /j HTTP/1.1\r\nHost: h\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .into_bytes(),
    )
}

fn patch(body: &str, label: &str) -> Result<HttpMessage, StepError> {
    Step::template(json_post(body))
        .with_rewrite(Rewrite {
            point: PointLabel::new(label),
            value: "NEW".into(),
        })
        .render(&Vars::new())
}

#[test]
fn a_rewrite_never_lands_on_another_value_when_a_path_was_too_long() {
    let long = "k".repeat(crate::insertion::MAX_JSON_PATH + 1);
    // The first `id` sits below the long key and has no point.
    let body = format!("{{\"{long}\":{{\"id\":\"a\"}},\"user\":{{\"id\":\"b\"}}}}");
    for label in ["body.json.id", "body.json.value", "body.json.nope"] {
        assert!(
            matches!(patch(&body, label), Err(StepError::UnsafePoint(l)) if l == label),
            "{label}"
        );
    }
    // The whole path names exactly one place.
    let out = patch(&body, "body.json.user.id").unwrap();
    assert!(out.body().ends_with(b"\"user\":{\"id\":\"NEW\"}}"));
    assert!(out.body().windows(8).any(|w| w == b"\"id\":\"a\""));
}

fn json_capture(name: &str, path: &str, required: bool) -> Capture {
    Capture {
        name: name.into(),
        source: CaptureSource::Body,
        via: CaptureVia::Json(path.into()),
        required,
    }
}

fn answer(body: &str) -> HttpMessage {
    HttpMessage::response(format!("HTTP/1.1 200 OK\r\n\r\n{body}").into_bytes())
}

/// `{"id":7,"list":["x"],"pad":"…"}`, over [`MAX_JSON_CAPTURE_BODY`].
fn large_answer() -> HttpMessage {
    let pad = "x".repeat(MAX_JSON_CAPTURE_BODY);
    answer(&format!("{{\"id\":7,\"list\":[\"x\"],\"pad\":\"{pad}\"}}"))
}

#[test]
fn an_optional_capture_over_the_limit_is_missing_with_a_reason() {
    let step = Step::template(json_post("{}"))
        .with_capture(json_capture("list", "list", false))
        .with_capture(json_capture("id", "id", true));
    let mut vars = Vars::new();
    let unread = step.capture_into(&large_answer(), &mut vars).unwrap();
    assert_eq!(unread.len(), 1, "{unread:?}");
    assert!(unread[0].contains("\"list\" not read"), "{unread:?}");
    // The captures after it still run: a scalar is read at any size.
    let left = vars.interpolate_checked(b"{{list}} {{id}}", 0).unwrap();
    assert_eq!(left, b"{{list}} 7");
}

#[test]
fn a_required_capture_over_the_limit_fails_the_step() {
    let step = Step::template(json_post("{}")).with_capture(json_capture("list", "list", true));
    let why = step
        .capture_into(&large_answer(), &mut Vars::new())
        .unwrap_err();
    assert!(matches!(why, StepError::CaptureTooLarge { .. }), "{why}");
}

/// The walk gives what reading a parsed tree gave.
#[test]
fn json_captures_read_what_a_parsed_tree_holds() {
    let body =
        r#" {"a":{"b":1},"a":{"b":[1.5,-2,null,true,"q\"\u00e9",{"z":1,"y":[ 2 ]}]},"s":"t"} "#;
    let read = |path: &str| extract(&answer(body), &json_capture("v", path, true)).unwrap();
    for (path, want) in [
        ("a.b.0", Some("1.5")),
        ("a.b.1", Some("-2")),
        ("a.b.2", Some("")),
        ("a.b.3", Some("true")),
        ("a.b.4", Some("q\"\u{e9}")),
        ("a.b.5", Some(r#"{"z":1,"y":[2]}"#)),
        ("a..b.5.y", Some("[2]")),
        ("s", Some("t")),
        ("s.t", None),
        ("a.b.6", None),
        ("a.b.x", None),
        ("nope", None),
    ] {
        assert_eq!(read(path), want.map(|w| w.as_bytes().to_vec()), "{path}");
    }
    let cut = extract(&answer("{\"a\":1,"), &json_capture("v", "a", true));
    assert_eq!(cut.unwrap(), None, "a broken body holds nothing");
}
