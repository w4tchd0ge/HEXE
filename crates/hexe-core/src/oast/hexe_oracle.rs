//! The `hexe-oracle` backend (K3): a client for hexe's own self-hosted OAST
//! server (`crates/hexe-oracle`, protocol in its `api` module).
//!
//! Simpler than interactsh because the server speaks the K1 model natively:
//!
//! 1. **Register** (`create_client`): `POST /_oracle/v1/register` with the
//!    secret key as `Authorization: Bearer <base64>` over HTTPS (plus the
//!    server's access token, when it has one). The server derives the same
//!    [`CorrelationId`](super::CorrelationId) from the key (the frozen
//!    `hexe-oast-correlation-v1` hash) and stores only a verifier of the key.
//!    The answer names the id it derived; a mismatch is refused, so a
//!    server speaking another protocol version never silently swallows hits.
//! 2. **Payloads** are generated locally, `<id><custom>.<domain>` in one
//!    label ([`CustomDataPlacement::Suffix`]): the server attributes any label
//!    that starts with a registered correlation id.
//! 3. **Poll**: `GET /_oracle/v1/poll?after=<cursor>&boot=<run>`. The cursor
//!    acknowledges what the previous poll returned, so an answer lost on the
//!    way back is delivered again (the store dedups by interaction id,
//!    which is stable: `<server run>-<seq>`). A server that forgot us
//!    (`404 unknown client`) is re-registered once, then polled again.
//! 4. **Deregister** on an explicit "new client".
//! 5. **Responses** (K10): what the client's links answer, when the server
//!    offers it ([`responses`](super::responses)).
//!
//! Payload ids and custom data are derived from the recorded host / request
//! / transcript on this side, never taken from a server field, and an entry
//! whose payload is not ours is dropped (`foreign`).
//!
//! [`ClientState`] carries only the key and the server URL: everything else
//! is derived from the key.

use std::fmt;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use rustls_pki_types::CertificateDer;
use serde::Deserialize;
use zeroize::Zeroizing;

use super::interactsh::{error_text, Endpoint};
use super::{
    BackendState, BackendStatus, BoxFuture, ClientState, CorrelationId, CustomDataPlacement,
    DnsDetails, DnsQueryType, HttpDetails, HttpProtocol, IdGenerator, Interaction,
    InteractionBuffer, InteractionFilter, InteractionId, InteractionKind, OastBackend, OastClient,
    OastError, Payload, PayloadId, PayloadOptions, SecretKey, ServerLocation, SmtpDetails,
    SmtpProtocol,
};
use crate::http::HttpMessage;
use crate::net::{self, Client, ClientConfig, SendOptions, UpstreamTls};

mod rules;

/// The API path prefix (the server's `api::PREFIX`).
pub const API_PREFIX: &str = "/_oracle/v1/";
/// The access-token header.
pub const TOKEN_HEADER: &str = "X-Hexe-Oracle-Token";
/// Cap on one API response body.
pub const MAX_RESPONSE_BYTES: usize = 16 << 20;
/// Cap on interactions taken in one fetch (several pages).
pub const MAX_INTERACTIONS_PER_FETCH: usize = 5_000;
/// Pages fetched per poll while the server says there is more.
const MAX_PAGES: usize = 10;

/// Settings of the `hexe-oracle` backend.
#[derive(Clone, PartialEq, Eq)]
pub struct HexeOracleConfig {
    /// Server URL (`https://oast.example`, or `https://127.0.0.1:8443` for a
    /// local one). `None` = not configured.
    pub server_url: Option<String>,
    /// Access token for registering (`api_token_file` on the server).
    pub token: Option<String>,
    /// Payload domain when it differs from the server URL's host (the
    /// server's `domain`).
    pub payload_domain: Option<String>,
    /// TCP connect + TLS handshake bound.
    pub connect_timeout: Duration,
    /// Bound on one request/response exchange.
    pub request_timeout: Duration,
    /// Skip certificate verification (a self-signed test server only).
    pub accept_invalid_certs: bool,
    /// Extra trust anchors (a private CA), DER.
    pub extra_roots: Vec<CertificateDer<'static>>,
}

impl Default for HexeOracleConfig {
    fn default() -> Self {
        Self {
            server_url: None,
            token: None,
            payload_domain: None,
            connect_timeout: Duration::from_secs(10),
            request_timeout: Duration::from_secs(20),
            accept_invalid_certs: false,
            extra_roots: Vec::new(),
        }
    }
}

impl fmt::Debug for HexeOracleConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HexeOracleConfig")
            .field("server_url", &self.server_url)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .field("payload_domain", &self.payload_domain)
            .field("connect_timeout", &self.connect_timeout)
            .field("request_timeout", &self.request_timeout)
            .field("accept_invalid_certs", &self.accept_invalid_certs)
            .field("extra_roots", &self.extra_roots.len())
            .finish()
    }
}

