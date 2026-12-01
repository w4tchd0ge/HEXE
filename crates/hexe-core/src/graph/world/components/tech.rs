//! Technology seen on a port: name and version, with where it was read
//! (design section 11, decision 7).
//!
//! Two sources, both written on the **port** entity:
//!
//! - the `Server` and `X-Powered-By` response headers of recorded traffic
//!   ([`from_traffic`], an ingest system);
//! - the product and version a scan reported, mirrored whenever a
//!   [`Service`] component is set ([`from_service`]).
//!
//! Values are untrusted. They are **stored raw**: control, bidi and
//! zero-width characters are kept (an ESC stays an ESC), each name and
//! version is cut to [`MAX_TEXT`] bytes on a character boundary, and a
//! non-UTF-8 byte becomes U+FFFD; whoever shows them applies the display
//! escaping, so a hostile `Server` value reads `\x1b[2J`, never a bare
//! `[2J` that looks like literal text (QA-EG5-3). A port
//! keeps at most [`MAX_ITEMS`] items: the smallest by name and version, so
//! the same sightings give the same component in any order.
//!
//! Shown nowhere yet (EG5 draws it through the registered title).

use crate::graph::pivot::{HistoryFilter, Pivot, PivotAction, PivotGroup};
use crate::graph::world::change::ChangeLog;
use crate::graph::world::commands::Commands;
use crate::graph::world::component::{CompName, Component};
use crate::graph::world::entity::EntityId;
use crate::graph::world::key::Key;
use crate::graph::world::pivot::{PivotCx, PivotProvider};
use crate::graph::world::systems::{Ingest, Registry};
use crate::graph::world::World;

use super::service::Service;

/// Most items a port's [`Tech`] keeps.
pub const MAX_ITEMS: usize = 8;
/// Longest name or version, in bytes.
pub const MAX_TEXT: usize = 128;
/// Most header lines of a response head looked at.
const MAX_LINES: usize = 128;
/// Most bytes of one header value looked at.
const MAX_VALUE: usize = 1024;
/// Most products read out of one header value.
const MAX_PRODUCTS: usize = 16;

/// Where a [`TechItem`] was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Evidence {
    /// A scan's service detection (nmap's product and version).
    Scan,
    /// A `Server` response header.
    ServerHeader,
    /// An `X-Powered-By` response header.
    PoweredByHeader,
}

/// One technology: a product, perhaps with a version.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct TechItem {
    /// The product name (raw, see the module doc).
    pub name: String,
    /// Its version, when one was given.
    pub version: Option<String>,
    /// Where it was read.
    pub evidence: Evidence,
}

/// The technologies seen on a port. `merge` is a union by name and
/// version.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Tech {
    /// Sorted by name and version, without duplicates, at most
    /// [`MAX_ITEMS`].
    pub items: Vec<TechItem>,
}

impl Tech {
    /// A component of `items`, brought into its canonical form.
    pub fn new(items: Vec<TechItem>) -> Self {
        let mut tech = Self { items };
        tech.canonical();
        tech
    }

    /// Sorts, joins items of one name and version (the smaller evidence
    /// stays) and cuts to the cap.
    fn canonical(&mut self) {
        self.items.sort();
        self.items
            .dedup_by(|later, first| later.name == first.name && later.version == first.version);
        self.items.truncate(MAX_ITEMS);
    }
}

impl Component for Tech {
    const NAME: &'static str = "tech";

    fn merge(&mut self, newer: Self) {
        self.items.extend(newer.items);
        self.canonical();
    }
}

/// Untrusted bytes as stored text: lossy UTF-8, control characters kept
/// for the display's escape model, at most [`MAX_TEXT`] bytes (cut on a
/// character boundary), trimmed.
fn clean(raw: &[u8]) -> String {
    // Four times the cap is more than enough input for `MAX_TEXT` bytes of
    // output, so a huge value is never decoded whole.
    let raw = raw.get(..MAX_TEXT * 4).unwrap_or(raw);
    let mut out = String::new();
    for ch in String::from_utf8_lossy(raw).chars() {
        if out.len() + ch.len_utf8() > MAX_TEXT {
            break;
        }
        out.push(ch);
    }
    out.trim().to_owned()
}

/// The products of one `Server` / `X-Powered-By` value: tokens separated
/// by spaces or commas, `(comments)` skipped, each split into name and
/// version at its first `/`.
fn products(value: &[u8], evidence: Evidence, out: &mut Vec<TechItem>) {
    let value = value.get(..MAX_VALUE).unwrap_or(value);
    let mut depth = 0usize;
    let mut read = 0usize;
    let tokens = value.split(|b| {
        match *b {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        // Everything inside a comment, and its brackets, separates.
        depth > 0 || matches!(*b, b' ' | b'\t' | b',' | b';' | b')')
    });
    for token in tokens {
        if token.is_empty() {
            continue;
        }
        if read >= MAX_PRODUCTS {
            break;
        }
        read += 1;
        let (name, version) = match token.iter().position(|b| *b == b'/') {
            Some(at) => (
                token.get(..at).unwrap_or_default(),
                token.get(at + 1..).unwrap_or_default(),
            ),
            None => (token, &[][..]),
        };
        let name = clean(name);
        if name.is_empty() {
            continue;
        }
        let version = Some(clean(version)).filter(|v| !v.is_empty());
        out.push(TechItem {
            name,
            version,
            evidence,
        });
    }
}

/// The technologies a response head names; empty when it names none.
/// Bounded on any input: see the caps above.
pub fn sniff_headers(head: &[u8]) -> Vec<TechItem> {
    let mut items = Vec::new();
    let lines = head
        .split(|b| *b == b'\n')
        .skip(1) // the status line
        .take(MAX_LINES);
    for line in lines {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            break;
        }
        let Some(colon) = line.iter().position(|b| *b == b':') else {
            continue;
        };
        let name = line.get(..colon).unwrap_or_default().trim_ascii();
        let evidence = if name.eq_ignore_ascii_case(b"server") {
            Evidence::ServerHeader
        } else if name.eq_ignore_ascii_case(b"x-powered-by") {
            Evidence::PoweredByHeader
        } else {
            continue;
        };
        products(
            line.get(colon + 1..).unwrap_or_default(),
            evidence,
            &mut items,
        );
    }
    items
}

