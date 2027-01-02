//! Hexglass, the extension in HEXE's own browser (`docs/design/hexglass.md`
//! §4, §9): its files, embedded in the binary, and their installation into
//! the profile.
//!
//! - The files under `browser/hexglass/` (plain JavaScript MV3, no build step)
//!   are embedded with `include_str!` ([`FILES`]); `test/` is not shipped.
//! - [`install`] writes them to `<profile>/hexglass/` at **every** launch
//!   (the directory is removed and rebuilt: 0700 directories, 0600 files),
//!   together with [`BRIDGE_FILE`]: the bridge's port and the per-launch
//!   secret, read by the extension with `fetch(chrome.runtime.getURL(…))`.
//!   It is not web-accessible, so pages cannot read it.
//! - The manifest's public `key` fixes the id ([`EXTENSION_ID`]), which the
//!   bridge's Origin check names. No private key exists in the repository.
//! - The manifest's `commands` (the four Chrome shortcuts, §7.1) are written
//!   from the `[browser]` keymap context at every launch ([`Shortcuts`],
//!   [`manifest_with`]); a key Chrome cannot take is left out, never written.
//!
//! Everything here blocks: run it off the UI thread.

use std::io;
use std::path::{Path, PathBuf};

use crate::bridge::auth::Secret;
use crate::project::fsutil;

/// The extension's directory inside the profile.
pub const DIR: &str = "hexglass";
/// The bridge's address file inside [`DIR`].
pub const BRIDGE_FILE: &str = "bridge.json";
/// The extension's name, as the confirm dialog shows it.
pub const NAME: &str = "Hexglass";
/// The manifest's `version`.
pub const VERSION: &str = "0.1";
/// The id Chromium derives from the manifest's `key` (checked by a test
/// against [`id_from_manifest`]; verified on Chromium 156).
pub const EXTENSION_ID: &str = "oepedfibnkakchpgiaefhmoefgpfgkep";

/// The embedded extension: `(path relative to the extension, contents)`.
/// A test asserts it equals the source directory, minus `test/`.
pub const FILES: [(&str, &str); 16] = [
    ("manifest.json", include_str!("hexglass/manifest.json")),
    ("browser.js", include_str!("hexglass/browser.js")),
    ("protocol.js", include_str!("hexglass/protocol.js")),
    (
        "background/main.js",
        include_str!("hexglass/background/main.js"),
    ),
    (
        "background/bridge.js",
        include_str!("hexglass/background/bridge.js"),
    ),
    (
        "background/origin.js",
        include_str!("hexglass/background/origin.js"),
    ),
    (
        "background/send.js",
        include_str!("hexglass/background/send.js"),
    ),
    (
        "background/capture.js",
        include_str!("hexglass/background/capture.js"),
    ),
    (
        "background/watch.js",
        include_str!("hexglass/background/watch.js"),
    ),
    (
        "content/hooks.main.js",
        include_str!("hexglass/content/hooks.main.js"),
    ),
    (
        "content/relay.js",
        include_str!("hexglass/content/relay.js"),
    ),
    ("ui/menu.html", include_str!("hexglass/ui/menu.html")),
    (
        "ui/menu_model.js",
        include_str!("hexglass/ui/menu_model.js"),
    ),
    (
        "ui/field_model.js",
        include_str!("hexglass/ui/field_model.js"),
    ),
    ("ui/menu.js", include_str!("hexglass/ui/menu.js")),
    ("ui/menu.css", include_str!("hexglass/ui/menu.css")),
];

/// Hexglass's Chrome commands (`docs/design/hexglass.md` §7.1), in manifest
/// order: the command name and its description. `_execute_action` opens the
/// popup (the HEXE menu).
pub const COMMANDS: [(&str, &str); 4] = [
    ("_execute_action", "Open the HEXE menu"),
    ("intercept", "Intercept on/off"),
    ("recast", "This page's request to Recast"),
    ("scope", "Add this host to scope"),
];

/// The suggested key of each of [`COMMANDS`], in Chrome's syntax (`Alt+G`);
/// `None` declares the command with no key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shortcuts(pub [Option<String>; 4]);

