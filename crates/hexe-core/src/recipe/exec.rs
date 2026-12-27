//! The recipe executor: walks the block tree a build produced
//! (docs/design/transmutations-engine.md §5).
//!
//! Pure and synchronous. What bounds a run, whatever the recipe:
//!
//! - every step execution spends one of the run's `runs`;
//! - every operation call is charged its declared cost before it is made and
//!   its output's size after; every regex scan (register, subsection,
//!   conditional jump) and every build of a step from register references is
//!   charged too;
//! - a fork or subsection finds at most one piece more than the profile
//!   allows and is refused before any branch runs if all of its branches
//!   could not be paid for (a check: the calls are charged as they run);
//! - the bytes blocks hold at once, over every nesting level, are capped;
//! - the cancel flag and deadline are checked between steps.
//!
//! A budget or cap that is hit ends the run: `on_error = keep / drop` never
//! swallows it.

use std::borrow::Cow;
use std::sync::Arc;
use std::time::{Duration, Instant};

use memchr::memmem;
use regex::bytes::Regex;
use serde_json::{Map, Value};

use crate::ops::flow::{self, FlowStep, OnError};
use crate::ops::{Args, Capped, Cost, OpClass, OpCx, OpError, Operation};

use super::compile::{Body, Kind, Node, Step};
use super::process::ProcessRuntime;
use super::profile::Budgets;
use super::registers::{substitute, Registers, Slot, Unresolved, MAX_REGISTER_BYTES};
use super::run::{
    BlockRun, BranchStats, StepReport, StepState, StepValue, MAX_BLOCK_RUNS, MAX_VALUE,
};

/// Work charged for building a step from register references, besides the
/// length of its arguments.
const LATE_BUILD_WORK: u64 = 256;
/// The note on a step that failed in a branch whose failure was kept or
/// dropped.
const FAILED_IN_BRANCHES: &str = "failed in some branches";

/// Why a run stopped early.
#[derive(Debug)]
pub(super) enum Stop {
    /// A step failed.
    Op(OpError),
    /// The cancel flag was set.
    Cancelled,
    /// The deadline passed.
    TimedOut,
}

/// A stopped run, as it travels up the blocks.
#[derive(Debug)]
pub(super) struct Fail {
    /// Index of the step it stopped at.
    pub(super) index: usize,
    /// Branch numbers from the outermost fork inwards.
    pub(super) branch: Vec<u32>,
    /// Why.
    pub(super) stop: Stop,
    /// The bytes the innermost enclosing block (so far unwound) held.
    pub(super) held: Vec<u8>,
}

impl Fail {
    /// A failure no `on_error` setting may swallow: a cancel, a deadline, or
    /// a budget or cap of the run. Only a step failing on its *input* can be
    /// kept or dropped.
    fn is_final(&self) -> bool {
        match &self.stop {
            Stop::Cancelled | Stop::TimedOut => true,
            Stop::Op(e) => matches!(e, OpError::Cost { .. } | OpError::OutputTooLarge { .. }),
        }
    }
}

/// Where execution goes after a step.
enum Next {
    /// The next node.
    Continue,
    /// This node index of the same block.
    Goto(usize),
    /// Out of the block.
    Return,
}

/// An operation ready to call: the built one, or one built just now from
/// arguments that held register references.
enum OpRef<'a> {
    Ready(&'a dyn Operation),
    Built(Box<dyn Operation>),
}

impl OpRef<'_> {
    fn get(&self) -> &dyn Operation {
        match self {
            OpRef::Ready(op) => *op,
            OpRef::Built(op) => op.as_ref(),
        }
    }
}

/// How the branches' results become the block's result.
enum Assemble<'a> {
    /// Joined with a delimiter between them (fork).
    Join(&'a [u8]),
    /// Each replaces its range of the input (subsection).
    InPlace,
}

/// What one regex scan over `input_len` bytes costs: linear in the input,
/// scaled by the size of the pattern (the program grows with it).
fn scan_work(regex: &Regex, input_len: usize) -> u64 {
    let scale = u64::try_from(regex.as_str().len() / 256)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    Cost::linear(input_len).work.saturating_mul(scale)
}

/// What a step accumulated over the run, for its report.
#[derive(Debug, Clone, Copy, Default)]
struct Tally {
    len: usize,
    warning: Option<&'static str>,
}

