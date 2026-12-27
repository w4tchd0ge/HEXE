//! Visual layout: logical lines → visual rows → placed glyphs.
//!
//! A *line* is a text line from the core [`LineIndex`], or, when the body is
//! shown as hex, one 16-byte hex row. A line becomes one or more visual
//! *rows*: one without soft wrap, several with it. Rows are identified by an
//! [`Anchor`] (line, sub-row), so scrolling never needs the total row count
//! of the document: it walks rows from the anchor, which costs only the rows
//! walked.
//!
//! Long lines (wrap row starts, or column checkpoints without wrap) are laid
//! out **lazily** through a [`RowCache`]: a line is scanned only as far as a
//! query needs (the rows on screen, the caret), the scan resumes where it
//! stopped, and an edit keeps the layout of the line up to the edit. So a
//! frame or a keystroke costs what is visible and what changed, not the
//! length of the line, and a new width lays each line out at most once. The
//! cache only ever affects speed, never results.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use hexe_core::http::{DisplayOptions, Glyph, GlyphKind, Glyphs, Line, LineIndex, Span};

use super::pretty::PrettyMap;

/// Bytes per hex row.
pub(super) const HEX_ROW: usize = 16;
/// Column where hex bytes start (after `00000000  `).
const HEX_BYTES_X: usize = 10;
/// Column of the ascii column's opening `|`.
const HEX_ASCII_BAR_X: usize = 59;
/// Column of the first ascii character.
pub(super) const HEX_ASCII_X: usize = 60;
/// Content longer than this is laid out through the [`RowCache`].
pub(super) const LONG_LINE: usize = 4096;
/// Column spacing of no-wrap checkpoints in long lines.
const CHECKPOINT_COLS: usize = 512;
/// Cache mode of no-wrap checkpoints (never a real wrap width).
pub(super) const CHECKPOINT_KEY: usize = 0;
/// Least number of bytes a resumed lazy scan covers, so walking a long line
/// row by row does not restart the scan for every row.
const SCAN_CHUNK: usize = 16 * 1024;
/// A glyph reads at most this many bytes from its start (a UTF-8 lead byte
/// and three continuation bytes), so an edit at `p` can only move glyph
/// boundaries after `p - LOOKBACK`.
const LOOKBACK: usize = 4;

/// Where a visual row starts: a glyph boundary and its line column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct RowStart {
    /// Byte offset of the row's first glyph.
    pub byte: usize,
    /// Line column of that glyph (tab stops are computed from it).
    pub col: usize,
}

/// The lazily computed layout of one long line: a prefix of its row starts
/// (wrap) or checkpoints (no wrap) plus the state to continue the scan.
#[derive(Debug, Clone)]
struct LineRows {
    /// Row starts or checkpoints found so far; never empty (the first is
    /// the line's content start).
    starts: Vec<RowStart>,
    /// The next glyph to scan and its column.
    pos: RowStart,
    /// Wrap: cells used in the current (last) row. No wrap: the column the
    /// next checkpoint is due at.
    x: usize,
    /// The whole line has been scanned.
    complete: bool,
}

impl LineRows {
    fn new(start: usize, mode: usize) -> Self {
        let first = RowStart {
            byte: start,
            col: 0,
        };
        Self {
            starts: vec![first],
            pos: first,
            x: if mode == CHECKPOINT_KEY {
                CHECKPOINT_COLS
            } else {
                0
            },
            complete: false,
        }
    }

    /// True once `need` can be answered from what has been scanned.
    fn satisfies(&self, need: Need) -> bool {
        self.complete
            || match need {
                Need::Row(n) => self.starts.len() > n,
                Need::Byte(b) => self.pos.byte > b,
                Need::Col(c) => self.pos.col > c,
                Need::All => false,
            }
    }

    /// Scans on until `need` is met (covering at least [`SCAN_CHUNK`]
    /// bytes, or the rest of the line).
    fn extend(&mut self, buf: &[u8], content: Span, mode: usize, opts: DisplayOptions, need: Need) {
        if self.satisfies(need) {
            return;
        }
        let from = self.pos.byte;
        let mut it = Glyphs::new(buf, Span::new(from, content.end), self.pos.col, opts);
        loop {
            let at = RowStart {
                byte: it.offset(),
                col: it.col(),
            };
            self.pos = at;
            if self.satisfies(need) && at.byte - from >= SCAN_CHUNK {
                return;
            }
            let Some(g) = it.next() else {
                self.complete = true;
                return;
            };
            if mode == CHECKPOINT_KEY {
                if g.col >= self.x {
                    self.starts.push(at);
                    self.x = g.col + CHECKPOINT_COLS;
                }
            } else {
                let mut w = vis_width(&g, self.x, mode);
                if self.x > 0 && (self.x >= mode || self.x + w > mode) {
                    self.starts.push(at);
                    self.x = 0;
                    w = vis_width(&g, 0, mode);
                }
                self.x += w;
            }
        }
    }

    /// Forgets everything an edit at byte `p` may have changed.
    fn truncate_for_edit(&mut self, p: usize, mode: usize) {
        if !self.complete && self.pos.byte + LOOKBACK <= p {
            return;
        }
        let keep = self
            .starts
            .partition_point(|r| r.byte + LOOKBACK <= p)
            .max(1);
        self.starts.truncate(keep);
        if let Some(last) = self.starts.last() {
            self.pos = *last;
            self.x = if mode == CHECKPOINT_KEY {
                last.col + CHECKPOINT_COLS
            } else {
                0
            };
        }
        self.complete = false;
    }
}

/// How much of a long line a query needs laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Need {
    /// Row starts up to index `n` (or the whole line if it has fewer).
    Row(usize),
    /// Every row start at or before byte `b`, and the one after it.
    Byte(usize),
    /// Every checkpoint at or before column `c`, and the one after it.
    Col(usize),
    /// The whole line.
    All,
}

/// Lazily extended layouts of long lines, keyed by (line content start,
/// wrap width or [`CHECKPOINT_KEY`]). Interior mutability lets the pure
/// render path extend it; it only ever affects speed.
#[derive(Debug, Default)]
pub(super) struct RowCache {
    lines: Mutex<HashMap<(usize, usize), LineRows>>,
}

