//! The user's own extensions in HEXE's browser (playtest BX-E, user
//! decision 2026-12-15; `docs/design/proposals/playtest-BX-browser-extensions.md`
//! option A, `docs/design/managed-browser.md` §5.1).
//!
//! - The **catalogue** is the user's: `[browser.extensions]` in
//!   `config.toml`, `name = "/path/to/unpacked/folder"`. A **project**
//!   turns entries on by name (`[settings.browser] extensions = [...]` in
//!   `project.toml`).
//! - A folder is **inspected** ([`inspect`]): it must hold a
//!   `manifest.json` of at most [`MAX_MANIFEST_BYTES`] that parses, says
//!   `manifest_version: 3`, asks for no permission on [`REFUSED`] (in
//!   `permissions` or `optional_permissions`, also any `enterprise.*`) and
//!   whose `key` does not give Hexglass's id. Every file is hashed
//!   (at most [`MAX_FILES`] files, [`MAX_TOTAL_BYTES`] bytes, no symlinks,
//!   no special files), so the folder is pinned by its content.
//! - The **pin** is the project's consent ([`crate::project::consent`],
//!   item [`consent_item`], fingerprint [`fingerprint`] of the folder's
//!   path and hash): turning an extension on in Settings on this machine
//!   allows it as it is; a received or copied project, or changed files,
//!   ask again before it loads.
//! - At launch the allowed folders are **copied** into
//!   `<profile>/extensions/<name>` while hashed again ([`install`]); a copy
//!   whose hash is not the allowed one is removed and not loaded. Chromium
//!   loads the copy, so a file changed after the question cannot slip in.
//!
//! `manifest.json` is someone else's file: [`read_manifest`] is pure,
//! bounded and never panics. Everything else here blocks: run it off the
//! async threads.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

/// The user extensions' directory inside the profile.
pub const DIR: &str = "extensions";
/// Largest `manifest.json` read.
pub const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
/// Most files in one extension folder.
pub const MAX_FILES: usize = 2000;
/// Most bytes in one extension folder.
pub const MAX_TOTAL_BYTES: u64 = 64 * 1024 * 1024;
/// Deepest folder nesting walked.
pub const MAX_DEPTH: usize = 32;
/// Longest extension name (the catalogue key).
pub const MAX_NAME: usize = 32;
/// Most user extensions one launch loads.
pub const MAX_LOADED: usize = 32;
/// The consent item kind of a project's extension.
pub const CONSENT_KIND: &str = "browser-ext";

/// Permissions that are never loaded (user decision 2026-12-15, BX-E
/// decision 4): they can replace HEXE's proxy (`proxy`), turn WebRTC and
/// prediction back on around it (`privacy`), start a program that dials out
/// directly (`nativeMessaging`), drive other tabs or replace Hexglass
/// (`debugger`, `management`), or touch the certificate pin
/// (`certificateProvider`). Any `enterprise.*` permission is refused too.
pub const REFUSED: [&str; 6] = [
    "proxy",
    "privacy",
    "nativeMessaging",
    "debugger",
    "management",
    "certificateProvider",
];

/// Most permissions kept for display.
const MAX_PERMISSIONS: usize = 64;
/// Longest manifest text kept (name, version, one permission), in chars.
const MAX_TEXT: usize = 64;

/// Why an extension is not loaded.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// The name is not 1–32 of `A-Z a-z 0-9 _ -`.
    #[error("the name is not 1-{MAX_NAME} of letters, digits, - and _")]
    BadName,
    /// The path is empty or relative.
    #[error("the path is not absolute")]
    NotAbsolute,
    /// Nothing at the path.
    #[error("folder not found")]
    Missing,
    /// The path is a file, a symlink or something else.
    #[error("not a plain folder")]
    NotAFolder,
    /// No `manifest.json` in it.
    #[error("no manifest.json")]
    NoManifest,
    /// `manifest.json` is too large.
    #[error("manifest.json is larger than 1 MiB")]
    ManifestTooLarge,
    /// `manifest.json` does not parse (the parser's words, cut).
    #[error("manifest.json does not parse ({0})")]
    BadManifest(String),
    /// Not a Manifest V3 extension.
    #[error("manifest version {0} · HEXE loads version 3 only")]
    NotMv3(String),
    /// It asks for a refused permission.
    #[error("asks for {0}")]
    Permission(String),
    /// Its `key` gives Hexglass's id.
    #[error("its key is Hexglass's")]
    HexglassId,
    /// More than [`MAX_FILES`] files.
    #[error("more than {MAX_FILES} files")]
    TooManyFiles,
    /// More than [`MAX_TOTAL_BYTES`].
    #[error("larger than 64 MiB")]
    TooLarge,
    /// Nested deeper than [`MAX_DEPTH`].
    #[error("folders nested too deep")]
    TooDeep,
    /// A symlink or a special file inside (named, relative).
    #[error("holds a symlink or special file ({0})")]
    NotPlain(String),
    /// The files changed between the question and the launch.
    #[error("changed while launching · launch again")]
    Changed,
    /// The operating system's reason.
    #[error("{0}")]
    Io(String),
}

