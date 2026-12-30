//! The node card (U9, `docs/ux/map.md` §7, G9–G12): everything the store
//! knows about one node, as titled sections of rows that are nodes or
//! actions, in **one bounded call** ([`Graph::card`]).
//!
//! The card is a composition over the existing derivation layer, not a
//! second source of truth: the neighbour groups, the pivots, the asset rows
//! (facts, imports, tool results, jobs), the findings and a bounded sample
//! of the node's requests, each part capped by [`Caps`](super::Caps). Every
//! count is a [`Count`] (`N+` past its cap); every text value is cut to
//! [`MAX_TEXT`] chars here (the TUI escapes it when the card lands).
//! Secrets never enter it: a credential row carries its label, kind and
//! user name, never a value.
//!
//! Next rows are [`Pivot`]s: Scan, Send, Orchestrate (from the same
//! [`ActionRegistry`](crate::actions::ActionRegistry) and availability
//! probe the Run ▸ menu uses; a row that cannot run carries its reason in
//! [`Pivot::disabled`], an intrusive one its class), then "these requests
//! in Traffic". Nothing here runs anything.

use std::collections::{BTreeMap, BTreeSet};
use std::time::SystemTime;

use crate::actions::Availability;
use crate::apprentice::observer::{secret_name, secretish};
use crate::assets::hosts_line::NameKind;
use crate::assets::{Host, HostnameSource, Proto, Service};
use crate::findings::{FindingId, Severity};
use crate::history::{HistoryId, HistoryQuery, HistoryRecord, HistorySummary, SortColumn};
use crate::http::HttpMessage;
use crate::insertion::discover;
use crate::scope::ScopeStatus;

use super::derive::{Graph, GraphResult};
use super::edge::{Count, EdgeKind};
use super::node::{NodeId, NodeKind};
use super::pivot::{HistoryFilter, OrchestrateTarget, Pivot, PivotAction, PivotGroup};

/// Longest text value a card row keeps (chars), before the escape model.
pub const MAX_TEXT: usize = 256;
/// Distinct values a param row lists.
pub const PARAM_VALUES: usize = 3;
/// Changed params a request-row note names (G12).
pub const NOTE_PARAMS: usize = 2;
/// Most jobs read when looking for a service's.
const JOBS_SCAN: usize = 500;
/// The muted note of a tool row on an out-of-scope (not excluded) host: it
/// runs, and the ordinary run asks first.
pub const OUT_OF_SCOPE_NOTE: &str = "asks first · not in scope";

/// The reason tail of an Orchestrate row whose tool is still being looked
/// for (`needs curl · checking…`); the card is asked again when the check
/// ends (QA-2979).
pub const TOOL_CHECKING: &str = "checking…";
/// Longest value a card row keeps (chars): param, cookie and note values.
pub const VALUE_CHARS: usize = 24;
/// Distinct values a param row counts before it says `N+`.
pub const MAX_DISTINCT: usize = 64;
/// Params read per request (more and the counts say `N+`).
const PARAMS_PER_REQUEST: usize = 64;
/// Requests to the host sampled for the cookie counts (QA-2257).
pub const COOKIE_SAMPLE: usize = 200;
/// Request head bytes read per sampled request.
const COOKIE_HEAD: usize = 16 * 1024;
/// Sampled heads read per store call (the task stops between calls).
const COOKIE_CHUNK: usize = 25;

/// What a card is asked for: the node, and the other traffic names the
/// Map's row counts for it (a host joined from several names, QA-2209).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CardKey {
    /// The node.
    pub node: NodeId,
    /// More traffic host names the node stands for.
    pub also_hosts: Vec<String>,
}

impl CardKey {
    /// A key for `node` alone.
    pub fn of(node: NodeId) -> Self {
        Self {
            node,
            also_hosts: Vec::new(),
        }
    }
}

/// One node's card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    /// The node it is about (rows are keyed by it).
    pub node: NodeId,
    /// Sections in display order; an empty section is never included.
    pub sections: Vec<Section>,
}

impl Card {
    /// The section of `kind`, if the card has one.
    pub fn section(&self, kind: &SectionKind) -> Option<&Section> {
        self.sections.iter().find(|s| &s.kind == kind)
    }
}

/// A titled part of the card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SectionKind {
    /// Fact rows (label, value).
    Facts,
    /// A host's services.
    Services,
    /// A service's discovered URLs.
    Urls,
    /// The names of a service's newest TLS certificate: the subject's,
    /// then the alternative names (playtest I2, I3).
    CertNames,
    /// An endpoint's requests.
    Requests,
    /// An endpoint's params.
    Params,
    /// An endpoint's cookies.
    Cookies,
    /// Findings.
    Findings,
    /// Credentials.
    Credentials,
    /// A service's jobs, or the jobs that filed results on a host.
    Jobs,
    /// A host's imports.
    Imports,
    /// A neighbour group of a generic node (param, cookie, JWT, …).
    Related(EdgeKind),
    /// What can run next.
    Next,
}

impl SectionKind {
    /// The section rule's title.
    pub fn title(self) -> &'static str {
        match self {
            Self::Facts => "Facts",
            Self::Services => "Services",
            Self::Urls => "URLs",
            Self::CertNames => "Certificate names",
            Self::Requests => "Requests",
            Self::Params => "Params",
            Self::Cookies => "Cookies",
            Self::Findings => "Findings",
            Self::Credentials => "Credentials",
            Self::Jobs => "Jobs",
            Self::Imports => "Imports",
            Self::Related(k) => k.label(),
            Self::Next => "Next",
        }
    }
}

/// One section: its rows (a bounded sample), the bounded total, and what
/// its `+N more` row opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    /// What it is.
    pub kind: SectionKind,
    /// The bounded total (`None` for sections that do not count: Facts,
    /// Next).
    pub total: Option<Count>,
    /// The rows.
    pub rows: Vec<CardRow>,
    /// What `+N more` opens, when the total is larger than the rows.
    pub more: Option<PivotAction>,
}

impl Section {
    fn new(kind: SectionKind, rows: Vec<CardRow>, total: Option<Count>) -> Self {
        Self {
            kind,
            total,
            rows,
            more: None,
        }
    }

    /// How many items are not shown (`+N more`), from the bounded total.
    pub fn hidden(&self) -> usize {
        self.total
            .map_or(0, |t| t.value().saturating_sub(self.rows.len()))
    }
}

/// A fact's value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FactValue {
    /// Text (cut to [`MAX_TEXT`]).
    Text(String),
    /// First and last seen (the TUI formats them in UTC).
    Seen(SystemTime, SystemTime),
}

/// Which fact a fact row is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FactKind {
    /// Addresses.
    Address,
    /// Validated names with their source.
    Names,
    /// A name that did not validate (`! name ptr · unverified`).
    Unverified,
    /// OS guess.
    Os,
    /// First and last seen.
    Seen,
    /// Why it is (not) in scope (G8).
    Scope,
    /// Asset state when not `up` / `open`.
    State,
    /// Tester notes.
    Notes,
    /// Product banner.
    Product,
    /// Product version.
    Version,
    /// TLS tunnel or the newest TLS result.
    Tls,
    /// Banner extras (`extrainfo`, `ostype`).
    Extra,
    /// The newest SMB result (S7): signing, SMBv1, logins, shares (G11).
    Smb,
    /// nmap scripts that reported.
    Scripts,
    /// Where the node came from (`seen in traffic · not scanned`).
    Source,
}

impl FactKind {
    /// The 12-cell label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Address => "Address",
            Self::Names => "Names",
            Self::Unverified => "Name",
            Self::Os => "OS",
            Self::Seen => "Seen",
            Self::Scope => "Scope",
            Self::State => "State",
            Self::Notes => "Notes",
            Self::Product => "Product",
            Self::Version => "Version",
            Self::Tls => "TLS",
            Self::Extra => "Banner",
            Self::Smb => "SMB",
            Self::Scripts => "Scripts",
            Self::Source => "Source",
        }
    }
}

