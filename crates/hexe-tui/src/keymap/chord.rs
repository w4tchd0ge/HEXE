//! [`KeyChord`]: one key plus modifiers, in a single canonical form.
//!
//! # Syntax
//!
//! `mod+mod+key`, e.g. `ctrl+space`, `alt+,`, `ctrl+shift+p`, `f5`, `?`.
//! Modifiers are case-insensitive: `ctrl` (`control`), `alt` (`meta`,
//! `option`), `shift`, `super` (`cmd`, `win`). Named keys are
//! case-insensitive too: `space`, `enter` (`return`), `esc` (`escape`),
//! `tab`, `backtab`, `backspace`, `delete` (`del`), `insert` (`ins`), `up`,
//! `down`, `left`, `right`, `home`, `end`, `pageup` (`pgup`), `pagedown`
//! (`pgdn`), `menu`, `f1`–`f24` and `plus` (also written as a trailing `+`,
//! e.g. `ctrl++`). Any other single character is a character key.
//!
//! # Canonical form
//!
//! Terminals report the same physical chord in different ways, so both
//! parsed chords and incoming key events are normalised:
//!
//! * **Letters** are stored lowercase, with `shift` as an explicit modifier:
//!   `ctrl+R`, `ctrl+shift+r` and crossterm's kitty report `ctrl+'R'` (shift
//!   folded into the char) all become `ctrl+shift+r`.
//! * **Other characters** (punctuation, digits, symbols) are stored as the
//!   character actually produced, with `shift` dropped: `ctrl+shift+.`,
//!   `ctrl+shift+'.'` (kitty without alternate keys), `ctrl+'>'` (kitty with
//!   alternate keys, or legacy) and `ctrl+shift+'>'` all become `ctrl+>`. When
//!   `shift` arrives with an unshifted US-layout character (`.` `,` `/` `1` …)
//!   the US-layout shifted character is substituted. On other layouts write
//!   the produced character directly (e.g. `ctrl+:`).
//! * Exception for incoming events: an **unmodified** (no ctrl/alt/super)
//!   shifted non-letter is always the character the layout produced (legacy
//!   and kitty terminals send it as text; Windows reports the produced char
//!   plus the shift flag), so shift is dropped *without* US substitution.
//!   Otherwise typing `/` (shift+7) on a German Windows layout would arrive
//!   as `?`.
//! * `shift+tab` is `backtab`. `space` keeps `shift` (it has no shifted
//!   character).
//!
//! `Display` prints the canonical form, and `parse(display(c)) == c`.

use std::fmt;
use std::str::FromStr;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// Modifier keys held with a chord.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Mods {
    /// Control.
    pub ctrl: bool,
    /// Alt / Option / Meta (legacy ESC prefix).
    pub alt: bool,
    /// Shift (only kept where it is not folded into the character).
    pub shift: bool,
    /// Super / Command / Windows key (kitty protocol only).
    pub super_: bool,
}

impl Mods {
    /// No modifiers.
    pub const NONE: Self = Self {
        ctrl: false,
        alt: false,
        shift: false,
        super_: false,
    };

    /// Converts crossterm modifiers, ignoring hyper and meta.
    ///
    /// crossterm sets `HYPER` / `META` only from the kitty protocol's own
    /// hyper (16) and meta (32) bits, which are distinct from Alt (Alt is
    /// reported as `ALT` in every mode, including the legacy ESC prefix).
    /// They are rarely configured and have no chord syntax, so they are
    /// dropped and the remaining modifiers kept: hyper+ctrl+q is ctrl+q.
    /// Mapping meta to alt would make kitty's alt+meta+x collide with alt+x
    /// for no gain.
    pub fn from_crossterm(m: KeyModifiers) -> Self {
        Self {
            ctrl: m.contains(KeyModifiers::CONTROL),
            alt: m.contains(KeyModifiers::ALT),
            shift: m.contains(KeyModifiers::SHIFT),
            super_: m.contains(KeyModifiers::SUPER),
        }
    }
}

/// A key, independent of modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Key {
    /// A character key (`' '` is the space bar).
    Char(char),
    /// Enter / Return.
    Enter,
    /// Escape.
    Esc,
    /// Tab.
    Tab,
    /// Shift+Tab.
    BackTab,
    /// Backspace.
    Backspace,
    /// Delete.
    Delete,
    /// Insert.
    Insert,
    /// Arrow up.
    Up,
    /// Arrow down.
    Down,
    /// Arrow left.
    Left,
    /// Arrow right.
    Right,
    /// Home.
    Home,
    /// End.
    End,
    /// Page up.
    PageUp,
    /// Page down.
    PageDown,
    /// The context-menu key.
    Menu,
    /// Function key `F1`..=`F24`.
    F(u8),
}

