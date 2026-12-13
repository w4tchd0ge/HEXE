//! U2: the lens shell's context line through the whole UI — snapshots of
//! the line (and the status line) at every checked size, the 80×24 numbers,
//! a mouse test per hit target, the palette rule (every element runs a
//! palette action) and the chords that keep working with the tab bar gone.

use super::context_line::{CHIP_SLOT, CONTEXT_NOTE};
use super::Shell;
use crate::action::{Action, InterceptCmd};
use crate::app::{AppState, Overlay};
use crate::hit::{HitTarget, LayoutNote};
use crate::keymap::Keymap;
use crate::testkit::App;
use crate::theme::Depth;
use crate::tools::ToolId;

/// The sizes the lens spec checks (shell.md L14), plus the minimum.
const SIZES: [(u16, u16); 4] = [(80, 24), (120, 40), (200, 60), (60, 16)];

fn state() -> AppState {
    match Keymap::defaults() {
        Ok(k) => AppState::new(k),
        Err(e) => panic!("{e}"),
    }
}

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

fn history_state() -> AppState {
    let mut s = state();
    s.proxy.history = Some(20);
    s.tools[ToolId::Proxy.index()] =
        Box::new(crate::tools::proxy::tests::twenty_rows_one_selected());
    s.apply(Action::Intercept(InterceptCmd::ShowHistory));
    s
}

fn recast_state() -> AppState {
    let mut s = state();
    s.tools[ToolId::Recast.index()] = Box::new(crate::tools::recast::tests::tab_with_response());
    s.apply(Action::SwitchToRecast);
    s
}

/// The context line and the status line.
fn lines(app: &App) -> String {
    let screen = app.screen();
    let rows: Vec<&str> = screen.lines().collect();
    format!(
        "{}\n{}",
        rows.get(usize::from(app.state.context_row()))
            .copied()
            .unwrap_or_default(),
        rows.last().copied().unwrap_or_default()
    )
}

/// The context line (row 1 under the lens shell's stats bar).
fn context_line(app: &App) -> String {
    app.screen()
        .lines()
        .nth(usize::from(app.state.context_row()))
        .unwrap_or_default()
        .to_owned()
}

/// The context line and status line at each of [`SIZES`], labelled.
fn at_every_size(app: &mut App) -> String {
    let mut out = String::new();
    for (w, h) in SIZES {
        app.resize(w, h);
        app.settle();
        out.push_str(&format!("{w}x{h}:\n{}\n", lines(app)));
    }
    out
}

// ---- snapshots ----------------------------------------------------------------

#[test]
fn traffic_lines_at_every_size() {
    let mut a = app(lens(history_state()), 80, 24);
    insta::assert_snapshot!("ctx_traffic_proxy", at_every_size(&mut a));
    a.act(Action::Intercept(InterceptCmd::ShowWebSockets));
    insta::assert_snapshot!("ctx_traffic_sockets", at_every_size(&mut a));
    let mut l = app(
        lens(crate::tools::logger::tests::one_selected_state()),
        80,
        24,
    );
    insta::assert_snapshot!("ctx_traffic_all", at_every_size(&mut l));
}

#[test]
fn traffic_line_in_none_and_16_colours() {
    let mut a = app(lens(history_state()), 80, 24);
    let none = a.styled_at(Depth::None);
    let c16 = a.styled_at(Depth::C16);
    // The context line and its styles, under the stats bar's.
    let first = |s: &str| s.lines().skip(2).take(2).collect::<Vec<_>>().join("\n");
    insta::assert_snapshot!("ctx_traffic_80x24_none", first(&none));
    insta::assert_snapshot!("ctx_traffic_80x24_c16", first(&c16));
}

#[tokio::test]
async fn recast_line_at_every_size() {
    let mut a = app(lens(recast_state()), 80, 24);
    insta::assert_snapshot!("ctx_recast", at_every_size(&mut a));
}

