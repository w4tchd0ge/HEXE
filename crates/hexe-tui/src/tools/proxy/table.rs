//! The Proxy history table's data model: a virtualised window over the
//! history store, selection, follow mode and sorting.
//!
//! # Virtualisation
//!
//! Only a bounded window of rows ([`CACHE_ROWS`]) around the viewport is
//! held. Row positions are indices into the filtered, sorted history
//! (`0..matched`). When the viewport leaves the window the table asks the
//! store for more:
//!
//! - just past either end: a **keyset** page continuing from the window's
//!   last (or, with the sort reversed, first) row, so sequential scrolling
//!   never pays for an `OFFSET` scan;
//! - anywhere else (Home/End, a far jump, a refresh): one page by offset,
//!   counted from whichever end of the history is nearer (the far half is
//!   fetched with the sort reversed), so End costs the same as Home.
//!
//! The match count comes first (`count`, a
//! [`HistoryTally`](hexe_core::history::HistoryTally)); pages are fetched
//! only once it is known. One page request and one count request are in
//! flight at a time; answers carry a generation number, so answers to a
//! query whose filter or sort changed meanwhile are dropped.
//!
//! # Answers that overtake notices
//!
//! The store announces new rows through a fan-out that can lag behind its
//! readers, so a count or page may already include rows whose
//! `HistoryAdded` notice is still on its way. Every count also reports the
//! highest id it covers (the *watermark*): notices at or below it are
//! ignored. Every page carries its own tally, read in the page's snapshot,
//! so a page is placed by construction: a page counted from the end starts
//! at `matched - skipped - rows` of *its* count, and the selected row is
//! where its count says, however many rows arrived since the last count.
//! A page at least as new as the last count replaces it as the current
//! count; an older one (a count overtook it) is shown but fetched again.
//! Only deletes (which leave the watermark alone) spoil a page in flight
//! outright: it waits for the recount they start.
//!
//! # Selection
//!
//! The selection is a row, not a position: the table keeps the selected
//! row's summary (the *anchor*) and every count asks the store where that
//! row is now ([`HistoryTally::position`](hexe_core::history::HistoryTally)),
//! so the window is fetched around it however far new rows pushed it. When
//! the filter hides the selected row there is no selection (the message
//! panes clear); when a later filter shows it again it is selected again.
//!
//! # Live rows and follow
//!
//! A table opens sorted by `#` ascending (Target's contents) or,
//! built with [`HistoryTable::newest_first`], `#` descending (the Proxy
//! history and the Logger, playtest B3); that order is its [`HistoryTable::default_sort`].
//!
//! Unfiltered and sorted by `#`, a new row's position is known (the newest
//! end), so `HistoryAdded` is applied in place. Otherwise the table schedules
//! a debounced refresh (count + window, at most one per [`LIVE_REFRESH`]);
//! it is done once a count or page covers the newest notice. New rows never
//! start a query directly. "Follow" pins the **viewport** to
//! the newest end of a `#` sort; new rows never move the selection. Once the
//! next row would push the selected row out of view, follow stops and new
//! rows raise the "N new" badge instead.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hexe_core::history::{
    HistoryBase, HistoryCursor, HistoryFacets, HistoryId, HistoryOutcome, HistoryQuery,
    HistorySummary, HistoryTally, SortColumn, SortDir,
};
use hexe_core::net::Scheme;

use super::actions::{FilterToggle, HistoryColumn};
use super::api::HistoryApi;
use super::filter::HistoryFilter;
use crate::engine::RequestId;

/// Rows per page request.
pub const PAGE: u32 = 200;
/// Most rows held in memory.
pub const CACHE_ROWS: usize = 600;
/// How often a `since:` filter's window is moved on (E2; coarse: the
/// count and the window are read again each time).
const SINCE_SLIDE: Duration = Duration::from_secs(10);

/// Typing in the filter bar waits this long before querying.
pub const FILTER_DEBOUNCE: Duration = Duration::from_millis(150);
/// Live rows that cannot be placed locally refresh after this long
/// (coalescing bursts).
pub const LIVE_REFRESH: Duration = Duration::from_millis(250);
/// Live rows read the facets again after this long (U3; coalescing bursts:
/// a facet pass reads the whole filtered set, so it runs at most this often).
pub const FACET_REFRESH: Duration = Duration::from_secs(1);
/// The longest wait [`HistoryTable::facet_interval`] stretches to.
pub const FACET_REFRESH_MAX: Duration = Duration::from_secs(15);

/// The store sort column for a table column (`None`: not sortable).
pub fn sort_column(c: HistoryColumn) -> Option<SortColumn> {
    Some(match c {
        HistoryColumn::Id => SortColumn::Id,
        HistoryColumn::Host => SortColumn::Host,
        HistoryColumn::Method => SortColumn::Method,
        HistoryColumn::Url => SortColumn::Url,
        HistoryColumn::Status => SortColumn::Status,
        HistoryColumn::Length => SortColumn::ResponseLen,
        HistoryColumn::Mime => SortColumn::Mime,
        HistoryColumn::Title => SortColumn::Title,
        HistoryColumn::Time => SortColumn::Started,
        HistoryColumn::Duration => SortColumn::Duration,
        HistoryColumn::Tool => SortColumn::Source,
        HistoryColumn::Tls | HistoryColumn::Comment => return None,
    })
}

/// What an in-flight page request will do with its rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fetch {
    /// Replace the window with rows `start..start+n` (by the last count);
    /// `reversed` when they were fetched with the sort reversed, `skip`
    /// rows from the end (the page's own count places them then).
    Replace {
        start: u64,
        skip: u64,
        reversed: bool,
    },
    /// Continue after the window's last row.
    Append,
    /// Continue before the window's first row (sort reversed).
    Prepend,
}

impl Fetch {
    /// True if the page was read with the sort reversed.
    fn reversed(self) -> bool {
        matches!(self, Fetch::Prepend | Fetch::Replace { reversed: true, .. })
    }
}

/// A page in flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PageReq {
    id: RequestId,
    gen: u64,
    fetch: Fetch,
    /// The anchor whose position its tally reports.
    at: Option<HistoryId>,
}

/// A count in flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CountReq {
    id: RequestId,
    gen: u64,
    /// The anchor whose position it asks for.
    at: Option<HistoryId>,
}

