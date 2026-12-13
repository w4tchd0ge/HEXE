//! The non-blocking startup probes (A6, QA-6, UX A4 R14) in a real pty:
//! the test plays the terminal and answers (or not) the kitty keyboard
//! query, the OSC 11 background query and the DA1 sentinel.
//!
//! - A terminal that never answers: the first frame is drawn before the
//!   queries, keys typed during the 1 s cap are replayed afterwards, and
//!   no kitty flags are pushed.
//! - A kitty terminal with a light background: the theme switches to light,
//!   the flags are pushed after the reply and popped on exit.
//! - A terminal that answers with garbage (an over-long OSC 11, malformed
//!   sequences): no crash, the theme stays dark, no junk keystrokes.
//! - SIGTERM while the probe runs restores the terminal.
//!
//! Unix only (ptys, signals).

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used)] // test code

mod support;

use std::time::Duration;

use support::pty::{assert_restored, find, parser, rfind, PtyRun, Spawn, WAIT};

/// Generous: a debug build on a loaded CI box.
const EXIT: Duration = Duration::from_secs(30);
const KITTY_QUERY: &[u8] = b"\x1b[?u";
const BACKGROUND_QUERY: &[u8] = b"\x1b]11;?\x1b\\";
const DA1_QUERY: &[u8] = b"\x1b[c";
/// `CSI > 31 u`: disambiguate, event types, alternate keys, all keys as
/// escape codes and associated text (`terminal::KEYBOARD_FLAGS`).
const KITTY_PUSH: &[u8] = b"\x1b[>31u";
const KITTY_POP: &[u8] = b"\x1b[<1u";
/// The light palette's `bg` (#fbfbfc) as a truecolor background.
const LIGHT_BG: &[u8] = b"48;2;251;251;252";
/// The dark palette's `bg` (#16181d).
const DARK_BG: &[u8] = b"48;2;22;24;29";

/// A terminal that may answer: `TERM` is not `dumb`, theme `auto` in
/// truecolor, no `COLORFGBG` hint.
fn probing() -> Spawn {
    Spawn::hexe()
        .env("TERM", "xterm-256color")
        .env("COLORFGBG", "")
        .config("[ui]\ntheme = \"auto\"\ncolor = \"truecolor\"\n")
}

/// Waits for the queries; returns their offset in the output and checks
/// the first frame was already on screen when they were written.
fn wait_for_queries(run: &mut PtyRun) -> usize {
    run.wait_until("the probe queries", WAIT, |raw| {
        find(raw, DA1_QUERY).is_some()
    });
    let raw = run.raw();
    let at = find(&raw, DA1_QUERY).unwrap();
    let mut before = parser(30, 100);
    before.process(&raw[..at]);
    assert!(
        before.screen().contents().contains("Traffic"),
        "the first frame precedes the queries\n{}",
        run.diagnose()
    );
    at
}

/// Quits through the dialog (`quit_key` opens it) and checks the exit.
fn quit(run: &mut PtyRun, quit_key: &[u8]) {
    run.write(quit_key);
    run.wait_for_text("Quit");
    run.write(b"\r");
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
    assert_restored(run);
}

#[test]
fn a_silent_terminal_gets_a_frame_first_and_keys_typed_meanwhile_are_replayed() {
    let mut run = probing().spawn();
    let at = wait_for_queries(&mut run);
    let raw = run.raw();
    let queries = &raw[..at + DA1_QUERY.len()];
    assert!(find(queries, KITTY_QUERY).is_some(), "{}", run.diagnose());
    assert!(
        find(queries, BACKGROUND_QUERY).is_some(),
        "{}",
        run.diagnose()
    );
    // Ctrl+Q typed while the probe still owns stdin (it waits up to 1 s):
    // it must not be lost.
    run.write(b"\x11");
    run.wait_for_text("Quit");
    run.wait_for_log("terminal probe");
    let log = run.log();
    assert!(log.contains("answered=false"), "{log}");
    // No reply, so no kitty flags and the dark theme.
    assert!(find(&run.raw(), KITTY_PUSH).is_none(), "{}", run.diagnose());
    assert!(find(&run.raw(), LIGHT_BG).is_none(), "{}", run.diagnose());
    run.write(b"\r");
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
    assert_restored(&run);
}

