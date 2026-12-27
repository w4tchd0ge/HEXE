//! Findings export and import (V5): Markdown (one file, or a directory
//! with one file per finding) and the `hexe.findings/v1` JSON document
//! ([`super::json`]), written atomically and owner-only.
//!
//! # Pipeline
//!
//! [`FindingsStore::bundle`](super::FindingsStore::bundle) reads the chosen
//! findings; [`prepare`] redacts credential headers in a *copy* of the
//! evidence bytes ([`crate::redact`], highlights remapped, those touching a
//! redacted value dropped) and drops the bytes when they are not wanted;
//! [`render`] turns the bundle into files and [`write`] puts them on disk.
//! [`export`] runs the last three (blocking: call it on the blocking pool).
//!
//! # Markdown escaping
//!
//! Findings are attacker-influenced text: a title prefilled from a request
//! path, a description with a pasted payload. The Markdown must not run
//! anything or change shape when a viewer (GitHub, GitLab, an IDE preview,
//! pandoc) renders it, whatever that viewer's dialect. The strategy does
//! not depend on parsing Markdown the way any one renderer does:
//!
//! - **One-line fields** (title, assets, tags, references, captions,
//!   highlight notes, author, origin) are escaped completely: `&`, `<`, `>`
//!   become entities, every other ASCII character with inline meaning
//!   (`` \ ` * _ [ ] | ~ # $ ^ ``) is backslash-escaped, line breaks become
//!   spaces and invisible characters `\u{…}`. They never form markup.
//! - **Stored Markdown** (description, risk, remediation, notes) keeps its
//!   structure (headings, lists, emphasis, tables) but can neither embed
//!   HTML nor link: `&`, `<` and `>` become entities (no raw HTML, no
//!   `<javascript:…>` autolink, no entity smuggling), and `\`, `[` and `]`
//!   are backslash-escaped, so no link, image (remote beacons) or reference
//!   definition can form; `javascript:` is then plain text. Bare `http(s)`
//!   URLs may still be linked by GitHub-style renderers. Fenced code blocks
//!   are kept verbatim but re-emitted with a fence of our own at column 0,
//!   longer than any backtick run inside, and always closed, so a stored
//!   fence can neither swallow the rest of the file nor be closed early;
//!   a fence whose language viewers render richly (math, Mermaid, maps,
//!   PlantUML, …) loses it and shows as code. Stored headings are demoted
//!   below the export's own (down to the evidence headings) and setext
//!   underlines escaped, so text cannot pose as a finding or a section.
//!   The price: inside inline code spans the escapes show (`&lt;`, `\[`).
//!   The user's own note is treated the same way: it is where a payload
//!   gets pasted.
//! - **Evidence bytes** go in fenced code blocks (same fence rule), shown
//!   as the editor shows them: invalid UTF-8 and control bytes as `\xNN`,
//!   invisible characters as `\u{…}`, CRLF as a line break. Highlights are
//!   marked `⟦…⟧` (a literal `⟦`/`⟧` in the bytes is escaped, so a marker
//!   is always ours) and listed with their notes. Each message is cut at
//!   [`MARKDOWN_EVIDENCE_CAP`] with a note; the JSON export has every byte.
//!
//! # Files
//!
//! Every file is written to a fresh temporary file (0600) in the target
//! directory, synced, then renamed into place: a crash leaves the old file
//! or the new one. An existing file is replaced only with `overwrite` (the
//! UI asks first; without it the link-based no-clobber rename refuses even
//! a file that appears meanwhile), a symbolic link is never written
//! through or replaced, and directories created on the way are 0700. On
//! unix the directory is opened once (an export folder with `O_NOFOLLOW`)
//! and the temp file, the last checks and the rename all go through that
//! descriptor (`openat`/`renameat`), so a path component swapped for a
//! link after the checks cannot redirect the write.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use bytes::Bytes;

use super::evidence::{BlobRef, Evidence, EvidenceKind, Exchange, Highlight, Side};
use super::json::{self, Bundle, BundledFinding, JsonError, MAX_DOCUMENT_BYTES};
use super::model::{Finding, Reference, Status};
use super::store::{FindingsError, FindingsResult};
use crate::redact::{self, Redacted};

/// Bytes of each request or response the Markdown export shows.
pub const MARKDOWN_EVIDENCE_CAP: usize = 64 * 1024;

/// The statuses an export takes by default: all but False positive.
pub const DEFAULT_STATUSES: [Status; 4] = [
    Status::Draft,
    Status::Confirmed,
    Status::Fixed,
    Status::Retest,
];

/// What an export writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ExportFormat {
    /// One Markdown file.
    #[default]
    Markdown,
    /// A directory: `index.md` and one Markdown file per finding.
    MarkdownDir,
    /// One `hexe.findings/v1` JSON document.
    Json,
}

impl ExportFormat {
    /// Every format, in the dialog's order.
    pub const ALL: [ExportFormat; 3] = [Self::Markdown, Self::MarkdownDir, Self::Json];

    /// Short label (`Markdown`, `Markdown folder`, `JSON`).
    pub const fn label(self) -> &'static str {
        match self {
            Self::Markdown => "Markdown",
            Self::MarkdownDir => "Markdown folder",
            Self::Json => "JSON",
        }
    }

    /// Whether the path names a directory.
    pub const fn is_dir(self) -> bool {
        matches!(self, Self::MarkdownDir)
    }
}

/// How an export is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportOptions {
    /// The format.
    pub format: ExportFormat,
    /// Include the evidence bytes (request, response, attachments).
    pub include_bytes: bool,
    /// Redact these headers' values in the evidence (`None`: off).
    pub redact: Option<Vec<String>>,
    /// Replace an existing file (the UI asks first).
    pub overwrite: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            format: ExportFormat::Markdown,
            include_bytes: true,
            redact: None,
            overwrite: false,
        }
    }
}

/// The default redaction header list, owned.
pub fn default_redact_headers() -> Vec<String> {
    redact::DEFAULT_HEADERS
        .iter()
        .map(|h| (*h).to_owned())
        .collect()
}

/// What an export wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportWritten {
    /// Findings exported.
    pub findings: usize,
    /// Files written.
    pub files: usize,
    /// Header values redacted.
    pub redacted: usize,
    /// The file or directory.
    pub path: PathBuf,
}

