//! Display labels for chords (UX spec section 5).
//!
//! The canonical chord form (`ctrl+>`) is for `keymap.toml` and conflict
//! messages only. Everything the user reads elsewhere goes through here:
//!
//! * [`full`]: palette, help, menus, Settings. `Ctrl+Shift+.`, `Alt+→`,
//!   `Shift+Tab`, `Ctrl+Plus`.
//! * [`compact`]: status bar and narrow widths, ASCII nano-style. `^R`,
//!   `^Sh-.`, `M-Sh-R`, `F5`, `^Space`.
//!
//! [`KeyLabels`] chooses between the physical US chord (`Ctrl+Shift+.`,
//! the default) and the produced character (`Ctrl+>`) for shifted
//! punctuation. [`display_order`] puts deliverable chords first when the
//! kitty keyboard protocol was not negotiated; [`Labeler::order`] also puts
//! the keys a multiplexer takes (Q9, [`Multiplexer::grabs`]) last.

use super::chord::{Key, KeyChord};
use super::{Context, Keymap};
use crate::action::Action;
use crate::terminal::profile::{konsole_grabs, Multiplexer};

/// How shifted punctuation is labelled (`[ui] key_labels`, parsed by the
/// config system).
pub use crate::config::KeyLabels;

/// US-layout unshift map: shifted character → the key that produces it.
/// `+` is excluded because it has its own name (`Plus`).
fn us_unshifted(c: char) -> Option<char> {
    Some(match c {
        '~' => '`',
        '!' => '1',
        '@' => '2',
        '#' => '3',
        '$' => '4',
        '%' => '5',
        '^' => '6',
        '&' => '7',
        '*' => '8',
        '(' => '9',
        ')' => '0',
        '_' => '-',
        '{' => '[',
        '}' => ']',
        '|' => '\\',
        ':' => ';',
        '"' => '\'',
        '<' => ',',
        '>' => '.',
        '?' => '/',
        _ => return None,
    })
}

/// Label style for named keys.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
    Full,
    Compact,
}

/// The key part of a label plus whether it implies an extra shift.
fn key_part(key: Key, bare: bool, shift: bool, labels: KeyLabels, style: Style) -> (bool, String) {
    let full = style == Style::Full;
    let named = |f: &str, c: &str| (false, if full { f } else { c }.to_owned());
    match key {
        Key::Char(' ') => named("Space", "Space"),
        Key::Char('+') => named("Plus", "Plus"),
        // A keymap.toml chord on a bidi override, zero-width or combining
        // character must not reach the screen raw (QA J1): `U+202E`.
        Key::Char(c) if hexe_core::http::display::is_hidden_char(c) => {
            (false, format!("U+{:04X}", u32::from(c)))
        }
        Key::Char(c) if c.is_alphabetic() => {
            if bare && !shift {
                (false, c.to_string())
            } else {
                (false, c.to_uppercase().collect())
            }
        }
        Key::Char(c) => {
            // A bare printable key keeps its character (`?`).
            if bare || labels == KeyLabels::Produced {
                return (false, c.to_string());
            }
            match us_unshifted(c) {
                Some(base) => (true, base.to_string()),
                None => (false, c.to_string()),
            }
        }
        Key::Enter => named("Enter", "Enter"),
        Key::Esc => named("Esc", "Esc"),
        Key::Tab => named("Tab", "Tab"),
        Key::BackTab => (true, "Tab".to_owned()),
        Key::Backspace => named("Backspace", "Bksp"),
        Key::Delete => named("Del", "Del"),
        Key::Insert => named("Ins", "Ins"),
        Key::Up => named("↑", "Up"),
        Key::Down => named("↓", "Down"),
        Key::Left => named("←", "Left"),
        Key::Right => named("→", "Right"),
        Key::Home => named("Home", "Home"),
        Key::End => named("End", "End"),
        Key::PageUp => named("PgUp", "PgUp"),
        Key::PageDown => named("PgDn", "PgDn"),
        Key::Menu => named("Menu", "Menu"),
        Key::F(n) => (false, format!("F{n}")),
    }
}

