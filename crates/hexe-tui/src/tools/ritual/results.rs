//! The attack results table (F4 UI): every [`AttackResult`] in arrival
//! order plus a filtered, sorted view of row numbers.
//!
//! Results arrive out of order (requests run concurrently), so each one is
//! inserted at its sorted place with a binary search; the selection
//! follows its row. Changing the sort or a filter rebuilds the view once.
//! Rendering only reads the rows on screen. The table keeps at most
//! [`MAX_ROWS`] rows (a Combinations attack can plan billions of requests); later
//! results are only counted ([`Results::unkept`]) and stay in history.
//!
//! **Baseline and run shape (QC3).** The baseline row (the unmodified
//! template, [`AttackResult::baseline`]) is pinned first whatever the sort
//! and passes every filter. Each payload row feeds a core
//! [`Distribution`]; [`Results::settle_rows`] (once per batch) recomputes
//! every row's [`OutlierFlags`] from its summary in O(rows), never per frame.
//! Canary hits come from the engine's by-transaction index:
//! [`Results::poll_canary`] asks only for transactions hit since its cursor,
//! plus the rows that arrived since the last poll.
//!
//! **Shapes and large tables (P10).** The rows shown are those of one
//! [`Pick`] of the left bar's list (everything, one kind of answer, a grep
//! rule's hits) that also pass the filters. Up to [`INLINE_ROWS`] rows the
//! order and the shapes are computed at once; above that a [`TableJob`]
//! (reference counts and flags, no payload is copied) goes to a blocking
//! thread, and rows that arrive meanwhile are inserted when it lands.
//!
//! **Oracle correlation (K6).** A row's Oracle payload ids
//! ([`AttackResult::oracle`]) index it in a map; an interaction for
//! one of them adds to the row's [`Hits`]. Every hit is counted once by its
//! store arrival number, so a live notice and a store recount (after a
//! flood, or when the attack ends) never count it twice. A hit that arrives
//! before its row (the server can be polled while the response is still
//! on its way) waits in a small bounded buffer.

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use hexe_core::canary::{CanaryEngine, HitCursor};
use hexe_core::history::HistoryId;
use hexe_core::oast::{InteractionKind, OastSeq, PayloadId};
use hexe_core::ritual::metrics::{Distribution, OutlierFlags, Sample, Summary};
use hexe_core::ritual::shapes::{self, Shape, ShapeRow, Shapes};
use hexe_core::ritual::AttackResult;

use crate::scry::marks::{Marks, Slot, Toggle};

use super::actions::{ResultColumn, ResultFilter};
use crate::tools::proxy::actions::StatusClass;
use hexe_core::transmuter::selection::escape_display;

/// Most rows one attack's table keeps (each row holds its payloads and
/// grep values; insertion into a sorted view is linear in its length).
pub const MAX_ROWS: usize = 200_000;

/// Most rows sorted, filtered and grouped on the UI thread; a larger table
/// hands that to the engine's blocking pool ([`Results::take_job`]) and
/// shows the order it has until the new one lands.
pub const INLINE_ROWS: usize = 5_000;

/// Hits for payloads without a row yet, kept per table.
pub const MAX_EARLY_HITS: usize = 4096;

/// Interactions recorded for one result row.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Hits {
    /// How many.
    pub count: u32,
    /// Which kinds were seen: bit 0 DNS, 1 HTTP, 2 SMTP.
    kinds: u8,
}

impl Hits {
    fn add(&mut self, kind: InteractionKind) {
        self.count = self.count.saturating_add(1);
        self.kinds |= kind_bit(kind);
    }

    /// True if no interaction was recorded.
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// `2 DNS HTTP`; empty when there are none.
    pub fn label(&self) -> String {
        if self.count == 0 {
            return String::new();
        }
        let mut out = self.count.to_string();
        for (kind, name) in [
            (InteractionKind::Dns, "DNS"),
            (InteractionKind::Http, "HTTP"),
            (InteractionKind::Smtp, "SMTP"),
        ] {
            if self.kinds & kind_bit(kind) != 0 {
                out.push(' ');
                out.push_str(name);
            }
        }
        out
    }
}

fn kind_bit(kind: InteractionKind) -> u8 {
    match kind {
        InteractionKind::Dns => 1,
        InteractionKind::Http => 2,
        InteractionKind::Smtp => 4,
    }
}

/// Hits for payloads without a row yet: at most [`MAX_EARLY_HITS`],
/// oldest dropped (a store recount when the attack ends finds them again).
/// Indexed by arrival number and payload, so a hit and a new row cost
/// O(1) however full it is (QA K6: a linear scan per row and per hit made
/// a full buffer cost ~4,096 id comparisons for each of 200,000 rows on the
/// UI thread).
#[derive(Debug, Clone, Default)]
struct Early {
    queue: VecDeque<(PayloadId, OastSeq, InteractionKind)>,
    seqs: HashSet<OastSeq>,
    /// Entries in `queue` per payload.
    ids: HashMap<PayloadId, u32>,
}

impl Early {
    fn push(&mut self, payload: &PayloadId, seq: OastSeq, kind: InteractionKind) {
        if !self.seqs.insert(seq) {
            return;
        }
        if self.queue.len() >= MAX_EARLY_HITS {
            if let Some((p, s, _)) = self.queue.pop_front() {
                self.seqs.remove(&s);
                self.forget(&p);
            }
        }
        self.queue.push_back((payload.clone(), seq, kind));
        *self.ids.entry(payload.clone()).or_default() += 1;
    }

    fn forget(&mut self, payload: &PayloadId) {
        if let Some(n) = self.ids.get_mut(payload) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                self.ids.remove(payload);
            }
        }
    }

    /// Removes and returns the hits of `payloads`.
    fn take(&mut self, payloads: &[PayloadId]) -> Vec<(PayloadId, OastSeq, InteractionKind)> {
        if !payloads.iter().any(|p| self.ids.contains_key(p)) {
            return Vec::new();
        }
        let mut mine = Vec::new();
        self.queue.retain(|(p, s, k)| {
            let hit = payloads.contains(p);
            if hit {
                mine.push((p.clone(), *s, *k));
            }
            !hit
        });
        for (_, s, _) in &mine {
            self.seqs.remove(s);
        }
        for p in payloads {
            self.ids.remove(p);
        }
        mine
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.queue.len()
    }

    fn clear(&mut self) {
        self.queue.clear();
        self.seqs.clear();
        self.ids.clear();
    }
}

/// Sort direction (the one every table shares).
pub use hexe_core::tree::SortDir;

/// Which rows the table lists: the selected entry of the shapes list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Pick {
    /// Everything, in the order sent (until sorted).
    #[default]
    All,
    /// One kind of answer.
    Shape(Shape),
    /// The rows grep-match rule `n` hit.
    Grep(usize),
    /// Rows whose payload came back, or that hit a Canary token.
    Reflected,
    /// Rows with Oracle interactions.
    Hits,
}

/// What the order of the table is computed from, borrowed from the table
/// or from a [`TableJob`].
struct Lens<'a> {
    rows: &'a [Arc<AttackResult>],
    hits: &'a [Hits],
    canary: &'a [bool],
    outliers: &'a [OutlierFlags],
    shapes: &'a Shapes,
    filters: &'a BTreeSet<FilterKey>,
    sort: (ResultColumn, SortDir),
    pick: Pick,
    /// The picked shape's place in `shapes`.
    picked: Option<usize>,
}

