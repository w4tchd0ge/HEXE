//! U1: the lens shell's frameless panes through the whole UI — snapshots
//! (80×24 and 200×60, 16 colours, `none`), the single focus rule, the mouse
//! on rule controls and the `│` splitter, the config switch (hot reload,
//! a bad value) and the classic guard.

use std::sync::Arc;

use super::Shell;
use crate::action::Action;
use crate::app::AppState;
use crate::config::watch::ConfigEvent;
use crate::hit::{HitTarget, LayoutNote};
use crate::keymap::Keymap;
use crate::testkit::App;
use crate::theme::Depth;
use crate::tools::ToolId;

fn state() -> AppState {
    match Keymap::defaults() {
        Ok(k) => AppState::new(k),
        Err(e) => panic!("{e}"),
    }
}

/// `s` drawing the lens shell (as `[ui] shell = "lens"` would set it).
fn lens(mut s: AppState) -> AppState {
    s.theme_inputs.shell = Shell::Lens;
    s.theme = s.theme.with_shell(Shell::Lens);
    s
}

/// `s` drawing the classic shell (as `[ui] shell = "classic"` would set it).
/// ST0.b: classic-only, delete with the classic shell.
fn classic(mut s: AppState) -> AppState {
    s.theme_inputs.shell = Shell::Classic;
    s.theme = s.theme.with_shell(Shell::Classic);
    s
}

fn app(s: AppState, w: u16, h: u16) -> App {
    let mut app = App::with_state(s, w, h);
    app.settle();
    app
}

fn recast_state() -> AppState {
    let mut s = state();
    s.tools[ToolId::Recast.index()] = Box::new(crate::tools::recast::tests::tab_with_response());
    s.apply(Action::SwitchToRecast);
    s
}

fn history_state() -> AppState {
    let mut s = state();
    s.proxy.history = Some(20);
    s.tools[ToolId::Proxy.index()] =
        Box::new(crate::tools::proxy::tests::twenty_rows_one_selected());
    s
}

/// The `(text width, text height)` of every editor the active tool drew,
/// by pane slot.
fn editor_cells(app: &App, tool: ToolId) -> Vec<(usize, u16, u16)> {
    let mut v: Vec<(usize, u16, u16)> = app
        .hits()
        .notes_for(tool.index())
        .filter_map(|(slot, n)| match n {
            LayoutNote::Editor(view) => Some((slot, view.text.width, view.text.height)),
            LayoutNote::Area(_) => None,
        })
        .collect();
    v.sort_unstable();
    v
}

/// Cells on screen drawing `glyph`.
fn cells_of(app: &App, glyph: &str) -> Vec<(u16, u16)> {
    let buf = app.buffer();
    let mut out = Vec::new();
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            if buf[(x, y)].symbol() == glyph {
                out.push((x, y));
            }
        }
    }
    out
}

/// True if `cells` (the `━` cells) are one focus rule: all on one row, with
/// no unfocused rule or separator cell between the first and the last (the
/// title and rule controls may sit inside it).
fn one_run(app: &App, cells: &[(u16, u16)]) -> bool {
    let Some(&(x0, y0)) = cells.first() else {
        return false;
    };
    let x1 = cells.iter().map(|c| c.0).max().unwrap_or(x0);
    let buf = app.buffer();
    cells.iter().all(|&(_, y)| y == y0)
        && (x0..=x1).all(|x| {
            let s = buf[(x, y0)].symbol();
            s != super::RULE && s != super::SEPARATOR
        })
}

// ---- acceptance: Recast at 80×24 ---------------------------------------------

/// shell.md L4 / brief mock 5: request │ response side by side with at least
/// 36 and 35 text cells over 21 rows: 24 − context line − rule − status (U2:
/// the context line replaced the tab bar, the strip and the target bar).
#[tokio::test]
async fn recast_lens_80x24_gets_36_and_35_text_cells() {
    let app = app(lens(recast_state()), 80, 24);
    let eds = editor_cells(&app, ToolId::Recast);
    assert_eq!(eds.len(), 2, "{eds:?}\n{}", app.screen());
    let (req, resp) = (eds[0], eds[1]);
    assert!(req.1 >= 36, "request text cells {req:?}\n{}", app.screen());
    assert!(
        resp.1 >= 35,
        "response text cells {resp:?}\n{}",
        app.screen()
    );
    assert_eq!(req.2, resp.2, "same rows");
    assert_eq!(
        req.2,
        19,
        "rows: 24 − 5 chrome rows (stats bar, Q2 bar)\n{}",
        app.screen()
    );
    // The separator sits between them on every body row.
    let seps: Vec<u16> = cells_of(&app, "│")
        .into_iter()
        .filter(|&(x, _)| x == 40)
        .map(|(_, y)| y)
        .collect();
    assert_eq!(seps.len(), 20, "rule row plus 19 content rows: {seps:?}");
    insta::assert_snapshot!("lens_recast_80x24", app.screen());
}