/// Counters of entries that were received but not returned.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HexeOracleStats {
    /// Entries that did not parse.
    pub malformed: u64,
    /// Entries without a payload id of ours.
    pub foreign: u64,
    /// Entries beyond [`MAX_INTERACTIONS_PER_FETCH`].
    pub over_cap: u64,
    /// Interactions the server dropped (caps, expiry) before we polled.
    pub dropped_by_server: u64,
    /// Successful re-registrations after the server forgot us.
    pub reregistrations: u64,
}

#[derive(Debug, Default)]
struct Stats {
    malformed: AtomicU64,
    foreign: AtomicU64,
    over_cap: AtomicU64,
    dropped_by_server: AtomicU64,
    reregistrations: AtomicU64,
}

struct Inner {
    endpoint: Endpoint,
    domain: ServerLocation,
    token: Option<String>,
    http: Client,
    request_timeout: Duration,
}

impl fmt::Debug for Inner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Inner")
            .field("endpoint", &self.endpoint)
            .field("domain", &self.domain)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .finish_non_exhaustive()
    }
}

struct Reply {
    status: u16,
    body: Vec<u8>,
}

/// One API request.
struct Call<'a> {
    method: &'a str,
    path_and_query: &'a str,
    /// Sent unless the endpoint needs none.
    key: Option<&'a SecretKey>,
    with_token: bool,
    /// More header lines, each with its line end.
    lines: &'a str,
    body: &'a [u8],
}

enum CallError {
    Transport(String),
    Protocol(String),
}

impl Inner {
    async fn call(
        &self,
        method: &str,
        path_and_query: &str,
        key: &SecretKey,
        with_token: bool,
    ) -> Result<Reply, CallError> {
        self.send(Call {
            method,
            path_and_query,
            key: Some(key),
            with_token,
            lines: "",
            body: b"",
        })
        .await
    }

    async fn send(&self, call: Call<'_>) -> Result<Reply, CallError> {
        let Call {
            method,
            path_and_query,
            with_token,
            ..
        } = call;
        // The key is a credential: built into a zeroized buffer, never logged.
        let mut head = Zeroizing::new(format!(
            "{method} {}{API_PREFIX}{path_and_query} HTTP/1.1\r\nHost: {}\r\nUser-Agent: hexe\r\nAccept: application/json\r\nConnection: close\r\n",
            self.endpoint.base_path,
            self.endpoint.target.authority(),
        ));
        if let Some(key) = call.key {
            head.push_str("Authorization: Bearer ");
            head.push_str(&key.to_base64());
            head.push_str("\r\n");
        }
        if with_token {
            if let Some(token) = &self.token {
                head.push_str(TOKEN_HEADER);
                head.push_str(": ");
                head.push_str(token);
                head.push_str("\r\n");
            }
        }
        head.push_str(call.lines);
        if method != "GET" {
            head.push_str(&format!("Content-Length: {}\r\n", call.body.len()));
        }
        head.push_str("\r\n");
        let request = HttpMessage::request([head.as_bytes(), call.body].concat());
        let opts = SendOptions {
            cancel: None,
            max_response_body: Some(MAX_RESPONSE_BYTES),
        };
        let exchange = tokio::time::timeout(
            self.request_timeout,
            self.http.send(&self.endpoint.target, &request, &opts),
        )
        .await
        .map_err(|_| CallError::Transport("request timed out".into()))?
        .map_err(|e| CallError::Transport(e.to_string()))?;
        if exchange.response_truncated {
            return Err(CallError::Protocol(format!(
                "response larger than {MAX_RESPONSE_BYTES} bytes"
            )));
        }
        let status = exchange
            .response
            .status_code()
            .ok_or_else(|| CallError::Protocol("response has no status code".into()))?;
        Ok(Reply {
            status,
            body: net::h1::decoded_body(&exchange.response),
        })
    }

    async fn register(&self, key: &SecretKey) -> Result<(), OastError> {
        let reply = self
            .call("POST", "register", key, true)
            .await
            .map_err(|e| match e {
                CallError::Transport(m) => OastError::Unreachable(m),
                CallError::Protocol(m) => OastError::Protocol(m),
            })?;
        match reply.status {
            200 => {
                let answer: RegisterAnswer = serde_json::from_slice(&reply.body).map_err(|_| {
                    OastError::Protocol("registration answer is not valid JSON".into())
                })?;
                if answer.correlation_id != key.correlation_id().as_str() {
                    return Err(OastError::Protocol(
                        "the server derives another correlation id: not a compatible hexe-oracle"
                            .into(),
                    ));
                }
                Ok(())
            }
            401 => Err(OastError::Unauthorized(error_text(&reply.body))),
            403 => Err(OastError::Config(format!(
                "server refused the API: {}",
                error_text(&reply.body)
            ))),
            404 | 405 => Err(OastError::Protocol(format!(
                "not a hexe-oracle server (register answered {}): check the Oracle server address",
                reply.status
            ))),
            429 => Err(OastError::Unreachable("rate limited by the server".into())),
            s if s >= 500 => Err(OastError::Unreachable(format!(
                "server error {s}: {}",
                error_text(&reply.body)
            ))),
            _ => Err(OastError::Protocol(format!(
                "registration rejected: {}",
                error_text(&reply.body)
            ))),
        }
    }
}

