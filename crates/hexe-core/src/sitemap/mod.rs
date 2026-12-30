//! Site map (G1): the history as a tree of origins, path segments and
//! the requests under them.
//!
//! # Shape
//!
//! Roots are origins (`scheme://host[:port]`, host lower-cased, default
//! ports omitted from the label), sorted by host, port, then scheme.
//! Below an origin, every `/`-separated segment of a request path is a
//! node, children sorted by label in natural order (`/p2` before `/p10`,
//! the same order the URL table uses, QA-215). A row counts at the node
//! of its full path (its *own* rows) and in the aggregates of every node
//! above it. Query strings never make nodes: their parameter names are
//! collected on the path's node ([`NodeStats::params`]). Every `/` starts
//! a segment, so a directory index `/a/` is the empty-labelled child of
//! `/a` (the UI shows it as `/`), and `/a//b` passes through an empty
//! segment; only the bare `/` counts at the origin itself. A path that does not
//! start with `/` (`OPTIONS *`) is one *bare* node directly under its
//! origin. Labels are the stored bytes (lossy UTF-8, never decoded); the
//! UI escapes them for display.
//!
//! A node's [`SiteMap::path`] is the prefix [`HistoryQuery::path_prefix`]
//! takes, so the requests under a node are one history query away.
//!
//! # Building and updating
//!
//! [`SiteMap::insert`] adds one [`HistorySummary`] in O(depth · log
//! fan-out), ignoring rows at or below the last id it saw (so a rebuild
//! and the live feed can overlap). [`SiteMap::apply`] takes a
//! [`HistoryEvent`]: `Added` inserts; deletes and clears need a rebuild,
//! which [`build`] does from the store, a page at a time, inserting on
//! the blocking pool so 100k rows never stall the runtime.
//!
//! # Scope
//!
//! Every node carries a [`ScopeMark`] for its own path under a
//! [`ScopeView`] (the scope plus the app's "empty scope means everything"
//! rule), and `Partial` when only something below it is in scope. Inserts
//! mark new nodes with the view they are given; [`SiteMap::rescope`]
//! recomputes every mark after the rules change.
//!
//! # Bounds
//!
//! At most [`SiteMap::cap`] nodes (default [`MAX_NODES`]), labels of at
//! most [`MAX_LABEL_BYTES`] (all labels together at most
//! [`MAX_LABEL_TOTAL`]), [`MAX_DEPTH`] segments and [`MAX_PARAMS`]
//! parameter names per node. Past a bound the row is still counted, at
//! the deepest node that exists. The two kinds of bound are reported
//! apart: [`SiteMap::is_truncated`] when the map as a whole ran out of
//! room (the node cap or the label budget), [`SiteMap::is_clipped`] when
//! one path was too deep or had a segment too long. A single hostile
//! request clips its own path; it never makes the map read as full
//! (QA-63).

#[cfg(test)]
mod tests;

use std::cmp::Ordering;
use std::fmt;
use std::sync::Arc;

use crate::assets::natural_cmp;

use crate::history::{
    HistoryCursor, HistoryError, HistoryEvent, HistoryId, HistoryQuery, HistoryResult,
    HistoryStore, HistorySummary, MimeKind, SortColumn,
};
use crate::net::Scheme;
use crate::scope::{Scope, SharedScope, UrlParts};

/// Default node cap.
pub const MAX_NODES: usize = 200_000;
/// Longest segment that becomes a node (bytes); longer ones are counted
/// at their parent.
pub const MAX_LABEL_BYTES: usize = 1024;
/// Bytes of all labels together.
pub const MAX_LABEL_TOTAL: usize = 32 * 1024 * 1024;
/// Deepest path (segments) that gets nodes.
pub const MAX_DEPTH: usize = 64;
/// Most query parameter names kept per node.
pub const MAX_PARAMS: usize = 32;
/// Longest parameter name kept (chars; longer ones are cut).
pub const MAX_PARAM_CHARS: usize = 64;
/// Most nodes [`SiteMap::discover`] adds; they do not count toward the
/// node cap (L6 QA).
pub const MAX_DISCOVERED_NODES: usize = 100_000;
/// Bytes of all labels [`SiteMap::discover`] adds.
pub const MAX_DISCOVERED_BYTES: usize = 8 * 1024 * 1024;
/// Longest path [`SiteMap::discover`] takes (bytes, query excluded).
pub const MAX_DISCOVER_PATH: usize = 2048;
/// Rows per store page in [`build`].
pub const BUILD_PAGE: u32 = 2_000;

/// MIME kinds that count as static assets (the "hide static" filter).
pub const STATIC_KINDS: [MimeKind; 5] = [
    MimeKind::Image,
    MimeKind::Font,
    MimeKind::Css,
    MimeKind::Script,
    MimeKind::Media,
];

/// Index of a node in its [`SiteMap`]. Only meaningful for that map (a
/// rebuild renumbers); use [`SiteMap::locate`] to find a node again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub u32);

