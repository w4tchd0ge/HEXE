//! The SC5 evidence strips over the Issue detail viewer
//! (`docs/ux/scanner-params.md` §4–§5): a **pair strip** for a
//! `[[check.pair]]` issue (baseline, `a`, `b`, and a read-only line diff of
//! `b`'s response against `a`'s with calibrated noise marked), or a **step
//! strip** for a sequence issue (each step's request, its source, and the
//! marker thread from the planting step to the reading one).
//!
//! The strip is built from what the tool already holds (the issue's
//! transactions, its payload and the check the task ran) and fills in as
//! the stops' history rows load (status, size, step id from the row's
//! `origin_ref`). Everything is bounded: at most [`MAX_STOPS`] stops, a
//! diff of at most [`MAX_DIFF_LINES`] lines a side and
//! [`MAX_DIFF_BYTES`] bytes. Pure: no I/O; the tool asks the engine for the
//! rows and feeds the answers in.

use std::collections::HashMap;

use hexe_core::history::HistoryRecord;
use hexe_core::scanner::{Check, PayloadKind};

use crate::engine::{RequestId, ScanIssueView};

/// Most stops one strip shows.
pub const MAX_STOPS: usize = 8;
/// Most lines a side the pair diff compares.
pub const MAX_DIFF_LINES: usize = 1500;
/// Largest response (either side) the pair diff compares.
pub const MAX_DIFF_BYTES: usize = 512 * 1024;

/// What a strip shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StripKind {
    /// A pair: its `a` and `b` payloads (escaped).
    Pair {
        /// The `a` shape.
        a: String,
        /// The `b` shape.
        b: String,
    },
    /// A sequence's steps.
    Steps,
}

/// One stop of the strip: a transaction and what it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stop {
    /// The history row.
    pub txn: i64,
    /// `baseline`, `a`, `b`, or the step id once known (`#id` until then).
    pub label: String,
}

/// One line of the pair diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    /// `+` added in `b`, `-` only in `a`, `~` dynamic (not counted), ` `
    /// the same.
    pub mark: char,
    /// The line (lossy UTF-8; the renderer escapes it).
    pub text: String,
}

/// The pair diff: `b`'s response against `a`'s.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairDiff {
    /// The lines, and how many differ / were ignored as dynamic.
    Lines {
        /// Every line, in order.
        lines: Vec<DiffLine>,
        /// Lines that differ (counted).
        differ: usize,
        /// Lines ignored as dynamic.
        ignored: usize,
    },
    /// A response is over the bounds: the viewer keeps the response.
    TooLarge,
}

/// The strip of one issue.
#[derive(Debug, Clone)]
pub struct Strip {
    /// The [`super::IssueRow::id`] it belongs to.
    pub issue: u64,
    /// Pair or steps.
    pub kind: StripKind,
    /// The stops, in order.
    pub stops: Vec<Stop>,
    /// The stop the viewer shows.
    pub at: usize,
    /// The diff, while diff mode is on.
    pub diff: Option<PairDiff>,
    /// The marker (the issue's payload, its nonce filled).
    pub marker: String,
    /// The issue's insertion context.
    pub context: String,
    /// The check's step ids and sources, in order.
    steps: Vec<(String, &'static str)>,
    /// The loaded rows, by transaction.
    records: HashMap<i64, Box<HistoryRecord>>,
    /// The loads in flight.
    pending: Vec<(RequestId, i64)>,
}

impl Strip {
    /// The strip of `view` (issue `issue`) for `check`: a pair strip for a
    /// `[[check.pair]]` check, a step strip for a multi-step sequence;
    /// `None` otherwise (or with too few transactions to show).
    pub fn build(issue: u64, view: &ScanIssueView, check: &Check) -> Option<Self> {
        let txns = &view.txns;
        let primary = view.primary.as_ref().map(|p| p.txn);
        let (kind, stops) = if matches!(check.payload_kind(), PayloadKind::Pairs) {
            let pair = check
                .pairs()
                .iter()
                .find(|(_, b)| esc(b) == view.payload)
                .or_else(|| check.pairs().first())?;
            let (baseline, a) = (*txns.first()?, *txns.get(1)?);
            let b = primary.filter(|t| *t != baseline && *t != a).or_else(|| {
                txns.iter()
                    .rev()
                    .find(|t| **t != baseline && **t != a)
                    .copied()
            })?;
            let stop = |txn, label: &str| Stop {
                txn,
                label: label.to_owned(),
            };
            (
                StripKind::Pair {
                    a: esc(&pair.0),
                    b: esc(&pair.1),
                },
                vec![stop(baseline, "baseline"), stop(a, "a"), stop(b, "b")],
            )
        } else if check.steps().len() > 1 {
            let mut sorted = txns.clone();
            sorted.sort_unstable();
            sorted.dedup();
            sorted.truncate(MAX_STOPS);
            if sorted.len() < 2 {
                return None;
            }
            let stops = sorted
                .into_iter()
                .map(|txn| Stop {
                    txn,
                    label: format!("#{txn}"),
                })
                .collect();
            (StripKind::Steps, stops)
        } else {
            return None;
        };
        let at = match kind {
            StripKind::Pair { .. } => 2,
            StripKind::Steps => primary
                .and_then(|p| stops.iter().position(|s| s.txn == p))
                .unwrap_or(stops.len().saturating_sub(1)),
        };
        Some(Self {
            issue,
            kind,
            stops,
            at,
            diff: None,
            marker: view.payload.clone(),
            context: view.context.clone(),
            steps: check
                .steps()
                .iter()
                .map(|s| (s.id.clone(), s.source_label()))
                .collect(),
            records: HashMap::new(),
            pending: Vec::new(),
        })
    }

