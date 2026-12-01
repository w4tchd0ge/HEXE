//! Playtest #6 (QA-2320) in a real pty: a `config.toml` that does not
//! parse never locks the user out. HEXE starts on the built-in defaults,
//! says which file and where in a first-frame dialog (`[ Open Settings ]` /
//! `[ Continue with defaults ]`), leaves the file byte for byte as it was,
//! and picks it up again as soon as it parses. Unix only (ptys).

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used)] // test code

mod support;

use std::time::{Duration, Instant};

use support::pty::{assert_restored, Spawn};

/// Generous: a debug build on a loaded CI box.
const EXIT: Duration = Duration::from_secs(30);

const TITLE: &str = "Config file not loaded";

#[test]
fn a_broken_config_starts_on_defaults_and_reloads_once_fixed() {
    // An invalid table header, the playtest's fat-fingered bracket.
    let mut run = Spawn::hexe().config("[[[ui\n").arg("--temp").spawn();
    run.wait_for_text(TITLE);
    run.wait_for_text("[ Open Settings ]");
    run.wait_for_text("[ Continue with defaults ]");
    let screen = run.screen_text();
    assert!(screen.contains("config.toml"), "names the file:\n{screen}");
    let path = run.root().join("cfg/config.toml");
    let before = std::fs::read_to_string(&path).unwrap();
    // Continue with defaults: the dialog closes, the app runs.
    run.write(b"\x1b");
    let deadline = Instant::now() + EXIT;
    while run.screen_text().contains(TITLE) {
        assert!(Instant::now() < deadline, "{}", run.diagnose());
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        before,
        "the broken file is never touched"
    );
    // Fixed in an editor: hot reload picks it up.
    std::fs::write(&path, "[proxy]\nlisten = \"127.0.0.1:0\"\n").unwrap();
    run.wait_for_text("loads again");
    run.write(b"\x11");
    run.wait_for_text("Quit");
    run.write(b"\r");
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
    assert_restored(&run);
}

#[test]
fn open_settings_shows_the_reason() {
    let mut run = Spawn::hexe().config("[[[ui\n").arg("--temp").spawn();
    run.wait_for_text("[ Open Settings ]");
    run.write(b"\r");
    run.wait_for_text("does not parse");
    run.wait_for_text("built-in defaults");
    run.write(b"\x11");
    run.wait_for_text("Quit");
    run.write(b"\r");
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
    assert_restored(&run);
}
