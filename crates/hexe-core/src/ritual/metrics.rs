//! Per-row analysis of Ritual results (QC3): what each response looks like
//! next to the attack's **baseline** (the unmodified template, sent once
//! first) and next to the rest of the run.
//!
//! Everything here is a small pure function or a bounded incremental
//! structure, computed in core where the response is in hand (the runner's
//! workers, never the UI thread), so any results table can adopt it.
//!
//! - [`ResponseMetrics`]: word and line counts of the response body
//!   ([`count_words`], [`count_lines`]).
//! - [`analysis_body`]: the body every measure here reads — de-chunked and
//!   content-decoded through the R1 decoder (bounded by
//!   [`ANALYSIS_DECODE_CAP`]), the raw body when decoding fails, so a gzip
//!   response gives meaningful counts, similarities and reflections.
//! - [`BaselineRef`] / [`BaselineDiff`]: the `Δ` indicator. Body similarity
//!   is the matcher module's bounded byte-trigram Jaccard ratio (the one
//!   `diff` and calibration use), never a second algorithm.
//! - [`reflection`]: whether the payload itself came back, raw or as
//!   inserted (after the point's encoding).
//! - [`Distribution`] / [`Summary`]: the run's outliers by status, length
//!   and time, recomputed once per batch in O(rows).
//!
//! # The rules
//!
//! **Length noise.** Two lengths are "the same size" when they differ by at
//! most [`length_margin`]`(reference)` = max([`LENGTH_NOISE_MIN`] bytes,
//! reference / [`LENGTH_NOISE_DIV`]) (16 bytes, or 2 %). The `Δ` rule and the
//! outlier rule use this one margin.
//!
//! **`Δ` ([`classify`]).** `=` same status, same length and similarity at
//! least [`SAME_SIMILARITY`]‰; `~` same status, length within the margin and
//! similarity at least [`SLIGHT_SIMILARITY`]‰; `≠` anything else (status
//! changed, no response, length past the margin, similarity below 80 %); `?`
//! the baseline has no response; `·` the baseline row itself.
//!
//! **Outliers ([`Summary::flags`]).** Only with at least [`OUTLIER_MIN_ROWS`]
//! payload rows. *Status:* the row's outcome (status, or "no response") is
//! not the run's modal outcome. *Length:* differs from the modal length by
//! more than the margin **and** from the baseline's length by more than the
//! margin (without a baseline, the first test alone). *Time:* longer than
//! median + max([`TIME_MAD_K`] × MAD, [`TIME_FLOOR_MS`] ms), MAD being the
//! median absolute deviation of the rows that have a time.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use crate::http::decode::{decode_body, DecodeLimits, DecodeStatus};
use crate::http::HttpMessage;
use crate::matcher::util::Trigrams;

/// Smallest length difference that counts as a different size (bytes).
pub const LENGTH_NOISE_MIN: u64 = 16;
/// Relative length noise: `reference / LENGTH_NOISE_DIV` (2 %).
pub const LENGTH_NOISE_DIV: u64 = 50;
/// Similarity (per mille) at or above which a same-length body is `=`.
pub const SAME_SIMILARITY: u16 = 980;
/// Similarity (per mille) at or above which a body is only slightly
/// different (`~`); below it the row is `≠`.
pub const SLIGHT_SIMILARITY: u16 = 800;
/// Most bytes of a response searched for a reflected payload.
pub const REFLECT_SCAN_CAP: usize = 1 << 20;
/// Most distinct payload forms whose baseline count a run remembers.
pub const BASELINE_COUNT_CACHE: usize = 4096;
/// Longest payload form whose baseline count is remembered (longer ones are
/// rare and counted each time).
pub const BASELINE_COUNT_NEEDLE: usize = 256;
/// Response headers left out of the reflection search: framing and clock
/// values that change between any two responses, so a short payload
/// (`8`) is not "reflected" because `Content-Length: 48` became `58`.
pub const VOLATILE_HEADERS: &[&str] = &[
    "content-length",
    "date",
    "expires",
    "last-modified",
    "age",
    "etag",
    "transfer-encoding",
];
/// Most bytes [`analysis_body`] decodes a body to (a longer one is measured
/// on this prefix).
pub const ANALYSIS_DECODE_CAP: u64 = 4 * 1024 * 1024;
/// Fewest payload rows before any row is called an outlier.
pub const OUTLIER_MIN_ROWS: usize = 5;
/// Time outliers: this many median absolute deviations above the median.
pub const TIME_MAD_K: u64 = 5;
/// Time outliers: at least this many milliseconds above the median.
pub const TIME_FLOOR_MS: u64 = 50;

/// The noise margin around a reference length (see the module docs).
pub fn length_margin(reference: u64) -> u64 {
    LENGTH_NOISE_MIN.max(reference / LENGTH_NOISE_DIV)
}

/// True if `a` and `b` are the same size within `reference`'s margin.
fn same_size(a: u64, reference: u64) -> bool {
    a.abs_diff(reference) <= length_margin(reference)
}

