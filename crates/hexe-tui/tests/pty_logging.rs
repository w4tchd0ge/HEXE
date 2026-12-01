//! End-to-end logging checks that need a real terminal: the binary runs under
//! a pseudo-terminal provided by util-linux `script(1)`. Linux only; the tests
//! skip (pass with a note) when `script` is not installed.
//!
//! Covers [A7]: the log file is flushed on a UI-thread panic and on SIGTERM
//! (the `WorkerGuard` outlives the hand-built runtime), and the crash report
//! is written owner-only and announced on stderr after the terminal restore.
//!
//! Isolation (QA W1): before W1 these runs read the developer's real config
//! directory, so a broken `config.toml`/`keymap.toml` there (another session
//! experimenting) made hexe exit 1 before the panic or the SIGTERM, and
//! both tests failed together. Every run now gets its own config, data and
//! log directories *and* a scratch `HOME`/XDG base, a hard timeout, and
//! failure messages that carry stderr and the log.

#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used)] // test code

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// Upper bound on one pty run; a hang fails with diagnostics instead of
/// stalling the suite.
const RUN_TIMEOUT: Duration = Duration::from_secs(120);

fn have_script() -> bool {
    Command::new("script")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Runs `shell` (a `sh -c` script) under a pty with `home` as `HOME` and
/// every XDG base, so nothing can fall back to the real home. `TERM=dumb`
/// skips the kitty capability query so nothing waits for a terminal reply.
/// Panics (after killing the run) if it takes longer than [`RUN_TIMEOUT`].
fn run_in_pty(shell: &str, home: &Path, envs: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new("script");
    cmd.args(["-q", "-e", "-c", shell, "/dev/null"])
        .env("TERM", "dumb")
        .env_remove("HEXE_LOG")
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env("XDG_STATE_HOME", home.join(".local/state"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let child = cmd.spawn().expect("spawn script(1)");
    let pid = child.id();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    match rx.recv_timeout(RUN_TIMEOUT) {
        Ok(out) => out.expect("wait for script(1)"),
        Err(_) => {
            // script(1) owns the session; killing it hangs up hexe too.
            let _ = Command::new("kill")
                .args(["-KILL", &pid.to_string()])
                .status();
            panic!("pty run exceeded {RUN_TIMEOUT:?}: {shell}");
        }
    }
}

/// What a failed assertion needs to say why: exit status, both streams and
/// the log.
fn diagnose(out: &Output, logs: &Path) -> String {
    let log = if logs.is_dir() {
        log_text(logs)
    } else {
        "<no log dir>".to_owned()
    };
    format!(
        "status: {:?}\nstdout: {:?}\nstderr: {}\nlog:\n{log}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// Arguments that keep the engine inside `tmp` (W1): its own data dir (CA,
/// history) and a config whose proxy listens on a free loopback port, so a
/// test run never touches the user's CA or port 8080.
fn isolated(tmp: &Path) -> String {
    let cfg = tmp.join("cfg");
    fs::create_dir_all(&cfg).unwrap();
    fs::write(
        cfg.join("config.toml"),
        "[proxy]\nlisten = \"127.0.0.1:0\"\n\n[startup]\nmode = \"last\"\nwalkthrough_seen = true\n",
    )
    .unwrap();
    format!(
        "--config-dir '{}' --data-dir '{}'",
        cfg.display(),
        tmp.join("data").display()
    )
}

fn log_text(dir: &Path) -> String {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .expect("log dir exists")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "log"))
        .collect();
    files.sort();
    files
        .iter()
        .map(|f| fs::read_to_string(f).unwrap())
        .collect()
}

fn mode(p: &Path) -> u32 {
    fs::metadata(p).unwrap().permissions().mode() & 0o777
}

#[test]
fn ui_panic_writes_crash_report_and_flushes_log() {
    if !have_script() {
        eprintln!("skipping: script(1) not available");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let logs = tmp.path().join("logs");
    let shell = format!(
        "'{}' --log-dir '{}' {}",
        env!("CARGO_BIN_EXE_hexe"),
        logs.display(),
        isolated(tmp.path())
    );
    let out = run_in_pty(&shell, tmp.path(), &[("HEXE_TEST_PANIC", "1")]);
    let screen = String::from_utf8_lossy(&out.stdout);
    assert_eq!(
        out.status.code(),
        Some(101),
        "panic exit code: {}",
        diagnose(&out, &logs)
    );

    let log = log_text(&logs);
    assert!(log.contains("hexe starting"), "{log}");
    assert!(
        log.contains("panic: HEXE_TEST_PANIC=1"),
        "panic logged and flushed while unwinding: {log}"
    );
    assert!(!log.contains('\x1b'), "no escapes in the log: {log:?}");

    let crash_dir = logs.join("crash");
    let reports: Vec<PathBuf> = fs::read_dir(&crash_dir)
        .expect("crash dir")
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(reports.len(), 1, "{reports:?}");
    let report = fs::read_to_string(&reports[0]).unwrap();
    assert!(report.contains("message:  HEXE_TEST_PANIC=1"), "{report}");
    assert!(report.contains("hexe starting"), "log tail: {report}");
    assert_eq!(mode(&logs), 0o700);
    assert_eq!(mode(&crash_dir), 0o700);
    assert_eq!(mode(&reports[0]), 0o600);

    // The path is printed after the terminal was restored (alt screen left).
    let leave = screen.rfind("\x1b[?1049l").expect("alt screen left");
    let note = screen
        .find("hexe: crash report written to")
        .expect("crash path printed");
    assert!(
        leave < note,
        "path printed on the normal screen: {screen:?}"
    );
}

#[test]
fn sigterm_exits_cleanly_and_flushes_log() {
    if !have_script() {
        eprintln!("skipping: script(1) not available");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let logs = tmp.path().join("logs");
    // Start hexe in the background on the pty, wait until it has set up the
    // terminal (signal handlers are installed before that line is logged),
    // then SIGTERM it and report its exit code. `ready=0` in a failure
    // means hexe never got that far (waited up to 60 s for slow hosts).
    let shell = format!(
        r#"'{bin}' --log-dir '{dir}' {iso} </dev/tty & p=$!
i=0; ready=1
until grep -qs 'kitty keyboard enhancement' '{dir}'/hexe.*.log; do
  i=$((i+1)); [ $i -gt 1200 ] && {{ ready=0; break; }}; sleep 0.05
done
kill -TERM $p; wait $p; echo "hexe-exit=$? ready=$ready""#,
        bin = env!("CARGO_BIN_EXE_hexe"),
        dir = logs.display(),
        iso = isolated(tmp.path())
    );
    let out = run_in_pty(&shell, tmp.path(), &[]);
    let screen = String::from_utf8_lossy(&out.stdout);
    assert!(
        screen.contains("hexe-exit=0 ready=1"),
        "clean exit: {}",
        diagnose(&out, &logs)
    );
    let log = log_text(&logs);
    assert!(
        log.lines()
            .last()
            .is_some_and(|l| l.contains("hexe exiting")),
        "exit line flushed: {log}"
    );
}