/// Highest function key the parser accepts.
const MAX_F: u8 = 24;

/// Named keys, canonical name first.
const NAMED: &[(&str, Key)] = &[
    ("space", Key::Char(' ')),
    ("plus", Key::Char('+')),
    ("enter", Key::Enter),
    ("return", Key::Enter),
    ("esc", Key::Esc),
    ("escape", Key::Esc),
    ("tab", Key::Tab),
    ("backtab", Key::BackTab),
    ("backspace", Key::Backspace),
    ("delete", Key::Delete),
    ("del", Key::Delete),
    ("insert", Key::Insert),
    ("ins", Key::Insert),
    ("up", Key::Up),
    ("down", Key::Down),
    ("left", Key::Left),
    ("right", Key::Right),
    ("home", Key::Home),
    ("end", Key::End),
    ("pageup", Key::PageUp),
    ("pgup", Key::PageUp),
    ("pagedown", Key::PageDown),
    ("pgdn", Key::PageDown),
    ("menu", Key::Menu),
];

/// US-layout shift map: unshifted character → shifted character.
fn us_shifted(c: char) -> Option<char> {
    Some(match c {
        '`' => '~',
        '1' => '!',
        '2' => '@',
        '3' => '#',
        '4' => '$',
        '5' => '%',
        '6' => '^',
        '7' => '&',
        '8' => '*',
        '9' => '(',
        '0' => ')',
        '-' => '_',
        '=' => '+',
        '[' => '{',
        ']' => '}',
        '\\' => '|',
        ';' => ':',
        '\'' => '"',
        ',' => '<',
        '.' => '>',
        '/' => '?',
        _ => return None,
    })
}

/// Lowercase form of `c` if it is an uppercase letter with a single-char
/// lowercase mapping.
fn single_lower(c: char) -> Option<char> {
    if !c.is_uppercase() {
        return None;
    }
    let mut it = c.to_lowercase();
    match (it.next(), it.next()) {
        (Some(l), None) if l != c => Some(l),
        _ => None,
    }
}

/// A key plus modifiers in canonical form (see the module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KeyChord {
    /// Held modifiers.
    pub mods: Mods,
    /// The key.
    pub key: Key,
}

impl KeyChord {
    /// Builds a chord and normalises it to canonical form.
    pub fn new(mods: Mods, key: Key) -> Self {
        let mut mods = mods;
        let key = match key {
            Key::Char(' ') => Key::Char(' '),
            Key::Char(c) => {
                if let Some(lower) = single_lower(c) {
                    mods.shift = true;
                    Key::Char(lower)
                } else if c.is_lowercase() {
                    Key::Char(c)
                } else {
                    // Caseless: shift is already part of the character.
                    let c = if mods.shift {
                        us_shifted(c).unwrap_or(c)
                    } else {
                        c
                    };
                    mods.shift = false;
                    Key::Char(c)
                }
            }
            Key::Tab if mods.shift => {
                mods.shift = false;
                Key::BackTab
            }
            Key::BackTab => {
                mods.shift = false;
                Key::BackTab
            }
            other => other,
        };
        Self { mods, key }
    }

    /// Canonical chord for a crossterm key event, ignoring its kind.
    ///
    /// `None` for keys hexe does not bind (bare modifiers, media keys, …).
    /// Hyper/meta bits are ignored (see [`Mods::from_crossterm`]).
    pub fn from_key_event(ev: &KeyEvent) -> Option<Self> {
        let mods = Mods::from_crossterm(ev.modifiers);
        let mut mods = mods;
        let key = match ev.code {
            KeyCode::Char(c) if c.is_control() => return None,
            KeyCode::Char(c) => {
                // Plain typing: the reported char is already what the layout
                // produced, so shift must not be re-applied (see module docs).
                let caseless = c != ' ' && !c.is_uppercase() && !c.is_lowercase();
                if caseless && !(mods.ctrl || mods.alt || mods.super_) {
                    mods.shift = false;
                }
                Key::Char(c)
            }
            KeyCode::Enter => Key::Enter,
            KeyCode::Esc => Key::Esc,
            KeyCode::Tab => Key::Tab,
            KeyCode::BackTab => Key::BackTab,
            KeyCode::Backspace => Key::Backspace,
            KeyCode::Delete => Key::Delete,
            KeyCode::Insert => Key::Insert,
            KeyCode::Up => Key::Up,
            KeyCode::Down => Key::Down,
            KeyCode::Left => Key::Left,
            KeyCode::Right => Key::Right,
            KeyCode::Home => Key::Home,
            KeyCode::End => Key::End,
            KeyCode::PageUp => Key::PageUp,
            KeyCode::PageDown => Key::PageDown,
            KeyCode::Menu => Key::Menu,
            KeyCode::F(n) if (1..=MAX_F).contains(&n) => Key::F(n),
            _ => return None,
        };
        Some(Self::new(mods, key))
    }

