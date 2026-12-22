//! Entity cards (EG5, spec P1–P5): the old card's sections for the kind
//! (store reads: requests, params, cookies, URLs, TLS, SMB, jobs, imports,
//! findings, Next) with the world's facts and the spec's new sections.
//!
//! What comes from the world: a host's addresses and names (with source,
//! `claimed`, `seen in traffic`), `Joined`, `Sources`, `Seen`, the scope
//! reading, `Tech`, the Canary rows and counts, tags and the note, a
//! path's methods, an endpoint's params with `+N elsewhere`, a port's
//! cookies, a param's other endpoints. Text stays raw and capped.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::super::card::{
    cut, cut_to, request_row, CardKey, CardRow, CardValue, FactKind, Section, SectionKind,
};
use super::super::derive::GraphResult;
use super::super::edge::Count;
use super::super::node::NodeId;
use super::super::pivot::{HistoryFilter, PivotAction};
use super::super::world::components::{
    endpoint::EndpointPlace, host::host_spellings, param, tech::Evidence, tech::Tech,
    BrowserCookie, ClientStorage, Discovered, Endpoint, Excluded, Host, InScope, Note, Param,
    Provenance, Seen, Service, StorageKey, Tags, Truncated,
};
use super::super::world::{Dir, EntityId, KeyKind, ParamLocation, RelKind, World};
use super::edit::EditBlock;
use super::entity_ref::{origin_of, EntityRef};
use super::model::{
    BrowserCookieFact, CanaryFact, CookieRow, ElsewhereRow, EntityCard, EntityFact, EntityRow,
    EntitySection, EntitySectionKind, MethodRow, NameFact, ParamRow, ScopeState, StorageRow,
    TechFact, Tracked, ViewKind, NOTE_PREVIEW,
};
use super::neighbors::{canary_marks, descendants, worst_on};
use super::{endpoint_label, lookup, place_text, ref_host_spelling, Target, WorldGraph};

/// Most names of a host a card lists (and checks for traffic).
const NAMES: usize = 24;
/// Most sources a `Sources` fact lists.
const SOURCES: usize = 16;
/// Most chars of one source name.
const SOURCE_CHARS: usize = 64;
/// Most rows of a param's `Same name elsewhere` section (spec P3).
const ELSEWHERE_ROWS: usize = 25;
/// Most tech items a fact carries (the store keeps at most 8 per port).
const TECH_ITEMS: usize = 8;
/// Most Methods rows of a path card whose status is read (one one-row
/// history read each); later rows show none.
const METHOD_STATUS_READS: usize = 32;

/// Unix milliseconds as a time (the epoch for a negative value).
fn at_ms(ms: i64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(u64::try_from(ms).unwrap_or(0))
}

/// The world facts every taggable entity carries: seen, sources, tags,
/// note.
fn common_facts(world: &World, id: EntityId) -> (Vec<EntityFact>, Vec<EntityFact>) {
    let mut head = Vec::new();
    if let Some(p) = world.get::<Provenance>(id) {
        let sources: Vec<String> = p
            .sources
            .iter()
            .take(SOURCES)
            .map(|s| cut_to(&s.source, SOURCE_CHARS))
            .collect();
        if !sources.is_empty() {
            head.push(EntityFact::Sources(sources));
        }
    }
    if let Some(s) = world.get::<Seen>(id) {
        head.push(EntityFact::Seen {
            first: at_ms(s.first),
            last: at_ms(s.last),
            count: s.count,
        });
    }
    let mut tail = Vec::new();
    if let Some(t) = world.get::<Tags>(id) {
        if !t.tags.is_empty() {
            tail.push(EntityFact::Tags(
                t.tags
                    .iter()
                    .map(|tag| (cut(tag), Tags::is_valid(tag)))
                    .collect(),
            ));
        }
    }
    if let Some(n) = world.get::<Note>(id) {
        if !n.text.is_empty() {
            let mut end = n.text.len().min(NOTE_PREVIEW);
            while end > 0 && !n.text.is_char_boundary(end) {
                end -= 1;
            }
            tail.push(EntityFact::Note {
                text: n.text.get(..end).unwrap_or_default().to_owned(),
                bytes: n.text.len(),
            });
        }
    }
    (head, tail)
}

/// The scope reading of `id` (its markers, else those of `fallback`) and
/// the deciding rule over `hosts` ([`crate::scope::Scope::host_rule`]).
fn scope_fact(
    world: &World,
    id: EntityId,
    fallback: Option<EntityId>,
    hosts: &[String],
    scope: Option<&crate::scope::SharedScope>,
) -> Option<EntityFact> {
    let scope = scope?.get();
    let marked = |e: EntityId| {
        if world.has::<Excluded>(e) {
            Some(ScopeState::Excluded)
        } else if world.has::<InScope>(e) {
            Some(ScopeState::In)
        } else {
            None
        }
    };
    let state = marked(id)
        .or_else(|| fallback.and_then(marked))
        .unwrap_or(ScopeState::Neither);
    let rule = hosts
        .iter()
        .find_map(|h| scope.host_rule(h).map(|(_, r)| cut(&r.host.to_string())));
    Some(EntityFact::Scope {
        state,
        rule,
        rules_enabled: !scope.is_empty(),
    })
}

