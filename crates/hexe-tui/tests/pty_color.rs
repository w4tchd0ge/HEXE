//! Colour depth on the wire (A6) in a real pty: which SGR colour codes
//! reach the terminal for `[ui] color` and `NO_COLOR`.
//!
//! - QA-36: an explicit `[ui] color` wins over a non-empty `NO_COLOR`.
//! - `NO_COLOR` counts only when non-empty (no-color.org).
//! - QA-32: the 16-colour depth uses the classic 30-37/90-97 (40s/100s)
//!   codes, never `38;5;0..15`.
//!
//! Unix only (ptys).

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used)] // test code

mod support;

use std::time::Duration;

use support::pty::{assert_restored, Spawn};

/// Generous: a debug build on a loaded CI box.
const EXIT: Duration = Duration::from_secs(30);

/// How the colour codes of one run break down.
#[derive(Debug, Default)]
struct Codes {
    /// `38;2` / `48;2`.
    truecolor: usize,
    /// `38;5;n` / `48;5;n`, any n.
    indexed: usize,
    /// `38;5;n` / `48;5;n` with n < 16.
    indexed_low: usize,
    /// 30-37, 40-47, 90-97, 100-107.
    classic: usize,
}

/// Every SGR sequence's parameters in `raw`, classified.
fn codes(raw: &[u8]) -> Codes {
    let mut c = Codes::default();
    let text = String::from_utf8_lossy(raw);
    for seq in text.split("\x1b[").skip(1) {
        let Some(end) = seq.find(|ch: char| !(ch.is_ascii_digit() || ch == ';')) else {
            continue;
        };
        if !seq[end..].starts_with('m') {
            continue;
        }
        let parts: Vec<&str> = seq[..end].split(';').collect();
        let mut i = 0;
        while i < parts.len() {
            match (parts[i], parts.get(i + 1).copied()) {
                ("38" | "48" | "58", Some("2")) => {
                    c.truecolor += 1;
                    i += 5;
                }
                ("38" | "48" | "58", Some("5")) => {
                    c.indexed += 1;
                    if parts
                        .get(i + 2)
                        .and_then(|n| n.parse::<u8>().ok())
                        .is_some_and(|n| n < 16)
                    {
                        c.indexed_low += 1;
                    }
                    i += 3;
                }
                (p, _) => {
                    if let Ok(n) = p.parse::<u16>() {
                        if matches!(n, 30..=37 | 40..=47 | 90..=97 | 100..=107) {
                            c.classic += 1;
                        }
                    }
                    i += 1;
                }
            }
        }
    }
    c
}

/// Starts hexe with `[ui] color = <color>` (none: not set) and
/// `NO_COLOR` (none: unset), draws the first frame, quits, and returns
/// the colour codes it wrote.
fn run(color: Option<&str>, no_color: Option<&str>, colorterm: &str) -> Codes {
    let mut cfg = "[ui]\ntheme = \"dark\"\n".to_owned();
    if let Some(c) = color {
        cfg.push_str(&format!("color = {c}\n"));
    }
    let mut spawn = Spawn::hexe()
        .env("TERM", "xterm")
        .env("COLORTERM", colorterm)
        .config(&cfg);
    spawn = match no_color {
        Some(v) => spawn.env("NO_COLOR", v),
        None => spawn.env_remove("NO_COLOR"),
    };
    let mut run = spawn.spawn();
    run.wait_for_text("Traffic");
    let codes = codes(&run.raw());
    run.write(b"\x11");
    run.wait_for_text("Quit");
    run.write(b"\r");
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
    assert_restored(&run);
    codes
}

#[test]
fn an_explicit_color_wins_over_no_color() {
    let c = run(Some("\"256\""), Some("1"), "");
    assert!(c.indexed > 0, "256 colours despite NO_COLOR=1: {c:?}");
    let c = run(Some("\"truecolor\""), Some("1"), "");
    assert!(c.truecolor > 0, "truecolor despite NO_COLOR=1: {c:?}");
    let c = run(Some("16"), Some("1"), "");
    assert!(c.classic > 0, "16 colours despite NO_COLOR=1: {c:?}");
}

#[test]
fn no_color_counts_only_when_non_empty() {
    let c = run(None, Some("1"), "truecolor");
    assert_eq!(c.truecolor + c.indexed + c.classic, 0, "NO_COLOR=1: {c:?}");
    let c = run(None, Some(""), "truecolor");
    assert!(c.truecolor > 0, "NO_COLOR= (empty) is off: {c:?}");
}

#[test]
fn sixteen_colours_use_the_classic_codes() {
    for c in [run(Some("16"), None, ""), run(None, None, "")] {
        assert!(c.classic > 0, "{c:?}");
        assert_eq!(c.indexed_low, 0, "no 38;5;0..15: {c:?}");
        assert_eq!(c.truecolor, 0, "{c:?}");
    }
}