/// Reads `Server` / `X-Powered-By` from an ingested response head.
fn from_traffic(msg: &Ingest<'_>, cmds: &mut Commands) {
    let items = sniff_headers(msg.response_head);
    if items.is_empty() {
        return;
    }
    let Some(port) = msg.port_entity(cmds) else {
        return;
    };
    cmds.set(port, Tech::new(items));
}

/// Mirrors a scan's product and version when a `Service` is set.
fn from_service(world: &World, changes: &ChangeLog, cmds: &mut Commands) {
    for id in changes.set_of::<Service>() {
        let Some(service) = world.get::<Service>(id) else {
            continue;
        };
        let Some(name) = service.product.as_deref().map(|p| clean(p.as_bytes())) else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        let version = service
            .version
            .as_deref()
            .map(|v| clean(v.as_bytes()))
            .filter(|v| !v.is_empty());
        cmds.set(
            id,
            Tech::new(vec![TechItem {
                name,
                version,
                evidence: Evidence::Scan,
            }]),
        );
    }
}

/// "Entities with `Tech` offer: filter Traffic to this port."
struct TechPivots {
    requires: [CompName; 1],
}

impl PivotProvider for TechPivots {
    fn id(&self) -> &str {
        "builtin.tech"
    }

    fn requires(&self) -> &[CompName] {
        &self.requires
    }

    fn pivots(&self, cx: &PivotCx<'_>, id: EntityId) -> Vec<Pivot> {
        if cx.env.is_some() {
            // EG5, spec P4: with the stores at hand the port's own provider
            // already offers its traffic; Tech adds a text search per item.
            return mentioning(cx, id);
        }
        let world = cx.world;
        let port = world.keys_of(id).iter().find_map(|key| match key {
            Key::Port { host, number, .. } => Some((*host, number.get())),
            _ => None,
        });
        let Some((host, number)) = port else {
            return Vec::new();
        };
        let hosts: Vec<String> = world
            .keys_of(host)
            .iter()
            .filter_map(|key| match key {
                Key::Host(host) => host
                    .ip()
                    .map(|ip| ip.to_string())
                    .or_else(|| host.dns_name().map(str::to_owned)),
                _ => None,
            })
            .collect();
        if hosts.is_empty() {
            return Vec::new();
        }
        vec![Pivot::new(
            PivotGroup::Related,
            "→ requests to this port",
            PivotAction::FilterHistory(HistoryFilter::requests_under(&hosts, Some(number), None)),
        )]
    }
}

/// Most `Requests mentioning …` rows one port offers.
pub const MENTION_ROWS: usize = 3;
/// The muted note of a `Requests mentioning …` row: it is a text search.
pub const MENTION_NOTE: &str = "any text match, not only headers";

/// Spec P4: `→ requests mentioning <name>`, one per distinct product name
/// (at most [`MENTION_ROWS`]), a text search over the heads (it may match
/// other text, and says so), counted when the caller answered the count.
fn mentioning(cx: &PivotCx<'_>, id: EntityId) -> Vec<Pivot> {
    let Some(tech) = cx.world.get::<Tech>(id) else {
        return Vec::new();
    };
    let cap = cx.env.map(|e| e.caps.count_cap).unwrap_or(500);
    let mut names: Vec<&str> = Vec::new();
    for item in &tech.items {
        let name = item.name.trim();
        if name.is_empty() || names.contains(&name) {
            continue;
        }
        names.push(name);
        if names.len() >= MENTION_ROWS {
            break;
        }
    }
    names
        .into_iter()
        .map(|name| {
            let filter = HistoryFilter {
                text: Some(name.to_owned()),
                ..Default::default()
            };
            let label = format!("→ requests mentioning {name}");
            let action = PivotAction::FilterHistory(filter.clone());
            match cx.count(&filter, cap) {
                Some(n) => Pivot::counted(PivotGroup::Related, label, action, n),
                None => Pivot::new(PivotGroup::Related, label, action),
            }
            .noted(MENTION_NOTE)
        })
        .collect()
}

/// Registers [`Tech`], its two systems and its pivot provider.
pub(super) fn register(r: &mut Registry) {
    r.component::<Tech>().titled("Technology");
    r.ingest_system(from_traffic);
    r.system(from_service).after_set::<Service>();
    r.pivot_provider(TechPivots {
        requires: [CompName::of::<Tech>()],
    });
}

#[cfg(test)]
#[path = "tech_tests.rs"]
mod tests;
