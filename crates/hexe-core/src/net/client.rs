//! The upstream HTTP client shared by the proxy, Recast and Ritual.
//!
//! [`Client::send`] connects to a [`Target`], writes the request and returns
//! an [`Exchange`] holding the raw response bytes and timings.
//!
//! - **HTTP/1.x requests go on the wire byte-for-byte** as stored in the
//!   [`HttpMessage`]: no header normalisation, no added or removed fields, no
//!   re-framing. Only ALPN `http/1.1` is offered over TLS.
//! - **HTTP/2 requests** (start-line `… HTTP/2`) offer ALPN `h2` then
//!   `http/1.1`. If the server picks h2 the text is mapped to HTTP/2 frames
//!   ([`super::h2conv`]); otherwise (or over plain HTTP) it is downgraded to
//!   HTTP/1.1 text and the downgraded bytes are what [`Exchange::request`]
//!   records.
//!
//!
//! With an upstream proxy ([`super::upstream`]) the connection goes through
//! it: [`Client::connect`] opens a tunnel, which carries any request;
//! [`Client::connect_for`] may choose the absolute form an HTTP proxy wants
//! for an ordinary `http` request. Every request goes on the wire through
//! [`Connection::wire_bytes`], which adds what is meant for the proxy;
//! [`Exchange::request`] stays what the target is meant to get.
//!
//! Cancellation: drop the future, or pass a [`CancellationToken`] in
//! [`SendOptions`]. Connections can be reused by holding on to a
//! [`Connection`] and calling [`Connection::send`] repeatedly; there is no
//! global pool yet.

use std::future::poll_fn;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::{Bytes, BytesMut};
use h2::client::SendRequest;
use h2::{RecvStream, SendStream};
use rustls::pki_types::ServerName;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_util::sync::CancellationToken;

use super::h1::{self, BodyReader, Framing};
use super::h2conv;
use super::io::{BoxIo, BufConn, Io};
use super::tls::{self, TlsInfo, UpstreamTls, ALPN_H2, ALPN_HTTP11};
use super::upstream::{wire as proxy_wire, Hop, ProxyAddr, Trial, Upstream};
use super::watch::{SendWatch, Sending};
use super::{NetError, Scheme, Target};
use crate::http::HttpMessage;

/// Wire protocol of one side of an exchange.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Protocol {
    /// HTTP/1.0 or HTTP/1.1.
    Http1,
    /// HTTP/2.
    Http2,
}

/// Client settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientConfig {
    /// Bound on DNS + TCP connect, and separately on the TLS handshake.
    pub connect_timeout: Duration,
    /// Bound on waiting for the response and on each idle read after that.
    pub read_timeout: Duration,
    /// Upstream certificate verification.
    pub tls: UpstreamTls,
    /// Bound on a response head.
    pub max_head: usize,
    /// Bodies beyond this many bytes are truncated in [`Exchange`] (the
    /// connection is then closed).
    pub max_response_body: usize,
    /// Which addresses may be dialled ([`ConnectPolicy::Any`] by default).
    pub connect: ConnectPolicy,
    /// Records every name resolution and every dial (the example project's
    /// egress test, Q7); `None` records nothing.
    pub probe: Option<DialProbe>,
    /// Told of every request sent ([`SendWatch`]); the default tells nobody.
    pub watch: SendWatch,
    /// The upstream proxy setting, shared with the engine's other clients.
    /// The default never uses one.
    pub upstream: Upstream,
    /// Another name the targets of this client are known by, for the rules
    /// of `upstream` ([`Client::known_as`]).
    pub known_as: Option<String>,
}

/// What a client resolved and dialled, shared by every client built with
/// the same probe (the example project's egress test, Q7). Compared by
/// identity.
#[derive(Clone, Default)]
pub struct DialProbe(Arc<ProbeLog>);

#[derive(Default)]
struct ProbeLog {
    resolved: std::sync::Mutex<Vec<String>>,
    dialled: std::sync::Mutex<Vec<SocketAddr>>,
    refused: std::sync::Mutex<Vec<String>>,
}

impl DialProbe {
    /// A new, empty probe.
    pub fn new() -> Self {
        Self::default()
    }

    /// Every name handed to the resolver, in order.
    pub fn resolved(&self) -> Vec<String> {
        lock_log(&self.0.resolved).clone()
    }

    /// Every address a socket was opened to, in order.
    pub fn dialled(&self) -> Vec<SocketAddr> {
        lock_log(&self.0.dialled).clone()
    }

    /// Every refusal of the connect policy, in order.
    pub fn refused(&self) -> Vec<String> {
        lock_log(&self.0.refused).clone()
    }

    pub(crate) fn note_resolve(&self, host: &str) {
        lock_log(&self.0.resolved).push(host.to_owned());
    }

    pub(crate) fn note_dial(&self, addr: SocketAddr) {
        lock_log(&self.0.dialled).push(addr);
    }

    fn note_refusal(&self, e: &NetError) {
        lock_log(&self.0.refused).push(e.to_string());
    }
}

fn lock_log<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl std::fmt::Debug for DialProbe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DialProbe")
            .field("resolved", &lock_log(&self.0.resolved).len())
            .field("dialled", &lock_log(&self.0.dialled).len())
            .finish()
    }
}

impl PartialEq for DialProbe {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for DialProbe {}

/// Which addresses the client may open a connection to.
///
/// [`ConnectPolicy::LoopbackOnly`] is the guarantee behind "nothing leaves
/// this machine" (the example project, Q7): a host that is not an IP
/// literal is refused **before** any name resolution (so no DNS query is
/// made, `localhost` included), a literal that is not loopback is refused
/// without opening a socket, and the connected peer is checked again.
///
/// [`ConnectPolicy::Guarded`] asks an [`AddrGuard`] about **every resolved
/// address** before it is dialled and about the connected peer after (the
/// managed browser's listener, QA-1770: a public name resolving to a private
/// address is refused at connect time, so DNS rebinding cannot reach what a
/// name check let through).
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub enum ConnectPolicy {
    /// Any address; names are resolved as usual.
    #[default]
    Any,
    /// Loopback IP literals only; names are never resolved.
    LoopbackOnly,
    /// Every address checked by `guard` (after `loopback_only`, if set).
    Guarded {
        /// Also apply [`ConnectPolicy::LoopbackOnly`] first.
        loopback_only: bool,
        /// The per-address check.
        guard: AddrGuard,
    },
}

/// The check behind [`ConnectPolicy::Guarded`]: `(host, addr)` → allowed, or
/// the reason it is not (shown in the refusal). Compared by identity.
#[derive(Clone)]
pub struct AddrGuard(GuardFn);

type GuardFn = Arc<dyn Fn(&str, SocketAddr) -> Result<(), String> + Send + Sync>;

impl AddrGuard {
    /// Wraps a check.
    pub fn new(f: impl Fn(&str, SocketAddr) -> Result<(), String> + Send + Sync + 'static) -> Self {
        Self(Arc::new(f))
    }

    /// Runs the check for `addr` (a resolved address of `host`).
    pub fn check(&self, host: &str, addr: SocketAddr) -> Result<(), NetError> {
        (self.0)(host, addr).map_err(NetError::Refused)
    }

