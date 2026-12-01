//! "Edit command…" (L5): the argument list of a service action run, one
//! field per argv element. No shell: what a field holds is exactly one
//! argument; placeholders (`{origin}`, `{wordlist}`, …) are filled in with
//! the checked values as in a definition. An empty field is dropped; the
//! empty field at the end adds an argument.
//!
//! Applying checks the list with [`ActionDef::with_args`] first (the
//! reason under the field at fault); the engine prepares the run again
//! with it (every check of a definition, plus the scope of any host typed
//! in) and remembers it for the project, and the confirm comes back with
//! the new command. `Reset` goes back to the action's own command and
//! forgets the remembered one.
//!
//! Keys: `Tab`/`↓` next field, `Shift+Tab`/`↑` previous, `Enter` applies
//! (on the `↺ Reset` row: resets), `Esc` goes back to the run confirm.
//! Mouse: a click on a field focuses it, the Reset row and the buttons are
//! clickable. An argument with a space warns once; Enter again keeps it.

use std::sync::Arc;

use hexe_core::actions::ActionDef;

use crate::action::Action;
use crate::keymap::chord::Key;
use crate::keymap::Mods;
use crate::tools::recast::input::{InputOutcome, LineInput};

/// The key line (L3/L5 review M2).
pub const KEYS: &str = "Enter applies · ↑↓ fields · empty = dropped · Esc cancels";

/// Placeholders the help line lists.
pub const PLACEHOLDERS: &str =
    "One argument per field, no shell · {origin} {host} {ip} {port} {scheme} {wordlist} {output_file}";

/// Where the editor's focus is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgsFocus {
    /// Field `n`.
    Field(usize),
    /// The `↺ Reset to the action's command` row.
    Reset,
}

/// What a key or click did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArgsOutcome {
    /// Still open.
    Open,
    /// Run with these arguments (`None`: the action's own command).
    Apply(Option<Vec<String>>),
    /// Closed without a change.
    Cancel,
}

/// The editor.
#[derive(Debug, Clone)]
pub struct ArgsEditor {
    /// The action's label (title).
    pub label: String,
    /// The program (shown, not editable).
    pub program: String,
    /// One field per argument, then an empty one.
    pub fields: Vec<LineInput>,
    /// The focus.
    pub focus: ArgsFocus,
    /// Why the last apply was refused: the field (if one) and the reason.
    pub error: Option<(Option<usize>, String)>,
    /// A warning shown before applying (an argument with a space, review
    /// should-fix 7); applying the same list again goes ahead.
    pub warning: Option<String>,
    /// The list the warning was about.
    warned: Option<Vec<String>>,
    /// The action's own template (`Reset`).
    pub defaults: Vec<String>,
    /// The definition, to check an edit before it is sent.
    pub def: Option<Arc<ActionDef>>,
}

impl ArgsEditor {
    /// An editor on `args` (focus on the first field).
    pub fn new(
        label: &str,
        program: &str,
        args: &[String],
        defaults: Vec<String>,
        def: Option<Arc<ActionDef>>,
    ) -> Self {
        let mut e = Self {
            label: label.to_owned(),
            program: program.to_owned(),
            fields: Vec::new(),
            focus: ArgsFocus::Field(0),
            error: None,
            warning: None,
            warned: None,
            defaults,
            def,
        };
        e.load(args);
        e
    }

    fn load(&mut self, args: &[String]) {
        self.fields = args.iter().map(|a| LineInput::new(a)).collect();
        self.fields.push(LineInput::default());
        self.focus = ArgsFocus::Field(0);
        self.error = None;
        self.warning = None;
        self.warned = None;
    }

    /// The arguments as they stand (empty fields dropped).
    pub fn args(&self) -> Vec<String> {
        self.fields
            .iter()
            .map(|f| f.text().to_owned())
            .filter(|t| !t.is_empty())
            .collect()
    }

    /// The rows the focus walks: every field, then Reset.
    fn order(&self) -> Vec<ArgsFocus> {
        (0..self.fields.len())
            .map(ArgsFocus::Field)
            .chain(std::iter::once(ArgsFocus::Reset))
            .collect()
    }

