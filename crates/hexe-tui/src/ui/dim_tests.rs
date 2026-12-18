//! Playtest K5 through the whole app: the pane with focus keeps full
//! contrast, the others are drawn one step muted, in the lens shell, with
//! `[ui] dim_unfocused` on (the default) and enough colours.

use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};

use crate::action::Action;
use crate::testkit::App;
use crate::theme::{Depth, Theme, Variant};
use crate::tools::{AppRequest, ToolId};

const REQUEST: &str = "GET /a HTTP/1.1\r\nHost: a.test\r\n\r\n";

/// Recast with one request: the request pane focused, the response pane not.
fn recast(w: u16, h: u16) -> App {
    let mut app = App::sized(w, h);
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(REQUEST.as_bytes().to_vec()),
        target: Target::new(Scheme::Https, "a.test", 443),
    });
    app.keys("alt+shift+r");
    assert_eq!(app.active(), ToolId::Recast);
    app
}

/// The foreground of the first cell of `text` on screen.
fn fg_of(app: &App, text: &str) -> ratatui::style::Color {
    let (x, y) = app.find_text(text);
    app.buffer()
        .cell((x, y))
        .map_or(ratatui::style::Color::Reset, |c| c.fg)
}

fn set_dim(app: &mut App, on: bool) {
    app.state.theme_inputs.dim_unfocused = on;
    app.state.rebuild_theme();
    app.act(Action::Redraw);
}

#[test]
fn the_unfocused_pane_title_is_muted_and_the_focused_one_keeps_its_accent() {
    for (w, h) in [(80, 24), (140, 40)] {
        let mut app = recast(w, h);
        let theme = app.state.theme;
        assert!(theme.dim_unfocused, "on by default");
        assert_eq!(fg_of(&app, "Response"), theme.text_muted, "{w}x{h}");
        assert_eq!(fg_of(&app, "Request"), theme.accent, "{w}x{h}");
        // The focused pane's own bytes are not dimmed.
        assert_ne!(fg_of(&app, "GET"), theme.text_muted);
        set_dim(&mut app, false);
        assert_ne!(fg_of(&app, "Response"), theme.text_muted, "off: as before");
    }
}

#[test]
fn moving_the_focus_moves_the_dimming() {
    let mut app = recast(140, 40);
    let theme = app.state.theme;
    for _ in 0..4 {
        if app.screen().contains("▸ Response") {
            break;
        }
        app.act(Action::FocusNext);
    }
    assert!(app.screen().contains("▸ Response"), "{}", app.screen());
    assert_eq!(fg_of(&app, "Response"), theme.accent);
    assert_eq!(fg_of(&app, "Request"), theme.text_muted);
    // By mouse: a click in the request pane brings its contrast back.
    let (x, y) = app.find_text("Host: a.test");
    app.click(x, y);
    assert_eq!(fg_of(&app, "Request"), theme.accent);
    assert_eq!(fg_of(&app, "Response"), theme.text_muted);
}

#[test]
fn sixteen_colours_and_no_colour_keep_the_rule_and_title_cue_only() {
    for depth in [Depth::C16, Depth::None] {
        let mut app = recast(140, 40);
        app.state.theme =
            Theme::builtin(Variant::Dark, depth).with_shell(crate::shell::Shell::Lens);
        app.act(Action::Redraw);
        let on = app.buffer().clone();
        app.state.theme.dim_unfocused = false;
        app.act(Action::Redraw);
        assert_eq!(&on, app.buffer(), "{depth:?}: nothing is dimmed");
        // The cue that remains: the focused rule is heavy, with its marker.
        let screen = app.screen();
        assert!(screen.contains("━ ▸ Request"), "{screen}");
        assert!(screen.contains("─ Response"), "{screen}");
    }
}

#[test]
fn the_light_theme_dims_too() {
    let mut app = recast(140, 40);
    app.state.theme = Theme::light().with_shell(crate::shell::Shell::Lens);
    app.act(Action::Redraw);
    let theme = app.state.theme;
    assert_eq!(fg_of(&app, "Response"), theme.text_muted);
    assert_eq!(fg_of(&app, "Request"), theme.accent);
}

#[test]
fn styled_snapshot_of_a_focused_and_a_dimmed_pane() {
    let mut app = recast(80, 24);
    insta::assert_snapshot!("k5_recast_dimmed_80x24", app.styled());
    let mut app = recast(140, 40);
    insta::assert_snapshot!("k5_recast_dimmed_140x40", app.styled());
}
