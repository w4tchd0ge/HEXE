//! Jobs panel tests: the table and output from notices, cancel and re-run
//! through a fake port, the Run a tool form's scope guard and exact
//! command, escaped output, and snapshots at 80×24 and 200×60.

use std::cell::RefCell;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hexe_core::jobs::{JobMeta, JobRecord, OutputPage, Stream};
use hexe_core::tools::{AlwaysAllow, AlwaysConfirm, Discovery};

use super::form::FormFocus;
use super::*;
use crate::dialog::Purpose;
use crate::keymap::KeyChord;
use crate::testkit::{assert_screen, App};
use crate::tools::Modal as _;

mod by_host;
mod g23;
mod text;
mod tree_tests;

/// Records calls; request ids count up from 1.
struct FakePort {
    policy: Arc<dyn TargetPolicy>,
    calls: RefCell<Vec<String>>,
    submitted: RefCell<Vec<JobRequest>>,
    cancelled: RefCell<Vec<JobId>>,
    /// What the probe found (CQ-6); empty: nothing known.
    presence: RefCell<std::collections::BTreeMap<String, hexe_core::actions::Availability>>,
    /// The tool ids of every probe asked for.
    probed: RefCell<Vec<Vec<String>>>,
    /// Path completion answers (rule 12); off: nothing can complete.
    completes: std::cell::Cell<bool>,
}

#[derive(Debug)]
struct Deny;

impl TargetPolicy for Deny {
    fn check(&self, _host: &str) -> Decision {
        Decision::Denied
    }
}

impl FakePort {
    fn new(policy: Arc<dyn TargetPolicy>) -> Self {
        Self {
            policy,
            calls: RefCell::new(Vec::new()),
            submitted: RefCell::new(Vec::new()),
            cancelled: RefCell::new(Vec::new()),
            presence: RefCell::new(std::collections::BTreeMap::new()),
            probed: RefCell::new(Vec::new()),
            completes: std::cell::Cell::new(false),
        }
    }

    fn call(&self, what: String) -> RequestId {
        let mut c = self.calls.borrow_mut();
        c.push(what);
        u64::try_from(c.len()).unwrap_or(0)
    }

    fn calls(&self) -> Vec<String> {
        self.calls.borrow().clone()
    }
}

impl JobsPort for FakePort {
    fn submit(&self, request: JobRequest) -> RequestId {
        self.submitted.borrow_mut().push(request);
        self.call("submit".into())
    }

    fn cancel(&self, id: JobId) -> Result<bool, String> {
        self.cancelled.borrow_mut().push(id);
        Ok(true)
    }

    fn list(&self) -> RequestId {
        self.call("list".into())
    }

    fn output(&self, id: JobId) -> RequestId {
        self.call(format!("output {}", id.0))
    }

    fn record(&self, id: JobId) -> RequestId {
        self.call(format!("record {}", id.0))
    }

    fn results(&self, id: JobId) -> RequestId {
        self.call(format!("results {}", id.0))
    }

    fn rerun_request(&self, id: JobId) -> RequestId {
        self.call(format!("rerun {}", id.0))
    }

    fn policy(&self) -> Arc<dyn TargetPolicy> {
        self.policy.clone()
    }

    fn presence(&self) -> std::collections::BTreeMap<String, hexe_core::actions::Availability> {
        self.presence.borrow().clone()
    }

    fn probe(&self, ids: Vec<String>) {
        self.probed.borrow_mut().push(ids);
    }

    fn complete_path(&self, typed: String) -> Option<RequestId> {
        self.completes
            .get()
            .then(|| self.call(format!("complete {typed}")))
    }
}

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

/// A job row; times from 1_700_000_000 (22:13:20 UTC) on.
fn row(id: i64, state: JobState, label: &str, target: &str) -> JobSummary {
    let base = 1_700_000_000 + u64::try_from(id).unwrap_or(0) * 60;
    let started = (state != JobState::Queued).then(|| at(base + 2));
    let ended = state.is_finished().then(|| at(base + 65));
    JobSummary {
        id: JobId(id),
        action_id: label.to_owned(),
        action_version: 0,
        label: label.to_owned(),
        tool: label.to_owned(),
        target: target.to_owned(),
        hosts: vec![target.to_owned()],
        state,
        queued: at(base),
        started,
        ended,
        exit_code: (state == JobState::Done).then_some(0),
        signal: None,
        timed_out: false,
        display_command: format!("{label} -sV -T4 --top-ports 1000 -oX - {target}"),
        scope_decision: Decision::Allowed,
        scope_override: None,
        results: 0,
        truncated: false,
        error: None,
        lines: 0,
        host_id: None,
        service_id: None,
        rerunnable: true,
        import: None,
        urls: None,
    }
}

fn line(seq: u64, stream: Stream, text: &str) -> OutputLine {
    OutputLine {
        seq,
        stream,
        text: text.to_owned(),
    }
}

fn notice(j: &mut Jobs, n: EngineNotice, port: Option<&dyn JobsPort>) -> Vec<AppRequest> {
    let mut cx = ToolCx::default();
    j.notice(&n, port, &mut cx);
    cx.take_requests()
}

fn act(j: &mut Jobs, a: Action, port: Option<&dyn JobsPort>) -> Vec<AppRequest> {
    let mut cx = ToolCx::default();
    j.handle_with(&a, port, &mut cx);
    cx.take_requests()
}

fn changed(s: JobSummary) -> EngineNotice {
    EngineNotice::JobChanged(Box::new(s))
}

/// Toast texts; a [`AppRequest::ToastFit`] as the app shows it with the
/// default `jobs.show` key (`M-Sh-J`).
fn toasts(reqs: &[AppRequest]) -> Vec<String> {
    reqs.iter()
        .filter_map(|r| match r {
            AppRequest::Toast(t, _) => Some(t.clone()),
            AppRequest::ToastFit {
                texts, level, verb, ..
            } => Some(crate::toast::first_fit(texts, *level, Some("M-Sh-J"), verb)),
            _ => None,
        })
        .collect()
}

fn dialog(reqs: &[AppRequest]) -> Option<&Dialog> {
    reqs.iter().find_map(|r| match r {
        AppRequest::Confirm(d) => Some(d.as_ref()),
        _ => None,
    })
}

fn type_in(j: &mut Jobs, text: &str) {
    for c in text.chars() {
        act(
            j,
            Action::Key(KeyChord::new(Mods::NONE, Key::Char(c))),
            None,
        );
    }
}

// ---- table and output ----------------------------------------------------------

#[test]
fn changes_fill_the_table_newest_first_and_select_the_first() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    notice(
        &mut j,
        changed(row(1, JobState::Done, "nmap", "10.0.0.1")),
        Some(&port),
    );
    notice(
        &mut j,
        changed(row(3, JobState::Queued, "ffuf", "https://a.test/FUZZ")),
        Some(&port),
    );
    notice(
        &mut j,
        changed(row(2, JobState::Running, "nmap", "10.0.0.2")),
        Some(&port),
    );
    let ids: Vec<i64> = j.rows.iter().map(|r| r.id.0).collect();
    assert_eq!(ids, [3, 2, 1]);
    assert_eq!(
        j.selected,
        Some(JobId(1)),
        "the first job seen stays selected"
    );
    assert_eq!(port.calls(), ["output 1"]);
    // A later change replaces the row in place.
    notice(
        &mut j,
        changed(row(2, JobState::Done, "nmap", "10.0.0.2")),
        Some(&port),
    );
    assert_eq!(j.rows[1].state, JobState::Done);
    assert_eq!(j.rows.len(), 3);
    assert_eq!(j.held(), ["1 job will stop"]);
}

/// Roles-tables (docs/design/roles/tables.md §2.1): the table sorts by the
/// command a header click runs, the same column again reverses, the
/// selection (by id) survives the re-order, and a new job lands at its
/// sorted position.
#[test]
fn the_table_sorts_by_column_and_keeps_the_selection() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    for (id, state) in [
        (1, JobState::Queued),
        (2, JobState::Done),
        (3, JobState::Running),
    ] {
        notice(
            &mut j,
            changed(row(id, state, "nmap", "10.0.0.1")),
            Some(&port),
        );
    }
    let ids = |j: &Jobs| j.rows.iter().map(|r| r.id.0).collect::<Vec<_>>();
    assert_eq!(ids(&j), [3, 2, 1], "newest first by default");

    j.select(JobId(2), Some(&port));
    // The default sort is `#` descending, so `#` again reverses it.
    act(
        &mut j,
        Action::Jobs(JobsCmd::SortBy(JobColumn::Id)),
        Some(&port),
    );
    assert_eq!(ids(&j), [1, 2, 3], "the same column reverses");
    assert_eq!(j.selected, Some(JobId(2)), "the selection survives");
    act(
        &mut j,
        Action::Jobs(JobsCmd::SortBy(JobColumn::Id)),
        Some(&port),
    );
    assert_eq!(ids(&j), [3, 2, 1]);

    // A new column starts ascending: lifecycle rank Queued < Running < Done.
    act(
        &mut j,
        Action::Jobs(JobsCmd::SortBy(JobColumn::Status)),
        Some(&port),
    );
    assert_eq!(ids(&j), [1, 3, 2], "Queued, Running, Done ascending");
    assert_eq!(j.selected, Some(JobId(2)));

    // A new job lands at its sorted position, not at the top.
    notice(
        &mut j,
        changed(row(4, JobState::Done, "nmap", "10.0.0.4")),
        Some(&port),
    );
    assert_eq!(ids(&j), [1, 3, 2, 4], "inserted at its sorted place");
}

#[test]
fn live_lines_merge_with_the_tail_by_sequence() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    notice(
        &mut j,
        changed(row(7, JobState::Running, "nmap", "10.0.0.7")),
        Some(&port),
    );
    // Live lines arrive before the tail does.
    let live = vec![
        line(3, Stream::Stdout, "three"),
        line(4, Stream::Stderr, "four"),
    ];
    notice(
        &mut j,
        EngineNotice::JobOutput {
            id: JobId(7),
            lines: live,
        },
        Some(&port),
    );
    let page = OutputPage {
        lines: (0..4)
            .map(|i| line(i, Stream::Stdout, &format!("l{i}")))
            .collect(),
        total: 4,
    };
    let reply = EngineNotice::Jobs {
        request: 1,
        result: Ok(JobsReply::Output { id: JobId(7), page }),
    };
    notice(&mut j, reply, Some(&port));
    let seqs: Vec<u64> = j.shown.lines.iter().map(|l| l.seq).collect();
    assert_eq!(seqs, [0, 1, 2, 3, 4], "no duplicates, no gaps");
    assert_eq!(
        j.shown.lines[3].text, "l3",
        "the tail wins for lines it has"
    );
    assert!(j.shown.loaded);
    // Other jobs' lines only count.
    notice(
        &mut j,
        EngineNotice::JobOutput {
            id: JobId(8),
            lines: vec![line(0, Stream::Stdout, "x")],
        },
        Some(&port),
    );
    assert_eq!(j.shown.lines.len(), 5);
}

#[test]
fn the_ui_scrollback_is_bounded() {
    let mut j = Jobs::default();
    notice(
        &mut j,
        changed(row(1, JobState::Running, "nmap", "h")),
        None,
    );
    let lines: Vec<OutputLine> = (0..u64::try_from(UI_SCROLLBACK + 10).unwrap_or(0))
        .map(|i| line(i, Stream::Stdout, "x"))
        .collect();
    notice(
        &mut j,
        EngineNotice::JobOutput {
            id: JobId(1),
            lines,
        },
        None,
    );
    assert_eq!(j.shown.lines.len(), UI_SCROLLBACK);
    assert_eq!(j.shown.lines.front().map(|l| l.seq), Some(10));
}

#[test]
fn cancel_asks_while_running_and_not_while_queued() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    notice(
        &mut j,
        changed(row(1, JobState::Queued, "nmap", "10.0.0.1")),
        Some(&port),
    );
    let reqs = act(&mut j, Action::Jobs(JobsCmd::Cancel), Some(&port));
    assert!(dialog(&reqs).is_none());
    assert_eq!(*port.cancelled.borrow(), [JobId(1)]);
    assert_eq!(toasts(&reqs), ["Cancelled job #1"]);

    notice(
        &mut j,
        changed(row(1, JobState::Running, "nmap", "10.0.0.1")),
        Some(&port),
    );
    let reqs = act(&mut j, Action::Jobs(JobsCmd::Cancel), Some(&port));
    let d = dialog(&reqs).expect("asks first");
    assert_eq!(d.title, "Cancel job #1?");
    assert!(d.destructive);
    assert_eq!(d.selected, Button::Cancel);
    assert_eq!(port.cancelled.borrow().len(), 1, "nothing cancelled yet");
    let id = d.id;
    let mut cx = ToolCx::default();
    j.on_dialog(id, true, &mut cx);
    // No engine in this context: the fake port is only reachable through
    // `answered`, which the dialog path calls with the engine.
    j.answered(Pending::Cancel(JobId(1)), Some(&port), &mut cx);
    assert_eq!(port.cancelled.borrow().len(), 2);

    notice(
        &mut j,
        changed(row(1, JobState::Cancelled, "nmap", "10.0.0.1")),
        Some(&port),
    );
    let reqs = act(&mut j, Action::Jobs(JobsCmd::Cancel), Some(&port));
    assert_eq!(toasts(&reqs), ["Job #1 already ended"]);
}

#[test]
fn results_load_the_record_once_and_output_goes_back() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    notice(
        &mut j,
        changed(row(4, JobState::Done, "nmap", "10.0.0.4")),
        Some(&port),
    );
    act(&mut j, Action::Jobs(JobsCmd::Results), Some(&port));
    assert_eq!(j.lower, Lower::Results);
    assert_eq!(port.calls(), ["output 4", "record 4"]);
    let mut rec = JobRecord {
        summary: row(4, JobState::Done, "nmap", "10.0.0.4"),
        argv_redacted: vec!["nmap".into()],
        output: Vec::new(),
        parsed: vec![Discovery::Note {
            text: "open \u{1b}[2J port".into(),
        }],
        fresh: Vec::new(),
        transcript: Vec::new(),
        spec: None,
    };
    rec.summary.results = 1;
    let reply = EngineNotice::Jobs {
        request: 2,
        result: Ok(JobsReply::Record(Box::new(rec))),
    };
    notice(&mut j, reply, Some(&port));
    assert!(j.record.is_some());
    act(&mut j, Action::Jobs(JobsCmd::Output), Some(&port));
    assert_eq!(j.lower, Lower::Output);
}

/// QA-185: an nmap port result keeps `ssl/` (as Target › Services shows
/// it), and dropped ffuf hits are a counted row, not a result (L4).
#[test]
fn results_keep_the_tunnel_and_count_dropped_hits() {
    use hexe_core::tools::{Nmap, Tool};
    // Real nmap results (the adapter over its own fixture), with the
    // import head the job's row carries (L1).
    let xml = include_bytes!("../../../../hexe-core/tests/fixtures/tools/nmap_multi.xml");
    let parsed = Nmap.into_discoveries(&Nmap.parse(xml).expect("fixture parses"));
    let results = parsed.iter().filter(|d| d.is_result()).count();
    // The import block's counts must match the fixture the Results pane
    // shows (L1/L4): its hosts and its open ports, not the helper's stock
    // `9 services`.
    let hosts = u32::try_from(
        parsed
            .iter()
            .filter(|d| matches!(d, Discovery::Host { .. }))
            .count(),
    )
    .unwrap_or(0);
    let ports = u32::try_from(
        parsed
            .iter()
            .filter(|d| matches!(d, Discovery::OpenPort { .. }))
            .count(),
    )
    .unwrap_or(0);
    for (w, h) in [(80, 24), (200, 40)] {
        let port = FakePort::new(Arc::new(AlwaysAllow));
        let mut j = Jobs {
            clock: at(1_700_000_000 + 600),
            ..Jobs::default()
        };
        let mut done = imported_row(4, hosts);
        done.results = results;
        if let Some(hexe_core::jobs::JobImport::Imported {
            hosts_up,
            services_seen,
            ..
        }) = done.import.as_mut()
        {
            *hosts_up = hosts;
            *services_seen = ports;
        }
        notice(&mut j, changed(done.clone()), Some(&port));
        act(&mut j, Action::Confirm, Some(&port));
        let rec = JobRecord {
            summary: done,
            argv_redacted: vec!["nmap".into()],
            output: Vec::new(),
            parsed: parsed.clone(),
            fresh: Vec::new(),
            transcript: Vec::new(),
            spec: None,
        };
        notice(
            &mut j,
            EngineNotice::Jobs {
                request: 2,
                result: Ok(JobsReply::Record(Box::new(rec))),
            },
            Some(&port),
        );
        let mut app = App::sized(w, h);
        app.install(Box::new(j));
        app.act(Action::SelectTab(ToolId::Tools.tab()));
        app.settle();
        let screen = app.screen();
        assert!(screen.contains(&format!("{results} results")), "{screen}");
        if h >= 40 {
            assert!(screen.contains("443/tcp  ssl/http nginx"), "{screen}");
        }
        assert!(screen.contains("Imported into Map › surface"), "{screen}");
        assert!(screen.contains("[ Show in Map ]"), "{screen}");
        assert_screen!(app, "jobs_results_l1");
    }
    // An ffuf run's dropped hits: one counted row, not a result.
    let drop = Discovery::Dropped {
        what: "ffuf hits".into(),
        count: 14,
        reason: hexe_core::tools::DropReason::Invalid,
    };
    assert!(!drop.is_result());
    assert_eq!(
        super::render::result_text(&drop),
        "drop   14 ffuf hits · malformed or not a valid URL"
    );
}

// ---- running a tool ------------------------------------------------------------

#[test]
fn the_form_shows_the_exact_command_before_anything_runs() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    act(&mut j, Action::Jobs(JobsCmd::New), Some(&port));
    assert!(j.form.is_some());
    assert_eq!(j.pane_chain(TABLE), [Context::TextInput, Context::Jobs]);
    type_in(&mut j, "10.0.0.5");
    let reqs = act(
        &mut j,
        Action::Key(KeyChord::new(Mods::NONE, Key::Enter)),
        Some(&port),
    );
    let d = dialog(&reqs).expect("the command is shown first");
    assert_eq!(d.title, "Run nmap?");
    assert_eq!(
        d.message[0],
        "nmap -sV -T4 --top-ports 1000 -v --stats-every 2s -oX '{output_file}' 10.0.0.5"
    );
    assert_eq!(d.message[1], "In scope: 10.0.0.5");
    assert!(!d.destructive);
    assert!(matches!(d.purpose, Purpose::Tool(ToolId::Tools)));
    assert!(
        port.submitted.borrow().is_empty(),
        "nothing runs before Run"
    );
    let id = d.id;
    let what = j.questions.answer(id).expect("asked");
    let mut cx = ToolCx::default();
    j.answered(what, Some(&port), &mut cx);
    let sent = port.submitted.borrow();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].meta.scope.decision, Decision::Allowed);
    assert!(sent[0].meta.scope.overridden.is_none());
    assert_eq!(sent[0].meta.hosts, ["10.0.0.5"]);
    assert_eq!(sent[0].meta.parser.as_ref().map(|p| p.id()), Some("nmap"));
    assert!(j.form.is_none(), "the form closes once it runs");
}