/// One run's state.
pub(super) struct Exec<'a> {
    steps: &'a [Step],
    cx: OpCx<'a>,
    budgets: Budgets,
    work_left: u64,
    runs_left: u32,
    /// Wall time plugin operations may still use in this run.
    plugin_left: Duration,
    /// Bytes blocks hold right now, over every nesting level.
    live: usize,
    /// Steps after this 1-based position do not exist for this run.
    last: usize,
    /// For a preview: the branch to follow at each nesting depth, in the
    /// blocks still open at the last step.
    focus: &'a [u32],
    /// The branch numbers of the blocks being run, outermost first.
    path: Vec<u32>,
    reports: Vec<StepReport>,
    tallies: Vec<Tally>,
    /// The process steps' permit, sessions and logs.
    process: ProcessRuntime,
}

impl<'a> Exec<'a> {
    pub(super) fn new(
        steps: &'a [Step],
        cx: OpCx<'a>,
        budgets: Budgets,
        last: usize,
        focus: &'a [u32],
        reports: Vec<StepReport>,
        process: ProcessRuntime,
    ) -> Self {
        Self {
            steps,
            cx,
            budgets,
            work_left: budgets.work,
            runs_left: budgets.runs,
            plugin_left: budgets.plugin_time,
            live: 0,
            last,
            focus,
            path: Vec::new(),
            tallies: vec![Tally::default(); reports.len()],
            reports,
            process,
        }
    }

    /// The reports, once the run is over.
    pub(super) fn into_reports(self) -> Vec<StepReport> {
        let mut reports = self.reports;
        for (index, log) in self.process.finish() {
            if let Some(r) = reports.get_mut(index) {
                r.log = Some(Arc::from(log.bytes));
            }
        }
        reports
    }

    /// Runs process step `index` over `data` (charged like any call).
    fn call_process(
        &mut self,
        index: usize,
        op: &crate::ops::process::ProcessOp,
        data: &[u8],
        registers: &Registers,
    ) -> Result<(Vec<u8>, Option<&'static str>), OpError> {
        self.spend(Cost::linear(data.len()).work)?;
        let regs: Vec<Option<Arc<[u8]>>> = registers
            .iter()
            .map(|s| match s {
                Slot::Set(b) => Some(b.clone()),
                _ => None,
            })
            .collect();
        let cx = self.cx;
        let (out, note) = self.process.call(index, op, data, &regs, &cx)?;
        self.spend(Cost::linear(out.len()).work)?;
        Ok((out, note))
    }

    fn fail(&mut self, index: usize, error: OpError) -> Fail {
        let stop = match error {
            OpError::Cancelled => Stop::Cancelled,
            OpError::TimedOut => Stop::TimedOut,
            other => {
                if let Some(r) = self.reports.get_mut(index) {
                    r.failed = r.failed.saturating_add(1);
                    r.state = StepState::Failed(other.clone());
                }
                Stop::Op(other)
            }
        };
        Fail {
            index,
            branch: Vec::new(),
            stop,
            held: Vec::new(),
        }
    }

    /// The step's row after `tally` changed: it ran (so far) with these
    /// bytes and this note.
    fn show(&mut self, index: usize) {
        if let (Some(r), Some(t)) = (self.reports.get_mut(index), self.tallies.get(index)) {
            r.state = StepState::Ran {
                len: t.len,
                warning: t.warning,
            };
        }
    }

    /// Records one successful execution of step `index`.
    fn ran(&mut self, index: usize, len: usize, warning: Option<&'static str>) {
        if let Some(t) = self.tallies.get_mut(index) {
            t.len = t.len.saturating_add(len);
            t.warning = warning.or(t.warning);
        }
        if let Some(r) = self.reports.get_mut(index) {
            r.runs = r.runs.saturating_add(1);
        }
        self.show(index);
    }

    /// Keeps the start of what step `index` just made ([`StepValue`]).
    /// Inside a block the first branch that got through stays, so the row
    /// does not show whichever branch happened to run last.
    fn keep_value(&mut self, index: usize, out: &[u8]) {
        let in_block = !self.path.is_empty();
        let Some(r) = self.reports.get_mut(index) else {
            return;
        };
        if in_block && r.value.is_some() {
            return;
        }
        let v = r.value.get_or_insert_with(StepValue::default);
        v.head.clear();
        v.head
            .extend_from_slice(out.get(..MAX_VALUE).unwrap_or(out));
        v.len = out.len();
        v.branch.clone_from(&self.path);
    }

