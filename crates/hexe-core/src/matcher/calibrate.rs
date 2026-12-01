//! Calibration (spec §5, "mandatory, not optional").
//!
//! Before firing payloads, a check sends the original value **plus 1–2 benign
//! canary controls**; the responses form a *control distribution* so `diff` and
//! `anomaly` ignore CSRF tokens, timestamps and other dynamic junk. M4 does not
//! *send* the controls (that is the M5 check runner's job) — it defines the
//! data model and the control-noise logic the matchers use, computed from the
//! baseline+control observations already present in a [`MatchCtx`].

use super::ctx::MatchCtx;
use super::util::body_similarity;

/// Simple spread statistics over a set of lengths.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LengthStats {
    /// Smallest observed length.
    pub min: u64,
    /// Largest observed length.
    pub max: u64,
    /// Mean length.
    pub mean: f64,
    /// Population standard deviation.
    pub stdev: f64,
}

impl LengthStats {
    fn from_lengths(lengths: &[u64]) -> Self {
        if lengths.is_empty() {
            return Self {
                min: 0,
                max: 0,
                mean: 0.0,
                stdev: 0.0,
            };
        }
        let min = *lengths.iter().min().unwrap_or(&0);
        let max = *lengths.iter().max().unwrap_or(&0);
        let n = lengths.len() as f64;
        let mean = lengths.iter().map(|&l| l as f64).sum::<f64>() / n;
        let var = lengths
            .iter()
            .map(|&l| {
                let d = l as f64 - mean;
                d * d
            })
            .sum::<f64>()
            / n;
        Self {
            min,
            max,
            mean,
            stdev: var.sqrt(),
        }
    }

    /// The noise margin for a length comparison: the observed range plus three
    /// standard deviations. A test length within `mean ± margin` is treated as
    /// within the control distribution.
    pub fn noise_margin(&self) -> f64 {
        let range = (self.max - self.min) as f64;
        range + 3.0 * self.stdev
    }
}

/// The control distribution a `diff`/`anomaly` matcher measures a test against.
///
/// Built from the baseline + control observations, so a target whose responses
/// naturally vary (per-request CSRF tokens, timestamps) produces a wide margin
/// and a low similarity floor, suppressing the false positives homegrown
/// scanners are infamous for.
#[derive(Debug, Clone)]
pub struct Calibration {
    /// Every status code seen across baseline+controls.
    pub statuses: Vec<u16>,
    /// Length spread across baseline+controls.
    pub length: LengthStats,
    /// Every media type seen across baseline+controls (lower-cased).
    pub content_types: Vec<String>,
    /// The lowest pairwise body similarity among baseline+controls — the
    /// natural self-similarity floor of a dynamic page. A test whose similarity
    /// to the baseline sits at or above this is within the noise.
    pub similarity_floor: f64,
    /// How many observations the distribution was built from.
    pub samples: usize,
}

impl Calibration {
    /// Computes the control distribution from a context's baseline + controls.
    pub fn from_ctx(ctx: &MatchCtx<'_>) -> Self {
        let obs: Vec<_> = ctx.baseline_and_controls().collect();
        let lengths: Vec<u64> = obs.iter().map(|o| o.body_len() as u64).collect();

        let mut statuses: Vec<u16> = obs.iter().filter_map(|o| o.status()).collect();
        statuses.sort_unstable();
        statuses.dedup();

        let mut content_types: Vec<String> = obs.iter().filter_map(|o| o.content_type()).collect();
        content_types.sort();
        content_types.dedup();

        // Lowest pairwise body similarity among the controls. With one sample,
        // the page is treated as perfectly self-similar (floor 1.0): a lone
        // baseline gives no evidence of dynamism, so any divergence counts.
        let mut floor = 1.0_f64;
        for i in 0..obs.len() {
            for j in (i + 1)..obs.len() {
                let s = body_similarity(obs[i].response.body(), obs[j].response.body());
                if s < floor {
                    floor = s;
                }
            }
        }

        Self {
            statuses,
            length: LengthStats::from_lengths(&lengths),
            content_types,
            similarity_floor: floor,
            samples: obs.len(),
        }
    }

    /// True if `status` was seen in the control distribution.
    pub fn status_seen(&self, status: u16) -> bool {
        self.statuses.contains(&status)
    }

    /// True if `media_type` (lower-cased) was seen in the control distribution.
    pub fn content_type_seen(&self, media_type: &str) -> bool {
        self.content_types.iter().any(|c| c == media_type)
    }

    /// True if `len` lies outside the control length distribution (beyond the
    /// noise margin on either side).
    pub fn length_is_anomalous(&self, len: u64) -> bool {
        let margin = self.length.noise_margin();
        let lo = self.length.mean - margin;
        let hi = self.length.mean + margin;
        (len as f64) < lo || (len as f64) > hi
    }

    /// How far `len` sits outside the control margin, normalised to `0.0..=1.0`
    /// (0 inside the margin, approaching 1 as it diverges by many margins).
    pub fn length_divergence(&self, len: u64) -> f64 {
        let margin = self.length.noise_margin().max(1.0);
        let delta = (len as f64 - self.length.mean).abs();
        let over = (delta - margin).max(0.0);
        (over / (margin + over)).clamp(0.0, 1.0)
    }

    /// True if `similarity` (a test body's similarity to the baseline) falls
    /// meaningfully below the control self-similarity floor — i.e. the test
    /// diverges beyond the page's natural dynamism.
    pub fn similarity_is_anomalous(&self, similarity: f64) -> bool {
        // A small epsilon so float round-off at an exact floor is not a hit.
        similarity + 1e-6 < self.similarity_floor
    }
}
