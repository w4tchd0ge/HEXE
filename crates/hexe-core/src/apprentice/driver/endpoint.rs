//! The model endpoint (`[apprentice] endpoint`, design note §3).
//!
//! A base URL: scheme `http` or `https`, a host, an optional port and an
//! optional path prefix. Userinfo, a query, a fragment and any other scheme are
//! refused at parse time; so is anything over [`MAX_ENDPOINT_LEN`].
//!
//! **Loopback is decided from the literal text of the host** (§3.2) and checked
//! again when connecting:
//!
//! | host | [`HostClass`] |
//! |---|---|
//! | IPv4 literal in `127.0.0.0/8` | `Loopback` |
//! | `[::1]`, or `[::ffff:127.x.y.z]` after `to_canonical()` | `Loopback` |
//! | `localhost` (any case, optional trailing dot) | `LocalhostName` (resolved and re-checked) |
//! | `0.0.0.0`, `[::]`, any other IP literal | `Remote` |
//! | any other name, incl. `foo.localhost`, `2130706433`, `0x7f.1` | `Remote` |
//!
//! [`resolve_checked`] turns an endpoint into the one [`SocketAddr`] the
//! driver connects to: `localhost` is resolved through a [`Resolver`] and
//! **every** returned address must be loopback, so a hosts-file or DNS answer
//! cannot rebind it; the driver then connects to the checked address, never
//! to the name. The endpoint may not be HEXE's own proxy listener or the MCP
//! server ([`OwnListener`], compared as IP and port). A remote endpoint needs
//! [`Policy::allow_remote`]; plain `http` to a remote host additionally needs
//! [`Policy::allow_remote_plaintext`] (§3.4, §13 answer 1), off by default.
//!
//! Pure except the [`Resolver`] trait.

use std::future::Future;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use crate::net::{Scheme, Target};

/// Longest accepted endpoint text.
pub const MAX_ENDPOINT_LEN: usize = 2 * 1024;

/// The path the driver posts to, appended to the endpoint's prefix.
pub const CHAT_PATH: &str = "/chat/completions";

/// Longest host name (RFC 1035 presentation form).
const MAX_HOST_NAME: usize = 253;

/// Why an endpoint text was refused at load.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum EndpointError {
    /// Longer than [`MAX_ENDPOINT_LEN`].
    #[error("the endpoint is longer than {MAX_ENDPOINT_LEN} bytes")]
    TooLong,
    /// Whitespace, a control character or a non-ASCII character.
    #[error("the endpoint contains whitespace, a control character or a non-ASCII character")]
    BadCharacter,
    /// No `scheme://`.
    #[error("the endpoint needs a scheme (http:// or https://)")]
    NoScheme,
    /// A scheme other than `http`/`https`.
    #[error("only http and https endpoints are supported")]
    Scheme,
    /// `user:pass@` in the authority.
    #[error("the endpoint may not contain a user name or password")]
    UserInfo,
    /// A `?query`.
    #[error("the endpoint may not contain a query")]
    Query,
    /// A `#fragment`.
    #[error("the endpoint may not contain a fragment")]
    Fragment,
    /// No host.
    #[error("the endpoint has no host")]
    NoHost,
    /// A host that is neither an IP literal nor a valid name.
    #[error("the endpoint host is not a valid name or IP address")]
    BadHost,
    /// A port that is not 1 to 65535.
    #[error("the endpoint port is not a number from 1 to 65535")]
    BadPort,
    /// A path with characters outside the URL path set, a bad `%` escape or
    /// a `.`/`..` segment.
    #[error("the endpoint path is not a plain URL path")]
    BadPath,
}

/// The endpoint's host as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Host {
    /// An IP literal (IPv6 written in brackets).
    Ip(IpAddr),
    /// A DNS name, lowercased (a trailing dot kept as written).
    Name(String),
}

/// Where the endpoint is, by the literal host text (§3.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostClass {
    /// A loopback IP literal.
    Loopback,
    /// `localhost`: loopback, re-checked on every resolve.
    LocalhostName,
    /// Anything else.
    Remote,
}

impl HostClass {
    /// True for [`Loopback`](Self::Loopback) and
    /// [`LocalhostName`](Self::LocalhostName).
    pub const fn is_loopback(self) -> bool {
        matches!(self, Self::Loopback | Self::LocalhostName)
    }
}