/// ASCII whitespace as words are split on: space, tab, LF, VT, FF, CR.
fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// Words in `body`: maximal runs of bytes that are not ASCII whitespace
/// (space, tab, LF, VT, FF, CR). Any other byte, non-UTF-8 included, is part
/// of a word. An empty or all-whitespace body has 0 words.
pub fn count_words(body: &[u8]) -> u64 {
    let mut words = 0u64;
    let mut inside = false;
    for &b in body {
        let space = is_space(b);
        if !space && !inside {
            words += 1;
        }
        inside = !space;
    }
    words
}

/// Lines in `body`: the LF-separated segments. An empty body has 0 lines;
/// otherwise the number of LF bytes, plus one when the body does not end
/// with LF (a trailing LF ends the last line, it does not start one). CR is
/// an ordinary byte, so CRLF counts once.
pub fn count_lines(body: &[u8]) -> u64 {
    let Some(&last) = body.last() else {
        return 0;
    };
    let lf = memchr::memchr_iter(b'\n', body).count() as u64;
    lf + u64::from(last != b'\n')
}

/// The body the analysis reads: de-chunked and content-decoded (R1
/// [`decode_body`], at most [`ANALYSIS_DECODE_CAP`] bytes, a prefix when
/// cut). A body with no framing or coding is borrowed as it is; one whose
/// decoding fails or names a coding HEXE cannot undo falls back to the raw
/// bytes. Bounded CPU work: called on the runner's workers, never the UI.
pub fn analysis_body(response: &HttpMessage) -> Cow<'_, [u8]> {
    let d = response.body_detection();
    if !d.chunked && d.content_encoding.is_empty() {
        return Cow::Borrowed(response.body());
    }
    let decoded = decode_body(
        response,
        &DecodeLimits {
            max_output: ANALYSIS_DECODE_CAP,
        },
    );
    match decoded.status {
        DecodeStatus::Complete | DecodeStatus::Truncated { .. } => Cow::Owned(decoded.bytes),
        DecodeStatus::Unsupported(_) | DecodeStatus::Failed(_) => Cow::Borrowed(response.body()),
    }
}

/// Word and line counts of a response body ([`analysis_body`]: de-chunked
/// and decoded, the raw bytes when that fails).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct ResponseMetrics {
    /// [`count_words`] of the body.
    pub words: u64,
    /// [`count_lines`] of the body.
    pub lines: u64,
}

impl ResponseMetrics {
    /// The metrics of `body`.
    pub fn of_body(body: &[u8]) -> Self {
        Self {
            words: count_words(body),
            lines: count_lines(body),
        }
    }

    /// The metrics of `response`'s [`analysis_body`].
    pub fn of_response(response: &HttpMessage) -> Self {
        Self::of_body(&analysis_body(response))
    }
}

/// How a response compares with the baseline (the `Δ` column).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DiffClass {
    /// The baseline row itself (`·`).
    Baseline,
    /// Same status and length, body (nearly) identical (`=`).
    Same,
    /// Same status, length within noise, body similar (`~`).
    Slight,
    /// Status or size changed, no response, or the body is dissimilar (`≠`).
    Differs,
    /// The baseline got no response, so there is nothing to compare (`?`).
    Unknown,
}

impl DiffClass {
    /// The one-cell glyph.
    pub fn glyph(self) -> &'static str {
        match self {
            Self::Baseline => "·",
            Self::Same => "=",
            Self::Slight => "~",
            Self::Differs => "≠",
            Self::Unknown => "?",
        }
    }

    /// What the glyph means, for a row detail or a legend.
    pub fn meaning(self) -> &'static str {
        match self {
            Self::Baseline => "the baseline",
            Self::Same => "same as the baseline",
            Self::Slight => "slightly different from the baseline",
            Self::Differs => "differs from the baseline",
            Self::Unknown => "no baseline response to compare with",
        }
    }

    /// Distance rank: `Baseline < Same < Slight < Differs < Unknown`.
    fn rank(self) -> u32 {
        match self {
            Self::Baseline => 0,
            Self::Same => 1,
            Self::Slight => 2,
            Self::Differs => 3,
            Self::Unknown => 4,
        }
    }
}

/// The `Δ` rule for a row that has a response, given a baseline that has
/// one (see the module docs).
pub fn classify(
    status_changed: bool,
    length: u64,
    baseline_length: u64,
    similarity: u16,
) -> DiffClass {
    if status_changed || !same_size(length, baseline_length) || similarity < SLIGHT_SIMILARITY {
        DiffClass::Differs
    } else if length == baseline_length && similarity >= SAME_SIMILARITY {
        DiffClass::Same
    } else {
        DiffClass::Slight
    }
}

/// One row's comparison with the baseline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BaselineDiff {
    /// The `Δ` class.
    pub class: DiffClass,
    /// Body similarity to the baseline's, per mille (both had a response).
    pub similarity: Option<u16>,
    /// `|length − baseline length|` in bytes (both had a response).
    pub length_delta: Option<u64>,
    /// The status differs from the baseline's (or one side has none).
    pub status_changed: bool,
}

impl BaselineDiff {
    /// The baseline row's own entry.
    pub fn baseline() -> Self {
        Self {
            class: DiffClass::Baseline,
            similarity: Some(1000),
            length_delta: Some(0),
            status_changed: false,
        }
    }

    /// Nothing to compare with (the baseline got no response).
    pub fn unknown() -> Self {
        Self {
            class: DiffClass::Unknown,
            similarity: None,
            length_delta: None,
            status_changed: false,
        }
    }

