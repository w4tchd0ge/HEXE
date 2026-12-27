//! The full example project (`Open example project`, `hexe --example`;
//! `docs/design/tour-demo.md` §15): a small made-up engagement in which
//! every view has something to look at. The tutorial's example project
//! ([`super::example`]) stays the twenty requests its steps name.
//!
//! In order:
//!
//! 1. [`before_stores`]: Recast tabs, in the file Recast loads.
//! 2. [`seed_network`]: the made-up scans, shares and jobs
//!    ([`hexe_core::demo::lab`]), before the app attaches.
//! 3. [`browse_on`]: a few hundred requests and a WebSocket chat through
//!    HEXE's own proxy, right after the twenty.
//! 4. [`work`]: what a tester would have left behind: marks and notes on
//!    rows, scans of the shop's planted flaws (the real checks, really
//!    run), findings, tags, Oracle callbacks, a canary sighting.
//!
//! No tool is started and nothing but the shop is ever dialled: the
//! connect policy of the example project holds here as well. Oracle runs on
//! an in-process backend; its callbacks are made up. [`browse`] answers a
//! folder or a file the user asks for in the Map's browser from the
//! made-up trees, after the same gate and the same confirm.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use hexe_core::canary::sightings::{SightingReport, Sink};
use hexe_core::canary::{Canary, CanaryId};
use hexe_core::demo::browsing::{self, CANARY};
use hexe_core::demo::lab;
use hexe_core::demo::RequestForm;
use hexe_core::findings::{
    evidence_from_history, Asset, FindingDraft, NewEvidence, Severity, Status,
};
use hexe_core::history::{
    Highlight, HistoryId, HistoryQuery, HistoryStore, HistorySummary, NewEntry, ToolSource,
};
use hexe_core::http::HttpMessage;
use hexe_core::insertion::{discover_with, DiscoverOptions, InsertionPoint};
use hexe_core::jobs::{JobId, JobRequest};
use hexe_core::net::{Client, Scheme, SendOptions, Target};
use hexe_core::oast::{
    DnsDetails, DnsQueryType, HttpDetails, HttpProtocol, Interaction, InteractionId,
    InteractionKind, MemoryBackend, Payload, ServerLocation,
};
use hexe_core::project::recast_file;
use hexe_core::recast::{CaptureDef, CaptureWhere, GroupMode, RecastSet};
use hexe_core::scope::{Protocol, Scope, ScopeRule};

use super::example::CancellationToken;
use super::notice::EngineNotice;
use super::{EngineHandle, OastBackendChoice, OastOptions, ScanRequest};

/// The made-up Oracle server's name (reserved; it is never asked).
const ORACLE: &str = "oracle.acme.example";

/// How long [`work`] waits for something the engine does by itself (the
/// checks to load, Oracle to register, a scan to end).
const PATIENCE: Duration = Duration::from_secs(10);

/// The in-process Oracle and the options that run it.
pub(super) fn oracle() -> (MemoryBackend, OastOptions) {
    let backend = MemoryBackend::new(Some(ServerLocation::new(ORACLE)));
    let options = OastOptions {
        backend: OastBackendChoice::Custom(Arc::new(backend.clone())),
        poll: hexe_core::oast::PollerConfig::default(),
        consent: None,
    };
    (backend, options)
}

/// The scope: the shop, and the made-up networks. The connect policy still
/// refuses every address but the shop's.
pub(super) fn scope(shop: Scope) -> Scope {
    let rules = lab::NETWORKS
        .into_iter()
        .chain(["*.acme.example", "acme.example"]);
    rules.fold(shop, |scope, spec| {
        match ScopeRule::host(spec).map(|r| r.with_protocol(Protocol::Any)) {
            Ok(rule) => scope.include(rule),
            Err(e) => {
                // Never expected for these constants.
                tracing::error!(error = %e, spec, "example scope rule");
                scope
            }
        }
    })
}

/// Files the made-up network (a reopened project keeps what it has).
pub(super) async fn seed_network(
    assets: &hexe_core::assets::AssetStore,
    shop: SocketAddr,
    project_dir: Option<&Path>,
) {
    let begun = std::time::Instant::now();
    match lab::seed(assets, shop, project_dir).await {
        Ok(()) => tracing::info!(ms = begun.elapsed().as_millis(), "example network filed"),
        Err(e) => tracing::warn!(error = %e, "example network incomplete"),
    }
}

fn shop_target(shop: SocketAddr) -> Target {
    Target::new(Scheme::Http, shop.ip().to_string(), shop.port())
}

