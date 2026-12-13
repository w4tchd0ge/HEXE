//! Late out-of-band hits (SC3, plan `docs/design/scanner-checks-plan.md` §3
//! SC3 and §6 `rendered-fetch`).
//!
//! An out-of-band check waits `oast_wait_secs` for interactions; a miss ends
//! the run `Inconclusive`. A target that fetches the planted value *later*
//! (a PDF renderer, a link preview, a mail queue) calls back after that
//! window. A [`LateWatch`] keeps what a finished run planted (its payload
//! ids, when each was sent, the probe transaction) so an interaction that
//! arrives later can still be judged: it becomes an [`Issue`] marked late
//! ([`Issue::is_late`]) and reopens the task ([`TaskBook::record_late`]).
//! An interaction for a task that is gone is dropped.
//!
//! Only the check's `callback` members (and its callback raises) judge a late
//! hit: the in-band responses were already judged in the run and are not
//! kept. A check whose detect expression is `all` of several members cannot
//! be decided by a callback alone, so it leaves no watch.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;

use crate::http::{HttpMessage, MessageKind};
use crate::insertion::Context;
use crate::matcher::{
    MatchCtx, MatcherExpr, MatcherKind, Mode, OastSignal, Observation, PayloadView, TransactionId,
};
use crate::net::Timings;
use crate::oast::{Interaction, PayloadId};

use super::check::{Check, Raise};
use super::oast::{OastEvidence, MAX_ISSUE_INTERACTIONS, MAX_RUN_INTERACTIONS};
use super::outcome::Issue;
use super::runner::OAST_CLOCK_SKEW;
use super::task::{ScanId, TaskBook, TaskState};

/// How many times the check's own wait HEXE keeps listening after a run
/// (UX `scanner-oast.md` open point 1).
const LISTEN_FACTOR: u32 = 60;
/// The longest a finished run listens for late hits.
pub const MAX_LISTEN: Duration = Duration::from_secs(10 * 60);

/// One payload a finished run planted.
#[derive(Debug, Clone)]
pub(super) struct LatePlant {
    /// The minted payload's id.
    pub id: PayloadId,
    /// Its DNS label (the callback token).
    pub label: String,
    /// The payload line with the label planted (before the recipe).
    pub raw: Vec<u8>,
    /// What was sent.
    pub transformed: Vec<u8>,
    /// When its probe went out.
    pub sent_at: SystemTime,
    /// The probe's history row.
    pub txn: Option<TransactionId>,
}

/// What a finished out-of-band run still listens for.
#[derive(Debug, Clone)]
pub struct LateWatch {
    check_id: String,
    name: String,
    payload_ids: Vec<PayloadId>,
    plants: Vec<LatePlant>,
    /// The check's callback members only.
    detect: MatcherExpr,
    /// The check's raises whose condition is a callback.
    raises: Vec<Raise>,
    severity: crate::findings::Severity,
    tags: Vec<String>,
    info: std::sync::Arc<super::check::CheckInfo>,
    insertion: Context,
    origin_ref: String,
    /// When the run stopped waiting.
    waited_until: SystemTime,
    listen: Duration,
    /// A response stand-in for the matcher context (callback members never
    /// read it).
    placeholder: HttpMessage,
}

impl LateWatch {
    /// The watch of `check`'s run, or `None` when it planted nothing or its
    /// detect expression cannot be decided by a callback alone.
    pub(super) fn new(
        check: &Check,
        insertion: Context,
        scan_id: &str,
        plants: Vec<LatePlant>,
        waited_until: SystemTime,
    ) -> Option<Self> {
        let expr = check.detect();
        let callbacks: Vec<_> = expr
            .of
            .iter()
            .filter(|m| m.matcher.meta().kind == MatcherKind::Callback && !m.negate)
            .cloned()
            .collect();
        if plants.is_empty() || callbacks.is_empty() {
            return None;
        }
        if expr.mode == Mode::All && callbacks.len() != expr.of.len() {
            return None;
        }
        let raises = check
            .raises()
            .iter()
            .filter(|r| r.when.matcher.meta().kind == MatcherKind::Callback && !r.when.negate)
            .cloned()
            .collect();
        let step = check
            .steps()
            .get(check.detect_on_index())
            .map(|s| s.id.clone())
            .unwrap_or_default();
        let wait = check.run_config().oast_wait;
        let listen = wait.saturating_mul(LISTEN_FACTOR).min(MAX_LISTEN);
        Some(Self {
            check_id: check.id().to_owned(),
            name: check.name().to_owned(),
            payload_ids: plants.iter().map(|p| p.id.clone()).collect(),
            plants,
            detect: MatcherExpr::new(Mode::Any, callbacks),
            raises,
            severity: check.severity(),
            tags: check.tags().to_vec(),
            info: check.info_arc(),
            insertion,
            origin_ref: format!("scan:{scan_id}/check:{}/step:{step}", check.id()),
            waited_until,
            listen,
            placeholder: HttpMessage::new(
                MessageKind::Response,
                Bytes::from_static(b"HTTP/1.1 204 No Content\r\n\r\n"),
            ),
        })
    }

