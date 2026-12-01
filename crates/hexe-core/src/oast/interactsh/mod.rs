//! The interactsh backend: a client for ProjectDiscovery's open interactsh
//! protocol, usable with public servers and self-hosted `interactsh-server`.
//!
//! Implemented clean-room from the protocol's observable behaviour (see
//! [`wire`] for the messages and [`crypto`] for the scheme):
//!
//! 1. **Register** (`create_client`): generate an RSA-2048 key and a UUID
//!    poll secret, `POST /register` the public key, secret and our 20-char
//!    [`CorrelationId`](super::CorrelationId).
//! 2. **Payloads** are generated locally as `[<custom>.]<correlation
//!    20><nonce 13>.<domain>`: custom data goes in its own label
//!    ([`CustomDataPlacement::Subdomain`]) because the public servers record
//!    nothing for a label longer than the 33-char id. The 20 + 13 split
//!    matches interactsh's default `-cidl 20` / `-cidn 13`; a
//!    self-hosted server started with other lengths will not recognise our
//!    payloads.
//! 3. **Poll**: `GET /poll`; the server returns its per-client AES-256 key
//!    wrapped with our RSA key, plus AES-CTR encrypted interactions, which
//!    are decrypted and mapped (custom data derived from the hostname, never
//!    from server fields). The server deletes what it hands out.
//! 4. **Deregister** ([`InteractshClient::deregister`]) when done.
//!
//! [`ClientState`] persists the server URL, the poll secret and the RSA
//! private key, so a restored client decrypts hits recorded while it was
//! offline. A server that forgot us (restart, eviction) answers polls with
//! "could not get correlation-id"; the client then re-registers the same
//! key/secret and retries once.
//!
//! There is **no default server**. The public ProjectDiscovery servers
//! ([`PUBLIC_SERVERS`]) are listed for settings UIs only; the user must pick
//! one explicitly, since payload hits reveal target IPs to the operator.
//!
//! Interactions of protocols K1 has no kind for (LDAP, FTP, SMB,
//! responder) are skipped and counted in [`InteractshStats::unsupported`].
//!
//! # Live test
//!
//! `tests/oast_interactsh.rs` runs against an in-process mock. The opt-in
//! `tests/oast_interactsh_live.rs` talks to a real server. It is ignored by
//! default and skips unless `HEXE_LIVE_INTERACTSH` is set:
//!
//! ```text
//! HEXE_LIVE_INTERACTSH=https://oast.fun \
//!   cargo test -p hexe-core --test oast_interactsh_live -- --ignored --nocapture
//! ```
//!
//! The server operator sees the interactions that test makes, including your
//! public IP address and your resolver's.

pub mod crypto;
pub mod wire;

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use rsa::RsaPrivateKey;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{
    BackendState, BackendStatus, BoxFuture, ClientState, CustomDataPlacement, IdGenerator,
    Interaction, InteractionBuffer, InteractionFilter, InteractionId, OastBackend, OastClient,
    OastError, Payload, PayloadOptions, SecretBytes, SecretKey, ServerLocation,
};
use crate::http::HttpMessage;
use crate::net::{self, Client, ClientConfig, Scheme, SendOptions, Target, UpstreamTls};

use crypto::AES_KEY_LEN;
use wire::{DeregisterRequest, ErrorResponse, PollResponse, RegisterRequest, Skip};

/// Public interactsh servers run by ProjectDiscovery (for settings UIs and
/// docs; never used implicitly).
pub const PUBLIC_SERVERS: &[&str] = &[
    "oast.pro",
    "oast.live",
    "oast.site",
    "oast.online",
    "oast.fun",
    "oast.me",
];

/// Cap on a poll (or any) response body.
pub const MAX_RESPONSE_BYTES: usize = 16 << 20;
/// Cap on interactions taken from one poll; the rest are dropped (counted).
pub const MAX_INTERACTIONS_PER_POLL: usize = 5_000;
/// Cap on server error text quoted in our errors.
const MAX_ERROR_TEXT: usize = 200;
/// RSA private-key operations allowed in a burst (Marvin hardening, see
/// [`AesState`]).
const UNWRAP_BURST: u32 = 3;
/// One more private-key operation is allowed per this interval.
const UNWRAP_REFILL: Duration = Duration::from_secs(60);

/// Settings of the interactsh backend.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InteractshConfig {
    /// Server URL (`https://oast.example`, `oast.example` = https, or
    /// `http://host:port` for a local server). `None` = not configured.
    pub server_url: Option<String>,
    /// Value of the `Authorization` header for token-protected servers.
    pub token: Option<String>,
    /// Payload domain when it differs from the server URL's host.
    pub payload_domain: Option<String>,
    /// TCP connect + TLS handshake bound.
    pub connect_timeout: Duration,
    /// Bound on a whole request/response exchange.
    pub request_timeout: Duration,
    /// Skip certificate verification (self-signed self-hosted servers).
    pub accept_invalid_certs: bool,
}

impl Default for InteractshConfig {
    fn default() -> Self {
        Self {
            server_url: None,
            token: None,
            payload_domain: None,
            connect_timeout: Duration::from_secs(10),
            request_timeout: Duration::from_secs(20),
            accept_invalid_certs: false,
        }
    }
}

impl fmt::Debug for InteractshConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InteractshConfig")
            .field("server_url", &self.server_url)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .field("payload_domain", &self.payload_domain)
            .field("connect_timeout", &self.connect_timeout)
            .field("request_timeout", &self.request_timeout)
            .field("accept_invalid_certs", &self.accept_invalid_certs)
            .finish()
    }
}