impl Default for Shortcuts {
    /// The design's defaults (§13.2, user-confirmed): `Alt+G`, `Alt+T`,
    /// `Alt+R`, `Alt+A`.
    fn default() -> Self {
        Self(["Alt+G", "Alt+T", "Alt+R", "Alt+A"].map(|k| Some(k.to_owned())))
    }
}

/// The keys Chrome accepts after the modifiers (besides `A`–`Z`, `0`–`9`).
const CHROME_NAMED_KEYS: [&str; 13] = [
    "Comma", "Period", "Home", "End", "PageUp", "PageDown", "Space", "Insert", "Delete", "Up",
    "Down", "Left", "Right",
];

/// True if `key` is a suggested key Chrome takes on Linux: `Ctrl` or `Alt`
/// (not both), an optional `Shift`, then one letter, digit or named key
/// (`Alt+G`, `Ctrl+Shift+Comma`).
pub fn is_chrome_key(key: &str) -> bool {
    let parts: Vec<&str> = key.split('+').collect();
    let Some((last, mods)) = parts.split_last() else {
        return false;
    };
    let mods_ok = matches!(
        mods,
        ["Ctrl"] | ["Alt"] | ["Ctrl", "Shift"] | ["Alt", "Shift"]
    );
    let key_ok = (last.len() == 1
        && last
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()))
        || CHROME_NAMED_KEYS.contains(last);
    mods_ok && key_ok
}

/// The manifest's `version` as written into the profile: [`VERSION`] plus
/// two numbers from a SHA-256 of the embedded files (`0.1.41233.907`).
/// Chromium keeps an unpacked extension's registered service worker while
/// its version is unchanged, so a HEXE build with new extension code must
/// carry a new version or the browser runs the old code (QA-2991). Each
/// part is at most 65535, as Chrome requires.
pub fn build_version() -> String {
    let mut ctx = ring::digest::Context::new(&ring::digest::SHA256);
    for (rel, text) in FILES {
        ctx.update(rel.as_bytes());
        ctx.update(&[0]);
        ctx.update(text.as_bytes());
        ctx.update(&[0]);
    }
    let d = ctx.finish();
    let b = d.as_ref();
    let a = u16::from_be_bytes([b[0], b[1]]);
    let c = u16::from_be_bytes([b[2], b[3]]);
    format!("{VERSION}.{a}.{c}")
}

/// The manifest with `commands` written from `shortcuts` (a key Chrome
/// cannot take, or a second use of one, is left out: the command stays,
/// with no key). Falls back to the embedded manifest if it cannot be read
/// (it always can: a test parses it).
pub fn manifest_with(shortcuts: &Shortcuts) -> String {
    let Ok(mut m) = serde_json::from_str::<serde_json::Value>(FILES[0].1) else {
        return FILES[0].1.to_owned();
    };
    let mut commands = serde_json::Map::new();
    let mut used: Vec<&str> = Vec::new();
    for ((name, description), key) in COMMANDS.iter().zip(shortcuts.0.iter()) {
        let mut c = serde_json::Map::new();
        if let Some(k) = key
            .as_deref()
            .filter(|k| is_chrome_key(k) && !used.contains(k))
        {
            used.push(k);
            c.insert("suggested_key".into(), serde_json::json!({ "default": k }));
        }
        c.insert("description".into(), (*description).into());
        commands.insert((*name).to_owned(), serde_json::Value::Object(c));
    }
    if let Some(obj) = m.as_object_mut() {
        obj.insert("commands".into(), serde_json::Value::Object(commands));
        obj.insert("version".into(), build_version().into());
    }
    match serde_json::to_string_pretty(&m) {
        Ok(text) => text + "\n",
        Err(_) => FILES[0].1.to_owned(),
    }
}

/// `<profile>/hexglass`.
pub fn dir(profile: &Path) -> PathBuf {
    profile.join(DIR)
}

