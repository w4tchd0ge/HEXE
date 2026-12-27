//! Small owner-only file helpers shared by the project files: private
//! directories, bounded reads, atomic writes and setting a bad file aside.
//!
//! Everything here blocks: callers run it on the blocking pool (or before
//! the UI starts).

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// A callback told once that an open project folder is gone.
type OnGone = Box<dyn Fn(&Path) + Send + Sync>;

/// One open project folder the writers here must never re-create.
struct OpenRoot {
    root: PathBuf,
    told: AtomicBool,
    on_gone: OnGone,
}

/// The project folders open in this process ([`guard_open_project`]).
static OPEN_ROOTS: Mutex<Vec<Arc<OpenRoot>>> = Mutex::new(Vec::new());

/// Keeps a project folder guarded; dropping it ends the guard.
#[must_use = "the folder is guarded only while this is alive"]
pub struct OpenProjectGuard(Arc<OpenRoot>);

impl std::fmt::Debug for OpenProjectGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("OpenProjectGuard")
            .field(&self.0.root)
            .finish()
    }
}

impl Drop for OpenProjectGuard {
    fn drop(&mut self) {
        OPEN_ROOTS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|r| !Arc::ptr_eq(r, &self.0));
    }
}

/// Marks `root` (an existing, open project folder) as one that must not be
/// re-created: once it is gone (renamed, moved or deleted while open, CQ-1),
/// [`create_private_dir_all`], [`create_private_dir`], [`write_atomic`] and
/// [`write_new_atomic`] for a path inside it fail with [`project_gone`]
/// instead of building a second, manifest-less folder there. `on_gone` is
/// called once, with `root`, the first time that happens (on the writer's
/// thread: it must not block).
pub fn guard_open_project(
    root: &Path,
    on_gone: impl Fn(&Path) + Send + Sync + 'static,
) -> OpenProjectGuard {
    let entry = Arc::new(OpenRoot {
        root: root.to_path_buf(),
        told: AtomicBool::new(false),
        on_gone: Box::new(on_gone),
    });
    OPEN_ROOTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(Arc::clone(&entry));
    OpenProjectGuard(entry)
}

/// The error for a write into the vanished project folder `root`.
pub fn project_gone(root: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("project folder is gone: {}", root.display()),
    )
}

/// The guarded project folder `path` lies in, if any ([`guard_open_project`]).
fn guarded_root(path: &Path) -> Option<Arc<OpenRoot>> {
    OPEN_ROOTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|r| path.starts_with(&r.root))
        .cloned()
}

/// The error for a write into `gone`, which has vanished; tells its
/// callback the first time.
fn gone_error(gone: &OpenRoot) -> io::Error {
    if !gone.told.swap(true, Ordering::AcqRel) {
        (gone.on_gone)(&gone.root);
    }
    project_gone(&gone.root)
}

/// Refuses `path` when it lies in a guarded project folder that no longer
/// exists ([`guard_open_project`]). Returns the folder it lies in.
fn refuse_if_project_gone(path: &Path) -> io::Result<Option<Arc<OpenRoot>>> {
    match guarded_root(path) {
        Some(r) if !r.root.is_dir() => Err(gone_error(&r)),
        other => Ok(other),
    }
}

/// A [`fs::DirBuilder`] making owner-only (0700 on unix) directories.
fn private_builder(recursive: bool) -> fs::DirBuilder {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(recursive);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
}

/// Creates `dir` inside the guarded project folder `open` one level at a
/// time, never the folder itself: if it vanishes after the check (a rename
/// racing the write), the first level fails instead of a recursive create
/// building the folder again (CQ-1 review).
fn create_below(open: &OpenRoot, dir: &Path) -> io::Result<()> {
    let rest = dir.strip_prefix(&open.root).unwrap_or(Path::new(""));
    let mut at = open.root.clone();
    for part in rest.components() {
        at.push(part);
        match private_builder(false).create(&at) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && at.is_dir() => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound && !open.root.is_dir() => {
                return Err(gone_error(open));
            }
            Err(e) => return Err(e),
        }
    }
    if open.root.is_dir() {
        Ok(())
    } else {
        Err(gone_error(open))
    }
}

