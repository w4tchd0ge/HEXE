//! The "port in use" dialog (playtest C1, `docs/ux/proxy-port.md`): when
//! the proxy cannot bind its port because other software holds it, the user
//! picks another port right there instead of going through Settings.
//!
//! A port field prefilled with the next free port (the engine probed it off
//! the UI thread), a checkbox that saves the address as `[proxy] listen`
//! (ticked by default: the user asked to be offered the change, and a port
//! that is taken today is most likely taken tomorrow), `[ Use this port ]`
//! (default) and `[ Keep stopped ]`.
//!
//! This module is the state and the input (pure, testable); drawing is
//! [`crate::ui::port_prompt`] and the app side (the engine calls, the queue
//! behind the first-start flow) is `port_prompt_app.rs`. Whether a typed
//! port is free is never guessed here: `[ Use this port ]` has the engine
//! bind it, and a port that is taken too comes back as an inline error
//! with the next free one in the field.

use std::net::SocketAddr;

use crate::action::{Action, Category};
use crate::keymap::chord::Key;
use crate::keymap::Mods;
use crate::tools::proxy::filter::LineInput;

/// The inline error for text that is not a port.
pub const NOT_A_PORT: &str = "Type a port from 1 to 65535";

/// A control of the dialog. Only [`PortCmd::Open`] is bindable; the rest
/// carry the dialog's mouse paths and are handled only while it is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PortCmd {
    /// Open the dialog (palette; while the proxy is stopped because its
    /// port is in use).
    Open,
    /// `[ Use this port ]`.
    Use,
    /// `[ Keep stopped ]`.
    Keep,
    /// The save checkbox.
    ToggleSave,
    /// A click on a control: focus it.
    Focus(Stop),
}

impl PortCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<PortCmd> {
        vec![PortCmd::Open]
    }

    /// Keymap id, title and category.
    pub fn meta(&self) -> (&'static str, &'static str, Category) {
        match self {
            PortCmd::Open => (
                "proxy.choose_port",
                "Choose another proxy port…",
                Category::Proxy,
            ),
            PortCmd::Use => ("port_prompt.use", "Use this port", Category::Mouse),
            PortCmd::Keep => (
                "port_prompt.keep",
                "Keep the proxy stopped",
                Category::Mouse,
            ),
            PortCmd::ToggleSave => (
                "port_prompt.toggle_save",
                "Save the port to the config",
                Category::Mouse,
            ),
            PortCmd::Focus(_) => ("port_prompt.focus", "Focus a control", Category::Mouse),
        }
    }
}

/// A focus stop of the dialog, in Tab order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stop {
    /// The port field.
    Port,
    /// The save checkbox.
    Save,
    /// `[ Use this port ]`.
    Use,
    /// `[ Keep stopped ]`.
    Keep,
}

/// What an action did to the dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Stay open.
    Open,
    /// Close; the proxy stays stopped.
    Keep,
    /// Start the proxy on this address (the dialog stays open until the
    /// engine answers).
    Try(SocketAddr),
    /// Close (the proxy stays stopped) and run this action (the palette,
    /// help, quit).
    Run(Action),
}

/// The dialog's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortPrompt {
    /// The address the proxy could not listen on (the title's port; its
    /// IP is kept for the new port).
    pub failed: SocketAddr,
    /// The port field.
    pub input: LineInput,
    /// The save checkbox.
    pub save: bool,
    /// There is a config file to save to (else the checkbox is greyed).
    pub can_save: bool,
    /// The focused control.
    pub focus: Stop,
    /// The port the engine is starting the proxy on right now.
    pub trying: Option<u16>,
    /// Why the last try or entry was refused.
    pub error: Option<String>,
}

impl PortPrompt {
    /// The dialog for `failed`, the field prefilled with `free` (the next
    /// free port the engine found; empty when it found none). `can_save`:
    /// a config file exists to write `[proxy] listen` to; the checkbox is
    /// ticked by default when it does.
    pub fn new(failed: SocketAddr, free: Option<u16>, can_save: bool) -> Self {
        Self {
            failed,
            input: LineInput::with_text(&free.map(|p| p.to_string()).unwrap_or_default()),
            save: can_save,
            can_save,
            focus: Stop::Port,
            trying: None,
            error: None,
        }
    }

    /// The title: the port, and that other software holds it (no product
    /// is named: HEXE cannot know which).
    pub fn title(&self) -> String {
        format!("Port {} is in use by other software", self.failed.port())
    }