/// A parsed model endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    scheme: Scheme,
    host: Host,
    port: u16,
    prefix: String,
}

impl Endpoint {
    /// Parses an endpoint base URL (see the module docs for what is refused).
    pub fn parse(text: &str) -> Result<Self, EndpointError> {
        if text.len() > MAX_ENDPOINT_LEN {
            return Err(EndpointError::TooLong);
        }
        if text
            .bytes()
            .any(|b| !b.is_ascii() || b.is_ascii_control() || b == b' ')
        {
            return Err(EndpointError::BadCharacter);
        }
        let (scheme, rest) = text.split_once("://").ok_or(EndpointError::NoScheme)?;
        let scheme = Scheme::from_bytes(scheme.as_bytes()).ok_or(EndpointError::Scheme)?;
        if rest.contains('#') {
            return Err(EndpointError::Fragment);
        }
        if rest.contains('?') {
            return Err(EndpointError::Query);
        }
        let (authority, path) = match rest.find('/') {
            Some(i) => (rest.get(..i).unwrap_or(""), rest.get(i..).unwrap_or("")),
            None => (rest, ""),
        };
        if authority.contains('@') {
            return Err(EndpointError::UserInfo);
        }
        let (host, port) = split_host_port(authority, scheme.default_port())?;
        let prefix = parse_prefix(path)?;
        Ok(Self {
            scheme,
            host,
            port,
            prefix,
        })
    }

    /// `http` or `https`.
    pub fn scheme(&self) -> Scheme {
        self.scheme
    }

    /// The host as written.
    pub fn host(&self) -> &Host {
        &self.host
    }

    /// The TCP port (the scheme's default when none was written).
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The path prefix without a trailing slash (`""` or `/v1`).
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    /// The request path: the prefix plus [`CHAT_PATH`].
    pub fn chat_path(&self) -> String {
        format!("{}{CHAT_PATH}", self.prefix)
    }

    /// The host as text (IPv6 without brackets), as a [`Target`] wants it.
    pub fn host_text(&self) -> String {
        match &self.host {
            Host::Ip(ip) => ip.to_string(),
            Host::Name(n) => n.clone(),
        }
    }

    /// `host:port` for messages (IPv6 bracketed, the port always shown).
    pub fn label(&self) -> String {
        match &self.host {
            Host::Ip(IpAddr::V6(ip)) => format!("[{ip}]:{}", self.port),
            _ => format!("{}:{}", self.host_text(), self.port),
        }
    }

    /// The class of the literal host (§3.2).
    pub fn class(&self) -> HostClass {
        match &self.host {
            Host::Ip(ip) if is_loopback_ip(*ip) => HostClass::Loopback,
            Host::Ip(_) => HostClass::Remote,
            Host::Name(n) if n == "localhost" || n == "localhost." => HostClass::LocalhostName,
            Host::Name(_) => HostClass::Remote,
        }
    }

    /// Plain `http` to a host that is not loopback: the traffic is
    /// unencrypted on the network (needs [`Policy::allow_remote_plaintext`]).
    pub fn is_remote_plaintext(&self) -> bool {
        self.scheme == Scheme::Http && self.class() == HostClass::Remote
    }

    /// The [`Target`] for the client: TLS SNI and verification go by the
    /// written host, while the socket goes to the checked address.
    pub fn target(&self) -> Target {
        Target::new(self.scheme, self.host_text(), self.port)
    }
}

/// Splits `host[:port]` (IPv6 in brackets).
fn split_host_port(authority: &str, default_port: u16) -> Result<(Host, u16), EndpointError> {
    if authority.is_empty() {
        return Err(EndpointError::NoHost);
    }
    let (host_text, port_text) = if let Some(rest) = authority.strip_prefix('[') {
        let (inner, after) = rest.split_once(']').ok_or(EndpointError::BadHost)?;
        let port = match after {
            "" => None,
            p => Some(p.strip_prefix(':').ok_or(EndpointError::BadHost)?),
        };
        let ip: Ipv6Addr = inner.parse().map_err(|_| EndpointError::BadHost)?;
        return Ok((Host::Ip(IpAddr::V6(ip)), parse_port(port, default_port)?));
    } else {
        match authority.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (authority, None),
        }
    };
    if host_text.is_empty() {
        return Err(EndpointError::NoHost);
    }
    let port = parse_port(port_text, default_port)?;
    // Only the strict dotted-quad form is an IPv4 literal; `2130706433`,
    // `0x7f.1` and `127.1` stay names (and so remote).
    if let Ok(ip) = host_text.parse::<Ipv4Addr>() {
        return Ok((Host::Ip(IpAddr::V4(ip)), port));
    }
    let name = host_text.to_ascii_lowercase();
    if !valid_name(&name) {
        return Err(EndpointError::BadHost);
    }
    Ok((Host::Name(name), port))
}

