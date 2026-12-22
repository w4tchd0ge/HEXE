//! Building a recipe: the flat step list becomes a **block tree** the
//! executor walks (docs/design/transmutations-engine.md §5.2).
//!
//! One left-to-right pass resolves every operation, validates its arguments,
//! applies the profile's refusals, opens a block at each `fork` /
//! `subsection` and closes blocks at each `merge` (the innermost, or with
//! `all` every open one; the end of the recipe closes the rest), numbers the
//! registers statically and finds the steps whose arguments hold a register
//! reference (built when they run). A second pass resolves jump targets
//! within each block.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{Map, Value};

use crate::ops::flow::{self, FlowStep};
use crate::ops::{ArgKind, ArgSpec, Args, ArgsError, Cost, OpClass, OpDef, OpLookup, Operation};

use super::profile::Budgets;
use super::registers::{scan, MAX_REGISTERS};
use super::run::BuiltRecipe;
use super::{Collector, Profile, Recipe, RecipeError, RecipeErrors};

/// Deepest nesting of forks and subsections.
pub const MAX_NESTING: usize = 8;

/// What a step is to the executor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// An ordinary operation.
    Op,
    /// Opens a block run per piece of the data.
    Fork,
    /// Opens a block run per match of a pattern.
    Subsection,
    /// Closes blocks; never executed.
    Merge,
    /// Sets registers `base .. base + groups`.
    Register {
        /// The first register number it owns.
        base: usize,
        /// How many it owns (the pattern's capture groups).
        groups: usize,
    },
    /// A jump target.
    Label,
    /// An unconditional jump.
    Jump,
    /// A conditional jump.
    JumpIf,
    /// Ends the current block.
    Return,
    /// A note; never executed.
    Comment,
}

/// What a step runs.
pub(super) enum Body {
    /// A built operation.
    Op(Box<dyn Operation>),
    /// A validated flow step.
    Flow(FlowStep),
    /// Arguments hold a register reference: resolved and built at each
    /// execution.
    Late {
        /// The definition to build from.
        def: Arc<dyn OpDef>,
        /// The arguments as written.
        raw: Map<String, Value>,
        /// The keys whose text holds a reference.
        keys: Vec<String>,
    },
    /// Nothing (a step that is off, a comment).
    None,
}

impl std::fmt::Debug for Body {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Body::Op(op) => f.debug_tuple("Op").field(op).finish(),
            Body::Flow(step) => f.debug_tuple("Flow").field(step).finish(),
            Body::Late { keys, .. } => f.debug_struct("Late").field("keys", keys).finish(),
            Body::None => f.write_str("None"),
        }
    }
}

/// One step of a built recipe (same index as in the recipe).
#[derive(Debug)]
pub(super) struct Step {
    /// The operation's title.
    pub(super) title: Arc<str>,
    /// Whether the step is switched on.
    pub(super) enabled: bool,
    /// What it is.
    pub(super) kind: Kind,
    /// What it runs.
    pub(super) body: Body,
    /// Supplied by a plugin.
    pub(super) plugin: bool,
    /// For a jump: its label's node index in the block and step index.
    pub(super) target: Option<(usize, usize)>,
    /// A build-time note shown on the row (`!`).
    pub(super) note: Option<&'static str>,
    /// A process step (`shell`, `python`): run by the executor itself.
    pub(super) process: bool,
}

/// One node of a block.
#[derive(Debug)]
pub(super) enum Node {
    /// The step at this index.
    Step(usize),
    /// A fork or subsection with its body.
    Block {
        /// Index of the `fork` / `subsection` step.
        opener: usize,
        /// The steps run per branch.
        body: Vec<Node>,
        /// Work every branch costs whatever its input (the sum of the
        /// body's argument-only costs), charged for all branches up front.
        floor: u64,
        /// Index of the `merge` that closes it; `usize::MAX` when the end
        /// of the recipe does.
        end: usize,
    },
}

