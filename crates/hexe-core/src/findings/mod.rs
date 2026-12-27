//! Findings (V1): curated, reportable vulnerabilities with pinned evidence.
//!
//! A [`Finding`] is a tester's statement ("Stored XSS in /profile `bio`,
//! High, CVSS 4.0 …"): title, [`Status`], [`Severity`] (derived from the
//! [`Cvss4`] score when a vector is set, hand-chosen otherwise), affected
//! [`Asset`]s, Markdown description / risk / remediation, [`Reference`]s,
//! tags, the user's own note and ordered [`Evidence`]. Each exchange among
//! the evidence is a *place* the finding was seen at
//! ([`FindingsStore::places`]). Ids are UUIDv7 ([`FindingId`]); each
//! project also numbers its findings `F-1`, `F-2`, … (never reused).
//!
//! Scanner issues (H1) stay separate automated output and convert into
//! findings; tool *discoveries* are [`crate::tools::Discovery`].
//!
//! # Storage
//!
//! [`FindingsStore`] keeps `<project>/findings.sqlite` (0600, WAL,
//! `application_id` `"hxfi"`, migrations like history's). Evidence bytes
//! are copied into ref-counted, content-addressed blobs, so deleting or
//! clearing history never touches a finding; a history id is kept only as
//! provenance. Every write is one transaction and is announced as a
//! [`FindingsEvent`].
//!
//! # Caps
//!
//! Over-cap input is refused with a typed error ([`ValidationError`]) and
//! never truncated: blobs (request, response) [`MAX_BLOB_BYTES`],
//! attachments [`MAX_ATTACHMENT_BYTES`], [`MAX_EVIDENCE_PER_FINDING`]
//! evidence items per finding, Markdown text [`MAX_TEXT_BYTES`]. The one
//! exception is evidence pinned from a tool ([`evidence_from_history`],
//! [`NewEvidence::capped`]): an exchange over the blob cap is kept as a
//! cut prefix with its `*_truncated` flag set, so a finding can still be
//! filed against a 50 MB download (the viewer says `truncated`).
//!
//! # Exchange format
//!
//! [`json`] reads and writes the `hexe.findings/v1` document (the model
//! with evidence bytes as base64); imports are validated like every write
//! and refuse ids the project already has ([`FindingsStore::import`]).
//! [`export`] writes Markdown or JSON files (redacted on request, atomic,
//! 0600); its module docs give the Markdown escaping rules.

pub mod cutout;
pub mod cvss;
mod evidence;
pub mod export;
mod id;
pub mod json;
mod model;
mod store;

pub use cutout::{CutSide, Cutout, PlaceCut, SideCut};
pub use cvss::{Cvss4, CvssError, Nomenclature};
pub use evidence::{
    sniff_media_type, validate_highlights, BlobRef, Evidence, EvidenceKind, Exchange, Highlight,
    NewEvidence, NewEvidenceKind, Side,
};
pub use id::{EvidenceId, FindingId, IdError};
pub use model::{
    normalise_title, origin_history_row, title_similarity, Asset, Finding, FindingDraft, Origin,
    OriginKind, Reference, Severity, Status, ValidationError,
};
pub use store::{
    evidence_from_history, DuplicateHint, DuplicateProbe, DuplicateReason, FindingOrigin,
    FindingPlace, FindingSort, FindingSummary, FindingTally, FindingsError, FindingsQuery,
    FindingsResult, FindingsStore, ImportOutcome, LegacyAbsorb, MergeOutcome, Selection, SortDir,
    StoreOptions, DB_FILE, DEFAULT_TITLE_SIMILARITY, MAX_PLACE_EVIDENCE,
};

/// Largest request or response blob (32 MiB).
pub const MAX_BLOB_BYTES: usize = 32 * 1024 * 1024;
/// Largest attachment (20 MiB).
pub const MAX_ATTACHMENT_BYTES: usize = 20 * 1024 * 1024;
/// Most evidence items one finding holds.
pub const MAX_EVIDENCE_PER_FINDING: usize = 200;
/// Largest Markdown text field (description, risk, remediation, note).
pub const MAX_TEXT_BYTES: usize = 1024 * 1024;
/// Longest title.
pub const MAX_TITLE_BYTES: usize = 1024;
/// Longest one-line field (author, URL, caption, origin).
pub const MAX_LINE_BYTES: usize = 8 * 1024;
/// Most tags on a finding.
pub const MAX_TAGS: usize = 64;
/// Longest tag.
pub const MAX_TAG_BYTES: usize = 64;
/// Most assets on a finding.
pub const MAX_ASSETS: usize = 256;
/// Most references on a finding.
pub const MAX_REFERENCES: usize = 256;
/// Most highlights on one exchange.
pub const MAX_HIGHLIGHTS: usize = 1000;
/// Longest highlight note.
pub const MAX_HIGHLIGHT_NOTE_BYTES: usize = 4096;

/// A change to the findings, broadcast to subscribers
/// ([`FindingsStore::subscribe`]). A receiver that lags should re-query.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FindingsEvent {
    /// A finding was created.
    Created {
        /// Its id.
        id: FindingId,
        /// Its number.
        seq: u32,
    },
    /// A finding's fields or evidence changed.
    Updated {
        /// Its id.
        id: FindingId,
        /// Its new version.
        version: u64,
    },
    /// A finding (and its evidence) was deleted.
    Deleted(FindingId),
}

#[cfg(test)]
mod tests;
