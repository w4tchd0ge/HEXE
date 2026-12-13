//! What the recipe pane shows, derived from the recipe and the last bake
//! (`docs/ux/transmuter-recipe.md` §3, §4, §8): nesting, flow titles, each
//! step's status cell, meta word and detail line, the payload refusals and
//! the humanised step messages. Pure; no I/O, no state of its own.

use hexe_core::ops::{ArgKind, ArgSpec, OpClass, OpError, OpLookup};
use hexe_core::recipe::{
    Profile, Recipe, RecipeError, RecipeErrors, RecipeOp, RunOutput, RunStatus, StepState,
};
use serde_json::Value;

use crate::tools::transmuter::size_label;

/// Flow operations that open a block.
fn opens(op: &str) -> bool {
    matches!(op, "fork" | "subsection")
}

/// One recipe row's shape: where it sits and what its title says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// Open blocks drawn before the title (`│ ` each).
    pub depth: usize,
    /// A merge: the blocks it closes (`└` each).
    pub closes: usize,
    /// A comment (`# text`): no status, no size.
    pub comment: bool,
    /// The title, with a flow step's defining arguments.
    pub title: String,
    /// The summary (`OpDef::summarize`; secrets masked).
    pub summary: String,
    /// `◇ <plugin-id>` for a plugin operation.
    pub plugin: Option<String>,
    /// A merge with nothing open (`! closes nothing`).
    pub closes_nothing: bool,
}

/// An argument's source text as written: a string, or the text inside a
/// one-key table (`{ hex = "0d0a" }`). Secrets are not read here.
pub fn source_of(value: Option<&Value>) -> Option<(Option<&str>, &str)> {
    match value? {
        Value::String(s) => Some((None, s.as_str())),
        Value::Object(map) => {
            let (k, v) = map.iter().next()?;
            v.as_str().map(|s| (Some(k.as_str()), s))
        }
        _ => None,
    }
}

fn text_arg<'a>(op: &'a RecipeOp, key: &str, default: &'a str) -> &'a str {
    source_of(op.args.get(key)).map_or(default, |(_, s)| s)
}

/// Draws control characters of a title as escapes (`\n`), so a row is one
/// line.
fn one_line(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{{{:x}}}", u32::from(c))),
            c => out.push(c),
        }
    }
    out
}

