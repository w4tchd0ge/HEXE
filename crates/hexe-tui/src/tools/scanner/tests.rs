//! Scanner tool tests (M6): notice-driven state and a rendered results tab.

use hexe_core::findings::Severity;
use hexe_core::history::{EntryTimings, HistoryOutcome, HistoryRecord, HistorySummary, ToolSource};
use hexe_core::http::HttpMessage;

use ratatui::backend::TestBackend;
use ratatui::Terminal;

use super::*;
use crate::app::AppState;
use crate::engine::{ScanIssueView, ScanUpdate, ScanVerdictView};
use crate::hit::HitMap;
use crate::keymap::Keymap;
use crate::testkit::{assert_screen, App};
use crate::theme::Theme;
use crate::tools::Modal as _;
use crate::tools::{RenderCx, ToolId, ToolView, Values};

pub(crate) fn issue_view(name: &str) -> ScanIssueView {
    ScanIssueView {
        check_id: "path-traversal-unix".to_owned(),
        name: name.to_owned(),
        severity: Severity::High,
        confidence: 0.9,
        context: "param.value".to_owned(),
        matcher: "signature".to_owned(),
        origin_ref: "scan:quick-1/check:path-traversal-unix/step:main".to_owned(),
        txns: vec![204],
        evidence_spans: 1,
        primary: None,
        payload: String::new(),
        verify: None,
        finding: Box::new(hexe_core::findings::FindingDraft::titled(name)),
    }
}

/// A scan goes Started -> Issue -> Ended(matched); a second scan ends clean.
pub(crate) fn populated() -> Scanner {
    let mut tool = Scanner::default();
    tool.apply_scan(
        1,
        &ScanUpdate::Started {
            check_id: "path-traversal-unix".to_owned(),
            name: "Path traversal (Unix)".to_owned(),
            severity: Severity::High,
            context: "param.value".to_owned(),
        },
    );
    tool.apply_scan(
        1,
        &ScanUpdate::Issue(Box::new(issue_view("Path traversal (Unix)"))),
    );
    tool.apply_scan(
        1,
        &ScanUpdate::Ended {
            verdict: ScanVerdictView::Matched,
            requests_sent: 7,
        },
    );
    // A second, still-running scan.
    tool.apply_scan(
        2,
        &ScanUpdate::Started {
            check_id: "reflected-input".to_owned(),
            name: "Reflected input".to_owned(),
            severity: Severity::Info,
            context: "header.value:custom".to_owned(),
        },
    );
    tool
}

#[test]
fn notices_build_tasks_and_issues() {
    let tool = populated();
    assert_eq!(tool.tasks().len(), 2);
    assert_eq!(tool.issues().len(), 1);
    // The finished task carries its verdict; the other is still running.
    assert!(matches!(
        tool.tasks()[0].state,
        TaskState::Finished {
            verdict: ScanVerdictView::Matched,
            requests: 7
        }
    ));
    assert!(matches!(tool.tasks()[1].state, TaskState::Running));
    assert_eq!(tool.issues()[0].view.name, "Path traversal (Unix)");
}

#[test]
fn ended_updates_the_task_in_place_not_appends() {
    let mut tool = Scanner::default();
    tool.apply_scan(
        5,
        &ScanUpdate::Started {
            check_id: "c".to_owned(),
            name: "C".to_owned(),
            severity: Severity::Low,
            context: "path.segment".to_owned(),
        },
    );
    tool.apply_scan(
        5,
        &ScanUpdate::Ended {
            verdict: ScanVerdictView::NotMatched,
            requests_sent: 3,
        },
    );
    assert_eq!(tool.tasks().len(), 1, "one row per scan id");
}

/// Delete on a running scan asks first (keybindings §3.3); confirming it marks
/// the scan so its final verdict renders `cancelled`, never a false `clean`
/// (QA-1151).
#[test]
fn cancel_asks_then_marks_cancelled() {
    let mut tool = populated();
    tool.sel_task = 1; // the running scan (id 2)
    let mut cx = ToolCx::new(None);
    tool.command(ScannerCmd::Cancel, &mut cx);
    let id = match cx.take_requests().as_slice() {
        [crate::tools::AppRequest::Confirm(d)] => d.id,
        other => panic!("expected one Confirm dialog, got {other:?}"),
    };
    // It did not cancel outright: the scan is still running.
    assert!(matches!(tool.tasks()[1].state, TaskState::Running));
    // Confirm, then let the partial run end not-matched.
    tool.on_dialog(id, true, &mut ToolCx::new(None));
    tool.apply_scan(
        2,
        &ScanUpdate::Ended {
            verdict: ScanVerdictView::NotMatched,
            requests_sent: 2,
        },
    );
    assert!(matches!(
        tool.tasks()[1].state,
        TaskState::Cancelled { requests: 2 }
    ));
}

