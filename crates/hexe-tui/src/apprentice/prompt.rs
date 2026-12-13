//! The Apprentice prompt line's text field (AP6, `docs/ux/apprentice.md` §6):
//! a small multi-row input that soft-wraps by cells, keeps explicit line
//! breaks (`apprentice.newline`), and is capped at the prompt size the
//! driver sends ([`MAX_PROMPT`] bytes, the visible limit).
//!
//! It holds the user's own text, but that text may be pasted from traffic,
//! so every character is drawn through the escape model
//! ([`crate::ui::escape::escaped_text`]): a control, bidi or zero-width
//! character is a visible escape, never a terminal effect. Layout is
//! per-character so the caret maps to the escaped cells exactly.
//!
//! It is the app's one multi-row field, so it is not the one-line
//! [`crate::line_input::LineInput`]; it has the same editing keys and the
//! same word rule (E8, that module's docs): `Ctrl+Backspace`,
//! `Alt+Backspace`, `Ctrl+W`, `Ctrl+H` delete the word before the caret,
//! `Ctrl+Delete`, `Alt+Delete`, `Alt+D` the word after it, `Ctrl+←/→` move
//! by word, and `Ctrl+A` selects all of the text (typing, a paste,
//! Backspace or Delete then replaces or deletes it; a caret key drops the
//! selection).

use unicode_width::UnicodeWidthStr;

use crate::action::Action;
use crate::keymap::chord::Key;
use crate::keymap::Mods;
use crate::line_input::is_word;

/// The most bytes a prompt holds (what the driver sends, `handoff::MAX_PROMPT`).
pub const MAX_PROMPT: usize = hexe_core::apprentice::handoff::MAX_PROMPT;

/// The prompt line's text, its caret (a byte offset on a char boundary) and
/// whether the last insert was cut at [`MAX_PROMPT`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PromptInput {
    text: String,
    cursor: usize,
    truncated: bool,
    /// All of the text is selected (`Ctrl+A`): the next edit replaces it.
    all: bool,
    /// The most bytes it holds; `None` is [`MAX_PROMPT`] (EG5b: the note
    /// dialog reuses the field with its own cap).
    cap: Option<usize>,
}

/// One drawn row of the prompt: the escaped text and where each source char
/// starts in it (`(byte offset in the text, cell column)`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PromptRow {
    /// What the row shows (escaped).
    pub shown: String,
    /// `(byte offset, column)` of every char on the row.
    pub cols: Vec<(usize, u16)>,
    /// The byte offset just past the row's last char (a caret there sits at
    /// the row's end).
    pub end: usize,
    /// The row's width in cells.
    pub width: u16,
}

impl PromptInput {
    /// A prompt holding `text` (cleaned and capped), caret at the end.
    #[cfg(test)]
    pub fn new(text: &str) -> Self {
        let mut p = Self::default();
        p.insert(text);
        p
    }

    /// An empty field that holds at most `cap` bytes (EG5b: the note
    /// dialog's text reuses this multi-row field).
    pub fn with_cap(cap: usize) -> Self {
        Self {
            cap: Some(cap),
            ..Self::default()
        }
    }