    /// True for a pair strip.
    pub fn is_pair(&self) -> bool {
        matches!(self.kind, StripKind::Pair { .. })
    }

    /// The transactions not loaded or asked for yet.
    pub fn wanted(&self) -> Vec<i64> {
        self.stops
            .iter()
            .map(|s| s.txn)
            .filter(|t| !self.records.contains_key(t) && !self.pending.iter().any(|(_, p)| p == t))
            .collect()
    }

    /// Notes the load of `txn` in flight as `request`.
    pub fn asked(&mut self, request: RequestId, txn: i64) {
        self.pending.push((request, txn));
    }

    /// True when `request` is one of this strip's loads.
    pub fn owns(&self, request: RequestId) -> bool {
        self.pending.iter().any(|(r, _)| *r == request)
    }

    /// A load answered: keeps the row and names its step.
    pub fn landed(&mut self, request: RequestId, record: Option<Box<HistoryRecord>>) {
        let Some(at) = self.pending.iter().position(|(r, _)| *r == request) else {
            return;
        };
        let (_, txn) = self.pending.remove(at);
        let Some(record) = record else {
            return;
        };
        if self.kind == StripKind::Steps {
            if let Some(step) = record
                .summary
                .origin_ref
                .as_deref()
                .and_then(|o| o.rsplit_once("step:"))
                .map(|(_, s)| s.to_owned())
            {
                if let Some(stop) = self.stops.iter_mut().find(|s| s.txn == txn) {
                    stop.label = step;
                }
            }
        }
        self.records.insert(txn, record);
    }

    /// Puts a row in as if its load had answered (tests).
    #[cfg(test)]
    pub fn put(&mut self, record: Box<HistoryRecord>) {
        let txn = record.summary.id.0;
        let request = RequestId::MAX - u64::try_from(txn).unwrap_or(0);
        self.pending.push((request, txn));
        self.landed(request, Some(record));
    }

    /// The loaded row of `txn`.
    pub fn record(&self, txn: i64) -> Option<&HistoryRecord> {
        self.records.get(&txn).map(Box::as_ref)
    }

    /// The shown stop.
    pub fn shown(&self) -> Option<&Stop> {
        self.stops.get(self.at)
    }

    /// `step N of M · <source> · …` for a step stop (the viewer title).
    pub fn step_title(&self, stop: &Stop) -> Option<String> {
        let (n, (_, source)) = self
            .steps
            .iter()
            .enumerate()
            .find(|(_, (id, _))| *id == stop.label)?;
        let what = match *source {
            "original" => "original · the request under test, re-sent".to_owned(),
            "insertion" => format!("insertion · {}", self.context),
            other => other.to_owned(),
        };
        Some(format!("step {} of {} · {what}", n + 1, self.steps.len()))
    }

