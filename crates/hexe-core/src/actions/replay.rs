//! Replaying ffuf hits through hexe (S5): each URL a run found is
//! requested again by hexe's own [`Client`] and recorded in history as
//! [`ToolSource::Tool`]`("ffuf")`, so the responses can be read, searched
//! and sent on like any other traffic. Never through ffuf's own
//! `-replay-proxy` (which would point a tool at the intercepting
//! listener), and never by itself: the UI offers it behind a confirmation.
//!
//! - [`plan_replay`] checks every URL again ([`validate::http_url`]) and
//!   asks the scope about the URL (host, port, scheme and path rules,
//!   [`TargetPolicy::check_url`]): only `Allowed` URLs are requested;
//!   out of scope (`NeedsConfirmation`) and excluded (`Denied`) ones are
//!   skipped, with no override. At most [`MAX_REPLAY`] are planned.
//! - [`replay`] asks the scope once more right before each request (it
//!   may have changed since the plan), sends one `GET` at a time with
//!   [`ReplayOptions::interval`] between starts and a per-request
//!   timeout, and stops when cancelled or after
//!   [`MAX_FAILURES_IN_A_ROW`] failures in a row.
//! - **The address checked is the address connected to.** A hit on a
//!   host name goes to the asset host's known addresses
//!   ([`ReplayPlan::pin_to`]) or, for a host without one, to what the name
//!   resolves to right before the request; every such address is checked
//!   against the scope too (an excluded one is never contacted) and the
//!   connection goes to exactly those addresses (`Host` and SNI keep the
//!   name), so a DNS answer that changes between check and connect
//!   (rebinding) cannot redirect a request. Redirects are never followed
//!   ([`Client`] does not follow them).

use std::net::IpAddr;
use std::time::{Duration, Instant, SystemTime};

/// Stops a [`replay`] between requests (and aborts the one in flight).
pub use tokio_util::sync::CancellationToken;

use crate::assets::validate;
use crate::assets::DiscoveredUrl;
use crate::history::{EntryTimings, HistoryId, HistoryOutcome, HistoryStore, NewEntry, ToolSource};
use crate::http::HttpMessage;
use crate::net::{Client, NetError, ProxyFailure, SendOptions, Target};
use crate::proxy::WireFacts;
use crate::tools::{Decision, TargetPolicy};

/// Most URLs one replay requests.
pub const MAX_REPLAY: usize = 500;
/// Default pause between two requests.
pub const DEFAULT_REPLAY_INTERVAL: Duration = Duration::from_millis(250);
/// Default timeout of one request.
pub const DEFAULT_REPLAY_TIMEOUT: Duration = Duration::from_secs(10);
/// A replay stops after this many failed requests in a row.
pub const MAX_FAILURES_IN_A_ROW: usize = 5;
/// The history source tag of replayed requests (`tool:ffuf`).
pub const REPLAY_SOURCE: &str = "ffuf";

/// Why a URL is not requested.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReplaySkip {
    /// It no longer passes [`validate::http_url`].
    Invalid,
    /// Its host is not in scope (tools ask first; a replay never asks).
    OutOfScope,
    /// Its host is excluded.
    Excluded,
    /// Over [`MAX_REPLAY`].
    OverLimit,
    /// Only an API description names it, and it is not a `GET` that can be
    /// sent as it stands (`{parameters}`, another method).
    NotAsIs,
}

/// One request to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayItem {
    /// The URL (canonical).
    pub url: String,
    /// Where it goes.
    pub target: Target,
    /// `GET <target>` with `Host`.
    pub request: HttpMessage,
    /// The addresses to connect to for a host name (the asset host's,
    /// [`ReplayPlan::pin_to`]); empty: resolve right before sending.
    pub pin: Vec<IpAddr>,
}

/// What [`plan_replay`] decided.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReplayPlan {
    /// To send, in order.
    pub items: Vec<ReplayItem>,
    /// Not sent, and why.
    pub skipped: Vec<(String, ReplaySkip)>,
}

impl ReplayPlan {
    /// Connects every item on a host name to `addrs` (the asset host's
    /// known addresses) instead of resolving the name.
    pub fn pin_to(&mut self, addrs: &[IpAddr]) {
        for it in &mut self.items {
            if it.target.host.parse::<IpAddr>().is_err() {
                it.pin = addrs.to_vec();
            }
        }
    }

