//! The enlarged text field (PT042-A P12/P13, `docs/ux/line-input.md` §9):
//! the text of a one-line field in a box over the view, wrapped, with one
//! line of help for its kind.
//!
//! It is the field role's own behaviour (rule 12): the dispatcher offers
//! [`Action::FieldExpand`] on every node [`crate::ui::roles::field::larger`]
//! names something for, a double click on such a node runs it
//! ([`AppState::field_at`]), and the view hands over its focused field
//! ([`crate::tools::ToolView::text_field`]). The box edits a copy of the
//! [`LineInput`], so text, caret, selection and undo go in and come back
//! out; a cancel changes nothing.
//!
//! On accept the copy goes back into the host's field and the host is told
//! by an empty paste, the edit every host already handles, so what follows
//! a typed character (a live filter, a check) follows this too. A secret
//! stays masked, never leaves its zeroed buffers and is not put in an
//! action.

use ratatui::layout::Rect;
use unicode_width::UnicodeWidthChar;

use crate::action::{Action, MouseAt};
use crate::app::{AppState, Overlay};
use crate::hit::{HitMap, HitTarget};
use crate::keymap::chord::Key;
use crate::keymap::Mods;
use crate::line_input::{marked, LineInput, MARKS};
use crate::toast::ToastLevel;
use crate::ui::roles::field::{self, Larger, TextField};

/// Widest box, its frame included.
const MAX_WIDTH: u16 = 100;
/// Fewest and most rows of text.
const TEXT_ROWS: (u16, u16) = (4, 12);

/// The open box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldEditor {
    /// The copy being edited.
    pub input: LineInput,
    /// What the field is called.
    pub label: String,
    /// The help line of its kind.
    pub help: &'static str,
    /// How many lines the paste had whose breaks stand in the text as marks
    /// ([`marked`]); 0: none did.
    pub pasted_lines: usize,
    /// The overlay the field is in (a prompt, a form), back when it closes.
    pub beneath: Option<Box<Overlay>>,
}

impl Drop for FieldEditor {
    fn drop(&mut self) {
        if self.input.is_secret() {
            self.input.wipe();
        }
    }
}

/// Where the box's parts are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Layout {
    /// The frame.
    pub rect: Rect,
    /// The text's rows.
    pub text: Rect,
    /// The help line's rows.
    pub help: Rect,
    /// The buttons' row.
    pub buttons: Rect,
    /// The first text row shown.
    pub top: usize,
}

/// The glyph of character `c` (`•` in a secret, `·` for one that must not
/// reach the terminal raw).
pub fn glyph(c: char, secret: bool) -> char {
    if secret {
        '•'
    } else if hexe_core::http::display::is_hidden_char(c) {
        '·'
    } else {
        c
    }
}

impl FieldEditor {
    /// Marks of a paste still stand in the text: it is not accepted, the
    /// user says first what goes in their place (QA-2442).
    pub fn unresolved(&self) -> bool {
        self.pasted_lines > 0 && self.input.text().contains(MARKS)
    }

    /// The line under the text: the kind's help, or what to do about the
    /// marks.
    pub fn line(&self) -> String {
        if !self.unresolved() {
            return self.help.to_owned();
        }
        let [line, tab, other] = MARKS;
        let had = match self.pasted_lines {
            1 => "The paste had characters a field cannot hold".to_owned(),
            n => format!("The paste had {n} lines and this field holds one"),
        };
        // Only the marks that are there.
        let what: Vec<String> = [
            (line, "a line break"),
            (tab, "a tab"),
            (other, "a control character"),
        ]
        .iter()
        .filter(|(mark, _)| self.input.text().contains(*mark))
        .map(|(mark, what)| format!("{mark} was {what}"))
        .collect();
        format!("{had} · {}: replace or delete to accept", what.join(", "))
    }

    /// Puts `text` in, what the field cannot hold as marks.
    fn paste(&mut self, text: &str) {
        match marked(text) {
            Some((text, lines)) => {
                self.input.insert(&text);
                self.pasted_lines = self.pasted_lines.max(lines);
            }
            None => self.input.insert(text),
        }
    }