/// Why an export wrote nothing.
#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    /// The file (or a file in the directory) exists and `overwrite` is off.
    #[error("{} exists", path.display())]
    Exists {
        /// The existing file.
        path: PathBuf,
    },
    /// The path (or a file in the directory) is a symbolic link: never
    /// written through or replaced.
    #[error("{} is a symbolic link · not written", path.display())]
    Symlink {
        /// The link.
        path: PathBuf,
    },
    /// A directory where a file goes, or the other way round.
    #[error("{} is not a {}", path.display(), if *want_dir { "folder" } else { "regular file" })]
    WrongKind {
        /// The path.
        path: PathBuf,
        /// A directory was wanted.
        want_dir: bool,
    },
    /// Nothing to export.
    #[error("no findings to export")]
    Empty,
    /// The JSON document could not be built.
    #[error(transparent)]
    Json(#[from] JsonError),
    /// File-system error.
    #[error("{}: {}", path.display(), crate::project::fsutil::io_reason(source))]
    Io {
        /// The path.
        path: PathBuf,
        /// Why.
        source: io::Error,
    },
}

/// One file to write: a name inside the export directory (or the export
/// file itself, `None`) and its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportFile {
    /// File name in the directory (`None`: the path itself).
    pub name: Option<String>,
    /// Content.
    pub bytes: Vec<u8>,
}

/// Redacts (with `headers`) and, unless `include_bytes`, drops the
/// evidence bytes of `bundle`. Returns it and how many values were
/// redacted. Highlights move with the redacted bytes; one touching a
/// redacted value is dropped. Exchanges whose bytes are not in the bundle
/// keep their references (there is nothing to redact).
pub fn prepare(
    mut bundle: Bundle,
    include_bytes: bool,
    headers: Option<&[String]>,
) -> (Bundle, usize) {
    let mut redacted = 0;
    if let Some(names) = headers {
        let mut blobs = BTreeMap::new();
        for b in &mut bundle.findings {
            for e in &mut b.evidence {
                match &mut e.kind {
                    EvidenceKind::Exchange(x) => {
                        redacted += redact_exchange(x, &bundle.blobs, &mut blobs, names);
                    }
                    EvidenceKind::Attachment { blob, .. } => {
                        if let Some(bytes) = bundle.blobs.get(&blob.sha256) {
                            blobs.insert(blob.sha256, bytes.clone());
                        }
                    }
                    EvidenceKind::Note { .. } | EvidenceKind::JobRun { .. } => {}
                }
            }
        }
        bundle.blobs = blobs;
    }
    if !include_bytes {
        bundle.blobs.clear();
    }
    (bundle, redacted)
}

/// Redacts one exchange in place: new blob references (bytes put in
/// `out`), remapped highlights. Returns the values redacted.
fn redact_exchange(
    x: &mut Exchange,
    have: &BTreeMap<[u8; 32], Bytes>,
    out: &mut BTreeMap<[u8; 32], Bytes>,
    names: &[String],
) -> usize {
    let mut one = |r: &mut BlobRef| -> Option<Redacted> {
        let bytes = have.get(&r.sha256)?;
        let red = redact::redact_headers(bytes, names);
        *r = BlobRef::of(&red.bytes);
        out.insert(r.sha256, red.bytes.clone());
        Some(red)
    };
    let request = one(&mut x.request);
    let response = x.response.as_mut().and_then(&mut one);
    let count =
        request.as_ref().map_or(0, Redacted::count) + response.as_ref().map_or(0, Redacted::count);
    x.highlights = std::mem::take(&mut x.highlights)
        .into_iter()
        .filter_map(|h| {
            let map = match h.side {
                Side::Request => request.as_ref(),
                Side::Response => response.as_ref(),
            };
            match map {
                Some(m) => m
                    .map_range(h.range.clone())
                    .map(|range| Highlight { range, ..h }),
                None => Some(h),
            }
        })
        .collect();
    count
}

/// The files of `bundle` (already [`prepare`]d) in `format`. `redacted`:
/// the header list used, for the Markdown preamble.
pub fn render(
    bundle: &Bundle,
    format: ExportFormat,
    redacted: Option<&[String]>,
) -> Result<Vec<ExportFile>, ExportError> {
    if bundle.findings.is_empty() {
        return Err(ExportError::Empty);
    }
    Ok(match format {
        ExportFormat::Json => vec![ExportFile {
            name: None,
            bytes: json::to_json(bundle)?,
        }],
        ExportFormat::Markdown => vec![ExportFile {
            name: None,
            bytes: markdown(bundle, redacted).into_bytes(),
        }],
        ExportFormat::MarkdownDir => markdown_files(bundle, redacted)
            .into_iter()
            .map(|(name, text)| ExportFile {
                name: Some(name),
                bytes: text.into_bytes(),
            })
            .collect(),
    })
}

/// Prepares, renders and writes `bundle` to `path` (blocking).
pub fn export(
    bundle: Bundle,
    options: &ExportOptions,
    path: &Path,
) -> Result<ExportWritten, ExportError> {
    let (bundle, redacted) = prepare(bundle, options.include_bytes, options.redact.as_deref());
    let files = render(&bundle, options.format, options.redact.as_deref())?;
    let n = files.len();
    write(path, options.format.is_dir(), &files, options.overwrite)?;
    Ok(ExportWritten {
        findings: bundle.findings.len(),
        files: n,
        redacted,
        path: path.to_path_buf(),
    })
}

/// Reads a `hexe.findings/v1` document for import (blocking): at most
/// [`MAX_DOCUMENT_BYTES`], a regular file only, validated. Streamed
/// ([`json::from_reader`]): the file is never held whole in memory.
pub fn read_import(path: &Path) -> FindingsResult<Bundle> {
    use std::io::{Seek as _, SeekFrom};

    use crate::project::fsutil::{open_bounded, ReadError};
    let io_err = |source| FindingsError::Io {
        path: path.to_path_buf(),
        source,
    };
    let max = MAX_DOCUMENT_BYTES as u64;
    let file = open_bounded(path, max).map_err(|e| match e {
        ReadError::NotFound => io_err(io::Error::from(io::ErrorKind::NotFound)),
        ReadError::TooLarge(n) => FindingsError::Json(JsonError::TooLarge(
            usize::try_from(n).unwrap_or(usize::MAX),
        )),
        ReadError::NotAFile => io_err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        )),
        ReadError::Io(e) => io_err(e),
    })?;
    // One descriptor, rewound for the second pass: the file read is the
    // file checked.
    let open = || -> io::Result<std::fs::File> {
        (&file).seek(SeekFrom::Start(0))?;
        file.try_clone()
    };
    Ok(json::from_reader(open, max)?)
}

