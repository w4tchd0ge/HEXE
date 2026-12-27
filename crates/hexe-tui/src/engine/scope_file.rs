//! The project's scope file (G1/B6) and scope import/export.
//!
//! `<data>/projects/default/scope.toml` holds the rules as
//! [`Scope::to_toml`] writes them. It is written owner-only (0600 on unix)
//! through a temporary file and a rename, so a crash never leaves half a
//! scope; it is read at startup. A file that cannot be read as a scope is
//! moved aside to `scope.toml.bad` (never overwritten by the next save)
//! and hexe starts with no rules.
//!
//! Import reads TOML or scope-export JSON (`.json`, or text starting
//! with `{`), at most [`MAX_SCOPE_FILE`] bytes. Export writes the same two
//! formats, owner-only, and never replaces an existing file.
//!
//! Everything here blocks: callers run it on the blocking pool.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use hexe_core::scope::Scope;

/// Largest scope file read (bytes).
pub const MAX_SCOPE_FILE: u64 = 1024 * 1024;

/// Header written above the rules.
const HEADER: &str = "# hexe target scope (Target › Scope). Written by hexe:\n\
                      # edits made while hexe runs are overwritten.\n\n";

/// Why an import or export failed, typed so the UI can word it
/// (`target.md` §6.3, T7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileError {
    /// No such file (import), or no such folder (export).
    NotFound,
    /// The OS refused access.
    Denied,
    /// Larger than [`MAX_SCOPE_FILE`].
    TooLarge,
    /// A directory or device, not a regular file.
    NotAFile,
    /// The export target exists (export never replaces a file).
    Exists,
    /// The text is not a scope: the parser's message.
    NotAScope(String),
    /// Another I/O error: its message.
    Io(String),
}

impl std::fmt::Display for FileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => f.write_str("no such file or directory"),
            Self::Denied => f.write_str("permission denied"),
            Self::TooLarge => write!(f, "larger than {} KiB", MAX_SCOPE_FILE / 1024),
            Self::NotAFile => f.write_str("not a regular file"),
            Self::Exists => f.write_str("already exists · choose another name"),
            Self::NotAScope(e) | Self::Io(e) => f.write_str(e),
        }
    }
}

impl From<io::Error> for FileError {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::NotFound => Self::NotFound,
            io::ErrorKind::PermissionDenied => Self::Denied,
            io::ErrorKind::AlreadyExists => Self::Exists,
            _ => Self::Io(e.to_string()),
        }
    }
}

/// A scope file format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// hexe's TOML (`[[include]]` / `[[exclude]]`).
    Toml,
    /// Proxy scope-export JSON (`target.scope`).
    Json,
}

impl Format {
    /// The format a path's extension names: `.json` is scope-export JSON,
    /// anything else TOML.
    pub fn of_path(path: &Path) -> Self {
        match path.extension().and_then(|e| e.to_str()) {
            Some(e) if e.eq_ignore_ascii_case("json") => Self::Json,
            _ => Self::Toml,
        }
    }
}

/// `~` and `~/…` become the home directory; anything else is kept.
pub fn expand_home(raw: &str) -> PathBuf {
    let home = || directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf());
    if raw == "~" {
        if let Some(h) = home() {
            return h;
        }
    } else if let Some(rest) = raw.strip_prefix("~/") {
        if let Some(h) = home() {
            return h.join(rest);
        }
    }
    PathBuf::from(raw)
}

/// Reads at most [`MAX_SCOPE_FILE`] bytes of a regular file as UTF-8.
fn read_bounded(path: &Path) -> Result<String, FileError> {
    let meta = fs::metadata(path)?;
    if !meta.is_file() {
        return Err(FileError::NotAFile);
    }
    if meta.len() > MAX_SCOPE_FILE {
        return Err(FileError::TooLarge);
    }
    let mut text = String::new();
    fs::File::open(path)?
        .take(MAX_SCOPE_FILE + 1)
        .read_to_string(&mut text)
        .map_err(|e| match e.kind() {
            io::ErrorKind::InvalidData => FileError::NotAScope("not UTF-8 text".to_owned()),
            _ => e.into(),
        })?;
    if text.len() as u64 > MAX_SCOPE_FILE {
        return Err(FileError::TooLarge);
    }
    Ok(text)
}

/// The project scope at `path`: `Ok(None)` when there is none yet.
pub fn load(path: &Path) -> Result<Option<Scope>, String> {
    match fs::metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
        Ok(_) => {}
    }
    let text = read_bounded(path).map_err(|e| e.to_string())?;
    Scope::from_toml(&text).map(Some).map_err(|e| e.to_string())
}

