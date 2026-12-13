//! The matcher engine (spec §5, "Matchers — the detection contract"; flat
//! 6-matcher model settled 2026-11-14, see CLAUDE.md "Scanner design
//! decisions").
//!
//! **Payloads stay dumb; detection stays in matchers.** A matcher is a pure
//! decision over a [`MatchCtx`] bundle — it never holds a `net::Client` or
//! `oast` handle (the check runner owns sending and correlation; isolation).
//! Every matcher implements [`Matcher::evaluate`] returning a [`Verdict`]
//! `{ matched, confidence, evidence, matcher }`, where `evidence` is the
//! store-backed [`HitRecord`] shared with findings, Canary and Apprentice.
//!
//! Six built-ins ([`builtins`]): `reflect`, `signature`, `diff`, `time`,
//! `callback`, `anomaly`. A check references a *matcher expression* ([`expr`]) —
//! `mode = any | all` over a weighted set — not a single matcher. Calibration
//! ([`calibrate`]) feeds `diff`/`anomaly` a control distribution so dynamic junk
//! (CSRF tokens, timestamps) does not read as a hit.
//!
//! Matchers register through the same `Registration`-handle plugin boundary F3
//! used for insertion detectors
//! ([`PluginRegistry::register_matcher`](crate::plugin::PluginRegistry::register_matcher));
//! built-ins register the same way ([`register_builtins`]).

pub mod builtins;
pub mod calibrate;
pub mod ctx;
pub mod expr;
pub mod hit;
pub mod plugin_ref;
pub(crate) mod util;
pub mod verdict;

#[cfg(test)]
mod tests;

use std::sync::Arc;

use crate::plugin::{ApiVersion, PluginError, PluginRegistry, Registration, API_VERSION};

pub use calibrate::{Calibration, LengthStats};
pub use ctx::{MatchCtx, OastSignal, Observation, OobChannel, PayloadView};
pub use expr::{ExprOutcome, MatcherExpr, Mode, WeightedMatcher};
pub use hit::{EvidenceSpan, HitRecord, MatcherId, SetSummary, TransactionId};
pub use plugin_ref::{PluginMatcher, PLUGIN_TYPE_PREFIX, PLUGIN_UNAVAILABLE};
pub use verdict::Verdict;

/// Which of the six flat matchers a [`MatcherMeta`] describes (spec §5 table).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MatcherKind {
    /// Payload/canary echoed in the response.
    Reflect,
    /// A regex/string set matches.
    Signature,
    /// The test diverges from the baseline beyond control noise.
    Diff,
    /// The test RTT exceeds the baseline by the injected delay.
    Time,
    /// An out-of-band interaction carries the injected token.
    Callback,
    /// Status/length/type outside the control distribution.
    Anomaly,
}

impl MatcherKind {
    /// The spec's lower-case tag (`reflect`, `signature`, …).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reflect => "reflect",
            Self::Signature => "signature",
            Self::Diff => "diff",
            Self::Time => "time",
            Self::Callback => "callback",
            Self::Anomaly => "anomaly",
        }
    }
}

/// Static description of a matcher (the metadata half of the [`Matcher`] trait,
/// mirroring [`InsertionDetectorMeta`](crate::plugin::InsertionDetectorMeta)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatcherMeta {
    /// Stable, namespaced id (`builtin.reflect`, `vendor.check`).
    pub id: MatcherId,
    /// Human-readable name.
    pub name: String,
    /// Which of the six flat kinds it is.
    pub kind: MatcherKind,
    /// The boundary version the matcher was built against.
    pub api_version: ApiVersion,
}

impl MatcherMeta {
    /// Metadata for a matcher built against the current boundary version.
    pub fn new(id: impl Into<MatcherId>, name: impl Into<String>, kind: MatcherKind) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            kind,
            api_version: API_VERSION,
        }
    }

    /// Metadata for a built-in matcher (same as [`new`](Self::new); clearer at
    /// call sites).
    pub(crate) fn builtin(
        id: impl Into<MatcherId>,
        name: impl Into<String>,
        kind: MatcherKind,
    ) -> Self {
        Self::new(id, name, kind)
    }
}

/// A matcher: a pure decision over a [`MatchCtx`]. Registerable through the
/// `Registration`-handle plugin boundary (rule 8); a panicking matcher is
/// contained by the registry, never tripping the terminal-restore hook.
pub trait Matcher: Send + Sync {
    /// Matcher metadata.
    fn meta(&self) -> &MatcherMeta;

    /// Decides whether the probe in `ctx` worked, returning a [`Verdict`]. Must
    /// not panic on hostile/huge/non-UTF-8 responses.
    fn evaluate(&self, ctx: &MatchCtx<'_>) -> Verdict;

    /// This matcher with its time threshold scaled by `factor` (the
    /// scanner's test-visible time scale, plan SC1 / Q2); `None` for a
    /// matcher that does not measure time. The runner only passes a finite
    /// factor above zero.
    fn time_scaled(&self, factor: f64) -> Option<Arc<dyn Matcher>> {
        let _ = factor;
        None
    }
}

/// Why a matcher could not be built from its args (e.g. a bad regex).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MatcherBuildError {
    /// A signature pattern did not compile.
    #[error("invalid pattern `{pattern}`: {message}")]
    BadPattern {
        /// The offending pattern.
        pattern: String,
        /// The compiler's message.
        message: String,
    },
}

/// Registers one default instance of each built-in matcher through the plugin
/// boundary, returning the handles (drop to deregister). Built-ins load exactly
/// like a third-party matcher.
///
/// The default instances are placeholders for discovery/boundary-versioning; the
/// M5 check loader builds *configured* instances (patterns, thresholds) per
/// `[[detect.of]]` and drives them through an [`expr::MatcherExpr`].
pub fn register_builtins(registry: &PluginRegistry) -> Result<Vec<Registration>, PluginError> {
    let plugin_id = "builtin.matchers";
    let matchers: Vec<Arc<dyn Matcher>> = vec![
        Arc::new(builtins::ReflectMatcher::default_instance()),
        Arc::new(builtins::SignatureMatcher::default_instance()),
        Arc::new(builtins::DiffMatcher::default_instance()),
        Arc::new(builtins::TimeMatcher::default_instance()),
        Arc::new(builtins::CallbackMatcher::default_instance()),
        Arc::new(builtins::AnomalyMatcher::default_instance()),
    ];
    let mut handles = Vec::with_capacity(matchers.len());
    for m in matchers {
        handles.push(registry.register_matcher(plugin_id, m)?);
    }
    Ok(handles)
}
