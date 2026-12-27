//! Playtest E3: the Traffic layout through the whole app — the brief's
//! 20-row session with #11 selected and loaded, in each layout at 80×24
//! and 160×45 (cell snapshots `e3_<layout>_<size>` and the layout's tree
//! `tree__traffic__<layout>`), the layout actions by key and palette, the
//! list/exchange divider by mouse drag and by Resize panes in every form
//! (the peek included), its minimums and what persists.

use super::peek_u4::app_at;
use super::*;
use crate::action::ViewCmd;
use crate::shell::quick_menu::ShellCmd;
use crate::testkit::assert_screen;
use crate::tools::traffic_layout::{self as tl, Form, TrafficLayout};
use crate::tree::{snapshot, TreeBuilder};

fn proxy(app: &App) -> &dyn ToolView {
    app.state
        .tools
        .get(ToolId::Proxy.index())
        .map(|t| &**t)
        .unwrap_or_else(|| panic!("no proxy"))
}

fn line(app: &App, y: usize) -> String {
    app.screen().lines().nth(y).unwrap_or_default().to_owned()
}

/// The first row whose text starts with `prefix` after `x` cells (a
/// rule's heavy `━` while Resize panes holds it reads as `─`).
fn row_of(app: &App, x: usize, prefix: &str) -> Option<usize> {
    app.screen()
        .lines()
        .enumerate()
        .find(|(_, l)| {
            l.chars()
                .skip(x)
                .map(|c| if c == '━' { '─' } else { c })
                .collect::<String>()
                .starts_with(prefix)
        })
        .map(|(i, _)| i)
}

/// The app over the session in `layout`.
fn at(layout: TrafficLayout, w: u16, h: u16) -> App {
    let mut app = app_at(w, h);
    app.act(layout.action());
    app.settle();
    app
}

fn layout_of(app: &App) -> Option<TrafficLayout> {
    proxy(app).lens_data().and_then(|l| l.traffic_layout())
}

/// The persisted `[layout.proxy] ratio`.
fn ratio(app: &App) -> Vec<u16> {
    proxy(app).resizable().split_persist().1.unwrap_or_default()
}

// ---- the layouts ------------------------------------------------------------------

#[test]
fn side_at_80x24_puts_the_exchange_beside_the_list() {
    let mut app = at(TrafficLayout::Side, 80, 24);
    let screen = app.screen();
    // The list halves (44 + 1 + 36 do not fit in 80): 39 │ 40.
    for y in 2..23 {
        assert_eq!(app.buffer()[(39, y)].symbol(), "│", "row {y}\n{screen}");
    }
    // The line above names the exchange as soon as it is there (it stayed
    // blank until something else drew).
    let named = line(&app, 1);
    assert!(named.contains("│ #11 · 127.0.0.1:9000"), "{screen}");
    // One message fits under the 24 rows (P14).
    assert!(screen.contains("─ Request  Response"), "{screen}");
    assert!(
        !screen.contains("peek"),
        "no peek beside the column\n{screen}"
    );
    insta::assert_snapshot!("e3_side_80x24", screen);
    insta::assert_snapshot!("e3_side_80x24_styled", app.styled());
}

#[test]
fn bottom_at_80x24_puts_the_pair_under_the_list() {
    let mut app = at(TrafficLayout::Bottom, 80, 24);
    let screen = app.screen();
    // 21 body rows: the list 11 (header + 10), the pair 10 (its rule + 9);
    // request 40 │ response 39 under one rule row.
    let rule = row_of(&app, 0, "─ Request").unwrap_or_else(|| panic!("{screen}"));
    assert_eq!(rule, 13, "{screen}");
    assert!(
        line(&app, rule)
            .chars()
            .skip(41)
            .collect::<String>()
            .starts_with("─ Response"),
        "{screen}"
    );
    assert_eq!(app.buffer()[(40, 15)].symbol(), "│", "{screen}");
    assert!(screen.contains("POST /api/v1/cart HTTP/1.1"), "{screen}");
    insta::assert_snapshot!("e3_bottom_80x24", screen);
    insta::assert_snapshot!("e3_bottom_80x24_styled", app.styled());
}