/// Capture groups in a register pattern (`$R0 $R1` on its row): every
/// unescaped `(` outside a class that is not `(?`, or is a named group.
/// An approximation for the row's label; the build counts them exactly.
fn groups(pattern: &str) -> usize {
    let b = pattern.as_bytes();
    let (mut i, mut n, mut class) = (0, 0, false);
    while i < b.len() {
        match b[i] {
            b'\\' => i += 1,
            b'[' if !class => class = true,
            b']' if class => class = false,
            b'(' if !class => {
                let rest = b.get(i + 1..).unwrap_or_default();
                if !rest.starts_with(b"?") || rest.starts_with(b"?P<") || rest.starts_with(b"?<") {
                    n += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    n
}

/// The rows of `recipe`: nesting by the §3.3 rules (a disabled fork opens
/// no block but still pairs a merge; a disabled merge closes nothing),
/// flow titles, summaries.
pub fn rows(recipe: &Recipe, ops: &dyn OpLookup, run: Option<&RunOutput>) -> Vec<Row> {
    // Open blocks, innermost last: `true` for a real (enabled) one.
    let mut stack: Vec<bool> = Vec::new();
    let mut registers = 0usize;
    let mut out = Vec::with_capacity(recipe.operations.len());
    for (i, op) in recipe.operations.iter().enumerate() {
        let real = |s: &[bool]| s.iter().filter(|r| **r).count();
        let def = ops.op(&op.op);
        let meta_title = def
            .as_ref()
            .map_or_else(|| op.op.clone(), |d| d.meta().title.to_owned());
        // A plugin operation, loaded or not (TX-T10): `◇ <plugin-id>`.
        let plugin = match &def {
            Some(d) => d.meta().plugin.then(|| plugin_of(d.meta().id)),
            None => hexe_core::ops::plugin_of(&op.op).map(str::to_owned),
        };
        let mut row = Row {
            depth: real(&stack),
            closes: 0,
            comment: op.op == "comment",
            title: meta_title.clone(),
            summary: String::new(),
            plugin,
            closes_nothing: false,
        };
        match op.op.as_str() {
            "merge" if op.enabled => {
                let all = op.args.get("all").and_then(Value::as_bool).unwrap_or(true);
                if stack.is_empty() {
                    row.closes_nothing = true;
                } else if all {
                    row.closes = real(&stack);
                    stack.clear();
                } else if let Some(r) = stack.pop() {
                    row.closes = usize::from(r);
                }
                row.depth = real(&stack);
            }
            o if opens(o) => {
                stack.push(op.enabled);
            }
            _ => {}
        }
        row.title =
            flow_title(op, &meta_title, recipe, i, run, &mut registers).unwrap_or(meta_title);
        if !row.comment && def.is_some() && !is_flow(&op.op) {
            row.summary = def
                .as_ref()
                .map(|d| d.summarize(&Value::Object(op.args.clone())))
                .unwrap_or_default();
        }
        out.push(row);
    }
    out
}

fn is_flow(op: &str) -> bool {
    matches!(
        op,
        "fork"
            | "merge"
            | "subsection"
            | "register"
            | "label"
            | "jump"
            | "jump-if"
            | "return"
            | "comment"
    )
}

/// `plugin.<plugin-id>.<name>` → `<plugin-id>`.
fn plugin_of(id: &str) -> String {
    hexe_core::ops::plugin_of(id).unwrap_or(id).to_owned()
}

/// The title of a flow step with its defining arguments (§3.3).
fn flow_title(
    op: &RecipeOp,
    title: &str,
    recipe: &Recipe,
    index: usize,
    run: Option<&RunOutput>,
    registers: &mut usize,
) -> Option<String> {
    let arrow = |label: &str| {
        let above = recipe
            .operations
            .iter()
            .take(index)
            .any(|o| o.op == "label" && o.enabled && text_arg(o, "name", "") == label);
        if above {
            "↑"
        } else {
            "↓"
        }
    };
    Some(match op.op.as_str() {
        "comment" => format!("# {}", one_line(text_arg(op, "text", ""))),
        "fork" => format!(
            "{title} {} → {}",
            one_line(text_arg(op, "split", "\\n")),
            one_line(text_arg(op, "join", "\\n"))
        ),
        "subsection" => format!("{title} {}", one_line(text_arg(op, "pattern", ""))),
        "label" => format!("{title} {}", one_line(text_arg(op, "name", ""))),
        "jump" | "jump-if" => {
            let label = text_arg(op, "label", "");
            let max = op
                .args
                .get("max_jumps")
                .and_then(Value::as_i64)
                .unwrap_or(10);
            let count = run
                .and_then(|r| r.steps.get(index))
                .map(|s| format!(" {}/{max}", i64::from(s.runs).min(max)))
                .unwrap_or_default();
            if op.op == "jump" {
                format!("Jump to {} {}{count}", one_line(label), arrow(label))
            } else {
                format!(
                    "Jump if {} to {} {}{count}",
                    one_line(text_arg(op, "pattern", "")),
                    one_line(label),
                    arrow(label)
                )
            }
        }
        "register" => {
            let pattern = text_arg(op, "pattern", "([\\s\\S]*)");
            let n = if op.enabled { groups(pattern) } else { 0 };
            let owned: Vec<String> = (*registers..*registers + n)
                .map(|k| format!("$R{k}"))
                .collect();
            *registers += n;
            format!("{title} {} {}", one_line(pattern), owned.join(" "))
                .trim_end()
                .to_owned()
        }
        _ => return None,
    })
}

// ---- status -------------------------------------------------------------

/// A step's status cell (§3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    /// `✓` ran.
    Ran,
    /// `✗` failed.
    Failed,
    /// `?` needs input.
    NeedsInput,
    /// `○` off.
    Off,
    /// `·` not run.
    NotRun,
    /// `–` skipped.
    Skipped,
    /// Blank: a note (comment, merge, label).
    Note,
}

impl Glyph {
    /// The cell.
    pub fn cell(self) -> &'static str {
        match self {
            Glyph::Ran => "✓",
            Glyph::Failed => "✗",
            Glyph::NeedsInput => "?",
            Glyph::Off => "○",
            Glyph::NotRun => "·",
            Glyph::Skipped => "–",
            Glyph::Note => " ",
        }
    }
}

/// A detail line under a row (§3.1), always shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Detail {
    /// `✗ <message>` (`danger`).
    Error(String),
    /// `? <key>: fill in` (`warn`).
    FillIn(String),
    /// `! <note>` (`warn`).
    Warn(String),
}

impl Detail {
    /// The line as drawn.
    pub fn text(&self) -> String {
        match self {
            Detail::Error(m) => format!("✗ {m}"),
            Detail::FillIn(m) => format!("? {m}"),
            Detail::Warn(m) => format!("! {m}"),
        }
    }
}

/// What a row shows of its state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    /// The status cell.
    pub glyph: Glyph,
    /// The right-aligned meta (`17 B`, `error`, `fill in`, `off`, …).
    pub meta: String,
    /// The detail line, if any.
    pub detail: Option<Detail>,
    /// Drawn `text_disabled`: the last bake no longer matches the recipe.
    pub stale: bool,
}

