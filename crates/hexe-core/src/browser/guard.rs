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
//! The one exception is the extension pair HEXE builds itself: Hexglass,
//! HEXE's own extension (`docs/design/hexglass.md` §4), at
//! `<profile>/hexglass`, and the user extensions the user allowed (BX-E),
//! copied to `<profile>/extensions/<name>` ([`check_managed_argv_with`]).
//! `extra_flags` can still never name an extension.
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

/// The two extension switches HEXE may set itself (Hexglass and the
/// allowed user extensions).
const EXTENSION_PAIR: [&str; 2] = ["--disable-extensions-except", "--load-extension"];

/// `<profile>/hexglass` when `args` name exactly one `--user-data-dir` and
/// its path has no `,` (Chromium splits extension lists on commas).
fn own_extension_dir(args: &[OsString]) -> Option<String> {
    let mut dirs = args.iter().filter_map(|a| {
        let s = a.to_string_lossy();
        (flag_name(&s) == "--user-data-dir")
            .then(|| s.split_once('=').map(|(_, v)| v.to_owned()))
            .flatten()
    });
    let dir = dirs.next()?;
    if dirs.next().is_some() {
        return None;
    }
    let own = super::extension::dir(std::path::Path::new(&dir))
        .to_string_lossy()
        .into_owned();
    (!own.contains(',')).then_some(own)
}

/// [`check_argv`] plus [`MANAGED_FORBIDDEN`]: the managed browser's guard,
/// with no user extension allowed ([`check_managed_argv_with`]).
pub fn check_managed_argv(args: &[OsString]) -> Result<(), String> {
    check_managed_argv_with(args, &[])
}

/// The extension lists the argv may carry with user extensions `user`:
/// with Hexglass (`<P>/hexglass` first) and without it. `None` when a name
/// is not a catalogue name, is repeated, or the profile is unusable.
fn allowed_lists(args: &[OsString], user: &[String]) -> Option<(String, Option<String>)> {
    let hexglass = own_extension_dir(args)?;
    let profile = hexglass.strip_suffix(super::extension::DIR)?;
    let mut seen = std::collections::HashSet::new();
    let mut dirs = Vec::with_capacity(user.len());
    for n in user {
        if !super::user_ext::valid_name(n) || !seen.insert(n.as_str()) {
            return None;
        }
        dirs.push(format!("{profile}{}/{n}", super::user_ext::DIR));
    }
    let with = std::iter::once(hexglass.clone())
        .chain(dirs.iter().cloned())
        .collect::<Vec<_>>()
        .join(",");
    let without = (!dirs.is_empty()).then(|| dirs.join(","));
    Some((with, without))
}

/// [`check_argv`] plus [`MANAGED_FORBIDDEN`]: the managed browser's guard.
///
/// The one exception (`docs/design/hexglass.md` §4, BX-E): exactly one
/// `--disable-extensions-except` and one `--load-extension`, both carrying
/// the same list, which must be exactly what HEXE builds: HEXE's own
/// `<profile>/hexglass` (the profile from the one `--user-data-dir`) and/or
/// `<profile>/extensions/<name>` for each of `user` (the allowed user
/// extensions, in order), and then no `--disable-extensions`. Any other
/// path or list, a second pair or half a pair is refused. The bypass list
/// is HEXE's `<-loopback>`, optionally plus one `127.0.0.1:<port>` (the
/// bridge).
pub fn check_managed_argv_with(args: &[OsString], user: &[String]) -> Result<(), String> {
    check_argv(args)?;
    let allowed = allowed_lists(args, user);
    if !user.is_empty() && allowed.is_none() {
        return Err(
            "refusing to launch the browser with an extension name that is not a plain name"
                .to_owned(),
        );
    }
    let mut value_seen: Option<String> = None;
    let mut pair = [0usize; 2];
    let mut disabled = false;
    for a in args {
        let s = a.to_string_lossy();
        let flag = flag_name(&s);
        if let Some(i) = EXTENSION_PAIR.iter().position(|f| *f == flag) {
            let value = s.split_once('=').map(|(_, v)| v);
            let ok = match (&allowed, value) {
                (Some((with, without)), Some(v)) => {
                    // Both flags carry the same list.
                    value_seen.as_deref().is_none_or(|seen| seen == v)
                        && (v == with || without.as_deref() == Some(v))
                }
                _ => false,
            };
            if !ok {
                return Err(format!(
                    "refusing to launch the browser with {flag} (only HEXE's own extension \
                     and the allowed ones copied into the profile are loaded)"
                ));
            }
            value_seen = value.map(str::to_owned);
            if let Some(n) = pair.get_mut(i) {
                *n += 1;
            }
            continue;
        }
        if MANAGED_FORBIDDEN.contains(&flag.as_str()) {
            return Err(format!("refusing to launch the browser with {flag}"));
        }
        if flag == "--disable-extensions" {
            disabled = true;
        }
        if flag == "--proxy-bypass-list" {
            let value = s.split_once('=').map_or("", |(_, v)| v);
            if !is_own_bypass(value) {
                return Err(format!(
                    "refusing to launch the browser with --proxy-bypass-list={value}"
                ));
            }
        }
    }
    match pair {
        [0, 0] => Ok(()),
        [1, 1] if !disabled => Ok(()),
        [1, 1] => Err(
            "refusing to launch the browser with --disable-extensions and \
                       --load-extension together"
                .to_owned(),
        ),
        _ => Err(
            "refusing to launch the browser with an incomplete or repeated \
                  extension pair"
                .to_owned(),
        ),
    }
}

