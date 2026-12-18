//! Entity graph & pivot (§4, the north star): **the world is the graph**
//! (EG5, design `docs/arch/entity-graph-ecs.md` §10 Phase 5). The engine
//! keeps one in-memory [`world::World`] per project ([`SharedWorld`]): hosts,
//! ports, endpoints, params, credentials, findings and plugins' entities,
//! built from the one converged engagement store by the pure functions in
//! [`feed`], kept current by events and the insert observer in [`observe`],
//! with saved tags, notes and plugin data in [`overlay`]. The store rows stay
//! the truth; the world is derived from them and rebuilt when they go.
//!
//! **Reading it.** [`view::WorldGraph`] is the one read API every screen and
//! the Apprentice use: addressing by [`view::EntityRef`] (a durable entity
//! key, or an old [`NodeId`] for what the world never holds), roots, facets,
//! neighbours, pivots through the world's pivot providers (built-ins and
//! plugins'), cards, reverse enrichment, the selection resolver and the
//! Apprentice digest. Every read of the world is a short synchronous section
//! that copies out what it needs; store queries happen after it.
//!
//! **The store half.** What the world never holds is a *virtual node*,
//! answered by querying the store at read time, bounded by [`Caps`]
//! (`Count::AtLeast` past a cap), over the F5 indexes: requests and their
//! lineage (`parent_id`/`origin_ref`/`session_id`), sessions, param values,
//! cookies by name, JWTs, insertion points, a path and a project-wide param
//! name as aggregates. It lives here, private to the module, and only the
//! world read API calls it:
//!
//! - `derive` — the store queries (`Graph`, crate-private): a virtual node's
//!   neighbours and pivots, and a host, service, credential or finding the
//!   world does not hold yet (while it builds, or a spelling it never saw).
//! - `card` — the store-backed card sections (asset facts, imports, tool
//!   results, jobs, requests, cookies, param values) the world's cards
//!   compose with their own rows; [`Card`] and its rows are the base model.
//! - `select` — [`node_for_selection`]: a request-editor selection as a
//!   param, cookie or value node.
//! - [`Node`]/[`NodeId`]/[`NodeKind`], [`Edge`]/[`EdgeKind`]/[`Neighbors`],
//!   [`Pivot`]/[`PivotAction`]: the shared vocabulary of nodes, typed edges
//!   and "stand on any node, one keypress → every sensible next action".
//!
//! Engine-side only (rule 1): the TUI turns [`PivotAction`]s into navigation.

mod card;
mod derive;
mod edge;
pub mod feed;
mod mask;
mod node;
pub mod observe;
pub mod overlay;
mod pivot;
mod select;
mod shared;
pub mod view;
pub mod world;

#[cfg(test)]
mod card_tests;
#[cfg(test)]
mod tests;

pub use card::{
    cert_names_section, cut as card_cut, Card, CardKey, CardRow, CardValue, Change, FactKind,
    FactValue, Section, SectionKind, CARD_CERT_NAMES, COOKIE_SAMPLE, MAX_DISTINCT, MAX_TEXT,
    OUT_OF_SCOPE_NOTE, PARAM_VALUES, TLS_ISSUE_LABEL, TOOL_CHECKING, VALUE_CHARS,
};
pub use derive::{Caps, CredRef, GraphError, GraphResult, Orchestration};
pub use edge::{Count, Edge, EdgeGroup, EdgeKind, Neighbors};
pub use mask::{ComponentMask, MAX_MASK_COMPONENTS, MAX_MASK_RELATIONS};
pub use node::{Node, NodeId, NodeKind};
pub use pivot::{HistoryFilter, OrchestrateTarget, Pivot, PivotAction, PivotGroup};
pub use select::node_for_selection;
pub use shared::{
    Coverage, HistoryCover, KeptRows, KeptWhy, OverlayCover, OverlayLoad, SharedWorld,
};
pub use view::AnnotationKind;
