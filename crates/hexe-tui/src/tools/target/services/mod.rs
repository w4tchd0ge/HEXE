//! Target › Services (S2): hosts and services from nmap imports, as a
//! tree (host → service → URLs / job runs / findings) beside a detail
//! pane. Spec: `docs/ux/target.md` §15; design:
//! `docs/design/target-overhaul.md` §2–§3, §7.
//!
//! The data lives in the project's asset store (`hexe_core::assets`,
//! S1); this module only holds the last copy the engine sent. A load asks
//! for hosts, services and the import history at once and swaps the new
//! hosts and services in together, so the tree never shows a service
//! without its host. The view loads when Target attaches, when it is shown
//! before a load ever finished, after every import reply, and on
//! `Reload services`.
//!
//! Everything a scan reported is untrusted and is drawn through
//! [`text::esc`]. Hostnames that failed `assets::validate` are drawn
//! marked (`!`, `warn`), and never name a host, key a site-map lookup or
//! decide scope.

pub mod menu;
pub mod render;
pub mod text;
pub mod url_render;
pub mod urls;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use hexe_core::assets::{
    DiscoveredUrl, Host, HostId, ImportRecord, Observation, Service, ServiceId, SmbRecord,
    SmbSummary, TlsRecord, UrlTally,
};
use hexe_core::scope::{Scope, ScopeStatus};

use super::actions::ServiceToggle;
use super::api::TargetApi;
use crate::engine::assets::AssetsReply;
use crate::engine::RequestId;
use crate::tools::proxy::filter::LineInput;

/// A placeholder child of a service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    /// URLs found on the service (ffuf, S5).
    Urls,
    /// Tool runs against it (S4).
    Jobs,
    /// Findings whose asset is the service (V3).
    Findings,
}

impl Group {
    /// The three, in tree order.
    pub const ALL: [Group; 3] = [Group::Urls, Group::Jobs, Group::Findings];

    /// Row label.
    pub fn label(self) -> &'static str {
        match self {
            Group::Urls => "URLs",
            Group::Jobs => "Job runs",
            Group::Findings => "Findings",
        }
    }

    /// The detail pane's empty-state lines.
    pub fn empty(self) -> [&'static str; 2] {
        match self {
            Group::Urls => [
                "No URLs yet",
                "Paths found on this service by ffuf appear here",
            ],
            // Until F7 lists them here (UX §15.15 request 1): no "none
            // yet" claim, just where to look.
            Group::Jobs => ["Job runs", "Not listed here yet · see Tools"],
            Group::Findings => ["Findings", "Not listed here yet · see Findings"],
        }
    }
}

/// A tree item, stable across reloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Key {
    /// A host.
    Host(HostId),
    /// A service.
    Service(ServiceId),
    /// A placeholder below a service.
    Group(ServiceId, Group),
}

/// One visible row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    /// The item.
    pub key: Key,
    /// Indent level (0 for a host).
    pub depth: u16,
    /// It has (visible) children.
    pub has_children: bool,
    /// Its children are shown.
    pub expanded: bool,
}

/// What the tree shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServiceFilter {
    /// Space-separated words, each matched case-insensitively against the
    /// host's addresses and names and the service's port, name, product,
    /// version and extra info; `name:http` narrows to service names
    /// starting with `http` (`name:ssl/` to TLS ones).
    pub text: String,
    /// Services whose state includes `open`.
    pub open: bool,
    /// Services whose state includes `closed`.
    pub closed: bool,
    /// Services whose state includes `filtered`.
    pub filtered: bool,
    /// Only hosts in scope for tools.
    pub in_scope: bool,
}

impl ServiceFilter {
    /// True when anything narrows the tree.
    pub fn is_active(&self) -> bool {
        !self.text.trim().is_empty() || self.open || self.closed || self.filtered || self.in_scope
    }

    /// The text and the chips that are on, as one line (`name:http scope
    /// open`; empty with no filter): the L10 pick list's title.
    pub fn describe(&self) -> String {
        let mut parts: Vec<&str> = Vec::new();
        let text = self.text.trim();
        if !text.is_empty() {
            parts.push(text);
        }
        for (on, chip) in [
            (self.in_scope, "scope"),
            (self.open, "open"),
            (self.closed, "closed"),
            (self.filtered, "filtered"),
        ] {
            if on {
                parts.push(chip);
            }
        }
        parts.join(" ")
    }

    /// Applies a toggle (`Clear` resets everything, text included).
    pub fn toggle(&mut self, t: ServiceToggle) {
        match t {
            ServiceToggle::Open => self.open = !self.open,
            ServiceToggle::Closed => self.closed = !self.closed,
            ServiceToggle::Filtered => self.filtered = !self.filtered,
            ServiceToggle::InScope => self.in_scope = !self.in_scope,
            ServiceToggle::Clear => *self = Self::default(),
        }
    }

    /// True if toggle `t` is on (chip styling).
    pub fn is_on(&self, t: ServiceToggle) -> bool {
        match t {
            ServiceToggle::Open => self.open,
            ServiceToggle::Closed => self.closed,
            ServiceToggle::Filtered => self.filtered,
            ServiceToggle::InScope => self.in_scope,
            ServiceToggle::Clear => false,
        }
    }

    /// Whether a service in `state` passes the state chips (none on: all).
    fn state_ok(&self, state: &str) -> bool {
        if !(self.open || self.closed || self.filtered) {
            return true;
        }
        (self.open && text::state_has(state, "open"))
            || (self.closed && text::state_has(state, "closed"))
            || (self.filtered && text::state_has(state, "filtered"))
    }
}

