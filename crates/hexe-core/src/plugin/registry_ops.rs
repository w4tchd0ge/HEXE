//! The registry's operation slots (TX-T10): plugin operations for the
//! Transmuter's recipe engine (docs/design/transmutations-engine.md §3
//! "Plugin seam"). A child of [`super`] so it shares the registry's private
//! store.
//!
//! A plugin registers an [`OpDef`]; the registry checks it, files it under
//! `plugin.<plugin-id>.<name>` in the live [`OpRegistry`] every consumer
//! reads, and wraps it so that:
//!
//! - every `build` and every call is **contained**: a panic is an error of
//!   that step ([`ArgsError::Plugin`] / [`OpError::Plugin`]), a
//!   [`PluginFault`] on [`Surface::Operation`], and the plugin is disabled;
//! - every call is checked against a **liveness token** owned by the
//!   registration: an operation built before its plugin was unloaded,
//!   disabled or faulted never calls into the plugin again (it fails with
//!   `plugin unloaded`), and a call in flight when that happens fails
//!   cleanly when it returns;
//! - its output is held to the step's cap whatever the plugin returns.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use crate::contain::contained;
use crate::field::FieldSpec;
use crate::ops::{
    normalise_id, ArgKind, ArgSpec, Args, ArgsError, Cost, MagicCheck, OpCx, OpDef, OpError,
    OpGroup, OpMeta, OpRegistry, Operation, WeakOpRegistry, PLUGIN_PREFIX,
};

use super::super::view::valid_plugin_id;
use super::super::PluginError;
use super::{Inner, PluginFault, PluginRegistry, Registrar, Registration, Slot, Surface};

/// Most operations one plugin may register.
pub const MAX_PLUGIN_OPERATIONS: usize = 64;
/// Longest operation name (the part after the plugin id), in bytes.
pub const MAX_OP_NAME: usize = 48;
/// Longest operation title, in characters.
const MAX_OP_TITLE: usize = 64;
/// Longest help line (an operation's or an argument's), in characters.
const MAX_OP_HELP: usize = 160;
/// Longest description, in characters.
const MAX_OP_DESCRIPTION: usize = 2048;
/// Most arguments of one plugin operation.
const MAX_OP_ARGS: usize = 16;
/// Most other names of one plugin operation.
const MAX_OP_NAMES: usize = 4;
/// Most search keywords of one plugin operation.
const MAX_OP_KEYWORDS: usize = 16;
/// Most Magic checks of one plugin operation.
const MAX_OP_CHECKS: usize = 8;
/// Most refused operations remembered per plugin.
const MAX_OP_REFUSALS: usize = 16;
/// What a call says when its plugin is gone.
pub const PLUGIN_UNLOADED: &str = "plugin unloaded";

/// One registered plugin operation, as the registry keeps it.
#[derive(Clone)]
pub(super) struct OpSlot {
    /// The operation's id (`plugin.<plugin-id>.<name>`).
    id: String,
    /// Set while the operation may run: cleared on unload, disable and
    /// fault; set again when a faulted plugin is enabled.
    alive: Arc<AtomicBool>,
}

/// A plugin operation that was refused at registration (reported, never
/// dropped silently).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedOperation {
    /// The plugin that offered it.
    pub plugin_id: String,
    /// The id or name it offered (cut to [`MAX_OP_NAME`] bytes).
    pub op: String,
    /// Why it was refused.
    pub reason: String,
}

/// A registered plugin operation, as the engine lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisteredOperation {
    /// The plugin that owns it.
    pub plugin_id: String,
    /// Its id (`plugin.<plugin-id>.<name>`).
    pub id: String,
    /// Whether it may run now (its plugin is neither disabled nor faulted).
    pub alive: bool,
}

/// How a wrapped operation reports a contained panic: the registry may be
/// gone by then, so nothing here keeps it alive.
#[derive(Clone)]
struct FaultSink {
    inner: Weak<Mutex<Inner>>,
    ops: WeakOpRegistry,
}

