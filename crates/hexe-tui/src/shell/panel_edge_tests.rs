//! The left panel in the running app: one width in every view, the title
//! that opens the navigation menu, long names, the edge's drag and its
//! button.

use hexe_core::tree::NodeKey;

use super::*;
use crate::app::Overlay;
use crate::config::edit::EditValue;
use crate::testkit::App;
use crate::tools::ToolId;

fn sized(w: u16, h: u16) -> App {
    let mut app = App::sized(w, h);
    app.lens();
    app.settle();
    app
}

/// The panel's width on screen, without its edge.
fn drawn(app: &App) -> Option<u16> {
    app.state.rail.area.map(|r| r.width)
}

fn at(app: &App, boundary: usize) -> (u16, u16) {
    app.find(|t| t.gutter().is_some_and(|(_, b)| b == boundary))
}

fn button(app: &App) -> (u16, u16) {
    let (x, y) = at(app, BUTTON);
    (x, y + 1)
}

fn symbol(app: &App, (x, y): (u16, u16)) -> String {
    app.buffer()[(x, y)].symbol().to_owned()
}

fn node(app: &App, slot: &'static str) -> crate::tree::Node {
    let Some(v) = app.state.window_view() else {
        panic!("no window view")
    };
    let path = [crate::dispatch::root_key(), NodeKey::slot(slot)];
    match v.tree().by_path(&path) {
        Some(n) => n.clone(),
        None => panic!("no {slot}"),
    }
}

/// The view's name on the title row or, without a panel, the view's line.
fn click_title(app: &mut App) {
    let press = crate::shell::context_line::title_press();
    let (x, y) = app.find(|t| *t == press);
    app.click(x, y);
}

/// Every view, on its own page and on the places: the shell's one width.
/// The filled views and the plugin tabs are checked where they are drawn,
/// `testkit::capture`.
#[test]
fn the_panel_is_as_wide_in_every_view() {
    for (w, h, want) in [(100, 30, 25), (160, 45, 36)] {
        for tool in ToolId::ALL {
            let mut app = sized(w, h);
            app.act(Action::SelectTab(tool.tab()));
            app.settle();
            assert_eq!(drawn(&app), Some(want), "{tool:?} at {w}");
            // The places page too.
            app.act(Action::Shell(ShellCmd::RailFocus));
            app.settle();
            assert_eq!(drawn(&app), Some(want), "{tool:?} places at {w}");
        }
    }
}

/// The title names the view and opens the navigation menu: on the panel,
/// and at the start of the view's own line without one. It stands once.
#[test]
fn the_title_opens_the_go_menu_in_every_view() {
    for tool in ToolId::ALL {
        for (w, hidden) in [(120, false), (120, true), (80, false)] {
            let mut app = sized(w, 30);
            app.state.rail.hidden = hidden;
            app.act(Action::SelectTab(tool.tab()));
            app.state.dirty = true;
            app.settle();
            let name = app.state.view_title().0;
            assert!(!name.is_empty(), "{tool:?}");
            assert_eq!(node(&app, "view-title").label.text, name);
            let titles = app
                .screen()
                .lines()
                .filter(|l| l.contains(&format!(" {name} ▾")))
                .count();
            assert_eq!(titles, 1, "{tool:?} {w} {hidden}\n{}", app.screen());
            click_title(&mut app);
            assert!(
                matches!(app.state.overlay, Some(Overlay::Quick(_))),
                "{tool:?} {w} {hidden}\n{}",
                app.screen()
            );
        }
    }
}

/// A name that does not fit ends in one `…`; what stands at the row's end
/// stays, in cells and not in characters.
#[test]
fn long_names_end_in_an_ellipsis() {
    let theme = Theme::default();
    let long = "漢字のとても長い名前 and more";
    for room in 0..40 {
        let title = crate::shell::context_line::title_spans(long, room, &theme);
        let w: usize = title.iter().map(ratatui::text::Span::width).sum();
        // The padding and the mark are the least there is.
        assert!(w <= usize::from(room).max(4), "{room}: {title:?}");
        let row = crate::ui::two_ends(
            vec![" ".into(), long.into(), " tail".into()],
            vec!["128 ".into()],
            room,
            Style::default(),
        );
        let text = row.to_string();
        assert!(text.ends_with("128 "), "{room}: {text:?}");
        if room > 6 {
            assert_eq!(row.width(), usize::from(room), "{text:?}");
            let cut = !text.contains("tail");
            assert_eq!(text.matches('…').count(), usize::from(cut), "{text:?}");
        }
    }
}

/// Pressing the button without moving collapses the panel and brings it
/// back as wide as it was; the button stays at the screen's edge.
#[test]
fn the_button_collapses_and_restores() {
    let mut app = sized(120, 30);
    app.state.rail.width = Some(33);
    app.state.dirty = true;
    app.settle();
    let (x, y) = button(&app);
    assert_eq!((x, symbol(&app, (x, y))), (33, "‹".to_owned()));
    assert_eq!(
        node(&app, "panel-button").label.text,
        "Collapse the left panel"
    );
    app.click(x, y);
    app.settle();
    assert_eq!(drawn(&app), None);
    let shut = button(&app);
    assert_eq!((shut, symbol(&app, shut)), ((0, y), "›".to_owned()));
    assert_eq!(
        node(&app, "panel-button").label.text,
        "Restore the left panel"
    );
    // The same in the next view; then back.
    app.act(Action::SwitchToRecast);
    app.settle();
    assert_eq!(drawn(&app), None);
    app.click(shut.0, shut.1);
    app.settle();
    assert_eq!(drawn(&app), Some(33));
    assert_eq!(app.state.rail.width, Some(33), "the width is untouched");
    // The rest of the edge does not collapse.
    app.click(33, 2);
    assert_eq!(drawn(&app), Some(33));
}

