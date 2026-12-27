//! Temporary projects: a throwaway session that is a **real** project
//! directory (so the proxy, CA, history and findings work as usual), kept
//! only if the user saves it.
//!
//! ```text
//! <data>/temporary/<YYYYMMDD-HHMMSS>-<8 hex>/   one per temporary session
//! ```
//!
//! A project is temporary because of **where it is**: a direct child of
//! [`temporary_root`]. Nothing in the manifest says so, so a saved one
//! (moved out by [`save_as`]) is an ordinary project at once, and a
//! temporary one reopened with `--project <path>` is still temporary.
//!
//! Lifecycle:
//! - [`create`] makes a fresh directory and opens it (locked), named
//!   [`TEMPORARY_NAME`]; it is never added to the recent projects.
//! - [`discard`] deletes it on a normal exit, under its lock.
//! - [`save_as`] moves it (rename, or copy and delete across file systems)
//!   to a new project directory, still under its lock, and renames it.
//! - [`sweep`] deletes the ones a crash left behind, on the next start:
//!   only directories whose lock this process can take (so no other hexe
//!   uses them), that have not changed for [`SWEEP_MIN_AGE`] (a day: a
//!   crashed session can still be reopened and saved; another hexe may be
//!   creating a new one), and that are hexe's (a hexe manifest, or no manifest and only
//!   hexe's own files). Symlinks are removed, never followed.
//!
//! Nothing here ever deletes a directory outside [`temporary_root`].
//! Everything blocks: call it before the UI starts or on the blocking pool.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::{
    fsutil, io_err, lock, manifest, read_manifest, write_manifest, OpenMode, Project, ProjectDir,
    ProjectError, ProjectLock, LOCK_FILE,
};

/// Directory under the data directory that holds temporary projects.
pub const TEMPORARY_DIR: &str = "temporary";
/// The name a temporary project shows (tab bar, window title).
pub const TEMPORARY_NAME: &str = "temporary";
/// Directories changed more recently than this are left alone by
/// [`sweep`]: another hexe may have just created one and not locked it
/// yet, and a crash leftover stays a day, so it can still be reopened
/// (`--project <dir>`) and saved.
pub const SWEEP_MIN_AGE: Duration = Duration::from_secs(24 * 60 * 60);
/// Fresh names tried by [`create`] before giving up.
const CREATE_TRIES: usize = 8;

/// Where temporary projects live: `<data>/temporary` (absolute).
pub fn temporary_root(data_dir: &Path) -> PathBuf {
    let root = data_dir.join(TEMPORARY_DIR);
    std::path::absolute(&root).unwrap_or(root)
}

/// True if `dir` is a temporary project of `data_dir`: a direct child of
/// [`temporary_root`] (compared as absolute paths, symlinks not resolved).
pub fn is_temporary(data_dir: &Path, dir: &Path) -> bool {
    let dir = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
    dir.parent() == Some(temporary_root(data_dir).as_path()) && dir.file_name().is_some()
}

/// A fresh directory name: `<YYYYMMDD-HHMMSS>-<8 hex>` (UTC).
fn fresh_name() -> Result<String, ProjectError> {
    let id = manifest::ProjectId::random().map_err(ProjectError::Random)?;
    let now = time::OffsetDateTime::now_utc();
    let stamp = format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        now.year(),
        u8::from(now.month()),
        now.day(),
        now.hour(),
        now.minute(),
        now.second()
    );
    let hex: String = id
        .as_bytes()
        .iter()
        .take(4)
        .map(|b| format!("{b:02x}"))
        .collect();
    Ok(format!("{stamp}-{hex}"))
}