    /// The text in rows of `cells` cells, as char ranges. The last row has
    /// room for the caret after the last character.
    pub fn rows(&self, cells: u16) -> Vec<(usize, usize)> {
        let cells = usize::from(cells.max(2));
        let mut rows = Vec::new();
        let (mut start, mut used, mut n) = (0, 0, 0);
        for c in self.input.text().chars() {
            let w = glyph(c, self.input.is_secret()).width().unwrap_or(0);
            if used + w > cells {
                rows.push((start, n));
                (start, used) = (n, 0);
            }
            used += w;
            n += 1;
        }
        rows.push((start, n));
        if used >= cells {
            rows.push((n, n));
        }
        rows
    }

    /// The row and column of char `at`.
    pub fn cell_of(&self, rows: &[(usize, usize)], at: usize) -> (usize, u16) {
        let row = rows.iter().rposition(|(s, _)| *s <= at).unwrap_or_default();
        let start = rows.get(row).map_or(0, |r| r.0);
        let col: usize = self
            .input
            .text()
            .chars()
            .skip(start)
            .take(at.saturating_sub(start))
            .map(|c| glyph(c, self.input.is_secret()).width().unwrap_or(0))
            .sum();
        (row, u16::try_from(col).unwrap_or(u16::MAX))
    }

    /// The char at `col` of row `row` (the row's end past its text).
    fn char_at(&self, rows: &[(usize, usize)], row: usize, col: u16) -> usize {
        let (start, end) = rows
            .get(row.min(rows.len().saturating_sub(1)))
            .copied()
            .unwrap_or_default();
        let mut used = 0;
        for (i, c) in self
            .input
            .text()
            .chars()
            .enumerate()
            .skip(start)
            .take(end - start)
        {
            used += glyph(c, self.input.is_secret()).width().unwrap_or(0);
            if used > usize::from(col) {
                return i;
            }
        }
        end
    }

    /// The box in `area`: as wide as allowed, as tall as the text asks.
    pub fn layout(&self, area: Rect) -> Layout {
        let width = area.width.saturating_sub(4).clamp(1, MAX_WIDTH);
        let inner = width.saturating_sub(4);
        let help_rows = crate::ui::width(&self.line()).div_ceil(inner.max(1)).max(1);
        let rows = self.rows(inner);
        let lines = u16::try_from(rows.len()).unwrap_or(u16::MAX);
        // The frame, a blank row before the help and one before the buttons.
        let chrome = 5 + help_rows;
        let text_rows = lines
            .clamp(TEXT_ROWS.0, TEXT_ROWS.1)
            .min(area.height.saturating_sub(chrome).max(1));
        let height = (text_rows + chrome).min(area.height);
        let rect = Rect {
            x: area.x + (area.width - width) / 2,
            y: area.y + (area.height - height) / 3,
            width,
            height,
        };
        let at = |y: u16, h: u16| {
            Rect::new(rect.x + 2, rect.y + y, inner, h).intersection(Rect {
                height: rect.height.saturating_sub(1),
                ..rect
            })
        };
        let (caret, _) = self.cell_of(&rows, self.input.cursor());
        Layout {
            rect,
            text: at(1, text_rows),
            help: at(2 + text_rows, help_rows),
            buttons: at(3 + text_rows + help_rows, 1),
            top: (caret + 1).saturating_sub(usize::from(text_rows)),
        }
    }

    /// The char under the pointer (a press in the text).
    fn under(&self, at: &MouseAt, area: Rect) -> Option<usize> {
        let l = self.layout(area);
        let p = ratatui::layout::Position::new(at.column, at.row);
        l.text.contains(p).then(|| {
            let rows = self.rows(l.text.width);
            let row = l.top + usize::from(at.row - l.text.y);
            self.char_at(&rows, row, at.column - l.text.x)
        })
    }

    /// A row up or down, the caret's column kept.
    fn vertical(&mut self, down: bool, extend: bool, area: Rect) {
        let rows = self.rows(self.layout(area).text.width);
        let (row, col) = self.cell_of(&rows, self.input.cursor());
        let to = match (down, row) {
            (false, 0) => 0,
            (false, r) => self.char_at(&rows, r - 1, col),
            (true, r) if r + 1 >= rows.len() => usize::MAX,
            (true, r) => self.char_at(&rows, r + 1, col),
        };
        let from = match self.input.selection() {
            _ if !extend => None,
            Some((s, e)) if self.input.cursor() == s => Some(e),
            Some((s, _)) => Some(s),
            None => Some(self.input.cursor()),
        };
        match from {
            Some(from) => self.input.select(from, to),
            None => self.input.set_caret(to),
        }
    }
}

