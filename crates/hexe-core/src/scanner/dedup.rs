//! Issue deduplication (H2, active half; plan SC1.a): the [`IssueBook`]
//! keeps one entry per flaw, keyed by
//! `(check_id, scheme, host, port, method, path template, point label,
//! variant)`, where the path template collapses numeric and UUID segments
//! and `variant` (the payload's class label) is set only for checks with
//! `stop_on_first = false`, so each surviving class stays its own issue
//! (plan D3). A repeat is
//! counted as another occurrence on the existing entry; the highest
//! confidence and the highest severity seen win. Host names compare
//! case-insensitively.
//!
//! The book persists as JSON Lines ([`IssueBook::to_jsonl`] /
//! [`IssueBook::from_jsonl_bytes`]): one entry per line, the issue's typed
//! fields (out-of-band interaction details are not kept). Reading never
//! panics; a bad line is skipped and counted.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::findings::Severity;
use crate::insertion::Context;
use crate::matcher::{HitRecord, PayloadView};
use crate::net::Scheme;

use super::check::{Check, CheckInfo};
use super::outcome::{Issue, RunReport};
use super::runner::InsertionTarget;

/// Most entries a book keeps; a new flaw past it drops the oldest entry.
pub const MAX_BOOK_ENTRIES: usize = 10_000;

/// Largest persisted book file read back (bytes).
pub const MAX_BOOK_FILE: u64 = 32 << 20;

/// The identity of one flaw: the issues that share it are one issue.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct IssueKey {
    /// The check that fired.
    pub check_id: String,
    /// The target's scheme.
    pub scheme: Scheme,
    /// The target's host.
    pub host: String,
    /// The target's port.
    pub port: u16,
    /// The request method of the template.
    pub method: String,
    /// The request path with numeric and UUID segments collapsed.
    pub path_template: String,
    /// The insertion point's label (taxonomy plus name).
    pub point: String,
    /// The payload's class label, for checks with `stop_on_first = false`
    /// (plan D3); `None` otherwise.
    pub variant: Option<String>,
}

impl IssueKey {
    /// The key of `issue`, raised by `check` against `target`.
    pub fn of(check: &Check, target: &InsertionTarget, issue: &Issue) -> Self {
        let (method, path) = match target.template.request_line() {
            Some(line) => (
                String::from_utf8_lossy(target.template.span_bytes(line.method)).into_owned(),
                String::from_utf8_lossy(target.template.span_bytes(line.path)).into_owned(),
            ),
            None => (String::new(), String::new()),
        };
        let name = target.point.as_ref().map(|p| p.name.as_str()).unwrap_or("");
        Self {
            check_id: issue.check_id.clone(),
            scheme: target.target.scheme,
            // RFC 3986 §3.2.2: host names are case-insensitive.
            host: target.target.host.to_ascii_lowercase(),
            port: target.target.port,
            method,
            path_template: path_template(&path),
            point: format!("{}:{name}", issue.insertion.taxonomy()),
            // D3: each payload of a `stop_on_first = false` check is one
            // class (`reflection-context`: one syntax character each), so
            // the payload names the class.
            variant: (!check.run_config().stop_on_first)
                .then(|| String::from_utf8_lossy(&issue.payload.raw).into_owned()),
        }
    }
}

