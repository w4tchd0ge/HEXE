//! [`Editor::render`]: a pure function of editor state into a [`Buffer`].
//!
//! Only visible rows are laid out: rows are walked from the scroll anchor,
//! and without wrap only the glyphs inside the horizontal window are placed
//! (long lines start from lazily cached checkpoints). Styles come from the
//! flat syntax runs, then overlays (custom, insertion, match), then the
//! selection, which keeps the syntax foreground (theme.md §3.2, §4).
//!
//! Escapes (`\xNN`, `\u{…}`) use the `escape` token; `control` is
//! decoration only: the tab marker `»`, the wrap-off clip markers `‹ ›`,
//! and the hex view's offsets and rails (editor.md §4, §5, §7).

use hexe_core::http::{GlyphKind, Span};
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};

use super::highlight::{first_run, run_index, syn_of};
use super::layout::{hex_x, Layout, Row, RowKind, HEX_ASCII_X};
use super::{Editor, EditorBar, EditorView, Overlay, OverlayKind};
use crate::theme::{Syn, Theme};

/// Marker in the first cell of a tab.
const TAB_MARKER: &str = "»";
/// Marker in the last cell of a line cut off on the right (wrap off).
const CLIP_RIGHT: &str = "›";
/// Marker in the first cell of a line cut off on the left (scrolled right).
const CLIP_LEFT: &str = "‹";

/// Writes clipped cells into one row of the text area.
struct Painter<'b, 'o> {
    buf: &'b mut Buffer,
    /// Everything drawn over the syntax, sorted by start.
    overlays: &'o [Overlay],
    rect: Rect,
    hcol: usize,
    /// Longest overlay in bytes: one starting further than this before a
    /// row cannot touch it ([`overlays_in`] skips those by binary search).
    reach: usize,
    /// Find hits (sorted, disjoint) and the current one.
    hits: &'o [Span],
    hit_at: Option<usize>,
}

/// The find hits touching `span`, with the current one's place among
/// them: two binary searches (the hits are sorted and disjoint).
fn hits_in(hits: &[Span], at: Option<usize>, span: Span) -> (&[Span], Option<usize>) {
    let begin = hits.partition_point(|h| h.end <= span.start);
    let end = hits.partition_point(|h| h.start < span.end.max(span.start + 1));
    let end = end.max(begin);
    (
        hits.get(begin..end).unwrap_or_default(),
        at.filter(|i| (begin..end).contains(i)).map(|i| i - begin),
    )
}

/// `st` with the find hit at `offset` drawn over it (under the selection).
fn hit_style(st: Style, offset: usize, hits: (&[Span], Option<usize>), theme: &Theme) -> Style {
    match hits.0.iter().position(|h| h.contains(offset)) {
        Some(i) => theme.find_hit(st, hits.1 == Some(i)),
        None => st,
    }
}

impl Painter<'_, '_> {
    /// Draws `text` (`w` cells wide) at virtual x `x`. `narrow` text (one
    /// cell per char) can be cut on the left cell by cell; anything else
    /// becomes blanks when cut.
    fn put(&mut self, y: u16, x: usize, w: usize, text: &str, style: Style, narrow: bool) {
        let width = usize::from(self.rect.width);
        if x + w <= self.hcol || x >= self.hcol + width {
            return;
        }
        let (sx, text) = if x < self.hcol {
            let skip = self.hcol - x;
            let rest = if narrow {
                text.chars().skip(skip).collect()
            } else {
                " ".repeat(w - skip)
            };
            (0, rest)
        } else {
            (x - self.hcol, text.to_owned())
        };
        let Ok(sx16) = u16::try_from(sx) else {
            return;
        };
        self.buf
            .set_stringn(self.rect.x + sx16, y, text, width - sx, style);
    }

