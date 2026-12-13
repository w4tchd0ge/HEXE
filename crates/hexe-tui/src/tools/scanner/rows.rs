//! The Issues list's row model (SC2, `docs/ux/scanner-issues.md` §1–§3):
//! one row per issue key, its occurrences under it, the source filter.
//!
//! The tool keeps every occurrence it heard of as an [`IssueRow`] (a scan's
//! issue, a passive issue); the rows are derived from them on demand:
//! grouped by [`RowKey`] (the `IssueBook` key as the list sees it), the
//! best occurrence first, ordered by severity, then confidence, then first
//! seen. The selection is an index into the shown lines (the rows the filter
//! keeps, plus the expanded row's occurrences).

use std::collections::HashMap;

use hexe_core::findings::Severity;
use hexe_core::net::Target;

use super::{IssueRow, ScanTask, Scanner};
use crate::engine::{RequestId, ScanIssueView};

/// The task id of a passive occurrence: no scan raised it (never a real
/// request id, nor the `0` of a task loaded from the project).
pub(super) const PASSIVE_TASK: RequestId = RequestId::MAX;

/// Occurrences of one passive key kept in memory; older ones are counted,
/// not kept (the issue book keeps the rows).
const PASSIVE_KEEP: usize = 20;

/// True for an issue the passive runner raised (`passive/<check>`).
pub(super) fn is_passive(view: &ScanIssueView) -> bool {
    view.origin_ref.starts_with("passive/")
}

/// Which issues the list shows (§3): a view, never a deletion.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum SourceFilter {
    /// Every issue.
    #[default]
    All,
    /// Issues a scan raised.
    Active,
    /// Issues the passive checks raised.
    Passive,
}

impl SourceFilter {
    /// The word in the title and on the chip (`source: all`).
    pub(super) fn word(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Active => "active",
            Self::Passive => "passive",
        }
    }

    /// `scanner.source_next`: all → active → passive → all.
    pub(super) fn next(self) -> Self {
        match self {
            Self::All => Self::Active,
            Self::Active => Self::Passive,
            Self::Passive => Self::All,
        }
    }

    fn keeps(self, passive: bool) -> bool {
        match self {
            Self::All => true,
            Self::Active => !passive,
            Self::Passive => passive,
        }
    }
}

/// A row's identity: the issue book's key as far as the list knows it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum RowKey {
    /// A scan's issue: its check, where it ran (target and point, or the
    /// scan when nothing was kept) and its ordinal among that run's issues
    /// of the check (a variant: two issues of one run stay two rows).
    Active {
        /// The check id.
        check: String,
        /// Target and point (`https://shop.test param.value q`).
        at: String,
        /// The variant.
        n: usize,
    },
    /// A passive issue: its check, origin and the rest of its book key
    /// (QA-2615).
    Passive {
        /// The check id.
        check: String,
        /// `scheme://host[:port]`.
        origin: String,
        /// The issue's context label (path template, item digest).
        key: String,
    },
}

/// One row of the Issues list.
#[derive(Debug, Clone)]
pub(super) struct Row {
    /// Its key.
    pub key: RowKey,
    /// Indices into the tool's occurrences, the best first (highest
    /// confidence, latest on a tie).
    pub members: Vec<usize>,
    /// Raised by the passive checks.
    pub passive: bool,
    /// A variant: its check ran here more than once in one scan, so the row
    /// leads with what differs (`#21 <payload>`).
    pub variant: bool,
    /// Occurrences seen beyond the ones kept (passive).
    pub extra: usize,
    /// The highest severity of its occurrences.
    pub severity: Severity,
    /// The highest confidence of its occurrences.
    pub confidence: f64,
}

impl Row {
    /// Its occurrence count (`×N`).
    pub(super) fn count(&self) -> usize {
        self.members.len() + self.extra
    }

    /// The best occurrence's index.
    pub(super) fn best(&self) -> usize {
        self.members.first().copied().unwrap_or(0)
    }
}