#[derive(Deserialize)]
struct RegisterAnswer {
    correlation_id: String,
}

#[derive(Deserialize)]
struct PollAnswer {
    boot: String,
    #[serde(default)]
    interactions: Vec<serde_json::Value>,
    #[serde(default)]
    next: u64,
    #[serde(default)]
    more: bool,
    #[serde(default)]
    dropped: u64,
}

/// One recorded interaction as the server sends it.
#[derive(Debug, Deserialize)]
struct WireRecord {
    id: String,
    at_ms: u64,
    remote_ip: String,
    remote_port: u16,
    #[serde(default)]
    host: String,
    #[serde(flatten)]
    details: WireDetails,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum WireDetails {
    Dns {
        qtype: u16,
        raw: String,
    },
    Http {
        tls: bool,
        request: String,
        #[serde(default)]
        response: String,
    },
    Smtp {
        tls: String,
        transcript: String,
    },
}

/// Why an entry was skipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Skip {
    Malformed,
    Foreign,
}

/// The first payload of ours in `texts` (a host first, then free text): the
/// label left of the server domain, else any alphanumeric run that parses as
/// a payload label under our correlation id.
fn find_ours(
    host: &str,
    texts: &[&[u8]],
    correlation: &CorrelationId,
    domain: &ServerLocation,
) -> Option<(PayloadId, Option<String>)> {
    if !domain.is_literal_ip {
        if let Some(found) = Payload::parse_from_host(host, &domain.address) {
            if found.0.belongs_to(correlation) {
                return Some(found);
            }
        }
    }
    let host_bytes = host.as_bytes();
    std::iter::once(host_bytes)
        .chain(texts.iter().copied())
        .flat_map(|t| t.split(|b| !b.is_ascii_alphanumeric()))
        .filter_map(|run| std::str::from_utf8(run).ok())
        .filter_map(Payload::parse_label)
        .find(|(id, _)| id.belongs_to(correlation))
}

/// Maps one wire entry to an [`Interaction`].
fn map_record(
    value: serde_json::Value,
    correlation: &CorrelationId,
    domain: &ServerLocation,
) -> Result<Interaction, Skip> {
    let rec: WireRecord = serde_json::from_value(value).map_err(|_| Skip::Malformed)?;
    if rec.id.is_empty() || rec.id.len() > 128 {
        return Err(Skip::Malformed);
    }
    let client_ip: IpAddr = rec.remote_ip.parse().map_err(|_| Skip::Malformed)?;
    let at = UNIX_EPOCH
        .checked_add(Duration::from_millis(rec.at_ms))
        .ok_or(Skip::Malformed)?;
    let b64 = |s: &str| STANDARD.decode(s.as_bytes()).map_err(|_| Skip::Malformed);
    let host = rec.host.chars().take(255).collect::<String>();
    let (mut dns, mut http, mut smtp) = (None, None, None);
    let (kind, found) = match rec.details {
        WireDetails::Dns { qtype, raw } => {
            dns = Some(DnsDetails {
                qtype: DnsQueryType::from_code(qtype),
                raw_query: b64(&raw)?,
            });
            (
                InteractionKind::Dns,
                find_ours(&host, &[], correlation, domain),
            )
        }
        WireDetails::Http {
            tls,
            request,
            response,
        } => {
            let request = b64(&request)?;
            let response = b64(&response)?;
            let found = {
                let head_end = request
                    .windows(4)
                    .position(|w| w == b"\r\n\r\n")
                    .unwrap_or(request.len());
                let head = request.get(..head_end.min(64 << 10)).unwrap_or_default();
                // The request target first (a literal-IP server's payload
                // travels in the path), then the whole head.
                let target = head.split(|b| *b == b'\n').next().unwrap_or_default();
                find_ours(&host, &[target, head], correlation, domain)
            };
            http = Some(HttpDetails {
                protocol: if tls {
                    HttpProtocol::Https
                } else {
                    HttpProtocol::Http
                },
                request: HttpMessage::request(request),
                response: (!response.is_empty()).then(|| HttpMessage::response(response)),
            });
            (InteractionKind::Http, found)
        }
        WireDetails::Smtp { tls, transcript } => {
            let found = find_ours(&host, &[transcript.as_bytes()], correlation, domain);
            smtp = Some(SmtpDetails {
                protocol: if tls == "implicit" {
                    SmtpProtocol::Smtps
                } else {
                    SmtpProtocol::Smtp
                },
                conversation: transcript,
            });
            (InteractionKind::Smtp, found)
        }
    };
    let (payload_id, custom_data) = found.ok_or(Skip::Foreign)?;
    Ok(Interaction {
        no_server_time: false,
        id: InteractionId::new(rec.id),
        kind,
        at,
        client_ip,
        client_port: rec.remote_port,
        dns,
        http,
        smtp,
        payload_id,
        custom_data,
        server: Some(domain.clone()),
        provider: None,
    })
}

