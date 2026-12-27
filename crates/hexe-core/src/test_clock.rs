//! Test-only work clock: budgets for "this stays cheap" tests.
//!
//! A wall-clock budget measures the machine as much as the code: on a
//! shared box running parallel builds the thread is preempted and a 2 s
//! budget fails at 2.4 s while the code did 0.3 s of work. Synchronous,
//! CPU-bound checks therefore measure the calling thread's CPU time
//! (`CLOCK_THREAD_CPUTIME_ID`), which only advances while the thread runs.
//! Elsewhere it falls back to the monotonic wall clock.

#![allow(dead_code)] // not every helper is used by every test module

use std::time::{Duration, Instant};

/// CPU time (user + system) the calling thread has used so far. Without a
/// thread CPU clock, monotonic time since the first call.
pub(crate) fn thread_cpu() -> Duration {
    #[cfg(unix)]
    {
        let t = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
        Duration::new(
            u64::try_from(t.tv_sec).unwrap_or(0),
            u32::try_from(t.tv_nsec).unwrap_or(0),
        )
    }
    #[cfg(not(unix))]
    {
        static EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        EPOCH.get_or_init(Instant::now).elapsed()
    }
}

/// How often a loop that looks every `every_ms` may look before it gives up:
/// for 60 s. That ends a hang and measures nothing, a passing loop leaves as
/// soon as it sees what it waits for; budgets of a few seconds failed on a
/// machine shared with other builds.
pub(crate) const fn polls(every_ms: u64) -> u64 {
    60_000 / every_ms
}

/// Measures one stretch of work on the calling thread.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Work {
    cpu: Duration,
    wall: Instant,
}

impl Work {
    /// Starts measuring.
    pub(crate) fn start() -> Self {
        Self {
            cpu: thread_cpu(),
            wall: Instant::now(),
        }
    }

    /// CPU time this thread spent since [`start`](Self::start).
    pub(crate) fn cpu(&self) -> Duration {
        thread_cpu().saturating_sub(self.cpu)
    }

    /// Wall time since [`start`](Self::start) (for messages and for
    /// generous "did not hang" bounds only).
    pub(crate) fn wall(&self) -> Duration {
        self.wall.elapsed()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleeping_costs_no_cpu_and_spinning_does() {
        let w = Work::start();
        std::thread::sleep(Duration::from_millis(200));
        assert!(w.wall() >= Duration::from_millis(200));
        #[cfg(unix)]
        assert!(w.cpu() < Duration::from_millis(100), "{:?}", w.cpu());
        let w = Work::start();
        let mut x = 0u64;
        // Bounded by wall time too: a clock stuck at zero fails, not hangs.
        while w.cpu() < Duration::from_millis(20) && w.wall() < Duration::from_secs(30) {
            x = std::hint::black_box(x.wrapping_add(1));
        }
        assert!(w.cpu() >= Duration::from_millis(20));
    }
}
