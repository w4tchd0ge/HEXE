//! Installing a directory plugin from a ZIP archive (PC11,
//! `docs/EXTENSIONS.md` "Installing from a ZIP archive").
//!
//! **Nothing here runs plugin code, grants anything or loads anything.**
//! [`install_zip`] turns an archive into a plugin folder under the plugins
//! folder, and that is all: the folder is then exactly like one the user
//! copied in by hand. Its files hash to a new [`PluginHash`], so consent is
//! asked again on enable and a pinned autoload no longer matches; installing
//! never bypasses either.
//!
//! The archive is hostile input. It is read whole into memory (at most
//! [`MAX_ARCHIVE_BYTES`]) and every entry is checked before one byte is
//! written:
//!
//! - **Paths** ([`normalize_entry`]): relative, `/`-separated, printable
//!   ASCII only, no `.`/`..`/empty part, no `\`, `:` or the other
//!   characters Windows cannot hold, no device names (`con`, `nul.txt`),
//!   no part ending in `.` or space, at most [`MAX_DEPTH`] folders deep.
//!   Two entries that name the same path, also when they differ only in
//!   case, a local header that disagrees with the central directory, or a file that is also a folder, are refused.
//! - **Kinds**: regular files and folders only. A symlink, FIFO, device or
//!   socket (by its Unix mode) is refused, never created.
//! - **Content**: stored or deflate only; an encrypted entry is refused.
//!   Every size is checked as read, never trusted from the headers: an
//!   entry over [`MAX_PACKAGE_BYTES`], all entries over it together, an
//!   entry that inflates more than [`MAX_RATIO`] times, a size or CRC that
//!   does not match its header, or more than [`MAX_ARCHIVE_ENTRIES`]
//!   entries is refused.
//! - **The plugin**: the files must make a valid plugin folder by the very
//!   rules a folder on disk is read with ([`package_from`]: the manifest,
//!   the entry file, [`MAX_PACKAGE_FILES`] files, [`MAX_PACKAGE_DIRS`]
//!   folders). `plugin.toml` may sit at the top of the archive or in one
//!   folder that holds everything (`acme-oast/plugin.toml`); a macOS
//!   `__MACOSX/` folder is left out.
//!
//! Then the files are written into a fresh **staging** folder next to the
//! plugins folder (`<plugins>/../.plugin-install/`, never inside it, so a
//! scan cannot see a half-written plugin), read back with
//! [`read_package`] (the hash must be the one checked), and renamed into
//! `<plugins>/<id>`. An existing plugin, the folder of that name or the
//! folder that holds that id, is replaced only with `overwrite`; the old
//! folder is moved aside and put back if the rename fails. On any failure
//! the staging folder is removed: a failed install leaves no trace.
//!
//! Installs are serialized in the process ([`INSTALL_LOCK`]). The work is
//! blocking file I/O: callers run it off the UI thread (rule 5).

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

use super::manifest::{quote, ManifestError};
use super::package::{
    package_from, read_package, scan_dir, FileKind, Found, PackageFile, PluginHash,
    MAX_PACKAGE_BYTES, MAX_PACKAGE_DIRS, MAX_PACKAGE_FILES,
};

/// Largest archive file read (the plugin's own cap plus room for headers
/// and folder entries; a bigger file is refused before it is read).
pub const MAX_ARCHIVE_BYTES: u64 = MAX_PACKAGE_BYTES + 1024 * 1024;
/// Most entries (files and folders) in one archive.
pub const MAX_ARCHIVE_ENTRIES: usize = 2 * (MAX_PACKAGE_FILES + MAX_PACKAGE_DIRS);
/// Most a single entry may inflate, uncompressed over compressed size,
/// once it is over [`RATIO_FLOOR`] bytes.
pub const MAX_RATIO: u64 = 200;
/// Entries up to this size are not ratio-checked (a small file of one
/// repeated byte compresses very well and is no bomb).
pub const RATIO_FLOOR: u64 = 64 * 1024;
/// Deepest folder nesting of an entry (the plugin folder rule).
pub const MAX_DEPTH: usize = 8;
/// Longest entry name, in bytes.
pub const MAX_NAME_BYTES: usize = 512;
/// Longest single path part, in bytes.
const MAX_PART_BYTES: usize = 255;
/// Where staging folders are made, under the plugins folder's parent.
pub const STAGING_DIR: &str = ".plugin-install";
/// The folder macOS's archiver adds (resource forks); left out.
const MACOSX_DIR: &str = "__MACOSX";

