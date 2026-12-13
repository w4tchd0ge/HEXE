//! SC3: late out-of-band hits and Oracle evidence in the Scanner
//! (`docs/ux/scanner-oast.md` §2, §4, §8): the `listening` state word, the
//! `! late` mark on the task and its issue row, the Ran card's late verdict,
//! evidence rows and caveat, `scanner.open_late` and `scanner.open_oracle`.
//! Every keyboard path is an `Action` (no default chords, `keybindings.md`
//! §3.11).

use hexe_core::findings::Severity;
use hexe_core::scanner::{TaskBook, TaskState as CoreState};

use super::q5_tests::{get_request, spec};
use super::tests::{draw_tool, issue_view};
use super::*;
use crate::action::{Action, ScannerCmd};
use crate::engine::notice::ScanOastRow;
use crate::engine::{ScanOastView, ScanUpdate};
use crate::tools::{AppRequest, ToolCx, ToolView};

/// The fixed render clock of the tests (`wall_now`), in Unix ms.
fn now_ms() -> u64 {
    crate::tools::wall_now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0))
}

/// One finished `oob-interaction` task (scan id 7), changed by `f`.
fn oob_task(f: impl FnOnce(&mut hexe_core::scanner::ScanTask)) -> Scanner {
    let mut book = TaskBook::new();
    let t = book.create(
        spec(get_request(), "q", "param.value", "oob-interaction"),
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

/// The Oracle evidence of a late hit 4 min 12 s after the wait.
fn late_view() -> ScanOastView {
    let row = |channel| ScanOastRow {
        channel,
        client: "203.0.113.9".into(),
        label: "c0ffee0000000000000000000000000ab".into(),
        interaction_id: "i-1".into(),
        late_by_ms: Some(252_000),
    };
    ScanOastView {
        late_by_ms: Some(252_000),
        rows: vec![row("dns"), row("http")],
    }
}

/// [`oob_task`] reopened by a late hit: the issue, its interactions and
/// the reopened task, as the engine sends them.
fn late_tool() -> Scanner {
    let mut tool = oob_task(|_| {});
    let mut v = issue_view("External service interaction (out-of-band)");
    v.check_id = "oob-interaction".into();
    v.severity = Severity::Medium;
    v.confidence = 0.95;
    v.matcher = "builtin.callback".into();
    v.txns = vec![31];
    tool.apply_scan(7, &ScanUpdate::Issue(Box::new(v)));
    tool.apply_scan(7, &ScanUpdate::Interactions(Box::new(late_view())));
    let mut task = (**tool.tasks[0].record.as_ref().expect("record")).clone();
    task.state = CoreState::Matched;
    task.issues = 1;
    task.worst = Some(Severity::Medium);
    task.late = 1;
    task.late_ms = Some(now_ms());
    tool.apply_scan(7, &ScanUpdate::Task(Box::new(task)));
    tool
}

fn cmd(tool: &mut Scanner, c: ScannerCmd) -> ToolCx {
    let mut cx = ToolCx::new(None);
    let _ = tool.handle(&Action::Scanner(c), &mut cx);
    cx
}

#[test]
fn a_listening_task_says_so_until_its_window_closes() {
    let tool = oob_task(|t| t.listen_until_ms = Some(now_ms() + 90_000));
    let screen = draw_tool(&tool, 120, 30);
    assert!(
        screen.contains("listening 2m"),
        "state word: no `listening 2m`:\n{screen}"
    );
    assert!(
        screen.contains("listening 2m more"),
        "ran card: no listening line:\n{screen}"
    );
    insta::assert_snapshot!("sc3_listening_120x30", screen);

    // The window has closed: `inconclusive` again, the card says so.
    let closed = oob_task(|t| t.listen_until_ms = Some(now_ms() - 1));
    let screen = draw_tool(&closed, 120, 30);
    assert!(!screen.contains("listening"), "closed window:\n{screen}");
    assert!(
        screen.contains("Listen window closed · nothing arrived"),
        "ran card: no closed-window line:\n{screen}"
    );
    assert!(
        screen.contains("does not mean the target is safe"),
        "ran card: a miss reads as clean:\n{screen}"
    );
}

#[test]
fn a_late_hit_marks_the_task_the_issue_and_the_ran_card() {
    let tool = late_tool();
    let screen = draw_tool(&tool, 120, 30);
    assert!(screen.contains("! late"), "task chip:\n{screen}");
    assert!(screen.contains("· 1 late"), "tasks title:\n{screen}");
    assert!(
        screen.contains("! late · External service"),
        "issue row:\n{screen}"
    );
    assert!(
        screen.contains("the Oracle was called 4 min 12 s after the scan ended"),
        "ran card verdict:\n{screen}"
    );
    assert!(screen.contains("dns"), "evidence rows:\n{screen}");
    assert!(screen.contains("+4m12s"), "evidence time:\n{screen}");
    assert!(
        screen.contains("Late hits are leads."),
        "ran card caveat:\n{screen}"
    );
    insta::assert_snapshot!("sc3_late_120x30", screen);
}

#[test]
fn at_80x24_the_late_mark_keeps_its_bang() {
    let tool = late_tool();
    let screen = draw_tool(&tool, 80, 24);
    assert!(screen.contains("· 1 late"), "title legend:\n{screen}");
    insta::assert_snapshot!("sc3_late_80x24", screen);
}

#[test]
fn open_late_selects_the_late_issue_and_open_oracle_asks_for_its_payload() {
    let mut tool = late_tool();
    assert_eq!(tool.late_unseen(), 1);
    let _ = tool.panes.set_focus(TASKS);
    let _ = cmd(&mut tool, ScannerCmd::OpenLate);
    assert_eq!(tool.panes.focus(), ISSUES, "open_late: focus");
    assert_eq!(tool.late_unseen(), 0, "open_late: seen");
    let mut cx = cmd(&mut tool, ScannerCmd::OpenOracle);
    let asked = cx
        .take_requests()
        .into_iter()
        .any(|r| matches!(r, AppRequest::ShowOastPayload(_)));
    assert!(asked, "open_oracle: no ShowOastPayload request");
}

#[test]
fn open_oracle_on_an_issue_without_interactions_only_says_so() {
    let mut tool = oob_task(|_| {});
    tool.apply_scan(
        7,
        &ScanUpdate::Issue(Box::new(issue_view("Reflected input"))),
    );
    let _ = tool.panes.set_focus(ISSUES);
    let mut cx = cmd(&mut tool, ScannerCmd::OpenOracle);
    assert!(!cx
        .take_requests()
        .into_iter()
        .any(|r| matches!(r, AppRequest::ShowOastPayload(_))));
}

#[test]
fn late_words_read_plainly() {
    assert_eq!(late_words(30_000), "30 s");
    assert_eq!(late_words(252_000), "4 min 12 s");
    assert_eq!(late_words(120_000), "2 min");
    assert_eq!(late_words(7_500_000), "2 h 5 min");
    assert_eq!(late_short(252_000), "+4m12s");
    assert_eq!(late_short(30_000), "+30s");
}
