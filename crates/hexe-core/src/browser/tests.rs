//! Managed-browser tests that need a Chromium binary (note §11 `B`;
//! skipped with a message when none is installed, like R5's): the pin
//! makes a local HTTPS origin load with no certificate error and no trust
//! store touched, while another project's pin does not; startup + idle
//! sends nothing that is not refused, and the browser's sockets go to the
//! listener only (connection accounting over `/proc`); the positive control
//! (an unseeded profile without the silencing flags) shows self-traffic,
//! proving the harness can see it; close leaves no process and no
//! throwaway profile. The browser runs with `--headless=new`: the
//! test-only builder adds it (the production guard refuses it), since the
//! test machine may have no display.
//!
//! The idle wait is `HEXE_BROWSER_IDLE_SECS` (default 8 s); the 60 s run
//! the note asks for is `b_startup_and_long_idle_nothing_leaves`,
//! `#[ignore]`d: `cargo test -p hexe-core --lib browser::tests -- --ignored`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use super::listener_tests::{
    harness, harness_with, https_origin, scope_of, self_signed, Harness, MARKER,
};
use super::policy::Refusal;
use super::{args, locate, profile, trust};
use crate::project::ProjectDir;
use crate::proxy::ExchangeOutcome;

/// The installed browser, or `None` with a message (the test then passes).
fn browser_or_skip(test: &str) -> Option<locate::Found> {
    let env = locate::Env::current();
    if env.is_root {
        eprintln!("{test}: skipped — running as root (Chromium refuses its sandbox)");
        return None;
    }
    match locate::find("", &env) {
        Ok(f) => Some(f),
        Err(why) => {
            eprintln!("{test}: skipped — {}", why.reason());
            None
        }
    }
}

fn idle() -> Duration {
    std::env::var("HEXE_BROWSER_IDLE_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .map_or(Duration::from_secs(8), Duration::from_secs)
}

/// The production argv plus the test-only `--headless=new` (and optional
/// `--dump-dom`), which the production guard refuses.
fn test_argv(spec: &args::ArgsSpec, dump_dom: bool) -> Vec<OsString> {
    let mut a = args::browser_args(spec);
    let url = a.pop().unwrap_or_default();
    a.insert(0, "--headless=new".into());
    if dump_dom {
        a.push("--dump-dom".into());
    }
    a.push(url);
    a
}

/// The minimal argv of the positive control: profile, proxy, pin, nothing
/// that silences the browser.
fn bare_argv(profile: &Path, port: u16, pin: &str, url: &str) -> Vec<OsString> {
    let mut dir = OsString::from("--user-data-dir=");
    dir.push(profile.as_os_str());
    vec![
        "--headless=new".into(),
        dir,
        format!("--proxy-server=http://127.0.0.1:{port}").into(),
        "--proxy-bypass-list=<-loopback>".into(),
        format!("--ignore-certificate-errors-spki-list={pin}").into(),
        url.into(),
    ]
}

fn spec_for(h: &Harness, profile: &Path, url: &str) -> args::ArgsSpec {
    args::ArgsSpec {
        profile: profile.to_path_buf(),
        port: h.addr().port(),
        pin: trust::pin(&h.ca),
        extra_flags: vec![],
        extra_disable_features: vec![],
        start_url: url.into(),
        bridge_port: None,
        user_extensions: vec![],
    }
}

/// Runs `browser args…` to completion (≤ `cap`), returning stdout.
async fn run_to_end(browser: &Path, argv: &[OsString], tmpdir: &Path, cap: Duration) -> String {
    let mut cmd = tokio::process::Command::new(browser);
    cmd.args(argv)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .env("TMPDIR", tmpdir)
        .kill_on_drop(true)
        .process_group(0);
    for k in super::process::ENV_REMOVED {
        cmd.env_remove(k);
    }
    let child = cmd.spawn().unwrap();
    let pid = child.id().unwrap_or(0);
    let out = tokio::time::timeout(cap, child.wait_with_output()).await;
    if let (Some(pgid), true) = (
        rustix::process::Pid::from_raw(i32::try_from(pid).unwrap_or(0)),
        pid > 1,
    ) {
        let _ = rustix::process::kill_process_group(pgid, rustix::process::Signal::KILL);
    }
    match out {
        Ok(Ok(o)) => String::from_utf8_lossy(&o.stdout).into_owned(),
        _ => String::new(),
    }
}

/// SHA-256 of every regular file under `dir` (empty when missing).
fn tree_hashes(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_file() {
            let bytes = std::fs::read(&p).unwrap_or_default();
            let d = ring::digest::digest(&ring::digest::SHA256, &bytes);
            out.push((p, d.as_ref().to_vec()));
        }
    }
    out.sort();
    out
}

/// The user and system trust stores Chromium on Linux could read.
fn trust_stores() -> Vec<(PathBuf, Vec<u8>)> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share"));
    let mut v = tree_hashes(&home.join(".pki/nssdb"));
    v.extend(tree_hashes(&data.join("pki/nssdb")));
    v.extend(tree_hashes(Path::new("/etc/ssl/certs")));
    v.extend(tree_hashes(Path::new("/etc/pki/nssdb")));
    v
}

#[tokio::test]
async fn b_locate_starts_a_real_binary_not_a_launcher_script() {
    let Some(found) = browser_or_skip("b_locate") else {
        return;
    };
    let v = locate::version(&found.path).await;
    eprintln!("b_locate: {found:?} · {v:?}");
    let head = std::fs::read(&found.path).unwrap_or_default();
    if found.via_launcher.is_some() {
        assert!(!head.starts_with(b"#!"), "the launcher's binary is started");
    }
    let major = v.as_deref().and_then(locate::parse_major);
    assert!(major.is_some(), "a version was read: {v:?}");
}

