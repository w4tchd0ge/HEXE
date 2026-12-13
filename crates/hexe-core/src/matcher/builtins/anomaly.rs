//! `anomaly` — the test's status/length/type falls outside the control
//! distribution (spec §5; broad fuzzing).
//!
//! Unlike `diff` (which compares the test against the single baseline),
//! `anomaly` judges the test against the whole control distribution: a new
//! status code, a length outside the control spread, or a media type never seen
//! in calibration.

use crate::matcher::calibrate::Calibration;
use crate::matcher::ctx::{MatchCtx, Observation};
use crate::matcher::hit::{EvidenceSpan, HitRecord, SetSummary};
use crate::matcher::verdict::Verdict;
use crate::matcher::{Matcher, MatcherKind, MatcherMeta};

use super::abs_span;

/// The `anomaly` matcher.
#[derive(Debug, Clone)]
pub struct AnomalyMatcher {
    meta: MatcherMeta,
    within_set: bool,
}

impl AnomalyMatcher {
    /// A new anomaly matcher.
    pub fn new() -> Self {
        Self {
            meta: MatcherMeta::builtin("builtin.anomaly", "Anomaly", MatcherKind::Anomaly),
            within_set: false,
        }
    }

    /// Judges each test response against the **other** responses of the
    /// set (leave one out) instead of the baseline and controls (SC6
    /// `parallel-divergence`): copies that all carry the same marker are
    /// compared with each other, so an echoed marker never reads as a
    /// change. Needs at least three responses; fewer is a miss.
    #[must_use]
    pub fn within_set(mut self, within_set: bool) -> Self {
        self.within_set = within_set;
        self
    }

    /// The default anomaly matcher.
    pub fn default_instance() -> Self {
        Self::new()
    }

    fn score(&self, test: &Observation<'_>, cal: &Calibration, evidence: &mut HitRecord) -> f64 {
        let mut contributions: Vec<f64> = Vec::new();

        if let Some(status) = test.status() {
            if !cal.status_seen(status) {
                contributions.push(0.7);
                if let Some(line) = test.response.status_line() {
                    if let Some(s) = line.status_code.or(Some(line.version)) {
                        if let Some(range) = abs_span(test.response, s.start, s.len()) {
                            evidence.add_span(EvidenceSpan::response(test.txn, range));
                        }
                    }
                }
            }
        }

        let len = test.body_len() as u64;
        if cal.length_is_anomalous(len) {
            contributions.push(cal.length_divergence(len).max(0.3));
            let body = test.response.body_span();
            if !body.is_empty() {
                if let Some(range) = abs_span(test.response, body.start, body.len()) {
                    evidence.add_span(EvidenceSpan::response(test.txn, range));
                }
            }
        }

        if let Some(ct) = test.content_type() {
            if !cal.content_type_seen(&ct) && !cal.content_types.is_empty() {
                contributions.push(0.5);
            }
        }

        let mut miss = 1.0_f64;
        for &c in &contributions {
            miss *= 1.0 - c.clamp(0.0, 1.0);
        }
        (1.0 - miss).clamp(0.0, 1.0)
    }
}

impl Default for AnomalyMatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl Matcher for AnomalyMatcher {
    fn meta(&self) -> &MatcherMeta {
        &self.meta
    }

    fn evaluate(&self, ctx: &MatchCtx<'_>) -> Verdict {
        let shared = (!self.within_set).then(|| Calibration::from_ctx(ctx));
        let mut evidence = HitRecord::empty(self.meta.id.clone(), 0.0);
        let mut best = 0.0_f64;
        let mut matched_tests = 0usize;
        for (i, obs) in ctx.test.iter().enumerate() {
            evidence.touch_txn(obs.txn);
            let cal = match &shared {
                Some(cal) => cal.clone(),
                None => {
                    // Leave one out: the rest of the set is the reference.
                    let mut rest = ctx
                        .test
                        .iter()
                        .enumerate()
                        .filter(|(j, _)| *j != i)
                        .map(|(_, o)| *o);
                    let (Some(first), true) = (rest.next(), ctx.test.len() >= 3) else {
                        continue;
                    };
                    let mut sub = MatchCtx::single(first, *obs);
                    sub.controls = rest.collect();
                    Calibration::from_ctx(&sub)
                }
            };
            let score = self.score(obs, &cal, &mut evidence);
            if score > 0.0 {
                matched_tests += 1;
            }
            best = best.max(score);
        }
        let matched = matched_tests > 0;
        if ctx.test.len() > 1 {
            evidence.set_summary = Some(SetSummary {
                total: ctx.test.len(),
                matched: matched_tests,
                note: None,
            });
        }
        Verdict::new(self.meta.id.clone(), matched, best, evidence)
    }
}
