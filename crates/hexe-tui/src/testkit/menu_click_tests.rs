//! QA-2170: every context menu and quick menu the testkit can open runs
//! its row on a click (rule 3, mouse parity), so a new menu cannot ship
//! with rows that only the keyboard reaches.
//!
//! Table-driven, but the table is discovered: for each tool
//! (Recast seeded with tabs, so its tab strip has labels) a right press on
//! one cell of every kind of hit region (panes, list rows, labels, tabs,
//! bench rows) and each quick-menu chord. Every distinct menu found is
//! replayed from a fresh app once per enabled row, and that row is clicked
//! (press and release, as a terminal sends it). At 80×24, where a long menu
//! scrolls, rows are clicked from the list's end as well (QA-MENU-1).

use std::collections::BTreeSet;

use ratatui::layout::Rect;

use super::App;
use crate::action::Action;
use crate::app::Overlay;
use crate::hit::HitTarget;
use crate::menu::Entry;
use crate::shell::quick_menu::ShellCmd;
use crate::tools::ToolId;

/// How a case opens its menu.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Open {
    /// A right press at this cell.
    Right(u16, u16),
    /// This key script.
    Keys(&'static str),
}

/// One menu: where it was found and the rows it showed.
#[derive(Debug, Clone)]
struct Case {
    tool: ToolId,
    open: Open,
    rows: Vec<String>,
}

/// Every menu shows whole at this size.
const SIZE: (u16, u16) = (160, 45);

/// A long menu scrolls at this one.
const SMALL: (u16, u16) = (80, 24);

/// A fresh app on `tool`, with something to act on.
fn base(tool: ToolId) -> App {
    base_at(tool, SIZE)
}

fn base_at(tool: ToolId, (w, h): (u16, u16)) -> App {
    let mut app = App::sized(w, h);
    app.lens();
    if tool == ToolId::Findings {
        // The list and the finding's page have menus of their own (an
        // empty view is one pane).
        app.install(Box::new(crate::tools::findings::tests::sample_loaded()));
    }
    app.act(Action::SelectTab(tool.tab()));
    if tool == ToolId::Recast {
        // Two tabs: the strip has labels, and "Close other tabs" is live.
        app.act(Action::RecastNewTab).act(Action::RecastNewTab);
    }
    if tool == ToolId::Oast {
        // Hits: the list and both messages have menus.
        crate::tools::signals::tests::fill_many(app.state.tools[tool.index()].as_mut());
        app.state.dirty = true;
    }
    app.settle();
    app
}

fn open(app: &mut App, how: &Open) {
    match how {
        Open::Right(x, y) => {
            app.right_click(*x, *y);
        }
        Open::Keys(k) => {
            app.keys(k);
        }
    }
}

/// The open menu's rows as text (context menu: entry labels; quick menu:
/// the row actions' ids), `None` when no menu is open.
fn shown(app: &App) -> Option<Vec<String>> {
    match &app.state.overlay {
        Some(Overlay::Menu(m)) => Some(
            m.levels()
                .first()?
                .entries
                .iter()
                .map(|e| e.label().to_owned())
                .collect(),
        ),
        Some(Overlay::Quick(_)) => Some(
            quick_rows(app)
                .into_iter()
                .map(|(_, a)| a.id().to_owned())
                .collect(),
        ),
        _ => None,
    }
}

/// The quick menu's row buttons: the buttons inside its frame.
fn quick_rows(app: &App) -> Vec<(Rect, Action)> {
    let regions = app.hits().regions();
    // The menu's frame, and only what it recorded after it (a rail row
    // beneath the frame is not one of its rows).
    let Some(at) = regions.iter().rposition(|(_, t)| *t == HitTarget::Overlay) else {
        return Vec::new();
    };
    let frame = regions.get(at).map_or(Rect::default(), |(r, _)| *r);
    regions
        .get(at..)
        .unwrap_or_default()
        .iter()
        .filter(|(r, _)| frame.contains(r.as_position()) && r.y > frame.y)
        .filter_map(|(r, t)| match t {
            HitTarget::Button(a) => Some((*r, (**a).clone())),
            _ => None,
        })
        .collect()
}

