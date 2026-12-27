//! Host-performed fetch (PC7, `docs/arch/plugin-contributions.md` §6.10 (b)):
//! a plugin builds a request, HEXE sends it to a host the plugin was
//! granted, the plugin reads the answer. The script never holds a socket.
//!
//! Every request goes through [`Fetcher::fetch`], which checks, in order:
//!
//! 1. the request itself ([`FetchRequest::from_parts`]: `http`/`https`
//!    URL, a token method, plain header names and values, no framing
//!    headers, bounded sizes);
//! 2. the transport: `https`, or `http` to a literal loopback address only
//!    ([`FetchRequest::plain_http_allowed`]), so a token or interaction
//!    data never crosses a network in clear. `localhost` and any other name
//!    do not count, whatever they resolve to;
//! 3. the grant: `net:<host>` held right now (exact name, checked through
//!    [`PluginRegistry::gate`] at every call, so a revoke takes effect at
//!    once and a refusal is counted), and the user's agreement to that host
//!    where the caller keeps one ([`FetchPolicy::agreed`]);
//! 4. scope: a host the project has in scope is refused
//!    (`in scope · use send`), so fetch never reaches a target around
//!    scope, rate limits or the request budget;
//! 5. the rate: at most [`FETCH_PER_MINUTE`] requests a minute per plugin;
//! 6. the addresses: a host name is resolved once and **every** address it
//!    resolved to is checked ([`FetchPolicy`]): none may be loopback,
//!    link-local, private, unique-local, shared, unspecified, multicast or
//!    broadcast (unless the grant names that IP literally: `net:127.0.0.1`
//!    keeps a local server reachable), in the project's scope, or one of
//!    HEXE's own listeners (never, even when named literally). The request
//!    then goes to the checked address, never to the name again, so DNS
//!    rebinding cannot reach what the check refused.
//!
//! Then HEXE's own client sends it (no cookie jar, redirects never
//! followed: a `3xx` is handed back as it is, and a request the script then
//! builds from it passes the same checks), bounded by
//! [`FETCH_TIMEOUT`] and [`MAX_FETCH_RESPONSE`].

use std::collections::VecDeque;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::capability::Capability;
use super::registry::PluginRegistry;
use crate::http::HttpMessage;
use crate::net::{self, Client, ClientConfig, Scheme, SendOptions, Target, UpstreamTls};
use crate::proxy::BoxFuture;

/// Host-side bound on one fetch, connect to last byte.
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(5);
/// Most response bytes (head and body) one fetch reads; more fails it.
pub const MAX_FETCH_RESPONSE: usize = 2 << 20;
/// Most fetches one plugin may start in a minute.
pub const FETCH_PER_MINUTE: usize = 60;
/// Longest URL a plugin may name.
pub const MAX_FETCH_URL: usize = 4096;
/// Most request body bytes.
pub const MAX_FETCH_BODY: usize = 256 << 10;
/// Most request headers.
pub const MAX_FETCH_HEADERS: usize = 32;
/// Longest header value.
const MAX_HEADER_VALUE: usize = 8192;
/// Headers HEXE writes itself; a plugin may not set them.
const RESERVED_HEADERS: &[&str] = &[
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "upgrade",
    "te",
    "trailer",
    "proxy-connection",
];

/// A yes/no about a host: in the project's scope (fetch refuses those), or
/// agreed to by the user ([`FetchPolicy::agreed`]).
pub type ScopeCheck = Arc<dyn Fn(&str) -> bool + Send + Sync>;
/// Told about every fetch, sent or refused (the Extensions activity log).
pub type FetchObserver = Arc<dyn Fn(&FetchLog) + Send + Sync>;
/// HEXE's own listening addresses as they are now (the proxy listener);
/// fetch never reaches them.
pub type OwnListeners = Arc<dyn Fn() -> Vec<SocketAddr> + Send + Sync>;
/// Resolves `(host, port)` to addresses (the system resolver by default;
/// a seam so tests need no DNS).
pub type FetchResolver =
    Arc<dyn Fn(String, u16) -> BoxFuture<'static, std::io::Result<Vec<SocketAddr>>> + Send + Sync>;