/// The pointer changes the button's colours and not one cell more, with
/// colours and without.
#[test]
fn hover_changes_only_the_button() {
    for color in ["truecolor", "none"] {
        let mut app = sized(120, 30);
        app.state.theme = match color {
            "none" => Theme::builtin(
                crate::theme::palette::PaletteId::Graphite,
                crate::theme::Depth::None,
            ),
            _ => Theme::builtin(
                crate::theme::palette::PaletteId::Graphite,
                crate::theme::Depth::TrueColor,
            ),
        };
        app.state.dirty = true;
        app.settle();
        let (x, y) = button(&app);
        let before = app.buffer().clone();
        app.hover(x, y);
        app.settle();
        let after = app.buffer().clone();
        let changed: Vec<(u16, u16)> = before
            .diff(&after)
            .into_iter()
            .map(|(x, y, _)| (x, y))
            .collect();
        assert_eq!(changed, [(x, y - 1), (x, y), (x, y + 1)], "{color}");
        assert_eq!(symbol(&app, (x, y)), "‹");
        let want = app.state.theme.active_tab();
        assert_eq!(after[(x, y)].bg, want.bg.unwrap_or(before[(x, y)].bg));
        app.hover(x + 5, y);
        app.settle();
        assert!(
            before.diff(app.buffer()).is_empty(),
            "{color}: back at rest"
        );
    }
}

/// The edge drags, from the button too, within its limits; the width holds
/// in the next view.
#[test]
fn dragging_the_edge_resizes_every_view() {
    let mut app = sized(120, 30);
    let (x, y) = button(&app);
    app.drag((x, y), (x + 5, y));
    assert_eq!(drawn(&app), Some(35), "from the button");
    app.drag((35, 2), (32, 2));
    assert_eq!(drawn(&app), Some(32), "from the line");
    for tool in ToolId::ALL {
        app.act(Action::SelectTab(tool.tab()));
        app.state.dirty = true;
        app.settle();
        assert_eq!(drawn(&app), Some(32), "{tool:?}");
    }
    app.drag((32, 2), (0, 2));
    assert_eq!(drawn(&app), Some(levels::RAIL_MIN));
    app.drag((levels::RAIL_MIN, 2), (119, 2));
    assert_eq!(drawn(&app), Some(40), "a third of the screen");
    // There and back again leaves a width alone that is only clamped here.
    app.state.rail.width = Some(55);
    app.drag((40, 2), (40, 5));
    assert_eq!(app.state.rail.width, Some(55));
    app.resize(200, 30);
    app.settle();
    assert_eq!(drawn(&app), Some(55));
    // Pulling the collapsed edge out brings the panel back.
    app.act(Action::Shell(ShellCmd::RailToggle));
    app.settle();
    app.drag((0, 2), (30, 2));
    assert_eq!(drawn(&app), Some(30));
}

/// The palette's actions do what the drag does, and the pane resize keys
/// while the panel has the keys.
#[test]
fn the_width_changes_without_a_mouse() {
    let mut app = sized(120, 30);
    app.act(Action::Shell(ShellCmd::RailWider));
    app.settle();
    assert_eq!(drawn(&app), Some(33));
    app.act(Action::Shell(ShellCmd::RailNarrower));
    app.act(Action::Shell(ShellCmd::RailNarrower));
    app.settle();
    assert_eq!(drawn(&app), Some(27));
    app.act(Action::Shell(ShellCmd::RailWidthReset));
    app.settle();
    assert_eq!((drawn(&app), app.state.rail.width), (Some(30), None));
    app.act(Action::Shell(ShellCmd::RailFocus));
    app.act(Action::PaneGrow);
    app.settle();
    assert_eq!(drawn(&app), Some(33));
}

/// The width is written with the layouts and read at the next start.
#[test]
fn the_width_survives_a_restart() {
    let mut app = sized(120, 30);
    app.drag((30, 2), (34, 2));
    let edit = app.state.rail_layout_edit();
    assert_eq!(
        edit.set,
        [("rail_width".to_owned(), EditValue::Int(34))],
        "written"
    );
    let started = |config: &str| {
        let text = config.to_owned();
        let sources = crate::config::Sources {
            config: Some(text),
            keymap: Some(String::new()),
            theme: None,
        };
        let dir = std::path::Path::new("/nonexistent/hexe-edge-test");
        let config = match crate::config::from_sources(dir, &sources) {
            Ok(c) => c,
            Err(e) => panic!("{e}"),
        };
        let mut app = App::with_state(AppState::from_config(&config), 120, 30);
        app.lens();
        app.settle();
        app
    };
    let app = started("[layout.shell]\nrail_width = 34\n");
    assert_eq!(drawn(&app), Some(34));
    let app = started("[layout.shell]\nrail_width = \"wide\"\n");
    assert_eq!(drawn(&app), Some(30), "a bad value is skipped");
    // Bars laid out for 0.5.0 load without a word.
    let app = started(
        "[ui.bars.top]\nheld = { hide = true }\n[ui.bars.left]\napprentice = { slot = \"top\", order = 1 }\n",
    );
    assert_eq!(drawn(&app), Some(30));
    assert_eq!(app.toast(), "");
}

#[test]
fn panel_snapshots() {
    let mut app = sized(100, 30);
    insta::assert_snapshot!("panel__traffic_100x30", app.screen());
    let (x, y) = button(&app);
    app.hover(x, y);
    app.settle();
    insta::assert_snapshot!("panel__button_hovered", app.styled());
    app.click(x, y);
    app.settle();
    insta::assert_snapshot!("panel__collapsed", app.screen());
}