/// The filter text split into `name:` prefixes and plain words (lower
/// case).
#[derive(Debug, Default)]
struct Needle {
    names: Vec<String>,
    words: Vec<String>,
}

impl Needle {
    fn new(text: &str) -> Self {
        let mut n = Needle::default();
        for tok in text.split_whitespace() {
            let tok = tok.to_lowercase();
            match tok
                .strip_prefix("name:")
                .or_else(|| tok.strip_prefix("service:"))
            {
                Some("") => {}
                Some(v) => n.names.push(v.to_owned()),
                None => n.words.push(tok),
            }
        }
        n
    }
}

/// Lower-cased searchable text of a host.
fn host_haystack(h: &Host) -> String {
    let mut s = String::new();
    for a in &h.addresses {
        s.push_str(&a.to_string());
        s.push(' ');
    }
    for n in &h.hostnames {
        s.push_str(&n.name);
        s.push(' ');
    }
    for part in [h.os.as_deref(), h.mac.as_deref()].into_iter().flatten() {
        s.push_str(part);
        s.push(' ');
    }
    s.to_lowercase()
}

/// Lower-cased searchable text of a service.
fn service_haystack(s: &Service) -> String {
    let mut out = format!("{} {} ", s.port, text::port_proto(s));
    for part in [
        text::service_name(s).as_deref(),
        s.product.as_deref(),
        s.version.as_deref(),
        s.extrainfo.as_deref(),
        s.ostype.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        out.push_str(part);
        out.push(' ');
    }
    out.to_lowercase()
}

/// What jobs filed under one service (S5): ffuf's URLs and sslscan's
/// results. Every string in them is untrusted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Results {
    /// URLs found on the service, by URL.
    pub urls: Vec<DiscoveredUrl>,
    /// TLS results, newest first.
    pub tls: Vec<TlsRecord>,
    /// nxc SMB results folded, newest field wins (S7).
    pub smb: SmbSummary,
    /// What became of the newest ffuf run's hits (L4, QA-176).
    pub tally: Option<UrlTally>,
    /// Why they could not be read.
    pub error: Option<String>,
}

impl Results {
    /// From the store's reply: the SMB records are folded.
    pub fn new(urls: Vec<DiscoveredUrl>, tls: Vec<TlsRecord>, smb: &[SmbRecord]) -> Self {
        Self {
            urls,
            tls,
            smb: SmbSummary::from_records(smb),
            tally: None,
            error: None,
        }
    }

    /// The newest TLS result with an issue ("Create finding" source).
    pub fn weak_tls(&self) -> Option<&TlsRecord> {
        self.tls.first().filter(|r| r.is_weak())
    }

    /// Whether the SMB results show something risky (S7 "Create finding").
    pub fn weak_smb(&self) -> bool {
        !self.smb.issues().is_empty()
    }
}

/// A load in flight: hosts and services are swapped in together.
#[derive(Debug, Default)]
struct Load {
    hosts: Option<RequestId>,
    services: Option<RequestId>,
    imports: Option<RequestId>,
    got_hosts: Option<Vec<Host>>,
    got_services: Option<Vec<Service>>,
}

/// The Services view's state. See the [module docs](self).
#[derive(Debug)]
pub struct Services {
    /// Shared so the Map's off-thread row build reads them without a copy
    /// (U8, QA-2201).
    hosts: Arc<Vec<Host>>,
    services: Arc<Vec<Service>>,
    /// Bumped by every [`Services::set_data`] (the Map's join is keyed by
    /// it).
    data_gen: u64,
    /// Service indices per host, in store order (proto, port).
    by_host: HashMap<HostId, Vec<usize>>,
    host_at: HashMap<HostId, usize>,
    svc_at: HashMap<ServiceId, usize>,
    imports: Vec<ImportRecord>,
    observations: HashMap<ServiceId, Vec<Observation>>,
    loaded: bool,
    error: Option<String>,
    obs_error: Option<(ServiceId, String)>,
    load: Load,
    obs_req: Option<(RequestId, ServiceId)>,
    /// What jobs filed under each service (S5), once loaded.
    results: HashMap<ServiceId, Results>,
    /// Result loads in flight.
    results_req: HashMap<RequestId, ServiceId>,
    /// ffuf replays in flight (each reply toasts).
    pub replaying: Vec<(RequestId, ServiceId)>,
    /// The nmap imports in flight (each reply toasts and reloads). More
    /// than one when the prompt was closed early and opened again.
    pub importing: Vec<RequestId>,
    /// Hosts the user collapsed (hosts start expanded).
    collapsed: HashSet<HostId>,
    /// Services the user expanded (services start collapsed).
    expanded: HashSet<ServiceId>,
    /// What is shown.
    pub filter: ServiceFilter,
    /// The filter field, while open.
    pub field: Option<LineInput>,
    /// The filter text when the field opened (Esc restores it).
    pub field_before: String,
    rows: Vec<Row>,
    selected: Option<Key>,
    sel: Option<usize>,
    offset: usize,
    view_rows: u16,
    /// First shown line of the detail pane.
    pub detail_offset: usize,
    /// Rows and width of the detail pane in the last frame.
    pub detail_area: (u16, u16),
    scope: Scope,
    /// L1: the import whose hosts to show once the next load swaps in.
    pub reveal: Option<hexe_core::assets::ImportId>,
    /// What the last reveal found: the import and how many hosts.
    pub revealed: Option<(hexe_core::assets::ImportId, usize)>,
    /// The discovered-URL table of a service, while open (L6).
    pub urls: Option<urls::UrlTable>,
    /// Width of the view's body in the last frame (the table opens in the
    /// detail pane from [`URLS_WIDE`] columns).
    pub body_width: u16,
    /// The key the Map's surface tree pinned (U8, [`Services::pin`]).
    pinned: Option<Option<Key>>,
}

