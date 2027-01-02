//! Store rows → world [`Commands`] (design 5.10): traffic ingest, asset
//! sync, findings sync and credentials sync as **pure functions**. None of
//! them touches a store, a socket or a clock: the engine's world task reads
//! the rows, calls these, and applies what they return.
//!
//! The sync functions read the world (never write it) to tell an entity
//! they already made from one another source made, which is what makes
//! "one host from two sources" work in both orders:
//!
//! - a scan arrives for an address whose recorded name traffic already
//!   reached: the name-keyed traffic host is **merged** into the scanned
//!   host ([`assets`] emits the `merge`);
//! - traffic arrives for a name a scan already recorded: the name is an
//!   alias key of the scanned host, so [`exchange`]'s upsert lands on it.
//!
//! **Decision 6 as amended (user, 2026-11-27; design §15):** every recorded
//! name of a host row that scope's `NormHost::parse` accepts aliases that
//! host, normalised through it, whatever its source (user, scan,
//! certificate, PTR) and whether or not it passed the strict syntax check
//! (`validated`). One rule decides graph identity: scope's host normaliser.
//! A name `NormHost` refuses gets no key at all.
//!
//! Nothing here panics on hostile input: every key constructor returns an
//! error the feed turns into "no entity for that part".

use std::collections::{BTreeSet, HashMap, HashSet};
use std::num::NonZeroU16;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::assets::{self, Proto};
use crate::findings::{self, FindingPlace};
use crate::http::{HttpMessage, Span};
use crate::insertion::discover;
use crate::surface::DiscoveredNode;

use super::derive::CredRef;
use super::world::components::finding::{FindingTarget, FindingTargets};
use super::world::components::{
    AssetHost, AssetService, BrowserCookie, ClientStorage, Credential, Discovered, Endpoint,
    Finding, Host, HostName, Os, Param, Port, Provenance, Seen, Service, SourceSpan, StorageKey,
};
use super::world::systems::Ingest;
use super::world::{
    Commands, Dir, EndpointPath, EntityId, EntityKey, Handle, HostKey, Key, KeySpec, Method,
    ParamLocation, ParamName, RelKind, Target, World,
};

/// The source name traffic-supplied host names carry.
pub const TRAFFIC: &str = "traffic";
/// The kind word of scan-supplied data (a `Joined` fact's `scan`); also
/// read as an asset source.
pub const SCAN: &str = "scan";
/// The source name an nmap scan's hosts and ports carry in [`Provenance`]
/// (an asset row with no `source` of its own: XML or grepable).
pub const NMAP: &str = "nmap";
/// The source a host carries when a finished job filed it and no scan or
/// import did (playtest F4: subfinder's names).
pub const JOB: &str = "job";

/// True when a [`Provenance`] source came from the asset tables (an nmap
/// scan, or a row whose own `source` names its import, `ffuf import`),
/// not from traffic.
pub fn is_asset_source(source: &str) -> bool {
    source == NMAP || source == SCAN || source == JOB || source.ends_with(" import")
}

/// The [`Provenance`] source of an asset service row: its own `source`
/// (`ffuf import`), else [`NMAP`].
fn service_source(s: &assets::Service) -> &str {
    s.source
        .as_deref()
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .unwrap_or(NMAP)
}
/// The method discovered URLs are filed under (what ffuf sends unless told
/// otherwise; a discovered URL records no method).
const DISCOVERED_METHOD: &[u8] = b"GET";

// ---- traffic --------------------------------------------------------------

/// One recorded exchange, as the feed needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exchange {
    /// The host it was sent to (the connection target, never the `Host`
    /// header).
    pub host: String,
    /// The port it was sent to.
    pub port: u16,
    /// The tool that recorded it (`proxy`, `recast`, …).
    pub source: String,
    /// When, Unix milliseconds.
    pub at_ms: i64,
    /// The request bytes (bounded by the caller).
    pub request: Vec<u8>,
}

/// The commands for one exchange: host (by name or by address), port (tcp),
/// endpoint (method + normalised path) and parameters (query, form, JSON,
/// multipart, XML under the endpoint; cookies under the port's root
/// endpoint), each stamped with [`Seen`] and [`Provenance`].
///
/// A part that has no valid key (a host the scope would not accept, port 0,
/// a path that does not normalise) is left out, with everything under it.
pub fn exchange(x: Exchange) -> Commands {
    let mut c = Commands::new();
    exchange_into(
        &Ingest {
            host: &x.host,
            port: x.port,
            source: &x.source,
            at_ms: x.at_ms,
            request: &x.request,
            response_head: &[],
        },
        &mut c,
    );
    c
}

