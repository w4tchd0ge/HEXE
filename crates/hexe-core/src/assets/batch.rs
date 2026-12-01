//! What `Import scan…` imports (L8): one file, every file a glob in the
//! file name matches (`~/scans/*.xml`), or an nmap `-oA` set named by its
//! basename (`~/scans/web` → `web.xml` + `web.gnmap`; `web.nmap`, the
//! normal output, is skipped with a note). Several files import as one
//! batch ([`AssetStore::import_spec`](super::AssetStore::import_spec)).
//!
//! Also the import prompt's Tab completion ([`complete`]). Everything here
//! touches the file system: call it off the UI thread. Directory listings
//! stop after [`MAX_DIR_ENTRIES`] entries, so a huge directory cannot
//! stall an import or a completion.

use std::path::{Path, PathBuf};

use super::model::ImportRecord;
use super::store::{natural_cmp, AssetsError, AssetsResult};

/// Most files one import takes.
pub const MAX_BATCH_FILES: usize = 64;
/// Most directory entries a glob or a completion looks at.
pub const MAX_DIR_ENTRIES: usize = 10_000;
/// Most names a completion returns.
pub const MAX_COMPLETIONS: usize = 200;
/// Most unknown ffuf origins one import asks about; the rest are skipped.
pub const MAX_ASK_ORIGINS: usize = 32;

/// Why nmap's normal output in a set is skipped.
pub const NORMAL_OUTPUT_NOTE: &str = "nmap's normal output (-oN)";

/// The files an import spec names, in import order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportSet {
    /// Files to import.
    pub files: Vec<PathBuf>,
    /// Files left out, with why (an `-oA` set's `.nmap`).
    pub skipped: Vec<SkippedFile>,
}

impl ImportSet {
    /// One file and nothing skipped: errors are the import's own.
    pub fn is_single(&self) -> bool {
        self.files.len() == 1 && self.skipped.is_empty()
    }
}

/// A file a batch did not import, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedFile {
    /// The file's name (no directory; untrusted text).
    pub name: String,
    /// Why (`nmap's normal output (-oN)`).
    pub why: String,
}

/// What became of one file of a batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileOutcome {
    /// Merged in.
    Imported(ImportRecord),
    /// The same bytes were imported before.
    Duplicate(ImportRecord),
    /// Left out on purpose (normal output in a set).
    Skipped(SkippedFile),
    /// Refused: the file's name and the reason (an [`AssetsError`]'s text).
    Failed {
        /// The file's name.
        name: String,
        /// Why.
        reason: String,
    },
}

/// What an import of one or more files did, file by file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchOutcome {
    /// One entry per file, in import order.
    pub files: Vec<FileOutcome>,
}

impl BatchOutcome {
    /// The records of the files merged in.
    pub fn imported(&self) -> impl Iterator<Item = &ImportRecord> {
        self.files.iter().filter_map(|f| match f {
            FileOutcome::Imported(r) => Some(r),
            _ => None,
        })
    }

    /// Files imported before.
    pub fn duplicates(&self) -> usize {
        self.count(|f| matches!(f, FileOutcome::Duplicate(_)))
    }

    /// Files skipped on purpose.
    pub fn skipped(&self) -> usize {
        self.count(|f| matches!(f, FileOutcome::Skipped(_)))
    }

    /// Files refused.
    pub fn failed(&self) -> usize {
        self.count(|f| matches!(f, FileOutcome::Failed { .. }))
    }

    fn count(&self, f: impl Fn(&FileOutcome) -> bool) -> usize {
        self.files.iter().filter(|x| f(x)).count()
    }
}

impl From<super::model::ImportOutcome> for BatchOutcome {
    /// A one-file batch.
    fn from(o: super::model::ImportOutcome) -> Self {
        Self {
            files: vec![match o {
                super::model::ImportOutcome::Imported(r) => FileOutcome::Imported(r),
                super::model::ImportOutcome::Duplicate(r) => FileOutcome::Duplicate(r),
            }],
        }
    }
}