    /// True for `~` and `≠` (the "differs from baseline" filter).
    pub fn differs(&self) -> bool {
        matches!(self.class, DiffClass::Slight | DiffClass::Differs)
    }

    /// Sort key: larger is further from the baseline. The class first, then
    /// the dissimilarity, then the length difference.
    pub fn distance(&self) -> (u32, u16, u64) {
        (
            self.class.rank(),
            1000u16.saturating_sub(self.similarity.unwrap_or(0)),
            self.length_delta.unwrap_or(u64::MAX),
        )
    }
}

/// The baseline response as rows are compared with it: status, length, the
/// body's trigram sample and a capped copy of the whole response (for
/// counting reflections), with its per-form occurrence counts computed once
/// per run ([`BaselineRef::reflection`]).
#[derive(Debug, Clone)]
pub struct BaselineRef {
    status: Option<u16>,
    length: u64,
    body: Vec<u8>,
    trigrams: Trigrams,
    response: Vec<u8>,
    counts: Arc<BaselineCounts>,
}

/// How often each payload form occurs in the baseline's reflection
/// haystack, shared by the run's workers: single bytes from a histogram
/// built once, longer forms counted once each and remembered (bounded by
/// [`BASELINE_COUNT_CACHE`] forms of at most [`BASELINE_COUNT_NEEDLE`]
/// bytes), so the reflection check does not rescan the baseline per row.
#[derive(Debug)]
struct BaselineCounts {
    bytes: Box<[usize; 256]>,
    cache: Mutex<HashMap<Vec<u8>, usize>>,
    scans: AtomicUsize,
}

impl BaselineCounts {
    fn of(haystack: &[u8]) -> Self {
        let mut bytes = Box::new([0usize; 256]);
        for &b in haystack {
            if let Some(n) = bytes.get_mut(usize::from(b)) {
                *n += 1;
            }
        }
        Self {
            bytes,
            cache: Mutex::new(HashMap::new()),
            scans: AtomicUsize::new(0),
        }
    }

    /// Occurrences of `needle` in `haystack` (the baseline's).
    fn count(&self, haystack: &[u8], needle: &[u8]) -> usize {
        if let [b] = needle {
            return self.bytes.get(usize::from(*b)).copied().unwrap_or(0);
        }
        let cacheable = needle.len() <= BASELINE_COUNT_NEEDLE;
        if cacheable {
            if let Some(n) = self.cache.lock().ok().and_then(|c| c.get(needle).copied()) {
                return n;
            }
        }
        self.scans.fetch_add(1, Ordering::Relaxed);
        let n = occurrences(haystack, needle, usize::MAX);
        if cacheable {
            if let Ok(mut c) = self.cache.lock() {
                if c.len() < BASELINE_COUNT_CACHE {
                    c.insert(needle.to_vec(), n);
                }
            }
        }
        n
    }
}

impl BaselineRef {
    /// The reference built from the baseline's final response (its
    /// [`analysis_body`]).
    pub fn new(response: &HttpMessage) -> Self {
        let body = analysis_body(response).into_owned();
        let hay = reflection_haystack_with(response, &body);
        Self {
            status: response.status_code(),
            length: response.len() as u64,
            trigrams: Trigrams::of(&body),
            counts: Arc::new(BaselineCounts::of(&hay)),
            response: hay,
            body,
        }
    }

    /// [`reflection`] against this baseline, its counts computed once per
    /// form for the whole run (same answer, no rescan per row).
    pub fn reflection(&self, response: &[u8], payloads: &[(&[u8], &[u8])]) -> Reflection {
        reflection_with(response, payloads, |needle| {
            self.counts.count(&self.response, needle)
        })
    }

    /// Full scans of the baseline the reflection check has made so far
    /// (each distinct multi-byte form at most once while the cache has room).
    pub fn baseline_scans(&self) -> usize {
        self.counts.scans.load(Ordering::Relaxed)
    }

    /// The baseline's response length.
    pub fn length(&self) -> u64 {
        self.length
    }

    /// The baseline's [`reflection_haystack`].
    pub fn response(&self) -> &[u8] {
        &self.response
    }

    /// Body similarity to the baseline's, per mille.
    pub fn similarity(&self, body: &[u8]) -> u16 {
        if body == self.body.as_slice() {
            return 1000;
        }
        let s = self.trigrams.similarity_to(body).clamp(0.0, 1.0);
        // In 0..=1000 by the clamp.
        (s * 1000.0).round() as u16
    }

    /// How `response` (none: the request failed) compares with the baseline
    /// (decodes its body; [`compare_body`](Self::compare_body) when the
    /// caller has it already).
    pub fn compare(&self, response: Option<&HttpMessage>) -> BaselineDiff {
        match response {
            Some(r) => self.compare_body(Some(r), &analysis_body(r)),
            None => self.compare_body(None, &[]),
        }
    }