/// `create_dir_all`, but directories it creates are owner-only (0700 on
/// unix). Existing directories keep their mode. An open project folder
/// that has vanished is never re-created ([`guard_open_project`]), not even
/// when it vanishes while this runs.
pub fn create_private_dir_all(dir: &Path) -> io::Result<()> {
    match refuse_if_project_gone(dir)? {
        Some(open) => create_below(&open, dir),
        None => private_builder(true).create(dir),
    }
}

/// Creates the single directory `dir` (its parent must exist), owner-only.
/// An open project folder itself is never created again
/// ([`guard_open_project`]): it exists, or it is gone.
pub fn create_private_dir(dir: &Path) -> io::Result<()> {
    if let Some(open) = refuse_if_project_gone(dir)? {
        if dir.components().eq(open.root.components()) {
            return Err(if open.root.is_dir() {
                io::Error::from(io::ErrorKind::AlreadyExists)
            } else {
                gone_error(&open)
            });
        }
    }
    private_builder(false).create(dir)
}

/// Opens `path` for writing as a new file, owner-only (0600 on unix).
/// Never follows or reuses an existing path.
fn create_new_private(path: &Path) -> io::Result<fs::File> {
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)
}

/// Why a bounded read failed.
#[derive(Debug)]
pub enum ReadError {
    /// No such file.
    NotFound,
    /// Larger than the limit (`len` bytes).
    TooLarge(u64),
    /// A directory or device.
    NotAFile,
    /// Another I/O error.
    Io(io::Error),
}

impl From<io::Error> for ReadError {
    fn from(e: io::Error) -> Self {
        if e.kind() == io::ErrorKind::NotFound {
            Self::NotFound
        } else {
            Self::Io(e)
        }
    }
}

/// Reads at most `max` bytes of the regular file at `path`; a larger file
/// (or one that grows past `max` while read) is refused, never truncated.
///
/// The type and size are checked on the opened descriptor, not on the
/// path, so the file cannot be swapped between the check and the read; it
/// is opened non-blocking so a FIFO put in its place (or reached through a
/// symlink) cannot hang the caller in `open`.
pub fn read_bounded(path: &Path, max: u64) -> Result<Vec<u8>, ReadError> {
    let file = open_bounded(path, max)?;
    let mut buf = Vec::new();
    file.take(max.saturating_add(1)).read_to_end(&mut buf)?;
    if buf.len() as u64 > max {
        return Err(ReadError::TooLarge(buf.len() as u64));
    }
    Ok(buf)
}

/// Opens the regular file at `path` for reading if it holds at most `max`
/// bytes, with [`read_bounded`]'s checks (on the descriptor, non-blocking
/// open). The caller still reads at most `max` bytes: the file may grow.
pub fn open_bounded(path: &Path, max: u64) -> Result<fs::File, ReadError> {
    let mut o = fs::OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // `O_NONBLOCK` changes nothing for a regular file.
        o.custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32);
    }
    let file = match o.open(path) {
        Ok(f) => f,
        // Not every platform opens a directory for reading.
        Err(_) if fs::metadata(path).is_ok_and(|m| m.is_dir()) => {
            return Err(ReadError::NotAFile);
        }
        Err(e) => return Err(e.into()),
    };
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(ReadError::NotAFile);
    }
    if meta.len() > max {
        return Err(ReadError::TooLarge(meta.len()));
    }
    Ok(file)
}

