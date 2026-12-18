//! Job end toasts from any tab (L2, QA-188).
//!
//! Every job that ends while hexe runs is announced, whichever tab is
//! shown and whoever started it (the Tools form, Target's `Run ▸`, a
//! re-run): `ffuf: common paths done · 37 URLs · M-Sh-J shows it`,
//! `… failed (exit 2)`, `… cancelled`. When the action's label is too
//! long for the 44-cell toast with the key, the tool's name stands in
//! (`ffuf done · 37 URLs · M-Sh-J shows it`); the key is dropped on the
//! Tools tab itself.
//!
//! Bursts are coalesced: a job that ends within [`COALESCE`] of the last
//! one replaces the toast with one summary over all of them (`3 jobs
//! done`, `Jobs: 2 done · 1 failed`), so a dozen jobs ending together
//! show one toast, not a dozen flickering ones.
//!
//! A batch (L10, one action on many services) tells its own end with one
//! summary toast: it registers its jobs first ([`JobQuiet`]) and their
//! ends are not toasted here ([`Quiet::claim`]).
//!
//! Names, labels and errors are tool or engine text: escaped
//! ([`escaped_text`]), never raw.

use std::time::{Duration, Instant, SystemTime};

use hexe_core::assets::{HostId, ServiceId};
use hexe_core::jobs::{JobId, JobImport, JobState, JobSummary};

use super::actions::JobsCmd;
use crate::action::Action;
use crate::toast::ToastLevel;
use crate::tools::{AppRequest, ToolId};
use crate::ui::escape::escaped_text;

/// Ends closer together than this share one summary toast.
pub const COALESCE: Duration = Duration::from_secs(2);
/// Longest error that goes into a toast (longer ones are in the output).
const SHORT_ERROR: usize = 24;

/// What a batch (L10) tells the Jobs panel about its jobs' ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobQuiet {
    /// The jobs of `action_id` on `members` (host, service) queued from
    /// `since` on end without a toast here: batch `batch` sums them up.
    Begin {
        /// The batch.
        batch: u64,
        /// The action its jobs run.
        action_id: String,
        /// The services it runs on.
        members: Vec<(HostId, ServiceId)>,
        /// When it started (its jobs are queued after).
        since: SystemTime,
    },
    /// These members of batch `batch` will never end (not queued).
    Drop {
        /// The batch.
        batch: u64,
        /// The services.
        members: Vec<(HostId, ServiceId)>,
    },
    /// Batch `batch` ended (its summary was toasted): its entries are
    /// forgotten once the panel has seen the notice that ended it
    /// ([`Quiet::sweep`]; the Target tool hears notices first, QA-473).
    End {
        /// The batch.
        batch: u64,
    },
}

/// Most batches kept quiet at once (older ones are forgotten).
const QUIET_BATCHES: usize = 16;

/// One batch kept quiet.
#[derive(Debug, Clone)]
struct QuietBatch {
    batch: u64,
    /// Its End arrived: dropped at the next [`Quiet::sweep`].
    ended: bool,
    action_id: String,
    members: Vec<(HostId, ServiceId)>,
    since: SystemTime,
}

/// The batches whose job ends are not toasted here (L10).
#[derive(Debug, Clone, Default)]
pub struct Quiet {
    batches: Vec<QuietBatch>,
}

impl Quiet {
    /// Applies what a batch said.
    pub fn apply(&mut self, q: &JobQuiet) {
        match q {
            JobQuiet::Begin {
                batch,
                action_id,
                members,
                since,
            } => {
                if self.batches.len() >= QUIET_BATCHES {
                    self.batches.remove(0);
                }
                self.batches.push(QuietBatch {
                    batch: *batch,
                    ended: false,
                    action_id: action_id.clone(),
                    members: members.clone(),
                    since: *since,
                });
            }
            JobQuiet::Drop { batch, members } => {
                if let Some(b) = self.batches.iter_mut().find(|b| b.batch == *batch) {
                    b.members.retain(|m| !members.contains(m));
                }
                self.batches.retain(|b| !b.members.is_empty());
            }
            JobQuiet::End { batch } => {
                if let Some(b) = self.batches.iter_mut().find(|b| b.batch == *batch) {
                    b.ended = true;
                }
            }
        }
    }

    /// Forgets the batches that ended (after a notice was handled).
    pub fn sweep(&mut self) {
        self.batches.retain(|b| !b.ended);
    }