impl FaultSink {
    /// Disables `plugin_id` for a panic on [`Surface::Operation`].
    fn record(&self, plugin_id: &str, message: String) {
        let Some(inner) = self.inner.upgrade() else {
            return;
        };
        let waker = {
            let mut guard = inner.lock().unwrap_or_else(PoisonError::into_inner);
            fault_in(&mut guard, plugin_id, Surface::Operation, message.clone());
            guard.fault_waker.clone()
        };
        if let Some(ops) = self.ops.upgrade() {
            ops.set_plugin_fault(plugin_id, Some(fault_text(Surface::Operation, &message)));
            ops.touch();
        }
        // Outside the lock: whoever shows the plugin rows settles the fault
        // (the Extensions tab reads FAULTED with the reason).
        if let Some(wake) = waker {
            wake();
        }
    }
}

/// What a step of a plugin disabled by a contained panic on `surface` says.
pub(super) fn fault_text(surface: Surface, message: &str) -> String {
    match surface {
        Surface::Operation => format!("panicked: {message}"),
        other => format!("its {} panicked: {message}", other.label()),
    }
}

/// Records a contained fault of `plugin_id` in `inner`: the plugin is
/// disabled and its operations stop. The caller touches the operation
/// registry afterwards, outside the lock.
pub(super) fn fault_in(inner: &mut Inner, plugin_id: &str, surface: Surface, message: String) {
    inner.disabled.insert(plugin_id.to_owned());
    set_alive(inner, plugin_id, false);
    inner.faults.push(PluginFault {
        plugin_id: plugin_id.to_owned(),
        surface,
        message,
    });
    tracing::warn!(
        plugin = plugin_id,
        ?surface,
        "plugin hook panicked; plugin disabled"
    );
}

/// Sets the liveness of every operation `plugin_id` has registered.
pub(super) fn set_alive(inner: &Inner, plugin_id: &str, alive: bool) {
    for slot in inner.ops.iter().filter(|s| s.plugin_id == plugin_id) {
        slot.item.alive.store(alive, Ordering::Release);
    }
}

/// The checked form of what a plugin offered: the id it gets and the
/// metadata it keeps.
struct Checked {
    id: String,
    /// What the plugin declared, copied: the registry never asks the
    /// plugin for its metadata again.
    title: String,
    help: String,
    description: String,
    names: Vec<&'static str>,
    keywords: Vec<&'static str>,
    /// The arguments, copied for the life of the process.
    args: &'static [ArgSpec<'static>],
    /// Its Magic checks, validated and copied for the life of the process.
    checks: Vec<MagicCheck<'static>>,
}

/// `text` cut to at most `max` bytes on a character boundary.
fn cut(text: &str, max: usize) -> String {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.get(..end).unwrap_or_default().to_owned()
}

/// A one-line text of 1 to `max` characters with no control character.
fn line_ok(text: &str, max: usize) -> bool {
    let n = text.chars().count();
    (1..=max).contains(&n) && !text.chars().any(char::is_control)
}

/// The namespace a plugin's operations go under: `plugin.<plugin-id>.`, the
/// plugin id in the spelling ids use (`_` becomes `-`).
pub fn op_namespace(plugin_id: &str) -> String {
    format!("{PLUGIN_PREFIX}{}.", normalise_id(plugin_id))
}

