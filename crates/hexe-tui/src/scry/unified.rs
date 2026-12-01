//! The unified (one-pane) diff layout: line-oriented `-` / `+` / context
//! rows derived from the byte hunks of a [`Comparison`].
//!
//! Bytes stay authoritative: every [`Row`] is a byte range of one side
//! plus the hunk ranges that fall inside it ([`Mark`]s); drawing goes
//! through the editor's escape model, so nothing here decodes or mutates
//! anything.
//!
//! # Grouping
//!
//! Each hunk touches a set of lines on each side (the lines its bytes
//! fall in; an empty range touches the line it sits in, unless it is a
//! pure line insertion or removal at a line start). Hunks whose touched
//! lines overlap or meet are one *block*: its left lines are shown as `-`
//! rows, then its right lines as `+` rows. Between blocks everything is
//! equal on both sides; [`CONTEXT`] lines around each block are shown and
//! longer gaps fold into one `⋯ N unchanged lines` row. Two blocks whose
//! gap is not byte-identical on both sides (a hunk boundary that ends one
//! side mid-line and the other on a line start) are merged, so a context
//! row always stands for the same bytes on both sides. Past [`MAX_ROWS`]
//! rows the rest is counted, not built (an 8 MiB coarse diff never builds
//! millions of rows).

use std::ops::Range;

use hexe_core::compare::{ChangeKind, Comparison, Side};

/// Unchanged lines shown before and after each block.
pub const CONTEXT: usize = 3;
/// Most rows built.
pub const MAX_ROWS: usize = 20_000;
/// Most screen lines one row soft-wraps to; the rest of a longer line is
/// cut (`›`), which bounds the work a frame or a scroll does per row.
pub const MAX_WRAP: usize = 200;

/// What a row shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    /// An unchanged line (the same bytes on both sides; drawn from the left).
    Context,
    /// A line of item A (left) in a changed block.
    Removed,
    /// A line of item B (right) in a changed block.
    Added,
    /// Unchanged lines left out (`⋯ N unchanged lines`).
    Fold,
}

impl RowKind {
    /// The sign column: ` `, `-`, `+`, `⋯`.
    pub fn sign(self) -> &'static str {
        match self {
            RowKind::Context => " ",
            RowKind::Removed => "-",
            RowKind::Added => "+",
            RowKind::Fold => "⋯",
        }
    }
}

/// A changed byte range inside a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    /// The bytes (within the row's span, never empty).
    pub range: Range<usize>,
    /// What changed.
    pub kind: ChangeKind,
    /// Index of the hunk.
    pub hunk: usize,
}

/// One line of the unified view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// What it shows.
    pub kind: RowKind,
    /// Which side's bytes `span` indexes (left for context rows).
    pub side: Side,
    /// The bytes shown: the line's content, plus its terminator when a
    /// hunk changes that.
    pub span: Range<usize>,
    /// Changed ranges inside `span`.
    pub marks: Vec<Mark>,
    /// 1-based line number on the left, for context and removed rows.
    pub left_no: Option<usize>,
    /// 1-based line number on the right, for context and added rows.
    pub right_no: Option<usize>,
    /// The line is the last of its side and has no line break.
    pub no_newline: bool,
    /// For [`RowKind::Fold`]: how many lines it stands for.
    pub hidden: usize,
}

impl Row {
    fn fold(hidden: usize) -> Self {
        Self {
            kind: RowKind::Fold,
            side: Side::Left,
            span: 0..0,
            marks: Vec::new(),
            left_no: None,
            right_no: None,
            no_newline: false,
            hidden,
        }
    }
}

/// The unified rows of a comparison.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Unified {
    /// The rows, top to bottom.
    pub rows: Vec<Row>,
    /// For each hunk, the first row showing it (`None`: past [`MAX_ROWS`],
    /// not built).
    pub hunk_rows: Vec<Option<usize>>,
    /// Lines past [`MAX_ROWS`] that were not built.
    pub truncated: usize,
    /// Digits of the largest line number shown (at least one).
    pub num_width: usize,
}

impl Unified {
    /// Cells of the gutter: both line numbers, the sign and the spaces.
    pub fn gutter_width(&self) -> usize {
        2 * self.num_width.max(1) + 4
    }