/// QA-2980: nmap at `host:port` scans that port. The confirmation's
/// command, its scope line, the job's target and the argv that runs agree;
/// a URL is refused in the form instead of being scanned as a bare host.
#[test]
fn an_nmap_target_port_is_in_the_argv_the_confirm_shows_qa2980() {
    let (mut j, port, reqs) = review_of(Arc::new(AlwaysAllow), "127.0.0.1:18881");
    let d = dialog(&reqs).expect("the command is shown first");
    assert_eq!(
        d.message[0],
        "nmap -sV -T4 -p 18881 -v --stats-every 2s -oX '{output_file}' 127.0.0.1"
    );
    assert_eq!(d.message[1], "In scope: 127.0.0.1:18881");
    let what = j.questions.answer(d.id).expect("asked");
    let mut cx = ToolCx::default();
    j.answered(what, Some(&port), &mut cx);
    let sent = port.submitted.borrow();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].spec.to_string(),
        d.message[0],
        "what runs is what was shown"
    );
    assert_eq!(
        sent[0].spec.args,
        [
            "-sV",
            "-T4",
            "-p",
            "18881",
            "-v",
            "--stats-every",
            "2s",
            "-oX",
            "{output_file}",
            "127.0.0.1"
        ]
    );
    assert_eq!(sent[0].meta.target, "127.0.0.1:18881");
    drop(sent);
    let (j, port, reqs) = review_of(Arc::new(AlwaysAllow), "http://127.0.0.1:18881/");
    assert!(dialog(&reqs).is_none(), "a URL is not reviewed for nmap");
    assert!(port.submitted.borrow().is_empty());
    let error = j
        .form
        .as_ref()
        .and_then(|f| f.error.clone())
        .unwrap_or_default();
    assert!(error.starts_with("nmap takes host[:port]"), "{error}");
}

/// QA-310: a path-only include (no host) does not put a typed target in
/// scope in the Tools form: `0.0.0.0/0` gets the override confirm.
#[test]
fn a_path_only_include_does_not_put_a_tools_target_in_scope() {
    let path_only = hexe_core::scope::ScopeRule {
        path: "/app".parse().unwrap(),
        ..hexe_core::scope::ScopeRule::default()
    };
    let scope = hexe_core::scope::Scope::new()
        .include(hexe_core::scope::ScopeRule::host("app.test").unwrap())
        .include(path_only);
    let port = FakePort::new(Arc::new(scope));
    for target in ["0.0.0.0/0", "8.8.8.8", "evil.example"] {
        let mut j = Jobs::default();
        act(&mut j, Action::Jobs(JobsCmd::New), Some(&port));
        type_in(&mut j, target);
        let reqs = act(&mut j, Action::Confirm, Some(&port));
        let d = dialog(&reqs).expect("asks");
        assert!(d.destructive, "{target}");
        assert_eq!(d.selected, Button::Cancel);
        // CQ-2 / CQ-4: a wide block's warning comes before the scope
        // line, a single host's `Add to scope` line after it.
        assert!(
            d.message.iter().any(|l| l.starts_with("Not in scope:")),
            "{target}: {:?}",
            d.message
        );
    }
}

#[test]
fn out_of_scope_needs_an_override_with_cancel_as_default() {
    let port = FakePort::new(Arc::new(AlwaysConfirm));
    let mut j = Jobs::default();
    act(&mut j, Action::Jobs(JobsCmd::New), Some(&port));
    type_in(&mut j, "scanme.example");
    let reqs = act(&mut j, Action::Confirm, Some(&port));
    let d = dialog(&reqs).expect("asks");
    assert!(d.destructive);
    assert_eq!(d.selected, Button::Cancel);
    assert!(!d.accelerators, "no letter runs an override");
    assert!(d.message[1].starts_with("Not in scope: scanme.example"));
    let what = j.questions.answer(d.id).expect("asked");
    let mut cx = ToolCx::default();
    j.answered(what, Some(&port), &mut cx);
    let sent = port.submitted.borrow();
    let o = sent[0]
        .meta
        .scope
        .overridden
        .as_ref()
        .expect("override recorded");
    assert_eq!(o.reason, "confirmed in the run dialog");
    assert_eq!(sent[0].meta.scope.decision, Decision::NeedsConfirmation);
}

#[test]
fn excluded_and_invalid_targets_never_ask() {
    let port = FakePort::new(Arc::new(Deny));
    let mut j = Jobs::default();
    act(&mut j, Action::Jobs(JobsCmd::New), Some(&port));
    type_in(&mut j, "10.0.0.9");
    let reqs = act(&mut j, Action::Confirm, Some(&port));
    assert!(dialog(&reqs).is_none());
    let err = j
        .form
        .as_ref()
        .and_then(|f| f.error.clone())
        .unwrap_or_default();
    assert_eq!(err, "10.0.0.9 is excluded from scope · will not run");

    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    act(&mut j, Action::Jobs(JobsCmd::New), Some(&port));
    type_in(&mut j, "-oX/tmp/x");
    let reqs = act(&mut j, Action::Confirm, Some(&port));
    assert!(dialog(&reqs).is_none());
    let err = j
        .form
        .as_ref()
        .and_then(|f| f.error.clone())
        .unwrap_or_default();
    assert!(err.contains("must not start with '-'"), "{err}");
    // An empty target says so.
    let mut j = Jobs::default();
    act(&mut j, Action::Jobs(JobsCmd::New), Some(&port));
    act(&mut j, Action::Confirm, Some(&port));
    assert_eq!(
        j.form.as_ref().and_then(|f| f.error.clone()).as_deref(),
        Some("Type a target")
    );
}

#[test]
fn ffuf_needs_a_wordlist_and_writes_into_the_job_dir() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    act(&mut j, Action::Jobs(JobsCmd::New), Some(&port));
    act(&mut j, Action::Jobs(JobsCmd::FormTool(1)), Some(&port));
    if let Some(f) = j.form.as_mut() {
        f.focus = FormFocus::Target;
    }
    type_in(&mut j, "https://app.test/FUZZ");
    act(&mut j, Action::Confirm, Some(&port));
    assert_eq!(
        j.form.as_ref().and_then(|f| f.error.clone()).as_deref(),
        Some("Type a wordlist path")
    );
    act(&mut j, Action::FocusNext, Some(&port));
    type_in(&mut j, "/lists/common.txt");
    let reqs = act(&mut j, Action::Confirm, Some(&port));
    let d = dialog(&reqs).expect("asks");
    assert_eq!(
        d.message[0],
        "ffuf -u https://app.test/FUZZ -w /lists/common.txt -noninteractive -of json -o \
         '{output_file}'"
    );
    // FUZZ in the host can retarget the run: refused under any policy.
    let mut j = Jobs::default();
    act(&mut j, Action::Jobs(JobsCmd::New), Some(&port));
    act(&mut j, Action::Jobs(JobsCmd::FormTool(1)), Some(&port));
    act(&mut j, Action::Jobs(JobsCmd::FormField(1)), Some(&port));
    type_in(&mut j, "https://FUZZ.app.test/");
    act(&mut j, Action::FocusNext, Some(&port));
    type_in(&mut j, "/lists/common.txt");
    let reqs = act(&mut j, Action::Confirm, Some(&port));
    assert!(dialog(&reqs).is_none());
}

#[test]
fn rerun_checks_scope_again_and_shows_the_command() {
    let port = FakePort::new(Arc::new(AlwaysConfirm));
    let mut j = Jobs::default();
    notice(
        &mut j,
        changed(row(5, JobState::Done, "nmap", "10.0.0.5")),
        Some(&port),
    );
    act(&mut j, Action::Jobs(JobsCmd::Rerun), Some(&port));
    assert_eq!(port.calls().last().map(String::as_str), Some("rerun 5"));
    let request = JobRequest::new(
        hexe_core::tools::CommandSpec::new("nmap").args(["-oX", "-", "10.0.0.5"]),
        JobMeta::new(
            "nmap",
            "nmap",
            "10.0.0.5",
            vec!["10.0.0.5".into()],
            JobScope {
                decision: Decision::NeedsConfirmation,
                overridden: None,
            },
        ),
    );
    let reply = EngineNotice::Jobs {
        request: 2,
        result: Ok(JobsReply::Rerun {
            from: JobId(5),
            request: Box::new(request.clone()),
        }),
    };
    let reqs = notice(&mut j, reply, Some(&port));
    let d = dialog(&reqs).expect("asks again");
    assert_eq!(d.title, "Run nmap again?");
    assert_eq!(d.message[0], "nmap -oX - 10.0.0.5");
    assert!(d.message[1].starts_with("Not in scope"));
    // The parser comes back from the row's tool id.
    let what = j.questions.answer(d.id).expect("asked");
    let mut cx = ToolCx::default();
    j.answered(what, Some(&port), &mut cx);
    assert_eq!(
        port.submitted.borrow()[0]
            .meta
            .parser
            .as_ref()
            .map(|p| p.id()),
        Some("nmap")
    );

    // Excluded now: refused with a toast, no dialog.
    let deny = FakePort::new(Arc::new(Deny));
    // Request ids are unique per engine; keep this fake's apart from the
    // first one's (an output read and a submit are still pending).
    for _ in 0..9 {
        deny.call("earlier".into());
    }
    act(&mut j, Action::Jobs(JobsCmd::Rerun), Some(&deny));
    let reply = EngineNotice::Jobs {
        request: 10,
        result: Ok(JobsReply::Rerun {
            from: JobId(5),
            request: Box::new(request),
        }),
    };
    let reqs = notice(&mut j, reply, Some(&deny));
    assert!(dialog(&reqs).is_none());
    assert_eq!(
        toasts(&reqs),
        ["Not run again · 10.0.0.5 is excluded from scope · will not run"]
    );
}

// ---- rendering -----------------------------------------------------------------

/// A populated panel at `w`×`h`, the Tools tab shown.
fn panel(w: u16, h: u16) -> App {
    let mut app = App::sized(w, h);
    let jobs = Jobs {
        clock: at(1_700_000_000 + 600),
        ..Jobs::default()
    };
    app.install(Box::new(jobs));
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    let mut timed_out = row(2, JobState::Failed, "ffuf", "https://app.test/FUZZ");
    timed_out.timed_out = true;
    timed_out.exit_code = None;
    timed_out.signal = Some(15);
    timed_out.display_command =
        "ffuf -u https://app.test/FUZZ -w /lists/common.txt -noninteractive -of json -o '{output_file}'"
            .into();
    let mut failed = row(3, JobState::Failed, "subfinder", "example.com");
    failed.exit_code = Some(1);
    failed.display_command = "subfinder -d example.com -oJ -silent".into();
    for s in [
        row(1, JobState::Done, "nmap", "10.0.0.1"),
        timed_out,
        failed,
        row(4, JobState::Cancelled, "nmap", "10.0.0.0/24"),
        row(5, JobState::Interrupted, "nmap", "scanme.example"),
        row(6, JobState::Queued, "nmap", "192.0.2.7"),
    ] {
        app.notice(changed(s));
    }
    // The first job is selected; give it hostile output.
    app.notice(EngineNotice::JobOutput {
        id: JobId(1),
        lines: vec![
            line(0, Stream::Stdout, "Starting Nmap 7.94"),
            line(
                1,
                Stream::Stdout,
                "banner: \u{1b}]52;c;ZXZpbA==\u{7} copied?",
            ),
            line(2, Stream::Stderr, "\u{1b}[31mred\u{1b}[0m \u{202e}reversed"),
            line(3, Stream::Info, "Exited with code 0"),
        ],
    });
    app.settle();
    app
}

/// The Jobs view of `app`.
fn jobs(app: &App) -> &Jobs {
    app.state
        .tools
        .get(ToolId::Tools.index())
        .and_then(|t| t.as_any())
        .and_then(|a| a.downcast_ref::<Jobs>())
        .unwrap_or_else(|| panic!("no Jobs tool"))
}

/// Where node `id` was drawn in the last frame.
fn placed(app: &App, id: hexe_core::tree::NodeId) -> (u16, u16) {
    app.hits()
        .layout()
        .iter()
        .find(|(_, n, _)| *n == id)
        .map(|(r, _, _)| (r.x, r.y))
        .unwrap_or_else(|| panic!("not drawn:\n{}", app.screen()))
}

/// Selects job `id` on whichever host it is, its section shown.
fn go(app: &mut App, id: i64) {
    app.act(Action::Jobs(JobsCmd::GoJob(JobId(id))));
    app.settle();
}

/// Opens the output of the selected job (under [`WIDE`] cells it takes the
/// place of the sections).
fn open_output(app: &mut App) {
    app.act(Action::Jobs(JobsCmd::Output));
    app.settle();
}

#[test]
fn hostile_output_is_drawn_escaped() {
    let mut app = panel(80, 24);
    open_output(&mut app);
    let screen = app.screen();
    assert!(screen.contains("\\x1b]52;c;ZXZpbA==\\x07"), "{screen}");
    assert!(screen.contains("\\x1b[31mred"), "{screen}");
    assert!(screen.contains("\\u{202e}reversed"), "{screen}");
    let buf = app.buffer();
    for c in buf.content() {
        assert!(
            !c.symbol()
                .chars()
                .any(|ch| ch.is_control() || ch == '\u{202e}'),
            "raw control {:?} reached the terminal",
            c.symbol()
        );
    }
}

#[test]
fn snapshot_80x24() {
    let app = panel(80, 24);
    assert_screen!(app, "jobs_panel");
}

#[test]
fn snapshot_200x60() {
    let app = panel(200, 60);
    assert_screen!(app, "jobs_panel");
}

#[test]
fn snapshot_empty_state_teaches() {
    let mut app = App::sized(80, 24);
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    assert_screen!(app, "jobs_empty");
    let screen = app.screen();
    assert!(screen.contains("No jobs yet"));
    // The key is the live binding of `jobs.new`, never a literal.
    let key = app
        .state
        .labeler()
        .primary_full(&Action::Jobs(JobsCmd::New), &[Context::List, Context::Jobs])
        .unwrap_or_default();
    assert!(!key.is_empty());
    assert!(
        screen.contains(&format!(
            "{key} runs nmap, ffuf, subfinder or sslscan on a target"
        )),
        "{screen}"
    );
}

/// Q1 review: the empty state's key follows a rebind of `jobs.new`.
#[test]
fn the_empty_state_names_the_rebound_key() {
    let mut km = crate::keymap::Keymap::defaults().unwrap_or_else(|e| panic!("{e}"));
    let file = crate::keymap::KeymapFile::parse("[jobs]\n\"jobs.new\" = \"b\"\n")
        .unwrap_or_else(|e| panic!("{e}"));
    km.merge(&file).unwrap_or_else(|e| panic!("{e}"));
    let mut app = App::with_state(crate::app::AppState::new(km), 80, 24);
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    let screen = app.screen();
    assert!(
        screen.contains("b runs nmap, ffuf, subfinder or sslscan on a target"),
        "{screen}"
    );
    assert!(!screen.contains("n runs nmap"), "{screen}");
}

#[test]
fn snapshot_run_form() {
    let mut app = App::sized(80, 24);
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    app.keys("n");
    app.type_text("10.0.0.5");
    assert_screen!(app, "jobs_form");
    assert_eq!(app.chain(), [Context::TextInput, Context::Jobs]);
}

#[test]
fn the_mouse_reaches_every_control() {
    let mut app = panel(80, 24);
    let tools = ToolId::Tools.index();
    // The host stepper reaches every host; a double click on a section
    // opens it (its number shows in the opened pane's bar).
    let next = super::tree::Ids::host("next");
    for _ in 0..6 {
        if jobs(&app).selected == Some(JobId(3)) {
            break;
        }
        let (x, y) = placed(&app, next);
        app.click(x + 1, y);
        app.settle();
    }
    let (x, y) = app.find_text("✗ subfinder");
    app.dbl(x + 2, y);
    app.settle();
    assert!(
        app.screen().contains("#3 subfinder · failed"),
        "{}",
        app.screen()
    );
    // The Results tab is a button.
    let (x, y) = placed(&app, super::tree::Ids::view("results"));
    app.click(x + 1, y);
    assert!(
        app.screen().contains("Loading results…"),
        "{}",
        app.screen()
    );
    // So is the way back to the sections.
    let (x, y) = app.find_text("‹ Jobs");
    app.click(x, y);
    app.settle();
    assert_eq!(jobs(&app).panes().focus(), TABLE);
    // So is Run a tool, and the form's chips and buttons.
    let (x, y) = app.find_text("+ Run a tool");
    app.click(x, y);
    assert!(app.state.tools[tools]
        .modal()
        .is_some_and(|m| m.modal_open()));
    let (x, y) = app.find_text(" ffuf ");
    app.click(x + 1, y);
    assert!(app.screen().contains("Wordlist"), "{}", app.screen());
    let (x, y) = app.find_text("[ Cancel ]");
    app.press(x + 2, y).release(x + 2, y);
    assert!(!app.state.tools[tools]
        .modal()
        .is_some_and(|m| m.modal_open()));
    // Right click on a section opens its menu there.
    app.settle();
    let (x, y) = app.find_text("✗ subfinder");
    app.right_click(x + 2, y);
    assert!(matches!(
        app.state.overlay,
        Some(crate::app::Overlay::Menu(_))
    ));
    assert!(app.screen().contains("Cancel job"), "{}", app.screen());
}

// ---- QA / UX review (docs/ux/jobs.md §8) ---------------------------------------

/// A 200-character line of nmap XML (what `-oX -` prints).
fn nmap_xml_line() -> String {
    let mut s = String::from(
        "<port protocol=\"tcp\" portid=\"443\"><state state=\"open\" reason=\"syn-ack\" \
         reason_ttl=\"63\"/><service name=\"https\" product=\"nginx\" version=\"1.25.3\" \
         method=\"probed\" conf=\"10\"><cpe>cpe:/a:igor_sysoev:nginx:1.25.3</cpe>",
    );
    while s.len() < 200 {
        s.push('x');
    }
    s.truncate(200);
    s
}

/// The panel with job #1 showing a long XML line between short ones.
fn xml_panel(wrap: bool) -> App {
    let mut app = panel(80, 24);
    app.notice(EngineNotice::JobOutput {
        id: JobId(1),
        lines: vec![
            line(4, Stream::Stdout, &nmap_xml_line()),
            line(5, Stream::Stdout, "</nmaprun>"),
        ],
    });
    open_output(&mut app);
    if !wrap {
        app.act(Action::Jobs(JobsCmd::ToggleWrap));
    }
    app.settle();
    app
}

#[test]
fn snapshot_long_xml_line_wrapped_and_cut_80x24() {
    let app = xml_panel(true);
    let screen = app.screen();
    // Wrapped: the line's end is on screen, and the tail is followed.
    assert!(screen.contains("</nmaprun>"), "{screen}");
    assert!(screen.contains("cpe:/a:igor_sysoev:nginx:1"), "{screen}");
    assert_screen!(app, "jobs_xml_wrapped");
    let app = xml_panel(false);
    let screen = app.screen();
    assert!(screen.contains("</nmaprun>"), "{screen}");
    assert!(!screen.contains("igor_sysoev"), "cut at the edge: {screen}");
    assert_screen!(app, "jobs_xml_cut");
}

