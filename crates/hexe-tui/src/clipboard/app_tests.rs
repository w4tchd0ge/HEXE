//! E2 through the whole app (A8 testkit): copy, cut and paste in message
//! editors, the copy-as actions, the OSC 52 bytes the event loop writes,
//! and native clipboard reports.

use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};

use super::*;
use crate::action::Action;
use crate::app::{write_osc52, AppState};
use crate::keymap::Keymap;
use crate::testkit::App;
use crate::tools::{AppRequest, ToolId};

const REQUEST: &str = "GET /a?q=1 HTTP/1.1\r\nHost: a.test\r\n\r\n";

fn app(backend: ClipboardBackend) -> App {
    let keymap = Keymap::defaults().unwrap_or_else(|e| panic!("{e}"));
    let mut state = AppState::new(keymap);
    state.clipboard = Clipboard::new(
        ClipboardConfig {
            backend,
            ..ClipboardConfig::default()
        },
        Env::default(),
    );
    App::with_state(state, 120, 40)
}

/// `app` with a Recast tab holding [`REQUEST`], its request editor
/// focused.
fn recast(backend: ClipboardBackend) -> App {
    let mut app = app(backend);
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(REQUEST.as_bytes().to_vec()),
        target: Target::new(Scheme::Https, "a.test", 443),
    });
    app.keys("alt+shift+r");
    assert_eq!(app.active(), ToolId::Recast);
    app
}

fn request_text(app: &App) -> String {
    let f = app
        .state
        .active_tool()
        .and_then(|t| t.focused_editor())
        .unwrap_or_else(|| panic!("no focused editor"));
    String::from_utf8_lossy(f.editor.message().as_bytes()).into_owned()
}

fn osc52_sent(app: &mut App) -> Option<String> {
    let mut out = Vec::new();
    write_osc52(&mut out, &mut app.state).unwrap_or_else(|e| panic!("{e}"));
    if out.is_empty() {
        return None;
    }
    let body = out
        .strip_prefix(b"\x1b]52;c;")
        .and_then(|s| s.strip_suffix(b"\x07"))
        .unwrap_or_else(|| panic!("not OSC 52: {out:?}"));
    let raw = Transform::Base64Decode
        .apply(body)
        .unwrap_or_else(|e| panic!("{e}"));
    Some(String::from_utf8_lossy(&raw).into_owned())
}

#[test]
fn ctrl_c_copies_the_editor_selection_through_osc52() {
    let mut app = recast(ClipboardBackend::Osc52);
    app.keys("ctrl+a ctrl+c");
    // The session's first OSC 52-only copy says how it travelled, at Info
    // (no ✓: the terminal never acknowledges it); later ones are short.
    assert_eq!(app.toast(), "Copied selection · via terminal (OSC 52)");
    assert_eq!(
        app.state.toast.as_ref().map(|t| t.level),
        Some(crate::toast::ToastLevel::Info)
    );
    assert_eq!(app.state.clipboard.internal(), Some(REQUEST));
    assert_eq!(osc52_sent(&mut app).as_deref(), Some(REQUEST));
    assert_eq!(osc52_sent(&mut app), None, "written once, between frames");
    app.keys("ctrl+c");
    assert_eq!(app.toast(), "Copied selection");
    assert_eq!(
        app.state.toast.as_ref().map(|t| t.level),
        Some(crate::toast::ToastLevel::Success)
    );
}

#[test]
fn ctrl_c_with_nothing_selected_still_names_the_quit_key() {
    let mut app = recast(ClipboardBackend::Osc52);
    app.keys("ctrl+c");
    assert!(
        app.toast().starts_with("Nothing selected"),
        "{}",
        app.toast()
    );
    assert_eq!(app.state.clipboard.internal(), None);
}

