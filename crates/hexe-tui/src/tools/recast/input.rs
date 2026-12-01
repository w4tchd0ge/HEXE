//! A single-line text input (Recast's target bar and rename dialog) and
//! the target parser behind the target bar.
//!
//! The input lives in a `[text_input]` focus chain, so unmodified typing
//! keys (Enter included) arrive as [`Action::Key`]; Esc arrives as
//! [`Action::Cancel`] and a dialog button release as [`Action::Confirm`].
//!
//! Editing keys (QA-20), readline-style where terminals agree:
//!
//! | Key | Does |
//! |---|---|
//! | `Ctrl+A` | select all (typing or a paste then replaces it) |
//! | `Ctrl+U` | clear the line |
//! | `Ctrl+K` | delete to the end |
//! | `Ctrl+W`, `Alt+Backspace`, `Ctrl+Backspace` | delete the word before the caret (Ctrl+W reaches the input as the close-tab action; the host maps it, see [`LineInput::delete_word_back`]) |
//! | `Ctrl+←` / `Ctrl+→` | move by word |
//! | `Shift+←/→/Home/End` | extend the selection |

use hexe_core::net::{parse_authority, Scheme, Target};
use unicode_width::UnicodeWidthChar;

use crate::action::Action;
use crate::keymap::chord::Key;
use crate::keymap::Mods;

/// Longest text an input keeps (pastes can be huge).
pub const MAX_INPUT_CHARS: usize = 2048;

/// What feeding an input an action did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputOutcome {
    /// Enter (or a confirming button): use the text.
    Commit,
    /// Esc (or a cancelling button): throw the text away.
    Cancel,
    /// The text, the caret or the selection changed.
    Edited,
    /// Not an input action.
    Ignored,
}

/// What an input shows in a given number of cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputView {
    /// The visible part of the text.
    pub shown: String,
    /// Caret column within it.
    pub caret: u16,
    /// Selected chars of `shown` (`start..end`, char indices), if any.
    pub selected: Option<(usize, usize)>,
}

/// A one-line editable text with a caret (a char index) and an optional
/// selection between `anchor` and the caret.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineInput {
    text: String,
    cursor: usize,
    anchor: Option<usize>,
    /// The last [`Self::insert`] dropped characters because the text was at
    /// [`MAX_INPUT_CHARS`] (QA-371: a paste bigger than the cap is cut).
    /// Cleared the moment the text shrinks, so it only ever reports the
    /// current content.
    truncated: bool,
}

impl LineInput {
    /// An input holding `text` (cut to [`MAX_INPUT_CHARS`], line breaks and
    /// control characters dropped), caret at the end.
    pub fn new(text: &str) -> Self {
        let mut input = Self::default();
        input.insert(text);
        input
    }

    /// Like [`Self::new`], with all of the text selected, so typing
    /// replaces it (the rename dialog, an existing target).
    pub fn selected(text: &str) -> Self {
        let mut input = Self::new(text);
        input.select_all();
        input
    }

    /// The text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// An empty input for a secret (S6): its buffer is reserved for the
    /// longest text up front, so editing never reallocates (which would
    /// leave unwiped copies behind); [`Self::wipe`] zeroes it.
    pub fn secret() -> Self {
        Self {
            text: String::with_capacity(MAX_INPUT_CHARS * 4),
            cursor: 0,
            anchor: None,
            truncated: false,
        }
    }

