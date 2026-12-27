//! The by-host layout (`docs/ux/jobs.md` §12): grouping, *Running now*, the
//! Scanner's scans beside the jobs, new and known results, and hostile
//! names on every size.

use super::*;
use crate::tools::jobs::hosts::HostKey;
use crate::tools::scanner::feed::{ScanFeed, ScanIssueLine, ScanLine, MAX_ISSUES};
use crate::tools::scanner::q5_tests::q5_book;

fn many(j: &mut Jobs, port: &FakePort, rows: Vec<JobSummary>) {
    for r in rows {
        notice(j, changed(r), Some(port));
    }
}

fn names(j: &Jobs) -> Vec<&str> {
    j.by.hosts.iter().map(|h| h.key.name()).collect()
}

/// Every scan of the Scanner's test book, one issue each.
fn feed() -> ScanFeed {
    ScanFeed::All {
        lines: q5_book()
            .tasks()
            .iter()
            .map(|t| ScanLine {
                task: Arc::new(t.clone()),
                issues: vec![ScanIssueLine {
                    severity: hexe_core::findings::Severity::Medium,
                    name: "Reflected \u{1b}[2J input".into(),
                }],
                paused: None,
            })
            .collect(),
        passive: 3,
    }
}

fn take(j: &mut Jobs, f: &ScanFeed, port: &FakePort) -> Vec<AppRequest> {
    let mut cx = ToolCx::default();
    j.take_scans(f, Some(port), &mut cx);
    cx.take_requests()
}

#[test]
fn jobs_group_by_host_and_the_odd_ones_come_last() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    let mut none = row(4, JobState::Done, "mine", "");
    none.hosts.clear();
    let mut several = row(5, JobState::Done, "nmap", "10.0.0.1 10.0.0.2");
    several.hosts = vec!["10.0.0.1".into(), "10.0.0.2".into()];
    many(
        &mut j,
        &port,
        vec![
            row(1, JobState::Done, "nmap", "10.0.0.1"),
            row(2, JobState::Done, "nmap", "10.0.0.2"),
            row(3, JobState::Done, "ffuf", "10.0.0.1"),
            none,
            several,
        ],
    );
    let hosts = names(&j);
    assert_eq!(
        hosts[..2],
        ["10.0.0.1", "10.0.0.2"],
        "newest activity first"
    );
    assert_eq!(hosts.len(), 4, "{hosts:?}");
    assert_eq!(j.by.hosts[2].key, HostKey::Several);
    assert_eq!(j.by.hosts[3].key, HostKey::NoHost);
    let total: usize = j.by.hosts.iter().map(|h| h.total).sum();
    assert_eq!(total, 5, "no job without a place");
}

#[test]
fn next_running_reaches_a_job_on_another_host() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    many(
        &mut j,
        &port,
        vec![
            row(1, JobState::Done, "nmap", "10.0.0.1"),
            row(2, JobState::Running, "nmap", "10.0.0.2"),
            row(3, JobState::Running, "ffuf", "10.0.0.3"),
        ],
    );
    assert_eq!(j.selected, Some(JobId(1)));
    assert_eq!(j.by.running.len(), 2);
    let mut seen = Vec::new();
    for _ in 0..3 {
        act(&mut j, Action::Jobs(JobsCmd::NextRunning), Some(&port));
        let Some(r) = j.selected_row() else {
            panic!("nothing selected")
        };
        let host = j.by.host.as_ref().map(HostKey::name);
        assert_eq!(host, Some(r.target.as_str()), "its host is chosen");
        seen.push(r.id.0);
    }
    assert_ne!(seen[0], seen[1]);
    assert_eq!(seen[0], seen[2], "and round again");
    act(&mut j, Action::Jobs(JobsCmd::GoJob(JobId(1))), Some(&port));
    assert_eq!(j.selected, Some(JobId(1)));
}

