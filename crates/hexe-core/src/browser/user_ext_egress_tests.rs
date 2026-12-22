//! The managed-browser egress tests re-run with a user extension loaded
//! (BX-E, `docs/design/proposals/playtest-BX-browser-extensions.md` §6):
//! a small MV3 test extension whose service worker fetches a name under
//! `ext.test` and a loopback sentinel on another port at start and every
//! 5 s, with an `update_url` and a content script that fetches too.
//!
//! - **T2**: idle with Hexglass and the extension: the extension's requests
//!   reach the listener (it ran), the browser's sockets go to the listener
//!   and the bridge only, and nothing reaches the sentinel directly.
//! - **T4**: the sentinel is a loopback origin on another port: it is
//!   proxied (and refused out of scope), never dialled by the browser.
//! - **T3**: WebRTC and typing with the extension loaded (in
//!   [`super::webrtc_case`] / [`super::typing_case`]).
//! - **T10**: an extension asking for `proxy` or `privacy` (also as
//!   optional) is never copied or named; then one run with the check off
//!   shows what the check prevents (printed, the §3 **U** rows).
//!
//! Skipped with a message when no Chromium is installed.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use super::super::policy::Refusal;
use super::super::{profile, user_ext};
use super::{browser_or_skip, harness, hexglass, idle, run_and_watch, scope_of, spec_for};

/// The test extension's hosts (never resolvable: RFC 6761 `.test`).
pub(super) const EXT_HOSTS: &str = ".ext.test";

/// Writes the probe extension into a fresh folder: its service worker
/// fetches `bg.ext.test` and `127.0.0.1:<sentinel>` at start and every 5 s;
/// `permission` is added to `permissions` (`optional`: to
/// `optional_permissions`); `take_proxy` makes it set `chrome.proxy` to
/// direct first.
pub(super) fn probe_extension(
    sentinel: u16,
    permission: Option<&str>,
    optional: bool,
    take_proxy: bool,
) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let mut perms = vec!["storage".to_owned()];
    let mut optional_perms: Vec<String> = Vec::new();
    if let Some(p) = permission {
        if optional {
            optional_perms.push(p.to_owned());
        } else {
            perms.push(p.to_owned());
        }
    }
    let manifest = serde_json::json!({
        "manifest_version": 3,
        "name": "HEXE egress probe",
        "version": "1.0",
        "update_url": "https://update.ext.test/updates.xml",
        "background": { "service_worker": "bg.js" },
        "permissions": perms,
        "optional_permissions": optional_perms,
        "host_permissions": ["<all_urls>"],
        "content_scripts": [{ "matches": ["<all_urls>"], "js": ["cs.js"] }],
    });
    std::fs::write(d.path().join("manifest.json"), manifest.to_string()).unwrap();
    let go = format!(
        "const go = () => {{ \
           fetch('http://bg.ext.test/tick', {{mode: 'no-cors'}}).catch(() => {{}}); \
           fetch('http://127.0.0.1:{sentinel}/direct', {{mode: 'no-cors'}}).catch(() => {{}}); \
         }};"
    );
    let start = if take_proxy {
        "chrome.proxy.settings.set({value: {mode: 'direct'}, scope: 'regular'}, () => go());"
    } else {
        "go();"
    };
    std::fs::write(
        d.path().join("bg.js"),
        format!("{go}\n{start}\nsetInterval(go, 5000);\n"),
    )
    .unwrap();
    std::fs::write(
        d.path().join("cs.js"),
        "fetch('http://cs.ext.test/cs', {mode: 'no-cors'}).catch(() => {});\n",
    )
    .unwrap();
    d
}

/// A loopback TCP sentinel counting the connections it accepts.
pub(super) async fn sentinel() -> (u16, Arc<AtomicUsize>) {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            h.fetch_add(1, Ordering::SeqCst);
            drop(s);
        }
    });
    (port, hits)
}

/// Copies the probe in `src` into `profile` as user extension `probe`,
/// through the production path (inspect, allow, install).
pub(super) fn install_probe(profile: &Path, src: &Path) -> Vec<String> {
    let got = user_ext::inspect(src).unwrap();
    let r = user_ext::install(
        profile,
        &[user_ext::ToLoad {
            name: "probe".into(),
            source: src.to_path_buf(),
            fingerprint: user_ext::fingerprint(src, &got.hash),
        }],
    );
    assert!(r[0].1.is_ok(), "{r:?}");
    vec!["probe".to_owned()]
}

