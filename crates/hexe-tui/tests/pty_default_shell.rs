//! The lens shell in a real pty: a config that names no shell draws it
//! with no word about shells; an old config naming the removed classic
//! shell (ST0) still starts, draws lens and says so once; a new user goes
//! through the lens first-start flow (statement, Your setup, the
//! tutorial question). Unix only (ptys).

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used)] // test code

mod support;

use std::time::{Duration, Instant};

use support::pty::{assert_restored, Spawn};

/// Generous: a debug build on a loaded CI box.
const EXIT: Duration = Duration::from_secs(30);

/// The start notice for `[ui] shell = "classic"`.
const REMOVED: &str = "classic shell removed · using lens";

fn quit(run: &mut support::pty::PtyRun) {
    run.write(b"\x11");
    run.wait_for_text("Quit");
    run.write(b"\r");
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
    assert_restored(run);
}

#[test]
fn no_shell_key_draws_lens_and_says_nothing_about_shells() {
    let mut run = Spawn::hexe().default_shell().spawn();
    run.wait_for_text("Traffic");
    // Give a start notice time to show, if one were owed.
    let settle = Instant::now() + Duration::from_millis(500);
    while Instant::now() < settle {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!run.raw_text().contains(REMOVED), "{}", run.diagnose());
    assert!(!run.screen_text().contains("classic"), "{}", run.diagnose());
    let config = std::fs::read_to_string(run.root().join("cfg/config.toml")).unwrap();
    assert!(
        !config.contains("shell"),
        "config.toml untouched:\n{config}"
    );
    quit(&mut run);
}

#[test]
fn an_old_classic_config_starts_in_lens_and_says_so_once() {
    let mut run = Spawn::hexe().shell_value("classic").spawn();
    run.wait_for_text(REMOVED);
    let screen = run.screen_text();
    assert!(screen.contains("Traffic"), "the lens shell:\n{screen}");
    // No framed panes: the classic chrome is gone.
    assert!(!screen.contains('┏') && !screen.contains('┌'), "{screen}");
    // A notice, not a config warning.
    assert!(!screen.contains("Config:"), "{screen}");
    let config = std::fs::read_to_string(run.root().join("cfg/config.toml")).unwrap();
    assert!(
        config.contains("shell = \"classic\""),
        "config.toml untouched:\n{config}"
    );
    quit(&mut run);
}

#[test]
fn a_new_user_gets_the_lens_first_start() {
    let mut run = Spawn::hexe().default_shell().first_run().spawn();
    run.wait_for_text("[ I understand ]");
    run.write(b"\r");
    // "Your setup" follows (first-run.md); Enter takes it as shown.
    run.wait_for_text("Your setup");
    run.wait_for_text("[ Use these ]");
    // The card ignores `Enter` for its first 400 ms (a held key from the
    // statement must not answer it).
    std::thread::sleep(std::time::Duration::from_millis(600));
    run.write(b"\r");
    // The lens first start asks how much help is wanted.
    run.wait_for_text("Welcome to HEXE");
    assert!(!run.raw_text().contains(REMOVED), "never drawn");
    run.write(b"\x11");
    run.wait_for_text("Quit");
    run.write(b"\r");
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
    assert_restored(&run);
}