#[test]
fn scans_stand_beside_the_jobs_and_the_scanner_runs_them() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    let f = feed();
    take(&mut j, &f, &port);
    let ScanFeed::All { lines, .. } = &f else {
        unreachable!("built above")
    };
    assert_eq!(j.by.scans.len(), lines.len());
    assert_eq!(j.by.passive, 3);
    let total: usize = j.by.hosts.iter().map(|h| h.total).sum();
    assert_eq!(total, lines.len());
    let number = lines[0].task.number;
    act(&mut j, Action::Jobs(JobsCmd::GoScan(number)), Some(&port));
    assert_eq!(j.picked(), Some(Item::Scan(number)));
    // Run again is the Scanner's: it asks and checks the scope there.
    let reqs = act(&mut j, Action::Jobs(JobsCmd::Rerun), Some(&port));
    assert!(
        reqs.iter().any(|r| matches!(
            r,
            AppRequest::ScanTask { number: n, cmd: Some(ScannerCmd::Rerun) } if *n == number
        )),
        "{reqs:?}"
    );
    assert!(port.submitted.borrow().is_empty());
    // The scans gone (cleared): nothing stays selected.
    take(
        &mut j,
        &ScanFeed::All {
            lines: Vec::new(),
            passive: 0,
        },
        &port,
    );
    assert_eq!(j.picked(), None);
    assert!(j.by.hosts.is_empty());
}

#[test]
fn results_are_marked_new_or_known_only_when_hexe_can_tell() {
    let mut summary = row(4, JobState::Done, "nmap", "10.0.0.4");
    summary.results = 3;
    let rec = JobRecord {
        summary,
        argv_redacted: Vec::new(),
        output: Vec::new(),
        parsed: ["a", "b", "c"]
            .iter()
            .map(|t| Discovery::Note {
                text: (*t).to_owned(),
            })
            .collect(),
        fresh: vec![Some(true), Some(false), None],
        transcript: Vec::new(),
        spec: None,
    };
    let p = hosts::Preview::of(&rec);
    let marks: Vec<Option<bool>> = p.lines.iter().map(|(_, f, _)| *f).collect();
    assert_eq!(p.total, 3);
    assert!(marks.contains(&Some(true)) && marks.contains(&Some(false)) && marks.contains(&None));
}

/// §12.3: a section keeps at most PREVIEW_LINES results and lists the new
/// ones first, however they are ordered among the parsed results (so a
/// regression that stops reordering, or drops the cap, is caught).
#[test]
fn a_preview_caps_at_eight_results_new_first() {
    let mut summary = row(7, JobState::Done, "nmap", "10.0.0.7");
    summary.results = 12;
    // Five new, interleaved with known ones and ones HEXE cannot tell.
    let fresh: Vec<Option<bool>> = (0..12)
        .map(|i| match i {
            0 | 2 | 4 | 6 | 8 => Some(true),
            1 | 3 => Some(false),
            _ => None,
        })
        .collect();
    let rec = JobRecord {
        summary,
        argv_redacted: Vec::new(),
        output: Vec::new(),
        parsed: (0..12)
            .map(|i| Discovery::Note {
                text: format!("r{i}"),
            })
            .collect(),
        fresh,
        transcript: Vec::new(),
        spec: None,
    };
    let p = hosts::Preview::of(&rec);
    assert_eq!(p.total, 12, "the count is all the results");
    assert_eq!(p.lines.len(), hosts::PREVIEW_LINES, "capped");
    let shown: Vec<Option<bool>> = p.lines.iter().map(|(_, f, _)| *f).collect();
    // All five new ones fit under the cap.
    assert_eq!(
        shown.iter().filter(|f| **f == Some(true)).count(),
        5,
        "{shown:?}"
    );
    // Every new one is shown before every one that is not.
    let last_new = shown.iter().rposition(|f| *f == Some(true));
    let first_other = shown.iter().position(|f| *f != Some(true));
    if let (Some(last), Some(first)) = (last_new, first_other) {
        assert!(last < first, "new first: {shown:?}");
    }
    // The shown index points back into the parsed results (not the row).
    assert!(
        p.lines.iter().all(|(at, ..)| *at < 12),
        "{:?}",
        p.lines.iter().map(|(at, ..)| *at).collect::<Vec<_>>()
    );
}