/// An origin of ffuf hits that matches no service (L8): `12 URLs on
/// https://app.test:443 match no service`. Built from validated URLs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnmatchedOrigin {
    /// The first hit on it was `https`.
    pub https: bool,
    /// Canonical IP (no brackets) or validated name.
    pub host: String,
    /// Port.
    pub port: u16,
    /// Hits on it, over the whole batch.
    pub urls: u64,
}

impl UnmatchedOrigin {
    /// `https://app.test:443` (IPv6 bracketed; the port always shown).
    pub fn label(&self) -> String {
        let scheme = if self.https { "https" } else { "http" };
        if self.host.contains(':') {
            format!("{scheme}://[{}]:{}", self.host, self.port)
        } else {
            format!("{scheme}://{}:{}", self.host, self.port)
        }
    }

    /// The `(host, port)` an [`OriginPolicy`] names it by.
    pub fn key(&self) -> (String, u16) {
        (self.host.clone(), self.port)
    }
}

/// The origins [`SetOutcome::Ask`] asks about (it reads as their slice)
/// and how many matched no service in all (QA-405: `showing 32 of N`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    /// The origins offered, the biggest first.
    pub origins: Vec<UnmatchedOrigin>,
    /// Every origin that matched no service (at least `origins.len()`).
    pub total: usize,
}

impl std::ops::Deref for Asked {
    type Target = [UnmatchedOrigin];

    fn deref(&self) -> &[UnmatchedOrigin] {
        &self.origins
    }
}

/// What an ffuf import does with hits whose origin matches no service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OriginPolicy {
    /// Import nothing and return the origins to ask about
    /// ([`SetOutcome::Ask`]); with none to ask, import.
    Ask,
    /// Add these `(host, port)` origins as services (source `ffuf
    /// import`); skip every other unknown origin.
    Decided {
        /// Origins to add.
        add: Vec<(String, u16)>,
    },
}

impl OriginPolicy {
    /// Skip every unknown origin (non-interactive imports).
    pub fn skip_all() -> Self {
        Self::Decided { add: Vec::new() }
    }
}

/// The answer of [`AssetStore::import_spec`](super::AssetStore::import_spec).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SetOutcome {
    /// Ask about these origins first (the biggest first, at most
    /// [`MAX_ASK_ORIGINS`]); nothing was imported.
    Ask(Asked),
    /// Imported.
    Done(BatchOutcome),
}

/// Whether `s` has a glob character (`*`, `?`, `[`).
pub fn has_glob(s: &str) -> bool {
    s.contains(['*', '?', '['])
}

/// The files `path` names (`~` already expanded): itself if it exists;
/// the regular files a glob in its last component matches (wildcards in
/// a directory are refused); else an `-oA` set (`path.xml`,
/// `path.gnmap`, with `path.nmap` skipped). A missing file is
/// [`AssetsError::NotFound`]; a glob matching nothing
/// [`AssetsError::NoMatch`]; over [`MAX_BATCH_FILES`]
/// [`AssetsError::TooManyFiles`].
pub fn expand(path: &Path) -> AssetsResult<ImportSet> {
    let text = path.to_string_lossy();
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if has_glob(&name) && std::fs::symlink_metadata(path).is_err() {
        if path
            .parent()
            .is_some_and(|p| has_glob(&p.to_string_lossy()))
        {
            return Err(AssetsError::BadPattern(
                "wildcards work in the file name only".to_owned(),
            ));
        }
        return glob_set(path, &name);
    }
    if has_glob(&text) && std::fs::symlink_metadata(path).is_err() {
        return Err(AssetsError::BadPattern(
            "wildcards work in the file name only".to_owned(),
        ));
    }
    if std::fs::symlink_metadata(path).is_ok() {
        return Ok(ImportSet {
            files: vec![path.to_path_buf()],
            skipped: Vec::new(),
        });
    }
    // An -oA basename: scan → scan.xml, scan.gnmap (scan.nmap skipped).
    let with = |ext: &str| {
        let mut s = path.as_os_str().to_owned();
        s.push(ext);
        PathBuf::from(s)
    };
    let is_file = |p: &Path| std::fs::metadata(p).is_ok_and(|m| m.is_file());
    let (xml, gnmap, normal) = (with(".xml"), with(".gnmap"), with(".nmap"));
    let mut set = ImportSet::default();
    for p in [xml, gnmap] {
        if is_file(&p) {
            set.files.push(p);
        }
    }
    if set.files.is_empty() {
        if is_file(&normal) {
            // Only normal output: imported alone, so it is refused with
            // what to import instead.
            set.files.push(normal);
            return Ok(set);
        }
        return Err(AssetsError::NotFound(path.to_path_buf()));
    }
    if is_file(&normal) {
        set.skipped.push(SkippedFile {
            name: format!("{name}.nmap"),
            why: NORMAL_OUTPUT_NOTE.to_owned(),
        });
    }
    Ok(set)
}

