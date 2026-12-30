//! The surface tree (U8, `docs/ux/map.md` §3, §12, §15 G1, G4–G6): host →
//! service → path, the Map lens's one tree.
//!
//! # The join
//!
//! [`SurfaceTree::join`] is a pure function of the site map's origins (the
//! traffic hosts, `scheme://host:port`), the asset hosts and services (nmap,
//! imports) and the finding owners. A traffic host and an asset host are
//! **one** host when the traffic host equals one of the asset host's
//! addresses or **validated** names (an unvalidated name never joins and
//! never labels, `target.md` §15.5); a host seen only in traffic, or only in
//! a scan, is still a host. Services are by port: an origin attaches to the
//! asset service on its TCP port, else a service is synthesised from the
//! traffic (`443 https`, no product), so `http` and `https` on one port are
//! one service. Closed ports are left out (user decision 2026-11-20); open
//! and filtered ones stay.
//!
//! The path rows below an HTTP service are **not copied**: the tree keeps
//! the service's origins and the view walks the live
//! [`crate::sitemap::SiteMap`] under them, so request counts, status mixes
//! and methods stay current from live inserts without a new join. A new
//! origin arriving live (a new host) is shown by the view as a traffic-only
//! host until the next join.
//!
//! # Severities
//!
//! [`SurfaceTree::place`] maps each finding owner to the node that owns it
//! (path, service or host; a finding whose request is unknown sits on its
//! host, `map.md` §3.5) and keeps the worst severity per owning node and per
//! ancestor. Keys are strings (host index, port, path), so they survive a
//! site map rebuild.
//!
//! # Methods (EG5, `entity-graph.md` P2)
//!
//! A path's own rows are also counted per request method
//! ([`MethodStats`], kept on [`crate::sitemap::NodeStats::by_method`]):
//! requests, the six-way status counts and the newest row of each. A method
//! is bucketed as the world buckets it ([`crate::graph::world::Method`]: a
//! valid token of at most 16 bytes as sent, case kept, else `OTHER`), and a
//! path keeps the seven standard ones and at most [`MAX_METHODS`] others
//! apart (later ones count under `OTHER`). [`method_rows`] turns a path's stats and its discovered entry
//! into the Map's method rows: a path with two or more is expandable, one
//! child row per method, in [`method_order`]. A discovered URL counts under
//! [`DISCOVERED_METHOD`] (the world keys it there) and is drawn unseen,
//! never as a requested method. A finding owner may name its request's
//! method ([`FindingOwner::with_method`]); [`SurfaceTree::method_severity`]
//! reads the worst one per path and method.
//!
//! # Bounds
//!
//! At most [`MAX_HOSTS`] hosts ([`SurfaceTree::is_truncated`] says when
//! more were left out), [`MAX_OWNERS`] findings placed, [`MAX_DISCOVERED`]
//! discovered endpoints, [`MAX_METHODS`] methods a path. Every input is
//! untrusted: nothing here indexes, unwraps or allocates without a bound.

pub mod entries;

#[cfg(test)]
mod tests;

use std::collections::HashMap;

use crate::assets::{validate, Host, HostId, Proto, Service, ServiceId};
use crate::findings::Severity;
use crate::graph::world::Method;
use crate::history::HistoryId;
use crate::net::Scheme;
use crate::sitemap::Origin;

/// Most hosts a tree holds.
pub const MAX_HOSTS: usize = 100_000;
/// Most findings placed on the tree (the roll-up reads at most this many).
pub const MAX_OWNERS: usize = 5_000;
/// Most discovered endpoints read for the tree.
pub const MAX_DISCOVERED: usize = 100_000;
/// Longest source label kept (chars).
pub const MAX_SOURCE_CHARS: usize = 32;
/// Deepest path an owner's ancestors are recorded for (the site map's own
/// depth bound).
const MAX_OWNER_DEPTH: usize = crate::sitemap::MAX_DEPTH;
/// Most non-standard methods a path keeps apart (the seven of
/// [`method_order`] always are); later ones count under [`Method::OTHER`],
/// so a path holds at most this many plus seven plus `OTHER`.
pub const MAX_METHODS: usize = 16;
/// The methods [`method_order`] lists first, always kept apart.
const STANDARD_METHODS: [&str; 7] = ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"];
/// The method a discovered URL is keyed under (the world's rule: a tool's
/// hit is a `GET`).
pub const DISCOVERED_METHOD: &str = "GET";