/// Where fetch may not go, besides the grant: the project's scope, HEXE's
/// own listeners and (through the resolved addresses) this machine and
/// its networks. Built from a [`ScopeCheck`] alone it knows no listener
/// and uses the system resolver.
#[derive(Clone)]
pub struct FetchPolicy {
    /// Whether a host (a name, or an IP as text) is in scope.
    pub in_scope: ScopeCheck,
    /// Whether the user agreed to this plugin reaching a host (QA-3017);
    /// `None` leaves it to the grant alone.
    pub agreed: Option<ScopeCheck>,
    /// HEXE's own listeners, if known.
    pub own_listeners: Option<OwnListeners>,
    /// The resolver; `None` is the system one.
    pub resolver: Option<FetchResolver>,
    /// Told of every fetch sent: none has a history row.
    pub watch: net::SendWatch,
}

impl FetchPolicy {
    /// A policy from the scope check, no listener, the system resolver.
    pub fn new(in_scope: ScopeCheck) -> Self {
        Self {
            in_scope,
            agreed: None,
            own_listeners: None,
            resolver: None,
            watch: net::SendWatch::default(),
        }
    }

    /// Tells `watch` of every fetch sent.
    #[must_use]
    pub fn with_watch(mut self, watch: net::SendWatch) -> Self {
        self.watch = watch;
        self
    }

    /// Also refuses a granted host the user has not agreed to yet.
    #[must_use]
    pub fn with_agreed_hosts(mut self, agreed: ScopeCheck) -> Self {
        self.agreed = Some(agreed);
        self
    }

    /// Also refuses HEXE's own listeners.
    #[must_use]
    pub fn with_own_listeners(mut self, own: OwnListeners) -> Self {
        self.own_listeners = Some(own);
        self
    }

    /// Resolves names through `resolver` (tests).
    #[must_use]
    pub fn with_resolver(mut self, resolver: FetchResolver) -> Self {
        self.resolver = Some(resolver);
        self
    }
}

impl From<ScopeCheck> for FetchPolicy {
    fn from(in_scope: ScopeCheck) -> Self {
        Self::new(in_scope)
    }
}

impl fmt::Debug for FetchPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FetchPolicy")
            .field("agreed", &self.agreed.is_some())
            .field("own_listeners", &self.own_listeners.is_some())
            .field("resolver", &self.resolver.is_some())
            .finish_non_exhaustive()
    }
}

/// Why an address is not one fetch reaches through a host name: this
/// machine, a local or private network, or no unicast host at all.
/// `None` for a public unicast address. IPv4-mapped, -compatible and
/// NAT64 forms are judged by the IPv4 address inside.
pub fn non_public(ip: IpAddr) -> Option<&'static str> {
    match ip.to_canonical() {
        IpAddr::V4(v4) => non_public_v4(v4),
        IpAddr::V6(v6) => non_public_v6(v6),
    }
}

fn non_public_v4(ip: Ipv4Addr) -> Option<&'static str> {
    let [a, b, ..] = ip.octets();
    if ip.is_loopback() {
        Some("loopback")
    } else if ip.is_unspecified() || a == 0 {
        Some("unspecified")
    } else if ip.is_private() {
        Some("private")
    } else if a == 100 && (64..128).contains(&b) {
        Some("shared (carrier-grade NAT)")
    } else if ip.is_link_local() {
        Some("link-local")
    } else if ip.is_broadcast() {
        Some("broadcast")
    } else if ip.is_multicast() {
        Some("multicast")
    } else if a >= 240 {
        Some("reserved")
    } else {
        None
    }
}

fn non_public_v6(ip: Ipv6Addr) -> Option<&'static str> {
    let seg = ip.segments();
    if ip.is_loopback() {
        Some("loopback")
    } else if ip.is_unspecified() {
        Some("unspecified")
    } else if ip.is_multicast() {
        Some("multicast")
    } else if (seg[0] & 0xfe00) == 0xfc00 {
        Some("unique-local")
    } else if (seg[0] & 0xffc0) == 0xfe80 {
        Some("link-local")
    } else if (seg[0] & 0xffc0) == 0xfec0 {
        Some("site-local")
    } else if seg[..6] == [0; 6] || seg[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        // IPv4-compatible (`::a.b.c.d`) or NAT64: the IPv4 inside decides.
        let [.., hi, lo] = seg;
        let [a, b] = hi.to_be_bytes();
        let [c, d] = lo.to_be_bytes();
        non_public_v4(Ipv4Addr::new(a, b, c, d))
    } else {
        None
    }
}

