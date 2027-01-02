//! Bounded facets of a filtered history (U3, lens shell Traffic list).
//!
//! A view that folds constant columns into crumbs, scales size bars and
//! marks error rows on a minimap needs facts about the **whole filtered
//! set**, not about the rows it happens to show: whether every row has the
//! same host, the largest response, where the 4xx/5xx rows sit in the sort.
//! [`HistoryStore::facets`](super::HistoryStore::facets) computes them in
//! one pass over the query's rows (in the query's sort), capped at
//! [`FACET_SCAN_CAP`] rows, off the caller's thread. Past the cap the
//! answer says so ([`HistoryFacets::complete`] false): a constant can then
//! not be proven, so nothing reads as one ([`Facet::one`] is `None`).
//!
//! [`FacetBuilder`] is the pure accumulator the store feeds; views and
//! tests can feed it [`HistorySummary`] rows directly.
//!
//! The same answer carries [`FacetCounts`]: rows per host and status class,
//! marked and commented rows, and what each hide switch leaves out, for a
//! view that shows its filters with counts. A group is counted under the
//! filter **without that group's own terms**, so its numbers say what
//! picking another entry would show (`host:a` still counts host `b`).
//!
//! A pass can be stopped by its [`FacetCancel`] (a newer filter superseded
//! it, QA-1666): the store checks the flag between row batches and from
//! SQLite's progress handler, so even a body-text scan that yields no row
//! for seconds ends within a few thousand VM steps.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::{HistoryId, HistorySummary, MimeKind, ToolSource};
use crate::net::Scheme;

/// Most rows one facet pass reads (the rest are left out and the answer is
/// marked incomplete).
pub const FACET_SCAN_CAP: u64 = 200_000;

/// Ids one batch of an in-memory facet pass covers: there the pass shares
/// the writer connection, so it takes the lock per batch and lets inserts
/// in between (QA-1665).
pub const FACET_MEMORY_BATCH: i64 = 256;

/// The cancel flag of one facet pass (cheap to clone; every clone sees the
/// same flag).
#[derive(Debug, Clone, Default)]
pub struct FacetCancel(Arc<AtomicBool>);

impl FacetCancel {
    /// A flag that is not set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Asks the pass to stop; it ends with
    /// [`HistoryError::Cancelled`](super::HistoryError::Cancelled).
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// True once [`Self::cancel`] was called on any clone.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    /// True if `other` is a clone of this flag.
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// Most hosts [`FacetCounts::hosts`] keeps (the biggest ones).
pub const FACET_HOSTS: usize = 200;

/// Most different hosts one pass counts; rows of any further host are left
/// out and [`FacetCounts::hosts_more`] says so (a crawl over generated
/// names must not grow the map without bound).
pub const FACET_HOST_NAMES: usize = 20_000;

/// Rows of one host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostCount {
    /// The host, lower-cased (hosts are compared without case). Text a
    /// target wrote.
    pub host: String,
    /// Its rows.
    pub count: u64,
}

/// Rows that carry one tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagCount {
    /// The tag (the user's text).
    pub tag: String,
    /// Its rows.
    pub count: u64,
}

/// A count that may be a lower bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RowCount {
    /// Rows counted.
    pub n: u64,
    /// The pass stopped at its cap: there may be more (`n+`).
    pub more: bool,
}

/// Rows per filter choice. See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FacetCounts {
    /// The biggest hosts, most rows first, then by name (at most
    /// [`FACET_HOSTS`]).
    pub hosts: Vec<HostCount>,
    /// How many different hosts there are, listed or not.
    pub host_total: u64,
    /// The host counts are lower bounds (the row cap, or more than
    /// [`FACET_HOST_NAMES`] names).
    pub hosts_more: bool,
    /// Rows per status class (`1xx` … `5xx`).
    pub status: [u64; 5],
    /// The status counts are lower bounds.
    pub status_more: bool,
    /// Rows with a mark (a highlight).
    pub marked: u64,
    /// Rows with a note (a comment).
    pub noted: u64,
    /// The mark and note counts are lower bounds.
    pub marks_more: bool,
    /// The tags of the matching rows, most rows first (never cut: the
    /// count starts from the tagged rows, whatever the size of the rest).
    pub tags: Vec<TagCount>,
    /// Rows the view's hide list leaves out ([`super::HistoryQuery::hide`]); `None` while it hides nothing or the
    /// number is not known.
    pub hidden_assets: Option<RowCount>,
    /// Rows the MIME exclusion leaves out (`static:yes`), as above.
    pub hidden_static: Option<RowCount>,
    /// Rows the scope filter leaves out (`scope:yes`), as above.
    pub hidden_scope: Option<RowCount>,
}