#[tokio::test]
async fn other_tools_lines_at_every_size() {
    let mut a = app(lens(history_state()), 80, 24);
    a.act(Action::Intercept(InterceptCmd::ShowIntercept));
    insta::assert_snapshot!("ctx_held", at_every_size(&mut a));
    let mut t = App::sized(80, 24);
    t.install(Box::new(crate::tools::target::tests::browsing()));
    t.act(Action::SelectTab(ToolId::Target.tab()));
    t.lens();
    insta::assert_snapshot!("ctx_map", at_every_size(&mut t));
    let mut f = app(
        lens(crate::tools::findings::tests::evidence_state(false)),
        80,
        24,
    );
    insta::assert_snapshot!("ctx_findings", at_every_size(&mut f));
    let mut s = App::sized(80, 24);
    s.install(Box::new(crate::tools::scanner::tests::populated()));
    s.act(Action::SelectTab(ToolId::Scanner.tab()));
    s.lens();
    insta::assert_snapshot!("ctx_scanner", at_every_size(&mut s));
    let mut o = app(lens(state()), 80, 24);
    let mut out = String::new();
    for id in [
        ToolId::Dashboard,
        ToolId::Ritual,
        ToolId::Transmuter,
        ToolId::Scry,
        ToolId::Tools,
        ToolId::Oast,
        ToolId::Canary,
        ToolId::Extensions,
        ToolId::Settings,
    ] {
        o.act(Action::SelectTab(id.tab()));
        o.settle();
        out.push_str(&format!("{}:\n{}", id.title(), at_every_size(&mut o)));
    }
    insta::assert_snapshot!("ctx_other_tools", out);
}

/// Every tool's line: the chip names its lens (or the tool with none), and
/// nothing on it is drawn outside row 0.
#[tokio::test]
async fn every_tool_has_a_chip_from_the_lens_table() {
    let mut a = app(lens(recast_state()), 80, 24);
    for id in ToolId::ALL {
        a.act(Action::SelectTab(id.tab()));
        a.settle();
        let first = context_line(&a);
        let chip = crate::shell::lens::LENSES
            .iter()
            .map(|d| d.title)
            .chain([id.title()])
            .find(|t| first.starts_with(&format!(" {t} ")));
        assert!(chip.is_some(), "{}: {first}", id.title());
        // No tool tab bar: the other tools' names are not listed.
        assert!(
            !first.contains("Dashboard  Proxy"),
            "{}: the tab bar is still drawn: {first}",
            id.title()
        );
    }
}

// ---- 80×24 numbers ------------------------------------------------------------

/// Proxy history at 80×24: four chrome rows (stats bar, context line,
/// column header, status line); U4: with the peek closed the list takes the
/// whole body, so all 20 requests show; the peek (`v`) takes 11 rows of it.
#[test]
fn traffic_80x24_rows() {
    let mut a = app(lens(history_state()), 80, 24);
    let screen = a.screen();
    let rows: Vec<&str> = screen.lines().collect();
    assert!(rows[0].starts_with(" intercept "), "{screen}");
    assert!(rows[1].starts_with(" Traffic "), "{screen}");
    assert!(
        rows[2].contains('#') && rows[2].contains("Method"),
        "{screen}"
    );
    assert!(!screen.contains("Request ·"), "no message panes: {screen}");
    let listed = rows[3..23]
        .iter()
        .filter(|r| r.contains("example.com") || r.contains(" GET ") || r.contains(" POST "))
        .count();
    assert_eq!(listed, 20, "requests shown at 80×24\n{screen}");
    a.keys("v");
    a.settle();
    let screen = a.screen();
    let rows: Vec<&str> = screen.lines().collect();
    assert!(rows[12].starts_with("─ #"), "the peek rule: {screen}");
    let listed = rows[3..12]
        .iter()
        .filter(|r| r.contains("example.com") || r.contains(" GET ") || r.contains(" POST "))
        .count();
    assert_eq!(listed, 9, "requests shown with the peek\n{screen}");
}

/// Recast at 80×24: request │ response with 36 / 35 text cells over 19
/// content rows (24 − stats bar − context line − action bar (Q2) − status
/// line − header rule).
#[tokio::test]
async fn recast_80x24_is_36_35_over_19_rows() {
    let a = app(lens(recast_state()), 80, 24);
    let mut eds: Vec<(usize, u16, u16)> = a
        .hits()
        .notes_for(ToolId::Recast.index())
        .filter_map(|(slot, n)| match n {
            LayoutNote::Editor(v) => Some((slot, v.text.width, v.text.height)),
            LayoutNote::Area(_) => None,
        })
        .collect();
    eds.sort_unstable();
    assert_eq!(eds.len(), 2, "{}", a.screen());
    assert!(eds[0].1 >= 36 && eds[1].1 >= 35, "{eds:?}\n{}", a.screen());
    assert_eq!((eds[0].2, eds[1].2), (19, 19), "{}", a.screen());
}

// ---- mouse ----------------------------------------------------------------------