/// The table model. See the [module docs](self).
#[derive(Debug)]
pub struct HistoryTable {
    /// Filter (text and quick toggles).
    pub filter: HistoryFilter,
    /// When a `since:` filter's window moves on next ([`SINCE_SLIDE`]).
    slide_due: Option<Instant>,
    /// Sorted column and direction.
    sort: (HistoryColumn, SortDir),
    /// The direction of `#` this table opens with and comes back to
    /// ([`Self::default_sort`]): ascending, or descending for a
    /// newest-first table ([`Self::newest_first`]).
    home: SortDir,
    /// Bumped whenever the filter or sort changes.
    gen: u64,
    /// Rows in the whole history (engine notices and tallies).
    total: Option<u64>,
    /// Rows matching the filter.
    matched: Option<u64>,
    /// The highest row id `matched` covers (see the module docs).
    watermark: Option<HistoryId>,
    /// Index of `rows[0]`.
    win_start: u64,
    /// The cached window.
    rows: VecDeque<HistorySummary>,
    /// First visible row.
    offset: u64,
    /// Visible rows (layout feedback from the last frame).
    view_rows: u16,
    /// Index of the selected row while it is shown.
    selected: Option<u64>,
    /// The selected row (also while the filter hides it), once loaded.
    anchor: Option<HistorySummary>,
    /// Pin the viewport to the newest row.
    follow: bool,
    /// New rows not shown because the user is elsewhere.
    unseen: u64,
    /// Select the newest row once counted (after the badge restored `#`).
    want_newest: bool,
    page: Option<PageReq>,
    /// Rows were deleted (or notices lost) while the page in flight was
    /// being read: its rows are shown but the window stays stale and its
    /// tally is not trusted (deletes leave the watermark alone, so it
    /// could be older than the count).
    page_spoilt: bool,
    count: Option<CountReq>,
    /// The last count failed (no recounts are started from pages then).
    count_failed: bool,
    /// Re-count once the in-flight count answers.
    recount: bool,
    /// The window must be fetched again (same filter and sort).
    stale: bool,
    /// Live rows arrived that could not be placed locally.
    live_pending: bool,
    /// The highest id among them: a count or page covering it ends the
    /// pending refresh.
    pending_top: Option<HistoryId>,
    /// The filter text changed and waits for the debounce.
    text_dirty: bool,
    /// When [`HistoryTable::on_tick`] wants to run.
    due: Option<Instant>,
    /// Last query error.
    error: Option<String>,
    /// The site map node the rows are under (Target › Contents).
    node: Option<NodeFilter>,
    /// The rows the table is over (G3): Proxy history's own rows, or the
    /// Logger's every tool minus what it paused or cleared. Its total is
    /// counted by the store, never taken from notices (those count the
    /// whole history).
    base: HistoryBase,
    /// Rows in the whole store (engine notices), whatever the base.
    store_total: Option<u64>,
    /// U3: the lens Traffic list is drawn and wants facets (layout
    /// feedback, so only that list ever asks for them).
    facets_wanted: bool,
    /// The last facets answer for this filter and sort; kept while a newer
    /// one is read, so the picture never flashes.
    facets: Option<Arc<HistoryFacets>>,
    /// The filter those facets were read for (its sort does not matter).
    facets_of: Option<HistoryQuery>,
    /// The facets' counts are this filter's ([`Self::counts_exact`]).
    counts_exact: bool,
    /// The facet request in flight, with the generation it was asked for
    /// and when.
    facet_req: Option<(RequestId, u64, Instant)>,
    /// How long the last facet pass took (scales the live refresh).
    facet_cost: Duration,
    /// The facets must be read again (filter, sort or rows changed).
    facet_dirty: bool,
    /// When a debounced facet refresh is due (live rows).
    facet_due: Option<Instant>,
    /// This table's name for its facet passes (unique per table): a new
    /// request under it cancels the engine's running one (QA-1666).
    facet_slot: u64,
    /// `go to id…` (U6): the row asked for, anchored while the store says
    /// where it is, with the selection to restore if the filter hides it.
    seek: Option<SeekState>,
    /// A `go to id…` the filter hides (its id, and whether the hide list
    /// is what hides it), for the tool to say so.
    seek_missed: Option<(HistoryId, bool)>,
    /// Selection moves so far ([`HistoryTable::select`]): a `go to id…`
    /// still loading when the user moves is dropped (QA-1804).
    moves: u64,
    /// UX-01-07: [`Self::moves`] right after the last automatic pick of
    /// the newest row; while it still matches nobody has moved since.
    auto_at: Option<u64>,
    /// Tags picked in the left panel so far (their rows glow once found).
    pub(crate) tag_picks: u32,
}

/// A `go to id…` waiting for the store's answer (U6).
#[derive(Debug, Clone)]
struct SeekState {
    id: HistoryId,
    anchor: Option<HistorySummary>,
    selected: Option<u64>,
    follow: bool,
    /// The view's hide list, being on, hides the row (QA-2900).
    by_list: bool,
}

/// The next [`HistoryTable::facet_slot`].
static FACET_SLOTS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// The rows of one site map node (Target › Contents, G1): an origin and,
/// below it, a request path (see `hexe_core::sitemap`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeFilter {
    /// Scheme of the origin.
    pub scheme: Scheme,
    /// Host of the origin (compared case-insensitively).
    pub host: String,
    /// Port of the origin.
    pub port: u16,
    /// The node's path; `None` for the origin itself.
    pub path: Option<String>,
}

impl NodeFilter {
    /// Writes the node into `q`.
    pub fn apply(&self, q: &mut HistoryQuery) {
        q.scheme = Some(self.scheme);
        q.host = Some(self.host.clone());
        q.port = Some(self.port);
        q.path_prefix = self.path.clone();
    }

    /// True if `s` is at or below the node (as the store decides).
    pub fn matches(&self, s: &HistorySummary) -> bool {
        let under = |p: &str| match s.url.strip_prefix(p) {
            Some(rest) => rest.is_empty() || rest.starts_with(['/', '?', '#']),
            None => false,
        };
        s.scheme == self.scheme
            && s.port == self.port
            && s.host.eq_ignore_ascii_case(&self.host)
            && self.path.as_deref().is_none_or(under)
    }
}

impl Default for HistoryTable {
    fn default() -> Self {
        Self {
            filter: HistoryFilter::default(),
            slide_due: None,
            sort: (HistoryColumn::Id, SortDir::Asc),
            home: SortDir::Asc,
            gen: 0,
            total: None,
            matched: None,
            watermark: None,
            win_start: 0,
            rows: VecDeque::new(),
            offset: 0,
            view_rows: 20,
            selected: None,
            anchor: None,
            follow: true,
            unseen: 0,
            want_newest: false,
            page: None,
            page_spoilt: false,
            count: None,
            count_failed: false,
            recount: false,
            stale: false,
            live_pending: false,
            pending_top: None,
            text_dirty: false,
            due: None,
            error: None,
            node: None,
            base: HistoryBase::default(),
            store_total: None,
            facets_wanted: false,
            facets: None,
            facets_of: None,
            counts_exact: false,
            facet_req: None,
            facet_cost: Duration::ZERO,
            facet_dirty: false,
            facet_due: None,
            facet_slot: FACET_SLOTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            seek: None,
            seek_missed: None,
            moves: 0,
            auto_at: None,
            tag_picks: 0,
        }
    }
}

impl HistoryTable {
    // ---- read access (rendering) -----------------------------------------

    /// Sorted column and direction.
    pub fn sort(&self) -> (HistoryColumn, SortDir) {
        self.sort
    }

    /// The order the table opens with: `#` ascending, or `#` descending for
    /// a newest-first table. Headers draw no arrow for it, and "select
    /// newest" comes back to it from a sort with no newest end.
    pub fn default_sort(&self) -> (HistoryColumn, SortDir) {
        (HistoryColumn::Id, self.home)
    }

    /// Rows in the table's base (the whole history without one), once
    /// known.
    pub fn total(&self) -> Option<u64> {
        self.total
    }

    /// True if the base is counted empty while the whole store has rows
    /// (Proxy history: other tools recorded, the proxy did not).
    pub fn only_outside_base(&self) -> bool {
        self.total == Some(0) && self.store_total.is_some_and(|n| n > 0)
    }

    /// True if there is certainly nothing to show yet: the base's count
    /// is zero, or it is not counted and the whole store is empty (or
    /// unknown). While a base waits for its count over a non-empty store
    /// this is false, so views say "loading" rather than "no traffic".
    pub fn surely_empty(&self) -> bool {
        match self.total {
            Some(n) => n == 0,
            None => self.store_total.is_none_or(|n| n == 0),
        }
    }

    /// Rows matching the filter, once counted.
    pub fn matched(&self) -> Option<u64> {
        self.matched
    }

    /// First visible row.
    pub fn offset(&self) -> u64 {
        self.offset
    }

    /// Selected row index.
    pub fn selected(&self) -> Option<u64> {
        self.selected
    }

    /// Selected row id (once its row is loaded; none while hidden).
    pub fn selected_id(&self) -> Option<HistoryId> {
        self.selected.and(self.anchor.as_ref().map(|a| a.id))
    }

    /// The selected row, if loaded (the window's copy when it holds it,
    /// so local annotations show).
    pub fn selected_row(&self) -> Option<&HistorySummary> {
        let s = self.selected?;
        let a = self.anchor.as_ref()?;
        match self.row(s) {
            Some(r) if r.id == a.id => Some(r),
            _ => Some(a),
        }
    }

    /// CQ-5: true if `shown`, the exchange read for the selected row, was
    /// read before its end came (the load overtook it): read it again.
    pub fn ended_since(&self, shown: &HistorySummary) -> bool {
        let pending = |s: &HistorySummary| s.outcome == HistoryOutcome::Pending;
        let row = self.selected_row().filter(|r| r.id == shown.id);
        pending(shown) && row.is_some_and(|r| !pending(r))
    }

