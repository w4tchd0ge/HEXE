//! What the world read API answers (EG5): data only, no rendering.
//!
//! Every text value that came from the network or a file (names, header
//! values, tags, notes, source names) is kept **raw and capped** here; the
//! TUI applies its escape model when it draws it.

use std::time::SystemTime;

use crate::findings::Severity;
use crate::history::HistoryId;

use super::super::card::{CardRow, CardValue, Section, SectionKind};
use super::super::edge::{Count, EdgeKind};
use super::super::node::Node;
use super::super::pivot::{HistoryFilter, Pivot};
use super::entity_ref::EntityRef;

/// One addressable thing, labelled for display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityNode {
    /// How to address it again.
    pub entity: EntityRef,
    /// Primary label (`shop.example`, `POST /login`, `id`).
    pub label: String,
    /// A muted detail (`host`, `query · GET /search`).
    pub detail: Option<String>,
}

impl EntityNode {
    /// A node with a label and a detail.
    pub fn new(entity: EntityRef, label: impl Into<String>, detail: Option<String>) -> Self {
        Self {
            entity,
            label: label.into(),
            detail,
        }
    }

    /// The old [`Node`] this stands for, where one exists (the TUI's
    /// existing rows and `PivotAction::FocusNode`).
    pub fn to_node(&self) -> Option<Node> {
        let id = self.entity.to_node()?;
        Some(Node {
            id,
            label: self.label.clone(),
            detail: self.detail.clone(),
        })
    }

    /// From an old node (its ref converted losslessly).
    pub fn from_node(node: Node) -> Self {
        Self {
            entity: EntityRef::from_node(node.id),
            label: node.label,
            detail: node.detail,
        }
    }
}

/// What kind of thing a ref resolved to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ViewKind {
    /// A host entity.
    Host,
    /// A port entity (with what a scan learned of its service).
    Port,
    /// A method endpoint.
    Endpoint,
    /// A path: the method endpoints under one path on one port.
    Path,
    /// A parameter entity (endpoint, location, name).
    Param,
    /// The project-wide name of parameters (every param entity named so).
    ParamName,
    /// A credential reference.
    Credential,
    /// A finding.
    Finding,
    /// A plugin's entity.
    Plugin,
    /// A store-derived node (request, value, cookie, JWT, point, session).
    Virtual,
}

impl ViewKind {
    /// The card's kind word (`host`, `service`, `path`, `endpoint`, …).
    pub fn word(self) -> &'static str {
        match self {
            Self::Host => "host",
            Self::Port => "service",
            Self::Endpoint => "endpoint",
            Self::Path => "path",
            Self::Param => "param",
            Self::ParamName => "param",
            Self::Credential => "credential",
            Self::Finding => "finding",
            Self::Plugin => "entity",
            Self::Virtual => "node",
        }
    }
}

/// Whether the world holds what a ref names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tracked {
    /// One entity (the survivor of any merge).
    Entity,
    /// An aggregate of `n` entities (a path's endpoints, a name's params).
    Set(usize),
    /// Store-derived: the world never holds it.
    Store,
    /// The world does not hold it, with why (spec P1 `Not tracked as a
    /// host · <reason>`); what the store has is still answered.
    NotTracked(String),
}

/// A ref resolved to a labelled view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityView {
    /// The ref asked about.
    pub entity: EntityRef,
    /// The entity's own durable key when it differs from the ref (a name
    /// that joined a scanned host resolves to the host's primary key).
    pub resolved: Option<EntityRef>,
    /// What it is.
    pub kind: ViewKind,
    /// The labelled node (title and detail).
    pub node: EntityNode,
    /// Whether the world holds it.
    pub tracked: Tracked,
    /// The names of the components it carries, sorted (empty when not an
    /// entity).
    pub components: Vec<String>,
    /// The requests "observed in" it: the filter the Traffic list opens
    /// and its bounded count (`N+` past the cap).
    pub observed: Option<(HistoryFilter, Count)>,
    /// True while the world is still reading history or a store is ahead
    /// of it: counts from the world are lower bounds.
    pub building: bool,
}

