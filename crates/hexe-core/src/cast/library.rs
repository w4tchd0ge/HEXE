//! Saving a Cast (QC2): `<dir>/<id>.toml`, written atomically and 0600 into
//! a 0700 folder (the recipe library's rules), never through a symlink and
//! never over an existing file unless asked. Blocking file I/O; call it off
//! the UI thread.
//!
//! Where a saved Cast may go depends on what it names: a `file` payload
//! with an **absolute** path (one the operator typed) is only valid in the
//! operator's own `<config>/casts` ([`SaveDest::User`]); a project's
//! `casts/` folder is shareable, so it is refused there
//! ([`CastSaveError::AbsoluteInProject`]), exactly as the loader refuses
//! to read one from it.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::{Cast, CastError, PayloadSpec};
use crate::project::fsutil;

/// Which casts folder a Cast is saved to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SaveDest {
    /// The operator's `<config>/casts` (absolute file paths allowed).
    User,
    /// The project's `<project>/casts` (shareable: relative paths only).
    Project,
}

/// Why a Cast was not saved.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CastSaveError {
    /// A saved Cast with this id already exists there (ask to overwrite).
    #[error("{} exists", .0.display())]
    Exists(PathBuf),
    /// A `file` payload with an absolute path cannot go to a project.
    #[error("a saved Cast naming a file by absolute path can only go to <config>/casts (a project's casts folder is shareable)")]
    AbsoluteInProject,
    /// The target is a symlink or not a regular file.
    #[error("{} is not a regular file", .0.display())]
    NotAFile(PathBuf),
    /// Its file would be over
    /// [`MAX_CAST_FILE_BYTES`](super::MAX_CAST_FILE_BYTES), which the
    /// loader does not read.
    #[error("the Cast is too large for a file ({} KiB, at most {} KiB)", .0.div_ceil(1024), super::MAX_CAST_FILE_BYTES / 1024)]
    TooLarge(u64),
    /// The Cast does not serialise (a build-time invariant).
    #[error(transparent)]
    Invalid(#[from] CastError),
    /// Reading or writing failed.
    #[error("{0}")]
    Io(String),
}

impl From<io::Error> for CastSaveError {
    fn from(e: io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

/// The file a Cast with id `id` is saved as in `dir`.
pub fn path_for(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.toml"))
}

/// Saves `cast` as `dir/<id>.toml` (creating `dir` 0700 if needed),
/// atomically and 0600. An existing file is replaced only with
/// `overwrite`; a symlink never. Returns the path written.
pub fn save(
    dir: &Path,
    dest: SaveDest,
    cast: &Cast,
    overwrite: bool,
) -> Result<PathBuf, CastSaveError> {
    if dest == SaveDest::Project && names_absolute_file(cast) {
        return Err(CastSaveError::AbsoluteInProject);
    }
    let bytes = cast.to_toml()?;
    if bytes.len() as u64 > super::MAX_CAST_FILE_BYTES {
        return Err(CastSaveError::TooLarge(bytes.len() as u64));
    }
    if fs::symlink_metadata(dir).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(CastSaveError::NotAFile(dir.to_owned()));
    }
    fsutil::create_private_dir_all(dir)?;
    // QA (QC2): a saved Cast with this id may live under another file name
    // (hand-written or renamed); writing `<id>.toml` beside it would leave
    // two files with one id, one silently shadowing the other. That file is
    // the one that exists (and is replaced on overwrite).
    let own = path_for(dir, cast.id());
    let path = if fs::symlink_metadata(&own).is_ok() {
        own
    } else {
        file_with_id(dir, cast.id()).unwrap_or(own)
    };
    match fs::symlink_metadata(&path) {
        Ok(m) if m.file_type().is_symlink() || !m.is_file() => {
            return Err(CastSaveError::NotAFile(path));
        }
        Ok(_) if !overwrite => return Err(CastSaveError::Exists(path)),
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    fsutil::write_atomic(&path, bytes.as_bytes())?;
    Ok(path)
}

/// Another `*.toml` file directly in `dir` whose `[cast] id` is `id` (the
/// loader's file rules: hidden files skipped, at most
/// [`MAX_CAST_FILES`](super::MAX_CAST_FILES) files of at most
/// [`MAX_CAST_FILE_BYTES`](super::MAX_CAST_FILE_BYTES)). Symlinks are
/// reported too, so the caller refuses them rather than writing beside.
/// Files that do not read are skipped (they load as errors, not as `id`).
fn file_with_id(dir: &Path, id: &str) -> Option<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".toml") && !n.starts_with('.'))
        })
        .collect();
    files.sort();
    files.truncate(super::MAX_CAST_FILES);
    files.into_iter().find(|p| {
        let small =
            fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() <= super::MAX_CAST_FILE_BYTES);
        small
            && fs::read_to_string(p)
                .ok()
                .and_then(|text| text.parse::<toml::Table>().ok())
                .and_then(|t| t.get("cast")?.get("id")?.as_str().map(|found| found == id))
                .unwrap_or(false)
    })
}

/// True if `cast` reads a wordlist named by an absolute path.
pub fn names_absolute_file(cast: &Cast) -> bool {
    matches!(&cast.spec().payloads, PayloadSpec::File { path } if Path::new(path).is_absolute())
}

/// `name` as a cast id: lower-case ASCII letters, digits and `-` (anything
/// else becomes `-`, runs collapse, ends trimmed, at most
/// [`MAX_ID_LEN`](super::MAX_ID_LEN)); `cast` when nothing is left.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= super::MAX_ID_LEN {
            break;
        }
    }
    let trimmed = out.trim_end_matches('-');
    if trimmed.is_empty() {
        "cast".to_owned()
    } else {
        trimmed.to_owned()
    }
}
