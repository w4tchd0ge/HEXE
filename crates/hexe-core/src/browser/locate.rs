//! Which Chromium the managed browser runs (note §9): one already installed
//! on the machine — HEXE neither bundles nor downloads a browser.
//!
//! - **Order:** `[browser] binary` if set (a name on `PATH` or an absolute
//!   path), else [`BROWSER_NAMES`] on `PATH`: open-source builds first (they
//!   have the least vendor surface), branded builds after.
//! - **Launcher scripts.** Distributions often install a shell script on
//!   `PATH` that sources configuration and adds flags of its own (Debian's
//!   `/usr/bin/chromium` reads `/etc/chromium.d/*`, which loads extensions
//!   and turns remote extensions on). The confirm dialog shows the exact
//!   argv, so a script whose real binary is at a known location is
//!   bypassed: the binary itself is started ([`Found::via_launcher`] names
//!   the script).
//! - **Snap / Flatpak:** a resolved path under `/snap/`, `/var/lib/snapd/`
//!   or a Flatpak export, or a launcher script that hands over to one, is
//!   unavailable: their confinement cannot use a profile in the project
//!   directory. `[browser] binary` set to such a path is still refused (the
//!   profile would not be the one HEXE seeded).
//! - **Branded builds** (Chrome, Edge, Brave) are supported with a warning.
//! - **Display:** on Linux, `DISPLAY` or `WAYLAND_DISPLAY` must be set.
//! - **Root:** Chromium refuses its sandbox as root, and HEXE never passes
//!   `--no-sandbox`, so running as root is unavailable with the reason.
//!
//! Everything here blocks briefly (`stat`, a ≤64 KiB read): run it off the
//! UI thread. [`version`] is async with a 2 s cap.

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Browser names searched on `PATH` when `[browser] binary` is empty, in
/// order: open-source builds first.
pub const BROWSER_NAMES: [&str; 8] = [
    "chromium",
    "chromium-browser",
    "ungoogled-chromium",
    "brave-browser",
    "google-chrome",
    "google-chrome-stable",
    "chrome",
    "microsoft-edge",
];

/// Real binaries behind the launcher scripts distributions install, by
/// location. A script on `PATH` whose text names one of these directories
/// is replaced by the binary (see the module docs).
pub const KNOWN_BINARIES: [&str; 8] = [
    "/usr/lib/chromium/chromium",
    "/usr/lib/chromium-browser/chromium-browser",
    "/usr/lib64/chromium-browser/chromium-browser",
    "/usr/lib/chromium-browser/chromium",
    "/opt/google/chrome/chrome",
    "/opt/brave.com/brave/brave",
    "/opt/microsoft/msedge/msedge",
    "/usr/lib/ungoogled-chromium/chrome",
];

/// The lowest major version the egress tests ran against (Chromium 156,
/// 2026-11-18): older builds are refused, flag and preference names drift.
pub const MIN_TESTED_MAJOR: u32 = 156;
/// The highest major version the egress tests ran against: newer builds
/// run with a `newer than tested` note.
pub const MAX_TESTED_MAJOR: u32 = 156;

/// Most bytes of a launcher script read to find its real binary.
const MAX_SCRIPT: u64 = 64 * 1024;

/// Open-source or branded build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Build {
    /// Chromium (or an open-source rebuild of it).
    OpenSource,
    /// A vendor build with more background services; the name.
    Branded(&'static str),
}

/// The browser that will be started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The executable started (a real binary, never a known launcher).
    pub path: PathBuf,
    /// The launcher script on `PATH` that was bypassed, if any.
    pub via_launcher: Option<PathBuf>,
    /// Open-source or branded.
    pub build: Build,
}

/// Why no browser can be used, with what the user can do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unavailable {
    /// Nothing found.
    NotFound {
        /// What was looked for (`[browser] binary`, or the names).
        looked_for: String,
    },
    /// `[browser] binary` names a path that cannot be used (QA-1972).
    BadBinary {
        /// The configured path, as written.
        path: String,
        /// `does not exist`, `is not an executable file`, `is not an
        /// absolute path`.
        why: &'static str,
    },
    /// A Snap or Flatpak build: its confinement cannot use HEXE's profile.
    Confined {
        /// The path found.
        path: PathBuf,
        /// `Snap` or `Flatpak`.
        kind: &'static str,
    },
    /// No graphical display (`DISPLAY` and `WAYLAND_DISPLAY` unset).
    NoDisplay,
    /// HEXE runs as root; Chromium's sandbox refuses it and HEXE never
    /// disables the sandbox.
    Root,
    /// Older than [`MIN_TESTED_MAJOR`].
    TooOld {
        /// The version found.
        major: u32,
    },
    /// `--version` gave nothing usable.
    NoVersion {
        /// The binary.
        path: PathBuf,
    },
}

