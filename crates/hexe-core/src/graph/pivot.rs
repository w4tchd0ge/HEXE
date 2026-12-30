//! Pivots: "stand on any node, one keypress → every sensible next action"
//! (§4). A [`Pivot`] is a derived, data-only suggestion; the TUI turns its
//! [`PivotAction`] into navigation or a send-to-tool. Pivots are the first
//! section of the context menu (menu-layout §7.2) and double as the
//! reverse-enrichment readout (each carries a count).

use super::edge::Count;
use super::node::NodeId;
use crate::actions::ActionClass;
use crate::assets::{Host, Service};
use crate::findings::FindingId;
use crate::history::HistoryId;

/// A request-history filter a pivot navigates to — a small, serialisable
/// subset of `HistoryQuery` the TUI maps onto the Logger/Proxy view.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryFilter {
    /// Exact host (case-insensitive).
    pub host: Option<String>,
    /// Exact port.
    pub port: Option<u16>,
    /// Only rows whose path starts with this (U8, `map.md` G7: a Map path
    /// node's requests; `HistoryQuery::path_prefix`).
    pub path_prefix: Option<String>,
    /// Exact method.
    pub method: Option<String>,
    /// Case-insensitive substring over URL/host/heads.
    pub text: Option<String>,
    /// Also scan raw bodies (slower; set for body params/cookies).
    pub search_bodies: bool,
    /// Only rows whose `parent_id` equals this (resends of a transaction).
    pub parent_id: Option<HistoryId>,
    /// Only rows this producer made (`origin_ref`).
    pub origin_ref: Option<String>,
    /// Only rows of this session/flow.
    pub session_id: Option<String>,
    /// Only rows with query/body params.
    pub has_params: bool,
    /// More hosts, any of them matching (with [`Self::host`]; the Logger's
    /// `host:a,b`, QA-2209/QA-2222).
    pub also_hosts: Vec<String>,
}

impl HistoryFilter {
    /// "Requests under" a Map node (QA-2222): any of `hosts`, on `port`,
    /// at or below `path` (`"/"` is the bare root and its query strings).
    /// The one builder for the Map's Show in Traffic, its pivot rows and
    /// the card, so what a count promises is what opens.
    pub fn requests_under(hosts: &[String], port: Option<u16>, path: Option<&str>) -> Self {
        let mut names: Vec<String> = Vec::new();
        for h in hosts {
            if !names.iter().any(|n| n.eq_ignore_ascii_case(h)) {
                names.push(h.clone());
            }
        }
        let mut names = names.into_iter();
        Self {
            host: names.next(),
            also_hosts: names.collect(),
            port,
            path_prefix: path.map(|p| if p.is_empty() { "/" } else { p }.to_owned()),
            ..Self::default()
        }
    }

    /// The same filter as a history query (what a pivot's count runs).
    pub fn to_query(&self) -> crate::history::HistoryQuery {
        crate::history::HistoryQuery {
            host: self.host.clone(),
            also_hosts: self.also_hosts.clone(),
            port: self.port,
            path_prefix: self.path_prefix.clone(),
            method: self.method.clone(),
            text: self.text.clone(),
            search_bodies: self.search_bodies,
            parent_id: self.parent_id,
            origin_ref: self.origin_ref.clone(),
            session_id: self.session_id.clone(),
            has_params: self.has_params,
            ..Default::default()
        }
    }

    /// The Logger's structured filter text (`host:a,b port:443 path:/x`).
    /// Terms take no spaces: a path with whitespace is left out (the host
    /// and port still narrow). Session/lineage-only filters have no term
    /// and give an empty string.
    pub fn logger_text(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if let Some(host) = &self.host {
            let mut all = vec![host.as_str()];
            all.extend(self.also_hosts.iter().map(String::as_str));
            parts.push(format!("host:{}", all.join(",")));
        }
        if let Some(port) = self.port {
            parts.push(format!("port:{port}"));
        }
        if let Some(path) = self
            .path_prefix
            .as_deref()
            .filter(|p| p.starts_with('/') && !p.contains(char::is_whitespace))
        {
            parts.push(format!("path:{path}"));
        }
        if let Some(method) = &self.method {
            // A method is case-sensitive and the world keeps it as sent
            // (EG5): one that is not all upper case is written as the
            // exact term `method:=get`, which the Logger reads as is, while
            // `method:GET` reads as typed today.
            if method.bytes().any(|b| b.is_ascii_lowercase()) {
                parts.push(format!("method:={method}"));
            } else {
                parts.push(format!("method:{method}"));
            }
        }
        if let Some(text) = &self.text {
            parts.push(text.clone());
        }
        parts.join(" ")
    }
}