    /// Whether the view follows new rows.
    #[allow(dead_code)] // state tests
    pub fn follow(&self) -> bool {
        self.follow
    }

    /// New rows waiting below (or above) the view.
    pub fn unseen(&self) -> u64 {
        self.unseen
    }

    /// True while a count or page request is outstanding.
    #[allow(dead_code)] // state tests
    pub fn loading(&self) -> bool {
        self.page.is_some() || self.count.is_some()
    }

    /// The last query error, if any.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Row `i`, if it is in the cached window.
    pub fn row(&self, i: u64) -> Option<&HistorySummary> {
        let k = i.checked_sub(self.win_start)?;
        self.rows.get(usize::try_from(k).ok()?)
    }

    /// The rows held in memory, in order (Q1 Mark rows: `a` marks them).
    pub fn cached_rows(&self) -> impl Iterator<Item = &HistorySummary> {
        self.rows.iter()
    }

    /// Rows held in memory.
    #[allow(dead_code)] // state tests
    pub fn cached(&self) -> usize {
        self.rows.len()
    }

    /// When [`HistoryTable::on_tick`] wants to run.
    pub fn deadline(&self) -> Option<Instant> {
        [self.due, self.facet_due, self.slide_due]
            .into_iter()
            .flatten()
            .min()
    }

    /// The highest row id the last count covers (every row id at or below
    /// it is counted); stable while scrolling.
    pub fn last_id(&self) -> Option<HistoryId> {
        self.watermark
    }

    // ---- facets (U3) ------------------------------------------------------

    /// The facets of the filtered set, once read (possibly of the previous
    /// filter while a new answer is on its way: see the field docs).
    pub fn facets(&self) -> Option<&HistoryFacets> {
        self.facets.as_deref()
    }

    /// True while the counts per choice may be shown as numbers: they were
    /// read for the filter that is on now, and it has no `last:` (its
    /// window moves with every other choice, so no number holds).
    pub fn counts_exact(&self) -> bool {
        self.counts_exact
    }

    /// Settles [`Self::counts_exact`] after the filter or the facets
    /// changed.
    fn settle_counts(&mut self) {
        let q = self.filter_only();
        self.counts_exact = q.last.is_none() && self.facets_of.as_ref() == Some(&q);
    }

    /// This table's query without its sort.
    fn filter_only(&self) -> HistoryQuery {
        HistoryQuery {
            sort: HistoryQuery::default().sort,
            ..self.base_query()
        }
    }

    /// True once the list has been drawn (facets are wanted from then on).
    #[allow(dead_code)] // state tests
    pub fn facets_wanted(&self) -> bool {
        self.facets_wanted
    }

    /// Layout feedback: the list was drawn. Turning it on asks for facets
    /// on the next tick (no engine here).
    pub fn set_facets_wanted(&mut self, on: bool) {
        if on == self.facets_wanted {
            return;
        }
        self.facets_wanted = on;
        if on {
            self.facet_dirty = true;
            self.facet_due.get_or_insert_with(Instant::now);
        } else {
            self.facet_due = None;
        }
    }

    /// Replaces the facets (tests and fakes that have no engine).
    #[cfg(test)]
    pub fn set_facets_for_test(&mut self, f: HistoryFacets) {
        self.facets = Some(Arc::new(f));
        self.facets_of = Some(self.filter_only());
        self.settle_counts();
    }

    /// Asks for facets now. A pass in flight for the same filter and sort
    /// is waited for (live rows coalesce into the next one); one for an
    /// older filter or sort is superseded: the new request goes out at once
    /// and the engine cancels the old pass (QA-1666).
    fn request_facets(&mut self, api: Option<&dyn HistoryApi>) {
        if !self.facets_wanted {
            return;
        }
        let Some(api) = api else {
            self.facet_dirty = true;
            return;
        };
        if self.facet_req.is_some_and(|(_, gen, _)| gen == self.gen) {
            self.facet_dirty = true;
            return;
        }
        self.facet_dirty = false;
        self.facet_due = None;
        self.facet_req = None;
        if let Some(id) = api.facets(self.facet_slot, self.base_query()) {
            self.facet_req = Some((id, self.gen, Instant::now()));
        }
    }

    /// A live row known to be in the filtered set: its values join the
    /// cached facets at once (a column it makes non-constant unfolds this
    /// frame), the size maximum grows. Positions (the minimap marks) wait
    /// for the next pass. Never folds anything new.
    fn absorb_facets(&mut self, s: &HistorySummary) {
        let Some(f) = self.facets.as_mut() else {
            return;
        };
        if !f.complete {
            // Nothing folds past the cap anyway.
            return;
        }
        let f = Arc::make_mut(f);
        if !matches!(&f.origin, hexe_core::history::Facet::One((sc, h, p))
            if *sc == s.scheme && *p == s.port && *h == s.host)
        {
            f.origin.push((s.scheme, s.host.clone(), s.port));
        }
        f.method.push_str(&s.method);
        match s.status {
            Some(st) => f.status.push(st),
            None => f.status.poison(),
        }
        f.mime.push(s.mime);
        f.source.push(s.source.clone());
        f.tls.push(s.tls);
        f.response_len.push(s.response_len);
        f.max_response_len = f.max_response_len.max(s.response_len.unwrap_or(0));
    }

    /// How long live rows wait before the facets are read again:
    /// [`FACET_REFRESH`], or four times the last pass when that is longer
    /// (at most [`FACET_REFRESH_MAX`]), so a slow pass over a big history
    /// keeps the blocking pool idle most of the time (QA-1664).
    pub fn facet_interval(&self) -> Duration {
        FACET_REFRESH
            .max(self.facet_cost.saturating_mul(4))
            .min(FACET_REFRESH_MAX)
    }

    /// Pretends the last facet pass took `d` (tests).
    #[cfg(test)]
    pub fn set_facet_cost_for_test(&mut self, d: Duration) {
        self.facet_cost = d;
    }

    /// The cached rows and the anchor, to be changed (tests).
    #[cfg(test)]
    pub fn rows_for_test(&mut self) -> impl Iterator<Item = &mut HistorySummary> {
        self.rows.iter_mut().chain(self.anchor.as_mut())
    }

    /// Rows came or went: read the facets again after [`Self::facet_interval`].
    fn facets_changed(&mut self, now: Instant) {
        if !self.facets_wanted {
            return;
        }
        self.facet_dirty = true;
        self.facet_due.get_or_insert(now + self.facet_interval());
    }

    /// Applies a facets answer (ignored unless it answers the request in
    /// flight). An answer for an older filter or sort is dropped and asked
    /// again; an error keeps the last picture.
    pub fn on_facets(
        &mut self,
        request: RequestId,
        result: &Result<Arc<HistoryFacets>, String>,
        api: Option<&dyn HistoryApi>,
    ) {
        let Some((id, gen, asked)) = self.facet_req else {
            return;
        };
        if id != request {
            return;
        }
        self.facet_req = None;
        self.facet_cost = asked.elapsed();
        match result {
            Ok(f) if gen == self.gen => {
                self.facets = Some(Arc::clone(f));
                self.facets_of = Some(self.filter_only());
                self.settle_counts();
            }
            Ok(_) => self.facet_dirty = true,
            Err(_) => {}
        }
        if self.facet_dirty {
            self.request_facets(api);
        }
    }

    /// True when the newest row is at the end (index `matched - 1`), false
    /// when it is at the top; `None` when the sort has no newest end.
    pub fn newest_at_bottom(&self) -> Option<bool> {
        match self.sort {
            (HistoryColumn::Id, SortDir::Asc) => Some(true),
            (HistoryColumn::Id, SortDir::Desc) => Some(false),
            _ => None,
        }
    }

    // ---- queries ----------------------------------------------------------

    fn base_query(&self) -> HistoryQuery {
        let mut q = HistoryQuery {
            sort: (sort_column(self.sort.0).unwrap_or_default(), self.sort.1),
            limit: PAGE,
            ..HistoryQuery::default()
        };
        q.base = self.base.clone();
        self.filter.apply(&mut q);
        if let Some(n) = &self.node {
            n.apply(&mut q);
        }
        q
    }