/// The path with numeric and UUID segments collapsed (`/users/1` and
/// `/users/2` share one template).
pub fn path_template(path: &str) -> String {
    path.split('/')
        .map(|seg| {
            if !seg.is_empty() && seg.bytes().all(|b| b.is_ascii_digit()) {
                "{n}"
            } else if is_uuid(seg) {
                "{uuid}"
            } else {
                seg
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// True for the canonical 8-4-4-4-12 hex UUID spelling.
fn is_uuid(seg: &str) -> bool {
    let b = seg.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// One deduplicated issue: the best issue seen for its key and how often it
/// was seen.
#[derive(Debug, Clone)]
pub struct BookEntry {
    /// The flaw's identity.
    pub key: IssueKey,
    /// The issue with the highest confidence seen for the key.
    pub issue: Issue,
    /// How many times the flaw was reported (the first report included).
    pub occurrences: usize,
}

/// What [`IssueBook::record`] did with an issue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recorded {
    /// A new entry at this index.
    New(usize),
    /// Another occurrence of the entry at this index.
    Repeat(usize),
}

/// The deduplicated issues of a scan (one entry per [`IssueKey`]).
#[derive(Debug, Clone, Default)]
pub struct IssueBook {
    entries: Vec<BookEntry>,
}

impl IssueBook {
    /// An empty book.
    pub fn new() -> Self {
        Self::default()
    }

    /// Records `issue`, raised by `check` against `target`: a new entry, or
    /// another occurrence of the entry with the same [`IssueKey`] (which then
    /// keeps whichever issue has the higher confidence, and the higher
    /// severity of the two).
    pub fn record(&mut self, check: &Check, target: &InsertionTarget, issue: &Issue) -> Recorded {
        let key = IssueKey::of(check, target, issue);
        if let Some(i) = self.entries.iter().position(|e| e.key == key) {
            if let Some(entry) = self.entries.get_mut(i) {
                entry.occurrences = entry.occurrences.saturating_add(1);
                let severity = entry.issue.severity.max(issue.severity);
                if issue.confidence > entry.issue.confidence {
                    entry.issue = issue.clone();
                }
                entry.issue.severity = severity;
            }
            return Recorded::Repeat(i);
        }
        if self.entries.len() >= MAX_BOOK_ENTRIES {
            self.entries.remove(0);
        }
        self.entries.push(BookEntry {
            key,
            issue: issue.clone(),
            occurrences: 1,
        });
        Recorded::New(self.entries.len() - 1)
    }

    /// The book as JSON Lines, one entry per line, oldest first.
    pub fn to_jsonl(&self) -> String {
        let mut out = String::new();
        for e in &self.entries {
            if let Ok(line) = serde_json::to_string(&StoredEntry::of(e)) {
                out.push_str(&line);
                out.push('\n');
            }
        }
        out
    }

    /// Reads a book written by [`to_jsonl`](Self::to_jsonl): entries past
    /// [`MAX_BOOK_ENTRIES`] and lines that do not parse are skipped (the
    /// count is returned). A later line with an already-read key is merged
    /// like a repeat. Never panics.
    pub fn from_jsonl_bytes(bytes: &[u8]) -> (Self, usize) {
        let mut book = Self::new();
        let mut skipped = 0usize;
        for line in bytes.split(|b| *b == b'\n') {
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            let Some(entry) = serde_json::from_slice::<StoredEntry>(line)
                .ok()
                .and_then(StoredEntry::into_entry)
            else {
                skipped += 1;
                continue;
            };
            if let Some(have) = book.entries.iter_mut().find(|e| e.key == entry.key) {
                have.occurrences = have.occurrences.saturating_add(entry.occurrences);
                continue;
            }
            if book.entries.len() >= MAX_BOOK_ENTRIES {
                skipped += 1;
                continue;
            }
            book.entries.push(entry);
        }
        (book, skipped)
    }

    /// Records every issue of `report` (a run of `check`); returns how many
    /// were recorded.
    pub fn record_report(
        &mut self,
        check: &Check,
        target: &InsertionTarget,
        report: &RunReport,
    ) -> usize {
        let mut n = 0;
        for issue in report.issues() {
            self.record(check, target, issue);
            n += 1;
        }
        n
    }

    /// The number of distinct issues.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when nothing was recorded.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The entries, in first-seen order.
    pub fn entries(&self) -> &[BookEntry] {
        &self.entries
    }

    /// The entry for `key`, if any.
    pub fn get(&self, key: &IssueKey) -> Option<&BookEntry> {
        self.entries.iter().find(|e| &e.key == key)
    }
}

/// One persisted [`BookEntry`].
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredEntry {
    check_id: String,
    scheme: String,
    host: String,
    port: u16,
    method: String,
    path_template: String,
    point: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    variant: Option<String>,
    occurrences: usize,
    name: String,
    severity: Severity,
    #[serde(default)]
    tags: Vec<String>,
    confidence: f64,
    insertion: Context,
    /// Hex: payloads are bytes.
    payload_raw: String,
    payload_transformed: String,
    hit: HitRecord,
    origin_ref: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    remediation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    verify: Option<String>,
    #[serde(default)]
    references: Vec<String>,
}

impl StoredEntry {
    fn of(e: &BookEntry) -> Self {
        let i = &e.issue;
        Self {
            check_id: e.key.check_id.clone(),
            scheme: e.key.scheme.as_str().to_owned(),
            host: e.key.host.clone(),
            port: e.key.port,
            method: e.key.method.clone(),
            path_template: e.key.path_template.clone(),
            point: e.key.point.clone(),
            variant: e.key.variant.clone(),
            occurrences: e.occurrences,
            name: i.name.clone(),
            severity: i.severity,
            tags: i.tags.clone(),
            confidence: i.confidence,
            insertion: i.insertion.clone(),
            payload_raw: to_hex(&i.payload.raw),
            payload_transformed: to_hex(&i.payload.transformed),
            hit: i.hit.clone(),
            origin_ref: i.origin_ref.clone(),
            description: i.info.description.clone(),
            remediation: i.info.remediation.clone(),
            verify: i.info.verify.clone(),
            references: i.info.references.clone(),
        }
    }

    fn into_entry(self) -> Option<BookEntry> {
        let scheme = Scheme::from_bytes(self.scheme.as_bytes())?;
        if !self.confidence.is_finite() || self.occurrences == 0 {
            return None;
        }
        let issue = Issue {
            check_id: self.check_id.clone(),
            name: self.name,
            severity: self.severity,
            tags: self.tags,
            confidence: self.confidence.clamp(0.0, 1.0),
            insertion: self.insertion,
            payload: PayloadView::transformed(
                from_hex(&self.payload_raw)?,
                from_hex(&self.payload_transformed)?,
            ),
            hit: self.hit,
            origin_ref: self.origin_ref,
            info: Arc::new(CheckInfo {
                description: self.description,
                remediation: self.remediation,
                verify: self.verify,
                references: self.references,
            }),
            oast: Vec::new(),
        };
        Some(BookEntry {
            key: IssueKey {
                check_id: self.check_id,
                scheme,
                host: self.host,
                port: self.port,
                method: self.method,
                path_template: self.path_template,
                point: self.point,
                variant: self.variant,
            },
            issue,
            occurrences: self.occurrences,
        })
    }
}

fn to_hex(b: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(b.len() * 2);
    for &x in b {
        s.push(char::from(HEX[usize::from(x >> 4)]));
        s.push(char::from(HEX[usize::from(x & 0xf)]));
    }
    s
}

fn from_hex(s: &str) -> Option<Vec<u8>> {
    let (pairs, rest) = s.as_bytes().as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    let nib = |c: u8| {
        char::from(c)
            .to_digit(16)
            .and_then(|d| u8::try_from(d).ok())
    };
    pairs
        .iter()
        .map(|[hi, lo]| Some(nib(*hi)? << 4 | nib(*lo)?))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trips_and_refuses_garbage() {
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(from_hex(&to_hex(&all)).as_deref(), Some(&all[..]));
        assert_eq!(from_hex("abc"), None);
        assert_eq!(from_hex("zz"), None);
        assert_eq!(from_hex(""), Some(Vec::new()));
    }

    #[test]
    fn a_hostile_book_file_is_skipped_line_by_line() {
        let (book, skipped) =
            IssueBook::from_jsonl_bytes(b"not json\n{\"check_id\":1}\n\n\xff\xfe\n");
        assert!(book.is_empty());
        assert_eq!(skipped, 3);
    }

    #[test]
    fn path_template_collapses_numbers_and_uuids() {
        assert_eq!(path_template("/users/12/orders/3"), "/users/{n}/orders/{n}");
        assert_eq!(
            path_template("/f/0b6f3c52-8f39-4c39-9d5e-3f2c1a7b9e10/meta"),
            "/f/{uuid}/meta"
        );
        assert_eq!(path_template("/users/me/1x"), "/users/me/1x");
        assert_eq!(path_template(""), "");
        assert_eq!(path_template("/a//b/"), "/a//b/");
    }
}