/// The id Chromium gives an extension whose manifest carries `key`: the first
/// 16 bytes of SHA-256 over the DER SubjectPublicKeyInfo, each nibble mapped
/// to `a`–`p`. `None` when the manifest has no usable key.
pub fn id_from_manifest(manifest: &str) -> Option<String> {
    use base64::Engine as _;
    let v: serde_json::Value = serde_json::from_str(manifest).ok()?;
    let key = v.get("key")?.as_str()?;
    let der = base64::engine::general_purpose::STANDARD.decode(key).ok()?;
    let digest = ring::digest::digest(&ring::digest::SHA256, &der);
    let mut id = String::with_capacity(32);
    for byte in digest.as_ref().iter().take(16) {
        for nibble in [byte >> 4, byte & 0x0f] {
            id.push(char::from(b'a' + nibble));
        }
    }
    Some(id)
}

/// The contents of [`BRIDGE_FILE`]: `{"v":1,"port":…,"secret":"<hex>"}`.
/// Holds the secret: never log it.
pub fn bridge_json(port: u16, secret: &Secret) -> String {
    serde_json::json!({
        "v": crate::bridge::protocol::VERSION,
        "port": port,
        "secret": secret.to_hex(),
    })
    .to_string()
}

/// Writes the extension and [`BRIDGE_FILE`] into `<profile>/hexglass`,
/// replacing whatever was there (a symlink in its place is removed, never
/// followed), with the manifest's `commands` from `shortcuts`. Returns the
/// directory.
pub fn install(
    profile: &Path,
    port: u16,
    secret: &Secret,
    shortcuts: &Shortcuts,
) -> io::Result<PathBuf> {
    let root = dir(profile);
    match std::fs::symlink_metadata(&root) {
        Ok(meta) if meta.is_dir() => {
            super::check_real_dir(&root)?;
            std::fs::remove_dir_all(&root)?;
        }
        // A file or a symlink (planted, or left by something else): only the
        // link itself goes.
        Ok(_) => std::fs::remove_file(&root)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    fsutil::create_private_dir(&root)?;
    let manifest = manifest_with(shortcuts);
    for (rel, text) in FILES {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            if parent != root {
                fsutil::create_private_dir_all(parent)?;
            }
        }
        let text = if rel == "manifest.json" {
            manifest.as_str()
        } else {
            text
        };
        fsutil::write_atomic(&path, text.as_bytes())?;
    }
    fsutil::write_atomic(
        &root.join(BRIDGE_FILE),
        bridge_json(port, secret).as_bytes(),
    )?;
    Ok(root)
}

