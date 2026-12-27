//! Projects (V0): a project is a **directory** holding a `project.toml`
//! manifest and one file (or directory) per subsystem.
//!
//! ```text
//! <project>/project.toml      manifest: id, name, schema, created (0600)
//! <project>/project.lock      flock guard: one hexe per project (lock.rs)
//! <project>/history.sqlite    proxy history (B4)
//! <project>/scope.toml        target scope (B6/G1)
//! <project>/oast/             Oracle client and hits (K4)
//! <project>/recast.json       Recast tabs (recast_file.rs; was repeater.json)
//! <project>/left.json         where the user left it (left.rs)
//! <project>/findings.sqlite   findings and pinned evidence (V1)
//! <project>/assets.sqlite     hosts, services, nmap imports (S1)
//! ```
//!
//! Temporary projects (a throwaway session, deleted on exit unless saved)
//! are ordinary project directories under `<data>/temporary/`; see
//! [`temporary`].
//!
//! Named projects live under `<data>/projects/<name>/`; any other
//! directory can be a project too (`--project ./engagement`). The
//! directory is created owner-only (0700) and every file hexe writes in it
//! is 0600, written atomically.
//!
//! [`Project::open`] takes the lock first and then reads the manifest, so
//! two processes never race on creating it. A directory without a manifest
//! is adopted only when it is empty or holds nothing but hexe's own files:
//! that is how the `projects/default/` of earlier builds is migrated (it
//! gets a manifest with a freshly generated id, once). Anything else is
//! refused ([`ProjectError::NotAProject`]) so hexe never scribbles into an
//! unrelated directory. A garbage manifest is set aside as
//! `project.toml.bad` and replaced, keeping its id if that can still be
//! read (so a later Coven link survives), else with a new one; but only if
//! it is hexe's (it names `hexe.project`, or the directory holds nothing
//! else foreign). A foreign one (valid TOML of another tool) or one from a
//! newer hexe is refused and left alone.
//!
//! On unix a directory owned by another user is refused (its owner could
//! plant or swap the files hexe reads and writes), and an existing
//! directory open to group or others is made owner-only (0700) when
//! opened: it holds captured traffic, and SQLite creates its files by the
//! umask.
//!
//! Everything here blocks: the binary opens the project before the UI
//! starts; anything later runs on the blocking pool.

pub mod consent;
pub mod fsutil;
pub mod left;
pub mod lock;
pub mod manifest;
pub mod recast_file;
pub mod recent;
pub mod temporary;
pub mod trust;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub use lock::{ProjectLock, LOCK_FILE};
pub use manifest::{Manifest, ManifestError, ProjectId, MANIFEST_FILE, SCHEMA_VERSION};
pub use recent::{RecentProject, RecentProjects};

/// Directory under the data directory that holds named projects.
pub const PROJECTS_DIR: &str = "projects";
/// The project opened when nothing else is asked for.
pub const DEFAULT_PROJECT: &str = "default";
/// Longest project name accepted for `--project <name>`.
pub const MAX_PROJECT_NAME: usize = 64;

/// Files and directories hexe itself puts in a project directory. A
/// directory holding only these (or these followed by `.` or `-` and a
/// suffix: `history.sqlite-wal`, `project.toml.bad`, the `.tmp-<pid>` of an
/// atomic write) can be adopted.
const OWN_NAMES: [&str; 10] = [
    // The managed browser's CA and profile (Q10).
    "browser",
    "history.sqlite",
    "findings.sqlite",
    "assets.sqlite",
    "scope.toml",
    "recast.json",
    // Recast tabs before the Repeater → Recast rename (still read).
    "repeater.json",
    "project.toml",
    "project.lock",
    "oast",
];

/// What hexe writes only into a project it has open, which therefore has a
/// manifest: never part of an earlier build's manifest-less directory. A
/// directory holding these and no `project.toml` is what a project left
/// behind, not a project ([`ProjectError::Leftover`]).
const LATER_NAMES: [&str; 7] = [
    "apprentice",
    // Where the user left the project.
    left::LEFT_FILE,
    // What HEXE's browser captured (BX6).
    "browser-observations.json",
    "credentials.toml",
    "canary.toml",
    "scanner",
    "casts",
];

