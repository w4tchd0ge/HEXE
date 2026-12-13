//! Directory plugins on disk (PC6, `docs/arch/plugin-contributions.md`
//! §6.7, `docs/ux/plugin-views.md` §13.2, §13.12): the scan of the plugins
//! folder, the read of one plugin folder, and the hash the grants are
//! pinned to.
//!
//! **Nothing here runs plugin code.** [`read_package`] reads every file of
//! one folder into memory (at most [`MAX_PACKAGE_FILES`] files,
//! [`MAX_PACKAGE_DIRS`] folders and [`MAX_PACKAGE_BYTES`] bytes), hashes them and parses the manifest; the
//! loader later compiles **those same bytes** ([`Package::entry_source`]),
//! so what runs is exactly what was hashed and approved.
//!
//! **Symlinks are never followed.** A symlink inside the folder is a file
//! of the plugin whose content, for the hash, is its target path (so
//! pointing it elsewhere changes the hash); nothing behind it is read. An
//! entry that is a symlink is refused (`entry "<x>" is outside the
//! folder`), as is one written with `..` or an absolute path; a symlinked
//! `plugin.toml` is refused `plugin.toml is outside the folder`. A plugin
//! folder that is itself a symlink is not a plugin folder. Anything that
//! is not a regular file, a folder or a symlink (a FIFO, a socket, a
//! device) is refused (`file "<x>" cannot be read`) and never opened. A
//! file is opened after its `lstat`, and the open file is checked to be
//! the same regular file (`fstat`), so a file swapped for a symlink in
//! between is refused, not followed.
//!
//! The hash ([`PluginHash`]) is SHA-256 over every file sorted by its
//! relative path (bytes), each as kind, path and content with their
//! lengths: a renamed, added, removed or edited file, or a retargeted
//! symlink, changes it. Hidden files count.

use std::fmt;
use std::io::Read as _;
use std::path::{Component, Path};

use sha2::{Digest, Sha256};

use super::manifest::{parse_manifest, quote, Manifest, ManifestError, MANIFEST_FILE};

/// Most files (symlinks included) in one plugin folder.
pub const MAX_PACKAGE_FILES: usize = 64;
/// Most bytes in one plugin folder.
pub const MAX_PACKAGE_BYTES: u64 = 4 * 1024 * 1024;
/// Most folders inside one plugin folder, at any depth. Folders hold no
/// bytes and are no files, so without a cap of their own a tree of empty
/// folders would be walked for as long as it is wide.
pub const MAX_PACKAGE_DIRS: usize = 64;
/// Deepest folder nesting inside a plugin folder.
const MAX_DEPTH: usize = 8;
/// Most plugin folders and scripts one scan looks at.
pub const MAX_SCAN_ENTRIES: usize = 64;
/// What the hash input starts with (a new layout gets a new tag).
const HASH_TAG: &[u8] = b"hexe.plugin-hash/v1\0";

/// The SHA-256 over every file of a plugin.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PluginHash(pub [u8; 32]);

impl PluginHash {
    /// Lower-case hex, 64 digits.
    pub fn hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The first 8 hex digits (`pinned 9f3c1a2b`).
    pub fn short(&self) -> String {
        self.hex().chars().take(8).collect()
    }

    /// Reads 64 hex digits (either case); `None` for anything else.
    pub fn from_hex(text: &str) -> Option<Self> {
        if text.len() != 64 || !text.is_ascii() {
            return None;
        }
        let mut out = [0u8; 32];
        for (i, byte) in out.iter_mut().enumerate() {
            let pair = text.get(i * 2..i * 2 + 2)?;
            *byte = u8::from_str_radix(pair, 16).ok()?;
        }
        Some(Self(out))
    }
}

impl fmt::Debug for PluginHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PluginHash({})", self.short())
    }
}

impl fmt::Display for PluginHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.hex())
    }
}

/// What a file of a plugin is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    /// A regular file: its bytes.
    File,
    /// A symlink: its target path, never followed.
    Symlink,
}