/// The cell of the context line's element whose hit runs `action`.
fn on_line(app: &App, action: &Action) -> (u16, u16) {
    for (r, t) in app.hits().regions().iter().rev() {
        if r.y != app.state.context_row() {
            continue;
        }
        let hit = match t {
            HitTarget::Button(a) => **a == *action,
            HitTarget::Label { press, .. } => **press == *action,
            _ => false,
        };
        if hit {
            return (r.x, r.y);
        }
    }
    panic!("{action:?} is not on the context line\n{}", app.screen());
}

#[test]
fn the_chip_opens_the_lens_menu_and_a_row_goes_there() {
    let mut a = app(lens(history_state()), 80, 24);
    let (x, y) = on_line(&a, &Action::LensMenu);
    a.click(x + 1, y);
    let Some(Overlay::Menu(m)) = &a.state.overlay else {
        panic!("no lens menu\n{}", a.screen());
    };
    let actions = m.actions();
    for l in crate::shell::lens::Lens::ALL {
        assert!(actions.contains(&l.go_action()), "{l:?}: {actions:?}");
    }
    assert!(actions.contains(&Action::SwitchToRecast), "{actions:?}");
    // Anchored under the chip.
    let chip = a
        .hits()
        .notes_for(CONTEXT_NOTE)
        .find(|(s, _)| *s == CHIP_SLOT);
    assert!(chip.is_some());
    let (mx, my) = a.find_text("Go to Map");
    a.click(mx, my);
    assert_eq!(a.state.active, ToolId::Target.tab(), "{}", a.screen());
    assert!(context_line(&a).starts_with(" Map "), "{}", a.screen());
}

#[test]
fn view_items_switch_views_across_tools() {
    let mut a = app(lens(history_state()), 99, 40);
    let all = crate::shell::lens::LensView::All.action();
    let (x, y) = on_line(&a, &all);
    a.click(x + 1, y);
    assert_eq!(a.state.active, ToolId::Logger.tab());
    // The Logger's line is fuller than Proxy's: in the widest one-column
    // line (99, U5) its switcher collapses to the active view first.
    let sockets = Action::Intercept(InterceptCmd::ShowWebSockets);
    a.act(Action::Intercept(InterceptCmd::ShowHistory));
    a.settle();
    let (x, y) = on_line(&a, &sockets);
    a.click(x + 1, y);
    assert_eq!(a.state.active, ToolId::Proxy.tab());
    assert!(
        a.state.active_tool().map(|t| t.focused_title()) != Some("HTTP history"),
        "{}",
        a.screen()
    );
    let proxy = Action::Intercept(InterceptCmd::ShowHistory);
    let (x, y) = on_line(&a, &proxy);
    a.click(x + 1, y);
    assert!(a.screen().contains("example.com"), "{}", a.screen());
}

/// Hover lights a view item (it is a control).
#[test]
fn hover_lights_context_line_controls() {
    let mut a = app(lens(history_state()), 99, 40);
    let (x, y) = on_line(&a, &crate::shell::lens::LensView::All.action());
    let before = a.buffer()[(x + 1, y)].style();
    a.hover(x + 1, y);
    let after = a.buffer()[(x + 1, y)].style();
    assert_ne!(before, after, "no hover");
    assert_eq!(after.bg, Some(a.state.theme.hover));
}

#[test]
fn the_filter_prompt_opens_the_field_in_the_line() {
    let mut a = app(lens(history_state()), 99, 40);
    let (x, y) = on_line(&a, &Action::Search);
    a.click(x + 1, y);
    a.type_text("login");
    a.settle();
    let first = lines(&a);
    assert!(
        first.lines().next().unwrap_or_default().contains("/ login"),
        "{first}"
    );
    // The caret is on the context line, after the text.
    let (cx, cy) = a.find_text("/ login");
    let pos = a.cursor();
    assert_eq!(pos, Some((cx + 7, cy)), "{}", a.screen());
    // A click on the open field keeps it open (it is the same control).
    let (x, y) = on_line(&a, &Action::Search);
    a.click(x + 3, y);
    a.type_text("x");
    a.settle();
    assert!(a.screen().contains("/ loginx"), "{}", a.screen());
    a.keys("enter");
    a.settle();
    assert!(
        a.screen().contains("clear"),
        "an active filter: {}",
        a.screen()
    );
}

