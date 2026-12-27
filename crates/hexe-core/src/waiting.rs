//! What waits when a project is opened again (`docs/ux/no-dashboard.md`):
//! findings recorded but not decided on, payloads that called back, and
//! work the end of the last session stopped.
//!
//! The counts come from what the project stores; the engine asks the
//! stores off the UI thread and [`stopped`] picks the stopped work.
//! Previews can hold text a target or a plugin wrote: they are capped
//! here, and whoever draws them escapes them.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::findings::FindingId;
use crate::jobs::{JobId, JobState, JobSummary};
use crate::oast::{OastSeq, PayloadId};
use crate::scanner::{ScanTask, TaskState};

/// Longest preview (chars).
pub const MAX_PREVIEW: usize = 120;

/// One kind of waiting thing: how many, and the newest one's name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Waits {
    /// How many wait.
    pub count: u64,
    /// The newest one in a few words. Untrusted text.
    pub preview: Option<String>,
}

impl Waits {
    /// `count` things, the newest called `preview` (capped; dropped when
    /// nothing waits or it is blank).
    pub fn new(count: u64, preview: Option<String>) -> Self {
        let preview = preview
            .filter(|p| count > 0 && !p.trim().is_empty())
            .map(|p| p.chars().take(MAX_PREVIEW).collect());
        Self { count, preview }
    }
}

/// The work the end of the last session stopped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stopped {
    /// All of it.
    pub all: Waits,
    /// The tools.
    pub tools: Waits,
    /// The scans.
    pub scans: Waits,
    /// The newest of the tools: the one to open.
    pub newest_tool: Option<JobId>,
}

impl Stopped {
    /// What is left once the user has been at the tools, the scans or both.
    pub fn left(&self, tools_seen: bool, scans_seen: bool) -> Waits {
        match (tools_seen, scans_seen) {
            (false, false) => self.all.clone(),
            (true, false) => self.scans.clone(),
            (false, true) => self.tools.clone(),
            (true, true) => Waits::default(),
        }
    }
}

/// Everything that waits.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Waiting {
    /// Findings still a draft, recorded before this session.
    pub findings: Waits,
    /// The newest of them, the one the preview names.
    pub newest_finding: Option<FindingId>,
    /// Payloads with a hit the user has not had a chance to see.
    pub hits: Waits,
    /// The newest hit counted in `hits`, and the payload it called.
    pub unseen: Option<(PayloadId, OastSeq)>,
    /// Tools and scans the end of the last session stopped.
    pub jobs: Waits,
    /// The same work, tools and scans apart: they are seen in two views.
    pub stopped: Stopped,
    /// The newest Oracle hit stored (its arrival number); `None` while no
    /// store is open.
    pub newest_hit: Option<i64>,
}

impl Waiting {
    /// Whether nothing waits.
    pub fn is_empty(&self) -> bool {
        self.findings.count == 0 && self.hits.count == 0 && self.jobs.count == 0
    }
}

/// The last session, for telling its stopped work from older work.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LastSession {
    /// When it opened the project (Unix ms).
    pub opened_ms: u64,
    /// When it closed it in good order (Unix ms); 0 after a crash.
    pub closed_ms: u64,
    /// When this session opened it (Unix ms).
    pub now_ms: u64,
}

fn at(ms: u64) -> SystemTime {
    UNIX_EPOCH
        .checked_add(Duration::from_millis(ms))
        .unwrap_or(UNIX_EPOCH)
}

