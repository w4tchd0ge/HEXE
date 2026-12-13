//! Terminal lifecycle in a real pty (A8, QA A2 #6): the panic hook restores
//! the terminal *before* the panic message, a failed setup rolls back every
//! mode it switched on, and SIGTERM while the engine is still starting
//! exits cleanly within the shutdown bound.
//!
//! Uses the hidden QA aids `HEXE_TEST_PANIC`, `HEXE_TEST_TASK_PANIC`,
//! `HEXE_TEST_SETUP_FAIL` and `HEXE_TEST_ENGINE_DELAY_MS` (see
//! `src/app.rs` and `src/terminal.rs`). Unix only (ptys, signals).

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used)] // test code

mod support;

use std::time::Duration;

use support::pty::{assert_restored, find, rfind, Spawn, WAIT};

/// Generous: a debug build on a loaded CI box.
const EXIT: Duration = Duration::from_secs(30);

/// Waits for the first frame (the lens navigation is drawn).
fn first_frame(run: &mut support::pty::PtyRun) {
    run.wait_for_text("Traffic");
}

#[test]
fn ui_panic_restores_the_terminal_before_the_message() {
    let mut run = Spawn::hexe().env("HEXE_TEST_PANIC", "1").spawn();
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 101, "{exit:?}\n{}", run.diagnose());
    let raw = run.raw();
    let message = find(&raw, b"HEXE_TEST_PANIC=1: deliberate panic")
        .unwrap_or_else(|| panic!("panic message printed\n{}", run.diagnose()));
    let entered = find(&raw, b"\x1b[?1049h").expect("alt screen entered");
    let left = rfind(&raw, b"\x1b[?1049l").expect("alt screen left");
    let mouse_off = rfind(&raw, b"\x1b[?1000l").expect("mouse off");
    assert!(entered < left, "{}", run.diagnose());
    assert!(
        left < message && mouse_off < message,
        "restore precedes the message\n{}",
        run.diagnose()
    );
    // Nothing switches a mode back on after the message.
    let tail = &raw[message..];
    assert!(find(tail, b"\x1b[?1049h").is_none(), "{}", run.diagnose());
    assert_restored(&run);
    // The message is readable on the main screen.
    assert!(
        run.screen_text().contains("deliberate panic"),
        "{}",
        run.diagnose()
    );
}

#[test]
fn background_task_panic_restores_then_exits_non_zero() {
    let mut run = Spawn::hexe().env("HEXE_TEST_TASK_PANIC", "1").spawn();
    let exit = run.wait_exit(EXIT);
    assert_ne!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
    let raw = run.raw();
    let left = rfind(&raw, b"\x1b[?1049l").expect("alt screen left");
    // QA-23: the panic message is flushed before exit and follows the restore.
    let message = find(&raw, b"HEXE_TEST_TASK_PANIC=1")
        .unwrap_or_else(|| panic!("panic message printed\n{}", run.diagnose()));
    assert!(
        left < message,
        "restore precedes the message\n{}",
        run.diagnose()
    );
    assert!(find(&raw[message..], b"\x1b[?1049h").is_none());
    // QA-11: the final stderr line is the crash-report line, exactly as for a
    // main-thread panic — the generic "a background task panicked" note is no
    // longer printed, so the two paths read the same.
    let crash = find(&raw, b"crash report written to")
        .unwrap_or_else(|| panic!("crash-report line printed\n{}", run.diagnose()));
    assert!(message < crash, "crash line is last\n{}", run.diagnose());
    assert!(
        find(&raw, b"a background task panicked").is_none(),
        "no generic note on stderr\n{}",
        run.diagnose()
    );
    assert_restored(&run);
}

/// QA-23: the main thread may exit while the panicking worker is still in
/// the hook, losing the message the error line points at ("see message
/// above"). Racy, so it tries many runs side by side; it only fails under
/// load (seen in 2 of 20 runs with four copies of this suite at once), so
/// a pass is weak evidence, a failure is proof.
#[test]
fn background_task_panic_message_is_never_lost() {
    for round in 0..10 {
        let mut runs: Vec<_> = (0..6)
            .map(|_| Spawn::hexe().env("HEXE_TEST_TASK_PANIC", "1").spawn())
            .collect();
        for run in &mut runs {
            run.wait_exit(EXIT);
            let raw = run.raw();
            assert!(
                find(&raw, b"HEXE_TEST_TASK_PANIC=1").is_some(),
                "round {round}: panic message lost\n{}",
                run.diagnose()
            );
            assert!(
                run.log().contains("HEXE_TEST_TASK_PANIC=1"),
                "round {round}: panic not logged\n{}",
                run.diagnose()
            );
        }
    }
}