/// The Map's method order (`entity-graph.md` P2, the order the path
/// detail already lists): `GET HEAD POST PUT PATCH DELETE OPTIONS`, then
/// every other method alphabetically by its bytes (`OTHER` among them).
pub fn method_order(a: &str, b: &str) -> std::cmp::Ordering {
    let rank = |m: &str| {
        STANDARD_METHODS
            .iter()
            .position(|f| *f == m)
            .unwrap_or(STANDARD_METHODS.len())
    };
    rank(a).cmp(&rank(b)).then_with(|| a.cmp(b))
}

/// One method's own rows at a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MethodCount {
    /// The method, bucketed ([`Method`]).
    pub method: Method,
    /// Rows (saturating).
    pub requests: u64,
    /// Rows per status class: 1xx, 2xx, 3xx, 4xx, 5xx, then no status or an
    /// odd code (as [`crate::sitemap::NodeStats::status_counts`]).
    pub status_counts: [u32; 6],
    /// Rows that answered `404` (the `hide:404` chip; saturating).
    pub not_found: u32,
    /// Rows whose response is a static asset (the `hide:static` chip,
    /// [`crate::sitemap::STATIC_KINDS`]; saturating).
    pub static_rows: u32,
    /// The newest row.
    pub newest: Option<HistoryId>,
}

/// The per-method counts of a path's own rows, in [`method_order`]: the
/// standard seven, at most [`MAX_METHODS`] others, `OTHER`. See the
/// [module docs](self).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MethodStats(Vec<MethodCount>);

impl MethodStats {
    /// Counts one row that is not a static asset: its method as sent, its
    /// status, its id.
    pub fn count(&mut self, method: &str, status: Option<u16>, id: HistoryId) {
        self.count_row(method, status, id, false);
    }

    /// Counts one row that has no end yet (a pending row, CQ-5): a request
    /// of its method and nothing about a response. It is not a "no status"
    /// row: it has no status class at all until it is counted again, whole,
    /// by a rebuild after its end.
    pub fn count_pending(&mut self, method: &str, id: HistoryId) {
        self.add(MethodCount {
            method: Method::new(method.as_bytes()),
            requests: 1,
            status_counts: [0; 6],
            not_found: 0,
            static_rows: 0,
            newest: Some(id),
        });
    }

    /// Counts one row: its method as sent, its status, its id, and whether
    /// its response is a static asset (for the Map's chips).
    pub fn count_row(
        &mut self,
        method: &str,
        status: Option<u16>,
        id: HistoryId,
        static_asset: bool,
    ) {
        let class = match status {
            Some(c @ 100..=599) => usize::from(c / 100 - 1),
            _ => 5,
        };
        let mut one = MethodCount {
            method: Method::new(method.as_bytes()),
            requests: 1,
            status_counts: [0; 6],
            not_found: u32::from(status == Some(404)),
            static_rows: u32::from(static_asset),
            newest: Some(id),
        };
        if let Some(n) = one.status_counts.get_mut(class) {
            *n = 1;
        }
        self.add(one);
    }

    /// Adds `c` to its method's entry (or a new one, `OTHER` past the cap).
    fn add(&mut self, mut c: MethodCount) {
        let find = |v: &[MethodCount], m: &Method| {
            v.binary_search_by(|x| method_order(x.method.as_str(), m.as_str()))
        };
        let kept = |m: &Method| {
            let m = m.as_str();
            m == Method::OTHER || STANDARD_METHODS.contains(&m)
        };
        let others = self.0.iter().filter(|x| !kept(&x.method)).count();
        let at = match find(&self.0, &c.method) {
            Ok(i) => Ok(i),
            Err(_) if others >= MAX_METHODS && !kept(&c.method) => {
                c.method = Method::new(Method::OTHER.as_bytes());
                find(&self.0, &c.method)
            }
            Err(i) => Err(i),
        };
        match at {
            Ok(i) => {
                if let Some(e) = self.0.get_mut(i) {
                    e.requests = e.requests.saturating_add(c.requests);
                    for (a, b) in e.status_counts.iter_mut().zip(c.status_counts) {
                        *a = a.saturating_add(b);
                    }
                    e.not_found = e.not_found.saturating_add(c.not_found);
                    e.static_rows = e.static_rows.saturating_add(c.static_rows);
                    e.newest = e.newest.max(c.newest);
                }
            }
            Err(i) => self.0.insert(i, c),
        }
    }