/// Why a project could not be opened.
#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    /// Nothing at that path (opening an existing project).
    #[error("no project at {}", .0.display())]
    NotFound(PathBuf),
    /// Something at that path that is not a directory.
    #[error("{} is not a directory", .0.display())]
    NotADirectory(PathBuf),
    /// The project to create exists already.
    #[error("{} already exists", .0.display())]
    Exists(PathBuf),
    /// The parent of a project to create does not exist.
    #[error("cannot create {}: its parent directory does not exist", .0.display())]
    NoParent(PathBuf),
    /// A directory with other files and no manifest.
    #[error("{} is not a hexe project (it holds {entry:?}); use an empty or new directory", .dir.display())]
    NotAProject {
        /// The directory.
        dir: PathBuf,
        /// The first entry that is not hexe's.
        entry: String,
    },
    /// No manifest, and nothing but files hexe writes into an open project:
    /// what was left when a project folder was moved while open (CQ-1).
    #[error("{} is not a hexe project: it has no project.toml, only files hexe left behind (like {entry:?}), probably because the project folder was moved or renamed while it was open; open the moved folder, or delete this one", .dir.display())]
    Leftover {
        /// The directory.
        dir: PathBuf,
        /// One of the files left behind.
        entry: String,
    },
    /// Another hexe (or another open in this process) has it open.
    #[error("project {} is open in another hexe{}; close it or pick another project with --project", .dir.display(), pid_note(.pid))]
    Locked {
        /// The project directory.
        dir: PathBuf,
        /// The holder's pid, as it recorded it.
        pid: Option<u32>,
    },
    /// The manifest is foreign, from a newer hexe, or failed to migrate.
    #[error("{}: {source}", .dir.display())]
    Manifest {
        /// The project directory.
        dir: PathBuf,
        /// What is wrong with it.
        source: ManifestError,
    },
    /// The directory belongs to another user (unix): whoever owns it can
    /// swap the files hexe reads and writes in it.
    #[error("{} belongs to another user; use a directory you own", .0.display())]
    NotOwned(PathBuf),
    /// Not a valid name for `--project <name>`.
    #[error("{0:?} is not a valid project name (letters, digits, '-', '_', '.'; at most 64; not starting with '.' or '-')")]
    BadName(String),
    /// An I/O error.
    #[error("{what} {}: {source}", .path.display())]
    Io {
        /// What was being done (`cannot create`).
        what: &'static str,
        /// On which path.
        path: PathBuf,
        /// The OS error.
        source: io::Error,
    },
    /// The system has no randomness for a new id.
    #[error("cannot generate a project id: {0}")]
    Random(String),
}

impl std::error::Error for ManifestError {}

fn pid_note(pid: &Option<u32>) -> String {
    pid.map(|p| format!(" (pid {p})")).unwrap_or_default()
}

fn io_err(what: &'static str, path: &Path) -> impl FnOnce(io::Error) -> ProjectError {
    let path = path.to_path_buf();
    move |source| ProjectError::Io { what, path, source }
}

/// True if `name` may name a project under `<data>/projects/`: 1–64 of
/// ASCII letters, digits, `-`, `_` and `.`, not starting with `.` or `-`.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_PROJECT_NAME
        && !name.starts_with(['.', '-'])
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Where named projects live: `<data>/projects`.
pub fn projects_root(data_dir: &Path) -> PathBuf {
    data_dir.join(PROJECTS_DIR)
}

/// The directory of the project named `name` (validated).
pub fn named(data_dir: &Path, name: &str) -> Result<PathBuf, ProjectError> {
    if !valid_name(name) {
        return Err(ProjectError::BadName(name.chars().take(80).collect()));
    }
    Ok(projects_root(data_dir).join(name))
}

/// A project directory and where each subsystem keeps its files in it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ProjectDir(PathBuf);