/// The regular files in `path`'s directory whose names match `pattern`.
fn glob_set(path: &Path, pattern: &str) -> AssetsResult<ImportSet> {
    let dir = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let pat: Vec<char> = pattern.chars().collect();
    let hidden_ok = pattern.starts_with('.');
    let entries = std::fs::read_dir(&dir).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => AssetsError::NotFound(dir.clone()),
        _ => AssetsError::Io {
            path: dir.clone(),
            source: e,
        },
    })?;
    let mut names: Vec<String> = Vec::new();
    for entry in entries.take(MAX_DIR_ENTRIES).flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if (name.starts_with('.') && !hidden_ok) || !glob_match(&pat, &name) {
            continue;
        }
        // Follows symlinks: a link to a scan file is a scan file.
        if std::fs::metadata(entry.path()).is_ok_and(|m| m.is_file()) {
            names.push(name);
        }
    }
    if names.is_empty() {
        return Err(AssetsError::NoMatch(path.to_path_buf()));
    }
    names.sort_by(|a, b| natural_cmp(a, b));
    let mut set = ImportSet::default();
    for name in names {
        if name.ends_with(".nmap") {
            set.skipped.push(SkippedFile {
                name,
                why: NORMAL_OUTPUT_NOTE.to_owned(),
            });
        } else {
            set.files.push(dir.join(name));
        }
    }
    if set.files.len() > MAX_BATCH_FILES {
        return Err(AssetsError::TooManyFiles {
            count: set.files.len(),
            max: MAX_BATCH_FILES,
        });
    }
    Ok(set)
}

/// Whether `name` matches the shell glob `pat`: `*` (any run), `?` (one
/// character), `[abc]`, `[a-z]`, `[!x]`/`[^x]`; an unclosed `[` is a
/// literal. Iterative (no recursion, linear backtracking on the last `*`).
pub fn glob_match(pat: &[char], name: &str) -> bool {
    let name: Vec<char> = name.chars().collect();
    let (mut p, mut n) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        let Some(&c) = name.get(n) else { break };
        match pat.get(p) {
            Some('*') => {
                star = Some((p, n));
                p += 1;
                continue;
            }
            Some('?') => {
                p += 1;
                n += 1;
                continue;
            }
            Some('[') => {
                if let Some((hit, len)) = class(pat.get(p..).unwrap_or_default(), c) {
                    if hit {
                        p += len;
                        n += 1;
                        continue;
                    }
                } else if c == '[' {
                    p += 1;
                    n += 1;
                    continue;
                }
            }
            Some(&x) if x == c => {
                p += 1;
                n += 1;
                continue;
            }
            _ => {}
        }
        match star {
            Some((sp, sn)) => {
                p = sp + 1;
                n = sn + 1;
                star = Some((sp, sn + 1));
            }
            None => return false,
        }
    }
    pat.get(p..).unwrap_or_default().iter().all(|c| *c == '*')
}

/// A `[...]` class at the start of `pat` tested against `c`: whether it
/// matches and the class's length, or `None` when it is not closed.
fn class(pat: &[char], c: char) -> Option<(bool, usize)> {
    let mut i = 1;
    let negate = matches!(pat.get(i), Some('!' | '^'));
    if negate {
        i += 1;
    }
    let mut hit = false;
    let mut first = true;
    loop {
        let x = *pat.get(i)?;
        if x == ']' && !first {
            return Some((hit != negate, i + 1));
        }
        first = false;
        if pat.get(i + 1) == Some(&'-') && pat.get(i + 2).is_some_and(|e| *e != ']') {
            let end = *pat.get(i + 2)?;
            if x <= c && c <= end {
                hit = true;
            }
            i += 3;
        } else {
            if x == c {
                hit = true;
            }
            i += 1;
        }
    }
}