/// One shown line of the Issues list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Line {
    /// A row (its index in the shown rows).
    Row(usize),
    /// An occurrence of the expanded row: (row, position in its members).
    Occurrence(usize, usize),
}

/// What the selection stands on, kept across a change of the rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Anchor {
    key: RowKey,
    occurrence: Option<u64>,
}

impl Scanner {
    /// The key of a passive occurrence (whether or not a tutorial chapter
    /// holds it back).
    fn passive_key(&self, row: &IssueRow) -> RowKey {
        let origin = self
            .passive_targets
            .get(&row.id)
            .map_or_else(String::new, ToString::to_string);
        RowKey::Passive {
            check: row.view.check_id.clone(),
            origin,
            key: row.view.context.clone(),
        }
    }

    /// The key of occurrence `i`.
    fn key_of(&self, i: usize) -> Option<RowKey> {
        let row = self.issues.get(i)?;
        let n = self
            .issues
            .iter()
            .take(i)
            .filter(|o| o.task == row.task && o.view.check_id == row.view.check_id)
            .count();
        self.key_with(row, n)
    }

    /// The key of `row`, `n` its ordinal among its scan's issues of its
    /// check (an active variant).
    fn key_with(&self, row: &IssueRow, n: usize) -> Option<RowKey> {
        let v = &row.view;
        if is_passive(v) {
            // Held back while a tutorial chapter runs.
            if self.tutorial_quiet {
                return None;
            }
            return Some(self.passive_key(row));
        }
        let task = self.task_of(row);
        let at = match task.and_then(|t| t.record.as_ref().map(|r| (t, r))) {
            Some((t, r)) => format!("{} {}", r.spec.target, t.point_text()),
            None => format!("scan {} {}", row.task, v.context),
        };
        Some(RowKey::Active {
            check: v.check_id.clone(),
            at,
            n,
        })
    }

    /// Every row, unfiltered, in list order. One pass over the occurrences
    /// (plan §19 V4: the variant ordinals are counted as it goes, never by
    /// a prefix scan per occurrence).
    pub(super) fn all_rows(&self) -> Vec<Row> {
        let mut rows: Vec<Row> = Vec::new();
        let mut at: HashMap<RowKey, usize> = HashMap::new();
        let mut ordinals: HashMap<(RequestId, &str), usize> = HashMap::new();
        for (i, occ) in self.issues.iter().enumerate() {
            let n = if is_passive(&occ.view) {
                0
            } else {
                let c = ordinals
                    .entry((occ.task, occ.view.check_id.as_str()))
                    .or_default();
                let n = *c;
                *c += 1;
                n
            };
            let Some(key) = self.key_with(occ, n) else {
                continue;
            };
            let v = &occ.view;
            match at.get(&key) {
                Some(&r) => {
                    let row = &mut rows[r];
                    row.members.push(i);
                    row.severity = row.severity.max(v.severity);
                    if v.confidence > row.confidence {
                        row.confidence = v.confidence;
                    }
                }
                None => {
                    at.insert(key.clone(), rows.len());
                    rows.push(Row {
                        extra: self.passive_extra.get(&key).copied().unwrap_or(0),
                        key,
                        members: vec![i],
                        passive: is_passive(v),
                        variant: false,
                        severity: v.severity,
                        confidence: v.confidence,
                    });
                }
            }
        }
        // Variants: a check that ran here more than once in one scan.
        let mut runs: HashMap<(&str, &str), usize> = HashMap::new();
        for r in &rows {
            if let RowKey::Active { check, at, .. } = &r.key {
                *runs.entry((check.as_str(), at.as_str())).or_default() += 1;
            }
        }
        let variants: Vec<bool> = rows
            .iter()
            .map(|r| match &r.key {
                RowKey::Active { check, at, .. } => {
                    runs.get(&(check.as_str(), at.as_str())).copied() > Some(1)
                }
                RowKey::Passive { .. } => false,
            })
            .collect();
        for (r, v) in rows.iter_mut().zip(variants) {
            r.variant = v;
            // Best first: highest confidence, the latest on a tie.
            let issues = &self.issues;
            r.members.sort_by(|a, b| {
                let ca = issues.get(*a).map_or(0.0, |o| o.view.confidence);
                let cb = issues.get(*b).map_or(0.0, |o| o.view.confidence);
                cb.total_cmp(&ca).then(b.cmp(a))
            });
        }
        // Severity, then confidence; a stable sort keeps first seen first.
        rows.sort_by(|a, b| {
            b.severity
                .cmp(&a.severity)
                .then(b.confidence.total_cmp(&a.confidence))
        });
        rows
    }

