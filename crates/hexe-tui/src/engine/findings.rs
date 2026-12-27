//! Findings (V1): the engine side of [`EngineHandle::findings`].
//!
//! The project's [`FindingsStore`] is opened when the engine starts, on the
//! one engagement DB (`<project>/history.sqlite`) the findings tables share
//! with traffic and assets since F5; a pre-F5 standalone `findings.sqlite` is
//! absorbed once and retired. The UI never touches SQLite. Every call on
//! [`FindingsApi`] returns a [`RequestId`] at once and answers later with
//! one [`EngineNotice::Findings`] carrying a [`FindingsReply`] or the error
//! text (caps and validation errors are worded for a toast). Changes made
//! by anyone are forwarded as [`EngineNotice::FindingsChanged`]; a lagging
//! subscription becomes one [`EngineNotice::FindingsResync`].

// Not every call has a caller in the tab yet (tags, hosts, reorder).
#![allow(dead_code)]

use std::future::Future;
use std::path::{Path, PathBuf};

use bytes::Bytes;
use hexe_core::findings::export::{self, ExportError, ExportOptions, ExportWritten, MarkdownCopy};
use hexe_core::findings::{
    BlobRef, DuplicateHint, DuplicateProbe, Evidence, EvidenceId, Finding, FindingDraft, FindingId,
    FindingSummary, FindingTally, FindingsError, FindingsQuery, FindingsResult, FindingsStore,
    Highlight, ImportOutcome, MergeOutcome, NewEvidence, PlaceCut, Selection, Status, StoreOptions,
};
use hexe_core::history::{HistoryId, HistoryStore};
use tokio::sync::broadcast::error::RecvError;

use super::notice::{EngineNotice, NoticeTx, RequestId};
use super::{DataPaths, EngineHandle};

/// What a findings request produced.
#[derive(Debug, Clone, PartialEq)]
pub enum FindingsReply {
    /// [`FindingsApi::list`]: one page and the filter's total.
    Page {
        /// The rows.
        rows: Vec<FindingSummary>,
        /// How many match the filters.
        total: u64,
        /// The same by severity and status, those the query hides too.
        tally: Vec<FindingTally>,
    },
    /// [`FindingsApi::get`].
    Finding(Option<Box<Finding>>),
    /// [`FindingsApi::create`], [`FindingsApi::create_from_history`],
    /// [`FindingsApi::update`]: the finding as stored.
    Saved(Box<Finding>),
    /// [`FindingsApi::delete`] / [`FindingsApi::remove_evidence`]: whether
    /// it existed.
    Deleted(bool),
    /// [`FindingsApi::evidence`].
    Evidence(Vec<Evidence>),
    /// [`FindingsApi::add_evidence`], [`FindingsApi::add_evidence_from_history`],
    /// [`FindingsApi::set_highlights`], [`FindingsApi::set_caption`].
    EvidenceSaved(Box<Evidence>),
    /// [`FindingsApi::reorder_evidence`].
    Reordered,
    /// [`FindingsApi::places`]: the finding's exchanges, cut at the marks.
    Places(Vec<PlaceCut>),
    /// [`FindingsApi::markdown`]: a finding for the clipboard.
    Markdown {
        /// The text and what it leaves out.
        copy: MarkdownCopy,
        /// Header values masked.
        redacted: usize,
    },
    /// [`FindingsApi::blob`].
    Blob(Option<Bytes>),
    /// [`FindingsApi::duplicates`].
    Duplicates(Vec<DuplicateHint>),
    /// [`FindingsApi::tags`] / [`FindingsApi::hosts`]: values and counts.
    Tally(Vec<(String, u64)>),
    /// [`FindingsApi::export`]: what was written.
    Exported(ExportWritten),
    /// [`FindingsApi::export`] without `overwrite`: this file exists, and
    /// nothing was written (the tab asks, then exports again).
    ExportExists(PathBuf),
    /// [`FindingsApi::import`].
    Imported(ImportOutcome),
    /// [`FindingsApi::merge_evidence`].
    Merged(MergeOutcome),
    /// [`FindingsApi::dismiss_duplicate`].
    Dismissed,
}

/// Opening words of [`FindingsError::Conflict`]'s message: replies carry
/// error text, and the tab tells a version conflict (reload, never
/// overwrite) from other failures by it ([`is_conflict`]).
const CONFLICT_PREFIX: &str = "finding changed meanwhile";

/// True if a findings reply's error text is an optimistic-concurrency
/// conflict (the finding changed since it was read).
pub fn is_conflict(error: &str) -> bool {
    error.starts_with(CONFLICT_PREFIX)
}