    /// The text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// True when there is nothing but white space to send.
    pub fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }

    /// Its length in bytes (the limit counts bytes, like the driver).
    pub fn len(&self) -> usize {
        self.text.len()
    }

    /// Whether the last insert was cut at [`MAX_PROMPT`].
    pub fn truncated(&self) -> bool {
        self.truncated
    }

    /// The caret (a byte offset).
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Whether all of the text is selected (drawn with the selection
    /// tokens).
    pub fn all_selected(&self) -> bool {
        self.all && !self.text.is_empty()
    }

    /// Selects all of the text (caret at the end).
    pub fn select_all(&mut self) {
        self.cursor = self.text.len();
        self.all = true;
    }

    /// Deletes the selected text; false if nothing was selected.
    fn delete_selection(&mut self) -> bool {
        let had = self.all_selected();
        self.all = false;
        if had {
            self.text.clear();
            self.cursor = 0;
            self.truncated = false;
        }
        had
    }

    /// Replaces the text (caret at the end).
    pub fn set(&mut self, text: &str) {
        self.all = false;
        self.text.clear();
        self.cursor = 0;
        self.truncated = false;
        self.insert(text);
    }

    /// Puts the caret before the first char (EG5b: a note opens at its
    /// top).
    pub fn caret_to_start(&mut self) {
        self.all = false;
        self.cursor = 0;
    }

    /// Takes the text out, leaving the field empty.
    pub fn take(&mut self) -> String {
        self.all = false;
        self.cursor = 0;
        self.truncated = false;
        std::mem::take(&mut self.text)
    }

    /// Inserts `s` at the caret: `\r\n` and `\r` become line breaks, a tab a
    /// space, other control characters are dropped; nothing past
    /// [`MAX_PROMPT`] bytes is kept (and the cut is remembered).
    pub fn insert(&mut self, s: &str) {
        self.delete_selection();
        let s = s.replace("\r\n", "\n").replace('\r', "\n");
        let mut clean = String::new();
        let mut cut = false;
        for c in s.chars() {
            let c = if c == '\t' { ' ' } else { c };
            if c.is_control() && c != '\n' {
                continue;
            }
            if self.text.len() + clean.len() + c.len_utf8() > self.cap.unwrap_or(MAX_PROMPT) {
                cut = true;
                break;
            }
            clean.push(c);
        }
        self.text.insert_str(self.cursor, &clean);
        self.cursor += clean.len();
        self.truncated = cut;
    }

    fn prev(&self, at: usize) -> usize {
        self.text
            .get(..at)
            .and_then(|s| s.char_indices().next_back())
            .map_or(0, |(i, _)| i)
    }

    fn next(&self, at: usize) -> usize {
        self.text
            .get(at..)
            .and_then(|s| s.chars().next())
            .map_or(self.text.len(), |c| at + c.len_utf8())
    }

    fn word_start(&self, from: usize) -> usize {
        let mut i = from;
        while i > 0 && !is_word(self.char_before(i)) {
            i = self.prev(i);
        }
        while i > 0 && is_word(self.char_before(i)) {
            i = self.prev(i);
        }
        i
    }

    fn word_end(&self, from: usize) -> usize {
        let mut i = from;
        while i < self.text.len() && !is_word(self.char_at(i)) {
            i = self.next(i);
        }
        while i < self.text.len() && is_word(self.char_at(i)) {
            i = self.next(i);
        }
        i
    }

    fn char_before(&self, at: usize) -> char {
        self.text
            .get(..at)
            .and_then(|s| s.chars().next_back())
            .unwrap_or(' ')
    }

    fn char_at(&self, at: usize) -> char {
        self.text
            .get(at..)
            .and_then(|s| s.chars().next())
            .unwrap_or(' ')
    }

    fn remove(&mut self, start: usize, end: usize) {
        if start < end && self.text.is_char_boundary(start) && self.text.is_char_boundary(end) {
            self.text.replace_range(start..end, "");
            self.truncated = false;
        }
        self.cursor = start.min(self.text.len());
    }

    /// Feeds one action; true if the text or the caret changed. Plain keys
    /// arrive as [`Action::Key`] (the prompt is a text-entry chain), pastes
    /// as [`Action::Paste`].
    pub fn handle(&mut self, action: &Action) -> bool {
        match action {
            Action::Paste(s) => {
                self.insert(s);
                true
            }
            Action::SelectAll => {
                self.select_all();
                true
            }
            Action::Key(chord) => self.key(chord.mods, chord.key, chord.text()),
            _ => false,
        }
    }

    fn key(&mut self, mods: Mods, key: Key, text: Option<char>) -> bool {
        let ctrl = mods.ctrl && !mods.alt && !mods.super_ && !mods.shift;
        let word_mod = (mods.ctrl || mods.alt) && !mods.super_;
        let alt_d = mods.alt && !mods.ctrl && !mods.shift && !mods.super_;
        // Deleting keys remove a selection; every other key but a typed
        // character (which replaces it in `insert`) drops it.
        let deletes = matches!(key, Key::Backspace | Key::Delete)
            || (ctrl && matches!(key, Key::Char('w' | 'h' | 'k')))
            || (alt_d && key == Key::Char('d'));
        if deletes && self.delete_selection() {
            return true;
        }
        if text.is_none() {
            self.all = false;
        }
        match key {
            Key::Char('a') if ctrl => self.select_all(),
            Key::Char('e') if ctrl => self.cursor = self.text.len(),
            Key::Char('u') if ctrl => {
                self.text.clear();
                self.cursor = 0;
                self.truncated = false;
            }
            Key::Char('k') if ctrl => {
                let len = self.text.len();
                self.remove(self.cursor, len);
            }
            // Ctrl+H is how a terminal without the kitty protocol sends
            // Ctrl+Backspace (byte 0x08).
            Key::Char('w' | 'h') if ctrl => self.delete_word_back(),
            Key::Backspace if word_mod => self.delete_word_back(),
            Key::Delete if word_mod => self.delete_word_forward(),
            Key::Char('d') if alt_d => self.delete_word_forward(),
            Key::Backspace => {
                let p = self.prev(self.cursor);
                self.remove(p, self.cursor);
            }
            Key::Delete => {
                let n = self.next(self.cursor);
                self.remove(self.cursor, n);
            }
            Key::Left if word_mod => self.cursor = self.word_start(self.cursor),
            Key::Right if word_mod => self.cursor = self.word_end(self.cursor),
            Key::Left => self.cursor = self.prev(self.cursor),
            Key::Right => self.cursor = self.next(self.cursor),
            Key::Home => self.cursor = 0,
            Key::End => self.cursor = self.text.len(),
            _ => match text {
                Some(c) => self.insert(c.encode_utf8(&mut [0; 4])),
                None => return false,
            },
        }
        true
    }

    /// Deletes the selection, or else the word before the caret (`Ctrl+W`,
    /// `Alt+Backspace`, `Ctrl+Backspace`).
    pub fn delete_word_back(&mut self) {
        if !self.delete_selection() {
            let start = self.word_start(self.cursor);
            self.remove(start, self.cursor);
        }
    }

    /// Deletes the selection, or else the word after the caret
    /// (`Ctrl+Delete`, `Alt+Delete`, `Alt+D`).
    pub fn delete_word_forward(&mut self) {
        if !self.delete_selection() {
            let end = self.word_end(self.cursor);
            self.remove(self.cursor, end);
        }
    }

    /// The text laid out in rows of `cells` cells: word-wrapped (a word
    /// longer than a row is cut at the cell edge), a line break starts a
    /// row, one cell kept free at a row's end for the caret. Every char is
    /// drawn escaped.
    pub fn rows(&self, cells: u16) -> Vec<PromptRow> {
        // (byte offset, shown, width, is a space)
        type Glyph = (usize, String, u16, bool);
        let limit = cells.max(2) - 1;
        let mut rows = Vec::new();
        let mut start = 0usize;
        for line in self.text.split('\n') {
            let glyphs: Vec<Glyph> = line
                .char_indices()
                .map(|(i, c)| {
                    let shown = crate::ui::escape::escaped_text(c.encode_utf8(&mut [0; 4]));
                    let w = u16::try_from(UnicodeWidthStr::width(shown.as_str())).unwrap_or(1);
                    (start + i, shown, w, c == ' ')
                })
                .collect();
            let line_end = start + line.len();
            let mut groups: Vec<Vec<Glyph>> = Vec::new();
            let mut row: Vec<Glyph> = Vec::new();
            let mut width = 0u16;
            for g in glyphs {
                if width + g.2 > limit && !row.is_empty() {
                    // Break after the row's last space when a word follows it.
                    let cut = row
                        .iter()
                        .rposition(|x| x.3)
                        .filter(|k| k + 1 < row.len())
                        .map_or(row.len(), |k| k + 1);
                    let carry = row.split_off(cut);
                    groups.push(std::mem::replace(&mut row, carry));
                    width = row.iter().map(|x| x.2).sum();
                }
                width += g.2;
                row.push(g);
            }
            groups.push(row);
            let n = groups.len();
            for (k, group) in groups.iter().enumerate() {
                let mut r = PromptRow::default();
                for (b, shown, w, _) in group {
                    r.cols.push((*b, r.width));
                    r.shown.push_str(shown);
                    r.width += w;
                }
                r.end = if k + 1 == n {
                    line_end
                } else {
                    groups
                        .get(k + 1)
                        .and_then(|g| g.first())
                        .map_or(line_end, |g| g.0)
                };
                if group.is_empty() {
                    r.end = line_end;
                }
                rows.push(r);
            }
            start = line_end + 1;
        }
        rows
    }

    /// The caret's `(row, column)` in [`Self::rows`] of `cells`.
    pub fn caret(&self, rows: &[PromptRow]) -> (usize, u16) {
        for (n, r) in rows.iter().enumerate() {
            if let Some((_, col)) = r.cols.iter().find(|(b, _)| *b == self.cursor) {
                return (n, *col);
            }
            let last = n + 1 == rows.len();
            let next_starts_here = rows
                .get(n + 1)
                .and_then(|nr| nr.cols.first())
                .is_some_and(|(b, _)| *b == self.cursor);
            if self.cursor == r.end && (last || !next_starts_here) {
                return (n, r.width);
            }
        }
        (rows.len().saturating_sub(1), 0)
    }

    /// Puts the caret at `(row, column)` of [`Self::rows`] (a click).
    pub fn place(&mut self, rows: &[PromptRow], row: usize, col: u16) {
        self.all = false;
        let Some(r) = rows.get(row) else {
            self.cursor = self.text.len();
            return;
        };
        self.cursor = if col >= r.width {
            r.end
        } else {
            r.cols
                .iter()
                .rev()
                .find(|(_, c)| *c <= col)
                .map_or(r.end, |(b, _)| *b)
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::KeyChord;

    fn key(p: &mut PromptInput, k: Key) {
        p.handle(&Action::Key(KeyChord::new(Mods::NONE, k)));
    }

    #[test]
    fn typing_editing_and_the_cap() {
        let mut p = PromptInput::default();
        for c in "héllo".chars() {
            key(&mut p, Key::Char(c));
        }
        assert_eq!(p.text(), "héllo");
        key(&mut p, Key::Left);
        key(&mut p, Key::Backspace);
        assert_eq!(p.text(), "hélo");
        key(&mut p, Key::Home);
        key(&mut p, Key::Delete);
        assert_eq!(p.text(), "élo");
        p.handle(&Action::Paste("a\r\nb\tc\u{1b}[31m".into()));
        assert_eq!(p.text(), "a\nb c[31mélo");
        p.set(&"x".repeat(MAX_PROMPT + 10));
        assert_eq!(p.len(), MAX_PROMPT);
        assert!(p.truncated());
        p.handle(&Action::Paste("é".into()));
        assert_eq!(
            p.len(),
            MAX_PROMPT,
            "a multi-byte char never splits the cap"
        );
        assert_eq!(p.take().len(), MAX_PROMPT);
        assert!(p.is_blank() && p.cursor() == 0);
    }

    #[test]
    fn words_and_readline_keys() {
        let mut p = PromptInput::new("cook a recipe");
        p.delete_word_back();
        assert_eq!(p.text(), "cook a ");
        p.handle(&Action::Key(KeyChord::new(
            Mods {
                ctrl: true,
                ..Mods::NONE
            },
            Key::Char('u'),
        )));
        assert!(p.text().is_empty());
    }

    /// E8: the prompt has the one-line fields' word keys and select all.
    #[test]
    fn word_deletes_and_select_all() {
        let chord = |ctrl: bool, alt: bool, k: Key| {
            Action::Key(KeyChord::new(
                Mods {
                    ctrl,
                    alt,
                    ..Mods::NONE
                },
                k,
            ))
        };
        // Word before the caret, in every spelling a terminal sends.
        for a in [
            chord(true, false, Key::Backspace),
            chord(false, true, Key::Backspace),
            chord(true, false, Key::Char('w')),
            chord(true, false, Key::Char('h')),
        ] {
            let mut p = PromptInput::new("scan host:a.b");
            assert!(p.handle(&a));
            assert_eq!(p.text(), "scan host:a.", "{a:?}");
        }
        // Word after the caret.
        for a in [
            chord(true, false, Key::Delete),
            chord(false, true, Key::Delete),
            chord(false, true, Key::Char('d')),
        ] {
            let mut p = PromptInput::new("scan host:a.b");
            key(&mut p, Key::Home);
            assert!(p.handle(&a));
            assert_eq!(p.text(), " host:a.b", "{a:?}");
        }
        // Ctrl+A selects everything, line breaks included; typing replaces
        // it, a paste replaces it, Backspace and Delete delete it.
        let ctrl_a = chord(true, false, Key::Char('a'));
        let mut p = PromptInput::new("one\ntwo");
        assert!(!p.all_selected());
        p.handle(&ctrl_a);
        assert!(p.all_selected());
        key(&mut p, Key::Char('x'));
        assert_eq!(p.text(), "x");
        assert!(!p.all_selected());
        p.handle(&ctrl_a);
        p.handle(&Action::Paste("pasted".into()));
        assert_eq!(p.text(), "pasted");
        for k in [Key::Backspace, Key::Delete] {
            let mut p = PromptInput::new("one two");
            p.handle(&Action::SelectAll);
            key(&mut p, k);
            assert_eq!((p.text(), p.cursor()), ("", 0), "{k:?}");
        }
        // A caret key only drops the selection; an empty field has none.
        let mut p = PromptInput::new("one two");
        p.handle(&ctrl_a);
        key(&mut p, Key::Left);
        assert!(!p.all_selected());
        key(&mut p, Key::Backspace);
        assert_eq!(p.text(), "one to");
        let mut p = PromptInput::default();
        p.handle(&ctrl_a);
        assert!(!p.all_selected());
    }

    #[test]
    fn rows_wrap_by_cells_keep_breaks_and_escape() {
        let p = PromptInput::new("abcdef\ngh\u{202e}");
        let rows = p.rows(4);
        let shown: Vec<&str> = rows.iter().map(|r| r.shown.as_str()).collect();
        assert_eq!(shown[0], "abc");
        assert_eq!(shown[1], "def");
        assert!(shown[2].starts_with("gh"), "{shown:?}");
        assert!(
            rows[2].shown.contains("\\u{202e}") || rows.len() > 3,
            "{shown:?}"
        );
        assert!(!rows.iter().any(|r| r.shown.contains('\u{202e}')));
        // Caret at the end.
        let (row, _) = p.caret(&rows);
        assert_eq!(row, rows.len() - 1);
    }

    #[test]
    fn a_click_places_the_caret() {
        let mut p = PromptInput::new("hello world");
        let rows = p.rows(40);
        p.place(&rows, 0, 3);
        assert_eq!(p.cursor(), 3);
        p.place(&rows, 0, 39);
        assert_eq!(p.cursor(), p.len());
        p.place(&rows, 5, 0);
        assert_eq!(p.cursor(), p.len());
        let rows = p.rows(40);
        p.place(&rows, 0, 0);
        assert_eq!(p.caret(&rows), (0, 0));
    }
}