fn request(shop: SocketAddr, line: &str, headers: &str, body: &str) -> HttpMessage {
    let length = if body.is_empty() {
        String::new()
    } else {
        format!("Content-Length: {}\r\n", body.len())
    };
    HttpMessage::request(
        format!("{line} HTTP/1.1\r\nHost: {shop}\r\n{headers}{length}\r\n{body}").into_bytes(),
    )
}

/// The Recast tabs: a `login flow` group whose second member needs the
/// first one's cookie and whose third needs the form's token, and two
/// single requests. Nothing is sent (rule 9).
fn recast_tabs(shop: SocketAddr) -> RecastSet {
    const FORM: &str = "Content-Type: application/x-www-form-urlencoded\r\n";
    let mut set = RecastSet::new();
    let mut open = |title: &str, message: HttpMessage| {
        let id = set.open_message(message, shop_target(shop));
        set.rename(id, Some(title.to_owned()));
        id
    };
    let login = open(
        "sign in",
        request(shop, "POST /login", FORM, "user=ada&pass=demo"),
    );
    let form = open(
        "profile form",
        request(shop, "GET /account/profile", "", ""),
    );
    let save = open(
        "save profile",
        request(
            shop,
            "POST /account/profile",
            FORM,
            "csrf={{csrf}}&display_name=Ada",
        ),
    );
    open(
        "stock: try a quote",
        request(shop, "GET /api/v2/stock?supplier=north", "", ""),
    );
    open(
        "another customer",
        request(shop, "GET /api/v1/users/43", "", ""),
    );
    if let Ok(group) = set.new_group(Some("login flow"), GroupMode::default()) {
        for tab in [login, form, save] {
            let _ = set.add_to_group(group, tab);
        }
        let csrf = CaptureDef::new(
            "csrf",
            CaptureWhere::Regex,
            r#"name="csrf" value="([^"]+)""#,
        );
        if let Err(e) = set.set_captures(form, vec![csrf]) {
            tracing::warn!(error = %e, "example capture");
        }
    }
    set.activate(login);
    set
}

/// Writes the Recast tabs where Recast will load them from, unless the
/// project already has some.
pub(super) async fn before_stores(recast: Option<std::path::PathBuf>, shop: SocketAddr) {
    let Some(path) = recast else {
        return;
    };
    let job = move || {
        if path.exists() {
            return Ok(());
        }
        recast_file::save(&path, &recast_tabs(shop)).map_err(|e| e.to_string())
    };
    match tokio::task::spawn_blocking(job).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => tracing::warn!(error = %e, "example Recast tabs not written"),
        Err(e) => tracing::warn!(error = %e, "example Recast task"),
    }
}

/// Watches the example's canary; before the traffic that carries it.
pub(super) fn plant_canary(handle: &EngineHandle) {
    match CanaryId::parse(CANARY) {
        Ok(id) => handle.canary_add(Canary::new(id, "example: name field")),
        Err(e) => tracing::error!(error = %e, "example canary"),
    }
}

/// Sends the visits and the chat, one after another, and returns how many
/// rows they make. Through the proxy at `via`, or straight to the shop
/// and stored as Recast rows when the proxy is not listening.
pub(super) async fn browse_on(
    client: &Client,
    store: &HistoryStore,
    shop: SocketAddr,
    via: Option<SocketAddr>,
    sid: &str,
    cancel: &CancellationToken,
) -> Result<usize, String> {
    let form = match via {
        Some(_) => RequestForm::Absolute,
        None => RequestForm::Origin,
    };
    let target = shop_target(via.unwrap_or(shop));
    let mut rows = 0;
    for visit in browsing::visits() {
        if cancel.is_cancelled() {
            return Ok(rows);
        }
        let message = visit.to_request(shop, form, sid);
        let x = client
            .send(&target, &message, &SendOptions::default())
            .await
            .map_err(|e| format!("{} {} failed: {e}", visit.method, visit.path))?;
        if via.is_none() {
            let mut row = NewEntry::new(
                ToolSource::Recast,
                shop_target(shop),
                x.request,
                Some(x.response),
            );
            row.origin_ref = Some("example/seed".to_owned());
            store.insert(vec![row]).await.map_err(|e| e.to_string())?;
        }
        rows += 1;
    }
    if let Some(proxy) = via {
        browsing::chat(proxy, shop, sid)
            .await
            .map_err(|e| format!("the support chat failed: {e}"))?;
        rows += 1;
    }
    Ok(rows)
}