    /// True if a legacy terminal cannot deliver this chord, so it only
    /// works when the kitty keyboard protocol was negotiated (UX spec
    /// section 5): ctrl+punctuation (and other non-letter characters except
    /// space), ctrl+shift+letter, `ctrl+i` / `ctrl+m` (the same bytes as Tab
    /// and Enter), any `super` chord, `menu`, and shift/ctrl+enter.
    pub fn needs_enhanced_keyboard(&self) -> bool {
        let m = self.mods;
        if m.super_ {
            return true;
        }
        match self.key {
            Key::Menu => true,
            Key::Enter => m.shift || m.ctrl,
            Key::Char(' ') => false,
            Key::Char(c) if m.ctrl => {
                if c.is_alphabetic() {
                    m.shift || c == 'i' || c == 'm'
                } else {
                    true
                }
            }
            _ => false,
        }
    }

    /// True for chords a text field consumes as editing input: no
    /// ctrl/alt/super, and a character or an editing/navigation key
    /// (including `insert`, the overwrite toggle). `esc`, `tab`/`backtab`
    /// and function keys are excluded so cancel, focus and help still work.
    pub fn is_text_input(&self) -> bool {
        if self.mods.ctrl || self.mods.alt || self.mods.super_ {
            return false;
        }
        matches!(
            self.key,
            Key::Char(_)
                | Key::Enter
                | Key::Backspace
                | Key::Delete
                | Key::Insert
                | Key::Up
                | Key::Down
                | Key::Left
                | Key::Right
                | Key::Home
                | Key::End
                | Key::PageUp
                | Key::PageDown
        )
    }

    /// The character an unbound chord types into a text widget, if any.
    ///
    /// Plain and shifted characters type themselves (`shift+a` is `A`).
    /// ctrl, alt and super chords type nothing, with one exception: Windows
    /// reports AltGr as **ctrl+alt** plus the produced character (AltGr+Q on
    /// a German layout is ctrl+alt+`@`). A ctrl+alt chord whose character
    /// is not an ASCII letter or digit is therefore treated as AltGr text;
    /// real ctrl+alt shortcuts use letters or digits. Bound chords never get
    /// here: the keymap resolves them first.
    pub fn text(&self) -> Option<char> {
        let Key::Char(c) = self.key else {
            return None;
        };
        let m = self.mods;
        if m.super_ {
            return None;
        }
        let altgr = m.ctrl && m.alt;
        if altgr && (c.is_ascii_alphanumeric() || c == ' ') {
            return None;
        }
        if (m.ctrl || m.alt) && !altgr {
            return None;
        }
        if m.shift {
            let mut up = c.to_uppercase();
            return match (up.next(), up.next()) {
                (Some(u), None) => Some(u),
                _ => Some(c),
            };
        }
        Some(c)
    }
}

impl KeyChord {
    /// What a legacy terminal (no kitty protocol) delivers for this chord,
    /// as crossterm reports it: the chord itself when it needs no kitty;
    /// `None` when nothing arrives at all (super chords, the menu key).
    /// `ctrl+i` arrives as Tab, `ctrl+shift+r` as `ctrl+r`, `ctrl+.` as a
    /// bare `.` (J2 capture warnings; the findings collapse guard).
    pub fn legacy_collapse(&self) -> Option<KeyChord> {
        if !self.needs_enhanced_keyboard() {
            return Some(*self);
        }
        if self.mods.super_ || self.key == Key::Menu {
            return None;
        }
        let alt = Mods {
            alt: self.mods.alt,
            ..Mods::NONE
        };
        let ctrl = Mods { ctrl: true, ..alt };
        Some(match self.key {
            // shift+enter / ctrl+enter arrive as CR.
            Key::Enter => KeyChord::new(alt, Key::Enter),
            Key::Char('i') => KeyChord::new(alt, Key::Tab),
            Key::Char('m') => KeyChord::new(alt, Key::Enter),
            Key::Char(ch) if ch.is_alphabetic() => {
                KeyChord::new(ctrl, Key::Char(ch.to_ascii_lowercase()))
            }
            Key::Char('[') => KeyChord::new(alt, Key::Esc),
            // 0x1C..0x1F are reported as ctrl+4..ctrl+7.
            Key::Char('\\') => KeyChord::new(ctrl, Key::Char('4')),
            Key::Char(']') => KeyChord::new(ctrl, Key::Char('5')),
            Key::Char('^') => KeyChord::new(ctrl, Key::Char('6')),
            Key::Char('/') | Key::Char('_') => KeyChord::new(ctrl, Key::Char('7')),
            // Other ctrl+punctuation: most terminals send the bare char.
            other => KeyChord::new(alt, other),
        })
    }

