//! The managed browser's profile (note §7): where it lives, its seed and
//! its cleanup.
//!
//! - `[browser] profile = "project"` (default): `<project>/browser/profile`,
//!   0700, kept with the project (logins and cookies are engagement data;
//!   a temporary project's profile goes with the project).
//! - `"throwaway"`: a fresh 0700 directory per launch,
//!   `<base>/hexe-browser-<pid>-<random>`, removed when the browser exits;
//!   [`sweep`] removes those a crash left behind (as R5 does).
//!
//! **Seeding.** `Default/Preferences` and `Local State` are written on
//! creation and **re-asserted before every launch** (read, set HEXE's keys,
//! keep every other key, write atomically; the browser is not running
//! then). [`Prepared::reset`] counts the keys that had been changed in the
//! browser's own settings and were switched back, so the confirm dialog can
//! say `reset 1 browser setting`. On Chromium 156 (Linux) every key below
//! survives a run unchanged, the seeded default search engine becomes the
//! default (`default_search_provider.guid` names it) and no integrity check
//! resets them (checked 2026-11-18).
//!
//! A stale `SingletonLock` (its process gone) is removed before launch; a
//! live one refuses the launch with the pid.
//!
//! Everything here blocks: run it off the UI thread.

use std::io;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use super::START_URL;
use crate::project::{fsutil, ProjectDir};

/// Throwaway profile directory name prefix.
pub const THROWAWAY_PREFIX: &str = "hexe-browser-";

/// Longest Unix-socket path Chromium's singleton may need (R5 QA-540).
pub const MAX_SOCKET_PATH: usize = 104;

/// Largest `Preferences` / `Local State` read back (Chromium keeps them
/// small; a bigger file is replaced, not parsed).
const MAX_PREFS: u64 = 16 * 1024 * 1024;

/// The "no search engine" provider every typed word goes to.
pub const SEARCH_URL: &str = "http://hexe/search?q={searchTerms}";

/// HEXE's keys in `Default/Preferences` (note §7), as `(dotted path,
/// value)`. `<P>` in a value is replaced by the profile path.
pub fn preferences(profile: &Path) -> Vec<(&'static str, Value)> {
    let downloads = profile.join("downloads").to_string_lossy().into_owned();
    vec![
        ("search.suggest_enabled", json!(false)),
        ("net.network_prediction_options", json!(2)),
        ("alternate_error_pages.enabled", json!(false)),
        ("net.quic_allowed", json!(false)),
        ("enable_a_ping", json!(false)),
        ("browser.promotions_enabled", json!(false)),
        ("homepage", json!(START_URL)),
        ("homepage_is_newtabpage", json!(false)),
        ("session.restore_on_startup", json!(4)),
        ("session.startup_urls", json!([START_URL])),
        ("download.prompt_for_download", json!(true)),
        ("download.default_directory", json!(downloads)),
        ("safebrowsing.enabled", json!(false)),
        ("safebrowsing.enhanced", json!(false)),
        ("signin.allowed", json!(false)),
        ("signin.allowed_on_next_startup", json!(false)),
        ("translate.enabled", json!(false)),
        ("spellcheck.use_spelling_service", json!(false)),
        ("credentials_enable_service", json!(false)),
        ("profile.password_manager_leak_detection", json!(false)),
        ("autofill.profile_enabled", json!(false)),
        ("autofill.credit_card_enabled", json!(false)),
        // A profile preference, not a Local State one; on Chromium 156 it is
        // the only working switch: `--force-webrtc-ip-handling-policy` alone
        // still let a page send STUN over UDP around the proxy (QA-1766,
        // measured by `b_webrtc_sends_no_udp_around_the_proxy`).
        (
            "webrtc.ip_handling_policy",
            json!("disable_non_proxied_udp"),
        ),
        (
            "default_search_provider_data.template_url_data.short_name",
            json!("HEXE (no search)"),
        ),
        (
            "default_search_provider_data.template_url_data.keyword",
            json!("hexe"),
        ),
        (
            "default_search_provider_data.template_url_data.url",
            json!(SEARCH_URL),
        ),
        (
            "default_search_provider_data.template_url_data.suggestions_url",
            json!(""),
        ),
        (
            "default_search_provider_data.template_url_data.safe_for_autoreplace",
            json!(false),
        ),
        (
            "default_search_provider_data.template_url_data.prepopulate_id",
            json!(0),
        ),
        (
            "default_search_provider_data.template_url_data.input_encodings",
            json!(["UTF-8"]),
        ),
    ]
}