    /// Inverts `w` cells at virtual x `x` (the block caret): what is drawn
    /// there stays readable, a cell a theme draws inverted too.
    fn invert(&mut self, y: u16, x: usize, w: usize) {
        let from = x.saturating_sub(self.hcol);
        let last = usize::from(self.rect.width).saturating_sub(1);
        for i in from.min(last)..(from + w).min(last + 1).max(from.min(last) + 1) {
            let Ok(dx) = u16::try_from(i) else {
                return;
            };
            if let Some(cell) = self.buf.cell_mut(Position::new(self.rect.x + dx, y)) {
                cell.modifier.toggle(Modifier::REVERSED);
            }
        }
    }

    /// Puts a clip marker in the first (`left`) or last cell of row `y`,
    /// keeping the cell's background. A wide character the marker would
    /// split is blanked, so no half glyph is left behind.
    fn marker(&mut self, y: u16, left: bool, theme: &Theme) {
        if self.rect.width == 0 {
            return;
        }
        let x = if left {
            self.rect.x
        } else {
            self.rect.right() - 1
        };
        if !left && x > self.rect.x {
            if let Some(prev) = self.buf.cell_mut(Position::new(x - 1, y)) {
                if unicode_cells(prev.symbol()) > 1 {
                    prev.set_symbol(" ");
                }
            }
        }
        if let Some(cell) = self.buf.cell_mut(Position::new(x, y)) {
            cell.set_symbol(if left { CLIP_LEFT } else { CLIP_RIGHT });
            cell.set_fg(theme.syntax.get(Syn::Control).fg.unwrap_or(theme.control));
        }
    }
}

/// Cells a cell symbol takes.
fn unicode_cells(s: &str) -> usize {
    ratatui::text::Span::raw(s).width()
}

/// Overlays touching `span`, in drawing order (custom, insertion, match).
/// `overlays` is sorted by start and none is longer than `reach` bytes, so
/// only those starting at most `reach` before `span` are looked at (H3
/// QA: with 20k Scry differences every row scanned all earlier ones).
fn overlays_in(overlays: &[Overlay], span: Span, reach: usize) -> Vec<Overlay> {
    let end = overlays.partition_point(|o| o.span.start <= span.end);
    let from = span.start.saturating_sub(reach);
    let begin = overlays.partition_point(|o| o.span.start < from).min(end);
    let mut v: Vec<Overlay> = overlays
        .get(begin..end)
        .unwrap_or_default()
        .iter()
        .filter(|o| o.span.end > span.start && !o.span.is_empty())
        .copied()
        .collect();
    v.sort_by_key(|o| match o.kind {
        OverlayKind::Custom(_) | OverlayKind::Change { .. } | OverlayKind::Placeholder { .. } => 0,
        OverlayKind::Insertion | OverlayKind::Candidate { .. } => 1,
        OverlayKind::Match => 2,
    });
    v
}

/// The change mark drawn in the gutter (Q3, `recast.md` §A.5).
pub const CHANGE_MARK: &str = "▎";

/// An insertion point with nothing in it, in a cell of its own.
pub const EMPTY_POINT: &str = "¤";

/// Applies overlays and the selection to a byte's syntax style.
fn decorate(
    mut st: Style,
    offset: usize,
    overlays: &[Overlay],
    found: (&[Span], Option<usize>),
    sel: Option<Span>,
    theme: &Theme,
) -> Style {
    for o in overlays.iter().filter(|o| o.span.contains(offset)) {
        st = match o.kind {
            OverlayKind::Custom(s) => st.patch(s),
            OverlayKind::Change { kind, current } => theme.diff_mark(kind, current, st),
            OverlayKind::Insertion => theme.insertion_mark(st),
            OverlayKind::Candidate { hot, marked } => theme.candidate_mark(st, hot, marked),
            OverlayKind::Match => theme.search_hit(st),
            OverlayKind::Placeholder { captured } => {
                let (fg, mods) = if captured {
                    (theme.info, Modifier::UNDERLINED)
                } else {
                    (theme.warn, Modifier::UNDERLINED | Modifier::BOLD)
                };
                st.fg(fg).add_modifier(mods)
            }
        };
    }
    st = hit_style(st, offset, found, theme);
    if sel.is_some_and(|s| s.contains(offset)) {
        st = theme.on_selection(st);
    }
    st
}

