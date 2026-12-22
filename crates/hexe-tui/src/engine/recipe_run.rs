//! Recipe bakes on the engine (TX-T8, `docs/ux/transmuter-recipe.md` §5):
//! a built recipe over its input, run on tokio's blocking pool, off the UI
//! thread, answered with one [`EngineNotice::RecipeBaked`] tagged with the
//! request id.
//!
//! The Transmuter's recipe view runs a bake inline when it fits the inline
//! budget ([`hexe_core::recipe::BuiltRecipe::run_inline`]); everything else
//! comes here. One bake is in flight per view (latest wins); a superseded
//! bake is cancelled through its id, and the engine's shutdown cancels
//! every bake. The notice carries the run's report and its output bytes
//! (what the Output pane shows), nothing else.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex, PoisonError};
use std::time::{Duration, Instant};

use std::path::PathBuf;

use hexe_core::ops::magic::{self, MagicOptions, MagicReport};
use hexe_core::ops::OpCx;
use hexe_core::recipe::{
    BuiltRecipe, FileStamp, LibraryScan, Profile, Recipe, RunLimits, RunOutput, RunStatus,
    SaveMode, Secrets,
};

use super::{EngineHandle, EngineNotice, RequestId};

/// How long one off-thread bake may run before it stops as `timed out`
/// (the workbench profile allows a deadline; payload runs never have one).
pub const BAKE_DEADLINE: Duration = Duration::from_secs(30);

/// One bake for the blocking pool.
#[derive(Debug, Clone)]
pub struct RecipeJob {
    /// The recipe, built for [`hexe_core::recipe::Profile::Workbench`].
    pub recipe: Arc<BuiltRecipe>,
    /// The input bytes.
    pub input: Arc<Vec<u8>>,
    /// Preview limits (`stop_after`, `focus`); the cancel flag and the
    /// deadline are set by the engine.
    pub limits: RunLimits,
}

impl RecipeJob {
    /// Runs the job here (the blocking pool's side, and tests).
    pub fn run(&self, cancel: Arc<AtomicBool>) -> RunOutput {
        let limits = RunLimits {
            cancel: Some(cancel),
            deadline: Some(Instant::now() + BAKE_DEADLINE),
            ..self.limits.clone()
        };
        self.recipe.run(&self.input, &limits)
    }
}

/// The running bakes, by id, so one can be cancelled.
#[derive(Default)]
pub(super) struct Bakes {
    flags: StdMutex<HashMap<RequestId, Arc<AtomicBool>>>,
}

impl Bakes {
    fn insert(&self, id: RequestId, flag: Arc<AtomicBool>) {
        self.lock().insert(id, flag);
    }

    fn remove(&self, id: RequestId) {
        self.lock().remove(&id);
    }

    /// Cancels bake `id` if it still runs.
    fn cancel(&self, id: RequestId) {
        if let Some(f) = self.lock().get(&id) {
            f.store(true, Ordering::Relaxed);
        }
    }