/// One cell of every kind of region the right press is tried on.
fn probes(app: &App) -> Vec<(u16, u16)> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    // As the pointer meets them (a tree node as its gesture, ST3).
    for (r, t) in app.hits().lowered() {
        if r.width == 0 || r.height == 0 {
            continue;
        }
        let key = match t {
            HitTarget::Pane { pane, .. } => format!("pane {pane}"),
            // Payloads and canaries, called back or not, have menus of their
            // own in the one list of Signals.
            HitTarget::Row { tool, pane, row } if *tool == ToolId::Oast.tab() => {
                format!("row {pane} {row}")
            }
            HitTarget::Row { pane, .. } => format!("row {pane}"),
            HitTarget::Label { press, .. } => format!("label {}", press.id()),
            HitTarget::Button(a) if matches!(**a, Action::Shell(ShellCmd::Bench(_))) => {
                "bench".to_owned()
            }
            _ => continue,
        };
        if !seen.insert(key) {
            continue;
        }
        // A cell this region really owns on screen (not one a later region
        // covers).
        let cell = (r.y..r.bottom())
            .flat_map(|y| (r.x..r.right()).map(move |x| (x, y)))
            .find(|&(x, y)| app.hits().hit(x, y) == Some(t));
        if let Some(c) = cell {
            out.push(c);
        }
    }
    out
}

/// Every distinct menu the testkit opens.
fn discover() -> Vec<Case> {
    discover_at(SIZE)
}

fn discover_at(size: (u16, u16)) -> Vec<Case> {
    let mut cases: Vec<Case> = Vec::new();
    let mut known: BTreeSet<Vec<String>> = BTreeSet::new();
    for tool in ToolId::ALL {
        let mut app = base_at(tool, size);
        let mut tries: Vec<Open> = probes(&app)
            .into_iter()
            .map(|(x, y)| Open::Right(x, y))
            .collect();
        if matches!(tool, ToolId::Proxy | ToolId::Recast) {
            tries.extend([Open::Keys("ctrl+g"), Open::Keys("f8"), Open::Keys("alt+;")]);
        }
        for how in tries {
            // The probe may have changed the tool's state (a right press
            // selects what it lands on): replay from a fresh app.
            let mut app2 = base_at(tool, size);
            open(&mut app2, &how);
            if let Some(rows) = shown(&app2) {
                if known.insert(rows.clone()) {
                    cases.push(Case {
                        tool,
                        open: how,
                        rows,
                    });
                }
            }
        }
        app.keys("esc");
    }
    cases
}