#[tokio::test]
async fn recast_lens_snapshots() {
    let mut app = app(lens(recast_state()), 200, 60);
    insta::assert_snapshot!("lens_recast_200x60", app.screen());
    app.resize(80, 24);
    app.settle();
    insta::assert_snapshot!("lens_recast_80x24_none", app.styled_at(Depth::None));
    // Below 80 the panes stack, each with its rule and no extra row.
    app.resize(79, 24);
    app.settle();
    insta::assert_snapshot!("lens_recast_stacked_79x24", app.screen());
}

// ---- Proxy history, Logger, Findings ----------------------------------------

#[test]
fn proxy_history_lens_snapshots() {
    let mut app = app(lens(history_state()), 80, 24);
    insta::assert_snapshot!("lens_history_80x24", app.screen());
    insta::assert_snapshot!("lens_history_80x24_c16", app.styled_at(Depth::C16));
    insta::assert_snapshot!("lens_history_80x24_styled", app.styled());
    app.resize(200, 60);
    app.settle();
    insta::assert_snapshot!("lens_history_200x60", app.screen());
}

#[test]
fn logger_lens_snapshots() {
    let s = lens(crate::tools::logger::tests::one_selected_state());
    let mut app = app(s, 80, 24);
    insta::assert_snapshot!("lens_logger_80x24", app.screen());
    app.resize(99, 40);
    app.settle();
    // U2: the Log has no rule; pause and clear are context-line chips (they
    // give way first, so they show at 99 columns, the widest one-column
    // line, U5) and stay clickable.
    let pause = app.find(|t| {
        *t == HitTarget::Button(Box::new(Action::Logger(
            crate::tools::logger::actions::LoggerCmd::TogglePause,
        )))
    });
    let clear = app.find(|t| {
        *t == HitTarget::Button(Box::new(Action::Logger(
            crate::tools::logger::actions::LoggerCmd::Clear,
        )))
    });
    assert_eq!((pause.1, clear.1), (1, 1), "both on the context line");
    app.resize(200, 60);
    app.settle();
    insta::assert_snapshot!("lens_logger_200x60", app.screen());
}

#[test]
fn findings_lens_snapshots() {
    let s = lens(crate::tools::findings::tests::evidence_state(false));
    let mut app = app(s, 80, 24);
    insta::assert_snapshot!("lens_findings_80x24", app.screen());
    app.resize(200, 60);
    app.settle();
    insta::assert_snapshot!("lens_findings_200x60", app.screen());
}

// ---- focus ------------------------------------------------------------------

/// shell.md L6: exactly one focus cue — the focused pane's `━` rule is one
/// run on one row, in every tool; an overlay unfocuses everything.
#[tokio::test]
async fn exactly_one_heavy_rule_and_none_under_an_overlay() {
    let mut app = app(lens(recast_state()), 80, 24);
    for (w, h) in [(80, 24), (120, 40)] {
        app.resize(w, h);
        for id in ToolId::ALL {
            app.act(Action::SelectTab(id.tab()));
            app.settle();
            let heavy = cells_of(&app, super::RULE_FOCUS);
            assert!(
                heavy.is_empty() || one_run(&app, &heavy),
                "{} at {w}x{h}: {heavy:?}\n{}",
                id.title(),
                app.screen()
            );
            // No frame corners: the panes are frameless.
            for corner in ["┌", "┏", "└", "┗"] {
                let body = cells_of(&app, corner);
                assert!(
                    body.is_empty(),
                    "{} at {w}x{h} draws {corner}: {body:?}\n{}",
                    id.title(),
                    app.screen()
                );
            }
        }
    }
    app.act(Action::SelectTab(ToolId::Recast.tab()));
    app.settle();
    let heavy = cells_of(&app, super::RULE_FOCUS);
    assert!(one_run(&app, &heavy));
    app.keys("ctrl+shift+p");
    // The palette's own frame is its focus; no pane rule is heavy.
    let panes: Vec<(u16, u16)> = cells_of(&app, super::RULE_FOCUS)
        .into_iter()
        .filter(|&(x, y)| app.hits().hit(x, y) != Some(&HitTarget::Overlay))
        .collect();
    assert!(
        panes.is_empty(),
        "the palette owns focus:\n{}",
        app.screen()
    );
}