    /// What decides which rows are in the set (base, filter, site map
    /// node), sort and paging aside: Mark rows compares it to tell when a
    /// mark was made under another filter (Q1, QA-1726).
    pub fn set_key(&self) -> HistoryQuery {
        let mut q = self.base_query();
        q.sort = Default::default();
        q.limit = 0;
        q
    }

    /// True when the whole matched set is held in memory (so whether a row
    /// is in it is known exactly).
    pub fn holds_whole_set(&self) -> bool {
        !self.stale && self.win_start == 0 && self.matched == Some(self.rows.len() as u64)
    }

    /// True when row `id` is among the rows held in memory.
    pub fn holds(&self, id: HistoryId) -> bool {
        self.in_window(id).is_some()
    }

    fn win_end(&self) -> u64 {
        self.win_start + self.rows.len() as u64
    }

    fn view(&self) -> u64 {
        u64::from(self.view_rows.max(1))
    }

    fn in_window(&self, id: HistoryId) -> Option<u64> {
        self.rows
            .iter()
            .position(|r| r.id == id)
            .map(|k| self.win_start + k as u64)
    }

    /// Starts a count (or marks one to follow the one in flight). It also
    /// asks where the anchor is now.
    fn request_count(&mut self, api: Option<&dyn HistoryApi>) {
        let Some(api) = api else { return };
        if self.count.is_some() {
            self.recount = true;
            return;
        }
        let q = self.base_query();
        let at = self.anchor_cursor(&q);
        let id = api.count(q, at);
        self.count = Some(CountReq {
            id,
            gen: self.gen,
            at: self.anchor.as_ref().map(|a| a.id),
        });
    }

    /// Starts over after the filter or sort changed: forgets the window and
    /// counts again. The selected row is found again by id (and selected
    /// again if it matches); following continues at the newest end.
    pub fn requery(&mut self, api: Option<&dyn HistoryApi>) {
        self.gen += 1;
        self.rows.clear();
        self.win_start = 0;
        self.matched = None;
        self.page = None;
        self.count = None;
        self.recount = false;
        self.stale = false;
        self.live_pending = false;
        self.pending_top = None;
        self.text_dirty = false;
        self.offset = 0;
        self.selected = None;
        self.unseen = 0;
        self.error = None;
        self.due = None;
        // A seek's old selection index means nothing under the new set.
        if let Some(s) = self.seek.as_mut() {
            s.selected = None;
        }
        self.settle_counts();
        self.request_count(api);
        if self.facets_wanted {
            self.facet_dirty = true;
            self.request_facets(api);
        }
        self.slide_due = self
            .filter
            .query()
            .since
            .map(|_| Instant::now() + SINCE_SLIDE);
    }

    /// Counts again and re-fetches the window (same filter and sort), e.g.
    /// after rows were deleted or notices were lost.
    pub fn refresh(&mut self, api: Option<&dyn HistoryApi>) {
        self.stale = true;
        self.page_spoilt |= self.page.is_some();
        self.request_count(api);
    }

    /// Fetches whatever the viewport needs that the window lacks.
    pub fn ensure(&mut self, api: Option<&dyn HistoryApi>) {
        let Some(api) = api else { return };
        if self.page.is_some() {
            return;
        }
        let Some(m) = self.matched else {
            if self.count.is_none() {
                self.request_count(Some(api));
            }
            return;
        };
        if m == 0 {
            self.rows.clear();
            self.win_start = 0;
            self.stale = false;
            return;
        }
        let need_start = self.offset.min(m - 1);
        let need_end = (self.offset + self.view()).min(m);
        let (ws, we) = (self.win_start, self.win_end());
        if !self.stale && !self.rows.is_empty() && need_start >= ws && need_end <= we {
            return;
        }
        let mut q = self.base_query();
        let fetch = if !self.stale && !self.rows.is_empty() && we < m {
            // Just past the end: continue from the last row.
            if need_start >= ws && need_start <= we && need_end > we {
                self.rows.back().map(|last| {
                    q.after = Some(HistoryCursor::after(last, q.sort.0));
                    Fetch::Append
                })
            } else {
                None
            }
        } else {
            None
        };
        let fetch = fetch.or_else(|| {
            // Just before the start: continue backwards from the first row.
            let before = !self.stale
                && !self.rows.is_empty()
                && need_end >= ws
                && need_end <= we
                && need_start < ws
                && ws >= u64::from(PAGE);
            before.then(|| self.rows.front()).flatten().map(|first| {
                q.after = Some(HistoryCursor::after(first, q.sort.0));
                q.sort.1 = flip(q.sort.1);
                Fetch::Prepend
            })
        });
        let fetch = fetch.unwrap_or_else(|| {
            // A jump: one page around the viewport, from the nearer end.
            let page = u64::from(PAGE);
            let start = need_start
                .saturating_sub(page / 4)
                .min(m.saturating_sub(page));
            let end = (start + page).min(m);
            if start > m / 2 {
                q.sort.1 = flip(q.sort.1);
                q.offset = m - end;
                q.limit = u32::try_from(end - start).unwrap_or(PAGE);
                Fetch::Replace {
                    start,
                    skip: q.offset,
                    reversed: true,
                }
            } else {
                q.offset = start;
                Fetch::Replace {
                    start,
                    skip: start,
                    reversed: false,
                }
            }
        });
        let at = self.anchor_cursor(&q);
        let id = api.query(q, at);
        self.page = Some(PageReq {
            id,
            gen: self.gen,
            fetch,
            at: self.anchor.as_ref().map(|a| a.id),
        });
        self.page_spoilt = false;
    }

    /// Applies a page answer (ignored unless it answers the request in
    /// flight for the current generation). `tally` is the query's count,
    /// read in the page's snapshot.
    pub fn on_page(
        &mut self,
        request: RequestId,
        result: &Result<Vec<HistorySummary>, String>,
        tally: Option<&HistoryTally>,
        api: Option<&dyn HistoryApi>,
    ) {
        let Some(req) = self.page else {
            return;
        };
        if req.id != request {
            return;
        }
        self.page = None;
        let spoilt = std::mem::take(&mut self.page_spoilt);
        if req.gen != self.gen {
            self.ensure(api);
            return;
        }
        let rows = match result {
            Ok(r) => r,
            Err(e) => {
                self.error = Some(e.clone());
                return;
            }
        };
        self.error = None;
        // The page's own count places it, unless a delete may have come
        // between it and the last count (spoilt) or a count read a newer
        // history meanwhile (then its rows are shown and fetched again).
        let counted = tally.filter(|t| !spoilt && t.last_id >= self.watermark);
        let outdated = tally.is_some() && counted.is_none() && !spoilt;
        let fetch = req.fetch;
        let n = rows.len() as u64;
        match fetch {
            Fetch::Replace {
                start,
                skip,
                reversed,
            } => {
                self.rows = if reversed {
                    rows.iter().rev().cloned().collect()
                } else {
                    rows.iter().cloned().collect()
                };
                self.win_start = match counted {
                    Some(t) if reversed => t.matched.saturating_sub(skip + n),
                    _ => start,
                };
                self.stale = spoilt || outdated;
                if counted.is_none() && !reversed && n < u64::from(PAGE) {
                    // Fewer rows than counted: the end is here.
                    let end = start + n;
                    if self.matched.is_some_and(|m| m > end) {
                        self.matched = Some(end);
                    }
                }
            }
            Fetch::Append => {
                self.rows.extend(rows.iter().cloned());
                while self.rows.len() > CACHE_ROWS {
                    self.rows.pop_front();
                    self.win_start += 1;
                }
                if counted.is_none() && n < u64::from(PAGE) {
                    let end = self.win_end();
                    if self.matched.is_some_and(|m| m > end) {
                        self.matched = Some(end);
                    }
                }
                self.stale |= spoilt || outdated;
            }
            Fetch::Prepend => {
                for r in rows {
                    self.rows.push_front(r.clone());
                }
                if n < u64::from(PAGE) {
                    // Rows vanished before the window; indices are off.
                    self.stale = true;
                }
                self.win_start = self.win_start.saturating_sub(n);
                while self.rows.len() > CACHE_ROWS {
                    self.rows.pop_back();
                }
                self.stale |= spoilt || outdated;
            }
        }
        if let Some(t) = counted {
            // Positions in a reversed page's tally count from the end.
            let mut t = *t;
            if fetch.reversed() {
                t.position = t.position.map(|p| t.matched.saturating_sub(p + 1));
            }
            let fresh = matches!(fetch, Fetch::Replace { .. });
            self.apply_tally(&t, req.at, fresh);
        }
        self.clamp();
        self.resolve_selection(api);
        self.settle_follow(0);
        self.clamp();
        // A spoilt window is fetched again by the recount that is coming
        // (a refresh, live rows); only without one fetch now.
        if !spoilt || (self.count.is_none() && !self.live_pending) {
            self.ensure(api);
        }
    }