    /// A guard that allows only what both `self` and `other` allow
    /// (`self` asked first).
    pub fn and(&self, other: &AddrGuard) -> AddrGuard {
        let (a, b) = (self.0.clone(), other.0.clone());
        AddrGuard(Arc::new(move |host, addr| {
            a(host, addr)?;
            b(host, addr)
        }))
    }
}

impl std::fmt::Debug for AddrGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AddrGuard(..)")
    }
}

impl PartialEq for AddrGuard {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for AddrGuard {}

impl std::hash::Hash for AddrGuard {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).cast::<()>().hash(state);
    }
}

impl ConnectPolicy {
    /// True if only loopback IP literals may be dialled and names are never
    /// resolved ([`ConnectPolicy::LoopbackOnly`], or a guarded policy that
    /// applies it first).
    pub fn is_loopback_only(&self) -> bool {
        self.loopback_only()
    }

    /// The per-address guard, if any.
    pub fn guard(&self) -> Option<&AddrGuard> {
        match self {
            Self::Guarded { guard, .. } => Some(guard),
            _ => None,
        }
    }

    fn loopback_only(&self) -> bool {
        match self {
            Self::Any => false,
            Self::LoopbackOnly => true,
            Self::Guarded { loopback_only, .. } => *loopback_only,
        }
    }

    /// Checks `host` before dialling. Under [`ConnectPolicy::LoopbackOnly`]
    /// returns the loopback address to dial (the caller must not resolve
    /// anything), or [`NetError::Refused`]; otherwise returns `None`
    /// (resolve as usual).
    pub fn check_host(&self, host: &str) -> Result<Option<IpAddr>, NetError> {
        if !self.loopback_only() {
            return Ok(None);
        }
        let bare = host
            .strip_prefix('[')
            .and_then(|h| h.strip_suffix(']'))
            .unwrap_or(host);
        match bare.parse::<IpAddr>() {
            Ok(ip) if ip.to_canonical().is_loopback() => Ok(Some(ip)),
            Ok(_) => Err(refused(host, "not a loopback address")),
            Err(_) => Err(refused(host, "names are not resolved")),
        }
    }

    /// Checks an already-resolved address (before dialling it, and the
    /// connected peer after).
    pub fn check_addr(&self, addr: SocketAddr) -> Result<(), NetError> {
        self.check_resolved(&addr.ip().to_string(), addr)
    }

    /// [`check_addr`](Self::check_addr) for an address `host` resolved to.
    pub fn check_resolved(&self, host: &str, addr: SocketAddr) -> Result<(), NetError> {
        if self.loopback_only() && !addr.ip().to_canonical().is_loopback() {
            return Err(refused(&addr.ip().to_string(), "not a loopback address"));
        }
        match self {
            Self::Guarded { guard, .. } => guard.check(host, addr),
            _ => Ok(()),
        }
    }
}

/// The loopback-only policy's refusal.
fn refused(host: &str, why: &str) -> NetError {
    NetError::Refused(format!(
        "{host}: only loopback addresses may be reached ({why})"
    ))
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(10),
            read_timeout: Duration::from_secs(60),
            tls: UpstreamTls::default(),
            max_head: h1::DEFAULT_MAX_HEAD,
            max_response_body: 64 * 1024 * 1024,
            connect: ConnectPolicy::Any,
            probe: None,
            watch: SendWatch::default(),
            upstream: Upstream::default(),
            known_as: None,
        }
    }
}

/// Per-send options.
#[derive(Debug, Clone, Default)]
pub struct SendOptions {
    /// Cancels the send when triggered.
    pub cancel: Option<CancellationToken>,
    /// Overrides [`ClientConfig::max_response_body`].
    pub max_response_body: Option<usize>,
}

/// Timing breakdown of one exchange.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Timings {
    /// DNS + TCP connect, if a new connection was opened.
    pub connect: Option<Duration>,
    /// TLS handshake, if a new TLS connection was opened.
    pub tls: Option<Duration>,
    /// From the request being written to the first response byte.
    pub ttfb: Option<Duration>,
    /// Whole exchange, including connect.
    pub total: Duration,
}

/// The result of sending one request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exchange {
    /// The request as it went on the wire (downgraded text if an HTTP/2
    /// request was sent as HTTP/1.1).
    pub request: HttpMessage,
    /// The final response: raw bytes for HTTP/1, synthesised text for HTTP/2.
    pub response: HttpMessage,
    /// Interim `1xx` responses received before the final one (HTTP/1).
    pub interim: Vec<HttpMessage>,
    /// Protocol actually used.
    pub protocol: Protocol,
    /// Timing breakdown.
    pub timings: Timings,
    /// TLS parameters, for HTTPS targets.
    pub tls: Option<TlsInfo>,
    /// True if the response body hit the size limit and was cut.
    pub response_truncated: bool,
    /// The upstream proxy it went through ([`super::upstream::ProxyAddr::label`]);
    /// `None`: direct.
    pub via: Option<String>,
}

/// A reusable upstream client (cheap to clone).
#[derive(Debug, Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    config: ClientConfig,
    tls_h1: Arc<rustls::ClientConfig>,
    tls_h2: Arc<rustls::ClientConfig>,
    /// Notes what a client that accepts any certificate let through.
    cert_check: Option<tls::CertCheck>,
}

pub(crate) enum Wire {
    H1(BufConn<BoxIo>),
    H2(SendRequest<Bytes>),
}

impl std::fmt::Debug for Wire {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::H1(_) => f.write_str("Wire::H1"),
            Self::H2(_) => f.write_str("Wire::H2"),
        }
    }
}

/// An open upstream connection.
#[derive(Debug)]
pub struct Connection {
    target: Target,
    pub(crate) wire: Wire,
    tls: Option<TlsInfo>,
    /// Connect/handshake timings, reported on the first exchange only.
    fresh_timings: Option<(Duration, Option<Duration>)>,
    reusable: bool,
    config: ClientConfig,
    /// The upstream proxy it goes through.
    via: Option<Hop>,
    /// Requests go to the proxy in absolute form, with this login line;
    /// `None`: the bytes reach the target as they are.
    absolute: Option<proxy_wire::AuthLine>,
    /// It is the first to send that login: the others wait until the proxy
    /// has answered it.
    trial: Option<Trial>,
    /// The state of the upstream setting it was opened under.
    generation: u64,
}

/// A response head read from an HTTP/1 upstream.
#[derive(Debug)]
pub(crate) struct H1ResponseHead {
    pub head: HttpMessage,
    pub framing: Framing,
    pub interim: Vec<HttpMessage>,
    pub ttfb: Duration,
}

impl Client {
    /// Builds a client; fails only if the TLS configuration is invalid.
    pub fn new(config: ClientConfig) -> Result<Self, NetError> {
        let tls_h1 = Arc::new(tls::client_config(&config.tls, &[ALPN_HTTP11])?);
        let tls_h2 = Arc::new(tls::client_config(&config.tls, &[ALPN_H2, ALPN_HTTP11])?);
        let cert_check = tls::CertCheck::new(&config.tls);
        Ok(Self {
            inner: Arc::new(Inner {
                config,
                tls_h1,
                tls_h2,
                cert_check,
            }),
        })
    }

    /// The configuration this client was built with.
    pub fn config(&self) -> &ClientConfig {
        &self.inner.config
    }

