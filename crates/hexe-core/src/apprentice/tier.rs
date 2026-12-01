//! The Apprentice **trust tier** (§11.4): which MCP tools are exposed.
//!
//! Tier 1 is the default and ships first — a read-only analyst that touches the
//! target zero times. Tier 2 adds the two send tools (`send_request`,
//! `run_check`); exposing them is a **deliberate operator choice** (a separate
//! start action), never the default. The tier is an in-code gate: the protocol
//! layer will not even list — let alone dispatch — a tool outside the running
//! tier.

/// The trust tier the MCP server runs at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tier {
    /// Read-only analyst: the five analysis tools, no target-touching tool.
    #[default]
    ReadOnly,
    /// Scope-caged send: Tier-1 tools **plus** `send_request` and `run_check`,
    /// every send gated by the deterministic in-code [`ScopeCage`](super::ScopeCage)
    /// and mutations held for operator confirmation.
    Send,
}

impl Tier {
    /// A short label for the drawer header.
    pub const fn label(self) -> &'static str {
        match self {
            Self::ReadOnly => "Tier 1 read-only",
            Self::Send => "Tier 2 scope-caged send",
        }
    }

    /// The stable lowercase tag.
    pub const fn tag(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::Send => "send",
        }
    }

    /// True when the send tools (`send_request` / `run_check`) are exposed.
    pub const fn allows_send(self) -> bool {
        matches!(self, Self::Send)
    }
}
