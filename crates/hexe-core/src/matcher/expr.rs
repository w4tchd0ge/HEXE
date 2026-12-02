//! The matcher expression (spec §5): a check references an *expression*, not one
//! matcher. `mode = any | all` over a **weighted set** of matchers combines into
//! one confidence (a weighted blend) and one `matched`. Weights also rank the
//! contributing verdicts.
//!
//! This is the `[[detect.of]]` shape from the spec; the M5 check loader builds a
//! [`MatcherExpr`] from TOML. M4 evaluates one over a [`MatchCtx`].

use std::sync::Arc;

use super::ctx::MatchCtx;
use super::hit::{clamp01, HitRecord, MatcherId};
use super::verdict::Verdict;
use super::Matcher;

/// Whether one matcher hit suffices (`any`) or every matcher must hit (`all`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Fire when any member matches (logical OR).
    Any,
    /// Fire only when every member matches (logical AND).
    All,
}

/// One weighted member of an expression.
#[derive(Clone)]
pub struct WeightedMatcher {
    /// The matcher to evaluate.
    pub matcher: Arc<dyn Matcher>,
    /// Its weight in the blend and ranking (clamped `0.0..=1.0`).
    pub weight: f64,
    /// Invert the member: it holds when the matcher did **not** fire ("the
    /// response did not diverge"). Applied after [`min_matched`](Self::min_matched).
    pub negate: bool,
    /// A set quantifier: the member holds only when at least this many
    /// responses of the test set matched (a race quorum). `None` keeps the
    /// matcher's own decision (one matching response suffices).
    pub min_matched: Option<usize>,
    /// The most confidence the member contributes (a lead-only signal caps
    /// itself below firm). Applied last, after the negation.
    pub max_confidence: Option<f64>,
}

/// The most a negated member contributes: the absence of a signal is a lead
/// for a person to verify, never a confirmation.
pub const NEGATED_CONFIDENCE: f64 = 0.5;

impl WeightedMatcher {
    /// A weighted member.
    pub fn new(matcher: Arc<dyn Matcher>, weight: f64) -> Self {
        Self {
            matcher,
            weight: clamp01(weight),
            negate: false,
            min_matched: None,
            max_confidence: None,
        }
    }

    /// Caps the member's confidence (see [`max_confidence`](Self::max_confidence)).
    #[must_use]
    pub fn with_max_confidence(mut self, cap: Option<f64>) -> Self {
        self.max_confidence = cap.map(clamp01);
        self
    }

    /// Inverts the member (see [`negate`](Self::negate)).
    #[must_use]
    pub fn negated(mut self, negate: bool) -> Self {
        self.negate = negate;
        self
    }

    /// Requires at least `n` matching responses in the test set.
    #[must_use]
    pub fn with_min_matched(mut self, n: Option<usize>) -> Self {
        self.min_matched = n.map(|n| n.max(1));
        self
    }

    /// Evaluates the matcher, then applies the quantifier, the negation and
    /// the cap.
    pub fn evaluate(&self, ctx: &MatchCtx<'_>) -> Verdict {
        let mut verdict = self.matcher.evaluate(ctx);
        if let Some(min) = self.min_matched {
            // Matchers summarise a response set only when it has more than
            // one member; a single response counts as 0 or 1.
            let count = verdict
                .evidence
                .set_summary
                .as_ref()
                .map_or(usize::from(verdict.matched), |s| s.matched);
            if verdict.matched && count < min {
                verdict.matched = false;
                verdict.confidence = 0.0;
                verdict.evidence.confidence = 0.0;
            }
        }
        if self.negate {
            verdict.matched = !verdict.matched;
            verdict.confidence = if verdict.matched {
                NEGATED_CONFIDENCE
            } else {
                0.0
            };
            verdict.evidence.confidence = verdict.confidence;
            // The spans marked what the matcher saw; a negated member holds
            // because it saw nothing, so they are not evidence for it.
            verdict.evidence.spans.clear();
        }
        if let Some(cap) = self.max_confidence {
            verdict.confidence = verdict.confidence.min(cap);
            verdict.evidence.confidence = verdict.evidence.confidence.min(cap);
        }
        verdict
    }
}

impl std::fmt::Debug for WeightedMatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WeightedMatcher")
            .field("matcher", &self.matcher.meta().id)
            .field("weight", &self.weight)
            .field("negate", &self.negate)
            .field("min_matched", &self.min_matched)
            .field("max_confidence", &self.max_confidence)
            .finish()
    }
}

/// A weighted set of matchers combined under a [`Mode`].
#[derive(Clone, Debug)]
pub struct MatcherExpr {
    /// `any` or `all`.
    pub mode: Mode,
    /// The weighted members (`[[detect.of]]`).
    pub of: Vec<WeightedMatcher>,
}