    /// The step a stop is (`step N <id>`), once its row has loaded.
    pub fn step_word(&self, stop: &Stop) -> String {
        match self.steps.iter().position(|(id, _)| *id == stop.label) {
            Some(n) => format!("step {} {}", n + 1, stop.label),
            None => stop.label.clone(),
        }
    }

    /// The planting stop of a step strip (the insertion step's row).
    pub fn planting(&self) -> Option<&Stop> {
        let id = self
            .steps
            .iter()
            .find(|(_, s)| *s == "insertion")?
            .0
            .clone();
        self.stops.iter().find(|s| s.label == id)
    }

    /// `status · size` of a stop's response, once loaded.
    pub fn response_word(&self, txn: i64) -> Option<String> {
        let r = self.record(txn)?;
        let status = r.summary.status.map_or("—".to_owned(), |s| s.to_string());
        let size = r.response.as_ref().map_or(0, |m| m.len());
        Some(format!("{status} · {}", size_word(size)))
    }

    /// Whether the pair's `a` response looks like the baseline's, once
    /// both loaded (status and body length within a tenth).
    pub fn a_like_baseline(&self) -> Option<bool> {
        let (base, a) = (self.stops.first()?, self.stops.get(1)?);
        Some(alike(self.record(base.txn)?, self.record(a.txn)?))
    }

    /// Whether `b` differs from `a`, once both loaded.
    pub fn b_differs(&self) -> Option<bool> {
        let (a, b) = (self.stops.get(1)?, self.stops.get(2)?);
        Some(!alike(self.record(a.txn)?, self.record(b.txn)?))
    }

    /// Turns diff mode on (computing the diff from the loaded rows) or
    /// off. `false` when it cannot (not a pair, rows not loaded yet).
    pub fn toggle_diff(&mut self) -> bool {
        if self.diff.is_some() {
            self.diff = None;
            return true;
        }
        if !self.is_pair() {
            return false;
        }
        let body = |i: usize| {
            self.stops.get(i).and_then(|s| self.record(s.txn)).map(|r| {
                r.response
                    .as_ref()
                    .map(|m| m.as_bytes().to_vec())
                    .unwrap_or_default()
            })
        };
        let (Some(base), Some(a), Some(b)) = (body(0), body(1), body(2)) else {
            return false;
        };
        self.diff = Some(pair_diff(&base, &a, &b));
        true
    }
}

/// Status equal and lengths within a tenth.
fn alike(x: &HistoryRecord, y: &HistoryRecord) -> bool {
    let len = |r: &HistoryRecord| r.response.as_ref().map_or(0, |m| m.len());
    let (lx, ly) = (len(x), len(y));
    x.summary.status == y.summary.status && lx.abs_diff(ly) * 10 <= lx.max(ly).max(1)
}

/// `4.1 KB`, `812 B`.
pub fn size_word(n: usize) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
    }
}

fn esc(b: &[u8]) -> String {
    crate::ui::escape::escaped_text(&String::from_utf8_lossy(b))
}

/// The `\n`-separated lines of `bytes` (a trailing `\r` dropped).
fn lines(bytes: &[u8]) -> Vec<&[u8]> {
    bytes
        .split(|b| *b == b'\n')
        .map(|l| l.strip_suffix(b"\r").unwrap_or(l))
        .collect()
}

