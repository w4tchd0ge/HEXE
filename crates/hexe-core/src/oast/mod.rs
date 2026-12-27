//! Oracle / OAST (out-of-band application security testing) core model.
//!
//! # Model
//!
//! - A **client** owns a [`SecretKey`] (32 CSPRNG bytes). The key is the
//!   client's credential and, through its one-way [`CorrelationId`], the
//!   partition its payloads belong to.
//! - A **payload** ([`Payload`]) is a DNS label `<correlation><nonce>[<custom>]`
//!   (see [`payload`] for the exact layout) optionally followed by the server
//!   domain. Ids are generated locally, with no round trip, and are
//!   collision-free per client and unguessable.
//! - The **server** records DNS / HTTP(S) / SMTP(S) hits on any label under
//!   its domain as [`Interaction`]s, grouped by the correlation prefix.
//! - The client **polls**: each poll fetches new interactions for its key into
//!   a local [`InteractionBuffer`] and drains them. Every interaction is
//!   returned exactly once across `poll` and `interactions(filter)` calls.
//! - Client state persists (K4): [`OastClient::state`] yields a
//!   [`ClientState`] (the key plus backend material such as interactsh's RSA
//!   key) from which a restarted session can
//!   [`OastBackend::restore_client`] and pick up hits that arrived while it
//!   was offline.
//!
//! # Backends
//!
//! [`OastBackend`] is the factory, [`OastClient`] the per-key handle. This
//! module ships [`MemoryBackend`] (in-process, for tests and demos; `record`
//! simulates a hit) and [`DisabledBackend`] (Oracle turned off).
//! Network backends plug in by implementing the same two traits:
//!
//! - **K2 ([`interactsh`])**: registers the correlation id with an
//!   interactsh server in `create_client` (restore re-registers lazily); the
//!   20 + 13 id layout matches interactsh's default correlation-id / nonce
//!   lengths. `poll` fetches and decrypts into the buffer.
//! - **K3 ([`hexe_oracle`])**: hexe's own server (`crates/hexe-oracle`)
//!   groups hits by [`PayloadId::correlation`] and serves them to polls
//!   authenticated by the key. The server derives the same
//!   [`SecretKey::correlation_id`], so no per-payload registration is
//!   needed; the client registers its key once.
//!
//! # Polling and persistence (K4)
//!
//! [`OastStore`] keeps the client state (owner-only file), generated
//! payloads and received interactions per project; [`OastPoller`] owns one
//! client, polls it on an interval with backoff, dedups and persists what
//! arrives and reports it as [`EngineEvent`](crate::EngineEvent)s.
//!
//! Domain model only, after documented third-party OAST APIs; the wire
//! protocol is our own (clean-room).

mod disabled;
mod filter;
pub mod hexe_oracle;
mod interaction;
pub mod interactsh;
mod key;
mod memory;
pub mod payload;
pub mod planted;
pub mod poller;
pub mod responses;
pub mod scripted;
mod state;
pub mod store;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;

use std::fmt;
use std::time::SystemTime;

pub use disabled::{DisabledBackend, DisabledClient};
pub use filter::{InteractionBuffer, InteractionFilter};
pub use interaction::{
    DnsDetails, DnsQueryType, HttpDetails, HttpProtocol, Interaction, InteractionId,
    InteractionKind, SmtpDetails, SmtpProtocol,
};
pub use key::{CorrelationId, SecretKey, SECRET_KEY_LEN};
pub use memory::{MemoryBackend, MemoryClient};
pub use payload::{
    validate_custom_data, CustomDataError, CustomDataPlacement, IdGenerator, Payload, PayloadId,
    PayloadOptions, ServerLocation,
};
pub use poller::{
    OastPoller, PollReport, PollerConfig, PollerHandle, PollerStartError, PollerStats,
};
pub use scripted::{
    LiveCheck, ParsedPoll, ProviderNotice, ScriptInteraction, ScriptSession, ScriptedBackend,
    ScriptedProvider, ScriptedStats, MAX_INTERACTIONS_PER_POLL,
};
pub use state::{BackendState, ClientState, SecretBytes};
pub use store::{
    InteractionSummary, OastQuery, OastSeq, OastStore, OastStoreError, PayloadHit, PayloadRecord,
    PayloadSummary, StoredInteraction, TimeBasis,
};

pub use crate::proxy::BoxFuture;