/// Problems the last build found, per 0-based step.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Problems {
    /// Build errors (argument, flow, cost) by step.
    pub errors: Vec<(usize, String)>,
    /// Arguments to fill in, by step: (key, the line's text).
    pub fill: Vec<(usize, String, String)>,
    /// Payload refusals by step (§8.4).
    pub refused: Vec<(usize, String)>,
}

impl Problems {
    /// Steps with an error or a field to fill in, in order, once each.
    pub fn problem_steps(&self) -> Vec<usize> {
        let mut v: Vec<usize> = self
            .errors
            .iter()
            .map(|(i, _)| *i)
            .chain(self.fill.iter().map(|(i, _, _)| *i))
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// How many arguments are to fill in.
    pub fn to_fill(&self) -> usize {
        self.fill.len()
    }

    /// The first field to fill in of step `i`, if any.
    pub fn fill_of(&self, i: usize) -> Option<&str> {
        self.fill
            .iter()
            .find(|(s, _, _)| *s == i)
            .map(|(_, k, _)| k.as_str())
    }
}

/// `1,000,000`.
pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `126 G`, `268 M`, `4 k`, `512`: work units for a person.
pub fn si(n: u64) -> String {
    match n {
        n if n >= 1_000_000_000 => format!("{} G", n / 1_000_000_000),
        n if n >= 1_000_000 => format!("{} M", n / 1_000_000),
        n if n >= 10_000 => format!("{} k", n / 1_000),
        n => n.to_string(),
    }
}

/// An operation error in the workbench's words (§5, §8.1).
pub fn op_message(error: &OpError) -> String {
    let budgets = Profile::Workbench.budgets();
    match error {
        OpError::Cost { what: "runs", .. } => format!(
            "{} step runs, the workbench limit",
            thousands(u64::from(budgets.runs))
        ),
        OpError::Cost {
            what: "memory",
            need,
            ..
        } => format!(
            "needs {} of memory, the workbench allows {}",
            size_label(usize::try_from(*need).unwrap_or(usize::MAX)),
            size_label(usize::try_from(budgets.memory).unwrap_or(usize::MAX))
        ),
        // Plugin time and Rhai operations say their own budget (QA-TX10-T2).
        OpError::Cost {
            what: "work", need, ..
        } => format!(
            "needs {} work units, the workbench allows {}",
            si(*need),
            si(budgets.work)
        ),
        other => other.to_string(),
    }
}

/// A build error of one step, without its `step N (Title): ` prefix.
fn build_message(error: &RecipeError) -> String {
    match error {
        RecipeError::Arguments { error, .. } => error.to_string(),
        RecipeError::Flow { message, .. } => message.clone(),
        RecipeError::TooCostly { what, need, .. } => {
            let budgets = Profile::Workbench.budgets();
            if *what == "memory" {
                format!(
                    "needs {} of memory, the workbench allows {}",
                    size_label(usize::try_from(*need).unwrap_or(usize::MAX)),
                    size_label(usize::try_from(budgets.memory).unwrap_or(usize::MAX))
                )
            } else {
                format!(
                    "needs {} work units, the workbench allows {}",
                    si(*need),
                    si(budgets.work)
                )
            }
        }
        RecipeError::UnknownOperation { id, .. } => format!("unknown operation \"{id}\""),
        RecipeError::PluginOperation { .. } => {
            "plugin_ops_outside_workbench is off ([transmutations] in config.toml)".to_owned()
        }
        RecipeError::PluginNotLoaded { id, .. } => format!(
            "plugin {} not loaded or off · load it in Extensions",
            hexe_core::ops::plugin_of(id).unwrap_or(id)
        ),
        RecipeError::PluginFaulted { id, reason, .. } => format!(
            "plugin {} {reason} · it is off until you reload it in Extensions",
            hexe_core::ops::plugin_of(id).unwrap_or(id)
        ),
        RecipeError::NotAllowed { what, .. } => format!("{what} is not allowed here"),
        other => other.to_string(),
    }
}

/// The withheld secret's hint of argument `key` (`hmac key`), if the value
/// is a placeholder.
fn withheld_hint<'a>(op: &'a RecipeOp, key: &str) -> Option<&'a str> {
    op.args
        .get(key)?
        .as_object()?
        .get(hexe_core::ops::SECRET_PLACEHOLDER)?
        .as_str()
}