/// Declining the confirm leaves the scan untouched: it ends as its real
/// verdict, not cancelled.
#[test]
fn declining_cancel_keeps_the_scan() {
    let mut tool = populated();
    tool.sel_task = 1;
    let mut cx = ToolCx::new(None);
    tool.command(ScannerCmd::Cancel, &mut cx);
    let id = match cx.take_requests().as_slice() {
        [crate::tools::AppRequest::Confirm(d)] => d.id,
        other => panic!("expected one Confirm dialog, got {other:?}"),
    };
    tool.on_dialog(id, false, &mut ToolCx::new(None));
    tool.apply_scan(
        2,
        &ScanUpdate::Ended {
            verdict: ScanVerdictView::NotMatched,
            requests_sent: 4,
        },
    );
    assert!(matches!(
        tool.tasks()[1].state,
        TaskState::Finished {
            verdict: ScanVerdictView::NotMatched,
            ..
        }
    ));
}

/// A refusal carries a reason to the detail pane (QA-1150).
#[test]
fn a_rejection_reason_shows_in_the_detail() {
    let mut tool = Scanner::default();
    tool.apply_scan(
        3,
        &ScanUpdate::Rejected("target 127.0.0.1:18802 is out of scope; nothing sent".to_owned()),
    );
    let reason = super::render::task_reason(&tool.tasks()[0]);
    let (kind, text) = reason.expect("a rejected task has a reason");
    assert_eq!(kind, "Scan refused");
    assert!(text.contains("out of scope"));
}

/// A refused proxy login holds a scan up: it is still a running task, says
/// why, and goes back to running. One that has ended stays ended.
#[test]
fn a_scan_held_up_by_the_proxy_login_says_so() {
    let mut tool = populated();
    let paused = ScanUpdate::Paused("it refused the login".to_owned());
    for id in [1, 2] {
        tool.apply_scan(id, &paused);
    }
    assert!(!matches!(tool.tasks()[0].state, TaskState::Paused(_)));
    let task = &tool.tasks()[1];
    assert_eq!(task.state.word(), "paused");
    let reason = super::render::task_reason(task);
    assert_eq!(
        reason,
        Some(("Scan paused", "it refused the login".to_owned()))
    );
    assert!(super::render::tasks_title(&tool).contains("1 running"));
    tool.apply_scan(2, &ScanUpdate::Resumed);
    assert_eq!(tool.tasks()[1].state, TaskState::Running);
}

#[test]
fn a_rejection_before_start_still_lists_the_scan() {
    let mut tool = Scanner::default();
    tool.apply_scan(9, &ScanUpdate::Rejected("out of scope".to_owned()));
    assert_eq!(tool.tasks().len(), 1);
    assert!(matches!(tool.tasks()[0].state, TaskState::Rejected(_)));
}

#[test]
fn clear_finished_keeps_running_scans() {
    let mut tool = populated();
    tool.clear_finished();
    // Only the running scan (id 2) and no issues survive.
    assert_eq!(tool.tasks().len(), 1);
    assert_eq!(tool.tasks()[0].id, 2);
    assert!(tool.issues().is_empty());
}

#[test]
fn every_tool_list_includes_scanner() {
    assert!(ToolId::ALL.contains(&ToolId::Scanner));
    let tools = crate::tools::all_tools();
    assert!(tools.iter().any(|t| t.id() == ToolId::Scanner));
}

/// A render context over `theme` and `km` (the tool tests draw alone).
pub(super) fn render_cx<'a>(theme: &'a Theme, km: &'a Keymap) -> RenderCx<'a> {
    RenderCx {
        theme,
        labels: crate::keymap::label::Labeler::new(km, false, crate::config::KeyLabels::Physical),
        show_focus: true,
        values: Values {
            listener: "",
            config_dir: "",
            proxy_status: "",
            cert_url: "",
            ca_path: "",
            proxy_down: None,
        },
        images: Default::default(),
        level: Default::default(),
        now: crate::tools::wall_now(),
        scope_enforced: true,
        side_page: false,
        rail: false,
    }
}

pub(super) fn draw_tool(tool: &Scanner, w: u16, h: u16) -> String {
    draw_tool_in(tool, w, h, Theme::dark())
}