/// What Tab completes a typed path to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Completion {
    /// The new field text (the typed text when nothing matched).
    pub text: String,
    /// The names that matched (directories end in `/`), naturally sorted,
    /// at most [`MAX_COMPLETIONS`].
    pub matches: Vec<String>,
    /// More matched than [`MAX_COMPLETIONS`] (or the listing stopped at
    /// [`MAX_DIR_ENTRIES`]).
    pub more: bool,
}

/// Completes `typed` (what the field holds; `expanded` is the same with
/// `~` expanded): the names in its directory starting with its last
/// component (hidden ones only after a typed `.`). One match replaces the
/// last component (a directory gets a `/`); several extend it to their
/// longest common prefix. Names that are not UTF-8 are left out.
pub fn complete(typed: &str, expanded: &Path) -> Completion {
    let unchanged = || Completion {
        text: typed.to_owned(),
        ..Completion::default()
    };
    if typed.is_empty() {
        return unchanged();
    }
    if typed == "~" {
        return Completion {
            text: "~/".to_owned(),
            ..Completion::default()
        };
    }
    let (head, prefix) = match typed.rfind('/') {
        Some(i) => typed.split_at(i + 1),
        None => ("", typed),
    };
    let ex = expanded.to_string_lossy();
    // The directory: the expanded text up to its last `/`.
    let dir = match ex.rfind('/') {
        Some(0) => PathBuf::from("/"),
        Some(i) => PathBuf::from(ex.get(..i).unwrap_or_default()),
        None => PathBuf::from("."),
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return unchanged();
    };
    let mut matches: Vec<String> = Vec::new();
    let mut more = false;
    let mut seen = 0usize;
    for entry in entries.flatten() {
        seen += 1;
        if seen > MAX_DIR_ENTRIES {
            more = true;
            break;
        }
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !name.starts_with(prefix) || (name.starts_with('.') && !prefix.starts_with('.')) {
            continue;
        }
        let is_dir = std::fs::metadata(entry.path()).is_ok_and(|m| m.is_dir());
        matches.push(if is_dir { format!("{name}/") } else { name });
    }
    matches.sort_by(|a, b| natural_cmp(a, b));
    let text = match matches.as_slice() {
        [] => typed.to_owned(),
        [one] => format!("{head}{one}"),
        many => format!("{head}{}", common_prefix(many)),
    };
    if matches.len() > MAX_COMPLETIONS {
        matches.truncate(MAX_COMPLETIONS);
        more = true;
    }
    Completion {
        text,
        matches,
        more,
    }
}