/// Creates and opens (locks) a new temporary project under `data_dir`.
pub fn create(data_dir: &Path) -> Result<Project, ProjectError> {
    let root = temporary_root(data_dir);
    fsutil::create_private_dir_all(&root).map_err(io_err("cannot create", &root))?;
    let mut last = None;
    for _ in 0..CREATE_TRIES {
        let dir = root.join(fresh_name()?);
        match Project::open(&dir, OpenMode::Create) {
            Ok(mut p) => {
                p.rename(TEMPORARY_NAME)?;
                return Ok(p);
            }
            // Another hexe took the same name in the same second.
            Err(e @ (ProjectError::Exists(_) | ProjectError::Locked { .. })) => last = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or(ProjectError::Exists(root)))
}

/// The name the example project shows.
pub const EXAMPLE_NAME: &str = "example";

/// Creates and opens (locked) a fresh **example project** (Q7): a
/// temporary project named [`EXAMPLE_NAME`] whose manifest carries the
/// `[example] shop = 1` marker. The marker relaxes nothing and switches
/// nothing on: only `--example` (or the in-app restart) runs the example
/// policy, and a fresh project is always created for it. It tells
/// [`sweep_keeping`] that a left-behind one goes at once (QA-1902);
/// reopened with `--project`, it is an ordinary temporary project.
pub fn create_example(data_dir: &Path) -> Result<Project, ProjectError> {
    let mut p = create(data_dir)?;
    p.rename(EXAMPLE_NAME)?;
    p.mark_example()?;
    Ok(p)
}

/// Deletes the temporary project `project` (of `data_dir`) under its lock.
/// Refuses anything that is not temporary: never deletes a real project.
pub fn discard(project: Project, data_dir: &Path) -> Result<(), ProjectError> {
    let dir = project.dir().path().to_path_buf();
    if !is_temporary(data_dir, &dir) {
        return Err(not_temporary(&dir));
    }
    let Project { lock, .. } = project;
    forget_trust(data_dir, &dir);
    remove_locked(&dir, lock)
}

/// Drops the "don't ask again" entries of the project in `dir`, which is
/// about to be deleted: a project later put at the same path (even with
/// the same id) must not inherit them (playtest PT-L3.0). Best effort: a
/// failure is logged, and the folder identity check still refuses them.
fn forget_trust(data_dir: &Path, dir: &Path) {
    let Ok(canonical) = fs::canonicalize(dir) else {
        return;
    };
    let store = crate::actions::TrustStore::in_data_dir(data_dir);
    if let Err(e) = store.forget(&canonical) {
        tracing::warn!(dir = %dir.display(), error = %e, "trust entries of a deleted project kept");
    }
    // The consent given to its proxy rules goes too (MR review).
    let consent = crate::project::consent::ConsentStore::in_data_dir(data_dir);
    if let Err(e) = consent.forget(&canonical) {
        tracing::warn!(dir = %dir.display(), error = %e, "consent entries of a deleted project kept");
    }
    // So does its project trust (PT-L3.1).
    let trust = crate::project::trust::ProjectTrustStore::in_data_dir(data_dir);
    if let Err(e) = trust.forget(&canonical) {
        tracing::warn!(dir = %dir.display(), error = %e, "project trust of a deleted project kept");
    }
}

/// Deletes `dir` while `lock` (its lock) is held where the platform allows
/// it (unix: an open file can be unlinked), else right after releasing it.
fn remove_locked(dir: &Path, lock: ProjectLock) -> Result<(), ProjectError> {
    #[cfg(not(unix))]
    drop(lock);
    let result = match fs::remove_dir_all(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other.map_err(io_err("cannot delete", dir)),
    };
    #[cfg(unix)]
    drop(lock);
    result
}

fn not_temporary(dir: &Path) -> ProjectError {
    ProjectError::Io {
        what: "refusing to delete",
        path: dir.to_path_buf(),
        source: io::Error::new(io::ErrorKind::InvalidInput, "not a temporary project"),
    }
}

/// What [`sweep`] did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SweepReport {
    /// Directories (and stray links or files) deleted.
    pub removed: Vec<PathBuf>,
    /// Left alone, with why (open in another hexe, too new, foreign
    /// files, an error).
    pub kept: Vec<(PathBuf, String)>,
}

/// Deletes temporary projects left behind by a crash (see the module
/// docs). `keep`: a directory never touched (the one `--project` names).
pub fn sweep(data_dir: &Path, keep: Option<&Path>, now: SystemTime) -> SweepReport {
    sweep_keeping(data_dir, keep.as_slice(), now)
}

