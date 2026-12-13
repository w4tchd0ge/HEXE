//! The scan **params form** (SC5, `docs/ux/scanner-params.md` §2): a modal
//! that asks for a check's scan-time parameters (`[check.params]`) before
//! the scan starts. It opens instead of the scan for every check that
//! declares parameters (even when all have defaults: one Enter confirms),
//! validates each value live (required, line break, too long, not a URL,
//! out of scope), and hands the filled [`ScanRequest`] back on `[ Scan ]`.
//! Nothing is sent by opening or cancelling it; the engine re-checks every
//! rule at run time (the form is a convenience, the engine is the gate).
//!
//! Pure state: it holds a scope snapshot for the URL rule and no engine.

use hexe_core::scanner::{looks_like_url, value_problem, CheckParams, ParamProblem, ParamSpec};
use hexe_core::scope::Scope;

use crate::action::Action;
use crate::engine::ScanRequest;
use crate::keymap::chord::Key;
use crate::tools::recast::input::{InputOutcome, LineInput};

/// The glyph a pasted line break is shown as (and refused by).
pub const BREAK_GLYPH: char = '⏎';

/// Most fields shown before the list scrolls.
pub const VISIBLE_FIELDS: usize = 6;

/// A click in the form (pointer only; not bindable).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ParamsClick {
    /// Focus field `n`.
    Field(u8),
    /// `[ Scan ]` (`[ Done ]` in a rerun).
    Scan,
    /// `[ Defaults ]`.
    Defaults,
    /// `[ Cancel ]`.
    Cancel,
}

/// One parameter's field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamField {
    /// What the check declares.
    pub spec: ParamSpec,
    /// The typed value (a pasted break kept as [`BREAK_GLYPH`]).
    pub input: LineInput,
    /// Edited since the form opened (`required` shows after that).
    pub edited: bool,
}

impl ParamField {
    /// The value as bytes (a shown break back as `\n`).
    pub fn value(&self) -> Vec<u8> {
        self.input
            .text()
            .chars()
            .map(|c| if c == BREAK_GLYPH { '\n' } else { c })
            .collect::<String>()
            .into_bytes()
    }
}

/// Where focus is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    /// Field `n`.
    Field(usize),
    /// `[ Scan ]`.
    Scan,
    /// `[ Defaults ]`.
    Defaults,
    /// `[ Cancel ]`.
    Cancel,
}

/// What an action did to the form.
#[derive(Debug)]
pub enum Outcome {
    /// Redraw.
    Edited,
    /// Closed, nothing run.
    Close,
    /// Run this request (its params filled).
    Run(Box<ScanRequest>),
    /// `[ Done ]` (Rerun with changes…): these values.
    Done(CheckParams),
    /// A run attempt was refused; the status line says this.
    Refused(String),
}

/// The params form.
#[derive(Debug, Clone)]
pub struct ParamsForm {
    /// The scan waiting on the form (its spec's params are filled on run);
    /// `None` in a rerun, where `[ Done ]` hands the values back.
    pub request: Option<Box<ScanRequest>>,
    /// The check's id (the title).
    pub check_id: String,
    /// The check's one-line text (muted, under the title).
    pub info: String,
    /// Intrusive: the foot says `intrusive · asks again`.
    pub intrusive: bool,
    /// The fields in declared order.
    pub fields: Vec<ParamField>,
    /// Where focus is.
    pub focus: Focus,
    /// First field shown (the list scrolls past [`VISIBLE_FIELDS`]).
    pub top: usize,
    /// The target, as shown.
    pub target: String,
    /// The target's scope state.
    pub target_in_scope: bool,
    /// A run was attempted (every `required` shows from then on).
    pub attempted: bool,
    /// The project scope when the form opened (the URL rule).
    scope: std::sync::Arc<Scope>,
}

impl ParamsForm {
    /// A form for `request`'s check, filled from `given` (remembered or the
    /// task's values; empty fields show the declared default as a
    /// placeholder). `None` when the check declares no parameters.
    pub fn new(
        request: ScanRequest,
        given: &CheckParams,
        scope: std::sync::Arc<Scope>,
    ) -> Option<Self> {
        let check = request.spec.check.as_ref()?;
        let t = &request.spec.target;
        let target = format!("{}://{}:{}", t.scheme.as_str(), t.host, t.port);
        let target_in_scope = scope.url_in_scope(&format!("{target}/"));
        let mut form = Self::build(check, target, target_in_scope, given, scope)?;
        form.request = Some(Box::new(request));
        Some(form)
    }

    /// The form a Rerun with changes… opens for its Parameters row
    /// (`[ Done ]` instead of `[ Scan ]`, nothing run).
    pub fn for_rerun(
        check: &hexe_core::scanner::Check,
        target: String,
        target_in_scope: bool,
        given: &CheckParams,
        scope: std::sync::Arc<Scope>,
    ) -> Option<Self> {
        Self::build(check, target, target_in_scope, given, scope)
    }

    /// True in a rerun (the button reads `[ Done ]`).
    pub fn is_rerun(&self) -> bool {
        self.request.is_none()
    }