#[test]
fn layouts_at_160x45() {
    let app = at(TrafficLayout::Bottom, 160, 45);
    let screen = app.screen();
    // The rail stays; beside it the list and the pair share 40 rows.
    let rule = row_of(&app, 18, "─ Request").unwrap_or_else(|| panic!("{screen}"));
    assert_eq!(rule, 24, "{screen}");
    insta::assert_snapshot!("e3_bottom_160x45", screen);
    let app = at(TrafficLayout::Side, 160, 45);
    insta::assert_snapshot!("e3_side_160x45", app.screen());
    let app = at(TrafficLayout::Auto, 160, 45);
    insta::assert_snapshot!("e3_auto_160x45", app.screen());
}

#[test]
fn auto_at_80x24_keeps_the_peek() {
    let mut app = at(TrafficLayout::Auto, 80, 24);
    assert!(!app.screen().contains("─ Request"), "{}", app.screen());
    app.act(Action::View(ViewCmd::Peek)).settle();
    insta::assert_snapshot!("e3_auto_peek_80x24", app.screen());
}

/// The palette's `next` walks auto → side → bottom → auto, says so, and
/// with no config folder holds for the session; both Traffic views follow.
#[test]
fn the_layout_actions_switch_both_traffic_views() {
    let mut app = app_at(120, 40);
    assert_eq!(layout_of(&app), Some(TrafficLayout::Auto));
    for want in [
        TrafficLayout::Side,
        TrafficLayout::Bottom,
        TrafficLayout::Auto,
    ] {
        app.act(Action::Shell(ShellCmd::TrafficLayout(None)))
            .settle();
        assert_eq!(layout_of(&app), Some(want));
        let logger = app
            .state
            .tools
            .get(ToolId::Logger.index())
            .and_then(|t| t.lens_data())
            .and_then(|l| l.traffic_layout());
        assert_eq!(logger, Some(want), "Traffic › all follows");
        let toast = app.toast();
        assert!(
            toast.contains(&format!("Traffic: {} · this session", want.label())),
            "{toast}"
        );
    }
    // Every action has a palette title and an id.
    for l in TrafficLayout::ALL {
        let a = l.action();
        assert!(a.id().starts_with("traffic.layout_"), "{}", a.id());
        assert!(a.title().starts_with("Traffic layout: "), "{}", a.title());
    }
    let next = Action::Shell(ShellCmd::TrafficLayout(None));
    assert_eq!(next.id(), "traffic.layout_next");
    assert!(Action::all().contains(&next));
}

/// Leaving the pair for the peek while the response had focus puts focus
/// on the list (the peek never takes it).
#[test]
fn leaving_a_focused_pair_for_the_peek_focuses_the_list() {
    let mut app = at(TrafficLayout::Bottom, 80, 24);
    app.act(Action::View(ViewCmd::Peek)).settle();
    assert_ne!(proxy(&app).panes().focus(), HISTORY, "v focuses the pair");
    app.act(TrafficLayout::Auto.action()).settle();
    assert_eq!(proxy(&app).panes().focus(), HISTORY);
    assert!(!app.screen().contains("─ Request"), "{}", app.screen());
}

// ---- the divider -----------------------------------------------------------------