fn draw_tool_in(tool: &Scanner, w: u16, h: u16, theme: Theme) -> String {
    let km = match Keymap::defaults() {
        Ok(k) => k,
        Err(e) => panic!("{e}"),
    };
    let cx = render_cx(&theme, &km);
    let mut term = match Terminal::new(TestBackend::new(w, h)) {
        Ok(t) => t,
        Err(e) => panic!("{e}"),
    };
    if let Err(e) = term.draw(|f| {
        let mut hits = HitMap::new();
        tool.render(ToolId::Scanner.tab(), f.area(), f, &mut hits, &cx);
    }) {
        panic!("{e}");
    }
    screen_text(term.backend().buffer())
}

fn screen_text(buf: &ratatui::buffer::Buffer) -> String {
    let mut out = String::new();
    for y in 0..buf.area.height {
        let mut skip = 0;
        for x in 0..buf.area.width {
            if skip > 0 {
                skip -= 1;
                continue;
            }
            let sym = buf[(x, y)].symbol();
            skip = unicode_width::UnicodeWidthStr::width(sym).saturating_sub(1);
            out.push_str(sym);
        }
        out.push('\n');
    }
    out
}

/// The results tab with a running scan and a finished one that produced an
/// issue (the progress notices render into the task row + the issue list).
#[test]
fn snapshot_results_running_and_finished() {
    let tool = populated();
    insta::assert_snapshot!("scanner_results_90x24", draw_tool(&tool, 90, 24));
}

/// Narrow (80x24): the task/issue rows keep confidence and a readable name;
/// the context column is the first to drop (QA-1155).
#[test]
fn snapshot_results_80x24() {
    let tool = populated();
    insta::assert_snapshot!("scanner_results_80x24", draw_tool(&tool, 80, 24));
}

/// Wide (120x40): room for every column, context included.
#[test]
fn snapshot_results_120x40() {
    let tool = populated();
    insta::assert_snapshot!("scanner_results_120x40", draw_tool(&tool, 120, 40));
}

/// A refused scan shows its reason in the detail pane, not a bare placeholder
/// (QA-1150).
#[test]
fn snapshot_rejected_reason_90x24() {
    let mut tool = Scanner::default();
    tool.apply_scan(
        1,
        &ScanUpdate::Rejected(
            "target 127.0.0.1:18802 is out of scope; nothing was sent".to_owned(),
        ),
    );
    insta::assert_snapshot!("scanner_rejected_90x24", draw_tool(&tool, 90, 24));
}

#[test]
fn snapshot_empty_states() {
    let tool = Scanner::default();
    insta::assert_snapshot!("scanner_empty_90x24", draw_tool(&tool, 90, 24));
}

// ---- Scry: mark two rows to compare (SCRY2) ---------------------------------

/// [`populated`] plus a second issue (txn 205) on the running scan and a
/// third scan with no issue.
fn markable() -> Scanner {
    let mut tool = populated();
    let mut view = issue_view("Reflected input (unencoded)");
    view.check_id = "reflected-input".to_owned();
    view.txns = vec![205];
    tool.apply_scan(2, &ScanUpdate::Issue(Box::new(view)));
    tool.apply_scan(
        3,
        &ScanUpdate::Started {
            check_id: "host-injection".to_owned(),
            name: "Host header injection".to_owned(),
            severity: Severity::Medium,
            context: "header:Host".to_owned(),
        },
    );
    tool
}

fn mark_key(tool: &mut Scanner, pane: usize, row: usize) -> crate::scry::marks::Toggle {
    tool.panes.set_focus(pane);
    match pane {
        TASKS => tool.sel_task = row,
        _ => tool.sel_issue = row,
    }
    let before = tool.marks.clone();
    tool.mark(&mut ToolCx::new(None));
    let key = match pane {
        TASKS => MarkKey::Task(tool.tasks[row].id),
        _ => MarkKey::Issue(tool.issues[row].id),
    };
    match (before.slot(&key), tool.marks.slot(&key)) {
        (None, Some(s)) => crate::scry::marks::Toggle::Marked(s),
        (Some(_), None) => crate::scry::marks::Toggle::Unmarked,
        _ => crate::scry::marks::Toggle::Full,
    }
}

