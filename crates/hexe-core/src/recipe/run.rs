//! Running a built recipe: limits, reports and the entry points
//! (docs/design/transmutations-engine.md §5–§6; docs/ux/cauldron.md
//! §3.1–3.2).
//!
//! Pure and synchronous. A caller on the UI thread uses
//! [`BuiltRecipe::run_inline`], which gives up (`None`) as soon as the run
//! stops being small; everything else runs [`BuiltRecipe::run`] off the UI
//! thread with a cancel flag and, where the profile allows one, a deadline.
//!
//! A built recipe carries the [`Profile`] it was built for; its budgets are
//! ceilings the [`RunLimits`] can lower, never raise. Every operation call is
//! charged its declared [`Cost`](crate::ops::Cost) *before* it runs.

use std::fmt;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;

use crate::ops::{OpCx, OpError, MAX_OUTPUT};

use super::compile::{Kind, Node, Step};
use super::exec::{Exec, Stop};
use super::profile::Budgets;
use super::Profile;

/// Largest input [`BuiltRecipe::run_inline`] takes.
pub const INLINE_MAX_INPUT: usize = 16 * 1024;
/// Output cap of an inline run.
pub const INLINE_MAX_OUTPUT: usize = 64 * 1024;
/// Work units of an inline run.
pub const INLINE_WORK: u64 = 4096;
/// Step executions of an inline run.
pub const INLINE_RUNS: u32 = 256;

/// A recipe whose operations are all built: running it can only fail on
/// its input (or a limit).
#[derive(Debug)]
pub struct BuiltRecipe {
    steps: Vec<Step>,
    tree: Vec<Node>,
    profile: Profile,
    /// The profile's budgets with the operator's plugin opt-in as it was
    /// when the recipe was built.
    budgets: Budgets,
}

/// Bounds of one run.
#[derive(Debug, Clone)]
pub struct RunLimits {
    /// Cap on every intermediate output (and so the result).
    pub max_output: usize,
    /// Stop once this instant has passed (ignored where the profile allows
    /// no deadline).
    pub deadline: Option<Instant>,
    /// Stop once this is set (a newer run made this one stale).
    pub cancel: Option<Arc<AtomicBool>>,
    /// Run the recipe as if it ended after step n (a per-step preview: open
    /// forks close there); `None` runs all.
    pub stop_after: Option<usize>,
    /// For a preview: the one branch to follow in each block that holds
    /// the last step (`stop_after`), outermost first; its bytes are shown
    /// instead of the joined result. A block closed before that step runs
    /// every branch. Empty runs every branch.
    pub focus: Vec<u32>,
    /// What process steps (`shell`, `python`) may run: set by the engine
    /// for an explicit bake only. `None` (every other run): a process step
    /// fails without starting anything (PT-L3.3).
    pub process: Option<Arc<super::ProcessPermit>>,
}

impl Default for RunLimits {
    fn default() -> Self {
        Self {
            max_output: MAX_OUTPUT,
            deadline: None,
            cancel: None,
            stop_after: None,
            focus: Vec::new(),
            process: None,
        }
    }
}

impl RunLimits {
    /// The defaults with another output cap.
    pub fn with_max_output(max_output: usize) -> Self {
        Self {
            max_output,
            ..Self::default()
        }
    }
}

/// What happened to one step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepState {
    /// Switched off: skipped.
    Off,
    /// Never executed by design: a comment, or a `merge` (which only marks
    /// where a block ends). `warning` is a build-time note (`!`).
    Note {
        /// E.g. `nothing to merge`.
        warning: Option<&'static str>,
    },
    /// Ran. `len` is the bytes it produced, summed over every time it ran
    /// (once per branch inside a fork, once per pass in a loop); `warning`
    /// is a non-fatal note (`!`).
    Ran {
        /// Output size.
        len: usize,
        /// E.g. `Find is empty`, `jump limit reached`.
        warning: Option<&'static str>,
    },
    /// Failed on its input.
    Failed(OpError),
    /// Not reached (after a failure, a stop or [`RunLimits::stop_after`]).
    NotRun,
}

/// How the branches of a fork or subsection went, over the whole run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BranchStats {
    /// Branches run.
    pub total: u32,
    /// Branches that failed (and were kept or dropped).
    pub failed: u32,
    /// The number of the first one that failed.
    pub first_failed: Option<u32>,
}

/// One run of a fork or subsection: the branch it ran in at each
/// enclosing block (outermost first) and how many branches it had. A
/// preview names one branch of a nested block by `path` plus its number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockRun {
    /// The branch numbers of the enclosing blocks, outermost first.
    pub path: Vec<u32>,
    /// Branches of this run.
    pub branches: u32,
    /// The number of the first branch of this run that failed.
    pub first_failed: Option<u32>,
}

/// Most [`StepReport::block_runs`] kept for one step: a preview can name
/// a branch of these; the counts in [`BranchStats`] still cover every run.
pub const MAX_BLOCK_RUNS: usize = 4096;

