//! Replay-as on the engine (BK 1.1, `docs/ux/replay-as.md`): the project's
//! identities (`<project>/identities.toml`, 0600) and the calls that plan a
//! replay and send it. Files, history reads, hooks and requests run off the
//! UI thread; answers arrive as [`EngineNotice::Replay`].
//!
//! No identity value is logged or put into a notice's text.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex, PoisonError};
use std::time::{Duration, UNIX_EPOCH};

use hexe_core::graph::world::components::Reached;
use hexe_core::history::{EntryTimings, HistoryId};
use hexe_core::http::HttpMessage;
use hexe_core::net::Target;
use hexe_core::project::fsutil::{create_private_dir_all, io_reason, write_bounded};
use hexe_core::recast::CastGate;
use hexe_core::render::CancellationToken;
use hexe_core::replay::{
    Compared, Identity, IdentityError, IdentityFile, ReplayPlan, ReplayRow, Replayer,
    SharedIdentities, MAX_FILE,
};
use hexe_core::send::{SendEngine, Throttle};

use super::{EngineHandle, EngineNotice, Inner, NoticeTx, RequestId};

/// The file name in a project.
pub const IDENTITIES_FILE: &str = "identities.toml";
/// Least time between two requests of a replay, in milliseconds.
const PACE_MS: u64 = 100;
/// Most time one request may take.
const TIMEOUT: Duration = Duration::from_secs(30);

/// The identities and where they live.
#[derive(Debug, Clone, Default)]
pub(super) struct IdentitySlot {
    shared: SharedIdentities,
    path: Option<PathBuf>,
    /// The file is there but did not load: it is never written over.
    broken: Arc<AtomicBool>,
    /// Held while the file is read or written.
    io: Arc<tokio::sync::Mutex<()>>,
    /// The running replay, for cancel.
    running: Arc<StdMutex<Option<(RequestId, CancellationToken)>>>,
}

impl IdentitySlot {
    /// The slot of the project in `dir`, loading its file on a background
    /// task (`None`: in memory only).
    pub(super) fn open(dir: Option<&Path>, ui: NoticeTx) -> Self {
        let slot = Self {
            path: dir.map(|d| d.join(IDENTITIES_FILE)),
            ..Self::default()
        };
        if let Some(path) = slot.path.clone() {
            let slot = slot.clone();
            // Taken before anything can ask: a replay prepared right after
            // the start waits for the load. (A new mutex is always free.)
            let io = slot.io.clone().try_lock_owned();
            tokio::spawn(async move {
                let _io = io;
                let read = tokio::task::spawn_blocking(move || read_file(&path)).await;
                match read.unwrap_or_else(|_| Err("the read failed".to_owned())) {
                    Ok(file) => {
                        // An identity made before the load landed stays.
                        let mut all = file;
                        for i in slot.shared.get().list() {
                            let _ = all.put(i.clone());
                        }
                        slot.shared.set(all);
                    }
                    Err(why) => {
                        slot.broken.store(true, Ordering::SeqCst);
                        tracing::warn!(error = %why, "identities.toml not loaded");
                        ui.deliver(EngineNotice::Warning(format!(
                            "identities.toml not loaded · {why}"
                        )))
                        .await;
                    }
                }
            });
        }
        slot
    }
}

/// Reads the file: missing is empty; the reason never quotes its text.
fn read_file(path: &Path) -> Result<IdentityFile, String> {
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(IdentityFile::default()),
        Err(e) => return Err(io_reason(&e)),
    };
    if !meta.is_file() {
        return Err("not a regular file".to_owned());
    }
    if meta.len() > MAX_FILE as u64 {
        return Err(IdentityError::TooLarge.to_string());
    }
    let text = std::fs::read_to_string(path).map_err(|e| io_reason(&e))?;
    IdentityFile::from_toml(&text).map_err(|e| e.to_string())
}

/// Writes the file: owner-only (0600), atomic.
fn write_file(path: &Path, file: &IdentityFile) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        create_private_dir_all(dir).map_err(|e| io_reason(&e))?;
    }
    write_bounded(path, file.to_toml().as_bytes(), MAX_FILE as u64).map_err(|e| io_reason(&e))
}