/// Backend for one `hexe-oracle` server.
#[derive(Debug, Clone)]
pub struct HexeOracleBackend {
    inner: Arc<Inner>,
}

/// Every API call carries the secret key: over cleartext it would cross the
/// network before the server could refuse it. Plain HTTP is only for a
/// TLS-terminating proxy on this machine.
fn cleartext_problem(endpoint: &Endpoint) -> Option<&'static str> {
    (endpoint.target.scheme == net::Scheme::Http && !is_loopback_host(&endpoint.target.host))
        .then_some("must use https: every poll sends the secret key (http only on loopback)")
}

/// Why [`HexeOracleBackend::new`] would refuse `url`, in the words a
/// config warning or Settings shows; `None` when it is usable.
pub fn server_url_problem(url: &str) -> Option<String> {
    if let Some(why) = super::interactsh::server_url_problem(url) {
        return Some(why);
    }
    let endpoint = Endpoint::parse(url).ok()?;
    cleartext_problem(&endpoint).map(str::to_owned)
}

/// `localhost` or a loopback IP literal.
fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// `Endpoint::parse` with this backend's wording.
fn parse_endpoint(url: &str) -> Result<Endpoint, OastError> {
    Endpoint::parse(url).map_err(|e| match e {
        OastError::Config(m) => OastError::Config(m.replace("interactsh", "Oracle")),
        other => other,
    })
}

impl HexeOracleBackend {
    /// Validates `config` and builds the backend (no network I/O).
    pub fn new(config: HexeOracleConfig) -> Result<Self, OastError> {
        let url = config
            .server_url
            .as_deref()
            .filter(|u| !u.trim().is_empty())
            .ok_or_else(|| OastError::Config("no hexe-oracle server configured".into()))?;
        let endpoint = parse_endpoint(url)?;
        if let Some(why) = cleartext_problem(&endpoint) {
            return Err(OastError::Config(format!(
                "invalid Oracle server URL: {why}"
            )));
        }
        let token = config.token.filter(|t| !t.is_empty());
        if let Some(t) = &token {
            if t.bytes().any(|b| b.is_ascii_control()) {
                return Err(OastError::Config(
                    "hexe-oracle token contains control characters".into(),
                ));
            }
        }
        let domain = match config.payload_domain.as_deref().map(str::trim) {
            Some(d) if !d.is_empty() => {
                if d.bytes()
                    .any(|b| !(b.is_ascii_alphanumeric() || b == b'.' || b == b'-'))
                {
                    return Err(OastError::Config(
                        "payload domain must be an ASCII (punycode) host name".into(),
                    ));
                }
                ServerLocation::new(d)
            }
            _ => ServerLocation::new(&endpoint.target.host),
        };
        let http = Client::new(ClientConfig {
            connect_timeout: config.connect_timeout,
            read_timeout: config.request_timeout,
            tls: if config.accept_invalid_certs {
                UpstreamTls::InsecureNoVerify
            } else {
                UpstreamTls::Verify {
                    extra_roots: config.extra_roots,
                }
            },
            max_response_body: MAX_RESPONSE_BYTES,
            ..ClientConfig::default()
        })
        .map_err(|e| OastError::Config(e.to_string()))?;
        Ok(Self {
            inner: Arc::new(Inner {
                endpoint,
                domain,
                token,
                http,
                request_timeout: config.request_timeout + config.connect_timeout,
            }),
        })
    }

    /// The normalised server URL (what [`ClientState`] records).
    pub fn server_url(&self) -> &str {
        &self.inner.endpoint.url
    }

    /// The domain payloads are generated under.
    pub fn domain(&self) -> &ServerLocation {
        &self.inner.domain
    }

    /// Registers a fresh client.
    pub async fn create(&self) -> Result<HexeOracleClient, OastError> {
        let client = self.client(SecretKey::generate()?)?;
        self.inner.register(&client.key).await?;
        Ok(client)
    }

