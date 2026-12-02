//! A built-in demo plugin, so I2 and the tests have something to load.
//!
//! [`demo_plugin`] is a **native** plugin exercising all three launch surfaces
//! (HTTP handler, passive check, context-menu contributor) and one **view**
//! (TV3, TV4): the `Hosts seen` tab, a list of the hosts its HTTP handler
//! has seen with a request count each, beside the details of the selected
//! host. The view's model changes as traffic is observed and as the user
//! moves the selection, and it offers three actions, one per kind of
//! effect a view can ask for that is safe to show: a notice, a request
//! handed to Recast (opened, never sent) and a finding draft.
//! [`rhai_demo_plugin`]
//! is the same idea as a sandboxed **Rhai** script, proving the two front ends
//! register through one boundary. Neither ships a working exploit; both are
//! benign hygiene checks.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use base64::Engine as _;

use crate::findings::Severity;
use crate::http::HttpMessage;

use super::rhai_bridge::{load_rhai, Budget};
use super::surface::{
    Annotation, ContextMenuContributor, FindingSide, HttpHandler, HttpOutcome, MenuContext,
    MenuItem, NoteLevel, ObservedExchange, PassiveCheck, PluginEffect, PluginFinding, SurfaceMeta,
};
use super::view::{
    ActionDecl, PaneDecl, PaneKind, PaneModel, RecastRequest, SplitDecl, StyleRole, StyledLine,
    ViewEffect, ViewEvent, ViewId, ViewModel, ViewProvider, ViewResponse, ViewSpec,
};
use super::{
    ApiVersion, Plugin, PluginContext, PluginError, PluginMeta, Registrar, ViewNotifier,
    API_VERSION,
};

const DEMO_ID: &str = "hexe.demo";
/// The id of the demo plugin's one view.
pub const DEMO_VIEW_ID: &str = "hosts";
/// Most hosts the demo view remembers (the rest are only counted).
const MAX_HOSTS: usize = 200;
/// Longest host name the demo view keeps, in bytes.
const MAX_HOST_BYTES: usize = 120;
/// Largest request the demo view keeps per host for `Send last request to
/// Recast`, in bytes (a larger one is not kept at all).
const MAX_KEPT_REQUEST: usize = 16 * 1024;
/// The demo view's action that marks the selected host.
pub const DEMO_ACTION_NOTE: &str = "note";
/// The demo view's action that hands the selected host's last request to
/// Recast.
pub const DEMO_ACTION_RECAST: &str = "to_recast";
/// The demo view's action that records a finding draft about the selected
/// host.
pub const DEMO_ACTION_FLAG: &str = "flag";

/// The native demo plugin, registering an HTTP handler, a passive check and a
/// context-menu contributor.
pub fn demo_plugin() -> Arc<dyn Plugin> {
    Arc::new(DemoPlugin {
        seen: Arc::new(HostsSeen::default()),
    })
}

/// A Rhai passive-check demo (a `Server`-header disclosure hint).
pub const RHAI_DEMO_SOURCE: &str = r#"
// Passive check: flag a response that advertises its server software.
fn inspect(msg) {
    let findings = [];
    let server = msg.headers["server"];
    if server != () {
        findings.push(#{
            title: "Server header discloses software",
            severity: "info",
            detail: "The response advertises its server software via the Server header.",
            side: "response",
        });
    }
    findings
}

// A transmutation operation (TX-T10): bytes in, bytes out, no text assumed.
fn operations() {
    [#{
        name: "swap-case",
        title: "Swap case (Rhai demo)",
        help: "Upper-case ASCII letters become lower case and back; other bytes stay",
        args: [],
    }]
}

fn run_operation(name, input, args) {
    let out = blob();
    for i in 0..input.len() {
        let b = input[i];
        if b >= 65 && b <= 90 {
            out.push(b + 32);
        } else if b >= 97 && b <= 122 {
            out.push(b - 32);
        } else {
            out.push(b);
        }
    }
    out
}
"#;

/// Loads the Rhai demo plugin under the default [`Budget`].
pub fn rhai_demo_plugin() -> Result<Arc<dyn Plugin>, PluginError> {
    load_rhai(
        PluginMeta {
            id: "hexe.demo.rhai".to_owned(),
            name: "Demo (Rhai)".to_owned(),
            version: "1.0".to_owned(),
            api_version: API_VERSION,
            description: "Sample Rhai passive check (Server-header disclosure) and a swap-case \
                          operation."
                .to_owned(),
        },
        RHAI_DEMO_SOURCE,
        Budget::default(),
    )
}