/// From this many columns the URL table opens in the detail pane, beside
/// the tree; below it, it takes the tree's place.
pub const URLS_WIDE: u16 = 160;

/// Whether a body `width` cells wide puts the URL table beside the tree.
/// Never under the lens shell (UA2): there the table always takes the
/// tree's place, as at 80 and 120 columns, so the Map's left column is
/// the table at every width, never the classic Services tree.
pub fn urls_wide_at(width: u16, lens: bool) -> bool {
    !lens && width >= URLS_WIDE
}

/// The pane the URL table is drawn in: the detail pane when `wide`, else
/// the tree's.
pub fn url_pane(wide: bool) -> usize {
    if wide {
        super::SVC_DETAIL
    } else {
        super::SVC_TREE
    }
}

impl Default for Services {
    fn default() -> Self {
        Self {
            hosts: Arc::new(Vec::new()),
            services: Arc::new(Vec::new()),
            data_gen: 0,
            by_host: HashMap::new(),
            host_at: HashMap::new(),
            svc_at: HashMap::new(),
            imports: Vec::new(),
            observations: HashMap::new(),
            loaded: false,
            error: None,
            obs_error: None,
            load: Load::default(),
            obs_req: None,
            results: HashMap::new(),
            results_req: HashMap::new(),
            replaying: Vec::new(),
            importing: Vec::new(),
            collapsed: HashSet::new(),
            expanded: HashSet::new(),
            filter: ServiceFilter::default(),
            field: None,
            field_before: String::new(),
            rows: Vec::new(),
            selected: None,
            sel: None,
            offset: 0,
            view_rows: 10,
            detail_offset: 0,
            detail_area: (10, 40),
            scope: Scope::default(),
            reveal: None,
            revealed: None,
            urls: None,
            body_width: 0,
            pinned: None,
        }
    }
}

impl Services {
    // ---- read access -----------------------------------------------------

    /// Every host, in store order.
    pub fn hosts(&self) -> &[Host] {
        &self.hosts
    }

    /// Every service.
    pub fn services(&self) -> &[Service] {
        &self.services
    }

    /// Bumped whenever the hosts and services are replaced.
    pub fn data_gen(&self) -> u64 {
        self.data_gen
    }

    /// The hosts and services as shared (the Map's off-thread row build).
    pub fn shared(&self) -> (Arc<Vec<Host>>, Arc<Vec<Service>>) {
        (Arc::clone(&self.hosts), Arc::clone(&self.services))
    }

    /// The import history, oldest first.
    pub fn imports(&self) -> &[ImportRecord] {
        &self.imports
    }

    /// The services of `host`, in order.
    pub fn services_of(&self, host: HostId) -> impl Iterator<Item = &Service> {
        self.by_host
            .get(&host)
            .into_iter()
            .flatten()
            .filter_map(|i| self.services.get(*i))
    }

    /// Host `id`.
    pub fn host(&self, id: HostId) -> Option<&Host> {
        self.hosts.get(*self.host_at.get(&id)?)
    }

    /// Service `id`.
    pub fn service(&self, id: ServiceId) -> Option<&Service> {
        self.services.get(*self.svc_at.get(&id)?)
    }

    /// The import with id `id`.
    pub fn import(&self, id: hexe_core::assets::ImportId) -> Option<&ImportRecord> {
        self.imports.iter().find(|r| r.id == id)
    }

    /// What each import reported for `id`, once loaded.
    pub fn observations(&self, id: ServiceId) -> Option<&[Observation]> {
        self.observations.get(&id).map(Vec::as_slice)
    }

    /// What jobs filed under `id`, once loaded.
    pub fn results(&self, id: ServiceId) -> Option<&Results> {
        self.results.get(&id)
    }

    /// Whether a replay of `id`'s ffuf hits runs (S5).
    pub fn is_replaying(&self, id: ServiceId) -> bool {
        self.replaying.iter().any(|(_, s)| *s == id)
    }

    /// Asks for `id`'s results when they are neither held nor on their
    /// way (playtest I3: the Map lens does not read them on selection).
    pub fn want_results(&mut self, id: ServiceId, api: &dyn TargetApi) {
        if !self.results.contains_key(&id) && !self.results_loading(id) {
            self.results_req.insert(api.assets_results(id), id);
        }
    }

    /// Whether `id`'s results are being read.
    pub fn results_loading(&self, id: ServiceId) -> bool {
        self.results_req.values().any(|s| *s == id)
    }

    /// Forgets `id`'s results so the next [`Self::sync`] reads them again
    /// (a job on it finished).
    pub fn invalidate_results(&mut self, id: ServiceId) {
        self.results.remove(&id);
        self.results_req.retain(|_, s| *s != id);
        self.refresh_urls();
    }

    /// Caches results (tests).
    #[cfg(test)]
    pub fn set_results(&mut self, id: ServiceId, r: Results) {
        let urls = |m: &HashMap<ServiceId, Results>| m.get(&id).is_some_and(|r| !r.urls.is_empty());
        let had = urls(&self.results);
        self.results.insert(id, r);
        self.refresh_urls();
        // A non-HTTP service shows its URLs row only with URLs (UX §15.17
        // F5): redo the rows when that changes under an expanded one.
        let http = self.services.iter().any(|s| s.id == id && text::is_http(s));
        if !http && self.expanded.contains(&id) && had != urls(&self.results) {
            self.refresh_rows();
        }
    }

    /// Why the observations of `id` could not be read.
    pub fn observations_error(&self, id: ServiceId) -> Option<&str> {
        self.obs_error
            .as_ref()
            .filter(|(s, _)| *s == id)
            .map(|(_, e)| e.as_str())
    }

