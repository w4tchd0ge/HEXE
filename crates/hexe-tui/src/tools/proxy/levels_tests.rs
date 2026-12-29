//! U5: width levels, the exchange column, the `Enter`/`Esc` ladder and the
//! rail through the whole app — the brief's 20-row session with #11 `POST
//! /api/v1/cart` selected and loaded, at mock 1 (160×45), mock 2 (120×40),
//! mocks 5/6 (opened exchange), the 100/149/150 boundaries, 200×60 and the
//! 60×16 minimum; keyboard, mouse, colour depths, budgets.

use super::peek_u4::app_at;
use super::*;
use crate::shell::levels::{Level, LIST_MIN};
use crate::shell::quick_menu::ShellCmd;
use crate::theme::Depth;
use ratatui::layout::Rect;

/// The app over the 20-row session, the proxy listening on 127.0.0.1:8080
/// in a temporary project (mock 1's rail).
fn u5(w: u16, h: u16) -> App {
    let mut app = app_at(w, h);
    app.state.project.name = "temporary".into();
    app.state.proxy.listener = "127.0.0.1:8080".into();
    app.state.proxy.run = crate::app::ProxyRun::Running;
    app.state.dirty = true;
    app.settle();
    app
}

fn line(app: &App, y: usize) -> String {
    app.screen().lines().nth(y).unwrap_or_default().to_owned()
}

/// The cells of row `y` from `x`, `n` wide.
fn cells(app: &App, x: u16, y: u16, n: u16) -> String {
    (x..x + n)
        .map(|c| app.buffer()[(c, y)].symbol().to_owned())
        .collect()
}

/// The columns drawing `│` on every one of rows `1..h-1` (row 0 is the
/// stats bar).
fn separators(app: &App) -> Vec<u16> {
    let (w, h) = app.size();
    (0..w)
        .filter(|&x| {
            // The button in the middle of the left panel's edge (L10).
            let edge = x + 1 == app.state.panel_cols(w);
            let middle = (app.state.context_row() + h - 1) / 2;
            (app.state.context_row()..h - 1)
                .all(|y| app.buffer()[(x, y)].symbol() == "│" || (edge && y.abs_diff(middle) <= 2))
        })
        .collect()
}

/// [`separators`], the active gutter of Resize panes (`┃`) included.
fn gutters(app: &App) -> Vec<u16> {
    let (w, h) = app.size();
    (0..w)
        // The left panel's edge has its own tests.
        .filter(|&x| x >= app.state.panel_cols(w))
        .filter(|&x| {
            (app.state.context_row()..h - 1)
                .all(|y| matches!(app.buffer()[(x, y)].symbol(), "│" | "┃"))
        })
        .collect()
}

fn proxy(app: &App) -> &dyn ToolView {
    app.state
        .tools
        .get(ToolId::Proxy.index())
        .map(|t| &**t)
        .unwrap_or_else(|| panic!("no proxy"))
}

fn focus(app: &App) -> usize {
    proxy(app).panes().focus()
}

/// Row `y` of the left panel ([`App::panel_rows`]).
fn panel_row(app: &App, y: u16) -> String {
    app.panel_rows()
        .get(usize::from(y))
        .cloned()
        .unwrap_or_default()
}

fn path_cells(app: &App, list_x: u16) -> usize {
    let header = line(app, app.below_bar(2));
    let chars: Vec<char> = header.chars().skip(usize::from(list_x)).collect();
    let find = |w: &str| {
        let w: Vec<char> = w.chars().collect();
        (0..chars.len()).find(|i| chars[*i..].starts_with(&w))
    };
    match (find("Path"), find("Status")) {
        (Some(p), Some(s)) => s + 6 - 3 - 1 - p,
        _ => panic!("no header:\n{}", app.screen()),
    }
}

// ---- mocks ---------------------------------------------------------------------