    /// The first changed byte of hunk `hunk` in its first row, if built.
    pub fn hunk_start(&self, hunk: usize) -> Option<(usize, usize)> {
        let row = (*self.hunk_rows.get(hunk)?)?;
        let at = self
            .rows
            .get(row)?
            .marks
            .iter()
            .find(|m| m.hunk == hunk)
            .map_or(0, |m| m.range.start);
        Some((row, at))
    }
}

/// One screen line of a soft-wrapped row: its bytes and the display column
/// (from the line start) its first glyph sits at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    /// The bytes on this screen line.
    pub range: Range<usize>,
    /// Display column of the first glyph (tabs expand from it).
    pub col: usize,
}

/// A row soft-wrapped to a width.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wrapped {
    /// The screen lines, at least one.
    pub segments: Vec<Segment>,
    /// More bytes followed than [`MAX_WRAP`] lines hold (cut with `›`).
    pub cut: bool,
}

/// `row` (whose span indexes `src`) soft-wrapped to `cols` content cells
/// (`0`: unknown yet, no wrapping). Folds are one line.
pub fn wrap(row: &Row, src: &[u8], cols: usize) -> Wrapped {
    let one = |range: Range<usize>| Wrapped {
        segments: vec![Segment { range, col: 0 }],
        cut: false,
    };
    if row.kind == RowKind::Fold || cols == 0 {
        return one(row.span.clone());
    }
    let span = hexe_core::http::Span::new(row.span.start, row.span.end);
    let opts = hexe_core::http::display::DisplayOptions::default();
    let mut segments = Vec::new();
    let (mut start, mut start_col, mut w) = (row.span.start, 0usize, 0usize);
    for g in hexe_core::http::display::Glyphs::new(src, span, 0, opts) {
        if w > 0 && w + g.width > cols {
            segments.push(Segment {
                range: start..g.span.start,
                col: start_col,
            });
            if segments.len() >= MAX_WRAP {
                return Wrapped {
                    segments,
                    cut: true,
                };
            }
            (start, start_col, w) = (g.span.start, g.col, 0);
        }
        w += g.width;
    }
    segments.push(Segment {
        range: start..row.span.end.max(start),
        col: start_col,
    });
    Wrapped {
        segments,
        cut: false,
    }
}

/// Line starts of one side. Lines split on LF; a buffer ending in LF has
/// no empty last line, and an empty buffer has no lines.
struct Lines<'a> {
    bytes: &'a [u8],
    starts: Vec<usize>,
}

impl<'a> Lines<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        let mut starts = Vec::new();
        if !bytes.is_empty() {
            starts.push(0);
            for (i, b) in bytes.iter().enumerate() {
                if *b == b'\n' && i + 1 < bytes.len() {
                    starts.push(i + 1);
                }
            }
        }
        Self { bytes, starts }
    }

    fn count(&self) -> usize {
        self.starts.len()
    }

    fn len(&self) -> usize {
        self.bytes.len()
    }

    /// Byte offset where line `i` starts (the buffer end past the last).
    fn start(&self, i: usize) -> usize {
        self.starts.get(i).copied().unwrap_or(self.bytes.len())
    }

    /// Byte offset just past line `i`'s terminator.
    fn end(&self, i: usize) -> usize {
        self.start(i.saturating_add(1))
    }

    /// Line `i` without its terminator (`\n` or `\r\n`).
    fn content(&self, i: usize) -> Range<usize> {
        let (s, mut e) = (self.start(i), self.end(i));
        if e > s && self.bytes.get(e - 1) == Some(&b'\n') {
            e -= 1;
            if e > s && self.bytes.get(e - 1) == Some(&b'\r') {
                e -= 1;
            }
        }
        s..e
    }

    /// True if line `i` ends without a line break.
    fn no_newline(&self, i: usize) -> bool {
        let e = self.end(i);
        e > self.start(i) && self.bytes.get(e - 1) != Some(&b'\n')
    }

    /// The line holding byte `p`; at the end of a buffer that ends in a
    /// line break (or is empty) that is [`Self::count`].
    fn line_of(&self, p: usize) -> usize {
        if p >= self.bytes.len() {
            let ends_open = self.bytes.last().is_some_and(|b| *b != b'\n');
            return if ends_open {
                self.count().saturating_sub(1)
            } else {
                self.count()
            };
        }
        self.starts.partition_point(|s| *s <= p).saturating_sub(1)
    }

    /// True if `p` starts a line or is the end of the buffer.
    fn at_boundary(&self, p: usize) -> bool {
        p >= self.bytes.len() || self.starts.binary_search(&p).is_ok()
    }
}