impl FacetCounts {
    /// Rows of status class `class` (1 to 5; 0 for any other).
    pub fn status_class(&self, class: u8) -> u64 {
        usize::from(class)
            .checked_sub(1)
            .and_then(|i| self.status.get(i).copied())
            .unwrap_or(0)
    }

    /// Rows of `host` (any case), if it is one of the listed hosts.
    pub fn host(&self, host: &str) -> Option<u64> {
        self.hosts
            .iter()
            .find(|h| h.host.eq_ignore_ascii_case(host))
            .map(|h| h.count)
    }
}

impl FacetCounts {
    /// Fills [`Self::tags`]: most rows first, then by name.
    pub fn set_tags(&mut self, counts: impl IntoIterator<Item = (String, u64)>) {
        self.tags = counts
            .into_iter()
            .map(|(tag, count)| TagCount { tag, count })
            .collect();
        self.tags
            .sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.tag.cmp(&b.tag)));
    }

    /// Rows that carry `tag`.
    pub fn tag(&self, tag: &str) -> Option<u64> {
        self.tags.iter().find(|t| t.tag == tag).map(|t| t.count)
    }
}

/// Counts rows for [`FacetCounts`], in any order.
#[derive(Debug, Clone, Default)]
pub(crate) struct Tally {
    rows: u64,
    hosts: HashMap<String, u64>,
    hosts_cut: bool,
    status: [u64; 5],
    marked: u64,
    noted: u64,
}

/// What a [`Tally`] reads of a row.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TallyRow<'a> {
    pub host: &'a str,
    pub status: Option<u16>,
    pub marked: bool,
    pub noted: bool,
}

impl Tally {
    pub(crate) fn push(&mut self, r: TallyRow<'_>) {
        self.rows += 1;
        // Looked up as stored, merged by case at the end: no allocation
        // for a host already seen.
        if let Some(n) = self.hosts.get_mut(r.host) {
            *n += 1;
        } else if self.hosts.len() < FACET_HOST_NAMES {
            self.hosts.insert(r.host.to_owned(), 1);
        } else {
            self.hosts_cut = true;
        }
        if let Some(slot) = r
            .status
            .and_then(|s| usize::from(s / 100).checked_sub(1))
            .and_then(|i| self.status.get_mut(i))
        {
            *slot += 1;
        }
        self.marked += u64::from(r.marked);
        self.noted += u64::from(r.noted);
    }

    pub(crate) fn rows(&self) -> u64 {
        self.rows
    }

    /// Writes the host group into `out` (`more`: the pass hit its cap).
    pub(crate) fn write_hosts(self, more: bool, out: &mut FacetCounts) {
        let mut merged: HashMap<String, u64> = HashMap::with_capacity(self.hosts.len());
        for (h, n) in self.hosts {
            *merged.entry(h.to_ascii_lowercase()).or_default() += n;
        }
        out.host_total = merged.len() as u64;
        out.hosts_more = more || self.hosts_cut;
        let mut hosts: Vec<HostCount> = merged
            .into_iter()
            .map(|(host, count)| HostCount { host, count })
            .collect();
        hosts.sort_unstable_by(|a, b| b.count.cmp(&a.count).then_with(|| a.host.cmp(&b.host)));
        hosts.truncate(FACET_HOSTS);
        out.hosts = hosts;
    }

    /// Writes the status group.
    pub(crate) fn write_status(&self, more: bool, out: &mut FacetCounts) {
        out.status = self.status;
        out.status_more = more;
    }