    /// Applies a count answer.
    pub fn on_count(
        &mut self,
        request: RequestId,
        result: &Result<HistoryTally, String>,
        api: Option<&dyn HistoryApi>,
    ) {
        let Some(req) = self.count else {
            return;
        };
        if req.id != request {
            return;
        }
        self.count = None;
        if req.gen != self.gen {
            self.request_count(api);
            return;
        }
        match result {
            // A page read a newer history meanwhile and counted it.
            Ok(t) if t.last_id < self.watermark => {}
            Ok(t) => self.apply_tally(t, req.at, false),
            Err(e) => {
                self.count_failed = true;
                self.error = Some(e.clone());
            }
        }
        if std::mem::take(&mut self.recount) {
            self.request_count(api);
        }
        self.ensure(api);
    }

    /// Applies a count (from a count answer, or a page's own). `fresh`:
    /// the window was just replaced by rows read with this count, so its
    /// positions agree with it.
    fn apply_tally(&mut self, t: &HistoryTally, asked: Option<HistoryId>, fresh: bool) {
        self.count_failed = false;
        let n = t.matched;
        let old = self.matched;
        if old.is_some_and(|o| o != n) && !fresh {
            // Rows came or went: positions in the window may be off.
            self.stale = true;
        }
        let newer = t.last_id > self.watermark;
        self.matched = Some(n);
        self.total = Some(t.total);
        self.watermark = t.last_id;
        self.error = None;
        // Rows it counts that were not (their notices may still be on the
        // way, and are then ignored).
        let mut arrived = 0;
        if newer || self.live_pending {
            if let Some(old) = old {
                arrived = n.saturating_sub(old);
            }
        }
        if self.live_pending {
            if !fresh {
                self.stale = true;
            }
            if self.pending_top <= t.last_id {
                // Every row announced so far is counted.
                self.live_pending = false;
                self.pending_top = None;
            }
        }

        // Where the selected row is now.
        let anchor = self.anchor.as_ref().map(|a| a.id);
        if asked.is_some() && asked == anchor {
            match t.position {
                Some(p) => {
                    let was = self.selected;
                    if was != Some(p) {
                        self.selected = Some(p);
                        match was {
                            // Keep it on the same screen row.
                            Some(b) => self.shift_offset(b, p),
                            // Shown again: bring it into view.
                            None => self.scroll_into_view(),
                        }
                    }
                    let here = self.row(p).map(|r| r.id);
                    // A fresh window is right wherever it has the row; a
                    // window placed by an older count must have it there.
                    let off = if fresh {
                        here.is_some_and(|h| Some(h) != anchor)
                    } else {
                        here != anchor
                    };
                    if off {
                        self.stale = true;
                    }
                }
                // Hidden by the filter: no selection until it matches.
                None if self.selected.is_none() => {}
                // Deleted: the row now at its index is selected (learnt
                // from the next window).
                None => {
                    self.anchor = None;
                    self.stale |= !fresh;
                }
            }
            // U6: a `go to id…` answered. Found: it is selected (above) and
            // the window follows; hidden by the filter: the old selection
            // comes back and the tool says so.
            if let Some(seek) = self.seek.take_if(|s| Some(s.id) == anchor) {
                if t.position.is_some() {
                    self.stale = true;
                } else {
                    self.anchor = seek.anchor;
                    self.selected = seek.selected;
                    self.follow = seek.follow;
                    self.seek_missed = Some((seek.id, seek.by_list));
                }
            }
        }
        self.clamp();
        if std::mem::take(&mut self.want_newest) && n > 0 {
            let i = match self.newest_at_bottom() {
                Some(false) => 0,
                _ => n - 1,
            };
            self.selected = Some(i);
            self.anchor = self.row(i).filter(|_| !self.stale).cloned();
            self.offset = self.newest_offset();
            self.follow = true;
            self.unseen = 0;
            self.stale = true;
        }
        self.settle_follow(arrived);
        self.clamp();
    }

    /// A row was recorded (`total` rows now).
    pub fn on_added(
        &mut self,
        summary: &HistorySummary,
        total: u64,
        now: Instant,
        api: Option<&dyn HistoryApi>,
    ) {
        self.store_total = Some(total);
        if Some(summary.id) <= self.watermark {
            // Already counted (the answer overtook the notice).
            return;
        }
        if !self.base.matches(summary) {
            // Another view's row (or one the Logger paused through).
            return;
        }
        self.facets_changed(now);
        // The notice counts the whole history; a base's own total moves
        // by one (a count in flight replaces it either way).
        self.total = if self.base.is_empty() {
            Some(total)
        } else {
            self.total.map(|t| t + 1)
        };
        if self.node.as_ref().is_some_and(|n| !n.matches(summary)) {
            // Another site map node's row: nothing here changes.
            return;
        }
        // QA-2902: the hide list alone (the Proxy history's default state)
        // keeps the exact path. Whether it hides the row is read from the
        // summary, by the rule the query uses (`HideSet::hides`).
        let by_hand = self.filter.narrowed_by_hand();
        let hidden = !by_hand && self.filter.hides_row(summary);
        if !by_hand && !hidden {
            // The row is in the set: a second host unfolds now, not a
            // facet pass later (QA-1662).
            self.absorb_facets(summary);
        }
        let exact = !by_hand
            && self.node.is_none()
            && self.newest_at_bottom().is_some()
            && self.page.is_none()
            && self.count.is_none()
            && !self.stale;
        let Some(m) = self.matched.filter(|_| exact) else {
            // Counted by the next refresh (or by a page in flight, which
            // carries its own count: no need to spoil it).
            self.live_pending = true;
            self.pending_top = self.pending_top.max(Some(summary.id));
            if self.due.is_none() {
                self.due = Some(now + LIVE_REFRESH);
            }
            return;
        };
        self.watermark = Some(summary.id);
        if hidden {
            // Recorded with a response the list hides: counted in the
            // total (above), not in the set. Nothing on screen moves.
            return;
        }
        self.matched = Some(m + 1);
        // A page read after the insert may hold the row already.
        let known = self.in_window(summary.id).is_some();
        if self.newest_at_bottom() == Some(true) {
            if !known && (self.win_end() == m && !self.rows.is_empty() || m == 0) {
                if m == 0 {
                    self.rows.clear();
                    self.win_start = 0;
                }
                self.rows.push_back(summary.clone());
                while self.rows.len() > CACHE_ROWS {
                    self.rows.pop_front();
                    self.win_start += 1;
                }
            }
            if self.follow {
                self.settle_follow(1);
            } else {
                self.unseen += 1;
            }
        } else if known {
            // The window and the selection already have it in place.
            if self.follow {
                self.settle_follow(1);
            } else {
                self.unseen += 1;
            }
        } else {
            if self.win_start == 0 {
                self.rows.push_front(summary.clone());
                while self.rows.len() > CACHE_ROWS {
                    self.rows.pop_back();
                }
            } else {
                self.win_start += 1;
            }
            // The selected row moved down with the rest.
            let was = self.selected;
            self.selected = was.map(|s| s + 1);
            // Follow rule 2, at the top: a selection on the last visible
            // row would be pushed out of view by this row, so follow stops
            // and the viewport moves down with it (playtest B3; newest
            // first is the Proxy's default, so this is the common path).
            let view = self.view();
            let pushed_out = was.is_some_and(|s| s >= self.offset && s + 1 == self.offset + view);
            if self.follow && pushed_out {
                self.follow = false;
                self.offset += 1;
                self.unseen += 1;
            } else if self.follow {
                self.settle_follow(1);
            } else {
                // Keep what the user looks at where it is.
                self.offset += 1;
                self.unseen += 1;
            }
        }
        self.clamp();
        self.ensure(api);
    }