    /// Restores a client from `state` without network I/O; the first poll
    /// re-registers if the server no longer knows it.
    pub async fn restore(&self, state: ClientState) -> Result<HexeOracleClient, OastError> {
        let ClientState { key, backend } = state;
        let BackendState::HexeOracle { server_url } = backend else {
            return Err(OastError::StateMismatch(format!(
                "state is for the {} backend, not hexe-oracle",
                backend.name()
            )));
        };
        let saved = Endpoint::parse(&server_url)
            .map(|e| e.url)
            .unwrap_or(server_url);
        if saved != self.inner.endpoint.url {
            return Err(OastError::StateMismatch(format!(
                "client was registered with {saved}, not {}",
                self.inner.endpoint.url
            )));
        }
        self.client(key)
    }

    fn client(&self, key: SecretKey) -> Result<HexeOracleClient, OastError> {
        let correlation = key.correlation_id();
        Ok(HexeOracleClient {
            ids: IdGenerator::new(correlation.clone())?,
            correlation,
            key,
            backend: self.clone(),
            buffer: InteractionBuffer::new(),
            status: Mutex::new(BackendStatus::Ok),
            cursor: Mutex::new(Cursor::default()),
            fetch_lock: tokio::sync::Mutex::new(()),
            stats: Stats::default(),
        })
    }
}

impl OastBackend for HexeOracleBackend {
    fn create_client(&self) -> BoxFuture<'_, Result<Box<dyn OastClient>, OastError>> {
        Box::pin(async move { Ok(Box::new(self.create().await?) as Box<dyn OastClient>) })
    }

    fn restore_client(
        &self,
        state: ClientState,
    ) -> BoxFuture<'_, Result<Box<dyn OastClient>, OastError>> {
        Box::pin(async move { Ok(Box::new(self.restore(state).await?) as Box<dyn OastClient>) })
    }
}

/// Where the next poll resumes.
#[derive(Debug, Default, Clone)]
struct Cursor {
    boot: Option<String>,
    after: u64,
}

/// A client of a `hexe-oracle` server.
pub struct HexeOracleClient {
    key: SecretKey,
    correlation: CorrelationId,
    ids: IdGenerator,
    backend: HexeOracleBackend,
    buffer: InteractionBuffer,
    status: Mutex<BackendStatus>,
    cursor: Mutex<Cursor>,
    fetch_lock: tokio::sync::Mutex<()>,
    stats: Stats,
}

impl fmt::Debug for HexeOracleClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HexeOracleClient")
            .field("key", &self.key)
            .field("server", &self.backend.inner.endpoint.url)
            .field("buffered", &self.buffer.len())
            .finish_non_exhaustive()
    }
}

enum PollOutcome {
    Ok(PollAnswer),
    Forgotten,
}

impl HexeOracleClient {
    /// Counters of skipped entries.
    pub fn stats(&self) -> HexeOracleStats {
        let s = &self.stats;
        HexeOracleStats {
            malformed: s.malformed.load(Ordering::Relaxed),
            foreign: s.foreign.load(Ordering::Relaxed),
            over_cap: s.over_cap.load(Ordering::Relaxed),
            dropped_by_server: s.dropped_by_server.load(Ordering::Relaxed),
            reregistrations: s.reregistrations.load(Ordering::Relaxed),
        }
    }

    /// Unregisters from the server (its recorded interactions go too).
    pub async fn deregister(&self) -> Result<(), OastError> {
        let _guard = self.fetch_lock.lock().await;
        let reply = self
            .backend
            .inner
            .call("POST", "deregister", &self.key, false)
            .await
            .map_err(|e| match e {
                CallError::Transport(m) => OastError::Unreachable(m),
                CallError::Protocol(m) => OastError::Protocol(m),
            })?;
        match reply.status {
            // Already gone is as good as gone.
            200 | 404 => Ok(()),
            401 | 403 => Err(OastError::Unauthorized(error_text(&reply.body))),
            s => Err(OastError::Protocol(format!(
                "deregistration failed ({s}): {}",
                error_text(&reply.body)
            ))),
        }
    }

    fn set_status(&self, new: BackendStatus) {
        let mut status = self.status.lock().unwrap_or_else(|p| p.into_inner());
        if let (
            BackendStatus::Unreachable { since: old, .. },
            BackendStatus::Unreachable { error, .. },
        ) = (&*status, &new)
        {
            *status = BackendStatus::Unreachable {
                since: *old,
                error: error.clone(),
            };
            return;
        }
        *status = new;
    }

    fn unreachable(&self, error: String) {
        tracing::debug!(target: "hexe::oast", %error, "hexe-oracle poll failed");
        self.set_status(BackendStatus::Unreachable {
            since: SystemTime::now(),
            error,
        });
    }