/// A Rhai HTTP-handler demo (annotate responses with no
/// `Content-Security-Policy`).
pub const RHAI_HTTP_SOURCE: &str = r#"
// HTTP handler: note responses that do not set a Content-Security-Policy.
fn on_response(req, resp) {
    if resp.headers["content-security-policy"] == () {
        #{ notes: ["response has no Content-Security-Policy header"] }
    } else {
        #{}
    }
}
"#;

/// Loads the Rhai HTTP-handler demo plugin under the default [`Budget`].
pub fn rhai_http_demo_plugin() -> Result<Arc<dyn Plugin>, PluginError> {
    load_rhai(
        PluginMeta {
            id: "hexe.demo.rhai_http".to_owned(),
            name: "Demo HTTP (Rhai)".to_owned(),
            version: "1.0".to_owned(),
            api_version: API_VERSION,
            description: "Sample Rhai HTTP handler (missing Content-Security-Policy).".to_owned(),
        },
        RHAI_HTTP_SOURCE,
        Budget::default(),
    )
}

/// A deliberately panicking native plugin, so the Extensions tab and the
/// tests can show that one bad hook is contained: its passive check panics,
/// which disables only this plugin (rule 6: the terminal-restore hook is
/// never tripped).
pub fn panicking_demo_plugin() -> Arc<dyn Plugin> {
    Arc::new(PanicPlugin)
}

#[derive(Debug)]
struct DemoPlugin {
    /// What the HTTP handler has seen; the view shows it.
    seen: Arc<HostsSeen>,
}

/// One host the demo plugin has seen.
#[derive(Debug, Clone, Default)]
struct HostSeen {
    /// The `Host` header's value (cut to [`MAX_HOST_BYTES`]).
    name: String,
    /// Requests seen to it.
    requests: u64,
    /// The last request to it, when it was small enough to keep.
    last: Option<Vec<u8>>,
    /// The user marked it (`Note this host`).
    noted: bool,
}

/// The hosts the demo plugin's HTTP handler has seen, in the order they
/// first appeared, with a request count each.
#[derive(Debug, Default)]
struct HostsSeen {
    hosts: Mutex<Vec<HostSeen>>,
    /// The row the user selected in the view.
    selected: Mutex<usize>,
    /// Requests to hosts beyond [`MAX_HOSTS`].
    other: AtomicU64,
    /// Bumped on every change: the model's `rev`.
    rev: AtomicU64,
    /// Tells hexe the view changed (set when the view registers).
    notifier: Mutex<Option<ViewNotifier>>,
}

impl HostsSeen {
    /// Counts one request (`raw`) to `host` and marks the view dirty.
    fn record(&self, host: &str, raw: &[u8]) {
        let last = (raw.len() <= MAX_KEPT_REQUEST).then(|| raw.to_vec());
        {
            let mut hosts = self.hosts.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(entry) = hosts.iter_mut().find(|h| h.name == host) {
                entry.requests = entry.requests.saturating_add(1);
                entry.last = last;
            } else if hosts.len() < MAX_HOSTS {
                hosts.push(HostSeen {
                    name: host.to_owned(),
                    requests: 1,
                    last,
                    noted: false,
                });
            } else {
                self.other.fetch_add(1, Ordering::Relaxed);
            }
        }
        self.rev.fetch_add(1, Ordering::Relaxed);
        let notifier = self
            .notifier
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let (Some(n), Ok(view)) = (notifier, ViewId::new(DEMO_VIEW_ID)) {
            n.invalidate(&view);
        }
    }

    /// The selected row, within `len` rows.
    fn selected(&self, len: usize) -> Option<usize> {
        let sel = *self.selected.lock().unwrap_or_else(PoisonError::into_inner);
        (len > 0).then(|| sel.min(len - 1))
    }