    /// Adds every count of `other` (a path merged over several origins).
    pub fn merge(&mut self, other: &Self) {
        for c in &other.0 {
            self.add(*c);
        }
    }

    /// The methods, in [`method_order`].
    pub fn iter(&self) -> impl Iterator<Item = &MethodCount> {
        self.0.iter()
    }

    /// The entry of `method` (as bucketed).
    pub fn get(&self, method: &str) -> Option<&MethodCount> {
        let m = Method::new(method.as_bytes());
        self.0.iter().find(|c| c.method == m)
    }

    /// Methods kept.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// True when no row was counted.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// One method row of the Map's tree (`entity-graph.md` P2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MethodRow {
    /// The method, bucketed.
    pub method: Method,
    /// Its own rows (`None`: only a tool found it, unseen).
    pub requests: Option<u64>,
    /// Its status counts (zero when unseen).
    pub status_counts: [u32; 6],
    /// Its rows that answered `404`.
    pub not_found: u32,
    /// Its rows whose response is a static asset.
    pub static_rows: u32,
    /// Its newest row.
    pub newest: Option<HistoryId>,
}

impl MethodRow {
    /// True when no request used this method (a discovered URL only).
    pub fn unseen(&self) -> bool {
        self.requests.is_none()
    }

    /// True when every one of its rows answered `404` (the `hide:404`
    /// chip hides it, as it hides a path; an unseen row never is).
    pub fn all_not_found(&self) -> bool {
        self.requests
            .is_some_and(|n| n > 0 && u64::from(self.not_found) >= n)
    }

    /// True when every one of its rows is a static asset (`hide:static`).
    pub fn all_static(&self) -> bool {
        self.requests
            .is_some_and(|n| n > 0 && u64::from(self.static_rows) >= n)
    }
}

/// The method rows of a path: its requested methods, and unseen, in
/// [`method_order`], [`DISCOVERED_METHOD`] when a tool found the path
/// (`discovered`) and each method an API description names there
/// (`described`), unless a request used them. The path is expandable when
/// this holds two or more.
pub fn method_rows(stats: &MethodStats, discovered: bool, described: &[Method]) -> Vec<MethodRow> {
    let mut out: Vec<MethodRow> = stats
        .iter()
        .map(|c| MethodRow {
            method: c.method,
            requests: Some(c.requests),
            status_counts: c.status_counts,
            not_found: c.not_found,
            static_rows: c.static_rows,
            newest: c.newest,
        })
        .collect();
    let found = discovered.then(|| Method::new(DISCOVERED_METHOD.as_bytes()));
    for method in found.into_iter().chain(described.iter().copied()) {
        let at = out.binary_search_by(|r| method_order(r.method.as_str(), method.as_str()));
        if let Err(at) = at {
            out.insert(
                at,
                MethodRow {
                    method,
                    requests: None,
                    status_counts: [0; 6],
                    not_found: 0,
                    static_rows: 0,
                    newest: None,
                },
            );
        }
    }
    out
}

#[cfg(test)]
thread_local! {
    /// Test-only work meter (see the `a_hundred_thousand_hosts_*` test):
    /// counts the inner-loop steps of [`SurfaceTree::join`], [`SurfaceTree::place`]
    /// and [`SurfaceTree::add_origin`] — host/service/origin visits, name
    /// resolutions, dedup comparisons and ancestor-walk iterations — so a test
    /// can bound total work against O(input) instead of wall-clock time. It is
    /// a `thread_local`, so sibling tests that cargo runs on other cores at the
    /// same time never touch this thread's count.
    static WORK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Adds `n` to the test-only work meter. Compiles to an empty inlined call
/// outside `cfg(test)`, so production pays nothing.
#[cfg(test)]
#[inline]
fn work(n: u64) {
    WORK.with(|w| w.set(w.get().saturating_add(n)));
}

/// No-op outside tests: the work meter does not exist in production builds.
#[cfg(not(test))]
#[inline(always)]
fn work(_n: u64) {}

/// Test-only: read the work meter and reset it to zero.
#[cfg(test)]
fn take_work() -> u64 {
    WORK.with(|w| w.replace(0))
}

/// A URL a tool found and stored (`DiscoveredUrl`), with what found it
/// (G5): `ffuf`, `ffuf import` for a report import, or `API description`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredNode {
    /// The origin it was found on.
    pub origin: Origin,
    /// Its path (query dropped), as [`crate::sitemap::SiteMap::path`] spells it.
    pub path: String,
    /// The tool's recorded status.
    pub status: Option<u16>,
    /// The tool that stored it.
    pub source: String,
    /// The methods an API description names here (OPENAPI).
    pub described: Vec<Method>,
}