    /// This client with another connect policy (same TLS setup, shared;
    /// cheap). Recast dials a confirmed redirect hop through a guard this
    /// way (QA-1849).
    pub fn with_connect_policy(&self, connect: ConnectPolicy) -> Self {
        self.with_config(ClientConfig {
            connect,
            ..self.inner.config.clone()
        })
    }

    /// This client for targets dialled by address that the user knows as
    /// `name`: a rule of the upstream proxy setting for the name matches.
    pub fn known_as(&self, name: &str) -> Self {
        self.with_config(ClientConfig {
            known_as: Some(name.to_owned()),
            ..self.inner.config.clone()
        })
    }

    /// The same TLS setup with `config`, which has the same `tls`.
    fn with_config(&self, config: ClientConfig) -> Self {
        Self {
            inner: Arc::new(Inner {
                config,
                tls_h1: self.inner.tls_h1.clone(),
                tls_h2: self.inner.tls_h2.clone(),
                cert_check: self.inner.cert_check.clone(),
            }),
        }
    }

    /// The upstream proxy a connection to `target` would go through.
    pub(crate) fn route(&self, target: &Target) -> Result<Option<Hop>, NetError> {
        let cfg = &self.inner.config;
        cfg.upstream.route(target, cfg.known_as.as_deref())
    }

    /// Goes up when the upstream setting changes: a connection opened under
    /// another value is not used again.
    pub(crate) fn upstream_generation(&self) -> u64 {
        self.inner.config.upstream.generation()
    }

    /// The proxy that a request to `target` goes to now.
    pub(crate) fn proxy_for(&self, target: &Target) -> Option<Arc<ProxyAddr>> {
        self.route(target).ok().flatten().map(|h| h.addr)
    }

    /// After `refused` wanted another login for `target`: true once there is
    /// one to send, the user allowed the same again, or the way is another.
    /// Not for any other change of the setting.
    pub(crate) fn login_is_corrected(&self, target: &Target, refused: Option<&ProxyAddr>) -> bool {
        match self.route(target) {
            Ok(Some(hop)) if hop.addr.user.is_some() => hop.login().is_ok() && !hop.is_refused(),
            Ok(Some(hop)) => Some(&*hop.addr) != refused,
            Ok(None) => true,
            Err(_) => false,
        }
    }

    /// True if `target` is reached without a login the proxy has not taken
    /// yet.
    pub(crate) fn login_is_proven(&self, target: &Target) -> bool {
        !matches!(self.route(target), Ok(Some(hop)) if !hop.is_proven())
    }

    /// The label of that proxy, for a history row.
    pub(crate) fn via_label(&self, target: &Target) -> Option<String> {
        self.route(target).ok().flatten().map(|h| h.addr.label())
    }

    /// Opens a connection to `target` that can carry any request. With
    /// `offer_h2`, HTTPS connections offer ALPN `h2` and use HTTP/2 if the
    /// server accepts it.
    pub async fn connect(&self, target: &Target, offer_h2: bool) -> Result<Connection, NetError> {
        self.open(target, target, offer_h2, false).await
    }

    /// [`connect`](Self::connect) for `request`: an ordinary request to an
    /// `http` target goes to an HTTP proxy in absolute form. Such a
    /// connection carries only requests that [`Connection::carries`] allows.
    pub async fn connect_for(
        &self,
        target: &Target,
        request: &HttpMessage,
        offer_h2: bool,
    ) -> Result<Connection, NetError> {
        let absolute = target.scheme == Scheme::Http
            && proxy_wire::can_forward(&h2conv::downgrade_request(request), target);
        self.open(target, target, offer_h2, absolute).await
    }

    /// [`connect_for`](Self::connect_for) for one of several requests that
    /// go out together. In absolute form each would carry the login before
    /// the first is answered, so one the proxy has not taken yet (`proven`
    /// is false, see [`Self::login_is_proven`]) goes through a tunnel.
    pub(crate) async fn connect_for_race(
        &self,
        target: &Target,
        request: &HttpMessage,
        proven: bool,
    ) -> Result<Connection, NetError> {
        if proven {
            self.connect_for(target, request, false).await
        } else {
            self.connect(target, false).await
        }
    }

    /// A plain TCP connection to `target` for a tunnel whose content is not
    /// known. It nearly always carries TLS, so the upstream setting for
    /// `https` decides its way.
    pub(crate) async fn connect_raw(&self, target: &Target) -> Result<Connection, NetError> {
        let routed = Target {
            scheme: Scheme::Https,
            ..target.clone()
        };
        let target = Target {
            scheme: Scheme::Http,
            ..target.clone()
        };
        let mut conn = self.open(&target, &routed, false, false).await?;
        // Should it turn out to carry HTTP, the setting for `http` decides.
        let same_way = matches!(self.route(&target), Ok(way)
            if way.as_ref().map(|h| &h.addr) == conn.via.as_ref().map(|h| &h.addr));
        conn.reusable = same_way;
        Ok(conn)
    }

    async fn open(
        &self,
        target: &Target,
        routed: &Target,
        offer_h2: bool,
        absolute: bool,
    ) -> Result<Connection, NetError> {
        // Read before the route: a change in between makes the connection
        // out of date, never the other way round.
        let generation = self.upstream_generation();
        let mut conn = match self.route(routed)? {
            Some(hop) => {
                let opened = self.open_through(target, &hop, offer_h2, absolute).await;
                if let Some(ok) = proxy_works(&opened) {
                    self.inner.config.upstream.note(ok);
                }
                opened?
            }
            None => self.open_direct(target, offer_h2).await?,
        };
        conn.generation = generation;
        Ok(conn)
    }

    /// Opens a connection to `target` through `hop`. The target's name is
    /// not resolved here and nothing is dialled but the proxy.
    async fn open_through(
        &self,
        target: &Target,
        hop: &Hop,
        offer_h2: bool,
        absolute: bool,
    ) -> Result<Connection, NetError> {
        let cfg = &self.inner.config;
        noted(
            check_through_proxy(
                &cfg.connect,
                target,
                hop,
                cfg.upstream.allows_unchecked_names(),
            ),
            cfg.probe.as_ref(),
        )?;
        let absolute = absolute && hop.addr.kind == super::upstream::ProxyKind::Http;
        // Before anything is dialled: without its password, or with one it
        // refused, there is no use in asking. While another connection tries
        // the login this one waits, no longer than that one can take.
        let limit = cfg.connect_timeout.saturating_add(cfg.read_timeout);
        let mut trial = tokio::time::timeout(limit, hop.admit())
            .await
            .unwrap_or(Err(super::ProxyFailure::Timeout))
            .map_err(|why| hop.failed(why))?;
        let start = Instant::now();
        let work = async {
            let auth = proxy_wire::auth_line(hop)?;
            let mut tcp = proxy_wire::dial(hop, cfg.probe.as_ref()).await?;
            let io: BoxIo = match hop.addr.kind {
                _ if absolute => return Ok((Box::new(tcp) as BoxIo, Some(auth))),
                super::upstream::ProxyKind::Http => {
                    proxy_wire::http_connect(tcp, hop, target).await?
                }
                super::upstream::ProxyKind::Socks5 => {
                    proxy_wire::socks5_connect(&mut tcp, hop, target, &mut trial).await?;
                    Box::new(tcp)
                }
            };
            Ok((io, None))
        };
        let opened = tokio::time::timeout(cfg.connect_timeout, work)
            .await
            .unwrap_or(Err(super::ProxyFailure::Timeout));
        match &opened {
            Err(super::ProxyFailure::LoginRefused) => hop.refuse(),
            // A tunnel, or a target it tried and could not reach.
            Ok((_, None)) | Err(super::ProxyFailure::Status(502 | 504)) => {
                if let Some(trial) = trial.take() {
                    trial.accept();
                }
            }
            _ => {}
        }
        let (io, auth) = opened.map_err(|why| hop.failed(why))?;
        let mut conn = self
            .establish(target, io, start.elapsed(), offer_h2)
            .await?;
        conn.via = Some(hop.clone());
        conn.absolute = auth;
        conn.trial = trial;
        Ok(conn)
    }

