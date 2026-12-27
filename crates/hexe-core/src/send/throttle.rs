//! Send pacing (RT1): a base inter-request delay plus optional random jitter,
//! shared by Ritual's attack runner ([`Attack`](crate::ritual::Attack), F4) and
//! the Scanner ([`ScanRunner`](crate::scanner::ScanRunner) through the
//! [`SendEngine`](super::SendEngine)) so both space their requests from **one**
//! mechanism, never two (CLAUDE.md rule 12).
//!
//! - [`Throttle`] is the config: `base_ms` and `jitter_ms`. The interval
//!   between the starts of two consecutive requests is
//!   `base + uniform(−jitter, +jitter)`, clamped to the range
//!   `base.saturating_sub(jitter) ..= base + jitter` so it is never negative,
//!   and each field is capped at [`MAX_PACE_MS`]. `jitter == 0` is a fixed
//!   `base` delay; `base == 0 && jitter == 0` is off (no wait at all). It is
//!   stored in whole milliseconds so it serialises with a scan task and renders
//!   in a form without rounding.
//! - [`Pace`] is the gate: it spaces request *starts* across **every** sender
//!   of one run by keeping a single "next allowed start" instant behind an
//!   async mutex. Ritual's workers share one `Pace` (so the effective rate is
//!   `≈ 1 / interval` whatever the concurrency), and the scanner's sequential
//!   sends share one too. The wait is async and cancel-aware: an abort
//!   interrupts a pending delay at once rather than running it out.

use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

/// The largest `base_ms` or `jitter_ms` accepted; a bigger value is clamped
/// to it. A pace control spaces requests, it is not a scheduler: ten minutes
/// between requests is already far past any throttling use.
pub const MAX_PACE_MS: u64 = 10 * 60 * 1000;

/// Inter-request pacing: a base delay with optional symmetric jitter (RT1,
/// user decision 2026-12-26). See the module docs for the exact interval rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Throttle {
    /// The base delay between request starts, in milliseconds.
    #[serde(default)]
    base_ms: u64,
    /// The symmetric jitter, in milliseconds; `0` is a fixed `base` delay.
    #[serde(default)]
    jitter_ms: u64,
}

impl Throttle {
    /// No pacing: requests go as fast as concurrency allows.
    pub const fn off() -> Self {
        Self {
            base_ms: 0,
            jitter_ms: 0,
        }
    }

    /// A pace of `base_ms` ± `jitter_ms` between request starts; each value is
    /// clamped to [`MAX_PACE_MS`].
    pub fn new(base_ms: u64, jitter_ms: u64) -> Self {
        Self {
            base_ms: base_ms.min(MAX_PACE_MS),
            jitter_ms: jitter_ms.min(MAX_PACE_MS),
        }
    }

    /// The base delay, in milliseconds.
    pub const fn base_ms(&self) -> u64 {
        self.base_ms
    }

    /// The jitter, in milliseconds (`0` is a fixed delay).
    pub const fn jitter_ms(&self) -> u64 {
        self.jitter_ms
    }

    /// The base delay as a [`Duration`].
    pub const fn base(&self) -> Duration {
        Duration::from_millis(self.base_ms)
    }

    /// The jitter as a [`Duration`].
    pub const fn jitter(&self) -> Duration {
        Duration::from_millis(self.jitter_ms)
    }

    /// Whether any waiting happens at all (`base` or `jitter` is non-zero).
    pub const fn is_on(&self) -> bool {
        self.base_ms != 0 || self.jitter_ms != 0
    }

    /// The smallest and largest interval this throttle can pick, in
    /// milliseconds: `[base − jitter (clamped at 0), base + jitter]`.
    pub const fn bounds_ms(&self) -> (u64, u64) {
        (
            self.base_ms.saturating_sub(self.jitter_ms),
            self.base_ms.saturating_add(self.jitter_ms),
        )
    }

    /// One interval, `base + uniform(−jitter, +jitter)` clamped to
    /// [`bounds_ms`](Self::bounds_ms), drawn from `rng` (a splitmix64 state).
    /// Pure given `rng`, so a schedule is deterministic from a fixed seed.
    fn interval(&self, rng: &mut u64) -> Duration {
        let (lo, hi) = self.bounds_ms();
        let span = hi - lo; // bounds_ms keeps hi >= lo.
        let off = if span == 0 {
            0
        } else {
            splitmix64(rng) % (span + 1)
        };
        Duration::from_millis(lo + off)
    }
}