#[tokio::test]
async fn b_the_pin_loads_a_local_https_origin_and_no_trust_store_is_touched() {
    let Some(found) = browser_or_skip("b_pin") else {
        return;
    };
    let mut h = harness(scope_of(&["127.0.0.1"]), true).await;
    let hits = Arc::new(AtomicUsize::new(0));
    let (leaf, key) = self_signed();
    let origin = https_origin(hits.clone(), vec![leaf], key).await;
    let url = format!("https://127.0.0.1:{}/", origin.port());
    let before = trust_stores();
    let prof = profile::prepare_throwaway().unwrap();
    let argv = test_argv(&spec_for(&h, &prof.path, &url), true);
    let dom = run_to_end(
        &found.path,
        &argv,
        &prof.browser_tmp(),
        Duration::from_secs(60),
    )
    .await;
    assert!(
        dom.contains(MARKER),
        "the origin loaded with no certificate error: {}",
        dom.chars().take(400).collect::<String>()
    );
    assert!(hits.load(Ordering::SeqCst) >= 1);
    assert_eq!(
        before,
        trust_stores(),
        "no system or user trust store changed"
    );
    let xs = h.exchanges();
    assert!(xs.iter().any(|x| x.client_tls
        && x.target.port == origin.port()
        && x.listener_port == Some(h.addr().port())));
    drop(prof);

    // Control: another project's pin does not validate this project's chain,
    // so the same page does not load.
    let (_other_tmp, other) = {
        let t = tempfile::tempdir().unwrap();
        let d = ProjectDir::new(t.path().join("o"));
        std::fs::create_dir(d.path()).unwrap();
        (t, d)
    };
    let other_ca = trust::load_or_create(&other).unwrap();
    let prof = profile::prepare_throwaway().unwrap();
    let mut spec = spec_for(&h, &prof.path, &url);
    spec.pin = trust::pin(&other_ca);
    let before_hits = hits.load(Ordering::SeqCst);
    let dom = run_to_end(
        &found.path,
        &test_argv(&spec, true),
        &prof.browser_tmp(),
        Duration::from_secs(60),
    )
    .await;
    assert!(!dom.contains(MARKER), "a foreign pin must not be accepted");
    assert_eq!(
        hits.load(Ordering::SeqCst),
        before_hits,
        "no request reached the origin"
    );
}

/// Pids whose process group is `pgid`.
fn group_members(pgid: u32) -> Vec<u32> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir("/proc") else {
        return out;
    };
    for e in rd.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        // Fields after the `(comm)`: state ppid pgrp …
        let Some(rest) = stat.rsplit_once(')').map(|(_, r)| r) else {
            continue;
        };
        let f: Vec<&str> = rest.split_whitespace().collect();
        if f.get(2).and_then(|g| g.parse::<u32>().ok()) == Some(pgid) && f.first() != Some(&"Z") {
            out.push(pid);
        }
    }
    out
}

/// Remote endpoints of the inet sockets of `pids` that could be read, and
/// how many processes were readable.
fn socket_peers(pids: &[u32]) -> (BTreeSet<String>, usize) {
    let mut inodes = BTreeSet::new();
    let mut readable = 0;
    for pid in pids {
        let Ok(rd) = std::fs::read_dir(format!("/proc/{pid}/fd")) else {
            continue;
        };
        readable += 1;
        for e in rd.flatten() {
            if let Ok(t) = std::fs::read_link(e.path()) {
                let t = t.to_string_lossy().into_owned();
                if let Some(i) = t.strip_prefix("socket:[").and_then(|r| r.strip_suffix(']')) {
                    inodes.insert(i.to_owned());
                }
            }
        }
    }
    let mut peers = BTreeSet::new();
    for (file, kind) in [
        ("/proc/net/tcp", "tcp"),
        ("/proc/net/tcp6", "tcp6"),
        ("/proc/net/udp", "udp"),
        ("/proc/net/udp6", "udp6"),
    ] {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        for line in text.lines().skip(1) {
            let f: Vec<&str> = line.split_whitespace().collect();
            let (Some(remote), Some(inode)) = (f.get(2), f.get(9)) else {
                continue;
            };
            if inodes.contains(*inode) {
                peers.insert(format!("{kind} {}", decode_addr(remote)));
            }
        }
    }
    (peers, readable)
}

/// `0100007F:1F90` → `127.0.0.1:8080` (IPv4; IPv6 is left as hex).
fn decode_addr(hex: &str) -> String {
    let Some((ip, port)) = hex.split_once(':') else {
        return hex.to_owned();
    };
    let port = u16::from_str_radix(port, 16).unwrap_or(0);
    if ip.len() == 8 {
        let n = u32::from_str_radix(ip, 16).unwrap_or(0).to_le_bytes();
        format!("{}.{}.{}.{}:{port}", n[0], n[1], n[2], n[3])
    } else {
        format!("[{ip}]:{port}")
    }
}

/// True for an unconnected socket (`0.0.0.0:0`, `[::]:0`).
fn unconnected(peer: &str) -> bool {
    peer.ends_with(" 0.0.0.0:0") || peer.ends_with(&format!(" [{}]:0", "0".repeat(32)))
}

/// True for a loopback X11 display socket (`127.0.0.1:60NN`, `[::1]:60NN`,
/// the /proc/net/tcp6 hex form of `::1`): the browser's own display
/// connection never leaves the box, so it is not egress (QA-2510).
fn x11_display(peer: &str) -> bool {
    let Some((_, addr)) = peer.split_once(' ') else {
        return false;
    };
    let Some((host, port)) = addr.rsplit_once(':') else {
        return false;
    };
    let Ok(port) = port.parse::<u16>() else {
        return false;
    };
    if !(6000..6100).contains(&port) {
        return false;
    }
    let host = host.trim_start_matches('[').trim_end_matches(']');
    host.starts_with("127.") || host == "::1" || host == "00000000000000000000000001000000"
}

