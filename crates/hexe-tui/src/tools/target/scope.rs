//! The scope rule list and its forms (Target › Scope): the rule editor
//! and the import / export path prompt. Both forms are Target-drawn
//! modals in a `[text_input]` chain; they use Recast's [`LineInput`].

use std::str::FromStr;

use hexe_core::scope::{
    HostMatcher, PathMatcher, PortMatcher, Protocol, Scope, ScopeError, ScopeRule,
};

use crate::action::Action;
use crate::engine::scope_file::FileError;
use crate::keymap::chord::Key;
use crate::keymap::Mods;
use crate::tools::proxy::columns;
use crate::tools::recast::input::{InputOutcome, LineInput};

/// Include or exclude.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RuleKind {
    /// Brings URLs into scope.
    Include,
    /// Takes them out again (wins).
    Exclude,
}

impl RuleKind {
    /// `include` / `exclude`.
    pub fn word(self) -> &'static str {
        match self {
            Self::Include => "include",
            Self::Exclude => "exclude",
        }
    }

    /// The rules of this kind.
    pub fn list(self, scope: &Scope) -> &[ScopeRule] {
        match self {
            Self::Include => &scope.include,
            Self::Exclude => &scope.exclude,
        }
    }

    /// The rules of this kind, mutably.
    pub fn list_mut(self, scope: &mut Scope) -> &mut Vec<ScopeRule> {
        match self {
            Self::Include => &mut scope.include,
            Self::Exclude => &mut scope.exclude,
        }
    }
}

/// True if two rules match the same URLs (`enabled` and the comment
/// aside).
pub fn same_matcher(a: &ScopeRule, b: &ScopeRule) -> bool {
    a.protocol == b.protocol && a.host == b.host && a.port == b.port && a.path == b.path
}

/// Rule `i` of the flat list (includes, then excludes).
pub fn rule_at(scope: &Scope, i: usize) -> Option<(RuleKind, usize)> {
    let n = scope.include.len();
    if i < n {
        Some((RuleKind::Include, i))
    } else {
        let j = i - n;
        (j < scope.exclude.len()).then_some((RuleKind::Exclude, j))
    }
}

/// Rules in the flat list.
pub fn rule_count(scope: &Scope) -> usize {
    scope.include.len() + scope.exclude.len()
}

/// A rule in one line: `https shop.test port 443 /api` (`any host` when
/// the host is any), cleaned for the terminal.
pub fn rule_text(r: &ScopeRule) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(4);
    if r.protocol != Protocol::Any {
        parts.push(r.protocol.as_str().to_owned());
    }
    parts.push(if r.host.is_any() {
        "any host".to_owned()
    } else {
        r.host.to_string()
    });
    if !r.port.is_any() {
        parts.push(format!("port {}", r.port));
    }
    if !r.path.is_any() {
        // Rules made from a site map item store an exact-subtree regex;
        // they read as the item (`/api (subtree)`).
        parts.push(match r.path.subtree_root() {
            Some(root) => format!("{root} (subtree)"),
            None => r.path.to_string(),
        });
    }
    columns::clean(&parts.join(" "))
}

/// The form's copy for a core parse error (target.md §6.2, T8): sentence
/// case, no parser placeholders, at most [`FORM_LINE`] cells.
pub fn error_copy(e: &ScopeError) -> String {
    let text = match e {
        ScopeError::InvalidHost { .. } | ScopeError::InvalidCidr { .. } => {
            "Not a host · use name, *.domain, IP, CIDR or re:".to_owned()
        }
        ScopeError::InvalidPort(_) => "Ports are 1-65535 · 443, 80,443 or 8000-8100".to_owned(),
        ScopeError::InvalidPath(_) => "Path starts with / or re:".to_owned(),
        ScopeError::InvalidRegex { reason, .. } => {
            format!("Bad regex · {}", columns::clean(regex_reason(reason)))
        }
        other => columns::clean(&other.to_string()),
    };
    columns::fit(&text, FORM_LINE)
}

