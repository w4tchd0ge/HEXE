//! Closing the terminal (QA-290): the kernel hangs the pty up and sends
//! SIGHUP. Whichever hexe notices first (the signal, or a failed write or
//! read on the dead terminal), the orderly shutdown runs and the exit is
//! quiet: no panic from a write to the dead terminal (ratatui's `Terminal`
//! drop `eprintln!`ed when re-showing the cursor failed: exit 101 and a
//! crash report).
//!
//! Unix only (ptys).

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used)] // test code

mod support;

use std::time::Duration;

use support::pty::Spawn;

/// Generous: a debug build on a loaded CI box.
const EXIT: Duration = Duration::from_secs(30);

#[test]
fn closing_the_terminal_exits_quietly_without_a_panic() {
    let mut run = Spawn::hexe().spawn();
    run.wait_for_text("Traffic");
    run.hang_up();
    let exit = run.wait_exit(EXIT);
    let log = run.log();
    assert!(!log.contains("panic"), "{log}");
    assert!(log.contains("engine stopped"), "no orderly shutdown\n{log}");
    let crash = run.logs.join("crash");
    let reports = std::fs::read_dir(&crash).map_or(0, Iterator::count);
    assert_eq!(reports, 0, "a crash report was written\n{log}");
    assert_eq!(exit.signal, None, "{exit:?}\n{log}");
    // 0 after the SIGHUP path, 1 after a failed terminal write; 101 was
    // the panic.
    assert!(exit.code <= 1, "{exit:?}\n{log}");
}