impl Refusal {
    fn io(e: &io::Error) -> Self {
        Refusal::Io(crate::project::fsutil::io_reason(e))
    }
}

/// What an extension's `manifest.json` says (text cut and cleaned; still
/// someone else's words: escape it when drawn).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ManifestInfo {
    /// `name` (may be an `__MSG_…__` placeholder).
    pub name: String,
    /// `version`.
    pub version: String,
    /// `permissions` then `optional_permissions`, each once, in order.
    pub permissions: Vec<String>,
}

impl ManifestInfo {
    /// `cookies, storage` (or `no permissions`), for one line.
    pub fn permissions_line(&self) -> String {
        if self.permissions.is_empty() {
            "no permissions".to_owned()
        } else {
            self.permissions.join(", ")
        }
    }
}

/// True when `name` is a catalogue name: 1–[`MAX_NAME`] of `A-Z a-z 0-9 _
/// -`, not starting with `-` (it becomes a folder name in the profile).
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// The consent item of extension `name` (`browser-ext:<name>`).
pub fn consent_item(name: &str) -> String {
    format!("{CONSENT_KIND}:{name}")
}

/// The consent fingerprint of a folder at `source` whose files hash to
/// `hash`: the same files elsewhere, or other files here, ask again.
pub fn fingerprint(source: &Path, hash: &str) -> String {
    crate::project::consent::fingerprint(&[source.as_os_str().as_encoded_bytes(), hash.as_bytes()])
}

/// `s` without control or format characters, at most [`MAX_TEXT`] chars.
fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() && !is_format(*c))
        .take(MAX_TEXT)
        .collect()
}

/// Bidi controls and zero-width characters (Unicode `Cf` that matter for
/// spoofing).
fn is_format(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

/// The permission names of `v` (strings; an object's keys), in order.
fn permission_names(v: Option<&serde_json::Value>, out: &mut Vec<String>) {
    let Some(list) = v.and_then(serde_json::Value::as_array) else {
        return;
    };
    for p in list {
        let names: Vec<&str> = match p {
            serde_json::Value::String(s) => vec![s.as_str()],
            serde_json::Value::Object(o) => o.keys().map(String::as_str).collect(),
            _ => Vec::new(),
        };
        for n in names {
            if !out.iter().any(|x| x == n) && out.len() < 4 * MAX_PERMISSIONS {
                out.push(n.to_owned());
            }
        }
    }
}

/// True for a permission on [`REFUSED`] or under `enterprise.`.
pub fn is_refused(permission: &str) -> bool {
    REFUSED.contains(&permission) || permission.starts_with("enterprise.")
}

/// Reads `manifest.json`'s bytes: what it says, or why it is refused.
/// Pure, bounded, never panics (the file is untrusted).
pub fn read_manifest(bytes: &[u8]) -> Result<ManifestInfo, Refusal> {
    if bytes.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(Refusal::ManifestTooLarge);
    }
    // Chromium accepts a UTF-8 byte order mark.
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let v: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| {
        let why: String = e.to_string().chars().take(60).collect();
        Refusal::BadManifest(why)
    })?;
    let Some(obj) = v.as_object() else {
        return Err(Refusal::BadManifest("not an object".to_owned()));
    };
    match obj.get("manifest_version") {
        Some(serde_json::Value::Number(n)) if n.as_u64() == Some(3) => {}
        Some(serde_json::Value::Number(n)) => return Err(Refusal::NotMv3(clean(&n.to_string()))),
        Some(_) => return Err(Refusal::NotMv3("not a number".to_owned())),
        None => return Err(Refusal::NotMv3("missing".to_owned())),
    }
    let mut all = Vec::new();
    permission_names(obj.get("permissions"), &mut all);
    permission_names(obj.get("optional_permissions"), &mut all);
    if let Some(bad) = all.iter().find(|p| is_refused(p)) {
        return Err(Refusal::Permission(clean(bad)));
    }
    if obj.get("key").is_some() {
        let id = super::extension::id_from_manifest(std::str::from_utf8(bytes).unwrap_or_default());
        if id.as_deref() == Some(super::extension::EXTENSION_ID) {
            return Err(Refusal::HexglassId);
        }
    }
    let text = |k: &str| obj.get(k).and_then(serde_json::Value::as_str).map(clean);
    Ok(ManifestInfo {
        name: text("name").unwrap_or_default(),
        version: text("version").unwrap_or_default(),
        permissions: all.iter().take(MAX_PERMISSIONS).map(|p| clean(p)).collect(),
    })
}

