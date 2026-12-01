//! A finding, what it names, and the **finding linking** system (design
//! 5.10): a finding is `FoundOn` every host, port and endpoint it names,
//! whenever that entity comes to exist.
//!
//! The findings sync ([`crate::graph::feed::finding`]) writes the
//! [`Finding`] and its [`FindingTargets`], and relates it to what it names
//! at that moment. This system keeps the relations true afterwards:
//!
//! - an entity a finding names **appears later** (traffic or a scan after
//!   the finding; an entity that was removed and came back; a host that
//!   gained the name the finding uses): the relation is added then, not at
//!   the next findings sync;
//! - a finding's targets **change**: relations to what it no longer names
//!   are removed.
//!
//! Only relations are written: no entity is created here.

use std::collections::{BTreeSet, HashSet};
use std::num::NonZeroU16;

use crate::assets::Proto;
use crate::findings::{FindingId, Severity, Status};
use crate::graph::pivot::{Pivot, PivotAction, PivotGroup};
use crate::graph::world::change::{ChangeLog, GraphChange};
use crate::graph::world::commands::Commands;
use crate::graph::world::component::{CompName, Component};
use crate::graph::world::pivot::{PivotCx, PivotProvider};
use crate::graph::world::entity::EntityId;
use crate::graph::world::key::{EndpointPath, EntityKey, HostKey, KeyKind, Method};
use crate::graph::world::relation::{Dir, RelKind};
use crate::graph::world::systems::Registry;
use crate::graph::world::World;

/// Most targets one finding's [`FindingTargets`] keeps (its assets plus
/// its origin and evidence rows; the store reads at most 8 of the latter).
pub const MAX_FINDING_TARGETS: usize = 64;

/// A finding. `merge` replaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    /// Its id (the entity's key).
    pub id: FindingId,
    /// Its number (`F-12`).
    pub seq: u32,
    /// Its title.
    pub title: String,
    /// Its severity.
    pub severity: Severity,
    /// Its workflow status.
    pub status: Status,
    /// The hosts of its assets, as stored.
    pub hosts: Vec<String>,
}

impl Component for Finding {
    const NAME: &'static str = "finding";
}

/// One thing a finding names: a host, a port of it, or an endpoint on that
/// port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindingTarget {
    /// The host.
    pub host: HostKey,
    /// The (tcp) port, when the finding names one.
    pub port: Option<NonZeroU16>,
    /// The endpoint on that port, when the finding stands on a request.
    pub endpoint: Option<(Method, EndpointPath)>,
}

impl FindingTarget {
    /// The entity this names, if the world has it.
    pub fn resolve(&self, world: &World) -> Option<EntityId> {
        let host = world.lookup(&EntityKey::Host(self.host.clone()))?;
        let Some(number) = self.port else {
            return Some(host);
        };
        let port = world.lookup(&EntityKey::Port {
            host,
            proto: Proto::Tcp,
            number,
        })?;
        match &self.endpoint {
            None => Some(port),
            Some((method, path)) => world.lookup(&EntityKey::Endpoint {
                port,
                method: *method,
                path: path.clone(),
            }),
        }
    }
}

/// Everything a finding names (derived from its assets and rows by the
/// findings sync; rebuilt, never saved). `merge` replaces.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FindingTargets {
    /// The targets, in the sync's order, at most [`MAX_FINDING_TARGETS`].
    pub targets: Vec<FindingTarget>,
    /// True when a target was dropped at the cap: the list is not all the
    /// finding names, so the linking system only adds relations then and
    /// never removes one the findings sync made (QA, EG4 review).
    pub truncated: bool,
}

impl FindingTargets {
    /// Adds a target (dropped past the cap or when already listed).
    pub fn push(&mut self, target: FindingTarget) {
        if self.targets.contains(&target) {
            return;
        }
        if self.targets.len() < MAX_FINDING_TARGETS {
            self.targets.push(target);
        } else {
            self.truncated = true;
        }
    }
}

impl Component for FindingTargets {
    const NAME: &'static str = "finding_targets";
}

/// True for the kinds a finding can be found on.
fn linkable(kind: Option<KeyKind>) -> bool {
    matches!(
        kind,
        Some(KeyKind::Host | KeyKind::Port | KeyKind::Endpoint)
    )
}