/// HEXE's keys in `Local State` (note §7).
///
/// QA-1772: the experiments a user switched on at `chrome://flags` live in
/// `browser.enabled_labs_experiments` and are applied as command-line
/// switches at the next start — a flag set there (a proxy bypass, forced
/// QUIC, a DNS-over-HTTPS server, an insecure-origin list) would undo what
/// the guarded argv sets. They are cleared before every launch, as are the
/// per-origin lists flags write next to them; a cleared entry counts as a
/// reset browser setting.
pub fn local_state() -> Vec<(&'static str, Value)> {
    vec![
        ("dns_over_https.mode", json!("off")),
        ("async_dns.enabled", json!(false)),
        ("user_experience_metrics.reporting_enabled", json!(false)),
        ("background_mode.enabled", json!(false)),
        ("browser.enabled_labs_experiments", json!([])),
        ("browser.enabled_labs_experiments_origin_lists", json!({})),
    ]
}

/// A profile ready for one launch.
#[derive(Debug)]
pub struct Prepared {
    /// The `--user-data-dir`.
    pub path: PathBuf,
    /// Set for a throwaway profile: removed when dropped.
    pub temp: Option<tempfile::TempDir>,
    /// HEXE settings the user had changed in the browser, switched back.
    pub reset: usize,
}

/// What Chromium appends to `TMPDIR` for its singleton socket
/// (`/.org.chromium.Chromium.XXXXXX/SingletonSocket`).
const TMP_SOCKET_SUFFIX: usize = 46;

impl Prepared {
    /// The browser's `TMPDIR`: inside the profile (R5 QA-544) when the
    /// singleton socket Chromium makes there still fits a Unix socket path,
    /// else the shortest system temp base.
    pub fn browser_tmp(&self) -> PathBuf {
        let inside = self.path.join("tmp");
        if inside.as_os_str().len() + TMP_SOCKET_SUFFIX <= MAX_SOCKET_PATH {
            inside
        } else {
            base_dir()
        }
    }
}

/// Why a profile could not be prepared.
#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    /// Another browser runs with it.
    #[error("the browser profile is in use by process {pid}; close that browser first")]
    InUse {
        /// The process holding `SingletonLock`.
        pid: u32,
    },
    /// The singleton socket would not fit a Unix socket path (QA-540).
    #[error(
        "profile path too long for Chromium ({len} > {MAX_SOCKET_PATH} bytes); \
         use a project with a shorter path or [browser] profile = \"throwaway\""
    )]
    TooLong {
        /// The socket path length.
        len: usize,
    },
    /// I/O.
    #[error("{what} {}: {source}", path.display())]
    Io {
        /// What was being done.
        what: &'static str,
        /// Where.
        path: PathBuf,
        /// The OS error.
        #[source]
        source: io::Error,
    },
}

fn io_err(what: &'static str, path: &Path) -> impl FnOnce(io::Error) -> ProfileError {
    let path = path.to_path_buf();
    move |source| ProfileError::Io { what, path, source }
}

/// Prepares the kept profile of `project`.
pub fn prepare_project(project: &ProjectDir) -> Result<Prepared, ProfileError> {
    let path = project.browser_profile_dir();
    fsutil::create_private_dir_all(&path).map_err(io_err("cannot create", &path))?;
    for d in [project.browser_dir(), path.clone()] {
        super::check_real_dir(&d).map_err(io_err("refusing", &d))?;
        tighten(&d);
    }
    let reset = finish(&path)?;
    Ok(Prepared {
        path,
        temp: None,
        reset,
    })
}