/// What a neighbour group holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GroupKind {
    /// One of the old edge kinds (same label, same place in the order).
    Edge(EdgeKind),
    /// Param → the endpoints its value came back in (Canary, `Reflects`);
    /// on an endpoint, the params reflected in it.
    Reflects,
    /// A host's or port's method endpoints (spec P2 `endpoint (n)`), a
    /// path's methods.
    Endpoints,
    /// Other param entities with the same name (spec P3).
    SameName,
    /// What a finding was found on (hosts, ports, endpoints, params).
    FoundOn,
}

impl GroupKind {
    /// The group header label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Edge(k) => k.label(),
            Self::Reflects => "reflects in",
            Self::Endpoints => "endpoint",
            Self::SameName => "same name elsewhere",
            Self::FoundOn => "found on",
        }
    }
}

/// A group of neighbours: a bounded sample and the bounded total.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityGroup {
    /// What it holds.
    pub kind: GroupKind,
    /// The sample.
    pub nodes: Vec<EntityNode>,
    /// The bounded total (`>= nodes.len()`).
    pub total: Count,
}

/// An entity with its neighbour groups in a stable order (the old groups
/// of its kind first, in the old order, then the new ones).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityNeighbors {
    /// The standing node.
    pub node: EntityNode,
    /// The groups (an empty group is never included).
    pub groups: Vec<EntityGroup>,
}

/// Per-kind counts for the Graph view's facets (all bounded; `N+` while
/// the world is still building or a cap was hit).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntityFacets {
    /// Host entities.
    pub hosts: Count,
    /// Ports a scan reported (with a service).
    pub services: Count,
    /// Method endpoints (spec P2: a path with three methods counts three).
    pub endpoints: Count,
    /// Param entities.
    pub params: Count,
    /// Requests (the store, bounded as before).
    pub requests: Count,
    /// Findings.
    pub findings: Count,
    /// Credentials.
    pub credentials: Count,
}

/// A focused entity: everything the Graph view shows around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityFocus {
    /// The resolved view.
    pub view: EntityView,
    /// Its neighbour groups.
    pub neighbors: EntityNeighbors,
    /// Its pivots.
    pub pivots: Vec<Pivot>,
    /// Reverse enrichment (a request only).
    pub enrichment: Option<EntityEnrichment>,
    /// Facet counts.
    pub facets: EntityFacets,
    /// The card facts the Graph view shows under its breadcrumb, for a
    /// host, port, endpoint or param (`None` for any other kind, or when
    /// its card could not be read).
    pub facts: Option<FocusFacts>,
}

/// The few card facts a focus carries (spec P1 `joined by …`, P5 tags and
/// note, P3 `+N elsewhere`), read from the focused entity's card so the
/// Graph view needs no second request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FocusFacts {
    /// The card's join, tags and note facts, in card order.
    pub facts: Vec<EntityFact>,
    /// Other endpoints carrying each param's name (`+N elsewhere`), by the
    /// param's ref, in card order.
    pub elsewhere: Vec<(EntityRef, Count)>,
    /// The focused entity takes tags and a note (EG5b,
    /// [`EntityCard::editable`]).
    pub editable: bool,
    /// Why an edit would be refused now ([`EntityCard::edit_block`]).
    pub edit_block: Option<super::edit::EditBlock>,
}

impl FocusFacts {
    /// The facts of `card` a focus carries.
    pub fn of(card: &EntityCard) -> Self {
        let facts = card
            .facts()
            .filter(|f| {
                matches!(
                    f,
                    EntityFact::Joined { .. } | EntityFact::Tags(_) | EntityFact::Note { .. }
                )
            })
            .cloned()
            .collect();
        let elsewhere = card
            .sections
            .iter()
            .flat_map(|s| s.rows.iter())
            .filter_map(|row| match row {
                EntityRow::Param(p) => p.entity.clone().map(|e| (e, p.elsewhere)),
                _ => None,
            })
            .collect();
        Self {
            facts,
            elsewhere,
            editable: card.editable(),
            edit_block: card.edit_block,
        }
    }
}

// ---- enrichment ----------------------------------------------------------

/// The flavour of a reverse-enrichment line the old graph had (drives its
/// icon and colour in the UI).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnnotationKind {
    /// Another open port on this host (from the asset tables).
    OpenPort,
    /// This param also appears in other captured requests.
    ParamCrossRef,
    /// A cookie whose value decodes as a JWT.
    JwtCookie,
    /// This request is a resend/mutation of another (lineage).
    Lineage,
}

