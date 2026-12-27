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
//! fields (out-of-band interaction details are not kept), with the history
//! rows each passive entry counted, plus one line per user passive check
//! naming the source digest it last swept the history with (plan §19 V2).
//! Reading never panics; a bad line is skipped and counted.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::findings::Severity;
use crate::insertion::Context;
use crate::matcher::{HitRecord, PayloadView};
use crate::net::Scheme;

use super::check::{Check, CheckInfo};
use super::outcome::{Issue, RunReport};
use super::runner::InsertionTarget;

/// Most swept-check lines a book keeps.
pub const MAX_SWEPT_CHECKS: usize = 1_024;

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
        IssueKeyBase::new(check, target).key(issue)
    }
}

/// What an [`IssueKey`] takes from the check and the request, kept apart
/// so a late out-of-band hit (SC3) can be keyed without holding either.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueKeyBase {
    scheme: Scheme,
    host: String,
    port: u16,
    method: String,
    path_template: String,
    point_name: String,
    /// The check runs every payload (`stop_on_first = false`, plan D3).
    per_payload: bool,
}

impl IssueKeyBase {
    /// The parts of `check` run against `target` an issue key needs.
    pub fn new(check: &Check, target: &InsertionTarget) -> Self {
        let (method, path) = match target.template.request_line() {
            Some(line) => (
                String::from_utf8_lossy(target.template.span_bytes(line.method)).into_owned(),
                String::from_utf8_lossy(target.template.span_bytes(line.path)).into_owned(),
            ),
            None => (String::new(), String::new()),
        };
        // A host-level flaw (`dedup = "host"`, SR2) is one issue per host
        // whichever request it was probed from.
        let (method, path_template) = if check.dedup_host() {
            (String::new(), HOST_PATH.to_owned())
        } else {
            (method, path_template(&path))
        };
        Self {
            scheme: target.target.scheme,
            // RFC 3986 §3.2.2: host names are case-insensitive.
            host: target.target.host.to_ascii_lowercase(),
            port: target.target.port,
            method,
            path_template,
            point_name: target
                .point
                .as_ref()
                .map(|p| p.name.clone())
                .unwrap_or_default(),
            per_payload: !check.run_config().stop_on_first,
        }
    }

    /// The key of `issue`.
    pub fn key(&self, issue: &Issue) -> IssueKey {
        IssueKey {
            check_id: issue.check_id.clone(),
            scheme: self.scheme,
            host: self.host.clone(),
            port: self.port,
            method: self.method.clone(),
            path_template: self.path_template.clone(),
            point: format!("{}:{}", issue.insertion.taxonomy(), self.point_name),
            // D3: each payload of a `stop_on_first = false` check is one
            // class (`reflection-context`: one syntax character each), so
            // the payload names the class.
            variant: self
                .per_payload
                .then(|| String::from_utf8_lossy(&issue.payload.raw).into_owned()),
        }
    }
}

/// The path of an active host-level key (`dedup = "host"`, SR2): the flaw
/// is the host's, not one path's.
pub const HOST_PATH: &str = "*";

/// The `point` of every passive key ([`IssueKey::passive`]): a passive
/// issue has no insertion point.
pub const PASSIVE_POINT: &str = "passive";

impl IssueKey {
    /// The key of a passive issue (SC2, plan §17.10): check × scheme / host
    /// / port, plus the path template when the flaw is per path, plus the
    /// check's own `item` (a cookie name, a parameter, a secret's hash).
    pub fn passive(
        check_id: &str,
        target: &crate::net::Target,
        path_template: Option<String>,
        item: Option<String>,
    ) -> Self {
        Self {
            check_id: check_id.to_owned(),
            scheme: target.scheme,
            host: target.host.to_ascii_lowercase(),
            port: target.port,
            method: String::new(),
            path_template: path_template.unwrap_or_default(),
            point: PASSIVE_POINT.to_owned(),
            variant: item.map(bounded_item),
        }
    }

    /// True for a key made by [`IssueKey::passive`].
    pub fn is_passive(&self) -> bool {
        self.point == PASSIVE_POINT && self.method.is_empty()
    }
}

/// The most bytes of a passive check's item a key holds.
const MAX_ITEM: usize = 256;