    async fn open_direct(&self, target: &Target, offer_h2: bool) -> Result<Connection, NetError> {
        let cfg = &self.inner.config;
        let start = Instant::now();
        let tcp = tokio::time::timeout(
            cfg.connect_timeout,
            connect_tcp(target, &cfg.connect, cfg.probe.as_ref()),
        )
        .await
        .map_err(|_| NetError::Timeout("connecting"))?;
        let tcp = noted(tcp, cfg.probe.as_ref())?;
        self.establish(target, tcp, start.elapsed(), offer_h2).await
    }

    /// Opens an HTTP/1 connection to `target` at `addr`, an address the
    /// caller already resolved and checked: no name is resolved here, so a
    /// resolver cannot swap the address after the check. TLS SNI and
    /// certificate verification still go by `target`'s name; only ALPN
    /// `http/1.1` is offered. The socket's peer address is checked to be
    /// `addr` before anything is written. Refused for a target that the
    /// upstream setting sends through a proxy: this is always a direct
    /// connection.
    pub async fn connect_addr(
        &self,
        target: &Target,
        addr: SocketAddr,
    ) -> Result<Connection, NetError> {
        let cfg = &self.inner.config;
        if let Some(hop) = self.route(target)? {
            return Err(NetError::Refused(format!(
                "{target} is reached through the upstream proxy {}, not directly",
                hop.addr.label()
            )));
        }
        noted(
            cfg.connect.check_resolved(&target.host, addr),
            cfg.probe.as_ref(),
        )?;
        let start = Instant::now();
        let tcp = tokio::time::timeout(
            cfg.connect_timeout,
            connect_tcp_addr(addr, cfg.probe.as_ref()),
        )
        .await
        .map_err(|_| NetError::Timeout("connecting"))??;
        let mut conn = self.establish(target, tcp, start.elapsed(), false).await?;
        conn.generation = self.upstream_generation();
        Ok(conn)
    }

    /// TLS (for HTTPS) and protocol selection over an open byte stream to
    /// the target.
    async fn establish<S: Io + 'static>(
        &self,
        target: &Target,
        tcp: S,
        connect: Duration,
        offer_h2: bool,
    ) -> Result<Connection, NetError> {
        let cfg = &self.inner.config;
        if target.scheme == Scheme::Http {
            return Ok(Connection {
                target: target.clone(),
                wire: Wire::H1(BufConn::new(Box::new(tcp), Some(cfg.read_timeout))),
                tls: None,
                fresh_timings: Some((connect, None)),
                reusable: true,
                config: cfg.clone(),
                via: None,
                absolute: None,
                trial: None,
                generation: 0,
            });
        }
        let sni = target.sni().to_owned();
        let name = ServerName::try_from(sni.clone())
            .map_err(|_| NetError::InvalidServerName(sni.clone()))?;
        let tls_cfg = if offer_h2 {
            &self.inner.tls_h2
        } else {
            &self.inner.tls_h1
        };
        let tls_start = Instant::now();
        let stream = tokio::time::timeout(
            cfg.connect_timeout,
            TlsConnector::from(tls_cfg.clone()).connect(name.clone(), tcp),
        )
        .await
        .map_err(|_| NetError::Timeout("in TLS handshake"))?
        .map_err(|source| NetError::Tls {
            host: sni.clone(),
            source,
        })?;
        let tls_time = tls_start.elapsed();
        let state = stream.get_ref().1;
        let mut info = TlsInfo::from_common(state, Some(sni));
        info.cert_error = self
            .inner
            .cert_check
            .as_ref()
            .and_then(|check| check.complaint(state, &name));
        let is_h2 = offer_h2 && info.alpn.as_deref() == Some("h2");
        let io: BoxIo = Box::new(stream);
        let wire = if is_h2 {
            let (sender, conn) = h2::client::Builder::new()
                .enable_push(false)
                // As for an HTTP/1 head; the library's default is 16 MiB.
                .max_header_list_size(u32::try_from(cfg.max_head).unwrap_or(u32::MAX))
                .handshake::<_, Bytes>(io)
                .await?;
            tokio::spawn(async move {
                match crate::contain::contained_task(conn).await {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => tracing::debug!(error = %e, "upstream h2 connection ended"),
                    Err(why) => tracing::error!(panic = %why, "upstream h2 connection failed"),
                }
            });
            Wire::H2(sender)
        } else {
            Wire::H1(BufConn::new(io, Some(cfg.read_timeout)))
        };
        Ok(Connection {
            target: target.clone(),
            wire,
            tls: Some(info),
            fresh_timings: Some((connect, Some(tls_time))),
            reusable: true,
            config: cfg.clone(),
            via: None,
            absolute: None,
            trial: None,
            generation: 0,
        })
    }

    /// Connects to `target` and sends `request` (see the module docs for the
    /// HTTP/1 vs HTTP/2 rules).
    pub async fn send(
        &self,
        target: &Target,
        request: &HttpMessage,
        opts: &SendOptions,
    ) -> Result<Exchange, NetError> {
        let start = Instant::now();
        let work = async {
            let mut conn = self
                .connect_for(target, request, h2conv::is_h2(request))
                .await?;
            conn.send_inner(request, opts).await
        };
        let mut exchange = match &opts.cancel {
            Some(token) => tokio::select! {
                _ = token.cancelled() => return Err(NetError::Cancelled),
                r = work => r?,
            },
            None => work.await?,
        };
        exchange.timings.total = start.elapsed();
        Ok(exchange)
    }
}

/// What opening a connection through a proxy says about the proxy itself;
/// `None`: nothing. One that reports a target it cannot reach works.
fn proxy_works<T>(opened: &Result<T, NetError>) -> Option<bool> {
    match opened {
        Err(NetError::UpstreamProxy { why, .. }) => match **why {
            super::ProxyFailure::Socks(_) | super::ProxyFailure::Status(_) => Some(true),
            super::ProxyFailure::TargetName => None,
            _ => Some(false),
        },
        // Refused here, before the proxy was asked.
        Err(NetError::Refused(_)) => None,
        _ => Some(true),
    }
}

/// What `policy` says about reaching `target` through `hop`: its address
/// checks need the address, which the proxy finds out for itself. An IP
/// literal is checked; a name is refused unless the user accepted names
/// going unchecked. Without a check to run, any target may.
fn check_through_proxy(
    policy: &ConnectPolicy,
    target: &Target,
    hop: &Hop,
    allow_unchecked: bool,
) -> Result<(), NetError> {
    if policy.is_loopback_only() {
        return Err(refused(&target.host, "not through an upstream proxy"));
    }
    if policy.guard().is_none() {
        return Ok(());
    }
    match target.host.parse::<IpAddr>() {
        Ok(ip) => policy.check_resolved(&target.host, SocketAddr::new(ip, target.port)),
        Err(_) if allow_unchecked => Ok(()),
        Err(_) => Err(unchecked_name(&target.host, &hop.addr.label())),
    }
}