/// [`exchange`] as the traffic ingest system runs it (design 5.10): the
/// same commands, pushed onto `c`.
pub fn exchange_into(x: &Ingest<'_>, c: &mut Commands) {
    let Ok(key) = HostKey::parse(x.host) else {
        return;
    };
    let stamp = |c: &mut Commands, target: Handle| {
        c.set(target, Seen::once(x.at_ms));
        c.set(target, Provenance::once(x.source, x.at_ms));
    };
    let host = c.host(key.clone());
    c.set(host, traffic_host(&key));
    stamp(c, host);
    let Some(number) = NonZeroU16::new(x.port) else {
        return;
    };
    let port = c.port(host, Proto::Tcp, number);
    c.set(
        port,
        Port {
            number: x.port,
            proto: Proto::Tcp,
            state: None,
        },
    );
    stamp(c, port);

    let msg = HttpMessage::request(x.request.to_vec());
    let endpoint = request_endpoint(&msg).map(|(method, path)| {
        let handle = c.endpoint(port, method, path.clone());
        c.set(handle, Endpoint { method, path });
        stamp(c, handle);
        handle
    });
    let mut root: Option<Handle> = None;
    let mut seen: BTreeSet<(ParamLocation, ParamName)> = BTreeSet::new();
    for (location, name, _) in request_params(&msg) {
        if !seen.insert((location, name.clone())) {
            continue;
        }
        let parent = if location == ParamLocation::Cookie {
            // Cookies are not per path: they hang under `(*, "/")`.
            *root.get_or_insert_with(|| {
                let (method, path) = (Method::any(), EndpointPath::root());
                let handle = c.endpoint(port, method, path.clone());
                c.set(handle, Endpoint { method, path });
                handle
            })
        } else {
            match endpoint {
                Some(handle) => handle,
                None => continue,
            }
        };
        let param = c.param(parent, location, name.clone());
        c.set(param, Param { location, name });
        stamp(c, param);
    }
}

/// The parameters of a request as the graph keys them (location, name)
/// with the bytes of each value, in discovery order; a parameter that
/// occurs twice is listed twice.
pub(crate) fn request_params(msg: &HttpMessage) -> Vec<(ParamLocation, ParamName, Span)> {
    let mut out = Vec::new();
    for point in discover(msg).points {
        let Some(location) = ParamLocation::from_context(&point.context) else {
            continue;
        };
        // A JSON value is named by its path (indices folded by the key).
        let raw = point.context.json_path().unwrap_or(&point.name);
        let Ok(name) = ParamName::new(location, raw.as_bytes()) else {
            continue;
        };
        out.push((location, name, point.span));
    }
    out
}

/// The parameter of `request` whose value holds the bytes `range` (where
/// a Canary token was found), keyed as [`exchange`] keys it; `None` when
/// the bytes are in no parameter value.
pub fn param_at(
    request: &[u8],
    range: std::ops::Range<usize>,
) -> Option<(ParamLocation, ParamName)> {
    RequestParams::of(request).at(range)
}

/// A request's parameters with the bytes of each value, parsed once, so
/// that several Canary hits in one request find their parameters without
/// parsing it again per hit (QA, EG4 review: a token repeated N times cost
/// N full parses of a request of up to 128 KiB).
#[derive(Debug, Clone)]
pub struct RequestParams {
    len: usize,
    params: Vec<(ParamLocation, ParamName, Span)>,
}

impl RequestParams {
    /// Parses `request` (keyed as [`exchange`] keys it).
    pub fn of(request: &[u8]) -> Self {
        let msg = HttpMessage::request(request.to_vec());
        Self {
            len: request.len(),
            params: request_params(&msg),
        }
    }

    /// The parameter whose value holds the bytes `range`; see [`param_at`].
    pub fn at(&self, range: std::ops::Range<usize>) -> Option<(ParamLocation, ParamName)> {
        if range.start >= range.end || range.end > self.len {
            return None;
        }
        self.params
            .iter()
            .find(|(_, _, span)| span.start <= range.start && range.end <= span.end)
            .map(|(location, name, _)| (*location, name.clone()))
    }
}

/// The [`Host`] data one traffic sighting carries.
fn traffic_host(key: &HostKey) -> Host {
    match (key.ip(), key.dns_name()) {
        (Some(ip), _) => Host {
            addresses: vec![ip],
            names: Vec::new(),
        },
        (None, Some(name)) => Host {
            addresses: Vec::new(),
            names: vec![HostName {
                name: name.to_owned(),
                source: TRAFFIC.to_owned(),
                validated: false,
            }],
        },
        (None, None) => Host::default(),
    }
}

/// The endpoint key parts of a request: its method and normalised path.
/// `None` without a request line or a path, or when the path has no key.
fn request_endpoint(msg: &HttpMessage) -> Option<(Method, EndpointPath)> {
    let line = msg.request_line()?;
    let path = msg.span_bytes(line.path);
    if path.is_empty() {
        return None;
    }
    let path = EndpointPath::new(path).ok()?;
    Some((Method::new(msg.span_bytes(line.method)), path))
}