/// `item`, or for a long one its start, length and hash. An item is often a
/// name the target chose (a field, a cookie, an issuer): whole, a few huge
/// ones would push every other issue out of the book's file.
fn bounded_item(item: String) -> String {
    use sha2::{Digest as _, Sha256};
    if item.len() <= MAX_ITEM {
        return item;
    }
    let mut end = MAX_ITEM / 2;
    while !item.is_char_boundary(end) {
        end -= 1;
    }
    let digest = Sha256::digest(item.as_bytes());
    let hash: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("{}… {} bytes sha256:{hash}", &item[..end], item.len())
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
    /// The history rows already counted for the key (passive: a re-sweep
    /// of a counted row is not another occurrence, QA-2612). Not stored.
    rows: RowSet,
    /// When the key was first recorded in this book, counting up from 1
    /// (a reloaded book numbers its entries in file order). Not stored.
    seq: u64,
}

impl BookEntry {
    /// When the key was first recorded: higher is newer (see
    /// [`IssueBook::counts`]).
    pub fn seq(&self) -> u64 {
        self.seq
    }
}

/// The most row ranges one entry remembers; past it the closest two are
/// merged (a row in the gap then reads as counted: a count may stay low,
/// never grow twice for one row).
const MAX_ROW_RANGES: usize = 64;

/// History row ids as sorted, disjoint, inclusive ranges (bounded).
#[derive(Debug, Clone, Default)]
struct RowSet(Vec<(i64, i64)>);

impl RowSet {
    /// True when `row` is in the set.
    fn contains(&self, row: i64) -> bool {
        let i = self.0.partition_point(|r| r.1 < row);
        self.0.get(i).is_some_and(|r| r.0 <= row)
    }

    /// How many rows of `self` are also in `other` (ranges intersected).
    fn overlap(&self, other: &RowSet) -> usize {
        let mut n: u64 = 0;
        for &(a, b) in &self.0 {
            for &(c, d) in &other.0 {
                let (lo, hi) = (a.max(c), b.min(d));
                if lo <= hi {
                    let len = u64::try_from(hi.saturating_sub(lo)).unwrap_or(u64::MAX);
                    n = n.saturating_add(len.saturating_add(1));
                }
            }
        }
        usize::try_from(n).unwrap_or(usize::MAX)
    }

    /// Adds the rows `a..=b` (an inverted range is ignored).
    fn insert_range(&mut self, a: i64, b: i64) {
        if a > b {
            return;
        }
        // Drop what it overlaps or touches, then put the union back.
        let (mut lo, mut hi) = (a, b);
        self.0.retain(|r| {
            let apart = r.1.saturating_add(1) < lo || hi.saturating_add(1) < r.0;
            if !apart {
                lo = lo.min(r.0);
                hi = hi.max(r.1);
            }
            apart
        });
        let i = self.0.partition_point(|r| r.1 < lo);
        self.0.insert(i, (lo, hi));
        self.shrink();
    }

    /// Adds `row`; false when it was there already.
    fn insert(&mut self, row: i64) -> bool {
        if self.contains(row) {
            return false;
        }
        let i = self.0.partition_point(|r| r.1 < row);
        let joins_prev = i > 0
            && self
                .0
                .get(i - 1)
                .is_some_and(|r| r.1.saturating_add(1) == row);
        let joins_next = self.0.get(i).is_some_and(|r| r.0.saturating_sub(1) == row);
        match (joins_prev, joins_next) {
            (true, true) => {
                let end = self.0.get(i).map_or(row, |r| r.1);
                if let Some(p) = self.0.get_mut(i - 1) {
                    p.1 = end;
                }
                self.0.remove(i);
            }
            (true, false) => {
                if let Some(p) = self.0.get_mut(i - 1) {
                    p.1 = row;
                }
            }
            (false, true) => {
                if let Some(n) = self.0.get_mut(i) {
                    n.0 = row;
                }
            }
            (false, false) => self.0.insert(i, (row, row)),
        }
        self.shrink();
        true
    }

