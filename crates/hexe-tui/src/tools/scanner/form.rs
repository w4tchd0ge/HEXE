//! The **Rerun with changes…** form (Q5, `docs/ux/menu-layout.md` §5.1,
//! mock 4 of `docs/design/lens-shell-additions.md`): a modal over the scan
//! tasks, filled from a task's [`ScanSpec`], editing a **copy** of it.
//!
//! Fields in Tab order: Check, Point, Recipe (dropdowns), Max requests
//! (number), Calibrate (toggle + control samples), Shared cookies (toggle),
//! Target (text, with its live scope state), then `[ Run ]` (default),
//! `[ Run as it was ]` and `[ Cancel ]`. A changed field carries `▎ was …`
//! (`* was …` with plain glyphs), so the mark survives 16 colours and
//! `none`. The form holds no engine: the Scanner tool fills its
//! [`FormEnv`] (the checks that join the chosen point, the registry's
//! current check, the scope state) after every change.

use std::sync::Arc;
use std::time::Duration;

use hexe_core::insertion::InsertionPoint;
use hexe_core::scanner::task::{parse_target, target_text};
use hexe_core::scanner::{
    Check, RecipeChoice, RunOverrides, ScanId, ScanSpec, MAX_CONTROL_SAMPLES, MAX_OVERRIDE_REQUESTS,
};
use hexe_core::send::{Throttle, MAX_PACE_MS};

use crate::action::Action;
use crate::engine::{RequestId, ScanFormOptions};
use crate::keymap::chord::Key;
use crate::keymap::Mods;
use crate::tools::duration::{ms_label, parse_ms};
use crate::tools::recast::input::{InputOutcome, LineInput};

/// A field (or button) of the form, in Tab order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    /// The check dropdown.
    Check,
    /// The point dropdown.
    Point,
    /// The recipe dropdown.
    Recipe,
    /// The request budget.
    MaxRequests,
    /// Base inter-request delay, in milliseconds (RT1).
    Delay,
    /// Random jitter added to the base delay, in milliseconds (RT1).
    Jitter,
    /// Calibrate on/off and its control samples.
    Calibrate,
    /// Shared cookie jar on/off.
    SharedCookies,
    /// The target URL (editable, user decision 2026-11-18).
    Target,
    /// `[ Run ]`.
    Run,
    /// `[ Run as it was ]`.
    RunAsWas,
    /// `[ Cancel ]`.
    Cancel,
    /// The scan parameters (SC5 §3; only for a check that declares any,
    /// after Recipe in Tab order; last here so the other fields' mouse
    /// numbers stay).
    Params,
}

/// Every field (the mouse numbers); see [`RerunForm::tab_order`].
pub const ORDER: [Field; 13] = [
    Field::Check,
    Field::Point,
    Field::Recipe,
    Field::Params,
    Field::MaxRequests,
    Field::Delay,
    Field::Jitter,
    Field::Calibrate,
    Field::SharedCookies,
    Field::Target,
    Field::Run,
    Field::RunAsWas,
    Field::Cancel,
];

impl Field {
    /// Its index in [`ORDER`] (the mouse action's number).
    pub fn index(self) -> u8 {
        ORDER
            .iter()
            .position(|f| *f == self)
            .and_then(|i| u8::try_from(i).ok())
            .unwrap_or(0)
    }

    /// The field at `i`.
    pub fn at(i: u8) -> Option<Self> {
        ORDER.get(usize::from(i)).copied()
    }

    /// The label column text.
    pub fn label(self) -> &'static str {
        match self {
            Self::Check => "Check",
            Self::Point => "Point",
            Self::Recipe => "Recipe",
            Self::MaxRequests => "Max requests",
            Self::Delay => "Delay",
            Self::Jitter => "Jitter",
            Self::Calibrate => "Calibrate",
            Self::SharedCookies => "Shared cookies",
            Self::Target => "Target",
            Self::Run => "[ Run ]",
            Self::RunAsWas => "[ Run as it was ]",
            Self::Cancel => "[ Cancel ]",
            Self::Params => "Parameters",
        }
    }

    /// True for the three dropdowns (and the Parameters row, which opens
    /// the params form the same way).
    pub fn is_dropdown(self) -> bool {
        matches!(
            self,
            Self::Check | Self::Point | Self::Recipe | Self::Params
        )
    }

    /// True for the three buttons.
    pub fn is_button(self) -> bool {
        matches!(self, Self::Run | Self::RunAsWas | Self::Cancel)
    }
}

/// Which check the form runs.
#[derive(Debug, Clone)]
pub enum CheckPick {
    /// The check as the task ran it (the kept clone).
    AsRun,
    /// The registry's current check of the same id.
    Current,
    /// Another check that joins the point.
    Other(Box<Check>),
}