/// Mock 1 (160×45): rail 36 + `│`, list 62, `│`, exchange 60; the rail's
/// rows; the list's line without the lens chip; the exchange header; the
/// request above the response, heights split evenly; `Traffic › 11/20`.
#[test]
fn mock_1_three_columns_at_160x45() {
    let app = u5(160, 45);
    let screen = app.screen();
    assert_eq!(separators(&app), [36, 99], "{screen}");
    // Under the top bar; the bottom block keeps its rows.
    assert_eq!(panel_row(&app, app.below_bar(2)), " ◆ temporary");
    assert_eq!(panel_row(&app, app.below_bar(4)), "▸ Traffic  20");
    // F13: the Bench one blank row under the lenses, the Apprentice block
    // on the rail's last rows; F3: no proxy block.
    assert_eq!(panel_row(&app, app.below_bar(11)), "  Bench");
    assert_eq!(panel_row(&app, app.below_bar(12)), "  Recast  0");
    assert_eq!(panel_row(&app, app.below_bar(13)), "  Ritual  0");
    assert_eq!(panel_row(&app, app.below_bar(14)), "  Scanner  0");
    assert_eq!(panel_row(&app, 42), "  Apprentice  0");
    assert_eq!(panel_row(&app, 43), "  ○ off");
    assert_eq!(panel_row(&app, 41), "");
    // The list's line drops the chip (the rail names the lens).
    // UX-02-04: over the 62-cell list the crumb gives way to the chips.
    let list_line = cells(&app, 37, app.below_bar(1), 62);
    assert!(list_line.starts_with(" proxy ▾ "), "{list_line}");
    assert!(list_line.contains("2xx 3xx 4xx 5xx"), "{list_line}");
    assert!(!list_line.contains("Traffic"), "{list_line}");
    // The exchange header: `#id · host · time` and the row's words (§19),
    // nothing from the panes.
    let ex = cells(&app, 100, app.below_bar(1), 60);
    assert!(ex.starts_with(" #11 "), "{ex}");
    assert!(ex.contains("→ Recast") && ex.contains("note…"), "{ex}");
    // Size and time are the bottom bars' (F5).
    assert!(cells(&app, 100, app.below_bar(2), 60).starts_with("─ Request ─"));
    assert!(
        screen.contains("275 B") && screen.contains("193 B · 0 ms"),
        "{screen}"
    );
    // 40 body rows: the request 20 (rule + 19), the response 20.
    assert!(
        cells(&app, 100, 24, 60).starts_with("─ Response ─"),
        "{screen}"
    );
    assert!(
        cells(&app, 100, 25, 60).contains("HTTP/1.1 201 Created"),
        "{screen}"
    );
    assert!(path_cells(&app, 37) >= 32, "{screen}");
    // Every list row shows; the selected one carries the cue.
    assert!(
        cells(&app, 37, app.below_bar(13), 62).starts_with("▸  11 POST"),
        "{screen}"
    );
    let status = line(&app, 44);
    assert!(status.starts_with(" Traffic › 11/20 "), "{status}");
    assert!(
        !status.contains("127.0.0.1"),
        "the listener is on the rail: {status}"
    );
    assert!(
        !status.contains("temporary"),
        "the project is on the rail: {status}"
    );
    assert!(
        !status.contains("peek"),
        "no peek beside the column: {status}"
    );
    insta::assert_snapshot!("u5_mock1_160x45", screen);
}

/// [`u5`] with the left panel collapsed: `w` cells beside its edge.
fn alone(w: u16, h: u16) -> App {
    let mut app = u5(w + 1, h);
    app.no_panel();
    app
}

/// Mock 2 (120 cells beside the collapsed panel): list 57, exchange 62, the
/// view's title on the list's line. With the panel, the same two columns.
#[test]
fn mock_2_two_columns_at_120x40() {
    let app = alone(120, 40);
    let screen = app.screen();
    assert_eq!(separators(&app), [0, 58], "{screen}");
    assert!(
        line(&app, app.below_bar(1)).starts_with("│ Traffic ▾ proxy"),
        "{screen}"
    );
    // In 62 cells the time gives way to the words.
    assert_eq!(
        cells(&app, 59, app.below_bar(1), 62).trim_end(),
        " #11 · 127.0.0.1:9000    → Recast   → Ritual   ● mark   note…"
    );
    // 35 body rows under the top bar: 17 and 18.
    assert!(
        cells(&app, 59, app.below_bar(2), 62).starts_with("─ Request"),
        "{screen}"
    );
    assert!(
        cells(&app, 59, app.below_bar(19), 62).starts_with("─ Response"),
        "{screen}"
    );
    let status = line(&app, 39);
    assert!(status.starts_with(" 11/20 │ Intercept off"), "{status}");
    insta::assert_snapshot!("u5_mock2_120x40", u5(120, 40).screen());
}

/// Mocks 3/4 (80×24): one column, unchanged from U4.
#[test]
fn mock_3_one_column_at_80x24_is_unchanged() {
    let mut app = u5(80, 24);
    assert!(separators(&app).is_empty(), "{}", app.screen());
    assert!(line(&app, app.below_bar(1)).starts_with(" Traffic ▾ proxy"));
    app.keys("v").settle();
    assert!(
        line(&app, app.below_bar(11)).starts_with("─ #11 · 127.0.0.1:9000 ─")
            && line(&app, app.below_bar(11)).contains("→ Recast"),
        "{}",
        app.screen()
    );
}