/// The useful part of a regex compile error (QA-61). The parser's message
/// is a header (`regex parse error:`), the pattern with a caret under the
/// spot, then `error: <reason>`; the reason is what the form shows. Other
/// errors (the size limit) are one line, shown as they are.
fn regex_reason(reason: &str) -> &str {
    let lines = || reason.lines().map(str::trim).filter(|l| !l.is_empty());
    lines()
        .find_map(|l| l.strip_prefix("error:").map(str::trim))
        .filter(|r| !r.is_empty())
        .or_else(|| lines().find(|l| !l.ends_with(':')))
        .unwrap_or("does not compile")
}

/// Cells of the rule form's help and error line.
pub const FORM_LINE: u16 = 58;

/// The include form's empty-host error (T4).
pub const NEEDS_HOST: &str = "An include rule needs a host · * means any";

/// The include form's warning while Host means every host (T4).
pub const EVERY_HOST: &str = "! Every host is in scope · tools will not ask";

/// The rule list's selection and scroll.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RulesView {
    /// Selected flat index.
    pub selected: Option<usize>,
    /// First shown line (headers count as lines).
    pub offset: usize,
    /// Visible lines (layout feedback).
    pub view_rows: u16,
}

impl RulesView {
    /// Keeps the selection inside `n` rules; with rules and no selection,
    /// the first rule is selected (T10: Space, Del and the toolbar act at
    /// once).
    pub fn clamp(&mut self, n: usize) {
        self.selected = match (self.selected, n) {
            (_, 0) => None,
            (Some(s), n) => Some(s.min(n - 1)),
            (None, _) => Some(0),
        };
    }

    /// Moves by `delta` (nothing selected: down selects the first, up the
    /// last).
    pub fn move_by(&mut self, delta: i64, n: usize) {
        if n == 0 {
            self.selected = None;
            return;
        }
        let next = match self.selected {
            Some(s) => i64::try_from(s).unwrap_or(0).saturating_add(delta),
            None if delta < 0 => i64::try_from(n).unwrap_or(1) - 1,
            None => 0,
        };
        let last = i64::try_from(n).unwrap_or(1) - 1;
        self.selected = usize::try_from(next.clamp(0, last)).ok();
    }
}

/// A field of the rule form, in tab order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    /// Protocol (a choice).
    Protocol,
    /// Host spec.
    Host,
    /// Port spec.
    Port,
    /// Path spec.
    Path,
    /// Free note.
    Comment,
}

impl Field {
    /// Every field in tab order.
    pub const ALL: [Field; 5] = [
        Field::Protocol,
        Field::Host,
        Field::Port,
        Field::Path,
        Field::Comment,
    ];

    /// Label in the form.
    pub fn label(self) -> &'static str {
        match self {
            Self::Protocol => "Protocol",
            Self::Host => "Host",
            Self::Port => "Port",
            Self::Path => "Path",
            Self::Comment => "Comment",
        }
    }

    /// The help line while the field has focus in a `kind` rule's form.
    pub fn help(self, kind: RuleKind) -> &'static str {
        match self {
            Self::Protocol => "any, http or https · ←/→ or Space changes it",
            Self::Host if kind == RuleKind::Include => {
                "Required · name, *.domain, IP, CIDR, re:regex"
            }
            Self::Host => "Empty for any · name, *.domain, IP, CIDR, re:regex",
            Self::Port => "Empty for any · 443, 80,443 or 8000-8100",
            Self::Path => "Empty for any · /prefix or re:regex",
            Self::Comment => "A note for you; scope JSON leaves it out",
        }
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|f| *f == self).unwrap_or(0)
    }

    /// Field `i` (clamped).
    pub fn at(i: usize) -> Self {
        Self::ALL.get(i).copied().unwrap_or(Field::Comment)
    }
}

/// What feeding a form an action did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormOutcome {
    /// Enter or Save: use it.
    Submit,
    /// Esc or Cancel.
    Cancel,
    /// Something changed (redraw).
    Edited,
    /// Not for the form.
    Ignored,
}