    /// [`compare`](Self::compare) with `response`'s [`analysis_body`] given.
    pub fn compare_body(&self, response: Option<&HttpMessage>, body: &[u8]) -> BaselineDiff {
        let Some(r) = response else {
            return BaselineDiff {
                class: DiffClass::Differs,
                similarity: None,
                length_delta: None,
                status_changed: true,
            };
        };
        let length = r.len() as u64;
        let similarity = self.similarity(body);
        let status_changed = r.status_code() != self.status;
        BaselineDiff {
            class: classify(status_changed, length, self.length, similarity),
            similarity: Some(similarity),
            length_delta: Some(length.abs_diff(self.length)),
            status_changed,
        }
    }
}

/// Whether a row's payload came back in its response.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Reflection {
    /// The payload as processed (before the point's encoding).
    pub raw: bool,
    /// The payload as inserted (after the point's encoding), when that
    /// differs from the raw form.
    pub encoded: bool,
}

impl Reflection {
    /// Either form came back.
    pub fn any(self) -> bool {
        self.raw || self.encoded
    }
}

/// Occurrences of `needle` in `haystack`, counting no further than `stop`.
fn occurrences(haystack: &[u8], needle: &[u8], stop: usize) -> usize {
    if needle.is_empty() {
        return 0;
    }
    memchr::memmem::find_iter(haystack, needle)
        .take(stop)
        .count()
}

/// What of a response is searched for a reflected payload: the header
/// values except [`VOLATILE_HEADERS`] (one per line), then the body
/// ([`analysis_body`]), at most [`REFLECT_SCAN_CAP`] bytes. The status line
/// is left out.
pub fn reflection_haystack(response: &HttpMessage) -> Vec<u8> {
    reflection_haystack_with(response, &analysis_body(response))
}

/// [`reflection_haystack`] with the body given (the caller decoded it).
pub fn reflection_haystack_with(response: &HttpMessage, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for h in response.headers() {
        let name = response.span_bytes(h.name);
        if VOLATILE_HEADERS
            .iter()
            .any(|v| v.as_bytes().eq_ignore_ascii_case(name))
        {
            continue;
        }
        out.extend_from_slice(response.span_bytes(h.value));
        out.push(b'\n');
        if out.len() >= REFLECT_SCAN_CAP {
            break;
        }
    }
    let room = REFLECT_SCAN_CAP.saturating_sub(out.len());
    out.extend_from_slice(body.get(..body.len().min(room)).unwrap_or_default());
    out.truncate(REFLECT_SCAN_CAP);
    out
}

/// Whether any of `payloads` (each `(raw, inserted)`) is reflected in
/// `response` (a [`reflection_haystack`]; longer input is cut at
/// [`REFLECT_SCAN_CAP`]). A form counts as reflected when it occurs there
/// **more often than in the baseline's** haystack, so a one-byte payload
/// that the page always contains is not a reflection; without a baseline,
/// any occurrence counts. Empty forms never match.
pub fn reflection(
    response: &[u8],
    payloads: &[(&[u8], &[u8])],
    baseline: Option<&[u8]>,
) -> Reflection {
    reflection_with(response, payloads, |needle| {
        baseline.map_or(0, |b| occurrences(b, needle, usize::MAX))
    })
}

/// [`reflection`] with the baseline's count of a form given by `before`,
/// asked only for forms the response contains at all.
fn reflection_with(
    response: &[u8],
    payloads: &[(&[u8], &[u8])],
    before: impl Fn(&[u8]) -> usize,
) -> Reflection {
    let hay = response
        .get(..response.len().min(REFLECT_SCAN_CAP))
        .unwrap_or_default();
    let found = |needle: &[u8]| -> bool {
        // Absent from the response: not reflected, whatever the baseline.
        if occurrences(hay, needle, 1) == 0 {
            return false;
        }
        let before = before(needle);
        occurrences(hay, needle, before.saturating_add(1)) > before
    };
    let mut out = Reflection::default();
    for (raw, inserted) in payloads {
        out.raw |= !out.raw && found(raw);
        if raw != inserted {
            out.encoded |= !out.encoded && found(inserted);
        }
        if out.raw && out.encoded {
            break;
        }
    }
    out
}

/// Which ways a row deviates from the run (a small bit set).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct OutlierFlags(u8);

impl OutlierFlags {
    /// Not the modal status (or outcome).
    pub const STATUS: Self = Self(1);
    /// Off the modal length and the baseline's.
    pub const LENGTH: Self = Self(2);
    /// Slower than median + k·MAD.
    pub const TIME: Self = Self(4);

    /// No flag set.
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Whether every flag of `other` is set.
    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0 && other.0 != 0
    }

    fn with(self, other: Self, on: bool) -> Self {
        if on {
            Self(self.0 | other.0)
        } else {
            self
        }
    }

    /// `status length time` (the set flags' names).
    pub fn label(self) -> String {
        let mut parts = Vec::new();
        for (f, name) in [
            (Self::STATUS, "status"),
            (Self::LENGTH, "length"),
            (Self::TIME, "time"),
        ] {
            if self.contains(f) {
                parts.push(name);
            }
        }
        parts.join(" ")
    }
}

/// What the outlier rule reads of a row.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Sample {
    /// The response status; `None` when the request got no response.
    pub outcome: Option<u16>,
    /// The response length.
    pub length: Option<u64>,
    /// The time of a successful exchange, in ms.
    pub time_ms: Option<u64>,
}