#[test]
fn wrapped_output_scrolls_by_rows_and_follows_the_tail() {
    let mut j = Jobs::default();
    let port = FakePort::new(Arc::new(AlwaysAllow));
    notice(
        &mut j,
        changed(row(1, JobState::Running, "nmap", "10.0.0.1")),
        Some(&port),
    );
    j.text_cols = 10;
    j.text_rows = 3;
    j.panes.set_focus(OUTPUT);
    // Three lines of 25, 5 and 25 cells: 3 + 1 + 3 = 7 rows.
    let a = "a".repeat(25);
    let c = "c".repeat(25);
    notice(
        &mut j,
        EngineNotice::JobOutput {
            id: JobId(1),
            lines: vec![
                line(0, Stream::Stdout, &a),
                line(1, Stream::Stdout, "bbbbb"),
                line(2, Stream::Stdout, &c),
            ],
        },
        None,
    );
    assert_eq!(wrapped_tail(&j.shown.lines, 10, 3), (2, 0));
    assert!(j.shown.follow);
    act(&mut j, Action::ScrollUp, None);
    assert!(!j.shown.follow);
    assert_eq!((j.shown.top, j.shown.top_row), (1, 0), "one row up: bbbbb");
    act(&mut j, Action::ScrollUp, None);
    assert_eq!(
        (j.shown.top, j.shown.top_row),
        (0, 2),
        "into line 0's last row"
    );
    act(&mut j, Action::ScrollDown, None);
    act(&mut j, Action::ScrollDown, None);
    assert!(j.shown.follow, "back at the last screenful: following");
    // Home goes to the first row; End follows.
    act(&mut j, Action::ScrollTop, None);
    assert_eq!(
        (j.shown.top, j.shown.top_row, j.shown.follow),
        (0, 0, false)
    );
    act(&mut j, Action::ScrollBottom, None);
    assert!(j.shown.follow);
}

#[test]
fn alt_z_toggles_wrap_and_the_palette_lists_it() {
    assert!(Jobs::default().wrap, "wrap is on by default");
    let mut app = panel(80, 24);
    app.keys("alt+z");
    assert!(app.toast().contains("cut at the edge"), "{}", app.toast());
    app.keys("alt+z");
    assert!(app.toast().contains("Output wraps"), "{}", app.toast());
    let (id, title, _) = JobsCmd::ToggleWrap.meta();
    assert_eq!((id, title), ("jobs.toggle_wrap", "Wrap job output"));
    assert!(Action::all().contains(&Action::Jobs(JobsCmd::ToggleWrap)));
}

#[test]
fn enter_opens_a_section_and_esc_goes_back() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    let mut with = row(4, JobState::Done, "nmap", "10.0.0.4");
    with.results = 2;
    notice(&mut j, changed(with), Some(&port));
    assert_eq!(j.panes().focus(), TABLE);
    assert!(j.hints().iter().any(|h| h.verb == "open"));
    act(&mut j, Action::Confirm, Some(&port));
    assert_eq!((j.panes().focus(), j.lower), (OUTPUT, Lower::Results));
    assert!(j.hints().iter().any(|h| h.verb == "jobs"), "Esc jobs");
    act(&mut j, Action::Cancel, Some(&port));
    assert_eq!(j.panes().focus(), TABLE);
    // Nothing found: its output says why.
    notice(
        &mut j,
        changed(row(5, JobState::Done, "nmap", "10.0.0.4")),
        Some(&port),
    );
    j.select(JobId(5), Some(&port));
    act(&mut j, Action::Confirm, Some(&port));
    assert_eq!((j.panes().focus(), j.lower), (OUTPUT, Lower::Output));
}

#[test]
fn the_failed_glyph_keeps_the_danger_colour_when_selected() {
    let mut app = panel(120, 40);
    // Select job 3 (subfinder, failed) through the public go-to action, so
    // its host is chosen and the frame redraws with its section.
    go(&mut app, 3);
    let (gx, gy) = app.find_text("✗ subfinder");
    let cell = app.buffer().cell((gx, gy)).expect("glyph cell");
    assert_eq!(cell.fg, app.state.theme.danger, "the glyph lost its colour");
}

#[test]
fn a_missing_tool_toasts_not_installed() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    notice(
        &mut j,
        changed(row(6, JobState::Running, "nmap", "10.0.0.6")),
        Some(&port),
    );
    let mut failed = row(6, JobState::Failed, "nmap", "10.0.0.6");
    failed.exit_code = None;
    failed.error = Some("not installed".into());
    let reqs = notice(&mut j, changed(failed), Some(&port));
    assert_eq!(toasts(&reqs), ["nmap failed · not installed"]);
    // A long reason stays in the output, not the toast; escapes never
    // reach a toast raw.
    let mut j = Jobs::default();
    let mut r = row(7, JobState::Running, "nmap\u{202e}", "10.0.0.7");
    notice(&mut j, changed(r.clone()), Some(&port));
    r.state = JobState::Failed;
    r.error = Some("spawn: an unusually long reason for a toast".into());
    let reqs = notice(&mut j, changed(r), Some(&port));
    let t = toasts(&reqs);
    assert_eq!(t, ["nmap\\u{202e} failed · see Output"]);
}

/// The out-of-scope `Run ffuf?` dialog for a long ffuf command whose
/// wordlist path holds a run of spaces and a control byte.
fn ffuf_confirm() -> Dialog {
    let port = FakePort::new(Arc::new(AlwaysConfirm));
    let mut j = Jobs::default();
    act(&mut j, Action::Jobs(JobsCmd::New), Some(&port));
    act(&mut j, Action::Jobs(JobsCmd::FormTool(1)), Some(&port));
    act(&mut j, Action::Jobs(JobsCmd::FormField(1)), Some(&port));
    type_in(&mut j, "https://app.test/api/v2/FUZZ?debug=1");
    act(&mut j, Action::FocusNext, Some(&port));
    type_in(&mut j, "/x/my  lists/raft-large-words.txt");
    let reqs = act(&mut j, Action::Confirm, Some(&port));
    dialog(&reqs).expect("asks").clone()
}

#[test]
fn the_confirm_shows_the_command_exactly() {
    let d = ffuf_confirm();
    assert_eq!(d.title, "Run ffuf?");
    assert_eq!(d.exact, [0]);
    assert!(
        d.message[0].contains("'/x/my  lists/raft-large-words.txt'"),
        "{}",
        d.message[0]
    );
    for (w, h) in [(80, 24), (60, 16)] {
        let mut app = App::sized(w, h);
        app.act(Action::SelectTab(ToolId::Tools.tab()));
        app.request(AppRequest::Confirm(Box::new(d.clone())));
        app.resize(w, h);
        app.settle();
        let screen = app.screen();
        // Rows of the dialog joined back: every character of the command
        // is there, the double space included.
        let joined: String = screen
            .lines()
            .map(|l| l.trim_matches(|c: char| c == ' ' || "┃│".contains(c)))
            .collect();
        assert!(joined.contains("my  lists"), "{screen}");
        assert!(screen.contains("Not in scope"), "{screen}");
        assert!(
            screen.contains("Tab, Enter runs it · A adds to scope · Esc cancels"),
            "{screen}"
        );
        assert!(screen.contains("[ Cancel ]"), "{screen}");
    }
    let mut app = App::sized(80, 24);
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    app.request(AppRequest::Confirm(Box::new(d.clone())));
    app.resize(80, 24);
    app.settle();
    assert_screen!(app, "jobs_confirm_ffuf");
    let mut app = App::sized(60, 16);
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    app.request(AppRequest::Confirm(Box::new(d)));
    app.resize(60, 16);
    app.settle();
    assert_screen!(app, "jobs_confirm_ffuf");
}

#[test]
fn the_confirm_escapes_hostile_command_text() {
    let port = FakePort::new(Arc::new(AlwaysConfirm));
    let mut j = Jobs::default();
    let mut request = JobRequest::new(
        hexe_core::tools::CommandSpec::new("nmap").args(["-oX", "-", "a.test\u{202e}\u{1b}[2J"]),
        JobMeta::new(
            "nmap",
            "nmap",
            "a.test",
            vec!["a.test".into()],
            JobScope::allowed(),
        ),
    );
    request.meta.parser = None;
    let mut cx = ToolCx::default();
    j.vet_and_ask(request, Some(&port), true, &mut cx);
    let reqs = cx.take_requests();
    let d = dialog(&reqs).expect("asks").clone();
    let mut app = App::sized(80, 24);
    app.request(AppRequest::Confirm(Box::new(d)));
    app.resize(80, 24);
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("\\u{202e}\\x1b[2J"), "{screen}");
    for c in app.buffer().content() {
        assert!(
            !c.symbol()
                .chars()
                .any(|ch| ch.is_control() || ch == '\u{202e}'),
            "raw {:?}",
            c.symbol()
        );
    }
}

#[test]
fn retargeting_extra_args_are_named_and_never_plainly_in_scope() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    let mut request = JobRequest::new(
        hexe_core::tools::CommandSpec::new("ffuf").args([
            "-u",
            "https://a.test/FUZZ",
            "-x",
            "http://127.0.0.1:8080",
            "-H",
            "Host: evil.test",
        ]),
        JobMeta::new(
            "ffuf",
            "ffuf",
            "https://a.test/FUZZ",
            vec!["a.test".into()],
            JobScope::allowed(),
        ),
    );
    request.meta.parser = j.registry.get("ffuf").cloned();
    let mut cx = ToolCx::default();
    j.vet_and_ask(request, Some(&port), true, &mut cx);
    let reqs = cx.take_requests();
    let d = dialog(&reqs).expect("asks");
    assert_eq!(d.exact, [0, 1]);
    assert_eq!(
        d.message[1],
        "Also points the run elsewhere: -x http://127.0.0.1:8080 · -H Host: evil.test"
    );
    // The target itself is in scope: the line says so, and why it asks.
    assert_eq!(
        d.message[2],
        "In scope: https://a.test/FUZZ · hexe cannot check where those \
         arguments go · runs only if you confirm (recorded)"
    );
    assert_eq!(d.message.len(), 3, "{:?}", d.message);
    assert!(d.destructive);
    assert_eq!(d.selected, Button::Cancel);
    assert!(!d.accelerators);
}

/// ffuf on `https://a.test/FUZZ` with `-x` (retargets the run).
fn retargeting_ffuf() -> JobRequest {
    JobRequest::new(
        hexe_core::tools::CommandSpec::new("ffuf").args([
            "-u",
            "https://a.test/FUZZ",
            "-x",
            "http://127.0.0.1:8080",
        ]),
        JobMeta::new(
            "ffuf",
            "ffuf",
            "https://a.test/FUZZ",
            vec!["a.test".into()],
            JobScope::allowed(),
        ),
    )
}

#[test]
fn retargeting_args_on_an_out_of_scope_target_still_say_not_in_scope() {
    let port = FakePort::new(Arc::new(AlwaysConfirm));
    let mut j = Jobs::default();
    let mut cx = ToolCx::default();
    j.vet_and_ask(retargeting_ffuf(), Some(&port), true, &mut cx);
    let reqs = cx.take_requests();
    let d = dialog(&reqs).expect("asks");
    assert_eq!(
        d.message[2],
        "Not in scope: https://a.test/FUZZ · runs only if you confirm (recorded)"
    );
    assert!(d.destructive);
    assert_eq!(d.selected, Button::Cancel);
}

#[test]
fn the_scope_line_names_each_case() {
    use Decision::*;
    assert_eq!(
        scope_line("a.test", true, Allowed, false),
        "In scope: a.test"
    );
    assert_eq!(
        scope_line("a.test", false, Allowed, true),
        "In scope: a.test · hexe cannot check where those arguments go · \
         runs only if you confirm (recorded)"
    );
    for own in [NeedsConfirmation, Denied] {
        for retargets in [false, true] {
            assert_eq!(
                scope_line("a.test", false, own, retargets),
                "Not in scope: a.test · runs only if you confirm (recorded)"
            );
        }
    }
}

/// A scope that can change between the confirmation and the submit.
#[derive(Debug, Default)]
struct Switch(std::sync::atomic::AtomicU8);

impl Switch {
    fn set(&self, d: Decision) {
        let v = match d {
            Decision::Allowed => 0,
            Decision::NeedsConfirmation => 1,
            Decision::Denied => 2,
        };
        self.0.store(v, std::sync::atomic::Ordering::SeqCst);
    }
}

impl TargetPolicy for Switch {
    fn check(&self, _host: &str) -> Decision {
        match self.0.load(std::sync::atomic::Ordering::SeqCst) {
            0 => Decision::Allowed,
            1 => Decision::NeedsConfirmation,
            _ => Decision::Denied,
        }
    }
}

/// Confirms an in-scope nmap run on `target` from the form; returns the
/// submit's request id.
fn confirm_in_scope(j: &mut Jobs, port: &FakePort, target: &str) -> RequestId {
    act(j, Action::Jobs(JobsCmd::New), Some(port));
    type_in(j, target);
    let reqs = act(j, Action::Confirm, Some(port));
    let d = dialog(&reqs).expect("asks");
    assert_eq!(d.message[1], format!("In scope: {target}"));
    let what = j.questions.answer(d.id).expect("asked");
    let mut cx = ToolCx::default();
    j.answered(what, Some(port), &mut cx);
    assert_eq!(port.submitted.borrow().len(), 1);
    u64::try_from(port.calls().len()).unwrap_or(0)
}

/// No verdict name (`Allowed`, `NeedsConfirmation`, `Denied`) on screen.
fn no_jargon(texts: &[String]) {
    for t in texts {
        for word in ["Allowed", "NeedsConfirmation", "Denied", "decision"] {
            assert!(!t.contains(word), "{t}");
        }
    }
}

#[test]
fn a_stricter_scope_at_submit_asks_again_in_plain_words() {
    let switch = Arc::new(Switch::default());
    let port = FakePort::new(switch.clone());
    let mut j = Jobs::default();
    let request = confirm_in_scope(&mut j, &port, "10.0.0.5");
    // The host left scope before the engine checked it.
    switch.set(Decision::NeedsConfirmation);
    let error = hexe_core::jobs::JobError::ScopeChanged {
        vetted: Decision::Allowed,
        now: Decision::NeedsConfirmation,
    }
    .to_string();
    let reqs = notice(
        &mut j,
        EngineNotice::Jobs {
            request,
            result: Err(error),
        },
        Some(&port),
    );
    assert!(toasts(&reqs).is_empty(), "the dialog says it: {reqs:?}");
    let d = dialog(&reqs).expect("asks again with the new verdict");
    assert_eq!(d.title, "Run nmap?");
    assert_eq!(
        d.message[1],
        "Not run · scope changed: 10.0.0.5 is no longer in scope · review it again"
    );
    assert_eq!(
        d.message[2],
        "Not in scope: 10.0.0.5 · runs only if you confirm (recorded)"
    );
    assert_eq!(d.exact, [0, 1]);
    no_jargon(&d.message);
    // Never run without the new answer; Cancel is the default.
    assert!(d.destructive);
    assert_eq!(d.selected, Button::Cancel);
    assert_eq!(port.submitted.borrow().len(), 1, "nothing re-sent");
    // Confirming records an override this time.
    let what = j.questions.answer(d.id).expect("asked");
    let mut cx = ToolCx::default();
    j.answered(what, Some(&port), &mut cx);
    let sent = port.submitted.borrow();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].meta.scope.decision, Decision::NeedsConfirmation);
    assert!(sent[1].meta.scope.overridden.is_some());
}

#[test]
fn a_target_excluded_at_submit_says_so_within_48_cells() {
    let switch = Arc::new(Switch::default());
    let port = FakePort::new(switch.clone());
    let mut j = Jobs::default();
    let request = confirm_in_scope(&mut j, &port, "10.0.0.5");
    switch.set(Decision::Denied);
    let error = hexe_core::jobs::JobError::NotPermitted(Decision::Denied).to_string();
    let reqs = notice(
        &mut j,
        EngineNotice::Jobs {
            request,
            result: Err(error),
        },
        Some(&port),
    );
    assert!(dialog(&reqs).is_none(), "an excluded target is never asked");
    let t = toasts(&reqs);
    assert_eq!(t, ["Not run · 10.0.0.5 is now excluded from scope"]);
    no_jargon(&t);
    // A long URL is cut from the left: its end names it.
    let long = excluded_now_text("https://a-very-long-host.example.internal/admin");
    assert_eq!(long, "Not run · …rnal/admin is now excluded from scope");
    assert_eq!(columns::cells(&long), 48);
    // Hostile text stays escaped.
    let hostile = excluded_now_text("a\u{1b}.test");
    assert!(hostile.contains("\\x1b"), "{hostile}");
    assert!(!hostile.contains('\u{1b}'));
}

#[test]
fn other_refusals_toast_the_engine_reason_in_plain_words() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    let request = confirm_in_scope(&mut j, &port, "10.0.0.5");
    // Scope is as confirmed again (a race): the engine's own words.
    let error = hexe_core::jobs::JobError::ScopeChanged {
        vetted: Decision::Allowed,
        now: Decision::NeedsConfirmation,
    }
    .to_string();
    let reqs = notice(
        &mut j,
        EngineNotice::Jobs {
            request,
            result: Err(error),
        },
        Some(&port),
    );
    let t = toasts(&reqs);
    assert_eq!(t, ["Not run · scope changed · review it again"]);
    no_jargon(&t);
    for d in [
        Decision::Allowed,
        Decision::NeedsConfirmation,
        Decision::Denied,
    ] {
        let e = hexe_core::jobs::JobError::NotPermitted(d).to_string();
        no_jargon(std::slice::from_ref(&e));
        assert!(columns::cells(&format!("Not run · {e}")) <= 48, "{e}");
    }
}

#[test]
fn the_cut_mode_toast_teaches_the_way_back() {
    let mut j = Jobs::default();
    let reqs = act(&mut j, Action::Jobs(JobsCmd::ToggleWrap), None);
    assert_eq!(
        toasts(&reqs),
        ["Output lines are cut at the edge · alt+z wraps"]
    );
    let reqs = act(&mut j, Action::Jobs(JobsCmd::ToggleWrap), None);
    assert_eq!(toasts(&reqs), ["Output wraps"]);
}

#[test]
fn the_form_key_line_drops_tab_first() {
    assert_eq!(
        render::form_keys(80),
        "Enter shows the command · Tab next field · Esc cancels"
    );
    assert_eq!(
        render::form_keys(53),
        "Enter shows the command · Esc cancels"
    );
}

#[test]
fn snapshot_panel_and_ffuf_form_60x16() {
    let app = panel(60, 16);
    assert_screen!(app, "jobs_panel");
    let mut app = App::sized(60, 16);
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    app.keys("n");
    let (x, y) = app.find_text(" ffuf ");
    app.click(x + 1, y);
    let (x, y) = app.find_text("Target");
    app.click(x + 12, y);
    app.type_text("https://app.test/FUZZ");
    assert!(app.screen().contains("Wordlist"), "{}", app.screen());
    assert_screen!(app, "jobs_form_ffuf");
}

// ---- S4 fix round (QA-152, 154, 157, 158) ----------------------------------------