impl DiscoveredNode {
    /// A node from a stored canonical URL; `None` when it does not parse as
    /// an `http(s)` URL (a hostile row is skipped, never shown half-read).
    pub fn from_url(url: &str, status: Option<u16>, source: &str) -> Option<Self> {
        let u = validate::http_url(url).ok()?;
        let path = u.target.split(['?', '#']).next().unwrap_or_default();
        let path = if path == "/" { "" } else { path };
        Some(Self {
            origin: Origin::new(u.scheme, &u.host, u.port),
            path: path.to_owned(),
            status,
            source: source.chars().take(MAX_SOURCE_CHARS).collect(),
            described: Vec::new(),
        })
    }

    /// True when only an API description names it: its methods are the
    /// described ones, not the `GET` a tool's hit stands for.
    pub fn only_described(&self) -> bool {
        !self.described.is_empty() && self.source == crate::assets::API_SOURCE
    }
}

/// Where a finding sits (G6): its severity, its host and, when its origin
/// names a recorded request, that request's port and path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindingOwner {
    /// Its severity.
    pub severity: Severity,
    /// The host it names (lower-cased).
    pub host: String,
    /// The request's port, when known.
    pub port: Option<u16>,
    /// The request's path (query dropped, `""` for `/`), when known.
    pub path: Option<String>,
    /// The request's method, bucketed ([`Method`]), when known (EG5).
    pub method: Option<Method>,
}

impl FindingOwner {
    /// An owner from a request's host, port and stored URL.
    pub fn at(severity: Severity, host: &str, port: u16, url: &str) -> Self {
        let path = url.split(['?', '#']).next().unwrap_or_default();
        let path = if path == "/" { "" } else { path };
        Self {
            severity,
            host: host.to_ascii_lowercase(),
            port: Some(port),
            path: Some(path.to_owned()),
            method: None,
        }
    }

    /// The same owner, naming its request's method as sent (EG5: the Map's
    /// method rows read the worst severity per method).
    pub fn with_method(mut self, method: &str) -> Self {
        self.method = Some(Method::new(method.as_bytes()));
        self
    }

    /// An owner known only by its host.
    pub fn on_host(severity: Severity, host: &str) -> Self {
        Self {
            severity,
            host: host.to_ascii_lowercase(),
            port: None,
            path: None,
            method: None,
        }
    }
}

/// What the engine reads for the surface tree off the UI thread, in one
/// bounded pass: the discovered endpoints and the finding owners.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SurfaceExtras {
    /// Discovered endpoints (at most [`MAX_DISCOVERED`]).
    pub discovered: Vec<DiscoveredNode>,
    /// More were stored than were read.
    pub discovered_capped: bool,
    /// Finding owners, worst first (at most [`MAX_OWNERS`]).
    pub owners: Vec<FindingOwner>,
    /// More findings exist than were read.
    pub owners_capped: bool,
    /// What tools listed on a service (MAP-SRC: the shares of an SMB
    /// service; at most [`MAX_SHARES`]), by service and name.
    pub shares: Vec<crate::rtree::Root>,
}

/// Most listed roots (shares) the Map reads for its rows.
pub const MAX_SHARES: usize = 4096;

/// One service row's data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurfaceService {
    /// Port.
    pub port: u16,
    /// Protocol.
    pub proto: Proto,
    /// The service name (`https`, `ssh`; the scheme for a synthesised one).
    pub name: Option<String>,
    /// Product.
    pub product: Option<String>,
    /// Version.
    pub version: Option<String>,
    /// The scan's state (`open`, `filtered`); empty for a service only
    /// traffic showed.
    pub state: String,
    /// The asset service, if a scan or import reported it.
    pub asset: Option<ServiceId>,
    /// The traffic origins on this port (an `http` and an `https` one may
    /// share it).
    pub origins: Vec<Origin>,
    /// The last import that listed the host did not list this service.
    pub not_in_last_scan: bool,
    /// Speaks HTTP: nmap says so, or traffic reached it.
    pub http: bool,
}

impl SurfaceService {
    /// True for a service only traffic showed.
    pub fn synthesised(&self) -> bool {
        self.asset.is_none()
    }

