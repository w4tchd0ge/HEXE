//! What the Findings tool asks the engine for: the request-id calls of
//! [`FindingsApi`](crate::engine::findings::FindingsApi), behind a trait so
//! the tool's tests drive it with a fake that records calls and answer
//! through [`EngineNotice::Findings`](crate::engine::EngineNotice).

use std::path::PathBuf;

use hexe_core::findings::export::ExportOptions;
use hexe_core::findings::{
    BlobRef, DuplicateProbe, EvidenceId, FindingDraft, FindingId, FindingsQuery, Highlight,
    NewEvidence, Selection, Status,
};
use hexe_core::history::HistoryId;

use crate::engine::{EngineHandle, RequestId};

/// The findings calls the tool makes; every one returns at once and is
/// answered by one `EngineNotice::Findings` with the same request id.
pub trait FindingsCalls {
    /// One page of the list and the filter's total.
    fn list(&self, query: FindingsQuery) -> RequestId;
    /// One finding.
    fn get(&self, id: FindingId) -> RequestId;
    /// A new finding with evidence.
    fn create(&self, draft: FindingDraft, evidence: Vec<NewEvidence>) -> RequestId;
    /// A new finding pinning history row `row`.
    fn create_from_history(
        &self,
        draft: FindingDraft,
        row: HistoryId,
        highlights: Vec<Highlight>,
    ) -> RequestId;
    /// A new finding pinning history row `row`, then `extra` evidence
    /// (BX7: a paired canary sighting's note and attachment).
    fn create_from_history_with(
        &self,
        draft: FindingDraft,
        row: HistoryId,
        highlights: Vec<Highlight>,
        extra: Vec<NewEvidence>,
    ) -> RequestId;
    /// Replaces the editable fields if still at `version`.
    fn update(&self, id: FindingId, version: u64, draft: FindingDraft) -> RequestId;
    /// Deletes a finding.
    fn delete(&self, id: FindingId) -> RequestId;
    /// A finding's evidence.
    fn evidence(&self, id: FindingId) -> RequestId;
    /// Adds evidence.
    fn add_evidence(&self, finding: FindingId, evidence: NewEvidence) -> RequestId;
    /// Pins history row `row` as evidence.
    fn add_evidence_from_history(
        &self,
        finding: FindingId,
        row: HistoryId,
        highlights: Vec<Highlight>,
    ) -> RequestId;
    /// Removes an evidence item.
    fn remove_evidence(&self, id: EvidenceId) -> RequestId;
    /// A pinned blob's bytes.
    fn blob(&self, blob: BlobRef) -> RequestId;
    /// Possible duplicates.
    fn duplicates(&self, probe: DuplicateProbe) -> RequestId;
    /// Exports findings to a file or folder (V5).
    fn export(
        &self,
        selection: Selection,
        statuses: Vec<Status>,
        options: ExportOptions,
        path: PathBuf,
    ) -> RequestId;
    /// Imports a `hexe.findings/v1` file (V5).
    fn import(&self, path: PathBuf) -> RequestId;
    /// Copies `from`'s evidence into `into` (V4).
    fn merge_evidence(&self, from: FindingId, into: FindingId) -> RequestId;
    /// Remembers a pair as not duplicates (V4).
    fn dismiss_duplicate(&self, a: FindingId, b: FindingId) -> RequestId;
}

impl FindingsCalls for EngineHandle {
    fn list(&self, query: FindingsQuery) -> RequestId {
        self.findings().list(query)
    }
    fn get(&self, id: FindingId) -> RequestId {
        self.findings().get(id)
    }
    fn create(&self, draft: FindingDraft, evidence: Vec<NewEvidence>) -> RequestId {
        self.findings().create(draft, evidence)
    }
    fn create_from_history(
        &self,
        draft: FindingDraft,
        row: HistoryId,
        highlights: Vec<Highlight>,
    ) -> RequestId {
        self.findings().create_from_history(draft, row, highlights)
    }
    fn create_from_history_with(
        &self,
        draft: FindingDraft,
        row: HistoryId,
        highlights: Vec<Highlight>,
        extra: Vec<NewEvidence>,
    ) -> RequestId {
        self.findings()
            .create_from_history_with(draft, row, highlights, extra)
    }
    fn update(&self, id: FindingId, version: u64, draft: FindingDraft) -> RequestId {
        self.findings().update(id, version, draft)
    }
    fn delete(&self, id: FindingId) -> RequestId {
        self.findings().delete(id)
    }
    fn evidence(&self, id: FindingId) -> RequestId {
        self.findings().evidence(id)
    }
    fn add_evidence(&self, finding: FindingId, evidence: NewEvidence) -> RequestId {
        self.findings().add_evidence(finding, evidence)
    }
    fn add_evidence_from_history(
        &self,
        finding: FindingId,
        row: HistoryId,
        highlights: Vec<Highlight>,
    ) -> RequestId {
        self.findings()
            .add_evidence_from_history(finding, row, highlights, None)
    }
    fn remove_evidence(&self, id: EvidenceId) -> RequestId {
        self.findings().remove_evidence(id)
    }
    fn blob(&self, blob: BlobRef) -> RequestId {
        self.findings().blob(blob)
    }
    fn duplicates(&self, probe: DuplicateProbe) -> RequestId {
        self.findings().duplicates(probe)
    }
    fn export(
        &self,
        selection: Selection,
        statuses: Vec<Status>,
        options: ExportOptions,
        path: PathBuf,
    ) -> RequestId {
        self.findings().export(selection, statuses, options, path)
    }
    fn import(&self, path: PathBuf) -> RequestId {
        self.findings().import(path)
    }
    fn merge_evidence(&self, from: FindingId, into: FindingId) -> RequestId {
        self.findings().merge_evidence(from, into)
    }
    fn dismiss_duplicate(&self, a: FindingId, b: FindingId) -> RequestId {
        self.findings().dismiss_duplicate(a, b)
    }
}