/// The request a replay starts from.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)] // one at a time, boxed on its way
pub enum ReplaySource {
    /// A history row.
    Row(HistoryId),
    /// A request as a Recast tab shows it, with the answer it got when it
    /// was sent just so.
    Message {
        /// The request.
        request: HttpMessage,
        /// Where it goes.
        target: Target,
        /// Its answer.
        answer: Option<HttpMessage>,
        /// The answer was cut short.
        cut: bool,
        /// How long it took.
        elapsed: Option<Duration>,
        /// Its history row.
        row: Option<HistoryId>,
        /// The bytes of that send, when variables were filled in: where a
        /// new identity takes its values from.
        sent: Option<HttpMessage>,
    },
}

/// A request ready to be replayed: the original and one request per
/// identity of its origin.
#[derive(Debug, Clone)]
pub struct Prepared {
    /// The original request.
    pub request: HttpMessage,
    /// Its bytes when it was last sent, if variables made them others.
    pub sent: Option<HttpMessage>,
    /// How long the original took.
    pub elapsed: Option<Duration>,
    /// One row per identity of the origin, `logged out` last.
    pub plan: ReplayPlan,
}

/// What a replay tells the UI.
#[derive(Debug, Clone)]
pub enum ReplayNotice {
    /// The identities changed.
    Identities,
    /// The answer to [`EngineHandle::replay_prepare`].
    Prepared {
        /// The request this answers.
        request: RequestId,
        /// The requests, or why there are none.
        result: Result<Box<Prepared>, String>,
    },
    /// One request of run `request` ended.
    Row {
        /// The run.
        request: RequestId,
        /// The row.
        row: Box<ReplayRow>,
    },
    /// Run `request` ended.
    Done {
        /// The run.
        request: RequestId,
    },
}

impl EngineHandle {
    /// The project's identities, credentials and all: the engine's own
    /// business, so only its tests can ask.
    #[cfg(test)]
    pub(crate) fn identities(&self) -> Arc<IdentityFile> {
        self.inner.identities.shared.get()
    }

    /// Adds `identity`, or replaces the one with its name on its origin;
    /// the file is written off the UI thread.
    pub fn identity_put(&self, identity: Identity) -> Result<(), IdentityError> {
        self.change_identities(move |f| f.put(identity.clone()))
    }

    /// Makes an identity of a session that is in no history row: a name, the
    /// origin it is for, and its headers and cookies. A name the origin has
    /// is refused ([`IdentityError::Taken`]) unless the user agreed to
    /// `replace` it ([`IdentityFile::renew`]). Gives the name as kept and
    /// whether it replaced one, nothing else of any identity. Hexglass's way
    /// in (BX9).
    pub fn identity_create(
        &self,
        name: &str,
        origin: &str,
        headers: Vec<(String, hexe_core::creds::Secret)>,
        cookies: Vec<(String, hexe_core::creds::Secret)>,
        cookie_paths: std::collections::BTreeMap<String, String>,
        replace: bool,
    ) -> Result<(String, bool), IdentityError> {
        let identity = Identity::from_session(name, origin, headers, cookies, cookie_paths)?;
        let kept = identity.name.clone();
        let old = |i: &Identity| i.clashes(&identity);
        let replaced = replace && self.inner.identities.shared.get().list().iter().any(old);
        self.change_identities(move |f| match replaced {
            true => f.renew(identity.clone()),
            false => f.add(identity.clone()),
        })?;
        Ok((kept, replaced))
    }

    /// Removes `name` made for `origin` and exactly `hosts`.
    pub fn identity_remove(
        &self,
        name: &str,
        origin: &str,
        hosts: &[String],
    ) -> Result<(), IdentityError> {
        let (name, origin, hosts) = (name.to_owned(), origin.to_owned(), hosts.to_vec());
        self.change_identities(move |f| {
            f.remove(&name, &origin, &hosts);
            Ok(())
        })
    }

