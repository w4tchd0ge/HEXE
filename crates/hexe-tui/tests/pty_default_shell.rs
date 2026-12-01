//! U7 in a real pty: a config that names no shell draws the lens shell; an
//! existing user (statement acknowledged before) is told once, in a dialog
//! whose default keeps lens and whose `Use classic` writes `[ui] shell`;
//! that it was shown is remembered in the machine-local state directory,
//! never in `config.toml`; a new user goes through the lens first-start
//! flow (statement, Your terminal, the tutorial question) and is never told.
//! Unix only (ptys).

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used)] // test code

mod support;

use std::path::Path;
use std::time::{Duration, Instant};

use support::pty::{assert_restored, Spawn};

/// Generous: a debug build on a loaded CI box.
const EXIT: Duration = Duration::from_secs(30);

const NOTE: &str = "The lens shell is now the default";

/// Waits until `path` holds `needle`.
fn wait_file(path: &Path, needle: &str, why: &str) {
    let deadline = Instant::now() + EXIT;
    while !std::fs::read_to_string(path)
        .unwrap_or_default()
        .contains(needle)
    {
        assert!(Instant::now() < deadline, "{why}: {}", path.display());
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn quit(run: &mut support::pty::PtyRun) {
    run.write(b"\x11");
    run.wait_for_text("Quit");
    run.write(b"\r");
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
    assert_restored(run);
}

#[test]
fn an_existing_user_is_told_once_and_enter_keeps_lens() {
    let mut run = Spawn::hexe().default_shell().spawn();
    run.wait_for_text(NOTE);
    run.wait_for_text("Settings › Display › Shell");
    run.wait_for_text("[ Keep lens ]");
    run.write(b"\r");
    let deadline = Instant::now() + EXIT;
    while run.screen_text().contains(NOTE) {
        assert!(Instant::now() < deadline, "{}", run.diagnose());
        std::thread::sleep(Duration::from_millis(50));
    }
    let screen = run.screen_text();
    assert!(screen.contains("Traffic"), "the lens shell:\n{screen}");
    // QA-2563: the run was given its own `--data-dir`, so its tutorial
    // state is kept there and the platform state directory (here a scratch
    // `XDG_STATE_HOME`; on a developer's machine the real one) is not
    // written to.
    let state = run.root().join("data/tutorial.toml");
    wait_file(&state, "shell_default_noted = true", "not remembered");
    let user_state = run.root().join(".local/state/hexe/tutorial.toml");
    assert!(
        !user_state.exists(),
        "the user's own tutorial state was written: {}",
        user_state.display()
    );
    let config = std::fs::read_to_string(run.root().join("cfg/config.toml")).unwrap();
    assert!(
        !config.contains("shell"),
        "config.toml untouched:\n{config}"
    );
    quit(&mut run);
}

#[test]
fn use_classic_switches_and_writes_the_key() {
    let mut run = Spawn::hexe().default_shell().spawn();
    run.wait_for_text("[ Use classic ]");
    run.write(b"y");
    let config = run.root().join("cfg/config.toml");
    wait_file(&config, "shell = \"classic\"", "not written");
    // The classic tab bar is back.
    run.wait_for_text("Dashboard");
    assert!(!run.screen_text().contains(NOTE), "{}", run.diagnose());
    quit(&mut run);
}

#[test]
fn a_new_user_gets_the_lens_first_start_and_no_note() {
    let mut run = Spawn::hexe().default_shell().first_run().spawn();
    run.wait_for_text("[ I understand ]");
    run.write(b"\r");
    run.wait_for_text("Your terminal");
    run.wait_for_text("[ Use this ]");
    run.write(b"\r");
    // "Your colours" follows (onboarding.md §7); Enter uses the defaults.
    run.wait_for_text("Your colours");
    run.write(b"\r");
    // The lens first start asks how much help is wanted.
    run.wait_for_text("Welcome to HEXE");
    assert!(!run.screen_text().contains(NOTE), "{}", run.diagnose());
    assert!(!run.raw_text().contains(NOTE), "never drawn");
    run.write(b"\x11");
    run.wait_for_text("Quit");
    run.write(b"\r");
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
    assert_restored(&run);
}