    /// Writes the mark and note group.
    pub(crate) fn write_marks(&self, more: bool, out: &mut FacetCounts) {
        out.marked = self.marked;
        out.noted = self.noted;
        out.marks_more = more;
    }

    /// Writes the marks alone (a pass without the mark term).
    pub(crate) fn write_marked(&self, more: bool, out: &mut FacetCounts) {
        out.marked = self.marked;
        out.marks_more |= more;
    }

    /// Writes the notes alone (a pass without the note term).
    pub(crate) fn write_noted(&self, more: bool, out: &mut FacetCounts) {
        out.noted = self.noted;
        out.marks_more |= more;
    }
}

/// Resolution of [`HistoryFacets::worst_in`]: rows are grouped into at most
/// this many buckets (one row per bucket up to this many rows).
pub const STATUS_BUCKETS: usize = 1024;

/// What one column holds across a row set.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Facet<T> {
    /// No rows.
    #[default]
    Empty,
    /// Every row has this value.
    One(T),
    /// At least two values (or a value that cannot be told apart).
    Many,
}

impl<T: PartialEq> Facet<T> {
    /// Adds one row's value.
    pub fn push(&mut self, v: T) {
        match self {
            Facet::Empty => *self = Facet::One(v),
            Facet::One(cur) if *cur == v => {}
            Facet::One(_) => *self = Facet::Many,
            Facet::Many => {}
        }
    }

    /// Adds one row whose value is not comparable (the column then never
    /// reads as constant).
    pub fn poison(&mut self) {
        *self = Facet::Many;
    }

    /// The value every row has, if there is exactly one.
    pub fn one(&self) -> Option<&T> {
        match self {
            Facet::One(v) => Some(v),
            _ => None,
        }
    }
}

impl Facet<String> {
    /// [`Facet::push`] for a borrowed string (allocates only for the first
    /// value).
    pub fn push_str(&mut self, v: &str) {
        match self {
            Facet::Empty => *self = Facet::One(v.to_owned()),
            Facet::One(cur) if cur == v => {}
            Facet::One(_) => *self = Facet::Many,
            Facet::Many => {}
        }
    }
}

/// How bad the worst status of a group of rows is (the minimap's marks).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum StatusMark {
    /// No 4xx or 5xx.
    #[default]
    Fine,
    /// A 4xx, no 5xx.
    ClientError,
    /// A 5xx.
    ServerError,
}

impl StatusMark {
    /// The mark of one status.
    pub fn of(status: Option<u16>) -> Self {
        match status {
            Some(500..=599) => Self::ServerError,
            Some(400..=499) => Self::ClientError,
            _ => Self::Fine,
        }
    }
}

/// The origin (scheme, host, port) of a row, as one facet value.
pub type Origin = (Scheme, String, u16);

/// Facts about a filtered, sorted row set. See the [module docs](self).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HistoryFacets {
    /// Rows read (at most [`FACET_SCAN_CAP`]).
    pub scanned: u64,
    /// True if every matching row was read.
    pub complete: bool,
    /// The highest row id ever assigned when the facets were read.
    pub last_id: Option<HistoryId>,
    /// Scheme, host and port.
    pub origin: Facet<Origin>,
    /// Request method.
    pub method: Facet<String>,
    /// Response status (a row without one poisons it).
    pub status: Facet<u16>,
    /// Response MIME kind (`None`: no response).
    pub mime: Facet<Option<MimeKind>>,
    /// The tool that recorded the row.
    pub source: Facet<ToolSource>,
    /// Whether the request went over TLS.
    pub tls: Facet<bool>,
    /// Response length (`None`: no response).
    pub response_len: Facet<Option<u64>>,
    /// The largest response length read (0 with none).
    pub max_response_len: u64,
    /// Rows per filter choice.
    pub counts: FacetCounts,
    /// The worst status per bucket of rows, in the query's sort.
    marks: Vec<StatusMark>,
}

impl HistoryFacets {
    /// The per-bucket marks (at most [`STATUS_BUCKETS`]).
    pub fn marks(&self) -> &[StatusMark] {
        &self.marks
    }