// ---- writing -----------------------------------------------------------------

/// Writes `files` to `path`: the single file itself, or (`dir`) files
/// named inside the directory `path` (created 0700 if missing). Nothing
/// is written unless every target is free (or `overwrite`), so a refusal
/// leaves the disk as it was.
pub fn write(
    path: &Path,
    dir: bool,
    files: &[ExportFile],
    overwrite: bool,
) -> Result<(), ExportError> {
    let io_at = |p: &Path| {
        let p = p.to_path_buf();
        move |source| ExportError::Io { path: p, source }
    };
    let targets: Vec<(PathBuf, &[u8])> = if dir {
        check_dir(path)?;
        files
            .iter()
            .map(|f| {
                let name = f.name.as_deref().unwrap_or("index.md");
                (path.join(name), f.bytes.as_slice())
            })
            .collect()
    } else {
        files
            .iter()
            .map(|f| (path.to_path_buf(), f.bytes.as_slice()))
            .take(1)
            .collect()
    };
    for (target, _) in &targets {
        check_free(target, overwrite)?;
    }
    if dir {
        crate::project::fsutil::create_private_dir_all(path).map_err(io_at(path))?;
    } else if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        crate::project::fsutil::create_private_dir_all(parent).map_err(io_at(parent))?;
    }
    #[cfg(unix)]
    {
        // Every step from here is relative to one descriptor of the
        // directory (the export folder opened without following a link),
        // so swapping a path component for a link after the checks above
        // cannot redirect a write.
        let folder = if dir {
            path
        } else {
            path.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
        };
        let dirfd = at::open_dir(folder, dir)?;
        for (target, bytes) in targets {
            at::write_one(&dirfd, &target, bytes, overwrite)?;
        }
        at::sync(&dirfd);
        Ok(())
    }
    #[cfg(not(unix))]
    {
        for (target, bytes) in targets {
            write_one(&target, bytes, overwrite)?;
        }
        Ok(())
    }
}

/// Writing relative to a directory descriptor (`openat` and friends), so
/// no path component is looked up twice.
#[cfg(unix)]
mod at {
    use std::io::{self, Write as _};
    use std::os::fd::OwnedFd;
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering};

    use rustix::fs::{self as rfs, AtFlags, FileType, Mode, OFlags};
    use rustix::io::Errno;

    use super::ExportError;

    /// Opens the directory `dir`; `no_link`: refuse it if it is a link.
    pub(super) fn open_dir(dir: &Path, no_link: bool) -> Result<OwnedFd, ExportError> {
        let mut flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
        if no_link {
            flags |= OFlags::NOFOLLOW;
        }
        rfs::openat(rfs::CWD, dir, flags, Mode::empty()).map_err(|e| {
            let link = std::fs::symlink_metadata(dir).is_ok_and(|m| m.file_type().is_symlink());
            if no_link && (e == Errno::LOOP || link) {
                ExportError::Symlink {
                    path: dir.to_path_buf(),
                }
            } else if e == Errno::NOTDIR {
                ExportError::WrongKind {
                    path: dir.to_path_buf(),
                    want_dir: true,
                }
            } else {
                ExportError::Io {
                    path: dir.to_path_buf(),
                    source: e.into(),
                }
            }
        })
    }

    /// Writes `bytes` to a fresh 0600 temp file in `dirfd`, syncs it and
    /// renames it over (`overwrite`) or moves it to `path`'s name only if
    /// that is still free. A link at the name is refused, never followed
    /// (and a rename replaces a link itself, never its target).
    pub(super) fn write_one(
        dirfd: &OwnedFd,
        path: &Path,
        bytes: &[u8],
        overwrite: bool,
    ) -> Result<(), ExportError> {
        let io_err = |source: io::Error| ExportError::Io {
            path: path.to_path_buf(),
            source,
        };
        let name = path
            .file_name()
            .ok_or_else(|| ExportError::WrongKind {
                path: path.to_path_buf(),
                want_dir: false,
            })?
            .to_owned();
        let (tmp, fd) = create_temp(dirfd).map_err(io_err)?;
        let cleanup = || {
            let _ = rfs::unlinkat(dirfd, tmp.as_str(), AtFlags::empty());
        };
        let mut file = std::fs::File::from(fd);
        if let Err(e) = file.write_all(bytes).and_then(|()| file.sync_all()) {
            cleanup();
            return Err(io_err(e));
        }
        drop(file);
        let refused = match rfs::statat(dirfd, name.as_os_str(), AtFlags::SYMLINK_NOFOLLOW) {
            Ok(st) => match FileType::from_raw_mode(st.st_mode) {
                FileType::Symlink => Some(ExportError::Symlink {
                    path: path.to_path_buf(),
                }),
                FileType::RegularFile if overwrite => None,
                FileType::RegularFile => Some(ExportError::Exists {
                    path: path.to_path_buf(),
                }),
                _ => Some(ExportError::WrongKind {
                    path: path.to_path_buf(),
                    want_dir: false,
                }),
            },
            Err(Errno::NOENT) => None,
            Err(e) => Some(io_err(e.into())),
        };
        if let Some(e) = refused {
            cleanup();
            return Err(e);
        }
        let placed = if overwrite {
            rfs::renameat(dirfd, tmp.as_str(), dirfd, name.as_os_str())
        } else {
            place_noclobber(dirfd, &tmp, name.as_os_str())
        };
        placed.map_err(|e| {
            cleanup();
            if e == Errno::EXIST {
                ExportError::Exists {
                    path: path.to_path_buf(),
                }
            } else {
                io_err(e.into())
            }
        })
    }

    /// Moves `tmp` to `name` unless `name` exists (then `EEXIST`).
    fn place_noclobber(
        dirfd: &OwnedFd,
        tmp: &str,
        name: &std::ffi::OsStr,
    ) -> rustix::io::Result<()> {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        match rfs::renameat_with(dirfd, tmp, dirfd, name, rfs::RenameFlags::NOREPLACE) {
            // Not every file system has RENAME_NOREPLACE: link instead.
            Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => {}
            other => return other,
        }
        rfs::linkat(dirfd, tmp, dirfd, name, AtFlags::empty())?;
        let _ = rfs::unlinkat(dirfd, tmp, AtFlags::empty());
        Ok(())
    }

    /// A new 0600 file under a fresh name in `dirfd` (`O_EXCL`, never
    /// through a link).
    fn create_temp(dirfd: &OwnedFd) -> io::Result<(String, OwnedFd)> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        for _ in 0..16 {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = format!(".hexe-export-{}-{seed:x}-{n}", std::process::id());
            match rfs::openat(
                dirfd,
                name.as_str(),
                OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::RUSR | Mode::WUSR,
            ) {
                Ok(fd) => return Ok((name, fd)),
                Err(Errno::EXIST) => {}
                Err(e) => return Err(e.into()),
            }
        }
        Err(Errno::EXIST.into())
    }

    /// Makes the renames durable (best effort).
    pub(super) fn sync(dirfd: &OwnedFd) {
        let _ = rfs::fsync(dirfd);
    }
}

