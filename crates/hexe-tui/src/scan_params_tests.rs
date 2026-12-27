//! The scan params form (SC5, `docs/ux/scanner-params.md` §2): validation,
//! keys, clicks, the values handed back, and its screens at 80×24 and
//! 160×45 plus the 16-colour and `none` renderings.

use std::sync::Arc;

use hexe_core::http::HttpMessage;
use hexe_core::insertion::{discover_with, DiscoverOptions};
use hexe_core::net::{Scheme, Target};
use hexe_core::scanner::{Check, CheckParams, NoFileResolver};
use hexe_core::scope::{Scope, ScopeRule};

use super::*;
use crate::app::Overlay;
use crate::hit::HitTarget;
use crate::testkit::{assert_screen, App};
use crate::theme::Depth;

const CHECK: &str = r#"
[check]
id = "stored-probe"
name = "Stored probe"
kind = "sequence"
severity = "medium"
contexts = ["param.value"]
payloads = ["hexeSP{{nonce}}"]
description = "Reads the marker back from a second page."

[check.params.page]
label = "Read URL"
required = true

[check.params.tag]
label = "Label"
default = "x1"

[check.params.token]
label = "Token"
secret = true

[check.detect]
mode = "any"
on = "read"
  [[check.detect.of]]
  type = "reflect"

[[check.step]]
id = "plant"
source = "insertion"

[[check.step]]
id = "read"
source = "template"
request = "GET {{params.page}} HTTP/1.1\r\nHost: {{target.authority}}\r\nX-L: {{params.tag}} {{params.token}}\r\n\r\n"
"#;

fn check() -> Check {
    match Check::from_toml(CHECK.as_bytes(), &NoFileResolver) {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    }
}

fn scope() -> Arc<Scope> {
    match ScopeRule::host("shop.test") {
        Ok(r) => Arc::new(Scope::new().include(r)),
        Err(e) => panic!("{e}"),
    }
}