/// The recorded rows, oldest first.
struct Rows(Vec<HistorySummary>);

impl Rows {
    async fn read(store: &HistoryStore) -> Self {
        let query = HistoryQuery {
            limit: 2_000,
            ..HistoryQuery::default()
        };
        let mut rows = store.query(query).await.unwrap_or_else(|e| {
            tracing::warn!(error = %e, "example rows");
            Vec::new()
        });
        rows.sort_by_key(|r| r.id.0);
        Self(rows)
    }

    /// The first row of `method` whose URL contains `path`.
    fn first(&self, method: &str, path: &str) -> Option<&HistorySummary> {
        self.0
            .iter()
            .find(|r| r.method == method && r.url.contains(path))
    }
}

/// Marks and notes on rows: `(method, path, colour, note)`.
const MARKS: &[(&str, &str, Highlight, &str)] = &[
    (
        "POST",
        "/api/v1/cart",
        Highlight::Red,
        "takes a negative qty, written up",
    ),
    (
        "GET",
        "/api/v1/export",
        Highlight::Orange,
        "stack trace, ask who reads these",
    ),
    (
        "GET",
        "/api/v1/users/42",
        Highlight::Yellow,
        "try the neighbours' numbers",
    ),
    (
        "GET",
        "/go?next=",
        Highlight::Cyan,
        "where else does it go?",
    ),
    (
        "GET",
        "/api/v2/config",
        Highlight::Red,
        "a payment key in here (made up)",
    ),
    (
        "GET",
        "/api/openapi.json",
        Highlight::Green,
        "the API's map, start here",
    ),
    (
        "GET",
        "/ws/support",
        Highlight::Blue,
        "support chat, not tested yet",
    ),
];

/// The scans to run: `(check, method, path, point)`; the point by name or
/// by its context (`path.full`).
const SCANS: &[(&str, &str, &str, &str)] = &[
    ("reflected-input", "GET", "/search?q=boots", "q"),
    (
        "error-dialect-sql",
        "GET",
        "/api/v2/stock?supplier=north",
        "supplier",
    ),
    ("open-redirect", "GET", "/go?next=", "next"),
    ("vcs-metadata-exposed", "GET", "/robots.txt", "path.full"),
    (
        "crossdomain-policy-probe",
        "GET",
        "/robots.txt",
        "path.full",
    ),
    ("backup-file-probe", "GET", "/static/app.js", "path.suffix"),
    ("open-redirect", "GET", "/search?q=boots", "sort"),
];

/// Everything a tester would have done with the recorded traffic. Runs
/// after the example project says it is ready; the views fill as it goes.
pub(super) async fn work(
    handle: EngineHandle,
    shop: SocketAddr,
    oracle: MemoryBackend,
    cancel: CancellationToken,
) {
    let Some(store) = handle.history().cloned() else {
        return;
    };
    let begun = std::time::Instant::now();
    let rows = Rows::read(&store).await;
    for (method, path, colour, note) in MARKS {
        let Some(row) = rows.first(method, path) else {
            tracing::warn!(method, path, "example mark: no such row");
            continue;
        };
        let marked = store.set_highlight(row.id, Some(*colour)).await;
        let noted = store.set_comment(row.id, Some((*note).to_owned())).await;
        if let Some(e) = marked.err().or(noted.err()) {
            tracing::warn!(error = %e, "example mark");
        }
    }
    tag_hosts(&handle);
    write_up(&handle, &store, &rows).await;
    let stopped = tokio::select! {
        () = cancel.cancelled() => true,
        () = async {
            call_back(&handle, shop, &oracle, &rows).await;
            scan(&handle, shop, &store, &rows).await;
        } => false,
    };
    tracing::info!(
        ms = begun.elapsed().as_millis(),
        stopped,
        "example engagement ready"
    );
}

/// Tags on two made-up hosts (the Map's cards).
fn tag_hosts(handle: &EngineHandle) {
    use hexe_core::graph::NodeId;
    let entity =
        |host: &str| hexe_core::graph::view::EntityRef::from_node(NodeId::Host(host.into()));
    let graph = handle.graph();
    for (host, tag) in [("192.0.2.20", "guest-access"), ("192.0.2.30", "old-ftp")] {
        graph.entity_tag_add(entity(host), tag.to_owned());
    }
    graph.entity_note_set(
        entity("192.0.2.20"),
        "Example: Backups is readable as guest. Ask who owns it.".to_owned(),
    );
}

