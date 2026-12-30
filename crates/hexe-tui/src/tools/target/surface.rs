//! The Map lens's surface tree (U8, `docs/ux/map.md` §3, §12): the view
//! model over the joined host → service → path tree.
//!
//! # Off the UI thread (QA-2201)
//!
//! The join ([`hexe_core::surface::SurfaceTree`]), the visible rows and the
//! filter are built by a [`SurfaceJob`] on the engine's blocking pool
//! (`EngineHandle::surface_rows`), never on the UI thread: the job reads
//! shared snapshots (the site map and the asset tables, both `Arc`s, the
//! scope view, the filter, the expansion sets) and answers with a
//! [`Built`] picture (rows, a key → row index, the minimap's badge rows).
//! A newer request cancels the one in flight (`map.md` §12 rule 2); the
//! last picture stays on screen until the new one lands, the selection kept
//! by its key, and `updating…` shows only once a build takes longer than
//! [`SLOW_AFTER`]. What the UI thread does per key and per frame is
//! O(visible rows): a snapshot is a handful of `Arc` clones, a landed
//! picture is a swap and a key lookup, and the old picture is dropped off
//! the thread ([`super::TargetApi::retire`]). Without an engine (tests)
//! the job runs inline.
//!
//! # Where the numbers come from
//!
//! Request counts, status mixes and methods are read from the site map
//! (kept current from `HistoryAdded`, O(depth) a row) while the rows are
//! built; nothing is aggregated while drawing. The join is kept between
//! builds ([`Join`]) and redone only when the assets, the extras or the map
//! are replaced; a live insert that brings a new origin adds it in place.
//!
//! # Rows
//!
//! A build walks the expanded part of the tree into a flat, capped
//! `Vec<Row>` (at most [`MAX_ROWS`], a folder's first [`MAX_CHILDREN`]).
//! The origins on one port are one service (`map.md` §3.1), and their path
//! trees are merged: one row per path under the service, its counts summed
//! over the origins it stands for, which the row names ([`PathAt`],
//! QA-2208). Every label and detail is escaped here (untrusted text).
//! Single-child folder chains collapse into one row standing for its
//! deepest node; selection and expansion are remembered by [`SKey`], so
//! they survive a rebuild, a filter change, a rescope and live inserts.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hexe_core::assets::{Host, HostId, Proto, Service, ServiceId};
use hexe_core::findings::Severity;
use hexe_core::graph::world::Method;
use hexe_core::scope::{Scope, ScopeStatus, UrlParts};
use hexe_core::sitemap::{NodeId, NodeStats, Origin, ScopeMark, ScopeView, SiteMap};
use hexe_core::surface::{self, MethodRow, SevKey, SurfaceExtras, SurfaceTree};

use super::kinds::{Kind, Seen, SeenCount};
use super::services::text as svc_text;
use super::tree::TreeFilter;
use crate::engine::RequestId;
use crate::tools::proxy::columns;

/// Most rows the flattened tree holds (then a `… more` row).
pub const MAX_ROWS: usize = 50_000;
/// Most children a folder shows (then a `… N more` row).
pub const MAX_CHILDREN: usize = 2_000;
/// The first open expands while the tree stays under this many rows.
pub const SEED_ROWS: usize = 60;
/// Live rows refresh the visible rows at most this often.
pub const ROWS_DEBOUNCE: Duration = Duration::from_millis(100);
/// The longest a live insert waits for its rows (a costly build stretches
/// [`ROWS_DEBOUNCE`] up to this, so live traffic keeps the engine's share
/// of the CPU small).
pub const ROWS_DEBOUNCE_MAX: Duration = Duration::from_millis(1_000);
/// Findings changes re-read the owners at most this often.
pub const FINDINGS_DEBOUNCE: Duration = Duration::from_millis(500);
/// Most items one "expand everything below" opens.
pub const EXPAND_ALL_MAX: usize = 20_000;
/// A build running longer than this shows `updating…` (`map.md` §12).
pub const SLOW_AFTER: Duration = Duration::from_millis(150);
/// Host label kept (chars) before the escape model and the cell cut.
const MAX_LABEL_CHARS: usize = 300;
/// Rows a vanished selection looks up for its nearest surviving row.
const NEAREST_LOOKBACK: usize = 4_096;
/// How often (rows) a build looks at its cancel flag.
const CANCEL_EVERY: usize = 1_024;

/// A row's scope relation (`map.md` §3.6), the tools' reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// In scope.
    In,
    /// Not itself, but something below it is.
    Partial,
    /// Out of scope.
    Out,
    /// An exclude rule matches.
    Excluded,
}

impl Mark {
    /// The marker glyph (`None` for out of scope) and its plain twin.
    pub fn glyph(self, plain: bool) -> Option<&'static str> {
        match (self, plain) {
            (Mark::In, false) => Some("●"),
            (Mark::In, true) => Some("*"),
            (Mark::Partial, false) => Some("○"),
            (Mark::Partial, true) => Some("o"),
            (Mark::Excluded, false) => Some("×"),
            (Mark::Excluded, true) => Some("x"),
            (Mark::Out, _) => None,
        }
    }

    /// The scope word of the card's context line.
    pub fn word(self) -> &'static str {
        match self {
            Mark::In => "in scope",
            Mark::Partial => "partly in scope",
            Mark::Out => "out of scope",
            Mark::Excluded => "excluded",
        }
    }

    fn of(status: ScopeStatus) -> Self {
        match status {
            ScopeStatus::InScope => Mark::In,
            ScopeStatus::Excluded => Mark::Excluded,
            ScopeStatus::OutOfScope => Mark::Out,
        }
    }
}

/// A row's identity across rebuilds: host key, port, and for a path row its
/// path below the service (`""` is `/`; the service's origins share it),
/// and for a method row (EG5) its method too.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SKey {
    /// [`surface::SurfaceHost::key`].
    pub host: String,
    /// Service port.
    pub port: Option<u16>,
    /// Path row: its path.
    pub path: Option<String>,
    /// Method row: its method (bucketed; none for every other row).
    pub method: Option<String>,
}

/// What a row stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    /// Host `n` of the join.
    Host(usize),
    /// Service `s` of host `h`.
    Service(usize, usize),
    /// A path (the deepest node of a merged chain) under a service, or one
    /// method of a multi-method path (EG5: its [`PathAt::method`] is set).
    Path {
        /// Host.
        host: usize,
        /// Service.
        svc: usize,
        /// The site map node of its first origin, in the map the picture
        /// was built from ([`PathAt`] names the item in any map).
        node: NodeId,
    },
    /// A share a tool listed on a service (MAP-SRC): `share` of the
    /// picture's [`Surface::shares`]. It opens the file browser.
    Share {
        /// Host.
        host: usize,
        /// Service.
        svc: usize,
        /// Its place in the picture's shares.
        share: usize,
        /// Its top folder was listed (`•`; else `◌`, or nothing when
        /// nobody may read it).
        listed: Option<bool>,
    },
    /// A host group's header (playtest H1).
    Group(HostGroup),
    /// `… N more · filter to narrow` (`… more` when the flattened tree's
    /// cap stopped it, N unknown).
    More(u64),
    /// `Map full · showing the first 200 000 items`.
    Full,
}

/// The two host groups of an nmap picture (playtest H1): shown once a
/// scanned host has no open port, so a sweep's silent hosts stop burying
/// the ones worth a look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HostGroup {
    /// Hosts with an open port (or that traffic reached).
    Open,
    /// Scanned hosts no open port was found on.
    NoOpen,
}

impl HostGroup {
    /// The header's words.
    pub fn title(self) -> &'static str {
        match self {
            HostGroup::Open => "Open Ports Identified",
            HostGroup::NoOpen => "No Open Ports Identified",
        }
    }

    /// The header row's identity (no host has an empty key).
    pub fn key(self) -> SKey {
        SKey {
            host: String::new(),
            port: None,
            path: Some(
                match self {
                    HostGroup::Open => "group:open",
                    HostGroup::NoOpen => "group:no-open",
                }
                .to_owned(),
            ),
            method: None,
        }
    }

    /// The group of host `h`: a scanned host none of whose services is
    /// open (and that no traffic reached) has no open port. A host only a
    /// job's results added (a subfinder name, playtest F4) was never
    /// scanned, so it is not in that group.
    pub fn of(h: &surface::SurfaceHost) -> Self {
        let open = h.asset.is_none()
            || !h.scanned
            || h.services
                .iter()
                .any(|s| !s.origins.is_empty() || surface::state_has(&s.state, "open"));
        if open {
            HostGroup::Open
        } else {
            HostGroup::NoOpen
        }
    }
}

/// Where a path row is, read when the rows were built (the live map may
/// have been replaced since, renumbering its nodes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathAt {
    /// The path (`""` for `/`).
    pub path: String,
    /// The origins it stands for (`https` first; one per traffic name and
    /// scheme on the port, QA-2208).
    pub origins: Vec<Origin>,
    /// The methods of its own rows (`GET POST +1`).
    pub methods: String,
    /// Its query parameter names (escaped, at most 8).
    pub params: Vec<String>,
    /// The tool that found it and its status, when no request reached it.
    pub found_by: Option<(String, Option<u16>)>,
    /// A request path that fills in its `{parameters}` (escaped, OPENAPI):
    /// the described path itself is never what was requested.
    pub seen_as: Option<String>,
    /// A method row's method (EG5, `entity-graph.md` P2; bucketed as the
    /// world buckets it): the rest of Target reads the path plus this
    /// method. `None` for a path row.
    pub method: Option<String>,
}

/// One visible row, ready to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// What it stands for.
    pub kind: RowKind,
    /// Its identity (none for the cap rows).
    pub key: Option<SKey>,
    /// Indent level (host 0, service 1, first path level 2).
    pub depth: u16,
    /// It has visible children.
    pub has_children: bool,
    /// Its children are shown.
    pub expanded: bool,
    /// Escaped label.
    pub label: String,
    /// Escaped detail.
    pub detail: String,
    /// A `warn` tail after the detail (`down`, `filtered`, `shared name`).
    pub warn: Option<&'static str>,
    /// Requests at or below (none for none).
    pub req: Option<u64>,
    /// Bar counts (2xx, 3xx, 4xx, 5xx).
    pub bar: Option<[u64; 4]>,
    /// The badge it shows (owner, or a collapsed ancestor's roll-up).
    pub sev: Option<Severity>,
    /// The badge is the worst *below* the row (collapsed), not its own
    /// (QA-2213: the card says so).
    pub sev_below: bool,
    /// The marker it shows (only where it differs from its parent's).
    pub mark: Option<Mark>,
    /// Its effective mark (for the card's scope word).
    pub scope: Option<Mark>,
    /// Drawn `text_muted` (out of scope while marks show).
    pub muted: bool,
    /// No request reached it yet (`text_disabled`).
    pub unseen: bool,
    /// A host row (bold).
    pub host: bool,
    /// A path row's place (none for the others).
    pub at: Option<Box<PathAt>>,
}

/// Inputs a build reads (borrowed from a [`SurfaceJob`]'s snapshots).
#[derive(Clone, Copy)]
pub struct Inputs<'a> {
    /// The site map.
    pub map: &'a SiteMap,
    /// Asset hosts (scope reading of a host).
    pub hosts: &'a [Host],
    /// Asset services.
    pub services: &'a [Service],
    /// The scope.
    pub scope: &'a Scope,
    /// The filter and its chips (shared with the Site map).
    pub filter: &'a TreeFilter,
    /// The listed shares (MAP-SRC), rows under their service.
    pub shares: &'a [hexe_core::rtree::Root],
}

/// Fingerprint of what a join was built from (generations, never
/// addresses: a freed allocation can come back at the same address).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Source {
    /// [`super::tree::Tree::map_gen`].
    pub map: u64,
    /// [`super::services::Services::data_gen`].
    pub assets: u64,
    /// The extras' generation ([`Surface`] bumps it per answer).
    pub extras: u64,
}

/// What found an endpoint nobody requested yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The tool, or `API description`.
    pub source: String,
    /// The status the tool recorded.
    pub status: Option<u16>,
    /// The methods an API description names here (OPENAPI).
    pub described: Vec<Method>,
    /// Only an API description names it.
    pub only_described: bool,
}

impl Found {
    /// What found `method` here (escaped): the tool that found the path,
    /// for its `GET`, else the API description that names the method.
    fn by(&self, method: Option<&str>) -> (String, Option<u16>) {
        let tool = !self.only_described && method.is_none_or(|m| m == surface::DISCOVERED_METHOD);
        if tool {
            (clean(&self.source), self.status)
        } else {
            (hexe_core::assets::API_SOURCE.to_owned(), None)
        }
    }
}

/// The join and what is cached with it, carried from build to build.
#[derive(Debug, Clone, Default)]
pub struct Join {
    /// The joined tree.
    pub tree: SurfaceTree,
    /// Asset host id → its index in the hosts (QA-2200).
    asset_at: HashMap<HostId, usize>,
    /// The tools' scope reading of each host, for `marks_for` (QA-2200).
    host_marks: Vec<Mark>,
    marks_for: Option<(Source, u64)>,
    source: Option<Source>,
    known_roots: usize,
    /// `(origin, path)` → what found the discovered endpoints.
    sources: HashMap<(Origin, String), Found>,
    sources_for: Option<u64>,
}

impl Join {
    /// What found a discovered endpoint.
    pub fn discovered(&self, origin: &Origin, path: &str) -> Option<&Found> {
        self.sources.get(&(origin.clone(), path.to_owned()))
    }

    /// The nodes of `map` an API description names and nothing requested
    /// themselves: each has rows of its own (OPENAPI), so each is found.
    fn described_nodes(&self, map: &SiteMap) -> HashSet<usize> {
        self.sources
            .iter()
            .filter(|(_, f)| !f.described.is_empty())
            .filter_map(|((o, path), _)| map.locate(o, path))
            .filter(|id| map.node(*id).is_some_and(|n| n.stats.own == 0))
            .map(|id| id.0 as usize)
            .collect()
    }
}

/// A build's cancel flag: set when a newer build supersedes it.
#[derive(Debug, Clone, Default)]
pub struct BuildCancel(Arc<AtomicBool>);

impl BuildCancel {
    /// A flag not set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Cancels the build.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// True once cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    /// True when both are the same flag.
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// One expansion change the UI thread logs for the next build.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Change {
    /// A row opened (`true`) or closed.
    Set(SKey, bool),
    /// Every open row closed.
    CollapseAll,
}