/// Names a target or a check file wrote never reach the terminal raw, at
/// any size, with the page drawn or not.
#[test]
fn hostile_names_are_escaped_at_every_size() {
    for (w, h) in [(60, 16), (80, 24), (100, 30), (120, 40), (200, 60)] {
        let mut app = panel(w, h);
        let evil = format!("a\u{1b}[31m\u{202e}{}.test", "x".repeat(300));
        app.notice(changed(row(40, JobState::Running, &evil, &evil)));
        let mut cx = ToolCx::default();
        let Some(j) = app
            .state
            .tools
            .get_mut(ToolId::Tools.index())
            .and_then(|t| t.as_any_mut())
            .and_then(|t| t.downcast_mut::<Jobs>())
        else {
            panic!("no Jobs tool")
        };
        j.take_scans(&feed(), None, &mut cx);
        assert!(j.by.running.contains(&Item::Job(JobId(40))));
        let ScanFeed::All { lines, .. } = feed() else {
            unreachable!("built above")
        };
        let scan = lines[0].task.number;
        // ratatui drops control characters, so a raw one would not
        // show: the escaped form has to be there.
        go(&mut app, 40);
        assert!(
            app.screen().contains("a\\x1b[31m\\u{202e}xxx"),
            "{w}x{h}: {}",
            app.screen()
        );
        app.act(Action::Jobs(JobsCmd::GoScan(scan)));
        app.settle();
        assert!(
            app.screen().contains("Reflected \\x1b[2J input"),
            "{w}x{h}: {}",
            app.screen()
        );
        for _ in 0..12 {
            app.act(Action::Jobs(JobsCmd::HostNext));
            app.settle();
            for c in app.buffer().content() {
                assert!(!c.symbol().contains('\u{202e}'), "raw at {w}x{h}");
            }
        }
    }
}

#[test]
fn narrow_shows_one_pane_and_wide_both() {
    let app = panel(80, 24);
    assert!(!app.screen().contains("Output ·"), "{}", app.screen());
    let mut app = panel(80, 24);
    app.keys("enter");
    app.settle();
    assert!(app.screen().contains("‹ Jobs"), "{}", app.screen());
    app.keys("esc");
    app.settle();
    assert!(!app.screen().contains("‹ Jobs"), "{}", app.screen());
    let app = panel(200, 60);
    assert!(app.screen().contains("Output ·"), "{}", app.screen());
    assert!(!app.screen().contains("‹ Jobs"), "{}", app.screen());
}

/// A scan with many issues is one bounded section, selected or not.
#[test]
fn a_scan_with_many_issues_stays_a_bounded_section() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    let ScanFeed::All { mut lines, .. } = feed() else {
        unreachable!("built above")
    };
    let number = lines[0].task.number;
    let one = lines[0].issues[0].clone();
    lines[0].issues = vec![one; MAX_ISSUES];
    take(&mut j, &ScanFeed::All { lines, passive: 0 }, &port);
    let issues = |j: &Jobs| {
        j.facts(Item::Scan(number))
            .iter()
            .filter(|f| matches!(f, sections::Fact::Issue(..)))
            .count()
    };
    act(&mut j, Action::Jobs(JobsCmd::GoScan(number)), Some(&port));
    assert_eq!(issues(&j), hosts::PREVIEW_LINES);
    let rows = j.section_rows(Item::Scan(number), 80);
    assert!(rows <= hosts::PREVIEW_LINES + 6, "{rows}");
    j.by.scan = None;
    assert!(issues(&j) < hosts::PREVIEW_LINES);
}

fn scan_syncs(reqs: &[AppRequest]) -> usize {
    reqs.iter()
        .filter(|r| matches!(r, AppRequest::ScanTask { cmd: None, .. }))
        .count()
}