/// QA-158: `r` on a job whose command was not kept (it held a secret)
/// opens the Run a tool form with its tool and target and a note quoting
/// the stored, masked command, instead of a dead-end toast.
#[test]
fn a_job_without_its_command_offers_to_retype_it() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    let mut secret = row(7, JobState::Done, "nmap", "10.0.0.7");
    secret.rerunnable = false;
    secret.display_command = "nmap --script-args http.password=«redacted» 10.0.0.7".into();
    notice(&mut j, changed(secret), Some(&port));
    act(&mut j, Action::Jobs(JobsCmd::Rerun), Some(&port));
    let rerun = u64::try_from(port.calls().len()).unwrap();
    let reply = EngineNotice::Jobs {
        request: rerun,
        result: Err("job #7 cannot be re-run: its command was not kept".into()),
    };
    let reqs = notice(&mut j, reply, Some(&port));
    assert!(toasts(&reqs).is_empty(), "{:?}", toasts(&reqs));
    let form = j.form.as_ref().expect("the form opens");
    assert_eq!(form.tool_id(), "nmap");
    assert_eq!(form.target.text(), "10.0.0.7");
    let note = form.note.as_deref().unwrap();
    assert!(note.contains("held a secret"), "{note}");
    assert!(note.contains("http.password=«redacted»"), "{note}");

    // Another refusal of a re-runnable row still toasts.
    let mut j = Jobs::default();
    let port = FakePort::new(Arc::new(AlwaysAllow));
    notice(
        &mut j,
        changed(row(8, JobState::Done, "nmap", "10.0.0.8")),
        Some(&port),
    );
    act(&mut j, Action::Jobs(JobsCmd::Rerun), Some(&port));
    let rerun = u64::try_from(port.calls().len()).unwrap();
    let reqs = notice(
        &mut j,
        EngineNotice::Jobs {
            request: rerun,
            result: Err("no job #8".into()),
        },
        Some(&port),
    );
    assert_eq!(toasts(&reqs), ["Not run again · no job #8"]);
    assert!(j.form.is_none());
}

/// The retype form, drawn: the note wraps above the fields, escaped.
#[test]
fn snapshot_retype_form_80x24() {
    let mut app = App::sized(80, 24);
    let mut j = Jobs::default();
    let mut form = RunForm::new(0, "10.0.0.7", "");
    form.note = Some(
        "Job #7 held a secret, so its command was not kept · retype what it needs. \
         It ran as: nmap -H 'Authorization: «redacted»' -sV 10.0.0.7"
            .into(),
    );
    j.form = Some(form);
    app.install(Box::new(j));
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    let screen = app.screen();
    assert!(screen.contains("held a secret"), "{screen}");
    assert_screen!(app, "retype_form_80x24");
}

/// QA-152 / QA-157 / QA-154: the run confirm shows an inline secret (the
/// one place it may appear), escapes a hostile label in its title and is
/// a review dialog (confirmable only while shown in full).
#[test]
fn the_confirm_shows_secrets_escapes_labels_and_needs_review() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    notice(
        &mut j,
        changed(row(5, JobState::Done, "nmap", "10.0.0.5")),
        Some(&port),
    );
    act(&mut j, Action::Jobs(JobsCmd::Rerun), Some(&port));
    let rerun = u64::try_from(port.calls().len()).unwrap();
    let request = JobRequest::new(
        hexe_core::tools::CommandSpec::new("nmap").args([
            "--script-args",
            "http.password=CANARY-5",
            "10.0.0.5",
        ]),
        JobMeta::new(
            "nmap",
            "evil\u{202e}\u{200b}x",
            "10.0.0.5",
            vec!["10.0.0.5".into()],
            JobScope::allowed(),
        ),
    );
    assert!(!request.display_command().contains("CANARY"));
    let reqs = notice(
        &mut j,
        EngineNotice::Jobs {
            request: rerun,
            result: Ok(JobsReply::Rerun {
                from: JobId(5),
                request: Box::new(request),
            }),
        },
        Some(&port),
    );
    let d = dialog(&reqs).expect("asks");
    assert_eq!(d.title, "Run evil\\u{202e}\\u{200b}x again?");
    assert!(
        d.message[0].contains("http.password=CANARY-5"),
        "{:?}",
        d.message
    );
    assert!(d.review);
}

/// QA-154: the Jobs confirm at 20×8 says it is too small and Enter does
/// not run it; Esc cancels.
#[test]
fn the_jobs_confirm_cannot_run_below_the_size_that_shows_it() {
    let mut app = App::sized(20, 8);
    let mut d = ffuf_confirm();
    d.review = true;
    app.request(AppRequest::Confirm(Box::new(d)));
    // The too-small dialog over the too-small screen (wrapped at 20).
    let screen = app.screen();
    assert!(screen.contains("review this"), "{screen}");
    assert!(!screen.contains("cut to fit"), "{screen}");
    assert!(!screen.contains("[ Run"), "{screen}");
    app.keys("enter");
    assert!(app.screen().contains("review this"), "still open");
    app.keys("esc");
    assert!(!app.screen().contains("review this"), "{}", app.screen());
}

// ---- L2: job ends told from any tab, live progress ------------------------------

/// An ffuf run as Target's `Run ▸` queues it.
fn ffuf_row(id: i64, state: JobState) -> JobSummary {
    let mut r = row(
        id,
        state,
        "ffuf: common paths",
        "http://127.0.0.1:8080/FUZZ",
    );
    r.tool = "ffuf".into();
    r.display_command = "ffuf -u http://127.0.0.1:8080/FUZZ -w /usr/share/seclists/common.txt \
         -noninteractive -of json -o /tmp/job/out.json"
        .into();
    r
}

fn ffuf_live(id: i64, line: &str) -> EngineNotice {
    EngineNotice::JobLive {
        id: JobId(id),
        live: hexe_core::jobs::JobLive {
            stream: Stream::Stderr,
            line: Some(line.to_owned()),
            progress: hexe_core::jobs::parse_progress(line),
        },
    }
}

const PROGRESS: &str =
    ":: Progress: [412/4614] :: Job [1/1] :: 38 req/sec :: Duration: [0:00:12] :: Errors: 0 ::";

/// QA-203: an ffuf run from a service counts the URLs it kept (as the
/// service's URLs row does), not every valid hit; the ones for another
/// host are added when that fits.
#[test]
fn the_ffuf_end_toast_counts_what_was_kept() {
    let tally = |kept, foreign| hexe_core::assets::UrlTally {
        foreign_hosts: Vec::new(),
        job_id: Some(JobId(1)),
        kept,
        invalid: 10,
        foreign,
        capped: 0,
    };
    // On the Tools tab (no key in the toast) there is room for it.
    let mut app = App::sized(100, 24);
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    let mut done = ffuf_row(1, JobState::Done);
    done.label = "ffuf".into();
    done.results = 6;
    done.urls = Some(tally(2, 4));
    app.notice(changed(ffuf_row(1, JobState::Running)));
    app.notice(changed(done.clone()));
    let t = app.toast();
    assert!(t.starts_with("ffuf done · 2 URLs · 4 elsewhere"), "{t}");
    assert!(!t.contains('6'), "{t}");
    // Elsewhere the key stays and `elsewhere` gives way.
    app.act(Action::SelectTab(ToolId::Proxy.tab()));
    app.tick(5_000);
    done.id = JobId(4);
    app.notice(changed(ffuf_row(4, JobState::Running)));
    app.notice(changed(done));
    let t = app.toast();
    assert!(t.starts_with("ffuf done · 2 URLs · "), "{t}");
    assert!(t.ends_with(" shows it"), "{t}");
    // A long label.
    app.tick(5_000);
    let mut long = ffuf_row(2, JobState::Done);
    long.label = "ffuf: common paths".into();
    long.results = 6;
    long.urls = Some(tally(2, 4));
    app.notice(changed(ffuf_row(2, JobState::Running)));
    app.notice(changed(long));
    let t = app.toast();
    assert!(t.contains("done · 2 URLs"), "{t}");
    assert!(!t.contains("6 URLs"), "{t}");
    // Nothing kept.
    app.tick(5_000);
    let mut none = ffuf_row(3, JobState::Done);
    none.label = "ffuf".into();
    none.results = 4;
    none.urls = Some(tally(0, 4));
    app.notice(changed(ffuf_row(3, JobState::Running)));
    app.notice(changed(none));
    assert!(
        app.toast().starts_with("ffuf done · no URLs"),
        "{}",
        app.toast()
    );
}

/// QA-188 (L2): a job started from Target ends while Target is shown, and
/// the status bar says so, naming the run, with the key that goes there.
#[test]
fn a_job_end_is_told_on_any_tab() {
    let mut app = App::sized(100, 24);
    app.act(Action::SelectTab(ToolId::Target.tab()));
    app.notice(changed(ffuf_row(1, JobState::Queued)));
    app.notice(changed(ffuf_row(1, JobState::Running)));
    assert_eq!(app.toast(), "", "nothing to say yet");
    let mut done = ffuf_row(1, JobState::Done);
    done.results = 37;
    app.notice(changed(done));
    // `ffuf: common paths done · 37 URLs` with the key is over 44 cells:
    // the tool's name keeps the key.
    let t = app.toast();
    assert!(t.starts_with("ffuf done · 37 URLs · "), "{t}");
    assert!(t.ends_with(" shows it"), "{t}");
    assert!(
        crate::ui::width(&t) + 2 <= crate::toast::BUDGET as u16,
        "{t}"
    );
    assert_eq!(app.active(), ToolId::Target, "never switches tab");

    // Failed and cancelled, later (not coalesced), on Proxy.
    app.act(Action::SelectTab(ToolId::Proxy.tab()));
    app.tick(5_000);
    app.notice(changed(ffuf_row(2, JobState::Running)));
    let mut failed = ffuf_row(2, JobState::Failed);
    failed.exit_code = Some(2);
    app.notice(changed(failed));
    let t = app.toast();
    assert!(t.starts_with("ffuf failed (exit 2) · "), "{t}");
    // L2 UX 5: a lighter end waits for the warning to go, then shows.
    app.tick(5_000);
    app.notice(changed(ffuf_row(3, JobState::Running)));
    app.notice(changed(ffuf_row(3, JobState::Cancelled)));
    assert!(
        app.toast().starts_with("ffuf failed (exit 2)"),
        "{}",
        app.toast()
    );
    app.tick(1_000);
    assert!(
        app.toast().starts_with("ffuf cancelled · "),
        "{}",
        app.toast()
    );
}

/// A finished nmap job whose output went into Services as `job #N nmap`
/// (L1; the import is kept on the row).
fn imported_row(id: i64, hosts_new: u32) -> JobSummary {
    let mut r = row(id, JobState::Done, "nmap", "192.0.2.10");
    r.results = 11;
    r.import = Some(hexe_core::jobs::JobImport::Imported {
        import_id: id + 100,
        name: format!("job #{id} nmap"),
        hosts_new,
        hosts_up: hosts_new.max(1),
        services_seen: 9,
        skipped: 0,
    });
    r
}

/// An nmap job whose output the import refused (L1).
fn refused_row(id: i64) -> JobSummary {
    let mut r = row(id, JobState::Done, "nmap", "192.0.2.10");
    r.import = Some(hexe_core::jobs::JobImport::Refused {
        reason: "this is nmap's normal output · import the .xml (-oX/-oA) or the .gnmap (-oG)"
            .into(),
    });
    r
}

/// L1 + L2 in one voice: an nmap job ending off the Tools tab shows
/// exactly one toast, its end with the import's counts and the
/// `jobs.show` key when it fits; on the Tools tab it is quiet (no key).
#[test]
fn an_nmap_job_feeding_services_shows_exactly_one_toast() {
    let mut app = App::sized(100, 24);
    app.act(Action::SelectTab(ToolId::Target.tab()));
    app.notice(changed(row(1, JobState::Running, "nmap", "192.0.2.10")));
    let before = app.toasts_shown();
    app.notice(changed(imported_row(1, 2)));
    assert_eq!(app.toasts_shown(), before + 1, "one toast, not two");
    assert_eq!(app.toast(), "nmap done · 2 new hosts · 9 services");
    assert!(!app.toast().contains("results"), "no generic done toast");
    // L2 UX 1: the import toast's key goes to that job, Output shown.
    app.act(Action::Jobs(JobsCmd::Show));
    assert_eq!(app.active(), ToolId::Tools);
    let screen = app.screen();
    assert_eq!(jobs(&app).selected, Some(JobId(1)));
    assert!(screen.contains("✓ nmap"), "its section: {screen}");
    app.keys("enter");
    app.settle();
    assert_eq!(jobs(&app).lower, Lower::Output);
    assert!(app.screen().contains("#1 nmap · done"), "{}", app.screen());

    let mut app = App::sized(100, 24);
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    app.notice(changed(row(2, JobState::Running, "nmap", "192.0.2.10")));
    app.notice(changed(imported_row(2, 1)));
    assert_eq!(app.toast(), "nmap done · 1 new host · 9 services");
}

/// The skipped generic toast still counts towards a burst summary, a
/// refused import makes the summary a warning (`not imported`), and a
/// failed nmap job keeps L2's failure toast.
#[test]
fn an_imported_job_counts_in_a_burst_and_failures_stay_l2s() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    for id in 1..=3 {
        notice(
            &mut j,
            changed(row(id, JobState::Running, "nmap", "192.0.2.10")),
            Some(&port),
        );
    }
    let now = std::time::Instant::now();
    let mut cx = ToolCx::at(None, now);
    j.notice(&changed(imported_row(1, 2)), Some(&port), &mut cx);
    assert_eq!(
        toasts(&cx.take_requests()),
        ["nmap done · 2 new hosts · 9 services"]
    );
    let mut cx = ToolCx::at(None, now + Duration::from_millis(500));
    j.notice(
        &changed(row(2, JobState::Done, "nmap", "192.0.2.10")),
        Some(&port),
        &mut cx,
    );
    assert_eq!(
        toasts(&cx.take_requests()),
        ["2 jobs done · M-Sh-J shows it"]
    );
    let mut cx = ToolCx::at(None, now + Duration::from_millis(900));
    j.notice(&changed(refused_row(3)), Some(&port), &mut cx);
    let reqs = cx.take_requests();
    assert_eq!(toasts(&reqs), ["Jobs: 2 done · 1 not imported"]);
    assert!(matches!(
        reqs.first(),
        Some(AppRequest::ToastFit {
            level: ToastLevel::Warn,
            ..
        })
    ));
    notice(
        &mut j,
        changed(row(4, JobState::Running, "nmap", "192.0.2.10")),
        Some(&port),
    );
    let mut cx = ToolCx::at(None, now + Duration::from_secs(10));
    let mut f = row(4, JobState::Failed, "nmap", "192.0.2.10");
    f.exit_code = Some(1);
    j.notice(&changed(f), Some(&port), &mut cx);
    assert_eq!(
        toasts(&cx.take_requests()),
        ["nmap failed (exit 1) · M-Sh-J shows it"]
    );
    // Alone, a refused import warns; when the reason will not fit with the
    // key, the name and the key stay (the whole reason is in the Jobs row;
    // L1/L4).
    notice(
        &mut j,
        changed(row(5, JobState::Running, "nmap", "192.0.2.10")),
        Some(&port),
    );
    let mut cx = ToolCx::at(None, now + Duration::from_secs(20));
    j.notice(&changed(refused_row(5)), Some(&port), &mut cx);
    let reqs = cx.take_requests();
    assert_eq!(toasts(&reqs), ["nmap not imported · M-Sh-J shows it"]);
}

/// L1 must-fix 1: the import is told in Results (kept with the job),
/// a refused one's section is marked `!`, and `[ Show in Services ]` goes
/// to Target › Services by click, Enter on Results and `s`.
#[test]
fn results_say_the_import_and_show_in_services_goes_there() {
    let results_of = |r: JobSummary| {
        let port = FakePort::new(Arc::new(AlwaysAllow));
        let mut j = Jobs::default();
        notice(&mut j, changed(r.clone()), Some(&port));
        act(&mut j, Action::Jobs(JobsCmd::Results), Some(&port));
        let rec = JobRecord {
            summary: r,
            argv_redacted: vec!["nmap".into()],
            output: Vec::new(),
            parsed: Vec::new(),
            fresh: Vec::new(),
            transcript: Vec::new(),
            spec: None,
        };
        let reply = EngineNotice::Jobs {
            request: u64::try_from(port.calls().len()).unwrap_or(0),
            result: Ok(JobsReply::Record(Box::new(rec))),
        };
        notice(&mut j, reply, Some(&port));
        let mut app = App::sized(100, 24);
        app.install(Box::new(j));
        app.act(Action::SelectTab(ToolId::Tools.tab()));
        app.settle();
        app
    };
    let mut app = results_of(refused_row(3));
    let screen = app.screen();
    assert!(
        screen.contains("Not imported · this is nmap's normal output"),
        "{screen}"
    );
    assert!(screen.contains("(-oG)"), "the reason in full: {screen}");
    assert!(!screen.contains("Show in Map"), "{screen}");
    app.keys("esc");
    app.settle();
    assert!(app.screen().contains("! nmap"), "{}", app.screen());

    let mut app = results_of(imported_row(4, 2));
    let screen = app.screen();
    assert!(
        screen.contains("Imported into Map › surface as job #4 nmap · 2 new hosts"),
        "{screen}"
    );
    // The lens status line writes the hint in lower case.
    assert!(screen.contains("s Map"), "status hint: {screen}");
    let (x, y) = app.find_text("[ Show in Map ]");
    app.click(x + 2, y);
    assert_eq!(app.active(), ToolId::Target);
    // The lens draws the hosts and their services on Map › surface.
    assert!(app.screen().contains("surface  scope"), "{}", app.screen());

    // The key, from the sections.
    let mut app = results_of(imported_row(4, 2));
    app.keys("esc s");
    assert_eq!(app.active(), ToolId::Target);
    // Enter on the Results pane (it has the keys since it was opened).
    let mut app = results_of(imported_row(4, 2));
    app.act(Action::Confirm);
    assert_eq!(app.active(), ToolId::Target);
}

/// L1/L4: the Results pane of a job whose output the import refused, at
/// 80×24 (the `! done` row, the reason, no `Show in Services`).
#[test]
fn jobs_results_l1_refused_at_80x24() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs {
        clock: at(1_700_000_000 + 600),
        ..Jobs::default()
    };
    let r = refused_row(3);
    notice(&mut j, changed(r.clone()), Some(&port));
    act(&mut j, Action::Jobs(JobsCmd::Results), Some(&port));
    let rec = JobRecord {
        summary: r,
        argv_redacted: vec!["nmap".into()],
        output: Vec::new(),
        parsed: Vec::new(),
        fresh: Vec::new(),
        transcript: Vec::new(),
        spec: None,
    };
    notice(
        &mut j,
        EngineNotice::Jobs {
            request: u64::try_from(port.calls().len()).unwrap_or(0),
            result: Ok(JobsReply::Record(Box::new(rec))),
        },
        Some(&port),
    );
    let mut app = App::sized(80, 24);
    app.install(Box::new(j));
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    app.settle();
    assert!(app.screen().contains("Not imported"), "{}", app.screen());
    assert_screen!(app, "jobs_results_l1_refused");
}