impl Unavailable {
    /// One line: what is wrong and what to do.
    pub fn reason(&self) -> String {
        match self {
            // The fix leads (UX: the strip is cut at 80 columns); the UI
            // fills `{browser.launch}` with the action's live key.
            Unavailable::NotFound { looked_for } => format!(
                "No Chromium found · install your distribution's chromium package · then \
                 {{browser.launch}} · looked for {looked_for} on PATH, or set [browser] binary"
            ),
            Unavailable::BadBinary { path, why } => format!(
                "[browser] binary {path} {why} · set it to a Chromium binary, or leave it empty \
                 to look for chromium on PATH"
            ),
            Unavailable::Confined { path, kind } => format!(
                "{kind} build {} cannot use a profile outside its sandbox · install a \
                 non-{kind} Chromium (a distribution package), or set [browser] binary",
                path.display()
            ),
            Unavailable::NoDisplay => {
                "No display (DISPLAY and WAYLAND_DISPLAY unset) · run HEXE in a graphical session"
                    .to_owned()
            }
            Unavailable::Root => "HEXE runs as root · Chromium refuses its sandbox as root and \
                                  HEXE never disables it · run HEXE as a normal user"
                .to_owned(),
            Unavailable::TooOld { major } => format!(
                "Chromium {major} is too old (tested from {MIN_TESTED_MAJOR}) · update the browser"
            ),
            Unavailable::NoVersion { path } => format!(
                "{} did not report a version · is it a Chromium?",
                path.display()
            ),
        }
    }
}

/// What the environment says, so tests can pass their own.
#[derive(Debug, Clone, Default)]
pub struct Env {
    /// `PATH`.
    pub path: Option<OsString>,
    /// `DISPLAY` or `WAYLAND_DISPLAY` is set and not empty.
    pub has_display: bool,
    /// Effective uid 0.
    pub is_root: bool,
    /// `$HOME` (for the per-user Flatpak export directory).
    pub home: Option<PathBuf>,
}

impl Env {
    /// The current process's environment.
    pub fn current() -> Self {
        let set = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
        Self {
            path: std::env::var_os("PATH"),
            has_display: set("DISPLAY") || set("WAYLAND_DISPLAY"),
            is_root: is_root(),
            home: std::env::var_os("HOME").map(PathBuf::from),
        }
    }
}

#[cfg(unix)]
fn is_root() -> bool {
    rustix::process::geteuid().is_root()
}

#[cfg(not(unix))]
fn is_root() -> bool {
    false
}

/// `name` on `path` (a `PATH`-style list): the first executable file.
pub fn search_path(name: &OsStr, path: Option<&OsStr>) -> Option<PathBuf> {
    let path = path?;
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|p| is_executable(p))
}

/// True if `p` is an executable regular file.
#[cfg(unix)]
pub fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// True if `p` is an executable regular file.
#[cfg(not(unix))]
pub fn is_executable(p: &Path) -> bool {
    p.is_file()
}

/// Finds the browser for `binary` (`[browser] binary`) in `env` (see the
/// module docs for the order and the refusals). The display and root
/// checks come first: without them no binary can be used.
pub fn locate(binary: &str, env: &Env) -> Result<Found, Unavailable> {
    if env.is_root {
        return Err(Unavailable::Root);
    }
    if cfg!(target_os = "linux") && !env.has_display {
        return Err(Unavailable::NoDisplay);
    }
    find(binary, env)
}

/// [`locate`] without the display and root checks (tests drive a headless
/// browser).
pub fn find(binary: &str, env: &Env) -> Result<Found, Unavailable> {
    let binary = binary.trim();
    let path = env.path.as_deref();
    let candidate = if binary.is_empty() {
        BROWSER_NAMES
            .iter()
            .find_map(|n| search_path(OsStr::new(n), path))
            .ok_or_else(|| Unavailable::NotFound {
                looked_for: BROWSER_NAMES.join(", "),
            })?
    } else if binary.contains('/') {
        let p = PathBuf::from(binary);
        let why = if !p.is_absolute() {
            Some("is not an absolute path")
        } else if !p.exists() {
            Some("does not exist")
        } else if !is_executable(&p) {
            Some("is not an executable file")
        } else {
            None
        };
        if let Some(why) = why {
            return Err(Unavailable::BadBinary {
                path: binary.to_owned(),
                why,
            });
        }
        p
    } else {
        search_path(OsStr::new(binary), path).ok_or_else(|| Unavailable::NotFound {
            looked_for: binary.to_owned(),
        })?
    };
    resolve(candidate, env)
}

