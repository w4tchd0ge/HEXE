//! Network layer: the upstream HTTP client and the wire framing it shares
//! with the proxy.
//!
//! - [`h1`]: byte-exact HTTP/1.1 framing (heads, `Content-Length`, chunked,
//!   read-until-close). Requests go on the wire exactly as stored in
//!   [`HttpMessage`](crate::http::HttpMessage): header case, order,
//!   duplicates and odd framing are never normalised.
//! - [`h2conv`]: mapping between synthesised HTTP/2 message text and the
//!   `http`/`h2` types used for binary framing.
//! - [`tls`]: rustls configs on the `ring` provider.
//! - [`upstream`]: the proxy HEXE's own connections go through, if any.
//! - [`Client`]: connects to a [`Target`], sends one request and returns an
//!   [`Exchange`] with raw response bytes and timings. Recast, Ritual and
//!   the proxy all send through it.

pub mod client;
pub mod h1;
pub mod h2conv;
pub mod io;
pub mod local;
pub mod tls;
pub mod tls_words;
pub mod upstream;
pub mod watch;

use std::fmt;
use std::io as stdio;

pub use client::{
    AddrGuard, Client, ClientConfig, ConnectPolicy, Connection, DialProbe, Exchange, Protocol,
    RaceTail, ResponseStream, SendOptions, StreamOptions, Timings,
};
pub use h1::FrameError;
pub use tls::{TlsConfigError, TlsInfo, UpstreamTls};
pub use upstream::{ProxyFailure, Upstream, UpstreamConfig};
pub use watch::{SendObserver, SendWatch, Sending};

/// URL scheme of a target service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scheme {
    /// Plain-text HTTP.
    Http,
    /// HTTP over TLS.
    Https,
}

impl Scheme {
    /// `http` or `https`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
        }
    }

    /// 80 or 443.
    pub const fn default_port(self) -> u16 {
        match self {
            Self::Http => 80,
            Self::Https => 443,
        }
    }

    /// Parses `http`/`https` case-insensitively.
    pub fn from_bytes(s: &[u8]) -> Option<Self> {
        if s.eq_ignore_ascii_case(b"http") {
            Some(Self::Http)
        } else if s.eq_ignore_ascii_case(b"https") {
            Some(Self::Https)
        } else {
            None
        }
    }
}

/// The service a request is sent to (the HTTP service).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Target {
    /// `http` or `https`.
    pub scheme: Scheme,
    /// Host name or IP literal, without brackets or port.
    pub host: String,
    /// TCP port.
    pub port: u16,
    /// SNI to send instead of `host` (e.g. when `host` is an IP).
    pub sni_override: Option<String>,
}

impl Target {
    /// A target with no SNI override.
    pub fn new(scheme: Scheme, host: impl Into<String>, port: u16) -> Self {
        let host = host.into();
        let host = host
            .strip_prefix('[')
            .and_then(|h| h.strip_suffix(']'))
            .map(str::to_owned)
            .unwrap_or(host);
        Self {
            scheme,
            host,
            port,
            sni_override: None,
        }
    }

    /// `host[:port]` as used in a `Host` header (port omitted when default,
    /// IPv6 literals bracketed).
    pub fn authority(&self) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        if self.port == self.scheme.default_port() {
            host
        } else {
            format!("{host}:{}", self.port)
        }
    }

    /// The TLS server name to present.
    pub fn sni(&self) -> &str {
        self.sni_override.as_deref().unwrap_or(&self.host)
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}://{}", self.scheme.as_str(), self.authority())
    }
}

/// Splits an authority (`[userinfo@]host[:port]`) into host and port. IPv6
/// literals must be bracketed and are returned without brackets. Returns
/// `None` for an empty host, a bad port, or non-UTF-8 bytes.
pub fn parse_authority(authority: &[u8], default_port: u16) -> Option<(String, u16)> {
    let s = std::str::from_utf8(authority).ok()?;
    let s = s.rsplit_once('@').map_or(s, |(_, h)| h);
    let (host, port) = if let Some(rest) = s.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        let port = match after {
            "" => default_port,
            p => p.strip_prefix(':')?.parse().ok()?,
        };
        (host, port)
    } else {
        match s.rsplit_once(':') {
            Some((h, p)) if !h.contains(':') => (h, p.parse().ok()?),
            Some(_) => return None,
            None => (s, default_port),
        }
    };
    if host.is_empty()
        || host
            .bytes()
            .any(|b| b.is_ascii_control() || b == b' ' || b == b'/' || b == b'?' || b == b'#')
    {
        return None;
    }
    Some((host.to_owned(), port))
}

