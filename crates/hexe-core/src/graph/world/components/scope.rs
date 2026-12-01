//! Scope markers and the **scope marking** system (design 5.10).
//!
//! [`InScope`] and [`Excluded`] mark **host** and **endpoint** entities
//! (a port inherits nothing). They are display and filter data only:
//! nothing that sends, scans or runs a tool reads them; those paths ask
//! the [`Scope`] itself.
//!
//! - A host is read through [`Scope::host_status`], once per key it
//!   answers to (each address, each name).
//! - An endpoint is read through [`Scope::url_status`] for
//!   `scheme://host[:port]/path`, again for every key of its host. The
//!   scheme is not part of any key, so it comes from what is known of the
//!   port: `https` when a scan saw a TLS tunnel or the port is 443, `http`
//!   on port 80, otherwise both are tried. When both are tried the more
//!   restrictive answer is the reading: excluded if either scheme is,
//!   in scope only if both are (an endpoint is never marked in scope when
//!   the request really sent could be out of scope).
//! - Where the readings of several keys (a host's names and addresses)
//!   disagree: **excluded** if any reading is excluded, else **in scope**
//!   if any reading is in scope, else unmarked.
//!
//! The system runs when a host or endpoint appears, changes, gains a key
//! or absorbs another entity, and (as an event system, on
//! [`ScopeRulesChanged`]) over every host and endpoint when the rules were
//! edited; that pass marks its buffer for splitting ([`Commands::cut`]) so
//! no write section is long.

use std::collections::BTreeSet;

use crate::assets::Proto;
use crate::graph::world::change::{ChangeLog, GraphChange};
use crate::graph::world::commands::Commands;
use crate::graph::world::component::Component;
use crate::graph::world::entity::EntityId;
use crate::graph::world::key::{Key, KeyKind};
use crate::graph::world::relation::{Dir, RelKind};
use crate::graph::world::systems::{Registry, Res};
use crate::graph::world::World;
use crate::net::Scheme;
use crate::scope::{Scope, ScopeStatus, SharedScope, UrlParts};

use super::endpoint::Endpoint;
use super::host::Host;
use super::service::Service;

/// Commands between two split marks of a full re-mark.
const REMARK_UNIT: usize = 512;

/// Marker: the entity is in the project scope. Set by the scope system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct InScope;

impl Component for InScope {
    const NAME: &'static str = "in_scope";
}

/// Marker: an exclude rule covers the entity. Set by the scope system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Excluded;

impl Component for Excluded {
    const NAME: &'static str = "excluded";
}

/// The event that the scope rules were edited: every host and endpoint is
/// marked again ([`crate::graph::world::systems::Scheduler::event`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ScopeRulesChanged;

/// What an entity should carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    In,
    Excluded,
    Neither,
}

/// Folds the readings of one entity (see the module doc).
fn fold(readings: impl Iterator<Item = ScopeStatus>) -> Mark {
    let mut mark = Mark::Neither;
    for status in readings {
        match status {
            ScopeStatus::Excluded => return Mark::Excluded,
            ScopeStatus::InScope => mark = Mark::In,
            ScopeStatus::OutOfScope => {}
        }
    }
    mark
}

/// Every spelling `host` answers to: its addresses and names.
fn host_names(world: &World, host: EntityId) -> Vec<String> {
    world
        .keys_of(host)
        .iter()
        .filter_map(|key| match key {
            Key::Host(host) => Some(match (host.ip(), host.dns_name()) {
                (Some(ip), _) => ip.to_string(),
                (None, Some(name)) => name.to_owned(),
                (None, None) => return None,
            }),
            _ => None,
        })
        .collect()
}

fn host_mark(world: &World, scope: &Scope, host: EntityId) -> Mark {
    fold(
        host_names(world, host)
            .iter()
            .map(|name| scope.host_status(name)),
    )
}

/// The schemes an endpoint on `port` may be reached with.
fn schemes(world: &World, port: EntityId, number: u16) -> &'static [Scheme] {
    let tls = world
        .get::<Service>(port)
        .and_then(|s| s.tunnel.as_deref())
        .is_some_and(|t| t.eq_ignore_ascii_case("ssl"));
    match (tls, number) {
        (true, _) | (false, 443) => &[Scheme::Https],
        (false, 80) => &[Scheme::Http],
        (false, _) => &[Scheme::Http, Scheme::Https],
    }
}

/// One reading out of the readings of each scheme the endpoint may be
/// reached with: the real request uses one of them, and which is not
/// known, so the answer is the **more restrictive** one. Excluded if any
/// scheme is excluded; in scope only if every scheme is in scope (never
/// `InScope` where the real request could be out of scope); else out.
fn unsure_scheme(readings: impl Iterator<Item = ScopeStatus>) -> ScopeStatus {
    let mut all_in = true;
    let mut any = false;
    for status in readings {
        any = true;
        match status {
            ScopeStatus::Excluded => return ScopeStatus::Excluded,
            ScopeStatus::InScope => {}
            ScopeStatus::OutOfScope => all_in = false,
        }
    }
    if any && all_in {
        ScopeStatus::InScope
    } else {
        ScopeStatus::OutOfScope
    }
}