impl NodeId {
    fn index(self) -> usize {
        self.0 as usize
    }
}

/// Where a request went: the root of its subtree.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Origin {
    /// Host, ASCII lower-cased, without brackets.
    pub host: String,
    /// TCP port.
    pub port: u16,
    /// `http` or `https`.
    pub scheme: Scheme,
}

impl Origin {
    /// An origin; the host is lower-cased.
    pub fn new(scheme: Scheme, host: &str, port: u16) -> Self {
        Self {
            host: host.to_ascii_lowercase(),
            port,
            scheme,
        }
    }

    /// The origin of a history row.
    pub fn of(s: &HistorySummary) -> Self {
        Self::new(s.scheme, &s.host, s.port)
    }

    /// `scheme://host[:port]`, the port omitted when it is the scheme's
    /// default; IPv6 hosts in brackets.
    pub fn label(&self) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        if self.port == self.scheme.default_port() {
            format!("{}://{host}", self.scheme.as_str())
        } else {
            format!("{}://{host}:{}", self.scheme.as_str(), self.port)
        }
    }

    /// Sort key of roots: host, port, scheme. Hosts sort IPv4 addresses
    /// first, numerically, then IPv6 addresses, numerically, then names
    /// as strings (`127.10.5.5` < `127.10.5.50` < `127.10.9.1` < `::1` <
    /// `a.test`); the text breaks ties, so two spellings of one address
    /// stay apart.
    fn key(&self) -> (HostKey, &str, u16, &'static str) {
        (
            HostKey::of(&self.host),
            &self.host,
            self.port,
            self.scheme.as_str(),
        )
    }
}

/// How a host sorts (see [`Origin::key`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum HostKey {
    /// A dotted IPv4 address.
    V4(std::net::Ipv4Addr),
    /// An IPv6 address (without brackets).
    V6(std::net::Ipv6Addr),
    /// A name, or anything else.
    Name,
}

impl HostKey {
    fn of(host: &str) -> Self {
        if let Ok(v4) = host.parse() {
            Self::V4(v4)
        } else if let Ok(v6) = host.parse() {
            Self::V6(v6)
        } else {
            Self::Name
        }
    }
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label())
    }
}

/// How a node relates to the scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ScopeMark {
    /// Its own path is in scope.
    In,
    /// Its own path is not, but something below it is.
    Partial,
    /// Neither it nor anything below it is in scope.
    #[default]
    Out,
}

/// The scope as the site map (and the app) reads it: the rules plus
/// whether an empty scope (no enabled include rule) means everything
/// (the app's rule) or nothing (core's default).
#[derive(Debug, Clone)]
pub struct ScopeView {
    scope: Arc<Scope>,
    everything_if_empty: bool,
}

impl Default for ScopeView {
    /// An empty scope that means everything.
    fn default() -> Self {
        Self::new(Arc::new(Scope::new()), true)
    }
}

impl ScopeView {
    /// A view of `scope`.
    pub fn new(scope: Arc<Scope>, everything_if_empty: bool) -> Self {
        Self {
            scope,
            everything_if_empty,
        }
    }

    /// A view of the current state of `shared`.
    pub fn of(shared: &SharedScope, everything_if_empty: bool) -> Self {
        Self::new(shared.get(), everything_if_empty)
    }

    /// The rules.
    pub fn scope(&self) -> &Scope {
        &self.scope
    }

    /// True when everything counts as in scope: no rule is enabled, and
    /// the empty-means-everything rule applies.
    pub fn is_unconstrained(&self) -> bool {
        self.everything_if_empty && self.scope.has_no_enabled_rule()
    }

    /// Is `path` on `origin` in scope? With empty-means-everything this is
    /// [`Scope::in_scope_or_everything`] (excludes apply without an
    /// include rule), else [`Scope::is_in_scope`].
    pub fn in_scope(&self, origin: &Origin, path: &str) -> bool {
        if self.is_unconstrained() {
            return true;
        }
        let path = if path.is_empty() { "/" } else { path };
        let url = UrlParts::new(origin.scheme, &origin.host, origin.port, path);
        if self.everything_if_empty {
            self.scope.in_scope_or_everything(&url)
        } else {
            self.scope.is_in_scope(&url)
        }
    }
}

/// The status classes a node's rows had: one bit per hundred (1xx..5xx)
/// plus one for "no status" (failed, dropped) or an odd code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct StatusSet(u8);

impl StatusSet {
    const OTHER: u8 = 1 << 5;

    fn add(&mut self, status: Option<u16>) {
        self.0 |= match status {
            Some(s @ 100..=599) => 1 << (s / 100 - 1),
            _ => Self::OTHER,
        };
    }

    #[cfg(test)]
    fn merge(&mut self, other: Self) {
        self.0 |= other.0;
    }

