//! The Interactions table's model: the newest [`CAP`] matching rows in
//! arrival order, the kind and payload filters, selection, follow mode and
//! the "N new" badge (`oracle.md` §3.3–§3.5, the rules of
//! `proxy-history.md` §6).
//!
//! Rows are loaded with one query (newest first, reversed) whenever the
//! filter changes and then kept current from `OastInteraction` notices.
//! While a query is in flight, live rows are buffered and merged by arrival
//! number when the page lands, so a hit is never shown twice or lost. The
//! totals come from `count_oast`, then follow the notices.
//!
//! The selection is a row (its [`OastSeq`]), not a position. New rows never
//! move it. Follow pins the viewport to the newest row; once the next row
//! would push the selected one out of view, follow stops and new rows count
//! towards the badge instead.

use std::collections::VecDeque;

use hexe_core::oast::{InteractionKind, InteractionSummary, OastQuery, OastSeq, PayloadId};

use super::api::OracleApi;
use crate::engine::RequestId;

/// Most rows held (the newest ones).
pub const CAP: usize = 5000;

/// Kinds in chip order.
pub const KINDS: [InteractionKind; 3] = [
    InteractionKind::Dns,
    InteractionKind::Http,
    InteractionKind::Smtp,
];

/// The kind and payload filters.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    /// Kinds switched on (none on = every kind).
    pub kinds: Vec<InteractionKind>,
    /// Only this payload.
    pub payload: Option<PayloadId>,
}

impl Filter {
    /// Whether any filter is on.
    pub fn active(&self) -> bool {
        !self.kinds.is_empty() || self.payload.is_some()
    }

    /// Whether `kind`'s chip is on.
    pub fn has_kind(&self, kind: InteractionKind) -> bool {
        self.kinds.contains(&kind)
    }

    /// Whether `row` passes.
    pub fn matches(&self, row: &InteractionSummary) -> bool {
        (self.kinds.is_empty() || self.kinds.contains(&row.kind))
            && self.payload.as_ref().is_none_or(|p| *p == row.payload_id)
    }

    /// The store query for the newest page: one kind goes to the store,
    /// two are filtered here.
    fn query(&self) -> OastQuery {
        let mut q = OastQuery::all();
        q.payload = self.payload.clone();
        if let [one] = self.kinds.as_slice() {
            q.kind = Some(*one);
        }
        q.newest_first = true;
        q.limit = CAP;
        q
    }

    /// The count queries whose sum is the matched number.
    fn counts(&self) -> Vec<OastQuery> {
        let base = OastQuery {
            payload: self.payload.clone(),
            ..OastQuery::all()
        };
        if self.kinds.is_empty() {
            return vec![base];
        }
        self.kinds
            .iter()
            .map(|k| OastQuery {
                kind: Some(*k),
                ..base.clone()
            })
            .collect()
    }
}

/// The Interactions table.
#[derive(Debug, Clone)]
pub struct Table {
    rows: VecDeque<InteractionSummary>,
    filter: Filter,
    /// Stored interactions (unfiltered), once counted.
    total: Option<u64>,
    /// Matching interactions, once counted.
    matched: Option<u64>,
    selected: Option<OastSeq>,
    top: usize,
    view_rows: usize,
    follow: bool,
    unseen: u64,
    page: Option<RequestId>,
    /// Live rows that arrived while `page` was in flight.
    buffered: Vec<InteractionSummary>,
    counts: Vec<RequestId>,
    count_sum: u64,
    total_req: Option<RequestId>,
    error: Option<String>,
    loaded: bool,
}

impl Default for Table {
    fn default() -> Self {
        Self {
            rows: VecDeque::new(),
            filter: Filter::default(),
            total: None,
            matched: None,
            selected: None,
            top: 0,
            view_rows: 7,
            follow: true,
            unseen: 0,
            page: None,
            buffered: Vec::new(),
            counts: Vec::new(),
            count_sum: 0,
            total_req: None,
            error: None,
            loaded: false,
        }
    }
}

impl Table {
    /// The loaded rows, oldest first.
    pub fn rows(&self) -> &VecDeque<InteractionSummary> {
        &self.rows
    }

    /// The filters.
    pub fn filter(&self) -> &Filter {
        &self.filter
    }

    /// Stored interactions, once known.
    pub fn total(&self) -> Option<u64> {
        self.total
    }

    /// Matching interactions, once known.
    pub fn matched(&self) -> Option<u64> {
        self.matched
    }

    /// The selected row's arrival number.
    pub fn selected(&self) -> Option<OastSeq> {
        self.selected
    }