/// The refusal of a name whose address HEXE would have checked.
pub(crate) fn unchecked_name(host: &str, proxy: &str) -> NetError {
    NetError::Refused(format!(
        "{host}: the upstream proxy {proxy} resolves this name, so HEXE cannot check that it does \
         not lead to an internal address · to accept that, turn on Settings › Upstream proxy › \
         Allow unchecked names"
    ))
}

/// Notes a policy refusal in `probe`.
fn noted<T>(r: Result<T, NetError>, probe: Option<&DialProbe>) -> Result<T, NetError> {
    if let (Err(e @ NetError::Refused(_)), Some(p)) = (&r, probe) {
        p.note_refusal(e);
    }
    r
}

async fn connect_tcp(
    target: &Target,
    policy: &ConnectPolicy,
    probe: Option<&DialProbe>,
) -> Result<TcpStream, NetError> {
    if let Some(ip) = policy.check_host(&target.host)? {
        // Never resolved: dial the literal, then check the peer again.
        let addr = SocketAddr::new(ip, target.port);
        policy.check_resolved(&target.host, addr)?;
        let s = connect_tcp_addr(addr, probe).await?;
        let peer = s.peer_addr().map_err(NetError::Io)?;
        policy.check_resolved(&target.host, peer)?;
        return Ok(s);
    }
    if let Some(p) = probe {
        p.note_resolve(&target.host);
    }
    let addrs: Vec<_> = tokio::net::lookup_host((target.host.as_str(), target.port))
        .await
        .map_err(|source| NetError::Resolve {
            host: target.host.clone(),
            source,
        })?
        .collect();
    let guarded = matches!(policy, ConnectPolicy::Guarded { .. });
    let mut last = None;
    let mut refusal = None;
    for addr in &addrs {
        // Every resolved address is checked before it is dialled (QA-1770).
        if let Err(e) = policy.check_resolved(&target.host, *addr) {
            refusal.get_or_insert(e);
            continue;
        }
        if let Some(p) = probe {
            p.note_dial(*addr);
        }
        match TcpStream::connect(addr).await {
            Ok(s) => {
                if guarded {
                    // The connected peer is checked again.
                    let peer = s.peer_addr().map_err(NetError::Io)?;
                    policy.check_resolved(&target.host, peer)?;
                }
                let _ = s.set_nodelay(true);
                return Ok(s);
            }
            Err(e) => last = Some(e),
        }
    }
    if last.is_none() {
        if let Some(e) = refusal {
            return Err(e);
        }
    }
    Err(match last {
        Some(source) => NetError::Connect {
            addr: format!("{}:{}", target.host, target.port),
            source,
        },
        None => NetError::NoAddresses(target.host.clone()),
    })
}

/// Connects to one already-resolved address and checks on the socket that
/// the peer is that address (the caller's address check then holds for the
/// connection itself).
async fn connect_tcp_addr(
    addr: SocketAddr,
    probe: Option<&DialProbe>,
) -> Result<TcpStream, NetError> {
    let connect_err = |source| NetError::Connect {
        addr: addr.to_string(),
        source,
    };
    if let Some(p) = probe {
        p.note_dial(addr);
    }
    let s = TcpStream::connect(addr).await.map_err(connect_err)?;
    let peer = s.peer_addr().map_err(connect_err)?;
    if peer.ip().to_canonical() != addr.ip().to_canonical() || peer.port() != addr.port() {
        return Err(connect_err(std::io::Error::other(format!(
            "connected to {peer}, not {addr}"
        ))));
    }
    let _ = s.set_nodelay(true);
    Ok(s)
}

impl Connection {
    /// The target this connection is open to.
    pub fn target(&self) -> &Target {
        &self.target
    }

    /// The negotiated wire protocol.
    pub fn protocol(&self) -> Protocol {
        match self.wire {
            Wire::H1(_) => Protocol::Http1,
            Wire::H2(_) => Protocol::Http2,
        }
    }

    /// Negotiated TLS parameters, for HTTPS.
    pub fn tls(&self) -> Option<&TlsInfo> {
        self.tls.as_ref()
    }

    /// False once the connection cannot carry another request (closed,
    /// `Connection: close`, read-until-close body, truncated body, upgrade).
    /// A connection opened before the upstream proxy setting changed is not
    /// used again either, nor one that would repeat a login the proxy refused.
    pub fn is_reusable(&self) -> bool {
        self.reusable
            && self.generation == self.config.upstream.generation()
            && self.repeats_refused_login().is_none()
    }

    /// The proxy, if every request carries a login that it refused.
    fn repeats_refused_login(&self) -> Option<&Hop> {
        self.absolute
            .as_ref()
            .and(self.via.as_ref())
            .filter(|hop| hop.is_refused())
    }

    /// Whether `request` can go over this connection as it is meant: an
    /// HTTP proxy passes on only ordinary requests, any other needs a
    /// tunnel ([`Client::connect_for`]).
    pub fn carries(&self, request: &HttpMessage) -> bool {
        self.absolute.is_none()
            || proxy_wire::can_forward(&h2conv::downgrade_request(request), &self.target)
    }

    /// The upstream proxy it goes through, as shown to the user.
    pub fn via(&self) -> Option<String> {
        self.via.as_ref().map(|h| h.addr.label())
    }

    /// The bytes of `request` (HTTP/1) for this connection: as they are, or
    /// in the form the proxy at its other end wants. These may hold the
    /// proxy's login: for the socket only.
    pub(crate) fn wire_bytes(&self, request: &HttpMessage) -> Result<WireBytes, NetError> {
        let Some(auth) = &self.absolute else {
            return Ok(WireBytes::AsIs(request.clone()));
        };
        if let Some(hop) = self.repeats_refused_login() {
            return Err(hop.failed(super::ProxyFailure::LoginRefused));
        }
        proxy_wire::absolute_form(request, &self.target, auth)
            .map(WireBytes::Absolute)
            .ok_or_else(|| {
                NetError::Refused("this request needs a tunnel through the upstream proxy".into())
            })
    }

    /// Fails if `head` is the upstream proxy asking for a login: that is
    /// not the target's answer, and is not shown as one. Any other answer
    /// means that the proxy took the login.
    pub(crate) fn check_answer(&mut self, head: &HttpMessage) -> Result<(), NetError> {
        match (&self.via, &self.absolute) {
            (Some(hop), Some(_)) if head.status_code() == Some(407) => {
                self.config.upstream.note(false);
                hop.refuse();
                Err(hop.refused_after_send(proxy_wire::login_failure(hop)))
            }
            _ => {
                if let Some(trial) = self.trial.take() {
                    trial.accept();
                }
                Ok(())
            }
        }
    }

    /// Connect and TLS durations, the first time they are asked for.
    pub(crate) fn take_fresh_timings(&mut self) -> (Option<Duration>, Option<Duration>) {
        match self.fresh_timings.take() {
            Some((c, t)) => (Some(c), t),
            None => (None, None),
        }
    }

