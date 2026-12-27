//! The Quick Cast forms (QC2), hosted app-level next to the Quick Cast menu
//! so every request surface gets them: **New Cast from file…** (a path
//! prompt with an optional `Save as` name) and **New Cast…** (the
//! configurator: name, payload kind and its parameters, insert mode,
//! encoding and encode chain, where to save). Both fire at the selection
//! the menu captured ([`QuickCastSource`]).
//!
//! The form only holds and validates what is typed; it builds a core
//! [`Cast`] (operator-typed paths: [`FileTrust::Operator`], absolute only,
//! no I/O here) and the app runs and saves it. The live preview line is
//! computed on every edit from the core Cast, never in the render path,
//! and never reads a file. Rendering is `crate::ui::cast_form`.

use std::path::{Path, PathBuf};

use hexe_core::cast::{
    slug, BaseSpec, Cast, CastError, CastSpec, EncodingChoice, FileTrust, InsertMode, OptionsSpec,
    PayloadSpec, SaveDest,
};
use hexe_core::ritual::PayloadCount;
use hexe_core::transmuter::Transform;

use super::QuickCastSource;
use crate::action::Action;
use crate::engine::RequestId;
use crate::keymap::chord::Key;
use crate::keymap::Mods;
use crate::tools::recast::input::{InputOutcome, LineInput};

/// The form's default name: selected, so typing replaces it.
pub const DEFAULT_NAME: &str = "New Cast";

/// A mouse click inside a form (its hit regions carry these).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CastFormClick {
    /// Focus the field at this index of [`Field::ALL`].
    Field(u8),
    /// Cycle that choice field back.
    Prev(u8),
    /// Cycle that choice field on.
    Next(u8),
    /// Add the candidate transform to the encode chain.
    Add,
    /// Remove the last transform of the encode chain.
    RemoveLast,
    /// `[ Run ]`.
    Run,
}

/// Which form it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormMode {
    /// New Cast from file…: a path and an optional save-as name.
    FromFile,
    /// New Cast…: the configurator.
    Build,
}

/// A field, in the order the configurator shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    /// From file: the wordlist path.
    Path,
    /// From file: save under this name (empty: run once).
    SaveAs,
    /// The Cast's name.
    Name,
    /// The payload kind (a choice).
    Kind,
    /// Bytes: first byte.
    BytesFrom,
    /// Bytes: last byte.
    BytesTo,
    /// Bytes: step.
    BytesStep,
    /// Numbers: first number.
    NumFrom,
    /// Numbers: last number.
    NumTo,
    /// Numbers: step.
    NumStep,
    /// Numbers: base (a choice).
    Base,
    /// Numbers: zero-pad width.
    Digits,
    /// Chars: the characters.
    Set,
    /// List: the items.
    Items,
    /// File: the wordlist path.
    File,
    /// Insert mode (a choice).
    Insert,
    /// Encoding (a choice).
    Encoding,
    /// The encode chain (a picker).
    Encode,
    /// Where to save (a choice).
    Save,
}

impl Field {
    /// Every field, the index [`CastFormClick::Field`] carries.
    pub const ALL: [Field; 19] = [
        Self::Path,
        Self::SaveAs,
        Self::Name,
        Self::Kind,
        Self::BytesFrom,
        Self::BytesTo,
        Self::BytesStep,
        Self::NumFrom,
        Self::NumTo,
        Self::NumStep,
        Self::Base,
        Self::Digits,
        Self::Set,
        Self::Items,
        Self::File,
        Self::Insert,
        Self::Encoding,
        Self::Encode,
        Self::Save,
    ];

    /// Index in [`Self::ALL`].
    pub fn index(self) -> u8 {
        let i = Self::ALL.iter().position(|f| *f == self).unwrap_or(0);
        u8::try_from(i).unwrap_or(0)
    }

    /// Field `i` of [`Self::ALL`].
    pub fn at(i: u8) -> Option<Self> {
        Self::ALL.get(usize::from(i)).copied()
    }

    /// The label in the form.
    pub fn label(self) -> &'static str {
        match self {
            Self::Path | Self::File => "File",
            Self::SaveAs => "Save as",
            Self::Name => "Name",
            Self::Kind => "Payloads",
            Self::BytesFrom | Self::NumFrom => "From",
            Self::BytesTo | Self::NumTo => "To",
            Self::BytesStep | Self::NumStep => "Step",
            Self::Base => "Base",
            Self::Digits => "Min digits",
            Self::Set => "Characters",
            Self::Items => "Items",
            Self::Insert => "Insert",
            Self::Encoding => "Encoding",
            Self::Encode => "Encode",
            Self::Save => "Save",
        }
    }

    /// True for a choice (‹ value ›) rather than a text field.
    pub fn is_choice(self) -> bool {
        matches!(
            self,
            Self::Kind | Self::Base | Self::Insert | Self::Encoding | Self::Save
        )
    }
}

/// The payload kinds the configurator offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Raw single bytes.
    Bytes,
    /// A number range.
    Numbers,
    /// One payload per character.
    Chars,
    /// A typed list.
    List,
    /// A wordlist file.
    File,
}

impl Kind {
    const ALL: [Kind; 5] = [
        Self::Bytes,
        Self::Numbers,
        Self::Chars,
        Self::List,
        Self::File,
    ];