fn parse_port(text: Option<&str>, default_port: u16) -> Result<u16, EndpointError> {
    match text {
        None => Ok(default_port),
        Some(p) if p.is_empty() || p.len() > 5 || !p.bytes().all(|b| b.is_ascii_digit()) => {
            Err(EndpointError::BadPort)
        }
        Some(p) => match p.parse::<u16>() {
            Ok(0) | Err(_) => Err(EndpointError::BadPort),
            Ok(n) => Ok(n),
        },
    }
}

/// Dot-separated labels of `[a-z0-9_-]`, an optional trailing dot.
fn valid_name(name: &str) -> bool {
    let body = name.strip_suffix('.').unwrap_or(name);
    !body.is_empty()
        && name.len() <= MAX_HOST_NAME
        && body.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
}

/// The path prefix: URL path characters only, valid `%XX`, no dot segments;
/// trailing slashes dropped.
fn parse_prefix(path: &str) -> Result<String, EndpointError> {
    let bytes = path.as_bytes();
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        match b {
            b'%' => {
                let hex = |j: usize| bytes.get(j).is_some_and(u8::is_ascii_hexdigit);
                if !(hex(i + 1) && hex(i + 2)) {
                    return Err(EndpointError::BadPath);
                }
                i += 3;
                continue;
            }
            b if b.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@/".contains(&b) => {}
            _ => return Err(EndpointError::BadPath),
        }
        i += 1;
    }
    if path.split('/').any(|seg| seg == "." || seg == "..") {
        return Err(EndpointError::BadPath);
    }
    Ok(path.trim_end_matches('/').to_owned())
}

/// Loopback after mapping `::ffff:a.b.c.d` to IPv4.
fn is_loopback_ip(ip: IpAddr) -> bool {
    ip.to_canonical().is_loopback()
}

// ---------------------------------------------------------------------------
// Policy
// ---------------------------------------------------------------------------

/// Which of HEXE's own listeners an endpoint collided with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnKind {
    /// The intercepting proxy listener.
    Proxy,
    /// The Apprentice MCP server.
    Mcp,
    /// The managed browser's listener (QA-1747).
    Browser,
}

/// One of HEXE's own listening addresses, which the endpoint may not be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OwnListener {
    /// The bound address (`0.0.0.0`/`::` matches every loopback address on
    /// that port).
    pub addr: SocketAddr,
    /// What listens there.
    pub kind: OwnKind,
}

/// What the caller allows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Policy {
    /// `[apprentice] allow_remote`: a non-loopback endpoint is allowed (over
    /// `https` unless [`allow_remote_plaintext`](Self::allow_remote_plaintext)).
    pub allow_remote: bool,
    /// `[apprentice] allow_remote_plaintext`: with `allow_remote`, plain
    /// `http` to a remote host is allowed too (the window then says
    /// `unencrypted`, see [`Endpoint::is_remote_plaintext`]). Off by default;
    /// has no effect without `allow_remote`.
    pub allow_remote_plaintext: bool,
    /// HEXE's own listeners (proxy, MCP).
    pub own: Vec<OwnListener>,
}