/// The export directory: missing, or a real directory (not a link).
fn check_dir(path: &Path) -> Result<(), ExportError> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => Err(ExportError::Symlink {
            path: path.to_path_buf(),
        }),
        Ok(m) if !m.is_dir() => Err(ExportError::WrongKind {
            path: path.to_path_buf(),
            want_dir: true,
        }),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(ExportError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// A file target: missing, or (with `overwrite`) a regular file.
fn check_free(path: &Path, overwrite: bool) -> Result<(), ExportError> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => Err(ExportError::Symlink {
            path: path.to_path_buf(),
        }),
        Ok(m) if !m.is_file() => Err(ExportError::WrongKind {
            path: path.to_path_buf(),
            want_dir: false,
        }),
        Ok(_) if !overwrite => Err(ExportError::Exists {
            path: path.to_path_buf(),
        }),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(ExportError::Io {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// Temp file (0600) next to `path`, synced, renamed over it (`overwrite`)
/// or linked into place only if `path` is still free.
#[cfg(not(unix))]
fn write_one(path: &Path, bytes: &[u8], overwrite: bool) -> Result<(), ExportError> {
    use std::io::Write as _;
    let io_err = |source| ExportError::Io {
        path: path.to_path_buf(),
        source,
    };
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    // `tempfile` creates the file 0600 with O_EXCL under a random name.
    let mut tmp = tempfile::Builder::new()
        .prefix(".hexe-export-")
        .tempfile_in(dir)
        .map_err(io_err)?;
    tmp.write_all(bytes)
        .and_then(|()| tmp.as_file().sync_all())
        .map_err(io_err)?;
    // A link put at `path` since the check is refused, never followed: a
    // rename replaces the link itself, so look once more right before.
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(ExportError::Symlink {
            path: path.to_path_buf(),
        });
    }
    let persisted = if overwrite {
        tmp.persist(path)
    } else {
        tmp.persist_noclobber(path)
    };
    persisted.map_err(|e| {
        if e.error.kind() == io::ErrorKind::AlreadyExists {
            ExportError::Exists {
                path: path.to_path_buf(),
            }
        } else {
            io_err(e.error)
        }
    })?;
    sync_parent(dir);
    Ok(())
}

/// Makes the rename durable (a no-op off unix, where `write_one` runs).
#[cfg(not(unix))]
fn sync_parent(dir: &Path) {
    let _ = dir;
}

// ---- Markdown ----------------------------------------------------------------

/// The whole bundle as one Markdown document.
pub fn markdown(bundle: &Bundle, redacted: Option<&[String]>) -> String {
    let mut out = String::new();
    out.push_str("# Findings\n\n");
    preamble(&mut out, bundle, redacted);
    if bundle.findings.len() > 1 {
        out.push_str("## Contents\n\n");
        for b in &bundle.findings {
            let _ = writeln!(out, "- {}", contents_line(&b.finding));
        }
        out.push('\n');
    }
    for b in &bundle.findings {
        out.push_str("---\n\n");
        finding_md(&mut out, b, &bundle.blobs, 2, Extent::Whole);
    }
    out
}

/// Bytes [`clipboard_markdown`] aims to stay under: base64 grows text by a
/// third, and a terminal takes about 100 000 bytes of OSC 52 by default.
pub const CLIPBOARD_BUDGET: usize = 72 * 1024;

/// Lines of context around a mark in a [`clipboard_markdown`] cut-out.
const CUT_CONTEXT: usize = 4;

/// Longest cut-out of one message in [`clipboard_markdown`], in bytes.
const CUT_BYTES: usize = 4 * 1024;

/// A Markdown copy for the clipboard ([`clipboard_markdown`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkdownCopy {
    /// The text.
    pub text: String,
    /// Messages shown as a cut-out instead of whole.
    pub cut: usize,
    /// Evidence items only named, because the text was long enough.
    pub left_out: usize,
}

/// One finding (already [`prepare`]d) as Markdown for the clipboard: the
/// same text as the file export, without the preamble, with each message
/// cut to the lines around its marks. Evidence past [`CLIPBOARD_BUDGET`]
/// is counted, not shown, and the text says so.
pub fn clipboard_markdown(b: &BundledFinding, blobs: &BTreeMap<[u8; 32], Bytes>) -> MarkdownCopy {
    let mut text = String::new();
    let mut tally = Tally::default();
    finding_head_md(&mut text, b, 1);
    let shown = evidence_section_md(&mut text, b, blobs, 1, Extent::Cut, &mut tally);
    let left_out = b.evidence.len() - shown;
    if left_out > 0 {
        let _ = writeln!(
            text,
            "_{left_out} more evidence item{} not in this copy; the export has {}._",
            if left_out == 1 { "" } else { "s" },
            if left_out == 1 { "it" } else { "them all" }
        );
    }
    text.truncate(text.trim_end().len());
    text.push('\n');
    MarkdownCopy {
        text,
        cut: tally.cut,
        left_out,
    }
}

/// How much of each message is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Extent {
    /// Up to [`MARKDOWN_EVIDENCE_CAP`].
    Whole,
    /// The lines around the marks.
    Cut,
}