    /// What the view shows now.
    fn model(&self) -> ViewModel {
        let hosts = self
            .hosts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let other = self.other.load(Ordering::Relaxed);
        let requests: u64 = hosts.iter().map(|h| h.requests).sum::<u64>() + other;
        let selected = self.selected(hosts.len()).and_then(|i| hosts.get(i));
        let rows = hosts
            .iter()
            .map(|h| {
                let line = StyledLine::plain(h.name.clone())
                    .then(format!("  {}", h.requests), StyleRole::Muted);
                if h.noted {
                    line.then("  noted", StyleRole::Accent)
                } else {
                    line
                }
            })
            .collect();
        let what = (
            "what".to_owned(),
            StyledLine::role(
                "Every request the proxy records is counted under its Host header. \
                 Nothing is sent and nothing is stored: the list lives in memory \
                 until the plugin is unloaded.",
                StyleRole::Muted,
            ),
        );
        let pairs = match selected {
            Some(h) => {
                let target = guess_target(&h.name);
                vec![
                    (
                        "host".to_owned(),
                        StyledLine::role(h.name.clone(), StyleRole::Accent),
                    ),
                    (
                        "requests".to_owned(),
                        StyledLine::plain(h.requests.to_string()),
                    ),
                    (
                        "noted".to_owned(),
                        if h.noted {
                            StyledLine::role("yes", StyleRole::Ok)
                        } else {
                            StyledLine::plain("no")
                        },
                    ),
                    (
                        "last".to_owned(),
                        match &h.last {
                            Some(raw) => StyledLine::role(first_line(raw), StyleRole::Code),
                            None => StyledLine::role("not kept (too large)", StyleRole::Muted),
                        },
                    ),
                    (
                        "target".to_owned(),
                        match target {
                            Some(t) => StyledLine::plain(format!(
                                "{}://{}:{}",
                                if t.tls { "https" } else { "http" },
                                t.host,
                                t.port
                            ))
                            .then(" (guessed from the Host header)", StyleRole::Muted),
                            None => StyledLine::role("not a host name", StyleRole::Muted),
                        },
                    ),
                    what,
                ]
            }
            None => vec![
                ("view".to_owned(), StyledLine::plain("Hosts seen")),
                (
                    "plugin".to_owned(),
                    StyledLine::role(DEMO_ID, StyleRole::Code),
                ),
                ("hosts".to_owned(), StyledLine::plain("0")),
                (
                    "requests".to_owned(),
                    StyledLine::plain(requests.to_string()),
                ),
                what,
            ],
        };
        let mut detail = PaneModel::key_value(pairs);
        if let (Some(_), PaneModel::KeyValue { title, .. }) = (selected, &mut detail) {
            *title = Some("Host".to_owned());
        }
        let mut model = ViewModel::new(
            self.rev.load(Ordering::Relaxed),
            vec![PaneModel::list(rows), detail],
        );
        model.status = Some(
            StyledLine::plain(count(hosts.len(), "host"))
                .then(", ", StyleRole::Muted)
                .then(count_u64(requests, "request"), StyleRole::Plain),
        );
        // Short enough for a toast: `<label> unavailable · <reason>`.
        let none = "select a host";
        let sendable =
            selected.is_some_and(|h| h.last.is_some() && guess_target(&h.name).is_some());
        model.actions = vec![
            ActionDecl::new(
                DEMO_ACTION_NOTE,
                if selected.is_some_and(|h| h.noted) {
                    "Clear the note"
                } else {
                    "Note this host"
                },
            )
            .enabled_if(selected.is_some(), none),
            ActionDecl::new(DEMO_ACTION_RECAST, "Send to Recast")
                .enabled_if(selected.is_some(), none)
                .enabled_if(sendable || selected.is_none(), "no request kept"),
            ActionDecl::new(DEMO_ACTION_FLAG, "Record as a finding")
                .enabled_if(selected.is_some(), none),
        ];
        model
    }

    /// Flips the note on the selected host; its name and the new state.
    fn toggle_note(&self) -> Option<(String, bool)> {
        let mut hosts = self.hosts.lock().unwrap_or_else(PoisonError::into_inner);
        let at = self.selected(hosts.len())?;
        let host = hosts.get_mut(at)?;
        host.noted = !host.noted;
        self.rev.fetch_add(1, Ordering::Relaxed);
        Some((host.name.clone(), host.noted))
    }

    /// A copy of the selected host.
    fn selected_host(&self) -> Option<HostSeen> {
        let hosts = self.hosts.lock().unwrap_or_else(PoisonError::into_inner);
        let at = self.selected(hosts.len())?;
        hosts.get(at).cloned()
    }
}

/// The first line of a request, lossy, for the detail pane.
fn first_line(raw: &[u8]) -> String {
    let line = raw
        .split(|b| *b == b'\r' || *b == b'\n')
        .next()
        .unwrap_or(raw);
    String::from_utf8_lossy(line.get(..200).unwrap_or(line)).into_owned()
}

