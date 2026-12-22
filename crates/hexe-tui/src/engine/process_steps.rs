//! Process steps and project trust on the engine (playtest PT-L3.1,
//! PT-L3.3, PT-L2.2): the engine side of the `project.*` actions, the
//! approvals of commands and code, and the permit a bake runs under.
//!
//! - Project trust lives in the machine-local store
//!   ([`hexe_core::project::trust`]); every call here reads or writes it on
//!   the blocking pool.
//! - An approval is `Run once` (this session only, in memory) or `Run and
//!   remember` (in the store: for a global recipe under `[global]`, for a
//!   project recipe in the project's entry, which must be trusted with
//!   commands).
//! - [`EngineHandle::recipe_bake`] is the only way a recipe run gets a
//!   [`ProcessPermit`]: the master switch, the python interpreter and the
//!   approved hashes (global, the project's when trusted with commands, this
//!   session's). Every other run (`recipe_run`, previews, scanner checks,
//!   the Apprentice) has none, so a process step there starts nothing.
//!
//! The dialogs, the status chip and the Settings row are UI and wait for
//! the semantic tree (ST5); this module is what they will call.

// The trust and approval calls wait for their dialogs (UI after ST5).
#![allow(dead_code)]

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex, PoisonError};

use hexe_core::project::trust::{ApprovalScope, FilesSnapshot, ProjectTrustStore, TrustReport};
use hexe_core::project::ProjectDir;
use hexe_core::recipe::{ProcessPermit, PythonInterpreter, PYTHON_SCRIPTS_DIR};

use super::recipe_run::RecipeJob;
use super::{EngineHandle, RequestId};

/// The operator's process-step settings (`[transmutations]`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Settings {
    enabled: bool,
    interpreter: String,
}

/// The process-step state of a running engine.
pub(super) struct ProcessSlot {
    settings: StdMutex<Settings>,
    /// The interpreter found for `settings.interpreter`, once looked for.
    python: StdMutex<Option<(String, Result<PythonInterpreter, String>)>>,
    /// `Run once` approvals of this session.
    session: StdMutex<BTreeSet<String>>,
}

impl Default for ProcessSlot {
    fn default() -> Self {
        Self {
            settings: StdMutex::new(Settings {
                enabled: true,
                interpreter: String::new(),
            }),
            python: StdMutex::new(None),
            session: StdMutex::new(BTreeSet::new()),
        }
    }
}

/// How long an approval lasts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Remember {
    /// `Run once`: this session only.
    Once,
    /// `Run and remember`, for a recipe of the global library (or one from
    /// a share string or a file).
    Global,
    /// `Run and remember`, for a recipe of the open project (trusted with
    /// commands).
    Project,
}