fn endpoint_mark(world: &World, scope: &Scope, endpoint: EntityId) -> Mark {
    let mut readings = Vec::new();
    for key in world.keys_of(endpoint) {
        let Key::Endpoint { port, path, .. } = key else {
            continue;
        };
        for port_key in world.keys_of(*port) {
            let Key::Port {
                host,
                proto: Proto::Tcp,
                number,
            } = port_key
            else {
                continue;
            };
            let number = number.get();
            for name in host_names(world, *host) {
                let per_scheme = schemes(world, *port, number).iter().map(|scheme| {
                    let url = UrlParts::new(*scheme, &name, number, path.as_str());
                    scope.url_status(&url)
                });
                readings.push(unsure_scheme(per_scheme));
            }
        }
    }
    fold(readings.into_iter())
}

/// Queues what makes `id` carry exactly `mark` (nothing when it does).
fn put(world: &World, id: EntityId, mark: Mark, commands: &mut Commands) {
    let (is_in, is_out) = (world.has::<InScope>(id), world.has::<Excluded>(id));
    let (want_in, want_out) = (mark == Mark::In, mark == Mark::Excluded);
    if want_in && !is_in {
        commands.set(id, InScope);
    }
    if !want_in && is_in {
        commands.remove::<InScope>(id);
    }
    if want_out && !is_out {
        commands.set(id, Excluded);
    }
    if !want_out && is_out {
        commands.remove::<Excluded>(id);
    }
}

/// The endpoint entities under `port`.
fn endpoints_of(world: &World, port: EntityId) -> impl Iterator<Item = EntityId> + '_ {
    world
        .neighbors(port, &RelKind::Contains, Dir::Out)
        .iter()
        .copied()
        .filter(|id| world.kind_of(*id) == Some(KeyKind::Endpoint))
}

/// The entities one change log asks to be marked again.
#[derive(Default)]
struct Todo {
    hosts: BTreeSet<EntityId>,
    endpoints: BTreeSet<EntityId>,
}

impl Todo {
    /// `id` changed in a way that can move its own or its endpoints' mark.
    fn touch(&mut self, world: &World, id: EntityId) {
        match world.kind_of(id) {
            Some(KeyKind::Host) => {
                // Its names decide for everything under it.
                self.hosts.insert(id);
                for port in world.neighbors(id, &RelKind::Contains, Dir::Out) {
                    self.endpoints.extend(endpoints_of(world, *port));
                }
            }
            Some(KeyKind::Port) => self.endpoints.extend(endpoints_of(world, id)),
            Some(KeyKind::Endpoint) => {
                self.endpoints.insert(id);
            }
            _ => {}
        }
    }
}

/// The change-driven half: marks what the log touched.
fn mark_changed(scope: &Res<SharedScope>, world: &World, changes: &ChangeLog, c: &mut Commands) {
    let Some(scope) = scope.get().map(|shared| shared.get()) else {
        return;
    };
    let mut todo = Todo::default();
    for change in changes.changes() {
        match change {
            GraphChange::EntityAdded(id) | GraphChange::EntityMerged { into: id, .. } => {
                todo.touch(world, *id);
            }
            GraphChange::ComponentSet { entity, component } => {
                let name = component.as_str();
                if name == Host::NAME || name == Endpoint::NAME || name == Service::NAME {
                    todo.touch(world, *entity);
                }
            }
            _ => {}
        }
    }
    for id in changes.aliased() {
        todo.touch(world, *id);
    }
    for host in todo.hosts {
        put(world, host, host_mark(world, &scope, host), c);
    }
    for endpoint in todo.endpoints {
        put(world, endpoint, endpoint_mark(world, &scope, endpoint), c);
    }
}

/// The rule-change half: marks every host and endpoint again.
fn mark_all(scope: &Res<SharedScope>, world: &World, c: &mut Commands) {
    let Some(scope) = scope.get().map(|shared| shared.get()) else {
        return;
    };
    let mut unit = c.len();
    for id in world.entities() {
        match world.kind_of(id) {
            Some(KeyKind::Host) => put(world, id, host_mark(world, &scope, id), c),
            Some(KeyKind::Endpoint) => put(world, id, endpoint_mark(world, &scope, id), c),
            _ => continue,
        }
        if c.len() >= unit + REMARK_UNIT {
            c.cut();
            unit = c.len();
        }
    }
}

/// Registers [`InScope`], [`Excluded`] and the scope marking system. The
/// system reads the [`SharedScope`] resource; without one it does nothing.
pub(super) fn register(r: &mut Registry) {
    r.component::<InScope>().titled("In scope");
    r.component::<Excluded>().titled("Excluded from scope");
    let scope = r.resource::<SharedScope>();
    let rules = scope.clone();
    r.system_named("scope.mark", move |world, changes, commands| {
        mark_changed(&scope, world, changes, commands);
    })
    .after_set::<Host>()
    .after_set::<Endpoint>()
    .after_set::<Service>()
    .on_added()
    .on_merged()
    .on_aliased();
    r.on_event(move |world, _: &ScopeRulesChanged, commands| {
        mark_all(&rules, world, commands);
    });
}

#[cfg(test)]
#[path = "scope_tests.rs"]
mod tests;
