//! Wordlists that just work (L3): where the common lists usually live, and
//! the check every `[wordlists]` path passes before a run.
//!
//! hexe ships no wordlists. When an action's wordlist is not configured,
//! [`detect`] looks for the usual SecLists and dirb files (Debian/Kali
//! packages, Homebrew on Apple silicon and Intel, `/opt`) and the UI offers
//! the first one found. Both functions only ask the file system whether a
//! path is a regular file: nothing is opened or read. They block, so the
//! engine calls them on the blocking pool, never on the UI thread.

use std::path::{Path, PathBuf};

/// Where SecLists is installed (the directory holding `Discovery/`).
pub const SECLISTS_ROOTS: [&str; 6] = [
    "/usr/share/seclists",
    "/usr/share/wordlists/seclists",
    "/usr/share/SecLists",
    "/opt/homebrew/share/seclists",
    "/usr/local/share/seclists",
    "/opt/SecLists",
];

/// The files each built-in wordlist name is looked for as: paths under
/// a SecLists root first, then absolute paths (dirb).
const KNOWN: [(&str, &[&str], &[&str]); 3] = [
    (
        "common",
        &["Discovery/Web-Content/common.txt"],
        &[
            "/usr/share/wordlists/dirb/common.txt",
            "/usr/share/dirb/wordlists/common.txt",
        ],
    ),
    (
        "raft-small-directories",
        &["Discovery/Web-Content/raft-small-directories.txt"],
        &[],
    ),
    (
        "smtp-users",
        &["Usernames/top-usernames-shortlist.txt"],
        &[],
    ),
];

/// The paths [`detect`] tries for wordlist `name`, in order (empty for a
/// name hexe knows nothing about).
pub fn candidates(name: &str) -> Vec<PathBuf> {
    let Some((_, under, absolute)) = KNOWN.iter().find(|(n, _, _)| *n == name) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = Vec::new();
    for root in SECLISTS_ROOTS {
        for rel in *under {
            out.push(Path::new(root).join(rel));
        }
    }
    out.extend(absolute.iter().map(PathBuf::from));
    out
}

/// The first of `paths` that is a regular file (symlinks followed).
/// Blocks: call it off the UI thread.
pub fn first_file(paths: &[PathBuf]) -> Option<PathBuf> {
    paths
        .iter()
        .find(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file()))
        .cloned()
}

/// The first usual location of wordlist `name` that holds a file.
/// Blocks: call it off the UI thread.
pub fn detect(name: &str) -> Option<PathBuf> {
    first_file(&candidates(name))
}

/// Why a configured wordlist path cannot be used, checked without reading
/// it: it must be absolute UTF-8 without control characters (as
/// [`super::prepare()`] requires) and name an existing regular file.
/// Blocks: call it off the UI thread.
pub fn check(path: &Path) -> Result<(), &'static str> {
    let Some(s) = path.to_str() else {
        return Err("the path is not UTF-8");
    };
    if s.chars().any(char::is_control) {
        return Err("the path contains control characters");
    }
    if !path.is_absolute() {
        return Err("the path must be absolute");
    }
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() => Ok(()),
        Ok(m) if m.is_dir() => Err("it is a directory, not a file"),
        Ok(_) => Err("it is not a regular file"),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Err("permission denied"),
        Err(_) => Err("no file at that path"),
    }
}

/// Largest file [`count_lines`] reads (bytes).
pub const MAX_COUNTED: u64 = 32 * 1024 * 1024;

/// How many lines the file at `path` has (a last line without a line
/// break counts), or `None` when it cannot be read or is larger than
/// [`MAX_COUNTED`]. Blocks: call it off the UI thread.
pub fn count_lines(path: &Path) -> Option<u64> {
    use std::io::Read;
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_COUNTED {
        return None;
    }
    let mut file = std::fs::File::open(path).ok()?.take(MAX_COUNTED);
    let mut buf = vec![0u8; 64 * 1024];
    let (mut lines, mut last) = (0u64, b'\n');
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        let chunk = buf.get(..n)?;
        lines += chunk.iter().filter(|b| **b == b'\n').count() as u64;
        last = chunk.last().copied().unwrap_or(last);
    }
    Some(lines + u64::from(last != b'\n'))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn candidates_cover_seclists_and_dirb() {
        let c = candidates("common");
        assert_eq!(
            c.first().unwrap(),
            Path::new("/usr/share/seclists/Discovery/Web-Content/common.txt")
        );
        for want in [
            "/opt/homebrew/share/seclists/Discovery/Web-Content/common.txt",
            "/usr/local/share/seclists/Discovery/Web-Content/common.txt",
            "/usr/share/wordlists/dirb/common.txt",
            "/usr/share/dirb/wordlists/common.txt",
        ] {
            assert!(c.contains(&PathBuf::from(want)), "{want}");
        }
        assert!(candidates("raft-small-directories")
            .iter()
            .all(|p| p.ends_with("raft-small-directories.txt")));
        assert!(candidates("my-own").is_empty());
    }

    #[test]
    fn detection_and_checks_only_look_at_the_file_system() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("common.txt");
        std::fs::write(&file, "admin\n").unwrap();
        let missing = dir.path().join("nope.txt");
        assert_eq!(
            first_file(&[missing.clone(), dir.path().to_path_buf(), file.clone()]),
            Some(file.clone())
        );
        assert_eq!(first_file(std::slice::from_ref(&missing)), None);
        assert_eq!(check(&file), Ok(()));
        // G2: counted, a last line without a break included.
        assert_eq!(count_lines(&file), Some(1));
        std::fs::write(&file, "a\nb").unwrap();
        assert_eq!(count_lines(&file), Some(2));
        std::fs::write(&file, "").unwrap();
        assert_eq!(count_lines(&file), Some(0));
        assert_eq!(count_lines(&missing), None);
        assert_eq!(count_lines(dir.path()), None);
        // QA-144: a missing file and a directory are refused with a reason.
        assert_eq!(check(&missing), Err("no file at that path"));
        assert_eq!(check(dir.path()), Err("it is a directory, not a file"));
        assert_eq!(
            check(Path::new("relative/common.txt")),
            Err("the path must be absolute")
        );
        assert_eq!(
            check(Path::new("/tmp/a\u{1b}b")),
            Err("the path contains control characters")
        );
    }
}
