//! Flags HEXE never puts on a Chromium command line (R5 and Q10).
//!
//! [`FORBIDDEN`] is R5's list: switches that weaken the sandbox or open a
//! second control channel. The managed browser refuses those plus
//! [`MANAGED_FORBIDDEN`] (note §5): a debugging pipe, blanket certificate
//! acceptance, extensions, host rewriting and every way to route around
//! HEXE's proxy. [`check_managed_argv`] runs on every argv the launcher
//! builds, so a later edit cannot slip one in; [`check_extra_flags`] is the
//! stricter rule for `[browser] extra_flags` (note §14).
//!
//! **`--no-sandbox` is never used.** Chromium refuses to start its sandbox
//! as root; HEXE then says why and stops, it never weakens the sandbox to
//! get a window.

use std::ffi::OsString;

/// Flags that weaken the sandbox or open a second control channel. Never
/// on a command line hexe builds (R5's `check_argv` list).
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

/// What the managed browser refuses on top of [`FORBIDDEN`] (note §5).
/// QA-1762 added the launcher-prefix switches (they run a command of the
/// config's choosing for every child process and take it out of the zygote,
/// so out of the namespace sandbox), the TLS key log, forced QUIC and
/// insecure-origin overrides.
pub const MANAGED_FORBIDDEN: [&str; 21] = [
    "--renderer-cmd-prefix",
    "--utility-cmd-prefix",
    "--gpu-launcher",
    "--browser-subprocess-path",
    "--ssl-key-log-file",
    "--enable-quic",
    "--origin-to-force-quic-on",
    "--unsafely-treat-insecure-origin-as-secure",
    "--remote-debugging-pipe",
    "--ignore-certificate-errors",
    "--load-extension",
    "--disable-extensions-except",
    "--enable-remote-extensions",
    "--host-rules",
    "--host-resolver-rules",
    "--proxy-pac-url",
    "--proxy-auto-detect",
    "--no-proxy-server",
    "--test-type",
    "--allow-insecure-localhost",
    "--headless",
];

/// Flags HEXE sets itself: refused in `extra_flags` so a config line cannot
/// override the profile, the proxy, the pin or the feature list (note §14).
pub const OWNED: [&str; 7] = [
    "--user-data-dir",
    "--proxy-server",
    "--proxy-bypass-list",
    "--ignore-certificate-errors-spki-list",
    "--disable-features",
    "--enable-features",
    "--force-webrtc-ip-handling-policy",
];