/// Why the driver will not talk to an endpoint.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Refusal {
    /// Not loopback and `allow_remote` is off.
    #[error(
        "model endpoint refused · {label} is not loopback · Settings › Apprentice › Allow remote"
    )]
    Remote {
        /// `host:port`.
        label: String,
    },
    /// Plain `http` to a remote host without `allow_remote_plaintext`.
    #[error(
        "model endpoint refused · plain http to {label} is not encrypted · use https, or Settings › Apprentice › Allow plain http"
    )]
    Plaintext {
        /// `host:port`.
        label: String,
    },
    /// The endpoint is one of HEXE's own listeners.
    #[error("{}", own_message(label, *kind))]
    OwnListener {
        /// `host:port`.
        label: String,
        /// Which listener.
        kind: OwnKind,
    },
    /// The name did not resolve.
    #[error("could not resolve {host} · {reason}")]
    Resolve {
        /// The host name.
        host: String,
        /// The resolver's reason.
        reason: String,
    },
    /// The name resolved to nothing.
    #[error("{host} resolved to no address")]
    NoAddresses {
        /// The host name.
        host: String,
    },
    /// `localhost` resolved to an address that is not loopback.
    #[error("model endpoint refused · localhost resolved to {addr}, which is not loopback")]
    Rebound {
        /// The offending address.
        addr: IpAddr,
    },
    /// The connected peer of a loopback endpoint is not loopback.
    #[error("model endpoint refused · connected to {peer}, which is not loopback")]
    PeerNotLoopback {
        /// The peer address.
        peer: SocketAddr,
    },
}

fn own_message(label: &str, kind: OwnKind) -> String {
    match kind {
        OwnKind::Proxy => format!(
            "model endpoint refused · {label} is HEXE's own proxy listener · llama.cpp also defaults to port 8080, start it on another port"
        ),
        OwnKind::Mcp => format!("model endpoint refused · {label} is HEXE's own MCP server"),
        OwnKind::Browser => {
            format!("model endpoint refused · {label} is HEXE's own browser listener")
        }
    }
}

/// True when `addr` is the listener `own` (same port; same IP, or `own` is a
/// wildcard bind and `addr` is this machine — loopback, unspecified or the
/// address of one of its interfaces, QA-1681 —, or `addr` is unspecified and
/// `own` is local: connecting to `0.0.0.0`/`::` reaches the local host).
fn is_own(own: SocketAddr, addr: SocketAddr) -> bool {
    crate::net::local::reaches_listener(own, addr)
}

fn check_own(ep: &Endpoint, policy: &Policy, addr: SocketAddr) -> Result<(), Refusal> {
    match policy.own.iter().find(|o| is_own(o.addr, addr)) {
        Some(o) => Err(Refusal::OwnListener {
            label: ep.label(),
            kind: o.kind,
        }),
        None => Ok(()),
    }
}

/// The checks that need no resolving: remote vs `allow_remote`, plaintext to a
/// remote host, and an IP literal that is one of HEXE's own listeners. Run at
/// start (config load) and again by [`resolve_checked`].
pub fn check(ep: &Endpoint, policy: &Policy) -> Result<(), Refusal> {
    if ep.class() == HostClass::Remote {
        if !policy.allow_remote {
            return Err(Refusal::Remote { label: ep.label() });
        }
        if ep.is_remote_plaintext() && !policy.allow_remote_plaintext {
            return Err(Refusal::Plaintext { label: ep.label() });
        }
    }
    if let Host::Ip(ip) = ep.host() {
        check_own(ep, policy, SocketAddr::new(*ip, ep.port()))?;
    }
    Ok(())
}

/// Resolves host names for [`resolve_checked`] (a trait so tests can stub it).
pub trait Resolver: Send + Sync {
    /// The addresses `host` resolves to, with `port` attached.
    fn resolve(
        &self,
        host: &str,
        port: u16,
    ) -> impl Future<Output = io::Result<Vec<SocketAddr>>> + Send;
}

/// The system resolver (`getaddrinfo` through tokio).
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemResolver;

impl Resolver for SystemResolver {
    async fn resolve(&self, host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
        Ok(tokio::net::lookup_host((host, port)).await?.collect())
    }
}

/// The address to connect to, every connection: [`check`], then for a name
/// resolve through `resolver`. For `localhost` **every** returned address must
/// be loopback; for every endpoint no address may be one of HEXE's own
/// listeners. Returns the first (checked) address.
pub async fn resolve_checked<R: Resolver>(
    ep: &Endpoint,
    policy: &Policy,
    resolver: &R,
) -> Result<SocketAddr, Refusal> {
    check(ep, policy)?;
    let name = match ep.host() {
        Host::Ip(ip) => return Ok(SocketAddr::new(*ip, ep.port())),
        Host::Name(n) => n,
    };
    let addrs = resolver
        .resolve(name, ep.port())
        .await
        .map_err(|e| Refusal::Resolve {
            host: name.clone(),
            reason: e.to_string(),
        })?;
    let first = *addrs
        .first()
        .ok_or_else(|| Refusal::NoAddresses { host: name.clone() })?;
    for addr in &addrs {
        if ep.class() == HostClass::LocalhostName && !is_loopback_ip(addr.ip()) {
            return Err(Refusal::Rebound { addr: addr.ip() });
        }
        // The resolver supplies the port it was asked for; compare with the
        // endpoint's port regardless of what came back.
        check_own(ep, policy, SocketAddr::new(addr.ip(), ep.port()))?;
    }
    Ok(SocketAddr::new(first.ip(), ep.port()))
}

