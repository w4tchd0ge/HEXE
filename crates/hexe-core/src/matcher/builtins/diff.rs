//! `diff` — the test diverges from the baseline beyond control noise (spec §5).
//!
//! Dimensions: `status`, `length`, `body_similarity`. Calibration (the
//! baseline+control distribution) sets the noise floor so a per-request CSRF
//! token or timestamp does not read as a divergence.

use crate::matcher::calibrate::Calibration;
use crate::matcher::ctx::{MatchCtx, Observation};
use crate::matcher::hit::{EvidenceSpan, HitRecord, SetSummary};
use crate::matcher::util::body_similarity;
use crate::matcher::verdict::Verdict;
use crate::matcher::{Matcher, MatcherKind, MatcherMeta};

use super::abs_span;

/// A dimension `diff` can measure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffDimension {
    /// The response status code.
    Status,
    /// The response body length.
    Length,
    /// Body similarity to the baseline.
    BodySimilarity,
}

/// The `diff` matcher.
#[derive(Debug, Clone)]
pub struct DiffMatcher {
    meta: MatcherMeta,
    dimensions: Vec<DiffDimension>,
}

impl DiffMatcher {
    /// A diff matcher over `dimensions`.
    pub fn new(dimensions: Vec<DiffDimension>) -> Self {
        Self {
            meta: MatcherMeta::builtin("builtin.diff", "Diff vs baseline", MatcherKind::Diff),
            dimensions,
        }
    }

    /// The default diff matcher: all three dimensions.
    pub fn default_instance() -> Self {
        Self::new(vec![
            DiffDimension::Status,
            DiffDimension::Length,
            DiffDimension::BodySimilarity,
        ])
    }

    fn has(&self, dim: DiffDimension) -> bool {
        self.dimensions.contains(&dim)
    }

    /// Scores one test observation against the baseline + calibration, pushing
    /// evidence spans. Returns the per-observation divergence `0.0..=1.0`.
    fn score(
        &self,
        test: &Observation<'_>,
        baseline: &Observation<'_>,
        cal: &Calibration,
        evidence: &mut HitRecord,
    ) -> f64 {
        let mut contributions: Vec<f64> = Vec::new();

        if self.has(DiffDimension::Status) {
            if let (Some(ts), Some(bs)) = (test.status(), baseline.status()) {
                if ts != bs && !cal.status_seen(ts) {
                    contributions.push(0.7);
                    if let Some(line) = test.response.status_line() {
                        let span = line.status_code.or(Some(line.version));
                        if let Some(s) = span {
                            if let Some(range) = abs_span(test.response, s.start, s.len()) {
                                evidence.add_span(EvidenceSpan::response(test.txn, range));
                            }
                        }
                    }
                }
            }
        }

        if self.has(DiffDimension::Length) {
            let div = cal.length_divergence(test.body_len() as u64);
            if div > 0.0 {
                contributions.push(div);
                push_body_span(test, evidence);
            }
        }

        if self.has(DiffDimension::BodySimilarity) {
            let sim = body_similarity(test.response.body(), baseline.response.body());
            if cal.similarity_is_anomalous(sim) {
                // Scale by how far below the floor we fell.
                let depth = (cal.similarity_floor - sim).clamp(0.0, 1.0);
                contributions.push((0.3 + 0.7 * depth).min(1.0));
                push_body_span(test, evidence);
            }
        }

        // Noisy-OR combine so several weak divergences build confidence.
        noisy_or(&contributions)
    }
}

impl Matcher for DiffMatcher {
    fn meta(&self) -> &MatcherMeta {
        &self.meta
    }

    fn evaluate(&self, ctx: &MatchCtx<'_>) -> Verdict {
        if self.dimensions.is_empty() {
            return Verdict::miss(self.meta.id.clone());
        }
        let cal = Calibration::from_ctx(ctx);
        let mut evidence = HitRecord::empty(self.meta.id.clone(), 0.0);
        evidence.touch_txn(ctx.baseline.txn);
        let mut best = 0.0_f64;
        let mut matched_tests = 0usize;
        for obs in &ctx.test {
            evidence.touch_txn(obs.txn);
            let score = self.score(obs, &ctx.baseline, &cal, &mut evidence);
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

fn push_body_span(obs: &Observation<'_>, evidence: &mut HitRecord) {
    let body = obs.response.body_span();
    if !body.is_empty() {
        if let Some(range) = abs_span(obs.response, body.start, body.len()) {
            // Avoid duplicating an identical body span from another dimension.
            let span = EvidenceSpan::response(obs.txn, range);
            if !evidence.spans.contains(&span) {
                evidence.add_span(span);
            }
        }
    }
}

/// `1 - Π(1 - cᵢ)`: combines independent divergence contributions.
fn noisy_or(contributions: &[f64]) -> f64 {
    let mut miss = 1.0_f64;
    for &c in contributions {
        miss *= 1.0 - c.clamp(0.0, 1.0);
    }
    (1.0 - miss).clamp(0.0, 1.0)
}
