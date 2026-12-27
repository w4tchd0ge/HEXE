//! `<data>/recent-projects.toml`: the projects opened lately, newest first.
//!
//! ```toml
//! last = "/home/me/.local/share/hexe/projects/acme"
//!
//! [[project]]
//! path = "/home/me/.local/share/hexe/projects/acme"
//! name = "acme"
//! opened = 1793438400   # unix seconds
//! ```
//!
//! Small state, not configuration: written atomically and owner-only,
//! read bounded; an unreadable file is treated as empty (and replaced on
//! the next write). Paths that are not UTF-8 are not remembered (they can
//! still be opened with `--project`).

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::fsutil;

/// The state file's name inside the data directory.
pub const RECENT_FILE: &str = "recent-projects.toml";
/// Most projects remembered.
pub const MAX_RECENT: usize = 10;
/// Largest state file read (bytes).
const MAX_RECENT_FILE: u64 = 64 * 1024;

/// One remembered project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentProject {
    /// Its directory (absolute).
    pub path: PathBuf,
    /// Its name when last opened.
    #[serde(default)]
    pub name: String,
    /// When it was last opened (unix seconds).
    #[serde(default)]
    pub opened: u64,
}

/// The remembered projects.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecentProjects {
    /// The project opened last (the default for the next start).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<PathBuf>,
    /// Newest first, at most [`MAX_RECENT`], no duplicates.
    #[serde(default, rename = "project")]
    pub projects: Vec<RecentProject>,
}

impl RecentProjects {
    /// Reads the state file in `data_dir`: empty when missing; `Err` (with
    /// the reason, to log) when unreadable, which callers treat as empty.
    pub fn load(data_dir: &Path) -> Result<Self, String> {
        let path = data_dir.join(RECENT_FILE);
        let bytes = match fsutil::read_bounded(&path, MAX_RECENT_FILE) {
            Ok(b) => b,
            Err(fsutil::ReadError::NotFound) => return Ok(Self::default()),
            Err(fsutil::ReadError::TooLarge(n)) => return Err(format!("{n} bytes, too large")),
            Err(fsutil::ReadError::NotAFile) => return Err("not a regular file".into()),
            Err(fsutil::ReadError::Io(e)) => return Err(e.to_string()),
        };
        let text = String::from_utf8(bytes).map_err(|_| "not UTF-8".to_owned())?;
        let mut me: Self = toml::from_str(&text).map_err(|e| e.to_string())?;
        me.normalise();
        Ok(me)
    }

    /// Writes the state file into `data_dir` (atomic, 0600).
    pub fn save(&self, data_dir: &Path) -> Result<(), String> {
        let text = toml::to_string(self).map_err(|e| e.to_string())?;
        let text = format!("# Projects hexe opened lately. Written by hexe.\n\n{text}");
        let path = data_dir.join(RECENT_FILE);
        fsutil::write_bounded(&path, text.as_bytes(), MAX_RECENT_FILE).map_err(|e| e.to_string())
    }

    /// Records that `path` (named `name`) was opened now: it moves to the
    /// front and becomes [`Self::last`].
    pub fn touch(&mut self, path: &Path, name: &str) {
        if path.to_str().is_none() {
            return;
        }
        let opened = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        self.projects.retain(|p| p.path != path);
        self.projects.insert(
            0,
            RecentProject {
                path: path.to_path_buf(),
                name: name.to_owned(),
                opened,
            },
        );
        self.last = Some(path.to_path_buf());
        self.normalise();
    }

    /// Points every remembered path under `old` at the same place under
    /// `new` (used when a data directory is moved). True if anything
    /// changed.
    pub fn rebase(&mut self, old: &Path, new: &Path) -> bool {
        let moved = |p: &Path| p.strip_prefix(old).ok().map(|rest| new.join(rest));
        let mut changed = false;
        for p in &mut self.projects {
            if let Some(n) = moved(&p.path) {
                p.path = n;
                changed = true;
            }
        }
        if let Some(n) = self.last.as_deref().and_then(moved) {
            self.last = Some(n);
            changed = true;
        }
        self.normalise();
        changed
    }

    /// Drops duplicates, relative paths and the overflow.
    fn normalise(&mut self) {
        let mut seen = std::collections::HashSet::new();
        self.projects
            .retain(|p| p.path.is_absolute() && seen.insert(p.path.clone()));
        self.projects.truncate(MAX_RECENT);
        if self.last.as_ref().is_some_and(|l| !l.is_absolute()) {
            self.last = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touch_moves_to_front_dedups_and_caps() {
        let mut r = RecentProjects::default();
        for i in 0..15 {
            r.touch(Path::new(&format!("/p/{i}")), &format!("p{i}"));
        }
        r.touch(Path::new("/p/3"), "three");
        assert_eq!(r.projects.len(), MAX_RECENT);
        assert_eq!(r.projects[0].path, Path::new("/p/3"));
        assert_eq!(r.projects[0].name, "three");
        assert_eq!(r.last.as_deref(), Some(Path::new("/p/3")));
        assert_eq!(
            r.projects
                .iter()
                .filter(|p| p.path == Path::new("/p/3"))
                .count(),
            1
        );
    }

    #[test]
    fn rebase_moves_only_paths_under_the_old_dir() {
        let mut r = RecentProjects::default();
        r.touch(Path::new("/elsewhere/b"), "b");
        r.touch(Path::new("/s/old/projects/a"), "a");
        assert!(r.rebase(Path::new("/s/old"), Path::new("/s/new")));
        assert_eq!(r.last.as_deref(), Some(Path::new("/s/new/projects/a")));
        assert_eq!(r.projects[0].path, Path::new("/s/new/projects/a"));
        assert_eq!(r.projects[1].path, Path::new("/elsewhere/b"));
        // A sibling that merely shares the prefix text is not under it.
        let mut r = RecentProjects::default();
        r.touch(Path::new("/s/old2/x"), "x");
        assert!(!r.rebase(Path::new("/s/old"), Path::new("/s/new")));
        assert_eq!(r.projects[0].path, Path::new("/s/old2/x"));
    }

    #[test]
    fn round_trip_and_garbage() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        assert_eq!(RecentProjects::load(dir.path())?, RecentProjects::default());
        let mut r = RecentProjects::default();
        r.touch(Path::new("/x/a"), "a");
        r.save(dir.path())?;
        assert_eq!(RecentProjects::load(dir.path())?, r);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join(RECENT_FILE))?
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::write(dir.path().join(RECENT_FILE), "last = [")?;
        assert!(RecentProjects::load(dir.path()).is_err());
        // Relative entries are dropped on load.
        std::fs::write(
            dir.path().join(RECENT_FILE),
            "last = \"rel\"\n[[project]]\npath = \"rel\"\n",
        )?;
        assert_eq!(RecentProjects::load(dir.path())?, RecentProjects::default());
        Ok(())
    }
}