// ---- assets ---------------------------------------------------------------

/// What [`assets`] decided.
#[derive(Debug, Default)]
pub struct AssetFeed {
    /// The commands to apply.
    pub commands: Commands,
    /// True when the world holds asset data the store no longer has (a row,
    /// an address or a validated name went away): keys and components only
    /// ever grow, so the world must be rebuilt instead.
    pub rebuild: bool,
}

/// [`assets`] as several buffers, for a writer that must not hold the
/// world's lock for the whole plan (see [`assets_chunked`]).
#[derive(Debug, Default)]
pub struct AssetPlan {
    /// The commands, to apply in this order. Each buffer stands on its own
    /// (no handle crosses from one into the next).
    pub chunks: Vec<Commands>,
    /// As [`AssetFeed::rebuild`].
    pub rebuild: bool,
}

/// The host entity of an asset row, in a form that outlives one buffer.
enum HostRef {
    /// The entity that already mirrors the row.
    Id(EntityId),
    /// The first key the plan gave the row's host: once the buffer that
    /// upserts it has been applied, the key names that entity.
    Key(HostKey),
}

/// The buffers of an [`AssetPlan`] while it is being written.
struct Chunks {
    done: Vec<Commands>,
    current: Commands,
    /// A buffer is closed once it holds this many commands.
    limit: usize,
    /// The host target of each asset row in `current`.
    here: HashMap<i64, Target>,
}

impl Chunks {
    fn new(limit: usize) -> Self {
        Self {
            done: Vec::new(),
            current: Commands::new(),
            limit: limit.max(1),
            here: HashMap::new(),
        }
    }

    /// Called before each unit (one host, one service, one URL): starts a
    /// new buffer when the current one is full. A unit is never split.
    fn roll(&mut self) {
        if self.current.len() >= self.limit {
            self.done.push(std::mem::take(&mut self.current));
            self.here.clear();
        }
    }

    /// The target of `row`'s host in the current buffer: the handle the
    /// buffer already has for it, else the entity itself, else a fresh
    /// upsert of its key (idempotent: it finds the host an earlier buffer
    /// made).
    fn host(&mut self, row: i64, anchors: &HashMap<i64, HostRef>) -> Option<Target> {
        if let Some(target) = self.here.get(&row) {
            return Some(*target);
        }
        let target = match anchors.get(&row)? {
            HostRef::Id(id) => Target::Id(*id),
            HostRef::Key(key) => self.current.host(key.clone()).into(),
        };
        self.here.insert(row, target);
        Some(target)
    }

    fn finish(mut self) -> Vec<Commands> {
        if !self.current.is_empty() {
            self.done.push(self.current);
        }
        self.done
    }
}