impl MatcherExpr {
    /// An expression.
    pub fn new(mode: Mode, of: Vec<WeightedMatcher>) -> Self {
        Self { mode, of }
    }

    /// This expression with every `time` member's threshold scaled by
    /// `factor` ([`Matcher::time_scaled`]); `None` when no member measures
    /// time (nothing to scale).
    pub fn time_scaled(&self, factor: f64) -> Option<Self> {
        let mut changed = false;
        let of = self
            .of
            .iter()
            .map(|wm| match wm.matcher.time_scaled(factor) {
                Some(matcher) => {
                    changed = true;
                    WeightedMatcher {
                        matcher,
                        ..wm.clone()
                    }
                }
                None => wm.clone(),
            })
            .collect();
        changed.then(|| Self::new(self.mode, of))
    }

    /// Evaluates every member over `ctx` and blends the results.
    pub fn evaluate(&self, ctx: &MatchCtx<'_>) -> ExprOutcome {
        let mut members: Vec<(f64, Verdict)> = Vec::with_capacity(self.of.len());
        for wm in &self.of {
            let verdict = wm.evaluate(ctx);
            members.push((wm.weight, verdict));
        }

        let matched = match self.mode {
            Mode::Any => members.iter().any(|(_, v)| v.matched),
            Mode::All => !members.is_empty() && members.iter().all(|(_, v)| v.matched),
        };

        // Weighted blend of confidences. Under `any` the overall decision rests
        // on the matched members, so blend over those; with none matched, blend
        // over all (a weak overall signal). Under `all`, blend over everything.
        let blend_set: Vec<&(f64, Verdict)> = match self.mode {
            Mode::Any if matched => members.iter().filter(|(_, v)| v.matched).collect(),
            _ => members.iter().collect(),
        };
        let confidence = weighted_mean(&blend_set);

        // Evidence: fold the contributing verdicts' records into one, keyed by
        // the highest-weighted contributor. Contributors are the matched
        // members (or all, if none matched).
        let contributors: Vec<&(f64, Verdict)> = if matched {
            match self.mode {
                Mode::Any => members.iter().filter(|(_, v)| v.matched).collect(),
                Mode::All => members.iter().collect(),
            }
        } else {
            members.iter().collect()
        };
        let evidence = merge_evidence(&contributors, confidence);

        // Rank members by weight × confidence, descending.
        members.sort_by(|a, b| {
            let ra = a.0 * a.1.confidence;
            let rb = b.0 * b.1.confidence;
            rb.partial_cmp(&ra).unwrap_or(std::cmp::Ordering::Equal)
        });

        ExprOutcome {
            matched,
            confidence,
            evidence,
            ranked: members,
        }
    }
}

/// The result of evaluating a [`MatcherExpr`].
#[derive(Debug, Clone)]
pub struct ExprOutcome {
    /// Whether the expression fired (per its [`Mode`]).
    pub matched: bool,
    /// The blended confidence, `0.0..=1.0`.
    pub confidence: f64,
    /// The merged evidence of the contributing matchers.
    pub evidence: HitRecord,
    /// Each member's `(weight, verdict)`, ranked by `weight × confidence`.
    pub ranked: Vec<(f64, Verdict)>,
}

impl ExprOutcome {
    /// The highest-ranked member's verdict, if any.
    pub fn top(&self) -> Option<&Verdict> {
        self.ranked.first().map(|(_, v)| v)
    }
}

fn weighted_mean(members: &[&(f64, Verdict)]) -> f64 {
    let total: f64 = members.iter().map(|(w, _)| *w).sum();
    if total <= 0.0 {
        // No weights: fall back to a plain mean of confidences.
        if members.is_empty() {
            return 0.0;
        }
        let mean = members.iter().map(|(_, v)| v.confidence).sum::<f64>() / members.len() as f64;
        return clamp01(mean);
    }
    let sum: f64 = members.iter().map(|(w, v)| w * v.confidence).sum();
    clamp01(sum / total)
}

/// Folds the contributors' hit records into one, labelled with a synthetic
/// combined id and the blended confidence.
fn merge_evidence(contributors: &[&(f64, Verdict)], confidence: f64) -> HitRecord {
    let id = MatcherId::new("expr");
    let mut record = HitRecord::empty(id, confidence);
    // Preserve the strongest contributor's set_summary, if any.
    let mut best_rank = f64::NEG_INFINITY;
    for (w, v) in contributors {
        record.absorb(&v.evidence);
        let rank = w * v.confidence;
        if v.evidence.set_summary.is_some() && rank > best_rank {
            best_rank = rank;
            record.set_summary = v.evidence.set_summary.clone();
        }
    }
    record
}
