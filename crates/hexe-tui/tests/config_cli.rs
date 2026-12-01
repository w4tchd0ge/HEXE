//! Config-related command-line behavior of the `hexe` binary.

#![allow(clippy::expect_used)] // test code: a spawn failure should fail the test loudly

use std::process::{Command, Stdio};

/// A scratch `HOME` and XDG bases, so no run here reads the developer's
/// config or moves their real pre-rename directories.
fn isolated(home: &std::path::Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_hexe"));
    cmd.env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env("XDG_STATE_HOME", home.join(".local/state"))
        .env("XDG_CACHE_HOME", home.join(".cache"));
    cmd
}

fn run(args: &[&str]) -> std::process::Output {
    let home = tempfile::tempdir().expect("temp dir");
    isolated(home.path())
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("spawn hexe binary")
}

#[test]
fn print_default_config_prints_the_embedded_file() {
    let out = run(&["--print-default-config"]);
    assert!(out.status.success());
    assert!(
        out.stderr.is_empty(),
        "{:?}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8(out.stdout).expect("utf-8");
    assert_eq!(stdout, include_str!("../assets/config.default.toml"));
    // It is a usable config.toml as printed.
    let table: toml::Table = toml::from_str(&stdout).expect("valid TOML");
    for section in ["ui", "mouse", "editors", "proxy", "logging"] {
        assert!(table.contains_key(section), "[{section}] missing");
    }
    assert!(!stdout.contains('\x1b'));
}

#[test]
fn print_default_config_needs_no_tty_or_config_dir() {
    // Works even with a broken --config-dir: nothing is loaded.
    let tmp = tempfile::tempdir().expect("temp dir");
    std::fs::write(tmp.path().join("config.toml"), "[[[").expect("write");
    let dir = tmp.path().to_str().expect("utf-8 temp dir");
    let out = run(&["--config-dir", dir, "--print-default-config"]);
    assert!(out.status.success());
}

#[test]
fn help_lists_config_flags() {
    let out = run(&["--help"]);
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("--config-dir"), "{stdout}");
    assert!(stdout.contains("--print-default-config"), "{stdout}");
}

#[test]
fn config_dir_needs_a_value() {
    let out = run(&["--config-dir"]);
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("--config-dir needs a value"), "{err}");
}

/// Runs `hexe --config-dir <dir> --log-dir <tmp>/logs` without a TTY.
fn run_with_config(dir: &std::path::Path) -> (std::process::Output, tempfile::TempDir) {
    let logs = tempfile::tempdir().expect("temp dir");
    let log_dir = logs.path().join("logs");
    let out = isolated(logs.path())
        .arg("--config-dir")
        .arg(dir)
        .arg("--log-dir")
        .arg(&log_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("spawn hexe binary");
    (out, logs)
}

/// Playtest #6 (QA-2320): a config that does not load never stops HEXE.
/// It is reported (file, line, column) before any setup, the run goes on
/// on the built-in defaults (here as far as the TTY check), and the file is
/// left byte for byte as it was.
#[test]
fn broken_config_is_reported_and_startup_goes_on_on_defaults() {
    let tmp = tempfile::tempdir().expect("temp dir");
    let text = "[ui]\ntheme = \"dark\"\n\n[mouse]\nscroll_lines = \"three\"\n";
    std::fs::write(tmp.path().join("config.toml"), text).expect("write");
    let (out, _logs) = run_with_config(tmp.path());
    assert!(out.stdout.is_empty());
    let err = String::from_utf8_lossy(&out.stderr);
    let want = format!(
        "hexe: config: {}:5:16: ",
        tmp.path().join("config.toml").display()
    );
    assert!(err.starts_with(&want), "{err}");
    assert!(err.contains("built-in defaults"), "{err}");
    assert!(!err.contains("config error"), "{err}");
    assert!(!err.contains('\x1b'), "no escapes: {err:?}");
    // It went on, as far as this non-TTY run can.
    assert!(err.contains("needs an interactive terminal"), "{err}");
    let after = std::fs::read_to_string(tmp.path().join("config.toml")).expect("read");
    assert_eq!(after, text, "the broken file is never touched");
}

#[test]
fn unparseable_config_goes_on_too() {
    let tmp = tempfile::tempdir().expect("temp dir");
    std::fs::write(tmp.path().join("config.toml"), "[[[ui\n").expect("write");
    let (out, _logs) = run_with_config(tmp.path());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("config.toml:1:"), "{err}");
    assert!(err.contains("needs an interactive terminal"), "{err}");
}

#[test]
fn broken_keymap_is_reported_naming_the_keymap_and_goes_on() {
    let tmp = tempfile::tempdir().expect("temp dir");
    std::fs::write(
        tmp.path().join("keymap.toml"),
        "[global]\n\"app.help\" = 7\n",
    )
    .expect("write");
    let (out, _logs) = run_with_config(tmp.path());
    let err = String::from_utf8_lossy(&out.stderr);
    let want = format!("{}:2:", tmp.path().join("keymap.toml").display());
    assert!(err.contains(&want), "{err}");
    assert!(err.contains("needs an interactive terminal"), "{err}");
}

#[test]
fn unknown_keymap_action_does_not_stop_startup() {
    let tmp = tempfile::tempdir().expect("temp dir");
    std::fs::write(
        tmp.path().join("keymap.toml"),
        "[global]\n\"app.frobnicate\" = \"f12\"\n",
    )
    .expect("write");
    let (out, _logs) = run_with_config(tmp.path());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("config error"), "{err}");
    assert!(err.contains("needs an interactive terminal"), "{err}");
}

#[test]
fn config_with_only_warnings_gets_past_the_config_check() {
    let tmp = tempfile::tempdir().expect("temp dir");
    std::fs::write(tmp.path().join("config.toml"), "future_key = 1\n").expect("write");
    let (out, _logs) = run_with_config(tmp.path());
    // Fails only for the missing TTY.
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("needs an interactive terminal"), "{err}");
    assert!(!err.contains("config error"), "{err}");
}