/// Prepares a throwaway profile in `parent` (normally [`base_dir`]).
pub fn prepare_throwaway_in(parent: &Path) -> Result<Prepared, ProfileError> {
    let temp = tempfile::Builder::new()
        .prefix(&format!("{THROWAWAY_PREFIX}{}-", std::process::id()))
        .tempdir_in(parent)
        .map_err(io_err("cannot create a profile in", parent))?;
    let path = temp.path().to_path_buf();
    tighten(&path);
    finish(&path)?;
    Ok(Prepared {
        path,
        temp: Some(temp),
        reset: 0,
    })
}

/// Prepares a throwaway profile in the shortest usable temp base.
pub fn prepare_throwaway() -> Result<Prepared, ProfileError> {
    prepare_throwaway_in(&base_dir())
}

/// The common part: socket-path cap, singleton lock, seed, sub-directories.
fn finish(path: &Path) -> Result<usize, ProfileError> {
    let len = path.join("SingletonSocket").as_os_str().len();
    if len > MAX_SOCKET_PATH {
        return Err(ProfileError::TooLong { len });
    }
    clear_stale_singleton(path)?;
    for sub in ["Default", "tmp", "downloads"] {
        let d = path.join(sub);
        fsutil::create_private_dir_all(&d).map_err(io_err("cannot create", &d))?;
        super::check_real_dir(&d).map_err(io_err("refusing", &d))?;
    }
    let prefs = path.join("Default").join("Preferences");
    let mut reset = seed_file(&prefs, &preferences(path))?;
    reset += seed_file(&path.join("Local State"), &local_state())?;
    Ok(reset)
}

/// Reads `file` (a JSON object; anything else counts as empty), sets each
/// `(path, value)`, keeps every other key, writes it back atomically (0600).
/// Returns how many of the keys existed with another value.
pub fn seed_file(file: &Path, keys: &[(&str, Value)]) -> Result<usize, ProfileError> {
    let mut root = match fsutil::read_bounded(file, MAX_PREFS) {
        Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
            Ok(Value::Object(m)) => m,
            _ => Map::new(),
        },
        Err(_) => Map::new(),
    };
    let mut reset = 0;
    for (path, value) in keys {
        if set_path(&mut root, path, value.clone()) {
            reset += 1;
        }
    }
    let bytes = serde_json::to_vec(&Value::Object(root)).map_err(|e| ProfileError::Io {
        what: "cannot encode",
        path: file.to_path_buf(),
        source: io::Error::other(e),
    })?;
    fsutil::write_atomic(file, &bytes).map_err(io_err("cannot write", file))?;
    Ok(reset)
}

/// Sets dotted `path` in `root` to `value`, creating objects on the way
/// (a non-object in the way is replaced). True if a different value was
/// there.
fn set_path(root: &mut Map<String, Value>, path: &str, value: Value) -> bool {
    let mut parts = path.split('.').peekable();
    let mut cur = root;
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            let old = cur.insert(part.to_owned(), value.clone());
            return old.is_some_and(|o| o != value);
        }
        let slot = cur
            .entry(part.to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        if !slot.is_object() {
            *slot = Value::Object(Map::new());
        }
        let Some(next) = slot.as_object_mut() else {
            return false;
        };
        cur = next;
    }
    false
}

/// Removes `SingletonLock`/`Socket`/`Cookie` when their process is gone;
/// refuses when it runs. On Linux the lock is a symlink to `<host>-<pid>`.
fn clear_stale_singleton(path: &Path) -> Result<(), ProfileError> {
    let lock = path.join("SingletonLock");
    let Ok(target) = std::fs::read_link(&lock) else {
        // No lock (or not a symlink: not Chromium's; leave it be unless it
        // is a plain file, which no live browser leaves).
        if std::fs::symlink_metadata(&lock).is_ok_and(|m| m.is_file()) {
            let _ = std::fs::remove_file(&lock);
        }
        return Ok(());
    };
    let text = target.to_string_lossy();
    if let Some((host, pid)) = text.rsplit_once('-') {
        if let Ok(pid) = pid.parse::<u32>() {
            if host == hostname() && process_alive(pid) {
                return Err(ProfileError::InUse { pid });
            }
        }
    }
    for name in ["SingletonLock", "SingletonSocket", "SingletonCookie"] {
        let _ = std::fs::remove_file(path.join(name));
    }
    Ok(())
}

