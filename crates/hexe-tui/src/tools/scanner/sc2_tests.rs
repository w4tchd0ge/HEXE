//! SC2 (tests first): the Issues list per `IssueBook` key, occurrences, the
//! active/passive source filter, the passive Seen card, Clear passive, the
//! retroactive sweep, inconclusive copy, the `[scanner] passive` key and the
//! practice state check (`docs/ux/scanner-issues.md`, plan §3 SC2, §16).
//!
//! Every keyboard path goes through an `Action` (the spec chooses no
//! default chords: `keybindings.md` §3.11), every mouse path through the
//! rendered hit map. Failures name their reason (`row model`, `chip`,
//! `filter`, `expand`, `open`, `seen card`, `clear`, `sweep`,
//! `inconclusive`, `palette`, `mouse`, `config`, `practice`).

use hexe_core::findings::{Severity, Side};
use hexe_core::history::HistoryId;
use hexe_core::net::{Scheme, Target};
use hexe_core::scanner::{TaskBook, TaskState as CoreState};

use super::form::Field;
use super::q5_tests::{get_request, lens_app_with, spec};
use super::tests::{draw_tool, issue_view};
use super::*;
use crate::action::{Action, ScannerCmd};
use crate::engine::notice::ScanEvidenceLoc;
use crate::engine::{ScanIssueView, ScanUpdate};
use crate::hit::HitTarget;
use crate::testkit::{App, RealEngine};
use crate::tools::Modal as _;
use crate::tools::{AppRequest, ToolCx, ToolView};

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

/// Two matched tasks of the same check at the same point (`reflected-input`
/// on `q`, live scan ids 7 and 8): one flaw, two runs.
fn two_runs_book() -> TaskBook {
    let mut book = TaskBook::new();
    for _ in 0..2 {
        let t = book.create(
            spec(get_request(), "q", "param.value", "reflected-input"),
            None,
            0,
        );
        book.update(&t.id, |t| {
            t.state = CoreState::Matched;
            t.requests_sent = 6;
            t.issues = 1;
            t.worst = Some(Severity::Medium);
        });
    }
    book
}

/// An active issue of `reflected-input` with evidence in `txn`.
fn reflected(txn: i64, confidence: f64, payload: &str) -> ScanIssueView {
    let mut v = issue_view("Reflected input");
    v.check_id = "reflected-input".into();
    v.severity = Severity::Medium;
    v.confidence = confidence;
    v.txns = vec![txn];
    v.payload = payload.into();
    v
}

/// A passive issue (`hsts-missing`, seen in row 31).
fn hsts() -> ScanIssueView {
    let mut v = issue_view("HSTS missing");
    v.check_id = "hsts-missing".into();
    v.severity = Severity::Low;
    v.confidence = 1.0;
    v.context = "header.name".into();
    v.matcher = "signature".into();
    v.origin_ref = "passive/hsts-missing".into();
    v.txns = vec![31];
    v
}

fn shop() -> Target {
    Target::new(Scheme::Https, "shop.test", 443)
}

/// The same flaw from two runs (txn 21 at 0.60, txn 22 at 0.90), focus on
/// the Issues pane.
fn two_runs() -> Scanner {
    let mut tool = Scanner::default();
    let book = two_runs_book();
    for (scan, task) in [7u64, 8].into_iter().zip(book.tasks()) {
        tool.apply_scan(scan, &ScanUpdate::Task(Box::new(task.clone())));
    }
    tool.apply_scan(7, &ScanUpdate::Issue(Box::new(reflected(21, 0.6, "<x>"))));
    tool.apply_scan(8, &ScanUpdate::Issue(Box::new(reflected(22, 0.9, "<svg"))));
    let _ = tool.panes.set_focus(ISSUES);
    tool
}

/// [`two_runs`] plus one passive issue.
fn mixed() -> Scanner {
    let mut tool = two_runs();
    tool.apply_passive_issue(shop(), hsts());
    tool
}

/// Lines of `screen` holding `needle`.
fn lines_with<'a>(screen: &'a str, needle: &str) -> Vec<&'a str> {
    screen.lines().filter(|l| l.contains(needle)).collect()
}

