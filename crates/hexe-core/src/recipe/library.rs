//! The recipe library (`recipes/` next to `config.toml`) and recipe file
//! I/O: scan, load, save, import, export (docs/ux/cauldron.md §3.4–3.7,
//! §14.5).
//!
//! Everything here blocks: the TUI calls it on the blocking pool, never on
//! the UI thread. Writes are atomic (temporary file + rename; a new file is
//! hard-linked into place instead, so it can never replace one) and
//! owner-only (0600; the folder is created 0700); writing through a
//! symlink is refused. Reads are bounded to [`MAX_RECIPE_BYTES`].

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use sha2::{Digest, Sha256};
use thiserror::Error;

use super::{Recipe, RecipeErrors, MAX_RECIPE_BYTES};
use crate::project::fsutil::{self, ReadError};

/// The library folder's name inside hexe's config directory.
pub const RECIPES_DIR: &str = "recipes";
/// Most files the library reads; the rest are counted, not read.
pub const MAX_LIBRARY_FILES: usize = 500;
/// Longest file-name stem [`slug`] produces.
const MAX_SLUG: usize = 64;

/// Identity of a file's content when it was read or written, to notice a
/// change on disk before overwriting it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    len: u64,
    digest: [u8; 32],
}

impl FileStamp {
    /// The stamp of these bytes.
    pub fn of(bytes: &[u8]) -> Self {
        Self {
            len: bytes.len() as u64,
            digest: Sha256::digest(bytes).into(),
        }
    }
}

/// What the picker shows for a valid recipe file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipeSummary {
    /// The recipe's name.
    pub name: String,
    /// Number of operations.
    pub operations: usize,
    /// The optional description.
    pub description: Option<String>,
    /// The file holds a secret argument's value (`key in file` in the Open
    /// picker, TX-T8).
    pub secrets: bool,
    /// Arguments still to fill in (required ones not given, withheld
    /// secrets): such a recipe loads but does not build.
    pub to_fill: usize,
}

/// One `*.toml` file of the library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryEntry {
    /// File name (`jwt-payload.toml`).
    pub file_name: String,
    /// Full path.
    pub path: PathBuf,
    /// Modification time, when the platform reports it.
    pub modified: Option<SystemTime>,
    /// The recipe, or why it cannot be used (listed disabled).
    pub recipe: Result<RecipeSummary, String>,
}

impl LibraryEntry {
    /// The name to sort and show (the file name for unreadable files).
    pub fn display_name(&self) -> &str {
        match &self.recipe {
            Ok(s) => &s.name,
            Err(_) => &self.file_name,
        }
    }
}

/// The result of reading the library folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LibraryScan {
    /// The folder does not exist yet (`Save creates it`).
    pub missing: bool,
    /// Valid and unreadable files, sorted by name (case-insensitive), then
    /// file name.
    pub entries: Vec<LibraryEntry>,
    /// `*.toml` files past [`MAX_LIBRARY_FILES`], not read.
    pub skipped: usize,
}

impl LibraryScan {
    /// Number of valid recipes.
    pub fn valid(&self) -> usize {
        self.entries.iter().filter(|e| e.recipe.is_ok()).count()
    }

    /// Number of unreadable files.
    pub fn unreadable(&self) -> usize {
        self.entries.len() - self.valid()
    }
}

/// Why a library or file operation failed.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LibraryError {
    /// No file at the path.
    #[error("no such file {}", .0.display())]
    NotFound(PathBuf),
    /// Over [`MAX_RECIPE_BYTES`].
    #[error("file is over 1 MiB")]
    TooLarge,
    /// A directory, device or FIFO.
    #[error("not a regular file")]
    NotAFile,
    /// The target (or the library folder) is a symlink: never written
    /// through.
    #[error("{} is a symlink · not written", .0.display())]
    Symlink(PathBuf),
    /// [`SaveMode::CreateNew`] or a non-replacing export hit an existing
    /// file.
    #[error("{} already exists", .0.display())]
    Exists(PathBuf),
    /// The file changed since it was opened ([`SaveMode::Replace`]).
    #[error("{} changed on disk", .0.display())]
    ChangedOnDisk(PathBuf),
    /// Not a plain `name.toml` file name.
    #[error("not a recipe file name: {0}")]
    BadFileName(String),
    /// The recipe does not validate.
    #[error("{0}")]
    Invalid(RecipeErrors),
    /// Another I/O error.
    #[error("{0}")]
    Io(String),
}