/// This machine's host name (Linux: `/proc/sys/kernel/hostname`).
fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|s| s.trim().to_owned())
        .unwrap_or_default()
}

/// True if `pid` runs (Linux: `/proc/<pid>`; elsewhere assumed running).
fn process_alive(pid: u32) -> bool {
    if cfg!(target_os = "linux") {
        Path::new("/proc").join(pid.to_string()).exists()
    } else {
        true
    }
}

/// Deletes the kept profile of `project` (`browser.reset_profile`; the
/// caller refuses while the browser runs). Missing is fine.
pub fn reset_project(project: &ProjectDir) -> io::Result<()> {
    // Never delete through a symlinked `browser/` (QA-1763).
    match super::check_real_dir(&project.browser_dir()) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        other => other?,
    }
    match std::fs::remove_dir_all(project.browser_profile_dir()) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Makes `dir` owner-only if it is open to others.
fn tighten(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = std::fs::symlink_metadata(dir) {
            if meta.is_dir() && meta.permissions().mode() & 0o077 != 0 {
                let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
            }
        }
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// The shortest existing temp base (R5 QA-540): `$XDG_RUNTIME_DIR`, `/tmp`
/// or the system temp dir.
pub fn base_dir() -> PathBuf {
    let mut v = Vec::new();
    if let Some(x) = std::env::var_os("XDG_RUNTIME_DIR").filter(|x| !x.is_empty()) {
        v.push(PathBuf::from(x));
    }
    #[cfg(unix)]
    v.push(PathBuf::from("/tmp"));
    v.push(std::env::temp_dir());
    v.into_iter()
        .filter(|p| p.is_dir())
        .min_by_key(|p| p.as_os_str().len())
        .unwrap_or_else(std::env::temp_dir)
}

/// The pid in a throwaway profile's name.
pub fn owner_pid(name: &str) -> Option<u32> {
    let rest = name.strip_prefix(THROWAWAY_PREFIX)?;
    let (pid, random) = rest.split_once('-')?;
    if random.is_empty() || pid.is_empty() || !pid.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    pid.parse().ok()
}

/// Removes throwaway profiles in `parent` whose HEXE is gone (owned by this
/// user, not symlinks); returns those removed.
pub fn sweep_in(parent: &Path) -> Vec<PathBuf> {
    let mut removed = Vec::new();
    let Ok(entries) = std::fs::read_dir(parent) else {
        return removed;
    };
    let me = std::process::id();
    for e in entries.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(owner_pid) else {
            continue;
        };
        if pid == me || process_alive(pid) {
            continue;
        }
        let path = e.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_dir() || !owned_by_me(&meta) {
            continue;
        }
        if std::fs::remove_dir_all(&path).is_ok() {
            removed.push(path);
        }
    }
    removed
}