impl ProjectDir {
    /// The project in `path`.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self(path.into())
    }

    /// The directory.
    pub fn path(&self) -> &Path {
        &self.0
    }

    /// `project.toml`.
    pub fn manifest(&self) -> PathBuf {
        self.0.join(MANIFEST_FILE)
    }

    /// The proxy history database.
    pub fn history_db(&self) -> PathBuf {
        self.0.join("history.sqlite")
    }

    /// The Oracle directory.
    pub fn oast_dir(&self) -> PathBuf {
        self.0.join(crate::oast::store::OAST_DIR)
    }

    /// The target scope.
    pub fn scope_file(&self) -> PathBuf {
        self.0.join("scope.toml")
    }

    /// The Recast tabs.
    pub fn recast_file(&self) -> PathBuf {
        self.0.join(recast_file::RECAST_FILE)
    }

    /// `<project>/left.json`: where the user left it ([`left`]).
    pub fn left_file(&self) -> PathBuf {
        self.0.join(left::LEFT_FILE)
    }

    /// The findings database (V1).
    pub fn findings_db(&self) -> PathBuf {
        self.0.join(crate::findings::DB_FILE)
    }

    /// The assets database (S1).
    pub fn assets_db(&self) -> PathBuf {
        self.0.join(crate::assets::DB_FILE)
    }

    /// The credential references (S6; secrets are in the keychain).
    pub fn credentials_file(&self) -> PathBuf {
        self.0.join(crate::creds::CREDS_FILE)
    }

    /// The Canary token definitions (M7; plaintext/git-friendly config, not
    /// traffic). Hits are derived over the history store, never stored here.
    pub fn canary_file(&self) -> PathBuf {
        self.0.join(crate::canary::CANARY_FILE)
    }

    /// The managed browser's directory (Q10): its per-project CA and its
    /// profile. Owner-only; never exported.
    pub fn browser_dir(&self) -> PathBuf {
        self.0.join(crate::browser::BROWSER_DIR)
    }

    /// The project's own CA, pinned to the managed browser (Q10).
    pub fn browser_ca_dir(&self) -> PathBuf {
        self.browser_dir().join(crate::browser::CA_DIR)
    }

    /// The managed browser's kept profile (`[browser] profile = "project"`).
    pub fn browser_profile_dir(&self) -> PathBuf {
        self.browser_dir().join(crate::browser::PROFILE_DIR)
    }

    /// The directory's own name, for a default project name.
    fn dir_name(&self) -> String {
        self.0
            .file_name()
            .map(|n| manifest::clean_name(&n.to_string_lossy()))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "project".to_owned())
    }
}

/// Whether a project must exist, must not, or either.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenMode {
    /// Open it, creating it if missing (`--project`, the default project).
    OpenOrCreate,
    /// Open an existing one.
    Open,
    /// Create a new one; refused if anything is there.
    Create,
}

/// Something worth telling the user about how a project was opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenNote {
    /// A new project was created.
    Created,
    /// A directory of an earlier build (no manifest) was given one.
    Adopted,
    /// The manifest was unreadable; it was moved aside and replaced.
    ManifestSetAside {
        /// Where it went (`project.toml.bad`).
        moved_to: PathBuf,
        /// Its id could still be read from it and was kept; otherwise the
        /// project has a new id.
        id_kept: bool,
    },
    /// The manifest was migrated from this schema.
    Migrated(u32),
    /// The directory was open to others (this mode); it was made
    /// owner-only (0700).
    Tightened(u32),
}

/// An open project: its directory, manifest and lock. Dropping it releases
/// the lock.
#[derive(Debug)]
pub struct Project {
    dir: ProjectDir,
    manifest: Manifest,
    lock: ProjectLock,
    notes: Vec<OpenNote>,
}

/// What a quick look at a directory found (no writes).
enum Inspected {
    /// Nothing there.
    Missing,
    /// A manifest exists (validity checked separately).
    HasManifest,
    /// No manifest; only hexe's own files (or nothing).
    Adoptable {
        /// It holds earlier hexe files.
        legacy: bool,
    },
}

/// True if `name` is one of hexe's own entries ([`OWN_NAMES`]).
fn is_own(name: &str) -> bool {
    is_named(&OWN_NAMES, name)
}

/// True if `name` is one of `names`, or one followed by `.` or `-` and a
/// suffix.
fn is_named(names: &[&str], name: &str) -> bool {
    names.iter().any(|own| {
        name.strip_prefix(own)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '-']))
    })
}

/// Lists `dir`: `Ok(Ok(legacy))` when it holds only hexe's own entries
/// (`legacy`: some besides the lock file), `Ok(Err(entry))` naming the
/// first entry that is not hexe's.
fn scan_own(dir: &Path) -> Result<Result<bool, String>, ProjectError> {
    let mut legacy = false;
    for entry in fs::read_dir(dir).map_err(io_err("cannot list", dir))? {
        let entry = entry.map_err(io_err("cannot list", dir))?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !is_own(&name) {
            return Ok(Err(name.chars().take(80).collect()));
        }
        if name != LOCK_FILE {
            legacy = true;
        }
    }
    Ok(Ok(legacy))
}