/// Unix milliseconds of `t` (0 before the epoch).
fn millis(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// The commands that make the world mirror the asset tables: `hosts` and
/// `services` exactly as [`assets::AssetStore::hosts`] and
/// [`assets::AssetStore::services`] return them (all of them, in that
/// order), and the discovered URLs.
///
/// Each host row gets one host entity keyed by every address and every
/// recorded name `NormHost` accepts (decision 6 as amended: validated or
/// not, any source). A key another *scanned* host already holds is left
/// with its holder (the first row keeps it); a key a traffic-made host
/// holds makes the two one entity.
pub fn assets(
    world: &World,
    hosts: &[assets::Host],
    services: &[assets::Service],
    urls: &[DiscoveredNode],
) -> AssetFeed {
    // No limit: everything lands in one buffer.
    let mut plan = assets_chunked(world, hosts, services, urls, usize::MAX);
    AssetFeed {
        commands: plan.chunks.pop().unwrap_or_default(),
        rebuild: plan.rebuild,
    }
}

/// [`assets`] cut into buffers of about `chunk` commands (a host, a service
/// or a URL is never split, so a buffer may run a few commands over), so the
/// world's writer can release its lock between them. The whole plan is made
/// against `world` as it is now; applying the buffers in order gives the
/// same world as applying [`assets`]' one buffer. Between two buffers the
/// world is **half-synced**: the caller must not call it a mirror of the
/// asset tables until [`assets_mirrored`] held after the last one.
pub fn assets_chunked(
    world: &World,
    hosts: &[assets::Host],
    services: &[assets::Service],
    urls: &[DiscoveredNode],
    chunk: usize,
) -> AssetPlan {
    let mut chunks = Chunks::new(chunk);
    let known: HashMap<i64, (EntityId, &AssetHost)> = world
        .iter::<AssetHost>()
        .map(|(id, mirror)| (mirror.row, (id, mirror)))
        .collect();
    let host_rows: HashSet<i64> = hosts.iter().map(|h| h.id.0).collect();
    let service_rows: HashSet<i64> = services.iter().map(|s| s.id.0).collect();
    let mut rebuild = known.keys().any(|row| !host_rows.contains(row))
        || world
            .iter::<AssetService>()
            .any(|(_, mirror)| !service_rows.contains(&mirror.row));

    // Which row each key and each existing entity belongs to in this batch.
    let mut claimed: HashMap<HostKey, i64> = HashMap::new();
    let mut owner: HashMap<EntityId, i64> =
        known.iter().map(|(row, (id, _))| (*id, *row)).collect();
    let mut merged: HashSet<EntityId> = HashSet::new();
    let mut anchors: HashMap<i64, HostRef> = HashMap::new();
    // What reported each host row: the sources of its services (UX review
    // 10: `ffuf import`, not `scan`), else nmap.
    let mut host_sources: HashMap<i64, Vec<&str>> = HashMap::new();
    for sv in services {
        let list = host_sources.entry(sv.host_id.0).or_default();
        let source = service_source(sv);
        if !list.contains(&source) {
            list.push(source);
        }
    }

    for h in hosts {
        chunks.roll();
        let c = &mut chunks.current;
        let row = h.id.0;
        let mirror = AssetHost {
            row,
            addresses: h.addresses.iter().map(ToString::to_string).collect(),
            names: h.hostnames.iter().map(|n| n.name.clone()).collect(),
        };
        if let Some((_, old)) = known.get(&row) {
            // A name that went away took a key with it (decision 6: every
            // recorded name is a key), and keys only ever grow.
            rebuild |= old.addresses.iter().any(|a| !mirror.addresses.contains(a))
                || old.names.iter().any(|n| !mirror.names.contains(n));
        }
        let mut keys: Vec<HostKey> = h.addresses.iter().map(|a| HostKey::from_ip(*a)).collect();
        // Decision 6 (amended): every recorded name scope's `NormHost`
        // accepts, validated or not, from any source.
        for name in &mirror.names {
            if let Ok(key) = HostKey::name(name) {
                if !keys.contains(&key) {
                    keys.push(key);
                }
            }
        }
        let own = known.get(&row).map(|(id, _)| *id);
        let mut target: Option<Target> = own.map(Target::Id);
        let mut anchor: Option<HostRef> = own.map(HostRef::Id);
        let mut adopted: Option<EntityId> = own;
        for key in keys {
            if claimed.get(&key).is_some_and(|r| *r != row) {
                continue;
            }
            let holder = world.lookup(&EntityKey::Host(key.clone()));
            if holder.is_some_and(|e| owner.get(&e).is_some_and(|r| *r != row)) {
                // Another scanned host has this key: never merge two rows.
                continue;
            }
            claimed.insert(key.clone(), row);
            match (target, holder) {
                (None, _) => {
                    // The first usable key: a new entity, or the traffic
                    // host that already answers to it.
                    target = Some(c.host(key.clone()).into());
                    anchor = Some(HostRef::Key(key));
                    adopted = holder;
                    if let Some(e) = holder {
                        owner.insert(e, row);
                    }
                }
                (Some(t), None) => c.add_alias(t, KeySpec::Host(key)),
                (Some(_), Some(e)) if Some(e) == adopted || merged.contains(&e) => {}
                (Some(t), Some(e)) => {
                    // A host traffic made under this name or address: the
                    // scan says it is this host, so they become one.
                    c.merge(e, t);
                    owner.insert(e, row);
                    merged.insert(e);
                }
            }
        }
        let (Some(target), Some(anchor)) = (target, anchor) else {
            // No address and no usable name: no entity (the caller's
            // mirror check sees the missing row).
            continue;
        };
        c.set(
            target,
            Host {
                addresses: h.addresses.iter().map(|a| a.to_canonical()).collect(),
                names: h
                    .hostnames
                    .iter()
                    .map(|n| HostName {
                        name: n.name.clone(),
                        source: n.source.as_str().to_owned(),
                        validated: n.validated,
                    })
                    .collect(),
            },
        );
        c.set(target, mirror);
        if h.os.is_some() || h.os_accuracy.is_some() || !h.os_cpe.is_empty() {
            c.set(
                target,
                Os {
                    name: h.os.clone(),
                    accuracy: h.os_accuracy,
                    cpes: h.os_cpe.clone(),
                },
            );
        }
        // Playtest F4: a host no scan imported was filed by a job.
        let fallback: &[&str] = if h.last_import.is_some() {
            &[NMAP]
        } else {
            &[JOB]
        };
        let sources = host_sources.get(&row).map_or(fallback, Vec::as_slice);
        c.set(target, scan_span(sources, h.first_seen, h.last_seen));
        chunks.here.insert(row, target);
        anchors.insert(row, anchor);
    }

    for s in services {
        let Some(number) = NonZeroU16::new(s.port) else {
            continue;
        };
        if !anchors.contains_key(&s.host_id.0) {
            continue;
        }
        chunks.roll();
        let Some(host) = chunks.host(s.host_id.0, &anchors) else {
            continue;
        };
        let c = &mut chunks.current;
        let port = c.port(host, s.proto, number);
        c.set(
            port,
            Port {
                number: s.port,
                proto: s.proto,
                state: Some(s.state.clone()),
            },
        );
        c.set(
            port,
            Service {
                name: s.name.clone(),
                product: s.product.clone(),
                version: s.version.clone(),
                extra: s.extrainfo.clone(),
                tunnel: s.tunnel.map(|t| t.as_str().to_owned()),
            },
        );
        c.set(port, AssetService { row: s.id.0 });
        c.set(
            port,
            scan_span(&[service_source(s)], s.first_seen, s.last_seen),
        );
    }

    for url in urls {
        chunks.roll();
        discovered(&mut chunks.current, url);
    }
    AssetPlan {
        chunks: chunks.finish(),
        rebuild,
    }
}

/// An asset row's [`Provenance`]: one entry per source that reported it.
fn scan_span(sources: &[&str], first: SystemTime, last: SystemTime) -> Provenance {
    Provenance {
        sources: sources
            .iter()
            .map(|source| SourceSpan {
                source: (*source).to_owned(),
                first: millis(first),
                last: millis(last),
            })
            .collect(),
    }
}

/// One discovered URL: an endpoint with [`Discovered`] under its origin's
/// port (the host by whatever entity answers to the origin's host).
fn discovered(c: &mut Commands, url: &DiscoveredNode) {
    let (Ok(key), Some(number)) = (
        HostKey::parse(&url.origin.host),
        NonZeroU16::new(url.origin.port),
    ) else {
        return;
    };
    let path = if url.path.is_empty() { "/" } else { &url.path };
    let Ok(path) = EndpointPath::new(path.as_bytes()) else {
        return;
    };
    let host = c.host(key);
    let port = c.port(host, Proto::Tcp, number);
    // A tool's hit is a `GET`; an API description says its methods.
    let found = (!url.only_described()).then(|| Method::new(DISCOVERED_METHOD));
    let more = url.described.iter().copied().filter(|m| Some(*m) != found);
    for (method, by_tool) in found
        .map(|m| (m, true))
        .into_iter()
        .chain(more.map(|m| (m, false)))
    {
        let endpoint = c.endpoint(port, method, path.clone());
        c.set(
            endpoint,
            Endpoint {
                method,
                path: path.clone(),
            },
        );
        let (status, source) = if by_tool {
            (url.status, url.source.clone())
        } else {
            (None, crate::assets::API_SOURCE.to_owned())
        };
        c.set(endpoint, Discovered { status, source });
    }
}

/// True when the world's asset mirror is exactly `hosts` and `services`:
/// every row has its own entity, no entity mirrors a row that is not there,
/// and every service sits under its own host. The coverage record calls
/// the asset part mirrored only after this held.
pub fn assets_mirrored(
    world: &World,
    hosts: &[assets::Host],
    services: &[assets::Service],
) -> bool {
    let mut host_of: HashMap<EntityId, i64> = HashMap::new();
    let mut rows: Vec<i64> = Vec::new();
    for (id, mirror) in world.iter::<AssetHost>() {
        host_of.insert(id, mirror.row);
        rows.push(mirror.row);
    }
    rows.sort_unstable();
    let mut want: Vec<i64> = hosts.iter().map(|h| h.id.0).collect();
    want.sort_unstable();
    if rows != want {
        return false;
    }
    let parent: HashMap<i64, i64> = services.iter().map(|s| (s.id.0, s.host_id.0)).collect();
    let mut seen = 0usize;
    for (id, mirror) in world.iter::<AssetService>() {
        let under = world.keys_of(id).iter().find_map(|key| match key {
            Key::Port { host, .. } => host_of.get(host),
            _ => None,
        });
        if under.is_none() || under != parent.get(&mirror.row) {
            return false;
        }
        seen += 1;
    }
    seen == services.len()
}

// ---- findings -------------------------------------------------------------

/// Where a history row a finding stands on went: the endpoint it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowPlace {
    /// The host the row was sent to.
    pub host: String,
    /// The port it was sent to.
    pub port: u16,
    /// Its method.
    pub method: Method,
    /// Its normalised path.
    pub path: EndpointPath,
}