    /// The rows the source filter keeps.
    pub(super) fn rows(&self) -> Vec<Row> {
        let filter = self.source;
        self.all_rows()
            .into_iter()
            .filter(|r| filter.keeps(r.passive))
            .collect()
    }

    /// The shown lines over `rows`: each row, the expanded one's
    /// occurrences under it.
    pub(super) fn lines_of(&self, rows: &[Row]) -> Vec<Line> {
        let mut out = Vec::with_capacity(rows.len());
        for (r, row) in rows.iter().enumerate() {
            out.push(Line::Row(r));
            if self.expanded.as_ref() == Some(&row.key) {
                out.extend((0..row.members.len()).map(|m| Line::Occurrence(r, m)));
            }
        }
        out
    }

    /// The occurrence a line stands on: a row's best, or that occurrence.
    pub(super) fn occurrence_at(rows: &[Row], line: Line) -> Option<usize> {
        match line {
            Line::Row(r) => rows.get(r).map(Row::best),
            Line::Occurrence(r, m) => rows.get(r).and_then(|row| row.members.get(m).copied()),
        }
    }

    /// The selected line's row and occurrence (index into the occurrences).
    pub(super) fn selected_line(&self) -> Option<(Row, Line, usize)> {
        let rows = self.rows();
        let lines = self.lines_of(&rows);
        let line = *lines.get(self.sel_issue())?;
        let occ = Self::occurrence_at(&rows, line)?;
        let r = match line {
            Line::Row(r) | Line::Occurrence(r, _) => r,
        };
        Some((rows.get(r)?.clone(), line, occ))
    }

    /// How many lines the list shows.
    pub(super) fn line_count(&self) -> usize {
        let rows = self.rows();
        self.lines_of(&rows).len()
    }

    /// The best occurrence of every row (unfiltered), in list order.
    pub(super) fn issues(&self) -> Vec<&IssueRow> {
        self.all_rows()
            .iter()
            .filter_map(|r| self.issues.get(r.best()))
            .collect()
    }

    /// What the selection stands on now.
    pub(super) fn anchor(&self) -> Option<Anchor> {
        let (row, line, occ) = self.selected_line()?;
        Some(Anchor {
            key: row.key,
            occurrence: matches!(line, Line::Occurrence(..))
                .then(|| self.issues.get(occ).map(|o| o.id))
                .flatten(),
        })
    }

    /// Puts the selection back on `anchor` after the rows changed (§1: the
    /// selection follows the key, not the index); clamps otherwise.
    pub(super) fn restore_anchor(&mut self, anchor: Option<Anchor>) {
        self.held = None;
        self.sel_issue = self.anchored_line(anchor.as_ref());
    }

    /// The line `anchor` stands on now (clamped when it is gone).
    pub(super) fn anchored_line(&self, anchor: Option<&Anchor>) -> usize {
        let rows = self.rows();
        let lines = self.lines_of(&rows);
        if let Some(a) = anchor {
            let found = lines.iter().position(|l| match (*l, a.occurrence) {
                (Line::Row(r), None) => rows.get(r).is_some_and(|row| row.key == a.key),
                (Line::Occurrence(r, m), Some(id)) => rows.get(r).is_some_and(|row| {
                    row.key == a.key
                        && row
                            .members
                            .get(m)
                            .and_then(|i| self.issues.get(*i))
                            .is_some_and(|o| o.id == id)
                }),
                _ => false,
            });
            if let Some(i) = found {
                return i;
            }
        }
        self.sel_issue.min(lines.len().saturating_sub(1))
    }