/// The tech items of `ports`, each once, an item equal to `product` left
/// out (spec P4: not repeated under `Product`).
fn tech_fact(
    world: &World,
    ports: &[EntityId],
    product: Option<(&str, Option<&str>)>,
) -> Option<EntityFact> {
    let mut items: Vec<TechFact> = Vec::new();
    for p in ports {
        let Some(tech) = world.get::<Tech>(*p) else {
            continue;
        };
        for item in &tech.items {
            if product.is_some_and(|(n, v)| n == item.name && v == item.version.as_deref()) {
                continue;
            }
            if items
                .iter()
                .any(|i| i.name == item.name && i.version == item.version)
            {
                continue;
            }
            let (read_from, claimed) = match item.evidence {
                Evidence::Scan => ("scan", false),
                Evidence::ServerHeader => ("Server header", true),
                Evidence::PoweredByHeader => ("X-Powered-By header", true),
            };
            items.push(TechFact {
                name: item.name.clone(),
                version: item.version.clone(),
                read_from,
                claimed,
            });
            if items.len() >= TECH_ITEMS {
                return Some(EntityFact::Tech(items));
            }
        }
    }
    (!items.is_empty()).then_some(EntityFact::Tech(items))
}

/// How many endpoints among `under` reflect a canary (a response hit).
fn canary_endpoints(world: &World, under: &[EntityId]) -> usize {
    under
        .iter()
        .filter(|e| world.has::<Endpoint>(**e))
        .filter(|e| canary_marks(world, **e).iter().any(|m| m.response))
        .count()
}

/// The source word of a host name (`cert` is shown `certificate`).
fn source_word(source: &str) -> String {
    match source {
        "cert" => "certificate".to_owned(),
        other => cut_to(other, SOURCE_CHARS),
    }
}

/// The world part of a host card, read under the lock.
struct HostPart {
    hosts: Vec<String>,
    addresses: Vec<String>,
    names: Vec<NameFact>,
    kinds: Vec<String>,
    head: Vec<EntityFact>,
    tail: Vec<EntityFact>,
}

fn host_part(
    world: &World,
    id: EntityId,
    spelling: &str,
    scope: Option<&crate::scope::SharedScope>,
) -> HostPart {
    let host = world.get::<Host>(id).cloned().unwrap_or_default();
    let mut hosts = host_spellings(world, id);
    hosts.retain(|h| h != spelling);
    hosts.insert(0, spelling.to_owned());
    let names: Vec<NameFact> = host
        .names
        .iter()
        .take(NAMES)
        .map(|n| {
            let source = source_word(&n.source);
            NameFact {
                name: cut(&n.name),
                claimed: matches!(source.as_str(), "ptr" | "certificate"),
                source,
                validated: n.validated,
                seen_in_traffic: false,
            }
        })
        .collect();
    let mut kinds: Vec<String> = Vec::new();
    if let Some(p) = world.get::<Provenance>(id) {
        for s in &p.sources {
            let kind = if crate::graph::feed::is_asset_source(&s.source) {
                "scan"
            } else {
                "traffic"
            };
            if !kinds.iter().any(|k| k == kind) {
                kinds.push(kind.to_owned());
            }
        }
    }
    kinds.sort_by_key(|k| k != "scan");
    let under = descendants(world, id);
    let ports: Vec<EntityId> = world.neighbors(id, &RelKind::Contains, Dir::Out).to_vec();
    let (mut head, tail) = common_facts(world, id);
    head.extend(scope_fact(world, id, None, &hosts, scope));
    head.extend(tech_fact(world, &ports, None));
    let reflecting = canary_endpoints(world, &under);
    if reflecting > 0 {
        head.push(EntityFact::CanaryEndpoints(reflecting));
    }
    HostPart {
        hosts,
        addresses: host.addresses.iter().map(ToString::to_string).collect(),
        names,
        kinds,
        head,
        tail,
    }
}