/// What [`Extent::Cut`] shortened.
#[derive(Debug, Default)]
struct Tally {
    cut: usize,
}

/// `index.md` and one file per finding (`F-12-stored-xss.md`).
pub fn markdown_files(bundle: &Bundle, redacted: Option<&[String]>) -> Vec<(String, String)> {
    let mut index = String::from("# Findings\n\n");
    preamble(&mut index, bundle, redacted);
    let mut files = Vec::with_capacity(bundle.findings.len() + 1);
    for b in &bundle.findings {
        let name = file_name(&b.finding);
        // The name is ours (ASCII letters, digits, `-`): a safe link target.
        let _ = writeln!(index, "- [{}]({name})", contents_line(&b.finding));
        let mut text = String::new();
        finding_md(&mut text, b, &bundle.blobs, 1, Extent::Whole);
        files.push((name, text));
    }
    let mut out = vec![("index.md".to_owned(), index)];
    out.extend(files);
    out
}

/// `F-12-stored-xss-in-profile-bio.md`: the number and up to 48 ASCII
/// letters/digits of the title.
pub fn file_name(f: &Finding) -> String {
    let mut slug = String::new();
    for c in f.draft.title.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
        if slug.len() >= 48 {
            break;
        }
    }
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        format!("F-{}.md", f.seq)
    } else {
        format!("F-{}-{slug}.md", f.seq)
    }
}

fn preamble(out: &mut String, bundle: &Bundle, redacted: Option<&[String]>) {
    let n = bundle.findings.len();
    let _ = write!(
        out,
        "Exported by hexe on {} · {n} finding{}",
        rfc3339(bundle.exported_at),
        if n == 1 { "" } else { "s" }
    );
    match redacted {
        Some(names) if !names.is_empty() => {
            let _ = write!(
                out,
                " · credential headers redacted ({})",
                escape_inline(&names.join(", "))
            );
        }
        _ => out.push_str(" · not redacted"),
    }
    out.push_str("\n\n");
}

fn contents_line(f: &Finding) -> String {
    format!(
        "{} · {} · {}",
        f.label(),
        f.draft.severity.label(),
        escape_inline(&f.draft.title)
    )
}

fn heading(level: usize) -> String {
    "#".repeat(level.clamp(1, 6))
}

/// One finding at heading `level` (its sections one deeper).
fn finding_md(
    out: &mut String,
    b: &BundledFinding,
    blobs: &BTreeMap<[u8; 32], Bytes>,
    level: usize,
    extent: Extent,
) {
    finding_head_md(out, b, level);
    evidence_section_md(out, b, blobs, level, extent, &mut Tally::default());
}

/// Everything of a finding above its evidence.
fn finding_head_md(out: &mut String, b: &BundledFinding, level: usize) {
    let f = &b.finding;
    let d = &f.draft;
    let h = heading(level);
    let sub = heading(level + 1);
    let _ = writeln!(out, "{h} {} · {}\n", f.label(), escape_inline(&d.title));
    let _ = writeln!(out, "- **Severity:** {}", d.severity.label());
    if let Some(c) = &d.cvss {
        // A validated vector: letters, digits, `:` `/` `.` only.
        let _ = writeln!(out, "- **CVSS 4.0:** {:.1} (`{}`)", c.score(), c.vector());
    }
    let _ = writeln!(out, "- **Status:** {}", d.status.label());
    if !d.tags.is_empty() {
        let tags: Vec<&str> = d.tags.iter().map(String::as_str).collect();
        let _ = writeln!(out, "- **Tags:** {}", escape_inline(&tags.join(", ")));
    }
    if !d.author.is_empty() {
        let _ = writeln!(out, "- **Author:** {}", escape_inline(&d.author));
    }
    let _ = writeln!(
        out,
        "- **Created:** {} · **Updated:** {} · version {}",
        rfc3339(f.created_at),
        rfc3339(f.updated_at),
        f.version
    );
    if let Some(o) = &d.origin {
        let _ = writeln!(
            out,
            "- **Origin:** {} {}",
            origin_word(o.kind),
            escape_inline(&o.reference)
        );
    }
    out.push('\n');

    let _ = writeln!(out, "{sub} Assets\n");
    if d.assets.is_empty() {
        out.push_str("_None._\n\n");
    } else {
        for a in &d.assets {
            let mut line = a.host.clone();
            if let Some(p) = a.port {
                let _ = write!(line, ":{p}");
            }
            if let Some(u) = &a.url {
                let _ = write!(line, " · {u}");
            }
            if let Some(p) = &a.parameter {
                let _ = write!(line, " · parameter {p}");
            }
            let _ = writeln!(out, "- {}", escape_inline(&line));
        }
        out.push('\n');
    }
    for (name, text) in [
        ("Description", &d.description),
        ("Risk", &d.risk),
        ("Remediation", &d.remediation),
    ] {
        let _ = writeln!(out, "{sub} {name}\n");
        if text.trim().is_empty() {
            out.push_str("_Not written._\n\n");
        } else {
            // Below the evidence headings too (level + 2): a stored
            // `# Evidence 9` cannot pass for one of ours.
            push_block(out, &escape_markdown_under(text, level + 3));
        }
    }
    // Only when written: a report that says "no note" says nothing.
    if !d.note.trim().is_empty() {
        let _ = writeln!(out, "{sub} Note\n");
        push_block(out, &escape_markdown_under(&d.note, level + 3));
    }
    let _ = writeln!(out, "{sub} References\n");
    if d.references.is_empty() {
        out.push_str("_None._\n\n");
    } else {
        for r in &d.references {
            let _ = writeln!(out, "- {}", reference_md(r));
        }
        out.push('\n');
    }
}