    /// Whether ended job `s` belongs to a quiet batch; it is taken out of
    /// it (a later run of the same action on the service is told again).
    pub fn claim(&mut self, s: &JobSummary) -> bool {
        let (Some(h), Some(v)) = (s.host_id, s.service_id) else {
            return false;
        };
        let Some(b) = self.batches.iter_mut().find(|b| {
            b.action_id == s.action_id && s.queued >= b.since && b.members.contains(&(h, v))
        }) else {
            return false;
        };
        b.members.retain(|m| *m != (h, v));
        self.batches.retain(|b| !b.members.is_empty());
        true
    }
}

/// How a job ended, for the summary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Done,
    /// Done, but its output was refused by the asset import (L1).
    NotImported,
    Failed,
    Cancelled,
}

fn end_of(s: &JobSummary) -> End {
    match s.state {
        JobState::Done if s.import.as_ref().is_some_and(JobImport::is_refused) => End::NotImported,
        JobState::Done if s.error.is_none() => End::Done,
        JobState::Cancelled => End::Cancelled,
        _ => End::Failed,
    }
}

/// Recent job ends, for coalescing.
#[derive(Debug, Clone, Default)]
pub struct Ended {
    /// When the last one ended.
    last: Option<Instant>,
    done: usize,
    not_imported: usize,
    failed: usize,
    cancelled: usize,
    /// The burst's first job that failed, and its latest job.
    first_failed: Option<JobId>,
    latest: Option<JobId>,
}

impl Ended {
    /// Counts job `s` as ended at `now` and returns the toast to show:
    /// its own, or a summary of the burst it belongs to.
    /// A job whose output went into Target › Services (L1) says what the
    /// import did instead of the generic `done` (one toast, not two); in
    /// a burst it counts like any other, a refused import as `not
    /// imported`.
    pub fn record(&mut self, s: &JobSummary, now: Instant) -> AppRequest {
        if self
            .last
            .is_none_or(|t| now.saturating_duration_since(t) > COALESCE)
        {
            *self = Self::default();
        }
        self.last = Some(now);
        match end_of(s) {
            End::Done => self.done += 1,
            End::NotImported => {
                self.not_imported += 1;
                self.first_failed = self.first_failed.or(Some(s.id));
            }
            End::Failed => {
                self.failed += 1;
                self.first_failed = self.first_failed.or(Some(s.id));
            }
            End::Cancelled => self.cancelled += 1,
        }
        self.latest = Some(s.id);
        if self.done + self.not_imported + self.failed + self.cancelled == 1 {
            match &s.import {
                // F4: a service's ffuf run keeps its own count of the
                // URLs it kept (QA-203).
                Some(JobImport::Filed(_)) if s.urls.is_some() => end_toast(s),
                Some(i) if s.state == JobState::Done => import_toast(s, i),
                _ => end_toast(s),
            }
        } else {
            self.summary()
        }
    }

    /// The job the last toast named, for `jobs.show` (L2 UX 1): the
    /// burst's first failed one, else its latest.
    pub fn named(&self) -> Option<JobId> {
        self.first_failed.or(self.latest)
    }

    /// `3 jobs done` / `Jobs: 2 done · 1 not imported · 1 failed · 1
    /// cancelled`.
    fn summary(&self) -> AppRequest {
        let n = self.done + self.not_imported + self.failed + self.cancelled;
        let kinds: Vec<(usize, &str)> = [
            (self.done, "done"),
            (self.not_imported, "not imported"),
            (self.failed, "failed"),
            (self.cancelled, "cancelled"),
        ]
        .into_iter()
        .filter(|(k, _)| *k > 0)
        .collect();
        let text = match kinds.as_slice() {
            [(_, word)] => format!("{n} jobs {word}"),
            _ => {
                let parts: Vec<String> = kinds.iter().map(|(k, w)| format!("{k} {w}")).collect();
                format!("Jobs: {}", parts.join(" · "))
            }
        };
        let level = if self.failed > 0 || self.not_imported > 0 {
            ToastLevel::Warn
        } else if self.done > 0 {
            ToastLevel::Success
        } else {
            ToastLevel::Info
        };
        fit(vec![text], level)
    }
}

/// The toast for one job that ended.
pub fn end_toast(s: &JobSummary) -> AppRequest {
    let (whats, level) = outcomes(s);
    let names = names_of(s);
    fit(
        whats
            .iter()
            .flat_map(|w| names.iter().map(move |n| format!("{n} {w}")))
            .collect(),
        level,
    )
}

