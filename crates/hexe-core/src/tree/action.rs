//! What a node offers (`docs/arch/semantic-tree.md` §7, §12).

use std::borrow::Cow;
use std::fmt;

use serde::{Deserialize, Serialize};

use super::text::TreeText;

/// A keymap action id: `recast.cast`, `nav.confirm`, `graph.pivot`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ActionName(pub Cow<'static, str>);

impl ActionName {
    /// A name written in code.
    pub const fn new(name: &'static str) -> Self {
        Self(Cow::Borrowed(name))
    }

    /// The id text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ActionName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A keymap context a node adds to the chain (`recast`, `editor`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ContextName(pub Cow<'static, str>);

impl ContextName {
    /// A context named in code.
    pub const fn new(name: &'static str) -> Self {
        Self(Cow::Borrowed(name))
    }

    /// The context text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// How an action weighs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    /// What Enter / a click does.
    Primary,
    /// Any other action.
    Secondary,
    /// Loses data or state; confirmed.
    Destructive,
    /// Moves focus or view.
    Navigation,
}

impl ActionKind {
    /// The snapshot word.
    pub const fn word(self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::Secondary => "secondary",
            Self::Destructive => "destructive",
            Self::Navigation => "navigation",
        }
    }
}

/// Whether an agent may see or run an action (§12): `Never` unless a
/// reviewed table says otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentExposure {
    /// Not offered to agents.
    #[default]
    Never,
    /// Read-only: focus, scroll, expand, open a view.
    Read,
    /// Listed one by one in a reviewed table.
    Act,
}

impl AgentExposure {
    /// The snapshot word.
    pub const fn word(self) -> &'static str {
        match self {
            Self::Never => "never",
            Self::Read => "read",
            Self::Act => "act",
        }
    }
}

/// One action a node offers.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct NodeAction {
    /// The keymap id.
    pub name: ActionName,
    /// Its label (`Origin::Hexe` for built-ins).
    pub label: TreeText,
    /// How it weighs.
    pub kind: ActionKind,
    /// Agent exposure; `Never` by default.
    #[serde(default)]
    pub agent: AgentExposure,
}

impl NodeAction {
    /// A built-in action, hidden from agents.
    pub fn new(name: &'static str, label: &'static str, kind: ActionKind) -> Self {
        Self {
            name: ActionName::new(name),
            label: TreeText::hexe(label),
            kind,
            agent: AgentExposure::Never,
        }
    }

    /// The same action with agent exposure `agent`.
    pub fn agent(mut self, agent: AgentExposure) -> Self {
        self.agent = agent;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_default_to_never() {
        let a = NodeAction::new("recast.cast", "Cast", ActionKind::Primary);
        assert_eq!(a.agent, AgentExposure::Never);
        let json = r#"{"name":"nav.next","label":{"text":"Next"},"kind":"navigation"}"#;
        let read: Option<NodeAction> = serde_json::from_str(json).ok();
        assert_eq!(
            read.map(|a| (a.agent, a.label.is_untrusted())),
            Some((AgentExposure::Never, false))
        );
    }
}