/// The evidence section. Returns the items written: all of them, or with
/// [`Extent::Cut`] those that fit [`CLIPBOARD_BUDGET`].
fn evidence_section_md(
    out: &mut String,
    b: &BundledFinding,
    blobs: &BTreeMap<[u8; 32], Bytes>,
    level: usize,
    extent: Extent,
    tally: &mut Tally,
) -> usize {
    let _ = writeln!(out, "{} Evidence\n", heading(level + 1));
    if b.evidence.is_empty() {
        out.push_str("_None._\n\n");
    }
    for (i, e) in b.evidence.iter().enumerate() {
        let mut item = String::new();
        let mut one = Tally::default();
        evidence_md(&mut item, e, i + 1, blobs, level + 2, extent, &mut one);
        if extent == Extent::Cut && out.len() + item.len() > CLIPBOARD_BUDGET {
            return i;
        }
        out.push_str(&item);
        tally.cut += one.cut;
    }
    b.evidence.len()
}

/// `text` followed by a blank line.
fn push_block(out: &mut String, text: &str) {
    out.push_str(text.trim_end_matches('\n'));
    out.push_str("\n\n");
}

fn origin_word(k: super::model::OriginKind) -> &'static str {
    use super::model::OriginKind as O;
    match k {
        O::History => "Proxy history",
        O::Recast => "Recast",
        O::Ritual => "Ritual",
        O::Oracle => "Oracle",
        O::ScanIssue => "Scanner",
        O::Service => "Service",
        O::Job => "Job",
    }
}

fn reference_md(r: &Reference) -> String {
    match r {
        Reference::Cwe(n) => format!("CWE-{n}"),
        Reference::Owasp(s) => format!("OWASP {}", escape_inline(s)),
        Reference::Cve(s) => escape_inline(s),
        // An autolink only for a plain http(s) URL we can bracket safely.
        Reference::Url(u) if safe_autolink(u) => format!("<{u}>"),
        Reference::Url(u) => escape_inline(u),
    }
}

/// `http(s)://…` with nothing that could end or escape `<…>`.
fn safe_autolink(u: &str) -> bool {
    let lower = u.to_ascii_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://"))
        && u.chars()
            .all(|c| c.is_ascii_graphic() && !matches!(c, '<' | '>' | '\\' | '`' | '"'))
}

fn evidence_md(
    out: &mut String,
    e: &Evidence,
    n: usize,
    blobs: &BTreeMap<[u8; 32], Bytes>,
    level: usize,
    extent: Extent,
    tally: &mut Tally,
) {
    let h = &heading(level);
    let caption = e
        .caption
        .as_deref()
        .map(|c| format!(" · {}", escape_inline(c)))
        .unwrap_or_default();
    match &e.kind {
        EvidenceKind::Exchange(x) => {
            let _ = writeln!(out, "{h} Evidence {n} · Exchange{caption}\n");
            let _ = writeln!(out, "Target: {}\n", escape_inline(&x.target.to_string()));
            let sides = [
                (Side::Request, Some(x.request), x.request_truncated),
                (Side::Response, x.response, x.response_truncated),
            ];
            for (side, blob, cut) in sides {
                let Some(blob) = blob else {
                    out.push_str("No response.\n\n");
                    continue;
                };
                let name = match side {
                    Side::Request => "Request",
                    Side::Response => "Response",
                };
                let _ = write!(out, "{name} · {} bytes", blob.len);
                if cut {
                    out.push_str(" · recorded cut short (a prefix of the message)");
                }
                match blobs.get(&blob.sha256) {
                    Some(bytes) => {
                        out.push_str(":\n\n");
                        let marks: Vec<&Highlight> =
                            x.highlights.iter().filter(|h| h.side == side).collect();
                        match extent {
                            Extent::Whole => message_block(out, bytes, &marks),
                            Extent::Cut => cut_block(out, bytes, &marks, tally),
                        }
                    }
                    None => {
                        let _ = writeln!(out, " · bytes not included (SHA-256 {})\n", blob.hex());
                    }
                }
            }
            if !x.highlights.is_empty() {
                out.push_str("Highlights (marked ⟦…⟧ above):\n\n");
                for (i, hl) in x.highlights.iter().enumerate() {
                    let side = match hl.side {
                        Side::Request => "request",
                        Side::Response => "response",
                    };
                    let note = hl
                        .note
                        .as_deref()
                        .map(|t| format!(" · {}", escape_inline(t)))
                        .unwrap_or_default();
                    let _ = writeln!(
                        out,
                        "{}. {side}, bytes {}–{}{note}",
                        i + 1,
                        hl.range.start,
                        hl.range.end
                    );
                }
                out.push('\n');
            }
        }
        EvidenceKind::Note { text } => {
            let _ = writeln!(out, "{h} Evidence {n} · Note{caption}\n");
            // `level` is the evidence heading's: the note's own headings
            // go below it.
            push_block(out, &escape_markdown_under(text, level + 1));
        }
        EvidenceKind::Attachment {
            name,
            media_type,
            blob,
        } => {
            let _ = writeln!(out, "{h} Evidence {n} · Attachment{caption}\n");
            let _ = writeln!(
                out,
                "File: {} · {} · {} bytes · SHA-256 {} · the bytes are in the JSON export\n",
                escape_inline(name),
                escape_inline(media_type),
                blob.len,
                blob.hex()
            );
        }
        EvidenceKind::JobRun { job_id } => {
            let _ = writeln!(out, "{h} Evidence {n} · Job{caption}\n");
            let _ = writeln!(out, "Job {}\n", escape_inline(job_id));
        }
    }
}

/// A message's bytes (up to [`MARKDOWN_EVIDENCE_CAP`]) as a fenced block
/// with `marks` bracketed `⟦…⟧`.
fn message_block(out: &mut String, bytes: &[u8], marks: &[&Highlight]) {
    let shown = bytes.get(..MARKDOWN_EVIDENCE_CAP).unwrap_or(bytes);
    fence(out, &marked_text(bytes, 0..shown.len(), marks), "http");
    if bytes.len() > shown.len() {
        let _ = writeln!(
            out,
            "_{} more bytes not shown: the Markdown export shows the first {} KiB of each message; the JSON export has them all._\n",
            bytes.len() - shown.len(),
            MARKDOWN_EVIDENCE_CAP / 1024
        );
    }
}

