//! The real model transport (design note §3.2–§3.4, §7): one
//! [`ModelTransport`] over the driver's **own** [`Client`].
//!
//! - The endpoint is resolved and checked **once** per transport
//!   ([`endpoint::resolve_checked`]: loopback by literal, `localhost`
//!   rebinding refused, HEXE's own listeners refused); every round then
//!   connects to that checked address with [`Client::connect_addr`] (never by
//!   name) and [`endpoint::check_peer`] holds for it.
//! - One fresh connection per round, `Connection: close`: a connection is
//!   never reused after a round, failed or not.
//! - TLS is [`UpstreamTls::Verify`] (bundled roots plus `[apprentice]
//!   ca_file`); HEXE's MITM CA and `[proxy] upstream_tls_verify` never apply.
//!   ALPN `http/1.1` only.
//! - No redirect is followed (the status is returned as it is), no proxy
//!   environment variable is read (the client dials the address itself).
//! - `Authorization: Bearer <key>` goes only to the configured authority, and
//!   never over plain `http` to a remote host. The key never reaches a log
//!   line, a message or an error.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::CertificateDer;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use crate::creds::Secret;
use crate::http::HttpMessage;
use crate::net::{Client, ClientConfig, NetError, ResponseStream, StreamOptions, UpstreamTls};

use super::endpoint::{self, Endpoint, Policy, Resolver};
use super::run::{
    ModelBody, ModelReply, ModelTransport, TransportError, CONNECT_TIMEOUT, MAX_RESPONSE_HEAD,
};

/// Largest `[apprentice] ca_file` read (§11).
pub const MAX_CA_FILE: usize = 1024 * 1024;

/// How much later than the loop's idle timer the socket's own fires.
const IDLE_BACKSTOP: Duration = Duration::from_secs(5);

/// Why a model client could not be built.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ClientError {
    /// `ca_file` holds no certificate, or one that does not parse.
    #[error("ca_file holds no usable PEM certificate")]
    BadCa,
    /// `ca_file` is larger than [`MAX_CA_FILE`].
    #[error("ca_file is larger than 1 MiB")]
    CaTooLarge,
    /// The TLS configuration was refused.
    #[error("tls configuration: {0}")]
    Tls(String),
}

/// The driver's own client: TLS verified against the bundled roots plus the
/// certificates of `ca_pem` (the contents of `ca_file`), HTTP/1.1 only.
pub fn model_client(ca_pem: Option<&[u8]>, idle: Duration) -> Result<Client, ClientError> {
    let mut extra_roots: Vec<CertificateDer<'static>> = Vec::new();
    if let Some(pem) = ca_pem {
        if pem.len() > MAX_CA_FILE {
            return Err(ClientError::CaTooLarge);
        }
        for cert in CertificateDer::pem_slice_iter(pem) {
            extra_roots.push(cert.map_err(|_| ClientError::BadCa)?);
        }
        if extra_roots.is_empty() {
            return Err(ClientError::BadCa);
        }
    }
    Client::new(ClientConfig {
        connect_timeout: CONNECT_TIMEOUT,
        read_timeout: idle + IDLE_BACKSTOP,
        tls: UpstreamTls::Verify { extra_roots },
        max_head: MAX_RESPONSE_HEAD,
        max_response_body: super::run::MAX_ROUND_BYTES,
        // The driver enforces its own, stricter endpoint policy (classify,
        // resolve once, `connect_addr` to the checked address, `check_peer`),
        // so the client-level policy stays open here. Example mode must not
        // run the driver at all (QA-1700).
        connect: crate::net::ConnectPolicy::Any,
        probe: None,
        // The model's traffic is not the user's.
        watch: crate::net::SendWatch::default(),
        // Always direct: the key goes only to the address checked above.
        upstream: crate::net::Upstream::default(),
        known_as: None,
    })
    .map_err(|e| ClientError::Tls(e.to_string()))
}

/// What one transport is built with.
#[derive(Debug)]
pub struct HttpTransportConfig {
    /// The driver's own client ([`model_client`]).
    pub client: Client,
    /// The configured endpoint.
    pub endpoint: Endpoint,
    /// The remote and own-listener policy.
    pub policy: Policy,
    /// The API key, if one is used.
    pub key: Option<Secret>,
    /// Cancels every connect and read.
    pub cancel: CancellationToken,
    /// Bound on waiting for a reply head.
    pub head_timeout: Duration,
    /// Bound on each idle read.
    pub idle_timeout: Duration,
    /// Most body bytes of one round.
    pub max_body: usize,
}

