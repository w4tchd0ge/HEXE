//! Jobs and the end of hexe, in a real pty (QA-151): closing the terminal
//! (SIGHUP, which the kernel sends to hexe when the pty goes away) runs
//! the same orderly shutdown as SIGTERM: every process of a running job
//! is stopped (a grandchild, a `setsid` child, one that ignores SIGTERM)
//! and the job is stored as cancelled.
//!
//! Only a fake `nmap` (a shell script) on a sanitized `PATH` ever runs,
//! never a real tool. The fake is written once, before any test of this
//! binary spawns anything, so no fork can inherit its write handle
//! (ETXTBSY). Linux only (`setsid(1)`, `/proc`).

#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used)] // test code

mod support;

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use support::pty::{PtyRun, Spawn, WAIT};

/// Generous: a debug build on a loaded box.
const EXIT: Duration = Duration::from_secs(30);

/// The fake `nmap`: records its pid and its descendants' in
/// `$QA_DIR/pids.log`, then runs until stopped.
const FAKE_NMAP: &str = r#"#!/bin/sh
case "$1" in --version|-V) echo "Nmap version 7.94 ( fake )"; exit 0;; esac
echo "main $$" >> "$QA_DIR/pids.log"
sh -c 'echo "grandchild $$" >> "$QA_DIR/pids.log"; exec sleep 7773' &
setsid sh -c 'echo "setsid $$" >> "$QA_DIR/pids.log"; exec sleep 7774' &
sh -c 'trap "" TERM; echo "ignterm $$" >> "$QA_DIR/pids.log"; while :; do sleep 1; done' &
echo started
exec sleep 7777
"#;

/// The processes the fake starts.
const TREE: [&str; 4] = ["main", "grandchild", "setsid", "ignterm"];

/// A directory with the fake `nmap` and the few utilities it needs
/// (symlinks), written once per test binary.
fn fake_bin() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("hexe-pty-jobs-bin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for tool in ["sh", "sleep", "setsid"] {
            let real = ["/usr/bin", "/bin"]
                .iter()
                .map(|d| Path::new(d).join(tool))
                .find(|p| p.exists())
                .unwrap_or_else(|| panic!("{tool} not found"));
            std::os::unix::fs::symlink(real, dir.join(tool)).unwrap();
        }
        let nmap = dir.join("nmap");
        std::fs::write(&nmap, FAKE_NMAP).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&nmap, std::fs::Permissions::from_mode(0o755)).unwrap();
        dir
    })
}

/// The pids in `pids.log`, by name.
fn pids(qa: &Path) -> Vec<(String, String)> {
    std::fs::read_to_string(qa.join("pids.log"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (name, pid) = l.split_once(' ')?;
            Some((name.to_owned(), pid.trim().to_owned()))
        })
        .collect()
}

/// Whether `pid` is a live process (not gone, not a zombie).
fn running(pid: &str) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|st| {
        st.rsplit_once(')')
            .and_then(|(_, rest)| rest.split_whitespace().next())
            .is_some_and(|state| state != "Z")
    })
}

/// SIGKILLs whatever a failed test left behind.
fn reap(list: &[(String, String)]) {
    for (_, pid) in list {
        let _ = std::process::Command::new("kill")
            .args(["-9", pid])
            .stderr(std::process::Stdio::null())
            .status();
    }
}

/// hexe with the fake on `PATH`, a job running the fake's process tree.
fn start_job() -> (PtyRun, tempfile::TempDir) {
    let bin = fake_bin();
    let qa = tempfile::tempdir().unwrap();
    let mut run = Spawn::hexe()
        .size(30, 100)
        .config("[jobs]\nkill_grace_ms = 500\n")
        .env("PATH", bin.to_str().unwrap())
        .env("QA_DIR", qa.path().to_str().unwrap())
        .spawn();
    run.wait_for_text("Traffic");
    // The engine is attached (the form needs it to review): the Traffic
    // empty state names the bound port instead of the configured `:0`.
    run.wait_until("the engine to attach", WAIT, |raw| {
        let mut p = support::pty::parser(30, 100);
        p.process(raw);
        let screen = p.screen().contents();
        screen.contains("/cert") && !screen.contains(":0/cert")
    });
    // Tools tab (Alt+Shift+J), Run a tool (n), target, review.
    run.write(b"\x1bJ");
    run.wait_for_text("Jobs");
    run.write(b"n");
    run.wait_for_text("Run a tool");
    run.write(b"10.0.0.7");
    run.write(b"\r");
    run.wait_for_text("Run nmap?");
    // Not in scope (no scope rules): Cancel is the default; Tab, Enter.
    run.write(b"\t");
    run.write(b"\r");
    let end = Instant::now() + WAIT;
    while pids(qa.path()).len() < TREE.len() {
        if Instant::now() > end {
            reap(&pids(qa.path()));
            panic!(
                "the job's processes never all started: {:?}\n{}",
                pids(qa.path()),
                run.diagnose()
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    (run, qa)
}

/// After hexe is gone: no process of the job survives, and the job is
/// stored as cancelled.
fn assert_all_stopped_and_cancelled(run: &PtyRun, qa: &Path) {
    let tree = pids(qa);
    let names: Vec<&str> = tree.iter().map(|(n, _)| n.as_str()).collect();
    for want in TREE {
        assert!(names.contains(&want), "{want} missing from {tree:?}");
    }
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        let left: Vec<_> = tree.iter().filter(|(_, p)| running(p)).collect();
        if left.is_empty() {
            break;
        }
        if Instant::now() > end {
            reap(&tree);
            panic!("job processes survived hexe: {left:?}\n{}", run.log());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    // F5: jobs (assets tables) live in the one engagement DB (the history file).
    let db = run.root().join("data/projects/default/history.sqlite");
    let conn = rusqlite::Connection::open(&db).unwrap();
    let states: Vec<String> = conn
        .prepare("SELECT state FROM jobs")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(states, ["cancelled"], "{}", run.log());
}

/// QA-151: SIGHUP (the terminal window closed) stops the whole job tree
/// and stores the job as cancelled, as SIGTERM does.
#[test]
fn sighup_stops_every_job_process_and_stores_it_cancelled() {
    let (mut run, qa) = start_job();
    run.signal("HUP");
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.signal, None, "not killed by the signal: {exit:?}");
    assert_eq!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
    assert_all_stopped_and_cancelled(&run, qa.path());
    let log = run.log();
    assert!(log.contains("SIGHUP"), "{log}");
}

/// The same with SIGTERM, for comparison (it already worked).
#[test]
fn sigterm_stops_every_job_process_and_stores_it_cancelled() {
    let (mut run, qa) = start_job();
    run.signal("TERM");
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
    assert_all_stopped_and_cancelled(&run, qa.path());
}
