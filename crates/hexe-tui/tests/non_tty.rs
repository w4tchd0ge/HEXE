//! The binary must refuse to start without a TTY and must not emit any
//! terminal escape sequences (raw mode, alt screen, mouse capture) on the way out.

#![allow(clippy::expect_used)] // test code: a spawn failure should fail the test loudly

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// An empty home, so the developer's real `~/.config/hexe` (loaded before
/// the TTY check) can't change these tests' outcome.
fn empty_home() -> &'static Path {
    static DIR: OnceLock<tempfile::TempDir> = OnceLock::new();
    DIR.get_or_init(|| tempfile::tempdir().expect("temp dir"))
        .path()
}

/// Points `HOME` and every XDG base of `cmd` into `root`.
fn isolate(cmd: &mut Command, root: &Path) {
    cmd.env("HOME", root)
        .env("XDG_CONFIG_HOME", root.join(".config"))
        .env("XDG_DATA_HOME", root.join(".local/share"))
        .env("XDG_STATE_HOME", root.join(".local/state"))
        .env("XDG_CACHE_HOME", root.join(".cache"));
}

fn run_without_tty(envs: &[(&str, &str)]) -> std::process::Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hexe"));
    isolate(&mut cmd, empty_home());
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().expect("spawn hexe binary")
}

#[test]
fn refuses_to_start_without_tty_and_writes_no_escapes() {
    let out = run_without_tty(&[]);
    assert!(!out.status.success(), "must exit non-zero without a TTY");
    assert!(
        out.stdout.is_empty(),
        "stdout must stay clean: {:?}",
        String::from_utf8_lossy(&out.stdout)
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("needs an interactive terminal"),
        "stderr: {err:?}"
    );
    assert!(
        !err.contains('\x1b'),
        "no escape sequences on stderr: {err:?}"
    );
}

#[test]
fn test_panic_env_is_inert_without_tty() {
    // The QA panic aid only fires after the first frame; without a TTY we
    // must bail cleanly before ever touching the terminal.
    let out = run_without_tty(&[("HEXE_TEST_PANIC", "1")]);
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("panicked"), "stderr: {err:?}");
    assert!(
        err.contains("needs an interactive terminal"),
        "stderr: {err:?}"
    );
}

fn run_args_without_tty(args: &[&str]) -> std::process::Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hexe"));
    isolate(&mut cmd, empty_home());
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("spawn hexe binary")
}

#[test]
fn version_and_help_exit_zero_without_tty() {
    for flag in ["--version", "-V"] {
        let out = run_args_without_tty(&[flag]);
        assert!(out.status.success(), "{flag} must exit 0");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(stdout.trim(), format!("hexe {}", env!("CARGO_PKG_VERSION")));
        assert!(out.stderr.is_empty());
    }
    for flag in ["--help", "-h"] {
        let out = run_args_without_tty(&[flag]);
        assert!(out.status.success(), "{flag} must exit 0");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("Usage: hexe"), "stdout: {stdout:?}");
        assert!(stdout.contains("--log-dir"), "stdout: {stdout:?}");
        assert!(!stdout.contains('\x1b'), "no escapes: {stdout:?}");
        assert!(out.stderr.is_empty());
    }
}

#[test]
fn unknown_argument_exits_two_with_usage() {
    let out = run_args_without_tty(&["--bogus"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("unknown argument '--bogus'"),
        "stderr: {err:?}"
    );
    assert!(err.contains("Usage: hexe"), "stderr: {err:?}");
}

#[test]
fn no_log_dir_created_without_tty() {
    // Logging starts only after the TTY check, so a refused start leaves
    // nothing on disk.
    let tmp = tempfile::tempdir().expect("temp dir");
    let dir = tmp.path().join("logs");
    let out = run_args_without_tty(&["--log-dir", dir.to_str().expect("utf-8 temp dir")]);
    assert!(!out.status.success());
    assert!(!dir.exists(), "log dir must not be created: {dir:?}");
}