/// Refuses a directory owned by another user (unix; elsewhere a no-op):
/// its owner could swap or plant the files hexe reads and writes there.
fn check_owner(dir: &Path, meta: &fs::Metadata) -> Result<(), ProjectError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != rustix::process::geteuid().as_raw() {
            return Err(ProjectError::NotOwned(dir.to_path_buf()));
        }
    }
    #[cfg(not(unix))]
    let _ = (dir, meta);
    Ok(())
}

fn inspect(dir: &Path) -> Result<Inspected, ProjectError> {
    match fs::metadata(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Inspected::Missing),
        Err(e) => return Err(io_err("cannot read", dir)(e)),
        Ok(m) if !m.is_dir() => return Err(ProjectError::NotADirectory(dir.to_path_buf())),
        Ok(m) => check_owner(dir, &m)?,
    }
    let manifest = dir.join(MANIFEST_FILE);
    if fs::symlink_metadata(&manifest).is_ok() {
        return Ok(Inspected::HasManifest);
    }
    match scan_own(dir)? {
        Ok(legacy) => Ok(Inspected::Adoptable { legacy }),
        Err(entry) if only_hexe_files(dir) => Err(ProjectError::Leftover {
            dir: dir.to_path_buf(),
            entry,
        }),
        Err(entry) => Err(ProjectError::NotAProject {
            dir: dir.to_path_buf(),
            entry,
        }),
    }
}

/// True if every entry of `dir` is one hexe writes into a project
/// ([`OWN_NAMES`] or [`LATER_NAMES`]): with no manifest, what is left of a
/// project whose folder was moved away while it was open (CQ-1).
fn only_hexe_files(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.into_iter().all(|e| {
        e.is_ok_and(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            is_own(&name) || is_named(&LATER_NAMES, &name)
        })
    })
}

/// A manifest that does not parse is set aside only if it is hexe's: it
/// names hexe's format, or nothing else in the directory is foreign.
/// Otherwise (another tool's broken `project.toml` among its files) the
/// directory is refused untouched. Returns the id salvaged from it.
fn corrupt_is_ours(dir: &ProjectDir) -> Result<Option<ProjectId>, ProjectError> {
    let text = fsutil::read_bounded(&dir.manifest(), manifest::MAX_MANIFEST_READ)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned());
    let names_hexe = text
        .as_deref()
        .is_some_and(|t| t.contains(manifest::FORMAT));
    if !names_hexe {
        if let Err(entry) = scan_own(dir.path())? {
            return Err(ProjectError::NotAProject {
                dir: dir.path().to_path_buf(),
                entry,
            });
        }
    }
    Ok(text.as_deref().and_then(manifest::salvage_id))
}

/// Reads and parses the manifest of `dir` (`Ok(None)`: there is none).
fn read_manifest(
    dir: &ProjectDir,
) -> Result<Option<Result<manifest::Parsed, ManifestError>>, ProjectError> {
    let path = dir.manifest();
    match fsutil::read_bounded(&path, manifest::MAX_MANIFEST_READ) {
        Ok(bytes) => Ok(Some(match String::from_utf8(bytes) {
            Ok(text) => Manifest::parse(&text),
            Err(_) => Err(ManifestError::Corrupt("not UTF-8".into())),
        })),
        Err(fsutil::ReadError::NotFound) => Ok(None),
        Err(fsutil::ReadError::TooLarge(n)) => Ok(Some(Err(ManifestError::TooLarge(n)))),
        Err(fsutil::ReadError::NotAFile) => Err(ProjectError::Io {
            what: "cannot read",
            path,
            source: io::Error::new(io::ErrorKind::InvalidInput, "not a regular file"),
        }),
        Err(fsutil::ReadError::Io(e)) => Err(io_err("cannot read", &path)(e)),
    }
}

/// A manifest error that refuses the project (vs. one that sets it aside).
fn refuses(e: &ManifestError) -> bool {
    !matches!(e, ManifestError::Corrupt(_))
}

