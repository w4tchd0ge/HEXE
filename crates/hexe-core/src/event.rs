//! Engine → TUI event channel types.
//!
//! The engine never touches the terminal; everything it wants the UI to know
//! about (traffic, progress, errors) arrives as an [`EngineEvent`] over a
//! `tokio::sync::mpsc` channel. Variants are added as engine subsystems land.

use crate::intercept::{InterceptAction, InterceptId, InterceptKind, InterceptSummary};
use crate::oast::{BackendStatus, InteractionSummary, PollReport};
use crate::proxy::{ProxyErrorEvent, ProxyExchange};
use crate::websocket::{WsClosed, WsMessage};

/// A message from the engine to the TUI (engine → TUI channel).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum EngineEvent {
    /// Placeholder: a free-form informational notice for the status area.
    Notice(String),
    /// The proxy completed (or a hook ended) one request/response exchange.
    ProxyExchange(Box<ProxyExchange>),
    /// A request went upstream and has no answer yet (CQ-5): the exchange
    /// as it stands, without a response. Followed by exactly one
    /// [`Self::ProxyExchange`] or [`Self::ProxyError`] with the same id.
    /// Sent at once for a request that waited in a hook, else only when the
    /// exchange is slow (`docs/design/pending-rows.md`).
    ProxyPending(Box<ProxyExchange>),
    /// The proxy failed to serve a request or connection.
    ProxyError(Box<ProxyErrorEvent>),
    /// A request or response was parked in the intercept queue.
    InterceptQueued {
        /// Queue id (use with `InterceptHandle::forward`/`drop`/`get`).
        id: InterceptId,
        /// Request or response.
        kind: InterceptKind,
        /// What the queue list shows.
        summary: Box<InterceptSummary>,
    },
    /// A parked item left the intercept queue.
    InterceptResolved {
        /// Queue id.
        id: InterceptId,
        /// How it left.
        action: InterceptAction,
    },
    /// Intercept was switched on or off (including by "forward all").
    InterceptToggled {
        /// The new state.
        enabled: bool,
    },
    /// The Oracle poller received and stored a new interaction
    /// (K4; each interaction is reported once, after it was persisted).
    OastInteraction(Box<InteractionSummary>),
    /// The Oracle backend's health changed (reported on change only).
    OastStatus(BackendStatus),
    /// The proxy relayed (or intercept dropped) one WebSocket message
    /// (B5). Carries a backpressure charge: hold it only until stored.
    WsMessage(Box<WsMessage>),
    /// A WebSocket relay ended.
    WsClosed(Box<WsClosed>),
    /// An Oracle poll finished (the heartbeat: one per poll, after its
    /// interactions were reported).
    OastPolled(PollReport),
}