/// One install at a time in this process: two installs of one id must not
/// interleave their renames.
static INSTALL_LOCK: Mutex<()> = Mutex::new(());
/// Makes staging folder names unique within the process.
static STAGING_SEQ: AtomicU64 = AtomicU64::new(0);

/// Why an archive was not installed, worded for a toast. Archive text in a
/// reason is escaped and cut ([`quote`]).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum InstallError {
    /// No plugins folder is configured.
    #[error("no plugins folder")]
    NoPluginsDir,
    /// The archive file could not be opened or read (the OS reason is not
    /// shown: it may name other paths).
    #[error("the archive cannot be read")]
    Unreadable,
    /// The archive file is over [`MAX_ARCHIVE_BYTES`].
    #[error("the archive is over 5 MiB")]
    ArchiveTooBig,
    /// Not a ZIP archive, or a damaged one.
    #[error("not a valid ZIP archive")]
    NotZip,
    /// More than [`MAX_ARCHIVE_ENTRIES`] entries.
    #[error("too many entries in the archive (256)")]
    TooManyEntries,
    /// An entry name that is not a safe relative path.
    #[error("entry \"{name}\": {why}")]
    BadPath {
        /// The name, escaped and cut.
        name: String,
        /// Which rule it broke.
        why: PathRefusal,
    },
    /// Two entries name one path (also when they differ only in case, or a
    /// file is also a folder).
    #[error("entry \"{0}\" is in the archive twice")]
    Duplicate(String),
    /// The central directory names one path twice.
    #[error("an entry is in the archive twice")]
    DuplicateName,
    /// A local header does not match the central directory.
    #[error("the archive's headers do not agree")]
    Inconsistent,
    /// A symlink entry.
    #[error("entry \"{0}\" is a symlink")]
    Symlink(String),
    /// A FIFO, device or socket entry.
    #[error("entry \"{0}\" is not a file or folder")]
    SpecialFile(String),
    /// An encrypted entry.
    #[error("entry \"{0}\" is encrypted")]
    Encrypted(String),
    /// A compression other than stored or deflate.
    #[error("entry \"{0}\" uses an unsupported compression")]
    Compression(String),
    /// One entry inflates past [`MAX_PACKAGE_BYTES`].
    #[error("entry \"{0}\" is over 4 MiB")]
    EntryTooBig(String),
    /// All entries together inflate past [`MAX_PACKAGE_BYTES`].
    #[error("the plugin is over 4 MiB")]
    TooBig,
    /// An entry inflates more than [`MAX_RATIO`] times.
    #[error("entry \"{0}\" inflates too much")]
    Ratio(String),
    /// An entry's bytes do not match its header (size or CRC).
    #[error("entry \"{0}\" is damaged")]
    Damaged(String),
    /// The files do not make a valid plugin folder.
    #[error("{0}")]
    Manifest(ManifestError),
    /// The id cannot name a folder (`.`, `..`).
    #[error("id \"{0}\" cannot name a folder")]
    BadFolder(String),
    /// A plugin with this id, or a folder of this name, exists and
    /// `overwrite` was not given.
    #[error("{id}: folder {folder} is already there")]
    Exists {
        /// The id, quoted.
        id: String,
        /// The folder, quoted.
        folder: String,
    },
    /// Writing, reading back or moving the files failed; nothing was
    /// installed (the OS reason is logged, not shown).
    #[error("could not write the plugin folder ({0})")]
    Io(&'static str),
    /// The files read back are not the files checked (something else
    /// wrote into the staging folder).
    #[error("the staged files changed while they were installed")]
    Changed,
}

