//! The findings menu's state (`docs/design/lens-shell-bench-statsbar.md`
//! "Findings menu"): a dropdown under the stats bar's `findings N` listing
//! the scanner's issue book, active and passive, with a filter, a detail
//! view of one issue and its evidence exchange.
//!
//! The rows are owned summaries the engine ranked off the UI thread
//! ([`crate::engine::EngineNotice::ScanIssueList`]). The detail's evidence
//! exchange loads through the shared [`EvidenceView`], the path the
//! Scanner's own evidence pane uses; Send to Recast goes through it too
//! (a new, preloaded Recast item; never sent). The app side is
//! `shell/app_findings.rs`; the drawing is `ui/findings_menu.rs`.

use hexe_core::scanner::{IssueSource, IssueSummary};
use ratatui::layout::Rect;

use crate::engine::RequestId;
use crate::tools::evidence::EvidenceView;

/// Most rows the menu asks the engine for.
pub const LIST_LIMIT: usize = 500;

/// What the panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// The ranked rows.
    List,
    /// One row's description, insertion point and evidence.
    Detail,
}

/// The open findings menu.
#[derive(Debug)]
pub struct FindingsMenu {
    /// Which issues are listed.
    pub filter: IssueSource,
    /// The rows of the last answer, ranked.
    pub rows: Vec<IssueSummary>,
    /// An answer arrived (before it, the list reads `Loading…`).
    pub loaded: bool,
    /// The list request in flight, if any.
    pub req: Option<RequestId>,
    /// The selected row.
    pub selected: usize,
    /// The first row in view.
    pub top: usize,
    /// List or detail.
    pub view: View,
    /// The detail's first line in view.
    pub scroll: usize,
    /// Rows booked after this `seq` (and after the stored ones) carry `•`:
    /// what was unseen when the menu opened, and what arrived since.
    pub new_after: u64,
    /// The book's `seq` up to which entries came from the project file
    /// (never marked new).
    pub stored_seq: u64,
    /// The book's newest `seq` the shown rows were asked at.
    pub asked_at: u64,
    /// The detail's evidence exchange.
    pub evidence: EvidenceView,
    /// The findings segment's cells when it opened (the panel hangs under
    /// them).
    pub anchor: Option<Rect>,
    /// `[scanner] passive` is on (the empty state's second line).
    pub passive_on: bool,
}

// The overlay enum it lives in is `Clone` and `Eq`. A copy starts with
// an empty evidence pane (the next selection change loads it again); two
// menus are equal by what they list and select and which row's evidence
// is in.
impl Clone for FindingsMenu {
    fn clone(&self) -> Self {
        Self {
            filter: self.filter,
            rows: self.rows.clone(),
            loaded: self.loaded,
            req: self.req,
            selected: self.selected,
            top: self.top,
            view: self.view,
            scroll: self.scroll,
            new_after: self.new_after,
            stored_seq: self.stored_seq,
            asked_at: self.asked_at,
            evidence: EvidenceView::default(),
            anchor: self.anchor,
            passive_on: self.passive_on,
        }
    }
}

impl PartialEq for FindingsMenu {
    fn eq(&self, other: &Self) -> bool {
        self.filter == other.filter
            && self.rows == other.rows
            && self.loaded == other.loaded
            && self.req == other.req
            && self.selected == other.selected
            && self.top == other.top
            && self.view == other.view
            && self.scroll == other.scroll
            && self.new_after == other.new_after
            && self.stored_seq == other.stored_seq
            && self.asked_at == other.asked_at
            && self.evidence.loaded() == other.evidence.loaded()
            && self.anchor == other.anchor
            && self.passive_on == other.passive_on
    }
}

impl Eq for FindingsMenu {}

impl FindingsMenu {
    /// A menu marking rows after `new_after` as new, under `anchor`.
    pub fn new(new_after: u64, stored_seq: u64, anchor: Option<Rect>) -> Self {
        Self {
            filter: IssueSource::All,
            rows: Vec::new(),
            loaded: false,
            req: None,
            selected: 0,
            top: 0,
            view: View::List,
            scroll: 0,
            new_after,
            stored_seq,
            asked_at: 0,
            evidence: EvidenceView::default(),
            anchor,
            passive_on: true,
        }
    }

    /// The selected row, if any.
    pub fn current(&self) -> Option<&IssueSummary> {
        self.rows.get(self.selected)
    }

    /// True when `row` is marked new (`•`).
    pub fn is_new(&self, row: &IssueSummary) -> bool {
        row.seq > self.new_after.max(self.stored_seq)
    }

    /// Takes a ranked answer, keeping the selected issue selected when it is
    /// still listed.
    pub fn set_rows(&mut self, rows: Vec<IssueSummary>) {
        let keep = self.current().map(|r| r.key.clone());
        self.rows = rows;
        self.loaded = true;
        self.req = None;
        self.selected = keep
            .and_then(|k| self.rows.iter().position(|r| r.key == k))
            .unwrap_or(0)
            .min(self.rows.len().saturating_sub(1));
    }

    /// Moves the selection by `delta` rows, clamped.
    pub fn step(&mut self, delta: isize) {
        let last = self.rows.len().saturating_sub(1);
        self.selected = self.selected.saturating_add_signed(delta).min(last);
    }

    /// Keeps the selection inside `visible` rows from `top`.
    pub fn reveal(&mut self, visible: usize) {
        let visible = visible.max(1);
        if self.selected < self.top {
            self.top = self.selected;
        } else if self.selected >= self.top + visible {
            self.top = self.selected + 1 - visible;
        }
        let max_top = self.rows.len().saturating_sub(visible);
        self.top = self.top.min(max_top);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hexe_core::findings::Severity;
    use hexe_core::net::Scheme;
    use hexe_core::scanner::IssueKey;

    fn row(seq: u64, check: &str) -> IssueSummary {
        IssueSummary {
            seq,
            key: IssueKey {
                check_id: check.into(),
                scheme: Scheme::Https,
                host: "h".into(),
                port: 443,
                method: String::new(),
                path_template: String::new(),
                point: "passive".into(),
                variant: None,
            },
            severity: Severity::Low,
            source: IssueSource::Passive,
            title: check.into(),
            location: "h".into(),
            insertion: None,
            description: None,
            occurrences: 1,
            evidence: None,
            marks: Vec::new(),
            third_party: false,
        }
    }

    #[test]
    fn the_selection_follows_its_issue_and_is_clamped() {
        let mut m = FindingsMenu::new(1, 0, None);
        m.set_rows(vec![row(1, "a"), row(2, "b"), row(3, "c")]);
        m.step(1);
        assert_eq!(m.current().map(|r| r.title.as_str()), Some("b"));
        m.set_rows(vec![row(4, "d"), row(1, "a"), row(2, "b")]);
        assert_eq!(m.current().map(|r| r.title.as_str()), Some("b"));
        m.step(10);
        assert_eq!(m.selected, 2);
        m.step(-10);
        assert_eq!(m.selected, 0);
        assert!(!m.is_new(&row(1, "a")) && m.is_new(&row(2, "b")));
        m.set_rows(Vec::new());
        assert_eq!(m.selected, 0);
        assert!(m.current().is_none());
    }

    #[test]
    fn reveal_scrolls_the_selection_into_view() {
        let mut m = FindingsMenu::new(0, 0, None);
        m.set_rows((1..=10).map(|i| row(i, "x")).collect());
        m.selected = 7;
        m.reveal(3);
        assert_eq!(m.top, 5);
        m.selected = 1;
        m.reveal(3);
        assert_eq!(m.top, 1);
    }
}