/// Why `meta`, offered by `plugin_id`, cannot be registered; else the id it
/// is filed under. The name is the offered id, or what follows the
/// plugin's namespace when the offered id is already the whole id.
fn check(plugin_id: &str, meta: &OpMeta<'_>) -> Result<Checked, String> {
    if !valid_plugin_id(plugin_id) {
        return Err(format!("plugin id \"{}\" is not valid", cut(plugin_id, 64)));
    }
    let namespace = op_namespace(plugin_id);
    let name = meta.id.strip_prefix(namespace.as_str()).unwrap_or(meta.id);
    if name.is_empty() || name.len() > MAX_OP_NAME {
        return Err(format!("the name is 1 to {MAX_OP_NAME} bytes"));
    }
    if name.contains('.') || normalise_id(name) != name {
        return Err("the name must be lower-case words joined by - (no dots)".to_owned());
    }
    if meta.flow || meta.group == OpGroup::Flow {
        return Err("a plugin cannot add a flow-control operation".to_owned());
    }
    if !line_ok(meta.title, MAX_OP_TITLE) {
        return Err(format!(
            "the title is 1 to {MAX_OP_TITLE} characters on one line"
        ));
    }
    if !line_ok(meta.help, MAX_OP_HELP) {
        return Err(format!(
            "the help line is 1 to {MAX_OP_HELP} characters on one line"
        ));
    }
    if meta.description.chars().count() > MAX_OP_DESCRIPTION {
        return Err(format!(
            "the description is at most {MAX_OP_DESCRIPTION} characters"
        ));
    }
    if meta.names.len() > MAX_OP_NAMES || meta.keywords.len() > MAX_OP_KEYWORDS {
        return Err(format!(
            "at most {MAX_OP_NAMES} other names and {MAX_OP_KEYWORDS} keywords"
        ));
    }
    if meta
        .names
        .iter()
        .chain(meta.keywords)
        .any(|n| !line_ok(n, MAX_OP_TITLE))
    {
        return Err("a name or keyword is empty, too long or not one line".to_owned());
    }
    // Another name is a plain name: never an id, so it can never stand for
    // another plugin's operation (`plugin.other.op`) or a dotted spelling.
    if let Some(n) = meta.names.iter().find(|n| normalise_id(n).contains('.')) {
        return Err(format!(
            "the other name \"{}\" has a dot: other names are plain words",
            cut(n, MAX_OP_TITLE)
        ));
    }
    if meta.args.len() > MAX_OP_ARGS {
        return Err(format!("at most {MAX_OP_ARGS} arguments"));
    }
    for (i, arg) in meta.args.iter().enumerate() {
        let key_ok = (1..=32).contains(&arg.key.len())
            && arg
                .key
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
        if !key_ok {
            return Err(format!(
                "argument {}: the key is 1 to 32 of a-z, 0-9 and _",
                i + 1
            ));
        }
        if meta.args[..i].iter().any(|a| a.key == arg.key) {
            return Err(format!(
                "argument {}: the key \"{}\" is taken",
                i + 1,
                arg.key
            ));
        }
        if !line_ok(arg.label, 32) {
            return Err(format!(
                "argument {}: the label is 1 to 32 characters",
                arg.key
            ));
        }
        if !line_ok(arg.help, MAX_OP_HELP) {
            return Err(format!(
                "argument {}: the help line is 1 to {MAX_OP_HELP} characters",
                arg.key
            ));
        }
        if let ArgKind::Choice { choices, default } = arg.kind {
            if choices.is_empty() || !choices.iter().any(|c| c.value == default) {
                return Err(format!(
                    "argument {}: the default is not one of the choices",
                    arg.key
                ));
            }
        }
        if let ArgKind::Int { min, max, default } = arg.kind {
            if min > max || !(min..=max).contains(&default) {
                return Err(format!("argument {}: the default is out of range", arg.key));
            }
        }
        // The PC2 kinds are held to the field vocabulary's own rules (one
        // level of nesting, the caps); the older kinds keep theirs.
        if matches!(
            arg.kind,
            ArgKind::Float { .. }
                | ArgKind::Path { .. }
                | ArgKind::List { .. }
                | ArgKind::Map { .. }
        ) {
            let declared = FieldSpec::from(arg);
            if let Err(e) = declared.validate() {
                return Err(format!("argument {}: {}", arg.key, e.reason()));
            }
            let mut cut = declared.clone();
            cut.clamp();
            if cut.kind != declared.kind {
                return Err(format!(
                    "argument {}: its bounds, default or sizes are outside hexe's limits",
                    arg.key
                ));
            }
        }
    }
    let full = || "hexe holds no more argument text for plugins (reload instead)".to_owned();
    let args = super::super::intern::intern_args(meta.args).ok_or_else(full)?;
    let interned = |list: &[&str]| -> Result<Vec<&'static str>, String> {
        list.iter()
            .map(|s| super::super::intern::intern_str(s).ok_or_else(full))
            .collect()
    };
    let checks = magic_checks(meta)?;
    let checks = checks
        .iter()
        .map(|c| -> Result<MagicCheck<'static>, String> {
            let text = |t: &str| super::super::intern::intern_str(t).ok_or_else(full);
            Ok(MagicCheck {
                pattern: text(c.pattern)?,
                case_insensitive: c.case_insensitive,
                args: text(c.args)?,
                entropy: c.entropy,
                output: c.output.map(text).transpose()?,
                useful: c.useful,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Checked {
        checks,
        id: format!("{namespace}{name}"),
        title: meta.title.to_owned(),
        help: meta.help.to_owned(),
        description: meta.description.to_owned(),
        names: interned(meta.names)?,
        keywords: interned(meta.keywords)?,
        args,
    })
}

/// The operation's Magic checks, refused unless each pattern compiles under
/// Magic's caps and each `args` is an object its argument specs accept.
fn magic_checks<'m>(meta: &'m OpMeta<'_>) -> Result<&'m [MagicCheck<'m>], String> {
    if meta.checks.len() > MAX_OP_CHECKS {
        return Err(format!("at most {MAX_OP_CHECKS} Magic checks"));
    }
    for (n, c) in meta.checks.iter().enumerate() {
        let n = n + 1;
        // An entropy-only check has no pattern (`MagicCheck::entropy`).
        match c.entropy {
            Some((lo, hi)) if !(0.0..=8.0).contains(&lo) || !(lo..=8.0).contains(&hi) => {
                return Err(format!(
                    "Magic check {n}: the entropy range is within 0 to 8, low first"
                ));
            }
            Some(_) if c.pattern.is_empty() => {}
            None if c.pattern.is_empty() => {
                return Err(format!("Magic check {n}: a pattern or an entropy range"));
            }
            _ => {
                crate::ops::magic::compile_check(c.pattern, c.case_insensitive)
                    .map_err(|e| format!("Magic check {n}: {e}"))?;
            }
        }
        if let Some(o) = c.output {
            crate::ops::magic::compile_check(o, c.case_insensitive)
                .map_err(|e| format!("Magic check {n}: output: {e}"))?;
        }
        let value: serde_json::Value = serde_json::from_str(c.args)
            .map_err(|_| format!("Magic check {n}: args is not a JSON object"))?;
        Args::parse(meta.args, &value).map_err(|e| format!("Magic check {n}: {e}"))?;
    }
    Ok(meta.checks)
}

/// A plugin's [`OpDef`] as the registry files it: its own id, the plugin
/// group, and every call contained and checked for liveness.
struct PluginOpDef {
    id: String,
    title: String,
    help: String,
    description: String,
    names: Vec<&'static str>,
    keywords: Vec<&'static str>,
    args: &'static [ArgSpec<'static>],
    checks: Vec<MagicCheck<'static>>,
    plugin_id: String,
    inner: Arc<dyn OpDef>,
    alive: Arc<AtomicBool>,
    faults: FaultSink,
}

