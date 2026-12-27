//! The managed listener's rule (note §8): what the managed browser may
//! reach, decided per request in code, never by a prompt.
//!
//! | # | Case | Result |
//! |---|---|---|
//! | 1 | host `hexe` | HEXE's own pages: landing, `/cert`, `/search` ("no search engine here") |
//! | 2 | one of **HEXE's own listeners** (main proxy, MCP, this listener) | refused `own-port`, whatever the scope says |
//! | 3 | a **link-local or cloud-metadata** address (`169.254.0.0/16`, `fe80::/10`, …) | refused `link-local`, whatever the scope says |
//! | 4 | on the **self-traffic list** | refused, counted `self-traffic`, never dialled, **whatever the scope says** |
//! | 5 | in project scope | intercepted and recorded as on the main listener |
//! | 6 | matched by an **exclude rule** | refused `excluded`, with or without an include rule, **whatever `block_out_of_scope` says** (playtest B2 / QA-2904) |
//! | 7 | out of scope, `block_out_of_scope` on, and the scope has an include rule | refused `out-of-scope`, counted, host listed |
//! | 8 | otherwise (incl. **no scope**: no enabled include rule) | forwarded and intercepted (never tunnelled), recorded, not held |
//!
//! **No scope is not a reason to refuse** (user decision 2026-11-20, which
//! reverses the QA-1770 "private-address while the scope is empty" case):
//! with no enabled include rule everything the browser asks for is proxied
//! and recorded, public hosts and this machine / the local network alike,
//! exactly as on the operator's own proxy. Only the Apprentice's Tier-2
//! cage reads an empty scope as "nothing" ([`crate::apprentice::cage`]).
//!
//! The self-traffic list (case 4) is a **host list**, checked before the
//! scope (2026-11-20, zero telemetry): a request the browser makes on its
//! own (sign-in `ListAccounts`, the component updater) cannot be told from
//! one the user makes to the same host — no header or initiator separates
//! them reliably — so a listed host is refused even when it is in scope and
//! the block page says so (send it from Recast to test it). Before this
//! date scope won over the list, which let an include rule (or `*`) open a
//! telemetry path.
//!
//! Cases 2 and 3 are judged on the name (an IP literal, `localhost`, a
//! metadata name) when the request arrives **and again on every resolved
//! address at connect time** ([`ManagedHooks::addr_guard`], the client's
//! [`ConnectPolicy::Guarded`](crate::net::ConnectPolicy::Guarded)): a public
//! name that resolves to HEXE's own listener or a link-local / metadata
//! address (DNS rebinding) is refused the same way, before a socket is
//! opened, and the connected peer is checked once more.
//!
//! A refusal is answered by HEXE (inside TLS for HTTPS: the CONNECT is
//! intercepted with a leaf from the project CA, so the user sees why) and
//! no upstream socket is opened. A navigation gets a fixed block page, a
//! sub-resource a plain-text `403`; the host is the only thing reflected,
//! HTML-escaped. Every refusal is an exchange like any other, so it is
//! recorded in history with the listener's port, and counted in
//! [`BrowserStats`]. A connect-time refusal is HEXE's `403` error page
//! (`X-Hexe-Error: refused`) naming the address and why.

use std::collections::BTreeMap;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use crate::http::HttpMessage;
use crate::net::local::reaches_listener;
use crate::net::{AddrGuard, Target};
pub use crate::page::escape_html;
use crate::page::{self, Line, Page, PageStyle, SharedPageStyle, Tone};
use crate::proxy::{
    BoxFuture, ConnectContext, ConnectDecision, ExchangeContext, ProxyHooks, RequestDecision,
    ResponseDecision, UpgradeDecision, WsContext, WsDecision, WsIntercepted,
};
use crate::scope::{Scope, ScopeStatus, SharedScope, UrlParts};
use crate::websocket::WsDirection;

/// The self-traffic list (suffix rules, optionally path-scoped), shipped as
/// data.
pub const SELF_TRAFFIC: &str = include_str!("self_traffic.txt");

/// Most refused hosts remembered for the Jobs item (the counters keep
/// counting past it).
pub const MAX_REFUSED_HOSTS: usize = 256;

/// Why a request was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Refusal {
    /// The browser's own background traffic.
    SelfTraffic,
    /// Outside the project's scope (`block_out_of_scope`).
    OutOfScope,
    /// Matched by one of the scope's exclude rules: refused whatever
    /// `block_out_of_scope` says (QA-2904).
    Excluded,
    /// One of HEXE's own listeners (main proxy, MCP, this one).
    OwnPort,
    /// A link-local or cloud-metadata address.
    LinkLocal,
}

impl Refusal {
    /// Short tag (`X-Hexe-Refused`, logs).
    pub fn as_str(self) -> &'static str {
        match self {
            Refusal::SelfTraffic => "self-traffic",
            Refusal::OutOfScope => "out-of-scope",
            Refusal::Excluded => "excluded",
            Refusal::OwnPort => "own-port",
            Refusal::LinkLocal => "link-local",
        }
    }

    /// The reason as the refused-hosts list shows it.
    pub fn label(self) -> &'static str {
        match self {
            Refusal::SelfTraffic => "self-traffic",
            Refusal::OutOfScope => "out of scope",
            Refusal::Excluded => "excluded by scope",
            Refusal::OwnPort => "HEXE's own port",
            Refusal::LinkLocal => "link-local",
        }
    }

    /// True if adding the host to the project scope lets it through (out
    /// of scope); never for self-traffic, HEXE's own ports or link-local
    /// addresses, nor for an excluded host (its exclude rule has to go).
    pub fn scope_allows(self) -> bool {
        matches!(self, Refusal::OutOfScope)
    }
}

// ---------------------------------------------------------------------------
// Addresses
// ---------------------------------------------------------------------------

/// What an address is (case 3 refuses [`AddrClass::LinkLocal`]; the other
/// classes are not refused by the browser's rule, Recast's redirect guard
/// reads them too).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddrClass {
    /// A public address.
    Public,
    /// This machine or a private network: loopback, unspecified, RFC 1918,
    /// shared address space, unique-local and site-local IPv6.
    Private,
    /// Link-local or a cloud-metadata address (refused always).
    LinkLocal,
}

/// Cloud instance-metadata addresses outside `169.254.0.0/16` (which is
/// link-local already): Alibaba `100.100.100.200`, Oracle `192.0.0.192`,
/// AWS IPv6 `fd00:ec2::254`.
const METADATA_V4: [Ipv4Addr; 2] = [
    Ipv4Addr::new(100, 100, 100, 200),
    Ipv4Addr::new(192, 0, 0, 192),
];
const METADATA_V6: [Ipv6Addr; 1] = [Ipv6Addr::new(0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x254)];

/// Metadata service names (they resolve to a link-local address anyway;
/// refused by name so no lookup is made).
const METADATA_NAMES: [&str; 3] = ["metadata.google.internal", "metadata.goog", "metadata"];

fn classify_v4(v4: Ipv4Addr) -> AddrClass {
    let o = v4.octets();
    if v4.is_link_local() || METADATA_V4.contains(&v4) {
        AddrClass::LinkLocal
    } else if v4.is_loopback()
        || v4.is_private()
        || v4.is_unspecified()
        || v4.is_broadcast()
        || o[0] == 0
        // 100.64.0.0/10 shared address space (carrier NAT).
        || (o[0] == 100 && (o[1] & 0xc0) == 64)
        // 198.18.0.0/15 benchmarking.
        || (o[0] == 198 && (o[1] & 0xfe) == 18)
    {
        AddrClass::Private
    } else {
        AddrClass::Public
    }
}

