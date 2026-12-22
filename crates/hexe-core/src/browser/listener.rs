//! The managed browser's own listener (note §8): `127.0.0.1:<ephemeral>`,
//! bound only while the browser runs.
//!
//! - **Loopback only**: a non-loopback address is refused in code.
//! - **Leaves from the project CA**, presented with the CA certificate in
//!   the chain (the pin matches any certificate of the presented chain).
//! - **Never a blind tunnel** ([`ProxyConfig::no_tunnel`] plus
//!   [`ScopeHooks::managed_browser`]): every TLS connection ends at HEXE,
//!   intercepted or refused, closing the "chain contains the key" weakness
//!   of the pin (note §4.2).
//! - **The rule** ([`ManagedHooks`]): HEXE's own listeners, link-local and
//!   cloud-metadata addresses and self-traffic refused always; this machine
//!   and private ranges while the scope has no include rule; out-of-scope
//!   hosts once it has one. The address half is checked again on every
//!   resolved address at connect time ([`ConnectPolicy::Guarded`]).
//! - Rows are ordinary proxy rows tagged with this listener's port
//!   ([`ProxyConfig::tag_listener_port`]); exchange ids start at
//!   [`FIRST_EXCHANGE_ID`] so they never collide with the main listener's
//!   when both feed one channel.

use std::net::SocketAddr;
use std::sync::Arc;

use tokio::sync::mpsc::UnboundedSender;

use super::policy::{BrowserStats, LandingInfo, ManagedHooks, OwnListeners};
use crate::cert::CertAuthority;
use crate::net::{ClientConfig, ConnectPolicy};
use crate::page::SharedPageStyle;
use crate::proxy::{ProxyConfig, ProxyHandle, ProxyHooks, ProxyServer, ProxyStartError};
use crate::scope::{ScopeHooks, SharedScope};
use crate::EngineEvent;

/// Exchange ids of the managed listener start here (see the module docs).
pub const FIRST_EXCHANGE_ID: u64 = 1 << 48;

/// Why the listener did not start.
#[derive(Debug, thiserror::Error)]
pub enum ListenerError {
    /// Only loopback addresses are allowed.
    #[error("the managed browser's listener must be on loopback, not {0}")]
    NotLoopback(SocketAddr),
    /// Bind or client setup failed.
    #[error(transparent)]
    Start(#[from] ProxyStartError),
}

/// How the listener is set up.
#[derive(Debug, Clone)]
pub struct ListenerOptions {
    /// Where to bind (`127.0.0.1:0` normally).
    pub listen: SocketAddr,
    /// `[browser] block_out_of_scope`.
    pub block_out_of_scope: bool,
    /// What the landing page names.
    pub landing: LandingInfo,
    /// Upstream client settings (the main proxy's).
    pub client: ClientConfig,
    /// The first exchange id.
    pub first_exchange_id: u64,
    /// HEXE's own listeners (main proxy, MCP); the listener adds its own
    /// address once bound. Refused whatever the scope says (QA-1770).
    pub own_listeners: OwnListeners,
    /// The colours of this listener's pages (refusals, landing, errors):
    /// the handle the main proxy reads too.
    pub pages: SharedPageStyle,
    /// Match and replace (MR): the main listener's rules, so the browser's
    /// traffic is rewritten as there.
    pub rewriter: crate::proxy::RewriterSlot,
}

/// A running managed listener; dropping it stops listening.
#[derive(Debug)]
pub struct ManagedListener {
    handle: Option<ProxyHandle>,
    hooks: Arc<ManagedHooks>,
    passthrough: Arc<ScopeHooks>,
}

impl ManagedListener {
    /// Binds and serves. `operator` are the main listener's inner hooks
    /// (intercept and its rules) so traffic behaves as there; `events` is
    /// where exchanges go (the main proxy's channel, so history and the UI
    /// see them).
    pub async fn start(
        ca: Arc<CertAuthority>,
        scope: SharedScope,
        operator: Arc<dyn ProxyHooks>,
        events: UnboundedSender<EngineEvent>,
        options: ListenerOptions,
    ) -> Result<Self, ListenerError> {
        if !options.listen.ip().is_loopback() {
            return Err(ListenerError::NotLoopback(options.listen));
        }
        let passthrough = Arc::new(ScopeHooks::managed_browser(operator, scope.clone()));
        let own = options.own_listeners.clone();
        let hooks = Arc::new(
            ManagedHooks::new(
                passthrough.clone(),
                scope,
                options.block_out_of_scope,
                options.landing,
                own.clone(),
            )
            .with_pages(options.pages.clone()),
        );
        // Every resolved upstream address is judged again at connect time
        // (DNS rebinding; the demo project's loopback-only cage is kept).
        // A guard already on the client (the example project's: only the
        // demo shop) is kept and asked first.
        let mut client = options.client;
        let own_guard = hooks.addr_guard();
        client.connect = ConnectPolicy::Guarded {
            loopback_only: client.connect.is_loopback_only(),
            guard: match client.connect.guard() {
                Some(prior) => prior.and(&own_guard),
                None => own_guard,
            },
        };
        let config = ProxyConfig {
            listen: options.listen,
            client,
            no_tunnel: true,
            tag_listener_port: true,
            first_exchange_id: options.first_exchange_id,
            pages: options.pages,
            rewriter: options.rewriter,
            ..ProxyConfig::default()
        };
        let handle = ProxyServer::start(config, ca, hooks.clone(), events).await?;
        // A request to this listener itself would loop.
        own.add(handle.local_addr());
        tracing::info!(addr = %handle.local_addr(), "managed browser listener up");
        Ok(Self {
            handle: Some(handle),
            hooks,
            passthrough,
        })
    }