/// Mock 5 (80×24 opened exchange) and mock 6 (160×45: the list gives way,
/// the rail stays): request │ response 50/50, the exchange header over both.
#[test]
fn opened_exchange_takes_the_two_widest_columns() {
    let mut app = u5(80, 24);
    app.keys("enter").settle();
    let screen = app.screen();
    assert_eq!(separators(&app).len(), 0, "the header row has no `│`");
    assert_eq!(
        line(&app, app.below_bar(1)).trim_end(),
        " Traffic ▾ ‹ back │ #11 · 127.0.0.1:9000   → Recast   → Ritual   ● mark   note…",
        "{screen}"
    );
    let eds: Vec<(u16, u16)> = app
        .hits()
        .notes_for(ToolId::Proxy.index())
        .filter_map(|(_, n)| match n {
            LayoutNote::Editor(v) => Some((v.text.width, v.text.height)),
            LayoutNote::Area(_) => None,
        })
        .collect();
    assert_eq!(eds.len(), 2, "{screen}");
    assert!(eds[0].0 >= 36 && eds[1].0 >= 35, "{eds:?}\n{screen}");
    // 20 content rows: 19 of message over the bottom bar (F5).
    assert!(eds.iter().all(|e| e.1 == 19), "{eds:?}");
    insta::assert_snapshot!("u5_mock5_exchange_80x24", screen);

    let mut app = u5(160, 45);
    app.keys("enter").settle();
    let screen = app.screen();
    assert_eq!(
        panel_row(&app, app.below_bar(4)),
        "▸ Traffic  20",
        "the rail stays"
    );
    assert_eq!(separators(&app), [36], "{screen}");
    assert_eq!(
        cells(&app, 37, app.below_bar(1), 123).split("  ").next(),
        Some(" ‹ back │ #11 · 127.0.0.1:9000 · 13:46:10 UTC")
    );
    // W − 37 = 123: request 61, `│`, response 61.
    assert_eq!(app.buffer()[(98, 5)].symbol(), "│", "{screen}");
    assert!(
        cells(&app, 37, app.below_bar(2), 20).starts_with("━ ▸ Request"),
        "{screen}"
    );
    insta::assert_snapshot!("u5_mock6_exchange_160x45", screen);
}

/// The boundaries: 99/100 (one ⇄ two columns), 149/150 (two ⇄ three),
/// 200×60 (the exchange gets the room) and the 60×16 minimum.
#[test]
fn boundaries_and_other_sizes() {
    let mut app = u5(99, 30);
    assert!(separators(&app).is_empty(), "{}", app.screen());
    app.resize(100, 30).settle();
    assert_eq!(separators(&app), [25, 62], "{}", app.screen());
    insta::assert_snapshot!("u5_100x30", app.screen());
    app.resize(149, 30).settle();
    assert_eq!(separators(&app), [36, 93], "{}", app.screen());
    insta::assert_snapshot!("u5_149x30", app.screen());
    app.resize(150, 30).settle();
    assert_eq!(separators(&app), [36, 99], "{}", app.screen());
    insta::assert_snapshot!("u5_150x30", app.screen());
    app.resize(200, 60).settle();
    assert_eq!(separators(&app), [36, 99], "{}", app.screen());
    insta::assert_snapshot!("u5_200x60", app.screen());
    app.resize(60, 16).settle();
    assert!(separators(&app).is_empty(), "{}", app.screen());
    insta::assert_snapshot!("u5_60x16", app.screen());
}

/// The rail at 160×45 in mock 1's order with AP3's block (lenses, Bench,
/// the Apprentice block, Proxy), and at 150×16..24 the give-way keeps that
/// order with every lens row and nothing drawn twice or over another block.
#[test]
fn the_rail_keeps_its_order_and_gives_way_on_short_terminals() {
    fn rail_rows(app: &App) -> Vec<String> {
        let (_, h) = app.size();
        app.panel_rows()
            .into_iter()
            .take(usize::from(h - 1))
            .collect()
    }
    fn at(rows: &[String], want: &str) -> Vec<usize> {
        rows.iter()
            .enumerate()
            .filter(|(_, l)| {
                !l.contains('▾') && l.trim_start_matches(['▸', ' ', '●', '○']).starts_with(want)
            })
            .map(|(i, _)| i)
            .collect()
    }
    let app = u5(160, 45);
    let rows = rail_rows(&app);
    // Under the top bar; the bottom block keeps its rows.
    let top = usize::from(app.state.context_row());
    assert_eq!(rows[top + 3], "▸ Traffic  20");
    assert_eq!(rows[top + 10], "  Bench");
    // F11: the Apprentice block on the rail's last rows; F3: no proxy block.
    assert_eq!(rows[42], "  Apprentice  0");
    assert_eq!(rows[43], "  ○ off");
    assert!(at(&rows, "Proxy").is_empty() && at(&rows, "Intercept").is_empty());
    for h in 16..=24u16 {
        let app = u5(150, h);
        let rows = rail_rows(&app);
        let s = app.screen();
        assert_eq!(separators(&app), [36, 99], "h={h}\n{s}");
        let mut last = 0;
        for l in crate::shell::lens::Lens::top() {
            let found = at(&rows, l.title());
            assert_eq!(found.len(), 1, "h={h}: {}\n{s}", l.title());
            assert!(found[0] >= last, "h={h}: lens order\n{s}");
            last = found[0];
        }
        let app_row = at(&rows, "Apprentice");
        assert_eq!(app_row.len(), 1, "h={h}: the block once\n{s}");
        assert!(app_row[0] > last, "h={h}: below the lenses\n{s}");
        if let Some(b) = at(&rows, "Bench").first() {
            assert!(*b < app_row[0], "h={h}: the bench above it\n{s}");
        }
        // F11: on the rail's last row (the state row, or the folded one).
        let last_row = rows.len() - 1;
        let block_end = at(&rows, "off").last().copied().unwrap_or(app_row[0]);
        assert_eq!(block_end, last_row, "h={h}: on the bottom edge\n{s}");
        assert!(at(&rows, "Intercept off").is_empty(), "h={h}: F3\n{s}");
    }
}

