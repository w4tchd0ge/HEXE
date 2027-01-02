//! SC5 evidence strips (`docs/ux/scanner-params.md` §4–§5, QA-2642): the
//! pair strip, the b-vs-a diff with dynamic lines marked, the step strip and
//! its marker thread, and `scanner.evidence_diff` refusing a non-pair issue
//! with a reason. Keyboard through `Action`, mouse through the hit map.

use hexe_core::history::{
    EntryTimings, HistoryId, HistoryOutcome, HistoryRecord, HistorySummary, ToolSource,
};
use hexe_core::http::HttpMessage;
use hexe_core::scanner::{TaskBook, TaskState as CoreState};

use super::q5_tests::{get_request, spec};
use super::tests::{draw_tool, issue_view, render_cx};
use super::*;
use crate::action::{Action, ScannerCmd};
use crate::engine::notice::ScanEvidenceLoc;
use crate::engine::ScanUpdate;
use crate::hit::{HitMap, HitTarget};
use crate::tools::{AppRequest, ToolCx, ToolView};

/// A row `id` answering `status` with `body` (a `step:` origin when given).
fn row(id: i64, status: u16, body: &str, step: Option<&str>) -> HistoryRecord {
    let summary = HistorySummary {
        id: HistoryId(id),
        source: ToolSource::Scanner,
        exchange_id: None,
        started: std::time::UNIX_EPOCH,
        completed: None,
        timings: EntryTimings::default(),
        client_addr: None,
        scheme: hexe_core::net::Scheme::Http,
        host: "127.0.0.1".into(),
        port: 9000,
        method: "GET".into(),
        url: "/search".into(),
        http_version: Some("HTTP/1.1".into()),
        status: Some(status),
        request_len: 0,
        response_len: None,
        mime: None,
        media_type: None,
        title: None,
        has_params: true,
        tls: false,
        outcome: HistoryOutcome::Completed,
        error: None,
        request_truncated: false,
        response_truncated: false,
        oversize: false,
        comment: None,
        highlight: None,
        uuid: None,
        parent_id: None,
        origin_ref: step.map(|s| format!("scan:1/check:x/step:{s}")),
        session_id: None,
        listener_port: None,
        rewritten_by: None,
        wire: Default::default(),
        tags: Vec::new(),
    };
    let resp = format!("HTTP/1.1 {status} X\r\n\r\n{body}");
    HistoryRecord {
        summary,
        request: HttpMessage::request(b"GET /search?q=x HTTP/1.1\r\n\r\n".to_vec()),
        response: Some(HttpMessage::response(resp.into_bytes())),
        request_original: None,
    }
}

/// A matched task of `check` with one issue over `txns` (evidence in the
/// last), the Issues list focused.
fn tool_with(check: &str, txns: Vec<i64>, payload: &str) -> Scanner {
    let mut book = TaskBook::new();
    let t = book.create(spec(get_request(), "q", "param.value", check), None, 0);
    book.update(&t.id, |t| {
        t.state = CoreState::Matched;
        t.issues = 1;
    });
    let mut tool = Scanner::default();
    if let Some(task) = book.tasks().first() {
        tool.apply_scan(1, &ScanUpdate::Task(Box::new(task.clone())));
    }
    let mut v = issue_view("Issue");
    v.check_id = check.into();
    v.payload = payload.into();
    v.primary = txns.last().map(|t| ScanEvidenceLoc {
        txn: *t,
        side: hexe_core::findings::Side::Response,
        range: 0..1,
    });
    v.txns = txns;
    tool.apply_scan(1, &ScanUpdate::Issue(Box::new(v)));
    let _ = tool.panes.set_focus(DETAIL);
    tool
}

fn pair_tool() -> Scanner {
    let mut tool = tool_with("boolean-differential", vec![40, 41, 42], "hexeFALSE");
    tool.strip_with(vec![
        row(40, 200, "rows\nt: 1\none\ntwo", None),
        row(41, 200, "rows\nt: 2\none\ntwo", None),
        row(42, 200, "rows\nt: 3", None),
    ]);
    tool
}

fn toasts(cx: &mut ToolCx) -> Vec<String> {
    cx.take_requests()
        .into_iter()
        .filter_map(|r| match r {
            AppRequest::Toast(t, _) => Some(t),
            _ => None,
        })
        .collect()
}