    /// The bound address.
    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.handle.as_ref().map(ProxyHandle::local_addr)
    }

    /// The listener's client byte counters (`None` once shut down).
    pub fn counters(&self) -> Option<Arc<crate::proxy::ProxyCounters>> {
        self.handle.as_ref().map(|h| h.counters().clone())
    }

    /// The bound port (0 once shut down).
    pub fn port(&self) -> u16 {
        self.local_addr().map_or(0, |a| a.port())
    }

    /// The counters.
    pub fn stats(&self) -> Arc<BrowserStats> {
        self.hooks.stats()
    }

    /// HEXE's own listeners the rule refuses (this one included).
    pub fn own_listeners(&self) -> OwnListeners {
        self.hooks.own_listeners()
    }

    /// Replaces HEXE's other listeners (main proxy, MCP) the rule refuses;
    /// this listener's own address is always kept.
    pub fn set_other_listeners(&self, mut addrs: Vec<SocketAddr>) {
        if let Some(me) = self.local_addr() {
            addrs.push(me);
        }
        addrs.sort_unstable();
        addrs.dedup();
        self.hooks.own_listeners().set(addrs);
    }

    /// What this listener would do now with a request to `target` and
    /// `path` (Hexglass's `scope.check`); nothing is sent or counted.
    pub fn verdict_for(&self, target: &crate::net::Target, path: &[u8]) -> super::policy::Verdict {
        self.hooks.verdict_for(target, path)
    }

    /// Hot-reloads `[browser] block_out_of_scope`.
    pub fn set_block_out_of_scope(&self, on: bool) {
        self.hooks.set_block_out_of_scope(on);
    }

    /// Mirrors the operator's "out-of-scope pass-through" toggle (requests
    /// out of scope skip intercept; CONNECTs are never tunnelled here).
    pub fn set_passthrough_out_of_scope(&self, on: bool) {
        self.passthrough.set_passthrough_out_of_scope(on);
    }

    /// Stops listening and waits for connections to wind down.
    pub async fn shutdown(mut self) {
        if let Some(h) = self.handle.take() {
            h.shutdown().await;
        }
    }
}