/// The Scans view's selection and focus are the user's while Jobs is not
/// on screen; once it is, the Scanner follows the scan selected here (its
/// buttons act on the Scanner's selection).
#[test]
fn a_hidden_jobs_view_leaves_the_scanner_alone() {
    use crate::tools::{Lifecycle as _, ToolView as _};
    let mut j = Jobs::default();
    let mut cx = ToolCx::default();
    j.receive(&AppRequest::ScanFeed(Box::new(feed())), &mut cx);
    assert!(j.picked_scan().is_some());
    assert_eq!(scan_syncs(&cx.take_requests()), 0, "hidden");
    j.on_show(&mut cx);
    assert_eq!(scan_syncs(&cx.take_requests()), 1, "shown: catches up");
    // The first scan arriving while it shows is selected on both sides.
    let mut j = Jobs::default();
    j.on_show(&mut cx);
    let _ = cx.take_requests();
    j.receive(&AppRequest::ScanFeed(Box::new(feed())), &mut cx);
    assert_eq!(scan_syncs(&cx.take_requests()), 1);
    j.on_hide(&mut cx);
    j.sync_scanner(&mut cx);
    assert_eq!(scan_syncs(&cx.take_requests()), 0);
}

/// *Clear finished scans* in the Jobs menu clears them and stays in Jobs;
/// from any other view it still goes to the Scans view.
#[test]
fn clearing_finished_scans_stays_in_jobs() {
    let clear = || Action::Scanner(ScannerCmd::ClearFinished);
    let mut app = panel(120, 40);
    app.act(clear());
    assert_eq!(app.active(), ToolId::Tools);
    app.act(Action::SelectTab(ToolId::Proxy.tab()));
    app.act(clear());
    assert_eq!(app.active(), ToolId::Scanner);
}

/// A failure stays visible on the hosts page while something runs there.
#[test]
fn a_host_with_a_running_and_a_failed_job_says_both() {
    let mut app = App::sized(120, 40);
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    app.notice(changed(row(1, JobState::Failed, "nmap", "10.0.0.1")));
    app.notice(changed(row(2, JobState::Running, "nmap", "10.0.0.1")));
    app.settle();
    assert!(app.screen().contains("●1 ✗1"), "{}", app.screen());
}

/// RT9: a step of the Map's file browser is not repeated from here because
/// its evidence step is not kept, which has nothing to do with a secret. A
/// download that did not all arrive says so.
#[test]
fn a_file_browser_step_says_where_to_repeat_it() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    let mut get = row(1, JobState::Done, "nxc", "10.0.0.1");
    get.action_id = "smb.nxc.get".into();
    get.rerunnable = false;
    get.error = Some("incomplete: 4 of 10 bytes".into());
    let mut login = row(2, JobState::Done, "nxc", "10.0.0.1");
    login.rerunnable = false;
    many(&mut j, &port, vec![get, login]);
    let mut said = |id| {
        act(&mut j, Action::Jobs(JobsCmd::GoJob(JobId(id))), Some(&port));
        format!("{:?}", j.facts(Item::Job(JobId(id))))
    };
    let get = said(1);
    assert!(
        get.contains("file browser") && !get.contains("secret"),
        "{get}"
    );
    assert!(get.contains("incomplete: 4 of 10 bytes"), "{get}");
    let login = said(2);
    assert!(
        login.contains("secret") && !login.contains("file browser"),
        "{login}"
    );
}