impl From<io::Error> for LibraryError {
    fn from(e: io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

/// How [`save`] treats an existing file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveMode {
    /// Refuse if the file exists ([`LibraryError::Exists`]: the Name taken
    /// dialog asks, then saves with `Replace { expected: None }`).
    CreateNew,
    /// Overwrite; with `expected`, only if the file still has that content
    /// (else [`LibraryError::ChangedOnDisk`]); a removed file is created.
    Replace {
        /// The stamp from [`load`] or the last [`save`].
        expected: Option<FileStamp>,
    },
}

/// Reads up to [`MAX_RECIPE_BYTES`] of a file, mapping errors.
fn read(path: &Path) -> Result<Vec<u8>, LibraryError> {
    fsutil::read_bounded(path, MAX_RECIPE_BYTES as u64).map_err(|e| match e {
        ReadError::NotFound => LibraryError::NotFound(path.to_owned()),
        ReadError::TooLarge(_) => LibraryError::TooLarge,
        ReadError::NotAFile => LibraryError::NotAFile,
        ReadError::Io(e) => e.into(),
    })
}

fn is_symlink(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// Reads and validates a recipe file (Open, Import); the stamp guards a
/// later [`save`] over it.
pub fn load(path: &Path) -> Result<(Recipe, FileStamp), LibraryError> {
    load_with(path, &crate::ops::OpRegistry::installed())
}

/// [`load`] against the operations `ops` holds.
pub fn load_with(
    path: &Path,
    ops: &dyn crate::ops::OpLookup,
) -> Result<(Recipe, FileStamp), LibraryError> {
    if is_symlink(path) {
        return Err(LibraryError::Symlink(path.to_owned()));
    }
    let bytes = read(path)?;
    let recipe = Recipe::from_toml_with(&bytes, ops).map_err(LibraryError::Invalid)?;
    Ok((recipe, FileStamp::of(&bytes)))
}

/// Import: reads and validates any recipe file (symlinks are followed for
/// reading, unlike the library).
pub fn import(path: &Path) -> Result<Recipe, LibraryError> {
    let bytes = read(path)?;
    // A process step from a file arrives off and unapproved (PT-L3.3).
    Recipe::from_toml(&bytes)
        .map(|r| r.with_process_steps_off())
        .map_err(LibraryError::Invalid)
}

/// Whether `name` is a library file name: `*.toml`, not hidden, no path
/// separators.
fn is_library_name(name: &str) -> bool {
    !name.starts_with('.')
        && !name.contains(['/', '\\'])
        && name.len() > ".toml".len()
        && name
            .get(name.len() - ".toml".len()..)
            .is_some_and(|ext| ext.eq_ignore_ascii_case(".toml"))
}

/// Reads the library folder: `*.toml` regular files directly in `dir`
/// (no subfolders, hidden files or symlinks), at most
/// [`MAX_LIBRARY_FILES`], each validated.
pub fn scan(dir: &Path) -> Result<LibraryScan, LibraryError> {
    if is_symlink(dir) {
        return Err(LibraryError::Symlink(dir.to_owned()));
    }
    let read_dir = match fs::read_dir(dir) {
        Ok(r) => r,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Ok(LibraryScan {
                missing: true,
                ..LibraryScan::default()
            })
        }
        Err(e) => return Err(e.into()),
    };
    let mut names: Vec<String> = Vec::new();
    for entry in read_dir.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        // `file_type` does not follow symlinks.
        if is_library_name(&name) && entry.file_type().is_ok_and(|t| t.is_file()) {
            names.push(name);
        }
    }
    names.sort_unstable();
    let skipped = names.len().saturating_sub(MAX_LIBRARY_FILES);
    names.truncate(MAX_LIBRARY_FILES);
    let mut entries: Vec<LibraryEntry> = names
        .into_iter()
        .map(|file_name| {
            let path = dir.join(&file_name);
            let modified = fs::symlink_metadata(&path).and_then(|m| m.modified()).ok();
            let recipe = load(&path)
                .map(|(r, _)| RecipeSummary {
                    secrets: r.has_secrets(&crate::ops::OpRegistry::installed()),
                    to_fill: r
                        .missing_arguments(&crate::ops::OpRegistry::installed())
                        .len(),
                    operations: r.operations.len(),
                    name: r.name,
                    description: r.description,
                })
                .map_err(|e| e.to_string());
            LibraryEntry {
                file_name,
                path,
                modified,
                recipe,
            }
        })
        .collect();
    entries.sort_by(|a, b| {
        let key = |e: &LibraryEntry| e.display_name().to_lowercase();
        key(a)
            .cmp(&key(b))
            .then_with(|| a.file_name.cmp(&b.file_name))
    });
    Ok(LibraryScan {
        missing: false,
        entries,
        skipped,
    })
}

