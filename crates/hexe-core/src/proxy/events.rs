//! Records the proxy emits as [`EngineEvent`](crate::EngineEvent)s.

use std::fmt;
use std::net::SocketAddr;
use std::time::SystemTime;

use crate::http::HttpMessage;
use crate::net::{NetError, Protocol, Target, Timings, TlsInfo};

/// Monotonically increasing id of one proxied request/response pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ExchangeId(pub u64);

impl fmt::Display for ExchangeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// How an exchange ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ExchangeOutcome {
    /// Forwarded upstream and the response returned to the client.
    Completed,
    /// `on_request` dropped the request; nothing was sent upstream.
    RequestDropped,
    /// `on_request` answered with its own response; nothing was sent upstream.
    RespondedByHook,
    /// `on_response` dropped the response; the client got nothing.
    ResponseDropped,
    /// The response was `101 Switching Protocols`; the connection became a
    /// raw tunnel (WebSocket interception is B5).
    Upgraded,
}

/// One completed proxied exchange, for history (B4) and the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyExchange {
    /// Exchange id.
    pub id: ExchangeId,
    /// When the request head was received.
    pub started: SystemTime,
    /// The browser / client socket address.
    pub client_addr: SocketAddr,
    /// The upstream service.
    pub target: Target,
    /// Protocol the client spoke to the proxy.
    pub client_protocol: Protocol,
    /// Protocol used upstream (`None` if nothing was sent upstream).
    pub upstream_protocol: Option<Protocol>,
    /// True if the client connection was TLS (intercepted via CONNECT).
    pub client_tls: bool,
    /// The request as forwarded (after hooks). Origin-form for plain HTTP
    /// proxying; synthesised text for HTTP/2.
    pub request: HttpMessage,
    /// The request as the client sent it, when a match-and-replace rule
    /// changed it (MR); `None` otherwise.
    pub request_original: Option<HttpMessage>,
    /// The ids of the rules that changed it, in order (empty when none).
    pub rewritten_by: Vec<String>,
    /// The response as returned to the client (after hooks), if any.
    pub response: Option<HttpMessage>,
    /// How the exchange ended.
    pub outcome: ExchangeOutcome,
    /// Upstream timings.
    pub timings: Timings,
    /// Upstream TLS parameters, if HTTPS.
    pub tls: Option<TlsInfo>,
    /// The request body exceeded the in-memory limit: it was streamed
    /// through, `request` holds only the first part, and hooks were skipped.
    pub request_truncated: bool,
    /// Same for the response body.
    pub response_truncated: bool,
    /// The port of the listener that served it, when that listener tags its
    /// rows ([`ProxyConfig::tag_listener_port`](super::ProxyConfig), the
    /// managed browser's, Q10); `None` on the main listener.
    pub listener_port: Option<u16>,
    /// What the messages do not show.
    pub wire: WireFacts,
}

impl ProxyExchange {
    /// The request as the client sent it: the original when a rule
    /// rewrote it (MR), else the request.
    pub fn received(&self) -> &HttpMessage {
        self.request_original.as_ref().unwrap_or(&self.request)
    }
}

/// What happened on the wire that an exchange's messages do not show. Kept
/// with its history row.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct WireFacts {
    /// HEXE sent the request a second time: the server had closed the
    /// connection without answering, and the method is safe to repeat.
    pub resent: bool,
    /// Why the server's certificate would not have passed verification,
    /// when it was accepted because verification is off
    /// ([`TlsInfo::cert_error`]).
    pub cert_error: Option<String>,
    /// The request shown is HTTP/2 text, but the server only spoke
    /// HTTP/1.1: it got that version, with split `cookie` fields joined and
    /// a `Content-Length` where the body had none.
    pub downgraded: bool,
    /// The trailers of an HTTP/2 request, one `name: value` each: the
    /// message text has no place for them. Not sent on when
    /// [`Self::downgraded`].
    pub request_trailers: Vec<String>,
    /// The trailers of an HTTP/2 response, one `name: value` each (those of
    /// a chunked HTTP/1.1 response are in its body).
    pub response_trailers: Vec<String>,
    /// The upstream proxy it went through, without the user name
    /// ([`ProxyAddr::label`](crate::net::upstream::ProxyAddr::label));
    /// `None`: straight to the server.
    pub via: Option<String>,
    /// The request was written without a tunnel and answered with a 407: the
    /// upstream proxy or the server refused it, which of them is not known.
    pub refused: bool,
}