    /// True if a row of class `hundreds` (1..=5, e.g. 4 for 4xx) was seen.
    pub fn has_class(self, hundreds: u16) -> bool {
        (1..=5).contains(&hundreds) && self.0 & (1 << (hundreds - 1)) != 0
    }

    /// True if a row had no status (or one outside 100..=599).
    pub fn has_other(self) -> bool {
        self.0 & Self::OTHER != 0
    }

    /// The classes seen, as hundreds (`[2, 4]` for 2xx and 4xx).
    pub fn classes(self) -> impl Iterator<Item = u16> {
        (1..=5).filter(move |c| self.has_class(*c))
    }

    /// True if nothing was seen.
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// The request methods of a node's own rows (U8, `map.md` G3): one bit per
/// standard method plus one for anything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct MethodSet(u16);

impl MethodSet {
    /// The standard methods, in the order the Map's detail lists them.
    pub const NAMES: [&'static str; 9] = [
        "GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "TRACE", "CONNECT",
    ];
    /// How many of [`Self::NAMES`] are shown by name (the rest count as `+M`).
    pub const SHOWN: usize = 7;
    const OTHER: u16 = 1 << 9;

    /// Adds `method` (case-sensitive, as HTTP spells it).
    pub fn add(&mut self, method: &str) {
        self.0 |= Self::NAMES
            .iter()
            .position(|m| *m == method)
            .map_or(Self::OTHER, |i| 1 << i);
    }

    /// The named methods seen, in [`Self::NAMES`] order, up to
    /// [`Self::SHOWN`], and how many others (`TRACE`, `CONNECT`, any other
    /// method counted once).
    pub fn shown(self) -> (Vec<&'static str>, u32) {
        let named = Self::NAMES
            .iter()
            .enumerate()
            .take(Self::SHOWN)
            .filter(|(i, _)| self.0 & (1 << i) != 0)
            .map(|(_, m)| *m)
            .collect();
        let rest = (self.0 >> Self::SHOWN).count_ones();
        (named, rest)
    }

    /// True if nothing was seen.
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// The methods of both (a path merged over several origins, U8).
    pub fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// The response MIME kinds a node's rows had.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct MimeSet(u16);

impl MimeSet {
    fn bit(kind: MimeKind) -> u16 {
        MimeKind::ALL
            .iter()
            .position(|k| *k == kind)
            .map_or(0, |i| 1 << i)
    }

    fn add(&mut self, kind: Option<MimeKind>) {
        if let Some(k) = kind {
            self.0 |= Self::bit(k);
        }
    }

    #[cfg(test)]
    fn merge(&mut self, other: Self) {
        self.0 |= other.0;
    }

    /// True if `kind` was seen.
    pub fn contains(self, kind: MimeKind) -> bool {
        self.0 & Self::bit(kind) != 0
    }

    /// The kinds seen, in [`MimeKind::ALL`] order.
    pub fn kinds(self) -> impl Iterator<Item = MimeKind> {
        MimeKind::ALL.into_iter().filter(move |k| self.contains(*k))
    }

    /// True if nothing was seen.
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// What a node knows about the rows at and below it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NodeStats {
    /// Rows at or below the node.
    pub requests: u64,
    /// Rows exactly at the node's path.
    pub own: u64,
    /// Status classes at or below.
    pub status: StatusSet,
    /// Response MIME kinds at or below.
    pub mime: MimeSet,
    /// Some row at or below had query or body parameters.
    pub has_params: bool,
    /// Query parameter names of the node's own rows (sorted, unique, at
    /// most [`MAX_PARAMS`], each at most [`MAX_PARAM_CHARS`] chars).
    pub params: Vec<String>,
    /// More names were seen than are kept.
    pub params_truncated: bool,
    /// Rows at or below answered `404`.
    pub not_found: u64,
    /// Rows at or below whose response is a static asset
    /// ([`STATIC_KINDS`]).
    pub static_rows: u64,
    /// The newest row at or below.
    pub newest: Option<HistoryId>,
    /// Rows at or below per status class (U8, `map.md` G2): 1xx, 2xx,
    /// 3xx, 4xx, 5xx, then no status (failed, dropped) or an odd code.
    /// Saturating.
    pub status_counts: [u32; 6],
    /// The methods of the node's own rows (U8, G3).
    pub methods: MethodSet,
    /// The node's own rows per method (EG5, `entity-graph.md` P2).
    pub by_method: crate::surface::MethodStats,
}

impl NodeStats {
    /// True if every row at or below answered `404` (the "hide not
    /// found" filter).
    pub fn all_not_found(&self) -> bool {
        self.requests > 0 && self.not_found == self.requests
    }

    /// True if every row at or below is a static asset.
    pub fn all_static(&self) -> bool {
        self.requests > 0 && self.static_rows == self.requests
    }

