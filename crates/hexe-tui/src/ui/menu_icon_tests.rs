//! Playtest K6 through the whole app: a context menu's icon column, at
//! 80×24 and a wide size, in plain glyphs and switched off.

use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};

use crate::action::Action;
use crate::app::Overlay;
use crate::hit::HitTarget;
use crate::menu::icons::MenuIcon;
use crate::menu::Entry;
use crate::shell::glyphs::Glyphs;
use crate::testkit::App;
use crate::tools::{AppRequest, ToolId};

const REQUEST: &str = "GET /a?x=1 HTTP/1.1\r\nHost: a.test\r\n\r\n";

/// Recast's request editor with its context menu open.
fn menu(w: u16, h: u16) -> App {
    let mut app = App::sized(w, h);
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(REQUEST.as_bytes().to_vec()),
        target: Target::new(Scheme::Https, "a.test", 443),
    });
    app.keys("alt+shift+r");
    assert_eq!(app.active(), ToolId::Recast);
    app.act(Action::ContextMenu);
    assert!(
        matches!(app.state.overlay, Some(Overlay::Menu(_))),
        "{}",
        app.screen()
    );
    app
}

/// The root level's `(label, icon)` rows.
fn rows(app: &App) -> Vec<(String, Option<MenuIcon>)> {
    let Some(Overlay::Menu(m)) = &app.state.overlay else {
        panic!("no menu");
    };
    m.entries()
        .iter()
        .filter_map(|e| match e {
            Entry::Item(i) => Some((i.label.clone(), i.icon)),
            Entry::Submenu(s) => Some((s.label.clone(), s.icon)),
            Entry::Header(_) | Entry::Separator => None,
        })
        .collect()
}

/// Width of the root list's rows.
fn row_width(app: &App) -> u16 {
    app.hits()
        .regions()
        .iter()
        .find(|(_, t)| matches!(t, HitTarget::MenuRow { .. }))
        .map(|(r, _)| r.width)
        .unwrap_or_else(|| panic!("no menu row:\n{}", app.screen()))
}

#[test]
fn the_common_verbs_carry_icons_and_labels_stay_in_one_column() {
    let app = menu(80, 24);
    let rows = rows(&app);
    let icon_of = |label: &str| {
        rows.iter()
            .find(|(l, _)| l.starts_with(label))
            .unwrap_or_else(|| panic!("no row {label:?} in {rows:?}"))
            .1
    };
    assert_eq!(icon_of("Copy"), Some(MenuIcon::Copy));
    assert_eq!(icon_of("Send to Ritual"), Some(MenuIcon::Send));
    assert!(
        rows.iter().any(|(_, i)| i.is_none()),
        "not every row has one"
    );
    // Every label on screen starts in the same column, icon or not.
    let screen = app.screen();
    let col = |label: &str| {
        screen
            .lines()
            .find_map(|l| l.find(label).map(|b| l[..b].chars().count()))
    };
    let cols: std::collections::BTreeSet<usize> = rows.iter().filter_map(|(l, _)| col(l)).collect();
    assert_eq!(cols.len(), 1, "{cols:?}\n{screen}");
    insta::assert_snapshot!("k6_recast_menu_80x24", screen);
    insta::assert_snapshot!("k6_recast_menu_140x40", menu(140, 40).screen());
}

#[test]
fn the_menu_keeps_a_sane_width_at_80x24() {
    let app = menu(80, 24);
    for line in app.screen().lines() {
        assert!(line.chars().count() <= 80);
    }
    assert!(row_width(&app) <= crate::ui::menu::MAX_WIDTH + crate::menu::icons::COLUMN);
}

#[test]
fn plain_glyphs_draw_ascii_icons_and_the_setting_turns_them_off() {
    let mut app = menu(80, 24);
    let copy = MenuIcon::Copy.symbol(Glyphs::Unicode);
    assert!(app.screen().contains(copy));
    app.plain_glyphs();
    let plain = app.screen();
    assert!(!plain.contains(copy), "{plain}");
    insta::assert_snapshot!("k6_recast_menu_plain_80x24", plain);
    // Off: no icon column, the list is two cells narrower.
    let mut app = menu(80, 24);
    let on = row_width(&app);
    app.state.theme_inputs.menu_icons = false;
    app.state.rebuild_theme();
    app.act(Action::Redraw);
    assert!(matches!(app.state.overlay, Some(Overlay::Menu(_))));
    let off = app.screen();
    assert!(!off.contains(copy), "{off}");
    assert_eq!(row_width(&app) + crate::menu::icons::COLUMN, on);
}

#[test]
fn a_row_runs_by_mouse_on_its_icon_cell_and_by_keyboard() {
    let mut app = menu(80, 24);
    let (x, y) = app.find_text("Select all");
    app.click(x.saturating_sub(2), y);
    assert!(app.state.overlay.is_none(), "{}", app.screen());
    let mut app = menu(80, 24);
    app.keys("enter");
    assert!(app.state.overlay.is_none(), "{}", app.screen());
}
