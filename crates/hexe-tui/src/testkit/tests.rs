//! Tests of the kit itself, and style-aware snapshots of the shell
//! (focus border, active tab, dialog danger button, palette selection).

use super::*;
use crate::action::Action;
use crate::app::Overlay;
use crate::engine::notice::EngineNotice;
use crate::hit::HitTarget;
use crate::keymap::Context;
use crate::tools::ToolId;

#[test]
fn key_scripts_go_through_the_keymap_and_are_logged() {
    let mut app = App::new();
    app.keys("ctrl+t");
    assert_eq!(app.actions(), [Action::ToggleIntercept]);
    assert!(app.toast().contains("Intercept"), "{}", app.toast());
    // Unbound keys in the list become plain key actions; `j` is nav.down,
    // `f12` is bound nowhere.
    app.keys("j f12");
    assert_eq!(app.actions().get(1), Some(&Action::ScrollDown));
    assert!(matches!(app.actions().get(2), Some(Action::Key(_))));
}

#[test]
fn typed_text_in_the_palette_is_text() {
    let mut app = App::new();
    app.keys("ctrl+shift+p").type_text("go to rec");
    let Some(Overlay::Palette(p)) = &app.state.overlay else {
        panic!("palette closed");
    };
    assert_eq!(p.query, "go to rec");
    app.keys("esc");
    assert!(app.state.overlay.is_none());
}

#[test]
fn clicks_resolve_through_the_hit_map() {
    use crate::shell::lens::Lens;
    // Wide enough for the rail (three columns).
    let mut app = App::sized(160, 45);
    app.act(Action::History(crate::action::HistoryAction::Places))
        .settle();
    let go = Lens::Findings.go_action();
    let (x, y) = app.find(|t| *t == HitTarget::Button(Box::new(go.clone())));
    app.click(x, y);
    assert_eq!(app.active(), ToolId::Findings);
    // The rail row's name is on screen where the hit region is.
    let mut app = App::sized(160, 45);
    app.act(Action::History(crate::action::HistoryAction::Places))
        .settle();
    let (tx, ty) = app.find_text(" Findings");
    assert!(tx < 17, "the rail is the first column: {tx}");
    app.click(tx + 1, ty);
    assert_eq!(app.active(), ToolId::Findings);
}

#[test]
fn separate_clicks_never_merge_into_a_double_click() {
    let mut app = App::new();
    let msg = app.pane(1);
    app.click(msg.0, msg.1).click(msg.0, msg.1);
    assert_eq!(app.chain(), [Context::Editor, Context::Proxy]);
    // A real double click and a drag go through without panicking.
    app.dbl(msg.0, msg.1);
    app.drag(msg, (msg.0 + 3, msg.1 + 1));
    app.wheel(msg.0, msg.1, 3).wheel(msg.0, msg.1, -3);
    app.hover(1, 1).right_click(msg.0, msg.1);
}

#[test]
fn tick_runs_the_clock_forward_and_expires_toasts() {
    let mut app = App::new();
    app.keys("ctrl+t");
    assert!(!app.toast().is_empty());
    let before = app.draws();
    app.tick(1);
    assert!(!app.toast().is_empty(), "not yet");
    app.tick(60_000);
    assert!(app.toast().is_empty(), "expired");
    assert!(app.draws() > before, "expiry redrew");
}

#[test]
fn resize_paste_and_focus_reach_the_state() {
    let mut app = App::new();
    app.resize(80, 24);
    assert_eq!(app.size(), (80, 24));
    assert_eq!(app.screen().lines().count(), 24);
    app.focus(false);
    assert!(!app.state.focused);
    app.focus(true).paste("hello");
    assert!(app.state.focused);
    app.resize(20, 5);
    assert!(app.screen().contains("too small"), "{}", app.screen());
}

#[test]
fn fake_engine_replies_to_actions_and_conditions() {
    let mut app = App::new();
    app.engine
        .on(Action::ToggleIntercept, [notices::intercept(true, 2)])
        .when(
            |s| s.proxy.pending == 2,
            [EngineNotice::Message("two parked".into())],
        );
    app.keys("ctrl+t");
    assert_eq!(app.state.proxy.pending, 2);
    assert_eq!(app.toast(), "two parked");
    // `when` is one-shot; `on` repeats.
    app.keys("ctrl+t");
    assert_eq!(app.engine.delivered().len(), 3);
}

#[test]
fn pushed_notices_show_on_screen() {
    // Wide enough for the listener next to every HTTP history hint.
    let mut app = App::sized(200, 40);
    app.notice(notices::running("127.0.0.1:18080"));
    assert!(app.screen().contains("127.0.0.1:18080"), "{}", app.screen());
    app.notice(notices::stopped("127.0.0.1:18080", "port in use"));
    assert!(app.screen().contains("port in use"), "{}", app.screen());
}

