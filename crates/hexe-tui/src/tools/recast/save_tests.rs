//! Playtest E7: Save to file (`docs/ux/message-views.md` §2) from Recast:
//! the pane menu's rows, the path prompt with its suggested name, the
//! write off the UI thread, the overwrite question and Tab completion.

use hexe_core::http::save::SavePart;

use super::*;
use crate::action::SaveCmd;
use crate::app::Overlay;
use crate::shell::quick_menu::{GoToPrompt, PromptKind};
use crate::tools::proxy::filter::LineInput;

const BODY: &[u8] = b"{\"ok\":true,\"user\":\"alice\"}";

fn save(response: bool, part: SavePart) -> Action {
    Action::Save(SaveCmd { response, part })
}

fn lens_at(r: Recast, w: u16, h: u16) -> App {
    let mut app = App::with_state(app_with(r), w, h);
    app.lens();
    app
}

fn prompt(app: &App) -> &GoToPrompt {
    match &app.state.overlay {
        Some(Overlay::GoToId(p)) if p.kind == PromptKind::SaveFile => p,
        _ => panic!("no save prompt:\n{}", app.screen()),
    }
}

/// Replaces the typed path (the suggested one starts with the test's own
/// working directory).
fn set_path(app: &mut App, path: &str) {
    if let Some(Overlay::GoToId(p)) = &mut app.state.overlay {
        p.input = LineInput::with_text(path);
    }
    // A frame for the new text.
    let (w, h) = app.size();
    app.resize(w, h).settle();
}

#[tokio::test]
async fn the_prompt_suggests_a_name_from_the_url_and_writes_nothing() {
    let mut app = lens_at(tab_with_response(), 80, 24);
    app.act(save(true, SavePart::Body)).settle();
    let p = prompt(&app);
    // `/api/login` with a JSON body.
    assert!(p.input.text().ends_with("login.json"), "{}", p.input.text());
    assert_eq!(
        p.error.as_deref(),
        Some("response · body as received · Tab completes")
    );
    assert!(p.quiet && !p.busy);
    set_path(&mut app, "~/loot/login.json");
    insta::assert_snapshot!("e7_save_prompt_80x24", app.screen());
    // Without an engine Enter says so and the prompt stays.
    app.keys("enter").settle();
    assert_eq!(
        prompt(&app).error.as_deref(),
        Some("the engine is still starting")
    );
    // Esc closes; nothing was written, nothing is pending.
    app.keys("esc").settle();
    assert!(app.state.overlay.is_none());
    assert!(app.state.save.is_none());
    // The other parts name themselves.
    app.act(save(true, SavePart::Whole)).settle();
    assert!(prompt(&app).input.text().ends_with("login.response.http"));
    app.keys("esc");
    app.act(save(false, SavePart::Headers)).settle();
    assert!(prompt(&app)
        .input
        .text()
        .ends_with("login.request-headers.txt"));
    let mut wide = lens_at(tab_with_response(), 120, 40);
    wide.act(save(true, SavePart::BodyDecoded)).settle();
    set_path(&mut wide, "~/loot/login.json");
    insta::assert_snapshot!("e7_save_prompt_120x40", wide.screen());
}