    fn change_identities(
        &self,
        edit: impl Fn(&mut IdentityFile) -> Result<(), IdentityError> + Send + 'static,
    ) -> Result<(), IdentityError> {
        let slot = self.inner.identities.clone();
        if slot.broken.load(Ordering::SeqCst) {
            return Err(IdentityError::NotLoaded);
        }
        let mut file = (*slot.shared.get()).clone();
        edit(&mut file)?;
        slot.shared.set(file);
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let _io = slot.io.lock().await;
            // The load may have landed since: the edit goes on top of it.
            let mut file = (*slot.shared.get()).clone();
            if edit(&mut file).is_ok() {
                slot.shared.set(file.clone());
            }
            let problem = match slot.path.clone() {
                None => None,
                Some(_) if slot.broken.load(Ordering::SeqCst) => {
                    Some(IdentityError::NotLoaded.to_string())
                }
                Some(path) => tokio::task::spawn_blocking(move || write_file(&path, &file))
                    .await
                    .unwrap_or_else(|_| Err("the write failed".to_owned()))
                    .err(),
            };
            if let Some(why) = problem {
                tracing::warn!(error = %why, "identities.toml not saved");
                ui.deliver(EngineNotice::Error(format!(
                    "identities.toml not saved · {why}"
                )))
                .await;
            }
            ui.deliver(EngineNotice::Replay(Box::new(ReplayNotice::Identities)))
                .await;
        });
        Ok(())
    }

    /// Builds the requests of a replay of `source`, one per identity of its
    /// origin; sends nothing. [`ReplayNotice::Prepared`] answers.
    pub fn replay_prepare(&self, source: ReplaySource) -> RequestId {
        let request = self.next_request();
        let inner = Arc::clone(&self.inner);
        tokio::spawn(async move {
            let result = prepare(&inner, source).await.map(Box::new);
            let notice = ReplayNotice::Prepared { request, result };
            inner
                .ui
                .deliver(EngineNotice::Replay(Box::new(notice)))
                .await;
        });
        request
    }

    /// Whether a cast of `plan` would be let out now, `accepted` being the
    /// target the user agreed to (sends nothing).
    pub fn replay_check(
        &self,
        plan: &ReplayPlan,
        accepted: Option<&Target>,
    ) -> Result<(), hexe_core::replay::ReplayError> {
        let Some(replayer) = replayer(&self.inner) else {
            return Ok(());
        };
        replayer.check(plan, gate(self.manual_enforcement(), accepted))
    }

    /// Sends the requests of `plan`: the user has confirmed exactly these.
    /// One replay runs at a time; a new one cancels the last.
    pub fn replay_send(&self, plan: ReplayPlan, accepted: Option<Target>) -> RequestId {
        let request = self.next_request();
        let cancel = CancellationToken::new();
        let before = self
            .inner
            .identities
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .replace((request, cancel.clone()));
        if let Some((_, old)) = before {
            old.cancel();
        }
        let inner = Arc::clone(&self.inner);
        tokio::spawn(async move {
            if let Some(replayer) = replayer(&inner) {
                let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
                let (sent, run_inner) = (plan.clone(), Arc::clone(&inner));
                let forward = tokio::spawn(async move {
                    while let Some(row) = rx.recv().await {
                        note_reached(&run_inner, &sent, &row);
                        let row = Box::new(row);
                        let notice = ReplayNotice::Row { request, row };
                        run_inner
                            .ui
                            .deliver(EngineNotice::Replay(Box::new(notice)))
                            .await;
                    }
                });
                // Read before each send: switched on meanwhile, it holds.
                let enforced = || inner.manual_enforcement.load(Ordering::Relaxed);
                let gate = || gate(enforced(), accepted.as_ref());
                replayer
                    .run(&plan, &gate, &cancel, &mut |row| {
                        let _ = tx.send(row);
                    })
                    .await;
                drop(tx);
                let _ = forward.await;
            }
            let done = ReplayNotice::Done { request };
            inner.ui.deliver(EngineNotice::Replay(Box::new(done))).await;
        });
        request
    }

    /// Stops the running replay: no further request goes out.
    pub fn replay_cancel(&self) {
        let running = self
            .inner
            .identities
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some((_, cancel)) = running.as_ref() {
            cancel.cancel();
        }
    }
}

