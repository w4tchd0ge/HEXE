//! Planning a launch (note §3): everything the confirm dialog shows,
//! decided before anything runs — which binary and version, the profile
//! (prepared and seeded), the listener's port, the trust line, the scope
//! line, the warnings and **the exact argv**. Nothing is started here; the
//! caller shows the plan, and [`LaunchPlan::spawn`] runs exactly that argv.
//!
//! Blocking steps (`stat`, the profile seed) run on the blocking pool;
//! `--version` is async with a 2 s cap.

use std::ffi::OsString;
use std::path::PathBuf;

use super::args::{self, ArgsSpec};
use super::extension;
use super::locate::{self, Build, Env, Found};
use super::process::{self, LaunchSpec, Running};
use super::profile::{self, Prepared};
use super::user_ext;
use super::{BrowserSettings, ProfileMode, START_URL};
use crate::bridge::auth::Secret;
use crate::project::ProjectDir;

/// Hexglass's bridge, already listening when the plan is made: the argv
/// names its port and `bridge.json` carries its secret.
#[derive(Debug, Clone)]
pub struct BridgeSeed {
    /// The bridge's port on `127.0.0.1`.
    pub port: u16,
    /// The per-launch secret.
    pub secret: Secret,
    /// The manifest's Chrome shortcuts (from the `[browser]` keymap context).
    pub shortcuts: extension::Shortcuts,
}

/// The `Extension` line on Google Chrome (D12): branded Chrome ignores
/// `--load-extension` since Chrome 137, so the browser starts without it.
pub const EXTENSION_ON_CHROME: &str =
    "unavailable on Chrome (ignores --load-extension) · use Chromium";

/// The `Extension` line when the bridge did not start (the log says why).
pub const EXTENSION_NO_BRIDGE: &str = "unavailable · control channel did not start · see the log";

/// The `Extension` line with `[browser] extension = false`.
pub const EXTENSION_OFF: &str = "off ([browser] extension = false)";

/// What the plan needs besides the settings.
#[derive(Debug, Clone)]
pub struct PlanInput {
    /// `[browser]`.
    pub settings: BrowserSettings,
    /// The open project (the kept profile lives in it).
    pub project: ProjectDir,
    /// The environment (`PATH`, display, root).
    pub env: Env,
    /// The managed listener's port (already bound).
    pub port: u16,
    /// The project CA's pin.
    pub pin: String,
    /// The project CA's name (the trust line).
    pub ca_name: String,
    /// No scope: the scope has no enabled include rule (everything the
    /// browser asks for is proxied and recorded, 2026-11-20).
    pub scope_empty: bool,
    /// Enabled include rules (the scope line).
    pub include_rules: usize,
    /// Enabled exclude rules (still refused while there is no scope).
    pub exclude_rules: usize,
    /// The page to open (the landing page by default).
    pub start_url: String,
    /// `[proxy] upstream_tls_verify = false` (the default): upstream certificates are not
    /// checked, so the pin would hide every certificate error (QA-1773).
    pub upstream_unverified: bool,
    /// Hexglass's bridge (`None`: not started, or `[browser] extension = false`).
    pub bridge: Option<BridgeSeed>,
    /// The user extensions this project turned on and the user allowed on
    /// this machine (BX-E): copied into the profile and loaded.
    pub user_extensions: Vec<user_ext::ToLoad>,
}

/// What became of one allowed user extension at this launch.
pub type UserExtResult = (String, Result<user_ext::Inspected, user_ext::Refusal>);

/// The warning shown when upstream certificates are not verified
/// (QA-1773; the confirm dialog and the running strip).
pub const UPSTREAM_UNVERIFIED: &str =
    "upstream certificates are not verified — errors will not show";

/// The no-scope warning: what the listener does while the scope has no
/// enabled include rule (2026-11-20, supersedes QA-1770's refusal).
pub fn scope_empty_warning(excludes: bool) -> String {
    super::policy::no_scope_line(excludes)
}