/// One file of a plugin folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageFile {
    /// Relative path, `/`-separated.
    pub path: String,
    /// File or symlink.
    pub kind: FileKind,
    /// The file's bytes, or the symlink's target path.
    pub bytes: Vec<u8>,
}

/// The hash of `files` (in any order: they are sorted here).
pub fn hash_files(files: &[PackageFile]) -> PluginHash {
    let mut sorted: Vec<&PackageFile> = files.iter().collect();
    sorted.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
    let mut h = Sha256::new();
    h.update(HASH_TAG);
    for f in sorted {
        h.update(match f.kind {
            FileKind::File => b"F",
            FileKind::Symlink => b"L",
        });
        h.update((f.path.len() as u64).to_le_bytes());
        h.update(f.path.as_bytes());
        h.update((f.bytes.len() as u64).to_le_bytes());
        h.update(&f.bytes);
    }
    PluginHash(h.finalize().into())
}

/// One plugin folder, read whole and checked.
#[derive(Debug, Clone, PartialEq)]
pub struct Package {
    /// The folder's name under the plugins folder.
    pub folder: String,
    /// Its manifest.
    pub manifest: Manifest,
    /// The hash over every file.
    pub hash: PluginHash,
    /// Every file, as read (sorted by path).
    pub files: Vec<PackageFile>,
}

impl Package {
    /// The entry file's text: the exact bytes that were hashed.
    pub fn entry_source(&self) -> Result<&str, ManifestError> {
        let file = self
            .files
            .iter()
            .find(|f| f.path == self.manifest.entry && f.kind == FileKind::File)
            .ok_or_else(|| ManifestError::EntryMissing(quote(&self.manifest.entry)))?;
        std::str::from_utf8(&file.bytes)
            .map_err(|_| ManifestError::Unreadable(quote(&self.manifest.entry)))
    }

    /// The number of files.
    pub fn file_count(&self) -> usize {
        self.files.len()
    }
}

/// What a scan found in the plugins folder.
#[derive(Debug, Clone, PartialEq)]
pub enum Found {
    /// A folder with a valid `plugin.toml`.
    Package(Box<Package>),
    /// A folder that cannot be a plugin, with why (its row is `INVALID`,
    /// named by the folder: the manifest is not trusted for a name).
    Invalid {
        /// The folder's name (lossy when not UTF-8).
        folder: String,
        /// Why.
        reason: ManifestError,
    },
}

impl Found {
    /// The folder's name.
    pub fn folder(&self) -> &str {
        match self {
            Found::Package(p) => &p.folder,
            Found::Invalid { folder, .. } => folder,
        }
    }
}

/// One scan of the plugins folder: the plugin folders (in folder-name
/// order) and the stems of the top-level `*.rhai` scripts.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Scan {
    /// Plugin folders, valid or not.
    pub folders: Vec<Found>,
    /// Bare scripts (`<stem>.rhai` at the top level), sorted.
    pub scripts: Vec<String>,
}

impl Scan {
    /// The valid package with id `id`.
    pub fn package(&self, id: &str) -> Option<&Package> {
        self.folders.iter().find_map(|f| match f {
            Found::Package(p) if p.manifest.id == id => Some(p.as_ref()),
            _ => None,
        })
    }
}

/// True for a path that holds `*.rhai` (any case).
fn is_script(path: &Path) -> bool {
    path.extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("rhai"))
}

