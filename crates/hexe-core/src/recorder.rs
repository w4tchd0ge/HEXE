//! The private, per-job ffuf recorder (L11b).
//!
//! When an ffuf run is set up with live recording, hexe starts a recorder
//! on an ephemeral `127.0.0.1` port and passes ffuf
//! `-replay-proxy http://127.0.0.1:<port>`. ffuf then re-sends every hit
//! through it; the recorder keeps the ones that belong and writes them to
//! history, so the real responses ffuf saw can be read, searched and sent
//! on like any other traffic.
//!
//! The recorder is **not** the user's intercepting proxy listener. It is
//! private to one job, bound only to loopback, and torn down when the job
//! ends (and on cancel, quit and panic — [`Recorder::shutdown`] and its
//! `Drop`). It never queues anything for the user and never edits a
//! request or a response ([`RecorderHooks`] returns the bytes unchanged).
//!
//! # Scope
//!
//! Every request is checked against **the job's own origin** and the live
//! scope before it is forwarded:
//!
//! - a plain-HTTP request whose upstream is not the exact origin
//!   (scheme, host, port) or whose host is not [`Decision::Allowed`] is
//!   [dropped](RequestDecision::Drop) — nothing is sent upstream;
//! - a `CONNECT` to anything but the origin, or to a host out of scope, is
//!   [refused](ConnectDecision::Refuse) — the tunnel is never opened, so
//!   no bytes (TLS or not) are relayed off-origin.
//!
//! So ffuf can only ever reach, through the recorder, the one service the
//! run was vetted for; a redirect, a `Host:` trick or a second `-u` that
//! points elsewhere is dropped rather than forwarded.
//!
//! # Secrets
//!
//! The recorder stores the hit exactly as the proxy recorded it; the
//! session template's secrets never reach it in a new form (ffuf replays
//! the same request it already sent). The job's redactions still scrub
//! everything stored for the job itself; recorded rows are ordinary
//! history, masked at read time like any traffic.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::cert::CertAuthority;
use crate::history::{HistoryStore, NewEntry, ToolSource};
use crate::http::HttpMessage;
use crate::net::{Scheme, Target};
use crate::proxy::{
    BoxFuture, ConnectContext, ConnectDecision, ExchangeContext, ExchangeOutcome, ProxyConfig,
    ProxyHooks, ProxyServer, ProxyStartError, RequestDecision,
};
use crate::tools::{Decision, TargetPolicy};
use crate::EngineEvent;

/// The history source tag of recorded hits: the same `tool:ffuf` the
/// after-the-run replay uses ([`crate::actions::replay`]), so the Logger
/// groups live and replayed hits together. The job id is in the recorder's
/// logs (history has no per-job column).
pub const RECORDER_SOURCE: &str = "ffuf";

/// The one origin a recorder accepts traffic for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecorderOrigin {
    /// `http` or `https`.
    pub scheme: Scheme,
    /// Host name or IP literal (lower-cased), without brackets or port.
    pub host: String,
    /// TCP port.
    pub port: u16,
}

impl RecorderOrigin {
    /// The origin for `scheme://host:port` (the host lower-cased for
    /// case-insensitive comparison).
    pub fn new(scheme: Scheme, host: impl Into<String>, port: u16) -> Self {
        Self {
            scheme,
            host: host.into().to_ascii_lowercase(),
            port,
        }
    }

    /// Whether `target` is exactly this origin (scheme, host, port).
    fn matches(&self, target: &Target) -> bool {
        target.scheme == self.scheme
            && target.port == self.port
            && target.host.eq_ignore_ascii_case(&self.host)
    }
}

/// Hooks that confine a recorder to one origin and never modify traffic.
#[derive(Debug)]
struct RecorderHooks {
    origin: RecorderOrigin,
    policy: Arc<dyn TargetPolicy>,
}

impl RecorderHooks {
    /// Whether a plain-HTTP request to `target` may be forwarded: its
    /// upstream is the origin and the host is in scope now.
    fn allows(&self, target: &Target) -> bool {
        self.origin.matches(target) && self.policy.check(&target.host) == Decision::Allowed
    }

    /// Whether a `CONNECT host:port` may be intercepted: it is the origin
    /// (`CONNECT` is always TLS, so the origin must be `https`) and in
    /// scope now.
    fn allows_connect(&self, host: &str, port: u16) -> bool {
        self.origin.scheme == Scheme::Https
            && port == self.origin.port
            && host.eq_ignore_ascii_case(&self.origin.host)
            && self.policy.check(host) == Decision::Allowed
    }
}

impl ProxyHooks for RecorderHooks {
    fn on_connect(&self, ctx: &ConnectContext) -> ConnectDecision {
        if self.allows_connect(&ctx.host, ctx.port) {
            // Decrypt (via the hexe CA) so the hit can be recorded; the
            // request and response are relayed byte-for-byte below.
            ConnectDecision::Intercept
        } else {
            ConnectDecision::Refuse
        }
    }

    fn on_request<'a>(
        &'a self,
        ctx: &'a ExchangeContext,
        request: HttpMessage,
    ) -> BoxFuture<'a, RequestDecision> {
        let forward = self.allows(&ctx.target);
        Box::pin(async move {
            if forward {
                // Never modified: the same bytes ffuf sent.
                RequestDecision::Forward(request)
            } else {
                RequestDecision::Drop
            }
        })
    }
}

/// A running recorder. Dropping it stops the listener; [`Self::shutdown`]
/// also waits for the recording task to drain.
#[derive(Debug)]
pub struct Recorder {
    proxy_url: String,
    handle: Option<crate::proxy::ProxyHandle>,
    drain: Option<JoinHandle<()>>,
}