/// Whether the edited target is in scope (the scope as it is now).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ScopeState {
    /// Not known (no engine).
    #[default]
    Unknown,
    /// In scope.
    In,
    /// Out of scope.
    Out,
    /// The target text does not parse.
    Bad(String),
}

/// What the form needs from the engine, recomputed by the tool after each
/// change (render stays a pure read).
#[derive(Debug, Clone, Default)]
pub struct FormEnv {
    /// The checks that join the chosen point (the dropdown join).
    pub offered: Vec<Check>,
    /// The registry's check with the task's check id, if loaded.
    pub current: Option<Check>,
    /// The edited target's scope state.
    pub scope: ScopeState,
    /// `[scanner] intrusive_checks`.
    pub intrusive_on: bool,
    /// The project scope now (the params form's URL rule, SC5).
    pub scope_now: Option<Arc<hexe_core::scope::Scope>>,
}

/// One row of an open dropdown.
#[derive(Debug, Clone)]
pub struct PickRow {
    /// What it reads.
    pub label: String,
    /// What it picks.
    pub value: PickValue,
}

/// What a dropdown row picks.
#[derive(Debug, Clone)]
pub enum PickValue {
    /// A check.
    Check(CheckPick),
    /// A point (index into the discovered points).
    Point(usize),
    /// A recipe choice.
    Recipe(RecipeChoice),
}

/// An open dropdown.
#[derive(Debug, Clone)]
pub struct Picker {
    /// The field it belongs to.
    pub field: Field,
    /// Its rows.
    pub rows: Vec<PickRow>,
    /// The highlighted row.
    pub sel: usize,
}

/// What feeding the form an action asks the tool to do.
#[derive(Debug)]
pub enum FormOutcome {
    /// Nothing more (the form changed or ignored it).
    Stay,
    /// Close the form (Cancel / Esc).
    Close,
    /// Run this edited spec as a rerun of the form's task.
    Run(Box<ScanSpec>),
    /// Run the task's spec as it was.
    RunAsWas,
    /// `[ Run ]` was pressed while blocked: say why.
    Blocked(String),
}

/// The open form.
#[derive(Debug, Clone)]
pub struct RerunForm {
    /// The task it reruns.
    pub task: ScanId,
    /// `was N of M requests · K issues`.
    pub was: (usize, usize, u32),
    /// The task's spec, as it ran.
    pub orig: Arc<ScanSpec>,
    /// The focused field.
    pub focus: Field,
    /// The check.
    pub check: CheckPick,
    /// The point.
    pub point: InsertionPoint,
    /// The recipe.
    pub recipe: RecipeChoice,
    /// The typed budget (digits).
    pub max: String,
    /// The typed base inter-request delay, in milliseconds (RT1; digits).
    pub delay: String,
    /// The typed jitter, in milliseconds (RT1; digits, `0` is a fixed delay).
    pub jitter: String,
    /// Calibrate.
    pub calibrate: bool,
    /// Control samples.
    pub samples: usize,
    /// Shared cookie jar.
    pub shared: bool,
    /// The target text.
    pub target: LineInput,
    /// The choices, once the engine answered (`None`: loading).
    pub options: Option<ScanFormOptions>,
    /// The pending choices request.
    pub request: Option<RequestId>,
    /// The open dropdown.
    pub picker: Option<Picker>,
    /// What the engine says (checks, scope).
    pub env: FormEnv,
    /// The last refusal, shown on the message row until the next edit.
    pub said: Option<String>,
    /// The scan parameters the rerun runs with (SC5 §3).
    pub params: hexe_core::scanner::CheckParams,
    /// The params form, open over this one (the Parameters row).
    pub params_form: Option<Box<crate::scan_params::ParamsForm>>,
}

impl RerunForm {
    /// A form filled from task `task` that ran `spec`.
    pub fn new(task: ScanId, was: (usize, usize, u32), spec: Arc<ScanSpec>) -> Self {
        let orig_params = spec.params.clone();
        let own = spec.check.as_ref().map(|c| *c.run_config());
        let o = spec.overrides;
        let calibrate = o.calibrate.or(own.map(|c| c.calibrate)).unwrap_or(true);
        let samples = o
            .control_samples
            .or(own.map(|c| c.control_samples))
            .unwrap_or(2);
        let shared = o
            .shared_cookies
            .or(own.map(|c| c.shared_cookies))
            .unwrap_or(true);
        // RT1: the send pace is a run-level override (no per-check default).
        let delay = o.throttle.map_or(0, |t| t.base_ms()).to_string();
        let jitter = o.throttle.map_or(0, |t| t.jitter_ms()).to_string();
        Self {
            task,
            was,
            focus: Field::Check,
            check: CheckPick::AsRun,
            point: spec.point.clone(),
            recipe: spec.recipe.clone(),
            max: spec.budget().to_string(),
            delay,
            jitter,
            calibrate,
            samples,
            shared,
            target: LineInput::new(&target_text(&spec.target)),
            orig: spec,
            options: None,
            request: None,
            picker: None,
            env: FormEnv::default(),
            said: None,
            params: orig_params,
            params_form: None,
        }
    }