    /// A failure at step `index` was kept or dropped by its fork: the run
    /// goes on, so the row is not a failed run's row. It says so instead.
    fn swallowed(&mut self, index: usize) {
        if let Some(t) = self.tallies.get_mut(index) {
            t.warning = Some(FAILED_IN_BRANCHES);
        }
        self.show(index);
    }

    /// Spends one run for step `index`, after the cancel and deadline check.
    fn enter(&mut self, index: usize) -> Result<(), Fail> {
        if let Err(e) = self.cx.check() {
            return Err(self.fail(index, e));
        }
        if self.runs_left == 0 {
            return Err(self.fail(
                index,
                OpError::Cost {
                    what: "runs",
                    need: 1,
                    have: 0,
                },
            ));
        }
        self.runs_left -= 1;
        Ok(())
    }

    /// Charges `work` units, or refuses without charging.
    fn spend(&mut self, work: u64) -> Result<(), OpError> {
        if work > self.work_left {
            return Err(OpError::Cost {
                what: "work",
                need: work,
                have: self.work_left,
            });
        }
        self.work_left -= work;
        Ok(())
    }

    /// Accounts `bytes` more held by a block, or refuses.
    fn hold(&mut self, bytes: usize) -> Result<(), OpError> {
        let held = self.live.saturating_add(bytes);
        if held > self.budgets.live_bytes {
            return Err(OpError::Cost {
                what: "memory held",
                need: u64::try_from(held).unwrap_or(u64::MAX),
                have: u64::try_from(self.budgets.live_bytes).unwrap_or(u64::MAX),
            });
        }
        self.live = held;
        Ok(())
    }

    fn release(&mut self, bytes: usize) {
        self.live = self.live.saturating_sub(bytes);
    }

    /// The step's arguments with the registers written in. Charged: a step
    /// in a loop is built again on every pass.
    fn resolved(
        &mut self,
        raw: &Map<String, Value>,
        keys: &[String],
        registers: &Registers,
    ) -> Result<Value, OpError> {
        let unresolved = |e: Unresolved| match e {
            Unresolved::NotText(n) => OpError::Refused(format!("register $R{n} is not UTF-8 text")),
            Unresolved::NeverSet(n) => OpError::Refused(format!(
                "register $R{n} was never set: its register step did not run"
            )),
        };
        let mut map = raw.clone();
        let mut written = 0usize;
        for key in keys {
            match map.get_mut(key) {
                Some(Value::String(s)) => {
                    *s = substitute(s, registers).map_err(unresolved)?;
                    written = written.saturating_add(s.len());
                }
                Some(Value::Object(table)) => {
                    for v in table.values_mut() {
                        if let Value::String(s) = v {
                            *s = substitute(s, registers).map_err(unresolved)?;
                            written = written.saturating_add(s.len());
                        }
                    }
                }
                _ => {}
            }
        }
        self.spend(LATE_BUILD_WORK.saturating_add(u64::try_from(written).unwrap_or(u64::MAX)))?;
        Ok(Value::Object(map))
    }

    fn op_for(&mut self, step: &'a Step, registers: &Registers) -> Result<OpRef<'a>, OpError> {
        match &step.body {
            Body::Op(op) => Ok(OpRef::Ready(op.as_ref())),
            Body::Late { def, raw, keys } => {
                let value = self.resolved(raw, keys, registers)?;
                let args = Args::parse(def.meta().args, &value).map_err(OpError::Args)?;
                def.build(&args).map(OpRef::Built).map_err(OpError::Args)
            }
            _ => Err(OpError::Refused("not an operation".to_owned())),
        }
    }

    fn flow_for(
        &mut self,
        step: &'a Step,
        registers: &Registers,
    ) -> Result<Cow<'a, FlowStep>, OpError> {
        match &step.body {
            Body::Flow(flow) => Ok(Cow::Borrowed(flow)),
            Body::Late { def, raw, keys } => {
                let value = self.resolved(raw, keys, registers)?;
                flow::compile(def.meta().id, &value)
                    .map(Cow::Owned)
                    .map_err(OpError::Args)
            }
            _ => Err(OpError::Refused("not a flow step".to_owned())),
        }
    }

