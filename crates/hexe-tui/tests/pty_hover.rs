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

use support::pty::{assert_restored, parser, rfind, Spawn, WAIT};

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
fn motion_highlights_a_tab_and_tracking_is_restored() {
    // ST0.b: classic-only, delete with the classic shell (the tab bar's hover)
    let mut run = Spawn::hexe().classic().spawn();
    run.wait_for_text("Recast");
    assert_eq!(
        mouse_mode(&run.raw()),
        vt100::MouseProtocolMode::AnyMotion,
        "{}",
        run.diagnose()
    );
    // Where "Recast" is in the tab bar.
    let mut p = parser(SIZE.0, SIZE.1);
    p.process(&run.raw());
    let row0 = p.screen().rows(0, SIZE.1).next().unwrap_or_default();
    let at = row0.find("Recast").expect("Recast tab");
    let col = u16::try_from(row0[..at].chars().count()).unwrap() + 2;
    let lit = move |raw: &[u8]| {
        let mut p = parser(SIZE.0, SIZE.1);
        p.process(raw);
        p.screen()
            .cell(0, col)
            .is_some_and(|c| c.underline() || c.bgcolor() == vt100::Color::Rgb(0x2a, 0x2e, 0x37))
    };
    assert!(!lit(&run.raw()), "{}", run.diagnose());
    // SGR motion report (button code 35: motion, no button), 1-based.
    run.write(format!("\x1b[<35;{};1M", col + 1).as_bytes());
    run.wait_until("the hovered tab highlighted", WAIT, lit);
    // Moving off clears it.
    run.write(b"\x1b[<35;1;15M");
    run.wait_until("the hover cleared", WAIT, move |raw| !lit(raw));
    quit(&mut run);
    let raw = run.raw();
    let on = rfind(&raw, b"\x1b[?1003h").expect("any-motion on");
    let off = rfind(&raw, b"\x1b[?1003l").expect("any-motion off");
    assert!(on < off, "{}", run.diagnose());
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