    /// The history total changed in bulk (rows deleted, notices lost).
    pub fn on_changed(&mut self, total: u64, api: Option<&dyn HistoryApi>) {
        self.store_total = Some(total);
        if self.base.is_empty() {
            self.total = Some(total);
        }
        self.facets_changed(Instant::now());
        self.refresh(api);
    }

    /// Runs the debounced work that is due.
    pub fn on_tick(&mut self, now: Instant, api: Option<&dyn HistoryApi>) {
        self.slide(now, api);
        if self.facet_due.is_some_and(|d| d <= now) {
            self.facet_due = None;
            if self.facet_dirty {
                self.request_facets(api);
            }
        }
        if self.due.is_none_or(|d| d > now) {
            return;
        }
        self.due = None;
        if self.text_dirty {
            self.requery(api);
        } else if self.live_pending {
            self.request_count(api);
        }
        self.ensure(api);
    }

    /// A `since:` filter's window slides with the clock (E2): counted and
    /// fetched again every [`SINCE_SLIDE`], so rows that grew too old go.
    fn slide(&mut self, now: Instant, api: Option<&dyn HistoryApi>) {
        if self.filter.query().since.is_none() {
            self.slide_due = None;
            return;
        }
        match self.slide_due {
            Some(due) if due > now => {}
            Some(_) => {
                self.slide_due = Some(now + SINCE_SLIDE);
                self.refresh(api);
            }
            None => self.slide_due = Some(now + SINCE_SLIDE),
        }
    }

    // ---- view state changes ----------------------------------------------

    /// Records the number of visible rows (layout feedback); true if it
    /// changed.
    pub fn set_view_rows(&mut self, rows: u16, api: Option<&dyn HistoryApi>) -> bool {
        if rows == self.view_rows {
            return false;
        }
        // A selection on screen before the change stays on screen (U4
        // review: a peek opening, or a resize, shortens the list; following
        // must not then pin the newest rows and leave the cursor off view).
        let shown = self
            .selected
            .is_some_and(|s| s >= self.offset && s < self.offset + self.view());
        self.view_rows = rows;
        if self.follow {
            self.settle_follow(0);
        }
        let now = self
            .selected
            .is_some_and(|s| s >= self.offset && s < self.offset + self.view());
        if !self.follow || (shown && !now) {
            if shown && !now {
                self.follow = false;
            }
            self.scroll_into_view();
        }
        self.clamp();
        if api.is_none() {
            // Layout feedback has no engine at hand: fetch on the next tick.
            self.due.get_or_insert_with(Instant::now);
        }
        self.ensure(api);
        true
    }

    /// The table opening newest first: `#` descending, the newest row on
    /// top and followed there (builder; playtest B3: the Proxy history
    /// and the Logger — Target's contents keep `#` ascending).
    pub fn newest_first(mut self) -> Self {
        self.home = SortDir::Desc;
        self.sort = (HistoryColumn::Id, SortDir::Desc);
        self
    }

    /// The table over `base` instead of the whole history (builder).
    pub fn with_base(mut self, base: HistoryBase) -> Self {
        self.base = base;
        self
    }

    /// The rows the table is over.
    #[allow(dead_code)] // state tests
    pub fn base(&self) -> &HistoryBase {
        &self.base
    }

    /// Moves the table onto `base` and counts again (the Logger's pause,
    /// resume and clear). The selection is kept while its row stays in.
    pub fn set_base(&mut self, base: HistoryBase, api: Option<&dyn HistoryApi>) {
        if self.base == base {
            return;
        }
        self.base = base;
        self.total = None;
        self.watermark = None;
        self.requery(api);
    }

    /// The filter text changed; queries after [`FILTER_DEBOUNCE`].
    pub fn set_text(&mut self, text: &str, now: Instant) {
        if self.filter.text == text {
            return;
        }
        // Only a change to what is searched for queries again (spaces, or
        // a text with an error, which keeps the last good filter: E9).
        let before = self.filter.query();
        self.filter.set_text(text);
        if self.filter.query() == before && !self.text_dirty {
            return;
        }
        self.text_dirty = true;
        self.due = Some(now + FILTER_DEBOUNCE);
    }

    /// Runs a pending debounced filter query now (Enter in the filter bar).
    pub fn flush_text(&mut self, api: Option<&dyn HistoryApi>) {
        if self.text_dirty {
            self.requery(api);
        }
    }

    /// Applies a quick filter toggle and queries at once. One that changes
    /// nothing (`Clear` or `Reset` with nothing set) leaves the rows on
    /// screen: reading the same rows again would show an empty list until
    /// they are back. After a failed read it does ask again.
    pub fn toggle_filter(&mut self, t: FilterToggle, api: Option<&dyn HistoryApi>) {
        let before = self.filter.clone();
        self.filter.toggle(t);
        if self.filter != before || self.text_dirty || self.error.is_some() {
            self.requery(api);
        }
    }

    /// Changes the filter through `f` and queries at once (the hosts of the
    /// Traffic page).
    pub fn edit_filter(
        &mut self,
        f: impl FnOnce(&mut super::filter::HistoryFilter),
        api: Option<&dyn HistoryApi>,
    ) {
        f(&mut self.filter);
        self.requery(api);
    }

    /// Sorts by `col` (ascending), or reverses when it already is the sort
    /// column. False if the column is not sortable.
    pub fn sort_by(&mut self, col: HistoryColumn, api: Option<&dyn HistoryApi>) -> bool {
        if sort_column(col).is_none() {
            return false;
        }
        self.sort = if self.sort.0 == col {
            (col, flip(self.sort.1))
        } else {
            (col, SortDir::Asc)
        };
        self.after_sort(api);
        true
    }

    /// Sorts by the next sortable column after the current one, ascending.
    pub fn sort_next(&mut self, api: Option<&dyn HistoryApi>) {
        let cols: Vec<HistoryColumn> = HistoryColumn::ALL
            .into_iter()
            .filter(|c| sort_column(*c).is_some())
            .collect();
        let i = cols.iter().position(|c| *c == self.sort.0).unwrap_or(0);
        let next = cols
            .get(i + 1)
            .or_else(|| cols.first())
            .copied()
            .unwrap_or(HistoryColumn::Id);
        self.sort = (next, SortDir::Asc);
        self.after_sort(api);
    }

    /// Reverses the sort direction.
    pub fn toggle_dir(&mut self, api: Option<&dyn HistoryApi>) {
        self.sort.1 = flip(self.sort.1);
        self.after_sort(api);
    }

    fn after_sort(&mut self, api: Option<&dyn HistoryApi>) {
        // Sorted by # descending the newest row is on top: follow there.
        self.follow = match self.newest_at_bottom() {
            Some(false) => true,
            Some(true) => self.follow,
            None => false,
        };
        // An explicit re-sort shows the new order from its start: the
        // selected row is dropped, not re-found at its new position.
        // Re-finding it parked the viewport mid-list, so an unfiltered
        // sort looked like it ordered only part of the list (QA-2931).
        self.anchor = None;
        self.requery(api);
    }

    /// UX-01-07: when rows show and nobody has moved the selection yet,
    /// selects the newest one (so the list has a cursor and the send keys
    /// have a row), and keeps it on the newest while rows still arrive
    /// (the first pages land one by one); the first move by the user ends
    /// that for good. Only for an id sort (else "newest" has no place),
    /// and only once the list has been drawn (ST0: the list's own state,
    /// not the shell; a list nobody has seen gets no cursor yet).
    pub fn select_newest_if_untouched(&mut self, api: Option<&dyn HistoryApi>) {
        if !self.facets_wanted {
            return;
        }
        let untouched = self.selected.is_none() && self.moves == 0;
        let following = self.auto_at == Some(self.moves);
        if !(untouched || following) || self.seek.is_some() {
            return;
        }
        let Some(m) = self.matched.filter(|m| *m > 0) else {
            return;
        };
        let at = match self.newest_at_bottom() {
            Some(true) => m - 1,
            Some(false) => 0,
            None => return,
        };
        if self.selected == Some(at) || self.row(at).is_none() {
            return;
        }
        self.select(at, api);
        self.auto_at = Some(self.moves);
    }