/// A folder that passed: what its manifest says and its content hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inspected {
    /// The manifest.
    pub manifest: ManifestInfo,
    /// Hex SHA-256 over every file (relative path and content).
    pub hash: String,
    /// Files hashed.
    pub files: usize,
    /// Bytes hashed.
    pub bytes: u64,
}

/// Inspects the folder `source` (see the module docs). Blocks.
pub fn inspect(source: &Path) -> Result<Inspected, Refusal> {
    scan(source, None)
}

/// Walks `source` (sorted, no symlinks), hashing every file and copying it
/// under `sink` when given. The hash is SHA-256 over, per file in byte
/// order of its relative path: the path's length and bytes, the content's
/// length and its own SHA-256.
fn scan(source: &Path, sink: Option<&Path>) -> Result<Inspected, Refusal> {
    use crate::project::fsutil::{open_bounded, ReadError};
    use sha2::{Digest, Sha256};
    if !source.is_absolute() {
        return Err(Refusal::NotAbsolute);
    }
    match std::fs::symlink_metadata(source) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => return Err(Refusal::NotAFolder),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(Refusal::Missing),
        Err(e) => return Err(Refusal::io(&e)),
    }
    let mut files = Vec::new();
    walk(source, Path::new(""), 0, &mut files, sink)?;
    files.sort_by(|a, b| {
        a.as_os_str()
            .as_encoded_bytes()
            .cmp(b.as_os_str().as_encoded_bytes())
    });
    if !files
        .iter()
        .any(|f| f.as_path() == Path::new("manifest.json"))
    {
        return Err(Refusal::NoManifest);
    }
    let mut outer = Sha256::new();
    let mut total = 0u64;
    let mut manifest = None;
    let mut buf = vec![0u8; 64 * 1024];
    for rel in &files {
        let left = MAX_TOTAL_BYTES.saturating_sub(total);
        let mut file = match open_bounded(&source.join(rel), left) {
            Ok(f) => f,
            Err(ReadError::TooLarge(_)) => return Err(Refusal::TooLarge),
            Err(ReadError::NotAFile) => {
                return Err(Refusal::NotPlain(clean(&rel.to_string_lossy())))
            }
            Err(ReadError::NotFound) => return Err(Refusal::Changed),
            Err(ReadError::Io(e)) => return Err(Refusal::io(&e)),
        };
        let mut out = match sink {
            Some(root) => Some(create_copy(&root.join(rel)).map_err(|e| Refusal::io(&e))?),
            None => None,
        };
        let is_manifest = rel.as_path() == Path::new("manifest.json");
        let mut manifest_bytes = Vec::new();
        let mut inner = Sha256::new();
        let mut len = 0u64;
        loop {
            let n = file.read(&mut buf).map_err(|e| Refusal::io(&e))?;
            if n == 0 {
                break;
            }
            let chunk = buf.get(..n).unwrap_or_default();
            len += n as u64;
            // The file may grow while read: the cap holds anyway.
            if len > left {
                return Err(Refusal::TooLarge);
            }
            inner.update(chunk);
            if let Some(o) = out.as_mut() {
                o.write_all(chunk).map_err(|e| Refusal::io(&e))?;
            }
            if is_manifest {
                if len > MAX_MANIFEST_BYTES {
                    return Err(Refusal::ManifestTooLarge);
                }
                manifest_bytes.extend_from_slice(chunk);
            }
        }
        let rel_bytes = rel.as_os_str().as_encoded_bytes();
        outer.update((rel_bytes.len() as u64).to_le_bytes());
        outer.update(rel_bytes);
        outer.update(len.to_le_bytes());
        outer.update(inner.finalize());
        total += len;
        if is_manifest {
            manifest = Some(read_manifest(&manifest_bytes)?);
        }
    }
    let manifest = manifest.ok_or(Refusal::NoManifest)?;
    Ok(Inspected {
        manifest,
        hash: outer
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect(),
        files: files.len(),
        bytes: total,
    })
}