/// `none` and 16 colours at 160×45: the rail's active lens and the list's
/// cue; snapshots pin the styles.
#[test]
fn colour_depth_snapshots() {
    let mut app = u5(160, 45);
    insta::assert_snapshot!("u5_160x45_none", app.styled_at(Depth::None));
    insta::assert_snapshot!("u5_160x45_c16", app.styled_at(Depth::C16));
    insta::assert_snapshot!("u5_160x45_styled", app.styled());
}

// ---- focus ------------------------------------------------------------------------

/// The buffer of the current state drawn at `depth`.
fn at_depth(app: &mut App, depth: Depth) -> ratatui::buffer::Buffer {
    let theme = crate::testkit::style::trace_theme_at(depth)
        .with_shell(app.state.theme.shell)
        .with_glyphs(app.state.theme.glyphs);
    let old = std::mem::replace(&mut app.state.theme, theme);
    let (w, h) = app.size();
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h))
        .unwrap_or_else(|e| panic!("{e}"));
    let state = &app.state;
    let drawn = term.draw(|f| {
        let _ = crate::ui::render(state, f);
    });
    app.state.theme = old;
    if let Err(e) = drawn {
        panic!("{e}");
    }
    term.backend().buffer().clone()
}

/// The focus cues on screen: rows with a reverse-video bar (16 colours and
/// `none`), and rows with a `━` focus rule.
fn cues(buf: &ratatui::buffer::Buffer, title: Rect) -> (Vec<u16>, Vec<u16>) {
    let a = buf.area;
    let h = a.height.saturating_sub(1); // not the status line
    let reverse = (0..h)
        .filter(|&y| {
            (0..a.width).any(|x| {
                !title.contains((x, y).into())
                    && buf[(x, y)]
                        .modifier
                        .contains(ratatui::style::Modifier::REVERSED)
            })
        })
        .collect();
    let heavy = (0..h)
        .filter(|&y| (0..a.width).any(|x| buf[(x, y)].symbol() == "━"))
        .collect();
    (reverse, heavy)
}

/// Tab order rail → list → exchange (request, response) and back; exactly
/// one focus cue on screen in every position, in `none` and 16 colours.
#[test]
fn tab_order_and_exactly_one_cue() {
    let mut app = u5(160, 45);
    fn check(app: &mut App, what: &str) {
        // The view's title is no focus cue: a button in the accent.
        let row = app.state.context_row();
        let title = Rect::new(0, row, app.state.panel_cols(app.size().0), 1);
        for depth in [Depth::None, Depth::C16] {
            let buf = at_depth(app, depth);
            let (rev, heavy) = cues(&buf, title);
            assert_eq!(
                rev.len() + heavy.len(),
                1,
                "{what} {depth:?}: {rev:?} {heavy:?}\n{}",
                app.screen()
            );
        }
    }
    assert_eq!(focus(&app), 0);
    check(&mut app, "list");
    app.keys("tab").settle();
    assert_eq!(focus(&app), 1, "request");
    check(&mut app, "request");
    app.keys("tab").settle();
    assert_eq!(focus(&app), 2, "response");
    check(&mut app, "response");
    app.keys("tab").settle();
    assert!(app.state.rail.focused, "rail");
    check(&mut app, "rail");
    app.keys("tab").settle();
    assert!(!app.state.rail.focused);
    assert_eq!(focus(&app), 0, "list again");
    app.keys("shift+tab").settle();
    assert!(app.state.rail.focused, "back to the rail");
    app.keys("shift+tab").settle();
    assert_eq!(focus(&app), 2, "the response before the rail");
}

/// The rail's arrows move the active row and open it at once; Enter moves
/// focus to the list.
#[test]
fn rail_arrows_open_at_once() {
    let mut app = u5(160, 45);
    app.act(Action::Shell(ShellCmd::RailFocus)).settle();
    assert!(app.state.rail.focused);
    app.keys("down").settle();
    assert_eq!(app.state.active, ToolId::Proxy.tab());
    assert!(
        app.screen().contains("Intercept is off"),
        "Held:\n{}",
        app.screen()
    );
    assert!(
        panel_row(&app, app.below_bar(5)).starts_with("▸ Held"),
        "{}",
        app.screen()
    );
    assert!(app.state.rail.focused, "focus stays on the rail");
    app.keys("down").settle();
    assert_eq!(app.state.active, ToolId::Target.tab());
    app.keys("up up").settle();
    assert!(
        panel_row(&app, app.below_bar(4)).starts_with("▸ Traffic"),
        "{}",
        app.screen()
    );
    app.keys("enter").settle();
    assert!(!app.state.rail.focused);
}