    fn count(&mut self, s: &HistorySummary) {
        self.requests += 1;
        self.has_params |= s.has_params;
        self.newest = self.newest.max(Some(s.id));
        if s.outcome == crate::history::HistoryOutcome::Pending {
            // CQ-5 (QA-CQ4-6): a request on its way has no response to
            // count. It is not a "no status" row, has no MIME, is neither
            // a 404 nor a static asset; the rebuild after its end counts
            // it whole.
            return;
        }
        self.status.add(s.status);
        self.mime.add(s.mime);
        if s.status == Some(404) {
            self.not_found += 1;
        }
        if s.mime.is_some_and(|m| STATIC_KINDS.contains(&m)) {
            self.static_rows += 1;
        }
        let class = match s.status {
            Some(c @ 100..=599) => usize::from(c / 100 - 1),
            _ => 5,
        };
        if let Some(n) = self.status_counts.get_mut(class) {
            *n = n.saturating_add(1);
        }
    }

    fn add_params(&mut self, query: &str) {
        for pair in query.split('&') {
            let name = pair.split('=').next().unwrap_or_default();
            if name.is_empty() {
                continue;
            }
            let name: String = name.chars().take(MAX_PARAM_CHARS).collect();
            match self.params.binary_search(&name) {
                Ok(_) => {}
                Err(_) if self.params.len() >= MAX_PARAMS => self.params_truncated = true,
                Err(at) => self.params.insert(at, name),
            }
        }
    }

    #[cfg(test)]
    fn merge_counts(&mut self, other: &Self) {
        self.requests += other.requests;
        self.status.merge(other.status);
        self.mime.merge(other.mime);
        self.has_params |= other.has_params;
        self.not_found += other.not_found;
        self.static_rows += other.static_rows;
        self.newest = self.newest.max(other.newest);
        for (a, b) in self.status_counts.iter_mut().zip(other.status_counts) {
            *a = a.saturating_add(b);
        }
    }
}

/// One node: an origin or a path segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    label: Box<str>,
    /// A path that does not start with `/` (only directly under a root).
    bare: bool,
    parent: Option<NodeId>,
    children: Vec<NodeId>,
    origin: Option<Box<Origin>>,
    /// Aggregates.
    pub stats: NodeStats,
    /// Scope relation.
    pub scope: ScopeMark,
}

impl Node {
    /// The label: `scheme://host[:port]` for an origin, else the raw
    /// segment (possibly empty, never decoded).
    pub fn label(&self) -> &str {
        &self.label
    }

    /// The parent (none for origins).
    pub fn parent(&self) -> Option<NodeId> {
        self.parent
    }

    /// Children, sorted by label in natural order (`/p2` before `/p10`).
    pub fn children(&self) -> &[NodeId] {
        &self.children
    }

    /// The origin, for roots.
    pub fn origin(&self) -> Option<&Origin> {
        self.origin.as_deref()
    }

    /// True for an origin.
    pub fn is_origin(&self) -> bool {
        self.origin.is_some()
    }

    /// True for a path that does not start with `/` (`*`): its
    /// [`SiteMap::path`] is the label alone.
    pub fn is_bare(&self) -> bool {
        self.bare
    }

    /// False for a node only [`SiteMap::discover`] made: no row at or
    /// below it was ever requested (the tree shows it as `◌`, L6).
    pub fn is_requested(&self) -> bool {
        self.stats.requests > 0
    }

    fn key(&self) -> (bool, &str) {
        (self.bare, &self.label)
    }
}

/// Whether `label` is `template` with its `{parameter}` filled in.
fn fills(template: &str, label: &str) -> bool {
    match (template.find('{'), template.rfind('}')) {
        (Some(a), Some(b)) if a < b => {
            let head = template.get(..a).unwrap_or_default();
            let tail = template.get(b + 1..).unwrap_or_default();
            label
                .strip_prefix(head)
                .and_then(|l| l.strip_suffix(tail))
                .is_some_and(|l| !l.is_empty() && !l.contains('{'))
        }
        _ => template == label,
    }
}

/// Orders two node keys: bare paths (`*`) after rooted ones, then the
/// labels in natural order so `/p2` sorts before `/p10` — the same order
/// the URL table uses (QA-215). The children vector is kept sorted by this
/// via binary-search insertion in [`SiteMap::find_child`].
fn key_cmp(a: (bool, &str), b: (bool, &str)) -> Ordering {
    a.0.cmp(&b.0).then_with(|| natural_cmp(a.1, b.1))
}

/// What [`SiteMap::apply`] did with an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    /// A row was added.
    Inserted,
    /// Nothing changed (an annotation, or a row already seen).
    Ignored,
    /// Rows went away: the map must be [`build`]t again.
    Rebuild,
}

