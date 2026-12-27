//! Off-thread syntax highlighting for large bodies.
//!
//! Tokenizing and painting a multi-megabyte body takes 100+ ms, far over a
//! frame, so the editor never does it on the UI thread for bodies over
//! [`LIVE_HIGHLIGHT_BYTES`](super::LIVE_HIGHLIGHT_BYTES). A
//! [`HighlightJob`] runs [`highlight::build`] on a snapshot of the message
//! (a cheap clone: the bytes are reference-counted) on tokio's blocking
//! pool and leaves the result in a slot the editor polls from
//! [`Editor::tick`](super::Editor::tick); polling never blocks.
//!
//! Why `spawn_blocking` plus a generation counter rather than time-sliced
//! incremental work: the C2 tokenizers are single-pass over the whole body
//! and keep no resumable state, so slicing would mean rewriting them, and
//! the painter is a merge over the full token list. A job instead reuses
//! them unchanged, and the generation tag makes staleness trivial: every
//! edit bumps the editor's generation, and a result for an older
//! generation is dropped (the editor keeps its shifted runs and starts a
//! new job once typing pauses). Without a tokio runtime (unit tests) the
//! job runs synchronously when started.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use hexe_core::http::HttpMessage;

use super::highlight::{self, Runs};
use super::pretty::{self, Pretty};
use super::status::{self, DetectionLabel};
use super::{body_view, BodyView};

/// The outcome of a highlight job.
#[derive(Debug)]
pub(super) struct Highlighted {
    /// How the body is shown.
    pub body: BodyView,
    /// Syntax runs covering the whole message.
    pub runs: Runs,
    /// Detection label parts for the status row.
    pub detection: DetectionLabel,
    /// The pretty view ([`Pretty::Off`] unless it was asked for).
    pub pretty: Pretty,
    /// The snapshot the job worked on (background jobs only), with its
    /// parse, detection and body-token caches filled. Its bytes equal the
    /// editor's when the generation matches, so the editor adopts it and
    /// token-aware selection never tokenizes on the UI thread.
    pub warm: Option<HttpMessage>,
}

/// Computes everything a job delivers (also the synchronous path).
pub(super) fn compute(msg: &HttpMessage, pretty: bool) -> Highlighted {
    #[cfg(test)]
    super::note_tokenize();
    let body = body_view(msg);
    let runs = highlight::build(msg, body.tokens);
    Highlighted {
        body,
        runs,
        detection: status::detection_label(msg),
        pretty: if pretty {
            pretty::compute(msg)
        } else {
            Pretty::Off
        },
        warm: None,
    }
}

/// What [`HighlightJob::poll`] found.
#[derive(Debug)]
pub(super) enum JobPoll {
    /// Still running.
    Pending,
    /// Finished with a result.
    Ready(Box<Highlighted>),
    /// The task ended without a result (it panicked).
    Failed,
}

type Slot = Arc<Mutex<Option<Highlighted>>>;

fn lock(slot: &Slot) -> MutexGuard<'_, Option<Highlighted>> {
    // The worker only ever stores a finished value; a poisoned lock still
    // holds either nothing or a complete result.
    slot.lock().unwrap_or_else(|e| e.into_inner())
}

/// A highlight computation for one generation of the message.
#[derive(Debug)]
pub(super) struct HighlightJob {
    /// The editor generation the snapshot was taken at.
    pub gen: u64,
    slot: Slot,
    /// Set when the editor no longer wants the result; a job that has not
    /// started yet then skips the work.
    cancelled: Arc<AtomicBool>,
    handle: Option<tokio::task::JoinHandle<()>>,
}

impl HighlightJob {
    /// Starts highlighting `msg` (a snapshot; `pretty`: with its pretty
    /// view's lines) for generation `gen`: on the
    /// blocking pool when a tokio runtime is available, else right here.
    pub fn start(msg: HttpMessage, gen: u64, pretty: bool) -> Self {
        Self::start_with(gen, move || {
            let mut out = compute(&msg, pretty);
            out.warm = Some(msg);
            out
        })
    }

    /// [`start`](Self::start) with the work as a closure (tests inject
    /// gated or panicking work through it).
    fn start_with(gen: u64, work: impl FnOnce() -> Highlighted + Send + 'static) -> Self {
        let slot: Slot = Arc::new(Mutex::new(None));
        let cancelled = Arc::new(AtomicBool::new(false));
        let handle = match tokio::runtime::Handle::try_current() {
            Ok(rt) => {
                let (slot, cancelled) = (Arc::clone(&slot), Arc::clone(&cancelled));
                Some(rt.spawn_blocking(move || {
                    if cancelled.load(Ordering::Relaxed) {
                        return;
                    }
                    let out = work();
                    *lock(&slot) = Some(out);
                }))
            }
            Err(_) => {
                *lock(&slot) = Some(work());
                None
            }
        };
        Self {
            gen,
            slot,
            cancelled,
            handle,
        }
    }