/// QA-199: a refused import says its reason once (not the parser's error
/// too), word-wrapped, outcome first; on a small pane the outcome stays
/// and the detail is cut with `…`.
#[test]
fn a_refused_import_head_reads_once_wrapped_at_words() {
    let reason = "the scan file ends early · nmap was stopped or has not finished? \
                  Re-run it, or import the finished /home/user/scans/2026/acme/full-tcp.xml";
    let results_at = |w: u16, h: u16| {
        let mut r = row(7, JobState::Done, "nmap", "192.0.2.10");
        r.error = Some(format!(
            "could not parse the output: cannot parse nmap output: {reason}"
        ));
        r.import = Some(hexe_core::jobs::JobImport::Refused {
            reason: reason.into(),
        });
        let port = FakePort::new(Arc::new(AlwaysAllow));
        let mut j = Jobs::default();
        notice(&mut j, changed(r.clone()), Some(&port));
        act(&mut j, Action::Jobs(JobsCmd::Results), Some(&port));
        let rec = JobRecord {
            summary: r,
            argv_redacted: vec!["nmap".into()],
            output: Vec::new(),
            parsed: Vec::new(),
            fresh: Vec::new(),
            transcript: Vec::new(),
            spec: None,
        };
        let reply = EngineNotice::Jobs {
            request: u64::try_from(port.calls().len()).unwrap_or(0),
            result: Ok(JobsReply::Record(Box::new(rec))),
        };
        notice(&mut j, reply, Some(&port));
        let mut app = App::sized(w, h);
        app.install(Box::new(j));
        app.act(Action::SelectTab(ToolId::Tools.tab()));
        app.settle();
        app.screen()
    };
    let screen = results_at(80, 24);
    assert_eq!(screen.matches("ends early").count(), 1, "once: {screen}");
    assert!(!screen.contains("could not parse"), "{screen}");
    assert!(
        screen.contains("Not imported · the scan file ends early"),
        "{screen}"
    );
    // Whole words only: no line ends inside one of these.
    for word in ["finished?", "stopped", "import"] {
        assert!(screen.contains(word), "{word} kept whole: {screen}");
    }
    insta::assert_snapshot!("jobs_results_refused_import_80x24", screen);
    for (w, h) in [(70, 18), (60, 16)] {
        let screen = results_at(w, h);
        assert!(screen.contains("Not imported ·"), "{w}x{h}: {screen}");
        assert!(screen.contains("No results"), "{w}x{h}: {screen}");
        if w == 60 {
            insta::assert_snapshot!("jobs_results_refused_import_60x16", screen);
        }
    }
}

#[test]
fn word_rows_break_at_spaces_then_slashes() {
    use super::render::{cut_rows, word_rows as rows};
    assert_eq!(rows("aaa bbb ccc", 7), ["aaa bbb", "ccc"]);
    assert_eq!(
        rows("see /home/user/scans/x.xml now", 12),
        ["see", "/home/user/", "scans/x.xml", "now"]
    );
    assert_eq!(rows("abcdefghij", 4), ["abcd", "efgh", "ij"]);
    assert_eq!(rows("", 4), [""]);
    assert_eq!(rows("a", 0), ["a"]);
    assert_eq!(rows("éé/éé", 1), ["é", "é", "/", "é", "é"]);
    // Cut to the room there is, the last kept line ending in `…`.
    let cut = cut_rows(rows("Not imported · one two three four", 14), 2, 14);
    assert_eq!(cut, ["Not imported ·", "one two three…"]);
    assert_eq!(cut_rows(vec!["a".into()], 0, 5), ["a"]);
}

/// L2 UX 1: `jobs.show` from another tab goes to the job the last toast
/// named, selected, with its Output shown.
#[test]
fn jobs_show_selects_the_job_the_toast_named() {
    let mut app = App::sized(100, 24);
    for id in 1..=3 {
        app.notice(changed(ffuf_row(id, JobState::Running)));
    }
    // The Results pane was showing; Show switches it to Output.
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    app.act(Action::Jobs(JobsCmd::Results));
    app.act(Action::SelectTab(ToolId::Target.tab()));
    let mut d = ffuf_row(2, JobState::Done);
    d.results = 4;
    app.notice(changed(d));
    app.act(Action::Jobs(JobsCmd::Show));
    assert_eq!(app.active(), ToolId::Tools);
    assert_eq!(jobs(&app).selected, Some(JobId(2)));
    assert!(
        app.screen().contains("✓ ffuf: common paths"),
        "its section: {}",
        app.screen()
    );
    open_output(&mut app);
    let screen = app.screen();
    assert!(screen.contains("#2 ffuf: common paths · done"), "{screen}");
    assert!(!screen.contains("Loading results"), "{screen}");

    // A burst with a failure: the first failed one.
    app.act(Action::SelectTab(ToolId::Proxy.tab()));
    app.tick(5_000);
    app.notice(changed(ffuf_row(1, JobState::Done)));
    let mut f = ffuf_row(3, JobState::Failed);
    f.exit_code = Some(1);
    app.notice(changed(f));
    app.act(Action::Jobs(JobsCmd::Show));
    assert_eq!(app.active(), ToolId::Tools);
    assert!(
        app.screen().contains("✗ ffuf: common paths"),
        "{}",
        app.screen()
    );
    open_output(&mut app);
    assert!(
        app.screen().contains("#3 ffuf: common paths · failed"),
        "{}",
        app.screen()
    );

    // A new job (Target's queued toast names it).
    app.act(Action::SelectTab(ToolId::Target.tab()));
    app.notice(changed(ffuf_row(4, JobState::Queued)));
    app.act(Action::Jobs(JobsCmd::Show));
    open_output(&mut app);
    assert!(
        app.screen().contains("#4 ffuf: common paths · queued"),
        "{}",
        app.screen()
    );
}

/// L2 UX 4: the live line shows only while Output follows, and the first
/// step up moves one line, not two.
#[test]
fn scrolling_up_from_a_live_line_moves_one_line() {
    let mut j = Jobs::default();
    let port = FakePort::new(Arc::new(AlwaysAllow));
    notice(&mut j, changed(ffuf_row(1, JobState::Running)), Some(&port));
    j.text_cols = 80;
    j.text_rows = 4;
    j.wrap = false;
    j.panes.set_focus(OUTPUT);
    let lines: Vec<OutputLine> = (0..10)
        .map(|i| line(i, Stream::Stdout, &format!("l{i}")))
        .collect();
    notice(
        &mut j,
        EngineNotice::JobOutput {
            id: JobId(1),
            lines,
        },
        None,
    );
    notice(&mut j, ffuf_live(1, PROGRESS), None);
    // Following: l7 l8 l9 + the live line.
    assert!(j.live_line().is_some());
    act(&mut j, Action::ScrollUp, None);
    assert!(!j.shown.follow);
    assert!(j.live_line().is_none(), "scrolled back: no live line");
    // Four rows from l6: l6 l7 l8 l9 (top one line up from l7).
    assert_eq!(j.shown.top, 6);
    act(&mut j, Action::ScrollDown, None);
    assert!(j.shown.follow, "one down follows again");
    assert!(j.live_line().is_some());
    // Wrapped, the same.
    j.wrap = true;
    act(&mut j, Action::ScrollUp, None);
    assert_eq!((j.shown.top, j.shown.top_row), (6, 0));
    act(&mut j, Action::ScrollDown, None);
    assert!(j.shown.follow);
}

/// L2 UX 4, drawn: scrolled back, the last row is a kept line.
#[test]
fn the_live_line_hides_while_output_is_scrolled_back() {
    let mut app = progress_panel(80, 24);
    let lines: Vec<OutputLine> = (3..30)
        .map(|i| line(i, Stream::Stdout, &format!("row {i}")))
        .collect();
    app.notice(EngineNotice::JobOutput {
        id: JobId(7),
        lines,
    });
    assert!(app.screen().contains(":: Progress: [412/4614]"));
    let (x, y) = app.find_text("row 29");
    app.wheel(x, y, -1);
    let screen = app.screen();
    assert!(!screen.contains(":: Progress: [412/4614]"), "{screen}");
    app.wheel(x, y, 5);
    assert!(
        app.screen().contains(":: Progress: [412/4614]"),
        "{}",
        app.screen()
    );
}

/// L2 UX 7: exited 0 but nothing readable is marked `!` in the section
/// too, in the warning colour, not `✓`.
#[test]
fn done_without_readable_output_is_marked_in_its_section() {
    let mut app = panel(80, 24);
    app.notice(changed(ffuf_row(7, JobState::Running)));
    let mut d = ffuf_row(7, JobState::Done);
    d.error = Some("no output: cannot read /tmp/x/out.json".into());
    app.notice(changed(d));
    go(&mut app, 7);
    // The toast has a `!` too: the title is the one above the buttons.
    let (gx, gy) = app.find_text("! ffuf: common paths");
    let (_, by) = app.find_text("Copy command");
    assert_eq!(gy + 1, by, "{}", app.screen());
    assert!(!app.screen().contains("✓ ffuf"), "{}", app.screen());
    let theme = &app.state.theme;
    assert_eq!(app.buffer().cell((gx, gy)).map(|c| c.fg), Some(theme.warn));
}

/// On the Tools tab the key would go nowhere: the label is shown whole.
#[test]
fn on_the_tools_tab_the_end_toast_has_no_key() {
    let mut app = App::sized(100, 24);
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    app.notice(changed(ffuf_row(1, JobState::Running)));
    let mut done = ffuf_row(1, JobState::Done);
    done.results = 1;
    app.notice(changed(done));
    assert_eq!(app.toast(), "ffuf: common paths done · 1 URL");
}

/// A burst of ends is one summary toast, not one per job.
#[test]
fn many_jobs_ending_together_share_one_toast() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    for id in 1..=6 {
        notice(
            &mut j,
            changed(ffuf_row(id, JobState::Running)),
            Some(&port),
        );
    }
    let now = std::time::Instant::now();
    let mut last = Vec::new();
    for id in 1..=5 {
        let mut cx = ToolCx::at(None, now + Duration::from_millis(100 * id as u64));
        j.notice(&changed(ffuf_row(id, JobState::Done)), Some(&port), &mut cx);
        last = toasts(&cx.take_requests());
        assert_eq!(last.len(), 1, "one toast per notice, replacing the last");
    }
    assert_eq!(last, ["5 jobs done · M-Sh-J shows it"]);
    let mut cx = ToolCx::at(None, now + Duration::from_millis(600));
    let mut f = ffuf_row(6, JobState::Failed);
    f.exit_code = Some(1);
    j.notice(&changed(f), Some(&port), &mut cx);
    let reqs = cx.take_requests();
    assert_eq!(toasts(&reqs), ["Jobs: 5 done · 1 failed · M-Sh-J shows it"]);
    assert!(matches!(
        reqs.first(),
        Some(AppRequest::ToastFit {
            level: ToastLevel::Warn,
            ..
        })
    ));
    // Past the window the next end is its own toast again.
    notice(&mut j, changed(ffuf_row(7, JobState::Running)), Some(&port));
    let mut cx = ToolCx::at(None, now + Duration::from_secs(10));
    j.notice(
        &changed(ffuf_row(7, JobState::Cancelled)),
        Some(&port),
        &mut cx,
    );
    assert_eq!(
        toasts(&cx.take_requests()),
        ["ffuf cancelled · M-Sh-J shows it"]
    );
}

/// Done with a store-side problem: told as a warning, in plain words.
#[test]
fn a_run_without_readable_output_says_so() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    notice(&mut j, changed(ffuf_row(1, JobState::Running)), Some(&port));
    let mut d = ffuf_row(1, JobState::Done);
    d.error = Some("no output: cannot read /tmp/x/out.json".into());
    let reqs = notice(&mut j, changed(d), Some(&port));
    // With the key nothing fits: the label, whole.
    assert_eq!(toasts(&reqs), ["ffuf: common paths done · no output file"]);
    assert!(matches!(
        reqs.first(),
        Some(AppRequest::ToastFit {
            level: ToastLevel::Warn,
            ..
        })
    ));
}

/// The Tools tab with a running ffuf job that reports progress, its
/// output open.
fn progress_panel(w: u16, h: u16) -> App {
    let mut app = panel(w, h);
    app.notice(changed(ffuf_row(7, JobState::Running)));
    go(&mut app, 7);
    open_output(&mut app);
    app.notice(EngineNotice::JobOutput {
        id: JobId(7),
        lines: vec![
            line(
                0,
                Stream::Stderr,
                "        /'___\\  /'___\\           /'___\\",
            ),
            line(1, Stream::Stderr, " :: Method           : GET"),
            line(
                2,
                Stream::Stderr,
                " :: URL              : http://127.0.0.1:8080/FUZZ",
            ),
        ],
    });
    app.notice(ffuf_live(7, PROGRESS));
    app.settle();
    app
}

/// QA-187 (L2): the running job's section and the Output header show
/// ffuf's progress; Output ends with the line ffuf is redrawing.
#[test]
fn ffuf_progress_shows_in_the_section_and_the_output() {
    let mut app = progress_panel(80, 24);
    let screen = app.screen();
    assert!(screen.contains("running · 412/4614 · 3 lines"), "{screen}");
    assert!(screen.contains(":: Progress: [412/4614]"), "{screen}");
    assert_screen!(app, "jobs_progress");
    app.keys("esc");
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("● ffuf: common paths"), "{screen}");
    assert!(
        screen.contains("412/4614 · about 1m 51s left"),
        "the section: {screen}"
    );
    // The widest one that still opens the output alone (108 cells beside
    // the hosts): the header says it all.
    let one = progress_panel(137, 40);
    let screen = one.screen();
    assert!(
        screen.contains("running · 412/4614 · 38 req/s · 0:12 · ETA 1:51 · 3 lines"),
        "{screen}"
    );
    // Side by side both show at once.
    let wide = progress_panel(200, 60);
    let screen = wide.screen();
    assert!(screen.contains("412/4614 · about 1m 51s left"), "{screen}");
    assert!(screen.contains(":: Progress: [412/4614]"), "{screen}");
    assert_screen!(wide, "jobs_progress");
}

/// A line that is not ffuf's progress is just shown; the row keeps its
/// word. Hostile bytes stay escaped.
#[test]
fn an_unknown_progress_format_shows_the_last_line() {
    let mut app = panel(80, 24);
    app.notice(changed(ffuf_row(7, JobState::Running)));
    go(&mut app, 7);
    open_output(&mut app);
    app.notice(ffuf_live(7, "scanning 40% \u{7}\u{202e}"));
    let screen = app.screen();
    assert!(screen.contains("scanning 40% \\x07\\u{202e}"), "{screen}");
    // Its section counts lines and makes no progress up.
    app.keys("esc");
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("● ffuf: common paths"), "{screen}");
    assert!(screen.contains("so far"), "{screen}");
    assert!(!screen.contains("40%"), "{screen}");
    open_output(&mut app);
    // The job ends: the live line goes with it.
    app.notice(changed(ffuf_row(7, JobState::Done)));
    assert!(!app.screen().contains("scanning 40%"), "{}", app.screen());
    assert!(app.state.tools[ToolId::Tools.index()]
        .modal()
        .map(|m| m.held())
        .unwrap_or_default()
        .iter()
        .all(|h| !h.contains("scanning")));
}

/// L2 review: whatever a live line still holds once CSI is stripped (OSC
/// 52, DCS, APC, 8-bit CSI and NEL as UTF-8 C1, bidi and zero-width
/// characters) is drawn escaped, never handed to the terminal; huge or
/// zero progress numbers neither panic nor overflow the row.
#[test]
fn hostile_live_lines_are_drawn_escaped() {
    let mut app = panel(80, 24);
    app.notice(changed(ffuf_row(7, JobState::Running)));
    go(&mut app, 7);
    open_output(&mut app);
    let hostile =
        "\u{1b}]52;c;eA==\u{7}\u{1b}P1$t\u{1b}\\\u{1b}_x\u{1b}\\\u{9b}31m\u{85}\u{202e}\u{200b}z";
    app.notice(ffuf_live(7, hostile));
    let screen = app.screen();
    assert!(screen.contains("\\x1b]52;c;eA==\\x07\\x1bP1$t"), "{screen}");
    assert!(
        screen.contains("\\u{9b}31m\\u{85}\\u{202e}\\u{200b}z"),
        "{screen}"
    );
    let raw = |c: char| {
        (c.is_control() && c != '\n')
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    assert!(!screen.chars().any(raw), "{screen:?}");
    for line in [
        format!(
            ":: Progress: [{0}/{0}] :: {0} req/sec :: Duration: [{0}] ::",
            u64::MAX
        ),
        ":: Progress: [0/0] :: 0 req/sec :: Duration: [0:00:00] ::".to_owned(),
        format!(":: Progress: [0/{}] :: 1 req/sec ::", u64::MAX),
    ] {
        app.notice(ffuf_live(7, &line));
        let screen = app.screen();
        assert!(screen.contains("#7"), "{screen}");
    }
}

// ---- HEXE's browser (Q10, note §11 T9) -----------------------------------

fn browser_plan() -> crate::engine::browser::BrowserPlanView {
    let mut plan = browser_plan_flat();
    // Hexglass's three flags, as core groups them.
    let argv = plan.argv.clone();
    let start = argv.find(" --disable-extensions-except=").unwrap();
    let end = argv.find(" http://hexe/").unwrap();
    plan.grouped = hexe_core::browser::args::GroupedArgv {
        text: format!("{}{}", &argv[..start], &argv[end..]),
        group: Some(hexe_core::browser::args::ArgvGroup {
            label: "Hexglass 0.1".into(),
            flags: argv[start + 1..end].split(' ').map(String::from).collect(),
            at: start,
        }),
    };
    plan
}

fn browser_plan_flat() -> crate::engine::browser::BrowserPlanView {
    let mut plan = browser_plan_raw();
    plan.grouped.text = plan.argv.clone();
    plan
}

fn browser_plan_raw() -> crate::engine::browser::BrowserPlanView {
    crate::engine::browser::BrowserPlanView {
        id: 3,
        browser: "/usr/lib/chromium/chromium · Chromium 156.0.8078.79 built on Debian".into(),
        proxy: "127.0.0.1:41873 (this browser only)".into(),
        profile: "/home/u/.local/share/hexe/projects/acme/browser/profile · kept with the project"
            .into(),
        trust: "the project's CA (HEXE CA 1a2b3c4d), in this profile only (key pin) · \
                Chromium shows a flag warning bar"
            .into(),
        scope: "refused (3 include rules)".into(),
        extension: "Hexglass 0.1 · channel 127.0.0.1:41874".into(),
        warnings: vec![
            "/usr/bin/chromium is a launcher script that adds flags of its own; HEXE starts \
             the browser binary directly"
                .into(),
        ],
        argv: "/usr/bin/setpriv --pdeathsig KILL -- /usr/lib/chromium/chromium \
               --user-data-dir=/home/u/.local/share/hexe/projects/acme/browser/profile \
               --proxy-server=http://127.0.0.1:41873 \
               --ignore-certificate-errors-spki-list=q83vEjRWeJA= --disable-quic \
               --disable-extensions-except=/home/u/.local/share/hexe/projects/acme/browser/profile/hexglass \
               --load-extension=/home/u/.local/share/hexe/projects/acme/browser/profile/hexglass \
               '--proxy-bypass-list=<-loopback>;127.0.0.1:41874' http://hexe/"
            .into(),
        grouped: hexe_core::browser::args::GroupedArgv {
            text: String::new(),
            group: None,
        },
        user_extensions: vec![],
        user_loaded: 0,
        waiting: vec![],
    }
}

fn browser_status() -> crate::engine::browser::BrowserStatus {
    crate::engine::browser::BrowserStatus {
        port: 41873,
        pid: 4242,
        requests: 214,
        refused: 12,
        self_traffic: 4,
        hosts: vec![(
            "cdn.example".into(),
            hexe_core::browser::policy::Refusal::OutOfScope,
            8,
        )],
        stderr: vec![],
        throwaway: false,
        upstream_unverified: false,
    }
}

#[test]
fn browser_confirm_dialog_shows_the_whole_argv() {
    use crate::engine::browser::BrowserNotice;
    for (w, h) in [(80, 24), (60, 16)] {
        let mut app = App::sized(w, h);
        app.act(Action::SelectTab(ToolId::Tools.tab()));
        app.notice(EngineNotice::Browser(BrowserNotice::Planned(Box::new(
            browser_plan(),
        ))));
        app.resize(w, h);
        app.settle();
        let screen = app.screen();
        assert!(screen.contains("Open HEXE's browser"), "{screen}");
        assert!(screen.contains("Launch"), "{screen}");
        assert_screen!(app, "browser_confirm");
    }
}

/// `docs/ux/browser.md` "Hexglass flags as one group": the token stands in
/// for the three flags (no `Extension` row, no scroll at 80x24); `x` and a
/// click on the token show them (the body then scrolls with the group row
/// in view) and hide them again; Launch works either way.
#[test]
fn browser_confirm_groups_hexglass_flags() {
    use crate::engine::browser::BrowserNotice;
    let mut app = App::sized(80, 24);
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    app.notice(EngineNotice::Browser(BrowserNotice::Planned(Box::new(
        browser_plan(),
    ))));
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("[Hexglass 0.1 · 3 flags ▸]"), "{screen}");
    assert!(!screen.contains("Extension"), "{screen}");
    assert!(!screen.contains("--load-extension"), "{screen}");
    assert!(!screen.contains('▼'), "the collapsed argv fits: {screen}");
    assert!(screen.contains("x flags"), "{screen}");
    app.keys("x");
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("▾ Hexglass 0.1"), "{screen}");
    assert!(screen.contains("--load-extension="), "{screen}");
    assert_screen!(app, "browser_confirm_group_open");
    // A click on the token closes it again.
    let at = app.find(|t| {
        matches!(t, crate::hit::HitTarget::ReleaseButton(a)
            if **a == Action::DialogExpandGroup)
    });
    app.click(at.0, at.1);
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("[Hexglass 0.1 · 3 flags ▸]"), "{screen}");
    // Without Hexglass the `Extension` row says why, and nothing groups.
    let mut flat = browser_plan_flat();
    flat.extension = "off ([browser] extension = false)".into();
    let d = super::browser::plan_dialog(&flat);
    assert!(d.message.iter().any(|m| m.starts_with("Extension off")));
    assert_eq!(d.group_expanded(), None);
    assert!(!d.keys.contains("flags"));
}