    async fn poll_once(&self) -> Result<Result<PollOutcome, String>, OastError> {
        let cursor = self
            .cursor
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let mut query = format!("poll?after={}", cursor.after);
        if let Some(boot) = &cursor.boot {
            query.push_str("&boot=");
            query.push_str(boot);
        }
        let reply = match self
            .backend
            .inner
            .call("GET", &query, &self.key, false)
            .await
        {
            Ok(r) => r,
            Err(CallError::Transport(m)) => return Ok(Err(m)),
            Err(CallError::Protocol(m)) => return Err(OastError::Protocol(m)),
        };
        match reply.status {
            200 => serde_json::from_slice::<PollAnswer>(&reply.body)
                .map(|a| Ok(PollOutcome::Ok(a)))
                .map_err(|_| OastError::Protocol("poll answer is not valid JSON".into())),
            404 => Ok(Ok(PollOutcome::Forgotten)),
            401 => Err(OastError::Unauthorized(error_text(&reply.body))),
            403 => Err(OastError::Config(format!(
                "server refused the API: {}",
                error_text(&reply.body)
            ))),
            429 => Ok(Err("rate limited by the server".into())),
            s if s >= 500 => Ok(Err(format!(
                "server error {s}: {}",
                error_text(&reply.body)
            ))),
            s => Err(OastError::Protocol(format!(
                "poll rejected ({s}): {}",
                error_text(&reply.body)
            ))),
        }
    }

    async fn fetch(&self) -> Result<(), OastError> {
        let _guard = self.fetch_lock.lock().await;
        let result = self.fetch_locked().await;
        if let Err(e) = &result {
            self.set_status(BackendStatus::Unreachable {
                since: SystemTime::now(),
                error: e.to_string(),
            });
        }
        result
    }

    async fn fetch_locked(&self) -> Result<(), OastError> {
        let mut taken = 0usize;
        let mut reregistered = false;
        for _ in 0..MAX_PAGES {
            let answer = match self.poll_once().await? {
                Err(transport) => {
                    self.unreachable(transport);
                    return Ok(());
                }
                Ok(PollOutcome::Ok(a)) => a,
                Ok(PollOutcome::Forgotten) if !reregistered => {
                    match self.backend.inner.register(&self.key).await {
                        Ok(()) => {}
                        Err(OastError::Unreachable(m)) => {
                            self.unreachable(m);
                            return Ok(());
                        }
                        Err(e) => return Err(e),
                    }
                    reregistered = true;
                    self.stats.reregistrations.fetch_add(1, Ordering::Relaxed);
                    *self.cursor.lock().unwrap_or_else(|p| p.into_inner()) = Cursor::default();
                    continue;
                }
                Ok(PollOutcome::Forgotten) => {
                    return Err(OastError::Protocol(
                        "server forgot the client right after re-registering".into(),
                    ))
                }
            };
            if answer.boot.len() > 64 || !answer.boot.bytes().all(|b| b.is_ascii_alphanumeric()) {
                return Err(OastError::Protocol(
                    "poll answer has an invalid run id".into(),
                ));
            }
            self.stats
                .dropped_by_server
                .fetch_add(answer.dropped, Ordering::Relaxed);
            let room = MAX_INTERACTIONS_PER_FETCH.saturating_sub(taken);
            let total = answer.interactions.len();
            self.stats
                .over_cap
                .fetch_add(total.saturating_sub(room) as u64, Ordering::Relaxed);
            let correlation = self.correlation.clone();
            let domain = self.backend.inner.domain.clone();
            let entries: Vec<serde_json::Value> =
                answer.interactions.into_iter().take(room).collect();
            let (batch, malformed, foreign) = tokio::task::spawn_blocking(move || {
                let mut out = Vec::new();
                let (mut malformed, mut foreign) = (0u64, 0u64);
                for e in entries {
                    match map_record(e, &correlation, &domain) {
                        Ok(i) => out.push(i),
                        Err(Skip::Malformed) => malformed += 1,
                        Err(Skip::Foreign) => foreign += 1,
                    }
                }
                (out, malformed, foreign)
            })
            .await
            .map_err(|_| OastError::Protocol("interaction decoding task failed".into()))?;
            self.stats.malformed.fetch_add(malformed, Ordering::Relaxed);
            self.stats.foreign.fetch_add(foreign, Ordering::Relaxed);
            taken += total.min(room);
            self.buffer.extend(batch);
            *self.cursor.lock().unwrap_or_else(|p| p.into_inner()) = Cursor {
                boot: Some(answer.boot),
                after: answer.next,
            };
            if !answer.more || taken >= MAX_INTERACTIONS_PER_FETCH {
                break;
            }
        }
        self.set_status(BackendStatus::Ok);
        Ok(())
    }
}

