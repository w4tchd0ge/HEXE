//! [`DiffView`]: the shared comparison widget (Scry). Two read-only
//! editors with the differences as theme-styled overlays (side by side),
//! or one line-oriented pane ([`super::unified`]), a current-difference
//! cursor and synced scrolling. The Comparer tab and the Scry overlay both
//! hold one; drawing is in [`super::render`].

use hexe_core::compare::{Comparison, Side};
use hexe_core::http::{HttpMessage, Span};

use super::unified::{self, Unified, Wrapped};
use crate::action::Action;
use crate::editor::{Editor, EditorOptions, Overlay, OverlayKind, ViewMode};
use crate::keymap::chord::Key;
use crate::keymap::{KeyChord, Mods};

/// How a comparison is laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DiffLayout {
    /// Item A and item B in two editors next to each other.
    #[default]
    SideBySide,
    /// One pane of `-` / `+` / context lines.
    Unified,
}

impl DiffLayout {
    /// The other layout.
    pub fn toggled(self) -> Self {
        match self {
            DiffLayout::SideBySide => DiffLayout::Unified,
            DiffLayout::Unified => DiffLayout::SideBySide,
        }
    }

    /// `Side by side` / `Unified`, for chips.
    pub fn label(self) -> &'static str {
        match self {
            DiffLayout::SideBySide => "Side by side",
            DiffLayout::Unified => "Unified",
        }
    }
}

/// What a step to the next or previous difference did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// It moved to another difference.
    Moved,
    /// There are no differences.
    Identical,
    /// Already on the first difference.
    AtFirst,
    /// Already on the last difference.
    AtLast,
}

/// Editor options for a compared item.
pub fn diff_options(hex: bool) -> EditorOptions {
    EditorOptions {
        read_only: true,
        wrap: true,
        line_numbers: false,
        show_status: false,
        mode: if hex { ViewMode::Hex } else { ViewMode::Text },
        ..EditorOptions::default()
    }
}

/// `n difference(s)`.
pub fn differences(n: usize) -> String {
    if n == 1 {
        "1 difference".to_owned()
    } else {
        format!("{n} differences")
    }
}

/// A position in the unified pane: a row and the soft-wrapped screen line
/// of it (rows past the built ones are the truncation note).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Pos {
    /// The row.
    pub row: usize,
    /// Its screen line (0: the first).
    pub sub: usize,
}

/// No unified rows (before the layout is first shown).
static NO_ROWS: Unified = Unified {
    rows: Vec::new(),
    hunk_rows: Vec::new(),
    truncated: 0,
    num_width: 1,
};

/// A comparison on screen (see the module docs).
#[derive(Debug)]
pub struct DiffView {
    /// The diff.
    pub result: Comparison,
    /// Item A (left) and item B (right), read-only, with the differences
    /// as overlays.
    editors: [Editor; 2],
    /// The difference stepped to last.
    pub current: Option<usize>,
    /// The editors have not been laid out yet: the current difference is
    /// scrolled into view again once they have.
    fresh: bool,
    /// Side by side or unified.
    layout: DiffLayout,
    /// The unified rows: built from the bytes and the hunks the first time
    /// the unified layout is shown (never for a side-by-side result).
    unified: Option<Unified>,
    /// First unified screen line shown.
    top: Pos,
    /// Unified screen lines shown at the last frame.
    rows: u16,
    /// Content cells of a unified line at the last frame (0: unknown).
    cols: u16,
}

impl DiffView {
    /// Shows `result`, the comparison of `left` with `right`, with the
    /// first difference current.
    pub fn new(
        left: HttpMessage,
        right: HttpMessage,
        result: Comparison,
        opts: EditorOptions,
        layout: DiffLayout,
    ) -> Self {
        let n = result.hunks.len();
        let mut v = Self {
            result,
            editors: [
                Editor::new(left).with_options(opts),
                Editor::new(right).with_options(opts),
            ],
            current: (n > 0).then_some(0),
            fresh: true,
            layout,
            unified: None,
            top: Pos::default(),
            rows: 0,
            cols: 0,
        };
        v.ensure_unified();
        v.mark_current();
        v
    }

    /// The editor of side `side` (0 = A, 1 = B).
    pub fn editor(&self, side: usize) -> Option<&Editor> {
        self.editors.get(side)
    }

    /// The editor of side `side`, mutably.
    pub fn editor_mut(&mut self, side: usize) -> Option<&mut Editor> {
        self.editors.get_mut(side)
    }

    /// Both editors.
    pub fn editors_mut(&mut self) -> &mut [Editor; 2] {
        &mut self.editors
    }

    /// The layout.
    pub fn layout(&self) -> DiffLayout {
        self.layout
    }

    /// Switches the layout, keeping the current difference in view.
    pub fn set_layout(&mut self, layout: DiffLayout) {
        if self.layout != layout {
            self.layout = layout;
            self.fresh = true;
            self.ensure_unified();
            self.mark_current();
        }
    }