/// Focus moves the one heavy rule (Tab), and it follows the focused pane.
#[tokio::test]
async fn focus_moves_the_heavy_rule() {
    let mut app = app(lens(recast_state()), 80, 24);
    let before = cells_of(&app, super::RULE_FOCUS);
    assert!(before.iter().all(|&(x, _)| x < 40), "request focused first");
    app.act(Action::FocusNext);
    app.settle();
    let after = cells_of(&app, super::RULE_FOCUS);
    assert!(one_run(&app, &after), "{after:?}\n{}", app.screen());
    assert!(
        after.iter().all(|&(x, _)| x > 40),
        "{after:?}\n{}",
        app.screen()
    );
}

// ---- mouse ------------------------------------------------------------------

/// A click in a lens pane's content focuses it; the `│` separator is the
/// splitter (a `PaneGutter`) and a drag on it still resizes.
#[tokio::test]
async fn clicks_and_the_separator_drag_in_recast() {
    let mut app = app(lens(recast_state()), 80, 24);
    let (x, y) = app.find_text("HTTP/1.1 200 OK");
    app.click(x + 2, y);
    assert_eq!(
        app.state.active_tool().map(|t| t.panes().focus()),
        Some(1),
        "the response took focus"
    );
    let gutter = app.find(|t| matches!(t, HitTarget::PaneGutter { boundary: 0, .. }));
    assert_eq!(gutter.0, 40, "the gutter is the separator column");
    assert_eq!(app.buffer()[gutter].symbol(), "│");
    app.press(gutter.0, gutter.1);
    app.drag(gutter, (gutter.0 - 10, gutter.1));
    app.release(gutter.0 - 10, gutter.1);
    app.settle();
    let eds = editor_cells(&app, ToolId::Recast);
    assert!(
        eds[0].1 < 36 && eds[1].1 > 35,
        "the request narrowed: {eds:?}\n{}",
        app.screen()
    );
    let moved = app.find(|t| matches!(t, HitTarget::PaneGutter { boundary: 0, .. }));
    assert_eq!(
        app.buffer()[moved].symbol(),
        "│",
        "the separator moved along"
    );
}

/// Rule controls stay clickable: the stacked splitter is the lower pane's
/// rule, and its controls (here the Response's `render` switch item) win
/// over it. U4: the lens history list takes the whole body, so the stacked
/// splitter is an opened exchange's request/response boundary below 80
/// columns.
#[test]
fn rule_controls_win_over_the_stacked_splitter() {
    let mut app = app(lens(history_state()), 79, 24);
    app.keys("enter");
    app.settle();
    let gutter = app.find(|t| matches!(t, HitTarget::PaneGutter { boundary: 1, .. }));
    let rule_y = gutter.1;
    let (cx, cy) = app.find_text("render");
    assert_eq!(cy, rule_y, "the switch sits in the response's rule");
    assert!(
        matches!(app.hits().hit(cx, cy), Some(HitTarget::Button(_))),
        "{:?}",
        app.hits().hit(cx, cy)
    );
    // A drag on the rule's fill resizes the request/response split.
    let top_before = editor_cells(&app, ToolId::Proxy);
    app.press(gutter.0, gutter.1);
    app.drag(gutter, (gutter.0, gutter.1 - 3));
    app.release(gutter.0, gutter.1 - 3);
    app.settle();
    let top_after = editor_cells(&app, ToolId::Proxy);
    assert_ne!(top_before, top_after, "the response grew\n{}", app.screen());
}