/// What the last workbench build of `recipe` refused, what is left to fill
/// in, and what a payload build would refuse.
pub fn problems(recipe: &Recipe, ops: &dyn OpLookup, built: Option<&RecipeErrors>) -> Problems {
    let mut p = Problems::default();
    for (pos, key) in recipe.missing_arguments(ops) {
        let i = pos.saturating_sub(1);
        let text = match recipe
            .operations
            .get(i)
            .and_then(|op| withheld_hint(op, &key))
        {
            Some(hint) => format!("{key}: withheld secret \"{hint}\" · fill in"),
            None => format!("{key}: fill in"),
        };
        p.fill.push((i, key, text));
    }
    if let Some(errs) = built {
        for e in errs.errors() {
            let Some(pos) = e.position() else { continue };
            let i = pos.saturating_sub(1);
            // A missing argument is a fill-in, not an error.
            if matches!(
                e,
                RecipeError::Arguments {
                    error: hexe_core::ops::ArgsError::Missing { .. },
                    ..
                }
            ) {
                continue;
            }
            if !p.errors.iter().any(|(s, _)| *s == i) {
                p.errors.push((i, build_message(e)));
            }
        }
    }
    p.refused = payload_refusals(recipe, ops);
    p
}

/// The steps a payload consumer would refuse (§8.4), each built alone with
/// [`Profile::Payload`] (a build, no run). Steps that do not build in the
/// workbench either are not counted here (their error shows already).
pub fn payload_refusals(recipe: &Recipe, ops: &dyn OpLookup) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for (i, op) in recipe.operations.iter().enumerate() {
        if !op.enabled {
            continue;
        }
        if matches!(op.op.as_str(), "label" | "jump" | "jump-if") {
            out.push((i, "loops are not allowed in payloads".to_owned()));
            continue;
        }
        if is_flow(&op.op) {
            continue;
        }
        let one = Recipe {
            name: "step".to_owned(),
            description: None,
            operations: vec![op.clone()],
        };
        let Err(errs) = one.build(ops, Profile::Payload) else {
            continue;
        };
        let why = match errs.first() {
            // TX-T17: Magic searches; it only suggests, in the workbench.
            RecipeError::NotAllowed { what, .. } if *what == OpClass::Search.label() => {
                Some("Magic runs in the recipe view only".to_owned())
            }
            RecipeError::NotAllowed { .. } => {
                Some("key derivation and brute force are not allowed in payloads".to_owned())
            }
            // The key first, so it survives a narrow column (QA-TX10-T3).
            RecipeError::PluginOperation { .. } => {
                Some("plugin_ops_outside_workbench is off ([transmutations])".to_owned())
            }
            // A step that cannot build cannot run per payload (QA-TX10-T5).
            e @ (RecipeError::PluginNotLoaded { .. } | RecipeError::PluginFaulted { .. }) => {
                Some(build_message(e))
            }
            RecipeError::TooCostly {
                what, need, have, ..
            } => Some(if *what == "memory" {
                format!(
                    "too costly for a payload: needs {} of memory, a payload allows {}",
                    size_label(usize::try_from(*need).unwrap_or(usize::MAX)),
                    size_label(usize::try_from(*have).unwrap_or(usize::MAX))
                )
            } else {
                format!(
                    "too costly for a payload: needs {} work units, a payload allows {}",
                    si(*need),
                    si(*have)
                )
            }),
            _ => None,
        };
        if let Some(why) = why {
            out.push((i, why));
        }
    }
    out
}

