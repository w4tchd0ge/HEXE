//! The store-backed hit record — the shared evidence spine (spec §5, §12;
//! CLAUDE.md "Scanner design decisions 2026-11-14", decision (2)).
//!
//! A [`HitRecord`] references the transaction store **by id** (never an inline
//! blob copy): a single request/response pair is a length-1 [`HitRecord::txns`],
//! a parallel step's response-set is N, mirroring `single = degenerate
//! sequence`. It is deliberately decoupled from any one tool so findings, the
//! Canary tab and Apprentice can all carry the same evidence.

use std::fmt;
use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::findings::Side;
use crate::history::HistoryId;

/// A matcher's stable, namespaced id (`builtin.reflect`, `vendor.check`). Used
/// both as a registration key and as the label on a [`Verdict`](super::Verdict)
/// / [`HitRecord`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct MatcherId(String);

impl MatcherId {
    /// Wraps a string id.
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// The id as a string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for MatcherId {
    fn from(s: &str) -> Self {
        Self(s.to_owned())
    }
}

impl From<String> for MatcherId {
    fn from(s: String) -> Self {
        Self(s)
    }
}

impl fmt::Display for MatcherId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A transaction's id in the one history store (F1). A [`HitRecord`] pins its
/// evidence to these ids rather than copying bytes.
///
/// A bare `i64` newtype (not [`HistoryId`] directly) so the evidence model stays
/// usable for a probe that has not been persisted yet; [`From<HistoryId>`] keeps
/// the two aligned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct TransactionId(pub i64);

impl From<HistoryId> for TransactionId {
    fn from(id: HistoryId) -> Self {
        Self(id.0)
    }
}

impl From<i64> for TransactionId {
    fn from(id: i64) -> Self {
        Self(id)
    }
}

impl From<TransactionId> for HistoryId {
    fn from(id: TransactionId) -> Self {
        Self(id.0)
    }
}

impl fmt::Display for TransactionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// One highlighted byte range in one transaction's request or response.
///
/// `which` reuses the findings [`Side`] so matcher evidence and a promoted
/// finding share one request/response model. `byte_range` is a half-open range
/// into the raw message of transaction `txn`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceSpan {
    /// Which transaction the range lives in.
    pub txn: TransactionId,
    /// Request or response side.
    pub which: Side,
    /// Half-open byte range into the raw message.
    pub byte_range: Range<u32>,
}

impl EvidenceSpan {
    /// A span on a transaction's response.
    pub fn response(txn: TransactionId, byte_range: Range<u32>) -> Self {
        Self {
            txn,
            which: Side::Response,
            byte_range,
        }
    }

    /// A span on a transaction's request.
    pub fn request(txn: TransactionId, byte_range: Range<u32>) -> Self {
        Self {
            txn,
            which: Side::Request,
            byte_range,
        }
    }
}

/// A summary of a parallel response-set (`ctx.test[]` under parallel steps),
/// present only when the evidence spans more than one test transaction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetSummary {
    /// How many test transactions were judged.
    pub total: usize,
    /// How many of them matched.
    pub matched: usize,
    /// A short free-text note (e.g. a measured delay or hit count). Caller
    /// supplies already-sanitised text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// The unified, store-backed evidence record (spec §12 `[open]` #1, settled
/// 2026-11-14). Shared by findings, Canary and Apprentice.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HitRecord {
    /// Which matcher produced it.
    pub matcher_id: MatcherId,
    /// The matcher's confidence, `0.0..=1.0`.
    pub confidence: f64,
    /// Every transaction the evidence references, in order. Length 1 for a
    /// single pair; N for a parallel response-set.
    pub txns: Vec<TransactionId>,
    /// Byte-range highlights into those transactions.
    pub spans: Vec<EvidenceSpan>,
    /// Set statistics when the evidence spans a parallel response-set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_summary: Option<SetSummary>,
}

impl HitRecord {
    /// An empty record for `matcher_id` with the given confidence (no spans,
    /// no txns) — the shape a non-match or a timing-only verdict carries.
    pub fn empty(matcher_id: MatcherId, confidence: f64) -> Self {
        Self {
            matcher_id,
            confidence: clamp01(confidence),
            txns: Vec::new(),
            spans: Vec::new(),
            set_summary: None,
        }
    }

    /// Records a referenced transaction once (deduplicated, order preserved).
    pub fn touch_txn(&mut self, txn: TransactionId) {
        if !self.txns.contains(&txn) {
            self.txns.push(txn);
        }
    }

    /// Adds a span and ensures its transaction is referenced.
    pub fn add_span(&mut self, span: EvidenceSpan) {
        self.touch_txn(span.txn);
        self.spans.push(span);
    }

    /// Merges `other`'s txns and spans into this record, keeping this record's
    /// `matcher_id`/`confidence`. Used by the expression evaluator to fold the
    /// evidence of several matchers into one combined record.
    pub fn absorb(&mut self, other: &HitRecord) {
        for &txn in &other.txns {
            self.touch_txn(txn);
        }
        self.spans.extend(other.spans.iter().cloned());
    }
}

/// Clamps a confidence into `0.0..=1.0`, mapping NaN to `0.0`.
pub(crate) fn clamp01(v: f64) -> f64 {
    if v.is_nan() {
        0.0
    } else {
        v.clamp(0.0, 1.0)
    }
}