    /// Merges the closest ranges until at most [`MAX_ROW_RANGES`] remain.
    fn shrink(&mut self) {
        while self.0.len() > MAX_ROW_RANGES {
            // Merge the pair with the smallest gap.
            let at = self
                .0
                .windows(2)
                .enumerate()
                .min_by_key(|(_, w)| w[1].0.saturating_sub(w[0].1))
                .map(|(j, _)| j);
            if let Some(j) = at {
                let end = self.0.get(j + 1).map_or(0, |r| r.1);
                if let Some(p) = self.0.get_mut(j) {
                    p.1 = end;
                }
                self.0.remove(j + 1);
            } else {
                break;
            }
        }
    }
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
    /// In first-seen order, so `seq` rises along it.
    entries: Vec<BookEntry>,
    /// Per user passive check: the hex source digest the history was last
    /// swept with (plan §19 V2).
    swept: BTreeMap<String, String>,
    /// The last `seq` stamped (0: none yet).
    last_seq: u64,
    /// The highest `seq` read from the file: entries up to it were booked
    /// in an earlier session.
    stored_seq: u64,
    /// How many entries are passive ([`IssueKey::is_passive`]).
    passive: usize,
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
        self.record_keyed(IssueKey::of(check, target, issue), issue)
    }

    /// Records `issue` under `key` (the passive path, [`IssueKey::passive`]),
    /// like [`record`](Self::record).
    pub fn record_keyed(&mut self, key: IssueKey, issue: &Issue) -> Recorded {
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
            // Plan §19: passive traffic gives way first; the oldest passive
            // entry goes before any active scan's issue.
            self.evict_one();
        }
        self.push_new(BookEntry {
            key,
            issue: issue.clone(),
            occurrences: 1,
            rows: RowSet::default(),
            seq: 0,
        });
        Recorded::New(self.entries.len() - 1)
    }

    /// Records `issue` under `key` seen on history row `row` (the passive
    /// path): `None` when that row was already counted for the key (a
    /// re-sweep, QA-2612), else what [`record_keyed`](Self::record_keyed)
    /// did.
    pub fn record_row(&mut self, key: IssueKey, issue: &Issue, row: i64) -> Option<Recorded> {
        if let Some(e) = self.entries.iter().find(|e| e.key == key) {
            if e.rows.contains(row) {
                return None;
            }
        }
        let r = self.record_keyed(key, issue);
        let (Recorded::New(i) | Recorded::Repeat(i)) = r;
        if let Some(e) = self.entries.get_mut(i) {
            e.rows.insert(row);
        }
        Some(r)
    }

    /// The source digest (hex) passive check `id` last swept the history
    /// with, if it did.
    pub fn swept_digest(&self, id: &str) -> Option<&str> {
        self.swept.get(id).map(String::as_str)
    }

    /// Notes that check `id` swept the whole history with `digest`; false
    /// when that was already noted (nothing to write).
    pub fn set_swept(&mut self, id: &str, digest: &[u8]) -> bool {
        let hex = to_hex(digest);
        if self.swept.get(id) == Some(&hex) {
            return false;
        }
        if !self.swept.contains_key(id) && self.swept.len() >= MAX_SWEPT_CHECKS {
            return false;
        }
        self.swept.insert(id.to_owned(), hex);
        true
    }

    /// Merges `newer` (booked in memory while this book was being read,
    /// plan §19 V3) into this one: a shared key adds the occurrences of
    /// rows this entry did not count yet, unites the rows, keeps the higher
    /// confidence's issue and the higher severity; a new key is appended.
    /// Swept digests of `newer` win.
    pub fn merge(&mut self, newer: IssueBook) {
        let mut at: HashMap<IssueKey, usize> = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, e)| (e.key.clone(), i))
            .collect();
        for e in newer.entries {
            match at.get(&e.key).and_then(|&i| self.entries.get_mut(i)) {
                Some(have) => {
                    // Rows both counted are counted once.
                    let both = e.rows.overlap(&have.rows);
                    let add = e.occurrences.saturating_sub(both);
                    have.occurrences = have.occurrences.saturating_add(add);
                    for &(a, b) in &e.rows.0 {
                        have.rows.insert_range(a, b);
                    }
                    let severity = have.issue.severity.max(e.issue.severity);
                    if e.issue.confidence > have.issue.confidence {
                        have.issue = e.issue;
                    }
                    have.issue.severity = severity;
                }
                None => {
                    if self.entries.len() >= MAX_BOOK_ENTRIES {
                        self.evict_one();
                        at = self
                            .entries
                            .iter()
                            .enumerate()
                            .map(|(i, x)| (x.key.clone(), i))
                            .collect();
                    }
                    at.insert(e.key.clone(), self.entries.len());
                    // A merged-in entry is new to this book: stamped now.
                    self.push_new(e);
                }
            }
        }
        for (id, d) in newer.swept {
            if self.swept.contains_key(&id) || self.swept.len() < MAX_SWEPT_CHECKS {
                self.swept.insert(id, d);
            }
        }
    }

    /// The book as JSON Lines, one entry per line, oldest first, at most
    /// [`MAX_BOOK_FILE`] bytes (plan §15): when the whole book would be
    /// larger, the oldest entries are left out (rotated), so a written book
    /// is always one [`from_jsonl_bytes`](Self::from_jsonl_bytes) reads
    /// whole.
    pub fn to_jsonl(&self) -> String {
        let mut out = String::new();
        for (check, digest) in &self.swept {
            let line = StoredSwept {
                swept: check.clone(),
                digest: digest.clone(),
            };
            if let Ok(l) = serde_json::to_string(&line) {
                out.push_str(&l);
                out.push('\n');
            }
        }
        out.push_str(&Self::entries_to_jsonl(&self.entries));
        out
    }

    /// [`to_jsonl`](Self::to_jsonl) over `entries` (a snapshot taken under
    /// a lock, serialised outside it).
    pub fn entries_to_jsonl(entries: &[BookEntry]) -> String {
        // Room for the swept lines (at most MAX_SWEPT_CHECKS short lines).
        let cap = usize::try_from(MAX_BOOK_FILE)
            .unwrap_or(usize::MAX)
            .saturating_sub(MAX_SWEPT_CHECKS.saturating_mul(512));
        // Newest first until the cap, then written oldest first.
        let mut kept: Vec<String> = Vec::new();
        let mut size = 0usize;
        for e in entries.iter().rev() {
            let Ok(line) = serde_json::to_string(&StoredEntry::of(e)) else {
                continue;
            };
            let add = line.len().saturating_add(1);
            if size.saturating_add(add) > cap {
                break;
            }
            size += add;
            kept.push(line);
        }
        let mut out = String::with_capacity(size);
        for line in kept.iter().rev() {
            out.push_str(line);
            out.push('\n');
        }
        out
    }

    /// Keeps only the entries `keep` holds for; returns how many went.
    pub fn retain(&mut self, mut keep: impl FnMut(&BookEntry) -> bool) -> usize {
        let before = self.entries.len();
        self.entries.retain(|e| keep(e));
        self.passive = self.entries.iter().filter(|e| e.key.is_passive()).count();
        before - self.entries.len()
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
            if let Ok(sw) = serde_json::from_slice::<StoredSwept>(line) {
                let ok = sw.swept.len() <= 256
                    && sw.digest.len() <= 128
                    && sw.digest.bytes().all(|b| b.is_ascii_hexdigit());
                if ok && book.swept.len() < MAX_SWEPT_CHECKS {
                    book.swept.insert(sw.swept, sw.digest);
                } else {
                    skipped += 1;
                }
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
                for &(a, b) in &entry.rows.0 {
                    have.rows.insert_range(a, b);
                }
                continue;
            }
            if book.entries.len() >= MAX_BOOK_ENTRIES {
                skipped += 1;
                continue;
            }
            book.push_new(entry);
        }
        book.stored_seq = book.last_seq;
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

    /// Appends `e`, stamped with the next `seq`, and counts it.
    fn push_new(&mut self, mut e: BookEntry) {
        self.last_seq = self.last_seq.saturating_add(1);
        e.seq = self.last_seq;
        if e.key.is_passive() {
            self.passive += 1;
        }
        self.entries.push(e);
    }

    /// Drops one entry to make room: the oldest passive one, else the
    /// oldest (plan §19).
    fn evict_one(&mut self) {
        let at = self
            .entries
            .iter()
            .position(|e| e.key.is_passive())
            .unwrap_or(0);
        if at < self.entries.len() {
            let gone = self.entries.remove(at);
            if gone.key.is_passive() {
                self.passive = self.passive.saturating_sub(1);
            }
        }
    }

    /// How many entries of each kind there are and the newest `seq`.
    pub fn counts(&self) -> IssueCounts {
        let total = self.entries.len();
        IssueCounts {
            total,
            active: total.saturating_sub(self.passive),
            passive: self.passive,
            newest_seq: self.entries.last().map_or(0, BookEntry::seq),
            stored_seq: self.stored_seq,
        }
    }

    /// How many entries were booked after `seen` in this session (entries
    /// read from the file never count): what the user has not looked at.
    pub fn unseen(&self, seen: u64) -> usize {
        let after = seen.max(self.stored_seq);
        // Entries are in `seq` order: the unseen ones are a tail.
        let first = self.entries.partition_point(|e| e.seq <= after);
        self.entries.len() - first
    }
}