/// Where `setpriv` is looked for (QA-1774): fixed system paths, never
/// `PATH` — a planted `setpriv` earlier on `PATH` would run with the
/// browser's whole argv (its proxy, pin and profile).
pub const SETPRIV_PATHS: [&str; 4] = [
    "/usr/bin/setpriv",
    "/bin/setpriv",
    "/usr/sbin/setpriv",
    "/sbin/setpriv",
];

/// The first [`SETPRIV_PATHS`] entry that is an executable regular file
/// owned by root (not a symlink into a user directory).
pub fn find_setpriv() -> Option<PathBuf> {
    SETPRIV_PATHS
        .iter()
        .map(PathBuf::from)
        .find(|p| trusted_system_binary(p))
}

/// An executable regular file (symlinks followed) owned by root and not
/// writable by group or others.
fn trusted_system_binary(p: &std::path::Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(p).is_ok_and(|m| {
            m.is_file() && m.mode() & 0o111 != 0 && m.mode() & 0o022 == 0 && m.uid() == 0
        })
    }
    #[cfg(not(unix))]
    {
        let _ = p;
        false
    }
}

/// A launch ready to confirm.
#[derive(Debug)]
pub struct LaunchPlan {
    /// The binary.
    pub browser: Found,
    /// Its `--version` line.
    pub version: String,
    /// The program started (`setpriv`, or the browser).
    pub program: PathBuf,
    /// Its arguments, exactly.
    pub args: Vec<OsString>,
    /// The prepared profile (a throwaway one is removed with the plan).
    pub profile: Prepared,
    /// Kept (`project`) or throwaway.
    pub profile_mode: ProfileMode,
    /// The listener's port.
    pub port: u16,
    /// The trust line.
    pub trust: String,
    /// The scope line.
    pub scope: String,
    /// Warning lines (branded build, newer than tested, launcher bypassed,
    /// settings reset, empty scope).
    pub warnings: Vec<String>,
    /// The `Extension` line: Hexglass and its control channel, or why not.
    pub extension: String,
    /// Hexglass is installed in the profile and named in the argv (the
    /// caller keeps the bridge only then).
    pub extension_loaded: bool,
    /// Each allowed user extension (BX-E): copied and named in the argv,
    /// or why not.
    pub user_extensions: Vec<UserExtResult>,
}

impl LaunchPlan {
    /// The argv as one shell-quoted line (shown in full, never cut).
    pub fn argv_display(&self) -> String {
        args::display(&self.program, &self.args)
    }

    /// The argv for the confirm dialog with Hexglass's flags as one group
    /// (`docs/ux/browser.md`, "Hexglass flags as one group"): presentation
    /// only, the guard checked [`Self::args`] whole.
    pub fn argv_grouped(&self) -> args::GroupedArgv {
        let group = if self.extension_loaded {
            args::hexglass_group(&self.profile.path, &self.args)
        } else {
            None
        };
        args::display_grouped(&self.program, &self.args, group)
    }

    /// The `Browser` line: path and version.
    pub fn browser_line(&self) -> String {
        format!("{} · {}", self.browser.path.display(), self.version)
    }

    /// The `Profile` line.
    pub fn profile_line(&self) -> String {
        match self.profile_mode {
            ProfileMode::Project => {
                format!("{} · kept with the project", self.profile.path.display())
            }
            ProfileMode::Throwaway => format!(
                "{} · throwaway, removed when the browser closes",
                self.profile.path.display()
            ),
        }
    }

    /// The user extensions named in the argv (the `ext n` chip).
    pub fn user_loaded(&self) -> usize {
        self.user_extensions
            .iter()
            .filter(|(_, r)| r.is_ok())
            .count()
    }

    /// Starts exactly the planned argv (a tracked child, its own process
    /// group). Must be called from an async task, not the blocking pool:
    /// `setpriv`'s parent-death signal follows the spawning thread.
    pub fn spawn(&self) -> std::io::Result<Running> {
        process::spawn(&LaunchSpec {
            program: self.program.clone(),
            args: self.args.clone(),
            tmpdir: self.profile.browser_tmp(),
        })
    }
}