/// The site map. See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiteMap {
    nodes: Vec<Node>,
    roots: Vec<NodeId>,
    cap: usize,
    truncated: bool,
    clipped: bool,
    label_bytes: usize,
    rows: u64,
    last_id: Option<HistoryId>,
    /// Nodes and label bytes [`SiteMap::discover`] added: a budget of
    /// their own, never the map's cap (L6 QA).
    discovered_nodes: usize,
    discovered_bytes: usize,
    /// True inside [`SiteMap::discover`].
    discovering: bool,
    /// What the user removed from the Map (playtest J1): rows these rules
    /// hide are not counted.
    removed: Arc<crate::assets::RemovedSet>,
}

impl Default for SiteMap {
    fn default() -> Self {
        Self::with_cap(MAX_NODES)
    }
}

/// The path part of a stored URL (before `?` / `#`) and its query.
fn split_url(url: &str) -> (&str, &str) {
    let end = url.find(['?', '#']).unwrap_or(url.len());
    let (path, rest) = url.split_at(end);
    let query = rest
        .strip_prefix('?')
        .map(|q| q.split('#').next().unwrap_or_default())
        .unwrap_or_default();
    (path, query)
}

/// The node segments of `path` (see the module docs) and whether it is
/// bare.
fn segments(path: &str) -> (Vec<&str>, bool) {
    match path.strip_prefix('/') {
        Some("") => (Vec::new(), false),
        Some(rest) => (rest.split('/').collect(), false),
        None if path.is_empty() => (Vec::new(), false),
        None => (vec![path], true),
    }
}

impl SiteMap {
    /// An empty map with the default cap.
    pub fn new() -> Self {
        Self::default()
    }

    /// An empty map holding at most `cap` nodes (at least 1).
    pub fn with_cap(cap: usize) -> Self {
        Self {
            nodes: Vec::new(),
            roots: Vec::new(),
            cap: cap.max(1),
            truncated: false,
            clipped: false,
            label_bytes: 0,
            rows: 0,
            last_id: None,
            discovered_nodes: 0,
            discovered_bytes: 0,
            discovering: false,
            removed: Arc::default(),
        }
    }

    /// An empty map that leaves out what `removed` hides (playtest J1:
    /// the traffic captured before the user removed its host, service or
    /// path from the Map).
    pub fn with_removed(cap: usize, removed: Arc<crate::assets::RemovedSet>) -> Self {
        Self {
            removed,
            ..Self::with_cap(cap)
        }
    }

    /// The removal rules the map was built with.
    pub fn removed(&self) -> &Arc<crate::assets::RemovedSet> {
        &self.removed
    }

    /// The node cap.
    pub fn cap(&self) -> usize {
        self.cap
    }

    /// Nodes held.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// True if there are no nodes.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// True if the map ran out of room (the node cap or the label
    /// budget), so some row was counted above its own path; the map stops
    /// growing (see the module docs).
    pub fn is_truncated(&self) -> bool {
        self.truncated
    }

    /// True if some path was deeper than [`MAX_DEPTH`] or had a segment
    /// longer than [`MAX_LABEL_BYTES`], so its row was counted at the
    /// deepest node that exists. The rest of the map is complete.
    pub fn is_clipped(&self) -> bool {
        self.clipped
    }

    /// Rows inserted.
    pub fn rows(&self) -> u64 {
        self.rows
    }

    /// The highest row id inserted.
    pub fn last_id(&self) -> Option<HistoryId> {
        self.last_id
    }

    /// The origins, sorted.
    pub fn roots(&self) -> &[NodeId] {
        &self.roots
    }

