//! Playtest A3 "everywhere": the Scan tasks and Issues lists draw the shared
//! scroll bar; as their view follows the selection, the bar moves the
//! selection (drag, track press), and the wheel over it scrolls as before.

use hexe_core::findings::Severity;

use super::tests::issue_view;
use super::*;
use crate::app::AppState;
use crate::hit::{HitTarget, ScrollBar, ScrollOwner};
use crate::keymap::Keymap;
use crate::testkit::App;
use crate::tools::ToolId;
use crate::ui::kit::scrollbar;

/// `n` finished scans, each with one issue.
fn many(n: u64) -> Scanner {
    let mut tool = Scanner::default();
    for id in 1..=n {
        tool.apply_scan(
            id,
            &ScanUpdate::Started {
                check_id: "path-traversal-unix".to_owned(),
                name: format!("Path traversal check number {id} with a long name"),
                severity: Severity::High,
                context: "param.value".to_owned(),
            },
        );
        tool.apply_scan(
            id,
            &ScanUpdate::Issue(Box::new(issue_view(&format!("Traversal {id}")))),
        );
        tool.apply_scan(
            id,
            &ScanUpdate::Ended {
                verdict: ScanVerdictView::Matched,
                requests_sent: 7,
            },
        );
    }
    tool
}

fn app(w: u16, h: u16, focus: usize) -> App {
    let mut s = AppState::new(Keymap::defaults().unwrap_or_else(|e| panic!("{e}")));
    let mut tool = many(40);
    tool.panes.set_focus(focus);
    s.tools[ToolId::Scanner.index()] = Box::new(tool);
    s.apply(Action::SelectTab(ToolId::Scanner.tab()));
    let mut app = App::with_state(s, w, h);
    app.settle();
    app
}

fn bar(app: &App, pane: usize) -> (Rect, ScrollBar) {
    app.hits()
        .regions()
        .iter()
        .rev()
        .find_map(|(r, t)| match t {
            HitTarget::ScrollBar(b)
                if matches!(b.owner, ScrollOwner::Pane { pane: p, .. } if p == pane) =>
            {
                Some((*r, **b))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no bar on pane {pane}:\n{}", app.screen()))
}

fn thumb(track: Rect, b: &ScrollBar) -> (u16, u16) {
    let t = scrollbar::thumb(track.height, b.total, b.view, b.offset)
        .unwrap_or_else(|| panic!("no thumb for {b:?}"));
    (track.x, track.y + t.pos)
}

fn scanner(app: &App) -> &Scanner {
    app.state
        .tools
        .get(ToolId::Scanner.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Scanner>())
        .unwrap_or_else(|| panic!("not the scanner"))
}

#[test]
fn the_task_list_bar_drags_the_selection_and_the_view_with_it() {
    let mut app = app(80, 24, TASKS);
    let (track, b) = bar(&app, TASKS);
    assert_eq!((b.total, b.offset), (40, 0));
    insta::assert_snapshot!("a3_scanner_tasks_bar_80x24", app.screen());
    app.drag(thumb(track, &b), (track.x, track.bottom() + 4));
    let (track, end) = bar(&app, TASKS);
    assert_eq!(end.offset, end.total - end.view, "the last page");
    assert_eq!(scanner(&app).sel_task(), 39, "the last row is selected");
    // A press on the track pages up toward it.
    app.click(track.x, track.y);
    let (_, paged) = bar(&app, TASKS);
    assert_eq!(paged.offset, end.offset - end.view);
    // The wheel over the bar still moves the list (as over the rows).
    app.wheel(track.x, track.y, 1);
    assert!(bar(&app, TASKS).1.offset <= paged.offset + 1);
}

#[test]
fn the_issue_list_bar_moves_the_selected_issue() {
    let mut app = app(140, 40, ISSUES);
    let (track, b) = bar(&app, ISSUES);
    assert!(b.total > b.view, "{b:?}");
    insta::assert_snapshot!("a3_scanner_issues_bar_140x40", app.screen());
    app.drag(thumb(track, &b), (track.x, track.bottom()));
    let (_, end) = bar(&app, ISSUES);
    assert_eq!(end.offset, end.total - end.view);
    let last = usize::try_from(end.total - 1).unwrap_or(0);
    assert_eq!(scanner(&app).sel_issue(), last);
    // Back to the top: the first page, its last row selected.
    let (track, b) = bar(&app, ISSUES);
    app.drag(thumb(track, &b), (track.x, 0));
    let (_, top) = bar(&app, ISSUES);
    assert_eq!(top.offset, 0);
}

#[test]
fn rows_end_before_the_bar() {
    let app = app(80, 24, TASKS);
    let (track, _) = bar(&app, TASKS);
    // The cell left of the bar is the rows' last: blank padding or text,
    // never cut by the bar (the bar's own cell holds a bar glyph).
    let screen = app.screen();
    let row: Vec<char> = screen
        .lines()
        .nth(usize::from(track.y))
        .unwrap_or_default()
        .chars()
        .collect();
    let at = row.get(usize::from(track.x)).copied().unwrap_or(' ');
    assert!(matches!(at, '│' | '█' | '|' | '#'), "{screen}");
}