impl PluginOpDef {
    fn gone(&self) -> bool {
        !self.alive.load(Ordering::Acquire)
    }

    fn unloaded(&self) -> ArgsError {
        ArgsError::Plugin {
            plugin: self.plugin_id.clone(),
            message: PLUGIN_UNLOADED.to_owned(),
        }
    }
}

impl OpDef for PluginOpDef {
    fn meta(&self) -> OpMeta<'_> {
        // Copied at registration (checked, contained): listing never
        // calls into the plugin.
        OpMeta {
            id: &self.id,
            title: &self.title,
            group: OpGroup::Plugins,
            help: &self.help,
            description: &self.description,
            names: &self.names,
            keywords: &self.keywords,
            args: self.args,
            flow: false,
            plugin: true,
            checks: &self.checks,
        }
    }

    fn static_args(&self) -> Option<&'static [ArgSpec<'static>]> {
        Some(self.args)
    }

    fn build(&self, args: &Args) -> Result<Box<dyn Operation>, ArgsError> {
        if self.gone() {
            return Err(self.unloaded());
        }
        match contained(|| self.inner.build(args)) {
            Ok(Ok(op)) => Ok(Box::new(PluginOp {
                id: self.id.clone(),
                plugin_id: self.plugin_id.clone(),
                inner: op,
                alive: Arc::clone(&self.alive),
                faults: self.faults.clone(),
            })),
            Ok(Err(e)) => Err(e),
            Err(message) => {
                self.faults.record(&self.plugin_id, message.clone());
                Err(ArgsError::Plugin {
                    plugin: self.plugin_id.clone(),
                    message: format!("panicked: {message}"),
                })
            }
        }
    }
}

/// A built plugin operation: every call checks the liveness token first and
/// after, runs contained, and is held to the output cap.
struct PluginOp {
    id: String,
    plugin_id: String,
    inner: Box<dyn Operation>,
    alive: Arc<AtomicBool>,
    faults: FaultSink,
}

impl std::fmt::Debug for PluginOp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginOp")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl PluginOp {
    fn unloaded(&self) -> OpError {
        OpError::Plugin {
            plugin: self.plugin_id.clone(),
            message: PLUGIN_UNLOADED.to_owned(),
        }
    }
}

