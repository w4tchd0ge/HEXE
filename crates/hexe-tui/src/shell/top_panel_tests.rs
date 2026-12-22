//! The top bar's panel through the whole UI, at each of its heights: what
//! is where, what answers the pointer, `[ui.bars]`, the graphs' air, the
//! menus and dialogs below it, and the separation in every colour depth.

use hexe_core::tree::{BarEdge, SlotPos};

use super::*;
use crate::action::Action;
use crate::app::Overlay;
use crate::hit::HitTarget;
use crate::shell::bars::{self, BarLayout, BarsConfig};
use crate::shell::quick_menu::ShellCmd;
use crate::testkit::App;
use crate::theme::{palette::PaletteId, Depth};

/// A screen of each panel height, with the height.
const SIZES: [((u16, u16), u16); 4] = [
    ((173, 53), 3),
    ((120, 40), 3),
    ((100, 30), 2),
    ((80, 24), 1),
];

fn app(w: u16, h: u16) -> App {
    let mut app = App::sized(w, h);
    app.lens();
    app
}

fn redraw(app: &mut App) {
    app.state.dirty = true;
    app.settle();
}

fn line(app: &App, y: u16) -> String {
    let screen = app.screen();
    screen
        .lines()
        .nth(usize::from(y))
        .unwrap_or_default()
        .to_owned()
}

/// The rect and target of the frame's button running `action` on the bar.
fn entry(app: &App, action: &Action) -> Rect {
    let row = rows(app.state.screen.expect("drawn").height);
    app.hits()
        .lowered()
        .find(|(r, t)| r.y < row && matches!(t, HitTarget::Button(a) if a.as_ref() == action))
        .map(|(r, _)| r)
        .expect("on the bar")
}

/// The box of the overlay on top.
fn overlay_box(app: &App) -> Option<Rect> {
    let mut all = app.hits().regions().iter().rev();
    all.find_map(|(r, t)| (*t == HitTarget::Overlay).then_some(*r))
}

fn findings() -> Action {
    Action::Shell(ShellCmd::FindingsMenu)
}

/// The rows at each size, and the view starts right below. The content
/// keeps at least as many rows as an 80x24 screen has.
#[test]
fn the_panel_takes_one_to_three_rows() {
    for ((w, h), want) in SIZES {
        let app = app(w, h);
        assert_eq!(rows(h), want, "{h}");
        assert_eq!(app.state.context_row(), want);
        assert_eq!(of(app.hits()), Some(Rect::new(0, 0, w, want)));
        let entries = line(&app, u16::from(want == 3));
        assert!(entries.contains("intercept off"), "{w}x{h}: {entries}");
        if want == 3 {
            assert_eq!(line(&app, 0), "▄".repeat(usize::from(w)));
        }
        if want > 1 {
            assert_eq!(line(&app, want - 1), "▀".repeat(usize::from(w)));
        }
        let first = line(&app, want);
        assert!(!first.contains('▀') && !first.trim().is_empty(), "{first}");
    }
    for h in crate::ui::MIN_HEIGHT..200 {
        assert!(h < 24 || h - rows(h) >= 23, "{h}: too little left");
        assert!(rows(h) <= rows(h + 1), "{h}");
    }
}

/// A press on any row of the panel over an entry runs it, and nothing
/// outside the entries does anything.
#[test]
fn every_row_of_the_panel_answers_a_click() {
    for ((w, h), n) in SIZES {
        for y in 0..n {
            let mut app = app(w, h);
            let r = entry(&app, &Action::ToggleIntercept);
            assert_eq!((r.y, r.height), (0, n));
            app.click(r.x + 1, y);
            assert!(app.state.proxy.intercept, "{w}x{h}, row {y}");
            app.click(r.right(), y);
            assert!(app.state.proxy.intercept, "{w}x{h}, row {y}: the gap");
            let r = entry(&app, &findings());
            app.click(r.x + 1, y);
            assert!(
                matches!(app.state.overlay, Some(Overlay::Findings(_))),
                "{w}x{h}, row {y}"
            );
        }
    }
}

/// Hover lights the whole entry on the panel, wherever on it the pointer
/// is, and only that entry.
#[test]
fn hover_lights_the_entry_over_the_panel() {
    for ((w, h), n) in SIZES {
        let mut app = app(w, h);
        let plain = app.buffer().clone();
        let r = entry(&app, &findings());
        let mut first = None;
        for y in 0..n {
            app.hover(r.x + 1, y);
            let lit = app.buffer().clone();
            for p in plain.area.positions() {
                assert_eq!(plain[p] != lit[p], r.contains(p), "{w}x{h}: {p:?}");
            }
            assert_eq!(*first.get_or_insert_with(|| lit.clone()), lit, "row {y}");
        }
    }
    for depth in [Depth::C16, Depth::None] {
        for ((w, h), n) in SIZES {
            let mut app = app(w, h);
            app.state.theme = Theme::builtin(PaletteId::Graphite, depth);
            redraw(&mut app);
            let plain = app.buffer().clone();
            let r = entry(&app, &findings());
            app.hover(r.x + 1, 0);
            let row = entry_row(Rect::new(0, 0, w, n)).y;
            let p = (r.x + 1, row);
            assert_ne!(plain[p], app.buffer()[p], "{depth:?} {w}x{h}");
        }
    }
}