impl Lens<'_> {
    fn extra(&self, i: usize) -> Extra {
        Extra {
            hits: self.hits.get(i).copied().unwrap_or_default(),
            canary: self.canary.get(i).copied().unwrap_or(false),
        }
    }

    fn cmp(&self, a: usize, b: usize) -> Ordering {
        match (self.rows.get(a), self.rows.get(b)) {
            (Some(x), Some(y)) => compare(x, self.extra(a), y, self.extra(b), self.sort),
            _ => Ordering::Equal,
        }
    }

    /// The rows that pass, sorted.
    fn order(&self) -> Vec<usize> {
        let mut view: Vec<usize> = (0..self.rows.len()).filter(|&i| self.passes(i)).collect();
        view.sort_by(|&a, &b| self.cmp(a, b));
        view
    }

    /// Whether row `i` is one of the picked ones.
    fn in_pick(&self, r: &AttackResult, i: usize) -> bool {
        match self.pick {
            Pick::All => true,
            Pick::Shape(_) => {
                let of = self.shapes.of.get(i).copied().flatten().map(usize::from);
                of.is_some() && of == self.picked
            }
            Pick::Grep(g) => r.matched_grep.get(g).copied().unwrap_or(false),
            Pick::Reflected => r.reflected.any() || self.canary.get(i).copied().unwrap_or(false),
            Pick::Hits => self.hits.get(i).is_some_and(|h| !h.is_empty()),
        }
    }

    /// Whether row `i` is picked and passes the filters. The baseline
    /// always does: it is the reference the others are read against.
    fn passes(&self, i: usize) -> bool {
        let Some(r) = self.rows.get(i) else {
            return false;
        };
        if r.baseline {
            return true;
        }
        if !self.in_pick(r, i) {
            return false;
        }
        let mut ors = self
            .filters
            .iter()
            .map(|k| k.filter())
            .filter(|f| !f.is_and())
            .peekable();
        let class_ok = ors.peek().is_none()
            || ors.any(|f| match f {
                ResultFilter::Status(c) => r.status.is_some_and(|s| c.range().contains(&s)),
                ResultFilter::Errors => r.error.is_some() || r.status.is_none(),
                _ => false,
            });
        let and_ok = self.filters.iter().map(|k| k.filter()).all(|f| match f {
            ResultFilter::Matched => r.matched_grep.iter().any(|m| *m),
            ResultFilter::Interactions => self.hits.get(i).is_some_and(|h| !h.is_empty()),
            ResultFilter::Differs => r.diff.is_some_and(|d| d.differs()),
            ResultFilter::Reflected => {
                r.reflected.any() || self.canary.get(i).copied().unwrap_or(false)
            }
            ResultFilter::Outliers => self.outliers.get(i).is_some_and(|f| !f.is_empty()),
            ResultFilter::Status(_) | ResultFilter::Errors => true,
        });
        class_ok && and_ok
    }
}

/// The order and the shapes of a large table, to compute off the UI thread
/// ([`Results::take_job`], [`Results::land`]).
#[derive(Debug)]
pub struct TableJob {
    rows: Vec<Arc<AttackResult>>,
    hits: Vec<Hits>,
    canary: Vec<bool>,
    outliers: Vec<OutlierFlags>,
    filters: BTreeSet<FilterKey>,
    sort: (ResultColumn, SortDir),
    pick: Pick,
}

impl TableJob {
    /// The rows shown, in order, and the shapes.
    pub fn run(self) -> (Vec<usize>, Shapes) {
        let shapes = shapes_of(&self.rows, &self.outliers);
        let order = Lens {
            rows: &self.rows,
            hits: &self.hits,
            canary: &self.canary,
            outliers: &self.outliers,
            picked: picked(self.pick, &shapes),
            shapes: &shapes,
            filters: &self.filters,
            sort: self.sort,
            pick: self.pick,
        }
        .order();
        (order, shapes)
    }
}

/// The place in `shapes` of the shape `pick` names.
fn picked(pick: Pick, shapes: &Shapes) -> Option<usize> {
    match pick {
        Pick::Shape(s) => shapes.find(&s),
        _ => None,
    }
}

/// The run's shapes.
fn shapes_of(rows: &[Arc<AttackResult>], flags: &[OutlierFlags]) -> Shapes {
    let rows: Vec<ShapeRow> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let flags = flags.get(i).copied().unwrap_or_default();
            ShapeRow::new(&sample(r), r.timed_out, r.baseline, flags)
        })
        .collect();
    shapes::group(&rows)
}

/// The results of one attack and how they are shown.
#[derive(Debug, Clone)]
pub struct Results {
    rows: Vec<Arc<AttackResult>>,
    view: Vec<usize>,
    /// The kinds of answer, as of the last settle.
    shapes: Shapes,
    /// What the shapes list has selected.
    pick: Pick,
    /// Rows each grep-match rule hit, and reflected or Canary rows.
    grep_hits: Vec<usize>,
    /// The outlier rule's numbers as of the last settle.
    summary: Summary,
    /// The order or the shapes are out of date (a large table only).
    stale: bool,
    /// The sort, a filter or the pick changed and the new order is not
    /// there yet (a large table).
    unordered: bool,
    /// Reflected or Canary rows, and rows with Oracle interactions.
    signal_rows: usize,
    hit_rows: usize,
    /// The grep-match patterns the run was started with (`None`: rows that
    /// no start here brought).
    checks: Option<Vec<String>>,
    /// Rows on screen, as last told: how far the table can be scrolled.
    page: usize,
    /// The picked kind's first row is selected once its order lands.
    lead: bool,
    /// Bumped by a change of sort, filter or pick, and by a clear.
    epoch: u64,
    /// The job in flight: its epoch and the rows it knew.
    job: Option<(u64, usize)>,
    sort: (ResultColumn, SortDir),
    filters: BTreeSet<FilterKey>,
    selected: Option<usize>,
    /// The selection is the automatic one: it stays on the top row of the
    /// current sort as rows arrive, until the user moves it.
    auto: bool,
    /// The sort was changed since the results were last cleared (a new
    /// start): the end of the run then leaves the selection alone.
    sort_touched: bool,
    offset: usize,
    skipped: u64,
    unkept: u64,
    /// Interactions per row (parallel to `rows`).
    hits: Vec<Hits>,
    /// Row of each Oracle payload id.
    by_payload: HashMap<PayloadId, usize>,
    /// Payloads with at least one counted hit (a row with two Oracle
    /// sets jumps to the one that has hits).
    hit_payloads: HashSet<PayloadId>,
    /// Arrival numbers already counted.
    seen: HashSet<OastSeq>,
    /// Hits whose payload has no row yet (bounded, oldest dropped).
    early: Early,
    /// The attack uses Oracle payloads (shows the column and chip).
    oracle: bool,
    /// Rows may still arrive: unknown payloads' hits wait in `early`.
    expecting: bool,
    /// Bumped by [`Results::clear`]: tells a store recount for an earlier
    /// attack from one for this one.
    generation: u64,
    /// Hits changed what the view shows; [`Results::settle`] rebuilds.
    unsettled: bool,
    /// Row of the baseline (QC3), once it arrived.
    baseline: Option<usize>,
    /// The payload rows' distribution (QC3).
    dist: Distribution,
    /// Each row's outlier flags (parallel to `rows`), as of the last
    /// [`Results::settle_rows`].
    outliers: Vec<OutlierFlags>,
    /// Rows with any outlier flag.
    outlier_count: usize,
    /// Each row has a Canary hit (parallel to `rows`).
    canary: Vec<bool>,
    /// Row of each history id (for Canary hits).
    by_history: HashMap<HistoryId, usize>,
    /// Rows pushed since the last Canary poll.
    fresh: Vec<usize>,
    /// Where the last Canary poll left off.
    canary_cursor: HitCursor,
    /// Rows marked A / B for Scry, by row (arrival) number.
    marks: Marks<usize>,
}