    /// Cancels every running bake (engine shutdown).
    pub(super) fn cancel_all(&self) {
        for f in self.lock().values() {
            f.store(true, Ordering::Relaxed);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<RequestId, Arc<AtomicBool>>> {
        self.flags.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl EngineHandle {
    /// Bakes `job` on the blocking pool and answers with
    /// [`EngineNotice::RecipeBaked`] tagged with the returned id. Never
    /// blocks the caller. A cancelled bake still answers (its status says
    /// `cancelled`).
    pub fn recipe_run(&self, mut job: RecipeJob) -> RequestId {
        // Only `recipe_bake` may run a process step.
        job.limits.process = None;
        self.recipe_run_after(std::future::ready(job))
    }

    /// [`Self::recipe_run`] of the job `job` resolves to (the bake's permit
    /// is looked up first, off the caller's thread).
    pub(super) fn recipe_run_after(
        &self,
        job: impl std::future::Future<Output = RecipeJob> + Send + 'static,
    ) -> RequestId {
        let id = self.next_request();
        let inner = self.inner.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        inner.bakes.insert(id, cancel.clone());
        tokio::spawn(async move {
            let job = job.await;
            let result = tokio::task::spawn_blocking(move || job.run(cancel))
                .await
                .map(Box::new)
                .map_err(|e| e.to_string());
            inner.bakes.remove(id);
            inner
                .ui
                .deliver(EngineNotice::RecipeBaked {
                    request: id,
                    result,
                })
                .await;
        });
        id
    }

    /// Cancels the running bake `id` (it stops at its next check and still
    /// answers, as cancelled).
    pub fn recipe_cancel(&self, id: RequestId) {
        self.inner.bakes.cancel(id);
    }

    /// Runs a Magic search (TX-T17) on the blocking pool and answers with
    /// [`EngineNotice::MagicSuggested`] tagged with the returned id. Never
    /// blocks the caller; [`recipe_cancel`](Self::recipe_cancel) stops it.
    pub fn recipe_magic(&self, job: MagicJob) -> RequestId {
        let id = self.next_request();
        let inner = self.inner.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        inner.bakes.insert(id, cancel.clone());
        tokio::spawn(async move {
            let result = tokio::task::spawn_blocking(move || job.run(cancel))
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map(Box::new));
            inner.bakes.remove(id);
            inner
                .ui
                .deliver(EngineNotice::MagicSuggested {
                    request: id,
                    result,
                })
                .await;
        });
        id
    }
}

/// One Magic search for the blocking pool (TX-T17, design §16): the recipe
/// is run up to the insertion point first, then the search runs on those
/// bytes.
#[derive(Debug, Clone)]
pub struct MagicJob {
    /// The recipe (built for the workbench) whose first steps make the
    /// bytes searched; `None`: the input itself.
    pub recipe: Option<Arc<BuiltRecipe>>,
    /// The recipe view's input.
    pub input: Arc<Vec<u8>>,
    /// Run the recipe as if it ended after this many steps (`None`: all).
    pub stop_after: Option<usize>,
    /// How to search.
    pub options: MagicOptions,
}

impl MagicJob {
    /// Runs the job here (the blocking pool's side, and tests). The error
    /// is a sentence for the overlay.
    pub fn run(&self, cancel: Arc<AtomicBool>) -> Result<MagicReport, String> {
        let deadline = Instant::now() + BAKE_DEADLINE;
        let data: Vec<u8> = match &self.recipe {
            None => self.input.to_vec(),
            Some(recipe) => {
                let limits = RunLimits {
                    cancel: Some(cancel.clone()),
                    deadline: Some(deadline),
                    stop_after: self.stop_after,
                    ..RunLimits::default()
                };
                let out = recipe.run(&self.input, &limits);
                if !out.status.is_complete() {
                    return Err(match out.status {
                        RunStatus::Cancelled { .. } => "cancelled".to_owned(),
                        other => format!(
                            "the steps above fail · {}",
                            hexe_core::recipe::RunFailure(other)
                        ),
                    });
                }
                out.output
            }
        };
        let cx = OpCx {
            limit: hexe_core::ops::MAX_OUTPUT,
            cancel: &cancel,
            deadline: Some(deadline),
            memory: Profile::Workbench.budgets().memory,
        };
        magic::search(&data, &self.options, &cx).map_err(|e| e.to_string())
    }
}

/// A recipe-library operation (TX-T8 §6): disk work, so it runs on the
/// blocking pool and answers with [`EngineNotice::RecipeLibrary`].
#[derive(Debug, Clone)]
pub enum LibraryOp {
    /// List the library folder.
    Scan,
    /// Read the saved recipe of library name `name` now (TX-T9: an armed
    /// insertion recipe is read when the check fires, never from a list).
    Resolve {
        /// The library name (file stem).
        name: String,
    },
    /// Read every valid recipe of the library, for the selection and
    /// payload pickers (TX-T9).
    Shelf,
    /// Read and validate a library file (Open…).
    Load {
        /// The file.
        path: PathBuf,
    },
    /// Write `recipe` into the library as `file_name` (secrets stored, 0600).
    Save {
        /// The recipe.
        recipe: Box<Recipe>,
        /// The file name in the library; `None` is the one the recipe's
        /// name gives (`slug(name).toml`). Never renamed: a clash under
        /// `CreateNew` is [`SaveFailure::Exists`].
        file_name: Option<String>,
        /// Create or replace.
        mode: SaveMode,
    },
    /// Write `recipe` to a file outside the library (Export…).
    Export {
        /// Where, as typed (`~` expanded by the engine).
        path: String,
        /// The recipe.
        recipe: Box<Recipe>,
        /// Keep the secrets (the operator's explicit choice).
        secrets: Secrets,
    },
    /// Read any recipe file (Import… of a path).
    Import {
        /// The file, as typed (`~` expanded by the engine).
        path: String,
    },
}

/// The answer to a [`LibraryOp`]; every error is the core's text.
#[derive(Debug, Clone)]
pub enum LibraryReply {
    /// The folder's files (or why it could not be read).
    Scanned(Result<LibraryScan, String>),
    /// The recipe read, its stamp and its file name.
    Loaded(Result<(Recipe, FileStamp, String), String>),
    /// Saved: the file name and the new stamp.
    Saved(Result<(String, FileStamp), SaveFailure>),
    /// Exported to this path.
    Exported(Result<PathBuf, String>),
    /// The recipe read from the file.
    Imported(Result<Recipe, String>),
    /// The library's valid recipes (or why the folder could not be read).
    Shelf(Result<Vec<hexe_core::recipe::ShelfRecipe>, String>),
    /// The recipe [`LibraryOp::Resolve`] read, or why there is none.
    Resolved(Result<Recipe, String>),
}

/// Why a save wrote nothing: the two cases the recipe view words itself,
/// else the core's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveFailure {
    /// A file of that name is in the library (`CreateNew`).
    Exists,
    /// The file changed on disk since it was opened or saved.
    ChangedOnDisk,
    /// Anything else, as the core says it.
    Other(String),
}

/// Saves into the library folder `dir`, as `file_name` or the file name the
/// recipe's name gives; never under another name.
fn save_into(
    dir: &std::path::Path,
    recipe: &Recipe,
    file_name: Option<String>,
    mode: SaveMode,
) -> Result<(String, FileStamp), SaveFailure> {
    use hexe_core::recipe::LibraryError;
    let file = file_name.unwrap_or_else(|| hexe_core::recipe::file_name_for(&recipe.name));
    hexe_core::recipe::save(dir, &file, recipe, mode)
        .map(|stamp| (file, stamp))
        .map_err(|e| match e {
            LibraryError::Exists(_) => SaveFailure::Exists,
            LibraryError::ChangedOnDisk(_) => SaveFailure::ChangedOnDisk,
            other => SaveFailure::Other(other.to_string()),
        })
}

fn run_library(dir: Option<PathBuf>, op: LibraryOp) -> LibraryReply {
    use hexe_core::recipe as r;
    let no_dir = || "no recipe library (no config folder)".to_owned();
    match op {
        LibraryOp::Scan => LibraryReply::Scanned(
            dir.ok_or_else(no_dir)
                .and_then(|d| r::scan(&d).map_err(|e| e.to_string())),
        ),
        LibraryOp::Resolve { name } => {
            use hexe_core::scanner::{DirRecipeResolver, NoRecipeResolver, RecipeResolver};
            LibraryReply::Resolved(match dir {
                Some(d) => DirRecipeResolver::new(d).resolve(&name),
                None => NoRecipeResolver.resolve(&name),
            })
        }
        LibraryOp::Shelf => LibraryReply::Shelf(match dir {
            // No library folder: nothing saved, not an error.
            None => Ok(Vec::new()),
            Some(d) => r::shelf(&d).map_err(|e| e.to_string()),
        }),
        LibraryOp::Load { path } => LibraryReply::Loaded(
            r::load(&path)
                .map(|(recipe, stamp)| {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    (recipe, stamp, name)
                })
                .map_err(|e| e.to_string()),
        ),
        LibraryOp::Save {
            recipe,
            file_name,
            mode,
        } => LibraryReply::Saved(
            dir.ok_or_else(|| SaveFailure::Other(no_dir()))
                .and_then(|d| save_into(&d, &recipe, file_name, mode)),
        ),
        LibraryOp::Export {
            path,
            recipe,
            secrets,
        } => {
            let path = super::scope_file::expand_home(&path);
            LibraryReply::Exported(
                r::export_with(
                    &path,
                    &recipe,
                    &hexe_core::ops::OpRegistry::installed(),
                    false,
                    secrets,
                )
                .map(|()| path)
                // The path is in the field already; the reason is what
                // matters, with the way out (QA-TX8-T9).
                .map_err(|e| match e {
                    hexe_core::recipe::LibraryError::Exists(_) => {
                        "the file already exists · give another name".to_owned()
                    }
                    other => other.to_string(),
                }),
            )
        }
        LibraryOp::Import { path } => {
            let path = super::scope_file::expand_home(&path);
            LibraryReply::Imported(r::import(&path).map_err(|e| e.to_string()))
        }
    }
}

impl EngineHandle {
    /// Runs `op` on the recipe library (the project's `recipes/` folder)
    /// on the blocking pool; the answer arrives as
    /// [`EngineNotice::RecipeLibrary`] with the returned id.
    pub fn recipe_library(&self, op: LibraryOp) -> RequestId {
        let request = self.next_request();
        let dir = self.inner.options.recipes_dir.clone();
        let ui = self.inner.ui.clone();
        tokio::spawn(async move {
            let reply = tokio::task::spawn_blocking(move || run_library(dir, op))
                .await
                .unwrap_or_else(|e| LibraryReply::Scanned(Err(e.to_string())));
            ui.deliver(EngineNotice::RecipeLibrary {
                request,
                reply: Box::new(reply),
            })
            .await;
        });
        request
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use hexe_core::ops::OpRegistry;
    use hexe_core::recipe::{Profile, Recipe, RecipeOp, RunLimits, RunOutput, RunStatus};
    use serde_json::json;

    use super::RecipeJob;
    use crate::engine::{EngineNotice, RequestId};
    use crate::testkit::engine::RealEngine;

    fn job(ops: &[(&str, serde_json::Value)], input: &[u8]) -> RecipeJob {
        let mut r = Recipe::new("t");
        for (id, args) in ops {
            r.operations.push(RecipeOp::new(id).with_args(args.clone()));
        }
        let built = match r.build(OpRegistry::builtin(), Profile::Workbench) {
            Ok(b) => b,
            Err(e) => panic!("{e}"),
        };
        RecipeJob {
            recipe: Arc::new(built),
            input: Arc::new(input.to_vec()),
            limits: RunLimits::default(),
        }
    }

    async fn baked(rig: &mut RealEngine, id: RequestId) -> Result<Box<RunOutput>, String> {
        let notice = rig
            .wait_for(
                "a bake",
                |n| matches!(n, EngineNotice::RecipeBaked { request, .. } if *request == id),
            )
            .await;
        match notice {
            EngineNotice::RecipeBaked { result, .. } => result,
            other => panic!("no reply: {other:?}"),
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_bake_answers_with_its_report_and_output() {
        let mut rig = RealEngine::start().await;
        let id = rig.engine.handle().recipe_run(job(
            &[("base64-decode", json!({})), ("upper-case", json!({}))],
            b"aGk=",
        ));
        let out = baked(&mut rig, id).await.expect("ran");
        assert_eq!(out.status, RunStatus::Ran);
        assert_eq!(out.output, b"HI");
        assert_eq!(out.steps.len(), 2);
        rig.shutdown(Duration::from_secs(3)).await;
    }

    /// TX-T17: a Magic search runs the steps above the insertion point on
    /// the engine, then searches their output; the notice carries the
    /// report.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_magic_search_answers_with_its_report() {
        let mut rig = RealEngine::start().await;
        let j = job(
            &[("base64-decode", json!({}))],
            b"Njg2NTZjNmM2ZjIwNzc2ZjcyNmM2NA==",
        );
        let id = rig.engine.handle().recipe_magic(super::MagicJob {
            recipe: Some(j.recipe),
            input: j.input,
            stop_after: None,
            options: hexe_core::ops::magic::MagicOptions::default(),
        });
        let notice = rig
            .wait_for(
                "a Magic report",
                |n| matches!(n, EngineNotice::MagicSuggested { request, .. } if *request == id),
            )
            .await;
        let EngineNotice::MagicSuggested { result, .. } = notice else {
            panic!("no reply");
        };
        let report = result.expect("searched");
        let top = &report.candidates[0];
        assert_eq!(top.steps[0].op, "hex-decode");
        assert_eq!(top.preview, b"hello world");
        rig.shutdown(Duration::from_secs(3)).await;
    }

    #[test]
    fn a_magic_job_says_when_the_steps_above_fail_or_it_is_cancelled() {
        let j = job(&[("hex-decode", json!({}))], b"zz");
        let mj = super::MagicJob {
            recipe: Some(j.recipe.clone()),
            input: j.input.clone(),
            stop_after: Some(1),
            options: hexe_core::ops::magic::MagicOptions::default(),
        };
        let err = mj
            .run(Arc::new(std::sync::atomic::AtomicBool::new(false)))
            .expect_err("fails");
        assert!(
            err.starts_with("the steps above fail · step 1 (Hex decode)"),
            "{err}"
        );
        let none = super::MagicJob { recipe: None, ..mj };
        assert_eq!(
            none.run(Arc::new(std::sync::atomic::AtomicBool::new(true))),
            Err("cancelled".to_owned())
        );
    }

    #[test]
    fn a_set_cancel_flag_stops_the_run_before_its_first_step() {
        let j = job(&[("hex-encode", json!({}))], b"abc");
        let flag = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let out = j.run(flag);
        assert!(
            matches!(out.status, RunStatus::Cancelled { position: 1 }),
            "{:?}",
            out.status
        );
    }

    fn md5_recipe(name: &str) -> Recipe {
        let mut r = Recipe::new(name);
        r.operations.push(RecipeOp::new("md5"));
        r
    }

    /// QA TX-T8 #4: Save as onto a taken name is refused, never renamed.
    #[test]
    fn a_save_never_renames_and_a_clash_is_refused() {
        use super::{run_library, LibraryOp, LibraryReply, SaveFailure};
        use hexe_core::recipe::SaveMode;
        let tmp = tempfile::tempdir().expect("dir");
        let dir = tmp.path().join("recipes");
        let save = || {
            run_library(
                Some(dir.clone()),
                LibraryOp::Save {
                    recipe: Box::new(md5_recipe("prefs-dark")),
                    file_name: None,
                    mode: SaveMode::CreateNew,
                },
            )
        };
        match save() {
            LibraryReply::Saved(Ok((file, _))) => assert_eq!(file, "prefs-dark.toml"),
            other => panic!("{other:?}"),
        }
        match save() {
            LibraryReply::Saved(Err(e)) => assert_eq!(e, SaveFailure::Exists),
            other => panic!("{other:?}"),
        }
        let names: Vec<_> = std::fs::read_dir(&dir)
            .expect("dir")
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(names.len(), 1, "no prefs-dark-2.toml: {names:?}");
        // The library holds secrets: the file 0600, the folder 0700.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &std::path::Path| {
                std::fs::metadata(p).expect("meta").permissions().mode() & 0o777
            };
            assert_eq!(mode(&dir.join("prefs-dark.toml")), 0o600);
            assert_eq!(mode(&dir), 0o700);
        }
    }

    /// Export end to end: secrets withheld unless asked, the file readable
    /// back through Import.
    #[test]
    fn export_then_import_round_trips_and_withholds_secrets() {
        use super::{run_library, LibraryOp, LibraryReply};
        use hexe_core::recipe::Secrets;
        let tmp = tempfile::tempdir().expect("dir");
        let mut r = Recipe::new("keyed");
        r.operations
            .push(RecipeOp::new("hmac").with_args(json!({ "key": "6b" })));
        let path = tmp.path().join("out.toml");
        let path_s = path.to_string_lossy().into_owned();
        let exported = run_library(
            None,
            LibraryOp::Export {
                path: path_s.clone(),
                recipe: Box::new(r.clone()),
                secrets: Secrets::Strip,
            },
        );
        assert!(
            matches!(exported, LibraryReply::Exported(Ok(_))),
            "{exported:?}"
        );
        let text = std::fs::read_to_string(&path).expect("written");
        assert!(!text.contains("6b"), "{text}");
        match run_library(
            None,
            LibraryOp::Import {
                path: path_s.clone(),
            },
        ) {
            LibraryReply::Imported(Ok(back)) => {
                assert_eq!(back.name, "keyed");
                assert_eq!(back.missing_arguments(OpRegistry::builtin()).len(), 1);
            }
            other => panic!("{other:?}"),
        }
        // An existing file is never replaced.
        let again = run_library(
            None,
            LibraryOp::Export {
                path: path_s,
                recipe: Box::new(r),
                secrets: Secrets::Include,
            },
        );
        match again {
            LibraryReply::Exported(Err(e)) => {
                assert_eq!(e, "the file already exists · give another name");
            }
            other => panic!("{other:?}"),
        }
    }

    /// A hostile library folder: garbage, an oversize file and a
    /// non-UTF-8 file name are listed or skipped, never a panic.
    #[test]
    fn a_hostile_library_folder_scans() {
        use super::{run_library, LibraryOp, LibraryReply};
        let tmp = tempfile::tempdir().expect("dir");
        let dir = tmp.path().join("recipes");
        std::fs::create_dir(&dir).expect("mkdir");
        std::fs::write(dir.join("garbage.toml"), b"\xff\xfe not toml [[").expect("w");
        std::fs::write(dir.join("big.toml"), vec![b'#'; 2 * 1024 * 1024]).expect("w");
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let odd = std::ffi::OsStr::from_bytes(b"odd-\xff.toml");
            std::fs::write(dir.join(odd), md5_recipe("x").to_toml()).expect("w");
        }
        match run_library(Some(dir), LibraryOp::Scan) {
            LibraryReply::Scanned(Ok(scan)) => {
                assert_eq!(scan.valid(), 0);
                assert_eq!(scan.unreadable(), 2, "{:?}", scan.entries);
            }
            other => panic!("{other:?}"),
        }
    }
}
