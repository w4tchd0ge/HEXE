//! The open project (V0): which project a run uses, opening and locking it
//! before the UI starts, the recent-projects list, `--list-projects`, and
//! restarting into another project.
//!
//! # Choosing the project
//!
//! `--project <name|path>`: an argument with a path separator, or starting
//! with `.` or `~`, is a path (used as-is, `~` expanded); anything else is a
//! name under `<data>/projects/`. Without the flag hexe opens the project
//! opened last (`<data>/recent-projects.toml`) if it still has a manifest,
//! else `default`. A missing project is created; see
//! [`hexe_core::project`] for adoption, refusal and the lock.
//!
//! # Switching projects in the app
//!
//! Decision: **switching restarts hexe** (re-exec) instead of swapping the
//! engine in place. Every tool holds state derived from the project (the
//! history table, site map, Recast tabs, Ritual attacks, Oracle
//! hits, scope); a hot switch would have to reset all of them consistently,
//! touching every tool. The restart reuses the tested quit path instead:
//! the engine shuts down (history flushed, Recast saved, attacks stopped),
//! the terminal guard restores the terminal (rule 6), the project lock is
//! released, and the binary `exec`s itself with the same arguments and
//! `--project <dir>`. Before that the target is checked off the UI thread
//! (exists, is a hexe project, not open elsewhere) and the user confirms.
//! Off unix there is no `exec`: hexe exits and says how to start it.

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use hexe_core::project::{
    self, fsutil, temporary, OpenMode, OpenNote, Project, RecentProject, RecentProjects,
    SummaryState,
};

use crate::cli::{safe_path, safe_text};
use crate::engine::{DataPaths, ProjectRefusal};
use crate::project_picker::Target;

/// What `--project` names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    /// A project under `<data>/projects/`.
    Name(String),
    /// A directory anywhere.
    Path(PathBuf),
}

/// Tells a name from a path (see the module docs).
pub fn classify(arg: &OsStr) -> Choice {
    let lossy = arg.to_string_lossy();
    let pathy = lossy.contains('/')
        || lossy.contains(std::path::MAIN_SEPARATOR)
        || lossy.starts_with('.')
        || lossy.starts_with('~');
    match arg.to_str() {
        Some(s) if !pathy => Choice::Name(s.to_owned()),
        Some(s) => Choice::Path(crate::engine::scope_file::expand_home(s)),
        None => Choice::Path(PathBuf::from(arg)),
    }
}

/// A project hexe knows of (for the in-app pickers).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownProject {
    /// Its directory.
    pub path: PathBuf,
    /// Its name.
    pub name: String,
}

/// The open project as the UI shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectInfo {
    /// Its name (empty: no project, history in memory).
    pub name: String,
    /// Its directory.
    pub dir: Option<PathBuf>,
    /// Its id.
    pub id: Option<String>,
    /// Where named projects live (`None`: no data directory).
    pub root: Option<PathBuf>,
    /// Recently opened projects, newest first (this one included).
    pub recent: Vec<RecentProject>,
    /// Projects under [`Self::root`] at startup.
    pub known: Vec<KnownProject>,
    /// Things to tell the user once the UI is up.
    pub notes: Vec<String>,
    /// The open project is a temporary one (deleted on quit unless saved
    /// with Save project as…).
    pub temporary: bool,
    /// Where the user left it (`None`: not known, or never opened).
    pub left: Option<hexe_core::project::left::LeftOff>,
}

/// The project a run uses: held (locked) until dropped.
#[derive(Debug)]
pub struct Session {
    /// The open project (`None` without a data directory and `--project`).
    pub project: Option<Project>,
    /// Where the engine keeps its files.
    pub paths: Option<DataPaths>,
    /// What the UI shows.
    pub info: ProjectInfo,
}

/// The project's `[render]` override table (`[settings.render]` in the
/// manifest), for layering over the global `[render]` (R10). Empty when
/// there is no open project, no `[settings.render]`, or it is not a table.
pub fn render_override(project: Option<&Project>) -> toml::Table {
    project
        .and_then(|p| p.manifest().settings.get("render"))
        .and_then(toml::Value::as_table)
        .cloned()
        .unwrap_or_default()
}

/// What the open project sets for plugins (PC2, design D11):
/// `[settings.plugins.<key>]` in the manifest, one table per plugin config
/// key. Read only; nothing in hexe writes it. Empty when there is no open
/// project or no such table; an entry that is not a table is skipped.
pub fn plugins_override(project: Option<&Project>) -> Vec<(String, toml::Table)> {
    project
        .and_then(|p| p.manifest().settings.get("plugins"))
        .and_then(toml::Value::as_table)
        .map(|t| {
            t.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_table()?.clone())))
                .collect()
        })
        .unwrap_or_default()
}