impl Operation for PluginOp {
    fn id(&self) -> &str {
        &self.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        if !self.alive.load(Ordering::Acquire) {
            return Err(self.unloaded());
        }
        let out = match contained(|| self.inner.run(input, cx)) {
            Ok(out) => out,
            Err(message) => {
                self.faults.record(&self.plugin_id, message.clone());
                return Err(OpError::Plugin {
                    plugin: self.plugin_id.clone(),
                    message: format!("panicked: {message}"),
                });
            }
        };
        // Unloaded while it ran: what it made is not used.
        if !self.alive.load(Ordering::Acquire) {
            return Err(self.unloaded());
        }
        let out = out?;
        if out.len() > cx.limit {
            return Err(OpError::OutputTooLarge { limit: cx.limit });
        }
        Ok(out)
    }

    fn cost(&self, input_len: usize) -> Cost {
        match contained(|| self.inner.cost(input_len)) {
            Ok(cost) => cost,
            // Disabled like any hook that panics; the call that follows
            // then fails with `plugin unloaded`.
            Err(message) => {
                self.faults.record(&self.plugin_id, message);
                Cost::linear(input_len)
            }
        }
    }

    fn warning(&self) -> Option<&'static str> {
        match contained(|| self.inner.warning()) {
            Ok(w) => w,
            Err(message) => {
                self.faults.record(&self.plugin_id, message);
                None
            }
        }
    }
}

impl PluginRegistry {
    /// The live operation registry: the built-ins plus the operations of
    /// every enabled plugin. Cheap to clone; every clone sees the same,
    /// current set.
    pub fn operations(&self) -> OpRegistry {
        self.ops.clone()
    }

    /// Registers a plugin [`OpDef`] (TX-T10); the handle deregisters on
    /// drop. Its id is filed under `plugin.<plugin-id>.<name>` (the
    /// definition's id is the name, or already that whole id). Refused,
    /// with the reason recorded ([`operation_refusals`](Self::operation_refusals))
    /// and returned: a bad plugin id, a name that is not canonical, a
    /// flow-control operation, incomplete metadata (title, help line,
    /// argument help), a name that is taken (a built-in can never be
    /// shadowed), or more than [`MAX_PLUGIN_OPERATIONS`].
    pub fn register_operation(
        &self,
        plugin_id: &str,
        def: Arc<dyn OpDef>,
    ) -> Result<Registration, PluginError> {
        let checked = match contained(|| {
            let meta = def.meta();
            (meta.id.to_owned(), check(plugin_id, &meta))
        }) {
            Ok((_, Ok(checked))) => checked,
            Ok((offered, Err(reason))) => return Err(self.refuse_op(plugin_id, &offered, reason)),
            Err(msg) => {
                return Err(self.refuse_op(plugin_id, "?", format!("meta() panicked: {msg}")))
            }
        };
        let namespace = op_namespace(plugin_id);
        let (count, enabled, clash) = {
            let inner = self.lock();
            (
                inner
                    .ops
                    .iter()
                    .filter(|s| s.plugin_id == plugin_id)
                    .count(),
                !inner.disabled.contains(plugin_id),
                // `v.my_tool` and `v.my-tool` share a namespace.
                inner
                    .ops
                    .iter()
                    .find(|s| s.plugin_id != plugin_id && op_namespace(&s.plugin_id) == namespace)
                    .map(|s| s.plugin_id.clone()),
            )
        };
        if let Some(other) = clash {
            return Err(self.refuse_op(
                plugin_id,
                &checked.id,
                format!(
                    "plugin ids {other} and {plugin_id} collide: their operations share a name"
                ),
            ));
        }
        if count >= MAX_PLUGIN_OPERATIONS {
            return Err(self.refuse_op(
                plugin_id,
                &checked.id,
                format!("at most {MAX_PLUGIN_OPERATIONS} operations per plugin"),
            ));
        }
        let alive = Arc::new(AtomicBool::new(enabled));
        let wrapped = Arc::new(PluginOpDef {
            id: checked.id.clone(),
            title: checked.title,
            help: checked.help,
            description: checked.description,
            names: checked.names,
            keywords: checked.keywords,
            args: checked.args,
            checks: checked.checks,
            plugin_id: plugin_id.to_owned(),
            inner: def,
            alive: Arc::clone(&alive),
            faults: FaultSink {
                inner: Arc::downgrade(&self.inner),
                ops: self.ops.downgrade(),
            },
        });
        let live = match self.ops.add(wrapped, Arc::clone(&alive)) {
            Ok(live) => live,
            Err(e) => return Err(self.refuse_op(plugin_id, &checked.id, e.to_string())),
        };
        let slot_id = {
            let mut inner = self.lock();
            let slot_id = Self::next_id(&mut inner);
            inner.ops.push(Slot {
                slot_id,
                plugin_id: plugin_id.to_owned(),
                item: OpSlot {
                    id: checked.id,
                    alive: Arc::clone(&alive),
                },
            });
            slot_id
        };
        let inner = Arc::clone(&self.inner);
        let ops = self.ops.clone();
        Ok(Registration::new(move || {
            alive.store(false, Ordering::Release);
            inner
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .ops
                .retain(|s| s.slot_id != slot_id);
            ops.remove(live);
        }))
    }