/// Which path rule an entry name broke.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PathRefusal {
    /// The empty name (or only `/`).
    #[error("empty name")]
    Empty,
    /// Longer than [`MAX_NAME_BYTES`], or a part over 255 bytes.
    #[error("name too long")]
    TooLong,
    /// Not UTF-8, not printable ASCII, or a character Windows cannot hold
    /// (`< > : " | ? *`).
    #[error("character not allowed")]
    BadChar,
    /// Starts with `/` (or a drive letter, refused as `:`).
    #[error("absolute path")]
    Absolute,
    /// Holds `\` (a Windows separator, so a second way to write `..`).
    #[error("backslash in the name")]
    Backslash,
    /// A `..` part.
    #[error("\"..\" in the path")]
    Parent,
    /// A `.` part or an empty part (`a//b`).
    #[error("\".\" or empty part in the path")]
    Dot,
    /// A part ending in `.` or a space, or starting with a space.
    #[error("a part starts with a space or ends with \".\" or a space")]
    Trailing,
    /// A Windows device name (`con`, `nul.txt`, `com1`).
    #[error("reserved device name")]
    Device,
    /// More than [`MAX_DEPTH`] folders deep.
    #[error("too deep (8 folders)")]
    TooDeep,
}

/// One checked entry name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryPath {
    /// The path, `/`-separated, without a trailing `/`.
    pub path: String,
    /// The name ended in `/`: a folder.
    pub dir: bool,
}

/// Checks one raw entry name and returns it as a safe relative path. The
/// rules are in the module documentation; nothing here touches the disk.
pub fn normalize_entry(raw: &[u8]) -> Result<EntryPath, PathRefusal> {
    if raw.len() > MAX_NAME_BYTES {
        return Err(PathRefusal::TooLong);
    }
    let name = std::str::from_utf8(raw).map_err(|_| PathRefusal::BadChar)?;
    if name.contains('\\') {
        return Err(PathRefusal::Backslash);
    }
    if name.starts_with('/') {
        return Err(PathRefusal::Absolute);
    }
    if name
        .bytes()
        .any(|b| !(0x20..0x7f).contains(&b) || b"<>:\"|?*".contains(&b))
    {
        return Err(PathRefusal::BadChar);
    }
    let (body, dir) = match name.strip_suffix('/') {
        Some(body) => (body, true),
        None => (name, false),
    };
    if body.is_empty() {
        return Err(PathRefusal::Empty);
    }
    let parts: Vec<&str> = body.split('/').collect();
    for part in &parts {
        match *part {
            ".." => return Err(PathRefusal::Parent),
            "" | "." => return Err(PathRefusal::Dot),
            _ => {}
        }
        if part.len() > MAX_PART_BYTES {
            return Err(PathRefusal::TooLong);
        }
        if part.starts_with(' ') || part.ends_with(' ') || part.ends_with('.') {
            return Err(PathRefusal::Trailing);
        }
        if is_device(part) {
            return Err(PathRefusal::Device);
        }
    }
    // Folders above the entry, plus the entry itself when it is one.
    let folders = if dir { parts.len() } else { parts.len() - 1 };
    if folders > MAX_DEPTH {
        return Err(PathRefusal::TooDeep);
    }
    Ok(EntryPath {
        path: body.to_owned(),
        dir,
    })
}

/// True for a Windows device name, with or without an extension.
fn is_device(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or(part).to_ascii_lowercase();
    matches!(stem.as_str(), "con" | "prn" | "aux" | "nul")
        || ((stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit())
}

/// What an install did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    /// The plugin id (from its manifest).
    pub id: String,
    /// The folder under the plugins folder it was installed as.
    pub folder: String,
    /// The hash of its files (what a grant would be pinned to).
    pub hash: PluginHash,
    /// How many files it has.
    pub files: usize,
    /// An existing folder was replaced (`overwrite`).
    pub replaced: bool,
}

/// Reads the archive at `archive` and installs the plugin in it under
/// `plugins_dir` (created if missing). Refuses to replace an existing
/// plugin unless `overwrite`. Blocking: run it off the UI thread.
pub fn install_zip(
    archive: &Path,
    plugins_dir: &Path,
    overwrite: bool,
) -> Result<Installed, InstallError> {
    let bytes = read_archive_file(archive)?;
    install_bytes(&bytes, plugins_dir, overwrite)
}