/// Most bytes of a step's output kept as its [`StepValue`]: enough for a
/// line on any screen, so a report stays small whatever the output is.
pub const MAX_VALUE: usize = 512;

/// The start of what a step made, for a list of steps that shows the value
/// after each one. A fork's or subsection's is its assembled result; a step
/// that ran more than once keeps the last run's outside a block and the
/// first run's inside one: the first branch that got through, named by
/// [`StepValue::branch`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StepValue {
    /// The first bytes, at most [`MAX_VALUE`] (untrusted: escape them to
    /// show them).
    pub head: Vec<u8>,
    /// How long that output was.
    pub len: usize,
    /// The branch it was made in: one number per enclosing block, outermost
    /// first; empty outside a block.
    pub branch: Vec<u32>,
}

/// The report for one step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepReport {
    /// The operation's title (owned: a plugin's title is not static).
    pub title: Arc<str>,
    /// What happened.
    pub state: StepState,
    /// How many times it ran (`×120` inside a fork of 120 branches).
    pub runs: u32,
    /// How many times it failed on its input (in a branch whose failure was
    /// kept or dropped, or once when it ended the run).
    pub failed: u32,
    /// For a `fork` / `subsection`: its branches.
    pub branches: Option<BranchStats>,
    /// For a `fork` / `subsection`: each run that ran every branch, in run
    /// order (one per path; at most [`MAX_BLOCK_RUNS`]).
    pub block_runs: Vec<BlockRun>,
    /// For a process step: what the program wrote to stderr (a python
    /// step's `print()`), at most [`MAX_PROCESS_LOG`](super::MAX_PROCESS_LOG)
    /// bytes, as written (untrusted: escape it to show it).
    pub log: Option<Arc<[u8]>>,
    /// For an operation, a fork or a subsection that ran: the start of what
    /// it made. `None` for steps that change no bytes and those that did
    /// not finish.
    pub value: Option<StepValue>,
}

/// The outcome of a run as a whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunStatus {
    /// Every enabled step ran.
    Ran,
    /// The recipe has no steps: the output is the input.
    NoOperations,
    /// Every step is off: the output is the input.
    AllOff,
    /// Step `position` (1-based) failed; the output holds the bytes the
    /// recipe had before the failing top-level step.
    Failed {
        /// 1-based position.
        position: usize,
        /// Its title.
        title: Arc<str>,
        /// The branch it failed in, from the outermost fork inwards (empty
        /// outside a fork or subsection).
        branch: Vec<u32>,
        /// Why.
        error: OpError,
    },
    /// The deadline passed at step `position`.
    TimedOut {
        /// 1-based position of the step not finished.
        position: usize,
    },
    /// Cancelled at step `position`.
    Cancelled {
        /// 1-based position of the step not finished.
        position: usize,
    },
}

impl RunStatus {
    /// Whether the run reached the end.
    pub fn is_complete(&self) -> bool {
        matches!(self, Self::Ran | Self::NoOperations | Self::AllOff)
    }
}

/// A run's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOutput {
    /// How it ended.
    pub status: RunStatus,
    /// One report per step, in recipe order.
    pub steps: Vec<StepReport>,
    /// The last bytes produced (the input when nothing ran; see
    /// [`RunStatus::Failed`] on failure).
    pub output: Vec<u8>,
}

/// Why [`BuiltRecipe::apply`] produced no bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunFailure(pub RunStatus);

impl fmt::Display for RunFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            RunStatus::Failed {
                position,
                title,
                error,
                ..
            } => write!(f, "step {position} ({title}): {error}"),
            RunStatus::TimedOut { position } => write!(f, "step {position}: timed out"),
            RunStatus::Cancelled { position } => write!(f, "step {position}: cancelled"),
            _ => f.write_str("the recipe did not run"),
        }
    }
}

impl std::error::Error for RunFailure {}

impl BuiltRecipe {
    pub(super) fn new(
        steps: Vec<Step>,
        tree: Vec<Node>,
        profile: Profile,
        budgets: Budgets,
    ) -> Self {
        Self {
            steps,
            tree,
            profile,
            budgets,
        }
    }

    /// The budgets a run of this recipe has (the profile's, with the
    /// operator's plugin opt-in applied at build).
    pub fn budgets(&self) -> Budgets {
        self.budgets
    }

    /// Whether any enabled step is a plugin operation (one whose plugin is
    /// not loaded included).
    pub fn has_plugin_steps(&self) -> bool {
        self.steps.iter().any(|s| s.enabled && s.plugin)
    }

    /// The profile this recipe was built for.
    pub fn profile(&self) -> Profile {
        self.profile
    }

    /// Number of steps (on and off).
    pub fn len(&self) -> usize {
        self.steps.len()
    }