/// The pair's top rule is the divider: a drag down grows the list, clamped
/// to the pair's 4 rows; the share is the fourth number of the ratio.
#[test]
fn the_pairs_rule_drags_and_persists() {
    let mut app = at(TrafficLayout::Bottom, 80, 24);
    // A fill cell of the request rule (after `─ Request · 275 B `).
    let x = 12;
    assert_eq!(app.buffer()[(x, 13)].symbol(), "─", "{}", app.screen());
    app.drag((x, 13), (x, 16)).settle();
    let screen = app.screen();
    assert_eq!(row_of(&app, 0, "─ Request"), Some(16), "{screen}");
    let r = ratio(&app);
    assert_eq!(r.len(), 4, "{r:?}");
    assert_eq!(r[2], 0, "the column ratio stays default");
    assert_eq!(tl::list_rows(21, Form::Bottom, Some(r[3])), Some(14));
    // Past the bottom: the pair keeps its rule and 3 rows.
    app.drag((x, 16), (x, 23)).settle();
    assert_eq!(row_of(&app, 0, "─ Request"), Some(19), "{}", app.screen());
    // Up past the top: the list keeps its header and 4 rows.
    app.drag((x, 19), (x, 1)).settle();
    assert_eq!(row_of(&app, 0, "─ Request"), Some(7), "{}", app.screen());
    // The persisted share comes back.
    let saved = ratio(&app);
    let mut fresh = at(TrafficLayout::Bottom, 80, 24);
    let p = fresh.state.tools.view_mut(ToolId::Proxy.tab());
    if let Some(t) = p {
        t.resizable_mut().apply_split(None, Some(&saved));
    }
    fresh.state.dirty = true;
    fresh.settle();
    assert_eq!(
        row_of(&fresh, 0, "─ Request"),
        Some(7),
        "{}",
        fresh.screen()
    );
}

/// The peek is resizable: its rule drags, the view switch on it still
/// clicks.
#[test]
fn the_peek_rule_drags() {
    let mut app = at(TrafficLayout::Auto, 80, 24);
    app.act(Action::View(ViewCmd::Peek)).settle();
    let screen = app.screen();
    let rule = row_of(&app, 0, "─ #11").unwrap_or_else(|| panic!("{screen}"));
    assert_eq!(rule, 11, "{screen}");
    // A fill cell between the header and the meta.
    let x = 25;
    assert_eq!(app.buffer()[(x, rule as u16)].symbol(), "─", "{screen}");
    app.drag((x, 11), (x, 8)).settle();
    assert_eq!(row_of(&app, 0, "─ #11"), Some(8), "{}", app.screen());
    assert_eq!(ratio(&app).len(), 4);
    // `raw` on the rule is still a button, not the divider.
    let rule_line: Vec<char> = line(&app, app.below_bar(8)).chars().collect();
    let raw = (0..rule_line.len().saturating_sub(5))
        .find(|&i| rule_line[i..i + 5].iter().collect::<String>() == " raw ")
        .unwrap_or_else(|| panic!("{}", app.screen()));
    let col = u16::try_from(raw + 2).unwrap_or(0);
    assert!(
        matches!(app.hits().hit(col, 8), Some(HitTarget::Button(_))),
        "{:?}",
        app.hits().hit(col, 8)
    );
    app.click(col, 8).settle();
    assert_eq!(row_of(&app, 0, "─ #11"), Some(8), "a click is no drag");
}

/// Keyboard: Resize panes moves the divider of every form (the pair's
/// rows, the peek's rows, the column's cells) and `0` resets it; `Shift+F11`
/// grows the focused side.
#[test]
fn resize_panes_moves_every_divider() {
    // The pair.
    let mut app = at(TrafficLayout::Bottom, 80, 24);
    app.act(Action::Shell(ShellCmd::ResizePanes)).settle();
    app.act(Action::Shell(ShellCmd::ResizeMove {
        dx: 0,
        dy: 1,
        far: false,
    }))
    .settle();
    assert_eq!(row_of(&app, 0, "─ Request"), Some(15), "{}", app.screen());
    assert!(line(&app, 23).contains("Resize panes"), "{}", app.screen());
    // The pair's rule moves up and down: the hint says so (a trimmed
    // rule's first run is one cell, which read as a column).
    assert!(line(&app, 23).contains("↑↓ move"), "{}", line(&app, 23));
    app.act(Action::Shell(ShellCmd::ResizeReset)).settle();
    assert_eq!(row_of(&app, 0, "─ Request"), Some(13), "{}", app.screen());
    app.act(Action::Cancel).settle();
    // Shift+F11 from the list grows it by the step.
    app.act(Action::PaneGrow).settle();
    let grown = row_of(&app, 0, "─ Request").unwrap_or(0);
    assert!(grown > 13, "{}", app.screen());
    // The peek.
    let mut app = at(TrafficLayout::Auto, 80, 24);
    app.act(Action::View(ViewCmd::Peek)).settle();
    app.act(Action::Shell(ShellCmd::ResizePanes)).settle();
    app.act(Action::Shell(ShellCmd::ResizeMove {
        dx: 0,
        dy: -1,
        far: true,
    }))
    .settle();
    // Eight rows up from 10 stops at the list's 5 (header + 4).
    assert_eq!(row_of(&app, 0, "─ #11"), Some(7), "{}", app.screen());
    assert!(line(&app, 23).contains("↑↓ move"), "{}", line(&app, 23));
    // The column (side at 80: the list halves, then moves by 2).
    let mut app = at(TrafficLayout::Side, 80, 24);
    app.act(Action::Shell(ShellCmd::ResizePanes)).settle();
    app.act(Action::Shell(ShellCmd::ResizeMove {
        dx: 1,
        dy: 0,
        far: false,
    }))
    .settle();
    assert_eq!(app.buffer()[(41, 10)].symbol(), "┃", "{}", app.screen());
}