    /// The visible rows.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Index of the selected row, if shown.
    pub fn selected(&self) -> Option<usize> {
        self.sel
    }

    /// The selected item, if any.
    pub fn selected_key(&self) -> Option<Key> {
        if let Some(k) = self.pinned {
            return k;
        }
        self.sel.and_then(|i| self.rows.get(i)).map(|r| r.key)
    }

    /// U8: the Map lens's surface tree selects hosts and services itself;
    /// while pinned, [`Self::selection`] (Run ▸, the scope verbs, the
    /// menus) reads `key` (`Some(None)`: nothing). `None` unpins.
    pub fn pin(&mut self, key: Option<Option<Key>>) {
        self.pinned = key;
    }

    /// First shown row.
    pub fn offset(&self) -> usize {
        self.offset
    }

    /// Whether a load ever finished.
    pub fn loaded(&self) -> bool {
        self.loaded
    }

    /// Whether a load is in flight.
    pub fn busy(&self) -> bool {
        self.load.hosts.is_some() || self.load.services.is_some()
    }

    /// Why the last load failed.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The scope marks and the `scope` chip read.
    pub fn scope(&self) -> &Scope {
        &self.scope
    }

    /// The selected row's host, and its service when the row is a service
    /// or below one.
    pub fn selection(&self) -> (Option<&Host>, Option<&Service>) {
        match self.selected_key() {
            Some(Key::Host(h)) => (self.host(h), None),
            Some(Key::Service(s) | Key::Group(s, _)) => {
                let svc = self.service(s);
                (svc.and_then(|s| self.host(s.host_id)), svc)
            }
            None => (None, None),
        }
    }

    /// Tools' scope reading of `h`.
    pub fn host_scope(&self, h: &Host) -> ScopeStatus {
        text::host_scope(h, &self.scope)
    }

    /// With the `scope` chip on, how many hosts it hides only because the
    /// name tools target is out of scope (review should-fix 11).
    pub fn hidden_by_name_gap(&self) -> usize {
        if !self.filter.in_scope {
            return 0;
        }
        self.hosts
            .iter()
            .filter(|h| text::scope_gap(h, &self.scope).is_some())
            .count()
    }

    /// The name tools target on `h` when only it keeps the host out of
    /// scope (QA-142).
    pub fn scope_gap(&self, h: &Host) -> Option<String> {
        text::scope_gap(h, &self.scope)
    }

    /// True when scope marks show: some include rule is enabled.
    pub fn marks_shown(&self) -> bool {
        !self.scope.is_empty()
    }

    // ---- loading ---------------------------------------------------------

    /// Asks the engine for hosts, services and the import history.
    pub fn request_load(&mut self, api: &dyn TargetApi) {
        self.load = Load {
            hosts: Some(api.assets_hosts()),
            services: Some(api.assets_services()),
            imports: Some(api.assets_imports()),
            got_hosts: None,
            got_services: None,
        };
    }

    /// An `Assets` reply; false if it was not one of ours.
    pub fn on_reply(&mut self, request: RequestId, result: &Result<AssetsReply, String>) -> bool {
        if self.load.hosts == Some(request) {
            self.load.hosts = None;
            match result {
                Ok(AssetsReply::Hosts(h)) => self.load.got_hosts = Some(h.clone()),
                Ok(_) => {}
                Err(e) => self.fail(e),
            }
        } else if self.load.services == Some(request) {
            self.load.services = None;
            match result {
                Ok(AssetsReply::Services(s)) => self.load.got_services = Some(s.clone()),
                Ok(_) => {}
                Err(e) => self.fail(e),
            }
        } else if self.load.imports == Some(request) {
            self.load.imports = None;
            if let Ok(AssetsReply::Imports(i)) = result {
                self.imports = i.clone();
            }
            return true;
        } else if self.obs_req.is_some_and(|(r, _)| r == request) {
            if let Some((_, id)) = self.obs_req.take() {
                match result {
                    Ok(AssetsReply::Observations(o)) => {
                        self.observations.insert(id, o.clone());
                    }
                    Ok(_) => {}
                    Err(e) => {
                        self.observations.insert(id, Vec::new());
                        self.obs_error = Some((id, e.clone()));
                    }
                }
            }
            return true;
        } else if let Some(id) = self.results_req.remove(&request) {
            match result {
                Ok(AssetsReply::Results {
                    urls,
                    tls,
                    smb,
                    tally,
                    ..
                }) => {
                    let mut r = Results::new(urls.clone(), tls.clone(), smb);
                    r.tally = tally.clone();
                    self.results.insert(id, r);
                }
                Ok(_) => {}
                Err(e) => {
                    self.results.insert(
                        id,
                        Results {
                            error: Some(e.clone()),
                            ..Results::default()
                        },
                    );
                }
            }
            self.refresh_urls();
            return true;
        } else {
            return false;
        }
        if self.load.got_hosts.is_some() && self.load.got_services.is_some() {
            let hosts = self.load.got_hosts.take().unwrap_or_default();
            let services = self.load.got_services.take().unwrap_or_default();
            self.set_data(hosts, services);
        }
        true
    }

    fn fail(&mut self, e: &str) {
        self.error = Some(e.to_owned());
        self.load.got_hosts = None;
        self.load.got_services = None;
        self.loaded = true;
    }