/// Builds the plan, or the one-line reason it cannot be built (no browser,
/// a confined build, no display, root, too old, a refused extra flag, a
/// profile in use).
pub async fn plan(input: PlanInput) -> Result<LaunchPlan, String> {
    let PlanInput {
        settings,
        project,
        env,
        port,
        pin,
        ca_name,
        scope_empty,
        include_rules,
        exclude_rules,
        start_url,
        upstream_unverified,
        bridge,
        user_extensions,
    } = input;
    super::guard::check_extra_flags(&settings.extra_flags)?;
    if settings.extension {
        super::guard::check_extra_flags_with_extension(&settings.extra_flags)?;
    }
    super::guard::check_extra_features(&settings.extra_disable_features)?;
    let binary = settings.binary.clone();
    let env2 = env.clone();
    let found = tokio::task::spawn_blocking(move || locate::locate(&binary, &env2))
        .await
        .map_err(|e| format!("browser search failed: {e}"))?
        .map_err(|u| u.reason())?;
    let version = locate::version(&found.path).await.ok_or_else(|| {
        locate::Unavailable::NoVersion {
            path: found.path.clone(),
        }
        .reason()
    })?;
    let major = locate::parse_major(&version).ok_or_else(|| {
        locate::Unavailable::NoVersion {
            path: found.path.clone(),
        }
        .reason()
    })?;
    let mut warnings = Vec::new();
    if let Build::Branded(name) = found.build {
        warnings.push(locate::branded_warning(name));
    }
    if let Some(note) = locate::check_version(major).map_err(|u| u.reason())? {
        warnings.push(note);
    }
    if let Some(script) = &found.via_launcher {
        warnings.push(format!(
            "{} is a launcher script that adds flags of its own; HEXE starts the browser \
             binary directly",
            script.display()
        ));
    }
    let mode = settings.profile;
    let prepared = tokio::task::spawn_blocking(move || match mode {
        ProfileMode::Project => profile::prepare_project(&project),
        ProfileMode::Throwaway => profile::prepare_throwaway(),
    })
    .await
    .map_err(|e| format!("profile setup failed: {e}"))?
    .map_err(|e| e.to_string())?;
    match prepared.reset {
        0 => {}
        1 => warnings.push("reset 1 browser setting HEXE keeps off".to_owned()),
        n => warnings.push(format!("reset {n} browser settings HEXE keeps off")),
    }
    if upstream_unverified {
        warnings.push(UPSTREAM_UNVERIFIED.to_owned());
    }
    // QA-2904: exclude rules bind the browser whatever the switch says.
    let excluded = exclude_rules > 0;
    if scope_empty {
        warnings.push(scope_empty_warning(excluded));
    }
    let (extension, bridge_port) =
        install_extension(&settings, &found.build, bridge, &prepared.path).await;
    let user_results = install_user_extensions(&found.build, &prepared.path, user_extensions).await;
    let user_loaded: Vec<String> = user_results
        .iter()
        .filter(|(_, r)| r.is_ok())
        .map(|(n, _)| n.clone())
        .collect();
    let setpriv = find_setpriv();
    let spec = ArgsSpec {
        profile: prepared.path.clone(),
        port,
        pin,
        extra_flags: settings.extra_flags.clone(),
        extra_disable_features: settings.extra_disable_features.clone(),
        start_url: if start_url.is_empty() {
            START_URL.to_owned()
        } else {
            start_url
        },
        bridge_port,
        user_extensions: user_loaded,
    };
    let (program, args) = match args::command_line(&found.path, setpriv.as_deref(), &spec) {
        Ok(cl) => cl,
        Err(why) => {
            // No launch: the bridge.json just written holds a dead secret.
            let profile = prepared.path.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let _ = extension::remove_bridge_file(&profile);
                let _ = user_ext::remove_all(&profile);
            })
            .await;
            return Err(why);
        }
    };
    let scope = if scope_empty && excluded {
        "no scope set · everything but excluded hosts is proxied and recorded (add a scope \
         rule to narrow it)"
            .to_owned()
    } else if scope_empty {
        "no scope set · everything is proxied and recorded (add a scope rule to narrow it)"
            .to_owned()
    } else if settings.block_out_of_scope {
        format!(
            "refused ({include_rules} include rule{})",
            if include_rules == 1 { "" } else { "s" }
        )
    } else {
        let excludes = if excluded {
            " · excluded hosts are refused"
        } else {
            ""
        };
        format!(
            "allowed, not held (the default; Settings › Browser › Refuse out of scope refuses \
             them){excludes}"
        )
    };
    Ok(LaunchPlan {
        browser: found,
        version,
        program,
        args,
        profile: prepared,
        profile_mode: mode,
        port,
        trust: format!(
            "the project's CA ({ca_name}), in this profile only (key pin) · Chromium shows a \
             flag warning bar"
        ),
        scope,
        warnings,
        extension,
        extension_loaded: bridge_port.is_some(),
        user_extensions: user_results,
    })
}