impl Editor {
    /// Draws the editor into `area` of `buf` and returns its geometry and
    /// caret position; in vim's Normal and Visual the caret of a focused
    /// editor is a block drawn here. Pure: no I/O, no state change (beyond the lazy
    /// layout cache, which only affects speed). `focused` only affects
    /// emphasis; the host places the terminal cursor at
    /// [`EditorView::cursor`] when the editor has focus.
    pub fn render(&self, area: Rect, buf: &mut Buffer, theme: &Theme, focused: bool) -> EditorView {
        let g = self.geometry(area);
        buf.set_style(area, theme.base());
        let lay = self.layout_for(g.text.width);
        let hcol = if self.opts.wrap { 0 } else { self.hcol };
        let sel = self.selection();
        let block = self.block_at();
        let caret = block.unwrap_or(self.cursor);
        let caret_row = lay.row_of(caret);
        let width = usize::from(g.text.width);
        let mut cursor = None;
        let mut a = lay.clamp(self.top);
        // The host's marks draw first (under every overlay): one sorted list.
        let merged: Vec<Overlay>;
        let overlays: &[Overlay] = if self.marks.is_empty() {
            &self.overlays
        } else {
            let mut all: Vec<Overlay> = self.marks.iter().chain(&self.overlays).copied().collect();
            all.sort_by_key(|o| (o.span.start, o.span.end));
            merged = all;
            &merged
        };
        let mut painter = Painter {
            buf,
            rect: g.text,
            hcol,
            reach: overlays.iter().map(|o| o.span.len()).max().unwrap_or(0),
            overlays,
            hits: &self.hits,
            hit_at: self.hit_at,
        };
        // What the scroll bar shows (A3): the first byte and line in view,
        // and the first byte after it.
        let first = lay.row(a).map_or((0, 0), |r| (r.start, r.at.line));
        let mut ended = false;
        for dy in 0..g.text.height {
            let Some(row) = lay.row(a) else {
                ended = true;
                break;
            };
            let y = g.text.y + dy;
            if g.gutter.width > 1 && row.at.sub == 0 {
                let w = usize::from(g.gutter.width) - 1;
                let style = if row.at.line == caret_row.at.line && focused {
                    Style::default().fg(theme.text)
                } else {
                    Style::default().fg(theme.text_muted)
                };
                painter.buf.set_stringn(
                    g.gutter.x,
                    y,
                    format!("{:>w$}", row.at.line + 1),
                    w,
                    style,
                );
                // Q3 change marks: the gutter's spare last column.
                let marked = self
                    .line_marks()
                    .is_some_and(|m| m.binary_search(&lay.raw_line(&row)).is_ok());
                if marked {
                    let x = g.gutter.x.saturating_add(g.gutter.width - 1);
                    painter
                        .buf
                        .set_string(x, y, CHANGE_MARK, Style::default().fg(theme.warn));
                }
            }
            match row.kind {
                RowKind::Text => self.draw_text_row(&lay, &row, y, &mut painter, sel, theme),
                RowKind::Hex => self.draw_hex_row(&row, y, &mut painter, sel, theme),
            }
            if row.at == caret_row.at {
                let x = lay.x_of(&row, caret);
                if x >= hcol && x - hcol <= width && width > 0 {
                    let sx = (x - hcol).min(width - 1);
                    if let Ok(sx) = u16::try_from(sx) {
                        cursor = Some(Position::new(g.text.x + sx, y));
                    }
                    if focused && block.is_some() {
                        painter.invert(y, x, self.block_cells(&lay, &row, caret, x));
                    }
                }
            }
            match lay.next(a) {
                Some(n) => a = n,
                None => {
                    ended = true;
                    break;
                }
            }
        }
        let vbar = g.vbar.and_then(|track| {
            let len = self.msg.len();
            let wide = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
            let (total, view, offset) = if self.opts.wrap {
                if ended && first.0 == 0 {
                    // Everything fits: the column stays, blank.
                    (wide(len), wide(len), 0)
                } else {
                    // QA-2956: estimated rows, so the thumb keeps its size.
                    let s = self.wrap_scale(&lay, g.text);
                    (s.total, s.view, s.offset_of(first.0))
                }
            } else {
                (
                    wide(lay.line_count()),
                    u64::from(g.text.height),
                    wide(first.1),
                )
            };
            let bar = EditorBar {
                track,
                total,
                view,
                offset,
            };
            crate::ui::kit::scrollbar::draw_as(
                track,
                &bar.model(),
                painter.buf,
                theme,
                crate::ui::kit::scrollbar::Look::Editor,
            )
            .then_some(bar)
        });
        if let Some(s) = g.status {
            let line = self.status().line(s.width, theme);
            painter.buf.set_line(s.x, s.y, &line, s.width);
        }
        EditorView {
            area,
            gutter: g.gutter,
            text: g.text,
            status: g.status,
            footer: g.footer,
            cursor,
            block: block.is_some(),
            vbar,
        }
    }