impl RowCache {
    /// An empty cache.
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<(usize, usize), LineRows>> {
        // A panic while the lock was held leaves at worst a partly extended
        // entry, which is still a valid prefix: keep using it.
        self.lines.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Drops everything.
    pub fn clear(&mut self) {
        self.lock().clear();
    }

    /// Drops the layouts of every mode except `mode`.
    pub fn retain_mode(&mut self, mode: usize) {
        self.lock().retain(|(_, m), _| *m == mode);
    }

    /// Number of cached lines (tests).
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    /// Adjusts the cache after `old` (pre-edit offsets) was replaced by
    /// `new_len` bytes: a line containing the edit keeps its layout up to
    /// the edit, lines after it move, and lines whose start it touched go.
    pub fn edit(&mut self, old: Span, new_len: usize) {
        let mut map = self.lock();
        let entries: Vec<((usize, usize), LineRows)> = map.drain().collect();
        // Only applied to offsets >= old.end, so it cannot underflow.
        let moved = |p: usize| p + new_len - old.len();
        for ((start, mode), mut rows) in entries {
            if start <= old.start {
                // The line break before `start` is before the edit.
                rows.truncate_for_edit(old.start, mode);
                map.insert((start, mode), rows);
            } else if old.end < start {
                // The line break ending at `start` is untouched, and so is
                // everything after it: only offsets move.
                for r in &mut rows.starts {
                    r.byte = moved(r.byte);
                }
                rows.pos.byte = moved(rows.pos.byte);
                map.insert((moved(start), mode), rows);
            }
        }
    }

    /// Runs `f` on the layout of the line `content` in `mode`, laid out at
    /// least as far as `need`.
    fn with<R>(
        &self,
        buf: &[u8],
        content: Span,
        mode: usize,
        opts: DisplayOptions,
        need: Need,
        f: impl FnOnce(&LineRows) -> R,
    ) -> R {
        let mut map = self.lock();
        let rows = map
            .entry((content.start, mode))
            .or_insert_with(|| LineRows::new(content.start, mode));
        rows.extend(buf, content, mode, opts, need);
        f(rows)
    }
}

/// A visual row position: logical line and row within it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
pub(super) struct Anchor {
    /// Logical line.
    pub line: usize,
    /// Row within the line (0 without wrap).
    pub sub: usize,
}

/// What a row shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RowKind {
    /// Text glyphs.
    Text,
    /// A hex dump row.
    Hex,
}

/// One visual row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Row {
    /// Line and sub-row.
    pub at: Anchor,
    /// Text or hex.
    pub kind: RowKind,
    /// First byte.
    pub start: usize,
    /// End of the row's bytes (next row's start, or the line content end).
    pub end: usize,
    /// Line column at `start`.
    pub col: usize,
    /// True for the last row of its line.
    pub last: bool,
    /// The line terminator, on the last row of a text line (else empty).
    pub ending: Span,
    /// Offset of hex row 0 (hex rows only; 0 otherwise).
    pub hex_base: usize,
    /// Empty cells before the first glyph (pretty view only).
    pub indent: usize,
    /// The row ends at a break the pretty view added: its end offset is
    /// the start of the next line.
    pub soft: bool,
}

/// A glyph with its x position in the row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Placed {
    /// The glyph.
    pub glyph: Glyph,
    /// Row-relative x (wrap) or line column (no wrap).
    pub x: usize,
    /// Cells drawn (a tab may be narrowed at a wrap edge).
    pub w: usize,
}

/// Width a glyph takes when placed at row x `x` with wrap width `width`.
fn vis_width(g: &Glyph, x: usize, width: usize) -> usize {
    if g.kind == GlyphKind::Tab {
        g.width.min(width.saturating_sub(x)).max(1)
    } else {
        g.width
    }
}

/// Row starts of `content` wrapped at `width` cells (short lines, and the
/// eager reference the lazy cache is tested against).
pub(super) fn wrap_rows(
    buf: &[u8],
    content: Span,
    width: usize,
    opts: DisplayOptions,
) -> Vec<RowStart> {
    let width = width.max(1);
    let mut rows = vec![RowStart {
        byte: content.start,
        col: 0,
    }];
    let mut x = 0;
    for g in Glyphs::new(buf, content, 0, opts) {
        let mut w = vis_width(&g, x, width);
        if x > 0 && (x >= width || x + w > width) {
            rows.push(RowStart {
                byte: g.span.start,
                col: g.col,
            });
            x = 0;
            w = vis_width(&g, 0, width);
        }
        x += w;
    }
    rows
}

/// Checkpoints of `content` every [`CHECKPOINT_COLS`] columns or so (the
/// eager reference the lazy cache is tested against).
#[cfg(test)]
pub(super) fn checkpoints(buf: &[u8], content: Span, opts: DisplayOptions) -> Vec<RowStart> {
    let mut out = vec![RowStart {
        byte: content.start,
        col: 0,
    }];
    let mut next = CHECKPOINT_COLS;
    for g in Glyphs::new(buf, content, 0, opts) {
        if g.col >= next {
            out.push(RowStart {
                byte: g.span.start,
                col: g.col,
            });
            next = g.col + CHECKPOINT_COLS;
        }
    }
    out
}

/// Hex column of byte `i` of a row (`i == 16` is just past the last byte).
pub(super) fn hex_x(i: usize) -> usize {
    if i >= HEX_ROW {
        return HEX_BYTES_X + HEX_ROW * 3;
    }
    HEX_BYTES_X + i * 3 + usize::from(i >= HEX_ROW / 2)
}

/// Byte index within a hex row shown at column `x` (hex or ascii part).
fn hex_index_at(x: usize) -> usize {
    if x < HEX_BYTES_X {
        0
    } else if x < HEX_ASCII_BAR_X {
        let rel = x - HEX_BYTES_X;
        let rel = if rel > (HEX_ROW / 2) * 3 {
            rel - 1
        } else {
            rel
        };
        rel / 3
    } else {
        x.saturating_sub(HEX_ASCII_X)
    }
}