/// [`outcome`], and for an ffuf job whose hits were filed under a
/// service (QA-203) what was kept, as the service's URLs row counts it:
/// `done · 2 URLs · 4 elsewhere` when that fits, else `done · 2 URLs`.
fn outcomes(s: &JobSummary) -> (Vec<String>, ToastLevel) {
    let (what, level) = outcome(s);
    match &s.urls {
        Some(t) if s.state == JobState::Done && s.error.is_none() => {
            let kept = results_word(&s.tool, usize::try_from(t.kept).unwrap_or(usize::MAX));
            let mut whats = Vec::new();
            if t.foreign > 0 {
                whats.push(format!("done · {kept} · {} elsewhere", t.foreign));
            }
            whats.push(format!("done · {kept}"));
            (whats, level)
        }
        _ => (vec![what], level),
    }
}

/// L1: the end toast of a job whose output went into Target › Services
/// (an nmap job): the import's counts stand in for the generic `done ·
/// N results` (`nmap done · 2 new hosts · 9 services`), with the same
/// name fallback, key and quiet tab.
pub fn import_toast(s: &JobSummary, import: &JobImport) -> AppRequest {
    let (phrases, level) = crate::tools::target::services::text::job_import_phrases(import);
    let names = names_of(s);
    let texts = phrases
        .iter()
        .flat_map(|p| names.iter().map(move |n| format!("{n} {p}")))
        .collect();
    fit(texts, level)
}

/// What a job is called in a toast, preferred first: its label, its
/// tool, `Job #N` (escaped).
fn names_of(s: &JobSummary) -> Vec<String> {
    let mut names = Vec::new();
    let label = escaped_text(s.label.trim());
    let tool = escaped_text(s.tool.trim());
    if !label.is_empty() {
        names.push(label);
    }
    if !tool.is_empty() && !names.contains(&tool) {
        names.push(tool);
    }
    if names.is_empty() {
        names.push(format!("Job {}", s.id));
    }
    names
}

/// `done · 37 URLs`, `failed (exit 2)`, `cancelled`, and the level.
fn outcome(s: &JobSummary) -> (String, ToastLevel) {
    match s.state {
        JobState::Done => match s.error.as_deref() {
            None => (
                format!("done · {}", results_word(&s.tool, s.results)),
                ToastLevel::Success,
            ),
            Some(e) => (format!("done · {}", short_error(e)), ToastLevel::Warn),
        },
        JobState::Cancelled => ("cancelled".to_owned(), ToastLevel::Info),
        JobState::Failed if s.timed_out => ("timed out".to_owned(), ToastLevel::Warn),
        _ => {
            let mut t = "failed".to_owned();
            match (s.exit_code, s.signal, s.error.as_deref()) {
                (Some(c), _, _) => t.push_str(&format!(" (exit {c})")),
                (None, Some(sig), _) => t.push_str(&format!(" (sig {sig})")),
                (None, None, Some(e)) => {
                    t.push_str(" · ");
                    t.push_str(&short_error(e));
                }
                (None, None, None) => {}
            }
            (t, ToastLevel::Warn)
        }
    }
}

/// An error short enough for a toast: the store's own reasons in plain
/// words, else the text itself when it is short, else `see Output`.
fn short_error(e: &str) -> String {
    if e.starts_with("no output") {
        "no output file".to_owned()
    } else if e.starts_with("could not parse") {
        "output not readable".to_owned()
    } else if e.chars().count() <= SHORT_ERROR {
        escaped_text(e)
    } else {
        "see Output".to_owned()
    }
}

/// `37 URLs` for ffuf, `4 domains` for subfinder, else `6 results`.
pub fn results_word(tool: &str, n: usize) -> String {
    let (one, many) = match tool {
        "ffuf" => ("URL", "URLs"),
        "subfinder" => ("domain", "domains"),
        _ => ("result", "results"),
    };
    match n {
        0 => format!("no {many}"),
        1 => format!("1 {one}"),
        n => format!("{n} {many}"),
    }
}

fn fit(texts: Vec<String>, level: ToastLevel) -> AppRequest {
    AppRequest::ToastFit {
        texts,
        level,
        action: Box::new(Action::Jobs(JobsCmd::Show)),
        verb: "shows it",
        quiet_on: Some(ToolId::Tools),
        background: true,
    }
}