    /// The TOML spelling, shown in the form.
    pub fn label(self) -> &'static str {
        match self {
            Self::Bytes => "bytes",
            Self::Numbers => "numbers",
            Self::Chars => "chars",
            Self::List => "list",
            Self::File => "file",
        }
    }

    /// This kind's parameter fields.
    fn fields(self) -> &'static [Field] {
        match self {
            Self::Bytes => &[Field::BytesFrom, Field::BytesTo, Field::BytesStep],
            Self::Numbers => &[
                Field::NumFrom,
                Field::NumTo,
                Field::NumStep,
                Field::Base,
                Field::Digits,
            ],
            Self::Chars => &[Field::Set],
            Self::List => &[Field::Items],
            Self::File => &[Field::File],
        }
    }
}

/// Where the configurator saves the Cast.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveTo {
    /// Run once, write nothing.
    No,
    /// `<config>/casts`.
    Config,
    /// `<project>/casts`.
    Project,
}

impl SaveTo {
    /// What the choice shows.
    pub fn label(self) -> &'static str {
        match self {
            Self::No => "don't save",
            Self::Config => "config",
            Self::Project => "project",
        }
    }

    /// The core destination, if any.
    pub fn dest(self) -> Option<SaveDest> {
        match self {
            Self::No => None,
            Self::Config => Some(SaveDest::User),
            Self::Project => Some(SaveDest::Project),
        }
    }
}

/// What the form waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waiting {
    /// The from-file existence check.
    File(RequestId),
    /// The save.
    Save(RequestId),
}

/// What feeding the form an action did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormOutcome {
    /// Run it (and save if asked).
    Submit,
    /// Close it.
    Cancel,
    /// Something changed (redraw).
    Edited,
    /// Not for the form.
    Ignored,
}

/// One open Quick Cast form. See the [module docs](self).
#[derive(Debug, Clone)]
pub struct CastForm {
    /// Which form.
    pub mode: FormMode,
    /// What it fires at (captured when the menu opened).
    pub source: QuickCastSource,
    /// The payload kind.
    pub kind: Kind,
    /// Numbers: base.
    pub base: BaseSpec,
    /// Insert mode.
    pub insert: InsertMode,
    /// Encoding.
    pub encoding: EncodingChoice,
    /// The encode chain, transform ids in order.
    pub encode: Vec<&'static str>,
    /// The candidate transform (index into [`Transform::CATALOG`]).
    pub pick: usize,
    /// Where to save.
    pub save: SaveTo,
    /// The text fields.
    inputs: Vec<(Field, LineInput)>,
    /// The focused field.
    pub focus: Field,
    /// The field that is wrong after a submit, and why.
    pub error: Option<(Field, String)>,
    /// A check or save in flight.
    pub waiting: Option<Waiting>,
    /// The live preview (`256 requests · first: %00 · last: %FF`), or the
    /// validation message.
    pub preview: Result<String, String>,
    /// The home directory, for `~` in paths.
    home: Option<PathBuf>,
    /// Shown in help: the user's casts folder (`~/.config/hexe/casts`).
    pub casts_dir: String,
    /// The configurator was prefilled from an Apprentice proposal (QC4):
    /// the title says so.
    pub proposed: bool,
    /// Run was asked for at least once: until then an incomplete form's
    /// preview is a muted prompt, not a warning (QC2 review U9).
    pub tried: bool,
}

// By what the form shows (the captured request is not compared): the
// overlay enum it lives in is `Eq`.
impl PartialEq for CastForm {
    fn eq(&self, other: &Self) -> bool {
        self.mode == other.mode
            && self.kind == other.kind
            && self.base == other.base
            && self.insert == other.insert
            && self.encoding == other.encoding
            && self.encode == other.encode
            && self.pick == other.pick
            && self.save == other.save
            && self.inputs == other.inputs
            && self.focus == other.focus
            && self.error == other.error
            && self.waiting == other.waiting
            && self.preview == other.preview
            && self.source.span == other.source.span
            && self.source.target == other.source.target
            && self.proposed == other.proposed
            && self.tried == other.tried
    }
}

impl Eq for CastForm {}

impl CastForm {
    /// The New Cast from file… prompt, prefilled with `last` (the path
    /// used last this session, selected so typing replaces it).
    pub fn from_file(
        source: QuickCastSource,
        last: Option<&str>,
        home: Option<PathBuf>,
        casts_dir: String,
    ) -> Self {
        let mut f = Self::blank(FormMode::FromFile, source, home, casts_dir);
        f.inputs = vec![
            (
                Field::Path,
                last.map_or_else(LineInput::default, LineInput::selected),
            ),
            (Field::SaveAs, LineInput::default()),
        ];
        f.focus = Field::Path;
        f.refresh();
        f
    }