/// Counters of interactions that were received but not returned.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InteractshStats {
    /// Protocols without an [`InteractionKind`](super::InteractionKind)
    /// (LDAP, FTP, SMB, responder, …).
    pub unsupported: u64,
    /// Entries that did not decrypt or parse.
    pub malformed: u64,
    /// Entries without a payload id of ours.
    pub foreign: u64,
    /// Entries beyond [`MAX_INTERACTIONS_PER_POLL`].
    pub over_cap: u64,
    /// Successful re-registrations after the server forgot us.
    pub reregistrations: u64,
}

/// `url` normalised the way a saved client records its server (scheme
/// defaulted to https, host lower-cased, default port and trailing slashes
/// dropped), or `None` if it is not a valid server URL. Two spellings of
/// one server compare equal (the privacy consent is keyed on this).
pub fn normalize_server_url(url: &str) -> Option<String> {
    Endpoint::parse(url).ok().map(|e| e.url)
}

/// Why the client would refuse `url` as its server (`scheme must be http
/// or https`), or `None` if it accepts it: the same check, so the config
/// loader and Settings refuse what the client would (QA-174).
pub fn server_url_problem(url: &str) -> Option<String> {
    match Endpoint::parse(url) {
        Ok(_) => None,
        Err(OastError::Config(m)) => Some(
            m.strip_prefix(BAD_URL_PREFIX)
                .map(str::to_owned)
                .unwrap_or(m),
        ),
        Err(e) => Some(e.to_string()),
    }
}

/// How [`Endpoint::parse`] errors start.
const BAD_URL_PREFIX: &str = "invalid interactsh server URL: ";

/// The parsed server URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Endpoint {
    pub(crate) target: Target,
    /// Path prefix without a trailing slash (usually empty).
    pub(crate) base_path: String,
    /// Normalised URL (the persisted identity of the server).
    pub(crate) url: String,
}

impl Endpoint {
    pub(crate) fn parse(url: &str) -> Result<Self, OastError> {
        let bad = |why: &str| OastError::Config(format!("{BAD_URL_PREFIX}{why}"));
        let url = url.trim();
        if url.is_empty() {
            return Err(bad("empty"));
        }
        if url.bytes().any(|b| b.is_ascii_control() || b == b' ') {
            return Err(bad("contains spaces or control characters"));
        }
        let (scheme, rest) = match url.split_once("://") {
            Some((s, rest)) => (
                Scheme::from_bytes(s.as_bytes())
                    .ok_or_else(|| bad("scheme must be http or https"))?,
                rest,
            ),
            None => (Scheme::Https, url),
        };
        let (authority, path) = match rest.find(['/', '?', '#']) {
            Some(i) => rest.split_at(i),
            None => (rest, ""),
        };
        if path.contains(['?', '#']) {
            return Err(bad("query and fragment are not allowed"));
        }
        if authority.contains('@') {
            return Err(bad("credentials in the URL are not allowed; use the token"));
        }
        let (host, port) = net::parse_authority(authority.as_bytes(), scheme.default_port())
            .ok_or_else(|| bad("bad host or port"))?;
        let host = host.to_ascii_lowercase();
        let base_path = path.trim_end_matches('/').to_owned();
        let target = Target::new(scheme, host, port);
        let url = format!("{target}{base_path}");
        Ok(Self {
            target,
            base_path,
            url,
        })
    }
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
        // The token is a credential: never print it (a derived `Debug`
        // reached it through `InteractshBackend`'s `Debug`).
        f.debug_struct("Inner")
            .field("endpoint", &self.endpoint)
            .field("domain", &self.domain)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .field("request_timeout", &self.request_timeout)
            .finish_non_exhaustive()
    }
}

/// A response we got back (any status).
struct Reply {
    status: u16,
    body: Vec<u8>,
}

/// Failure of one exchange.
enum CallError {
    /// Network trouble: transient.
    Transport(String),
    /// The response was unusable (oversized, unframed).
    Protocol(String),
}

