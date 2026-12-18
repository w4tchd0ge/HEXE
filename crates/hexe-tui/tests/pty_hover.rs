//! Hover highlight (E5) in a real pty: hexe asks for any-motion mouse
//! tracking only with `[mouse] hover` on, a motion report over a tab
//! highlights it (the dark `hover` background in truecolour, underline in
//! 16 colours, whichever the inherited `COLORTERM` gives), and every mouse
//! mode is off again after quitting.
//!
//! Unix only (ptys).

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used)] // test code

mod support;

use std::time::Duration;

use support::pty::{assert_restored, parser, Spawn};

/// Generous: a debug build on a loaded CI box.
const EXIT: Duration = Duration::from_secs(30);

/// Rows and columns of [`Spawn::hexe`].
const SIZE: (u16, u16) = (30, 100);

/// Ctrl+Q, then Enter in the quit dialog.
fn quit(run: &mut support::pty::PtyRun) {
    run.write(b"\x11");
    run.wait_for_text("Quit");
    run.write(b"\r");
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
    assert_restored(run);
}

/// The mouse mode the terminal is in after `raw`.
fn mouse_mode(raw: &[u8]) -> vt100::MouseProtocolMode {
    let mut p = parser(SIZE.0, SIZE.1);
    p.process(raw);
    p.screen().mouse_protocol_mode()
}

#[test]
fn hover_off_requests_no_motion() {
    let mut run = Spawn::hexe().config("[mouse]\nhover = false\n").spawn();
    run.wait_for_text("Recast");
    assert_eq!(
        mouse_mode(&run.raw()),
        vt100::MouseProtocolMode::ButtonMotion,
        "drags still report\n{}",
        run.diagnose()
    );
    quit(&mut run);
}
