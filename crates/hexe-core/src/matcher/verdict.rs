//! A matcher's decision (spec §5):
//! `Verdict = { matched: bool, confidence: 0..1, evidence, matcher }`.

use super::hit::{clamp01, HitRecord, MatcherId};

/// The outcome of one matcher over a [`MatchCtx`](super::MatchCtx). A flat
/// boolean + confidence pair (the flat 6-matcher model settled 2026-11-14), not
/// the superseded three-state `Confirmed/Suspected/NotObserved`.
#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    /// Whether the matcher fired.
    pub matched: bool,
    /// Confidence in `0.0..=1.0`.
    pub confidence: f64,
    /// Store-backed evidence (shared with findings/Canary/Apprentice).
    pub evidence: HitRecord,
    /// Which matcher decided.
    pub matcher: MatcherId,
}

impl Verdict {
    /// A verdict carrying `evidence`; `confidence` is clamped into `0.0..=1.0`
    /// and mirrored onto the evidence record.
    pub fn new(
        matcher: MatcherId,
        matched: bool,
        confidence: f64,
        mut evidence: HitRecord,
    ) -> Self {
        let confidence = clamp01(confidence);
        evidence.confidence = confidence;
        evidence.matcher_id = matcher.clone();
        Self {
            matched,
            confidence,
            evidence,
            matcher,
        }
    }

    /// A non-match with empty evidence (confidence `0.0`).
    pub fn miss(matcher: MatcherId) -> Self {
        let evidence = HitRecord::empty(matcher.clone(), 0.0);
        Self {
            matched: false,
            confidence: 0.0,
            evidence,
            matcher,
        }
    }
}