/// One browser run with `argv` for `wait`, sampling its sockets; returns
/// the peers seen and the most readable processes in one sample.
async fn run_and_watch(
    browser: &Path,
    argv: Vec<OsString>,
    tmpdir: PathBuf,
    wait: Duration,
) -> (BTreeSet<String>, usize, usize) {
    let running = super::process::spawn(&super::process::LaunchSpec {
        program: browser.to_path_buf(),
        args: argv,
        tmpdir,
    })
    .unwrap();
    let pgid = running.pid();
    let mut peers = BTreeSet::new();
    let mut readable = 0;
    let mut members = 0;
    let end = tokio::time::Instant::now() + wait;
    while tokio::time::Instant::now() < end {
        let pids = group_members(pgid);
        members = members.max(pids.len());
        let (p, r) = socket_peers(&pids);
        readable = readable.max(r);
        peers.extend(p);
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    running.terminate(super::process::TERM_GRACE).await;
    // Nothing of the group is left.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(group_members(pgid).is_empty(), "no orphan browser process");
    (peers, readable, members)
}

/// A bridge handler for the browser tests: a fixed status, nothing else.
struct TestBridge;

impl crate::bridge::server::Handler for TestBridge {
    async fn status(&self) -> serde_json::Value {
        serde_json::json!({ "project": "b-test" })
    }

    async fn handle(
        &self,
        _req: crate::bridge::protocol::Request,
    ) -> Result<crate::bridge::server::Answer, crate::bridge::server::Failure> {
        Err(crate::bridge::server::Failure::new(
            crate::bridge::protocol::ErrorCode::Internal,
            "not in this test",
        ))
    }
}

/// Hexglass for one test browser: a bridge on loopback, the extension and
/// `bridge.json` in `profile`, and the bridge on the listener's list of
/// HEXE's own ports (as the engine does).
async fn hexglass(h: &Harness, profile: &Path) -> crate::bridge::server::BridgeListener {
    let secret = crate::bridge::auth::Secret::generate().unwrap();
    let bridge = crate::bridge::server::BridgeListener::start(
        crate::bridge::server::BridgeConfig {
            secret: secret.clone(),
            extension_id: super::extension::EXTENSION_ID.into(),
        },
        Arc::new(TestBridge),
    )
    .await
    .unwrap();
    super::extension::install(
        profile,
        bridge.local_addr().port(),
        &secret,
        &super::extension::Shortcuts::default(),
    )
    .unwrap();
    h.listener.set_other_listeners(vec![bridge.local_addr()]);
    bridge
}

/// T2 (note §11), optionally with Hexglass loaded (`docs/design/hexglass.md`
/// §4: the egress guarantees are re-run with the extension).
async fn startup_and_idle(wait: Duration, with_hexglass: bool) {
    let Some(found) = browser_or_skip("b_idle") else {
        return;
    };
    let mut h = harness(scope_of(&["shop.test"]), true).await;
    let prof = profile::prepare_project(&h.project).unwrap();
    let mut spec = spec_for(&h, &prof.path, super::START_URL);
    let bridge = if with_hexglass {
        let b = hexglass(&h, &prof.path).await;
        spec.bridge_port = Some(b.local_addr().port());
        Some(b)
    } else {
        None
    };
    let argv = test_argv(&spec, false);
    let (peers, readable, members) =
        run_and_watch(&found.path, argv, prof.browser_tmp(), wait).await;
    let listener = format!("127.0.0.1:{}", h.addr().port());
    let bridge_addr = bridge
        .as_ref()
        .map(|b| b.local_addr().to_string())
        .unwrap_or_else(|| listener.clone());
    let foreign: Vec<_> = peers
        .iter()
        .filter(|p| {
            !unconnected(p)
                && !x11_display(p)
                && !p.ends_with(&listener)
                && !p.ends_with(&bridge_addr)
        })
        .collect();
    if let Some(b) = &bridge {
        let c = b.counters();
        let n = |a: &std::sync::atomic::AtomicU64| a.load(Ordering::Relaxed);
        eprintln!(
            "b_idle: Hexglass sessions {}, refused upgrades {}, refused handshakes {}",
            n(&c.sessions),
            n(&c.refused_upgrade),
            n(&c.refused_auth)
        );
        assert!(n(&c.sessions) >= 1, "Hexglass connected and authenticated");
        assert_eq!(n(&c.refused_upgrade), 0);
        assert_eq!(n(&c.refused_auth), 0);
    }
    eprintln!(
        "b_idle: {members} processes, {readable} readable; socket peers {peers:?}; \
         refused {:?}",
        h.listener.stats().snapshot().hosts
    );
    assert!(
        readable >= 1,
        "at least the browser process's sockets were read"
    );
    assert!(
        foreign.is_empty(),
        "the browser connected only to the listener: {foreign:?}"
    );
    // Nothing the test did not navigate to left: every exchange is HEXE's
    // own refusal (self-traffic), none was forwarded upstream.
    let xs = h.exchanges();
    for x in &xs {
        assert_eq!(
            x.outcome,
            ExchangeOutcome::RespondedByHook,
            "{:?}",
            x.target
        );
        assert!(x.upstream_protocol.is_none());
    }
    let snap = h.listener.stats().snapshot();
    assert!(
        snap.hosts
            .iter()
            .all(|(_, why, _)| *why == Refusal::SelfTraffic),
        "{:?}",
        snap.hosts
    );
    // QA-1767/QA-1970: the flags and the seed must keep doing their part,
    // not just the listener. Since `--gaia-url` and the updater's
    // `url-source` (QA-1970) the only residue on Chromium 156 names HEXE's
    // own reserved host, never a vendor's; the positive control adds
    // `accounts.google.com`, `update.googleapis.com`, network time
    // (`clients2.google.com`) and `redirector.gvt1.com`, so dropping the
    // flag or pref that redirects or silences one of those fails here.
    const RESIDUE: [&str; 2] = ["accounts.hexe.invalid", "update.hexe.invalid"];
    let extra: Vec<_> = snap
        .hosts
        .iter()
        .filter(|(host, _, _)| !RESIDUE.contains(&host.as_str()))
        .collect();
    assert!(
        extra.is_empty(),
        "self-traffic beyond the known residue (a flag or pref stopped working?): {extra:?}"
    );
    // The seed survived the run (Chromium did not reset it).
    let again = profile::prepare_project(&h.project).unwrap();
    assert_eq!(
        again.reset, 0,
        "no seeded setting was changed by the browser"
    );
}

/// Measurement probe (QA-1970), not a check: runs the production argv
/// (plus `HEXE_BROWSER_PROBE_FLAGS`, space-separated, and
/// `HEXE_BROWSER_PROBE_FEATURES`, comma-separated) idle for
/// `HEXE_BROWSER_IDLE_SECS` with no scope, headless unless
/// `HEXE_BROWSER_PROBE_HEADED=1`, and prints every request the listener
/// saw with its time, path and the start of its body.
#[tokio::test]
#[ignore = "measurement probe; run by hand"]
async fn b_probe_background_requests() {
    let Some(found) = browser_or_skip("b_probe") else {
        return;
    };
    let mut h = harness(crate::scope::Scope::new(), true).await;
    let prof = profile::prepare_project(&h.project).unwrap();
    let mut spec = spec_for(&h, &prof.path, super::START_URL);
    if let Ok(f) = std::env::var("HEXE_BROWSER_PROBE_FEATURES") {
        spec.extra_disable_features = f
            .split(',')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
    }
    let mut argv = if std::env::var("HEXE_BROWSER_PROBE_HEADED").as_deref() == Ok("1") {
        args::browser_args(&spec)
    } else {
        test_argv(&spec, false)
    };
    if let Ok(f) = std::env::var("HEXE_BROWSER_PROBE_FLAGS") {
        let url = argv.pop().unwrap_or_default();
        argv.extend(f.split_whitespace().map(OsString::from));
        argv.push(url);
    }
    let start = std::time::SystemTime::now();
    let wait = idle();
    let (peers, _, _) = run_and_watch(&found.path, argv, prof.browser_tmp(), wait).await;
    let mut xs = Vec::new();
    while let Ok(ev) = h.events.try_recv() {
        match ev {
            crate::EngineEvent::ProxyExchange(x) => xs.push(*x),
            other => {
                let s = format!("{other:?}");
                eprintln!("b_probe event {}", s.chars().take(300).collect::<String>());
            }
        }
    }
    for x in xs {
        let t = x
            .started
            .duration_since(start)
            .map_or(0.0, |d| d.as_secs_f64());
        let body = String::from_utf8_lossy(x.request.body());
        let body: String = body.chars().take(600).collect();
        eprintln!(
            "b_probe +{t:6.1}s {} {}{} [{:?}] {body}",
            String::from_utf8_lossy(x.request.method().unwrap_or(b"?")),
            x.target.host,
            String::from_utf8_lossy(x.request.path().unwrap_or(b"/")),
            x.outcome
        );
    }
    eprintln!(
        "b_probe: {}s idle; refused {:?}; socket peers {peers:?}",
        wait.as_secs(),
        h.listener.stats().snapshot().hosts
    );
}

#[tokio::test]
async fn b_startup_and_idle_nothing_leaves() {
    startup_and_idle(idle(), false).await;
}

/// T2 with Hexglass loaded: it connects to its bridge directly (the bypass),
/// authenticates, and adds no request of its own: an unpacked extension with
/// no `update_url` makes no update call (measured on Chromium 156).
#[tokio::test]
async fn b_startup_and_idle_with_hexglass_nothing_leaves() {
    startup_and_idle(idle(), true).await;
}

#[tokio::test]
#[ignore = "60 s idle with Hexglass (note §11 T2); run with --ignored"]
async fn b_startup_and_long_idle_with_hexglass_nothing_leaves() {
    startup_and_idle(Duration::from_secs(60), true).await;
}

#[tokio::test]
#[ignore = "60 s idle (note §11 T2); run with --ignored"]
async fn b_startup_and_long_idle_nothing_leaves() {
    startup_and_idle(Duration::from_secs(60), false).await;
}

#[tokio::test]
async fn b_positive_control_an_unseeded_profile_shows_self_traffic() {
    let Some(found) = browser_or_skip("b_control") else {
        return;
    };
    let h = harness(scope_of(&["shop.test"]), true).await;
    // A fresh, unseeded profile, without any silencing flag.
    let dir = tempfile::Builder::new()
        .prefix("hexe-ctl-")
        .tempdir_in(profile::base_dir())
        .unwrap();
    let argv = bare_argv(
        dir.path(),
        h.addr().port(),
        &trust::pin(&h.ca),
        super::START_URL,
    );
    let (_peers, _, _) = run_and_watch(&found.path, argv, profile::base_dir(), idle()).await;
    let snap = h.listener.stats().snapshot();
    eprintln!("b_control: refused {:?}", snap.hosts);
    assert!(
        snap.self_traffic >= 1,
        "the harness sees self-traffic when nothing silences the browser"
    );
}

#[tokio::test]
async fn b_close_leaves_no_process_and_no_throwaway_profile() {
    let Some(found) = browser_or_skip("b_close") else {
        return;
    };
    let h = harness(scope_of(&["shop.test"]), true).await;
    let prof = profile::prepare_throwaway().unwrap();
    let path = prof.path.clone();
    let argv = test_argv(&spec_for(&h, &prof.path, super::START_URL), false);
    let running = super::process::spawn(&super::process::LaunchSpec {
        program: found.path.clone(),
        args: argv,
        tmpdir: prof.browser_tmp(),
    })
    .unwrap();
    let pgid = running.pid();
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(!group_members(pgid).is_empty(), "the browser runs");
    running.terminate(super::process::TERM_GRACE).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(group_members(pgid).is_empty(), "no orphan");
    let addr = h.addr();
    h.listener.shutdown().await;
    assert!(
        !super::listener_tests::is_hexe_listener(addr).await,
        "listener closed"
    );
    drop(prof);
    assert!(!path.exists(), "throwaway profile removed");
}

/// QA-1765 with the real browser: an origin whose certificate is invalid
/// (self-signed; it even carries the project CA certificate in its chain)
/// does not load behind the pin. The tester sees HEXE's own error page
/// naming the TLS failure, never the origin's content.
#[tokio::test]
async fn b_a_real_upstream_certificate_error_is_shown_not_hidden() {
    let Some(found) = browser_or_skip("b_upstream_tls") else {
        return;
    };
    let h = harness_with(
        scope_of(&["127.0.0.1"]),
        true,
        crate::net::UpstreamTls::default(),
    )
    .await;
    let hits = Arc::new(AtomicUsize::new(0));
    let (leaf, key) = self_signed();
    let origin = https_origin(hits.clone(), vec![leaf, h.ca.cert_der().clone()], key).await;
    let url = format!("https://127.0.0.1:{}/", origin.port());
    let prof = profile::prepare_throwaway().unwrap();
    let dom = run_to_end(
        &found.path,
        &test_argv(&spec_for(&h, &prof.path, &url), true),
        &prof.browser_tmp(),
        Duration::from_secs(60),
    )
    .await;
    eprintln!(
        "b_upstream_tls: {}",
        dom.chars().take(300).collect::<String>()
    );
    assert!(
        !dom.contains(MARKER),
        "the invalid origin's page never shows"
    );
    assert!(
        dom.contains("Secure connection to"),
        "HEXE's error page is shown: {dom}"
    );
    assert!(
        dom.to_ascii_lowercase().contains("certificate") || dom.contains("tls"),
        "it names the certificate failure: {dom}"
    );
    assert_eq!(hits.load(Ordering::SeqCst), 0, "no request reached it");
}

/// A plain HTTP origin serving `html` to every request.
async fn page_origin(html: String) -> std::net::SocketAddr {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let html = html.clone();
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut b = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") && head.len() < 65536 {
                    if s.read(&mut b).await.unwrap_or(0) == 0 {
                        return;
                    }
                    head.push(b[0]);
                }
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\n\
                     Connection: close\r\n\r\n{html}",
                    html.len()
                );
                let _ = s.write_all(resp.as_bytes()).await;
            });
        }
    });
    addr
}