/// Classifies `ip` (an IPv4-mapped or NAT64 address by its IPv4 part).
pub fn classify_ip(ip: IpAddr) -> AddrClass {
    match ip.to_canonical() {
        IpAddr::V4(v4) => classify_v4(v4),
        IpAddr::V6(v6) => {
            let s = v6.segments();
            if METADATA_V6.contains(&v6) || (s[0] & 0xffc0) == 0xfe80 {
                AddrClass::LinkLocal
            } else if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
                // NAT64 well-known prefix: judged by the embedded IPv4.
                let o = v6.octets();
                classify_v4(Ipv4Addr::new(o[12], o[13], o[14], o[15]))
            } else if v6.is_loopback()
                || v6.is_unspecified()
                || (s[0] & 0xfe00) == 0xfc00
                || (s[0] & 0xffc0) == 0xfec0
            {
                AddrClass::Private
            } else {
                AddrClass::Public
            }
        }
    }
}

/// The IP literal in `host` (`[::1]` or `::1` or `10.0.0.1`), if it is one.
fn literal_ip(host: &str) -> Option<IpAddr> {
    let bare = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    bare.parse().ok()
}

/// True for `localhost` and every name under it (RFC 6761: always loopback).
pub(crate) fn is_localhost_name(host: &str) -> bool {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    h == "localhost" || h.ends_with(".localhost")
}

/// What the name alone says: an IP literal by its address, `localhost`
/// as loopback, a metadata name as link-local; `None` for any other name
/// (judged on its resolved addresses at connect time).
pub fn classify_host(host: &str) -> Option<AddrClass> {
    if let Some(ip) = literal_ip(host) {
        return Some(classify_ip(ip));
    }
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    if METADATA_NAMES.contains(&h.as_str()) {
        Some(AddrClass::LinkLocal)
    } else if is_localhost_name(&h) {
        Some(AddrClass::Private)
    } else {
        None
    }
}

/// HEXE's own listening addresses (main proxy, MCP server, the managed
/// listener itself), shared with the engine so a listener started later is
/// covered. A wildcard bind matches every address of this machine
/// ([`reaches_listener`]).
#[derive(Debug, Clone, Default)]
pub struct OwnListeners(Arc<RwLock<Vec<SocketAddr>>>);

impl OwnListeners {
    /// Replaces the list (the managed listener keeps its own address).
    pub fn set(&self, addrs: Vec<SocketAddr>) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = addrs;
    }

    /// Adds one address.
    pub fn add(&self, addr: SocketAddr) {
        let mut v = self.0.write().unwrap_or_else(PoisonError::into_inner);
        if !v.contains(&addr) {
            v.push(addr);
        }
    }

    /// Takes one address out: nothing of HEXE listens there any more.
    pub fn remove(&self, addr: SocketAddr) {
        self.0
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|a| *a != addr);
    }

    /// The addresses now.
    pub fn get(&self) -> Vec<SocketAddr> {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// True if dialling `addr` reaches one of them.
    pub fn reached_by(&self, addr: SocketAddr) -> bool {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|own| reaches_listener(*own, addr))
    }

    /// True if a request to `host:port` reaches one of them by its name
    /// alone (an IP literal, or `localhost` on its loopback addresses).
    fn reached_by_host(&self, host: &str, port: u16) -> bool {
        if let Some(ip) = literal_ip(host) {
            return self.reached_by(SocketAddr::new(ip, port));
        }
        is_localhost_name(host)
            && [
                IpAddr::V4(Ipv4Addr::LOCALHOST),
                IpAddr::V6(Ipv6Addr::LOCALHOST),
            ]
            .into_iter()
            .any(|ip| self.reached_by(SocketAddr::new(ip, port)))
    }
}

/// The connect-time rule for one resolved address of `host` (cases 2 and
/// 3 again, on the address; the scope plays no part): `None` = may be
/// dialled.
pub fn judge_address(own: &OwnListeners, addr: SocketAddr) -> Option<Refusal> {
    if own.reached_by(addr) {
        return Some(Refusal::OwnPort);
    }
    match classify_ip(addr.ip()) {
        AddrClass::LinkLocal => Some(Refusal::LinkLocal),
        AddrClass::Private | AddrClass::Public => None,
    }
}

/// What the rule says about one request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Forward it (through the operator's hooks: intercept, rules).
    Allow,
    /// Answer it here; nothing goes upstream.
    Refuse(Refusal),
}

/// The entries of [`SELF_TRAFFIC`]: `(host suffix, path prefix)`; an entry
/// without a `/` covers every path.
fn self_traffic_entries() -> impl Iterator<Item = (&'static str, Option<&'static str>)> {
    SELF_TRAFFIC
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| match l.find('/') {
            Some(i) => (&l[..i], Some(&l[i..])),
            None => (l, None),
        })
}

fn host_matches(host: &str, entry: &str) -> bool {
    host == entry
        || host
            .strip_suffix(entry)
            .is_some_and(|rest| rest.ends_with('.'))
}

/// True if `host` is on the self-traffic list as a whole host (exact or a
/// name under an entry; case-insensitive, a trailing dot ignored).
/// Path-scoped entries (search suggestions on a search engine's own host)
/// need the path: [`is_self_traffic_request`].
pub fn is_self_traffic(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    self_traffic_entries().any(|(entry, path)| path.is_none() && host_matches(&host, entry))
}

/// True if a request for `path` on `host` is browser self-traffic: a
/// whole-host entry, or a path-scoped one whose prefix `path` starts with
/// (the suggestion endpoint of a search engine whose pages stay reachable).
pub fn is_self_traffic_request(host: &str, path: &[u8]) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    self_traffic_entries().any(|(entry, prefix)| {
        host_matches(&host, entry)
            && prefix.is_none_or(|p| {
                path.len() >= p.len() && path[..p.len()].eq_ignore_ascii_case(p.as_bytes())
            })
    })
}

/// The rule table (module docs) for a request to `target`. Case 1 (host
/// `hexe`) is answered by the proxy before any hook runs.
pub fn decide(
    scope: &Scope,
    block_out_of_scope: bool,
    own: &OwnListeners,
    target: &Target,
    request: &HttpMessage,
) -> Verdict {
    decide_path(
        scope,
        block_out_of_scope,
        own,
        target,
        request.path().unwrap_or(b"/"),
    )
}

