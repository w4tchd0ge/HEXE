//! The recipe view's `Suggest recipe` overlay (TX-T17, design
//! `transmutations-engine.md` §16): a Magic search over the bytes at the
//! insertion point, run on the engine, and the candidates it ranked. State
//! only; the view sends the search and inserts the chosen steps.

use std::time::Instant;

use hexe_core::ops::magic::{MagicCandidate, MagicOptions, MagicReport, MAX_CRIB};

use crate::engine::RequestId;
use crate::tools::recast::input::{InputOutcome, LineInput};

/// The control with the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuggestFocus {
    /// The crib field (typing goes there; ↑↓ still choose a row).
    Crib,
    /// The `Intensive` box.
    Intensive,
    /// `[ Insert ]`.
    Insert,
    /// `[ Close ]`.
    Close,
}

/// Where the search is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SuggestState {
    /// Out on the engine (or waiting for its debounce).
    Searching,
    /// The report.
    Done(Box<MagicReport>),
    /// Why there is no report.
    Failed(String),
}

/// The open overlay.
#[derive(Debug)]
pub struct Suggest {
    /// Where the chosen steps go (a step index of the recipe).
    pub at: usize,
    /// The block the place is in (`fork 1`: the fork at step 1), if any.
    pub block: Option<String>,
    /// The crib.
    pub crib: LineInput,
    /// Intensive mode.
    pub intensive: bool,
    /// The keyboard's control.
    pub focus: SuggestFocus,
    /// The search's state.
    pub state: SuggestState,
    /// The highlighted row.
    pub sel: usize,
    /// The search out on the engine.
    pub request: Option<RequestId>,
    /// A search to send once this instant has passed (the crib debounce).
    pub due: Option<Instant>,
}

impl Suggest {
    /// An overlay for steps going at `at`, searching.
    pub fn new(at: usize) -> Self {
        Self {
            at,
            block: None,
            crib: LineInput::default(),
            intensive: false,
            focus: SuggestFocus::Crib,
            state: SuggestState::Searching,
            sel: 0,
            request: None,
            due: None,
        }
    }

    /// The search options the controls say.
    pub fn options(&self) -> MagicOptions {
        MagicOptions {
            crib: self.crib.text().chars().take(MAX_CRIB).collect(),
            intensive: self.intensive,
            ..MagicOptions::default()
        }
    }

    /// The candidates that are recipes (the input as it is is not one).
    pub fn rows(&self) -> Vec<&MagicCandidate> {
        match &self.state {
            SuggestState::Done(r) => r
                .candidates
                .iter()
                .filter(|c| !c.steps.is_empty())
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The highlighted candidate.
    pub fn selected(&self) -> Option<&MagicCandidate> {
        self.rows().get(self.sel).copied()
    }

    /// Moves the highlight.
    pub fn step(&mut self, delta: isize) {
        let n = self.rows().len();
        if n > 0 {
            self.sel = self.sel.saturating_add_signed(delta).min(n - 1);
        }
    }

    /// Highlights row `n` (a click); true when it already was.
    pub fn select(&mut self, n: usize) -> bool {
        let again = self.sel == n;
        if n < self.rows().len() {
            self.sel = n;
        }
        again
    }

    /// Tab: crib → Intensive → Insert → Close.
    pub fn next_focus(&mut self, forward: bool) {
        use SuggestFocus as F;
        let order = [F::Crib, F::Intensive, F::Insert, F::Close];
        let i = order.iter().position(|f| *f == self.focus).unwrap_or(0);
        let n = order.len();
        self.focus = order[(i + if forward { 1 } else { n - 1 }) % n];
    }

    /// Feeds the crib an action (it has the keyboard); true when the text
    /// changed.
    pub fn crib_action(&mut self, action: &crate::action::Action) -> (InputOutcome, bool) {
        let before = self.crib.text().to_owned();
        let out = self.crib.handle(action);
        let changed = self.crib.text() != before;
        if changed {
            self.focus = SuggestFocus::Crib;
        }
        (out, changed)
    }

    /// A new search is wanted: back to `Searching`, the highlight on top.
    pub fn restart(&mut self) {
        self.state = SuggestState::Searching;
        self.sel = 0;
    }

    /// The status line's keys.
    pub fn keys(&self) -> &'static str {
        match self.focus {
            SuggestFocus::Intensive => "Space intensive · Tab next · Esc close",
            _ => "↑↓ choose · Enter insert · type a crib · Tab next · Esc close",
        }
    }

    /// Enter inserts (the highlighted row) unless Close has the keyboard.
    pub fn enter_inserts(&self) -> bool {
        self.focus != SuggestFocus::Close
    }
}