/// Writes `bytes` to `path` atomically and owner-only: a fresh temporary
/// file next to it (0600, `create_new`), fsync, rename over `path`, then
/// fsync of the directory. A crash leaves the old file or the new one,
/// never half of either; a symlink at `path` is replaced, not followed.
/// The temporary name is per call (process id and a counter), so two
/// threads writing the same file never share or delete each other's.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::sync::atomic::AtomicU64;
    static SEQ: AtomicU64 = AtomicU64::new(0);
    refuse_if_project_gone(path)?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(
        ".tmp-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let tmp = PathBuf::from(tmp);
    let write = || -> io::Result<()> {
        // A leftover (or planted) temp file is removed first: `create_new`
        // never writes through an existing path.
        match fs::remove_file(&tmp) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let mut f = create_new_private(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)?;
        sync_dir(path);
        Ok(())
    };
    write().inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// [`write_atomic`] for a file whose reader refuses more than `max` bytes:
/// more than that is refused before anything is touched, so a save never
/// leaves a file the next start cannot read (CRASHFILES-7).
pub fn write_bounded(path: &Path, bytes: &[u8], max: u64) -> io::Result<()> {
    if bytes.len() as u64 > max {
        return Err(io::Error::other(over_limit(bytes.len() as u64, max)));
    }
    write_atomic(path, bytes)
}

/// [`write_bounded`] for a file that is read up to a higher limit than it
/// is written: one that is over `max` already (an earlier build wrote it)
/// may be replaced by one that is no larger, so it can be made smaller.
pub fn write_shrinking(path: &Path, bytes: &[u8], max: u64) -> io::Result<()> {
    let len = bytes.len() as u64;
    let no_larger = || fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && len <= m.len());
    if len > max && !no_larger() {
        return Err(io::Error::other(over_limit(len, max)));
    }
    write_atomic(path, bytes)
}

/// Why [`write_bounded`] refuses `len` bytes: `it would be 65 KiB, over its
/// limit of 64 KiB`.
fn over_limit(len: u64, max: u64) -> String {
    format!(
        "it would be {} KiB, over its limit of {} KiB",
        len.div_ceil(1024),
        max / 1024
    )
}

/// The first of the SQLite database `path` and the files SQLite keeps
/// beside it (`-wal`, `-shm`, `-journal`) that is a link or anything else
/// than a regular file; `None` when there is none (missing files are fine).
/// SQLite follows a link in any of these places, so a received project
/// could have captured traffic written elsewhere (CRASHFILES-4). Only the
/// files themselves are looked at: a project folder reached through a link
/// is fine.
pub fn irregular_database_file(path: &Path) -> Option<PathBuf> {
    ["", "-wal", "-shm", "-journal"]
        .into_iter()
        .map(|suffix| {
            let mut name = path.as_os_str().to_owned();
            name.push(suffix);
            PathBuf::from(name)
        })
        .find(|p| fs::symlink_metadata(p).is_ok_and(|m| !m.file_type().is_file()))
}