/// The flavour of an enrichment line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityAnnotationKind {
    /// One of the old kinds (lineage, open port, JWT cookie, and the old
    /// param cross-reference while the world does not hold the param yet).
    Old(AnnotationKind),
    /// Spec P3: a param of this request's endpoint, how often it was seen
    /// here and on how many other endpoints its name is.
    ParamHere,
    /// Spec P4: a canary came back in this request's endpoint.
    Canary,
}

/// One enrichment line: the text, its kind, and what it points at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityAnnotation {
    /// The flavour.
    pub kind: EntityAnnotationKind,
    /// The note shown (`id seen 41 times here · same name on 6 other
    /// endpoints`).
    pub text: String,
    /// What it is about, for pivoting.
    pub target: EntityRef,
}

/// The enrichment lines of a request, in the old order (lineage, ports,
/// JWT cookies, params) with the canary clause last.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EntityEnrichment {
    /// The lines.
    pub lines: Vec<EntityAnnotation>,
    /// True while the world is still building (a param clause may then be
    /// the old whole-project one).
    pub building: bool,
}

// ---- selection -------------------------------------------------------------

/// What a request-editor selection stands on (spec P3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionRef {
    /// The ref (a param entity, a cookie entity, or the old node).
    pub entity: EntityRef,
    /// `id · GET /user` or `id · any endpoint` (the menu title).
    pub title: String,
    /// True when it is the param of this request's endpoint, false for the
    /// whole-project fallback.
    pub this_endpoint: bool,
}

// ---- card ----------------------------------------------------------------

/// Where a fact's scope reading comes from (spec P4 `Scope`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeState {
    /// In scope.
    In,
    /// Excluded: tools never run.
    Excluded,
    /// Neither (tools ask first).
    Neither,
}

/// One name of a host, for `Facts › Names` (spec P1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameFact {
    /// The name (raw, capped).
    pub name: String,
    /// Its source word (`user`, `scan`, `certificate`, `ptr`, `traffic`).
    pub source: String,
    /// True for `ptr` and `certificate`: the target side's claim.
    pub claimed: bool,
    /// Passed the strict syntax check.
    pub validated: bool,
    /// Requests were sent to this name.
    pub seen_in_traffic: bool,
}

/// One technology item (spec P4 `Tech`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TechFact {
    /// Product name (raw, capped as stored).
    pub name: String,
    /// Version, if any.
    pub version: Option<String>,
    /// Where it was read: `scan`, `Server header`, `X-Powered-By header`.
    pub read_from: &'static str,
    /// Read from a response header: the server says so.
    pub claimed: bool,
}

/// One canary's sightings on an entity (spec P4 `Canary`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanaryFact {
    /// The canary id (`cnry_…`). Its label lives in the Canary tab.
    pub canary: String,
    /// Hits counted here.
    pub hits: u64,
    /// The latest transaction with one.
    pub last: HistoryId,
    /// Seen in a request.
    pub request: bool,
    /// Seen in a response.
    pub response: bool,
}

/// A fact row of the world (new in EG5; old facts stay [`CardRow::Fact`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntityFact {
    /// Addresses of a host.
    Address(Vec<String>),
    /// Names of a host, one per name (spec P1).
    Names(Vec<NameFact>),
    /// Which name joined a scanned host and traffic, and where that name
    /// came from (spec P1): shown when the host came from two or more
    /// kinds of source.
    Joined {
        /// The joining name.
        name: String,
        /// Its source word.
        source: String,
        /// `ptr` or `certificate`.
        claimed: bool,
        /// The kinds of source joined (`scan`, `traffic`).
        kinds: Vec<String>,
    },
    /// The tools that reported it, each once, in first-reported order
    /// (`Provenance`).
    Sources(Vec<String>),
    /// First and last seen, and how many sightings (`Seen`).
    Seen {
        /// First.
        first: SystemTime,
        /// Last.
        last: SystemTime,
        /// Sightings counted.
        count: u64,
    },
    /// The scope reading: the state (the world's marker) and the deciding
    /// rule's host pattern when one decides it.
    Scope {
        /// In, excluded or neither.
        state: ScopeState,
        /// The rule text (`*.acme.test`), raw.
        rule: Option<String>,
        /// False when no include rule is enabled (spec: then no row).
        rules_enabled: bool,
    },
    /// Technologies (spec P4), at most 8, an item equal to the service's
    /// product left out.
    Tech(Vec<TechFact>),
    /// A host or service: how many of its endpoints reflect a canary.
    CanaryEndpoints(usize),
    /// User tags (spec P5), as stored; `valid` false for one that breaks
    /// the grammar (shown escaped, removable only).
    Tags(Vec<(String, bool)>),
    /// The user's note (spec P5): the text cut to [`NOTE_PREVIEW`] bytes
    /// and its full length.
    Note {
        /// The start of the note.
        text: String,
        /// Its full length in bytes.
        bytes: usize,
    },
    /// The world does not track the entity (spec P1 states).
    NotTracked(String),
    /// Past a cap: more children than the world tracks one by one.
    Truncated,
}

