//! "Edit command…", typed (playtest G2, `docs/ux/map.md` §26): the run
//! confirm's command editor for an action that declares
//! `[[actions.options]]` (ffuf, nmap). One field per option, grouped and
//! packed several to a row, one `Raw arguments` field for anything else,
//! and the command line it makes, live.
//!
//! The engine is unchanged: the fields assemble an argument template
//! ([`hexe_core::actions::OptionSet::assemble`]) that passes the same
//! checks as any edit, and the preview is
//! [`PreparedAction::preview`]: the run's own rendering with its checked
//! values, word for word what the confirm will show. Every key and click
//! only changes this state; `Save for project` and `Once` go back to the
//! run confirm with the command (rule 9: the confirm stays the only way
//! to run it).
//!
//! An action without options, or a remembered edit the fields cannot
//! represent (its fixed part changed), keeps the list editor
//! ([`super::args::ArgsEditor`]).
//!
//! PT-G2.3: the same dialog edits a form's run (the Run a tool form in
//! Jobs, "Scan with nmap…" in the Map): its fields come from the tool's
//! built-in form ([`hexe_core::actions::FormRun`]) and its preview is the
//! adapter's own command. A form run has nothing to save for the project:
//! its buttons are `Reset`, `Once` and `Cancel`, and every one goes back
//! to the run confirm, which checks the scope again.

use std::path::PathBuf;
use std::sync::Arc;

use hexe_core::actions::{
    join_words, short_count, split_words, ActionDef, ArgsError, FormRun, OptionKind, OptionSet,
    OptionValue, PreparedAction, Preview, Source,
};

use super::actions::TargetCmd;
use crate::action::Action;
use crate::engine::actions::WordlistInfo;
use crate::keymap::chord::Key;
use crate::line_input::{InputOutcome, LineInput};

/// The dialog's title word.
pub const TITLE: &str = "Edit command";
/// The help line when nothing else is to say.
pub const KEYS: &str = "Tab next · Space toggles or picks · Enter on Raw saves · Esc back";
/// The folder field's label (F3).
pub const PATH_LABEL: &str = "Start in";
/// [`KEYS`] for a form's run (PT-G2.3: nothing to save).
pub const KEYS_ONCE: &str = "Tab next · Space toggles or picks · Enter on Raw uses it · Esc back";
/// The note when the preview is the last good one.
pub const STALE: &str = "fix the problem to update the command";

/// A button of the dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    /// `Reset`: the action's own command (forgets the saved edit).
    Reset,
    /// `Save for project`.
    Save,
    /// `Once`: this run only.
    Once,
    /// `Cancel`.
    Cancel,
}

impl Button {
    /// In row order.
    pub const ALL: [Button; 4] = [Self::Reset, Self::Save, Self::Once, Self::Cancel];

    /// Its label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Reset => "Reset",
            Self::Save => "Save for project",
            Self::Once => "Once",
            Self::Cancel => "Cancel",
        }
    }

    /// Its shortcut letter (on a non-text focus).
    pub fn key(self) -> char {
        match self {
            Self::Reset => 'r',
            Self::Save => 's',
            Self::Once => 'o',
            Self::Cancel => 'c',
        }
    }

    /// The action a click on it sends.
    pub fn action(self) -> Action {
        match self {
            Self::Reset => Action::Target(TargetCmd::EditResetAll),
            Self::Save => Action::Target(TargetCmd::EditApply),
            Self::Once => Action::Target(TargetCmd::EditOnce),
            Self::Cancel => Action::Target(TargetCmd::EditCancel),
        }
    }
}

/// Where the focus is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    /// The folder the run starts in (playtest F3, `Run again from
    /// here…`).
    Path,
    /// Option `n`'s field.
    Field(usize),
    /// `Raw arguments`.
    Raw,
    /// A button.
    Button(Button),
}

/// What a key or click did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Still open.
    Open,
    /// Back to the confirm with this command, saved for the project
    /// (`None`: the action's own command, the saved edit forgotten), and
    /// the `[wordlists]` name picked (`None`: the run's).
    Save(Option<Vec<String>>, Option<String>),
    /// Back to the confirm with this command for this run only.
    Once(Vec<String>, Option<String>),
    /// Back to the action's own command (forgets the saved edit).
    Reset,
    /// Back to the confirm, nothing changed.
    Cancel,
    /// Open the menu of choices of option `n` (an enum or the wordlist).
    Menu(usize),
}

/// A problem that blocks `Save` and `Once`: where, and the words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// The field it is about (`None`: the fixed part of the command).
    pub at: Option<Focus>,
    /// `Label: reason`.
    pub message: String,
}

/// One option's field.
#[derive(Debug, Clone)]
pub struct Field {
    /// Its value (for typed kinds, what the input holds).
    pub value: OptionValue,
    /// The text input of a typed option (int, list, text).
    pub input: Option<LineInput>,
}

/// What the dialog edits: a service action's run or a form's run.
#[derive(Debug, Clone)]
pub enum Base {
    /// A service action's run being confirmed (the preview renders with
    /// its values) and its definition (options, checks).
    Action {
        /// The run.
        prepared: Box<PreparedAction>,
        /// The definition.
        def: Arc<ActionDef>,
    },
    /// A form's run (PT-G2.3): the adapter's command.
    Form(Box<FormRun>),
}

impl Base {
    /// The fields' definitions.
    fn options(&self) -> &OptionSet {
        match self {
            Self::Action { def, .. } => &def.options,
            Self::Form(run) => &run.form.options,
        }
    }