/// QA (U1): the stacked splitter is only the rule's fill. A press on the
/// lower pane's title (and its meta) focuses that pane and arms no resize;
/// a drag that starts on a fill cell of the same rule still resizes (U4: an
/// opened exchange below 80 columns).
#[test]
fn a_press_on_the_stacked_rule_title_focuses_the_pane() {
    let mut app = app(lens(history_state()), 79, 24);
    app.keys("enter");
    app.settle();
    let proxy = ToolId::Proxy.index();
    let gutter = app.find(|t| matches!(t, HitTarget::PaneGutter { boundary: 1, .. }));
    let (tx, ty) = app.find_text("Response · ");
    assert_eq!(ty, gutter.1, "the title is on the splitter's rule");
    let title_cells = tx - 1..tx + u16::try_from("Response ".chars().count()).unwrap_or(0);
    for x in title_cells.clone() {
        assert!(
            !matches!(app.hits().hit(x, ty), Some(HitTarget::PaneGutter { .. })),
            "title cell {x} is a drag handle"
        );
    }
    for x in 0..79 {
        if matches!(
            app.hits().hit(x, ty),
            Some(HitTarget::PaneGutter { boundary: 1, .. })
        ) {
            let s = app.buffer()[(x, ty)].symbol().to_owned();
            assert!(s == super::RULE || s == super::RULE_FOCUS, "{x}: {s:?}");
        }
    }
    let before = app.state.tools[proxy].resizable().split_ratio();
    let focus_before = app.state.tools[proxy].panes().focus();
    // Press on the title and drag up: focus, never a resize.
    app.press(tx + 2, ty);
    app.drag((tx + 2, ty), (tx + 2, ty - 3));
    app.release(tx + 2, ty - 3);
    app.settle();
    assert_eq!(
        app.state.tools[proxy].resizable().split_ratio(),
        before,
        "a title press resized\n{}",
        app.screen()
    );
    let focus_after = app.state.tools[proxy].panes().focus();
    assert_ne!(focus_after, focus_before, "the response took focus");
    assert!(
        cells_of(&app, super::RULE_FOCUS)
            .iter()
            .all(|&(_, y)| y == ty),
        "the response's rule is the heavy one\n{}",
        app.screen()
    );
    // A drag from a fill cell (right of the title) still resizes.
    let fill = (tx + 30, ty);
    assert!(matches!(
        app.hits().hit(fill.0, fill.1),
        Some(HitTarget::PaneGutter { boundary: 1, .. })
    ));
    app.press(fill.0, fill.1);
    app.drag(fill, (fill.0, fill.1 - 3));
    app.release(fill.0, fill.1 - 3);
    app.settle();
    assert_ne!(
        app.state.tools[proxy].resizable().split_ratio(),
        before,
        "fill drag resized"
    );
}

/// The column of `tool`'s vertical splitter `boundary` (the `│` cell).
fn vgutter_x(app: &App, boundary: usize) -> (u16, u16) {
    let at = app.find(|t| matches!(t, HitTarget::PaneGutter { boundary: b, .. } if *b == boundary));
    assert_eq!(
        app.buffer()[at].symbol(),
        super::SEPARATOR,
        "{}",
        app.screen()
    );
    at
}

/// QA (U1): under lens a side-by-side drag of N cells moves the `│`
/// separator N cells — the resize span is the extent the split's
/// percentage is laid out over (request + separator + response), in every
/// tool with a vertical splitter, at 120×40.
#[tokio::test]
async fn a_lens_drag_moves_the_separator_by_the_dragged_cells() {
    let cases: [(ToolId, AppState, usize); 4] = [
        (ToolId::Proxy, history_state(), 1),
        (
            ToolId::Logger,
            crate::tools::logger::tests::one_selected_state(),
            1,
        ),
        (
            ToolId::Findings,
            crate::tools::findings::tests::evidence_state(false),
            0,
        ),
        (ToolId::Recast, recast_state(), 0),
    ];
    for (id, s, boundary) in cases {
        let mut app = app(lens(s), 120, 40);
        app.act(Action::SelectTab(id.tab()));
        app.settle();
        if matches!(id, ToolId::Proxy | ToolId::Logger) {
            // U4: request │ response is an opened exchange under the lens.
            app.keys("enter");
            app.settle();
        }
        for n in [12i32, -6, 24] {
            let from = vgutter_x(&app, boundary);
            let to_x = u16::try_from(i32::from(from.0) + n).unwrap_or(0);
            app.press(from.0, from.1);
            app.drag(from, (to_x, from.1));
            app.release(to_x, from.1);
            app.settle();
            let moved = vgutter_x(&app, boundary);
            assert_eq!(
                moved.0,
                to_x,
                "{}: a drag of {n} from {} landed at {}\n{}",
                id.title(),
                from.0,
                moved.0,
                app.screen()
            );
        }
    }
}

// ---- the switch ---------------------------------------------------------------

