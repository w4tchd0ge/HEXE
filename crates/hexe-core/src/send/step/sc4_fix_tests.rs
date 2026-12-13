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