/// Scans `dir`: each folder with a `plugin.toml` is read
/// ([`read_package`]); a folder with top-level `*.rhai` files and no
/// manifest is `INVALID` (`no plugin.toml`); other folders, symlinked
/// folders and other files are ignored. Two folders with one id: the later
/// by folder name is `INVALID`. Never runs plugin code; a missing `dir`
/// is an empty scan.
pub fn scan_dir(dir: &Path) -> Scan {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Scan::default();
    };
    let mut names: Vec<(String, std::fs::FileType, std::path::PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let kind = e.file_type().ok()?;
            Some((e.file_name().to_string_lossy().into_owned(), kind, e.path()))
        })
        .collect();
    names.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let mut scan = Scan::default();
    for (name, kind, path) in names {
        if scan.folders.len() + scan.scripts.len() >= MAX_SCAN_ENTRIES {
            break;
        }
        if kind.is_file() && is_script(&path) {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                scan.scripts.push(stem.to_owned());
            }
            continue;
        }
        if !kind.is_dir() {
            continue;
        }
        let manifest = path.join(MANIFEST_FILE);
        if std::fs::symlink_metadata(&manifest).is_err() {
            let has_scripts = std::fs::read_dir(&path).is_ok_and(|rd| {
                rd.flatten()
                    .take(MAX_PACKAGE_FILES * 4)
                    .any(|e| is_script(&e.path()))
            });
            if has_scripts {
                scan.folders.push(Found::Invalid {
                    folder: name,
                    reason: ManifestError::NoManifest,
                });
            }
            continue;
        }
        let found = match read_package(&path, &name) {
            Ok(p) => {
                let id = p.manifest.id.clone();
                let first = scan.folders.iter().find_map(|f| match f {
                    Found::Package(q) if q.manifest.id == id => Some(q.folder.clone()),
                    _ => None,
                });
                match first {
                    Some(other) => Found::Invalid {
                        folder: name,
                        reason: ManifestError::DuplicateId {
                            id: quote(&id),
                            folder: quote(&other),
                        },
                    },
                    None => Found::Package(Box::new(p)),
                }
            }
            Err(reason) => Found::Invalid {
                folder: name,
                reason,
            },
        };
        scan.folders.push(found);
    }
    scan
}

/// Reads plugin folder `dir` (named `folder`): every file, under the caps,
/// symlinks not followed; then the manifest and the entry are checked.
pub fn read_package(dir: &Path, folder: &str) -> Result<Package, ManifestError> {
    let mut files = Vec::new();
    let mut total = 0u64;
    walk(dir, "", 0, &mut files, &mut total, &mut 0)?;
    files.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
    package_from(folder, files)
}

/// Checks the manifest and entry of a folder read as `files`.
pub fn package_from(folder: &str, files: Vec<PackageFile>) -> Result<Package, ManifestError> {
    let manifest_file = files.iter().find(|f| f.path == MANIFEST_FILE);
    let manifest = match manifest_file {
        None => return Err(ManifestError::NoManifest),
        Some(f) if f.kind == FileKind::Symlink => return Err(ManifestError::ManifestOutside),
        Some(f) => parse_manifest(&f.bytes)?,
    };
    check_entry(&manifest.entry, &files)?;
    let hash = hash_files(&files);
    Ok(Package {
        folder: folder.to_owned(),
        manifest,
        hash,
        files,
    })
}

/// The entry must be a relative path of plain parts naming a regular file
/// of the folder.
fn check_entry(entry: &str, files: &[PackageFile]) -> Result<(), ManifestError> {
    let path = Path::new(entry);
    let plain = !entry.is_empty()
        && !entry.contains('\\')
        && path.components().all(|c| matches!(c, Component::Normal(_)));
    if !plain {
        return Err(ManifestError::EntryOutside(quote(entry)));
    }
    let normal: String = path
        .components()
        .filter_map(|c| c.as_os_str().to_str())
        .collect::<Vec<_>>()
        .join("/");
    match files.iter().find(|f| f.path == normal) {
        None => Err(ManifestError::EntryMissing(quote(entry))),
        Some(f) if f.kind == FileKind::Symlink => Err(ManifestError::EntryOutside(quote(entry))),
        Some(_) if normal != entry => Err(ManifestError::EntryOutside(quote(entry))),
        Some(_) => Ok(()),
    }
}