/// [`install_zip`] over archive bytes already in memory.
pub fn install_bytes(
    bytes: &[u8],
    plugins_dir: &Path,
    overwrite: bool,
) -> Result<Installed, InstallError> {
    if bytes.len() as u64 > MAX_ARCHIVE_BYTES {
        return Err(InstallError::ArchiveTooBig);
    }
    let files = extract(bytes)?;
    // The folder rules on disk (manifest, entry, caps) decide, before any
    // write; the folder name is not known yet and not part of the hash.
    let package = package_from("", files).map_err(InstallError::Manifest)?;
    let id = package.manifest.id.clone();
    if id.bytes().all(|b| b == b'.') {
        return Err(InstallError::BadFolder(quote(&id)));
    }
    let _one = INSTALL_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    std::fs::create_dir_all(plugins_dir).map_err(|e| io("plugins folder", &e))?;
    // A symlinked plugins folder: stage beside where it really is, so the
    // final rename stays on one file system.
    let plugins_dir = &plugins_dir
        .canonicalize()
        .map_err(|e| io("plugins folder", &e))?;
    let folder = target_folder(plugins_dir, &id);
    let live = plugins_dir.join(&folder);
    let exists = std::fs::symlink_metadata(&live).is_ok();
    if exists && !overwrite {
        return Err(InstallError::Exists {
            id: quote(&id),
            folder: quote(&folder),
        });
    }
    let staging = Staging::new(plugins_dir, &id)?;
    write_files(staging.path(), &package.files)?;
    let back = read_package(staging.path(), &folder).map_err(InstallError::Manifest)?;
    if back.hash != package.hash {
        return Err(InstallError::Changed);
    }
    let replaced = staging.commit(&live, exists)?;
    Ok(Installed {
        id,
        folder,
        hash: package.hash,
        files: package.files.len(),
        replaced,
    })
}

/// The folder plugin `id` goes into: the folder that already holds that
/// id when a scan finds one, else the id itself.
fn target_folder(plugins_dir: &Path, id: &str) -> String {
    scan_dir(plugins_dir)
        .folders
        .iter()
        .find_map(|f| match f {
            Found::Package(p) if p.manifest.id == id => Some(p.folder.clone()),
            _ => None,
        })
        .unwrap_or_else(|| id.to_owned())
}

/// Reads the archive file, at most [`MAX_ARCHIVE_BYTES`].
fn read_archive_file(path: &Path) -> Result<Vec<u8>, InstallError> {
    let meta = std::fs::metadata(path).map_err(|_| InstallError::Unreadable)?;
    if !meta.is_file() {
        return Err(InstallError::Unreadable);
    }
    if meta.len() > MAX_ARCHIVE_BYTES {
        return Err(InstallError::ArchiveTooBig);
    }
    let file = std::fs::File::open(path).map_err(|_| InstallError::Unreadable)?;
    let mut bytes = Vec::new();
    file.take(MAX_ARCHIVE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| InstallError::Unreadable)?;
    if bytes.len() as u64 > MAX_ARCHIVE_BYTES {
        return Err(InstallError::ArchiveTooBig);
    }
    Ok(bytes)
}

/// The archive's files, checked and inflated, sorted by path, with the
/// one wrapping folder (if any) taken off. A panic in the ZIP reader is
/// contained and reads as a damaged archive.
pub fn extract(bytes: &[u8]) -> Result<Vec<PackageFile>, InstallError> {
    crate::contain::contained(|| extract_inner(bytes)).unwrap_or(Err(InstallError::NotZip))
}