    /// Zeroes and empties the text (a secret field closing).
    pub fn wipe(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.text);
        self.cursor = 0;
        self.anchor = None;
        self.truncated = false;
    }

    /// Caret position in chars (EG5b: the tags dialog draws the caret by
    /// the escaped width).
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// The selection as a char range, if any (never empty).
    pub fn selection(&self) -> Option<(usize, usize)> {
        let a = self.anchor?;
        let (s, e) = (a.min(self.cursor), a.max(self.cursor));
        (s < e).then_some((s, e))
    }

    /// Selects the whole text (caret at the end).
    pub fn select_all(&mut self) {
        self.cursor = self.len_chars();
        self.anchor = Some(0);
    }

    fn byte_at(&self, chars: usize) -> usize {
        self.text
            .char_indices()
            .nth(chars)
            .map_or(self.text.len(), |(i, _)| i)
    }

    fn len_chars(&self) -> usize {
        self.text.chars().count()
    }

    /// Whether the last paste or type was cut at [`MAX_INPUT_CHARS`]
    /// (QA-371).
    pub fn truncated(&self) -> bool {
        self.truncated
    }

    /// Removes chars `start..end` and puts the caret there.
    fn remove(&mut self, start: usize, end: usize) {
        let (a, b) = (self.byte_at(start), self.byte_at(end));
        self.text.replace_range(a..b, "");
        self.cursor = start;
        self.anchor = None;
        // The text shrank: whatever was cut no longer describes it.
        self.truncated = false;
    }

    /// Deletes the selection; false if there was none.
    fn delete_selection(&mut self) -> bool {
        match self.selection() {
            Some((s, e)) => {
                self.remove(s, e);
                true
            }
            None => {
                self.anchor = None;
                false
            }
        }
    }

    /// Inserts `s` at the caret, replacing the selection: control
    /// characters (line breaks included) are dropped, and nothing past
    /// [`MAX_INPUT_CHARS`] is kept.
    pub fn insert(&mut self, s: &str) {
        self.delete_selection();
        let room = MAX_INPUT_CHARS.saturating_sub(self.len_chars());
        let mut kept = 0usize;
        let mut clean = String::new();
        let mut cut = false;
        for c in s.chars().filter(|c| !c.is_control()) {
            if kept == room {
                // At least one printable character did not fit (QA-371).
                cut = true;
                break;
            }
            clean.push(c);
            kept += 1;
        }
        let at = self.byte_at(self.cursor);
        self.text.insert_str(at, &clean);
        self.cursor += kept;
        self.truncated = cut;
    }

    /// The char index where the word before `from` starts (skipping
    /// separators first, as readline does).
    fn word_start(&self, from: usize) -> usize {
        let chars: Vec<char> = self.text.chars().take(from).collect();
        let mut i = chars.len();
        while i > 0 && chars.get(i - 1).is_some_and(|c| !is_word(*c)) {
            i -= 1;
        }
        while i > 0 && chars.get(i - 1).is_some_and(|c| is_word(*c)) {
            i -= 1;
        }
        i
    }

    /// The char index where the word after `from` ends.
    fn word_end(&self, from: usize) -> usize {
        let len = self.len_chars();
        let mut chars = self.text.chars().skip(from).peekable();
        let mut i = from;
        while chars.peek().is_some_and(|c| !is_word(*c)) {
            chars.next();
            i += 1;
        }
        while chars.peek().is_some_and(|c| is_word(*c)) {
            chars.next();
            i += 1;
        }
        i.min(len)
    }

    /// Deletes the selection, or else the word before the caret (Ctrl+W,
    /// Alt+Backspace). Hosts map their close-tab action here while the
    /// input has focus, because Ctrl+W is bound to it.
    pub fn delete_word_back(&mut self) {
        if !self.delete_selection() {
            let start = self.word_start(self.cursor);
            self.remove(start, self.cursor);
        }
    }

    /// Moves the caret to `to`, extending the selection when `extend`.
    fn move_to(&mut self, to: usize, extend: bool) {
        if extend {
            self.anchor.get_or_insert(self.cursor);
        } else {
            self.anchor = None;
        }
        self.cursor = to.min(self.len_chars());
    }

    /// Handles one action.
    pub fn handle(&mut self, action: &Action) -> InputOutcome {
        match action {
            Action::Confirm => InputOutcome::Commit,
            Action::Cancel => InputOutcome::Cancel,
            Action::SelectAll => {
                self.select_all();
                InputOutcome::Edited
            }
            Action::Paste(s) => {
                self.insert(s);
                InputOutcome::Edited
            }
            Action::Key(chord) => self.key(chord.mods, chord.key, chord.text()),
            _ => InputOutcome::Ignored,
        }
    }

    fn key(&mut self, mods: Mods, key: Key, text: Option<char>) -> InputOutcome {
        let plain = mods == Mods::NONE;
        let ctrl = mods.ctrl && !mods.alt && !mods.super_;
        let shift_only = mods.shift && !mods.ctrl && !mods.alt && !mods.super_;
        let word_mod = (mods.ctrl || mods.alt) && !mods.super_;
        match key {
            Key::Enter if plain => return InputOutcome::Commit,
            Key::Esc => return InputOutcome::Cancel,
            Key::Char('a') if ctrl && !mods.shift => self.select_all(),
            Key::Char('u') if ctrl && !mods.shift => {
                self.text.clear();
                self.cursor = 0;
                self.anchor = None;
                self.truncated = false;
            }
            Key::Char('k') if ctrl && !mods.shift => {
                if !self.delete_selection() {
                    let len = self.len_chars();
                    self.remove(self.cursor, len);
                }
            }
            Key::Char('w') if ctrl && !mods.shift => self.delete_word_back(),
            Key::Backspace if word_mod => self.delete_word_back(),
            Key::Backspace => {
                if !self.delete_selection() && self.cursor > 0 {
                    self.remove(self.cursor - 1, self.cursor);
                }
            }
            Key::Delete => {
                if !self.delete_selection() && self.cursor < self.len_chars() {
                    self.remove(self.cursor, self.cursor + 1);
                }
            }
            Key::Left if word_mod && !mods.shift => {
                self.move_to(self.word_start(self.cursor), false)
            }
            Key::Right if word_mod && !mods.shift => {
                self.move_to(self.word_end(self.cursor), false)
            }
            Key::Left => match self.selection() {
                Some((s, _)) if !shift_only => self.move_to(s, false),
                _ => self.move_to(self.cursor.saturating_sub(1), shift_only),
            },
            Key::Right => match self.selection() {
                Some((_, e)) if !shift_only => self.move_to(e, false),
                _ => self.move_to(self.cursor + 1, shift_only),
            },
            Key::Home => self.move_to(0, shift_only),
            Key::End => self.move_to(self.len_chars(), shift_only),
            _ => match text {
                Some(c) => self.insert(c.encode_utf8(&mut [0; 4])),
                None => return InputOutcome::Ignored,
            },
        }
        InputOutcome::Edited
    }

    /// The part of the text shown in `cells` columns (scrolled so the caret
    /// is visible) and the caret's column within it.
    #[cfg(test)]
    pub fn visible(&self, cells: u16) -> (String, u16) {
        let v = self.view(cells);
        (v.shown, v.caret)
    }

    /// What `cells` columns show: the window scrolled so the caret is
    /// visible (one cell kept for a caret after the last char), the caret
    /// column, and the selected part of the window. Linear in the text.
    pub fn view(&self, cells: u16) -> InputView {
        let widths: Vec<usize> = self.text.chars().map(|c| c.width().unwrap_or(0)).collect();
        let cursor = self.cursor.min(widths.len());
        let room = usize::from(cells.saturating_sub(1));
        // Leftmost start whose span up to the caret fits.
        let mut start = cursor;
        let mut before: usize = 0;
        while start > 0 {
            let w = widths.get(start - 1).copied().unwrap_or(0);
            if before + w > room {
                break;
            }
            before += w;
            start -= 1;
        }
        let mut shown = String::new();
        let mut used = 0usize;
        let mut end = start;
        for (c, w) in self.text.chars().skip(start).zip(widths.iter().skip(start)) {
            if used + w > usize::from(cells) {
                break;
            }
            used += w;
            shown.push(c);
            end += 1;
        }
        let selected = self.selection().and_then(|(s, e)| {
            let (s, e) = (s.max(start), e.min(end));
            (s < e).then(|| (s - start, e - start))
        });
        InputView {
            shown,
            caret: u16::try_from(before.min(usize::from(cells))).unwrap_or(cells),
            selected,
        }
    }
}