impl Project {
    /// Opens the project in `path` (made absolute, symlinks kept), taking
    /// its lock. See the module docs for creation, adoption and refusal.
    pub fn open(path: &Path, mode: OpenMode) -> Result<Project, ProjectError> {
        let abs = std::path::absolute(path).map_err(io_err("cannot resolve", path))?;
        let dir = ProjectDir::new(abs);
        let mut notes = Vec::new();
        let (legacy, created) = settle_dir(&dir, mode)?;
        let lock = ProjectLock::acquire(dir.path()).map_err(|e| match e {
            lock::LockError::Held(pid) => ProjectError::Locked {
                dir: dir.path().to_path_buf(),
                pid,
            },
            lock::LockError::Io(source) => ProjectError::Io {
                what: "cannot lock",
                path: dir.path().join(LOCK_FILE),
                source,
            },
        })?;
        // A directory that existed and is open to others is made
        // owner-only: it holds captured traffic, and files other code
        // creates in it (SQLite's) follow the umask, not 0600.
        #[cfg(unix)]
        if !created {
            use std::os::unix::fs::PermissionsExt;
            let m = fs::metadata(dir.path()).map_err(io_err("cannot read", dir.path()))?;
            let mode = m.permissions().mode() & 0o777;
            if mode & 0o077 != 0 {
                fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700))
                    .map_err(io_err("cannot make owner-only", dir.path()))?;
                notes.push(OpenNote::Tightened(mode));
            }
        }
        #[cfg(not(unix))]
        let _ = created;
        // Under the lock: read (again) and settle the manifest.
        let manifest = match read_manifest(&dir)? {
            Some(Ok(parsed)) => {
                if let Some(from) = parsed.migrated_from {
                    write_manifest(&dir, &parsed.manifest)?;
                    notes.push(OpenNote::Migrated(from));
                }
                parsed.manifest
            }
            Some(Err(e)) if refuses(&e) => {
                return Err(ProjectError::Manifest {
                    dir: dir.path().to_path_buf(),
                    source: e,
                })
            }
            Some(Err(_corrupt)) => {
                let salvaged = corrupt_is_ours(&dir)?;
                let moved_to = fsutil::quarantine(&dir.manifest())
                    .map_err(io_err("cannot move aside", &dir.manifest()))?;
                notes.push(OpenNote::ManifestSetAside {
                    moved_to,
                    id_kept: salvaged.is_some(),
                });
                let mut m = Manifest::new(&dir.dir_name()).map_err(ProjectError::Random)?;
                if let Some(id) = salvaged {
                    m.id = id;
                }
                write_manifest(&dir, &m)?;
                m
            }
            None => {
                let m = Manifest::new(&dir.dir_name()).map_err(ProjectError::Random)?;
                write_manifest(&dir, &m)?;
                notes.push(if legacy {
                    OpenNote::Adopted
                } else {
                    OpenNote::Created
                });
                m
            }
        };
        Ok(Project {
            dir,
            manifest,
            lock,
            notes,
        })
    }

    /// The directory and its file layout.
    pub fn dir(&self) -> &ProjectDir {
        &self.dir
    }

    /// The manifest.
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The project's id.
    pub fn id(&self) -> ProjectId {
        self.manifest.id
    }

    /// The project's name.
    pub fn name(&self) -> &str {
        &self.manifest.name
    }

    /// What happened while opening.
    pub fn notes(&self) -> &[OpenNote] {
        &self.notes
    }

    /// The lock file held.
    pub fn lock_path(&self) -> &Path {
        self.lock.path()
    }

    /// Renames the project (its manifest's `name`), keeping everything
    /// else. Written atomically under the lock this project holds.
    pub fn rename(&mut self, name: &str) -> Result<(), ProjectError> {
        let mut m = self.manifest.clone();
        m.name = manifest::clean_name(name);
        strip_retired(&mut m.settings);
        write_manifest(&self.dir, &m)?;
        self.manifest = m;
        Ok(())
    }

    /// Marks the project as the example project (`[example] shop = 1`,
    /// Q7), written atomically under the lock this project holds.
    pub fn mark_example(&mut self) -> Result<(), ProjectError> {
        let mut m = self.manifest.clone();
        m.mark_example();
        strip_retired(&mut m.settings);
        write_manifest(&self.dir, &m)?;
        self.manifest = m;
        Ok(())
    }
}