/// How a request and a response trailer start their lines in the stored
/// form of [`WireFacts`].
const REQUEST_TRAILER_LINE: &str = "request-trailer: ";
const RESPONSE_TRAILER_LINE: &str = "response-trailer: ";

/// How [`WireFacts::cert_error`] starts its line in the stored form.
const CERT_LINE: &str = "certificate: ";

/// How [`WireFacts::via`] starts its line in the stored form.
const VIA_LINE: &str = "via: ";

/// The line of [`WireFacts::refused`] in the stored form.
const REFUSED_LINE: &str = "refused: 407";

impl WireFacts {
    /// True when there is nothing to tell.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Takes over what the TLS connection to the server has to tell.
    pub(crate) fn note_tls(&mut self, tls: Option<&TlsInfo>) {
        self.cert_error = tls.and_then(|t| t.cert_error).map(str::to_owned);
    }

    /// Takes over what the failure `e` has to tell: which upstream proxy
    /// failed, and whether the request was out by then.
    pub fn note_failure(&mut self, e: &NetError) {
        if let NetError::UpstreamProxy {
            proxy, after_send, ..
        } = e
        {
            self.via = Some(proxy.clone());
            self.refused |= *after_send;
        }
    }

    /// The stored form: one fact per line. `None` when there is none.
    pub fn to_text(&self) -> Option<String> {
        let mut lines = Vec::new();
        if self.resent {
            lines.push("resent".to_owned());
        }
        if self.downgraded {
            lines.push("sent-as: HTTP/1.1".to_owned());
        }
        if let Some(why) = &self.cert_error {
            lines.push(format!("{CERT_LINE}{why}"));
        }
        if let Some(proxy) = &self.via {
            lines.push(format!("{VIA_LINE}{proxy}"));
        }
        if self.refused {
            lines.push(REFUSED_LINE.to_owned());
        }
        for (tag, trailers) in [
            (REQUEST_TRAILER_LINE, &self.request_trailers),
            (RESPONSE_TRAILER_LINE, &self.response_trailers),
        ] {
            lines.extend(trailers.iter().map(|t| format!("{tag}{t}")));
        }
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    /// Reads [`Self::to_text`]; lines it does not know are ignored.
    pub fn from_text(text: &str) -> Self {
        let mut facts = Self::default();
        for line in text.lines() {
            if line == "resent" {
                facts.resent = true;
            } else if line == "sent-as: HTTP/1.1" {
                facts.downgraded = true;
            } else if line == REFUSED_LINE {
                facts.refused = true;
            } else if let Some(why) = line.strip_prefix(CERT_LINE) {
                facts.cert_error = Some(why.to_owned());
            } else if let Some(proxy) = line.strip_prefix(VIA_LINE) {
                facts.via = Some(proxy.to_owned());
            } else if let Some(t) = line.strip_prefix(REQUEST_TRAILER_LINE) {
                facts.request_trailers.push(t.to_owned());
            } else if let Some(t) = line.strip_prefix(RESPONSE_TRAILER_LINE) {
                facts.response_trailers.push(t.to_owned());
            }
        }
        facts
    }
}

/// Classification of a proxy failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ProxyErrorKind {
    /// The client sent something that is not valid HTTP (answered 400).
    BadRequest,
    /// The request head exceeded the limit (answered 431).
    HeadTooLarge,
    /// A body exceeded a limit that cannot be streamed (answered 413).
    BodyTooLarge,
    /// DNS or TCP connect to the upstream failed (answered 502).
    UpstreamConnect,
    /// The upstream TLS handshake failed (answered 502).
    UpstreamTls,
    /// The upstream proxy HEXE is set to use failed; the server was not
    /// asked (answered 502).
    UpstreamProxy,
    /// The upstream did not answer in time (answered 504).
    UpstreamTimeout,
    /// The upstream sent something unusable (answered 502).
    UpstreamProtocol,
    /// The client's TLS handshake with the proxy failed (it probably does
    /// not trust the hexe CA).
    ClientTls,
    /// The hexe CA has expired; interception is impossible until it is
    /// regenerated.
    CaExpired,
    /// A leaf certificate could not be minted for the host.
    Certificate,
    /// A hook refused the tunnel (answered 403): the private ffuf recorder
    /// (L11b) refusing an off-origin or out-of-scope `CONNECT`.
    Refused,
    /// Accepting or serving a connection failed at the socket level.
    Io,
    /// HEXE itself failed (a contained panic): the connection was closed,
    /// everything else goes on. The log has the details.
    Internal,
    /// The client went away: while sending its request, while it waited in
    /// a hook (held for intercept), or before the answer was relayed. The
    /// message says which; nobody is left to answer.
    ClientGone,
}