/// Word characters for Ctrl+W and Ctrl+←/→: letters, digits, `_`, `-`;
/// so `https://a.test:8443` stops at `://`, `.` and `:`.
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

/// Parses what the user typed into the target bar: `https://host[:port]`,
/// `http://host[:port]`, or a bare `host[:port]`: HTTPS without a port or
/// on a port ending in 443 (443, 6443, 8443, 9443, …), HTTP on any other
/// port (a local dev server, as smart paste
/// guesses, QA-19). A path or query after the authority is ignored. IPv6
/// literals are bracketed (`https://[::1]:8443`).
pub fn parse_target(input: &str) -> Result<Target, String> {
    let s = input.trim();
    if s.is_empty() {
        return Err("Enter a target like https://example.com".to_owned());
    }
    let (scheme, rest) = match s.split_once("://") {
        Some((scheme, rest)) => match Scheme::from_bytes(scheme.as_bytes()) {
            Some(sc) => (Some(sc), rest),
            None => return Err("Targets are http:// or https://".to_owned()),
        },
        None => (None, s),
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = rest.get(..end).unwrap_or(rest);
    let default_port = scheme.unwrap_or(Scheme::Https).default_port();
    let Some((host, port)) = parse_authority(authority.as_bytes(), default_port) else {
        return Err(format!("Not a host and port: {authority}"));
    };
    if port == 0 {
        return Err("Port 0 is not a valid target".to_owned());
    }
    let scheme = scheme.unwrap_or(if hexe_core::recast::tls_like_port(port) {
        Scheme::Https
    } else {
        Scheme::Http
    });
    Ok(Target::new(scheme, host, port))
}

/// The target as the target bar shows it: always with the port, so what is
/// shown is exactly where the request goes.
pub fn target_label(target: &Target) -> String {
    let host = if target.host.contains(':') {
        format!("[{}]", target.host)
    } else {
        target.host.clone()
    };
    format!("{}://{host}:{}", target.scheme.as_str(), target.port)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::KeyChord;

    fn key(k: Key) -> Action {
        Action::Key(KeyChord::new(Mods::NONE, k))
    }

    fn with(mods: Mods, k: Key) -> Action {
        Action::Key(KeyChord::new(mods, k))
    }

    const CTRL: Mods = Mods {
        ctrl: true,
        ..Mods::NONE
    };
    const ALT: Mods = Mods {
        alt: true,
        ..Mods::NONE
    };
    const SHIFT: Mods = Mods {
        shift: true,
        ..Mods::NONE
    };

    #[test]
    fn typing_editing_and_commit() {
        let mut i = LineInput::new("ab");
        assert_eq!(i.cursor(), 2);
        assert_eq!(i.handle(&key(Key::Char('c'))), InputOutcome::Edited);
        assert_eq!(i.handle(&key(Key::Left)), InputOutcome::Edited);
        assert_eq!(i.handle(&key(Key::Backspace)), InputOutcome::Edited);
        assert_eq!(i.text(), "ac");
        i.handle(&key(Key::Home));
        i.handle(&key(Key::Delete));
        assert_eq!(i.text(), "c");
        i.handle(&key(Key::End));
        i.handle(&Action::Paste("é\r\nx\u{7}".into()));
        assert_eq!(i.text(), "céx", "control characters are dropped");
        assert_eq!(i.handle(&key(Key::Enter)), InputOutcome::Commit);
        assert_eq!(i.handle(&Action::Confirm), InputOutcome::Commit);
        assert_eq!(i.handle(&Action::Cancel), InputOutcome::Cancel);
        assert_eq!(i.handle(&Action::CastRequest), InputOutcome::Ignored);
        // Backspace at the start and delete at the end do nothing.
        let mut e = LineInput::new("");
        assert_eq!(e.handle(&key(Key::Backspace)), InputOutcome::Edited);
        assert_eq!(e.handle(&key(Key::Delete)), InputOutcome::Edited);
        assert_eq!(e.text(), "");
    }

    /// QA-371: a paste bigger than the cap is cut and flagged; the flag
    /// clears once the text shrinks or is cleared.
    #[test]
    fn an_overlong_paste_is_flagged_as_truncated() {
        let mut i = LineInput::new("");
        assert!(!i.truncated());
        i.handle(&Action::Paste("a".repeat(MAX_INPUT_CHARS + 50)));
        assert_eq!(i.text().chars().count(), MAX_INPUT_CHARS);
        assert!(i.truncated(), "cut at the cap");
        // Exactly the cap is not a truncation.
        let mut j = LineInput::new("");
        j.handle(&Action::Paste("b".repeat(MAX_INPUT_CHARS)));
        assert!(!j.truncated());
        // Shrinking clears the flag.
        i.handle(&key(Key::Backspace));
        assert!(!i.truncated());
        i.handle(&Action::Paste("c".repeat(MAX_INPUT_CHARS)));
        assert!(i.truncated(), "the one char that did not fit");
        i.handle(&with(CTRL, Key::Char('u')));
        assert!(!i.truncated());
    }

    /// QA-20: Ctrl+U clears, Ctrl+A selects all, typing and paste replace
    /// the selection, and Backspace deletes it.
    #[test]
    fn readline_keys_and_selection() {
        let mut i = LineInput::new("GET /echo");
        i.handle(&with(CTRL, Key::Char('u')));
        assert_eq!((i.text(), i.cursor()), ("", 0));

        let mut i = LineInput::new("GET /echo");
        i.handle(&with(CTRL, Key::Char('a')));
        assert_eq!(i.selection(), Some((0, 9)));
        for c in "My tab".chars() {
            i.handle(&key(Key::Char(c)));
        }
        assert_eq!(i.text(), "My tab", "typing replaced the selection");

        let mut i = LineInput::selected("old");
        i.handle(&Action::Paste("new".into()));
        assert_eq!(i.text(), "new");
        let mut i = LineInput::selected("old");
        i.handle(&key(Key::Backspace));
        assert_eq!(i.text(), "");
        let mut i = LineInput::selected("old");
        i.handle(&Action::SelectAll);
        i.handle(&key(Key::Left));
        assert_eq!((i.selection(), i.cursor()), (None, 0), "Left collapses");
        i.handle(&with(SHIFT, Key::End));
        assert_eq!(i.selection(), Some((0, 3)));
        i.handle(&key(Key::Right));
        assert_eq!((i.selection(), i.cursor()), (None, 3));
        i.handle(&with(SHIFT, Key::Left));
        i.handle(&with(SHIFT, Key::Left));
        assert_eq!(i.selection(), Some((1, 3)));
        i.handle(&key(Key::Delete));
        assert_eq!(i.text(), "o");

        // Ctrl+K deletes to the end.
        let mut i = LineInput::new("https://a.test:8443");
        i.handle(&key(Key::Home));
        for _ in 0..8 {
            i.handle(&key(Key::Right));
        }
        i.handle(&with(CTRL, Key::Char('k')));
        assert_eq!(i.text(), "https://");
    }

    #[test]
    fn word_keys() {
        let mut i = LineInput::new("https://a.test:8443");
        i.handle(&with(CTRL, Key::Char('w')));
        assert_eq!(i.text(), "https://a.test:");
        i.handle(&with(ALT, Key::Backspace));
        assert_eq!(i.text(), "https://a.", "separators are skipped first");
        i.delete_word_back();
        assert_eq!(i.text(), "https://");
        i.delete_word_back();
        assert_eq!(i.text(), "");
        i.delete_word_back();
        assert_eq!(i.text(), "");

        let mut i = LineInput::new("ab cd ef");
        i.handle(&with(CTRL, Key::Left));
        assert_eq!(i.cursor(), 6);
        i.handle(&with(CTRL, Key::Left));
        assert_eq!(i.cursor(), 3);
        i.handle(&with(CTRL, Key::Right));
        assert_eq!(i.cursor(), 5);
        i.handle(&with(CTRL, Key::Right));
        assert_eq!(i.cursor(), 8);
        // With a selection, Ctrl+W deletes just the selection.
        let mut i = LineInput::selected("ab cd");
        i.delete_word_back();
        assert_eq!(i.text(), "");
    }

    #[test]
    fn input_is_capped() {
        let mut i = LineInput::new(&"x".repeat(MAX_INPUT_CHARS + 10));
        assert_eq!(i.text().chars().count(), MAX_INPUT_CHARS);
        i.handle(&key(Key::Char('y')));
        assert_eq!(i.text().chars().count(), MAX_INPUT_CHARS);
    }

    #[test]
    fn visible_window_follows_the_caret() {
        let i = LineInput::new("abcdefghij");
        let (shown, x) = i.visible(5);
        assert_eq!((shown.as_str(), x), ("ghij", 4));
        let mut i = i;
        i.handle(&key(Key::Home));
        let (shown, x) = i.visible(5);
        assert_eq!((shown.as_str(), x), ("abcde", 0));
        assert_eq!(LineInput::new("").visible(0), (String::new(), 0));
        // Wide characters scroll by cells.
        let i = LineInput::new("日本語テキスト");
        let (shown, x) = i.visible(7);
        assert_eq!((shown.as_str(), x), ("キスト", 6));
        // The selection is reported within the window.
        let i = LineInput::selected("abcdefghij");
        assert_eq!(i.view(5).selected, Some((0, 4)));
        assert_eq!(LineInput::new("abc").view(10).selected, None);
    }

    #[test]
    fn targets_parse_with_and_without_scheme() {
        let t = |s: &str| parse_target(s).map(|t| target_label(&t));
        assert_eq!(
            t("https://example.com").as_deref(),
            Ok("https://example.com:443")
        );
        assert_eq!(
            t("http://a.test:8000/x?y").as_deref(),
            Ok("http://a.test:8000")
        );
        assert_eq!(t(" HTTP://A.test ").as_deref(), Ok("http://A.test:80"));
        assert_eq!(t("a.test:80").as_deref(), Ok("http://a.test:80"));
        assert_eq!(t("a.test").as_deref(), Ok("https://a.test:443"));
        // QA-19: an odd port without a scheme is plain HTTP.
        assert_eq!(t("127.0.0.1:8080").as_deref(), Ok("http://127.0.0.1:8080"));
        assert_eq!(t("a.test:8443").as_deref(), Ok("https://a.test:8443"));
        // QA review: TLS-by-convention ports are never downgraded.
        assert_eq!(t("k8s.test:6443").as_deref(), Ok("https://k8s.test:6443"));
        assert_eq!(t("a.test:9443").as_deref(), Ok("https://a.test:9443"));
        assert_eq!(t("a.test:3000").as_deref(), Ok("http://a.test:3000"));
        assert_eq!(t("https://[::1]:8443").as_deref(), Ok("https://[::1]:8443"));
        for bad in [
            "",
            "ftp://x",
            "https://",
            "https://a b",
            "a.test:99999",
            "a.test:0",
        ] {
            assert!(parse_target(bad).is_err(), "{bad}");
        }
    }

    fn arb_action() -> impl proptest::strategy::Strategy<Value = Action> {
        use proptest::prelude::*;
        let keys = prop_oneof![
            Just(Key::Left),
            Just(Key::Right),
            Just(Key::Home),
            Just(Key::End),
            Just(Key::Backspace),
            Just(Key::Delete),
            Just(Key::Char('a')),
            Just(Key::Char('k')),
            Just(Key::Char('u')),
            Just(Key::Char('w')),
            Just(Key::Char('é')),
            Just(Key::Char('日')),
            Just(Key::Char(':')),
        ];
        let mods =
            (any::<bool>(), any::<bool>(), any::<bool>()).prop_map(|(ctrl, alt, shift)| Mods {
                ctrl,
                alt,
                shift,
                ..Mods::NONE
            });
        prop_oneof![
            (mods, keys).prop_map(|(m, k)| Action::Key(KeyChord::new(m, k))),
            "[a-z日\u{301}\u{200d}\u{1f468}\r\n\t:/ ]{0,6}".prop_map(Action::Paste),
            Just(Action::SelectAll),
        ]
    }

    proptest::proptest! {
        /// QA D1: any sequence of edits on hostile text keeps the caret and
        /// the selection on char boundaries inside the text, never panics,
        /// never keeps control characters, and the view fits its cells.
        #[test]
        fn line_input_survives_any_edit_sequence(
            start in "[a-z日\u{301}\u{200b}\u{1f468}:/. ]{0,12}",
            actions in proptest::collection::vec(arb_action(), 0..40),
            cells in 0u16..12,
        ) {
            use proptest::prelude::*;
            let mut i = LineInput::new(&start);
            for a in &actions {
                i.handle(a);
                let len = i.text().chars().count();
                prop_assert!(i.cursor() <= len);
                if let Some((s, e)) = i.selection() {
                    prop_assert!(s < e && e <= len);
                }
                prop_assert!(!i.text().chars().any(char::is_control));
                prop_assert!(len <= MAX_INPUT_CHARS);
                let v = i.view(cells);
                prop_assert!(crate::ui::width(&v.shown) <= cells, "{:?} in {}", v.shown, cells);
                prop_assert!(v.caret <= cells);
                if let Some((s, e)) = v.selected {
                    prop_assert!(s < e && e <= v.shown.chars().count());
                }
            }
        }
    }
}