/// The add / edit rule form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleForm {
    /// Which list it goes in.
    pub kind: RuleKind,
    /// The rule being edited (index in its list), or a new one.
    pub editing: Option<usize>,
    /// The rule as it was when the form opened (edits check it is
    /// still there).
    pub original: Option<ScopeRule>,
    /// Protocol choice.
    pub protocol: Protocol,
    /// Whether the rule is on.
    pub enabled: bool,
    /// Host, port, path and comment inputs.
    pub inputs: [LineInput; 4],
    /// The focused field.
    pub focus: Field,
    /// The field that did not parse, and why.
    pub error: Option<(Field, String)>,
}

/// A spec as the form shows it: empty for "any".
fn spec_text(s: String) -> String {
    if s == "*" {
        String::new()
    } else {
        s
    }
}

/// True if a Host field text means every host (`*` or `re:.*`).
fn every_host(text: &str) -> bool {
    matches!(text.trim(), "*" | "re:.*")
}

impl RuleForm {
    /// A blank form for a new rule (any protocol, host, port, path).
    pub fn new(kind: RuleKind) -> Self {
        Self {
            kind,
            editing: None,
            original: None,
            protocol: Protocol::Any,
            enabled: true,
            inputs: Default::default(),
            focus: Field::Host,
            error: None,
        }
    }

    /// A form editing `rule`, rule `index` of `kind`.
    pub fn edit(kind: RuleKind, index: usize, rule: &ScopeRule) -> Self {
        Self {
            kind,
            editing: Some(index),
            original: Some(rule.clone()),
            protocol: rule.protocol,
            enabled: rule.enabled,
            inputs: [
                // An include's host is required, so "any" stays visible as
                // `*` (T4); an exclude's is optional.
                LineInput::new(&match kind {
                    RuleKind::Include => rule.host.to_string(),
                    RuleKind::Exclude => spec_text(rule.host.to_string()),
                }),
                LineInput::new(&spec_text(rule.port.to_string())),
                LineInput::new(&spec_text(rule.path.to_string())),
                LineInput::new(&rule.comment),
            ],
            focus: Field::Host,
            error: None,
        }
    }

    /// The modal's title.
    pub fn title(&self) -> String {
        let verb = if self.editing.is_some() {
            "Edit"
        } else {
            "Add"
        };
        format!("{verb} {} rule", self.kind.word())
    }

    /// The input of a text field.
    pub fn input(&self, f: Field) -> Option<&LineInput> {
        match f {
            Field::Protocol => None,
            other => self.inputs.get(other.index() - 1),
        }
    }

    fn input_mut(&mut self, f: Field) -> Option<&mut LineInput> {
        match f {
            Field::Protocol => None,
            other => self.inputs.get_mut(other.index() - 1),
        }
    }

    /// Focuses field `f`.
    pub fn focus(&mut self, f: Field) {
        self.focus = f;
    }

    /// True while an include rule's Host means every host: the form then
    /// warns in place of the help line (T4).
    pub fn warns_every_host(&self) -> bool {
        self.kind == RuleKind::Include
            && self
                .input(Field::Host)
                .is_some_and(|i| every_host(i.text()))
    }

    fn step(&mut self, forward: bool) {
        let n = Field::ALL.len();
        let i = self.focus.index();
        self.focus = Field::at(if forward {
            (i + 1) % n
        } else {
            (i + n - 1) % n
        });
    }

    fn cycle_protocol(&mut self, forward: bool) {
        const ORDER: [Protocol; 3] = [Protocol::Any, Protocol::Http, Protocol::Https];
        let i = ORDER.iter().position(|p| *p == self.protocol).unwrap_or(0);
        let n = ORDER.len();
        let j = if forward {
            (i + 1) % n
        } else {
            (i + n - 1) % n
        };
        self.protocol = ORDER.get(j).copied().unwrap_or(Protocol::Any);
    }