/// The [`RowPlace`] of a stored row; `None` when its request names no
/// endpoint.
pub fn row_place(host: &str, port: u16, request: &[u8]) -> Option<RowPlace> {
    let msg = HttpMessage::request(request.to_vec());
    let (method, path) = request_endpoint(&msg)?;
    Some(RowPlace {
        host: host.to_owned(),
        port,
        method,
        path,
    })
}

/// The commands noting on a request's endpoint that a Replay-as (BK 1.1)
/// sent it as `identity` and what came back
/// ([`Reach`](super::world::components::Reach)). Nothing when the request
/// names no endpoint.
pub fn reached(
    (host, port): (&str, u16),
    request: &[u8],
    identity: &str,
    reached: super::world::components::Reached,
) -> Commands {
    let mut c = Commands::new();
    let (Some(place), Ok(host), Some(port)) = (
        row_place(host, port, request),
        HostKey::parse(host),
        NonZeroU16::new(port),
    ) else {
        return c;
    };
    let host = c.host(host);
    let port = c.port(host, Proto::Tcp, port);
    let endpoint = c.endpoint(port, place.method, place.path);
    let mut reach = super::world::components::Reach::default();
    reach.note(identity, reached);
    c.absorb(endpoint, reach);
    c
}

/// The commands for one finding: its entity with [`Finding`], and `FoundOn`
/// relations to what it names.
///
/// What a finding names follows [`findings::FindingsStore::owners`]: `place`
/// is the finding's row of that query (`None` for a false positive, which
/// sits nowhere), and `rows` are the endpoints of the history rows the place
/// lists (its origin row and its evidence rows). With a place, the finding
/// is found on each asset's host (its port, when the asset names one) and on
/// each of those endpoints. Relations it no longer names are removed.
pub fn finding(
    world: &World,
    finding: &findings::Finding,
    place: Option<&FindingPlace>,
    rows: &[RowPlace],
) -> Commands {
    let mut c = Commands::new();
    let entity = c.upsert(KeySpec::Finding(finding.id));
    c.set(
        entity,
        Finding {
            id: finding.id,
            seq: finding.seq,
            title: finding.draft.title.clone(),
            severity: finding.draft.severity,
            status: finding.draft.status,
            hosts: finding
                .draft
                .assets
                .iter()
                .map(|a| a.host.clone())
                .collect(),
        },
    );
    // Entities the finding stays related to, as the world knows them now.
    let mut keep: Vec<EntityId> = Vec::new();
    // What it names, for the linking system (EG4): it relates the finding
    // to one of these that only appears later, without a findings sync.
    let mut targets = FindingTargets::default();
    if place.is_some() {
        for asset in &finding.draft.assets {
            let Ok(key) = HostKey::parse(&asset.host) else {
                continue;
            };
            targets.push(FindingTarget {
                host: key.clone(),
                port: asset.port.and_then(NonZeroU16::new),
                endpoint: None,
            });
            let mut known = world.lookup(&EntityKey::Host(key.clone()));
            let host = c.host(key);
            let mut target: Target = host.into();
            if let Some(number) = asset.port.and_then(NonZeroU16::new) {
                target = c.port(host, Proto::Tcp, number).into();
                known = known.and_then(|host| {
                    world.lookup(&EntityKey::Port {
                        host,
                        proto: Proto::Tcp,
                        number,
                    })
                });
            }
            c.relate(entity, RelKind::FoundOn, target);
            keep.extend(known);
        }
        for row in rows {
            let (Ok(key), Some(number)) = (HostKey::parse(&row.host), NonZeroU16::new(row.port))
            else {
                continue;
            };
            targets.push(FindingTarget {
                host: key.clone(),
                port: Some(number),
                endpoint: Some((row.method, row.path.clone())),
            });
            let known = world
                .lookup(&EntityKey::Host(key.clone()))
                .and_then(|host| {
                    world.lookup(&EntityKey::Port {
                        host,
                        proto: Proto::Tcp,
                        number,
                    })
                })
                .and_then(|port| {
                    world.lookup(&EntityKey::Endpoint {
                        port,
                        method: row.method,
                        path: row.path.clone(),
                    })
                });
            let host = c.host(key);
            let port = c.port(host, Proto::Tcp, number);
            let endpoint = c.endpoint(port, row.method, row.path.clone());
            c.set(
                endpoint,
                Endpoint {
                    method: row.method,
                    path: row.path.clone(),
                },
            );
            c.relate(entity, RelKind::FoundOn, endpoint);
            keep.extend(known);
        }
    }
    c.set(entity, targets);
    if let Some(id) = world.lookup(&EntityKey::Finding(finding.id)) {
        for old in world.neighbors(id, &RelKind::FoundOn, Dir::Out) {
            if !keep.contains(old) {
                c.unrelate(id, RelKind::FoundOn, *old);
            }
        }
    }
    c
}