    /// Records a refused operation and makes the error the caller gets.
    fn refuse_op(&self, plugin_id: &str, offered: &str, reason: String) -> PluginError {
        tracing::warn!(plugin = plugin_id, %reason, "plugin operation refused");
        let mut inner = self.lock();
        let own = inner
            .op_refusals
            .iter()
            .filter(|r| r.plugin_id == plugin_id)
            .count();
        if own < MAX_OP_REFUSALS {
            inner.op_refusals.push(RefusedOperation {
                plugin_id: plugin_id.to_owned(),
                op: cut(offered, MAX_OP_NAME + 64),
                reason: reason.clone(),
            });
        }
        PluginError::Registration(format!("operation refused: {reason}"))
    }

    /// Forgets the refused operations of `plugin_id` (it registers again,
    /// or it is gone).
    pub(in crate::plugin) fn clear_op_refusals(&self, plugin_id: &str) {
        self.lock().op_refusals.retain(|r| r.plugin_id != plugin_id);
    }

    /// The operations refused at registration, for every plugin.
    pub fn operation_refusals(&self) -> Vec<RefusedOperation> {
        self.lock().op_refusals.clone()
    }

    /// The registered plugin operations, in registration order.
    pub fn registered_operations(&self) -> Vec<RegisteredOperation> {
        self.lock()
            .ops
            .iter()
            .map(|s| RegisteredOperation {
                plugin_id: s.plugin_id.clone(),
                id: s.item.id.clone(),
                alive: s.item.alive.load(Ordering::Acquire),
            })
            .collect()
    }
}

impl Registrar<'_> {
    /// Records an operation the plugin could not even declare (a Rhai
    /// `operations()` that failed, an entry that is not a map): listed
    /// with the refused ones.
    pub fn refused_operation(&self, offered: &str, reason: String) {
        let _ = self.registry.refuse_op(&self.plugin_id, offered, reason);
    }

    /// Registers a transmutation [`OpDef`] (TX-T10): it is listed in the
    /// Transmuter's catalog under `plugin.<plugin-id>.<name>` while the
    /// plugin is enabled. A refused operation is reported in the Extensions
    /// tab and returned as an error; the plugin may ignore the error and
    /// go on registering.
    pub fn operation(&self, def: Arc<dyn OpDef>) -> Result<(), PluginError> {
        let reg = self.registry.register_operation(&self.plugin_id, def)?;
        self.handles.borrow_mut().push(reg);
        let mut surfaces = self.surfaces.borrow_mut();
        if !surfaces.contains(&Surface::Operation) {
            surfaces.push(Surface::Operation);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_of_and_the_namespace_agree() {
        let ns = op_namespace("hexe.demo_x");
        assert_eq!(ns, "plugin.hexe.demo-x.");
        assert_eq!(
            crate::ops::plugin_of(&format!("{ns}rot-n")),
            Some("hexe.demo-x")
        );
        assert_eq!(crate::ops::plugin_of("base64-decode"), None);
        assert_eq!(crate::ops::plugin_of("plugin.x"), None);
        assert_eq!(crate::ops::plugin_of("Plugin.Demo.Rot"), Some("Demo"));
    }

    #[test]
    fn cut_keeps_whole_characters() {
        assert_eq!(cut("ééé", 3), "é");
        assert_eq!(cut("abc", 10), "abc");
    }
}