    fn step(&mut self, forward: bool) {
        let order = self.order();
        let n = order.len();
        let at = order.iter().position(|f| *f == self.focus).unwrap_or(0);
        let next = if forward {
            (at + 1) % n
        } else {
            (at + n - 1) % n
        };
        if let Some(f) = order.get(next) {
            self.focus = *f;
        }
    }

    /// Focuses field `n` (a click).
    pub fn focus_field(&mut self, n: usize) {
        if n < self.fields.len() {
            self.focus = ArgsFocus::Field(n);
        }
    }

    /// Back to the action's own command.
    pub fn reset(&mut self) -> ArgsOutcome {
        let defaults = self.defaults.clone();
        self.load(&defaults);
        ArgsOutcome::Apply(None)
    }

    /// Checks the list and answers with it, or keeps the editor open with
    /// the reason.
    pub fn apply(&mut self) -> ArgsOutcome {
        let args = self.args();
        if args == self.defaults {
            return ArgsOutcome::Apply(None);
        }
        // A space in a new argument is usually two arguments typed in one
        // field: say so once; Enter again applies it as it is.
        if self.warned.as_ref() != Some(&args) {
            let spaced = args
                .iter()
                .position(|a| a.contains(' ') && !self.defaults.contains(a));
            if let Some(i) = spaced {
                let k = self
                    .fields
                    .iter()
                    .enumerate()
                    .filter(|(_, f)| !f.text().is_empty())
                    .nth(i)
                    .map_or(i, |(k, _)| k);
                self.focus = ArgsFocus::Field(k);
                self.warning = Some(format!(
                    "argument {} has a space · one argument per field · Enter again keeps it",
                    k + 1
                ));
                self.warned = Some(args);
                return ArgsOutcome::Open;
            }
        }
        if let Some(def) = &self.def {
            if let Err(e) = def.with_args(&args) {
                // The index is into the non-empty arguments: map it back.
                let field = e.index.and_then(|i| {
                    self.fields
                        .iter()
                        .enumerate()
                        .filter(|(_, f)| !f.text().is_empty())
                        .nth(i)
                        .map(|(k, _)| k)
                });
                if let Some(k) = field {
                    self.focus = ArgsFocus::Field(k);
                }
                self.error = Some((field, e.message));
                return ArgsOutcome::Open;
            }
        }
        ArgsOutcome::Apply(Some(args))
    }