/// Moves an unreadable scope file aside (`scope.toml.bad`); returns the
/// new name. An older `.bad` file is kept: the next free `.bad.N` is used.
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

/// Opens `path` for writing, owner-only on unix.
fn open_private(path: &Path, create_new: bool) -> io::Result<fs::File> {
    let mut o = fs::OpenOptions::new();
    o.write(true);
    if create_new {
        o.create_new(true);
    } else {
        o.create(true).truncate(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)
}

/// Writes `scope` to the project file at `path` (temp file, fsync,
/// rename; owner-only).
pub fn save(path: &Path, scope: &Scope) -> Result<(), String> {
    let text = scope.to_toml().map_err(|e| e.to_string())?;
    // A file [`load`] would refuse is not written (CRASHFILES-7).
    if (HEADER.len() + text.len()) as u64 > MAX_SCOPE_FILE {
        return Err(format!("the scope is {}", FileError::TooLarge));
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".tmp-{}", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let write = || -> io::Result<()> {
        // A leftover (or planted) temp file, symlink or not, is removed
        // first: `create_new` never writes through an existing path.
        match fs::remove_file(&tmp) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let mut f = open_private(&tmp, true)?;
        f.write_all(HEADER.as_bytes())?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        drop(f);
        // A symlinked scope.toml is replaced by a regular file, never
        // written through.
        fs::rename(&tmp, path)?;
        sync_dir(path);
        Ok(())
    };
    write().map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

/// Makes a rename in `path`'s directory durable (best effort; unix only).
fn sync_dir(path: &Path) {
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

/// Reads a scope to import from `path` (TOML or scope-export JSON, see the module
/// docs).
pub fn import(path: &Path) -> Result<Scope, FileError> {
    let text = read_bounded(path)?;
    let json = Format::of_path(path) == Format::Json || text.trim_start().starts_with('{');
    let parsed = if json {
        Scope::from_json(&text)
    } else {
        Scope::from_toml(&text)
    };
    parsed.map_err(|e| FileError::NotAScope(e.to_string()))
}

/// Writes `scope` to a new file at `path` in the format its extension
/// names; refuses to replace an existing file.
pub fn export(path: &Path, scope: &Scope) -> Result<Format, FileError> {
    let format = Format::of_path(path);
    let text = match format {
        Format::Toml => scope.to_toml().map_err(|e| FileError::Io(e.to_string()))?,
        Format::Json => scope.to_json(),
    };
    let mut f = open_private(path, true)?;
    f.write_all(text.as_bytes()).and_then(|()| f.sync_all())?;
    Ok(format)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use hexe_core::scope::ScopeRule;

    fn sample() -> Scope {
        Scope::new()
            .include(
                ScopeRule::host("*.shop.test")
                    .unwrap()
                    .with_path("/api")
                    .unwrap(),
            )
            .include(
                ScopeRule::host("10.0.0.0/8")
                    .unwrap()
                    .with_ports("443")
                    .unwrap(),
            )
            .exclude(ScopeRule::default().with_path("/logout").unwrap())
    }

    #[test]
    fn save_load_round_trip_is_private_and_atomic() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scope.toml");
        assert_eq!(load(&path), Ok(None));
        save(&path, &sample()).unwrap();
        assert_eq!(load(&path), Ok(Some(sample())));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // Saving again replaces it; no temp file is left.
        save(&path, &Scope::new()).unwrap();
        assert_eq!(load(&path), Ok(Some(Scope::new())));
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["scope.toml"]);
    }

    #[test]
    fn a_broken_file_is_refused_and_moved_aside() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scope.toml");
        fs::write(&path, "[[include]]\nhost = \"a b c\"\n").unwrap();
        assert!(load(&path).is_err());
        let bad = quarantine(&path).unwrap();
        assert!(bad.ends_with("scope.toml.bad"));
        assert_eq!(load(&path), Ok(None));
        // Too large.
        fs::write(&path, vec![b'#'; MAX_SCOPE_FILE as usize + 1]).unwrap();
        assert!(load(&path).unwrap_err().contains("larger than"));
        // A directory is not a scope file.
        assert!(import(dir.path()).is_err());
    }

    #[test]
    fn export_import_round_trip_in_both_formats() {
        let dir = tempfile::tempdir().unwrap();
        let toml = dir.path().join("out.toml");
        let json = dir.path().join("out.JSON");
        assert_eq!(export(&toml, &sample()), Ok(Format::Toml));
        assert_eq!(export(&json, &sample()), Ok(Format::Json));
        assert_eq!(import(&toml).unwrap(), sample());
        // Scope-export JSON keeps the meaning, not the exact rules (regexes).
        let back = import(&json).unwrap();
        assert_eq!(back.include.len(), 2);
        assert_eq!(back.exclude.len(), 1);
        assert!(back.url_in_scope("https://a.shop.test/api/x"));
        assert!(!back.url_in_scope("https://a.shop.test/logout"));
        // Never replaces a file.
        assert_eq!(export(&toml, &Scope::new()), Err(FileError::Exists));
        assert_eq!(import(&toml).unwrap(), sample());
        // JSON content is recognised whatever the name.
        let odd = dir.path().join("scope.txt");
        fs::write(&odd, fs::read(&json).unwrap()).unwrap();
        assert_eq!(import(&odd).unwrap(), back);
        assert_eq!(
            import(&dir.path().join("missing.toml")),
            Err(FileError::NotFound)
        );
        assert_eq!(import(dir.path()), Err(FileError::NotAFile));
    }

    #[test]
    fn home_is_expanded() {
        let p = expand_home("~/x.toml");
        assert!(p.ends_with("x.toml"));
        assert!(!p.starts_with("~") || directories::BaseDirs::new().is_none());
        assert_eq!(expand_home("rel/x"), PathBuf::from("rel/x"));
        assert_eq!(expand_home("~user/x"), PathBuf::from("~user/x"));
    }

    /// QA G1: a symlinked scope.toml is read through, but saving replaces
    /// the link with a private file and never writes through it; a planted
    /// temp-file symlink is not followed either.
    #[cfg(unix)]
    #[test]
    fn saves_never_write_through_symlinks() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("victim.txt");
        fs::write(&victim, "precious").unwrap();
        // A planted temp file pointing elsewhere.
        let path = dir.path().join("scope.toml");
        let tmp = dir
            .path()
            .join(format!("scope.toml.tmp-{}", std::process::id()));
        symlink(&victim, &tmp).unwrap();
        save(&path, &sample()).unwrap();
        assert_eq!(fs::read_to_string(&victim).unwrap(), "precious");
        assert_eq!(load(&path), Ok(Some(sample())));
        // scope.toml itself a symlink to another scope file.
        let other = dir.path().join("shared.toml");
        save(&other, &Scope::new()).unwrap();
        fs::remove_file(&path).unwrap();
        symlink(&other, &path).unwrap();
        assert_eq!(load(&path), Ok(Some(Scope::new())), "read through");
        save(&path, &sample()).unwrap();
        assert!(!fs::symlink_metadata(&path).unwrap().is_symlink());
        assert_eq!(load(&other), Ok(Some(Scope::new())), "target untouched");
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        // Export does not follow a (dangling) symlink either.
        let out = dir.path().join("out.toml");
        symlink(dir.path().join("nowhere"), &out).unwrap();
        assert!(export(&out, &sample()).is_err());
        assert!(!dir.path().join("nowhere").exists());
        // A symlink to something that is not a file is refused on load.
        let fifo_like = dir.path().join("dir.toml");
        symlink(dir.path(), &fifo_like).unwrap();
        assert!(load(&fifo_like).is_err());
    }

    /// QA G1: a second broken file does not destroy the first `.bad`.
    #[test]
    fn quarantine_keeps_older_bad_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scope.toml");
        fs::write(&path, "one").unwrap();
        let first = quarantine(&path).unwrap();
        fs::write(&path, "two").unwrap();
        let second = quarantine(&path).unwrap();
        assert_ne!(first, second);
        assert!(second.ends_with("scope.toml.bad.1"));
        assert_eq!(fs::read_to_string(first).unwrap(), "one");
        assert_eq!(fs::read_to_string(second).unwrap(), "two");
    }

    /// QA G1: hostile import files stay bounded and never panic.
    #[test]
    fn hostile_imports_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.toml");
        for text in [
            "[[include]]\nhost = \"re:(\"\n",
            "[[include]]\nhost = \"re:a{100000}\"\n",
            "[[include]]\npath = \"re:\\\\w{5000}\"\n",
            "[[include]]\nport = \"0-99999\"\n",
            "[[include]]\nhost = \"10.0.0.0/33\"\n",
            "[[include]]\nnope = 1\n",
            "include = 5\n",
        ] {
            fs::write(&p, text).unwrap();
            assert!(import(&p).is_err(), "{text}");
        }
        let j = dir.path().join("x.json");
        for text in [
            "{",
            "[]",
            "{\"target\":{\"scope\":{\"include\":[{\"enabled\":true,\"host\":\"(\"}]}}}",
            &format!("{}1{}", "[".repeat(10_000), "]".repeat(10_000)),
        ] {
            fs::write(&j, text).unwrap();
            assert!(import(&j).is_err(), "{}", &text[..text.len().min(40)]);
        }
    }
}