    /// Whether the recipe has no steps.
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// Whether any enabled step is a process step (`shell`, `python`): the
    /// recipe is not deterministic (chip `runs a command`), is never
    /// payload-safe, and runs only on a bake (PT-L3.3).
    pub fn has_process_steps(&self) -> bool {
        self.steps.iter().any(|s| s.enabled && s.process)
    }

    /// Whether any enabled step is a flow-control step that changes what
    /// runs (a comment or a label alone does not count).
    pub fn has_flow(&self) -> bool {
        self.steps
            .iter()
            .any(|s| s.enabled && !matches!(s.kind, Kind::Op | Kind::Comment | Kind::Label))
    }

    /// Runs the recipe over `input` within `limits` and the profile's
    /// budgets. Never panics and always ends; every failure is in the
    /// returned status.
    pub fn run(&self, input: &[u8], limits: &RunLimits) -> RunOutput {
        self.run_with(self.budgets, input, limits)
    }

    /// The transformed bytes, or why there are none. For consumers that send
    /// the result (a payload): a failed run never yields a half-transformed
    /// buffer.
    pub fn apply(&self, input: &[u8]) -> Result<Vec<u8>, RunFailure> {
        let out = self.run(input, &RunLimits::default());
        if out.status.is_complete() {
            Ok(out.output)
        } else {
            Err(RunFailure(out.status))
        }
    }

    /// Runs the recipe if that is small enough for the UI thread: an input
    /// of at most [`INLINE_MAX_INPUT`], no plugin operation, and at most
    /// [`INLINE_WORK`] work, [`INLINE_RUNS`] step executions, no extra
    /// memory and [`INLINE_MAX_OUTPUT`] of output. `None` as soon as any of
    /// that is exceeded (a fork or loop that turns out large stops at once):
    /// run it off the UI thread instead.
    pub fn run_inline(&self, input: &[u8], limits: &RunLimits) -> Option<RunOutput> {
        if input.len() > INLINE_MAX_INPUT
            || self
                .steps
                .iter()
                .any(|s| s.enabled && (s.plugin || s.process))
        {
            return None;
        }
        let profile = self.budgets;
        let budgets = Budgets {
            work: profile.work.min(INLINE_WORK),
            memory: 0,
            runs: profile.runs.min(INLINE_RUNS),
            output: profile.output.min(INLINE_MAX_OUTPUT),
            live_bytes: profile.live_bytes.min(4 * INLINE_MAX_OUTPUT),
            deadline: false,
            ..profile
        };
        let out = self.run_with(budgets, input, limits);
        match out.status {
            RunStatus::Failed {
                error: OpError::Cost { .. } | OpError::OutputTooLarge { .. },
                ..
            } => None,
            _ => Some(out),
        }
    }

    fn run_with(&self, budgets: Budgets, input: &[u8], limits: &RunLimits) -> RunOutput {
        let reports: Vec<StepReport> = self
            .steps
            .iter()
            .map(|s| StepReport {
                title: s.title.clone(),
                state: match (s.enabled, s.kind) {
                    (false, _) => StepState::Off,
                    (true, Kind::Comment | Kind::Merge) => StepState::Note { warning: s.note },
                    (true, _) => StepState::NotRun,
                },
                runs: 0,
                failed: 0,
                branches: None,
                block_runs: Vec::new(),
                log: None,
                value: None,
            })
            .collect();
        let done = |status, steps| RunOutput {
            status,
            steps,
            output: input.to_vec(),
        };
        if self.steps.is_empty() {
            return done(RunStatus::NoOperations, reports);
        }
        if self.steps.iter().all(|s| !s.enabled) {
            return done(RunStatus::AllOff, reports);
        }
        let never = AtomicBool::new(false);
        let mut exec = Exec::new(
            &self.steps,
            OpCx {
                limit: limits.max_output.min(budgets.output),
                cancel: limits.cancel.as_deref().unwrap_or(&never),
                deadline: limits.deadline.filter(|_| budgets.deadline),
                memory: budgets.memory,
            },
            budgets,
            limits.stop_after.unwrap_or(usize::MAX),
            &limits.focus,
            reports,
            super::process::ProcessRuntime::new(
                limits.process.clone(),
                self.profile == Profile::Workbench,
            ),
        );
        let result = exec.run_block(&self.tree, input.to_vec(), &mut Vec::new(), 0);
        let steps = exec.into_reports();
        match result {
            Ok(output) => RunOutput {
                status: RunStatus::Ran,
                steps,
                output,
            },
            Err(fail) => {
                let position = fail.index + 1;
                let status = match fail.stop {
                    Stop::Cancelled => RunStatus::Cancelled { position },
                    Stop::TimedOut => RunStatus::TimedOut { position },
                    Stop::Op(error) => RunStatus::Failed {
                        position,
                        title: self
                            .steps
                            .get(fail.index)
                            .map_or_else(|| Arc::from(""), |s| s.title.clone()),
                        branch: fail.branch,
                        error,
                    },
                };
                RunOutput {
                    status,
                    steps,
                    output: fail.held,
                }
            }
        }
    }
}
