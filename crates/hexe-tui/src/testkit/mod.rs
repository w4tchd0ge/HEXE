//! Test kit (A8): one way to drive and observe the UI in unit tests.
//!
//! What each tool's tests used to rebuild for themselves:
//!
//! - [`App`]: the whole UI on a `TestBackend`, driven through the real
//!   input path (keymap chord parser, hit-test, click tracker,
//!   [`crate::app::process_event`]). Key scripts (`.keys("ctrl+t j j
//!   enter")`), mouse gestures (`.click`, `.dbl`, `.drag`, `.wheel`),
//!   `.paste`, `.resize`, `.tick(ms)` on an injected clock, and output as
//!   `.screen()` text or `.styled()` theme tokens per cell.
//! - [`style`]: style-aware snapshots. A tracing theme maps every cell back
//!   to the theme token that painted it, so focus borders, selections and
//!   danger buttons are regression-tested, not just text (QA A4 #7).
//! - [`FakeEngine`]: scripted [`crate::engine::EngineNotice`] replies,
//!   delivered through the real notice channel.
//! - [`RealEngine`]: the W1 rig (temp data dir, proxy on port 0) plus
//!   loopback origins ([`echo_origin`], [`fixed_origin`]).
//! - [`cpu::Work`]: "stays cheap" budgets on the thread's CPU time, so a
//!   loaded machine cannot fail them (wall time only for "did not hang").
//! - Snapshot macros: [`assert_screen!`](crate::testkit::assert_screen) and
//!   [`assert_styled!`](crate::testkit::assert_styled), which name the
//!   snapshot after the terminal size.
//!
//! Test-only (`#[cfg(test)]`); the binary crate has no library target, so
//! integration tests under `tests/` use `tests/support/` instead (the pty
//! harness).

#![allow(dead_code)] // a kit: not every helper is used by every build

#[cfg(test)]
pub(crate) mod capture;
pub mod cpu;
pub mod driver;
pub mod engine;
pub mod keys;
pub mod style;

#[allow(unused_imports)] // the kit's surface; not every item is used yet
pub use driver::App;
#[allow(unused_imports)]
pub use engine::{
    counting_origin, echo_origin, fixed_origin, notices, roundtrip, FakeEngine, RealEngine,
};

/// `s` drawing the classic shell. ST0.b: classic-only, delete with the
/// classic shell.
#[allow(dead_code)] // pins of the areas that still have classic-only tests
pub fn classic_state(mut s: crate::app::AppState) -> crate::app::AppState {
    let shell = crate::shell::Shell::Classic;
    s.theme_inputs.shell = shell;
    s.theme = s.theme.with_shell(shell);
    s
}

/// The dark theme drawing the classic shell (a tool drawn alone). ST0.b:
/// classic-only, delete with the classic shell.
#[allow(dead_code)]
pub fn classic_theme() -> crate::theme::Theme {
    crate::theme::Theme::dark().with_shell(crate::shell::Shell::Classic)
}

/// Held by tests that need their jobs' credential files (S6) to stay on
/// disk while the job runs, and by tests that run the process-wide
/// wipe of every live credential file ([`crate::terminal`]'s panic hook,
/// installed for the whole test binary). An async lock: the holders
/// await engine replies while they keep it.
pub static CRED_FILES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Snapshots `app.screen()` as `<name>_<w>x<h>`.
macro_rules! assert_screen {
    ($app:expr, $name:expr) => {{
        let app: &$crate::testkit::App = &$app;
        let (w, h) = app.size();
        insta::assert_snapshot!(format!("{}_{}x{}", $name, w, h), app.screen());
    }};
}

/// Snapshots `app.styled()` (theme token per cell run) as
/// `<name>_<w>x<h>_styled`.
macro_rules! assert_styled {
    ($app:expr, $name:expr) => {{
        let app: &mut $crate::testkit::App = &mut $app;
        let (w, h) = app.size();
        insta::assert_snapshot!(format!("{}_{}x{}_styled", $name, w, h), app.styled());
    }};
}

#[allow(unused_imports)] // path imports for other modules; this one uses them textually
pub(crate) use assert_screen;
#[allow(unused_imports)]
pub(crate) use assert_styled;

#[cfg(test)]
mod menu_click_tests;
mod tests;
