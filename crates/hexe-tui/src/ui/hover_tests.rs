//! E5 hover highlight, style-aware: a hovered tab, button, chip, table row
//! and menu row in truecolour (trace theme: `@hover`), 16 colours and no
//! colour (underline, `u`). Each snapshot holds only the rows that matter:
//! the hovered one before and after, at each depth.

use crate::action::{Action, HistoryAction};
use crate::app::{AppState, Overlay};
use crate::hit::HitTarget;
use crate::keymap::Keymap;
use crate::testkit::App;
use crate::theme::{Depth, Theme, Variant};
use crate::tools::ToolId;

/// Rows `ys` of `styled` (a [`crate::testkit::style::styled_text`] dump),
/// each with its run line.
fn rows_of(styled: &str, ys: &[u16]) -> String {
    let mut out = String::new();
    let mut lines = styled.lines().peekable();
    let mut y = 0u16;
    while let Some(line) = lines.next() {
        let runs = if lines.peek().is_some_and(|n| n.starts_with("    · ")) {
            lines.next()
        } else {
            None
        };
        if ys.contains(&y) {
            out.push_str(&format!("{y:>2}| {line}\n"));
            if let Some(r) = runs {
                out.push_str(r);
                out.push('\n');
            }
        }
        y = y.saturating_add(1);
    }
    out
}

/// The three depths of rows `ys`.
fn depths(app: &mut App, ys: &[u16]) -> String {
    let true_color = app.styled_at(Depth::TrueColor);
    let c16 = app.styled_at(Depth::C16);
    let none = app.styled_with(Theme::builtin(Variant::Dark, Depth::None));
    format!(
        "truecolor:\n{}16 colours:\n{}no colour:\n{}",
        rows_of(&true_color, ys),
        rows_of(&c16, ys),
        rows_of(&none, ys)
    )
}

/// Hovers `at` and snapshots rows `ys` before and after at every depth;
/// asserts the hover shows (as the `hover` token when `token`).
fn hovered(app: &mut App, at: (u16, u16), ys: &[u16], token: bool) -> String {
    let before = depths(app, ys);
    app.hover(at.0, at.1);
    let after = depths(app, ys);
    assert_ne!(before, after, "the hover shows");
    let lit = rows_of(&app.styled_at(Depth::TrueColor), ys);
    assert_eq!(lit.contains("@hover"), token, "{lit}");
    format!("before\n{before}\nhovered at {at:?}\n{after}")
}

fn proxy_with_rows() -> App {
    let mut s = match Keymap::defaults() {
        Ok(k) => AppState::new(k),
        Err(e) => panic!("{e}"),
    };
    s.proxy.history = Some(20);
    s.tools[ToolId::Proxy.index()] =
        Box::new(crate::tools::proxy::tests::twenty_rows_one_selected());
    let mut app = App::with_state(s, 100, 30);
    app.settle();
    app
}

#[test]
fn hovered_tab() {
    // ST0.b: classic-only, delete with the classic shell
    let mut app = App::sized(100, 30);
    app.classic();
    let at = app.find(|t| *t == HitTarget::Tab(ToolId::Recast.tab()));
    insta::assert_snapshot!("hover_tab", hovered(&mut app, at, &[0], true));
    // The active tab keeps its accent block: hovering it adds nothing in
    // colour.
    let active = app.find(|t| *t == HitTarget::Tab(ToolId::Proxy.tab()));
    let before = rows_of(&app.styled_at(Depth::TrueColor), &[0]);
    app.hover(active.0, active.1);
    let after = rows_of(&app.styled_at(Depth::TrueColor), &[0]);
    assert_ne!(before, after, "the other tab lost its hover");
    assert!(!after.contains("@hover"), "{after}");
}

#[test]
fn hovered_status_bar_button() {
    let mut app = App::sized(100, 30);
    // The last row's first button (a status-bar hint).
    let (w, h) = app.size();
    let y = h - 1;
    let x = (0..w)
        .find(|&x| matches!(app.hits().hit(x, y), Some(HitTarget::Button(_))))
        .unwrap_or_else(|| panic!("no status-bar button\n{}", app.screen()));
    let at = (x, y);
    insta::assert_snapshot!("hover_button", hovered(&mut app, at, &[at.1], true));
}

#[test]
fn hovered_chip() {
    // A quick-filter chip of the Proxy history's filter bar.
    let mut app = proxy_with_rows();
    let at = app.find(|t| {
        matches!(t, HitTarget::Button(a) if matches!(**a, Action::History(HistoryAction::Filter(_))))
    });
    insta::assert_snapshot!("hover_chip", hovered(&mut app, at, &[at.1], true));
}

#[test]
fn hovered_table_row() {
    // ST0.a: lens differs — hovering the selected history row changes that screen row's styles (classic keeps its look)
    let mut app = proxy_with_rows();
    app.classic();
    let at = app.find(|t| matches!(t, HitTarget::Row { row: 4, .. }));
    // Row 1 is selected: it keeps the selection band.
    let sel = app.find(|t| matches!(t, HitTarget::Row { row: 1, .. }));
    insta::assert_snapshot!(
        "hover_table_row",
        hovered(&mut app, at, &[sel.1, at.1], true)
    );
    let before = rows_of(&app.styled_at(Depth::TrueColor), &[sel.1]);
    app.hover(sel.0, sel.1);
    let after = rows_of(&app.styled_at(Depth::TrueColor), &[sel.1]);
    assert_eq!(before, after, "a selected row keeps its look");
}

#[test]
fn hovered_menu_row_selects_and_disabled_rows_stay_dark() {
    // ST0.a: lens differs — a hovered menu row opened at column 0 lights the menu frame's left border cell (border_focus@hover)
    let mut app = proxy_with_rows();
    app.classic();
    let row = app.find(|t| matches!(t, HitTarget::Row { row: 1, .. }));
    app.right_click(row.0, row.1);
    let menu = |app: &App| match &app.state.overlay {
        Some(Overlay::Menu(m)) => m.clone(),
        other => panic!("no menu: {other:?}"),
    };
    let m = menu(&app);
    let rows = &m.levels()[0].entries;
    let enabled = rows
        .iter()
        .position(|e| e.enabled() && !matches!(e, crate::menu::Entry::Separator))
        .unwrap_or_else(|| panic!("no enabled row"));
    let at = app.find(|t| {
        *t == HitTarget::MenuRow {
            level: 0,
            row: enabled,
        }
    });
    // The hovered row is the selected row: the selection style, no
    // weaker hover background on top (underlined in low colour).
    let snap = hovered(&mut app, at, &[at.1], false);
    assert_eq!(menu(&app).levels()[0].selected, Some(enabled));
    insta::assert_snapshot!("hover_menu_row", snap);
    // A disabled row under the pointer looks as it did.
    if let Some(off) = rows.iter().position(|e| e.reason().is_some()) {
        let at = app.find(|t| *t == HitTarget::MenuRow { level: 0, row: off });
        let before = rows_of(&app.styled_at(Depth::TrueColor), &[at.1]);
        app.hover(at.0, at.1);
        let after = rows_of(&app.styled_at(Depth::TrueColor), &[at.1]);
        assert_eq!(before, after, "a disabled row never lights up");
        assert_eq!(menu(&app).levels()[0].selected, Some(enabled));
    }
}