/// What selecting a pivot does. Data only; the TUI interprets it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PivotAction {
    /// Open the history/Logger view narrowed by this filter.
    FilterHistory(HistoryFilter),
    /// Re-centre the Graph view on this node.
    FocusNode(NodeId),
    /// Open this transaction (Proxy/Logger detail).
    OpenRequest(HistoryId),
    /// Open this finding (Findings detail).
    OpenFinding(FindingId),
    /// Show this transaction in Traffic's every-tool list, selected (UA2,
    /// MENU-03: the request behind a finding or an insertion point).
    ShowInTraffic(HistoryId),
    /// Preload a Recast tab with this request (never auto-sends; rule 9).
    SendToRecast(HistoryId),
    /// Preload a Ritual tab with this request.
    SendToRitual(HistoryId),
    /// Open this request in Scry.
    SendToScry(HistoryId),
    /// Reveal insertion points on this request (scanner insertion mode).
    RevealInsertion(HistoryId),
    /// Open the Transmuter with this text preloaded (e.g. a JWT to decode).
    OpenInTransmuter(String),
    /// Preload a Recast tab with a plain request for a URL a tool found and
    /// nobody requested yet (U9, QA-2263; never auto-sends, rule 9).
    SendUrlToRecast {
        /// The discovered URL (validated, canonical).
        url: String,
        /// The asset host it was found on.
        host: crate::assets::HostId,
        /// The method to open it with when only an API description names
        /// it (OPENAPI).
        method: Option<crate::graph::world::Method>,
    },
    /// Focus a host/service in Target (and, where live, its Run ▸ actions).
    FocusService {
        /// Host.
        host: String,
        /// Port, if the pivot targets one service.
        port: Option<u16>,
    },
    /// Orchestration-from-node (M9c, §4): fire the right next tool on a
    /// host/service through the **existing** service-action runner
    /// (scope-confirmed, argv-reviewed, off the UI thread). Data only; the
    /// TUI hands the carried asset host/service and action id to the ordinary
    /// Run ▸ path — never a new unreviewed-argv path. The tool's output
    /// ingests into the assets/findings stores, which are graph nodes, so the
    /// results show as neighbours on the next derivation.
    Orchestrate(Box<OrchestrateTarget>),
    /// A plugin's pivot (EG6, design 5.11): the front end hands the row
    /// back to the plugin that offered it, which answers with effects the
    /// way a context-menu item does (`PluginRegistry::invoke_graph_pivot`).
    /// Never a send.
    Plugin {
        /// The plugin's id.
        plugin: String,
        /// The plugin-local item id.
        item: String,
        /// The entity, by its durable key text (never an entity id).
        entity_key: String,
    },
}

/// What an [`PivotAction::Orchestrate`] fires (M9c): a configured, available
/// service action on a specific asset host/service. Carries the asset rows so
/// the TUI needs no extra round trip to re-resolve them; the action is run
/// through [`crate::actions::ActionRegistry`] exactly as the Target › Services
/// "Run ▸" menu runs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrchestrateTarget {
    /// The service-action id to run (an `ActionRegistry` id).
    pub action_id: String,
    /// The tool the action runs (for the row label / provenance).
    pub tool: String,
    /// The action's menu label (what the Orchestrate row reads).
    pub label: String,
    /// The asset host the action runs against.
    pub host: Host,
    /// The asset service the action applies to.
    pub service: Service,
    /// The action's class, read from the registry by action id (U9, G9):
    /// an intrusive row keeps its `! intrusive` mark on the card.
    pub class: ActionClass,
}

/// A single pivot row: a label, what it does, and an optional bounded count
/// (so the popup reads "Same host (14)").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pivot {
    /// The group this pivot belongs to (for section headers in the popup).
    pub group: PivotGroup,
    /// Row label (`→ requests carrying this param`).
    pub label: String,
    /// What it does.
    pub action: PivotAction,
    /// Bounded count, if the pivot summarises a set.
    pub count: Option<Count>,
    /// Why it cannot run (U9, `map.md` G9): `needs nmap · not installed`,
    /// `excluded · tools never run`, `needs credentials`. A disabled row
    /// runs nothing: every surface that draws it shows the reason instead.
    pub disabled: Option<String>,
    /// A muted note on a row that runs (U9: `asks first · not in scope`
    /// on an out-of-scope host's tool row; the ordinary run asks first).
    pub note: Option<String>,
}

impl Pivot {
    /// Builds a pivot without a count.
    pub fn new(group: PivotGroup, label: impl Into<String>, action: PivotAction) -> Self {
        Self {
            group,
            label: label.into(),
            action,
            count: None,
            disabled: None,
            note: None,
        }
    }

    /// Builds a pivot with a bounded count.
    pub fn counted(
        group: PivotGroup,
        label: impl Into<String>,
        action: PivotAction,
        count: Count,
    ) -> Self {
        Self {
            group,
            label: label.into(),
            action,
            count: Some(count),
            disabled: None,
            note: None,
        }
    }

    /// This pivot, disabled with `why` (it runs nothing).
    pub fn disabled(mut self, why: impl Into<String>) -> Self {
        self.disabled = Some(why.into());
        self
    }

    /// This pivot with a muted `note` (it still runs).
    pub fn noted(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    /// True when it may run (not disabled).
    pub fn enabled(&self) -> bool {
        self.disabled.is_none()
    }

    /// True when it runs an intrusive service action (`! intrusive`).
    pub fn intrusive(&self) -> bool {
        matches!(&self.action, PivotAction::Orchestrate(t) if t.class == ActionClass::Intrusive)
    }
}

/// The section a pivot row sits under, matching the popup layout
/// (menu-layout §7.2): Send / Scan / Related / Evidence / Enrich / Orchestrate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PivotGroup {
    /// "Send" — open in Recast / Ritual / Scry.
    Send,
    /// "Scan" — quick scan / insertion mode.
    Scan,
    /// "Related" — same host / param / session, lineage.
    Related,
    /// "Evidence" — findings, canary hits, oracle payloads.
    Evidence,
    /// "Enrich" — reverse-enrichment readouts (open ports, JWT decode).
    Enrich,
    /// "Orchestrate" — fire the right next tool (host/service only).
    Orchestrate,
}

impl PivotGroup {
    /// A header label for the popup section.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Send => "Send",
            Self::Scan => "Scan",
            Self::Related => "Related",
            Self::Evidence => "Evidence",
            Self::Enrich => "Enrich",
            Self::Orchestrate => "Orchestrate",
        }
    }

    /// Every group, in popup order.
    pub const ALL: [Self; 6] = [
        Self::Send,
        Self::Scan,
        Self::Related,
        Self::Evidence,
        Self::Enrich,
        Self::Orchestrate,
    ];
}
