//! What the history table needs from the engine, as a trait so state tests
//! can answer queries with a fake ([`EngineHandle`] is the real one).

use hexe_core::history::{Highlight, HistoryCursor, HistoryId, HistoryQuery};

use crate::engine::{EngineHandle, RequestId};

/// Asynchronous history operations. Query-like calls return at once with a
/// [`RequestId`]; the answer arrives later as an engine notice carrying it
/// (`HistoryPage`, `HistoryCount`, `HistoryRecord`).
pub trait HistoryApi {
    /// Runs a page query; the answer carries the query's tally with the
    /// position of row `at`, from the page's snapshot.
    fn query(&self, query: HistoryQuery, at: Option<HistoryCursor>) -> RequestId;
    /// Counts the rows matching `query`'s filters, with the highest id
    /// counted and the position of row `at` (see
    /// [`HistoryTally`](hexe_core::history::HistoryTally)).
    fn count(&self, query: HistoryQuery, at: Option<HistoryCursor>) -> RequestId;
    /// Loads one row with its bodies.
    fn load(&self, id: HistoryId) -> RequestId;
    /// Sets or clears a highlight (fire and forget).
    fn set_highlight(&self, id: HistoryId, highlight: Option<Highlight>);
    /// Sets or clears a comment (fire and forget).
    fn set_comment(&self, id: HistoryId, comment: Option<String>);
    /// Deletes rows (fire and forget; a `HistoryChanged` notice follows).
    fn delete(&self, ids: Vec<HistoryId>);
    /// True while no scope rule is enabled, so the `scope` chip keeps
    /// every row (target.md T14). Fakes default to false.
    fn every_row_in_scope(&self) -> bool {
        false
    }
    /// Reads the facets of the rows matching `query` (U3: folded columns,
    /// size bars, the minimap); the answer is an `HistoryFacets` notice.
    /// `None` when there is nothing to ask (fakes default to it). `slot`
    /// names the table: a new request for it cancels its running pass.
    fn facets(&self, _slot: u64, _query: HistoryQuery) -> Option<RequestId> {
        None
    }
}

impl HistoryApi for EngineHandle {
    fn query(&self, query: HistoryQuery, at: Option<HistoryCursor>) -> RequestId {
        self.query_history(query, at)
    }

    fn count(&self, query: HistoryQuery, at: Option<HistoryCursor>) -> RequestId {
        self.count_history(query, at)
    }

    fn load(&self, id: HistoryId) -> RequestId {
        self.load_history(id)
    }

    fn set_highlight(&self, id: HistoryId, highlight: Option<Highlight>) {
        self.set_history_highlight(id, highlight);
    }

    fn set_comment(&self, id: HistoryId, comment: Option<String>) {
        self.set_history_comment(id, comment);
    }

    fn delete(&self, ids: Vec<HistoryId>) {
        self.delete_history(ids);
    }

    fn every_row_in_scope(&self) -> bool {
        self.scope_view().is_unconstrained()
    }

    fn facets(&self, slot: u64, query: HistoryQuery) -> Option<RequestId> {
        Some(self.history_facets(slot, query))
    }
}
