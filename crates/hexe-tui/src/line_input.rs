//! The one single-line text input every field in the app uses (E8): the
//! filter fields, dialog fields, the palette and help queries, the project
//! picker's name, Canary and Oracle's small prompts, the secret fields.
//!
//! A field usually lives in a `[text_input]` focus chain, so unmodified
//! typing keys (Enter included) arrive as [`Action::Key`]; Esc arrives as
//! [`Action::Cancel`] and a dialog button release as [`Action::Confirm`].
//! Chords with Ctrl or Alt reach the field only when nothing in the chain
//! binds them (they are editing keys inside the field, like the arrows;
//! none of them is a keymap action).
//!
//! Editing keys, the same in every field:
//!
//! | Key | Does |
//! |---|---|
//! | `Ctrl+A` | select all (typing, a paste, Backspace or Delete then replaces or deletes it) |
//! | `Ctrl+E` | caret to the end |
//! | `Ctrl+U` | clear the line |
//! | `Ctrl+K` | delete to the end |
//! | `Ctrl+Backspace`, `Alt+Backspace`, `Ctrl+W`, `Ctrl+H` | delete the word before the caret |
//! | `Ctrl+Delete`, `Alt+Delete`, `Alt+D` | delete the word after the caret |
//! | `Ctrl+←` / `Ctrl+→` (or `Alt+`) | move by word |
//! | `Shift+←/→/Home/End` | extend the selection |
//! | `Ctrl+Z` / `Ctrl+Y`, `Ctrl+Shift+Z` | undo / redo (a typed word is one step; a secret keeps no history) |
//!
//! **Word rule.** A word is a run of letters, digits, `_` and `-`; every
//! other character (space, `:`, `,`, `.`, `/`, …) is a separator. Deleting
//! the word before the caret removes the separators directly before the
//! caret and then the word before them; deleting the word after it removes
//! the separators directly after the caret and then the word after them. So
//! in `status:404,500 host:a.b` word deletes from the end leave
//! `status:404,500 host:a.`, `status:404,500 host:`, `status:404,500 `,
//! `status:404,`, `status:`, and nothing.
//!
//! **Terminals.** With the kitty keyboard protocol every chord above
//! arrives as itself. Without it, Ctrl+Backspace arrives as byte `0x08`
//! (read as `Ctrl+H`, which is why Ctrl+H deletes a word) or as `0x7f`,
//! which is plain Backspace and cannot be told apart: there it deletes one
//! character and `Alt+Backspace` or `Ctrl+W` delete the word. Ctrl+Delete
//! arrives as `CSI 3;5~` on every terminal that sends it at all. Where a
//! host's keymap binds a chord (Ctrl+W closes a tab in Recast and Ritual)
//! the host maps that action to [`LineInput::delete_word_back`] while its
//! field has focus.