    /// Swaps in a new copy of the store's hosts and services.
    pub fn set_data(&mut self, hosts: Vec<Host>, services: Vec<Service>) {
        self.host_at = hosts.iter().enumerate().map(|(i, h)| (h.id, i)).collect();
        self.svc_at = services
            .iter()
            .enumerate()
            .map(|(i, s)| (s.id, i))
            .collect();
        let mut by_host: HashMap<HostId, Vec<usize>> = HashMap::new();
        for (i, s) in services.iter().enumerate() {
            by_host.entry(s.host_id).or_default().push(i);
        }
        self.by_host = by_host;
        self.hosts = Arc::new(hosts);
        self.services = Arc::new(services);
        self.data_gen += 1;
        self.observations.clear();
        self.obs_error = None;
        self.obs_req = None;
        self.results.clear();
        self.results_req.clear();
        self.loaded = true;
        self.error = None;
        // The table's service may be gone with this copy.
        if self
            .urls
            .as_ref()
            .is_some_and(|t| !self.svc_at.contains_key(&t.service))
        {
            self.urls = None;
        }
        self.refresh_urls();
        self.refresh_rows();
        if let Some(id) = self.reveal.take() {
            let n = self.show_import(id);
            self.revealed = Some((id, n));
        }
    }

    /// Shows the hosts import `id` listed last (L1, a job's `[ Show in
    /// Services ]`): filters that would hide them are cleared, they are
    /// expanded and the first is selected. Returns how many there are.
    pub fn show_import(&mut self, id: hexe_core::assets::ImportId) -> usize {
        let hosts: Vec<HostId> = self
            .hosts
            .iter()
            .filter(|h| h.last_import == Some(id))
            .map(|h| h.id)
            .collect();
        let Some(first) = hosts.first().copied() else {
            return 0;
        };
        self.filter = ServiceFilter::default();
        self.field = None;
        for h in &hosts {
            self.collapsed.remove(h);
        }
        self.refresh_rows();
        if let Some(i) = self.rows.iter().position(|r| r.key == Key::Host(first)) {
            self.select(i);
        }
        hosts.len()
    }

    /// Sets the import history (tests).
    #[cfg(test)]
    pub fn set_imports(&mut self, imports: Vec<ImportRecord>) {
        self.imports = imports;
    }

    /// Caches observations (tests).
    #[cfg(test)]
    pub fn set_observations(&mut self, id: ServiceId, obs: Vec<Observation>) {
        self.observations.insert(id, obs);
    }

    /// Loads the selected service's observations, and the job results of
    /// the selected and every expanded service, if they are not cached.
    pub fn sync(&mut self, api: Option<&dyn TargetApi>) {
        let Some(api) = api else { return };
        let mut want: Vec<ServiceId> = Vec::new();
        if let Some(t) = &self.urls {
            want.push(t.service);
        }
        if let Some(Key::Service(s) | Key::Group(s, _)) = self.selected_key() {
            if !want.contains(&s) {
                want.push(s);
            }
        }
        for r in &self.rows {
            if let Key::Group(s, Group::Urls) = r.key {
                if !want.contains(&s) {
                    want.push(s);
                }
            }
        }
        for s in want {
            if !self.results.contains_key(&s) && !self.results_loading(s) {
                self.results_req.insert(api.assets_results(s), s);
            }
        }
        let id = match self.selected_key() {
            Some(Key::Service(s) | Key::Group(s, _)) => s,
            _ => return,
        };
        if self.observations.contains_key(&id) || self.obs_req.is_some_and(|(_, s)| s == id) {
            return;
        }
        self.obs_req = Some((api.assets_observations(id), id));
    }

    /// A new scope (marks and the `scope` chip).
    pub fn set_scope(&mut self, scope: &Scope) {
        if self.scope != *scope {
            self.scope = scope.clone();
            if self.filter.in_scope {
                self.refresh_rows();
            }
        }
    }

    // ---- the URL table (L6) ------------------------------------------------

    /// Opens the URL table of `service` (a service in this copy).
    pub fn open_urls(&mut self, service: ServiceId) -> bool {
        if self.service(service).is_none() {
            return false;
        }
        if self.urls.as_ref().is_none_or(|t| t.service != service) {
            self.urls = Some(urls::UrlTable::new(service));
        }
        self.refresh_urls();
        true
    }

    /// Closes the URL table; the tree selects the service's URLs row.
    pub fn close_urls(&mut self) {
        let Some(t) = self.urls.take() else { return };
        self.expanded.insert(t.service);
        self.refresh_rows();
        let key = Key::Group(t.service, Group::Urls);
        if let Some(i) = self.rows.iter().position(|r| r.key == key) {
            self.select(i);
        }
    }

    /// Whether the URL table shows beside the tree (wide) rather than in
    /// its place.
    pub fn urls_wide(&self) -> bool {
        self.body_width >= URLS_WIDE
    }

    /// The pane the URL table is in (see [`url_pane`]).
    pub fn table_pane(&self) -> usize {
        url_pane(self.urls_wide())
    }

    /// The open table's URLs (none while they load).
    pub fn table_urls(&self) -> &[DiscoveredUrl] {
        self.urls
            .as_ref()
            .and_then(|t| self.results.get(&t.service))
            .map_or(&[], |r| r.urls.as_slice())
    }

    /// Runs `f` on the open table with its URLs.
    pub fn with_urls<R>(
        &mut self,
        f: impl FnOnce(&mut urls::UrlTable, &[DiscoveredUrl]) -> R,
    ) -> Option<R> {
        let t = self.urls.as_mut()?;
        let list = self
            .results
            .get(&t.service)
            .map_or(&[][..], |r| r.urls.as_slice());
        Some(f(t, list))
    }

    /// Recomputes the open table's rows over its URLs.
    pub fn refresh_urls(&mut self) {
        let Some(t) = self.urls.as_mut() else { return };
        match self.results.get(&t.service) {
            // Marks outlive a reload (they go only with their URL).
            Some(r) => {
                t.prune_marks(&r.urls);
                t.refresh(&r.urls);
            }
            None => t.refresh(&[]),
        }
    }

