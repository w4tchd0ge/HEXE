//! What a check run produces: a [`Verdict`] (matched / not-matched /
//! inconclusive), the [`Issue`] a match promotes to, and the one-way map from an
//! `Issue` to a [`FindingDraft`] (`OriginKind::ScanIssue`) carrying the
//! store-backed `HitRecord`.

use std::sync::Arc;

use crate::findings::{FindingDraft, Origin, OriginKind, Severity};
use crate::insertion::Context;
use crate::matcher::{HitRecord, PayloadView, TransactionId};

use super::check::CheckInfo;
use super::oast::OastEvidence;

/// The three-state outcome of a check run (spec §6: required-capture missing →
/// `inconclusive`, distinct from "no vuln").
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// The detect expression fired; carries the promoted issue.
    Matched(Box<Issue>),
    /// Every payload ran and nothing fired — the target looks safe for this
    /// check.
    NotMatched,
    /// The check's `[check.when]` preconditions did not hold (the wrong
    /// method, a baseline that is not a 403, …): it says nothing about the
    /// target either way.
    NotApplicable {
        /// A short, already-safe reason.
        reason: String,
    },
    /// The run could not reach a confident decision (a required capture
    /// produced nothing, or the detect step returned no response).
    Inconclusive {
        /// A short, already-safe reason.
        reason: String,
    },
}

impl Verdict {
    /// The issue, if the verdict matched.
    pub fn issue(&self) -> Option<&Issue> {
        match self {
            Self::Matched(issue) => Some(issue),
            _ => None,
        }
    }

    /// True for [`Verdict::Matched`].
    pub fn matched(&self) -> bool {
        matches!(self, Self::Matched(_))
    }

    /// True for [`Verdict::NotApplicable`].
    pub fn not_applicable(&self) -> bool {
        matches!(self, Self::NotApplicable { .. })
    }

    /// True for [`Verdict::Inconclusive`].
    pub fn inconclusive(&self) -> bool {
        matches!(self, Self::Inconclusive { .. })
    }
}

/// A scanner issue: a matched check at an insertion point, with the evidence the
/// matcher produced. One-way promotes to a [`FindingDraft`].
#[derive(Debug, Clone, PartialEq)]
pub struct Issue {
    /// The check that fired.
    pub check_id: String,
    /// The check's display name.
    pub name: String,
    /// The check's severity.
    pub severity: Severity,
    /// The check's tags.
    pub tags: Vec<String>,
    /// The blended detect confidence `0.0..=1.0`.
    pub confidence: f64,
    /// The insertion context the payload landed in.
    pub insertion: Context,
    /// The payload (raw + transformed) that triggered it.
    pub payload: PayloadView,
    /// The store-backed evidence (shared with findings/Canary/Apprentice).
    pub hit: HitRecord,
    /// The `origin_ref` of the triggering exchange(s) (`scan/check/step`).
    pub origin_ref: String,
    /// The check's descriptive text (description, remediation, what to
    /// verify, references).
    pub info: Arc<CheckInfo>,
    /// The out-of-band interactions that confirmed it (a `callback` check,
    /// M8), oldest first, at most
    /// [`MAX_ISSUE_INTERACTIONS`](super::oast::MAX_ISSUE_INTERACTIONS).
    pub oast: Vec<OastEvidence>,
}

impl Issue {
    /// The transactions the evidence references.
    pub fn transactions(&self) -> &[TransactionId] {
        &self.hit.txns
    }

    /// Promotes this issue to a [`FindingDraft`] (`OriginKind::ScanIssue`). The
    /// draft is pre-`normalise`d-friendly (title set, severity carried, origin
    /// attributed); the `HitRecord` rides on [`Self::hit`] and is attached as
    /// evidence by the findings layer. The description is left to the operator
    /// (payload bytes are untrusted and are not interpolated into Markdown
    /// here; the findings export escapes everything it emits). The check's own
    /// `description` / `verify` / `remediation` text (written by the check's
    /// author, not taken from traffic) seeds the draft.
    pub fn to_finding_draft(&self) -> FindingDraft {
        let mut draft = FindingDraft::titled(&self.name);
        draft.severity = self.severity;
        draft.tags = self.tags.iter().cloned().collect();
        let mut description = self.info.description.clone().unwrap_or_default();
        if let Some(verify) = &self.info.verify {
            if !description.is_empty() {
                description.push_str("\n\n");
            }
            description.push_str("To verify: ");
            description.push_str(verify);
        }
        if !self.oast.is_empty() {
            // Typed fields only: no server-controlled text reaches Markdown.
            if !description.is_empty() {
                description.push_str("\n\n");
            }
            description.push_str("Out-of-band interactions (Oracle):");
            for e in &self.oast {
                let at =
                    e.at.duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs())
                        .unwrap_or(0);
                description.push_str(&format!(
                    "\n- {} from {} (payload {}, unix time {at})",
                    e.kind,
                    e.client_ip,
                    e.payload_id.as_str()
                ));
            }
        }
        draft.description = description;
        draft.remediation = self.info.remediation.clone().unwrap_or_default();
        draft.origin = Some(Origin {
            kind: OriginKind::ScanIssue,
            reference: self.origin_ref.clone(),
        });
        draft
    }
}

/// The full report of one check run: the verdict plus provenance the caller
/// needs (how many requests went out, every persisted transaction, whether
/// calibration ran).
#[derive(Debug, Clone)]
pub struct RunReport {
    /// The check that was run.
    pub check_id: String,
    /// The outcome.
    pub verdict: Verdict,
    /// Total probe requests sent (calibration + tests).
    pub requests_sent: usize,
    /// Every exchange persisted to history, in order.
    pub transactions: Vec<TransactionId>,
    /// Whether calibration (baseline + controls) ran.
    pub calibrated: bool,
    /// Further issues of the same run, after the one in the verdict — only a
    /// check with `stop_on_first = false` reports more than one.
    pub more_issues: Vec<Issue>,
}

impl RunReport {
    /// The issue, if the run matched.
    pub fn issue(&self) -> Option<&Issue> {
        self.verdict.issue()
    }

    /// Every issue of the run, in payload order.
    pub fn issues(&self) -> impl Iterator<Item = &Issue> {
        self.verdict.issue().into_iter().chain(&self.more_issues)
    }
}