/// The Issues pane of a classic two-pane `screen`: every line from the
/// title's row down, cut at the title's left border column (QA-2609.2).
fn issues_pane(screen: &str) -> String {
    let lines: Vec<&str> = screen.lines().collect();
    let Some((row, col)) = lines.iter().enumerate().find_map(|(r, l)| {
        let chars: Vec<char> = l.chars().collect();
        let needle: Vec<char> = "Issues (".chars().collect();
        chars
            .windows(needle.len())
            .position(|w| w == needle.as_slice())
            .map(|c| (r, c))
    }) else {
        panic!("filter: no Issues pane title:\n{screen}");
    };
    // The pane starts right of the lens separator before the title's rule
    // (`│━ ▸ Issues`, `│─ Issues`).
    let from = lines[row]
        .chars()
        .take(col)
        .collect::<Vec<_>>()
        .iter()
        .rposition(|c| *c == '│')
        .map_or(0, |at| at + 1);
    lines[row..]
        .iter()
        .map(|l| l.chars().skip(from).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

/// True when some line holds the whitespace token `a` directly followed by
/// token `b` (`act` then `2`).
fn token_pair(screen: &str, a: &str, b: &str) -> bool {
    screen.lines().any(|l| {
        let t: Vec<&str> = l.split_whitespace().collect();
        t.windows(2).any(|w| w[0] == a && w[1] == b)
    })
}

fn cmd(tool: &mut Scanner, c: ScannerCmd) -> ToolCx {
    let mut cx = ToolCx::new(None);
    let _ = tool.handle(&Action::Scanner(c), &mut cx);
    cx
}

fn toasts(cx: &mut ToolCx) -> Vec<String> {
    cx.take_requests()
        .into_iter()
        .filter_map(|r| match r {
            AppRequest::Toast(t, _) | AppRequest::ToastWithKeys(t, _) => Some(t),
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------------------
// §1–§2: one row per key
// ---------------------------------------------------------------------------

#[test]
fn the_same_flaw_from_two_runs_is_one_row() {
    let tool = two_runs();
    assert_eq!(
        tool.issues().len(),
        1,
        "row model: two occurrences of one IssueBook key are listed as {} rows",
        tool.issues().len()
    );
}

#[test]
fn a_row_shows_the_highest_confidence_its_source_word_and_count() {
    let screen = draw_tool(&two_runs(), 140, 30);
    let rows = lines_with(&screen, "Reflected input");
    assert!(
        rows.iter().any(|l| l.contains(" 90 ")),
        "row model: the row does not show the highest confidence (90): {rows:?}"
    );
    assert!(
        token_pair(&screen, "act", "2") || token_pair(&screen, "active", "2"),
        "chip: no `act` source word followed by the count 2:\n{screen}"
    );
}

#[test]
fn a_lone_occurrence_reads_as_a_dot() {
    let mut tool = Scanner::default();
    let book = two_runs_book();
    tool.apply_scan(7, &ScanUpdate::Task(Box::new(book.tasks()[0].clone())));
    tool.apply_scan(7, &ScanUpdate::Issue(Box::new(reflected(21, 0.6, "<x>"))));
    let screen = draw_tool(&tool, 140, 30);
    assert!(
        token_pair(&screen, "act", "·") || token_pair(&screen, "active", "·"),
        "chip: a single occurrence is not shown as `·`:\n{screen}"
    );
}

#[test]
fn rows_sort_by_severity_then_confidence() {
    let mut tool = Scanner::default();
    let book = two_runs_book();
    tool.apply_scan(7, &ScanUpdate::Task(Box::new(book.tasks()[0].clone())));
    let mut low = issue_view("Low thing");
    low.check_id = "low-thing".into();
    low.severity = Severity::Low;
    low.confidence = 0.95;
    let mut high = issue_view("High thing");
    high.check_id = "high-thing".into();
    high.severity = Severity::High;
    high.confidence = 0.6;
    tool.apply_scan(7, &ScanUpdate::Issue(Box::new(low)));
    tool.apply_scan(7, &ScanUpdate::Issue(Box::new(high)));
    let screen = draw_tool(&tool, 140, 30);
    let at = |s: &str| screen.find(s).unwrap_or(usize::MAX);
    assert!(
        at("High thing") < at("Low thing"),
        "row model: rows are not ordered severity first:\n{screen}"
    );
}

#[test]
fn a_passive_issue_is_a_row_with_the_passive_word() {
    let tool = mixed();
    assert_eq!(
        tool.issues().len(),
        2,
        "row model: the passive issue is not a row of its own"
    );
    let screen = draw_tool(&tool, 140, 30);
    let rows = lines_with(&screen, "HSTS missing");
    assert!(
        rows.iter()
            .any(|l| l.split_whitespace().any(|t| t == "pas" || t == "passive")),
        "chip: the passive row has no `pas` word: {rows:?}\n{screen}"
    );
}

#[test]
fn at_80_columns_the_chip_is_one_letter_never_absent() {
    let screen = draw_tool(&mixed(), 80, 24);
    let active = lines_with(&screen, "Reflected");
    let passive = lines_with(&screen, "HSTS");
    assert!(
        active
            .iter()
            .any(|l| l.split_whitespace().any(|t| t == "A")),
        "chip: no `A` on the active row at 80×24: {active:?}\n{screen}"
    );
    assert!(
        passive
            .iter()
            .any(|l| l.split_whitespace().any(|t| t == "P")),
        "chip: no `P` on the passive row at 80×24: {passive:?}\n{screen}"
    );
    // The lens names the legend word on the context line's chip.
    let screen = lens_app_with(mixed(), 80, 24).screen();
    assert!(
        screen.contains("source: all"),
        "chip: the context line does not name the legend word `source: all`:\n{screen}"
    );
}

// ---------------------------------------------------------------------------
// §2.1: occurrences
// ---------------------------------------------------------------------------

#[test]
fn expand_lists_the_occurrences_and_collapse_hides_them() {
    let mut tool = two_runs();
    cmd(&mut tool, ScannerCmd::IssueExpand);
    let screen = draw_tool(&tool, 140, 30);
    assert!(
        screen.contains('▾') && screen.contains("#21") && screen.contains("#22"),
        "expand: the occurrences #21 and #22 are not listed under the row:\n{screen}"
    );
    cmd(&mut tool, ScannerCmd::IssueCollapse);
    let screen = draw_tool(&tool, 140, 30);
    assert!(
        !screen.contains("#21"),
        "expand: collapse left the occurrences on screen:\n{screen}"
    );
}

#[test]
fn opening_a_row_opens_its_best_occurrence() {
    let mut tool = two_runs();
    cmd(&mut tool, ScannerCmd::Open);
    assert_eq!(
        tool.evidence.wants(),
        Some(HistoryId(22)),
        "open: the row did not open its best occurrence (txn 22 at 0.90)"
    );
}

#[test]
fn opening_an_occurrence_opens_that_one() {
    let mut tool = two_runs();
    cmd(&mut tool, ScannerCmd::IssueExpand);
    // The children are in best-first order: #22, then #21.
    let mut cx = ToolCx::new(None);
    tool.move_selection(1, &mut cx);
    tool.move_selection(1, &mut cx);
    cmd(&mut tool, ScannerCmd::Open);
    assert_eq!(
        tool.evidence.wants(),
        Some(HistoryId(21)),
        "open: Enter on the second occurrence did not open txn 21"
    );
}

// ---------------------------------------------------------------------------
// §3: the source filter
// ---------------------------------------------------------------------------

#[test]
fn source_next_cycles_all_active_passive() {
    // The lens says the filter on the context line's chip (UX should-fix 1).
    let mut app = lens_app_with(mixed(), 140, 30);
    for want in ["source: active", "source: passive", "source: all"] {
        app.act(Action::Scanner(ScannerCmd::SourceNext));
        let screen = app.screen();
        assert!(
            screen.contains(want),
            "filter: after source_next the chip does not read `{want}`:\n{screen}"
        );
    }
}

#[test]
fn the_filter_hides_rows_and_the_title_counts_them() {
    let mut tool = mixed();
    cmd(&mut tool, ScannerCmd::SourcePassive);
    let screen = draw_tool(&tool, 140, 30);
    assert!(
        screen.contains("Issues (1 of 2)"),
        "filter: the title does not say `Issues (1 of 2)`:\n{screen}"
    );
    // QA-2609.2: the filter hides issue rows only (§3); the Scan tasks pane
    // still names its tasks' check, so look inside the Issues pane.
    let issues = issues_pane(&screen);
    assert!(
        issues.contains("HSTS missing") && lines_with(&issues, "Reflected input").is_empty(),
        "filter: `passive` still lists the active row:\n{issues}"
    );
    assert!(
        !lines_with(&screen, "Reflected input").is_empty(),
        "filter: the Scan tasks pane lost its task (a view filter, never a delete):\n{screen}"
    );
    cmd(&mut tool, ScannerCmd::SourceAll);
    // The lens says the filter on the context line's chip.
    let screen = lens_app_with(tool, 140, 30).screen();
    assert!(
        screen.contains("source: all") && screen.contains("Reflected input"),
        "filter: `all` does not show every row again:\n{screen}"
    );
}

#[test]
fn a_filter_that_hides_everything_says_so() {
    let mut tool = two_runs();
    cmd(&mut tool, ScannerCmd::SourcePassive);
    let screen = draw_tool(&tool, 140, 30);
    assert!(
        screen.contains("No passive issues."),
        "filter: no `No passive issues.` empty state:\n{screen}"
    );
}

// ---------------------------------------------------------------------------
// §4: passive detail and menu
// ---------------------------------------------------------------------------

/// [`mixed`] with the passive row selected.
fn passive_selected() -> Scanner {
    let mut tool = mixed();
    cmd(&mut tool, ScannerCmd::SourcePassive);
    tool
}

#[test]
fn a_passive_row_shows_the_seen_card() {
    let tool = passive_selected();
    let screen = draw_tool(&tool, 140, 40);
    assert!(
        screen.contains("Seen in #31"),
        "seen card: no `Seen in #31`:\n{screen}"
    );
    assert!(
        screen.contains("no request was sent"),
        "seen card: it does not say `no request was sent`:\n{screen}"
    );
}

#[test]
fn rerun_is_disabled_on_a_passive_row_with_its_reason() {
    let tool = passive_selected();
    let menu = tool
        .context_menu(&crate::menu::MenuTarget::Keyboard)
        .expect("seen card: no menu on the passive row");
    for c in [ScannerCmd::Rerun, ScannerCmd::RerunEdit] {
        let item = menu
            .item(&Action::Scanner(c))
            .unwrap_or_else(|| panic!("seen card: the passive row's menu has no {c:?} row"));
        assert_eq!(
            item.disabled,
            Some("passive · seen, not sent"),
            "seen card: {c:?} is not disabled with `passive · seen, not sent`"
        );
    }
}

#[test]
fn clear_passive_asks_then_clears_only_passive_rows() {
    let mut tool = mixed();
    let mut cx = cmd(&mut tool, ScannerCmd::ClearPassive);
    let d = match cx.take_requests().as_slice() {
        [AppRequest::Confirm(d)] => d.clone(),
        other => panic!("clear: clear_passive did not ask first: {other:?}"),
    };
    assert!(
        d.message.join(" ").contains("Clear 1 passive issues?")
            || d.title.contains("Clear 1 passive issues?"),
        "clear: the dialog does not ask `Clear 1 passive issues?`: {d:?}"
    );
    assert_eq!(tool.issues().len(), 2, "clear: cleared before the confirm");
    tool.on_dialog(d.id, true, &mut ToolCx::new(None));
    let screen = draw_tool(&tool, 140, 30);
    assert!(
        !screen.contains("HSTS missing") && screen.contains("Reflected input"),
        "clear: clear_passive did not keep only the active row:\n{screen}"
    );
}

#[test]
fn clear_finished_keeps_passive_rows() {
    let mut tool = mixed();
    assert!(
        draw_tool(&tool, 140, 30).contains("HSTS missing"),
        "row model: the passive row is not listed"
    );
    cmd(&mut tool, ScannerCmd::ClearFinished);
    let screen = draw_tool(&tool, 140, 30);
    assert!(
        screen.contains("HSTS missing"),
        "clear: clear_finished removed the passive row:\n{screen}"
    );
}

// ---------------------------------------------------------------------------
// §6: the retroactive sweep
// ---------------------------------------------------------------------------

#[test]
fn the_sweep_shows_progress_and_a_stop_button() {
    let mut tool = mixed();
    tool.apply_sweep_progress("version-banner", 4_210, 10_000);
    let screen = draw_tool(&tool, 140, 30);
    assert!(
        screen.contains("Checking existing traffic with version-banner · 42 %"),
        "sweep: no progress line:\n{screen}"
    );
    assert!(
        screen.contains("[ Stop ]"),
        "sweep: no `[ Stop ]`:\n{screen}"
    );
}

#[test]
fn the_sweep_ends_with_a_result_toast() {
    let mut tool = mixed();
    tool.apply_sweep_progress("version-banner", 10_000, 10_000);
    let mut cx = ToolCx::new(None);
    tool.apply_sweep_done(5, 12, &mut cx);
    let t = toasts(&mut cx);
    assert!(
        t.iter()
            .any(|t| t.starts_with("Passive sweep done · 5 new, 12 already known")),
        "sweep: no result toast: {t:?}"
    );
    let mut cx = ToolCx::new(None);
    tool.apply_sweep_done(0, 17, &mut cx);
    let t = toasts(&mut cx);
    assert!(
        t.iter().any(|t| t == "Passive sweep done · nothing new"),
        "sweep: no `nothing new` toast: {t:?}"
    );
    let screen = draw_tool(&tool, 140, 30);
    assert!(
        !screen.contains("[ Stop ]"),
        "sweep: the progress line stayed after the sweep ended:\n{screen}"
    );
}

// ---------------------------------------------------------------------------
// §7: inconclusive reads
// ---------------------------------------------------------------------------

/// One loaded task that ended inconclusive for `reason`, with 60 of 60
/// requests sent.
fn inconclusive(reason: &str) -> Scanner {
    let mut book = TaskBook::new();
    let mut s = spec(get_request(), "q", "param.value", "reflected-input");
    s.overrides.max_requests = Some(60);
    let t = book.create(s, None, 0);
    book.update(&t.id, |t| {
        t.state = CoreState::Inconclusive {
            reason: reason.to_owned(),
        };
        t.requests_sent = 60;
    });
    let mut tool = Scanner::default();
    tool.apply_loaded(book.tasks());
    tool.sel_task = 0;
    tool
}

#[test]
fn a_noisy_baseline_reads_in_plain_words() {
    let tool = inconclusive("baseline too noisy");
    let screen = draw_tool(&tool, 140, 40);
    assert!(
        screen.contains("? inconclusive"),
        "inconclusive: the list does not read `? inconclusive`:\n{screen}"
    );
    assert!(
        screen.contains("the baseline changed too much between samples"),
        "inconclusive: no plain-words reason on the Ran card:\n{screen}"
    );
    assert!(
        screen.contains("Nothing was ruled out"),
        "inconclusive: the card does not say nothing was ruled out:\n{screen}"
    );
}

#[test]
fn an_exhausted_budget_reads_in_plain_words() {
    let tool = inconclusive("budget exhausted");
    let screen = draw_tool(&tool, 140, 40);
    assert!(
        screen.contains("stopped at 60 of 60 requests with payloads left"),
        "inconclusive: no budget copy on the Ran card:\n{screen}"
    );
}

#[test]
fn rerun_with_changes_focuses_the_field_the_reason_names() {
    for (reason, field) in [
        ("budget exhausted", Field::MaxRequests),
        ("baseline too noisy", Field::Calibrate),
    ] {
        let mut tool = inconclusive(reason);
        let _ = tool.panes.set_focus(TASKS);
        cmd(&mut tool, ScannerCmd::RerunEdit);
        let form = tool
            .rerun_form()
            .unwrap_or_else(|| panic!("inconclusive: Rerun with changes… did not open"));
        assert_eq!(
            form.focus, field,
            "inconclusive: `{reason}` opens the form on {:?}, want {field:?}",
            form.focus
        );
    }
}

// ---------------------------------------------------------------------------
// §8: actions in the palette; keyboard and mouse through the app
// ---------------------------------------------------------------------------

const SC2_CMDS: [ScannerCmd; 8] = [
    ScannerCmd::IssueExpand,
    ScannerCmd::IssueCollapse,
    ScannerCmd::SourceNext,
    ScannerCmd::SourceAll,
    ScannerCmd::SourceActive,
    ScannerCmd::SourcePassive,
    ScannerCmd::ClearPassive,
    ScannerCmd::PassiveSweepCancel,
];

#[test]
fn every_sc2_action_is_in_the_palette() {
    let all = Action::all();
    for c in SC2_CMDS {
        assert!(
            all.contains(&Action::Scanner(c)),
            "palette: `{}` is not listed",
            c.meta().0
        );
    }
}

#[test]
fn a_click_on_the_source_word_cycles_the_filter() {
    let mut app = lens_app_with(mixed(), 140, 40);
    app.settle();
    let (x, y) = app.find_text("source: all");
    app.click(x, y).settle();
    assert!(
        app.screen().contains("source: active"),
        "mouse: a click on `source: all` did not cycle the filter:\n{}",
        app.screen()
    );
}

#[test]
fn a_click_on_the_row_glyph_expands_it() {
    let mut app = lens_app_with(two_runs(), 140, 40);
    app.settle();
    let (x, y) = app.find(
        |t| matches!(t, HitTarget::Button(a) if **a == Action::Scanner(ScannerCmd::IssueExpand)),
    );
    app.click(x, y).settle();
    assert!(
        app.screen().contains("#22"),
        "mouse: a click on `▸` did not list the occurrences:\n{}",
        app.screen()
    );
}

#[test]
fn a_click_on_stop_cancels_the_sweep() {
    let mut tool = mixed();
    tool.apply_sweep_progress("version-banner", 4_210, 10_000);
    let mut app = lens_app_with(tool, 140, 40);
    app.settle();
    assert!(
        app.screen().contains("Checking existing traffic"),
        "HARNESS ERROR: no sweep line before the click:\n{}",
        app.screen()
    );
    // QA-2609.1: `App::actions()` records key-dispatched actions only (the
    // hit-test resolves a click inside `process_event`, which returns no
    // action), so assert the click's effect: the sweep stopped (its line and
    // `[ Stop ]` are gone, its stop toast shows) and the button carried the
    // action.
    let (x, y) = app.find_text("[ Stop ]");
    let target = app.hits().hit(x, y).cloned();
    assert_eq!(
        target,
        Some(HitTarget::Button(Box::new(Action::Scanner(
            ScannerCmd::PassiveSweepCancel
        )))),
        "mouse: `[ Stop ]` does not carry scanner.passive_sweep_cancel"
    );
    let toasts_before = app.toasts_shown();
    app.click(x, y).settle();
    let screen = app.screen();
    assert!(
        !screen.contains("Checking existing traffic") && !screen.contains("[ Stop ]"),
        "mouse: `[ Stop ]` did not cancel the sweep:\n{screen}"
    );
    assert!(
        app.toasts_shown() > toasts_before,
        "mouse: no toast after stopping the sweep"
    );
}

#[test]
fn the_row_menu_lists_the_issue_actions_in_order() {
    let mut app = lens_app_with(two_runs(), 140, 40);
    app.settle();
    let (x, y) = app.find_text("Reflected input");
    app.right_click(x, y).settle();
    let actions = match &app.state.overlay {
        Some(crate::app::Overlay::Menu(m)) => m.actions(),
        other => panic!("mouse: no row menu: {other:?}"),
    };
    let want = [
        Action::Scanner(ScannerCmd::Open),
        Action::Scanner(ScannerCmd::IssueExpand),
        Action::Scanner(ScannerCmd::OpenTraffic),
        Action::Scanner(ScannerCmd::Rerun),
        Action::Scanner(ScannerCmd::RerunEdit),
    ];
    let at: Vec<Option<usize>> = want
        .iter()
        .map(|a| actions.iter().position(|b| b == a))
        .collect();
    assert!(
        at.iter().all(Option::is_some) && at.windows(2).all(|w| w[0] < w[1]),
        "mouse: the row menu does not list Open, Expand, Open in Traffic, Rerun, Rerun with \
         changes… in order: {actions:?}"
    );
}

// ---------------------------------------------------------------------------
// §3, §6, §9: the lens shell
// ---------------------------------------------------------------------------

#[test]
fn under_the_lens_the_filter_is_a_context_line_chip() {
    let mut app = lens_app_with(mixed(), 120, 40);
    app.settle();
    assert!(
        app.screen().contains(" source: all "),
        "filter: no ` source: all ` chip on the lens context line:\n{}",
        app.screen()
    );
}

#[test]
fn the_sweep_has_a_status_line_chip() {
    let mut tool = mixed();
    tool.apply_sweep_progress("version-banner", 4_210, 10_000);
    let mut app = lens_app_with(tool, 120, 40);
    app.settle();
    assert!(
        app.screen().contains("passive sweep 4,210/10,000"),
        "sweep: no `passive sweep 4,210/10,000` status chip:\n{}",
        app.screen()
    );
}

#[test]
fn the_wide_rail_counts_passive_and_active() {
    let mut app = lens_app_with(mixed(), 160, 40);
    app.settle();
    assert!(
        app.screen().contains("passive 1 · active 1"),
        "row model: the ≥ 150 rail has no `passive 1 · active 1` line:\n{}",
        app.screen()
    );
}

// ---------------------------------------------------------------------------
// §5: empty state
// ---------------------------------------------------------------------------

#[test]
fn the_empty_list_says_passive_reads_in_scope_traffic() {
    // With nothing at all the shared Bench empty state stands in for the
    // tool (`shell::bench`); the Issues list's own empty state shows while
    // the tool has something of its own (here a passive sweep) and no issue.
    let mut tool = Scanner::default();
    tool.apply_sweep_progress("version-banner", 0, 10);
    tool.scope_empty = Some(true);
    let mut app = lens_app_with(tool, 140, 40);
    app.no_panel();
    assert!(
        app.screen()
            .contains("Passive checks read in-scope traffic only, and the scope is empty."),
        "row model: no empty-scope empty state:\n{}",
        app.screen()
    );
}

// ---------------------------------------------------------------------------
// §16: config and the practice check
// ---------------------------------------------------------------------------

#[test]
fn scanner_passive_and_trusted_origins_are_config_keys() {
    let c = crate::config::from_sources(
        std::path::Path::new("/cfg"),
        &crate::config::Sources {
            config: Some(
                "[scanner]\npassive = false\ntrusted_origins = [\"https://partner.test\"]\n".into(),
            ),
            keymap: None,
            theme: None,
        },
    )
    .expect("config: does not load");
    let msgs: Vec<String> = c.warnings.iter().map(|w| w.message.clone()).collect();
    assert!(
        msgs.iter()
            .all(|m| !m.contains("passive") && !m.contains("trusted_origins")),
        "config: `[scanner] passive` / `trusted_origins` warned: {msgs:?}"
    );
    let shown = format!("{:?}", c.settings.scanner);
    assert!(
        shown.contains("passive: false"),
        "config: `passive = false` not read: {shown}"
    );
    let default = format!("{:?}", crate::config::settings::ScannerConfig::default());
    assert!(
        default.contains("passive: true"),
        "config: passive checks are not on by default: {default}"
    );
    assert!(
        crate::config::schema::SETTINGS
            .iter()
            .any(|s| s.path == ["scanner"] && s.key == "passive"),
        "config: Settings has no `[scanner] passive` row"
    );
}

#[test]
fn practice_has_a_passive_task_and_the_check_reads_the_open_row() {
    assert!(
        crate::tutorial::model::PRACTICE_TOML.contains("check = \"issue source is passive\""),
        "practice: no practice task done by `issue source is passive`"
    );
    let check = crate::tutorial::check::CheckExpr::parse("issue source is passive")
        .unwrap_or_else(|e| panic!("practice: unknown state check: {e}"));
    let mut app = lens_app_with(passive_selected(), 140, 40);
    app.act(Action::Scanner(ScannerCmd::Open)).settle();
    let probe = app.state.tutorial_probe();
    assert!(
        check.holds(&probe, &crate::tutorial::check::Baseline::default()),
        "practice: `issue source is passive` does not hold on an opened passive row"
    );
}

// ---------------------------------------------------------------------------
// Snapshots (spec §2, §9): new, to be accepted after the UX review of the
// built list (`cargo insta review`); they fail until then.
// ---------------------------------------------------------------------------

#[test]
fn snapshot_issues_classic_80x24() {
    let mut tool = mixed();
    cmd(&mut tool, ScannerCmd::IssueExpand);
    insta::assert_snapshot!("sc2_issues_80x24", draw_tool(&tool, 80, 24));
}

#[test]
fn snapshot_issues_lens_120x40_and_200x60() {
    let mut app = lens_app_with(mixed(), 120, 40);
    app.settle();
    insta::assert_snapshot!("sc2_issues_lens_120x40", app.screen());
    let mut wide = lens_app_with(mixed(), 200, 60);
    wide.settle();
    insta::assert_snapshot!("sc2_issues_lens_200x60", wide.screen());
}

// ---------------------------------------------------------------------------
// QA: the SC2 UX review (`scanner-issues.md` "UX review (SC2)")
// ---------------------------------------------------------------------------

/// UX must-fix 2 / spec §9: 200x60 shows every column, `active`/`passive`
/// spelled out, the expanded occurrences with the payload column. Pending
/// until UX accepts it (with the 80x24 and 120x40 snapshots).
#[test]
fn snapshot_issues_200x60() {
    let mut tool = mixed();
    cmd(&mut tool, ScannerCmd::IssueExpand);
    let screen = draw_tool(&tool, 200, 60);
    assert!(
        screen.contains("active") && screen.contains("passive"),
        "chip: 200x60 does not spell out `active` / `passive`:\n{screen}"
    );
    insta::assert_snapshot!("sc2_issues_200x60", screen);
}

/// UX nit 2: the Issues list under the 16-colour and `none` themes (the
/// reverse-bar focus cue). Pending until UX accepts.
#[test]
fn snapshot_issues_c16_and_none() {
    let mut app = lens_app_with(mixed(), 120, 40);
    app.settle();
    insta::assert_snapshot!(
        "sc2_issues_lens_120x40_c16",
        app.styled_at(crate::theme::Depth::C16)
    );
    insta::assert_snapshot!(
        "sc2_issues_lens_120x40_none",
        app.styled_at(crate::theme::Depth::None)
    );
}

/// UX should-fix 1: under the lens the source filter is said once (the
/// context-line chip), not again in the pane rule.
#[test]
fn under_the_lens_the_source_filter_is_shown_once() {
    for (w, h) in [(120, 40), (160, 45), (200, 60)] {
        let mut app = lens_app_with(mixed(), w, h);
        app.settle();
        let screen = app.screen();
        let n = screen.matches("source: all").count();
        assert_eq!(
            n, 1,
            "chip: `source: all` shown {n} times at {w}x{h}:\n{screen}"
        );
    }
}

/// Re-test of the should-fix 1 fix: the rule dropped `source:` under the
/// lens, so the context-line chip is the only place it is said. A book with
/// only passive rows must still say the filter once (an empty book has
/// nothing to filter: no chip, by design).
#[test]
fn under_the_lens_the_filter_is_said_once_with_any_rows() {
    fn passive_only() -> Scanner {
        let mut t = Scanner::default();
        t.apply_passive_issue(shop(), hsts());
        t
    }
    type Maker = (&'static str, fn() -> Scanner);
    let makers: [Maker; 2] = [("passive only", passive_only), ("mixed", mixed)];
    let mut bad = Vec::new();
    for (name, make) in makers {
        for (w, h) in [(80, 24), (120, 40), (200, 60)] {
            let mut tool = make();
            cmd(&mut tool, ScannerCmd::SourceActive);
            let mut app = lens_app_with(tool, w, h);
            app.settle();
            let n = app.screen().matches("source: active").count();
            if n != 1 {
                bad.push(format!("{name} {w}x{h}: {n}x"));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "chip: the `active` filter is not shown exactly once under the lens: {bad:?}"
    );
}

/// UX should-fix 2 (`shell.md`: items drop whole): the selected check's name
/// in the Issues rule is whole or absent, never cut (`Reflected inpu`,
/// `Reflected in…`), classic and lens, at every width.
#[test]
fn the_issues_rule_never_cuts_the_check_name() {
    let whole = "Reflected input";
    let check_rule = |screen: &str, at: &str| {
        for l in lines_with(screen, "Issues (") {
            let Some(i) = l.find("Reflected") else {
                continue;
            };
            assert!(
                l[i..].starts_with(whole) && !l[i + whole.len()..].starts_with('…'),
                "title: the check name is cut at {at}: {l:?}"
            );
        }
    };
    for w in [80u16, 100, 110, 120, 130, 140, 150, 160] {
        let mut app = lens_app_with(mixed(), w, 40);
        app.settle();
        check_rule(&app.screen(), &format!("lens {w}"));
    }
}

/// UX should-fix 4: passive rows held back while a tutorial chapter runs
/// must not read as "Nothing seen yet" (that teaches the wrong step), and
/// they show again, without another action, when the chapter ends.
#[test]
fn held_back_passive_rows_do_not_read_as_nothing_seen() {
    use crate::tools::TutorialFacts as _;
    let mut tool = Scanner::default();
    tool.apply_passive_issue(shop(), hsts());
    tool.tutorial_running(true);
    let screen = draw_tool(&tool, 140, 30);
    let issues = issues_pane(&screen);
    assert!(
        !issues.contains("Nothing seen yet") && !issues.contains("No issues yet"),
        "empty state: held-back passive rows read as an empty list:\n{issues}"
    );
    tool.tutorial_running(false);
    let screen = draw_tool(&tool, 140, 30);
    assert!(
        issues_pane(&screen).contains("HSTS missing"),
        "held-back rows do not show when the chapter ends:\n{screen}"
    );
}

/// UX should-fix 5 / spec §2.1: a passive row's `▸` expands to its
/// occurrence (`passive · seen #txn`), even when it has only one.
#[test]
fn a_single_occurrence_passive_row_expands_to_its_occurrence() {
    let mut tool = passive_selected();
    let before = issues_pane(&draw_tool(&tool, 140, 30));
    assert!(before.contains("HSTS missing"), "HARNESS ERROR:\n{before}");
    cmd(&mut tool, ScannerCmd::IssueExpand);
    let after = issues_pane(&draw_tool(&tool, 140, 30));
    assert!(
        after.contains("▾") && after.contains("#31") && after.contains("passive"),
        "expand: the single passive occurrence (`passive · seen #31`) is not listed:\n{after}"
    );
}

/// Tutorial checklist "Last card/help": `scanner.source_next` is named in
/// the last card's data (an action id, never a key).
#[test]
fn the_last_card_names_scanner_source_next() {
    let t = crate::tutorial::model::parse_tutorial(crate::tutorial::model::CHAPTERS_TOML)
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(
        t.last_keys.iter().any(|(a, _)| a == "scanner.source_next"),
        "last card: `scanner.source_next` is not in `last_keys`: {:?}",
        t.last_keys
    );
}

// ---------------------------------------------------------------------------
// QA Phase 4: one row per IssueBook key, end to end
// ---------------------------------------------------------------------------

/// §1: "one row per `IssueBook` key". Two session cookies missing flags on
/// one host are two book keys (cookie-flags keys host + cookie name); the
/// list must show two rows, not one row "seen twice".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_book_keys_of_one_check_and_host_are_two_rows() {
    use hexe_core::history::{NewEntry, ToolSource};
    use hexe_core::http::HttpMessage;
    use hexe_core::scope::{Scope, ScopeRule};

    let mut rig = crate::testkit::RealEngine::start().await;
    rig.engine
        .handle()
        .scope()
        .set(Scope::new().include(ScopeRule::host("shop.test").expect("rule")));
    let resp = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\
        Set-Cookie: sessionid=0f3a9c2e7b1d4f6a8c0e2b4d6f8a1c3e; Path=/\r\n\
        Set-Cookie: auth_token=9e8d7c6b5a4f3e2d1c0b9a8f7e6d5c4b; Path=/\r\n\
        Content-Length: 2\r\n\r\nok";
    rig.engine
        .handle()
        .history()
        .expect("history")
        .insert(vec![NewEntry::new(
            ToolSource::Proxy,
            shop(),
            HttpMessage::request(b"GET /login HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec()),
            Some(HttpMessage::response(resp.as_bytes().to_vec())),
        )])
        .await
        .expect("insert");
    let mut tool = Scanner::default();
    let mut got = 0;
    let deadline = tokio::time::Instant::now() + crate::testkit::engine::WAIT;
    while got < 2 {
        let n = tokio::time::timeout_at(deadline, rig.rx.recv())
            .await
            .expect("PassiveIssue notices")
            .expect("channel open");
        if let crate::engine::EngineNotice::PassiveIssue { target, issue, .. } = n {
            if issue.check_id == "cookie-flags" {
                tool.apply_passive_issue(target, *issue);
                got += 1;
            }
        }
    }
    // What the notices tell of is in the book by now.
    let book: Vec<_> = rig
        .engine
        .handle()
        .scan_issue_book()
        .entries()
        .iter()
        .filter(|e| e.key.check_id == "cookie-flags")
        .map(|e| e.key.clone())
        .collect();
    assert_eq!(book.len(), 2, "HARNESS ERROR: the book has {book:?}");
    let rows: Vec<_> = tool
        .rows()
        .into_iter()
        .filter(|r| r.passive)
        .filter(|r| {
            r.members
                .first()
                .and_then(|i| tool.issues.get(*i))
                .is_some_and(|o| o.view.check_id == "cookie-flags")
        })
        .collect();
    assert_eq!(
        rows.len(),
        2,
        "row model: two book keys (sessionid, auth_token) show as {} row(s)",
        rows.len()
    );
    rig.shutdown(std::time::Duration::from_secs(3)).await;
}

// QA Phase 4 mutation sanity: the active filter, the origin in a passive
// key, and the kept-occurrence cap.

#[test]
fn the_active_filter_hides_passive_rows() {
    let mut tool = mixed();
    cmd(&mut tool, ScannerCmd::SourceActive);
    let screen = draw_tool(&tool, 140, 30);
    let issues = issues_pane(&screen);
    assert!(
        issues.contains("Reflected input") && lines_with(&issues, "HSTS missing").is_empty(),
        "filter: `active` still lists the passive row:\n{issues}"
    );
}

#[test]
fn passive_issues_of_two_origins_are_two_rows() {
    let mut tool = Scanner::default();
    tool.apply_passive_issue(shop(), hsts());
    tool.apply_passive_issue(Target::new(Scheme::Https, "app.shop.test", 443), hsts());
    let rows: Vec<_> = tool.rows().into_iter().filter(|r| r.passive).collect();
    assert_eq!(
        rows.len(),
        2,
        "row model: two hosts' HSTS flaws are one row"
    );
}

#[test]
fn a_busy_passive_row_keeps_twenty_occurrences_and_counts_all() {
    let mut tool = Scanner::default();
    for _ in 0..25 {
        tool.apply_passive_issue(shop(), hsts());
    }
    let rows: Vec<_> = tool.rows().into_iter().filter(|r| r.passive).collect();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].members.len(), 20, "occurrences kept");
    assert_eq!(rows[0].members.len() + rows[0].extra, 25, "row count");
    assert!(
        tool.issues.len() <= 20,
        "older occurrences were kept, not counted"
    );
}

// ---------------------------------------------------------------------------
// QA: SC2 review round (plan §19), UI side
// ---------------------------------------------------------------------------

/// §19 UX (U0): in the 16-colour and `none` themes an **unfocused** list's
/// selected row keeps only `▸`, no reverse bar (exactly one focus cue on
/// screen: the focused Issues list's bar).
#[test]
fn c16_and_none_unfocused_list_keeps_only_the_marker() {
    for depth in [crate::theme::Depth::C16, crate::theme::Depth::None] {
        let mut app = lens_app_with(mixed(), 121, 40);
        app.no_panel();
        let styled = app.styled_at(depth);
        let lines: Vec<&str> = styled.lines().collect();
        let at = lines
            .iter()
            .position(|l| l.contains("│▸   1 ✓"))
            .unwrap_or_else(|| panic!("HARNESS ERROR: no selected task row:\n{styled}"));
        let runs = lines.get(at + 1).copied().unwrap_or_default();
        let reversed_left = runs
            .trim_start()
            .trim_start_matches('·')
            .split('|')
            .filter_map(|run| {
                let mut parts = run.split_whitespace();
                let range = parts.next()?;
                let end: usize = range.split('-').nth(1)?.parse().ok()?;
                let rest: Vec<&str> = parts.collect();
                let mods = match rest.as_slice() {
                    [_, m] => *m,
                    [m] if m.len() <= 3 && m.chars().all(|c| "briuds".contains(c)) => *m,
                    _ => "",
                };
                (end <= 60 && mods.contains('r')).then(|| run.trim().to_owned())
            })
            .collect::<Vec<_>>();
        assert!(
            reversed_left.is_empty(),
            "focus cue ({depth:?}): the unfocused Scan tasks row is reversed too: {reversed_left:?}"
        );
    }
}

/// §19 nit: the `PASSIVE_KEEP` trim also runs while a tutorial chapter
/// holds passive rows back: 60 repeats of one key keep at most
/// `PASSIVE_KEEP` occurrences, and the row still counts all 60 afterwards.
#[test]
fn the_passive_keep_trim_runs_while_the_tutorial_is_quiet() {
    use crate::tools::TutorialFacts as _;
    let mut tool = Scanner::default();
    tool.tutorial_running(true);
    for i in 0..60 {
        let mut v = hsts();
        v.txns = vec![100 + i];
        tool.apply_passive_issue(shop(), v);
    }
    assert!(
        tool.issues.len() <= 20, /* rows::PASSIVE_KEEP */
        "trim: {} occurrences kept while the tutorial was quiet (bound {})",
        tool.issues.len(),
        20 /* rows::PASSIVE_KEEP */
    );
    tool.tutorial_running(false);
    let screen = issues_pane(&draw_tool(&tool, 140, 30));
    let row = lines_with(&screen, "HSTS missing").join("\n");
    assert!(
        row.contains("60"),
        "count: after the chapter the row does not say ×60:\n{screen}"
    );
}

/// §19 UX nit: the lens list at 200 columns spells the source out
/// (`active`/`passive`), as the classic table does from 90 cells.
#[test]
fn the_lens_list_at_200_columns_spells_the_source() {
    let mut app = lens_app_with(mixed(), 200, 60);
    app.no_panel();
    let screen = app.screen();
    let passive = lines_with(&screen, "HSTS missing").join("\n");
    assert!(
        passive.contains("passive"),
        "src: the lens list at 200 columns abbreviates `passive`:\n{passive}"
    );
    let active = lines_with(&screen, " med ").join("\n");
    assert!(
        active.contains("active"),
        "src: the lens list at 200 columns abbreviates `active`:\n{active}"
    );
}

/// §19 V4: the Issues list keeps a key→row index; booking 1,000 distinct
/// passive keys and 1,000 repeats, then listing the rows once, stays far
/// from quadratic (budget: thread CPU time, not wall clock).
#[test]
fn issues_list_updates_are_not_quadratic() {
    let mut tool = Scanner::default();
    let started = crate::testkit::cpu::thread_cpu();
    for round in 0..2 {
        for i in 0..1_000u32 {
            let mut v = hsts();
            v.txns = vec![i64::from(round * 10_000 + i)];
            tool.apply_passive_issue(
                Target::new(Scheme::Https, format!("h{i}.shop.test"), 443),
                v,
            );
        }
    }
    let rows = tool.all_rows().len();
    let spent = crate::testkit::cpu::thread_cpu().saturating_sub(started);
    assert_eq!(rows, 1_000, "HARNESS ERROR: one row per key");
    assert!(
        spent < std::time::Duration::from_millis(1_000),
        "cost: 2,000 passive updates of 1,000 keys took {spent:?} of CPU (quadratic list update)"
    );
}

// SR8.a: an issue whose request went to a host out of scope.

/// The title of the leak in these tests.
const LEAK: &str = "Referer leaked to cdn.other.test: api_key";

/// The Scanner with one third-party leak selected, filed under `shop.test`;
/// its evidence is in the request of row 31.
fn leak_selected() -> Scanner {
    let mut v = hsts();
    v.check_id = "referer-leakage".into();
    v.name = LEAK.into();
    v.origin_ref = "passive/referer-leakage".into();
    v.primary = Some(ScanEvidenceLoc {
        txn: 31,
        side: Side::Request,
        range: 0..4,
    });
    v.finding
        .tags
        .insert(hexe_core::scanner::THIRD_PARTY_TAG.to_owned());
    let mut tool = Scanner::default();
    tool.apply_passive_issue(shop(), v);
    tool.settle_selection();
    let _ = tool.panes.set_focus(ISSUES);
    tool
}

/// [`leak_selected`] with the Detail pane focused, the request not loaded.
fn leak_detail() -> Scanner {
    let mut tool = leak_selected();
    let _ = tool.panes.set_focus(DETAIL);
    tool
}

/// [`leak_detail`] once row 31 is loaded: the request to `cdn.other.test`.
fn leak_loaded() -> Scanner {
    use hexe_core::http::HttpMessage;
    let mut summary = crate::tools::logger::tests::row(31);
    summary.host = "cdn.other.test".into();
    let mut tool = leak_detail();
    tool.put_record(hexe_core::history::HistoryRecord {
        summary,
        request: HttpMessage::request(
            b"GET /w.js HTTP/1.1\r\nHost: cdn.other.test\r\n\
              Referer: https://shop.test/?api_key=k\r\n\r\n"
                .to_vec(),
        ),
        response: Some(HttpMessage::response(b"HTTP/1.1 200 OK\r\n\r\n".to_vec())),
        request_original: None,
    });
    tool
}

/// The request is never offered to a tool that sends: every menu lists both
/// sends and refuses them with the reason, the actions (a key, the palette)
/// refuse with it too, and no hint names one. The rows have to be there: a
/// missing one comes back as a pivot of the request
/// ([`no_menu_of_a_leak_can_aim_a_request_at_the_third_party`]).
#[test]
fn a_third_partys_request_is_not_offered_for_sending() {
    for (at, mut tool) in [
        ("issues", leak_selected()),
        ("detail, not loaded", leak_detail()),
        ("detail, loaded", leak_loaded()),
    ] {
        let menu = tool
            .context_menu(&MenuTarget::Keyboard)
            .unwrap_or_else(|| panic!("{at}: no menu"));
        for a in [Action::SendToRecast, Action::SendToRitual] {
            let item = menu
                .item(&a)
                .unwrap_or_else(|| panic!("{at}: no {a:?} row"));
            assert_eq!(item.disabled, Some(THIRD_PARTY_ROW), "{at}: {a:?}");
            let mut cx = ToolCx::new(None);
            let _ = tool.handle(&a, &mut cx);
            let asked = cx.take_requests();
            assert!(
                matches!(asked.as_slice(), [AppRequest::Toast(t, _)] if t == THIRD_PARTY_NOT_SENT),
                "{at}: {a:?} asked for {asked:?}"
            );
        }
        assert!(!tool.hint_enabled(&Action::SendToRecast), "{at}: a hint");
    }
}

/// The loaded request is there to read and to copy; the message node gets no
/// target, so it has no send either.
#[test]
fn a_third_partys_request_is_shown_without_a_target() {
    let tool = leak_loaded();
    assert!(
        tool.evidence.exchange().target.is_some(),
        "HARNESS ERROR: row 31 is not loaded"
    );
    let shown = tool.shown_exchange();
    assert!(shown.request.is_some());
    assert_eq!(shown.target, None);
    let menu = tool.context_menu(&MenuTarget::Keyboard).expect("a menu");
    let copy = menu.item(&Action::CopyAsCurl).expect("a copy row");
    assert_eq!(copy.disabled, None);
}

/// The status line keeps every other hint of the pane.
#[test]
fn a_leak_keeps_the_hints_that_send_nothing() {
    let shown = |tool: &Scanner| -> Vec<&'static str> {
        tool.hints()
            .iter()
            .filter(|h| tool.hint_enabled(&h.action))
            .map(|h| h.verb)
            .collect()
    };
    let mut tool = leak_selected();
    tool.apply_passive_issue(shop(), hsts());
    tool.settle_selection();
    assert!(
        tool.third_party_selected(),
        "HARNESS ERROR: the leak is not selected"
    );
    assert_eq!(shown(&tool), ["detail", "mark to compare", "finding"]);
    let _ = tool.panes.set_focus(DETAIL);
    assert_eq!(shown(&tool), ["request"]);
    // The other issue's request may be sent.
    let mut other = passive_selected();
    let _ = other.panes.set_focus(ISSUES);
    assert!(shown(&other).contains(&"recast"));
}

/// The Seen card gives the page as the page: the request went elsewhere.
#[test]
fn the_seen_card_of_a_leak_names_the_page_and_says_why_it_was_read() {
    let screen = draw_tool(&leak_selected(), 140, 40);
    for want in [
        "Seen in #31 · page https://shop.test · request",
        "An in-scope page caused this request to a host out of scope.",
    ] {
        assert!(screen.contains(want), "seen card: no `{want}`:\n{screen}");
    }
    let screen = draw_tool(&passive_selected(), 140, 40);
    assert!(
        screen.contains("Seen in #31 · https://shop.test · response"),
        "seen card: another issue names its host:\n{screen}"
    );
}

/// A passive title may hold what the target wrote (a host, a parameter's
/// name): the tree marks it as the target's text. A scan's stays HEXE's.
#[test]
fn a_passive_title_is_target_text_in_the_tree() {
    let tree =
        |tool| super::tree::snapshot_of(&lens_app_with(tool, 120, 40).state).expect("a tree");
    let leak = tree(leak_selected());
    for want in [
        format!("ListItem «{LEAK}»"),
        format!("«Issues (1) · {LEAK}»"),
    ] {
        assert!(leak.contains(&want), "no `{want}` in:\n{leak}");
    }
    let both = tree(mixed());
    for want in ["ListItem \"Reflected input\"", "ListItem «HSTS missing»"] {
        assert!(both.contains(want), "no `{want}` in:\n{both}");
    }
}

/// The actions of the enabled rows of `entries`, open submenus included.
fn enabled(entries: &[Entry]) -> Vec<Action> {
    let mut out = Vec::new();
    for e in entries.iter().filter(|e| e.enabled()) {
        match e {
            Entry::Item(i) => out.push(i.action.clone()),
            Entry::Submenu(s) => out.extend(enabled(&s.entries)),
            Entry::Separator | Entry::Header(_) => {}
        }
    }
    out
}

/// True when `a` opens or starts something aimed at the host of the request
/// its menu is for. A pivot counts unless it is known to only show things, so
/// a new kind fails here until somebody has looked at it.
fn aims_a_request(a: &Action) -> bool {
    use hexe_core::graph::PivotAction as P;
    match a {
        Action::SendToRecast
        | Action::SendToRitual
        | Action::QuickCast
        | Action::SendUrlToRecast { .. }
        | Action::SendUrlToRitual { .. }
        | Action::Scanner(ScannerCmd::Rerun | ScannerCmd::RerunEdit) => true,
        Action::Pivot(p) => !matches!(
            **p,
            P::FilterHistory(_)
                | P::FocusNode(_)
                | P::OpenFinding(_)
                | P::ShowInTraffic(_)
                | P::SendToScry(_)
                | P::OpenInTransmuter(_)
        ),
        _ => false,
    }
}

/// Opens the context menu, waits until the request's pivots are in it, and
/// checks it and the Space menu's rows; then the key.
async fn nothing_sends_from_here(app: &mut App, rig: &mut RealEngine, at: &str) {
    app.act(Action::ContextMenu);
    app.wait_for_screen(rig, "requests to cdn.other.test").await;
    let Some(crate::app::Overlay::Menu(open)) = &app.state.overlay else {
        panic!("{at}: no menu is open:\n{}", app.screen());
    };
    let space = app.state.selection_menu().expect("the Space menu's rows");
    let screen = app.screen();
    for name in ["Send to Recast", "Send to Ritual"] {
        assert!(screen.contains(name), "{at}: {name} is cut:\n{screen}");
    }
    for (name, menu) in [("context menu", open), ("Space menu", &space)] {
        for a in [Action::SendToRecast, Action::SendToRitual] {
            let row = menu
                .item(&a)
                .unwrap_or_else(|| panic!("{at}, {name}: no {a:?} row"));
            assert_eq!(row.disabled, Some(THIRD_PARTY_ROW), "{at}, {name}: {a:?}");
        }
        let mut sends = enabled(menu.entries());
        sends.retain(aims_a_request);
        assert!(sends.is_empty(), "{at}, {name} offers {sends:?}");
    }
    app.state.toast = None;
    app.keys("esc ctrl+r");
    assert_eq!(app.toast(), THIRD_PARTY_NOT_SENT, "{at}");
    assert_eq!(
        app.state.bench().first(),
        Some(&(ToolId::Recast, 0)),
        "{at}: a Recast tab"
    );
}

/// F2 / S1 of the SR8.a review: from the recorded row to the menus, with the
/// graph's pivots of the request folded in. A pivot sends too, and the app
/// leaves it out only where the tool's menu lists the same send.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn no_menu_of_a_leak_can_aim_a_request_at_the_third_party() {
    use hexe_core::history::{NewEntry, ToolSource};
    use hexe_core::http::HttpMessage;
    use hexe_core::scope::{Scope, ScopeRule};

    let mut rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    handle
        .scope()
        .set(Scope::new().include(ScopeRule::host("shop.test").expect("rule")));
    let key = ["0f3a9c2e7b1d4f6a", "8c0e2b4d6f8a1c3e"].concat();
    let request = format!(
        "GET /w.js HTTP/1.1\r\nHost: cdn.other.test\r\n\
         Referer: https://shop.test/?api_key={key}\r\n\r\n"
    );
    handle
        .history()
        .expect("history")
        .insert(vec![NewEntry::new(
            ToolSource::Proxy,
            Target::new(Scheme::Https, "cdn.other.test", 443),
            HttpMessage::request(request.into_bytes()),
            Some(HttpMessage::response(b"HTTP/1.1 200 OK\r\n\r\n".to_vec())),
        )])
        .await
        .expect("insert");
    let leak = rig
        .wait_for(
            "the leak",
            |n| matches!(n, EngineNotice::PassiveIssue { issue, .. } if issue.name == LEAK),
        )
        .await;

    let mut app = App::sized(140, 50);
    app.attach(&rig);
    app.no_panel();
    app.act(Action::SelectTab(ToolId::Scanner.tab()));
    app.notice(leak);
    let at = |app: &App| {
        let tool = app
            .state
            .tools
            .get(ToolId::Scanner.index())
            .and_then(|t| t.as_any())
            .and_then(|a| a.downcast_ref::<Scanner>())
            .expect("the Scanner");
        (tool.panes.focus(), tool.evidence.loaded().is_some())
    };

    // Detail before Issues: only arriving in Issues loads the request.
    app.act(Action::FocusPrev);
    assert_eq!(at(&app), (DETAIL, false), "HARNESS ERROR: {}", app.screen());
    nothing_sends_from_here(&mut app, &mut rig, "detail, not loaded").await;

    app.act(Action::FocusPrev);
    app.wait_for_screen(&mut rig, "Referer: https://shop.test")
        .await;
    assert_eq!(at(&app), (ISSUES, true), "HARNESS ERROR: {}", app.screen());
    nothing_sends_from_here(&mut app, &mut rig, "issues").await;

    app.act(Action::FocusNext);
    assert_eq!(at(&app), (DETAIL, true), "HARNESS ERROR: {}", app.screen());
    nothing_sends_from_here(&mut app, &mut rig, "detail, loaded").await;

    rig.shutdown(std::time::Duration::from_secs(3)).await;
}

/// Its finding is the in-scope page's and does not copy the exchange.
#[test]
fn a_third_party_finding_names_the_row_and_copies_no_bytes() {
    use crate::tools::findings::source::SourceExchange;
    use crate::tools::Sources as _;
    let tool = leak_selected();
    let src = tool.finding_source().expect("source");
    assert_eq!(src.target, shop());
    assert_eq!(src.highlight, None);
    let SourceExchange::Paired { row: None, extra } = &src.exchange else {
        panic!("the exchange is pinned: {:?}", src.exchange);
    };
    assert_eq!(extra.len(), 1);
    // Any other passive issue still pins its row.
    let src = passive_selected().finding_source().expect("source");
    assert_eq!(src.exchange, SourceExchange::History(HistoryId(31)));
}