/// The tools and scans the end of `last` stopped. Work stopped by an
/// earlier end is not news, and neither is what the user cancelled:
/// closing in good order stores the running tools as cancelled, so those
/// count only when they ended after the closing began.
pub fn stopped(jobs: &[JobSummary], scans: &[ScanTask], last: LastSession) -> Stopped {
    let (from, until) = (at(last.opened_ms), at(last.now_ms));
    let mut tools: Vec<(SystemTime, String)> = Vec::new();
    let mut newest_tool: Option<(SystemTime, JobId)> = None;
    let mut checks: Vec<(SystemTime, String)> = Vec::new();
    for job in jobs {
        if job.queued < from || job.queued >= until {
            continue;
        }
        let cut_off = match job.state {
            JobState::Interrupted => true,
            JobState::Cancelled => {
                last.closed_ms > 0
                    && job
                        .ended
                        .is_some_and(|e| e >= at(last.closed_ms) && e < until)
            }
            _ => false,
        };
        if cut_off {
            let name = format!("{} · {}", job.label, job.target);
            tools.push((job.queued, name));
            newest_tool = newest_tool.max(Some((job.queued, job.id)));
        }
    }
    for scan in scans {
        if scan.state == TaskState::Interrupted
            && scan.created_ms >= last.opened_ms
            && scan.created_ms < last.now_ms
        {
            let name = format!("{} · {}", scan.spec.check_name, scan.spec.target.host);
            checks.push((at(scan.created_ms), name));
        }
    }
    let waits = |work: &[&(SystemTime, String)]| {
        let newest = work.iter().max_by_key(|(when, _)| *when);
        Waits::new(
            u64::try_from(work.len()).unwrap_or(u64::MAX),
            newest.map(|(_, name)| name.clone()),
        )
    };
    let all: Vec<_> = tools.iter().chain(&checks).collect();
    Stopped {
        all: waits(&all),
        tools: waits(&all[..tools.len()]),
        scans: waits(&all[tools.len()..]),
        newest_tool: newest_tool.map(|(_, id)| id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::{HttpMessage, Span};
    use crate::insertion::InsertionPoint;
    use crate::jobs::{JobId, JobSummary};
    use crate::net::{Scheme, Target};
    use crate::scanner::{CheckRegistry, ScanSpec, TaskBook};
    use crate::tools::Decision;

    const LAST: LastSession = LastSession {
        opened_ms: 1_000,
        closed_ms: 5_000,
        now_ms: 9_000,
    };

    fn job(state: JobState, queued: u64, ended: Option<u64>) -> JobSummary {
        JobSummary {
            id: JobId(1),
            action_id: "nmap".into(),
            action_version: 1,
            label: format!("nmap {queued}"),
            tool: "nmap".into(),
            target: "10.0.0.5".into(),
            hosts: Vec::new(),
            state,
            queued: at(queued),
            started: None,
            ended: ended.map(at),
            exit_code: None,
            signal: None,
            timed_out: false,
            display_command: String::new(),
            scope_decision: Decision::Allowed,
            scope_override: None,
            results: 0,
            truncated: false,
            error: None,
            lines: 0,
            host_id: None,
            service_id: None,
            rerunnable: false,
            import: None,
            urls: None,
        }
    }

    #[test]
    fn work_the_last_end_stopped_counts() {
        let mut jobs = [
            job(JobState::Cancelled, 3_000, Some(5_001)),
            job(JobState::Interrupted, 2_000, None),
        ];
        jobs[0].id = JobId(2);
        let got = stopped(&jobs, &[], LAST);
        assert_eq!((got.all.count, got.tools.count, got.scans.count), (2, 2, 0));
        assert_eq!(got.all.preview.as_deref(), Some("nmap 3000 · 10.0.0.5"));
        assert_eq!(got.newest_tool, Some(JobId(2)));
    }

    fn scan(book: &mut TaskBook, created_ms: u64) {
        let msg = HttpMessage::request(b"GET /x?q=abc HTTP/1.1\r\nHost: t.test\r\n\r\n".to_vec());
        let point = InsertionPoint::from_selection(&msg, Span::new(9, 12)).unwrap();
        let check = CheckRegistry::builtin()
            .unwrap()
            .get("reflected-input")
            .cloned()
            .unwrap();
        let target = Target::new(Scheme::Http, "t.test", 80);
        book.create(ScanSpec::new(target, msg, point, check), None, created_ms);
    }

    #[test]
    fn scans_and_tools_count_apart() {
        let mut book = TaskBook::new();
        // Last week's, the last session's, and this one's own.
        for created in [500, 4_000, 9_500] {
            scan(&mut book, created);
        }
        assert_eq!(stopped(&[], book.tasks(), LAST), Stopped::default());
        book.interrupt_running(9_600);
        let jobs = [job(JobState::Interrupted, 2_000, None)];
        let got = stopped(&jobs, book.tasks(), LAST);
        assert_eq!((got.all.count, got.tools.count, got.scans.count), (2, 1, 1));
        // The scan is the newer one.
        assert_eq!(got.all.preview, got.scans.preview);
        assert!(got
            .scans
            .preview
            .as_deref()
            .is_some_and(|p| p.ends_with("t.test")));
        assert_eq!(got.left(false, false), got.all);
        assert_eq!(got.left(true, false), got.scans);
        assert_eq!(got.left(false, true), got.tools);
        assert_eq!(got.left(true, true), Waits::default());
    }

    #[test]
    fn older_finished_and_user_cancelled_work_does_not() {
        let jobs = [
            // Last week's.
            job(JobState::Interrupted, 500, None),
            // The user cancelled it before closing.
            job(JobState::Cancelled, 2_000, Some(4_000)),
            job(JobState::Done, 2_000, Some(5_001)),
            // This session's own.
            job(JobState::Cancelled, 9_500, Some(9_600)),
        ];
        assert_eq!(stopped(&jobs, &[], LAST), Stopped::default());
        // After a crash nothing says when it closed: a cancelled tool was
        // the user's.
        let crashed = LastSession {
            closed_ms: 0,
            ..LAST
        };
        let jobs = [job(JobState::Cancelled, 3_000, Some(5_001))];
        assert_eq!(stopped(&jobs, &[], crashed).all.count, 0);
    }

    #[test]
    fn a_time_out_of_range_does_not_panic() {
        let last = LastSession {
            opened_ms: u64::MAX,
            closed_ms: u64::MAX,
            now_ms: u64::MAX,
        };
        let _ = stopped(&[job(JobState::Interrupted, 1, None)], &[], last);
    }

    #[test]
    fn previews_are_capped_and_need_something_to_name() {
        let w = Waits::new(1, Some("x".repeat(500)));
        assert_eq!(w.preview.map(|p| p.chars().count()), Some(MAX_PREVIEW));
        assert_eq!(Waits::new(0, Some("x".into())).preview, None);
        assert_eq!(Waits::new(1, Some("  ".into())).preview, None);
    }
}