/// Per-row state kept beside a result, for sorting and filtering.
#[derive(Debug, Clone, Copy, Default)]
struct Extra {
    hits: Hits,
    canary: bool,
}

/// [`ResultFilter`] with a total order, for the set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct FilterKey(u8);

impl FilterKey {
    fn of(f: ResultFilter) -> Self {
        Self(match f {
            ResultFilter::Status(StatusClass::Success) => 0,
            ResultFilter::Status(StatusClass::Redirect) => 1,
            ResultFilter::Status(StatusClass::ClientError) => 2,
            ResultFilter::Status(StatusClass::ServerError) => 3,
            ResultFilter::Errors => 4,
            ResultFilter::Matched => 5,
            ResultFilter::Interactions => 6,
            ResultFilter::Differs => 7,
            ResultFilter::Reflected => 8,
            ResultFilter::Outliers => 9,
        })
    }

    fn filter(self) -> ResultFilter {
        ResultFilter::ALL
            .get(usize::from(self.0))
            .copied()
            .unwrap_or(ResultFilter::Matched)
    }
}

impl Default for Results {
    fn default() -> Self {
        Self {
            rows: Vec::new(),
            view: Vec::new(),
            shapes: Shapes::default(),
            pick: Pick::All,
            grep_hits: Vec::new(),
            summary: Summary::default(),
            stale: false,
            unordered: false,
            signal_rows: 0,
            hit_rows: 0,
            checks: None,
            page: 1,
            lead: false,
            epoch: 0,
            job: None,
            sort: (ResultColumn::Index, SortDir::Asc),
            filters: BTreeSet::new(),
            selected: None,
            auto: false,
            sort_touched: false,
            offset: 0,
            skipped: 0,
            unkept: 0,
            hits: Vec::new(),
            by_payload: HashMap::new(),
            hit_payloads: HashSet::new(),
            seen: HashSet::new(),
            early: Early::default(),
            oracle: false,
            expecting: false,
            generation: 0,
            unsettled: false,
            baseline: None,
            dist: Distribution::new(),
            outliers: Vec::new(),
            outlier_count: 0,
            canary: Vec::new(),
            by_history: HashMap::new(),
            fresh: Vec::new(),
            canary_cursor: HitCursor::default(),
            marks: Marks::default(),
        }
    }
}

impl Results {
    /// Forgets every row (a new attack); keeps sort and filters.
    pub fn clear(&mut self) {
        self.rows.clear();
        self.view.clear();
        self.shapes = Shapes::default();
        self.pick = Pick::All;
        self.grep_hits.clear();
        self.summary = Summary::default();
        self.stale = false;
        self.unordered = false;
        self.signal_rows = 0;
        self.hit_rows = 0;
        self.checks = None;
        self.lead = false;
        self.epoch = self.epoch.wrapping_add(1);
        self.job = None;
        self.selected = None;
        self.auto = false;
        self.sort_touched = false;
        self.offset = 0;
        self.skipped = 0;
        self.unkept = 0;
        self.hits.clear();
        self.by_payload.clear();
        self.hit_payloads.clear();
        self.seen.clear();
        self.early.clear();
        self.generation = self.generation.wrapping_add(1);
        self.baseline = None;
        self.dist.clear();
        self.outliers.clear();
        self.outlier_count = 0;
        self.canary.clear();
        self.by_history.clear();
        self.fresh.clear();
        // The Canary cursor stays: hits on older transactions match no row.
        self.marks = Marks::default();
    }

    /// Test hook: rewrites every row's time with `f` and recounts the
    /// distribution (snapshots of real runs need stable times).
    #[cfg(test)]
    pub fn retime(&mut self, f: impl Fn(&AttackResult) -> Option<u64>) {
        self.dist.clear();
        for r in &mut self.rows {
            let r = Arc::make_mut(r);
            r.time_ms = f(r);
            if !r.baseline {
                self.dist.push(&sample(r));
            }
        }
        self.settle_rows();
        self.rebuild();
    }

    /// Hits waiting for their row.
    #[cfg(test)]
    pub fn early_len(&self) -> usize {
        self.early.len()
    }

    /// Which attack the rows are from (changes with every [`clear`](Self::clear)).
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// No more rows will arrive (the attack ended): hits for payloads
    /// without a row are not buffered any more (they belong to another
    /// tool, another tab, or a row past [`MAX_ROWS`]).
    pub fn rows_done(&mut self) {
        self.expecting = false;
        self.early.clear();
    }

    /// Whether the attack uses Oracle payloads.
    pub fn oracle(&self) -> bool {
        self.oracle
    }

    /// Marks whether the (next) attack uses Oracle payloads.
    pub fn set_oracle(&mut self, on: bool) {
        self.oracle = on;
        self.expecting = on;
    }

    /// Interactions of the row shown at `pos`.
    pub fn hits_at(&self, pos: usize) -> Hits {
        self.view
            .get(pos)
            .and_then(|&i| self.hits.get(i))
            .copied()
            .unwrap_or_default()
    }

    /// Whether a hit on `payload` was counted.
    pub fn payload_has_hits(&self, payload: &PayloadId) -> bool {
        self.hit_payloads.contains(payload)
    }

    /// Every Oracle payload id with a row (for a store recount).
    pub fn payload_ids(&self) -> Vec<PayloadId> {
        let mut ids: Vec<PayloadId> = self.by_payload.keys().cloned().collect();
        ids.sort();
        ids
    }

    /// Records interaction `seq` of `kind` on `payload`; true if it
    /// changed a row (the caller redraws). Unknown payloads wait for their
    /// row while the table expects Oracle hits.
    pub fn record_hit(&mut self, payload: &PayloadId, seq: OastSeq, kind: InteractionKind) -> bool {
        if self.seen.contains(&seq) {
            return false;
        }
        let Some(&row) = self.by_payload.get(payload) else {
            if self.oracle && self.expecting {
                self.early.push(payload, seq, kind);
            }
            return false;
        };
        self.seen.insert(seq);
        let Some(h) = self.hits.get_mut(row) else {
            return false;
        };
        if !self.hit_payloads.contains(payload) {
            self.hit_payloads.insert(payload.clone());
        }
        let first = h.is_empty();
        h.add(kind);
        self.hit_rows += usize::from(first);
        if (first && (self.is_on(ResultFilter::Interactions) || self.pick == Pick::Hits))
            || self.sort.0 == ResultColumn::Interactions
        {
            // The row may enter the filtered view or move in the sort:
            // rebuilt once per batch of hits (`settle`).
            self.unsettled = true;
        }
        true
    }