impl Change {
    fn apply(&self, exp: &mut HashSet<SKey>, col: &mut HashSet<SKey>) {
        match self {
            Change::Set(k, true) => {
                col.remove(k);
                exp.insert(k.clone());
            }
            Change::Set(k, false) => {
                exp.remove(k);
                col.insert(k.clone());
            }
            Change::CollapseAll => col.extend(exp.drain()),
        }
    }
}

/// What a build is asked to do besides the rows.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Extra {
    /// The rows only.
    Rows,
    /// The first open (§3.9): expand while the tree stays small.
    Seed,
    /// Expand the row `key` and everything below it.
    ExpandAll(SKey),
}

/// One build: owned snapshots, `Send`, run off the UI thread by the engine
/// (or inline without one). See the [module docs](self).
#[derive(Debug)]
pub struct SurfaceJob {
    map: Arc<SiteMap>,
    hosts: Arc<Vec<Host>>,
    services: Arc<Vec<Service>>,
    scope: ScopeView,
    scope_gen: u64,
    filter: TreeFilter,
    source: Source,
    extras: Option<Arc<SurfaceExtras>>,
    prev: Arc<Join>,
    expanded: Arc<HashSet<SKey>>,
    collapsed: Arc<HashSet<SKey>>,
    /// The expansion changes made since those sets (applied by the job).
    changes: Vec<Change>,
    extra: Extra,
    /// The picture this one replaces, dropped with the job (off the UI
    /// thread).
    retired: Vec<Arc<Built>>,
}

/// The expanded and collapsed sets.
type Sets = (Arc<HashSet<SKey>>, Arc<HashSet<SKey>>);

/// A build's answer. See the [module docs](self).
#[derive(Debug, Default)]
pub struct Built {
    /// The join it was built over.
    pub join: Arc<Join>,
    /// The rows.
    pub rows: Vec<Row>,
    /// Row key → index.
    index: HashMap<SKey, usize>,
    /// Hosts the filter hides.
    hidden: usize,
    /// `Req` column width.
    req_w: u16,
    /// Rows with a medium or worse badge, in row order (the minimap).
    pub badges: Vec<(usize, Severity)>,
    /// The expansion sets it was built with (the changes applied, and the
    /// first open's or an expand-all's), and how many changes they hold.
    sets: Option<Sets>,
    applied: usize,
    /// The first open's selection.
    seed_select: Option<SKey>,
    /// Expand-all: how many opened, whether a bound stopped it.
    pub expand_all: Option<(usize, bool)>,
    /// The scanned services the filter shows, collapsed hosts included, in
    /// tree order (ST0.d: what `Run action on matching services…` runs on).
    shown: Vec<ServiceId>,
    /// The filter it was built with.
    filter: TreeFilter,
    /// How long the build took.
    pub cost: Duration,
    /// It ran at least once (a default picture is "nothing built yet").
    built: bool,
    /// It was the first open's.
    seeded: bool,
    /// The rows of the top level (hosts and group headers), in order: the
    /// Map's hosts page lists them.
    tops: Vec<usize>,
    /// Services per [`Kind`], over every host (no filter applied).
    kinds: [u32; Kind::ALL.len()],
    /// Per host of the join: its visited and found paths (no filter
    /// applied).
    seen: Vec<SeenCount>,
    /// The extras it was built from (a share row's index reads them).
    extras: Option<Arc<SurfaceExtras>>,
}

impl SurfaceJob {
    /// Runs the build; `None` when `cancel` stopped it.
    pub fn run(self, cancel: &BuildCancel) -> Option<Built> {
        let start = Instant::now();
        let SurfaceJob {
            map,
            hosts,
            services,
            scope,
            scope_gen,
            filter,
            source,
            extras,
            prev,
            expanded,
            collapsed,
            changes,
            extra,
            retired,
        } = self;
        drop(retired);
        // The changes since the shared sets, applied here (QA-2201: the UI
        // thread only logs them).
        let mut exp = (*expanded).clone();
        let mut col = (*collapsed).clone();
        drop((expanded, collapsed));
        for c in &changes {
            c.apply(&mut exp, &mut col);
        }
        let inp = Inputs {
            map: &map,
            hosts: &hosts,
            services: &services,
            scope: scope.scope(),
            filter: &filter,
            shares: extras.as_ref().map_or(&[], |x| x.shares.as_slice()),
        };
        let join = ensure_join(&prev, &inp, source, extras.as_ref(), scope_gen);
        drop(prev);
        if cancel.is_cancelled() {
            return None;
        }
        let mut seed_select = None;
        let mut expand_all = None;
        match &extra {
            Extra::Rows => {}
            Extra::Seed => {
                seed_select = seed(&join, &inp, &mut exp, &col, cancel)?;
            }
            Extra::ExpandAll(key) => {
                expand_all = Some(open_below(&join, &inp, key, &mut exp, &mut col, cancel)?);
            }
        }
        let out = Builder::new(&join, &inp, &exp, &col, cancel).build()?;
        let index: HashMap<SKey, usize> = out
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| r.key.clone().map(|k| (k, i)))
            .collect();
        let badges = out
            .rows
            .iter()
            .enumerate()
            .filter_map(|(i, r)| r.sev.filter(|s| *s >= Severity::Medium).map(|s| (i, s)))
            .collect();
        let tops = out
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.depth == 0 && r.key.is_some())
            .map(|(i, _)| i)
            .collect();
        let mut kinds = [0u32; Kind::ALL.len()];
        for s in join.tree.hosts.iter().flat_map(|h| h.services.iter()) {
            if let Some(n) = kinds.get_mut(Kind::of(s).index()) {
                *n = n.saturating_add(1);
            }
        }
        let seen = seen_counts(&join, &map, cancel)?;
        Some(Built {
            tops,
            kinds,
            seen,
            join,
            index,
            badges,
            hidden: out.hidden,
            shown: out.shown,
            filter: filter.clone(),
            req_w: surface::req_width(out.max_total),
            rows: out.rows,
            sets: Some((Arc::new(exp), Arc::new(col))),
            applied: changes.len(),
            seed_select,
            expand_all,
            cost: start.elapsed(),
            built: true,
            seeded: extra == Extra::Seed,
            extras: extras.clone(),
        })
    }
}

/// Per host of `tree`: the paths a request went to and the paths only
/// found, over the whole map (no filter). One pass over the map's nodes
/// (parents precede their children), then one lookup per origin. A found
/// path is counted as the rows draw it: a chain of folders nothing was
/// requested in is one row, so only its end (or a fork, or a path an API
/// description names) counts. A service
/// whose port carries two origins (`http` and `https`) counts each
/// origin's paths.
fn seen_counts(join: &Join, map: &SiteMap, cancel: &BuildCancel) -> Option<Vec<SeenCount>> {
    let n = map.len();
    let described = join.described_nodes(map);
    // Per node: the origin node it is under.
    let mut root: Vec<u32> = vec![0; n];
    let mut per_root: HashMap<u32, SeenCount> = HashMap::new();
    for i in 0..n {
        if i.is_multiple_of(CANCEL_EVERY * 16) && cancel.is_cancelled() {
            return None;
        }
        let Ok(id) = u32::try_from(i) else { break };
        let Some(node) = map.node(NodeId(id)) else {
            continue;
        };
        let r = match node.parent() {
            Some(p) => root.get(p.0 as usize).copied().unwrap_or(id),
            None => id,
        };
        if let Some(slot) = root.get_mut(i) {
            *slot = r;
        }
        if node.stats.own > 0 {
            let c = per_root.entry(r).or_default();
            c.visited = c.visited.saturating_add(1);
        } else if !node.is_origin()
            && (described.contains(&i) || node.stats.requests == 0 && node.children().len() != 1)
        {
            let c = per_root.entry(r).or_default();
            c.found = c.found.saturating_add(1);
        }
    }
    Some(
        join.tree
            .hosts
            .iter()
            .map(|h| {
                let mut out = SeenCount::default();
                for o in h.services.iter().flat_map(|s| s.origins.iter()) {
                    if let Some(c) = map.locate(o, "").and_then(|id| per_root.get(&id.0)) {
                        out.visited = out.visited.saturating_add(c.visited);
                        out.found = out.found.saturating_add(c.found);
                    }
                }
                out
            })
            .collect(),
    )
}