/// The `Extension` reason for user extensions on Google Chrome (D12).
pub const USER_EXT_ON_CHROME: &str = "unavailable on Chrome (ignores --load-extension)";

/// Copies the allowed user extensions into the profile (BX-E), or removes
/// old copies when none are allowed or the build cannot load them.
async fn install_user_extensions(
    build: &Build,
    profile: &std::path::Path,
    list: Vec<user_ext::ToLoad>,
) -> Vec<UserExtResult> {
    let unusable = if *build == Build::Branded("Google Chrome") {
        Some(USER_EXT_ON_CHROME.to_owned())
    } else if user_ext::dir(profile).to_string_lossy().contains(',') {
        Some("the profile path contains a comma".to_owned())
    } else {
        None
    };
    let profile = profile.to_path_buf();
    tokio::task::spawn_blocking(move || match unusable {
        Some(why) => {
            let _ = user_ext::remove_all(&profile);
            list.into_iter()
                .map(|t| (t.name, Err(user_ext::Refusal::Io(why.clone()))))
                .collect()
        }
        None => user_ext::install(&profile, &list),
    })
    .await
    .unwrap_or_default()
}

/// Writes Hexglass into the profile when it is on and can load; the
/// `Extension` line and the bridge port for the argv (`None`: not loaded,
/// and a stale copy with an old secret is removed).
async fn install_extension(
    settings: &BrowserSettings,
    build: &Build,
    bridge: Option<BridgeSeed>,
    profile: &std::path::Path,
) -> (String, Option<u16>) {
    let refused = if !settings.extension {
        Some(EXTENSION_OFF.to_owned())
    } else if *build == Build::Branded("Google Chrome") {
        Some(EXTENSION_ON_CHROME.to_owned())
    } else if bridge.is_none() {
        Some(EXTENSION_NO_BRIDGE.to_owned())
    } else if extension::dir(profile).to_string_lossy().contains(',') {
        Some("unavailable · the profile path contains a comma".to_owned())
    } else {
        None
    };
    let profile = profile.to_path_buf();
    let (Some(seed), None) = (bridge, &refused) else {
        let _ = tokio::task::spawn_blocking(move || {
            let dir = extension::dir(&profile);
            if std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
                let _ = std::fs::remove_dir_all(&dir);
            }
        })
        .await;
        return (refused.unwrap_or_default(), None);
    };
    let port = seed.port;
    let written = tokio::task::spawn_blocking(move || {
        extension::install(&profile, port, &seed.secret, &seed.shortcuts)
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r.map_err(|e| e.to_string()));
    match written {
        Ok(_) => (
            format!(
                "{} {} · channel 127.0.0.1:{port}",
                extension::NAME,
                extension::VERSION
            ),
            Some(port),
        ),
        Err(e) => (format!("unavailable · could not write it: {e}"), None),
    }
}