    /// The rule the form describes, or the first field that does not parse
    /// and why.
    pub fn build(&self) -> Result<ScopeRule, (Field, String)> {
        let text = |f: Field| {
            self.input(f)
                .map(|i| i.text().trim().to_owned())
                .unwrap_or_default()
        };
        let err = |f: Field| move |e: ScopeError| (f, error_copy(&e));
        let host_text = text(Field::Host);
        if self.kind == RuleKind::Include && host_text.is_empty() {
            return Err((Field::Host, NEEDS_HOST.to_owned()));
        }
        let host = HostMatcher::from_str(&host_text).map_err(err(Field::Host))?;
        let port = PortMatcher::from_str(&text(Field::Port)).map_err(err(Field::Port))?;
        let path = PathMatcher::from_str(&text(Field::Path)).map_err(err(Field::Path))?;
        Ok(ScopeRule {
            enabled: self.enabled,
            protocol: self.protocol,
            host,
            port,
            path,
            comment: text(Field::Comment),
        })
    }

    /// Handles one action.
    pub fn handle(&mut self, action: &Action) -> FormOutcome {
        match action {
            Action::FocusNext => {
                self.step(true);
                return FormOutcome::Edited;
            }
            Action::FocusPrev => {
                self.step(false);
                return FormOutcome::Edited;
            }
            Action::Key(chord) if chord.mods == Mods::NONE => match chord.key {
                Key::Up => {
                    self.step(false);
                    return FormOutcome::Edited;
                }
                Key::Down | Key::Tab => {
                    self.step(true);
                    return FormOutcome::Edited;
                }
                Key::BackTab => {
                    self.step(false);
                    return FormOutcome::Edited;
                }
                Key::Left | Key::Right | Key::Char(' ') if self.focus == Field::Protocol => {
                    self.cycle_protocol(chord.key != Key::Left);
                    return FormOutcome::Edited;
                }
                _ => {}
            },
            _ => {}
        }
        let focus = self.focus;
        let outcome = match self.input_mut(focus) {
            Some(input) => input.handle(action),
            None => match action {
                Action::Confirm => InputOutcome::Commit,
                Action::Cancel => InputOutcome::Cancel,
                Action::Key(c) if c.key == Key::Enter && c.mods == Mods::NONE => {
                    InputOutcome::Commit
                }
                Action::Key(c) if c.key == Key::Esc => InputOutcome::Cancel,
                _ => InputOutcome::Ignored,
            },
        };
        match outcome {
            InputOutcome::Commit => FormOutcome::Submit,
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
}

/// What a path prompt is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathKind {
    /// Import scope rules.
    ScopeImport,
    /// Export scope rules.
    ScopeExport,
    /// `Import scan…` into the Services view (S2; L8: nmap XML, grepable
    /// or ffuf JSON, a glob or an `-oA` set; Tab completes).
    ScanImport,
    /// Choose a file for a `[wordlists]` entry (L3 `Choose file…`).
    Wordlist,
}

/// The import / export path prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathPrompt {
    /// Import (else export).
    pub import: bool,
    /// What it is for.
    pub kind: PathKind,
    /// The path.
    pub input: LineInput,
    /// Why the last attempt failed.
    pub error: Option<String>,
    /// The request in flight, if one was sent.
    pub waiting: Option<crate::engine::RequestId>,
    /// The error is about a path since edited: shown muted until the
    /// next submit or Esc (L1/L4 UX should-fix 2).
    pub stale: bool,
    /// The Tab completion in flight (L8), if any.
    pub completing: Option<crate::engine::RequestId>,
    /// What the last Tab found when it was more than one name, or why it
    /// found none (L8): shown in the help line until the next edit.
    pub matches: Option<CompletionNote>,
}

/// What the last Tab completion says in the help line (L8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompletionNote {
    /// Several names (directories end in `/`), and whether there were more.
    Names(Vec<String>, bool),
    /// Nothing starts with what was typed.
    NoMatch,
}