    /// Calls `op`: its declared cost is charged before the call, its
    /// output's size after it (growth is work too). A plugin operation is
    /// also charged its wall time against the run's plugin time, and is
    /// given what is left of it as its deadline.
    fn call(&mut self, op: &dyn Operation, data: &[u8], plugin: bool) -> Result<Vec<u8>, OpError> {
        if plugin {
            // A step built just now from a register reference is held to
            // the profile like one built with the recipe.
            if !self.budgets.plugins {
                return Err(OpError::Refused(
                    "plugin_ops_outside_workbench is off ([transmutations] in config.toml): \
                     plugin operations run only in the recipe view"
                        .to_owned(),
                ));
            }
            return self.call_plugin(op, data);
        }
        let cx = self.cx;
        self.call_counted(op, data, &cx)
    }

    /// [`call`](Self::call) for a plugin operation.
    fn call_plugin(&mut self, op: &dyn Operation, data: &[u8]) -> Result<Vec<u8>, OpError> {
        let have = self.plugin_left;
        let ms = |d: Duration| u64::try_from(d.as_millis()).unwrap_or(u64::MAX);
        if have.is_zero() {
            return Err(OpError::Cost {
                what: "plugin time (ms)",
                need: 1,
                have: 0,
            });
        }
        let start = Instant::now();
        let own = start.checked_add(have);
        let deadline = match (self.cx.deadline, own) {
            (Some(run), Some(own)) => Some(run.min(own)),
            (run, own) => run.or(own),
        };
        let cx = OpCx {
            deadline,
            ..self.cx
        };
        let result = self.call_counted(op, data, &cx);
        let spent = start.elapsed();
        self.plugin_left = have.saturating_sub(spent);
        let run_over = self.cx.deadline.is_some_and(|d| Instant::now() >= d);
        match result {
            // The plugin's own budget, not the run's deadline, stopped it.
            Err(OpError::TimedOut) if !run_over => Err(OpError::Cost {
                what: "plugin time (ms)",
                need: ms(spent).max(1),
                have: ms(have),
            }),
            Ok(_) if spent > have => Err(OpError::Cost {
                what: "plugin time (ms)",
                need: ms(spent),
                have: ms(have),
            }),
            other => other,
        }
    }

    /// Charges and makes one call of `op` within `cx`.
    fn call_counted(
        &mut self,
        op: &dyn Operation,
        data: &[u8],
        cx: &OpCx<'a>,
    ) -> Result<Vec<u8>, OpError> {
        // A step built just now from a register reference is held to the same
        // rule as one built with the recipe.
        if !self.budgets.heavy && op.class() != OpClass::Plain {
            return Err(OpError::Refused(format!(
                "{} is not allowed in this context",
                op.class().label()
            )));
        }
        let cost = op.cost(data.len());
        if cost.memory > self.budgets.memory {
            return Err(OpError::Cost {
                what: "memory",
                need: cost.memory,
                have: self.budgets.memory,
            });
        }
        self.spend(cost.work)?;
        let out = op.run(data, cx)?;
        self.spend(Cost::linear(out.len()).work)?;
        Ok(out)
    }

    /// Runs `nodes` over `data`. On failure the bytes this block held go
    /// into [`Fail::held`].
    pub(super) fn run_block(
        &mut self,
        nodes: &'a [Node],
        mut data: Vec<u8>,
        registers: &mut Registers,
        depth: usize,
    ) -> Result<Vec<u8>, Fail> {
        let mut ip = 0;
        // One counter for every jump of this block's run (CyberChef's rule).
        let mut jumps = 0u32;
        while let Some(node) = nodes.get(ip) {
            ip += 1;
            let before = data.len();
            let result = match node {
                Node::Step(i) if *i < self.last => self.step(*i, &mut data, registers, &mut jumps),
                Node::Block {
                    opener,
                    body,
                    floor,
                    end,
                } if *opener < self.last => self
                    .block(*opener, body, *floor, *end, &data, registers, depth)
                    .map(|out| {
                        data = out;
                        Next::Continue
                    }),
                // Beyond the preview's last step: as if the recipe ended.
                _ => Ok(Next::Continue),
            };
            // A branch's data counts as held; the recipe's own does not (it
            // is bounded by the output cap).
            let result = result.and_then(|next| {
                if depth > 0 && data.len() > before {
                    let grown = data.len() - before;
                    let index = match node {
                        Node::Step(i) | Node::Block { opener: i, .. } => *i,
                    };
                    self.hold(grown).map_err(|e| self.fail(index, e))?;
                } else if depth > 0 {
                    self.release(before - data.len());
                }
                Ok(next)
            });
            match result {
                Ok(Next::Continue) => {}
                Ok(Next::Goto(at)) => ip = at,
                Ok(Next::Return) => break,
                Err(mut fail) => {
                    fail.held = data;
                    return Err(fail);
                }
            }
        }
        Ok(data)
    }