    /// The New Cast… configurator, a byte sweep to start from.
    pub fn build(source: QuickCastSource, home: Option<PathBuf>, casts_dir: String) -> Self {
        let mut f = Self::blank(FormMode::Build, source, home, casts_dir);
        f.inputs = vec![
            (Field::Name, LineInput::selected(DEFAULT_NAME)),
            (Field::BytesFrom, LineInput::new("0x00")),
            (Field::BytesTo, LineInput::new("0xff")),
            (Field::BytesStep, LineInput::new("1")),
            (Field::NumFrom, LineInput::new("0")),
            (Field::NumTo, LineInput::new("100")),
            (Field::NumStep, LineInput::new("1")),
            (Field::Digits, LineInput::new("0")),
            (Field::Set, LineInput::default()),
            (Field::Items, LineInput::default()),
            (Field::File, LineInput::default()),
        ];
        f.focus = Field::Name;
        f.refresh();
        f
    }

    /// The configurator prefilled with `cast` (QC4: an Apprentice proposal
    /// the operator reviews): every field as the Cast has it, so editing
    /// and Run / Save are the configurator's own paths. The name field is
    /// focused; nothing runs until the operator submits.
    pub fn from_cast(
        cast: &Cast,
        source: QuickCastSource,
        home: Option<PathBuf>,
        casts_dir: String,
    ) -> Self {
        let mut f = Self::build(source, home, casts_dir);
        f.proposed = true;
        // A proposal that does not validate says so at once.
        f.tried = true;
        let spec = cast.spec();
        let mut set = |field: Field, text: String| {
            if let Some(i) = f.input_mut(field) {
                *i = LineInput::new(&text);
            }
        };
        set(Field::Name, spec.name.clone());
        let kind = match &spec.payloads {
            PayloadSpec::Bytes { from, to, step } => {
                set(Field::BytesFrom, format!("0x{from:02x}"));
                set(Field::BytesTo, format!("0x{to:02x}"));
                set(Field::BytesStep, step.to_string());
                Kind::Bytes
            }
            PayloadSpec::Numbers {
                from,
                to,
                step,
                min_digits,
                ..
            } => {
                set(Field::NumFrom, from.to_string());
                set(Field::NumTo, to.to_string());
                set(Field::NumStep, step.to_string());
                set(Field::Digits, min_digits.to_string());
                Kind::Numbers
            }
            PayloadSpec::Chars { set: chars } => {
                set(Field::Set, chars.clone());
                Kind::Chars
            }
            PayloadSpec::List { items } => {
                set(Field::Items, join_items(items));
                Kind::List
            }
            PayloadSpec::File { path } => {
                set(Field::File, path.clone());
                Kind::File
            }
        };
        f.kind = kind;
        if let PayloadSpec::Numbers { base, .. } = &spec.payloads {
            f.base = *base;
        }
        f.insert = spec.insert;
        f.encoding = spec.encoding;
        f.encode = cast.encode().iter().map(Transform::id).collect();
        f.focus = Field::Name;
        f.refresh();
        f
    }

    fn blank(
        mode: FormMode,
        source: QuickCastSource,
        home: Option<PathBuf>,
        casts_dir: String,
    ) -> Self {
        Self {
            mode,
            source,
            kind: Kind::Bytes,
            base: BaseSpec::Dec,
            insert: InsertMode::Replace,
            encoding: EncodingChoice::Context,
            encode: Vec::new(),
            pick: 0,
            save: SaveTo::No,
            inputs: Vec::new(),
            focus: Field::Name,
            error: None,
            waiting: None,
            preview: Ok(String::new()),
            home,
            casts_dir,
            proposed: false,
            tried: false,
        }
    }

    /// The title: what it is and where it fires.
    pub fn title(&self) -> String {
        let to = super::quick_cast::host_label(&self.source.target);
        match self.mode {
            FormMode::FromFile => format!("Quick Cast from file → {to}"),
            FormMode::Build if self.proposed => format!("Proposed Cast → {to}"),
            FormMode::Build => format!("New Cast → {to}"),
        }
    }

    /// The fields shown, in tab order.
    pub fn fields(&self) -> Vec<Field> {
        match self.mode {
            FormMode::FromFile => vec![Field::Path, Field::SaveAs],
            FormMode::Build => {
                let mut v = vec![Field::Name, Field::Kind];
                v.extend_from_slice(self.kind.fields());
                v.extend([Field::Insert, Field::Encoding, Field::Encode, Field::Save]);
                v
            }
        }
    }

