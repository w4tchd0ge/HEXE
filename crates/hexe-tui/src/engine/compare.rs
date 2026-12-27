//! Scry jobs (H3): word and byte diffs, run off the UI thread.
//!
//! A [`CompareJob`] carries both items as [`HttpMessage`]s (handing over a
//! large response costs a reference count, not a copy).
//! [`EngineHandle::compare`](super::EngineHandle::compare) runs it on
//! tokio's blocking pool under the default
//! [`Limits`](hexe_core::compare::Limits) and answers with
//! [`EngineNotice::Compared`](super::EngineNotice::Compared); Scry
//! drops answers to anything but its latest request. Small jobs also run on
//! the UI thread through [`CompareJob::run_inline`], whose much smaller
//! work budget keeps a frame short: a pair it cannot finish exactly goes to
//! the blocking pool instead. A pool job superseded by a newer one while it
//! runs is cancelled ([`CompareGate::issue`]).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use hexe_core::compare::{
    compare_cancellable, compare_with, CompareError, Comparison, Limits, Mode,
};
use hexe_core::http::HttpMessage;
use tokio::sync::{Semaphore, SemaphorePermit};

use super::RequestId;

/// Jobs whose sides both stay within this many bytes may run on the UI
/// thread.
pub const INLINE_MAX: usize = 32 * 1024;

/// Work budget of an inline run: about 2 ms of diff in a release build,
/// so with tokenising a 32 KiB pair stays near 4 ms worst case (H3 QA
/// measured 3.5 to 6.6 ms at twice this budget).
pub const INLINE_WORK: u64 = 100_000;

/// Work for the blocking pool: compare `left` with `right`.
#[derive(Debug, Clone)]
pub struct CompareJob {
    /// Item 1.
    pub left: HttpMessage,
    /// Item 2.
    pub right: HttpMessage,
    /// Words or bytes.
    pub mode: Mode,
}

impl CompareJob {
    /// Runs the job under the default limits (blocking pool).
    #[cfg(test)]
    pub fn run(&self) -> Result<Comparison, CompareError> {
        self.run_cancellable(&AtomicBool::new(false))
    }

    /// [`CompareJob::run`] that stops with [`CompareError::Cancelled`] soon
    /// after `cancel` is set.
    pub fn run_cancellable(&self, cancel: &AtomicBool) -> Result<Comparison, CompareError> {
        compare_cancellable(
            self.left.as_bytes(),
            self.right.as_bytes(),
            self.mode,
            &Limits::default(),
            cancel,
        )
    }

    /// Runs the job here if both sides are small and the diff finishes
    /// exactly within [`INLINE_WORK`]; `None` means "use the blocking pool".
    pub fn run_inline(&self) -> Option<Result<Comparison, CompareError>> {
        let (l, r) = (self.left.as_bytes(), self.right.as_bytes());
        if l.len() > INLINE_MAX || r.len() > INLINE_MAX {
            return None;
        }
        let limits = Limits {
            max_work: INLINE_WORK,
            ..Limits::default()
        };
        match compare_with(l, r, self.mode, &limits) {
            Ok(c) if c.coarse => None,
            other => Some(other),
        }
    }
}

/// Runs one Scry job at a time and skips superseded ones.
///
/// Scry shows only its latest request, and a word diff of two 8 MiB
/// items holds tens of MiB while it runs, so without this a held compare
/// key would start dozens of large diffs on the blocking pool at once
/// (memory and CPU for answers nobody reads). A job that is no longer the
/// latest when its turn comes is dropped without running, and the running
/// one is cancelled when a newer one is issued (QA-94: fifty presses of
/// the compare key used to finish every superseded diff first).
#[derive(Debug)]
pub struct CompareGate {
    /// The newest request handed out.
    latest: AtomicU64,
    /// The running job.
    turn: Semaphore,
    /// The newest request's cancellation flag.
    cancel: Mutex<Arc<AtomicBool>>,
}

impl Default for CompareGate {
    fn default() -> Self {
        Self {
            latest: AtomicU64::new(0),
            turn: Semaphore::new(1),
            cancel: Mutex::new(Arc::new(AtomicBool::new(false))),
        }
    }
}