fn gate(enforced: bool, accepted: Option<&Target>) -> CastGate<'_> {
    if enforced {
        CastGate::Enforced(accepted)
    } else {
        CastGate::Unchecked
    }
}

/// The replayer over the engine's client, variables, hooks, scope and
/// history: what a cast in Recast runs through.
fn replayer(inner: &Inner) -> Option<Replayer> {
    let send = SendEngine::new(inner.client.clone()?)
        .with_vars(hexe_core::vars::UserVars::new(
            inner.vars.clone(),
            inner.scope.clone(),
        ))
        .with_hooks(
            inner.user_hooks.clone(),
            hexe_core::history::ToolSource::Recast,
        );
    let r = Replayer::new(send)
        .with_scope(inner.scope.clone())
        .with_throttle(Throttle::new(PACE_MS, 0))
        .with_timeout(TIMEOUT);
    Some(match &inner.history {
        Some(h) => r.with_history(h.clone()),
        None => r,
    })
}

async fn prepare(inner: &Arc<Inner>, source: ReplaySource) -> Result<Prepared, String> {
    let (request, target, answer, cut, elapsed, row, sent) = match source {
        ReplaySource::Message {
            request,
            target,
            answer,
            cut,
            elapsed,
            row,
            sent,
        } => (request, target, answer, cut, elapsed, row, sent),
        ReplaySource::Row(id) => {
            let store = inner.history.as_ref().ok_or("history is not available")?;
            let record = store.get(id).await.map_err(|e| e.to_string())?;
            let record = record.ok_or("the request is no longer in history")?;
            let s = &record.summary;
            if s.request_truncated {
                return Err("only the first part of this request was recorded".to_owned());
            }
            let target = Target::new(s.scheme, s.host.clone(), s.port);
            let EntryTimings { total, .. } = s.timings;
            let took = || s.completed?.duration_since(s.started).ok();
            let (elapsed, cut) = (total.or_else(took), s.response_truncated);
            let answer = record.response.filter(|r| !r.is_empty());
            (record.request, target, answer, cut, elapsed, Some(id), None)
        }
    };
    // Not while the file is being read or written.
    drop(inner.identities.io.lock().await);
    let identities = inner.identities.shared.get().for_target(&target);
    let replayer = replayer(inner).ok_or("nothing can be sent · the HTTP client did not start")?;
    // Hooks and a large request are work: off the async threads.
    tokio::task::spawn_blocking(move || {
        let mut plan = replayer
            .plan(&target, &request, &identities, &identities)
            .map_err(|e| e.to_string())?;
        plan.original = answer;
        plan.original_cut = cut;
        plan.parent = row;
        Ok(Prepared {
            request,
            sent,
            elapsed,
            plan,
        })
    })
    .await
    .unwrap_or_else(|_| Err("the requests could not be built".to_owned()))
}

/// Notes on the endpoint's node what the row's identity got.
fn note_reached(inner: &Inner, plan: &ReplayPlan, row: &ReplayRow) {
    let (Ok(answer), Some(sent)) = (&row.answer, plan.rows.get(row.index)) else {
        return;
    };
    let Some(status) = answer.status_code() else {
        return;
    };
    let reached = Reached {
        status,
        same: match row.compared {
            Some(Compared::Same) => Some(true),
            Some(Compared::Differs(_)) => Some(false),
            _ => None,
        },
        at: row
            .at
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|d| i64::try_from(d.as_millis()).ok())
            .unwrap_or_default(),
    };
    let commands = hexe_core::graph::feed::reached(
        (&plan.target.host, plan.target.port),
        sent.request.as_bytes(),
        &sent.identity.name,
        reached,
    );
    if !inner.world.submit_covered(move |_, _| commands) {
        tracing::warn!("a replay's answer was not noted on the Map: the graph is busy");
    }
}

#[cfg(test)]
#[path = "replay_tests.rs"]
mod tests;