    /// The text field with the keys.
    pub fn text_field(&mut self) -> Option<crate::ui::roles::field::TextField<'_>> {
        use crate::ui::roles::field::{help, TextField};
        let f = self.focus;
        let help = match f {
            Field::Path | Field::File => help::PATH,
            _ => help::LINE,
        };
        self.input_mut(f).map(|i| TextField::new(i, help))
    }

    /// The input behind text field `f`.
    pub fn input(&self, f: Field) -> Option<&LineInput> {
        self.inputs.iter().find(|(g, _)| *g == f).map(|(_, i)| i)
    }

    fn input_mut(&mut self, f: Field) -> Option<&mut LineInput> {
        self.inputs
            .iter_mut()
            .find(|(g, _)| *g == f)
            .map(|(_, i)| i)
    }

    fn text(&self, f: Field) -> String {
        self.input(f)
            .map_or_else(String::new, |i| i.text().to_owned())
    }

    /// Replaces text field `f` (tests).
    #[cfg(test)]
    pub fn set_text(&mut self, f: Field, text: &str) {
        if let Some(i) = self.input_mut(f) {
            *i = LineInput::new(text);
        }
        self.refresh();
    }

    /// What a choice field shows.
    pub fn choice(&self, f: Field) -> &'static str {
        match f {
            Field::Kind => self.kind.label(),
            Field::Base => match self.base {
                BaseSpec::Dec => "dec",
                BaseSpec::Hex => "hex",
                BaseSpec::HexUpper => "HEX",
            },
            Field::Insert => self.insert.id(),
            Field::Encoding => match self.encoding {
                EncodingChoice::Context => "context",
                EncodingChoice::None => "none",
            },
            Field::Save => self.save.label(),
            _ => "",
        }
    }

    /// The candidate transform's id.
    pub fn candidate(&self) -> &'static str {
        Transform::CATALOG
            .get(self.pick)
            .map_or("url-encode", Transform::id)
    }

    /// The help line for the focused field.
    pub fn help(&self) -> String {
        match self.focus {
            Field::Path => "A wordlist, one payload per line · ~ is your home".to_owned(),
            Field::SaveAs => format!(
                "Empty runs it once · a name also saves it to {}",
                self.casts_dir
            ),
            // QC2 review U8: the menu and the slug only matter when saved.
            Field::Name if self.save != SaveTo::No => {
                "Shown in the Quick Cast menu · saved as its slug".to_owned()
            }
            Field::Name => "Names the Ritual tab · Save below keeps it".to_owned(),
            Field::Kind => "bytes, numbers, chars, list or file · ←/→ or Space".to_owned(),
            Field::BytesFrom | Field::BytesTo => "A byte: 0x41, %41 or 65".to_owned(),
            Field::BytesStep | Field::NumStep => "1 or more".to_owned(),
            Field::NumFrom | Field::NumTo => "Whole numbers, may be negative".to_owned(),
            Field::Base => "dec, hex or HEX · ←/→ or Space".to_owned(),
            Field::Digits => "Zero-pad to this many digits · 0 for none".to_owned(),
            Field::Set => "One request per character".to_owned(),
            Field::Items => "Comma-separated · \\, is a comma, \\\\ a backslash".to_owned(),
            Field::File => "Absolute path or ~/… · one payload per line".to_owned(),
            Field::Insert => "Replace, append, prepend or wrap the selection · ←/→".to_owned(),
            Field::Encoding => {
                "context: the selection's own encoding · none: exactly these bytes".to_owned()
            }
            Field::Encode => "←/→ picks · Space adds · Backspace removes the last".to_owned(),
            Field::Save => "Don't save, or <config>/casts or <project>/casts · ←/→".to_owned(),
        }
    }

    /// The keys line: what the focused field's keys do (QC2 review U8).
    /// These are the form's own keys (it reads them itself), not keymap
    /// bindings.
    pub fn keys(&self) -> &'static str {
        if self.mode == FormMode::FromFile {
            return "Enter runs · Tab next field · Esc cancels";
        }
        match self.focus {
            _ if self.is_last() => "←/→ changes · Enter runs · Shift+Tab back · Esc cancels",
            Field::Encode => "Space adds · Backspace removes · Enter next · Esc cancels",
            f if f.is_choice() => "←/→ or Space changes · Enter next · Esc cancels",
            _ => "Enter next field · Shift+Tab back · Esc cancels",
        }
    }

    fn step(&mut self, forward: bool) {
        let fields = self.fields();
        let n = fields.len().max(1);
        let at = fields.iter().position(|f| *f == self.focus).unwrap_or(0);
        let next = if forward {
            (at + 1) % n
        } else {
            (at + n - 1) % n
        };
        self.focus = fields.get(next).copied().unwrap_or(Field::Name);
    }

    fn is_last(&self) -> bool {
        self.fields().last() == Some(&self.focus)
    }

    /// Cycles choice field `f` by one, forwards or back.
    fn cycle(&mut self, f: Field, forward: bool) {
        fn turn<T: Copy + PartialEq>(all: &[T], cur: T, forward: bool) -> T {
            let n = all.len().max(1);
            let at = all.iter().position(|x| *x == cur).unwrap_or(0);
            let next = if forward {
                (at + 1) % n
            } else {
                (at + n - 1) % n
            };
            all.get(next).copied().unwrap_or(cur)
        }
        match f {
            Field::Kind => self.kind = turn(&Kind::ALL, self.kind, forward),
            Field::Base => {
                self.base = turn(
                    &[BaseSpec::Dec, BaseSpec::Hex, BaseSpec::HexUpper],
                    self.base,
                    forward,
                );
            }
            Field::Insert => {
                self.insert = turn(
                    &[
                        InsertMode::Replace,
                        InsertMode::Append,
                        InsertMode::Prepend,
                        InsertMode::Wrap,
                    ],
                    self.insert,
                    forward,
                );
            }
            Field::Encoding => {
                self.encoding = turn(
                    &[EncodingChoice::Context, EncodingChoice::None],
                    self.encoding,
                    forward,
                );
            }
            Field::Save => {
                self.save = turn(
                    &[SaveTo::No, SaveTo::Config, SaveTo::Project],
                    self.save,
                    forward,
                );
            }
            Field::Encode => {
                let n = Transform::CATALOG.len().max(1);
                self.pick = if forward {
                    (self.pick + 1) % n
                } else {
                    (self.pick + n - 1) % n
                };
            }
            _ => {}
        }
    }

    fn add_transform(&mut self) {
        if self.encode.len() < hexe_core::cast::MAX_ENCODE_STEPS {
            self.encode.push(self.candidate());
        }
    }

    /// Handles one action.
    pub fn handle(&mut self, action: &Action) -> FormOutcome {
        if self.waiting.is_some() {
            return match action {
                Action::Cancel => FormOutcome::Cancel,
                Action::Key(c) if c.key == Key::Esc => FormOutcome::Cancel,
                _ => FormOutcome::Ignored,
            };
        }
        let out = self.handle_inner(action);
        if out == FormOutcome::Edited {
            self.refresh();
        }
        out
    }

    fn handle_inner(&mut self, action: &Action) -> FormOutcome {
        let focus = self.focus;
        match action {
            Action::FocusNext => {
                self.step(true);
                return FormOutcome::Edited;
            }
            Action::FocusPrev => {
                self.step(false);
                return FormOutcome::Edited;
            }
            Action::Cancel => return FormOutcome::Cancel,
            Action::Confirm => return self.enter(),
            Action::CastForm(click) => return self.click(*click),
            Action::Key(chord) if chord.mods == Mods::NONE || chord.key == Key::BackTab => {
                match chord.key {
                    Key::Tab | Key::Down => {
                        self.step(true);
                        return FormOutcome::Edited;
                    }
                    Key::BackTab | Key::Up => {
                        self.step(false);
                        return FormOutcome::Edited;
                    }
                    Key::Enter => return self.enter(),
                    Key::Esc => return FormOutcome::Cancel,
                    Key::Left | Key::Right | Key::Char(' ')
                        if focus.is_choice() || focus == Field::Encode =>
                    {
                        if focus == Field::Encode && chord.key == Key::Char(' ') {
                            self.add_transform();
                        } else {
                            self.cycle(focus, chord.key != Key::Left);
                        }
                        self.error = None;
                        return FormOutcome::Edited;
                    }
                    Key::Char('+') if focus == Field::Encode => {
                        self.add_transform();
                        return FormOutcome::Edited;
                    }
                    Key::Backspace | Key::Delete | Key::Char('-') if focus == Field::Encode => {
                        self.encode.pop();
                        return FormOutcome::Edited;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        if focus.is_choice() || focus == Field::Encode {
            return FormOutcome::Ignored;
        }
        let outcome = match self.input_mut(focus) {
            Some(input) => input.handle(action),
            None => InputOutcome::Ignored,
        };
        match outcome {
            InputOutcome::Commit => self.enter(),
            InputOutcome::Cancel => FormOutcome::Cancel,
            InputOutcome::Edited => {
                if self.error.as_ref().is_some_and(|(f, _)| *f == focus) {
                    self.error = None;
                }
                FormOutcome::Edited
            }
            InputOutcome::Ignored => FormOutcome::Ignored,
        }
    }

    /// Enter: the from-file prompt runs from either field; the
    /// configurator moves on and runs from its last field.
    fn enter(&mut self) -> FormOutcome {
        if self.mode == FormMode::FromFile || self.is_last() {
            self.tried = true;
            FormOutcome::Submit
        } else {
            self.step(true);
            FormOutcome::Edited
        }
    }

    fn click(&mut self, click: CastFormClick) -> FormOutcome {
        let shown = self.fields();
        let pick = |i: u8| Field::at(i).filter(|f| shown.contains(f));
        match click {
            CastFormClick::Field(i) => {
                if let Some(f) = pick(i) {
                    self.focus = f;
                }
            }
            CastFormClick::Prev(i) | CastFormClick::Next(i) => {
                if let Some(f) = pick(i) {
                    self.focus = f;
                    self.cycle(f, matches!(click, CastFormClick::Next(_)));
                    self.error = None;
                }
            }
            CastFormClick::Add => {
                self.focus = Field::Encode;
                self.add_transform();
            }
            CastFormClick::RemoveLast => {
                self.focus = Field::Encode;
                self.encode.pop();
            }
            CastFormClick::Run => {
                self.tried = true;
                return FormOutcome::Submit;
            }
        }
        FormOutcome::Edited
    }

    /// Recomputes the preview from what is typed.
    fn refresh(&mut self) {
        self.preview = match self.mode {
            FormMode::FromFile => match self.file_path(Field::Path) {
                Ok(p) => Ok(format!(
                    "One request per line of {} · replace · context encoding",
                    crate::tools::proxy::columns::clean(&p.to_string_lossy())
                )),
                Err(e) => Err(e),
            },
            FormMode::Build => match self.build_cast() {
                Ok(cast) => Ok(preview_line(&cast, &self.source)),
                Err((_, e)) => Err(e),
            },
        };
    }

    /// The typed path of field `f`, `~` expanded; it must be absolute.
    pub fn file_path(&self, f: Field) -> Result<PathBuf, String> {
        let typed = self.text(f);
        let typed = typed.trim();
        if typed.is_empty() {
            return Err("type the path of a wordlist".to_owned());
        }
        let path = expand_home(typed, self.home.as_deref());
        if path.is_absolute() {
            Ok(path)
        } else {
            Err("type an absolute path (~ is your home)".to_owned())
        }
    }

    /// The from-file prompt's save-as name (`None`: run once).
    pub fn save_as(&self) -> Option<String> {
        let name = self.text(Field::SaveAs);
        let name = name.trim();
        (!name.is_empty()).then(|| name.to_owned())
    }

    /// The from-file prompt's one-off Cast for `path` (already checked):
    /// replace, context encoding, named after the save-as name or the file.
    pub fn build_file_cast(&self, path: &Path) -> Result<Cast, (Field, String)> {
        let name = self.save_as().unwrap_or_else(|| {
            path.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "from file".to_owned())
        });
        let name = crate::tools::proxy::columns::clean(&name);
        let name: String = name.chars().take(hexe_core::cast::MAX_NAME_LEN).collect();
        let spec = CastSpec {
            id: slug(&name),
            name,
            description: None,
            insert: InsertMode::Replace,
            encoding: EncodingChoice::Context,
            encode: Vec::new(),
            recipe: None,
            payloads: PayloadSpec::File {
                path: path.to_string_lossy().into_owned(),
            },
            options: OptionsSpec::default(),
        };
        Cast::from_spec_trusted(spec, None, FileTrust::Operator).map_err(|e| {
            let field = if self.save_as().is_some() {
                Field::SaveAs
            } else {
                Field::Path
            };
            (field, e.to_string())
        })
    }

    /// The configurator's Cast, or the field that is wrong and why (core
    /// [`CastError`] text).
    pub fn build_cast(&self) -> Result<Cast, (Field, String)> {
        let name = self.text(Field::Name).trim().to_owned();
        let payloads = match self.kind {
            Kind::Bytes => PayloadSpec::Bytes {
                from: parse_byte(&self.text(Field::BytesFrom))
                    .map_err(|e| (Field::BytesFrom, e))?,
                to: parse_byte(&self.text(Field::BytesTo)).map_err(|e| (Field::BytesTo, e))?,
                step: parse_byte(&self.text(Field::BytesStep))
                    .map_err(|e| (Field::BytesStep, e))?,
            },
            Kind::Numbers => PayloadSpec::Numbers {
                from: parse_num::<i64>(&self.text(Field::NumFrom), "a whole number")
                    .map_err(|e| (Field::NumFrom, e))?,
                to: parse_num::<i64>(&self.text(Field::NumTo), "a whole number")
                    .map_err(|e| (Field::NumTo, e))?,
                step: parse_num::<u64>(&self.text(Field::NumStep), "a step of 1 or more")
                    .map_err(|e| (Field::NumStep, e))?,
                base: self.base,
                min_digits: parse_num::<usize>(&self.text(Field::Digits), "a digit count")
                    .map_err(|e| (Field::Digits, e))?,
            },
            Kind::Chars => PayloadSpec::Chars {
                set: self.text(Field::Set),
            },
            Kind::List => PayloadSpec::List {
                items: split_items(&self.text(Field::Items)),
            },
            Kind::File => PayloadSpec::File {
                path: self
                    .file_path(Field::File)
                    .map_err(|e| (Field::File, e))?
                    .to_string_lossy()
                    .into_owned(),
            },
        };
        let spec = CastSpec {
            id: slug(&name),
            name,
            description: None,
            insert: self.insert,
            encoding: self.encoding,
            encode: self.encode.iter().map(|s| (*s).to_owned()).collect(),
            recipe: None,
            payloads,
            options: OptionsSpec::default(),
        };
        Cast::from_spec_trusted(spec, None, FileTrust::Operator)
            .map_err(|e| (self.field_of(&e), e.to_string()))
    }

    /// The field a core error is about.
    fn field_of(&self, e: &CastError) -> Field {
        let first = |fs: &[Field]| fs.first().copied().unwrap_or(Field::Kind);
        match e {
            CastError::Invalid { field, .. } => match *field {
                "cast.id" | "cast.name" => Field::Name,
                "cast.encode" => Field::Encode,
                "cast.payloads.step" => match self.kind {
                    Kind::Numbers => Field::NumStep,
                    _ => Field::BytesStep,
                },
                "cast.payloads.min_digits" => Field::Digits,
                "cast.payloads.set" => Field::Set,
                "cast.payloads.items" => Field::Items,
                _ => first(self.kind.fields()),
            },
            CastError::UnknownTransform(_) => Field::Encode,
            CastError::File(_) => Field::File,
            _ => Field::Kind,
        }
    }
}

/// `~` or `~/…` under `home`; anything else as typed.
pub fn expand_home(typed: &str, home: Option<&Path>) -> PathBuf {
    match (typed.strip_prefix('~'), home) {
        (Some(""), Some(h)) => h.to_path_buf(),
        (Some(rest), Some(h)) if rest.starts_with('/') => h.join(rest.trim_start_matches('/')),
        _ => PathBuf::from(typed),
    }
}

/// A byte as `0x41`, `%41` or `65`.
pub fn parse_byte(s: &str) -> Result<u8, String> {
    let t = s.trim();
    let hex = t
        .strip_prefix("0x")
        .or_else(|| t.strip_prefix("0X"))
        .or_else(|| t.strip_prefix('%'));
    let parsed = match hex {
        Some(h) => u8::from_str_radix(h, 16).ok(),
        None => t.parse::<u8>().ok(),
    };
    parsed.ok_or_else(|| {
        format!(
            "`{}` is not a byte (0x41, %41 or 65)",
            crate::tools::proxy::columns::clean(t)
        )
    })
}

fn parse_num<T: std::str::FromStr>(s: &str, what: &str) -> Result<T, String> {
    let t = s.trim();
    t.parse::<T>()
        .map_err(|_| format!("`{}` is not {what}", crate::tools::proxy::columns::clean(t)))
}

/// The list field's items: split on `,`; `\,` is a literal comma and `\\`
/// a literal backslash (any other `\` stays as typed).
pub fn split_items(text: &str) -> Vec<String> {
    let mut items = Vec::new();
    let mut cur = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.peek() {
                Some(',') | Some('\\') => {
                    if let Some(n) = chars.next() {
                        cur.push(n);
                    }
                }
                _ => cur.push('\\'),
            },
            ',' => items.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    if !text.is_empty() {
        items.push(cur);
    }
    items
}

/// `items` as the list field shows them: [`split_items`]'s inverse (`,`
/// written `\,`, `\` written `\\`).
pub fn join_items(items: &[String]) -> String {
    items
        .iter()
        .map(|i| i.replace('\\', "\\\\").replace(',', "\\,"))
        .collect::<Vec<_>>()
        .join(",")
}

/// `256 requests · first: %00 · last: %FF` for `cast` fired at `source`
/// (the encode chain and the point's encoding applied); a wordlist says
/// so, a Cast that cannot fire there says why.
pub fn preview_line(cast: &Cast, source: &QuickCastSource) -> String {
    let count = super::quick_cast::count_label(cast.request_count());
    let encoding = match cast.points(&source.message, source.span) {
        Ok(points) => points
            .get(0)
            .map(|p| p.encoding.clone())
            .unwrap_or_default(),
        Err(e) => return format!("{count} · {e}"),
    };
    if matches!(cast.request_count(), PayloadCount::Unknown) {
        return format!("{count} · one request per line of the file");
    }
    let p = cast.preview(&encoding);
    let shown = |b: &Option<Vec<u8>>| {
        b.as_deref()
            .map_or_else(|| "?".to_owned(), |b| super::quick_cast::preview(b, 16))
    };
    format!(
        "{count} · first: {} · last: {}",
        shown(&p.first),
        shown(&p.last)
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::keymap::KeyChord;
    use hexe_core::http::{HttpMessage, Span};
    use hexe_core::net::{Scheme, Target};

    fn key(k: Key) -> Action {
        Action::Key(KeyChord::new(Mods::NONE, k))
    }

    fn source() -> QuickCastSource {
        let raw = b"GET /?q=abc HTTP/1.1\r\nHost: a.test\r\n\r\n".to_vec();
        QuickCastSource {
            message: HttpMessage::request(raw),
            span: Span::new(8, 11),
            target: Target::new(Scheme::Https, "a.test", 443),
            point: None,
            base_row: None,
        }
    }

    fn form() -> CastForm {
        CastForm::build(
            source(),
            Some(PathBuf::from("/home/u")),
            "~/.config/hexe/casts".into(),
        )
    }

    #[test]
    fn bytes_accept_hex_percent_and_decimal() {
        assert_eq!(parse_byte("0x41"), Ok(0x41));
        assert_eq!(parse_byte("%41"), Ok(0x41));
        assert_eq!(parse_byte(" 65 "), Ok(65));
        assert!(parse_byte("256").unwrap_err().contains("is not a byte"));
        assert!(parse_byte("0xzz").is_err());
    }

    #[test]
    fn list_items_split_on_commas_with_escapes() {
        assert_eq!(split_items("a,b"), vec!["a", "b"]);
        assert_eq!(split_items("a\\,b,c\\\\"), vec!["a,b", "c\\"]);
        assert_eq!(split_items("x\\n,"), vec!["x\\n", ""]);
        assert!(split_items("").is_empty());
    }

    #[test]
    fn the_default_form_previews_a_byte_sweep() {
        let f = form();
        assert_eq!(
            f.preview.as_deref(),
            Ok("256 requests · first: %00 · last: %FF")
        );
        let c = f.build_cast().unwrap();
        assert_eq!(c.id(), "new-cast");
    }

    #[test]
    fn kinds_show_their_fields_and_validation_names_the_field() {
        let mut f = form();
        f.focus = Field::Kind;
        f.handle(&key(Key::Right));
        assert_eq!(f.kind, Kind::Numbers);
        assert!(f.fields().contains(&Field::Base));
        f.set_text(Field::NumStep, "0");
        let (field, e) = f.build_cast().unwrap_err();
        assert_eq!(field, Field::NumStep, "{e}");
        assert!(e.contains("cast.payloads.step"), "{e}");
        assert!(f.preview.is_err());
        f.handle(&key(Key::Right));
        assert_eq!(f.kind, Kind::Chars);
        assert_eq!(f.fields()[2], Field::Set);
        f.set_text(Field::Set, "ab");
        assert_eq!(f.preview.as_deref(), Ok("2 requests · first: a · last: b"));
        f.handle(&key(Key::Right));
        f.set_text(Field::Items, "x y,z");
        // Context encoding of a query value: the space is encoded.
        assert_eq!(
            f.preview.as_deref(),
            Ok("2 requests · first: x%20y · last: z")
        );
        f.handle(&key(Key::Right));
        assert_eq!(f.kind, Kind::File);
        f.set_text(Field::File, "words.txt");
        assert_eq!(f.build_cast().unwrap_err().0, Field::File);
        f.set_text(Field::File, "~/words.txt");
        let c = f.build_cast().unwrap();
        assert!(
            matches!(&c.spec().payloads, PayloadSpec::File { path } if path == "/home/u/words.txt")
        );
    }

    #[test]
    fn the_encode_chain_adds_and_removes() {
        let mut f = form();
        f.focus = Field::Encode;
        // url-encode-all is the third catalog entry.
        f.handle(&key(Key::Right));
        f.handle(&key(Key::Right));
        assert_eq!(f.candidate(), "url-encode-all");
        f.handle(&key(Key::Char(' ')));
        assert_eq!(f.encode, vec!["url-encode-all"]);
        f.handle(&Action::CastForm(CastFormClick::Add));
        assert_eq!(f.encode.len(), 2);
        f.handle(&key(Key::Backspace));
        assert_eq!(f.encode, vec!["url-encode-all"]);
        f.handle(&Action::CastForm(CastFormClick::RemoveLast));
        assert!(f.encode.is_empty());
    }

    #[test]
    fn enter_moves_on_and_runs_from_the_last_field() {
        let mut f = form();
        assert_eq!(f.handle(&key(Key::Enter)), FormOutcome::Edited);
        assert_eq!(f.focus, Field::Kind);
        f.focus = Field::Save;
        assert_eq!(f.handle(&key(Key::Enter)), FormOutcome::Submit);
        assert_eq!(
            f.handle(&Action::CastForm(CastFormClick::Run)),
            FormOutcome::Submit
        );
        assert_eq!(f.handle(&Action::Cancel), FormOutcome::Cancel);
        let mut p = CastForm::from_file(source(), Some("~/w.txt"), None, String::new());
        assert_eq!(p.handle(&key(Key::Enter)), FormOutcome::Submit);
    }

    #[test]
    fn home_expands_and_relative_paths_are_refused() {
        let home = Path::new("/home/u");
        assert_eq!(expand_home("~", Some(home)), PathBuf::from("/home/u"));
        assert_eq!(
            expand_home("~/a/b", Some(home)),
            PathBuf::from("/home/u/a/b")
        );
        assert_eq!(expand_home("~x", Some(home)), PathBuf::from("~x"));
        let mut p = CastForm::from_file(source(), None, Some(home.into()), String::new());
        p.set_text(Field::Path, "w.txt");
        assert!(p.file_path(Field::Path).unwrap_err().contains("absolute"));
        p.set_text(Field::Path, "~/w.txt");
        let c = p
            .build_file_cast(&p.file_path(Field::Path).unwrap())
            .unwrap();
        assert_eq!(c.name(), "w.txt");
        assert_eq!(c.insert(), InsertMode::Replace);
    }

    /// QC4: the configurator prefilled from a Cast builds the same Cast
    /// back, for every payload kind, and the list field round-trips commas
    /// and backslashes.
    #[test]
    fn from_cast_prefills_every_field_and_builds_the_same_cast() {
        let casts = [
            "[cast]\nid = \"b\"\nname = \"B\"\ninsert = \"wrap\"\nencoding = \"none\"\nencode = [\"url-encode-all\", \"base64-encode\"]\n[cast.payloads]\nkind = \"bytes\"\nfrom = 32\nto = 126\nstep = 2\n",
            "[cast]\nid = \"n\"\nname = \"N\"\n[cast.payloads]\nkind = \"numbers\"\nfrom = -5\nto = 40\nstep = 5\nbase = \"HEX\"\nmin_digits = 3\n",
            "[cast]\nid = \"c\"\nname = \"C\"\ninsert = \"prepend\"\n[cast.payloads]\nkind = \"chars\"\nset = \"'\\\"<>\"\n",
            "[cast]\nid = \"l\"\nname = \"L\"\ninsert = \"append\"\n[cast.payloads]\nkind = \"list\"\nitems = [\"a,b\", \"c\\\\d\", \"'\"]\n",
        ];
        for t in casts {
            let cast = Cast::from_toml(t.as_bytes()).unwrap();
            let f = CastForm::from_cast(&cast, source(), None, String::new());
            assert!(f.proposed);
            assert!(f.title().starts_with("Proposed Cast → "), "{}", f.title());
            let back = f.build_cast().unwrap();
            assert_eq!(back.spec().payloads, cast.spec().payloads, "{t}");
            assert_eq!(back.spec().insert, cast.spec().insert);
            assert_eq!(back.spec().encoding, cast.spec().encoding);
            assert_eq!(back.spec().encode, cast.spec().encode);
            assert_eq!(back.name(), cast.name());
            assert!(f.preview.is_ok(), "{:?}", f.preview);
            assert_eq!(f.focus, Field::Name);
        }
        let items = vec!["a,b".to_owned(), "c\\d".to_owned(), "\\,".to_owned()];
        assert_eq!(split_items(&join_items(&items)), items);
    }
}