/// The node typed text goes to: the focused one, or the search beside a
/// focused list box (Transmuter's Operations: the arrows move the list, the
/// letters filter it).
fn typed_into(view: &crate::dispatch::View) -> Option<&crate::tree::Node> {
    use hexe_core::tree::Role;
    let focus = view.focus().last().copied()?;
    if focus.role != Role::ListBox {
        return Some(focus);
    }
    let tree = view.tree();
    let beside = tree.parent(focus).and_then(|p| {
        tree.children(p)
            .iter()
            .find(|n| matches!(n.role, Role::TextInput | Role::SearchBox))
    });
    beside.or(Some(focus))
}

impl AppState {
    /// The one-line text field with the keys: the open prompt's or form's,
    /// else the shown view's.
    pub(crate) fn text_field(&mut self) -> Option<TextField<'_>> {
        if self.overlay.is_none() {
            if self.scry.is_some() || self.rail_focused() {
                return None;
            }
            return self.tools.view_mut(self.active)?.text_field();
        }
        match &mut self.overlay {
            Some(Overlay::GoToId(p)) if !p.busy => {
                let help = match p.kind {
                    crate::shell::quick_menu::PromptKind::Pipe => field::help::SHELL,
                    crate::shell::quick_menu::PromptKind::SaveFile => field::help::PATH,
                    _ => field::help::LINE,
                };
                Some(TextField::new(&mut p.input, help))
            }
            Some(Overlay::CastForm(f)) => f.text_field(),
            _ => None,
        }
    }

    /// True when the topmost thing at a cell is a one-line text field: a
    /// node with such a role, or cells recorded as one
    /// ([`HitMap::text_field`]).
    pub(crate) fn field_at(&self, hits: &HitMap, column: u16, row: u16) -> bool {
        if hits.text_field_at(column, row) {
            return true;
        }
        if self.overlay.is_some() {
            return false;
        }
        let p = ratatui::layout::Position::new(column, row);
        let Some(view) = self.ui_view() else {
            return false;
        };
        hits.layout()
            .iter()
            .filter(|(r, _, _)| r.contains(p))
            .min_by_key(|(r, _, _)| r.area())
            .and_then(|(_, id, _)| view.tree().get(*id))
            .is_some_and(|n| field::larger(&n.role).is_some())
    }

    /// [`Action::FieldExpand`]: the focused field opened larger, as its
    /// role says ([`field::larger`]).
    pub(crate) fn field_expand(&mut self) {
        let larger = if self.overlay.is_some() {
            Some(Larger::Text)
        } else {
            self.ui_view()
                .and_then(|v| typed_into(&v).and_then(|n| field::larger(&n.role)))
        };
        match larger {
            // The search menu takes the search arm when it is built.
            Some(Larger::Text | Larger::Search) => self.field_enlarge(),
            None => self.toast("Works in a text field", ToastLevel::Info),
        }
    }

    /// Opens the focused field's text in the box.
    fn field_enlarge(&mut self) {
        let label = self.field_label();
        let Some(f) = self.text_field() else {
            self.toast("Works in a text field", ToastLevel::Info);
            return;
        };
        let secret = f.input.is_secret();
        let input = if secret {
            let mut copy = LineInput::secret();
            copy.take_text(f.input);
            copy
        } else {
            f.input.clone()
        };
        let help = if secret { field::help::SECRET } else { f.help };
        self.overlay = Some(Overlay::Field(Box::new(FieldEditor {
            input,
            label,
            help,
            pasted_lines: 0,
            beneath: self.overlay.take().map(Box::new),
        })));
    }

    /// A paste into the focused one-line field that holds more than one
    /// line can (line breaks, tabs, control characters): the larger editor
    /// opens with it, the breaks marked, and the user decides. A secret is
    /// refused with a toast (it is never shown). True when `text` was taken
    /// care of here; one line goes to the field as ever.
    pub(crate) fn paste_shown(&mut self, text: &str) -> bool {
        let Some((_, lines)) = marked(text) else {
            return false;
        };
        let Some(f) = self.text_field().filter(|f| !f.own_paste) else {
            return false;
        };
        if f.input.is_secret() {
            let what = if lines > 1 {
                "it has several lines"
            } else {
                "it has control characters"
            };
            self.toast(format!("Not pasted · {what}"), ToastLevel::Warn);
            return true;
        }
        self.field_enlarge();
        if let Some(Overlay::Field(ed)) = &mut self.overlay {
            ed.paste(text);
        }
        true
    }

    /// The focused field's name: its node's label.
    fn field_label(&self) -> String {
        match &self.overlay {
            Some(Overlay::GoToId(p)) => p.kind.title().to_owned(),
            Some(_) => "Text field".to_owned(),
            None => self
                .ui_view()
                .and_then(|v| typed_into(&v).map(|n| n.label.text.clone()))
                .unwrap_or_default(),
        }
    }

    /// Keys and presses while the box is open.
    pub(crate) fn field_action(&mut self, action: Action) {
        let area = self
            .screen
            .map(crate::shell::top_panel::overlay_area)
            .unwrap_or_default();
        let Some(Overlay::Field(ed)) = &mut self.overlay else {
            return;
        };
        match &action {
            Action::Cancel => self.field_close(false),
            Action::Confirm => self.field_close(true),
            Action::Quit => {
                self.field_close(false);
                self.apply_global(action);
            }
            Action::Key(chord) => {
                let shift = chord.mods
                    == Mods {
                        shift: true,
                        ..Mods::NONE
                    };
                match chord.key {
                    Key::Enter if chord.mods == Mods::NONE => self.field_close(true),
                    Key::Up | Key::Down if chord.mods == Mods::NONE || shift => {
                        ed.vertical(chord.key == Key::Down, shift, area);
                    }
                    _ => {
                        let _ = ed.input.key(chord);
                    }
                }
            }
            Action::Paste(text) if ed.input.is_secret() => {
                if marked(text).is_some() {
                    self.toast("Not pasted · it is more than one line", ToastLevel::Warn);
                } else {
                    ed.input.insert(text);
                }
            }
            Action::Paste(text) => ed.paste(text),
            Action::SelectAll => ed.input.select_all(),
            Action::Copy if !ed.input.is_secret() => {
                if let Some((s, e)) = ed.input.selection() {
                    let text = ed.input.text().chars().skip(s).take(e - s).collect();
                    self.copy_text(text, "Copied", "selection");
                }
            }
            Action::Click(at) => {
                if let Some(i) = ed.under(at, area) {
                    ed.input.set_caret(i);
                }
            }
            // The text is large enough here for the usual word select.
            Action::DoubleClick(at) => {
                if let Some(i) = ed.under(at, area) {
                    let (s, e) = ed.input.word_at(i);
                    ed.input.select(s, e);
                }
            }
            Action::TripleClick(at) if ed.under(at, area).is_some() => ed.input.select_all(),
            Action::Drag { from, to } => {
                if let (Some(a), Some(b)) = (ed.under(from, area), ed.under(to, area)) {
                    ed.input.select(a, b);
                }
            }
            _ => {}
        }
    }

    /// Closes the box; with `accept` its text goes back into the field.
    fn field_close(&mut self, accept: bool) {
        // The line under the text says what is missing.
        if accept && matches!(&self.overlay, Some(Overlay::Field(ed)) if ed.unresolved()) {
            return;
        }
        let Some(Overlay::Field(mut ed)) = self.overlay.take() else {
            return;
        };
        self.overlay = ed.beneath.take().map(|b| *b);
        if !accept {
            return;
        }
        let Some(f) = self.text_field() else {
            self.toast("The field is closed · text not used", ToastLevel::Warn);
            return;
        };
        let (caret, selection) = (ed.input.cursor(), ed.input.selection());
        // The caret alone while the host is told: an empty paste over a
        // selection would delete it.
        ed.input.set_caret(caret);
        if f.input.is_secret() {
            f.input.take_text(&ed.input);
        } else {
            *f.input = ed.input.clone();
        }
        let told = Action::Paste(String::new());
        if self.overlay.is_some() {
            self.apply_overlay(told);
        } else {
            let _ = self.run_in_active(&told);
        }
        if let (Some((s, e)), Some(f)) = (selection, self.text_field()) {
            let (from, to) = if caret == s { (e, s) } else { (s, e) };
            f.input.select(from, to);
        }
    }
}

/// The gesture of the box's buttons.
pub fn button(accept: bool) -> HitTarget {
    HitTarget::ReleaseButton(Box::new(if accept {
        Action::Confirm
    } else {
        Action::Cancel
    }))
}

#[cfg(test)]
#[path = "field_editor_tests.rs"]
mod tests;