    fn build(
        check: &hexe_core::scanner::Check,
        target: String,
        target_in_scope: bool,
        given: &CheckParams,
        scope: std::sync::Arc<Scope>,
    ) -> Option<Self> {
        let specs = check.params().to_vec();
        if specs.is_empty() {
            return None;
        }
        let fields = specs
            .into_iter()
            .map(|spec| {
                let text = given.get(&spec.name).map(shown).unwrap_or_default();
                ParamField {
                    spec,
                    input: LineInput::new(&text),
                    edited: false,
                }
            })
            .collect();
        Some(Self {
            check_id: check.id().to_owned(),
            info: check.info().description.clone().unwrap_or_default(),
            intrusive: check.is_intrusive(),
            fields,
            focus: Focus::Field(0),
            top: 0,
            target,
            target_in_scope,
            attempted: false,
            scope,
            request: None,
        })
    }

    /// The title: `<check> · parameters`.
    pub fn title(&self) -> String {
        format!("{} · parameters", self.check_id)
    }

    /// The message under field `i`, if any (shown in `danger`).
    pub fn problem(&self, i: usize) -> Option<String> {
        let f = self.fields.get(i)?;
        let value = f.value();
        match value_problem(&f.spec, &value) {
            Some(ParamProblem::Required) if !(f.edited || self.attempted) => None,
            Some(p) => Some(p.message()),
            None => (looks_like_url(&value) && !self.url_in_scope(&value))
                .then(|| "out of scope · add it in Map › scope".to_owned()),
        }
    }

    /// The live scope state under a URL value: `Some(true)` in scope,
    /// `Some(false)` out, `None` when the value is not a URL.
    pub fn url_state(&self, i: usize) -> Option<bool> {
        let value = self.fields.get(i)?.value();
        (looks_like_url(&value) && value_problem(&self.fields.get(i)?.spec, &value).is_none())
            .then(|| self.url_in_scope(&value))
    }

    /// A URL value's scope state (a `//host` one takes the target's scheme).
    fn url_in_scope(&self, value: &[u8]) -> bool {
        let scheme = self.target.split("://").next().unwrap_or("http");
        self.scope
            .url_in_scope(&hexe_core::scanner::absolute_url(value, scheme))
    }

    /// The fields with a problem (counting `required` even before an edit).
    fn errors(&self) -> Vec<usize> {
        (0..self.fields.len())
            .filter(|&i| {
                self.fields.get(i).is_some_and(|f| {
                    let v = f.value();
                    value_problem(&f.spec, &v).is_some()
                        || (looks_like_url(&v) && !self.url_in_scope(&v))
                })
            })
            .collect()
    }

    /// Why `[ Scan ]` cannot run now, for the status line.
    pub fn blocker(&self) -> Option<String> {
        match self.errors().len() {
            0 => None,
            1 => Some("1 field needs attention".to_owned()),
            n => Some(format!("{n} fields need attention")),
        }
    }

    /// The values a run uses (only the fields with a value).
    pub fn values(&self) -> CheckParams {
        let mut out = CheckParams::new();
        for f in &self.fields {
            let v = f.value();
            if !v.is_empty() {
                out.set(f.spec.name.clone(), v);
            }
        }
        out
    }

    /// Feeds one action.
    pub fn handle(&mut self, action: &Action) -> Outcome {
        match action {
            Action::ScanParamsClick(c) => return self.click(*c),
            Action::Cancel => return Outcome::Close,
            Action::Key(c) if c.key == Key::Esc => return Outcome::Close,
            Action::FocusNext => {
                self.step(true);
                return Outcome::Edited;
            }
            Action::FocusPrev => {
                self.step(false);
                return Outcome::Edited;
            }
            Action::Key(c) if c.key == Key::Tab => {
                self.step(true);
                return Outcome::Edited;
            }
            Action::Key(c) if c.key == Key::BackTab => {
                self.step(false);
                return Outcome::Edited;
            }
            Action::Key(c) if matches!(c.key, Key::Down) => {
                self.step(true);
                return Outcome::Edited;
            }
            Action::Key(c) if matches!(c.key, Key::Up) => {
                self.step(false);
                return Outcome::Edited;
            }
            _ => {}
        }
        match self.focus {
            Focus::Field(i) => {
                let last = i + 1 >= self.fields.len();
                let Some(f) = self.fields.get_mut(i) else {
                    return Outcome::Edited;
                };
                // A pasted line break stays visible (and refused), never
                // silently joined.
                if let Action::Paste(s) = action {
                    let kept: String = s
                        .chars()
                        .map(|c| {
                            if matches!(c, '\r' | '\n' | '\0') {
                                BREAK_GLYPH
                            } else {
                                c
                            }
                        })
                        .collect();
                    let kept = kept.replace("⏎⏎", "⏎");
                    f.input.insert(&kept);
                    f.edited = true;
                    return Outcome::Edited;
                }
                match f.input.handle(action) {
                    InputOutcome::Edited => {
                        f.edited = true;
                        Outcome::Edited
                    }
                    InputOutcome::Cancel => Outcome::Close,
                    InputOutcome::Commit if last => self.run(),
                    InputOutcome::Commit => {
                        self.step(true);
                        Outcome::Edited
                    }
                    InputOutcome::Ignored => Outcome::Edited,
                }
            }
            Focus::Scan | Focus::Defaults | Focus::Cancel => match action {
                Action::Confirm => self.press(self.focus),
                Action::Key(c) if c.key == Key::Enter => self.press(self.focus),
                Action::Key(c) if matches!(c.key, Key::Left) => {
                    self.step(false);
                    Outcome::Edited
                }
                Action::Key(c) if matches!(c.key, Key::Right) => {
                    self.step(true);
                    Outcome::Edited
                }
                _ => Outcome::Edited,
            },
        }
    }