#[test]
fn marks_toggle_promote_refuse_and_prune() {
    use crate::scry::marks::{Slot, Toggle};
    let mut tool = markable();
    assert_eq!(mark_key(&mut tool, ISSUES, 0), Toggle::Marked(Slot::A));
    // It moved down.
    assert_eq!(tool.sel_issue, 1);
    assert_eq!(mark_key(&mut tool, ISSUES, 1), Toggle::Marked(Slot::B));
    // A third is refused, with the reason.
    let mut cx = ToolCx::new(None);
    tool.panes.set_focus(TASKS);
    tool.sel_task = 0;
    tool.mark(&mut cx);
    assert!(matches!(
        cx.take_requests().as_slice(),
        [AppRequest::Toast(t, _)] if t == "Compare takes two · unmark one"
    ));
    assert_eq!(tool.marked(), 2);
    // Unmarking A promotes B.
    assert_eq!(mark_key(&mut tool, ISSUES, 0), Toggle::Unmarked);
    assert_eq!(
        tool.mark_slot(MarkKey::Issue(tool.issues[1].id)),
        Some(Slot::A)
    );
    // A scan with no issue has nothing recorded to compare.
    let mut cx = ToolCx::new(None);
    tool.panes.set_focus(TASKS);
    tool.sel_task = 2;
    tool.mark(&mut cx);
    assert!(matches!(
        cx.take_requests().as_slice(),
        [AppRequest::Toast(t, _)] if t == "nothing recorded for this scan to compare"
    ));
    // A scan with an issue compares that issue's evidence.
    assert_eq!(mark_key(&mut tool, TASKS, 0), Toggle::Marked(Slot::B));
    // Clear finished: scan 1 and its issue go, the mark with them; the
    // running scan's issue keeps its mark (by id, not index).
    tool.clear_finished();
    assert_eq!(tool.marked(), 1);
    assert_eq!(tool.issues.len(), 1);
    assert_eq!(
        tool.mark_slot(MarkKey::Issue(tool.issues[0].id)),
        Some(Slot::A)
    );
}

fn summary(id: i64, status: u16) -> HistorySummary {
    let started = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    HistorySummary {
        id: HistoryId(id),
        source: ToolSource::Scanner,
        exchange_id: None,
        started,
        completed: None,
        timings: EntryTimings::default(),
        client_addr: None,
        scheme: hexe_core::net::Scheme::Https,
        host: "shop.test".into(),
        port: 443,
        method: "GET".into(),
        url: "/item?id=1".into(),
        http_version: Some("HTTP/1.1".into()),
        status: Some(status),
        request_len: 0,
        response_len: None,
        mime: None,
        media_type: None,
        title: None,
        has_params: true,
        tls: true,
        outcome: HistoryOutcome::Completed,
        error: None,
        request_truncated: false,
        response_truncated: false,
        oversize: false,
        comment: None,
        highlight: None,
        uuid: None,
        parent_id: None,
        origin_ref: None,
        session_id: None,
        listener_port: None,
        rewritten_by: None,
        wire: Default::default(),
        tags: Vec::new(),
    }
}

fn record(id: i64, status: u16, body: &str) -> Box<HistoryRecord> {
    let req = format!("GET /item?id={body} HTTP/1.1\r\nHost: shop.test\r\n\r\n");
    let resp = format!("HTTP/1.1 {status} X\r\nContent-Type: text/plain\r\n\r\n{body}\n");
    Box::new(HistoryRecord {
        summary: summary(id, status),
        request: HttpMessage::request(req.into_bytes()),
        response: Some(HttpMessage::response(resp.into_bytes())),
        request_original: None,
    })
}

/// The Scanner shown in an app, with [`markable`] results, the Issues list
/// focused and Scry's history loads answered by request ids 101, 102, ….
fn scanner_app(w: u16, h: u16) -> App {
    let mut s = AppState::new(Keymap::defaults().unwrap_or_else(|e| panic!("{e}")));
    let mut tool = markable();
    tool.panes.set_focus(ISSUES);
    s.tools[ToolId::Scanner.index()] = Box::new(tool);
    s.apply(Action::SelectTab(ToolId::Scanner.tab()));
    s.scry_fake_loads = Some(100);
    let mut app = App::with_state(s, w, h);
    app.settle();
    app
}

fn loaded(app: &mut App, request: RequestId, result: Result<Option<Box<HistoryRecord>>, String>) {
    app.state
        .handle_notice(EngineNotice::HistoryRecord { request, result });
    app.settle();
}

fn scry(app: &App) -> &crate::scry::ScryOverlay {
    app.state
        .scry
        .as_deref()
        .unwrap_or_else(|| panic!("Scry is not open: {}", app.screen()))
}