    /// True when the scan reported it `filtered` (and not `open`).
    pub fn filtered(&self) -> bool {
        state_has(&self.state, "filtered") && !state_has(&self.state, "open")
    }
}

/// One host row's data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurfaceHost {
    /// Stable key (survives a rejoin): `asset:<id>` or the traffic host.
    pub key: String,
    /// The best name: the tools' spelling (best validated name, else first
    /// address), else the traffic host.
    pub label: String,
    /// The asset host, if scanned or imported.
    pub asset: Option<HostId>,
    /// The asset host came from a scan or an import (it has one); a host
    /// only a job's results added (a subfinder name, playtest F4) was
    /// never port-scanned.
    pub scanned: bool,
    /// Its addresses, as text.
    pub addresses: Vec<String>,
    /// The asset state is not `up`.
    pub down: bool,
    /// OS guess.
    pub os: Option<String>,
    /// The traffic hosts joined into it.
    pub traffic: Vec<String>,
    /// Its services, by port then protocol.
    pub services: Vec<SurfaceService>,
    /// Validated names another scanned host also has (QA-2212): traffic
    /// under such a name joins the first of them, so the rows say so.
    pub shared_names: Vec<String>,
}

impl SurfaceHost {
    /// The service on `port` (TCP first).
    pub fn service(&self, port: u16) -> Option<&SurfaceService> {
        self.services
            .iter()
            .find(|s| s.port == port && s.proto == Proto::Tcp)
            .or_else(|| self.services.iter().find(|s| s.port == port))
    }
}

/// Where a severity sits: a host, a service of it, or a path below one.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SevKey {
    /// Host index in [`SurfaceTree::hosts`].
    pub host: usize,
    /// Service port.
    pub port: Option<u16>,
    /// Path below the service (`""` is `/`).
    pub path: Option<String>,
}

/// The joined tree. See the [module docs](self).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SurfaceTree {
    /// Hosts: asset hosts in store order (by address), then traffic-only
    /// hosts in the site map's order.
    pub hosts: Vec<SurfaceHost>,
    /// More hosts existed than [`MAX_HOSTS`].
    truncated: bool,
    /// Lower-cased traffic host or validated name → host index.
    by_name: HashMap<String, usize>,
    /// Worst severity a node owns.
    own: HashMap<SevKey, Severity>,
    /// Worst severity at or below a node.
    below: HashMap<SevKey, Severity>,
    /// Worst severity a path owns per method (owners that name one).
    own_method: HashMap<(SevKey, Method), Severity>,
    /// Findings placed.
    placed: usize,
}

/// The key a traffic host joins by: lower-cased, and an IP literal in its
/// canonical spelling (brackets dropped), so `[2001:DB8:0::1]` from a Host
/// header meets the scan's `2001:db8::1` (QA-2205).
fn join_key(host: &str) -> String {
    let bare = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    match bare.parse::<std::net::IpAddr>() {
        Ok(ip) => ip.to_string(),
        Err(_) => host.to_ascii_lowercase(),
    }
}

/// Whether a state (`open|filtered`) has the part `want`.
pub fn state_has(state: &str, want: &str) -> bool {
    state.split('|').any(|p| p.eq_ignore_ascii_case(want))
}

/// The validated names of `h` that may key it (lower-cased).
fn valid_names(h: &Host) -> impl Iterator<Item = String> + '_ {
    h.hostnames
        .iter()
        .filter(|n| n.validated && validate::hostname(&n.name).is_ok_and(|c| c == n.name))
        .map(|n| n.name.to_ascii_lowercase())
}

/// The host's label: exactly the spelling the tools target
/// ([`crate::actions::target_name`]: the best-ranked name when it
/// validates, else the first address). QA-2207: a label of its own (the best
/// *valid* name, skipping an invalid better-ranked one) named a host the
/// tools would not reach by that name.
fn best_name(h: &Host) -> Option<String> {
    // The tools' name, and only while it is a validated entry: an
    // unvalidated name never labels (the address is used then).
    let name = crate::actions::target_name(h)?;
    h.hostnames
        .iter()
        .any(|n| n.validated && n.name.eq_ignore_ascii_case(&name))
        .then_some(name)
}