    // ---- rows ------------------------------------------------------------

    /// Recomputes the visible rows and finds the selection again.
    pub fn refresh_rows(&mut self) {
        let needle = Needle::new(&self.filter.text);
        let narrowing = self.filter.open
            || self.filter.closed
            || self.filter.filtered
            || !needle.names.is_empty();
        let mut rows = Vec::new();
        for h in self.hosts.iter() {
            if self.filter.in_scope && text::host_scope(h, &self.scope) != ScopeStatus::InScope {
                continue;
            }
            let hay = host_haystack(h);
            let shown: Vec<&Service> = self
                .services_of(h.id)
                .filter(|s| self.passes(&needle, &hay, s))
                .collect();
            let alone = !narrowing && needle.words.iter().all(|w| hay.contains(w.as_str()));
            if shown.is_empty() && !alone {
                continue;
            }
            let has_children = !shown.is_empty();
            let expanded = has_children && !self.collapsed.contains(&h.id);
            rows.push(Row {
                key: Key::Host(h.id),
                depth: 0,
                has_children,
                expanded,
            });
            if !expanded {
                continue;
            }
            for s in shown {
                let open = self.expanded.contains(&s.id);
                rows.push(Row {
                    key: Key::Service(s.id),
                    depth: 1,
                    has_children: true,
                    expanded: open,
                });
                if open {
                    // UX §15.17 F5: ffuf only runs on HTTP services; the
                    // URLs row elsewhere only once it has URLs.
                    let urls = text::is_http(s)
                        || self.results.get(&s.id).is_some_and(|r| !r.urls.is_empty());
                    let groups = Group::ALL.iter().filter(|g| urls || **g != Group::Urls);
                    rows.extend(groups.map(|g| Row {
                        key: Key::Group(s.id, *g),
                        depth: 2,
                        has_children: false,
                        expanded: false,
                    }));
                }
            }
        }
        self.rows = rows;
        self.sel = self.find_selected();
        if let Some(i) = self.sel {
            self.selected = self.rows.get(i).map(|r| r.key);
        }
        self.clamp();
    }

    /// Whether service `s` of the host whose search text is `hay` passes
    /// the state chips and the filter text.
    fn passes(&self, needle: &Needle, hay: &str, s: &Service) -> bool {
        if !self.filter.state_ok(&s.state) {
            return false;
        }
        let name = text::service_name(s).unwrap_or_default().to_lowercase();
        let bare = s.name.as_deref().unwrap_or_default().to_lowercase();
        if !needle
            .names
            .iter()
            .all(|n| name.starts_with(n.as_str()) || bare.starts_with(n.as_str()))
        {
            return false;
        }
        let svc = service_haystack(s);
        needle
            .words
            .iter()
            .all(|w| hay.contains(w.as_str()) || svc.contains(w.as_str()))
    }

    /// Every service the filter and chips show (L10 "Run action on
    /// matching services…"), with its host, in tree order, whether or not
    /// its host is collapsed.
    pub fn shown_services(&self) -> Vec<(Host, Service)> {
        let needle = Needle::new(&self.filter.text);
        let mut out = Vec::new();
        for h in self.hosts.iter() {
            if self.filter.in_scope && text::host_scope(h, &self.scope) != ScopeStatus::InScope {
                continue;
            }
            let hay = host_haystack(h);
            for s in self.services_of(h.id) {
                if self.passes(&needle, &hay, s) {
                    out.push((h.clone(), s.clone()));
                }
            }
        }
        out
    }

    /// The row of the selection, or of the nearest item above it.
    fn find_selected(&self) -> Option<usize> {
        let mut key = self.selected?;
        loop {
            if let Some(i) = self.rows.iter().position(|r| r.key == key) {
                return Some(i);
            }
            key = self.parent(key)?;
        }
    }