/// The commands that remove a deleted finding's entity (none if unknown).
pub fn finding_removed(world: &World, id: findings::FindingId) -> Commands {
    let mut c = Commands::new();
    if let Some(entity) = world.lookup(&EntityKey::Finding(id)) {
        c.despawn(entity);
    }
    c
}

/// True when the world's findings are exactly these `(id, version-free)`
/// summaries: one entity per listed finding and none besides.
pub fn findings_mirrored(world: &World, listed: &[findings::FindingSummary]) -> bool {
    let mut have: Vec<findings::FindingId> = world.iter::<Finding>().map(|(_, f)| f.id).collect();
    let mut want: Vec<findings::FindingId> = listed.iter().map(|f| f.id).collect();
    have.sort_unstable();
    want.sort_unstable();
    have == want
        && listed.iter().all(|s| {
            world
                .lookup(&EntityKey::Finding(s.id))
                .and_then(|id| world.get::<Finding>(id))
                .is_some_and(|f| f.seq == s.seq && f.title == s.title)
        })
}

// ---- credentials ----------------------------------------------------------

/// The commands that make the world's credentials exactly `creds` (the
/// project's whole list, in order): one entity per reference with
/// [`Credential`] (label, kind, user; **never a secret**: a [`CredRef`]
/// holds none) and `AuthenticatesTo` relations to the hosts its hints name.
/// A reference that is gone is despawned.
pub fn credentials(world: &World, creds: &[CredRef]) -> Commands {
    let mut c = Commands::new();
    let wanted: HashSet<&str> = creds.iter().map(|r| r.key.as_str()).collect();
    for (id, old) in world.iter::<Credential>() {
        if !wanted.contains(old.key.as_str()) {
            c.despawn(id);
        }
    }
    for (order, cred) in creds.iter().enumerate() {
        let Ok(key) = KeySpec::credential(&cred.key) else {
            continue;
        };
        let known = EntityKey::credential(&cred.key)
            .ok()
            .and_then(|key| world.lookup(&key));
        let entity = c.upsert(key);
        let (kind, user) = match cred.detail.split_once(" · ") {
            Some((kind, user)) => (kind.to_owned(), Some(user.to_owned())),
            None => (cred.detail.clone(), None),
        };
        c.set(
            entity,
            Credential {
                key: cred.key.clone(),
                label: cred.label.clone(),
                kind,
                user,
                hosts: cred.hosts.clone(),
                order: u32::try_from(order).unwrap_or(u32::MAX),
            },
        );
        let mut keep: Vec<EntityId> = Vec::new();
        for hint in &cred.hosts {
            // A pattern hint (`*.corp`) names no single host.
            let Ok(host) = HostKey::parse(hint) else {
                continue;
            };
            keep.extend(world.lookup(&EntityKey::Host(host.clone())));
            let host = c.host(host);
            c.relate(entity, RelKind::AuthenticatesTo, host);
        }
        if let Some(id) = known {
            for old in world.neighbors(id, &RelKind::AuthenticatesTo, Dir::Out) {
                if !keep.contains(old) {
                    c.unrelate(id, RelKind::AuthenticatesTo, *old);
                }
            }
        }
    }
    c
}

