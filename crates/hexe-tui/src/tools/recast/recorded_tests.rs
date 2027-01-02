//! A `{{name}}` that came with a request (QA-CAP-3): Recast says it is sent
//! as text and offers the one action that makes it a variable.
#![allow(clippy::unwrap_used)]

use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};

use super::tests::{active, active_ui, app_with};
use super::*;
use crate::testkit::App;

fn opened(text: &str) -> Recast {
    let mut r = Recast::default();
    let request = AppRequest::SendToRecast {
        request: HttpMessage::request(text.as_bytes().to_vec()),
        target: Target::new(Scheme::Http, "127.0.0.1", 9000),
    };
    assert!(r.receive(&request, &mut ToolCx::new(None)));
    r
}

fn act(r: &mut Recast, action: Action) -> Vec<String> {
    let mut c = ToolCx::new(None);
    r.handle(&action, &mut c);
    super::tests::toasts(&c.take_requests())
}

fn names(r: &Recast) -> Vec<String> {
    let found = active(r).request().variables();
    found.iter().map(|p| p.name.to_owned()).collect()
}

fn lens_at(r: Recast, w: u16, h: u16) -> App {
    let mut app = App::with_state(app_with(r), w, h);
    app.lens();
    app
}

const RECORDED: &str = "GET /p?q={{password}} HTTP/1.1\r\nHost: shop.test\r\n\r\n";

#[test]
fn recast_says_a_recorded_name_is_text_and_one_action_makes_it_a_variable() {
    let wide = lens_at(opened(RECORDED), 240, 50).screen();
    assert!(
        wide.contains("{{password}} came with the request · sent as text"),
        "{wide}"
    );
    let screen = lens_at(opened(RECORDED), 160, 45).screen();
    assert!(screen.contains("{{password}} · sent as text"), "{screen}");
    insta::assert_snapshot!("recast_recorded_name_160x45", screen);

    let mut r = opened(RECORDED);
    assert!(names(&r).is_empty());
    let menu = r.context_menu(&MenuTarget::Keyboard);
    assert!(menu.is_some_and(|m| m
        .item(&Action::RecastMakeVariable)
        .is_some_and(|i| i.disabled.is_none())));
    let said = act(&mut r, Action::RecastMakeVariable);
    assert_eq!(
        said,
        ["{{password}} is a variable now · undo takes it back"]
    );
    assert_eq!(names(&r), ["password"]);
    assert_eq!(active(&r).request().as_bytes(), RECORDED.as_bytes());
    let app = lens_at(r, 160, 45);
    assert!(!app.screen().contains("sent as text"), "{}", app.screen());

    let mut r = opened(RECORDED);
    act(&mut r, Action::RecastMakeVariable);
    act(&mut r, Action::Undo);
    assert!(names(&r).is_empty());
    assert_eq!(active_ui(&r).plain, ["password"]);
}

#[test]
fn a_duplicate_and_a_new_tab_keep_whose_text_it_is() {
    let mut r = opened("GET /p?q={{password}} HTTP/1.1\r\nHost: shop.test\r\nX: {{b}}\r\n\r\n");
    act(&mut r, Action::RecastMakeVariable);
    for action in [Action::RecastDuplicateTab, Action::SendToRecast] {
        act(&mut r, action.clone());
        assert_eq!(names(&r), ["password"], "{action:?}");
    }
    assert_eq!(r.set.len(), 3);
}

/// A whole request the user pastes is theirs.
#[test]
fn a_pasted_request_keeps_its_variables() {
    let mut r = Recast::default();
    act(&mut r, Action::Paste(RECORDED.to_owned()));
    assert_eq!(names(&r), ["password"]);
}

#[test]
fn a_click_on_the_note_makes_the_name_a_variable() {
    for (w, h) in [(240, 50), (160, 45), (120, 40), (80, 24)] {
        let mut app = lens_at(opened(RECORDED), w, h);
        let screen = app.screen();
        let (y, line) = screen
            .lines()
            .enumerate()
            .find(|(_, l)| l.contains("▸ Request") || l.contains("s text"))
            .unwrap_or_else(|| panic!("{w}x{h}: no note:\n{screen}"));
        // `sent as text`, `is text` or `names as text`, by the room.
        let at = line.find("s text");
        let at = at.unwrap_or_else(|| panic!("{w}x{h}: no note:\n{screen}"));
        let x = crate::ui::width(&line[..at]);
        app.click(x + 2, u16::try_from(y).unwrap());
        assert!(
            !app.screen().contains("s text"),
            "{w}x{h}: {}",
            app.screen()
        );
        assert!(
            app.screen().contains("is a variable now"),
            "{w}x{h}: {}",
            app.screen()
        );
    }
}
