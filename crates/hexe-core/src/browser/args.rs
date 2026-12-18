//! The managed browser's command line (note §5), built in core from typed
//! values and checked by [`super::guard::check_managed_argv`] every time.
//!
//! `<P>` = the profile, `<port>` = the managed listener, `<pin>` = the
//! project CA's SPKI hash. One `--disable-features` (Chromium keeps only the
//! last one given). Flags that have no effect on a given build are
//! harmless; the listener's rule is the enforcement, the flags only reduce
//! what it has to refuse.
//!
//! Extensions: `--disable-extensions`, or, with Hexglass (`docs/design/hexglass.md`
//! §4), exactly one `--disable-extensions-except`/`--load-extension` pair
//! naming `<P>/hexglass`, and the bridge's `127.0.0.1:<port>` on the proxy
//! bypass list (the managed listener refuses HEXE's own ports).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::guard;

/// The fixed flags (note §5), without the profile, proxy, pin, features
/// and start URL.
pub const FLAGS: [&str; 26] = [
    "--disable-quic",
    "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-search-engine-choice-screen",
    "--disable-background-networking",
    "--disable-component-update",
    "--disable-sync",
    "--disable-domain-reliability",
    "--disable-client-side-phishing-detection",
    "--metrics-recording-only",
    "--disable-breakpad",
    "--disable-crash-reporter",
    "--disable-field-trial-config",
    "--disable-variations-seed-fetch",
    "--no-experiments",
    "--disable-component-extensions-with-background-pages",
    "--disable-default-apps",
    "--dns-prefetch-disable",
    "--no-pings",
    "--disable-notifications",
    "--password-store=basic",
    "--use-mock-keychain",
    "--no-service-autorun",
    // QA-1970: on Chromium 156 the flags above and `signin.allowed = false`
    // leave two vendor calls: `accounts.google.com/ListAccounts` (the
    // sign-in cookie manager, at start and then on a back-off) and an
    // on-demand component install POST to `update.googleapis.com` (the
    // optimization-guide models manifest, `--disable-component-update`
    // does not cover on-demand installs; no flag or feature stops either,
    // measured). Pointing the sign-in origin and the updater's URL source
    // at `*.hexe.invalid` (RFC 6761: never resolves; on the self-traffic
    // list) means Chromium never names a vendor host for them: the attempts
    // it still makes are refused by the listener as self-traffic and never
    // dialled (measured: 90 s idle, no vendor host at all).
    "--gaia-url=https://accounts.hexe.invalid/",
    "--component-updater=url-source=https://update.hexe.invalid/service/update2",
];

/// The proxy bypass list without Hexglass. Loopback is proxied too (the demo
/// shop, local targets): subtracts the implicit localhost/link-local bypass.
pub const BYPASS: &str = "<-loopback>";

/// The bypass list with Hexglass's bridge on `port`: only that one
/// `127.0.0.1:<port>` goes direct (verified on Chromium 156: without the
/// entry the extension's WebSocket is sent to the proxy as a `CONNECT`).
pub fn bypass_with_bridge(port: u16) -> String {
    format!("{BYPASS};127.0.0.1:{port}")
}

/// Features turned off, in the one `--disable-features` (note §5).
pub const DISABLED_FEATURES: [&str; 9] = [
    "Translate",
    "OptimizationHints",
    "MediaRouter",
    "DialMediaRouteProvider",
    "InterestFeedContentSuggestions",
    "AutofillServerCommunication",
    "CertificateTransparencyComponentUpdater",
    "PrivacySandboxSettings4",
    "NetworkTimeServiceQuerying",
];

/// Everything a command line is built from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArgsSpec {
    /// The profile directory (`--user-data-dir`).
    pub profile: PathBuf,
    /// The managed listener's port on `127.0.0.1`.
    pub port: u16,
    /// `base64(SHA-256(SPKI))` of the project CA.
    pub pin: String,
    /// `[browser] extra_flags` (already checked).
    pub extra_flags: Vec<String>,
    /// `[browser] extra_disable_features` (already checked).
    pub extra_disable_features: Vec<String>,
    /// The page to open.
    pub start_url: String,
    /// Hexglass's bridge port: `Some` loads the extension from
    /// `<profile>/hexglass` (the path is derived here, never configured) and
    /// puts the port on the bypass list; `None` disables extensions.
    pub bridge_port: Option<u16>,
}

