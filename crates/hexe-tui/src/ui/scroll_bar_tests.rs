//! Playtest A3, through the whole app: the scroll bars the overlays and an
//! editor draw, dragged, paged and wheeled with the mouse, at 80×24 and a
//! wide size, in the lens shell.

use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use ratatui::layout::Rect;

use crate::action::Action;
use crate::app::Overlay;
use crate::hit::{HitTarget, ScrollBar, ScrollOwner};
use crate::testkit::App;
use crate::tools::{AppRequest, ToolId};
use crate::ui::kit::scrollbar;

/// The first scroll bar on screen whose owner satisfies `want`.
fn bar_of(app: &App, want: impl Fn(&ScrollOwner) -> bool) -> Option<(Rect, ScrollBar)> {
    app.hits()
        .regions()
        .iter()
        .rev()
        .find_map(|(r, t)| match t {
            HitTarget::ScrollBar(b) if want(&b.owner) => Some((*r, **b)),
            _ => None,
        })
}

fn overlay_bar(app: &App) -> (Rect, ScrollBar) {
    match bar_of(app, |o| matches!(o, ScrollOwner::Overlay { .. })) {
        Some(b) => b,
        None => panic!("no overlay scroll bar:\n{}", app.screen()),
    }
}

fn pane_bar(app: &App) -> (Rect, ScrollBar) {
    match bar_of(app, |o| matches!(o, ScrollOwner::Pane { .. })) {
        Some(b) => b,
        None => panic!("no pane scroll bar:\n{}", app.screen()),
    }
}

/// The thumb's first cell on screen.
fn thumb_cell(track: Rect, bar: &ScrollBar) -> (u16, u16) {
    let t = scrollbar::thumb(track.height, bar.total, bar.view, bar.offset)
        .unwrap_or_else(|| panic!("no thumb for {bar:?}"));
    (track.x, track.y + t.pos)
}

fn help(w: u16, h: u16) -> App {
    let mut app = App::sized(w, h);
    app.act(Action::Help);
    assert!(matches!(app.state.overlay, Some(Overlay::Help(_))));
    app
}

#[test]
fn help_shows_a_scroll_bar_on_its_frame_at_80x24_and_wide() {
    let app = help(80, 24);
    let (track, bar) = overlay_bar(&app);
    assert!(bar.total > bar.view, "{bar:?}");
    assert_eq!(bar.offset, 0);
    assert_eq!(track.width, 1);
    insta::assert_snapshot!("a3_help_bar_80x24", app.screen());
    let app = help(140, 40);
    overlay_bar(&app);
    insta::assert_snapshot!("a3_help_bar_140x40", app.screen());
}

#[test]
fn dragging_the_thumb_scrolls_and_keeps_following_off_the_bar() {
    let mut app = help(80, 24);
    let (track, bar) = overlay_bar(&app);
    let from = thumb_cell(track, &bar);
    // Left off the bar first (over the body, then the backdrop), then down
    // past the bottom of the track: the drag is the bar's until release.
    app.drag(from, (1, track.bottom() + 1));
    assert!(
        matches!(app.state.overlay, Some(Overlay::Help(_))),
        "a drag over the backdrop closes nothing"
    );
    let (_, after) = overlay_bar(&app);
    assert_eq!(after.offset, after.total - after.view, "at the end");
    assert!(!app.state.scroll_bars.dragging(), "released");
    // And back up to the top, from the thumb's new place.
    let (track, bar) = overlay_bar(&app);
    app.drag(thumb_cell(track, &bar), (track.x, 0));
    assert_eq!(overlay_bar(&app).1.offset, 0);
}

#[test]
fn a_drag_keeps_its_grab_offset() {
    let mut app = help(80, 24);
    let (track, bar) = overlay_bar(&app);
    let t = scrollbar::thumb(track.height, bar.total, bar.view, bar.offset)
        .unwrap_or_else(|| panic!("no thumb"));
    if t.len < 2 {
        return;
    }
    // Grabbed at its last cell and moved one row: the thumb moves one row,
    // it does not jump so that its top is under the pointer.
    let grab = (track.x, track.y + t.len - 1);
    app.press(grab.0, grab.1);
    app.raw_event(crossterm::event::Event::Mouse(
        crossterm::event::MouseEvent {
            kind: crossterm::event::MouseEventKind::Drag(crossterm::event::MouseButton::Left),
            column: grab.0,
            row: grab.1 + 1,
            modifiers: crossterm::event::KeyModifiers::NONE,
        },
    ));
    let (track, now) = overlay_bar(&app);
    let moved = scrollbar::thumb(track.height, now.total, now.view, now.offset)
        .unwrap_or_else(|| panic!("no thumb"));
    assert_eq!(moved.pos, 1, "{now:?}");
    app.release(grab.0, grab.1 + 1);
}

/// A drag of the help's thumb pressed and not released yet.
fn held_help() -> (App, (u16, u16)) {
    let mut app = help(80, 24);
    let (track, bar) = overlay_bar(&app);
    let grab = thumb_cell(track, &bar);
    app.press(grab.0, grab.1);
    assert!(app.state.scroll_bars.dragging(), "held");
    (app, grab)
}