/// One row of a card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardRow {
    /// A fact (not selectable).
    Fact {
        /// Which.
        kind: FactKind,
        /// Its value.
        value: FactValue,
        /// Drawn `warn` (state not up, unverified name, excluded).
        warn: bool,
    },
    /// A node to drill into (a service of a host, a credential, a related
    /// node of a generic card).
    Node {
        /// The node.
        node: NodeId,
        /// Its label.
        label: String,
        /// A muted detail.
        detail: String,
        /// A muted note after the detail (`on host`).
        note: Option<String>,
    },
    /// A request (`#id METHOD status size source`).
    Request {
        /// Its row.
        id: HistoryId,
        /// Method.
        method: String,
        /// Path and query (cut).
        url: String,
        /// Status.
        status: Option<u16>,
        /// Response size.
        size: Option<u64>,
        /// The tool that recorded it (`proxy`, `recast`).
        source: String,
        /// G12: the params that changed against its parent (`qty -3`), at
        /// most [`NOTE_PARAMS`]; empty when none or not computed.
        note: Vec<Change>,
    },
    /// A finding (`SEV title evidence #id`).
    Finding {
        /// It.
        id: FindingId,
        /// `F-12`.
        label: String,
        /// Severity.
        severity: Severity,
        /// Title.
        title: String,
        /// The request its origin names.
        evidence: Option<HistoryId>,
    },
    /// A param (`taxonomy name values`).
    Param {
        /// `body.json.value`.
        taxonomy: String,
        /// Name.
        name: String,
        /// Distinct values seen (at most [`PARAM_VALUES`]).
        values: Vec<CardValue>,
        /// Distinct values in all (bounded by the requests read; `N+` past
        /// [`MAX_DISTINCT`] or when a request had more params than read).
        distinct: Count,
    },
    /// A cookie (`name value in N requests on this host`).
    Cookie {
        /// Name.
        name: String,
        /// Its newest value (cut; always [`CardValue::secret`]).
        value: CardValue,
        /// Requests to the host carrying it (a bounded sample, `N+`).
        requests: Count,
    },
    /// A param value or JWT neighbour of a generic card: a node whose
    /// label is a value (masked like a param's, QA-2253).
    Value {
        /// The node.
        node: NodeId,
        /// The param name (`jwt` for a token).
        name: String,
        /// The value.
        value: CardValue,
        /// A muted detail.
        detail: String,
    },
    /// A service's discovered URLs (`412 found`).
    Urls {
        /// How many are filed (bounded).
        found: Count,
        /// How many of them came back 2xx.
        ok: usize,
    },
    /// A job (`#9 nxc: smb enumeration  Nov 17 10:30 · done`).
    Job {
        /// Its id.
        id: i64,
        /// Its label.
        label: String,
        /// Its tool.
        tool: String,
        /// When it was queued.
        at: SystemTime,
        /// Its state word.
        state: String,
    },
    /// An import record (`scan.xml  Nov 17 · 1 new service`).
    Import {
        /// File name.
        file: String,
        /// When it was imported.
        at: SystemTime,
        /// What it added (`1 new service`), cut.
        what: String,
        /// The nmap command line, cut.
        command: Option<String>,
    },
    /// One issue of the newest TLS result (playtest I2): not selectable,
    /// drawn in its severity's colour.
    TlsIssue {
        /// How bad it is.
        severity: Severity,
        /// `Legacy protocol · TLSv1.0` (the tool's text, cut).
        text: String,
    },
    /// One name of the newest TLS result's certificate (playtest I2, I3):
    /// a row of its own, so it can be selected and copied.
    CertName {
        /// The name as the certificate has it (the scanned server's
        /// text, cut).
        name: String,
        /// What it is: only a host name can go into a hosts-file line.
        kind: NameKind,
        /// It is the subject's name (the others are alternative names).
        subject: bool,
    },
    /// What can run (Next; `+N more` rows are built by the view).
    Next(Pivot),
}

/// A value a card row shows (a param's, a cookie's, a changed param's):
/// cut to [`VALUE_CHARS`], its full length kept, and whether it is to be
/// **masked** (`••• (32)`, QA-2253): its name sounds secret
/// ([`secret_name`]), the value looks like one ([`secretish`]), or it is a
/// cookie's (always). The TUI masks it until the user reveals it; the raw
/// bytes stay in the request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardValue {
    /// The value, cut to [`VALUE_CHARS`] (`…` when cut).
    pub text: String,
    /// Its length in chars before the cut.
    pub chars: usize,
    /// Mask it.
    pub secret: bool,
}

impl CardValue {
    /// `raw` (named `name`) as a card value; `always` masks it whatever it
    /// is (a cookie).
    pub fn of(name: &str, raw: &str, always: bool) -> Self {
        Self {
            text: cut_to(raw, VALUE_CHARS),
            chars: raw.chars().count(),
            secret: always || secret_name(name) || secretish(raw),
        }
    }

    /// A value that is shown as is (tests, plain text).
    pub fn plain(raw: &str) -> Self {
        Self {
            text: cut_to(raw, VALUE_CHARS),
            chars: raw.chars().count(),
            secret: false,
        }
    }
}

/// One param that changed against the parent request (G12, `qty -3`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// The param's name (cut to 24).
    pub name: String,
    /// Its value here.
    pub value: CardValue,
}

impl CardRow {
    /// True when the row can take the selection (every row but a fact
    /// and a TLS issue).
    pub fn selectable(&self) -> bool {
        !matches!(self, Self::Fact { .. } | Self::TlsIssue { .. })
    }
}

/// Cuts `s` to [`MAX_TEXT`] chars (`…` when cut).
pub fn cut(s: &str) -> String {
    cut_to(s, MAX_TEXT)
}

pub(super) fn cut_to(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_owned()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Most certificate names a card lists before its `+N more` row is
/// opened (playtest I2; the view folds the rest, the section holds every
/// name so that all of them can be seen).
pub const CARD_CERT_NAMES: usize = 12;
/// Most TLS issues a card lists.
const MAX_TLS_ISSUES: usize = 12;
/// The label of a TLS issue row.
pub const TLS_ISSUE_LABEL: &str = "TLS issue";

/// The newest of the store's results, which it returns **newest first**
/// ([`crate::assets::AssetStore::tls_results`]). The card used to read
/// the last one, so after a second sslscan run it kept showing the first
/// run's protocols, names and issues.
fn newest<T>(newest_first: Vec<T>) -> Option<T> {
    newest_first.into_iter().next()
}

/// The names section of `cert`: the subject's name, then the alternative
/// names not already listed, one row each under the exact count (the
/// view shows [`CARD_CERT_NAMES`] until its `+N more` row is opened; a
/// certificate is read up to
/// [`crate::assets::hosts_line::MAX_CERT_NAMES`] names). `None` when the
/// certificate names nothing.
pub fn cert_names_section(cert: &crate::assets::TlsCert) -> Option<Section> {
    let subject = crate::assets::hosts_line::subject_name(cert);
    let names = crate::assets::hosts_line::cert_names(cert);
    if names.is_empty() {
        return None;
    }
    let total = names.len();
    let rows = names
        .into_iter()
        .enumerate()
        .map(|(i, name)| CardRow::CertName {
            kind: crate::assets::hosts_line::name_kind(&name),
            subject: i == 0 && subject.is_some(),
            name: cut(&name),
        })
        .collect();
    Some(Section::new(
        SectionKind::CertNames,
        rows,
        Some(Count::Exact(total)),
    ))
}

fn text(kind: FactKind, value: impl AsRef<str>, warn: bool) -> CardRow {
    CardRow::Fact {
        kind,
        value: FactValue::Text(cut(value.as_ref())),
        warn,
    }
}

/// A URL a tool found and nobody requested ([`Graph::found_url`]).
struct FoundUrl {
    url: String,
    host: crate::assets::HostId,
    status: Option<u16>,
    source: String,
    /// The first method, when only an API description names it.
    method: Option<crate::graph::world::Method>,
    first_seen: SystemTime,
    last_seen: SystemTime,
}

/// The path (with query) of a request URL as stored: origin-form kept, an
/// absolute-form URL reduced to its path.
fn path_of(url: &str) -> &str {
    match url.split_once("://") {
        Some((_, rest)) => rest.find('/').map_or("/", |i| &rest[i..]),
        None => url,
    }
}

/// The host inside a `scheme://host[:port]` origin, and its port.
pub(super) fn split_origin(origin: &str) -> (String, Option<u16>) {
    let after = origin.split_once("://").map_or(origin, |(_, r)| r);
    let authority = after.split(['/', '?', '#']).next().unwrap_or(after);
    if let Some(rest) = authority.strip_prefix('[') {
        let (h, tail) = rest.split_once(']').unwrap_or((rest, ""));
        let port = tail.strip_prefix(':').and_then(|p| p.parse().ok());
        return (format!("[{h}]"), port);
    }
    match authority.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => {
            (h.to_owned(), p.parse().ok())
        }
        _ => {
            let port = match origin.split_once("://").map(|(s, _)| s) {
                Some("https") => Some(443),
                Some("http") => Some(80),
                _ => None,
            };
            (authority.to_owned(), port)
        }
    }
}

