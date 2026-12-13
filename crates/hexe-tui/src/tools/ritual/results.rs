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
//! **Oracle correlation (K6).** A row's Oracle payload ids
//! ([`AttackResult::oracle`]) index it in a map; an interaction for
//! one of them adds to the row's [`Hits`]. Every hit is counted once by its
//! store arrival number, so a live notice and a store recount (after a
//! flood, or when the attack ends) never count it twice. A hit that arrives
//! before its row (the server can be polled while the response is still
//! on its way) waits in a small bounded buffer.

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use hexe_core::canary::{CanaryEngine, HitCursor};
use hexe_core::history::HistoryId;
use hexe_core::oast::{InteractionKind, OastSeq, PayloadId};
use hexe_core::ritual::metrics::{Distribution, OutlierFlags, Sample};
use hexe_core::ritual::AttackResult;

use crate::scry::marks::{Marks, Slot, Toggle};

use super::actions::{ResultColumn, ResultFilter};
use crate::tools::proxy::actions::StatusClass;
use hexe_core::transmuter::selection::escape_display;

/// Most rows one attack's table keeps (each row holds its payloads and
/// grep values; insertion into a sorted view is linear in its length).
pub const MAX_ROWS: usize = 200_000;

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

/// Sort direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SortDir {
    /// Smallest first.
    Asc,
    /// Largest first.
    Desc,
}

/// The results of one attack and how they are shown.
#[derive(Debug, Clone)]
pub struct Results {
    rows: Vec<AttackResult>,
    view: Vec<usize>,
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
        if (first && self.is_on(ResultFilter::Interactions))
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
            self.rebuild();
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
        self.baseline.and_then(|i| self.rows.get(i))
    }

    /// Rows with any outlier flag (as of the last settle).
    pub fn outlier_count(&self) -> usize {
        self.outlier_count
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
            .filter_map(|&i| self.rows.get(i))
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
        if changed && self.is_on(ResultFilter::Outliers) {
            self.rebuild();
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
        if changed && (self.is_on(ResultFilter::Reflected) || self.sort.0 == ResultColumn::Signal) {
            self.rebuild();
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
        self.view.get(pos).and_then(|&i| self.rows.get(i))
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
        self.rows.push(result);
        self.hits.push(Hits::default());
        self.outliers.push(OutlierFlags::default());
        self.canary.push(false);
        self.fresh.push(i);
        self.claim_early(i);
        let passes = self.rows.get(i).is_some_and(|r| self.passes_at(r, i));
        if !passes {
            return;
        }
        let (rows, sort) = (&self.rows, self.sort);
        let Some(new) = rows.get(i) else {
            return;
        };
        let pos = self.view.partition_point(|&j| {
            rows.get(j)
                .is_some_and(|r| compare(r, self.extra(j), new, self.extra(i), sort).is_le())
        });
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
        let max = self.view.len().saturating_sub(page.max(1));
        let off = i64::try_from(self.offset)
            .unwrap_or(0)
            .saturating_add(delta);
        self.offset = usize::try_from(off.max(0)).unwrap_or(0).min(max);
    }

    /// Keeps the selection inside a window of `page` rows.
    pub fn reveal(&mut self, page: usize) {
        let page = page.max(1);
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

    /// Recomputes the view after a sort or filter change, keeping the
    /// selected row selected if it is still shown.
    fn rebuild(&mut self) {
        let keep = self.selected.and_then(|p| self.view.get(p).copied());
        let mut view: Vec<usize> = (0..self.rows.len())
            .filter(|&i| self.rows.get(i).is_some_and(|r| self.passes_at(r, i)))
            .collect();
        let (rows, sort) = (&self.rows, self.sort);
        view.sort_by(|&a, &b| match (rows.get(a), rows.get(b)) {
            (Some(x), Some(y)) => compare(x, self.extra(a), y, self.extra(b), sort),
            _ => Ordering::Equal,
        });
        self.selected = if self.auto && !view.is_empty() {
            Some(0)
        } else {
            keep.and_then(|k| view.iter().position(|&i| i == k))
        };
        self.auto &= self.selected.is_some();
        self.view = view;
        self.offset = self.selected.unwrap_or(0).min(self.offset);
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
                    h.add(kind);
                    self.hit_payloads.insert(payload);
                }
            }
        }
    }

    fn extra(&self, i: usize) -> Extra {
        Extra {
            hits: self.hits.get(i).copied().unwrap_or_default(),
            canary: self.canary.get(i).copied().unwrap_or(false),
        }
    }

    /// Whether row `i` (`r`) passes the filters. The baseline always does:
    /// it is the reference the others are read against.
    fn passes_at(&self, r: &AttackResult, i: usize) -> bool {
        if r.baseline {
            return true;
        }
        let ors: Vec<ResultFilter> = self
            .filters
            .iter()
            .map(|k| k.filter())
            .filter(|f| !f.is_and())
            .collect();
        let class_ok = ors.is_empty()
            || ors.iter().any(|f| match f {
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
        ResultColumn::Error => a.error.cmp(&b.error),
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
        let mut r = Results {
            rows: vec![result(0, Some(200), 1); MAX_ROWS - 1],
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
