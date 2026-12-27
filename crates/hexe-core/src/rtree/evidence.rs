//! Downloaded files as evidence: where one goes in the project and how it
//! gets there.
//!
//! A file fetched from a share is written by the tool into the job's
//! private directory under a fixed name HEXE chose. [`collect`] then moves
//! its bytes to `<project>/evidence/<host>/<share>/<path…>` and returns
//! the SHA-256. The remote name is attacker-controlled, so it is never
//! used as a path: [`evidence_rel`] rebuilds the path from
//! [`safe_component`]s (no separator, no `..`, no dot file, no control
//! character, capped), [`collect`] refuses a destination whose real
//! directory is not inside the evidence folder (a link planted there),
//! never overwrites (a second download gets `name.1.ext`), reads the
//! tool's file without following a link and stops at a size cap.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};

use super::model::MAX_DEPTH;

/// The evidence folder's name inside a project.
pub const EVIDENCE_DIR: &str = "evidence";
/// Longest path component written, in bytes.
pub const MAX_COMPONENT: usize = 120;
/// The default cap of one download (1 GiB).
pub const DEFAULT_MAX_DOWNLOAD: u64 = 1 << 30;
/// How many numbered names are tried for a file that already exists.
const MAX_COPIES: u32 = 1000;

/// `s` as one safe path component: letters, digits, space and
/// `._-+@$()=,` are kept, anything else becomes `_`; no leading dot, no
/// trailing dot or space, never empty, at most [`MAX_COMPONENT`] bytes
/// (the extension survives a cut).
pub fn safe_component(s: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " ._-+@$()=,".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let keep = out.trim_end_matches(['.', ' ']).len();
    out.truncate(keep);
    let out = out.trim_start_matches(' ');
    let mut out = match out.strip_prefix('.') {
        Some(rest) => format!("_{rest}"),
        None => out.to_owned(),
    };
    if out.len() > MAX_COMPONENT {
        let ext = out
            .rfind('.')
            .and_then(|i| out.get(i..))
            .filter(|e| e.len() <= 17)
            .unwrap_or_default()
            .to_owned();
        let mut end = MAX_COMPONENT - ext.len();
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
        let keep = out.trim_end_matches(['.', ' ']).len();
        out.truncate(keep);
        out.push_str(&ext);
    }
    if out.is_empty() {
        out.push('_');
    }
    out
}

/// Where the file `path` of root `root` on `host` goes, relative to the
/// evidence folder: `<host>/<root>/<path…>`, every component a
/// [`safe_component`]. `None` for an empty or too deep path.
pub fn evidence_rel(host: &str, root: &str, path: &[String]) -> Option<PathBuf> {
    if path.is_empty() || path.len() > MAX_DEPTH + 1 {
        return None;
    }
    let mut out = PathBuf::from(safe_component(host));
    out.push(safe_component(root));
    for seg in path {
        out.push(safe_component(seg));
    }
    Some(out)
}

/// Where a file goes that did not arrive whole (RT3): `rel` with
/// `.incomplete` behind its name, so nobody takes it for the file.
pub fn incomplete_rel(rel: &Path) -> PathBuf {
    const TAIL: &str = ".incomplete";
    let name = rel.file_name().and_then(|n| n.to_str()).unwrap_or("_");
    let mut end = name.len().min(MAX_COMPONENT - TAIL.len());
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    rel.with_file_name(format!("{}{TAIL}", name.get(..end).unwrap_or_default()))
}

/// Why a download was not kept.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EvidenceError {
    /// The tool wrote no file.
    #[error("the tool wrote no file")]
    Missing,
    /// What the tool left is a link or a directory, not a file.
    #[error("the tool left something that is not a regular file")]
    NotAFile,
    /// The file is over the cap.
    #[error("the file is larger than the download cap of {0} bytes")]
    TooLarge(u64),
    /// The destination is not inside the evidence folder.
    #[error("the evidence path leaves the evidence folder")]
    Outside,
    /// Reading or writing failed.
    #[error("{0}")]
    Io(String),
}

fn io_err(e: &io::Error) -> EvidenceError {
    EvidenceError::Io(crate::project::fsutil::io_reason(e))
}

/// A file kept as evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collected {
    /// SHA-256 of its bytes, lowercase hex.
    pub sha256: String,
    /// Its length.
    pub len: u64,
    /// Where it is, relative to the evidence folder (`/`-separated).
    pub file: String,
}