/// Why a fetch did not happen or failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FetchError {
    /// The request map is not a request HEXE sends.
    #[error("bad request: {0}")]
    BadRequest(String),
    /// `http://` to anything but a literal loopback address.
    #[error("{0}: https only · http is for a loopback IP like 127.0.0.1")]
    PlainHttp(String),
    /// The plugin does not hold `net:<host>`.
    #[error("{host}: {reason}")]
    NotGranted {
        /// The host it named.
        host: String,
        /// The gate's reason (`needs net:… · not granted`).
        reason: String,
    },
    /// The host was granted after the user agreed to the provider.
    #[error("{0}: new host · waits for your answer")]
    NotAgreed(String),
    /// The host is in the project's scope.
    #[error("{0} in scope · use send")]
    InScope(String),
    /// The host resolved to an address fetch may not reach.
    #[error("{host}: {reason}")]
    Refused {
        /// The host it named.
        host: String,
        /// Which address and why (`127.0.0.1 is a loopback address`).
        reason: String,
    },
    /// Over [`FETCH_PER_MINUTE`].
    #[error("over {FETCH_PER_MINUTE} requests a minute")]
    RateLimited,
    /// No answer within [`FETCH_TIMEOUT`].
    #[error("no answer within {} s", FETCH_TIMEOUT.as_secs())]
    Timeout,
    /// The answer was larger than [`MAX_FETCH_RESPONSE`].
    #[error("answer larger than {} MiB", MAX_FETCH_RESPONSE >> 20)]
    TooLarge,
    /// Connect, TLS or framing failed.
    #[error("{0}")]
    Transport(String),
}

impl FetchError {
    /// True for a refusal by policy (nothing was sent), false for a
    /// failure on the way.
    pub fn is_refusal(&self) -> bool {
        matches!(
            self,
            Self::BadRequest(_)
                | Self::PlainHttp(_)
                | Self::NotGranted { .. }
                | Self::NotAgreed(_)
                | Self::InScope(_)
                | Self::Refused { .. }
                | Self::RateLimited
        )
    }
}

/// A request a plugin asks HEXE to send.
#[derive(Clone, PartialEq, Eq)]
pub struct FetchRequest {
    method: String,
    target: Target,
    /// Path and query, starting with `/`.
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl fmt::Debug for FetchRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Header values, the path and the query can hold the provider's
        // token: names and sizes only.
        f.debug_struct("FetchRequest")
            .field("method", &self.method)
            .field("target", &self.target)
            .field("path", &format_args!("<{} bytes>", self.path.len()))
            .field(
                "headers",
                &self.headers.iter().map(|(n, _)| n).collect::<Vec<_>>(),
            )
            .field("body", &self.body.len())
            .finish()
    }
}