    /// Lines of `rows` that stand on occurrence `occ` (a row whose best it
    /// is), for selecting it.
    pub(super) fn line_of_occurrence(&self, occ: usize) -> Option<usize> {
        let rows = self.rows();
        let lines = self.lines_of(&rows);
        lines
            .iter()
            .position(|l| matches!(l, Line::Row(_)) && Self::occurrence_at(&rows, *l) == Some(occ))
            .or_else(|| {
                lines
                    .iter()
                    .position(|l| Self::occurrence_at(&rows, *l) == Some(occ))
            })
            .or_else(|| {
                // Not a best and not expanded: its row.
                let key = self.key_of(occ)?;
                lines.iter().position(|l| match l {
                    Line::Row(r) => rows.get(*r).is_some_and(|row| row.key == key),
                    Line::Occurrence(..) => false,
                })
            })
    }

    /// A passive issue the runner booked for `target`'s traffic (§1, §4):
    /// another occurrence of its key's row, or a new row.
    #[cfg(test)]
    pub(crate) fn apply_passive_issue(&mut self, target: Target, view: ScanIssueView) {
        self.apply_passive_issues(target, view, 1);
    }

    /// [`apply_passive_issue`](Self::apply_passive_issue) for a notice
    /// that stands for `count` coalesced occurrences of one key (the
    /// latest shown, the rest counted).
    pub(crate) fn apply_passive_issues(
        &mut self,
        target: Target,
        view: ScanIssueView,
        count: usize,
    ) {
        // One anchor for a run of updates; put back on the next read.
        if self.held.is_none() {
            self.held = Some((self.anchor(), self.sel_issue));
        }
        let id = self.next_issue;
        self.next_issue += 1;
        self.passive_targets.insert(id, target);
        let row = IssueRow {
            id,
            task: PASSIVE_TASK,
            view,
        };
        let key = self.passive_key(&row);
        self.issues.push(row);
        if count > 1 {
            *self.passive_extra.entry(key.clone()).or_default() += count - 1;
        }
        // Older occurrences of a busy key are counted, not kept (also while
        // a tutorial chapter holds passive rows back).
        let kept = self.passive_kept.entry(key.clone()).or_default();
        kept.push_back(id);
        if kept.len() > PASSIVE_KEEP {
            if let Some(oldest) = kept.pop_front() {
                if let Some(at) = self.issues.iter().position(|r| r.id == oldest) {
                    self.issues.remove(at);
                }
                self.passive_targets.remove(&oldest);
                *self.passive_extra.entry(key).or_default() += 1;
            }
        }
    }

    /// `(passive rows, active rows)`, unfiltered.
    pub(super) fn source_counts(&self) -> (usize, usize) {
        let rows = self.all_rows();
        let passive = rows.iter().filter(|r| r.passive).count();
        (passive, rows.len() - passive)
    }

    /// The task an occurrence came from, when a scan raised it.
    pub(super) fn task_of(&self, occ: &IssueRow) -> Option<&ScanTask> {
        self.task_index_of(occ).and_then(|i| self.tasks.get(i))
    }

    /// Where the task of `occ` is in the list. A stored-input surfacing
    /// (SC8.c) names its task by the task-book id, so it finds a task
    /// loaded from the project too (those share the request id `0`).
    pub(super) fn task_index_of(&self, occ: &IssueRow) -> Option<usize> {
        if let Some(t) = self.traced_of(occ.id) {
            return self
                .tasks
                .iter()
                .position(|x| x.record.as_ref().is_some_and(|r| r.id == t.scan));
        }
        self.tasks
            .iter()
            .position(|t| t.id == occ.task && t.id != 0 && occ.task != PASSIVE_TASK)
    }
}