    /// The typed port, or `None` when the text is not one.
    pub fn port(&self) -> Option<u16> {
        let t = self.input.text().trim();
        if t.is_empty() || !t.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        t.parse::<u16>().ok().filter(|p| *p != 0)
    }

    /// The address the typed port stands for.
    pub fn address(&self) -> Option<SocketAddr> {
        self.port().map(|p| SocketAddr::new(self.failed.ip(), p))
    }

    /// The focus stops in Tab order (the checkbox only when it can be
    /// ticked).
    fn stops(&self) -> Vec<Stop> {
        let mut v = vec![Stop::Port];
        if self.can_save {
            v.push(Stop::Save);
        }
        v.extend([Stop::Use, Stop::Keep]);
        v
    }

    fn step(&mut self, forward: bool) {
        let stops = self.stops();
        let n = stops.len();
        let at = stops.iter().position(|s| *s == self.focus).unwrap_or(0);
        let next = if forward {
            (at + 1) % n
        } else {
            (at + n - 1) % n
        };
        if let Some(s) = stops.get(next) {
            self.focus = *s;
        }
    }

    fn toggle_save(&mut self) {
        if self.can_save {
            self.save = !self.save;
        }
    }

    /// `[ Use this port ]`: a bad entry stays with its reason; a port goes
    /// to the engine, which binds it or says it is taken too.
    fn submit(&mut self) -> Outcome {
        match self.address() {
            Some(addr) => {
                self.error = None;
                self.trying = Some(addr.port());
                Outcome::Try(addr)
            }
            None => {
                self.error = Some(NOT_A_PORT.to_owned());
                self.focus = Stop::Port;
                Outcome::Open
            }
        }
    }

    /// The engine could not bind `addr` either (it is in use too): said
    /// inline, the next free port (`free`) in the field.
    pub fn in_use(&mut self, addr: SocketAddr, free: Option<u16>) {
        self.trying = None;
        self.error = Some(format!("Port {} is in use too", addr.port()));
        if let Some(p) = free {
            self.input = LineInput::with_text(&p.to_string());
        }
        self.focus = Stop::Port;
    }

    /// The try ended without a listener for another reason (`permission
    /// denied`): said inline. False when nothing was being tried.
    pub fn failed_with(&mut self, reason: &str) -> bool {
        let Some(port) = self.trying.take() else {
            return false;
        };
        self.error = Some(format!("Port {port}: {reason}"));
        self.focus = Stop::Port;
        true
    }

    /// Handles an action while the dialog is open (it traps everything).
    pub fn handle(&mut self, action: &Action) -> Outcome {
        // Leaving always works, also while the engine is trying a port.
        match action {
            Action::Cancel | Action::PortPrompt(PortCmd::Keep) => return Outcome::Keep,
            Action::CommandPalette | Action::Help | Action::Quit => {
                return Outcome::Run(action.clone())
            }
            _ => {}
        }
        if self.trying.is_some() {
            return Outcome::Open;
        }
        match action {
            Action::PortPrompt(PortCmd::Use) => return self.submit(),
            Action::PortPrompt(PortCmd::ToggleSave) => {
                if self.can_save {
                    self.focus = Stop::Save;
                }
                self.toggle_save();
            }
            Action::PortPrompt(PortCmd::Focus(stop)) => {
                if self.stops().contains(stop) {
                    self.focus = *stop;
                }
            }
            Action::Confirm => return self.enter(),
            Action::FocusNext => self.step(true),
            Action::FocusPrev => self.step(false),
            Action::Paste(text) if self.focus == Stop::Port => {
                let digits: String = text.chars().filter(char::is_ascii_digit).collect();
                if !digits.is_empty() {
                    self.input.insert_str(&digits);
                    self.error = None;
                }
            }
            Action::Key(chord) => return self.key(chord),
            _ => {}
        }
        Outcome::Open
    }

    /// `Enter`: `[ Keep stopped ]` when it has the focus, else
    /// `[ Use this port ]` (the default, from the field and the checkbox
    /// too).
    fn enter(&mut self) -> Outcome {
        if self.focus == Stop::Keep {
            Outcome::Keep
        } else {
            self.submit()
        }
    }