/// The line "Waiting for you" leads to the stopped job itself: this view
/// shows one host, and the stopped job may be on another.
#[test]
fn the_waiting_line_opens_the_stopped_jobs_host() {
    use crate::shell::waiting::WaitingCmd;
    use hexe_core::waiting::{Stopped, Waiting, Waits};
    let mut app = App::sized(120, 40);
    app.notice(changed(row(2, JobState::Interrupted, "nmap", "10.0.0.2")));
    app.notice(changed(row(5, JobState::Done, "nmap", "10.0.0.5")));
    app.act(Action::Jobs(JobsCmd::GoJob(JobId(5))));
    app.act(Action::SelectTab(ToolId::Recast.tab()));
    let one = Waits::new(1, Some("nmap".to_owned()));
    app.state.waiting.counts = Waiting {
        jobs: one.clone(),
        stopped: Stopped {
            all: one.clone(),
            tools: one,
            scans: Waits::default(),
            newest_tool: Some(JobId(2)),
        },
        ..Waiting::default()
    };
    app.act(Action::Waiting(WaitingCmd::Jobs));
    app.settle();
    assert_eq!(app.active(), ToolId::Tools);
    assert_eq!(jobs(&app).selected, Some(JobId(2)));
    let screen = app.screen();
    assert!(screen.contains("HEXE closed while it ran"), "{screen}");
    app.act(Action::Waiting(WaitingCmd::Back));
    assert_eq!(app.active(), ToolId::Recast);
}

/// A scan held up by a refused proxy login sends nothing: its section says
/// so and why instead of looking busy.
#[test]
fn a_paused_scan_says_why() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    let ScanFeed::All { mut lines, .. } = feed() else {
        unreachable!("built above")
    };
    let line = lines
        .iter_mut()
        .find(|l| l.task.state == hexe_core::scanner::TaskState::Running)
        .expect("a running scan");
    line.paused = Some("it refused the login".into());
    let item = Item::Scan(line.task.number);
    take(&mut j, &ScanFeed::All { lines, passive: 0 }, &port);
    let title = j.title_of(item).expect("listed");
    assert_eq!((title.glyph, title.word), ("!", "paused"));
    assert!(format!("{:?}", j.facts(item)).contains("paused: it refused the login"));
}

/// While HEXE's own requests go through an upstream proxy, the question
/// before a job runs again says that the tool's do not, above the scope
/// line and what a rerun leaves alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rerun_says_that_the_tool_goes_direct() {
    let rig = crate::testkit::engine::RealEngine::start().await;
    let e = rig.engine.handle().clone();
    let note = crate::tools::target::run::UPSTREAM_NOTE;
    for proxy in ["", "http://127.0.0.1:9"] {
        e.upstream_configure(hexe_core::net::UpstreamConfig::read(proxy, "", &[], false));
        let mut j = Jobs::default();
        let mut cx = ToolCx::at(Some(e.clone()), std::time::Instant::now());
        let request = JobRequest {
            spec: hexe_core::tools::CommandSpec::new("nmap").arg("127.0.0.1"),
            meta: JobMeta::new(
                "nmap",
                "nmap",
                "127.0.0.1",
                vec!["127.0.0.1".into()],
                hexe_core::jobs::JobScope {
                    decision: Decision::Allowed,
                    overridden: None,
                },
            ),
        };
        j.ask_run_with(request, Decision::Allowed, Ask::Again, None, &mut cx);
        let reqs = cx.take_requests();
        let Some(AppRequest::Confirm(d)) = reqs.first() else {
            panic!("no question: {reqs:?}")
        };
        let at = d.message.iter().position(|m| m == note);
        assert_eq!(at.is_some(), !proxy.is_empty(), "{:?}", d.message);
        assert_eq!(d.message.last().map(String::as_str), Some(AGAIN_LINE));
        if let Some(at) = at {
            assert_eq!(at + 3, d.message.len(), "above the scope line");
        }
    }
    rig.shutdown(Duration::from_secs(5)).await;
}