/// Opens the project for this run (see the module docs). The error is a
/// one-line message for the terminal.
pub fn open_session(data_dir: Option<&Path>, choice: Option<&OsStr>) -> Result<Session, String> {
    let choice = choice.map(classify);
    let Some(data) = data_dir else {
        return match choice {
            None => Ok(Session {
                project: None,
                paths: None,
                info: ProjectInfo::default(),
            }),
            Some(Choice::Name(n)) => Err(format!(
                "--project {n}: a project name needs a data directory (--data-dir); give a path instead"
            )),
            // No data directory: the CA lives in the project.
            Some(Choice::Path(p)) => {
                let project = Project::open(&p, OpenMode::OpenOrCreate).map_err(|e| e.to_string())?;
                let paths = DataPaths::for_project(&project.dir().path().join("ca"), project.dir());
                let info = info_for(&project, None, Vec::new(), Vec::new());
                Ok(Session {
                    project: Some(project),
                    paths: Some(paths),
                    info,
                })
            }
        };
    };
    let root = make_root(data)?;
    let target = match choice {
        Some(Choice::Name(n)) => project::named(data, &n).map_err(|e| e.to_string())?,
        Some(Choice::Path(p)) => p,
        None => last_or_default(data),
    };
    let project = Project::open(&target, OpenMode::OpenOrCreate).map_err(|e| e.to_string())?;
    Ok(finish(data, root, project))
}

/// Opens a new temporary project under `data` (`--temp`, `[startup] mode
/// = "temporary"`, the prompt's Temporary row).
pub fn open_temporary(data: &Path) -> Result<Session, String> {
    let root = make_root(data)?;
    let project = temporary::create(data).map_err(|e| e.to_string())?;
    Ok(finish(data, root, project))
}

/// Opens a fresh **example project** under `data` (Q7: `--example`, or
/// the restart of `Open example project`): a temporary project with the
/// example marker, never added to the recent projects.
pub fn open_example(data: &Path) -> Result<Session, String> {
    let root = make_root(data)?;
    let project = temporary::create_example(data)
        .map_err(|e| format!("the example project could not be opened: {e}"))?;
    Ok(finish(data, root, project))
}

/// Opens what the startup prompt picked: `target` as it asks, or a new
/// temporary project. The refusal is worded by the prompt.
pub fn open_target(data: &Path, target: &Target) -> Result<Session, ProjectRefusal> {
    let other = |reason: String| ProjectRefusal::Other {
        path: target.path.clone(),
        reason,
    };
    let root = make_root(data).map_err(other)?;
    let project = if target.temporary {
        temporary::create(data).map_err(|e| ProjectRefusal::from_error(&target.path, &e))?
    } else {
        if target.parent_made_on_open {
            if let Some(parent) = target.path.parent() {
                fsutil::create_private_dir_all(parent)
                    .map_err(|e| other(format!("cannot create {}: {e}", parent.display())))?;
            }
        }
        Project::open(&target.path, target.mode)
            .map_err(|e| ProjectRefusal::from_error(&target.path, &e))?
    };
    Ok(finish(data, root, project))
}

/// The projects root under `data`, created owner-only.
fn make_root(data: &Path) -> Result<PathBuf, String> {
    let root = project::projects_root(data);
    fsutil::create_private_dir_all(&root)
        .map_err(|e| format!("cannot create {}: {e}", root.display()))?;
    Ok(root)
}

/// The recent projects of `data` (an unreadable list is a new one).
fn load_recent(data: &Path) -> RecentProjects {
    RecentProjects::load(data).unwrap_or_else(|e| {
        tracing::warn!(error = %e, "recent projects unreadable; starting a new list");
        RecentProjects::default()
    })
}

/// The project opened last if it still has a manifest, else `default`.
fn last_or_default(data: &Path) -> PathBuf {
    load_recent(data)
        .last
        .filter(|l| l.join(project::MANIFEST_FILE).is_file())
        .unwrap_or_else(|| project::projects_root(data).join(project::DEFAULT_PROJECT))
}

/// The projects under `root`, for the pickers.
fn known_projects(root: &Path) -> Vec<KnownProject> {
    match project::list(root) {
        Ok(all) => all
            .into_iter()
            .map(|s| KnownProject {
                name: match s.state {
                    SummaryState::Ok { name, .. } => name,
                    _ => s.dir_name,
                },
                path: s.path,
            })
            .collect(),
        Err(e) => {
            tracing::warn!(error = %e, "projects not listed");
            Vec::new()
        }
    }
}