fn render(chord: &KeyChord, labels: KeyLabels, style: Style) -> String {
    let m = chord.mods;
    let bare = !(m.ctrl || m.alt || m.super_);
    let (extra_shift, key) = key_part(chord.key, bare, m.shift, labels, style);
    let shift = m.shift || extra_shift;
    let mut out = String::new();
    let mods: [(bool, &str, &str); 4] = [
        (m.ctrl, "Ctrl+", "^"),
        (m.alt, "Alt+", "M-"),
        (shift, "Shift+", "Sh-"),
        (m.super_, "Super+", "Su-"),
    ];
    for (on, f, c) in mods {
        if on {
            out.push_str(if style == Style::Full { f } else { c });
        }
    }
    out.push_str(&key);
    out
}

/// Full display label: `Ctrl+Shift+R`, `Alt+→`, `Shift+Tab`, `?`.
pub fn full(chord: &KeyChord, labels: KeyLabels) -> String {
    render(chord, labels, Style::Full)
}

/// Compact ASCII label for the status bar: `^R`, `M-.`, `^Sh-.`, `F5`.
pub fn compact(chord: &KeyChord, labels: KeyLabels) -> String {
    render(chord, labels, Style::Compact)
}

/// `chords` in display order: declared order with kitty active; otherwise
/// deliverable chords first (stable), then those needing kitty.
pub fn display_order(chords: &[KeyChord], enhanced: bool) -> Vec<KeyChord> {
    if enhanced {
        return chords.to_vec();
    }
    let (ok, kitty): (Vec<KeyChord>, Vec<KeyChord>) =
        chords.iter().partition(|c| !c.needs_enhanced_keyboard());
    ok.into_iter().chain(kitty).collect()
}

/// Labels the live bindings of actions, given what the terminal negotiated.
#[derive(Debug, Clone, Copy)]
pub struct Labeler<'a> {
    /// Active keymap.
    pub keymap: &'a Keymap,
    /// Whether the kitty keyboard protocol was negotiated.
    pub enhanced: bool,
    /// Shifted-punctuation style.
    pub labels: KeyLabels,
    /// The multiplexer in effect (Q9): the keys it takes count as not
    /// deliverable.
    pub multiplexer: Option<Multiplexer>,
    /// Konsole's own shortcuts are in force: the keys they take count as
    /// not deliverable. Only with the enhanced keys, where a chord is
    /// otherwise trusted to arrive.
    pub konsole: bool,
}

impl<'a> Labeler<'a> {
    /// A labeler over `keymap`.
    pub fn new(keymap: &'a Keymap, enhanced: bool, labels: KeyLabels) -> Self {
        Self {
            keymap,
            enhanced,
            labels,
            multiplexer: None,
            konsole: false,
        }
    }

    /// This labeler, with the keys `multiplexer` takes marked undeliverable.
    pub fn with_multiplexer(mut self, multiplexer: Option<Multiplexer>) -> Self {
        self.multiplexer = multiplexer;
        self
    }

    /// This labeler, with the keys Konsole's own shortcuts take marked
    /// undeliverable if `on`.
    pub fn with_konsole(mut self, on: bool) -> Self {
        self.konsole = on;
        self
    }

    /// True if one of Konsole's own shortcuts takes `chord`.
    fn konsole_takes(&self, chord: &KeyChord) -> bool {
        self.konsole && self.enhanced && konsole_grabs(chord)
    }

    /// Chords firing `action` under `chain`, in display order.
    pub fn chords(&self, action: &Action, chain: &[Context]) -> Vec<KeyChord> {
        self.order(&self.keymap.bindings_for(action, chain))
    }

    /// `chords` in display order: [`display_order`], then (stable) the keys
    /// the multiplexer or Konsole takes last.
    pub fn order(&self, chords: &[KeyChord]) -> Vec<KeyChord> {
        let ordered = display_order(chords, self.enhanced);
        if self.multiplexer.is_none() && !self.konsole {
            return ordered;
        }
        let (ok, taken): (Vec<KeyChord>, Vec<KeyChord>) =
            ordered.into_iter().partition(|c| !self.grabbed(c));
        ok.into_iter().chain(taken).collect()
    }

    /// True if the multiplexer in effect or Konsole takes `chord`.
    pub fn grabbed(&self, chord: &KeyChord) -> bool {
        self.konsole_takes(chord)
            || self
                .multiplexer
                .is_some_and(|m| m.grabs(chord, self.enhanced))
    }

    /// True if this terminal can deliver `chord`.
    pub fn deliverable(&self, chord: &KeyChord) -> bool {
        (self.enhanced || !chord.needs_enhanced_keyboard()) && !self.grabbed(chord)
    }

