//! MR: a request a match-and-replace rule changed, in Traffic › proxy
//! (`docs/ux/settings.md` §19.6): the row's `⇄` mark, the line above the
//! request naming the rules, the switch between the request as sent and
//! as the client sent it by mouse and by `traffic.show_original`, and the
//! rule test's source (the client's bytes).

use super::lens_u3::proxy_over;
use super::peek_u4::{rows_11, CART_REQUEST};
use super::*;
use crate::action::RulesCmd;
use crate::testkit::assert_screen;

/// What the client sent: the cart request with a coupon the rule drops.
fn original() -> String {
    CART_REQUEST.replace("WELCOME10", "SPRING-SALE")
}

/// The lens app with #11 opened, rewritten by `swap-coupon`.
fn app_with(w: u16, h: u16) -> App {
    let mut app = list_with(w, h);
    app.keys("enter").settle();
    app
}

/// The lens app on the list, #11 (rewritten by `swap-coupon`) selected.
fn list_with(w: u16, h: u16) -> App {
    let mut all = rows_11();
    all[10].rewritten_by = Some("swap-coupon".to_owned());
    let (_, mut p) = proxy_over(&all, 10, true);
    p.show_record_for_test(HistoryRecord {
        summary: all[10].clone(),
        request: HttpMessage::request(CART_REQUEST.as_bytes().to_vec()),
        response: None,
        request_original: Some(HttpMessage::request(original().into_bytes())),
    });
    let mut app = App::with_state(state_with(p), w, h);
    app.lens();
    app.settle();
    app
}

#[test]
fn the_row_is_marked() {
    let app = list_with(80, 24);
    let row = app
        .screen()
        .lines()
        .find(|l| l.contains("/api/v1/cart"))
        .map(str::to_owned)
        .unwrap_or_default();
    assert!(row.contains('⇄'), "{}", app.screen());
}

#[test]
fn the_request_shows_as_sent_and_flips_to_what_the_client_sent() {
    let app = app_with(80, 24);
    let screen = app.screen();
    assert!(screen.contains("⇄ swap-coupon"), "{screen}");
    assert!(screen.contains("Request · as sent"), "{screen}");
    assert_screen!(app, "traffic_rewritten_sent");
    let mut app = app_with(200, 50);
    let screen = app.screen();
    assert!(screen.contains("⇄ rewritten by swap-coupon"), "{screen}");
    assert!(screen.contains("WELCOME10") && !screen.contains("SPRING-SALE"));
    // A click on the switch shows the client's bytes.
    let (x, y) = app.find(
        |t| matches!(t, HitTarget::Button(a) if **a == Action::Rules(RulesCmd::ShowOriginal)),
    );
    app.click(x, y).settle();
    let screen = app.screen();
    assert!(screen.contains("SPRING-SALE"), "{screen}");
    assert!(screen.contains("as the client sent it"), "{screen}");
    assert!(screen.contains("show sent"), "{screen}");
    assert_screen!(app, "traffic_rewritten_original");
    // The action flips it back.
    app.act(Action::Rules(RulesCmd::ShowOriginal)).settle();
    assert!(app.screen().contains("WELCOME10"), "{}", app.screen());
}

#[test]
fn the_rule_test_runs_on_what_the_client_sent() {
    let app = app_with(80, 24);
    let Some(t) = app.state.tools.builtin(ToolId::Proxy) else {
        panic!("proxy")
    };
    let Some(s) = crate::tools::sources_of(t).rule_test_source() else {
        panic!("a source")
    };
    assert!(s.label.starts_with("#11 POST"), "{}", s.label);
    assert!(String::from_utf8_lossy(s.request.as_bytes()).contains("SPRING-SALE"));
}

#[test]
fn a_request_no_rule_changed_says_so() {
    let all = rows_11();
    let (_, mut p) = proxy_over(&all, 10, true);
    p.show_record_for_test(HistoryRecord {
        summary: all[10].clone(),
        request: HttpMessage::request(CART_REQUEST.as_bytes().to_vec()),
        response: None,
        request_original: None,
    });
    let mut app = App::with_state(state_with(p), 80, 24);
    app.lens();
    app.keys("enter").settle();
    assert!(!app.screen().contains("rewritten by"));
    app.act(Action::Rules(RulesCmd::ShowOriginal)).settle();
    assert!(
        app.toast().contains("No rule changed this request"),
        "{}",
        app.toast()
    );
}