impl FetchRequest {
    /// Checks and builds a request. `method` empty means `GET`.
    pub fn from_parts(
        method: &str,
        url: &str,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    ) -> Result<Self, FetchError> {
        let bad = |why: &str| FetchError::BadRequest(why.to_owned());
        let method = if method.is_empty() { "GET" } else { method };
        if method.len() > 16 || !method.bytes().all(|b| b.is_ascii_uppercase()) {
            return Err(bad("the method is upper-case letters, like GET or POST"));
        }
        if url.len() > MAX_FETCH_URL {
            return Err(bad("the URL is too long"));
        }
        if url.bytes().any(|b| !(0x21..0x7f).contains(&b)) {
            return Err(bad("the URL has spaces, control or non-ASCII characters"));
        }
        let (scheme, rest) = url
            .split_once("://")
            .and_then(|(s, r)| Scheme::from_bytes(s.as_bytes()).map(|s| (s, r)))
            .ok_or_else(|| bad("the URL starts with http:// or https://"))?;
        let (authority, path) = match rest.find(['/', '?', '#']) {
            Some(i) => rest.split_at(i),
            None => (rest, ""),
        };
        if authority.contains('@') {
            return Err(bad("credentials in the URL are not allowed"));
        }
        let (host, port) = net::parse_authority(authority.as_bytes(), scheme.default_port())
            .ok_or_else(|| bad("bad host or port"))?;
        let host = host.to_ascii_lowercase();
        let path = path.split('#').next().unwrap_or_default();
        let path = match path {
            "" => "/".to_owned(),
            p if p.starts_with('?') => format!("/{p}"),
            p => p.to_owned(),
        };
        if headers.len() > MAX_FETCH_HEADERS {
            return Err(bad("too many headers"));
        }
        for (name, value) in &headers {
            let token = !name.is_empty()
                && name.len() <= 64
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b));
            if !token {
                return Err(bad("a header name is letters, digits, - and _"));
            }
            if RESERVED_HEADERS.contains(&name.to_ascii_lowercase().as_str()) {
                return Err(FetchError::BadRequest(format!(
                    "HEXE writes the {name} header itself"
                )));
            }
            if value.len() > MAX_HEADER_VALUE
                || value.bytes().any(|b| b.is_ascii_control() && b != b'\t')
            {
                return Err(bad("a header value has control characters or is too long"));
            }
        }
        if body.len() > MAX_FETCH_BODY {
            return Err(bad("the body is larger than 256 KiB"));
        }
        Ok(Self {
            method: method.to_owned(),
            target: Target::new(scheme, host, port),
            path,
            headers,
            body,
        })
    }

    /// The host the request goes to (lower case).
    pub fn host(&self) -> &str {
        &self.target.host
    }

    /// Whether the request may travel as it is: `https`, or `http` to a
    /// loopback address written as an IP. A name never counts (it is the
    /// resolver that says where it goes).
    pub fn plain_http_allowed(&self) -> bool {
        self.target.scheme == Scheme::Https
            || self
                .host()
                .parse::<IpAddr>()
                .is_ok_and(|ip| ip.to_canonical().is_loopback())
    }

    /// The method.
    pub fn method(&self) -> &str {
        &self.method
    }

    /// The raw HTTP/1.1 request HEXE sends.
    fn to_message(&self) -> HttpMessage {
        let mut head = format!(
            "{} {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: hexe\r\nConnection: close\r\n",
            self.method,
            self.path,
            self.target.authority()
        );
        for (name, value) in &self.headers {
            head.push_str(name);
            head.push_str(": ");
            head.push_str(value);
            head.push_str("\r\n");
        }
        if !self.body.is_empty() || matches!(self.method.as_str(), "POST" | "PUT" | "PATCH") {
            head.push_str(&format!("Content-Length: {}\r\n", self.body.len()));
        }
        head.push_str("\r\n");
        let mut raw = head.into_bytes();
        raw.extend_from_slice(&self.body);
        HttpMessage::request(raw)
    }
}

/// What came back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchResponse {
    /// The status code.
    pub status: u16,
    /// Header names (lower case) and values, lossy UTF-8.
    pub headers: Vec<(String, String)>,
    /// The body, de-chunked.
    pub body: Vec<u8>,
}

/// One line of the activity log: a fetch sent or refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchLog {
    /// The plugin that asked.
    pub plugin_id: String,
    /// The method.
    pub method: String,
    /// The host it named.
    pub host: String,
    /// The status, or why it failed or was refused.
    pub outcome: Result<u16, String>,
}

/// Sends one plugin's fetches. Cheap to clone; the rate is shared.
#[derive(Clone)]
pub struct Fetcher {
    plugin_id: String,
    registry: PluginRegistry,
    policy: FetchPolicy,
    client: Client,
    timeout: Duration,
    sent: Arc<Mutex<VecDeque<Instant>>>,
    observer: Option<FetchObserver>,
}

impl fmt::Debug for Fetcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Fetcher")
            .field("plugin_id", &self.plugin_id)
            .finish_non_exhaustive()
    }
}