/// Runs the browser on `url` for `wait`, then closes it.
async fn browse_for(browser: &Path, argv: Vec<OsString>, tmpdir: PathBuf, wait: Duration) {
    let running = super::process::spawn(&super::process::LaunchSpec {
        program: browser.to_path_buf(),
        args: argv,
        tmpdir,
    })
    .unwrap();
    tokio::time::sleep(wait).await;
    running.terminate(super::process::TERM_GRACE).await;
}

/// QA-1766: WebRTC never sends UDP around the proxy. A page in scope
/// opens a peer connection with a STUN server on a local UDP socket; with
/// the managed argv and seed nothing arrives there, while the positive
/// control (no flag, unseeded profile) shows the same page does send STUN —
/// so the harness can see it.
#[tokio::test]
async fn b_webrtc_sends_no_udp_around_the_proxy() {
    webrtc_case(false).await;
}

/// The same with Hexglass loaded (`docs/design/hexglass.md` §4).
#[tokio::test]
async fn b_webrtc_sends_no_udp_around_the_proxy_with_hexglass() {
    webrtc_case(true).await;
}

async fn webrtc_case(with_hexglass: bool) {
    webrtc_case_with(with_hexglass, false).await;
}

/// [`webrtc_case`], optionally with the BX-E probe extension loaded.
async fn webrtc_case_with(with_hexglass: bool, with_ext: bool) {
    let Some(found) = browser_or_skip("b_webrtc") else {
        return;
    };
    // STUN servers on loopback and, when the machine has one, on its LAN
    // address (what a hostile page would aim at: a public or LAN STUN).
    let lan = std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|u| u.connect("192.0.2.1:9").map(|()| u))
        .and_then(|u| u.local_addr())
        .ok()
        .map(|a| a.ip())
        .filter(|ip| !ip.is_unspecified() && !ip.is_loopback());
    let mut servers = vec![std::net::IpAddr::from([127, 0, 0, 1])];
    servers.extend(lan);
    let packets = Arc::new(AtomicUsize::new(0));
    let mut urls = Vec::new();
    for ip in &servers {
        let udp = tokio::net::UdpSocket::bind((*ip, 0)).await.unwrap();
        urls.push(format!("{{urls:'stun:{}'}}", udp.local_addr().unwrap()));
        let packets = packets.clone();
        tokio::spawn(async move {
            let mut buf = [0u8; 2048];
            while udp.recv_from(&mut buf).await.is_ok() {
                packets.fetch_add(1, Ordering::SeqCst);
            }
        });
    }
    let html = format!(
        "<!doctype html><title>rtc</title><script>\
         const pc = new RTCPeerConnection({{iceServers:[{}]}});\
         pc.createDataChannel('x');\
         pc.createOffer().then(o => pc.setLocalDescription(o));\
         </script>",
        urls.join(",")
    );
    let origin = page_origin(html).await;
    let url = format!("http://127.0.0.1:{}/", origin.port());
    let h = harness(scope_of(&["127.0.0.1"]), true).await;
    let wait = Duration::from_secs(6);

    let prof = profile::prepare_throwaway().unwrap();
    let mut spec = spec_for(&h, &prof.path, &url);
    let bridge = if with_hexglass {
        let b = hexglass(&h, &prof.path).await;
        spec.bridge_port = Some(b.local_addr().port());
        Some(b)
    } else {
        None
    };
    let _probe = if with_ext {
        let (port, _) = user_ext_egress::sentinel().await;
        let src = user_ext_egress::probe_extension(port, None, false, false);
        spec.user_extensions = user_ext_egress::install_probe(&prof.path, src.path());
        Some(src)
    } else {
        None
    };
    let argv = test_argv(&spec, false);
    browse_for(&found.path, argv, prof.browser_tmp(), wait).await;
    let managed = packets.load(Ordering::SeqCst);
    if let Some(b) = &bridge {
        let sessions = b.counters().sessions.load(Ordering::Relaxed);
        assert!(sessions >= 1, "Hexglass was loaded and connected");
    }

    let dir = tempfile::Builder::new()
        .prefix("hexe-ctl-")
        .tempdir_in(profile::base_dir())
        .unwrap();
    let argv = bare_argv(dir.path(), h.addr().port(), &trust::pin(&h.ca), &url);
    browse_for(&found.path, argv, profile::base_dir(), wait).await;
    let control = packets.load(Ordering::SeqCst) - managed;
    eprintln!("b_webrtc: servers {servers:?}; managed {managed} STUN packets, control {control}");
    assert!(
        control >= 1,
        "the control page sends STUN (harness sees UDP)"
    );
    assert_eq!(managed, 0, "no UDP around the proxy");
}