fn lock<T>(m: &StdMutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl EngineHandle {
    /// Applies `[transmutations] process_steps` and `[transmutations.python]
    /// interpreter` (at start and on every reload of `config.toml`). A
    /// changed interpreter is looked for again at the next bake.
    pub fn set_process_steps(&self, enabled: bool, interpreter: &str) {
        let mut s = lock(&self.inner.process.settings);
        s.enabled = enabled;
        if s.interpreter != interpreter {
            interpreter.clone_into(&mut s.interpreter);
            *lock(&self.inner.process.python) = None;
        }
    }

    /// The trust store and the open project's folder, when both exist.
    fn trust_place(&self) -> Option<(ProjectTrustStore, ProjectDir)> {
        let data = self.inner.options.data_dir.as_ref()?;
        let dir = &self.inner.options.paths.as_ref()?.project_dir;
        Some((ProjectTrustStore::in_data_dir(data), ProjectDir::new(dir)))
    }

    /// The open project's trust (`project.trust_review`, the status chip):
    /// trusted, changed (with the files) or untrusted, the approvals that
    /// count, and the snapshot to trust if the user agrees. `None` without
    /// a data directory or a project folder.
    pub async fn project_trust(&self) -> Option<TrustReport> {
        let (store, dir) = self.trust_place()?;
        tokio::task::spawn_blocking(move || store.check(&dir))
            .await
            .ok()
    }

    /// Trusts the open project as `reviewed` showed it
    /// (`project.trust_all` with `commands`, `project.trust_without_commands`
    /// without). Trusting the reviewed snapshot, not a new one, means a file
    /// changed after the dialog shows as changed at the next check.
    pub async fn project_trust_set(
        &self,
        reviewed: FilesSnapshot,
        commands: bool,
    ) -> Result<(), String> {
        let (store, dir) = self
            .trust_place()
            .ok_or_else(|| "no project folder".to_owned())?;
        tokio::task::spawn_blocking(move || {
            let key = hexe_core::actions::ProjectKey::for_dir(&dir)?;
            store
                .trust(&key, &reviewed, commands)
                .map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())?
    }

    /// Forgets the open project's trust and its approvals
    /// (`project.untrust`).
    pub async fn project_untrust(&self) -> Result<(), String> {
        let (store, dir) = self
            .trust_place()
            .ok_or_else(|| "no project folder".to_owned())?;
        tokio::task::spawn_blocking(move || {
            let key = hexe_core::actions::ProjectKey::for_dir(&dir)?;
            store.untrust(&key).map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())?
    }

    /// Re-records the open project's command-bearing files after hexe's own
    /// UI changed them (a recipe or hook saved here). No effect on a project
    /// that is not trusted.
    pub async fn project_trust_own_change(&self) -> Result<bool, String> {
        let (store, dir) = self
            .trust_place()
            .ok_or_else(|| "no project folder".to_owned())?;
        tokio::task::spawn_blocking(move || {
            store.record_own_change(&dir).map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())?
    }

    /// Approves the command or code `hash` (the first-run confirmation's
    /// answer, from [`hexe_core::ops::process::ProcessError::NotApproved`]).
    pub async fn approve_process(&self, hash: String, remember: Remember) -> Result<(), String> {
        if !hexe_core::project::trust::is_sha256_tag(&hash) {
            return Err("not a command hash".into());
        }
        match remember {
            Remember::Once => {
                lock(&self.inner.process.session).insert(hash);
                Ok(())
            }
            Remember::Global => {
                let data = self
                    .inner
                    .options
                    .data_dir
                    .clone()
                    .ok_or_else(|| "no data folder".to_owned())?;
                tokio::task::spawn_blocking(move || {
                    ProjectTrustStore::in_data_dir(&data)
                        .approve(ApprovalScope::Global, &hash)
                        .map_err(|e| e.to_string())
                })
                .await
                .map_err(|e| e.to_string())?
            }
            Remember::Project => {
                let (store, dir) = self
                    .trust_place()
                    .ok_or_else(|| "no project folder".to_owned())?;
                tokio::task::spawn_blocking(move || {
                    let key = hexe_core::actions::ProjectKey::for_dir(&dir)?;
                    store
                        .approve(ApprovalScope::Project(&key), &hash)
                        .map_err(|e| e.to_string())
                })
                .await
                .map_err(|e| e.to_string())?
            }
        }
    }

    /// Where a python step's `script` resolves: `scripts/python/` beside
    /// `config.toml` (the recipe library's sibling).
    fn python_scripts_dir(&self) -> Option<PathBuf> {
        let recipes = self.inner.options.recipes_dir.as_ref()?;
        Some(recipes.parent()?.join(PYTHON_SCRIPTS_DIR))
    }

    /// The permit a bake runs under, built now (blocking work on the pool:
    /// the trust store, and the interpreter the first time).
    pub async fn process_permit(&self) -> Arc<ProcessPermit> {
        let settings = lock(&self.inner.process.settings).clone();
        let session = lock(&self.inner.process.session).clone();
        let cached = lock(&self.inner.process.python)
            .as_ref()
            .filter(|(for_, _)| *for_ == settings.interpreter)
            .map(|(_, p)| p.clone());
        let place = self.trust_place();
        let data = self.inner.options.data_dir.clone();
        let scripts_dir = self.python_scripts_dir();
        let interpreter = settings.interpreter.clone();
        let looked = tokio::task::spawn_blocking(move || {
            let python = cached.unwrap_or_else(|| {
                hexe_core::recipe::find_python(&interpreter, std::env::var_os("PATH").as_deref())
            });
            let mut approved = session;
            match (place, data) {
                (Some((store, dir)), _) => {
                    let report = store.check(&dir);
                    approved.extend(report.global_approved);
                    approved.extend(report.approved);
                }
                (None, Some(data)) => {
                    approved.extend(ProjectTrustStore::in_data_dir(&data).global_approved());
                }
                (None, None) => {}
            }
            (python, approved)
        })
        .await;
        let (python, approved) = match looked {
            Ok(v) => v,
            Err(e) => (Err(e.to_string()), BTreeSet::new()),
        };
        *lock(&self.inner.process.python) = Some((settings.interpreter.clone(), python.clone()));
        Arc::new(ProcessPermit {
            enabled: settings.enabled,
            approved,
            python,
            scripts_dir,
        })
    }

    /// Bakes `job` with process steps allowed (`transmuter.recipe.bake`,
    /// an explicit key press): like [`Self::recipe_run`], with the permit
    /// attached. The only run that may start a program.
    pub fn recipe_bake(&self, mut job: RecipeJob) -> RequestId {
        let engine = self.clone();
        self.recipe_run_after(async move {
            job.limits.process = Some(engine.process_permit().await);
            job
        })
    }
}

#[cfg(test)]
#[path = "process_steps_tests.rs"]
mod tests;