    fn click(&mut self, c: ParamsClick) -> Outcome {
        match c {
            ParamsClick::Field(n) => {
                if usize::from(n) < self.fields.len() {
                    self.focus = Focus::Field(usize::from(n));
                }
                Outcome::Edited
            }
            ParamsClick::Scan => self.press(Focus::Scan),
            ParamsClick::Defaults => self.press(Focus::Defaults),
            ParamsClick::Cancel => Outcome::Close,
        }
    }

    fn press(&mut self, which: Focus) -> Outcome {
        match which {
            Focus::Scan => self.run(),
            Focus::Defaults => {
                for f in &mut self.fields {
                    f.input = LineInput::new("");
                    f.edited = false;
                }
                Outcome::Edited
            }
            Focus::Cancel => Outcome::Close,
            Focus::Field(_) => Outcome::Edited,
        }
    }

    /// `[ Scan ]`: the request with the values, or focus on the first field
    /// in error and the reason.
    fn run(&mut self) -> Outcome {
        self.attempted = true;
        let errors = self.errors();
        if let Some(&first) = errors.first() {
            self.focus = Focus::Field(first);
            self.scroll_to(first);
            return Outcome::Refused(self.blocker().unwrap_or_default());
        }
        match &self.request {
            Some(r) => {
                let mut request = r.clone();
                request.spec.params = self.values();
                Outcome::Run(request)
            }
            None => Outcome::Done(self.values()),
        }
    }

    /// Next / previous stop: the fields, then the buttons, wrapping.
    fn step(&mut self, forward: bool) {
        let n = self.fields.len();
        let stops = n + 3;
        let at = match self.focus {
            Focus::Field(i) => i,
            Focus::Scan => n,
            Focus::Defaults => n + 1,
            Focus::Cancel => n + 2,
        };
        let next = if forward {
            (at + 1) % stops
        } else {
            (at + stops - 1) % stops
        };
        self.focus = match next.checked_sub(n) {
            None => Focus::Field(next),
            Some(0) => Focus::Scan,
            Some(1) => Focus::Defaults,
            _ => Focus::Cancel,
        };
        if let Focus::Field(i) = self.focus {
            self.scroll_to(i);
        }
    }

    fn scroll_to(&mut self, i: usize) {
        if i < self.top {
            self.top = i;
        } else if i >= self.top + VISIBLE_FIELDS {
            self.top = i + 1 - VISIBLE_FIELDS;
        }
    }
}

/// Two forms are equal when they show the same thing (the waiting request
/// is not compared: it holds a check, which has no equality).
impl PartialEq for ParamsForm {
    fn eq(&self, other: &Self) -> bool {
        self.check_id == other.check_id
            && self.fields == other.fields
            && self.focus == other.focus
            && self.top == other.top
            && self.attempted == other.attempted
            && self.target == other.target
    }
}

impl Eq for ParamsForm {}

/// A stored value as typed text (a break shown as [`BREAK_GLYPH`]).
fn shown(v: &[u8]) -> String {
    String::from_utf8_lossy(v)
        .chars()
        .map(|c| {
            if matches!(c, '\r' | '\n' | '\0') {
                BREAK_GLYPH
            } else {
                c
            }
        })
        .collect()
}

/// `name = value · name = (none)` for the Ran card and the Apprentice's
/// Check card: a `secret` value is `•••`, every value escaped and cut at
/// 40 cells; `None` when the check declares no parameters.
pub fn params_line(specs: &[ParamSpec], values: &CheckParams) -> Option<String> {
    if specs.is_empty() {
        return None;
    }
    let parts: Vec<String> = specs
        .iter()
        .map(|s| {
            let v = match values.get(&s.name).filter(|v| !v.is_empty()) {
                None => "(none)".to_owned(),
                Some(_) if s.secret => "•••".to_owned(),
                Some(v) => {
                    let t = crate::ui::escape::escaped_text(&String::from_utf8_lossy(v));
                    crate::tools::proxy::columns::fit(&t, 40)
                }
            };
            format!("{} = {v}", s.name)
        })
        .collect();
    Some(parts.join(" · "))
}

#[cfg(test)]
#[path = "scan_params_tests.rs"]
mod tests;
