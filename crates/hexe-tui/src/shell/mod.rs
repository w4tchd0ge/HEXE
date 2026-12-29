//! The shell (`[ui] shell`, U1) and the lens shell's pane chrome rules
//! (`docs/ux/shell.md` L1, L2, L5).
//!
//! HEXE draws one shell, the lens shell (the classic shell was removed in
//! ST0; `docs/arch/semantic-tree.md` §8.1 keeps [`Shell`] as the seam for
//! a second one). The shell travels with the [`crate::theme::Theme`] (its
//! [`crate::theme::Theme::shell`] field, set from the config like the colour
//! depth), so every render path holds it through `cx.theme` and rendering
//! stays a pure function of state.
//!
//! Panes, as the lens shell draws them ([`Geometry::Drawn`]):
//! - a pane is one header **rule** row plus content (no frame): its
//!   `block.inner(rect)` loses the top row and no column;
//! - side-by-side panes are separated by a single `│` in `border`
//!   ([`Geometry::carve_cols`] gives every column but the first its first
//!   cell for it, [`draw_separator`] draws it). The separator is the
//!   splitter: the vertical [`crate::hit::HitTarget::PaneGutter`] sits on it
//!   ([`Geometry::vgutter`]);
//! - stacked panes each keep their rule and no row is added; the stacked
//!   splitter is the lower pane's rule row ([`Geometry::hgutter_y`]).
//!
//! [`Geometry::Flush`] lays the same panes edge to edge, with no separator
//! cell: the rectangles a tool's pane maths reads without a drawn frame
//! (its `pane_rects`, the resize steps) have always been these.

pub mod bars;
pub mod bench;
pub mod context_line;
pub mod dim;
pub mod exchange_line;
pub mod findings_menu;
pub mod glyphs;
pub mod lens;
pub mod levels;
pub mod panel_edge;
pub mod quick_menu;
pub mod rail;
pub mod stats_bar;
pub mod top_panel;
pub mod tree;
pub mod waiting;

use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::Style;

use crate::theme::Theme;

/// The lens shell's column separator glyph (shell.md L2).
pub const SEPARATOR: &str = "│";
/// The unfocused pane rule glyph (shell.md L5).
pub const RULE: &str = "─";
/// The focused pane rule glyph (shell.md L6).
pub const RULE_FOCUS: &str = "━";

/// `[ui] shell`: which chrome hexe draws (shell.md L1). The lens shell is
/// the only one; the enum stays the seam for a second shell (spec §8.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum Shell {
    /// Frameless panes: header rules, `│` column separators.
    #[default]
    Lens,
}

/// The accepted `[ui] shell` spellings, for messages.
pub const SHELL_VALUES: &str = r#""lens""#;

/// The removed classic shell's `[ui] shell` value: still read, ignored
/// with one notice at start (ST0).
pub const REMOVED_CLASSIC: &str = "classic";

/// The start notice for [`REMOVED_CLASSIC`].
pub const CLASSIC_REMOVED_NOTICE: &str = "classic shell removed · using lens";

impl Shell {
    /// Parses a `[ui] shell` value; `None` for anything else (the removed
    /// [`REMOVED_CLASSIC`] too: the loader reads it apart).
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "lens" => Some(Shell::Lens),
            _ => None,
        }
    }

    /// The `config.toml` spelling.
    #[allow(dead_code)] // tests and messages
    pub fn as_str(self) -> &'static str {
        match self {
            Shell::Lens => "lens",
        }
    }

    /// The pane geometry this shell draws.
    pub fn geometry(self) -> Geometry {
        match self {
            Shell::Lens => Geometry::Drawn,
        }
    }
}

/// How side-by-side and stacked panes share a split's cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Geometry {
    /// As the lens shell draws them: a `│` separator cell between columns,
    /// the stacked splitter on the lower pane's rule.
    Drawn,
    /// Edge to edge, no separator cell: the rectangles a tool's pane maths
    /// read without a drawn frame (`pane_rects`, resize steps).
    Flush,
}

impl Geometry {
    /// True for [`Geometry::Drawn`].
    pub fn is_drawn(self) -> bool {
        self == Geometry::Drawn
    }

    /// Side-by-side pane rectangles, left to right, as laid out edge to
    /// edge: drawn, every non-empty column after the first gives its first
    /// cell to the `│` separator before it (shell.md L4: at 80 columns
    /// Recast's request gets 40 cells, the separator 1, the response 39).
    /// Flush: unchanged.
    pub fn carve_cols(self, rects: &mut [Rect]) {
        if !self.is_drawn() {
            return;
        }
        for r in rects.iter_mut().skip(1) {
            if r.width > 0 {
                r.x = r.x.saturating_add(1);
                r.width -= 1;
            }
        }
    }

    /// The vertical splitter between side-by-side `left` and `right`: the
    /// cell column just before `right`. Flush: `left`'s last column (the
    /// panes touch); drawn: the `│` separator ([`Self::carve_cols`]).
    pub fn vgutter(self, left: Rect, right: Rect) -> Rect {
        let _ = self;
        Rect::new(
            right.x.saturating_sub(1),
            left.y,
            1,
            left.height.min(right.height),
        )
    }