/// The auto layout with the peek closed has no divider between panes; what
/// Resize panes moves there are the headings' edges (P-DE-14).
#[test]
fn the_list_alone_has_no_divider() {
    let mut app = at(TrafficLayout::Auto, 80, 24);
    app.act(Action::Shell(ShellCmd::ResizePanes)).settle();
    assert!(!app.state.gutters.is_empty());
    assert!(
        app.state
            .gutters
            .iter()
            .all(|(b, _)| *b >= crate::tools::COLUMN_BOUNDARY),
        "{:?}",
        app.state.gutters
    );
    assert!(
        matches!(app.state.mode, Some(crate::shell::quick_menu::ShellMode::Resize { boundary, .. })
            if boundary >= crate::tools::COLUMN_BOUNDARY),
        "{:?}",
        app.state.mode
    );
}

// ---- the tree ----------------------------------------------------------------------

/// The layout's tree per layout: the value names the layout (and auto's
/// form), the divider its share, every action resolves and none is an
/// agent's.
#[test]
fn tree_per_layout() {
    use hexe_core::tree::{AgentExposure, Origin};
    for (name, layout, w, peek) in [
        ("auto-peek", TrafficLayout::Auto, 80, true),
        ("auto-side", TrafficLayout::Auto, 120, false),
        ("side", TrafficLayout::Side, 80, false),
        ("bottom", TrafficLayout::Bottom, 80, false),
    ] {
        let all = super::peek_u4::rows_11();
        let (_, mut p) = super::lens_u3::proxy_over(&all, 10, true);
        p.traffic.layout = layout;
        p.traffic.peek.open = peek;
        let level = crate::shell::levels::Level::of(w);
        p.traffic.level = level;
        let r = p.lens_rects_at(Rect::new(0, 1, w, 22), level, false);
        let b = tl::build(
            &p.traffic,
            Some(&r),
            &tl::TreeCx {
                view: "proxy",
                context: crate::keymap::Context::Proxy,
                list_focused: true,
                exchange_focused: false,
                level: None,
                page: false,
            },
        );
        let t = TreeBuilder::new().build(b.spec.clone());
        assert_eq!(t.problems(), [], "{name}");
        for n in t.nodes() {
            assert_eq!(n.label.origin, Origin::Hexe);
            for a in &n.actions {
                assert!(
                    b.resolve(n.id, a.name.as_str()).is_some(),
                    "{name}: {}",
                    a.name
                );
                assert_eq!(a.agent, AgentExposure::Never, "{name}: {}", a.name);
            }
        }
        insta::assert_snapshot!(format!("tree__traffic__{name}"), snapshot(&t));
    }
}

/// The renderer places the layout's nodes in the layout map: the divider
/// on the drawn gutter.
#[test]
fn the_layout_map_places_the_divider() {
    let app = at(TrafficLayout::Bottom, 80, 24);
    let parts: Vec<_> = app
        .hits()
        .layout()
        .iter()
        .filter(|(_, _, p)| *p == crate::ui::roles::Part::Divider)
        .map(|(r, _, _)| *r)
        .collect();
    assert!(
        parts.iter().any(|r| r.y == 13 && r.height == 1),
        "{parts:?}"
    );
}