/// A saved recipe as the selection and payload pickers list it (TX-T9).
#[derive(Debug, Clone, PartialEq)]
pub struct ShelfRecipe {
    /// The library name: the file stem (`prefs-dark` for
    /// `prefs-dark.toml`), the reference a check's `recipe = "…"`, a Cast's
    /// `recipe` and a Ritual rule use.
    pub stem: String,
    /// The recipe as loaded.
    pub recipe: Recipe,
    /// The file's stamp when it was read, so a recipe opened from a
    /// picker saves back over the same file (QA-TX9-T5).
    pub stamp: FileStamp,
}

/// The library's valid recipes, loaded, in [`scan`]'s order. Unreadable
/// files and files whose extension is not exactly `.toml` (a reference
/// names `<stem>.toml`) are left out; a missing folder is an empty list.
pub fn shelf(dir: &Path) -> Result<Vec<ShelfRecipe>, LibraryError> {
    let scan = scan(dir)?;
    let mut out = Vec::new();
    for entry in scan.entries {
        if entry.recipe.is_err() {
            continue;
        }
        let Some(stem) = entry.file_name.strip_suffix(".toml") else {
            continue;
        };
        if let Ok((recipe, stamp)) = load(&entry.path) {
            out.push(ShelfRecipe {
                stem: stem.to_owned(),
                recipe,
                stamp,
            });
        }
    }
    Ok(out)
}

/// The error for a library reference that names no file: the recipe was
/// renamed or deleted since the reference was written (TX-T9).
pub fn missing_reference(name: &str) -> String {
    format!("no saved recipe \"{name}\" in the library (renamed or deleted?)")
}

/// Windows device names, refused as file stems everywhere so a library
/// can be copied between systems.
const RESERVED: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// The file stem for a recipe name: lower-case ASCII letters, digits and
/// `-` (everything else becomes `-`, runs collapse, ends trimmed, at most
/// 64), `recipe` when nothing is left; a reserved device name gets
/// `-recipe` appended.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= MAX_SLUG {
            break;
        }
    }
    let trimmed = out.trim_end_matches('-');
    let stem = if trimmed.is_empty() {
        "recipe"
    } else {
        trimmed
    };
    if RESERVED.contains(&stem) {
        format!("{stem}-recipe")
    } else {
        stem.to_owned()
    }
}

/// `slug(name).toml`.
pub fn file_name_for(name: &str) -> String {
    format!("{}.toml", slug(name))
}

/// The first of `stem.toml`, `stem-2.toml`, `stem-3.toml`, … not present
/// in `dir` (None after 10 000 tries).
pub fn next_free_file_name(dir: &Path, name: &str) -> Option<String> {
    let stem = slug(name);
    (1..10_000u32)
        .map(|n| {
            if n == 1 {
                format!("{stem}.toml")
            } else {
                format!("{stem}-{n}.toml")
            }
        })
        .find(|f| fs::symlink_metadata(dir.join(f)).is_err())
}

/// Saves `recipe` as `dir/file_name` (creating `dir` 0700 if needed),
/// atomically and 0600. Returns the new stamp. A library file is the
/// operator's own: secret arguments are **stored** in it as written (it is
/// never group- or world-readable); [`export`] and share strings withhold
/// them.
pub fn save(
    dir: &Path,
    file_name: &str,
    recipe: &Recipe,
    mode: SaveMode,
) -> Result<FileStamp, LibraryError> {
    save_with(
        dir,
        file_name,
        recipe,
        &crate::ops::OpRegistry::installed(),
        mode,
    )
}