/// The row's service name (QA-2228): HTTP over nmap's `ssl` tunnel is
/// `https` (`map.md` §3.1 draws `443 https`); another tunnelled service
/// reads as nmap prints it (`ssl/imap`).
fn service_name(s: &Service) -> Option<String> {
    let name = s.name.as_deref()?;
    Some(match s.tunnel {
        Some(crate::assets::Tunnel::Ssl) if name.eq_ignore_ascii_case("http") => "https".to_owned(),
        Some(crate::assets::Tunnel::Ssl) if !name.starts_with("ssl/") => format!("ssl/{name}"),
        _ => name.to_owned(),
    })
}

/// True when nmap calls `s` a web service on TCP.
fn nmap_http(s: &Service) -> bool {
    s.proto == Proto::Tcp
        && s.name
            .as_deref()
            .is_some_and(|n| n.to_ascii_lowercase().contains("http"))
}

impl SurfaceTree {
    /// Joins the traffic `origins` with the asset `hosts` and `services`
    /// (see the [module docs](self)). O(origins + hosts + services).
    pub fn join<'a>(
        origins: impl IntoIterator<Item = &'a Origin>,
        hosts: &[Host],
        services: &[Service],
    ) -> Self {
        let mut tree = SurfaceTree::default();
        let mut by_asset: HashMap<HostId, usize> = HashMap::new();
        for h in hosts {
            if tree.hosts.len() >= MAX_HOSTS {
                tree.truncated = true;
                break;
            }
            work(1);
            let i = tree.hosts.len();
            let addresses: Vec<String> = h.addresses.iter().map(ToString::to_string).collect();
            for k in addresses.iter().cloned() {
                work(1);
                tree.by_name.entry(k).or_insert(i);
            }
            let mut shared = Vec::new();
            for k in valid_names(h) {
                work(1);
                match tree.by_name.get(&k) {
                    Some(other) if *other != i => {
                        // QA-2212: never joined silently to the first.
                        if let Some(o) = tree.hosts.get_mut(*other) {
                            if !o.shared_names.contains(&k) {
                                o.shared_names.push(k.clone());
                            }
                        }
                        if !shared.contains(&k) {
                            shared.push(k);
                        }
                    }
                    Some(_) => {}
                    None => {
                        tree.by_name.insert(k, i);
                    }
                }
            }
            by_asset.insert(h.id, i);
            let label = best_name(h)
                .or_else(|| h.addresses.first().map(ToString::to_string))
                .unwrap_or_else(|| h.label());
            tree.hosts.push(SurfaceHost {
                key: format!("asset:{}", h.id.0),
                label,
                asset: Some(h.id),
                scanned: h.last_import.is_some(),
                addresses,
                down: !h.state.eq_ignore_ascii_case("up"),
                os: h.os.clone(),
                traffic: Vec::new(),
                services: Vec::new(),
                shared_names: shared,
            });
        }
        for s in services {
            work(1);
            let Some(host) = by_asset
                .get(&s.host_id)
                .and_then(|i| tree.hosts.get_mut(*i))
            else {
                continue;
            };
            // Closed ports are hidden (user decision 2026-11-20).
            if !state_has(&s.state, "open") && !state_has(&s.state, "filtered") {
                continue;
            }
            host.services.push(SurfaceService {
                port: s.port,
                proto: s.proto,
                name: service_name(s),
                product: s.product.clone(),
                version: s.version.clone(),
                state: s.state.clone(),
                asset: Some(s.id),
                origins: Vec::new(),
                not_in_last_scan: !s.seen_in_last_import,
                http: nmap_http(s),
            });
        }
        for h in &mut tree.hosts {
            h.services.sort_by_key(|s| (s.port, s.proto.as_str()));
        }
        for o in origins {
            tree.add_origin(o);
        }
        tree
    }

    /// Adds one traffic origin (a live insert's new origin, or the join's):
    /// to the host it names, or as a new traffic-only host; to the service on
    /// its port, or a synthesised one. False if it was already there (or
    /// the host cap stopped it).
    pub fn add_origin(&mut self, o: &Origin) -> bool {
        // One name resolution per call: O(1) via `by_name`. Counted so a test
        // that replaced this map with a linear scan (origins × hosts) would
        // see the per-origin step count climb with the host count.
        work(1);
        let at = match self.by_name.get(&join_key(&o.host)) {
            Some(i) => *i,
            None => {
                if self.hosts.len() >= MAX_HOSTS {
                    self.truncated = true;
                    return false;
                }
                let i = self.hosts.len();
                self.by_name.insert(join_key(&o.host), i);
                self.hosts.push(SurfaceHost {
                    key: o.host.clone(),
                    label: o.host.clone(),
                    asset: None,
                    scanned: false,
                    addresses: Vec::new(),
                    down: false,
                    os: None,
                    traffic: Vec::new(),
                    services: Vec::new(),
                    shared_names: Vec::new(),
                });
                i
            }
        };
        let Some(host) = self.hosts.get_mut(at) else {
            return false;
        };
        // The dedup scan is O(traffic): counting its length makes a host that
        // accrued many traffic names (Σ len = quadratic) show up in the meter.
        work(host.traffic.len() as u64 + 1);
        if !host.traffic.contains(&o.host) {
            host.traffic.push(o.host.clone());
        }
        let key = |s: &SurfaceService| (s.port, s.proto.as_str());
        let want = (o.port, Proto::Tcp.as_str());
        match host.services.binary_search_by(|s| key(s).cmp(&want)) {
            Ok(i) => {
                let Some(s) = host.services.get_mut(i) else {
                    return false;
                };
                s.http = true;
                // O(origins-on-this-service) dedup scan, counted for the same
                // reason as the traffic scan above.
                work(s.origins.len() as u64 + 1);
                if s.origins.contains(o) {
                    return false;
                }
                // `https` first, then by host spelling.
                let rank = |x: &Origin| (x.scheme != Scheme::Https, x.host.clone());
                let at = s
                    .origins
                    .binary_search_by(|x| rank(x).cmp(&rank(o)))
                    .unwrap_or_else(|e| e);
                s.origins.insert(at, o.clone());
            }
            Err(i) => host.services.insert(
                i,
                SurfaceService {
                    port: o.port,
                    proto: Proto::Tcp,
                    name: Some(o.scheme.as_str().to_owned()),
                    product: None,
                    version: None,
                    state: String::new(),
                    asset: None,
                    origins: vec![o.clone()],
                    not_in_last_scan: false,
                    http: true,
                },
            ),
        }
        true
    }

    /// True when more hosts existed than [`MAX_HOSTS`].
    pub fn is_truncated(&self) -> bool {
        self.truncated
    }

    /// The host a traffic host or validated name belongs to.
    pub fn host_of(&self, name: &str) -> Option<usize> {
        self.by_name.get(&join_key(name)).copied()
    }

    /// Places finding owners (at most [`MAX_OWNERS`]; see the
    /// [module docs](self)). Owners on hosts the tree does not have are
    /// skipped.
    pub fn place(&mut self, owners: &[FindingOwner]) {
        for o in owners.iter().take(MAX_OWNERS) {
            // One step per owner actually processed: a `place` that dropped the
            // `MAX_OWNERS` cap would run this loop more than MAX_OWNERS times
            // and the meter would exceed its constant ceiling.
            work(1);
            let Some(host) = self.host_of(&o.host) else {
                continue;
            };
            let has_port = |p: u16| {
                self.hosts.get(host).is_some_and(|h| {
                    work(h.services.len() as u64);
                    h.services.iter().any(|s| s.port == p)
                })
            };
            let port = o.port.filter(|p| has_port(*p));
            let path = port.and(o.path.clone());
            let own = SevKey {
                host,
                port,
                path: path.clone(),
            };
            if let (Some(m), Some(_)) = (o.method, &path) {
                let e = self
                    .own_method
                    .entry((own.clone(), m))
                    .or_insert(o.severity);
                if o.severity > *e {
                    *e = o.severity;
                }
            }
            raise(&mut self.own, own, o.severity);
            // The node and every ancestor: path prefixes, the service, the
            // host.
            if let Some(p) = &path {
                let mut cut = p.as_str();
                for _ in 0..MAX_OWNER_DEPTH {
                    // Capped at MAX_OWNER_DEPTH: an unbounded ancestor walk
                    // (a path with no depth clamp) would blow the meter's ceiling.
                    work(1);
                    raise(
                        &mut self.below,
                        SevKey {
                            host,
                            port,
                            path: Some(cut.to_owned()),
                        },
                        o.severity,
                    );
                    match cut.rfind('/') {
                        Some(i) if i > 0 => cut = cut.get(..i).unwrap_or_default(),
                        _ => break,
                    }
                }
            }
            if port.is_some() {
                raise(
                    &mut self.below,
                    SevKey {
                        host,
                        port,
                        path: None,
                    },
                    o.severity,
                );
            }
            raise(
                &mut self.below,
                SevKey {
                    host,
                    port: None,
                    path: None,
                },
                o.severity,
            );
            self.placed += 1;
        }
    }

    /// Findings placed.
    pub fn placed(&self) -> usize {
        self.placed
    }

    /// The worst severity `key` owns itself.
    pub fn own_severity(&self, key: &SevKey) -> Option<Severity> {
        self.own.get(key).copied()
    }

    /// The worst severity at or below `key`.
    pub fn severity_below(&self, key: &SevKey) -> Option<Severity> {
        self.below.get(key).copied()
    }

    /// The worst severity the path `key` owns through requests with
    /// `method` (bucketed; only owners that named their method count).
    pub fn method_severity(&self, key: &SevKey, method: &Method) -> Option<Severity> {
        self.own_method.get(&(key.clone(), *method)).copied()
    }
}