/// Most bytes of a note a card carries.
pub const NOTE_PREVIEW: usize = 1024;

/// A method of a path (spec P2 `Methods`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MethodRow {
    /// The method endpoint.
    pub entity: EntityRef,
    /// `GET`.
    pub method: String,
    /// Requests seen (`Seen`), `None` when nobody requested it.
    pub requests: Option<u64>,
    /// The status of its own newest request (QA-EG5-12: not only one the
    /// card's newest sample lists), `None` when unknown.
    pub status: Option<u16>,
    /// Found by a tool and never requested: `(tool, status)`.
    pub unseen: Option<(String, Option<u16>)>,
    /// The worst severity of the findings on it.
    pub worst: Option<Severity>,
}

/// A param of an endpoint (spec P3 `Params`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamRow {
    /// The param entity (`None`: seen in the shown requests only).
    pub entity: Option<EntityRef>,
    /// `query`, `form`, `json`, `multipart`, `xml`, `cookie`.
    pub location: String,
    /// The name (raw, capped).
    pub name: String,
    /// Values seen in the shown requests (masked as the old card's).
    pub values: Vec<CardValue>,
    /// Distinct values (bounded).
    pub distinct: Count,
    /// Other param entities with the same name (`+N elsewhere`).
    pub elsewhere: Count,
}

/// Another endpoint carrying the same param name (spec P3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElsewhereRow {
    /// The other param entity.
    pub entity: EntityRef,
    /// `METHOD /path`.
    pub endpoint: String,
    /// Its location.
    pub location: String,
    /// Requests that carried it (`Seen`).
    pub requests: u64,
}

/// A cookie of a port (spec P3 service card `Cookies`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CookieRow {
    /// The cookie param entity.
    pub entity: EntityRef,
    /// Its name (raw, capped).
    pub name: String,
    /// Requests that carried it (`Seen`).
    pub requests: u64,
    /// What HEXE's browser captured of it (BX6), if it did.
    pub browser: Option<BrowserCookieFact>,
}

/// A cookie as HEXE's browser captured it (BX6, `hexglass.md` §9.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserCookieFact {
    /// `HttpOnly`.
    pub http_only: bool,
    /// `Secure`.
    pub secure: bool,
    /// The value's size in bytes.
    pub size: u64,
    /// The first 8 hex digits of its SHA-256.
    pub digest: String,
    /// The value, masked, when values were captured.
    pub value: Option<crate::graph::card::CardValue>,
}

/// One `localStorage` / `sessionStorage` key of a port (BX6 `Client
/// storage`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageRow {
    /// `local` or `session`.
    pub area: &'static str,
    /// The key (raw, capped).
    pub key: String,
    /// The value's size in bytes.
    pub size: u64,
    /// The value looks like a JWT.
    pub jwt: bool,
    /// The first 8 hex digits of its SHA-256.
    pub digest: String,
    /// The value, masked, when values were captured.
    pub value: Option<crate::graph::card::CardValue>,
}

/// One row of an entity card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntityRow {
    /// An old card row (rendered by the existing card code).
    Base(CardRow),
    /// A world fact (not selectable).
    Fact(EntityFact),
    /// A method of a path.
    Method(MethodRow),
    /// A param of an endpoint.
    Param(ParamRow),
    /// The same name on another endpoint.
    Elsewhere(ElsewhereRow),
    /// A canary seen here (selectable: opens it in the Canary tab).
    Canary(CanaryFact),
    /// A cookie of a port.
    Cookie(CookieRow),
    /// A client-storage key of a port (BX6).
    Storage(StorageRow),
    /// A neighbour entity to drill into.
    Node(EntityNode),
}