#[test]
fn two_marked_issues_open_scry_and_fill_both_sides() {
    let mut app = scanner_app(120, 40);
    app.act(Action::Scanner(crate::action::ScannerCmd::Mark));
    app.act(Action::Scanner(crate::action::ScannerCmd::Mark));
    assert_eq!(app.toast(), "Marked B · Ctrl+F12 compares A and B");
    // The status hints while rows are marked (past the toast).
    app.tick(30_000);
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("Issues (2) · 2 marked"), "{screen}");
    assert!(screen.contains("^F12 compare"), "the status hint: {screen}");
    // `scanner.mark` is `m` (provisional, QC3; not `space`, the Space
    // menu), so its hint is drawn too.
    assert!(screen.contains("m mark/unmark"), "{screen}");
    assert_screen!(app, "scanner_marked");
    app.keys("ctrl+f12");
    // Loading until the records arrive.
    assert!(matches!(
        scry(&app).state(),
        crate::scry::ScryState::Loading
    ));
    assert!(
        app.screen().contains("Loading from history"),
        "{}",
        app.screen()
    );
    loaded(&mut app, 102, Ok(Some(record(205, 403, "bob"))));
    assert!(matches!(
        scry(&app).state(),
        crate::scry::ScryState::Loading
    ));
    loaded(&mut app, 101, Ok(Some(record(204, 200, "alice"))));
    let s = scry(&app);
    assert_eq!(s.a.label, "Scan #1 Path traversal (Unix) · issue 1 · 200");
    assert_eq!(
        s.b.label,
        "Scan #2 Reflected input (unencoded) · issue 1 · 403"
    );
    assert!(s.view().is_some(), "{:?}", s.state());
    assert_eq!(s.part(), crate::scry::ScryPart::Response);
    // The request diff too.
    app.keys("tab");
    assert!(scry(&app).view().is_some());
    // Marks stay after Scry closes.
    app.keys("esc");
    assert!(app.screen().contains("2 marked"), "{}", app.screen());
}

#[test]
fn one_mark_compares_with_the_selected_row() {
    let mut app = scanner_app(120, 40);
    // Mark issue 1 (A); the selection moves to issue 2.
    app.act(Action::Scanner(crate::action::ScannerCmd::Mark));
    app.keys("ctrl+f12");
    assert_eq!(app.toast(), "Comparing marked A with the selected row");
    let s = scry(&app);
    assert!(s.a.label.starts_with("Scan #1 "), "{}", s.a.label);
    assert!(s.b.label.starts_with("Scan #2 "), "{}", s.b.label);
}

#[test]
fn no_marks_say_how_to_mark() {
    let mut app = scanner_app(80, 24);
    app.keys("ctrl+f12");
    assert!(app.state.scry.is_none());
    assert_eq!(app.toast(), "Mark two rows (m) to compare");
}

#[test]
fn a_failed_load_is_an_inline_state() {
    let mut app = scanner_app(80, 24);
    app.act(Action::Scanner(crate::action::ScannerCmd::Mark));
    app.act(Action::Scanner(crate::action::ScannerCmd::Mark));
    app.keys("ctrl+f12");
    loaded(&mut app, 101, Ok(None));
    loaded(&mut app, 102, Err("database is locked".to_owned()));
    assert!(matches!(
        scry(&app).state(),
        crate::scry::ScryState::LoadFailed { .. }
    ));
    let screen = app.screen();
    assert!(screen.contains("Could not load A or B"), "{screen}");
    assert!(screen.contains("A: no longer in history"), "{screen}");
    assert!(screen.contains("B: database is locked"), "{screen}");
    // It still closes.
    app.keys("esc");
    assert!(app.state.scry.is_none());
}

#[test]
fn marked_rows_snapshot_80x24() {
    let mut app = scanner_app(80, 24);
    app.act(Action::Scanner(crate::action::ScannerCmd::Mark));
    app.act(Action::Scanner(crate::action::ScannerCmd::Mark));
    app.tick(30_000);
    app.settle();
    assert_screen!(app, "scanner_marked");
}

#[test]
fn the_row_menu_marks_for_the_mouse() {
    let tool = markable();
    let menu = tool
        .context_menu(&MenuTarget::Keyboard)
        .unwrap_or_else(|| panic!("no menu"));
    let labels: Vec<String> = menu
        .entries()
        .iter()
        .filter_map(|e| match e {
            Entry::Item(i) => Some(i.label.clone()),
            _ => None,
        })
        .collect();
    assert!(
        labels.iter().any(|l| l == "Mark as A to compare"),
        "{labels:?}"
    );
}