fn open_source(src: &Path) -> Result<fs::File, EvidenceError> {
    match fs::symlink_metadata(src) {
        Ok(m) if m.is_file() => {}
        Ok(_) => return Err(EvidenceError::NotAFile),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(EvidenceError::Missing),
        Err(e) => return Err(io_err(&e)),
    }
    let mut o = fs::OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // A link swapped in after the check above is refused by the open.
        o.custom_flags(rustix::fs::OFlags::NOFOLLOW.bits().cast_signed());
    }
    let f = o.open(src).map_err(|_| EvidenceError::NotAFile)?;
    match f.metadata() {
        Ok(m) if m.is_file() => Ok(f),
        Ok(_) => Err(EvidenceError::NotAFile),
        Err(e) => Err(io_err(&e)),
    }
}

fn create_new(path: &Path) -> io::Result<fs::File> {
    let mut o = fs::OpenOptions::new();
    // `create_new` (O_EXCL) never follows a link planted at the path and
    // never overwrites evidence.
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)
}

/// `name` with `.n` before its extension (`a.bak` → `a.1.bak`).
fn numbered(name: &str, n: u32) -> String {
    match name.rfind('.').filter(|i| *i > 0) {
        Some(i) => format!(
            "{}.{n}{}",
            name.get(..i).unwrap_or_default(),
            name.get(i..).unwrap_or_default()
        ),
        None => format!("{name}.{n}"),
    }
}

/// `parent` with every component that is a file in the evidence folder
/// numbered (RT11): a server may have a folder today where a file of the
/// same (sanitised) name was fetched before. A link is left as it is, for
/// [`collect`] to refuse.
fn free_parent(evidence_root: &Path, parent: &Path) -> Result<PathBuf, EvidenceError> {
    let mut out = PathBuf::new();
    for c in parent.components() {
        let name = c.as_os_str().to_str().ok_or(EvidenceError::Outside)?;
        let is_file = |n: &str| {
            fs::symlink_metadata(evidence_root.join(&out).join(n)).is_ok_and(|m| m.is_file())
        };
        let free = (0..MAX_COPIES)
            .map(|n| match n {
                0 => name.to_owned(),
                n => numbered(name, n),
            })
            .find(|n| !is_file(n))
            .ok_or_else(|| {
                EvidenceError::Io("too many files with a folder's name there".to_owned())
            })?;
        out.push(free);
    }
    Ok(out)
}

/// Gives the finished copy `part` the name `name` in `dir`, or the next
/// free numbered one; never replaces a file. `part` may be left behind.
fn place(part: &Path, dir: &Path, name: &str) -> Result<String, EvidenceError> {
    for n in 0..MAX_COPIES {
        let try_name = if n == 0 {
            name.to_owned()
        } else {
            numbered(name, n)
        };
        let dest = dir.join(&try_name);
        match fs::hard_link(part, &dest) {
            Ok(()) => return Ok(try_name),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            // No hard links here (FAT, some network shares): take the name
            // with an empty file, then move the copy over it.
            Err(_) => {}
        }
        match create_new(&dest) {
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io_err(&e)),
        }
        return match fs::rename(part, &dest) {
            Ok(()) => Ok(try_name),
            Err(e) => {
                let _ = fs::remove_file(&dest);
                Err(io_err(&e))
            }
        };
    }
    Err(EvidenceError::Io(
        "too many copies of this file in the evidence folder".to_owned(),
    ))
}