#[test]
fn a_chip_toggles_its_filter() {
    let mut a = app(lens(history_state()), 99, 40);
    let two = Action::History(crate::action::HistoryAction::Filter(
        crate::tools::proxy::actions::FilterToggle::Status(
            crate::tools::proxy::actions::StatusClass::Success,
        ),
    ));
    let (x, y) = on_line(&a, &two);
    assert!(!context_line(&a).contains("clear"));
    a.click(x, y);
    a.settle();
    let first = context_line(&a);
    assert!(first.contains("clear"), "{first}");
    let (x, y) = on_line(&a, &two);
    assert!(
        a.buffer()[(x, y)]
            .modifier
            .contains(ratatui::style::Modifier::REVERSED),
        "an on chip is drawn reversed"
    );
}

/// The count is not a control until U6 builds `Go to id…`: no hit region,
/// no hover, and no `shell.go_to_id` row in the palette.
#[test]
fn the_count_is_not_a_hit_target_yet() {
    let mut a = app(lens(history_state()), 99, 40);
    let first = context_line(&a);
    let (cx, cy) = a.find_text("20 flows");
    assert_eq!(cy, 1, "{first}");
    for x in cx..cx + 8 {
        assert!(a.hits().hit(x, cy).is_none(), "{x}: the count is a target");
    }
    let before = a.buffer()[(cx, cy)].style();
    a.hover(cx, cy);
    assert_eq!(a.buffer()[(cx, cy)].style(), before, "the count lights");
    a.click(cx, cy);
    assert!(a.toast().is_empty(), "{}", a.toast());
    assert!(
        Action::all().iter().all(|x| x.id() != "shell.go_to_id"),
        "listed in the palette"
    );
}

/// L12: Held has no position, so the left segment names the state from
/// the lens table, never `Intercept │ Intercept off`.
#[test]
fn held_status_names_the_lens_not_the_intercept_state() {
    let mut a = app(lens(history_state()), 80, 24);
    a.act(Action::Intercept(InterceptCmd::ShowIntercept));
    a.settle();
    let status = a.screen().lines().last().unwrap_or_default().to_owned();
    let held = crate::shell::lens::Lens::Held.title();
    assert!(status.starts_with(&format!(" {held} │")), "{status}");
    assert_eq!(status.matches("Intercept").count(), 1, "{status}");
}

/// L12: tool-name hints are lowercase verbs under the lens; classic keeps
/// its capitalised `^R Recast`.
#[test]
fn tool_hints_are_lowercase_under_lens_only() {
    let status = |a: &App| a.screen().lines().last().unwrap_or_default().to_owned();
    // U6: at 80 cells `^G go to` (after the two highest hints) and the
    // pinned `^P palette · Space menu` leave no room for `^R`; at 120 it
    // shows.
    let l = app(lens(history_state()), 120, 24);
    assert!(status(&l).contains("^R recast"), "{}", status(&l));
    // ST0.b: classic-only, delete with the classic shell
    let c = app(classic(history_state()), 80, 24);
    assert!(status(&c).contains("^R Recast"), "{}", status(&c));
}

/// The Map's quick filter says `in scope`: `scope` is a view on the line.
#[test]
fn the_map_scope_chip_is_not_named_like_the_view() {
    let mut t = App::sized(120, 40);
    t.install(Box::new(crate::tools::target::tests::browsing()));
    t.act(Action::SelectTab(ToolId::Target.tab()));
    t.lens();
    let first = context_line(&t);
    // The view reads `scope N`, the chip `in scope` (the card's `out of
    // scope` is the third); the views outlast the chips (U8 review).
    assert!(first.contains(" scope 1 "), "{first}");
    assert!(first.contains(" in scope "), "{first}");
    assert_eq!(first.matches("scope").count(), 3, "{first}");
}

#[tokio::test]
async fn recasts_target_edits_in_the_line_and_plus_opens_a_tab() {
    let mut a = app(lens(recast_state()), 80, 24);
    let (x, y) = on_line(&a, &Action::RecastEditTarget);
    a.click(x + 4, y);
    a.settle();
    let first = context_line(&a);
    assert!(first.contains("to https://shop.test:443"), "{first}");
    assert!(
        a.cursor().is_some_and(|(_, cy)| cy == 1),
        "the caret is on the line"
    );
    // M3: while editing the field is still the target's hit region, so a
    // click keeps the edit.
    let (x, y) = on_line(&a, &Action::RecastEditTarget);
    a.click(x + 4, y);
    a.type_text("http://other.test:8080");
    a.settle();
    assert!(a.screen().contains("other.test"), "{}", a.screen());
    a.keys("escape");
    a.settle();
    let tabs = |a: &App| context_line(a).matches(" POST").count();
    let before = tabs(&a);
    // Q2: `+` left the line; `[ + New ]` in the action bar opens a tab.
    let (x, y) = a.find_text("[ + New ]");
    a.click(x + 2, y);
    a.settle();
    let first = context_line(&a);
    assert!(
        first.contains(" 2 "),
        "a second tab: {first} (before {before})"
    );
}