impl CompletionNote {
    /// The help line: `scan1.xml  scan2.xml  scans/  +3 more` (names
    /// escaped, as many as fit `width` cells), or `No file or folder
    /// starts with that`.
    pub fn line(&self, width: u16) -> String {
        let Self::Names(names, more) = self else {
            return "No file or folder starts with that".to_owned();
        };
        let width = usize::from(width);
        let plus = if *more { "+" } else { "" };
        let tail = |hidden: usize| match (hidden, *more) {
            (0, false) => String::new(),
            (0, true) => "  …".to_owned(),
            (n, _) => format!("  +{n}{plus} more · type to narrow"),
        };
        let mut shown: Vec<String> = Vec::new();
        let mut used = 0;
        for (i, n) in names.iter().enumerate() {
            let n = columns::clean(n);
            let add = columns::cells(&n) + if shown.is_empty() { 0 } else { 2 };
            let after = columns::cells(&tail(names.len() - i - 1));
            if !shown.is_empty() && used + add + after > width {
                break;
            }
            used += add;
            shown.push(n);
        }
        let hidden = names.len() - shown.len();
        format!("{}{}", shown.join("  "), tail(hidden))
    }
}

/// The prompt's copy for a failed import (`import`) or export of the
/// file typed as `path` (target.md §6.3, T7), at most [`FORM_LINE`] cells.
pub fn file_error_copy(e: &FileError, path: &str, import: bool) -> String {
    let path = columns::clean(path.trim());
    let name = path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|n| !n.is_empty())
        .unwrap_or(&path)
        .to_owned();
    let cut =
        |s: &str, room: usize| columns::fit(s, u16::try_from(room).unwrap_or(u16::MAX).max(4));
    let room = |used: &str| usize::from(FORM_LINE).saturating_sub(columns::cells(used));
    let text = match e {
        FileError::NotFound if import => format!("No file at {}", cut(&path, room("No file at "))),
        FileError::NotFound => format!("No folder for {}", cut(&path, room("No folder for "))),
        FileError::Denied => {
            let verb = if import { "read" } else { "write" };
            let tail = " · permission denied";
            let head = format!("Can't {verb} ");
            format!("{head}{}{tail}", cut(&name, room(&format!("{head}{tail}"))))
        }
        FileError::TooLarge => {
            let tail = " is over 1 MiB · not a scope file?";
            format!("{}{tail}", cut(&name, room(tail)))
        }
        FileError::NotAFile => {
            let tail = " is not a file";
            format!("{}{tail}", cut(&name, room(tail)))
        }
        FileError::Exists => {
            let tail = " exists · choose another name";
            format!("{}{tail}", cut(&name, room(tail)))
        }
        FileError::NotAScope(why) => {
            let first = why
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("unreadable");
            format!("Not a scope file · {}", columns::clean(first))
        }
        FileError::Io(why) => {
            let verb = if import { "read" } else { "write" };
            format!("Can't {verb} {name} · {}", columns::clean(why))
        }
    };
    columns::fit(&text, FORM_LINE)
}

/// What export offers, so Enter works at once (T7).
pub const EXPORT_DEFAULT: &str = "~/hexe-scope.toml";

impl PathPrompt {
    /// An import prompt (empty) or an export prompt (prefilled with
    /// [`EXPORT_DEFAULT`]).
    pub fn new(import: bool) -> Self {
        Self {
            import,
            kind: if import {
                PathKind::ScopeImport
            } else {
                PathKind::ScopeExport
            },
            input: if import {
                LineInput::default()
            } else {
                // Selected: typing replaces it, Enter keeps it.
                LineInput::selected(EXPORT_DEFAULT)
            },
            error: None,
            waiting: None,
            stale: false,
            completing: None,
            matches: None,
        }
    }

    /// The `Import scan…` prompt (S2, L8), empty.
    pub fn scan() -> Self {
        Self {
            kind: PathKind::ScanImport,
            ..Self::new(true)
        }
    }