/// The `Joined` fact (spec P1): when the host came from two or more kinds
/// of source, the name that joined them (a recorded name traffic used,
/// preferring one a scan, certificate or PTR gave) and its source.
fn joined(names: &[NameFact], kinds: &[String], has_address: bool) -> Option<EntityFact> {
    if kinds.len() < 2 || !has_address {
        return None;
    }
    let by = names
        .iter()
        .filter(|n| n.seen_in_traffic)
        .find(|n| n.source != crate::graph::feed::TRAFFIC)
        .or_else(|| names.iter().find(|n| n.seen_in_traffic))?;
    Some(EntityFact::Joined {
        name: by.name.clone(),
        source: by.source.clone(),
        claimed: by.claimed,
        kinds: kinds.to_vec(),
    })
}

/// The facts of an old card that the world replaces.
fn replaced(kind: FactKind) -> bool {
    matches!(
        kind,
        FactKind::Address
            | FactKind::Names
            | FactKind::Unverified
            | FactKind::Seen
            | FactKind::Scope
    )
}

/// Facts section: world facts first, then the old card's facts the world
/// does not replace, then the world's tail facts.
fn facts_section(
    head: Vec<EntityFact>,
    base: Option<&Section>,
    tail: Vec<EntityFact>,
) -> EntitySection {
    let mut rows: Vec<EntityRow> = head.into_iter().map(EntityRow::Fact).collect();
    if let Some(base) = base {
        for r in &base.rows {
            if let CardRow::Fact { kind, .. } = r {
                if replaced(*kind) {
                    continue;
                }
            }
            rows.push(EntityRow::Base(r.clone()));
        }
    }
    rows.extend(tail.into_iter().map(EntityRow::Fact));
    EntitySection::new(EntitySectionKind::Base(SectionKind::Facts), rows, None)
}

/// The old sections after Facts, wrapped.
fn rest(sections: &[Section]) -> Vec<EntitySection> {
    sections
        .iter()
        .filter(|s| s.kind != SectionKind::Facts)
        .cloned()
        .map(EntitySection::from_base)
        .collect()
}

/// The one location label every card and the Graph view show for a
/// param (UX review 12: `json`, never `body.json.value` on one card and
/// `json` on the next): [`ParamLocation::as_str`] of the taxonomy's
/// location, `param` for a taxonomy that names none.
pub fn location_label(taxonomy: &str) -> &'static str {
    location_of(taxonomy).map_or("param", ParamLocation::as_str)
}

/// The location word of an old param row's taxonomy (`param.value` →
/// `query`).
fn location_of(taxonomy: &str) -> Option<ParamLocation> {
    let base = taxonomy.split(':').next().unwrap_or_default();
    let mut parts = base.split('.');
    match (parts.next()?, parts.next()) {
        ("param", _) => Some(ParamLocation::Query),
        ("cookie", _) => Some(ParamLocation::Cookie),
        ("body", Some("form")) => Some(ParamLocation::Form),
        ("body", Some("json")) => Some(ParamLocation::Json),
        ("body", Some("multipart")) => Some(ParamLocation::Multipart),
        ("body", Some("xml")) => Some(ParamLocation::Xml),
        _ => None,
    }
}

/// One param entity of an endpoint, read under the lock.
struct ParamPart {
    entity: EntityRef,
    location: ParamLocation,
    name: String,
    elsewhere: Count,
}