/// The session for the opened `project`: remembered as recent unless it
/// is temporary (a temporary project is never offered again).
fn finish(data: &Path, root: PathBuf, project: Project) -> Session {
    // PT-L3.1: the trust store's upgrade list is taken before this project
    // joins the recent list; a project hexe just made here is trusted.
    let trust = hexe_core::project::trust::ProjectTrustStore::in_data_dir(data);
    trust.ensure_created();
    if project
        .notes()
        .iter()
        .any(|n| matches!(n, OpenNote::Created | OpenNote::Adopted))
    {
        if let Err(e) = trust.trust_created(project.dir()) {
            tracing::warn!(error = %e, "new project not recorded as trusted");
        }
    }
    let mut recent = load_recent(data);
    let is_temp = temporary::is_temporary(data, project.dir().path());
    if !is_temp {
        recent.touch(project.dir().path(), project.name());
        if let Err(e) = recent.save(data) {
            tracing::warn!(error = %e, "recent projects not saved");
        }
    }
    let known = known_projects(&root);
    let paths = DataPaths::for_project(&data.join("ca"), project.dir());
    let mut info = info_for(&project, Some(root), recent.projects, known);
    info.temporary = is_temp;
    Session {
        project: Some(project),
        paths: Some(paths),
        info,
    }
}

/// What the startup prompt offers: the recent and known projects of
/// `data`, with no project open. Reads only (call it off the UI thread).
pub fn prompt_info(data: &Path) -> ProjectInfo {
    let root = project::projects_root(data);
    ProjectInfo {
        recent: load_recent(data)
            .projects
            .into_iter()
            .filter(|r| !temporary::is_temporary(data, &r.path))
            .collect(),
        known: known_projects(&root),
        root: Some(root),
        ..ProjectInfo::default()
    }
}

/// Deletes `session`'s project if it is a temporary one of `data` (a
/// normal quit or a switch); keeps (and logs) it on failure, for the next
/// start's sweep. Blocking: call it after the UI is gone.
pub fn discard_if_temporary(session: Session, data: Option<&Path>) {
    let (Some(project), Some(data)) = (session.project, data) else {
        return;
    };
    if !temporary::is_temporary(data, project.dir().path()) {
        return;
    }
    let dir = project.dir().path().to_path_buf();
    match temporary::discard(project, data) {
        Ok(()) => tracing::info!(dir = %dir.display(), "temporary project deleted"),
        Err(e) => tracing::warn!(error = %e, "temporary project not deleted"),
    }
}

/// Deletes temporary projects a crash left behind (see
/// [`temporary::sweep_keeping`]) on the blocking pool, keeping `keep`
/// (the open one, and the example project's way back, QA-1903). Logs what it did; never blocks the caller.
pub fn spawn_sweep(data: PathBuf, keep: Vec<PathBuf>) {
    tokio::task::spawn_blocking(move || {
        let keep: Vec<&Path> = keep.iter().map(PathBuf::as_path).collect();
        let report = temporary::sweep_keeping(&data, &keep, std::time::SystemTime::now());
        for dir in &report.removed {
            tracing::info!(dir = %dir.display(), "old temporary project deleted");
        }
        for (dir, why) in &report.kept {
            tracing::debug!(dir = %dir.display(), why, "temporary project kept");
        }
    });
}

/// Startup note: the manifest was unreadable and set aside, its id kept.
const SET_ASIDE_ID_KEPT: &str = "Unreadable project.toml set aside · id kept";
/// Startup note: the manifest was unreadable and set aside, a new id made.
const SET_ASIDE_NEW_ID: &str = "Unreadable project.toml set aside · new id";

fn info_for(
    project: &Project,
    root: Option<PathBuf>,
    recent: Vec<RecentProject>,
    known: Vec<KnownProject>,
) -> ProjectInfo {
    let notes = project
        .notes()
        .iter()
        .filter_map(|n| match n {
            OpenNote::Created | OpenNote::Migrated(_) => None,
            OpenNote::Adopted => Some(format!("Project {} upgraded · id created", project.name())),
            // ≤44 cells, the part that differs last (UX V0-1); the `.bad`
            // file name is in the log line below.
            OpenNote::ManifestSetAside { id_kept: true, .. } => Some(SET_ASIDE_ID_KEPT.to_owned()),
            OpenNote::ManifestSetAside { id_kept: false, .. } => Some(SET_ASIDE_NEW_ID.to_owned()),
            OpenNote::Tightened(_) => None,
        })
        .collect();
    for n in project.notes() {
        tracing::info!(note = ?n, "project");
    }
    ProjectInfo {
        name: project.name().to_owned(),
        dir: Some(project.dir().path().to_path_buf()),
        id: Some(project.id().to_string()),
        root,
        recent,
        known,
        notes,
        temporary: false,
        // Before the UI: a small read.
        left: hexe_core::project::left::load(&project.dir().left_file()),
    }
}

/// `--list-projects` with no project: what a first start really offers.
const NONE_YET: &str = "none yet · run hexe and type a name, or hexe --project <name>";