/// True when asset host `h` is `name` (an address, or a **validated** name:
/// an unvalidated PTR never joins, `map.md` §3.1).
fn asset_is(h: &Host, name: &str) -> bool {
    h.addresses
        .iter()
        .any(|a| a.to_string().eq_ignore_ascii_case(name))
        || h.hostnames
            .iter()
            .any(|n| n.validated && n.name.eq_ignore_ascii_case(name))
}

fn source_word(s: HostnameSource) -> &'static str {
    match s {
        HostnameSource::Ptr => "ptr",
        HostnameSource::User => "user",
        HostnameSource::Scan => "scan",
        HostnameSource::Cert => "certificate",
        HostnameSource::Import => "import",
        HostnameSource::Job => "job",
    }
}

impl Graph<'_> {
    /// The card of `key.node` (U9, `map.md` §7): one bounded call, every
    /// part capped. A node whose rows are gone yields a card with no
    /// sections, never an error.
    pub async fn card(&self, key: &CardKey) -> GraphResult<Card> {
        let sections = match &key.node {
            NodeId::Host(host) => self.host_card(host, &key.also_hosts).await?,
            NodeId::Service { host, port } => {
                self.service_card(host, *port, &key.also_hosts).await?
            }
            NodeId::Endpoint { origin, path } => {
                self.endpoint_card(origin, path, &key.also_hosts).await?
            }
            other => self.generic_card(other).await?,
        };
        Ok(Card {
            node: key.node.clone(),
            sections: sections
                .into_iter()
                .filter(|s| !s.rows.is_empty())
                .collect(),
        })
    }

    // ---- host --------------------------------------------------------------

    async fn host_card(&self, host: &str, also: &[String]) -> GraphResult<Vec<Section>> {
        let asset = self.asset_host(host).await?;
        let mut out = Vec::new();
        // Facts.
        let mut facts = Vec::new();
        match &asset {
            Some((h, _)) => {
                if !h.addresses.is_empty() {
                    let a: Vec<String> = h.addresses.iter().map(ToString::to_string).collect();
                    facts.push(text(FactKind::Address, a.join(" · "), false));
                }
                let names: Vec<String> = h
                    .hostnames
                    .iter()
                    .filter(|n| n.validated)
                    .take(self.caps_ref().param_cap)
                    .map(|n| format!("{} {}", cut_to(&n.name, 80), source_word(n.source)))
                    .collect();
                if !names.is_empty() {
                    facts.push(text(FactKind::Names, names.join(" · "), false));
                }
                for n in h
                    .hostnames
                    .iter()
                    .filter(|n| !n.validated)
                    .take(NOTE_PARAMS)
                {
                    facts.push(text(
                        FactKind::Unverified,
                        format!(
                            "! {} {} · unverified",
                            cut_to(&n.name, 80),
                            source_word(n.source)
                        ),
                        true,
                    ));
                }
                if let Some(os) = &h.os {
                    let acc = h
                        .os_accuracy
                        .map(|a| format!(" · {a}%"))
                        .unwrap_or_default();
                    facts.push(text(FactKind::Os, format!("{os}  nmap guess{acc}"), false));
                }
                facts.push(CardRow::Fact {
                    kind: FactKind::Seen,
                    value: FactValue::Seen(h.first_seen, h.last_seen),
                    warn: false,
                });
            }
            None => {
                if let Some(seen) = self.traffic_seen(host, None, None).await? {
                    facts.push(seen);
                }
            }
        }
        facts.push(self.scope_fact(host));
        if let Some((h, _)) = &asset {
            if !h.state.is_empty() && h.state != "up" {
                facts.push(text(FactKind::State, &h.state, true));
            }
            if !h.notes.trim().is_empty() {
                facts.push(text(FactKind::Notes, h.notes.trim(), false));
            }
        }
        out.push(Section::new(SectionKind::Facts, facts, None));
        // Services.
        if let Some((_, services)) = &asset {
            let rows: Vec<CardRow> = services
                .iter()
                .take(self.caps_ref().neighbor_sample)
                .map(|s| service_row(host, s))
                .collect();
            out.push(Section::new(
                SectionKind::Services,
                rows,
                Some(Count::Exact(services.len())),
            ));
        }
        // Findings.
        out.push(self.findings_section(host, also, None).await?);
        // Credentials.
        out.push(self.creds_section(host, None));
        // Next.
        let mut next = Vec::new();
        if let Some((h, services)) = &asset {
            for s in services {
                next.extend(self.next_orchestrate(h, s));
                if next.len() >= self.caps_ref().neighbor_sample {
                    break;
                }
            }
        }
        next.truncate(self.caps_ref().neighbor_sample);
        next.extend(self.traffic_pivot(host, also, None, None).await?);
        out.push(Section::new(
            SectionKind::Next,
            next.into_iter().map(CardRow::Next).collect(),
            None,
        ));
        // Jobs that filed results on it (playtest F4).
        if let Some((h, _)) = &asset {
            out.push(self.host_jobs_section(h).await?);
        }
        // Imports.
        if let Some((h, services)) = &asset {
            out.push(self.imports_section(h, services).await?);
        }
        Ok(out)
    }

    /// The asset host `name` is, with its open TCP/UDP services (closed
    /// ones left out, as the tree does).
    async fn asset_host(&self, name: &str) -> GraphResult<Option<(Host, Vec<Service>)>> {
        let Some(assets) = self.assets_ref() else {
            return Ok(None);
        };
        for h in assets.hosts().await? {
            if !asset_is(&h, name) {
                continue;
            }
            let services = assets
                .services(Some(h.id))
                .await?
                .into_iter()
                .filter(|s| matches!(s.proto, Proto::Tcp | Proto::Udp) && s.state != "closed")
                .collect();
            return Ok(Some((h, services)));
        }
        Ok(None)
    }

    /// `Seen` from the traffic (first and last request), for a node no scan
    /// reported. Two one-row reads.
    async fn traffic_seen(
        &self,
        host: &str,
        port: Option<u16>,
        path: Option<&str>,
    ) -> GraphResult<Option<CardRow>> {
        let q = |dir| HistoryQuery {
            host: Some(host.to_owned()),
            port,
            path_prefix: path.map(str::to_owned),
            sort: (SortColumn::Id, dir),
            limit: 1,
            ..Default::default()
        };
        let first = self
            .history_ref()
            .query(q(crate::history::SortDir::Asc))
            .await?;
        let last = self
            .history_ref()
            .query(q(crate::history::SortDir::Desc))
            .await?;
        Ok(match (first.first(), last.first()) {
            (Some(a), Some(b)) => Some(CardRow::Fact {
                kind: FactKind::Seen,
                value: FactValue::Seen(a.started, b.started),
                warn: false,
            }),
            _ => None,
        })
    }

    /// `Scope`: the reason, never the state the context line already says
    /// (G8, `map.md` §16 #4).
    fn scope_fact(&self, host: &str) -> CardRow {
        let Some(scope) = self.scope_ref() else {
            return text(FactKind::Scope, "no scope attached", false);
        };
        let scope = scope.get();
        if scope.is_empty() && scope.exclude.iter().all(|r| !r.enabled) {
            return text(FactKind::Scope, "no rules · tools ask first", false);
        }
        match scope.host_rule(host) {
            Some((true, r)) => text(
                FactKind::Scope,
                format!("rule {} · tools never run", r.host),
                true,
            ),
            Some((false, r)) => text(FactKind::Scope, format!("rule {}", r.host), false),
            None => text(
                FactKind::Scope,
                "no rule includes it · tools ask first",
                false,
            ),
        }
    }

    // ---- service -------------------------------------------------------------

    async fn service_card(
        &self,
        host: &str,
        port: u16,
        also: &[String],
    ) -> GraphResult<Vec<Section>> {
        let asset = self.asset_host(host).await?;
        let found = asset
            .as_ref()
            .and_then(|(h, ss)| ss.iter().find(|s| s.port == port).map(|s| (h, s)));
        let mut out = Vec::new();
        let mut facts = Vec::new();
        let mut cert_names = None;
        match found {
            Some((_, s)) => {
                if let Some(p) = &s.product {
                    facts.push(text(FactKind::Product, p, false));
                }
                if let Some(v) = &s.version {
                    facts.push(text(FactKind::Version, v, false));
                }
                let extra: Vec<&str> = [s.extrainfo.as_deref(), s.ostype.as_deref()]
                    .into_iter()
                    .flatten()
                    .collect();
                if !extra.is_empty() {
                    facts.push(text(FactKind::Extra, extra.join(" · "), false));
                }
                let (tls, names) = self.tls_fact(s).await?;
                facts.extend(tls);
                cert_names = names;
                facts.extend(self.smb_facts(s).await?);
                if !s.scripts.is_empty() {
                    facts.push(text(
                        FactKind::Scripts,
                        format!("{} reported", s.scripts.len()),
                        false,
                    ));
                }
                if s.state != "open" && !s.state.is_empty() {
                    facts.push(text(FactKind::State, &s.state, s.state == "filtered"));
                }
                facts.push(CardRow::Fact {
                    kind: FactKind::Seen,
                    value: FactValue::Seen(s.first_seen, s.last_seen),
                    warn: false,
                });
            }
            None => {
                facts.push(text(
                    FactKind::Source,
                    "seen in traffic · not scanned",
                    false,
                ));
                if let Some(seen) = self.traffic_seen(host, Some(port), None).await? {
                    facts.push(seen);
                }
            }
        }
        out.push(Section::new(SectionKind::Facts, facts, None));
        // Playtest I2: who the certificate is for, one row per name.
        out.extend(cert_names);
        // ST0.d (QA-2776): any service with discovered URLs lists them (an
        // SMB service's ffuf hits too); a section with no rows is dropped.
        if let Some((_, s)) = found {
            out.push(self.urls_section(s).await?);
        }
        out.push(
            self.findings_section(host, also, Some((port, None)))
                .await?,
        );
        // G11: credentials are host-level; a service card shows them `on host`.
        out.push(self.creds_section(host, Some("on host")));
        if let Some((_, s)) = found {
            out.push(self.jobs_section(s).await?);
        }
        let mut next = Vec::new();
        if let Some((h, s)) = found {
            next.extend(self.next_orchestrate(h, s));
        }
        next.truncate(self.caps_ref().neighbor_sample);
        next.extend(self.traffic_pivot(host, also, Some(port), None).await?);
        out.push(Section::new(
            SectionKind::Next,
            next.into_iter().map(CardRow::Next).collect(),
            None,
        ));
        Ok(out)
    }

    /// The TLS facts of a service: the enabled protocols and (playtest
    /// I2) one row per issue with its severity; beside them the section
    /// of the certificate's names (the subject's first), when it has any.
    /// All of it is the scanned server's or the tool's text.
    async fn tls_fact(&self, s: &Service) -> GraphResult<(Vec<CardRow>, Option<Section>)> {
        let newest = match self.assets_ref() {
            Some(a) => newest(a.tls_results(s.id).await?),
            None => None,
        };
        Ok(match (newest, s.tunnel) {
            (Some(r), _) => {
                let mut words: Vec<String> = r
                    .result
                    .protocols
                    .iter()
                    .filter(|p| p.enabled)
                    .map(|p| p.name.clone())
                    .take(6)
                    .collect();
                if words.is_empty() {
                    words.push("sslscan ran".to_owned());
                }
                let mut rows = vec![text(FactKind::Tls, words.join(" · "), false)];
                for issue in r.result.issues.iter().take(MAX_TLS_ISSUES) {
                    let mut line = issue.kind.label().to_owned();
                    if !issue.detail.is_empty() {
                        line.push_str(" · ");
                        line.push_str(&issue.detail);
                    }
                    rows.push(CardRow::TlsIssue {
                        severity: issue.severity,
                        text: cut(&line),
                    });
                }
                let names = r.result.cert.as_ref().and_then(cert_names_section);
                (rows, names)
            }
            (None, Some(_)) => (vec![text(FactKind::Tls, "tunnel ssl", false)], None),
            (None, None) => (Vec::new(), None),
        })
    }

    /// G11: the newest SMB result as facts: the banner flags, then the
    /// validity line (logins that worked, readable shares). Names only:
    /// nxc never stores the secret part of a line.
    async fn smb_facts(&self, s: &Service) -> GraphResult<Vec<CardRow>> {
        let Some(a) = self.assets_ref() else {
            return Ok(Vec::new());
        };
        // QA-2913: the store lists results newest first.
        let Some(rec) = newest(a.smb_results(s.id).await?) else {
            return Ok(Vec::new());
        };
        let r = &rec.result;
        let mut flags = Vec::new();
        match r.signing_required {
            Some(true) => flags.push("signing required".to_owned()),
            Some(false) => flags.push("signing not required".to_owned()),
            None => {}
        }
        match r.smbv1 {
            Some(true) => flags.push("SMBv1 on".to_owned()),
            Some(false) => flags.push("SMBv1 off".to_owned()),
            None => {}
        }
        let mut out = Vec::new();
        if !flags.is_empty() {
            out.push(text(
                FactKind::Smb,
                flags.join(" · "),
                r.signing_required == Some(false),
            ));
        }
        let ok: Vec<String> = r
            .logins
            .iter()
            .filter(|l| l.ok)
            .take(NOTE_PARAMS)
            .map(|l| cut_to(&l.who(), 40))
            .collect();
        if !ok.is_empty() {
            let readable = r
                .shares
                .as_ref()
                .map_or(0, |v| v.iter().filter(|s| s.read).count());
            let shares = match readable {
                0 => String::new(),
                1 => " · 1 share readable".to_owned(),
                n => format!(" · {n} shares readable"),
            };
            out.push(text(
                FactKind::Smb,
                format!("valid {}{shares}", ok.join(", ")),
                false,
            ));
        }
        Ok(out)
    }

    async fn urls_section(&self, s: &Service) -> GraphResult<Section> {
        let Some(a) = self.assets_ref() else {
            return Ok(Section::new(SectionKind::Urls, Vec::new(), None));
        };
        let urls = a.discovered_urls(s.id).await?;
        if urls.is_empty() {
            return Ok(Section::new(SectionKind::Urls, Vec::new(), None));
        }
        let cap = self.caps_ref().count_cap;
        let found = if urls.len() > cap {
            Count::AtLeast(cap)
        } else {
            Count::Exact(urls.len())
        };
        let ok = urls
            .iter()
            .take(cap)
            .filter(|u| u.status.is_some_and(|c| (200..300).contains(&c)))
            .count();
        Ok(Section::new(
            SectionKind::Urls,
            vec![CardRow::Urls { found, ok }],
            Some(found),
        ))
    }

    async fn jobs_section(&self, s: &Service) -> GraphResult<Section> {
        let Some(a) = self.assets_ref() else {
            return Ok(Section::new(SectionKind::Jobs, Vec::new(), None));
        };
        // Playtest F4: a job run from the Jobs form names no service but
        // may have filed URLs or results under this one.
        let filed: BTreeSet<i64> = a
            .jobs_on_service(s.id, JOBS_SCAN)
            .await?
            .into_iter()
            .map(|j| j.0)
            .collect();
        self.jobs_rows(|j| j.service_id == Some(s.id) || filed.contains(&j.id.0))
            .await
    }

    /// A host's jobs (playtest F4): the jobs whose results were filed on
    /// it (a subfinder name, a Jobs-form ffuf target). Its services' jobs
    /// are on their own cards.
    async fn host_jobs_section(&self, h: &Host) -> GraphResult<Section> {
        let Some(a) = self.assets_ref() else {
            return Ok(Section::new(SectionKind::Jobs, Vec::new(), None));
        };
        let filed: BTreeSet<i64> = a
            .jobs_on_host(h.id, JOBS_SCAN)
            .await?
            .into_iter()
            .map(|j| j.0)
            .collect();
        if filed.is_empty() {
            return Ok(Section::new(SectionKind::Jobs, Vec::new(), None));
        }
        self.jobs_rows(|j| filed.contains(&j.id.0)).await
    }

    /// The Jobs section of the newest [`JOBS_SCAN`] jobs `keep` picks.
    async fn jobs_rows(
        &self,
        keep: impl Fn(&crate::jobs::JobSummary) -> bool,
    ) -> GraphResult<Section> {
        let Some(a) = self.assets_ref() else {
            return Ok(Section::new(SectionKind::Jobs, Vec::new(), None));
        };
        let read = a.jobs(JOBS_SCAN).await?;
        // QA-2258: only the newest JOBS_SCAN jobs are read; a full read
        // means older ones may match too (`N+`).
        let full = read.len() >= JOBS_SCAN;
        let jobs: Vec<_> = read.into_iter().filter(|j| keep(j)).collect();
        let total = if full {
            Count::AtLeast(jobs.len())
        } else {
            Count::Exact(jobs.len())
        };
        let rows = jobs
            .into_iter()
            .take(self.caps_ref().neighbor_sample)
            .map(|j| CardRow::Job {
                id: j.id.0,
                label: cut(&j.label),
                tool: cut_to(&j.tool, 40),
                at: j.queued,
                state: j.state.as_str().to_owned(),
            })
            .collect();
        Ok(Section::new(SectionKind::Jobs, rows, Some(total)))
    }

    async fn imports_section(&self, h: &Host, services: &[Service]) -> GraphResult<Section> {
        let Some(a) = self.assets_ref() else {
            return Ok(Section::new(SectionKind::Imports, Vec::new(), None));
        };
        let mut ids = BTreeSet::new();
        if let Some(i) = h.last_import {
            ids.insert(i.0);
        }
        for s in services.iter().take(self.caps_ref().neighbor_sample) {
            for o in a.observations(s.id).await? {
                ids.insert(o.import_id.0);
            }
        }
        let records: Vec<_> = a
            .imports()
            .await?
            .into_iter()
            .filter(|r| ids.contains(&r.id.0))
            .collect();
        // QA-2258: only the first `neighbor_sample` services' observations
        // are read; past them the count is a lower bound.
        let total = if services.len() > self.caps_ref().neighbor_sample {
            Count::AtLeast(records.len())
        } else {
            Count::Exact(records.len())
        };
        let rows = records
            .into_iter()
            .rev()
            .take(self.caps_ref().neighbor_sample)
            .map(|r| {
                let c = &r.counts;
                let what = match c.services_new {
                    0 => format!("{} services", c.services_seen),
                    1 => "1 new service".to_owned(),
                    n => format!("{n} new services"),
                };
                CardRow::Import {
                    file: cut_to(&r.file_name, 80),
                    at: r.imported_at,
                    what,
                    command: r.nmap_args.as_deref().map(cut),
                }
            })
            .collect();
        Ok(Section::new(SectionKind::Imports, rows, Some(total)))
    }

    // ---- endpoint ------------------------------------------------------------

    async fn endpoint_card(
        &self,
        origin: &str,
        path: &str,
        also: &[String],
    ) -> GraphResult<Vec<Section>> {
        self.endpoint_card_for(origin, path, also, None).await
    }

    /// The status of the newest request of `method` under `path` on
    /// `hosts`:`port`, the rows the method's own card lists (QA-EG5-12: a
    /// path card's Methods row). One one-row read.
    pub(super) async fn newest_status(
        &self,
        hosts: &[String],
        port: u16,
        path: &str,
        method: &str,
    ) -> GraphResult<Option<u16>> {
        let mut under = HistoryFilter::requests_under(hosts, Some(port), Some(path));
        under.method = Some(method.to_owned());
        let rows = self
            .history_ref()
            .query(HistoryQuery {
                sort: (SortColumn::Id, crate::history::SortDir::Desc),
                limit: 1,
                ..under.to_query()
            })
            .await?;
        Ok(rows.first().and_then(|s| s.status))
    }

    /// The endpoint card, its requests narrowed to `method` when given
    /// (EG5: a method endpoint's card is its path's, for that method).
    pub(super) async fn endpoint_card_for(
        &self,
        origin: &str,
        path: &str,
        also: &[String],
        method: Option<&str>,
    ) -> GraphResult<Vec<Section>> {
        let (host, port) = split_origin(origin);
        // The `/` row stands for the bare root's own rows (QA-2204).
        let prefix = if path.is_empty() { "/" } else { path };
        let caps = self.caps_ref();
        let hosts: Vec<String> = std::iter::once(host.clone())
            .chain(also.iter().cloned())
            .collect();
        // The one builder of "requests under" (QA-2222).
        let mut under = HistoryFilter::requests_under(&hosts, port, Some(path));
        under.method = method.map(str::to_owned);
        let query = |limit: usize| HistoryQuery {
            sort: (SortColumn::Id, crate::history::SortDir::Desc),
            limit: u32::try_from(limit).unwrap_or(u32::MAX),
            ..under.to_query()
        };
        // The newest rows (one more than shown to know there are more),
        // and a bounded total.
        let mut newest = self
            .history_ref()
            .query(query(caps.neighbor_sample))
            .await?;
        newest.reverse();
        let (_, total) = self
            .bounded_rows(
                HistoryQuery {
                    sort: (SortColumn::Id, crate::history::SortDir::Desc),
                    ..query(0)
                },
                caps.count_cap,
            )
            .await?;
        // The shown rows' records (bounded: at most `neighbor_sample`), for
        // params, cookies and the G12 notes.
        let mut records: Vec<HistoryRecord> = Vec::new();
        for s in &newest {
            if let Some(r) = self.history_ref().get(s.id).await? {
                records.push(r);
            }
        }
        let notes = self.change_notes(&records).await?;
        let rows: Vec<CardRow> = newest
            .iter()
            .map(|s| request_row(s, notes.get(&s.id).cloned().unwrap_or_default()))
            .collect();
        let mut out = Vec::new();
        // QA-2263: a path nobody requested says what is known about it (the
        // tool that found it, its status, when) and offers to request it.
        let found = if newest.is_empty() {
            self.found_url(&host, port, origin, path).await?
        } else {
            None
        };
        if newest.is_empty() {
            let mut facts = Vec::new();
            match &found {
                Some(f) => {
                    let status = f.status.map(|s| format!(" {s}")).unwrap_or_default();
                    facts.push(text(
                        FactKind::Source,
                        format!("found by {}{status} · not requested yet", f.source),
                        false,
                    ));
                    facts.push(CardRow::Fact {
                        kind: FactKind::Seen,
                        value: FactValue::Seen(f.first_seen, f.last_seen),
                        warn: false,
                    });
                }
                None => facts.push(text(FactKind::Source, "not requested yet", false)),
            }
            facts.push(self.scope_fact(&host));
            out.push(Section::new(SectionKind::Facts, facts, None));
        }
        let mut req = Section::new(SectionKind::Requests, rows, Some(total));
        req.more = Some(PivotAction::FilterHistory(under.clone()));
        out.push(req);
        let (params, cut_off) = params_of(&records, caps.param_cap);
        let n = params.len();
        // QA-2254: more names than the cap is `24+`, never a fake exact 24.
        let total = if cut_off {
            Count::AtLeast(n)
        } else {
            Count::Exact(n)
        };
        out.push(Section::new(SectionKind::Params, params, Some(total)));
        out.push(self.cookies_section(&records, &host).await?);
        out.push(
            self.findings_section(&host, also, port.map(|p| (p, Some(prefix))))
                .await?,
        );
        // Next: Scan, Send (on the newest request), then in Traffic.
        let mut next = Vec::new();
        if let Some(s) = newest.last() {
            let id = s.id;
            next.push(Pivot::new(
                PivotGroup::Scan,
                format!("insertion points on #{} · in Recast", id.0),
                PivotAction::RevealInsertion(id),
            ));
            next.push(Pivot::new(
                PivotGroup::Send,
                format!("recast #{}", id.0),
                PivotAction::SendToRecast(id),
            ));
            next.push(Pivot::new(
                PivotGroup::Send,
                format!("ritual on #{}", id.0),
                PivotAction::SendToRitual(id),
            ));
        }
        if let Some(f) = found {
            next.push(Pivot::new(
                PivotGroup::Send,
                "request it · send to Recast",
                PivotAction::SendUrlToRecast {
                    url: f.url,
                    host: f.host,
                    method: f.method,
                },
            ));
        }
        next.extend(self.traffic_pivot(&host, also, port, Some(prefix)).await?);
        out.push(Section::new(
            SectionKind::Next,
            next.into_iter().map(CardRow::Next).collect(),
            None,
        ));
        Ok(out)
    }

    /// The discovered URL a tool filed for `origin` + `path` on the asset
    /// service at `host:port` (QA-2263), with the tool's name; `None` when
    /// no scanned service owns it or no tool found it.
    async fn found_url(
        &self,
        host: &str,
        port: Option<u16>,
        origin: &str,
        path: &str,
    ) -> GraphResult<Option<FoundUrl>> {
        let (Some(a), Some(port)) = (self.assets_ref(), port) else {
            return Ok(None);
        };
        let Some((h, services)) = self.asset_host(host).await? else {
            return Ok(None);
        };
        let want = if path == "/" { "" } else { path };
        for s in services.iter().filter(|s| s.port == port) {
            for u in a.discovered_urls(s.id).await? {
                let Some(n) = crate::surface::DiscoveredNode::from_url(&u.url, u.status, "") else {
                    continue;
                };
                if n.path != want || n.origin.label() != origin {
                    continue;
                }
                let source = match (u.job_id, u.import_id) {
                    (Some(j), _) => a
                        .job(j, 0)
                        .await?
                        .map(|r| cut_to(&r.summary.tool, 40))
                        .unwrap_or_else(|| "a tool".to_owned()),
                    (None, Some(i)) => a.import_label(i).await?.to_owned(),
                    (None, None) => "a tool".to_owned(),
                };
                let method = u
                    .first_described()
                    .map(|m| crate::graph::world::Method::new(m.as_bytes()));
                return Ok(Some(FoundUrl {
                    method,
                    url: u.url,
                    host: h.id,
                    status: u.status,
                    source,
                    first_seen: u.first_seen,
                    last_seen: u.last_seen,
                }));
            }
        }
        Ok(None)
    }

    /// G12: for each shown request with a parent (a Recast attempt), the
    /// params whose value differs from the parent's (at most
    /// [`NOTE_PARAMS`] names, `qty -3`). Bounded by the shown rows; a parent
    /// that is gone leaves the note blank.
    async fn change_notes(
        &self,
        records: &[HistoryRecord],
    ) -> GraphResult<BTreeMap<HistoryId, Vec<Change>>> {
        let mut out = BTreeMap::new();
        for r in records {
            let Some(parent) = r.summary.parent_id else {
                continue;
            };
            let Some(p) = self.history_ref().get(parent).await? else {
                continue;
            };
            let (mine, _) = param_values(&r.request);
            let (theirs, _) = param_values(&p.request);
            let changed: Vec<Change> = mine
                .iter()
                .filter(|(k, v)| theirs.get(*k) != Some(*v))
                .take(NOTE_PARAMS)
                .map(|((_, name), v)| Change {
                    name: cut_to(name, VALUE_CHARS),
                    value: CardValue::of(name, v, false),
                })
                .collect();
            if !changed.is_empty() {
                out.insert(r.summary.id, changed);
            }
        }
        Ok(out)
    }

    /// The endpoint's cookies (newest value per name over the shown
    /// requests, always masked) and, per name, how many requests to the
    /// host carry it: counted from the **parsed** `Cookie` headers of a
    /// bounded sample of the host's newest requests ([`COOKIE_SAMPLE`],
    /// heads only, read in chunks so an aborted card stops between them),
    /// `N+` when the sample did not cover the host (QA-2257: never a
    /// per-cookie full scan, never a substring match in a query string),
    /// and never below what the shown rows themselves carry (QA-2271: the
    /// sample can miss an old listed row, which read `0+` beside it).
    async fn cookies_section(&self, records: &[HistoryRecord], host: &str) -> GraphResult<Section> {
        let cap = self.caps_ref().param_cap;
        // QA-2271: the floor — per name, how many of the shown rows to this
        // host carry it (the same case-insensitive host match the count
        // query uses). The bounded sample below never reads under this.
        let mut shown: BTreeMap<String, usize> = BTreeMap::new();
        for r in records
            .iter()
            .filter(|r| r.summary.host.eq_ignore_ascii_case(host))
        {
            let msg = &r.request;
            for c in &msg.parsed().cookies {
                let name = String::from_utf8_lossy(msg.span_bytes(c.pair.name));
                if !name.is_empty() {
                    *shown.entry(name.into_owned()).or_default() += 1;
                }
            }
        }
        // Newest value per name, newest record last.
        let mut seen: BTreeMap<String, CardValue> = BTreeMap::new();
        let mut order: Vec<String> = Vec::new();
        let mut cookies_cut = false;
        for r in records.iter().rev() {
            let msg = &r.request;
            for c in &msg.parsed().cookies {
                let name = String::from_utf8_lossy(msg.span_bytes(c.pair.name)).into_owned();
                if name.is_empty() || seen.contains_key(&name) {
                    continue;
                }
                if order.len() >= cap {
                    cookies_cut = true;
                    break;
                }
                let value = c
                    .pair
                    .value
                    .map(|v| String::from_utf8_lossy(msg.span_bytes(v)).into_owned())
                    .unwrap_or_default();
                order.push(name.clone());
                seen.insert(name.clone(), CardValue::of(&name, &value, true));
            }
        }
        let mut rows = Vec::new();
        if !order.is_empty() {
            let counts = self.cookie_counts(host, &order).await?;
            for name in order {
                let value = seen
                    .remove(&name)
                    .unwrap_or_else(|| CardValue::of(&name, "", true));
                let requests = counts.get(&name).copied().unwrap_or(Count::Exact(0));
                // QA-2271: never below the shown rows' own count.
                let floor = shown.get(&name).copied().unwrap_or(0);
                let requests = match requests {
                    Count::Exact(k) => Count::Exact(k.max(floor)),
                    Count::AtLeast(k) => Count::AtLeast(k.max(floor)),
                };
                rows.push(CardRow::Cookie {
                    name: cut_to(&name, 64),
                    value,
                    requests,
                });
            }
        }
        let n = rows.len();
        let total = if cookies_cut {
            Count::AtLeast(n)
        } else {
            Count::Exact(n)
        };
        Ok(Section::new(SectionKind::Cookies, rows, Some(total)))
    }

    /// Per cookie name in `names`, the requests to `host` whose `Cookie`
    /// header carries it, over the host's newest [`COOKIE_SAMPLE`] rows.
    async fn cookie_counts(
        &self,
        host: &str,
        names: &[String],
    ) -> GraphResult<BTreeMap<String, Count>> {
        let (sample, total) = self
            .bounded_rows(
                HistoryQuery {
                    host: Some(host.to_owned()),
                    sort: (SortColumn::Id, crate::history::SortDir::Desc),
                    ..Default::default()
                },
                COOKIE_SAMPLE,
            )
            .await?;
        let covered = matches!(total, Count::Exact(_));
        let wanted: BTreeSet<&str> = names.iter().map(String::as_str).collect();
        let mut hits: BTreeMap<String, usize> = BTreeMap::new();
        let ids: Vec<HistoryId> = sample.iter().map(|s| s.id).collect();
        for chunk in ids.chunks(COOKIE_CHUNK) {
            let heads = self
                .history_ref()
                .request_heads(chunk.to_vec(), COOKIE_HEAD)
                .await?;
            for (_, head) in heads {
                let msg = HttpMessage::request(head.to_vec());
                let mut here: BTreeSet<String> = BTreeSet::new();
                for c in &msg.parsed().cookies {
                    let name = String::from_utf8_lossy(msg.span_bytes(c.pair.name));
                    if wanted.contains(name.as_ref()) {
                        here.insert(name.into_owned());
                    }
                }
                for n in here {
                    *hits.entry(n).or_default() += 1;
                }
            }
            // Cooperative: an aborted card task stops here.
            tokio::task::yield_now().await;
        }
        Ok(names
            .iter()
            .map(|n| {
                let k = hits.get(n).copied().unwrap_or(0);
                let c = if covered {
                    Count::Exact(k)
                } else {
                    Count::AtLeast(k)
                };
                (n.clone(), c)
            })
            .collect())
    }

    // ---- shared sections -------------------------------------------------------

    /// Findings on `host` (and the other traffic names), worst first. A
    /// finding sits where the requests it names sit (its origin row and its
    /// exchange evidence rows, `FindingsStore::owners`, the Map's one
    /// ownership rule), on its host when it names none; `at` narrows to a
    /// port and a path. Bounded: at most [`crate::surface::MAX_OWNERS`]
    /// places read, one batched read of the rows they name.
    async fn findings_section(
        &self,
        host: &str,
        also: &[String],
        at: Option<(u16, Option<&str>)>,
    ) -> GraphResult<Section> {
        let Some(store) = self.findings_ref() else {
            return Ok(Section::new(SectionKind::Findings, Vec::new(), None));
        };
        let caps = self.caps_ref();
        let names: Vec<&str> = std::iter::once(host)
            .chain(also.iter().map(String::as_str))
            .collect();
        let named = |h: &str| names.iter().any(|n| n.eq_ignore_ascii_case(h));
        let (places, more) = store.owners(crate::surface::MAX_OWNERS).await?;
        let ids: Vec<HistoryId> = places
            .iter()
            .flat_map(|p| p.history.iter().chain(p.evidence.iter()).copied())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let heads: BTreeMap<HistoryId, HistorySummary> = if ids.is_empty() {
            BTreeMap::new()
        } else {
            self.history_ref()
                .request_heads(ids, 0)
                .await?
                .into_iter()
                .map(|(s, _)| (s.id, s))
                .collect()
        };
        let under = |p: &str, prefix: &str| {
            p == prefix
                || (p.starts_with(prefix)
                    && (prefix.ends_with('/')
                        || p.get(prefix.len()..)
                            .is_some_and(|r| r.starts_with(['/', '?', '#']))))
        };
        let mut rows = Vec::new();
        let mut matched = 0usize;
        for place in &places {
            let reqs: Vec<&HistorySummary> = place
                .history
                .iter()
                .chain(place.evidence.iter())
                .filter_map(|id| heads.get(id))
                .collect();
            let here = if reqs.is_empty() {
                // No request named: it sits on its host only.
                at.is_none() && place.host.as_deref().is_some_and(named)
            } else {
                reqs.iter().any(|s| {
                    named(&s.host)
                        && at.is_none_or(|(port, path)| {
                            s.port == port
                                && path.is_none_or(|prefix| under(path_of(&s.url), prefix))
                        })
                })
            };
            if !here {
                continue;
            }
            matched += 1;
            if rows.len() < caps.neighbor_sample {
                rows.push(CardRow::Finding {
                    id: place.id,
                    label: format!("F-{}", place.seq),
                    severity: place.severity,
                    title: cut(&place.title),
                    evidence: place.history.or_else(|| place.evidence.first().copied()),
                });
            }
            if matched >= caps.count_cap {
                break;
            }
        }
        let total = if more || matched >= caps.count_cap {
            Count::AtLeast(matched)
        } else {
            Count::Exact(matched)
        };
        let mut s = Section::new(SectionKind::Findings, rows, Some(total));
        s.more = Some(PivotAction::FocusNode(NodeId::Host(host.to_owned())));
        Ok(s)
    }

    /// Credentials whose host hint names `host` (label, kind, who; never a
    /// secret).
    fn creds_section(&self, host: &str, note: Option<&str>) -> Section {
        let caps = self.caps_ref();
        let on_host = |c: &&super::CredRef| c.hosts.iter().any(|h| h.eq_ignore_ascii_case(host));
        // QA-2254: the count is every matching reference (bounded), not the
        // shown sample, so `+N more` is honest.
        let all = self
            .creds_ref()
            .iter()
            .filter(on_host)
            .take(caps.count_cap + 1)
            .count();
        let rows: Vec<CardRow> = self
            .creds_ref()
            .iter()
            .filter(on_host)
            .take(caps.neighbor_sample)
            .map(|c| CardRow::Node {
                node: NodeId::Cred(c.key.clone()),
                label: cut_to(&c.label, 80),
                detail: cut_to(&c.detail, 80),
                note: note.map(str::to_owned),
            })
            .collect();
        let total = if all > caps.count_cap {
            Count::AtLeast(caps.count_cap)
        } else {
            Count::Exact(all)
        };
        Section::new(SectionKind::Credentials, rows, Some(total))
    }

    /// "These N requests in Traffic" (G7), counted and bounded; `None` when
    /// nothing was requested there.
    async fn traffic_pivot(
        &self,
        host: &str,
        also: &[String],
        port: Option<u16>,
        path: Option<&str>,
    ) -> GraphResult<Option<Pivot>> {
        // The one builder of "requests under" (QA-2222): the count runs the
        // filter the row opens.
        let hosts: Vec<String> = std::iter::once(host.to_owned())
            .chain(also.iter().cloned())
            .collect();
        let filter = HistoryFilter::requests_under(&hosts, port, path);
        let (_, n) = self
            .bounded_rows(filter.to_query(), self.caps_ref().count_cap)
            .await?;
        if n.value() == 0 {
            return Ok(None);
        }
        let label = match n {
            Count::Exact(1) => "this request in Traffic".to_owned(),
            n => format!("these {} requests in Traffic", n.label()),
        };
        Ok(Some(Pivot::counted(
            PivotGroup::Related,
            label,
            PivotAction::FilterHistory(filter),
            n,
        )))
    }

    /// The Orchestrate rows of `service` for the card (G9): every matching
    /// action, the ones that cannot run **disabled with their reason** (the
    /// Run ▸ menu's reasons, short), an intrusive one with its class.
    /// An out-of-scope (not excluded) host stays runnable: the ordinary
    /// run asks the scope question first.
    fn next_orchestrate(&self, host: &Host, service: &Service) -> Vec<Pivot> {
        let Some(cat) = self.orchestration_ref() else {
            return Vec::new();
        };
        // The tools' reading of the host (QA-310): excluded if any of its
        // names is; out of scope (asks first) if none is in scope.
        let (excluded, out_of_scope) = self.scope_ref().map_or((false, false), |s| {
            let s = s.get();
            let statuses: Vec<ScopeStatus> = host
                .addresses
                .iter()
                .map(ToString::to_string)
                .chain(
                    host.hostnames
                        .iter()
                        .filter(|n| n.validated)
                        .map(|n| n.name.clone()),
                )
                .map(|h| s.host_status(&h))
                .collect();
            let excluded = statuses.contains(&ScopeStatus::Excluded);
            let inside = statuses.contains(&ScopeStatus::InScope);
            (excluded, !excluded && !inside)
        });
        let creds_for_host = self.creds_ref().iter().any(|c| {
            c.hosts.is_empty()
                || c.hosts.iter().any(|h| {
                    host.addresses
                        .iter()
                        .any(|a| a.to_string().eq_ignore_ascii_case(h))
                        || host
                            .hostnames
                            .iter()
                            .any(|n| n.validated && n.name.eq_ignore_ascii_case(h))
                })
        });
        cat.registry()
            .matching(service)
            .into_iter()
            .map(|def| {
                let on = if service.proto == Proto::Udp {
                    format!("{}/udp", service.port)
                } else {
                    service.port.to_string()
                };
                let pivot = Pivot::new(
                    PivotGroup::Orchestrate,
                    format!("{} · on {on}", cut_to(&def.label, 80)),
                    PivotAction::Orchestrate(Box::new(OrchestrateTarget {
                        action_id: def.id.clone(),
                        tool: def.tool.clone(),
                        label: def.label.clone(),
                        host: host.clone(),
                        service: service.clone(),
                        class: def.class,
                    })),
                );
                let why = if excluded {
                    Some("excluded · tools never run".to_owned())
                } else {
                    match cat.availability_of(&def.tool) {
                        Some(Availability::Present { .. }) => None,
                        Some(Availability::Missing { .. }) => {
                            Some(format!("needs {} · not installed", cut_to(&def.tool, 24)))
                        }
                        // Being looked for: the engine asks the card again
                        // once the check is done (QA-2979).
                        Some(Availability::Unknown) | None => {
                            Some(format!("needs {} · {TOOL_CHECKING}", cut_to(&def.tool, 24)))
                        }
                    }
                };
                let why = why.or_else(|| {
                    (def.needs_credential() && !creds_for_host)
                        .then(|| "needs credentials".to_owned())
                });
                match why {
                    Some(w) => pivot.disabled(w),
                    // Runnable: the ordinary run asks the scope question
                    // first (U9 fix round: the row says so, in words).
                    None if out_of_scope => pivot.noted(OUT_OF_SCOPE_NOTE),
                    None => pivot,
                }
            })
            .collect()
    }

    // ---- generic -------------------------------------------------------------

    /// A drilled-into node that is not in the tree (param, cookie, JWT,
    /// credential, session): its neighbour groups and its pivots.
    async fn generic_card(&self, id: &NodeId) -> GraphResult<Vec<Section>> {
        let n = self.neighbors(id).await?;
        let mut out = Vec::new();
        if let NodeId::Cred(key) = id {
            if let Some(c) = self.creds_ref().iter().find(|c| &c.key == key) {
                out.push(Section::new(
                    SectionKind::Facts,
                    vec![text(FactKind::Source, &c.detail, false)],
                    None,
                ));
            }
        }
        for g in n.groups {
            let rows = g
                .edges
                .into_iter()
                .filter(|e| e.to.id.kind() != NodeKind::InsertionPoint)
                .map(|e| value_row(e.to))
                .collect();
            out.push(Section::new(
                SectionKind::Related(g.kind),
                rows,
                Some(g.total),
            ));
        }
        let next = self
            .pivots(id)
            .await?
            .into_iter()
            .filter(|p| !matches!(p.action, PivotAction::FocusNode(_)))
            .map(CardRow::Next)
            .collect();
        out.push(Section::new(SectionKind::Next, next, None));
        Ok(out)
    }
}