/// [`sweep_in`] the temp base.
pub fn sweep() -> Vec<PathBuf> {
    sweep_in(&base_dir())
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    fn read(p: &Path) -> Value {
        serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
    }

    fn get<'a>(v: &'a Value, path: &str) -> &'a Value {
        path.split('.').fold(v, |v, k| &v[k])
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_profile_or_ca_dir_is_refused_and_never_written() {
        // QA-1763: a project carrying `browser/profile -> <the user's own
        // profile>` (or `browser/ca -> another project's CA`).
        let tmp = tempfile::tempdir().unwrap();
        let own = tmp.path().join("users-own-profile");
        std::fs::create_dir(&own).unwrap();
        let p = ProjectDir::new(tmp.path().join("proj"));
        std::fs::create_dir_all(p.browser_dir()).unwrap();
        std::os::unix::fs::symlink(&own, p.browser_profile_dir()).unwrap();
        let err = prepare_project(&p).unwrap_err().to_string();
        assert!(err.contains("not a plain directory"), "{err}");
        assert_eq!(
            std::fs::read_dir(&own).unwrap().count(),
            0,
            "nothing seeded"
        );

        let other = tmp.path().join("other-ca");
        std::fs::create_dir(&other).unwrap();
        std::os::unix::fs::symlink(&other, p.browser_ca_dir()).unwrap();
        assert!(super::super::trust::load_or_create(&p).is_err());
        assert_eq!(std::fs::read_dir(&other).unwrap().count(), 0, "no CA made");

        // A symlinked `browser/` itself: refused, and reset never deletes
        // through it.
        let q = ProjectDir::new(tmp.path().join("q"));
        std::fs::create_dir(q.path()).unwrap();
        let elsewhere = tmp.path().join("elsewhere");
        std::fs::create_dir_all(elsewhere.join(super::super::PROFILE_DIR)).unwrap();
        std::os::unix::fs::symlink(&elsewhere, q.browser_dir()).unwrap();
        assert!(prepare_project(&q).is_err());
        assert!(reset_project(&q).is_err());
        assert!(elsewhere.join(super::super::PROFILE_DIR).is_dir(), "kept");
        // No `browser/` at all is fine for reset.
        let r = ProjectDir::new(tmp.path().join("r"));
        assert!(reset_project(&r).is_ok());
    }

    #[test]
    fn a_new_project_profile_is_private_and_seeded() {
        let tmp = tempfile::tempdir().unwrap();
        let project = ProjectDir::new(tmp.path().join("p"));
        std::fs::create_dir(project.path()).unwrap();
        let p = prepare_project(&project).unwrap();
        assert_eq!(p.path, project.browser_profile_dir());
        assert_eq!(p.reset, 0);
        assert!(p.temp.is_none());
        let prefs = read(&p.path.join("Default/Preferences"));
        for (k, v) in preferences(&p.path) {
            assert_eq!(get(&prefs, k), &v, "{k}");
        }
        assert_eq!(get(&prefs, "search.suggest_enabled"), &json!(false));
        assert_eq!(
            get(&prefs, "default_search_provider_data.template_url_data.url"),
            &json!(SEARCH_URL)
        );
        let ls = read(&p.path.join("Local State"));
        assert_eq!(get(&ls, "dns_over_https.mode"), &json!("off"));
        assert!(p.browser_tmp().is_dir());
        assert!(p.path.join("downloads").is_dir());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |q: &Path| std::fs::metadata(q).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&p.path), 0o700);
            assert_eq!(mode(&project.browser_dir()), 0o700);
            assert_eq!(mode(&p.path.join("Default/Preferences")), 0o600);
        }
    }

    #[test]
    fn reseeding_keeps_unknown_keys_and_counts_resets() {
        let tmp = tempfile::tempdir().unwrap();
        let project = ProjectDir::new(tmp.path().join("p"));
        std::fs::create_dir(project.path()).unwrap();
        let p = prepare_project(&project).unwrap();
        let file = p.path.join("Default/Preferences");
        // The browser wrote its own keys and the user switched suggestions on.
        let mut v = read(&file);
        v["search"]["suggest_enabled"] = json!(true);
        v["bookmark_bar"] = json!({"show_on_all_tabs": true});
        v["default_search_provider_data"]["template_url_data"]["id"] = json!("18");
        std::fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
        let again = prepare_project(&project).unwrap();
        assert_eq!(again.reset, 1);
        let v = read(&file);
        assert_eq!(get(&v, "search.suggest_enabled"), &json!(false));
        assert_eq!(get(&v, "bookmark_bar.show_on_all_tabs"), &json!(true));
        assert_eq!(
            get(&v, "default_search_provider_data.template_url_data.id"),
            &json!("18")
        );
    }

    /// QA-1772: experiments switched on at `chrome://flags` are cleared
    /// before the next launch and counted as a reset setting; the rest of
    /// `Local State` is kept.
    #[test]
    fn flags_page_experiments_are_cleared() {
        let tmp = tempfile::tempdir().unwrap();
        let project = ProjectDir::new(tmp.path().join("p"));
        std::fs::create_dir(project.path()).unwrap();
        let p = prepare_project(&project).unwrap();
        let file = p.path.join("Local State");
        let mut v = read(&file);
        v["browser"]["enabled_labs_experiments"] = json!(["enable-quic@1", "dns-over-https@1"]);
        v["browser"]["enabled_labs_experiments_origin_lists"] =
            json!({"unsafely-treat-insecure-origin-as-secure": "http://x.test"});
        v["browser"]["window_placement"] = json!({"left": 1});
        std::fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
        let again = prepare_project(&project).unwrap();
        assert_eq!(again.reset, 2);
        let v = read(&file);
        assert_eq!(get(&v, "browser.enabled_labs_experiments"), &json!([]));
        assert_eq!(
            get(&v, "browser.enabled_labs_experiments_origin_lists"),
            &json!({})
        );
        assert_eq!(get(&v, "browser.window_placement.left"), &json!(1));
    }

    #[test]
    fn garbage_preferences_are_replaced() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("Preferences");
        std::fs::write(&f, b"[1,2").unwrap();
        assert_eq!(seed_file(&f, &[("a.b", json!(1))]).unwrap(), 0);
        assert_eq!(read(&f), json!({"a": {"b": 1}}));
        std::fs::write(&f, br#"{"a": 5}"#).unwrap();
        // A non-object in the way is replaced.
        seed_file(&f, &[("a.b", json!(1))]).unwrap();
        assert_eq!(read(&f), json!({"a": {"b": 1}}));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn stale_singleton_is_removed_and_live_one_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("prof");
        std::fs::create_dir(&dir).unwrap();
        let host = hostname();
        // pid above any pid_max: gone.
        std::os::unix::fs::symlink(format!("{host}-2147483632"), dir.join("SingletonLock"))
            .unwrap();
        std::os::unix::fs::symlink("x", dir.join("SingletonSocket")).unwrap();
        clear_stale_singleton(&dir).unwrap();
        assert!(std::fs::symlink_metadata(dir.join("SingletonLock")).is_err());
        assert!(std::fs::symlink_metadata(dir.join("SingletonSocket")).is_err());
        // Our own pid is alive.
        std::os::unix::fs::symlink(
            format!("{host}-{}", std::process::id()),
            dir.join("SingletonLock"),
        )
        .unwrap();
        let err = clear_stale_singleton(&dir).unwrap_err();
        assert!(matches!(err, ProfileError::InUse { pid } if pid == std::process::id()));
        // Another host's lock is stale here (a profile copied over).
        std::fs::remove_file(dir.join("SingletonLock")).unwrap();
        std::os::unix::fs::symlink(
            format!("not-{host}-{}", std::process::id()),
            dir.join("SingletonLock"),
        )
        .unwrap();
        clear_stale_singleton(&dir).unwrap();
    }

    #[test]
    fn throwaway_profiles_go_on_drop_and_are_swept() {
        let parent = tempfile::tempdir().unwrap();
        let p = prepare_throwaway_in(parent.path()).unwrap();
        let path = p.path.clone();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(owner_pid(&name), Some(std::process::id()));
        assert!(path.join("Default/Preferences").is_file());
        drop(p);
        assert!(!path.exists());
        // A dead HEXE's leftover is swept; ours and others are kept.
        let dead = parent.path().join("hexe-browser-2147483632-aaaa");
        let other = parent.path().join("unrelated-2147483632-bbbb");
        std::fs::create_dir(&dead).unwrap();
        std::fs::create_dir(&other).unwrap();
        if cfg!(target_os = "linux") {
            assert_eq!(sweep_in(parent.path()), vec![dead.clone()]);
            assert!(!dead.exists());
        }
        assert!(other.exists());
    }

    #[test]
    fn reset_deletes_the_kept_profile() {
        let tmp = tempfile::tempdir().unwrap();
        let project = ProjectDir::new(tmp.path().join("p"));
        std::fs::create_dir(project.path()).unwrap();
        prepare_project(&project).unwrap();
        assert!(project.browser_profile_dir().exists());
        reset_project(&project).unwrap();
        assert!(!project.browser_profile_dir().exists());
        reset_project(&project).unwrap();
    }

    #[test]
    fn too_long_a_path_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let mut deep = tmp.path().to_path_buf();
        while deep.as_os_str().len() < MAX_SOCKET_PATH {
            deep.push("abcdefghij");
        }
        std::fs::create_dir_all(&deep).unwrap();
        let project = ProjectDir::new(deep);
        assert!(matches!(
            prepare_project(&project),
            Err(ProfileError::TooLong { .. })
        ));
    }
}
