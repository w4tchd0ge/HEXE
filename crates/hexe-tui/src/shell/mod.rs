//! The shell switch (`[ui] shell`, U1) and the chrome rules that differ
//! between the two shells (`docs/ux/shell.md` Part 1 L1, L2, L5).
//!
//! Both shells draw the same tools from the same state; only the chrome
//! changes. The shell travels with the [`crate::theme::Theme`] (its
//! [`crate::theme::Theme::shell`] field, set from the config like the colour
//! depth), so [`crate::tools::pane_block`] and every render path already hold
//! it through `cx.theme` — no global, no call-site signature change, and
//! rendering stays a pure function of state.
//!
//! Under [`Shell::Lens`]:
//! - a pane is one header **rule** row plus content (no frame): its
//!   `block.inner(rect)` loses the top row and no column;
//! - side-by-side panes are separated by a single `│` in `border`
//!   ([`Shell::carve_cols`] gives every column but the first its first
//!   cell for it, [`draw_separator`] draws it). The separator is the
//!   splitter: the vertical [`crate::hit::HitTarget::PaneGutter`] sits on it
//!   ([`Shell::vgutter`]);
//! - stacked panes each keep their rule and no row is added; the stacked
//!   splitter is the lower pane's rule row ([`Shell::hgutter_y`]).
//!
//! Under [`Shell::Classic`] every helper here is the identity of what the
//! classic shell already did, so classic renders byte for byte as before.

pub mod bench;
pub mod context_line;
pub mod default_note;
pub mod exchange_line;
pub mod findings_menu;
pub mod glyphs;
pub mod lens;
pub mod levels;
pub mod quick_menu;
pub mod rail;
pub mod stats_bar;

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

/// `[ui] shell`: which chrome hexe draws (shell.md L1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum Shell {
    /// Framed panes, the tab bar and sub-tab strips (Part 2; the default
    /// until U7, still selectable with `[ui] shell = "classic"`).
    Classic,
    /// Frameless panes: header rules, `│` column separators (Part 1; the
    /// default since U7).
    #[default]
    Lens,
}

/// The accepted `[ui] shell` spellings, for messages.
pub const SHELL_VALUES: &str = r#""classic" or "lens""#;