/// The lines of side `x` a hunk touches (see the module docs); `y` is the
/// other side.
fn touched(x: &Lines, rx: &Range<usize>, y: &Lines, ry: &Range<usize>) -> Range<usize> {
    let n = x.count();
    if rx.is_empty() {
        let p = rx.start;
        let pure = x.at_boundary(p) && y.at_boundary(ry.start) && y.at_boundary(ry.end);
        if pure {
            let l = x.line_of(p).min(n);
            return l..l;
        }
        if n == 0 {
            return 0..0;
        }
        let l = x.line_of(p).min(n - 1);
        return l..l + 1;
    }
    let a = x.line_of(rx.start).min(n);
    let mut end = x.line_of(rx.end.saturating_sub(1)).min(n.saturating_sub(1)) + 1;
    // This side ends on a line start but the other mid-line: the equal
    // tail after the hunk is the start of this side's next line.
    if x.at_boundary(rx.end) && rx.end < x.len() && !y.at_boundary(ry.end) {
        end += 1;
    }
    a.min(n)..end.min(n).max(a.min(n))
}

/// A run of changed lines on both sides and the hunks in it.
#[derive(Debug, Clone)]
struct Block {
    left: Range<usize>,
    right: Range<usize>,
    hunks: Vec<usize>,
}

impl Block {
    fn absorb(&mut self, other: Block) {
        self.left.start = self.left.start.min(other.left.start);
        self.left.end = self.left.end.max(other.left.end);
        self.right.start = self.right.start.min(other.right.start);
        self.right.end = self.right.end.max(other.right.end);
        self.hunks.extend(other.hunks);
    }
}

/// True if the lines `[a, b)` of `l` and `[c, d)` of `r` hold the same
/// bytes.
fn same_lines(l: &Lines, a: usize, b: usize, r: &Lines, c: usize, d: usize) -> bool {
    if b.saturating_sub(a) != d.saturating_sub(c) {
        return false;
    }
    let x = l.bytes.get(l.start(a)..l.start(b));
    let y = r.bytes.get(r.start(c)..r.start(d));
    x.is_some() && x == y
}

/// The blocks of `cmp`, merged until every gap between them (and before
/// the first, after the last) is byte-identical on both sides.
fn blocks(cmp: &Comparison, l: &Lines, r: &Lines) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    for (i, h) in cmp.hunks.iter().enumerate() {
        let b = Block {
            left: touched(l, &h.left, r, &h.right),
            right: touched(r, &h.right, l, &h.left),
            hunks: vec![i],
        };
        match out.last_mut() {
            Some(prev)
                if b.left.start < prev.left.end
                    || b.right.start < prev.right.end
                    || (b.left.start == prev.left.end && b.right.start == prev.right.end)
                    || !same_lines(
                        l,
                        prev.left.end,
                        b.left.start.max(prev.left.end),
                        r,
                        prev.right.end,
                        b.right.start.max(prev.right.end),
                    ) =>
            {
                prev.absorb(b);
            }
            _ => out.push(b),
        }
    }
    if let Some(first) = out.first_mut() {
        if !same_lines(l, 0, first.left.start, r, 0, first.right.start) {
            first.left.start = 0;
            first.right.start = 0;
        }
    }
    if let Some(last) = out.last_mut() {
        if !same_lines(l, last.left.end, l.count(), r, last.right.end, r.count()) {
            last.left.end = l.count();
            last.right.end = r.count();
        }
    }
    out
}

/// Builds rows into `out` until [`MAX_ROWS`].
struct Builder<'a> {
    cmp: &'a Comparison,
    l: Lines<'a>,
    r: Lines<'a>,
    out: Unified,
}

