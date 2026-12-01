//! The command line that puts the PDF worker in a network namespace (R7,
//! design §4.8).
//!
//! Unlike the Chromium launcher, the worker needs no pipe juggling: it
//! speaks the protocol over its own stdin/stdout, which the namespace
//! wrapper passes straight through. So the command is simply
//!
//! ```text
//! bwrap --dev-bind / / --unshare-user-try --unshare-net --die-with-parent --
//!     hexe --render-worker pdf
//! ```
//!
//! (or `unshare --user --map-current-user --net -- hexe --render-worker
//! pdf`). Inside the namespace no interface is up, so the worker cannot
//! reach any network — loopback included — even if some future PDF feature
//! tried to. When neither wrapper is present (or off Linux) the worker runs
//! directly: hayro opens no sockets, so there is still no egress, only one
//! fewer layer (the footer notes reduced isolation).

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// How the worker is put in its own network namespace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Isolation {
    /// bubblewrap.
    Bwrap(PathBuf),
    /// util-linux `unshare`.
    Unshare(PathBuf),
}

impl Isolation {
    /// The tool's name.
    pub fn name(&self) -> &'static str {
        match self {
            Isolation::Bwrap(_) => "bwrap",
            Isolation::Unshare(_) => "unshare",
        }
    }

    /// The wrapper program and its own arguments, up to and including `--`.
    pub fn prefix(&self) -> (PathBuf, Vec<OsString>) {
        let os = |v: &[&str]| v.iter().map(OsString::from).collect::<Vec<_>>();
        match self {
            Isolation::Bwrap(p) => (
                p.clone(),
                os(&[
                    "--dev-bind",
                    "/",
                    "/",
                    "--unshare-user-try",
                    "--unshare-net",
                    "--die-with-parent",
                    "--",
                ]),
            ),
            Isolation::Unshare(p) => (
                p.clone(),
                os(&["--user", "--map-current-user", "--net", "--"]),
            ),
        }
    }
}

/// The command line that runs `worker` (the hexe binary) as the PDF worker,
/// wrapped in `isolation` when one is given: `(program, args)`.
pub fn command_line(isolation: Option<&Isolation>, worker: &Path) -> (PathBuf, Vec<OsString>) {
    match isolation {
        Some(iso) => {
            let (program, mut args) = iso.prefix();
            args.push(worker.as_os_str().to_owned());
            args.push("--render-worker".into());
            args.push("pdf".into());
            (program, args)
        }
        None => (
            worker.to_owned(),
            vec!["--render-worker".into(), "pdf".into()],
        ),
    }
}

/// `name` on `path` (a `PATH`-style list): the first executable file.
fn search_path(name: &OsStr, path: Option<&OsStr>) -> Option<PathBuf> {
    let path = path?;
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .find(|p| is_executable(p))
}

#[cfg(unix)]
fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(p: &Path) -> bool {
    p.is_file()
}

/// The namespace wrapper to use, if any: `bwrap` is preferred, then
/// `unshare`, and only on Linux.
pub fn find_isolation(path: Option<&OsStr>) -> Option<Isolation> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    if let Some(p) = search_path(OsStr::new("bwrap"), path) {
        return Some(Isolation::Bwrap(p));
    }
    search_path(OsStr::new("unshare"), path).map(Isolation::Unshare)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(iso: Option<&Isolation>) -> Vec<String> {
        let (program, args) = command_line(iso, Path::new("/opt/hexe/bin/hexe"));
        std::iter::once(program.into_os_string())
            .chain(args)
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn direct_command_is_just_the_worker_flag() {
        assert_eq!(line(None), ["/opt/hexe/bin/hexe", "--render-worker", "pdf"]);
    }

    #[test]
    fn bwrap_unshares_the_network_and_runs_the_worker() {
        let l = line(Some(&Isolation::Bwrap("/usr/bin/bwrap".into())));
        assert_eq!(l[0], "/usr/bin/bwrap");
        assert!(l.iter().any(|a| a == "--unshare-net"));
        assert!(l.iter().any(|a| a == "--die-with-parent"));
        // The wrapper ends with `-- <hexe> --render-worker pdf`.
        assert_eq!(
            &l[l.len() - 3..],
            ["/opt/hexe/bin/hexe", "--render-worker", "pdf"]
        );
    }

    #[test]
    fn unshare_maps_the_user_and_net() {
        let l = line(Some(&Isolation::Unshare("/usr/bin/unshare".into())));
        assert_eq!(
            &l[..5],
            [
                "/usr/bin/unshare",
                "--user",
                "--map-current-user",
                "--net",
                "--"
            ]
        );
        assert_eq!(
            &l[l.len() - 3..],
            ["/opt/hexe/bin/hexe", "--render-worker", "pdf"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn isolation_lookup_prefers_bwrap() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let exe = |name: &str, mode: u32| {
            let p = dir.path().join(name);
            std::fs::write(&p, b"#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
            p
        };
        let path = std::env::join_paths([dir.path()]).unwrap();
        let path = Some(path.as_os_str());
        if cfg!(target_os = "linux") {
            assert!(find_isolation(path).is_none());
            exe("unshare", 0o755);
            assert!(matches!(find_isolation(path), Some(Isolation::Unshare(_))));
            let bwrap = exe("bwrap", 0o755);
            assert_eq!(find_isolation(path), Some(Isolation::Bwrap(bwrap)));
        } else {
            exe("bwrap", 0o755);
            assert!(find_isolation(path).is_none(), "namespaces are Linux-only");
        }
    }
}