/// Every row's state (§3.2): from the problems when the recipe does not
/// build, else from the last bake (`stale` when the recipe changed since).
pub fn states(
    recipe: &Recipe,
    problems: &Problems,
    run: Option<&RunOutput>,
    stale: bool,
    narrow: bool,
) -> Vec<State> {
    let failed_at = run.and_then(|r| match &r.status {
        RunStatus::Failed {
            position,
            branch,
            error,
            ..
        } => Some((
            position.saturating_sub(1),
            branch.clone(),
            op_message(error),
        )),
        RunStatus::TimedOut { position } => Some((
            position.saturating_sub(1),
            Vec::new(),
            "timed out".to_owned(),
        )),
        _ => None,
    });
    let complete = run.is_some_and(|r| r.status.is_complete());
    recipe
        .operations
        .iter()
        .enumerate()
        .map(|(i, op)| {
            if !op.enabled {
                return State {
                    glyph: Glyph::Off,
                    meta: "off".to_owned(),
                    detail: None,
                    stale: false,
                };
            }
            if let Some((_, msg)) = problems.errors.iter().find(|(s, _)| *s == i) {
                return State {
                    glyph: Glyph::Failed,
                    meta: "error".to_owned(),
                    detail: Some(Detail::Error(msg.clone())),
                    stale: false,
                };
            }
            if let Some((_, _, text)) = problems.fill.iter().find(|(s, _, _)| *s == i) {
                return State {
                    glyph: Glyph::NeedsInput,
                    meta: "fill in".to_owned(),
                    detail: Some(Detail::FillIn(text.clone())),
                    stale: false,
                };
            }
            if op.op == "comment" {
                return State {
                    glyph: Glyph::Note,
                    meta: String::new(),
                    detail: None,
                    stale: false,
                };
            }
            let report = run.and_then(|r| r.steps.get(i));
            let mut st = match report.map(|r| &r.state) {
                Some(StepState::Ran { len, warning }) => {
                    let runs = report.map_or(1, |r| r.runs);
                    let branches = report.and_then(|r| r.branches);
                    let meta = match branches {
                        Some(b) if b.failed > 0 => failed_meta(b.failed, b.total, narrow),
                        _ if runs > 1 => format!("×{runs}  {}", size_label(*len)),
                        _ => size_label(*len),
                    };
                    let detail = warning.map(|w| {
                        if w == "jump limit reached" {
                            let max = op
                                .args
                                .get("max_jumps")
                                .and_then(Value::as_i64)
                                .unwrap_or(10);
                            Detail::Warn(format!("jumped {max} times, fell through"))
                        } else {
                            Detail::Warn(w.to_owned())
                        }
                    });
                    State {
                        glyph: if branches.is_some_and(|b| b.failed > 0) {
                            Glyph::Failed
                        } else {
                            Glyph::Ran
                        },
                        meta,
                        detail,
                        stale: false,
                    }
                }
                Some(StepState::Failed(e)) => {
                    let (meta, detail) = match &failed_at {
                        Some((at, branch, msg)) if *at == i => {
                            let msg = match branch.last() {
                                Some(b) => format!("branch {}: {msg}", b + 1),
                                None => msg.clone(),
                            };
                            ("error".to_owned(), Detail::Error(msg))
                        }
                        _ => {
                            let r = report.map_or((1, 1), |r| (r.failed, r.runs));
                            (
                                if r.1 > 1 {
                                    failed_meta(r.0, r.1, narrow)
                                } else {
                                    "error".to_owned()
                                },
                                Detail::Error(op_message(e)),
                            )
                        }
                    };
                    State {
                        glyph: Glyph::Failed,
                        meta,
                        detail: Some(detail),
                        stale: false,
                    }
                }
                Some(StepState::Note { warning }) => {
                    let rows_merge = op.op == "merge";
                    State {
                        glyph: Glyph::Note,
                        meta: String::new(),
                        detail: warning
                            .filter(|_| !rows_merge)
                            .map(|w| Detail::Warn(w.to_owned())),
                        stale: false,
                    }
                }
                Some(StepState::Off) => State {
                    glyph: Glyph::Off,
                    meta: "off".to_owned(),
                    detail: None,
                    stale: false,
                },
                Some(StepState::NotRun) => {
                    if failed_at.as_ref().is_some_and(|(at, _, _)| *at == i) {
                        let (_, branch, msg) = failed_at.clone().unwrap_or_default();
                        let msg = match branch.last() {
                            Some(b) => format!("branch {}: {msg}", b + 1),
                            None => msg,
                        };
                        State {
                            glyph: Glyph::Failed,
                            meta: "error".to_owned(),
                            detail: Some(Detail::Error(msg)),
                            stale: false,
                        }
                    } else if complete && !is_note(&op.op) {
                        State {
                            glyph: Glyph::Skipped,
                            meta: "skipped".to_owned(),
                            detail: None,
                            stale: false,
                        }
                    } else if is_note(&op.op) {
                        State {
                            glyph: Glyph::Note,
                            meta: String::new(),
                            detail: None,
                            stale: false,
                        }
                    } else {
                        not_run(narrow)
                    }
                }
                None => {
                    if is_note(&op.op) {
                        State {
                            glyph: Glyph::Note,
                            meta: String::new(),
                            detail: None,
                            stale: false,
                        }
                    } else {
                        not_run(narrow)
                    }
                }
            };
            st.stale = stale && report.is_some();
            st
        })
        .collect()
}