    /// The worst mark among rows `from..to` (positions in the query's
    /// sort). Rows past [`Self::scanned`] are unknown and count as fine.
    /// Bounded: at most [`STATUS_BUCKETS`] buckets are looked at.
    pub fn worst_in(&self, from: u64, to: u64) -> StatusMark {
        let n = self.scanned;
        let buckets = self.marks.len() as u64;
        if n == 0 || buckets == 0 || from >= n || to <= from {
            return StatusMark::Fine;
        }
        let to = to.min(n);
        // Row r is in bucket r*B/n (as `finish` put it there).
        let first = from.saturating_mul(buckets) / n;
        let last = ((to - 1).saturating_mul(buckets) / n + 1).min(buckets);
        let (Ok(first), Ok(last)) = (usize::try_from(first), usize::try_from(last)) else {
            return StatusMark::Fine;
        };
        self.marks
            .get(first..last.max(first))
            .and_then(|s| s.iter().max().copied())
            .unwrap_or_default()
    }
}

/// Accumulates [`HistoryFacets`] one row at a time (in the query's sort).
#[derive(Debug, Clone, Default)]
pub struct FacetBuilder {
    facets: HistoryFacets,
    /// One mark per row read, bucketed at [`Self::finish`].
    rows: Vec<StatusMark>,
    /// The rows counted per filter choice.
    tally: Tally,
}

/// One row's facet columns, borrowed from wherever they are read.
#[derive(Debug, Clone, Copy)]
pub struct FacetRow<'a> {
    /// Scheme.
    pub scheme: Scheme,
    /// Host as stored.
    pub host: &'a str,
    /// Port.
    pub port: u16,
    /// Method.
    pub method: &'a str,
    /// Status, if any.
    pub status: Option<u16>,
    /// MIME kind, if any.
    pub mime: Option<MimeKind>,
    /// Source tag as stored (`proxy`, `tool:ffuf`, …).
    pub source: &'a str,
    /// TLS.
    pub tls: bool,
    /// Response length, if any.
    pub response_len: Option<u64>,
    /// Whether it has a mark (a highlight).
    pub marked: bool,
    /// Whether it has a note (a comment).
    pub noted: bool,
}

impl FacetBuilder {
    /// An empty builder.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds one row.
    pub fn push(&mut self, r: FacetRow<'_>) {
        let f = &mut self.facets;
        match &f.origin {
            Facet::One((s, h, p)) if *s == r.scheme && *p == r.port && h == r.host => {}
            Facet::Many => {}
            _ => f.origin.push((r.scheme, r.host.to_owned(), r.port)),
        }
        f.method.push_str(r.method);
        match r.status {
            Some(s) => f.status.push(s),
            None => f.status.poison(),
        }
        f.mime.push(r.mime);
        match &f.source {
            Facet::One(s) if s.as_db() == r.source => {}
            Facet::Many => {}
            _ => f.source.push(ToolSource::from_db(r.source)),
        }
        f.tls.push(r.tls);
        f.response_len.push(r.response_len);
        f.max_response_len = f.max_response_len.max(r.response_len.unwrap_or(0));
        self.rows.push(StatusMark::of(r.status));
        self.tally.push(TallyRow {
            host: r.host,
            status: r.status,
            marked: r.marked,
            noted: r.noted,
        });
    }

    /// Adds one row from its summary.
    pub fn push_summary(&mut self, s: &HistorySummary) {
        let source = s.source.as_db();
        self.push(FacetRow {
            scheme: s.scheme,
            host: &s.host,
            port: s.port,
            method: &s.method,
            status: s.status,
            mime: s.mime,
            source: &source,
            tls: s.tls,
            response_len: s.response_len,
            marked: s.highlight.is_some(),
            noted: s.comment.as_deref().is_some_and(|c| !c.is_empty()),
        });
    }

    /// Rows added so far.
    pub fn len(&self) -> u64 {
        self.rows.len() as u64
    }

    /// True before the first row.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Puts the rows added so far into a new order: row `order[i]` becomes
    /// position `i` (the in-memory pass reads in id order and sorts after).
    /// An `order` that is not a permutation of the rows is ignored.
    pub fn reorder(&mut self, order: &[usize]) {
        if order.len() != self.rows.len() {
            return;
        }
        let mut seen = vec![false; order.len()];
        for &i in order {
            match seen.get_mut(i) {
                Some(s) if !*s => *s = true,
                _ => return,
            }
        }
        self.rows = order
            .iter()
            .filter_map(|&i| self.rows.get(i).copied())
            .collect();
    }