/// The longest common subsequence of `x` and `y` as index pairs.
fn lcs(x: &[&[u8]], y: &[&[u8]]) -> Vec<(usize, usize)> {
    let (n, m) = (x.len(), y.len());
    let w = m + 1;
    let mut t = vec![0u16; (n + 1) * w];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            let v = if x.get(i) == y.get(j) {
                t.get((i + 1) * w + j + 1)
                    .copied()
                    .unwrap_or(0)
                    .saturating_add(1)
            } else {
                let down = t.get((i + 1) * w + j).copied().unwrap_or(0);
                let right = t.get(i * w + j + 1).copied().unwrap_or(0);
                down.max(right)
            };
            if let Some(c) = t.get_mut(i * w + j) {
                *c = v;
            }
        }
    }
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < n && j < m {
        if x.get(i) == y.get(j) {
            out.push((i, j));
            i += 1;
            j += 1;
        } else if t.get((i + 1) * w + j) >= t.get(i * w + j + 1) {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// `b`'s response against `a`'s, line by line; lines that also changed
/// between the baseline and `a` (dynamic content: the two should be alike)
/// are marked `~` and not counted.
pub fn pair_diff(base: &[u8], a: &[u8], b: &[u8]) -> PairDiff {
    if [base, a, b].iter().any(|x| x.len() > MAX_DIFF_BYTES) {
        return PairDiff::TooLarge;
    }
    let (lb, la, lbb) = (lines(base), lines(a), lines(b));
    if [lb.len(), la.len(), lbb.len()]
        .iter()
        .any(|n| *n > MAX_DIFF_LINES)
    {
        return PairDiff::TooLarge;
    }
    // Lines of `a` that are not in the baseline are dynamic.
    let kept: std::collections::HashSet<usize> =
        lcs(&lb, &la).into_iter().map(|(_, j)| j).collect();
    let dynamic = |i: usize| !kept.contains(&i);
    let common = lcs(&la, &lbb);
    let mut out = Vec::new();
    let (mut differ, mut ignored) = (0, 0);
    let (mut i, mut j) = (0usize, 0usize);
    let text = |l: &[u8]| String::from_utf8_lossy(l).into_owned();
    for (ci, cj) in common
        .into_iter()
        .chain(std::iter::once((la.len(), lbb.len())))
    {
        // A run of removed `a` lines and added `b` lines before the match.
        let removed: Vec<usize> = (i..ci).collect();
        let added: Vec<usize> = (j..cj).collect();
        // A replaced run of dynamic lines (as many in as out) is noise.
        let noise = !removed.is_empty()
            && removed.len() == added.len()
            && removed.iter().all(|r| dynamic(*r));
        for r in &removed {
            let mark = if noise || dynamic(*r) { '~' } else { '-' };
            count(mark, &mut differ, &mut ignored);
            out.push(DiffLine {
                mark,
                text: text(la.get(*r).copied().unwrap_or_default()),
            });
        }
        for k in &added {
            let mark = if noise { '~' } else { '+' };
            count(mark, &mut differ, &mut ignored);
            out.push(DiffLine {
                mark,
                text: text(lbb.get(*k).copied().unwrap_or_default()),
            });
        }
        if let Some(l) = lbb.get(cj) {
            out.push(DiffLine {
                mark: ' ',
                text: text(l),
            });
        }
        i = ci + 1;
        j = cj + 1;
    }
    PairDiff::Lines {
        lines: out,
        differ,
        ignored,
    }
}

fn count(mark: char, differ: &mut usize, ignored: &mut usize) {
    if mark == '~' {
        *ignored += 1;
    } else {
        *differ += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joined(d: &PairDiff) -> String {
        match d {
            PairDiff::Lines { lines, .. } => lines
                .iter()
                .map(|l| format!("{}{}", l.mark, l.text))
                .collect::<Vec<_>>()
                .join("|"),
            PairDiff::TooLarge => "too large".into(),
        }
    }

    #[test]
    fn b_against_a_marks_added_removed_and_dynamic_lines() {
        let base = b"HTTP/1.1 200 OK\nt: 1\n\nrows\none\ntwo";
        let a = b"HTTP/1.1 200 OK\nt: 2\n\nrows\none\ntwo";
        let b = b"HTTP/1.1 200 OK\nt: 3\n\nrows";
        let d = pair_diff(base, a, b);
        assert_eq!(joined(&d), " HTTP/1.1 200 OK|~t: 2|~t: 3| | rows|-one|-two");
        match d {
            PairDiff::Lines {
                differ, ignored, ..
            } => assert_eq!((differ, ignored), (2, 2)),
            PairDiff::TooLarge => panic!(),
        }
    }

    #[test]
    fn huge_responses_are_not_diffed() {
        let big = vec![b'x'; MAX_DIFF_BYTES + 1];
        assert_eq!(pair_diff(b"", b"", &big), PairDiff::TooLarge);
        let many = "l\n".repeat(MAX_DIFF_LINES + 1);
        assert_eq!(pair_diff(b"", b"", many.as_bytes()), PairDiff::TooLarge);
    }

    #[test]
    fn sizes_read_short() {
        assert_eq!(size_word(812), "812 B");
        assert_eq!(size_word(4200), "4.1 KB");
    }
}