/// Clicks every enabled row of `case`'s menu, each from a fresh app.
fn click_every_row(case: &Case) -> usize {
    let fresh = || {
        let mut app = base(case.tool);
        open(&mut app, &case.open);
        assert_eq!(
            shown(&app).as_ref(),
            Some(&case.rows),
            "{case:?} reopens the same menu"
        );
        app
    };
    let app = fresh();
    let mut clicked = 0;
    match &app.state.overlay {
        Some(Overlay::Menu(m)) => {
            let Some(level) = m.levels().first() else {
                return 0;
            };
            for (row, entry) in level.entries.iter().enumerate() {
                if !entry.enabled() {
                    continue;
                }
                let mut app = fresh();
                let Some(rect) = app
                    .hits()
                    .regions()
                    .iter()
                    .rev()
                    .find(|(_, t)| *t == HitTarget::MenuRow { level: 0, row })
                    .map(|(r, _)| *r)
                else {
                    // Scrolled out of a long menu: the wheel reaches it.
                    continue;
                };
                let (x, y) = (rect.x.saturating_add(2), rect.y);
                assert_eq!(
                    app.hits().hit(x, y),
                    Some(&HitTarget::MenuRow { level: 0, row }),
                    "{case:?}: row {row} ({}) is not on top where it is drawn",
                    entry.label()
                );
                let before = app.state.menu_runs.len();
                app.hover(x, y).click(x, y);
                match entry {
                    Entry::Item(i) => {
                        assert_eq!(
                            app.state.menu_runs.get(before),
                            Some(&i.action),
                            "{case:?}: a click on row {row} ({}) did not run it:\n{}",
                            entry.label(),
                            app.screen()
                        );
                    }
                    Entry::Submenu(_) => {
                        let open = match &app.state.overlay {
                            Some(Overlay::Menu(m)) => m.levels().len(),
                            _ => 0,
                        };
                        assert_eq!(open, 2, "{case:?}: submenu {} did not open", entry.label());
                    }
                    Entry::Separator | Entry::Header(_) => {}
                }
                clicked += 1;
            }
        }
        Some(Overlay::Quick(_)) => {
            for (i, (rect, action)) in quick_rows(&app).into_iter().enumerate() {
                let mut app = fresh();
                let (x, y) = (rect.x.saturating_add(1), rect.y);
                let before = app.state.menu_runs.len();
                let toasts = app.state.toasts_shown;
                app.hover(x, y).click(x, y);
                // A disabled row says why (a toast) and stays open.
                // A tutorial row runs at the one choke point before any
                // overlay sees it (Q6: the tutorial's keys work over menus);
                // its card replaces the menu.
                let tutorial = matches!(action, Action::Tutorial(_))
                    && !matches!(app.state.overlay, Some(Overlay::Quick(_)));
                let ran = app.state.menu_runs.get(before) == Some(&action) || tutorial;
                let explained = app.state.toasts_shown > toasts
                    && matches!(app.state.overlay, Some(Overlay::Quick(_)));
                assert!(
                    ran || explained,
                    "{case:?}: a click on quick row {i} ({}) did not run it:\n{}",
                    action.id(),
                    app.screen()
                );
                clicked += 1;
            }
        }
        _ => {}
    }
    clicked
}

#[test]
fn every_menu_runs_its_rows_on_a_click() {
    let cases = discover();
    // The menus QA-2170 was about, and the ones that worked, are found.
    let has = |want: &str| cases.iter().any(|c| c.rows.iter().any(|r| r == want));
    for want in ["Rename tab", "Restore automatic title", "New tab"] {
        assert!(has(want), "no menu with {want:?} found: {cases:#?}");
    }
    let quick = cases
        .iter()
        .filter(|c| matches!(c.open, Open::Keys(_)))
        .count();
    assert!(quick >= 4, "the Go, Mode and Space menus: {cases:#?}");
    let mut rows = 0;
    for case in &cases {
        rows += click_every_row(case);
    }
    assert!(rows > 150, "{rows} rows clicked in {} menus", cases.len());
}

/// QA-MENU-1: in a menu longer than the screen, with the list at its end, a
/// click on the first and on a middle row of the page runs that row. The
/// press moved the page and the release ran another row; the test above
/// could not see it, as no list scrolls at its size.
#[test]
fn a_scrolled_menu_runs_the_row_that_was_pressed() {
    let mut scrolled = 0;
    for case in discover_at(SMALL) {
        let at_end = || {
            let mut app = base_at(case.tool, SMALL);
            open(&mut app, &case.open);
            app.keys("end");
            app
        };
        let app = at_end();
        let Some(Overlay::Menu(m)) = &app.state.overlay else {
            continue;
        };
        let entries = m.entries().to_vec();
        // The page's enabled rows, each with a cell of it.
        let rows: Vec<(usize, (u16, u16))> = app
            .hits()
            .regions()
            .iter()
            .filter_map(|(r, t)| match t {
                HitTarget::MenuRow { level: 0, row } if r.width > 2 && entries[*row].enabled() => {
                    Some((*row, (r.x + 2, r.y)))
                }
                _ => None,
            })
            .collect();
        let top = entries.iter().position(Entry::enabled);
        if rows.first().map(|(row, _)| *row) == top {
            // The list fits, or its last enabled row is on the first page.
            continue;
        }
        scrolled += 1;
        for (row, (x, y)) in [rows[0], rows[rows.len() / 2]] {
            let mut app = at_end();
            let before = app.state.menu_runs.len();
            app.click(x, y);
            let ran = match &entries[row] {
                Entry::Item(i) => app.state.menu_runs.get(before) == Some(&i.action),
                _ => matches!(&app.state.overlay, Some(Overlay::Menu(m))
                    if m.levels().get(1).is_some_and(|l| l.parent_row == row)),
            };
            assert!(
                ran,
                "{case:?}: a click on row {row} ({}) did not run it:\n{}",
                entries[row].label(),
                app.screen()
            );
        }
    }
    assert!(scrolled > 0, "no menu is longer than the screen");
}

