//! AT10 — the **remote-endpoint posture** + **upload disclosure** for a Tier-3
//! autonomous run (`docs/design/apprentice-tier3.md` §3 D-T3.4, roadmap AT10).
//!
//! A conversational prompt uploads one prompt + memory; an autonomous run
//! uploads continuously for hours (system/role prompts, the situation, per-round
//! history/traffic digests, tool outputs, exploration memory and the goal /
//! constraint text). So the model **endpoint** — where all of that goes — gets
//! its own run-start gate here, distinct from the [`ScopeCage`](super::super::cage)
//! which governs the **target** and is unchanged.
//!
//! **The operator's settled decision (2026-11-22, binding).** A Tier-3
//! autonomous run may use a **remote** model endpoint **only when `allow_remote`
//! is set**. It **rides the existing `allow_remote` flag** — there is **no
//! separate Tier-3 opt-in key**. Default (`allow_remote` unset) ⇒ the remote
//! endpoint is **refused** ([`RemoteRefused`]); a **local** (loopback) endpoint
//! always runs. This departs from the design-note default (§3 D-T3.4 recommended
//! a separate key); the operator chose to ride `allow_remote`.
//!
//! **Fail-closed.** [`authorize_endpoint`] is the single gate the engine runs at
//! run start, before any store / facade / transport is built: a remote endpoint
//! with `allow_remote` unset returns `Err` and the run never starts against it.
//!
//! **Honesty.** [`UploadDisclosure`] is truthful engine data for the AT9 banner:
//! [`UploadDisclosure::leaves_box`] is `true` exactly when the endpoint is
//! remote, so no code path can let a "your pentest data never leaves this box"
//! claim stand while a remote endpoint is active. AT9 renders the banner from
//! this data; this module is pure (no model, no network, no UI).
//!
//! Remote-vs-local is read from the **same** classification the AP6 driver uses
//! for the conversational line ([`Endpoint::class`]`.is_loopback()`, the
//! `DriverConfig::remote` notion) — not a second definition.

use super::super::driver::endpoint::Endpoint;

/// Where the model endpoint an autonomous run would use sits, by the AP6
/// driver's own local/remote classification. Built from a parsed [`Endpoint`]
/// in production; [`local`](Self::local)/[`remote`](Self::remote) exist for
/// scripted tests where there is no real endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndpointPosture {
    /// `true` when the endpoint is **not** loopback — data would leave the box.
    remote: bool,
    /// `host:port` for messages and the banner.
    label: String,
}

impl EndpointPosture {
    /// The posture of a parsed endpoint: remote exactly when its literal host is
    /// not loopback ([`Endpoint::class`]`.is_loopback()` — the AP6
    /// `DriverConfig::remote` notion, reused, not re-invented).
    pub fn from_endpoint(ep: &Endpoint) -> Self {
        Self {
            remote: !ep.class().is_loopback(),
            label: ep.label(),
        }
    }

    /// A local (loopback) posture with a display `label` (tests / the AP6 driver).
    pub fn local(label: impl Into<String>) -> Self {
        Self {
            remote: false,
            label: label.into(),
        }
    }

    /// A remote posture with a display `label` (tests).
    pub fn remote(label: impl Into<String>) -> Self {
        Self {
            remote: true,
            label: label.into(),
        }
    }

    /// Whether the endpoint is remote (data would leave the box).
    pub fn is_remote(&self) -> bool {
        self.remote
    }

    /// `host:port` for messages and the banner.
    pub fn label(&self) -> &str {
        &self.label
    }
}

/// Why an autonomous run may not use the configured model endpoint (AT10).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RemoteRefused {
    /// The endpoint is remote and `allow_remote` is unset. An autonomous run
    /// uploads hours of target data, so the gate rides `allow_remote` and fails
    /// closed by default.
    #[error(
        "autonomous run refused · {label} is a remote model endpoint · an autonomous run uploads hours of your target data continuously · set [apprentice] allow_remote to send it off this box"
    )]
    Remote {
        /// `host:port`.
        label: String,
    },
}