    /// Applies hits recorded since the last call to the filtered, sorted
    /// view (one rebuild per notice, not per hit).
    pub fn settle(&mut self) {
        if std::mem::take(&mut self.unsettled) {
            self.refresh();
        }
    }

    /// Results not kept because the table was full ([`MAX_ROWS`]).
    pub fn unkept(&self) -> u64 {
        self.unkept
    }

    /// Rows received (the baseline included).
    pub fn total(&self) -> usize {
        self.rows.len()
    }

    /// Payload rows received (the baseline not counted; QC3).
    pub fn requests(&self) -> usize {
        self.rows.len() - usize::from(self.baseline.is_some())
    }

    /// Payload rows shown (the baseline, always shown, not counted).
    pub fn shown_requests(&self) -> usize {
        self.view.len() - usize::from(self.baseline.is_some() && !self.view.is_empty())
    }

    /// The baseline row, once it arrived.
    pub fn baseline_row(&self) -> Option<&AttackResult> {
        self.baseline
            .and_then(|i| self.rows.get(i))
            .map(Arc::as_ref)
    }

    /// Rows with any outlier flag (as of the last settle).
    pub fn outlier_count(&self) -> usize {
        self.outlier_count
    }

    /// Whether a row has a redirect that was not followed.
    pub fn any_held(&self) -> bool {
        self.rows.iter().any(|r| r.held.is_some())
    }

    /// The outlier flags of the row shown at `pos`.
    pub fn outlier_at(&self, pos: usize) -> OutlierFlags {
        self.view
            .get(pos)
            .and_then(|&i| self.outliers.get(i))
            .copied()
            .unwrap_or_default()
    }

    /// Whether the row shown at `pos` has a Canary hit.
    pub fn canary_at(&self, pos: usize) -> bool {
        self.view
            .get(pos)
            .is_some_and(|&i| self.canary.get(i).copied().unwrap_or(false))
    }

    /// The slot (A / B) the row shown at `pos` is marked as.
    pub fn mark_at(&self, pos: usize) -> Option<Slot> {
        self.view.get(pos).and_then(|i| self.marks.slot(i))
    }

    /// How many rows are marked (0 to 2).
    pub fn marked(&self) -> usize {
        self.marks.len()
    }

    /// The marked rows, A first.
    pub fn marked_rows(&self) -> Vec<&AttackResult> {
        self.marks
            .keys()
            .iter()
            .filter_map(|&i| self.rows.get(i).map(Arc::as_ref))
            .collect()
    }

    /// The selected row's arrival number (its mark key).
    fn selected_index(&self) -> Option<usize> {
        self.selected.and_then(|p| self.view.get(p).copied())
    }

    /// Marks (or unmarks) the selected row; `None` with nothing selected.
    pub fn toggle_mark(&mut self) -> Option<Toggle> {
        let i = self.selected_index()?;
        Some(self.marks.toggle(i))
    }

    /// Whether the selected row is marked.
    pub fn selected_marked(&self) -> Option<Slot> {
        self.selected_index().and_then(|i| self.marks.slot(&i))
    }

    /// Marks the baseline A and the selected row B (replacing any marks);
    /// false without a baseline or a selected payload row.
    pub fn mark_with_baseline(&mut self) -> bool {
        let (Some(base), Some(sel)) = (self.baseline, self.selected_index()) else {
            return false;
        };
        if base == sel {
            return false;
        }
        self.marks = Marks::default();
        self.marks.toggle(base);
        self.marks.toggle(sel);
        true
    }

    /// Selects the next (or previous) outlier in view order, wrapping; false
    /// if there is none.
    pub fn jump_outlier(&mut self, forward: bool, page: usize) -> bool {
        let n = self.view.len();
        if n == 0 || self.outlier_count == 0 {
            return false;
        }
        let start = self.selected.unwrap_or(if forward { n - 1 } else { 0 });
        for step in 1..=n {
            let pos = if forward {
                (start + step) % n
            } else {
                (start + n - step % n) % n
            };
            if !self.outlier_at(pos).is_empty() {
                self.select(pos, page);
                return true;
            }
        }
        false
    }

    /// Recomputes every row's outlier flags from the run's summary (once
    /// per batch: O(rows)); rebuilds the view when the outlier filter is
    /// on and a flag changed. True if any flag changed.
    pub fn settle_rows(&mut self) -> bool {
        let base_len = self
            .baseline_row()
            .filter(|b| b.error.is_none())
            .and_then(|b| b.length)
            .map(|n| n as u64);
        let summary = self.dist.summary(base_len);
        self.summary = summary;
        self.outliers
            .resize(self.rows.len(), OutlierFlags::default());
        let mut changed = false;
        let mut count = 0;
        for (i, r) in self.rows.iter().enumerate() {
            let f = if r.baseline {
                OutlierFlags::default()
            } else {
                summary.flags(&sample(r))
            };
            if let Some(slot) = self.outliers.get_mut(i) {
                changed |= *slot != f;
                *slot = f;
            }
            count += usize::from(!f.is_empty());
        }
        self.outlier_count = count;
        self.count_signals();
        if self.rows.len() > INLINE_ROWS {
            self.stale = true;
            return changed;
        }
        self.shapes = shapes_of(&self.rows, &self.outliers);
        if matches!(self.pick, Pick::Shape(_)) || (changed && self.is_on(ResultFilter::Outliers)) {
            self.refresh();
        }
        changed
    }

    /// Takes the Canary hits since the last poll: transactions hit since
    /// the cursor, and the rows that arrived since (a hit can land before
    /// or after its row's result). Rebuilds when the `refl` filter or the
    /// `◆` sort is on and a flag changed. True if any flag changed.
    pub fn poll_canary(&mut self, engine: Option<&CanaryEngine>) -> bool {
        let fresh = std::mem::take(&mut self.fresh);
        let Some(engine) = engine else {
            return false;
        };
        let mut changed = false;
        let since = engine.txns_hit_since(self.canary_cursor);
        self.canary_cursor = since.next;
        if since.reset {
            for c in &mut self.canary {
                changed |= *c;
                *c = false;
            }
        }
        let mut set = |i: usize, canary: &mut Vec<bool>| {
            if let Some(c) = canary.get_mut(i) {
                if !*c {
                    *c = true;
                    changed = true;
                }
            }
        };
        for t in since.txns {
            if let Some(&i) = self.by_history.get(&HistoryId(t.0)) {
                set(i, &mut self.canary);
            }
        }
        for i in fresh {
            let hit = self
                .rows
                .get(i)
                .and_then(|r| r.history_id)
                .is_some_and(|h| engine.has_hits(h));
            if hit {
                set(i, &mut self.canary);
            }
        }
        if changed {
            self.count_signals();
        }
        if changed
            && (self.is_on(ResultFilter::Reflected)
                || self.pick == Pick::Reflected
                || self.sort.0 == ResultColumn::Signal)
        {
            self.refresh();
        }
        changed
    }