fn is_note(op: &str) -> bool {
    matches!(op, "comment" | "merge" | "label")
}

fn not_run(narrow: bool) -> State {
    State {
        glyph: Glyph::NotRun,
        meta: if narrow { "·" } else { "not run" }.to_owned(),
        detail: None,
        stale: false,
    }
}

fn failed_meta(failed: u32, total: u32, narrow: bool) -> String {
    if narrow {
        format!("{failed}/{total} ✗")
    } else {
        format!("{failed} of {total} failed")
    }
}

/// The Output banner of a failed run (§4, §8.1):
/// `✗ Step 5 · Hex decode, branch 2: invalid hex digit 0x75 at byte 0`.
pub fn banner(status: &RunStatus) -> Option<String> {
    match status {
        RunStatus::Failed {
            position,
            title,
            branch,
            error,
        } => {
            // Branches count from 1 on screen (the core's are 0-based).
            let at = match branch.last() {
                Some(b) => format!("{title}, branch {}", b + 1),
                None => title.to_string(),
            };
            Some(format!("✗ Step {position} · {at}: {}", op_message(error)))
        }
        RunStatus::TimedOut { position } => Some(format!("✗ Step {position}: timed out")),
        _ => None,
    }
}

/// The byte offset in the failing top-level step's input to mark, when the
/// error names one and the step is not inside a block.
pub fn error_offset(status: &RunStatus) -> Option<usize> {
    match status {
        RunStatus::Failed { branch, error, .. } if branch.is_empty() => match error {
            OpError::Invalid { offset, .. } | OpError::NotUtf8 { offset } => Some(*offset),
            OpError::Decode(d) => decode_offset(d),
            _ => None,
        },
        _ => None,
    }
}