/// Where a request to `host` (a `Host` header's value) would go, as far as
/// the header says: its port when it names one (`https` for 443), else
/// `https` on 443. A guess: the handler does not see the connection.
/// `None` when the value is not a plain host name or address.
fn guess_target(host: &str) -> Option<RecastRequest> {
    let (name, port) = match host.strip_prefix('[') {
        // `[::1]:8080`
        Some(rest) => {
            let (addr, tail) = rest.split_once(']')?;
            (addr, tail.strip_prefix(':'))
        }
        None => match host.rsplit_once(':') {
            Some((name, port)) => (name, Some(port)),
            None => (host, None),
        },
    };
    let port = match port {
        Some(p) => p.parse::<u16>().ok().filter(|p| *p != 0)?,
        None => 443,
    };
    let target = RecastRequest {
        // Never sent from here: one byte so the shape can be checked.
        request: vec![b' '],
        host: name.to_owned(),
        port,
        tls: port == 443 || port == 8443,
    };
    target.is_valid().then_some(target)
}

/// The demo plugin's `Hosts seen` view.
struct HostsView {
    seen: Arc<HostsSeen>,
}

impl ViewProvider for HostsView {
    fn view_specs(&self) -> Vec<ViewSpec> {
        let Ok(id) = ViewId::new(DEMO_VIEW_ID) else {
            return Vec::new();
        };
        let mut spec = ViewSpec::new(
            id,
            "Hosts seen",
            vec![
                PaneDecl::new("Hosts", PaneKind::List),
                PaneDecl::new("About", PaneKind::KeyValue),
            ],
        )
        // Suggestions only, and only keys that are free in a list: a
        // suggestion that always loses (`g`, the list's own `Go to top`)
        // would greet every user with a `taken` row. `Flag the host`
        // has its button, the actions menu and the palette.
        .key("n", DEMO_ACTION_NOTE)
        .key("s", DEMO_ACTION_RECAST);
        spec.split = SplitDecl::cols(&[40, 60]);
        vec![spec]
    }

    fn view_model(&self, _view: &ViewId) -> ViewModel {
        self.seen.model()
    }

    fn on_view_event(&self, _view: &ViewId, event: ViewEvent) -> ViewResponse {
        let seen = &self.seen;
        match event {
            // Only the list has rows to select.
            ViewEvent::Select { pane: 0, row } => {
                *seen.selected.lock().unwrap_or_else(PoisonError::into_inner) = row;
                seen.rev.fetch_add(1, Ordering::Relaxed);
                ViewResponse::model(seen.model())
            }
            ViewEvent::Activate { pane: 0, row } => {
                *seen.selected.lock().unwrap_or_else(PoisonError::into_inner) = row;
                self.note()
            }
            ViewEvent::Invoke { action } => match action.as_str() {
                DEMO_ACTION_NOTE => self.note(),
                DEMO_ACTION_RECAST => {
                    let request = seen.selected_host().and_then(|h| {
                        let mut target = guess_target(&h.name)?;
                        target.request = h.last?;
                        Some(target)
                    });
                    match request {
                        Some(r) => ViewResponse::default().effect(ViewEffect::SendToRecast(r)),
                        None => ViewResponse::default(),
                    }
                }
                DEMO_ACTION_FLAG => match seen.selected_host() {
                    Some(h) => {
                        ViewResponse::default().effect(ViewEffect::EmitFinding(PluginFinding {
                            title: format!("Host seen: {}", h.name),
                            severity: Severity::Info,
                            detail: format!(
                                "Recorded from the demo plugin's Hosts seen view. {} to this \
                                 host went through the proxy.",
                                count_u64(h.requests, "request")
                            ),
                            side: FindingSide::Request,
                            span: None,
                        }))
                    }
                    None => ViewResponse::default(),
                },
                _ => ViewResponse::default(),
            },
            _ => ViewResponse::default(),
        }
    }
}

impl HostsView {
    /// Flips the note on the selected host and says so.
    fn note(&self) -> ViewResponse {
        match self.seen.toggle_note() {
            Some((host, noted)) => {
                ViewResponse::model(self.seen.model()).effect(ViewEffect::Notify(if noted {
                    format!("noted {host}")
                } else {
                    format!("note cleared on {host}")
                }))
            }
            None => ViewResponse::default(),
        }
    }
}

/// `1 host` / `2 hosts`.
fn count(n: usize, noun: &str) -> String {
    count_u64(u64::try_from(n).unwrap_or(u64::MAX), noun)
}