    /// The chosen check's declared parameters (empty: no Parameters row).
    pub fn param_specs(&self) -> &[hexe_core::scanner::ParamSpec] {
        self.chosen_check().map_or(&[], Check::params)
    }

    /// The fields in Tab order: the Parameters row after Recipe, only for a
    /// check that declares parameters.
    pub fn tab_order(&self) -> Vec<Field> {
        let has = !self.param_specs().is_empty();
        ORDER
            .iter()
            .copied()
            .filter(|f| has || *f != Field::Params)
            .collect()
    }

    /// The Parameters row's value: `name = value · …` (secrets `•••`).
    pub fn params_text(&self) -> String {
        crate::scan_params::params_line(self.param_specs(), &self.params).unwrap_or_default()
    }

    /// The parameter values the rerun sends: only declared names (a
    /// parameter the check no longer declares is dropped).
    fn kept_params(&self) -> hexe_core::scanner::CheckParams {
        let mut out = hexe_core::scanner::CheckParams::new();
        for p in self.param_specs() {
            if let Some(v) = self.params.get(&p.name) {
                out.set(p.name.clone(), v.to_vec());
            }
        }
        out
    }

    /// The check the form would run (`None`: not available).
    pub fn chosen_check(&self) -> Option<&Check> {
        match &self.check {
            CheckPick::AsRun => self.orig.check.as_ref().or(self.env.current.as_ref()),
            CheckPick::Current => self.env.current.as_ref(),
            CheckPick::Other(c) => Some(c),
        }
    }

    /// True when the registry's check differs from the one the task ran.
    pub fn changed_since(&self) -> bool {
        match (&self.orig.check, &self.env.current) {
            (Some(_), Some(cur)) => cur.source_digest() != self.orig.check_digest,
            _ => false,
        }
    }

    /// The Check field's text.
    pub fn check_text(&self) -> String {
        let Some(c) = self.chosen_check() else {
            return "not found".to_owned();
        };
        match &self.check {
            CheckPick::AsRun if self.changed_since() => {
                format!("{} · changed since this run", c.name())
            }
            CheckPick::Current if self.changed_since() => format!("{} · current", c.name()),
            _ => c.name().to_owned(),
        }
    }

    /// A point's label (`param.value q = <script>`).
    pub fn point_label(p: &InsertionPoint) -> String {
        let value = crate::ui::ellipsize(&clean(&p.base_value), 24);
        let mut s = p.context.taxonomy();
        if !p.name.is_empty() && !s.contains(&p.name) {
            s.push(' ');
            s.push_str(&p.name);
        }
        if !value.is_empty() {
            s.push_str(" = ");
            s.push_str(&value);
        }
        s
    }

    /// The Recipe field's text (`none` when the check declares none and the
    /// choice is its default).
    pub fn recipe_text(&self) -> String {
        recipe_label(&self.recipe, self.chosen_check())
    }

    /// The typed budget, if it is a valid one.
    pub fn max_value(&self) -> Result<usize, String> {
        match self.max.parse::<usize>() {
            Ok(n) if (1..=MAX_OVERRIDE_REQUESTS).contains(&n) => Ok(n),
            _ => Err(format!("Max requests: 1 to {MAX_OVERRIDE_REQUESTS}")),
        }
    }

    /// The typed base delay in milliseconds (empty is 0), if valid (RT1).
    fn delay_value(&self) -> Result<u64, String> {
        pace_field(&self.delay, "Delay")
    }

    /// The typed jitter in milliseconds (empty is 0), if valid (RT1).
    fn jitter_value(&self) -> Result<u64, String> {
        pace_field(&self.jitter, "Jitter")
    }

    /// The run-level send throttle (RT1), or `None` when it is off (both
    /// zero). `Err` if either value does not parse.
    pub fn throttle_value(&self) -> Result<Option<Throttle>, String> {
        let base = self.delay_value()?;
        let jitter = self.jitter_value()?;
        Ok((base > 0 || jitter > 0).then(|| Throttle::new(base, jitter)))
    }

