//! `time` — the test RTT exceeds the baseline by the injected delay (spec §5).
//!
//! Wires to `net::Client`'s [`Timings`](crate::net::Timings): each
//! [`Observation`](crate::matcher::ctx::Observation) carries its own timing, so
//! the baseline distribution is `baseline + controls` and the test samples are
//! `ctx.test`. Uses time-to-first-byte where known, the whole exchange
//! otherwise.

use std::time::Duration;

use crate::matcher::ctx::MatchCtx;
use crate::matcher::hit::{HitRecord, SetSummary};
use crate::matcher::verdict::Verdict;
use crate::matcher::{Matcher, MatcherKind, MatcherMeta};

/// The `time` matcher.
#[derive(Debug, Clone)]
pub struct TimeMatcher {
    meta: MatcherMeta,
    threshold: Duration,
    samples: usize,
}

impl TimeMatcher {
    /// A time matcher firing when the test RTT exceeds the baseline by at least
    /// `threshold`. `samples` is the number of test samples expected for full
    /// confidence (fewer lowers it).
    pub fn new(threshold: Duration, samples: usize) -> Self {
        Self {
            meta: MatcherMeta::builtin("builtin.time", "Time delay", MatcherKind::Time),
            threshold,
            samples: samples.max(1),
        }
    }

    /// The default time matcher: a 5 s threshold over 2 samples (the common
    /// blind-injection shape).
    pub fn default_instance() -> Self {
        Self::new(Duration::from_secs(5), 2)
    }
}

/// The smallest RTT in a sample set — robust against a single slow outlier, and
/// the hardest number for the test to beat (the injected delay must push even
/// the fastest sample past the baseline).
fn min_rtt<'a>(
    obs: impl Iterator<Item = &'a crate::matcher::ctx::Observation<'a>>,
) -> Option<Duration> {
    obs.map(|o| o.rtt()).min()
}

impl Matcher for TimeMatcher {
    fn meta(&self) -> &MatcherMeta {
        &self.meta
    }

    fn evaluate(&self, ctx: &MatchCtx<'_>) -> Verdict {
        // Baseline distribution: the unmodified request plus any controls. Use
        // the fastest baseline sample as the reference, so ordinary jitter does
        // not inflate the apparent delay.
        let baseline_rtt = min_rtt(ctx.baseline_and_controls()).unwrap_or_default();
        let Some(test_rtt) = min_rtt(ctx.test.iter()) else {
            return Verdict::miss(self.meta.id.clone());
        };

        let delta = test_rtt.saturating_sub(baseline_rtt);
        let matched = delta >= self.threshold;

        let mut evidence = HitRecord::empty(self.meta.id.clone(), 0.0);
        evidence.touch_txn(ctx.baseline.txn);
        for obs in &ctx.test {
            evidence.touch_txn(obs.txn);
        }

        // Confidence: how far past the threshold the delay is, scaled down when
        // fewer than `samples` test samples back it up.
        let confidence = if matched {
            let over = delta.as_secs_f64() - self.threshold.as_secs_f64();
            let margin = (self.threshold.as_secs_f64()).max(0.001);
            let ratio = (over / margin).clamp(0.0, 1.0);
            let base = 0.5 + 0.5 * ratio;
            let sample_factor = (ctx.test.len() as f64 / self.samples as f64).clamp(0.0, 1.0);
            base * sample_factor
        } else {
            0.0
        };

        evidence.set_summary = Some(SetSummary {
            total: ctx.test.len(),
            matched: usize::from(matched),
            note: Some(format!(
                "test {} ms vs baseline {} ms (threshold {} ms)",
                delta_ms(test_rtt),
                delta_ms(baseline_rtt),
                delta_ms(self.threshold)
            )),
        });

        Verdict::new(self.meta.id.clone(), matched, confidence, evidence)
    }
}

fn delta_ms(d: Duration) -> u128 {
    d.as_millis()
}