    /// Chords that need the kitty protocol and that a legacy terminal
    /// delivers as this one (`tab` ← `ctrl+i`, `ctrl+r` ← `ctrl+shift+r`):
    /// without the protocol hexe cannot tell them apart. Sorted, at most a
    /// handful.
    pub fn legacy_twins(&self) -> Vec<KeyChord> {
        let mut keys: Vec<Key> = (' '..='~').map(Key::Char).collect();
        keys.push(Key::Enter);
        let mut out = Vec::new();
        for key in keys {
            for (ctrl, alt, shift) in [
                (true, false, false),
                (true, false, true),
                (true, true, false),
                (true, true, true),
                (false, false, true),
                (false, true, true),
            ] {
                let c = KeyChord::new(
                    Mods {
                        ctrl,
                        alt,
                        shift,
                        super_: false,
                    },
                    key,
                );
                if c != *self
                    && c.needs_enhanced_keyboard()
                    && c.legacy_collapse() == Some(*self)
                    && !out.contains(&c)
                {
                    out.push(c);
                }
            }
        }
        out.sort();
        out
    }
}

/// Why a chord string failed to parse.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ChordParseError {
    /// The string was empty or whitespace.
    #[error("empty key chord")]
    Empty,
    /// A `+`-separated part was empty (e.g. `ctrl++a`).
    #[error("empty part in key chord")]
    EmptyPart,
    // QA-82: these echo bytes from the user's `keymap.toml`, so they are
    // escaped (`crate::cli::safe_text`) — a zero-width, bidi or combining
    // character shows as its code point instead of vanishing or piling onto
    // the surrounding warning text.
    /// A modifier name was not recognised.
    #[error("unknown modifier `{}`", crate::cli::safe_text(.0))]
    UnknownModifier(String),
    /// A modifier appeared twice.
    #[error("duplicate modifier `{}`", crate::cli::safe_text(.0))]
    DuplicateModifier(String),
    /// The key name was not recognised.
    #[error("unknown key `{}`", crate::cli::safe_text(.0))]
    UnknownKey(String),
}

impl FromStr for KeyChord {
    type Err = ChordParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        // ASCII-only trimming: a non-ASCII whitespace char (e.g. NBSP) is a
        // legitimate key and must survive a display → parse round trip.
        let s = s.trim_ascii();
        if s.is_empty() {
            return Err(ChordParseError::Empty);
        }
        let (prefix, key_part) = if s == "+" {
            ("", "+")
        } else if let Some(p) = s.strip_suffix("++") {
            (p, "+")
        } else {
            match s.rsplit_once('+') {
                Some((p, k)) => (p, k),
                None => ("", s),
            }
        };
        if key_part.is_empty() {
            return Err(ChordParseError::EmptyPart);
        }
        let mut mods = Mods::NONE;
        if !prefix.is_empty() {
            for part in prefix.split('+') {
                let part = part.trim_ascii();
                if part.is_empty() {
                    return Err(ChordParseError::EmptyPart);
                }
                let slot = match part.to_ascii_lowercase().as_str() {
                    "ctrl" | "control" => &mut mods.ctrl,
                    "alt" | "meta" | "option" => &mut mods.alt,
                    "shift" => &mut mods.shift,
                    "super" | "cmd" | "win" => &mut mods.super_,
                    _ => return Err(ChordParseError::UnknownModifier(part.to_owned())),
                };
                if *slot {
                    return Err(ChordParseError::DuplicateModifier(part.to_owned()));
                }
                *slot = true;
            }
        }
        Ok(Self::new(mods, parse_key(key_part.trim_ascii())?))
    }
}