/// The size of an [`IssueBook`] ([`IssueBook::counts`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct IssueCounts {
    /// Every entry.
    pub total: usize,
    /// Entries raised by active scans.
    pub active: usize,
    /// Entries raised by passive checks.
    pub passive: usize,
    /// The newest entry's `seq` (0: the book is empty).
    pub newest_seq: u64,
    /// The highest `seq` read from the project's file (entries up to it
    /// came from an earlier session).
    pub stored_seq: u64,
}

/// One persisted swept-check line.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredSwept {
    /// The check id.
    swept: String,
    /// Its source digest, hex.
    digest: String,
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
    /// The counted history rows as inclusive `[first, last]` ranges (plan
    /// §19 V2: a reloaded book never counts a row twice).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    rows: Vec<(i64, i64)>,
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
            rows: e.rows.0.clone(),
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
            rows: {
                // The stored ranges (validated: ordered, disjoint, capped),
                // and the rows its evidence names.
                let mut rows = RowSet::default();
                for (a, b) in self.rows.into_iter().take(MAX_ROW_RANGES) {
                    rows.insert_range(a, b);
                }
                for t in &issue.hit.txns {
                    rows.insert(t.0);
                }
                rows
            },
            issue,
            occurrences: self.occurrences,
            // Stamped when the book takes it.
            seq: 0,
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

    /// QA-2612: a row set merges neighbours, never forgets a row, and
    /// stays bounded (a merged gap reads as counted).
    #[test]
    fn a_row_set_is_exact_until_its_cap_then_merges_gaps() {
        let mut s = RowSet::default();
        assert!(s.insert(5));
        assert!(!s.insert(5));
        assert!(s.insert(4) && s.insert(6));
        assert_eq!(s.0, vec![(4, 6)]);
        assert!(s.insert(8) && s.insert(7));
        assert_eq!(s.0, vec![(4, 8)]);
        for i in 0..200 {
            s.insert(100 + i * 3);
        }
        assert!(s.0.len() <= MAX_ROW_RANGES);
        for i in 0..200 {
            assert!(s.contains(100 + i * 3), "row {} forgotten", 100 + i * 3);
        }
        assert!(s.contains(4) && !s.contains(3));
    }

    fn passive_issue(sev: Severity, conf: f64) -> Issue {
        use crate::matcher::MatcherId;
        Issue {
            check_id: "version-banner".into(),
            name: "Version banner".into(),
            severity: sev,
            tags: Vec::new(),
            confidence: conf,
            insertion: Context::Plugin("passive.exchange".into()),
            payload: PayloadView::verbatim(Vec::new()),
            hit: HitRecord::empty(MatcherId::new("passive"), conf),
            origin_ref: "passive/version-banner".into(),
            info: Arc::new(CheckInfo::default()),
            oast: Vec::new(),
        }
    }

    fn host(h: &str) -> IssueKey {
        IssueKey::passive(
            "version-banner",
            &crate::net::Target::new(Scheme::Https, h, 443),
            None,
            None,
        )
    }

    /// SR8 review: a huge name from the target takes a bounded key, and two
    /// that differ only at the end stay two issues.
    #[test]
    fn a_huge_item_is_bounded_and_still_distinct() {
        let key = |item: String| {
            let target = crate::net::Target::new(Scheme::Https, "a.test", 443);
            IssueKey::passive("c", &target, None, Some(item)).variant
        };
        let (a, b) = ("ä".repeat(500_000), "ä".repeat(499_999) + "b");
        let (ka, kb) = (key(a.clone()), key(b));
        assert!(ka.as_ref().is_some_and(|k| k.len() < 256));
        assert_ne!(ka, kb);
        assert_eq!(ka, key(a));
        assert_eq!(key("lang".into()).as_deref(), Some("lang"));
    }

    /// Plan §19 V2/V3: rows and swept digests survive a write and a read,
    /// and a merge counts a row both books counted once.
    #[test]
    fn rows_and_swept_digests_round_trip_and_merge_counts_rows_once() {
        let mut a = IssueBook::new();
        for row in [1, 2, 3, 9] {
            a.record_row(host("a.test"), &passive_issue(Severity::Info, 0.9), row);
        }
        assert!(a.set_swept("qa-check", &[0xab, 0x01]));
        assert!(!a.set_swept("qa-check", &[0xab, 0x01]));
        let (mut back, bad) = IssueBook::from_jsonl_bytes(a.to_jsonl().as_bytes());
        assert_eq!(bad, 0);
        assert_eq!(back.swept_digest("qa-check"), Some("ab01"));
        assert_eq!(
            back.record_row(host("a.test"), &passive_issue(Severity::Info, 0.9), 9),
            None
        );
        let mut live = IssueBook::new();
        for row in [3, 10] {
            live.record_row(host("a.test"), &passive_issue(Severity::Low, 0.5), row);
        }
        live.record_row(host("b.test"), &passive_issue(Severity::Info, 0.9), 11);
        back.merge(live);
        let a = back
            .get(&host("a.test"))
            .map(|e| (e.occurrences, e.issue.severity));
        assert_eq!(a, Some((5, Severity::Low)));
        assert!(back.get(&host("b.test")).is_some());
        assert_eq!(back.swept_digest("qa-check"), Some("ab01"));
    }
}
