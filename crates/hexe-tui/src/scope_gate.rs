//! Manual scope enforcement (SCOPE-MAN, `docs/design/decisions.md`, user
//! decision 2026-12-06): the sends the operator fires by hand that had no
//! scope check — the single Recast `[ Cast ]` and the quick scan (the
//! insertion dropdown, a Quick Cast check row, the Scanner's Rerun and
//! Rerun with changes…) — ask first while `[scope] manual_enforcement` is
//! on and the target is out of scope:
//!
//! ```text
//! <host> is out of scope
//!   [ Send once ]  [ Turn enforcement off ]  [ Cancel ]
//! ```
//!
//! `[ Cancel ]` is the default (and Esc); `[ Send once ]` sends that one;
//! `[ Turn enforcement off ]` writes the setting `false` through the J5
//! writer, then sends. While it is off nothing asks, and a muted
//! [`NOT_ENFORCED`] marker shows on the Recast bar and the status line.
//!
//! What the operator accepted travels with the send: Recast passes the
//! accepted target to the engine (which refuses an out-of-scope cast
//! without it), a quick scan runs through the same scope-attached runner
//! with the scope widened by exactly that target for that run. Group casts
//! (`Cast group?`), Ritual's confirm and the Apprentice's cage never read
//! the setting.
//!
//! This module is the shared copy and the scope reading; the app's part
//! (the quick scan, the config write) is `app::scope_gate_app`.

use hexe_core::http::HttpMessage;
use hexe_core::net::Target;
use hexe_core::scope::Scope;

use crate::action::Action;
use crate::dialog::{Dialog, Purpose};
use crate::tools::ToolId;
use crate::ui::target_text::{fit_target, WRAPPED};

/// The muted marker while enforcement is off (Recast bar, status line).
pub const NOT_ENFORCED: &str = "scope not enforced";
/// The confirming button.
pub const SEND_ONCE: &str = "Send once";
/// The extra button that turns enforcement off, then sends.
pub const TURN_OFF: &str = "Turn enforcement off";
/// Its letter (the dialog's extra-button accelerator).
pub const TURN_OFF_KEY: char = 't';
/// Its extra-button index ([`crate::dialog::Outcome::Extra`]).
pub const TURN_OFF_BUTTON: u8 = 0;
/// The toast after `[ Turn enforcement off ]`.
pub const TURNED_OFF: &str = "Scope enforcement off · Settings › Scope";
/// The toast when the setting could not be written (no config folder, or
/// the write failed): it holds for this session only.
pub const SESSION_ONLY: &str = "Scope enforcement is off this session only · not saved";
/// Most cells of the host in the dialog's title.
const HOST_CELLS: u16 = 48;
/// Most cells of the host in a toast: with the words before it, the 48
/// cells a toast keeps when the status line is short of room.
const TOAST_HOST_CELLS: u16 = 30;

/// What the question is about (its copy differs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Send {
    /// A single Recast cast.
    Cast,
    /// A redirect followed by hand in Recast.
    Follow,
    /// A quick scan.
    Scan,
    /// A replay as several identities.
    Replay,
}

/// The question about `host` (`host[:port]`), `Cancel` the default.
/// `purpose` routes the answer (`Purpose::Tool(..)` for a tool's,
/// `Purpose::ScopeScan` for the app's).
/// Only `Y`, Enter on `[ Send once ]` or a click send once: the key that
/// asked (the cast key) pressed again does nothing, so a repeated cast
/// never gets past the default (UX review 2026-12-07).
pub fn ask(purpose: Purpose, host: &str, send: Send) -> Dialog {
    let once = match send {
        Send::Cast => "Send once casts this request; the next cast asks again.",
        Send::Follow => "Send once follows this one redirect; the next one asks again.",
        Send::Replay => "Send once goes on to the question about these requests.",
        Send::Scan => "Send once runs this scan, held to this one host.",
    };
    let mut lines = vec![
        "Nothing is sent unless you choose.".to_owned(),
        once.to_owned(),
        "Turn enforcement off sends this too and stops asking (Settings › Scope).".to_owned(),
    ];
    // The title is one row: a host cut there is shown under it as well.
    let full = escaped(host);
    if crate::ui::width(&full) > HOST_CELLS {
        lines.insert(0, format!("Target: {}", fit_target(&full, WRAPPED)));
    }
    let tool = match purpose {
        Purpose::Tool(t) => t,
        _ => ToolId::Scanner,
    };
    let mut d = Dialog::destructive(
        tool,
        format!("{} is out of scope", shown_host(host)),
        lines,
        ("sends once", "sends nothing"),
        SEND_ONCE,
        Action::Cancel,
    )
    .with_extra(TURN_OFF, TURN_OFF_KEY)
    .sized_to_content()
    .wrapping();
    d.purpose = purpose;
    d.trigger = None;
    d.arm(Vec::new(), None);
    d
}

/// `host` as the title shows it: hidden and control characters escaped,
/// at most [`HOST_CELLS`] cells, cut in the middle ([`fit_target`]).
pub fn shown_host(host: &str) -> String {
    fit_target(&escaped(host), HOST_CELLS)
}

/// `host` with hidden and control characters as `\u{…}`.
fn escaped(host: &str) -> String {
    let mut out = String::new();
    for c in host.chars() {
        if hexe_core::http::display::is_hidden_char(c) {
            out.push_str(&format!("\\u{{{:x}}}", u32::from(c)));
        } else {
            out.push(c);
        }
    }
    out
}

/// Where a quick scan to `target` stands against `scope` (the runner's
/// strict reading: nothing is in scope without an include rule).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanScope {
    /// In scope: runs as it always did.
    In,
    /// Out of scope, and widening the run by the target would let it run.
    Out,
    /// An exclude rule names it: nothing widens past that, so it is
    /// refused as before.
    Excluded,
}

/// [`ScanScope`] of a scan of `request` (its request-line path; `None`:
/// the request is read from history at run time, `/` stands in) sent to
/// `target`.
pub fn scan_scope(scope: &Scope, target: &Target, request: Option<&HttpMessage>) -> ScanScope {
    let path = request.and_then(HttpMessage::path).unwrap_or(b"/");
    if scope.target_in_scope(target, path) {
        return ScanScope::In;
    }
    match scope.widened_for(target) {
        Ok(w) if w.target_in_scope(target, path) => ScanScope::Out,
        _ => ScanScope::Excluded,
    }
}

/// The toast for a scan refused because an exclude rule names its target.
pub fn excluded_toast(host: &str) -> String {
    format!(
        "Not scanned · {} is excluded from the scope",
        fit_target(&escaped(host), TOAST_HOST_CELLS)
    )
}

#[cfg(test)]
#[path = "scope_gate_tests.rs"]
mod tests;
