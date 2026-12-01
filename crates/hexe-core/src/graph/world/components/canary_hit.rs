//! Canary sightings on the graph and the **Canary tracking** system
//! (design 5.10).
//!
//! The Canary engine ([`crate::canary`]) records hits by transaction. The
//! world's owner hands each transaction with new hits to the scheduler as
//! a [`CanaryRow`] event (where it went, its request bytes, which canary
//! was seen on which side and where). From that:
//!
//! - the transaction's **endpoint** gets a [`CanaryHit`] (per canary: how
//!   many hits, the latest transaction, the sides seen);
//! - a **parameter** whose value carried the token in the request gets one
//!   too (request side);
//! - a `Reflects` relation runs from every parameter that carried a canary
//!   to every endpoint whose response showed the same canary, once both
//!   are known, whichever came first and whether or not it was the same
//!   transaction ([`reflect`], a change-driven system).
//!
//! A [`CanaryReset`] event clears all of it: the owner sends one when the
//! set of counted hits is no longer a continuation of what it handed over
//! (a canary was removed, switched off or on), and then replays the hits
//! that still count. Counts are deltas, so each hit must be handed over
//! once per build of the world.
//!
//! Nothing here changes the Canary tab: it reads the Canary engine.

use std::collections::{BTreeMap, HashMap};
use std::num::NonZeroU16;
use std::ops::Range;

use crate::assets::Proto;
use crate::graph::feed;
use crate::graph::world::change::ChangeLog;
use crate::graph::world::commands::Commands;
use crate::graph::world::component::Component;
use crate::graph::world::entity::EntityId;
use crate::graph::world::key::{EndpointPath, HostKey, KeyKind, Method, ParamLocation};
use crate::graph::world::relation::{Dir, RelKind};
use crate::graph::world::systems::Registry;
use crate::graph::world::World;

use super::endpoint::Endpoint;
use super::param::Param;

/// Most canaries one entity's [`CanaryHit`] keeps.
pub const MAX_CANARIES: usize = 32;
/// Most endpoints one parameter `Reflects`.
pub const MAX_REFLECTS: usize = 64;
/// Commands between two split marks of a reset.
const RESET_UNIT: usize = 512;

/// One canary's sightings on an entity.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CanaryMark {
    /// The canary's token id.
    pub canary: String,
    /// How many hits were counted here.
    pub hits: u64,
    /// The latest transaction with one.
    pub last_txn: i64,
    /// Seen in a request.
    pub request: bool,
    /// Seen in a response.
    pub response: bool,
}

/// Canary sightings on an endpoint or a parameter. Derived; never saved.
/// `merge` adds per canary (a writer sets the delta, as with `Seen`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CanaryHit {
    /// One entry per canary, sorted by id, at most [`MAX_CANARIES`].
    pub marks: Vec<CanaryMark>,
}

impl CanaryHit {
    /// A single canary's sightings.
    pub fn one(mark: CanaryMark) -> Self {
        Self { marks: vec![mark] }
    }

    /// The entry of `canary`.
    pub fn of(&self, canary: &str) -> Option<&CanaryMark> {
        self.marks.iter().find(|m| m.canary == canary)
    }
}

impl Component for CanaryHit {
    const NAME: &'static str = "canary_hit";

    fn merge(&mut self, newer: Self) {
        for mark in newer.marks {
            match self.marks.iter_mut().find(|m| m.canary == mark.canary) {
                Some(known) => {
                    known.hits = known.hits.saturating_add(mark.hits);
                    known.last_txn = known.last_txn.max(mark.last_txn);
                    known.request |= mark.request;
                    known.response |= mark.response;
                }
                None => self.marks.push(mark),
            }
        }
        // The smallest ids stay, so the same hits give the same component
        // in any order.
        self.marks.sort();
        self.marks.truncate(MAX_CANARIES);
    }
}

/// One hit of a [`CanaryRow`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowHit {
    /// The canary's token id.
    pub canary: String,
    /// True for the response side, false for the request side.
    pub response: bool,
    /// Where in that message the token was found.
    pub range: Range<u32>,
}

/// The event "this transaction has new Canary hits".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanaryRow {
    /// The transaction (history row).
    pub txn: i64,
    /// The host it was sent to.
    pub host: String,
    /// The port it was sent to.
    pub port: u16,
    /// Its request bytes (bounded by the caller).
    pub request: Vec<u8>,
    /// The new hits.
    pub hits: Vec<RowHit>,
}

/// The event "forget every Canary sighting" (see the module doc).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CanaryReset;