    fn step(
        &mut self,
        index: usize,
        data: &mut Vec<u8>,
        registers: &mut Registers,
        jumps: &mut u32,
    ) -> Result<Next, Fail> {
        self.enter(index)?;
        let Some(step) = self.steps.get(index) else {
            return Ok(Next::Continue);
        };
        match step.kind {
            Kind::Op => {
                let out = self.op_for(step, registers).and_then(|op| {
                    if let Some(p) = op.get().process() {
                        return self.call_process(index, p, data, registers);
                    }
                    let out = self.call(op.get(), data, step.plugin)?;
                    Ok((out, op.get().warning()))
                });
                let (out, warning) = out.map_err(|e| self.fail(index, e))?;
                self.ran(index, out.len(), warning);
                self.keep_value(index, &out);
                *data = out;
                Ok(Next::Continue)
            }
            Kind::Register { base, groups } => {
                let Body::Flow(FlowStep::Register {
                    regex,
                    fail_unmatched,
                }) = &step.body
                else {
                    return Ok(Next::Continue);
                };
                self.spend(scan_work(regex, data.len()))
                    .map_err(|e| self.fail(index, e))?;
                if registers.len() < base + groups {
                    registers.resize(base + groups, Slot::Unset);
                }
                match regex.captures(data) {
                    Some(caps) => {
                        for g in 0..groups {
                            // A group that took no part in the match is empty.
                            let value = caps.get(g + 1).map_or(&[][..], |m| m.as_bytes());
                            if value.len() > MAX_REGISTER_BYTES {
                                return Err(self.fail(
                                    index,
                                    OpError::Refused(format!(
                                        "register $R{} would hold more than 64 KiB",
                                        base + g
                                    )),
                                ));
                            }
                            if let Some(slot) = registers.get_mut(base + g) {
                                *slot = Slot::Set(Arc::from(value));
                            }
                        }
                    }
                    None if *fail_unmatched => {
                        return Err(self.fail(
                            index,
                            OpError::Refused("the pattern does not match".to_owned()),
                        ));
                    }
                    None => {
                        for slot in registers.iter_mut().skip(base).take(groups) {
                            *slot = Slot::Left;
                        }
                    }
                }
                self.ran(index, data.len(), None);
                Ok(Next::Continue)
            }
            Kind::Return => {
                self.ran(index, data.len(), None);
                Ok(Next::Return)
            }
            Kind::Jump | Kind::JumpIf => {
                let flow = self
                    .flow_for(step, registers)
                    .map_err(|e| self.fail(index, e))?;
                // `None`: an empty pattern, which neither jumps nor resets.
                let (max, wants) = match flow.as_ref() {
                    FlowStep::Jump { max_jumps } => (*max_jumps, Some(true)),
                    FlowStep::JumpIf {
                        regex,
                        invert,
                        max_jumps,
                    } => {
                        let wants = match regex {
                            Some(r) => {
                                self.spend(scan_work(r, data.len()))
                                    .map_err(|e| self.fail(index, e))?;
                                Some(r.is_match(data) != *invert)
                            }
                            None => None,
                        };
                        (*max_jumps, wants)
                    }
                    _ => (0, None),
                };
                // A label beyond the preview's last step does not exist.
                let target = step.target.filter(|(_, label)| *label < self.last);
                // The condition first: only a jump that would be taken can
                // be stopped by the limit.
                let (next, warning) = match (wants, target) {
                    (None, _) => (Next::Continue, None),
                    (Some(false), _) | (Some(true), None) => {
                        *jumps = 0;
                        (Next::Continue, None)
                    }
                    (Some(true), Some(_)) if *jumps >= max => {
                        *jumps = 0;
                        (Next::Continue, Some("jump limit reached"))
                    }
                    (Some(true), Some((at, _))) => {
                        *jumps += 1;
                        (Next::Goto(at + 1), None)
                    }
                };
                self.ran(index, data.len(), warning);
                Ok(next)
            }
            // Label, and anything that is not executed.
            _ => {
                self.ran(index, data.len(), None);
                Ok(Next::Continue)
            }
        }
    }