#[test]
fn browser_strip_running_and_unavailable() {
    use crate::engine::browser::BrowserNotice;
    let mut app = App::sized(80, 24);
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    app.notice(EngineNotice::Browser(BrowserNotice::Status(Box::new(
        browser_status(),
    ))));
    app.settle();
    let screen = app.screen();
    assert!(
        screen.contains("Browser · 127.0.0.1:41873 · 214 requests · 12 refused"),
        "{screen}"
    );
    assert!(screen.contains("[ Close ]"), "{screen}");
    assert_screen!(app, "browser_strip_running");
    let mut app = App::sized(80, 24);
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    app.notice(EngineNotice::Browser(BrowserNotice::Unavailable(
        hexe_core::browser::locate::Unavailable::NotFound {
            looked_for: hexe_core::browser::locate::BROWSER_NAMES.join(", "),
        }
        .reason(),
    )));
    app.settle();
    let screen = app.screen();
    assert!(
        screen.contains("HEXE's browser: No Chromium found"),
        "{screen}"
    );
    // UX must-fix: the install step is on screen at 80 columns (the fix
    // leads, the strip wraps), and the unbound launch action is named.
    let joined: String = screen
        .lines()
        .map(|l| l.trim_matches(|c: char| c == '┃' || c == '│' || c == ' '))
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        joined.contains("install your distribution's chromium package · then"),
        "{screen}"
    );
    assert!(
        joined.contains("Open HEXE's browser… in the palette"),
        "{screen}"
    );
    assert!(!screen.contains("{browser.launch}"), "{screen}");
    assert!(
        !screen.contains("chromium p\n"),
        "never split inside a word"
    );
    assert_screen!(app, "browser_strip_unavailable");
}

/// A config that sets `[proxy] upstream_tls_verify = false` itself.
fn unverified_by_choice() -> std::sync::Arc<crate::config::Config> {
    match crate::config::from_sources(
        std::path::Path::new("/nonexistent/hexe-test"),
        &crate::config::Sources {
            config: Some(
                "[proxy]\nupstream_tls_verify = false\n[tutorial]\nmode = \"off\"\n".to_owned(),
            ),
            keymap: None,
            theme: None,
        },
    ) {
        Ok(c) => std::sync::Arc::new(c),
        Err(e) => panic!("{e}"),
    }
}

/// Playtest B1 review, lens shell: verification is off by default, so the
/// strip's line is a standing note there, muted with a `!` (readable in 16
/// colours and without colour: the glyph and the words carry it), and it
/// gives way before the address and the counts at 80 columns. Only a
/// `false` the user wrote is drawn in `warn`, and that one outlasts them
/// (QA-1773).
#[test]
fn the_browser_strip_warns_only_about_a_chosen_unverified_upstream() {
    use crate::engine::browser::BrowserNotice;
    use crate::shell::lens::Lens;
    use crate::theme::Depth;
    let status = || {
        EngineNotice::Browser(BrowserNotice::Status(Box::new(
            crate::engine::browser::BrowserStatus {
                upstream_unverified: true,
                ..browser_status()
            },
        )))
    };
    let strip = |text: &str| -> (String, String) {
        let mut lines = text.lines().skip_while(|l| !l.contains("● Browser"));
        (
            lines.next().unwrap_or_default().to_owned(),
            lines.next().unwrap_or_default().to_owned(),
        )
    };
    const NOTE: &str = "! upstream certificates not verified";

    // The default (no key in any file), where the sections are widest
    // before the output stands beside them.
    let mut app = App::sized(110, 40);
    app.lens().no_panel();
    app.act(Lens::Jobs.go_action());
    app.notice(status());
    app.settle();
    let (line, _) = strip(&app.screen());
    assert!(line.contains(NOTE), "{line}");
    assert!(line.contains("214 requests") && line.contains("127.0.0.1:41873"));
    let at = line.find(NOTE).map(|b| line[..b].chars().count());
    let run_of = |styles: &str| -> String {
        // The style run (`from-to name`, half open) over the note's `!`.
        let at = at.unwrap_or(usize::MAX);
        styles
            .split(" | ")
            .find(|r| {
                let mut ends = r
                    .trim_start_matches([' ', '·'])
                    .split([' ', '-'])
                    .filter_map(|n| n.parse::<usize>().ok());
                matches!((ends.next(), ends.next()), (Some(a), Some(b)) if a <= at && at < b)
            })
            .unwrap_or_default()
            .to_owned()
    };
    let (_, styles) = strip(&app.styled());
    assert!(run_of(&styles).contains("text_muted"), "{styles}");
    assert!(!styles.contains("warn"), "{styles}");
    for depth in [Depth::C16, Depth::None] {
        let (line, styles) = strip(&app.styled_at(depth));
        assert!(line.contains(NOTE), "{depth:?}: {line}");
        assert!(!styles.contains("warn"), "{depth:?}: {styles}");
    }
    // 80 columns: the numbers stay, the note gives way.
    let mut narrow = App::sized(80, 24);
    narrow.lens();
    narrow.act(Lens::Jobs.go_action());
    narrow.notice(status());
    narrow.settle();
    let (line, _) = strip(&narrow.screen());
    assert!(!line.contains("upstream"), "{line}");
    assert!(line.contains("214 requests") && line.contains("12 refused"));
    assert!(line.contains("[ Close ]"), "{line}");

    // The user's own `false`: a warning, there and kept at 80.
    let _ = app.state.config_loaded(&unverified_by_choice(), true);
    app.settle();
    let (line, styles) = strip(&app.styled());
    assert!(line.contains(NOTE), "{line}");
    assert!(run_of(&styles).contains("warn"), "{styles}");
    let _ = narrow.state.config_loaded(&unverified_by_choice(), true);
    narrow.settle();
    let (line, _) = strip(&narrow.screen());
    assert!(line.contains(NOTE) && line.contains("12 refused"), "{line}");
    assert!(line.contains("[ Close ]"), "{line}");
}

/// QA-1773: with upstream verification switched off by the user the
/// running strip says so, in a segment that survives 80 columns; whole
/// segments are shed and `[ Close ]` stays.
#[test]
fn browser_strip_says_upstream_is_unverified() {
    use crate::engine::browser::BrowserNotice;
    let mut app = App::sized(80, 24);
    let _ = app.state.config_loaded(&unverified_by_choice(), true);
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    app.notice(EngineNotice::Browser(BrowserNotice::Status(Box::new(
        crate::engine::browser::BrowserStatus {
            upstream_unverified: true,
            ..browser_status()
        },
    ))));
    app.settle();
    let screen = app.screen();
    assert!(
        screen.contains("upstream certificates not verified"),
        "{screen}"
    );
    assert!(screen.contains("12 refused"), "{screen}");
    assert!(screen.contains("[ Close ]"), "{screen}");
    assert!(!screen.contains("most refused"), "shed first: {screen}");
    assert_screen!(app, "browser_strip_unverified");
}

/// UX should-fix: the branded-build warning in the confirm dialog.
#[test]
fn browser_confirm_dialog_warns_about_a_branded_build() {
    use crate::engine::browser::BrowserNotice;
    // Chrome never loads Hexglass, so nothing groups.
    let mut plan = browser_plan_flat();
    plan.browser = "/opt/google/chrome/chrome · Google Chrome 156.0.8078.79".into();
    plan.warnings = vec![hexe_core::browser::locate::branded_warning("Google Chrome")];
    // D12: Google Chrome ignores --load-extension; the line says why.
    plan.extension = hexe_core::browser::launch::EXTENSION_ON_CHROME.into();
    let mut app = App::sized(80, 24);
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    app.notice(EngineNotice::Browser(BrowserNotice::Planned(Box::new(
        plan,
    ))));
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("Branded build"), "{screen}");
    assert!(screen.contains("unavailable on Chrome"), "{screen}");
    assert_screen!(app, "browser_confirm_branded");
}

/// Item 8: `N refused` on the strip opens the refused-hosts list (mouse),
/// as does `browser.refused_hosts` (palette); out-of-scope rows offer Add
/// to scope, self-traffic and HEXE's own ports say they are always
/// refused.
#[test]
fn browser_refused_hosts_list_by_mouse_and_palette() {
    use crate::engine::browser::BrowserNotice;
    use hexe_core::browser::policy::Refusal;
    let mut app = App::sized(80, 24);
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    app.notice(EngineNotice::Browser(BrowserNotice::Status(Box::new(
        crate::engine::browser::BrowserStatus {
            hosts: vec![
                ("cdn.example".into(), Refusal::OutOfScope, 8),
                ("192.168.1.20".into(), Refusal::OutOfScope, 3),
                ("update.googleapis.com".into(), Refusal::SelfTraffic, 2),
                ("127.0.0.1".into(), Refusal::OwnPort, 1),
            ],
            ..browser_status()
        },
    ))));
    app.settle();
    let (x, y) = app.find(|t| {
        matches!(t, crate::hit::HitTarget::Button(a) if **a == Action::Browser(browser::BrowserCmd::RefusedHosts))
    });
    app.click(x, y);
    let screen = app.screen();
    assert!(
        screen.contains("Refused hosts · most refused first"),
        "{screen}"
    );
    assert!(screen.contains("cdn.example · 8"), "{screen}");
    assert!(screen.contains("out of scope"), "{screen}");
    assert!(screen.contains("192.168.1.20 · 3"), "{screen}");
    assert!(screen.contains("self-traffic · always refused"), "{screen}");
    assert!(
        screen.contains("HEXE's own port · always refused"),
        "{screen}"
    );
    assert!(screen.contains("Sort by name"), "{screen}");
    assert_screen!(app, "browser_refused_hosts");
    // The palette path opens the same list.
    app.keys("esc");
    app.act(Action::Browser(browser::BrowserCmd::RefusedHosts));
    assert!(app.screen().contains("Refused hosts"), "{}", app.screen());
    // Sorting by name reorders it.
    app.keys("esc");
    app.act(Action::Browser(browser::BrowserCmd::SortRefused));
    let screen = app.screen();
    let at = |s: &str| screen.find(s).unwrap_or(usize::MAX);
    assert!(at("127.0.0.1 · 1") < at("cdn.example · 8"), "{screen}");
    assert!(screen.contains("Sort by count"), "{screen}");
    // A self-traffic row explains instead of adding.
    app.keys("esc");
    app.act(Action::Browser(browser::BrowserCmd::RefusedHosts));
    let idx = |host: &str| {
        u16::try_from(
            [
                "127.0.0.1",
                "192.168.1.20",
                "cdn.example",
                "update.googleapis.com",
            ]
            .iter()
            .position(|h| *h == host)
            .unwrap(),
        )
        .unwrap()
    };
    app.keys("esc");
    app.act(Action::Browser(browser::BrowserCmd::AddRefused(idx(
        "update.googleapis.com",
    ))));
    assert!(
        app.toast().contains("refused whatever the scope says"),
        "{}",
        app.toast()
    );
}

/// Item 8 end to end: Add to scope on a refused row goes through Target's
/// scope path — the first include asks, then the host is in the shared
/// scope, and Undo scope change takes it out again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn browser_refused_host_add_to_scope_reaches_the_scope_with_undo() {
    use crate::engine::browser::BrowserNotice;
    use crate::testkit::engine::RealEngine;
    use hexe_core::browser::policy::Refusal;
    let rig = RealEngine::start().await;
    let handle = rig.engine.handle();
    let mut app = App::sized(100, 30);
    app.attach(&rig);
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    app.notice(EngineNotice::Browser(BrowserNotice::Status(Box::new(
        crate::engine::browser::BrowserStatus {
            hosts: vec![("cdn.example".into(), Refusal::OutOfScope, 8)],
            ..browser_status()
        },
    ))));
    app.act(Action::Browser(browser::BrowserCmd::RefusedHosts));
    app.keys("enter");
    let screen = app.screen();
    assert!(screen.contains("Start the target scope?"), "{screen}");
    assert!(
        screen.contains("Only cdn.example will be in scope"),
        "{screen}"
    );
    assert!(handle.scope().get().include.is_empty(), "nothing yet");
    app.keys("enter");
    let scope = handle.scope().get();
    assert!(scope.host_in_scope("cdn.example"), "{scope:?}");
    assert_eq!(app.active(), ToolId::Tools, "the user stays put");
    app.act(Action::Target(
        crate::tools::target::actions::TargetCmd::UndoScope,
    ));
    assert!(handle.scope().get().include.is_empty(), "undone");
    rig.shutdown(Duration::from_secs(2)).await;
}

#[test]
fn browser_actions_without_an_engine_say_so_and_cancel_is_quiet() {
    let mut j = Jobs::default();
    let reqs = act(&mut j, Action::Browser(browser::BrowserCmd::Launch), None);
    assert!(reqs
        .iter()
        .any(|r| matches!(r, AppRequest::Toast(t, _) if t.contains("engine"))));
    // A plan answered by the engine opens the dialog, asked under its id.
    let reqs = notice(
        &mut j,
        EngineNotice::Browser(crate::engine::browser::BrowserNotice::Planned(Box::new(
            browser_plan(),
        ))),
        None,
    );
    let d = reqs
        .iter()
        .find_map(|r| match r {
            AppRequest::Confirm(d) => Some(d.clone()),
            _ => None,
        })
        .expect("confirm dialog");
    assert_eq!(d.purpose, Purpose::Tool(ToolId::Tools));
    let mut cx = ToolCx::default();
    j.on_dialog(d.id, false, &mut cx);
    assert!(cx.take_requests().is_empty());
}

#[test]
fn progress_text_falls_back_by_width() {
    let p = hexe_core::jobs::parse_progress(PROGRESS).unwrap();
    assert_eq!(
        render::progress_text(&p),
        "412/4614 · 38 req/s · 0:12 · ETA 1:51"
    );
    assert_eq!(render::clock_text(Duration::from_secs(3723)), "1:02:03");
    let bare = hexe_core::jobs::parse_progress(":: Progress: [1/2] ::").unwrap();
    assert_eq!(render::progress_text(&bare), "1/2");
}

// ---- second playtest (2026-11-20 run 2) ------------------------------------

/// QA-2357: a `[tools.<id>]` entry is offered in Run a tool after the
/// built-ins and runs through the same review (the exact argv first).
#[test]
fn a_custom_tool_is_offered_and_reviewed_like_the_built_ins() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    let mut tools = std::collections::BTreeMap::new();
    tools.insert(
        "curlhead".to_owned(),
        hexe_core::tools::GenericToolConfig {
            name: None,
            binary: "curl".into(),
            args: vec!["-sS".into(), "-I".into(), "{target}".into()],
            output: Default::default(),
            finding: Default::default(),
            field: None,
            install_hint: None,
            version_args: None,
        },
    );
    j.set_custom_tools(&tools);
    act(&mut j, Action::Jobs(JobsCmd::New), Some(&port));
    let form = j.form.as_mut().expect("form");
    let at = form
        .tools
        .iter()
        .position(|t| t.id == "curlhead")
        .expect("curlhead offered");
    assert!(form.tools.get(at).is_some_and(|t| t.custom));
    assert!(at >= 3, "after the built-ins");
    form.pick_tool(at);
    type_in(&mut j, "https://a.test/");
    let reqs = act(&mut j, Action::Confirm, Some(&port));
    let d = dialog(&reqs).expect("the command is shown first");
    assert!(
        d.message[0].contains("curl -sS -I https://a.test/"),
        "{:?}",
        d.message
    );
    assert!(
        port.submitted.borrow().is_empty(),
        "nothing runs before the confirm"
    );
}

/// QA-2357 / QA-2361: a tool the probe did not find, and a target with
/// spaces, are refused in the form, before any confirm.
#[test]
fn a_missing_tool_and_a_sentence_are_refused_in_the_form() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    let mut tools = super::form::FormTool::builtins();
    if let Some(t) = tools.first_mut() {
        t.missing = Some("apt install nmap".into());
    }
    j.form = Some(RunForm::with_tools(tools, 0, "", ""));
    type_in(&mut j, "10.0.0.5");
    let reqs = act(&mut j, Action::Confirm, Some(&port));
    assert!(dialog(&reqs).is_none());
    let err = j
        .form
        .as_ref()
        .and_then(|f| f.error.clone())
        .unwrap_or_default();
    assert!(
        err.contains("nmap is not installed") && err.contains("apt install nmap"),
        "{err}"
    );

    let mut j = Jobs::default();
    act(&mut j, Action::Jobs(JobsCmd::New), Some(&port));
    type_in(&mut j, "d a GET to https://localhost:9443/ and tell me");
    let reqs = act(&mut j, Action::Confirm, Some(&port));
    assert!(dialog(&reqs).is_none());
    let err = j
        .form
        .as_ref()
        .and_then(|f| f.error.clone())
        .unwrap_or_default();
    assert!(err.starts_with("One target, no spaces"), "{err}");
}