/// Request-id access to the findings store
/// ([`EngineHandle::findings`]). Every method returns at once.
#[derive(Debug, Clone, Copy)]
pub struct FindingsApi<'a> {
    pub(super) handle: &'a EngineHandle,
}

impl<'a> FindingsApi<'a> {
    pub(super) fn new(handle: &'a EngineHandle) -> Self {
        Self { handle }
    }

    /// Whether a store is open (none only if even memory failed).
    pub fn available(&self) -> bool {
        self.handle.inner.findings.is_some()
    }

    fn spawn<F, Fut>(&self, f: F) -> RequestId
    where
        F: FnOnce(FindingsStore, Option<HistoryStore>) -> Fut + Send + 'static,
        Fut: Future<Output = FindingsResult<FindingsReply>> + Send + 'static,
    {
        let request = self.handle.next_request();
        let store = self.handle.inner.findings.clone();
        let history = self.handle.inner.history.clone();
        let ui = self.handle.inner.ui.clone();
        tokio::spawn(async move {
            let result = match store {
                Some(s) => f(s, history).await.map_err(|e| e.to_string()),
                None => Err("findings are not available".to_owned()),
            };
            ui.deliver(EngineNotice::Findings { request, result }).await;
        });
        request
    }

    /// The findings matching `query`, with the filter's total.
    pub fn list(&self, query: FindingsQuery) -> RequestId {
        self.spawn(|s, _| async move {
            let total = s.count(query.clone()).await?;
            let tally = s.tally(query.clone()).await?;
            let rows = s.list(query).await?;
            Ok(FindingsReply::Page { rows, total, tally })
        })
    }

    /// One finding.
    pub fn get(&self, id: FindingId) -> RequestId {
        self.spawn(
            move |s, _| async move { Ok(FindingsReply::Finding(s.get(id).await?.map(Box::new))) },
        )
    }

    /// Creates a finding with `evidence`.
    pub fn create(&self, draft: FindingDraft, evidence: Vec<NewEvidence>) -> RequestId {
        self.spawn(|s, _| async move {
            Ok(FindingsReply::Saved(Box::new(
                s.create(draft, evidence).await?,
            )))
        })
    }

    /// Creates a finding whose first evidence pins history row `row`
    /// (full bytes copied; `highlights` index into them).
    pub fn create_from_history(
        &self,
        draft: FindingDraft,
        row: HistoryId,
        highlights: Vec<Highlight>,
    ) -> RequestId {
        self.spawn(move |s, history| async move {
            let history = history.ok_or(FindingsError::HistoryMissing(row))?;
            let evidence =
                hexe_core::findings::evidence_from_history(&history, row, highlights, None).await?;
            Ok(FindingsReply::Saved(Box::new(
                s.create(draft, vec![evidence]).await?,
            )))
        })
    }

    /// Creates a finding whose first evidence pins history row `row`, then
    /// `extra` (BX7: a paired canary sighting's note and attachment).
    pub fn create_from_history_with(
        &self,
        draft: FindingDraft,
        row: HistoryId,
        highlights: Vec<Highlight>,
        extra: Vec<NewEvidence>,
    ) -> RequestId {
        self.spawn(move |s, history| async move {
            let history = history.ok_or(FindingsError::HistoryMissing(row))?;
            let first =
                hexe_core::findings::evidence_from_history(&history, row, highlights, None).await?;
            let mut evidence = vec![first];
            evidence.extend(extra);
            Ok(FindingsReply::Saved(Box::new(
                s.create(draft, evidence).await?,
            )))
        })
    }

    /// Replaces the editable fields if the finding is still at `version`.
    pub fn update(&self, id: FindingId, version: u64, draft: FindingDraft) -> RequestId {
        self.spawn(move |s, _| async move {
            Ok(FindingsReply::Saved(Box::new(
                s.update(id, version, draft).await?,
            )))
        })
    }

    /// Deletes a finding and its evidence.
    pub fn delete(&self, id: FindingId) -> RequestId {
        self.spawn(move |s, _| async move { Ok(FindingsReply::Deleted(s.delete(id).await?)) })
    }

    /// A finding's evidence, in order.
    pub fn evidence(&self, id: FindingId) -> RequestId {
        self.spawn(move |s, _| async move { Ok(FindingsReply::Evidence(s.evidence(id).await?)) })
    }

    /// The places finding `id` was seen at, cut to the lines around their
    /// marks (the store reads every pinned message, off the UI thread).
    pub fn places(&self, id: FindingId) -> RequestId {
        self.spawn(move |s, _| async move { Ok(FindingsReply::Places(s.places(id).await?)) })
    }