/// Prints `--list-projects`: every project under `<data>/projects/` and
/// recent ones elsewhere, the last opened marked `*`. Every name, path and
/// message is escaped for the terminal ([`safe_text`], QA-65): folder
/// names and manifests come from the disk (a shared engagement folder).
pub fn print_list(data_dir: Option<&Path>, out: &mut impl Write) -> io::Result<()> {
    let Some(data) = data_dir else {
        writeln!(
            out,
            "no data directory (no home directory?); use --data-dir"
        )?;
        return Ok(());
    };
    let root = project::projects_root(data);
    let recent = RecentProjects::load(data).unwrap_or_default();
    let all = project::list(&root)?;
    writeln!(out, "Projects in {}:", safe_path(&root))?;
    if all.is_empty() {
        // CQ-8: no `default` is made on first start; the prompt offers a
        // temporary project or a typed name.
        writeln!(out, "  {NONE_YET}")?;
    }
    for s in &all {
        let last = if recent.last.as_deref() == Some(s.path.as_path()) {
            '*'
        } else {
            ' '
        };
        let state = match &s.state {
            SummaryState::Ok { name, id, created } => {
                let shown = if *name == s.dir_name {
                    String::new()
                } else {
                    format!(" \"{}\"", safe_text(name))
                };
                format!(
                    "{shown}  created {}  id {}",
                    safe_text(&created.to_string()),
                    safe_text(&id.to_string())
                )
            }
            SummaryState::Legacy => "  (from an earlier hexe; upgraded when opened)".to_owned(),
            SummaryState::Unreadable(e) => format!("  (unreadable: {})", safe_text(&e.to_string())),
        };
        let locked = match s.locked {
            Some(Some(pid)) => format!("  [open, pid {pid}]"),
            Some(None) => "  [open]".to_owned(),
            None => String::new(),
        };
        // The folder name byte-exact: `dir_name` is lossy.
        let dir = s
            .path
            .file_name()
            .map_or_else(|| safe_text(&s.dir_name), crate::cli::safe_os);
        writeln!(out, "{last} {dir}{state}{locked}")?;
    }
    let elsewhere: Vec<&RecentProject> = recent
        .projects
        .iter()
        .filter(|r| !r.path.starts_with(&root))
        .collect();
    if !elsewhere.is_empty() {
        writeln!(out, "\nRecent projects elsewhere:")?;
        for r in elsewhere {
            let last = if recent.last.as_deref() == Some(r.path.as_path()) {
                '*'
            } else {
                ' '
            };
            writeln!(
                out,
                "{last} {}  ({})",
                safe_path(&r.path),
                safe_text(&r.name)
            )?;
        }
    }
    writeln!(out, "\nOpen one with: hexe --project <name|path>")?;
    Ok(())
}

/// The arguments to restart with: `args` (after the program name) without
/// `--project`/`--list-projects`, then `--project <dir>`.
pub fn restart_args(args: &[OsString], dir: &Path) -> Vec<OsString> {
    let mut out = Vec::new();
    let mut skip_value = false;
    let mut keep_value = false;
    for a in args {
        if skip_value {
            skip_value = false;
            continue;
        }
        if keep_value {
            // The value of another flag, even if it reads `--project`
            // (the parser takes the next argument as the value).
            keep_value = false;
            out.push(a.clone());
            continue;
        }
        if a == "--project" {
            skip_value = true;
            continue;
        }
        if crate::cli::VALUE_FLAGS.iter().any(|f| a == *f) {
            keep_value = true;
            out.push(a.clone());
            continue;
        }
        let is_eq = a.to_str().map_or_else(
            || {
                #[cfg(unix)]
                {
                    use std::os::unix::ffi::OsStrExt;
                    a.as_bytes().starts_with(b"--project=")
                }
                #[cfg(not(unix))]
                false
            },
            |s| s.starts_with("--project="),
        );
        if is_eq || a == "--list-projects" || a == "--temp" || a == "--example" {
            continue;
        }
        out.push(a.clone());
    }
    out.push("--project".into());
    out.push(dir.as_os_str().to_owned());
    out
}