    /// The pieces of a fork or the sections of a subsection, as byte ranges:
    /// at most one more than the profile's branch count is ever looked for,
    /// and the scan is charged.
    fn ranges(&mut self, flow: &FlowStep, data: &[u8]) -> Result<Vec<(usize, usize)>, OpError> {
        let allowed = self.budgets.branches;
        let cap = usize::try_from(allowed).unwrap_or(usize::MAX);
        let over = move |found: usize| OpError::Cost {
            what: "branches",
            need: u64::try_from(found).unwrap_or(u64::MAX),
            have: u64::from(allowed),
        };
        match flow {
            FlowStep::Fork { split, .. } => {
                self.spend(Cost::linear(data.len()).work)?;
                let mut ranges = Vec::new();
                let mut start = 0;
                // `cap` delimiters make `cap + 1` pieces: one too many.
                for at in memmem::find_iter(data, split).take(cap) {
                    ranges.push((start, at));
                    start = at + split.len();
                }
                ranges.push((start, data.len()));
                if ranges.len() > cap {
                    return Err(over(ranges.len()));
                }
                Ok(ranges)
            }
            FlowStep::Subsection { regex, global, .. } => {
                self.spend(scan_work(regex, data.len()))?;
                let take = if *global { cap.saturating_add(1) } else { 1 };
                let ranges: Vec<(usize, usize)> = regex
                    .captures_iter(data)
                    .take(take)
                    .filter_map(|caps| {
                        // Group 1 when it took part, else the whole match.
                        let m = caps.get(1).or_else(|| caps.get(0))?;
                        Some((m.start(), m.end()))
                    })
                    .collect();
                if ranges.len() > cap {
                    return Err(over(ranges.len()));
                }
                Ok(ranges)
            }
            _ => Ok(Vec::new()),
        }
    }