/// [`extract`] without the panic guard.
fn extract_inner(bytes: &[u8]) -> Result<Vec<PackageFile>, InstallError> {
    // The count the end record declares, before the reader parses (and
    // allocates for) the whole central directory.
    if end_record_count(bytes).is_some_and(|n| n > MAX_ARCHIVE_ENTRIES) {
        return Err(InstallError::TooManyEntries);
    }
    let mut zip =
        zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|_| InstallError::NotZip)?;
    if zip.len() > MAX_ARCHIVE_ENTRIES {
        return Err(InstallError::TooManyEntries);
    }
    // The reader keeps one entry per exact name: a name given twice must
    // be refused here, before it is silently dropped.
    if zip.has_duplicate_names() {
        return Err(InstallError::DuplicateName);
    }
    // A local header that says something else than the central directory
    // (another name, size or method) is the classic way to show one tool
    // one file and another tool another.
    zip.validate_header_consistency()
        .map_err(|_| InstallError::Inconsistent)?;
    // Case-folded path → is a folder. Every parent of every entry is a
    // folder, so a file that is also a folder collides here.
    let mut seen: BTreeMap<String, bool> = BTreeMap::new();
    let mut files: Vec<PackageFile> = Vec::new();
    let mut total = 0u64;
    for i in 0..zip.len() {
        let entry = zip.by_index_raw(i).map_err(|_| InstallError::NotZip)?;
        let raw = entry.name_raw().to_vec();
        let shown = quote(&String::from_utf8_lossy(&raw));
        let path = normalize_entry(&raw).map_err(|why| InstallError::BadPath {
            name: shown.clone(),
            why,
        })?;
        if path.path == MACOSX_DIR || path.path.starts_with("__MACOSX/") {
            continue;
        }
        check_kind(entry.unix_mode(), &shown)?;
        if entry.encrypted() {
            return Err(InstallError::Encrypted(shown));
        }
        let folded = path.path.to_ascii_lowercase();
        note_parents(&mut seen, &folded, &shown)?;
        match seen.get(&folded) {
            // A folder entry repeated (or implied before) is harmless.
            Some(true) if path.dir => continue,
            Some(_) => return Err(InstallError::Duplicate(shown)),
            None => {}
        }
        seen.insert(folded, path.dir);
        if path.dir {
            continue;
        }
        if files.len() >= MAX_PACKAGE_FILES {
            return Err(InstallError::Manifest(ManifestError::TooManyFiles));
        }
        let stored = match entry.compression() {
            zip::CompressionMethod::Stored => true,
            zip::CompressionMethod::Deflated => false,
            _ => return Err(InstallError::Compression(shown)),
        };
        let packed = entry.compressed_size();
        let declared = entry.size();
        if declared > MAX_PACKAGE_BYTES {
            return Err(InstallError::EntryTooBig(shown));
        }
        if total + declared > MAX_PACKAGE_BYTES {
            return Err(InstallError::TooBig);
        }
        drop(entry);
        let data = inflate(
            &mut zip,
            i,
            stored,
            packed,
            MAX_PACKAGE_BYTES - total,
            &shown,
        )?;
        if data.len() as u64 != declared {
            return Err(InstallError::Damaged(shown));
        }
        if data.len() as u64 > RATIO_FLOOR && data.len() as u64 > packed.saturating_mul(MAX_RATIO) {
            return Err(InstallError::Ratio(shown));
        }
        total += data.len() as u64;
        files.push(PackageFile {
            path: path.path,
            kind: FileKind::File,
            bytes: data,
        });
    }
    let dirs = seen.values().filter(|d| **d).count();
    unwrap_top(&mut files, dirs)?;
    files.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
    Ok(files)
}

/// The entry count of the last end-of-central-directory record in
/// `bytes` (`None`: none found, or a ZIP64 count, which the reader bounds
/// by the file's length).
fn end_record_count(bytes: &[u8]) -> Option<usize> {
    const EOCD: [u8; 4] = [0x50, 0x4b, 0x05, 0x06];
    const EOCD_LEN: usize = 22;
    let from = bytes.len().saturating_sub(EOCD_LEN + usize::from(u16::MAX));
    let tail = bytes.get(from..)?;
    let at = tail.windows(4).rposition(|w| w == EOCD)?;
    let count = tail.get(at + 10..at + 12)?;
    let n = u16::from_le_bytes([count[0], count[1]]);
    (n != u16::MAX).then_some(usize::from(n))
}

/// Records every parent folder of `folded` as a folder; a parent that is
/// a file is a collision.
fn note_parents(
    seen: &mut BTreeMap<String, bool>,
    folded: &str,
    shown: &str,
) -> Result<(), InstallError> {
    let mut at = 0;
    while let Some(slash) = folded[at..].find('/') {
        let parent = &folded[..at + slash];
        match seen.get(parent) {
            Some(false) => return Err(InstallError::Duplicate(shown.to_owned())),
            Some(true) => {}
            None => {
                seen.insert(parent.to_owned(), true);
            }
        }
        at += slash + 1;
    }
    Ok(())
}