/// [`decide`] for a request to `target` with request-line path `path`
/// (the rule never reads more of a request): Hexglass's `scope.check`
/// answers what this browser would do with a URL without a request.
pub fn decide_path(
    scope: &Scope,
    block_out_of_scope: bool,
    own: &OwnListeners,
    target: &Target,
    path: &[u8],
) -> Verdict {
    if own.reached_by_host(&target.host, target.port) {
        return Verdict::Refuse(Refusal::OwnPort);
    }
    let class = classify_host(&target.host);
    if class == Some(AddrClass::LinkLocal) {
        return Verdict::Refuse(Refusal::LinkLocal);
    }
    // Case 4 before the scope: the browser's own background traffic is
    // never forwarded, in scope or not (see the module docs).
    if is_self_traffic_request(&target.host, path) {
        return Verdict::Refuse(Refusal::SelfTraffic);
    }
    if scope.target_in_scope(target, path) {
        return Verdict::Allow;
    }
    let text = String::from_utf8_lossy(path);
    let url = UrlParts::new(target.scheme, &target.host, target.port, &text);
    // Case 6 (QA-2904): an exclude rule binds this browser whatever the
    // out-of-scope switch says, with or without an include rule.
    if scope.url_status(&url) == ScopeStatus::Excluded {
        return Verdict::Refuse(Refusal::Excluded);
    }
    // No scope is not a refusal (2026-11-20): with no include rule every
    // site, this machine and the local network included, is allowed.
    if block_out_of_scope && !scope.in_scope_or_everything(&url) {
        return Verdict::Refuse(Refusal::OutOfScope);
    }
    Verdict::Allow
}

/// A complete `HTTP/1.1` response with a fixed body.
fn response(status: &str, ctype: &str, extra: &str, body: &str) -> HttpMessage {
    page::respond(status, ctype, extra, body)
}

/// The answer to a refused request: the block page for a navigation
/// ([`page::wants_html`]), a plain `403` for a sub-resource. Only `host` is
/// reflected, escaped when the page is drawn.
pub fn refusal_page(host: &str, why: Refusal, navigation: bool, style: &PageStyle) -> HttpMessage {
    let header = format!("X-Hexe-Refused: {}\r\n", why.as_str());
    if !navigation {
        let body = match why {
            Refusal::SelfTraffic => "Refused by HEXE: browser background traffic\n",
            Refusal::OutOfScope => "Refused by HEXE: outside this project's scope\n",
            Refusal::Excluded => "Refused by HEXE: excluded by this project's scope\n",
            Refusal::OwnPort => "Refused by HEXE: one of HEXE's own listeners\n",
            Refusal::LinkLocal => "Refused by HEXE: link-local or cloud-metadata address\n",
        };
        return response("403 Forbidden", page::PLAIN_TYPE, &header, body);
    }
    refusal_document(host, why).response("403 Forbidden", &header, true, style)
}

/// The switch that turns the out-of-scope refusal off, as Settings shows
/// it.
pub const REFUSE_SETTING: &str = "Settings › Browser › Refuse out of scope";

/// Where the project's scope rules are edited.
const SCOPE_VIEW: &str = "Map › Scope";

/// The palette entry that lists the refused hosts with Add to scope.
const REFUSED_LIST: &str = "Show hosts HEXE's browser refused…";

/// The block page for `host`, refused for `why` (playtest D2): the cause
/// in one sentence, then what the user can do. Out of scope has two ways
/// out, both named: put the host in scope, or turn the refusal off for
/// this browser. The refusals that are not about scope say that neither
/// lifts them.
fn refusal_document(host: &str, why: Refusal) -> Page {
    let page = Page::new(Tone::Refused, "Refused by HEXE");
    let recast = "To test that host, send a request to it from Recast in HEXE.";
    let always = Line::new()
        .text("This refusal always holds: adding the host to the scope or turning off ")
        .code(REFUSE_SETTING)
        .text(
            " does not lift it. HEXE's browser never reaches HEXE's own ports, link-local or \
             cloud-metadata addresses, or the browser's own background services.",
        );
    match why {
        Refusal::OutOfScope => page
            .lead(
                Line::new()
                    .strong(host)
                    .text(" is outside this project's scope."),
            )
            .action(
                Line::new()
                    .text("Add it to the scope: in HEXE, run ")
                    .code(REFUSED_LIST)
                    .text(
                        " from the command palette (or click the refused count on the \
                         browser's strip in Jobs) and choose Add to scope on this host. Then \
                         reload this page.",
                    ),
            )
            .action(
                Line::new()
                    .text("Or stop refusing sites outside the scope in this browser: turn off ")
                    .code(REFUSE_SETTING)
                    .text(
                        " in HEXE. It applies at once, without a restart; then reload this page.",
                    ),
            ),
        Refusal::Excluded => page
            .lead(
                Line::new()
                    .strong(host)
                    .text(" is excluded by this project's scope: an exclude rule matches it."),
            )
            .action(
                Line::new()
                    .text("To visit it with this browser, remove or turn off that exclude rule in HEXE: ")
                    .code(SCOPE_VIEW)
                    .text(", the Exclude list. Then reload this page."),
            )
            .note(
                Line::new()
                    .text("This refusal does not depend on ")
                    .code(REFUSE_SETTING)
                    .text(": an excluded host is refused with that setting on or off."),
            ),
        Refusal::SelfTraffic => page
            .lead(Line::new().strong(host).text(
                " is one of the browser's own background services, so HEXE refuses it here \
                 whatever the scope says.",
            ))
            .action(recast)
            .note(always),
        Refusal::OwnPort => page
            .lead(Line::new().strong(host).text(
                " is one of HEXE's own listeners (its proxy, its MCP server or this browser's \
                 listener), so HEXE refuses it here whatever the scope says.",
            ))
            .action(
                Line::new()
                    .text("HEXE's own page for this browser is ")
                    .code("http://hexe/")
                    .text("."),
            )
            .note(always),
        Refusal::LinkLocal => page
            .lead(Line::new().strong(host).text(
                " is a link-local or cloud-metadata address, so HEXE refuses it here whatever \
                 the scope says.",
            ))
            .action(recast)
            .note(always),
    }
}

/// `http://hexe/search?…`: where every typed word lands (the seeded default
/// search engine). Nothing typed is reflected or sent anywhere.
pub fn search_page(style: &PageStyle) -> HttpMessage {
    Page::new(Tone::Info, "No search engine here")
        .lead(
            "This browser has no search engine: what you type in the address bar is never sent \
             anywhere.",
        )
        .action(
            Line::new()
                .text("Type a full address starting with ")
                .code("http://")
                .text(" or ")
                .code("https://")
                .text("."),
        )
        .response("200 OK", "", true, style)
}

/// What the landing page names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LandingInfo {
    /// The project's name.
    pub project: String,
    /// The project CA's common name.
    pub ca_name: String,
    /// The project CA certificate (public), served at `/cert`.
    pub ca_pem: String,
}

/// What the browser does while the project has no scope (no enabled
/// include rule): the landing page and the launch warning say this.
/// `excludes` = exclude rules are set (they are refused whatever
/// `block_out_of_scope` says, QA-2904).
pub fn no_scope_line(excludes: bool) -> String {
    let what = if excludes {
        "No scope · everything this browser asks for except excluded hosts is proxied and \
         recorded"
    } else {
        "No scope · everything this browser asks for is proxied and recorded"
    };
    format!(
        "{what}, this machine and the local network too · add a scope rule to narrow it · \
         browser self-traffic, HEXE's own ports and link-local or metadata addresses are refused"
    )
}