    /// Rows shown (after filters).
    pub fn shown(&self) -> usize {
        self.view.len()
    }

    /// Payloads a processing rule skipped.
    pub fn skipped(&self) -> u64 {
        self.skipped
    }

    /// Counts skipped payloads.
    pub fn add_skipped(&mut self, n: u64) {
        self.skipped = self.skipped.saturating_add(n);
    }

    /// The sort column and direction.
    pub fn sort(&self) -> (ResultColumn, SortDir) {
        self.sort
    }

    /// True if `f` is on.
    pub fn is_on(&self, f: ResultFilter) -> bool {
        self.filters.contains(&FilterKey::of(f))
    }

    /// True if any filter is on.
    pub fn filtered(&self) -> bool {
        !self.filters.is_empty()
    }

    /// The row shown at `pos`.
    pub fn row(&self, pos: usize) -> Option<&AttackResult> {
        self.view
            .get(pos)
            .and_then(|&i| self.rows.get(i))
            .map(Arc::as_ref)
    }

    /// Position of the selected row in the view.
    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// The selected row.
    pub fn selected_row(&self) -> Option<&AttackResult> {
        self.selected.and_then(|p| self.row(p))
    }

    /// First row on screen.
    pub fn offset(&self) -> usize {
        self.offset
    }

    /// Adds `result` at its sorted place; the selection stays on its row.
    /// A full table ([`MAX_ROWS`]) only counts it.
    pub fn push(&mut self, result: AttackResult) {
        let i = self.rows.len();
        if i >= MAX_ROWS {
            self.unkept = self.unkept.saturating_add(1);
            return;
        }
        for id in &result.oracle {
            self.by_payload.insert(id.clone(), i);
        }
        if result.baseline {
            self.baseline = Some(i);
        } else {
            self.dist.push(&sample(&result));
        }
        if let Some(h) = result.history_id {
            self.by_history.insert(h, i);
        }
        for (g, hit) in result.matched_grep.iter().enumerate() {
            if self.grep_hits.len() <= g {
                self.grep_hits.resize(g + 1, 0);
            }
            if let Some(n) = self.grep_hits.get_mut(g) {
                *n += usize::from(*hit);
            }
        }
        self.rows.push(Arc::new(result));
        self.hits.push(Hits::default());
        self.outliers.push(OutlierFlags::default());
        self.canary.push(false);
        self.fresh.push(i);
        self.claim_early(i);
        self.insert_row(i);
    }

    /// Puts row `i` at its sorted place, if it passes.
    fn insert_row(&mut self, i: usize) {
        let lens = self.lens();
        if !lens.passes(i) {
            return;
        }
        let pos = self.view.partition_point(|&j| lens.cmp(j, i).is_le());
        self.view.insert(pos, i);
        if self.auto {
            // The automatic choice is the top row, whichever it is now.
            self.selected = Some(0);
        } else if let Some(sel) = self.selected.as_mut() {
            if pos <= *sel {
                *sel += 1;
            }
        }
    }

    /// Selects the top row as the automatic choice (`ritual.md` §8): it
    /// follows the top of the sort until the user moves the selection.
    pub fn select_top(&mut self, page: usize) {
        self.select(0, page);
        self.auto = self.selected.is_some();
    }

    /// True while the selection is the automatic top-row one.
    #[cfg(test)]
    pub fn auto_selected(&self) -> bool {
        self.auto
    }

    /// Selects view position `pos` (clamped); `page` rows are visible.
    pub fn select(&mut self, pos: usize, page: usize) {
        self.auto = false;
        if self.view.is_empty() {
            self.selected = None;
            return;
        }
        let pos = pos.min(self.view.len() - 1);
        self.selected = Some(pos);
        self.reveal(page);
    }

    /// Moves the selection by `delta` rows (none selected: the first).
    pub fn step(&mut self, delta: i64, page: usize) {
        let next = match self.selected {
            None => 0,
            Some(p) => {
                let p = i64::try_from(p).unwrap_or(i64::MAX);
                usize::try_from(p.saturating_add(delta).max(0)).unwrap_or(0)
            }
        };
        self.select(next, page);
    }

    /// Scrolls by `delta` rows without moving the selection.
    pub fn scroll(&mut self, delta: i64, page: usize) {
        self.page = page.max(1);
        let max = self.view.len().saturating_sub(self.page);
        let off = i64::try_from(self.offset)
            .unwrap_or(0)
            .saturating_add(delta);
        self.offset = usize::try_from(off.max(0)).unwrap_or(0).min(max);
    }

    /// Keeps the selection inside a window of `page` rows.
    pub fn reveal(&mut self, page: usize) {
        let page = page.max(1);
        self.page = page;
        if let Some(sel) = self.selected {
            if sel < self.offset {
                self.offset = sel;
            } else if sel >= self.offset + page {
                self.offset = sel + 1 - page;
            }
        }
        let max = self.view.len().saturating_sub(page);
        self.offset = self.offset.min(max);
    }

    /// True while the operator has neither moved the selection nor changed
    /// the sort since the start (the selection is none or the automatic one).
    pub fn untouched(&self) -> bool {
        (self.auto || self.selected.is_none()) && !self.sort_touched
    }

    /// Selects the first outlier in view order (the end of a run, U2);
    /// false if there is none. Never re-sorts.
    pub fn select_first_outlier(&mut self, page: usize) -> bool {
        let first = (0..self.view.len()).find(|&p| !self.outlier_at(p).is_empty());
        match first {
            Some(pos) => {
                self.select(pos, page);
                true
            }
            None => false,
        }
    }

    /// Sorts by `column`; the same column again reverses.
    pub fn sort_by(&mut self, column: ResultColumn) {
        self.sort_touched = true;
        let dir = if self.sort.0 == column {
            match self.sort.1 {
                SortDir::Asc => SortDir::Desc,
                SortDir::Desc => SortDir::Asc,
            }
        } else {
            default_dir(column)
        };
        self.sort = (column, dir);
        self.rebuild();
    }

    /// Sorts by the next column.
    pub fn sort_next(&mut self) {
        self.sort_touched = true;
        let next = self.sort.0.next();
        self.sort = (next, default_dir(next));
        self.rebuild();
    }

    /// Reverses the sort.
    pub fn reverse(&mut self) {
        self.sort_by(self.sort.0);
    }

    /// Toggles filter `f`.
    pub fn toggle(&mut self, f: ResultFilter) {
        let k = FilterKey::of(f);
        if !self.filters.remove(&k) {
            self.filters.insert(k);
        }
        self.rebuild();
    }

    /// Turns every filter off.
    pub fn clear_filters(&mut self) {
        self.filters.clear();
        self.rebuild();
    }