/// The gate that spaces request *starts* by a [`Throttle`], shared across all
/// the senders of one run. `wait` returns `false` when the run was cancelled
/// while it waited (so the caller stops instead of sending).
#[derive(Debug)]
pub struct Pace {
    throttle: Throttle,
    /// The jitter PRNG state. A plain mutex: a `pick` is a handful of integer
    /// ops and never held across an await.
    rng: Mutex<u64>,
    /// The next instant a request may start. Behind an async mutex so workers
    /// take their turn in order; a worker holds it only across its own sleep.
    next: tokio::sync::Mutex<Option<Instant>>,
}

impl Pace {
    /// A gate for `throttle`, its jitter seeded from the wall clock.
    pub fn new(throttle: Throttle) -> Self {
        Self::seeded(throttle, seed_now())
    }

    /// A gate with a fixed jitter seed, so a test gets a deterministic
    /// sequence of intervals without touching the wall clock.
    pub fn seeded(throttle: Throttle, seed: u64) -> Self {
        Self {
            throttle,
            rng: Mutex::new(seed),
            next: tokio::sync::Mutex::new(None),
        }
    }

    /// The throttle this gate enforces.
    pub const fn throttle(&self) -> Throttle {
        self.throttle
    }

    /// Whether this gate ever waits.
    pub const fn is_on(&self) -> bool {
        self.throttle.is_on()
    }

    /// One interval from the throttle (test seam; also used by [`wait`](Self::wait)).
    fn pick(&self) -> Duration {
        let mut rng = self.rng.lock().unwrap_or_else(|e| e.into_inner());
        self.throttle.interval(&mut rng)
    }

    /// Waits until this sender may start its next request, then reserves the
    /// following slot. Returns `false` if `cancel` fired while it waited (the
    /// run is stopping): the caller must not send.
    ///
    /// Off throttles never wait. The reservation is `now + interval` taken
    /// **after** the wait, so a slow send does not let the next request fire
    /// early and the spacing holds whatever the worker count.
    pub async fn wait(&self, cancel: &CancellationToken) -> bool {
        if !self.throttle.is_on() {
            return !cancel.is_cancelled();
        }
        let mut next = self.next.lock().await;
        if let Some(at) = *next {
            if at > Instant::now() {
                tokio::select! {
                    _ = cancel.cancelled() => return false,
                    _ = tokio::time::sleep_until(at) => {}
                }
            }
        }
        let now = Instant::now();
        let wait = self.pick();
        // `checked_add` so an absurd interval saturates instead of panicking.
        *next = Some(now.checked_add(wait).unwrap_or(now));
        !cancel.is_cancelled()
    }
}