    /// Sends one request over this connection.
    pub async fn send(
        &mut self,
        request: &HttpMessage,
        opts: &SendOptions,
    ) -> Result<Exchange, NetError> {
        let start = Instant::now();
        let work = self.send_inner(request, opts);
        let mut exchange = match &opts.cancel {
            Some(token) => tokio::select! {
                _ = token.cancelled() => return Err(NetError::Cancelled),
                r = work => r?,
            },
            None => work.await?,
        };
        exchange.timings.total = start.elapsed();
        Ok(exchange)
    }

    async fn send_inner(
        &mut self,
        request: &HttpMessage,
        opts: &SendOptions,
    ) -> Result<Exchange, NetError> {
        let start = Instant::now();
        let limit = opts
            .max_response_body
            .unwrap_or(self.config.max_response_body);
        let (connect, tls_time) = self.take_fresh_timings();
        let result = match &mut self.wire {
            Wire::H1(_) => self.send_h1(request, limit).await,
            Wire::H2(_) => self.send_h2(request, limit).await,
        };
        let mut exchange = match result {
            Ok(x) => x,
            Err(e) => {
                self.reusable = false;
                // Whatever became of it, the next one may try.
                self.trial = None;
                return Err(e);
            }
        };
        exchange.timings.connect = connect;
        exchange.timings.tls = tls_time;
        exchange.timings.total = start.elapsed();
        exchange.tls = self.tls.clone();
        exchange.via = self.via();
        Ok(exchange)
    }

    async fn send_h1(&mut self, request: &HttpMessage, limit: usize) -> Result<Exchange, NetError> {
        let request = h2conv::downgrade_request(request);
        let max_head = self.config.max_head;
        let bytes = self.wire_bytes(&request)?;
        let Wire::H1(conn) = &mut self.wire else {
            return Err(NetError::InvalidH2("not an HTTP/1 connection".into()));
        };
        // Not before: a login the proxy refused is not sent again.
        let sending = self.config.watch.begin(request.as_bytes());
        conn.write_all(&bytes).await.map_err(NetError::Io)?;
        let (exchange, keep) = recv_h1(conn, &request, max_head, limit).await?;
        self.check_answer(&exchange.response)
            .inspect_err(|_| sending.refused())?;
        if !keep {
            self.reusable = false;
        }
        Ok(exchange)
    }

    /// Primes a single-packet / last-byte race on this HTTP/1 connection:
    /// writes all of `request` except its final `hold` bytes and flushes, so
    /// only a short tail remains to be released at the synchronised moment.
    /// `hold` is clamped to `1..=len` (at least one byte is always withheld so
    /// the server cannot complete the request until [`finish_race`] releases
    /// it). HTTP/2 connections are not supported.
    ///
    /// [`finish_race`]: Connection::finish_race
    pub async fn prime_race(
        &mut self,
        request: &HttpMessage,
        hold: usize,
    ) -> Result<RaceTail, NetError> {
        let request = h2conv::downgrade_request(request);
        let bytes = self.wire_bytes(&request)?;
        let Wire::H1(conn) = &mut self.wire else {
            return Err(NetError::InvalidH2(
                "single-packet race needs an HTTP/1 connection".into(),
            ));
        };
        let len = bytes.len();
        if len == 0 {
            return Err(NetError::InvalidH2("empty request cannot be raced".into()));
        }
        let hold = hold.clamp(1, len);
        let split = len - hold;
        let sending = self.config.watch.begin(request.as_bytes());
        conn.write_unflushed(&bytes[..split])
            .await
            .map_err(NetError::Io)?;
        conn.flush().await.map_err(NetError::Io)?;
        Ok(RaceTail {
            request,
            bytes,
            split,
            sending,
        })
    }

    /// Releases the tail withheld by [`prime_race`], then reads the response.
    /// Call this for every primed connection as close together as possible
    /// (e.g. just after a shared [`tokio::sync::Barrier`]) so the requests
    /// complete on the server within a tight window.
    ///
    /// [`prime_race`]: Connection::prime_race
    pub async fn finish_race(
        &mut self,
        tail: RaceTail,
        limit: usize,
    ) -> Result<Exchange, NetError> {
        let start = Instant::now();
        let (connect, tls_time) = self.take_fresh_timings();
        let max_head = self.config.max_head;
        let Wire::H1(conn) = &mut self.wire else {
            return Err(NetError::InvalidH2(
                "single-packet race needs an HTTP/1 connection".into(),
            ));
        };
        conn.write_unflushed(&tail.bytes[tail.split..])
            .await
            .map_err(NetError::Io)?;
        conn.flush().await.map_err(NetError::Io)?;
        let (mut exchange, keep) = recv_h1(conn, &tail.request, max_head, limit).await?;
        self.check_answer(&exchange.response)
            .inspect_err(|_| tail.sending.refused())?;
        if !keep {
            self.reusable = false;
        }
        exchange.timings.connect = connect;
        exchange.timings.tls = tls_time;
        exchange.timings.total = start.elapsed();
        exchange.tls = self.tls.clone();
        exchange.via = self.via();
        Ok(exchange)
    }

    async fn send_h2(&mut self, request: &HttpMessage, limit: usize) -> Result<Exchange, NetError> {
        let Wire::H2(sender) = &self.wire else {
            return Err(NetError::InvalidH2("not an HTTP/2 connection".into()));
        };
        let (parts, body) =
            h2conv::request_parts(request, self.target.scheme, &self.target.authority())?;
        let _sending = self.config.watch.begin(request.as_bytes());
        let sent = Instant::now();
        let response =
            h2_round_trip(sender.clone(), parts, body, None, self.config.read_timeout).await?;
        let ttfb = sent.elapsed();
        let (parts, mut recv) = response.into_parts();
        let (body, complete) = h2_recv_limited(&mut recv, limit, self.config.read_timeout).await?;
        Ok(Exchange {
            request: request.clone(),
            response: h2conv::response_from_parts(&parts, &body),
            interim: Vec::new(),
            protocol: Protocol::Http2,
            timings: Timings {
                ttfb: Some(ttfb),
                ..Timings::default()
            },
            tls: None,
            via: None,
            response_truncated: !complete,
        })
    }
}

/// A request primed for a race by [`Connection::prime_race`]: the downgraded
/// request, its bytes on the wire and the offset at which the withheld tail
/// begins.
#[derive(Debug, Clone)]
pub struct RaceTail {
    request: HttpMessage,
    bytes: WireBytes,
    split: usize,
    /// Over once the race's answer was read.
    sending: Sending,
}

/// A request's bytes for the socket ([`Connection::wire_bytes`]); `Debug`
/// shows their number only.
#[derive(Clone)]
pub(crate) enum WireBytes {
    /// As stored.
    AsIs(HttpMessage),
    /// In absolute form, perhaps with the proxy's login; wiped on drop.
    Absolute(zeroize::Zeroizing<Vec<u8>>),
}

impl std::ops::Deref for WireBytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Self::AsIs(m) => m.as_bytes(),
            Self::Absolute(b) => b,
        }
    }
}

impl std::fmt::Debug for WireBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "WireBytes({})", self.len())
    }
}

