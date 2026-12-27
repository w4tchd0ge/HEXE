//! What the Scanner tells the Jobs view about its scans
//! (`docs/ux/jobs.md` §13): the Jobs view lists scans beside tool jobs,
//! under the host they were sent to. The Scanner stays their owner: it
//! hands over each task's record and its issues as they change
//! ([`AppRequest::ScanFeed`]), and it carries out what the user asks of a
//! scan there ([`AppRequest::ScanTask`]) with its own scope checks and
//! questions.
//!
//! Issue names come from check files and passive rows; the Jobs view draws
//! them as untrusted text.

use std::sync::Arc;

use hexe_core::findings::Severity;
use hexe_core::scanner::ScanTask as CoreTask;

use super::{rows, Scanner, ScannerCmd, TaskState};
use crate::engine::{EngineNotice, RequestId};
use crate::toast::ToastLevel;
use crate::tools::{AppRequest, ToolCx};

/// Most issues of one scan the feed carries (the count is always whole).
pub const MAX_ISSUES: usize = 50;

/// One issue of a scan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanIssueLine {
    /// Its severity.
    pub severity: Severity,
    /// What it is called.
    pub name: String,
}

/// One scan as the Jobs view lists it.
#[derive(Debug, Clone)]
pub struct ScanLine {
    /// The engine's record: number, state, counts, target and point.
    pub task: Arc<CoreTask>,
    /// Its issues in memory, oldest first (at most [`MAX_ISSUES`]; a task
    /// loaded from the project has its count only).
    pub issues: Vec<ScanIssueLine>,
    /// Why it sends nothing for now (a refused upstream proxy login); the
    /// record still says it runs.
    pub paused: Option<String>,
}

/// A change of the scans list.
#[derive(Debug, Clone)]
pub enum ScanFeed {
    /// The whole list, oldest first.
    All {
        /// Every scan.
        lines: Vec<ScanLine>,
        /// Kinds of passive issue listed in the Scans view.
        passive: usize,
    },
    /// One scan was added or changed.
    One(Box<ScanLine>),
    /// The passive issues changed.
    Passive(usize),
}

impl Scanner {
    /// The feed's line of task row `i`; `None` for a scan the engine
    /// refused before it had a record.
    fn feed_line(&self, i: usize) -> Option<ScanLine> {
        let row = self.tasks.get(i)?;
        let task = row.record.clone()?;
        let issues = self
            .issues
            .iter()
            .filter(|r| {
                if rows::is_passive(&r.view) {
                    return false;
                }
                // A stored task has no request id: its late issues are tied
                // to it by its own.
                (row.id != 0 && r.task == row.id)
                    || self.traced.get(&r.id).is_some_and(|t| t.scan == task.id)
            })
            .take(MAX_ISSUES)
            .map(|r| ScanIssueLine {
                severity: r.view.severity,
                name: r.view.name.clone(),
            })
            .collect();
        let paused = match &row.state {
            TaskState::Paused(why) => Some(why.clone()),
            _ => None,
        };
        Some(ScanLine {
            task,
            issues,
            paused,
        })
    }

    /// Hands the Jobs view the whole list.
    pub(super) fn feed_all(&self, cx: &mut ToolCx) {
        let lines = (0..self.tasks.len())
            .filter_map(|i| self.feed_line(i))
            .collect();
        cx.request(AppRequest::ScanFeed(Box::new(ScanFeed::All {
            lines,
            passive: self.passive_kept.len(),
        })));
    }

    fn feed_one(&self, i: Option<usize>, cx: &mut ToolCx) {
        if let Some(line) = i.and_then(|i| self.feed_line(i)) {
            cx.request(AppRequest::ScanFeed(Box::new(ScanFeed::One(Box::new(
                line,
            )))));
        }
    }

    /// Hands over what `notice` (already applied) changed.
    pub(super) fn feed_notice(&self, notice: &EngineNotice, cx: &mut ToolCx) {
        match notice {
            EngineNotice::ScanTasks(_) => self.feed_all(cx),
            EngineNotice::Scan { scan, .. } => {
                let scan: RequestId = *scan;
                self.feed_one(self.tasks.iter().position(|t| t.id == scan), cx);
            }
            EngineNotice::ScanLate { task, .. } => self.feed_one(self.task_index(&task.id), cx),
            EngineNotice::PassiveIssue { .. } => cx.request(AppRequest::ScanFeed(Box::new(
                ScanFeed::Passive(self.passive_kept.len()),
            ))),
            _ => {}
        }
    }

    /// Selects task `number` and runs `cmd` on it, the view shown or not
    /// ([`AppRequest::ScanTask`]). Every question a command asks is asked.
    pub(super) fn on_task(&mut self, number: u32, cmd: Option<ScannerCmd>, cx: &mut ToolCx) {
        self.settle_selection();
        let Some(i) = self.tasks.iter().position(|t| t.number() == Some(number)) else {
            if cmd.is_some() {
                cx.toast(
                    format!("Scan #{number} is not in the list any more"),
                    ToastLevel::Info,
                );
            }
            return;
        };
        self.sel_task = i;
        let _ = self.panes.set_focus(super::TASKS);
        if let Some(cmd) = cmd {
            let _ = self.command(cmd, cx);
        }
    }
}