/// `http://hexe/`: the landing page.
fn landing_page(info: &LandingInfo, scope: &Scope, block: bool, style: &PageStyle) -> HttpMessage {
    let mode = if scope.is_empty() {
        no_scope_line(scope.exclude.iter().any(|r| r.enabled))
    } else if block {
        "Sites outside the project scope are refused · browser self-traffic is refused".to_owned()
    } else {
        "Sites outside the project scope are allowed (not held); turn on Settings › Browser › \
         Refuse out of scope to refuse them · hosts an exclude rule names and browser \
         self-traffic are refused"
            .to_owned()
    };
    Page::new(Tone::Info, "HEXE's browser")
        .lead(
            Line::new()
                .text("This browser is opened by HEXE for project ")
                .strong(info.project.as_str())
                .text(". Everything it loads goes through HEXE."),
        )
        .lead(mode)
        .lead(
            Line::new()
                .text("It trusts the project's own certificate authority (")
                .strong(info.ca_name.as_str())
                .text(
                    ") in this profile only; nothing was added to the system or your own \
                     browser.",
                ),
        )
        .response("200 OK", "", true, style)
}

/// Counters and the refused hosts of one managed browser run.
#[derive(Debug, Default)]
pub struct BrowserStats {
    requests: AtomicU64,
    refused: AtomicU64,
    self_traffic: AtomicU64,
    hosts: Mutex<BTreeMap<String, (Refusal, u64)>>,
}

/// A copy of [`BrowserStats`] for the UI.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatsSnapshot {
    /// Requests seen (allowed and refused).
    pub requests: u64,
    /// Requests refused.
    pub refused: u64,
    /// Of those, browser self-traffic.
    pub self_traffic: u64,
    /// Refused hosts with why and how often (at most [`MAX_REFUSED_HOSTS`]).
    pub hosts: Vec<(String, Refusal, u64)>,
}

impl BrowserStats {
    fn saw_request(&self) {
        self.requests.fetch_add(1, Ordering::Relaxed);
    }

    fn refused(&self, host: &str, why: Refusal) {
        self.refused.fetch_add(1, Ordering::Relaxed);
        if why == Refusal::SelfTraffic {
            self.self_traffic.fetch_add(1, Ordering::Relaxed);
        }
        let mut hosts = self.hosts.lock().unwrap_or_else(PoisonError::into_inner);
        let key = host.to_ascii_lowercase();
        if let Some(e) = hosts.get_mut(&key) {
            e.1 = e.1.saturating_add(1);
        } else if hosts.len() < MAX_REFUSED_HOSTS {
            hosts.insert(key, (why, 1));
        }
    }

    /// A refusal by the connect-time guard (the request was counted when it
    /// arrived).
    fn refused_at_connect(&self, host: &str, why: Refusal) {
        self.refused(host, why);
    }

    /// The current numbers.
    pub fn snapshot(&self) -> StatsSnapshot {
        let hosts = self.hosts.lock().unwrap_or_else(PoisonError::into_inner);
        StatsSnapshot {
            requests: self.requests.load(Ordering::Relaxed),
            refused: self.refused.load(Ordering::Relaxed),
            self_traffic: self.self_traffic.load(Ordering::Relaxed),
            hosts: hosts
                .iter()
                .map(|(h, (w, n))| (h.clone(), *w, *n))
                .collect(),
        }
    }
}

/// The managed listener's hooks: the rule table in front of the operator's
/// hooks (wrapped in [`ScopeHooks::managed_browser`](crate::scope::ScopeHooks::managed_browser),
/// so nothing is ever tunnelled).
pub struct ManagedHooks {
    inner: Arc<dyn ProxyHooks>,
    scope: SharedScope,
    block: AtomicBool,
    stats: Arc<BrowserStats>,
    landing: LandingInfo,
    own: OwnListeners,
    pages: SharedPageStyle,
}