/// The AT10 run-start gate (operator decision 2026-11-22). A Tier-3 autonomous
/// run may use a **remote** endpoint **only when `allow_remote` is set** — it
/// rides the existing flag, there is no second key. A **local** endpoint always
/// runs. **Fail-closed:** a remote endpoint with `allow_remote` unset returns
/// [`RemoteRefused::Remote`] and the caller must not start the run against it.
pub fn authorize_endpoint(
    posture: &EndpointPosture,
    allow_remote: bool,
) -> Result<(), RemoteRefused> {
    if posture.remote && !allow_remote {
        return Err(RemoteRefused::Remote {
            label: posture.label.clone(),
        });
    }
    Ok(())
}

/// One category of data a long autonomous run sends to the model endpoint. The
/// AT9 banner lists these in [`UploadItem::ALL`] order; the set is the same
/// whether the endpoint is local or remote — only *where* it goes changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum UploadItem {
    /// The system and role prompts (planner, worker, decompose, the gate text).
    SystemPrompts,
    /// The situation digest re-read and re-sent each planner round.
    Situation,
    /// Per-round history and traffic digests (bounded metadata, no raw bodies).
    HistoryDigests,
    /// Tool outputs returned to the model (bounded; retrieval, not ingestion).
    ToolOutput,
    /// Exploration memory — goals, intents, facts and coverage.
    ExplorationMemory,
    /// The operator's goal and constraint text.
    GoalsAndConstraints,
}

impl UploadItem {
    /// The categories in the fixed banner order.
    pub const ALL: [UploadItem; 6] = [
        UploadItem::SystemPrompts,
        UploadItem::Situation,
        UploadItem::HistoryDigests,
        UploadItem::ToolOutput,
        UploadItem::ExplorationMemory,
        UploadItem::GoalsAndConstraints,
    ];

    /// A one-line human label for the banner.
    pub const fn label(self) -> &'static str {
        match self {
            UploadItem::SystemPrompts => "system and role prompts",
            UploadItem::Situation => "the situation digest, re-sent each planner round",
            UploadItem::HistoryDigests => {
                "per-round history and traffic digests (bounded metadata)"
            }
            UploadItem::ToolOutput => "tool outputs returned to the model",
            UploadItem::ExplorationMemory => "exploration memory (goals, intents, facts, coverage)",
            UploadItem::GoalsAndConstraints => "your goal and constraint text",
        }
    }
}

/// What a long autonomous run sends to the model endpoint — truthful, bounded
/// engine data for the AT9 upload-disclosure banner. Built at run start from the
/// [`EndpointPosture`]; it carries no raw bytes and lists only categories.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadDisclosure {
    /// Whether the endpoint is remote (data leaves the box).
    remote: bool,
    /// `host:port` of the endpoint.
    endpoint_label: String,
}

impl UploadDisclosure {
    /// The disclosure for a run against `posture`.
    pub fn for_run(posture: &EndpointPosture) -> Self {
        Self {
            remote: posture.is_remote(),
            endpoint_label: posture.label().to_owned(),
        }
    }

    /// **Honest flag:** `true` exactly when the endpoint is remote and this
    /// run's data leaves the box. The AT9 banner must not show any
    /// "never leaves this box" claim while this is `true`.
    pub fn leaves_box(&self) -> bool {
        self.remote
    }

    /// `host:port` of the model endpoint the run uploads to.
    pub fn endpoint_label(&self) -> &str {
        &self.endpoint_label
    }