impl WorldGraph<'_> {
    /// The card of `r` (one bounded call; a ref whose rows are gone gives a
    /// card with no sections, never an error).
    pub async fn card(&self, r: &EntityRef) -> GraphResult<EntityCard> {
        let view = self.resolve(r).await?;
        let target = self.read(|world| lookup(world, r));
        let mut sections = match (&target, view.kind) {
            (Target::One(id, KeyKind::Host), _) => self.host_card(r, *id).await?,
            (Target::One(id, KeyKind::Port), _) => self.port_card(r, *id).await?,
            (Target::One(id, KeyKind::Endpoint), _) => self.endpoint_card(*id).await?,
            (Target::One(id, KeyKind::Param), _) => self.param_card(r, *id).await?,
            (Target::Path { endpoints, .. }, _) if endpoints.len() == 1 => {
                self.endpoint_card(endpoints[0]).await?
            }
            (Target::Path { endpoints, .. }, _) => self.path_card(r, endpoints).await?,
            (Target::Name(ids), _) => self.name_card(r, ids).await?,
            _ => self.old_card(r, &view.tracked).await?,
        };
        // An old Params section (a path's, a store-derived node's) reads
        // its locations in the same words as the endpoint card's.
        let cap = self.caps().param_cap;
        for s in &mut sections {
            *s = labelled_params(
                std::mem::replace(s, EntitySection::new(s.kind, Vec::new(), None)),
                cap,
            );
        }
        sections.retain(|s| !s.rows.is_empty());
        let place = match &target {
            Target::One(id, KeyKind::Endpoint) => {
                self.read(|w| EndpointPlace::of(w, *id).map(|p| place_text(&p)))
            }
            Target::One(id, KeyKind::Param) => self.read(|w| {
                param::param_endpoint(w, *id)
                    .and_then(|e| EndpointPlace::of(w, e))
                    .map(|p| place_text(&p))
            }),
            _ => None,
        };
        let (title, kind) = match &target {
            Target::Path { endpoints, .. } if endpoints.len() == 1 => {
                let t = self.read(|w| endpoint_label(w, endpoints[0]));
                (
                    t.unwrap_or_else(|| view.node.label.clone()),
                    ViewKind::Endpoint,
                )
            }
            _ => (view.node.label.clone(), view.kind),
        };
        // EG5b review: a menu on this card shows why an edit is refused.
        let edit_block = self
            .world
            .read(|w, c| EditBlock::of(w, &target, &c.overlay));
        Ok(EntityCard {
            entity: r.clone(),
            title,
            kind,
            place,
            sections,
            building: view.building,
            edit_block,
        })
    }

    /// The old card of a node, wrapped; a host or service the world does
    /// not hold says so first (spec P1 `Not tracked as a host · <reason>`).
    async fn old_card(&self, r: &EntityRef, tracked: &Tracked) -> GraphResult<Vec<EntitySection>> {
        let Some(node) = r.to_node() else {
            return Ok(Vec::new());
        };
        let card = self.graph.card(&CardKey::of(node.clone())).await?;
        let mut out = Vec::new();
        if let (Tracked::NotTracked(why), NodeId::Host(_) | NodeId::Service { .. }) =
            (tracked, &node)
        {
            let base = card.section(&SectionKind::Facts);
            let mut facts = vec![EntityRow::Fact(EntityFact::NotTracked(why.clone()))];
            if let Some(base) = base {
                facts.extend(base.rows.iter().cloned().map(EntityRow::Base));
            }
            out.push(EntitySection::new(
                EntitySectionKind::Base(SectionKind::Facts),
                facts,
                None,
            ));
            out.extend(rest(&card.sections));
        } else {
            out.extend(card.sections.into_iter().map(EntitySection::from_base));
        }
        Ok(out)
    }

    async fn host_card(&self, r: &EntityRef, id: EntityId) -> GraphResult<Vec<EntitySection>> {
        let scope = self.graph.scope_ref().cloned();
        let part = self.read(|world| {
            let spelling =
                ref_host_spelling(world, r, &Target::One(id, KeyKind::Host)).unwrap_or_default();
            host_part(world, id, &spelling, scope.as_ref())
        });
        let HostPart {
            hosts,
            addresses,
            mut names,
            kinds,
            head,
            tail,
        } = part;
        for n in &mut names {
            let filter = HistoryFilter {
                host: Some(n.name.clone()),
                ..Default::default()
            };
            n.seen_in_traffic = self.count(&filter, 1).await?.value() > 0;
        }
        // The old card's asset rows match an address or a validated name:
        // ask by the first address when there is one, the other spellings
        // as the traffic names it joins.
        let base_host = addresses
            .first()
            .cloned()
            .unwrap_or_else(|| hosts[0].clone());
        let also: Vec<String> = hosts.iter().filter(|h| **h != base_host).cloned().collect();
        let card = self
            .graph
            .card(&CardKey {
                node: NodeId::Host(base_host),
                also_hosts: also,
            })
            .await?;
        let mut facts = Vec::new();
        if !addresses.is_empty() {
            facts.push(EntityFact::Address(addresses.clone()));
        }
        let join = joined(&names, &kinds, !addresses.is_empty());
        if !names.is_empty() {
            facts.push(EntityFact::Names(names));
        }
        facts.extend(join);
        facts.extend(head);
        let mut out = vec![facts_section(
            facts,
            card.section(&SectionKind::Facts),
            tail,
        )];
        out.extend(rest(&card.sections));
        Ok(out)
    }

    async fn port_card(&self, r: &EntityRef, id: EntityId) -> GraphResult<Vec<EntitySection>> {
        let scope = self.graph.scope_ref().cloned();
        let read = self.read(|world| {
            let host = world.ancestors(id, &RelKind::Contains).first().copied();
            let mut hosts = host.map(|h| host_spellings(world, h)).unwrap_or_default();
            if let Some(NodeId::Service { host: h, .. }) = r.to_node() {
                hosts.retain(|x| x != &h);
                hosts.insert(0, h);
            }
            let port = world
                .get::<super::super::world::components::Port>(id)
                .map(|p| p.number)
                .or_else(|| match r.to_node() {
                    Some(NodeId::Service { port, .. }) => Some(port),
                    _ => None,
                })
                .unwrap_or(0);
            let svc = world.get::<Service>(id).cloned();
            let product = svc.as_ref().and_then(|s| s.product.clone());
            let version = svc.as_ref().and_then(|s| s.version.clone());
            let (mut head, tail) = common_facts(world, id);
            head.extend(scope_fact(world, id, host, &hosts, scope.as_ref()));
            head.extend(tech_fact(
                world,
                &[id],
                product.as_deref().map(|p| (p, version.as_deref())),
            ));
            let under = descendants(world, id);
            let reflecting = canary_endpoints(world, &under);
            if reflecting > 0 {
                head.push(EntityFact::CanaryEndpoints(reflecting));
            }
            if world.has::<Truncated>(id) {
                head.push(EntityFact::Truncated);
            }
            let cookies = port_cookies(world, id);
            let storage = world
                .get::<ClientStorage>(id)
                .map(storage_rows)
                .unwrap_or_default();
            let addresses: Vec<String> = host
                .and_then(|h| world.get::<Host>(h))
                .map(|h| h.addresses.iter().map(ToString::to_string).collect())
                .unwrap_or_default();
            (hosts, port, head, tail, cookies, storage, addresses)
        });
        let (hosts, port, head, tail, cookies, storage, addresses) = read;
        let base_host = addresses
            .first()
            .cloned()
            .or_else(|| hosts.first().cloned())
            .unwrap_or_default();
        let also: Vec<String> = hosts.iter().filter(|h| **h != base_host).cloned().collect();
        let card = self
            .graph
            .card(&CardKey {
                node: NodeId::Service {
                    host: base_host,
                    port,
                },
                also_hosts: also,
            })
            .await?;
        let mut out = vec![facts_section(head, card.section(&SectionKind::Facts), tail)];
        let n = cookies.len();
        out.push(EntitySection::new(
            EntitySectionKind::PortCookies,
            cookies.into_iter().map(EntityRow::Cookie).collect(),
            Some(Count::Exact(n)),
        ));
        if !storage.is_empty() {
            let n = storage.len();
            out.push(EntitySection::new(
                EntitySectionKind::ClientStorage,
                storage.into_iter().map(EntityRow::Storage).collect(),
                Some(Count::Exact(n)),
            ));
        }
        out.extend(rest(&card.sections));
        Ok(out)
    }

    async fn endpoint_card(&self, id: EntityId) -> GraphResult<Vec<EntitySection>> {
        let scope = self.graph.scope_ref().cloned();
        let read = self.read(|world| {
            let place = EndpointPlace::of(world, id)?;
            let host = world.ancestors(id, &RelKind::Contains).get(1).copied();
            let (mut head, tail) = common_facts(world, id);
            head.extend(scope_fact(world, id, host, &place.hosts, scope.as_ref()));
            if let (None, Some(d)) = (world.get::<Seen>(id), world.get::<Discovered>(id)) {
                head.push(EntityFact::NotTracked(super::neighbors::unseen_word(d)));
            }
            let marks = canary_marks(world, id);
            let params: Vec<ParamPart> = world
                .neighbors(id, &RelKind::Contains, Dir::Out)
                .iter()
                .filter_map(|p| {
                    let data = world.get::<Param>(*p)?;
                    Some(ParamPart {
                        entity: EntityRef::Entity(world.durable_key(*p)?),
                        location: data.location,
                        name: data.display_name(),
                        elsewhere: param::same_name_elsewhere(world, *p).1,
                    })
                })
                .collect();
            let truncated = world.has::<Truncated>(id);
            Some((place, head, tail, marks, params, truncated))
        });
        let Some((place, head, tail, marks, params, truncated)) = read else {
            return Ok(Vec::new());
        };
        let host = place.hosts.first().cloned().unwrap_or_default();
        let origin = origin_of(&host, place.port);
        let also: Vec<String> = place.hosts.iter().skip(1).cloned().collect();
        let method = (!place.is_cookie_root()).then(|| place.method.as_str().to_owned());
        let base = self
            .graph
            .endpoint_card_for(&origin, place.path.as_str(), &also, method.as_deref())
            .await?;
        let base_facts = base.iter().find(|s| s.kind == SectionKind::Facts);
        let mut out = vec![facts_section(head, base_facts, tail)];
        out.push(canary_section(marks));
        for s in &base {
            match s.kind {
                SectionKind::Facts => {}
                SectionKind::Params => {
                    out.push(params_section(&params, s, self.caps().param_cap, truncated))
                }
                _ => out.push(EntitySection::from_base(s.clone())),
            }
        }
        if !base.iter().any(|s| s.kind == SectionKind::Params) && !params.is_empty() {
            let empty = Section {
                kind: SectionKind::Params,
                total: None,
                rows: Vec::new(),
                more: None,
            };
            let at = out.len().min(3);
            out.insert(
                at,
                params_section(&params, &empty, self.caps().param_cap, truncated),
            );
        }
        Ok(out)
    }

    async fn path_card(
        &self,
        r: &EntityRef,
        endpoints: &[EntityId],
    ) -> GraphResult<Vec<EntitySection>> {
        let read: Vec<(MethodRow, Option<EndpointPlace>)> = self.read(|world| {
            endpoints
                .iter()
                .filter_map(|e| {
                    let ep = world.get::<Endpoint>(*e)?;
                    let seen = world.get::<Seen>(*e).map(|s| s.count);
                    let unseen = match (seen, world.get::<Discovered>(*e)) {
                        (None, Some(d)) => Some((d.source.clone(), d.status)),
                        _ => None,
                    };
                    let place = seen.and_then(|_| EndpointPlace::of(world, *e));
                    let row = MethodRow {
                        entity: EntityRef::Entity(world.durable_key(*e)?),
                        method: ep.method.as_str().to_owned(),
                        requests: seen,
                        status: None,
                        unseen,
                        worst: worst_on(world, *e),
                    };
                    Some((row, place))
                })
                .collect()
        });
        // QA-EG5-12: each requested method's status from its own newest
        // request (one one-row read each, at most `METHOD_STATUS_READS`),
        // not from the rows the card's newest sample happens to list.
        let mut methods: Vec<MethodRow> = Vec::with_capacity(read.len());
        for (i, (mut row, place)) in read.into_iter().enumerate() {
            if let Some(place) = place.filter(|_| i < METHOD_STATUS_READS) {
                row.status = self
                    .graph
                    .newest_status(&place.hosts, place.port, place.path.as_str(), &row.method)
                    .await?;
            }
            methods.push(row);
        }
        let Some(node) = r.to_node() else {
            return Ok(Vec::new());
        };
        let card = self.graph.card(&CardKey::of(node)).await?;
        let mut out = Vec::new();
        if methods.is_empty() {
            // Past the cap (or not read yet): the path from the database.
            let n = card
                .section(&SectionKind::Requests)
                .and_then(|s| s.total)
                .unwrap_or_default();
            let mut facts = vec![EntityRow::Fact(EntityFact::NotTracked(format!(
                "not tracked per method · {} requests",
                n.label()
            )))];
            if let Some(base) = card.section(&SectionKind::Facts) {
                facts.extend(base.rows.iter().cloned().map(EntityRow::Base));
            }
            out.push(EntitySection::new(
                EntitySectionKind::Base(SectionKind::Facts),
                facts,
                None,
            ));
            out.extend(rest(&card.sections));
            return Ok(out);
        }
        let n = methods.len();
        out.push(EntitySection::new(
            EntitySectionKind::Methods,
            methods.into_iter().map(EntityRow::Method).collect(),
            Some(Count::Exact(n)),
        ));
        out.extend(card.sections.into_iter().map(EntitySection::from_base));
        Ok(out)
    }

    async fn param_card(&self, r: &EntityRef, id: EntityId) -> GraphResult<Vec<EntitySection>> {
        let read = self.read(|world| {
            let data = world.get::<Param>(id)?.clone();
            let endpoint = param::param_endpoint(world, id)?;
            let place = EndpointPlace::of(world, endpoint)?;
            let (head, tail) = common_facts(world, id);
            let marks = canary_marks(world, id);
            let (others, total) = param::same_name_elsewhere(world, id);
            let rows: Vec<ElsewhereRow> = others
                .iter()
                .take(ELSEWHERE_ROWS)
                .filter_map(|o| {
                    let p = world.get::<Param>(*o)?;
                    let at =
                        param::param_endpoint(world, *o).and_then(|e| endpoint_label(world, e))?;
                    Some(ElsewhereRow {
                        entity: EntityRef::Entity(world.durable_key(*o)?),
                        endpoint: at,
                        location: p.location.as_str().to_owned(),
                        requests: world.get::<Seen>(*o).map_or(0, |s| s.count),
                    })
                })
                .collect();
            Some((data, place, head, tail, marks, rows, total))
        });
        let Some((data, place, head, tail, marks, rows, total)) = read else {
            return Ok(Vec::new());
        };
        let name = data.display_name();
        let host = place.hosts.first().cloned().unwrap_or_default();
        let origin = origin_of(&host, place.port);
        let also: Vec<String> = place.hosts.iter().skip(1).cloned().collect();
        let method = (!place.is_cookie_root()).then(|| place.method.as_str().to_owned());
        let base = self
            .graph
            .endpoint_card_for(&origin, place.path.as_str(), &also, method.as_deref())
            .await?;
        // Values: the old endpoint card's row for this name and location.
        let values: Vec<EntityRow> = base
            .iter()
            .filter(|s| s.kind == SectionKind::Params)
            .flat_map(|s| s.rows.iter())
            .find_map(|row| match row {
                CardRow::Param {
                    taxonomy,
                    name: n,
                    values,
                    ..
                } if location_of(taxonomy) == Some(data.location) && *n == cut_to(&name, 64) => {
                    Some(values.clone())
                }
                _ => None,
            })
            .unwrap_or_default()
            .into_iter()
            .map(|v: CardValue| {
                EntityRow::Base(CardRow::Value {
                    node: NodeId::ParamValue {
                        name: name.clone(),
                        value: v.text.clone(),
                    },
                    name: cut_to(&name, 64),
                    value: v,
                    detail: String::new(),
                })
            })
            .collect();
        let mut filter = if place.is_cookie_root() {
            HistoryFilter::requests_under(&place.hosts, Some(place.port), None)
        } else {
            place.requests()
        };
        filter.text = Some(format!("{name}="));
        filter.search_bodies =
            !matches!(data.location, ParamLocation::Query | ParamLocation::Cookie);
        let (sample, n) = self.sample(&filter).await?;
        let mut requests = EntitySection::new(
            EntitySectionKind::Base(SectionKind::Requests),
            sample
                .iter()
                .map(|s| EntityRow::Base(request_row(s, Vec::new())))
                .collect(),
            Some(n),
        );
        requests.more = Some(PivotAction::FilterHistory(filter));
        let next: Vec<EntityRow> = self
            .pivots(r)
            .await?
            .into_iter()
            .filter(|p| !matches!(p.action, PivotAction::FocusNode(_)))
            .map(|p| EntityRow::Base(CardRow::Next(p)))
            .collect();
        let mut out = vec![facts_section(head, None, tail)];
        let nv = values.len();
        out.push(EntitySection::new(
            EntitySectionKind::Values,
            values,
            Some(Count::Exact(nv)),
        ));
        out.push(EntitySection::new(
            EntitySectionKind::SameNameElsewhere,
            rows.into_iter().map(EntityRow::Elsewhere).collect(),
            Some(total),
        ));
        out.push(requests);
        out.push(canary_section(marks));
        if let Some(f) = base.iter().find(|s| s.kind == SectionKind::Findings) {
            out.push(EntitySection::from_base(f.clone()));
        }
        out.push(EntitySection::new(
            EntitySectionKind::Base(SectionKind::Next),
            next,
            None,
        ));
        Ok(out)
    }

    async fn name_card(&self, r: &EntityRef, ids: &[EntityId]) -> GraphResult<Vec<EntitySection>> {
        let rows: Vec<ElsewhereRow> = self.read(|world| {
            ids.iter()
                .take(ELSEWHERE_ROWS)
                .filter_map(|o| {
                    let p = world.get::<Param>(*o)?;
                    let at =
                        param::param_endpoint(world, *o).and_then(|e| endpoint_label(world, e))?;
                    Some(ElsewhereRow {
                        entity: EntityRef::Entity(world.durable_key(*o)?),
                        endpoint: at,
                        location: p.location.as_str().to_owned(),
                        requests: world.get::<Seen>(*o).map_or(0, |s| s.count),
                    })
                })
                .collect()
        });
        let mut out = self.old_card(r, &Tracked::Store).await?;
        let total = if ids.len() >= param::ELSEWHERE_CAP {
            Count::AtLeast(ids.len())
        } else {
            Count::Exact(ids.len())
        };
        let at = out
            .iter()
            .position(|s| s.kind == EntitySectionKind::Base(SectionKind::Next))
            .unwrap_or(out.len());
        out.insert(
            at,
            EntitySection::new(
                EntitySectionKind::SameNameElsewhere,
                rows.into_iter().map(EntityRow::Elsewhere).collect(),
                Some(total),
            ),
        );
        Ok(out)
    }
}