/// A switcher that does not fit collapses to its active view, whose click
/// opens a menu of the views.
#[test]
fn a_collapsed_switcher_opens_the_view_menu() {
    let mut t = App::sized(60, 16);
    t.install(Box::new(crate::tools::target::tests::browsing()));
    t.act(Action::SelectTab(ToolId::Target.tab()));
    t.lens();
    // An active filter text is state: it outlasts the switcher, which
    // collapses to the active view.
    t.act(Action::Search);
    t.type_text("shop.test/api/users/long-filter-text");
    t.keys("enter");
    t.settle();
    let first = context_line(&t);
    assert!(!first.contains("scope"), "collapsed: {first}");
    // U8: the Map's views are `surface`, `scope`, `creds`.
    assert!(
        first.contains("surface") && first.contains("shop.test"),
        "{first}"
    );
    let (x, y) = on_line(&t, &Action::ViewMenu);
    t.click(x + 1, y);
    let Some(Overlay::Menu(m)) = &t.state.overlay else {
        panic!("no view menu\n{}", t.screen());
    };
    assert!(m
        .actions()
        .contains(&Action::Target(crate::action::TargetCmd::ShowScope)));
    let screen = t.screen();
    // The menu's second row (U8: surface, scope, creds).
    let (mx, my) = t.find_text("✓ surface");
    t.click(mx, my + 1);
    assert!(t.screen().contains("Include"), "{screen}\n{}", t.screen());
}

// ---- palette and keys -----------------------------------------------------------

/// Every element of every tool's context line runs a palette action (the
/// tab labels' press is the mouse-only face of `tab next / previous`,
/// which are palette rows).
#[tokio::test]
async fn every_context_line_element_runs_a_palette_action() {
    let mut a = app(lens(recast_state()), 200, 60);
    a.state.tools[ToolId::Proxy.index()] =
        Box::new(crate::tools::proxy::tests::twenty_rows_one_selected());
    for (w, h) in [(200, 60), (60, 16)] {
        a.resize(w, h);
        for id in ToolId::ALL {
            a.act(Action::SelectTab(id.tab()));
            a.settle();
            for (r, t) in a.hits().regions() {
                if r.y != 0 {
                    continue;
                }
                let action = match t {
                    // An attempt is the mouse face of history prev / next.
                    HitTarget::Button(a) => match **a {
                        Action::RecastHistorySelect(_) => Action::RecastHistoryPrev,
                        ref other => other.clone(),
                    },
                    HitTarget::Label { press, .. } => match **press {
                        Action::RecastSelectTab(_) => Action::RecastTabNext,
                        Action::Ritual(crate::action::RitualCmd::SelectTab(_)) => {
                            Action::Ritual(crate::action::RitualCmd::TabNext)
                        }
                        ref other => other.clone(),
                    },
                    _ => continue,
                };
                assert!(
                    action.is_bindable(),
                    "{} at {w}x{h}: {action:?} is not a palette action",
                    id.title()
                );
            }
        }
    }
    for a in [Action::LensMenu, Action::ViewMenu] {
        assert!(Action::all().contains(&a), "{a:?}");
    }
    assert_eq!(
        Action::GoLens(crate::shell::lens::Lens::Traffic).title(),
        "Go to Traffic"
    );
}

/// The existing go-to and tab chords still switch tools and views with the
/// tab bar gone.
#[tokio::test]
async fn existing_chords_still_switch_under_lens() {
    let mut a = app(lens(history_state()), 99, 40);
    for (action, tool) in [
        (Action::SwitchToRecast, ToolId::Recast),
        (Action::Intercept(InterceptCmd::ShowHistory), ToolId::Proxy),
        (
            Action::Findings(crate::action::FindingsCmd::Show),
            ToolId::Findings,
        ),
        (Action::Oast(crate::action::OastCmd::Show), ToolId::Oast),
        (
            Action::Scanner(crate::action::ScannerCmd::Show),
            ToolId::Scanner,
        ),
        (
            Action::Canary(crate::action::CanaryCmd::Show),
            ToolId::Canary,
        ),
    ] {
        a.act(Action::SelectTab(ToolId::Dashboard.tab()));
        let chain = a.state.chain();
        let chords = a.state.keymap.bindings_for(&action, &chain);
        let Some(chord) = chords.first().copied() else {
            panic!("{action:?} has no default chord");
        };
        a.key(chord);
        a.settle();
        assert_eq!(a.state.active, tool.tab(), "{chord:?} for {action:?}");
    }
    let n = a.state.active.slot();
    let chain = a.state.chain();
    if let Some(chord) = a
        .state
        .keymap
        .bindings_for(&Action::TabNext, &chain)
        .first()
    {
        a.key(*chord);
        assert_eq!(a.state.active.slot(), (n + 1) % ToolId::ALL.len());
    }
}