/// Makes sure `dir` is a directory [`Project::open`] with `mode` may lock:
/// creates a missing one, refuses a foreign one. Returns (it holds an
/// earlier build's files, it was created now).
fn settle_dir(dir: &ProjectDir, mode: OpenMode) -> Result<(bool, bool), ProjectError> {
    // Twice at most: a directory another hexe creates between our look
    // and our `mkdir` is looked at again (its lock then decides).
    for _ in 0..2 {
        match inspect(dir.path())? {
            Inspected::Missing => {
                if mode == OpenMode::Open {
                    return Err(ProjectError::NotFound(dir.path().to_path_buf()));
                }
                if !dir.path().parent().is_some_and(Path::is_dir) {
                    return Err(ProjectError::NoParent(dir.path().to_path_buf()));
                }
                match fsutil::create_private_dir(dir.path()) {
                    Ok(()) => return Ok((false, true)),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(io_err("cannot create", dir.path())(e)),
                }
            }
            Inspected::HasManifest | Inspected::Adoptable { .. } if mode == OpenMode::Create => {
                return Err(ProjectError::Exists(dir.path().to_path_buf()));
            }
            Inspected::HasManifest => {
                // Refuse a foreign or newer manifest (or someone else's
                // broken one) before writing even the lock file into
                // that directory.
                if let Some(Err(e)) = read_manifest(dir)? {
                    if refuses(&e) {
                        return Err(ProjectError::Manifest {
                            dir: dir.path().to_path_buf(),
                            source: e,
                        });
                    }
                    corrupt_is_ours(dir)?;
                }
                return Ok((false, false));
            }
            Inspected::Adoptable { legacy } => return Ok((legacy, false)),
        }
    }
    Err(ProjectError::Io {
        what: "cannot create",
        path: dir.path().to_path_buf(),
        source: io::Error::new(
            io::ErrorKind::AlreadyExists,
            "it appeared and vanished again",
        ),
    })
}

/// The `[settings]` of the project in `dir`, as its manifest says now.
/// Blocks; call it off the async threads.
pub fn read_settings(dir: &ProjectDir) -> Result<toml::Table, ProjectError> {
    match read_manifest(dir)? {
        Some(Ok(parsed)) => Ok(parsed.manifest.settings),
        Some(Err(source)) => Err(ProjectError::Manifest {
            dir: dir.path().to_path_buf(),
            source,
        }),
        None => Err(ProjectError::NotFound(dir.manifest())),
    }
}

/// The id of the project in `dir`, as its manifest says. Blocks.
pub fn read_id(dir: &ProjectDir) -> Result<ProjectId, ProjectError> {
    match read_manifest(dir)? {
        Some(Ok(parsed)) => Ok(parsed.manifest.id),
        Some(Err(source)) => Err(ProjectError::Manifest {
            dir: dir.path().to_path_buf(),
            source,
        }),
        None => Err(ProjectError::NotFound(dir.manifest())),
    }
}

/// Lets `edit` change the `[settings]` of the project in `dir` and writes
/// the manifest back atomically (other keys kept, except the ones a
/// project may not set, which are dropped: [`strip_retired`]). The caller must hold
/// the project open (its lock), so nothing else rewrites the manifest
/// meanwhile; the engine serialises its own calls. Blocks.
pub fn update_settings(
    dir: &ProjectDir,
    edit: impl FnOnce(&mut toml::Table),
) -> Result<(), ProjectError> {
    let mut manifest = match read_manifest(dir)? {
        Some(Ok(parsed)) => parsed.manifest,
        Some(Err(source)) => {
            return Err(ProjectError::Manifest {
                dir: dir.path().to_path_buf(),
                source,
            })
        }
        None => return Err(ProjectError::NotFound(dir.manifest())),
    };
    edit(&mut manifest.settings);
    strip_retired(&mut manifest.settings);
    write_manifest(dir, &manifest)
}

/// Drops from a manifest's `[settings]` what a project may not hold
/// (playtest PT-L3.0), at every manifest save: the old "don't ask again"
/// table, which is not read any more, and the `[settings.render]` keys only
/// the global config may set
/// ([`render::project_keys`](crate::render::project_keys)), which are
/// refused with a warning at start until they are gone.
fn strip_retired(settings: &mut toml::Table) {
    crate::actions::trust::strip_legacy(settings);
    crate::render::project_keys::strip_from_settings(settings);
}