impl Inner {
    async fn call(
        &self,
        method: &str,
        path_and_query: &str,
        body: Option<&[u8]>,
    ) -> Result<Reply, CallError> {
        let mut head = format!(
            "{method} {}{path_and_query} HTTP/1.1\r\nHost: {}\r\nUser-Agent: hexe\r\nAccept: application/json\r\nConnection: close\r\n",
            self.endpoint.base_path,
            self.endpoint.target.authority()
        );
        if let Some(token) = &self.token {
            head.push_str("Authorization: ");
            head.push_str(token);
            head.push_str("\r\n");
        }
        if let Some(body) = body {
            head.push_str("Content-Type: application/json\r\n");
            head.push_str(&format!("Content-Length: {}\r\n", body.len()));
        }
        head.push_str("\r\n");
        let mut raw = head.into_bytes();
        raw.extend_from_slice(body.unwrap_or_default());
        let request = HttpMessage::request(raw);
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

    async fn register(&self, client: &Registration) -> Result<(), OastError> {
        let public_key = crypto::public_key_b64(&client.rsa).map_err(OastError::from)?;
        let body = serde_json::to_vec(&RegisterRequest {
            public_key: &public_key,
            secret_key: &client.secret_uuid,
            correlation_id: client.correlation.as_str(),
        })
        .map_err(|e| OastError::Protocol(e.to_string()))?;
        let reply = self
            .call("POST", "/register", Some(&body))
            .await
            .map_err(|e| match e {
                CallError::Transport(m) => OastError::Unreachable(m),
                CallError::Protocol(m) => OastError::Protocol(m),
            })?;
        match reply.status {
            200 => Ok(()),
            401 | 403 => Err(OastError::Unauthorized(error_text(&reply.body))),
            _ => {
                let msg = error_text(&reply.body);
                // Re-registering a correlation id the server still holds
                // (e.g. after a restore) is fine: the secret is checked on poll.
                if msg.to_ascii_lowercase().contains("already exists") {
                    Ok(())
                } else if reply.status >= 500 {
                    Err(OastError::Unreachable(format!(
                        "server error {}: {msg}",
                        reply.status
                    )))
                } else if matches!(reply.status, 404 | 405) {
                    // QA-2365: the server answered, but has no interactsh
                    // registration endpoint: say that, not "unreachable".
                    Err(OastError::Protocol(format!(
                        "not an interactsh server (POST /register answered {}): check the Oracle server address",
                        reply.status
                    )))
                } else {
                    Err(OastError::Protocol(format!("registration rejected: {msg}")))
                }
            }
        }
    }
}

/// The server's error message (or a sanitised body prefix).
pub(crate) fn error_text(body: &[u8]) -> String {
    let text = serde_json::from_slice::<ErrorResponse>(body)
        .ok()
        .and_then(|e| e.error)
        .unwrap_or_else(|| String::from_utf8_lossy(body).into_owned());
    // Control characters (terminal escapes) and bidi / zero-width format
    // characters (visual spoofing) become spaces.
    let clean: String = text
        .chars()
        .map(|c| {
            let format = matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{2069}' | '\u{feff}');
            if c.is_control() || format {
                ' '
            } else {
                c
            }
        })
        .take(MAX_ERROR_TEXT)
        .collect();
    let clean = clean.trim();
    if clean.is_empty() {
        "(no message)".into()
    } else {
        clean.to_owned()
    }
}

/// Backend for one interactsh server.
#[derive(Debug, Clone)]
pub struct InteractshBackend {
    inner: Arc<Inner>,
}

impl InteractshBackend {
    /// Validates `config` and builds the backend (no network I/O).
    pub fn new(config: InteractshConfig) -> Result<Self, OastError> {
        let url = config
            .server_url
            .as_deref()
            .filter(|u| !u.trim().is_empty())
            .ok_or_else(|| OastError::Config("no interactsh server configured".into()))?;
        let endpoint = Endpoint::parse(url)?;
        let token = config.token.filter(|t| !t.is_empty());
        if let Some(t) = &token {
            if t.bytes().any(|b| b.is_ascii_control() && b != b'\t') {
                return Err(OastError::Config(
                    "interactsh token contains control characters".into(),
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
                UpstreamTls::default()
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

    /// Registers a fresh client (RSA keygen runs on a blocking thread).
    pub async fn create(&self) -> Result<InteractshClient, OastError> {
        let key = SecretKey::generate()?;
        let rsa = tokio::task::spawn_blocking(crypto::generate_rsa)
            .await
            .map_err(|_| OastError::Rng)?
            .map_err(OastError::from)?;
        let client = self.client(key, crypto::new_secret_uuid()?, rsa)?;
        self.inner.register(&client.reg).await?;
        Ok(client)
    }

    /// Restores a client from `state` without network I/O; the first poll
    /// re-registers if the server no longer knows it.
    pub async fn restore(&self, state: ClientState) -> Result<InteractshClient, OastError> {
        let ClientState { key, backend } = state;
        let BackendState::Interactsh {
            server_url,
            secret_uuid,
            rsa_private_key_pkcs8,
        } = backend
        else {
            return Err(OastError::StateMismatch(format!(
                "state is for the {} backend, not interactsh",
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
        if secret_uuid.is_empty()
            || secret_uuid.len() > 128
            || !secret_uuid
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(OastError::InvalidSecretKey(
                "stored interactsh secret is invalid".into(),
            ));
        }
        let der = rsa_private_key_pkcs8.as_bytes().to_vec();
        let der = Zeroizing::new(der);
        let rsa = tokio::task::spawn_blocking(move || crypto::private_key_from_pkcs8(&der))
            .await
            .map_err(|_| OastError::Rng)?
            .map_err(OastError::from)?;
        self.client(key, secret_uuid, rsa)
    }

    fn client(
        &self,
        key: SecretKey,
        secret_uuid: String,
        rsa: RsaPrivateKey,
    ) -> Result<InteractshClient, OastError> {
        let correlation = key.correlation_id();
        let ids = IdGenerator::new(correlation.clone())?;
        let pkcs8 = crypto::private_key_pkcs8(&rsa).map_err(OastError::from)?;
        Ok(InteractshClient {
            key,
            ids,
            backend: self.clone(),
            reg: Registration {
                correlation,
                secret_uuid,
                rsa,
                pkcs8,
            },
            buffer: InteractionBuffer::new(),
            status: Mutex::new(BackendStatus::Ok),
            aes: Mutex::new(AesState {
                cache: None,
                budget: UNWRAP_BURST,
                refilled_at: std::time::Instant::now(),
            }),
            fetch_lock: tokio::sync::Mutex::new(()),
            stats: Stats::default(),
        })
    }
}

impl OastBackend for InteractshBackend {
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

/// What the server knows us by.
struct Registration {
    correlation: super::CorrelationId,
    secret_uuid: String,
    rsa: RsaPrivateKey,
    pkcs8: SecretBytes,
}

impl fmt::Debug for Registration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Registration")
            .field("correlation", &self.correlation)
            .field("secret_uuid", &"<redacted>")
            .field("rsa", &"<redacted>")
            .finish()
    }
}

#[derive(Debug, Default)]
struct Stats {
    unsupported: AtomicU64,
    malformed: AtomicU64,
    foreign: AtomicU64,
    over_cap: AtomicU64,
    reregistrations: AtomicU64,
}

/// The AES key cache and the private-key operation budget.
///
/// interactsh wraps one AES key per registration and returns the same
/// wrapped bytes on every poll, so a legitimate server needs one RSA
/// decryption per (re-)registration. A hostile server or TLS MITM that
/// sends a fresh ciphertext per poll (or forces re-registrations) is
/// probing `rsa`'s non-constant-time decryption (RUSTSEC-2023-0071).
/// Private-key operations therefore come from a token bucket: a burst of
/// [`UNWRAP_BURST`], refilled by one per [`UNWRAP_REFILL`]; a changed key
/// with no token left is refused as a protocol error without decrypting.
struct AesState {
    cache: Option<AesCache>,
    /// Private-key operations currently allowed.
    budget: u32,
    /// When `budget` was last refilled.
    refilled_at: std::time::Instant,
}

impl AesState {
    /// Takes one token, refilling first; `false` when none is left.
    fn take_token(&mut self, now: std::time::Instant) -> bool {
        let elapsed = now.saturating_duration_since(self.refilled_at);
        let earned = elapsed.as_secs() / UNWRAP_REFILL.as_secs().max(1);
        if earned > 0 {
            let earned = u32::try_from(earned).unwrap_or(u32::MAX);
            self.budget = self.budget.saturating_add(earned).min(UNWRAP_BURST);
            self.refilled_at = now;
        }
        if self.budget == 0 {
            return false;
        }
        self.budget -= 1;
        true
    }
}

/// The cached unwrapped AES key, keyed by its wrapped form.
struct AesCache {
    wrapped: String,
    key: Zeroizing<[u8; AES_KEY_LEN]>,
}

/// A client registered with an interactsh server.
pub struct InteractshClient {
    key: SecretKey,
    ids: IdGenerator,
    backend: InteractshBackend,
    reg: Registration,
    buffer: InteractionBuffer,
    status: Mutex<BackendStatus>,
    aes: Mutex<AesState>,
    /// Serialises fetches (one poll / re-register at a time).
    fetch_lock: tokio::sync::Mutex<()>,
    stats: Stats,
}

impl fmt::Debug for InteractshClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InteractshClient")
            .field("key", &self.key)
            .field("server", &self.backend.inner.endpoint.url)
            .field("reg", &self.reg)
            .field("buffered", &self.buffer.len())
            .finish_non_exhaustive()
    }
}

/// Outcome of one poll request.
enum PollOutcome {
    Ok(PollResponse),
    /// The server no longer knows our correlation id.
    Forgotten,
}

impl InteractshClient {
    /// Counters of skipped interactions.
    pub fn stats(&self) -> InteractshStats {
        let s = &self.stats;
        InteractshStats {
            unsupported: s.unsupported.load(Ordering::Relaxed),
            malformed: s.malformed.load(Ordering::Relaxed),
            foreign: s.foreign.load(Ordering::Relaxed),
            over_cap: s.over_cap.load(Ordering::Relaxed),
            reregistrations: s.reregistrations.load(Ordering::Relaxed),
        }
    }

    /// Unregisters from the server; later hits on this client's payloads
    /// are lost. Polling afterwards re-registers.
    pub async fn deregister(&self) -> Result<(), OastError> {
        let _guard = self.fetch_lock.lock().await;
        let body = serde_json::to_vec(&DeregisterRequest {
            correlation_id: self.reg.correlation.as_str(),
            secret_key: &self.reg.secret_uuid,
        })
        .map_err(|e| OastError::Protocol(e.to_string()))?;
        let reply = self
            .backend
            .inner
            .call("POST", "/deregister", Some(&body))
            .await
            .map_err(|e| match e {
                CallError::Transport(m) => OastError::Unreachable(m),
                CallError::Protocol(m) => OastError::Protocol(m),
            })?;
        match reply.status {
            200 => Ok(()),
            401 | 403 => Err(OastError::Unauthorized(error_text(&reply.body))),
            s => Err(OastError::Protocol(format!(
                "deregistration failed ({s}): {}",
                error_text(&reply.body)
            ))),
        }
    }

    fn set_status(&self, new: BackendStatus) {
        let mut status = self.status.lock().unwrap_or_else(|p| p.into_inner());
        // Keep the start of an ongoing outage.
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
        tracing::debug!(target: "hexe::oast", %error, "interactsh poll failed");
        self.set_status(BackendStatus::Unreachable {
            since: SystemTime::now(),
            error,
        });
    }

    async fn poll_once(&self) -> Result<Result<PollOutcome, String>, OastError> {
        let query = format!(
            "/poll?id={}&secret={}",
            self.reg.correlation.as_str(),
            self.reg.secret_uuid
        );
        let reply = match self.backend.inner.call("GET", &query, None).await {
            Ok(r) => r,
            Err(CallError::Transport(m)) => return Ok(Err(m)),
            Err(CallError::Protocol(m)) => return Err(OastError::Protocol(m)),
        };
        match reply.status {
            200 => serde_json::from_slice::<PollResponse>(&reply.body)
                .map(|r| Ok(PollOutcome::Ok(r)))
                .map_err(|_| OastError::Protocol("poll response is not valid JSON".into())),
            401 | 403 => Err(OastError::Unauthorized(error_text(&reply.body))),
            s if s >= 500 => Ok(Err(format!(
                "server error {s}: {}",
                error_text(&reply.body)
            ))),
            _ => {
                let msg = error_text(&reply.body);
                if msg
                    .to_ascii_lowercase()
                    .contains("could not get correlation-id")
                {
                    Ok(Ok(PollOutcome::Forgotten))
                } else {
                    Err(OastError::Protocol(format!("poll rejected: {msg}")))
                }
            }
        }
    }

    /// Fetches new interactions into the buffer. Transport failures only
    /// change the status; protocol failures are errors.
    async fn fetch(&self) -> Result<(), OastError> {
        let _guard = self.fetch_lock.lock().await;
        let result = self.fetch_locked().await;
        if let Err(e) = &result {
            // Permanent problems are visible in the status too.
            self.set_status(BackendStatus::Unreachable {
                since: SystemTime::now(),
                error: e.to_string(),
            });
        }
        result
    }

    async fn fetch_locked(&self) -> Result<(), OastError> {
        let mut response = match self.poll_once().await? {
            Err(transport) => {
                self.unreachable(transport);
                return Ok(());
            }
            Ok(PollOutcome::Ok(r)) => r,
            Ok(PollOutcome::Forgotten) => {
                match self.backend.inner.register(&self.reg).await {
                    Ok(()) => {}
                    Err(OastError::Unreachable(m)) => {
                        self.unreachable(m);
                        return Ok(());
                    }
                    Err(e) => return Err(e),
                }
                self.stats.reregistrations.fetch_add(1, Ordering::Relaxed);
                match self.poll_once().await? {
                    Err(transport) => {
                        self.unreachable(transport);
                        return Ok(());
                    }
                    Ok(PollOutcome::Ok(r)) => r,
                    Ok(PollOutcome::Forgotten) => {
                        return Err(OastError::Protocol(
                            "server forgot the client right after re-registering".into(),
                        ))
                    }
                }
            }
        };
        let data = response.data.take().unwrap_or_default();
        let extra = response.extra.take().unwrap_or_default();
        let aes = if data.is_empty() {
            None
        } else {
            let wrapped = response.aes_key.as_deref().ok_or_else(|| {
                OastError::Protocol("poll response has interactions but no AES key".into())
            })?;
            Some(self.aes_key(wrapped).await?)
        };
        let correlation = self.reg.correlation.clone();
        let domain = self.backend.inner.domain.clone();
        let (batch, delta) = tokio::task::spawn_blocking(move || {
            decode_batch(aes.as_deref(), data, extra, &correlation, &domain)
        })
        .await
        .map_err(|_| OastError::Protocol("interaction decoding task failed".into()))?;
        self.stats.add(&delta);
        self.buffer.extend(batch);
        self.set_status(BackendStatus::Ok);
        Ok(())
    }

    /// The AES key for `wrapped`, unwrapping (on a blocking thread) only
    /// when it changed.
    async fn aes_key(&self, wrapped: &str) -> Result<Zeroizing<[u8; AES_KEY_LEN]>, OastError> {
        if wrapped.len() > 4096 {
            return Err(crypto::CryptoError::AesKeyUnwrap.into());
        }
        {
            let mut st = self.aes.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(c) = st.cache.as_ref().filter(|c| c.wrapped == wrapped) {
                return Ok(c.key.clone());
            }
            // The token is spent whether or not the unwrap succeeds.
            if !st.take_token(std::time::Instant::now()) {
                return Err(OastError::Protocol(
                    "server keeps changing its AES key; refusing to decrypt it for now".into(),
                ));
            }
        }
        let rsa = self.reg.rsa.clone();
        let w = wrapped.to_owned();
        let key = tokio::task::spawn_blocking(move || crypto::unwrap_aes_key(&rsa, &w))
            .await
            .map_err(|_| OastError::Protocol("AES key unwrap task failed".into()))?
            .map_err(OastError::from)?;
        self.aes.lock().unwrap_or_else(|p| p.into_inner()).cache = Some(AesCache {
            wrapped: wrapped.to_owned(),
            key: key.clone(),
        });
        Ok(key)
    }
}

impl Stats {
    fn add(&self, d: &InteractshStats) {
        self.unsupported.fetch_add(d.unsupported, Ordering::Relaxed);
        self.malformed.fetch_add(d.malformed, Ordering::Relaxed);
        self.foreign.fetch_add(d.foreign, Ordering::Relaxed);
        self.over_cap.fetch_add(d.over_cap, Ordering::Relaxed);
    }
}

/// The id of one entry of a poll response, given the content ids already
/// `seen` in it (QA-29).
///
/// interactsh has no per-interaction id, so the id is a hash of the
/// decrypted JSON. Dedup rule:
/// - **Within one poll response**, identical entries are separate events:
///   the server appends every hit to the client's list and hands the list
///   out (and clears it) on a poll, so two equal entries in one answer are
///   two hits it recorded (two lookups from one resolver inside the
///   timestamp resolution). The second gets `<hash>-2`, the third `-3`.
/// - **Across responses**, an equal id is a re-delivery and dedups in the
///   store (`UNIQUE` id): a batch the store refused is retried with the
///   same ids, and a server that hands a list out again (a poll answer
///   lost on the way back, then served again) yields the same entries in
///   the same order, so the same ids. A new hit with byte-identical JSON in
///   a later poll would need the same nanosecond timestamp the server
///   stamps, so is not a practical concern.
fn occurrence_id(
    seen: &mut std::collections::HashMap<InteractionId, u32>,
    id: InteractionId,
) -> InteractionId {
    let n = seen.entry(id.clone()).or_insert(0);
    *n = n.saturating_add(1);
    if *n == 1 {
        id
    } else {
        InteractionId::new(format!("{id}-{n}"))
    }
}

/// Decrypts and maps one poll's entries (CPU-bound; runs on a blocking
/// thread). Encrypted `data` comes first, then plaintext `extra`; at most
/// [`MAX_INTERACTIONS_PER_POLL`] entries are processed in total.
fn decode_batch(
    aes: Option<&[u8; AES_KEY_LEN]>,
    data: Vec<String>,
    extra: Vec<String>,
    correlation: &super::CorrelationId,
    domain: &ServerLocation,
) -> (Vec<Interaction>, InteractshStats) {
    let mut stats = InteractshStats::default();
    let total = data.len().saturating_add(extra.len());
    stats.over_cap = total.saturating_sub(MAX_INTERACTIONS_PER_POLL) as u64;
    let encrypted = data.into_iter().map(|e| (true, e));
    let plain = extra.into_iter().map(|e| (false, e));
    let mut out = Vec::new();
    // How often each content id came up in this response (QA-29).
    let mut seen = std::collections::HashMap::new();
    for (is_encrypted, entry) in encrypted.chain(plain).take(MAX_INTERACTIONS_PER_POLL) {
        let plaintext = if is_encrypted {
            match aes.map(|k| crypto::decrypt_entry(k, &entry)) {
                Some(Ok(p)) => Zeroizing::new(p),
                _ => {
                    stats.malformed += 1;
                    continue;
                }
            }
        } else {
            Zeroizing::new(entry.into_bytes())
        };
        match wire::parse_interaction(&plaintext, correlation, domain) {
            Ok(mut i) => {
                i.id = occurrence_id(&mut seen, i.id);
                out.push(i);
            }
            Err(Skip::Unsupported) => stats.unsupported += 1,
            Err(Skip::Foreign) => stats.foreign += 1,
            Err(Skip::Malformed) => stats.malformed += 1,
        }
    }
    if stats != InteractshStats::default() {
        tracing::debug!(target: "hexe::oast", ?stats, "interactsh entries skipped");
    }
    (out, stats)
}

impl OastClient for InteractshClient {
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
        // Validate before consuming an id.
        let custom = super::validate_custom_data(custom_data)?;
        // interactsh servers only attribute a label that is exactly the
        // 33-char id (observed on oast.fun), so custom data gets its own
        // label. Literal-IP servers keep the one-label path form.
        let placement = if self.backend.inner.domain.is_literal_ip {
            CustomDataPlacement::Suffix
        } else {
            CustomDataPlacement::Subdomain
        };
        Ok(Payload::new(self.ids.next_id()?, custom.as_deref(), server)?.with_placement(placement))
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
            backend: BackendState::Interactsh {
                server_url: self.backend.inner.endpoint.url.clone(),
                secret_uuid: self.reg.secret_uuid.clone(),
                rsa_private_key_pkcs8: self.reg.pkcs8.clone(),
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
        Box::pin(InteractshClient::deregister(self))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine as _;

    fn backend(url: &str) -> Result<InteractshBackend, OastError> {
        InteractshBackend::new(InteractshConfig {
            server_url: Some(url.into()),
            ..InteractshConfig::default()
        })
    }

    /// QA-174: the loader's check is the client's, reason only.
    #[test]
    fn server_url_problem_is_the_clients_check() {
        assert_eq!(server_url_problem("https://oast.example"), None);
        assert_eq!(
            server_url_problem("ftp://x").as_deref(),
            Some("scheme must be http or https")
        );
        assert_eq!(
            server_url_problem("http://evil.com\\@127.0.0.1").as_deref(),
            Some("credentials in the URL are not allowed; use the token")
        );
        assert!(backend("http://evil.com\\@127.0.0.1").is_err());
    }

    #[test]
    fn endpoint_parsing_and_normalisation() {
        let cases = [
            ("oast.example", "https://oast.example", 443),
            ("HTTPS://OAST.Example:443/", "https://oast.example", 443),
            ("http://127.0.0.1:8080", "http://127.0.0.1:8080", 8080),
            ("https://[::1]:9443/base/", "https://[::1]:9443/base", 9443),
        ];
        for (input, url, port) in cases {
            let e = Endpoint::parse(input).unwrap();
            assert_eq!(e.url, url, "{input}");
            assert_eq!(e.target.port, port, "{input}");
        }
        for bad in [
            "",
            "ftp://x",
            "https://",
            "https://a b",
            "https://u:p@host",
            "https://host/?q=1",
            "https://host:99999",
            "https://ho\nst",
        ] {
            assert!(
                matches!(Endpoint::parse(bad), Err(OastError::Config(_))),
                "{bad}"
            );
            assert_eq!(normalize_server_url(bad), None, "{bad}");
        }
        // One server, many spellings (the privacy consent's key; QA K7).
        for same in [
            "oast.fun",
            "https://oast.fun",
            "https://oast.fun/",
            "https://oast.fun//",
            "HTTPS://OAST.FUN",
            "https://oast.fun:443",
            "  https://oast.fun/ ",
        ] {
            assert_eq!(
                normalize_server_url(same).as_deref(),
                Some("https://oast.fun"),
                "{same}"
            );
        }
        for other in [
            "http://oast.fun",
            "https://oast.fun:8443",
            "https://oast.pro",
        ] {
            assert_ne!(
                normalize_server_url(other).as_deref(),
                Some("https://oast.fun"),
                "{other}"
            );
        }
    }

    #[test]
    fn config_requires_a_server_and_validates() {
        assert!(matches!(
            InteractshBackend::new(InteractshConfig::default()),
            Err(OastError::Config(_))
        ));
        assert!(matches!(backend("  "), Err(OastError::Config(_))));
        let b = backend("oast.example").unwrap();
        assert_eq!(b.server_url(), "https://oast.example");
        assert_eq!(b.domain(), &ServerLocation::new("oast.example"));
        let bad_token = InteractshBackend::new(InteractshConfig {
            server_url: Some("oast.example".into()),
            token: Some("a\r\nX-Injected: 1".into()),
            ..InteractshConfig::default()
        });
        assert!(matches!(bad_token, Err(OastError::Config(_))));
        let custom = InteractshBackend::new(InteractshConfig {
            server_url: Some("http://10.0.0.1:80".into()),
            payload_domain: Some("OAST.Corp.".into()),
            ..InteractshConfig::default()
        })
        .unwrap();
        assert_eq!(custom.domain().address, "oast.corp");
        let bad_domain = InteractshBackend::new(InteractshConfig {
            server_url: Some("oast.example".into()),
            payload_domain: Some("a/b".into()),
            ..InteractshConfig::default()
        });
        assert!(matches!(bad_domain, Err(OastError::Config(_))));
    }

    #[test]
    fn config_debug_redacts_token_and_serde_round_trips() {
        let cfg = InteractshConfig {
            server_url: Some("https://oast.example".into()),
            token: Some("s3cr3t-token".into()),
            ..InteractshConfig::default()
        };
        let dbg = format!("{cfg:?}");
        assert!(!dbg.contains("s3cr3t"), "{dbg}");
        let back: InteractshConfig =
            serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(back, cfg);
        // Missing fields take defaults; no server by default.
        let empty: InteractshConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(empty, InteractshConfig::default());
        assert_eq!(empty.server_url, None);
    }

    /// Regression (K2 review): `InteractshBackend`'s derived `Debug`
    /// printed the auth token through `Inner`.
    #[test]
    fn backend_debug_redacts_token() {
        let b = InteractshBackend::new(InteractshConfig {
            server_url: Some("https://oast.example".into()),
            token: Some("s3cr3t-token".into()),
            ..InteractshConfig::default()
        })
        .unwrap();
        for dbg in [format!("{b:?}"), format!("{b:#?}")] {
            assert!(!dbg.contains("s3cr3t"), "{dbg}");
            assert!(dbg.contains("<redacted>"), "{dbg}");
        }
    }

    #[test]
    fn error_text_is_sanitised_and_capped() {
        assert_eq!(error_text(br#"{"error":"bad\nthing"}"#), "bad thing");
        assert_eq!(error_text(b""), "(no message)");
        let long = "x".repeat(10_000);
        assert_eq!(error_text(long.as_bytes()).len(), MAX_ERROR_TEXT);
        assert_eq!(error_text(&[0xff, 0x1b, b'a']), "\u{fffd} a");
        assert_eq!(error_text("a\u{202e}b\u{200b}c".as_bytes()), "a b c");
    }

    /// Regression (K2 review, Marvin hardening): a server that sends a new
    /// wrapped AES key on every poll gets [`UNWRAP_BURST`] RSA decryptions,
    /// then one per [`UNWRAP_REFILL`].
    #[tokio::test]
    async fn changed_aes_keys_are_rate_limited() {
        let rsa = crypto::tests::test_key();
        let state = ClientState {
            key: SecretKey::from_bytes(&[3; 32]).unwrap(),
            backend: BackendState::Interactsh {
                server_url: "http://127.0.0.1:9".into(),
                secret_uuid: crypto::new_secret_uuid().unwrap(),
                rsa_private_key_pkcs8: crypto::private_key_pkcs8(rsa).unwrap(),
            },
        };
        let client = backend("http://127.0.0.1:9")
            .unwrap()
            .restore(state)
            .await
            .unwrap();
        let public = rsa.to_public_key();
        let w1 = crypto::tests::wrap_aes_key(&public, &[1; 32]);
        let w2 = crypto::tests::wrap_aes_key(&public, &[2; 32]);
        assert_eq!(*client.aes_key(&w1).await.unwrap(), [1; 32]);
        // Same ciphertext: cached, no token needed.
        for _ in 0..10 {
            assert_eq!(*client.aes_key(&w1).await.unwrap(), [1; 32]);
        }
        // Two more changed keys fit the burst (a failed unwrap costs too).
        assert!(client.aes_key(&STANDARD.encode([0u8; 256])).await.is_err());
        assert_eq!(*client.aes_key(&w2).await.unwrap(), [2; 32]);
        // Now changed keys are refused without decrypting.
        assert!(matches!(
            client.aes_key(&w1).await,
            Err(OastError::Protocol(m)) if m.contains("keeps changing")
        ));
        assert_eq!(*client.aes_key(&w2).await.unwrap(), [2; 32]);
        // One refill interval later, exactly one more.
        {
            let mut st = client.aes.lock().unwrap();
            st.refilled_at = st.refilled_at.checked_sub(UNWRAP_REFILL).unwrap();
        }
        assert_eq!(*client.aes_key(&w1).await.unwrap(), [1; 32]);
        assert!(client.aes_key(&w2).await.is_err());
    }

    /// JSON bombs (deep nesting, huge numbers, wrong types) in a poll
    /// response or a decrypted entry are errors / skips, never panics or
    /// stack overflows.
    #[test]
    fn json_bombs_are_refused() {
        let corr = SecretKey::from_bytes(&[9; 32]).unwrap().correlation_id();
        let domain = ServerLocation::new("oast.example");
        let deep = format!("{}{}", "[".repeat(200_000), "]".repeat(200_000));
        let bombs = [
            format!(r#"{{"data":{deep}}}"#),
            format!(r#"{{"aes_key":1{}}}"#, "9".repeat(100_000)),
            r#"{"data":[1e999999999]}"#.to_owned(),
            r#"{"data":{"a":"b"},"extra":7}"#.to_owned(),
        ];
        for b in &bombs {
            assert!(serde_json::from_slice::<PollResponse>(b.as_bytes()).is_err());
        }
        // Deep nesting in an ignored field: serde skips it iteratively.
        let ignored = format!(r#"{{"x":{deep},"data":[]}}"#);
        let _ = serde_json::from_slice::<PollResponse>(ignored.as_bytes());
        // Within an entry: unknown deep field, huge number, wrong type.
        let entries = vec![
            format!(r#"{{"protocol":"dns","asninfo":{deep}}}"#),
            format!(
                r#"{{"protocol":"dns","timestamp":1{}}}"#,
                "0".repeat(100_000)
            ),
            r#"{"protocol":["dns"]}"#.to_owned(),
        ];
        let (out, stats) = decode_batch(None, Vec::new(), entries, &corr, &domain);
        assert!(out.is_empty());
        assert_eq!(stats.malformed + stats.foreign, 3);
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(256))]

        /// Arbitrary `data` / `extra` strings (base64 of any size or not
        /// base64 at all) never panic, are all accounted for, and never
        /// yield a foreign payload.
        #[test]
        fn decode_batch_never_panics(
            key in proptest::array::uniform32(proptest::prelude::any::<u8>()),
            data in proptest::collection::vec(".{0,64}", 0..8),
            data_bytes in proptest::collection::vec(
                proptest::collection::vec(proptest::prelude::any::<u8>(), 0..80), 0..8),
            extra in proptest::collection::vec(".{0,120}", 0..8),
        ) {
            let corr = SecretKey::from_bytes(&[9; 32]).unwrap().correlation_id();
            let domain = ServerLocation::new("oast.example");
            let mut data = data;
            data.extend(data_bytes.iter().map(|b| STANDARD.encode(b)));
            let (out, stats) =
                decode_batch(Some(&key), data.clone(), extra.clone(), &corr, &domain);
            proptest::prop_assert!(out.iter().all(|i| i.payload_id.belongs_to(&corr)));
            let counted = out.len() as u64 + stats.malformed + stats.foreign + stats.unsupported;
            proptest::prop_assert_eq!(counted, (data.len() + extra.len()) as u64);
            let _ = decode_batch(None, data, extra, &corr, &domain);
        }
    }

    #[test]
    fn unwrap_token_bucket_refills_and_caps() {
        let t0 = std::time::Instant::now();
        let mut st = AesState {
            cache: None,
            budget: UNWRAP_BURST,
            refilled_at: t0,
        };
        for _ in 0..UNWRAP_BURST {
            assert!(st.take_token(t0));
        }
        assert!(!st.take_token(t0));
        assert!(!st.take_token(t0 + UNWRAP_REFILL / 2));
        assert!(st.take_token(t0 + UNWRAP_REFILL));
        assert!(!st.take_token(t0 + UNWRAP_REFILL));
        // A long idle period refills to the burst, not beyond.
        let later = t0 + UNWRAP_REFILL * 1000;
        for _ in 0..UNWRAP_BURST {
            assert!(st.take_token(later));
        }
        assert!(!st.take_token(later));
    }

    #[test]
    fn decode_batch_caps_and_counts() {
        let corr = SecretKey::from_bytes(&[9; 32]).unwrap().correlation_id();
        let id = IdGenerator::new(corr.clone()).unwrap().next_id().unwrap();
        let domain = ServerLocation::new("oast.example");
        let aes = [1u8; 32];
        let good = format!(r#"{{"protocol":"dns","unique-id":"{id}"}}"#);
        let data = vec![
            crypto::tests::encrypt_entry(&aes, [0; 16], good.as_bytes()),
            crypto::tests::encrypt_entry(&aes, [1; 16], br#"{"protocol":"ldap"}"#),
            "!!notbase64".into(),
            crypto::tests::encrypt_entry(&aes, [2; 16], b"garbage"),
        ];
        let foreign = format!(r#"{{"protocol":"dns","unique-id":"{}"}}"#, "a".repeat(33));
        let (out, stats) = decode_batch(
            Some(&aes),
            data,
            vec![good.clone(), foreign],
            &corr,
            &domain,
        );
        assert_eq!(out.len(), 2);
        assert_eq!(
            stats,
            InteractshStats {
                unsupported: 1,
                malformed: 2,
                foreign: 1,
                ..InteractshStats::default()
            }
        );
        // Without a key, encrypted entries are malformed; extra still works.
        let (out, stats) = decode_batch(
            None,
            vec!["AAAA".into()],
            vec![good.clone()],
            &corr,
            &domain,
        );
        assert_eq!((out.len(), stats.malformed), (1, 1));
        // Over the cap.
        let many = vec![good; MAX_INTERACTIONS_PER_POLL + 3];
        let (out, stats) = decode_batch(None, Vec::new(), many, &corr, &domain);
        assert_eq!(out.len(), MAX_INTERACTIONS_PER_POLL);
        assert_eq!(stats.over_cap, 3);
    }

    /// QA-29: identical entries in one poll answer are separate hits and
    /// get distinct ids; the same answer decoded again (a re-delivery)
    /// yields the same ids, so the store keeps each hit once.
    #[tokio::test]
    async fn identical_hits_in_one_poll_are_kept_and_redelivery_dedups() {
        let corr = SecretKey::from_bytes(&[9; 32]).unwrap().correlation_id();
        let id = IdGenerator::new(corr.clone()).unwrap().next_id().unwrap();
        let domain = ServerLocation::new("oast.example");
        let hit = format!(
            r#"{{"protocol":"dns","unique-id":"{id}","full-id":"{id}","q-type":"A","remote-address":"10.0.0.1","timestamp":"2026-10-31T12:00:00Z","raw-request":"q"}}"#
        );
        let other = hit.replace("10.0.0.1", "10.0.0.2");
        let entries = vec![hit.clone(), hit.clone(), other, hit];
        let (out, _) = decode_batch(None, Vec::new(), entries.clone(), &corr, &domain);
        let ids: Vec<&str> = out.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids.len(), 4);
        assert_eq!(ids[1], format!("{}-2", ids[0]));
        assert_eq!(ids[3], format!("{}-3", ids[0]));
        assert!(!ids[2].contains('-'), "a different hit keeps its own id");
        let (again, _) = decode_batch(None, Vec::new(), entries, &corr, &domain);
        assert_eq!(
            again.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            ids,
            "a re-delivery maps to the same ids"
        );
        let store = super::super::OastStore::open_in_memory().await.unwrap();
        let now = |v: Vec<Interaction>| v.into_iter().map(|i| (i, SystemTime::now())).collect();
        assert_eq!(store.insert_interactions(now(out)).await.unwrap().len(), 4);
        let again = store.insert_interactions(now(again)).await.unwrap();
        assert_eq!(again.len(), 0, "dedup");
    }
}
