//! Recast persistence (V0): the project's `recast.json`.
//!
//! At start the engine loads the file on the blocking pool and keeps the
//! tabs until the Recast tool takes them
//! ([`EngineHandle::take_restored_recast`](super::EngineHandle::take_restored_recast)).
//! The tool hands over a snapshot of its tabs after changes (debounced on
//! its side; a snapshot is cheap, message bytes are shared) with
//! [`EngineHandle::save_recast`](super::EngineHandle::save_recast). A
//! saver task keeps only the newest snapshot, encodes it on the blocking
//! pool, skips the write when the bytes did not change, and writes
//! atomically (0600). Shutdown closes the queue and waits for the last
//! write within the bound.
//!
//! A project saved before the Repeater → Recast rename has `repeater.json`
//! instead; it is read when `recast.json` is missing (left in place; saves
//! write `recast.json`, see [`recast_file`]).
//!
//! A file that does not parse is set aside (`recast.json.bad`, a warning
//! toast) and Recast starts empty. A file that is too large, from a newer
//! hexe or unreadable is left alone and **nothing is saved this session**,
//! so it is never overwritten with an empty set.

use std::path::PathBuf;
use std::sync::{Mutex as StdMutex, PoisonError};

use hexe_core::project::fsutil::create_private_dir_all;
use hexe_core::project::recast_file::{self, Loaded, RecastFileError};
use hexe_core::recast::RecastSet;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::{EngineNotice, NoticeTx};

/// The Recast side of the engine.
#[derive(Debug)]
pub(super) struct RecastStore {
    /// Tabs loaded at start, until the tool takes them.
    restored: StdMutex<Option<RecastSet>>,
    /// Snapshots to save (`None`: not persisted, or shut down).
    tx: StdMutex<Option<mpsc::UnboundedSender<RecastSet>>>,
    /// The saver task.
    task: StdMutex<Option<JoinHandle<()>>>,
}

impl RecastStore {
    /// Loads `path` (if any) and starts the saver for it; problems are
    /// logged and toasted.
    pub(super) async fn open(path: Option<PathBuf>, ui: &NoticeTx) -> Self {
        let none = || Self {
            restored: StdMutex::new(None),
            tx: StdMutex::new(None),
            task: StdMutex::new(None),
        };
        let Some(path) = path else {
            return none();
        };
        let load = {
            let path = path.clone();
            tokio::task::spawn_blocking(move || recast_file::load(&path)).await
        };
        let restored = match load {
            Ok(Ok(Loaded::Missing)) => None,
            Ok(Ok(Loaded::Tabs(set))) => {
                tracing::info!(tabs = set.len(), "recast tabs restored");
                Some(set)
            }
            Ok(Ok(Loaded::SetAside { error, moved_to })) => {
                tracing::warn!(error = %error, moved_to = %moved_to.display(), "recast tabs file unreadable; set aside");
                let name = moved_to
                    .file_name()
                    .map_or_else(|| "recast.json.bad".into(), |n| n.to_string_lossy());
                // `recast.json`, or a pre-rename `repeater.json`.
                let file = name.split(".bad").next().unwrap_or("recast.json");
                ui.deliver(EngineNotice::Warning(format!(
                    "{file} unreadable · kept as {name}"
                )))
                .await;
                None
            }
            Ok(Err(e)) => {
                tracing::warn!(error = %e, path = %path.display(), "recast tabs not loaded; not saving them this session");
                ui.deliver(EngineNotice::Warning(
                    "Recast tabs not loaded or saved · see log".to_owned(),
                ))
                .await;
                return none();
            }
            Err(e) => {
                tracing::warn!(error = %e, "recast load task failed; not saving this session");
                return none();
            }
        };
        let (tx, rx) = mpsc::unbounded_channel();
        let task = tokio::spawn(run_saver(path, rx, ui.clone()));
        Self {
            restored: StdMutex::new(restored),
            tx: StdMutex::new(Some(tx)),
            task: StdMutex::new(Some(task)),
        }
    }

    /// The tabs loaded at start (once).
    pub(super) fn take_restored(&self) -> Option<RecastSet> {
        self.restored
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    /// True while snapshots are saved.
    pub(super) fn persists(&self) -> bool {
        self.tx
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some()
    }

    /// Queues `set` to be saved (the newest queued snapshot wins).
    pub(super) fn save(&self, set: RecastSet) {
        if let Some(tx) = self
            .tx
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
        {
            let _ = tx.send(set);
        }
    }

    /// Stops taking snapshots and waits until `deadline` for the last
    /// write; false if it did not finish.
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

/// Saves snapshots from `rx` to `path` until the queue closes.
async fn run_saver(path: PathBuf, mut rx: mpsc::UnboundedReceiver<RecastSet>, ui: NoticeTx) {
    let mut last: Option<Vec<u8>> = None;
    let mut failing = false;
    while let Some(mut set) = rx.recv().await {
        // Only the newest snapshot matters.
        while let Ok(newer) = rx.try_recv() {
            set = newer;
        }
        let p = path.clone();
        let prev = last.take();
        let done = tokio::task::spawn_blocking(move || {
            let bytes = match recast_file::encode(&set) {
                Ok(b) => b,
                Err(e) => return (prev, Err(e)),
            };
            if prev.as_ref() == Some(&bytes) {
                return (Some(bytes), Ok(false));
            }
            if let Some(dir) = p.parent() {
                if let Err(e) = create_private_dir_all(dir) {
                    return (prev, Err(RecastFileError::Io(e.to_string())));
                }
            }
            match recast_file::write(&p, &bytes) {
                Ok(()) => (Some(bytes), Ok(true)),
                Err(e) => (prev, Err(e)),
            }
        })
        .await;
        let (kept, result) = match done {
            Ok(r) => r,
            Err(e) => (None, Err(RecastFileError::Io(e.to_string()))),
        };
        last = kept;
        match result {
            Ok(wrote) => {
                if wrote {
                    tracing::debug!(path = %path.display(), "recast tabs saved");
                }
                failing = false;
            }
            Err(e) => {
                tracing::warn!(error = %e, path = %path.display(), "recast tabs not saved");
                // One toast per run of failures, not one per keystroke.
                if !failing {
                    let text = match e {
                        RecastFileError::TooLarge(_) | RecastFileError::TooMany(_) => {
                            "Recast tabs too large to save · close some".to_owned()
                        }
                        // CQ-1: named, not hidden behind "see log".
                        RecastFileError::Io(why) if why.contains("project folder is gone") => {
                            format!("Recast tabs not saved · {}", super::PROJECT_GONE_WHY)
                        }
                        _ => "Recast tabs not saved · see log".to_owned(),
                    };
                    ui.deliver(EngineNotice::Error(text)).await;
                }
                failing = true;
            }
        }
    }
}