    /// The template the run starts from.
    fn args_text(&self) -> &[String] {
        match self {
            Self::Action { prepared, .. } => prepared.args_text(),
            Self::Form(run) => run.args_text(),
        }
    }

    /// What `Reset` restores.
    fn default_args(&self) -> Vec<String> {
        match self {
            Self::Action { prepared, .. } => prepared.default_args().to_vec(),
            Self::Form(run) => run.default_args(),
        }
    }

    /// The `[wordlists]` entry the run uses (name, path).
    fn wordlist(&self) -> Option<(&str, &str)> {
        match self {
            Self::Action { prepared, .. } => prepared.wordlist(),
            Self::Form(_) => None,
        }
    }

    /// The preview of template `args`.
    fn preview(
        &self,
        args: &[String],
        wordlist: Option<(&str, &str)>,
        from: Option<&str>,
        job_root: &std::path::Path,
    ) -> Result<Preview, ArgsError> {
        match self {
            Self::Action { prepared, def } => {
                let out = super::run::shown_output(job_root);
                prepared.preview_from(def, args, wordlist, from, &out)
            }
            Self::Form(run) => run.preview(args),
        }
    }
}

/// The dialog's state.
#[derive(Debug, Clone)]
pub struct EditCommand {
    /// The action's label.
    pub label: String,
    /// What it targets (`www.example:443/tcp`).
    pub target: String,
    /// What it edits.
    base: Base,
    /// The configured wordlists (the wordlist field's choices).
    pub wordlists: Vec<WordlistInfo>,
    /// The job root, for how `{output_file}` is shown.
    job_root: PathBuf,
    /// One per option.
    pub fields: Vec<Field>,
    /// `Raw arguments`, as typed.
    pub raw: LineInput,
    /// The folder the run starts in (`{path}`), when it was started from
    /// a found URL (F3: `Run again from here…`); the one editable part of
    /// its target.
    pub path: Option<LineInput>,
    /// The focus.
    pub focus: Focus,
    /// Folded groups, by name.
    pub folded: Vec<String>,
    /// The wheel's offset (rows); `None` follows the focus.
    pub scroll: Option<usize>,
    /// The last good preview and where each argument came from.
    pub preview: Option<(Preview, Vec<Source>)>,
    /// What blocks `Save` and `Once` now.
    pub problems: Vec<Problem>,
    /// The fields' area as last drawn (width, rows), from the frame's
    /// layout notes (the wheel scrolls from where the view is).
    pub view: (u16, u16),
}

/// One row of the fields' area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// `Start in`'s header (F3).
    PathHeader,
    /// The folder the run starts in (F3).
    Path,
    /// Group `n`'s header ([`hexe_core::actions::OptionSet::groups`]).
    Header(usize),
    /// Fields packed left to right.
    Fields(Vec<Placed>),
    /// `Raw arguments`' header.
    RawHeader,
    /// `Raw arguments`' input.
    Raw,
}

/// A field placed on a row: its x (from the area's left), its label's
/// and its box's cells (the `↺` follows the box).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
    /// The option.
    pub field: usize,
    /// Cells from the area's left.
    pub x: u16,
    /// The label's cells (a checkbox: after the box).
    pub label: u16,
    /// The box's cells, brackets included.
    pub boxed: u16,
}

/// Cells before a row's first field (the `▎` mark and a space).
pub const GUTTER: u16 = 2;
/// Cells between two fields on a row.
pub const GAP: u16 = 3;
/// Cells of the `↺` after a box (a space and the glyph), always kept.
pub const RESET_CELLS: u16 = 2;

/// What the dialog opens with.
#[derive(Debug)]
pub struct EditSetup {
    /// The run being confirmed.
    pub prepared: Box<PreparedAction>,
    /// The definition.
    pub def: Arc<ActionDef>,
    /// The configured wordlists.
    pub wordlists: Vec<WordlistInfo>,
    /// The job root.
    pub job_root: PathBuf,
}