    /// Takes the result if it is there. Never blocks.
    pub fn poll(&mut self) -> JobPoll {
        if let Some(out) = lock(&self.slot).take() {
            return JobPoll::Ready(Box::new(out));
        }
        match &self.handle {
            // Finished but nothing stored: the task panicked or was skipped.
            Some(h) if h.is_finished() => {
                // Re-check: the result may have landed after the first look.
                match lock(&self.slot).take() {
                    Some(out) => JobPoll::Ready(Box::new(out)),
                    None => JobPoll::Failed,
                }
            }
            Some(_) => JobPoll::Pending,
            None => JobPoll::Failed,
        }
    }
}

impl HighlightJob {
    /// Tells a job that has not started yet to skip the work. A running
    /// job cannot be interrupted; its result is simply never installed.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    /// True once the worker has returned (always for a synchronous job).
    pub fn is_finished(&self) -> bool {
        self.handle.as_ref().is_none_or(|h| h.is_finished())
    }
}

impl Drop for HighlightJob {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn big_json() -> HttpMessage {
        let mut raw = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n[".to_vec();
        for i in 0..2000 {
            raw.extend_from_slice(format!("{{\"k\":{i}}},").as_bytes());
        }
        raw.extend_from_slice(b"1]");
        HttpMessage::detect(raw)
    }

    #[test]
    fn without_a_runtime_the_job_is_done_when_started() {
        let msg = big_json();
        let mut job = HighlightJob::start(msg.clone(), 7, false);
        assert_eq!(job.gen, 7);
        match job.poll() {
            JobPoll::Ready(h) => assert_eq!(h.runs, compute(&msg, false).runs),
            other => panic!("{other:?}"),
        }
        // Taken once; a second poll has nothing left.
        assert!(matches!(job.poll(), JobPoll::Failed));
    }

    #[test]
    fn on_a_runtime_the_job_runs_off_thread_and_polls_without_blocking() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .build()
            .unwrap();
        let _g = rt.enter();
        let msg = big_json();
        let mut job = HighlightJob::start(msg.clone(), 1, false);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let out = loop {
            match job.poll() {
                JobPoll::Ready(h) => break h,
                JobPoll::Pending => {
                    assert!(std::time::Instant::now() < deadline, "job never finished");
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                JobPoll::Failed => panic!("job failed"),
            }
        };
        assert_eq!(out.runs, compute(&msg, false).runs);
        assert_eq!(out.detection, status::detection_label(&msg));
    }

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .max_blocking_threads(1)
            .build()
            .unwrap()
    }

    fn wait(job: &mut HighlightJob) -> JobPoll {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            match job.poll() {
                JobPoll::Pending => {
                    assert!(std::time::Instant::now() < deadline, "job never finished");
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                done => return done,
            }
        }
    }

    #[test]
    fn a_panicking_job_reports_failed_and_poisons_nothing() {
        let rt = rt();
        let _g = rt.enter();
        let mut job = HighlightJob::start_with(1, || panic!("tokenizer bug (deliberate)"));
        assert!(matches!(wait(&mut job), JobPoll::Failed));
        assert!(job.is_finished());
        assert!(!job.slot.is_poisoned());
        // Polling again stays Failed (no retry loop), and the pool still works.
        assert!(matches!(job.poll(), JobPoll::Failed));
        let msg = big_json();
        let mut next = HighlightJob::start(msg.clone(), 2, false);
        match wait(&mut next) {
            JobPoll::Ready(h) => assert_eq!(h.runs, compute(&msg, false).runs),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_job_dropped_before_it_starts_skips_the_work() {
        let rt = rt();
        let _g = rt.enter();
        // Hold the only blocking thread so the job stays queued.
        let (gate_tx, gate_rx) = std::sync::mpsc::channel::<()>();
        let (held_tx, held_rx) = std::sync::mpsc::channel::<()>();
        rt.spawn_blocking(move || {
            let _ = held_tx.send(());
            let _ = gate_rx.recv();
        });
        held_rx.recv().unwrap();
        let ran = Arc::new(AtomicBool::new(false));
        let r = Arc::clone(&ran);
        let job = HighlightJob::start_with(1, move || {
            r.store(true, Ordering::SeqCst);
            compute(&big_json(), false)
        });
        assert!(!job.is_finished());
        drop(job);
        drop(gate_tx);
        // FIFO on one thread: once this runs, the dropped job has too.
        let h = rt.spawn_blocking(|| ());
        rt.block_on(h).unwrap();
        assert!(!ran.load(Ordering::SeqCst), "cancelled job did the work");
    }
}