    /// Finding `id` as Markdown for the clipboard: credential headers
    /// masked as the export dialog does by default, messages cut at the
    /// marks so that it fits.
    pub fn markdown(&self, id: FindingId) -> RequestId {
        self.spawn(move |s, _| async move {
            let bundle = s.bundle(Selection::Ids(vec![id]), Vec::new(), true).await?;
            tokio::task::spawn_blocking(move || {
                let headers = export::default_redact_headers();
                let (bundle, redacted) = export::prepare(bundle, true, Some(&headers));
                let finding = bundle.findings.first().ok_or(FindingsError::NotFound(id))?;
                Ok(FindingsReply::Markdown {
                    copy: export::clipboard_markdown(finding, &bundle.blobs),
                    redacted,
                })
            })
            .await
            .map_err(|e| FindingsError::Worker(e.to_string()))?
        })
    }

    /// Adds an evidence item.
    pub fn add_evidence(&self, finding: FindingId, evidence: NewEvidence) -> RequestId {
        self.spawn(move |s, _| async move {
            Ok(FindingsReply::EvidenceSaved(Box::new(
                s.add_evidence(finding, evidence).await?,
            )))
        })
    }

    /// Pins history row `row` as evidence of `finding`.
    pub fn add_evidence_from_history(
        &self,
        finding: FindingId,
        row: HistoryId,
        highlights: Vec<Highlight>,
        caption: Option<String>,
    ) -> RequestId {
        self.spawn(move |s, history| async move {
            let history = history.ok_or(FindingsError::HistoryMissing(row))?;
            let ev = s
                .add_evidence_from_history(finding, &history, row, highlights, caption)
                .await?;
            Ok(FindingsReply::EvidenceSaved(Box::new(ev)))
        })
    }

    /// Replaces an exchange's highlights.
    pub fn set_highlights(&self, id: EvidenceId, highlights: Vec<Highlight>) -> RequestId {
        self.spawn(move |s, _| async move {
            Ok(FindingsReply::EvidenceSaved(Box::new(
                s.set_highlights(id, highlights).await?,
            )))
        })
    }

    /// Sets or clears an evidence caption.
    pub fn set_caption(&self, id: EvidenceId, caption: Option<String>) -> RequestId {
        self.spawn(move |s, _| async move {
            Ok(FindingsReply::EvidenceSaved(Box::new(
                s.set_evidence_caption(id, caption).await?,
            )))
        })
    }

    /// Removes an evidence item.
    pub fn remove_evidence(&self, id: EvidenceId) -> RequestId {
        self.spawn(
            move |s, _| async move { Ok(FindingsReply::Deleted(s.remove_evidence(id).await?)) },
        )
    }

    /// Reorders a finding's evidence.
    pub fn reorder_evidence(&self, finding: FindingId, order: Vec<EvidenceId>) -> RequestId {
        self.spawn(move |s, _| async move {
            s.reorder_evidence(finding, order).await?;
            Ok(FindingsReply::Reordered)
        })
    }

    /// The bytes of a pinned blob.
    pub fn blob(&self, blob: BlobRef) -> RequestId {
        self.spawn(move |s, _| async move { Ok(FindingsReply::Blob(s.blob(blob).await?)) })
    }

    /// Possible duplicates of `probe`.
    pub fn duplicates(&self, probe: DuplicateProbe) -> RequestId {
        self.spawn(|s, _| async move { Ok(FindingsReply::Duplicates(s.duplicates(probe).await?)) })
    }

    /// Exports the selected findings with `statuses` to `path` (V5): the
    /// store reads them, the files are rendered and written on the
    /// blocking pool. An existing file (without `options.overwrite`)
    /// answers [`FindingsReply::ExportExists`].
    pub fn export(
        &self,
        selection: Selection,
        statuses: Vec<Status>,
        options: ExportOptions,
        path: PathBuf,
    ) -> RequestId {
        self.spawn(move |s, _| async move {
            // Redaction rewrites the blob references, so it needs the
            // bytes even when they are left out of the file.
            let bytes = options.include_bytes || options.redact.is_some();
            let bundle = s.bundle(selection, statuses, bytes).await?;
            let written =
                tokio::task::spawn_blocking(move || export::export(bundle, &options, &path))
                    .await
                    .map_err(|e| FindingsError::Worker(e.to_string()))?;
            match written {
                Ok(w) => Ok(FindingsReply::Exported(w)),
                Err(ExportError::Exists { path }) => Ok(FindingsReply::ExportExists(path)),
                Err(e) => Err(e.into()),
            }
        })
    }