impl Recorder {
    /// Starts a recorder on a free `127.0.0.1` port for `origin`, scope-
    /// checked against `policy`, writing kept hits into `history` tagged
    /// [`RECORDER_SOURCE`]. `job_id` is used only in logs; `upstream` is the
    /// engine's upstream proxy setting.
    pub async fn start(
        ca: Arc<CertAuthority>,
        history: HistoryStore,
        policy: Arc<dyn TargetPolicy>,
        origin: RecorderOrigin,
        job_id: i64,
        upstream: crate::net::Upstream,
    ) -> Result<Self, ProxyStartError> {
        let (tx, rx) = mpsc::unbounded_channel();
        let config = ProxyConfig {
            listen: SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0),
            client: crate::net::ClientConfig {
                upstream,
                ..crate::net::ClientConfig::default()
            },
            ..ProxyConfig::default()
        };
        let hooks = Arc::new(RecorderHooks { origin, policy });
        let handle = ProxyServer::start(config, ca, hooks, tx).await?;
        let port = handle.local_addr().port();
        let proxy_url = format!("http://127.0.0.1:{port}");
        let drain = tokio::spawn(drain_events(rx, history, job_id));
        tracing::info!(job = job_id, %proxy_url, "ffuf recorder listening");
        Ok(Self {
            proxy_url,
            handle: Some(handle),
            drain: Some(drain),
        })
    }

    /// The `http://127.0.0.1:<port>` URL to pass ffuf as `-replay-proxy`.
    pub fn proxy_url(&self) -> &str {
        &self.proxy_url
    }

    /// Stops the listener and waits for the recording task to finish
    /// storing whatever was already relayed. Stopping the listener drops
    /// the event sender, so the recording task drains every buffered hit
    /// and then ends on its own.
    pub async fn shutdown(mut self) {
        if let Some(handle) = self.handle.take() {
            handle.shutdown().await;
        }
        if let Some(drain) = self.drain.take() {
            let _ = drain.await;
        }
    }
}

impl crate::jobs::LiveRecorder for Recorder {
    fn proxy_url(&self) -> &str {
        Recorder::proxy_url(self)
    }

    fn stop(self: Box<Self>) -> crate::jobs::BoxFuture<'static, ()> {
        Box::pin(async move { self.shutdown().await })
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        // The ProxyHandle's own Drop cancels the listener; stop the
        // recording task too so a dropped recorder leaves nothing running.
        if let Some(drain) = self.drain.take() {
            drain.abort();
        }
    }
}

/// Reads the recorder's proxy events and writes each completed hit into
/// `history` as [`RECORDER_SOURCE`]. Dropped/refused exchanges (off-origin
/// or out of scope) never completed upstream, so they are skipped.
async fn drain_events(
    mut rx: mpsc::UnboundedReceiver<EngineEvent>,
    history: HistoryStore,
    job_id: i64,
) {
    while let Some(event) = rx.recv().await {
        let EngineEvent::ProxyExchange(exchange) = event else {
            continue;
        };
        // Only hits that were forwarded and answered are recorded; a
        // dropped request (off-origin / out of scope) is not a hit.
        if exchange.outcome != ExchangeOutcome::Completed || exchange.response.is_none() {
            continue;
        }
        let mut entry = NewEntry::from_exchange(*exchange);
        entry.source = ToolSource::Tool(RECORDER_SOURCE.to_owned());
        if let Err(e) = history.insert(vec![entry]).await {
            tracing::warn!(job = job_id, error = %e, "could not record a live ffuf hit");
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use crate::net::Target;
    use crate::tools::{AlwaysAllow, Decision};

    fn origin() -> RecorderOrigin {
        RecorderOrigin::new(Scheme::Http, "App.Example", 80)
    }

    #[derive(Debug)]
    struct Only(&'static str);
    impl TargetPolicy for Only {
        fn check(&self, host: &str) -> Decision {
            if host == self.0 {
                Decision::Allowed
            } else {
                Decision::NeedsConfirmation
            }
        }
    }

    fn hooks(policy: Arc<dyn TargetPolicy>) -> RecorderHooks {
        RecorderHooks {
            origin: origin(),
            policy,
        }
    }

    #[test]
    fn allows_only_the_exact_origin() {
        let h = hooks(Arc::new(AlwaysAllow));
        assert!(h.allows(&Target::new(Scheme::Http, "app.example", 80)));
        // host case-insensitive.
        assert!(h.allows(&Target::new(Scheme::Http, "APP.EXAMPLE", 80)));
        // wrong port, host, or scheme.
        assert!(!h.allows(&Target::new(Scheme::Http, "app.example", 8080)));
        assert!(!h.allows(&Target::new(Scheme::Http, "evil.example", 80)));
        assert!(!h.allows(&Target::new(Scheme::Https, "app.example", 80)));
    }

    #[test]
    fn drops_out_of_scope_even_on_origin() {
        // The host is the origin, but the scope no longer allows it.
        let h = hooks(Arc::new(Only("other.example")));
        assert!(!h.allows(&Target::new(Scheme::Http, "app.example", 80)));
    }

    #[test]
    fn connect_only_for_a_tls_origin_in_scope() {
        let tls = RecorderHooks {
            origin: RecorderOrigin::new(Scheme::Https, "app.example", 443),
            policy: Arc::new(AlwaysAllow),
        };
        assert!(tls.allows_connect("app.example", 443));
        assert!(!tls.allows_connect("evil.example", 443));
        assert!(!tls.allows_connect("app.example", 8443));
        // An http origin never accepts a CONNECT (it would be plain HTTP).
        let plain = hooks(Arc::new(AlwaysAllow));
        assert!(!plain.allows_connect("app.example", 80));
    }
}