/// The ladder: Enter opens the exchange; in an editor the first Esc clears
/// the selection, the next goes back to the list with the same row.
#[test]
fn enter_esc_ladder() {
    for (w, h) in [(80, 24), (120, 40), (160, 45)] {
        let mut app = u5(w, h);
        app.keys("enter").settle();
        assert_eq!(focus(&app), 1, "{w}: the request");
        assert!(!line(&app, app.below_bar(1)).is_empty());
        // A selection in the request editor: the first Esc clears it.
        app.keys("shift+right shift+right").settle();
        app.keys("esc").settle();
        assert_eq!(focus(&app), 1, "{w}: first Esc stays\n{}", app.screen());
        app.keys("esc").settle();
        assert_eq!(focus(&app), 0, "{w}: back to the list\n{}", app.screen());
        assert!(
            line(&app, usize::from(h) - 1).contains("11/20"),
            "{w}: same row\n{}",
            app.screen()
        );
    }
}

/// From 100 cells the peek key focuses the exchange column (and the list
/// again); under 100 it opens the peek (U4).
#[test]
fn the_peek_key_focuses_the_exchange_column_from_100() {
    let mut app = u5(120, 40);
    app.keys("v").settle();
    assert_eq!(focus(&app), 1, "{}", app.screen());
    assert!(!app.screen().contains('┄'), "no peek");
    // Esc from the column goes back to the list.
    app.keys("esc").settle();
    assert_eq!(focus(&app), 0);
    let mut app = u5(80, 24);
    app.keys("v").settle();
    assert_eq!(focus(&app), 0);
    assert!(app.screen().contains('┄'), "{}", app.screen());
}

/// Resizing the window re-derives the level, keeping the selection and the
/// focused kind of pane.
#[test]
fn crossing_100_and_150_keeps_selection_and_focus_kind() {
    let mut app = u5(120, 40);
    app.resize(160, 45).settle();
    assert_eq!(focus(&app), 0, "the list stays the list");
    app.resize(80, 24).settle();
    assert_eq!(focus(&app), 0);
    assert!(line(&app, 23).contains("11/20"));
    // A focused exchange-column pane stays focused: under 100 it is the
    // opened exchange.
    app.resize(120, 40).settle();
    app.keys("tab tab").settle();
    assert_eq!(focus(&app), 2);
    app.resize(80, 24).settle();
    assert_eq!(focus(&app), 2, "{}", app.screen());
    assert_eq!(
        line(&app, app.below_bar(1)).trim_end(),
        " Traffic ▾ ‹ back │ #11 · 127.0.0.1:9000   → Recast   → Ritual   ● mark   note…",
        "{}",
        app.screen()
    );
    app.resize(160, 45).settle();
    assert_eq!(focus(&app), 2, "{}", app.screen());
    app.keys("esc").settle();
    assert_eq!(focus(&app), 0);
    assert!(line(&app, 44).contains("11/20"), "{}", app.screen());
}

/// The resize keys move the list/exchange separator (clamped); the rail can
/// be hidden (then the list's line has its chip back).
#[test]
fn resize_by_key_and_hide_the_rail() {
    let mut app = alone(120, 40);
    app.keys("shift+f11").settle();
    let at = separators(&app);
    assert_eq!(at.len(), 2, "{}", app.screen());
    assert!(at[1] > 58, "grew: {at:?}");
    for _ in 0..40 {
        app.keys("ctrl+f11");
    }
    app.settle();
    assert_eq!(
        separators(&app),
        [0, LIST_MIN + 1],
        "clamped at 44\n{}",
        app.screen()
    );

    let mut app = u5(160, 45);
    app.act(Action::Shell(ShellCmd::RailToggle)).settle();
    assert_eq!(separators(&app), [0, 63], "{}", app.screen());
    assert!(
        line(&app, app.below_bar(1)).starts_with("│ Traffic ▾ proxy"),
        "{}",
        app.screen()
    );
    assert!(line(&app, 44).starts_with(" 11/20 │"), "{}", app.screen());
    app.act(Action::Shell(ShellCmd::RailToggle)).settle();
    assert_eq!(separators(&app), [36, 99]);
}

// ---- mouse ---------------------------------------------------------------------------