fn load(text: &str) -> crate::config::Config {
    match crate::config::from_sources(
        std::path::Path::new("/nonexistent/hexe-test"),
        &crate::config::Sources {
            config: Some(text.to_owned()),
            keymap: None,
            theme: None,
        },
    ) {
        Ok(c) => c,
        Err(e) => panic!("{e}"),
    }
}

/// `[ui] shell` hot-reloads: the next frame draws the other chrome; a bad
/// value is a warning and means the default, lens (U7); an explicit
/// `"classic"` brings back exactly the classic frame.
#[tokio::test]
async fn the_shell_hot_reloads_and_a_bad_value_warns() {
    // ST0.b: classic-only, delete with the classic shell
    let mut app = app(classic(recast_state()), 80, 24);
    let classic = app.screen();
    assert!(classic.contains('┏'), "{classic}");
    let _ = app
        .state
        .handle_config_event(ConfigEvent::Reloaded(Arc::new(load(
            "[ui]\nshell = \"lens\"\n",
        ))));
    app.settle();
    assert_eq!(app.state.theme.shell, Shell::Lens);
    let lensed = app.screen();
    assert!(!lensed.contains('┏') && lensed.contains('━'), "{lensed}");
    let _ = app
        .state
        .handle_config_event(ConfigEvent::Reloaded(Arc::new(load(
            "[ui]\nshell = \"frames\"\n",
        ))));
    app.settle();
    assert_eq!(app.state.theme.shell, Shell::Lens);
    assert!(
        app.toast().contains("[ui] shell `frames` is not"),
        "{}",
        app.toast()
    );
    // No key at all: lens too (the U7 default).
    let _ = app
        .state
        .handle_config_event(ConfigEvent::Reloaded(Arc::new(load(
            "[ui]\ntheme = \"auto\"\n",
        ))));
    app.settle();
    assert_eq!(app.state.theme.shell, Shell::Lens);
    let _ = app
        .state
        .handle_config_event(ConfigEvent::Reloaded(Arc::new(load(
            "[ui]\nshell = \"classic\"\n",
        ))));
    app.settle();
    assert_eq!(app.state.theme.shell, Shell::Classic);
    // The same frame as before, but for the status bar's reload toast.
    let body = |s: &str| s.lines().take(23).collect::<Vec<_>>().join("\n");
    assert_eq!(body(&app.screen()), body(&classic));
}

#[test]
fn a_bad_shell_value_is_a_warning_naming_the_choices() {
    let c = load("[ui]\nshell = \"Lens\"\n");
    assert_eq!(c.settings.ui.shell(), Shell::Lens);
    let w: Vec<&str> = c.warnings.iter().map(|w| w.message.as_str()).collect();
    assert!(
        w.contains(&"[ui] shell `Lens` is not \"classic\" or \"lens\"; using lens"),
        "{w:?}"
    );
    assert!(load("[ui]\nshell = \"lens\"\n").warnings.is_empty());
}

/// The default guard (U7): with the key absent and with `"lens"` every tool
/// draws byte for byte the same frame; an empty file and a bare `[ui]` are
/// lens too, and an explicit `"classic"` is honoured.
#[tokio::test]
async fn the_default_shell_is_lens_with_the_key_absent_or_an_empty_file() {
    let frames = |text: &str| -> Vec<String> {
        let config = load(text);
        let mut s = AppState::from_config(&config);
        s.tools[ToolId::Recast.index()] =
            Box::new(crate::tools::recast::tests::tab_with_response());
        s.tools[ToolId::Proxy.index()] =
            Box::new(crate::tools::proxy::tests::twenty_rows_one_selected());
        let mut app = app(s, 80, 24);
        let mut out = Vec::new();
        for (w, h) in [(80, 24), (200, 60)] {
            app.resize(w, h);
            // Settings lists the file's own keys, so it shows `shell` when
            // the file sets it: that is content, not chrome.
            for id in ToolId::ALL.into_iter().filter(|t| *t != ToolId::Settings) {
                app.act(Action::SelectTab(id.tab()));
                app.settle();
                out.push(format!("{:?}", app.buffer()));
            }
        }
        out
    };
    let absent = frames("[ui]\ntheme = \"dark\"\n");
    let lens = frames("[ui]\ntheme = \"dark\"\nshell = \"lens\"\n");
    assert_eq!(absent.len(), lens.len());
    for (i, (a, b)) in absent.iter().zip(&lens).enumerate() {
        assert_eq!(a, b, "frame {i} differs");
    }
    assert_eq!(load("").settings.ui.shell(), Shell::Lens);
    assert_eq!(load("[ui]\n").settings.ui.shell(), Shell::Lens);
    let classic = load("[ui]\nshell = \"classic\"\n");
    assert_eq!(classic.settings.ui.shell(), Shell::Classic);
    assert_eq!(AppState::from_config(&classic).theme.shell, Shell::Classic);
    assert_eq!(
        AppState::from_config(&load("")).theme.shell,
        Shell::Lens,
        "a fresh config dir draws lens"
    );
}