/// `1 request` / `2 requests`.
fn count_u64(n: u64, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

impl Plugin for DemoPlugin {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: DEMO_ID.to_owned(),
            name: "Demo".to_owned(),
            version: "1.0".to_owned(),
            api_version: API_VERSION,
            description: "Sample plugin: cookie-flag hint, header hygiene, base64 menu, ROT-n \
                          operation."
                .to_owned(),
        }
    }

    fn register(&self, registrar: &Registrar<'_>) -> Result<(), PluginError> {
        registrar.http_handler(Arc::new(CookieFlagHandler {
            meta: surface_meta("http", "Cookie flag hint"),
            seen: Arc::clone(&self.seen),
        }))?;
        registrar.passive_check(Arc::new(HeaderHygieneCheck {
            meta: surface_meta("passive", "Header hygiene"),
        }))?;
        registrar.context_menu(Arc::new(Base64MenuItem {
            meta: surface_meta("menu", "Copy as base64"),
        }))?;
        let notifier = registrar.view(Arc::new(HostsView {
            seen: Arc::clone(&self.seen),
        }))?;
        *self
            .seen
            .notifier
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(notifier);
        registrar.operation(Arc::new(RotN))?;
        Ok(())
    }
}

/// The id the demo's ROT-n operation is listed under.
pub const DEMO_ROT_N_ID: &str = "plugin.hexe.demo.rot-n";

/// The demo's transmutation operation (TX-T10): ROT-n over ASCII letters,
/// every other byte as it is. Harmless and its own inverse at n = 13.
struct RotN;

/// The arguments of [`RotN`].
const ROT_N_ARGS: &[crate::ops::ArgSpec<'static>] = &[crate::ops::ArgSpec {
    key: "n",
    label: "Shift",
    help: "How many letters each letter moves (13 is its own inverse)",
    secret: false,
    required: false,
    random_len: None,
    kind: crate::ops::ArgKind::Int {
        min: 1,
        max: 25,
        default: 13,
    },
}];

impl crate::ops::OpDef for RotN {
    fn meta(&self) -> crate::ops::OpMeta<'_> {
        crate::ops::OpMeta {
            id: "rot-n",
            title: "ROT-n (demo)",
            group: crate::ops::OpGroup::Plugins,
            help: "Shift ASCII letters by n places; other bytes stay",
            description: "A sample plugin operation from the native demo plugin. Each \
                          ASCII letter moves n places along the alphabet, keeping its \
                          case; every other byte, valid UTF-8 or not, is copied.",
            names: &[],
            keywords: &["rot13", "caesar"],
            args: ROT_N_ARGS,
            flow: false,
            plugin: true,
            checks: &[],
        }
    }

    fn build(
        &self,
        args: &crate::ops::Args,
    ) -> Result<Box<dyn crate::ops::Operation>, crate::ops::ArgsError> {
        // Validated against `ROT_N_ARGS` (1..=25) before this is called.
        let n = u8::try_from(args.int("n").rem_euclid(26)).unwrap_or(13);
        Ok(Box::new(RotNOp { n }))
    }
}

#[derive(Debug)]
struct RotNOp {
    n: u8,
}

impl crate::ops::Operation for RotNOp {
    fn id(&self) -> &str {
        "rot-n"
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, crate::ops::OpError> {
        if input.len() > limit {
            return Err(crate::ops::OpError::OutputTooLarge { limit });
        }
        let shift = |b: u8, base: u8| (b - base + self.n) % 26 + base;
        Ok(input
            .iter()
            .map(|&b| match b {
                b'a'..=b'z' => shift(b, b'a'),
                b'A'..=b'Z' => shift(b, b'A'),
                other => other,
            })
            .collect())
    }
}

fn surface_meta(suffix: &str, name: &str) -> SurfaceMeta {
    SurfaceMeta {
        id: format!("{DEMO_ID}.{suffix}"),
        name: name.to_owned(),
        api_version: ApiVersion::new(API_VERSION.major, 0),
    }
}

/// Annotates `Set-Cookie` headers that are missing the `Secure` attribute,
/// and counts each request's host for the `Hosts seen` view.
struct CookieFlagHandler {
    meta: SurfaceMeta,
    seen: Arc<HostsSeen>,
}

impl HttpHandler for CookieFlagHandler {
    fn meta(&self) -> &SurfaceMeta {
        &self.meta
    }

