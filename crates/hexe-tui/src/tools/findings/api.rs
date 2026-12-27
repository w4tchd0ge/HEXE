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

use crate::engine::findings_keep::LeftEdit;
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
    /// HEXE closes: saves these edits, or writes them to a file. Shutdown
    /// waits for it; nothing answers.
    fn keep(&self, left: Vec<LeftEdit>);
    /// Deletes a finding.
    fn delete(&self, id: FindingId) -> RequestId;
    /// A finding's evidence.
    fn evidence(&self, id: FindingId) -> RequestId;
    /// A finding's places, cut at their marks.
    fn places(&self, id: FindingId) -> RequestId;
    /// A finding as Markdown for the clipboard.
    fn markdown(&self, id: FindingId) -> RequestId;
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
    /// Completes the typed export/import path (rule 12); `None` when there
    /// is nothing to complete. Asks the engine's assets off the UI thread.
    fn complete_path(&self, typed: String) -> Option<RequestId>;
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
    fn keep(&self, left: Vec<LeftEdit>) {
        self.findings().keep(left);
    }
    fn delete(&self, id: FindingId) -> RequestId {
        self.findings().delete(id)
    }
    fn evidence(&self, id: FindingId) -> RequestId {
        self.findings().evidence(id)
    }
    fn places(&self, id: FindingId) -> RequestId {
        self.findings().places(id)
    }
    fn markdown(&self, id: FindingId) -> RequestId {
        self.findings().markdown(id)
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
    fn complete_path(&self, typed: String) -> Option<RequestId> {
        Some(self.assets().complete(typed))
    }
}