    /// Cells the block caret covers at row x `x`: the whole glyph (an
    /// escape is one), a tab's marker only, one cell where no glyph is.
    fn block_cells(&self, lay: &Layout<'_>, row: &Row, caret: usize, x: usize) -> usize {
        if row.kind == RowKind::Hex {
            return 2;
        }
        lay.place(row, x, x.saturating_add(1))
            .iter()
            .find(|p| p.glyph.span.start == caret && p.glyph.kind != GlyphKind::Tab)
            .map_or(1, |p| p.w)
    }

    fn draw_text_row(
        &self,
        lay: &Layout<'_>,
        row: &Row,
        y: u16,
        p: &mut Painter<'_, '_>,
        sel: Option<Span>,
        theme: &Theme,
    ) {
        let width = usize::from(p.rect.width);
        let (placed, clipped) = lay.place_clipped(row, p.hcol, p.hcol + width);
        let ovs = overlays_in(p.overlays, Span::new(row.start, row.ending.end), p.reach);
        let found = hits_in(p.hits, p.hit_at, Span::new(row.start, row.ending.end));
        let control = theme.syntax.get(Syn::Control);
        let mut ri = placed
            .first()
            .map_or(0, |pl| first_run(&self.runs, pl.glyph.span.start));
        let mut end_x = None;
        for pl in &placed {
            let off = pl.glyph.span.start;
            ri = run_index(&self.runs, ri, off);
            let syn = if pl.glyph.kind.is_escape() {
                Syn::Escape
            } else {
                syn_of(&self.runs, ri, off)
            };
            let st = decorate(theme.syntax.get(syn), off, &ovs, found, sel, theme);
            match pl.glyph.kind {
                GlyphKind::Char(c) => {
                    let mut b = [0u8; 4];
                    let narrow = pl.w == 1;
                    p.put(y, pl.x, pl.w, c.encode_utf8(&mut b), st, narrow);
                }
                GlyphKind::Tab => {
                    // `»` in the first cell, blanks (with the syntax
                    // background, so selections stay a band) after it.
                    let marker = decorate(control, off, &ovs, found, sel, theme);
                    p.put(y, pl.x, 1, TAB_MARKER, marker, true);
                    if pl.w > 1 {
                        p.put(y, pl.x + 1, pl.w - 1, &" ".repeat(pl.w - 1), st, true);
                    }
                }
                GlyphKind::Byte(_) | GlyphKind::Hidden(_) => {
                    p.put(y, pl.x, pl.w, &pl.glyph.text().to_string(), st, true);
                }
            }
            end_x = Some(pl.x + pl.w);
        }
        // An insertion point with nothing in it: `¤`, between its bytes.
        for at in lay.points_in(row) {
            let kind = p
                .overlays
                .iter()
                .find_map(|o| (o.span == Span::empty(*at) && o.kind.is_point()).then_some(o.kind));
            let st = match kind {
                Some(OverlayKind::Candidate { hot, marked }) => {
                    theme.candidate_mark(theme.base(), hot, marked)
                }
                _ => theme.insertion_mark(theme.base()),
            };
            p.put(y, lay.x_of(row, *at), 1, EMPTY_POINT, st, true);
        }
        // A selected line break shows as one selected cell after the text.
        let ending = row.ending;
        if row.last
            && !ending.is_empty()
            && sel.is_some_and(|s| s.start <= ending.start && s.end >= ending.end)
        {
            let x = match end_x {
                Some(x)
                    if placed.last().is_some_and(|pl| pl.glyph.span.end == row.end)
                        && lay.points_in(row).last() != Some(&row.end) =>
                {
                    x
                }
                _ => lay.row_width(row),
            };
            p.put(y, x, 1, " ", theme.on_selection(Style::default()), true);
        }
        if lay.wrap.is_none() {
            if p.hcol > 0 && row.end > row.start {
                p.marker(y, true, theme);
            }
            if clipped {
                p.marker(y, false, theme);
            }
        }
    }