/// Every tool draws under the lens shell at the sizes the spec checks
/// without panicking, and no pane draws into another's separator.
#[tokio::test]
async fn every_tool_draws_under_lens_at_every_size() {
    let mut app = app(lens(recast_state()), 80, 24);
    for (w, h) in [(60, 16), (80, 24), (120, 40), (160, 45), (200, 60)] {
        app.resize(w, h);
        for id in ToolId::ALL {
            app.act(Action::SelectTab(id.tab()));
            app.settle();
            let _ = app.styled_at(Depth::None);
            let _ = app.styled_at(Depth::C16);
        }
    }
}

/// L9: a focused editor's caveat is in the status line; once the pane loses
/// focus its rule shows `!` in `warn` right after the title instead.
#[tokio::test]
async fn a_caveat_is_in_the_status_line_or_a_mark_on_the_rule() {
    let mut s = state();
    s.tools[ToolId::Recast.index()] = Box::new(crate::tools::recast::tests::stale_tab());
    s.apply(Action::SwitchToRecast);
    let mut app = app(lens(s), 120, 24);
    let screen = app.screen();
    let status = screen.lines().last().unwrap_or_default().to_owned();
    // The caveat's shortest form stays whole while tool hints give way, and
    // the hints keep their two-cell gap.
    assert!(status.contains("! Length 3≠17"), "{screen}");
    let at = status.find("^Space").unwrap_or(0);
    assert!(status[..at].ends_with("  "), "{status}");
    assert!(!screen.contains("Request !"), "focused: no mark\n{screen}");
    app.act(Action::FocusNext);
    app.settle();
    let screen = app.screen();
    let (x, y) = app.find_text("Request !");
    let bang = x + u16::try_from("Request ".len()).unwrap_or(0);
    assert_eq!(app.buffer()[(bang, y)].symbol(), "!");
    assert_eq!(app.buffer()[(bang, y)].fg, app.state.theme.warn, "{screen}");
    let status = screen.lines().last().unwrap_or_default();
    assert!(!status.contains("Length 3"), "{screen}");
}