/// Reads every entry of `dir` (relative `rel`) into `files`.
fn walk(
    dir: &Path,
    rel: &str,
    depth: usize,
    files: &mut Vec<PackageFile>,
    total: &mut u64,
    dirs: &mut usize,
) -> Result<(), ManifestError> {
    let shown = |name: &str| -> String {
        if rel.is_empty() {
            name.to_owned()
        } else {
            format!("{rel}/{name}")
        }
    };
    let entries = std::fs::read_dir(dir)
        .map_err(|_| ManifestError::Unreadable(quote(if rel.is_empty() { "." } else { rel })))?;
    let mut list: Vec<std::fs::DirEntry> = Vec::new();
    for e in entries {
        let e = e.map_err(|_| ManifestError::Unreadable(quote(rel)))?;
        list.push(e);
        // More entries than files allowed: the cap trips below anyway,
        // without listing a huge folder first.
        if list.len() > MAX_PACKAGE_FILES * 4 {
            return Err(ManifestError::TooManyFiles);
        }
    }
    list.sort_by_key(std::fs::DirEntry::file_name);
    for e in list {
        let os_name = e.file_name();
        let Some(name) = os_name.to_str() else {
            return Err(ManifestError::Unreadable(quote(&shown(
                &os_name.to_string_lossy(),
            ))));
        };
        let path = shown(name);
        let full = e.path();
        let meta = std::fs::symlink_metadata(&full)
            .map_err(|_| ManifestError::Unreadable(quote(&path)))?;
        let kind = meta.file_type();
        if kind.is_dir() {
            if depth + 1 > MAX_DEPTH {
                return Err(ManifestError::Unreadable(quote(&path)));
            }
            *dirs += 1;
            if *dirs > MAX_PACKAGE_DIRS {
                return Err(ManifestError::TooManyFolders);
            }
            walk(&full, &path, depth + 1, files, total, dirs)?;
            continue;
        }
        if files.len() >= MAX_PACKAGE_FILES {
            return Err(ManifestError::TooManyFiles);
        }
        if kind.is_symlink() {
            let target =
                std::fs::read_link(&full).map_err(|_| ManifestError::Unreadable(quote(&path)))?;
            let bytes = target
                .as_os_str()
                .to_string_lossy()
                .into_owned()
                .into_bytes();
            *total += bytes.len() as u64;
            if *total > MAX_PACKAGE_BYTES {
                return Err(ManifestError::TooBig);
            }
            files.push(PackageFile {
                path,
                kind: FileKind::Symlink,
                bytes,
            });
            continue;
        }
        if !kind.is_file() {
            // A FIFO, socket or device: never opened.
            return Err(ManifestError::Unreadable(quote(&path)));
        }
        if *total + meta.len() > MAX_PACKAGE_BYTES {
            return Err(ManifestError::TooBig);
        }
        let bytes = read_regular(&full, &meta, MAX_PACKAGE_BYTES - *total)
            .map_err(|_| ManifestError::Unreadable(quote(&path)))?
            .ok_or(ManifestError::TooBig)?;
        *total += bytes.len() as u64;
        files.push(PackageFile {
            path,
            kind: FileKind::File,
            bytes,
        });
    }
    Ok(())
}

/// Reads the regular file at `path` that `lstat` described as `before`,
/// at most `cap` bytes (`Ok(None)` past it). The opened file must be the
/// same regular file (`fstat`): one swapped for a symlink or something
/// else in between is an error, never followed.
fn read_regular(
    path: &Path,
    before: &std::fs::Metadata,
    cap: u64,
) -> std::io::Result<Option<Vec<u8>>> {
    let file = open_no_follow(path)?;
    let after = file.metadata()?;
    if !after.is_file() || !same_file(before, &after) {
        return Err(std::io::Error::other("the file changed while it was read"));
    }
    let mut bytes = Vec::new();
    file.take(cap.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > cap {
        return Ok(None);
    }
    Ok(Some(bytes))
}

/// Opens `path` for reading without following a symlink and without
/// blocking (unix: `O_NOFOLLOW | O_NONBLOCK`). A file swapped after its
/// `lstat` for a FIFO would otherwise block the open for good (no writer),
/// and one swapped for a symlink would be followed before `fstat` could
/// refuse it (QA-2722).
pub(crate) fn open_no_follow(path: &Path) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        let flags = rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOFOLLOW;
        // The flags are small positive bits; `as` keeps them exact.
        o.custom_flags(flags.bits() as i32);
    }
    o.open(path)
}