/// The lines of a message around its first mark (the top of the message
/// without one), as a fenced block, after its start line.
fn cut_block(out: &mut String, bytes: &[u8], marks: &[&Highlight], tally: &mut Tally) {
    let first = marks
        .iter()
        .map(|h| h.range.start as usize..h.range.end as usize)
        .filter(|r| r.start < r.end && r.end <= bytes.len())
        .min_by_key(|r| r.start);
    let cut = super::cutout::around(bytes, first, CUT_CONTEXT, CUT_BYTES);
    if cut.range == (0..bytes.len()) {
        fence(out, &marked_text(bytes, 0..bytes.len(), marks), "http");
        return;
    }
    tally.cut += 1;
    let mut text = String::new();
    if cut.range.start > 0 {
        // The start line says what this was; the rest is around the mark.
        let head = super::cutout::first_line(bytes, 512);
        if head.end <= cut.range.start {
            text.push_str(marked_text(bytes, head, marks).trim_end());
            text.push_str("\n[…]\n");
        } else {
            text.push_str("[…]");
        }
    }
    text.push_str(marked_text(bytes, cut.range.clone(), marks).trim_end_matches('\n'));
    if cut.range.end < bytes.len() {
        text.push_str("\n[…]");
    }
    fence(out, &text, "http");
    let _ = writeln!(
        out,
        "_Bytes {}–{} of {}; the export has the whole message._\n",
        cut.range.start,
        cut.range.end,
        bytes.len()
    );
}

/// The bytes of `window` as shown text, with `marks` bracketed `⟦…⟧` (one
/// reaching over an end of the window is closed or opened there).
fn marked_text(bytes: &[u8], window: std::ops::Range<usize>, marks: &[&Highlight]) -> String {
    let shown = bytes.get(window.clone()).unwrap_or_default();
    let mut text = String::new();
    // Position → (closes, opens) there. A map, not a scan of `marks` per
    // byte: up to 1000 highlights over 64 KiB would be 10^8 steps a side.
    let mut at: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
    for h in marks {
        let (start, end) = (h.range.start as usize, h.range.end as usize);
        if start >= end || end <= window.start || start >= window.start + shown.len() {
            continue;
        }
        let (start, end) = (start.saturating_sub(window.start), end - window.start);
        at.entry(start).or_default().1 += 1;
        // A highlight running past the cut is closed at the cut.
        at.entry(end.min(shown.len())).or_default().0 += 1;
    }
    let boundary = |from: usize, to: usize| at.range(from..to).next().is_some();
    let mut i = 0;
    while i <= shown.len() {
        // Close before open: adjacent highlights read `⟧⟦`.
        if let Some(&(closes, opens)) = at.get(&i) {
            text.extend(std::iter::repeat_n('⟧', closes));
            text.extend(std::iter::repeat_n('⟦', opens));
        }
        let Some(&b) = shown.get(i) else {
            break;
        };
        let width = utf8_width(b);
        let ch = shown
            .get(i..i + width)
            .filter(|_| width > 0)
            .filter(|_| !boundary(i + 1, i + width))
            .and_then(|s| std::str::from_utf8(s).ok())
            .and_then(|s| s.chars().next());
        match ch {
            Some('\r') if shown.get(i + 1) == Some(&b'\n') => {}
            Some(c @ ('\n' | '\t')) => text.push(c),
            Some(c @ ('⟦' | '⟧')) => {
                let _ = write!(text, "\\u{{{:x}}}", u32::from(c));
            }
            Some(c) if crate::http::display::is_hidden_char(c) => {
                if c.is_ascii() {
                    let _ = write!(text, "\\x{:02x}", u32::from(c));
                } else {
                    let _ = write!(text, "\\u{{{:x}}}", u32::from(c));
                }
            }
            Some(c) => text.push(c),
            None => {
                let _ = write!(text, "\\x{b:02x}");
                i += 1;
                continue;
            }
        }
        i += width.max(1);
    }
    text
}

/// Length of the UTF-8 sequence led by `b` (0 for a continuation or
/// invalid lead byte).
fn utf8_width(b: u8) -> usize {
    match b {
        0x00..=0x7f => 1,
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => 0,
    }
}

/// `text` in a fenced code block of backticks longer than any run in it,
/// at column 0, with blank lines around.
fn fence(out: &mut String, text: &str, info: &str) {
    let longest = longest_run(text, '`');
    let marks = "`".repeat(longest.max(2) + 1);
    let _ = writeln!(out, "{marks}{info}");
    out.push_str(text.trim_end_matches('\n'));
    let _ = writeln!(out, "\n{marks}\n");
}

fn longest_run(text: &str, c: char) -> usize {
    let mut best = 0;
    let mut run = 0;
    for ch in text.chars() {
        if ch == c {
            run += 1;
            best = best.max(run);
        } else {
            run = 0;
        }
    }
    best
}