/// Follows a candidate to the binary that is started, refusing confined
/// builds.
fn resolve(candidate: PathBuf, env: &Env) -> Result<Found, Unavailable> {
    let real = std::fs::canonicalize(&candidate).unwrap_or_else(|_| candidate.clone());
    if let Some(kind) = confinement(&real, env) {
        return Err(Unavailable::Confined {
            path: candidate,
            kind,
        });
    }
    let (path, via_launcher) = match script_text(&real) {
        Some(text) => {
            if text.contains("/snap/bin/") || text.contains("snap run") {
                return Err(Unavailable::Confined {
                    path: candidate,
                    kind: "Snap",
                });
            }
            if text.contains("flatpak run") {
                return Err(Unavailable::Confined {
                    path: candidate,
                    kind: "Flatpak",
                });
            }
            match known_binary_for(&text) {
                Some(bin) => (bin, Some(candidate.clone())),
                None => (candidate.clone(), None),
            }
        }
        None => (candidate.clone(), None),
    };
    let build = build_of(&path, &candidate);
    Ok(Found {
        path,
        via_launcher,
        build,
    })
}

/// `Snap`/`Flatpak` if `real` sits where those install.
fn confinement(real: &Path, env: &Env) -> Option<&'static str> {
    if real.starts_with("/snap/") || real.starts_with("/var/lib/snapd/") {
        return Some("Snap");
    }
    let user_flatpak = env.home.as_ref().map(|h| h.join(".local/share/flatpak"));
    if real.starts_with("/var/lib/flatpak/")
        || user_flatpak.is_some_and(|u| real.starts_with(u))
        || real.starts_with("/app/")
    {
        return Some("Flatpak");
    }
    None
}

/// The text of `p` if it is a script (`#!`), at most [`MAX_SCRIPT`] bytes.
fn script_text(p: &Path) -> Option<String> {
    let mut f = std::fs::File::open(p).ok()?;
    let mut buf = Vec::new();
    f.by_ref().take(MAX_SCRIPT).read_to_end(&mut buf).ok()?;
    buf.starts_with(b"#!")
        .then(|| String::from_utf8_lossy(&buf).into_owned())
}

/// The real binary a launcher script starts: a [`KNOWN_BINARIES`] entry
/// whose directory the script names, that exists and is not a script.
fn known_binary_for(script: &str) -> Option<PathBuf> {
    KNOWN_BINARIES.iter().find_map(|bin| {
        let p = Path::new(bin);
        let dir = p.parent()?.to_string_lossy().into_owned();
        let named = script.contains(bin) || script.contains(&dir) || names_libdir(script, p);
        (named && is_executable(p) && script_text(p).is_none()).then(|| p.to_path_buf())
    })
}

/// Debian's script spells the path as `LIBDIR=/usr/lib/$APPNAME` with
/// `APPNAME=chromium`: true when both halves appear.
fn names_libdir(script: &str, bin: &Path) -> bool {
    let (Some(dir), Some(name)) = (bin.parent(), bin.file_name()) else {
        return false;
    };
    let (Some(parent), Some(leaf)) = (dir.parent(), dir.file_name()) else {
        return false;
    };
    let name = name.to_string_lossy();
    let leaf = leaf.to_string_lossy();
    leaf == name
        && script.contains(&format!("LIBDIR={}/$APPNAME", parent.display()))
        && script.contains(&format!("APPNAME={name}"))
}

/// Branded or open source, from the started binary and what was found.
fn build_of(path: &Path, found: &Path) -> Build {
    let names = format!(
        "{} {}",
        path.to_string_lossy().to_ascii_lowercase(),
        found.to_string_lossy().to_ascii_lowercase()
    );
    if names.contains("msedge") || names.contains("microsoft-edge") {
        Build::Branded("Microsoft Edge")
    } else if names.contains("brave") {
        Build::Branded("Brave")
    } else if names.contains("google-chrome")
        || names.contains("/opt/google/chrome")
        || (!names.contains("chromium") && file_stem_is(path, "chrome"))
    {
        Build::Branded("Google Chrome")
    } else {
        Build::OpenSource
    }
}