#[test]
fn a_kitty_terminal_with_a_light_background_rethemes_and_pushes_the_flags() {
    let mut run = probing().spawn();
    let at = wait_for_queries(&mut run);
    assert!(find(&run.raw()[..at], DARK_BG).is_some(), "dark until told");
    run.write(b"\x1b[?1u\x1b]11;rgb:ffff/ffff/ffff\x1b\\\x1b[?62;22c");
    run.wait_until("the light theme", WAIT, |raw| {
        raw.get(at..).is_some_and(|r| find(r, LIGHT_BG).is_some())
    });
    run.wait_until("the kitty flags", WAIT, |raw| {
        raw.get(at..).is_some_and(|r| find(r, KITTY_PUSH).is_some())
    });
    run.wait_for_log("terminal probe");
    let log = run.log();
    assert!(
        log.contains("kitty=true") && log.contains("answered=true"),
        "{log}"
    );
    // Input in the kitty encoding: Ctrl+Q is `CSI 113 ; 5 u`.
    quit(&mut run, b"\x1b[113;5u");
    let raw = run.raw();
    let push = rfind(&raw, KITTY_PUSH).unwrap();
    let pop = rfind(&raw, KITTY_POP).expect("flags popped on exit");
    assert!(push < pop, "{}", run.diagnose());
}

#[test]
fn a_terminal_answering_garbage_does_not_crash_or_type() {
    let mut run = probing().spawn();
    let at = wait_for_queries(&mut run);
    // An over-long OSC 11 reply, malformed sequences, invalid UTF-8, an
    // unparsable colour, then the sentinel.
    let mut junk = b"\x1b]11;rgb:".to_vec();
    junk.extend(std::iter::repeat_n(b'f', 20_000));
    junk.extend_from_slice(b"\x1b\\\x1b[\x1b]11;rgb:zz/zz/zz\x07\x1b]11;\xff\xfe\x07");
    junk.extend_from_slice(b"\x1b[?62c");
    run.write(&junk);
    run.wait_for_log("terminal probe");
    let log = run.log();
    assert!(log.contains("answered=true"), "{log}");
    // Still dark, nothing typed: the screen is the plain Traffic view with
    // no dialog or palette open, and input works.
    assert!(
        run.raw()
            .get(at..)
            .is_some_and(|r| find(r, LIGHT_BG).is_none()),
        "{}",
        run.diagnose()
    );
    quit(&mut run, b"\x11");
}

#[test]
fn sigterm_during_the_probe_restores_the_terminal() {
    let mut run = probing().spawn();
    wait_for_queries(&mut run);
    run.signal("TERM");
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
    assert!(find(&run.raw(), KITTY_PUSH).is_none(), "{}", run.diagnose());
    assert_restored(&run);
}

/// A cap far beyond the test's own waits, so "before the cap" is not a
/// race with a loaded CI box.
const LONG_CAP_MS: &str = "20000";

#[test]
fn the_first_frame_and_typed_keys_come_before_the_probe_cap() {
    let mut run = probing().env("HEXE_TEST_PROBE_CAP_MS", LONG_CAP_MS).spawn();
    // The frame is drawn before the queries are even written.
    wait_for_queries(&mut run);
    assert!(!run.log().contains("terminal probe"), "{}", run.diagnose());
    // A key typed while the silent terminal keeps the probe waiting is
    // handled now, not at the cap.
    run.write(b"\x11");
    run.wait_for_text("Quit");
    let log = run.log();
    assert!(
        !log.contains("terminal probe"),
        "the probe was still running: {log}"
    );
    assert!(
        run.elapsed() < Duration::from_secs(20),
        "{}",
        run.diagnose()
    );
    // Quitting mid-probe: a clean exit and a restored terminal, long
    // before the cap.
    run.write(b"\r");
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
    assert!(
        run.elapsed() < Duration::from_secs(20),
        "{}",
        run.diagnose()
    );
    assert_restored(&run);
}

#[test]
fn a_reply_after_the_cap_rethemes_pushes_flags_and_types_nothing() {
    let mut run = probing().env("HEXE_TEST_PROBE_CAP_MS", "200").spawn();
    let at = wait_for_queries(&mut run);
    run.wait_for_log("terminal probe");
    assert!(run.log().contains("answered=false"), "{}", run.log());
    // Now the steady-state reader reads input; the replies arrive anyway.
    run.write(b"\x1b[?1u\x1b]11;rgb:ffff/ffff/ffff\x1b\\\x1b[?62;22c");
    run.wait_until("the light theme", WAIT, |raw| {
        raw.get(at..).is_some_and(|r| find(r, LIGHT_BG).is_some())
    });
    run.wait_for_log("late terminal reply dropped");
    // QA-941: the kitty keyboard reply missed the cap, but the enhancement
    // flags are still pushed from it (otherwise the Ctrl+Shift chords would
    // stay plain `<`/`>` all session). No reply byte became a key: no dialog,
    // palette or text input opened.
    run.wait_until("the kitty flags pushed from the late reply", WAIT, |raw| {
        raw.get(at..).is_some_and(|r| find(r, KITTY_PUSH).is_some())
    });
    run.wait_for_log("kitty keyboard enhancement enabled from a late reply");
    let screen = run.screen_text();
    assert!(!screen.contains("Quit"), "{screen}");
    quit(&mut run, b"\x11");
    // Pushed late, they are still popped on exit.
    assert!(find(&run.raw(), KITTY_POP).is_some(), "{}", run.diagnose());
}