/// Writes the manifest; one over [`manifest::MAX_MANIFEST`] is refused with
/// the old file untouched, unless it is no larger than that file.
fn write_manifest(dir: &ProjectDir, m: &Manifest) -> Result<(), ProjectError> {
    let text = m.to_toml().map_err(|e| ProjectError::Io {
        what: "cannot write",
        path: dir.manifest(),
        source: io::Error::other(e),
    })?;
    fsutil::write_shrinking(&dir.manifest(), text.as_bytes(), manifest::MAX_MANIFEST)
        .map_err(io_err("cannot write", &dir.manifest()))
}

/// Checks, without creating, writing or locking anything, whether
/// [`Project::open`] with `mode` would succeed for `path` right now (for an
/// in-app switch, before hexe restarts). Returns the absolute path.
/// `parent_made_on_open`: the parent is the projects root, which opening
/// creates, so a missing one is fine.
pub fn preflight(
    path: &Path,
    mode: OpenMode,
    parent_made_on_open: bool,
) -> Result<PathBuf, ProjectError> {
    let abs = std::path::absolute(path).map_err(io_err("cannot resolve", path))?;
    let dir = ProjectDir::new(abs.clone());
    match inspect(&abs)? {
        Inspected::Missing => {
            if mode == OpenMode::Open {
                return Err(ProjectError::NotFound(abs));
            }
            if !parent_made_on_open && !abs.parent().is_some_and(Path::is_dir) {
                return Err(ProjectError::NoParent(abs));
            }
            Ok(abs)
        }
        Inspected::HasManifest | Inspected::Adoptable { .. } if mode == OpenMode::Create => {
            Err(ProjectError::Exists(abs))
        }
        Inspected::HasManifest | Inspected::Adoptable { .. } => {
            if let Some(Err(e)) = read_manifest(&dir)? {
                if refuses(&e) {
                    return Err(ProjectError::Manifest {
                        dir: abs,
                        source: e,
                    });
                }
                corrupt_is_ours(&dir)?;
            }
            match ProjectLock::is_held(&abs) {
                Ok(Some(pid)) => Err(ProjectError::Locked { dir: abs, pid }),
                Ok(None) => Ok(abs),
                Err(source) => Err(ProjectError::Io {
                    what: "cannot check the lock of",
                    path: abs,
                    source,
                }),
            }
        }
    }
}

/// One project found by [`list`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectSummary {
    /// Its directory.
    pub path: PathBuf,
    /// The directory name (what `--project <name>` takes).
    pub dir_name: String,
    /// What its manifest says.
    pub state: SummaryState,
    /// Whether another process has it open (and its pid).
    pub locked: Option<Option<u32>>,
}

/// The manifest side of a [`ProjectSummary`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SummaryState {
    /// A readable manifest.
    Ok {
        /// Its name.
        name: String,
        /// Its id.
        id: ProjectId,
        /// When it was created.
        created: String,
    },
    /// No manifest yet (an earlier build's directory; migrated on open).
    Legacy,
    /// The manifest is unusable: why.
    Unreadable(String),
}

/// The projects under `root` (`<data>/projects`), by directory name.
/// Read-only: nothing is created, migrated or locked. A missing root is
/// no projects.
pub fn list(root: &Path) -> io::Result<Vec<ProjectSummary>> {
    let entries = match fs::read_dir(root) {
        Ok(e) => e,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut out = Vec::new();
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let dir_name = entry.file_name().to_string_lossy().into_owned();
        let dir = ProjectDir::new(path.clone());
        let state = match read_manifest(&dir) {
            Ok(Some(Ok(p))) => SummaryState::Ok {
                name: p.manifest.name,
                id: p.manifest.id,
                created: p.manifest.created,
            },
            Ok(Some(Err(e))) => SummaryState::Unreadable(e.to_string()),
            // Listed only if opening it would adopt it: a folder of other
            // files, or of what a moved project left behind (CQ-1), is not
            // a project and was listed as one, then refused.
            Ok(None) if !matches!(inspect(&path), Ok(Inspected::Adoptable { .. })) => continue,
            Ok(None) => SummaryState::Legacy,
            Err(e) => SummaryState::Unreadable(e.to_string()),
        };
        let locked = ProjectLock::is_held(&path).unwrap_or(None);
        out.push(ProjectSummary {
            path,
            dir_name,
            state,
            locked,
        });
    }
    out.sort_by(|a, b| a.dir_name.cmp(&b.dir_name));
    Ok(out)
}

#[cfg(test)]
mod tests;