/// A splitmix64 step over `state` — a tiny, fast PRNG for jitter (no crypto
/// strength needed: an attacker never sees these intervals directly, and the
/// point is only that the spacing is not a clean fingerprint).
fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// A jitter seed from the wall clock; a fixed fallback if the clock is before
/// the epoch (truncation is fine — only the low bits seed the PRNG).
fn seed_now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0x9E37_79B9_7F4A_7C15, |d| d.as_nanos() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_is_the_default_and_never_waits() {
        let t = Throttle::default();
        assert_eq!(t, Throttle::off());
        assert!(!t.is_on());
        assert_eq!(t.base_ms(), 0);
        assert_eq!(t.jitter_ms(), 0);
    }

    #[test]
    fn fields_are_clamped_to_the_maximum() {
        let t = Throttle::new(u64::MAX, u64::MAX);
        assert_eq!(t.base_ms(), MAX_PACE_MS);
        assert_eq!(t.jitter_ms(), MAX_PACE_MS);
    }

    #[test]
    fn zero_jitter_is_exactly_the_base() {
        let t = Throttle::new(250, 0);
        assert!(t.is_on());
        let mut rng = 1;
        for _ in 0..1000 {
            assert_eq!(t.interval(&mut rng), Duration::from_millis(250));
        }
    }

    #[test]
    fn jitter_stays_within_base_plus_or_minus_jitter() {
        let t = Throttle::new(100, 30);
        assert_eq!(t.bounds_ms(), (70, 130));
        let mut rng = 0xDEAD_BEEF;
        let (mut lo, mut hi) = (u64::MAX, 0);
        for _ in 0..10_000 {
            let ms = t.interval(&mut rng).as_millis() as u64;
            assert!((70..=130).contains(&ms), "interval {ms} ms out of [70,130]");
            lo = lo.min(ms);
            hi = hi.max(ms);
        }
        // The draw covers the whole range over many samples.
        assert_eq!(lo, 70);
        assert_eq!(hi, 130);
    }

    #[test]
    fn jitter_wider_than_base_clamps_the_low_end_at_zero() {
        let t = Throttle::new(50, 200);
        assert_eq!(t.bounds_ms(), (0, 250));
        let mut rng = 7;
        for _ in 0..10_000 {
            let ms = t.interval(&mut rng).as_millis() as u64;
            assert!(ms <= 250, "interval {ms} ms must stay >= 0 and <= 250");
        }
    }

    #[test]
    fn a_fixed_seed_gives_a_deterministic_schedule() {
        let t = Throttle::new(100, 40);
        let a = Pace::seeded(t, 42);
        let b = Pace::seeded(t, 42);
        for _ in 0..100 {
            assert_eq!(a.pick(), b.pick());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn wait_spaces_starts_by_the_interval() {
        // Paused time: the test drives the clock, so the assertions are exact
        // and never load-flaky.
        let pace = Pace::seeded(Throttle::new(100, 0), 1);
        let cancel = CancellationToken::new();
        let start = Instant::now();
        // The first wait returns at once (no reservation yet) and books t+100.
        assert!(pace.wait(&cancel).await);
        assert_eq!(Instant::now().duration_since(start), Duration::ZERO);
        // The second must wait the full 100 ms.
        let waited = tokio::spawn({
            let pace = std::sync::Arc::new(pace);
            let c = cancel.clone();
            let p = pace.clone();
            async move { p.wait(&c).await }
        });
        tokio::time::advance(Duration::from_millis(100)).await;
        assert!(waited.await.unwrap());
    }

    #[tokio::test(start_paused = true)]
    async fn cancel_interrupts_a_pending_wait() {
        let pace = std::sync::Arc::new(Pace::seeded(Throttle::new(5_000, 0), 1));
        let cancel = CancellationToken::new();
        // Book the next slot 5 s out.
        assert!(pace.wait(&cancel).await);
        let handle = tokio::spawn({
            let p = pace.clone();
            let c = cancel.clone();
            async move { p.wait(&c).await }
        });
        // Cancel long before the 5 s delay would elapse.
        tokio::time::advance(Duration::from_millis(10)).await;
        cancel.cancel();
        // The pending wait ends at once with `false`, not after 5 s.
        assert!(!handle.await.unwrap());
    }

    #[tokio::test]
    async fn an_off_throttle_waits_for_nothing_but_still_reports_cancel() {
        let pace = Pace::new(Throttle::off());
        let cancel = CancellationToken::new();
        assert!(pace.wait(&cancel).await);
        cancel.cancel();
        assert!(!pace.wait(&cancel).await);
    }

    #[tokio::test(start_paused = true)]
    async fn concurrent_waiters_are_each_spaced_by_the_interval() {
        // Four "workers" sharing one gate: the k-th admitted send happens at
        // t + k * interval, so the effective rate is 1/interval whatever the
        // worker count (the concurrency interaction RT1 promises).
        let pace = std::sync::Arc::new(Pace::seeded(Throttle::new(100, 0), 1));
        let cancel = CancellationToken::new();
        let start = Instant::now();
        let mut handles = Vec::new();
        for _ in 0..4 {
            let p = pace.clone();
            let c = cancel.clone();
            handles.push(tokio::spawn(async move {
                let ok = p.wait(&c).await;
                (ok, Instant::now())
            }));
        }
        // No manual `advance`: awaiting the handles lets the paused clock
        // auto-advance to each worker's reservation in turn. (A premature
        // advance would jump the clock before any worker had booked a slot, so
        // all four would admit at once — the very thing the gate must prevent.)
        let mut times: Vec<Duration> = Vec::new();
        for h in handles {
            let (ok, at) = h.await.unwrap();
            assert!(ok);
            times.push(at.duration_since(start));
        }
        times.sort();
        assert_eq!(times[0], Duration::from_millis(0));
        assert_eq!(times[1], Duration::from_millis(100));
        assert_eq!(times[2], Duration::from_millis(200));
        assert_eq!(times[3], Duration::from_millis(300));
    }

    #[tokio::test]
    async fn absurd_interval_does_not_overflow_the_clock() {
        let cancel = CancellationToken::new();
        let pace = Pace::new(Throttle::new(MAX_PACE_MS, MAX_PACE_MS));
        assert!(pace.wait(&cancel).await);
        // The reservation is finite (fields are clamped), so this returns.
        assert!(pace.pick() <= Duration::from_millis(2 * MAX_PACE_MS));
    }
}