    /// The facets: `complete` when every matching row was added. An
    /// incomplete set proves no constant, so every facet becomes
    /// [`Facet::Many`] (the size maximum and the marks keep what was read).
    pub fn finish(self, complete: bool, last_id: Option<HistoryId>) -> HistoryFacets {
        let Self {
            mut facets,
            rows,
            tally,
        } = self;
        tally.write_status(!complete, &mut facets.counts);
        tally.write_marks(!complete, &mut facets.counts);
        tally.write_hosts(!complete, &mut facets.counts);
        facets.scanned = rows.len() as u64;
        facets.complete = complete;
        facets.last_id = last_id;
        if !complete {
            facets.origin.poison();
            facets.method.poison();
            facets.status.poison();
            facets.mime.poison();
            facets.source.poison();
            facets.tls.poison();
            facets.response_len.poison();
        }
        let n = rows.len();
        let buckets = n.min(STATUS_BUCKETS);
        let mut marks = vec![StatusMark::Fine; buckets];
        if buckets > 0 {
            for (i, m) in rows.into_iter().enumerate() {
                // i * buckets / n < buckets because i < n.
                let b = i.saturating_mul(buckets) / n;
                if let Some(slot) = marks.get_mut(b) {
                    *slot = (*slot).max(m);
                }
            }
        }
        facets.marks = marks;
        facets
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row<'a>(host: &'a str, method: &'a str, status: Option<u16>, len: u64) -> FacetRow<'a> {
        FacetRow {
            scheme: Scheme::Http,
            host,
            port: 9000,
            method,
            status,
            mime: Some(MimeKind::Json),
            source: "proxy",
            tls: false,
            response_len: Some(len),
            marked: false,
            noted: false,
        }
    }

    #[test]
    fn counts_merge_host_case_and_sort_by_size() {
        let mut b = FacetBuilder::new();
        for (h, s, marked) in [
            ("b.test", Some(200), false),
            ("Shop.test", Some(404), true),
            ("shop.test", Some(500), false),
            ("a.test", None, false),
        ] {
            b.push(FacetRow {
                marked,
                noted: s.is_none(),
                ..row(h, "GET", s, 1)
            });
        }
        let c = b.clone().finish(true, None).counts;
        let hosts: Vec<_> = c.hosts.iter().map(|h| (h.host.as_str(), h.count)).collect();
        assert_eq!(hosts, [("shop.test", 2), ("a.test", 1), ("b.test", 1)]);
        assert_eq!(c.host("SHOP.test"), Some(2));
        assert_eq!((c.host_total, c.hosts_more), (3, false));
        assert_eq!(c.status, [0, 1, 0, 1, 1]);
        assert_eq!(
            (c.status_class(4), c.status_class(0), c.status_class(9)),
            (1, 0, 0)
        );
        assert_eq!((c.marked, c.noted), (1, 1));
        let cut = b.finish(false, None).counts;
        assert!(cut.hosts_more && cut.status_more && cut.marks_more);
    }

    #[test]
    fn hosts_are_bounded() {
        let mut b = FacetBuilder::new();
        for i in 0..FACET_HOST_NAMES + 50 {
            b.push(row(&format!("h{i}.test"), "GET", Some(200), 1));
        }
        let c = b.finish(true, None).counts;
        assert_eq!(c.hosts.len(), FACET_HOSTS);
        assert_eq!(c.host_total, FACET_HOST_NAMES as u64);
        assert!(c.hosts_more);
        assert_eq!(c.status_class(2), (FACET_HOST_NAMES + 50) as u64);
    }

    #[test]
    fn one_value_is_a_constant_two_are_not() {
        let mut b = FacetBuilder::new();
        b.push(row("a", "GET", Some(200), 10));
        b.push(row("a", "POST", Some(200), 30));
        let f = b.finish(true, Some(HistoryId(2)));
        assert_eq!(f.origin.one(), Some(&(Scheme::Http, "a".to_owned(), 9000)));
        assert_eq!(f.method, Facet::Many);
        assert_eq!(f.status.one(), Some(&200));
        assert_eq!(f.source.one(), Some(&ToolSource::Proxy));
        assert_eq!(f.max_response_len, 30);
        assert_eq!(f.scanned, 2);
    }

    #[test]
    fn a_missing_status_poisons_and_incomplete_proves_nothing() {
        let mut b = FacetBuilder::new();
        b.push(row("a", "GET", None, 0));
        b.push(row("a", "GET", None, 0));
        let f = b.clone().finish(true, None);
        assert_eq!(f.status, Facet::Many);
        assert_eq!(f.method.one().map(String::as_str), Some("GET"));
        let f = b.finish(false, None);
        assert_eq!(f.method, Facet::Many);
        assert_eq!(f.origin, Facet::Many);
        assert!(!f.complete);
    }

    #[test]
    fn marks_find_errors_by_position() {
        let mut b = FacetBuilder::new();
        for i in 0..10u16 {
            let s = match i {
                3 => 404,
                7 => 503,
                _ => 200,
            };
            b.push(row("a", "GET", Some(s), 1));
        }
        let f = b.finish(true, None);
        assert_eq!(f.marks().len(), 10);
        assert_eq!(f.worst_in(0, 3), StatusMark::Fine);
        assert_eq!(f.worst_in(0, 4), StatusMark::ClientError);
        assert_eq!(f.worst_in(3, 8), StatusMark::ServerError);
        assert_eq!(f.worst_in(8, 10), StatusMark::Fine);
        assert_eq!(f.worst_in(8, 100), StatusMark::Fine, "past the end");
        assert_eq!(f.worst_in(20, 30), StatusMark::Fine);
        assert_eq!(f.worst_in(5, 5), StatusMark::Fine, "empty range");
    }

    #[test]
    fn many_rows_share_buckets_and_keep_the_worst() {
        let mut b = FacetBuilder::new();
        let n = STATUS_BUCKETS * 3 + 7;
        for i in 0..n {
            let s = if i == n - 1 { 500 } else { 200 };
            b.push(row("a", "GET", Some(s), 1));
        }
        let f = b.finish(true, None);
        assert_eq!(f.marks().len(), STATUS_BUCKETS);
        let n = n as u64;
        assert_eq!(f.worst_in(n - 1, n), StatusMark::ServerError);
        assert_eq!(f.worst_in(0, n / 2), StatusMark::Fine);
    }

    #[test]
    fn reorder_moves_marks_and_ignores_a_bad_order() {
        let mut b = FacetBuilder::new();
        b.push(row("a", "GET", Some(500), 1));
        b.push(row("a", "GET", Some(200), 1));
        b.push(row("a", "GET", Some(404), 1));
        b.reorder(&[1, 2, 0]);
        let f = b.clone().finish(true, None);
        assert_eq!(f.worst_in(0, 1), StatusMark::Fine);
        assert_eq!(f.worst_in(1, 2), StatusMark::ClientError);
        assert_eq!(f.worst_in(2, 3), StatusMark::ServerError);
        // Not a permutation: nothing moves.
        b.reorder(&[0, 0, 1]);
        b.reorder(&[0, 1]);
        b.reorder(&[0, 1, 7]);
        let g = b.finish(true, None);
        assert_eq!(g.marks(), f.marks());
    }

    #[test]
    fn a_cancel_flag_is_shared_by_its_clones() {
        let c = FacetCancel::new();
        let d = c.clone();
        assert!(!d.is_cancelled());
        c.cancel();
        assert!(d.is_cancelled());
        assert!(c.same(&d));
        assert!(!c.same(&FacetCancel::new()));
    }

    #[test]
    fn empty_sets_are_safe() {
        let f = FacetBuilder::new().finish(true, None);
        assert_eq!(f.origin, Facet::Empty);
        assert!(f.marks().is_empty());
        assert_eq!(f.worst_in(0, 10), StatusMark::Fine);
        assert_eq!(f.max_response_len, 0);
    }
}