// ---- QA review probes (U2) ------------------------------------------------------

/// Every tool's context line at every width from 60 to 200: no hit region on
/// row 0 runs past the screen, row-0 regions never overlap (a strip tool's
/// stale region under the line would), and every region sits on drawn text
/// (no stale region for a given-way element).
#[tokio::test]
async fn every_tool_line_holds_at_every_width() {
    let mut a = app(lens(recast_state()), 200, 24);
    a.state.tools[ToolId::Proxy.index()] =
        Box::new(crate::tools::proxy::tests::twenty_rows_one_selected());
    a.state.tools[ToolId::Target.index()] = Box::new(crate::tools::target::tests::browsing());
    a.state.tools[ToolId::Scanner.index()] = Box::new(crate::tools::scanner::tests::populated());
    let views: Vec<Action> = [
        Action::Intercept(InterceptCmd::ShowHistory),
        Action::Intercept(InterceptCmd::ShowWebSockets),
        Action::Intercept(InterceptCmd::ShowIntercept),
    ]
    .into_iter()
    .chain(ToolId::ALL.iter().map(|t| Action::SelectTab(t.tab())))
    .collect();
    for view in views {
        a.act(view.clone());
        for w in 60..=200u16 {
            a.resize(w, 24);
            a.settle();
            let buf = a.buffer().clone();
            let row0: Vec<_> = a
                .hits()
                .regions()
                .iter()
                // The stats bar (row 0) and the context line (row 1).
                .filter(|(r, _)| r.y <= 1 && r.height == 1)
                .cloned()
                .collect();
            for (i, (r, t)) in row0.iter().enumerate() {
                assert!(r.right() <= w, "{view:?} at {w}: {t:?} past the row {r:?}");
                let drawn = (r.x..r.right()).any(|x| buf[(x, r.y)].symbol().trim() != "");
                assert!(
                    drawn,
                    "{view:?} at {w}: {t:?} over blank cells {r:?}\n{}",
                    a.screen()
                );
                for (r2, t2) in &row0[i + 1..] {
                    assert!(
                        r.intersection(*r2).area() == 0,
                        "{view:?} at {w}: {t:?} {r:?} overlaps {t2:?} {r2:?}\n{}",
                        context_line(&a)
                    );
                }
            }
        }
    }
}

/// Recast: editing a target longer than the line keeps the caret on screen.
#[tokio::test]
async fn a_long_target_being_edited_keeps_its_caret_visible() {
    let mut a = app(lens(recast_state()), 80, 24);
    a.act(Action::RecastEditTarget);
    a.type_text("https://a-very-long-subdomain.of-an-even-longer-host-name.example.test:8443");
    a.settle();
    let first = context_line(&a);
    let cur = a.cursor();
    assert!(
        first.contains("test:8443"),
        "the typed end is shown: {first}"
    );
    assert!(
        cur.is_some_and(|(x, y)| y == 1 && x < 80),
        "caret {cur:?}: {first}"
    );
}

/// A wide-character filter keeps its caret inside the field.
#[test]
fn a_wide_char_filter_keeps_its_caret_in_the_field() {
    let mut a = app(lens(history_state()), 80, 24);
    a.act(Action::Search);
    a.type_text(&"界".repeat(60));
    a.settle();
    let first = context_line(&a);
    assert!(first.contains('界'), "{first}");
    let cur = a.cursor();
    assert!(
        cur.is_some_and(|(x, y)| y == 1 && x < 80),
        "caret {cur:?}: {first}"
    );
}

// ---- QA-2101: Jobs › tools / scans ---------------------------------------------

fn jobs_state() -> AppState {
    let mut s = state();
    s.apply(Action::Jobs(crate::action::JobsCmd::Show));
    s
}