    /// Selects row `i` (clamped) and scrolls it into view.
    pub fn select(&mut self, i: u64, api: Option<&dyn HistoryApi>) {
        let Some(m) = self.matched.filter(|m| *m > 0) else {
            return;
        };
        let i = i.min(m - 1);
        // QA-1804: a move cancels a `go to id…` still waiting for the
        // store (its late answer must not move the selection back).
        self.moves = self.moves.wrapping_add(1);
        self.seek = None;
        self.selected = Some(i);
        self.anchor = self.row(i).cloned();
        self.scroll_into_view();
        self.update_follow();
        self.ensure(api);
    }

    /// Moves the selection by `delta` rows. With nothing selected, a move
    /// up selects the last visible row and a move down the first.
    pub fn move_by(&mut self, delta: i64, api: Option<&dyn HistoryApi>) {
        let Some(from) = self.selected else {
            let m = self.matched.unwrap_or(0);
            let i = if delta.is_negative() {
                (self.offset + self.view()).min(m).saturating_sub(1)
            } else {
                self.offset
            };
            self.select(i, api);
            return;
        };
        let to = if delta.is_negative() {
            from.saturating_sub(delta.unsigned_abs())
        } else {
            from.saturating_add(delta.unsigned_abs())
        };
        self.select(to, api);
    }

    /// One page of rows (for PgUp/PgDn).
    pub fn page_rows(&self) -> i64 {
        i64::from(self.view_rows.max(2) - 1)
    }

    /// Selects the first row.
    pub fn select_first(&mut self, api: Option<&dyn HistoryApi>) {
        self.select(0, api);
    }

    /// Selects the last row.
    pub fn select_last(&mut self, api: Option<&dyn HistoryApi>) {
        self.select(u64::MAX, api);
    }

    /// Selects the newest row and follows new traffic. With a sort that
    /// has no newest end, the table's own `#` order comes back first.
    pub fn select_newest(&mut self, api: Option<&dyn HistoryApi>) {
        match self.newest_at_bottom() {
            Some(false) => self.select_first(api),
            Some(true) => self.select_last(api),
            None => {
                self.sort = self.default_sort();
                self.follow = true;
                self.want_newest = true;
                self.requery(api);
            }
        }
        self.unseen = 0;
    }

    /// Scrolls the viewport by `delta` rows (wheel); the selection stays.
    pub fn scroll_by(&mut self, delta: i32, api: Option<&dyn HistoryApi>) {
        let d = u64::from(delta.unsigned_abs());
        self.offset = if delta < 0 {
            self.offset.saturating_sub(d)
        } else {
            self.offset.saturating_add(d)
        };
        self.clamp();
        self.update_follow();
        self.ensure(api);
    }

    /// Scrolls so row `row` sits in the middle of the viewport (a minimap
    /// click, QA-1667); the selection stays.
    pub fn scroll_to(&mut self, row: u64, api: Option<&dyn HistoryApi>) {
        self.offset = row.saturating_sub(u64::from(self.view_rows / 2));
        self.clamp();
        self.update_follow();
        self.ensure(api);
    }

    /// `go to id…` (U6): selects row `id` when the window holds it, says it
    /// is not in the filter when the whole matched set is held without it,
    /// else [`GoTo::Pending`]: the caller loads the row and hands its
    /// summary to [`HistoryTable::seek_summary`].
    pub fn go_to(&mut self, id: HistoryId, api: Option<&dyn HistoryApi>) -> crate::tools::GoTo {
        use crate::tools::GoTo;
        if let Some(i) = self.in_window(id) {
            self.select(i, api);
            return GoTo::Found;
        }
        // QA-2900: under a hide list the row is read even when the whole
        // set is held, to say whether the list is what hides it.
        if (self.holds_whole_set() && !self.filter.hides()) || api.is_none() {
            return GoTo::NotInFilter;
        }
        GoTo::Pending
    }

    /// The row a `go to id…` asked for has loaded: anchor on it and ask the
    /// store where it is under the current filter (the count's answer
    /// selects it, or brings the old selection back and leaves the miss in
    /// [`HistoryTable::take_seek_missed`]).
    pub fn seek_summary(&mut self, s: HistorySummary, api: Option<&dyn HistoryApi>) {
        self.seek = Some(SeekState {
            id: s.id,
            anchor: self.anchor.take(),
            selected: self.selected.take(),
            follow: self.follow,
            by_list: self.filter.hides_row(&s),
        });
        self.anchor = Some(s);
        self.follow = false;
        self.request_count(api);
    }

    /// A `go to id…` the filter hides, once (the tool toasts it): the id,
    /// and whether the hide list is what hides it.
    pub fn take_seek_missed(&mut self) -> Option<(HistoryId, bool)> {
        self.seek_missed.take()
    }

    /// Selection moves so far (a `go to id…` started before the last one
    /// is stale, QA-1804).
    pub fn moves(&self) -> u64 {
        self.moves
    }

    /// A pending row got its end (CQ-5): the cached row is replaced in
    /// place (selection and scroll are untouched). With a filter or a sort
    /// by something else than the id, the row may belong elsewhere, or
    /// match only now: the list is asked again, as after a bulk change.
    pub fn on_updated(
        &mut self,
        summary: &HistorySummary,
        now: Instant,
        api: Option<&dyn HistoryApi>,
    ) {
        if !self.base.matches(summary) {
            return;
        }
        self.update_row(summary.id, |r| *r = summary.clone());
        self.facets_changed(now);
        if self.filter.narrowed_by_hand() || self.sort.0 != HistoryColumn::Id {
            self.refresh(api);
        } else if self.filter.hides_row(summary) {
            // QA-2902: under the hide list alone, only a row whose
            // response the list hides leaves the set. A count may have
            // dropped it already (answers overtake notices), so it is not
            // subtracted here: one debounced count covers every such row
            // of a burst (a page's assets), not one count per response.
            self.live_pending = true;
            if self.due.is_none() {
                self.due = Some(now + LIVE_REFRESH);
            }
        }
    }

    /// The scope changed under a filter that asks for it: the same query
    /// means other rows now, so the counts at hand are not its own.
    pub fn on_scope_changed(&mut self, api: Option<&dyn HistoryApi>) {
        self.facets_of = None;
        self.requery(api);
    }

    /// A mark or a note was stored (TRAFFICVIEW-4): the counts are read
    /// again soon (several at once are one pass), and the list, when a
    /// filter is on that the row may now match or no longer match.
    pub fn on_annotated(&mut self, now: Instant) {
        let soon = now + LIVE_REFRESH;
        if self.facet_interval() > FACET_REFRESH {
            // The last pass was dear: marks wait their turn like live rows.
            self.facets_changed(now);
        } else if self.facets_wanted {
            self.facet_dirty = true;
            self.facet_due = Some(self.facet_due.map_or(soon, |d| d.min(soon)));
        }
        if self.filter.narrowed_by_hand() {
            self.stale = true;
            self.page_spoilt |= self.page.is_some();
            self.live_pending = true;
            self.due.get_or_insert(soon);
        }
    }

    /// Rows got other tags (TAGS): the ones at hand change in place, and
    /// the counts and a filter that may name a tag follow as for a mark.
    pub fn on_tagged(&mut self, rows: &[hexe_core::history::tags::RowTags], now: Instant) {
        for (id, tags) in rows {
            self.update_row(*id, |r| r.tags.clone_from(tags));
        }
        self.on_annotated(now);
        if self.facet_due.is_some_and(|d| d <= now + LIVE_REFRESH) {
            // The panel names the tag at once: the user looks for it there.
            self.facet_due = Some(now);
        }
    }

    /// A tag changed on too many rows to name: the page is read again.
    pub fn on_retagged(&mut self, api: Option<&dyn HistoryApi>) {
        self.requery(api);
    }