    fn lens(&self) -> Lens<'_> {
        Lens {
            rows: &self.rows,
            hits: &self.hits,
            canary: &self.canary,
            outliers: &self.outliers,
            shapes: &self.shapes,
            filters: &self.filters,
            sort: self.sort,
            pick: self.pick,
            picked: picked(self.pick, &self.shapes),
        }
    }

    /// Recomputes the view after a sort, filter or pick change, keeping
    /// the selected row selected if it is still shown. A large table only
    /// notes that it has to ([`Results::take_job`]).
    fn rebuild(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        if self.rows.len() > INLINE_ROWS {
            self.stale = true;
            self.unordered = true;
            return;
        }
        self.unordered = false;
        let view = self.lens().order();
        self.show(view, true);
    }

    /// Recomputes the view because the rows changed, not because the user
    /// asked for another order: the table does not move under the user. A
    /// large table waits for the next job, and a job already out still
    /// counts.
    fn refresh(&mut self) {
        if self.rows.len() > INLINE_ROWS {
            self.stale = true;
            return;
        }
        let view = self.lens().order();
        self.show(view, false);
    }

    /// Takes `view` as the rows shown. `asked`: the user changed the sort,
    /// a filter or the pick, so the selected row is brought back on screen
    /// and a row no longer listed is not selected. Otherwise the scroll
    /// position stays, and a selected row that left the list hands the
    /// selection to the row in its place.
    fn show(&mut self, view: Vec<usize>, asked: bool) {
        let old = self.selected;
        let keep = old.and_then(|p| self.view.get(p).copied());
        let last = view.len().checked_sub(1);
        self.selected = if self.auto && last.is_some() {
            Some(0)
        } else {
            keep.and_then(|k| view.iter().position(|&i| i == k))
                .or_else(|| old.filter(|_| !asked).zip(last).map(|(p, l)| p.min(l)))
        };
        self.auto &= self.selected.is_some();
        self.view = view;
        self.offset = if asked {
            self.selected.unwrap_or(0).min(self.offset)
        } else {
            self.offset.min(self.view.len().saturating_sub(self.page))
        };
    }

    /// The work a large table waits for, one job at a time; its answer
    /// goes to [`Results::land`].
    pub fn take_job(&mut self) -> Option<TableJob> {
        if !self.stale || self.job.is_some() {
            return None;
        }
        self.stale = false;
        self.job = Some((self.epoch, self.rows.len()));
        Some(TableJob {
            rows: self.rows.clone(),
            hits: self.hits.clone(),
            canary: self.canary.clone(),
            outliers: self.outliers.clone(),
            filters: self.filters.clone(),
            sort: self.sort,
            pick: self.pick,
        })
    }

    /// Takes a job's answer: the shapes always, the order unless the sort,
    /// a filter or the pick changed since (the next job brings that one).
    /// Rows that arrived meanwhile are inserted.
    pub fn land(&mut self, mut order: Vec<usize>, shapes: Shapes) {
        let Some((epoch, known)) = self.job.take() else {
            return;
        };
        self.shapes = shapes;
        if epoch != self.epoch {
            self.stale = true;
            return;
        }
        // The rows the job did not know come first, then the selection: it
        // may stand on one of them.
        let lens = self.lens();
        for i in known..self.rows.len() {
            if lens.passes(i) {
                let pos = order.partition_point(|&j| lens.cmp(j, i).is_le());
                order.insert(pos, i);
            }
        }
        let asked = std::mem::take(&mut self.unordered);
        self.show(order, asked);
        if std::mem::take(&mut self.lead) {
            self.lead_pick(self.page);
        }
    }

    /// Selects the pick's first row unless a payload row is selected; while
    /// a large table is being ordered, once the order lands.
    pub fn lead_pick(&mut self, page: usize) {
        if self.unordered {
            self.page = page.max(1);
            self.lead = true;
        } else if self.selected_row().is_none_or(|r| r.baseline) {
            self.select_first(page);
        } else {
            self.reveal(page);
        }
    }

    /// True while a large table is being ordered off the UI thread.
    pub fn busy(&self) -> bool {
        self.unordered
    }

    /// The kinds of answer so far, the odd ones first.
    pub fn shapes(&self) -> &[Shape] {
        &self.shapes.list
    }

    /// What the table lists.
    pub fn pick(&self) -> Pick {
        self.pick
    }

    /// Lists only `pick`'s rows.
    pub fn set_pick(&mut self, pick: Pick) {
        if self.pick != pick {
            self.pick = pick;
            self.rebuild();
        }
    }

    /// Selects the first payload row shown (the baseline when alone).
    pub fn select_first(&mut self, page: usize) {
        let pos = usize::from(self.row(0).is_some_and(|r| r.baseline) && self.view.len() > 1);
        self.select(pos, page);
    }

    /// The picked kind of answer, as it has grown since.
    pub fn picked_shape(&self) -> Option<&Shape> {
        picked(self.pick, &self.shapes).and_then(|i| self.shapes.list.get(i))
    }

    /// The grep-match patterns of the run whose rows these are.
    pub fn checks(&self) -> Option<&[String]> {
        self.checks.as_deref()
    }

    /// Notes the grep-match patterns the run was started with.
    pub fn set_checks(&mut self, patterns: Vec<String>) {
        self.checks = Some(patterns);
    }

    /// Rows whose payload came back, or with a Canary hit.
    pub fn signal_count(&self) -> usize {
        self.signal_rows
    }

    /// Rows with Oracle interactions.
    pub fn hit_count(&self) -> usize {
        self.hit_rows
    }

    fn count_signals(&mut self) {
        self.signal_rows = self
            .rows
            .iter()
            .enumerate()
            .filter(|(i, r)| {
                !r.baseline && (r.reflected.any() || self.canary.get(*i).copied().unwrap_or(false))
            })
            .count();
    }

    /// Rows grep-match rule `g` hit.
    pub fn grep_count(&self, g: usize) -> usize {
        self.grep_hits.get(g).copied().unwrap_or(0)
    }

    /// Times above this many milliseconds are odd (once there are enough
    /// rows to say so).
    pub fn slow_over(&self) -> Option<u64> {
        self.summary.time_limit()
    }

    /// Counts the early hits of row `i`'s payloads.
    fn claim_early(&mut self, i: usize) {
        let Some(row) = self.rows.get(i) else {
            return;
        };
        let mine = self.early.take(&row.oracle);
        for (payload, seq, kind) in mine {
            if self.seen.insert(seq) {
                if let Some(h) = self.hits.get_mut(i) {
                    self.hit_rows += usize::from(h.is_empty());
                    h.add(kind);
                    self.hit_payloads.insert(payload);
                }
            }
        }
    }
}

/// What the outlier rule reads of a result.
fn sample(r: &AttackResult) -> Sample {
    Sample {
        outcome: r.status,
        length: r.length.map(|n| n as u64),
        time_ms: r.time_ms,
    }
}

/// The `◆` column's sort key: a Canary hit counts more than a reflection.
fn signal(r: &AttackResult, canary: bool) -> u8 {
    u8::from(canary) * 2 + u8::from(r.reflected.any())
}

/// The direction a column sorts in first: numbers that matter most when
/// large (length, time, matches) descend.
fn default_dir(c: ResultColumn) -> SortDir {
    match c {
        ResultColumn::Length
        | ResultColumn::Time
        | ResultColumn::Matched
        | ResultColumn::Interactions
        | ResultColumn::Words
        | ResultColumn::Lines
        | ResultColumn::Diff
        | ResultColumn::Signal => SortDir::Desc,
        _ => SortDir::Asc,
    }
}