/// One-line text that can never form Markdown or HTML (see the module
/// docs).
pub fn escape_inline(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            // A leading blank as an entity: after a list marker, four of
            // them would start an indented code block.
            '\n' | '\r' | '\t' | ' ' if out.is_empty() => out.push_str("&#32;"),
            '\n' | '\r' | '\t' => out.push(' '),
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\\' | '`' | '*' | '_' | '[' | ']' | '|' | '~' | '#' | '$' | '^' => {
                out.push('\\');
                out.push(c);
            }
            c if invisible(c) => {
                let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out
}

/// Stored Markdown made safe to render (see the module docs): structure
/// kept, no HTML, no links, fences re-emitted and closed.
pub fn escape_markdown(text: &str) -> String {
    escape_markdown_under(text, 1)
}

/// [`escape_markdown`] for text placed under a heading: its own headings
/// (ATX `#`, shifted so the shallowest is `min_level`, at most 6) can never
/// pose as a finding or a section of ours, and a setext underline (`===`,
/// `---` under a line of text) is escaped so it cannot make one either.
pub fn escape_markdown_under(text: &str, min_level: usize) -> String {
    struct Open {
        ch: char,
        len: usize,
        info: String,
        lines: Vec<String>,
    }
    let mut out = String::with_capacity(text.len() + text.len() / 8);
    let mut open: Option<Open> = None;
    let shift = min_level.clamp(1, 6) - 1;
    // Whether the last line written outside code was text a setext
    // underline could turn into a heading.
    let mut after_text = false;
    let close_fence = |out: &mut String, o: Open| {
        if !out.is_empty() && !out.ends_with("\n\n") {
            out.push_str(if out.ends_with('\n') { "\n" } else { "\n\n" });
        }
        let body: Vec<String> = o.lines.iter().map(|l| escape_invisible(l)).collect();
        let info = if !o.info.is_empty()
            && o.info.len() <= 32
            && o.info
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+'))
            && !rich_info(&o.info)
        {
            o.info
        } else {
            String::new()
        };
        fence(out, &body.join("\n"), &info);
    };
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        match open.take() {
            Some(o) => {
                if is_fence_close(line, o.ch, o.len) {
                    close_fence(&mut out, o);
                    after_text = false;
                } else {
                    let mut o = o;
                    o.lines.push(line.to_owned());
                    open = Some(o);
                }
            }
            None => {
                if let Some((ch, len, info)) = fence_open(line) {
                    open = Some(Open {
                        ch,
                        len,
                        info,
                        lines: Vec::new(),
                    });
                } else if let Some(n) = atx_level(line) {
                    let indent = line.len() - line.trim_start_matches(' ').len();
                    let rest = line.get(indent + n..).unwrap_or("");
                    out.push_str(&"#".repeat((n + shift).min(6)));
                    out.push_str(&escape_block_line(rest));
                    out.push('\n');
                    after_text = false;
                } else if after_text && is_setext_underline(line) {
                    // `\===` / `\---`: text, not a heading.
                    out.push('\\');
                    out.push_str(&escape_block_line(line.trim_start_matches(' ')));
                    out.push('\n');
                } else {
                    out.push_str(&escape_block_line(line));
                    out.push('\n');
                    after_text = !line.trim().is_empty();
                }
            }
        }
    }
    // A fence left open is closed here, never left to swallow the rest.
    if let Some(o) = open {
        close_fence(&mut out, o);
    }
    out
}

/// A fence opener: up to three spaces, three or more backticks or tildes,
/// an info string (no backtick after a backtick fence).
fn fence_open(line: &str) -> Option<(char, usize, String)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = line.get(indent..)?;
    let ch = rest.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let len = rest.chars().take_while(|c| *c == ch).count();
    if len < 3 {
        return None;
    }
    let info = rest.get(len..)?.trim();
    if ch == '`' && info.contains('`') {
        return None;
    }
    Some((ch, len, info.to_owned()))
}

/// The level of an ATX heading line (up to three spaces, one to six `#`,
/// then a space, a tab or the end).
fn atx_level(line: &str) -> Option<usize> {
    let rest = line.trim_start_matches(' ');
    if line.len() - rest.len() > 3 {
        return None;
    }
    let n = rest.chars().take_while(|c| *c == '#').count();
    let after = rest.get(n..)?;
    ((1..=6).contains(&n) && (after.is_empty() || after.starts_with([' ', '\t']))).then_some(n)
}

/// A setext heading underline: up to three spaces, a run of `=` or `-`,
/// trailing blanks.
fn is_setext_underline(line: &str) -> bool {
    let rest = line.trim_start_matches(' ');
    if line.len() - rest.len() > 3 {
        return false;
    }
    let body = rest.trim_end_matches([' ', '\t']);
    let Some(c) = body.chars().next() else {
        return false;
    };
    matches!(c, '=' | '-') && body.chars().all(|x| x == c)
}

/// Fence languages viewers render as something richer than code (GitHub:
/// math, Mermaid, maps, 3D; others: PlantUML, Graphviz, Vega, Kroki):
/// diagrams can link, load or script, so such a stored fence is emitted as
/// plain code.
fn rich_info(info: &str) -> bool {
    const RICH: &[&str] = &[
        "math",
        "latex",
        "tex",
        "katex",
        "mermaid",
        "geojson",
        "topojson",
        "stl",
        "plantuml",
        "puml",
        "uml",
        "dot",
        "graphviz",
        "vega",
        "vega-lite",
        "d2",
        "kroki",
        "svg",
        "html",
        "abc",
        "wavedrom",
        "bpmn",
        "excalidraw",
        "chart",
        "chartjs",
        "markmap",
        "smiles",
        "flowchart",
        "sequence",
        "mindmap",
    ];
    let lower = info.to_ascii_lowercase();
    RICH.iter()
        .any(|r| lower == *r || lower.starts_with(&format!("{r}-")))
        || lower.starts_with("kroki")
}

fn is_fence_close(line: &str, ch: char, len: usize) -> bool {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return false;
    }
    let rest = line.get(indent..).unwrap_or("");
    let run = rest.chars().take_while(|c| *c == ch).count();
    run >= len && rest.get(run..).is_some_and(|t| t.trim().is_empty())
}

/// A stored Markdown line outside code: no HTML, no links.
fn escape_block_line(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    for c in line.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\\' | '[' | ']' => {
                out.push('\\');
                out.push(c);
            }
            '\t' => out.push(c),
            c if invisible(c) => {
                let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out
}

/// Only invisible characters escaped (inside fenced code).
fn escape_invisible(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    for c in line.chars() {
        if c != '\t' && invisible(c) {
            let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
        } else {
            out.push(c);
        }
    }
    out
}

/// Controls and the zero-width / bidi formatting characters that could
/// hide or reorder text (combining marks and wide characters are fine in
/// text a viewer renders).
fn invisible(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{00AD}'
                | '\u{061C}'
                | '\u{180E}'
                | '\u{200B}'..='\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}'
                | '\u{FEFF}'
                | '\u{FFF9}'..='\u{FFFB}'
                | '\u{E0000}'..='\u{E007F}'
        )
}

fn rfc3339(t: SystemTime) -> String {
    use time::format_description::well_known::Rfc3339;
    super::model::ts::utc(t)
        .replace_nanosecond(0)
        .ok()
        .and_then(|t| t.format(&Rfc3339).ok())
        .unwrap_or_else(|| "?".to_owned())
}

#[cfg(test)]
#[path = "export_tests.rs"]
mod tests;