impl EntityRow {
    /// True when the row can take the selection.
    pub fn selectable(&self) -> bool {
        match self {
            Self::Base(row) => row.selectable(),
            Self::Fact(_) => false,
            _ => true,
        }
    }
}

/// What a section is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntitySectionKind {
    /// An old section kind (same title).
    Base(SectionKind),
    /// A path's methods (spec P2), first on a path card.
    Methods,
    /// Canary sightings (spec P4).
    Canary,
    /// A param's values (spec P3).
    Values,
    /// Other endpoints with the same param name (spec P3).
    SameNameElsewhere,
    /// A port's cookies (spec P3).
    PortCookies,
    /// A port's client-side storage (BX6).
    ClientStorage,
}

impl EntitySectionKind {
    /// The section rule's title.
    pub fn title(self) -> &'static str {
        match self {
            Self::Base(k) => k.title(),
            Self::Methods => "Methods",
            Self::Canary => "Canary",
            Self::Values => "Values",
            Self::SameNameElsewhere => "Same name elsewhere",
            Self::PortCookies => "Cookies",
            Self::ClientStorage => "Client storage",
        }
    }
}

/// One titled part of an entity card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntitySection {
    /// What it is.
    pub kind: EntitySectionKind,
    /// The bounded total (`None` for Facts and Next).
    pub total: Option<Count>,
    /// The rows.
    pub rows: Vec<EntityRow>,
    /// What `+N more` opens.
    pub more: Option<super::super::pivot::PivotAction>,
}

impl EntitySection {
    /// A section of `kind` with `rows` and `total`.
    pub fn new(kind: EntitySectionKind, rows: Vec<EntityRow>, total: Option<Count>) -> Self {
        Self {
            kind,
            total,
            rows,
            more: None,
        }
    }

    /// An old section, its rows wrapped.
    pub fn from_base(s: Section) -> Self {
        Self {
            kind: EntitySectionKind::Base(s.kind),
            total: s.total,
            rows: s.rows.into_iter().map(EntityRow::Base).collect(),
            more: s.more,
        }
    }
}

/// One entity's card: the old card's sections for its kind (rows wrapped
/// in [`EntityRow::Base`]) with the world's facts and the new sections of
/// the spec placed where it puts them. An empty section is never included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityCard {
    /// The ref asked about.
    pub entity: EntityRef,
    /// The title (`shop.example`, `POST /api/v1/cart`, `q`).
    pub title: String,
    /// What it is.
    pub kind: ViewKind,
    /// `shop.example:443` for an endpoint or param, else `None`.
    pub place: Option<String>,
    /// The sections in display order.
    pub sections: Vec<EntitySection>,
    /// True while the world is still building: counts are lower bounds.
    pub building: bool,
    /// Why an edit of its tags or note would be refused now (EG5b review:
    /// a menu draws its `Edit` rows disabled with this reason).
    pub edit_block: Option<super::edit::EditBlock>,
}

impl EntityCard {
    /// The section of `kind`, if any.
    pub fn section(&self, kind: EntitySectionKind) -> Option<&EntitySection> {
        self.sections.iter().find(|s| s.kind == kind)
    }

    /// True when the card's entity takes tags and a note (EG5b, spec P5b):
    /// a host, service, endpoint or param the world tracks.
    pub fn editable(&self) -> bool {
        super::edit::editable_kind(self.kind)
            // An unseen endpoint (found by a tool, never requested) is an
            // entity; a host or service the world does not hold is not.
            && !self
                .facts()
                .any(|f| matches!(f, EntityFact::NotTracked(w) if !w.starts_with("unseen")))
            && super::edit::ref_may_edit(&self.entity)
    }

    /// The world facts of the card (`Facts` section, [`EntityRow::Fact`]).
    pub fn facts(&self) -> impl Iterator<Item = &EntityFact> {
        self.sections
            .iter()
            .filter(|s| s.kind == EntitySectionKind::Base(SectionKind::Facts))
            .flat_map(|s| s.rows.iter())
            .filter_map(|r| match r {
                EntityRow::Fact(f) => Some(f),
                _ => None,
            })
    }
}