#[test]
fn nothing_to_save_is_said() {
    // No response yet.
    let mut app = lens_at(one_tab(), 80, 24);
    app.act(save(true, SavePart::Whole)).settle();
    assert_eq!(app.toast(), "No response to save");
    assert!(app.state.overlay.is_none());
    // A request without a body.
    let mut r = Recast::default();
    r.receive(
        &AppRequest::SendToRecast {
            request: HttpMessage::request(b"GET /x HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec()),
            target: Target::new(Scheme::Https, "shop.test", 443),
        },
        &mut cx(),
    );
    let mut app = lens_at(r, 80, 24);
    app.act(save(false, SavePart::Body)).settle();
    assert_eq!(app.toast(), "Nothing to save · the message has no body");
    assert!(app.state.overlay.is_none());
}

#[tokio::test]
async fn the_pane_menus_offer_each_of_the_four_parts_once() {
    for (pane, response) in [(REQUEST, false), (RESPONSE, true)] {
        let mut r = tab_with_response();
        r.panes.set_focus(pane);
        let menu = r.context_menu(&crate::menu::MenuTarget::Keyboard).unwrap();
        let saves: Vec<SaveCmd> = menu
            .actions()
            .into_iter()
            .filter_map(|a| match a {
                Action::Save(c) => Some(c),
                _ => None,
            })
            .collect();
        let own = saves.iter().filter(|c| c.response == response).count();
        assert_eq!(own, 4, "pane {pane}");
        // The response's menu has the request's row too, beside Copy as.
        let whole = saves.iter().filter(|c| **c == crate::menu::SAVE_REQUEST);
        assert_eq!(whole.count(), 1, "pane {pane}");
        assert_eq!(saves.len(), 4 + usize::from(response), "pane {pane}");
    }
}

/// End to end with a real engine: the write, the overwrite question, the
/// completion.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn enter_writes_the_file_and_an_existing_one_asks_first() {
    let mut rig = crate::testkit::engine::RealEngine::start().await;
    let mut app = lens_at(tab_with_response(), 120, 40);
    app.attach(&rig);
    app.pump(&mut rig, Duration::from_millis(100)).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("login.json");
    let typed = path.to_string_lossy().into_owned();

    app.act(save(true, SavePart::Body)).settle();
    // Tab completes a partial path off the UI thread.
    std::fs::create_dir(dir.path().join("loot")).unwrap();
    set_path(&mut app, &format!("{}/lo", dir.path().display()));
    app.keys("tab");
    for _ in 0..crate::testkit::engine::polls(20) {
        if prompt(&app).input.text().ends_with("/loot/") {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(20)).await;
    }
    assert!(
        prompt(&app).input.text().ends_with("/loot/"),
        "{}",
        prompt(&app).input.text()
    );

    set_path(&mut app, &typed);
    app.keys("enter");
    for _ in 0..crate::testkit::engine::polls(20) {
        if app.state.overlay.is_none() {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(20)).await;
    }
    assert!(app.state.overlay.is_none(), "{}", app.screen());
    assert_eq!(std::fs::read(&path).unwrap(), BODY);
    assert!(app.toast().starts_with("Saved 26 B to "), "{}", app.toast());
    assert!(app.toast().ends_with("login.json"), "{}", app.toast());

    // Again, the headers to the same path: asked, not written.
    app.act(save(true, SavePart::Headers)).settle();
    set_path(&mut app, &typed);
    app.keys("enter");
    for _ in 0..crate::testkit::engine::polls(20) {
        if prompt(&app).error.as_deref() == Some(crate::app::save_file::EXISTS) {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(20)).await;
    }
    assert_eq!(
        prompt(&app).error.as_deref(),
        Some(crate::app::save_file::EXISTS)
    );
    assert!(!prompt(&app).quiet, "a warning, not news");
    assert_eq!(std::fs::read(&path).unwrap(), BODY);
    // Editing the path takes the question back: the next Enter asks again
    // rather than replacing.
    app.type_text("x");
    app.keys("backspace");
    app.keys("enter");
    for _ in 0..crate::testkit::engine::polls(20) {
        if prompt(&app).error.as_deref() == Some(crate::app::save_file::EXISTS) {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(20)).await;
    }
    assert_eq!(std::fs::read(&path).unwrap(), BODY);
    // Enter on the same path: replaced.
    app.keys("enter");
    for _ in 0..crate::testkit::engine::polls(20) {
        if app.state.overlay.is_none() {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(20)).await;
    }
    assert!(app.state.overlay.is_none(), "{}", app.screen());
    let now = std::fs::read(&path).unwrap();
    assert!(now.starts_with(b"HTTP/1.1 200 OK\r\n") && now.ends_with(b"\r\n\r\n"));
    rig.shutdown(Duration::from_secs(3)).await;
}

/// PLAYTESTFIX-10: the file does not say https, so the prompt does; only
/// where it matters (the whole request).
#[tokio::test]
async fn a_request_to_an_https_target_says_what_sqlmap_needs() {
    use crate::app::save_file::HTTPS_NOTE;
    let mut app = lens_at(tab_with_response(), 120, 40);
    for (response, part, said) in [
        (false, SavePart::Whole, true),
        (false, SavePart::Headers, false),
        (true, SavePart::Whole, false),
    ] {
        app.act(save(response, part)).settle();
        let note = prompt(&app).error.clone().unwrap_or_default();
        assert_eq!(note.contains(HTTPS_NOTE), said, "{note}");
        app.keys("esc").settle();
    }
}