/// Replaces this process with hexe opened on `dir` (unix). Returns only
/// on failure, with the error. `previous` (the project being left) rides
/// along in [`SWITCHED_ENV`], so a restart that loses the lock after all
/// can say how to get back (QA-67).
///
/// `notice` (at most [`MAX_SWITCH_NOTICE`] chars) is toasted by the new
/// instance instead of `Opened project <name>`: `Saved project acme`, or
/// why Save project as… failed.
#[cfg(unix)]
pub fn exec_into(dir: &Path, previous: Option<&Path>, notice: Option<&SwitchNotice>) -> io::Error {
    use std::os::unix::process::CommandExt;
    let mut argv = std::env::args_os();
    let arg0 = argv.next().unwrap_or_else(|| "hexe".into());
    let args = restart_args(&argv.collect::<Vec<_>>(), dir);
    // /proc/self/exe is this very binary even if the file was replaced.
    let exe = if cfg!(target_os = "linux") && Path::new("/proc/self/exe").exists() {
        PathBuf::from("/proc/self/exe")
    } else {
        match std::env::current_exe() {
            Ok(p) => p,
            Err(e) => return e,
        }
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg0(arg0).args(args).env(
        SWITCHED_ENV,
        previous.map_or_else(OsString::new, |p| p.as_os_str().to_owned()),
    );
    match notice {
        Some(n) => cmd.env(NOTICE_ENV, n.encode()),
        None => cmd.env_remove(NOTICE_ENV),
    };
    // QA-1746: HEXE itself again keeps its settings, never a secret (the
    // key was taken from the environment at start; this is the second
    // layer).
    hexe_core::childenv::scrub_secrets(&mut cmd);
    cmd.exec()
}

/// Replaces this process with hexe opened on a fresh example project
/// (unix, Q7): the same arguments without `--project`/`--temp`, plus
/// `--example`. `previous` (the project being left, kept even when it is
/// temporary) rides along in [`SWITCHED_ENV`] as the way back; `tutorial`
/// in [`EXAMPLE_ENV`]. Returns only on failure.
#[cfg(unix)]
pub fn exec_example(previous: Option<&Path>, tutorial: bool) -> io::Error {
    use std::os::unix::process::CommandExt;
    let mut argv = std::env::args_os();
    let arg0 = argv.next().unwrap_or_else(|| "hexe".into());
    let args = example_args(&argv.collect::<Vec<_>>());
    let exe = if cfg!(target_os = "linux") && Path::new("/proc/self/exe").exists() {
        PathBuf::from("/proc/self/exe")
    } else {
        match std::env::current_exe() {
            Ok(p) => p,
            Err(e) => return e,
        }
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg0(arg0)
        .args(args)
        .env(
            SWITCHED_ENV,
            previous.map_or_else(OsString::new, |p| p.as_os_str().to_owned()),
        )
        .env(EXAMPLE_ENV, if tutorial { "tutorial" } else { "1" })
        .env_remove(NOTICE_ENV);
    hexe_core::childenv::scrub_secrets(&mut cmd);
    cmd.exec()
}

/// Off unix there is no `exec` (the app says `start hexe with --example`).
#[cfg(not(unix))]
pub fn exec_example(_previous: Option<&Path>, _tutorial: bool) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "restart is not supported here")
}

/// The arguments to restart into the example project with: `args` without
/// `--project`/`--list-projects`/`--temp`/`--example`, then `--example`.
pub fn example_args(args: &[OsString]) -> Vec<OsString> {
    let mut out = restart_args(args, Path::new(""));
    // `restart_args` ends with `--project <dir>`.
    out.truncate(out.len().saturating_sub(2));
    out.push("--example".into());
    out
}

/// Set by [`exec_example`]: this process is the example project, and with
/// `tutorial` the tutorial starts in it. Removed at once.
pub const EXAMPLE_ENV: &str = "HEXE_EXAMPLE";

/// How the example project was asked for by the restart (Q7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExampleMarker {
    /// Start the tutorial in it.
    pub tutorial: bool,
}

/// `Some` if [`EXAMPLE_ENV`] is set; clears it. Call first thing in
/// `main`, before any thread exists.
pub fn take_example_marker() -> Option<ExampleMarker> {
    let value = std::env::var_os(EXAMPLE_ENV)?;
    // Single-threaded here (start of `main`), so this is sound.
    std::env::remove_var(EXAMPLE_ENV);
    Some(ExampleMarker {
        tutorial: value == "tutorial",
    })
}

/// Set by [`exec_into`] with a [`SwitchNotice`]; removed like
/// [`SWITCHED_ENV`].
pub const NOTICE_ENV: &str = "HEXE_SWITCH_NOTICE";
/// Longest [`SwitchNotice`] text kept (chars).
pub const MAX_SWITCH_NOTICE: usize = 200;

/// What the restarted hexe toasts after a switch (Save project as…).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchNotice {
    /// The words (one line, cut to [`MAX_SWITCH_NOTICE`]).
    pub text: String,
    /// An error rather than news.
    pub error: bool,
}

impl SwitchNotice {
    fn encode(&self) -> String {
        let text: String = self.text.chars().take(MAX_SWITCH_NOTICE).collect();
        format!("{}:{text}", if self.error { 'e' } else { 'i' })
    }

    /// Reads [`Self::encode`]'s form; anything else is no notice. The text
    /// is shown sanitized by the toast.
    fn decode(s: &str) -> Option<Self> {
        let (kind, text) = s.split_once(':')?;
        let error = match kind {
            "e" => true,
            "i" => false,
            _ => return None,
        };
        let text: String = text
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_SWITCH_NOTICE)
            .collect();
        (!text.is_empty()).then_some(Self { text, error })
    }
}