    /// Builds the unified rows if the unified layout is shown and they are
    /// not built yet.
    fn ensure_unified(&mut self) {
        if self.layout == DiffLayout::Unified && self.unified.is_none() {
            let [l, r] = &self.editors;
            self.unified = Some(unified::build(
                &self.result,
                l.message().as_bytes(),
                r.message().as_bytes(),
            ));
        }
    }

    /// The unified rows (none until the unified layout is first shown).
    pub fn unified(&self) -> &Unified {
        self.unified.as_ref().unwrap_or(&NO_ROWS)
    }

    /// True once the unified rows are built.
    pub fn unified_built(&self) -> bool {
        self.unified.is_some()
    }

    /// First unified screen line shown.
    pub fn top(&self) -> Pos {
        self.top
    }

    /// Content cells of a unified line in a pane `width` cells wide.
    pub fn unified_cols(&self, width: u16) -> u16 {
        let gutter = u16::try_from(self.unified().gutter_width()).unwrap_or(u16::MAX);
        width.saturating_sub(gutter).max(1)
    }

    /// The bytes of side `side`.
    pub fn bytes(&self, side: Side) -> &[u8] {
        self.editor(usize::from(side == Side::Right))
            .map(|e| e.message().as_bytes())
            .unwrap_or_default()
    }

    /// Row `row` soft-wrapped to `cols` content cells (`None` past the
    /// built rows: the truncation note, one line).
    pub fn wrapped(&self, row: usize, cols: u16) -> Option<Wrapped> {
        let r = self.unified().rows.get(row)?;
        Some(unified::wrap(r, self.bytes(r.side), usize::from(cols)))
    }

    /// The geometry is known now (`unified`: the unified pane's area):
    /// put the current difference in view again (it was placed for a
    /// default-sized editor). True if that changed what is drawn.
    pub fn laid_out(&mut self, unified: Option<ratatui::layout::Rect>) -> bool {
        let mut changed = false;
        if let Some(area) = unified {
            let cols = self.unified_cols(area.width);
            if (area.height, cols) != (self.rows, self.cols) {
                self.rows = area.height;
                self.cols = cols;
                let before = self.top;
                self.clamp_top();
                changed = before != self.top;
            }
        }
        if !self.fresh {
            return changed;
        }
        self.fresh = false;
        self.mark_current();
        true
    }

    /// Redraws the overlays (the current difference is marked) and puts
    /// both editors (and the unified pane) on the current difference.
    pub fn mark_current(&mut self) {
        for (i, side) in [Side::Left, Side::Right].into_iter().enumerate() {
            let overlays = self
                .result
                .spans(side)
                .into_iter()
                .map(|s| Overlay {
                    span: Span::new(s.range.start, s.range.end),
                    kind: OverlayKind::Change {
                        kind: s.kind,
                        current: Some(s.hunk) == self.current,
                    },
                })
                .collect();
            let hunk = self.current.and_then(|c| self.result.hunks.get(c));
            let Some(ed) = self.editors.get_mut(i) else {
                continue;
            };
            ed.set_overlays(overlays);
            if let Some(h) = hunk {
                let r = h.on(side);
                if r.is_empty() {
                    ed.set_cursor(r.start);
                } else {
                    ed.set_selection(Span::new(r.start, r.end));
                }
            }
        }
        self.reveal_current();
    }

    /// Screen lines of row `row` at the last frame's width.
    fn lines_of(&self, row: usize) -> usize {
        self.wrapped(row, self.cols)
            .map_or(1, |w| w.segments.len().max(1))
    }

    /// `n` screen lines below `p` (stopping at the last).
    fn down(&self, mut p: Pos, mut n: usize) -> Pos {
        let len = self.unified_len();
        while n > 0 {
            let left = self.lines_of(p.row).saturating_sub(p.sub + 1);
            if n <= left {
                p.sub += n;
                return p;
            }
            if p.row + 1 >= len {
                p.sub += left;
                return p;
            }
            n -= left + 1;
            p = Pos {
                row: p.row + 1,
                sub: 0,
            };
        }
        p
    }

    /// `n` screen lines above `p` (stopping at the first).
    fn up(&self, mut p: Pos, mut n: usize) -> Pos {
        while n > 0 {
            if n <= p.sub {
                p.sub -= n;
                return p;
            }
            if p.row == 0 {
                return Pos::default();
            }
            n -= p.sub + 1;
            p.row -= 1;
            p.sub = self.lines_of(p.row).saturating_sub(1);
        }
        p
    }

    /// The last screen line.
    fn end(&self) -> Pos {
        let Some(row) = self.unified_len().checked_sub(1) else {
            return Pos::default();
        };
        Pos {
            row,
            sub: self.lines_of(row).saturating_sub(1),
        }
    }

    /// True if `to` is within `rows` screen lines from `from` down.
    fn within(&self, from: Pos, to: Pos, rows: usize) -> bool {
        to >= from && self.down(from, rows.saturating_sub(1)) >= to
    }