/// Rail rows are controls: a lens row opens its lens, a bench item its
/// tab; the rail's last rows (the Apprentice block now, F3) never toggle
/// intercept.
#[tokio::test]
async fn rail_rows_are_clickable() {
    let mut app = u5(160, 45);
    app.click(4, app.below_bar(5)).settle();
    assert!(
        app.screen().contains("Intercept is off"),
        "Held:\n{}",
        app.screen()
    );
    // Held's kinds stand where the places were.
    app.act(Action::Intercept(crate::action::InterceptCmd::HeldPlaces))
        .settle();
    app.click(4, app.below_bar(4)).settle();
    assert!(app.screen().contains("/api/v1/cart"), "{}", app.screen());
    let intercept = app.state.proxy.intercept;
    app.click(4, 43).settle();
    assert_eq!(app.state.proxy.intercept, intercept, "never toggles");
    app.click(4, app.below_bar(4)).settle();
    // A bench item: a Recast tab.
    app.install(Box::new(crate::tools::recast::tests::tab_with_response()));
    app.settle();
    assert!(
        !panel_row(&app, app.below_bar(12)).contains("nothing"),
        "{}",
        app.screen()
    );
    // Traffic's page took the rail when Traffic was shown again.
    app.act(Action::History(crate::action::HistoryAction::Places))
        .settle();
    app.click(4, app.below_bar(12)).settle();
    assert_eq!(app.state.active, ToolId::Recast.tab());
    // Recast lists its tabs where the places were; `← Places` puts them
    // back.
    assert!(app.screen().contains("← Places"), "{}", app.screen());
    app.act(Action::RecastList(crate::action::ListCmd::Places))
        .settle();
    assert!(
        panel_row(&app, app.below_bar(12)).starts_with('▸'),
        "the bench item is active\n{}",
        app.screen()
    );
    assert!(
        panel_row(&app, app.below_bar(4)).starts_with("  Traffic"),
        "{}",
        app.screen()
    );
}

/// The separator is the splitter: a drag moves it (clamped) and the ratio
/// is what persists; the wheel scrolls the column under the pointer without
/// moving focus; clicks land on the row or pane under them.
#[test]
fn separator_drag_wheel_and_clicks_per_column() {
    let mut app = alone(120, 40);
    app.press(58, 10);
    app.drag((58, 10), (68, 10));
    app.release(68, 10);
    app.settle();
    assert_eq!(separators(&app), [0, 68], "{}", app.screen());
    let (_, ratio) = proxy(&app).resizable().split_persist();
    let ratio = ratio.unwrap_or_default();
    assert_eq!(ratio.len(), 3, "{ratio:?}");
    assert_eq!(
        crate::shell::levels::list_width(Level::Two, 120, Some(ratio[2])),
        67
    );
    // Past the minimum: clamped.
    app.press(68, 10);
    app.drag((68, 10), (6, 10));
    app.release(6, 10);
    app.settle();
    assert_eq!(separators(&app), [0, LIST_MIN + 1]);
    // The wheel over the response scrolls it; the list keeps focus.
    let all = super::peek_u4::rows_11();
    let (_, mut p) = super::lens_u3::proxy_over(&all, 10, true);
    let mut rec = super::peek_u4::cart_record(&all[10]);
    let mut long = super::peek_u4::CART_RESPONSE.to_owned();
    for i in 0..60 {
        long.push_str(&format!("\nline {i}"));
    }
    rec.response = Some(HttpMessage::response(long.into_bytes()));
    p.show_record_for_test(rec);
    let mut app = App::with_state(state_with(p), 121, 40);
    app.lens().no_panel();
    app.act(Action::History(crate::action::HistoryAction::Places))
        .settle();
    let before = line(&app, 21);
    app.wheel(80, 25, 2).settle();
    assert_eq!(focus(&app), 0, "focus stays");
    assert_ne!(
        line(&app, 21),
        before,
        "the response scrolled\n{}",
        app.screen()
    );
    // A click on a list row selects it; a click in the column focuses it.
    app.click(10, app.below_bar(6)).settle();
    assert!(line(&app, 39).contains("4/20"), "{}", app.screen());
    app.click(80, app.below_bar(5)).settle();
    assert_eq!(focus(&app), 1, "the request pane");
}

// ---- budgets and sizes ---------------------------------------------------------------

/// 100k rows at 160×45: frames stay cheap (only the visible rows are built,
/// the exchange column shows the record already loaded off the UI thread).
#[test]
fn a_100k_row_session_draws_within_budget() {
    let all = rows(100_000);
    let (_, mut p) = super::lens_u3::proxy_over(&all, 50_000, true);
    p.show_record_for_test(super::peek_u4::cart_record(&all[50_000]));
    let mut app = App::with_state(state_with(p), 160, 45);
    app.lens();
    let w = crate::testkit::cpu::Work::start();
    for _ in 0..20 {
        app.resize(160, 45).settle();
    }
    assert!(
        w.cpu() < Duration::from_secs(4),
        "20 frames took {:?} CPU",
        w.cpu()
    );
    assert!(
        app.screen().contains("POST /api/v1/cart"),
        "{}",
        app.screen()
    );
}

/// No size panics, with the rail, the exchange column, an opened exchange
/// and a focused rail — below the minimum too.
#[test]
fn no_size_panics() {
    let mut app = u5(160, 45);
    for (setup, keys) in [(0, ""), (1, "enter"), (2, "tab tab tab")] {
        let _ = setup;
        app.resize(160, 45).settle();
        app.keys(keys).settle();
        for w in (1..=210).step_by(7) {
            for h in [1u16, 5, 15, 16, 17, 24, 45, 60] {
                app.resize(w, h).settle();
            }
        }
        app.keys("esc esc").settle();
    }
}

// ---- U5 × Q1, U4, AP6 (the merged lens shell) -----------------------------------