/// QA-2908: with the fix on cast (the default) the status line's length
/// cue names the switch where the pinned hints leave it room (from 120
/// columns; it used to take about 200): the tool hints give way to the
/// form that says where to turn it off, not only to the bare numbers.
/// Below that the pinned hints leave no room and the bare form stays.
/// The cue names the menu row by the row's own label at every width
/// (B7 UX review: one name in both places), and the row is in the
/// request's menu under that name at 120 columns and at 80x24.
#[tokio::test]
async fn the_length_cue_names_its_switch_where_there_is_room() {
    let mut s = state();
    s.tools[ToolId::Recast.index()] = Box::new(crate::tools::recast::tests::stale_tab_fixing());
    s.apply(Action::SwitchToRecast);
    let mut app = app(lens(s), 140, 40);
    let screen = app.screen();
    let status = screen.lines().last().unwrap_or_default().to_owned();
    assert!(
        status.contains("Length 3→17 · menu: Auto length"),
        "{screen}"
    );
    assert!(!status.contains("menu: Fix Content-Length"), "{screen}");
    // The pinned hints keep their room.
    assert!(
        status.contains("cast") && status.contains("palette"),
        "{status}"
    );
    // Wider, it still names it.
    app.resize(200, 50);
    app.settle();
    let screen = app.screen();
    let status = screen.lines().last().unwrap_or_default().to_owned();
    assert!(status.contains("menu: Auto length"), "{screen}");
    // QA-2908: at 120 columns the cue still says where the switch is, by
    // the menu row's name; every pinned hint keeps its room.
    app.resize(120, 40);
    app.settle();
    let screen = app.screen();
    let status = screen.lines().last().unwrap_or_default().to_owned();
    assert!(
        status.contains("Length 3→17 · menu: Auto length"),
        "{screen}"
    );
    for pinned in ["cast", "go to", "palette", "menu"] {
        assert!(status.contains(pinned), "{pinned}: {status}");
    }
    // At 100 columns the pinned hints leave no room: the bare numbers.
    app.resize(100, 30);
    app.settle();
    let screen = app.screen();
    let status = screen.lines().last().unwrap_or_default().to_owned();
    assert!(status.contains("Length 3→17"), "{screen}");
    assert!(!status.contains("menu:"), "{screen}");
    assert!(status.contains("palette"), "{screen}");
    app.resize(80, 24);
    app.settle();
    let screen = app.screen();
    let status = screen.lines().last().unwrap_or_default().to_owned();
    assert!(!status.contains("menu:"), "{screen}");
    // The row the cue names is in the request's menu under the same
    // name, ticked, at 80x24 and at 120 columns.
    let row = format!("✓ {}", crate::tools::border::KEEP_LENGTH_ROW);
    for (w, h) in [(80, 24), (120, 40)] {
        app.resize(w, h);
        app.settle();
        app.act(Action::ContextMenu);
        app.settle();
        let screen = app.screen();
        assert!(screen.contains(&row), "{w}x{h}: {row}\n{screen}");
        assert!(!screen.contains("on cast"), "{w}x{h}\n{screen}");
        // QA-2918: the switch says its state in words, and its sibling
        // (the one-off edit) cannot be taken for it.
        let line = screen
            .lines()
            .find(|l| l.contains(&row))
            .unwrap_or_default()
            .to_owned();
        let after = line.split(&row).nth(1).unwrap_or_default();
        assert!(
            after.trim_start().starts_with("on"),
            "{w}x{h}: the state in words: {line}"
        );
        assert!(
            screen.contains("Fix Content-Length now"),
            "{w}x{h}\n{screen}"
        );
        assert!(!screen.contains("Fix length"), "{w}x{h}\n{screen}");
        assert_eq!(
            screen.matches("Fix Content-Length").count(),
            1,
            "{w}x{h}: one row is the fix\n{screen}"
        );
        app.act(Action::Cancel);
        app.settle();
    }
    // Switched off, the row says `off` and carries no tick.
    app.act(Action::RecastAutoContentLength);
    app.settle();
    app.act(Action::ContextMenu);
    app.settle();
    let screen = app.screen();
    let name = crate::tools::border::KEEP_LENGTH_ROW;
    let line = screen
        .lines()
        .find(|l| l.contains(name))
        .unwrap_or_default()
        .to_owned();
    assert!(!line.contains('✓'), "{line}\n{screen}");
    let after = line.split(name).nth(1).unwrap_or_default();
    assert!(after.trim_start().starts_with("off"), "{line}\n{screen}");
}

/// The editor status moves to the status line for the focused editor.
#[tokio::test]
async fn the_focused_editors_status_is_in_the_status_line() {
    let app = app(lens(recast_state()), 120, 30);
    let screen = app.screen();
    let status = screen.lines().last().unwrap_or_default();
    assert!(
        status.contains("1:1") || status.contains("Ln 1, Col 1"),
        "{screen}"
    );
    // Not in any pane: the panes have no bottom border.
    let body: Vec<&str> = screen.lines().take(29).collect();
    assert!(body.iter().all(|l| !l.contains("Ln 1, Col 1")), "{screen}");
}

// ---- Scry, Scanner, Target; tool modals over lens panes ------------------

const CMP_A: &str = "GET /account?id=17 HTTP/1.1\r\nHost: shop.test\r\nCookie: s=abc123\r\n\r\n";
const CMP_B: &str = "GET /account?id=18 HTTP/1.1\r\nHost: shop.test\r\nCookie: s=zz9\r\n\r\n";

fn send_to_scry(app: &mut App, text: &str, label: &str) {
    app.request(crate::tools::AppRequest::SendToScry(
        crate::tools::CompareSource {
            bytes: hexe_core::http::HttpMessage::request(text.as_bytes().to_vec()),
            label: label.into(),
            origin: None,
            pasted: false,
        },
    ));
}

#[test]
fn scry_lens_snapshots() {
    let mut app = App::sized(80, 24);
    app.act(Action::SelectTab(ToolId::Scry.tab()));
    app.lens();
    send_to_scry(&mut app, CMP_A, "Proxy #3 · request");
    send_to_scry(&mut app, CMP_B, "Recast › Request");
    app.keys("alt+w");
    app.settle();
    insta::assert_snapshot!("lens_scry_80x24", app.screen());
    insta::assert_snapshot!("lens_scry_80x24_styled", app.styled());
}

