//! Hot reload: watch the config directory and re-load on change.
//!
//! The directory is watched (not the files), so editors that save by writing
//! a temp file and renaming it over the original (vim, many IDEs) are seen
//! like in-place writes. Events are debounced ([`DEBOUNCE`]); then the three
//! files are re-read off the async workers and, if their text changed since
//! the last attempt, re-loaded. A successful load is sent as
//! [`ConfigEvent::Reloaded`]; a broken one as [`ConfigEvent::Error`], and the
//! receiver keeps the config it has. Bad configs are never sent as
//! `Reloaded`, so the last good config can't be replaced by a bad edit.
//! A broken load also carries the config with the broken files on their
//! defaults ([`ConfigEvent::Partial`], playtest #6): the app applies it only
//! when it already runs on the defaults of exactly those files.
//!
//! If the directory does not exist yet, its parent is watched until it
//! appears (and again if it is removed).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use notify::event::{AccessKind, AccessMode};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::{
    from_sources, from_sources_lenient, load_lenient, Config, ConfigError, Sources, FILES,
};

/// Quiet period after the last file event before re-loading.
pub const DEBOUNCE: Duration = Duration::from_millis(200);

/// What the watcher reports.
#[derive(Debug, Clone)]
pub enum ConfigEvent {
    /// The files changed and loaded cleanly; apply this config.
    Reloaded(Arc<Config>),
    /// The files changed but do not load; keep the current config and show
    /// this.
    Error(ConfigError),
    /// The files changed but one does not load; `config` has the broken
    /// files on their built-in defaults ([`super::load_lenient`]). Applied
    /// only by an app already running on the defaults of those files
    /// (fixing `keymap.toml` while `config.toml` is still broken); anyone
    /// else treats it as [`Self::Error`].
    Partial {
        /// The first error, as [`Self::Error`] would carry it.
        error: ConfigError,
        /// The config with only the broken files on their defaults.
        config: Arc<Config>,
    },
}

impl ConfigEvent {
    /// The load error, for a broken load.
    #[allow(dead_code)] // tests and the Settings tool read it
    pub fn error(&self) -> Option<&ConfigError> {
        match self {
            ConfigEvent::Reloaded(_) => None,
            ConfigEvent::Error(e) | ConfigEvent::Partial { error: e, .. } => Some(e),
        }
    }
}

/// Keeps the watch alive; dropping it stops watching and closes the
/// receiver.
#[derive(Debug)]
pub struct ConfigWatcher {
    task: JoinHandle<()>,
}

impl Drop for ConfigWatcher {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Which directory the OS watch is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    /// The config directory itself.
    Dir,
    /// Its parent, waiting for the directory to appear.
    Parent,
}

impl ConfigWatcher {
    /// Starts watching `dir` with the default debounce. Must be called
    /// inside a tokio runtime. The current files are the baseline: only
    /// later changes produce events.
    pub fn spawn(dir: PathBuf) -> Result<(Self, mpsc::Receiver<ConfigEvent>), ConfigError> {
        Self::spawn_with(dir, DEBOUNCE)
    }

    /// [`Self::spawn`] with a custom debounce (tests).
    pub fn spawn_with(
        dir: PathBuf,
        debounce: Duration,
    ) -> Result<(Self, mpsc::Receiver<ConfigEvent>), ConfigError> {
        let watch_err = |path: &Path, e: notify::Error| ConfigError::Watch {
            path: path.to_path_buf(),
            message: e.to_string(),
        };
        let (raw_tx, raw_rx) = mpsc::unbounded_channel::<notify::Result<Event>>();
        let mut watcher = notify::recommended_watcher(move |res| {
            // Fails only once the task (the receiver) is gone.
            let _ = raw_tx.send(res);
        })
        .map_err(|e| watch_err(&dir, e))?;
        let parent = dir.parent().map(Path::to_path_buf);
        let target = if dir.is_dir() {
            watcher
                .watch(&dir, RecursiveMode::NonRecursive)
                .map_err(|e| watch_err(&dir, e))?;
            Target::Dir
        } else {
            let p = parent.clone().ok_or_else(|| ConfigError::Watch {
                path: dir.clone(),
                message: "directory does not exist and has no parent".to_owned(),
            })?;
            watcher
                .watch(&p, RecursiveMode::NonRecursive)
                .map_err(|e| watch_err(&p, e))?;
            Target::Parent
        };
        // Baseline: what is on disk now. An unreadable state compares
        // unequal to anything readable, so the first good read reloads.
        let baseline = Sources::read(&dir).ok();
        let (tx, rx) = mpsc::channel(16);
        let state = State {
            dir,
            parent,
            watcher,
            target,
            last: baseline,
            last_error: None,
            debounce,
        };
        let task = tokio::spawn(state.run(raw_rx, tx));
        Ok((Self { task }, rx))
    }
}

/// The watcher task's state.
struct State {
    dir: PathBuf,
    parent: Option<PathBuf>,
    watcher: RecommendedWatcher,
    target: Target,
    /// Text of the last read (good or bad), to skip no-op events.
    last: Option<Sources>,
    /// Last error sent, so a repeated identical failure is not re-sent.
    last_error: Option<ConfigError>,
    debounce: Duration,
}