/// [`sweep`] keeping every directory in `keep` (the open project and, in
/// the example project, the user's project it was entered from: kept even
/// when it is temporary, as the way back, QA-1903).
///
/// An **example project** left behind ([`create_example`]'s marker) is
/// deleted without waiting [`SWEEP_MIN_AGE`] (QA-1902): it is never
/// reopened or saved, and its lock still protects one that is in use.
pub fn sweep_keeping(data_dir: &Path, keep: &[&Path], now: SystemTime) -> SweepReport {
    let root = temporary_root(data_dir);
    let mut report = SweepReport::default();
    let entries = match fs::read_dir(&root) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return report,
        Err(e) => {
            report.kept.push((root, e.to_string()));
            return report;
        }
    };
    let keep: Vec<PathBuf> = keep
        .iter()
        .map(|k| std::path::absolute(k).unwrap_or_else(|_| k.to_path_buf()))
        .collect();
    for entry in entries.flatten() {
        let path = entry.path();
        if keep.iter().any(|k| k == &path) {
            report.kept.push((path, "named on the command line".into()));
            continue;
        }
        match sweep_one(data_dir, &path, now) {
            Ok(true) => report.removed.push(path),
            Ok(false) => {}
            Err(why) => report.kept.push((path, why)),
        }
    }
    report
}

/// Sweeps one entry of the temporary root: `Ok(true)` deleted, `Err(why)`
/// kept.
fn sweep_one(data_dir: &Path, path: &Path, now: SystemTime) -> Result<bool, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_dir() {
        // A stray file or a symlink (never followed): only the entry goes.
        fs::remove_file(path).map_err(|e| e.to_string())?;
        return Ok(true);
    }
    let modified = meta.modified().unwrap_or(now);
    if now.duration_since(modified).unwrap_or_default() < SWEEP_MIN_AGE && !is_example_dir(path) {
        return Err("too new".into());
    }
    // Looked at before the lock file is written into the directory, and
    // again under the lock (nothing can change it then but this process).
    if !holds_only_hexe_files(path)? {
        return Err("holds files that are not hexe's".into());
    }
    let lock = match ProjectLock::acquire(path) {
        Ok(l) => l,
        Err(lock::LockError::Held(pid)) => {
            return Err(match pid {
                Some(p) => format!("open in another hexe (pid {p})"),
                None => "open in another hexe".into(),
            })
        }
        Err(lock::LockError::Io(e)) => return Err(e.to_string()),
    };
    if !holds_only_hexe_files(path)? {
        return Err("holds files that are not hexe's".into());
    }
    forget_trust(data_dir, path);
    remove_locked(path, lock).map_err(|e| e.to_string())?;
    Ok(true)
}

/// True if `dir`'s manifest carries the example project's marker.
fn is_example_dir(dir: &Path) -> bool {
    matches!(read_manifest(&ProjectDir::new(dir)), Ok(Some(Ok(m))) if m.manifest.is_example())
}

/// True if `dir` has a hexe manifest, or no manifest and only hexe's own
/// entries (a crash before the manifest was written).
fn holds_only_hexe_files(dir: &Path) -> Result<bool, String> {
    match read_manifest(&ProjectDir::new(dir)) {
        Ok(Some(Ok(_))) => Ok(true),
        Ok(None) => super::scan_own(dir)
            .map(|r| r.is_ok())
            .map_err(|e| e.to_string()),
        Ok(Some(Err(_))) => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}

/// Moves the temporary project `project` (of `data_dir`) to `target`,
/// which must not exist yet (its parent must), and names it `name`. The
/// lock is held throughout (it moves with the directory); the caller drops
/// `project` afterwards and opens `target`. A rename across file systems
/// falls back to copying and deleting the original; a failed copy is
/// removed again and the temporary project left as it was.
pub fn save_as(
    project: &Project,
    data_dir: &Path,
    target: &Path,
    name: &str,
) -> Result<PathBuf, ProjectError> {
    let from = project.dir().path().to_path_buf();
    if !is_temporary(data_dir, &from) {
        return Err(ProjectError::Io {
            what: "cannot save",
            path: from,
            source: io::Error::new(io::ErrorKind::InvalidInput, "not a temporary project"),
        });
    }
    let target = std::path::absolute(target).map_err(io_err("cannot resolve", target))?;
    if target.starts_with(&from) {
        return Err(ProjectError::Io {
            what: "cannot save into",
            path: target,
            source: io::Error::new(io::ErrorKind::InvalidInput, "it is inside the project"),
        });
    }
    match fs::symlink_metadata(&target) {
        Ok(_) => return Err(ProjectError::Exists(target)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(io_err("cannot read", &target)(e)),
    }
    if !target.parent().is_some_and(Path::is_dir) {
        return Err(ProjectError::NoParent(target));
    }
    // What the user allowed for it, looked up by the folder it is in now.
    let old_key = crate::actions::ProjectKey::for_dir(project.dir());
    match fs::rename(&from, &target) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            copy_project(&from, &target)?;
            // The copy is complete: the original goes (its lock file
            // included; the lock stays held on the open descriptor).
            if let Err(e) = fs::remove_dir_all(&from) {
                tracing::warn!(dir = %from.display(), error = %e, "temporary project copied but not deleted");
            }
        }
        Err(e) => return Err(io_err("cannot move to", &target)(e)),
    }
    let dir = ProjectDir::new(target.clone());
    let mut m = project.manifest().clone();
    m.name = manifest::clean_name(name);
    write_manifest(&dir, &m)?;
    // Saved here by hexe: trusted in its new folder (PT-L3.1).
    let trust = crate::project::trust::ProjectTrustStore::in_data_dir(data_dir);
    if let Err(e) = trust.trust_created(&dir) {
        tracing::warn!(dir = %target.display(), error = %e, "saved project not recorded as trusted");
    }
    // What the user allowed for it on this machine moves along (QA-3105):
    // without it their own Oracle identity would look like somebody else's.
    let consent = crate::project::consent::ConsentStore::in_data_dir(data_dir);
    let carried = match (old_key, crate::actions::ProjectKey::for_dir(&dir)) {
        (Ok(old), Ok(new)) => consent.carry(&old, &new).map_err(|e| e.to_string()),
        (Err(e), _) | (_, Err(e)) => Err(e),
    };
    if let Err(e) = carried {
        tracing::warn!(dir = %target.display(), error = %e, "saved project asks again for what was allowed");
    }
    Ok(target)
}