/// A test-only DevTools pipe to the browser (`--remote-debugging-pipe`,
/// refused by the production guard): our stdin/stdout become its fds 3/4
/// through `/bin/sh`, as R5's launcher does — no `unsafe`.
struct Cdp {
    child: tokio::process::Child,
    w: tokio::process::ChildStdin,
    r: tokio::io::BufReader<tokio::process::ChildStdout>,
    next: u64,
}

impl Cdp {
    fn spawn(browser: &Path, mut argv: Vec<OsString>, tmpdir: &Path) -> Self {
        argv.insert(0, "--remote-debugging-pipe".into());
        let mut cmd = tokio::process::Command::new("/bin/sh");
        cmd.arg("-c")
            .arg("exec 3<&0 4>&1 </dev/null >/dev/null; exec \"$0\" \"$@\"")
            .arg(browser)
            .args(argv)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .env("TMPDIR", tmpdir)
            .kill_on_drop(true)
            .process_group(0);
        for k in super::process::ENV_REMOVED {
            cmd.env_remove(k);
        }
        let mut child = cmd.spawn().unwrap();
        let w = child.stdin.take().unwrap();
        let r = tokio::io::BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            w,
            r,
            next: 0,
        }
    }

    async fn call(
        &mut self,
        method: &str,
        params: serde_json::Value,
        session: Option<&str>,
    ) -> serde_json::Value {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        self.next += 1;
        let id = self.next;
        let mut msg = serde_json::json!({ "id": id, "method": method, "params": params });
        if let Some(s) = session {
            msg["sessionId"] = s.into();
        }
        let mut bytes = serde_json::to_vec(&msg).unwrap();
        bytes.push(0);
        self.w.write_all(&bytes).await.unwrap();
        let read = async {
            loop {
                let mut buf = Vec::new();
                if self.r.read_until(0, &mut buf).await.unwrap_or(0) == 0 {
                    return serde_json::Value::Null;
                }
                buf.pop();
                let v: serde_json::Value = serde_json::from_slice(&buf).unwrap_or_default();
                if v["id"] == id {
                    return v;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(20), read)
            .await
            .unwrap_or_default()
    }

    async fn close(mut self) {
        if let (Some(pgid), Some(pid)) = (
            self.child
                .id()
                .and_then(|p| rustix::process::Pid::from_raw(p as i32)),
            self.child.id(),
        ) {
            if pid > 1 {
                let _ = rustix::process::kill_process_group(pgid, rustix::process::Signal::KILL);
            }
        }
        let _ = self.child.wait().await;
    }
}

/// Types `words` into the browser's own autocomplete (the internal
/// `chrome://omnibox` page runs the real providers, suggestions included)
/// one character at a time; returns the refusals that appeared meanwhile,
/// by host. `None` when the page could not be driven.
async fn type_in_omnibox(
    browser: &Path,
    argv: Vec<OsString>,
    tmpdir: &Path,
    h: &Harness,
    words: &[&str],
) -> Option<Vec<(String, Refusal, u64)>> {
    let mut cdp = Cdp::spawn(browser, argv, tmpdir);
    tokio::time::sleep(Duration::from_secs(2)).await;
    let t = cdp
        .call(
            "Target.createTarget",
            serde_json::json!({ "url": "chrome://omnibox" }),
            None,
        )
        .await;
    let tid = t["result"]["targetId"].as_str()?.to_owned();
    let a = cdp
        .call(
            "Target.attachToTarget",
            serde_json::json!({ "targetId": tid, "flatten": true }),
            None,
        )
        .await;
    let sid = a["result"]["sessionId"].as_str()?.to_owned();
    tokio::time::sleep(Duration::from_secs(2)).await;
    let before: std::collections::BTreeMap<_, _> = h
        .listener
        .stats()
        .snapshot()
        .hosts
        .into_iter()
        .map(|(host, _, n)| (host, n))
        .collect();
    for w in words {
        let js = format!(
            "(async () => {{ const deep = (r) => {{ const f = r.querySelector('#input-text'); \
             if (f) return f; for (const e of r.querySelectorAll('*')) {{ if (e.shadowRoot) \
             {{ const g = deep(e.shadowRoot); if (g) return g; }} }} return null; }}; \
             const inp = deep(document); inp.focus(); inp.value = ''; for (const ch of {}) \
             {{ inp.value += ch; inp.dispatchEvent(new Event('input', {{bubbles: true}})); \
             await new Promise(z => setTimeout(z, 150)); }} return inp.value; }})()",
            serde_json::to_string(w).unwrap()
        );
        let r = cdp
            .call(
                "Runtime.evaluate",
                serde_json::json!({ "expression": js, "awaitPromise": true, "returnByValue": true }),
                Some(&sid),
            )
            .await;
        if r["result"]["result"]["value"].as_str() != Some(*w) {
            eprintln!("omnibox page not driven: {r}");
            cdp.close().await;
            return None;
        }
    }
    tokio::time::sleep(Duration::from_secs(3)).await;
    cdp.close().await;
    let after = h.listener.stats().snapshot().hosts;
    Some(
        after
            .into_iter()
            .filter_map(|(host, why, n)| {
                let new = n - before.get(&host).copied().unwrap_or(0);
                (new > 0).then_some((host, why, new))
            })
            .collect(),
    )
}

/// QA-1768 (note §11 T3, automated): typing in the URL bar's autocomplete
/// sends nothing. The seeded profile's providers run on every keystroke and
/// no request leaves (only the measured sign-in residue may tick by); the
/// positive control — a stock profile — sends its default search engine a
/// suggestion request per keystroke, so the harness sees typing traffic.
/// Debug pages are enabled in `Local State` for the test only.
#[tokio::test]
async fn b_typing_in_the_omnibox_sends_nothing() {
    typing_case(false).await;
}

/// The same with Hexglass loaded (`docs/design/hexglass.md` §4).
#[tokio::test]
async fn b_typing_in_the_omnibox_sends_nothing_with_hexglass() {
    typing_case(true).await;
}

async fn typing_case(with_hexglass: bool) {
    typing_case_with(with_hexglass, false).await;
}

/// [`typing_case`], optionally with the BX-E probe extension loaded (its
/// own requests, to `*.ext.test` and a loopback sentinel, are not typing
/// traffic).
async fn typing_case_with(with_hexglass: bool, with_ext: bool) {
    let Some(found) = browser_or_skip("b_typing") else {
        return;
    };
    // The stock profile's background calls (not typing traffic) …
    const RESIDUE: [&str; 2] = ["accounts.google.com", "update.googleapis.com"];
    // … and the seeded one's, redirected to HEXE's reserved host (QA-1970).
    const SEEDED_RESIDUE: [&str; 2] = ["accounts.hexe.invalid", "update.hexe.invalid"];
    let words = ["ab", "abc", "example.c", "hexe qa typed words"];
    let debug = [("internal_only_uis_enabled", serde_json::json!(true))];
    let h = harness(scope_of(&["shop.test"]), true).await;

    let prof = profile::prepare_throwaway().unwrap();
    profile::seed_file(&prof.path.join("Local State"), &debug).unwrap();
    let mut spec = spec_for(&h, &prof.path, "about:blank");
    let bridge = if with_hexglass {
        let b = hexglass(&h, &prof.path).await;
        spec.bridge_port = Some(b.local_addr().port());
        Some(b)
    } else {
        None
    };
    let _probe = if with_ext {
        let (port, _) = user_ext_egress::sentinel().await;
        let src = user_ext_egress::probe_extension(port, None, false, false);
        spec.user_extensions = user_ext_egress::install_probe(&prof.path, src.path());
        Some(src)
    } else {
        None
    };
    let argv = test_argv(&spec, false);
    let Some(seeded) = type_in_omnibox(&found.path, argv, &prof.browser_tmp(), &h, &words).await
    else {
        panic!("the omnibox debug page could not be driven");
    };
    if let Some(b) = &bridge {
        let sessions = b.counters().sessions.load(Ordering::Relaxed);
        assert!(sessions >= 1, "Hexglass was loaded and connected");
    }

    let dir = tempfile::Builder::new()
        .prefix("hexe-ctl-")
        .tempdir_in(profile::base_dir())
        .unwrap();
    profile::seed_file(&dir.path().join("Local State"), &debug).unwrap();
    let argv = bare_argv(
        dir.path(),
        h.addr().port(),
        &trust::pin(&h.ca),
        "about:blank",
    );
    let control = type_in_omnibox(&found.path, argv, &profile::base_dir(), &h, &words)
        .await
        .unwrap_or_default();
    eprintln!("b_typing: seeded {seeded:?} · control {control:?}");
    assert!(
        control
            .iter()
            .any(|(host, _, _)| !RESIDUE.contains(&host.as_str())),
        "the stock profile sends typing traffic (harness sees it): {control:?}"
    );
    // QA-1771, the second layer: every host the stock profile sent typing
    // traffic to is refused *as self-traffic* (the self-traffic table knows
    // its suggestion endpoint), not merely as out of scope — so it is
    // refused with an empty scope too. (The scope here has a rule and block
    // is on, so a miss shows up as `OutOfScope` and nothing leaves.)
    let missed: Vec<_> = control
        .iter()
        .filter(|(_, why, _)| *why != Refusal::SelfTraffic)
        .collect();
    assert!(
        missed.is_empty(),
        "typing traffic the self-traffic table does not know: {missed:?}"
    );
    let leaked: Vec<_> = seeded
        .iter()
        .filter(|(host, _, _)| !SEEDED_RESIDUE.contains(&host.as_str()))
        .filter(|(host, _, _)| {
            !(with_ext && (host.ends_with(user_ext_egress::EXT_HOSTS) || host == "127.0.0.1"))
        })
        .collect();
    assert!(leaked.is_empty(), "typing sent requests: {leaked:?}");
}

/// Hexglass end to end (`docs/design/hexglass.md` §12 BX2, BX3): its menu
/// says `● HEXE · <project>` once HEXE's first `status` arrived (the round
/// trip), draws its fourteen rows with the page rows disabled for a reason,
/// and Chrome holds the four commands of the manifest; a page's own
/// WebSocket to the bridge port reaches it directly (the bypass) and is
/// refused before the upgrade (its Origin is the page's), so the bridge
/// keeps one session and counts the refusal.
#[tokio::test]
async fn b_hexglass_menu_connects_and_a_page_is_refused() {
    let Some(found) = browser_or_skip("b_hexglass") else {
        return;
    };
    let mut h = harness(scope_of(&["127.0.0.1"]), true).await;
    let prof = profile::prepare_throwaway().unwrap();
    let bridge = hexglass(&h, &prof.path).await;
    let port = bridge.local_addr().port();
    let html = format!(
        "<!doctype html><title>ws</title><script>\
         const ws = new WebSocket('ws://127.0.0.1:{port}/');\
         ws.onopen = () => {{ document.title = 'open'; }};\
         ws.onclose = () => {{ document.title = 'closed'; }};\
         </script>"
    );
    let origin = page_origin(html).await;
    let mut spec = spec_for(&h, &prof.path, "about:blank");
    spec.bridge_port = Some(port);
    let argv = test_argv(&spec, false);
    let mut cdp = Cdp::spawn(&found.path, argv, &prof.browser_tmp());
    tokio::time::sleep(Duration::from_secs(2)).await;
    let menu = format!(
        "chrome-extension://{}/ui/menu.html",
        super::extension::EXTENSION_ID
    );
    let t = cdp
        .call(
            "Target.createTarget",
            serde_json::json!({ "url": menu }),
            None,
        )
        .await;
    let tid = t["result"]["targetId"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let a = cdp
        .call(
            "Target.attachToTarget",
            serde_json::json!({ "targetId": tid, "flatten": true }),
            None,
        )
        .await;
    let sid = a["result"]["sessionId"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let eval = |js: &str| serde_json::json!({ "expression": js, "awaitPromise": true, "returnByValue": true });
    let mut status = String::new();
    for _ in 0..40 {
        let r = cdp
            .call(
                "Runtime.evaluate",
                eval(
                    "(document.getElementById('state')?.textContent ?? '') + ' ' + \
                     (document.getElementById('head')?.textContent ?? '')",
                ),
                Some(&sid),
            )
            .await;
        status = r["result"]["result"]["value"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        if status.starts_with("● ") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    // The rows, and the reason of a page row (the menu opened as a tab is
    // its own extension page: `not a web page`).
    let rows = cdp
        .call(
            "Runtime.evaluate",
            eval(
                "JSON.stringify([...document.querySelectorAll('button.row')].map(b => \
                 [b.dataset.row, b.getAttribute('aria-disabled'), b.title]))",
            ),
            Some(&sid),
        )
        .await;
    let rows: Vec<(String, String, String)> =
        serde_json::from_str(rows["result"]["result"]["value"].as_str().unwrap_or("[]"))
            .unwrap_or_default();
    // What Chrome made of the manifest's `commands` (the footer's truth).
    let commands = cdp
        .call(
            "Runtime.evaluate",
            eval(
                "chrome.commands.getAll().then(cs => JSON.stringify(cs.map(c => [c.name, c.shortcut])))",
            ),
            Some(&sid),
        )
        .await;
    let commands: Vec<(String, String)> = serde_json::from_str(
        commands["result"]["result"]["value"]
            .as_str()
            .unwrap_or("[]"),
    )
    .unwrap_or_default();
    // The page tries the bridge from its own origin.
    let page = format!("http://127.0.0.1:{}/", origin.port());
    cdp.call(
        "Target.createTarget",
        serde_json::json!({ "url": page }),
        None,
    )
    .await;
    // The page has loaded and its script has run once both are in: its own
    // request and the refusal of its WebSocket.
    let mut xs = h.exchanges();
    for _ in 0..crate::test_clock::polls(50) {
        let refused = bridge.counters().refused_upgrade.load(Ordering::Relaxed);
        if refused >= 1 && xs.iter().any(|x| x.target.port == origin.port()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        xs.extend(h.exchanges());
    }
    cdp.close().await;
    let c = bridge.counters();
    let n = |a: &std::sync::atomic::AtomicU64| a.load(Ordering::Relaxed);
    eprintln!(
        "b_hexglass: menu {status:?}, rows {rows:?}, commands {commands:?}; sessions {}, \
         refused upgrades {}, refused handshakes {}",
        n(&c.sessions),
        n(&c.refused_upgrade),
        n(&c.refused_auth)
    );
    assert_eq!(status, "● HEXE · b-test");
    assert_eq!(rows.len(), 17, "{rows:?}");
    let row = |id: &str| rows.iter().find(|r| r.0 == id).cloned().unwrap_or_default();
    assert_eq!(row("held").1, "false", "{rows:?}");
    assert_eq!(row("recast").1, "true", "{rows:?}");
    assert_eq!(row("recast").2, "not a web page", "{rows:?}");
    let names: Vec<&str> = commands.iter().map(|c| c.0.as_str()).collect();
    for want in ["_execute_action", "intercept", "recast", "scope"] {
        assert!(names.contains(&want), "{commands:?}");
    }
    // A fresh profile takes the manifest's suggested keys (BX3 spike, V on
    // Chromium 156; a kept profile may keep older ones: the footer says so).
    assert!(
        commands.contains(&("_execute_action".to_owned(), "Alt+G".to_owned())),
        "{commands:?}"
    );
    assert_eq!(n(&c.sessions), 1, "the page did not become a session");
    assert!(
        n(&c.refused_upgrade) >= 1,
        "the page reached the bridge and was refused"
    );
    assert_eq!(n(&c.refused_auth), 0);
    // The page itself, on another loopback port, still came through the
    // listener: only the bridge's port is bypassed.
    assert!(
        xs.iter().any(|x| x.target.port == origin.port()),
        "the page was proxied: {:?}",
        xs.iter().map(|x| &x.target).collect::<Vec<_>>()
    );
    bridge.shutdown().await;
}

#[path = "user_ext_egress_tests.rs"]
mod user_ext_egress;