fn file_stem_is(p: &Path, name: &str) -> bool {
    p.file_name().is_some_and(|n| n == name)
}

/// The branded-build warning line of the confirm dialog (note §9).
pub fn branded_warning(name: &str) -> String {
    format!(
        "Branded build ({name}): more background services than Chromium; HEXE refuses \
         their traffic at the proxy. Its separate updater is not covered."
    )
}

/// The major version in a `--version` line (`Chromium 156.0.8078.79 built
/// on Debian`, `Google Chrome 141.0.7390.54`).
pub fn parse_major(line: &str) -> Option<u32> {
    line.split_whitespace()
        .find(|w| w.split('.').count() >= 3 && w.bytes().next().is_some_and(|b| b.is_ascii_digit()))
        .and_then(|w| w.split('.').next())
        .and_then(|m| m.parse().ok())
}

/// How long `--version` may take.
pub const VERSION_TIMEOUT: Duration = Duration::from_secs(2);

/// Runs `<path> --version` (2 s cap, stdout ≤ 4 KiB, no stdin) and returns
/// its first line, trimmed. The child is killed on timeout.
pub async fn version(path: &Path) -> Option<String> {
    use tokio::io::AsyncReadExt;
    let mut cmd = tokio::process::Command::new(path);
    cmd.arg("--version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    for k in super::process::ENV_REMOVED {
        cmd.env_remove(k);
    }
    crate::childenv::scrub_own(&mut cmd);
    let mut child = cmd.spawn().ok()?;
    let mut out = child.stdout.take()?;
    let read = async {
        let mut buf = Vec::new();
        let _ = (&mut out).take(4096).read_to_end(&mut buf).await;
        let _ = child.wait().await;
        buf
    };
    let buf = tokio::time::timeout(VERSION_TIMEOUT, read).await.ok()?;
    let text = String::from_utf8_lossy(&buf);
    let line = text.lines().next()?.trim();
    (!line.is_empty()).then(|| line.chars().take(200).collect())
}