    /// The row of the horizontal splitter between stacked `top` and
    /// `bottom`. Flush: `top`'s last row; drawn (no bottom border):
    /// `bottom`'s header rule.
    pub fn hgutter_y(self, top: Rect, bottom: Rect) -> u16 {
        if self.is_drawn() {
            bottom.y
        } else {
            top.bottom().saturating_sub(1)
        }
    }
}
/// Draws the lens shell's `│` column separator in the cell column just
/// before `right`, over the rows `left` and `right` share (both
/// side-by-side columns; with a stacked column on one side pass the whole
/// column's rectangle).
pub fn draw_separator(buf: &mut Buffer, left: Rect, right: Rect, theme: &Theme) {
    if right.x == 0 || left.width == 0 || right.width == 0 {
        return;
    }
    let top = left.y.max(right.y);
    let bottom = left.bottom().min(right.bottom());
    let rows = bottom.saturating_sub(top);
    draw_edge(buf, Rect::new(right.x - 1, top, 1, rows), theme);
}

/// Draws the `│` separator into the one-column `at`.
pub fn draw_edge(buf: &mut Buffer, at: Rect, theme: &Theme) {
    let style = theme.base().patch(Style::default().fg(theme.border));
    for y in at.top()..at.bottom() {
        if let Some(cell) = buf.cell_mut(Position::new(at.x, y)) {
            cell.set_symbol(SEPARATOR);
            cell.set_style(style);
        }
    }
}

/// [`draw_separator`] between each consecutive pair of `cols` (side-by-side
/// rectangles, left to right).
pub fn draw_separators(buf: &mut Buffer, cols: &[Rect], theme: &Theme) {
    for pair in cols.windows(2) {
        if let [left, right] = pair {
            draw_separator(buf, *left, *right, theme);
        }
    }
}

#[cfg(test)]
mod bars_tests;
#[cfg(test)]
mod bench_tests;
#[cfg(test)]
mod capture_tests;
#[cfg(test)]
mod context_ui_tests;
#[cfg(test)]
mod default_tests;
#[cfg(test)]
pub(crate) mod goto_tests;
#[cfg(test)]
mod quick_tests;
#[cfg(test)]
mod space_tests;
#[cfg(test)]
mod stats_bar_tests;
#[cfg(test)]
mod ui_tests;
#[cfg(test)]
mod view_keys_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_round_trips_and_refuses_the_rest() {
        assert_eq!(Shell::parse(Shell::Lens.as_str()), Some(Shell::Lens));
        assert_eq!(Shell::parse("Lens"), None);
        assert_eq!(Shell::parse(""), None);
        // The removed classic shell is read apart by the loader (ST0).
        assert_eq!(Shell::parse(REMOVED_CLASSIC), None);
        assert_eq!(Shell::default(), Shell::Lens);
        assert_eq!(Shell::Lens.geometry(), Geometry::Drawn);
    }

    #[test]
    fn flush_carving_is_the_identity_and_drawn_gives_one_cell_per_separator() {
        let cols = [Rect::new(0, 1, 40, 10), Rect::new(40, 1, 40, 10)];
        let mut flush = cols;
        Geometry::Flush.carve_cols(&mut flush);
        assert_eq!(flush, cols);
        let mut drawn = cols;
        Geometry::Drawn.carve_cols(&mut drawn);
        assert_eq!(drawn, [Rect::new(0, 1, 40, 10), Rect::new(41, 1, 39, 10)]);
        // An empty (hidden) column is left alone.
        let mut hidden = [Rect::new(0, 0, 10, 2), Rect::new(10, 0, 0, 0)];
        Geometry::Drawn.carve_cols(&mut hidden);
        assert_eq!(hidden[1], Rect::new(10, 0, 0, 0));
    }

    #[test]
    fn gutters_sit_on_the_flush_edge_and_on_the_drawn_chrome() {
        let (l, r) = (Rect::new(0, 1, 40, 10), Rect::new(40, 1, 40, 10));
        // Flush: the left pane's last column.
        assert_eq!(Geometry::Flush.vgutter(l, r), Rect::new(39, 1, 1, 10));
        let mut drawn = [l, r];
        Geometry::Drawn.carve_cols(&mut drawn);
        assert_eq!(
            Geometry::Drawn.vgutter(drawn[0], drawn[1]),
            Rect::new(40, 1, 1, 10)
        );
        let (t, b) = (Rect::new(0, 1, 80, 10), Rect::new(0, 11, 80, 10));
        assert_eq!(Geometry::Flush.hgutter_y(t, b), 10);
        assert_eq!(Geometry::Drawn.hgutter_y(t, b), 11);
    }

    #[test]
    fn the_separator_is_drawn_between_the_columns() {
        let area = Rect::new(0, 0, 10, 3);
        let (l, r) = (Rect::new(0, 0, 5, 3), Rect::new(6, 0, 4, 3));
        let mut buf = Buffer::empty(area);
        let lens = Theme::default().with_shell(Shell::Lens);
        draw_separator(&mut buf, l, r, &lens);
        for y in 0..3 {
            assert_eq!(buf[(5, y)].symbol(), SEPARATOR);
            assert_eq!(buf[(5, y)].fg, lens.border);
        }
    }
}