fn parse_key(s: &str) -> Result<Key, ChordParseError> {
    let mut chars = s.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_control() {
            return Err(ChordParseError::UnknownKey(s.escape_default().to_string()));
        }
        return Ok(Key::Char(c));
    }
    let lower = s.to_ascii_lowercase();
    if let Some((_, key)) = NAMED.iter().find(|(name, _)| *name == lower) {
        return Ok(*key);
    }
    if let Some(n) = lower.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
        if (1..=MAX_F).contains(&n) {
            return Ok(Key::F(n));
        }
    }
    Err(ChordParseError::UnknownKey(s.to_owned()))
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Key::Char(' ') => f.write_str("space"),
            Key::Char('+') => f.write_str("plus"),
            Key::Char(c) => write!(f, "{c}"),
            Key::F(n) => write!(f, "f{n}"),
            other => {
                // Every non-char, non-F key has a canonical entry in NAMED.
                let name = NAMED
                    .iter()
                    .find(|(_, k)| k == other)
                    .map_or("?", |(n, _)| n);
                f.write_str(name)
            }
        }
    }
}

impl fmt::Display for KeyChord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let m = self.mods;
        for (on, name) in [
            (m.ctrl, "ctrl+"),
            (m.alt, "alt+"),
            (m.shift, "shift+"),
            (m.super_, "super+"),
        ] {
            if on {
                f.write_str(name)?;
            }
        }
        write!(f, "{}", self.key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// J2: what a legacy terminal sends for a kitty-only chord, and the
    /// kitty-only chords that arrive as a given one.
    #[test]
    fn legacy_collapse_and_twins() {
        let c = |s: &str| s.parse::<KeyChord>().unwrap();
        assert_eq!(c("ctrl+i").legacy_collapse(), Some(c("tab")));
        assert_eq!(c("ctrl+shift+r").legacy_collapse(), Some(c("ctrl+r")));
        assert_eq!(c("ctrl+.").legacy_collapse(), Some(c(".")));
        assert_eq!(c("super+x").legacy_collapse(), None);
        assert_eq!(c("f5").legacy_collapse(), Some(c("f5")));
        let twins = c("tab").legacy_twins();
        assert!(twins.contains(&c("ctrl+i")), "{twins:?}");
        assert!(twins.iter().all(KeyChord::needs_enhanced_keyboard));
        assert!(c("ctrl+r").legacy_twins().contains(&c("ctrl+shift+r")));
        assert!(c("enter").legacy_twins().contains(&c("ctrl+m")));
        assert!(c("f5").legacy_twins().is_empty());
        for t in c(".").legacy_twins() {
            assert_eq!(t.legacy_collapse(), Some(c(".")), "{t}");
        }
    }
    use crossterm::event::{KeyEventKind, KeyEventState};
    use proptest::prelude::*;

    fn p(s: &str) -> KeyChord {
        match s.parse() {
            Ok(c) => c,
            Err(e) => panic!("{s:?} failed to parse: {e}"),
        }
    }

    #[test]
    fn typed_text_including_altgr() {
        let n = KeyModifiers::NONE;
        let s = KeyModifiers::SHIFT;
        let ca = KeyModifiers::CONTROL | KeyModifiers::ALT;
        let text = |code, m| ev(code, m).and_then(|c| c.text());
        assert_eq!(text(KeyCode::Char('a'), n), Some('a'));
        assert_eq!(text(KeyCode::Char('A'), s), Some('A'));
        assert_eq!(text(KeyCode::Char('a'), s), Some('A'));
        assert_eq!(text(KeyCode::Char('é'), n), Some('é'));
        assert_eq!(text(KeyCode::Char('?'), s), Some('?'));
        assert_eq!(text(KeyCode::Char(' '), s), Some(' '));
        // Windows AltGr: ctrl+alt plus the produced character.
        assert_eq!(text(KeyCode::Char('@'), ca), Some('@'));
        assert_eq!(text(KeyCode::Char('€'), ca), Some('€'));
        assert_eq!(text(KeyCode::Char('{'), ca), Some('{'));
        assert_eq!(text(KeyCode::Char('ą'), ca), Some('ą'));
        // Real shortcuts type nothing.
        assert_eq!(text(KeyCode::Char('a'), ca), None);
        assert_eq!(text(KeyCode::Char('7'), ca), None);
        assert_eq!(text(KeyCode::Char('a'), KeyModifiers::CONTROL), None);
        assert_eq!(text(KeyCode::Char('@'), KeyModifiers::ALT), None);
        assert_eq!(text(KeyCode::Char('a'), KeyModifiers::SUPER), None);
        assert_eq!(text(KeyCode::Enter, n), None);
    }

    fn ev(code: KeyCode, m: KeyModifiers) -> Option<KeyChord> {
        KeyChord::from_key_event(&KeyEvent::new(code, m))
    }

    #[test]
    fn parses_spec_chords() {
        for (input, display) in [
            ("ctrl+space", "ctrl+space"),
            ("ctrl+shift+.", "ctrl+>"),
            ("ctrl+shift+,", "ctrl+<"),
            ("ctrl+.", "ctrl+."),
            ("alt+,", "alt+,"),
            ("CTRL+Shift+P", "ctrl+shift+p"),
            ("ctrl+R", "ctrl+shift+r"),
            ("f5", "f5"),
            ("F12", "f12"),
            ("?", "?"),
            ("shift+/", "?"),
            ("shift+tab", "backtab"),
            ("ctrl++", "ctrl+plus"),
            ("+", "plus"),
            ("ctrl+plus", "ctrl+plus"),
            (" alt + x ", "alt+x"),
            ("PgDn", "pagedown"),
            ("escape", "esc"),
            ("shift+space", "shift+space"),
            ("super+alt+ctrl+shift+a", "ctrl+alt+shift+super+a"),
        ] {
            assert_eq!(p(input).to_string(), display, "input {input:?}");
        }
    }

    #[test]
    fn non_ascii_whitespace_key_round_trips() {
        for c in ['\u{a0}', '\u{3000}'] {
            let chord = KeyChord::new(
                Mods {
                    ctrl: true,
                    ..Mods::NONE
                },
                Key::Char(c),
            );
            assert_eq!(chord.to_string().parse::<KeyChord>(), Ok(chord));
        }
    }

    #[test]
    fn rejects_bad_chords() {
        use ChordParseError::*;
        for (input, err) in [
            ("", Empty),
            ("   ", Empty),
            ("ctrl+", EmptyPart),
            ("ctrl++a", EmptyPart),
            ("hyper+a", UnknownModifier("hyper".into())),
            ("ctrl+ctrl+a", DuplicateModifier("ctrl".into())),
            ("ctrl+nope", UnknownKey("nope".into())),
            ("f0", UnknownKey("f0".into())),
            ("f25", UnknownKey("f25".into())),
        ] {
            assert_eq!(input.parse::<KeyChord>(), Err(err), "input {input:?}");
        }
        assert!(matches!("\u{7}".parse::<KeyChord>(), Err(UnknownKey(_))));
    }

    #[test]
    fn shifted_punctuation_both_reporting_styles() {
        let want = p("ctrl+shift+.");
        let c = KeyModifiers::CONTROL;
        let s = KeyModifiers::SHIFT;
        // kitty without REPORT_ALTERNATE_KEYS: base key + shift.
        assert_eq!(ev(KeyCode::Char('.'), c | s), Some(want));
        // kitty with alternate keys (crossterm folds shift) / legacy.
        assert_eq!(ev(KeyCode::Char('>'), c), Some(want));
        // Windows-style: shifted char *and* shift flag.
        assert_eq!(ev(KeyCode::Char('>'), c | s), Some(want));
        assert_eq!(want.to_string(), "ctrl+>");

        let comma = p("ctrl+shift+,");
        assert_eq!(ev(KeyCode::Char(','), c | s), Some(comma));
        assert_eq!(ev(KeyCode::Char('<'), c), Some(comma));

        // `?` arrives as '?' (legacy / kitty text) or '?'+shift (Windows).
        let help = p("?");
        assert_eq!(ev(KeyCode::Char('?'), KeyModifiers::NONE), Some(help));
        assert_eq!(ev(KeyCode::Char('?'), s), Some(help));
        // Keymap files still read `shift+/` as US-layout `?`.
        assert_eq!(p("shift+/"), help);
    }

    #[test]
    fn letters_normalise_to_lowercase_plus_shift() {
        let want = p("ctrl+shift+r");
        let c = KeyModifiers::CONTROL;
        let s = KeyModifiers::SHIFT;
        assert_eq!(ev(KeyCode::Char('r'), c | s), Some(want));
        assert_eq!(ev(KeyCode::Char('R'), c), Some(want));
        assert_eq!(ev(KeyCode::Char('R'), c | s), Some(want));
        // Legacy plain uppercase: crossterm adds SHIFT itself.
        assert_eq!(ev(KeyCode::Char('Q'), s), Some(p("shift+q")));
        assert_eq!(ev(KeyCode::Char('q'), c), Some(p("ctrl+q")));
    }

    #[test]
    fn special_keys_normalise() {
        let s = KeyModifiers::SHIFT;
        assert_eq!(ev(KeyCode::BackTab, s), Some(p("backtab")));
        assert_eq!(ev(KeyCode::Tab, s), Some(p("backtab")));
        assert_eq!(
            ev(KeyCode::Char(' '), KeyModifiers::CONTROL),
            Some(p("ctrl+space"))
        );
        assert_eq!(ev(KeyCode::F(5), KeyModifiers::NONE), Some(p("f5")));
        assert_eq!(ev(KeyCode::Char(','), KeyModifiers::ALT), Some(p("alt+,")));
    }

    /// The `KeyEvent`s crossterm 0.29 actually produces for one physical
    /// chord in each reporting style (legacy bytes, kitty with
    /// DISAMBIGUATE only, kitty with REPORT_ALTERNATE_KEYS where crossterm
    /// folds shift into the char, Windows console) all map to one chord.
    #[test]
    fn every_reporting_style_yields_the_same_chord() {
        let n = KeyModifiers::NONE;
        let c = KeyModifiers::CONTROL;
        let s = KeyModifiers::SHIFT;
        let a = KeyModifiers::ALT;
        #[allow(clippy::type_complexity)]
        let table: &[(&str, &[(KeyCode, KeyModifiers)])] = &[
            // 0x12 legacy; CSI 114;5u kitty; Windows.
            ("ctrl+r", &[(KeyCode::Char('r'), c)]),
            (
                "ctrl+shift+r",
                &[
                    (KeyCode::Char('r'), c | s), // kitty disambiguate
                    (KeyCode::Char('R'), c),     // kitty alternate (folded)
                    (KeyCode::Char('R'), c | s), // Windows
                ],
            ),
            (
                "alt+shift+r",
                &[
                    (KeyCode::Char('R'), a | s), // legacy ESC R
                    (KeyCode::Char('R'), a),     // kitty alternate
                    (KeyCode::Char('r'), a | s), // kitty disambiguate
                ],
            ),
            // Caps Lock on a legacy terminal: 'A' (crossterm adds SHIFT).
            (
                "shift+a",
                &[(KeyCode::Char('A'), s), (KeyCode::Char('A'), n)],
            ),
            // NUL in legacy; CSI 32;5u in kitty.
            ("ctrl+space", &[(KeyCode::Char(' '), c)]),
            (
                "backtab",
                &[
                    (KeyCode::BackTab, s), // ESC [ Z, kitty CSI 9;2u, Windows
                    (KeyCode::BackTab, n),
                    (KeyCode::Tab, s),
                ],
            ),
            (
                "ctrl+backtab",
                &[(KeyCode::BackTab, c | s), (KeyCode::Tab, c | s)],
            ),
            (
                "alt+>",
                &[
                    (KeyCode::Char('>'), a),     // legacy ESC >, kitty alternate
                    (KeyCode::Char('.'), a | s), // kitty disambiguate
                    (KeyCode::Char('>'), a | s), // Windows
                ],
            ),
            // Legacy 0x1F is reported by crossterm as ctrl+7.
            ("ctrl+7", &[(KeyCode::Char('7'), c)]),
        ];
        for (want, events) in table {
            for (code, m) in *events {
                assert_eq!(ev(*code, *m), Some(p(want)), "{code:?} {m:?} -> {want}");
            }
        }
    }

    /// Regression: Windows reports the *produced* character plus the shift
    /// flag. On non-US layouts that char may be a US-unshifted one (German
    /// shift+7 = `/`, shift+0 = `=`; French AZERTY digits need shift), which
    /// must not be US-shifted again or text entry is corrupted.
    #[test]
    fn plain_shifted_typing_keeps_the_produced_char() {
        let s = KeyModifiers::SHIFT;
        for ch in ['/', '=', ';', '1', '0', ',', '.', '-', '\''] {
            let chord = ev(KeyCode::Char(ch), s);
            assert_eq!(
                chord,
                Some(KeyChord::new(Mods::NONE, Key::Char(ch))),
                "{ch}"
            );
            assert!(chord.is_some_and(|c| c.is_text_input()));
        }
        // With ctrl/alt the char may be the unshifted base key (kitty
        // without alternate keys), so the US substitution still applies.
        assert_eq!(
            ev(KeyCode::Char('.'), KeyModifiers::CONTROL | s),
            Some(p("ctrl+>"))
        );
    }

    #[test]
    fn unbindable_events_yield_none() {
        assert_eq!(ev(KeyCode::Null, KeyModifiers::NONE), None);
        assert_eq!(ev(KeyCode::CapsLock, KeyModifiers::NONE), None);
        assert_eq!(ev(KeyCode::F(30), KeyModifiers::NONE), None);
        // Hyper/meta are ignored, not fatal: the other modifiers survive.
        assert_eq!(ev(KeyCode::Char('a'), KeyModifiers::HYPER), Some(p("a")));
        assert_eq!(
            ev(
                KeyCode::Char('q'),
                KeyModifiers::META | KeyModifiers::HYPER | KeyModifiers::CONTROL
            ),
            Some(p("ctrl+q"))
        );
        assert_eq!(
            ev(KeyCode::Char('x'), KeyModifiers::META | KeyModifiers::ALT),
            Some(p("alt+x"))
        );
        assert_eq!(ev(KeyCode::Char('\u{1b}'), KeyModifiers::NONE), None);
    }

    #[test]
    fn event_kind_does_not_affect_chord() {
        for kind in [
            KeyEventKind::Press,
            KeyEventKind::Repeat,
            KeyEventKind::Release,
        ] {
            let e = KeyEvent::new_with_kind_and_state(
                KeyCode::Char('q'),
                KeyModifiers::CONTROL,
                kind,
                KeyEventState::empty(),
            );
            assert_eq!(KeyChord::from_key_event(&e), Some(p("ctrl+q")));
        }
    }

    #[test]
    fn text_input_classification() {
        assert!(p("a").is_text_input());
        assert!(p("shift+a").is_text_input());
        assert!(p("?").is_text_input());
        assert!(p("enter").is_text_input());
        assert!(p("shift+left").is_text_input());
        assert!(!p("ctrl+a").is_text_input());
        assert!(!p("alt+a").is_text_input());
        assert!(p("space").is_text_input());
        assert!(p("shift+space").is_text_input());
        assert!(p("backspace").is_text_input());
        assert!(p("insert").is_text_input());
        assert!(!p("esc").is_text_input());
        assert!(!p("tab").is_text_input());
        assert!(!p("backtab").is_text_input());
        assert!(!p("super+a").is_text_input());
        assert!(!p("f5").is_text_input());
    }

    fn arb_key() -> impl Strategy<Value = Key> {
        prop_oneof![
            any::<char>()
                .prop_filter("printable", |c| !c.is_control())
                .prop_map(Key::Char),
            proptest::sample::select(vec!['\u{a0}', '\u{2003}', '\u{3000}', 'ß', 'İ', 'ǅ'])
                .prop_map(Key::Char),
            (0x20u8..0x7f).prop_map(|b| Key::Char(char::from(b))),
            (1..=MAX_F).prop_map(Key::F),
            proptest::sample::select(NAMED.iter().map(|(_, k)| *k).collect::<Vec<_>>()),
        ]
    }

    #[test]
    fn enhanced_keyboard_predicate_follows_ux_spec() {
        for s in [
            "ctrl+.",
            "ctrl+,",
            "ctrl+>",
            "ctrl+[",
            "ctrl+1",
            "ctrl+shift+p",
            "ctrl+shift+r",
            "ctrl+i",
            "ctrl+m",
            "super+a",
            "menu",
            "shift+enter",
            "ctrl+enter",
        ] {
            assert!(p(s).needs_enhanced_keyboard(), "{s}");
        }
        for s in [
            "ctrl+p",
            "ctrl+r",
            "ctrl+q",
            "ctrl+space",
            "alt+.",
            "alt+shift+.",
            "alt+shift+r",
            "alt+i",
            "f5",
            "?",
            "enter",
            "tab",
            "backtab",
            "shift+f10",
            "ctrl+pagedown",
            "alt+right",
        ] {
            assert!(!p(s).needs_enhanced_keyboard(), "{s}");
        }
    }

    fn arb_mods() -> impl Strategy<Value = Mods> {
        any::<[bool; 4]>().prop_map(|[ctrl, alt, shift, super_]| Mods {
            ctrl,
            alt,
            shift,
            super_,
        })
    }

    proptest! {
        #[test]
        fn display_parse_round_trip(mods in arb_mods(), key in arb_key()) {
            let chord = KeyChord::new(mods, key);
            let shown = chord.to_string();
            prop_assert_eq!(shown.parse::<KeyChord>(), Ok(chord), "shown {}", shown);
        }

        #[test]
        fn normalisation_is_idempotent(mods in arb_mods(), key in arb_key()) {
            let once = KeyChord::new(mods, key);
            prop_assert_eq!(KeyChord::new(once.mods, once.key), once);
        }

        #[test]
        fn parser_never_panics(s in "\\PC{0,24}") {
            let _ = s.parse::<KeyChord>();
        }
    }
}