/// True when the world's credentials are exactly `creds`, in order.
pub fn credentials_mirrored(world: &World, creds: &[CredRef]) -> bool {
    let mut have: Vec<&Credential> = world.iter::<Credential>().map(|(_, c)| c).collect();
    have.sort_by_key(|c| c.order);
    have.len() == creds.len()
        && have.iter().zip(creds).all(|(have, want)| {
            have.key == want.key && have.label == want.label && have.hosts == want.hosts
        })
}

// ---- browser observations (BX6) -------------------------------------------

/// The source name of what HEXE's browser captured ([`Provenance`],
/// [`Discovered`]).
pub const BROWSER: &str = "browser";

/// `s` cut to `max` chars.
fn cut_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// The commands that fold the browser-observation store into the world
/// (G4, `docs/ux/hexglass.md` §9.4), for every stored origin:
///
/// - each cookie → `Param(Cookie)` under the port's root endpoint `(*, "/")`
///   (the same natural key as traffic's), with [`Provenance`] `browser` and
///   a [`BrowserCookie`] (no [`Seen`]: the browser sent no request);
/// - the storage → a [`ClientStorage`] on the port;
/// - each endpoint → an endpoint (`GET`, like the tools' discovered URLs)
///   with [`Discovered`] by `browser` and [`Provenance`] `browser`.
///
/// Idempotent: a re-sync of the same rows changes nothing. An origin or a
/// name that has no key is left out.
pub fn browser(origins: &[crate::bridge::observations::OriginObs]) -> Commands {
    use super::world::components::browser_cookie::MAX_VALUE_CHARS;
    let mut c = Commands::new();
    for o in origins {
        let Some(url) = o.url() else {
            continue;
        };
        let (Ok(key), Some(number)) = (HostKey::parse(&url.host), NonZeroU16::new(url.port)) else {
            continue;
        };
        let at = o.captured_ms;
        let host = c.host(key);
        c.set(host, Provenance::once(BROWSER, at));
        let port = c.port(host, Proto::Tcp, number);
        c.set(
            port,
            Port {
                number: url.port,
                proto: Proto::Tcp,
                state: None,
            },
        );
        c.set(port, Provenance::once(BROWSER, at));
        if !o.local.is_empty() || !o.session.is_empty() {
            let keys = |items: &[crate::bridge::capture::StorageObs]| -> Vec<StorageKey> {
                items
                    .iter()
                    .map(|i| StorageKey {
                        key: i.key.clone(),
                        size: i.size,
                        sha256: i.sha256.clone(),
                        jwt: i.jwt,
                        value: i.value.as_deref().map(|v| cut_chars(v, MAX_VALUE_CHARS)),
                    })
                    .collect()
            };
            c.set(
                port,
                ClientStorage {
                    local: keys(&o.local),
                    session: keys(&o.session),
                    at_ms: at,
                },
            );
        }
        if !o.cookies.is_empty() {
            let (method, path) = (Method::any(), EndpointPath::root());
            let root = c.endpoint(port, method, path.clone());
            c.set(root, Endpoint { method, path });
            for k in &o.cookies {
                let Ok(name) = ParamName::new(ParamLocation::Cookie, k.name.as_bytes()) else {
                    continue;
                };
                let param = c.param(root, ParamLocation::Cookie, name.clone());
                c.set(
                    param,
                    Param {
                        location: ParamLocation::Cookie,
                        name,
                    },
                );
                c.set(param, Provenance::once(BROWSER, at));
                c.set(
                    param,
                    BrowserCookie {
                        size: k.size,
                        sha256: k.sha256.clone(),
                        http_only: k.http_only,
                        secure: k.secure,
                        value: k.value.as_deref().map(|v| cut_chars(v, MAX_VALUE_CHARS)),
                        at_ms: at,
                    },
                );
            }
        }
        for e in &o.endpoints {
            let path = if e.path.is_empty() { "/" } else { &e.path };
            let Ok(path) = EndpointPath::new(path.as_bytes()) else {
                continue;
            };
            let method = Method::new(DISCOVERED_METHOD);
            let endpoint = c.endpoint(port, method, path.clone());
            c.set(endpoint, Endpoint { method, path });
            c.set(
                endpoint,
                Discovered {
                    status: None,
                    source: BROWSER.to_owned(),
                },
            );
            c.set(endpoint, Provenance::once(BROWSER, at));
        }
    }
    c
}