/// The real engine end to end: a request through the proxy to a loopback
/// echo origin shows up in the history table.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_engine_traffic_reaches_the_history_table() {
    let mut rig = RealEngine::start().await;
    let origin = echo_origin().await;
    let mut app = App::new();
    app.attach(&rig);
    let proxy = rig.proxy_addr().await;
    // A path short enough for the lens list's Path column at 120 cells.
    let req = format!(
        "GET http://{origin}/a8-probe HTTP/1.1\r\nHost: {origin}\r\nConnection: close\r\n\r\n"
    );
    let resp = roundtrip(proxy, req.as_bytes()).await;
    assert!(resp.starts_with(b"HTTP/1.1 200 OK"), "{resp:?}");
    assert!(resp.windows(9).any(|w| w == b"/a8-probe"), "echoed");
    app.wait_for_screen(&mut rig, "/a8-probe").await;
    rig.shutdown(std::time::Duration::from_secs(3)).await;
}

// ---- style-aware snapshots of the shell --------------------------------

#[test]
fn styled_shell_focus_border_follows_tab() {
    // 120 cells: the list and the exchange's panes side by side.
    let mut app = App::sized(120, 40);
    assert_styled!(app, "shell_history_focused");
    app.keys("tab");
    assert_styled!(app, "shell_request_focused");
}

#[test]
fn styled_quit_dialog() {
    let mut app = App::sized(80, 24);
    app.keys("ctrl+q");
    assert_styled!(app, "shell_quit_dialog");
}

#[test]
fn styled_palette_selection() {
    let mut app = App::sized(80, 24);
    app.keys("ctrl+p").type_text("rec").keys("down");
    assert_styled!(app, "shell_palette_selection");
}

/// A6 (theme.md §8): with no colour, focus, the active tab and the
/// selected palette row stay distinguishable by symbols and modifiers.
#[test]
fn no_color_keeps_focus_tab_and_selection_apart() {
    use crate::theme::{Depth, Theme, Variant};
    let none = Theme::builtin(Variant::Dark, Depth::None);
    let mut app = App::sized(80, 24);
    let shell = app.styled_with(none);
    // The active lens's chip on the context line: reverse and bold.
    let tab_runs = shell.lines().nth(3).unwrap_or_default();
    assert!(tab_runs.contains(" br"), "{shell}");
    // Focused pane: the thick rule and the marker (at 120 cells, where the
    // exchange's panes are drawn beside the list).
    let mut wide = App::sized(120, 40);
    wide.keys("tab");
    let focused = wide.styled_with(none);
    assert!(focused.contains("━ ▸ Request"), "{focused}");
    insta::assert_snapshot!("shell_80x24_no_color", shell);
    app.keys("ctrl+p").type_text("rec").keys("down");
    let palette = app.styled_with(none);
    let row = palette
        .lines()
        .position(|l| l.contains("▸ "))
        .and_then(|i| palette.lines().nth(i + 1))
        .unwrap_or_default();
    assert!(
        row.contains(" r"),
        "selected palette row is reverse: {palette}"
    );
    insta::assert_snapshot!("shell_palette_80x24_no_color", palette);
    app.keys("esc").keys("ctrl+q");
    insta::assert_snapshot!("shell_quit_dialog_80x24_c16", app.styled_at(Depth::C16));
}

/// B5 UX (`websockets.md` §7 #1): armed WebSocket interception shows in
/// the status bar after the intercept word, muted while intercept is off,
/// `warn` bold while it is on, at every width.
#[test]
fn status_bar_shows_armed_websocket_interception() {
    let keymap = crate::keymap::Keymap::defaults().unwrap();
    let mut state = crate::app::AppState::new(keymap);
    state.proxy.ws_to_server = true;
    let mut app = App::with_state(state, 80, 24);
    let row = app.screen().lines().last().unwrap_or_default().to_owned();
    assert!(row.contains("│ Intercept off · WS → "), "{row}");
    assert_screen!(app, "status_ws_armed_intercept_off");
    assert_styled!(app, "status_ws_armed_intercept_off");
    // Both directions, intercept on, and the narrowest supported width.
    let keymap = crate::keymap::Keymap::defaults().unwrap();
    let mut state = crate::app::AppState::new(keymap);
    state.proxy.ws_to_server = true;
    state.proxy.ws_to_client = true;
    state.proxy.intercept = true;
    state.proxy.pending = 2;
    let app = App::with_state(state, 60, 16);
    let row = app.screen().lines().last().unwrap_or_default().to_owned();
    assert!(row.contains("Intercept on · WS →← · 2 pending"), "{row}");
}

#[test]
fn plain_snapshots_are_named_by_size() {
    let mut app = App::sized(80, 24);
    app.notice(notices::running("127.0.0.1:8080"));
    assert_screen!(app, "shell_proxy_running");
}

#[test]
fn styled_does_not_disturb_the_frame() {
    let mut app = App::sized(80, 24);
    let screen = app.screen();
    let draws = app.draws();
    let styled = app.styled();
    assert_eq!(app.screen(), screen);
    assert_eq!(app.draws(), draws);
    assert!(styled.contains("text_muted@surface"), "{styled}");
    assert_eq!(app.state.theme, crate::theme::Theme::dark());
}