    /// The edited spec, or why it cannot be built.
    pub fn build(&self) -> Result<ScanSpec, String> {
        let mut spec = (*self.orig).clone();
        if spec.base.is_none() {
            return Err("The request is no longer available".to_owned());
        }
        match &self.check {
            CheckPick::AsRun if spec.check.is_none() => match &self.env.current {
                Some(c) => spec.set_check(c.clone()),
                None => return Err("Check not found · pick another".to_owned()),
            },
            CheckPick::AsRun => {}
            CheckPick::Current => match &self.env.current {
                Some(c) => spec.set_check(c.clone()),
                None => return Err("Check not found · pick another".to_owned()),
            },
            CheckPick::Other(c) => spec.set_check((**c).clone()),
        }
        spec.point = self.point.clone();
        spec.recipe = self.recipe.clone();
        spec.params = self.kept_params();
        let max = self.max_value()?;
        let target = parse_target(self.target.text()).map_err(|e| format!("Target: {e}"))?;
        if target.host != spec.target.host {
            spec.target.sni_override = None;
        }
        spec.target.scheme = target.scheme;
        spec.target.host = target.host;
        spec.target.port = target.port;
        // Overrides only where the value differs from the check's own.
        let own = spec.check.as_ref().map(|c| *c.run_config());
        let differ = |v: bool, own: Option<bool>| (own != Some(v)).then_some(v);
        spec.overrides = RunOverrides {
            calibrate: differ(self.calibrate, own.map(|c| c.calibrate)),
            control_samples: (own.map(|c| c.control_samples) != Some(self.samples))
                .then_some(self.samples),
            max_requests: (own.map(|c| c.max_requests) != Some(max)).then_some(max),
            shared_cookies: differ(self.shared, own.map(|c| c.shared_cookies)),
            // RT1: a run-level setting (no per-check default to diff against).
            throttle: self.throttle_value()?,
        };
        Ok(spec)
    }

    /// Why `[ Run ]` is disabled, if it is.
    pub fn blocker(&self) -> Option<String> {
        if self.options.is_none() {
            return Some("loading…".to_owned());
        }
        if self.orig.base.is_none() {
            return Some("The request is no longer available".to_owned());
        }
        let Some(check) = self.chosen_check() else {
            return Some("Check not found · pick another".to_owned());
        };
        if !check.fits_point(&self.point) {
            return Some(format!("not for {}", self.point.context.taxonomy()));
        }
        if check.is_intrusive() && !self.env.intrusive_on {
            return Some("Intrusive checks are off in Settings".to_owned());
        }
        if let Err(e) = self.max_value() {
            return Some(e);
        }
        if let Err(e) = self.throttle_value() {
            return Some(e);
        }
        // SC5 §3: a required parameter without a value (the check may now
        // declare one the task never had).
        if let Some(missing) = check.missing_params(&self.kept_params()).first() {
            return Some(format!("Parameters: {missing} is required"));
        }
        // SCOPE-MAN: out of scope no longer blocks the form; Run asks
        // (manual enforcement on) or runs held to that one target.
        if let ScopeState::Bad(e) = &self.env.scope {
            return Some(format!("Target: {e}"));
        }
        None
    }

    /// The changed fields' old values (`was …`), by field.
    pub fn was_text(&self, field: Field) -> Option<String> {
        let o = &self.orig;
        let own = o.check.as_ref().map(|c| *c.run_config());
        match field {
            Field::Check => {
                let changed = match &self.check {
                    CheckPick::AsRun => false,
                    CheckPick::Current => true,
                    CheckPick::Other(c) => c.id() != o.check_id,
                };
                changed.then(|| o.check_name.clone())
            }
            Field::Point => (self.point.span != o.point.span
                || self.point.context != o.point.context)
                .then(|| Self::point_label(&o.point)),
            Field::Recipe => {
                let was = recipe_label(&o.recipe, o.check.as_ref());
                (self.recipe_text() != was).then_some(was)
            }
            Field::MaxRequests => {
                let was = o.budget();
                (self.max_value().ok() != Some(was)).then(|| was.to_string())
            }
            Field::Delay => {
                let was = o.overrides.throttle.map_or(0, |t| t.base_ms());
                (self.delay_value().ok() != Some(was)).then(|| ms_label(Duration::from_millis(was)))
            }
            Field::Jitter => {
                let was = o.overrides.throttle.map_or(0, |t| t.jitter_ms());
                (self.jitter_value().ok() != Some(was))
                    .then(|| ms_label(Duration::from_millis(was)))
            }
            Field::Calibrate => {
                let cal = o.overrides.calibrate.or(own.map(|c| c.calibrate));
                let n = o
                    .overrides
                    .control_samples
                    .or(own.map(|c| c.control_samples));
                (cal != Some(self.calibrate) || (self.calibrate && n != Some(self.samples)))
                    .then(|| calibrate_text(cal.unwrap_or(true), n.unwrap_or(2)))
            }
            Field::SharedCookies => {
                let was = o.overrides.shared_cookies.or(own.map(|c| c.shared_cookies));
                (was != Some(self.shared)).then(|| on_off(was.unwrap_or(true)).to_owned())
            }
            Field::Target => {
                let was = target_text(&o.target);
                (self.target.text().trim() != was).then_some(was)
            }
            Field::Params => {
                let was = o
                    .check
                    .as_ref()
                    .and_then(|c| crate::scan_params::params_line(c.params(), &o.params))?;
                (self.params_text() != was).then_some(was)
            }
            _ => None,
        }
    }