/// Refuses an entry whose Unix mode says symlink, FIFO, device or socket.
fn check_kind(mode: Option<u32>, shown: &str) -> Result<(), InstallError> {
    const S_IFMT: u32 = 0o170_000;
    const S_IFREG: u32 = 0o100_000;
    const S_IFDIR: u32 = 0o040_000;
    const S_IFLNK: u32 = 0o120_000;
    let Some(mode) = mode else {
        return Ok(());
    };
    match mode & S_IFMT {
        0 => Ok(()),
        S_IFLNK => Err(InstallError::Symlink(shown.to_owned())),
        // The name decides file or folder (an archiver that wrote no
        // folder attribute is not lying).
        S_IFREG | S_IFDIR => Ok(()),
        _ => Err(InstallError::SpecialFile(shown.to_owned())),
    }
}

/// Inflates entry `i`, at most `room` bytes (more is
/// [`InstallError::EntryTooBig`] or [`InstallError::TooBig`]); a CRC the
/// reader finds wrong is [`InstallError::Damaged`].
fn inflate(
    zip: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>,
    i: usize,
    stored: bool,
    packed: u64,
    room: u64,
    shown: &str,
) -> Result<Vec<u8>, InstallError> {
    let entry = zip.by_index(i).map_err(|e| match e {
        zip::result::ZipError::UnsupportedArchive(_) => InstallError::Compression(shown.to_owned()),
        _ => InstallError::Damaged(shown.to_owned()),
    })?;
    // A stored entry's bytes are its compressed bytes.
    let cap = if stored { packed.min(room) } else { room };
    let mut data = Vec::new();
    entry
        .take(cap.saturating_add(1))
        .read_to_end(&mut data)
        .map_err(|_| InstallError::Damaged(shown.to_owned()))?;
    if data.len() as u64 > cap {
        return Err(if room < MAX_PACKAGE_BYTES {
            InstallError::TooBig
        } else {
            InstallError::EntryTooBig(shown.to_owned())
        });
    }
    Ok(data)
}

/// When every file sits in one top folder and `plugin.toml` is not at the
/// top, takes that folder off every path (`acme/plugin.toml` →
/// `plugin.toml`). Checks the folder count either way.
fn unwrap_top(files: &mut [PackageFile], dirs: usize) -> Result<(), InstallError> {
    let mut dirs = dirs;
    let at_top = files
        .iter()
        .any(|f| f.path == super::manifest::MANIFEST_FILE);
    if !at_top {
        let tops: BTreeSet<&str> = files
            .iter()
            .map(|f| f.path.split('/').next().unwrap_or(""))
            .collect();
        let wrapped = files.iter().all(|f| f.path.contains('/'));
        if let (true, Some(top)) = (wrapped && tops.len() == 1, tops.first()) {
            let prefix = format!("{top}/");
            for f in files.iter_mut() {
                f.path = f.path[prefix.len()..].to_owned();
            }
            dirs = dirs.saturating_sub(1);
        }
    }
    if dirs > MAX_PACKAGE_DIRS {
        return Err(InstallError::Manifest(ManifestError::TooManyFolders));
    }
    Ok(())
}

/// A fresh staging folder, removed on drop unless committed.
struct Staging {
    path: PathBuf,
    /// The `.plugin-install` folder it is in.
    root: PathBuf,
    done: bool,
}