/// Bounds for [`Connection::send_streaming`], all set by the caller.
#[derive(Debug, Clone, Default)]
pub struct StreamOptions {
    /// Cancels the send and every later read when triggered.
    pub cancel: Option<CancellationToken>,
    /// Bound on waiting for the whole response head after the request was
    /// written (`None`: the client's per-read `read_timeout`).
    pub head_timeout: Option<Duration>,
    /// Bound on each idle read of the body (`None`: the client's
    /// `read_timeout`).
    pub idle_timeout: Option<Duration>,
    /// Overrides [`ClientConfig::max_head`].
    pub max_head: Option<usize>,
    /// Most payload (de-chunked) body bytes; one more is
    /// [`NetError::BodyTooLarge`]. Overrides
    /// [`ClientConfig::max_response_body`].
    pub max_body: Option<usize>,
}

/// A response read as it arrives: the head at once, then the de-chunked body
/// piece by piece ([`ResponseStream::next_data`]). Owns the connection;
/// dropping it closes the socket.
#[derive(Debug)]
pub struct ResponseStream {
    conn: Connection,
    request_close: bool,
    head: HttpMessage,
    interim: Vec<HttpMessage>,
    framing: Framing,
    reader: BodyReader,
    max_body: usize,
    received: usize,
    cancel: Option<CancellationToken>,
    failed: bool,
}

impl Connection {
    /// Writes `request` (HTTP/1 only; an HTTP/2 start-line is downgraded) and
    /// returns once the final response head arrived. The body is then read
    /// with [`ResponseStream::next_data`] under `opts`' idle timeout, body cap
    /// and cancel token. Every await is cancel-safe: dropping the future or
    /// the stream drops the connection, and nothing read is replayed.
    pub async fn send_streaming(
        mut self,
        request: &HttpMessage,
        opts: &StreamOptions,
    ) -> Result<ResponseStream, NetError> {
        let request = h2conv::downgrade_request(request);
        let max_head = opts.max_head.unwrap_or(self.config.max_head);
        let idle = opts.idle_timeout.unwrap_or(self.config.read_timeout);
        let head_timeout = opts.head_timeout;
        let bytes = self.wire_bytes(&request)?;
        let Wire::H1(conn) = &mut self.wire else {
            return Err(NetError::InvalidH2(
                "streaming needs an HTTP/1 connection".into(),
            ));
        };
        let method = request.method().unwrap_or(b"GET").to_vec();
        let work = async {
            conn.write_all(&bytes).await.map_err(NetError::Io)?;
            match head_timeout {
                Some(limit) => {
                    conn.set_read_timeout(None);
                    tokio::time::timeout(limit, read_h1_response_head(conn, &method, max_head))
                        .await
                        .map_err(|_| NetError::Timeout("waiting for response"))?
                }
                None => read_h1_response_head(conn, &method, max_head).await,
            }
            .map_err(NetError::from)
        };
        let head = match &opts.cancel {
            Some(token) => tokio::select! {
                _ = token.cancelled() => return Err(NetError::Cancelled),
                r = work => r?,
            },
            None => work.await?,
        };
        conn.set_read_timeout(Some(idle));
        self.check_answer(&head.head)?;
        let _ = self.take_fresh_timings();
        Ok(ResponseStream {
            request_close: h1::wants_close(&request),
            reader: BodyReader::new(head.framing, max_head),
            framing: head.framing,
            head: head.head,
            interim: head.interim,
            max_body: opts.max_body.unwrap_or(self.config.max_response_body),
            received: 0,
            cancel: opts.cancel.clone(),
            failed: false,
            conn: self,
        })
    }
}

impl ResponseStream {
    /// The final response head (status line, headers, blank line).
    pub fn head(&self) -> &HttpMessage {
        &self.head
    }

    /// Interim `1xx` responses received before the final one.
    pub fn interim(&self) -> &[HttpMessage] {
        &self.interim
    }

    /// The response status code.
    pub fn status(&self) -> Option<u16> {
        self.head.status_code()
    }

    /// Payload bytes yielded so far.
    pub fn received(&self) -> usize {
        self.received
    }

    /// True once the whole body was read.
    pub fn is_done(&self) -> bool {
        self.reader.is_done()
    }

    /// The connection this stream reads from.
    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    /// The next non-empty piece of de-chunked payload as it arrives, or
    /// `None` at the end of the body. Errors: idle timeout
    /// ([`NetError::is_timeout`]), [`NetError::BodyTooLarge`] past the cap,
    /// [`NetError::Cancelled`], or a framing error (an early close is
    /// [`FrameError::UnexpectedEof`](super::FrameError::UnexpectedEof)).
    /// Cancel-safe.
    pub async fn next_data(&mut self) -> Result<Option<Bytes>, NetError> {
        if self.failed {
            return Err(NetError::NoResponse);
        }
        loop {
            let Wire::H1(conn) = &mut self.conn.wire else {
                return Err(NetError::InvalidH2("not an HTTP/1 connection".into()));
            };
            let next = match &self.cancel {
                Some(token) => tokio::select! {
                    _ = token.cancelled() => Err(NetError::Cancelled),
                    r = self.reader.next(conn) => r.map_err(NetError::from),
                },
                None => self.reader.next(conn).await.map_err(NetError::from),
            };
            let piece = match next {
                Ok(Some(piece)) => piece,
                Ok(None) => return Ok(None),
                Err(e) => {
                    self.failed = true;
                    self.conn.reusable = false;
                    return Err(e);
                }
            };
            if piece.data.is_empty() {
                continue;
            }
            if piece.data.len() > self.max_body.saturating_sub(self.received) {
                self.failed = true;
                self.conn.reusable = false;
                return Err(NetError::BodyTooLarge {
                    limit: self.max_body,
                });
            }
            self.received += piece.data.len();
            return Ok(Some(piece.data));
        }
    }

    /// The connection back for another request, when the body was read to
    /// its end, neither side asked to close and the peer sent nothing past
    /// the body (bytes already buffered would be read as the next response:
    /// a desync, so such a connection is closed instead).
    pub fn into_connection(self) -> Option<Connection> {
        let mut conn = self.conn;
        let clean = match &mut conn.wire {
            Wire::H1(c) => {
                c.set_read_timeout(Some(conn.config.read_timeout));
                c.buffer().is_empty()
            }
            _ => false,
        };
        let keep = clean
            && !self.failed
            && self.reader.is_done()
            && self.framing != Framing::UntilClose
            && !self.request_close
            && !h1::wants_close(&self.head)
            && conn.reusable;
        keep.then_some(conn)
    }
}

/// Reads one HTTP/1 response off `conn` after the request bytes were written.
/// Returns the [`Exchange`] (with only `ttfb` filled — the caller owns the
/// connect/TLS/total timings) and whether the connection may carry another
/// request.
async fn recv_h1(
    conn: &mut BufConn<BoxIo>,
    request: &HttpMessage,
    max_head: usize,
    limit: usize,
) -> Result<(Exchange, bool), NetError> {
    let method = request.method().unwrap_or(b"GET").to_vec();
    let head = read_h1_response_head(conn, &method, max_head).await?;
    let mut reader = BodyReader::new(head.framing, max_head);
    let body = h1::read_body_limited(conn, &mut reader, limit).await?;
    let truncated = !body.complete;
    let mut raw = BytesMut::from(head.head.as_bytes());
    raw.extend_from_slice(&body.raw);
    let response = HttpMessage::response(raw.freeze());
    let keep = !(truncated
        || head.framing == Framing::UntilClose
        || h1::wants_close(request)
        || h1::wants_close(&response)
        || response.status_code() == Some(101));
    let exchange = Exchange {
        request: request.clone(),
        response,
        interim: head.interim,
        protocol: Protocol::Http1,
        timings: Timings {
            ttfb: Some(head.ttfb),
            ..Timings::default()
        },
        tls: None,
        via: None,
        response_truncated: truncated,
    };
    Ok((exchange, keep))
}