    /// The selected row's position, if it is loaded.
    pub fn selected_index(&self) -> Option<usize> {
        let s = self.selected?;
        self.rows.iter().position(|r| r.seq == s)
    }

    /// The selected row.
    pub fn selected_row(&self) -> Option<&InteractionSummary> {
        self.rows.get(self.selected_index()?)
    }

    /// First row shown.
    pub fn top(&self) -> usize {
        self.top
    }

    /// Whether the viewport follows new rows.
    #[cfg(test)]
    pub fn follow(&self) -> bool {
        self.follow
    }

    /// Rows that arrived out of view (the badge).
    pub fn unseen(&self) -> u64 {
        self.unseen
    }

    /// Whether the first page has landed.
    pub fn loaded(&self) -> bool {
        self.loaded
    }

    /// The last query error.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Rows that fit the pane (from the last frame).
    pub fn view_rows(&self) -> usize {
        self.view_rows
    }

    fn max_top(&self) -> usize {
        self.rows.len().saturating_sub(self.view_rows.max(1))
    }

    /// Asks for the totals and the newest page under the current filter.
    pub fn requery(&mut self, api: Option<&dyn OracleApi>) {
        let Some(api) = api else {
            return;
        };
        self.page = Some(api.query(self.filter.query()));
        self.buffered.clear();
        self.counts = self
            .filter
            .counts()
            .into_iter()
            .map(|q| api.count(q))
            .collect();
        self.count_sum = 0;
        self.total_req = Some(api.count(OastQuery::all()));
    }

    /// A page answer; false if it was not ours.
    pub fn on_page(
        &mut self,
        request: RequestId,
        result: &Result<Vec<InteractionSummary>, String>,
    ) -> bool {
        if self.page != Some(request) {
            return false;
        }
        self.page = None;
        match result {
            Ok(rows) => {
                self.error = None;
                let mut list: Vec<InteractionSummary> = rows
                    .iter()
                    .filter(|r| self.filter.matches(r))
                    .cloned()
                    .collect();
                list.reverse();
                let last = list.last().map(|r| r.seq);
                for live in self.buffered.drain(..) {
                    if last.is_none_or(|l| live.seq > l) && self.filter.matches(&live) {
                        list.push(live);
                    }
                }
                self.rows = list.into();
                while self.rows.len() > CAP {
                    self.rows.pop_front();
                }
                self.loaded = true;
                if self.selected_index().is_none() {
                    self.selected = None;
                }
                self.unseen = 0;
                if self.follow || self.selected.is_none() {
                    self.follow = true;
                    self.top = self.max_top();
                } else {
                    self.scroll_into_view();
                }
                if self.counts.is_empty() && self.rows.len() < CAP {
                    // Every match is loaded: the count is exact.
                    self.matched = Some(self.rows.len() as u64);
                }
            }
            Err(e) => {
                self.error = Some(e.clone());
                self.loaded = true;
            }
        }
        true
    }

    /// A count answer; false if it was not ours.
    pub fn on_count(&mut self, request: RequestId, result: &Result<u64, String>) -> bool {
        if self.total_req == Some(request) {
            self.total_req = None;
            if let Ok(n) = result {
                self.total = Some(*n);
            }
            return true;
        }
        let Some(i) = self.counts.iter().position(|r| *r == request) else {
            return false;
        };
        self.counts.remove(i);
        match result {
            Ok(n) => self.count_sum = self.count_sum.saturating_add(*n),
            Err(e) => self.error = Some(e.clone()),
        }
        if self.counts.is_empty() {
            // Rows loaded since the count ran may be newer than it.
            self.matched = Some(self.count_sum.max(self.rows.len() as u64));
        }
        true
    }

    /// A new interaction (already stored).
    pub fn on_added(&mut self, row: &InteractionSummary) {
        if self.total_req.is_none() {
            self.total = Some(self.total.unwrap_or(0).saturating_add(1));
        }
        if !self.filter.matches(row) {
            return;
        }
        if self.page.is_some() {
            // Only the newest CAP can ever show (QA K5: bounded even if
            // the page answer is slow or never comes).
            if self.buffered.len() >= CAP {
                self.buffered.remove(0);
            }
            self.buffered.push(row.clone());
            return;
        }
        if self.counts.is_empty() {
            self.matched = Some(self.matched.unwrap_or(0).saturating_add(1));
        }
        self.rows.push_back(row.clone());
        if self.rows.len() > CAP {
            self.rows.pop_front();
            self.top = self.top.saturating_sub(1);
            if self.selected_index().is_none() {
                self.selected = None;
            }
        }
        let newest = self.rows.len() - 1;
        if self.follow {
            let next_top = self.max_top();
            // The selected row must stay in view as the viewport moves.
            let keeps = self
                .selected_index()
                .is_none_or(|i| i >= next_top && i < next_top + self.view_rows.max(1));
            if keeps {
                self.top = next_top;
                return;
            }
            self.follow = false;
        }
        if newest >= self.top + self.view_rows.max(1) {
            self.unseen = self.unseen.saturating_add(1);
        }
    }