/// Orders two rows by `sort`; ties by request number (always ascending),
/// so the order is total and stable for binary insertion. The baseline
/// comes first in every sort.
fn compare(
    a: &AttackResult,
    a_x: Extra,
    b: &AttackResult,
    b_x: Extra,
    sort: (ResultColumn, SortDir),
) -> Ordering {
    match (a.baseline, b.baseline) {
        (true, false) => return Ordering::Less,
        (false, true) => return Ordering::Greater,
        _ => {}
    }
    let (a_hits, b_hits) = (a_x.hits, b_x.hits);
    let (col, dir) = sort;
    let primary = match col {
        ResultColumn::Index => a.index.cmp(&b.index),
        ResultColumn::Payload => a.payloads.cmp(&b.payloads),
        ResultColumn::Status => a.status.cmp(&b.status),
        ResultColumn::Length => a.length.cmp(&b.length),
        ResultColumn::Time => a.time_ms.cmp(&b.time_ms),
        ResultColumn::Error => a.error.cmp(&b.error).then_with(|| {
            let why = |r: &AttackResult| r.held.as_ref().map(|h| h.reason);
            why(a).cmp(&why(b))
        }),
        ResultColumn::Matched => matches(a).cmp(&matches(b)),
        ResultColumn::Extract => a.extracted.cmp(&b.extracted),
        ResultColumn::Interactions => a_hits.count.cmp(&b_hits.count),
        ResultColumn::Words => words(a).cmp(&words(b)),
        ResultColumn::Lines => lines(a).cmp(&lines(b)),
        ResultColumn::Diff => a
            .diff
            .map(|d| d.distance())
            .cmp(&b.diff.map(|d| d.distance())),
        ResultColumn::Signal => signal(a, a_x.canary).cmp(&signal(b, b_x.canary)),
    };
    let primary = match dir {
        SortDir::Asc => primary,
        SortDir::Desc => primary.reverse(),
    };
    primary.then(a.index.cmp(&b.index))
}

/// The body's word count, if the row has a response.
pub fn words(r: &AttackResult) -> Option<u64> {
    r.metrics.map(|m| m.words)
}

/// The body's line count, if the row has a response.
pub fn lines(r: &AttackResult) -> Option<u64> {
    r.metrics.map(|m| m.lines)
}

/// Grep rules a row matched.
pub fn matches(r: &AttackResult) -> usize {
    r.matched_grep.iter().filter(|m| **m).count()
}

/// A payload for display through the editor's escape model (QA-2418):
/// printable UTF-8 as itself, control and non-UTF-8 bytes as `\xNN`, bidi
/// and invisible characters as `\u{…}`, so every byte of a raw-byte Cast
/// reads differently; at most `max` chars, `…` when cut (payloads can be
/// 4 KiB, and no more than is shown is looked at).
pub fn payload_text(p: &[u8], max: usize) -> String {
    escape_display(p, max)
}

/// The payload column: each set's payload, ` · ` between them.
pub fn payloads_text(r: &AttackResult, max: usize) -> String {
    let parts: Vec<String> = r.payloads.iter().map(|p| payload_text(p, max)).collect();
    parts.join(" · ")
}

/// [`payload_text`] keeping the end: the last `max` chars of the escaped
/// form (at most `4 × max` bytes looked at).
pub fn payload_tail(p: &[u8], max: usize) -> String {
    let from = p.len().saturating_sub(max.saturating_mul(4));
    let cut = p.get(from..).unwrap_or(p);
    let text = escape_display(cut, usize::MAX);
    let skip = text.chars().count().saturating_sub(max);
    text.chars().skip(skip).collect()
}

