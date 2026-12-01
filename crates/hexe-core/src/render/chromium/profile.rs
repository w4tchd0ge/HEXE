//! Browser profiles (R5, design §4.6.3): a fresh 0700 directory per
//! launch, deleted when the browser is gone, and a sweep of what crashed
//! sessions left behind.
//!
//! A profile is `<base>/hexe-chromium-<pid>-<random>`. The sweep removes
//! only directories with that prefix, owned by this user, that are not
//! symlinks and whose `<pid>` is not a running process (Linux: no
//! `/proc/<pid>`); a profile of another live hexe is left alone.
//!
//! `<base>` is the shortest of `$XDG_RUNTIME_DIR`, `/tmp` and the system
//! temp dir ([`base_dir`]): Chromium's single-instance socket is a Unix
//! socket, whose path cannot exceed ~104 bytes, so a long `$TMPDIR` used
//! verbatim makes the sandbox refuse to start (R5 QA-540). The browser's
//! own `TMPDIR` is pointed inside the profile ([`Profile::browser_tmp`]),
//! so the `org.chromium.Chromium.*` scratch dirs Chromium makes land
//! there and go when the profile is deleted (R5 QA-544), never mixing
//! with the user's own Chrome in the shared temp dir.

use std::io;
use std::path::{Path, PathBuf};

/// Profile directory name prefix.
pub const PREFIX: &str = "hexe-chromium-";

/// Longest Unix-socket path Chromium's singleton may need, bytes: macOS's
/// `sun_path` is 104 (Linux 108). The profile path plus `/SingletonSocket`
/// must fit, or the browser cannot start (R5 QA-540).
pub const MAX_SOCKET_PATH: usize = 104;

/// The profile's `Default/Preferences` (QA-511): network prediction off
/// (`2` = never), so `<link rel=preconnect|prefetch>` and speculative
/// connections are not made by the browser outside `Fetch` interception.
pub const PREFERENCES: &str = r#"{"net":{"network_prediction_options":2}}"#;

/// A launch's profile directory; removed on drop.
#[derive(Debug)]
pub struct Profile {
    dir: tempfile::TempDir,
}

impl Profile {
    /// A fresh, empty, 0700 profile in `parent`.
    pub fn create_in(parent: &Path) -> io::Result<Self> {
        let dir = tempfile::Builder::new()
            .prefix(&format!("{PREFIX}{}-", std::process::id()))
            .tempdir_in(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700))?;
        }
        // R5 QA-540: refuse before launch if Chromium's single-instance
        // socket would be too long, with a reason the user can act on
        // (rather than a cryptic `zygote_linux.cc` line after the browser
        // dies).
        let socket = dir.path().join("SingletonSocket");
        let len = socket.as_os_str().len();
        if len > MAX_SOCKET_PATH {
            return Err(io::Error::other(format!(
                "temp path too long for Chromium ({len} > {MAX_SOCKET_PATH} bytes): \
                 set TMPDIR or XDG_RUNTIME_DIR to a shorter directory"
            )));
        }
        let default = dir.path().join("Default");
        std::fs::create_dir(&default)?;
        std::fs::write(default.join("Preferences"), PREFERENCES)?;
        // The browser's TMPDIR, inside the profile (R5 QA-544).
        std::fs::create_dir(dir.path().join("tmp"))?;
        Ok(Self { dir })
    }

    /// A fresh profile in the shortest usable base directory.
    pub fn create() -> io::Result<Self> {
        Self::create_in(&base_dir())
    }

    /// Its path.
    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    /// The `TMPDIR` the browser is given: a directory inside the profile,
    /// so Chromium's scratch dirs (`org.chromium.Chromium.*`) are deleted
    /// with the profile and never left in the shared temp dir (QA-544).
    pub fn browser_tmp(&self) -> PathBuf {
        self.dir.path().join("tmp")
    }
}

/// Candidate base directories for profiles, in no particular order.
fn base_candidates() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(x) = std::env::var_os("XDG_RUNTIME_DIR") {
        if !x.is_empty() {
            v.push(PathBuf::from(x));
        }
    }
    #[cfg(unix)]
    v.push(PathBuf::from("/tmp"));
    v.push(std::env::temp_dir());
    v
}

/// The shortest existing candidate base directory (R5 QA-540): keeps the
/// profile — and Chromium's singleton socket under it — short enough even
/// when `$TMPDIR` is a long path.
pub fn base_dir() -> PathBuf {
    base_candidates()
        .into_iter()
        .filter(|p| p.is_dir())
        .min_by_key(|p| p.as_os_str().len())
        .unwrap_or_else(std::env::temp_dir)
}

/// The pid in a profile directory name, if it is one.
pub fn owner_pid(name: &str) -> Option<u32> {
    let rest = name.strip_prefix(PREFIX)?;
    let (pid, random) = rest.split_once('-')?;
    if random.is_empty() || pid.is_empty() || !pid.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    pid.parse().ok()
}

/// True if process `pid` is running (Linux: `/proc/<pid>` exists; other
/// systems: assumed running, so nothing is swept there).
fn alive(pid: u32) -> bool {
    if cfg!(target_os = "linux") {
        Path::new("/proc").join(pid.to_string()).exists()
    } else {
        true
    }
}

