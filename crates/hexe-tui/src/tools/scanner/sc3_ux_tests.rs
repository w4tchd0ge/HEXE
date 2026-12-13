//! SC3 UX review round (`scanner-oast.md` "UX review (SC3)"): the
//! `listening` suffix kept at 120x30, the hint row, `Matched · late` on the
//! Ran card, the caveat under `Note` with a hanging indent, a realistic
//! point value, and the 200x60, 16-colour and `none` snapshots.

use hexe_core::findings::Severity;
use hexe_core::http::HttpMessage;
use hexe_core::scanner::{TaskBook, TaskState as CoreState};

use super::q5_tests::{lens_app_with, spec};
use super::tests::{draw_tool, issue_view};
use super::*;
use crate::engine::notice::ScanOastRow;
use crate::engine::{ScanOastView, ScanUpdate};

pub(super) fn now_ms() -> u64 {
    crate::tools::wall_now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0))
}

/// `GET /search?q=widgets`: a value the out-of-band checks accept.
pub(super) fn widgets() -> HttpMessage {
    HttpMessage::request(b"GET /search?q=widgets HTTP/1.1\r\nHost: 127.0.0.1:9000\r\n\r\n".to_vec())
}

/// A finished no-reply `oob-interaction` task (scan 7), changed by `f`.
pub(super) fn task(f: impl FnOnce(&mut hexe_core::scanner::ScanTask)) -> Scanner {
    let mut book = TaskBook::new();
    let t = book.create(
        spec(widgets(), "q", "param.value", "oob-interaction"),
        None,
        0,
    );
    let task = book
        .update(&t.id, |t| {
            t.state = CoreState::Inconclusive {
                reason: "no out-of-band interaction within 10 s · a miss does not mean the \
                         target is safe"
                    .into(),
            };
            t.requests_sent = 2;
            t.ended_ms = Some(now_ms() - 300_000);
            f(t);
        })
        .expect("task");
    let mut tool = Scanner::default();
    tool.apply_scan(7, &ScanUpdate::Task(Box::new(task)));
    tool
}

/// [`task`] reopened by a late hit 4 min 12 s after the wait.
pub(super) fn late() -> Scanner {
    let mut tool = task(|_| {});
    let mut v = issue_view("External service interaction (out-of-band)");
    v.check_id = "oob-interaction".into();
    v.severity = Severity::Medium;
    v.confidence = 0.95;
    v.matcher = "builtin.callback".into();
    v.txns = vec![31];
    tool.apply_scan(7, &ScanUpdate::Issue(Box::new(v)));
    let row = |channel| ScanOastRow {
        channel,
        client: "203.0.113.9".into(),
        label: "c0ffee0000000000000000000000000ab".into(),
        interaction_id: format!("i-{channel}"),
        late_by_ms: Some(252_000),
    };
    let view = ScanOastView {
        late_by_ms: Some(252_000),
        rows: vec![row("dns"), row("http")],
    };
    tool.apply_scan(7, &ScanUpdate::Interactions(Box::new(view)));
    let mut rec = (**tool.tasks[0].record.as_ref().expect("record")).clone();
    rec.state = CoreState::Matched;
    rec.issues = 1;
    rec.worst = Some(Severity::Medium);
    rec.late = 1;
    rec.late_ms = Some(now_ms());
    tool.apply_scan(7, &ScanUpdate::Task(Box::new(rec)));
    tool
}

#[test]
fn at_120x30_a_listening_task_keeps_its_state_and_suffix() {
    let tool = task(|t| t.listen_until_ms = Some(now_ms() + 90_000));
    let screen = draw_tool(&tool, 120, 30);
    let row = screen
        .lines()
        .find(|l| l.contains("? External"))
        .unwrap_or_default();
    assert!(row.contains("inconclusive · listening 2m"), "row: {row}");
    assert!(
        screen.contains("Out-of-band checks listen for 10 min after a scan."),
        "hint row:\n{screen}"
    );
    assert!(screen.contains("q = widgets"), "point value:\n{screen}");
    insta::assert_snapshot!("sc3ux_listening_120x30", screen);
}

#[test]
fn a_late_card_says_matched_late_and_hangs_its_note() {
    let tool = late();
    let screen = draw_tool(&tool, 120, 30);
    assert!(
        screen.contains("Matched · late · the Oracle was called 4 min 12 s after the scan ended"),
        "result:\n{screen}"
    );
    // The lens card has no frame: its labels start the line.
    let label = |s: &str, l: &str| s.lines().any(|x| x.starts_with(l));
    assert!(label(&screen, "Note "), "caveat label:\n{screen}");
    assert!(
        !label(&screen, "Oracle "),
        "no reused Oracle label:\n{screen}"
    );
    insta::assert_snapshot!("sc3ux_late_120x30", screen);
    // 80x24: the caveat wraps; its second line hangs under the text.
    let narrow = draw_tool(&tool, 80, 24);
    let lines: Vec<&str> = narrow.lines().collect();
    let at = lines
        .iter()
        .position(|l| l.starts_with("Note "))
        .unwrap_or_else(|| panic!("no Note line:\n{narrow}"));
    let next = lines.get(at + 1).copied().unwrap_or_default();
    assert!(
        next.starts_with("│\u{2800}              leads.") || next.contains("               leads."),
        "hanging indent: {next}"
    );
    insta::assert_snapshot!("sc3ux_late_80x24", narrow);
}

#[test]
fn snapshot_late_200x60() {
    insta::assert_snapshot!("sc3ux_late_200x60", draw_tool(&late(), 200, 60));
}

#[test]
fn snapshot_late_and_listening_c16_and_none() {
    let mut app = lens_app_with(late(), 120, 40, true);
    app.settle();
    insta::assert_snapshot!(
        "sc3ux_late_lens_120x40_c16",
        app.styled_at(crate::theme::Depth::C16)
    );
    insta::assert_snapshot!(
        "sc3ux_late_lens_120x40_none",
        app.styled_at(crate::theme::Depth::None)
    );
    let mut app = lens_app_with(
        task(|t| t.listen_until_ms = Some(now_ms() + 90_000)),
        120,
        40,
        true,
    );
    app.settle();
    insta::assert_snapshot!(
        "sc3ux_listening_lens_120x40_none",
        app.styled_at(crate::theme::Depth::None)
    );
}