/// The browser's arguments for `spec`, in a fixed order: profile, proxy,
/// pin, the fixed flags, features, extras, the start URL last.
pub fn browser_args(spec: &ArgsSpec) -> Vec<OsString> {
    let mut out: Vec<OsString> = Vec::with_capacity(FLAGS.len() + 8);
    let mut dir = OsString::from("--user-data-dir=");
    dir.push(spec.profile.as_os_str());
    out.push(dir);
    out.push(format!("--proxy-server=http://127.0.0.1:{}", spec.port).into());
    out.push(format!("--ignore-certificate-errors-spki-list={}", spec.pin).into());
    out.extend(FLAGS.iter().map(OsString::from));
    match spec.bridge_port {
        Some(port) => {
            let dir = super::extension::dir(&spec.profile);
            for flag in ["--disable-extensions-except=", "--load-extension="] {
                let mut a = OsString::from(flag);
                a.push(dir.as_os_str());
                out.push(a);
            }
            out.push(format!("--proxy-bypass-list={}", bypass_with_bridge(port)).into());
        }
        None => {
            out.push("--disable-extensions".into());
            out.push(format!("--proxy-bypass-list={BYPASS}").into());
        }
    }
    let mut features: Vec<&str> = DISABLED_FEATURES.to_vec();
    for f in &spec.extra_disable_features {
        if !features.contains(&f.as_str()) {
            features.push(f);
        }
    }
    out.push(format!("--disable-features={}", features.join(",")).into());
    out.extend(spec.extra_flags.iter().map(OsString::from));
    out.push(spec.start_url.clone().into());
    out
}

/// The whole command line `(program, args)`: `setpriv --pdeathsig KILL --`
/// in front when `setpriv` is available (the browser then dies with HEXE
/// even on `SIGKILL`), then the browser and [`browser_args`]. Refused if any
/// argument is on the guard's lists.
pub fn command_line(
    browser: &Path,
    setpriv: Option<&Path>,
    spec: &ArgsSpec,
) -> Result<(PathBuf, Vec<OsString>), String> {
    guard::check_extra_flags(&spec.extra_flags)?;
    guard::check_extra_features(&spec.extra_disable_features)?;
    let args = browser_args(spec);
    guard::check_managed_argv(&args)?;
    Ok(match setpriv {
        Some(sp) => {
            let mut v: Vec<OsString> = ["--pdeathsig", "KILL", "--"]
                .into_iter()
                .map(OsString::from)
                .collect();
            v.push(browser.as_os_str().to_owned());
            v.extend(args);
            (sp.to_path_buf(), v)
        }
        None => (browser.to_path_buf(), args),
    })
}

/// A run of HEXE's own flags shown as one token in the confirm dialog
/// (`docs/ux/browser.md`, "Hexglass flags as one group"): `[<label> · N
/// flags ▸]`, expanded to the flags themselves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArgvGroup {
    /// What the group is (`Hexglass 0.1`).
    pub label: String,
    /// Its flags, each shell-quoted as [`display`] writes it.
    pub flags: Vec<String>,
    /// Where the group sits in [`GroupedArgv::text`]: a byte offset at a
    /// space between two arguments (or the end).
    pub at: usize,
}

/// [`display`] with one group taken out ([`display_grouped`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupedArgv {
    /// The command line without the group's flags.
    pub text: String,
    /// The group, if the argv holds it.
    pub group: Option<ArgvGroup>,
}

/// Where Hexglass's three flags sit in `args` (the extension pair naming
/// `<profile>/hexglass` and the bypass list naming the bridge's port, in the
/// order [`browser_args`] pushes them): the index of the first. Only those
/// exact arguments, adjacent, ever form the group; a user's extra flag never
/// does.
pub fn hexglass_group(profile: &Path, args: &[OsString]) -> Option<usize> {
    let dir = super::extension::dir(profile);
    let mut except = OsString::from("--disable-extensions-except=");
    except.push(dir.as_os_str());
    let mut load = OsString::from("--load-extension=");
    load.push(dir.as_os_str());
    let i = args.iter().position(|a| *a == except)?;
    let next = args.get(i + 1)?;
    let bypass = args.get(i + 2)?.to_str()?;
    let port = bypass
        .strip_prefix("--proxy-bypass-list=")
        .and_then(|b| b.strip_prefix(BYPASS))
        .and_then(|b| b.strip_prefix(";127.0.0.1:"))
        .and_then(|p| p.parse::<u16>().ok())?;
    (*next == load && bypass == format!("--proxy-bypass-list={}", bypass_with_bridge(port)))
        .then_some(i)
}

/// [`display`] with the three arguments from `group` (an index into `args`,
/// [`hexglass_group`]) taken out as one [`ArgvGroup`].
pub fn display_grouped(program: &Path, args: &[OsString], group: Option<usize>) -> GroupedArgv {
    let Some(first) = group.filter(|g| g.saturating_add(3) <= args.len()) else {
        return GroupedArgv {
            text: display(program, args),
            group: None,
        };
    };
    let mut text = quote(&program.to_string_lossy());
    let mut flags = Vec::new();
    let mut at = 0;
    for (i, a) in args.iter().enumerate() {
        let q = quote(&a.to_string_lossy());
        if (first..first + 3).contains(&i) {
            if i == first {
                at = text.len();
            }
            flags.push(q);
        } else {
            text.push(' ');
            text.push_str(&q);
        }
    }
    GroupedArgv {
        text,
        group: Some(ArgvGroup {
            label: format!("{} {}", super::extension::NAME, super::extension::VERSION),
            flags,
            at,
        }),
    }
}