impl Fetcher {
    /// A fetcher for plugin `plugin_id`; `policy` says which hosts are in
    /// the project's scope and which listeners are HEXE's own.
    pub fn new(
        plugin_id: impl Into<String>,
        registry: PluginRegistry,
        policy: impl Into<FetchPolicy>,
    ) -> Result<Self, FetchError> {
        let policy: FetchPolicy = policy.into();
        let client = Client::new(ClientConfig {
            watch: policy.watch.clone(),
            connect_timeout: FETCH_TIMEOUT,
            read_timeout: FETCH_TIMEOUT,
            tls: UpstreamTls::default(),
            max_response_body: MAX_FETCH_RESPONSE,
            ..ClientConfig::default()
        })
        .map_err(|e| FetchError::Transport(e.to_string()))?;
        Ok(Self {
            plugin_id: plugin_id.into(),
            registry,
            policy,
            client,
            timeout: FETCH_TIMEOUT,
            sent: Arc::default(),
            observer: None,
        })
    }

    /// Calls `observer` for every fetch, sent or refused.
    #[must_use]
    pub fn with_observer(mut self, observer: Option<FetchObserver>) -> Self {
        self.observer = observer;
        self
    }

    /// A shorter host-side bound (tests).
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout.min(FETCH_TIMEOUT);
        self
    }

    /// The plugin whose requests these are.
    pub fn plugin_id(&self) -> &str {
        &self.plugin_id
    }

    /// The policy checks, without sending: transport, grant, scope, rate. A request
    /// that passes is counted against the rate.
    pub fn check(&self, request: &FetchRequest) -> Result<(), FetchError> {
        let host = request.host();
        if !request.plain_http_allowed() {
            return Err(FetchError::PlainHttp(host.to_owned()));
        }
        self.registry
            .gate(&self.plugin_id, &Capability::Net(host.to_owned()))
            .map_err(|reason| FetchError::NotGranted {
                host: host.to_owned(),
                reason,
            })?;
        if self.policy.agreed.as_ref().is_some_and(|ok| !ok(host)) {
            return Err(FetchError::NotAgreed(host.to_owned()));
        }
        if (self.policy.in_scope)(host) {
            return Err(FetchError::InScope(host.to_owned()));
        }
        let now = Instant::now();
        let mut sent = self.sent.lock().unwrap_or_else(PoisonError::into_inner);
        while sent
            .front()
            .is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(60))
        {
            sent.pop_front();
        }
        if sent.len() >= FETCH_PER_MINUTE {
            return Err(FetchError::RateLimited);
        }
        sent.push_back(now);
        Ok(())
    }

    /// Checks and sends `request`.
    pub async fn fetch(&self, request: &FetchRequest) -> Result<FetchResponse, FetchError> {
        let out = match self.check(request) {
            Ok(()) => self.send(request).await,
            Err(e) => Err(e),
        };
        if let Some(observer) = &self.observer {
            observer(&FetchLog {
                plugin_id: self.plugin_id.clone(),
                method: request.method.clone(),
                host: request.host().to_owned(),
                outcome: out.as_ref().map(|r| r.status).map_err(ToString::to_string),
            });
        }
        out
    }

    /// The target to dial: `target` itself for an IP literal, else the
    /// first address its name resolved to (the name kept for TLS), once
    /// every resolved address passed [`Self::check_addr`].
    async fn checked_target(&self, target: &Target) -> Result<Target, FetchError> {
        let literal = target.host.parse::<IpAddr>().ok();
        let addrs = match literal {
            Some(ip) => vec![SocketAddr::new(ip, target.port)],
            None => {
                let resolved = match &self.policy.resolver {
                    Some(resolve) => resolve(target.host.clone(), target.port).await,
                    None => tokio::net::lookup_host((target.host.as_str(), target.port))
                        .await
                        .map(Iterator::collect),
                };
                resolved.map_err(|e| FetchError::Transport(format!("{}: {e}", target.host)))?
            }
        };
        let first = addrs
            .first()
            .ok_or_else(|| FetchError::Transport(format!("{}: no address", target.host)))?
            .ip();
        for addr in &addrs {
            // The port is the request's, whatever the resolver attached.
            self.check_addr(
                &target.host,
                SocketAddr::new(addr.ip(), target.port),
                literal.is_some(),
            )?;
        }
        if literal.is_some() {
            return Ok(target.clone());
        }
        Ok(Target {
            host: first.to_canonical().to_string(),
            sni_override: Some(target.host.clone()),
            ..target.clone()
        })
    }

    /// Whether `addr` (an address of `host`) may be reached: never one of
    /// HEXE's own listeners or an in-scope IP; through a name never a
    /// non-public address (a grant naming the IP literally allows that).
    fn check_addr(&self, host: &str, addr: SocketAddr, literal: bool) -> Result<(), FetchError> {
        let ip = addr.ip().to_canonical();
        let refused = |why: String| FetchError::Refused {
            host: host.to_owned(),
            reason: why,
        };
        if let Some(own) = &self.policy.own_listeners {
            if own()
                .into_iter()
                .any(|l| net::local::reaches_listener(l, addr))
            {
                return Err(refused(format!("{addr} is HEXE's own listener")));
            }
        }
        if (self.policy.in_scope)(&ip.to_string()) {
            return Err(FetchError::InScope(format!("{host} ({ip})")));
        }
        if !literal {
            if let Some(kind) = non_public(ip) {
                return Err(refused(format!(
                    "{ip} is a {kind} address · only a net: grant naming the IP reaches it"
                )));
            }
        }
        Ok(())
    }

    async fn send(&self, request: &FetchRequest) -> Result<FetchResponse, FetchError> {
        let message = request.to_message();
        let opts = SendOptions {
            cancel: None,
            max_response_body: Some(MAX_FETCH_RESPONSE),
        };
        let exchange = tokio::time::timeout(self.timeout, async {
            let target = self.checked_target(&request.target).await?;
            self.client
                .send(&target, &message, &opts)
                .await
                .map_err(|e| FetchError::Transport(e.to_string()))
        })
        .await
        .map_err(|_| FetchError::Timeout)??;
        if exchange.response_truncated {
            return Err(FetchError::TooLarge);
        }
        let response = &exchange.response;
        let status = response
            .status_code()
            .ok_or_else(|| FetchError::Transport("the answer has no status code".to_owned()))?;
        let headers = response
            .headers()
            .iter()
            .take(MAX_FETCH_HEADERS * 4)
            .map(|h| {
                (
                    String::from_utf8_lossy(response.span_bytes(h.name)).to_ascii_lowercase(),
                    String::from_utf8_lossy(response.span_bytes(h.value)).into_owned(),
                )
            })
            .collect();
        let body = net::h1::decoded_body(response);
        if body.len() > MAX_FETCH_RESPONSE {
            return Err(FetchError::TooLarge);
        }
        Ok(FetchResponse {
            status,
            headers,
            body,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(url: &str) -> Result<FetchRequest, FetchError> {
        FetchRequest::from_parts("GET", url, Vec::new(), Vec::new())
    }

    #[test]
    fn a_request_is_checked_before_anything_is_sent() {
        let ok = req("https://Oast.Acme.Example:8443/poll?id=1#frag").unwrap();
        assert_eq!(ok.host(), "oast.acme.example");
        assert_eq!(ok.path, "/poll?id=1");
        assert_eq!(req("http://h").unwrap().path, "/");
        for bad in [
            "ftp://h/",
            "h/path",
            "http://user@h/",
            "http://h/a b",
            "http://h:99999/",
            "http:///x",
        ] {
            assert!(matches!(req(bad), Err(FetchError::BadRequest(_))), "{bad}");
        }
        let header = |n: &str, v: &str| {
            FetchRequest::from_parts("GET", "http://h/", vec![(n.into(), v.into())], Vec::new())
        };
        assert!(header("Authorization", "Bearer x").is_ok());
        assert!(header("Host", "evil").is_err());
        assert!(header("Transfer-Encoding", "chunked").is_err());
        assert!(header("X-A", "a\r\nInjected: 1").is_err());
        assert!(header("X A", "a").is_err());
        assert!(FetchRequest::from_parts("get", "http://h/", Vec::new(), Vec::new()).is_err());
        assert!(FetchRequest::from_parts(
            "POST",
            "http://h/",
            Vec::new(),
            vec![0; MAX_FETCH_BODY + 1]
        )
        .is_err());
    }

    /// QA-3018: clear text only to a loopback address written as an IP.
    #[test]
    fn plain_http_is_for_literal_loopback_only() {
        for ok in [
            "https://oast.example/",
            "https://localhost/",
            "http://127.0.0.1:8765/",
            "http://127.9.9.9/",
            "http://[::1]:8765/",
            "http://[::ffff:127.0.0.1]/",
        ] {
            assert!(req(ok).unwrap().plain_http_allowed(), "{ok}");
        }
        for refused in [
            "http://oast.example/",
            "HTTP://oast.example/",
            "http://localhost:8765/",
            "http://localhost./",
            "http://127.0.0.1.nip.example/",
            "http://127.1/",
            "http://2130706433/",
            "http://0x7f.0.0.1/",
            "http://0.0.0.0/",
            "http://10.0.0.1/",
            "http://203.0.113.9/",
        ] {
            // Unreadable is as good as refused; what reads is not allowed.
            if let Ok(r) = req(refused) {
                assert!(!r.plain_http_allowed(), "{refused}");
            }
        }
    }

    #[test]
    fn the_wire_request_is_framed_by_hexe() {
        let r = FetchRequest::from_parts(
            "POST",
            "http://h:81/r",
            vec![("Authorization".into(), "t".into())],
            b"abc".to_vec(),
        )
        .unwrap();
        let raw = String::from_utf8(r.to_message().as_bytes().to_vec()).unwrap();
        assert!(
            raw.starts_with("POST /r HTTP/1.1\r\nHost: h:81\r\n"),
            "{raw}"
        );
        assert!(raw.contains("Authorization: t\r\n"));
        assert!(raw.ends_with("Content-Length: 3\r\n\r\nabc"), "{raw}");
        assert!(!format!("{r:?}").contains("Authorization: t"));
    }

    /// A token in the path or the query stays out of `Debug` like one in a
    /// header or the body.
    #[test]
    fn debug_shows_no_path_query_header_value_or_body() {
        let r = FetchRequest::from_parts(
            "POST",
            "https://h.example/PATH-TOKEN/poll?key=QUERY-TOKEN",
            vec![("X-Key".into(), "HEADER-TOKEN".into())],
            b"BODY-TOKEN".to_vec(),
        )
        .unwrap();
        let shown = format!("{r:?}");
        assert!(!shown.contains("TOKEN"), "{shown}");
        assert!(
            shown.contains("h.example") && shown.contains("X-Key"),
            "{shown}"
        );
    }

    #[test]
    fn only_public_unicast_addresses_are_public() {
        let class = |s: &str| non_public(s.parse().unwrap());
        for (ip, kind) in [
            ("127.0.0.1", "loopback"),
            ("127.9.9.9", "loopback"),
            ("::1", "loopback"),
            ("::ffff:127.0.0.1", "loopback"),
            ("::127.0.0.1", "loopback"),
            ("64:ff9b::10.0.0.1", "private"),
            ("10.0.0.1", "private"),
            ("172.16.0.1", "private"),
            ("192.168.1.1", "private"),
            ("100.64.0.1", "shared (carrier-grade NAT)"),
            ("169.254.169.254", "link-local"),
            ("fe80::1", "link-local"),
            ("fd12::1", "unique-local"),
            ("fc00::1", "unique-local"),
            ("fec0::1", "site-local"),
            ("0.0.0.0", "unspecified"),
            ("0.1.2.3", "unspecified"),
            ("::", "unspecified"),
            ("224.0.0.1", "multicast"),
            ("ff02::1", "multicast"),
            ("255.255.255.255", "broadcast"),
            ("240.0.0.1", "reserved"),
        ] {
            assert_eq!(class(ip), Some(kind), "{ip}");
        }
        for public in [
            "203.0.113.9",
            "8.8.8.8",
            "100.128.0.1",
            "2001:db8::1",
            "2606:4700::1",
        ] {
            assert_eq!(class(public), None, "{public}");
        }
    }

    proptest::proptest! {
        #[test]
        fn any_url_and_header_never_panics(
            url in ".{0,200}",
            name in ".{0,20}",
            value in ".{0,40}",
            method in ".{0,8}",
        ) {
            let _ = FetchRequest::from_parts(&method, &url, vec![(name, value)], Vec::new());
        }
    }
}