    /// Patches a cached row (after a local annotation).
    pub fn update_row(&mut self, id: HistoryId, f: impl Fn(&mut HistorySummary)) {
        if let Some(r) = self.rows.iter_mut().find(|r| r.id == id) {
            f(r);
        }
        if let Some(a) = self.anchor.as_mut().filter(|a| a.id == id) {
            f(a);
        }
    }

    // ---- internals --------------------------------------------------------

    /// The cursor asking where the anchor is, for `q`'s sort column.
    fn anchor_cursor(&self, q: &HistoryQuery) -> Option<HistoryCursor> {
        self.anchor
            .as_ref()
            .map(|a| HistoryCursor::after(a, q.sort.0))
    }

    /// The viewport offset that shows the newest row.
    fn newest_offset(&self) -> u64 {
        match self.newest_at_bottom() {
            Some(true) => self.matched.unwrap_or(0).saturating_sub(self.view()),
            _ => 0,
        }
    }

    /// Following: pins the viewport to the newest end, unless that would
    /// push the selected row out of view; then follow stops and the
    /// `arrived` rows count as unseen. Never moves the selection.
    fn settle_follow(&mut self, arrived: u64) {
        if !self.follow || self.newest_at_bottom().is_none() {
            self.unseen += arrived;
            return;
        }
        let newest = self.newest_offset();
        let view = self.view();
        let at = |off: u64| self.selected.is_some_and(|s| s >= off && s < off + view);
        // A selection the user already scrolled away from does not hold
        // the viewport back.
        if !at(self.offset) || at(newest) {
            self.offset = newest;
            self.unseen = 0;
        } else {
            self.follow = false;
            self.unseen += arrived;
            self.scroll_into_view();
        }
    }

    /// Moves the viewport by as many rows as the selection moved (`from` to
    /// `to`), so it stays on the same screen row.
    fn shift_offset(&mut self, from: u64, to: u64) {
        self.offset = if to >= from {
            self.offset.saturating_add(to - from)
        } else {
            self.offset.saturating_sub(from - to)
        };
    }

    /// Recomputes follow from where the viewport is.
    fn update_follow(&mut self) {
        let m = self.matched.unwrap_or(0);
        self.follow = match self.newest_at_bottom() {
            Some(true) => self.offset + self.view() >= m,
            Some(false) => self.offset == 0,
            None => false,
        };
        if self.follow {
            self.unseen = 0;
        }
    }

    fn scroll_into_view(&mut self) {
        let Some(s) = self.selected else { return };
        if s < self.offset {
            self.offset = s;
        } else if s >= self.offset + self.view() {
            self.offset = s + 1 - self.view();
        }
    }

    /// Keeps offset and selection inside `0..matched`.
    fn clamp(&mut self) {
        let m = self.matched.unwrap_or(0);
        self.offset = self.offset.min(m.saturating_sub(self.view()));
        if let Some(s) = self.selected {
            if m == 0 {
                self.selected = None;
            } else if s >= m {
                self.selected = Some(m - 1);
                // A stale window is about to be replaced; the anchor is
                // learnt (or found again) in the new one.
                if self.anchor.is_none() && !self.stale {
                    self.anchor = self.row(m - 1).cloned();
                }
            }
        }
    }

    /// After new rows: find the anchor (it may have moved, or be shown
    /// again), or learn the row at the selected index. An anchor missing
    /// where the window covers its index was placed by an outdated count:
    /// count again.
    fn resolve_selection(&mut self, api: Option<&dyn HistoryApi>) {
        let Some(a) = self.anchor.as_ref().map(|a| a.id) else {
            if let Some(s) = self.selected {
                self.anchor = self.row(s).cloned();
            }
            return;
        };
        if let Some(i) = self.in_window(a) {
            match self.selected {
                Some(s) if s != i => {
                    self.selected = Some(i);
                    self.shift_offset(s, i);
                }
                Some(_) => {}
                None => {
                    self.selected = Some(i);
                    self.scroll_into_view();
                }
            }
            self.anchor = self.row(i).cloned();
            return;
        }
        let covered = self.selected.is_some_and(|s| self.row(s).is_some());
        if covered && !self.stale && !self.count_failed {
            self.stale = true;
            self.request_count(api);
        }
    }
}

fn flip(d: SortDir) -> SortDir {
    match d {
        SortDir::Asc => SortDir::Desc,
        SortDir::Desc => SortDir::Asc,
    }
}

/// A Traffic list's `go to id…` beyond its window (U6): the row's summary
/// read in flight, then the note the tool toasts (missing row, hidden by the
/// filter).
#[derive(Debug, Default)]
pub struct SeekLoad {
    /// The summary read in flight, the id it is for, and the table's
    /// [`HistoryTable::moves`] when it was asked.
    pending: Option<(RequestId, HistoryId, u64)>,
    /// What to say once the answer is in.
    note: Option<String>,
}

impl SeekLoad {
    /// Starts `go to id…` on `table`: selects the row now when it can, else
    /// reads its summary (QA-1803: a one-row metadata query, not the whole
    /// record with both bodies; the answer goes to [`SeekLoad::on_page`]).
    pub fn start(
        &mut self,
        table: &mut HistoryTable,
        id: HistoryId,
        api: Option<&dyn HistoryApi>,
    ) -> crate::tools::GoTo {
        let found = table.go_to(id, api);
        if found == crate::tools::GoTo::Pending {
            match api {
                Some(api) => {
                    let asked = api.query(summary_query(id), None);
                    self.pending = Some((asked, id, table.moves()));
                }
                None => return crate::tools::GoTo::NotInFilter,
            }
        }
        found
    }

    /// A page answered; true when it was this seek's. A seek the user
    /// moved the selection after is dropped (QA-1804).
    pub fn on_page(
        &mut self,
        table: &mut HistoryTable,
        request: RequestId,
        result: &Result<Vec<HistorySummary>, String>,
        api: Option<&dyn HistoryApi>,
    ) -> bool {
        let Some((asked, id, moves)) = self.pending else {
            return false;
        };
        if asked != request {
            return false;
        }
        self.pending = None;
        if table.moves() != moves {
            return true;
        }
        match result {
            Ok(rows) => match rows.iter().find(|r| r.id == id) {
                Some(s) => table.seek_summary(s.clone(), api),
                None => self.note = Some(format!("No request {id}")),
            },
            Err(e) => self.note = Some(format!("Go to {id} · {e}")),
        }
        true
    }

    /// What to toast now, once: a missing row, or one the filter hides.
    pub fn take_note(&mut self, table: &mut HistoryTable) -> Option<String> {
        match table.take_seek_missed() {
            Some((id, true)) => return Some(hidden_by_list(id)),
            Some((id, false)) => return Some(not_in_filter(id)),
            None => {}
        }
        self.note.take()
    }
}

/// The one-row query that reads row `id`'s summary: the row after `id - 1`
/// in id order, over the whole history (the filter is asked afterwards).
pub(crate) fn summary_query(id: HistoryId) -> HistoryQuery {
    let before = HistoryId(id.0.saturating_sub(1));
    HistoryQuery {
        sort: (SortColumn::Id, SortDir::Asc),
        after: Some(HistoryCursor {
            column: SortColumn::Id,
            key: hexe_core::history::CursorKey::Int(before.0),
            id: before,
        }),
        limit: 1,
        ..HistoryQuery::default()
    }
}

/// The `go to id…` answer for a row the current filter does not show.
pub fn not_in_filter(id: HistoryId) -> String {
    format!("{id} is not in the current filter")
}

/// The `go to id…` answer for a row the view's hide list hides (QA-2900):
/// which filter it is, and the command that shows the row. Short enough
/// for the toast's room at 120 columns (QA-2909: the longer wording was
/// cut before it named the way out); the chip it names is on screen for
/// the mouse.
pub fn hidden_by_list(id: HistoryId) -> String {
    format!("{id} is hidden by assets · palette: hide page assets")
}

/// [`not_in_filter`] for the Proxy history, naming the command that widens
/// the filter (CQ-8).
pub fn not_in_filter_hint(id: HistoryId) -> String {
    format!("{id} is not in the current filter · palette: Clear history filters")
}
