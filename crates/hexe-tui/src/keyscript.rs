//! Key scripts: `"ctrl+t j j enter"` → crossterm key events, through the
//! real keymap chord parser ([`KeyChord`]'s `FromStr`).
//!
//! Each whitespace-separated token is one chord in keymap syntax (`ctrl+t`,
//! `shift+tab`, `alt+.`, `space`, `f5`, `pgdn`, …). The event is what a
//! kitty-protocol terminal reports for that chord (shift+letter arrives as
//! the uppercase char with `SHIFT`, `backtab` with `SHIFT`), and every token
//! is checked to round-trip through [`KeyChord::from_key_event`], so a
//! script can never silently send something other than what it says.
//! Legacy-terminal aliasing (`ctrl+i` arriving as Tab) is not simulated;
//! send `tab` for that.
//!
//! Shared by the test kit ([`crate::testkit::keys`], which panics on a bad
//! token) and the docs screenshots ([`crate::docs_shots`], which reports
//! it).

use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};

use crate::keymap::chord::{Key, KeyChord};

/// The crossterm event a terminal reports for `chord`.
pub fn chord_event(chord: &KeyChord) -> Event {
    let m = chord.mods;
    let mut mods = KeyModifiers::NONE;
    if m.ctrl {
        mods |= KeyModifiers::CONTROL;
    }
    if m.alt {
        mods |= KeyModifiers::ALT;
    }
    if m.super_ {
        mods |= KeyModifiers::SUPER;
    }
    if m.shift {
        mods |= KeyModifiers::SHIFT;
    }
    let code = match chord.key {
        Key::Char(c) if m.shift && c.is_lowercase() => {
            let mut up = c.to_uppercase();
            match (up.next(), up.next()) {
                (Some(u), None) => KeyCode::Char(u),
                _ => KeyCode::Char(c),
            }
        }
        Key::Char(c) => KeyCode::Char(c),
        Key::Enter => KeyCode::Enter,
        Key::Esc => KeyCode::Esc,
        Key::Tab => KeyCode::Tab,
        Key::BackTab => {
            mods |= KeyModifiers::SHIFT;
            KeyCode::BackTab
        }
        Key::Backspace => KeyCode::Backspace,
        Key::Delete => KeyCode::Delete,
        Key::Insert => KeyCode::Insert,
        Key::Up => KeyCode::Up,
        Key::Down => KeyCode::Down,
        Key::Left => KeyCode::Left,
        Key::Right => KeyCode::Right,
        Key::Home => KeyCode::Home,
        Key::End => KeyCode::End,
        Key::PageUp => KeyCode::PageUp,
        Key::PageDown => KeyCode::PageDown,
        Key::Menu => KeyCode::Menu,
        Key::F(n) => KeyCode::F(n),
    };
    Event::Key(KeyEvent::new_with_kind_and_state(
        code,
        mods,
        KeyEventKind::Press,
        KeyEventState::empty(),
    ))
}

/// Parses a key script into chords; the error names the token the keymap
/// parser rejects or that does not survive the event round trip.
pub fn parse(script: &str) -> Result<Vec<KeyChord>, String> {
    script
        .split_ascii_whitespace()
        .map(|token| {
            let chord: KeyChord = token
                .parse()
                .map_err(|e| format!("key script token `{token}`: {e}"))?;
            let back = match chord_event(&chord) {
                Event::Key(k) => KeyChord::from_key_event(&k),
                _ => None,
            };
            if back != Some(chord) {
                return Err(format!(
                    "key script token `{token}` does not round-trip through a key event"
                ));
            }
            Ok(chord)
        })
        .collect()
}

/// The events for each character of `text` typed literally (no keymap
/// syntax): `\n` is Enter, `\t` Tab, uppercase letters carry `SHIFT`.
pub fn text_events(text: &str) -> Vec<Event> {
    text.chars()
        .map(|c| {
            let (code, mods) = match c {
                '\n' => (KeyCode::Enter, KeyModifiers::NONE),
                '\t' => (KeyCode::Tab, KeyModifiers::NONE),
                c if c.is_uppercase() => (KeyCode::Char(c), KeyModifiers::SHIFT),
                c => (KeyCode::Char(c), KeyModifiers::NONE),
            };
            Event::Key(KeyEvent::new_with_kind_and_state(
                code,
                mods,
                KeyEventKind::Press,
                KeyEventState::empty(),
            ))
        })
        .collect()
}