/// Removes stale profiles in `parent` (see the [module docs](self));
/// returns the ones removed. Blocking: run off the UI thread.
pub fn sweep_in(parent: &Path) -> Vec<PathBuf> {
    let mut removed = Vec::new();
    let Ok(entries) = std::fs::read_dir(parent) else {
        return removed;
    };
    let me = std::process::id();
    for e in entries.flatten() {
        let name = e.file_name();
        let Some(pid) = name.to_str().and_then(owner_pid) else {
            continue;
        };
        if pid == me || alive(pid) {
            continue;
        }
        let path = e.path();
        // `symlink_metadata`: a symlink named like a profile is not
        // followed (and not removed).
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_dir() || !owned_by_me(&meta) {
            continue;
        }
        match std::fs::remove_dir_all(&path) {
            Ok(()) => removed.push(path),
            Err(err) => tracing::debug!(?path, %err, "stale Chromium profile not removed"),
        }
    }
    removed
}

#[cfg(unix)]
fn owned_by_me(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    meta.uid() == rustix::process::geteuid().as_raw()
}

#[cfg(not(unix))]
fn owned_by_me(_meta: &std::fs::Metadata) -> bool {
    false
}

/// [`sweep_in`] every base a profile could have been created in (the
/// shortest base now, but also the plain temp dir, in case `$TMPDIR` or
/// `$XDG_RUNTIME_DIR` changed between runs). Chromium's scratch dirs are
/// kept inside the profile (QA-544), so sweeping profiles cleans them too.
pub fn sweep() -> Vec<PathBuf> {
    let mut bases = base_candidates();
    bases.push(std::env::temp_dir());
    bases.sort();
    bases.dedup();
    bases
        .iter()
        .filter(|b| b.is_dir())
        .flat_map(|b| sweep_in(b))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_carry_the_owner_pid() {
        assert_eq!(owner_pid("hexe-chromium-123-abc"), Some(123));
        assert_eq!(owner_pid("hexe-chromium-123-"), None);
        assert_eq!(owner_pid("hexe-chromium--abc"), None);
        assert_eq!(owner_pid("hexe-chromium-12a-abc"), None);
        assert_eq!(owner_pid("hexe-chromium-+1-abc"), None);
        assert_eq!(owner_pid("other-chromium-1-abc"), None);
    }

    #[cfg(unix)]
    #[test]
    fn profiles_are_private_and_removed_on_drop() {
        use std::os::unix::fs::PermissionsExt;
        let parent = tempfile::tempdir().unwrap();
        let p = Profile::create_in(parent.path()).unwrap();
        let path = p.path().to_owned();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(owner_pid(&name), Some(std::process::id()));
        // QA-511: network prediction (preconnect, prefetch) is off.
        assert_eq!(
            std::fs::read_to_string(path.join("Default/Preferences")).unwrap(),
            PREFERENCES
        );
        assert!(PREFERENCES.contains(r#""network_prediction_options":2"#));
        // QA-544: the browser's TMPDIR is inside the profile, so its
        // scratch dirs go when the profile is deleted.
        let tmp = p.browser_tmp();
        assert_eq!(tmp, path.join("tmp"));
        assert!(tmp.is_dir());
        std::fs::create_dir(tmp.join("org.chromium.Chromium.ABC123")).unwrap();
        std::fs::write(path.join("Local State"), b"{}").unwrap();
        drop(p);
        assert!(!path.exists());
        assert!(!tmp.exists());
    }

    /// QA-540: a profile whose singleton socket path would exceed the
    /// Unix-socket limit is refused with an actionable reason, not created.
    #[test]
    fn too_long_a_base_is_refused() {
        let parent = tempfile::tempdir().unwrap();
        // A nested directory long enough that `<it>/hexe-chromium-<pid>-…
        // /SingletonSocket` passes the limit.
        let mut deep = parent.path().to_path_buf();
        while deep.join("x").as_os_str().len() < MAX_SOCKET_PATH {
            deep.push("abcdefghij");
            std::fs::create_dir(&deep).unwrap();
        }
        let err = Profile::create_in(&deep).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("temp path too long"), "{msg}");
        assert!(msg.contains("TMPDIR"), "{msg}");
        // A short base still works.
        assert!(Profile::create_in(parent.path()).is_ok());
    }

    #[test]
    fn base_dir_is_an_existing_short_directory() {
        let base = base_dir();
        assert!(base.is_dir(), "{base:?}");
        // Never longer than the plain temp dir it could fall back to.
        assert!(base.as_os_str().len() <= std::env::temp_dir().as_os_str().len());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn sweep_removes_only_dead_owners_dirs() {
        let parent = tempfile::tempdir().unwrap();
        let mk = |name: &str| {
            let p = parent.path().join(name);
            std::fs::create_dir(&p).unwrap();
            std::fs::write(p.join("Cookies"), b"x").unwrap();
            p
        };
        // pid 0x7fff_fff0 is above any pid_max: never running.
        let dead = mk("hexe-chromium-2147483632-aaaa");
        let mine = mk(&format!("hexe-chromium-{}-bbbb", std::process::id()));
        let other = mk("not-hexe-2147483632-cccc");
        // A live process (pid 1) keeps its profile.
        let live = mk("hexe-chromium-1-dddd");
        // A symlink named like a dead profile is neither followed nor removed.
        let target = mk("target");
        let link = parent.path().join("hexe-chromium-2147483633-eeee");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let removed = sweep_in(parent.path());
        assert_eq!(removed, std::slice::from_ref(&dead));
        assert!(!dead.exists());
        for kept in [&mine, &other, &live, &target, &link] {
            assert!(std::fs::symlink_metadata(kept).is_ok(), "{kept:?}");
        }
        assert!(target.join("Cookies").exists());
    }
}