/// A generic card's neighbour row: a param value or a JWT is a
/// [`CardRow::Value`] (masked like a param's, QA-2253), anything else a
/// node row.
fn value_row(to: super::node::Node) -> CardRow {
    let detail = cut(to.detail.as_deref().unwrap_or_default());
    match &to.id {
        NodeId::ParamValue { name, value } => CardRow::Value {
            name: cut_to(name, 64),
            value: CardValue::of(name, value, false),
            detail,
            node: to.id.clone(),
        },
        NodeId::Jwt(token) => CardRow::Value {
            name: "jwt".to_owned(),
            value: CardValue::of("jwt", token, true),
            detail,
            node: to.id.clone(),
        },
        _ => CardRow::Node {
            label: cut(&to.label),
            detail,
            node: to.id,
            note: None,
        },
    }
}

/// A host card's service row.
fn service_row(host: &str, s: &Service) -> CardRow {
    let port = if s.proto == Proto::Udp {
        format!("{}/udp", s.port)
    } else {
        s.port.to_string()
    };
    let name = s.name.as_deref().unwrap_or(s.proto.as_str());
    let product: Vec<&str> = [s.product.as_deref(), s.version.as_deref()]
        .into_iter()
        .flatten()
        .collect();
    CardRow::Node {
        node: NodeId::Service {
            host: host.to_owned(),
            port: s.port,
        },
        label: cut_to(&format!("{port} {name}"), 80),
        detail: cut(&product.join(" ")),
        note: (s.state == "filtered").then(|| "filtered".to_owned()),
    }
}

