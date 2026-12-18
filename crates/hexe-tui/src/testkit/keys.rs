//! Key scripts for tests: [`crate::keyscript`] (the syntax, the events),
//! with a [`parse_script`] that panics on a bad token.

use crate::keymap::chord::KeyChord;
pub use crate::keyscript::{chord_event, text_events};

/// Parses a key script into chords. Panics (with the token) on a chord the
/// keymap parser rejects or that does not survive the event round trip.
pub fn parse_script(script: &str) -> Vec<KeyChord> {
    match crate::keyscript::parse(script) {
        Ok(chords) => chords,
        Err(e) => panic!("{e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::chord::{Key, Mods};
    use crossterm::event::{Event, KeyCode, KeyModifiers};

    #[test]
    fn scripts_parse_with_the_keymap_syntax() {
        let chords = parse_script("ctrl+t j  J shift+tab space alt+. f5 pgdn ctrl+shift+p");
        let shown: Vec<String> = chords.iter().map(ToString::to_string).collect();
        assert_eq!(
            shown,
            [
                "ctrl+t",
                "j",
                "shift+j",
                "backtab",
                "space",
                "alt+.",
                "f5",
                "pagedown",
                "ctrl+shift+p"
            ]
        );
    }

    #[test]
    fn shifted_letters_arrive_as_uppercase_with_shift() {
        let chord = KeyChord::new(
            Mods {
                shift: true,
                ..Mods::NONE
            },
            Key::Char('j'),
        );
        match chord_event(&chord) {
            Event::Key(k) => {
                assert_eq!(k.code, KeyCode::Char('J'));
                assert!(k.modifiers.contains(KeyModifiers::SHIFT));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    #[should_panic(expected = "key script token `ctrl+nope`")]
    fn bad_tokens_name_themselves() {
        // Its panic runs the app's panic hook if a test installed it.
        let _creds = super::super::CRED_FILES.blocking_lock();
        parse_script("j ctrl+nope");
    }
}