fn raise(map: &mut HashMap<SevKey, Severity>, key: SevKey, s: Severity) {
    let e = map.entry(key).or_insert(s);
    if s > *e {
        *e = s;
    }
}

/// The `Status` bar's six cells (`map.md` §3.5): each cell the class it
/// stands for (0 = 2xx, 1 = 3xx, 2 = 4xx, 3 = 5xx), only classes present,
/// proportional, at least one cell each. `counts` are 2xx (with 1xx and no
/// status), 3xx, 4xx, 5xx. `None` with no rows.
pub fn status_cells(counts: [u64; 4]) -> Option<[u8; 6]> {
    let total: u64 = counts.iter().fold(0u64, |a, b| a.saturating_add(*b));
    if total == 0 {
        return None;
    }
    let mut cells = [0u64; 4];
    for (c, n) in cells.iter_mut().zip(counts) {
        if n > 0 {
            // round(6·n/N), half away from zero.
            *c = (n.saturating_mul(12) / total).div_ceil(2);
            *c = (*c).max(1);
        }
    }
    let sum = |c: &[u64; 4]| c.iter().sum::<u64>();
    while sum(&cells) > 6 {
        // From the class with the most cells; ties: the later class.
        let mut best = 0;
        for (i, c) in cells.iter().enumerate() {
            if *c >= cells[best] && *c > 1 {
                best = i;
            }
        }
        if cells[best] <= 1 {
            break;
        }
        cells[best] -= 1;
    }
    while sum(&cells) < 6 {
        // To the largest class; ties: the later class.
        let mut best = 0;
        for (i, n) in counts.iter().enumerate() {
            if *n >= counts[best] {
                best = i;
            }
        }
        cells[best] += 1;
    }
    let mut out = [0u8; 6];
    let mut k = 0;
    for (class, n) in cells.iter().enumerate() {
        for _ in 0..*n {
            if let Some(slot) = out.get_mut(k) {
                *slot = u8::try_from(class).unwrap_or(0);
            }
            k += 1;
        }
    }
    Some(out)
}

