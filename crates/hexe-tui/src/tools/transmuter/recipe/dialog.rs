//! The recipe view's own dialogs (`transmuter-recipe.md` §6,
//! `cauldron.md` §3.6–§3.7): Save as, Details, Share, Export, Import and
//! the Open picker. Tool-drawn and modal: while one is open the chain is
//! `text_input > transmuter_recipe`, every action stays in it, and its
//! buttons and rows are [`Click::Dialog`](super::cmd::Click::Dialog)
//! regions. State only; the view runs what confirming does.

use hexe_core::recipe::{LibraryEntry, LibraryScan, Recipe};

use crate::action::Action;
use crate::tools::recast::input::{InputOutcome, LineInput};

/// Which dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogKind {
    /// `Save recipe as`: Name, Description.
    SaveAs,
    /// `Recipe details`: Name, Description (no save).
    Details,
    /// `Share <name>`: Include secrets.
    Share,
    /// `Export recipe`: File, Include secrets.
    Export,
    /// `Import recipe`: Share string or file.
    Import,
    /// `Open recipe`: a filter and the library's rows.
    Open,
}

/// An open dialog.
#[derive(Debug)]
pub struct Dialog {
    /// Which.
    pub kind: DialogKind,
    fields: Vec<(&'static str, LineInput)>,
    /// The focused control: a field index, or `fields.len()` for the
    /// checkbox.
    focus: usize,
    /// Include secrets.
    pub check: bool,
    /// The secrets the recipe holds (`HMAC key`), for the checkbox label.
    pub secrets: Vec<String>,
    /// A refusal in place of the help line (`danger`).
    pub note: Option<String>,
    /// Waiting for the engine (`Working…`).
    pub busy: bool,
    /// The recipe's name (titles).
    pub name: String,
    library: Option<LibraryScan>,
    sel: usize,
}

impl Dialog {
    /// The text field with the keys.
    pub fn text_field(&mut self) -> Option<crate::ui::roles::field::TextField<'_>> {
        self.fields.get_mut(self.focus).map(|(_, i)| i.into())
    }

    /// A dialog of `kind` over `recipe`.
    pub fn new(kind: DialogKind, recipe: &Recipe, library: Option<&LibraryScan>) -> Self {
        let fields = match kind {
            DialogKind::SaveAs | DialogKind::Details => vec![
                ("Name", LineInput::selected(&recipe.name)),
                (
                    "Description",
                    LineInput::new(recipe.description.as_deref().unwrap_or("")),
                ),
            ],
            DialogKind::Export => vec![(
                "File",
                LineInput::selected(&format!(
                    "~/{}",
                    hexe_core::recipe::file_name_for(&recipe.name)
                )),
            )],
            DialogKind::Import => vec![("Share string or file", LineInput::default())],
            DialogKind::Open => vec![("Filter", LineInput::default())],
            DialogKind::Share => Vec::new(),
        };
        Self {
            kind,
            fields,
            focus: 0,
            check: false,
            secrets: secret_labels(recipe),
            note: None,
            busy: false,
            name: recipe.name.clone(),
            library: library.cloned(),
            sel: 0,
        }
    }

    /// The title.
    pub fn title(&self) -> String {
        match self.kind {
            DialogKind::SaveAs => "Save recipe as".to_owned(),
            DialogKind::Details => "Recipe details".to_owned(),
            DialogKind::Share => format!("Share {}", self.name),
            DialogKind::Export => "Export recipe".to_owned(),
            DialogKind::Import => "Import recipe".to_owned(),
            DialogKind::Open => "Open recipe".to_owned(),
        }
    }

