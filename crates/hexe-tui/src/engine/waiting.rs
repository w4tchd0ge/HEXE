//! What waits in a project opened again, and where it was left
//! (`docs/ux/no-dashboard.md`): the engine side.
//!
//! [`EngineHandle::waiting`](super::EngineHandle::waiting) asks the
//! stores off the UI thread and answers with one
//! [`EngineNotice::Waiting`]. [`EngineHandle::save_left`](super::EngineHandle::save_left)
//! writes `left.json` in the background: a writer task keeps only the
//! newest state, skips unchanged ones, and shutdown waits for the last
//! write. A failed write is logged and never shown: losing the place is
//! no reason to interrupt anyone.

use std::path::PathBuf;
use std::sync::{Mutex as StdMutex, PoisonError};
use std::time::{Duration, UNIX_EPOCH};

use hexe_core::project::left::{self, LeftOff};
use hexe_core::waiting::{stopped, LastSession, Waiting, Waits};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::notice::{EngineNotice, RequestId};
use super::{jobs, EngineHandle};

/// What [`EngineHandle::waiting`](super::EngineHandle::waiting) counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WaitingQuery {
    /// The last session and the start of this one.
    pub last: LastSession,
    /// The newest Oracle hit already seen; `None`: not known, so no hit
    /// counts.
    pub hits_seen: Option<i64>,
    /// Count hits up to this one; `None`: up to the newest stored now.
    pub hits_upto: Option<i64>,
}

/// The writer of `left.json`.
#[derive(Debug)]
pub(super) struct LeftStore {
    /// States to save (`None`: not persisted, or shut down).
    tx: StdMutex<Option<mpsc::UnboundedSender<LeftOff>>>,
    /// The writer task.
    task: StdMutex<Option<JoinHandle<()>>>,
}

impl LeftStore {
    /// Starts the writer for `path` (`None`: nothing is saved).
    pub(super) fn open(path: Option<PathBuf>) -> Self {
        let Some(path) = path else {
            return Self {
                tx: StdMutex::new(None),
                task: StdMutex::new(None),
            };
        };
        let (tx, rx) = mpsc::unbounded_channel();
        Self {
            tx: StdMutex::new(Some(tx)),
            task: StdMutex::new(Some(tokio::spawn(run_writer(path, rx)))),
        }
    }

    fn save(&self, left: LeftOff) {
        if let Some(tx) = self
            .tx
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            let _ = tx.send(left);
        }
    }

    /// Stops taking states and waits until `deadline` for the last write;
    /// false if it did not finish.
    pub(super) async fn flush(&self, deadline: Instant) -> bool {
        drop(
            self.tx
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take(),
        );
        let task = self
            .task
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        match task {
            Some(t) => tokio::time::timeout_at(deadline, t).await.is_ok(),
            None => true,
        }
    }
}

/// Writes states from `rx` to `path` until the queue closes.
async fn run_writer(path: PathBuf, mut rx: mpsc::UnboundedReceiver<LeftOff>) {
    let mut last: Option<LeftOff> = None;
    while let Some(mut now) = rx.recv().await {
        // Only the newest state matters.
        while let Ok(newer) = rx.try_recv() {
            now = newer;
        }
        if last.as_ref() == Some(&now) {
            continue;
        }
        let p = path.clone();
        let state = now.clone();
        match tokio::task::spawn_blocking(move || left::save(&p, &state)).await {
            Ok(Ok(())) => last = Some(now),
            Ok(Err(e)) => tracing::warn!(error = %e, "where the project was left is not saved"),
            Err(e) => tracing::warn!(error = %e, "left.json write task failed"),
        }
    }
}

impl EngineHandle {
    /// Saves where the user is in the project (`left.json`) in the
    /// background; the newest queued state wins. Ignored when the session
    /// has no project folder.
    pub fn save_left(&self, left: LeftOff) {
        self.inner.left_store.save(left);
    }

    /// Counts what waits, off the UI thread; it arrives as
    /// [`EngineNotice::Waiting`] tagged with the returned id. A store that
    /// is missing or does not answer counts as nothing waiting (logged).
    pub fn waiting(&self, query: WaitingQuery) -> RequestId {
        let request = self.next_request();
        let inner = self.inner.clone();
        tokio::spawn(async move {
            let before = UNIX_EPOCH
                .checked_add(Duration::from_millis(query.last.now_ms))
                .unwrap_or(UNIX_EPOCH);
            let mut newest_finding = None;
            let findings = match &inner.findings {
                Some(store) => match store.drafts_before(before).await {
                    Ok((n, newest)) => {
                        let (id, title) = newest.unzip();
                        newest_finding = id;
                        Waits::new(n, title)
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "undecided findings not counted");
                        Waits::default()
                    }
                },
                None => Waits::default(),
            };
            let mut newest_hit = None;
            let mut hits = Waits::default();
            let mut unseen = None;
            if let Some(store) = inner.oast.store() {
                match store.newest_seq().await {
                    Ok(n) => newest_hit = Some(n),
                    Err(e) => tracing::warn!(error = %e, "newest Oracle hit not known"),
                }
                if let (Some(seen), Some(upto)) = (query.hits_seen, query.hits_upto.or(newest_hit))
                {
                    match store.called_back(seen, upto).await {
                        Ok((n, newest)) => {
                            unseen = newest
                                .as_ref()
                                .map(|i| (i.interaction.payload_id.clone(), i.seq));
                            let name = newest.map(|i| i.summary().detail);
                            hits = Waits::new(n, name);
                        }
                        Err(e) => tracing::warn!(error = %e, "unseen Oracle hits not counted"),
                    }
                }
            }
            let rows = match inner.jobs.list(jobs::LIST_LIMIT).await {
                Ok(rows) => rows,
                Err(e) => {
                    tracing::warn!(error = %e, "stopped jobs not counted");
                    Vec::new()
                }
            };
            // The stored scans are read in the background at start.
            inner.scan_tasks.wait_loaded().await;
            let stopped = stopped(&rows, inner.scan_tasks.lock().tasks(), query.last);
            let result = Waiting {
                findings,
                newest_finding,
                hits,
                unseen,
                jobs: stopped.all.clone(),
                stopped,
                newest_hit,
            };
            inner
                .ui
                .deliver(EngineNotice::Waiting { request, result })
                .await;
        });
        request
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_newest_state_is_on_disk_after_the_flush() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(left::LEFT_FILE);
        let store = LeftStore::open(Some(path.clone()));
        for n in 0..50u64 {
            store.save(LeftOff {
                view: "traffic.all".into(),
                opened_ms: n,
                ..LeftOff::default()
            });
        }
        assert!(store.flush(Instant::now() + Duration::from_secs(10)).await);
        assert_eq!(left::load(&path).map(|l| l.opened_ms), Some(49));
        // Nothing is taken after the flush, and that is no error.
        store.save(LeftOff::default());
    }

    #[tokio::test]
    async fn without_a_folder_nothing_is_written() {
        let store = LeftStore::open(None);
        store.save(LeftOff::default());
        assert!(store.flush(Instant::now() + Duration::from_secs(1)).await);
    }
}