#[test]
fn cut_removes_the_selection_as_one_undo_step_and_paste_puts_it_back() {
    let mut app = recast(ClipboardBackend::Internal);
    app.keys("ctrl+a ctrl+x");
    assert_eq!(request_text(&app), "");
    assert_eq!(app.state.clipboard.internal(), Some(REQUEST));
    assert_eq!(app.toast(), "Cut selection · hexe clipboard only");
    app.keys("ctrl+z");
    assert_eq!(request_text(&app), REQUEST, "one undo restores it");
    // Ctrl+V pastes hexe's copy where the caret is (the end).
    app.keys("ctrl+end ctrl+v");
    assert_eq!(request_text(&app), format!("{REQUEST}{REQUEST}"));
}

#[test]
fn cut_in_a_read_only_viewer_copies_nothing() {
    let mut app = recast(ClipboardBackend::Internal);
    // The response viewer (read-only, empty until a send).
    app.keys("tab ctrl+a ctrl+x");
    assert_eq!(app.state.clipboard.internal(), None);
    assert_eq!(app.toast(), "Nothing selected");
    app.state.clipboard.copy("kept".into());
    app.keys("ctrl+v");
    assert_eq!(app.toast(), "Read-only message");
}

#[test]
fn paste_with_nothing_copied_points_at_the_terminal_paste() {
    let mut app = recast(ClipboardBackend::Osc52);
    app.keys("ctrl+v");
    assert_eq!(app.toast(), NOTHING_TO_PASTE);
    assert_eq!(request_text(&app), REQUEST);
}

#[test]
fn copy_as_actions_reach_the_clipboard() {
    let mut app = recast(ClipboardBackend::Osc52);
    app.act(Action::CopyAsHttp);
    assert_eq!(app.toast(), "Copied HTTP request · via terminal (OSC 52)");
    assert_eq!(app.state.clipboard.internal(), Some(REQUEST));
    app.act(Action::CopyUrl);
    assert_eq!(app.toast(), "Copied URL");
    let url = osc52_sent(&mut app).unwrap_or_default();
    assert!(
        url.starts_with("https://a.test") && url.ends_with("/a?q=1"),
        "{url}"
    );
    app.act(Action::CopyAsCurl);
    assert_eq!(app.toast(), "Copied curl command");
    assert!(app
        .state
        .clipboard
        .internal()
        .is_some_and(|c| c.starts_with("curl ")));
    // The internal backend says where it went.
    let mut app = recast(ClipboardBackend::Internal);
    app.act(Action::CopyUrl);
    assert_eq!(app.toast(), "Copied URL · hexe clipboard only");
    assert_eq!(osc52_sent(&mut app), None);
}

#[test]
fn oversized_osc52_copies_warn_and_stay_in_hexe() {
    let mut app = recast(ClipboardBackend::Osc52);
    app.state.clipboard.set_config(ClipboardConfig {
        backend: ClipboardBackend::Osc52,
        osc52_max_bytes: 1024,
    });
    app.paste(&"x".repeat(2000));
    app.keys("ctrl+a ctrl+c");
    assert_eq!(app.toast(), "Copied to hexe only · too big for OSC 52");
    assert_eq!(osc52_sent(&mut app), None);
    assert!(app
        .state
        .clipboard
        .internal()
        .is_some_and(|c| c.len() > 2000));
    // A cut says its own verb (UX E2).
    app.keys("ctrl+x");
    assert_eq!(app.toast(), "Cut to hexe only · too big for OSC 52");
    assert_eq!(request_text(&app), "");
}

#[test]
fn native_reports_paste_or_fall_back_once() {
    let mut app = recast(ClipboardBackend::Internal);
    app.keys("ctrl+end");
    app.state
        .handle_clipboard(ClipboardEvent::Pasted("X-Native: 1".into()));
    assert!(request_text(&app).ends_with("X-Native: 1"));
    app.state
        .handle_clipboard(ClipboardEvent::Pasted(String::new()));
    assert_eq!(app.toast(), NOTHING_TO_PASTE);
    // A failed read pastes hexe's own copy instead.
    app.state.clipboard.copy("Y".into());
    app.state
        .handle_clipboard(ClipboardEvent::ReadFailed("no display".into()));
    assert!(request_text(&app).ends_with("X-Native: 1Y"));
    // A failed write is said once per session.
    let mut app = recast(ClipboardBackend::Native);
    app.state
        .handle_clipboard(ClipboardEvent::WriteFailed("no display".into()));
    assert_eq!(app.toast(), "Native clipboard unavailable · see log");
    app.state.toast = None;
    app.state
        .handle_clipboard(ClipboardEvent::WriteFailed("no display".into()));
    assert!(app.state.toast.is_none(), "said once");
}