/// The Canary section of an endpoint or param (spec P4).
fn canary_section(marks: Vec<CanaryFact>) -> EntitySection {
    let n = marks.len();
    EntitySection::new(
        EntitySectionKind::Canary,
        marks.into_iter().map(EntityRow::Canary).collect(),
        Some(Count::Exact(n)),
    )
}

/// The endpoint card's Params (spec P3): one row per param entity (its
/// values from the old card's row of that name and location), then the
/// old rows no entity matched; `+N elsewhere` on each.
fn params_section(
    params: &[ParamPart],
    base: &Section,
    cap: usize,
    truncated: bool,
) -> EntitySection {
    let old: Vec<(Option<ParamLocation>, &str, &Vec<CardValue>, Count)> = base
        .rows
        .iter()
        .filter_map(|r| match r {
            CardRow::Param {
                taxonomy,
                name,
                values,
                distinct,
            } => Some((location_of(taxonomy), name.as_str(), values, *distinct)),
            _ => None,
        })
        .collect();
    let mut used = vec![false; old.len()];
    let mut rows = Vec::new();
    for p in params
        .iter()
        .filter(|p| p.location != ParamLocation::Cookie)
    {
        let shown = cut_to(&p.name, 64);
        let hit = old
            .iter()
            .position(|(l, n, _, _)| *l == Some(p.location) && *n == shown);
        let (values, distinct) = match hit {
            Some(i) => {
                if let Some(u) = used.get_mut(i) {
                    *u = true;
                }
                old.get(i)
                    .map(|(_, _, v, d)| ((*v).clone(), *d))
                    .unwrap_or_default()
            }
            None => (Vec::new(), Count::Exact(0)),
        };
        rows.push(ParamRow {
            entity: Some(p.entity.clone()),
            location: p.location.as_str().to_owned(),
            name: shown,
            values,
            distinct,
            elsewhere: p.elsewhere,
        });
    }
    for (i, (l, n, v, d)) in old.iter().enumerate() {
        if used.get(i).copied().unwrap_or(true) {
            continue;
        }
        rows.push(ParamRow {
            entity: None,
            location: l.map_or("param", ParamLocation::as_str).to_owned(),
            name: (*n).to_owned(),
            values: (*v).clone(),
            distinct: *d,
            elsewhere: Count::Exact(0),
        });
    }
    let n = rows.len();
    let total = if truncated || base.total.is_some_and(Count::is_capped) || n > cap {
        Count::AtLeast(n.min(cap))
    } else {
        Count::Exact(n)
    };
    rows.truncate(cap);
    EntitySection::new(
        EntitySectionKind::Base(SectionKind::Params),
        rows.into_iter().map(EntityRow::Param).collect(),
        Some(total),
    )
}

