//! Presence detection: is a tool installed, where, and which version?
//!
//! [`find_in_path`] is a small `which` (synchronous, a few `stat` calls);
//! [`detect`] wraps it in `spawn_blocking` and probes the version with a
//! timeout so the UI thread never waits on the filesystem or a subprocess.

use std::env;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};

use super::{HostOs, Tool};

/// Longest version line we keep (some tools print a banner).
const MAX_VERSION_LEN: usize = 200;

/// Whether a tool's binary is available.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Presence {
    /// Found at `path`; `version` is the first line of its version output.
    Present {
        /// Resolved executable path.
        path: PathBuf,
        /// Version line, if the probe succeeded in time.
        version: Option<String>,
    },
    /// Not on `PATH`; `hint` says how to install it.
    Missing {
        /// Install hint for the current OS.
        hint: String,
    },
}

/// Finds `binary` like `which`: a path with a separator is checked directly,
/// a bare name is searched in `PATH` (with `PATHEXT` on Windows).
pub fn find_in_path(binary: &str) -> Option<PathBuf> {
    find_in(binary, env::var_os("PATH").as_deref())
}

fn find_in(binary: &str, path_var: Option<&OsStr>) -> Option<PathBuf> {
    if binary.is_empty() {
        return None;
    }
    let as_path = Path::new(binary);
    if as_path.components().count() > 1 || as_path.is_absolute() {
        return is_executable(as_path).then(|| as_path.to_path_buf());
    }
    let path_var = path_var?;
    env::split_paths(path_var)
        .filter(|dir| !dir.as_os_str().is_empty())
        .flat_map(|dir| candidates(&dir, binary))
        .find(|p| is_executable(p))
}

#[cfg(windows)]
fn candidates(dir: &Path, binary: &str) -> Vec<PathBuf> {
    let exts = env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".to_owned());
    let mut out = vec![dir.join(binary)];
    out.extend(
        exts.split(';')
            .filter(|e| !e.is_empty())
            .map(|e| dir.join(format!("{binary}{e}"))),
    );
    out
}

#[cfg(not(windows))]
fn candidates(dir: &Path, binary: &str) -> Vec<PathBuf> {
    vec![dir.join(binary)]
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.metadata()
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// The version probe's command: no stdin, piped output, no `HEXE_*`
/// variable in its environment (QA-1746: a probe is a tool run like any
/// other).
fn probe_command(path: &Path, args: &[String]) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(path);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    crate::childenv::scrub_own(&mut cmd);
    cmd
}

/// Most bytes of one stream read for the version line.
const MAX_PROBE_BYTES: usize = 64 * 1024;

/// The first non-empty line of `from`, read no further than that (at most
/// [`MAX_PROBE_BYTES`]).
async fn first_line<R: AsyncRead + Unpin>(from: Option<R>) -> Option<String> {
    let mut from = from?;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let n = from.read(&mut chunk).await.unwrap_or(0);
        buf.extend_from_slice(chunk.get(..n).unwrap_or_default());
        let ended = n == 0 || buf.len() >= MAX_PROBE_BYTES;
        let whole = if ended {
            buf.len()
        } else {
            buf.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1)
        };
        let line = String::from_utf8_lossy(buf.get(..whole).unwrap_or_default())
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(|l| l.chars().take(MAX_VERSION_LEN).collect::<String>());
        if line.is_some() || ended {
            return line;
        }
    }
}

/// Runs `path args…` and returns the first non-empty output line, or `None`
/// on spawn failure or when none came in time. The child is killed as soon
/// as the line is there, or on timeout.
pub async fn probe_version(path: &Path, args: &[String], timeout: Duration) -> Option<String> {
    let mut child = probe_command(path, args).spawn().ok()?;
    let out = first_line(child.stdout.take());
    // Some tools (ffuf, subfinder) print their version on stderr.
    let err = first_line(child.stderr.take());
    tokio::pin!(out, err);
    let mut on_stderr = None;
    let found = tokio::time::timeout(timeout, async {
        tokio::select! {
            biased;
            line = &mut out => match line {
                Some(line) => Some(line),
                None => err.await,
            },
            line = &mut err => {
                on_stderr = line;
                out.await
            }
        }
    })
    .await
    .ok()
    .flatten();
    found.or(on_stderr)
}

/// Detects `tool` without blocking: PATH lookup on the blocking pool, then
/// a version probe bounded by `timeout`.
pub async fn detect(tool: &dyn Tool, timeout: Duration) -> Presence {
    let binary = tool.binary().to_owned();
    let found = tokio::task::spawn_blocking(move || find_in_path(&binary))
        .await
        .ok()
        .flatten();
    match found {
        Some(path) => {
            let version = probe_version(&path, &tool.version_args(), timeout).await;
            Presence::Present { path, version }
        }
        None => Presence::Missing {
            hint: tool.install_hint(HostOs::current()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_probe_scrubs_hexe_secrets() {
        let cmd = probe_command(Path::new("/bin/true"), &[]);
        assert!(crate::childenv::removes_secrets(cmd.as_std()));
    }

    #[test]
    fn surely_missing_binary_is_not_found() {
        assert_eq!(find_in_path("hexe-definitely-not-a-real-binary-7f3a"), None);
        assert_eq!(find_in_path(""), None);
        assert_eq!(find_in("sh", None), None);
    }

    #[cfg(unix)]
    #[test]
    fn finds_sh_on_a_standard_path() {
        let found = find_in("sh", Some(OsStr::new("/nonexistent::/bin:/usr/bin")));
        assert!(found.is_some_and(|p| p.ends_with("sh")));
    }

    #[cfg(unix)]
    #[test]
    fn explicit_paths_are_checked_directly() {
        assert!(find_in("/bin/sh", None).is_some());
        assert_eq!(find_in("/nonexistent/sh", None), None);
        // Not executable.
        assert_eq!(find_in("/etc/hostname", None), None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn probe_reads_first_line_and_times_out() {
        let sh = Path::new("/bin/sh");
        let args = |s: &str| vec!["-c".to_owned(), s.to_owned()];
        let v = probe_version(
            sh,
            &args("echo; echo 'tool v1.2'; echo more"),
            Duration::from_secs(5),
        )
        .await;
        assert_eq!(v.as_deref(), Some("tool v1.2"));
        let v = probe_version(sh, &args("echo v9 >&2"), Duration::from_secs(5)).await;
        assert_eq!(v.as_deref(), Some("v9"));
        let v = probe_version(sh, &args("sleep 5"), Duration::from_millis(100)).await;
        assert_eq!(v, None);
        let v = probe_version(Path::new("/nonexistent/x"), &[], Duration::from_secs(1)).await;
        assert_eq!(v, None);
    }

    /// CRASHTOOLS-8: a tool that prints its version and then stays up (or
    /// keeps printing) has still said its version.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_version_printed_before_the_timeout_counts() {
        let args = ["-c".to_owned(), "echo 'tool v1'; exec sleep 60".to_owned()];
        let v = probe_version(Path::new("/bin/sh"), &args, Duration::from_secs(3)).await;
        assert_eq!(v.as_deref(), Some("tool v1"));
        // Endless output is not collected.
        let args = [
            "-c".to_owned(),
            "echo 'tool v2'; while :; do echo x; done".to_owned(),
        ];
        let v = probe_version(Path::new("/bin/sh"), &args, Duration::from_secs(30)).await;
        assert_eq!(v.as_deref(), Some("tool v2"));
    }
}