use hexe_core::http::display::is_hidden_char;
use ratatui::layout::{Position, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use unicode_width::UnicodeWidthChar;

use crate::action::Action;
use crate::keymap::chord::Key;
use crate::keymap::{KeyChord, Mods};
use crate::theme::Theme;

/// Longest text an input keeps (pastes can be huge).
pub const MAX_INPUT_CHARS: usize = 2048;

/// Longest text a filter field keeps.
pub const FILTER_INPUT_CHARS: usize = 1024;

/// Drawn where a pasted text had a line break, a tab and another control
/// character ([`marked`]).
pub const MARKS: [char; 3] = ['⏎', '⇥', '✗'];

/// `text` with a mark ([`MARKS`]) for every character a one-line field
/// cannot hold, and how many lines it had; `None` when it holds them all.
/// Line breaks at the end are not counted: a copied line often has one.
/// A field drops control characters, so without this a paste of two lines
/// into a field that is run would run something else (QA-2442).
pub fn marked(text: &str) -> Option<(String, usize)> {
    let text = text.trim_end_matches(['\r', '\n']);
    if !text.chars().any(char::is_control) {
        return None;
    }
    let text = text.replace("\r\n", "\n");
    let mut lines = 1;
    let out = text
        .chars()
        .map(|c| match c {
            '\n' | '\r' => {
                lines += 1;
                MARKS[0]
            }
            '\t' => MARKS[1],
            c if c.is_control() => MARKS[2],
            c => c,
        })
        .collect();
    Some((out, lines))
}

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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineInput {
    text: String,
    cursor: usize,
    anchor: Option<usize>,
    /// The most chars it keeps ([`MAX_INPUT_CHARS`] unless the field asked
    /// for less).
    cap: usize,
    /// The last [`Self::insert`] dropped characters because the text was at
    /// [`MAX_INPUT_CHARS`] (QA-371: a paste bigger than the cap is cut).
    /// Cleared the moment the text shrinks, so it only ever reports the
    /// current content.
    truncated: bool,
    /// A secret ([`Self::secret`]).
    secret: bool,
    /// What the text was (never of a secret).
    undo: Undo,
}

/// Most undo steps a field keeps.
const UNDO_STEPS: usize = 100;

/// A field's text, caret and selection anchor at one moment.
type Was = (String, usize, Option<usize>);

/// The undo history of a field. Two fields that hold the same are equal
/// whatever was typed on the way.
#[derive(Debug, Clone, Default)]
struct Undo {
    past: Vec<Was>,
    future: Vec<Was>,
    /// The last step was typing that ended here: the next character of the
    /// word joins it.
    typing: Option<usize>,
    /// Inside a step (the parts of one edit are one step), or a secret,
    /// which keeps none.
    held: bool,
}

impl PartialEq for Undo {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Undo {}

impl Default for LineInput {
    fn default() -> Self {
        Self::capped(MAX_INPUT_CHARS)
    }
}

impl LineInput {
    /// An empty input that keeps at most `cap` chars (never more than
    /// [`MAX_INPUT_CHARS`]).
    pub fn capped(cap: usize) -> Self {
        Self {
            text: String::new(),
            cursor: 0,
            anchor: None,
            cap: cap.min(MAX_INPUT_CHARS),
            truncated: false,
            secret: false,
            undo: Undo::default(),
        }
    }

    /// Lowers the cap to `cap` chars for what is inserted from now on (a
    /// field built by `Default` or `From` that has its own, smaller cap).
    pub fn limit(&mut self, cap: usize) {
        self.cap = cap.min(MAX_INPUT_CHARS);
    }

    /// A filter field holding `text` (cut to [`FILTER_INPUT_CHARS`]), caret
    /// at the end.
    pub fn with_text(text: &str) -> Self {
        let mut input = Self::capped(FILTER_INPUT_CHARS);
        input.insert(text);
        input.undo = Undo::default();
        input
    }

    /// An input holding `text` (cut to [`MAX_INPUT_CHARS`], line breaks and
    /// control characters dropped), caret at the end.
    pub fn new(text: &str) -> Self {
        let mut input = Self::default();
        input.insert(text);
        input.undo = Undo::default();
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
            cap: MAX_INPUT_CHARS,
            truncated: false,
            secret: true,
            undo: Undo {
                held: true,
                ..Undo::default()
            },
        }
    }

    /// True for a field built by [`Self::secret`]: drawn masked wherever it
    /// is, and without an undo history.
    pub fn is_secret(&self) -> bool {
        self.secret
    }

    /// Runs one edit as one undo step (`typed`: a character of a word
    /// joins the step that typed the ones before it).
    fn step<T>(&mut self, typed: bool, edit: impl FnOnce(&mut Self) -> T) -> T {
        if self.undo.held {
            return edit(self);
        }
        let was = (self.text.clone(), self.cursor, self.anchor);
        self.undo.held = true;
        let out = edit(self);
        self.undo.held = false;
        if self.text != was.0 {
            let joins = typed && self.undo.typing == Some(was.1) && self.undo.future.is_empty();
            if !joins {
                self.undo.past.push(was);
                if self.undo.past.len() > UNDO_STEPS {
                    self.undo.past.remove(0);
                }
            }
            self.undo.future.clear();
            self.undo.typing = typed.then_some(self.cursor);
        }
        out
    }

    /// Goes back one undo step (`back`), or forward again; false when
    /// there is none.
    pub fn travel(&mut self, back: bool) -> bool {
        let now = (self.text.clone(), self.cursor, self.anchor);
        let (from, to) = if back {
            (&mut self.undo.past, &mut self.undo.future)
        } else {
            (&mut self.undo.future, &mut self.undo.past)
        };
        let Some((text, cursor, anchor)) = from.pop() else {
            return false;
        };
        to.push(now);
        self.text = text;
        self.cursor = cursor;
        self.anchor = anchor;
        self.truncated = false;
        self.undo.typing = None;
        true
    }

    /// Takes `other`'s text and caret; a secret's straight into its own
    /// reserved buffer, so no unwiped copy is left (the enlarged editor).
    pub fn take_text(&mut self, other: &LineInput) {
        if self.secret {
            self.wipe();
            self.text.push_str(&other.text);
        } else {
            self.step(false, |i| i.text.clone_from(&other.text));
        }
        self.truncated = other.truncated;
        self.move_to(other.cursor, false);
    }

    /// Zeroes and empties the text (a secret field closing).
    pub fn wipe(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.text);
        let undo = &mut self.undo;
        for (text, _, _) in undo.past.iter_mut().chain(&mut undo.future) {
            zeroize::Zeroize::zeroize(text);
        }
        undo.past.clear();
        undo.future.clear();
        self.cursor = 0;
        self.anchor = None;
        self.truncated = false;
    }

    /// Caret position in chars (EG5b: the tags dialog draws the caret by
    /// the escaped width).
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Caret position in chars (the name the filter fields use).
    pub fn caret(&self) -> usize {
        self.cursor
    }

    /// Moves the caret to char `at` (clamped to the text), dropping the
    /// selection (the filter's field-name completion, E9).
    pub fn set_caret(&mut self, at: usize) {
        self.move_to(at, false);
    }

    /// Selects chars `from..to` (the caret at `to`; the enlarged editor's
    /// mouse).
    pub fn select(&mut self, from: usize, to: usize) {
        self.move_to(from, false);
        self.move_to(to, true);
    }

    /// The word around char `at` (the double click of the enlarged
    /// editor), or the one character there when it is a separator.
    pub fn word_at(&self, at: usize) -> (usize, usize) {
        let chars: Vec<char> = self.text.chars().collect();
        let at = at.min(chars.len().saturating_sub(1));
        let word = |i: usize| chars.get(i).is_some_and(|c| is_word(*c));
        if !word(at) {
            return (at, (at + 1).min(chars.len()));
        }
        let start = (0..at).rev().take_while(|i| word(*i)).last().unwrap_or(at);
        let end = (at..chars.len())
            .take_while(|i| word(*i))
            .last()
            .map_or(at, |i| i + 1);
        (start, end)
    }

    /// Inserts `s` at the caret, replacing the selection (see
    /// [`Self::insert`]).
    pub fn insert_str(&mut self, s: &str) {
        self.insert(s);
    }

    /// Empties the field.
    pub fn clear(&mut self) {
        self.step(false, |i| {
            i.text.clear();
            i.cursor = 0;
            i.anchor = None;
            i.truncated = false;
        });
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
        self.step(false, |i| i.cut(start, end));
    }

    fn cut(&mut self, start: usize, end: usize) {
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
    /// the field's cap ([`MAX_INPUT_CHARS`] at most) is kept.
    pub fn insert(&mut self, s: &str) {
        let mut chars = s.chars();
        let typed = matches!((chars.next(), chars.next()), (Some(c), None) if is_word(c));
        self.step(typed, |i| i.put(s));
    }

    fn put(&mut self, s: &str) {
        self.delete_selection();
        let room = self.cap.saturating_sub(self.len_chars());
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

    /// Deletes the selection, or else the word after the caret
    /// (Ctrl+Delete, Alt+Delete, Alt+D).
    pub fn delete_word_forward(&mut self) {
        if !self.delete_selection() {
            let end = self.word_end(self.cursor);
            self.remove(self.cursor, end);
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
            Action::Key(chord) => self.edit_key(chord.mods, chord.key, chord.text()),
            _ => InputOutcome::Ignored,
        }
    }

    /// Applies an editing key (the filter fields' entry point; Enter and
    /// Esc are the host's). `Some(true)` if the text changed, `Some(false)`
    /// if only the caret or the selection did, `None` if the key is not
    /// for the field.
    pub fn key(&mut self, chord: &KeyChord) -> Option<bool> {
        if matches!(chord.key, Key::Enter | Key::Esc) || chord.mods.super_ {
            return None;
        }
        let before = self.text.clone();
        match self.edit_key(chord.mods, chord.key, chord.text()) {
            InputOutcome::Ignored => None,
            _ => Some(self.text != before),
        }
    }

    fn edit_key(&mut self, mods: Mods, key: Key, text: Option<char>) -> InputOutcome {
        let plain = mods == Mods::NONE;
        let ctrl = mods.ctrl && !mods.alt && !mods.super_;
        let shift_only = mods.shift && !mods.ctrl && !mods.alt && !mods.super_;
        let word_mod = (mods.ctrl || mods.alt) && !mods.super_;
        match key {
            Key::Enter if plain => return InputOutcome::Commit,
            Key::Esc => return InputOutcome::Cancel,
            Key::Char('a') if ctrl && !mods.shift => self.select_all(),
            Key::Char('e') if ctrl && !mods.shift => self.move_to(self.len_chars(), false),
            Key::Char('u') if ctrl && !mods.shift => self.clear(),
            Key::Char('k') if ctrl && !mods.shift => {
                if !self.delete_selection() {
                    let len = self.len_chars();
                    self.remove(self.cursor, len);
                }
            }
            Key::Char('z') if ctrl => {
                self.travel(!mods.shift);
            }
            Key::Char('y') if ctrl && !mods.shift => {
                self.travel(false);
            }
            // Ctrl+H is how a terminal without the kitty protocol sends
            // Ctrl+Backspace (byte 0x08).
            Key::Char('w' | 'h') if ctrl && !mods.shift => self.delete_word_back(),
            Key::Backspace if word_mod => self.delete_word_back(),
            Key::Delete if word_mod => self.delete_word_forward(),
            Key::Char('d') if mods.alt && !mods.ctrl && !mods.shift && !mods.super_ => {
                self.delete_word_forward()
            }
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
        // A character that must not reach the terminal raw (bidi and
        // zero-width formatting, combining marks) is drawn as `·`, one cell,
        // so pasted text can neither reorder nor hide what the field holds.
        let glyph = |c: char| if is_hidden_char(c) { '·' } else { c };
        let widths: Vec<usize> = self
            .text
            .chars()
            .map(|c| glyph(c).width().unwrap_or(0))
            .collect();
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
            shown.push(glyph(c));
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

impl std::ops::Deref for LineInput {
    type Target = str;

    /// The text, so a field reads like the string it holds.
    fn deref(&self) -> &str {
        &self.text
    }
}

impl PartialEq<str> for LineInput {
    fn eq(&self, other: &str) -> bool {
        self.text == other
    }
}

impl PartialEq<&str> for LineInput {
    fn eq(&self, other: &&str) -> bool {
        self.text == *other
    }
}

impl From<&str> for LineInput {
    fn from(text: &str) -> Self {
        Self::new(text)
    }
}

impl From<String> for LineInput {
    fn from(text: String) -> Self {
        Self::new(&text)
    }
}

/// The input in `cells` columns (padded) and the caret column. The
/// selection is drawn with the theme's selection tokens.
pub fn spans(
    input: &LineInput,
    cells: u16,
    base: Style,
    theme: &Theme,
) -> (Vec<Span<'static>>, u16) {
    let view = input.view(cells);
    let selected = theme.on_selection(base.fg(theme.selection_fg));
    let mut spans = Vec::with_capacity(4);
    match view.selected {
        Some((s, e)) => {
            let take = |a: usize, b: usize| -> String {
                view.shown
                    .chars()
                    .skip(a)
                    .take(b.saturating_sub(a))
                    .collect()
            };
            spans.push(Span::styled(take(0, s), base));
            spans.push(Span::styled(take(s, e), selected));
            spans.push(Span::styled(take(e, usize::MAX), base));
        }
        None => spans.push(Span::styled(view.shown.clone(), base)),
    }
    let pad = cells.saturating_sub(crate::ui::width(&view.shown));
    spans.push(Span::styled(" ".repeat(usize::from(pad)), base));
    (spans, view.caret)
}

/// Marks the selection of a field some renderer drew itself: `x` is the
/// column where the field's char `first` is drawn on row `y`, `right` the
/// first column past the field. Only styles change, never the text.
pub fn paint_selection(
    input: &LineInput,
    first: usize,
    x: u16,
    y: u16,
    right: u16,
    theme: &Theme,
    buf: &mut ratatui::buffer::Buffer,
) {
    let Some((start, end)) = input.selection() else {
        return;
    };
    let style = theme.on_selection(Style::default().fg(theme.selection_fg));
    let mut col = x;
    for (i, c) in input.text().chars().enumerate().skip(first) {
        if i >= end || col >= right {
            break;
        }
        let glyph = if is_hidden_char(c) { '·' } else { c };
        let w = u16::try_from(glyph.width().unwrap_or(0)).unwrap_or(0);
        if i >= start && w > 0 {
            let w = w.min(right - col);
            buf.set_style(Rect::new(col, y, w, 1), style);
        }
        col = col.saturating_add(w);
    }
}

/// Draws a one-row field: `lead` (a prompt or label, already styled), then
/// the input in the cells left (its selection marked), or `placeholder`
/// while it is empty; puts the terminal cursor on the caret when `cursor`.
#[allow(clippy::too_many_arguments)] // one row's worth of drawing state
pub fn render_row(
    input: &LineInput,
    lead: Span<'static>,
    placeholder: &str,
    area: Rect,
    base: Style,
    cursor: bool,
    theme: &Theme,
    frame: &mut Frame,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let lead_w = crate::ui::width(&lead.content).min(area.width);
    let cells = area.width - lead_w;
    let (mut field, caret) = spans(input, cells, base, theme);
    if input.text().is_empty() {
        field = vec![Span::styled(
            crate::ui::ellipsize(placeholder, cells),
            theme.muted(),
        )];
    }
    let mut line = vec![lead];
    line.extend(field);
    frame.render_widget(Paragraph::new(Line::from(line)), Rect { height: 1, ..area });
    if cursor {
        let x = area
            .x
            .saturating_add(lead_w)
            .saturating_add(caret)
            .min(area.right().saturating_sub(1));
        frame.set_cursor_position(Position::new(x, area.y));
    }
}

/// Word characters for the word keys: letters, digits, `_`, `-`; so
/// `https://a.test:8443` stops at `://`, `.` and `:` (the module docs state
/// the rule).
pub fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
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

    /// E8, the word rule on a filter line: a word is a run of letters,
    /// digits, `_` and `-`; a word delete takes the separators next to the
    /// caret and then one word.
    #[test]
    fn word_deletes_follow_the_word_rule_on_filter_terms() {
        let mut i = LineInput::with_text("status:404,500 host:a.b");
        let mut seen = Vec::new();
        while !i.text().is_empty() {
            i.handle(&with(CTRL, Key::Backspace));
            seen.push(i.text().to_owned());
        }
        assert_eq!(
            seen,
            [
                "status:404,500 host:a.",
                "status:404,500 host:",
                "status:404,500 ",
                "status:404,",
                "status:",
                "",
            ]
        );
        // Forward from the start: the same rule, mirrored.
        let mut i = LineInput::with_text("status:404,500 host:a-b_c.d");
        i.handle(&key(Key::Home));
        let mut seen = Vec::new();
        while !i.text().is_empty() {
            i.handle(&with(CTRL, Key::Delete));
            seen.push(i.text().to_owned());
        }
        assert_eq!(
            seen,
            [
                ":404,500 host:a-b_c.d",
                ",500 host:a-b_c.d",
                " host:a-b_c.d",
                ":a-b_c.d",
                ".d",
                "",
            ]
        );
        // In the middle only the part on that side of the caret goes.
        let mut i = LineInput::with_text("host:example.com");
        for _ in 0..7 {
            i.handle(&key(Key::Left));
        }
        assert_eq!(i.cursor(), 9, "inside `example`");
        i.handle(&with(CTRL, Key::Delete));
        assert_eq!(i.text(), "host:exam.com");
        i.handle(&with(CTRL, Key::Backspace));
        assert_eq!(i.text(), "host:.com");
    }

    /// E8: every spelling of the word keys a terminal can send does the
    /// same thing; with a selection each deletes just the selection.
    #[test]
    fn word_delete_spellings_and_select_all() {
        for chord in [
            with(CTRL, Key::Backspace),
            with(ALT, Key::Backspace),
            with(CTRL, Key::Char('w')),
            // Ctrl+Backspace without the kitty protocol (byte 0x08).
            with(CTRL, Key::Char('h')),
        ] {
            let mut i = LineInput::new("one two");
            assert_eq!(i.handle(&chord), InputOutcome::Edited);
            assert_eq!(i.text(), "one ", "{chord:?}");
            let mut i = LineInput::selected("one two");
            i.handle(&chord);
            assert_eq!(i.text(), "", "{chord:?} deletes the selection");
        }
        for chord in [
            with(CTRL, Key::Delete),
            with(ALT, Key::Delete),
            with(ALT, Key::Char('d')),
        ] {
            let mut i = LineInput::new("one two");
            i.handle(&key(Key::Home));
            assert_eq!(i.handle(&chord), InputOutcome::Edited);
            assert_eq!(i.text(), " two", "{chord:?}");
            let mut i = LineInput::selected("one two");
            i.handle(&chord);
            assert_eq!(i.text(), "", "{chord:?} deletes the selection");
        }
        // Ctrl+A selects all through the filter fields' entry point too;
        // typing replaces it, Backspace deletes it.
        let ctrl_a = KeyChord::new(CTRL, Key::Char('a'));
        let mut i = LineInput::with_text("status:404");
        assert_eq!(i.key(&ctrl_a), Some(false), "only the selection changed");
        assert_eq!(i.selection(), Some((0, 10)));
        assert_eq!(
            i.key(&KeyChord::new(Mods::NONE, Key::Char('x'))),
            Some(true)
        );
        assert_eq!(i.text(), "x");
        i.key(&ctrl_a);
        assert_eq!(
            i.key(&KeyChord::new(Mods::NONE, Key::Backspace)),
            Some(true)
        );
        assert_eq!(i.text(), "");
        // Enter and Esc stay the host's.
        assert_eq!(i.key(&KeyChord::new(Mods::NONE, Key::Enter)), None);
        assert_eq!(i.key(&KeyChord::new(Mods::NONE, Key::Esc)), None);
        // Ctrl+E puts the caret at the end.
        let mut i = LineInput::new("abc");
        i.handle(&key(Key::Home));
        i.handle(&with(CTRL, Key::Char('e')));
        assert_eq!(i.cursor(), 3);
    }

    /// E8: caps are per field; a hidden character is drawn as `·` and
    /// never raw; the selection is painted with the theme's tokens.
    #[test]
    fn caps_hidden_characters_and_selection_drawing() {
        let mut i = LineInput::capped(4);
        i.insert("abcdefgh");
        assert_eq!(i.text(), "abcd");
        assert!(i.truncated());
        assert_eq!(
            LineInput::with_text(&"x".repeat(FILTER_INPUT_CHARS + 9))
                .text()
                .chars()
                .count(),
            FILTER_INPUT_CHARS
        );
        // A right-to-left override and a zero-width space.
        let i = LineInput::new("a\u{202e}b\u{200b}c");
        assert_eq!(i.view(20).shown, "a·b·c");
        let theme = Theme::default();
        let sel = LineInput::selected("abc");
        let (spans, caret) = spans(&sel, 6, Style::default(), &theme);
        assert_eq!(caret, 3);
        let marked = theme.on_selection(Style::default().fg(theme.selection_fg));
        assert!(
            spans
                .iter()
                .any(|s| s.content == "abc" && s.style == marked),
            "{spans:?}"
        );
        // A hand-drawn field gets the same mark on its cells.
        let mut buf = ratatui::buffer::Buffer::empty(Rect::new(0, 0, 10, 1));
        buf.set_string(2, 0, "abc", Style::default());
        paint_selection(&sel, 0, 2, 0, 4, &theme, &mut buf);
        let styled = |x: u16| buf.cell((x, 0)).map(|c| c.fg == theme.selection_fg);
        assert_eq!(styled(2), Some(true));
        assert_eq!(styled(3), Some(true));
        assert_eq!(styled(4), Some(false), "clipped at the field's edge");
        assert_eq!(styled(1), Some(false));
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

#[cfg(test)]
#[path = "line_input_app_tests.rs"]
mod app_tests;