/// A read-only layout view over the editor's buffer.
#[derive(Debug)]
pub(super) struct Layout<'a> {
    pub buf: &'a [u8],
    lines: &'a LineIndex,
    hex_start: Option<usize>,
    text_lines: usize,
    hex_rows: usize,
    pub opts: DisplayOptions,
    /// Wrap width, if soft wrap is on.
    pub wrap: Option<usize>,
    cache: &'a RowCache,
    /// Offsets of the empty points drawn in a cell of their own (sorted).
    /// The host lays out narrower by as many cells, so no row overflows.
    points: &'a [usize],
    /// The body's lines in the pretty view (`text_lines` are then the
    /// lines before it).
    pretty: Option<&'a PrettyMap>,
}

impl<'a> Layout<'a> {
    /// A layout of `buf`; the body from `hex_start` on is shown as hex.
    pub fn new(
        buf: &'a [u8],
        lines: &'a LineIndex,
        hex_start: Option<usize>,
        opts: DisplayOptions,
        wrap: Option<usize>,
        cache: &'a RowCache,
    ) -> Self {
        let hex_start = hex_start.filter(|h| *h <= buf.len());
        let (text_lines, hex_rows) = match hex_start {
            Some(h) => {
                let l = lines.line_of(h);
                let text = if lines.line_start(l) == Some(h) {
                    l
                } else {
                    l + 1
                };
                let body = buf.len() - h;
                (text, body.div_ceil(HEX_ROW).max(1))
            }
            None => (lines.line_count(), 0),
        };
        Self {
            buf,
            lines,
            hex_start,
            text_lines,
            hex_rows,
            opts,
            wrap: wrap.map(|w| w.max(1)),
            cache,
            points: &[],
            pretty: None,
        }
    }

    /// The layout with a cell before each offset of `points` (sorted).
    pub fn with_points(mut self, points: &'a [usize]) -> Self {
        self.points = points;
        self
    }