/// True when `a` and `b` describe the same file.
#[cfg(unix)]
fn same_file(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    a.dev() == b.dev() && a.ino() == b.ino()
}

/// True when `a` and `b` describe the same file (by size and time where
/// the platform has no inode numbers).
#[cfg(not(unix))]
fn same_file(a: &std::fs::Metadata, b: &std::fs::Metadata) -> bool {
    a.len() == b.len() && a.modified().ok() == b.modified().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = "[plugin]\nid = \"acme.oast\"\nname = \"Acme OAST\"\n\
        version = \"0.3.0\"\napi = \"1.6\"\nruntime = \"rhai\"\nentry = \"main.rhai\"\n\
        capabilities = [\"secrets\"]\n";
    const MAIN: &str = "fn inspect(msg) { [] }";

    fn plant(root: &Path, folder: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
        let dir = root.join(folder);
        for (name, text) in files {
            let path = dir.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        dir
    }

    fn reason(root: &Path, folder: &str) -> String {
        read_package(&root.join(folder), folder)
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn a_folder_reads_whole_and_its_entry_is_the_hashed_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = plant(
            tmp.path(),
            "acme-oast",
            &[
                ("plugin.toml", MANIFEST),
                ("main.rhai", MAIN),
                ("lib/x.txt", "x"),
            ],
        );
        let p = read_package(&dir, "acme-oast").unwrap();
        assert_eq!(p.manifest.id, "acme.oast");
        assert_eq!(p.entry_source().unwrap(), MAIN);
        assert_eq!(
            p.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
            ["lib/x.txt", "main.rhai", "plugin.toml"]
        );
        assert_eq!(p.hash, hash_files(&p.files));
        assert_eq!(PluginHash::from_hex(&p.hash.hex()), Some(p.hash));
        assert_eq!(p.hash.short().len(), 8);
    }

    #[test]
    fn any_change_to_any_file_changes_the_hash() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = plant(
            tmp.path(),
            "p",
            &[("plugin.toml", MANIFEST), ("main.rhai", MAIN)],
        );
        let before = read_package(&dir, "p").unwrap().hash;
        // Edited.
        std::fs::write(dir.join("main.rhai"), format!("{MAIN} ")).unwrap();
        let edited = read_package(&dir, "p").unwrap().hash;
        assert_ne!(before, edited);
        // Added (a hidden file counts).
        std::fs::write(dir.join(".hidden"), "").unwrap();
        let added = read_package(&dir, "p").unwrap().hash;
        assert_ne!(edited, added);
        // Renamed.
        std::fs::rename(dir.join(".hidden"), dir.join(".other")).unwrap();
        assert_ne!(added, read_package(&dir, "p").unwrap().hash);
    }

    #[test]
    fn the_caps_and_the_entry_rules_have_their_reasons() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let many: Vec<(String, &str)> = (0..64).map(|i| (format!("f{i}"), "x")).collect();
        let mut files: Vec<(&str, &str)> = many.iter().map(|(n, t)| (n.as_str(), *t)).collect();
        files.push(("plugin.toml", MANIFEST));
        plant(root, "many", &files);
        assert_eq!(reason(root, "many"), "too many files (64)");

        let dir = plant(
            root,
            "big",
            &[("plugin.toml", MANIFEST), ("main.rhai", MAIN)],
        );
        std::fs::write(dir.join("blob"), vec![b'x'; 4 * 1024 * 1024]).unwrap();
        assert_eq!(reason(root, "big"), "over 4 MiB");

        plant(root, "nomain", &[("plugin.toml", MANIFEST)]);
        assert_eq!(reason(root, "nomain"), "entry \"main.rhai\" not found");

        let up = MANIFEST.replace("main.rhai", "../main.rhai");
        plant(root, "up", &[("plugin.toml", &up)]);
        assert_eq!(
            reason(root, "up"),
            "entry \"../main.rhai\" is outside the folder"
        );
        let abs = MANIFEST.replace("main.rhai", "/etc/passwd");
        plant(root, "abs", &[("plugin.toml", &abs)]);
        assert_eq!(
            reason(root, "abs"),
            "entry \"/etc/passwd\" is outside the folder"
        );
        let dotted = MANIFEST.replace("main.rhai", "./main.rhai");
        plant(
            root,
            "dotted",
            &[("plugin.toml", &dotted), ("main.rhai", MAIN)],
        );
        assert_eq!(
            reason(root, "dotted"),
            "entry \"./main.rhai\" is outside the folder"
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_hashed_by_target_and_never_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::write(root.join("secret.txt"), "outside").unwrap();
        let dir = plant(root, "p", &[("plugin.toml", MANIFEST), ("main.rhai", MAIN)]);
        std::os::unix::fs::symlink(root.join("secret.txt"), dir.join("link")).unwrap();
        let p = read_package(&dir, "p").unwrap();
        let link = p.files.iter().find(|f| f.path == "link").unwrap();
        assert_eq!(link.kind, FileKind::Symlink);
        assert!(
            !link.bytes.windows(7).any(|w| w == b"outside"),
            "never read"
        );
        // Retargeting changes the hash.
        std::fs::remove_file(dir.join("link")).unwrap();
        std::os::unix::fs::symlink(root.join("other.txt"), dir.join("link")).unwrap();
        assert_ne!(read_package(&dir, "p").unwrap().hash, p.hash);

        // An entry that is a symlink is outside the folder.
        let s = plant(root, "s", &[("plugin.toml", MANIFEST)]);
        std::os::unix::fs::symlink(root.join("secret.txt"), s.join("main.rhai")).unwrap();
        assert_eq!(
            reason(root, "s"),
            "entry \"main.rhai\" is outside the folder"
        );
        // A symlinked manifest is not read, and is outside the folder
        // like a symlinked entry (QA-2736: it said `cannot be read`).
        let m = root.join("m");
        std::fs::create_dir(&m).unwrap();
        std::fs::write(root.join("real.toml"), MANIFEST).unwrap();
        std::os::unix::fs::symlink(root.join("real.toml"), m.join("plugin.toml")).unwrap();
        assert_eq!(reason(root, "m"), "plugin.toml is outside the folder");
    }

    /// PC6 review: folders are no files and hold no bytes, so they have a
    /// cap of their own (count and depth); a wide or deep tree of empty
    /// folders is refused, not walked.
    #[test]
    fn too_many_or_too_deep_folders_are_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let files = [("plugin.toml", MANIFEST), ("main.rhai", MAIN)];
        let ok = plant(root, "ok", &files);
        for n in 0..MAX_PACKAGE_DIRS {
            std::fs::create_dir(ok.join(format!("d{n}"))).unwrap();
        }
        let p = read_package(&ok, "ok").unwrap();
        // Empty folders are not part of the hash.
        let plain = plant(root, "plain", &files);
        assert_eq!(p.hash, read_package(&plain, "plain").unwrap().hash);
        std::fs::create_dir(ok.join("one-more")).unwrap();
        assert_eq!(reason(root, "ok"), "too many folders (64)");
        // Nested: counted at every depth.
        let wide = plant(root, "wide", &files);
        for a in 0..9 {
            for b in 0..8 {
                std::fs::create_dir_all(wide.join(format!("a{a}/b{b}"))).unwrap();
            }
        }
        assert_eq!(reason(root, "wide"), "too many folders (64)");
        let deep = plant(root, "deep", &files);
        let mut path = deep.clone();
        for n in 0..=MAX_DEPTH {
            path.push(format!("n{n}"));
        }
        std::fs::create_dir_all(&path).unwrap();
        assert!(reason(root, "deep").ends_with("cannot be read"));
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_is_refused_and_never_opened() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = plant(
            tmp.path(),
            "p",
            &[("plugin.toml", MANIFEST), ("main.rhai", MAIN)],
        );
        let fifo = dir.join("pipe");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        if !made.is_ok_and(|s| s.success()) {
            return; // no mkfifo here
        }
        assert_eq!(reason(tmp.path(), "p"), "file \"pipe\" cannot be read");
    }

    /// QA-2722: a file swapped for a FIFO (or a symlink to one) between
    /// its `lstat` and its open is refused at once, never waited on.
    #[cfg(unix)]
    #[test]
    fn a_file_swapped_for_a_fifo_after_its_lstat_is_refused_without_blocking() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("main.rhai");
        std::fs::write(&path, MAIN).unwrap();
        let before = std::fs::symlink_metadata(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let made = std::process::Command::new("mkfifo").arg(&path).status();
        if !made.is_ok_and(|s| s.success()) {
            return; // no mkfifo here
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let p = path.clone();
        let b = before.clone();
        std::thread::spawn(move || {
            let _ = tx.send(read_regular(&p, &b, 1024).is_err());
        });
        let refused = rx.recv_timeout(std::time::Duration::from_secs(10));
        assert_eq!(refused, Ok(true), "a swapped-in FIFO blocked or was read");

        // A symlink to the FIFO, swapped in the same way: not followed.
        let link = tmp.path().join("link.rhai");
        std::fs::write(&link, MAIN).unwrap();
        let before = std::fs::symlink_metadata(&link).unwrap();
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(&path, &link).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(read_regular(&link, &before, 1024).is_err());
        });
        let refused = rx.recv_timeout(std::time::Duration::from_secs(10));
        assert_eq!(refused, Ok(true), "a swapped-in symlink was followed");
    }

    #[test]
    fn the_scan_lists_folders_scripts_and_why_a_folder_is_invalid() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        plant(
            root,
            "a-first",
            &[("plugin.toml", MANIFEST), ("main.rhai", MAIN)],
        );
        plant(
            root,
            "b-second",
            &[("plugin.toml", MANIFEST), ("main.rhai", MAIN)],
        );
        plant(root, "scripts-only", &[("x.rhai", MAIN)]);
        plant(root, "empty-ish", &[("notes.txt", "x")]);
        std::fs::write(root.join("tagger.rhai"), MAIN).unwrap();
        std::fs::write(root.join("readme.md"), "x").unwrap();
        let scan = scan_dir(root);
        assert_eq!(scan.scripts, ["tagger"]);
        let folders: Vec<(String, Option<String>)> = scan
            .folders
            .iter()
            .map(|f| match f {
                Found::Package(p) => (p.folder.clone(), None),
                Found::Invalid { folder, reason } => (folder.clone(), Some(reason.to_string())),
            })
            .collect();
        assert_eq!(
            folders,
            vec![
                ("a-first".to_owned(), None),
                (
                    "b-second".to_owned(),
                    Some("id \"acme.oast\" is also used by a-first".to_owned())
                ),
                ("scripts-only".to_owned(), Some("no plugin.toml".to_owned())),
            ]
        );
        assert!(scan.package("acme.oast").is_some());
        assert_eq!(scan_dir(&root.join("missing")), Scan::default());
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(128))]

        /// The hash does not depend on the order files were read in, and
        /// any one byte changed changes it.
        #[test]
        fn hash_is_order_free_and_byte_exact(
            files in proptest::collection::btree_map("[a-z]{1,6}", proptest::collection::vec(proptest::prelude::any::<u8>(), 0..64), 1..8),
            flip in proptest::prelude::any::<proptest::sample::Index>(),
        ) {
            let list: Vec<PackageFile> = files
                .iter()
                .map(|(p, b)| PackageFile { path: p.clone(), kind: FileKind::File, bytes: b.clone() })
                .collect();
            let mut reversed = list.clone();
            reversed.reverse();
            proptest::prop_assert_eq!(hash_files(&list), hash_files(&reversed));
            let mut changed = list.clone();
            let i = flip.index(changed.len());
            changed[i].bytes.push(0);
            proptest::prop_assert_ne!(hash_files(&list), hash_files(&changed));
            let mut moved = list.clone();
            moved[i].path.push('x');
            if !files.contains_key(&moved[i].path) {
                proptest::prop_assert_ne!(hash_files(&list), hash_files(&moved));
            }
        }
    }
}