    /// A line above the fields (Share's purpose).
    pub fn intro(&self) -> Option<&'static str> {
        (self.kind == DialogKind::Share)
            .then_some("Copies a hexe:transmutation:v1: string to the clipboard")
    }

    /// The fields: label and input.
    pub fn fields(&self) -> &[(&'static str, LineInput)] {
        &self.fields
    }

    /// The text of field `i`.
    pub fn field(&self, i: usize) -> &str {
        self.fields.get(i).map_or("", |(_, f)| f.text())
    }

    /// The focused field, if a field is focused.
    pub fn focused_field(&self) -> Option<usize> {
        (self.focus < self.fields.len()).then_some(self.focus)
    }

    /// Whether the dialog has the Include secrets box.
    pub fn has_check(&self) -> bool {
        matches!(self.kind, DialogKind::Share | DialogKind::Export) && !self.secrets.is_empty()
    }

    /// The checkbox has the keyboard.
    pub fn on_check(&self) -> bool {
        self.has_check() && self.focus == self.fields.len()
    }

    /// Ticks or clears Include secrets.
    pub fn toggle_check(&mut self) {
        if self.has_check() {
            self.check = !self.check;
            self.focus = self.fields.len();
        }
    }

    /// Moves the keyboard to the next control: the fields, the checkbox,
    /// then the two buttons.
    pub fn next_field(&mut self, delta: isize) {
        let n = self.fields.len() + usize::from(self.has_check()) + 2;
        self.focus = (self.focus + n).saturating_add_signed(delta) % n;
    }

    /// The button with the keyboard, if one has it.
    pub fn focused_button(&self) -> Option<super::cmd::DialogPart> {
        let first = self.fields.len() + usize::from(self.has_check());
        match self.focus.checked_sub(first) {
            Some(0) => Some(super::cmd::DialogPart::Confirm),
            Some(1) => Some(super::cmd::DialogPart::Cancel),
            _ => None,
        }
    }

    /// What Enter does now: the focused button, else the default one.
    pub fn enter_confirms(&self) -> bool {
        match self.focused_button() {
            Some(super::cmd::DialogPart::Confirm) => true,
            Some(_) => false,
            None => !self.cancel_default(),
        }
    }

    /// Field `i` lost text to the input's cap (a paste too long).
    pub fn field_truncated(&self, i: usize) -> bool {
        self.fields.get(i).is_some_and(|(_, f)| f.truncated())
    }

    /// The status line's keys for this dialog, true to what it takes
    /// (UX TX-T8 U10).
    pub fn keys(&self) -> &'static str {
        let check = self.has_check();
        match (self.kind, check, self.cancel_default()) {
            (DialogKind::Share, true, true) => {
                "Space secrets · Tab buttons · Enter cancels · Esc cancel"
            }
            (DialogKind::Share, true, false) => "Space secrets · Enter copy · Esc cancel",
            (DialogKind::Share, false, _) => "Enter copy · Esc cancel",
            (DialogKind::Export, true, true) => {
                "Tab next · Space secrets · Enter cancels · Esc cancel"
            }
            (DialogKind::Export, true, false) => {
                "Tab next · Space secrets · Enter export · Esc cancel"
            }
            (DialogKind::Export, false, _) => "Enter export · Esc cancel",
            (DialogKind::SaveAs, _, _) => "Tab next field · Enter save · Esc cancel",
            (DialogKind::Details, _, _) => "Tab next field · Enter done · Esc cancel",
            (DialogKind::Import, _, _) => "Enter import · Esc cancel",
            (DialogKind::Open, _, _) => "↑↓ choose · Enter open · Esc cancel",
        }
    }

    /// Focuses field `n` (a click).
    pub fn focus_field(&mut self, n: usize) {
        if n < self.fields.len() {
            self.focus = n;
        }
    }

    /// Feeds the focused field an action.
    pub fn input_action(&mut self, action: &Action) -> InputOutcome {
        if self.busy {
            return InputOutcome::Ignored;
        }
        let focus = self.focus;
        let before = self.field(focus).to_owned();
        let Some((_, input)) = self.fields.get_mut(focus) else {
            return match action {
                Action::Key(c) if c.key == crate::keymap::chord::Key::Enter => InputOutcome::Commit,
                _ => InputOutcome::Ignored,
            };
        };
        let out = input.handle(action);
        if out == InputOutcome::Edited && input.text() != before {
            self.note = None;
            if self.kind == DialogKind::Open {
                self.sel = 0;
            }
        }
        out
    }

    /// Shows a refusal in place of the help line and waits again.
    pub fn refuse(&mut self, why: String) {
        self.note = Some(why);
        self.busy = false;
    }

    /// The help line (or the refusal).
    pub fn help(&self) -> (String, bool) {
        if let Some(n) = &self.note {
            return (n.clone(), true);
        }
        if self.busy {
            return ("Working…".to_owned(), false);
        }
        let text = match self.kind {
            DialogKind::SaveAs => format!(
                "Saved to the library as {}",
                hexe_core::recipe::file_name_for(self.field(0).trim())
            ),
            DialogKind::Details => {
                "Changes the name and description; saving is separate".to_owned()
            }
            DialogKind::Share | DialogKind::Export if self.check => format!(
                "The {} {} in clear text",
                if self.kind == DialogKind::Share {
                    "string holds"
                } else {
                    "file holds"
                },
                secrets_word(self.secrets.len())
            ),
            DialogKind::Share | DialogKind::Export if self.has_check() => {
                "Left out, the reader fills it in".to_owned()
            }
            DialogKind::Share => "No secrets to leave out".to_owned(),
            DialogKind::Export => {
                "Writes a recipe file any hexe can import · ~ is your home".to_owned()
            }
            DialogKind::Import => {
                "A hexe:transmutation: string, or a recipe file · ~ is your home".to_owned()
            }
            DialogKind::Open => {
                let (n, bad) = self
                    .library
                    .as_ref()
                    .map_or((0, 0), |l| (l.valid(), l.unreadable()));
                if bad > 0 {
                    format!("{n} recipes, {bad} unreadable")
                } else {
                    format!("{n} recipes")
                }
            }
        };
        (text, self.check && self.kind != DialogKind::Open)
    }

    /// The confirming button's label.
    pub fn confirm_label(&self) -> &'static str {
        match self.kind {
            DialogKind::SaveAs => "Save",
            DialogKind::Details => "Done",
            DialogKind::Share if self.check => "Copy with secrets",
            DialogKind::Share => "Copy",
            DialogKind::Export if self.check => "Export with secrets",
            DialogKind::Export => "Export",
            DialogKind::Import => "Import",
            DialogKind::Open => "Open",
        }
    }

    /// Cancel is the default (a sensitive choice is ticked, `shell.md` §8).
    pub fn cancel_default(&self) -> bool {
        self.check
    }

    /// The library rows matching the filter.
    pub fn open_rows(&self) -> Vec<&LibraryEntry> {
        let q = self.field(0).trim().to_lowercase();
        self.library
            .as_ref()
            .map(|l| {
                l.entries
                    .iter()
                    .filter(|e| q.is_empty() || e.display_name().to_lowercase().contains(&q))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The library was read (again).
    pub fn library(&mut self, scan: &LibraryScan) {
        self.library = Some(scan.clone());
        let n = self.open_rows().len();
        self.sel = self.sel.min(n.saturating_sub(1));
    }

    /// The library is known.
    pub fn library_read(&self) -> bool {
        self.library.is_some()
    }

    /// Moves the Open picker's highlight.
    pub fn open_move(&mut self, delta: isize) {
        let n = self.open_rows().len();
        if n == 0 {
            return;
        }
        self.sel = self.sel.saturating_add_signed(delta).min(n - 1);
    }

    /// Highlights row `n`.
    pub fn open_select(&mut self, n: usize) {
        if n < self.open_rows().len() {
            self.sel = n;
        }
    }

    /// The highlighted row.
    pub fn open_sel(&self) -> Option<usize> {
        (self.sel < self.open_rows().len()).then_some(self.sel)
    }

    /// The highlighted library entry.
    pub fn open_selected(&self) -> Option<LibraryEntry> {
        self.open_rows().get(self.sel).map(|e| (*e).clone())
    }
}

/// `1 secret`, `2 secrets`.
pub fn secrets_word(n: usize) -> String {
    if n == 1 {
        "1 secret".to_owned()
    } else {
        format!("{n} secrets")
    }
}

/// `HMAC key` per secret argument with a value in `recipe`.
pub fn secret_labels(recipe: &Recipe) -> Vec<String> {
    let mut out = Vec::new();
    // The engine's registry: a loaded plugin operation's secrets count too.
    let ops = hexe_core::ops::OpRegistry::installed();
    for op in &recipe.operations {
        let Some(def) = ops.lookup(&op.op) else {
            continue;
        };
        let meta = def.meta();
        for s in meta.args.iter().filter(|s| s.secret) {
            let given = op.args.get(s.key).is_some_and(|v| {
                !v.as_object()
                    .is_some_and(|m| m.contains_key(hexe_core::ops::SECRET_PLACEHOLDER))
            });
            if given {
                out.push(format!("{} {}", meta.title, s.label.to_lowercase()));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use hexe_core::recipe::RecipeOp;

    use super::*;

    fn keyed() -> Recipe {
        let mut r = Recipe::new("uid-sign");
        r.operations
            .push(RecipeOp::new("hmac").with_args(serde_json::json!({"key": "6b"})));
        r
    }

    #[test]
    fn ticking_include_secrets_warns_and_makes_cancel_the_default() {
        let mut d = Dialog::new(DialogKind::Share, &keyed(), None);
        assert_eq!(d.secrets, ["HMAC key"]);
        assert!(d.has_check());
        assert_eq!(d.confirm_label(), "Copy");
        assert_eq!(
            d.help(),
            ("Left out, the reader fills it in".to_owned(), false)
        );
        assert!(!d.cancel_default());
        d.toggle_check();
        assert_eq!(d.confirm_label(), "Copy with secrets");
        assert_eq!(
            d.help(),
            ("The string holds 1 secret in clear text".to_owned(), true)
        );
        assert!(d.cancel_default());
    }

    #[test]
    fn no_secrets_no_box() {
        let d = Dialog::new(DialogKind::Share, &Recipe::new("x"), None);
        assert!(!d.has_check());
        assert_eq!(
            d.intro(),
            Some("Copies a hexe:transmutation:v1: string to the clipboard")
        );
    }

    #[test]
    fn save_as_names_the_file_it_writes() {
        let mut r = Recipe::new("Prefs Dark");
        r.operations.push(RecipeOp::new("md5"));
        let d = Dialog::new(DialogKind::SaveAs, &r, None);
        assert_eq!(d.field(0), "Prefs Dark");
        assert_eq!(d.help().0, "Saved to the library as prefs-dark.toml");
    }
}