    /// Selects row `i` (clamped); follow turns on at the newest row.
    pub fn select(&mut self, i: usize) {
        if self.rows.is_empty() {
            return;
        }
        let i = i.min(self.rows.len() - 1);
        self.selected = self.rows.get(i).map(|r| r.seq);
        self.scroll_into_view();
        self.update_follow();
    }

    /// Moves the selection by `delta` rows (selects the newest first).
    pub fn move_by(&mut self, delta: i64) {
        let Some(i) = self.selected_index() else {
            if !self.rows.is_empty() {
                let i = if delta < 0 { self.rows.len() - 1 } else { 0 };
                self.select(i);
            }
            return;
        };
        let to = i64::try_from(i).unwrap_or(0).saturating_add(delta).max(0);
        self.select(usize::try_from(to).unwrap_or(0));
    }

    /// Selects the newest row and follows new ones.
    pub fn select_newest(&mut self) {
        if let Some(last) = self.rows.len().checked_sub(1) {
            self.select(last);
        }
        self.follow = true;
        self.unseen = 0;
        self.top = self.max_top();
    }

    /// Scrolls the viewport by `delta` rows without moving the selection.
    pub fn scroll_by(&mut self, delta: i32) {
        let top = i64::try_from(self.top).unwrap_or(0) + i64::from(delta);
        self.top = usize::try_from(top.max(0)).unwrap_or(0).min(self.max_top());
        if self.top >= self.max_top() {
            self.follow = true;
            self.unseen = 0;
        } else {
            self.follow = false;
        }
    }

    /// Records how many rows fit; true if that changed.
    pub fn set_view_rows(&mut self, rows: usize) -> bool {
        let rows = rows.max(1);
        if rows == self.view_rows {
            return false;
        }
        self.view_rows = rows;
        if self.follow {
            self.top = self.max_top();
        } else {
            self.top = self.top.min(self.max_top());
        }
        true
    }

    /// Toggles a kind chip and requeries; all three on means none.
    pub fn toggle_kind(&mut self, kind: InteractionKind, api: Option<&dyn OracleApi>) {
        if let Some(i) = self.filter.kinds.iter().position(|k| *k == kind) {
            self.filter.kinds.remove(i);
        } else {
            self.filter.kinds.push(kind);
            self.filter
                .kinds
                .sort_by_key(|k| KINDS.iter().position(|x| x == k));
        }
        if self.filter.kinds.len() == KINDS.len() {
            self.filter.kinds.clear();
        }
        self.refilter(api);
    }

    /// Sets (or clears) the payload filter and requeries.
    pub fn set_payload(&mut self, payload: Option<PayloadId>, api: Option<&dyn OracleApi>) {
        if self.filter.payload != payload {
            self.filter.payload = payload;
            self.refilter(api);
        }
    }

    /// Clears every filter; false if none was on.
    pub fn clear(&mut self, api: Option<&dyn OracleApi>) -> bool {
        if !self.filter.active() {
            return false;
        }
        self.filter = Filter::default();
        self.refilter(api);
        true
    }

    fn refilter(&mut self, api: Option<&dyn OracleApi>) {
        self.matched = None;
        // Rows already loaded that still match stay until the page lands.
        let filter = self.filter.clone();
        self.rows.retain(|r| filter.matches(r));
        if self.selected_index().is_none() {
            self.selected = None;
        }
        self.unseen = 0;
        self.top = self.top.min(self.max_top());
        self.requery(api);
    }

    fn scroll_into_view(&mut self) {
        let Some(i) = self.selected_index() else {
            return;
        };
        let rows = self.view_rows.max(1);
        if i < self.top {
            self.top = i;
        } else if i >= self.top + rows {
            self.top = i + 1 - rows;
        }
    }

    fn update_follow(&mut self) {
        let at_end = self
            .selected_index()
            .is_some_and(|i| i + 1 == self.rows.len());
        if at_end {
            self.follow = true;
            self.unseen = 0;
            self.top = self.max_top();
        } else {
            self.follow = false;
        }
    }

    /// Whether any loaded row is not from `today`'s UTC day (the time
    /// column then shows dates).
    pub fn spans_days(&self, now: std::time::SystemTime) -> bool {
        self.rows
            .iter()
            .any(|r| !super::text::same_day(r.received_at, now))
    }
}