impl CompareGate {
    /// Records `request` as the newest one, cancels the one it supersedes,
    /// and returns its own cancellation flag (already set if a newer
    /// request was issued first).
    pub fn issue(&self, request: RequestId) -> Arc<AtomicBool> {
        let flag = Arc::new(AtomicBool::new(false));
        let previous = self.latest.fetch_max(request, Ordering::SeqCst);
        if request < previous {
            flag.store(true, Ordering::SeqCst);
            return flag;
        }
        // A poisoned lock only means a panic elsewhere; the flag inside is
        // still valid.
        let mut current = self.cancel.lock().unwrap_or_else(|e| e.into_inner());
        let old = std::mem::replace(&mut *current, Arc::clone(&flag));
        old.store(true, Ordering::SeqCst);
        flag
    }

    /// True while `request` is the newest one.
    pub fn is_latest(&self, request: RequestId) -> bool {
        self.latest.load(Ordering::SeqCst) == request
    }

    /// Waits until no job runs; `None` if the gate was closed (never).
    pub async fn turn(&self) -> Option<SemaphorePermit<'_>> {
        self.turn.acquire().await.ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// H3 QA: a superseded job is skipped; only one holds the turn.
    #[tokio::test]
    async fn the_gate_runs_one_job_and_skips_superseded_ones() {
        let gate = CompareGate::default();
        let one = gate.issue(1);
        let first = gate.turn().await;
        assert!(first.is_some());
        assert!(gate.is_latest(1));
        assert!(!one.load(Ordering::SeqCst));
        let three = gate.issue(3);
        let two = gate.issue(2); // out of order: 3 stays the newest
        assert!(!gate.is_latest(1) && !gate.is_latest(2) && gate.is_latest(3));
        assert!(one.load(Ordering::SeqCst), "1 superseded: cancelled");
        assert!(two.load(Ordering::SeqCst), "2 was stale when issued");
        assert!(!three.load(Ordering::SeqCst), "3 is the newest");
        assert!(gate.turn.try_acquire().is_err(), "one job at a time");
        drop(first);
        assert!(gate.turn().await.is_some());
    }

    /// QA-94: a running job stops soon after a newer one supersedes it,
    /// instead of finishing a diff nobody will see.
    #[test]
    fn a_superseded_running_job_stops_early() {
        // Two unrelated 1 MiB sides: seconds of work in a debug build.
        let side = |seed: u64| -> Vec<u8> {
            let mut x = seed;
            (0..1 << 20)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    (x >> 24) as u8
                })
                .collect()
        };
        for mode in [Mode::Words, Mode::Bytes] {
            let gate = Arc::new(CompareGate::default());
            let j = job(&side(1), &side(2), mode);
            let flag = gate.issue(1);
            let (tx, rx) = std::sync::mpsc::channel();
            let worker = std::thread::spawn(move || {
                let _ = tx.send(());
                // The worker's own work, not the time it waited for a core.
                let work = crate::testkit::cpu::Work::start();
                (j.run_cancellable(&flag), work.cpu())
            });
            let _ = rx.recv();
            std::thread::sleep(std::time::Duration::from_millis(20));
            gate.issue(2);
            let (result, took) = worker.join().unwrap_or_else(|_| panic!("worker"));
            assert_eq!(result, Err(CompareError::Cancelled), "{mode:?}");
            assert!(
                took < std::time::Duration::from_secs(2),
                "{mode:?}: stopped after {took:?}"
            );
        }
    }

    fn job(a: &[u8], b: &[u8], mode: Mode) -> CompareJob {
        CompareJob {
            left: HttpMessage::request(a.to_vec()),
            right: HttpMessage::request(b.to_vec()),
            mode,
        }
    }

    #[test]
    fn small_jobs_run_inline_and_match_the_full_run() {
        let j = job(b"a b c", b"a x c", Mode::Words);
        let inline = j.run_inline().and_then(Result::ok);
        assert_eq!(inline, j.run().ok());
        assert_eq!(inline.map(|c| c.hunks.len()), Some(1));
    }

    #[test]
    fn big_or_expensive_jobs_go_to_the_pool() {
        let big = vec![b'a'; INLINE_MAX + 1];
        assert!(job(&big, b"a", Mode::Bytes).run_inline().is_none());
        // Small but unrelated: the inline budget runs out (coarse), so the
        // pool does it properly.
        let a: Vec<u8> = (0..INLINE_MAX as u32)
            .map(|i| (i * 7 % 251) as u8)
            .collect();
        let b: Vec<u8> = (0..INLINE_MAX as u32)
            .map(|i| (i * 13 % 241) as u8)
            .collect();
        assert!(job(&a, &b, Mode::Bytes).run_inline().is_none());
    }
}