/// Four findings, two with the exchange that shows them.
async fn write_up(handle: &EngineHandle, store: &HistoryStore, rows: &Rows) {
    let Some(findings) = handle.inner.findings.clone() else {
        return;
    };
    let draft = |title: &str, severity, status, asset, description: &str, fix: &str| FindingDraft {
        severity,
        status,
        assets: vec![asset],
        description: description.to_owned(),
        remediation: fix.to_owned(),
        author: "example".to_owned(),
        tags: ["example".to_owned()].into(),
        ..FindingDraft::titled(title)
    };
    let url = |row: Option<&HistorySummary>| {
        let url = row.map(|r| r.url.clone());
        Asset {
            url,
            ..Asset::host("127.0.0.1")
        }
    };
    let cart = rows.first("POST", "/api/v1/cart");
    let export = rows.first("GET", "/api/v1/export");
    let list = [
        (
            draft(
                "The cart accepts a negative amount",
                Severity::High,
                Status::Confirmed,
                url(cart),
                "`POST /api/v1/cart` takes any whole `qty`, `-3` included.",
                "Refuse amounts below 1 on the server.",
            ),
            cart.map(|r| r.id),
            "The ordinary request; cast it with `\"qty\":-3`.",
        ),
        (
            draft(
                "The CSV export prints a stack trace",
                Severity::Low,
                Status::Confirmed,
                url(export),
                "`GET /api/v1/export` answers 500 with file names and line numbers.",
                "Log the trace, answer with a plain error.",
            ),
            export.map(|r| r.id),
            "The whole trace is in the answer.",
        ),
        (
            draft(
                "Backups are readable without an account",
                Severity::High,
                Status::Draft,
                Asset::host("192.0.2.20"),
                "The share `Backups` on fs01 lists and reads as `guest`, database dumps included.",
                "Remove the guest account's access to the share.",
            ),
            None,
            "Listed on 2026-11-16 and 2026-11-18, see Jobs. (Made up.)",
        ),
        (
            draft(
                "The web front's certificate has expired",
                Severity::Medium,
                Status::Retest,
                Asset::host("www.acme.example"),
                "sslscan: not valid after 11 August 2026; TLS 1.0 is still offered.",
                "Renew the certificate and turn TLS 1.0 off.",
            ),
            None,
            "See the sslscan job. (Made up.)",
        ),
    ];
    for (draft, row, caption) in list {
        let evidence = match row {
            Some(id) => evidence_from_history(store, id, Vec::new(), Some(caption.to_owned()))
                .await
                .unwrap_or_else(|_| NewEvidence::note(caption)),
            None => NewEvidence::note(caption),
        };
        if let Err(e) = findings.create(draft, vec![evidence]).await {
            tracing::warn!(error = %e, "example finding");
        }
    }
}

/// Asks `ready` until it answers or [`PATIENCE`] is over.
async fn wait_for<T>(mut ready: impl FnMut() -> Option<T>) -> Option<T> {
    let end = tokio::time::Instant::now() + PATIENCE;
    loop {
        if let Some(v) = ready() {
            return Some(v);
        }
        if tokio::time::Instant::now() >= end {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Three Oracle payloads and what "called back", and a sighting of the
/// canary, paired with the first payload.
async fn call_back(handle: &EngineHandle, shop: SocketAddr, oracle: &MemoryBackend, rows: &Rows) {
    let mut payloads = Vec::new();
    for note in [
        "example: review text, sku A-1003",
        "example: newsletter e-mail",
        "example: Referer of /products",
    ] {
        let made = wait_for(|| {
            handle
                .oast_generate_payload_noted(None, Some(note.to_owned()))
                .ok()
        })
        .await;
        let Some(p) = made else {
            tracing::warn!("example Oracle did not start");
            return;
        };
        payloads.push(p);
    }
    let mail = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 25));
    let web = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 10));
    if let [review, news, _] = payloads.as_slice() {
        for (payload, from, http) in [
            (review, web, false),
            (review, web, true),
            (news, mail, false),
        ] {
            oracle.record(interaction(payload, from, http));
        }
    }
    handle.oast_poll_now();
    let (Ok(canary), Some(first)) = (CanaryId::parse(CANARY), payloads.first()) else {
        return;
    };
    handle.canary_pair(&canary, Some(first.id().clone()));
    let Some(row) = rows.first("GET", "/recent") else {
        return;
    };
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0);
    let page = format!("http://{shop}/recent");
    let Ok(url) = hexe_core::assets::validate::http_url(&page) else {
        return;
    };
    let report = SightingReport {
        canary,
        page: url,
        frame_url: page.clone(),
        sink: Sink::InnerHtml,
        snippet: format!("<strong>{CANARY}</strong>"),
        stack: format!("showRecent@{page}:1:1 (made up)"),
        when_ms: now,
    };
    handle.sightings().record(&report, Some(row.id.0), now);
    handle.inner.sightings_writer.changed(None);
}