    /// The distinct origins (scheme, host, port) of the items, in order.
    pub fn origins(&self) -> Vec<(crate::net::Scheme, String, u16)> {
        let mut out: Vec<(crate::net::Scheme, String, u16)> = Vec::new();
        for it in &self.items {
            let o = (it.target.scheme, it.target.host.clone(), it.target.port);
            if !out.contains(&o) {
                out.push(o);
            }
        }
        out
    }

    /// "Replay with session" (L7): rewrites the requests of every item on
    /// `origin` from `raw`, a recorded request of that origin (at least
    /// its head), with [`crate::recast::template::template_request`]: its
    /// headers (Cookie, Authorization, …) on each item's `GET`, body,
    /// conditional and hop-by-hop headers dropped. Returns how many items
    /// were rewritten (none if `raw` has no complete head).
    pub fn apply_template(
        &mut self,
        origin: &(crate::net::Scheme, String, u16),
        raw: &[u8],
    ) -> usize {
        let mut n = 0;
        for it in &mut self.items {
            if it.target.scheme != origin.0
                || it.target.host != origin.1
                || it.target.port != origin.2
            {
                continue;
            }
            let Ok(u) = validate::http_url(&it.url) else {
                continue;
            };
            let authority = it.target.authority();
            if let Some((request, _)) =
                crate::recast::template::template_request(&u.target, &authority, raw)
            {
                it.request = request;
                n += 1;
            }
        }
        n
    }

    /// How many were skipped for `why`.
    pub fn skipped_for(&self, why: ReplaySkip) -> usize {
        self.skipped.iter().filter(|(_, w)| *w == why).count()
    }
}

/// Pacing of [`replay`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplayOptions {
    /// Least time between two request starts.
    pub interval: Duration,
    /// Timeout of one request.
    pub timeout: Duration,
}

impl Default for ReplayOptions {
    fn default() -> Self {
        Self {
            interval: DEFAULT_REPLAY_INTERVAL,
            timeout: DEFAULT_REPLAY_TIMEOUT,
        }
    }
}

/// What [`replay`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReplayReport {
    /// Requests answered.
    pub sent: usize,
    /// Requests that failed (connection, TLS, timeout).
    pub failed: usize,
    /// Planned requests skipped because the scope changed.
    pub out_of_scope: usize,
    /// Stopped by the token before the end.
    pub cancelled: bool,
    /// Stopped after [`MAX_FAILURES_IN_A_ROW`] failures in a row (the
    /// host stopped answering).
    pub gave_up: bool,
    /// The history rows written.
    pub history_ids: Vec<HistoryId>,
}

/// The `GET` for `url`.
fn get_for(url: &validate::HttpUrl) -> HttpMessage {
    let authority = url.net_target().authority();
    HttpMessage::request(
        format!(
            "GET {} HTTP/1.1\r\nHost: {authority}\r\nAccept: */*\r\nConnection: close\r\n\r\n",
            url.target
        )
        .into_bytes(),
    )
}

/// The addresses `item` may connect to: its IP, its pin, else what its
/// name resolves to now.
///
/// `None`: an upstream proxy resolves the name, and the user accepted that
/// its addresses are not checked against the scope.
async fn addresses(
    client: &Client,
    item: &ReplayItem,
) -> Result<Option<Vec<IpAddr>>, crate::net::NetError> {
    let policy = &client.config().connect;
    if let Ok(ip) = item.target.host.parse::<IpAddr>() {
        return Ok(Some(vec![ip]));
    }
    if !item.pin.is_empty() {
        return Ok(Some(item.pin.clone()));
    }
    // Under a loopback-only client (the example project, Q7) a name is
    // never resolved, here either.
    if policy.is_loopback_only() {
        return policy
            .check_host(&item.target.host)
            .map(|ip| Some(ip.into_iter().collect()));
    }
    if let Some(hop) = client.route(&item.target)? {
        let host = &item.target.host;
        return if client.config().upstream.allows_unchecked_names() {
            Ok(None)
        } else {
            Err(crate::net::client::unchecked_name(host, &hop.addr.label()))
        };
    }
    let host = item.target.host.as_str();
    let found = tokio::net::lookup_host((host, item.target.port))
        .await
        .map_err(|source| crate::net::NetError::Resolve {
            host: host.to_owned(),
            source,
        })?;
    let mut out: Vec<IpAddr> = Vec::new();
    for a in found {
        if !out.contains(&a.ip()) {
            out.push(a.ip());
        }
    }
    if out.is_empty() {
        return Err(crate::net::NetError::NoAddresses(host.to_owned()));
    }
    Ok(Some(out))
}

