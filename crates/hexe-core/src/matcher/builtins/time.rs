//! `time` — the test RTT exceeds the baseline by the injected delay (spec §5).
//!
//! The delay is measured against the baseline's **noise** (SC1 review R1):
//! the fastest test sample must beat the *fastest* baseline/control sample by
//! the threshold plus a noise term (the baseline spread beyond a tenth of the
//! threshold). A delay of exactly the threshold over a quiet baseline fires;
//! jitter as large as the threshold never reads as a delay; a match that
//! needed the noise term is tentative. A miss over a baseline whose spread
//! reaches the threshold says [`TOO_NOISY`] in its note, which the runner
//! turns into an inconclusive run.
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

/// The highest confidence a match over a noisy baseline gets (tentative).
const NOISY_CONFIDENCE: f64 = 0.5;

impl Matcher for TimeMatcher {
    fn meta(&self) -> &MatcherMeta {
        &self.meta
    }

    fn time_scaled(&self, factor: f64) -> Option<std::sync::Arc<dyn Matcher>> {
        let mut scaled = self.clone();
        // Never panics: a negative, NaN or overflowing product saturates.
        scaled.threshold = Duration::try_from_secs_f64(self.threshold.as_secs_f64() * factor)
            .unwrap_or(if factor > 0.0 {
                Duration::MAX
            } else {
                Duration::ZERO
            });
        Some(std::sync::Arc::new(scaled))
    }

    fn evaluate(&self, ctx: &MatchCtx<'_>) -> Verdict {
        // Baseline distribution: the unmodified request plus any controls.
        let baseline_rtt = min_rtt(ctx.baseline_and_controls()).unwrap_or_default();
        let baseline_max = ctx
            .baseline_and_controls()
            .map(|o| o.rtt())
            .max()
            .unwrap_or_default();
        let spread = baseline_max.saturating_sub(baseline_rtt);
        let Some(test_rtt) = min_rtt(ctx.test.iter()) else {
            return Verdict::miss(self.meta.id.clone());
        };

        // The test is compared with the *fastest* baseline sample plus a
        // noise term: the baseline's spread beyond a small tolerance (a tenth
        // of the threshold), so a few milliseconds of jitter never hide a
        // delay of exactly the threshold, and jitter as large as the
        // threshold never reads as one.
        let tolerance = self.threshold / NOISE_TOLERANCE_DIV;
        let noise_term = spread.saturating_sub(tolerance);
        let delta = test_rtt.saturating_sub(baseline_rtt);
        let matched = delta >= self.threshold.saturating_add(noise_term);
        // A baseline as wide as the threshold cannot be judged: a miss there
        // is "too noisy", never "no delay" (the runner reads the note).
        let too_noisy = !matched && spread >= self.threshold;

        let mut evidence = HitRecord::empty(self.meta.id.clone(), 0.0);
        evidence.touch_txn(ctx.baseline.txn);
        for obs in &ctx.test {
            evidence.touch_txn(obs.txn);
        }

        // Confidence: how far past the threshold (and the noise) the delay
        // is, scaled down when fewer than `samples` test samples back it up;
        // tentative when the noise term was needed.
        let confidence = if matched {
            let over =
                delta.saturating_sub(noise_term).as_secs_f64() - self.threshold.as_secs_f64();
            let margin = (self.threshold.as_secs_f64()).max(0.001);
            let ratio = (over / margin).clamp(0.0, 1.0);
            let base = 0.5 + 0.5 * ratio;
            let sample_factor = (ctx.test.len() as f64 / self.samples as f64).clamp(0.0, 1.0);
            let c = base * sample_factor;
            if noise_term > Duration::ZERO {
                c.min(NOISY_CONFIDENCE)
            } else {
                c
            }
        } else {
            0.0
        };

        let measured = format!(
            "test {} ms vs baseline {}–{} ms (threshold {} ms)",
            delta_ms(test_rtt),
            delta_ms(baseline_rtt),
            delta_ms(baseline_max),
            delta_ms(self.threshold)
        );
        evidence.set_summary = Some(SetSummary {
            total: ctx.test.len(),
            matched: usize::from(matched),
            note: Some(if too_noisy {
                format!("{TOO_NOISY} · {measured}")
            } else {
                measured
            }),
        });

        Verdict::new(self.meta.id.clone(), matched, confidence, evidence)
    }
}

/// The note a `time` miss carries when the baseline was too wide to judge
/// (its spread reached the threshold): the runner ends such a run
/// inconclusive.
pub const TOO_NOISY: &str = "baseline too noisy";

/// The baseline spread tolerated before a noise term applies: a tenth of
/// the threshold.
const NOISE_TOLERANCE_DIV: u32 = 10;

fn delta_ms(d: Duration) -> u128 {
    d.as_millis()
}