/// `[ui.bars]` moves and hides entries at every height; ids stay.
#[test]
fn configured_slots_hold_at_every_height() {
    let config: BarsConfig = toml::from_str(
        "[top]\nfindings = { slot = \"left\", order = 5 }\nintercept = { slot = \"right\", order = 90 }\nproject = { hide = true }\n",
    )
    .expect("config");
    let mut warnings = Vec::new();
    let layout = BarLayout::from_config(&config, &mut warnings);
    assert!(warnings.is_empty(), "{warnings:?}");
    for ((w, h), n) in SIZES {
        let mut app = app(w, h);
        app.state.project.name = "acme-shop".into();
        let id = bars::entry_id(BarEdge::Top, "findings");
        let node = |app: &App| {
            app.hits()
                .layout()
                .iter()
                .find(|(_, i, _)| *i == id)
                .map(|(r, _, _)| *r)
                .expect("the entry's node")
        };
        assert!(node(&app).x > w / 2, "right by default");
        app.state.bars = layout.clone();
        redraw(&mut app);
        assert_eq!((node(&app).x, node(&app).height), (1, n), "{w}x{h}");
        let row = line(&app, u16::from(n == 3));
        assert!(row.starts_with(" findings 0 │ held 0 "), "{row}");
        assert!(row.trim_end().ends_with("intercept off"), "{row}");
        assert!(!row.contains("acme-shop"), "{row}");
        assert_eq!(SlotPos::parse(BarEdge::Top, "left"), Some(SlotPos::Start));
        // The menu still opens right below the panel, at the entry.
        app.click(2, n - 1);
        let menu = overlay_box(&app).expect("the menu");
        assert_eq!((menu.x, menu.y), (1, n), "{w}x{h}");
    }
}

/// Menus and dialogs leave the panel whole, and a backdrop keeps its band.
#[test]
fn overlays_stay_below_the_panel() {
    for ((w, h), n) in SIZES {
        for action in [findings(), Action::CommandPalette, Action::Help] {
            let mut app = app(w, h);
            let plain = app.buffer().clone();
            app.act(action.clone());
            let r = overlay_box(&app).expect("an overlay");
            assert!(r.y >= n, "{w}x{h} {action:?}: {r:?}");
            for x in 0..w {
                for y in (0..n).filter(|y| *y != u16::from(n == 3)) {
                    assert_eq!(plain[(x, y)], app.buffer()[(x, y)], "{action:?} {x},{y}");
                }
            }
            // A press on the panel closes the overlay or is swallowed; it
            // never reaches the entry below.
            app.click(2, 0);
            assert!(!app.state.proxy.intercept, "{w}x{h} {action:?}");
        }
    }
}

/// The bar is told from the view by more than a colour in every depth and
/// with plain glyphs, and the one-row edge has no gaps.
#[test]
fn the_panel_is_separate_in_every_depth() {
    for ((w, h), n) in SIZES {
        for depth in [Depth::TrueColor, Depth::C256, Depth::C16, Depth::None] {
            for glyphs in [Glyphs::Unicode, Glyphs::Plain] {
                let mut app = app(w, h);
                let mut theme = Theme::builtin(PaletteId::Graphite, depth);
                theme.glyphs = glyphs;
                app.state.theme = theme;
                app.state.stats.shown.traffic = [7; crate::shell::stats_bar::SPARK_CELLS];
                redraw(&mut app);
                let buf = app.buffer();
                for x in 0..w {
                    let cell = &buf[(x, n - 1)];
                    if n == 1 {
                        assert!(
                            cell.modifier.contains(Modifier::UNDERLINED),
                            "{depth:?} {x}"
                        );
                        assert!(!"▁▂▃▄▅▆▇█".contains(cell.symbol()), "covers the line");
                    } else if theme.reverse_states() {
                        assert_eq!(cell.symbol(), glyphs.glyph(Glyph::Rule));
                    } else {
                        assert!(cell.bg == theme.surface_raised || cell.fg == theme.surface_raised);
                    }
                    if !theme.reverse_states() {
                        assert_ne!(buf[(x, n)].bg, theme.surface_raised);
                    }
                }
            }
        }
    }
}

/// The graphs stay inside the panel: a full one leaves air above it (a
/// row, or the top of its cell) and below it.
#[test]
fn the_graphs_have_air_at_every_height() {
    for ((w, h), full) in [((200, 45), '█'), ((200, 32), '▇'), ((200, 24), '⠿')] {
        let mut app = app(w, h);
        app.state.stats.shown.traffic = [7; crate::shell::stats_bar::SPARK_CELLS];
        redraw(&mut app);
        let row = line(&app, u16::from(rows(h) == 3));
        assert_eq!(row.matches(full).count(), 20, "{h}: {row}");
    }
}

/// A resize moves everything with the panel in the next frame.
#[test]
fn a_resize_changes_the_panel_height() {
    let mut app = app(120, 40);
    for (h, n) in [(24, 1), (30, 2), (39, 2), (40, 3), (29, 1)] {
        app.resize(120, h);
        assert_eq!(app.state.context_row(), n);
        assert_eq!(of(app.hits()).map(|r| r.height), Some(n));
        assert_eq!(entry(&app, &findings()).height, n);
    }
}