/// `<-loopback>` or `<-loopback>;127.0.0.1:<port>` (HEXE's two bypass lists).
fn is_own_bypass(value: &str) -> bool {
    let Some(rest) = value.strip_prefix(super::args::BYPASS) else {
        return false;
    };
    if rest.is_empty() {
        return true;
    }
    rest.strip_prefix(";127.0.0.1:")
        .is_some_and(|p| p.parse::<u16>().is_ok_and(|n| n > 0) && !p.starts_with(['0', '+']))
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

/// With Hexglass on (`[browser] extension`, the default), `extra_flags` may
/// not turn extensions off: that is what `extension = false` is for, and the
/// two together would be a contradiction on the command line.
pub fn check_extra_flags_with_extension(flags: &[String]) -> Result<(), String> {
    if flags.iter().any(|f| flag_name(f) == "--disable-extensions") {
        return Err(
            "[browser] extra_flags: --disable-extensions would turn Hexglass off; \
             set [browser] extension = false instead"
                .to_owned(),
        );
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

    /// Hexglass (`docs/design/hexglass.md` §4): exactly one pair naming
    /// `<profile>/hexglass` passes; every other path, a list, half a pair, a
    /// second pair or a second profile is refused.
    #[test]
    fn only_hexes_own_extension_pair_passes() {
        let own = [
            "--user-data-dir=/p/browser/profile",
            "--disable-extensions-except=/p/browser/profile/hexglass",
            "--load-extension=/p/browser/profile/hexglass",
            "--proxy-bypass-list=<-loopback>;127.0.0.1:42001",
        ];
        assert!(check_managed_argv(&os(&own)).is_ok());
        let refused: [&[&str]; 13] = [
            // Another path, or the right one with a second entry.
            &[
                own[0],
                "--disable-extensions-except=/x",
                "--load-extension=/x",
            ],
            &[
                own[0],
                "--disable-extensions-except=/p/browser/profile/hexglass,/x",
                "--load-extension=/p/browser/profile/hexglass,/x",
            ],
            &[
                own[0],
                "--disable-extensions-except=/p/browser/profile/other",
                "--load-extension=/p/browser/profile/other",
            ],
            // Half a pair, or a pair twice.
            &[own[0], own[2]],
            &[own[0], own[1]],
            &[own[0], own[1], own[2], own[2]],
            &[own[0], own[1], own[2], own[1], own[2]],
            // No profile, or two (which one is "own" is ambiguous).
            &[own[1], own[2]],
            &[own[0], "--user-data-dir=/q", own[1], own[2]],
            // Both "off" and "on".
            &[own[0], own[1], own[2], "--disable-extensions"],
            // Case tricks and a flag with no value.
            &[own[0], "--Load-Extension=/x", own[1]],
            &[own[0], own[1], "--load-extension"],
            // A comma in the profile would split the list.
            &[
                "--user-data-dir=/p,/q",
                "--disable-extensions-except=/p,/q/hexglass",
                "--load-extension=/p,/q/hexglass",
            ],
        ];
        for args in refused {
            assert!(check_managed_argv(&os(args)).is_err(), "{args:?}");
        }
        // `--enable-remote-extensions` stays refused whatever else is set.
        assert!(
            check_managed_argv(&os(&[own[0], own[1], own[2], "--enable-remote-extensions"]))
                .is_err()
        );
        // Extensions off is still fine.
        assert!(check_managed_argv(&os(&[own[0], "--disable-extensions"])).is_ok());
    }

    /// BX-E (T0): the pair may list exactly the allowed user extensions'
    /// copies, Hexglass first or absent; nothing else, both flags alike.
    #[test]
    fn user_extensions_pass_only_as_built() {
        let p = "--user-data-dir=/p/browser/profile";
        let user = ["a".to_owned(), "b".to_owned()];
        let with = "/p/browser/profile/hexglass,/p/browser/profile/extensions/a,\
                    /p/browser/profile/extensions/b";
        let without = "/p/browser/profile/extensions/a,/p/browser/profile/extensions/b";
        for list in [with, without] {
            let args = os(&[
                p,
                &format!("--disable-extensions-except={list}"),
                &format!("--load-extension={list}"),
            ]);
            assert!(check_managed_argv_with(&args, &user).is_ok(), "{list}");
            // Not allowed without the names.
            assert!(check_managed_argv(&args).is_err(), "{list}");
        }
        let refused: [(&str, &str); 6] = [
            // Different lists in the two flags.
            (with, without),
            // Another order, a missing one, an extra one.
            (
                "/p/browser/profile/extensions/b,/p/browser/profile/extensions/a",
                "/p/browser/profile/extensions/b,/p/browser/profile/extensions/a",
            ),
            (
                "/p/browser/profile/extensions/a",
                "/p/browser/profile/extensions/a",
            ),
            (
                "/p/browser/profile/extensions/a,/p/browser/profile/extensions/b,/x",
                "/p/browser/profile/extensions/a,/p/browser/profile/extensions/b,/x",
            ),
            // The user's own folder, not the copy.
            ("/home/u/ext/a,/home/u/ext/b", "/home/u/ext/a,/home/u/ext/b"),
            // Hexglass not first.
            (
                "/p/browser/profile/extensions/a,/p/browser/profile/extensions/b,/p/browser/profile/hexglass",
                "/p/browser/profile/extensions/a,/p/browser/profile/extensions/b,/p/browser/profile/hexglass",
            ),
        ];
        for (e, l) in refused {
            let args = os(&[
                p,
                &format!("--disable-extensions-except={e}"),
                &format!("--load-extension={l}"),
            ]);
            assert!(check_managed_argv_with(&args, &user).is_err(), "{e} | {l}");
        }
        // Names that are not catalogue names, or repeated, are refused
        // whatever the argv says.
        for bad in [
            vec!["../x".to_owned()],
            vec!["a".into(), "a".into()],
            vec!["a,b".into()],
        ] {
            assert!(check_managed_argv_with(&os(&[p]), &bad).is_err(), "{bad:?}");
        }
        // Allowed names but nothing loaded is fine (extensions disabled).
        assert!(check_managed_argv_with(&os(&[p, "--disable-extensions"]), &user).is_ok());
    }

    /// QA (BX2): `--disable-extensions` in `extra_flags` with Hexglass on
    /// names the setting that turns it off.
    #[test]
    fn disabling_extensions_by_flag_points_at_the_setting() {
        let err = check_extra_flags_with_extension(&["--Disable-Extensions".into()]).unwrap_err();
        assert!(err.contains("[browser] extension = false"), "{err}");
        assert!(check_extra_flags_with_extension(&["--lang=de".into()]).is_ok());
        // With Hexglass off the flag is merely redundant.
        assert!(check_extra_flags(&["--disable-extensions".into()]).is_ok());
    }

    #[test]
    fn the_bypass_list_is_hexes_own() {
        for ok in [
            "--proxy-bypass-list=<-loopback>",
            "--proxy-bypass-list=<-loopback>;127.0.0.1:42001",
        ] {
            assert!(check_managed_argv(&os(&[ok])).is_ok(), "{ok}");
        }
        for bad in [
            "--proxy-bypass-list=*",
            "--proxy-bypass-list=",
            "--proxy-bypass-list",
            "--proxy-bypass-list=<-loopback>;*",
            "--proxy-bypass-list=<-loopback>;127.0.0.1:0",
            "--proxy-bypass-list=<-loopback>;127.0.0.1:042001",
            "--proxy-bypass-list=<-loopback>;127.0.0.1:70000",
            "--proxy-bypass-list=<-loopback>;127.0.0.1:1;127.0.0.1:2",
            "--proxy-bypass-list=<-loopback>;localhost:1",
            "--proxy-bypass-list=<-loopback>;127.0.0.1",
            "--proxy-bypass-list=<local>",
        ] {
            assert!(check_managed_argv(&os(&[bad])).is_err(), "{bad}");
        }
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
            "--load-extension=/p/browser/profile/hexglass",
            "--disable-extensions-except=/p/browser/profile/hexglass",
            "--disable-extensions-except",
            "--proxy-bypass-list=<-loopback>;127.0.0.1:1",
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