    /// The categories sent to the endpoint (banner order).
    pub fn items(&self) -> &'static [UploadItem] {
        &UploadItem::ALL
    }

    /// The single truthful headline for the banner (AT9 renders the rest from
    /// [`items`](Self::items)). Loud and accurate about where the data goes.
    pub fn headline(&self) -> String {
        if self.remote {
            format!(
                "this autonomous run uploads your target data to {} — it leaves this box",
                self.endpoint_label
            )
        } else {
            format!(
                "this autonomous run uses {} (loopback) — your target data stays on this box",
                self.endpoint_label
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apprentice::driver::endpoint::Endpoint;

    fn ep(s: &str) -> Endpoint {
        Endpoint::parse(s).expect("endpoint parses")
    }

    #[test]
    fn posture_reuses_the_ap6_loopback_classification() {
        // Loopback literals and localhost are local; everything else is remote —
        // exactly `DriverConfig::remote` = `!class().is_loopback()`.
        for (text, remote) in [
            ("http://127.0.0.1:11434/v1", false),
            ("http://[::1]:8000", false),
            ("http://localhost:11434", false),
            ("http://10.0.0.5:11434", true),
            ("https://api.example.com", true),
            ("http://0.0.0.0:1", true),
        ] {
            let p = EndpointPosture::from_endpoint(&ep(text));
            assert_eq!(p.is_remote(), remote, "{text}");
            assert_eq!(p.is_remote(), !ep(text).class().is_loopback(), "{text}");
        }
    }

    #[test]
    fn loopback_shorthands_classify_remote_so_the_gate_is_never_skipped() {
        // Leak-critical direction: a non-dotted-quad spelling of 127.0.0.1
        // (decimal, hex, short form) must NOT read as local — otherwise a remote
        // endpoint could slip past `authorize_endpoint` with allow_remote unset.
        // The AP6 parser keeps these as names ⇒ Remote; pin that here so a future
        // parser change that starts accepting them cannot silently open the gate.
        for text in [
            "http://2130706433:11434", // decimal 127.0.0.1
            "http://0x7f.1:11434",     // hex/short loopback
            "http://127.1:11434",      // short loopback
            "http://127.0.0.1.:11434", // trailing dot: not an IPv4 literal
        ] {
            let p = EndpointPosture::from_endpoint(&ep(text));
            assert!(p.is_remote(), "{text} must be remote (safe direction)");
            // Fails closed: refused unless allow_remote is set.
            assert!(authorize_endpoint(&p, false).is_err(), "{text}");
            assert!(authorize_endpoint(&p, true).is_ok(), "{text}");
        }
    }

    #[test]
    fn local_endpoint_always_authorised() {
        // A local endpoint runs regardless of allow_remote (true or false).
        let local = EndpointPosture::from_endpoint(&ep("http://127.0.0.1:11434"));
        assert!(authorize_endpoint(&local, false).is_ok());
        assert!(authorize_endpoint(&local, true).is_ok());
        assert!(!EndpointPosture::local("scripted model").is_remote());
        assert!(authorize_endpoint(&EndpointPosture::local("scripted"), false).is_ok());
    }

    #[test]
    fn remote_endpoint_fails_closed_without_allow_remote() {
        // The fail-closed half: a remote endpoint is refused when allow_remote is
        // unset, with a reason that names allow_remote (no second key).
        let remote = EndpointPosture::from_endpoint(&ep("https://api.example.com"));
        let err = authorize_endpoint(&remote, false).expect_err("remote refused by default");
        assert_eq!(
            err,
            RemoteRefused::Remote {
                label: "api.example.com:443".into()
            }
        );
        let msg = err.to_string();
        assert!(msg.contains("allow_remote"), "names the one flag: {msg}");
        assert!(msg.contains("api.example.com:443"), "{msg}");
    }

    #[test]
    fn remote_endpoint_runs_only_when_allow_remote_is_set() {
        // Riding allow_remote: the single flag both gates and permits — no extra
        // opt-in. Set it and the remote endpoint is permitted.
        let remote = EndpointPosture::remote("api.example.com:443");
        assert!(authorize_endpoint(&remote, true).is_ok());
        assert!(authorize_endpoint(&remote, false).is_err());
    }

    #[test]
    fn disclosure_is_honest_about_where_data_goes() {
        let remote = UploadDisclosure::for_run(&EndpointPosture::remote("api.example.com:443"));
        assert!(remote.leaves_box(), "remote run leaves the box");
        assert_eq!(remote.endpoint_label(), "api.example.com:443");
        assert!(
            remote.headline().contains("leaves this box"),
            "{}",
            remote.headline()
        );
        assert!(!remote.headline().contains("stays on this box"));

        let local = UploadDisclosure::for_run(&EndpointPosture::local("127.0.0.1:11434"));
        assert!(!local.leaves_box(), "local run stays on the box");
        assert!(
            local.headline().contains("stays on this box"),
            "{}",
            local.headline()
        );
        assert!(!local.headline().contains("leaves this box"));
    }

    #[test]
    fn disclosure_lists_every_upload_category() {
        let d = UploadDisclosure::for_run(&EndpointPosture::remote("m:1"));
        assert_eq!(d.items().len(), 6);
        // The disclosure's categories, each with a non-empty label.
        assert_eq!(UploadItem::ALL[0], UploadItem::SystemPrompts);
        assert_eq!(UploadItem::ALL[5], UploadItem::GoalsAndConstraints);
        for item in d.items() {
            assert!(!item.label().is_empty());
        }
    }
}