/// Errors from the OAST layer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OastError {
    /// Oracle is disabled; no payloads can be generated.
    #[error("oracle is disabled")]
    Disabled,
    /// Custom data failed validation.
    #[error("invalid custom data: {0}")]
    InvalidCustomData(#[from] CustomDataError),
    /// A secret key could not be decoded.
    #[error("invalid secret key: {0}")]
    InvalidSecretKey(String),
    /// A string is not a payload id.
    #[error("invalid payload id: {0:?}")]
    InvalidPayloadId(String),
    /// The client generated 2^32 payloads; create a new client.
    #[error("payload id space exhausted for this client")]
    IdSpaceExhausted,
    /// The system CSPRNG failed.
    #[error("system random number generator failed")]
    Rng,
    /// The server could not be reached (used where there is no buffered
    /// fallback, e.g. registering a new client).
    #[error("oracle server unreachable: {0}")]
    Unreachable(String),
    /// The server answered with something we refuse (bad auth, malformed data).
    #[error("oracle protocol error: {0}")]
    Protocol(String),
    /// A persisted [`ClientState`] belongs to another backend or server.
    #[error("saved oracle client does not match this backend: {0}")]
    StateMismatch(String),
    /// The backend configuration is unusable (no server, bad URL, …).
    #[error("oracle configuration: {0}")]
    Config(String),
    /// The server refused our credentials (missing or wrong auth token).
    #[error("oracle server rejected the credentials: {0}")]
    Unauthorized(String),
}

/// Health of a client's backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendStatus {
    /// The last poll (or creation) succeeded.
    Ok,
    /// Polls are failing.
    Unreachable {
        /// When the current failure streak started.
        since: SystemTime,
        /// The latest error.
        error: String,
    },
    /// Oracle is turned off.
    Disabled,
}

/// One polling client bound to a secret key and a server configuration.
///
/// # Drain semantics
///
/// The client keeps a local buffer. [`poll`](Self::poll) and
/// [`interactions`](Self::interactions) first fetch everything new for the
/// key from the server into the buffer, then remove what they return from
/// it:
///
/// - `poll()` returns and removes the whole buffer;
/// - `interactions(f)` returns and removes only the interactions matching
///   `f`; non-matching ones stay buffered, in arrival order, for later
///   calls.
///
/// So each interaction is returned exactly once by one of these calls.
/// Callers that need history (the UI, the scanner) must keep what they got.
///
/// A transport failure is not an `Err`: the call returns whatever is already
/// buffered (often nothing) and [`status`](Self::status) becomes
/// [`BackendStatus::Unreachable`]. `Err` is reserved for permanent problems
/// such as a disabled backend or a rejected key.
///
/// [`generate_payload`](Self::generate_payload) is synchronous: ids are
/// derived locally, so inserting a payload (Ritual, editor) never awaits
/// the network.
pub trait OastClient: Send + Sync + fmt::Debug {
    /// A fresh payload, optionally carrying ≤16 ASCII alphanumerics of
    /// custom data (lower-cased). Fails with [`OastError::Disabled`] when
    /// Oracle is off.
    fn generate_payload(
        &self,
        custom_data: Option<&str>,
        opts: PayloadOptions,
    ) -> Result<Payload, OastError>;

    /// Fetches, then drains every buffered interaction.
    fn poll(&self) -> BoxFuture<'_, Result<Vec<Interaction>, OastError>>;

    /// Fetches, then drains the buffered interactions matching `filter`.
    fn interactions<'a>(
        &'a self,
        filter: &'a InteractionFilter,
    ) -> BoxFuture<'a, Result<Vec<Interaction>, OastError>>;

    /// The server this client is bound to; `None` when disabled.
    fn server(&self) -> Option<ServerLocation>;

    /// The client's secret key.
    fn secret_key(&self) -> &SecretKey;

    /// Everything needed to restore this client later (persist it in
    /// owner-only storage: it contains credentials).
    fn state(&self) -> ClientState;

    /// Current health.
    fn status(&self) -> BackendStatus;

    /// Tells the server this client is gone, so it stops collecting
    /// interactions for it (K4 calls this only on an explicit "new client",
    /// never on exit: hits keep arriving while hexe is closed). Backends
    /// without server-side registration do nothing.
    fn deregister(&self) -> BoxFuture<'_, Result<(), OastError>> {
        Box::pin(async { Ok(()) })
    }

    /// Setting what this client's links answer (K10); `None`: this kind of
    /// server cannot.
    fn link_rules(&self) -> Option<&dyn responses::LinkRules> {
        None
    }
}

/// Factory for clients of one backend configuration.
pub trait OastBackend: Send + Sync + fmt::Debug {
    /// A new client with a fresh secret key.
    fn create_client(&self) -> BoxFuture<'_, Result<Box<dyn OastClient>, OastError>>;

    /// A client restored from a persisted [`ClientState`]; it sees
    /// interactions recorded for the key's payloads while no client was
    /// running. Fails with [`OastError::StateMismatch`] when the state was
    /// made by an incompatible backend or for another server.
    fn restore_client(
        &self,
        state: ClientState,
    ) -> BoxFuture<'_, Result<Box<dyn OastClient>, OastError>>;
}