/// The command line as one shell-quoted string, for the confirm dialog
/// (the exact argv, wrapped by the renderer, never cut).
pub fn display(program: &Path, args: &[OsString]) -> String {
    let mut out = quote(&program.to_string_lossy());
    for a in args {
        out.push(' ');
        out.push_str(&quote(&a.to_string_lossy()));
    }
    out
}

/// `s` single-quoted when it holds anything but safe characters.
fn quote(s: &str) -> String {
    let safe = !s.is_empty()
        && s.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'-' | b'_' | b'=' | b'/' | b'.' | b':' | b',' | b'+' | b'@' | b'%'
                )
        });
    if safe {
        s.to_owned()
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    fn spec() -> ArgsSpec {
        ArgsSpec {
            profile: "/p/browser/profile".into(),
            port: 41873,
            pin: "q83vEjRWeJA=".into(),
            extra_flags: vec![],
            extra_disable_features: vec![],
            start_url: super::super::START_URL.into(),
            bridge_port: None,
        }
    }

    fn strings(v: &[OsString]) -> Vec<String> {
        v.iter().map(|a| a.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn argv_has_every_section_5_flag_and_none_refused() {
        let (program, args) = command_line(Path::new("/usr/bin/chromium"), None, &spec()).unwrap();
        assert_eq!(program, Path::new("/usr/bin/chromium"));
        let a = strings(&args);
        for want in [
            "--user-data-dir=/p/browser/profile",
            "--proxy-server=http://127.0.0.1:41873",
            "--proxy-bypass-list=<-loopback>",
            "--ignore-certificate-errors-spki-list=q83vEjRWeJA=",
            "--disable-quic",
            "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-search-engine-choice-screen",
            "--disable-background-networking",
            "--disable-component-update",
            "--disable-sync",
            "--disable-domain-reliability",
            "--disable-client-side-phishing-detection",
            "--metrics-recording-only",
            "--disable-breakpad",
            "--disable-crash-reporter",
            "--disable-field-trial-config",
            "--disable-variations-seed-fetch",
            "--no-experiments",
            "--disable-extensions",
            "--disable-component-extensions-with-background-pages",
            "--disable-default-apps",
            "--dns-prefetch-disable",
            "--no-pings",
            "--disable-notifications",
            "--password-store=basic",
            "--use-mock-keychain",
            "--no-service-autorun",
            "--gaia-url=https://accounts.hexe.invalid/",
            "--component-updater=url-source=https://update.hexe.invalid/service/update2",
        ] {
            assert!(a.iter().any(|x| x == want), "{want} missing: {a:?}");
        }
        for bad in guard::FORBIDDEN
            .iter()
            .chain(guard::MANAGED_FORBIDDEN.iter())
        {
            assert!(
                !a.iter()
                    .any(|x| x == bad || x.starts_with(&format!("{bad}="))),
                "{bad} in {a:?}"
            );
        }
        assert!(!a.iter().any(|x| x.starts_with("--remote-debugging")));
        let features: Vec<_> = a
            .iter()
            .filter(|x| x.starts_with("--disable-features="))
            .collect();
        assert_eq!(features.len(), 1);
        for f in DISABLED_FEATURES {
            assert!(features[0].contains(f));
        }
        assert_eq!(a.last().map(String::as_str), Some("http://hexe/"));
    }

    #[test]
    fn extras_are_merged_and_checked() {
        let mut s = spec();
        s.extra_flags = vec!["--lang=de".into()];
        s.extra_disable_features = vec!["HttpsUpgrades".into(), "Translate".into()];
        let (_, args) = command_line(Path::new("/c"), None, &s).unwrap();
        let a = strings(&args);
        let features: Vec<_> = a
            .iter()
            .filter(|x| x.starts_with("--disable-features="))
            .collect();
        assert_eq!(features.len(), 1);
        assert!(features[0].ends_with(",HttpsUpgrades"), "{features:?}");
        assert_eq!(features[0].matches("Translate").count(), 1);
        assert!(a.iter().any(|x| x == "--lang=de"));
        s.extra_flags = vec!["--no-sandbox".into()];
        assert!(command_line(Path::new("/c"), None, &s).is_err());
        s.extra_flags = vec!["--proxy-server=direct://".into()];
        assert!(command_line(Path::new("/c"), None, &s).is_err());
    }

    /// Hexglass on: the one pair naming `<P>/hexglass` replaces
    /// `--disable-extensions`, and only the bridge's port is bypassed.
    #[test]
    fn with_the_extension_the_pair_and_the_bridge_bypass() {
        let mut s = spec();
        s.bridge_port = Some(42001);
        let (_, args) = command_line(Path::new("/c"), None, &s).unwrap();
        let a = strings(&args);
        assert!(!a.iter().any(|x| x == "--disable-extensions"), "{a:?}");
        assert_eq!(
            a.iter()
                .filter(|x| x.starts_with("--load-extension=")
                    || x.starts_with("--disable-extensions-except="))
                .collect::<Vec<_>>(),
            [
                "--disable-extensions-except=/p/browser/profile/hexglass",
                "--load-extension=/p/browser/profile/hexglass"
            ]
        );
        let bypass: Vec<_> = a
            .iter()
            .filter(|x| x.starts_with("--proxy-bypass-list="))
            .collect();
        assert_eq!(bypass, ["--proxy-bypass-list=<-loopback>;127.0.0.1:42001"]);
        // Everything else is Q10's argv, unchanged.
        let (_, off) = command_line(Path::new("/c"), None, &spec()).unwrap();
        let off = strings(&off);
        let differs = |x: &String| {
            x.starts_with("--load-extension")
                || x.starts_with("--disable-extensions")
                || x.starts_with("--proxy-bypass-list")
        };
        assert_eq!(
            a.iter().filter(|x| !differs(x)).collect::<Vec<_>>(),
            off.iter().filter(|x| !differs(x)).collect::<Vec<_>>()
        );
        // Off: exactly one `--disable-extensions` and the plain bypass.
        assert_eq!(
            off.iter().filter(|x| *x == "--disable-extensions").count(),
            1
        );
        assert!(off.iter().any(|x| x == "--proxy-bypass-list=<-loopback>"));
        assert!(!off.iter().any(|x| x.contains("hexglass")));
        // A refused flag in extra_flags still blocks it.
        s.extra_flags = vec!["--load-extension=/p/browser/profile/hexglass".into()];
        assert!(command_line(Path::new("/c"), None, &s).is_err());
    }

    #[test]
    fn setpriv_goes_in_front() {
        let (program, args) = command_line(
            Path::new("/usr/lib/chromium/chromium"),
            Some(Path::new("/usr/bin/setpriv")),
            &spec(),
        )
        .unwrap();
        assert_eq!(program, Path::new("/usr/bin/setpriv"));
        let a = strings(&args);
        assert_eq!(
            &a[..4],
            ["--pdeathsig", "KILL", "--", "/usr/lib/chromium/chromium"]
        );
    }

    #[test]
    fn display_quotes_only_what_needs_it() {
        let shown = display(
            Path::new("/usr/bin/chromium"),
            &[
                "--proxy-bypass-list=<-loopback>".into(),
                "--a=b c".into(),
                "it's".into(),
            ],
        );
        assert_eq!(
            shown,
            r"/usr/bin/chromium '--proxy-bypass-list=<-loopback>' '--a=b c' 'it'\''s'"
        );
    }

    /// `docs/ux/browser.md` "Hexglass flags as one group": the three flags
    /// HEXE pushed form the group, the rest of the line is unchanged, and
    /// putting the group back gives [`display`] exactly.
    #[test]
    fn hexglass_flags_group_and_nothing_else() {
        let mut spec = spec();
        spec.bridge_port = Some(41874);
        spec.extra_flags = vec!["--load-extension=/elsewhere".into()];
        let program = Path::new("/usr/lib/chromium/chromium");
        let args = browser_args(&spec);
        let g = hexglass_group(&spec.profile, &args).unwrap();
        let grouped = display_grouped(program, &args, Some(g));
        let group = grouped.group.clone().unwrap();
        assert_eq!(group.label, "Hexglass 0.1");
        assert_eq!(group.flags.len(), 3);
        assert!(group.flags[0].starts_with("--disable-extensions-except="));
        assert!(
            group.flags[2].contains("127.0.0.1:41874"),
            "{:?}",
            group.flags
        );
        let whole = format!(
            "{} {}{}",
            &grouped.text[..group.at],
            group.flags.join(" "),
            &grouped.text[group.at..]
        );
        assert_eq!(whole, display(program, &args));
        // The user's extra flag stays in the line, outside the group.
        assert!(grouped.text.contains("--load-extension=/elsewhere"));
        // No Hexglass, no group.
        spec.bridge_port = None;
        let args = browser_args(&spec);
        assert_eq!(hexglass_group(&spec.profile, &args), None);
        assert_eq!(display_grouped(program, &args, None).group, None);
    }
}