/// A run's distribution, updated one row at a time: O(1) per row for the
/// modes, the times kept for an O(rows) median when [`Distribution::summary`]
/// is asked (once per batch of results, not per row or per frame).
#[derive(Debug, Clone, Default)]
pub struct Distribution {
    rows: usize,
    outcomes: HashMap<Option<u16>, u32>,
    modal_outcome: Option<(Option<u16>, u32)>,
    lengths: HashMap<u64, u32>,
    modal_length: Option<(u64, u32)>,
    times: Vec<u64>,
    cached: Option<Summary>,
}

/// Bumps `key`'s count and the running mode (ties keep the earlier mode).
fn bump<K: std::hash::Hash + Eq + Copy>(
    counts: &mut HashMap<K, u32>,
    mode: &mut Option<(K, u32)>,
    key: K,
) {
    let c = counts.entry(key).or_insert(0);
    *c = c.saturating_add(1);
    if mode.is_none_or(|(_, best)| *c > best) {
        *mode = Some((key, *c));
    } else if let Some((k, best)) = mode.as_mut() {
        if *k == key {
            *best = *c;
        }
    }
}

/// The median of `v` (the lower middle for an even count); `v` is reordered.
fn median(v: &mut [u64]) -> Option<u64> {
    if v.is_empty() {
        return None;
    }
    let mid = (v.len() - 1) / 2;
    let (_, m, _) = v.select_nth_unstable(mid);
    Some(*m)
}

impl Distribution {
    /// An empty distribution.
    pub fn new() -> Self {
        Self::default()
    }

    /// Forgets every row.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Payload rows counted.
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// Counts one payload row (never the baseline).
    pub fn push(&mut self, s: &Sample) {
        self.rows += 1;
        bump(&mut self.outcomes, &mut self.modal_outcome, s.outcome);
        if let Some(len) = s.length {
            bump(&mut self.lengths, &mut self.modal_length, len);
        }
        if let Some(t) = s.time_ms {
            self.times.push(t);
        }
        self.cached = None;
    }

    /// The summary the rule reads, recomputed only after a push (O(rows)).
    pub fn summary(&mut self, baseline_length: Option<u64>) -> Summary {
        if let Some(s) = self.cached.filter(|s| s.baseline_length == baseline_length) {
            return s;
        }
        let mut scratch = self.times.clone();
        let time_median = median(&mut scratch);
        let time_mad = time_median.and_then(|m| {
            for t in &mut scratch {
                *t = t.abs_diff(m);
            }
            median(&mut scratch)
        });
        let s = Summary {
            rows: self.rows,
            modal_outcome: self.modal_outcome.map(|(k, _)| k),
            modal_length: self.modal_length.map(|(k, _)| k),
            baseline_length,
            time_median,
            time_mad,
        };
        self.cached = Some(s);
        s
    }
}

/// The run's shape as the outlier rule reads it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Summary {
    /// Payload rows counted.
    pub rows: usize,
    /// The most common outcome (`Some(None)`: most requests failed).
    pub modal_outcome: Option<Option<u16>>,
    /// The most common response length.
    pub modal_length: Option<u64>,
    /// The baseline's response length, if it got one.
    pub baseline_length: Option<u64>,
    /// The median time of rows with a time.
    pub time_median: Option<u64>,
    /// Their median absolute deviation from it.
    pub time_mad: Option<u64>,
}

impl Summary {
    /// Times above this are outliers (`median + max(k·MAD, floor)`).
    pub fn time_limit(&self) -> Option<u64> {
        let m = self.time_median?;
        let spread = self
            .time_mad
            .unwrap_or(0)
            .saturating_mul(TIME_MAD_K)
            .max(TIME_FLOOR_MS);
        Some(m.saturating_add(spread))
    }