impl State {
    async fn run(
        mut self,
        mut raw: mpsc::UnboundedReceiver<notify::Result<Event>>,
        tx: mpsc::Sender<ConfigEvent>,
    ) {
        loop {
            // Set when the directory itself (not just a file in it) may have
            // been removed or replaced: its watch must then be re-created,
            // since an inotify watch follows the old inode.
            let mut dir_touched = false;
            // Wait for a relevant event…
            loop {
                match raw.recv().await {
                    None => return,
                    Some(Ok(ev)) if self.relevant(&ev) => {
                        dir_touched |= self.touches_dir(&ev);
                        break;
                    }
                    // Watch errors (e.g. inotify queue overflow) may hide
                    // changes: re-read and re-watch to be safe.
                    Some(Err(e)) => {
                        tracing::debug!("config watch error: {e}");
                        dir_touched = true;
                        break;
                    }
                    Some(Ok(_)) => {}
                }
            }
            // …then until things are quiet. Only relevant events restart
            // the quiet period, so unrelated traffic can't stall a reload.
            let mut deadline = tokio::time::Instant::now() + self.debounce;
            loop {
                match tokio::time::timeout_at(deadline, raw.recv()).await {
                    Ok(Some(Ok(ev))) if !self.relevant(&ev) => {}
                    Ok(Some(Ok(ev))) => {
                        dir_touched |= self.touches_dir(&ev);
                        deadline = tokio::time::Instant::now() + self.debounce;
                    }
                    Ok(Some(Err(_))) => {
                        dir_touched = true;
                        deadline = tokio::time::Instant::now() + self.debounce;
                    }
                    Ok(None) => return,
                    Err(_) => break,
                }
            }
            self.rearm(dir_touched);
            let Some(event) = self.reload().await else {
                continue;
            };
            if tx.send(event).await.is_err() {
                return;
            }
        }
    }

    /// Does `ev` concern the directory itself, or carry no path (a rescan
    /// after an overflow)?
    fn touches_dir(&self, ev: &Event) -> bool {
        ev.paths.is_empty() || ev.paths.iter().any(|p| p == &self.dir)
    }

    /// Does `ev` concern one of our files (or the directory itself)?
    fn relevant(&self, ev: &Event) -> bool {
        // Opening or reading a file (including our own reads) is not a
        // change; finishing a write is.
        if let EventKind::Access(kind) = ev.kind {
            if kind != AccessKind::Close(AccessMode::Write) {
                return false;
            }
        }
        if ev.paths.is_empty() {
            // Rescan-style events carry no path.
            return true;
        }
        ev.paths.iter().any(|p| {
            if p == &self.dir {
                return true;
            }
            p.parent() == Some(self.dir.as_path())
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| FILES.contains(&n))
        })
    }

    /// Moves the OS watch between the directory and its parent as the
    /// directory appears or disappears. With `force`, a directory watch is
    /// re-created even if the target did not change: the directory may have
    /// been deleted and recreated within one debounce window, leaving the
    /// old watch on a dead inode.
    fn rearm(&mut self, force: bool) {
        let want = if self.dir.is_dir() {
            Target::Dir
        } else {
            Target::Parent
        };
        if want == self.target {
            if force && want == Target::Dir {
                let _ = self.watcher.unwatch(&self.dir);
                if let Err(e) = self.watcher.watch(&self.dir, RecursiveMode::NonRecursive) {
                    tracing::warn!(
                        "config hot reload: cannot watch {}: {e}",
                        self.dir.display()
                    );
                }
            }
            return;
        }
        let Some(parent) = self.parent.clone() else {
            return;
        };
        let (old, new) = match want {
            Target::Dir => (parent, self.dir.clone()),
            Target::Parent => (self.dir.clone(), parent),
        };
        // The old watch may already be gone with its directory.
        let _ = self.watcher.unwatch(&old);
        match self.watcher.watch(&new, RecursiveMode::NonRecursive) {
            Ok(()) => self.target = want,
            Err(e) => tracing::warn!("config hot reload: cannot watch {}: {e}", new.display()),
        }
    }

    /// Re-reads the files; `None` when nothing changed.
    async fn reload(&mut self) -> Option<ConfigEvent> {
        let dir = self.dir.clone();
        let read = tokio::task::spawn_blocking(move || {
            let sources = match Sources::read(&dir) {
                Ok(s) => s,
                Err(e) => return Err((e, load_lenient(&dir).ok().map(Box::new))),
            };
            let loaded = from_sources(&dir, &sources).map_err(|e| {
                let partial = from_sources_lenient(&dir, sources.clone(), Vec::new())
                    .ok()
                    .map(Box::new);
                (e, partial)
            });
            Ok((sources, loaded))
        })
        .await;
        let result = match read {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!("config reload task failed: {e}");
                return None;
            }
        };
        match result {
            Err((e, partial)) => {
                // Unreadable file: no text to compare, so de-duplicate on
                // the error itself.
                self.last = None;
                self.report(e, partial)
            }
            Ok((sources, loaded)) => {
                if self.last.as_ref() == Some(&sources) {
                    return None;
                }
                self.last = Some(sources);
                match loaded {
                    Ok(config) => {
                        self.last_error = None;
                        Some(ConfigEvent::Reloaded(Arc::new(config)))
                    }
                    // The texts changed: a partial config may carry a fix to
                    // another file, so it goes out even with the same error.
                    Err((e, Some(partial))) => {
                        self.last_error = Some(e.clone());
                        Some(ConfigEvent::Partial {
                            error: e,
                            config: Arc::new(*partial),
                        })
                    }
                    Err((e, None)) => self.report(e, None),
                }
            }
        }
    }

    fn report(&mut self, e: ConfigError, partial: Option<Box<Config>>) -> Option<ConfigEvent> {
        if self.last_error.as_ref() == Some(&e) {
            return None;
        }
        self.last_error = Some(e.clone());
        Some(match partial {
            Some(config) => ConfigEvent::Partial {
                error: e,
                config: Arc::new(*config),
            },
            None => ConfigEvent::Error(e),
        })
    }
}