impl ProxyErrorKind {
    /// Short kebab-case tag, used in the `X-Hexe-Error` header of error pages.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BadRequest => "bad-request",
            Self::HeadTooLarge => "head-too-large",
            Self::BodyTooLarge => "body-too-large",
            Self::UpstreamConnect => "upstream-connect",
            Self::UpstreamTls => "upstream-tls",
            Self::UpstreamProxy => "upstream-proxy",
            Self::UpstreamTimeout => "upstream-timeout",
            Self::UpstreamProtocol => "upstream-protocol",
            Self::ClientTls => "client-tls",
            Self::CaExpired => "ca-expired",
            Self::Certificate => "certificate",
            Self::Refused => "refused",
            Self::Io => "io",
            Self::Internal => "internal",
            Self::ClientGone => "client-gone",
        }
    }

    /// The status code and reason of the error page sent to the client.
    pub const fn status(self) -> (u16, &'static str) {
        match self {
            Self::BadRequest => (400, "Bad Request"),
            Self::HeadTooLarge => (431, "Request Header Fields Too Large"),
            Self::BodyTooLarge => (413, "Content Too Large"),
            Self::Refused => (403, "Forbidden"),
            Self::UpstreamTimeout => (504, "Gateway Timeout"),
            _ => (502, "Bad Gateway"),
        }
    }

    /// Classifies an upstream client error.
    pub fn from_net(e: &NetError) -> Self {
        if matches!(e, NetError::UpstreamProxy { .. }) {
            Self::UpstreamProxy
        } else if e.is_timeout() {
            Self::UpstreamTimeout
        } else if matches!(e, NetError::Refused(_)) {
            // The client's connect policy refused the address (the managed
            // browser's address guard, QA-1770): nothing was dialled.
            Self::Refused
        } else if e.is_connect() {
            Self::UpstreamConnect
        } else if matches!(e, NetError::Tls { .. } | NetError::InvalidServerName(_)) {
            Self::UpstreamTls
        } else {
            Self::UpstreamProtocol
        }
    }
}

/// A proxy failure, for the event log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyErrorEvent {
    /// The exchange it belongs to, if one had been assigned.
    pub id: Option<ExchangeId>,
    /// The client, if known.
    pub client_addr: Option<SocketAddr>,
    /// The upstream service, if known.
    pub target: Option<Target>,
    /// The request involved, if one was read.
    pub request: Option<HttpMessage>,
    /// `request` is only the part that was read or sent.
    pub request_truncated: bool,
    /// What the server had sent of its response, as received: cut short,
    /// malformed, or not relayed.
    pub response: Option<HttpMessage>,
    /// Classification.
    pub kind: ProxyErrorKind,
    /// Human-readable cause.
    pub message: String,
    /// What the request does not show.
    pub wire: WireFacts,
}