/// `s` with its old [`CardRow::Param`] rows (taxonomy spellings) turned
/// into [`ParamRow`]s with the [`location_label`] words, in place; any other
/// section as it was.
fn labelled_params(s: EntitySection, cap: usize) -> EntitySection {
    let old_param = |r: &EntityRow| matches!(r, EntityRow::Base(CardRow::Param { .. }));
    if s.kind != EntitySectionKind::Base(SectionKind::Params) || !s.rows.iter().any(old_param) {
        return s;
    }
    let base = Section {
        kind: SectionKind::Params,
        total: s.total,
        rows: s
            .rows
            .iter()
            .filter_map(|r| match r {
                EntityRow::Base(row @ CardRow::Param { .. }) => Some(row.clone()),
                _ => None,
            })
            .collect(),
        more: None,
    };
    let mut out = params_section(&[], &base, cap, false);
    // Rows that are already world rows stay, after the converted ones.
    out.rows
        .extend(s.rows.into_iter().filter(|r| !old_param(r)));
    out.total = s.total.or(out.total);
    out.more = s.more;
    out
}

/// The cookies of a port (cookie params under its root endpoint).
/// A port's client storage as card rows (BX6): `local` keys, then
/// `session` ones, in the captured order.
fn storage_rows(s: &ClientStorage) -> Vec<StorageRow> {
    let row = |area: &'static str, k: &StorageKey| StorageRow {
        area,
        key: cut_to(&k.key, 64),
        size: k.size,
        jwt: k.jwt,
        digest: k.sha256.chars().take(8).collect(),
        value: k
            .value
            .as_deref()
            .map(|v| crate::graph::card::CardValue::of(&k.key, v, true)),
    };
    s.local
        .iter()
        .map(|k| row("local", k))
        .chain(s.session.iter().map(|k| row("session", k)))
        .collect()
}

fn port_cookies(world: &World, port: EntityId) -> Vec<CookieRow> {
    let mut out = Vec::new();
    for e in world.neighbors(port, &RelKind::Contains, Dir::Out) {
        if !world
            .get::<Endpoint>(*e)
            .is_some_and(|ep| ep.method == super::super::world::Method::any())
        {
            continue;
        }
        for p in world.neighbors(*e, &RelKind::Contains, Dir::Out) {
            let Some(data) = world.get::<Param>(*p) else {
                continue;
            };
            if data.location != ParamLocation::Cookie {
                continue;
            }
            let Some(key) = world.durable_key(*p) else {
                continue;
            };
            let name = cut_to(&data.display_name(), 64);
            let browser = world.get::<BrowserCookie>(*p).map(|b| BrowserCookieFact {
                http_only: b.http_only,
                secure: b.secure,
                size: b.size,
                digest: b.sha256.chars().take(8).collect(),
                value: b
                    .value
                    .as_deref()
                    .map(|v| crate::graph::card::CardValue::of(&name, v, true)),
            });
            out.push(CookieRow {
                entity: EntityRef::Entity(key),
                name,
                requests: world.get::<Seen>(*p).map_or(0, |s| s.count),
                browser,
            });
        }
    }
    out
}