/// Makes `finding`'s `FoundOn` relations exactly the targets that resolve.
fn reconcile(world: &World, finding: EntityId, commands: &mut Commands) {
    let Some(targets) = world.get::<FindingTargets>(finding) else {
        return;
    };
    let wanted: Vec<EntityId> = targets
        .targets
        .iter()
        .filter_map(|t| t.resolve(world))
        .collect();
    let current = world.neighbors(finding, &RelKind::FoundOn, Dir::Out);
    for target in &wanted {
        if !current.contains(target) {
            commands.relate(finding, RelKind::FoundOn, *target);
        }
    }
    if targets.truncated {
        // Not the whole list: what it leaves out may still be named.
        return;
    }
    for old in current {
        if !wanted.contains(old) {
            commands.unrelate(finding, RelKind::FoundOn, *old);
        }
    }
}

/// The finding linking system.
fn link(world: &World, changes: &ChangeLog, commands: &mut Commands) {
    // Findings whose own targets changed.
    let mut todo: BTreeSet<EntityId> = changes
        .set_of::<FindingTargets>()
        .filter(|id| world.is_alive(*id))
        .collect();
    // Entities that are new, or newly answer to another key.
    let mut fresh: HashSet<EntityId> = HashSet::new();
    for change in changes.changes() {
        match change {
            GraphChange::EntityAdded(id) | GraphChange::EntityMerged { into: id, .. }
                if linkable(world.kind_of(*id)) =>
            {
                fresh.insert(*id);
            }
            _ => {}
        }
    }
    for id in changes.aliased() {
        if linkable(world.kind_of(*id)) {
            fresh.insert(*id);
            // A host's new name also reaches what sits under it.
            for port in world.neighbors(*id, &RelKind::Contains, Dir::Out) {
                fresh.insert(*port);
                fresh.extend(world.neighbors(*port, &RelKind::Contains, Dir::Out));
            }
        }
    }
    if !fresh.is_empty() {
        // One pass over the findings (their number is small beside the
        // traffic's): which of them name something that just appeared.
        for (finding, targets) in world.iter::<FindingTargets>() {
            if todo.contains(&finding) {
                continue;
            }
            let hit = targets
                .targets
                .iter()
                .any(|t| t.resolve(world).is_some_and(|e| fresh.contains(&e)));
            if hit {
                todo.insert(finding);
            }
        }
    }
    for finding in todo {
        reconcile(world, finding, commands);
    }
}

/// Registers [`Finding`], [`FindingTargets`] and the linking system.
pub(super) fn register(r: &mut Registry) {
    r.component::<Finding>().titled("Finding");
    r.component::<FindingTargets>();
    r.system(link)
        .after_set::<FindingTargets>()
        .on_added()
        .on_merged()
        .on_aliased();
    r.pivot_provider(FindingPivots {
        requires: [CompName::of::<Finding>()],
    });
}

/// The built-in pivots of a finding (moved from the store derivation,
/// EG5): open it, then, when it stands on a request (the caller reads that
/// row: [`crate::graph::world::PivotEnv::finding_row`]), send that request
/// to Recast and show it in Traffic.
struct FindingPivots {
    requires: [CompName; 1],
}

impl PivotProvider for FindingPivots {
    fn id(&self) -> &str {
        "builtin.finding"
    }

    fn requires(&self) -> &[CompName] {
        &self.requires
    }

    fn pivots(&self, cx: &PivotCx<'_>, id: EntityId) -> Vec<Pivot> {
        let Some(env) = cx.env else {
            return Vec::new();
        };
        let Some(finding) = cx.world.get::<Finding>(id) else {
            return Vec::new();
        };
        finding_pivots(finding.id, env.finding_row)
    }
}

/// The rows for finding `id` standing on request `row` (also the fallback
/// for a finding the world does not hold).
pub(crate) fn finding_pivots(id: FindingId, row: Option<crate::history::HistoryId>) -> Vec<Pivot> {
    let mut out = vec![Pivot::new(
        PivotGroup::Evidence,
        "→ open the finding",
        PivotAction::OpenFinding(id),
    )];
    if let Some(req) = row {
        // UA2 (MENU-03): it opens a Recast tab (never sends).
        out.push(Pivot::new(
            PivotGroup::Send,
            "→ Send its request to Recast",
            PivotAction::SendToRecast(req),
        ));
        out.push(Pivot::new(
            PivotGroup::Evidence,
            "→ its request in Traffic",
            PivotAction::ShowInTraffic(req),
        ));
    }
    out
}

#[cfg(test)]
#[path = "finding_tests.rs"]
mod tests;