#[test]
fn failed_setup_rolls_back_every_mode() {
    let mut run = Spawn::hexe().env("HEXE_TEST_SETUP_FAIL", "1").spawn();
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 1, "{exit:?}\n{}", run.diagnose());
    let raw = run.raw();
    // Setup really got as far as switching the modes on…
    for set in ["\x1b[?1049h", "\x1b[?1000h", "\x1b[?2004h", "\x1b[?1004h"] {
        assert!(
            find(&raw, set.as_bytes()).is_some(),
            "{set:?} was set before the failure\n{}",
            run.diagnose()
        );
    }
    // …and the error is printed after the rollback.
    let err = find(&raw, b"failed to initialise the terminal")
        .unwrap_or_else(|| panic!("error printed\n{}", run.diagnose()));
    let left = rfind(&raw, b"\x1b[?1049l").expect("alt screen left");
    assert!(
        left < err,
        "rollback precedes the error\n{}",
        run.diagnose()
    );
    assert!(
        find(&raw, b"forced terminal setup failure").is_some(),
        "cause shown\n{}",
        run.diagnose()
    );
    assert_restored(&run);
    // No frame was drawn and no engine started.
    let log = run.log();
    assert!(!log.contains("proxy listening"), "{log}");
}

/// SIGTERM while the engine start is still running and outlasts the
/// shutdown bound: the start is abandoned, the exit is clean and prompt.
#[test]
fn sigterm_while_the_engine_starts_abandons_it_within_the_bound() {
    let mut run = Spawn::hexe()
        .env("HEXE_TEST_ENGINE_DELAY_MS", "60000")
        .spawn();
    first_frame(&mut run);
    let sent = std::time::Instant::now();
    run.signal("TERM");
    let exit = run.wait_exit(EXIT);
    let took = sent.elapsed();
    assert_eq!(
        exit,
        support::pty::Exit {
            code: 0,
            signal: None
        },
        "{}",
        run.diagnose()
    );
    // SHUTDOWN_BOUND is 3 s; allow for a slow debug build.
    assert!(
        took < Duration::from_secs(10),
        "took {took:?}\n{}",
        run.diagnose()
    );
    assert_restored(&run);
    let log = run.log();
    assert!(
        log.contains("engine still starting at shutdown; abandoned"),
        "{log}"
    );
    assert!(
        log.lines()
            .last()
            .is_some_and(|l| l.contains("hexe exiting")),
        "nothing logs after the exit line: {log}"
    );
    assert!(
        !log.contains("proxy listening"),
        "the proxy never bound: {log}"
    );
}

/// SIGTERM while the engine is starting but finishes within the bound: the
/// start is awaited and the engine shut down properly.
#[test]
fn sigterm_while_the_engine_starts_waits_for_a_quick_start() {
    let mut run = Spawn::hexe()
        .env("HEXE_TEST_ENGINE_DELAY_MS", "1000")
        .spawn();
    first_frame(&mut run);
    run.signal("TERM");
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
    assert_restored(&run);
    let log = run.log();
    assert!(!log.contains("abandoned"), "{log}");
    assert!(
        log.lines()
            .last()
            .is_some_and(|l| l.contains("hexe exiting")),
        "{log}"
    );
}

/// QA-942: SIGQUIT is handled like SIGTERM — the orderly shutdown restores
/// the terminal, instead of the default core dump that would leave raw mode,
/// the alt screen and mouse capture on.
#[test]
fn sigquit_restores_the_terminal() {
    let mut run = Spawn::hexe().spawn();
    first_frame(&mut run);
    run.signal("QUIT");
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
    assert_restored(&run);
}

/// The harness itself: keys reach the app and a resize redraws.
#[test]
fn keys_and_resize_reach_the_app() {
    let mut run = Spawn::hexe().spawn();
    first_frame(&mut run);
    // ctrl+q opens the quit dialog; Enter confirms.
    run.write(b"\x11");
    run.wait_for_text("Quit");
    let before = run.raw().len();
    run.resize(24, 80);
    run.wait_until("a redraw after the resize", WAIT, |raw| raw.len() > before);
    run.write(b"\r");
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
    assert_restored(&run);
    // The line-discipline half of `assert_restored` really runs on Linux.
    if cfg!(target_os = "linux") {
        assert!(run.stty().is_some(), "stty -F works on the pty");
    }
}
