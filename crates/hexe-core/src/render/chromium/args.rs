//! The Chromium command line (R5, design §4.6.1–4): which browser, which
//! network-namespace wrapper, and the fixed flags.
//!
//! Nothing here is configurable beyond the binary: the flag list is a
//! constant, the sandbox is never disabled, and [`check_argv`] refuses a
//! command line holding any of [`FORBIDDEN`] (the launcher runs it on
//! every argv it builds, so a future edit cannot slip one in).
//!
//! # Process layout
//!
//! ```text
//! bwrap --dev-bind / / --unshare-user-try --unshare-net --die-with-parent --
//!   /bin/sh -c 'exec "$@" 3<&0 4>&1 0</dev/null 1>&2' hexe-chromium
//!     <chromium> --remote-debugging-pipe … about:blank
//! ```
//!
//! (or, in bwrap's place,
//! `setpriv --pdeathsig KILL -- unshare --user --map-current-user --net
//! --fork --pid --kill-child --`, falling back to the same `unshare …`
//! without the `setpriv` prefix when `setpriv` is not on `PATH`). bwrap owns
//! a pid namespace and `--die-with-parent`, so the whole browser tree dies
//! with hexe even on `SIGKILL`; the `unshare` path reproduces that with
//! `--pid --fork --kill-child` (its own pid namespace, the forked child
//! killed when `unshare` exits) plus `setpriv --pdeathsig KILL` so `unshare`
//! itself is killed the moment hexe dies, however hexe dies (QA-512). Without
//! `setpriv` the browser still dies on a *graceful* hexe exit (`kill_on_drop`
//! fires `--kill-child`) but may outlive a `SIGKILL` of hexe — one fewer
//! guarantee, never weaker isolation.
//! The browser runs in a fresh network namespace with no interface up, so
//! nothing it does can reach any network, loopback included. CDP travels
//! over `--remote-debugging-pipe`: the shell moves hexe's stdin/stdout
//! pipes to the browser's fds 3/4 (no `unsafe` fd juggling in hexe), and
//! [`super::bridge`] relays them to a one-shot loopback WebSocket for
//! chromiumoxide.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// Browser names searched on `PATH` when `[render.chromium] binary` is
/// empty, in order.
pub const BROWSER_NAMES: [&str; 5] = [
    "chromium",
    "chromium-browser",
    "google-chrome",
    "google-chrome-stable",
    "chrome",
];

/// The black-hole proxy: the discard port on loopback, inside a namespace
/// where loopback is down. Anything that slips past interception fails.
pub const BLACK_HOLE_PROXY: &str = "127.0.0.1:9";

/// Flags that weaken the sandbox or open a second control channel. Never
/// on a command line hexe builds ([`check_argv`]).
pub const FORBIDDEN: [&str; 13] = [
    "--no-sandbox",
    "--disable-setuid-sandbox",
    "--disable-namespace-sandbox",
    "--disable-seccomp-filter-sandbox",
    "--disable-gpu-sandbox",
    "--single-process",
    "--no-zygote",
    "--remote-debugging-port",
    "--remote-debugging-address",
    "--disable-web-security",
    "--allow-running-insecure-content",
    "--disable-site-isolation-trials",
    "--enable-automation",
];

/// The shell line that hands hexe's pipes to the browser as fds 3 (CDP
/// in) and 4 (CDP out), with stdin from `/dev/null` and stdout joined to
/// stderr (the browser's log, drained by hexe).
pub const PIPE_SCRIPT: &str = r#"exec "$@" 3<&0 4>&1 0</dev/null 1>&2"#;

/// `$0` of the shell line (shows in `ps`).
pub const PIPE_ARGV0: &str = "hexe-chromium";

/// The shell used for [`PIPE_SCRIPT`].
pub const SHELL: &str = "/bin/sh";

/// Environment variables removed from the browser's environment: proxies
/// (the black hole decides), the session bus (keyrings, portals) and
/// displays (headless needs none).
pub const ENV_REMOVED: [&str; 14] = [
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "DBUS_SESSION_BUS_ADDRESS",
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XAUTHORITY",
    "GOOGLE_API_KEY",
    "CHROME_USER_DATA_DIR",
];

/// Features turned off (one `--disable-features`: Chromium keeps only the
/// last one given).
pub const DISABLED_FEATURES: &str = "Translate,OptimizationHints,MediaRouter,\
InterestFeedContentSuggestions,AutofillServerCommunication,\
CertificateTransparencyComponentUpdater,DialMediaRouteProvider";