    /// The check the watch belongs to.
    pub fn check_id(&self) -> &str {
        &self.check_id
    }

    /// The payloads the run planted (one per payload line).
    pub fn payload_ids(&self) -> &[PayloadId] {
        &self.payload_ids
    }

    /// When the run stopped waiting (late hits are measured from here).
    pub fn waited_until(&self) -> SystemTime {
        self.waited_until
    }

    /// How long HEXE keeps listening after the run: the check's wait × 60,
    /// at most [`MAX_LISTEN`].
    pub fn listen_window(&self) -> Duration {
        self.listen
    }

    /// When listening ends (Unix ms).
    pub fn listen_until_ms(&self) -> u64 {
        let end = self.waited_until + self.listen;
        end.duration_since(UNIX_EPOCH)
            .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
            .unwrap_or(0)
    }

    /// Judges interactions that arrived after the run's wait: an issue marked
    /// late when one answers a planted payload (and is not older than its
    /// probe), `None` otherwise.
    pub fn judge(&self, interactions: &[Interaction]) -> Option<Issue> {
        for plant in &self.plants {
            let not_before = plant
                .sent_at
                .checked_sub(OAST_CLOCK_SKEW)
                .unwrap_or(UNIX_EPOCH);
            let hits: Vec<&Interaction> = interactions
                .iter()
                .filter(|i| i.payload_id == plant.id && i.at >= not_before)
                .take(MAX_RUN_INTERACTIONS)
                .collect();
            if hits.is_empty() {
                continue;
            }
            let txn = plant.txn.unwrap_or(TransactionId(0));
            let signals: Vec<OastSignal> = hits
                .iter()
                .filter_map(|i| OastSignal::from_interaction(i, plant.label.clone()))
                .map(|s| match plant.txn {
                    Some(t) => s.with_txn(t),
                    None => s,
                })
                .collect();
            let obs = Observation::new(&self.placeholder, Timings::default(), txn);
            let ctx = MatchCtx {
                baseline: obs,
                controls: Vec::new(),
                test: vec![obs],
                payload: PayloadView::transformed(plant.raw.clone(), plant.transformed.clone()),
                insertion: self.insertion.clone(),
                callback_token: Some(plant.label.clone()),
                oast: signals,
            };
            let outcome = self.detect.evaluate(&ctx);
            if !outcome.matched {
                continue;
            }
            let mut severity = self.severity;
            let mut confidence = outcome.confidence;
            for raise in &self.raises {
                if raise.applies_to(&plant.raw) && raise.when.evaluate(&ctx).matched {
                    if let Some(s) = raise.severity {
                        severity = severity.max(s);
                    }
                    if let Some(c) = raise.confidence {
                        confidence = confidence.max(c);
                    }
                }
            }
            let mut hit = outcome.evidence;
            hit.confidence = confidence;
            if let Some(t) = plant.txn {
                hit.touch_txn(t);
            }
            return Some(Issue {
                check_id: self.check_id.clone(),
                name: self.name.clone(),
                severity,
                tags: self.tags.clone(),
                confidence,
                insertion: self.insertion.clone(),
                payload: PayloadView::transformed(plant.raw.clone(), plant.transformed.clone()),
                hit,
                origin_ref: self.origin_ref.clone(),
                info: self.info.clone(),
                oast: hits
                    .iter()
                    .take(MAX_ISSUE_INTERACTIONS)
                    .map(|i| OastEvidence::late(i, self.waited_until))
                    .collect(),
            });
        }
        None
    }
}

impl Issue {
    /// True when the issue was raised after its run ended: by an out-of-band
    /// interaction that arrived after the run's wait ([`LateWatch::judge`]),
    /// or by a planted marker surfacing in later traffic (SC8.c,
    /// [`StoredInputTracer::judge`](super::tracer::StoredInputTracer::judge)).
    pub fn is_late(&self) -> bool {
        self.oast.iter().any(|e| e.late_by.is_some())
            || self.hit.matcher_id.as_str() == super::tracer::TRACER_MATCHER_ID
    }

    /// How long after the run's wait the first late interaction arrived
    /// (`None` for a stored-input surfacing: its delay comes with the
    /// judgement, [`Traced::late_by`](super::tracer::Traced)).
    pub fn late_by(&self) -> Option<Duration> {
        self.oast.iter().filter_map(|e| e.late_by).min()
    }
}

impl TaskBook {
    /// Reopens task `id` with a late `issue`: the task becomes matched and
    /// counts the issue. `false` (and nothing changes) when the task is gone,
    /// still running, ran another check, or was already reopened by a late
    /// hit (one late flaw per run counts once; its listener stops there).
    pub fn record_late(&mut self, id: &ScanId, issue: &Issue, now_ms: u64) -> bool {
        let fits = self.get(id).is_some_and(|t| {
            t.state.finished() && t.late == 0 && t.spec.check_id == issue.check_id
        });
        if !fits {
            return false;
        }
        self.update(id, |t| {
            t.state = TaskState::Matched;
            t.issues = t.issues.saturating_add(1);
            t.worst = t.worst.max(Some(issue.severity));
            t.late = t.late.saturating_add(1);
            t.late_ms = Some(now_ms);
        })
        .is_some()
    }
}