/// Copies the tool's file `src` to `rel` under `evidence_root` (made
/// owner-only if missing), hashing it on the way. The name appears only
/// once the whole file is written. At most `max` bytes;
/// a file over it leaves nothing behind. Blocking: call it off the async
/// threads.
pub fn collect(
    src: &Path,
    evidence_root: &Path,
    rel: &Path,
    max: u64,
) -> Result<Collected, EvidenceError> {
    let plain = rel.components().all(|c| matches!(c, Component::Normal(_)));
    let (Some(parent), Some(name), true) = (
        rel.parent(),
        rel.file_name().and_then(|n| n.to_str()),
        plain,
    ) else {
        return Err(EvidenceError::Outside);
    };
    let mut from = open_source(src)?;
    if from.metadata().map_err(|e| io_err(&e))?.len() > max {
        return Err(EvidenceError::TooLarge(max));
    }
    let parent = &free_parent(evidence_root, parent)?;
    let dir = evidence_root.join(parent);
    crate::project::fsutil::create_private_dir_all(&dir).map_err(|e| io_err(&e))?;
    let real_root = fs::canonicalize(evidence_root).map_err(|e| io_err(&e))?;
    let real_dir = fs::canonicalize(&dir).map_err(|e| io_err(&e))?;
    if !real_dir.starts_with(&real_root) {
        return Err(EvidenceError::Outside);
    }
    // Under a name that cannot be taken for the file (a remote name never
    // starts with a dot, [`safe_component`]) until every byte is there.
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let part = real_dir.join(format!(
        ".hexe-{}-{}.part",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let mut to = create_new(&part).map_err(|e| io_err(&e))?;
    let mut hash = Sha256::new();
    let mut len: u64 = 0;
    let mut buf = vec![0u8; 64 * 1024];
    let copied = loop {
        let n = match from.read(&mut buf) {
            Ok(0) => break Ok(()),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => break Err(io_err(&e)),
        };
        len += n as u64;
        if len > max {
            break Err(EvidenceError::TooLarge(max));
        }
        let chunk = buf.get(..n).unwrap_or_default();
        hash.update(chunk);
        if let Err(e) = to.write_all(chunk) {
            break Err(io_err(&e));
        }
    };
    let copied = copied.and_then(|()| to.sync_all().map_err(|e| io_err(&e)));
    drop(to);
    let placed = copied.and_then(|()| place(&part, &real_dir, name));
    let _ = fs::remove_file(&part);
    let kept_name = placed?;
    crate::project::fsutil::sync_dir(&real_dir.join(&kept_name));
    let file = parent
        .components()
        .filter_map(|c| c.as_os_str().to_str())
        .chain([kept_name.as_str()])
        .collect::<Vec<_>>()
        .join("/");
    Ok(Collected {
        sha256: hash.finalize().iter().map(|b| format!("{b:02x}")).collect(),
        len,
        file,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use proptest::prelude::*;

    use super::*;

    proptest! {
        #[test]
        fn a_component_is_always_one_harmless_name(s in "\\PC{0,200}|[./\\\\ ~\\x00-\\x1f]{0,40}") {
            let c = safe_component(&s);
            prop_assert!(!c.is_empty() && c.len() <= MAX_COMPONENT);
            prop_assert!(!c.contains(['/', '\\', '\0']));
            prop_assert!(!c.chars().any(char::is_control));
            prop_assert!(!c.starts_with('.') && c != "." && c != "..");
            prop_assert!(!c.ends_with(['.', ' ']));
            let p = Path::new(&c);
            prop_assert_eq!(p.components().count(), 1);
            prop_assert!(matches!(p.components().next(), Some(Component::Normal(_))));
        }

        #[test]
        fn an_evidence_path_never_leaves_its_folder(
            host in "\\PC{0,40}",
            share in "\\PC{0,40}",
            path in proptest::collection::vec("\\PC{0,60}|\\.\\.|/etc/passwd|\\.\\./\\.\\./x", 1..8),
        ) {
            let rel = evidence_rel(&host, &share, &path).unwrap();
            prop_assert!(rel.is_relative());
            prop_assert_eq!(rel.components().count(), path.len() + 2);
            prop_assert!(rel.components().all(|c| matches!(c, Component::Normal(_))));
        }
    }

    #[test]
    fn hostile_names_become_plain_ones() {
        assert_eq!(safe_component("../../etc/passwd"), "_._.._etc_passwd");
        assert_eq!(safe_component(".ssh"), "_ssh");
        assert_eq!(safe_component(".."), "_");
        assert_eq!(safe_component(""), "_");
        assert_eq!(safe_component("a\u{202e}gpj.exe"), "a_gpj.exe");
        assert_eq!(
            safe_component("ERP 2026 (final).bak"),
            "ERP 2026 (final).bak"
        );
        let long = format!("{}.kdbx", "x".repeat(400));
        let c = safe_component(&long);
        assert!(c.len() <= MAX_COMPONENT && c.ends_with(".kdbx"));
        assert!(evidence_rel("h", "s", &[]).is_none());
        assert_eq!(
            evidence_rel("fe80::1", "Finance$", &["Backups".into(), "a.bak".into()]).unwrap(),
            Path::new("fe80__1/Finance$/Backups/a.bak")
        );
    }

    #[test]
    fn a_file_is_copied_hashed_and_never_overwritten() {
        let job = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let root = project.path().join(EVIDENCE_DIR);
        let src = job.path().join("download.bin");
        fs::write(&src, b"abc").unwrap();
        let rel = evidence_rel("127.0.0.3", "Finance$", &["a.txt".into()]).unwrap();
        let got = collect(&src, &root, &rel, 10).unwrap();
        assert_eq!(got.len, 3);
        assert_eq!(
            got.sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(got.file, "127.0.0.3/Finance$/a.txt");
        assert_eq!(fs::read(root.join(&got.file)).unwrap(), b"abc");
        // Again: a new numbered file, the first one untouched.
        fs::write(&src, b"abcd").unwrap();
        let again = collect(&src, &root, &rel, 10).unwrap();
        assert_eq!(again.file, "127.0.0.3/Finance$/a.1.txt");
        assert_eq!(fs::read(root.join(&got.file)).unwrap(), b"abc");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(root.join(&got.file))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn a_file_where_a_folder_is_needed_does_not_cost_the_download() {
        let job = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let root = project.path().join(EVIDENCE_DIR);
        let src = job.path().join("download.bin");
        fs::write(&src, b"one").unwrap();
        collect(&src, &root, Path::new("h/s/logs"), 10).unwrap();
        fs::write(&src, b"two").unwrap();
        for name in ["a.txt", "b.txt"] {
            let got = collect(&src, &root, &Path::new("h/s/logs").join(name), 10).unwrap();
            assert_eq!(got.file, format!("h/s/logs.1/{name}"));
            assert_eq!(fs::read(root.join(&got.file)).unwrap(), b"two");
        }
        assert_eq!(fs::read(root.join("h/s/logs")).unwrap(), b"one");
    }

    #[test]
    fn an_incomplete_file_says_so_in_its_name() {
        assert_eq!(
            incomplete_rel(Path::new("h/s/a.kdbx")),
            Path::new("h/s/a.kdbx.incomplete")
        );
        let long = incomplete_rel(&Path::new("h/s").join("ä".repeat(60)));
        let name = long.file_name().unwrap().to_str().unwrap();
        assert!(name.len() <= MAX_COMPONENT && name.ends_with(".incomplete"));
    }

    #[test]
    fn too_large_missing_and_escaping_downloads_leave_nothing() {
        let job = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let root = project.path().join(EVIDENCE_DIR);
        let src = job.path().join("download.bin");
        let rel = Path::new("h/s/a.bin");
        assert_eq!(collect(&src, &root, rel, 10), Err(EvidenceError::Missing));
        fs::write(&src, vec![0u8; 11]).unwrap();
        assert_eq!(
            collect(&src, &root, rel, 10),
            Err(EvidenceError::TooLarge(10))
        );
        assert!(!root.join(rel).exists());
        for bad in ["../x", "/etc/x", "h/../../x", ""] {
            assert_eq!(
                collect(&src, &root, Path::new(bad), 100),
                Err(EvidenceError::Outside),
                "{bad}"
            );
        }
        assert!(!project.path().join("x").exists());
    }

    #[cfg(unix)]
    #[test]
    fn links_are_followed_neither_in_the_job_nor_out_of_the_evidence_folder() {
        let job = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let root = project.path().join(EVIDENCE_DIR);
        // The tool planted a link where its download should be.
        let secret = outside.path().join("secret");
        fs::write(&secret, b"local secret").unwrap();
        let src = job.path().join("download.bin");
        std::os::unix::fs::symlink(&secret, &src).unwrap();
        assert_eq!(
            collect(&src, &root, Path::new("h/s/a"), 100),
            Err(EvidenceError::NotAFile)
        );
        // A folder of the evidence tree is a link to somewhere else.
        fs::remove_file(&src).unwrap();
        fs::write(&src, b"abc").unwrap();
        fs::create_dir_all(root.join("h")).unwrap();
        std::os::unix::fs::symlink(outside.path(), root.join("h/s")).unwrap();
        assert_eq!(
            collect(&src, &root, Path::new("h/s/a"), 100),
            Err(EvidenceError::Outside)
        );
        assert!(!outside.path().join("a").exists());
    }

    /// CRASHTOOLS-5: a crash, a kill or a power loss in the middle of
    /// the copy must not leave a cut-off file under the whole file's name,
    /// so the name may appear only once the content is complete.
    #[test]
    fn a_file_under_its_final_name_is_always_whole() {
        use std::sync::atomic::AtomicBool;
        const LEN: u64 = 32 << 20;
        let job = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        let root = project.path().join(EVIDENCE_DIR);
        let src = job.path().join("download.bin");
        fs::File::create(&src).unwrap().set_len(LEN).unwrap();
        let rel = evidence_rel("127.0.0.3", "Finance$", &["a.bin".into()]).unwrap();
        let dest = root.join(&rel);
        let stop = AtomicBool::new(false);
        let (ready, started) = std::sync::mpsc::channel();
        let cut = std::thread::scope(|s| {
            let watch = s.spawn(|| {
                ready.send(()).unwrap();
                while !stop.load(Ordering::Relaxed) {
                    match fs::metadata(&dest) {
                        Ok(m) if m.len() < LEN => return Some(m.len()),
                        _ => std::thread::yield_now(),
                    }
                }
                None
            });
            started.recv().unwrap();
            let got = collect(&src, &root, &rel, LEN);
            stop.store(true, Ordering::Relaxed);
            assert_eq!(got.unwrap().len, LEN);
            watch.join().unwrap()
        });
        assert_eq!(cut, None, "a cut-off file stood under its final name");
    }
}