fn interaction(payload: &Payload, from: IpAddr, http: bool) -> Interaction {
    let host = format!("{}.{ORACLE}", payload.label());
    let kind = if http {
        InteractionKind::Http
    } else {
        InteractionKind::Dns
    };
    Interaction {
        no_server_time: false,
        id: InteractionId::new(format!("example-{kind}-{}", payload.id().as_str())),
        kind,
        at: SystemTime::now(),
        client_ip: from,
        client_port: 41_822,
        dns: (!http).then(|| DnsDetails {
            qtype: DnsQueryType::A,
            raw_query: dns_query(&host),
        }),
        http: http.then(|| HttpDetails {
            protocol: HttpProtocol::Http,
            request: HttpMessage::request(
                format!(
                    "GET /preview HTTP/1.1\r\nHost: {host}\r\nUser-Agent: AcmeLinkPreview/1.0 (example)\r\n\r\n"
                )
                .into_bytes(),
            ),
            response: None,
        }),
        smtp: None,
        payload_id: payload.id().clone(),
        custom_data: None,
        server: Some(ServerLocation::new(ORACLE)),
        provider: None,
    }
}

/// A DNS question for `host`'s A record, on the wire.
fn dns_query(host: &str) -> Vec<u8> {
    let mut out = vec![0x48, 0x58, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in host.split('.') {
        out.push(u8::try_from(label.len()).unwrap_or(63));
        out.extend_from_slice(label.as_bytes());
    }
    out.extend_from_slice(&[0, 0, 1, 0, 1]);
    out
}

/// Runs [`SCANS`] one after another through the scanner's own door, the
/// project's scope attached.
async fn scan(handle: &EngineHandle, shop: SocketAddr, store: &HistoryStore, rows: &Rows) {
    let loaded = wait_for(|| (!handle.scanner_registry().is_empty()).then_some(())).await;
    if loaded.is_none() {
        return;
    }
    for (check, method, path, name) in SCANS {
        let found = match rows.first(method, path) {
            Some(row) => point(store, row.id, name).await,
            None => None,
        };
        let check = handle.scanner_registry().get(check).cloned();
        let (Some((message, point, row)), Some(check)) = (found, check) else {
            tracing::warn!(path, name, "example scan: no such point");
            continue;
        };
        let request =
            ScanRequest::new(shop_target(shop), message, point, check).with_base_row(Some(row.0));
        handle.scan_quick(request);
        let _ = wait_for(|| (handle.scans_running() == 0).then_some(())).await;
    }
}

async fn point(
    store: &HistoryStore,
    row: HistoryId,
    name: &str,
) -> Option<(HttpMessage, InsertionPoint, HistoryId)> {
    let record = store.get(row).await.ok()??;
    let options = DiscoverOptions {
        headers: true,
        host: true,
        structural: true,
    };
    let found = discover_with(&record.request, options);
    let point = found
        .points
        .into_iter()
        .chain(found.structural)
        .find(|p| p.name == name || p.context.taxonomy() == name)?;
    Some((record.request, point, row))
}

/// The customer request and the id in it the example's Ritual tab opens
/// on (the app hands it to Ritual as `Send to Ritual` would; not sent).
pub fn ritual_request(shop: SocketAddr) -> (HttpMessage, Target, std::ops::Range<usize>) {
    let message = request(shop, "GET /api/v1/users/42", "Accept: */*\r\n", "");
    let at = "GET /api/v1/users/".len();
    (message, shop_target(shop), at..at + 2)
}

/// Answers a browse run the gate has cleared, without nxc: the made-up
/// trees are read, and the result is filed and announced as a job's is.
pub(super) async fn browse(handle: &EngineHandle, request: JobRequest) -> Result<JobId, String> {
    let assets = handle
        .inner
        .assets
        .clone()
        .ok_or("assets are not available")?;
    let done = lab::browse(&assets, request)
        .await
        .map_err(|e| e.to_string())?;
    let id = done.id;
    // After the caller's `Submitted`: the view matches the job by its id.
    let ui = handle.inner.ui.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        ui.deliver(EngineNotice::JobChanged(Box::new(done))).await;
    });
    Ok(id)
}