/// Whether `major` may be launched, with an optional note for the dialog.
pub fn check_version(major: u32) -> Result<Option<String>, Unavailable> {
    if major < MIN_TESTED_MAJOR {
        Err(Unavailable::TooOld { major })
    } else if major > MAX_TESTED_MAJOR {
        Ok(Some(format!(
            "newer than tested (Chromium {MAX_TESTED_MAJOR}); HEXE still refuses its \
             self-traffic at the proxy"
        )))
    } else {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    #[cfg(unix)]
    fn exe(dir: &Path, name: &str, body: &[u8]) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join(name);
        std::fs::write(&p, body).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    fn env_with(path: &Path) -> Env {
        Env {
            path: Some(path.as_os_str().to_owned()),
            has_display: true,
            is_root: false,
            home: None,
        }
    }

    #[cfg(unix)]
    #[test]
    fn open_source_builds_come_first() {
        let dir = tempfile::tempdir().unwrap();
        let env = env_with(dir.path());
        assert!(matches!(find("", &env), Err(Unavailable::NotFound { .. })));
        exe(dir.path(), "google-chrome", b"\x7fELF");
        let f = find("", &env).unwrap();
        assert_eq!(f.build, Build::Branded("Google Chrome"));
        let chromium = exe(dir.path(), "chromium", b"\x7fELF");
        let f = find("", &env).unwrap();
        assert_eq!(f.path, chromium);
        assert_eq!(f.build, Build::OpenSource);
        // A configured name or path wins.
        let f = find("google-chrome", &env).unwrap();
        assert!(matches!(f.build, Build::Branded(_)));
        let brave = exe(dir.path(), "brave-browser", b"\x7fELF");
        assert_eq!(
            find(&brave.to_string_lossy(), &env).unwrap().build,
            Build::Branded("Brave")
        );
        // QA-1972: a configured path that cannot be used says why.
        assert!(matches!(
            find("./chromium", &env),
            Err(Unavailable::BadBinary {
                why: "is not an absolute path",
                ..
            })
        ));
        let missing = dir.path().join("nonexistent/chromium");
        let r = find(&missing.to_string_lossy(), &env).unwrap_err();
        assert!(matches!(
            r,
            Unavailable::BadBinary {
                why: "does not exist",
                ..
            }
        ));
        assert!(!r.reason().contains("on PATH,"), "{}", r.reason());
        let plain = dir.path().join("passwd");
        std::fs::write(&plain, b"root:x:0:0").unwrap();
        let r = find(&plain.to_string_lossy(), &env).unwrap_err();
        assert!(
            r.reason().starts_with(&format!(
                "[browser] binary {} is not an executable file",
                plain.display()
            )),
            "{}",
            r.reason()
        );
        assert!(matches!(
            find("nope", &env),
            Err(Unavailable::NotFound { .. })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn snap_and_flatpak_launchers_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let env = env_with(dir.path());
        exe(
            dir.path(),
            "chromium-browser",
            b"#!/bin/sh\nexec /snap/bin/chromium \"$@\"\n",
        );
        let err = find("chromium-browser", &env).unwrap_err();
        assert!(
            matches!(err, Unavailable::Confined { kind: "Snap", .. }),
            "{err:?}"
        );
        assert!(err
            .reason()
            .contains("cannot use a profile outside its sandbox"));
        exe(
            dir.path(),
            "chromium",
            b"#!/bin/sh\nexec flatpak run org.chromium.Chromium \"$@\"\n",
        );
        let err = find("chromium", &env).unwrap_err();
        assert!(matches!(
            err,
            Unavailable::Confined {
                kind: "Flatpak",
                ..
            }
        ));
        // A resolved path under a Flatpak export of the user.
        let home = tempfile::tempdir().unwrap();
        let exports = home.path().join(".local/share/flatpak/exports/bin");
        std::fs::create_dir_all(&exports).unwrap();
        let fp = exe(&exports, "org.chromium.Chromium", b"\x7fELF");
        let env = Env {
            home: Some(home.path().to_path_buf()),
            ..env_with(dir.path())
        };
        assert!(matches!(
            find(&fp.to_string_lossy(), &env),
            Err(Unavailable::Confined {
                kind: "Flatpak",
                ..
            })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn an_unknown_script_is_started_as_is() {
        let dir = tempfile::tempdir().unwrap();
        let env = env_with(dir.path());
        let s = exe(
            dir.path(),
            "chromium",
            b"#!/bin/sh\nexec /somewhere/else \"$@\"\n",
        );
        let f = find("", &env).unwrap();
        assert_eq!(f.path, s);
        assert_eq!(f.via_launcher, None);
    }

    #[test]
    fn debian_libdir_spelling_is_recognised() {
        let script = "APPNAME=chromium\nLIBDIR=/usr/lib/$APPNAME\nexec $LIBDIR/$APPNAME";
        assert!(names_libdir(
            script,
            Path::new("/usr/lib/chromium/chromium")
        ));
        assert!(!names_libdir(
            script,
            Path::new("/opt/google/chrome/chrome")
        ));
    }

    #[test]
    fn display_and_root_come_first() {
        let env = Env {
            is_root: true,
            has_display: true,
            ..Env::default()
        };
        assert_eq!(locate("", &env), Err(Unavailable::Root));
        assert!(Unavailable::Root.reason().contains("never disables"));
        if cfg!(target_os = "linux") {
            let env = Env::default();
            assert_eq!(locate("", &env), Err(Unavailable::NoDisplay));
        }
    }

    #[test]
    fn versions() {
        assert_eq!(
            parse_major("Chromium 156.0.8078.79 built on Debian GNU/Linux 13 (trixie)"),
            Some(156)
        );
        assert_eq!(parse_major("Google Chrome 141.0.7390.54 "), Some(141));
        assert_eq!(parse_major("Brave Browser 139.1.81.131"), Some(139));
        assert_eq!(parse_major("nothing"), None);
        assert!(matches!(
            check_version(120),
            Err(Unavailable::TooOld { major: 120 })
        ));
        assert_eq!(check_version(MIN_TESTED_MAJOR), Ok(None));
        assert!(check_version(MAX_TESTED_MAJOR + 1).unwrap().is_some());
    }

    #[test]
    fn reasons_say_what_to_do() {
        let r = Unavailable::NotFound {
            looked_for: BROWSER_NAMES.join(", "),
        }
        .reason();
        assert!(r.starts_with(
            "No Chromium found · install your distribution's chromium package · then \
             {browser.launch}"
        ));
        assert!(r.contains("looked for chromium, chromium-browser"));
        assert!(r.contains("[browser] binary"));
        assert!(Unavailable::NoDisplay.reason().contains("DISPLAY"));
    }
}