/// The Jobs lens's switcher `tools  scans` at 80×24 and 160×45, on each
/// view (shell.md L25 item 3, menu-layout §5.1).
#[test]
fn jobs_switches_between_tools_and_scans() {
    let mut out = String::new();
    for (w, h) in [(80, 24), (160, 45)] {
        let mut a = app(lens(jobs_state()), w, h);
        assert_eq!(a.active(), ToolId::Tools);
        out.push_str(&format!("{w}x{h} tools:\n{}\n", lines(&a)));
        // Mouse: the `scans` view item opens the Scanner as Jobs › scans.
        let scans = super::lens::LensView::Scans.action();
        let (x, y) = on_line(&a, &scans);
        a.click(x + 1, y);
        a.settle();
        assert_eq!(a.active(), ToolId::Scanner, "{}", a.screen());
        out.push_str(&format!("{w}x{h} scans:\n{}\n", lines(&a)));
        if (w, h) == (160, 45) {
            insta::assert_snapshot!("jobs_scans_160x45", a.screen());
        } else {
            insta::assert_snapshot!("jobs_scans_80x24", a.screen());
        }
        // And `tools` leads back.
        let tools = super::lens::LensView::Tools.action();
        let (x, y) = on_line(&a, &tools);
        a.click(x + 1, y);
        a.settle();
        assert_eq!(a.active(), ToolId::Tools, "{}", a.screen());
    }
    insta::assert_snapshot!("jobs_tools_scans_lines", out);
}

/// Keyboard: the navigation menu's `j` opens Jobs, the view's own action
/// (`scanner.show`, its chord) shows scans, and the status line names the
/// lens, not the tool, under an overlay (QA-2100).
#[test]
fn jobs_scans_by_keyboard_and_named_jobs() {
    let mut a = app(lens(state()), 80, 24);
    a.keys("ctrl+g j");
    a.settle();
    assert_eq!(a.active(), ToolId::Tools, "{}", a.screen());
    a.keys("ctrl+shift+s");
    a.settle();
    assert_eq!(a.active(), ToolId::Scanner, "{}", a.screen());
    let first = context_line(&a);
    assert!(first.contains("Jobs") && first.contains("scans"), "{first}");
    a.act(Action::CommandPalette);
    a.settle();
    let last = a.screen().lines().last().unwrap_or_default().to_owned();
    assert!(last.contains("Jobs"), "{last}");
    assert!(!last.contains("Scanner ›"), "{last}");
}

/// QA-2100: under every overlay the status line's left segment names the
/// lens (`Traffic › …`), never the tool beneath (`Proxy ›`).
#[test]
fn the_status_line_names_the_lens_under_overlays() {
    for open in [
        Action::CommandPalette,
        Action::Help,
        Action::Quit,
        Action::LensMenu,
        Action::Shell(super::quick_menu::ShellCmd::GoMenu),
    ] {
        let mut a = app(lens(history_state()), 120, 40);
        a.act(open.clone());
        a.settle();
        let last = a.screen().lines().last().unwrap_or_default().to_owned();
        assert!(!last.contains("Proxy"), "{open:?}: {last}");
        if !matches!(open, Action::Shell(_)) {
            assert!(last.trim_start().starts_with("Traffic"), "{open:?}: {last}");
        }
    }
}

/// Every route the lens shell offers without the palette: the navigation
/// menu's and the Space menu's rows, then the views of the context line's
/// switcher where they lead. Table-driven over [`ToolId::ALL`], so a tool
/// added later without a lens, view or menu row fails here (QA-2101).
#[test]
fn every_tool_is_reachable_without_the_palette() {
    use super::quick_menu::QuickKind;
    use std::collections::HashSet;
    let skip = |a: &Action| {
        matches!(
            a,
            Action::CommandPalette | Action::Quit | Action::Help | Action::Search
        )
    };
    let probe = lens(state());
    let mut starts: Vec<Action> = Vec::new();
    for kind in [QuickKind::Go, QuickKind::Space] {
        for row in probe.quick_rows(kind).rows {
            if row.enabled() && !skip(&row.action) && !starts.contains(&row.action) {
                starts.push(row.action);
            }
        }
    }
    let mut reached: HashSet<ToolId> = HashSet::new();
    for start in starts {
        let mut a = app(lens(state()), 160, 45);
        a.act(start.clone());
        a.settle();
        reached.insert(a.active());
        // One step on through the shown lens's switcher.
        let switcher = {
            let cx = a.state.render_cx(false);
            a.state
                .active_tool()
                .and_then(|t| crate::tools::context_line_of(t, &cx).switcher)
        };
        for item in switcher.map(|s| s.items).unwrap_or_default() {
            let mut b = app(lens(state()), 160, 45);
            b.act(start.clone());
            b.settle();
            b.act(item.press.clone());
            b.settle();
            reached.insert(b.active());
        }
    }
    for tool in ToolId::ALL {
        assert!(
            reached.contains(&tool),
            "{tool:?} is reachable only through the palette"
        );
    }
}