    /// Node `id`, if it exists.
    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(id.index())
    }

    /// The origin `id` belongs to.
    pub fn origin_of(&self, id: NodeId) -> Option<&Origin> {
        let mut cur = self.node(id)?;
        while let Some(p) = cur.parent {
            cur = self.node(p)?;
        }
        cur.origin()
    }

    /// How deep `id` is (0 for an origin).
    pub fn depth(&self, id: NodeId) -> usize {
        let mut d = 0;
        let mut cur = self.node(id).and_then(|n| n.parent);
        while let Some(p) = cur {
            d += 1;
            cur = self.node(p).and_then(|n| n.parent);
        }
        d
    }

    /// The request path of `id`: empty for an origin, `/a/b` for a
    /// segment, the raw path for a bare node. It is the
    /// [`HistoryQuery::path_prefix`] of the rows under the node.
    pub fn path(&self, id: NodeId) -> String {
        let mut labels: Vec<&Node> = Vec::new();
        let mut cur = self.node(id);
        while let Some(n) = cur {
            if n.is_origin() {
                break;
            }
            labels.push(n);
            cur = n.parent.and_then(|p| self.node(p));
        }
        let mut out = String::new();
        for n in labels.iter().rev() {
            if !n.bare {
                out.push('/');
            }
            out.push_str(&n.label);
        }
        out
    }

    /// The URL of `id`: origin plus [`SiteMap::path`] (`/` for an origin).
    pub fn url(&self, id: NodeId) -> String {
        let origin = self.origin_of(id).map(Origin::label).unwrap_or_default();
        match self.path(id) {
            p if p.is_empty() => format!("{origin}/"),
            p => format!("{origin}{p}"),
        }
    }

    /// The node for `path` (as [`SiteMap::path`] writes it; empty for the
    /// origin itself) under `origin`.
    pub fn locate(&self, origin: &Origin, path: &str) -> Option<NodeId> {
        let root = self.find_root(origin).ok()?;
        if path.is_empty() {
            return Some(root);
        }
        let (segs, bare) = segments(path);
        let mut cur = root;
        for seg in segs {
            cur = self.find_child(cur, (bare, seg)).ok()?;
        }
        Some(cur)
    }

    /// The requested path that `id`, a path with `{parameters}` from an API
    /// description, already was in traffic: `/users/42` for `/users/{id}`
    /// (the first in tree order). `None` for a path without parameters.
    /// Looks at a bounded number of nodes.
    pub fn seen_as(&self, id: NodeId) -> Option<NodeId> {
        let mut segs: Vec<&str> = Vec::new();
        let mut root = id;
        while let Some(n) = self.node(root).filter(|n| !n.is_origin()) {
            segs.push(n.label());
            root = n.parent()?;
        }
        if !segs.iter().any(|s| s.contains('{')) {
            return None;
        }
        let mut budget = 2_000usize;
        // (node, how many of `segs` are left below it)
        let mut todo = vec![(root, segs.len())];
        while let Some((at, left)) = todo.pop() {
            let n = self.node(at)?;
            let Some(want) = left.checked_sub(1).and_then(|i| segs.get(i)) else {
                if n.stats.own > 0 {
                    return Some(at);
                }
                continue;
            };
            for c in n.children().iter().rev() {
                budget = budget.checked_sub(1)?;
                if self
                    .node(*c)
                    .is_some_and(|c| c.is_requested() && fills(want, c.label()))
                {
                    todo.push((*c, left - 1));
                }
            }
        }
        None
    }

    fn find_root(&self, origin: &Origin) -> Result<NodeId, usize> {
        self.roots
            .binary_search_by(|r| {
                self.node(*r)
                    .and_then(Node::origin)
                    .map_or(Ordering::Less, |o| o.key().cmp(&origin.key()))
            })
            .map(|i| self.roots.get(i).copied().unwrap_or(NodeId(0)))
    }

    fn find_child(&self, parent: NodeId, key: (bool, &str)) -> Result<NodeId, usize> {
        let children = self.node(parent).map_or(&[][..], |n| &n.children[..]);
        children
            .binary_search_by(|c| {
                self.node(*c)
                    .map_or(Ordering::Less, |n| key_cmp(n.key(), key))
            })
            .map(|i| children.get(i).copied().unwrap_or(NodeId(0)))
    }

    /// Room for one more node with a label of `len` bytes? A label over
    /// [`MAX_LABEL_BYTES`] clips that one path; the cap and the label
    /// budget truncate the map.
    fn room(&mut self, len: usize) -> bool {
        if self.discovering {
            // Their own budget; a discovered URL never truncates or
            // clips the map.
            return len <= MAX_LABEL_BYTES
                && self.discovered_nodes < MAX_DISCOVERED_NODES
                && self.discovered_bytes + len <= MAX_DISCOVERED_BYTES
                && u32::try_from(self.nodes.len()).is_ok();
        }
        if len > MAX_LABEL_BYTES {
            self.clipped = true;
            return false;
        }
        let ok = self.nodes.len() - self.discovered_nodes < self.cap
            && self.label_bytes - self.discovered_bytes + len <= MAX_LABEL_TOTAL
            && u32::try_from(self.nodes.len()).is_ok();
        if !ok {
            self.truncated = true;
        }
        ok
    }

    fn push(&mut self, node: Node) -> NodeId {
        // `room` checked that the index fits.
        let id = NodeId(u32::try_from(self.nodes.len()).unwrap_or(u32::MAX));
        self.label_bytes += node.label.len();
        if self.discovering {
            self.discovered_nodes += 1;
            self.discovered_bytes += node.label.len();
        }
        self.nodes.push(node);
        id
    }

    fn root_for(&mut self, origin: Origin, view: &ScopeView) -> Option<NodeId> {
        let at = match self.find_root(&origin) {
            Ok(id) => return Some(id),
            Err(at) => at,
        };
        let label = origin.label();
        if !self.room(label.len()) {
            return None;
        }
        let scope = if view.in_scope(&origin, "") {
            ScopeMark::In
        } else {
            ScopeMark::Out
        };
        let id = self.push(Node {
            label: label.into_boxed_str(),
            bare: false,
            parent: None,
            children: Vec::new(),
            origin: Some(Box::new(origin)),
            stats: NodeStats::default(),
            scope,
        });
        self.roots.insert(at, id);
        Some(id)
    }

    /// Adds child `seg` of `parent`, whose path is `path`; `None` past a
    /// bound.
    fn add_child(
        &mut self,
        parent: NodeId,
        seg: &str,
        bare: bool,
        origin: &Origin,
        path: &str,
        view: &ScopeView,
    ) -> Option<NodeId> {
        let at = match self.find_child(parent, (bare, seg)) {
            Ok(id) => return Some(id),
            Err(at) => at,
        };
        if !self.room(seg.len()) {
            return None;
        }
        let in_scope = view.in_scope(origin, path);
        let id = self.push(Node {
            label: seg.into(),
            bare,
            parent: Some(parent),
            children: Vec::new(),
            origin: None,
            stats: NodeStats::default(),
            scope: if in_scope {
                ScopeMark::In
            } else {
                ScopeMark::Out
            },
        });
        if let Some(p) = self.nodes.get_mut(parent.index()) {
            p.children.insert(at, id);
        }
        if in_scope {
            self.mark_partial_above(id);
        }
        Some(id)
    }

    /// Ancestors of an in-scope node that are out become `Partial`.
    fn mark_partial_above(&mut self, id: NodeId) {
        let mut cur = self.node(id).and_then(|n| n.parent);
        while let Some(p) = cur {
            let Some(n) = self.nodes.get_mut(p.index()) else {
                break;
            };
            if n.scope == ScopeMark::Out {
                n.scope = ScopeMark::Partial;
            }
            cur = n.parent;
        }
    }

    /// Adds one row; false (and no change) if a row with this id or a
    /// later one was already inserted.
    pub fn insert(&mut self, s: &HistorySummary, view: &ScopeView) -> bool {
        if self.last_id.is_some_and(|last| s.id <= last) {
            return false;
        }
        self.last_id = Some(s.id);
        // Playtest J1: removed from the Map (the row stays in history).
        if !self.removed.is_empty()
            && self.removed.hides(
                &s.host,
                s.port,
                crate::assets::removed::path_key(&s.url),
                s.id.0,
            )
        {
            return true;
        }
        self.rows += 1;
        let origin = Origin::of(s);
        let Some(root) = self.root_for(origin.clone(), view) else {
            return true;
        };
        let (path, query) = split_url(&s.url);
        let (segs, bare) = segments(path);
        let mut chain = vec![root];
        let mut prefix = String::with_capacity(path.len());
        let mut exact = true;
        for (depth, seg) in segs.into_iter().enumerate() {
            if depth >= MAX_DEPTH {
                self.clipped = true;
                exact = false;
                break;
            }
            if !bare {
                prefix.push('/');
            }
            prefix.push_str(seg);
            let parent = chain.last().copied().unwrap_or(root);
            match self.add_child(parent, seg, bare, &origin, &prefix, view) {
                Some(id) => chain.push(id),
                None => {
                    exact = false;
                    break;
                }
            }
        }
        for id in &chain {
            if let Some(n) = self.nodes.get_mut(id.index()) {
                n.stats.count(s);
            }
        }
        if exact {
            if let Some(n) = chain.last().and_then(|id| self.nodes.get_mut(id.index())) {
                n.stats.own += 1;
                n.stats.add_params(query);
                n.stats.methods.add(&s.method);
                if s.outcome == crate::history::HistoryOutcome::Pending {
                    n.stats.by_method.count_pending(&s.method, s.id);
                } else {
                    let static_asset = s.mime.is_some_and(|m| STATIC_KINDS.contains(&m));
                    n.stats
                        .by_method
                        .count_row(&s.method, s.status, s.id, static_asset);
                }
            }
        }
        true
    }

    /// Adds the nodes of `path` (query and fragment ignored) under
    /// `origin` without counting a row (L6: a URL a tool discovered but
    /// nothing requested; such nodes have `stats.requests == 0`, see
    /// [`Node::is_requested`]). Returns the deepest node it reached, or
    /// `None` when even the origin did not fit or the path is longer than
    /// [`MAX_DISCOVER_PATH`]. Discovered nodes have their own budget
    /// ([`MAX_DISCOVERED_NODES`], [`MAX_DISCOVERED_BYTES`]): they never
    /// count toward the cap, truncate or clip the map. A later
    /// [`SiteMap::insert`] of a row on the path counts it as usual.
    pub fn discover(&mut self, origin: &Origin, path: &str, view: &ScopeView) -> Option<NodeId> {
        let (path, _) = split_url(path);
        if path.len() > MAX_DISCOVER_PATH {
            return None;
        }
        self.discovering = true;
        let found = self.discover_path(origin, path, view);
        self.discovering = false;
        found
    }

    fn discover_path(&mut self, origin: &Origin, path: &str, view: &ScopeView) -> Option<NodeId> {
        let root = self.root_for(origin.clone(), view)?;
        let (segs, bare) = segments(path);
        let mut cur = root;
        let mut prefix = String::with_capacity(path.len());
        for (depth, seg) in segs.into_iter().enumerate() {
            if depth >= MAX_DEPTH {
                break;
            }
            if !bare {
                prefix.push('/');
            }
            prefix.push_str(seg);
            match self.add_child(cur, seg, bare, origin, &prefix, view) {
                Some(id) => cur = id,
                None => break,
            }
        }
        Some(cur)
    }

    /// Applies a history change (see [`Applied`]).
    pub fn apply(&mut self, event: &HistoryEvent, view: &ScopeView) -> Applied {
        match event {
            // A pending row is taken when it appears: the map is built in
            // id order, and a row's path does not change at its end.
            HistoryEvent::Added(s) | HistoryEvent::Pending(s) => {
                if self.insert(s, view) {
                    Applied::Inserted
                } else {
                    Applied::Ignored
                }
            }
            // A pending row's end changes what was counted for it (status
            // class, MIME, 404, static): the map is built again, as after a
            // delete (rows are inserted in id order only).
            HistoryEvent::Completed(_) | HistoryEvent::Deleted(_) | HistoryEvent::Cleared => {
                Applied::Rebuild
            }
            _ => Applied::Ignored,
        }
    }

    /// Recomputes every node's [`ScopeMark`] under `view`.
    pub fn rescope(&mut self, view: &ScopeView) {
        let unconstrained = view.is_unconstrained();
        // Depth-first with a path stack, so no path is rebuilt from scratch.
        let mut stack: Vec<(NodeId, usize)> = self.roots.iter().rev().map(|r| (*r, 0)).collect();
        let mut path = String::new();
        let mut origin: Option<Origin> = None;
        while let Some((id, len)) = stack.pop() {
            path.truncate(len);
            let Some(node) = self.nodes.get(id.index()) else {
                continue;
            };
            if let Some(o) = node.origin() {
                origin = Some(o.clone());
            } else {
                if !node.bare {
                    path.push('/');
                }
                path.push_str(&node.label);
            }
            let in_scope =
                unconstrained || origin.as_ref().is_some_and(|o| view.in_scope(o, &path));
            let children: Vec<(NodeId, usize)> = node
                .children
                .iter()
                .rev()
                .map(|c| (*c, path.len()))
                .collect();
            if let Some(n) = self.nodes.get_mut(id.index()) {
                n.scope = if in_scope {
                    ScopeMark::In
                } else {
                    ScopeMark::Out
                };
            }
            stack.extend(children);
        }
        // Children always come after their parents, so one backwards pass
        // carries "something below is in scope" up to every ancestor.
        let mut below = vec![false; self.nodes.len()];
        for i in (0..self.nodes.len()).rev() {
            let Some(n) = self.nodes.get(i) else { continue };
            let lit = n.scope == ScopeMark::In || below.get(i).copied().unwrap_or(false);
            if let (true, Some(p)) = (lit, n.parent) {
                if let Some(b) = below.get_mut(p.index()) {
                    *b = true;
                }
            }
        }
        for (n, b) in self.nodes.iter_mut().zip(below) {
            if n.scope == ScopeMark::Out && b {
                n.scope = ScopeMark::Partial;
            }
        }
    }

    /// Sum of the own counts plus the rows counted above their path (for
    /// tests: equals [`SiteMap::rows`]).
    #[cfg(test)]
    fn root_total(&self) -> NodeStats {
        let mut total = NodeStats::default();
        for r in &self.roots {
            if let Some(n) = self.node(*r) {
                total.merge_counts(&n.stats);
            }
        }
        total
    }
}