/// Removes `<profile>/hexglass/bridge.json` (a plan that was cancelled or
/// replaced, a browser that closed): its secret is dead and stays nowhere.
/// Missing is fine.
pub fn remove_bridge_file(profile: &Path) -> io::Result<()> {
    match std::fs::remove_file(dir(profile).join(BRIDGE_FILE)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::collections::BTreeSet;

    use super::*;

    fn manifest() -> serde_json::Value {
        serde_json::from_str(FILES[0].1).unwrap()
    }

    /// Every file under `dir`, relative, with `/` separators.
    fn walk(dir: &Path, base: &Path, out: &mut BTreeSet<String>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, base, out);
            } else {
                let rel = p.strip_prefix(base).unwrap();
                out.insert(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }

    #[test]
    fn the_embedded_table_is_the_source_directory_minus_tests() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/browser/hexglass");
        let mut on_disk = BTreeSet::new();
        walk(&src, &src, &mut on_disk);
        on_disk.retain(|p| !p.starts_with("test/"));
        let embedded: BTreeSet<String> = FILES.iter().map(|(p, _)| (*p).to_owned()).collect();
        assert_eq!(embedded, on_disk);
        for (rel, text) in FILES {
            assert_eq!(
                std::fs::read_to_string(src.join(rel)).unwrap(),
                text,
                "{rel}"
            );
        }
    }

    #[test]
    fn the_key_gives_the_known_id() {
        assert_eq!(id_from_manifest(FILES[0].1).as_deref(), Some(EXTENSION_ID));
        assert!(crate::bridge::gate::is_extension_id(EXTENSION_ID));
        assert_eq!(id_from_manifest("{}"), None);
        assert_eq!(id_from_manifest(r#"{"key":"!!"}"#), None);
        // A known pair: the base64 of 32 zero bytes is not a key, but the
        // mapping is still SHA-256 → nibbles → a–p.
        let zero = r#"{"key":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="}"#;
        assert_eq!(
            id_from_manifest(zero).as_deref(),
            Some("gggihkknpigclnhhgmipmbiliojpioca")
        );
    }

    #[test]
    fn the_manifest_asks_for_section_6_and_nothing_more() {
        let m = manifest();
        assert_eq!(m["manifest_version"], 3);
        assert_eq!(m["name"], NAME);
        assert_eq!(m["version"], VERSION);
        let perms: Vec<&str> = m["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p.as_str().unwrap())
            .collect();
        assert_eq!(
            perms,
            [
                "storage",
                "contextMenus",
                "cookies",
                "webRequest",
                "webNavigation",
                "scripting",
                "tabs"
            ]
        );
        for never in [
            "proxy",
            "debugger",
            "management",
            "nativeMessaging",
            "downloads",
        ] {
            assert!(!perms.contains(&never), "{never}");
        }
        assert_eq!(m["host_permissions"], serde_json::json!(["<all_urls>"]));
        assert!(m.get("optional_permissions").is_none());
        // No update calls: an unpacked extension without `update_url`.
        assert!(m.get("update_url").is_none());
        // Nothing a page can fetch (bridge.json stays private).
        assert!(m.get("web_accessible_resources").is_none());
        assert!(m.get("externally_connectable").is_none());
        assert_eq!(m["background"]["service_worker"], "background/main.js");
        let csp = m["content_security_policy"]["extension_pages"]
            .as_str()
            .unwrap();
        assert!(csp.contains("connect-src 'self' ws://127.0.0.1:*"), "{csp}");
        assert!(!csp.contains("unsafe"), "{csp}");
        // No private key next to the public one.
        for (rel, text) in FILES {
            assert!(!text.contains("PRIVATE KEY"), "{rel}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn install_writes_owner_only_files_and_the_bridge_file() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let profile = tmp.path().join("profile");
        std::fs::create_dir(&profile).unwrap();
        // Leftovers of an older version are removed.
        std::fs::create_dir_all(profile.join("hexglass/old")).unwrap();
        std::fs::write(profile.join("hexglass/old/x.js"), "x").unwrap();
        let secret = Secret::from_bytes([7; 32]);
        let root = install(&profile, 41999, &secret, &Shortcuts::default()).unwrap();
        assert_eq!(root, profile.join("hexglass"));
        assert!(!root.join("old").exists());
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&root), 0o700);
        assert_eq!(mode(&root.join("background")), 0o700);
        for (rel, text) in FILES {
            let written = std::fs::read_to_string(root.join(rel)).unwrap();
            if rel == "manifest.json" {
                // The defaults are the source file's own commands; the
                // version is the build's (QA-2991).
                let a: serde_json::Value = serde_json::from_str(&written).unwrap();
                let mut b: serde_json::Value = serde_json::from_str(text).unwrap();
                b["version"] = build_version().into();
                assert_eq!(a, b);
            } else {
                assert_eq!(written, text);
            }
            assert_eq!(mode(&root.join(rel)), 0o600, "{rel}");
        }
        let bridge: serde_json::Value =
            serde_json::from_slice(&std::fs::read(root.join(BRIDGE_FILE)).unwrap()).unwrap();
        assert_eq!(bridge["v"], 1);
        assert_eq!(bridge["port"], 41999);
        assert_eq!(bridge["secret"], "07".repeat(32));
        assert_eq!(mode(&root.join(BRIDGE_FILE)), 0o600);
        // A relaunch writes a new port and secret.
        install(
            &profile,
            42000,
            &Secret::from_bytes([9; 32]),
            &Shortcuts::default(),
        )
        .unwrap();
        let again = std::fs::read_to_string(root.join(BRIDGE_FILE)).unwrap();
        assert!(again.contains("42000") && again.contains(&"09".repeat(32)));
    }

    #[test]
    fn the_bridge_file_can_be_removed_twice() {
        let tmp = tempfile::tempdir().unwrap();
        install(
            tmp.path(),
            5,
            &Secret::from_bytes([5; 32]),
            &Shortcuts::default(),
        )
        .unwrap();
        remove_bridge_file(tmp.path()).unwrap();
        assert!(!dir(tmp.path()).join(BRIDGE_FILE).exists());
        assert!(dir(tmp.path()).join("manifest.json").exists());
        remove_bridge_file(tmp.path()).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_planted_symlink_is_replaced_not_followed() {
        let tmp = tempfile::tempdir().unwrap();
        let profile = tmp.path().join("profile");
        let elsewhere = tmp.path().join("elsewhere");
        std::fs::create_dir_all(&profile).unwrap();
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("keep.txt"), "mine").unwrap();
        std::os::unix::fs::symlink(&elsewhere, profile.join("hexglass")).unwrap();
        let root = install(
            &profile,
            1,
            &Secret::from_bytes([1; 32]),
            &Shortcuts::default(),
        )
        .unwrap();
        assert!(!std::fs::symlink_metadata(&root).unwrap().is_symlink());
        assert_eq!(
            std::fs::read_to_string(elsewhere.join("keep.txt")).unwrap(),
            "mine"
        );
        assert!(!elsewhere.join("manifest.json").exists());
    }

    #[test]
    fn chrome_keys_are_checked() {
        for ok in [
            "Alt+G",
            "Ctrl+Shift+Comma",
            "Alt+Shift+7",
            "Ctrl+PageUp",
            "Alt+Space",
        ] {
            assert!(is_chrome_key(ok), "{ok}");
        }
        for bad in [
            "",
            "G",
            "F5",
            "Alt+g",
            "Ctrl+Alt+G",
            "Shift+G",
            "Alt+F5",
            "Alt+GG",
            "Alt+",
            "+G",
            "Alt+Shift+Shift+G",
            "Meta+G",
        ] {
            assert!(!is_chrome_key(bad), "{bad}");
        }
    }

    /// §7.1: the manifest's `commands` follow `[browser]`; a key Chrome
    /// cannot take, or a repeated one, leaves its command without a key.
    #[test]
    fn the_manifest_commands_follow_the_shortcuts() {
        let m: serde_json::Value =
            serde_json::from_str(&manifest_with(&Shortcuts::default())).unwrap();
        let mut source = manifest();
        source["version"] = build_version().into();
        assert_eq!(m, source, "the defaults are the source file, versioned");
        let names: Vec<&String> = m["commands"].as_object().unwrap().keys().collect();
        assert_eq!(names, COMMANDS.map(|(n, _)| n).to_vec());
        let custom = Shortcuts([
            Some("Alt+H".into()),
            None,
            Some("F5".into()),
            Some("Alt+H".into()),
        ]);
        let m: serde_json::Value = serde_json::from_str(&manifest_with(&custom)).unwrap();
        let c = &m["commands"];
        assert_eq!(c["_execute_action"]["suggested_key"]["default"], "Alt+H");
        for name in ["intercept", "recast", "scope"] {
            assert!(c[name].get("suggested_key").is_none(), "{name}");
            assert!(c[name]["description"].is_string(), "{name}");
        }
        // Everything else is the source manifest (its key, so its id).
        assert_eq!(
            id_from_manifest(&manifest_with(&custom)).as_deref(),
            Some(EXTENSION_ID)
        );
        assert_eq!(m["permissions"], manifest()["permissions"]);
    }

    /// QA-2991: the written version is `0.1.<n>.<n>` (Chrome's form, each
    /// part ≤ 65535) and is fixed for one build, so a build with changed
    /// extension code gets a new one and Chromium reloads its worker.
    #[test]
    fn the_written_version_follows_the_embedded_files() {
        let v = build_version();
        let parts: Vec<&str> = v.split('.').collect();
        assert_eq!(parts.len(), 4, "{v}");
        assert_eq!(format!("{}.{}", parts[0], parts[1]), VERSION);
        for p in &parts[2..] {
            let n: u32 = p.parse().unwrap();
            assert!(n <= 65535 && (n == 0 || !p.starts_with('0')), "{v}");
        }
        assert_eq!(v, build_version(), "stable within a build");
        let m: serde_json::Value =
            serde_json::from_str(&manifest_with(&Shortcuts::default())).unwrap();
        assert_eq!(m["version"], v);
    }
}