#[test]
fn every_clipboard_action_is_in_the_palette() {
    for id in [
        "editor.copy",
        "editor.cut",
        "editor.paste",
        "message.copy_url",
        "message.copy_curl",
        "message.copy_http",
    ] {
        assert!(Action::from_id(id).is_some(), "{id}");
    }
}

/// `app` with a Recast tab holding `raw` (any bytes), request focused.
fn recast_raw(backend: ClipboardBackend, raw: &[u8]) -> App {
    let mut app = app(backend);
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(raw.to_vec()),
        target: Target::new(Scheme::Https, "a.test", 443),
    });
    app.keys("alt+shift+r");
    assert_eq!(app.active(), ToolId::Recast);
    app
}

fn request_bytes(app: &App) -> Vec<u8> {
    app.state
        .active_tool()
        .and_then(|t| t.focused_editor())
        .map(|f| f.editor.message().as_bytes().to_vec())
        .unwrap_or_else(|| panic!("no focused editor"))
}

/// Regression (E2 review): copies are text, so a selection that is not
/// UTF-8 reaches the clipboard with U+FFFD. Cut would then delete the
/// original bytes for good (and Paste would put back different ones):
/// it is refused; Copy goes ahead but says it was lossy.
#[test]
fn binary_selections_are_not_cut_and_copy_says_it_was_lossy() {
    let raw: &[u8] = b"GET /a HTTP/1.1\r\nX-Bin: \xff\xfe\x00\r\n\r\n";
    let mut app = recast_raw(ClipboardBackend::Osc52, raw);
    app.keys("ctrl+a ctrl+x");
    assert_eq!(request_bytes(&app), raw, "not a byte deleted");
    assert_eq!(app.toast(), crate::app::BINARY_CUT);
    assert_eq!(app.state.clipboard.internal(), None);
    assert_eq!(osc52_sent(&mut app), None);
    app.keys("ctrl+c");
    assert_eq!(app.toast(), crate::app::BINARY_COPY);
    let sent = osc52_sent(&mut app).unwrap_or_else(|| panic!("no OSC 52"));
    assert!(sent.contains("X-Bin: \u{fffd}\u{fffd}\0"), "{sent:?}");
    // The lossy warning took the first OSC 52 copy; the note comes next.
    app.act(Action::CopyUrl);
    assert_eq!(app.toast(), "Copied URL · via terminal (OSC 52)");
    // A UTF-8 selection in the same message still cuts.
    app.keys("ctrl+home shift+right shift+right shift+right ctrl+x");
    assert!(request_bytes(&app).starts_with(b" /a"));
    assert_eq!(app.state.clipboard.internal(), Some("GET"));
}

/// Hostile clipboard text (an OSC 52 write, BEL, NUL, a bidi override)
/// pasted with Ctrl+V lands byte-exact as one undo step, and the screen
/// never carries a raw control byte.
#[test]
fn hostile_paste_is_byte_exact_one_undo_step_and_inert_on_screen() {
    let hostile = "\x1b]52;c;ZXZpbA==\x07\x00\u{202e}x\x1b[2J";
    let mut app = recast(ClipboardBackend::Internal);
    app.state.clipboard.copy(hostile.into());
    app.keys("ctrl+home ctrl+v");
    let got = request_bytes(&app);
    assert!(got.starts_with(hostile.as_bytes()), "{got:?}");
    assert_eq!(&got[hostile.len()..], REQUEST.as_bytes());
    let screen = app.screen();
    assert!(
        !screen.chars().any(|c| c.is_control() && c != '\n'),
        "raw control on screen: {screen:?}"
    );
    assert!(!screen.contains('\u{202e}'), "bidi override drawn raw");
    app.keys("ctrl+z");
    assert_eq!(request_text(&app), REQUEST, "one undo step");
}