/// The join for `inp`: `prev` when nothing it was built from changed, new
/// origins added in place, or joined again.
fn ensure_join(
    prev: &Arc<Join>,
    inp: &Inputs<'_>,
    src: Source,
    extras: Option<&Arc<SurfaceExtras>>,
    scope_gen: u64,
) -> Arc<Join> {
    let roots = inp.map.roots();
    let same = prev.source == Some(src);
    let marks_key = Some((src, scope_gen));
    let marks_ok = inp.scope.is_empty()
        || (prev.marks_for == marks_key && prev.host_marks.len() == prev.tree.hosts.len());
    if same && roots.len() == prev.known_roots && marks_ok && prev.sources_for == Some(src.extras) {
        return Arc::clone(prev);
    }
    let mut j: Join = if same {
        (**prev).clone()
    } else {
        let origins: Vec<&Origin> = roots
            .iter()
            .filter_map(|r| inp.map.node(*r).and_then(|n| n.origin()))
            .collect();
        let mut tree = SurfaceTree::join(origins, inp.hosts, inp.services);
        if let Some(x) = extras {
            tree.place(&x.owners);
        }
        Join {
            tree,
            asset_at: inp
                .hosts
                .iter()
                .enumerate()
                .map(|(i, h)| (h.id, i))
                .collect(),
            known_roots: roots.len(),
            source: Some(src),
            ..Join::default()
        }
    };
    if roots.len() != j.known_roots {
        for r in roots {
            if let Some(o) = inp.map.node(*r).and_then(|n| n.origin()) {
                j.tree.add_origin(o);
            }
        }
        j.known_roots = roots.len();
    }
    if j.sources_for != Some(src.extras) {
        j.sources = extras
            .map(|x| {
                x.discovered
                    .iter()
                    .map(|d| {
                        (
                            (d.origin.clone(), d.path.clone()),
                            Found {
                                source: d.source.clone(),
                                status: d.status,
                                only_described: d.only_described(),
                                described: d.described.clone(),
                            },
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        j.sources_for = Some(src.extras);
    }
    // Host marks: all again after a rejoin or a scope change, only the new
    // hosts after a live origin.
    if j.marks_for != marks_key || inp.scope.is_empty() {
        j.host_marks.clear();
        j.marks_for = marks_key;
    }
    if !inp.scope.is_empty() {
        let from = j.host_marks.len();
        let marks: Vec<Mark> = j
            .tree
            .hosts
            .iter()
            .skip(from)
            .map(|h| host_mark(h, &j.asset_at, inp))
            .collect();
        j.host_marks.extend(marks);
    }
    Arc::new(j)
}

/// The first open (`map.md` §3.9): in-scope hosts (with no include rule,
/// the busiest host) expand to their services and path folders while the
/// tree stays under [`SEED_ROWS`] rows; the first host is selected.
/// `None` when cancelled; `Some(selection)` otherwise.
fn seed(
    join: &Join,
    inp: &Inputs<'_>,
    expanded: &mut HashSet<SKey>,
    collapsed: &HashSet<SKey>,
    cancel: &BuildCancel,
) -> Option<Option<SKey>> {
    let tree = &join.tree;
    let mut picks: Vec<usize> = Vec::new();
    if !inp.scope.is_empty() {
        for (i, m) in join.host_marks.iter().enumerate() {
            if *m == Mark::In {
                picks.push(i);
            }
        }
    } else {
        let busiest = tree
            .hosts
            .iter()
            .enumerate()
            .map(|(i, h)| (host_total(h, inp.map).0, i))
            .filter(|(n, _)| *n > 0)
            .max_by_key(|(n, i)| (*n, std::cmp::Reverse(*i)));
        picks.extend(busiest.map(|(_, i)| i));
    }
    // QA-2203: the hosts expand only while the tree stays under
    // `SEED_ROWS` (every host is a row; an expanded one adds its
    // services), not every in-scope host of a large scan.
    let mut budget = tree.hosts.len();
    let mut kept = Vec::new();
    for i in &picks {
        let Some(h) = tree.hosts.get(*i) else {
            continue;
        };
        let add = h.services.len();
        if budget.saturating_add(add) >= SEED_ROWS {
            break;
        }
        budget += add;
        kept.push(*i);
        expanded.insert(host_key(h));
        for s in &h.services {
            if s.http {
                expanded.insert(svc_key(h, s));
            }
        }
    }
    // Deeper levels one at a time while the tree stays small.
    for depth in 2..16u16 {
        if kept.is_empty() {
            break;
        }
        let out = Builder::new(join, inp, expanded, collapsed, cancel).build()?;
        let rows = out.rows;
        if rows.len() >= SEED_ROWS {
            break;
        }
        let mut add: Vec<SKey> = Vec::new();
        let mut more = 0usize;
        for r in &rows {
            let RowKind::Path { host, node, .. } = r.kind else {
                continue;
            };
            if r.depth != depth || !r.has_children || r.expanded || !kept.contains(&host) {
                continue;
            }
            let Some(n) = inp.map.node(node) else {
                continue;
            };
            // EG5: an arrow on a node with no children of its own opens
            // only method rows, which the first open leaves closed (a
            // folder it opens lists its own method rows, if any, first).
            // The `/` row stands for the root's own rows: its arrow is
            // methods too.
            let root = r.key.as_ref().and_then(|k| k.path.as_deref()) == Some("");
            if n.stats.all_static() || n.children().is_empty() || root {
                continue;
            }
            more += n.children().len();
            // A folder's own method rows show when it opens (EG5).
            if n.stats.by_method.len() >= 2 {
                more += n.stats.by_method.len();
            }
            if let Some(k) = &r.key {
                add.push(k.clone());
            }
        }
        if add.is_empty() || rows.len() + more > SEED_ROWS {
            break;
        }
        expanded.extend(add);
    }
    Some(tree.hosts.first().map(host_key))
}

/// Expands `key` and everything below it (at most [`EXPAND_ALL_MAX`] rows
/// open); how many opened and whether a bound stopped it. `None` when
/// cancelled.
fn open_below(
    join: &Join,
    inp: &Inputs<'_>,
    key: &SKey,
    expanded: &mut HashSet<SKey>,
    collapsed: &mut HashSet<SKey>,
    cancel: &BuildCancel,
) -> Option<(usize, bool)> {
    let mut opened = 0;
    // Each pass opens the closed rows below the row, until none is left or
    // the bound stops it.
    for _ in 0..80 {
        let rows = Builder::new(join, inp, expanded, collapsed, cancel)
            .build()?
            .rows;
        let Some(start) = rows.iter().position(|r| r.key.as_ref() == Some(key)) else {
            return Some((opened, false));
        };
        let depth = rows.get(start).map_or(0, |r| r.depth);
        let mut add = Vec::new();
        if let Some(r) = rows.get(start) {
            if r.has_children && !r.expanded {
                add.extend(r.key.clone());
            }
        }
        for r in rows.iter().skip(start + 1) {
            if r.depth <= depth {
                break;
            }
            if r.has_children && !r.expanded {
                add.extend(r.key.clone());
            }
        }
        if add.is_empty() {
            return Some((opened, false));
        }
        for k in add {
            if opened >= EXPAND_ALL_MAX {
                return Some((opened, true));
            }
            collapsed.remove(&k);
            expanded.insert(k);
            opened += 1;
        }
        if rows.len() >= MAX_ROWS {
            return Some((opened, true));
        }
    }
    Some((opened, false))
}

/// The surface tree's view state. See the [module docs](self).
#[derive(Debug)]
pub struct Surface {
    /// The picture on screen.
    built: Arc<Built>,
    /// The expansion sets of the last picture, shared with the builds.
    expanded: Arc<HashSet<SKey>>,
    collapsed: Arc<HashSet<SKey>>,
    /// Expansion changes since those sets, in order: O(1) a key on the UI
    /// thread, applied by the next build.
    changes: Vec<Change>,
    extras: Option<Arc<SurfaceExtras>>,
    extras_gen: u64,
    pending: Option<RequestId>,
    error: Option<String>,
    findings_due: Option<Instant>,
    selected: Option<SKey>,
    sel: Option<usize>,
    offset: usize,
    view_rows: u16,
    due: Option<Instant>,
    seeded: bool,
    /// The build in flight: its id and when it was asked for.
    job: Option<(RequestId, Instant)>,
    /// It runs longer than [`SLOW_AFTER`] (`updating…`).
    slow: bool,
    /// An expand-all is in flight (its toast comes with the answer).
    expanding_all: bool,
    /// Pictures replaced, to drop off the UI thread with the next job.
    retired: Vec<Arc<Built>>,
    /// The keys of the rows the last frame drew, from `drawn.0` (clicks
    /// resolve through them, QA-2210).
    drawn: (usize, Vec<Option<SKey>>),
    drawn_for: Option<(usize, usize)>,
    /// The peek under the tree is open (under 100 cells).
    pub peek: bool,
    /// The whole card is open over the body (`Enter` under 100 cells).
    pub card_open: bool,
    /// The extras were asked for since the lens showed.
    asked: bool,
    /// How long the last build took (the live debounce stretches with it).
    last_cost: Duration,
    /// The hosts stand on the Map's page of the left bar (MAP-E2): the
    /// rows pane lists the selected host's rows only ([`Surface::bounds`]).
    host_only: bool,
    /// The first top-level row the hosts page shows.
    tops_offset: usize,
    /// The wheel moved the hosts page: it stays there until a selection.
    tops_free: bool,
    /// The top-level rows the last frame drew on the page, each with its
    /// key (clicks resolve through them, as [`Surface::drawn`]).
    tops_drawn: Vec<(usize, Option<SKey>)>,
}

impl Default for Surface {
    fn default() -> Self {
        Self {
            built: Arc::new(Built::default()),
            expanded: Arc::new(HashSet::new()),
            collapsed: Arc::new(HashSet::new()),
            changes: Vec::new(),
            extras: None,
            extras_gen: 0,
            pending: None,
            error: None,
            findings_due: None,
            selected: None,
            sel: None,
            offset: 0,
            view_rows: 10,
            due: None,
            seeded: false,
            job: None,
            slow: false,
            expanding_all: false,
            retired: Vec::new(),
            drawn: (0, Vec::new()),
            drawn_for: None,
            peek: false,
            card_open: false,
            asked: false,
            last_cost: Duration::ZERO,
            host_only: false,
            tops_offset: 0,
            tops_free: false,
            tops_drawn: Vec::new(),
        }
    }
}

/// What [`Surface::job`] snapshots from the Target tool.
pub struct Snapshot {
    /// The site map.
    pub map: Arc<SiteMap>,
    /// Its generation.
    pub map_gen: u64,
    /// Asset hosts and services.
    pub assets: (Arc<Vec<Host>>, Arc<Vec<Service>>),
    /// Their generation.
    pub assets_gen: u64,
    /// The scope.
    pub scope: ScopeView,
    /// Its generation.
    pub scope_gen: u64,
    /// The filter.
    pub filter: TreeFilter,
}

/// What a landed picture asks of its tool.
#[derive(Debug, Default)]
pub struct Landed {
    /// An expand-all's result for its toast.
    pub expand_all: Option<(usize, bool)>,
    /// The picture it replaced (drop it off the UI thread).
    pub old: Option<Arc<Built>>,
}

impl Surface {
    // ---- read access -----------------------------------------------------

    /// The joined tree.
    pub fn tree(&self) -> &SurfaceTree {
        &self.built.join.tree
    }

    /// The listed shares the rows were built from (MAP-SRC): what a
    /// [`RowKind::Share`] indexes.
    pub fn shares(&self) -> &[hexe_core::rtree::Root] {
        self.built
            .extras
            .as_ref()
            .map_or(&[], |x| x.shares.as_slice())
    }

    /// Visible rows.
    pub fn rows(&self) -> &[Row] {
        &self.built.rows
    }

    /// Rows with a medium or worse badge (the minimap).
    pub fn badges(&self) -> &[(usize, Severity)] {
        &self.built.badges
    }

    /// Index of the selected row.
    pub fn selected(&self) -> Option<usize> {
        self.sel
    }

    /// The selected row.
    pub fn selected_row(&self) -> Option<&Row> {
        self.sel.and_then(|i| self.built.rows.get(i))
    }

    /// First visible row.
    pub fn offset(&self) -> usize {
        self.offset
    }

    /// Width of the `Req` column (3, or 4 once a host reaches 1 000).
    pub fn req_width(&self) -> u16 {
        self.built.req_w.max(3)
    }

    /// The top-level rows (hosts and group headers), in order.
    pub fn tops(&self) -> &[usize] {
        &self.built.tops
    }

    /// Services per kind, over every host (no filter applied).
    pub fn kind_counts(&self) -> [u32; Kind::ALL.len()] {
        self.built.kinds
    }

    /// The visited and found paths of the host row `i` belongs to (no
    /// filter applied).
    pub fn seen_counts(&self, i: usize) -> Option<SeenCount> {
        let top = self.top_of(i)?;
        match self.built.rows.get(top)?.kind {
            RowKind::Host(h) => self.built.seen.get(h).copied(),
            _ => None,
        }
    }

    /// The visited and found paths of every host (no filter applied).
    pub fn seen_total(&self) -> SeenCount {
        self.built
            .seen
            .iter()
            .fold(SeenCount::default(), |a, c| SeenCount {
                visited: a.visited.saturating_add(c.visited),
                found: a.found.saturating_add(c.found),
            })
    }

    /// True while the hosts stand on the page and the rows pane lists one
    /// host.
    pub fn host_only(&self) -> bool {
        self.host_only
    }

    /// Puts the hosts on the page (`on`) or back into the rows; true if
    /// that changed.
    pub fn set_host_only(&mut self, on: bool) -> bool {
        if self.host_only == on {
            return false;
        }
        self.host_only = on;
        self.clamp();
        true
    }

    /// The top-level row at or above row `i`.
    pub fn top_of(&self, i: usize) -> Option<usize> {
        let tops = &self.built.tops;
        let at = tops.partition_point(|t| *t <= i);
        at.checked_sub(1).and_then(|k| tops.get(k).copied())
    }

    /// The top-level row the selection belongs to (the shown host).
    pub fn shown_top(&self) -> Option<usize> {
        self.sel.and_then(|s| self.top_of(s))
    }

    /// The rows the rows pane lists, `first..end`: every row, or with the
    /// hosts on the page the rows below the shown host.
    pub fn bounds(&self) -> (usize, usize) {
        let len = self.built.rows.len();
        if !self.host_only {
            return (0, len);
        }
        let Some(top) = self.shown_top() else {
            return (0, 0);
        };
        let tops = &self.built.tops;
        let next = tops
            .get(tops.partition_point(|t| *t <= top))
            .copied()
            // The cap rows after the last host are no host's.
            .unwrap_or_else(|| {
                let caps = self
                    .built
                    .rows
                    .iter()
                    .rev()
                    .take_while(|r| r.depth == 0 && r.key.is_none())
                    .count();
                len - caps
            });
        (top + 1, next.max(top + 1))
    }

    /// True when the selection is a top-level row while the hosts stand on
    /// the page (the keys walk the hosts).
    pub fn on_page(&self) -> bool {
        self.host_only
            && self
                .sel
                .and_then(|s| self.built.rows.get(s))
                .is_some_and(|r| r.depth == 0)
    }

    /// The first top-level row the hosts page shows, for `rows` of room:
    /// kept, moved only as far as the shown host needs.
    pub fn tops_window(&self, rows: usize) -> usize {
        let tops = &self.built.tops;
        if rows == 0 || tops.len() <= rows {
            return 0;
        }
        let mut first = self.tops_offset.min(tops.len() - rows);
        if self.tops_free {
            return first;
        }
        // `tops` ascends: a binary search finds the shown host.
        if let Some(at) = self.shown_top().and_then(|t| tops.binary_search(&t).ok()) {
            if at < first {
                first = at;
            } else if at >= first + rows {
                first = at + 1 - rows;
            }
        }
        first
    }

    /// Remembers the hosts page as the frame drew it: its scroll (the
    /// frame's [`Self::tops_window`]) and the `rows` top-level rows shown
    /// (none while the page is not drawn).
    pub fn note_tops_drawn(&mut self, first: usize, rows: usize) {
        self.tops_offset = first;
        self.tops_drawn = self
            .built
            .tops
            .iter()
            .skip(first)
            .take(rows)
            .map(|i| (*i, self.built.rows.get(*i).and_then(|r| r.key.clone())))
            .collect();
    }

    /// Scrolls the hosts page by `delta` rows of `rows` shown (the wheel);
    /// the selection stays.
    pub fn scroll_tops(&mut self, delta: i32, rows: usize) {
        let max = self.built.tops.len().saturating_sub(rows.max(1));
        let next = i64::try_from(self.tops_offset)
            .unwrap_or(i64::MAX)
            .saturating_add(i64::from(delta));
        self.tops_offset = usize::try_from(next.max(0)).unwrap_or(0).min(max);
        self.tops_free = true;
    }

    /// Hosts the filter hides.
    pub fn hidden_hosts(&self) -> usize {
        self.built.hidden
    }

    /// Hosts in the tree.
    pub fn host_count(&self) -> usize {
        self.built.join.tree.hosts.len()
    }

    /// The extras could not be read (`scan data unavailable`).
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The scanned services the Map's filter shows, collapsed hosts
    /// included, in tree order (ST0.d); `None` until the picture on screen
    /// was built with `filter` (a newer filter's build is on its way).
    pub fn shown_services(&self, filter: &TreeFilter) -> Option<&[ServiceId]> {
        (self.built.built && self.built.filter == *filter).then_some(self.built.shown.as_slice())
    }

    /// The tree has been built once.
    pub fn loaded(&self) -> bool {
        self.built.built
    }

    /// Never built, and no build is in flight or due: the first show asks.
    pub fn unasked(&self) -> bool {
        !self.built.built && self.job.is_none() && self.due.is_none()
    }

    /// A build has run longer than [`SLOW_AFTER`] (`updating…`).
    pub fn updating(&self) -> bool {
        self.slow
    }

    /// A build is in flight.
    #[cfg(test)]
    pub fn building(&self) -> bool {
        self.job.is_some()
    }

    /// When [`Surface::tick`] wants to run.
    pub fn deadline(&self) -> Option<Instant> {
        let slow = self
            .job
            .filter(|_| !self.slow)
            .map(|(_, since)| since + SLOW_AFTER);
        [self.due, self.findings_due, slow]
            .into_iter()
            .flatten()
            .min()
    }

    // ---- extras ------------------------------------------------------------

    /// Asks for the extras (once in flight at a time).
    pub fn request_extras(&mut self, api: Option<&dyn super::TargetApi>) {
        if let (None, Some(a)) = (self.pending, api) {
            self.pending = Some(a.surface_extras());
            self.asked = true;
        }
    }

    /// Asks for the extras the first time the lens shows the tree, and
    /// again once they went stale ([`Self::extras_stale`]).
    pub fn want_extras(&mut self, api: Option<&dyn super::TargetApi>) {
        if !self.asked {
            self.request_extras(api);
        }
    }

    /// The extras are out of date (QA-2220: an import, a finished job,
    /// a findings change): the next [`Self::want_extras`] asks again, also
    /// when a read is in flight (it may have started before the change).
    pub fn extras_stale(&mut self) {
        self.asked = false;
    }

    /// Sets the extras as if the engine answered (tests).
    #[cfg(test)]
    pub fn set_extras(&mut self, x: Arc<SurfaceExtras>) {
        self.pending = Some(0);
        let _ = self.on_extras(0, &Ok(x));
    }

    /// Findings changed: the owners are read again after
    /// [`FINDINGS_DEBOUNCE`].
    pub fn findings_changed(&mut self, now: Instant) {
        if self.findings_due.is_none() {
            self.findings_due = Some(now + FINDINGS_DEBOUNCE);
        }
    }

    /// The extras arrived; `None` if they were not ours, else the extras
    /// whose discovered endpoints go into the site map (`None` inside on
    /// an error).
    pub fn on_extras(
        &mut self,
        request: RequestId,
        result: &Result<Arc<SurfaceExtras>, String>,
    ) -> Option<Option<Arc<SurfaceExtras>>> {
        if self.pending != Some(request) {
            return None;
        }
        self.pending = None;
        match result {
            Ok(x) => {
                self.error = None;
                self.extras = Some(Arc::clone(x));
                self.extras_gen += 1;
                Some(Some(Arc::clone(x)))
            }
            Err(e) => {
                self.error = Some(e.clone());
                Some(None)
            }
        }
    }

    /// Runs the debounced extras read and notes a slow build; true if the
    /// rows should be rebuilt now.
    pub fn tick(&mut self, now: Instant, api: Option<&dyn super::TargetApi>) -> bool {
        if self.findings_due.is_some_and(|d| d <= now) {
            self.findings_due = None;
            self.extras_stale();
            self.want_extras(api);
        }
        if let Some((_, since)) = self.job {
            if now.saturating_duration_since(since) >= SLOW_AFTER {
                self.slow = true;
            }
        }
        self.due.is_some_and(|d| d <= now)
    }

    /// A live insert: the rows are rebuilt within [`ROWS_DEBOUNCE`], or
    /// later when the last build was costly (up to [`ROWS_DEBOUNCE_MAX`]).
    pub fn touch(&mut self, now: Instant) {
        if self.due.is_none() {
            let wait = self
                .last_cost
                .saturating_mul(4)
                .clamp(ROWS_DEBOUNCE, ROWS_DEBOUNCE_MAX);
            self.due = Some(now + wait);
        }
    }

    /// Wants a build at the next tick (no engine at hand to send it).
    pub fn mark_stale(&mut self, now: Instant) {
        if self.due.is_none_or(|d| d > now) {
            self.due = Some(now);
        }
    }

    // ---- building ------------------------------------------------------------

    /// A build of `snap` with the current expansion (and the first open's
    /// seeding, once).
    pub fn job(&mut self, snap: Snapshot) -> SurfaceJob {
        self.job_with(snap, Extra::Rows)
    }

    fn job_with(&mut self, snap: Snapshot, extra: Extra) -> SurfaceJob {
        self.due = None;
        let extra = match extra {
            Extra::Rows
                if !self.seeded && (!snap.map.roots().is_empty() || !snap.assets.0.is_empty()) =>
            {
                Extra::Seed
            }
            other => other,
        };
        let (hosts, services) = snap.assets;
        SurfaceJob {
            map: snap.map,
            hosts,
            services,
            scope: snap.scope,
            scope_gen: snap.scope_gen,
            filter: snap.filter,
            source: Source {
                map: snap.map_gen,
                assets: snap.assets_gen,
                extras: self.extras_gen,
            },
            extras: self.extras.clone(),
            prev: Arc::clone(&self.built.join),
            expanded: Arc::clone(&self.expanded),
            collapsed: Arc::clone(&self.collapsed),
            changes: self.changes.clone(),
            extra,
            retired: std::mem::take(&mut self.retired),
        }
    }

    /// The job `request` was sent for it (the newer supersedes any in
    /// flight: only its answer lands).
    pub fn sent(&mut self, request: RequestId, now: Instant) {
        // The slow mark stays while builds keep superseding each other.
        let since = self.job.map_or(now, |(_, s)| s);
        self.job = Some((request, since));
    }

    /// A build answered; `None` if it was not the one in flight.
    pub fn on_built(&mut self, request: RequestId, built: Arc<Built>) -> Option<Landed> {
        if self.job.map(|(id, _)| id) != Some(request) {
            return None;
        }
        self.job = None;
        Some(self.land(built))
    }

    /// A build failed (it panicked): the old picture stays.
    pub fn on_build_failed(&mut self, request: RequestId) {
        if self.job.map(|(id, _)| id) == Some(request) {
            self.job = None;
            self.slow = false;
        }
    }

    /// Runs `job` here (no engine) and lands it.
    pub fn build_inline(&mut self, job: SurfaceJob) -> Landed {
        self.job = None;
        match job.run(&BuildCancel::new()) {
            Some(b) => self.land(Arc::new(b)),
            None => Landed::default(),
        }
    }

    /// Puts `built` on screen: O(1) apart from the selection's key lookup
    /// (and, when the user changed the expansion while it ran, merging the
    /// sets it brings).
    fn land(&mut self, built: Arc<Built>) -> Landed {
        self.slow = false;
        self.last_cost = built.cost;
        if let Some((e, c)) = &built.sets {
            // The changes it applied are in its sets; later ones (none
            // while it was the newest build) stay logged.
            self.expanded = Arc::clone(e);
            self.collapsed = Arc::clone(c);
            let n = built.applied.min(self.changes.len());
            self.changes.drain(..n);
        }
        self.seeded |= built.seeded;
        if self.selected.is_none() {
            if let Some(k) = &built.seed_select {
                self.selected = Some(k.clone());
                self.offset = 0;
            }
        }
        let old_sel = self.sel;
        let old = std::mem::replace(&mut self.built, built);
        self.sel = self.find(old_sel, &old);
        self.selected = self
            .sel
            .and_then(|i| self.built.rows.get(i))
            .and_then(|r| r.key.clone());
        self.clamp();
        let expand_all = self.built.expand_all.filter(|_| self.expanding_all);
        if self.built.expand_all.is_some() {
            self.expanding_all = false;
        }
        Landed {
            expand_all,
            old: Some(old),
        }
    }

    /// The selection in the new picture: its key, else the nearest row
    /// above it in the old picture that is still there (QA-2210), else the
    /// first row.
    fn find(&self, old_sel: Option<usize>, old: &Built) -> Option<usize> {
        let rows = &self.built.rows;
        if rows.is_empty() {
            return None;
        }
        if let Some(i) = self.selected.as_ref().and_then(|k| self.built.index.get(k)) {
            return Some(*i);
        }
        let from = old_sel.or_else(|| {
            self.selected
                .as_ref()
                .and_then(|k| old.index.get(k).copied())
        });
        if let Some(from) = from {
            let above = (0..from)
                .rev()
                .take(NEAREST_LOOKBACK)
                .filter_map(|j| old.rows.get(j).and_then(|r| r.key.as_ref()))
                .find_map(|k| self.built.index.get(k).copied());
            if above.is_some() {
                return above;
            }
            if self.selected.is_some() {
                return Some(from.min(rows.len() - 1));
            }
        }
        Some(0)
    }

    /// Retires a picture to drop with the next job (no engine to drop it).
    pub fn retire(&mut self, old: Arc<Built>) {
        if self.retired.len() < 4 {
            self.retired.push(old);
        }
    }

    /// Records the number of visible rows; true if it changed.
    pub fn set_view_rows(&mut self, rows: u16) -> bool {
        if rows == self.view_rows {
            return false;
        }
        self.view_rows = rows;
        self.clamp();
        true
    }

    /// Remembers the keys of the rows the frame drew (O(visible rows), and
    /// only when the picture or the scroll changed).
    pub fn note_drawn(&mut self) {
        let at = (Arc::as_ptr(&self.built) as usize, self.offset);
        if self.drawn_for == Some(at) && self.drawn.1.len() == self.page() {
            return;
        }
        self.drawn_for = Some(at);
        self.drawn = (
            self.offset,
            self.built
                .rows
                .iter()
                .skip(self.offset)
                .take(self.page())
                .map(|r| r.key.clone())
                .collect(),
        );
    }

    /// Row `i` of the last frame drawn, in the picture now on screen
    /// (QA-2210: a click never reads a row index of an older picture).
    pub fn drawn_row(&self, i: usize) -> Option<usize> {
        // A row of the hosts page.
        if let Some((_, key)) = self.tops_drawn.iter().find(|(at, _)| *at == i) {
            return key.as_ref().and_then(|k| self.built.index.get(k).copied());
        }
        let (off, keys) = &self.drawn;
        match i.checked_sub(*off).and_then(|k| keys.get(k)) {
            Some(Some(k)) => self.built.index.get(k).copied(),
            // A cap row (no key): only while the same picture is shown.
            Some(None)
                if self.drawn_for.map(|d| d.0) == Some(Arc::as_ptr(&self.built) as usize) =>
            {
                Some(i)
            }
            Some(None) => None,
            None if self.drawn.1.is_empty() => Some(i),
            None => None,
        }
    }

    fn page(&self) -> usize {
        usize::from(self.view_rows.max(1))
    }

    fn clamp(&mut self) {
        let (lo, hi) = self.bounds();
        let max = hi.saturating_sub(self.page()).max(lo);
        self.offset = self.offset.clamp(lo, max);
        // The selection is kept in view while it is one of the listed
        // rows (a host on the page is not).
        if let Some(s) = self.sel.filter(|s| (lo..hi).contains(s)) {
            if s < self.offset {
                self.offset = s;
            } else if s >= self.offset + self.page() {
                self.offset = s + 1 - self.page();
            }
        }
    }

    // ---- selection and expansion -----------------------------------------

    /// Selects row `i` (clamped).
    pub fn select(&mut self, i: usize) {
        let Some(last) = self.built.rows.len().checked_sub(1) else {
            return;
        };
        let i = i.min(last);
        self.sel = Some(i);
        self.tops_free = false;
        self.selected = self.built.rows.get(i).and_then(|r| r.key.clone());
        self.clamp();
    }

    /// Moves by `delta` rows. With the hosts on the page: from host to
    /// host while a host is selected, and inside the shown host's rows
    /// while one of them is.
    pub fn move_by(&mut self, delta: i64) {
        if self.host_only {
            self.move_scoped(delta);
            return;
        }
        let i = match self.sel {
            Some(s) => {
                let s = i64::try_from(s).unwrap_or(i64::MAX);
                usize::try_from(s.saturating_add(delta).max(0)).unwrap_or(0)
            }
            None if delta < 0 => self.built.rows.len().saturating_sub(1),
            None => 0,
        };
        self.select(i);
    }

    /// `at + delta` inside `0..len`.
    fn step(at: usize, delta: i64, len: usize) -> usize {
        let at = i64::try_from(at).unwrap_or(i64::MAX);
        let last = i64::try_from(len.saturating_sub(1)).unwrap_or(i64::MAX);
        usize::try_from(at.saturating_add(delta).clamp(0, last)).unwrap_or(0)
    }

    /// Inside the shown host's rows (a host selected on the page stays).
    fn move_scoped(&mut self, delta: i64) {
        let (lo, hi) = self.bounds();
        match self.sel {
            Some(sel) if (lo..hi).contains(&sel) => {
                self.select(lo + Self::step(sel - lo, delta, hi - lo));
            }
            // The host itself is selected (it stands on the page): down
            // goes into its rows.
            Some(_) if delta > 0 && hi > lo => {
                self.select(lo + Self::step(0, delta - 1, hi - lo));
            }
            _ => {}
        }
    }

    /// Moves by `delta` top-level rows from the shown host (the hosts
    /// page's keys): selects that host or group header.
    pub fn move_tops(&mut self, delta: i64) {
        let tops = &self.built.tops;
        if tops.is_empty() {
            return;
        }
        let pick = match self.shown_top() {
            Some(top) => {
                let at = tops.partition_point(|t| *t < top);
                tops.get(Self::step(at, delta, tops.len())).copied()
            }
            None => tops.first().copied(),
        };
        if let Some(i) = pick {
            self.select(i);
        }
    }

    /// Opens the shown host (its rows are what the rows pane lists); true:
    /// build again.
    pub fn expand_top(&mut self) -> bool {
        let Some(row) = self.shown_top().and_then(|i| self.built.rows.get(i)) else {
            return false;
        };
        if !row.has_children || row.expanded {
            return false;
        }
        match row.key.clone() {
            Some(k) => {
                self.set_expanded(&k, true);
                true
            }
            None => false,
        }
    }

    /// Selects the first (`end` false) or the last row the rows pane
    /// lists.
    pub fn select_end(&mut self, end: bool) {
        let (lo, hi) = self.bounds();
        if hi > lo {
            self.select(if end { hi - 1 } else { lo });
        }
    }

    /// Moves by a page.
    pub fn page_by(&mut self, pages: i64) {
        let page = i64::try_from(self.page()).unwrap_or(1);
        self.move_by(pages.saturating_mul(page));
    }

    /// Scrolls the viewport (the wheel) without moving the selection.
    pub fn scroll_by(&mut self, delta: i32) {
        let (lo, hi) = self.bounds();
        let max = hi.saturating_sub(self.page()).max(lo);
        let next = i64::try_from(self.offset)
            .unwrap_or(i64::MAX)
            .saturating_add(i64::from(delta));
        self.offset = usize::try_from(next.max(0)).unwrap_or(0).clamp(lo, max);
    }

    /// Scrolls so row `row` sits mid-view, the selection unchanged (a
    /// minimap click).
    pub fn scroll_to(&mut self, row: u64) {
        let row = usize::try_from(row).unwrap_or(usize::MAX);
        let half = self.page() / 2;
        let (lo, hi) = self.bounds();
        let max = hi.saturating_sub(self.page()).max(lo);
        self.offset = row.saturating_sub(half).clamp(lo, max);
    }

    fn set_expanded(&mut self, key: &SKey, on: bool) {
        self.changes.push(Change::Set(key.clone(), on));
    }

    /// Right: expands the selected row (true: build again), or goes to its
    /// first child.
    pub fn expand(&mut self) -> bool {
        let Some(row) = self.selected_row().cloned() else {
            return false;
        };
        if !row.has_children {
            return false;
        }
        if row.expanded {
            // Its first child (with the hosts on the page: from the host
            // into its rows).
            if let Some(i) = self.sel {
                self.select(i + 1);
            }
            false
        } else if let Some(k) = &row.key {
            self.set_expanded(k, true);
            true
        } else {
            false
        }
    }

    /// Left: collapses the selected row (true: build again), or goes to its
    /// parent.
    pub fn collapse(&mut self) -> bool {
        // QA-2264: a collapse asked for before the first open landed wins
        // over it: no seeding, and a plain build supersedes the seeding one
        // (else the first open expanded the host right after the collapse).
        if !self.seeded && self.sel.is_none() {
            self.seeded = true;
            return true;
        }
        let Some(i) = self.sel else { return false };
        let Some(row) = self.built.rows.get(i).cloned() else {
            return false;
        };
        if row.expanded {
            if let Some(k) = &row.key {
                self.set_expanded(k, false);
            }
            return true;
        }
        // The parent: the nearest row above with a smaller depth.
        if let Some(p) = (0..i)
            .rev()
            .find(|j| self.built.rows.get(*j).is_some_and(|r| r.depth < row.depth))
        {
            self.select(p);
        }
        false
    }

    /// Selects row `i` and expands or collapses it (the arrow, a double
    /// click); true: build again.
    pub fn toggle(&mut self, i: usize) -> bool {
        self.select(i);
        let Some(row) = self.selected_row().cloned() else {
            return false;
        };
        if !row.has_children {
            return false;
        }
        if let Some(k) = &row.key {
            self.set_expanded(k, !row.expanded);
            return true;
        }
        false
    }

    /// An expand-all job for the selected row (`None` when nothing is
    /// selected or nothing is below it).
    pub fn expand_all_job(&mut self, snap: Snapshot) -> Option<SurfaceJob> {
        let row = self.selected_row()?;
        if !row.has_children {
            return None;
        }
        let key = row.key.clone()?;
        self.expanding_all = true;
        Some(self.job_with(snap, Extra::ExpandAll(key)))
    }

    // ---- the card (U9) -------------------------------------------------------

    /// The tree key of the host a traffic name, address or validated name
    /// belongs to (a card's drill into a host).
    pub fn host_key_named(&self, name: &str) -> Option<SKey> {
        let tree = self.tree();
        let hi = tree.host_of(name).or_else(|| {
            tree.hosts.iter().position(|h| {
                h.label.eq_ignore_ascii_case(name)
                    || h.addresses.iter().any(|a| a.eq_ignore_ascii_case(name))
                    || h.traffic.iter().any(|t| t.eq_ignore_ascii_case(name))
            })
        })?;
        tree.hosts.get(hi).map(host_key)
    }

    /// True when the built rows hold `key`.
    pub fn has_row(&self, key: &SKey) -> bool {
        self.built.index.contains_key(key)
    }

    /// Selects `key` in the tree (a card's drill into a node in it): its
    /// ancestors open, the row is selected once the rows hold it. True when
    /// the rows must be built again (an ancestor opened).
    pub fn reveal(&mut self, key: SKey) -> bool {
        if let Some(i) = self.built.index.get(&key).copied() {
            self.select(i);
            return false;
        }
        let host = SKey {
            host: key.host.clone(),
            port: None,
            path: None,
            method: None,
        };
        let mut rebuild = false;
        if key.port.is_some() {
            self.set_expanded(&host, true);
            rebuild = true;
        }
        if let (Some(port), Some(_)) = (key.port, key.path.as_ref()) {
            self.set_expanded(
                &SKey {
                    host: key.host.clone(),
                    port: Some(port),
                    path: None,
                    method: None,
                },
                true,
            );
        }
        self.selected = Some(key);
        self.sel = None;
        rebuild
    }

    /// [`Self::reveal`] for a path row below folders: every folder above
    /// it opens too. True: the rows must be built again.
    pub fn reveal_deep(&mut self, key: SKey) -> bool {
        if self.built.index.contains_key(&key) {
            return self.reveal(key);
        }
        if let (Some(port), Some(path)) = (key.port, key.path.clone()) {
            let mut at = 0;
            while let Some(i) = path.get(at + 1..).and_then(|r| r.find('/')) {
                let end = at + 1 + i;
                let folder = SKey {
                    host: key.host.clone(),
                    port: Some(port),
                    path: path.get(..end).map(str::to_owned),
                    method: None,
                };
                self.set_expanded(&folder, true);
                at = end;
            }
        }
        self.reveal(key);
        true
    }

    /// The requests and the worst finding of each service of host `hi`, as
    /// the tree counts them (the card never recounts, `map.md` §7.4).
    pub fn service_counts(
        &self,
        hi: usize,
        map: &SiteMap,
    ) -> HashMap<u16, (Option<u64>, Option<Severity>)> {
        let tree = self.tree();
        let Some(h) = tree.hosts.get(hi) else {
            return HashMap::new();
        };
        h.services
            .iter()
            .map(|s| {
                let (n, _) = svc_total(s, map);
                let sev = tree.severity_below(&SevKey {
                    host: hi,
                    port: Some(s.port),
                    path: None,
                });
                (s.port, ((n > 0).then_some(n), sev))
            })
            .collect()
    }

    /// Collapses everything; the selection moves to its host.
    pub fn collapse_all(&mut self) {
        let host = self.selected.as_ref().map(|k| SKey {
            host: k.host.clone(),
            port: None,
            path: None,
            method: None,
        });
        self.changes.push(Change::CollapseAll);
        if host.is_some() {
            self.selected = host;
        }
    }
}

fn host_key(h: &surface::SurfaceHost) -> SKey {
    SKey {
        host: h.key.clone(),
        port: None,
        path: None,
        method: None,
    }
}

fn svc_key(h: &surface::SurfaceHost, s: &surface::SurfaceService) -> SKey {
    SKey {
        host: h.key.clone(),
        port: Some(s.port),
        path: None,
        method: None,
    }
}

/// Requests and bar counts of a host: the sum of its origins' roots.
fn host_total(h: &surface::SurfaceHost, map: &SiteMap) -> (u64, [u32; 6]) {
    let mut n = 0u64;
    let mut c = [0u32; 6];
    for s in &h.services {
        let (a, b) = svc_total(s, map);
        n = n.saturating_add(a);
        for (x, y) in c.iter_mut().zip(b) {
            *x = x.saturating_add(y);
        }
    }
    (n, c)
}

fn svc_total(s: &surface::SurfaceService, map: &SiteMap) -> (u64, [u32; 6]) {
    let mut n = 0u64;
    let mut c = [0u32; 6];
    for o in &s.origins {
        if let Some(r) = map.locate(o, "").and_then(|id| map.node(id)) {
            n = n.saturating_add(r.stats.requests);
            for (x, y) in c.iter_mut().zip(r.stats.status_counts) {
                *x = x.saturating_add(y);
            }
        }
    }
    (n, c)
}

#[cfg(test)]
thread_local! {
    /// Host scope readings ([`host_mark`]) made on this thread (tests:
    /// QA-2200's budget counts readings instead of timing a rebuild).
    static SCOPE_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many host scope readings this thread has made.
#[cfg(test)]
pub(super) fn scope_reads() -> usize {
    SCOPE_READS.with(std::cell::Cell::get)
}

/// The tools' reading of a host's scope (`map.md` G8, decision 2).
fn host_mark(
    h: &surface::SurfaceHost,
    asset_at: &HashMap<HostId, usize>,
    inp: &Inputs<'_>,
) -> Mark {
    #[cfg(test)]
    SCOPE_READS.with(|n| n.set(n.get() + 1));
    let asset = h
        .asset
        .and_then(|id| asset_at.get(&id))
        .and_then(|i| inp.hosts.get(*i))
        .filter(|x| Some(x.id) == h.asset);
    let status = match asset {
        Some(asset) => svc_text::host_scope(asset, inp.scope),
        None => inp.scope.target_status(&h.label),
    };
    Mark::of(status)
}

/// The escaped text of an untrusted label, cut to [`MAX_LABEL_CHARS`].
pub(super) fn clean(s: &str) -> String {
    let short: String = s.chars().take(MAX_LABEL_CHARS).collect();
    columns::clean(&short)
}

/// Characters that read as `/` (QA-2214): drawn as `\u{…}` in a path
/// segment, so one segment never looks like two.
fn slash_like(c: char) -> bool {
    matches!(
        c,
        '\u{2215}' | '\u{2044}' | '\u{FF0F}' | '\u{29F8}' | '\u{1735}' | '\u{2571}' | '\u{3033}'
    )
}

/// A path segment's escaped label: [`clean`], slash look-alikes escaped.
fn clean_segment(s: &str) -> String {
    let c = clean(s);
    if !c.chars().any(slash_like) {
        return c;
    }
    let mut out = String::with_capacity(c.len() + 8);
    for ch in c.chars() {
        if slash_like(ch) {
            out.push_str(&format!("\\u{{{:x}}}", u32::from(ch)));
        } else {
            out.push(ch);
        }
    }
    out
}

/// A service's label: `443 https`, `53/udp dns`.
/// The one fact of a scanned service worth a line in the Map (MAP-E2):
/// what an nmap script said (SMB signing, an open Redis, SMTP `VRFY`), or
/// the page title a script read. Nothing is requested for it.
fn svc_fact(a: &Service) -> Option<String> {
    for sc in &a.scripts {
        let out = sc.output.to_ascii_lowercase();
        let fact = match sc.id.as_str() {
            "smb2-security-mode" | "smb-security-mode" if out.contains("not required") => {
                "signing not required"
            }
            "smb2-security-mode" | "smb-security-mode" => "signing required",
            "redis-info" if out.contains("no authentication") => "no authentication",
            "smtp-commands" if out.contains("vrfy") => "VRFY allowed",
            _ => continue,
        };
        return Some(fact.to_owned());
    }
    let title = a.scripts.iter().find(|sc| sc.id == "http-title")?;
    let line = title.output.lines().next().unwrap_or("").trim();
    if line.is_empty() {
        return None;
    }
    let mut text: String = clean(line).chars().take(40).collect();
    if line.chars().count() > 40 {
        text.push('…');
    }
    Some(format!("\u{201c}{text}\u{201d}"))
}

/// A service as the Map names it (MAP-E2): what it is, then its port
/// (`smb 445`, `http 8080`, `53/udp`); nmap's `microsoft-ds` and
/// `ms-wbt-server` by the names testers use.
pub fn svc_title(s: &surface::SurfaceService) -> String {
    let port = match s.proto {
        Proto::Tcp => s.port.to_string(),
        p => format!("{}/{p}", s.port),
    };
    match s.name.as_deref() {
        Some("microsoft-ds") => format!("smb {port}"),
        Some("ms-wbt-server") => format!("rdp {port}"),
        Some(n) => format!("{} {port}", clean(n)),
        None => port,
    }
}

fn svc_label(s: &surface::SurfaceService) -> String {
    let port = match s.proto {
        Proto::Tcp => s.port.to_string(),
        p => format!("{}/{p}", s.port),
    };
    match &s.name {
        Some(n) => format!("{port} {}", clean(n)),
        None => port,
    }
}

/// Lower-cased words of the filter, and the `name:` / `service:` prefixes.
fn needle(text: &str) -> (Vec<String>, Vec<String>) {
    let mut words = Vec::new();
    let mut names = Vec::new();
    for w in text.split_whitespace() {
        let w = w.to_lowercase();
        match w.split_once(':') {
            Some(("name" | "service", v)) if !v.is_empty() => names.push(v.to_owned()),
            _ => words.push(w),
        }
    }
    (words, names)
}

fn all_in(hay: &str, words: &[String]) -> bool {
    !words.is_empty() && words.iter().all(|w| hay.contains(w.as_str()))
}

/// One path item under a service: the nodes of its origins (QA-2208).
type Group = Vec<(usize, NodeId)>;

/// Groups `items` (origin index, node) by label and bareness: the same
/// path on two origins is one item. Sorted as the site map sorts one
/// origin's children (rooted first, labels in natural order), so the paths
/// of several origins read as one list (QA-2224).
fn group(map: &SiteMap, items: impl IntoIterator<Item = (usize, NodeId)>) -> Vec<Group> {
    let mut out: Vec<Group> = Vec::new();
    let mut origins: Vec<usize> = Vec::new();
    let mut at: HashMap<(bool, &str), usize> = HashMap::new();
    for (oi, id) in items {
        if !origins.contains(&oi) && origins.len() < 2 {
            origins.push(oi);
        }
        let Some(n) = map.node(id) else { continue };
        match at.get(&(n.is_bare(), n.label())) {
            Some(i) => {
                if let Some(g) = out.get_mut(*i) {
                    g.push((oi, id));
                }
            }
            None => {
                at.insert((n.is_bare(), n.label()), out.len());
                out.push(vec![(oi, id)]);
            }
        }
    }
    // One origin's children are already in order; only a merge sorts.
    if origins.len() > 1 {
        let mut keyed: Vec<((bool, &str), Group)> = out
            .into_iter()
            .map(|g| {
                let k = g
                    .first()
                    .and_then(|(_, id)| map.node(*id))
                    .map_or((false, ""), |n| (n.is_bare(), n.label()));
                (k, g)
            })
            .collect();
        keyed.sort_by(|(a, _), (b, _)| {
            a.0.cmp(&b.0)
                .then_with(|| hexe_core::assets::natural_cmp(a.1, b.1))
        });
        out = keyed.into_iter().map(|(_, g)| g).collect();
    }
    out
}

/// The stats of a group summed over its nodes.
fn merged(map: &SiteMap, g: &[(usize, NodeId)]) -> NodeStats {
    let mut out = NodeStats::default();
    let mut methods = hexe_core::sitemap::MethodSet::default();
    let mut params: Vec<String> = Vec::new();
    for (_, id) in g {
        let Some(n) = map.node(*id) else { continue };
        let s = &n.stats;
        out.requests = out.requests.saturating_add(s.requests);
        out.own = out.own.saturating_add(s.own);
        out.not_found = out.not_found.saturating_add(s.not_found);
        out.static_rows = out.static_rows.saturating_add(s.static_rows);
        for (a, b) in out.status_counts.iter_mut().zip(s.status_counts) {
            *a = a.saturating_add(b);
        }
        methods = methods.union(s.methods);
        out.by_method.merge(&s.by_method);
        out.params_truncated |= s.params_truncated;
        for p in &s.params {
            if !params.contains(p) {
                params.push(p.clone());
            }
        }
    }
    params.sort();
    if params.len() > hexe_core::sitemap::MAX_PARAMS {
        params.truncate(hexe_core::sitemap::MAX_PARAMS);
        out.params_truncated = true;
    }
    out.params = params;
    out.methods = methods;
    out
}

/// What one build produced.
struct Out {
    rows: Vec<Row>,
    hidden: usize,
    max_total: u64,
    shown: Vec<ServiceId>,
}

/// Builds the rows of one build.
struct Builder<'a> {
    j: &'a Join,
    inp: &'a Inputs<'a>,
    expanded: &'a HashSet<SKey>,
    collapsed: &'a HashSet<SKey>,
    cancel: &'a BuildCancel,
    cancelled: bool,
    polls: usize,
    rows: Vec<Row>,
    marks: bool,
    plain_words: Vec<String>,
    names: Vec<String>,
    /// Per map node: passes the chips.
    chip_ok: Option<Vec<bool>>,
    /// Per map node: matches the text.
    hit: Option<Vec<bool>>,
    /// Per map node: a match below it.
    below: Option<Vec<bool>>,
    full: bool,
    /// The scanned services the filter shows (ST0.d).
    shown: Vec<ServiceId>,
}

impl<'a> Builder<'a> {
    fn new(
        j: &'a Join,
        inp: &'a Inputs<'a>,
        expanded: &'a HashSet<SKey>,
        collapsed: &'a HashSet<SKey>,
        cancel: &'a BuildCancel,
    ) -> Self {
        let (plain_words, names) = needle(&inp.filter.text);
        Self {
            j,
            inp,
            expanded,
            collapsed,
            cancel,
            cancelled: false,
            polls: 0,
            rows: Vec::new(),
            marks: !inp.scope.is_empty(),
            plain_words,
            names,
            chip_ok: None,
            hit: None,
            below: None,
            full: false,
            shown: Vec::new(),
        }
    }

    fn texting(&self) -> bool {
        !self.plain_words.is_empty() || !self.names.is_empty()
    }

    /// True once cancelled (looked at every [`CANCEL_EVERY`] rows).
    fn stop(&mut self) -> bool {
        self.polls = self.polls.wrapping_add(1);
        if !self.cancelled && self.polls.is_multiple_of(CANCEL_EVERY) {
            self.cancelled = self.cancel.is_cancelled();
        }
        self.cancelled
    }

    /// Per-node chip and text flags over the whole map (parents precede
    /// children in the map, so one forward and one backward pass).
    fn flags(&mut self) {
        let m = self.inp.map;
        let f = self.inp.filter;
        let n = m.len();
        let chips = f.in_scope || f.hide_404 || f.hide_static || f.seen != Seen::All;
        let text = !self.plain_words.is_empty() && self.names.is_empty();
        if !chips && !text {
            return;
        }
        let mut ok = vec![true; n];
        let mut hit = vec![false; n];
        let mut below = vec![false; n];
        // `found`: a node shows when nothing was requested at or below it,
        // or when such a node is below it (the way to it stays).
        let mut found = Vec::new();
        if f.seen == Seen::Found {
            found = vec![false; n];
            let described = self.j.described_nodes(m);
            for i in (0..n).rev() {
                let Some(node) = u32::try_from(i).ok().and_then(|i| m.node(NodeId(i))) else {
                    continue;
                };
                let own = !node.is_origin() && (node.stats.requests == 0 || described.contains(&i));
                let lit = own || found.get(i).copied().unwrap_or(false);
                if let Some(slot) = found.get_mut(i) {
                    *slot = lit;
                }
                if let (true, Some(p)) = (lit, node.parent()) {
                    if let Some(slot) = found.get_mut(p.0 as usize) {
                        *slot = true;
                    }
                }
            }
        }
        for i in 0..n {
            if i.is_multiple_of(CANCEL_EVERY * 16) && self.cancel.is_cancelled() {
                self.cancelled = true;
                return;
            }
            let Some(node) = u32::try_from(i).ok().and_then(|i| m.node(NodeId(i))) else {
                continue;
            };
            let parent = node.parent().map(|p| p.0 as usize);
            let seen = match f.seen {
                Seen::All => true,
                Seen::Visited => node.stats.requests > 0 || node.is_origin(),
                Seen::Found => found.get(i).copied().unwrap_or(false),
            };
            let pass = !(f.in_scope && self.marks && node.scope == ScopeMark::Out)
                && !(f.hide_404 && node.stats.all_not_found())
                && !(f.hide_static && node.stats.all_static())
                && seen;
            let parent_ok = parent.is_none_or(|p| ok.get(p).copied().unwrap_or(true));
            if let Some(o) = ok.get_mut(i) {
                *o = pass && parent_ok;
            }
            if text && !node.is_origin() {
                let hay = path_haystack(node);
                if let Some(h) = hit.get_mut(i) {
                    *h = all_in(&hay, &self.plain_words);
                }
            }
        }
        if text {
            for i in (0..n).rev() {
                let lit =
                    hit.get(i).copied().unwrap_or(false) || below.get(i).copied().unwrap_or(false);
                let parent = u32::try_from(i)
                    .ok()
                    .and_then(|i| m.node(NodeId(i)))
                    .and_then(|n| n.parent());
                if let (true, Some(p)) = (lit, parent) {
                    if let Some(b) = below.get_mut(p.0 as usize) {
                        *b = true;
                    }
                }
            }
            self.hit = Some(hit);
            self.below = Some(below);
        }
        if chips {
            self.chip_ok = Some(ok);
        }
    }

    fn flag(v: &Option<Vec<bool>>, id: NodeId, none: bool) -> bool {
        v.as_ref()
            .map_or(none, |v| v.get(id.0 as usize).copied().unwrap_or(false))
    }

    fn any_flag(v: &Option<Vec<bool>>, g: &[(usize, NodeId)], none: bool) -> bool {
        g.iter().any(|(_, id)| Self::flag(v, *id, none))
    }

    fn build(mut self) -> Option<Out> {
        self.flags();
        if self.cancelled {
            return None;
        }
        let mut hidden = 0usize;
        let mut max_total = 0u64;
        let j = self.j;
        // Playtest H1: two groups once a scanned host has no open port and
        // another host has one (else the list is as it always was: no
        // header for one group).
        let in_group = |g: HostGroup| j.tree.hosts.iter().any(|h| HostGroup::of(h) == g);
        let grouped = in_group(HostGroup::NoOpen) && in_group(HostGroup::Open);
        let passes: &[Option<HostGroup>] = if grouped {
            &[Some(HostGroup::Open), Some(HostGroup::NoOpen)]
        } else {
            &[None]
        };
        for group in passes {
            // The header: open ports shown unless collapsed, the silent
            // hosts collapsed unless opened; a text filter opens both.
            let head = group.map(|g| {
                let key = g.key();
                let open = self.open(&key, g == HostGroup::Open || self.texting());
                let at = self.rows.len();
                let mut row = cap_row(RowKind::Group(g));
                row.key = Some(key);
                row.label = g.title().to_owned();
                row.host = true;
                self.rows.push(row);
                (at, open)
            });
            let mut shown = 0usize;
            for (hi, h) in j.tree.hosts.iter().enumerate() {
                if hi.is_multiple_of(CANCEL_EVERY) && self.cancel.is_cancelled() {
                    return None;
                }
                if group.is_some_and(|g| g != HostGroup::of(h)) {
                    continue;
                }
                let (total, counts) = host_total(h, self.inp.map);
                max_total = max_total.max(total);
                if self.rows.len() >= MAX_ROWS {
                    self.full = true;
                    // Not drawn, but a batch still runs on what it shows.
                    self.note_shown(hi, h);
                    continue;
                }
                let before = self.rows.len();
                if self.host(hi, h, total, counts) {
                    shown += 1;
                    // A collapsed group counts its hosts and draws none.
                    if head.is_some_and(|(_, open)| !open) {
                        self.rows.truncate(before);
                    }
                } else {
                    hidden += 1;
                }
                if self.cancelled {
                    return None;
                }
            }
            if let Some((at, open)) = head {
                if shown == 0 {
                    // Nothing of this group passes the filter: no header.
                    self.rows.truncate(at);
                } else if let Some(r) = self.rows.get_mut(at) {
                    r.has_children = true;
                    r.expanded = open;
                    r.detail = format!("{shown} host{}", if shown == 1 { "" } else { "s" });
                }
            }
        }
        if self.full {
            // The flattened tree's cap (§3.9): `… more · filter to narrow`.
            self.rows.push(cap_row(RowKind::More(0)));
        } else if self.inp.map.is_truncated() {
            self.rows.push(cap_row(RowKind::Full));
        }
        Some(Out {
            rows: self.rows,
            hidden,
            max_total,
            shown: self.shown,
        })
    }

    /// Pushes host `hi` and what is shown below it; false if the filter
    /// hid it.
    fn host(&mut self, hi: usize, h: &surface::SurfaceHost, total: u64, counts: [u32; 6]) -> bool {
        let mark = self.host_mark_of(hi, h);
        if self.inp.filter.in_scope && self.marks && mark == Mark::Out {
            return false;
        }
        let key = host_key(h);
        let host_hit = self.host_hit(h);
        let at = self.rows.len();
        let label = clean(&h.label);
        let sev_key = SevKey {
            host: hi,
            port: None,
            path: None,
        };
        let warn = if h.down {
            Some("down")
        } else if !h.shared_names.is_empty() {
            // QA-2212: a validated name another scanned host also has.
            Some("shared name")
        } else {
            None
        };
        self.rows.push(Row {
            kind: RowKind::Host(hi),
            key: Some(key.clone()),
            depth: 0,
            has_children: false,
            expanded: false,
            label,
            detail: String::new(),
            warn,
            req: (total > 0).then_some(total),
            bar: (total > 0).then(|| surface::bar_counts(counts)),
            sev: None,
            sev_below: false,
            mark: (self.marks).then_some(mark).filter(|m| *m != Mark::Out),
            scope: self.marks.then_some(mark),
            muted: self.marks && matches!(mark, Mark::Out | Mark::Excluded),
            unseen: false,
            host: true,
            at: None,
        });
        let texting = self.texting();
        let (kids, auto) = self.kids(h, host_hit);
        // The kind checklist: a host none of whose services is of a
        // checked kind is not listed.
        let unkinded = self.inp.filter.kinds_off != 0 && kids.is_empty();
        if (texting && !host_hit && kids.is_empty()) || unkinded {
            self.rows.truncate(at);
            return false;
        }
        self.shown.extend(
            kids.iter()
                .filter_map(|(si, _)| h.services.get(*si).and_then(|s| s.asset)),
        );
        let open = self.open(&key, texting && auto);
        let expanded = !kids.is_empty() && open;
        let detail = host_detail(h, expanded);
        let (own, below) = (
            self.j.tree.own_severity(&sev_key),
            self.j.tree.severity_below(&sev_key),
        );
        if let Some(r) = self.rows.get_mut(at) {
            r.has_children = !kids.is_empty();
            r.expanded = expanded;
            r.detail = detail;
            r.sev = if expanded { own } else { below };
            r.sev_below = !expanded && below.is_some() && below != own;
        }
        if expanded {
            for (si, auto_open) in kids {
                if self.rows.len() >= MAX_ROWS {
                    self.full = true;
                    break;
                }
                if self.stop() {
                    return true;
                }
                if let Some(s) = h.services.get(si) {
                    self.service(hi, si, h, s, mark, host_hit, auto_open);
                }
            }
        }
        true
    }

    /// Host `hi`'s scope mark (the tools' reading; `○` for one with
    /// something in scope below it).
    fn host_mark_of(&self, hi: usize, h: &surface::SurfaceHost) -> Mark {
        let mark = if self.marks {
            match self.j.host_marks.get(hi) {
                Some(m) => *m,
                None => host_mark(h, &self.j.asset_at, self.inp),
            }
        } else {
            Mark::Out
        };
        if mark == Mark::Out && self.any_below_in(h) {
            Mark::Partial
        } else {
            mark
        }
    }

    /// True when the text filter matches the host itself (the haystack
    /// only while a text filter is on: one allocation a host per rebuild
    /// otherwise).
    fn host_hit(&self, h: &surface::SurfaceHost) -> bool {
        self.names.is_empty()
            && !self.plain_words.is_empty()
            && all_in(&host_haystack(h), &self.plain_words)
    }

    /// The services shown below `h` (with the filter: those that match,
    /// or all of them under a matching host), each with whether the
    /// filter opens it, and whether the filter opens the host.
    fn kids(&self, h: &surface::SurfaceHost, host_hit: bool) -> (Vec<(usize, bool)>, bool) {
        let texting = self.texting();
        let mut auto = false;
        let mut kids: Vec<(usize, bool)> = Vec::new();
        for (si, s) in h.services.iter().enumerate() {
            if !self.inp.filter.kind_on(Kind::of(s)) {
                continue;
            }
            let (show, auto_open) = self.service_shown(h, s, host_hit);
            if show {
                auto |= auto_open || (texting && !host_hit);
                kids.push((si, auto_open));
            }
        }
        (kids, auto)
    }

    /// Records the scanned services host `hi` shows without drawing it
    /// (past the row cap).
    fn note_shown(&mut self, hi: usize, h: &surface::SurfaceHost) {
        if self.inp.filter.in_scope && self.marks && self.host_mark_of(hi, h) == Mark::Out {
            return;
        }
        let (kids, _) = self.kids(h, self.host_hit(h));
        self.shown.extend(
            kids.iter()
                .filter_map(|(si, _)| h.services.get(*si).and_then(|s| s.asset)),
        );
    }

    /// True when a service or path below `h` is in scope.
    fn any_below_in(&self, h: &surface::SurfaceHost) -> bool {
        if !self.marks {
            return false;
        }
        h.services.iter().any(|s| {
            s.origins.iter().any(|o| {
                self.inp
                    .map
                    .locate(o, "")
                    .and_then(|id| self.inp.map.node(id))
                    .is_some_and(|n| n.scope != ScopeMark::Out)
            })
        })
    }

    /// Whether a service is shown under its host and whether the filter
    /// opens it (a match below).
    fn service_shown(
        &self,
        h: &surface::SurfaceHost,
        s: &surface::SurfaceService,
        host_hit: bool,
    ) -> (bool, bool) {
        if !self.texting() || host_hit {
            return (true, false);
        }
        let hay = svc_haystack(h, s);
        let named = !self.names.is_empty()
            && s.name.as_deref().is_some_and(|n| {
                let n = n.to_lowercase();
                self.names.iter().any(|p| n.starts_with(p.as_str()))
            });
        if named || (self.names.is_empty() && all_in(&hay, &self.plain_words)) {
            return (true, false);
        }
        let below = s.origins.iter().any(|o| {
            self.inp.map.locate(o, "").is_some_and(|id| {
                Self::flag(&self.below, id, false) || Self::flag(&self.hit, id, false)
            })
        });
        // MAP-SRC: or a share listed on it is named.
        let below = below
            || (self.names.is_empty()
                && s.asset.is_some_and(|id| {
                    self.inp.shares.iter().any(|r| {
                        r.service == id && all_in(&r.name.to_lowercase(), &self.plain_words)
                    })
                }));
        (below, below)
    }

    /// Whether `key` shows its children: remembered, or opened by the
    /// filter (`auto`), unless the user closed it while filtering.
    fn open(&self, key: &SKey, auto: bool) -> bool {
        if self.expanded.contains(key) {
            return true;
        }
        auto && !self.collapsed.contains(key)
    }

    #[allow(clippy::too_many_arguments)] // one row's context
    fn service(
        &mut self,
        hi: usize,
        si: usize,
        h: &surface::SurfaceHost,
        s: &surface::SurfaceService,
        host_mark: Mark,
        host_hit: bool,
        auto_open: bool,
    ) {
        let inp = self.inp;
        let (total, counts) = svc_total(s, inp.map);
        // QA-2229 (decision 2): a service reads the tools' scope, and tools
        // target its host, not the port (QA-310), so it is in exactly when
        // its host is; an exclude covering the port still shows `×`. (The
        // proxy's CONNECT reading marked an `http` service under an
        // in-scope host `○`.)
        let mut mark = if self.marks {
            match (inp.scope.connect_status(&h.label, s.port), host_mark) {
                (ScopeStatus::Excluded, _) | (_, Mark::Excluded) => Mark::Excluded,
                (_, Mark::In) => Mark::In,
                _ => Mark::Out,
            }
        } else {
            Mark::Out
        };
        if mark == Mark::Out
            && s.origins.iter().any(|o| {
                inp.map
                    .locate(o, "")
                    .and_then(|id| inp.map.node(id))
                    .is_some_and(|n| n.scope != ScopeMark::Out)
            })
        {
            mark = Mark::Partial;
        }
        let key = svc_key(h, s);
        let sev_key = SevKey {
            host: hi,
            port: Some(s.port),
            path: None,
        };
        let svc_hit = host_hit || !self.texting() || {
            let (shown, auto) = self.service_shown(h, s, false);
            shown && !auto
        };
        // Children: the `/` row (the roots' own rows, merged over the
        // origins) and the roots' children, merged by path (QA-2208).
        let roots: Group = s
            .origins
            .iter()
            .enumerate()
            .filter_map(|(oi, o)| inp.map.locate(o, "").map(|r| (oi, r)))
            .collect();
        let root_stats = merged(inp.map, &roots);
        let root_shown =
            Self::any_flag(&self.chip_ok, &roots, true) && (!self.texting() || svc_hit);
        let show_root = root_stats.own > 0 && root_shown && inp.filter.seen != Seen::Found;
        let below: Vec<(usize, NodeId)> = roots
            .iter()
            .flat_map(|(oi, r)| {
                inp.map
                    .node(*r)
                    .map(|n| n.children().iter().map(|c| (*oi, *c)).collect::<Vec<_>>())
                    .unwrap_or_default()
            })
            .collect();
        let groups: Vec<Group> = group(inp.map, below)
            .into_iter()
            .filter(|g| self.path_shown(g, svc_hit))
            .collect();
        // MAP-SRC: the shares a tool listed on it, before its paths.
        let shares: Vec<usize> = match s.asset {
            Some(id) if inp.filter.seen != Seen::Visited => inp
                .shares
                .iter()
                .enumerate()
                .filter(|(_, r)| r.service == id)
                .filter(|(_, r)| {
                    svc_hit || {
                        let name = r.name.to_lowercase();
                        self.names.is_empty() && self.plain_words.iter().all(|w| name.contains(w))
                    }
                })
                .map(|(i, _)| i)
                .collect(),
            _ => Vec::new(),
        };
        let n_kids = groups.len() + usize::from(show_root) + shares.len();
        // A service with shares shows them without a press.
        let open = self.open(&key, auto_open || !shares.is_empty());
        let expanded = n_kids > 0 && open;
        let mut parts: Vec<String> = Vec::new();
        let product = [s.product.as_deref(), s.version.as_deref()]
            .into_iter()
            .flatten()
            .map(clean)
            .collect::<Vec<_>>()
            .join(" ");
        // What a script of the scan said about it, first: the one fact
        // worth a look before opening the service.
        if let Some(fact) = s
            .asset
            .and_then(|id| inp.services.iter().find(|a| a.id == id))
            .and_then(svc_fact)
        {
            parts.push(fact);
        }
        if !product.is_empty() {
            parts.push(product);
        }
        if s.http && total == 0 {
            parts.push("not browsed".to_owned());
        }
        if s.not_in_last_scan {
            parts.push("not in last scan".to_owned());
        }
        if !shares.is_empty() {
            let readable = shares
                .iter()
                .filter_map(|i| inp.shares.get(*i))
                .filter(|r| r.access.iter().any(|a| a.read))
                .count();
            let kind = shares
                .first()
                .and_then(|i| inp.shares.get(*i))
                .map_or(hexe_core::rtree::RootKind::SmbShare, |r| r.kind);
            parts.push(format!(
                "{} {} · {readable} readable",
                shares.len(),
                if shares.len() == 1 {
                    kind.noun()
                } else {
                    kind.nouns()
                }
            ));
        }
        let (own, below_sev) = (
            self.j.tree.own_severity(&sev_key),
            self.j.tree.severity_below(&sev_key),
        );
        self.rows.push(Row {
            kind: RowKind::Service(hi, si),
            key: Some(key),
            depth: 1,
            has_children: n_kids > 0,
            expanded,
            label: svc_label(s),
            detail: parts.join(" · "),
            warn: s.filtered().then_some("filtered"),
            req: (total > 0).then_some(total),
            bar: (total > 0).then(|| surface::bar_counts(counts)),
            sev: if expanded { own } else { below_sev },
            sev_below: !expanded && below_sev.is_some() && below_sev != own,
            mark: (self.marks && mark != host_mark).then_some(mark),
            scope: self.marks.then_some(mark),
            muted: self.marks && matches!(mark, Mark::Out | Mark::Excluded),
            unseen: false,
            host: false,
            at: None,
        });
        if !expanded {
            return;
        }
        let ctx = PathCtx {
            host: hi,
            svc: si,
            h,
            s,
            port: s.port,
        };
        for i in shares.into_iter().take(MAX_CHILDREN) {
            let Some(r) = inp.shares.get(i) else { continue };
            self.rows
                .push(share_row(hi, si, i, h, s, r, self.marks.then_some(mark)));
        }
        if show_root {
            self.root_row(&ctx, &roots, &root_stats, mark);
        }
        let total_kids = groups.len();
        for (shown, g) in groups.into_iter().enumerate() {
            if self.rows.len() >= MAX_ROWS {
                self.full = true;
                return;
            }
            if self.stop() {
                return;
            }
            if shown >= MAX_CHILDREN {
                let more = u64::try_from(total_kids - shown).unwrap_or(u64::MAX);
                self.rows.push(cap_row(RowKind::More(more)));
                return;
            }
            self.path(&ctx, g, 2, true, svc_hit, mark);
        }
    }

    /// Whether a path item shows (chips; text: a match at, above or below
    /// one of its nodes).
    fn path_shown(&self, g: &[(usize, NodeId)], inherited: bool) -> bool {
        if !Self::any_flag(&self.chip_ok, g, true) {
            return false;
        }
        if !self.texting() || inherited {
            return true;
        }
        if !self.names.is_empty() {
            return false;
        }
        Self::any_flag(&self.hit, g, false) || Self::any_flag(&self.below, g, false)
    }

    /// The `/` row: requests to the bare root, over the service's origins.
    fn root_row(
        &mut self,
        ctx: &PathCtx<'_>,
        roots: &[(usize, NodeId)],
        stats: &NodeStats,
        parent_mark: Mark,
    ) {
        let Some(&(_, first)) = roots.first() else {
            return;
        };
        let key = SKey {
            host: ctx.h.key.clone(),
            port: Some(ctx.port),
            path: Some(String::new()),
            method: None,
        };
        let site = self.group_site(roots);
        let mark = self.path_mark(ctx, roots, "", site);
        let own_sev = self.j.tree.own_severity(&SevKey {
            host: ctx.host,
            port: Some(ctx.port),
            path: Some(String::new()),
        });
        // The `/` row stands for the roots' own rows: their counts less
        // their children's.
        let mut own = stats.status_counts;
        for (_, r) in roots {
            for c in self.inp.map.node(*r).map_or(&[][..], |n| n.children()) {
                if let Some(cn) = self.inp.map.node(*c) {
                    for (a, b) in own.iter_mut().zip(cn.stats.status_counts) {
                        *a = a.saturating_sub(b);
                    }
                }
            }
        }
        let own_bar = surface::bar_counts(own);
        let own_rows = stats.own;
        let at = self.path_at(ctx, roots, String::new(), stats, false);
        // EG5: the root's own rows under several methods open as any path.
        let methods = self.methods_of(ctx, roots, "", stats);
        let expanded = methods.is_some() && self.open(&key, false);
        let method_at = methods.as_ref().map(|_| (at.clone(), key.clone()));
        self.rows.push(Row {
            kind: RowKind::Path {
                host: ctx.host,
                svc: ctx.svc,
                node: first,
            },
            key: Some(key),
            depth: 2,
            has_children: methods.is_some(),
            expanded,
            label: "/".to_owned(),
            detail: path_detail(stats),
            warn: None,
            req: (own_rows > 0).then_some(own_rows),
            bar: (own_rows > 0 && own_bar.iter().any(|x| *x > 0)).then_some(own_bar),
            sev: own_sev,
            sev_below: false,
            mark: path_mark(self.marks, mark, parent_mark),
            scope: self.marks.then_some(mark),
            muted: self.marks && matches!(mark, Mark::Out | Mark::Excluded),
            unseen: false,
            host: false,
            at: Some(Box::new(at)),
        });
        if let (true, Some(methods), Some((at, key))) = (expanded, methods, method_at) {
            let sev_key = SevKey {
                host: ctx.host,
                port: Some(ctx.port),
                path: Some(String::new()),
            };
            let mc = MethodCtx {
                node: first,
                key: &key,
                sev_key: &sev_key,
                at: &at,
                mark,
                depth: 3,
            };
            self.method_rows(ctx, &mc, methods);
        }
    }

    /// A path's method rows when its own rows used two or more methods
    /// (EG5): its own rows' methods, plus an unseen `GET` when a tool found
    /// the path and no request used `GET` (looked up only then: most leaves
    /// are `GET`). The chips hide a method row as they hide a path: when
    /// every one of its rows is a `404` (`hide:404`) or a static asset
    /// (`hide:static`); an unseen row never is. A method an API description
    /// names is an unseen row too (OPENAPI). `None` when none is left.
    fn methods_of(
        &self,
        ctx: &PathCtx<'_>,
        g: &[(usize, NodeId)],
        path: &str,
        stats: &NodeStats,
    ) -> Option<Vec<MethodRow>> {
        let by = &stats.by_method;
        let mut described: Vec<Method> = Vec::new();
        let mut found = false;
        for (oi, _) in g {
            let Some(o) = ctx.s.origins.get(*oi) else {
                continue;
            };
            if let Some(f) = self.j.discovered(o, path) {
                found |= !f.only_described;
                described.extend(f.described.iter().copied());
            }
        }
        // Without a request only a description tells methods apart.
        if by.len() < 2 && described.is_empty() && (by.is_empty() || !found) {
            return None;
        }
        let mut rows = surface::method_rows(by, found, &described);
        // One method is the path row's own to say, unless that row stands for
        // what was requested below it.
        let hidden = !described.is_empty() && stats.own == 0 && stats.requests > 0;
        if rows.len() < 2 && !hidden {
            return None;
        }
        let f = self.inp.filter;
        rows.retain(|m| !(f.hide_404 && m.all_not_found()) && !(f.hide_static && m.all_static()));
        (!rows.is_empty()).then_some(rows)
    }

    /// The site map's best scope mark over a group's nodes.
    fn group_site(&self, g: &[(usize, NodeId)]) -> ScopeMark {
        let mut best = ScopeMark::Out;
        for (_, id) in g {
            match self.inp.map.node(*id).map(|n| n.scope) {
                Some(ScopeMark::In) => return ScopeMark::In,
                Some(ScopeMark::Partial) => best = ScopeMark::Partial,
                _ => {}
            }
        }
        best
    }

    /// The tools' reading of a path over its origins: in scope when any
    /// origin is, excluded when every one is.
    fn path_mark(
        &self,
        ctx: &PathCtx<'_>,
        g: &[(usize, NodeId)],
        path: &str,
        site: ScopeMark,
    ) -> Mark {
        // No marks without an enabled include rule: nothing reads it then.
        if !self.marks {
            return Mark::Out;
        }
        let path = if path.is_empty() { "/" } else { path };
        let mut excluded = 0usize;
        let mut seen = 0usize;
        let mut prev: Option<usize> = None;
        for (oi, _) in g {
            if prev == Some(*oi) {
                continue;
            }
            prev = Some(*oi);
            let Some(o) = ctx.s.origins.get(*oi) else {
                continue;
            };
            seen += 1;
            match self
                .inp
                .scope
                .url_status(&UrlParts::new(o.scheme, &o.host, o.port, path))
            {
                ScopeStatus::InScope => return Mark::In,
                ScopeStatus::Excluded => excluded += 1,
                ScopeStatus::OutOfScope => {}
            }
        }
        if seen > 0 && excluded == seen {
            Mark::Excluded
        } else if site == ScopeMark::Partial {
            Mark::Partial
        } else {
            Mark::Out
        }
    }

    /// A path row's place: its origins (deduplicated), methods, params and
    /// discovered source.
    fn path_at(
        &self,
        ctx: &PathCtx<'_>,
        g: &[(usize, NodeId)],
        path: String,
        stats: &NodeStats,
        unseen: bool,
    ) -> PathAt {
        let mut origins: Vec<Origin> = Vec::new();
        for (oi, _) in g {
            if let Some(o) = ctx.s.origins.get(*oi) {
                if !origins.contains(o) {
                    origins.push(o.clone());
                }
            }
        }
        let (named, rest) = stats.methods.shown();
        let mut methods = named.join(" ");
        if rest > 0 {
            methods.push_str(&format!(" +{rest}"));
        }
        let found = unseen
            .then(|| origins.iter().find_map(|o| self.j.discovered(o, &path)))
            .flatten();
        if let Some(f) = found.filter(|f| f.only_described) {
            // Nobody used them yet: what the description names.
            let mut m: Vec<&str> = f.described.iter().map(Method::as_str).collect();
            m.sort_by(|a, b| surface::method_order(a, b));
            methods = m.join(" ");
        }
        let seen_as = found
            .and_then(|_| g.iter().find_map(|(_, id)| self.inp.map.seen_as(*id)))
            .map(|id| clean(&self.inp.map.path(id)));
        let found_by = found.map(|f| f.by(None));
        PathAt {
            seen_as,
            params: stats.params.iter().take(8).map(|p| clean(p)).collect(),
            path,
            origins,
            methods: methods.trim().to_owned(),
            found_by,
            method: None,
        }
    }

    /// A path row (merging a single-child chain) and, when open, its
    /// children.
    fn path(
        &mut self,
        ctx: &PathCtx<'_>,
        start: Group,
        depth: u16,
        first_level: bool,
        inherited: bool,
        parent_mark: Mark,
    ) {
        let map = self.inp.map;
        let Some(&(_, first_id)) = start.first() else {
            return;
        };
        let Some(first) = map.node(first_id) else {
            return;
        };
        let segment = |n: &hexe_core::sitemap::Node| -> String {
            if n.label().is_empty() {
                String::new()
            } else {
                clean_segment(n.label())
            }
        };
        let mut label = if first.is_bare() {
            segment(first)
        } else {
            format!("/{}", segment(first))
        };
        if !first_level && !first.is_bare() {
            label = segment(first);
            if label.is_empty() {
                label = "/".to_owned();
            }
        }
        let mut g = start;
        let mut hit_here = Self::any_flag(&self.hit, &g, false);
        let kids_of = |g: &Group| -> Vec<Group> {
            let items: Vec<(usize, NodeId)> = g
                .iter()
                .flat_map(|(oi, id)| {
                    map.node(*id)
                        .map(|n| n.children().iter().map(|c| (*oi, *c)).collect::<Vec<_>>())
                        .unwrap_or_default()
                })
                .collect();
            group(map, items)
        };
        let mut children = kids_of(&g);
        // Compact folders (§3.2): one visible child, no own rows, no finding.
        for _ in 0..hexe_core::sitemap::MAX_DEPTH {
            let stats = merged(map, &g);
            if stats.own > 0 || hit_here {
                break;
            }
            let path = g.first().map(|(_, id)| map.path(*id)).unwrap_or_default();
            if self.owns_finding(ctx, &path) {
                break;
            }
            // An endpoint an API description names is no folder (OPENAPI).
            let named = |o: &Origin| {
                let found = self.j.discovered(o, &path);
                found.is_some_and(|f| !f.described.is_empty())
            };
            if g.iter()
                .any(|(oi, _)| ctx.s.origins.get(*oi).is_some_and(named))
            {
                break;
            }
            // The chain is structural (one child), and the child must be
            // shown.
            let inherit = inherited || hit_here;
            if children.len() != 1 {
                break;
            }
            let Some(only) = children.first() else { break };
            if !self.path_shown(only, inherit) {
                break;
            }
            let Some(c) = only.first().and_then(|(_, id)| map.node(*id)) else {
                break;
            };
            label.push('/');
            label.push_str(&segment(c));
            g = children.remove(0);
            hit_here = Self::any_flag(&self.hit, &g, false);
            children = kids_of(&g);
        }
        let Some(&(_, node)) = g.first() else { return };
        let stats = merged(map, &g);
        let path = map.path(node);
        let inherit = inherited || hit_here;
        let kids: Vec<Group> = children
            .into_iter()
            .filter(|c| self.path_shown(c, inherit))
            .collect();
        let key = SKey {
            host: ctx.h.key.clone(),
            port: Some(ctx.port),
            path: Some(path.clone()),
            method: None,
        };
        let n_children: usize = g
            .iter()
            .map(|(_, id)| map.node(*id).map_or(0, |n| n.children().len()))
            .sum();
        // EG5 (`entity-graph.md` P2): a path whose own rows used two or more
        // methods opens into one row per method; a folder lists them before
        // its child paths.
        let methods = self.methods_of(ctx, &g, &path, &stats);
        let auto = self.texting() && Self::any_flag(&self.below, &g, false);
        let expanded = (!kids.is_empty() || methods.is_some()) && self.open(&key, auto);
        let site = self.group_site(&g);
        let mark = self.path_mark(ctx, &g, &path, site);
        let sev_key = SevKey {
            host: ctx.host,
            port: Some(ctx.port),
            path: Some(path.clone()),
        };
        let unseen = stats.requests == 0;
        let at = self.path_at(ctx, &g, path, &stats, unseen);
        let detail = if unseen {
            match &at.found_by {
                Some((src, Some(st))) => format!("found by {src} {st}"),
                Some((src, None)) if !at.methods.is_empty() => {
                    let seen = at.seen_as.as_ref().map(|s| format!(" · seen as {s}"));
                    format!("{} · {src}{}", at.methods, seen.unwrap_or_default())
                }
                Some((src, None)) => format!("found by {src}"),
                None => "not requested yet".to_owned(),
            }
        } else if stats.all_static() && n_children > 0 {
            format!("{n_children} files")
        } else {
            path_detail(&stats)
        };
        let req = (!unseen).then_some(stats.requests);
        let (own, below) = (
            self.j.tree.own_severity(&sev_key),
            self.j.tree.severity_below(&sev_key),
        );
        // An unseen row has no badge: a finding there sits on its parent.
        // The method rows read the path's place (one clone, only then).
        let method_at = methods.as_ref().map(|_| (at.clone(), key.clone()));
        let (sev, sev_below) = if unseen {
            (None, false)
        } else if expanded || kids.is_empty() {
            (own, false)
        } else {
            (below, below.is_some() && below != own)
        };
        self.rows.push(Row {
            kind: RowKind::Path {
                host: ctx.host,
                svc: ctx.svc,
                node,
            },
            key: Some(key),
            depth,
            has_children: !kids.is_empty() || methods.is_some(),
            expanded,
            label,
            detail,
            warn: None,
            req,
            bar: (!unseen).then(|| surface::bar_counts(stats.status_counts)),
            sev,
            sev_below,
            mark: path_mark(self.marks, mark, parent_mark),
            scope: self.marks.then_some(mark),
            muted: self.marks && matches!(mark, Mark::Out | Mark::Excluded),
            unseen,
            host: false,
            at: Some(Box::new(at)),
        });
        if !expanded {
            return;
        }
        if let (Some(methods), Some((at, key))) = (methods, method_at) {
            let mc = MethodCtx {
                node,
                key: &key,
                sev_key: &sev_key,
                at: &at,
                mark,
                depth: depth.saturating_add(1),
            };
            self.method_rows(ctx, &mc, methods);
        }
        let total = kids.len();
        for (i, c) in kids.into_iter().enumerate() {
            if self.rows.len() >= MAX_ROWS {
                self.full = true;
                return;
            }
            if self.stop() {
                return;
            }
            if i >= MAX_CHILDREN {
                let more = u64::try_from(total - i).unwrap_or(u64::MAX);
                self.rows.push(cap_row(RowKind::More(more)));
                return;
            }
            self.path(ctx, c, depth.saturating_add(1), false, inherit, mark);
        }
    }

    /// The method rows of an open multi-method path (EG5, `entity-graph.md`
    /// P2): one per method, its own count, status mix and worst finding; a
    /// method only a tool found reads `unseen · <tool> <status>`. Capped
    /// like any child.
    fn method_rows(&mut self, ctx: &PathCtx<'_>, mc: &MethodCtx<'_>, methods: Vec<MethodRow>) {
        let total = methods.len();
        for (i, m) in methods.into_iter().enumerate() {
            if self.rows.len() >= MAX_ROWS {
                self.full = true;
                return;
            }
            if i >= MAX_CHILDREN {
                let more = u64::try_from(total - i).unwrap_or(u64::MAX);
                self.rows.push(cap_row(RowKind::More(more)));
                return;
            }
            let name = m.method.as_str().to_owned();
            let unseen = m.unseen();
            let mut at = mc.at.clone();
            at.method = Some(name.clone());
            at.methods = name.clone();
            at.found_by = if unseen {
                at.origins
                    .iter()
                    .find_map(|o| self.j.discovered(o, &at.path))
                    .map(|f| f.by(Some(&name)))
            } else {
                None
            };
            let detail = match (&at.found_by, unseen) {
                (Some((src, Some(st))), true) => format!("found by {src} {st}"),
                (Some((src, None)), true) if src == hexe_core::assets::API_SOURCE => src.clone(),
                (Some((src, None)), true) => format!("found by {src}"),
                (None, true) => "not requested yet".to_owned(),
                _ => String::new(),
            };
            let sev = (!unseen)
                .then(|| self.j.tree.method_severity(mc.sev_key, &m.method))
                .flatten();
            self.rows.push(Row {
                kind: RowKind::Path {
                    host: ctx.host,
                    svc: ctx.svc,
                    node: mc.node,
                },
                key: Some(SKey {
                    method: Some(name.clone()),
                    ..mc.key.clone()
                }),
                depth: mc.depth,
                has_children: false,
                expanded: false,
                // A method is a token (ASCII, no controls) or `OTHER`; the
                // escape model runs anyway.
                label: clean(&name),
                detail,
                warn: None,
                req: m.requests,
                bar: m.requests.map(|_| surface::bar_counts(m.status_counts)),
                sev,
                sev_below: false,
                mark: None,
                scope: self.marks.then_some(mc.mark),
                muted: self.marks && matches!(mc.mark, Mark::Out | Mark::Excluded),
                unseen,
                host: false,
                at: Some(Box::new(at)),
            });
        }
    }

    fn owns_finding(&self, ctx: &PathCtx<'_>, path: &str) -> bool {
        self.j
            .tree
            .own_severity(&SevKey {
                host: ctx.host,
                port: Some(ctx.port),
                path: Some(path.to_owned()),
            })
            .is_some()
    }
}

/// A multi-method path row, for its method rows.
struct MethodCtx<'a> {
    node: NodeId,
    key: &'a SKey,
    sev_key: &'a SevKey,
    at: &'a PathAt,
    mark: Mark,
    depth: u16,
}

/// Where a path walk is.
struct PathCtx<'a> {
    host: usize,
    svc: usize,
    h: &'a surface::SurfaceHost,
    s: &'a surface::SurfaceService,
    port: u16,
}

/// What the accounts that looked may do on a share (`read`,
/// `read · write`, `no access`); empty when no tool said.
pub fn share_access(r: &hexe_core::rtree::Root) -> &'static str {
    if r.access.is_empty() {
        return "";
    }
    let (read, write) = r
        .access
        .iter()
        .fold((false, false), |(a, b), x| (a || x.read, b || x.write));
    match (read, write) {
        (true, true) => "read · write",
        (true, false) => "read",
        (false, true) => "write",
        (false, false) => "no access",
    }
}

/// The type of a share that is not a disk (`IPC`, `PRINTER`): nothing to
/// browse there.
pub fn share_not_disk(r: &hexe_core::rtree::Root) -> Option<&str> {
    r.share_type
        .as_deref()
        .filter(|t| !t.trim().is_empty() && !t.trim().eq_ignore_ascii_case("disk"))
}

/// A share's row under its service (MAP-SRC): its name, what the account
/// may do; `write` is the `warn` tail. A share nobody may read is muted;
/// one nobody listed yet reads as found (`◌`).
fn share_row(
    hi: usize,
    si: usize,
    share: usize,
    h: &surface::SurfaceHost,
    s: &surface::SurfaceService,
    r: &hexe_core::rtree::Root,
    scope: Option<Mark>,
) -> Row {
    let access = share_access(r);
    // A pipe or a printer has no folders, whatever the account may do.
    let other = share_not_disk(r);
    let (detail, warn) = match (other, access) {
        (Some(t), _) => (format!("not a disk share · {}", clean(t)), None),
        (None, "read · write") => ("read".to_owned(), Some("write")),
        (None, "write") => (String::new(), Some("write")),
        (None, access) => (access.to_owned(), None),
    };
    let readable = other.is_none() && r.access.iter().any(|a| a.read);
    Row {
        kind: RowKind::Share {
            host: hi,
            svc: si,
            share,
            listed: readable.then_some(r.listed),
        },
        key: Some(SKey {
            host: h.key.clone(),
            port: Some(s.port),
            path: Some(format!("\\\\{}", r.name)),
            method: None,
        }),
        depth: 2,
        has_children: false,
        expanded: false,
        label: clean(&r.name),
        detail,
        warn,
        req: None,
        bar: None,
        sev: None,
        sev_below: false,
        mark: None,
        scope,
        muted: !readable,
        unseen: false,
        host: false,
        at: None,
    }
}

/// A path row's scope mark (MAP-E2 follow-up): its own column stays
/// empty unless the path is out of or excluded from a scope its parent
/// is in. `●` and `◐` beside every `•`/`◌` were a second marker column
/// saying what the host's row already says.
fn path_mark(marks: bool, mark: Mark, parent: Mark) -> Option<Mark> {
    (marks && mark != parent && matches!(mark, Mark::Out | Mark::Excluded)).then_some(mark)
}

fn cap_row(kind: RowKind) -> Row {
    Row {
        kind,
        key: None,
        depth: 0,
        has_children: false,
        expanded: false,
        label: String::new(),
        detail: String::new(),
        warn: None,
        req: None,
        bar: None,
        sev: None,
        sev_below: false,
        mark: None,
        scope: None,
        muted: false,
        unseen: false,
        host: false,
        at: None,
    }
}

/// A host's detail (`map.md` §3.3): the address (`+N`); collapsed, its
/// open ports inline (names when at most three, else numbers).
fn host_detail(h: &surface::SurfaceHost, expanded: bool) -> String {
    let mut parts: Vec<String> = Vec::new();
    // The address, unless it is the label (a host with no name).
    if let Some(a) = h.addresses.first().filter(|a| **a != h.label) {
        let more = h.addresses.len().saturating_sub(1);
        if more > 0 {
            parts.push(format!("{} +{more}", clean(a)));
        } else {
            parts.push(clean(a));
        }
    }
    if !expanded && !h.services.is_empty() {
        let open: Vec<&surface::SurfaceService> =
            h.services.iter().filter(|s| !s.filtered()).collect();
        if !open.is_empty() && open.len() <= 3 {
            parts.push(
                open.iter()
                    .map(|s| svc_label(s))
                    .collect::<Vec<_>>()
                    .join(" · "),
            );
        } else if !open.is_empty() {
            let mut nums: Vec<String> = open.iter().take(4).map(|s| s.port.to_string()).collect();
            if open.len() > 4 {
                nums.push(format!("+{}", open.len() - 4));
            }
            parts.push(nums.join(" "));
        }
    }
    parts.join("  ")
}

/// A requested path's detail: its methods, then `?name` (at most 3, `+N`).
fn path_detail(stats: &NodeStats) -> String {
    let (named, rest) = stats.methods.shown();
    let mut methods: Vec<String> = named.iter().map(|m| (*m).to_owned()).collect();
    if rest > 0 {
        methods.push(format!("+{rest}"));
    }
    let mut out: Vec<String> = Vec::new();
    if !methods.is_empty() {
        out.push(methods.join(" "));
    }
    let params = &stats.params;
    if !params.is_empty() {
        let mut ps: Vec<String> = params
            .iter()
            .take(3)
            .map(|p| format!("?{}", clean(p)))
            .collect();
        let more = params.len().saturating_sub(3) + usize::from(stats.params_truncated);
        if more > 0 {
            ps.push(format!("+{more}"));
        }
        out.push(ps.join(" "));
    }
    out.join("  ")
}

fn host_haystack(h: &surface::SurfaceHost) -> String {
    let mut s = h.label.to_lowercase();
    for a in &h.addresses {
        s.push(' ');
        s.push_str(a);
    }
    for t in &h.traffic {
        s.push(' ');
        s.push_str(t);
    }
    if let Some(os) = &h.os {
        s.push(' ');
        s.push_str(&os.to_lowercase());
    }
    s
}

fn svc_haystack(h: &surface::SurfaceHost, s: &surface::SurfaceService) -> String {
    let _ = h;
    let mut out = format!("{} {}/{}", s.port, s.port, s.proto);
    for p in [
        s.name.as_deref(),
        s.product.as_deref(),
        s.version.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        out.push(' ');
        out.push_str(&p.to_lowercase());
    }
    out
}

fn path_haystack(n: &hexe_core::sitemap::Node) -> String {
    let mut s = n.label().to_lowercase();
    let (named, _) = n.stats.methods.shown();
    for m in named {
        s.push(' ');
        s.push_str(&m.to_lowercase());
    }
    for p in &n.stats.params {
        s.push_str(" ?");
        s.push_str(&p.to_lowercase());
    }
    s
}

#[cfg(test)]
pub(crate) mod tests;
