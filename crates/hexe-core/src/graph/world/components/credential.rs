//! A project credential reference. **Never a secret**: the keychain holds
//! those.

use crate::graph::node::NodeId;
use crate::graph::pivot::{Pivot, PivotAction, PivotGroup};
use crate::graph::world::component::{CompName, Component};
use crate::graph::world::entity::EntityId;
use crate::graph::world::pivot::{PivotCx, PivotProvider};
use crate::graph::world::systems::Registry;

/// A project credential reference. **Never a secret**: the keychain holds
/// those. `merge` replaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credential {
    /// The project credential id (the entity's key).
    pub key: String,
    /// Display label.
    pub label: String,
    /// Kind (`password`, `hash`, …).
    pub kind: String,
    /// The user name it is for, if it names one.
    pub user: Option<String>,
    /// Its host hints, as written.
    pub hosts: Vec<String>,
    /// Its position in the project's credential list.
    pub order: u32,
}

impl Component for Credential {
    const NAME: &'static str = "credential";
}

/// Registers [`Credential`] and its pivot provider.
pub(super) fn register(r: &mut Registry) {
    r.component::<Credential>().titled("Credential");
    r.pivot_provider(CredentialPivots {
        requires: [CompName::of::<Credential>()],
    });
}

/// The built-in pivots of a credential (moved from the store derivation,
/// EG5): one `→ host <hint>` row per host hint, as written, in order.
struct CredentialPivots {
    requires: [CompName; 1],
}

impl PivotProvider for CredentialPivots {
    fn id(&self) -> &str {
        "builtin.credential"
    }

    fn requires(&self) -> &[CompName] {
        &self.requires
    }

    fn pivots(&self, cx: &PivotCx<'_>, id: EntityId) -> Vec<Pivot> {
        if cx.env.is_none() {
            return Vec::new();
        }
        let Some(cred) = cx.world.get::<Credential>(id) else {
            return Vec::new();
        };
        credential_pivots(&cred.hosts)
    }
}

/// The rows for a credential with these host hints (also the fallback for
/// a credential the world does not hold).
pub(crate) fn credential_pivots(hosts: &[String]) -> Vec<Pivot> {
    hosts
        .iter()
        .map(|h| {
            Pivot::new(
                PivotGroup::Orchestrate,
                format!("→ host {h}"),
                PivotAction::FocusNode(NodeId::Host(h.clone())),
            )
        })
        .collect()
}