    /// How row `s` deviates from the run (none below [`OUTLIER_MIN_ROWS`]).
    pub fn flags(&self, s: &Sample) -> OutlierFlags {
        if self.rows < OUTLIER_MIN_ROWS {
            return OutlierFlags::default();
        }
        let status = self.modal_outcome.is_some_and(|m| m != s.outcome);
        let length = match (s.length, self.modal_length) {
            (Some(len), Some(modal)) => {
                !same_size(len, modal) && self.baseline_length.is_none_or(|b| !same_size(len, b))
            }
            _ => false,
        };
        let time = match (s.time_ms, self.time_limit()) {
            (Some(t), Some(limit)) => t > limit,
            _ => false,
        };
        OutlierFlags::default()
            .with(OutlierFlags::STATUS, status)
            .with(OutlierFlags::LENGTH, length)
            .with(OutlierFlags::TIME, time)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_runs_of_non_whitespace_bytes() {
        assert_eq!(count_words(b""), 0);
        assert_eq!(count_words(b"  \r\n\t "), 0);
        assert_eq!(count_words(b"one"), 1);
        assert_eq!(count_words(b" one  two\tthree\r\nfour "), 4);
        assert_eq!(count_words(b"<p>hi</p>"), 1, "markup is not a separator");
        assert_eq!(
            count_words(&[0xff, 0x00, b' ', 0x80]),
            2,
            "any other byte is a word byte"
        );
        assert_eq!(count_words(b"a\x0bb\x0cc"), 3, "VT and FF separate");
    }

    #[test]
    fn lines_are_lf_segments_and_a_trailing_lf_ends_one() {
        assert_eq!(count_lines(b""), 0);
        assert_eq!(count_lines(b"x"), 1);
        assert_eq!(count_lines(b"x\n"), 1);
        assert_eq!(count_lines(b"x\ny"), 2);
        assert_eq!(count_lines(b"x\r\ny\r\n"), 2, "CRLF counts once");
        assert_eq!(count_lines(b"\n"), 1);
        assert_eq!(count_lines(b"\n\n"), 2);
        assert_eq!(count_lines(b"a\rb"), 1, "a lone CR is an ordinary byte");
    }

    fn resp(status: u16, body: &str) -> HttpMessage {
        HttpMessage::response(
            format!(
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .into_bytes(),
        )
    }

    fn gzip(body: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(body).unwrap();
        e.finish().unwrap()
    }

    fn gzipped(body: &str) -> HttpMessage {
        let z = gzip(body.as_bytes());
        let mut raw = format!(
            "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n",
            z.len()
        )
        .into_bytes();
        raw.extend_from_slice(&z);
        HttpMessage::response(raw)
    }

    /// QC4 (from the QC3 report): W/L, the similarity and the reflection
    /// read the decoded body — a gzip page counts its words, not the
    /// compressed bytes'; a chunked one loses its framing; a corrupt stream
    /// falls back to the raw bytes.
    #[test]
    fn the_analysis_reads_the_decoded_body() {
        let page = "one two three\nfour five\nsix <b>marker</b>\n";
        let g = gzipped(page);
        assert_eq!(&*analysis_body(&g), page.as_bytes());
        assert_eq!(
            ResponseMetrics::of_response(&g),
            ResponseMetrics { words: 7, lines: 3 }
        );
        let chunked = HttpMessage::response(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\na b \r\n3\r\nc\nd\r\n0\r\n\r\n"
                .to_vec(),
        );
        assert_eq!(&*analysis_body(&chunked), b"a b c\nd");
        assert_eq!(ResponseMetrics::of_response(&chunked).words, 4);
        // A plain body is borrowed as it is.
        let plain = resp(200, "x y");
        assert!(matches!(analysis_body(&plain), Cow::Borrowed(b"x y")));
        // Corrupt gzip: the raw bytes.
        let bad = HttpMessage::response(
            b"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: 7\r\n\r\nnot gz!"
                .to_vec(),
        );
        assert_eq!(&*analysis_body(&bad), b"not gz!");
        // The baseline compares decoded bodies, and a reflected marker in a
        // compressed page is found.
        let base = BaselineRef::new(&g);
        assert_eq!(base.similarity(page.as_bytes()), 1000);
        let echoed = gzipped("one two three\nfour five\nsix <b>marker</b>\nZZQX\n");
        assert!(base.compare(Some(&echoed)).similarity.unwrap() > SLIGHT_SIMILARITY);
        let hay = reflection_haystack(&echoed);
        assert!(reflection(&hay, &[(b"ZZQX", b"ZZQX")], Some(base.response())).raw);
    }

    #[test]
    fn classify_follows_the_documented_rule() {
        // Same status, same length, identical body.
        assert_eq!(classify(false, 100, 100, 1000), DiffClass::Same);
        assert_eq!(classify(false, 100, 100, SAME_SIMILARITY), DiffClass::Same);
        // Same length but a few bytes changed: slight.
        assert_eq!(
            classify(false, 100, 100, SAME_SIMILARITY - 1),
            DiffClass::Slight
        );
        // Within the 16-byte margin.
        assert_eq!(classify(false, 116, 100, 990), DiffClass::Slight);
        assert_eq!(classify(false, 117, 100, 990), DiffClass::Differs);
        // 2 % of a large page.
        assert_eq!(classify(false, 10_200, 10_000, 990), DiffClass::Slight);
        assert_eq!(classify(false, 10_201, 10_000, 990), DiffClass::Differs);
        // Dissimilar body, or a status change.
        assert_eq!(
            classify(false, 100, 100, SLIGHT_SIMILARITY - 1),
            DiffClass::Differs
        );
        assert_eq!(classify(true, 100, 100, 1000), DiffClass::Differs);
    }

    #[test]
    fn baseline_compare_uses_status_length_and_similarity() {
        let page = "<html><body>Welcome back, guest. Your cart is empty.</body></html>";
        let base = BaselineRef::new(&resp(200, page));
        assert_eq!(base.compare(Some(&resp(200, page))).class, DiffClass::Same);
        let tweaked = page.replace("guest", "gu%st");
        let d = base.compare(Some(&resp(200, &tweaked)));
        assert_eq!(d.class, DiffClass::Slight, "{d:?}");
        assert_eq!(
            base.compare(Some(&resp(500, page))).class,
            DiffClass::Differs
        );
        let other = "x".repeat(page.len());
        assert_eq!(
            base.compare(Some(&resp(200, &other))).class,
            DiffClass::Differs
        );
        let none = base.compare(None);
        assert_eq!(none.class, DiffClass::Differs);
        assert!(none.status_changed);
        // Distance orders = < ~ < ≠ < ?.
        let same = base.compare(Some(&resp(200, page)));
        assert!(same.distance() < d.distance());
        assert!(d.distance() < none.distance());
        assert!(none.distance() < BaselineDiff::unknown().distance());
        assert!(BaselineDiff::baseline().distance() < same.distance());
        assert!(d.differs() && none.differs() && !same.differs());
        assert!(!BaselineDiff::unknown().differs());
    }

    #[test]
    fn similarity_is_the_matcher_ratio() {
        let a = b"the quick brown fox jumps over the lazy dog";
        let b = b"the quick brown cat jumps over the lazy dog";
        let base = BaselineRef::new(&HttpMessage::response(
            [b"HTTP/1.1 200 OK\r\n\r\n".as_slice(), a].concat(),
        ));
        let expect = crate::matcher::util::body_similarity(a, b);
        assert_eq!(base.similarity(b), (expect * 1000.0).round() as u16);
        assert_eq!(base.similarity(a), 1000);
    }

    #[test]
    fn reflection_counts_against_the_baseline() {
        let base = b"HTTP/1.1 200 OK\r\n\r\nhello a world";
        // `a` is on every page: one more occurrence is a reflection.
        let same = b"HTTP/1.1 200 OK\r\n\r\nhello a world";
        let more = b"HTTP/1.1 200 OK\r\n\r\nhello a world a";
        assert!(!reflection(same, &[(b"a", b"a")], Some(base)).any());
        assert!(reflection(more, &[(b"a", b"a")], Some(base)).raw);
        // Without a baseline any occurrence counts.
        assert!(reflection(same, &[(b"a", b"a")], None).raw);
        // The inserted form is checked when it differs.
        let enc = b"HTTP/1.1 200 OK\r\n\r\nyou sent %3Cx%3E";
        let r = reflection(enc, &[(b"<x>", b"%3Cx%3E")], Some(base));
        assert_eq!(
            r,
            Reflection {
                raw: false,
                encoded: true
            }
        );
        let raw = b"HTTP/1.1 200 OK\r\n\r\nyou sent <x>";
        let r = reflection(raw, &[(b"<x>", b"%3Cx%3E")], Some(base));
        assert_eq!(
            r,
            Reflection {
                raw: true,
                encoded: false
            }
        );
        // Empty payloads never match; huge responses are capped.
        assert!(!reflection(raw, &[(b"", b"")], None).any());
        let mut big = vec![b'z'; REFLECT_SCAN_CAP];
        big.extend_from_slice(b"needle");
        assert!(!reflection(&big, &[(b"needle", b"needle")], None).any());
    }

    /// QA-2416: the baseline's counts are computed once per run — single
    /// bytes from a histogram, longer forms once each — with the same
    /// answers as the per-row count, so 256 one-byte rows against a large
    /// baseline stay O(rows).
    #[test]
    fn baseline_counts_are_computed_once_per_form() {
        let mut page = "x".repeat(200_000);
        page.push_str("<p>a %41 %41 b</p>");
        let base = BaselineRef::new(&resp(200, &page));
        let mut rows = Vec::new();
        for b in 0..=255u8 {
            let raw = [b];
            let enc = format!("%{b:02X}").into_bytes();
            let body = format!("{page}{}", String::from_utf8_lossy(&enc));
            rows.push((raw, enc, reflection_haystack(&resp(200, &body))));
        }
        for _ in 0..3 {
            for (raw, enc, hay) in &rows {
                let forms: [(&[u8], &[u8]); 1] = [(raw, enc)];
                let cached = base.reflection(hay, &forms);
                let plain = reflection(hay, &forms, Some(base.response()));
                assert_eq!(cached, plain, "{raw:?}");
            }
        }
        // `%41` is in the baseline twice and the row once more: reflected.
        let (_, _, hay41) = &rows[0x41];
        assert!(base.reflection(hay41, &[(b"A", b"%41")]).encoded);
        // One full scan per distinct 3-byte form that the rows contain, no
        // matter how many rows or passes; none for the 1-byte forms.
        assert!(base.baseline_scans() <= 256, "{}", base.baseline_scans());
        let before = base.baseline_scans();
        for (raw, enc, hay) in &rows {
            base.reflection(hay, &[(raw, enc)]);
        }
        assert_eq!(base.baseline_scans(), before, "cached");
        // A form the row lacks never reads the baseline.
        let fresh = BaselineRef::new(&resp(200, &page));
        fresh.reflection(b"nothing here", &[(b"zz", b"qq")]);
        assert_eq!(fresh.baseline_scans(), 0);
    }

    #[test]
    fn the_haystack_leaves_out_volatile_headers_and_the_status_line() {
        let r = HttpMessage::response(
            b"HTTP/1.1 200 OK\r\nContent-Length: 48\r\nDate: Mon, 8 Jan\r\nLocation: /x?q=7\r\n\r\nbody"
                .to_vec(),
        );
        let hay = reflection_haystack(&r);
        assert_eq!(hay, b"/x?q=7\nbody");
        assert!(!reflection(&hay, &[(b"48", b"48")], None).any());
        assert!(!reflection(&hay, &[(b"200", b"200")], None).any());
        assert!(
            reflection(&hay, &[(b"7", b"7")], None).raw,
            "Location counts"
        );
    }

    fn sample(status: u16, length: u64, time: u64) -> Sample {
        Sample {
            outcome: Some(status),
            length: Some(length),
            time_ms: Some(time),
        }
    }

    fn summary_of(rows: &[Sample], baseline: Option<u64>) -> Summary {
        let mut d = Distribution::new();
        for r in rows {
            d.push(r);
        }
        d.summary(baseline)
    }

    #[test]
    fn identical_rows_have_no_outliers() {
        let rows = vec![sample(200, 500, 10); 50];
        let s = summary_of(&rows, Some(500));
        assert!(rows.iter().all(|r| s.flags(r).is_empty()));
        // Small jitter in time stays under the 50 ms floor.
        assert!(s.flags(&sample(200, 500, 59)).is_empty());
        assert!(s.flags(&sample(200, 500, 61)).contains(OutlierFlags::TIME));
    }

    #[test]
    fn tiny_runs_have_no_outliers() {
        let rows = [
            sample(200, 10, 1),
            sample(500, 9_000, 9_000),
            sample(200, 10, 1),
            sample(200, 10, 1),
        ];
        let s = summary_of(&rows, None);
        assert!(rows.iter().all(|r| s.flags(r).is_empty()));
    }

    #[test]
    fn status_length_and_time_deviations_are_flagged() {
        let mut rows = vec![sample(200, 1_000, 20); 20];
        rows.push(sample(500, 1_000, 20));
        rows.push(sample(200, 1_400, 20));
        rows.push(sample(200, 1_005, 20));
        rows.push(sample(200, 1_000, 900));
        let s = summary_of(&rows, Some(1_000));
        assert_eq!(s.flags(&rows[20]), OutlierFlags::STATUS);
        assert_eq!(s.flags(&rows[21]), OutlierFlags::LENGTH);
        assert!(s.flags(&rows[22]).is_empty(), "within the length margin");
        assert_eq!(s.flags(&rows[23]), OutlierFlags::TIME);
        assert_eq!(s.flags(&rows[23]).label(), "time");
    }

    #[test]
    fn a_length_near_the_baseline_is_not_an_outlier() {
        // Most rows are an error page; the baseline-sized ones are the
        // interesting minority but still "normal" relative to the baseline.
        let mut rows = vec![sample(200, 200, 5); 20];
        rows.push(sample(200, 5_000, 5));
        let s = summary_of(&rows, Some(5_000));
        assert!(s.flags(&rows[20]).is_empty());
        let s = summary_of(&rows, None);
        assert_eq!(s.flags(&rows[20]), OutlierFlags::LENGTH);
    }

    #[test]
    fn two_clusters_flag_the_minority() {
        let mut rows = vec![sample(200, 100, 5); 30];
        rows.extend(vec![sample(404, 40, 5); 10]);
        let s = summary_of(&rows, None);
        assert_eq!(s.modal_outcome, Some(Some(200)));
        let f = s.flags(&rows[35]);
        assert!(f.contains(OutlierFlags::STATUS) && f.contains(OutlierFlags::LENGTH));
        assert!(s.flags(&rows[0]).is_empty());
    }

    #[test]
    fn errors_and_timeouts_are_outcomes() {
        let mut rows = vec![sample(200, 100, 5); 10];
        let failed = Sample {
            outcome: None,
            length: None,
            time_ms: None,
        };
        rows.push(failed);
        let s = summary_of(&rows, None);
        assert_eq!(s.flags(&failed), OutlierFlags::STATUS);
        // A run where most requests fail: the answering ones stand out.
        let mut rows = vec![failed; 10];
        rows.push(sample(200, 100, 5));
        let s = summary_of(&rows, None);
        assert_eq!(s.modal_outcome, Some(None));
        assert!(s.flags(&rows[10]).contains(OutlierFlags::STATUS));
        assert!(s.flags(&failed).is_empty());
    }

    #[test]
    fn summary_is_cached_until_the_next_push() {
        let mut d = Distribution::new();
        for t in [10, 20, 30, 40, 50] {
            d.push(&sample(200, 1, t));
        }
        let s = d.summary(None);
        assert_eq!((s.time_median, s.time_mad), (Some(30), Some(10)));
        assert_eq!(s.time_limit(), Some(80));
        assert_eq!(d.summary(None), s);
        d.push(&sample(200, 1, 1_000));
        assert_eq!(d.summary(None).rows, 6);
    }

    #[test]
    fn a_hundred_thousand_rows_summarise_quickly() {
        let mut d = Distribution::new();
        let start = std::time::Instant::now();
        // 100 batches of 1,000: one summary and one pass over every row per
        // batch, as the results table does.
        let mut rows = Vec::with_capacity(100_000);
        for batch in 0..100u64 {
            for i in 0..1_000u64 {
                let n = batch * 1_000 + i;
                let s = sample(
                    if n % 97 == 0 { 500 } else { 200 },
                    1_000 + n % 7,
                    10 + n % 13,
                );
                d.push(&s);
                rows.push(s);
            }
            let s = d.summary(Some(1_000));
            let outliers = rows.iter().filter(|r| !s.flags(r).is_empty()).count();
            assert!(outliers > 0);
        }
        assert!(
            start.elapsed() < std::time::Duration::from_secs(20),
            "took {:?}",
            start.elapsed()
        );
    }
}