#[cfg(all(test, unix))]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    /// A fake browser on a private `PATH` that answers `--version`.
    fn fake(dir: &std::path::Path, version: &str) -> Env {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join("chromium");
        std::fs::write(&p, format!("#!/bin/sh\necho '{version}'\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        Env {
            path: Some(dir.as_os_str().to_owned()),
            has_display: true,
            is_root: false,
            home: None,
        }
    }

    fn input(env: Env, project: ProjectDir, settings: BrowserSettings) -> PlanInput {
        PlanInput {
            settings,
            project,
            env,
            port: 41873,
            pin: "q83vEjRWeJA=".into(),
            ca_name: "HEXE CA 1a2b3c4d".into(),
            scope_empty: true,
            include_rules: 0,
            exclude_rules: 0,
            start_url: String::new(),
            upstream_unverified: false,
            bridge: None,
            user_extensions: Vec::new(),
        }
    }

    fn seed() -> BridgeSeed {
        BridgeSeed {
            port: 42001,
            secret: Secret::from_bytes([3; 32]),
            shortcuts: extension::Shortcuts::default(),
        }
    }

    /// Hexglass (`docs/design/hexglass.md` §4): on by default, written into
    /// the profile with `bridge.json`, the pair and the bypass in the argv.
    #[tokio::test]
    async fn the_extension_is_installed_and_named() {
        assert!(BrowserSettings::default().extension);
        let bin = tempfile::tempdir().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let env = fake(bin.path(), "Chromium 156.0.1.2");
        let mut i = input(env, project(&tmp), BrowserSettings::default());
        i.bridge = Some(seed());
        let p = plan(i).await.unwrap();
        assert!(p.extension_loaded);
        assert_eq!(p.extension, "Hexglass 0.1 · channel 127.0.0.1:42001");
        let dir = p.profile.path.join("hexglass");
        let argv = p.argv_display();
        assert!(
            argv.contains(&format!("--load-extension={}", dir.display())),
            "{argv}"
        );
        assert!(
            argv.contains("'--proxy-bypass-list=<-loopback>;127.0.0.1:42001'"),
            "{argv}"
        );
        assert!(!argv.contains("--disable-extensions "), "{argv}");
        let bridge = std::fs::read_to_string(dir.join("bridge.json")).unwrap();
        assert!(bridge.contains("42001") && bridge.contains(&"03".repeat(32)));
        assert!(dir.join("manifest.json").is_file());
    }

    /// `[browser] extension = false`: Q10's argv, no files, a stale copy
    /// (with an old secret) removed.
    #[tokio::test]
    async fn extension_off_is_q10s_argv() {
        let bin = tempfile::tempdir().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let env = fake(bin.path(), "Chromium 156.0.1.2");
        let proj = project(&tmp);
        let mut i = input(env.clone(), proj.clone(), BrowserSettings::default());
        i.bridge = Some(seed());
        let on = plan(i).await.unwrap();
        let dir = on.profile.path.join("hexglass");
        assert!(dir.join("bridge.json").is_file());
        drop(on);
        let off = BrowserSettings {
            extension: false,
            ..BrowserSettings::default()
        };
        let mut i = input(env.clone(), proj.clone(), off);
        i.bridge = Some(seed());
        let p = plan(i).await.unwrap();
        assert!(!p.extension_loaded);
        assert_eq!(p.extension, EXTENSION_OFF);
        let argv = p.argv_display();
        assert!(argv.contains(" --disable-extensions "), "{argv}");
        assert!(
            argv.contains("'--proxy-bypass-list=<-loopback>' "),
            "{argv}"
        );
        assert!(!argv.contains("hexglass"), "{argv}");
        assert!(!dir.exists(), "the stale copy and its secret are gone");
        // No bridge (it did not start): the same argv, and the line says why.
        let mut i = input(env, proj, BrowserSettings::default());
        i.bridge = None;
        let p = plan(i).await.unwrap();
        assert!(!p.extension_loaded);
        assert_eq!(p.extension, EXTENSION_NO_BRIDGE);
        assert!(!p.argv_display().contains("hexglass"));
    }

    /// D12: Google Chrome ignores `--load-extension`; it starts without it
    /// and the line says so.
    #[tokio::test]
    async fn google_chrome_says_why_there_is_no_extension() {
        use std::os::unix::fs::PermissionsExt;
        let bin = tempfile::tempdir().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let chrome = bin.path().join("google-chrome");
        std::fs::write(&chrome, "#!/bin/sh\necho 'Google Chrome 156.0.1.2'\n").unwrap();
        std::fs::set_permissions(&chrome, std::fs::Permissions::from_mode(0o755)).unwrap();
        let env = Env {
            path: Some(bin.path().as_os_str().to_owned()),
            has_display: true,
            is_root: false,
            home: None,
        };
        let mut i = input(env, project(&tmp), BrowserSettings::default());
        i.bridge = Some(seed());
        let p = plan(i).await.unwrap();
        assert_eq!(p.browser.build, Build::Branded("Google Chrome"));
        assert!(!p.extension_loaded);
        assert_eq!(p.extension, EXTENSION_ON_CHROME);
        assert!(p.argv_display().contains(" --disable-extensions "));
    }

    /// BX-E: an allowed user extension is copied into the profile and
    /// shares Hexglass's one pair; one whose files changed since it was
    /// allowed is not loaded; Google Chrome loads none.
    #[tokio::test]
    async fn allowed_user_extensions_are_copied_and_named_with_hexglass() {
        let bin = tempfile::tempdir().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let ext = tempfile::tempdir().unwrap();
        std::fs::write(
            ext.path().join("manifest.json"),
            r#"{"manifest_version":3,"name":"a","version":"1"}"#,
        )
        .unwrap();
        let hash = user_ext::inspect(ext.path()).unwrap().hash;
        let ok = user_ext::ToLoad {
            name: "a".into(),
            source: ext.path().to_path_buf(),
            fingerprint: user_ext::fingerprint(ext.path(), &hash),
        };
        let stale = user_ext::ToLoad {
            name: "b".into(),
            fingerprint: "0".repeat(64),
            ..ok.clone()
        };
        let env = fake(bin.path(), "Chromium 156.0.1.2");
        let mut i = input(env, project(&tmp), BrowserSettings::default());
        i.bridge = Some(seed());
        i.user_extensions = vec![ok.clone(), stale];
        let p = plan(i).await.unwrap();
        assert_eq!(p.user_loaded(), 1);
        assert!(p.user_extensions[0].1.is_ok());
        assert_eq!(p.user_extensions[1].1, Err(user_ext::Refusal::Changed));
        let copy = user_ext::loaded_dir(&p.profile.path, "a");
        assert!(copy.join("manifest.json").is_file());
        let list = format!(
            "{},{}",
            p.profile.path.join("hexglass").display(),
            copy.display()
        );
        let a: Vec<String> = p
            .args
            .iter()
            .map(|x| x.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            a.iter()
                .filter(|x| x.starts_with("--load-extension"))
                .collect::<Vec<_>>(),
            [&format!("--load-extension={list}")]
        );
        assert_eq!(
            a.iter()
                .filter(|x| x.starts_with("--disable-extensions-except"))
                .collect::<Vec<_>>(),
            [&format!("--disable-extensions-except={list}")]
        );
        // The Hexglass group still forms.
        assert!(p.argv_grouped().group.is_some());

        // Google Chrome: none loaded, the reason given, the copies gone.
        use std::os::unix::fs::PermissionsExt;
        let chrome = bin.path().join("google-chrome");
        std::fs::write(&chrome, "#!/bin/sh\necho 'Google Chrome 156.0.1.2'\n").unwrap();
        std::fs::set_permissions(&chrome, std::fs::Permissions::from_mode(0o755)).unwrap();
        let env = Env {
            path: Some(bin.path().as_os_str().to_owned()),
            has_display: true,
            is_root: false,
            home: None,
        };
        let settings = BrowserSettings {
            binary: chrome.display().to_string(),
            ..BrowserSettings::default()
        };
        let mut i = input(env, project(&tmp), settings);
        i.user_extensions = vec![ok];
        let p = plan(i).await.unwrap();
        assert_eq!(p.user_loaded(), 0);
        assert!(!p.argv_display().contains("--load-extension"));
        assert!(!user_ext::dir(&p.profile.path).exists());
    }

    /// QA-1773: with upstream verification off the dialog says so.
    #[tokio::test]
    async fn unverified_upstream_tls_is_a_warning() {
        let bin = tempfile::tempdir().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let env = fake(bin.path(), "Chromium 156.0.1.2");
        let mut i = input(env, project(&tmp), BrowserSettings::default());
        i.upstream_unverified = true;
        let plan = plan(i).await.unwrap();
        assert!(plan.warnings.iter().any(|w| w == UPSTREAM_UNVERIFIED));
    }

    /// QA-1774: `setpriv` comes from a fixed system path, never `PATH`: a
    /// planted one first on `PATH` is not what runs.
    #[tokio::test]
    async fn setpriv_is_never_taken_from_path() {
        use std::os::unix::fs::PermissionsExt;
        let bin = tempfile::tempdir().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let env = fake(bin.path(), "Chromium 156.0.1.2");
        let planted = bin.path().join("setpriv");
        std::fs::write(&planted, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&planted, std::fs::Permissions::from_mode(0o755)).unwrap();
        let plan = plan(input(env, project(&tmp), BrowserSettings::default()))
            .await
            .unwrap();
        assert_ne!(plan.program, planted, "never the PATH one");
        assert!(
            plan.program == plan.browser.path
                || SETPRIV_PATHS
                    .iter()
                    .any(|p| plan.program == PathBuf::from(p)),
            "{}",
            plan.program.display()
        );
        assert!(find_setpriv().is_none_or(|p| SETPRIV_PATHS.iter().any(|s| p == PathBuf::from(s))));
    }

    fn project(tmp: &tempfile::TempDir) -> ProjectDir {
        let p = ProjectDir::new(tmp.path().join("proj"));
        std::fs::create_dir_all(p.path()).unwrap();
        p
    }

    #[tokio::test]
    async fn a_plan_names_everything_the_dialog_shows() {
        let bin = tempfile::tempdir().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let env = fake(bin.path(), "Chromium 156.0.8078.79 built on Debian");
        let plan = plan(input(env, project(&tmp), BrowserSettings::default()))
            .await
            .unwrap();
        assert_eq!(plan.version, "Chromium 156.0.8078.79 built on Debian");
        assert_eq!(plan.port, 41873);
        let argv = plan.argv_display();
        assert!(
            argv.contains("--proxy-server=http://127.0.0.1:41873"),
            "{argv}"
        );
        assert!(argv.contains("--ignore-certificate-errors-spki-list=q83vEjRWeJA="));
        assert!(argv.contains(&format!("--user-data-dir={}", plan.profile.path.display())));
        assert!(argv.ends_with(START_URL));
        assert!(!argv.contains("--no-sandbox"));
        assert!(plan.profile_line().contains("kept with the project"));
        assert!(plan
            .warnings
            .iter()
            .any(|w| w.starts_with("No scope · everything this browser asks for is proxied")));
        assert!(plan.scope.contains("everything is proxied and recorded"));
        assert!(plan.trust.contains("key pin"));
        // The profile was prepared and seeded under the project.
        assert!(plan.profile.path.join("Default/Preferences").is_file());
    }

    #[tokio::test]
    async fn refusals_are_one_line_reasons() {
        let bin = tempfile::tempdir().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let env = fake(bin.path(), "Chromium 120.0.1.2");
        let err = plan(input(
            env.clone(),
            project(&tmp),
            BrowserSettings::default(),
        ))
        .await
        .unwrap_err();
        assert!(err.contains("too old"), "{err}");
        let env = fake(bin.path(), "Chromium 156.0.1.2");
        let settings = BrowserSettings {
            extra_flags: vec!["--no-sandbox".into()],
            ..BrowserSettings::default()
        };
        let err = plan(input(env.clone(), project(&tmp), settings))
            .await
            .unwrap_err();
        assert!(err.contains("--no-sandbox is refused"), "{err}");
        let no_display = Env {
            has_display: false,
            ..env
        };
        let err = plan(input(no_display, project(&tmp), BrowserSettings::default()))
            .await
            .unwrap_err();
        assert!(err.contains("No display"), "{err}");
        let empty = Env {
            path: Some(tmp.path().as_os_str().to_owned()),
            has_display: true,
            ..Env::default()
        };
        let err = plan(input(empty, project(&tmp), BrowserSettings::default()))
            .await
            .unwrap_err();
        assert!(err.starts_with("No Chromium found"), "{err}");
    }

    #[tokio::test]
    async fn newer_and_throwaway_are_named() {
        let bin = tempfile::tempdir().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let env = fake(bin.path(), "Chromium 999.0.0.1");
        let settings = BrowserSettings {
            profile: ProfileMode::Throwaway,
            block_out_of_scope: true,
            ..BrowserSettings::default()
        };
        let mut i = input(env, project(&tmp), settings);
        i.scope_empty = false;
        i.include_rules = 3;
        let plan = plan(i).await.unwrap();
        assert!(plan
            .warnings
            .iter()
            .any(|w| w.starts_with("newer than tested")));
        assert!(plan.profile_line().contains("throwaway"));
        assert_eq!(plan.scope, "refused (3 include rules)");
        let path = plan.profile.path.clone();
        assert!(path.exists());
        drop(plan);
        assert!(!path.exists(), "a throwaway profile goes with its plan");
    }

    /// Playtest B2: refusing out of scope is an opt-in. With the default
    /// settings and a scope set, the dialog says sites outside it load and
    /// names the switch. Excluded hosts are refused either way (QA-2904)
    /// and the plan says so. An explicit `true` refuses as before.
    #[tokio::test]
    async fn out_of_scope_is_allowed_by_default_and_the_plan_says_so() {
        assert!(!BrowserSettings::default().block_out_of_scope);
        let bin = tempfile::tempdir().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let env = fake(bin.path(), "Chromium 156.0.1.2");
        let mut i = input(env, project(&tmp), BrowserSettings::default());
        i.scope_empty = false;
        i.include_rules = 2;
        let p = plan(i).await.unwrap();
        assert!(p.scope.starts_with("allowed, not held"), "{}", p.scope);
        assert!(p.scope.contains("Refuse out of scope"), "{}", p.scope);
        assert!(!p.scope.contains("excluded"), "{}", p.scope);

        // A scope with exclude rules, default: the excluded hosts are
        // named as refused.
        let tmp = tempfile::tempdir().unwrap();
        let env = fake(bin.path(), "Chromium 156.0.1.2");
        let mut i = input(env, project(&tmp), BrowserSettings::default());
        i.scope_empty = false;
        i.include_rules = 2;
        i.exclude_rules = 1;
        let p = plan(i).await.unwrap();
        assert!(p.scope.starts_with("allowed, not held"), "{}", p.scope);
        assert!(
            p.scope.ends_with("· excluded hosts are refused"),
            "{}",
            p.scope
        );

        // No scope, exclude rules set, default: they are refused, and the
        // plan and its warning say so.
        let tmp = tempfile::tempdir().unwrap();
        let env = fake(bin.path(), "Chromium 156.0.1.2");
        let mut i = input(env, project(&tmp), BrowserSettings::default());
        i.exclude_rules = 2;
        let p = plan(i).await.unwrap();
        assert!(
            p.scope.contains("everything but excluded hosts"),
            "{}",
            p.scope
        );
        assert!(p.warnings.iter().any(|w| w.contains("except excluded")));

        // The opt-in.
        let tmp = tempfile::tempdir().unwrap();
        let env = fake(bin.path(), "Chromium 156.0.1.2");
        let on = BrowserSettings {
            block_out_of_scope: true,
            ..BrowserSettings::default()
        };
        let mut i = input(env, project(&tmp), on);
        i.exclude_rules = 2;
        let p = plan(i).await.unwrap();
        assert!(p.scope.contains("everything but excluded hosts"));
    }
}
