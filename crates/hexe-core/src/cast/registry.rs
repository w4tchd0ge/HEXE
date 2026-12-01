//! The [`CastRegistry`] and the casts-folder loader (QC1), the scanner check
//! loader's pattern: built-ins → `<config>/casts/` → `<project>/casts/`, a
//! later id shadowing an earlier one in place, every refused file collected
//! (never dropped silently, never fatal to its neighbours). Loading does
//! blocking file I/O; call it off the UI thread.

use std::path::{Path, PathBuf};

use super::{Cast, CastError, FileTrust};
use crate::project::fsutil::{io_reason, read_bounded, real_path_within, ReadError};

/// Most cast files read from one directory.
pub const MAX_CAST_FILES: usize = 512;
/// Largest cast file read.
pub const MAX_CAST_FILE_BYTES: u64 = 64 * 1024;

/// The shipped casts, in menu order (the byte-range cast first of all).
const BUILTIN_CASTS: &[(&str, &str)] = &[
    ("bytes-00-ff.toml", include_str!("casts/bytes-00-ff.toml")),
    (
        "bytes-00-ff-raw.toml",
        include_str!("casts/bytes-00-ff-raw.toml"),
    ),
    (
        "ascii-printable.toml",
        include_str!("casts/ascii-printable.toml"),
    ),
    (
        "special-chars.toml",
        include_str!("casts/special-chars.toml"),
    ),
    ("digits-0-999.toml", include_str!("casts/digits-0-999.toml")),
];

/// The loaded casts, in menu order. Cloning clones every cast.
#[derive(Debug, Clone, Default)]
pub struct CastRegistry {
    casts: Vec<Cast>,
}

impl CastRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// The built-in casts. The `Err` is a build-time invariant (a shipped
    /// file is malformed) the tests exercise.
    pub fn builtin() -> Result<Self, CastError> {
        let casts = BUILTIN_CASTS
            .iter()
            .map(|(_, src)| Cast::from_toml(src.as_bytes()))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self { casts })
    }

    /// Adds `cast`, replacing any earlier one with the same id in place (so
    /// a shadowed built-in keeps its menu position).
    pub fn push(&mut self, cast: Cast) {
        if let Some(slot) = self.casts.iter_mut().find(|c| c.id() == cast.id()) {
            *slot = cast;
        } else {
            self.casts.push(cast);
        }
    }

    /// The cast with id `id`.
    pub fn get(&self, id: &str) -> Option<&Cast> {
        self.casts.iter().find(|c| c.id() == id)
    }

    /// Every cast, in menu order: built-ins first (the byte-range cast
    /// leading), then the user's and the project's in file-name order.
    pub fn list(&self) -> &[Cast] {
        &self.casts
    }

    /// True if `id` is a shipped Cast's id (a saved one with it shadows
    /// the built-in).
    pub fn is_builtin_id(id: &str) -> bool {
        Self::builtin().is_ok_and(|r| r.get(id).is_some())
    }

    /// Number of casts.
    pub fn len(&self) -> usize {
        self.casts.len()
    }

    /// True when no cast is loaded.
    pub fn is_empty(&self) -> bool {
        self.casts.is_empty()
    }
}

/// One cast file that did not load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CastFileError {
    /// The file.
    pub path: PathBuf,
    /// Why it was refused (positioned for TOML errors).
    pub message: String,
}

/// What [`load_cast_dir`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CastDirReport {
    /// Ids loaded, in file-name order.
    pub loaded: Vec<String>,
    /// Ids that replaced a cast already in the registry.
    pub shadowed: Vec<String>,
    /// Files refused.
    pub errors: Vec<CastFileError>,
    /// More than [`MAX_CAST_FILES`] files; the rest were not read.
    pub truncated: bool,
}

impl CastDirReport {
    /// True when nothing was loaded and nothing went wrong.
    pub fn is_empty(&self) -> bool {
        self.loaded.is_empty() && self.errors.is_empty() && !self.truncated
    }
}

/// Loads every `*.toml` file directly in `dir` (hidden files skipped) into
/// `registry`, in file-name order. A missing directory is an empty report.
/// `file` payloads resolve relative to `dir` and must stay inside it
/// ([`FileTrust::Confined`]: a project's shareable `casts/`).
pub fn load_cast_dir(dir: &Path, registry: &mut CastRegistry) -> CastDirReport {
    load_cast_dir_trusted(dir, registry, FileTrust::Confined)
}

/// [`load_cast_dir`] with `trust` judging `file` paths: the operator's
/// own `<config>/casts` loads with [`FileTrust::UserConfig`] (absolute
/// paths allowed), a project's with [`FileTrust::Confined`].
pub fn load_cast_dir_trusted(
    dir: &Path,
    registry: &mut CastRegistry,
    trust: FileTrust,
) -> CastDirReport {
    let mut report = CastDirReport::default();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return report,
        Err(e) => {
            report.errors.push(CastFileError {
                path: dir.to_path_buf(),
                message: e.to_string(),
            });
            return report;
        }
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| is_cast_file(p))
        .collect();
    files.sort();
    if files.len() > MAX_CAST_FILES {
        files.truncate(MAX_CAST_FILES);
        report.truncated = true;
    }
    // QA-2417: a cast file that is a link out of the folder is refused
    // unread (the folder rule payload `file` paths already follow).
    let root = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    for path in files {
        match load_one(&path, &root, dir, trust) {
            Ok(cast) => {
                let id = cast.id().to_owned();
                if registry.get(&id).is_some() {
                    report.shadowed.push(id.clone());
                }
                registry.push(cast);
                report.loaded.push(id);
            }
            Err(message) => report.errors.push(CastFileError { path, message }),
        }
    }
    report
}

fn is_cast_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    name.ends_with(".toml") && !name.starts_with('.') && path.is_file()
}

fn load_one(path: &Path, root: &Path, dir: &Path, trust: FileTrust) -> Result<Cast, String> {
    let real = match real_path_within(root, path) {
        Ok(Some(real)) => real,
        Ok(None) => return Err("is a link pointing outside the casts folder; not read".to_owned()),
        Err(e) => return Err(io_reason(&e)),
    };
    let bytes = read_bounded(&real, MAX_CAST_FILE_BYTES).map_err(|e| match e {
        ReadError::TooLarge(len) => {
            format!("cast file is too large ({len} bytes, at most {MAX_CAST_FILE_BYTES})")
        }
        ReadError::NotFound => "no such file".to_owned(),
        ReadError::NotAFile => "not a regular file".to_owned(),
        ReadError::Io(e) => io_reason(&e),
    })?;
    Cast::from_toml_trusted(&bytes, dir, trust).map_err(|e| e.to_string())
}