/// Why no response head could be read, and what the server had sent of it.
#[derive(Debug)]
pub(crate) struct HeadError {
    pub error: NetError,
    /// The bytes received, interim `1xx` heads included. Empty: nothing
    /// arrived at all.
    pub received: Bytes,
}

impl HeadError {
    /// `error`, before anything of an answer arrived.
    pub fn silent(error: NetError) -> Self {
        Self {
            error,
            received: Bytes::new(),
        }
    }
}

impl From<HeadError> for NetError {
    fn from(e: HeadError) -> Self {
        e.error
    }
}

/// Reads a final response head (skipping and collecting interim `1xx`
/// responses other than `101`), validating it as HTTP/1.
pub(crate) async fn read_h1_response_head(
    conn: &mut BufConn<BoxIo>,
    request_method: &[u8],
    max_head: usize,
) -> Result<H1ResponseHead, HeadError> {
    let mut consumed = BytesMut::new();
    match response_head(conn, request_method, max_head, &mut consumed).await {
        Ok(head) => Ok(head),
        Err(error) => {
            consumed.extend_from_slice(conn.buffer());
            Err(HeadError {
                error,
                received: consumed.freeze(),
            })
        }
    }
}

/// [`read_h1_response_head`]; every head taken off `conn` is copied to
/// `consumed`.
async fn response_head(
    conn: &mut BufConn<BoxIo>,
    request_method: &[u8],
    max_head: usize,
    consumed: &mut BytesMut,
) -> Result<H1ResponseHead, NetError> {
    let sent = Instant::now();
    if conn.buffer().is_empty() {
        match conn.fill().await {
            Ok(0) => return Err(NetError::NoResponse),
            Ok(_) => {}
            Err(e) => return Err(NetError::Frame(e.into())),
        }
    }
    let ttfb = sent.elapsed();
    let mut interim = Vec::new();
    // Interim heads count against `max_head` together: a peer sending an
    // endless run of `100 Continue` must not grow `interim` without bound.
    let mut interim_bytes = 0usize;
    loop {
        let head = match h1::read_head(conn, max_head, false).await {
            Err(h1::FrameError::Closed) => return Err(NetError::NoResponse),
            r => r?,
        };
        consumed.extend_from_slice(&head);
        let msg = HttpMessage::response(head);
        h1::validate_response_head(&msg)?;
        let status = msg.status_code().unwrap_or(0);
        if (100..200).contains(&status) && status != 101 {
            interim_bytes = interim_bytes.saturating_add(msg.as_bytes().len());
            if interim_bytes > max_head {
                return Err(NetError::Frame(h1::FrameError::HeadTooLarge {
                    limit: max_head,
                }));
            }
            interim.push(msg);
            continue;
        }
        let framing = h1::response_framing(&msg, request_method)?;
        return Ok(H1ResponseHead {
            head: msg,
            framing,
            interim,
            ttfb,
        });
    }
}

/// Sends HTTP/2 request parts + body and waits for the response head.
pub(crate) async fn h2_round_trip(
    sender: SendRequest<Bytes>,
    parts: http::Request<()>,
    body: Bytes,
    trailers: Option<http::HeaderMap>,
    read_timeout: Duration,
) -> Result<http::Response<RecvStream>, NetError> {
    let mut sender = sender.ready().await?;
    let ends = body.is_empty() && trailers.is_none();
    let (response, mut stream) = sender.send_request(parts, ends)?;
    if !ends {
        h2_send_end(&mut stream, body, trailers).await?;
    }
    tokio::time::timeout(read_timeout, response)
        .await
        .map_err(|_| NetError::Timeout("waiting for response"))?
        .map_err(NetError::H2)
}

/// Sends `data` on an HTTP/2 stream, respecting flow control.
pub(crate) async fn h2_send_all(
    stream: &mut SendStream<Bytes>,
    mut data: Bytes,
    end_of_stream: bool,
) -> Result<(), h2::Error> {
    if data.is_empty() {
        if end_of_stream {
            stream.send_data(Bytes::new(), true)?;
        }
        return Ok(());
    }
    while !data.is_empty() {
        stream.reserve_capacity(data.len());
        let cap = match poll_fn(|cx| stream.poll_capacity(cx)).await {
            Some(Ok(cap)) => cap,
            Some(Err(e)) => return Err(e),
            None => return Err(h2::Error::from(h2::Reason::CANCEL)),
        };
        if cap == 0 {
            continue;
        }
        let chunk = data.split_to(cap.min(data.len()));
        stream.send_data(chunk, end_of_stream && data.is_empty())?;
    }
    Ok(())
}

/// Sends the rest of a message's body and ends the stream, with `trailers`
/// if there are any.
pub(crate) async fn h2_send_end(
    stream: &mut SendStream<Bytes>,
    data: Bytes,
    trailers: Option<http::HeaderMap>,
) -> Result<(), h2::Error> {
    h2_send_all(stream, data, trailers.is_none()).await?;
    match trailers {
        Some(t) => stream.send_trailers(t),
        None => Ok(()),
    }
}

/// The trailers after a body that was read to its end.
pub(crate) async fn h2_trailers(
    recv: &mut RecvStream,
    read_timeout: Duration,
) -> Result<Option<http::HeaderMap>, NetError> {
    let trailers = tokio::time::timeout(read_timeout, recv.trailers())
        .await
        .map_err(|_| NetError::Timeout("reading trailers"))??;
    Ok(trailers.filter(|t| !t.is_empty()))
}

/// Receives an HTTP/2 body up to `limit` bytes; returns `(body, complete)`.
pub(crate) async fn h2_recv_limited(
    recv: &mut RecvStream,
    limit: usize,
    read_timeout: Duration,
) -> Result<(Bytes, bool), NetError> {
    let mut out = BytesMut::new();
    let complete = h2_recv_into(recv, |n| n <= limit, read_timeout, &mut out).await?;
    Ok((out.freeze(), complete))
}

/// [`h2_recv_limited`] into `out`, which keeps what was received when this
/// fails; the value says whether the body is complete.
pub(crate) async fn h2_recv_into(
    recv: &mut RecvStream,
    mut fits: impl FnMut(usize) -> bool,
    read_timeout: Duration,
    out: &mut BytesMut,
) -> Result<bool, NetError> {
    loop {
        let next = tokio::time::timeout(read_timeout, recv.data())
            .await
            .map_err(|_| NetError::Timeout("reading body"))?;
        match next {
            None => return Ok(true),
            Some(chunk) => {
                let chunk = chunk?;
                let _ = recv.flow_control().release_capacity(chunk.len());
                out.extend_from_slice(&chunk);
                if !fits(out.len()) && !recv.is_end_stream() {
                    return Ok(false);
                }
            }
        }
    }
}