/// The fixed browser flags, without the profile (see [`browser_flags`]).
pub const FLAGS: [&str; 32] = [
    "--headless=new",
    "--remote-debugging-pipe",
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-background-networking",
    "--disable-component-update",
    "--disable-sync",
    "--dns-prefetch-disable",
    "--disable-domain-reliability",
    "--disable-client-side-phishing-detection",
    "--metrics-recording-only",
    "--disable-breakpad",
    "--disable-crash-reporter",
    "--disable-extensions",
    "--disable-component-extensions-with-background-pages",
    "--disable-default-apps",
    "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
    "--proxy-bypass-list=<-loopback>",
    "--no-pings",
    "--block-new-web-contents",
    "--deny-permission-prompts",
    "--disable-notifications",
    "--password-store=basic",
    "--use-mock-keychain",
    "--mute-audio",
    "--hide-scrollbars",
    "--disable-gpu",
    "--disable-print-preview",
    "--no-service-autorun",
    "--force-color-profile=srgb",
    // A second JavaScript switch next to `Emulation.setScriptExecutionDisabled`.
    "--blink-settings=scriptEnabled=false",
    "--disable-dev-shm-usage",
];

/// How the browser is put in its own network namespace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Isolation {
    /// bubblewrap.
    Bwrap(PathBuf),
    /// util-linux `unshare`, optionally prefixed by `setpriv --pdeathsig
    /// KILL` so the browser dies with hexe even on `SIGKILL` (QA-512).
    Unshare {
        /// The `unshare` binary.
        unshare: PathBuf,
        /// `setpriv`, when found on `PATH`: used to set the parent-death
        /// signal on `unshare`. `None` keeps the weaker, graceful-only
        /// guarantee (see the module docs).
        setpriv: Option<PathBuf>,
    },
}

/// The `unshare` flags: a user namespace, a network namespace (no interface
/// up), and a pid namespace whose forked pid-1 is killed when `unshare`
/// exits (`--kill-child`), so the whole browser tree is torn down together.
const UNSHARE_ARGS: [&str; 7] = [
    "--user",
    "--map-current-user",
    "--net",
    "--fork",
    "--pid",
    "--kill-child",
    "--",
];

impl Isolation {
    /// The tool's name.
    pub fn name(&self) -> &'static str {
        match self {
            Isolation::Bwrap(_) => "bwrap",
            Isolation::Unshare { .. } => "unshare",
        }
    }

    /// The wrapper and its own arguments, up to and including `--`.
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
            // `setpriv --pdeathsig KILL -- unshare …`: when hexe dies the
            // kernel sends `unshare` SIGKILL, which (via `--kill-child` and
            // the pid namespace) tears the browser tree down with it.
            Isolation::Unshare {
                unshare,
                setpriv: Some(setpriv),
            } => {
                let mut args = os(&["--pdeathsig", "KILL", "--"]);
                args.push(unshare.as_os_str().to_owned());
                args.extend(os(&UNSHARE_ARGS));
                (setpriv.clone(), args)
            }
            // No `setpriv`: graceful-exit guarantee only (module docs).
            Isolation::Unshare {
                unshare,
                setpriv: None,
            } => (unshare.clone(), os(&UNSHARE_ARGS)),
        }
    }
}

/// The browser flags for a launch with profile directory `profile`.
pub fn browser_flags(profile: &Path) -> Vec<OsString> {
    let mut out: Vec<OsString> = FLAGS.iter().map(OsString::from).collect();
    let mut dir = OsString::from("--user-data-dir=");
    dir.push(profile.as_os_str());
    out.push(dir);
    out.push(format!("--disable-features={DISABLED_FEATURES}").into());
    out.push(format!("--proxy-server={BLACK_HOLE_PROXY}").into());
    out.push("about:blank".into());
    out
}

/// The whole command line: `(program, args)`.
pub fn command_line(
    isolation: &Isolation,
    browser: &Path,
    profile: &Path,
) -> (PathBuf, Vec<OsString>) {
    let (program, mut args) = isolation.prefix();
    args.extend(
        [SHELL, "-c", PIPE_SCRIPT, PIPE_ARGV0]
            .into_iter()
            .map(OsString::from),
    );
    args.push(browser.as_os_str().to_owned());
    args.extend(browser_flags(profile));
    (program, args)
}