/// A block being filled during the pass.
struct Frame {
    /// The step that opened it; `None` for the recipe itself.
    opener: Option<usize>,
    /// A disabled `fork` / `subsection`: holds no nodes, only pairs with a
    /// `merge`.
    phantom: bool,
    nodes: Vec<Node>,
    /// Registers in scope at the current position.
    registers: usize,
    /// Sum of the body's argument-only work so far.
    floor: u64,
}

fn kind_of(id: &str) -> Kind {
    match id {
        "fork" => Kind::Fork,
        "subsection" => Kind::Subsection,
        "merge" => Kind::Merge,
        "register" => Kind::Register { base: 0, groups: 0 },
        "label" => Kind::Label,
        "jump" => Kind::Jump,
        "jump-if" => Kind::JumpIf,
        "return" => Kind::Return,
        _ => Kind::Comment,
    }
}

/// The text of a wire value an argument's reference scan looks at: a plain
/// string, or the string inside a one-key table (`{ hex = "…" }`).
fn wire_texts(value: &Value) -> Vec<&str> {
    match value {
        Value::String(s) => vec![s.as_str()],
        Value::Object(map) => map.values().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

/// The keys of `raw` whose text holds a register reference, given
/// `in_scope` registers. `Err(n)`: an unescaped reference to register `n`,
/// which is not in scope here.
fn reference_keys(
    specs: &[ArgSpec<'_>],
    raw: &Map<String, Value>,
    kind: Kind,
    in_scope: usize,
    any_register: bool,
) -> Result<Vec<String>, usize> {
    // Without a register step above it, `$R0` is plain text and is never
    // looked for. A register's own pattern is never rewritten (its numbering
    // is static).
    if !any_register || matches!(kind, Kind::Register { .. } | Kind::Label | Kind::Comment) {
        return Ok(Vec::new());
    }
    let mut keys = Vec::new();
    for (key, value) in raw {
        let textual = specs.iter().any(|s| {
            s.key == key
                && matches!(
                    s.kind,
                    ArgKind::Text { .. } | ArgKind::Bytes { .. } | ArgKind::Toggle { .. }
                )
        });
        // Label names are resolved at build time.
        if !textual || (key == "label" && matches!(kind, Kind::Jump | Kind::JumpIf)) {
            continue;
        }
        let mut any = false;
        for text in wire_texts(value) {
            any |= scan(text, in_scope)?;
        }
        if any {
            keys.push(key.clone());
        }
    }
    Ok(keys)
}

/// Which of the profile's budgets a step's argument-only cost exceeds, as
/// (budget, need, have).
fn over_budget(floor: Cost, budgets: &Budgets) -> Option<(&'static str, u64, u64)> {
    if floor.work > budgets.work {
        Some(("work", floor.work, budgets.work))
    } else if floor.memory > budgets.memory {
        Some(("memory", floor.memory, budgets.memory))
    } else {
        None
    }
}

fn raw_text<'a>(raw: &'a Map<String, Value>, key: &str) -> &'a str {
    raw.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Pops the top frame into its parent (a real block becomes a node);
/// `end` is the index of the step that closes it.
fn close(stack: &mut Vec<Frame>, end: usize) {
    if stack.len() < 2 {
        return;
    }
    let Some(frame) = stack.pop() else { return };
    if frame.phantom {
        return;
    }
    if let (Some(parent), Some(opener)) =
        (stack.iter_mut().rev().find(|f| !f.phantom), frame.opener)
    {
        parent.floor = parent.floor.saturating_add(frame.floor);
        parent.nodes.push(Node::Block {
            opener,
            body: frame.nodes,
            floor: frame.floor,
            end,
        });
    }
}

/// Builds `recipe` for `profile` with the operations `ops` holds. With
/// `lenient_secrets` (validation only: the result must not be run) a step
/// whose secret is still a placeholder is accepted.
pub(super) fn compile(
    recipe: &Recipe,
    ops: &dyn OpLookup,
    profile: Profile,
    lenient_secrets: bool,
) -> Result<BuiltRecipe, RecipeErrors> {
    let budgets = profile.budgets_for(ops.plugins_outside_workbench());
    let mut errs = Collector::default();
    let mut steps: Vec<Step> = Vec::with_capacity(recipe.operations.len());
    let mut stack = vec![Frame {
        opener: None,
        phantom: false,
        nodes: Vec::new(),
        registers: 0,
        floor: 0,
    }];

    // Whether a `register` step lies above the current one, anywhere.
    let mut any_register = false;
    for (i, op) in recipe.operations.iter().enumerate() {
        let position = i + 1;
        // Every step gets a slot, so indices match the recipe's.
        let mut step = Step {
            title: Arc::from(op.title()),
            enabled: op.enabled,
            kind: Kind::Op,
            body: Body::None,
            plugin: false,
            target: None,
            note: None,
            process: false,
        };
        let Some(def) = ops.op(&op.op) else {
            if crate::ops::plugin_of(&op.op).is_some() {
                // Kept and marked; validation lets it load, a build refuses
                // it unless it is off (it never runs then).
                step.plugin = true;
                if !lenient_secrets && op.enabled {
                    let plugin = crate::ops::plugin_of(&op.op).unwrap_or_default();
                    errs.push(match ops.plugin_fault(plugin) {
                        // Disabled by a contained panic: say so, with why.
                        Some(reason) => RecipeError::PluginFaulted {
                            position,
                            id: op.op.clone(),
                            reason,
                        },
                        None => RecipeError::PluginNotLoaded {
                            position,
                            id: op.op.clone(),
                        },
                    });
                }
            } else {
                errs.push(RecipeError::UnknownOperation {
                    position,
                    id: op.op.clone(),
                });
            }
            steps.push(step);
            continue;
        };
        let meta = def.meta();
        let title = meta.title.to_owned();
        step.title = Arc::from(meta.title);
        step.plugin = meta.plugin;
        step.process = crate::ops::process::is_process_op(meta.id);
        if meta.plugin && !budgets.plugins {
            errs.push(RecipeError::PluginOperation {
                position,
                id: meta.id.to_owned(),
            });
            steps.push(step);
            continue;
        }
        let flow = |message: String| RecipeError::Flow {
            position,
            title: title.clone(),
            message,
        };
        let arguments = |error: ArgsError| RecipeError::Arguments {
            position,
            title: title.clone(),
            error,
        };
        if meta.flow {
            step.kind = kind_of(meta.id);
        }
        let kind = step.kind;
        let real_depth = stack.iter().filter(|f| !f.phantom).count();
        let in_scope = stack
            .iter()
            .rev()
            .find(|f| !f.phantom)
            .map_or(0, |f| f.registers);

        // Loops make the cost of a payload depend on its data.
        if step.enabled
            && profile == Profile::Payload
            && matches!(kind, Kind::Label | Kind::Jump | Kind::JumpIf)
        {
            errs.push(flow(
                "loops are not allowed where a recipe runs per payload".to_owned(),
            ));
            steps.push(step);
            continue;
        }

        // Arguments: built now, or when the step runs if they hold a
        // register reference.
        let raw = Value::Object(op.args.clone());
        // A process step's command and code are never interpolated: `$R0`
        // in them is text (PT-L3.3).
        let late = if step.enabled && !step.process {
            match reference_keys(meta.args, &op.args, kind, in_scope, any_register) {
                Ok(keys) => keys,
                Err(n) => {
                    errs.push(flow(format!(
                        "$R{n}: no register {n} here ({in_scope} set); write \\$R{n} for the text"
                    )));
                    steps.push(step);
                    continue;
                }
            }
        } else {
            Vec::new()
        };
        if !late.is_empty() {
            if let Some(key) = op
                .args
                .keys()
                .find(|k| !meta.args.iter().any(|s| s.key == *k))
            {
                errs.push(arguments(ArgsError::UnknownArgument { key: key.clone() }));
                steps.push(step);
                continue;
            }
            // Everything that does not depend on a register is checked now:
            // the other arguments' types, choices, ranges and caps (with
            // the referencing ones at their defaults). Whether the step
            // then *builds* can depend on the register (a pattern, a key
            // length), so a build refusal waits for the run; when it does
            // build, its argument-only cost counts like any step's.
            let mut rest = op.args.clone();
            for key in &late {
                rest.remove(key);
            }
            let rest = Value::Object(rest);
            let trial = if meta.flow {
                flow::compile(meta.id, &rest).map(|_| None)
            } else {
                Args::parse(meta.args, &rest).map(|args| def.build(&args).ok())
            };
            let floor = match trial {
                Ok(Some(op)) if !budgets.heavy && op.class() != OpClass::Plain => {
                    errs.push(RecipeError::NotAllowed {
                        position,
                        title: title.clone(),
                        what: op.class().label(),
                    });
                    steps.push(step);
                    continue;
                }
                Ok(built) => built.map(|op| op.cost(0)),
                // A flow step's own checks name the argument: one that
                // references a register cannot be judged yet.
                Err(e) if meta.flow && e.key().is_some_and(|k| late.iter().any(|l| l == k)) => None,
                Err(error) => {
                    errs.push(arguments(error));
                    steps.push(step);
                    continue;
                }
            };
            if let Some(floor) = floor {
                if let Some((what, need, have)) = over_budget(floor, &budgets) {
                    errs.push(RecipeError::TooCostly {
                        position,
                        title: title.clone(),
                        what,
                        need,
                        have,
                    });
                    steps.push(step);
                    continue;
                }
                if let Some(top) = stack.iter_mut().rev().find(|f| !f.phantom) {
                    top.floor = top.floor.saturating_add(floor.work);
                }
            }
            step.body = Body::Late {
                def: def.clone(),
                raw: op.args.clone(),
                keys: late,
            };
        } else if meta.flow {
            match flow::compile(meta.id, &raw) {
                Ok(compiled) => step.body = Body::Flow(compiled),
                Err(error) => {
                    errs.push(arguments(error));
                    steps.push(step);
                    continue;
                }
            }
        } else {
            let built = Args::parse(meta.args, &raw).and_then(|args| match args.missing() {
                Some(key) => Err(ArgsError::Missing {
                    key: key.to_owned(),
                }),
                None => def.build(&args),
            });
            let built = match built {
                Ok(built) => built,
                // A shared recipe loads with its secrets withheld; they only
                // have to be filled in before it is built to run.
                Err(ArgsError::Missing { .. }) if lenient_secrets => {
                    steps.push(step);
                    continue;
                }
                Err(error) => {
                    errs.push(arguments(error));
                    steps.push(step);
                    continue;
                }
            };
            // A process step runs in the workbench only, whatever the
            // budgets (no config key lifts it; PT-L3.3, PT-L2.2).
            if built.class() == OpClass::Process && profile != Profile::Workbench {
                errs.push(RecipeError::NotAllowed {
                    position,
                    title: title.clone(),
                    what: OpClass::Process.label(),
                });
                steps.push(step);
                continue;
            }
            // Key derivation and brute force are refused outright where the
            // profile admits none, whatever their parameters.
            if !budgets.heavy && built.class() != OpClass::Plain {
                errs.push(RecipeError::NotAllowed {
                    position,
                    title: title.clone(),
                    what: built.class().label(),
                });
                steps.push(step);
                continue;
            }
            let floor = built.cost(0);
            if let Some((what, need, have)) = over_budget(floor, &budgets) {
                errs.push(RecipeError::TooCostly {
                    position,
                    title: title.clone(),
                    what,
                    need,
                    have,
                });
                steps.push(step);
                continue;
            }
            if step.enabled {
                if let Some(top) = stack.iter_mut().rev().find(|f| !f.phantom) {
                    top.floor = top.floor.saturating_add(floor.work);
                }
            }
            step.body = Body::Op(built);
        }

        // Structure.
        if !step.enabled {
            // An off fork still pairs with its merge; nothing else counts.
            if matches!(kind, Kind::Fork | Kind::Subsection) {
                stack.push(Frame {
                    opener: Some(i),
                    phantom: true,
                    nodes: Vec::new(),
                    registers: 0,
                    floor: 0,
                });
            }
            steps.push(step);
            continue;
        }
        match kind {
            Kind::Comment => {}
            Kind::Merge => {
                let all = !matches!(step.body, Body::Flow(FlowStep::Merge { all: false }));
                if stack.len() < 2 {
                    step.note = Some("nothing to merge");
                } else if all {
                    while stack.len() > 1 {
                        close(&mut stack, i);
                    }
                } else {
                    close(&mut stack, i);
                }
            }
            Kind::Fork | Kind::Subsection => {
                if real_depth > MAX_NESTING {
                    errs.push(flow(format!("nested more than {MAX_NESTING} deep")));
                }
                stack.push(Frame {
                    opener: Some(i),
                    phantom: false,
                    nodes: Vec::new(),
                    registers: in_scope,
                    floor: 0,
                });
            }
            _ => {
                if let Kind::Register { .. } = kind {
                    let groups = match &step.body {
                        Body::Flow(FlowStep::Register { regex, .. }) => {
                            regex.captures_len().saturating_sub(1)
                        }
                        _ => 0,
                    };
                    if in_scope + groups > MAX_REGISTERS {
                        errs.push(flow(format!(
                            "more than {MAX_REGISTERS} registers in scope"
                        )));
                    }
                    step.kind = Kind::Register {
                        base: in_scope,
                        groups,
                    };
                }
                if let Some(top) = stack.iter_mut().rev().find(|f| !f.phantom) {
                    if let Kind::Register { groups, .. } = step.kind {
                        top.registers += groups;
                        any_register = true;
                    }
                    top.nodes.push(Node::Step(i));
                }
            }
        }
        steps.push(step);
    }
    // The end of the recipe closes what is still open.
    while stack.len() > 1 {
        close(&mut stack, usize::MAX);
    }
    let mut tree = stack.pop().map(|f| f.nodes).unwrap_or_default();

    resolve_jumps(&mut tree, &mut steps, recipe, &mut errs);
    errs.finish()?;
    Ok(BuiltRecipe::new(steps, tree, profile, budgets))
}

/// Points every jump at the first label of its name **in its own block**;
/// an unknown name is refused (an empty one never jumps).
fn resolve_jumps(nodes: &mut [Node], steps: &mut [Step], recipe: &Recipe, errs: &mut Collector) {
    let mut labels: HashMap<&str, (usize, usize)> = HashMap::new();
    for (at, node) in nodes.iter().enumerate() {
        if let Node::Step(i) = node {
            let is_label = steps.get(*i).is_some_and(|s| s.kind == Kind::Label);
            if let (true, Some(op)) = (is_label, recipe.operations.get(*i)) {
                labels.entry(raw_text(&op.args, "name")).or_insert((at, *i));
            }
        }
    }
    for node in nodes.iter_mut() {
        match node {
            Node::Step(i) => {
                let Some(step) = steps.get_mut(*i) else {
                    continue;
                };
                if !matches!(step.kind, Kind::Jump | Kind::JumpIf) {
                    continue;
                }
                let name = recipe
                    .operations
                    .get(*i)
                    .map_or("", |op| raw_text(&op.args, "label"));
                if name.is_empty() {
                    continue;
                }
                match labels.get(name) {
                    Some(target) => step.target = Some(*target),
                    None => errs.push(RecipeError::Flow {
                        position: *i + 1,
                        title: step.title.to_string(),
                        message: format!("no label \"{name}\" in this block"),
                    }),
                }
            }
            Node::Block { body, .. } => resolve_jumps(body, steps, recipe, errs),
        }
    }
}