/// [`save`] against the operations `ops` holds.
pub fn save_with(
    dir: &Path,
    file_name: &str,
    recipe: &Recipe,
    ops: &dyn crate::ops::OpLookup,
    mode: SaveMode,
) -> Result<FileStamp, LibraryError> {
    if !is_library_name(file_name) {
        return Err(LibraryError::BadFileName(file_name.to_owned()));
    }
    recipe.validate_with(ops).map_err(LibraryError::Invalid)?;
    if is_symlink(dir) {
        return Err(LibraryError::Symlink(dir.to_owned()));
    }
    fsutil::create_private_dir_all(dir)?;
    let path = dir.join(file_name);
    check_target(&path, mode)?;
    let bytes = recipe.to_toml();
    write(&path, &bytes, mode)?;
    Ok(FileStamp::of(&bytes))
}

/// Writes after [`check_target`]: `CreateNew` with the non-replacing
/// [`fsutil::write_new_atomic`], so a file (or symlink) that appeared since
/// the check is never replaced (QA-1607); `Replace` with a rename. A file
/// [`read`] would refuse is not written (CRASHFILES-7).
fn write(path: &Path, bytes: &[u8], mode: SaveMode) -> Result<(), LibraryError> {
    if bytes.len() > MAX_RECIPE_BYTES {
        return Err(LibraryError::TooLarge);
    }
    match mode {
        SaveMode::CreateNew => fsutil::write_new_atomic(path, bytes).map_err(|e| {
            if e.kind() != io::ErrorKind::AlreadyExists {
                e.into()
            } else if is_symlink(path) {
                LibraryError::Symlink(path.to_owned())
            } else {
                LibraryError::Exists(path.to_owned())
            }
        }),
        SaveMode::Replace { .. } => Ok(fsutil::write_atomic(path, bytes)?),
    }
}

/// Refuses a symlink, an existing file under `CreateNew`, or a changed one.
fn check_target(path: &Path, mode: SaveMode) -> Result<(), LibraryError> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    if meta.file_type().is_symlink() {
        return Err(LibraryError::Symlink(path.to_owned()));
    }
    if !meta.is_file() {
        return Err(LibraryError::NotAFile);
    }
    match mode {
        SaveMode::CreateNew => Err(LibraryError::Exists(path.to_owned())),
        SaveMode::Replace { expected: None } => Ok(()),
        SaveMode::Replace {
            expected: Some(stamp),
        } => {
            let now = match read(path) {
                Ok(bytes) => FileStamp::of(&bytes),
                // Grown past the cap: certainly not what was opened.
                Err(LibraryError::TooLarge) => {
                    return Err(LibraryError::ChangedOnDisk(path.to_owned()))
                }
                Err(e) => return Err(e),
            };
            if now == stamp {
                Ok(())
            } else {
                Err(LibraryError::ChangedOnDisk(path.to_owned()))
            }
        }
    }
}

/// Export: writes `recipe` to `path` (an absolute path the TUI resolved),
/// atomically and 0600, **with every secret argument withheld** (an exported
/// file is for someone else; the library file keeps them). The parent
/// folder must exist. An existing file is replaced only with `replace`; a
/// symlink never.
pub fn export(path: &Path, recipe: &Recipe, replace: bool) -> Result<(), LibraryError> {
    export_with(
        path,
        recipe,
        &crate::ops::OpRegistry::installed(),
        replace,
        super::Secrets::Strip,
    )
}

/// [`export`] against the operations `ops` holds; `Secrets::Include` keeps
/// the secrets (the operator's explicit, confirmed choice).
pub fn export_with(
    path: &Path,
    recipe: &Recipe,
    ops: &dyn crate::ops::OpLookup,
    replace: bool,
    secrets: super::Secrets,
) -> Result<(), LibraryError> {
    recipe.validate_with(ops).map_err(LibraryError::Invalid)?;
    // An export writes process steps switched off (PT-L3.3).
    let off = recipe.with_process_steps_off();
    let recipe = &off;
    let stripped;
    let recipe = match secrets {
        super::Secrets::Strip => {
            stripped = recipe.without_secrets(ops);
            &stripped
        }
        super::Secrets::Include => recipe,
    };
    let mode = if replace {
        SaveMode::Replace { expected: None }
    } else {
        SaveMode::CreateNew
    };
    check_target(path, mode)?;
    write(path, &recipe.to_toml(), mode)
}