/// The payload column of an Oracle attack, cut from the left to
/// `cells` (`…k612.oast.test`): an interactsh payload starts with the
/// client's correlation id, the same on every row, so the tail is what
/// tells rows apart (`ritual.md` §8.1).
pub fn payloads_tail_text(r: &AttackResult, cells: u16) -> String {
    let max = usize::from(cells) + 1;
    let parts: Vec<String> = r.payloads.iter().map(|p| payload_tail(p, max)).collect();
    crate::ui::ellipsize_left(&parts.join(" · "), cells)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(index: u64, status: Option<u16>, length: usize) -> AttackResult {
        AttackResult {
            index,
            position: Some(0),
            payloads: vec![format!("p{index}").into_bytes()],
            status,
            length: Some(length),
            time_ms: Some(index * 3),
            error: status.is_none().then(|| "refused".to_owned()),
            timed_out: false,
            matched_grep: vec![index.is_multiple_of(2)],
            extracted: vec![],
            history_id: None,
            redirects: 0,
            retries: 0,
            oracle: vec![],
            ..AttackResult::new(index)
        }
    }

    fn indexes(r: &Results) -> Vec<u64> {
        (0..r.shown())
            .filter_map(|p| r.row(p))
            .map(|x| x.index)
            .collect()
    }

    #[test]
    fn out_of_order_arrivals_insert_sorted_and_selection_follows() {
        let mut r = Results::default();
        for i in [3, 1, 4] {
            r.push(result(i, Some(200), 10));
        }
        r.select(1, 10); // index 3
        r.push(result(0, Some(200), 10));
        r.push(result(2, Some(200), 10));
        assert_eq!(indexes(&r), [0, 1, 2, 3, 4]);
        assert_eq!(r.selected_row().map(|x| x.index), Some(3));
    }

    /// Review request 11: the automatic selection is the top row of the
    /// current sort, not the first row to arrive, until the user moves.
    #[test]
    fn auto_selection_stays_on_the_top_row_until_the_user_moves() {
        let mut r = Results::default();
        r.push(result(4, Some(200), 10));
        r.select_top(10);
        r.push(result(1, Some(200), 10));
        r.push(result(0, Some(200), 10));
        assert_eq!(r.selected(), Some(0));
        assert_eq!(r.selected_row().map(|x| x.index), Some(0));
        // A new sort (descending request number): still the top row.
        r.reverse();
        assert_eq!(r.selected_row().map(|x| x.index), Some(4));
        assert!(r.auto_selected());
        // The user moves: the selection follows its row from now on.
        r.step(1, 10);
        assert!(!r.auto_selected());
        let picked = r.selected_row().map(|x| x.index);
        r.push(result(9, Some(200), 10));
        assert_eq!(r.selected_row().map(|x| x.index), picked);
        // A new attack forgets it.
        r.clear();
        assert!(!r.auto_selected());
    }

    /// A row that is not odd for its time.
    fn flat(index: u64, status: Option<u16>, length: usize) -> AttackResult {
        AttackResult {
            time_ms: Some(5),
            ..result(index, status, length)
        }
    }

    /// Runs the job a large table waits for.
    fn settle_large(r: &mut Results) {
        while let Some(job) = r.take_job() {
            let (order, shapes) = job.run();
            r.land(order, shapes);
        }
    }

    fn large() -> Results {
        let mut r = Results::default();
        for i in 0..=INLINE_ROWS as u64 {
            r.push(flat(i, Some(200), 10));
        }
        r.settle_rows();
        settle_large(&mut r);
        r
    }

    /// The table does not jump back while rows arrive and the user scrolls:
    /// over the inline limit when a job lands, below it with a kind picked.
    #[test]
    fn arriving_rows_do_not_move_a_scrolled_table() {
        let mut r = large();
        r.select_top(10);
        r.scroll(100, 10);
        r.push(flat(9_000, Some(200), 10));
        r.settle_rows();
        settle_large(&mut r);
        assert_eq!((r.offset(), r.selected()), (100, Some(0)));

        let mut r = Results::default();
        for i in 0..60 {
            r.push(flat(i, Some(200), 10));
        }
        r.settle_rows();
        r.set_pick(Pick::Shape(r.shapes()[0]));
        r.lead_pick(10);
        r.scroll(20, 10);
        r.push(flat(60, Some(200), 10));
        r.settle_rows();
        assert_eq!((r.offset(), r.selected()), (20, Some(0)));
        // A sort is the user's: the selected row comes back on screen.
        r.sort_by(ResultColumn::Index);
        r.reveal(10);
        assert_eq!(r.selected_row().map(|x| x.index), Some(0));
    }

    /// A row newer than the job that lands stays selected.
    #[test]
    fn a_landing_order_keeps_a_newer_selected_row() {
        let mut r = large();
        r.settle_rows();
        let job = r.take_job().unwrap_or_else(|| panic!("no job"));
        r.push(flat(9_000, Some(200), 10));
        r.select(usize::MAX, 10);
        assert_eq!(r.selected_row().map(|x| x.index), Some(9_000));
        let offset = r.offset();
        let (order, shapes) = job.run();
        r.land(order, shapes);
        assert_eq!(r.selected_row().map(|x| x.index), Some(9_000));
        assert_eq!(r.offset(), offset);
        assert!(!r.auto_selected());
    }

    /// The pick's first row is selected when its order lands, not taken
    /// from the order before it.
    #[test]
    fn a_pick_on_a_large_table_leads_to_its_first_row() {
        let mut r = large();
        r.push(flat(9_000, Some(500), 900));
        r.settle_rows();
        settle_large(&mut r);
        r.select(3, 10);
        let odd = *r
            .shapes()
            .iter()
            .find(|s| s.rows == 1)
            .unwrap_or_else(|| panic!("{:?}", r.shapes()));
        r.set_pick(Pick::Shape(odd));
        r.lead_pick(10);
        assert!(r.busy());
        settle_large(&mut r);
        assert_eq!(indexes(&r), [9_000]);
        assert_eq!(r.selected(), Some(0));
    }

    /// A kind picked while there were too few rows to call it odd keeps its
    /// rows when it turns odd.
    #[test]
    fn a_picked_kind_keeps_its_rows_when_it_turns_odd() {
        let mut r = Results::default();
        r.push(flat(0, Some(500), 301));
        r.push(flat(1, Some(401), 187));
        r.settle_rows();
        let is_500 = |s: &Shape| {
            matches!(s.kind, shapes::ShapeKind::Answer { outcome, .. }
                if outcome == shapes::Outcome::Status(500))
        };
        let picked = r.shapes().iter().copied().find(is_500);
        let picked = picked.unwrap_or_else(|| panic!("{:?}", r.shapes()));
        assert!(!picked.odd);
        r.set_pick(Pick::Shape(picked));
        for i in 2..12 {
            r.push(flat(i, Some(401), 187));
        }
        r.settle_rows();
        assert!(r.picked_shape().is_some_and(|s| s.odd), "{:?}", r.shapes());
        assert_eq!(indexes(&r), [0]);
    }

    #[test]
    fn sort_and_filters_rebuild_the_view() {
        let mut r = Results::default();
        r.push(result(0, Some(200), 5));
        r.push(result(1, Some(404), 50));
        r.push(result(2, None, 0));
        r.push(result(3, Some(500), 7));
        r.sort_by(ResultColumn::Length);
        assert_eq!(indexes(&r), [1, 3, 0, 2], "length descends first");
        r.reverse();
        assert_eq!(indexes(&r), [2, 0, 3, 1]);
        r.sort_by(ResultColumn::Index);
        r.toggle(ResultFilter::Status(StatusClass::ClientError));
        r.toggle(ResultFilter::Errors);
        assert_eq!(indexes(&r), [1, 2], "status chips are OR'ed");
        r.toggle(ResultFilter::Matched);
        assert_eq!(indexes(&r), [2], "match is AND'ed");
        r.push(result(4, Some(403), 1));
        assert_eq!(indexes(&r), [2, 4], "new rows are filtered too");
        r.clear_filters();
        assert_eq!(r.shown(), 5);
    }

    #[test]
    fn selection_and_scrolling_are_clamped() {
        let mut r = Results::default();
        r.step(1, 3);
        assert_eq!(r.selected(), None, "empty: nothing to select");
        for i in 0..10 {
            r.push(result(i, Some(200), 1));
        }
        r.step(1, 3);
        assert_eq!(r.selected(), Some(0));
        r.step(100, 3);
        assert_eq!(r.selected(), Some(9));
        assert_eq!(r.offset(), 7);
        r.step(-100, 3);
        assert_eq!((r.selected(), r.offset()), (Some(0), 0));
        r.scroll(100, 3);
        assert_eq!(r.offset(), 7);
    }

    #[test]
    fn a_full_table_counts_instead_of_growing() {
        let filler = Arc::new(result(0, Some(200), 1));
        let mut r = Results {
            rows: vec![filler; MAX_ROWS - 1],
            ..Results::default()
        };
        r.rebuild();
        r.push(result(1, Some(200), 1));
        r.push(result(2, Some(200), 1));
        r.push(result(3, Some(200), 1));
        assert_eq!(r.total(), MAX_ROWS);
        assert_eq!(r.unkept(), 2);
        r.clear();
        assert_eq!((r.total(), r.unkept()), (0, 0));
    }

    #[test]
    fn hostile_payloads_are_cleaned_and_capped() {
        let p = b"\x1b[31mred\x07\xe2\x80\xaeevil".to_vec();
        let t = payload_text(&p, 64);
        assert!(!t.contains('\u{1b}') && !t.contains('\u{202e}') && !t.contains('\u{7}'));
        let long = vec![b'a'; 5000];
        assert_eq!(payload_text(&long, 10), format!("{}…", "a".repeat(10)));
    }

    /// QA-2418: raw bytes read as `\xNN` (each row of a byte Cast is told
    /// apart), a non-UTF-8 wordlist line as `caf\xe9`, not U+FFFD.
    #[test]
    fn qa_payload_bytes_are_escaped_one_to_one() {
        assert_eq!(payload_text(b"\x0a", 16), r"\x0a");
        assert_eq!(payload_text(b"\x7f", 16), r"\x7f");
        assert_eq!(payload_text(b"\xff", 16), r"\xff");
        assert_ne!(payload_text(b"\x01", 16), payload_text(b"\x02", 16));
        assert_eq!(payload_text(b"caf\xe9", 16), r"caf\xe9");
        assert_eq!(payload_text("café".as_bytes(), 16), "café");
        assert_eq!(payload_tail(b"abc\x00", 4), r"\x00");
        assert!(!payload_text(b"\xe2\x80\xae", 16).contains('\u{202e}'));
    }
}