    /// The empty points drawn in `row`: from its start, up to its end on the
    /// line's last row (a wrap boundary, and a break the pretty view added,
    /// belongs to the later row).
    pub fn points_in(&self, row: &Row) -> &'a [usize] {
        if row.kind != RowKind::Text {
            return &[];
        }
        let from = self.points.partition_point(|p| *p < row.start);
        let to = self
            .points
            .partition_point(|p| *p < row.end || (row.last && !row.soft && *p == row.end));
        self.points.get(from..to).unwrap_or_default()
    }

    /// Cells the empty points of `row` take before the glyph at `offset`.
    fn lead(&self, row: &Row, offset: usize) -> usize {
        self.points_in(row).partition_point(|p| *p <= offset)
    }

    /// Draws the body on the lines of `map` (the pretty view). Kept to
    /// text whose body begins on a line of its own, as after every head.
    pub fn with_pretty(mut self, map: Option<&'a PrettyMap>) -> Self {
        let Some(map) = map.filter(|m| self.hex_start.is_none() && m.len() > 0) else {
            return self;
        };
        let first = self.lines.line_of(map.base());
        if self.lines.line_start(first) == Some(map.base()) {
            self.text_lines = first;
            self.pretty = Some(map);
        }
        self
    }

    /// Number of logical lines (text lines plus pretty lines or hex rows).
    pub fn line_count(&self) -> usize {
        self.text_lines + self.hex_rows + self.pretty.map_or(0, PrettyMap::len)
    }

    /// Empty cells before the text of `line`.
    fn indent(&self, line: usize) -> usize {
        match (self.pretty, line.checked_sub(self.text_lines)) {
            (Some(p), Some(i)) => p.indent(i, self.wrap),
            _ => 0,
        }
    }

    /// The wrap width of `line`: what its indentation leaves.
    fn wrap_of(&self, line: usize) -> Option<usize> {
        self.wrap.map(|w| (w - self.indent(line).min(w)).max(1))
    }

    /// The line of the raw text that `row` is part of (change marks are
    /// kept by it).
    pub fn raw_line(&self, row: &Row) -> usize {
        if self.pretty.is_some() && row.at.line >= self.text_lines {
            self.lines.line_of(row.start)
        } else {
            row.at.line
        }
    }

    /// True when cell `x` of `row` shows one of its bytes (not the
    /// indentation, not the room after the text).
    pub fn covers(&self, row: &Row, x: usize) -> bool {
        x >= row.indent && x < self.row_width(row)
    }

    /// The text line `line`, if it is one.
    pub fn text_line(&self, line: usize) -> Option<Line> {
        if line < self.text_lines {
            self.lines.line(self.buf, line)
        } else {
            self.pretty?.line(line - self.text_lines)
        }
    }

    /// Byte range of hex row `line`, if it is one.
    fn hex_line(&self, line: usize) -> Option<(usize, Span)> {
        let h = self.hex_start?;
        let j = line.checked_sub(self.text_lines)?;
        if j >= self.hex_rows {
            return None;
        }
        let start = h + j * HEX_ROW;
        Some((h, Span::new(start, (start + HEX_ROW).min(self.buf.len()))))
    }

    /// The line containing `offset`.
    pub fn line_of(&self, offset: usize) -> usize {
        if let Some(h) = self.hex_start {
            if offset >= h {
                let j = (offset - h) / HEX_ROW;
                return self.text_lines + j.min(self.hex_rows.saturating_sub(1));
            }
        }
        if let Some(p) = self.pretty.filter(|p| offset >= p.base()) {
            return self.text_lines + p.line_of(offset);
        }
        self.lines
            .line_of(offset)
            .min(self.text_lines.saturating_sub(1))
    }

    /// The start of wrapped row `sub` of `l` (line `line`) and the start of
    /// the row after it (`None` for the last row); `None` if there is no
    /// such row.
    fn wrapped_row(
        &self,
        line: usize,
        l: &Line,
        sub: usize,
    ) -> Option<(RowStart, Option<RowStart>)> {
        let first = RowStart {
            byte: l.content.start,
            col: 0,
        };
        let Some(w) = self.wrap_of(line) else {
            return (sub == 0).then_some((first, None));
        };
        if l.content.len() <= LONG_LINE {
            let rows = wrap_rows(self.buf, l.content, w, self.opts);
            return Some((*rows.get(sub)?, rows.get(sub + 1).copied()));
        }
        self.cache
            .with(self.buf, l.content, w, self.opts, Need::Row(sub + 1), |r| {
                Some((*r.starts.get(sub)?, r.starts.get(sub + 1).copied()))
            })
    }

    /// Rows in `line` (lays a long wrapped line out completely).
    pub fn rows_in(&self, line: usize) -> usize {
        let Some(l) = self.text_line(line) else {
            return 1;
        };
        match self.wrap_of(line) {
            None => 1,
            Some(w) if l.content.len() <= LONG_LINE => {
                wrap_rows(self.buf, l.content, w, self.opts).len()
            }
            Some(w) => self
                .cache
                .with(self.buf, l.content, w, self.opts, Need::All, |r| {
                    r.starts.len()
                }),
        }
        .max(1)
    }

    /// The row at `at`, if it exists.
    pub fn row(&self, at: Anchor) -> Option<Row> {
        if let Some((h, span)) = self.hex_line(at.line) {
            return (at.sub == 0).then_some(Row {
                at,
                kind: RowKind::Hex,
                start: span.start,
                end: span.end,
                col: 0,
                last: true,
                ending: Span::empty(span.end),
                hex_base: h,
                indent: 0,
                soft: false,
            });
        }
        let l = self.text_line(at.line)?;
        let (rs, next) = self.wrapped_row(at.line, &l, at.sub)?;
        let end = next.map_or(l.content.end, |n| n.byte);
        let last = next.is_none();
        Some(Row {
            at,
            kind: RowKind::Text,
            start: rs.byte,
            end,
            col: rs.col,
            last,
            ending: if last { l.ending } else { Span::empty(end) },
            hex_base: 0,
            indent: self.indent(at.line),
            soft: last
                && self.pretty.is_some_and(|p| end >= p.base())
                && l.ending.is_empty()
                && end < self.buf.len(),
        })
    }

    /// The row showing `offset` (a wrap boundary belongs to the later row).
    pub fn row_of(&self, offset: usize) -> Row {
        let line = self.line_of(offset);
        let sub = match (self.text_line(line), self.wrap_of(line)) {
            (Some(l), Some(w)) if l.content.len() <= LONG_LINE => {
                wrap_rows(self.buf, l.content, w, self.opts)
                    .partition_point(|r| r.byte <= offset)
                    .saturating_sub(1)
            }
            (Some(l), Some(w)) => {
                self.cache
                    .with(self.buf, l.content, w, self.opts, Need::Byte(offset), |r| {
                        r.starts
                            .partition_point(|s| s.byte <= offset)
                            .saturating_sub(1)
                    })
            }
            _ => 0,
        };
        self.row(Anchor { line, sub })
            .or_else(|| self.row(Anchor { line, sub: 0 }))
            .unwrap_or(Row {
                at: Anchor { line, sub: 0 },
                kind: RowKind::Text,
                start: 0,
                end: 0,
                col: 0,
                last: true,
                ending: Span::empty(0),
                hex_base: 0,
                indent: 0,
                soft: false,
            })
    }

    /// The anchor of the row showing `offset`.
    pub fn anchor_of(&self, offset: usize) -> Anchor {
        self.row_of(offset).at
    }

    /// Clamps `a` to an existing row.
    pub fn clamp(&self, a: Anchor) -> Anchor {
        let line = a.line.min(self.line_count().saturating_sub(1));
        if line == a.line && self.row(a).is_some() {
            return a;
        }
        Anchor {
            line,
            sub: self.rows_in(line) - 1,
        }
    }

    /// The row after `a`.
    pub fn next(&self, a: Anchor) -> Option<Anchor> {
        let below = Anchor {
            line: a.line,
            sub: a.sub + 1,
        };
        if self.wrap.is_some() && self.row(below).is_some() {
            Some(below)
        } else if a.line + 1 < self.line_count() {
            Some(Anchor {
                line: a.line + 1,
                sub: 0,
            })
        } else {
            None
        }
    }

    /// The row before `a`.
    pub fn prev(&self, a: Anchor) -> Option<Anchor> {
        if a.sub > 0 {
            Some(Anchor {
                line: a.line,
                sub: a.sub - 1,
            })
        } else if a.line > 0 {
            let line = a.line - 1;
            Some(Anchor {
                line,
                sub: self.rows_in(line) - 1,
            })
        } else {
            None
        }
    }

    /// `n` rows after `a` (stops at the last row).
    pub fn advance(&self, a: Anchor, n: usize) -> Anchor {
        self.advance_counted(a, n).0
    }

    /// `n` rows after `a` (stops at the last row), and how many rows it
    /// actually moved.
    pub fn advance_counted(&self, mut a: Anchor, n: usize) -> (Anchor, usize) {
        for i in 0..n {
            match self.next(a) {
                Some(b) => a = b,
                None => return (a, i),
            }
        }
        (a, n)
    }

    /// `n` rows before `a` (stops at the first row).
    pub fn retreat(&self, mut a: Anchor, n: usize) -> Anchor {
        for _ in 0..n {
            match self.prev(a) {
                Some(b) => a = b,
                None => break,
            }
        }
        a
    }

    /// The last row.
    pub fn last_anchor(&self) -> Anchor {
        let line = self.line_count().saturating_sub(1);
        Anchor {
            line,
            sub: self.rows_in(line) - 1,
        }
    }

    /// The furthest scroll position that still fills `height` rows.
    pub fn max_top(&self, height: usize) -> Anchor {
        self.retreat(self.last_anchor(), height.saturating_sub(1))
    }

    /// Glyphs of a text row placed in x order, limited to those reaching
    /// into `[x_from, x_to)`.
    pub fn place(&self, row: &Row, x_from: usize, x_to: usize) -> Vec<Placed> {
        self.place_clipped(row, x_from, x_to).0
    }

    /// [`place`](Self::place), plus whether the row has content at or past
    /// `x_to` (it is cut off on the right).
    pub fn place_clipped(&self, row: &Row, x_from: usize, x_to: usize) -> (Vec<Placed>, bool) {
        let mut out = Vec::new();
        if row.kind != RowKind::Text {
            return (out, false);
        }
        let ind = row.indent;
        match self.wrap_of(row.at.line) {
            Some(width) => {
                let mut x = 0;
                for g in Glyphs::new(self.buf, Span::new(row.start, row.end), row.col, self.opts) {
                    let at = ind + x + self.lead(row, g.span.start);
                    if at >= x_to {
                        return (out, true);
                    }
                    let w = vis_width(&g, x, width);
                    if at + w > x_from {
                        out.push(Placed { glyph: g, x: at, w });
                    }
                    x += w;
                }
                (out, ind + x + self.lead(row, row.end) > x_to)
            }
            None => {
                let before = ind + self.points_in(row).len();
                let from = self.seek_col(row, x_from.saturating_sub(before));
                for g in Glyphs::new(self.buf, Span::new(from.byte, row.end), from.col, self.opts) {
                    let left = ind + self.lead(row, g.span.start);
                    if left + g.col >= x_to {
                        return (out, true);
                    }
                    let clipped = left + g.end_col() > x_to;
                    if left + g.end_col() > x_from {
                        out.push(Placed {
                            glyph: g,
                            x: left + g.col,
                            w: g.width,
                        });
                    }
                    if clipped {
                        return (out, true);
                    }
                }
                (out, false)
            }
        }
    }

    /// The last checkpoint of a no-wrap row at or before column `x`.
    fn seek_col(&self, row: &Row, x: usize) -> RowStart {
        self.seek(row, Need::Col(x), |r| r.col <= x)
    }

    /// The last checkpoint of a no-wrap row at or before byte `offset`.
    fn seek_byte(&self, row: &Row, offset: usize) -> RowStart {
        self.seek(row, Need::Byte(offset), |r| r.byte <= offset)
    }

    fn seek(&self, row: &Row, need: Need, before: impl Fn(&RowStart) -> bool) -> RowStart {
        let first = RowStart {
            byte: row.start,
            col: row.col,
        };
        if row.end - row.start <= LONG_LINE || row.kind != RowKind::Text {
            return first;
        }
        let content = Span::new(row.start, row.end);
        self.cache
            .with(self.buf, content, CHECKPOINT_KEY, self.opts, need, |r| {
                let i = r.starts.partition_point(&before);
                r.starts.get(i.checked_sub(1)?).copied()
            })
            .unwrap_or(first)
    }

    /// Row x of the cursor at `offset` (which must lie in `row`). At an
    /// empty point the cursor stands on the point's own cell.
    pub fn x_of(&self, row: &Row, offset: usize) -> usize {
        let lead = self.points_in(row).partition_point(|p| *p < offset);
        lead + match row.kind {
            RowKind::Hex => hex_x(offset.saturating_sub(row.start)),
            RowKind::Text => match self.wrap_of(row.at.line) {
                Some(width) => {
                    let mut x = 0;
                    for g in
                        Glyphs::new(self.buf, Span::new(row.start, row.end), row.col, self.opts)
                    {
                        if g.span.start >= offset {
                            break;
                        }
                        x += vis_width(&g, x, width);
                    }
                    row.indent + x
                }
                None => row.indent + self.col_from(self.seek_byte(row, offset), row.end, offset),
            },
        }
    }

    /// Line column of the glyph at `offset`, walking from `from`.
    fn col_from(&self, from: RowStart, end: usize, offset: usize) -> usize {
        let mut it = Glyphs::new(self.buf, Span::new(from.byte, end), from.col, self.opts);
        loop {
            if it.offset() >= offset {
                break it.col();
            }
            if it.next().is_none() {
                break it.col();
            }
        }
    }

    /// Display column of `offset` within its line (hex rows: the byte
    /// index in the row). Costs the row, not the line.
    pub fn col_of(&self, offset: usize) -> usize {
        let row = self.row_of(offset);
        match (row.kind, self.wrap) {
            (RowKind::Hex, _) => offset.saturating_sub(row.start),
            (RowKind::Text, None) => self.col_from(self.seek_byte(&row, offset), row.end, offset),
            (RowKind::Text, Some(_)) => self.col_from(
                RowStart {
                    byte: row.start,
                    col: row.col,
                },
                row.end,
                offset,
            ),
        }
    }

    /// The offset shown at row x `x`: the glyph covering it, or the row end.
    /// On a wrapped row that is not the last, "past the end" is the last
    /// glyph, so the cursor stays on the row that was clicked (and so on a
    /// row the pretty view ended).
    pub fn offset_at_x(&self, row: &Row, x: usize) -> usize {
        match row.kind {
            RowKind::Hex => {
                let len = row.end - row.start;
                let is_end = row.end == self.buf.len();
                let i = hex_index_at(x);
                let i = if is_end {
                    i.min(len)
                } else {
                    i.min(len.saturating_sub(1))
                };
                row.start + i
            }
            RowKind::Text => {
                if x < row.indent {
                    return row.start;
                }
                // An empty point's own cell.
                let on = |p: &&usize| self.x_of(row, **p) == x;
                if let Some(p) = self.points_in(row).iter().find(on) {
                    return *p;
                }
                let placed = self.place(row, x, x.saturating_add(1));
                if let Some(p) = placed.first() {
                    return p.glyph.span.start;
                }
                if row.last && !row.soft {
                    return row.end;
                }
                // Past the end of a non-last wrapped row: its last glyph.
                let mut last = row.start;
                for g in Glyphs::new(self.buf, Span::new(row.start, row.end), row.col, self.opts) {
                    last = g.span.start;
                }
                last
            }
        }
    }

    /// Width of a row's content in cells (no-wrap: line columns).
    pub fn row_width(&self, row: &Row) -> usize {
        match row.kind {
            RowKind::Hex => HEX_ASCII_X + (row.end - row.start) + 1,
            RowKind::Text => {
                let at_end = self.points_in(row).last() == Some(&row.end);
                self.x_of(row, row.end) + usize::from(at_end)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lay<'a>(
        buf: &'a [u8],
        idx: &'a LineIndex,
        cache: &'a RowCache,
        wrap: Option<usize>,
    ) -> Layout<'a> {
        Layout::new(buf, idx, None, DisplayOptions::default(), wrap, cache)
    }

    #[test]
    fn wrap_rows_break_before_glyphs_that_do_not_fit() {
        let buf = "abcd日ef".as_bytes();
        let rows = wrap_rows(buf, Span::new(0, buf.len()), 5, DisplayOptions::default());
        // "abcd" + 日 (2 cells) would be 6 > 5 → 日 starts row 2.
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1], RowStart { byte: 4, col: 4 });
        // An escape wider than the row still gets placed (clipped).
        let rows = wrap_rows(b"\x00\x00", Span::new(0, 2), 3, DisplayOptions::default());
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn rows_walk_and_cursor_mapping_with_wrap() {
        let buf = b"0123456789\nab";
        let idx = LineIndex::new(buf);
        let cache = RowCache::new();
        let l = lay(buf, &idx, &cache, Some(4));
        assert_eq!(l.rows_in(0), 3);
        assert_eq!(l.line_count(), 2);
        let a = l.advance(Anchor::default(), 3);
        assert_eq!(a, Anchor { line: 1, sub: 0 });
        assert_eq!(l.retreat(a, 1), Anchor { line: 0, sub: 2 });
        assert_eq!(l.advance(a, 10), a);
        assert_eq!(l.advance_counted(Anchor::default(), 10).1, 3);
        // Offset 4 starts row 1 (a wrap boundary belongs to the later row).
        let r = l.row_of(4);
        assert_eq!((r.at, r.start, r.end), (Anchor { line: 0, sub: 1 }, 4, 8));
        assert_eq!(l.x_of(&r, 6), 2);
        assert_eq!(l.col_of(6), 6);
        assert_eq!(l.offset_at_x(&r, 2), 6);
        // Past the end of a non-last row: its last glyph.
        assert_eq!(l.offset_at_x(&r, 9), 7);
        // Past the end of the last row: the line end.
        let r = l.row_of(9);
        assert_eq!(l.offset_at_x(&r, 9), 10);
        assert_eq!(l.max_top(2), Anchor { line: 0, sub: 2 });
    }

    /// Empty points take a cell each; every other glyph keeps its own cell
    /// and maps back to its byte, with and without wrap.
    #[test]
    fn empty_points_have_a_cell_and_every_offset_maps_back() {
        let buf = b"a=&b=&c=1";
        let idx = LineIndex::new(buf);
        for wrap in [None, Some(4)] {
            let cache = RowCache::new();
            let points = [2, 5, 9];
            let l = lay(buf, &idx, &cache, wrap).with_points(&points);
            for off in 0..=buf.len() {
                let row = l.row_of(off);
                let x = l.x_of(&row, off);
                assert_eq!(l.offset_at_x(&row, x), off, "{wrap:?} {off} at {x}");
            }
            // The glyph after a point stands one cell further right.
            let row = l.row_of(2);
            let placed = l.place(&row, 0, 40);
            let amp = placed.iter().find(|p| p.glyph.span.start == 2);
            assert_eq!(amp.map(|p| p.x), Some(l.x_of(&row, 2) + 1), "{wrap:?}");
        }
    }

    /// Empty points in the pretty view: each stands in one row only (a break
    /// the view added belongs to the row after it), and every offset that is
    /// drawn maps back to itself.
    #[test]
    fn empty_points_in_the_pretty_view_map_back() {
        let head = "POST / HTTP/1.1\r\nContent-Type: application/json\r\n\r\n";
        let body = "{\"a\":\"\",\"b\": 12,\n \"c\":[true,{\"d\":\"\"}]}";
        let msg = hexe_core::http::HttpMessage::request(format!("{head}{body}").into_bytes());
        let pretty = super::super::pretty::compute(&msg);
        let map = pretty.map().unwrap();
        let buf = msg.as_bytes();
        let idx = LineIndex::new(buf);
        let at = |s: &str| head.len() + body.find(s).unwrap();
        // Nothing in a string; at breaks the view added; at the end of a
        // line with hidden whitespace after it; at the end of the message.
        let points = [
            at("\"\"") + 1,
            at("\"b\""),
            at(",\n") + 1,
            at("true"),
            at("{\"d\""),
            buf.len(),
        ];
        assert!(points.is_sorted());
        for wrap in [None, Some(12), Some(4)] {
            let cache = RowCache::new();
            let l = lay(buf, &idx, &cache, wrap)
                .with_points(&points)
                .with_pretty(Some(map));
            assert!(l.line_count() > idx.line_count() + 4, "drawn pretty");
            let mut seen = Vec::new();
            let mut a = Some(Anchor::default());
            while let Some(here) = a {
                let row = l.row(here).unwrap();
                seen.extend_from_slice(l.points_in(&row));
                a = l.next(here);
            }
            assert_eq!(seen, points, "{wrap:?}: each once, in order");
            for off in map.base()..=buf.len() {
                if map.gap_at(off).is_some_and(|g| off > g.start) {
                    continue; // hidden whitespace has no cell
                }
                let row = l.row_of(off);
                let x = l.x_of(&row, off);
                assert_eq!(l.offset_at_x(&row, x), off, "{wrap:?} {off} at {x}");
            }
        }
    }

    #[test]
    fn hex_rows_map_both_columns() {
        let mut buf = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
        let h = buf.len();
        buf.extend(0u8..40);
        let idx = LineIndex::new(&buf);
        let cache = RowCache::new();
        let l = Layout::new(&buf, &idx, Some(h), DisplayOptions::default(), None, &cache);
        assert_eq!(l.line_count(), 2 + 3);
        assert_eq!(l.line_of(h), 2);
        assert_eq!(l.line_of(h + 17), 3);
        let r = l.row(Anchor { line: 3, sub: 0 }).unwrap();
        assert_eq!((r.start, r.end, r.kind), (h + 16, h + 32, RowKind::Hex));
        for i in 0..16 {
            assert_eq!(l.offset_at_x(&r, hex_x(i)), h + 16 + i);
            assert_eq!(l.offset_at_x(&r, hex_x(i) + 1), h + 16 + i);
            assert_eq!(l.offset_at_x(&r, HEX_ASCII_X + i), h + 16 + i);
            assert_eq!(l.x_of(&r, h + 16 + i), hex_x(i));
        }
        assert_eq!(hex_x(8), 35);
        // The last row may place the cursor at the very end.
        let r = l.row(Anchor { line: 4, sub: 0 }).unwrap();
        assert_eq!(l.offset_at_x(&r, 200), buf.len());
    }

    /// A long line with tabs, wide characters and escapes.
    fn long_line(n: usize) -> Vec<u8> {
        let mut v = Vec::new();
        let mut i = 0;
        while v.len() < n {
            match i % 11 {
                0 => v.push(b'\t'),
                3 => v.extend_from_slice("日".as_bytes()),
                7 => v.push(0x01),
                _ => v.push(b'x'),
            }
            i += 1;
        }
        v
    }

    #[test]
    fn checkpoints_give_identical_placement() {
        let line = long_line(20_000);
        let idx = LineIndex::new(&line);
        let cache = RowCache::new();
        let a = lay(&line, &idx, &cache, None);
        let row = a.row(Anchor::default()).unwrap();
        let eager = checkpoints(&line, Span::new(0, line.len()), DisplayOptions::default());
        let full = a.x_of(&row, line.len());
        for x in [0, 1, 700, 5000, full - 3, full + 40] {
            let p = a.place(&row, x, x + 40);
            // Reference: walk every glyph from the line start.
            let want: Vec<Placed> = Glyphs::new(
                &line,
                Span::new(0, line.len()),
                0,
                DisplayOptions::default(),
            )
            .filter(|g| g.end_col() > x && g.col < x + 40)
            .map(|g| Placed {
                glyph: g,
                x: g.col,
                w: g.width,
            })
            .collect();
            assert_eq!(p, want, "x={x}");
        }
        for off in [0, 3, 9999, line.len()] {
            let mut it = Glyphs::new(&line, Span::new(0, off), 0, DisplayOptions::default());
            it.by_ref().for_each(drop);
            assert_eq!(a.x_of(&row, off), it.col());
        }
        // Lazily built checkpoints equal the eager ones once complete.
        let lazy = cache.with(
            &line,
            Span::new(0, line.len()),
            CHECKPOINT_KEY,
            DisplayOptions::default(),
            Need::All,
            |r| r.starts.clone(),
        );
        assert_eq!(lazy, eager);
    }

    #[test]
    fn lazy_wrap_matches_eager_and_survives_edits() {
        let opts = DisplayOptions::default();
        let mut line = long_line(60_000);
        line.extend_from_slice(b"\nshort\n");
        for width in [1, 7, 80] {
            let mut buf = line.clone();
            let mut cache = RowCache::new();
            let mut idx = LineIndex::new(&buf);
            // Touch the start only, then a far row, then everything.
            {
                let l = lay(&buf, &idx, &cache, Some(width));
                assert!(l.row(Anchor { line: 0, sub: 3 }).is_some());
                let _ = l.row_of(40_000);
            }
            for (at, del, ins) in [
                (30_000usize, 0usize, &b"yy\t"[..]),
                (10, 5, &b""[..]),
                (59_990, 1, "é".as_bytes()),
                (0, 0, &b"\x00"[..]),
            ] {
                let old = Span::new(at, at + del);
                let mut next = buf[..at].to_vec();
                next.extend_from_slice(ins);
                next.extend_from_slice(&buf[at + del..]);
                buf = next;
                idx.apply_edit(&buf, old, ins.len());
                cache.edit(old, ins.len());
                let l = lay(&buf, &idx, &cache, Some(width));
                let content = l.text_line(0).unwrap().content;
                let eager = wrap_rows(&buf, content, width, opts);
                // Partial queries agree with the eager layout...
                let r = l.row_of(at + ins.len());
                let sub = eager
                    .partition_point(|s| s.byte <= at + ins.len())
                    .saturating_sub(1);
                assert_eq!(r.at.sub, sub, "width {width} edit at {at}");
                assert_eq!(r.start, eager[sub].byte);
                // ...and the completed layout is identical.
                assert_eq!(l.rows_in(0), eager.len(), "width {width} edit at {at}");
                for (i, s) in eager.iter().enumerate().step_by(97) {
                    let row = l.row(Anchor { line: 0, sub: i }).unwrap();
                    assert_eq!((row.start, row.col), (s.byte, s.col));
                }
                // The short line after it moved along.
                let c = l.text_line(1).unwrap().content;
                assert_eq!(&buf[c.start..c.end], b"short");
            }
        }
    }

    #[test]
    fn edits_keep_the_prefix_and_move_later_lines() {
        let mut buf = long_line(10_000);
        buf.push(b'\n');
        let second = buf.len();
        buf.extend(long_line(10_000));
        let idx = LineIndex::new(&buf);
        let mut cache = RowCache::new();
        {
            let l = lay(&buf, &idx, &cache, Some(50));
            assert!(l.rows_in(0) > 1 && l.rows_in(1) > 1);
        }
        assert_eq!(cache.len(), 2);
        // An edit in line 0 keeps both entries (line 1 moves by +3).
        cache.edit(Span::new(5000, 5000), 3);
        assert_eq!(cache.len(), 2);
        assert!(cache.lock().contains_key(&(second + 3, 50)));
        // An edit across the line break drops the second line.
        cache.edit(Span::new(second + 1, second + 4), 0);
        assert_eq!(cache.len(), 1);
        cache.retain_mode(CHECKPOINT_KEY);
        assert_eq!(cache.len(), 0);
    }

    // ---- QA (C3 re-review): lazy vs eager under random edits -------------------

    use proptest::prelude::*;

    /// Byte atoms that stress glyph boundaries: tabs (column-dependent),
    /// wide chars, escapes, UTF-8 that a neighbouring edit can complete or
    /// break, and lone CRs.
    const ATOMS: &[&[u8]] = &[
        b"x",
        b"x",
        b"x",
        b"\t",
        "日".as_bytes(),
        b"\x01",
        "é".as_bytes(),
        b"\xff",
        b"\xe2\x82",
        b"\xac",
        b"\r",
        b" ",
    ];

    fn atoms(ix: &[usize]) -> Vec<u8> {
        ix.iter()
            .flat_map(|i| ATOMS[i % ATOMS.len()])
            .copied()
            .collect()
    }

    /// A line of `len` bytes cycling through `pattern`.
    fn cycled(pattern: &[usize], len: usize) -> Vec<u8> {
        let unit = atoms(pattern);
        unit.iter().copied().cycle().take(len).collect()
    }

    #[derive(Debug, Clone)]
    struct Edit {
        at: u16,
        del: usize,
        ins: Vec<usize>,
        newline: Option<bool>,
    }

    fn arb_edit() -> impl Strategy<Value = Edit> {
        (
            any::<u16>(),
            0usize..12,
            proptest::collection::vec(0usize..64, 0..4),
            proptest::option::of(any::<bool>()),
        )
            .prop_map(|(at, del, ins, newline)| Edit {
                at,
                del,
                ins,
                newline,
            })
    }

    fn frac(len: usize, f: u16) -> usize {
        len * usize::from(f) / usize::from(u16::MAX)
    }

    /// Line column of `offset` by walking every glyph of the line.
    fn eager_col(buf: &[u8], content: Span, offset: usize) -> usize {
        let mut it = Glyphs::new(buf, content, 0, DisplayOptions::default());
        while it.offset() < offset {
            if it.next().is_none() {
                break;
            }
        }
        it.col()
    }

    /// Compares one partial query against the eager layout and a fresh
    /// (empty) cache; the query also extends the persisted cache partially.
    fn probe(
        buf: &[u8],
        idx: &LineIndex,
        cache: &RowCache,
        wrap: Option<usize>,
        offset: usize,
        x: usize,
    ) -> Result<(), TestCaseError> {
        let opts = DisplayOptions::default();
        let l = lay(buf, idx, cache, wrap);
        let fresh_cache = RowCache::new();
        let fresh = lay(buf, idx, &fresh_cache, wrap);
        let row = l.row_of(offset);
        prop_assert_eq!(row, fresh.row_of(offset), "row_of({})", offset);
        let content = l.text_line(row.at.line).map(|t| t.content);
        if let (Some(content), Some(w)) = (content, wrap) {
            let eager = wrap_rows(buf, content, w, opts);
            let sub = eager
                .partition_point(|s| s.byte <= offset)
                .saturating_sub(1);
            prop_assert_eq!(row.at.sub, sub);
            prop_assert_eq!((row.start, row.col), (eager[sub].byte, eager[sub].col));
        }
        if let (Some(content), None) = (content, wrap) {
            let off = offset.clamp(content.start, content.end);
            prop_assert_eq!(l.x_of(&row, off), eager_col(buf, content, off));
        }
        prop_assert_eq!(l.x_of(&row, offset), fresh.x_of(&row, offset));
        // Click mapping: the offset shown at a column.
        prop_assert_eq!(
            l.offset_at_x(&row, x),
            fresh.offset_at_x(&row, x),
            "x={}",
            x
        );
        prop_assert_eq!(l.place(&row, x, x + 40), fresh.place(&row, x, x + 40));
        Ok(())
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(32))]

        /// The lazy, edit-aware row cache gives exactly the eager layout
        /// after any sequence of edits (inside long lines, across line
        /// breaks, completing or breaking UTF-8 next to cached row starts),
        /// with partially scanned lines and several wrap widths cached at
        /// once; queries in between leave the cache in random partial
        /// states. Long lines exceed SCAN_CHUNK so partial scans happen.
        #[test]
        fn lazy_layout_matches_eager_across_edits_and_widths(
            lines in proptest::collection::vec(
                (proptest::collection::vec(0usize..64, 1..9), prop_oneof![0usize..40, 17_000usize..40_000]),
                1..4,
            ),
            crlf: bool,
            widths in proptest::collection::vec(proptest::option::of(1usize..90), 1..3),
            edits in proptest::collection::vec(arb_edit(), 1..8),
            probes in proptest::collection::vec((any::<u16>(), 0usize..20_000), 1..5),
        ) {
            let sep: &[u8] = if crlf { b"\r\n" } else { b"\n" };
            let mut buf = Vec::new();
            for (i, (pat, len)) in lines.iter().enumerate() {
                if i > 0 {
                    buf.extend_from_slice(sep);
                }
                buf.extend(cycled(pat, *len));
            }
            let mut idx = LineIndex::new(&buf);
            let mut cache = RowCache::new();
            for (k, e) in edits.iter().enumerate() {
                // Partial queries in every mode before the edit.
                for (i, (f, x)) in probes.iter().enumerate() {
                    let wrap = widths[(i + k) % widths.len()];
                    probe(&buf, &idx, &cache, wrap, frac(buf.len(), *f), *x)?;
                }
                let start = frac(buf.len(), e.at);
                let old = Span::new(start, (start + e.del).min(buf.len()));
                let mut ins = atoms(&e.ins);
                match e.newline {
                    Some(true) => ins.extend_from_slice(b"\n"),
                    Some(false) => ins = [&b"\r\n"[..], &ins].concat(),
                    None => {}
                }
                let mut next = buf[..old.start].to_vec();
                next.extend_from_slice(&ins);
                next.extend_from_slice(&buf[old.end..]);
                buf = next;
                idx.apply_edit(&buf, old, ins.len());
                cache.edit(old, ins.len());
                prop_assert_eq!(&idx, &LineIndex::new(&buf));
                // Right after the edit: around it, and elsewhere.
                for (i, (f, x)) in probes.iter().enumerate() {
                    let wrap = widths[(i + k + 1) % widths.len()];
                    let near = (start + ins.len()).min(buf.len());
                    probe(&buf, &idx, &cache, wrap, near, *x)?;
                    probe(&buf, &idx, &cache, wrap, near.saturating_sub(5), *x)?;
                    probe(&buf, &idx, &cache, wrap, frac(buf.len(), *f), *x)?;
                }
            }
            // Finally every line, completely, in every mode.
            for wrap in &widths {
                let l = lay(&buf, &idx, &cache, *wrap);
                for line in 0..l.line_count() {
                    let Some(t) = l.text_line(line) else { continue };
                    let opts = DisplayOptions::default();
                    match wrap {
                        Some(w) => {
                            let eager = wrap_rows(&buf, t.content, *w, opts);
                            prop_assert_eq!(l.rows_in(line), eager.len());
                            if t.content.len() > LONG_LINE {
                                let lazy = cache.with(&buf, t.content, *w, opts, Need::All, |r| r.starts.clone());
                                prop_assert_eq!(lazy, eager);
                            }
                        }
                        None if t.content.len() > LONG_LINE => {
                            let lazy = cache.with(&buf, t.content, CHECKPOINT_KEY, opts, Need::All, |r| r.starts.clone());
                            prop_assert_eq!(lazy, checkpoints(&buf, t.content, opts));
                        }
                        None => {}
                    }
                }
            }
        }
    }
}