/// Builds the site map of every row in `store` under `view`, oldest
/// first, [`BUILD_PAGE`] rows per query (keyset paging), inserting each
/// page on the blocking pool. At most `cap` nodes.
pub async fn build(store: &HistoryStore, view: ScopeView, cap: usize) -> HistoryResult<SiteMap> {
    build_without(store, view, cap, Arc::default()).await
}

/// [`build`], leaving out the rows `removed` hides (playtest J1).
pub async fn build_without(
    store: &HistoryStore,
    view: ScopeView,
    cap: usize,
    removed: Arc<crate::assets::RemovedSet>,
) -> HistoryResult<SiteMap> {
    let mut map = SiteMap::with_removed(cap, removed);
    let mut after: Option<HistoryCursor> = None;
    loop {
        let query = HistoryQuery {
            after: after.clone(),
            limit: BUILD_PAGE,
            ..HistoryQuery::default()
        };
        let rows = store.query(query).await?;
        let Some(last) = rows.last() else {
            break;
        };
        after = Some(HistoryCursor::after(last, SortColumn::Id));
        let more = rows.len() >= BUILD_PAGE as usize;
        let v = view.clone();
        map = tokio::task::spawn_blocking(move || {
            for row in &rows {
                map.insert(row, &v);
            }
            map
        })
        .await
        .map_err(|e| HistoryError::Worker(e.to_string()))?;
        if !more {
            break;
        }
    }
    Ok(map)
}