fn request() -> ScanRequest {
    let template =
        HttpMessage::request(b"GET /search?q=1 HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec());
    let point = discover_with(&template, DiscoverOptions::default())
        .points
        .into_iter()
        .next()
        .expect("a point");
    ScanRequest::new(
        Target::new(Scheme::Http, "shop.test", 80),
        template,
        point,
        check(),
    )
}

fn form() -> ParamsForm {
    ParamsForm::new(request(), &CheckParams::new(), scope()).expect("a form")
}

fn typed(f: &mut ParamsForm, text: &str) {
    let _ = f.handle(&Action::Paste(text.to_owned()));
}

#[test]
fn a_check_without_params_opens_no_form() {
    let mut r = request();
    let plain = Check::from_toml(
        br#"
[check]
id = "plain"
name = "Plain"
kind = "single"
severity = "info"
contexts = ["param.value"]
payloads = ["hexeP"]
[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "reflect"
"#,
        &NoFileResolver,
    )
    .expect("loads");
    r.spec.check = Some(plain);
    assert!(ParamsForm::new(r, &CheckParams::new(), scope()).is_none());
}

#[test]
fn required_shows_only_after_an_edit_or_a_run_attempt() {
    let mut f = form();
    assert_eq!(f.problem(0), None, "not on open");
    match f.handle(&Action::ScanParamsClick(ParamsClick::Scan)) {
        Outcome::Refused(why) => assert_eq!(why, "1 field needs attention"),
        other => panic!("{other:?}"),
    }
    assert_eq!(f.problem(0).as_deref(), Some("required"));
    assert_eq!(f.focus, Focus::Field(0), "focus goes to the field in error");
}

#[test]
fn a_pasted_line_break_is_shown_and_refused() {
    let mut f = form();
    typed(&mut f, "/p\r\nX-Evil: 1");
    assert!(f.fields[0].input.text().contains(BREAK_GLYPH));
    assert_eq!(
        f.problem(0).as_deref(),
        Some("no line breaks · a value cannot add a header line")
    );
    assert!(matches!(
        f.handle(&Action::ScanParamsClick(ParamsClick::Scan)),
        Outcome::Refused(_)
    ));
}

#[test]
fn an_out_of_scope_url_is_refused_and_an_in_scope_one_runs() {
    let mut f = form();
    typed(&mut f, "http://203.0.113.9/p");
    assert_eq!(
        f.problem(0).as_deref(),
        Some("out of scope · add it in Map › scope")
    );
    let _ = f.handle(&Action::SelectAll);
    typed(&mut f, "http://shop.test/profile");
    assert_eq!(f.problem(0), None);
    assert_eq!(f.url_state(0), Some(true));
    match f.handle(&Action::ScanParamsClick(ParamsClick::Scan)) {
        Outcome::Run(r) => {
            assert_eq!(
                r.spec.params.get("page"),
                Some(&b"http://shop.test/profile"[..])
            );
            assert_eq!(
                r.spec.params.get("tag"),
                None,
                "the default is the engine's"
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn enter_moves_field_to_field_and_runs_on_the_last() {
    let mut f = form();
    typed(&mut f, "/profile");
    assert!(matches!(f.handle(&Action::Confirm), Outcome::Edited));
    assert_eq!(f.focus, Focus::Field(1));
    let _ = f.handle(&Action::Confirm);
    assert_eq!(f.focus, Focus::Field(2));
    assert!(matches!(f.handle(&Action::Confirm), Outcome::Run(_)));
}

#[test]
fn tab_walks_fields_then_buttons_and_cancel_closes() {
    let mut f = form();
    for want in [
        Focus::Field(1),
        Focus::Field(2),
        Focus::Scan,
        Focus::Defaults,
        Focus::Cancel,
        Focus::Field(0),
    ] {
        let _ = f.handle(&Action::FocusNext);
        assert_eq!(f.focus, want);
    }
    assert!(matches!(f.handle(&Action::Cancel), Outcome::Close));
}

#[test]
fn defaults_clears_typed_values() {
    let mut f = form();
    typed(&mut f, "/x");
    let _ = f.handle(&Action::ScanParamsClick(ParamsClick::Defaults));
    assert!(f.fields.iter().all(|x| x.input.text().is_empty()));
}

#[test]
fn the_params_line_masks_secrets_and_escapes_values() {
    let c = check();
    let v = CheckParams::new()
        .with("page", "/p\x1b[31m")
        .with("token", "s3cret");
    let line = params_line(c.params(), &v).expect("declares params");
    assert!(line.contains("token = •••"), "{line}");
    assert!(!line.contains("s3cret"), "{line}");
    assert!(!line.contains('\x1b'), "{line}");
    assert!(line.contains("tag = (none)"), "{line}");
}

fn shown(w: u16, h: u16) -> App {
    let mut a = App::sized(w, h);
    a.lens();
    let mut f = form();
    typed(&mut f, "http://shop.test/profile");
    a.state.overlay = Some(Overlay::ScanParams(Box::new(f)));
    a.state.dirty = true;
    a.settle();
    a
}

#[test]
fn the_form_at_80x24_and_160x45() {
    for (w, h) in [(80, 24), (160, 45)] {
        let a = shown(w, h);
        let s = a.screen();
        for want in [
            "stored-probe · parameters",
            "Read URL *",
            "http://shop.test/profile",
            "in scope",
            "default: x1",
            "[ Scan ]",
            "[ Defaults ]",
            "[ Cancel ]",
        ] {
            assert!(s.contains(want), "{w}x{h}: `{want}` missing:\n{s}");
        }
        assert_screen!(a, "scan_params_form");
    }
}

#[test]
fn the_form_in_16_colours_and_none() {
    for (depth, tag) in [(Depth::None, "none"), (Depth::C16, "c16")] {
        let mut a = shown(80, 24);
        insta::assert_snapshot!(format!("scan_params_form_styled_{tag}"), a.styled_at(depth));
    }
}

#[test]
fn a_click_on_scan_runs_and_closes_the_form() {
    let mut a = shown(80, 24);
    let (x, y) = a.find(|t| match t {
        HitTarget::ReleaseButton(b) => **b == Action::ScanParamsClick(ParamsClick::Scan),
        _ => false,
    });
    a.click(x, y).settle();
    assert!(
        !matches!(a.state.overlay, Some(Overlay::ScanParams(_))),
        "the form stayed open"
    );
}

#[test]
fn a_click_on_a_field_focuses_it() {
    let mut a = shown(80, 24);
    let (x, y) = a.find(|t| match t {
        HitTarget::Button(b) => **b == Action::ScanParamsClick(ParamsClick::Field(1)),
        _ => false,
    });
    a.click(x, y).settle();
    match &a.state.overlay {
        Some(Overlay::ScanParams(f)) => assert_eq!(f.focus, Focus::Field(1)),
        other => panic!("{other:?}"),
    }
}

/// CRASHSCREEN-2: a long host must not push the scope verdict (nor its own
/// last labels) off the target row.
#[test]
fn a_long_target_keeps_its_owner_and_the_scope_verdict() {
    let mut f = form();
    f.target =
        "http://accounts.trusted.example.session-7f3a9c2e41b8d605.login.evil.test:8443".to_owned();
    f.target_in_scope = false;
    let mut a = App::sized(120, 40);
    a.lens();
    a.state.overlay = Some(Overlay::ScanParams(Box::new(f)));
    a.state.dirty = true;
    a.settle();
    let screen = a.screen();
    assert!(screen.contains("Target "), "{screen}");
    assert!(screen.contains("out of scope"), "{screen}");
    assert!(screen.contains("evil.test"), "{screen}");
}
