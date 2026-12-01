//! The recipe runner: enabled operations in order over the input, each
//! bounded by an output cap, with a per-operation report (docs/ux/
//! cauldron.md §3.1–3.2).
//!
//! Pure and synchronous: an inline run (small input) calls it on the UI
//! thread with a small budget; larger runs call it on the blocking pool
//! with the global cap, a deadline and a cancel flag checked between
//! operations (each operation is linear in its input, so one step is
//! bounded by the cap).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use crate::ops::{OpError, OpSpec, Operation, MAX_OUTPUT};

/// One built operation of a [`BuiltRecipe`].
#[derive(Debug)]
pub(super) struct Step {
    title: &'static str,
    op: Box<dyn Operation>,
    enabled: bool,
}

/// Wraps a built operation as a step.
pub(super) fn step(spec: &'static OpSpec, op: Box<dyn Operation>, enabled: bool) -> Step {
    Step {
        title: spec.title,
        op,
        enabled,
    }
}

/// A recipe whose operations are all built: running it can only fail on
/// its input (or a limit).
#[derive(Debug)]
pub struct BuiltRecipe {
    steps: Vec<Step>,
}

/// Bounds of one run.
#[derive(Debug, Clone)]
pub struct RunLimits {
    /// Cap on every intermediate output (and so the result).
    pub max_output: usize,
    /// Stop before starting an operation once this instant has passed.
    pub deadline: Option<Instant>,
    /// Stop before starting an operation once this is set (a newer run
    /// made this one stale).
    pub cancel: Option<Arc<AtomicBool>>,
    /// Run only operations 1..=n (a per-operation preview); `None` runs
    /// all.
    pub stop_after: Option<usize>,
}

impl Default for RunLimits {
    fn default() -> Self {
        Self {
            max_output: MAX_OUTPUT,
            deadline: None,
            cancel: None,
            stop_after: None,
        }
    }
}

impl RunLimits {
    /// The defaults with another output cap (the inline budget).
    pub fn with_max_output(max_output: usize) -> Self {
        Self {
            max_output,
            ..Self::default()
        }
    }
}

/// What happened to one operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepState {
    /// Switched off: skipped.
    Off,
    /// Ran, producing `len` bytes; `warning` is a non-fatal note (`!`).
    Ran {
        /// Output size.
        len: usize,
        /// E.g. `Find is empty`.
        warning: Option<&'static str>,
    },
    /// Failed on its input.
    Failed(OpError),
    /// Not reached (after a failure, a stop or [`RunLimits::stop_after`]).
    NotRun,
}

/// The report for one operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepReport {
    /// The operation's title.
    pub title: &'static str,
    /// What happened.
    pub state: StepState,
}

/// The outcome of a run as a whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunStatus {
    /// Every enabled operation ran.
    Ran,
    /// The recipe has no operations: the output is the input.
    NoOperations,
    /// Every operation is off: the output is the input.
    AllOff,
    /// Operation `position` (1-based) failed; the output holds its input.
    Failed {
        /// 1-based position.
        position: usize,
        /// Its title.
        title: &'static str,
        /// Why.
        error: OpError,
    },
    /// The deadline passed before operation `position`; the output holds
    /// its input.
    TimedOut {
        /// 1-based position of the first operation not started.
        position: usize,
    },
    /// Cancelled before operation `position`.
    Cancelled {
        /// 1-based position of the first operation not started.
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
    /// One report per operation, in recipe order.
    pub steps: Vec<StepReport>,
    /// The last bytes produced (the input when nothing ran; the failing
    /// operation's input on failure).
    pub output: Vec<u8>,
}

impl BuiltRecipe {
    pub(super) fn new(steps: Vec<Step>) -> Self {
        Self { steps }
    }

    /// Number of operations (on and off).
    pub fn len(&self) -> usize {
        self.steps.len()
    }

    /// Whether the recipe has no operations.
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// Runs the enabled operations over `input` within `limits`. Never
    /// panics; every failure is in the returned status.
    pub fn run(&self, input: &[u8], limits: &RunLimits) -> RunOutput {
        let mut steps: Vec<StepReport> = self
            .steps
            .iter()
            .map(|s| StepReport {
                title: s.title,
                state: if s.enabled {
                    StepState::NotRun
                } else {
                    StepState::Off
                },
            })
            .collect();
        if self.steps.is_empty() {
            return RunOutput {
                status: RunStatus::NoOperations,
                steps,
                output: input.to_vec(),
            };
        }
        if self.steps.iter().all(|s| !s.enabled) {
            return RunOutput {
                status: RunStatus::AllOff,
                steps,
                output: input.to_vec(),
            };
        }
        let last = limits.stop_after.unwrap_or(usize::MAX);
        let mut current: Option<Vec<u8>> = None;
        let mut status = RunStatus::Ran;
        for (i, (step, report)) in self.steps.iter().zip(steps.iter_mut()).enumerate() {
            let position = i + 1;
            if position > last {
                break;
            }
            if !step.enabled {
                continue;
            }
            if limits
                .cancel
                .as_ref()
                .is_some_and(|c| c.load(Ordering::Relaxed))
            {
                status = RunStatus::Cancelled { position };
                break;
            }
            if limits.deadline.is_some_and(|d| Instant::now() >= d) {
                status = RunStatus::TimedOut { position };
                break;
            }
            let src = current.as_deref().unwrap_or(input);
            match step.op.apply_within(src, limits.max_output) {
                Ok(out) => {
                    report.state = StepState::Ran {
                        len: out.len(),
                        warning: step.op.warning(),
                    };
                    current = Some(out);
                }
                Err(error) => {
                    report.state = StepState::Failed(error.clone());
                    status = RunStatus::Failed {
                        position,
                        title: step.title,
                        error,
                    };
                    break;
                }
            }
        }
        RunOutput {
            status,
            steps,
            output: current.unwrap_or_else(|| input.to_vec()),
        }
    }
}