    /// Takes a Tab completion's answer for `typed` (L8): the field's text
    /// becomes the completion when it still holds `typed` (typing since
    /// then wins); several names, or none, are noted in the help line.
    pub fn completed(&mut self, typed: &str, c: &hexe_core::assets::Completion) {
        self.completing = None;
        if self.input.text() != typed {
            return;
        }
        if c.text != typed {
            self.input = LineInput::new(&c.text);
        }
        self.matches = match c.matches.len() {
            0 => Some(CompletionNote::NoMatch),
            1 if !c.more => None,
            _ => Some(CompletionNote::Names(c.matches.clone(), c.more)),
        };
    }

    /// The wordlist prompt (L3 `Choose file…`), empty.
    pub fn wordlist() -> Self {
        Self {
            kind: PathKind::Wordlist,
            ..Self::new(true)
        }
    }

    /// Muted text in the empty field.
    pub fn placeholder(&self) -> &'static str {
        match self.kind {
            PathKind::ScopeImport => "~/scope.toml or a .json scope export",
            PathKind::ScopeExport => "~/scope.toml, or .json for scope export",
            PathKind::ScanImport => "~/scan.xml, scan.gnmap, ffuf.json or ~/scans/*.xml",
            PathKind::Wordlist => "~/wordlists/common.txt",
        }
    }

    /// The help line (an error replaces it).
    pub fn help(&self) -> &'static str {
        match self.kind {
            PathKind::ScopeImport => "TOML, or scope JSON (.json) · ~ is your home",
            PathKind::ScopeExport => "A .json name writes scope JSON, else TOML",
            PathKind::ScanImport => "nmap -oX/-oG/-oA, ffuf -of json · globs ok · ~ is home",
            PathKind::Wordlist => "A text file, one word per line · ~ is your home",
        }
    }

    /// The keys line, always shown.
    pub fn keys(&self) -> &'static str {
        match self.kind {
            PathKind::Wordlist => "Enter saves it in config.toml · Esc cancels",
            PathKind::ScanImport => "Enter imports · Tab completes · Esc cancels",
            _ if self.import => "Enter imports · Esc cancels",
            _ => "Enter exports · Esc cancels",
        }
    }

    /// The modal's title.
    pub fn title(&self) -> &'static str {
        match self.kind {
            PathKind::ScopeImport => "Import scope rules",
            PathKind::ScopeExport => "Export scope rules",
            PathKind::ScanImport => "Import scan…",
            PathKind::Wordlist => "Choose a wordlist",
        }
    }

    /// The confirm button.
    pub fn verb(&self) -> &'static str {
        match self.kind {
            PathKind::Wordlist => "Save",
            _ if self.import => "Import",
            _ => "Export",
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

    fn typed(form: &mut RuleForm, s: &str) {
        for c in s.chars() {
            form.handle(&key(Key::Char(c)));
        }
    }

    #[test]
    fn a_form_builds_a_rule_and_names_the_bad_field() {
        let mut f = RuleForm::new(RuleKind::Include);
        assert_eq!(
            f.build().unwrap_err(),
            (Field::Host, NEEDS_HOST.to_owned()),
            "T4: an include needs a host"
        );
        assert_eq!(
            RuleForm::new(RuleKind::Exclude).build().unwrap(),
            ScopeRule::default(),
            "an exclude may be all any"
        );
        typed(&mut f, "*.shop.test");
        f.handle(&Action::FocusNext);
        typed(&mut f, "80,443");
        f.handle(&key(Key::Down));
        typed(&mut f, "api");
        assert_eq!(
            f.build().unwrap_err().0,
            Field::Path,
            "a path starts with /"
        );
        f.handle(&key(Key::Home));
        typed(&mut f, "/");
        f.handle(&key(Key::Tab));
        typed(&mut f, "main app");
        // Back to the protocol: arrows and space cycle it.
        for _ in 0..4 {
            f.handle(&Action::FocusPrev);
        }
        assert_eq!(f.focus, Field::Protocol);
        f.handle(&key(Key::Right));
        f.handle(&key(Key::Char(' ')));
        assert_eq!(f.protocol, Protocol::Https);
        f.handle(&key(Key::Left));
        assert_eq!(f.protocol, Protocol::Http);
        let rule = f.build().unwrap();
        assert_eq!(rule_text(&rule), "http *.shop.test port 80,443 /api");
        assert_eq!(rule.comment, "main app");
        assert_eq!(f.handle(&key(Key::Enter)), FormOutcome::Submit);
        assert_eq!(f.handle(&Action::Cancel), FormOutcome::Cancel);
        // Edit round-trips every field.
        let g = RuleForm::edit(RuleKind::Include, 3, &rule);
        assert_eq!(g.build().unwrap(), rule);
        assert_eq!(g.title(), "Edit include rule");
        // A bad host and port are named.
        let mut h = RuleForm::new(RuleKind::Exclude);
        typed(&mut h, "a b");
        assert_eq!(h.build().unwrap_err().0, Field::Host);
        let mut p = RuleForm::new(RuleKind::Exclude);
        p.focus(Field::Port);
        typed(&mut p, "99999");
        assert_eq!(p.build().unwrap_err().0, Field::Port);
    }

    /// T4: `*` is explicit for includes, shown as `*` when edited, and
    /// warned about; an exclude keeps "empty means any".
    #[test]
    fn an_include_names_every_host_explicitly() {
        let mut f = RuleForm::new(RuleKind::Include);
        assert!(!f.warns_every_host());
        typed(&mut f, "*");
        assert!(f.warns_every_host());
        let any = f.build().unwrap();
        assert!(any.host.is_any());
        let g = RuleForm::edit(RuleKind::Include, 0, &any);
        assert_eq!(g.input(Field::Host).unwrap().text(), "*");
        assert_eq!(g.build().unwrap(), any, "saves again unchanged");
        let mut r = RuleForm::new(RuleKind::Include);
        typed(&mut r, "re:.*");
        assert!(r.warns_every_host());
        let e = RuleForm::edit(RuleKind::Exclude, 0, &ScopeRule::default());
        assert_eq!(e.input(Field::Host).unwrap().text(), "");
        assert!(!e.warns_every_host());
        assert!(Field::Host.help(RuleKind::Include).starts_with("Required"));
        assert!(Field::Host
            .help(RuleKind::Exclude)
            .starts_with("Empty for any"));
    }

    /// T8: core errors become the §6.2 copy, within the form's line.
    #[test]
    fn form_errors_are_ui_copy() {
        let bad = |field: Field, text: &str| {
            let mut f = RuleForm::new(RuleKind::Exclude);
            f.focus(field);
            typed(&mut f, text);
            let (got, msg) = f.build().unwrap_err();
            assert_eq!(got, field, "{text}");
            assert!(columns::cells(&msg) <= usize::from(FORM_LINE), "{msg}");
            assert!(!msg.contains('<') && !msg.contains('"'), "{msg}");
            msg
        };
        assert_eq!(
            bad(Field::Host, "a b"),
            "Not a host · use name, *.domain, IP, CIDR or re:"
        );
        assert_eq!(
            bad(Field::Port, "99999"),
            "Ports are 1-65535 · 443, 80,443 or 8000-8100"
        );
        assert_eq!(bad(Field::Path, "api"), "Path starts with / or re:");
        // QA-61: the reason, not the parser's header line.
        assert_eq!(bad(Field::Path, "re:("), "Bad regex · unclosed group");
        let long = bad(Field::Host, "re:a{2,1}");
        assert!(long.starts_with("Bad regex · invalid repetition"), "{long}");
        assert!(bad(Field::Host, &format!("re:{}", "(".repeat(300))).starts_with("Bad regex · "));
        // Hostile bytes in the pattern never reach the screen raw.
        let m = bad(Field::Path, "re:\u{1b}[2J(");
        assert!(!m.contains('\u{1b}'), "{m}");
        assert_eq!(
            regex_reason("regex parse error:\n    (\n    ^\nerror: unclosed group"),
            "unclosed group"
        );
        assert_eq!(
            regex_reason("Compiled regex exceeds size limit"),
            "Compiled regex exceeds size limit"
        );
        assert_eq!(regex_reason("regex parse error:\n"), "does not compile");
    }

    /// T7: import and export errors in the prompt's words.
    #[test]
    fn file_errors_are_ui_copy() {
        let c = |e: FileError, path: &str, import: bool| file_error_copy(&e, path, import);
        assert_eq!(
            c(FileError::NotFound, "~/x.toml", true),
            "No file at ~/x.toml"
        );
        assert_eq!(
            c(FileError::NotFound, "/no/dir/x.toml", false),
            "No folder for /no/dir/x.toml"
        );
        assert_eq!(
            c(FileError::Denied, "/etc/x.toml", true),
            "Can't read x.toml · permission denied"
        );
        assert_eq!(
            c(FileError::Denied, "/etc/x.toml", false),
            "Can't write x.toml · permission denied"
        );
        assert_eq!(
            c(FileError::TooLarge, "big.json", true),
            "big.json is over 1 MiB · not a scope file?"
        );
        assert_eq!(
            c(FileError::Exists, "~/out.json", false),
            "out.json exists · choose another name"
        );
        assert_eq!(
            c(
                FileError::NotAScope("expected `=`\nat line 1".into()),
                "a",
                true
            ),
            "Not a scope file · expected `=`"
        );
        let long = format!("/{}", "d".repeat(200));
        for e in [FileError::NotFound, FileError::Exists, FileError::Denied] {
            let m = c(e, &long, true);
            assert!(columns::cells(&m) <= usize::from(FORM_LINE), "{m}");
        }
        assert!(!c(FileError::Io("a\u{1b}[2J".into()), "x", true).contains('\u{1b}'));
        // Export is prefilled so Enter works at once.
        assert_eq!(PathPrompt::new(false).input.text(), EXPORT_DEFAULT);
        assert_eq!(PathPrompt::new(true).input.text(), "");
    }

    /// Rules made from a site map item read as the item (`/api
    /// (subtree)`), not as the regex they store.
    #[test]
    fn subtree_rules_read_as_the_item() {
        let r = ScopeRule {
            path: PathMatcher::subtree("/api").unwrap(),
            ..ScopeRule::host("shop.test").unwrap()
        };
        assert_eq!(r.path.to_string(), "re:/api(/.*)?", "stored as a regex");
        assert_eq!(rule_text(&r), "shop.test /api (subtree)");
        let hand = ScopeRule::default().with_path("re:/a.i(/.*)?").unwrap();
        assert_eq!(rule_text(&hand), "any host re:/a.i(/.*)?");
    }

    #[test]
    fn rule_text_is_clean_and_lists_only_constraints() {
        let r = ScopeRule::default()
            .with_path("re:/\u{1b}[2J.*")
            .unwrap_or_default();
        assert!(!rule_text(&r).contains('\u{1b}'));
        assert_eq!(rule_text(&ScopeRule::default()), "any host");
    }

    #[test]
    fn the_flat_list_is_includes_then_excludes() {
        let s = Scope::new()
            .include(ScopeRule::default())
            .exclude(ScopeRule::default())
            .exclude(ScopeRule::default());
        assert_eq!(rule_count(&s), 3);
        assert_eq!(rule_at(&s, 0), Some((RuleKind::Include, 0)));
        assert_eq!(rule_at(&s, 2), Some((RuleKind::Exclude, 1)));
        assert_eq!(rule_at(&s, 3), None);
        let mut v = RulesView::default();
        v.move_by(-1, 3);
        assert_eq!(v.selected, Some(2));
        v.move_by(5, 3);
        assert_eq!(v.selected, Some(2));
        v.clamp(1);
        assert_eq!(v.selected, Some(0));
        v.clamp(0);
        assert_eq!(v.selected, None);
        // T10: rules and no selection select the first.
        v.clamp(3);
        assert_eq!(v.selected, Some(0));
    }
}