    /// True when any field differs from the task's run.
    pub fn any_changed(&self) -> bool {
        ORDER.iter().any(|f| self.was_text(*f).is_some())
    }

    /// The rows of `field`'s dropdown.
    fn rows(&self, field: Field) -> Vec<PickRow> {
        match field {
            Field::Check => {
                let mut rows = Vec::new();
                let name = self
                    .orig
                    .check
                    .as_ref()
                    .or(self.env.current.as_ref())
                    .map_or_else(|| self.orig.check_name.clone(), |c| c.name().to_owned());
                if self.changed_since() {
                    rows.push(PickRow {
                        label: format!("{name} · as run"),
                        value: PickValue::Check(CheckPick::AsRun),
                    });
                    rows.push(PickRow {
                        label: format!("{name} · current"),
                        value: PickValue::Check(CheckPick::Current),
                    });
                } else if self.orig.check.is_some() || self.env.current.is_some() {
                    rows.push(PickRow {
                        label: name,
                        value: PickValue::Check(CheckPick::AsRun),
                    });
                }
                for c in &self.env.offered {
                    if c.id() == self.orig.check_id {
                        continue;
                    }
                    rows.push(PickRow {
                        label: c.name().to_owned(),
                        value: PickValue::Check(CheckPick::Other(Box::new(c.clone()))),
                    });
                }
                rows
            }
            Field::Point => self
                .options
                .as_ref()
                .map(|o| {
                    o.points
                        .iter()
                        .enumerate()
                        .map(|(i, p)| PickRow {
                            label: Self::point_label(p),
                            value: PickValue::Point(i),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            Field::Recipe => {
                let mut rows = Vec::new();
                if let Some(r) = self.chosen_check().and_then(Check::recipe) {
                    rows.push(PickRow {
                        label: format!("check default ({})", r.name),
                        value: PickValue::Recipe(RecipeChoice::CheckDefault),
                    });
                    rows.push(PickRow {
                        label: "none".into(),
                        value: PickValue::Recipe(RecipeChoice::None),
                    });
                } else {
                    rows.push(PickRow {
                        label: "none".into(),
                        value: PickValue::Recipe(RecipeChoice::CheckDefault),
                    });
                }
                if let Some(o) = &self.options {
                    for (name, recipe) in &o.recipes {
                        rows.push(PickRow {
                            label: name.clone(),
                            value: PickValue::Recipe(RecipeChoice::Named {
                                name: name.clone(),
                                recipe: recipe.clone(),
                            }),
                        });
                    }
                }
                rows
            }
            _ => Vec::new(),
        }
    }

    /// The row of `rows` that matches the field's current value.
    fn current_row(&self, field: Field, rows: &[PickRow]) -> usize {
        rows.iter()
            .position(|r| match (&r.value, field) {
                (PickValue::Check(p), Field::Check) => match (p, &self.check) {
                    (CheckPick::AsRun, CheckPick::AsRun)
                    | (CheckPick::Current, CheckPick::Current) => true,
                    (CheckPick::Other(a), CheckPick::Other(b)) => a.id() == b.id(),
                    _ => false,
                },
                (PickValue::Point(i), Field::Point) => self
                    .options
                    .as_ref()
                    .and_then(|o| o.points.get(*i))
                    .is_some_and(|p| p.span == self.point.span && p.context == self.point.context),
                (PickValue::Recipe(c), Field::Recipe) => {
                    recipe_label(c, self.chosen_check()) == self.recipe_text()
                }
                _ => false,
            })
            .unwrap_or(0)
    }

    /// Opens `field`'s dropdown (no-op for other fields or with no rows);
    /// the Parameters row opens the params form instead.
    pub fn open_picker(&mut self, field: Field) {
        if !field.is_dropdown() {
            return;
        }
        if field == Field::Params {
            self.open_params();
            return;
        }
        self.focus = field;
        let rows = self.rows(field);
        if rows.is_empty() {
            self.said = Some(if self.options.is_none() {
                "loading…".to_owned()
            } else {
                "Nothing else to pick".to_owned()
            });
            return;
        }
        let sel = self.current_row(field, &rows);
        self.picker = Some(Picker { field, rows, sel });
    }

    /// Picks row `i` of the open dropdown and closes it.
    pub fn pick(&mut self, i: usize) {
        let Some(picker) = self.picker.take() else {
            return;
        };
        let Some(row) = picker.rows.into_iter().nth(i) else {
            return;
        };
        self.apply(row.value);
    }

    fn apply(&mut self, value: PickValue) {
        self.said = None;
        match value {
            PickValue::Check(p) => self.check = p,
            PickValue::Point(i) => {
                if let Some(p) = self.options.as_ref().and_then(|o| o.points.get(i)) {
                    self.point = p.clone();
                }
            }
            PickValue::Recipe(c) => self.recipe = c,
        }
    }

    /// Steps `field`'s value to the next (or previous) dropdown row in place.
    fn cycle(&mut self, field: Field, forward: bool) {
        let rows = self.rows(field);
        if rows.is_empty() {
            return;
        }
        let at = self.current_row(field, &rows);
        let n = rows.len();
        let next = if forward {
            (at + 1) % n
        } else {
            (at + n - 1) % n
        };
        if let Some(row) = rows.into_iter().nth(next) {
            self.apply(row.value);
        }
    }

    fn step_focus(&mut self, forward: bool) {
        let order = self.tab_order();
        let n = order.len().max(1);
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

    /// Opens the params form over this one, filled with the rerun's values.
    pub fn open_params(&mut self) {
        let Some(check) = self.chosen_check().cloned() else {
            return;
        };
        let Some(scope) = self.env.scope_now.clone() else {
            self.said = Some("Parameters · the scope is still loading".to_owned());
            return;
        };
        let in_scope = matches!(self.env.scope, ScopeState::In);
        let target = self.target.text().trim().to_owned();
        self.focus = Field::Params;
        self.params_form = crate::scan_params::ParamsForm::for_rerun(
            &check,
            target,
            in_scope,
            &self.params,
            scope,
        )
        .map(Box::new);
    }

    fn adjust_max(&mut self, delta: i64) {
        let now = self.max.parse::<i64>().unwrap_or(0);
        let max = i64::try_from(MAX_OVERRIDE_REQUESTS).unwrap_or(1000);
        self.max = (now + delta).clamp(1, max).to_string();
    }

    fn adjust_samples(&mut self, delta: i64) {
        let max = i64::try_from(MAX_CONTROL_SAMPLES).unwrap_or(8);
        let now = i64::try_from(self.samples).unwrap_or(0);
        self.samples = usize::try_from((now + delta).clamp(0, max)).unwrap_or(0);
    }

    fn adjust_delay(&mut self, delta: i64) {
        self.delay = step_ms(&self.delay, delta);
    }

    fn adjust_jitter(&mut self, delta: i64) {
        self.jitter = step_ms(&self.jitter, delta);
    }

    /// Presses `button`.
    fn press(&mut self, button: Field) -> FormOutcome {
        match button {
            Field::Cancel => FormOutcome::Close,
            Field::RunAsWas => FormOutcome::RunAsWas,
            Field::Run => {
                if let Some(why) = self.blocker() {
                    self.said = Some(why.clone());
                    return FormOutcome::Blocked(why);
                }
                match self.build() {
                    Ok(spec) => FormOutcome::Run(Box::new(spec)),
                    Err(e) => {
                        self.said = Some(e.clone());
                        FormOutcome::Blocked(e)
                    }
                }
            }
            _ => FormOutcome::Stay,
        }
    }

    /// Feeds the form an action (keys while it is open, and its clicks).
    pub fn handle(&mut self, action: &Action) -> FormOutcome {
        use crate::action::ScannerCmd as S;
        // The params form, open over this one, takes every action.
        if let Some(pf) = self.params_form.as_mut() {
            match pf.handle(action) {
                crate::scan_params::Outcome::Done(values) => {
                    self.params = values;
                    self.params_form = None;
                    self.said = None;
                }
                crate::scan_params::Outcome::Close => self.params_form = None,
                crate::scan_params::Outcome::Refused(why) => self.said = Some(why),
                crate::scan_params::Outcome::Edited | crate::scan_params::Outcome::Run(_) => {}
            }
            return FormOutcome::Stay;
        }
        // The open dropdown takes the keys first.
        if let Some(p) = self.picker.as_mut() {
            let n = p.rows.len().max(1);
            match action {
                Action::Cancel => {
                    self.picker = None;
                    return FormOutcome::Stay;
                }
                Action::Confirm => {
                    let sel = p.sel;
                    self.pick(sel);
                    return FormOutcome::Stay;
                }
                Action::ScrollUp => p.sel = (p.sel + n - 1) % n,
                Action::ScrollDown | Action::FocusNext => p.sel = (p.sel + 1) % n,
                Action::FocusPrev => p.sel = (p.sel + n - 1) % n,
                Action::Key(c) => match c.key {
                    Key::Esc => self.picker = None,
                    Key::Enter | Key::Char(' ') if c.mods == Mods::NONE => {
                        let sel = p.sel;
                        self.pick(sel);
                    }
                    Key::Up => p.sel = (p.sel + n - 1) % n,
                    Key::Down => p.sel = (p.sel + 1) % n,
                    Key::Home => p.sel = 0,
                    Key::End => p.sel = n - 1,
                    _ => {
                        // Letters jump to the next row that starts with it.
                        if let Some(ch) = c.text().map(|c| c.to_ascii_lowercase()) {
                            let start = p.sel + 1;
                            if let Some(j) = (0..n).map(|k| (start + k) % n).find(|j| {
                                p.rows[*j]
                                    .label
                                    .chars()
                                    .next()
                                    .is_some_and(|f| f.to_ascii_lowercase() == ch)
                            }) {
                                p.sel = j;
                            }
                        }
                    }
                },
                Action::Scanner(S::FormPick(i)) => self.pick(usize::from(*i)),
                // A click elsewhere in the form closes the dropdown first.
                Action::Scanner(S::FormField(_) | S::FormOpen(_) | S::FormButton(_)) => {
                    self.picker = None;
                    return self.handle(action);
                }
                _ => {}
            }
            return FormOutcome::Stay;
        }
        match action {
            Action::Scanner(S::FormField(i)) => {
                if let Some(f) = Field::at(*i) {
                    self.focus = f;
                }
                return FormOutcome::Stay;
            }
            Action::Scanner(S::FormOpen(i)) => {
                if let Some(f) = Field::at(*i) {
                    self.open_picker(f);
                }
                return FormOutcome::Stay;
            }
            Action::Scanner(S::FormButton(k)) => {
                let button = match k {
                    0 => Field::Run,
                    1 => Field::RunAsWas,
                    _ => Field::Cancel,
                };
                self.focus = button;
                return self.press(button);
            }
            Action::Scanner(S::FormPick(_)) => return FormOutcome::Stay,
            Action::FocusNext => {
                self.step_focus(true);
                return FormOutcome::Stay;
            }
            Action::FocusPrev => {
                self.step_focus(false);
                return FormOutcome::Stay;
            }
            Action::Cancel => return FormOutcome::Close,
            Action::Confirm => return self.enter(),
            Action::ScrollUp => return self.updown(-1),
            Action::ScrollDown => return self.updown(1),
            _ => {}
        }
        let Action::Key(chord) = action else {
            // Paste and select-all reach the target field.
            if self.focus == Field::Target {
                self.said = None;
                self.target.handle(action);
            }
            return FormOutcome::Stay;
        };
        let plain = chord.mods == Mods::NONE;
        let shift = chord.mods.shift && !chord.mods.ctrl && !chord.mods.alt;
        match chord.key {
            Key::Esc => return FormOutcome::Close,
            Key::Tab => {
                self.step_focus(true);
                return FormOutcome::Stay;
            }
            Key::BackTab => {
                self.step_focus(false);
                return FormOutcome::Stay;
            }
            Key::Enter if plain => return self.enter(),
            Key::Up if plain || shift => return self.updown(if shift { -10 } else { -1 }),
            Key::Down if plain || shift => return self.updown(if shift { 10 } else { 1 }),
            _ => {}
        }
        self.said = None;
        match self.focus {
            Field::Target => {
                if let InputOutcome::Commit = self.target.handle(action) {
                    self.step_focus(true);
                }
            }
            f if f.is_dropdown() => match chord.key {
                Key::Char(' ') if plain => self.open_picker(f),
                Key::Left if plain => self.cycle(f, false),
                Key::Right if plain => self.cycle(f, true),
                _ => {}
            },
            Field::MaxRequests => match chord.key {
                Key::Char(c) if c.is_ascii_digit() && plain => {
                    if self.max.len() < 4 {
                        self.max.push(c);
                    } else {
                        self.max = c.to_string();
                    }
                }
                Key::Backspace => {
                    self.max.pop();
                }
                Key::Delete => self.max.clear(),
                Key::Left if plain => self.adjust_max(-1),
                Key::Right if plain => self.adjust_max(1),
                _ => {}
            },
            Field::Delay => match chord.key {
                Key::Char(c) if c.is_ascii_digit() && plain => {
                    if self.delay.len() < 6 {
                        self.delay.push(c);
                    } else {
                        self.delay = c.to_string();
                    }
                }
                Key::Backspace => {
                    self.delay.pop();
                }
                Key::Delete => self.delay.clear(),
                Key::Left if plain => self.adjust_delay(-1),
                Key::Right if plain => self.adjust_delay(1),
                _ => {}
            },
            Field::Jitter => match chord.key {
                Key::Char(c) if c.is_ascii_digit() && plain => {
                    if self.jitter.len() < 6 {
                        self.jitter.push(c);
                    } else {
                        self.jitter = c.to_string();
                    }
                }
                Key::Backspace => {
                    self.jitter.pop();
                }
                Key::Delete => self.jitter.clear(),
                Key::Left if plain => self.adjust_jitter(-1),
                Key::Right if plain => self.adjust_jitter(1),
                _ => {}
            },
            Field::Calibrate => match chord.key {
                Key::Left | Key::Right | Key::Char(' ') if plain => {
                    self.calibrate = !self.calibrate;
                }
                Key::Char(c) if c.is_ascii_digit() && plain => {
                    let n = c.to_digit(10).map_or(0, |d| d as usize);
                    self.samples = n.min(MAX_CONTROL_SAMPLES);
                    self.calibrate = true;
                }
                _ => {}
            },
            Field::SharedCookies => {
                if matches!(chord.key, Key::Left | Key::Right | Key::Char(' ')) && plain {
                    self.shared = !self.shared;
                }
            }
            b if b.is_button() => match chord.key {
                Key::Char(' ') if plain => return self.press(b),
                Key::Left if plain => {
                    self.focus = match b {
                        Field::Cancel => Field::RunAsWas,
                        _ => Field::Run,
                    }
                }
                Key::Right if plain => {
                    self.focus = match b {
                        Field::Run => Field::RunAsWas,
                        _ => Field::Cancel,
                    }
                }
                _ => {}
            },
            _ => {}
        }
        FormOutcome::Stay
    }

    /// Enter: opens a dropdown, presses a button, else moves on.
    fn enter(&mut self) -> FormOutcome {
        match self.focus {
            f if f.is_dropdown() => {
                self.open_picker(f);
                FormOutcome::Stay
            }
            b if b.is_button() => self.press(b),
            _ => {
                self.step_focus(true);
                FormOutcome::Stay
            }
        }
    }

    /// Up / down: a number moves by `delta`; elsewhere the focus moves.
    fn updown(&mut self, delta: i64) -> FormOutcome {
        match self.focus {
            Field::MaxRequests => self.adjust_max(-delta),
            Field::Delay => self.adjust_delay(-delta),
            Field::Jitter => self.adjust_jitter(-delta),
            Field::Calibrate => self.adjust_samples(-delta.signum()),
            _ => self.step_focus(delta > 0),
        }
        FormOutcome::Stay
    }
}

/// Parses a typed millisecond pace field (RT1); empty is `0`. `Err` with a
/// short reason if it is not a number or exceeds [`MAX_PACE_MS`].
fn pace_field(text: &str, what: &str) -> Result<u64, String> {
    let t = text.trim();
    if t.is_empty() {
        return Ok(0);
    }
    let ms = u64::try_from(
        parse_ms(t)
            .map_err(|_| format!("{what}: a number of milliseconds"))?
            .as_millis(),
    )
    .unwrap_or(u64::MAX);
    if ms > MAX_PACE_MS {
        return Err(format!("{what}: at most {MAX_PACE_MS} ms"));
    }
    Ok(ms)
}

/// Steps a typed ms field by `delta` steps of 50 ms, clamped to
/// `0..=MAX_PACE_MS`.
fn step_ms(text: &str, delta: i64) -> String {
    let now = text.trim().parse::<i64>().unwrap_or(0);
    let max = i64::try_from(MAX_PACE_MS).unwrap_or(600_000);
    (now + delta * 50).clamp(0, max).to_string()
}

/// `on` / `off`.
pub fn on_off(v: bool) -> &'static str {
    if v {
        "on"
    } else {
        "off"
    }
}

/// `on  2 control samples` / `off`.
pub fn calibrate_text(on: bool, samples: usize) -> String {
    if on {
        let s = if samples == 1 { "" } else { "s" };
        format!("on  {samples} control sample{s}")
    } else {
        "off".to_owned()
    }
}

/// A recipe choice's text given the check it applies to.
pub fn recipe_label(choice: &RecipeChoice, check: Option<&Check>) -> String {
    match choice {
        RecipeChoice::CheckDefault => match check.and_then(Check::recipe) {
            Some(r) => format!("check default ({})", r.name),
            None => "none".to_owned(),
        },
        RecipeChoice::None => "none".to_owned(),
        RecipeChoice::Named { name, .. } => name.clone(),
    }
}

/// Bytes as a one-line, terminal-safe preview (controls escaped).
pub fn clean(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut out = String::new();
    for c in text.chars().take(64) {
        if c.is_control()
            || c == '\u{feff}'
            || ('\u{200b}'..='\u{200f}').contains(&c)
            || ('\u{202a}'..='\u{202e}').contains(&c)
            || ('\u{2066}'..='\u{2069}').contains(&c)
        {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}