impl Staging {
    /// Makes `<plugins>/../.plugin-install/<id>-<pid>-<n>` (the root
    /// folder must be a real folder, not a symlink).
    fn new(plugins_dir: &Path, id: &str) -> Result<Self, InstallError> {
        let parent = plugins_dir
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or(InstallError::Io("no folder above the plugins folder"))?;
        let root = parent.join(STAGING_DIR);
        match std::fs::create_dir(&root) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(io("staging folder", &e)),
        }
        let meta = std::fs::symlink_metadata(&root).map_err(|e| io("staging folder", &e))?;
        if !meta.is_dir() {
            return Err(InstallError::Io("staging folder is not a folder"));
        }
        sweep(&root);
        let n = STAGING_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = root.join(format!("{id}-{}-{n}", std::process::id()));
        // A leftover of a crashed run with this name goes first.
        if std::fs::symlink_metadata(&path).is_ok() {
            remove_any(&path);
        }
        std::fs::create_dir(&path).map_err(|e| io("staging folder", &e))?;
        Ok(Self {
            path,
            root,
            done: false,
        })
    }

    fn path(&self) -> &Path {
        &self.path
    }

    /// Moves the staged folder to `live`. With `replace`, the two are
    /// swapped in one step where the system can (Linux `renameat2`
    /// `RENAME_EXCHANGE`), so no crash leaves the plugin missing; else the
    /// folder at `live` is moved aside, put back if the move in fails, and
    /// removed after. Returns `replace`.
    fn commit(mut self, live: &Path, replace: bool) -> Result<bool, InstallError> {
        if replace && exchange(&self.path, live) {
            // The staging path now holds the old folder: drop removes it.
            return Ok(true);
        }
        let mut aside = self.path.clone().into_os_string();
        aside.push(".old");
        let aside = PathBuf::from(aside);
        if replace {
            std::fs::rename(live, &aside).map_err(|e| io("move the old folder aside", &e))?;
        }
        if let Err(e) = move_in(&self.path, live) {
            if replace {
                if let Err(back) = std::fs::rename(&aside, live) {
                    tracing::error!(error = %back, aside = %aside.display(),
                        "could not put the old plugin folder back");
                }
            }
            return Err(io("move the plugin into place", &e));
        }
        self.done = true;
        if replace {
            remove_any(&aside);
        }
        Ok(replace)
    }
}

/// Swaps `a` and `b` in one step; false when the system cannot (another
/// OS, an old kernel, a file system without it) or a test forbids it.
fn exchange(a: &Path, b: &Path) -> bool {
    #[cfg(test)]
    if tests::FAIL_MOVE_IN.with(std::cell::Cell::get) {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        use rustix::fs::{renameat_with, RenameFlags, CWD};
        match renameat_with(CWD, a, CWD, b, RenameFlags::EXCHANGE) {
            Ok(()) => return true,
            Err(e) => tracing::debug!(error = %e, "no atomic exchange; two renames"),
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (a, b);
    false
}

/// Renames the staged folder into place (a test can make it fail).
fn move_in(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    if tests::FAIL_MOVE_IN.with(std::cell::Cell::get) {
        return Err(std::io::Error::other("test: the move in fails"));
    }
    std::fs::rename(from, to)
}

/// Staging leftovers older than this are a crashed run's and are removed.
const STALE_STAGING: std::time::Duration = std::time::Duration::from_secs(3600);

/// Removes staging folders a crashed run left (older than
/// [`STALE_STAGING`]; a young one may be another process's install).
fn sweep(root: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for e in entries.flatten().take(MAX_ARCHIVE_ENTRIES) {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > STALE_STAGING);
        if old {
            remove_any(&e.path());
        }
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if !self.done {
            remove_any(&self.path);
        }
        // Only when empty: another process may be installing too.
        let _ = std::fs::remove_dir(&self.root);
    }
}

/// Removes `path` (a folder tree, a file or a symlink, never followed).
fn remove_any(path: &Path) {
    let gone = match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(_) => Ok(()),
    };
    if let Err(e) = gone {
        tracing::warn!(error = %e, path = %path.display(), "could not remove a staging folder");
    }
}

/// Writes `files` under the fresh folder `dir`: folders as needed, each
/// file new (never through an existing file or symlink).
fn write_files(dir: &Path, files: &[PackageFile]) -> Result<(), InstallError> {
    use std::io::Write as _;
    for f in files {
        let target = dir.join(&f.path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| io("create a folder", &e))?;
        }
        let mut out = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .map_err(|e| io("create a file", &e))?;
        out.write_all(&f.bytes)
            .and_then(|()| out.sync_all())
            .map_err(|e| io("write a file", &e))?;
    }
    Ok(())
}

/// Logs `e` and names the step for the user.
fn io(step: &'static str, e: &std::io::Error) -> InstallError {
    tracing::warn!(error = %e, step, "plugin install");
    InstallError::Io(step)
}

#[cfg(test)]
#[path = "install_tests.rs"]
mod tests;

#[cfg(any(test, feature = "test-support"))]
#[path = "install_testkit.rs"]
pub mod testkit;