    fn key(&mut self, chord: &crate::keymap::KeyChord) -> Outcome {
        let plain = chord.mods == Mods::NONE;
        let shift = chord.mods
            == Mods {
                shift: true,
                ..Mods::NONE
            };
        match chord.key {
            Key::Enter if plain => return self.enter(),
            Key::Tab if plain => self.step(true),
            Key::Tab | Key::BackTab if shift || chord.key == Key::BackTab => self.step(false),
            Key::Down if plain => self.step(true),
            Key::Up if plain => self.step(false),
            _ => match self.focus {
                Stop::Port => {
                    // Digits only: a port is a number.
                    let typed = matches!(chord.key, Key::Char(_))
                        && !(chord.mods.ctrl || chord.mods.alt || chord.mods.super_);
                    let digit = matches!(chord.key, Key::Char(c) if c.is_ascii_digit());
                    if (!typed || digit) && self.input.key(chord) == Some(true) {
                        self.error = None;
                    }
                }
                Stop::Save => {
                    if plain && chord.key == Key::Char(' ') {
                        self.toggle_save();
                    }
                }
                Stop::Use | Stop::Keep => match chord.key {
                    Key::Char(' ') if plain => return self.enter(),
                    Key::Left | Key::Right if plain => {
                        self.focus = if self.focus == Stop::Use {
                            Stop::Keep
                        } else {
                            Stop::Use
                        };
                    }
                    _ => {}
                },
            },
        }
        Outcome::Open
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::KeyChord;

    fn addr(port: u16) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], port))
    }

    fn key(k: Key) -> Action {
        Action::Key(KeyChord::new(Mods::NONE, k))
    }

    fn typed(p: &mut PortPrompt, text: &str) {
        for c in text.chars() {
            p.handle(&key(Key::Char(c)));
        }
    }

    fn cleared(p: &mut PortPrompt) {
        for _ in 0..8 {
            p.handle(&key(Key::Backspace));
        }
    }

    #[test]
    fn it_opens_on_the_next_free_port_with_saving_ticked() {
        let p = PortPrompt::new(addr(8080), Some(8081), true);
        assert_eq!(p.title(), "Port 8080 is in use by other software");
        assert_eq!(p.input.text(), "8081");
        assert_eq!(p.focus, Stop::Port);
        assert!(p.save, "saving is the default");
        assert_eq!(p.address(), Some(addr(8081)));
        // No config file: nothing to tick; no free port found: an empty
        // field.
        let p = PortPrompt::new(addr(8080), None, false);
        assert!(!p.save && !p.can_save);
        assert_eq!(p.input.text(), "");
        assert_eq!(p.port(), None);
    }

    #[test]
    fn enter_uses_the_port_and_esc_keeps_the_proxy_stopped() {
        let mut p = PortPrompt::new(addr(8080), Some(8081), true);
        assert_eq!(p.handle(&Action::Confirm), Outcome::Try(addr(8081)));
        assert_eq!(p.trying, Some(8081));
        // While the engine tries, only leaving works.
        assert_eq!(p.handle(&Action::Confirm), Outcome::Open);
        assert_eq!(p.handle(&key(Key::Char('9'))), Outcome::Open);
        assert_eq!(p.input.text(), "8081");
        assert_eq!(p.handle(&Action::Cancel), Outcome::Keep);
        let mut p = PortPrompt::new(addr(8080), Some(8081), true);
        assert_eq!(p.handle(&key(Key::Enter)), Outcome::Try(addr(8081)));
        let mut p = PortPrompt::new(addr(8080), Some(8081), true);
        assert_eq!(p.handle(&Action::Cancel), Outcome::Keep);
        // The buttons by mouse.
        let mut p = PortPrompt::new(addr(8080), Some(8081), true);
        assert_eq!(
            p.handle(&Action::PortPrompt(PortCmd::Use)),
            Outcome::Try(addr(8081))
        );
        let mut p = PortPrompt::new(addr(8080), Some(8081), true);
        assert_eq!(p.handle(&Action::PortPrompt(PortCmd::Keep)), Outcome::Keep);
        // The palette, help and quit close it and run.
        for a in [Action::CommandPalette, Action::Help, Action::Quit] {
            let mut p = PortPrompt::new(addr(8080), Some(8081), true);
            assert_eq!(p.handle(&a), Outcome::Run(a.clone()));
        }
    }

    #[test]
    fn the_field_takes_digits_only_and_refuses_what_is_not_a_port() {
        let mut p = PortPrompt::new(addr(8080), Some(8081), true);
        cleared(&mut p);
        assert_eq!(p.input.text(), "");
        assert_eq!(p.handle(&Action::Confirm), Outcome::Open);
        assert_eq!(p.error.as_deref(), Some(NOT_A_PORT));
        typed(&mut p, "ab-9 0x9");
        assert_eq!(p.input.text(), "909", "letters and marks are not typed");
        assert_eq!(p.error, None, "typing clears the reason");
        for bad in ["0", "65536", "99999999"] {
            cleared(&mut p);
            typed(&mut p, bad);
            assert_eq!(p.handle(&Action::Confirm), Outcome::Open, "{bad}");
            assert_eq!(p.error.as_deref(), Some(NOT_A_PORT), "{bad}");
            assert_eq!(p.trying, None);
        }
        cleared(&mut p);
        typed(&mut p, "65535");
        assert_eq!(p.handle(&Action::Confirm), Outcome::Try(addr(65535)));
        // A paste keeps its digits.
        let mut p = PortPrompt::new(addr(8080), None, true);
        p.handle(&Action::Paste(" 90 90\n".into()));
        assert_eq!(p.input.text(), "9090");
    }

    #[test]
    fn a_port_that_is_taken_too_is_refused_inline_with_the_next_free_one() {
        let mut p = PortPrompt::new(addr(8080), Some(8081), true);
        assert_eq!(p.handle(&Action::Confirm), Outcome::Try(addr(8081)));
        p.in_use(addr(8081), Some(8083));
        assert_eq!(p.error.as_deref(), Some("Port 8081 is in use too"));
        assert_eq!(p.input.text(), "8083");
        assert_eq!(p.trying, None);
        assert_eq!(p.title(), "Port 8080 is in use by other software");
        // Another reason for a failed try.
        assert_eq!(p.handle(&Action::Confirm), Outcome::Try(addr(8083)));
        assert!(p.failed_with("permission denied"));
        assert_eq!(p.error.as_deref(), Some("Port 8083: permission denied"));
        assert!(!p.failed_with("permission denied"), "nothing being tried");
    }

    #[test]
    fn tab_walks_the_controls_and_space_ticks_the_checkbox() {
        let mut p = PortPrompt::new(addr(8080), Some(8081), true);
        let mut seen = vec![p.focus];
        for _ in 0..4 {
            p.handle(&Action::FocusNext);
            seen.push(p.focus);
        }
        assert_eq!(
            seen,
            [Stop::Port, Stop::Save, Stop::Use, Stop::Keep, Stop::Port]
        );
        p.handle(&Action::FocusPrev);
        assert_eq!(p.focus, Stop::Keep);
        // Enter on Keep stopped keeps it stopped.
        assert_eq!(p.handle(&Action::Confirm), Outcome::Keep);
        p.handle(&key(Key::Left));
        assert_eq!(p.focus, Stop::Use);
        assert_eq!(p.handle(&key(Key::Char(' '))), Outcome::Try(addr(8081)));
        // The checkbox: Space while focused, or a click anywhere.
        let mut p = PortPrompt::new(addr(8080), Some(8081), true);
        p.handle(&key(Key::Tab));
        assert_eq!(p.focus, Stop::Save);
        p.handle(&key(Key::Char(' ')));
        assert!(!p.save);
        p.handle(&Action::PortPrompt(PortCmd::ToggleSave));
        assert!(p.save);
        // Space in the field is not a digit and ticks nothing.
        p.handle(&Action::PortPrompt(PortCmd::Focus(Stop::Port)));
        p.handle(&key(Key::Char(' ')));
        assert!(p.save);
        assert_eq!(p.input.text(), "8081");
        // Without a config file the checkbox is no stop and never ticks.
        let mut p = PortPrompt::new(addr(8080), Some(8081), false);
        p.handle(&Action::FocusNext);
        assert_eq!(p.focus, Stop::Use);
        p.handle(&Action::PortPrompt(PortCmd::ToggleSave));
        assert!(!p.save);
        p.handle(&Action::PortPrompt(PortCmd::Focus(Stop::Save)));
        assert_eq!(p.focus, Stop::Use);
    }

    #[test]
    fn only_open_is_bindable() {
        assert_eq!(PortCmd::all(), [PortCmd::Open]);
        assert_eq!(PortCmd::Open.meta().0, "proxy.choose_port");
        for c in [
            PortCmd::Use,
            PortCmd::Keep,
            PortCmd::ToggleSave,
            PortCmd::Focus(Stop::Port),
        ] {
            assert_eq!(c.meta().2, Category::Mouse);
        }
    }
}
