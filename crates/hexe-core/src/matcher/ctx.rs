//! The context a matcher evaluates over (spec §5):
//! `ctx = { baseline, controls[], test, payload{raw,transformed}, insertion,
//! timing, oast[] }`.
//!
//! Timing is carried **per [`Observation`]** rather than as one top-level field
//! (a superset of the spec shape): `time` needs a baseline distribution *and*
//! one-or-more test samples, and `test` is a response-**set** under parallel
//! steps (spec §6 wrinkle), so each observation owns its own
//! [`Timings`](crate::net::Timings). A single-request probe is a length-1
//! `test`.

use std::time::Duration;

use crate::http::HttpMessage;
use crate::insertion::Context;
use crate::net::Timings;
use crate::oast::{Interaction, InteractionKind};

use super::hit::TransactionId;

/// One observed request/response exchange: the response bytes, its timing and
/// the store id it is pinned to. Matchers read responses; evidence points back
/// at `txn`.
#[derive(Debug, Clone, Copy)]
pub struct Observation<'a> {
    /// The response under inspection.
    pub response: &'a HttpMessage,
    /// Its timing breakdown (from `net::Client`).
    pub timing: Timings,
    /// The transaction id this exchange is stored under.
    pub txn: TransactionId,
}

impl<'a> Observation<'a> {
    /// A new observation.
    pub fn new(response: &'a HttpMessage, timing: Timings, txn: TransactionId) -> Self {
        Self {
            response,
            timing,
            txn,
        }
    }

    /// A round-trip time for timing comparisons: time-to-first-byte when known
    /// (closest to the server's processing delay), else the whole exchange.
    pub fn rtt(&self) -> Duration {
        self.timing.ttfb.unwrap_or(self.timing.total)
    }

    /// The response status code, if the response has a status line.
    pub fn status(&self) -> Option<u16> {
        self.response.status_code()
    }

    /// The response body length in bytes.
    pub fn body_len(&self) -> usize {
        self.response.body().len()
    }

    /// The lower-cased `Content-Type` value (media type only, parameters
    /// dropped), if present and valid UTF-8.
    pub fn content_type(&self) -> Option<String> {
        let header = self.response.header("content-type")?;
        let raw = &self.response.as_bytes()[header.value.range()];
        let text = std::str::from_utf8(raw).ok()?;
        let media = text.split(';').next().unwrap_or(text).trim();
        if media.is_empty() {
            None
        } else {
            Some(media.to_ascii_lowercase())
        }
    }
}

/// The payload before and after its transmutation recipe (spec §5
/// `payload{raw,transformed}`). `raw` is the pre-encoding form `reflect
/// decoded` looks for; `transformed` is what was actually sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayloadView {
    /// The payload before its recipe (pre-encoding form).
    pub raw: Vec<u8>,
    /// The payload after its recipe, as sent on the wire.
    pub transformed: Vec<u8>,
}

impl PayloadView {
    /// A payload with no recipe (raw == transformed).
    pub fn verbatim(bytes: impl Into<Vec<u8>>) -> Self {
        let bytes = bytes.into();
        Self {
            raw: bytes.clone(),
            transformed: bytes,
        }
    }

    /// A payload with distinct raw and transformed forms.
    pub fn transformed(raw: impl Into<Vec<u8>>, transformed: impl Into<Vec<u8>>) -> Self {
        Self {
            raw: raw.into(),
            transformed: transformed.into(),
        }
    }
}

/// An out-of-band channel a [`callback`](super::builtins::callback) interaction
/// arrives over (spec §5 `channels: dns/http`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OobChannel {
    /// A DNS lookup of the payload label.
    Dns,
    /// An HTTP(S) request to the payload label.
    Http,
    /// An SMTP(S) session naming the payload (opt-in: `channels = ["smtp"]`;
    /// the default channels stay dns + http, spec §5).
    Smtp,
}

impl OobChannel {
    /// Maps an OAST [`InteractionKind`] to a channel, if the matcher handles
    /// it (SMTP only when a check lists it among its channels).
    pub fn from_interaction_kind(kind: InteractionKind) -> Option<Self> {
        match kind {
            InteractionKind::Dns => Some(Self::Dns),
            InteractionKind::Http => Some(Self::Http),
            InteractionKind::Smtp => Some(Self::Smtp),
        }
    }

    /// Short label.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dns => "dns",
            Self::Http => "http",
            Self::Smtp => "smtp",
        }
    }
}