/// Writes `bytes` to `path` as a **new** file, atomically and owner-only,
/// never replacing anything: a fresh temporary file next to it (0600,
/// `create_new`, a per-call name), fsync, then `hard_link` to `path` — which
/// fails with [`io::ErrorKind::AlreadyExists`] if anything (a file, a
/// symlink, a concurrent writer's result) is there, with no window between
/// the check and the write (QA-1607) — and the temporary name is removed. On
/// a file system without hard links the fallback is `create_new` on `path`
/// itself (still exclusive; a crash mid-write can leave a short file, which
/// the reader validates).
pub fn write_new_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::sync::atomic::AtomicU64;
    static SEQ: AtomicU64 = AtomicU64::new(0);
    refuse_if_project_gone(path)?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(
        ".new-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let tmp = PathBuf::from(tmp);
    let write = || -> io::Result<()> {
        // A leftover (or planted) temp file is removed first: `create_new`
        // never writes through an existing path.
        match fs::remove_file(&tmp) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let mut f = create_new_private(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        match fs::hard_link(&tmp, path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(e),
            // No hard links here (FAT, some network shares): exclusive create.
            Err(_) => write_new_direct(path, bytes)?,
        }
        sync_dir(path);
        Ok(())
    };
    let out = write();
    let _ = fs::remove_file(&tmp);
    out
}

/// `create_new` on `path` itself, removing what it created if the write fails.
fn write_new_direct(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut f = create_new_private(path)?;
    let res = f.write_all(bytes).and_then(|()| f.sync_all());
    if res.is_err() {
        drop(f);
        let _ = fs::remove_file(path);
    }
    res
}

/// Makes a rename in `path`'s directory durable (best effort; unix only).
pub(crate) fn sync_dir(path: &Path) {
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        let dir = if dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            dir
        };
        if let Ok(d) = fs::File::open(dir) {
            let _ = d.sync_all();
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Holds the advisory lock file `name` in `dir` (both created owner-only)
/// until the returned file is dropped, so that two hexe processes changing
/// the same machine-local file never lose an update. Blocks while another
/// holds it. `None` where it cannot be had: the caller goes on unlocked.
pub(crate) fn lock_exclusive(dir: &Path, name: &str) -> Option<fs::File> {
    create_private_dir_all(dir).ok()?;
    let mut o = fs::OpenOptions::new();
    o.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let file = o.open(dir.join(name)).ok()?;
    #[cfg(unix)]
    rustix::fs::flock(&file, rustix::fs::FlockOperation::LockExclusive).ok()?;
    Some(file)
}

/// Moves an unusable file aside to `<name>.bad` (or the next free
/// `<name>.bad.N`, so an older one is never overwritten); returns the new
/// path.
pub fn quarantine(path: &Path) -> io::Result<PathBuf> {
    let name = |n: u32| {
        let mut bad = path.as_os_str().to_owned();
        bad.push(".bad");
        if n > 0 {
            bad.push(format!(".{n}"));
        }
        PathBuf::from(bad)
    };
    let free = (0..100)
        .map(name)
        .find(|p| fs::symlink_metadata(p).is_err())
        .ok_or_else(|| io::Error::new(io::ErrorKind::AlreadyExists, "too many .bad files"))?;
    fs::rename(path, &free)?;
    Ok(free)
}

/// The real path of `path` if it lies inside `root` (already canonical, see
/// [`fs::canonicalize`]); `None` for a file that is a link out of the folder
/// (QA-2417: a definition file in a shared `casts/` or `checks/` folder must
/// not be a way to read any other local file). A link to another file in
/// the same folder is fine. The returned path is the one to read.
pub fn real_path_within(root: &Path, path: &Path) -> io::Result<Option<PathBuf>> {
    let real = fs::canonicalize(path)?;
    Ok(real.starts_with(root).then_some(real))
}

/// Longest parser message kept by [`toml_error_position`], in characters.
const MAX_TOML_MESSAGE_CHARS: usize = 160;

/// A TOML parse error as `line L, column C: <what>`: the position and the
/// parser's own message only (its first line, capped), never the source
/// excerpt `toml`'s `Display` prints (QA-2417: the excerpt copied a line of
/// whatever file was parsed into the log).
pub fn toml_error_position(text: &str, e: &toml::de::Error) -> String {
    let first = e.message().lines().next().unwrap_or_default().trim();
    let mut what: String = first.chars().take(MAX_TOML_MESSAGE_CHARS).collect();
    if first.chars().nth(MAX_TOML_MESSAGE_CHARS).is_some() {
        what.push('…');
    }
    if what.is_empty() {
        what.push_str("not valid TOML");
    }
    match e.span() {
        Some(span) => {
            let (line, column) = line_col(text, span.start);
            format!("line {line}, column {column}: {what}")
        }
        None => what,
    }
}

/// 1-based line and column (in characters) of byte `offset` in `text`.
fn line_col(text: &str, offset: usize) -> (usize, usize) {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset = offset.saturating_sub(1);
    }
    let before = text.get(..offset).unwrap_or_default();
    let line = before.matches('\n').count() + 1;
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    let column = before.get(start..).unwrap_or_default().chars().count() + 1;
    (line, column)
}

/// An I/O error in plain words for a dialog or toast (QA-167): `no such
/// file`, `permission denied`, `file name too long`, … instead of Rust's
/// `entity not found` or the OS text with ` (os error N)`. No path (the
/// caller names it).
pub fn io_reason(e: &io::Error) -> String {
    use io::ErrorKind as K;
    let plain = match e.kind() {
        K::NotFound => "no such file",
        K::PermissionDenied => "permission denied",
        K::AlreadyExists => "already exists",
        K::IsADirectory => "is a folder",
        K::NotADirectory => "a part of the path is not a folder",
        K::ReadOnlyFilesystem => "read-only file system",
        K::StorageFull => "disk full",
        K::InvalidFilename => "file name too long or invalid",
        K::FileTooLarge => "file too large",
        K::DirectoryNotEmpty => "folder not empty",
        K::Interrupted | K::TimedOut => "interrupted · try again",
        K::OutOfMemory => "out of memory",
        _ => "",
    };
    if !plain.is_empty() {
        return plain.to_owned();
    }
    // Anything else: the OS text without ` (os error N)` and what follows
    // (`tempfile` appends the path), a capitalised first word lower-cased
    // (but not an acronym such as `TLS`).
    let why = e.to_string();
    let why = match why.find(" (os error ") {
        Some(at) => why.get(..at).unwrap_or(&why).to_owned(),
        None => why,
    };
    let mut chars = why.chars();
    match chars.next() {
        Some(c) if !chars.as_str().starts_with(|n: char| n.is_ascii_uppercase()) => {
            c.to_lowercase().chain(chars).collect()
        }
        _ => why,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// QA-2417: position and kind only, never a line of the parsed text.
    #[test]
    fn toml_errors_carry_no_source_excerpt() {
        let text = "root:x:0:0:root:/root:/bin/bash\n";
        let e = toml::from_str::<toml::Table>(text).unwrap_err();
        let msg = toml_error_position(text, &e);
        assert!(msg.starts_with("line 1, column "), "{msg}");
        assert!(!msg.contains("root:x"), "{msg}");
        assert!(!msg.contains('|'), "{msg}");
        let text = "a = 1\nb = = 2\n";
        let e = toml::from_str::<toml::Table>(text).unwrap_err();
        assert!(toml_error_position(text, &e).starts_with("line 2, "));
    }

    /// QA-2417: a link out of the folder is not inside; one within is.
    #[cfg(unix)]
    #[test]
    fn real_paths_outside_the_folder_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        fs::write(other.path().join("secret"), b"x").unwrap();
        fs::write(dir.path().join("real.toml"), b"x").unwrap();
        std::os::unix::fs::symlink(other.path().join("secret"), dir.path().join("evil.toml"))
            .unwrap();
        std::os::unix::fs::symlink(dir.path().join("real.toml"), dir.path().join("alias.toml"))
            .unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        assert!(real_path_within(&root, &dir.path().join("evil.toml"))
            .unwrap()
            .is_none());
        assert!(real_path_within(&root, &dir.path().join("alias.toml"))
            .unwrap()
            .is_some());
        assert!(real_path_within(&root, &dir.path().join("real.toml"))
            .unwrap()
            .is_some());
    }

    /// QA-167: plain words, never `entity not found` or `(os error N)`.
    #[test]
    fn io_reasons_read_as_plain_words() {
        let kind = |k| io_reason(&io::Error::from(k));
        assert_eq!(kind(io::ErrorKind::NotFound), "no such file");
        assert_eq!(kind(io::ErrorKind::PermissionDenied), "permission denied");
        #[cfg(unix)]
        {
            assert_eq!(
                io_reason(&io::Error::from_raw_os_error(13)),
                "permission denied"
            );
            let long = io_reason(&io::Error::from_raw_os_error(36));
            assert_eq!(long, "file name too long or invalid");
        }
        let other = io_reason(&io::Error::other("Broken thing (os error 99) at x"));
        assert_eq!(other, "broken thing");
        assert_eq!(io_reason(&io::Error::other("TLS failed")), "TLS failed");
    }

    #[test]
    fn atomic_write_replaces_and_is_owner_only() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let p = dir.path().join("f.json");
        write_atomic(&p, b"one")?;
        write_atomic(&p, b"two")?;
        assert_eq!(fs::read(&p)?, b"two");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&p)?.permissions().mode() & 0o777, 0o600);
        }
        // No temp file is left behind.
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        Ok(())
    }

    /// PT-L3.0 QA: the temporary name was the process id only, so two
    /// threads saving the same file removed or renamed each other's.
    #[test]
    fn concurrent_atomic_writes_of_one_file_all_succeed() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let p = dir.path().join("f.toml");
        let results: Vec<io::Result<()>> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..8u8)
                .map(|i| {
                    let p = &p;
                    s.spawn(move || -> io::Result<()> {
                        for _ in 0..40 {
                            write_atomic(p, &[b'a' + i; 64])?;
                        }
                        Ok(())
                    })
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|_| Err(io::Error::other("panic"))))
                .collect()
        });
        for r in results {
            r?;
        }
        let back = fs::read(&p)?;
        assert_eq!(back.len(), 64);
        assert!(back.iter().all(|b| *b == back[0]), "one whole write");
        assert_eq!(fs::read_dir(dir.path())?.count(), 1, "no temp file left");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn atomic_write_replaces_a_symlink_instead_of_following_it() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let victim = dir.path().join("victim");
        fs::write(&victim, b"keep")?;
        let p = dir.path().join("f");
        std::os::unix::fs::symlink(&victim, &p)?;
        write_atomic(&p, b"new")?;
        assert_eq!(fs::read(&victim)?, b"keep");
        assert_eq!(fs::read(&p)?, b"new");
        Ok(())
    }

    #[test]
    fn a_new_file_write_never_replaces_anything() -> io::Result<()> {
        // QA-1607: check-then-rename replaced a file that appeared between.
        let dir = tempfile::tempdir()?;
        let p = dir.path().join("f.toml");
        write_new_atomic(&p, b"one")?;
        let again = write_new_atomic(&p, b"two");
        assert_eq!(
            again.map_err(|e| e.kind()),
            Err(io::ErrorKind::AlreadyExists)
        );
        assert_eq!(fs::read(&p)?, b"one");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&p)?.permissions().mode() & 0o777, 0o600);
        }
        // No temp file is left behind, after a success or a refusal.
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        Ok(())
    }

    #[test]
    fn concurrent_new_file_writes_have_exactly_one_winner() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let p = dir.path().join("race.toml");
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
        let handles: Vec<_> = (0..8u8)
            .map(|i| {
                let (p, b) = (p.clone(), barrier.clone());
                std::thread::spawn(move || {
                    b.wait();
                    write_new_atomic(&p, &[b'a' + i; 64]).is_ok()
                })
            })
            .collect();
        let wins = handles
            .into_iter()
            .map(|h| h.join().unwrap_or(false))
            .filter(|ok| *ok)
            .count();
        assert_eq!(wins, 1, "one writer wins, the rest see AlreadyExists");
        let bytes = fs::read(&p)?;
        assert_eq!(bytes.len(), 64);
        assert!(bytes.iter().all(|b| *b == bytes[0]), "one writer's bytes");
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_new_file_write_refuses_a_symlink_and_never_follows_it() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let victim = dir.path().join("victim");
        fs::write(&victim, b"keep")?;
        let p = dir.path().join("f.toml");
        std::os::unix::fs::symlink(&victim, &p)?;
        assert!(write_new_atomic(&p, b"new").is_err());
        assert_eq!(fs::read(&victim)?, b"keep");
        assert!(fs::symlink_metadata(&p)?.file_type().is_symlink());
        Ok(())
    }

    #[test]
    fn bounded_read_refuses_large_files() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let p = dir.path().join("f");
        fs::write(&p, b"12345")?;
        assert!(matches!(read_bounded(&p, 5), Ok(b) if b == b"12345"));
        assert!(matches!(read_bounded(&p, 4), Err(ReadError::TooLarge(5))));
        assert!(matches!(
            read_bounded(&dir.path().join("none"), 4),
            Err(ReadError::NotFound)
        ));
        assert!(matches!(
            read_bounded(dir.path(), 4),
            Err(ReadError::NotAFile)
        ));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn bounded_read_refuses_a_fifo_without_hanging() -> io::Result<()> {
        // Regression (V0 review): the type was checked on the path before
        // `open`, so a FIFO swapped in (or reached through a symlink)
        // blocked the reader in `open` forever.
        use rustix::fs::{mkfifoat, Mode, CWD};
        let dir = tempfile::tempdir()?;
        let fifo = dir.path().join("fifo");
        mkfifoat(CWD, &fifo, Mode::RUSR | Mode::WUSR)?;
        assert!(matches!(read_bounded(&fifo, 4), Err(ReadError::NotAFile)));
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&fifo, &link)?;
        assert!(matches!(read_bounded(&link, 4), Err(ReadError::NotAFile)));
        Ok(())
    }

    #[test]
    fn quarantine_never_overwrites_an_older_bad_file() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let p = dir.path().join("x.toml");
        fs::write(&p, b"1")?;
        assert_eq!(quarantine(&p)?, dir.path().join("x.toml.bad"));
        fs::write(&p, b"2")?;
        assert_eq!(quarantine(&p)?, dir.path().join("x.toml.bad.1"));
        assert_eq!(fs::read(dir.path().join("x.toml.bad"))?, b"1");
        Ok(())
    }

    #[test]
    fn a_vanished_open_project_folder_is_never_recreated() -> io::Result<()> {
        // CQ-1: the open project folder was renamed; a later save rebuilt
        // it as a husk (`scope.toml`, `apprentice/`) and said "saved".
        let data = tempfile::tempdir()?;
        let root = data.path().join("CON");
        create_private_dir(&root)?;
        let told = Arc::new(Mutex::new(Vec::new()));
        let guard = guard_open_project(&root, {
            let told = Arc::clone(&told);
            move |p| {
                told.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(p.to_path_buf());
            }
        });
        // While it exists, writers work as before.
        create_private_dir_all(&root.join("apprentice/threads"))?;
        write_atomic(&root.join("scope.toml"), b"x")?;
        fs::rename(&root, data.path().join("CON-moved"))?;
        for res in [
            create_private_dir_all(&root),
            create_private_dir_all(&root.join("apprentice")),
            create_private_dir(&root),
            write_atomic(&root.join("scope.toml"), b"y"),
            write_new_atomic(&root.join("recast.json"), b"y"),
        ] {
            let e = res.err().map(|e| e.to_string()).unwrap_or_default();
            assert_eq!(e, format!("project folder is gone: {}", root.display()));
        }
        assert!(!root.exists(), "no husk");
        assert_eq!(
            *told.lock().unwrap_or_else(PoisonError::into_inner),
            std::slice::from_ref(&root),
            "said once"
        );
        // A sibling is not inside it; and the guard ends when dropped.
        create_private_dir_all(&data.path().join("CON-other"))?;
        drop(guard);
        create_private_dir_all(&root)?;
        Ok(())
    }

    #[test]
    fn a_folder_that_vanishes_after_the_check_is_not_rebuilt() -> io::Result<()> {
        // CQ-1 review: the check and a recursive create were two steps; a
        // rename between them rebuilt the folder. `create_below` is the
        // step after the check: called with the folder already gone, it
        // must not create it (a recursive `create_dir_all` did).
        let data = tempfile::tempdir()?;
        let root = data.path().join("CON");
        create_private_dir(&root)?;
        let told = Arc::new(AtomicBool::new(false));
        let open = OpenRoot {
            root: root.clone(),
            told: AtomicBool::new(false),
            on_gone: Box::new({
                let told = Arc::clone(&told);
                move |_| told.store(true, Ordering::Release)
            }),
        };
        create_below(&open, &root.join("apprentice/threads"))?;
        assert!(root.join("apprentice/threads").is_dir());
        create_below(&open, &root)?;
        fs::rename(&root, data.path().join("CON-moved"))?;
        for dir in [
            root.join("apprentice/threads"),
            root.join("x"),
            root.clone(),
        ] {
            let e = create_below(&open, &dir).err().map(|e| e.to_string());
            assert_eq!(
                e,
                Some(format!("project folder is gone: {}", root.display()))
            );
        }
        assert!(!root.exists(), "no husk");
        assert!(told.load(Ordering::Acquire), "said");
        Ok(())
    }

    #[test]
    fn an_open_project_folder_is_never_made_again_by_its_own_name() -> io::Result<()> {
        // CQ-1 review: `create_private_dir(root)` on the open folder made
        // it again if it vanished after the check; now mkdir never runs on
        // it. Present, it answers as an existing directory does.
        let data = tempfile::tempdir()?;
        let root = data.path().join("P");
        create_private_dir(&root)?;
        let guard = guard_open_project(&root, |_| {});
        let e = create_private_dir(&root).err().map(|e| e.kind());
        assert_eq!(e, Some(io::ErrorKind::AlreadyExists));
        create_private_dir(&root.join("sub"))?;
        create_private_dir_all(&root.join("sub/deeper/still"))?;
        assert!(root.join("sub/deeper/still").is_dir());
        drop(guard);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn created_dirs_are_owner_only() -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir()?;
        let deep = dir.path().join("a/b");
        create_private_dir_all(&deep)?;
        assert_eq!(fs::metadata(&deep)?.permissions().mode() & 0o777, 0o700);
        let one = dir.path().join("c");
        create_private_dir(&one)?;
        assert_eq!(fs::metadata(&one)?.permissions().mode() & 0o777, 0o700);
        Ok(())
    }
}