/// QA-2103: Transmuter's focused Input shows its editor status in the
/// status line under the lens shell; a pane named like its tool is named
/// once (`Extensions`, not `Extensions › Extensions`).
#[test]
fn transmuter_editor_status_is_in_the_status_line() {
    let mut a = app(lens(state()), 120, 40);
    a.act(Action::SelectTab(ToolId::Transmuter.tab()));
    a.settle();
    let last = a.screen().lines().last().unwrap_or_default().to_owned();
    assert!(last.contains("Ln 1, Col 1"), "{last}");
    assert!(!last.contains("B   ·"), "no empty part: {last}");
    a.resize(80, 24);
    a.settle();
    let last = a.screen().lines().last().unwrap_or_default().to_owned();
    assert!(last.contains("1:1"), "{last}");
    let mut a = app(lens(state()), 160, 45);
    a.act(Action::Shell(super::quick_menu::ShellCmd::Extensions));
    a.settle();
    let last = a.screen().lines().last().unwrap_or_default().to_owned();
    assert!(last.contains("Extensions"), "{last}");
    assert!(!last.contains("Extensions › Extensions"), "{last}");
}

/// QA-2104: the palette names a quick-menu letter only for a row that menu
/// draws in the shell in use: Logger and Dashboard have no navigation-menu
/// row under the lens shell, so no `… in Go to menu` there; classic keeps
/// them.
#[test]
fn the_palette_names_only_menu_letters_the_menu_draws() {
    use crate::keymap::Context;
    let go_letter = |s: &AppState, a: &Action| -> bool {
        let drawn = s.quick_menu_ids();
        s.elsewhere_shown(a, &s.tool_chain(), &drawn)
            .iter()
            .any(|(c, _)| *c == Context::GoMenu)
    };
    let logger = Action::SelectTab(ToolId::Logger.tab());
    let dashboard = Action::SelectTab(ToolId::Dashboard.tab());
    let l = lens(history_state());
    assert!(!go_letter(&l, &logger));
    assert!(!go_letter(&l, &dashboard));
    // The lens rows keep theirs.
    assert!(go_letter(&l, &Action::GoLens(super::lens::Lens::Map)));
    // ST0.b: classic-only, delete with the classic shell
    let c = classic(history_state());
    assert!(go_letter(&c, &logger));
    assert!(go_letter(&c, &dashboard));
    // On screen: the palette row for the Logger names no Go-menu letter.
    let mut a = app(lens(history_state()), 120, 40);
    a.act(Action::CommandPalette);
    a.type_text("Go to Logger");
    a.settle();
    assert!(!a.screen().contains("in Go to menu"), "{}", a.screen());
}

/// QA-2105: the classic shell's Space menu names classic's tabs, with no
/// lens name and no lens-only row (`bench`, `event log`).
#[test]
fn the_classic_space_menu_names_tabs() {
    // ST0.b: classic-only, delete with the classic shell
    let s = classic(history_state());
    let menu = s.quick_rows(super::quick_menu::QuickKind::Space);
    let names: Vec<&str> = menu.rows.iter().map(|r| r.name.as_str()).collect();
    for lens in super::lens::Lens::ALL {
        if lens != super::lens::Lens::Findings {
            assert!(!names.contains(&lens.title()), "{names:?}");
        }
    }
    assert!(!names.contains(&"bench") && !names.contains(&"event log"));
    for tab in ["Dashboard", "Proxy", "Logger", "Target", "Scanner", "Tools"] {
        assert!(names.contains(&tab), "{tab}: {names:?}");
    }
    // Every row that has a letter has its own (unique in the menu).
    let keys: Vec<_> = menu.rows.iter().filter_map(|r| r.key).collect();
    let unique: std::collections::HashSet<_> = keys.iter().collect();
    assert_eq!(unique.len(), keys.len(), "{names:?}");
    // The lens shell keeps its lenses.
    let l = lens(history_state()).quick_rows(super::quick_menu::QuickKind::Space);
    assert!(l.rows.iter().any(|r| r.name == "Traffic"));
    assert!(l.rows.iter().any(|r| r.name == "bench"));
}