/// QA-2326: in the example project the empty Jobs table says up front that
/// external tools do not run here (before, it advertised `n runs nmap…`
/// and only the toast after `n` told the truth).
#[test]
fn the_example_projects_empty_state_tells_the_truth() {
    let mut app = App::sized(120, 30);
    if let Some(t) = app
        .state
        .tools
        .get_mut(ToolId::Tools.index())
        .and_then(|t| t.lifecycle_mut())
    {
        t.example_project();
    }
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    let screen = app.screen();
    assert!(
        screen.contains("No jobs in the example project"),
        "{screen}"
    );
    assert!(screen.contains("unavailable here"), "{screen}");
    assert!(!screen.contains("No jobs yet"), "{screen}");
}

// ---- chaos findings: CQ-2, CQ-6, CQ-4 -----------------------------------------

/// What the probe found, for a [`FakePort`].
fn missing(hint: &str) -> hexe_core::actions::Availability {
    hexe_core::actions::Availability::Missing { hint: hint.into() }
}

/// Opens the form with `policy`, types `target` and reviews it.
fn review_of(policy: Arc<dyn TargetPolicy>, target: &str) -> (Jobs, FakePort, Vec<AppRequest>) {
    let port = FakePort::new(policy);
    let mut j = Jobs::default();
    act(&mut j, Action::Jobs(JobsCmd::New), Some(&port));
    type_in(&mut j, target);
    let reqs = act(&mut j, Action::Confirm, Some(&port));
    (j, port, reqs)
}

/// CQ-2: `127.0.0.1/0` was reviewed with the same lines as one host. The
/// review says what the prefix really means and how many addresses it
/// covers, as a warning, and Cancel is the default even in scope.
#[test]
fn a_wide_cidr_is_called_out_and_cancel_is_the_default() {
    for in_scope in [true, false] {
        let policy: Arc<dyn TargetPolicy> = if in_scope {
            Arc::new(AlwaysAllow)
        } else {
            Arc::new(AlwaysConfirm)
        };
        let (_, port, reqs) = review_of(policy, "127.0.0.1/0");
        let d = dialog(&reqs).expect("the review");
        let warn = d
            .warn
            .and_then(|w| d.message.get(usize::from(w)))
            .unwrap_or_else(|| panic!("a warning line: {:?}", d.message));
        // The count's groups are held together by no-break spaces, so the
        // dialog never wraps inside the number.
        assert_eq!(
            warn,
            "! Wide range: 0.0.0.0/0 covers 4\u{a0}294\u{a0}967\u{a0}296 addresses \
             (every IPv4 address)"
        );
        let at = d.warn.map(usize::from).unwrap_or_default();
        assert_eq!(
            d.message[at + 1],
            "127.0.0.1/0 has host bits set · it means 0.0.0.0/0"
        );
        for width in [20u16, 30, 40, 52] {
            let lines = crate::ui::word_wrap(warn, width);
            for pair in lines.windows(2) {
                assert!(
                    !(pair[0].ends_with(|c: char| c.is_ascii_digit())
                        && pair[1].starts_with(|c: char| c.is_ascii_digit())),
                    "{width}: the number wrapped: {lines:?}"
                );
            }
        }
        assert_eq!(d.selected, Button::Cancel, "in scope: {in_scope}");
        assert!(!d.accelerators, "no letter runs it");
        assert_eq!(d.keys, "Tab then Enter runs it · Esc cancels");
        // The scope line is unchanged, and a block is no scope rule.
        let scope = d.message.last().cloned().unwrap_or_default();
        if in_scope {
            assert_eq!(scope, "In scope: 127.0.0.1/0");
        } else {
            assert_eq!(
                scope,
                "Not in scope: 127.0.0.1/0 · runs only if you confirm (recorded)"
            );
        }
        assert!(
            d.extras.iter().all(|x| x.label != "Add to scope"),
            "no Add to scope for a block"
        );
        assert!(port.submitted.borrow().is_empty());
        // Enter alone cancels.
        let mut copy = d.clone();
        assert_eq!(
            copy.handle(&Action::Confirm),
            crate::dialog::Outcome::Cancelled
        );
    }
}

/// CQ-2: a block that is not wide says its size (and its real block when
/// host bits are set) without the warning, and keeps the usual default.
#[test]
fn a_small_cidr_says_how_many_addresses_it_covers() {
    let (_, _, reqs) = review_of(Arc::new(AlwaysAllow), "10.0.0.0/24");
    let d = dialog(&reqs).expect("the review");
    assert!(
        d.message
            .contains(&"10.0.0.0/24 covers 256 addresses".to_owned()),
        "{:?}",
        d.message
    );
    assert_eq!(d.warn, None);
    assert_eq!(d.selected, Button::Confirm);
    assert_eq!(d.keys, "Enter runs it · Esc cancels");

    let (_, _, reqs) = review_of(Arc::new(AlwaysAllow), "10.1.2.3/24");
    let d = dialog(&reqs).expect("the review");
    let at = d
        .message
        .iter()
        .position(|l| l == "10.1.2.3/24 has host bits set · it means 10.1.2.0/24")
        .unwrap_or_else(|| panic!("{:?}", d.message));
    assert_eq!(d.message[at + 1], "10.1.2.0/24 covers 256 addresses");

    // /16 is exactly 65,536: not wide. One bit more is.
    let (_, _, reqs) = review_of(Arc::new(AlwaysAllow), "10.0.0.0/16");
    assert_eq!(dialog(&reqs).expect("the review").warn, None);
    let (_, _, reqs) = review_of(Arc::new(AlwaysAllow), "10.0.0.0/15");
    assert!(dialog(&reqs).expect("the review").warn.is_some());
    // A single host: no CIDR line at all.
    let (_, _, reqs) = review_of(Arc::new(AlwaysAllow), "10.0.0.5");
    let d = dialog(&reqs).expect("the review");
    assert!(
        !d.message.iter().any(|l| l.contains("covers")),
        "{:?}",
        d.message
    );
}

/// CQ-6: the picker marks the tools the probe did not find as soon as it
/// opens, asks for a fresh look off the UI thread, and choosing a missing
/// tool says how to get it instead of walking through review and confirm.
#[test]
fn the_form_marks_missing_tools_before_a_target_is_typed() {
    let port = FakePort::new(Arc::new(AlwaysConfirm));
    for id in ["nmap", "ffuf", "subfinder", "sslscan"] {
        port.presence
            .borrow_mut()
            .insert(id.to_owned(), missing(&format!("apt install {id}")));
    }
    let mut j = Jobs::default();
    act(&mut j, Action::Jobs(JobsCmd::New), Some(&port));
    assert_eq!(
        *port.probed.borrow(),
        [vec![
            "nmap".to_owned(),
            "ffuf".to_owned(),
            "subfinder".to_owned(),
            "sslscan".to_owned()
        ]],
        "the form's tools are looked for when it opens"
    );
    let form = j.form.as_ref().expect("the form");
    assert!(form.tools.iter().all(|t| t.missing.is_some()), "{form:?}");
    assert!(j.none_installed);
    type_in(&mut j, "127.0.0.1");
    let reqs = act(&mut j, Action::Confirm, Some(&port));
    assert!(dialog(&reqs).is_none(), "no review, no scope question");
    let err = j
        .form
        .as_ref()
        .and_then(|f| f.error.clone())
        .unwrap_or_default();
    assert_eq!(
        err,
        "nmap is not installed (not found on PATH) · apt install nmap"
    );
    assert!(port.submitted.borrow().is_empty());
}

/// CQ-6: the probe runs off the UI thread, so its answer can arrive after
/// the form opened: the chips follow it (and a tool installed since loses
/// its mark), and until every tool has an answer Jobs asks for a tick.
#[test]
fn the_forms_chips_follow_a_late_probe_answer() {
    use crate::tools::Lifecycle as _;
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    act(&mut j, Action::Jobs(JobsCmd::New), Some(&port));
    let marks = |j: &Jobs| -> Vec<bool> {
        j.form
            .as_ref()
            .map(|f| f.tools.iter().map(|t| t.missing.is_some()).collect())
            .unwrap_or_default()
    };
    assert_eq!(marks(&j), [false, false, false, false], "nothing known yet");
    assert!(
        j.deadline().is_none(),
        "tools the registry does not list are not waited for"
    );
    // Listed and not looked for yet: Jobs reads the answer again soon.
    for id in ["nmap", "ffuf", "subfinder", "sslscan"] {
        port.presence
            .borrow_mut()
            .insert(id.to_owned(), hexe_core::actions::Availability::Unknown);
    }
    j = Jobs::default();
    act(&mut j, Action::Jobs(JobsCmd::New), Some(&port));
    assert_eq!(marks(&j), [false, false, false, false]);
    assert!(j.deadline().is_some(), "it reads the answer again soon");
    assert!(!j.none_installed);
    port.presence
        .borrow_mut()
        .insert("nmap".to_owned(), missing("apt install nmap"));
    act(&mut j, Action::FocusNext, Some(&port));
    assert_eq!(marks(&j), [true, false, false, false]);
    // Installed since: the mark goes.
    port.presence.borrow_mut().insert(
        "nmap".to_owned(),
        hexe_core::actions::Availability::Present {
            path: "/usr/bin/nmap".into(),
            version: None,
        },
    );
    act(&mut j, Action::FocusNext, Some(&port));
    assert_eq!(marks(&j), [false, false, false, false]);
}

/// CQ-6: with no tool installed the empty state does not advertise
/// `runs nmap, ffuf or subfinder`.
#[test]
fn the_empty_state_does_not_advertise_tools_that_are_not_installed() {
    let mut app = App::sized(100, 30);
    let j = Jobs {
        none_installed: true,
        ..Jobs::default()
    };
    app.install(Box::new(j));
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    let screen = app.screen();
    assert!(
        screen.contains("No tool is installed yet (nmap, ffuf, subfinder, sslscan)"),
        "{screen}"
    );
    assert!(screen.contains("shows how to install each one"), "{screen}");
    assert!(
        !screen.contains("runs nmap, ffuf, subfinder or sslscan"),
        "{screen}"
    );
}

/// CQ-4: the out-of-scope review of one host offers `Add to scope`. It
/// runs nothing: the host goes to Target's scope path and the form stays.
#[test]
fn the_out_of_scope_review_offers_add_to_scope_and_runs_nothing() {
    let (mut j, port, reqs) = review_of(Arc::new(AlwaysConfirm), "127.0.0.1");
    let d = dialog(&reqs).expect("the review").clone();
    // PT-G2.3: `Edit command…` first, then `Add to scope`.
    let labels: Vec<&str> = d.extras.iter().map(|x| x.label.as_str()).collect();
    assert_eq!(labels, ["Edit…", "Add to scope"]);
    // The four buttons fit: the review can be confirmed at 80×24 and 60×16.
    for (w, h) in [(80, 24), (60, 16)] {
        assert!(
            crate::ui::overlay::dialog_fits(&d, Rect::new(0, 0, w, h)),
            "{w}×{h}"
        );
    }
    assert_eq!(d.keys, "Tab, Enter runs it · A adds to scope · Esc cancels");
    assert_eq!(d.selected, Button::Cancel);
    let mut cx = ToolCx::default();
    j.on_dialog_extra(d.id, 1, &mut cx);
    let reqs = cx.take_requests();
    assert!(
        matches!(reqs.as_slice(), [AppRequest::IncludeHost(h)] if h == "127.0.0.1"),
        "{reqs:?}"
    );
    assert_eq!(
        d.message.last().map(String::as_str),
        Some("Add to scope adds the host · nothing runs")
    );
    assert!(port.submitted.borrow().is_empty(), "nothing ran");
    assert!(j.form.is_some(), "the form stays for the next review");
    // An in-scope review has no such button (only `Edit command…`).
    let (_, _, reqs) = review_of(Arc::new(AlwaysAllow), "127.0.0.1");
    let extras = &dialog(&reqs).expect("the review").extras;
    assert!(
        extras.iter().all(|x| x.label != "Add to scope"),
        "{extras:?}"
    );
}

/// CQ-6 (review): a custom `[tools.<id>]` the registry has no entry for
/// never gets an answer; Jobs must not poll for it on every show.
#[test]
fn a_tool_the_registry_does_not_list_is_not_polled_for() {
    use crate::tools::Lifecycle as _;
    let port = FakePort::new(Arc::new(AlwaysAllow));
    for id in ["nmap", "ffuf", "subfinder", "sslscan"] {
        port.presence
            .borrow_mut()
            .insert(id.to_owned(), missing("apt install it"));
    }
    let mut j = Jobs::default();
    j.form_tools.push(super::form::FormTool {
        id: "curlhead".into(),
        hint: "a URL".into(),
        custom: true,
        missing: None,
    });
    act(&mut j, Action::Jobs(JobsCmd::New), Some(&port));
    assert!(j.deadline().is_none(), "nothing left to wait for");
    assert!(
        !j.none_installed,
        "a tool with no answer is not called missing"
    );
}

/// CQ-6 (review): running a job again whose tool the probe did not find
/// is refused with the form's words, before any review or scope confirm.
#[test]
fn rerunning_a_job_whose_tool_is_missing_is_refused_before_the_review() {
    let port = FakePort::new(Arc::new(AlwaysConfirm));
    port.presence
        .borrow_mut()
        .insert("nmap".to_owned(), missing("apt install nmap"));
    let mut j = Jobs::default();
    notice(
        &mut j,
        changed(row(5, JobState::Failed, "nmap", "10.0.0.5")),
        Some(&port),
    );
    act(&mut j, Action::Jobs(JobsCmd::Rerun), Some(&port));
    let asked = port.calls().len() as u64;
    let request = JobRequest::new(
        hexe_core::tools::CommandSpec::new("nmap").args(["-oX", "-", "10.0.0.5"]),
        JobMeta::new(
            "nmap",
            "nmap",
            "10.0.0.5",
            vec!["10.0.0.5".into()],
            JobScope {
                decision: Decision::NeedsConfirmation,
                overridden: None,
            },
        ),
    );
    let reply = EngineNotice::Jobs {
        request: asked,
        result: Ok(JobsReply::Rerun {
            from: JobId(5),
            request: Box::new(request),
        }),
    };
    let reqs = notice(&mut j, reply, Some(&port));
    assert!(dialog(&reqs).is_none(), "no review: {reqs:?}");
    assert_eq!(toasts(&reqs), ["nmap is not installed · apt install nmap"]);
    assert!(port.submitted.borrow().is_empty());
}

/// QA-CQ1-T4: with only some tools installed the empty state names the
/// ones that run and the ones that do not, and one-line places show the
/// install hint's first way whole instead of cutting the long one.
#[test]
fn the_empty_state_names_only_the_installed_tools() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let long = "sudo apt install ffuf  (Fedora: sudo dnf install ffuf)";
    port.presence.borrow_mut().insert(
        "nmap".to_owned(),
        hexe_core::actions::Availability::Present {
            path: "/usr/bin/nmap".into(),
            version: None,
        },
    );
    for id in ["ffuf", "subfinder", "sslscan"] {
        port.presence
            .borrow_mut()
            .insert(id.to_owned(), missing(long));
    }
    let mut j = Jobs::default();
    act(&mut j, Action::ScrollDown, Some(&port));
    assert_eq!(j.missing_tools, ["ffuf", "subfinder", "sslscan"]);
    assert!(!j.none_installed);
    // The form's help line for a missing tool fits its 66 cells.
    act(&mut j, Action::Jobs(JobsCmd::New), Some(&port));
    act(&mut j, Action::Jobs(JobsCmd::FormTool(1)), Some(&port));
    act(&mut j, Action::Jobs(JobsCmd::FormField(1)), Some(&port));
    type_in(&mut j, "https://a.test/FUZZ");
    act(&mut j, Action::Confirm, Some(&port));
    let err = j
        .form
        .as_ref()
        .and_then(|f| f.error.clone())
        .unwrap_or_default();
    assert_eq!(
        err,
        "ffuf is not installed (not found on PATH) · sudo apt install ffuf"
    );
    j.form = None;
    let mut app = App::sized(80, 24);
    app.install(Box::new(j));
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    let screen = app.screen();
    assert!(screen.contains("runs nmap on a target"), "{screen}");
    assert!(
        screen.contains("Not installed: ffuf, subfinder, sslscan"),
        "{screen}"
    );
    assert!(
        !screen.contains("nmap, ffuf, subfinder or sslscan"),
        "{screen}"
    );
    assert_eq!(super::short_hint(long), "sudo apt install ffuf");
    assert_eq!(super::short_hint("go install x"), "go install x");
}
// ---- playtest I1: sslscan in Run a tool ---------------------------------------

/// I1: sslscan is the form's fourth tool; its target is `host[:port]`, the
/// exact command is shown first, and the run carries the sslscan parser.
#[test]
fn i1_sslscan_runs_from_the_form_with_the_scope_check_and_its_parser() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    act(&mut j, Action::Jobs(JobsCmd::New), Some(&port));
    act(&mut j, Action::Jobs(JobsCmd::FormTool(3)), Some(&port));
    act(&mut j, Action::Jobs(JobsCmd::FormField(1)), Some(&port));
    let form = j.form.as_ref().expect("the form");
    assert_eq!(form.tool_id(), "sslscan");
    assert_eq!(form.placeholder(), "host[:port]");
    type_in(&mut j, "shop.example:8443");
    let reqs = act(&mut j, Action::Confirm, Some(&port));
    let d = dialog(&reqs).expect("the command is shown first");
    assert_eq!(d.title, "Run sslscan?");
    assert_eq!(
        d.message[0],
        "sslscan --no-colour --xml=- shop.example:8443"
    );
    assert_eq!(d.message[1], "In scope: shop.example:8443");
    assert!(
        port.submitted.borrow().is_empty(),
        "nothing runs before Run"
    );
    let what = j.questions.answer(d.id).expect("asked");
    let mut cx = ToolCx::default();
    j.answered(what, Some(&port), &mut cx);
    let sent = port.submitted.borrow();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].meta.hosts, ["shop.example"]);
    assert_eq!(
        sent[0].meta.parser.as_ref().map(|p| p.id()),
        Some("sslscan")
    );
}

/// I1: out of scope asks with Cancel the default, excluded never asks, a
/// URL or a range is refused in the form, and a missing binary says how
/// to get it.
#[test]
fn i1_sslscan_gets_the_same_refusals_as_every_tool() {
    let pick = |j: &mut Jobs, port: &FakePort, target: &str| {
        act(j, Action::Jobs(JobsCmd::New), Some(port));
        act(j, Action::Jobs(JobsCmd::FormTool(3)), Some(port));
        act(j, Action::Jobs(JobsCmd::FormField(1)), Some(port));
        type_in(j, target);
        act(j, Action::Confirm, Some(port))
    };
    let error = |j: &Jobs| {
        j.form
            .as_ref()
            .and_then(|f| f.error.clone())
            .unwrap_or_default()
    };
    // Not in scope: the override confirm.
    let port = FakePort::new(Arc::new(AlwaysConfirm));
    let mut j = Jobs::default();
    let reqs = pick(&mut j, &port, "scanme.example");
    let d = dialog(&reqs).expect("asks");
    assert!(d.destructive);
    assert_eq!(d.selected, Button::Cancel);
    assert!(d.message[1].starts_with("Not in scope: scanme.example"));
    // Excluded: never asked.
    let port = FakePort::new(Arc::new(Deny));
    let mut j = Jobs::default();
    let reqs = pick(&mut j, &port, "10.0.0.9:443");
    assert!(dialog(&reqs).is_none());
    assert_eq!(
        error(&j),
        "10.0.0.9:443 is excluded from scope · will not run"
    );
    // Not a TLS endpoint.
    let port = FakePort::new(Arc::new(AlwaysAllow));
    for (target, why) in [
        (
            "https://shop.example/",
            "sslscan takes host[:port], not a URL",
        ),
        (
            "10.0.0.0/24",
            "sslscan takes one host[:port], not a path or a range",
        ),
    ] {
        let mut j = Jobs::default();
        let reqs = pick(&mut j, &port, target);
        assert!(dialog(&reqs).is_none(), "{target}");
        assert_eq!(error(&j), why, "{target}");
    }
    // Not installed: said in the form, with the hint.
    port.presence
        .borrow_mut()
        .insert("sslscan".to_owned(), missing("sudo apt install sslscan"));
    let mut j = Jobs::default();
    let reqs = pick(&mut j, &port, "shop.example");
    assert!(dialog(&reqs).is_none());
    assert!(
        error(&j).starts_with("sslscan is not installed (not found on PATH)"),
        "{}",
        error(&j)
    );
    assert!(error(&j).contains("apt install sslscan"), "{}", error(&j));
}
// ---- playtest I2: the TLS result row -------------------------------------------