    /// Imports a `hexe.findings/v1` file (V5): read and validated on the
    /// blocking pool, then added in one transaction (ids already here
    /// refuse the whole file).
    pub fn import(&self, path: PathBuf) -> RequestId {
        self.spawn(move |s, _| async move {
            let bundle = tokio::task::spawn_blocking(move || export::read_import(&path))
                .await
                .map_err(|e| FindingsError::Worker(e.to_string()))?;
            Ok(FindingsReply::Imported(s.import(bundle?).await?))
        })
    }

    /// Copies `from`'s evidence into `into` (V4 Merge evidence).
    pub fn merge_evidence(&self, from: FindingId, into: FindingId) -> RequestId {
        self.spawn(move |s, _| async move {
            Ok(FindingsReply::Merged(s.merge_evidence(from, into).await?))
        })
    }

    /// Remembers that `a` and `b` are not duplicates (V4 Dismiss).
    pub fn dismiss_duplicate(&self, a: FindingId, b: FindingId) -> RequestId {
        self.spawn(move |s, _| async move {
            s.dismiss_duplicate(a, b).await?;
            Ok(FindingsReply::Dismissed)
        })
    }

    /// Tags in use, with counts.
    pub fn tags(&self) -> RequestId {
        self.spawn(|s, _| async move { Ok(FindingsReply::Tally(s.tags().await?)) })
    }

    /// Asset hosts in use, with counts.
    pub fn hosts(&self) -> RequestId {
        self.spawn(|s, _| async move { Ok(FindingsReply::Tally(s.hosts().await?)) })
    }
}

/// Opens the project's findings database, falling back to memory (with a
/// warning) when the file is unusable, and to nothing when even that fails.
pub(super) async fn open_findings(
    paths: Option<&DataPaths>,
    ui: &NoticeTx,
) -> Option<FindingsStore> {
    let mut why = "no data directory".to_owned();
    let mut short = "no data directory";
    if let Some(p) = paths {
        let ready = match p.history_db.parent().map(Path::to_path_buf) {
            Some(dir) => tokio::task::spawn_blocking(move || super::create_private_dir_all(&dir))
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string())),
            None => Ok(()),
        };
        match ready {
            // F5: findings live in the one engagement DB (the history file),
            // not a separate findings.sqlite. Open there, then fold in a
            // pre-F5 standalone findings.sqlite once and retire it.
            Ok(()) => match FindingsStore::open(&p.history_db, StoreOptions::default()).await {
                Ok(s) => {
                    super::absorb_legacy_findings(&s, &p.findings_db, ui).await;
                    return Some(s);
                }
                Err(e) => {
                    short = match e {
                        FindingsError::Locked => "database locked",
                        FindingsError::Newer { .. } => "project is from a newer hexe",
                        _ => "database unavailable",
                    };
                    why = e.to_string();
                }
            },
            Err(e) => {
                short = "database unavailable";
                why = e;
            }
        }
    }
    tracing::warn!(reason = %why, "findings database unavailable; keeping findings in memory");
    ui.deliver(EngineNotice::Warning(format!(
        "Findings in memory only ({short}) · see log"
    )))
    .await;
    match FindingsStore::open_in_memory(StoreOptions::default()).await {
        Ok(s) => Some(s),
        Err(e) => {
            tracing::error!(error = %e, "in-memory findings failed; findings are off");
            None
        }
    }
}

/// Forwards store changes to the UI until the store or the UI is gone.
/// Changes are user-initiated and few, so each is delivered.
pub(super) async fn forward_findings(store: FindingsStore, ui: NoticeTx) {
    let mut events = store.subscribe();
    // Only the receiver is kept: the task ends when the engine drops the
    // store (the sender), not when this task would keep it alive.
    drop(store);
    loop {
        let notice = match events.recv().await {
            Ok(event) => EngineNotice::FindingsChanged(event),
            Err(RecvError::Lagged(_)) => EngineNotice::FindingsResync,
            Err(RecvError::Closed) => break,
        };
        if !ui.deliver(notice).await {
            break;
        }
    }
}

#[cfg(test)]
mod conflict_tests {
    use super::*;

    #[test]
    fn conflict_text_is_recognised() {
        let e = FindingsError::Conflict {
            expected: 1,
            found: 2,
        };
        assert!(is_conflict(&e.to_string()), "{e}");
        assert!(!is_conflict(&FindingsError::TooMuchEvidence.to_string()));
    }
}