/// Resize panes over the list/exchange separator (U5 made it a real
/// split): the mode is on offer, its arrows move the `│`, and what persists
/// for `[layout.proxy]` is the list ratio (the third value).
#[test]
fn resize_panes_moves_the_list_exchange_split() {
    use crate::shell::quick_menu::{QuickKind, ShellMode};
    let mut app = u5(121, 40);
    app.no_panel();
    let menu = app.state.quick_rows(QuickKind::Mode);
    let row = menu.rows.iter().find(|r| r.name == "Resize panes");
    assert_eq!(row.and_then(|r| r.disabled.clone()), None, "enabled");
    app.keys("f8 r").settle();
    assert!(
        matches!(app.state.mode, Some(ShellMode::Resize { boundary: 0, .. })),
        "{:?}",
        app.state.mode
    );
    assert_eq!(gutters(&app), [58]);
    assert!(
        app.buffer()[(58, 10)].symbol() == "┃",
        "the active gutter is heavy"
    );
    app.keys("right right").settle();
    let moved = gutters(&app);
    assert!(moved.first().is_some_and(|x| *x > 58), "{}", app.screen());
    let last = line(&app, 39);
    assert!(last.starts_with(" Resize panes"), "{last}");
    app.keys("esc").settle();
    assert_eq!(app.state.mode, None);
    let (_, ratio) = proxy(&app).resizable().split_persist();
    let ratio = ratio.unwrap_or_default();
    assert_eq!(ratio.len(), 3, "{ratio:?}");
    assert_eq!(
        Some(crate::shell::levels::list_width(
            Level::Two,
            120,
            Some(ratio[2])
        )),
        moved.first().map(|x| x - 1)
    );
    // `0` resets it to the level's default.
    app.keys("f8 r 0 esc").settle();
    assert_eq!(gutters(&app), [58]);
}

/// Mark rows works in the list column beside the exchange column: `space`
/// marks, the `+` cue is drawn in the list, Delete names the set.
#[test]
fn mark_rows_in_the_list_column() {
    use crate::app::Overlay;
    let mut app = alone(120, 40);
    app.keys("f8 m space space").settle();
    let plus = app
        .screen()
        .lines()
        .filter(|l| l.chars().nth(2) == Some('+'))
        .count();
    assert_eq!(plus, 2, "{}", app.screen());
    assert!(line(&app, 39).starts_with(" Mark rows · 2 marked"));
    app.keys("delete").settle();
    match &app.state.overlay {
        Some(Overlay::Dialog(d)) => assert_eq!(d.title, "Delete 2 requests?"),
        other => panic!("{other:?}"),
    }
}

/// The brief view in the exchange column: F9 shows raw first (QA-1724).
#[test]
fn insertion_mode_in_the_exchange_column_shows_raw() {
    let mut app = u5(120, 40);
    app.keys("v").settle();
    assert_eq!(focus(&app), 1);
    app.act(Action::View(crate::action::ViewCmd::Brief))
        .settle();
    assert!(app.screen().contains("+4 User-Agent"), "{}", app.screen());
    app.keys("f9").settle();
    assert!(app.state.insertion.is_some());
    let screen = app.screen();
    assert!(
        screen.contains("Host: 127.0.0.1:9000") && !screen.contains("+4 User-Agent"),
        "{screen}"
    );
}

/// The Apprentice window over the rail layout sits in the bottom-right
/// corner above the status line; the rail stays beside it.
#[test]
fn the_apprentice_window_over_the_rail_keeps_the_status_line() {
    use crate::app::Overlay;
    let mut app = u5(160, 45);
    app.act(Action::Apprentice(crate::apprentice::ApprenticeCmd::Toggle))
        .settle();
    assert!(matches!(app.state.overlay, Some(Overlay::Apprentice(_))));
    let screen = app.screen();
    // Its bottom-right corner: the row above the status line, one cell in.
    let corner = |y: u16| {
        (0..160u16).rev().find(|x| {
            let s = app.buffer()[(*x, y)].symbol();
            s == "┛" || s == "┘" || s == "╯"
        })
    };
    assert_eq!(corner(43), Some(158), "{screen}");
    assert_eq!(corner(44), None, "{screen}");
    let status = line(&app, 44);
    assert!(
        !status.contains('┃') && !status.contains('━'),
        "no frame on the status line: {status}"
    );
    // The rail stays beside it.
    assert_eq!(panel_row(&app, app.below_bar(4)), "▸ Traffic  20");
}

// ---- U5 review fixes ----------------------------------------------------------