    /// Runs a fork or subsection: finds the pieces, checks that every
    /// branch can be paid for, runs the body per piece and assembles the
    /// result. `end` is the index of the step that closes it.
    #[allow(clippy::too_many_arguments)]
    fn block(
        &mut self,
        opener: usize,
        body: &'a [Node],
        floor: u64,
        end: usize,
        data: &[u8],
        registers: &Registers,
        depth: usize,
    ) -> Result<Vec<u8>, Fail> {
        self.enter(opener)?;
        let Some(step) = self.steps.get(opener) else {
            return Ok(data.to_vec());
        };
        let flow = self
            .flow_for(step, registers)
            .map_err(|e| self.fail(opener, e))?;
        let (on_error, assemble) = match flow.as_ref() {
            FlowStep::Fork { join, on_error, .. } => (*on_error, Assemble::Join(join)),
            FlowStep::Subsection { on_error, .. } => (*on_error, Assemble::InPlace),
            _ => return Ok(data.to_vec()),
        };
        let ranges = self
            .ranges(flow.as_ref(), data)
            .map_err(|e| self.fail(opener, e))?;
        let total = u32::try_from(ranges.len()).unwrap_or(u32::MAX);

        // Every branch pays at least the body's argument-only cost. If the
        // lot cannot be paid, refuse before the first expensive call. This
        // is a check: the calls themselves are charged as they run.
        let need = floor.saturating_mul(u64::from(total));
        if need > self.work_left {
            return Err(self.fail(
                opener,
                OpError::Cost {
                    what: "work",
                    need,
                    have: self.work_left,
                },
            ));
        }

        // A preview of one branch: follow it alone and show its bytes. Only
        // a block still open at the last step holds the previewed one; a
        // block closed before it runs whole (TX-REV #1).
        let open_at_last = end >= self.last;
        if let Some(&wanted) = self.focus.get(depth).filter(|_| open_at_last) {
            let pick = usize::try_from(wanted)
                .unwrap_or(usize::MAX)
                .min(ranges.len().saturating_sub(1));
            let Some(&(start, stop)) = ranges.get(pick) else {
                self.ran(opener, data.len(), None);
                return Ok(data.to_vec());
            };
            // `pick` fits: it is below `ranges.len()`, itself from `total`.
            let number = u32::try_from(pick).unwrap_or(u32::MAX);
            self.path.push(number);
            let out = self.branch(
                opener,
                body,
                data.get(start..stop).unwrap_or_default(),
                registers,
                depth,
            );
            self.path.pop();
            let out = out.map_err(|mut f| {
                f.branch.insert(0, number);
                f
            })?;
            self.ran(opener, out.len(), None);
            self.keep_value(opener, &out);
            return Ok(out);
        }

        let mut out = Capped::new(self.cx.limit, data.len().min(self.cx.limit));
        let mut held = 0usize;
        let mut failed = 0u32;
        let mut first_failed = None;
        let mut copied = 0;
        let mut emitted = false;
        let mut failure = None;
        for (number, &(start, end)) in ranges.iter().enumerate() {
            let number = u32::try_from(number).unwrap_or(u32::MAX);
            let piece = data.get(start..end).unwrap_or_default();
            self.path.push(number);
            let ran = self.branch(opener, body, piece, registers, depth);
            self.path.pop();
            let result = match ran {
                Ok(bytes) => Some(bytes),
                Err(mut fail) => {
                    if on_error == OnError::Stop || fail.is_final() {
                        fail.branch.insert(0, number);
                        failure = Some(fail);
                        break;
                    }
                    failed += 1;
                    first_failed.get_or_insert(number);
                    self.swallowed(fail.index);
                    match on_error {
                        OnError::Keep => Some(std::mem::take(&mut fail.held)),
                        _ => None,
                    }
                }
            };
            let before = out.len();
            let pushed = match (&assemble, result) {
                (Assemble::Join(join), Some(bytes)) => {
                    let lead = if emitted { out.push(join) } else { Ok(()) };
                    emitted = true;
                    lead.and_then(|()| out.push(&bytes))
                }
                (Assemble::Join(_), None) => Ok(()),
                (Assemble::InPlace, result) => {
                    let lead = out.push(data.get(copied..start).unwrap_or_default());
                    copied = end;
                    lead.and_then(|()| out.push(result.as_deref().unwrap_or_default()))
                }
            };
            let grown = out.len() - before;
            held += grown;
            if let Err(e) = pushed.and_then(|()| self.hold(grown)) {
                failure = Some(self.fail(opener, e));
                break;
            }
        }
        if failure.is_none() {
            if let Assemble::InPlace = assemble {
                let before = out.len();
                let tail = out.push(data.get(copied..).unwrap_or_default());
                let grown = out.len() - before;
                held += grown;
                if let Err(e) = tail.and_then(|()| self.hold(grown)) {
                    failure = Some(self.fail(opener, e));
                }
            }
        }
        // The joined result passes to the caller, which accounts for it as
        // its own data.
        self.release(held);
        if let Some(fail) = failure {
            return Err(fail);
        }
        let out = out.into_inner();
        self.ran(
            opener,
            out.len(),
            (failed > 0).then_some("some branches failed"),
        );
        self.keep_value(opener, &out);
        if let Some(r) = self.reports.get_mut(opener) {
            let stats = r.branches.get_or_insert(BranchStats {
                total: 0,
                failed: 0,
                first_failed: None,
            });
            stats.total = stats.total.saturating_add(total);
            stats.failed = stats.failed.saturating_add(failed);
            if stats.first_failed.is_none() {
                stats.first_failed = first_failed;
            }
            // One entry per path: a loop that runs the block again in the
            // same branch adds no new branch a preview could name.
            let room = r.block_runs.len() < MAX_BLOCK_RUNS;
            match r.block_runs.last_mut() {
                Some(last) if last.path == self.path => {
                    last.branches = last.branches.max(total);
                    last.first_failed = last.first_failed.or(first_failed);
                }
                _ if room => r.block_runs.push(BlockRun {
                    path: self.path.clone(),
                    branches: total,
                    first_failed,
                }),
                _ => {}
            }
        }
        Ok(out)
    }

    /// Runs the body over one piece. The piece is held while it runs; a
    /// branch sees the registers set before the block and keeps its own to
    /// itself.
    fn branch(
        &mut self,
        opener: usize,
        body: &'a [Node],
        piece: &[u8],
        registers: &Registers,
        depth: usize,
    ) -> Result<Vec<u8>, Fail> {
        self.hold(piece.len()).map_err(|e| self.fail(opener, e))?;
        let before = self.live;
        let mut own = registers.clone();
        let result = self.run_block(body, piece.to_vec(), &mut own, depth + 1);
        // Whatever the body grew or shrank the branch's data by is released
        // with it.
        self.live = before.saturating_sub(piece.len());
        result
    }
}