/// Set by [`exec_into`] for the restarted hexe, which then says which
/// project it opened; removed at once so tools it runs never see it. Its
/// value is the directory of the project switched away from (empty: none).
pub const SWITCHED_ENV: &str = "HEXE_SWITCHED_PROJECT";

/// This process is the restart of an in-app switch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Switched {
    /// The project the switch left (the way back).
    pub previous: Option<PathBuf>,
    /// What to toast instead of `Opened project <name>`.
    pub notice: Option<SwitchNotice>,
}

/// `Some` if this process is the restart of an in-app switch; clears the
/// marker. Call first thing in `main`, before any thread exists.
pub fn take_switched_marker() -> Option<Switched> {
    let notice = std::env::var_os(NOTICE_ENV);
    // Single-threaded here (start of `main`), so this is sound.
    std::env::remove_var(NOTICE_ENV);
    let value = std::env::var_os(SWITCHED_ENV)?;
    std::env::remove_var(SWITCHED_ENV);
    Some(Switched {
        previous: (!value.is_empty()).then(|| PathBuf::from(value)),
        notice: notice
            .as_deref()
            .and_then(OsStr::to_str)
            .and_then(SwitchNotice::decode),
    })
}

/// Off unix there is no `exec`: the caller tells the user how to restart.
#[cfg(not(unix))]
pub fn exec_into(
    _dir: &Path,
    _previous: Option<&Path>,
    _notice: Option<&SwitchNotice>,
) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "restart is not supported here")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_notices_round_trip_and_garbage_is_none() {
        let n = SwitchNotice {
            text: "Saved project acme".into(),
            error: false,
        };
        assert_eq!(SwitchNotice::decode(&n.encode()), Some(n));
        let e = SwitchNotice {
            text: "x".repeat(500),
            error: true,
        };
        let back = SwitchNotice::decode(&e.encode());
        assert_eq!(back.map(|b| (b.text.len(), b.error)), Some((200, true)));
        assert_eq!(SwitchNotice::decode("bogus"), None);
        assert_eq!(SwitchNotice::decode("x:hi"), None);
        assert_eq!(SwitchNotice::decode("i:"), None);
        assert_eq!(
            SwitchNotice::decode("i:a\u{1b}[2Jb").map(|n| n.text),
            Some("a[2Jb".into())
        );
    }

    #[test]
    fn example_args_drop_the_project_and_add_example() {
        let args: Vec<OsString> = ["--debug", "--project", "old", "--temp", "--data-dir=/d"]
            .iter()
            .map(OsString::from)
            .collect();
        let got = example_args(&args);
        let want: Vec<OsString> = ["--debug", "--data-dir=/d", "--example"]
            .iter()
            .map(OsString::from)
            .collect();
        assert_eq!(got, want);
        assert!(matches!(
            crate::cli::parse(got.clone()),
            Ok(crate::cli::Invocation::Run(o)) if o.example && o.project.is_none()
        ));
        // Leaving: `--example` goes, `--project` comes.
        let back = restart_args(&got, Path::new("/p/mine"));
        let want: Vec<OsString> = ["--debug", "--data-dir=/d", "--project", "/p/mine"]
            .iter()
            .map(OsString::from)
            .collect();
        assert_eq!(back, want);
        // Twice in a row stays one `--example`.
        assert_eq!(example_args(&got), got);
    }

    #[test]
    fn an_example_session_is_temporary_marked_and_not_recent() -> Result<(), String> {
        let data = tempfile::tempdir().map_err(|e| e.to_string())?;
        drop(open_session(Some(data.path()), Some(OsStr::new("mine")))?);
        let s = open_example(data.path())?;
        assert!(s.info.temporary);
        assert_eq!(s.info.name, "example");
        assert!(s
            .project
            .as_ref()
            .is_some_and(|p| p.manifest().is_example()));
        let recent = RecentProjects::load(data.path()).map_err(|e| e.to_string())?;
        assert_eq!(recent.last, Some(data.path().join("projects/mine")));
        let dir = s.info.dir.clone().ok_or("no dir")?;
        discard_if_temporary(s, Some(data.path()));
        assert!(!dir.exists());
        Ok(())
    }

    #[test]
    fn names_and_paths_are_told_apart() {
        assert_eq!(classify(OsStr::new("acme")), Choice::Name("acme".into()));
        assert_eq!(
            classify(OsStr::new("./acme")),
            Choice::Path(PathBuf::from("./acme"))
        );
        assert_eq!(
            classify(OsStr::new("/srv/p")),
            Choice::Path(PathBuf::from("/srv/p"))
        );
        assert!(matches!(classify(OsStr::new("~/p")), Choice::Path(_)));
        // A bad name stays a name: opening it says why.
        assert_eq!(classify(OsStr::new("a b")), Choice::Name("a b".into()));
    }

    #[test]
    fn restart_args_replace_the_project() {
        let args: Vec<OsString> = [
            "--debug",
            "--project",
            "old",
            "--data-dir=/d",
            "--project=x",
            "--list-projects",
            "--temp",
        ]
        .iter()
        .map(OsString::from)
        .collect();
        let got = restart_args(&args, Path::new("/p/new"));
        let want: Vec<OsString> = ["--debug", "--data-dir=/d", "--project", "/p/new"]
            .iter()
            .map(OsString::from)
            .collect();
        assert_eq!(got, want);
        // QA V0: a value that reads like `--project` belongs to its flag
        // (the parser does the same); `--data-dir` survives in both forms.
        let args: Vec<OsString> = ["--log-dir", "--project", "--data-dir", "/d", "--project=a"]
            .iter()
            .map(OsString::from)
            .collect();
        let got = restart_args(&args, Path::new("/p/new"));
        let want: Vec<OsString> = [
            "--log-dir",
            "--project",
            "--data-dir",
            "/d",
            "--project",
            "/p/new",
        ]
        .iter()
        .map(OsString::from)
        .collect();
        assert_eq!(got, want);
        assert!(matches!(
            crate::cli::parse(got),
            Ok(crate::cli::Invocation::Run(o))
                if o.project.as_deref() == Some(Path::new("/p/new"))
                    && o.data_dir.as_deref() == Some(Path::new("/d"))
                    && o.log_dir.as_deref() == Some(Path::new("--project"))
        ));
    }

    #[test]
    fn a_session_opens_default_then_remembers_the_last() -> Result<(), String> {
        let data = tempfile::tempdir().map_err(|e| e.to_string())?;
        let s = open_session(Some(data.path()), None)?;
        assert_eq!(s.info.name, "default");
        let paths = s.paths.clone().ok_or("no paths")?;
        assert_eq!(paths.ca_dir, data.path().join("ca"));
        assert_eq!(
            paths.recast_file,
            data.path().join("projects/default/recast.json")
        );
        drop(s);
        let s = open_session(Some(data.path()), Some(OsStr::new("acme")))?;
        assert_eq!(s.info.name, "acme");
        assert_eq!(s.info.recent.len(), 2);
        assert_eq!(s.info.known.len(), 2);
        drop(s);
        // No flag: the last one opened.
        let s = open_session(Some(data.path()), None)?;
        assert_eq!(s.info.name, "acme");
        // A second session on the same project is refused.
        let err = open_session(Some(data.path()), Some(OsStr::new("acme"))).err();
        assert!(err.is_some_and(|e| e.contains("open in another hexe")));
        drop(s);
        let bad = open_session(Some(data.path()), Some(OsStr::new("a b"))).err();
        assert!(bad.is_some_and(|e| e.contains("not a valid project name")));
        Ok(())
    }

    #[test]
    fn a_temporary_session_is_never_recent_and_is_deleted_on_quit() -> Result<(), String> {
        let data = tempfile::tempdir().map_err(|e| e.to_string())?;
        drop(open_session(Some(data.path()), Some(OsStr::new("acme")))?);
        let s = open_temporary(data.path())?;
        assert!(s.info.temporary);
        assert_eq!(s.info.name, "temporary");
        let dir = s.info.dir.clone().ok_or("no dir")?;
        assert!(dir.starts_with(data.path().join("temporary")));
        // Not remembered: the prompt and `last` never offer it.
        let recent = RecentProjects::load(data.path()).map_err(|e| e.to_string())?;
        assert!(recent.projects.iter().all(|r| r.path != dir));
        assert_eq!(recent.last, Some(data.path().join("projects/acme")));
        assert_eq!(prompt_info(data.path()).recent.len(), 1);
        discard_if_temporary(s, Some(data.path()));
        assert!(!dir.exists());
        // A real project is never deleted.
        let s = open_session(Some(data.path()), Some(OsStr::new("acme")))?;
        discard_if_temporary(s, Some(data.path()));
        assert!(data.path().join("projects/acme/project.toml").is_file());
        Ok(())
    }

    #[test]
    fn open_target_opens_creates_or_refuses_by_kind() -> Result<(), String> {
        let data = tempfile::tempdir().map_err(|e| e.to_string())?;
        let root = project::projects_root(data.path());
        let target = |path: PathBuf, mode, temporary| Target {
            label: "x".into(),
            path,
            mode,
            parent_made_on_open: true,
            temporary,
        };
        // Open of a missing project is refused, by kind.
        let r = open_target(
            data.path(),
            &target(root.join("nope"), OpenMode::Open, false),
        );
        assert!(matches!(r, Err(ProjectRefusal::NotFound(_))));
        let s = open_target(
            data.path(),
            &target(root.join("beta"), OpenMode::Create, false),
        )
        .map_err(|e| format!("{e:?}"))?;
        assert_eq!(s.info.name, "beta");
        assert!(!s.info.temporary);
        // Open elsewhere: locked.
        let r = open_target(
            data.path(),
            &target(root.join("beta"), OpenMode::Open, false),
        );
        assert!(matches!(r, Err(ProjectRefusal::Locked(_))));
        drop(s);
        let t = open_target(data.path(), &target(PathBuf::new(), OpenMode::Create, true))
            .map_err(|e| format!("{e:?}"))?;
        assert!(t.info.temporary);
        // Reopened by path (`--project`, a failed save), still temporary.
        let dir = t.info.dir.clone().ok_or("no dir")?;
        drop(t);
        let again = open_session(Some(data.path()), Some(dir.as_os_str()))?;
        assert!(again.info.temporary);
        Ok(())
    }

    #[test]
    fn a_legacy_default_is_migrated_and_said_once() -> Result<(), String> {
        let data = tempfile::tempdir().map_err(|e| e.to_string())?;
        let dir = data.path().join("projects/default");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("scope.toml"), "").map_err(|e| e.to_string())?;
        let s = open_session(Some(data.path()), None)?;
        assert_eq!(s.info.notes, ["Project default upgraded · id created"]);
        let id = s.info.id.clone();
        drop(s);
        let s = open_session(Some(data.path()), None)?;
        assert!(s.info.notes.is_empty());
        assert_eq!(s.info.id, id);
        Ok(())
    }

    #[test]
    fn an_empty_listing_says_what_a_first_start_does() -> Result<(), String> {
        // CQ-8 (a): it promised a `default` project nothing ever creates.
        let data = tempfile::tempdir().map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        print_list(Some(data.path()), &mut out).map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out);
        assert!(
            text.contains("none yet · run hexe and type a name, or hexe --project <name>"),
            "{text}"
        );
        assert!(!text.contains("default"), "{text}");
        // And `--project <name>` does create it.
        drop(open_session(Some(data.path()), Some(OsStr::new("acme")))?);
        let mut out = Vec::new();
        print_list(Some(data.path()), &mut out).map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("acme"), "{text}");
        assert!(!text.contains("none yet"), "{text}");
        Ok(())
    }

    #[test]
    fn listing_marks_the_last_and_open_projects() -> Result<(), String> {
        let data = tempfile::tempdir().map_err(|e| e.to_string())?;
        let s = open_session(Some(data.path()), Some(OsStr::new("acme")))?;
        let mut out = Vec::new();
        print_list(Some(data.path()), &mut out).map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("* acme"), "{text}");
        assert!(text.contains("[open, pid"), "{text}");
        drop(s);
        Ok(())
    }

    /// UX V0-1: the set-aside notes fit a 44-cell toast, the part that
    /// differs included.
    #[test]
    fn a_set_aside_manifest_is_noted_briefly() -> Result<(), String> {
        for note in [SET_ASIDE_ID_KEPT, SET_ASIDE_NEW_ID] {
            assert!(crate::ui::width(note) <= 44, "{note}");
        }
        let data = tempfile::tempdir().map_err(|e| e.to_string())?;
        drop(open_session(Some(data.path()), Some(OsStr::new("acme")))?);
        let manifest = project::projects_root(data.path())
            .join("acme")
            .join(project::MANIFEST_FILE);
        std::fs::write(&manifest, "not [ toml").map_err(|e| e.to_string())?;
        let s = open_session(Some(data.path()), Some(OsStr::new("acme")))?;
        assert_eq!(s.info.notes, [SET_ASIDE_NEW_ID]);
        Ok(())
    }

    /// QA-65: a folder name (or a recent path) with escape sequences and a
    /// bidi override is printed escaped, never raw.
    #[test]
    fn listing_escapes_hostile_names_and_paths() -> Result<(), String> {
        let data = tempfile::tempdir().map_err(|e| e.to_string())?;
        drop(open_session(Some(data.path()), Some(OsStr::new("acme")))?);
        let root = project::projects_root(data.path());
        let evil = "n\u{1b}]0;PWNED\u{7}\u{202e}ame";
        std::fs::rename(root.join("acme"), root.join(evil)).map_err(|e| e.to_string())?;
        // A recent project elsewhere with the same kind of path.
        let elsewhere = data.path().join(format!("else\u{1b}[2J{evil}"));
        drop(open_session(
            Some(data.path()),
            Some(elsewhere.as_os_str()),
        )?);
        let mut out = Vec::new();
        print_list(Some(data.path()), &mut out).map_err(|e| e.to_string())?;
        let text = String::from_utf8(out).map_err(|e| e.to_string())?;
        assert!(
            !text
                .chars()
                .any(|c| c != '\n'
                    && (c.is_control() || hexe_core::http::display::is_hidden_char(c))),
            "{text:?}"
        );
        assert!(text.contains("n\\x1b]0;PWNED\\x07U+202Eame"), "{text}");
        assert!(text.contains("else\\x1b[2Jn\\x1b]0;PWNED"), "{text}");
        Ok(())
    }
}