/// A correlated out-of-band interaction, reduced to what the `callback` matcher
/// needs: which channel it came over, the correlated payload token, and the raw
/// observable bytes the matcher can verify the token against.
///
/// Built from an [`oast::Interaction`](crate::oast::Interaction) by the check
/// runner (M5/M8), which owns correlation (payload-id → probe); M4 only
/// consumes the already-correlated signal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OastSignal {
    /// The channel the interaction arrived over.
    pub channel: OobChannel,
    /// The correlated payload token/label (the OAST subdomain or path minted
    /// for this probe).
    pub token: String,
    /// The server-assigned interaction id (for the evidence note).
    pub interaction_id: String,
    /// The raw observable (DNS query packet, or the HTTP request bytes) the
    /// token can be verified against.
    pub observed: Vec<u8>,
    /// The transaction the interaction is tied to, if persisted.
    pub txn: Option<TransactionId>,
}

impl OastSignal {
    /// Builds a signal from a correlated OAST interaction and the `token` it was
    /// correlated to. Returns `None` for an interaction of a kind no `callback`
    /// channel covers. The observable is the DNS query packet, the HTTP
    /// request bytes or the SMTP transcript; server-controlled, so treated
    /// purely as bytes.
    pub fn from_interaction(interaction: &Interaction, token: impl Into<String>) -> Option<Self> {
        let channel = OobChannel::from_interaction_kind(interaction.kind)?;
        let observed = match channel {
            OobChannel::Dns => interaction
                .dns
                .as_ref()
                .map(|d| d.raw_query.clone())
                .unwrap_or_default(),
            OobChannel::Http => interaction
                .http
                .as_ref()
                .map(|h| h.request.as_bytes().to_vec())
                .unwrap_or_default(),
            OobChannel::Smtp => interaction
                .smtp
                .as_ref()
                .map(|s| s.conversation.as_bytes().to_vec())
                .unwrap_or_default(),
        };
        Some(Self {
            channel,
            token: token.into(),
            interaction_id: interaction.id.as_str().to_owned(),
            observed,
            txn: None,
        })
    }

    /// Sets the transaction this signal is tied to.
    #[must_use]
    pub fn with_txn(mut self, txn: TransactionId) -> Self {
        self.txn = Some(txn);
        self
    }
}

/// The bundle a matcher decides over. Borrows its responses; cheap to build per
/// evaluation.
#[derive(Debug, Clone)]
pub struct MatchCtx<'a> {
    /// The unmodified request's response (the calibration baseline).
    pub baseline: Observation<'a>,
    /// 1–2 benign canary control responses (calibration, spec §5).
    pub controls: Vec<Observation<'a>>,
    /// The probe response-set. Length 1 for a single request; N for a parallel
    /// step's response-set.
    pub test: Vec<Observation<'a>>,
    /// The payload before/after its recipe.
    pub payload: PayloadView,
    /// The insertion point under test (F3 taxonomy).
    pub insertion: Context,
    /// The token the OOB payload was minted with, for the `callback` matcher to
    /// confirm against a signal. `None` when no OAST payload was planted.
    pub callback_token: Option<String>,
    /// Correlated out-of-band interactions for this probe.
    pub oast: Vec<OastSignal>,
}

impl<'a> MatchCtx<'a> {
    /// A single-request context (one test observation, no controls). Controls,
    /// payload, insertion, OAST default to empty and can be set after.
    pub fn single(baseline: Observation<'a>, test: Observation<'a>) -> Self {
        Self {
            baseline,
            controls: Vec::new(),
            test: vec![test],
            payload: PayloadView::verbatim(Vec::new()),
            insertion: Context::Custom,
            callback_token: None,
            oast: Vec::new(),
        }
    }

    /// Sets the payload.
    #[must_use]
    pub fn with_payload(mut self, payload: PayloadView) -> Self {
        self.payload = payload;
        self
    }

    /// Sets the controls.
    #[must_use]
    pub fn with_controls(mut self, controls: Vec<Observation<'a>>) -> Self {
        self.controls = controls;
        self
    }

    /// Sets the insertion point.
    #[must_use]
    pub fn with_insertion(mut self, insertion: Context) -> Self {
        self.insertion = insertion;
        self
    }

    /// Sets the OAST signals and callback token.
    #[must_use]
    pub fn with_oast(mut self, token: impl Into<String>, oast: Vec<OastSignal>) -> Self {
        self.callback_token = Some(token.into());
        self.oast = oast;
        self
    }

    /// Replaces the test response-set.
    #[must_use]
    pub fn with_test_set(mut self, test: Vec<Observation<'a>>) -> Self {
        self.test = test;
        self
    }

    /// Every baseline-side observation (baseline + controls), the distribution
    /// calibration is computed over.
    pub fn baseline_and_controls(&self) -> impl Iterator<Item = &Observation<'a>> {
        std::iter::once(&self.baseline).chain(self.controls.iter())
    }
}
