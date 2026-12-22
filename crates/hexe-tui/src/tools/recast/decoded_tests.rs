//! Playtest E6: the response's decoded view in Recast
//! (`docs/ux/message-views.md` §1): the rule's `raw  decoded  render`
//! switch, `view.decoded`, the label, and that the attempt's bytes stay.

use std::io::Write;

use super::*;
use crate::action::ViewCmd;

const BODY: &str = "{\"ok\":true,\"note\":\"decoded-marker\"}";

fn gz_response() -> Vec<u8> {
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(BODY.as_bytes()).unwrap();
    let body = enc.finish().unwrap();
    let mut raw = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    raw.extend_from_slice(&body);
    raw
}

/// [`one_tab`] after a send answered with `response`.
fn answered(response: Vec<u8>) -> Recast {
    let mut r = one_tab();
    begin(&mut r);
    let tab = active(&r);
    let (id, send) = match tab.sending() {
        Some(s) => (tab.id(), s),
        None => panic!("not sending"),
    };
    let mut item = HistoryItem::new(
        SystemTime::UNIX_EPOCH,
        tab.target().cloned().unwrap_or_else(|| target(80)),
        tab.request().clone(),
    );
    let len = response.len();
    item.response = Some(HttpMessage::response(response));
    item.elapsed = Duration::from_millis(87);
    let ev = RecastEvent::Completed {
        tab: id,
        send,
        summary: SendSummary {
            status: Some(200),
            response_len: len,
            elapsed: item.elapsed,
            redirects: 0,
        },
        item: Box::new(item),
        history_ids: Vec::new(),
    };
    r.on_engine(&EngineNotice::Recast(Box::new(ev)), &mut cx());
    r
}

fn lens_at(r: Recast, w: u16, h: u16) -> App {
    let mut app = App::with_state(app_with(r), w, h);
    app.lens();
    app
}

fn recast(app: &App) -> &Recast {
    match app
        .state
        .tools
        .get(ToolId::Recast.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Recast>())
    {
        Some(r) => r,
        None => panic!("no Recast"),
    }
}

fn wire(app: &App) -> Vec<u8> {
    active(recast(app))
        .response()
        .map(|m| m.as_bytes().to_vec())
        .unwrap_or_default()
}

#[tokio::test]
async fn the_switch_shows_the_decoded_body_and_the_attempt_keeps_its_bytes() {
    let raw = gz_response();
    let mut app = lens_at(answered(raw.clone()), 160, 45);
    assert!(
        app.screen().contains("raw  decoded  render"),
        "{}",
        app.screen()
    );
    assert!(!app.screen().contains("decoded-marker"));
    // By mouse.
    let (x, y) =
        app.find(|t| matches!(t, HitTarget::Button(a) if **a == Action::ResponseDecoded(true)));
    app.click(x + 1, y).settle();
    let screen = app.screen();
    assert!(screen.contains("decoded-marker"), "{screen}");
    assert!(screen.contains("decoded view"), "{screen}");
    assert_eq!(app.toast(), crate::tools::decoded::ON_TOAST);
    insta::assert_snapshot!("e6_recast_decoded_120x40", screen);
    assert_eq!(wire(&app), raw, "the attempt is untouched");
    // Frames and other actions keep the view (the viewer is not reset to
    // the wire bytes behind its back).
    app.resize(120, 40).settle();
    assert!(app.screen().contains("decoded-marker"));
    // The switch's `raw` is the bytes as received.
    app.act(Action::Render(crate::render_view::RenderCmd::ShowRaw))
        .settle();
    let screen = app.screen();
    assert!(!screen.contains("decoded-marker"), "{screen}");
    assert!(!screen.contains("decoded view"), "{screen}");
    // By keyboard, at 80×24.
    let mut app = lens_at(answered(raw.clone()), 80, 24);
    app.act(Action::View(ViewCmd::Decoded)).settle();
    let screen = app.screen();
    assert!(screen.contains("Response · decoded "), "{screen}");
    insta::assert_snapshot!("e6_recast_decoded_80x24", screen);
    app.act(Action::View(ViewCmd::Decoded)).settle();
    assert_eq!(app.toast(), crate::tools::decoded::OFF_TOAST);
    assert_eq!(wire(&app), raw);
}

#[tokio::test]
async fn no_response_and_a_plain_one_are_said() {
    let mut app = lens_at(one_tab(), 120, 40);
    app.act(Action::View(ViewCmd::Decoded)).settle();
    assert_eq!(app.toast(), "No response yet · cast the request first");
    let mut app = lens_at(tab_with_response(), 120, 40);
    app.act(Action::View(ViewCmd::Decoded)).settle();
    assert_eq!(app.toast(), crate::tools::decoded::NOTHING_TOAST);
    assert!(!app.screen().contains("decoded view"));
}