/// Errors from the upstream client.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum NetError {
    /// DNS resolution failed.
    #[error("could not resolve {host}: {source}")]
    Resolve {
        /// The host name.
        host: String,
        /// Resolver error.
        #[source]
        source: stdio::Error,
    },
    /// Resolution succeeded but returned no addresses.
    #[error("no addresses found for {0}")]
    NoAddresses(String),
    /// TCP connect failed.
    #[error("could not connect to {addr}: {source}")]
    Connect {
        /// `host:port` we tried.
        addr: String,
        /// Socket error.
        #[source]
        source: stdio::Error,
    },
    /// A stage did not finish in time.
    #[error("timed out {0}")]
    Timeout(&'static str),
    /// The SNI / host is not a valid TLS server name.
    #[error("invalid TLS server name {0:?}")]
    InvalidServerName(String),
    /// The TLS handshake failed (bad certificate, protocol mismatch, …):
    /// shown in plain words with the library's text bounded on a second
    /// line ([`tls_words::describe`], QA-2356).
    #[error("{}", tls_words::describe(host, source))]
    Tls {
        /// The server name.
        host: String,
        /// The handshake error.
        #[source]
        source: stdio::Error,
    },
    /// The client's TLS configuration could not be built.
    #[error(transparent)]
    TlsConfig(#[from] TlsConfigError),
    /// HTTP/1 framing error on the response.
    #[error("{0}")]
    Frame(#[from] FrameError),
    /// HTTP/2 protocol error.
    #[error("HTTP/2: {0}")]
    H2(#[from] h2::Error),
    /// The message cannot be expressed as HTTP/2 (bad header name, …).
    #[error("cannot send as HTTP/2: {0}")]
    InvalidH2(String),
    /// The server closed the connection without sending a response.
    #[error("upstream closed the connection without responding")]
    NoResponse,
    /// The send was cancelled.
    #[error("cancelled")]
    Cancelled,
    /// The client's [`client::ConnectPolicy`] does not allow this address;
    /// nothing was resolved or dialled.
    #[error("connection refused by policy: {0}")]
    Refused(String),
    /// The upstream proxy the target is reached through failed; nothing
    /// went to the target past it ([`upstream`]).
    #[error("upstream proxy {proxy}: {why}")]
    UpstreamProxy {
        /// The proxy, without its user name.
        proxy: String,
        /// What went wrong.
        why: Box<ProxyFailure>,
        /// The request was written without a tunnel and answered with a
        /// 407, which the target may have sent as well: it may have got it.
        after_send: bool,
    },
    /// Socket error while sending.
    #[error("i/o error: {0}")]
    Io(#[source] stdio::Error),
    /// A streamed response body passed the caller's cap
    /// ([`client::StreamOptions::max_body`]).
    #[error("response body exceeds {limit} bytes")]
    BodyTooLarge {
        /// The cap that was passed.
        limit: usize,
    },
}

impl NetError {
    /// True for timeouts (connect, handshake or read), which map to 504.
    pub fn is_timeout(&self) -> bool {
        matches!(self, Self::Timeout(_) | Self::Frame(FrameError::Timeout))
            || matches!(self, Self::UpstreamProxy { why, .. } if **why == ProxyFailure::Timeout)
            || matches!(self, Self::Io(e) if e.kind() == stdio::ErrorKind::TimedOut)
    }

    /// True if the error happened before the connection was established.
    pub fn is_connect(&self) -> bool {
        matches!(
            self,
            Self::Resolve { .. }
                | Self::NoAddresses(_)
                | Self::Connect { .. }
                | Self::UpstreamProxy { .. }
        )
    }

    /// True if an upstream proxy refused the login. A run of many requests
    /// stops here: each one more counts as a wrong login, which can lock
    /// the user's account.
    pub fn is_login_refused(&self) -> bool {
        self.login_refused_by().is_some()
    }

    /// The label of the upstream proxy that refused the login.
    pub(crate) fn login_refused_by(&self) -> Option<&str> {
        match self {
            Self::UpstreamProxy { proxy, why, .. } if why.is_login_refused() => Some(proxy),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn authority_parsing() {
        assert_eq!(parse_authority(b"a.com", 80), Some(("a.com".into(), 80)));
        assert_eq!(
            parse_authority(b"a.com:8443", 80),
            Some(("a.com".into(), 8443))
        );
        assert_eq!(
            parse_authority(b"u:p@a.com:81", 80),
            Some(("a.com".into(), 81))
        );
        assert_eq!(parse_authority(b"[::1]:9", 80), Some(("::1".into(), 9)));
        assert_eq!(parse_authority(b"[::1]", 443), Some(("::1".into(), 443)));
        assert_eq!(parse_authority(b"::1", 80), None);
        assert_eq!(parse_authority(b"a.com:99999", 80), None);
        assert_eq!(parse_authority(b"", 80), None);
        assert_eq!(parse_authority(b":80", 80), None);
        assert_eq!(parse_authority(b"a b", 80), None);
        assert_eq!(parse_authority(b"\xff", 80), None);
    }

    #[test]
    fn target_authority() {
        assert_eq!(Target::new(Scheme::Https, "a", 443).authority(), "a");
        assert_eq!(Target::new(Scheme::Http, "a", 8080).authority(), "a:8080");
        let t = Target::new(Scheme::Http, "[::1]", 81);
        assert_eq!(t.host, "::1");
        assert_eq!(t.authority(), "[::1]:81");
        assert_eq!(t.to_string(), "http://[::1]:81");
    }

    proptest! {
        #[test]
        fn hostile_authorities_never_panic(raw in prop_oneof![
            proptest::collection::vec(any::<u8>(), 0..40),
            "[\\[\\]@:/0-9a-f.é]{0,24}".prop_map(String::into_bytes),
        ]) {
            if let Some((host, _)) = parse_authority(&raw, 80) {
                prop_assert!(!host.is_empty());
                prop_assert!(!host.bytes().any(|b| b.is_ascii_control() || b == b' '));
            }
        }

        #[test]
        fn authorities_round_trip(host in "[a-z0-9.-]{1,30}", port in any::<u16>()) {
            let written = Target::new(Scheme::Http, host.as_str(), port).authority();
            prop_assert_eq!(parse_authority(written.as_bytes(), 80), Some((host, port)));
        }
    }
}