impl OastClient for HexeOracleClient {
    fn generate_payload(
        &self,
        custom_data: Option<&str>,
        opts: PayloadOptions,
    ) -> Result<Payload, OastError> {
        let server = if opts.without_server_location {
            None
        } else {
            Some(self.backend.inner.domain.clone())
        };
        let custom = super::validate_custom_data(custom_data)?;
        Ok(
            Payload::new(self.ids.next_id()?, custom.as_deref(), server)?
                .with_placement(CustomDataPlacement::Suffix),
        )
    }

    fn poll(&self) -> BoxFuture<'_, Result<Vec<Interaction>, OastError>> {
        Box::pin(async move {
            self.fetch().await?;
            Ok(self.buffer.drain_all())
        })
    }

    fn interactions<'a>(
        &'a self,
        filter: &'a InteractionFilter,
    ) -> BoxFuture<'a, Result<Vec<Interaction>, OastError>> {
        Box::pin(async move {
            self.fetch().await?;
            Ok(self.buffer.drain_matching(filter))
        })
    }

    fn server(&self) -> Option<ServerLocation> {
        Some(self.backend.inner.domain.clone())
    }

    fn secret_key(&self) -> &SecretKey {
        &self.key
    }

    fn state(&self) -> ClientState {
        ClientState {
            key: self.key.clone(),
            backend: BackendState::HexeOracle {
                server_url: self.backend.inner.endpoint.url.clone(),
            },
        }
    }

    fn status(&self) -> BackendStatus {
        self.status
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    fn deregister(&self) -> BoxFuture<'_, Result<(), OastError>> {
        Box::pin(HexeOracleClient::deregister(self))
    }

    fn link_rules(&self) -> Option<&dyn super::responses::LinkRules> {
        Some(self)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use proptest::prelude::*;
    use serde_json::json;

    fn setup() -> (SecretKey, CorrelationId, ServerLocation) {
        let key = SecretKey::from_bytes(&[9; 32]).unwrap();
        let corr = key.correlation_id();
        (key, corr, ServerLocation::new("oast.example"))
    }

    fn label(corr: &CorrelationId) -> String {
        format!("{corr}abcdefghijklm")
    }

    #[test]
    fn maps_dns_http_smtp() {
        let (_, corr, domain) = setup();
        let l = label(&corr);
        let dns = json!({
            "id": "b-1", "seq": 1, "at_ms": 1_700_000_000_000u64,
            "remote_ip": "192.0.2.7", "remote_port": 5353,
            "host": format!("x.{l}cust.OAST.example"),
            "kind": "dns", "qtype": 28, "raw": STANDARD.encode([1, 2, 3]),
        });
        let i = map_record(dns, &corr, &domain).unwrap();
        assert_eq!(i.kind, InteractionKind::Dns);
        assert_eq!(i.payload_id.as_str(), l);
        assert_eq!(i.custom_data.as_deref(), Some("cust"));
        assert_eq!(i.dns.unwrap().qtype, DnsQueryType::Aaaa);
        assert_eq!(i.id.as_str(), "b-1");

        let req = format!("GET /{l} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        let http = json!({
            "id": "b-2", "seq": 2, "at_ms": 1u64, "remote_ip": "::1", "remote_port": 1,
            "host": "127.0.0.1", "kind": "http", "tls": true,
            "request": STANDARD.encode(req.as_bytes()), "response": STANDARD.encode(b"HTTP/1.1 200 OK\r\n\r\n"),
        });
        let i = map_record(http, &corr, &ServerLocation::new("127.0.0.1")).unwrap();
        assert_eq!(i.kind, InteractionKind::Http);
        let h = i.http.unwrap();
        assert_eq!(h.protocol, HttpProtocol::Https);
        assert!(h.response.is_some());
        assert_eq!(i.payload_id.as_str(), l);

        let smtp = json!({
            "id": "b-3", "seq": 3, "at_ms": 1u64, "remote_ip": "192.0.2.1", "remote_port": 25,
            "host": format!("{l}.oast.example"), "kind": "smtp", "tls": "implicit",
            "transcript": "C: EHLO x\n",
        });
        let i = map_record(smtp, &corr, &domain).unwrap();
        assert_eq!(i.smtp.unwrap().protocol, SmtpProtocol::Smtps);
    }

    #[test]
    fn skips_foreign_and_malformed() {
        let (_, corr, domain) = setup();
        let other = SecretKey::from_bytes(&[8; 32]).unwrap().correlation_id();
        let foreign = json!({
            "id": "b-1", "at_ms": 1u64, "remote_ip": "192.0.2.7", "remote_port": 1,
            "host": format!("{}.oast.example", label(&other)), "kind": "dns", "qtype": 1, "raw": "",
        });
        assert_eq!(
            map_record(foreign, &corr, &domain).unwrap_err(),
            Skip::Foreign
        );
        for bad in [
            json!({"id": "x"}),
            json!({"id": "x", "at_ms": 1u64, "remote_ip": "nope", "remote_port": 1, "kind": "dns", "qtype": 1, "raw": ""}),
            json!({"id": "x", "at_ms": 1u64, "remote_ip": "1.2.3.4", "remote_port": 1, "kind": "ldap"}),
            json!({"id": "x", "at_ms": 1u64, "remote_ip": "1.2.3.4", "remote_port": 1, "kind": "dns", "qtype": 1, "raw": "!!"}),
            json!({"id": "", "at_ms": 1u64, "remote_ip": "1.2.3.4", "remote_port": 1, "kind": "dns", "qtype": 1, "raw": ""}),
        ] {
            assert_eq!(
                map_record(bad, &corr, &domain).unwrap_err(),
                Skip::Malformed
            );
        }
    }

    #[test]
    fn config_checks_and_state_round_trip() {
        assert!(HexeOracleBackend::new(HexeOracleConfig::default()).is_err());
        let err = HexeOracleBackend::new(HexeOracleConfig {
            server_url: Some("ftp://x".into()),
            ..HexeOracleConfig::default()
        })
        .unwrap_err()
        .to_string();
        assert!(err.contains("Oracle server URL"), "{err}");
        let b = HexeOracleBackend::new(HexeOracleConfig {
            server_url: Some("HTTPS://Oast.Example/".into()),
            token: Some("t".into()),
            ..HexeOracleConfig::default()
        })
        .unwrap();
        assert_eq!(b.server_url(), "https://oast.example");
        assert_eq!(b.domain().address, "oast.example");
        assert!(!format!("{b:?}").contains("\"t\""));
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let client = rt
            .block_on(b.restore(ClientState {
                key: SecretKey::from_bytes(&[1; 32]).unwrap(),
                backend: BackendState::HexeOracle {
                    server_url: "oast.example".into(),
                },
            }))
            .unwrap();
        let p = client
            .generate_payload(Some("AB12"), PayloadOptions::default())
            .unwrap();
        assert_eq!(p.placement(), CustomDataPlacement::Suffix);
        assert!(p.to_string().ends_with("ab12.oast.example"), "{p}");
        let state = client.state();
        assert_eq!(
            state.backend,
            BackendState::HexeOracle {
                server_url: "https://oast.example".into()
            }
        );
        let json = serde_json::to_string(&state).unwrap();
        assert!(json.contains("\"backend\":\"hexe_oracle\""), "{json}");
        // Another server's state is refused.
        let wrong = rt.block_on(b.restore(ClientState {
            key: SecretKey::from_bytes(&[1; 32]).unwrap(),
            backend: BackendState::HexeOracle {
                server_url: "https://other.example".into(),
            },
        }));
        assert!(matches!(wrong, Err(OastError::StateMismatch(_))));
        let wrong =
            rt.block_on(b.restore(ClientState::new(SecretKey::from_bytes(&[1; 32]).unwrap())));
        assert!(matches!(wrong, Err(OastError::StateMismatch(_))));
    }

    // Regression (K3 review): an `http://` server URL sent the secret key
    // in clear on the first call; the server's refusal came too late.
    #[test]
    fn cleartext_urls_are_refused_except_on_loopback() {
        let make = |url: &str| {
            HexeOracleBackend::new(HexeOracleConfig {
                server_url: Some(url.into()),
                ..HexeOracleConfig::default()
            })
        };
        for bad in [
            "http://oast.example",
            "http://203.0.113.5:8080",
            "http://[2001:db8::1]",
        ] {
            let err = make(bad).unwrap_err().to_string();
            assert!(err.contains("must use https"), "{bad}: {err}");
            assert!(server_url_problem(bad).unwrap().contains("https"), "{bad}");
        }
        assert!(server_url_problem("http://127.0.0.1:1").is_none());
        assert!(server_url_problem("ftp://x").is_some());
        for ok in [
            "http://127.0.0.1:8080",
            "http://localhost",
            "http://[::1]:80",
            "https://oast.example",
        ] {
            assert!(make(ok).is_ok(), "{ok}");
        }
    }

    proptest! {
        #[test]
        fn arbitrary_entries_never_panic(
            host in "[ -~]{0,120}",
            text in proptest::collection::vec(any::<u8>(), 0..400),
            kind in "(dns|http|smtp|x)",
        ) {
            let (_, corr, domain) = setup();
            let v = json!({
                "id": "b-1", "at_ms": u64::MAX, "remote_ip": "192.0.2.1", "remote_port": 1,
                "host": host, "kind": kind, "qtype": 1, "raw": STANDARD.encode(&text),
                "tls": "none", "request": STANDARD.encode(&text), "transcript": String::from_utf8_lossy(&text),
            });
            let _ = map_record(v, &corr, &domain);
        }
    }
}