/// Every host with a stopped job is marked, cancelled or cut off when HEXE
/// closed: the waiting line opens only the newest of them.
#[test]
fn hosts_with_a_stopped_job_are_marked() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut j = Jobs::default();
    let rows = vec![
        row(1, JobState::Interrupted, "nmap", "10.0.0.1"),
        row(2, JobState::Failed, "nmap", "10.0.0.1"),
        row(3, JobState::Cancelled, "nmap", "10.0.0.2"),
        row(4, JobState::Done, "nmap", "10.0.0.3"),
    ];
    many(&mut j, &port, rows.clone());
    let words = |name: &str| {
        let h = j.by.hosts.iter().find(|h| h.key.name() == name);
        h.map(page::host_words).unwrap_or_default()
    };
    assert_eq!(words("10.0.0.1"), "2 jobs · 1 failed · 1 stopped");
    assert_eq!(words("10.0.0.2"), "1 job · 1 stopped");
    assert_eq!(words("10.0.0.3"), "1 job");
    let mut app = App::sized(120, 40);
    app.act(Action::SelectTab(ToolId::Tools.tab()));
    for r in rows {
        app.notice(changed(r));
    }
    app.settle();
    let screen = app.screen();
    let line = |name: &str| {
        let l = screen
            .lines()
            .find(|l| l.contains(name) && !l.contains("nmap"));
        l.unwrap_or_default().to_owned()
    };
    assert!(screen.contains("✗1 ■1"), "{screen}");
    assert!(!line("10.0.0.3").contains('■'), "{screen}");
}

/// How a run went wrong is in its section, selected or not: the tool is
/// missing, it crashed, it ran out of time, its output was cut.
#[test]
fn a_section_says_how_the_run_went_wrong() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let failed = |id| {
        let mut r = row(id, JobState::Failed, "nmap", "10.0.0.1");
        (r.exit_code, r.signal, r.error) = (None, None, None);
        r
    };
    let mut missing = failed(1);
    missing.error = Some("not installed".into());
    let mut crashed = failed(2);
    crashed.signal = Some(11);
    let mut last_words = crashed.clone();
    last_words.id = JobId(3);
    last_words.error = Some("Assertion failed".into());
    let mut slow = failed(4);
    (slow.timed_out, slow.signal) = (true, Some(15));
    let mut cut = row(5, JobState::Done, "nmap", "10.0.0.1");
    cut.truncated = true;
    let mut j = Jobs::default();
    many(&mut j, &port, vec![missing, crashed, last_words, slow, cut]);
    let want = [
        (1, "not installed"),
        (2, "ended by signal 11"),
        (3, "Assertion failed · ended by signal 11"),
        (4, "it ran into its time limit"),
        (5, "output was cut at its cap"),
    ];
    for picked in [1, 5] {
        act(
            &mut j,
            Action::Jobs(JobsCmd::GoJob(JobId(picked))),
            Some(&port),
        );
        for (id, text) in want {
            let facts = j.facts(Item::Job(JobId(id)));
            let said = facts
                .iter()
                .any(|f| matches!(f, sections::Fact::Text(t, ..) if t == text));
            assert!(said, "#{id}: {facts:?}");
        }
    }
}

/// CRASHTOOLS-1: results left out over the cap are said under the ones
/// shown.
#[test]
fn a_section_says_what_was_left_out_over_the_cap() {
    let port = FakePort::new(Arc::new(AlwaysAllow));
    let mut summary = row(6, JobState::Done, "subfinder", "example.test");
    summary.results = 1;
    let mut j = Jobs::default();
    many(&mut j, &port, vec![summary.clone()]);
    let rec = JobRecord {
        summary,
        argv_redacted: Vec::new(),
        output: Vec::new(),
        parsed: vec![
            Discovery::Note { text: "a".into() },
            Discovery::Dropped {
                what: "lines".into(),
                count: 7,
                reason: hexe_core::tools::DropReason::Capped,
            },
        ],
        fresh: Vec::new(),
        transcript: Vec::new(),
        spec: None,
    };
    let p = hosts::Preview::of(&rec);
    assert_eq!(p.total, 1, "the count is no result");
    j.by.previews.insert(JobId(6), p);
    let said = format!("{:?}", j.facts(Item::Job(JobId(6))));
    assert!(said.contains("7 lines left out, over the cap"), "{said}");
}