/// The bar counts of a node's six-way status counts (1xx, 2xx, 3xx, 4xx,
/// 5xx, other): 1xx and no status count with 2xx (neutral).
pub fn bar_counts(c: [u32; 6]) -> [u64; 4] {
    let [x1, x2, x3, x4, x5, other] = c.map(u64::from);
    [x1 + x2 + other, x3, x4, x5]
}

/// The worst class present (3, 4 or 5 for 3xx, 4xx, 5xx) of bar counts;
/// `None` when every row is neutral (the plain-mode text cue).
pub fn worst_class(counts: [u64; 4]) -> Option<u16> {
    (1..4)
        .rev()
        .find(|i| counts.get(*i).is_some_and(|n| *n > 0))
        .and_then(|i| u16::try_from(i + 2).ok())
}

/// Width of the `Req` column for a tree whose largest root total is `max`:
/// 3 cells, 4 from 1 000 (`map.md` §3.4).
pub fn req_width(max: u64) -> u16 {
    if max >= 1_000 {
        4
    } else {
        3
    }
}

/// A `Req` cell: `23`, `1234`, `12k`, `1.0M`, `10M+` (fits 4 cells).
pub fn req_text(n: u64) -> String {
    match n {
        0..=9_999 => n.to_string(),
        10_000..=999_999 => format!("{}k", n / 1_000),
        1_000_000..=9_999_999 => {
            let tenths = n / 100_000;
            format!("{}.{}M", tenths / 10, tenths % 10)
        }
        _ => "10M+".to_owned(),
    }
}