/// QA-2170's anchor rule: every right-press context menu opens with the
/// pointer inside its first enabled row (nothing highlighted, the right
/// release ran nothing), so a left click without moving runs that row.
#[test]
fn a_click_without_moving_after_a_right_press_runs_the_first_row() {
    let cases = discover();
    let mut checked = 0;
    for case in cases.iter().filter(|c| matches!(c.open, Open::Right(..))) {
        let Open::Right(x, y) = case.open else {
            continue;
        };
        let mut app = base(case.tool);
        let before = app.state.menu_runs.len();
        app.right_click(x, y);
        let Some(Overlay::Menu(m)) = &app.state.overlay else {
            continue;
        };
        let Some(level) = m.levels().first() else {
            continue;
        };
        assert_eq!(
            level.selected, None,
            "{case:?}: pointer menus light nothing"
        );
        assert_eq!(
            app.state.menu_runs.len(),
            before,
            "{case:?}: the release ran a row"
        );
        let Some((row, entry)) = level.entries.iter().enumerate().find(|(_, e)| e.enabled()) else {
            continue;
        };
        let entry = entry.clone();
        // Always on a row of the list, never its backdrop; on the first
        // enabled row unless the screen's top edge holds the list down
        // (rows above it that do not fit).
        let under = app.hits().hit(x, y).cloned();
        let Some(HitTarget::MenuRow { level: 0, row: got }) = under else {
            panic!(
                "{case:?}: the pointer is on {under:?}, not a row:\n{}",
                app.screen()
            );
        };
        if got != row {
            assert!(
                got < row && y <= u16::try_from(row).unwrap_or(u16::MAX) + 1,
                "{case:?}: row {got}, not {row}"
            );
            continue;
        }
        app.click(x, y);
        match &entry {
            Entry::Item(i) => assert_eq!(
                app.state.menu_runs.get(before),
                Some(&i.action),
                "{case:?}: the click did not run {}",
                entry.label()
            ),
            Entry::Submenu(_) => assert!(
                matches!(&app.state.overlay, Some(Overlay::Menu(m)) if m.levels().len() == 2),
                "{case:?}"
            ),
            Entry::Separator | Entry::Header(_) => {}
        }
        checked += 1;
    }
    // Lens menus only: the classic shell's half went with it (ST0). Oracle
    // and Canary, two tabs before, share the menus of Signals.
    assert!(checked > 11, "{checked} pointer menus");
}

/// A keyboard-opened menu keeps its anchor: below the caret or row, first
/// row lit.
#[test]
fn a_keyboard_menu_keeps_its_anchor() {
    let mut app = base(ToolId::Recast);
    app.keys("alt+m");
    let Some(Overlay::Menu(m)) = &app.state.overlay else {
        panic!("no menu:\n{}", app.screen());
    };
    assert_eq!(m.under_pointer, None);
    assert!(m.levels().first().is_some_and(|l| l.selected.is_some()));
}

/// The Recast tab menu by itself (QA-2170's steps): a right press on a
/// tab label, then a hover and a click on `New tab`.
#[test]
fn the_recast_tab_menu_runs_new_tab_on_a_click() {
    let mut app = base(ToolId::Recast);
    let (x, y) = app.find(|t| {
        matches!(t, HitTarget::Label { press, .. }
            if matches!(**press, Action::RecastSelectTab(0)))
    });
    app.right_click(x, y);
    let (x, y) = app.find_text("New tab");
    app.hover(x + 1, y).click(x + 1, y);
    assert_eq!(
        app.state.menu_runs.last(),
        Some(&Action::RecastNewTab),
        "{}",
        app.screen()
    );
    assert!(app.state.overlay.is_none());
}