/// I2: a TLS result row names the certificate's subject and alternative
/// names (counted, cut) and lists every issue with its severity word,
/// which alone takes the theme's severity colour.
#[test]
fn i2_a_tls_result_row_lists_names_and_issues_by_severity() {
    use hexe_core::assets::{TlsCert, TlsProtocol, TlsResult};
    let alt = (0..9)
        .map(|i| format!("DNS:h{i}.shop.example"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut t = TlsResult {
        host: "shop.example".into(),
        port: Some(8443),
        protocols: vec![TlsProtocol {
            name: "TLSv1.0".into(),
            enabled: true,
        }],
        cert: Some(TlsCert {
            subject: Some("shop.example".into()),
            alt_names: Some(alt),
            self_signed: Some(true),
            ..TlsCert::default()
        }),
        ..TlsResult::default()
    };
    t.assess();
    assert!(t.issues.len() >= 2, "{:?}", t.issues);
    let text = super::render::result_text(&Discovery::Tls(Box::new(t.clone())));
    assert!(
        text.starts_with("tls    shop.example:8443  TLSv1.0  2 issues  subject shop.example"),
        "{text}"
    );
    assert!(
        text.contains("alt names (9) h0.shop.example, h1.shop.example"),
        "{text}"
    );
    assert!(text.contains(", +3 more"), "{text}");
    for issue in &t.issues {
        assert!(
            text.contains(&format!(
                "{} {}",
                issue.severity.label(),
                issue.kind.label()
            )),
            "{text}"
        );
    }
    // The severity words are tinted; the text is unchanged.
    let theme = crate::theme::Theme::default();
    let base = theme.base();
    let line = super::render::tint_severities(
        ratatui::text::Line::from(ratatui::text::Span::styled(text.clone(), base)),
        &t,
        base,
        &theme,
    );
    let joined: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
    assert_eq!(joined, text);
    for issue in &t.issues {
        let style = crate::tools::findings::severity_style(issue.severity, &theme);
        assert!(
            line.spans
                .iter()
                .any(|s| s.content == issue.severity.label() && s.style == style),
            "{:?} is tinted",
            issue.severity
        );
    }
    // A hostile subject is drawn escaped like every other result text.
    let mut hostile = t.clone();
    if let Some(c) = hostile.cert.as_mut() {
        c.subject = Some("evil\u{1b}[2J".into());
    }
    let shown = escaped_text(&super::render::result_text(&Discovery::Tls(Box::new(
        hostile,
    ))));
    assert!(!shown.contains('\u{1b}'), "{shown}");
}

/// A Jobs-form ffuf job whose results were filed into the Map (playtest
/// F4): three URLs on a new service, one origin kept in the job.
fn filed_row(id: i64) -> JobSummary {
    let mut r = row(id, JobState::Done, "ffuf", "https://app.example/FUZZ");
    r.results = 4;
    r.import = Some(hexe_core::jobs::JobImport::Filed(
        hexe_core::jobs::MapFiled {
            urls: 3,
            services: 1,
            services_new: 1,
            hosts_new: 1,
            skipped: 1,
            skipped_origins: vec![hexe_core::assets::OriginCount {
                origin: "evil.example:80".into(),
                urls: 1,
            }],
            entry: Some(hexe_core::jobs::MapEntry {
                host: "app.example".into(),
                port: Some(443),
            }),
            ..Default::default()
        },
    ));
    r
}

/// Jobs with `r` selected and its Results shown, in an app of `w`×`h`.
fn results_app(r: JobSummary, w: u16, h: u16) -> App {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs {
        clock: at(1_700_000_000 + 600),
        ..Jobs::default()
    };
    notice(&mut j, changed(r.clone()), Some(&port));
    act(&mut j, Action::Jobs(JobsCmd::Results), Some(&port));
    let rec = JobRecord {
        summary: r,
        argv_redacted: vec!["ffuf".into()],
        output: Vec::new(),
        parsed: Vec::new(),
        fresh: Vec::new(),
        transcript: Vec::new(),
        spec: None,
    };
    notice(
        &mut j,
        EngineNotice::Jobs {
            request: u64::try_from(port.calls().len()).unwrap_or(0),
            result: Ok(JobsReply::Record(Box::new(rec))),
        },
        Some(&port),
    );
    let mut app = App::sized(w, h);
    app.install(Box::new(j));
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    app.settle();
    app
}

/// Playtest F4: Results says what went into the Map and `[ Show in Map ]`
/// (click, `s`, Enter on Results, the row menu) goes back to its row.
#[test]
fn f4_filed_results_say_so_and_show_in_map_goes_there() {
    let app = results_app(filed_row(6), 120, 30);
    let screen = app.screen();
    assert!(
        screen.contains("In the Map · 3 URLs · 1 new host · 1 new service"),
        "{screen}"
    );
    assert!(screen.contains("evil.example:80 (1)"), "{screen}");
    let mut app = results_app(filed_row(6), 120, 30);
    let (x, y) = app.find_text("[ Show in Map ]");
    app.click(x + 2, y);
    assert_eq!(app.active(), ToolId::Target);
    let mut app = results_app(filed_row(6), 120, 30);
    app.keys("s");
    assert_eq!(app.active(), ToolId::Target);
    let mut app = results_app(filed_row(6), 120, 30);
    app.act(Action::Confirm);
    assert_eq!(app.active(), ToolId::Target);
    // The request names the row: the service on its host.
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    notice(&mut j, changed(filed_row(6)), Some(&port));
    let mut cx = ToolCx::default();
    j.handle_with(&Action::Jobs(JobsCmd::ShowInServices), Some(&port), &mut cx);
    let reqs = cx.take_requests();
    assert!(
        reqs.iter().any(|r| matches!(r, AppRequest::ShowGraphNode(n)
            if **n == hexe_core::graph::NodeId::Service { host: "app.example".into(), port: 443 })),
        "{reqs:?}"
    );
    // A job that filed nothing has the row disabled and says so.
    let mut j = Jobs::default();
    notice(
        &mut j,
        changed(row(7, JobState::Done, "ffuf", "x")),
        Some(&port),
    );
    let mut cx = ToolCx::default();
    j.handle_with(&Action::Jobs(JobsCmd::ShowInServices), Some(&port), &mut cx);
    assert_eq!(
        toasts(&cx.take_requests()),
        ["This job put nothing in the Map"]
    );
}

/// Playtest F4: the filed Results head at 80×24 and wide.
#[test]
fn f4_jobs_results_filed_snapshots() {
    let app = results_app(filed_row(6), 80, 24);
    assert_screen!(app, "jobs_results_f4_filed");
    let app = results_app(filed_row(6), 160, 45);
    assert_screen!(app, "jobs_results_f4_filed");
}

/// Playtest F4: a Map card's job row opens that job: selected, Output
/// shown, the table focused; one the list lacks says so; one asked for
/// before the list came is selected when it does.
#[test]
fn f4_show_job_selects_that_job_with_its_output() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    for id in 1..=3 {
        notice(
            &mut j,
            changed(row(id, JobState::Done, "ffuf", "x")),
            Some(&port),
        );
    }
    j.loaded = true;
    act(&mut j, Action::Jobs(JobsCmd::Results), Some(&port));
    let mut cx = ToolCx::default();
    assert!(crate::tools::ToolView::receive(
        &mut j,
        &AppRequest::ShowJob(JobId(2)),
        &mut cx
    ));
    assert_eq!(j.selected, Some(JobId(2)));
    assert_eq!(j.lower, Lower::Output);
    assert_eq!(j.panes.focus(), TABLE);
    let mut cx = ToolCx::default();
    crate::tools::ToolView::receive(&mut j, &AppRequest::ShowJob(JobId(42)), &mut cx);
    assert_eq!(
        toasts(&cx.take_requests()),
        ["Job #42 is not in the Jobs list"]
    );
    assert_eq!(j.selected, Some(JobId(2)));
    // Before the first list: asked for, then selected when it lands.
    let mut j = Jobs::default();
    let mut cx = ToolCx::default();
    j.show_job(JobId(3), Some(&port), &mut cx);
    assert_eq!(j.want, Some(JobId(3)));
    let list = EngineNotice::Jobs {
        request: u64::try_from(port.calls().len()).unwrap_or(0),
        result: Ok(JobsReply::List(vec![
            row(3, JobState::Done, "ffuf", "x"),
            row(2, JobState::Done, "ffuf", "x"),
        ])),
    };
    notice(&mut j, list, Some(&port));
    assert_eq!(j.selected, Some(JobId(3)));
    assert_eq!(j.want, None);
}

// ---- PT-G2.2: subfinder's All sources checkbox (user decision B5) ------------

/// PT-G2.2: subfinder in Run a tool shows `[x] All sources (slower)`,
/// ticked by default (`-all` in the command); a click clears it and the
/// command shown first has no `-all`; Space ticks it again.
#[test]
fn g22_subfinder_all_sources_is_a_visible_checkbox_ticked_by_default() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let review = |j: &mut Jobs| {
        let reqs = act(j, Action::Confirm, Some(&port));
        let d = dialog(&reqs).expect("the command is shown first");
        let shown = d.message[0].clone();
        j.questions.answer(d.id);
        shown
    };
    let mut j = Jobs::default();
    act(&mut j, Action::Jobs(JobsCmd::New), Some(&port));
    act(&mut j, Action::Jobs(JobsCmd::FormTool(2)), Some(&port));
    act(&mut j, Action::Jobs(JobsCmd::FormField(1)), Some(&port));
    type_in(&mut j, "example.com");
    assert!(j.form.as_ref().unwrap().all_sources);
    assert_eq!(review(&mut j), "subfinder -d example.com -all -oJ -silent");
    // The click: focus and clear.
    act(&mut j, Action::Jobs(JobsCmd::FormCheck), Some(&port));
    let f = j.form.as_ref().unwrap();
    assert!(!f.all_sources);
    assert_eq!(f.focus, super::form::FormFocus::AllSources);
    assert_eq!(review(&mut j), "subfinder -d example.com -oJ -silent");
    // Space ticks it again.
    act(
        &mut j,
        Action::Key(KeyChord::new(Mods::NONE, Key::Char(' '))),
        Some(&port),
    );
    assert!(j.form.as_ref().unwrap().all_sources);
    assert_eq!(review(&mut j), "subfinder -d example.com -all -oJ -silent");
    // Another tool has no checkbox: the click is a no-op there.
    act(&mut j, Action::Jobs(JobsCmd::FormTool(0)), Some(&port));
    act(&mut j, Action::Jobs(JobsCmd::FormCheck), Some(&port));
    assert!(j.form.as_ref().unwrap().all_sources);
    assert_ne!(
        j.form.as_ref().unwrap().focus,
        super::form::FormFocus::AllSources
    );
}

/// PT-G2.2: the checkbox by keys and mouse in the app, at 80×24 and wide.
#[test]
fn g22_snapshot_subfinder_form() {
    for (w, h) in [(80, 24), (160, 45)] {
        let mut app = App::sized(w, h);
        app.act(Action::SelectTab(ToolId::Tools.tab()));
        app.keys("n");
        // The chip (the empty state's line names subfinder too).
        let (x, y) = app.find_text("subfinder   sslscan");
        app.click(x + 1, y);
        let (x, y) = app.find_text("Target");
        app.click(x + 12, y);
        app.type_text("example.com");
        let screen = app.screen();
        assert!(screen.contains("Sources"), "{screen}");
        assert!(screen.contains("[x] All sources (slower)"), "{screen}");
        assert!(!screen.contains("Wordlist"), "{screen}");
        // A click on the checkbox clears it and shows its help.
        let (x, y) = app.find_text("[x] All sources");
        app.click(x + 1, y);
        let screen = app.screen();
        assert!(screen.contains("[ ] All sources (slower)"), "{screen}");
        assert!(
            screen.contains("-all asks every passive source"),
            "{screen}"
        );
        assert_screen!(app, "jobs_form_subfinder");
    }
}

/// BX-E: a plan with the project's extensions waiting asks about them
/// first (input grace, Not now the default); Not now goes on to the plan,
/// whose rows name each extension (escaped), the Hexglass token still
/// folding only Hexglass's flags.
#[test]
fn browser_plan_asks_about_waiting_extensions_first() {
    use crate::engine::browser::BrowserNotice;
    use crate::engine::browser_ext::{Allowed, ExtView};
    use hexe_core::browser::user_ext::{Inspected, ManifestInfo};
    let mut plan = browser_plan();
    plan.user_extensions = vec![
        "json-viewer 1.0 · storage · allowed on this machine".into(),
        "cookie\u{1b}[2J-editor · not loaded · changed since you allowed it".into(),
    ];
    plan.user_loaded = 1;
    plan.waiting = vec![ExtView {
        name: "cookie-editor".into(),
        path: "/home/u/extensions/cookie-editor".into(),
        on: true,
        status: Ok(Inspected {
            manifest: ManifestInfo {
                name: "Cookie editor".into(),
                version: "1.4.2".into(),
                permissions: vec!["cookies".into()],
            },
            hash: "ab".repeat(32),
            files: 3,
            bytes: 900,
        }),
        allowed: Allowed::Changed,
        fingerprint: "fp".into(),
    }];
    let mut app = App::sized(80, 24);
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    app.notice(EngineNotice::Browser(BrowserNotice::Planned(Box::new(
        plan,
    ))));
    app.settle();
    let screen = app.screen();
    assert!(
        screen.contains("Allow this project's browser extensions?"),
        "{screen}"
    );
    assert!(screen.contains("cookie-editor"), "{screen}");
    assert_screen!(app, "browser_extensions_consent");
    // Keys in the grace do nothing.
    app.keys("enter");
    assert!(app
        .screen()
        .contains("Allow this project's browser extensions?"));
    app.tick(700);
    app.keys("enter");
    app.settle();
    let screen = app.screen();
    assert!(screen.contains("Open HEXE's browser"), "{screen}");
    assert!(
        screen.contains("Extension json-viewer 1.0 · storage"),
        "{screen}"
    );
    // Hexglass's flags still fold into their one group.
    assert!(screen.contains("x flags"), "{screen}");
    let d = super::browser::plan_dialog(&{
        let mut p = browser_plan();
        p.user_extensions = vec!["a\u{1b}b".into()];
        p
    });
    assert!(d.message.iter().all(|m| !m.contains('\u{1b}')));
}

/// Rule 12: the form's wordlist is a `Field(Path)`, so Tab completes it
/// (asked off the UI thread through the port, a stale answer dropped,
/// several names listed); a Tab that would change nothing moves on, and
/// the tree offers the completion on the field.
#[test]
fn tab_completes_the_wordlist_path() {
    use hexe_core::assets::Completion;

    use crate::engine::assets::AssetsReply;

    let port = FakePort::new(Arc::new(AlwaysAllow));
    port.completes.set(true);
    let mut j = Jobs::default();
    act(&mut j, Action::Jobs(JobsCmd::New), Some(&port));
    let ffuf = j
        .form
        .as_ref()
        .and_then(|f| f.tools.iter().position(|t| t.id == "ffuf"))
        .expect("ffuf is a built-in");
    act(
        &mut j,
        Action::Jobs(JobsCmd::FormTool(u8::try_from(ffuf).unwrap_or(0))),
        Some(&port),
    );
    act(&mut j, Action::Jobs(JobsCmd::FormField(2)), Some(&port));
    type_in(&mut j, "/lists/co");
    // The dispatcher's Tab on the focused wordlist is the role's action.
    let tree = super::tree::build(&j, true);
    let view = crate::dispatch::View::ported(crate::dispatch::LensTree::from_window(
        tree.spec,
        tree.resolve,
    ));
    assert_eq!(view.key(Action::FocusNext), Action::FieldComplete);
    act(&mut j, Action::FieldComplete, Some(&port));
    assert_eq!(
        port.calls().last().map(String::as_str),
        Some("complete /lists/co")
    );
    let request = u64::try_from(port.calls().len()).unwrap_or(0);
    let answer = |typed: &str, text: &str, matches: &[&str]| EngineNotice::Assets {
        request,
        result: Ok(AssetsReply::Completed {
            typed: typed.to_owned(),
            completion: Completion {
                text: text.to_owned(),
                matches: matches.iter().map(|m| (*m).to_owned()).collect(),
                more: false,
            },
        }),
    };
    notice(
        &mut j,
        answer(
            "/lists/co",
            "/lists/common",
            &["common.txt", "common-big.txt"],
        ),
        Some(&port),
    );
    let f = j.form.as_ref().expect("form");
    assert_eq!(f.wordlist.text(), "/lists/common");
    assert_eq!(f.focus, super::form::FormFocus::Wordlist);
    assert!(f.wordlist_complete.note(f.wordlist.text()).is_some());
    // Typed meanwhile: the late answer is dropped.
    act(&mut j, Action::FocusNext, Some(&port));
    let request = u64::try_from(port.calls().len()).unwrap_or(0);
    type_in(&mut j, ".");
    notice(
        &mut j,
        EngineNotice::Assets {
            request,
            result: Ok(AssetsReply::Completed {
                typed: "/lists/common".to_owned(),
                completion: Completion {
                    text: "/lists/common-big.txt".to_owned(),
                    matches: vec!["common-big.txt".to_owned()],
                    more: false,
                },
            }),
        },
        Some(&port),
    );
    assert_eq!(
        j.form.as_ref().map(|f| f.wordlist.text()),
        Some("/lists/common.")
    );
    // Nothing more to add: said once, the next Tab moves on.
    act(&mut j, Action::FocusNext, Some(&port));
    let request = u64::try_from(port.calls().len()).unwrap_or(0);
    notice(
        &mut j,
        EngineNotice::Assets {
            request,
            result: Ok(AssetsReply::Completed {
                typed: "/lists/common.".to_owned(),
                completion: Completion {
                    text: "/lists/common.".to_owned(),
                    ..Completion::default()
                },
            }),
        },
        Some(&port),
    );
    let calls = port.calls().len();
    act(&mut j, Action::FocusNext, Some(&port));
    assert_eq!(port.calls().len(), calls, "no second ask");
    assert_ne!(
        j.form.as_ref().map(|f| f.focus),
        Some(super::form::FormFocus::Wordlist),
        "Tab moved on"
    );
}