/// Collects the regular files under `root/rel` (relative paths); refuses
/// symlinks, special files, too many files and too deep a tree. With
/// `sink`, each folder is created under it (owner-only).
fn walk(
    root: &Path,
    rel: &Path,
    depth: usize,
    out: &mut Vec<PathBuf>,
    sink: Option<&Path>,
) -> Result<(), Refusal> {
    if depth > MAX_DEPTH {
        return Err(Refusal::TooDeep);
    }
    if let Some(s) = sink {
        let dir = s.join(rel);
        if !dir.exists() {
            crate::project::fsutil::create_private_dir(&dir).map_err(|e| Refusal::io(&e))?;
        }
    }
    let rd = std::fs::read_dir(root.join(rel)).map_err(|e| Refusal::io(&e))?;
    for entry in rd {
        let entry = entry.map_err(|e| Refusal::io(&e))?;
        let child = rel.join(entry.file_name());
        let ft = entry.file_type().map_err(|e| Refusal::io(&e))?;
        if ft.is_dir() {
            walk(root, &child, depth + 1, out, sink)?;
        } else if ft.is_file() {
            if out.len() >= MAX_FILES {
                return Err(Refusal::TooManyFiles);
            }
            out.push(child);
        } else {
            return Err(Refusal::NotPlain(clean(&child.to_string_lossy())));
        }
    }
    Ok(())
}

/// A new owner-only file at `path` (never through an existing one).
fn create_copy(path: &Path) -> io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)
}

/// `<profile>/extensions`.
pub fn dir(profile: &Path) -> PathBuf {
    profile.join(DIR)
}

/// Where extension `name` is loaded from: `<profile>/extensions/<name>`.
pub fn loaded_dir(profile: &Path, name: &str) -> PathBuf {
    dir(profile).join(name)
}

/// An allowed extension to load at this launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToLoad {
    /// The catalogue name.
    pub name: String,
    /// The user's folder.
    pub source: PathBuf,
    /// The fingerprint the user allowed ([`fingerprint`]).
    pub fingerprint: String,
}

/// Removes `<profile>/extensions` (a symlink in its place is removed, never
/// followed). Blocks.
pub fn remove_all(profile: &Path) -> io::Result<()> {
    let root = dir(profile);
    match std::fs::symlink_metadata(&root) {
        Ok(meta) if meta.is_dir() => {
            super::check_real_dir(&root)?;
            std::fs::remove_dir_all(&root)
        }
        Ok(_) => std::fs::remove_file(&root),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Copies each of `list` into `<profile>/extensions/<name>` (the old copies
/// removed first), hashing again on the way: one result per entry, in
/// order. A copy that fails, or whose files are not the allowed ones, is
/// removed. At most [`MAX_LOADED`] entries are copied; the rest are refused
/// with an I/O reason. Blocks.
pub fn install(profile: &Path, list: &[ToLoad]) -> Vec<(String, Result<Inspected, Refusal>)> {
    let mut out = Vec::with_capacity(list.len());
    if let Err(e) = remove_all(profile).and_then(|()| {
        if list.is_empty() {
            Ok(())
        } else {
            crate::project::fsutil::create_private_dir(&dir(profile))
        }
    }) {
        let why = Refusal::io(&e);
        return list
            .iter()
            .map(|t| (t.name.clone(), Err(why.clone())))
            .collect();
    }
    let mut seen = std::collections::HashSet::new();
    for (i, t) in list.iter().enumerate() {
        let result = if !valid_name(&t.name) || !seen.insert(t.name.as_str()) {
            Err(Refusal::BadName)
        } else if i >= MAX_LOADED {
            Err(Refusal::Io(format!("more than {MAX_LOADED} extensions")))
        } else {
            let dest = loaded_dir(profile, &t.name);
            let r = scan(&t.source, Some(&dest)).and_then(|got| {
                if fingerprint(&t.source, &got.hash) == t.fingerprint {
                    Ok(got)
                } else {
                    Err(Refusal::Changed)
                }
            });
            if r.is_err() && std::fs::symlink_metadata(&dest).is_ok() {
                let _ = std::fs::remove_dir_all(&dest);
            }
            r
        };
        out.push((t.name.clone(), result));
    }
    out
}

#[cfg(test)]
#[path = "user_ext_tests.rs"]
mod tests;