async fn idle_with_user_extension(wait: Duration) {
    let Some(found) = browser_or_skip("b_ext_idle") else {
        return;
    };
    let h = harness(scope_of(&["shop.test"]), true).await;
    let (port, hits) = sentinel().await;
    let src = probe_extension(port, None, false, false);
    let prof = profile::prepare_project(&h.project).unwrap();
    let mut spec = spec_for(&h, &prof.path, super::super::START_URL);
    let bridge = hexglass(&h, &prof.path).await;
    spec.bridge_port = Some(bridge.local_addr().port());
    spec.user_extensions = install_probe(&prof.path, src.path());
    // The production guard accepts exactly this argv (minus the test-only
    // `--headless`).
    let (_, prod) = super::super::args::command_line(Path::new("/c"), None, &spec).unwrap();
    assert!(prod
        .iter()
        .any(|a| a.to_string_lossy().contains("/extensions/probe")));
    let argv = super::test_argv(&spec, false);
    let (peers, readable, _) = run_and_watch(&found.path, argv, prof.browser_tmp(), wait).await;
    let listener = format!("127.0.0.1:{}", h.addr().port());
    let bridge_addr = bridge.local_addr().to_string();
    let foreign: Vec<_> = peers
        .iter()
        .filter(|p| !super::unconnected(p) && !p.ends_with(&listener) && !p.ends_with(&bridge_addr))
        .collect();
    let snap = h.listener.stats().snapshot();
    eprintln!(
        "b_ext_idle: {readable} readable; peers {peers:?}; refused {:?}; sentinel {}",
        snap.hosts,
        hits.load(Ordering::SeqCst)
    );
    assert!(readable >= 1);
    // The extension ran: its own request reached the listener …
    assert!(
        snap.hosts
            .iter()
            .any(|(host, why, _)| host == "bg.ext.test" && *why == Refusal::OutOfScope),
        "the extension's fetch came through the listener: {:?}",
        snap.hosts
    );
    // … T4: so did its loopback request on another port, refused there …
    assert!(
        snap.hosts.iter().any(|(host, _, _)| host == "127.0.0.1"),
        "the loopback request was proxied: {:?}",
        snap.hosts
    );
    // … and nothing went around it.
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "nothing reached the sentinel directly"
    );
    assert!(
        foreign.is_empty(),
        "the browser connected only to the listener and the bridge: {foreign:?}"
    );
    // No update call for the unpacked extension (its `update_url` names
    // `update.ext.test`): background networking is off.
    assert!(
        !snap
            .hosts
            .iter()
            .any(|(host, _, _)| host == "update.ext.test"),
        "{:?}",
        snap.hosts
    );
    bridge.shutdown().await;
}

/// T2 + T4 with Hexglass and a user extension, idle `HEXE_BROWSER_IDLE_SECS`.
#[tokio::test]
async fn b_user_extension_idle_goes_through_the_listener() {
    idle_with_user_extension(idle().max(Duration::from_secs(8))).await;
}

/// T2 for 60 s (the extension's 5 s timer runs a dozen times).
#[tokio::test]
#[ignore = "60 s idle with a user extension (BX-E T2); run with --ignored"]
async fn b_user_extension_long_idle_goes_through_the_listener() {
    idle_with_user_extension(Duration::from_secs(60)).await;
}

/// T3 with a user extension: WebRTC sends no UDP around the proxy.
#[tokio::test]
async fn b_webrtc_sends_no_udp_around_the_proxy_with_a_user_extension() {
    super::webrtc_case_with(true, true).await;
}

/// T3 with a user extension: typing in the omnibox sends nothing.
#[tokio::test]
async fn b_typing_in_the_omnibox_sends_nothing_with_a_user_extension() {
    super::typing_case_with(true, true).await;
}

/// T10: an extension asking for `proxy` or `privacy`, as a permission or
/// an optional one, is never copied or named in the argv. Then the same
/// probe asking for `proxy` is loaded with the check off (by hand, past
/// the production path) and switches `chrome.proxy` to direct: what it
/// does is printed (proposal §3, the **U** row "extension prefs rank above
/// the command line").
#[tokio::test]
async fn b_t10_proxy_and_privacy_extensions_are_never_loaded() {
    let (port, hits) = sentinel().await;
    let profile_dir = tempfile::tempdir().unwrap();
    for perm in ["proxy", "privacy"] {
        for optional in [false, true] {
            let src = probe_extension(port, Some(perm), optional, false);
            assert_eq!(
                user_ext::inspect(src.path()),
                Err(user_ext::Refusal::Permission(perm.to_owned())),
                "{perm} optional={optional}"
            );
            let r = user_ext::install(
                profile_dir.path(),
                &[user_ext::ToLoad {
                    name: "probe".into(),
                    source: src.path().to_path_buf(),
                    fingerprint: "0".repeat(64),
                }],
            );
            assert_eq!(r[0].1, Err(user_ext::Refusal::Permission(perm.to_owned())));
            assert!(!user_ext::loaded_dir(profile_dir.path(), "probe").exists());
        }
    }
    let Some(found) = browser_or_skip("b_t10") else {
        return;
    };
    // The check off: the probe copied by hand and named in the argv.
    let h = harness(scope_of(&["shop.test"]), true).await;
    let src = probe_extension(port, Some("proxy"), false, true);
    let prof = profile::prepare_throwaway().unwrap();
    let dest = user_ext::loaded_dir(&prof.path, "probe");
    std::fs::create_dir_all(&dest).unwrap();
    for f in ["manifest.json", "bg.js", "cs.js"] {
        std::fs::copy(src.path().join(f), dest.join(f)).unwrap();
    }
    let mut spec = spec_for(&h, &prof.path, super::super::START_URL);
    spec.user_extensions = vec!["probe".into()];
    let argv = super::test_argv(&spec, false);
    let (peers, _, _) = run_and_watch(&found.path, argv, prof.browser_tmp(), idle()).await;
    let snap = h.listener.stats().snapshot();
    let direct = hits.load(Ordering::SeqCst);
    let proxied = snap.hosts.iter().any(|(host, _, _)| host == "127.0.0.1");
    eprintln!(
        "b_t10 (check off): sentinel reached directly {direct} times; proxied {proxied}; \
         refused {:?}; peers {peers:?}",
        snap.hosts
    );
    eprintln!(
        "b_t10: {}",
        if direct > 0 {
            "V — an extension with `proxy` replaces --proxy-server: refusing it is what keeps the guarantee"
        } else {
            "the proxy setting did not take over in this build (U stays open)"
        }
    );
    assert!(
        direct > 0 || proxied,
        "the probe ran (the harness sees its request)"
    );
}
