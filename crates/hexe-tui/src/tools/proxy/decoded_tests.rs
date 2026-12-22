//! Playtest E6: the response's decoded view in Traffic › proxy
//! (`docs/ux/message-views.md` §1) through the whole app: the switch by
//! mouse, `view.decoded` by keyboard, the rule's label, copy, and that
//! the stored bytes and what leaves the pane stay the wire's.

use std::io::Write;

use super::lens_u3::proxy_over;
use super::peek_u4::{rows_11, CART_REQUEST};
use super::*;
use crate::action::ViewCmd;

const BODY: &str = "{\"ok\": true, \"items\": 3, \"note\": \"decoded-marker\"}";

fn gzip(data: &[u8]) -> Vec<u8> {
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

fn gz_response() -> Vec<u8> {
    let body = gzip(BODY.as_bytes());
    let mut raw = format!(
        "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    raw.extend_from_slice(&body);
    raw
}

/// The lens app with #11 opened, its response gzip-coded.
fn app_with(response: Vec<u8>, w: u16, h: u16) -> App {
    let all = rows_11();
    let (_, mut p) = proxy_over(&all, 10, true);
    p.show_record_for_test(HistoryRecord {
        summary: all[10].clone(),
        request: HttpMessage::request(CART_REQUEST.as_bytes().to_vec()),
        response: Some(HttpMessage::response(response)),
        request_original: None,
    });
    let mut app = App::with_state(state_with(p), w, h);
    app.lens();
    app.keys("enter").settle();
    app
}

/// What the pane hands out as "the response" (the tutorial's facts read
/// it as Send to … does): the bytes as received, whatever is shown.
fn stored(app: &App) -> Vec<u8> {
    app.state
        .tools
        .get(ToolId::Proxy.index())
        .and_then(|t| crate::tools::tutorial_facts_of(&**t).response)
        .unwrap()
}

fn decoded_chip(app: &App) -> (u16, u16) {
    app.find(|t| matches!(t, HitTarget::Button(a) if **a == Action::ResponseDecoded(true)))
}

#[test]
fn the_switch_shows_the_decoded_body_and_says_it_is_a_view() {
    let wire = gz_response();
    let mut app = app_with(wire.clone(), 120, 40);
    assert!(
        app.screen().contains("raw  decoded  hex"),
        "{}",
        app.screen()
    );
    assert!(!app.screen().contains("decoded-marker"));
    // By mouse: the rule's `decoded`.
    let (x, y) = decoded_chip(&app);
    app.click(x + 1, y).settle();
    let screen = app.screen();
    assert!(screen.contains("decoded-marker"), "{screen}");
    assert!(
        screen.contains("decoded view"),
        "the rule says so: {screen}"
    );
    assert!(
        screen.contains("Content-Encoding: gzip"),
        "the head is as received: {screen}"
    );
    assert_eq!(app.toast(), crate::tools::decoded::ON_TOAST);
    insta::assert_snapshot!("e6_traffic_decoded_120x40", screen);
    // Nothing stored changed, and what leaves the pane is the wire's.
    assert_eq!(stored(&app), wire);
    // Copy takes what is shown and says so.
    app.act(Action::SelectAll).settle();
    app.act(Action::Copy).settle();
    // Without a system clipboard the toast names the fallback after the
    // view (QA-2940).
    assert_eq!(app.toast(), "Copied selection (decoded view) · hexe only");
    assert!(app
        .state
        .clipboard
        .internal()
        .is_some_and(|t| t.contains("decoded-marker")));
    // By keyboard: `view.decoded` again is raw.
    app.act(Action::View(ViewCmd::Decoded)).settle();
    assert_eq!(app.toast(), crate::tools::decoded::OFF_TOAST);
    let screen = app.screen();
    assert!(!screen.contains("decoded-marker"), "{screen}");
    assert!(!screen.contains("decoded view"), "{screen}");
    assert_eq!(stored(&app), wire);
}

#[test]
fn hex_and_raw_are_the_bytes_as_received() {
    let mut app = app_with(gz_response(), 120, 40);
    app.keys("tab").settle();
    app.act(Action::View(ViewCmd::Decoded)).settle();
    assert!(app.screen().contains("decoded-marker"));
    // Hex leaves the view: the dump is the wire's (gzip magic 1f 8b).
    app.act(Action::View(ViewCmd::Hex)).settle();
    let screen = app.screen();
    assert!(!screen.contains("decoded view"), "{screen}");
    assert!(screen.contains("1f 8b"), "{screen}");
    // `decoded` from hex comes back as text.
    app.act(Action::View(ViewCmd::Decoded)).settle();
    assert!(app.screen().contains("decoded-marker"), "{}", app.screen());
    app.act(Action::View(ViewCmd::Raw)).settle();
    assert!(!app.screen().contains("decoded-marker"));
}

#[test]
fn a_plain_response_says_there_is_nothing_to_undo() {
    let plain = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec();
    let mut app = app_with(plain.clone(), 120, 40);
    app.act(Action::View(ViewCmd::Decoded)).settle();
    assert_eq!(app.toast(), crate::tools::decoded::NOTHING_TOAST);
    assert!(!app.screen().contains("decoded view"), "{}", app.screen());
    assert_eq!(stored(&app), plain);
}

#[test]
fn the_view_fits_80x24_and_the_peek_refuses_it() {
    let mut app = app_with(gz_response(), 80, 24);
    app.keys("tab").settle();
    app.act(Action::View(ViewCmd::Decoded)).settle();
    let screen = app.screen();
    // 40 cells: a short label that still says it is not the wire, whole
    // (batch 3 fix round, E6); the switch gave way to it, `raw` kept.
    assert!(screen.contains("≠ wire"), "{screen}");
    assert!(!screen.contains("decoded…"), "{screen}");
    assert!(screen.contains(" raw "), "{screen}");
    insta::assert_snapshot!("e6_traffic_decoded_80x24", screen);
    // Back on the list with only the peek: said, nothing switches.
    app.keys("esc").settle();
    app.act(Action::View(ViewCmd::Decoded)).settle();
    let t = app.toast();
    assert!(
        t == crate::tools::decoded::PEEK_TOAST || t == crate::tools::decoded::NO_VIEW_TOAST,
        "{t}"
    );
}