    fn draw_hex_row(
        &self,
        row: &Row,
        y: u16,
        p: &mut Painter<'_, '_>,
        sel: Option<Span>,
        theme: &Theme,
    ) {
        let control = theme.syntax.get(Syn::Control);
        let plain = theme.syntax.get(Syn::Plain);
        let muted = Style::default().fg(theme.text_muted);
        let rel = row.start - row.hex_base;
        p.put(y, 0, 8, &format!("{rel:08x}"), control, true);
        let bytes = self.msg.span_bytes(Span::new(row.start, row.end));
        let ovs = overlays_in(p.overlays, Span::new(row.start, row.end), p.reach);
        let found = hits_in(p.hits, p.hit_at, Span::new(row.start, row.end));
        p.put(y, HEX_ASCII_X - 1, 1, "|", control, true);
        for (i, b) in bytes.iter().enumerate() {
            let off = row.start + i;
            let printable = (0x20..0x7f).contains(b);
            let base = if printable { plain } else { muted };
            let st = decorate(base, off, &ovs, found, sel, theme);
            p.put(y, hex_x(i), 2, &format!("{b:02x}"), st, true);
            let ch = if printable {
                char::from(*b).to_string()
            } else {
                ".".to_owned()
            };
            p.put(y, HEX_ASCII_X + i, 1, &ch, st, true);
        }
        p.put(y, HEX_ASCII_X + bytes.len(), 1, "|", control, true);
        let row_w = HEX_ASCII_X + bytes.len() + 1;
        if p.hcol > 0 {
            p.marker(y, true, theme);
        }
        if row_w > p.hcol + usize::from(p.rect.width) {
            p.marker(y, false, theme);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// H3 QA: the binary-searched window finds exactly the overlays a full
    /// scan finds, for long, short, nested and empty overlays.
    #[test]
    fn overlays_in_matches_a_full_scan() {
        let mut ovs: Vec<Overlay> = [(0, 50), (3, 4), (10, 10), (12, 20), (30, 31), (60, 61)]
            .into_iter()
            .map(|(s, e)| Overlay {
                span: Span::new(s, e),
                kind: OverlayKind::Match,
            })
            .collect();
        ovs.sort_by_key(|o| (o.span.start, o.span.end));
        let reach = ovs.iter().map(|o| o.span.len()).max().unwrap_or(0);
        for start in 0..70 {
            for end in start..72 {
                let span = Span::new(start, end);
                let full = overlays_in(&ovs, span, usize::MAX);
                assert_eq!(overlays_in(&ovs, span, reach), full, "{span:?}");
            }
        }
    }
}