fn decode_offset(e: &hexe_core::transmuter::DecodeError) -> Option<usize> {
    // The decode errors print `… at byte N`; read it back rather than
    // matching every variant.
    let s = e.to_string();
    let tail = s.rsplit("at byte ").next()?;
    tail.split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

/// The arguments of `op` shown in the form, with their current wire values.
pub fn fields(ops: &dyn OpLookup, op: &RecipeOp) -> Vec<(ArgSpec<'static>, Option<Value>)> {
    let Some(args) = ops.op(&op.op).and_then(|d| d.static_args()) else {
        return Vec::new();
    };
    args.iter()
        .map(|a| (*a, op.args.get(a.key).cloned()))
        .collect()
}

/// A field's value as the collapsed form shows it (secrets masked by the
/// caller).
pub fn value_text(spec: &ArgSpec<'_>, value: Option<&Value>) -> String {
    match (&spec.kind, value) {
        (_, None) if spec.required => String::new(),
        (ArgKind::Bool { default }, v) => {
            let on = v.and_then(Value::as_bool).unwrap_or(*default);
            if on { "[x]" } else { "[ ]" }.to_owned()
        }
        (ArgKind::Int { default, .. }, v) => {
            v.and_then(Value::as_i64).unwrap_or(*default).to_string()
        }
        (ArgKind::Choice { choices, default }, v) => {
            let val = v.and_then(Value::as_str).unwrap_or(default);
            choices
                .iter()
                .find(|c| c.value == val)
                .map_or(val, |c| c.label)
                .to_owned()
        }
        (ArgKind::Text { default, .. }, v) => {
            one_line(v.and_then(Value::as_str).unwrap_or(default))
        }
        (ArgKind::Bytes { default, .. } | ArgKind::Toggle { default, .. }, v) => {
            one_line(source_of(v).map_or(*default, |(_, s)| s))
        }
        // The PC2 kinds read as the shared field widget shows them
        // (`ui::kit::form`): a number, a path, `3 items · a, b`.
        (
            ArgKind::Float { .. }
            | ArgKind::Path { .. }
            | ArgKind::List { .. }
            | ArgKind::Map { .. },
            v,
        ) => {
            let field = hexe_core::field::FieldSpec::from(spec);
            let value = v
                .and_then(|v| field.parse_json(v).ok())
                .unwrap_or_else(|| field.default_value());
            match crate::ui::kit::form::value_text(&field, &value, 48) {
                unset if unset == "unset" => String::new(),
                text => text,
            }
        }
    }
}

/// What the recipe form says when a list or a table argument is typed
/// into: it has no editor for them here (the shared list and map editor
/// is Settings'). The step keeps its value.
pub const UNSUPPORTED_FIELD: &str = "unsupported in this form";

/// The built-in registry (the model tests' registry; the view reads the
/// engine's live one, TX-T10).
#[cfg(test)]
pub fn registry() -> &'static hexe_core::ops::OpRegistry {
    hexe_core::ops::OpRegistry::builtin()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn recipe(steps: &[(&str, Value, bool)]) -> Recipe {
        let mut r = Recipe::new("t");
        for (op, args, on) in steps {
            let mut o = RecipeOp::new(op).with_args(args.clone());
            o.enabled = *on;
            r.operations.push(o);
        }
        r
    }

    #[test]
    fn nesting_follows_forks_and_merges() {
        let r = recipe(&[
            ("fork", json!({}), true),
            ("subsection", json!({"pattern": ":(.*)$"}), true),
            ("md5", json!({}), true),
            ("merge", json!({}), true),
            ("upper-case", json!({}), true),
        ]);
        let rows = rows(&r, registry(), None);
        let depth: Vec<usize> = rows.iter().map(|r| r.depth).collect();
        assert_eq!(depth, [0, 1, 2, 0, 0]);
        assert_eq!(rows[3].closes, 2, "all = true closes both");
        assert_eq!(rows[0].title, "Fork \\n → \\n");
        assert_eq!(rows[1].title, "Subsection :(.*)$");
    }

    #[test]
    fn a_disabled_fork_opens_no_block_but_pairs_its_merge() {
        let r = recipe(&[
            ("fork", json!({}), true),
            ("fork", json!({}), false),
            ("md5", json!({}), true),
            ("merge", json!({"all": false}), true),
            ("md5", json!({}), true),
            ("merge", json!({"all": false}), true),
        ]);
        let rows = rows(&r, registry(), None);
        let depth: Vec<usize> = rows.iter().map(|r| r.depth).collect();
        // The disabled fork's merge closes it (no level), the outer one
        // stays open until the last merge.
        assert_eq!(depth, [0, 1, 1, 1, 1, 0]);
        assert_eq!(rows[3].closes, 0);
        assert_eq!(rows[5].closes, 1);
    }

    #[test]
    fn a_merge_with_nothing_open_says_so_and_a_disabled_one_closes_nothing() {
        let r = recipe(&[
            ("merge", json!({}), true),
            ("fork", json!({}), true),
            ("merge", json!({}), false),
            ("md5", json!({}), true),
        ]);
        let rows = rows(&r, registry(), None);
        assert!(rows[0].closes_nothing);
        assert_eq!(rows[3].depth, 1, "the disabled merge left the fork open");
    }

    #[test]
    fn register_rows_name_the_numbers_they_own() {
        let r = recipe(&[
            ("register", json!({"pattern": "^(\\w+):(\\d)"}), true),
            ("register", json!({"pattern": "(x)"}), true),
            ("comment", json!({"text": "a\nb"}), true),
        ]);
        let rows = rows(&r, registry(), None);
        assert_eq!(rows[0].title, "Register ^(\\w+):(\\d) $R0 $R1");
        assert_eq!(rows[1].title, "Register (x) $R2");
        assert_eq!(rows[2].title, "# a\\nb");
        assert!(rows[2].comment);
    }

    #[test]
    fn states_say_ran_failed_off_and_fill_in() {
        let r = recipe(&[
            ("base64-decode", json!({}), true),
            ("hex-decode", json!({}), true),
            ("md5", json!({}), false),
            ("hmac", json!({}), true),
        ]);
        let p = problems(&r, registry(), None);
        assert_eq!(p.to_fill(), 1);
        assert_eq!(p.fill_of(3), Some("key"));
        let st = states(&r, &p, None, false, false);
        assert_eq!(st[2].glyph, Glyph::Off);
        assert_eq!(st[2].meta, "off");
        assert_eq!(st[3].glyph, Glyph::NeedsInput);
        assert_eq!(
            st[3].detail.as_ref().map(Detail::text).as_deref(),
            Some("? key: fill in")
        );
        assert_eq!(st[0].meta, "not run");
        assert_eq!(states(&r, &p, None, false, true)[0].meta, "·");

        // A run that fails at step 2.
        let ok = recipe(&[
            ("base64-decode", json!({}), true),
            ("hex-decode", json!({}), true),
        ]);
        let built = ok.build(registry(), Profile::Workbench).expect("builds");
        let out = built.run(b"aGk=", &hexe_core::recipe::RunLimits::default());
        let p = problems(&ok, registry(), None);
        let st = states(&ok, &p, Some(&out), false, false);
        assert_eq!(st[0].glyph, Glyph::Ran);
        assert_eq!(st[0].meta, "2 B");
        assert_eq!(st[1].glyph, Glyph::Failed);
        assert_eq!(
            banner(&out.status).as_deref(),
            Some("✗ Step 2 · Hex decode: invalid hex digit 0x68 at byte 0")
        );
        assert_eq!(error_offset(&out.status), Some(0));
    }

    #[test]
    fn payload_refusals_name_loops_and_key_derivation() {
        let r = recipe(&[
            ("label", json!({"name": "a"}), true),
            ("pbkdf2", json!({"salt": "00", "passphrase": "x"}), true),
            ("md5", json!({}), true),
            ("jump", json!({"label": "a"}), false),
            ("magic", json!({}), true),
        ]);
        let refused = payload_refusals(&r, registry());
        assert_eq!(
            refused,
            [
                (0, "loops are not allowed in payloads".to_owned()),
                (
                    1,
                    "key derivation and brute force are not allowed in payloads".to_owned()
                ),
                (4, "Magic runs in the recipe view only".to_owned())
            ]
        );
    }

    #[test]
    fn budget_words_read_like_the_spec() {
        assert_eq!(si(126_000_000_000), "126 G");
        assert_eq!(si(1 << 28), "268 M");
        assert_eq!(thousands(1_000_000), "1,000,000");
        assert_eq!(
            op_message(&OpError::Cost {
                what: "work",
                need: 126_000_000_000,
                have: 5
            }),
            "needs 126 G work units, the workbench allows 268 M"
        );
        assert_eq!(
            op_message(&OpError::Cost {
                what: "runs",
                need: 1,
                have: 0
            }),
            "1,000,000 step runs, the workbench limit"
        );
        // QA-TX10-T2: plugin time and Rhai operations say their own budget.
        assert_eq!(
            op_message(&OpError::Cost {
                what: "plugin time (ms)",
                need: 5005,
                have: 5000
            }),
            "plugin time (ms): 5005 is over the budget of 5000"
        );
        assert_eq!(
            op_message(&OpError::Cost {
                what: "plugin operations",
                need: 500_001,
                have: 500_000
            }),
            "plugin operations: 500001 is over the budget of 500000"
        );
    }

    /// QA-TX10-T3, T5: a payload refusal of a plugin step leads with the
    /// config key; a step whose plugin is not loaded counts as refused.
    #[test]
    fn plugin_steps_in_payload_refusals() {
        let mut r = Recipe::new("p");
        r.operations = vec![
            RecipeOp::new("plugin.hexe.demo.rot-n"),
            RecipeOp::new("upper-case"),
        ];
        let refused = payload_refusals(&r, registry());
        assert_eq!(
            refused,
            vec![(
                0,
                "plugin hexe.demo not loaded or off · load it in Extensions".to_owned()
            )]
        );
        let loaded = hexe_core::plugin::PluginRegistry::new();
        let mut host = hexe_core::plugin::PluginHost::new(loaded.clone());
        host.load(hexe_core::plugin::demo::demo_plugin())
            .expect("loads");
        let refused = payload_refusals(&r, &loaded.operations());
        assert_eq!(refused.len(), 1);
        assert!(
            refused[0]
                .1
                .starts_with("plugin_ops_outside_workbench is off"),
            "{refused:?}"
        );
    }
}