    /// Handles a key or click while open.
    pub fn handle(&mut self, action: &Action) -> ArgsOutcome {
        match action {
            Action::Cancel => return ArgsOutcome::Cancel,
            Action::FocusNext => {
                self.step(true);
                return ArgsOutcome::Open;
            }
            Action::FocusPrev => {
                self.step(false);
                return ArgsOutcome::Open;
            }
            Action::Key(chord) if chord.mods == Mods::NONE => match chord.key {
                Key::Up | Key::BackTab => {
                    self.step(false);
                    return ArgsOutcome::Open;
                }
                Key::Down | Key::Tab => {
                    self.step(true);
                    return ArgsOutcome::Open;
                }
                Key::Esc => return ArgsOutcome::Cancel,
                _ => {}
            },
            _ => {}
        }
        let ArgsFocus::Field(n) = self.focus else {
            return match action {
                Action::Confirm => self.reset(),
                Action::Key(c) if c.key == Key::Enter && c.mods == Mods::NONE => self.reset(),
                _ => ArgsOutcome::Open,
            };
        };
        let count = self.fields.len();
        let Some(field) = self.fields.get_mut(n) else {
            return ArgsOutcome::Open;
        };
        let outcome = field.handle(action);
        let filled = !field.text().is_empty();
        match outcome {
            InputOutcome::Commit => self.apply(),
            InputOutcome::Cancel => ArgsOutcome::Cancel,
            InputOutcome::Edited => {
                if self
                    .error
                    .as_ref()
                    .is_some_and(|(f, _)| *f == Some(n) || f.is_none())
                {
                    self.error = None;
                }
                self.warning = None;
                // Typing into the last field adds the next empty one.
                if n + 1 == count && filled && count < hexe_core::actions::MAX_ARGS {
                    self.fields.push(LineInput::default());
                }
                ArgsOutcome::Open
            }
            InputOutcome::Ignored => match action {
                Action::Confirm => self.apply(),
                _ => ArgsOutcome::Open,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::keymap::KeyChord;

    fn key(k: Key) -> Action {
        Action::Key(KeyChord::new(Mods::NONE, k))
    }

    fn typed(e: &mut ArgsEditor, s: &str) {
        for c in s.chars() {
            e.handle(&key(Key::Char(c)));
        }
    }

    fn ffuf() -> Arc<ActionDef> {
        hexe_core::actions::ActionRegistry::builtin()
            .unwrap()
            .get("http.ffuf.common")
            .unwrap()
            .clone()
    }

    fn editor() -> ArgsEditor {
        let def = ffuf();
        let args = def.args_text();
        ArgsEditor::new(
            "ffuf: common paths",
            "/usr/bin/ffuf",
            &args,
            args.clone(),
            Some(def),
        )
    }

    #[test]
    fn fields_walk_add_and_drop_arguments() {
        let mut e = editor();
        let n = e.defaults.len();
        assert_eq!(e.fields.len(), n + 1, "one empty field to add with");
        // ↑ from the first field wraps to Reset, ↓ comes back.
        e.handle(&key(Key::Up));
        assert_eq!(e.focus, ArgsFocus::Reset);
        e.handle(&key(Key::Down));
        assert_eq!(e.focus, ArgsFocus::Field(0));
        // The empty last field: typing adds an argument and a new field.
        e.focus_field(n);
        typed(&mut e, "-fc");
        assert_eq!(e.fields.len(), n + 2);
        e.handle(&key(Key::Down));
        typed(&mut e, "404");
        assert_eq!(e.args().len(), n + 2);
        let ArgsOutcome::Apply(Some(args)) = e.handle(&Action::Confirm) else {
            panic!("not applied");
        };
        assert!(args.ends_with(&["-fc".to_owned(), "404".to_owned()]));
        // Unchanged: the action's own command (forgets an edit).
        let mut e = editor();
        assert_eq!(e.handle(&Action::Confirm), ArgsOutcome::Apply(None));
    }

    #[test]
    fn a_bad_edit_is_refused_at_its_field_and_reset_restores() {
        let mut e = editor();
        // Field 2 ({origin}/FUZZ) gets an unknown placeholder.
        e.focus_field(1);
        e.fields[1] = LineInput::new("{target}/FUZZ");
        assert_eq!(e.handle(&Action::Confirm), ArgsOutcome::Open);
        let (field, why) = e.error.clone().unwrap();
        assert_eq!(field, Some(1));
        assert!(why.contains("unknown placeholder"), "{why}");
        // Clearing {wordlist}'s field drops it: refused, not at a field.
        let mut e = editor();
        e.fields[3] = LineInput::default();
        assert_eq!(e.apply(), ArgsOutcome::Open);
        assert!(e.error.clone().unwrap().1.contains("keep {wordlist}"));
        // Reset (Enter on its row) goes back to the action's command.
        e.focus = ArgsFocus::Reset;
        assert_eq!(e.handle(&Action::Confirm), ArgsOutcome::Apply(None));
        assert_eq!(e.args(), e.defaults);
        assert_eq!(e.handle(&key(Key::Esc)), ArgsOutcome::Cancel);
    }

    /// QA (L5 review): `-input-cmd` (ffuf runs it in a shell) is refused at
    /// its field, as is a host the scope cannot read.
    #[test]
    fn command_running_options_and_unreadable_hosts_are_refused_at_their_field() {
        for (extra, needle) in [
            (["-input-cmd", "id"], "runs a shell command"),
            (["-x", "http://127.1:8080"], "cannot check"),
        ] {
            let mut e = editor();
            let n = e.fields.len() - 1;
            e.fields[n] = LineInput::new(extra[0]);
            e.fields.push(LineInput::new(extra[1]));
            e.fields.push(LineInput::default());
            assert_eq!(e.apply(), ArgsOutcome::Open, "{extra:?}");
            let (field, why) = e.error.clone().unwrap();
            assert!(why.contains(needle), "{why}");
            assert!(field.is_some_and(|f| f >= n), "{field:?}");
        }
    }
}