pub(super) fn request_row(s: &HistorySummary, note: Vec<Change>) -> CardRow {
    CardRow::Request {
        id: s.id,
        method: cut_to(&s.method, 16),
        url: cut(path_of(&s.url)),
        status: s.status,
        size: s.response_len,
        source: s.source.as_db().to_string(),
        note,
    }
}

/// The param values of a request, keyed by (taxonomy, name): query, form,
/// multipart and JSON values (never headers, cookies or the path), at most
/// [`PARAMS_PER_REQUEST`]; the flag is true when the request had more.
fn param_values(msg: &HttpMessage) -> (BTreeMap<(String, String), String>, bool) {
    let mut out = BTreeMap::new();
    let mut more = false;
    for p in discover(msg).points {
        let tax = p.context.taxonomy();
        if !(tax.starts_with("param.") || tax.starts_with("body.")) || p.name.starts_with("json[") {
            continue;
        }
        let key = (tax, p.name.clone());
        if out.len() >= PARAMS_PER_REQUEST && !out.contains_key(&key) {
            more = true;
            break;
        }
        out.entry(key)
            .or_insert_with(|| String::from_utf8_lossy(&p.base_value).into_owned());
    }
    (out, more)
}

/// The Params rows over the shown requests: one per (taxonomy, name), its
/// distinct values (newest first, at most [`PARAM_VALUES`] shown, counted
/// up to [`MAX_DISTINCT`], `N+` past it), at most `cap`. The second value
/// is true when more names were seen than `cap` (or a request had more
/// params than read).
fn params_of(records: &[HistoryRecord], cap: usize) -> (Vec<CardRow>, bool) {
    let mut cut_off = false;
    let mut order: Vec<(String, String)> = Vec::new();
    let mut values: BTreeMap<(String, String), (Vec<CardValue>, bool)> = BTreeMap::new();
    for r in records.iter().rev() {
        let (vals, more) = param_values(&r.request);
        cut_off |= more;
        for (k, v) in vals {
            let entry = match values.get_mut(&k) {
                Some(l) => l,
                None => {
                    if order.len() >= cap {
                        cut_off = true;
                        continue;
                    }
                    order.push(k.clone());
                    values.entry(k.clone()).or_default()
                }
            };
            let v = CardValue::of(&k.1, &v, false);
            if entry.0.iter().any(|x| x.text == v.text) {
                continue;
            }
            if entry.0.len() < MAX_DISTINCT {
                entry.0.push(v);
            } else {
                entry.1 = true;
            }
        }
    }
    let rows = order
        .into_iter()
        .map(|k| {
            let (list, past) = values.remove(&k).unwrap_or_default();
            let distinct = if past {
                Count::AtLeast(list.len())
            } else {
                Count::Exact(list.len())
            };
            CardRow::Param {
                taxonomy: k.0,
                name: cut_to(&k.1, 64),
                values: list.into_iter().take(PARAM_VALUES).collect(),
                distinct,
            }
        })
        .collect();
    (rows, cut_off)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_bounds_hostile_text() {
        let long = "A".repeat(10_000);
        let c = cut(&long);
        assert_eq!(c.chars().count(), MAX_TEXT);
        assert!(c.ends_with('…'));
        assert_eq!(cut("short"), "short");
    }

    #[test]
    fn origins_split_into_host_and_port() {
        assert_eq!(split_origin("https://a.test"), ("a.test".into(), Some(443)));
        assert_eq!(
            split_origin("http://a.test:8080"),
            ("a.test".into(), Some(8080))
        );
        assert_eq!(split_origin("http://[::1]:9"), ("[::1]".into(), Some(9)));
        assert_eq!(split_origin("odd"), ("odd".into(), None));
        assert_eq!(path_of("http://a/b?c"), "/b?c");
        assert_eq!(path_of("/x"), "/x");
        assert_eq!(path_of("http://a"), "/");
    }
}