impl Builder<'_> {
    fn full(&self) -> bool {
        self.out.rows.len() >= MAX_ROWS
    }

    fn push(&mut self, row: Row) {
        if self.full() {
            self.out.truncated += row.hidden.max(1);
        } else {
            self.out.rows.push(row);
        }
    }

    /// Unchanged line `i` on the left (`j` on the right).
    fn context(&mut self, i: usize, j: usize) {
        self.push(Row {
            kind: RowKind::Context,
            side: Side::Left,
            span: self.l.content(i),
            marks: Vec::new(),
            left_no: Some(i + 1),
            right_no: Some(j + 1),
            no_newline: self.l.no_newline(i),
            hidden: 0,
        });
    }

    /// Changed line `i` of `side`, marked with the hunks of `hunks`.
    fn changed(&mut self, side: Side, i: usize, hunks: &[usize]) {
        let lines = match side {
            Side::Left => &self.l,
            Side::Right => &self.r,
        };
        let content = lines.content(i);
        let whole = lines.start(i)..lines.end(i);
        let mut marks = Vec::new();
        let mut span_end = content.end;
        for &h in hunks {
            let Some(hunk) = self.cmp.hunks.get(h) else {
                continue;
            };
            let range = hunk.on(side);
            let s = range.start.max(whole.start);
            let e = range.end.min(whole.end);
            if s >= e {
                continue;
            }
            // A changed line break is shown (as `\x0d` / `\x0a`), unless the
            // whole line is the change (an added or removed line).
            if e > content.end && !(s == whole.start && e == whole.end) {
                span_end = span_end.max(e);
            }
            marks.push(Mark {
                range: s..e,
                kind: hunk.kind,
                hunk: h,
            });
        }
        let (kind, left_no, right_no) = match side {
            Side::Left => (RowKind::Removed, Some(i + 1), None),
            Side::Right => (RowKind::Added, None, Some(i + 1)),
        };
        let no_newline = lines.no_newline(i);
        self.push(Row {
            kind,
            side,
            span: content.start..span_end,
            marks,
            left_no,
            right_no,
            no_newline,
            hidden: 0,
        });
    }

    /// The unchanged lines `[a, b)` (left) / from `c` (right): all of them,
    /// or the first `head` and last `tail` around a fold.
    fn gap(&mut self, a: usize, b: usize, c: usize, head: usize, tail: usize) {
        let n = b.saturating_sub(a);
        if n <= head + tail + 1 {
            for k in 0..n {
                self.context(a + k, c + k);
            }
            return;
        }
        for k in 0..head {
            self.context(a + k, c + k);
        }
        self.push(Row::fold(n - head - tail));
        for k in n - tail..n {
            self.context(a + k, c + k);
        }
    }

    fn block(&mut self, b: &Block) {
        let first = self.out.rows.len();
        for i in b.left.clone() {
            self.changed(Side::Left, i, &b.hunks);
        }
        for j in b.right.clone() {
            self.changed(Side::Right, j, &b.hunks);
        }
        let last = self.out.rows.len();
        for &h in &b.hunks {
            // The first row marking it; else the block's first row, if the
            // cap left one (`None`: the hunk is past the cap).
            let at = self
                .out
                .rows
                .get(first..last)
                .and_then(|rows| {
                    rows.iter()
                        .position(|r| r.marks.iter().any(|m| m.hunk == h))
                })
                .map(|p| first + p)
                .or((first < last).then_some(first));
            if let Some(slot) = self.out.hunk_rows.get_mut(h) {
                *slot = at;
            }
        }
    }
}

/// The unified rows of `cmp`, whose hunks index `left` and `right`.
pub fn build(cmp: &Comparison, left: &[u8], right: &[u8]) -> Unified {
    let (l, r) = (Lines::new(left), Lines::new(right));
    let bl = blocks(cmp, &l, &r);
    let mut b = Builder {
        cmp,
        l,
        r,
        out: Unified {
            hunk_rows: vec![None; cmp.hunks.len()],
            ..Unified::default()
        },
    };
    let (mut pl, mut pr) = (0usize, 0usize);
    for (k, block) in bl.iter().enumerate() {
        let head = if k == 0 { 0 } else { CONTEXT };
        b.gap(pl, block.left.start, pr, head, CONTEXT);
        b.block(block);
        pl = block.left.end;
        pr = block.right.end;
    }
    // The equal tail after the last block — or, when there are no blocks
    // (the two sides are byte-identical), the whole of both sides. Either
    // way it is folded like any unchanged run, so the rows always account
    // for every line and rebuild each side exactly, even when the input is
    // a lone or trailing terminator or otherwise identical. (The view never
    // draws these rows for an identical result; it shows an "Identical"
    // message instead.) Empty input still yields no rows, since it has no
    // lines to fold.
    let end = b.l.count();
    let head = if bl.is_empty() { 0 } else { CONTEXT };
    b.gap(pl, end, pr, head, 0);
    let max_no = b
        .out
        .rows
        .iter()
        .filter_map(|r| r.left_no.max(r.right_no))
        .max()
        .unwrap_or(1);
    b.out.num_width = max_no.checked_ilog10().map_or(1, |d| d as usize + 1);
    b.out
}