/// The `▀` at the right edge of the 60×16 list is the minimap: drawn only
/// while the list is clipped (20 rows in 12), one cell per list row, and
/// it reads as a map: the rows scrolled away are `border`, the rows in
/// view `text_muted`, a 4xx `warn` and a 5xx `danger`. At 80×24 every row
/// fits, so there is none.
#[test]
fn the_60x16_edge_glyph_is_the_minimap_of_a_clipped_list() {
    let app = u5(60, 16);
    let theme = &app.state.theme;
    let rows: Vec<u16> = (3..15).collect();
    for y in &rows {
        assert_eq!(app.buffer()[(59, *y)].symbol(), "▀", "{}", app.screen());
    }
    assert_ne!(app.buffer()[(59, 2)].symbol(), "▀", "not on the header");
    let colours: Vec<_> = rows
        .iter()
        .flat_map(|y| [app.buffer()[(59, *y)].fg, app.buffer()[(59, *y)].bg])
        .collect();
    assert!(colours.contains(&theme.border), "rows scrolled away");
    assert!(colours.contains(&theme.text_muted), "rows in view");
    assert!(colours.contains(&theme.danger), "the 500");
    assert!(colours.contains(&theme.warn), "the 4xx");
    let app = u5(80, 24);
    assert!(
        (0..24).all(|y| app.buffer()[(79, y)].symbol() != "▀"),
        "an unclipped list has no minimap:\n{}",
        app.screen()
    );
}

/// Mock 5 (U5 review): an opened exchange with no rail has the view's title
/// on its line (` Traffic ▾ #11 · …`, a click opens the navigation menu);
/// with the rail it does not (it is the rail's first row).
#[test]
fn the_opened_exchange_keeps_the_title() {
    let mut app = u5(80, 24);
    app.keys("enter").settle();
    assert_eq!(
        line(&app, app.below_bar(1)).trim_end(),
        " Traffic ▾ ‹ back │ #11 · 127.0.0.1:9000   → Recast   → Ritual   ● mark   note…"
    );
    assert_eq!(
        app.hits().hit(3, 1),
        Some(&crate::shell::context_line::title_press())
    );
    let mut app = u5(160, 45);
    app.keys("enter").settle();
    assert_eq!(
        cells(&app, 37, app.below_bar(1), 123).split("  ").next(),
        Some(" ‹ back │ #11 · 127.0.0.1:9000 · 13:46:10 UTC")
    );
}

/// Mock 6 (U5 review): while an exchange pane has focus, opened or beside
/// the list, the status line names the way back with the live key; on the
/// list it does not.
#[test]
fn an_exchange_pane_shows_the_back_hint() {
    for (w, h) in [(60u16, 16u16), (80, 24), (120, 40), (160, 45)] {
        let mut app = u5(w, h);
        let status = |app: &App| line(app, usize::from(h) - 1);
        assert!(!status(&app).contains("back"), "{w}: {}", status(&app));
        app.keys("enter").settle();
        // UX-02-03: at 80 the fixed cluster leaves `Esc back` no room;
        // the exchange line's clickable `‹ back` names the way there.
        if w == 80 {
            assert!(app.screen().contains("‹ back"), "{w}: {}", app.screen());
        } else {
            assert!(status(&app).contains("Esc back"), "{w}: {}", status(&app));
        }
        app.keys("escape").settle();
        assert_eq!(focus(&app), HISTORY, "{w}");
        assert!(!status(&app).contains("back"), "{w}: {}", status(&app));
    }
    // Beside the list (two columns): Tab to the exchange column.
    let mut app = u5(120, 40);
    app.keys("tab").settle();
    assert_ne!(focus(&app), HISTORY);
    assert!(line(&app, 39).contains("Esc back"), "{}", line(&app, 39));
}

/// L9/L12 (U5 review): with an exchange pane focused the editor segment
/// gives way, down to `1:1`, before any hint (`M-M menu` too) drops; the
/// position never drops.
#[test]
fn the_editor_segment_gives_way_before_the_hints() {
    for (w, h) in [(80u16, 24u16), (100, 30), (160, 45)] {
        let mut app = u5(w, h);
        app.keys("enter").settle();
        let status = line(&app, usize::from(h) - 1);
        // UX-02-03: at 80 the fixed cluster takes the editor segment's room.
        assert!(
            w == 80 || status.contains("1:1") || status.contains("Ln 1, Col 1"),
            "{w}: {status}"
        );
        for hint in ["^R recast", "Esc back", "^P palette", "M-; menu"] {
            if w == 80 && hint == "Esc back" {
                continue; // UX-02-03: the cluster's room at 80.
            }
            assert!(status.contains(hint), "{w}: {hint} dropped: {status}");
        }
        // L12 (U6 merge): the lens line has no `M-M menu` (the Space
        // menu's Act group is that menu); `go to · mode` follow the primary
        // action, the pane's other hints after them.
        assert!(!status.contains("M-M menu"), "{w}: {status}");
        // UX-02-03: `^G go to` is in the fixed cluster at the right edge;
        // QA-2757: the pane's own hints come before `F8 mode`.
        if w >= 100 {
            assert!(
                status.contains("^R recast") && status.contains("M-I ritual"),
                "{w}: {status}"
            );
            assert!(
                status
                    .trim_end()
                    .ends_with("^G go to · ^P palette · M-; menu"),
                "{w}: {status}"
            );
        }
        if w >= 160 {
            assert!(status.contains("F9 points"), "{w}: {status}");
        }
    }
}