#[cfg(test)]
mod i2_tests {
    use super::*;
    use crate::assets::TlsCert;

    /// Playtest I2: one row per name, the subject's first, the count
    /// exact and the rows capped; each row says what the name is.
    #[test]
    fn certificate_names_are_rows_counted_and_capped() {
        let alt: Vec<String> = (0..20).map(|i| format!("DNS:h{i}.example")).collect();
        let cert = TlsCert {
            subject: Some("/C=US/CN=shop.example".to_owned()),
            alt_names: Some(format!(
                "DNS:shop.example, DNS:*.shop.example, DNS:a b;id, {}",
                alt.join(", ")
            )),
            ..TlsCert::default()
        };
        let s = cert_names_section(&cert).expect("names");
        assert_eq!(s.kind, SectionKind::CertNames);
        assert_eq!(s.total, Some(Count::Exact(23)));
        // Every name is a row (the view folds past the twelfth), so
        // none can be copied without having been shown (QA-2914).
        assert_eq!(s.rows.len(), 23);
        assert_eq!(s.hidden(), 0);
        let row = |i: usize| match &s.rows[i] {
            CardRow::CertName {
                name,
                kind,
                subject,
            } => (name.clone(), *kind, *subject),
            other => panic!("{other:?}"),
        };
        assert_eq!(row(0), ("shop.example".to_owned(), NameKind::Host, true));
        assert_eq!(
            row(1),
            ("*.shop.example".to_owned(), NameKind::Wildcard, false)
        );
        assert_eq!(row(2), ("a b;id".to_owned(), NameKind::Other, false));
        assert!(s.rows.iter().all(CardRow::selectable));
        // The store lists results newest first: the card reads that one.
        assert_eq!(newest(vec!["run 3", "run 2", "run 1"]), Some("run 3"));
        assert_eq!(newest(Vec::<u8>::new()), None);
        // No name, no section.
        assert!(cert_names_section(&TlsCert::default()).is_none());
        // An issue row never takes the selection.
        assert!(!CardRow::TlsIssue {
            severity: Severity::Medium,
            text: "Legacy protocol".to_owned(),
        }
        .selectable());
        assert!(TLS_ISSUE_LABEL.len() <= 12);
    }
}