fn drag_event(app: &mut App, x: u16, y: u16) {
    app.raw_event(crossterm::event::Event::Mouse(
        crossterm::event::MouseEvent {
            kind: crossterm::event::MouseEventKind::Drag(crossterm::event::MouseButton::Left),
            column: x,
            row: y,
            modifiers: crossterm::event::KeyModifiers::NONE,
        },
    ));
}

/// Playtest A3 (QA): a resize, the window losing focus and the scrolled
/// overlay closing all let go of a held bar; a drag event after that
/// moves nothing.
#[test]
fn a_held_bar_lets_go_on_resize_focus_loss_and_close() {
    // Resize.
    let (mut app, grab) = held_help();
    app.resize(100, 30);
    assert!(!app.state.scroll_bars.dragging(), "a resize lets go");
    let before = overlay_bar(&app).1.offset;
    drag_event(&mut app, grab.0, grab.1 + 6);
    assert_eq!(overlay_bar(&app).1.offset, before, "nothing moved");
    // Focus loss.
    let (mut app, grab) = held_help();
    app.act(Action::FocusChanged(false));
    assert!(!app.state.scroll_bars.dragging(), "losing focus lets go");
    let before = overlay_bar(&app).1.offset;
    drag_event(&mut app, grab.0, grab.1 + 6);
    assert_eq!(overlay_bar(&app).1.offset, before, "nothing moved");
    // The overlay closes mid-drag.
    let (mut app, grab) = held_help();
    app.act(Action::Cancel);
    app.settle();
    assert!(app.state.overlay.is_none(), "{}", app.screen());
    assert!(!app.state.scroll_bars.dragging(), "its bar is gone: let go");
    drag_event(&mut app, grab.0, grab.1 + 6);
    app.release(grab.0, grab.1 + 6);
    assert!(app.state.overlay.is_none());
}

#[test]
fn a_press_on_the_track_pages_toward_it_and_the_wheel_still_scrolls() {
    let mut app = help(80, 24);
    let (track, bar) = overlay_bar(&app);
    app.click(track.x, track.bottom() - 1);
    let (_, paged) = overlay_bar(&app);
    assert_eq!(paged.offset, bar.view, "one page down");
    app.click(track.x, track.y);
    assert_eq!(overlay_bar(&app).1.offset, 0, "one page up");
    // The wheel over the bar scrolls the overlay it lies on.
    app.wheel(track.x, track.y + 2, 1);
    assert!(overlay_bar(&app).1.offset > 0);
    assert!(matches!(app.state.overlay, Some(Overlay::Help(_))));
}

#[test]
fn the_palette_results_have_a_bar_that_moves_the_list() {
    let mut app = App::sized(80, 24);
    app.act(Action::CommandPalette);
    let (track, bar) = overlay_bar(&app);
    assert!(bar.total > bar.view);
    insta::assert_snapshot!("a3_palette_bar_80x24", app.screen());
    app.drag(thumb_cell(track, &bar), (track.x, track.bottom() + 3));
    let (_, end) = overlay_bar(&app);
    assert_eq!(end.offset, end.total - end.view, "the last page");
    assert!(
        matches!(app.state.overlay, Some(Overlay::Palette(_))),
        "the release ran no row"
    );
}

/// A request of `lines` header lines.
fn long_request(lines: usize) -> Vec<u8> {
    let mut s = String::from("GET /a HTTP/1.1\r\nHost: a.test\r\n");
    for i in 0..lines {
        s.push_str(&format!("X-Row-{i}: value {i}\r\n"));
    }
    s.push_str("\r\n");
    s.into_bytes()
}

fn recast(w: u16, h: u16, lines: usize) -> App {
    let mut app = App::sized(w, h);
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(long_request(lines)),
        target: Target::new(Scheme::Https, "a.test", 443),
    });
    app.keys("alt+shift+r");
    assert_eq!(app.active(), ToolId::Recast);
    app
}

#[test]
fn an_editor_shows_a_bar_in_its_own_column_and_a_drag_scrolls_it() {
    let mut app = recast(80, 24, 200);
    let (track, bar) = pane_bar(&app);
    assert_eq!(bar.offset, 0);
    assert!(app.screen().contains("X-Row-0:"));
    insta::assert_snapshot!("a3_editor_bar_80x24", app.screen());
    // To the end, leaving the column on the way.
    app.drag(
        thumb_cell(track, &bar),
        (track.x.saturating_sub(20), track.bottom() + 2),
    );
    let screen = app.screen();
    assert!(screen.contains("X-Row-199:"), "{screen}");
    assert!(!screen.contains("X-Row-0:"), "{screen}");
    // No text was selected by the drag.
    let sel = app
        .state
        .active_tool()
        .and_then(|t| t.focused_editor())
        .and_then(|f| f.editor.selection());
    assert_eq!(sel, None);
    // A press on the track above the thumb pages back.
    let (track, bar) = pane_bar(&app);
    app.click(track.x, track.y);
    let (_, paged) = pane_bar(&app);
    assert!(paged.offset < bar.offset, "{paged:?} {bar:?}");
}