/// After connecting: a loopback endpoint's peer must be loopback.
pub fn check_peer(ep: &Endpoint, peer: SocketAddr) -> Result<(), Refusal> {
    if ep.class().is_loopback() && !is_loopback_ip(peer.ip()) {
        return Err(Refusal::PeerNotLoopback { peer });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn ep(s: &str) -> Endpoint {
        Endpoint::parse(s).unwrap()
    }

    fn class(s: &str) -> HostClass {
        ep(s).class()
    }

    /// A resolver stub returning fixed addresses.
    struct Stub(Vec<IpAddr>);

    impl Resolver for Stub {
        async fn resolve(&self, _host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
            Ok(self.0.iter().map(|ip| SocketAddr::new(*ip, port)).collect())
        }
    }

    struct Failing;

    impl Resolver for Failing {
        async fn resolve(&self, _host: &str, _port: u16) -> io::Result<Vec<SocketAddr>> {
            Err(io::Error::new(io::ErrorKind::NotFound, "no such host"))
        }
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    fn block_on<F: Future>(f: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(f)
    }

    #[test]
    fn parses_the_accepted_shapes() {
        let e = ep("http://127.0.0.1:11434/v1");
        assert_eq!(e.scheme(), Scheme::Http);
        assert_eq!(e.host(), &Host::Ip(ip("127.0.0.1")));
        assert_eq!(e.port(), 11434);
        assert_eq!(e.prefix(), "/v1");
        assert_eq!(e.chat_path(), "/v1/chat/completions");
        assert_eq!(e.label(), "127.0.0.1:11434");

        let e = ep("HTTPS://API.Example.com");
        assert_eq!(e.scheme(), Scheme::Https);
        assert_eq!(e.host(), &Host::Name("api.example.com".into()));
        assert_eq!(e.port(), 443);
        assert_eq!(e.chat_path(), "/chat/completions");
        assert_eq!(e.label(), "api.example.com:443");

        let e = ep("http://[::1]:8000/");
        assert_eq!(e.prefix(), "");
        assert_eq!(e.label(), "[::1]:8000");
        assert_eq!(e.target().authority(), "[::1]:8000");

        assert_eq!(ep("http://localhost/api/v1//").prefix(), "/api/v1");
        assert_eq!(ep("http://h:80/a%2Fb").prefix(), "/a%2Fb");
    }

    #[test]
    fn refuses_the_rest() {
        use EndpointError as E;
        let cases: &[(&str, EndpointError)] = &[
            ("127.0.0.1:11434", E::NoScheme),
            ("ftp://127.0.0.1", E::Scheme),
            ("file:///etc/passwd", E::Scheme),
            ("unix://x", E::Scheme),
            ("http://user:pass@127.0.0.1", E::UserInfo),
            ("http://u@127.0.0.1", E::UserInfo),
            ("http://127.0.0.1/v1?x=1", E::Query),
            ("http://127.0.0.1/v1#top", E::Fragment),
            ("http://127.0.0.1?", E::Query),
            ("http://", E::NoHost),
            ("http:///v1", E::NoHost),
            ("http://:80", E::NoHost),
            ("http://127.0.0.1:", E::BadPort),
            ("http://127.0.0.1:0", E::BadPort),
            ("http://127.0.0.1:65536", E::BadPort),
            ("http://127.0.0.1:+80", E::BadPort),
            ("http://[::1", E::BadHost),
            ("http://[::1]x", E::BadHost),
            ("http://[fe80::1%eth0]", E::BadHost),
            ("http://[not-ip]", E::BadHost),
            ("http://a..b", E::BadHost),
            ("http://a!b", E::BadHost),
            ("http://h/a b", E::BadCharacter),
            ("http://h/\u{e9}", E::BadCharacter),
            ("http://h/\x1b[31m", E::BadCharacter),
            ("http://h/a\\b", E::BadPath),
            ("http://h/%zz", E::BadPath),
            ("http://h/%4", E::BadPath),
            ("http://h/v1/../admin", E::BadPath),
            ("http://h/./v1", E::BadPath),
        ];
        for (text, want) in cases {
            assert_eq!(Endpoint::parse(text).as_ref(), Err(want), "{text}");
        }
        let long = format!("http://h/{}", "a".repeat(MAX_ENDPOINT_LEN));
        assert_eq!(Endpoint::parse(&long), Err(E::TooLong));
        let ok = format!("http://h/{}", "a".repeat(MAX_ENDPOINT_LEN - 9));
        assert!(Endpoint::parse(&ok).is_ok());
    }

    #[test]
    fn classifies_by_literal_host() {
        use HostClass::*;
        for (text, want) in [
            ("http://127.0.0.1:1", Loopback),
            ("http://127.255.3.4", Loopback),
            ("http://[::1]:1", Loopback),
            ("http://[::ffff:127.0.0.1]:1", Loopback),
            ("http://[::ffff:127.9.9.9]", Loopback),
            ("http://localhost:1", LocalhostName),
            ("http://LocalHost.:1", LocalhostName),
            ("http://0.0.0.0:1", Remote),
            ("http://[::]:1", Remote),
            ("http://10.0.0.5:11434", Remote),
            ("http://192.168.1.2", Remote),
            ("http://[::ffff:10.0.0.1]", Remote),
            ("http://[fe80::1]", Remote),
            ("http://example.com", Remote),
            ("http://foo.localhost", Remote),
            ("http://localhost.localdomain", Remote),
            ("http://2130706433", Remote),
            ("http://0x7f.1", Remote),
            ("http://0x7f000001", Remote),
            ("http://127.1", Remote),
            ("http://0177.0.0.1", Remote),
            ("http://127.0.0.01", Remote),
        ] {
            assert_eq!(class(text), want, "{text}");
        }
        assert!(Loopback.is_loopback() && LocalhostName.is_loopback());
        assert!(!Remote.is_loopback());
    }

    #[test]
    fn remote_needs_allow_remote_and_https() {
        let deny = Policy::default();
        let allow = Policy {
            allow_remote: true,
            ..Policy::default()
        };
        let plain = Policy {
            allow_remote: true,
            allow_remote_plaintext: true,
            ..Policy::default()
        };
        for text in [
            "http://10.0.0.5:11434",
            "http://example.com",
            "http://0.0.0.0:1",
            "http://2130706433",
            "http://foo.localhost",
            "https://api.example.com",
        ] {
            assert!(
                matches!(check(&ep(text), &deny), Err(Refusal::Remote { .. })),
                "{text}"
            );
        }
        assert_eq!(
            check(&ep("https://api.example.com"), &deny)
                .unwrap_err()
                .to_string(),
            "model endpoint refused · api.example.com:443 is not loopback · Settings › Apprentice › Allow remote"
        );
        assert!(matches!(
            check(&ep("http://10.0.0.5:11434"), &allow),
            Err(Refusal::Plaintext { .. })
        ));
        assert!(check(&ep("https://api.example.com"), &allow).is_ok());
        assert!(check(&ep("http://127.0.0.1:11434"), &deny).is_ok());
        // `allow_remote_plaintext` (§13 answer 1) opens plain http to a remote
        // host, only together with `allow_remote`.
        assert!(check(&ep("http://10.0.0.5:11434"), &plain).is_ok());
        let plain_only = Policy {
            allow_remote_plaintext: true,
            ..Policy::default()
        };
        assert!(matches!(
            check(&ep("http://10.0.0.5:11434"), &plain_only),
            Err(Refusal::Remote { .. })
        ));
        assert!(ep("http://10.0.0.5").is_remote_plaintext());
        assert!(!ep("https://10.0.0.5").is_remote_plaintext());
        assert!(!ep("http://127.0.0.1").is_remote_plaintext());
        assert!(!ep("http://localhost").is_remote_plaintext());
        assert!(check(&ep("http://localhost:11434"), &deny).is_ok());
    }

    #[test]
    fn refuses_own_listeners() {
        let policy = Policy {
            allow_remote: false,
            allow_remote_plaintext: false,
            own: vec![
                OwnListener {
                    addr: "127.0.0.1:8080".parse().unwrap(),
                    kind: OwnKind::Proxy,
                },
                OwnListener {
                    addr: "127.0.0.1:8072".parse().unwrap(),
                    kind: OwnKind::Mcp,
                },
            ],
        };
        let r = check(&ep("http://127.0.0.1:8080/v1"), &policy).unwrap_err();
        assert!(matches!(
            r,
            Refusal::OwnListener {
                kind: OwnKind::Proxy,
                ..
            }
        ));
        assert!(r.to_string().contains("8080"), "{r}");
        assert!(matches!(
            check(&ep("http://127.0.0.1:8072"), &policy),
            Err(Refusal::OwnListener {
                kind: OwnKind::Mcp,
                ..
            })
        ));
        assert!(matches!(
            check(&ep("http://[::ffff:127.0.0.1]:8080"), &policy),
            Err(Refusal::OwnListener { .. })
        ));
        // Another loopback address or port is not the listener.
        assert!(check(&ep("http://127.0.0.2:8080"), &policy).is_ok());
        assert!(check(&ep("http://127.0.0.1:8081"), &policy).is_ok());

        // An unspecified endpoint address reaches the local host, so it is a
        // loopback listener on that port (literal, or a name resolving to it).
        let allow = Policy {
            allow_remote: true,
            allow_remote_plaintext: true,
            own: policy.own.clone(),
        };
        for text in [
            "http://0.0.0.0:8080",
            "https://0.0.0.0:8080",
            "http://[::]:8072",
        ] {
            assert!(
                matches!(check(&ep(text), &allow), Err(Refusal::OwnListener { .. })),
                "{text}"
            );
        }
        let r = block_on(resolve_checked(
            &ep("https://zero.example:8080"),
            &allow,
            &Stub(vec![ip("0.0.0.0")]),
        ));
        assert!(matches!(r, Err(Refusal::OwnListener { .. })), "{r:?}");
        assert!(check(&ep("http://0.0.0.0:8081"), &allow).is_ok());

        // A wildcard bind covers every loopback address on its port.
        let wild = Policy {
            allow_remote: false,
            allow_remote_plaintext: false,
            own: vec![OwnListener {
                addr: "0.0.0.0:8080".parse().unwrap(),
                kind: OwnKind::Proxy,
            }],
        };
        assert!(check(&ep("http://127.0.0.5:8080"), &wild).is_err());
        assert!(check(&ep("http://[::1]:8080"), &wild).is_err());
        assert!(check(&ep("http://127.0.0.5:8081"), &wild).is_ok());

        // QA-1681: a wildcard-bound proxy reached through this machine's own
        // LAN address (the kernel picks the route's source address; nothing
        // is sent) is HEXE's own listener too; a foreign address is not.
        let lan = std::net::UdpSocket::bind("0.0.0.0:0")
            .and_then(|u| u.connect("192.0.2.1:9").map(|()| u))
            .and_then(|u| u.local_addr())
            .ok()
            .map(|a| a.ip())
            .filter(|i| !i.is_loopback() && !i.is_unspecified());
        let wild_remote = Policy {
            allow_remote: true,
            allow_remote_plaintext: true,
            own: wild.own.clone(),
        };
        if let Some(lan) = lan {
            let text = match lan {
                IpAddr::V4(v4) => format!("http://{v4}:8080/v1"),
                IpAddr::V6(v6) => format!("http://[{v6}]:8080/v1"),
            };
            assert!(
                matches!(
                    check(&ep(&text), &wild_remote),
                    Err(Refusal::OwnListener { .. })
                ),
                "{text}"
            );
            let r = block_on(resolve_checked(
                &ep("https://me.example:8080"),
                &wild_remote,
                &Stub(vec![lan]),
            ));
            assert!(matches!(r, Err(Refusal::OwnListener { .. })), "{r:?}");
        }
        assert!(check(&ep("http://203.0.113.7:8080"), &wild_remote).is_ok());
        // The managed browser's listener is refused by name too (QA-1747).
        let browser = Policy {
            own: vec![OwnListener {
                addr: "127.0.0.1:41873".parse().unwrap(),
                kind: OwnKind::Browser,
            }],
            ..Policy::default()
        };
        let r = check(&ep("http://127.0.0.1:41873"), &browser).unwrap_err();
        assert!(r.to_string().contains("browser listener"), "{r}");

        // localhost: compared after resolving.
        let r = block_on(resolve_checked(
            &ep("http://localhost:8080"),
            &policy,
            &Stub(vec![ip("127.0.0.1")]),
        ));
        assert!(matches!(r, Err(Refusal::OwnListener { .. })), "{r:?}");
    }

    #[test]
    fn resolves_and_checks_localhost() {
        let policy = Policy::default();
        let e = ep("http://localhost:11434/v1");
        let addr = block_on(resolve_checked(
            &e,
            &policy,
            &Stub(vec![ip("127.0.0.1"), ip("::1")]),
        ))
        .unwrap();
        assert_eq!(addr, "127.0.0.1:11434".parse().unwrap());

        // Rebinding: one non-loopback answer refuses the whole name.
        let r = block_on(resolve_checked(
            &e,
            &policy,
            &Stub(vec![ip("127.0.0.1"), ip("10.0.0.5")]),
        ));
        assert_eq!(
            r,
            Err(Refusal::Rebound {
                addr: ip("10.0.0.5")
            })
        );
        let r = block_on(resolve_checked(&e, &policy, &Stub(vec![ip("0.0.0.0")])));
        assert!(matches!(r, Err(Refusal::Rebound { .. })));
        let r = block_on(resolve_checked(&e, &policy, &Stub(vec![])));
        assert!(matches!(r, Err(Refusal::NoAddresses { .. })));
        let r = block_on(resolve_checked(&e, &policy, &Failing));
        assert!(matches!(r, Err(Refusal::Resolve { .. })));
    }

    #[test]
    fn literals_never_consult_the_resolver_and_remote_names_never_resolve_by_default() {
        let policy = Policy::default();
        // An IP literal goes straight to its own address.
        let addr = block_on(resolve_checked(
            &ep("http://127.0.0.1:9"),
            &policy,
            &Stub(vec![ip("10.0.0.5")]),
        ))
        .unwrap();
        assert_eq!(addr, "127.0.0.1:9".parse().unwrap());
        // A name that resolves to loopback is still remote: refused before
        // the resolver is asked.
        let r = block_on(resolve_checked(
            &ep("http://loopback.example:9"),
            &policy,
            &Stub(vec![ip("127.0.0.1")]),
        ));
        assert!(matches!(r, Err(Refusal::Remote { .. })));
        // Allowed remote names resolve; own listeners still refused.
        let allow = Policy {
            allow_remote: true,
            allow_remote_plaintext: false,
            own: vec![OwnListener {
                addr: "127.0.0.1:443".parse().unwrap(),
                kind: OwnKind::Proxy,
            }],
        };
        let r = block_on(resolve_checked(
            &ep("https://sneaky.example"),
            &allow,
            &Stub(vec![ip("127.0.0.1")]),
        ));
        assert!(matches!(r, Err(Refusal::OwnListener { .. })));
        let addr = block_on(resolve_checked(
            &ep("https://api.example.com"),
            &allow,
            &Stub(vec![ip("203.0.113.7")]),
        ))
        .unwrap();
        assert_eq!(addr, "203.0.113.7:443".parse().unwrap());
    }

    #[test]
    fn peer_check() {
        let e = ep("http://localhost:1");
        assert!(check_peer(&e, "127.0.0.1:1".parse().unwrap()).is_ok());
        assert!(check_peer(&e, "[::1]:1".parse().unwrap()).is_ok());
        assert!(check_peer(&e, "10.0.0.1:1".parse().unwrap()).is_err());
        assert!(check_peer(&ep("https://a.example"), "10.0.0.1:1".parse().unwrap()).is_ok());
    }

    #[test]
    fn parse_never_panics_on_odd_text() {
        for text in [
            "",
            ":",
            "://",
            "http:",
            "http:/",
            "http://[",
            "http://[]",
            "http://]",
            "http://:",
            "http://[::1]:",
            "http://h:99999999999999999999",
            "http://h/%",
            "http://h/%%",
            "https://.",
            "http://-",
            "http://a.",
            "http://.a",
        ] {
            let _ = Endpoint::parse(text);
        }
        assert_eq!(class("http://a."), HostClass::Remote);
        assert!(Endpoint::parse("http://.").is_err());
    }
}
