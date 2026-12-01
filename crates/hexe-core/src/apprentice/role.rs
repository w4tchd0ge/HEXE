//! Who is calling the tools (design note §4.1 point 4, §14.3, §16).
//!
//! The [`Tier`] decides whether a tool may touch the target; the [`Role`]
//! decides which of the revision-2 tools exist for a caller at all: the
//! built-in driver's **main** thread, one of its **task** threads, one of
//! its two **background** roles (the traffic **observer**, design note §15,
//! and the Recast tab **namer**, §17), or an external **MCP** client. [`MemoryMode`] (`[apprentice] memory`) removes
//! or keeps the memory tools. Together they form the [`Offer`] that
//! [`tools::list_tools`](super::tools::list_tools) lists and
//! [`tools::call_tool`](super::tools::call_tool) enforces: a tool outside
//! the offer is unknown to that caller, exactly like a tool outside the tier.
//! The Tier-1 and Tier-2 sets are unchanged by the role.

use serde::{Deserialize, Serialize};

use super::tier::Tier;

/// Who is calling the tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// The built-in driver's main thread: the only writer of memory and the
    /// only caller of `task_start`.
    Main,
    /// One of the built-in driver's task threads: reads memory, never writes
    /// it, never starts another task.
    Task,
    /// An external MCP client: reads memory, never writes it (user decision,
    /// revision 2).
    #[default]
    Mcp,
    /// The built-in driver's live-traffic observer (§15): a background turn
    /// that reads bounded traffic digests and may write memory. Always Tier
    /// 1, whatever the server runs at; no send, note, recipe or task tool.
    Observer,
    /// The built-in driver's Recast tab namer (§17): a background turn that
    /// answers with one short title. It is offered **no tool at all**.
    Namer,
    /// Tier 3 (autonomous exploration): the **planner** — the run's sole
    /// planning authority. It reads a bounded situation and emits goals,
    /// scope, intents and `prove_goal` judgments. It is offered **no send
    /// tool** at either tier (it decides; the worker acts), and none of the
    /// AP6 memory, task or operator-card tools (roadmap §3.2, §7.8).
    Planner,
    /// Tier 3: the **worker** — a one-shot, confined executor. It claims
    /// exactly one intent, reads, sends (scope-caged, Tier 2), runs the
    /// confined external-tool shell, writes results back, and stops. It is
    /// offered **no planning tool, no memory, no tasks and no card tool**, so
    /// it cannot re-plan (roadmap §3.2, §7.8).
    Worker,
}

impl Role {
    /// The word used in refusals and the activity view (`main`, `task`,
    /// `MCP client`).
    pub const fn label(self) -> &'static str {
        match self {
            Self::Main => "the main thread",
            Self::Task => "a task",
            Self::Mcp => "an MCP client",
            Self::Observer => "the observer",
            Self::Namer => "the namer",
            Self::Planner => "the planner",
            Self::Worker => "a worker",
        }
    }

    /// The background roles (observer, namer): they run without the
    /// operator asking, so they always run at Tier 1 and are offered no
    /// target-touching tool (§2, §15.3, §17.3). The Tier-3 planner/worker are
    /// **not** background: a worker sends (scope-caged) at Tier 2, and both run
    /// only inside an operator-started run.
    pub const fn is_background(self) -> bool {
        matches!(self, Self::Observer | Self::Namer)
    }

    /// The Tier-3 autonomous-exploration roles (planner, worker). They run
    /// inside an operator-started run over their own confined toolsets and the
    /// exploration store, not the AP6 conversational memory (roadmap Phase AT).
    pub const fn is_tier3(self) -> bool {
        matches!(self, Self::Planner | Self::Worker)
    }

    /// The word the activity view and the memory log use (`main`, `task`,
    /// `mcp`, `observer`, `namer`).
    pub const fn word(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Task => "task",
            Self::Mcp => "mcp",
            Self::Observer => "observer",
            Self::Namer => "namer",
            Self::Planner => "planner",
            Self::Worker => "worker",
        }
    }
}

/// `[apprentice] memory` (§14.5): whether project memory exists for the
/// Apprentice, and whether a write needs the operator first. The type's
/// `Default` is `Off` (a facade that says nothing offers no memory); the
/// **config** default is `On` (user decision), set by the config loader.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryMode {
    /// No memory tools, no memory block; files untouched on disk.
    #[default]
    Off,
    /// The main thread writes on its own judgement; the operator reviews
    /// afterwards (the config default, user decision).
    On,
    /// Every write becomes a Memory handoff the operator accepts first.
    Review,
}

impl MemoryMode {
    /// The config spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::On => "on",
            Self::Review => "review",
        }
    }

    /// Parses the config spelling.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "off" => Some(Self::Off),
            "on" => Some(Self::On),
            "review" => Some(Self::Review),
            _ => None,
        }
    }

    /// Whether memory exists at all.
    pub const fn enabled(self) -> bool {
        !matches!(self, Self::Off)
    }
}

/// What one caller is offered: the tier, the role, the memory mode and
/// whether tasks may be started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offer {
    /// The running tier.
    pub tier: Tier,
    /// Who calls.
    pub role: Role,
    /// `[apprentice] memory`.
    pub memory: MemoryMode,
    /// `task_start` exists (the main thread with `max_tasks > 0`).
    pub tasks: bool,
}

impl Offer {
    /// An MCP client at `tier` with memory off: exactly the pre-revision-2
    /// tool set.
    pub const fn mcp(tier: Tier) -> Self {
        Self {
            tier,
            role: Role::Mcp,
            memory: MemoryMode::Off,
            tasks: false,
        }
    }
}

impl From<Tier> for Offer {
    fn from(tier: Tier) -> Self {
        Self::mcp(tier)
    }
}