#[test]
fn an_editor_whose_text_fits_keeps_its_whole_width_and_has_no_bar() {
    let app = recast(140, 40, 3);
    assert!(bar_of(&app, |o| matches!(o, ScrollOwner::Pane { .. })).is_none());
    let app = recast(140, 40, 300);
    pane_bar(&app);
    insta::assert_snapshot!("a3_editor_bar_140x40", app.screen());
}

#[test]
fn a_hundred_thousand_lines_drag_in_one_step() {
    let mut app = recast(80, 24, 100_000);
    let (track, bar) = pane_bar(&app);
    assert!(bar.total > 100_000);
    let draws = app.draws();
    app.drag(thumb_cell(track, &bar), (track.x, track.bottom() + 1));
    assert!(app.screen().contains("X-Row-99999:"), "{}", app.screen());
    // One frame per mouse event at most: no stepping through the rows.
    assert!(app.draws() - draws <= 3 * usize::from(track.height) + 8);
}

/// QA-2956: a wrapped editor's bar is measured in estimated rows, so the
/// thumb keeps one length from a page of short header lines to a page of
/// long wrapped body lines, moves one way only, and its end is the end.
#[test]
fn a_wrapped_editor_thumb_keeps_its_length_over_dense_and_sparse_pages() {
    let mut s = String::from("POST /a HTTP/1.1\r\nHost: a.test\r\n");
    for i in 0..60 {
        s.push_str(&format!("X-{i}: v\r\n"));
    }
    s.push_str("\r\n");
    for i in 0..40 {
        s.push_str(&format!("line-{i}-{}\n", "y".repeat(300)));
    }
    let mut app = App::sized(80, 24);
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(s.into_bytes()),
        target: Target::new(Scheme::Https, "a.test", 443),
    });
    app.keys("alt+shift+r");
    assert!(app
        .state
        .active_tool()
        .and_then(|t| t.focused_editor())
        .is_some_and(|f| f.editor.options().wrap));
    let (track, bar) = pane_bar(&app);
    let thumb = |track: Rect, bar: &ScrollBar| {
        scrollbar::thumb(track.height, bar.total, bar.view, bar.offset)
            .unwrap_or_else(|| panic!("no thumb for {bar:?}"))
    };
    let first = thumb(track, &bar);
    let mut last_offset = bar.offset;
    for _ in 0..12 {
        app.wheel(track.x.saturating_sub(5), track.y + 2, 3);
        let (track, bar) = pane_bar(&app);
        let t = thumb(track, &bar);
        assert_eq!(t.len, first.len, "the thumb keeps its length: {bar:?}");
        assert!(bar.offset >= last_offset, "{bar:?} after {last_offset}");
        last_offset = bar.offset;
    }
    // Dragged to the end: the last body line is on screen.
    let (track, bar) = pane_bar(&app);
    app.drag(thumb_cell(track, &bar), (track.x, track.bottom() + 2));
    assert!(app.screen().contains("line-39-"), "{}", app.screen());
    let (track, bar) = pane_bar(&app);
    let t = thumb(track, &bar);
    assert_eq!(t.pos + t.len, track.height, "{bar:?}");
}

/// Playtest A3 "everywhere": a quick menu taller than the screen (the
/// Space menu, the navigation and mode menus at the smallest size) has a
/// bar; as it shows the lines that end at its selection, a drag moves the
/// selection, runs no row and keeps the menu open.
#[test]
fn a_quick_menu_taller_than_the_screen_has_a_bar_that_moves_its_selection() {
    use crate::shell::quick_menu::ShellCmd;
    let mut seen = 0;
    for cmd in [ShellCmd::SpaceMenu, ShellCmd::GoMenu, ShellCmd::ModeMenu] {
        let mut app = App::sized(60, 16);
        app.act(Action::Shell(cmd));
        assert!(
            matches!(app.state.overlay, Some(Overlay::Quick(_))),
            "{cmd:?}"
        );
        let Some((track, bar)) = bar_of(&app, |o| matches!(o, ScrollOwner::Overlay { .. })) else {
            continue;
        };
        seen += 1;
        if seen == 1 {
            insta::assert_snapshot!("a3_quick_menu_bar_60x16", app.screen());
        }
        app.drag(thumb_cell(track, &bar), (track.x, 15));
        assert!(
            matches!(app.state.overlay, Some(Overlay::Quick(_))),
            "{cmd:?}: the release ran no row\n{}",
            app.screen()
        );
        let (_, end) = overlay_bar(&app);
        assert!(end.offset > bar.offset, "{cmd:?}: {bar:?} -> {end:?}");
        assert!(end.offset + end.view + 2 >= end.total, "{cmd:?}: {end:?}");
        let (track, end) = overlay_bar(&app);
        app.drag(thumb_cell(track, &end), (track.x, 0));
        assert_eq!(overlay_bar(&app).1.offset, 0, "{cmd:?}");
    }
    assert!(seen > 0, "no quick menu scrolls at 60x16");
}
