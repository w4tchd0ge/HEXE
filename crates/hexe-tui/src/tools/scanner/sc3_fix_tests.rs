//! SC3 review round: a listening task keeps its verdict, the no-reply copy
//! names the wait and the listen window, evidence channels read in one
//! order, a check name never becomes a placeholder in the late toast.

use hexe_core::scanner::{TaskBook, TaskState as CoreState};

use super::q5_tests::{get_request, spec};
use super::tests::{draw_tool, issue_view};
use super::*;
use crate::engine::notice::ScanOastRow;
use crate::engine::ScanUpdate;

fn now_ms() -> u64 {
    crate::tools::wall_now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0))
}

/// A finished no-reply `oob-interaction` task (scan 7), changed by `f`.
fn task(f: impl FnOnce(&mut hexe_core::scanner::ScanTask)) -> Scanner {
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
            t.ended_ms = Some(now_ms() - 60_000);
            f(t);
        })
        .expect("task");
    let mut tool = Scanner::default();
    tool.apply_scan(7, &ScanUpdate::Task(Box::new(task)));
    tool
}

/// UX review item 2 (`scanner-oast.md` §2.1 and the width table): at 120
/// cells the tasks pane keeps the State word and the `listening` suffix and
/// sheds Point and Requests first (this replaced the earlier "the suffix
/// sheds, the verdict stays" rule, QA 2026-12-07).
#[test]
fn a_listening_task_keeps_its_state_and_suffix_at_120() {
    let tool = task(|t| t.listen_until_ms = Some(now_ms() + 90_000));
    let screen = draw_tool(&tool, 220, 30);
    assert!(
        screen.contains("inconclusive · listening 2m"),
        "wide: verdict and suffix:\n{screen}"
    );
    let screen = draw_tool(&tool, 120, 30);
    let row = screen
        .lines()
        .find(|l| l.contains("? External"))
        .unwrap_or_default();
    assert!(
        row.contains("inconclusive · listening 2m"),
        "120: the row keeps its state and suffix: {row}"
    );
    assert!(
        !row.contains("param.value q"),
        "120: Point sheds before State: {row}"
    );
}

#[test]
fn a_ten_minute_window_says_its_minutes() {
    let tool = task(|t| t.listen_until_ms = Some(now_ms() + 600_000));
    let screen = draw_tool(&tool, 220, 30);
    assert!(screen.contains("listening 10m"), "{screen}");
}

#[test]
fn the_no_reply_verdict_names_the_wait_and_the_listen_window() {
    let tool = task(|t| t.listen_until_ms = Some(now_ms() + 90_000));
    let screen = draw_tool(&tool, 220, 30);
    let flat: String = screen
        .lines()
        .map(|l| l.trim_matches(|c| c == '│' || c == ' '))
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        flat.contains("saw nothing for 2 probes in 10 s"),
        "wait:\n{screen}"
    );
    assert!(
        flat.contains("HEXE keeps listening for 10 min"),
        "listen window:\n{screen}"
    );
    assert!(
        flat.contains("does not mean the target is safe"),
        "{screen}"
    );
}

#[test]
fn evidence_channels_read_in_one_order() {
    let row = |channel| ScanOastRow {
        channel,
        client: "203.0.113.9".into(),
        label: "c0ffee".into(),
        interaction_id: format!("i-{channel}"),
        late_by_ms: None,
    };
    let one = [row("http"), row("dns"), row("http")];
    let other = [row("dns"), row("http"), row("dns"), row("smtp")];
    assert_eq!(render::oracle_channels(&one), "dns, http");
    assert_eq!(render::oracle_channels(&other), "dns, http, smtp");
}

#[test]
fn braces_in_a_check_name_never_become_placeholders() {
    let mut tool = task(|_| {});
    let mut v = issue_view("Probe {scanner.rerun} {proxy.listener}");
    v.check_id = "oob-interaction".into();
    tool.apply_scan(7, &ScanUpdate::Issue(Box::new(v)));
    let text = tool.late_toast(7, 30_000);
    assert!(
        text.contains("Probe (scanner.rerun) (proxy.listener)"),
        "{text}"
    );
    // The toast's own key placeholder is kept.
    assert!(text.ends_with("{scanner.open_late}"), "{text}");
    assert_eq!(no_placeholders("a{b}c"), "a(b)c");
}