/// The real [`ModelTransport`] (see the module docs).
#[derive(Debug)]
pub struct HttpTransport<R: Resolver> {
    cfg: HttpTransportConfig,
    resolver: R,
    /// The checked address, resolved on the first round.
    addr: tokio::sync::Mutex<Option<SocketAddr>>,
    /// Every address this transport connected to (the egress tests read it).
    dialled: Arc<Mutex<Vec<SocketAddr>>>,
}

impl<R: Resolver> HttpTransport<R> {
    /// A transport for `cfg`, resolving names through `resolver`.
    pub fn new(cfg: HttpTransportConfig, resolver: R) -> Self {
        Self {
            cfg,
            resolver,
            addr: tokio::sync::Mutex::new(None),
            dialled: Arc::default(),
        }
    }

    /// The addresses connected to so far (shared; for tests and audits).
    pub fn dialled(&self) -> Arc<Mutex<Vec<SocketAddr>>> {
        self.dialled.clone()
    }

    /// Whether the key may go on the wire to this endpoint.
    fn sends_key(&self) -> bool {
        self.cfg.key.as_ref().is_some_and(|k| !k.is_empty())
            && !self.cfg.endpoint.is_remote_plaintext()
    }

    async fn checked_addr(&self) -> Result<SocketAddr, TransportError> {
        let mut slot = self.addr.lock().await;
        if let Some(a) = *slot {
            return Ok(a);
        }
        let addr = endpoint::resolve_checked(&self.cfg.endpoint, &self.cfg.policy, &self.resolver)
            .await
            .map_err(|r| TransportError::Refused(r.to_string()))?;
        endpoint::check_peer(&self.cfg.endpoint, addr)
            .map_err(|r| TransportError::Refused(r.to_string()))?;
        *slot = Some(addr);
        Ok(addr)
    }

    /// The request bytes, built in a wiped buffer (the key is in it).
    fn request(&self, body: &[u8]) -> Zeroizing<Vec<u8>> {
        let ep = &self.cfg.endpoint;
        let mut out = Zeroizing::new(Vec::with_capacity(body.len() + 512));
        let head = format!(
            "POST {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: hexe/{}\r\nContent-Type: application/json\r\nAccept: text/event-stream, application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
            ep.chat_path(),
            ep.target().authority(),
            crate::VERSION,
            body.len()
        );
        out.extend_from_slice(head.as_bytes());
        if self.sends_key() {
            if let Some(key) = &self.cfg.key {
                out.extend_from_slice(b"Authorization: Bearer ");
                out.extend_from_slice(key.expose().as_bytes());
                out.extend_from_slice(b"\r\n");
            }
        }
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(body);
        out
    }
}

/// A reply body read piece by piece; dropping it closes the connection.
#[derive(Debug)]
pub struct StreamBody(ResponseStream);

impl ModelBody for StreamBody {
    async fn next(&mut self) -> Result<Option<Bytes>, TransportError> {
        self.0.next_data().await.map_err(net_error)
    }
}

impl<R: Resolver> ModelTransport for HttpTransport<R> {
    type Body = StreamBody;

    async fn post(&self, body: Vec<u8>) -> Result<ModelReply<StreamBody>, TransportError> {
        // A key with a byte a header cannot carry (a trailing newline from a
        // pasted or `$(cat …)`-less env value, or CR/LF on purpose) would
        // split the request head: refused before any socket (QA-1742).
        if self.sends_key()
            && self
                .cfg
                .key
                .as_ref()
                .is_some_and(|k| !header_safe(k.expose().as_bytes()))
        {
            return Err(TransportError::Refused(
                "the API key holds a character an HTTP header cannot carry (a line break or control character) · set it again"
                    .into(),
            ));
        }
        let addr = self.checked_addr().await?;
        self.dialled
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(addr);
        let target = self.cfg.endpoint.target();
        let cancel = self.cfg.cancel.clone();
        let conn = tokio::select! {
            _ = cancel.cancelled() => return Err(TransportError::Closed),
            c = self.cfg.client.connect_addr(&target, addr) => c.map_err(net_error)?,
        };
        let message = keyed_message(self.request(&body));
        let opts = StreamOptions {
            cancel: Some(cancel),
            head_timeout: Some(self.cfg.head_timeout),
            // The loop's own idle timer decides (§6 `stopped responding`);
            // the socket's is a backstop a little later.
            idle_timeout: Some(self.cfg.idle_timeout + IDLE_BACKSTOP),
            max_head: Some(MAX_RESPONSE_HEAD),
            max_body: Some(self.cfg.max_body),
        };
        let sent = conn.send_streaming(&message, &opts).await;
        // Wiped whether the send worked or not (QA-1748).
        let _ = wipe_message(message);
        let stream = sent.map_err(net_error)?;
        let status = stream.status().unwrap_or(0);
        let content_type = stream
            .head()
            .header_value("content-type")
            .map(|v| String::from_utf8_lossy(v).into_owned());
        tracing::debug!(
            host = %self.cfg.endpoint.label(),
            status,
            request_bytes = body.len(),
            "apprentice model reply head"
        );
        Ok(ModelReply {
            status,
            content_type,
            body: StreamBody(stream),
        })
    }
}