/// The flag name of `arg` (`--flag=value` → `--flag`), lower-cased: Chromium
/// lower-cases switch names on Windows, so `--No-Sandbox` must not slip past
/// a case-sensitive list (QA-1762).
fn flag_name(arg: &str) -> String {
    arg.split('=')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// Every proxy switch is HEXE's: `--proxy-server`/`--proxy-bypass-list` are
/// set by it, the rest route around the listener (QA-1762).
fn is_proxy_switch(name: &str) -> bool {
    name.starts_with("--proxy-")
        || name == "--no-proxy-server"
        || name == "--winhttp-proxy-resolver"
}

/// The first [`FORBIDDEN`] flag in `args` (also as `--flag=value`).
pub fn check_argv(args: &[OsString]) -> Result<(), String> {
    for a in args {
        let s = a.to_string_lossy();
        let flag = flag_name(&s);
        if FORBIDDEN.contains(&flag.as_str()) {
            return Err(format!("refusing to launch Chromium with {flag}"));
        }
    }
    Ok(())
}

/// [`check_argv`] plus [`MANAGED_FORBIDDEN`]: the managed browser's guard.
pub fn check_managed_argv(args: &[OsString]) -> Result<(), String> {
    check_argv(args)?;
    for a in args {
        let s = a.to_string_lossy();
        let flag = flag_name(&s);
        if MANAGED_FORBIDDEN.contains(&flag.as_str()) {
            return Err(format!("refusing to launch the browser with {flag}"));
        }
    }
    Ok(())
}

/// Checks `[browser] extra_flags`: each must be `--flag` or `--flag=value`
/// (a flag name of ASCII letters, digits and `-`), not refused and not one
/// HEXE owns. A refused entry blocks the launch with the entry named; it is
/// never silently dropped.
pub fn check_extra_flags(flags: &[String]) -> Result<(), String> {
    for f in flags {
        let name = flag_name(f);
        let body = name.strip_prefix("--").unwrap_or_default();
        let well_formed = !body.is_empty()
            && !body.starts_with('-')
            && body
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            && !f.chars().any(char::is_control);
        if !well_formed {
            return Err(format!(
                "[browser] extra_flags: {f:?} is not a --flag or --flag=value"
            ));
        }
        if FORBIDDEN.contains(&name.as_str()) || MANAGED_FORBIDDEN.contains(&name.as_str()) {
            return Err(format!("[browser] extra_flags: {name} is refused"));
        }
        if OWNED.contains(&name.as_str()) || is_proxy_switch(&name) {
            return Err(format!(
                "[browser] extra_flags: {name} is set by HEXE and cannot be changed"
            ));
        }
    }
    Ok(())
}

/// Checks `[browser] extra_disable_features`: feature names only (ASCII
/// letters, digits, `_`), merged into the one `--disable-features`.
pub fn check_extra_features(features: &[String]) -> Result<(), String> {
    for f in features {
        if f.is_empty() || !f.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Err(format!(
                "[browser] extra_disable_features: {f:?} is not a feature name"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(v: &[&str]) -> Vec<OsString> {
        v.iter().map(OsString::from).collect()
    }

    #[test]
    fn the_sandbox_is_never_weakened() {
        assert!(check_managed_argv(&os(&["--no-sandbox"])).is_err());
        assert!(check_managed_argv(&os(&["--remote-debugging-port=9222"])).is_err());
        assert!(check_managed_argv(&os(&["--remote-debugging-pipe"])).is_err());
        assert!(check_managed_argv(&os(&["--ignore-certificate-errors"])).is_err());
        assert!(check_managed_argv(&os(&["--load-extension=/x"])).is_err());
        assert!(check_managed_argv(&os(&["--headless=new"])).is_err());
        // The pin flag is a different flag, and allowed.
        assert!(check_managed_argv(&os(&["--ignore-certificate-errors-spki-list=AAAA"])).is_ok());
        // R5's guard alone still allows its own pipe.
        assert!(check_argv(&os(&["--remote-debugging-pipe"])).is_ok());
    }

    #[test]
    fn extra_flags_are_flags_and_never_owned_or_refused() {
        assert!(check_extra_flags(&["--force-dark-mode".into()]).is_ok());
        assert!(check_extra_flags(&["--lang=de".into()]).is_ok());
        for bad in [
            "--no-sandbox",
            "--user-data-dir=/tmp/x",
            "--proxy-server=direct://",
            "--disable-features=Foo",
            "--enable-features=Foo",
            "--ignore-certificate-errors-spki-list=AAAA",
            "--host-resolver-rules=MAP * 1.2.3.4",
            "--no-proxy-server",
            "--load-extension=/x",
            "http://example.com",
            "-x",
            "---x",
            "--",
            "--a b",
            "--a\u{7}",
        ] {
            let err = check_extra_flags(&[bad.into()]).unwrap_err();
            assert!(err.contains("extra_flags"), "{bad}: {err}");
        }
    }

    #[test]
    fn launcher_prefixes_key_logs_proxies_and_case_tricks_are_refused() {
        // QA-1762.
        for bad in [
            "--renderer-cmd-prefix=/bin/sh -c id",
            "--utility-cmd-prefix=x",
            "--gpu-launcher=x",
            "--browser-subprocess-path=/tmp/x",
            "--ssl-key-log-file=/tmp/keys",
            "--enable-quic",
            "--origin-to-force-quic-on=a.test:443",
            "--unsafely-treat-insecure-origin-as-secure=http://a.test",
            "--proxy-bypass-rules=*",
            "--proxy-anything=x",
            "--winhttp-proxy-resolver",
            "--No-Sandbox",
            "--REMOTE-DEBUGGING-PORT=9222",
            "--User-Data-Dir=/tmp/x",
        ] {
            assert!(check_extra_flags(&[bad.into()]).is_err(), "{bad}");
        }
        assert!(check_managed_argv(&os(&["--Remote-Debugging-Pipe"])).is_err());
        // HEXE's own proxy switches still pass the argv guard.
        assert!(check_managed_argv(&os(&[
            "--proxy-server=http://127.0.0.1:1",
            "--proxy-bypass-list=<-loopback>"
        ]))
        .is_ok());
    }

    #[test]
    fn extra_features_are_names() {
        assert!(check_extra_features(&["HttpsUpgrades".into()]).is_ok());
        assert!(check_extra_features(&["A,B".into()]).is_err());
        assert!(check_extra_features(&[String::new()]).is_err());
    }
}