    fn on_request(&self, request: &HttpMessage, _cx: &PluginContext) -> HttpOutcome {
        // The host is traffic: kept short, shown escaped by the front end.
        if let Some(header) = request.headers_named("host").next() {
            let value = request.span_bytes(header.value);
            let cut = value.get(..MAX_HOST_BYTES).unwrap_or(value);
            let host = String::from_utf8_lossy(cut);
            let host = host.trim();
            if !host.is_empty() {
                self.seen.record(host, request.as_bytes());
            }
        }
        HttpOutcome::default()
    }

    fn on_response(
        &self,
        _request: &HttpMessage,
        response: &HttpMessage,
        _cx: &PluginContext,
    ) -> HttpOutcome {
        let mut annotations = Vec::new();
        for header in response.headers_named("set-cookie") {
            let value = response.span_bytes(header.value);
            if !contains_ascii_ci(value, b"secure") {
                annotations.push(Annotation {
                    span: header.value,
                    label: "Set-Cookie without Secure".to_owned(),
                    level: NoteLevel::Warn,
                });
            }
        }
        HttpOutcome {
            annotations,
            notes: Vec::new(),
        }
    }
}

/// Flags a response missing `X-Content-Type-Options: nosniff`.
struct HeaderHygieneCheck {
    meta: SurfaceMeta,
}

impl PassiveCheck for HeaderHygieneCheck {
    fn meta(&self) -> &SurfaceMeta {
        &self.meta
    }

    fn inspect(&self, exchange: &ObservedExchange<'_>, _cx: &PluginContext) -> Vec<PluginFinding> {
        let Some(response) = exchange.response else {
            return Vec::new();
        };
        let has_nosniff = response
            .headers_named("x-content-type-options")
            .any(|h| contains_ascii_ci(response.span_bytes(h.value), b"nosniff"));
        if has_nosniff {
            Vec::new()
        } else {
            vec![PluginFinding {
                title: "Missing X-Content-Type-Options".to_owned(),
                severity: Severity::Info,
                detail: "The response does not set `X-Content-Type-Options: nosniff`.".to_owned(),
                side: FindingSide::Response,
                span: None,
            }]
        }
    }
}

/// Offers "Copy selection as base64" when there is a selection.
struct Base64MenuItem {
    meta: SurfaceMeta,
}

const BASE64_ITEM_ID: &str = "copy_base64";

impl ContextMenuContributor for Base64MenuItem {
    fn meta(&self) -> &SurfaceMeta {
        &self.meta
    }

    fn items(&self, cx: &MenuContext) -> Vec<MenuItem> {
        if cx.selection.is_some() {
            vec![MenuItem {
                id: BASE64_ITEM_ID.to_owned(),
                label: "Copy selection as base64".to_owned(),
            }]
        } else {
            Vec::new()
        }
    }

    fn invoke(&self, item_id: &str, cx: &MenuContext) -> Vec<PluginEffect> {
        if item_id != BASE64_ITEM_ID {
            return Vec::new();
        }
        let Some(selection) = &cx.selection else {
            return Vec::new();
        };
        let encoded = base64::engine::general_purpose::STANDARD.encode(&selection.bytes);
        vec![PluginEffect::CopyToClipboard(encoded.into_bytes())]
    }
}

/// A native plugin whose passive check always panics (fault-containment
/// sample). Loading it is harmless; it only misbehaves when an exchange is
/// dispatched, which disables this plugin alone.
#[derive(Debug)]
struct PanicPlugin;

impl Plugin for PanicPlugin {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: "hexe.demo.panic".to_owned(),
            name: "Demo panic".to_owned(),
            version: "1.0".to_owned(),
            api_version: API_VERSION,
            description: "Sample: a passive check that panics (fault containment).".to_owned(),
        }
    }

    fn register(&self, registrar: &Registrar<'_>) -> Result<(), PluginError> {
        registrar.passive_check(Arc::new(PanicCheck {
            meta: surface_meta("panic", "Always panics"),
        }))
    }
}

struct PanicCheck {
    meta: SurfaceMeta,
}

impl PassiveCheck for PanicCheck {
    fn meta(&self) -> &SurfaceMeta {
        &self.meta
    }

    fn inspect(&self, _exchange: &ObservedExchange<'_>, _cx: &PluginContext) -> Vec<PluginFinding> {
        panic!("demo panic check");
    }
}

/// Case-insensitive substring search over bytes (ASCII only).
fn contains_ascii_ci(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack
        .windows(needle.len())
        .any(|w| w.eq_ignore_ascii_case(needle))
}