    /// Why `chord` is not deliverable, as the mark after it: `kitty` (needs
    /// the protocol) or what takes it (`zellij`, `konsole`).
    pub fn marker(&self, chord: &KeyChord) -> &'static str {
        if !self.enhanced && chord.needs_enhanced_keyboard() {
            return "kitty";
        }
        match self.multiplexer {
            Some(m) if m.grabs(chord, self.enhanced) => m.id(),
            _ if self.konsole_takes(chord) => "konsole",
            _ => "kitty",
        }
    }

    /// Full label of one chord.
    pub fn full(&self, chord: &KeyChord) -> String {
        full(chord, self.labels)
    }

    /// Full label of the first binding, suffixed ` (kitty)` when only
    /// undeliverable chords exist. `None` if unbound.
    pub fn primary_full(&self, action: &Action, chain: &[Context]) -> Option<String> {
        let chord = *self.chords(action, chain).first()?;
        let mut s = self.full(&chord);
        if !self.deliverable(&chord) {
            s.push_str(&format!(" ({})", self.marker(&chord)));
        }
        Some(s)
    }

    /// Compact label of the first deliverable binding (status bar); chords
    /// needing kitty are hidden when it was not negotiated.
    #[allow(dead_code)] // the status bar uses `compact_preferring`; kept for tests and J1
    pub fn primary_compact(&self, action: &Action, chain: &[Context]) -> Option<String> {
        self.compact_preferring(action, chain, None)
    }

    /// Like [`Labeler::primary_compact`], but shows `prefer` instead when it
    /// is one of the action's bindings under `chain` and deliverable.
    pub fn compact_preferring(
        &self,
        action: &Action,
        chain: &[Context],
        prefer: Option<KeyChord>,
    ) -> Option<String> {
        let chords = self.chords(action, chain);
        prefer
            .filter(|p| chords.contains(p) && self.deliverable(p))
            .or_else(|| chords.into_iter().find(|c| self.deliverable(c)))
            .map(|c| compact(&c, self.labels))
    }

    /// [`Labeler::compact_preferring`] in the full style (`Alt+Shift+R`):
    /// the tutorial's status line and cheat sheet, which sit beside its
    /// prose and must spell a chord the way the prose does (QA-2405).
    pub fn full_preferring(
        &self,
        action: &Action,
        chain: &[Context],
        prefer: Option<KeyChord>,
    ) -> Option<String> {
        let chords = self.chords(action, chain);
        prefer
            .filter(|p| chords.contains(p) && self.deliverable(p))
            .or_else(|| chords.into_iter().find(|c| self.deliverable(c)))
            .map(|c| full(&c, self.labels))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> KeyChord {
        match s.parse() {
            Ok(c) => c,
            Err(e) => panic!("{s:?}: {e}"),
        }
    }

    #[test]
    fn full_labels_follow_ux_spec() {
        for (chord, want) in [
            ("ctrl+r", "Ctrl+R"),
            ("ctrl+shift+r", "Ctrl+Shift+R"),
            ("ctrl+>", "Ctrl+Shift+."),
            ("ctrl+shift+.", "Ctrl+Shift+."),
            ("alt+<", "Alt+Shift+,"),
            ("alt+.", "Alt+."),
            ("?", "?"),
            ("j", "j"),
            ("ctrl+space", "Ctrl+Space"),
            ("ctrl+plus", "Ctrl+Plus"),
            ("backtab", "Shift+Tab"),
            ("alt+right", "Alt+→"),
            ("up", "↑"),
            ("pagedown", "PgDn"),
            ("ctrl+pageup", "Ctrl+PgUp"),
            ("shift+f10", "Shift+F10"),
            ("f5", "F5"),
            ("esc", "Esc"),
            ("delete", "Del"),
            ("insert", "Ins"),
            ("menu", "Menu"),
            ("super+alt+ctrl+shift+a", "Ctrl+Alt+Shift+Super+A"),
            ("alt+1", "Alt+1"),
        ] {
            assert_eq!(full(&p(chord), KeyLabels::Physical), want, "{chord}");
        }
    }

    #[test]
    fn produced_labels_keep_the_character() {
        assert_eq!(full(&p("ctrl+>"), KeyLabels::Produced), "Ctrl+>");
        assert_eq!(full(&p("alt+<"), KeyLabels::Produced), "Alt+<");
        assert_eq!(compact(&p("ctrl+>"), KeyLabels::Produced), "^>");
        // Letters are unaffected.
        assert_eq!(
            full(&p("ctrl+shift+r"), KeyLabels::Produced),
            "Ctrl+Shift+R"
        );
    }

    #[test]
    fn compact_labels_follow_ux_spec() {
        for (chord, want) in [
            ("ctrl+r", "^R"),
            ("ctrl+shift+.", "^Sh-."),
            ("alt+.", "M-."),
            ("alt+shift+r", "M-Sh-R"),
            ("shift+f10", "Sh-F10"),
            ("f5", "F5"),
            ("ctrl+space", "^Space"),
            ("alt+m", "M-M"),
            ("tab", "Tab"),
            ("backtab", "Sh-Tab"),
            ("alt+left", "M-Left"),
            ("backspace", "Bksp"),
            ("?", "?"),
        ] {
            assert_eq!(compact(&p(chord), KeyLabels::Physical), want, "{chord}");
        }
    }

    /// QA J1: a keymap.toml chord on a bidi, zero-width or combining
    /// character is labelled by its code point, never drawn raw (it would
    /// reorder or hide the help, palette and status bar text around it).
    #[test]
    fn hidden_characters_are_labelled_by_code_point() {
        for (chord, want) in [
            ("\u{202E}", "U+202E"),
            ("alt+\u{200B}", "Alt+U+200B"),
            ("ctrl+\u{0301}", "Ctrl+U+0301"),
            ("\u{FEFF}", "U+FEFF"),
        ] {
            for labels in [KeyLabels::Physical, KeyLabels::Produced] {
                assert_eq!(full(&p(chord), labels), want, "{chord:?}");
            }
            assert!(compact(&p(chord), KeyLabels::Physical).is_ascii());
        }
        // Printable non-ASCII characters keep their glyph.
        assert_eq!(full(&p("alt+é"), KeyLabels::Physical), "Alt+É");
        assert_eq!(full(&p("ü"), KeyLabels::Physical), "ü");
    }

    #[test]
    fn compact_labels_are_ascii() {
        for chord in ["alt+right", "up", "down", "left", "ctrl+>", "pagedown"] {
            assert!(
                compact(&p(chord), KeyLabels::Physical).is_ascii(),
                "{chord}"
            );
        }
    }

    #[test]
    fn display_order_puts_deliverable_chords_first_without_kitty() {
        let declared = [p("ctrl+shift+r"), p("alt+shift+r")];
        assert_eq!(display_order(&declared, true), declared);
        assert_eq!(
            display_order(&declared, false),
            [p("alt+shift+r"), p("ctrl+shift+r")]
        );
        let tabs = [p("ctrl+."), p("alt+."), p("ctrl+pagedown")];
        assert_eq!(
            display_order(&tabs, false),
            [p("alt+."), p("ctrl+pagedown"), p("ctrl+.")]
        );
    }

    #[test]
    fn labeler_hides_or_marks_kitty_chords_when_not_negotiated() {
        let km = match Keymap::defaults() {
            Ok(k) => k,
            Err(e) => panic!("{e}"),
        };
        let legacy = Labeler::new(&km, false, KeyLabels::Physical);
        let kitty = Labeler::new(&km, true, KeyLabels::Physical);
        let go = Action::SwitchToRecast;
        assert_eq!(
            legacy.primary_full(&go, &[]).as_deref(),
            Some("Alt+Shift+R")
        );
        assert_eq!(
            kitty.primary_full(&go, &[]).as_deref(),
            Some("Ctrl+Shift+R")
        );
        assert_eq!(legacy.primary_compact(&go, &[]).as_deref(), Some("M-Sh-R"));
        let palette = Action::CommandPalette;
        assert_eq!(legacy.primary_compact(&palette, &[]).as_deref(), Some("^P"));
        assert_eq!(
            kitty.primary_compact(&palette, &[]).as_deref(),
            Some("^Sh-P")
        );
        // Unbound: nothing.
        assert_eq!(legacy.primary_full(&Action::CastRequest, &[]), None);
        // Only a kitty chord bound: full label is marked, compact hidden.
        let mut only = km.clone();
        let file = match super::super::KeymapFile::parse("[global]\n\"app.help\" = \"ctrl+/\"") {
            Ok(f) => f,
            Err(e) => panic!("{e}"),
        };
        if let Err(e) = only.merge(&file) {
            panic!("{e}");
        }
        let l = Labeler::new(&only, false, KeyLabels::Physical);
        assert_eq!(
            l.primary_full(&Action::Help, &[]).as_deref(),
            Some("Ctrl+/ (kitty)")
        );
        assert_eq!(l.primary_compact(&Action::Help, &[]), None);
    }

    #[test]
    fn compact_preferring_uses_the_preferred_chord_only_when_live() {
        let km = match Keymap::defaults() {
            Ok(k) => k,
            Err(e) => panic!("{e}"),
        };
        let chain = [Context::Editor, Context::Recast];
        let l = Labeler::new(&km, false, KeyLabels::Physical);
        let next = Action::RecastHistoryNext;
        assert_eq!(
            l.compact_preferring(&next, &chain, Some(p("alt+right")))
                .as_deref(),
            Some("M-Right")
        );
        // Not bound (here: wrong context): falls back to the first
        // deliverable chord, or nothing.
        assert_eq!(l.compact_preferring(&next, &[], Some(p("alt+right"))), None);
        // Bound but not deliverable without kitty: not preferred.
        assert_eq!(
            l.compact_preferring(&next, &chain, Some(p("ctrl+shift+.")))
                .as_deref(),
            l.primary_compact(&next, &chain).as_deref()
        );
    }

    /// Q9: a multiplexer's keys go last and are marked with its name; the
    /// kitty protocol stays probe-gated whatever the profile says.
    #[test]
    fn a_multiplexer_reorders_and_marks_the_keys_it_takes() {
        let km = match Keymap::defaults() {
            Ok(k) => k,
            Err(e) => panic!("{e}"),
        };
        let palette = Action::CommandPalette;
        let plain = Labeler::new(&km, false, KeyLabels::Physical);
        assert_eq!(plain.primary_compact(&palette, &[]).as_deref(), Some("^P"));
        let zellij = plain.with_multiplexer(Some(Multiplexer::Zellij));
        // ctrl+shift+p collapses onto ctrl+p, which zellij takes: no
        // deliverable key, so the compact hint hides it and the full label
        // says why.
        assert_eq!(zellij.primary_compact(&palette, &[]), None);
        assert!(!zellij.deliverable(&p("ctrl+p")));
        assert_eq!(zellij.marker(&p("ctrl+p")), "zellij");
        assert_eq!(zellij.marker(&p("ctrl+shift+p")), "kitty");
        // An action with a free alternate shows it first.
        let quit = Action::Quit;
        assert_eq!(
            zellij.primary_full(&quit, &[]).as_deref(),
            Some("Ctrl+Q (zellij)")
        );
        let order = zellij.order(&[p("ctrl+g"), p("f9"), p("alt+g")]);
        assert_eq!(order, [p("f9"), p("alt+g"), p("ctrl+g")]);
        // With the kitty protocol negotiated ctrl+shift+p arrives as itself.
        let kitty = Labeler::new(&km, true, KeyLabels::Physical)
            .with_multiplexer(Some(Multiplexer::Zellij));
        assert_eq!(
            kitty.primary_compact(&palette, &[]).as_deref(),
            Some("^Sh-P")
        );
        // Not negotiated, whatever terminal was chosen: kitty-only chords
        // stay undeliverable (the labeler only knows the probe's answer).
        assert!(!plain.deliverable(&p("ctrl+shift+r")));
    }

    /// Konsole takes `Ctrl+Shift+T` for a new tab even where the keys
    /// themselves arrive: the fallback comes first and the mark says why.
    #[test]
    fn konsoles_own_shortcuts_come_last() {
        let keymap = Keymap::defaults().expect("defaults");
        let l = Labeler::new(&keymap, true, KeyLabels::Physical).with_konsole(true);
        let chords = [p("ctrl+shift+t"), p("alt+shift+t")];
        assert_eq!(l.order(&chords), [p("alt+shift+t"), p("ctrl+shift+t")]);
        assert_eq!(l.marker(&p("ctrl+shift+t")), "konsole");
        assert!(l.deliverable(&p("ctrl+shift+r")));
        // Without the enhanced keys the mark stays `kitty`.
        let legacy = Labeler::new(&keymap, false, KeyLabels::Physical).with_konsole(true);
        assert_eq!(legacy.marker(&p("ctrl+shift+t")), "kitty");
    }
}