impl EditCommand {
    /// The text field with the keys.
    pub fn text_field(&mut self) -> Option<crate::ui::roles::field::TextField<'_>> {
        use crate::ui::roles::field::{help, TextField};
        match self.focus {
            Focus::Path => self.path.as_mut().map(TextField::from),
            Focus::Raw => Some(TextField::new(&mut self.raw, help::ARGS)),
            Focus::Field(i) => self
                .fields
                .get_mut(i)
                .and_then(|f| f.input.as_mut())
                .map(TextField::from),
            Focus::Button(_) => None,
        }
    }

    /// The dialog on the run's command, or `None` when the action has no
    /// options or its command cannot be read back into them (the list
    /// editor opens instead).
    pub fn new(setup: EditSetup) -> Option<Self> {
        let EditSetup {
            prepared,
            def,
            mut wordlists,
            job_root,
        } = setup;
        if def.options.is_empty() {
            return None;
        }
        // The run's own list is always a choice, even when the run
        // context did not list it.
        if let Some((name, path)) = prepared.wordlist() {
            if !wordlists.iter().any(|w| w.name == name) {
                wordlists.insert(
                    0,
                    WordlistInfo {
                        name: name.to_owned(),
                        path: PathBuf::from(path),
                        problem: None,
                        lines: None,
                    },
                );
            }
        }
        let label = prepared.label().to_owned();
        let target = prepared.target_label().to_owned();
        // F3: a run started from a folder edits its folder too.
        let path = (prepared.options().path.is_some() && prepared.uses_path())
            .then(|| LineInput::new(prepared.run_path()));
        let mut e = Self::with_base(
            Base::Action { prepared, def },
            label,
            target,
            wordlists,
            job_root,
        )?;
        if path.is_some() {
            e.path = path;
            e.focus = Focus::Path;
            e.recompute();
        }
        Some(e)
    }

    /// The dialog on a form's run (PT-G2.3: Run a tool, Scan with nmap),
    /// or `None` when its tool has no options or the command cannot be
    /// read back into them.
    pub fn for_form(run: FormRun) -> Option<Self> {
        if run.form.options.is_empty() {
            return None;
        }
        let label = run.label().to_owned();
        let target = run.target_label();
        Self::with_base(
            Base::Form(Box::new(run)),
            label,
            target,
            Vec::new(),
            PathBuf::new(),
        )
    }

    fn with_base(
        base: Base,
        label: String,
        target: String,
        wordlists: Vec<WordlistInfo>,
        job_root: PathBuf,
    ) -> Option<Self> {
        let options = base.options();
        let back = options.read_back(base.args_text())?;
        let run_list = base.wordlist().map(|(n, _)| n.to_owned());
        let fields = options
            .options
            .iter()
            .zip(back.values)
            .map(|(o, v)| {
                let v = match (&o.kind, run_list.as_ref()) {
                    (OptionKind::Path, Some(name)) => OptionValue::Text(name.clone()),
                    _ => v,
                };
                let input = o.kind.is_typed().then(|| match &v {
                    OptionValue::Text(t) => LineInput::new(t),
                    _ => LineInput::default(),
                });
                Field { value: v, input }
            })
            .collect();
        let first = options
            .options
            .iter()
            .position(|_| true)
            .map_or(Focus::Raw, Focus::Field);
        let mut e = Self {
            label,
            target,
            base,
            wordlists,
            job_root,
            fields,
            raw: LineInput::new(&join_words(&back.raw)),
            path: None,
            focus: first,
            folded: Vec::new(),
            scroll: None,
            preview: None,
            problems: Vec::new(),
            view: (0, 0),
        };
        e.recompute();
        Some(e)
    }

    /// The fields' definitions.
    pub fn options(&self) -> &OptionSet {
        self.base.options()
    }

    /// The service action's definition (`None`: a form's run).
    #[cfg_attr(not(test), allow(dead_code))] // the G2 tests read it
    pub fn action_def(&self) -> Option<&Arc<ActionDef>> {
        match &self.base {
            Base::Action { def, .. } => Some(def),
            Base::Form(_) => None,
        }
    }

    /// The form's run (`None`: a service action's).
    pub fn form_run(&self) -> Option<&FormRun> {
        match &self.base {
            Base::Form(run) => Some(run),
            Base::Action { .. } => None,
        }
    }

    /// Whether `Save for project` is offered (a service action's run).
    pub fn can_save(&self) -> bool {
        matches!(self.base, Base::Action { .. })
    }

    /// The folder the run starts in as typed (F3; `None`: not started
    /// from a folder).
    pub fn path_value(&self) -> Option<String> {
        self.path.as_ref().map(|p| p.text().to_owned())
    }

    /// The help line when no field has help to show.
    pub fn keys(&self) -> &'static str {
        if self.can_save() {
            KEYS
        } else {
            KEYS_ONCE
        }
    }

    /// The buttons shown, in row order.
    pub fn buttons(&self) -> Vec<Button> {
        Button::ALL
            .into_iter()
            .filter(|b| *b != Button::Save || self.can_save())
            .collect()
    }

    /// The fields' rows at `width` cells: per group (folded ones only
    /// their header), its fields packed left to right, wrapping when the
    /// next does not fit; then Raw.
    pub fn rows(&self, width: u16) -> Vec<Row> {
        let mut out: Vec<Row> = Vec::new();
        if self.path.is_some() {
            out.push(Row::PathHeader);
            out.push(Row::Path);
        }
        for (g, name) in self.options().groups().into_iter().enumerate() {
            out.push(Row::Header(g));
            if self.folded.iter().any(|f| f == name) {
                continue;
            }
            let mut row: Vec<Placed> = Vec::new();
            let mut x = GUTTER;
            for (i, o) in self.options().options.iter().enumerate() {
                if o.group != name {
                    continue;
                }
                let label = u16::try_from(crate::tools::proxy::columns::cells(&o.label))
                    .unwrap_or(u16::MAX);
                let boxed = match o.kind {
                    OptionKind::Bool => 3,
                    OptionKind::Enum(_) | OptionKind::Path => o.width.saturating_add(4),
                    _ => o.width.saturating_add(2),
                };
                let room = width.saturating_sub(GUTTER + RESET_CELLS + 1);
                let (label, boxed) = if label + 1 + boxed > room {
                    let boxed = boxed.min(room / 2).max(3);
                    (label.min(room.saturating_sub(boxed + 1)), boxed)
                } else {
                    (label, boxed)
                };
                let need = label + 1 + boxed + RESET_CELLS;
                if !row.is_empty() && x + need > width {
                    out.push(Row::Fields(std::mem::take(&mut row)));
                    x = GUTTER;
                }
                row.push(Placed {
                    field: i,
                    x,
                    label,
                    boxed,
                });
                x += need + GAP;
            }
            if !row.is_empty() {
                out.push(Row::Fields(row));
            }
        }
        out.push(Row::RawHeader);
        out.push(Row::Raw);
        out
    }

    /// The row the focus is on (buttons: the last).
    fn focus_row(&self, rows: &[Row]) -> usize {
        let last = rows.len().saturating_sub(1);
        match self.focus {
            Focus::Field(i) => rows
                .iter()
                .position(|r| matches!(r, Row::Fields(p) if p.iter().any(|p| p.field == i)))
                .unwrap_or(0),
            Focus::Path => rows
                .iter()
                .position(|r| matches!(r, Row::Path))
                .unwrap_or(0),
            Focus::Raw | Focus::Button(_) => last,
        }
    }

    /// The first row shown in `view` rows at `width` cells: the wheel's
    /// offset, else just enough to show the focus.
    pub fn offset(&self, width: u16, view: u16) -> usize {
        let rows = self.rows(width);
        let view = usize::from(view.max(1));
        let max = rows.len().saturating_sub(view);
        if let Some(s) = self.scroll {
            return s.min(max);
        }
        // Following the focus from the top: the focused row is the last
        // one shown once it is below the view.
        (self.focus_row(&rows) + 1).saturating_sub(view).min(max)
    }

    /// The fields' area as drawn (from the frame's layout notes): true if
    /// it changed.
    pub fn set_view(&mut self, width: u16, rows: u16) -> bool {
        let changed = self.view != (width, rows);
        self.view = (width, rows);
        changed
    }

    /// The option count (the Raw field's click index).
    pub fn option_count(&self) -> usize {
        self.fields.len()
    }

    /// The values as they stand.
    pub fn values(&self) -> Vec<OptionValue> {
        self.fields.iter().map(|f| f.value.clone()).collect()
    }

    /// Whether field `i` differs from its option's default.
    pub fn changed(&self, i: usize) -> bool {
        match (self.fields.get(i), self.options().options.get(i)) {
            (Some(f), Some(o)) => f.value != o.default,
            _ => false,
        }
    }

    /// The `[wordlists]` entry named `name`.
    fn wordlist(&self, name: &str) -> Option<&WordlistInfo> {
        self.wordlists.iter().find(|w| w.name == name)
    }

    /// What field `i`'s value shows (choices and wordlists; typed fields
    /// show their input).
    pub fn shown_value(&self, i: usize) -> String {
        let (Some(f), Some(o)) = (self.fields.get(i), self.options().options.get(i)) else {
            return String::new();
        };
        match (&o.kind, &f.value) {
            (OptionKind::Bool, OptionValue::Bool(b)) => if *b { "x" } else { " " }.to_owned(),
            (OptionKind::Enum(values), OptionValue::Choice(k)) => {
                values.get(*k).map(|v| v.label.clone()).unwrap_or_default()
            }
            (OptionKind::Path, OptionValue::Text(name)) => self.wordlist_label(name),
            (_, OptionValue::Text(t)) => t.clone(),
            _ => String::new(),
        }
    }

    /// `common (4.7k lines)`, or the name with why it cannot be used.
    pub fn wordlist_label(&self, name: &str) -> String {
        match self.wordlist(name) {
            Some(w) => match (w.problem, w.lines) {
                (Some(why), _) => format!("{name} ({why})"),
                (None, Some(n)) => format!("{name} ({} lines)", short_count(n)),
                (None, None) => name.to_owned(),
            },
            None => format!("{name} (not configured)"),
        }
    }

    /// The choices of option `i`'s menu: label, checked.
    pub fn choices(&self, i: usize) -> Vec<(String, bool, bool)> {
        let (Some(f), Some(o)) = (self.fields.get(i), self.options().options.get(i)) else {
            return Vec::new();
        };
        match (&o.kind, &f.value) {
            (OptionKind::Enum(values), OptionValue::Choice(k)) => values
                .iter()
                .enumerate()
                .map(|(n, v)| (v.label.clone(), n == *k, true))
                .collect(),
            (OptionKind::Path, OptionValue::Text(name)) => self
                .wordlists
                .iter()
                .map(|w| {
                    (
                        self.wordlist_label(&w.name),
                        w.name == *name,
                        w.problem.is_none(),
                    )
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The menu of option `i`'s choices (an enum's values, the
    /// wordlists): each row picks one (`TargetCmd::EditPick`).
    pub fn choices_menu(&self, i: usize) -> crate::menu::Menu {
        let entries: Vec<crate::menu::Entry> = self
            .choices(i)
            .into_iter()
            .enumerate()
            .filter_map(|(k, (label, checked, usable))| {
                let k = u16::try_from(k).ok()?;
                let item = crate::menu::Item::new(Action::Target(TargetCmd::EditPick(k)))
                    .label(crate::ui::escape::escaped_text(&label))
                    .checked(checked);
                Some(if usable {
                    item.into()
                } else {
                    item.disabled_explained("not usable").into()
                })
            })
            .collect();
        let mut m = crate::menu::Menu::new(entries);
        m.select_first();
        m
    }

    /// The fields shown (not in a folded group), in focus order.
    fn visible_fields(&self) -> Vec<usize> {
        self.base
            .options()
            .options
            .iter()
            .enumerate()
            .filter(|(_, o)| !self.folded.contains(&o.group))
            .map(|(i, _)| i)
            .collect()
    }

    /// The focus order: visible fields, Raw, the buttons.
    fn order(&self) -> Vec<Focus> {
        self.path
            .iter()
            .map(|_| Focus::Path)
            .chain(self.visible_fields().into_iter().map(Focus::Field))
            .chain(std::iter::once(Focus::Raw))
            .chain(self.buttons().into_iter().map(Focus::Button))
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
            self.set_focus(*f);
        }
    }

    /// Moves the focus (leaving Raw reads its words back into fields).
    pub fn set_focus(&mut self, to: Focus) {
        if self.focus == Focus::Raw && to != Focus::Raw {
            self.reread_raw();
        }
        if let Focus::Field(i) = to {
            if let Some(group) = self.options().options.get(i).map(|o| o.group.clone()) {
                self.folded.retain(|g| *g != group);
            }
        }
        self.focus = to;
        self.scroll = None;
    }

    /// The group of the focused field (`None` on Raw or a button).
    fn focused_group(&self) -> Option<&str> {
        match self.focus {
            Focus::Field(i) => self.options().options.get(i).map(|o| o.group.as_str()),
            _ => None,
        }
    }

    /// The first field of each group, in order, then Raw.
    fn group_starts(&self) -> Vec<Focus> {
        let mut out: Vec<Focus> = Vec::new();
        for g in self.options().groups() {
            if let Some(i) = self.options().options.iter().position(|o| o.group == g) {
                out.push(Focus::Field(i));
            }
        }
        out.push(Focus::Raw);
        out
    }

    fn step_group(&mut self, forward: bool) {
        let starts = self.group_starts();
        let n = starts.len();
        let current = match self.focus {
            Focus::Field(_) => {
                let g = self.focused_group().map(str::to_owned);
                starts.iter().position(|s| match s {
                    Focus::Field(k) => {
                        self.options().options.get(*k).map(|o| &o.group) == g.as_ref()
                    }
                    _ => false,
                })
            }
            Focus::Raw => Some(n.saturating_sub(1)),
            Focus::Path | Focus::Button(_) => None,
        };
        let next = match (current, forward) {
            (Some(c), true) => (c + 1) % n,
            (Some(c), false) => (c + n - 1) % n,
            (None, true) => 0,
            (None, false) => n.saturating_sub(1),
        };
        if let Some(f) = starts.get(next) {
            self.set_focus(*f);
        }
    }

    /// Folds or unfolds group `name`; a fold moves the focus out of it.
    pub fn toggle_fold(&mut self, name: &str) {
        if let Some(at) = self.folded.iter().position(|g| g == name) {
            self.folded.remove(at);
            return;
        }
        self.folded.push(name.to_owned());
        let inside = self.focused_group() == Some(name);
        if inside {
            let next = self
                .order()
                .into_iter()
                .find(|f| match f {
                    Focus::Field(k) => {
                        self.options().options.get(*k).map(|o| o.group.as_str()) != Some(name)
                    }
                    _ => true,
                })
                .unwrap_or(Focus::Raw);
            self.focus = next;
        }
        self.scroll = None;
    }

    /// Field `i` back to its default.
    pub fn reset_field(&mut self, i: usize) {
        let Some(o) = self.options().options.get(i) else {
            return;
        };
        let default = o.default.clone();
        if let Some(f) = self.fields.get_mut(i) {
            if let (Some(input), OptionValue::Text(t)) = (f.input.as_mut(), &default) {
                *input = LineInput::new(t);
            }
            f.value = default;
        }
        self.recompute();
    }

    /// Sets option `i`'s choice `k` (an enum's value, a wordlist).
    pub fn pick(&mut self, i: usize, k: usize) {
        let value = match self.options().options.get(i).map(|o| &o.kind) {
            Some(OptionKind::Enum(values)) if k < values.len() => OptionValue::Choice(k),
            Some(OptionKind::Path) => match self.wordlists.get(k) {
                Some(w) if w.problem.is_none() => OptionValue::Text(w.name.clone()),
                _ => return,
            },
            _ => return,
        };
        if let Some(f) = self.fields.get_mut(i) {
            f.value = value;
        }
        self.recompute();
    }

    /// Steps option `i`'s choice by one (`←`/`→`).
    fn cycle(&mut self, i: usize, forward: bool) {
        let choices = self.choices(i);
        let n = choices.len();
        if n == 0 {
            return;
        }
        let at = choices.iter().position(|c| c.1).unwrap_or(0);
        for step in 1..=n {
            let k = if forward {
                (at + step) % n
            } else {
                (at + n * step - step) % n
            };
            if choices.get(k).is_some_and(|c| c.2) {
                self.pick(i, k);
                return;
            }
        }
    }

    /// Flips a checkbox.
    fn toggle(&mut self, i: usize) {
        if let Some(f) = self.fields.get_mut(i) {
            if let OptionValue::Bool(b) = f.value {
                f.value = OptionValue::Bool(!b);
            }
        }
        self.recompute();
    }

    /// The raw words, if they split.
    fn raw_words(&self) -> Result<Vec<String>, String> {
        split_words(self.raw.text()).map_err(|e| e.0)
    }

    /// Reads Raw's words back into the fields (`-t 50` typed there moves
    /// to Threads); what no option claims stays, verbatim.
    fn reread_raw(&mut self) {
        let Ok(raw) = self.raw_words() else { return };
        if raw.is_empty() {
            return;
        }
        let (claimed, rest) = self.options().claim(&raw);
        if rest.len() == raw.len() {
            return;
        }
        for ((f, v), o) in self
            .fields
            .iter_mut()
            .zip(claimed)
            .zip(&self.base.options().options)
        {
            let Some(v) = v else { continue };
            if o.kind == OptionKind::Path {
                continue;
            }
            if let (Some(input), OptionValue::Text(t)) = (f.input.as_mut(), &v) {
                *input = LineInput::new(t);
            }
            f.value = v;
        }
        self.raw = LineInput::new(&join_words(&rest));
        self.recompute();
    }

    /// The wordlist picked (`None`: the definition's own one is kept).
    fn picked_wordlist(&self) -> Option<(String, Option<String>)> {
        self.base
            .options()
            .options
            .iter()
            .zip(&self.fields)
            .find(|(o, _)| o.kind == OptionKind::Path)
            .and_then(|(_, f)| match &f.value {
                OptionValue::Text(n) => Some((
                    n.clone(),
                    self.wordlist(n).map(|w| w.path.display().to_string()),
                )),
                _ => None,
            })
    }

    /// Checks every field and the whole command, and renders the preview.
    pub fn recompute(&mut self) {
        let mut problems: Vec<Problem> = Vec::new();
        for (i, (o, f)) in self
            .base
            .options()
            .options
            .iter()
            .zip(&self.fields)
            .enumerate()
        {
            if let Err(why) = o.check(&f.value) {
                problems.push(Problem {
                    at: Some(Focus::Field(i)),
                    message: format!("{}: {why}", o.label),
                });
            }
        }
        let raw = match self.raw_words() {
            Ok(r) => r,
            Err(why) => {
                problems.push(Problem {
                    at: Some(Focus::Raw),
                    message: format!("Raw arguments: {why}"),
                });
                Vec::new()
            }
        };
        let from = self.path_value();
        if let Some(p) = &from {
            if let Err(why) = hexe_core::actions::valid_run_path(p) {
                problems.push(Problem {
                    at: Some(Focus::Path),
                    message: format!("{PATH_LABEL}: {why}"),
                });
            }
        }
        let picked = self.picked_wordlist();
        if let Some((name, path)) = &picked {
            let path_field = self
                .base
                .options()
                .options
                .iter()
                .position(|o| o.kind == OptionKind::Path)
                .map(Focus::Field);
            match (self.wordlist(name).and_then(|w| w.problem), path) {
                (Some(why), _) => problems.push(Problem {
                    at: path_field,
                    message: format!("List: {name} cannot be used: {why}"),
                }),
                (None, None) => problems.push(Problem {
                    at: path_field,
                    message: format!("List: {name} is not in [wordlists]"),
                }),
                _ => {}
            }
        }
        if problems.is_empty() {
            let a = self.options().assemble(&self.values(), &raw);
            let wl = picked
                .as_ref()
                .and_then(|(n, p)| p.as_ref().map(|p| (n.as_str(), p.as_str())));
            match self
                .base
                .preview(&a.args, wl, from.as_deref(), &self.job_root)
            {
                Ok(p) => self.preview = Some((p, a.sources)),
                Err(e) => {
                    let source = e.index.and_then(|i| a.sources.get(i).copied());
                    let (at, label) = match source {
                        Some(Source::Option(k)) => (
                            Some(Focus::Field(k)),
                            self.options().options.get(k).map(|o| o.label.clone()),
                        ),
                        Some(Source::Raw(_)) => (Some(Focus::Raw), Some("Raw arguments".into())),
                        _ => (None, None),
                    };
                    problems.push(Problem {
                        at,
                        message: match label {
                            Some(l) => format!("{l}: {}", e.message),
                            None => e.message,
                        },
                    });
                }
            }
        }
        self.problems = problems;
    }

    /// The assembled template as it stands (no check).
    pub fn args(&self) -> Vec<String> {
        let raw = self.raw_words().unwrap_or_default();
        self.options().assemble(&self.values(), &raw).args
    }

    /// The source of argument `n` of the shown preview.
    pub fn source_of(&self, arg: usize) -> Option<Source> {
        self.preview.as_ref().and_then(|(_, s)| s.get(arg).copied())
    }

    /// The focus a source puts the caret on (a preview word's click).
    pub fn focus_of(&self, source: Source) -> Option<Focus> {
        match source {
            Source::Option(k) => Some(Focus::Field(k)),
            Source::Raw(_) => Some(Focus::Raw),
            Source::Fixed => None,
        }
    }

    /// `Save for project` or `Once`: the command, or the first problem
    /// focused.
    fn finish(&mut self, once: bool) -> Outcome {
        if self.focus == Focus::Raw {
            self.reread_raw();
        }
        self.recompute();
        if let Some(p) = self.problems.first() {
            if let Some(at) = p.at {
                self.set_focus(at);
            }
            return Outcome::Open;
        }
        let args = self.args();
        // Only a list other than the run's is sent (a per-run choice).
        let run_list = self.base.wordlist().map(|(n, _)| n.to_owned());
        let wordlist = self
            .picked_wordlist()
            .map(|(n, _)| n)
            .filter(|n| Some(n) != run_list.as_ref());
        let own = self.base.default_args();
        // A form's run has nothing to save: Save is Once (PT-G2.3).
        if once || !self.can_save() {
            Outcome::Once(args, wordlist)
        } else if args == own {
            Outcome::Save(None, wordlist)
        } else {
            Outcome::Save(Some(args), wordlist)
        }
    }

    /// Presses `b`.
    pub fn press(&mut self, b: Button) -> Outcome {
        match b {
            Button::Reset => Outcome::Reset,
            Button::Save => self.finish(false),
            Button::Once => self.finish(true),
            Button::Cancel => Outcome::Cancel,
        }
    }

    /// The wheel: `delta` rows (a positive one scrolls down), from where
    /// the view is.
    pub fn scroll_by(&mut self, delta: i32) {
        let (width, rows) = self.view;
        let at = self.offset(width, rows);
        let max = self
            .rows(width)
            .len()
            .saturating_sub(usize::from(rows.max(1)));
        let next = if delta < 0 {
            at.saturating_sub(delta.unsigned_abs() as usize)
        } else {
            at.saturating_add(delta.unsigned_abs() as usize)
        };
        self.scroll = Some(next.min(max));
    }

    /// A click on field `n` (`n` = the option count: Raw; one more:
    /// the folder, F3).
    fn click(&mut self, n: usize) -> Outcome {
        if n > self.fields.len() && self.path.is_some() {
            self.set_focus(Focus::Path);
            return Outcome::Open;
        }
        if n >= self.fields.len() {
            self.set_focus(Focus::Raw);
            return Outcome::Open;
        }
        self.set_focus(Focus::Field(n));
        match self.options().options.get(n).map(|o| &o.kind) {
            Some(OptionKind::Bool) => self.toggle(n),
            Some(OptionKind::Enum(_) | OptionKind::Path) => return Outcome::Menu(n),
            _ => {}
        }
        Outcome::Open
    }

    /// Handles a key or click while open.
    pub fn handle(&mut self, action: &Action) -> Outcome {
        if let Action::Target(cmd) = action {
            return match *cmd {
                TargetCmd::EditApply => self.finish(false),
                TargetCmd::EditOnce => self.finish(true),
                TargetCmd::EditResetAll => Outcome::Reset,
                TargetCmd::EditCancel => Outcome::Cancel,
                TargetCmd::EditResetField => {
                    if let Focus::Field(i) = self.focus {
                        self.reset_field(i);
                    }
                    Outcome::Open
                }
                TargetCmd::EditNextGroup => {
                    self.step_group(true);
                    Outcome::Open
                }
                TargetCmd::EditPrevGroup => {
                    self.step_group(false);
                    Outcome::Open
                }
                TargetCmd::EditFoldGroup => {
                    if let Some(g) = self.focused_group().map(str::to_owned) {
                        self.toggle_fold(&g);
                    }
                    Outcome::Open
                }
                TargetCmd::EditFocusRaw => {
                    self.set_focus(Focus::Raw);
                    Outcome::Open
                }
                TargetCmd::EditClick(n) => self.click(usize::from(n)),
                TargetCmd::EditFoldAt(g) => {
                    if let Some(name) = self.options().groups().get(usize::from(g)) {
                        let name = (*name).to_owned();
                        self.toggle_fold(&name);
                    }
                    Outcome::Open
                }
                TargetCmd::EditResetAt(n) => {
                    self.reset_field(usize::from(n));
                    Outcome::Open
                }
                TargetCmd::EditPick(k) => {
                    if let Focus::Field(i) = self.focus {
                        self.pick(i, usize::from(k));
                    }
                    Outcome::Open
                }
                _ => Outcome::Open,
            };
        }
        match action {
            Action::Cancel => return Outcome::Cancel,
            Action::FocusNext => {
                self.step(true);
                return Outcome::Open;
            }
            Action::FocusPrev => {
                self.step(false);
                return Outcome::Open;
            }
            _ => {}
        }
        let key = match action {
            Action::Key(c) if !c.mods.ctrl && !c.mods.alt && !c.mods.super_ => Some(c.key),
            _ => None,
        };
        match key {
            Some(Key::Esc) => return Outcome::Cancel,
            Some(Key::Tab | Key::Down) => {
                self.step(true);
                return Outcome::Open;
            }
            Some(Key::BackTab | Key::Up) => {
                self.step(false);
                return Outcome::Open;
            }
            _ => {}
        }
        let enter = matches!(action, Action::Confirm) || key == Some(Key::Enter);
        match self.focus {
            Focus::Button(b) => {
                if enter || key == Some(Key::Char(' ')) {
                    return self.press(b);
                }
                match key {
                    Some(Key::Left) => self.step(false),
                    Some(Key::Right) => self.step(true),
                    Some(Key::Char(c)) => {
                        if let Some(b) = self.buttons().into_iter().find(|b| b.key() == c) {
                            return self.press(b);
                        }
                    }
                    _ => {}
                }
                Outcome::Open
            }
            Focus::Path => {
                if enter {
                    self.step(true);
                    return Outcome::Open;
                }
                let Some(input) = self.path.as_mut() else {
                    return Outcome::Open;
                };
                match input.handle(action) {
                    InputOutcome::Commit => self.step(true),
                    InputOutcome::Cancel => return Outcome::Cancel,
                    InputOutcome::Edited => self.recompute(),
                    InputOutcome::Ignored => {}
                }
                Outcome::Open
            }
            Focus::Raw => {
                if enter {
                    return self.finish(false);
                }
                match self.raw.handle(action) {
                    InputOutcome::Commit => self.finish(false),
                    InputOutcome::Cancel => Outcome::Cancel,
                    InputOutcome::Edited => {
                        self.recompute();
                        Outcome::Open
                    }
                    InputOutcome::Ignored => Outcome::Open,
                }
            }
            Focus::Field(i) => {
                let kind = self.options().options.get(i).map(|o| o.kind.clone());
                if enter {
                    self.step(true);
                    return Outcome::Open;
                }
                match kind {
                    Some(OptionKind::Bool) => match key {
                        Some(Key::Char(' ')) => self.toggle(i),
                        Some(Key::Char(c)) => {
                            if let Some(b) = self.buttons().into_iter().find(|b| b.key() == c) {
                                return self.press(b);
                            }
                        }
                        _ => {}
                    },
                    Some(OptionKind::Enum(_) | OptionKind::Path) => match key {
                        Some(Key::Char(' ')) => return Outcome::Menu(i),
                        Some(Key::Left) => self.cycle(i, false),
                        Some(Key::Right) => self.cycle(i, true),
                        Some(Key::Char(c)) => {
                            if let Some(b) = self.buttons().into_iter().find(|b| b.key() == c) {
                                return self.press(b);
                            }
                        }
                        _ => {}
                    },
                    Some(_) => {
                        let Some(field) = self.fields.get_mut(i) else {
                            return Outcome::Open;
                        };
                        let Some(input) = field.input.as_mut() else {
                            return Outcome::Open;
                        };
                        match input.handle(action) {
                            InputOutcome::Commit => self.step(true),
                            InputOutcome::Cancel => return Outcome::Cancel,
                            InputOutcome::Edited => {
                                field.value = OptionValue::Text(input.text().to_owned());
                                self.recompute();
                            }
                            InputOutcome::Ignored => {}
                        }
                    }
                    None => {}
                }
                Outcome::Open
            }
        }
    }
}

/// A dialog on a prepared run of action `id` (a built-in) against
/// `www.example` (192.0.2.10) port `port`, `tool` installed at
/// `/usr/bin/<tool>`, wordlist `common` (4746 lines) at a SecLists path:
/// for tests and the tutorial test.
#[cfg(test)]
pub(crate) fn example(id: &str, port: u16, tls: bool) -> EditCommand {
    use std::collections::BTreeMap;
    use std::time::SystemTime;

    use hexe_core::actions::{
        ActionRegistry, Availability, CredEnv, PrepareEnv, RunOptions, TrustedActions,
    };
    use hexe_core::assets::{
        Host, HostId, Hostname, HostnameSource, Proto, Service, ServiceId, Tunnel,
    };
    use hexe_core::tools::AlwaysAllow;

    let host = Host {
        id: HostId(1),
        addresses: vec!["192.0.2.10".parse().unwrap()],
        mac: None,
        hostnames: vec![Hostname {
            name: "www.example".into(),
            source: HostnameSource::User,
            validated: true,
        }],
        os: None,
        os_accuracy: None,
        os_cpe: Vec::new(),
        state: "up".into(),
        scripts: Vec::new(),
        first_seen: SystemTime::UNIX_EPOCH,
        last_seen: SystemTime::UNIX_EPOCH,
        last_import: None,
        notes: String::new(),
    };
    let reg = ActionRegistry::builtin().unwrap();
    let def = Arc::clone(reg.get(id).unwrap());
    let service = Service {
        source: None,
        id: ServiceId(7),
        host_id: HostId(1),
        proto: Proto::Tcp,
        port,
        state: "open".into(),
        name: def
            .matcher
            .services
            .first()
            .map(|s| s.trim_end_matches('*').to_owned()),
        product: None,
        version: None,
        extrainfo: None,
        ostype: None,
        tunnel: tls.then_some(Tunnel::Ssl),
        cpe: Vec::new(),
        scripts: Vec::new(),
        first_seen: SystemTime::UNIX_EPOCH,
        last_seen: SystemTime::UNIX_EPOCH,
        last_import: None,
        seen_in_last_import: true,
    };
    let mut tools = BTreeMap::new();
    tools.insert(
        def.tool.clone(),
        Availability::Present {
            path: PathBuf::from(format!("/usr/bin/{}", def.tool)),
            version: None,
        },
    );
    let common = PathBuf::from("/usr/share/seclists/Discovery/Web-Content/common.txt");
    let raft =
        PathBuf::from("/usr/share/seclists/Discovery/Web-Content/raft-small-directories.txt");
    let mut lists = BTreeMap::new();
    lists.insert("common".to_owned(), common.clone());
    lists.insert("raft-small-directories".to_owned(), raft.clone());
    let trusted = TrustedActions::new();
    let env = PrepareEnv {
        session: None,
        policy: &AlwaysAllow,
        tools: &tools,
        wordlists: &lists,
        wordlist_problems: &BTreeMap::new(),
        trusted: &trusted,
        creds: CredEnv::NONE,
    };
    let prepared = reg
        .prepare_with(id, &host, &service, &env, &RunOptions::default())
        .unwrap();
    EditCommand::new(EditSetup {
        prepared: Box::new(prepared),
        def,
        wordlists: vec![
            WordlistInfo {
                name: "common".into(),
                path: common,
                problem: None,
                lines: Some(4746),
            },
            WordlistInfo {
                name: "raft-small-directories".into(),
                path: raft,
                problem: None,
                lines: Some(20_115),
            },
        ],
        job_root: PathBuf::from("/tmp"),
    })
    .unwrap()
}

/// Opens [`example`]'s ffuf dialog on `t` (the tutorial's headless test).
#[cfg(test)]
pub(crate) fn open_example(t: &mut super::Target) {
    t.modal = Some(super::Modal::Edit(Box::new(example(
        "http.ffuf.common",
        443,
        true,
    ))));
}

/// Closes whatever modal `t` has open (the tutorial's headless test).
#[cfg(test)]
pub(crate) fn close_modal(t: &mut super::Target) {
    t.modal = None;
}