#[test]
fn a_pair_issue_shows_baseline_a_b_and_their_words() {
    let tool = pair_tool();
    let s = tool.strip().unwrap_or_else(|| panic!("no strip"));
    assert!(s.is_pair());
    let labels: Vec<&str> = s.stops.iter().map(|x| x.label.as_str()).collect();
    assert_eq!(labels, ["baseline", "a", "b"]);
    assert_eq!(s.a_like_baseline(), Some(true));
    assert_eq!(s.b_differs(), Some(true));
    let screen = draw_tool(&tool, 140, 30);
    assert!(screen.contains("hexeTRUE"), "{screen}");
    assert!(screen.contains("same as baseline"), "{screen}");
    assert!(screen.contains("▸ diff"), "{screen}");
}

#[test]
fn evidence_diff_toggles_the_b_against_a_view_and_esc_leaves_it() {
    let mut tool = pair_tool();
    let mut cx = ToolCx::at(None, std::time::Instant::now());
    tool.handle(&Action::Scanner(ScannerCmd::EvidenceDiff), &mut cx);
    assert!(toasts(&mut cx).is_empty());
    let screen = draw_tool(&tool, 140, 30);
    assert!(screen.contains("b against a"), "{screen}");
    assert!(screen.contains("ignored as dynamic"), "{screen}");
    assert!(screen.contains("~ t: 2"), "{screen}");
    assert!(screen.contains("- one"), "{screen}");
    tool.handle(&Action::Cancel, &mut cx);
    assert!(tool.strip().is_some_and(|s| s.diff.is_none()));
}

#[test]
fn evidence_diff_on_a_non_pair_issue_says_why() {
    let mut tool = tool_with("reflected-input", vec![30], "<x>");
    let mut cx = ToolCx::at(None, std::time::Instant::now());
    tool.handle(&Action::Scanner(ScannerCmd::EvidenceDiff), &mut cx);
    let t = toasts(&mut cx);
    assert!(
        t.iter().any(|t| t.contains("not a pair")),
        "no reason given: {t:?}"
    );
}

#[test]
fn a_sequence_issue_shows_its_steps_and_the_marker_thread() {
    let mut tool = tool_with("stored-reflection", vec![41, 42], "hexe7Kq2");
    tool.strip_with(vec![
        row(41, 302, "ok", Some("plant")),
        row(42, 200, "hexe7Kq2", Some("read")),
    ]);
    let s = tool.strip().unwrap_or_else(|| panic!("no strip"));
    assert!(!s.is_pair());
    let screen = draw_tool(&tool, 140, 30);
    assert!(screen.contains("step 1 plant · #41"), "{screen}");
    assert!(screen.contains("step 2 read · #42"), "{screen}");
    assert!(screen.contains("planted by #41"), "{screen}");
    assert!(screen.contains("found in #42 response"), "{screen}");
}

#[test]
fn the_strip_stops_and_diff_are_clickable() {
    let tool = pair_tool();
    let km = crate::keymap::Keymap::defaults().unwrap_or_else(|e| panic!("{e}"));
    let theme = crate::theme::Theme::dark();
    let cx = render_cx(&theme, &km);
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 30))
        .unwrap_or_else(|e| panic!("{e}"));
    let mut hits = HitMap::new();
    term.draw(|f| {
        tool.render(
            crate::tools::ToolId::Scanner.tab(),
            f.area(),
            f,
            &mut hits,
            &cx,
        )
    })
    .unwrap_or_else(|e| panic!("{e}"));
    // ST5: the stops are placed as their nodes; the pointer meets their
    // presses (the lowered map).
    let targets: Vec<Action> = hits
        .lowered()
        .filter_map(|(_, t)| match t {
            HitTarget::Button(a) => Some((**a).clone()),
            _ => None,
        })
        .collect();
    assert!(targets.contains(&Action::Scanner(ScannerCmd::StripStop(0))));
    assert!(targets.contains(&Action::Scanner(ScannerCmd::EvidenceDiff)));
}

#[test]
fn clicking_a_stop_shows_that_row() {
    let mut tool = pair_tool();
    let mut cx = ToolCx::at(None, std::time::Instant::now());
    tool.handle(&Action::Scanner(ScannerCmd::StripStop(1)), &mut cx);
    assert_eq!(tool.strip().map(|s| s.at), Some(1));
    assert_eq!(tool.evidence().wants(), Some(HistoryId(41)));
}