/// The longest common prefix of `names` (by characters).
fn common_prefix(names: &[String]) -> String {
    let Some(first) = names.first() else {
        return String::new();
    };
    let mut len = first.chars().count();
    for n in names.iter().skip(1) {
        len = len.min(
            first
                .chars()
                .zip(n.chars())
                .take_while(|(a, b)| a == b)
                .count(),
        );
    }
    first.chars().take(len).collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn g(p: &str, n: &str) -> bool {
        glob_match(&p.chars().collect::<Vec<_>>(), n)
    }

    #[test]
    fn globs_match_like_a_shell() {
        assert!(g("*.xml", "scan.xml"));
        assert!(!g("*.xml", "scan.xml.bak"));
        assert!(g("scan?.xml", "scan1.xml"));
        assert!(!g("scan?.xml", "scan.xml"));
        assert!(g("scan[0-9].*", "scan7.gnmap"));
        assert!(!g("scan[!0-9].*", "scan7.gnmap"));
        assert!(g("scan[^0-9].*", "scanx.gnmap"));
        assert!(g("a[bc]d", "acd"));
        assert!(g("[]]x", "]x"));
        assert!(g("a[b", "a[b"), "an unclosed class is a literal");
        assert!(g("*", ""));
        assert!(g("**a*b*", "xxaxxbxx"));
        assert!(!g("*a*b", "xxaxxbxxc"));
        // Pathological patterns stay linear-ish (no exponential blowup).
        let long = "a".repeat(5000);
        assert!(!g(&format!("{}b", "*a".repeat(50)), &long));
    }

    fn dir() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn touch(d: &Path, name: &str) {
        std::fs::write(d.join(name), b"x").unwrap();
    }

    #[test]
    fn expand_globs_and_oa_sets() {
        let t = dir();
        let d = t.path();
        for n in [
            "web.xml",
            "web.gnmap",
            "web.nmap",
            "b2.xml",
            "b10.xml",
            ".hid.xml",
        ] {
            touch(d, n);
        }
        std::fs::create_dir(d.join("sub.xml")).unwrap();
        // One file.
        let s = expand(&d.join("b2.xml")).unwrap();
        assert!(s.is_single());
        // -oA basename: xml + gnmap, nmap skipped with a note.
        let s = expand(&d.join("web")).unwrap();
        let names: Vec<_> = s.files.iter().map(|p| p.file_name().unwrap()).collect();
        assert_eq!(names, ["web.xml", "web.gnmap"]);
        assert_eq!(s.skipped.len(), 1);
        assert_eq!(s.skipped[0].name, "web.nmap");
        // A glob: regular, visible files, natural order; dirs left out.
        let s = expand(&d.join("*.xml")).unwrap();
        let names: Vec<_> = s.files.iter().map(|p| p.file_name().unwrap()).collect();
        assert_eq!(names, ["b2.xml", "b10.xml", "web.xml"]);
        let s = expand(&d.join(".*.xml")).unwrap();
        assert_eq!(s.files.len(), 1, "hidden only when asked for");
        // A glob takes .nmap files as skipped notes.
        let s = expand(&d.join("web.*")).unwrap();
        assert_eq!((s.files.len(), s.skipped.len()), (2, 1));
        assert!(matches!(
            expand(&d.join("*.json")),
            Err(AssetsError::NoMatch(_))
        ));
        assert!(matches!(
            expand(&d.join("nope")),
            Err(AssetsError::NotFound(_))
        ));
        assert!(matches!(
            expand(&d.join("*").join("x.xml")),
            Err(AssetsError::BadPattern(_))
        ));
        // Only normal output: imported alone, to be refused with advice.
        touch(d, "lone.nmap");
        let s = expand(&d.join("lone")).unwrap();
        assert!(s.is_single());
        // Too many.
        for i in 0..=MAX_BATCH_FILES {
            touch(d, &format!("m{i}.gnmap"));
        }
        assert!(matches!(
            expand(&d.join("m*.gnmap")),
            Err(AssetsError::TooManyFiles { .. })
        ));
    }

    #[test]
    fn completion_extends_and_marks_directories() {
        let t = dir();
        let d = t.path();
        for n in ["scan1.xml", "scan2.xml", "other.json", ".hidden"] {
            touch(d, n);
        }
        std::fs::create_dir(d.join("scans")).unwrap();
        let base = d.to_string_lossy().into_owned();
        let c = |typed: &str| complete(typed, Path::new(typed));
        let r = c(&format!("{base}/o"));
        assert_eq!(r.text, format!("{base}/other.json"));
        let r = c(&format!("{base}/sc"));
        assert_eq!(r.text, format!("{base}/scan"));
        assert_eq!(r.matches, ["scan1.xml", "scan2.xml", "scans/"]);
        let r = c(&format!("{base}/scans"));
        assert_eq!(r.text, format!("{base}/scans/"));
        let r = c(&format!("{base}/"));
        assert!(!r.matches.contains(&".hidden".to_owned()));
        let r = c(&format!("{base}/."));
        assert_eq!(r.matches, [".hidden"]);
        let r = c(&format!("{base}/zz"));
        assert_eq!(
            (r.text.as_str(), r.matches.len()),
            (&*format!("{base}/zz"), 0)
        );
        // The typed `~` is kept; only the expanded path is listed.
        let r = complete("~/o", &d.join("o"));
        assert_eq!(r.text, "~/other.json");
        assert_eq!(complete("~", Path::new("/")).text, "~/");
        assert_eq!(complete("", Path::new("")).text, "");
        // A missing directory completes nothing.
        let r = c(&format!("{base}/nope/x"));
        assert!(r.matches.is_empty());
    }
}
