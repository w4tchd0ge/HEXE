//! Run profiles: where a recipe runs decides what it may spend
//! (docs/design/transmutations-engine.md §2 "Cost model" and §6).
//!
//! A [`Profile`] is a required argument of [`Recipe::build`](super::Recipe::build)
//! and has no default, so every consumer states its context. Its
//! [`Budgets`] are ceilings a recipe or a caller can lower, never raise.

use std::time::Duration;

/// The context a recipe is built for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Profile {
    /// The workbench and previews: everything is allowed.
    Workbench,
    /// A sample run shown to the operator (the Apprentice's recipe card):
    /// small budgets, no plugin operations.
    Sample,
    /// A recipe applied once per payload (scanner checks, Ritual, Casts,
    /// Canary forms): counted budgets only and no wall-clock deadline, so
    /// the bytes never depend on timing; no plugin operations.
    Payload,
}

/// What one run may spend under a [`Profile`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budgets {
    /// Work units for the whole run (see [`Cost`](crate::ops::Cost)).
    pub work: u64,
    /// Peak memory of one operation call, in bytes.
    pub memory: u64,
    /// Step executions in one run.
    pub runs: u32,
    /// Branches of one fork or subsection.
    pub branches: u32,
    /// Cap on every step's output, in bytes.
    pub output: usize,
    /// Cap on the bytes forks and subsections hold at once, over every
    /// nesting level (pieces, branch data and joined results; the recipe's
    /// own input and output are bounded by `output`).
    pub live_bytes: usize,
    /// Whether a wall-clock deadline may stop the run.
    pub deadline: bool,
    /// Wall time plugin operations may use in one run.
    pub plugin_time: Duration,
    /// Whether plugin operations may be built at all.
    pub plugins: bool,
    /// Whether key derivation and brute force ([`OpClass`](crate::ops::OpClass))
    /// may run at all, whatever their parameters.
    pub heavy: bool,
}

/// Wall time plugin operations may use in one payload or sample run when the
/// operator opted in (`[transmutations] plugin_ops_outside_workbench`).
pub const OPTED_IN_PLUGIN_TIME: Duration = Duration::from_millis(250);

impl Profile {
    /// The profile's budgets with the operator's plugin opt-in applied:
    /// with `plugins_outside_workbench`, a payload or sample run may build
    /// plugin operations and spend [`OPTED_IN_PLUGIN_TIME`] in them. Only
    /// the engine's registry carries the opt-in
    /// ([`OpLookup::plugins_outside_workbench`](crate::ops::OpLookup::plugins_outside_workbench)).
    pub const fn budgets_for(self, plugins_outside_workbench: bool) -> Budgets {
        let budgets = self.budgets();
        match self {
            Profile::Sample | Profile::Payload if plugins_outside_workbench => Budgets {
                plugins: true,
                plugin_time: OPTED_IN_PLUGIN_TIME,
                ..budgets
            },
            _ => budgets,
        }
    }

    /// The profile's budgets.
    pub const fn budgets(self) -> Budgets {
        const MIB: usize = 1024 * 1024;
        match self {
            Profile::Workbench => Budgets {
                work: 1 << 28,
                memory: 256 * MIB as u64,
                runs: 1_000_000,
                branches: 10_000,
                output: 64 * MIB,
                live_bytes: 192 * MIB,
                deadline: true,
                plugin_time: Duration::from_secs(5),
                plugins: true,
                heavy: true,
            },
            Profile::Sample => Budgets {
                work: 1 << 20,
                memory: 64 * MIB as u64,
                runs: 100_000,
                branches: 1_000,
                output: MIB,
                live_bytes: 4 * MIB,
                deadline: true,
                plugin_time: Duration::ZERO,
                plugins: false,
                heavy: false,
            },
            Profile::Payload => Budgets {
                // What a check's recipe could always do: 100 steps, each
                // reading and writing at most 1 MiB. A call is charged for
                // its input and its output, 32,770 units at that size, so
                // the whole shape is 3,277,000: under this budget.
                work: 1 << 22,
                memory: 8 * MIB as u64,
                runs: 10_000,
                branches: 256,
                output: MIB,
                live_bytes: 4 * MIB,
                deadline: false,
                plugin_time: Duration::ZERO,
                plugins: false,
                heavy: false,
            },
        }
    }
}