/// Most bytes of a `/models` reply read (Settings' Test connection).
pub const MAX_MODELS_BODY: usize = 256 * 1024;
/// Most model ids kept from a `/models` reply.
pub const MAX_MODELS: usize = 32;
/// Longest model id kept (longer ids are skipped, never cut).
pub const MAX_MODEL_ID: usize = 128;

/// What `GET <prefix>/models` answered (Settings' `[ Test connection ]`,
/// playtest #9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelList {
    /// The reply status (a server without `/models` answers 404).
    pub status: u16,
    /// The model ids it lists (OpenAI `data[].id` or Ollama
    /// `models[].name`), at most [`MAX_MODELS`], each printable and at most
    /// [`MAX_MODEL_ID`] bytes; empty when the reply lists none.
    pub models: Vec<String>,
}

/// The model ids in a `/models` reply body: OpenAI's `{"data":[{"id":…}]}`
/// or Ollama's `{"models":[{"name":…}]}`. Anything else is no ids. Ids with
/// a control character or over [`MAX_MODEL_ID`] bytes are skipped.
pub fn parse_models(body: &[u8]) -> Vec<String> {
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(body) else {
        return Vec::new();
    };
    let list = |key: &str, field: &str| -> Vec<String> {
        v.get(key)
            .and_then(serde_json::Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|m| m.get(field).and_then(serde_json::Value::as_str))
                    .filter(|id| {
                        !id.is_empty()
                            && id.len() <= MAX_MODEL_ID
                            && !id.chars().any(char::is_control)
                    })
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut out = list("data", "id");
    if out.is_empty() {
        out = list("models", "name");
    }
    out.dedup();
    out.truncate(MAX_MODELS);
    out
}

impl<R: Resolver> HttpTransport<R> {
    /// `GET <prefix>/models` over the same checked address, client, TLS and
    /// key rules as a round (one fresh connection, no redirect followed,
    /// the body capped at [`MAX_MODELS_BODY`]). Settings' Test connection.
    pub async fn list_models(&self) -> Result<ModelList, TransportError> {
        if self.sends_key()
            && self
                .cfg
                .key
                .as_ref()
                .is_some_and(|k| !header_safe(k.expose().as_bytes()))
        {
            return Err(TransportError::Refused(
                "the API key holds a character an HTTP header cannot carry (a line break or control character) · set it again"
                    .into(),
            ));
        }
        let addr = self.checked_addr().await?;
        self.dialled
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(addr);
        let target = self.cfg.endpoint.target();
        let cancel = self.cfg.cancel.clone();
        let conn = tokio::select! {
            _ = cancel.cancelled() => return Err(TransportError::Closed),
            c = self.cfg.client.connect_addr(&target, addr) => c.map_err(net_error)?,
        };
        let ep = &self.cfg.endpoint;
        let mut out = Zeroizing::new(Vec::with_capacity(512));
        out.extend_from_slice(
            format!(
                "GET {}/models HTTP/1.1\r\nHost: {}\r\nUser-Agent: hexe/{}\r\nAccept: application/json\r\nConnection: close\r\n",
                ep.prefix(),
                ep.target().authority(),
                crate::VERSION,
            )
            .as_bytes(),
        );
        if self.sends_key() {
            if let Some(key) = &self.cfg.key {
                out.extend_from_slice(b"Authorization: Bearer ");
                out.extend_from_slice(key.expose().as_bytes());
                out.extend_from_slice(b"\r\n");
            }
        }
        out.extend_from_slice(b"\r\n");
        let message = keyed_message(out);
        let opts = StreamOptions {
            cancel: Some(cancel),
            head_timeout: Some(self.cfg.head_timeout),
            idle_timeout: Some(self.cfg.idle_timeout + IDLE_BACKSTOP),
            max_head: Some(MAX_RESPONSE_HEAD),
            max_body: Some(MAX_MODELS_BODY),
        };
        let sent = conn.send_streaming(&message, &opts).await;
        let _ = wipe_message(message);
        let mut stream = sent.map_err(net_error)?;
        let status = stream.status().unwrap_or(0);
        if !(200..300).contains(&status) {
            return Ok(ModelList {
                status,
                models: Vec::new(),
            });
        }
        let mut body = Vec::new();
        while let Some(piece) = stream.next_data().await.map_err(net_error)? {
            if body.len() + piece.len() > MAX_MODELS_BODY {
                return Err(TransportError::TooMuch);
            }
            body.extend_from_slice(&piece);
        }
        Ok(ModelList {
            status,
            models: parse_models(&body),
        })
    }
}

/// The request as a message, with the key's bytes in exactly one buffer
/// the caller wipes ([`wipe_message`], QA-1748): `bytes` (wiped on drop) is
/// copied once into an allocation of exactly its length, which the message
/// then owns without another copy (`Bytes::from` a full `Vec` keeps it).
fn keyed_message(bytes: Zeroizing<Vec<u8>>) -> HttpMessage {
    let mut exact = Vec::with_capacity(bytes.len());
    exact.extend_from_slice(&bytes);
    drop(bytes);
    HttpMessage::request(exact)
}

/// Zeroes the bytes of `message` (the request head holds the API key) once
/// nothing else shares them; the client's own copies are gone by then (the
/// connection writes straight from the message's buffer).
fn wipe_message(message: HttpMessage) -> bool {
    use zeroize::Zeroize;
    let raw = message.raw().clone();
    drop(message);
    match raw.try_into_mut() {
        Ok(mut owned) => {
            owned.as_mut().zeroize();
            true
        }
        Err(_) => {
            tracing::debug!("apprentice request buffer still shared; not wiped");
            false
        }
    }
}

/// True when `key` can go in a header value as is: visible ASCII and inner
/// spaces only (no CR, LF, other controls, DEL or non-ASCII bytes).
fn header_safe(key: &[u8]) -> bool {
    key.iter().all(|b| (0x20..0x7f).contains(b))
}

/// A client error in the driver's words (never carries request bytes).
fn net_error(e: NetError) -> TransportError {
    match e {
        NetError::Connect { source, .. } => TransportError::Unreachable(io_reason(&source)),
        NetError::Resolve { source, .. } => TransportError::Unreachable(io_reason(&source)),
        NetError::NoAddresses(_) => TransportError::Unreachable("no address".into()),
        NetError::Tls { source, .. } => {
            TransportError::Unreachable(format!("TLS handshake failed · {source}"))
        }
        NetError::InvalidServerName(_) => {
            TransportError::Unreachable("not a valid TLS server name".into())
        }
        NetError::Timeout(_) => TransportError::Timeout,
        NetError::BodyTooLarge { .. } => TransportError::TooMuch,
        NetError::Cancelled | NetError::NoResponse => TransportError::Closed,
        NetError::Frame(f) => {
            let text = f.to_string();
            if text.contains("timed out") {
                TransportError::Timeout
            } else if text.contains("too large")
                || text.contains("exceeds")
                || text.contains("too long")
            {
                TransportError::TooMuch
            } else {
                TransportError::Closed
            }
        }
        other => TransportError::Other(other.to_string()),
    }
}

/// `connection refused`, `timed out`, … (the OS error number dropped).
fn io_reason(e: &std::io::Error) -> String {
    use std::io::ErrorKind as K;
    match e.kind() {
        K::ConnectionRefused => "connection refused".into(),
        K::TimedOut => "timed out".into(),
        K::ConnectionReset => "connection reset".into(),
        K::AddrNotAvailable => "address not available".into(),
        _ => e.to_string(),
    }
}

#[cfg(test)]
#[path = "http_tests.rs"]
mod tests;