    /// Scrolls the unified pane so the current difference's first changed
    /// byte shows (a third of the way down, for context above it), on the
    /// soft-wrapped line that holds it; one past the display cap shows the
    /// cap's note.
    fn reveal_current(&mut self) {
        if self.layout != DiffLayout::Unified {
            return;
        }
        let Some(c) = self.current else {
            return;
        };
        let rows = usize::from(self.rows.max(1));
        let target = match self.unified().hunk_start(c) {
            Some((row, at)) => {
                let sub = self.wrapped(row, self.cols).map_or(0, |w| {
                    w.segments
                        .iter()
                        .rposition(|s| s.range.start <= at)
                        .unwrap_or(0)
                });
                Pos { row, sub }
            }
            None => self.end(),
        };
        if !self.within(self.top, target, rows) {
            self.top = self.up(target, rows / 3);
        }
        self.clamp_top();
    }

    /// True if the current difference lies past the display cap (the
    /// unified rows are not built that far).
    pub fn current_past_cap(&self) -> bool {
        self.layout == DiffLayout::Unified
            && self.unified_built()
            && self
                .current
                .is_some_and(|c| self.unified().hunk_rows.get(c) == Some(&None))
    }

    fn clamp_top(&mut self) {
        let rows = usize::from(self.rows.max(1));
        let max = self.up(self.end(), rows - 1);
        if self.top > max {
            self.top = max;
        }
        let lines = self.lines_of(self.top.row);
        self.top.sub = self.top.sub.min(lines.saturating_sub(1));
    }

    /// Rows a page scroll moves in the unified pane.
    pub fn page_rows(&self) -> isize {
        isize::try_from(self.rows.saturating_sub(1))
            .unwrap_or(1)
            .max(1)
    }

    /// Rows the unified pane has (a truncation note counts as one).
    pub fn unified_len(&self) -> usize {
        let u = self.unified();
        u.rows.len() + usize::from(u.truncated > 0)
    }

    /// Steps to the next (`forward`) or previous difference.
    pub fn step(&mut self, forward: bool) -> Step {
        let n = self.result.hunks.len();
        if n == 0 {
            return Step::Identical;
        }
        let next = match (self.current, forward) {
            (None, true) => 0,
            (None, false) => n - 1,
            (Some(i), true) if i + 1 < n => i + 1,
            (Some(i), false) if i > 0 => i - 1,
            (Some(_), true) => return Step::AtLast,
            (Some(_), false) => return Step::AtFirst,
        };
        self.current = Some(next);
        self.mark_current();
        Step::Moved
    }

    /// Shows both items as hex (or text).
    pub fn set_hex(&mut self, hex: bool) {
        for ed in &mut self.editors {
            let mut o = ed.options();
            o.mode = diff_options(hex).mode;
            ed.set_options(o);
        }
        self.mark_current();
        self.fresh = true;
    }

    /// Scrolls by `rows`: both editors (synced) side by side, the one pane
    /// unified.
    pub fn scroll(&mut self, rows: isize) {
        match self.layout {
            DiffLayout::SideBySide => self.scroll_both(rows),
            DiffLayout::Unified => {
                let n = rows.unsigned_abs();
                self.top = if rows < 0 {
                    self.up(self.top, n)
                } else {
                    self.down(self.top, n)
                };
                self.clamp_top();
            }
        }
    }

    /// To the top (`start`) or the bottom.
    pub fn scroll_to(&mut self, start: bool) {
        match self.layout {
            DiffLayout::SideBySide => {
                let key = KeyChord::new(
                    Mods {
                        ctrl: true,
                        ..Mods::NONE
                    },
                    if start { Key::Home } else { Key::End },
                );
                for ed in &mut self.editors {
                    ed.handle(&Action::Key(key));
                }
            }
            DiffLayout::Unified => {
                self.top = if start { Pos::default() } else { self.end() };
                self.clamp_top();
            }
        }
    }

    /// Scrolls both compared items by `rows` (synced scrolling).
    pub fn scroll_both(&mut self, rows: isize) {
        let key = KeyChord::new(
            Mods {
                ctrl: true,
                ..Mods::NONE
            },
            if rows < 0 { Key::Up } else { Key::Down },
        );
        for ed in &mut self.editors {
            for _ in 0..rows.unsigned_abs() {
                ed.handle(&Action::Key(key));
            }
        }
    }

    /// `3 differences · 1 modified · 2 added`, `identical`, plus `coarse`
    /// when a limit made some regions coarse.
    pub fn summary(&self) -> String {
        let n = self.result.hunks.len();
        if n == 0 {
            return "identical".to_owned();
        }
        let c = self.result.counts();
        let mut parts = vec![differences(n)];
        for (count, what) in [
            (c.modified, "modified"),
            (c.removed, "removed"),
            (c.added, "added"),
        ] {
            if count > 0 {
                parts.push(format!("{count} {what}"));
            }
        }
        if self.result.coarse {
            parts.push("coarse (a limit was hit)".to_owned());
        }
        if self.current_past_cap() {
            parts.push("difference beyond the display cap".to_owned());
        }
        parts.join(" · ")
    }

    /// The editors' timers.
    pub fn tick(&mut self) {
        for ed in &mut self.editors {
            ed.tick();
        }
    }

    /// When an editor's timer is due.
    pub fn next_deadline(&self) -> Option<std::time::Instant> {
        self.editors.iter().filter_map(Editor::next_deadline).min()
    }
}