/// True if there was no connection to this address, but may be one to the
/// next: refused here, or reported by the upstream proxy.
fn address_failed(e: &NetError) -> bool {
    match e {
        NetError::Connect { .. } => true,
        NetError::UpstreamProxy { why, .. } => {
            matches!(**why, ProxyFailure::Socks(_) | ProxyFailure::Status(_))
        }
        _ => false,
    }
}

/// Sends `item` to the first of `addrs` that accepts a connection; the
/// name (if any) stays in `Host` and becomes the SNI.
async fn send_pinned(
    client: &Client,
    item: &ReplayItem,
    addrs: &[IpAddr],
    opts: &SendOptions,
) -> Result<crate::net::Exchange, crate::net::NetError> {
    let named = item.target.host.parse::<IpAddr>().is_err();
    // The upstream proxy rules go by the name the user knows.
    let client = &client.known_as(&item.target.host);
    let mut last = crate::net::NetError::NoAddresses(item.target.host.clone());
    for ip in addrs {
        let mut target = Target::new(item.target.scheme, ip.to_string(), item.target.port);
        if named && item.target.scheme == crate::net::Scheme::Https {
            target.sni_override = Some(item.target.host.clone());
        }
        match client.send(&target, &item.request, opts).await {
            Err(e) if address_failed(&e) => last = e,
            other => return other,
        }
    }
    Err(last)
}

/// Which of `urls` may be requested again (see the module docs).
pub fn plan_replay(urls: &[DiscoveredUrl], policy: &dyn TargetPolicy) -> ReplayPlan {
    let mut plan = ReplayPlan::default();
    for d in urls {
        let Ok(u) = validate::http_url(&d.url) else {
            plan.skipped.push((d.url.clone(), ReplaySkip::Invalid));
            continue;
        };
        if d.only_described()
            && (crate::apispec::request::is_templated(&u.target)
                || !d.described.iter().any(|m| m == "GET"))
        {
            plan.skipped.push((d.url.clone(), ReplaySkip::NotAsIs));
            continue;
        }
        let why = match policy.check_url(&url_parts(&u)) {
            Decision::Allowed if plan.items.len() < MAX_REPLAY => None,
            Decision::Allowed => Some(ReplaySkip::OverLimit),
            Decision::NeedsConfirmation => Some(ReplaySkip::OutOfScope),
            Decision::Denied => Some(ReplaySkip::Excluded),
        };
        match why {
            Some(w) => plan.skipped.push((u.to_string(), w)),
            None => plan.items.push(ReplayItem {
                url: u.to_string(),
                target: u.net_target(),
                request: get_for(&u),
                pin: Vec::new(),
            }),
        }
    }
    plan
}

/// The scope's view of a checked URL (its path; the query is ignored).
fn url_parts(u: &validate::HttpUrl) -> crate::scope::UrlParts<'_> {
    crate::scope::UrlParts::new(u.scheme, &u.host, u.port, &u.target)
}