impl fmt::Debug for ManagedHooks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ManagedHooks")
            .field("block", &self.block.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl ManagedHooks {
    /// The rule over `inner` (normally `ScopeHooks::managed_browser(…)`).
    pub fn new(
        inner: Arc<dyn ProxyHooks>,
        scope: SharedScope,
        block_out_of_scope: bool,
        landing: LandingInfo,
        own: OwnListeners,
    ) -> Self {
        Self {
            inner,
            scope,
            block: AtomicBool::new(block_out_of_scope),
            stats: Arc::default(),
            landing,
            own,
            pages: SharedPageStyle::default(),
        }
    }

    /// Draws this listener's pages in the colours of `pages` (the handle
    /// the front end keeps equal to its theme) instead of the built-in look.
    #[must_use]
    pub fn with_pages(mut self, pages: SharedPageStyle) -> Self {
        self.pages = pages;
        self
    }

    /// The counters (shared with the UI's snapshots).
    pub fn stats(&self) -> Arc<BrowserStats> {
        Arc::clone(&self.stats)
    }

    /// The connect-time half of the rule ([`judge_address`]) for the
    /// listener's upstream client: every resolved address is checked before
    /// it is dialled; a refusal is counted like a request-time one.
    pub fn addr_guard(&self) -> AddrGuard {
        let own = self.own.clone();
        let stats = Arc::clone(&self.stats);
        AddrGuard::new(move |host, addr| match judge_address(&own, addr) {
            None => Ok(()),
            Some(why) => {
                stats.refused_at_connect(host, why);
                tracing::debug!(%host, %addr, why = why.as_str(), "managed browser connect refused");
                Err(connect_refusal(host, addr, why))
            }
        })
    }

    /// HEXE's own listeners this rule refuses (the engine keeps it current).
    pub fn own_listeners(&self) -> OwnListeners {
        self.own.clone()
    }

    /// Changes `block_out_of_scope` at once (hot reload).
    pub fn set_block_out_of_scope(&self, on: bool) {
        self.block.store(on, Ordering::Relaxed);
    }

    fn blocks(&self) -> bool {
        self.block.load(Ordering::Relaxed)
    }

    /// What this rule would do now with a request to `target` and `path`
    /// ([`decide_path`] with the live scope, switch and own listeners).
    pub fn verdict_for(&self, target: &Target, path: &[u8]) -> Verdict {
        decide_path(&self.scope.get(), self.blocks(), &self.own, target, path)
    }
}

/// The message of a connect-time refusal (HEXE's `403` error page).
fn connect_refusal(host: &str, addr: SocketAddr, why: Refusal) -> String {
    let host: String = host.chars().filter(|c| !c.is_control()).take(253).collect();
    let tail = match why {
        Refusal::OwnPort => "is one of HEXE's own listeners; refused whatever the scope says",
        _ => "is a link-local or cloud-metadata address; refused whatever the scope says",
    };
    format!("HEXE's browser refuses {host}: it resolves to {addr}, which {tail}")
}

impl ProxyHooks for ManagedHooks {
    fn on_request<'a>(
        &'a self,
        ctx: &'a ExchangeContext,
        request: HttpMessage,
    ) -> BoxFuture<'a, RequestDecision> {
        self.stats.saw_request();
        let verdict = decide(
            &self.scope.get(),
            self.blocks(),
            &self.own,
            &ctx.target,
            &request,
        );
        match verdict {
            Verdict::Allow => self.inner.on_request(ctx, request),
            Verdict::Refuse(why) => {
                self.stats.refused(&ctx.target.host, why);
                tracing::debug!(host = %ctx.target.host, why = why.as_str(), "managed browser request refused");
                let page = refusal_page(
                    &ctx.target.host,
                    why,
                    page::wants_html(&request),
                    &self.pages.get(),
                );
                Box::pin(async move { RequestDecision::Respond(page) })
            }
        }
    }

    fn on_response<'a>(
        &'a self,
        ctx: &'a ExchangeContext,
        request: &'a HttpMessage,
        response: HttpMessage,
    ) -> BoxFuture<'a, ResponseDecision> {
        self.inner.on_response(ctx, request, response)
    }

    fn on_response_streamed(
        &self,
        ctx: &ExchangeContext,
        request: &HttpMessage,
        response: &HttpMessage,
    ) {
        self.inner.on_response_streamed(ctx, request, response);
    }

    fn on_connect(&self, ctx: &ConnectContext) -> ConnectDecision {
        // Every CONNECT is intercepted (refusals are answered inside TLS, so
        // the user sees why); the inner ScopeHooks never tunnels either.
        match self.inner.on_connect(ctx) {
            ConnectDecision::Refuse => ConnectDecision::Refuse,
            _ => ConnectDecision::Intercept,
        }
    }

    fn local_page(&self, path: &[u8]) -> Option<HttpMessage> {
        let base = path.split(|&b| b == b'?').next().unwrap_or_default();
        Some(match base {
            b"/search" => search_page(&self.pages.get()),
            b"/cert" => response(
                "200 OK",
                "application/x-x509-ca-cert",
                "Content-Disposition: attachment; filename=\"hexe-project-ca.pem\"\r\n",
                &self.landing.ca_pem,
            ),
            b"/" | b"" => landing_page(
                &self.landing,
                &self.scope.get(),
                self.blocks(),
                &self.pages.get(),
            ),
            _ => response(
                "404 Not Found",
                "text/plain; charset=utf-8",
                "",
                "Not found\n",
            ),
        })
    }

    fn own_address_page(&self, _path: &[u8]) -> Option<HttpMessage> {
        // QA-1973: this listener is one of HEXE's own ports; only `hexe`
        // serves the landing page. The host is not known here (an address
        // of this listener), so the page names the listener.
        self.stats.saw_request();
        self.stats.refused("this listener", Refusal::OwnPort);
        Some(refusal_page(
            "this listener",
            Refusal::OwnPort,
            true,
            &self.pages.get(),
        ))
    }

    fn on_upgrade(
        &self,
        ctx: &ExchangeContext,
        request: &HttpMessage,
        response: &HttpMessage,
    ) -> UpgradeDecision {
        self.inner.on_upgrade(ctx, request, response)
    }

    fn ws_strip_deflate(&self, ctx: &ExchangeContext, request: &HttpMessage) -> bool {
        self.inner.ws_strip_deflate(ctx, request)
    }

    fn ws_intercepts(&self, ctx: &WsContext, direction: WsDirection) -> bool {
        self.inner.ws_intercepts(ctx, direction)
    }

    fn on_ws_message<'a>(
        &'a self,
        ctx: &'a WsContext,
        message: WsIntercepted,
    ) -> BoxFuture<'a, WsDecision> {
        self.inner.on_ws_message(ctx, message)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use crate::net::Scheme;
    use crate::scope::ScopeRule;

    fn req(host: &str, extra: &str) -> HttpMessage {
        HttpMessage::request(format!("GET / HTTP/1.1\r\nHost: {host}\r\n{extra}\r\n").into_bytes())
    }

    fn https(host: &str) -> Target {
        Target::new(Scheme::Https, host, 443)
    }

    fn scoped(host: &str) -> Scope {
        Scope::new().include(ScopeRule::host(host).unwrap())
    }

    #[test]
    fn self_traffic_is_a_suffix_rule() {
        assert!(is_self_traffic("accounts.google.com"));
        assert!(is_self_traffic("ACCOUNTS.google.com."));
        assert!(is_self_traffic("r1---sn-abc.gvt1.com"));
        assert!(is_self_traffic("update.googleapis.com"));
        assert!(!is_self_traffic("google.com"));
        assert!(!is_self_traffic("evilgvt1.com"));
        assert!(!is_self_traffic("fonts.googleapis.com"));
        assert!(!is_self_traffic("example.com"));
    }

    /// QA-1771: search-suggestion endpoints are refused by path; the
    /// engine's own pages are ordinary sites.
    #[test]
    fn suggestion_endpoints_are_path_scoped_self_traffic() {
        assert!(is_self_traffic_request(
            "www.google.com",
            b"/complete/search?client=chrome-omni&q=ab"
        ));
        assert!(is_self_traffic_request("suggestqueries.google.com", b"/"));
        assert!(is_self_traffic_request(
            "www.bing.com",
            b"/osjson.aspx?query=a"
        ));
        assert!(is_self_traffic_request("duckduckgo.com", b"/ac/?q=a"));
        assert!(!is_self_traffic_request("www.google.com", b"/search?q=a"));
        assert!(!is_self_traffic_request("duckduckgo.com", b"/"));
        assert!(!is_self_traffic("www.google.com"), "only the path entry");
        // What the stock-profile positive controls hit on Chromium 156
        // (`b_control`, `b_typing`, 2026-11-19), every one refused as
        // self-traffic by the table alone, with an empty scope.
        let empty = Scope::new();
        for (host, path) in [
            ("accounts.google.com", "/ListAccounts?gpsia=1"),
            ("clients2.google.com", "/time/1/current?cup2key=x"),
            (
                "redirector.gvt1.com",
                "/edgedl/release2/chrome_component/x.crx3",
            ),
            ("update.googleapis.com", "/service/update2/json"),
            ("duckduckgo.com", "/ac/?q=ab&kl=wt-wt"),
        ] {
            let r = HttpMessage::request(
                format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n").into_bytes(),
            );
            assert_eq!(
                decide(&empty, true, &OwnListeners::default(), &https(host), &r),
                Verdict::Refuse(Refusal::SelfTraffic),
                "{host}{path}"
            );
        }
        // Every entry of the table parses as a host (and optional path).
        for (host, path) in self_traffic_entries() {
            assert!(!host.is_empty() && !host.contains(' '), "{host}");
            assert!(path.is_none_or(|p| p.starts_with('/')), "{host}");
            assert!(is_self_traffic_request(
                host,
                path.unwrap_or("/").as_bytes()
            ));
        }
    }

    fn no_own() -> OwnListeners {
        OwnListeners::default()
    }

    fn at(host: &str, port: u16) -> Target {
        Target::new(Scheme::Http, host, port)
    }

    fn sa(s: &str) -> SocketAddr {
        s.parse().unwrap()
    }

    #[test]
    fn the_rule_table() {
        let empty = Scope::new();
        let shop = scoped("shop.test");
        let r = req("x", "");
        let own = no_own();
        // 5: in scope → allowed.
        assert_eq!(
            decide(&shop, true, &own, &https("shop.test"), &r),
            Verdict::Allow
        );
        // 4: self-traffic refused always: scope empty or not, block or not,
        // and even when the scope names the host (or everything) — the
        // browser's own requests cannot be told from the user's.
        let everything = Scope::new().include(ScopeRule::default());
        let google = scoped("accounts.google.com");
        for (s, b) in [
            (&empty, true),
            (&empty, false),
            (&shop, true),
            (&shop, false),
            (&google, true),
            (&everything, false),
        ] {
            for host in ["update.googleapis.com", "accounts.google.com"] {
                assert_eq!(
                    decide(s, b, &own, &https(host), &r),
                    Verdict::Refuse(Refusal::SelfTraffic),
                    "{host}"
                );
            }
        }
        // 7: out of scope refused once the scope has an include rule.
        assert_eq!(
            decide(&shop, true, &own, &https("cdn.example"), &r),
            Verdict::Refuse(Refusal::OutOfScope)
        );
        // 8: … allowed with block off, or while the scope is empty.
        assert_eq!(
            decide(&shop, false, &own, &https("cdn.example"), &r),
            Verdict::Allow
        );
        assert_eq!(
            decide(&empty, true, &own, &https("cdn.example"), &r),
            Verdict::Allow
        );
    }

    /// Playtest B2 (user decision 2026-12-12): refusing out of scope is an
    /// opt-in. With the default setting an out-of-scope host loads; the
    /// refusals that are not about the switch hold all the same (an
    /// excluded host among them, QA-2904), and an explicit `true` refuses.
    #[test]
    fn the_default_allows_out_of_scope_and_keeps_the_fixed_refusals() {
        let block = crate::browser::BrowserSettings::default().block_out_of_scope;
        assert!(!block, "off by default");
        let shop = scoped("shop.test");
        let excludes = Scope::new().exclude(ScopeRule::host("admin.test").unwrap());
        let r = req("x", "");
        let own = OwnListeners::default();
        own.set(vec![sa("127.0.0.1:8080")]);
        assert_eq!(
            decide(&shop, block, &own, &https("cdn.example"), &r),
            Verdict::Allow
        );
        assert_eq!(
            decide(&excludes, block, &own, &https("admin.test"), &r),
            Verdict::Refuse(Refusal::Excluded)
        );
        assert_eq!(
            decide(&excludes, block, &own, &https("cdn.example"), &r),
            Verdict::Allow
        );
        // Own port, link-local / metadata, self traffic: whatever the
        // setting, in scope or not.
        for s in [&shop, &excludes, &Scope::new()] {
            assert_eq!(
                decide(s, block, &own, &at("127.0.0.1", 8080), &r),
                Verdict::Refuse(Refusal::OwnPort)
            );
            assert_eq!(
                decide(s, block, &own, &at("169.254.169.254", 80), &r),
                Verdict::Refuse(Refusal::LinkLocal)
            );
            assert_eq!(
                decide(s, block, &own, &https("update.googleapis.com"), &r),
                Verdict::Refuse(Refusal::SelfTraffic)
            );
        }
        // The opt-in.
        assert_eq!(
            decide(&shop, true, &own, &https("cdn.example"), &r),
            Verdict::Refuse(Refusal::OutOfScope)
        );
        assert_eq!(
            decide(&excludes, true, &own, &https("admin.test"), &r),
            Verdict::Refuse(Refusal::Excluded)
        );
    }

    /// BX4: `decide_path` (Hexglass's `scope.check`) answers exactly as
    /// `decide` for the same request line, for every case of the table.
    #[test]
    fn decide_path_is_decide_without_a_request() {
        let shop = scoped("shop.test");
        let excl = Scope::new().exclude(ScopeRule::host("admin.test").unwrap());
        let own = OwnListeners::default();
        own.set(vec![sa("127.0.0.1:8080")]);
        for path in ["/", "/x?a=1", "/../admin"] {
            let r = HttpMessage::request(
                format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").into_bytes(),
            );
            for s in [&shop, &excl, &Scope::new()] {
                for block in [false, true] {
                    for t in [
                        https("shop.test"),
                        https("cdn.example"),
                        https("admin.test"),
                        https("update.googleapis.com"),
                        at("127.0.0.1", 8080),
                        at("169.254.169.254", 80),
                    ] {
                        let p = r.path().unwrap_or(b"/").to_vec();
                        assert_eq!(
                            decide_path(s, block, &own, &t, &p),
                            decide(s, block, &own, &t, &r),
                            "{t:?} {path} {block}"
                        );
                    }
                }
            }
        }
    }

    /// Playtest B2 / QA-2904 (user decision 2026-12-13): an exclude rule
    /// binds the browser whatever `block_out_of_scope` says. Off: in scope
    /// and plainly out of scope load, excluded is refused. On: out of
    /// scope is refused as before, excluded says it is excluded.
    #[test]
    fn an_excluded_host_is_refused_whatever_the_switch_says() {
        let scope = scoped("shop.test").exclude(ScopeRule::host("admin.shop.test").unwrap());
        let only_excludes = Scope::new().exclude(ScopeRule::host("admin.shop.test").unwrap());
        let own = no_own();
        let r = req("x", "");
        for block in [false, true] {
            for s in [&scope, &only_excludes] {
                assert_eq!(
                    decide(s, block, &own, &https("admin.shop.test"), &r),
                    Verdict::Refuse(Refusal::Excluded),
                    "block {block}"
                );
            }
            assert_eq!(
                decide(&scope, block, &own, &https("shop.test"), &r),
                Verdict::Allow
            );
            // Only exclude rules: no scope, every other host loads.
            assert_eq!(
                decide(&only_excludes, block, &own, &https("cdn.example"), &r),
                Verdict::Allow
            );
        }
        assert_eq!(
            decide(&scope, false, &own, &https("cdn.example"), &r),
            Verdict::Allow,
            "key off: out of scope loads"
        );
        assert_eq!(
            decide(&scope, true, &own, &https("cdn.example"), &r),
            Verdict::Refuse(Refusal::OutOfScope),
            "key on: unchanged"
        );
        // A disabled exclude rule excludes nothing.
        let off =
            scoped("shop.test").exclude(ScopeRule::host("admin.shop.test").unwrap().enabled(false));
        assert_eq!(
            decide(&off, false, &own, &https("admin.shop.test"), &r),
            Verdict::Allow
        );
        // An exclude limited to a path refuses that path only.
        let path = scoped("shop.test").exclude(
            ScopeRule::host("shop.test")
                .unwrap()
                .with_path("/admin")
                .unwrap(),
        );
        let admin =
            HttpMessage::request(b"GET /admin/x HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec());
        assert_eq!(
            decide(&path, false, &own, &https("shop.test"), &admin),
            Verdict::Refuse(Refusal::Excluded)
        );
        assert_eq!(
            decide(&path, false, &own, &https("shop.test"), &r),
            Verdict::Allow
        );
        assert!(!Refusal::Excluded.scope_allows());
    }

    #[test]
    fn the_excluded_page_names_the_rule_and_says_the_switch_does_not_matter() {
        let page = refusal_page(
            "ad<min.shop.test",
            Refusal::Excluded,
            true,
            &PageStyle::DARK,
        );
        assert_eq!(page.status_code(), Some(403));
        assert_eq!(page.header_value("x-hexe-refused"), Some(&b"excluded"[..]));
        let body = String::from_utf8_lossy(page.body()).into_owned();
        assert!(
            body.contains(
                "<p><strong>ad&lt;min.shop.test</strong> is excluded by this project&#39;s \
                 scope: an exclude rule matches it.</p>"
            ),
            "{body}"
        );
        assert!(body.contains("<h2>What you can do</h2>"), "{body}");
        assert!(
            body.contains(
                "remove or turn off that exclude rule in HEXE: <code>Map › Scope</code>, the \
                 Exclude list"
            ),
            "{body}"
        );
        assert!(
            body.contains(
                "This refusal does not depend on <code>Settings › Browser › Refuse out of \
                 scope</code>"
            ),
            "{body}"
        );
        // Not the out-of-scope page: no Add to scope, no "turn off".
        assert!(!body.contains("Add it to the scope"), "{body}");
        assert!(!body.contains("turn off <code>Settings"), "{body}");
        let plain = refusal_page(
            "admin.shop.test",
            Refusal::Excluded,
            false,
            &PageStyle::DARK,
        );
        assert_eq!(plain.status_code(), Some(403));
        assert_eq!(
            plain.body(),
            b"Refused by HEXE: excluded by this project's scope\n"
        );
        assert_eq!(plain.header_value("x-hexe-refused"), Some(&b"excluded"[..]));
    }

    /// The landing page says which way the switch is, and names it when off.
    #[test]
    fn the_landing_page_names_the_opt_in() {
        let info = LandingInfo {
            project: "p".into(),
            ca_name: "c".into(),
            ca_pem: String::new(),
        };
        let shop = scoped("shop.test");
        let body = |block| {
            String::from_utf8_lossy(landing_page(&info, &shop, block, &PageStyle::DARK).body())
                .into_owned()
        };
        let off = body(false);
        assert!(off.contains("are allowed (not held)"), "{off}");
        assert!(off.contains("Refuse out of scope"), "{off}");
        let on = body(true);
        assert!(
            on.contains("Sites outside the project scope are refused"),
            "{on}"
        );
    }

    /// No scope (2026-11-20, supersedes QA-1770's `private-address`): this
    /// machine and the LAN are proxied like any site; link-local/metadata
    /// addresses and HEXE's own ports stay refused whatever the scope says.
    #[test]
    fn no_scope_allows_local_but_refuses_link_local_and_own_ports() {
        let empty = Scope::new();
        let r = req("x", "");
        let own = OwnListeners::default();
        own.set(vec![sa("127.0.0.1:8080"), sa("127.0.0.1:8072")]);
        for b in [true, false] {
            for host in [
                "127.0.0.1",
                "127.8.9.10",
                "localhost",
                "app.localhost",
                "10.0.0.5",
                "172.20.1.1",
                "192.168.1.20",
                "100.64.0.1",
                "0.0.0.0",
                "[::1]",
                "[fd12::1]",
                "[::ffff:192.168.1.1]",
                "[64:ff9b::a00:1]",
            ] {
                assert_eq!(
                    decide(&empty, b, &own, &at(host, 3000), &r),
                    Verdict::Allow,
                    "{host}"
                );
            }
            for host in [
                "169.254.169.254",
                "169.254.170.2",
                "[fe80::1]",
                "[fd00:ec2::254]",
                "100.100.100.200",
                "metadata.google.internal",
                "Metadata.Google.Internal.",
            ] {
                assert_eq!(
                    decide(&empty, b, &own, &at(host, 80), &r),
                    Verdict::Refuse(Refusal::LinkLocal),
                    "{host}"
                );
            }
            // HEXE's own listeners, by literal and by localhost.
            for host in ["127.0.0.1", "localhost", "0.0.0.0"] {
                assert_eq!(
                    decide(&empty, b, &own, &at(host, 8080), &r),
                    Verdict::Refuse(Refusal::OwnPort),
                    "{host}"
                );
            }
            // Public sites are allowed with no scope too.
            assert_eq!(
                decide(&empty, b, &own, &at("203.0.113.9", 80), &r),
                Verdict::Allow
            );
        }
        // In scope: a local address is allowed …
        let local = scoped("127.0.0.1");
        assert_eq!(
            decide(&local, true, &own, &at("127.0.0.1", 3000), &r),
            Verdict::Allow
        );
        // … but never HEXE's own port or a metadata address.
        assert_eq!(
            decide(&local, true, &own, &at("127.0.0.1", 8072), &r),
            Verdict::Refuse(Refusal::OwnPort)
        );
        assert_eq!(
            decide(
                &scoped("169.254.169.254"),
                false,
                &own,
                &at("169.254.169.254", 80),
                &r
            ),
            Verdict::Refuse(Refusal::LinkLocal)
        );
        // With a scope, the out-of-scope rule decides a LAN host.
        let shop = scoped("shop.test");
        assert_eq!(
            decide(&shop, true, &own, &at("10.0.0.5", 80), &r),
            Verdict::Refuse(Refusal::OutOfScope)
        );
    }

    /// The connect-time half (DNS rebinding): a resolved address is judged
    /// like a literal, scope or no scope.
    #[test]
    fn resolved_addresses_are_judged_again() {
        let own = OwnListeners::default();
        own.set(vec![sa("0.0.0.0:8080")]);
        assert_eq!(judge_address(&own, sa("10.1.2.3:80")), None);
        assert_eq!(judge_address(&own, sa("127.0.0.1:3000")), None);
        for a in [
            "169.254.169.254:80",
            "[fe80::1]:80",
            "[fd00:ec2::254]:80",
            "100.100.100.200:80",
            "[::ffff:169.254.169.254]:80",
        ] {
            assert_eq!(judge_address(&own, sa(a)), Some(Refusal::LinkLocal), "{a}");
        }
        // A wildcard-bound own listener is reached through loopback too.
        assert_eq!(
            judge_address(&own, sa("127.0.0.1:8080")),
            Some(Refusal::OwnPort)
        );
        assert_eq!(judge_address(&own, sa("203.0.113.9:443")), None);
    }

    /// The listener's connect-time guard with no scope: a public-looking
    /// name resolving to a link-local / metadata address or HEXE's own port
    /// is refused and counted; one resolving to the LAN or this machine is
    /// dialled (no scope is not a refusal).
    #[test]
    fn the_guard_refuses_rebound_names() {
        let own = OwnListeners::default();
        own.set(vec![sa("127.0.0.1:8080")]);
        let hooks = ManagedHooks::new(
            Arc::new(crate::proxy::PassThrough),
            SharedScope::new(Scope::new()),
            true,
            LandingInfo {
                project: "p".into(),
                ca_name: "c".into(),
                ca_pem: String::new(),
            },
            own,
        );
        let guard = hooks.addr_guard();
        for a in ["169.254.169.254:80", "[fd00:ec2::254]:80", "127.0.0.1:8080"] {
            assert!(guard.check("rebind.test", sa(a)).is_err(), "{a}");
        }
        for a in ["10.0.0.1:80", "127.0.0.1:3000", "203.0.113.9:443"] {
            assert!(guard.check("rebind.test", sa(a)).is_ok(), "{a}");
        }
        let snap = hooks.stats().snapshot();
        assert_eq!(snap.refused, 3);
        assert!(snap
            .hosts
            .iter()
            .any(|(h, why, _)| h == "rebind.test" && *why == Refusal::LinkLocal));
    }

    /// Excludes still bind with no include rule: an excluded host is
    /// refused, every other host passes.
    #[test]
    fn an_excludes_only_scope_refuses_the_excluded_host_only() {
        let s = Scope::new().exclude(ScopeRule::host("admin.test").unwrap());
        assert!(s.is_empty(), "no include rule: no scope");
        let r = req("x", "");
        let own = no_own();
        assert_eq!(
            decide(&s, true, &own, &https("admin.test"), &r),
            Verdict::Refuse(Refusal::Excluded)
        );
        assert_eq!(
            decide(&s, true, &own, &https("cdn.example"), &r),
            Verdict::Allow
        );
        assert_eq!(
            decide(&s, true, &own, &at("10.0.0.5", 80), &r),
            Verdict::Allow
        );
        // A scope whose include rules are all disabled is no scope either.
        let off = Scope::new().include(ScopeRule::host("shop.test").unwrap().enabled(false));
        assert_eq!(
            decide(&off, true, &own, &at("127.0.0.1", 3000), &r),
            Verdict::Allow
        );
    }

    /// The landing page and launch warning say what no scope means.
    #[test]
    fn the_no_scope_line_is_honest() {
        let l = no_scope_line(false);
        assert!(
            l.contains("everything this browser asks for is proxied and recorded"),
            "{l}"
        );
        assert!(l.contains("this machine and the local network too"), "{l}");
        assert!(l.contains("add a scope rule"), "{l}");
        assert!(no_scope_line(true).contains("except excluded hosts"));
    }

    #[test]
    fn address_classes() {
        let c = |s: &str| classify_ip(s.parse().unwrap());
        assert_eq!(c("8.8.8.8"), AddrClass::Public);
        assert_eq!(c("2001:db8::1"), AddrClass::Public);
        assert_eq!(c("172.15.0.1"), AddrClass::Public);
        assert_eq!(c("172.32.0.1"), AddrClass::Public);
        assert_eq!(c("100.128.0.1"), AddrClass::Public);
        assert_eq!(c("::ffff:169.254.169.254"), AddrClass::LinkLocal);
        assert_eq!(c("fec0::1"), AddrClass::Private);
        assert_eq!(c("::"), AddrClass::Private);
        assert_eq!(classify_host("example.com"), None);
        assert_eq!(classify_host("[::1]"), Some(AddrClass::Private));
    }

    #[test]
    fn refusal_reasons_say_whether_scope_helps() {
        assert!(Refusal::OutOfScope.scope_allows());
        assert!(!Refusal::SelfTraffic.scope_allows());
        assert!(!Refusal::OwnPort.scope_allows());
        assert!(!Refusal::LinkLocal.scope_allows());
    }

    #[test]
    fn the_self_traffic_page_does_not_promise_scope() {
        let page = refusal_page("u<x>.test", Refusal::SelfTraffic, true, &PageStyle::DARK);
        let body = String::from_utf8_lossy(page.body()).into_owned();
        assert!(body.contains("whatever the scope says"), "{body}");
        assert!(body.contains("send a request to it from Recast"), "{body}");
        assert!(!body.contains("add it to the project scope"), "{body}");
        assert!(body.contains("<strong>u&lt;x&gt;.test</strong>"));
        for why in [Refusal::SelfTraffic, Refusal::OwnPort, Refusal::LinkLocal] {
            let page = refusal_page("h", why, true, &PageStyle::DARK);
            // D2: these hold whatever the user sets; the page says so and
            // names all three, and offers neither way out of an
            // out-of-scope refusal as a fix.
            let body = String::from_utf8_lossy(page.body()).into_owned();
            assert!(body.contains("This refusal always holds"), "{body}");
            assert!(
                body.contains(
                    "HEXE&#39;s own ports, link-local or cloud-metadata addresses, or the \
                     browser&#39;s own background services"
                ),
                "{body}"
            );
            assert!(!body.contains("Add it to the scope"), "{body}");
            assert!(!body.contains("turn off <code>"), "{body}");
            assert_eq!(
                page.header_value("x-hexe-refused"),
                Some(why.as_str().as_bytes())
            );
            assert_eq!(
                refusal_page("h", why, false, &PageStyle::DARK).status_code(),
                Some(403)
            );
        }
    }

    #[test]
    fn navigations_get_a_page_and_subresources_a_plain_403() {
        assert!(page::wants_html(&req("x", "Sec-Fetch-Mode: navigate\r\n")));
        assert!(page::wants_html(&req("x", "Sec-Fetch-Dest: document\r\n")));
        assert!(!page::wants_html(&req("x", "Sec-Fetch-Mode: no-cors\r\n")));
        let page = refusal_page(
            "<b>evil</b>.test",
            Refusal::OutOfScope,
            true,
            &PageStyle::DARK,
        );
        assert_eq!(page.status_code(), Some(403));
        let body = String::from_utf8_lossy(page.body()).into_owned();
        assert!(body.contains("<h1>Refused by HEXE</h1>"));
        assert!(body.contains("&lt;b&gt;evil&lt;/b&gt;.test"));
        assert!(!body.contains("<b>evil"));
        assert_eq!(
            page.header_value("x-hexe-refused"),
            Some(&b"out-of-scope"[..])
        );
        let plain = refusal_page("x.test", Refusal::SelfTraffic, false, &PageStyle::DARK);
        assert_eq!(plain.status_code(), Some(403));
        assert!(plain.body().starts_with(b"Refused by HEXE"));
        assert_eq!(
            crate::net::h1::response_framing(&plain, b"GET").ok(),
            Some(crate::net::h1::Framing::Length(plain.body().len() as u64))
        );
    }

    /// Playtest D2: the out-of-scope page gives the cause, then both ways
    /// out, each with where to find it, and no "always" line.
    #[test]
    fn the_out_of_scope_page_names_both_ways_out() {
        let page = refusal_page("shop.test", Refusal::OutOfScope, true, &PageStyle::DARK);
        let body = String::from_utf8_lossy(page.body()).into_owned();
        let at = |needle: &str| {
            body.find(needle)
                .unwrap_or_else(|| panic!("{needle}: {body}"))
        };
        let cause = at("<p><strong>shop.test</strong> is outside this project&#39;s scope.</p>");
        let block = at("<h2>What you can do</h2>");
        let add = at(
            "<li>Add it to the scope: in HEXE, run <code>Show hosts HEXE&#39;s browser \
             refused…</code> from the command palette",
        );
        let off = at(
            "<li>Or stop refusing sites outside the scope in this browser: turn off \
             <code>Settings › Browser › Refuse out of scope</code> in HEXE. It applies at once",
        );
        assert!(cause < block && block < add && add < off);
        assert!(body.contains("choose Add to scope on this host"), "{body}");
        assert!(!body.contains("always holds"), "{body}");
        // The title is not repeated in the text (QA-2424).
        assert_eq!(body.matches("Refused by HEXE").count(), 2, "{body}");
    }

    #[test]
    fn the_search_page_reflects_nothing() {
        let page = search_page(&PageStyle::DARK);
        assert_eq!(page.status_code(), Some(200));
        assert!(String::from_utf8_lossy(page.body()).contains("No search engine here"));
    }

    #[test]
    fn stats_count_and_cap() {
        let s = BrowserStats::default();
        s.saw_request();
        s.refused("A.test", Refusal::OutOfScope);
        s.refused("a.test", Refusal::OutOfScope);
        s.refused("u.test", Refusal::SelfTraffic);
        for i in 0..(MAX_REFUSED_HOSTS + 10) {
            s.refused(&format!("h{i}.test"), Refusal::OutOfScope);
        }
        let snap = s.snapshot();
        assert_eq!(snap.requests, 1);
        assert_eq!(snap.refused, 3 + MAX_REFUSED_HOSTS as u64 + 10);
        assert_eq!(snap.self_traffic, 1);
        assert_eq!(snap.hosts.len(), MAX_REFUSED_HOSTS);
        assert!(snap
            .hosts
            .contains(&("a.test".into(), Refusal::OutOfScope, 2)));
    }

    #[test]
    fn html_escape() {
        assert_eq!(escape_html("a&<>\"'\u{1}"), "a&amp;&lt;&gt;&quot;&#39;?");
    }
}