/// The first [`FORBIDDEN`] flag in `args` (also as `--flag=value`).
pub fn check_argv(args: &[OsString]) -> Result<(), String> {
    for a in args {
        let s = a.to_string_lossy();
        let flag = s.split('=').next().unwrap_or_default();
        if FORBIDDEN.contains(&flag) {
            return Err(format!("refusing to launch Chromium with {flag}"));
        }
    }
    Ok(())
}

/// `name` on `path` (a `PATH`-style list): the first executable file.
pub fn search_path(name: &OsStr, path: Option<&OsStr>) -> Option<PathBuf> {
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

/// The browser for `[render.chromium] binary` (`""`: search
/// [`BROWSER_NAMES`]; a name: search `PATH`; a path: that file).
pub fn find_browser(binary: &str, path: Option<&OsStr>) -> Result<PathBuf, String> {
    let binary = binary.trim();
    if binary.is_empty() {
        return BROWSER_NAMES
            .iter()
            .find_map(|n| search_path(OsStr::new(n), path))
            .ok_or_else(|| "chromium".to_owned());
    }
    if binary.contains('/') {
        let p = PathBuf::from(binary);
        return if p.is_absolute() && is_executable(&p) {
            Ok(p)
        } else {
            Err(binary.to_owned())
        };
    }
    search_path(OsStr::new(binary), path).ok_or_else(|| binary.to_owned())
}

/// The namespace wrappers found on `path`, in preference order (bwrap,
/// then unshare).
pub fn find_isolation(path: Option<&OsStr>) -> Vec<Isolation> {
    let mut out = Vec::new();
    if let Some(p) = search_path(OsStr::new("bwrap"), path) {
        out.push(Isolation::Bwrap(p));
    }
    if let Some(unshare) = search_path(OsStr::new("unshare"), path) {
        let setpriv = search_path(OsStr::new("setpriv"), path);
        out.push(Isolation::Unshare { unshare, setpriv });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(iso: &Isolation) -> Vec<String> {
        let (program, args) = command_line(
            iso,
            Path::new("/usr/bin/chromium"),
            Path::new("/tmp/hexe-chromium-1-x"),
        );
        std::iter::once(program.into_os_string())
            .chain(args)
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    /// An `Unshare` with the given `setpriv` option.
    fn unshare(setpriv: Option<&str>) -> Isolation {
        Isolation::Unshare {
            unshare: "/usr/bin/unshare".into(),
            setpriv: setpriv.map(PathBuf::from),
        }
    }

    #[test]
    fn argv_never_disables_the_sandbox() {
        for iso in [
            Isolation::Bwrap("/usr/bin/bwrap".into()),
            unshare(None),
            unshare(Some("/usr/bin/setpriv")),
        ] {
            let argv = all(&iso);
            for bad in FORBIDDEN {
                assert!(
                    !argv.iter().any(|a| a.starts_with(bad)),
                    "{bad} in {argv:?}"
                );
            }
            let (_, args) = command_line(&iso, Path::new("/c"), Path::new("/p"));
            assert_eq!(check_argv(&args), Ok(()));
        }
    }

    #[test]
    fn argv_has_every_hardening_flag() {
        let argv = all(&Isolation::Bwrap("/usr/bin/bwrap".into()));
        for want in [
            "--headless=new",
            "--remote-debugging-pipe",
            "--disable-background-networking",
            "--disable-component-update",
            "--disable-sync",
            "--no-first-run",
            "--no-default-browser-check",
            "--dns-prefetch-disable",
            "--disable-domain-reliability",
            "--disable-client-side-phishing-detection",
            "--metrics-recording-only",
            "--disable-breakpad",
            "--disable-extensions",
            "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
            "--proxy-server=127.0.0.1:9",
            "--proxy-bypass-list=<-loopback>",
            "--user-data-dir=/tmp/hexe-chromium-1-x",
            "--blink-settings=scriptEnabled=false",
        ] {
            assert!(argv.iter().any(|a| a == want), "{want} missing: {argv:?}");
        }
        let features: Vec<_> = argv
            .iter()
            .filter(|a| a.starts_with("--disable-features="))
            .collect();
        assert_eq!(features.len(), 1, "one --disable-features: {features:?}");
        for f in [
            "Translate",
            "OptimizationHints",
            "MediaRouter",
            "InterestFeedContentSuggestions",
            "AutofillServerCommunication",
        ] {
            assert!(features[0].contains(f), "{f}");
        }
        // The page is about:blank, last.
        assert_eq!(argv.last().map(String::as_str), Some("about:blank"));
    }

    #[test]
    fn wrappers_unshare_the_network_and_hand_over_the_pipes() {
        let b = all(&Isolation::Bwrap("/usr/bin/bwrap".into()));
        assert_eq!(b[0], "/usr/bin/bwrap");
        assert!(b.iter().any(|a| a == "--unshare-net"));
        assert!(b.iter().any(|a| a == "--die-with-parent"));
        // Without setpriv: unshare runs directly, with its own pid namespace
        // and `--kill-child` (QA-512).
        let u = all(&unshare(None));
        assert_eq!(
            &u[..8],
            [
                "/usr/bin/unshare",
                "--user",
                "--map-current-user",
                "--net",
                "--fork",
                "--pid",
                "--kill-child",
                "--",
            ]
        );
        assert_eq!(u[8], SHELL);
        // The shell line, its $0, then the browser.
        let at = u.iter().position(|a| a == PIPE_SCRIPT).expect("script");
        assert_eq!(u[at - 1], "-c");
        assert_eq!(u[at + 1], PIPE_ARGV0);
        assert_eq!(u[at + 2], "/usr/bin/chromium");

        // With setpriv: a `setpriv --pdeathsig KILL --` prefix so the tree
        // dies with hexe even on SIGKILL (QA-512); unshare's flags follow.
        let s = all(&unshare(Some("/usr/bin/setpriv")));
        assert_eq!(
            &s[..5],
            [
                "/usr/bin/setpriv",
                "--pdeathsig",
                "KILL",
                "--",
                "/usr/bin/unshare",
            ]
        );
        assert!(s.iter().any(|a| a == "--kill-child"));
        assert!(s.iter().any(|a| a == "--pid"));
        assert!(s.iter().any(|a| a == "--unshare-net" || a == "--net"));
        // The browser is still handed over through the same pipe shell.
        let at = s.iter().position(|a| a == PIPE_SCRIPT).expect("script");
        assert_eq!(s[at + 2], "/usr/bin/chromium");
    }

    #[test]
    fn check_argv_refuses_forbidden_flags_with_values() {
        let args: Vec<OsString> = vec!["--headless=new".into(), "--no-sandbox".into()];
        assert!(check_argv(&args).is_err());
        let args: Vec<OsString> = vec!["--remote-debugging-port=9222".into()];
        assert!(check_argv(&args)
            .unwrap_err()
            .contains("remote-debugging-port"));
        assert!(check_argv(&["--no-sandboxing".into()]).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn browser_and_wrapper_lookup() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let exe = |name: &str, mode: u32| {
            let p = dir.path().join(name);
            std::fs::write(&p, b"#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
            p
        };
        let path = std::env::join_paths([Path::new("relative"), dir.path()]).unwrap();
        let path = Some(path.as_os_str());
        assert_eq!(find_browser("", path), Err("chromium".into()));
        exe("google-chrome", 0o644);
        assert_eq!(
            find_browser("", path),
            Err("chromium".into()),
            "not executable"
        );
        let chrome = exe("chrome", 0o755);
        assert_eq!(find_browser("", path), Ok(chrome.clone()));
        let chromium = exe("chromium", 0o755);
        assert_eq!(find_browser("", path), Ok(chromium));
        assert_eq!(find_browser("chrome", path), Ok(chrome.clone()));
        assert_eq!(
            find_browser(&chrome.to_string_lossy(), None),
            Ok(chrome.clone())
        );
        assert!(find_browser("./chrome", path).is_err(), "relative paths");
        assert!(find_browser("nope", path).is_err());
        assert!(find_isolation(path).is_empty());
        let unshare = exe("unshare", 0o755);
        let bwrap = exe("bwrap", 0o755);
        // No setpriv yet: the unshare variant carries `setpriv: None`.
        assert_eq!(
            find_isolation(path),
            [
                Isolation::Bwrap(bwrap.clone()),
                Isolation::Unshare {
                    unshare: unshare.clone(),
                    setpriv: None,
                },
            ]
        );
        // setpriv on PATH is picked up for the parent-death signal (QA-512).
        let setpriv = exe("setpriv", 0o755);
        assert_eq!(
            find_isolation(path),
            [
                Isolation::Bwrap(bwrap),
                Isolation::Unshare {
                    unshare,
                    setpriv: Some(setpriv),
                },
            ]
        );
    }
}