/// Sends `plan`'s requests one at a time and records them in `history`
/// (see the module docs).
pub async fn replay(
    client: &Client,
    history: Option<&HistoryStore>,
    plan: ReplayPlan,
    policy: &dyn TargetPolicy,
    options: ReplayOptions,
    cancel: &CancellationToken,
) -> ReplayReport {
    let mut report = ReplayReport::default();
    let mut last: Option<Instant> = None;
    let mut in_a_row = 0usize;
    for item in plan.items {
        if let Some(at) = last {
            let wait = (at + options.interval).saturating_duration_since(Instant::now());
            tokio::select! {
                () = cancel.cancelled() => {
                    report.cancelled = true;
                    break;
                }
                () = tokio::time::sleep(wait) => {}
            }
        }
        if cancel.is_cancelled() {
            report.cancelled = true;
            break;
        }
        let again = validate::http_url(&item.url)
            .map_or(Decision::Denied, |u| policy.check_url(&url_parts(&u)));
        if again != Decision::Allowed {
            report.out_of_scope += 1;
            continue;
        }
        last = Some(Instant::now());
        let started = SystemTime::now();
        let deadline = tokio::time::Instant::now() + options.timeout;
        let addrs = tokio::select! {
            () = cancel.cancelled() => {
                report.cancelled = true;
                break;
            }
            a = tokio::time::timeout_at(deadline, addresses(client, &item)) => a,
        };
        let sent = match addrs {
            Ok(Ok(None)) => {
                let opts = SendOptions {
                    cancel: Some(cancel.clone()),
                    ..SendOptions::default()
                };
                let send = client.send(&item.target, &item.request, &opts);
                tokio::time::timeout_at(deadline, send).await
            }
            Ok(Ok(Some(addrs))) => {
                // Only addresses the scope does not exclude, and exactly
                // those: the check and the connection see the same one.
                let allowed: Vec<IpAddr> = addrs
                    .into_iter()
                    .filter(|ip| policy.check(&ip.to_string()) != Decision::Denied)
                    .collect();
                if allowed.is_empty() {
                    report.out_of_scope += 1;
                    continue;
                }
                let opts = SendOptions {
                    cancel: Some(cancel.clone()),
                    ..SendOptions::default()
                };
                tokio::time::timeout_at(deadline, send_pinned(client, &item, &allowed, &opts)).await
            }
            Ok(Err(e)) => Ok(Err(e)),
            Err(elapsed) => Err(elapsed),
        };
        let source = ToolSource::Tool(REPLAY_SOURCE.to_owned());
        let entry = match sent {
            Ok(Ok(x)) => {
                report.sent += 1;
                in_a_row = 0;
                let mut e = NewEntry::new(
                    source,
                    item.target.clone(),
                    x.request.clone(),
                    Some(x.response.clone()),
                );
                e.started = started;
                e.completed = started.checked_add(x.timings.total);
                e.timings = EntryTimings {
                    connect: x.timings.connect,
                    tls: x.timings.tls,
                    ttfb: x.timings.ttfb,
                    total: Some(x.timings.total),
                };
                e.response_truncated = x.response_truncated;
                e.wire.via.clone_from(&x.via);
                e
            }
            failed => {
                if cancel.is_cancelled() {
                    report.cancelled = true;
                    break;
                }
                report.failed += 1;
                in_a_row += 1;
                let mut wire = WireFacts::default();
                let why = match failed {
                    Ok(Err(e)) => {
                        wire.note_failure(&e);
                        e.to_string()
                    }
                    _ => format!("timed out after {} s", options.timeout.as_secs()),
                };
                let mut e = NewEntry::new(source, item.target.clone(), item.request.clone(), None);
                e.started = started;
                e.completed = Some(SystemTime::now());
                e.outcome = HistoryOutcome::Failed;
                e.error = Some(why);
                e.wire = wire;
                e
            }
        };
        if let Some(store) = history {
            match store.insert(vec![entry]).await {
                Ok(rows) => report.history_ids.extend(rows.iter().map(|r| r.id)),
                Err(e) => tracing::warn!(error = %e, "could not record an ffuf replay in history"),
            }
        }
        if in_a_row >= MAX_FAILURES_IN_A_ROW {
            report.gave_up = true;
            break;
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::ServiceId;
    use crate::tools::AlwaysAllow;

    #[derive(Debug)]
    struct Only(&'static str);
    impl TargetPolicy for Only {
        fn check(&self, host: &str) -> Decision {
            match host {
                h if h == self.0 => Decision::Allowed,
                "excluded.example" => Decision::Denied,
                _ => Decision::NeedsConfirmation,
            }
        }
    }

    fn url(u: &str) -> DiscoveredUrl {
        DiscoveredUrl {
            described: Vec::new(),
            import_id: None,
            id: 0,
            service_id: ServiceId(1),
            url: u.to_owned(),
            status: Some(200),
            length: None,
            words: None,
            lines: None,
            content_type: None,
            redirect: None,
            job_id: None,
            first_seen: SystemTime::UNIX_EPOCH,
            last_seen: SystemTime::UNIX_EPOCH,
        }
    }

    /// OPENAPI: a replay sends `GET`s as they stand; what only a
    /// description names is sent only when that is what it says.
    #[test]
    fn a_described_url_is_replayed_only_as_a_plain_get() {
        let described = |u: &str, methods: &[&str]| DiscoveredUrl {
            status: None,
            described: methods.iter().map(|m| (*m).to_owned()).collect(),
            ..url(u)
        };
        let urls = [
            described("http://192.0.2.10/a", &["GET", "DELETE"]),
            described("http://192.0.2.10/b", &["DELETE"]),
            described("http://192.0.2.10/c/{id}", &["GET"]),
            // ffuf found this one itself.
            DiscoveredUrl {
                status: Some(200),
                ..described("http://192.0.2.10/d", &["DELETE"])
            },
        ];
        let plan = plan_replay(&urls, &Only("192.0.2.10"));
        let sent: Vec<&str> = plan.items.iter().map(|i| i.url.as_str()).collect();
        assert_eq!(sent, ["http://192.0.2.10/a", "http://192.0.2.10/d"]);
        assert_eq!(plan.skipped_for(ReplaySkip::NotAsIs), 2);
    }

    #[test]
    fn plan_is_scope_checked_and_strict() {
        let urls = [
            url("http://192.0.2.10:8080/admin?x=1"),
            url("http://198.51.100.1/"),
            url("http://excluded.example/"),
            url("http://192.0.2.10/a b"),
        ];
        let plan = plan_replay(&urls, &Only("192.0.2.10"));
        assert_eq!(plan.items.len(), 1);
        let it = &plan.items[0];
        assert_eq!(
            String::from_utf8_lossy(it.request.as_bytes()),
            "GET /admin?x=1 HTTP/1.1\r\nHost: 192.0.2.10:8080\r\nAccept: */*\r\nConnection: close\r\n\r\n"
        );
        assert_eq!(plan.skipped_for(ReplaySkip::OutOfScope), 1);
        assert_eq!(plan.skipped_for(ReplaySkip::Excluded), 1);
        assert_eq!(plan.skipped_for(ReplaySkip::Invalid), 1);
        let many: Vec<_> = (0..MAX_REPLAY + 3)
            .map(|i| url(&format!("http://192.0.2.10/{i}")))
            .collect();
        let plan = plan_replay(&many, &AlwaysAllow);
        assert_eq!(plan.items.len(), MAX_REPLAY);
        assert_eq!(plan.skipped_for(ReplaySkip::OverLimit), 3);
    }

    #[test]
    fn a_session_template_rewrites_only_its_origin() {
        let urls = [
            url("https://app.example/admin?x=1"),
            url("https://app.example:8443/b"),
        ];
        let mut plan = plan_replay(&urls, &AlwaysAllow);
        assert_eq!(
            plan.origins(),
            vec![
                (crate::net::Scheme::Https, "app.example".to_owned(), 443),
                (crate::net::Scheme::Https, "app.example".to_owned(), 8443),
            ]
        );
        let raw = b"POST /login HTTP/1.1\r\nHost: app.example\r\nCookie: sid=1\r\nContent-Length: 3\r\n\r\na=1";
        let origin = plan.origins()[0].clone();
        assert_eq!(plan.apply_template(&origin, raw), 1);
        assert_eq!(
            String::from_utf8_lossy(plan.items[0].request.as_bytes()),
            "GET /admin?x=1 HTTP/1.1\r\nHost: app.example\r\nCookie: sid=1\r\n\r\n"
        );
        assert!(!String::from_utf8_lossy(plan.items[1].request.as_bytes()).contains("Cookie"));
        assert_eq!(
            plan.apply_template(&origin, b"GET / HTTP/1.1\r\nCookie: cut"),
            0
        );
    }

    /// Regression (L6 QA): the plan asks the scope about the whole URL,
    /// not just its host: an exclude on a path, an include limited to a
    /// path and a port-limited include all hold for a replay.
    #[test]
    fn plan_applies_path_and_port_rules() {
        use crate::scope::{Scope, ScopeRule};
        let scope = Scope::new()
            .include(
                ScopeRule::host("www.example")
                    .unwrap()
                    .with_path("/api")
                    .unwrap(),
            )
            .include(
                ScopeRule::host("other.example")
                    .unwrap()
                    .with_ports("443")
                    .unwrap(),
            )
            .exclude(
                ScopeRule::host("www.example")
                    .unwrap()
                    .with_path("/api/logout")
                    .unwrap(),
            );
        let urls = [
            url("https://www.example/api/users?id=1"),
            url("https://www.example/api/logout"),
            url("https://www.example/admin"),
            url("https://other.example/"),
            url("http://other.example:8080/"),
        ];
        let plan = plan_replay(&urls, &scope);
        let sent: Vec<&str> = plan.items.iter().map(|i| i.url.as_str()).collect();
        assert_eq!(
            sent,
            [
                "https://www.example/api/users?id=1",
                "https://other.example/"
            ]
        );
        assert_eq!(
            plan.skipped_for(ReplaySkip::Excluded),
            1,
            "{:?}",
            plan.skipped
        );
        assert_eq!(
            plan.skipped_for(ReplaySkip::OutOfScope),
            2,
            "{:?}",
            plan.skipped
        );
        // A host-wide exclude still wins over any URL include.
        let scope = scope.exclude(ScopeRule::host("other.example").unwrap());
        let plan = plan_replay(&urls[3..4], &scope);
        assert_eq!(plan.skipped_for(ReplaySkip::Excluded), 1);
    }
}