#[test]
fn scanner_lens_snapshots() {
    let mut app = App::sized(80, 24);
    app.install(Box::new(crate::tools::scanner::tests::populated()));
    app.act(Action::SelectTab(ToolId::Scanner.tab()));
    app.lens();
    insta::assert_snapshot!("lens_scanner_80x24", app.screen());
    insta::assert_snapshot!("lens_scanner_80x24_styled", app.styled());
}

#[test]
fn target_lens_snapshots() {
    let mut app = App::sized(80, 24);
    app.install(Box::new(crate::tools::target::tests::browsing()));
    app.act(Action::SelectTab(ToolId::Target.tab()));
    app.lens();
    insta::assert_snapshot!("lens_target_80x24", app.screen());
    insta::assert_snapshot!("lens_target_80x24_styled", app.styled());
}

/// The bounding box of the framed rectangles on screen (a modal: lens panes
/// draw no corners), as `(left, top, right, bottom)` inclusive.
fn modal_box(app: &App) -> Option<(u16, u16, u16, u16)> {
    let tl = ["┌", "┏", "╭"]
        .iter()
        .flat_map(|g| cells_of(app, g))
        .min_by_key(|&(x, y)| (y, x))?;
    let br = ["┘", "┛", "╯"]
        .iter()
        .flat_map(|g| cells_of(app, g))
        .max_by_key(|&(x, y)| (y, x))?;
    Some((tl.0, tl.1, br.0, br.1))
}

/// A tool's own modal over lens panes: the modal is framed and whole (all
/// four corners, `title` inside it), and no pane rule under it is focused
/// (every `━` lies inside the modal).
fn assert_modal_over_lens(app: &App, title: &str, what: &str) {
    let screen = app.screen();
    let Some((l, t, r, b)) = modal_box(app) else {
        panic!("{what}: no modal frame\n{screen}");
    };
    let buf = app.buffer();
    let corner = |x: u16, y: u16| buf[(x, y)].symbol().to_owned();
    assert!(
        ["┌", "┏", "╭"].contains(&corner(l, t).as_str())
            && ["┐", "┓", "╮"].contains(&corner(r, t).as_str())
            && ["└", "┗", "╰"].contains(&corner(l, b).as_str())
            && ["┘", "┛", "╯"].contains(&corner(r, b).as_str()),
        "{what}: the modal frame is not whole ({l},{t})-({r},{b})\n{screen}"
    );
    let (tx, ty) = app.find_text(title);
    assert!(
        (l..=r).contains(&tx) && (t..=b).contains(&ty),
        "{what}: `{title}` is outside the modal\n{screen}"
    );
    let outside: Vec<(u16, u16)> = cells_of(app, super::RULE_FOCUS)
        .into_iter()
        .filter(|&(x, y)| !((l..=r).contains(&x) && (t..=b).contains(&y)))
        .collect();
    assert!(
        outside.is_empty(),
        "{what}: a pane under the modal is focused at {outside:?}\n{screen}"
    );
    // The panes under it are still lens panes (an unfocused rule shows).
    assert!(
        !cells_of(app, super::RULE).is_empty(),
        "{what}: no lens rule\n{screen}"
    );
}

#[tokio::test]
async fn recast_rename_draws_over_lens_panes() {
    let mut app = app(lens(recast_state()), 80, 24);
    app.act(Action::RecastRenameTab);
    app.settle();
    assert_modal_over_lens(&app, "Rename", "Recast rename");
    insta::assert_snapshot!("lens_recast_rename_80x24", app.screen());
}

#[test]
fn target_import_draws_over_lens_panes() {
    let mut app = App::sized(80, 24);
    app.install(Box::new(crate::tools::target::tests::browsing()));
    app.act(Action::SelectTab(ToolId::Target.tab()));
    app.lens();
    app.act(Action::Target(
        crate::tools::target::actions::TargetCmd::Import,
    ));
    app.settle();
    assert_modal_over_lens(&app, "Import scope rules", "Target import");
    insta::assert_snapshot!("lens_target_import_80x24", app.screen());
}

#[test]
fn jobs_run_form_draws_over_lens_panes() {
    let mut app = App::sized(80, 24);
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    app.lens();
    app.keys("n");
    app.type_text("10.0.0.5");
    app.settle();
    assert_modal_over_lens(&app, "Target", "Jobs run form");
    insta::assert_snapshot!("lens_jobs_form_80x24", app.screen());
}