/// The event half: one transaction's hits onto its endpoint and the
/// parameters that carried the token.
fn from_hits(_world: &World, row: &CanaryRow, c: &mut Commands) {
    let (Ok(host), Some(number)) = (HostKey::parse(&row.host), NonZeroU16::new(row.port)) else {
        return;
    };
    let Some(place) = feed::row_place(&row.host, row.port, &row.request) else {
        return;
    };
    // The same keys the traffic ingest gives the row, so whichever of the
    // two comes first makes the entity the other one finds.
    let host = c.host(host);
    let port = c.port(host, Proto::Tcp, number);
    let endpoint = c.endpoint(port, place.method, place.path.clone());
    c.set(
        endpoint,
        Endpoint {
            method: place.method,
            path: place.path,
        },
    );
    let mut on_endpoint: BTreeMap<&str, CanaryMark> = BTreeMap::new();
    let mut root = None;
    let mut params: Option<feed::RequestParams> = None;
    for hit in &row.hits {
        let mark = on_endpoint
            .entry(hit.canary.as_str())
            .or_insert_with(|| CanaryMark {
                canary: hit.canary.clone(),
                hits: 0,
                last_txn: row.txn,
                request: false,
                response: false,
            });
        mark.hits += 1;
        mark.request |= !hit.response;
        mark.response |= hit.response;
        if hit.response {
            continue;
        }
        let range = hit.range.start as usize..hit.range.end as usize;
        // Parsed once per row, whatever the number of request-side hits.
        let params = params.get_or_insert_with(|| feed::RequestParams::of(&row.request));
        let Some((location, name)) = params.at(range) else {
            continue;
        };
        let parent = if location == ParamLocation::Cookie {
            // Cookies hang under the port's root endpoint, as in ingest.
            *root.get_or_insert_with(|| {
                let (method, path) = (Method::any(), EndpointPath::root());
                let handle = c.endpoint(port, method, path.clone());
                c.set(handle, Endpoint { method, path });
                handle
            })
        } else {
            endpoint
        };
        let param = c.param(parent, location, name.clone());
        c.set(param, Param { location, name });
        c.set(
            param,
            CanaryHit::one(CanaryMark {
                canary: hit.canary.clone(),
                hits: 1,
                last_txn: row.txn,
                request: true,
                response: false,
            }),
        );
    }
    for mark in on_endpoint.into_values() {
        c.set(endpoint, CanaryHit::one(mark));
    }
}

/// The event half of a reset: every sighting and every `Reflects` goes.
fn clear(world: &World, _: &CanaryReset, c: &mut Commands) {
    let mut unit = c.len();
    for (id, _) in world.iter::<CanaryHit>() {
        c.remove::<CanaryHit>(id);
        for target in world.neighbors(id, &RelKind::Reflects, Dir::Out) {
            c.unrelate(id, RelKind::Reflects, *target);
        }
        if c.len() >= unit + RESET_UNIT {
            c.cut();
            unit = c.len();
        }
    }
}

/// The change-driven half: relates carrying parameters to reflecting
/// endpoints of the same canary.
fn reflect(world: &World, changes: &ChangeLog, c: &mut Commands) {
    let changed: Vec<EntityId> = changes
        .set_of::<CanaryHit>()
        .filter(|id| world.is_alive(*id))
        .collect();
    if changed.is_empty() {
        return;
    }
    // Who carried and who reflected each canary, in one pass.
    let mut carriers: HashMap<&str, Vec<EntityId>> = HashMap::new();
    let mut reflectors: HashMap<&str, Vec<EntityId>> = HashMap::new();
    for (id, hit) in world.iter::<CanaryHit>() {
        let kind = world.kind_of(id);
        for mark in &hit.marks {
            if kind == Some(KeyKind::Param) && mark.request {
                carriers.entry(&mark.canary).or_default().push(id);
            }
            if kind == Some(KeyKind::Endpoint) && mark.response {
                reflectors.entry(&mark.canary).or_default().push(id);
            }
        }
    }
    // Relations queued in this run, per parameter, for the cap.
    let mut queued: HashMap<EntityId, Vec<EntityId>> = HashMap::new();
    let mut relate = |param: EntityId, endpoint: EntityId, c: &mut Commands| {
        let known = world.neighbors(param, &RelKind::Reflects, Dir::Out);
        let new = queued.entry(param).or_default();
        if known.contains(&endpoint)
            || new.contains(&endpoint)
            || known.len() + new.len() >= MAX_REFLECTS
        {
            return;
        }
        new.push(endpoint);
        c.relate(param, RelKind::Reflects, endpoint);
    };
    for id in changed {
        let Some(hit) = world.get::<CanaryHit>(id) else {
            continue;
        };
        let kind = world.kind_of(id);
        for mark in &hit.marks {
            if kind == Some(KeyKind::Param) && mark.request {
                for endpoint in reflectors.get(mark.canary.as_str()).into_iter().flatten() {
                    relate(id, *endpoint, c);
                }
            }
            if kind == Some(KeyKind::Endpoint) && mark.response {
                for param in carriers.get(mark.canary.as_str()).into_iter().flatten() {
                    relate(*param, id, c);
                }
            }
        }
    }
}

/// Registers [`CanaryHit`] and the Canary tracking systems.
pub(super) fn register(r: &mut Registry) {
    r.component::<CanaryHit>().titled("Canary");
    r.on_event(from_hits);
    r.on_event(clear);
    r.system(reflect).after_set::<CanaryHit>();
}

#[cfg(test)]
#[path = "canary_hit_tests.rs"]
mod tests;