// ---- comparing worlds -----------------------------------------------------

/// A world as sorted text lines, one per entity (its durable key, each
/// component by name with the value of the data components) and one per
/// relation. Two worlds built from the same rows give the same lines
/// whatever order the rows arrived in, so tests (and a debug self-check)
/// compare a rebuilt world with a fresh one by this.
pub fn fingerprint(world: &World) -> Vec<String> {
    let name = |id: EntityId| {
        world
            .durable_key(id)
            .map_or_else(|| format!("{id:?}"), |key| key.to_string())
    };
    let mut lines = Vec::new();
    for id in world.entities() {
        let mut line = name(id);
        for component in world.component_names(id) {
            line.push_str(" | ");
            line.push_str(component.as_str());
        }
        if let Some(seen) = world.get::<Seen>(id) {
            line.push_str(&format!(" | {seen:?}"));
        }
        if let Some(provenance) = world.get::<Provenance>(id) {
            let mut sources: Vec<String> = provenance
                .sources
                .iter()
                .map(|s| format!("{}:{}..{}", s.source, s.first, s.last))
                .collect();
            sources.sort();
            line.push_str(&format!(" | from {}", sources.join(",")));
        }
        if let Some(host) = world.get::<Host>(id) {
            let mut names: Vec<String> = host
                .names
                .iter()
                .map(|n| format!("{}{}", n.name, if n.validated { "!" } else { "" }))
                .collect();
            names.sort();
            let mut addresses: Vec<String> =
                host.addresses.iter().map(ToString::to_string).collect();
            addresses.sort();
            line.push_str(&format!(" | host {addresses:?} {names:?}"));
        }
        if let Some(port) = world.get::<Port>(id) {
            line.push_str(&format!(" | state {:?}", port.state));
        }
        if let Some(service) = world.get::<Service>(id) {
            line.push_str(&format!(" | {service:?}"));
        }
        lines.push(line);
    }
    for rel in world.relations().iter(Dir::Out) {
        lines.push(format!(
            "{} -{}-> {}",
            name(rel.from),
            rel.kind,
            name(rel.to)
        ));
    }
    lines.sort();
    lines
}

#[cfg(test)]
#[path = "feed_tests.rs"]
mod tests;