impl Shell {
    /// Parses a `[ui] shell` value; `None` for anything else.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "classic" => Some(Shell::Classic),
            "lens" => Some(Shell::Lens),
            _ => None,
        }
    }

    /// The `config.toml` spelling.
    #[allow(dead_code)] // tests and messages
    pub fn as_str(self) -> &'static str {
        match self {
            Shell::Classic => "classic",
            Shell::Lens => "lens",
        }
    }

    /// True for the lens shell.
    pub fn is_lens(self) -> bool {
        self == Shell::Lens
    }

    /// Side-by-side pane rectangles, left to right, as laid out for the
    /// classic shell (touching): under the lens shell every non-empty column
    /// after the first gives its first cell to the `│` separator before it
    /// (shell.md L4: at 80 columns Recast's request gets 40 cells, the
    /// separator 1, the response 39). Classic: unchanged.
    pub fn carve_cols(self, rects: &mut [Rect]) {
        if !self.is_lens() {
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
    /// cell column just before `right`. Classic: `left`'s right border
    /// (the panes touch); lens: the `│` separator ([`Self::carve_cols`]).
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
    /// `bottom`. Classic: `top`'s bottom border; lens (no bottom border):
    /// `bottom`'s header rule.
    pub fn hgutter_y(self, top: Rect, bottom: Rect) -> u16 {
        if self.is_lens() {
            bottom.y
        } else {
            top.bottom().saturating_sub(1)
        }
    }
}

/// Draws the lens shell's `│` column separator in the cell column just
/// before `right`, over the rows `left` and `right` share (both
/// side-by-side columns; with a stacked column on one side pass the whole
/// column's rectangle). Nothing under the classic shell, where the panes'
/// own borders touch.
pub fn draw_separator(buf: &mut Buffer, left: Rect, right: Rect, theme: &Theme) {
    if !theme.shell.is_lens() || right.x == 0 || left.width == 0 || right.width == 0 {
        return;
    }
    let x = right.x - 1;
    let top = left.y.max(right.y);
    let bottom = left.bottom().min(right.bottom());
    let style = theme.base().patch(Style::default().fg(theme.border));
    for y in top..bottom {
        if let Some(cell) = buf.cell_mut(Position::new(x, y)) {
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
mod bench_tests;
#[cfg(test)]
mod capture_tests;
#[cfg(test)]
mod context_ui_tests;
#[cfg(test)]
mod default_tests;
#[cfg(test)]
mod goto_tests;
#[cfg(test)]
mod quick_tests;
#[cfg(test)]
mod space_tests;
#[cfg(test)]
mod stats_bar_tests;
#[cfg(test)]
mod ui_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_round_trips_and_refuses_the_rest() {
        for s in [Shell::Classic, Shell::Lens] {
            assert_eq!(Shell::parse(s.as_str()), Some(s));
        }
        assert_eq!(Shell::parse("Lens"), None);
        assert_eq!(Shell::parse(""), None);
        assert_eq!(Shell::default(), Shell::Lens);
    }

    #[test]
    fn classic_carving_is_the_identity_and_lens_gives_one_cell_per_separator() {
        let cols = [Rect::new(0, 1, 40, 10), Rect::new(40, 1, 40, 10)];
        let mut classic = cols;
        Shell::Classic.carve_cols(&mut classic);
        assert_eq!(classic, cols);
        let mut lens = cols;
        Shell::Lens.carve_cols(&mut lens);
        assert_eq!(lens, [Rect::new(0, 1, 40, 10), Rect::new(41, 1, 39, 10)]);
        // An empty (hidden) column is left alone.
        let mut hidden = [Rect::new(0, 0, 10, 2), Rect::new(10, 0, 0, 0)];
        Shell::Lens.carve_cols(&mut hidden);
        assert_eq!(hidden[1], Rect::new(10, 0, 0, 0));
    }

    #[test]
    fn gutters_match_the_classic_border_and_sit_on_the_lens_chrome() {
        let (l, r) = (Rect::new(0, 1, 40, 10), Rect::new(40, 1, 40, 10));
        // Classic: the left pane's right border column, as before.
        assert_eq!(Shell::Classic.vgutter(l, r), Rect::new(39, 1, 1, 10));
        let mut lens = [l, r];
        Shell::Lens.carve_cols(&mut lens);
        assert_eq!(
            Shell::Lens.vgutter(lens[0], lens[1]),
            Rect::new(40, 1, 1, 10)
        );
        let (t, b) = (Rect::new(0, 1, 80, 10), Rect::new(0, 11, 80, 10));
        assert_eq!(Shell::Classic.hgutter_y(t, b), 10);
        assert_eq!(Shell::Lens.hgutter_y(t, b), 11);
    }

    #[test]
    fn the_separator_is_drawn_only_under_lens() {
        let area = Rect::new(0, 0, 10, 3);
        let (l, r) = (Rect::new(0, 0, 5, 3), Rect::new(6, 0, 4, 3));
        let mut buf = Buffer::empty(area);
        // ST0.b: classic-only, delete with the classic shell
        let classic = Theme::default().with_shell(Shell::Classic);
        draw_separator(&mut buf, l, r, &classic);
        assert_eq!(buf, Buffer::empty(area));
        let lens = Theme::default().with_shell(Shell::Lens);
        draw_separator(&mut buf, l, r, &lens);
        for y in 0..3 {
            assert_eq!(buf[(5, y)].symbol(), SEPARATOR);
            assert_eq!(buf[(5, y)].fg, lens.border);
        }
    }
}
