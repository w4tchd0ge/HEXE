//! Input floods in a real pty (QA-251): thousands of queued keystrokes are
//! read through, and `Ctrl+Q` typed after them still opens the quit
//! dialog. crossterm's default input source read at most 1 KiB per
//! readiness edge and left the rest in the kernel until more input came,
//! so after a burst hexe stopped responding (`terminal::reader`).
//!
//! Unix only (ptys).

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used)] // test code

mod support;

use std::time::Duration;

use support::pty::{assert_restored, parser, Spawn};

/// Generous: a debug build on a loaded CI box.
const EXIT: Duration = Duration::from_secs(30);
/// From the last flooded key to the quit dialog. Before the fix this never
/// happened at all; a debug build handles 10 000 unbound keys in well
/// under a second.
const DIALOG: Duration = Duration::from_secs(15);

#[test]
fn ten_thousand_queued_keys_then_ctrl_q_quits() {
    let mut run = Spawn::hexe().spawn();
    run.wait_for_text("Traffic");
    // `z` is unbound in Traffic: each is a no-op key event.
    for _ in 0..10 {
        run.write(&[b'z'; 1000]);
    }
    run.write(b"\x11");
    let (rows, cols) = (30, 100);
    run.wait_until("the quit dialog after the flood", DIALOG, |raw| {
        let mut p = parser(rows, cols);
        p.process(raw);
        p.screen().contents().contains("stays")
    });
    run.write(b"\r");
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
    assert_restored(&run);
}

/// Types `ctrl_q`, waits for the quit dialog, confirms it and checks the
/// exit and the restore.
fn quit_after_flood(mut run: support::pty::PtyRun, ctrl_q: &[u8]) {
    run.write(ctrl_q);
    let (rows, cols) = (30, 100);
    run.wait_until("the quit dialog after the flood", DIALOG, |raw| {
        let mut p = parser(rows, cols);
        p.process(raw);
        p.screen().contents().contains("stays")
    });
    run.write(b"\r");
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
    assert_restored(&run);
}

/// Escape sequences straddling the reader's 1 KiB reads: 5 000 SGR wheel
/// reports (about 60 KiB, cut mid-sequence at read boundaries) are parsed
/// through and coalesced, then `Ctrl+Q` still opens the dialog.
#[test]
fn a_mouse_wheel_flood_then_ctrl_q_quits() {
    let mut run = Spawn::hexe().spawn();
    run.wait_for_text("Traffic");
    let mut flood = Vec::new();
    for i in 0..5_000u32 {
        // Wheel down / up alternately over the middle of the screen.
        let button = if i % 2 == 0 { 65 } else { 64 };
        flood.extend_from_slice(format!("\x1b[<{button};50;15M").as_bytes());
    }
    run.write(&flood);
    quit_after_flood(run, b"\x11");
}

/// A 64 KiB bracketed paste (many reads for one event) followed at once
/// by `Ctrl+Q`: the paste ends, the key after it is read.
#[test]
fn a_large_paste_then_ctrl_q_quits() {
    let mut run = Spawn::hexe().spawn();
    run.wait_for_text("Traffic");
    let mut paste = b"\x1b[200~".to_vec();
    paste.extend(std::iter::repeat_n(b'p', 64 * 1024));
    paste.extend_from_slice(b"\x1b[201~");
    run.write(&paste);
    quit_after_flood(run, b"\x11");
}

/// The kitty keyboard protocol's `CSI u` keys still parse with the
/// `use-dev-tty` source: `Ctrl+Q` as `ESC [ 113 ; 5 u` after a flood.
#[test]
fn a_kitty_encoded_ctrl_q_after_a_flood_quits() {
    let mut run = Spawn::hexe().spawn();
    run.wait_for_text("Traffic");
    for _ in 0..5 {
        run.write(&[b'z'; 1000]);
    }
    quit_after_flood(run, b"\x1b[113;5u");
}