// ---- config ------------------------------------------------------------------------

#[test]
fn the_config_key_is_read_and_checked() {
    let load = |text: &str| match crate::config::from_sources(
        std::path::Path::new("/nonexistent/hexe-test"),
        &crate::config::Sources {
            config: Some(text.to_owned()),
            keymap: None,
            theme: None,
        },
    ) {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    };
    let c = load("[ui]\ntraffic_layout = \"bottom\"\n");
    assert_eq!(c.settings.ui.traffic_layout(), TrafficLayout::Bottom);
    assert!(c.warnings.is_empty(), "{:?}", c.warnings);
    let c = load("[ui]\ntraffic_layout = \"stacked\"\n");
    assert_eq!(c.settings.ui.traffic_layout(), TrafficLayout::Auto);
    assert!(
        c.warnings.iter().any(|w| w
            .message
            .starts_with("[ui] traffic_layout `stacked` is not")),
        "{:?}",
        c.warnings
    );
    let c = load("");
    assert_eq!(c.settings.ui.traffic_layout(), TrafficLayout::Auto);
}

// ---- one message at a time (PT042-A P14) ------------------------------------------

/// The exchange column of a low terminal shows one message. With the keys
/// in the list the switch changes it and the list keeps them, so the
/// arrows walk the responses; a click takes the focus there.
#[test]
fn a_low_exchange_column_shows_one_message_with_a_switch() {
    use crate::action::MessageCmd;
    let mut app = at(TrafficLayout::Auto, 120, 24);
    let screen = app.screen();
    assert!(screen.contains("Request  Response"), "{screen}");
    assert_screen!(app, "e3_one_request");
    let focus = |app: &App| proxy(app).panes().focus();
    let first = focus(&app);
    app.act(Action::Message(MessageCmd::Switch)).settle();
    assert_eq!(focus(&app), first, "the list keeps the keys");
    assert_screen!(app, "e3_one_response");
    let (x, y) = app.find_text("Request  Response");
    app.click(x, y).settle();
    assert_eq!(focus(&app), REQUEST);
    app.keys("tab").settle();
    assert_eq!(focus(&app), RESPONSE);
    // Room for both: no switch.
    app.resize(120, 45).settle();
    assert!(!app.screen().contains("Request  Response"));
}

/// The opened exchange follows the same rule under 80 columns.
#[test]
fn an_opened_exchange_shows_one_message_where_two_do_not_fit() {
    let mut app = at(TrafficLayout::Auto, 78, 24);
    app.keys("enter").settle();
    assert!(
        app.screen().contains("Request  Response"),
        "{}",
        app.screen()
    );
    app.keys("tab").settle();
    assert_eq!(proxy(&app).panes().focus(), RESPONSE);
    assert!(app.screen().contains("Request  Response"));
}

/// Beside Traffic's page the pair stands under the list from 100 to 149
/// columns, side by side: both messages have the full height, so no switch
/// however low the terminal is. Stacked by hand they share it, and a low
/// one shows a message at a time.
#[test]
fn the_pair_beside_the_page_shows_one_message_only_when_stacked() {
    for (w, h) in [(100, 24), (149, 24), (100, 45), (149, 70)] {
        let mut app = at(TrafficLayout::Auto, w, h);
        app.act(Action::History(HistoryAction::Page)).settle();
        app.keys("esc").settle();
        let screen = app.screen();
        assert!(screen.contains("← Places"), "{w}x{h}\n{screen}");
        assert!(!screen.contains("Request  Response"), "{w}x{h}\n{screen}");
        assert!(
            screen
                .lines()
                .any(|l| l.contains("─ Request") && l.contains("─ Response")),
            "{w}x{h}\n{screen}"
        );
        app.keys("tab").settle();
        app.act(Action::SplitToggle).settle();
        let screen = app.screen();
        assert_eq!(
            screen.contains("Request  Response"),
            h < 70,
            "{w}x{h} stacked\n{screen}"
        );
    }
}