/// Copies the project directory `from` into the new directory `to`
/// (created owner-only; regular files and directories only, no lock
/// file). On failure the half-made copy is removed.
fn copy_project(from: &Path, to: &Path) -> Result<(), ProjectError> {
    fsutil::create_private_dir(to).map_err(|e| {
        if e.kind() == io::ErrorKind::AlreadyExists {
            ProjectError::Exists(to.to_path_buf())
        } else {
            io_err("cannot create", to)(e)
        }
    })?;
    copy_tree(from, to, true).inspect_err(|_| {
        let _ = fs::remove_dir_all(to);
    })
}

fn copy_tree(from: &Path, to: &Path, top: bool) -> Result<(), ProjectError> {
    for entry in fs::read_dir(from).map_err(io_err("cannot list", from))? {
        let entry = entry.map_err(io_err("cannot list", from))?;
        let name = entry.file_name();
        if top && name == LOCK_FILE {
            continue;
        }
        let src = entry.path();
        let dst = to.join(&name);
        let meta = fs::symlink_metadata(&src).map_err(io_err("cannot read", &src))?;
        if meta.is_dir() {
            fsutil::create_private_dir(&dst).map_err(io_err("cannot create", &dst))?;
            copy_tree(&src, &dst, false)?;
        } else if meta.is_file() {
            fs::copy(&src, &dst).map_err(io_err("cannot copy", &src))?;
        } else {
            return Err(ProjectError::Io {
                what: "cannot copy",
                path: src,
                source: io::Error::new(io::ErrorKind::InvalidInput, "not a file or directory"),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn later() -> SystemTime {
        SystemTime::now() + SWEEP_MIN_AGE + Duration::from_secs(1)
    }

    #[test]
    fn create_makes_a_named_locked_temporary_project() -> R {
        let data = tempfile::tempdir()?;
        let p = create(data.path())?;
        assert_eq!(p.name(), TEMPORARY_NAME);
        assert!(is_temporary(data.path(), p.dir().path()));
        assert!(p.dir().manifest().is_file());
        // Locked: a second open is refused.
        assert!(matches!(
            Project::open(p.dir().path(), OpenMode::Open),
            Err(ProjectError::Locked { .. })
        ));
        // Two at once get two directories.
        let q = create(data.path())?;
        assert_ne!(p.dir(), q.dir());
        Ok(())
    }

    #[test]
    fn an_example_project_is_temporary_marked_and_survives_a_reopen() -> R {
        let data = tempfile::tempdir()?;
        let p = create_example(data.path())?;
        assert_eq!(p.name(), EXAMPLE_NAME);
        assert!(p.manifest().is_example());
        assert!(is_temporary(data.path(), p.dir().path()));
        let dir = p.dir().path().to_path_buf();
        drop(p);
        let again = Project::open(&dir, OpenMode::Open)?;
        assert!(again.manifest().is_example(), "the marker is on disk");
        discard(again, data.path())?;
        assert!(!dir.exists());
        // An ordinary temporary project carries no marker.
        assert!(!create(data.path())?.manifest().is_example());
        Ok(())
    }

    /// QA-1902/1903: a crashed example project goes at the next start (no
    /// day's wait) unless it is still open; the way back is kept.
    #[test]
    fn sweep_removes_a_left_example_project_at_once_and_keeps_the_way_back() -> R {
        let data = tempfile::tempdir()?;
        let left = create_example(data.path())?;
        let left_dir = left.dir().path().to_path_buf();
        drop(left);
        let open = create_example(data.path())?;
        let ordinary = create(data.path())?;
        let ordinary_dir = ordinary.dir().path().to_path_buf();
        drop(ordinary);
        let back = create(data.path())?;
        let back_dir = back.dir().path().to_path_buf();
        drop(back);
        let report = sweep_keeping(
            data.path(),
            &[open.dir().path(), back_dir.as_path()],
            SystemTime::now(),
        );
        assert_eq!(
            report.removed,
            std::slice::from_ref(&left_dir),
            "{report:?}"
        );
        assert!(!left_dir.exists());
        assert!(open.dir().path().exists(), "in use: kept");
        assert!(ordinary_dir.exists(), "an ordinary one waits a day");
        // A day later the ordinary one goes, never the way back.
        let report = sweep_keeping(
            data.path(),
            &[open.dir().path(), back_dir.as_path()],
            later(),
        );
        assert_eq!(report.removed, [ordinary_dir], "{report:?}");
        assert!(back_dir.exists());
        Ok(())
    }

    /// PT-L3.0 QA: when hexe deletes a project, its "don't ask again"
    /// entries go with it, so a project put at the same path with the same
    /// id later asks again (even where the folder identity would repeat).
    #[test]
    fn deleting_a_project_forgets_its_trusted_actions() -> R {
        use crate::actions::{ActionClass, ProjectKey, TrustStore, TrustedActions};
        let data = tempfile::tempdir()?;
        let store = TrustStore::in_data_dir(data.path());
        let mut set = TrustedActions::new();
        assert!(set.trust("http.ffuf", "k1", ActionClass::Active));
        let trust = |p: &Project| -> R {
            store.save(&ProjectKey::for_dir(p.dir())?, &set)?;
            Ok(())
        };

        // discard (a normal exit).
        let p = create(data.path())?;
        let dir = p.dir().path().to_path_buf();
        let manifest = fs::read(p.dir().manifest())?;
        trust(&p)?;
        discard(p, data.path())?;
        assert!(!fs::read_to_string(store.path())?.contains("http.ffuf"));
        // Made again in the same place with the same id: it asks.
        fs::create_dir(&dir)?;
        fs::write(ProjectDir::new(&dir).manifest(), &manifest)?;
        let again = ProjectKey::for_dir(&ProjectDir::new(&dir))?;
        assert!(store.load(&again).trusted.is_empty());
        fs::remove_dir_all(&dir)?;

        // sweep (a crash leftover), another project's entry kept.
        let other = create(data.path())?;
        trust(&other)?;
        let left = create(data.path())?;
        trust(&left)?;
        let left_dir = left.dir().path().to_path_buf();
        drop(left);
        let report = sweep_keeping(data.path(), &[other.dir().path()], later());
        assert_eq!(report.removed, [left_dir], "{report:?}");
        let text = fs::read_to_string(store.path())?;
        assert_eq!(text.matches("http.ffuf").count(), 1, "{text}");
        let other_key = ProjectKey::for_dir(other.dir())?;
        assert!(store.load(&other_key).trusted.is_trusted("http.ffuf", "k1"));
        Ok(())
    }

    #[test]
    fn only_direct_children_of_the_root_are_temporary() {
        let d = Path::new("/d");
        assert!(is_temporary(d, Path::new("/d/temporary/x")));
        assert!(!is_temporary(d, Path::new("/d/temporary")));
        assert!(!is_temporary(d, Path::new("/d/temporary/x/y")));
        assert!(!is_temporary(d, Path::new("/d/projects/x")));
        assert!(!is_temporary(d, Path::new("/d/temporaryx/x")));
    }

    #[test]
    fn discard_deletes_it_and_refuses_a_real_project() -> R {
        let data = tempfile::tempdir()?;
        let p = create(data.path())?;
        let dir = p.dir().path().to_path_buf();
        std::fs::write(dir.join("history.sqlite"), b"x")?;
        discard(p, data.path())?;
        assert!(!dir.exists());
        let real = data.path().join("projects/acme");
        std::fs::create_dir_all(data.path().join("projects"))?;
        let p = Project::open(&real, OpenMode::OpenOrCreate)?;
        assert!(discard(p, data.path()).is_err());
        assert!(real.join("project.toml").is_file(), "never deleted");
        Ok(())
    }

    #[test]
    fn sweep_removes_only_free_old_hexe_directories() -> R {
        let data = tempfile::tempdir()?;
        // A crash leftover: created, then the process died (lock freed).
        let left = create(data.path())?;
        let left_dir = left.dir().path().to_path_buf();
        drop(left);
        // One still open in "another hexe".
        let open = create(data.path())?;
        // Not a hexe project (no manifest) with somebody else's file in it.
        let foreign = create(data.path())?;
        let foreign_dir = foreign.dir().path().to_path_buf();
        drop(foreign);
        std::fs::remove_file(foreign_dir.join("project.toml"))?;
        std::fs::write(foreign_dir.join("notes.txt"), b"mine")?;
        // One the command line names.
        let named = create(data.path())?;
        let named_dir = named.dir().path().to_path_buf();
        drop(named);
        // Too new: swept only once old enough.
        let report = sweep(data.path(), None, SystemTime::now());
        assert!(report.removed.is_empty(), "{report:?}");
        assert!(left_dir.exists());
        let report = sweep(data.path(), Some(&named_dir), later());
        assert_eq!(
            report.removed,
            std::slice::from_ref(&left_dir),
            "{report:?}"
        );
        assert!(!left_dir.exists());
        assert!(open.dir().path().exists());
        assert!(foreign_dir.join("notes.txt").exists());
        assert!(named_dir.exists());
        assert_eq!(report.kept.len(), 3, "{report:?}");
        // Nothing outside the root is ever looked at.
        let real = data.path().join("projects/acme");
        std::fs::create_dir_all(data.path().join("projects"))?;
        drop(Project::open(&real, OpenMode::OpenOrCreate)?);
        sweep(data.path(), None, later());
        assert!(real.join("project.toml").is_file());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn sweep_removes_a_symlink_without_following_it() -> R {
        let data = tempfile::tempdir()?;
        let victim = data.path().join("victim");
        std::fs::create_dir_all(&victim)?;
        std::fs::write(victim.join("keep"), b"x")?;
        let root = temporary_root(data.path());
        std::fs::create_dir_all(&root)?;
        std::os::unix::fs::symlink(&victim, root.join("link"))?;
        let report = sweep(data.path(), None, later());
        assert_eq!(report.removed, [root.join("link")]);
        assert!(victim.join("keep").exists());
        Ok(())
    }

    #[test]
    fn save_as_moves_renames_and_keeps_the_lock() -> R {
        let data = tempfile::tempdir()?;
        std::fs::create_dir_all(data.path().join("projects"))?;
        let p = create(data.path())?;
        let from = p.dir().path().to_path_buf();
        std::fs::write(from.join("scope.toml"), b"# scope")?;
        let id = p.id();
        let target = data.path().join("projects/acme");
        let saved = save_as(&p, data.path(), &target, "acme")?;
        assert_eq!(saved, target);
        assert!(!from.exists());
        assert_eq!(std::fs::read(target.join("scope.toml"))?, b"# scope");
        // Still locked by `p` until it drops.
        assert!(matches!(
            Project::open(&target, OpenMode::Open),
            Err(ProjectError::Locked { .. })
        ));
        drop(p);
        let q = Project::open(&target, OpenMode::Open)?;
        assert_eq!((q.name(), q.id()), ("acme", id));
        assert!(!is_temporary(data.path(), q.dir().path()));
        Ok(())
    }

    /// Review of QA-3105: the saved project lost what the user had allowed
    /// for it, so their own Oracle identity was taken for a foreign one.
    #[test]
    fn save_as_takes_the_consent_along_and_a_copy_does_not() -> R {
        use crate::actions::ProjectKey;
        use crate::project::consent::ConsentStore;
        let data = tempfile::tempdir()?;
        std::fs::create_dir_all(data.path().join("projects"))?;
        let consent = ConsentStore::in_data_dir(data.path());
        let p = create(data.path())?;
        let from = p.dir().path().to_path_buf();
        let old = ProjectKey::for_dir(p.dir())?;
        consent.grant(&old, &[("oracle-client".into(), "mine".into())])?;
        // A copy made outside hexe has nothing, before and after.
        let copy = data.path().join("projects/copy");
        copy_project(&from, &copy)?;
        let copied = ProjectKey::for_dir(&ProjectDir::new(copy))?;
        let target = data.path().join("projects/acme");
        save_as(&p, data.path(), &target, "acme")?;
        let new = ProjectKey::for_dir(&ProjectDir::new(target))?;
        assert!(consent.load(&new).allows("oracle-client", "mine"));
        assert!(consent.load(&copied).is_empty());
        assert!(consent.load(&old).is_empty());
        // Nothing recorded here: nothing is made up.
        let q = create(data.path())?;
        let bare = data.path().join("projects/bare");
        save_as(&q, data.path(), &bare, "bare")?;
        let bare = ProjectKey::for_dir(&ProjectDir::new(bare))?;
        assert!(consent.load(&bare).is_empty());
        Ok(())
    }

    #[test]
    fn save_as_refuses_an_existing_target_and_a_real_project() -> R {
        let data = tempfile::tempdir()?;
        std::fs::create_dir_all(data.path().join("projects/taken"))?;
        let p = create(data.path())?;
        let from = p.dir().path().to_path_buf();
        assert!(matches!(
            save_as(
                &p,
                data.path(),
                &data.path().join("projects/taken"),
                "taken"
            ),
            Err(ProjectError::Exists(_))
        ));
        assert!(matches!(
            save_as(&p, data.path(), &data.path().join("nope/x"), "x"),
            Err(ProjectError::NoParent(_))
        ));
        assert!(save_as(&p, data.path(), &from.join("inner"), "inner").is_err());
        assert!(from.join("project.toml").is_file(), "left as it was");
        let real = Project::open(&data.path().join("projects/r"), OpenMode::OpenOrCreate)?;
        assert!(save_as(&real, data.path(), &data.path().join("projects/s"), "s").is_err());
        Ok(())
    }

    #[test]
    fn copy_project_copies_files_but_not_the_lock() -> R {
        let data = tempfile::tempdir()?;
        let p = create(data.path())?;
        let from = p.dir().path().to_path_buf();
        std::fs::create_dir_all(from.join("oast"))?;
        std::fs::write(from.join("oast/hits.jsonl"), b"h")?;
        let to = data.path().join("copy");
        copy_project(&from, &to)?;
        assert_eq!(std::fs::read(to.join("oast/hits.jsonl"))?, b"h");
        assert!(to.join("project.toml").is_file());
        assert!(!to.join(LOCK_FILE).exists());
        // An existing target is refused, and left alone.
        assert!(matches!(
            copy_project(&from, &to),
            Err(ProjectError::Exists(_))
        ));
        assert!(to.join("project.toml").is_file());
        Ok(())
    }

    /// A project copied to another file system keeps what the wire told of
    /// a request.
    #[tokio::test]
    async fn a_copy_keeps_the_mark_of_a_refused_request() -> R {
        use crate::history::{HistoryStore, NewEntry, StoreOptions, ToolSource};
        let data = tempfile::tempdir()?;
        let p = create(data.path())?;
        let store = HistoryStore::open(p.dir().history_db(), StoreOptions::default()).await?;
        let mut entry = NewEntry::new(
            ToolSource::Recast,
            crate::net::Target::new(crate::net::Scheme::Http, "shop.test", 80),
            crate::http::HttpMessage::request("GET / HTTP/1.1\r\nHost: shop.test\r\n\r\n"),
            None,
        );
        entry.wire.refused = true;
        let id = store.insert(vec![entry]).await?[0].id;
        drop(store);
        let to = data.path().join("copy");
        copy_project(p.dir().path(), &to)?;
        let db = ProjectDir::new(to).history_db();
        let copy = HistoryStore::open(db, StoreOptions::default()).await?;
        assert_eq!(copy.refused_rows(vec![id]).await?, [id].into());
        Ok(())
    }
}