    fn parent(&self, key: Key) -> Option<Key> {
        match key {
            Key::Host(_) => None,
            Key::Service(s) => self.service(s).map(|s| Key::Host(s.host_id)),
            Key::Group(s, _) => Some(Key::Service(s)),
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

    fn page(&self) -> usize {
        usize::from(self.view_rows.max(1))
    }

    fn clamp(&mut self) {
        let max = self.rows.len().saturating_sub(self.page());
        self.offset = self.offset.min(max);
        if let Some(s) = self.sel {
            if s < self.offset {
                self.offset = s;
            } else if s >= self.offset + self.page() {
                self.offset = s + 1 - self.page();
            }
        }
    }

    // ---- selection and expansion ----------------------------------------

    /// Selects row `i` (clamped).
    pub fn select(&mut self, i: usize) {
        let Some(last) = self.rows.len().checked_sub(1) else {
            return;
        };
        let i = i.min(last);
        if self.sel != Some(i) {
            self.detail_offset = 0;
        }
        self.sel = Some(i);
        self.selected = self.rows.get(i).map(|r| r.key);
        self.clamp();
    }

    /// Moves the selection by `delta` rows; with nothing selected, down
    /// selects the first row and up the last.
    pub fn move_by(&mut self, delta: i64) {
        let i = match self.sel {
            Some(s) => {
                let s = i64::try_from(s).unwrap_or(i64::MAX);
                usize::try_from(s.saturating_add(delta).max(0)).unwrap_or(0)
            }
            None if delta < 0 => self.rows.len().saturating_sub(1),
            None => 0,
        };
        self.select(i);
    }

    /// Moves by a page.
    pub fn page_by(&mut self, pages: i64) {
        let page = i64::try_from(self.page()).unwrap_or(1);
        self.move_by(pages.saturating_mul(page));
    }

    /// Scrolls the viewport (the wheel) without moving the selection.
    pub fn scroll_by(&mut self, delta: i32) {
        let max = self.rows.len().saturating_sub(self.page());
        let next = i64::try_from(self.offset)
            .unwrap_or(i64::MAX)
            .saturating_add(i64::from(delta));
        self.offset = usize::try_from(next.max(0)).unwrap_or(0).min(max);
    }

    /// Scrolls the detail pane, clamped to its `lines`.
    pub fn detail_scroll_by(&mut self, delta: i64, lines: usize) {
        let max = lines.saturating_sub(usize::from(self.detail_area.0.max(1)));
        let next = i64::try_from(self.detail_offset)
            .unwrap_or(i64::MAX)
            .saturating_add(delta);
        self.detail_offset = usize::try_from(next.max(0)).unwrap_or(0).min(max);
    }

    fn set_open(&mut self, key: Key, open: bool) {
        match key {
            Key::Host(h) => {
                if open {
                    self.collapsed.remove(&h);
                } else {
                    self.collapsed.insert(h);
                }
            }
            Key::Service(s) => {
                if open {
                    self.expanded.insert(s);
                } else {
                    self.expanded.remove(&s);
                }
            }
            Key::Group(..) => {}
        }
    }

    /// Right: expands the selected item, or goes to its first child.
    pub fn expand(&mut self) {
        let Some(i) = self.sel else {
            self.move_by(1);
            return;
        };
        let Some(row) = self.rows.get(i).copied() else {
            return;
        };
        if !row.has_children {
            return;
        }
        if row.expanded {
            self.select(i + 1);
        } else {
            self.set_open(row.key, true);
            self.refresh_rows();
        }
    }

    /// Left: collapses the selected item, or goes to its parent.
    pub fn collapse(&mut self) {
        let Some(row) = self.sel.and_then(|i| self.rows.get(i)).copied() else {
            return;
        };
        if row.expanded {
            self.set_open(row.key, false);
            self.refresh_rows();
        } else if let Some(p) = self.parent(row.key) {
            if let Some(i) = self.rows.iter().position(|r| r.key == p) {
                self.select(i);
            }
        }
    }

    /// Expands or collapses row `i` and selects it.
    pub fn toggle(&mut self, i: usize) {
        let Some(row) = self.rows.get(i).copied() else {
            return;
        };
        self.select(i);
        if row.has_children {
            self.set_open(row.key, !row.expanded);
            self.refresh_rows();
        }
    }

    /// Expands every host; the number of hosts that opened.
    pub fn expand_all(&mut self) -> usize {
        let n = self.collapsed.len();
        self.collapsed.clear();
        self.refresh_rows();
        n
    }

    /// Collapses every host and service; the selection moves to its host.
    pub fn collapse_all(&mut self) {
        let host = match self.selection() {
            (Some(h), _) => Some(Key::Host(h.id)),
            _ => None,
        };
        self.collapsed = self.hosts.iter().map(|h| h.id).collect();
        self.expanded.clear();
        if host.is_some() {
            self.selected = host;
        }
        self.refresh_rows();
    }

    /// Applies a filter toggle.
    pub fn toggle_filter(&mut self, t: ServiceToggle) {
        self.filter.toggle(t);
        self.refresh_rows();
    }

    /// Sets the filter text.
    pub fn set_text(&mut self, text: &str) {
        if self.filter.text != text {
            self.filter.text = text.to_owned();
            self.refresh_rows();
        }
    }

    /// Narrows the filter to the selected service's name: `name:<name>`
    /// replaces any earlier `name:` word. False if no service with a name
    /// is selected, or the name holds a space or a control character (it
    /// could not be typed back as one word).
    pub fn only_name(&mut self) -> bool {
        let Some(name) = self.selection().1.and_then(text::service_name) else {
            return false;
        };
        if name.is_empty()
            || name
                .chars()
                .any(|c| c.is_whitespace() || hexe_core::http::display::is_hidden_char(c))
        {
            return false;
        }
        let mut words: Vec<&str> = self
            .filter
            .text
            .split_whitespace()
            .filter(|w| {
                let w = w.to_lowercase();
                !w.starts_with("name:") && !w.starts_with("service:")
            })
            .collect();
        let token = format!("name:{name}");
        words.push(&token);
        let text = words.join(" ");
        self.field = None;
        self.set_text(&text);
        true
    }

    /// Opens the filter field.
    pub fn open_field(&mut self) {
        self.field_before = self.filter.text.clone();
        self.field = Some(LineInput::with_text(&self.filter.text));
    }

    /// Closes the filter field: `keep` keeps the text (Enter, blur), else
    /// the text it opened with comes back (Esc).
    pub fn close_field(&mut self, keep: bool) {
        if self.field.take().is_some() && !keep {
            let before = std::mem::take(&mut self.field_before);
            self.set_text(&before);
        }
    }
}

#[cfg(test)]
pub(crate) mod fixture {
    //! Hand-made hosts and services for state and render tests (fixed
    //! times, hostile names).

    use std::net::IpAddr;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use hexe_core::assets::{
        Host, HostId, Hostname, HostnameSource, ImportCounts, ImportFormat, ImportId, ImportRecord,
        Observation, Proto, ScriptOutput, Service, ServiceId, Tunnel,
    };

    /// 2026-11-01 10:00 UTC plus `mins` minutes.
    pub fn at(mins: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_793_527_200 + mins * 60)
    }

    fn name(n: &str, source: HostnameSource, validated: bool) -> Hostname {
        Hostname {
            name: n.to_owned(),
            source,
            validated,
        }
    }

    /// A host.
    pub fn host(id: i64, ip: Option<&str>, names: Vec<Hostname>) -> Host {
        Host {
            id: HostId(id),
            addresses: ip
                .and_then(|a| a.parse::<IpAddr>().ok())
                .into_iter()
                .collect(),
            mac: None,
            hostnames: names,
            os: None,
            os_accuracy: None,
            os_cpe: Vec::new(),
            state: "up".to_owned(),
            scripts: Vec::new(),
            first_seen: at(0),
            last_seen: at(60),
            last_import: Some(ImportId(2)),
            notes: String::new(),
        }
    }

    /// A service.
    pub fn service(id: i64, host: i64, port: u16, state: &str, svc: Option<&str>) -> Service {
        Service {
            source: None,
            id: ServiceId(id),
            host_id: HostId(host),
            proto: Proto::Tcp,
            port,
            state: state.to_owned(),
            name: svc.map(str::to_owned),
            product: None,
            version: None,
            extrainfo: None,
            ostype: None,
            tunnel: None,
            cpe: Vec::new(),
            scripts: Vec::new(),
            first_seen: at(0),
            last_seen: at(60),
            last_import: Some(ImportId(2)),
            seen_in_last_import: true,
        }
    }

    /// Three hosts: a web server with a validated and a hostile PTR name,
    /// a mail host whose only name is hostile, and a host without an
    /// address.
    pub fn data() -> (Vec<Host>, Vec<Service>) {
        let mut web = host(
            1,
            Some("192.0.2.10"),
            vec![
                name("www.example", HostnameSource::User, true),
                name("-oX /tmp/x", HostnameSource::Ptr, false),
            ],
        );
        web.os = Some("Linux 5.0 - 6.2".to_owned());
        web.os_accuracy = Some(96);
        web.scripts = vec![ScriptOutput {
            id: "clock-skew".to_owned(),
            output: "0s".to_owned(),
            truncated: false,
        }];
        let mail = host(
            2,
            Some("192.0.2.20"),
            vec![name("a\u{1b}]52;c;aGk=\u{7}", HostnameSource::Ptr, false)],
        );
        let named = host(
            3,
            None,
            vec![name("internal.example", HostnameSource::User, true)],
        );
        let mut ssh = service(10, 1, 22, "open", Some("ssh"));
        ssh.product = Some("OpenSSH".to_owned());
        ssh.version = Some("9.7p1".to_owned());
        ssh.extrainfo = Some("protocol 2.0".to_owned());
        ssh.cpe = vec!["cpe:/a:openbsd:openssh:9.7p1".to_owned()];
        ssh.scripts = vec![ScriptOutput {
            id: "ssh-hostkey".to_owned(),
            output: "\n  256 aa:bb (ECDSA)\n  256 cc:dd (ED25519)".to_owned(),
            truncated: false,
        }];
        let mut http = service(11, 1, 80, "closed", Some("http"));
        http.product = Some("Apache httpd\u{1b}[2J".to_owned());
        http.version = Some("2.4.58".to_owned());
        http.scripts = vec![ScriptOutput {
            id: "http-title".to_owned(),
            output: "It works\u{1b}]52;c;aGk=\u{7}".to_owned(),
            truncated: true,
        }];
        http.seen_in_last_import = true;
        let mut tls = service(12, 1, 443, "open", Some("http"));
        tls.product = Some("nginx".to_owned());
        tls.version = Some("1.24.0".to_owned());
        tls.tunnel = Some(Tunnel::Ssl);
        tls.seen_in_last_import = false;
        let mut smtp = service(20, 2, 25, "open", Some("smtp"));
        smtp.product = Some("Postfix smtpd".to_owned());
        let mut dns = service(21, 2, 53, "open|filtered", Some("domain"));
        dns.proto = Proto::Udp;
        let ftp = service(30, 3, 21, "filtered", Some("ftp"));
        (vec![web, mail, named], vec![ssh, http, tls, smtp, dns, ftp])
    }

    /// Two imports.
    pub fn imports() -> Vec<ImportRecord> {
        let rec = |id: i64, file: &str, started: u64, counts: ImportCounts| ImportRecord {
            skipped_origins: Vec::new(),
            id: ImportId(id),
            file_name: file.to_owned(),
            sha256: [0; 32],
            format: ImportFormat::NmapXml,
            scanner_version: Some("7.94".to_owned()),
            nmap_args: Some(format!("nmap -sV -oX {file} 192.0.2.0/24")),
            started: Some(at(started)),
            imported_at: at(started + 5),
            counts,
        };
        vec![
            rec(
                1,
                "scan1.xml",
                0,
                ImportCounts {
                    hosts_new: 2,
                    services_new: 5,
                    services_seen: 5,
                    ..ImportCounts::default()
                },
            ),
            rec(
                2,
                "scan2\u{1b}[31m.xml",
                1440,
                ImportCounts {
                    hosts_new: 1,
                    hosts_updated: 1,
                    services_new: 1,
                    services_updated: 1,
                    services_seen: 3,
                    ..ImportCounts::default()
                },
            ),
        ]
    }

    /// The history of service 11 (`80/tcp`): open, then closed.
    pub fn observations() -> Vec<Observation> {
        vec![
            Observation {
                import_id: ImportId(1),
                service_id: ServiceId(11),
                state: "open".to_owned(),
                name: Some("http".to_owned()),
                product: Some("Apache httpd".to_owned()),
                version: Some("2.4.58".to_owned()),
            },
            Observation {
                import_id: ImportId(2),
                service_id: ServiceId(11),
                state: "closed".to_owned(),
                name: Some("http".to_owned()),
                product: None,
                version: None,
            },
        ]
    }
}
