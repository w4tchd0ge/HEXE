//! Text selection in the Render view (E6): the rendered text output (the
//! decoded body, a hex dump, the notices above them) is selectable by
//! mouse like an editor, and Copy copies what is shown.
//!
//! A position is a [`TextPos`]: a line of the scrolled output (notices
//! first, as [`super::note_lines`] numbers them) and a character index in
//! it. Screen cells map to positions through the same wrapping the drawing
//! uses ([`super::draw::row_starts`]) from the pane's scroll position and
//! the text area the last frame recorded (layout feedback, like the wrap
//! width). Copy takes the **displayed text** of the selected range, lines
//! joined with `\n`: for a hex dump that is the dump as shown (offsets, hex
//! and the ASCII column), not the bytes; the Raw view (or the editor's hex
//! mode) is where bytes are copied byte-exact. Pictures have no text and
//! select nothing.
//!
//! Gestures follow the editor (UX interaction §6): press places the caret,
//! drag extends (past the top or bottom edge it scrolls a row per event,
//! and keeps scrolling while held still, driven by the host's tick),
//! double-click selects the word, triple-click the whole output line.
//! There are no HTTP tokens in rendered text, so E1's token step is the
//! word here.

use std::time::Instant;

use hexe_core::render::Rendered;
use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use unicode_width::UnicodeWidthChar;

use crate::action::{Action, MouseAt};
use crate::theme::Theme;

/// How often a drag held past an edge scrolls another row: the editor's
/// interval, so the two cannot drift (UX E6 fold 6).
pub(crate) use crate::editor::AUTOSCROLL_EVERY;

/// A position in the rendered output: a line (notices first) and a
/// character index within it (`ch == len` is the end of the line).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct TextPos {
    /// Output line.
    pub line: usize,
    /// Character index in the line.
    pub ch: usize,
}

/// A drag in progress.
#[derive(Debug, Clone, Copy)]
struct Drag {
    /// The press cell (a new press elsewhere starts a new drag).
    from: (u16, u16),
    /// Where the selection is anchored.
    anchor: TextPos,
    /// The pointer cell while it is above or below the text area.
    outside: Option<(u16, u16)>,
    /// When the view last scrolled for the drag.
    scrolled_at: Instant,
}

/// Selection state of one Render view (lives in [`super::RenderPane`]).
#[derive(Debug, Clone, Default)]
pub struct TextSelection {
    anchor: Option<TextPos>,
    head: TextPos,
    drag: Option<Drag>,
}

impl TextSelection {
    /// The selected range, start before end; `None` when nothing is
    /// selected (a bare caret).
    pub fn range(&self) -> Option<(TextPos, TextPos)> {
        let a = self.anchor?;
        let (s, e) = if a <= self.head {
            (a, self.head)
        } else {
            (self.head, a)
        };
        (s != e).then_some((s, e))
    }

    /// The caret (a bare click) or the selection's start.
    pub fn caret(&self) -> Option<TextPos> {
        let a = self.anchor?;
        Some(a.min(self.head))
    }

    /// Forgets the selection and any drag (new output, new response).
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    fn set(&mut self, anchor: TextPos, head: TextPos) {
        self.anchor = Some(anchor);
        self.head = head;
    }

    /// When a drag held past an edge scrolls next.
    pub fn deadline(&self) -> Option<Instant> {
        let d = self.drag?;
        d.outside.map(|_| d.scrolled_at + AUTOSCROLL_EVERY)
    }
}

/// One visible row: output line `line`, characters `start..end` of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowRef {
    /// Output line.
    pub line: usize,
    /// First character of the row.
    pub start: usize,
    /// One past the last character of the row.
    pub end: usize,
    /// True for the line's last row (its line break follows).
    pub last: bool,
}

/// Lines of displayed text a [`TextSelection`] works over: the Render
/// view's output ([`Rendered`]) and any other read-only text a tool draws
/// itself (Jobs › Output and Results, playtest A5). The selection only
/// ever asks for the lines on screen and the ones being copied.
pub trait Lines {
    /// How many lines there are.
    fn count(&self) -> usize;
    /// The characters of line `i`, as displayed.
    fn chars(&self, i: usize) -> Option<Vec<char>>;
    /// Characters in line `i` (without building them, where that is
    /// cheaper).
    fn len(&self, i: usize) -> Option<usize> {
        self.chars(i).map(|c| c.len())
    }
    /// Where the rows of line `i` (its `chars`) start when drawn `cols`
    /// cells wide (character indices; the first is 0): the same wrapping
    /// the drawing uses. One clipped row is `[0]`.
    fn row_starts(&self, i: usize, chars: &[char], cols: u16) -> Vec<usize>;
    /// The first line Select all takes (lines above it are notices).
    fn first_body_line(&self) -> usize {
        0
    }
}

impl Lines for Rendered {
    fn count(&self) -> usize {
        super::line_count(self)
    }

    fn chars(&self, i: usize) -> Option<Vec<char>> {
        super::with_line(self, i, |l| {
            l.spans.iter().flat_map(|s| s.text.chars()).collect()
        })
    }

    fn len(&self, i: usize) -> Option<usize> {
        super::with_line(self, i, |l| {
            l.spans.iter().map(|s| s.text.chars().count()).sum()
        })
    }

    fn row_starts(&self, i: usize, chars: &[char], cols: u16) -> Vec<usize> {
        // A tabular line is one clipped row (QA-141), matching the drawing.
        if super::line_tabular(self, i) {
            return vec![0];
        }
        super::draw::row_starts(chars.iter().copied(), usize::from(cols), usize::MAX)
    }

    fn first_body_line(&self) -> usize {
        self.notes.len() + self.build_notes.len()
    }
}

impl<T: Lines + ?Sized> Lines for std::sync::Arc<T> {
    fn count(&self) -> usize {
        (**self).count()
    }

    fn chars(&self, i: usize) -> Option<Vec<char>> {
        (**self).chars(i)
    }

    fn len(&self, i: usize) -> Option<usize> {
        (**self).len(i)
    }

    fn row_starts(&self, i: usize, chars: &[char], cols: u16) -> Vec<usize> {
        (**self).row_starts(i, chars, cols)
    }

    fn first_body_line(&self) -> usize {
        (**self).first_body_line()
    }
}

/// The characters of output line `i` of `r`.
pub fn line_chars(r: &dyn Lines, i: usize) -> Option<Vec<char>> {
    r.chars(i)
}

/// The rows of output line `line` (its `chars`) wrapped to `cols` (as
/// drawn).
fn rows_of(r: &dyn Lines, line: usize, chars: &[char], cols: u16) -> Vec<RowRef> {
    let starts = r.row_starts(line, chars, cols);
    let n = starts.len();
    (0..n)
        .map(|k| {
            let start = starts.get(k).copied().unwrap_or(0);
            let end = starts.get(k + 1).copied().unwrap_or(chars.len());
            RowRef {
                line,
                start,
                end: end.max(start),
                last: k + 1 == n,
            }
        })
        .collect()
}

/// The rows the Render view shows from row `row` of line `line` (as
/// [`super::draw::visible_rows`] lays them out), at most `rows` of them.
pub fn visible(r: &dyn Lines, line: usize, row: usize, cols: u16, rows: u16) -> Vec<RowRef> {
    let max = usize::from(rows);
    let total = r.count();
    let mut out = Vec::with_capacity(max);
    let mut i = line.min(total.saturating_sub(1));
    let mut first = true;
    while out.len() < max && i < total {
        let Some(chars) = line_chars(r, i) else { break };
        let mut v = rows_of(r, i, &chars, cols);
        if first {
            let skip = row.min(v.len().saturating_sub(1));
            v.drain(..skip);
            first = false;
        }
        out.extend(v);
        i += 1;
    }
    out.truncate(max);
    out
}

/// The position under column `x` (cells from the area's left edge) of
/// visible row `rr`.
fn pos_in_row(r: &dyn Lines, rr: RowRef, x: u16) -> TextPos {
    let chars = line_chars(r, rr.line).unwrap_or_default();
    let mut used = 0usize;
    let x = usize::from(x);
    for i in rr.start..rr.end {
        let w = chars.get(i).and_then(|c| c.width()).unwrap_or(1).max(1);
        if used + w > x {
            return TextPos {
                line: rr.line,
                ch: i,
            };
        }
        used += w;
    }
    // Past the row's text: the end of the row (the end of the line on its
    // last row; a wrapped row ends where the next one starts).
    let ch = if rr.last { chars.len() } else { rr.end };
    TextPos { line: rr.line, ch }
}

/// The position at screen cell (`col`, `row`) for a view of `r` scrolled
/// to (`line`, `sub`) in text `area`. With `clamp`, cells outside the
/// area map to its nearest edge; without, they map to `None`.
pub fn pos_at(
    r: &dyn Lines,
    area: Rect,
    (line, sub): (usize, usize),
    (col, row): (u16, u16),
    clamp: bool,
) -> Option<TextPos> {
    if area.is_empty() {
        return None;
    }
    if !clamp && !area.contains(Position::new(col, row)) {
        return None;
    }
    let row = row.clamp(area.y, area.bottom() - 1);
    let col = col.clamp(area.x, area.right() - 1);
    let rows = visible(r, line, sub, area.width, area.height);
    let i = usize::from(row - area.y);
    match rows.get(i) {
        Some(rr) => Some(pos_in_row(r, *rr, col - area.x)),
        // Below the last row: the end of the output.
        None => {
            let last = rows.last()?;
            let len = line_chars(r, last.line).map_or(0, |c| c.len());
            Some(TextPos {
                line: last.line,
                ch: len,
            })
        }
    }
}

/// The displayed text from `a` to `b` (`a <= b`), lines joined with `\n`.
pub fn text(r: &dyn Lines, a: TextPos, b: TextPos) -> String {
    let mut out = String::new();
    // An end past the output is the end of its last line.
    let Some(last) = r.count().checked_sub(1) else {
        return out;
    };
    let b = if b.line > last {
        TextPos {
            line: last,
            ch: usize::MAX,
        }
    } else {
        b
    };
    for i in a.line..=b.line {
        let Some(chars) = line_chars(r, i) else { break };
        let s = if i == a.line {
            a.ch.min(chars.len())
        } else {
            0
        };
        let e = if i == b.line {
            b.ch.min(chars.len())
        } else {
            chars.len()
        };
        out.extend(chars.get(s..e.max(s)).unwrap_or_default());
        if i != b.line {
            out.push('\n');
        }
    }
    out
}

/// Characters in line `i` of `r`'s output (without building them).
fn line_len(r: &dyn Lines, i: usize) -> Option<usize> {
    r.len(i)
}

/// Characters [`text`] returns for `a..b` (line breaks count one each),
/// counted without building the text: the border shows it every frame.
pub fn char_count(r: &dyn Lines, a: TextPos, b: TextPos) -> usize {
    let Some(last) = r.count().checked_sub(1) else {
        return 0;
    };
    let b = if b.line > last {
        TextPos {
            line: last,
            ch: usize::MAX,
        }
    } else {
        b
    };
    let mut n = 0;
    for i in a.line..=b.line {
        let Some(len) = line_len(r, i) else { break };
        let s = if i == a.line { a.ch.min(len) } else { 0 };
        let e = if i == b.line { b.ch.min(len) } else { len };
        n += e.saturating_sub(s);
        if i != b.line {
            n += 1;
        }
    }
    n
}

/// Characters that make up a word for double-click (as in the editor).
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || !c.is_ascii()
}

/// The word around `p` (`None` on a non-word character).
fn word_at(r: &dyn Lines, p: TextPos) -> Option<(TextPos, TextPos)> {
    let chars = line_chars(r, p.line)?;
    let at = |i: usize| chars.get(i).copied().is_some_and(is_word);
    if !at(p.ch) {
        return None;
    }
    let mut s = p.ch;
    while s > 0 && at(s - 1) {
        s -= 1;
    }
    let mut e = p.ch;
    while at(e) {
        e += 1;
    }
    Some((
        TextPos {
            line: p.line,
            ch: s,
        },
        TextPos {
            line: p.line,
            ch: e,
        },
    ))
}

/// The whole output line around `p`.
fn line_at(r: &dyn Lines, p: TextPos) -> (TextPos, TextPos) {
    let len = line_chars(r, p.line).map_or(0, |c| c.len());
    (
        TextPos {
            line: p.line,
            ch: 0,
        },
        TextPos {
            line: p.line,
            ch: len,
        },
    )
}

/// What a pointer action asks of the selection, with the cells resolved.
#[derive(Debug, Clone, Copy)]
pub enum Gesture {
    /// Press: caret at the cell.
    Press(u16, u16),
    /// Second press: the word.
    Word(u16, u16),
    /// Third press: the line.
    Line(u16, u16),
    /// Drag from the press cell to the pointer cell (`end`: released).
    Drag {
        /// Press cell.
        from: (u16, u16),
        /// Pointer cell.
        to: (u16, u16),
        /// The button was released.
        end: bool,
    },
}

impl Gesture {
    /// The gesture of a pointer action, if it is one.
    pub fn of(action: &Action) -> Option<Gesture> {
        let cell = |at: &MouseAt| (at.column, at.row);
        Some(match action {
            Action::Click(at) => Gesture::Press(at.column, at.row),
            Action::DoubleClick(at) => Gesture::Word(at.column, at.row),
            Action::TripleClick(at) => Gesture::Line(at.column, at.row),
            Action::Drag { from, to } => Gesture::Drag {
                from: cell(from),
                to: cell(to),
                end: false,
            },
            Action::DragEnd { from, to } => Gesture::Drag {
                from: cell(from),
                to: cell(to),
                end: true,
            },
            _ => return None,
        })
    }
}

/// Paints the selection `sel` over the visible `rows` drawn in `area`:
/// selected cells get [`Theme::on_selection`] (the text keeps its
/// colour), and a selected line break shows as one cell after the line.
pub fn paint(
    r: &dyn Lines,
    rows: &[RowRef],
    sel: (TextPos, TextPos),
    area: Rect,
    buf: &mut Buffer,
    theme: &Theme,
) {
    let (s, e) = sel;
    let mut cached: Option<(usize, Vec<char>)> = None;
    for (k, rr) in rows.iter().enumerate() {
        if rr.line < s.line || rr.line > e.line {
            continue;
        }
        let Ok(dy) = u16::try_from(k) else { break };
        if dy >= area.height {
            break;
        }
        if cached.as_ref().map(|(l, _)| *l) != Some(rr.line) {
            cached = Some((rr.line, line_chars(r, rr.line).unwrap_or_default()));
        }
        let Some((_, chars)) = cached.as_ref() else {
            continue;
        };
        let y = area.y + dy;
        let selected = |ch: usize| {
            let p = TextPos { line: rr.line, ch };
            p >= s && p < e
        };
        let mut x = 0usize;
        for i in rr.start..rr.end {
            let w = chars.get(i).and_then(|c| c.width()).unwrap_or(1).max(1);
            if selected(i) {
                for dx in x..x + w {
                    paint_cell(buf, area, dx, y, theme);
                }
            }
            x += w;
        }
        // The line break after the line's last row.
        if rr.last && selected(chars.len()) {
            paint_cell(buf, area, x, y, theme);
        }
    }
}

fn paint_cell(buf: &mut Buffer, area: Rect, dx: usize, y: u16, theme: &Theme) {
    let Ok(dx) = u16::try_from(dx) else { return };
    if dx >= area.width {
        return;
    }
    if let Some(cell) = buf.cell_mut(Position::new(area.x + dx, y)) {
        let st = theme.on_selection(cell.style());
        cell.set_style(st);
    }
}

/// The view a selection gesture works against: the output, the text area
/// the last frame drew it in, and the scroll position.
pub struct Viewport<'a> {
    /// The output.
    pub rendered: &'a dyn Lines,
    /// The text area of the last frame.
    pub area: Rect,
    /// Scroll position (line, wrapped row).
    pub scroll: (usize, usize),
}

/// What a gesture asks the host view to do before the selection moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scroll {
    /// Nothing.
    None,
    /// One row up.
    Up,
    /// One row down.
    Down,
}

impl TextSelection {
    /// The scroll a drag to `to` needs (past the top or bottom edge).
    pub fn scroll_for(area: Rect, to: (u16, u16)) -> Scroll {
        if to.1 < area.y {
            Scroll::Up
        } else if to.1 >= area.bottom() {
            Scroll::Down
        } else {
            Scroll::None
        }
    }

    /// Anchors a drag pressed at `from` in the view `v` *before* it
    /// scrolls (a first drag event already past the edge must not move
    /// the anchor); false when the press was not on the text.
    pub fn begin_drag(&mut self, from: (u16, u16), v: &Viewport<'_>, now: Instant) -> bool {
        if self.drag.is_some_and(|d| d.from == from) {
            return true;
        }
        let Some(anchor) = pos_at(v.rendered, v.area, v.scroll, from, false) else {
            return false;
        };
        self.drag = Some(Drag {
            from,
            anchor,
            outside: None,
            scrolled_at: now,
        });
        true
    }

    /// Applies `g` against `v` (already scrolled for a drag); false when
    /// it does not concern the text (outside it, or a drag that did not
    /// start in it).
    pub fn apply(&mut self, g: Gesture, v: &Viewport<'_>, now: Instant) -> bool {
        let at = |cell: (u16, u16), clamp| pos_at(v.rendered, v.area, v.scroll, cell, clamp);
        match g {
            Gesture::Press(x, y) => {
                let Some(p) = at((x, y), false) else {
                    return false;
                };
                self.drag = None;
                self.set(p, p);
                true
            }
            Gesture::Word(x, y) => {
                let Some(p) = at((x, y), false) else {
                    return false;
                };
                self.drag = None;
                match word_at(v.rendered, p) {
                    Some((s, e)) => self.set(s, e),
                    None => self.set(p, p),
                }
                true
            }
            Gesture::Line(x, y) => {
                let Some(p) = at((x, y), false) else {
                    return false;
                };
                self.drag = None;
                let (s, e) = line_at(v.rendered, p);
                self.set(s, e);
                true
            }
            Gesture::Drag { from, to, end } => {
                // The press cell anchors the drag (as in the editor);
                // [`Self::begin_drag`] recorded it before any scroll.
                let anchor = match self.drag {
                    Some(d) if d.from == from => d.anchor,
                    _ => match at(from, false) {
                        Some(a) => a,
                        None => return false,
                    },
                };
                let outside = (!end && Self::scroll_for(v.area, to) != Scroll::None).then_some(to);
                let scrolled_at = match self.drag {
                    Some(d) if d.from == from && outside.is_some() && d.outside.is_some() => {
                        d.scrolled_at
                    }
                    _ => now,
                };
                self.drag = (!end).then_some(Drag {
                    from,
                    anchor,
                    outside,
                    scrolled_at,
                });
                if let Some(head) = at(to, true) {
                    self.set(anchor, head);
                }
                true
            }
        }
    }

    /// The pointer cell of a drag held past an edge whose next scroll is
    /// due at `now`; the caller scrolls a row toward it and calls
    /// [`Self::held`].
    pub fn due(&self, now: Instant) -> Option<(u16, u16)> {
        let d = self.drag?;
        let cell = d.outside?;
        (now >= d.scrolled_at + AUTOSCROLL_EVERY).then_some(cell)
    }

    /// After an auto-scroll step at `now`: extends the selection to the
    /// held cell in the scrolled view `v`.
    pub fn held(&mut self, v: &Viewport<'_>, now: Instant) {
        let Some(d) = self.drag.as_mut() else { return };
        d.scrolled_at = now;
        let (anchor, cell) = (d.anchor, d.outside);
        if let Some(head) = cell.and_then(|c| pos_at(v.rendered, v.area, v.scroll, c, true)) {
            self.set(anchor, head);
        }
    }

    /// Selects all of `r`'s body: its text output, never the notices above
    /// it (UX E6 request 1; a drag may still take a notice). Nothing is
    /// selected when there is no text output (a picture, notices only).
    pub fn select_all(&mut self, r: &dyn Lines) {
        self.drag = None;
        let first = r.first_body_line();
        let Some(last) = r.count().checked_sub(1).filter(|&l| l >= first) else {
            self.anchor = None;
            self.head = TextPos::default();
            return;
        };
        let len = line_chars(r, last).map_or(0, |c| c.len());
        self.set(
            TextPos { line: first, ch: 0 },
            TextPos {
                line: last,
                ch: len,
            },
        );
    }

    /// Any input other than a drag ends a drag's auto-scroll (a lost
    /// release must not leave the view scrolling).
    pub fn stop_autoscroll(&mut self) {
        if let Some(d) = self.drag.as_mut() {
            d.outside = None;
        }
    }
}

/// One keyboard step of the selection's moving end (Shift+arrow, as in
/// the editor).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// One character back (over a line break at a line's start).
    Left,
    /// One character on (over a line break at a line's end).
    Right,
    /// The line above, same character index where it has one.
    Up,
    /// The line below, same character index where it has one.
    Down,
    /// The start of the line.
    Home,
    /// The end of the line.
    End,
}

impl TextSelection {
    /// Selects `a..b` (a find's current match, tests).
    pub fn select(&mut self, a: TextPos, b: TextPos) {
        self.drag = None;
        self.set(a, b);
    }

    /// Moves the selection's end one keyboard `step` over `r`, anchoring
    /// at `start` when nothing is anchored yet. Returns the moved end
    /// (for the host to scroll to); `None` when there are no lines.
    pub fn extend(&mut self, r: &dyn Lines, step: Step, start: TextPos) -> Option<TextPos> {
        let last = r.count().checked_sub(1)?;
        self.drag = None;
        let len = |i: usize| r.len(i).unwrap_or(0);
        let clamp = |p: TextPos| {
            let line = p.line.min(last);
            TextPos {
                line,
                ch: p.ch.min(len(line)),
            }
        };
        let (anchor, head) = match self.anchor {
            Some(a) => (clamp(a), clamp(self.head)),
            None => (clamp(start), clamp(start)),
        };
        let TextPos { line, ch } = head;
        let next = match step {
            Step::Left if ch > 0 => TextPos { line, ch: ch - 1 },
            Step::Left if line > 0 => TextPos {
                line: line - 1,
                ch: len(line - 1),
            },
            Step::Left => head,
            Step::Right if ch < len(line) => TextPos { line, ch: ch + 1 },
            Step::Right if line < last => TextPos {
                line: line + 1,
                ch: 0,
            },
            Step::Right => head,
            Step::Up if line > 0 => clamp(TextPos { line: line - 1, ch }),
            Step::Up => TextPos { line: 0, ch: 0 },
            Step::Down if line < last => clamp(TextPos { line: line + 1, ch }),
            Step::Down => TextPos {
                line: last,
                ch: len(last),
            },
            Step::Home => TextPos { line, ch: 0 },
            Step::End => TextPos {
                line,
                ch: len(line),
            },
        };
        self.set(anchor, next);
        Some(next)
    }

    /// The first `n` lines are gone (a scrollback that drops its oldest
    /// lines): the selection keeps naming the same text; a part that was
    /// in the dropped lines ends at the new first line's start.
    pub fn shift_up(&mut self, n: usize) {
        let shift = |p: TextPos| match p.line.checked_sub(n) {
            Some(line) => TextPos { line, ch: p.ch },
            None => TextPos::default(),
        };
        self.anchor = self.anchor.map(shift);
        self.head = shift(self.head);
        if let Some(d) = self.drag.as_mut() {
            d.anchor = shift(d.anchor);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hexe_core::render::{Category, RenderOutput, StyledText, TextLine, TextStyle, TEXT_ID};

    fn rendered(lines: &[&str]) -> Rendered {
        let mut text = StyledText::default();
        for l in lines {
            let mut t = TextLine::default();
            t.push(l, TextStyle::Plain);
            text.lines.push(t);
        }
        Rendered {
            category: Category::Other,
            renderer: TEXT_ID,
            renderer_name: "Decoded body",
            output: RenderOutput::Text(text),
            // A build note is line 0, unprefixed (warnings get `⚠ `).
            notes: Vec::new(),
            build_notes: vec!["a note".into()],
            alternatives: Vec::new(),
            decoded_len: 0,
            width: None,
        }
    }

    const AREA: Rect = Rect::new(10, 5, 8, 4);

    fn at(r: &Rendered, scroll: (usize, usize), cell: (u16, u16)) -> Option<TextPos> {
        pos_at(r, AREA, scroll, cell, false)
    }

    fn p(line: usize, ch: usize) -> TextPos {
        TextPos { line, ch }
    }

    #[test]
    fn cells_map_to_positions_through_notices_wraps_and_wide_glyphs() {
        // Line 0 is the notice; "abcdefghijk" wraps at 8 cells.
        let r = rendered(&["abcdefghijk", "日本x"]);
        assert_eq!(at(&r, (0, 0), (10, 5)), Some(p(0, 0)));
        assert_eq!(at(&r, (0, 0), (12, 6)), Some(p(1, 2)));
        // The wrapped row: "ijk" starts at char 8.
        assert_eq!(at(&r, (0, 0), (11, 7)), Some(p(1, 9)));
        // Past a row's text: the end of the line on its last row.
        assert_eq!(at(&r, (0, 0), (17, 7)), Some(p(1, 11)));
        // Both cells of a wide glyph are that glyph.
        assert_eq!(at(&r, (0, 0), (11, 8)), Some(p(2, 0)));
        assert_eq!(at(&r, (0, 0), (12, 8)), Some(p(2, 1)));
        // Scrolled one row: the top row is the notice's line 1.
        assert_eq!(at(&r, (1, 0), (10, 5)), Some(p(1, 0)));
        assert_eq!(at(&r, (1, 1), (10, 5)), Some(p(1, 8)));
        // Outside the area: nothing, unless clamped.
        assert_eq!(at(&r, (0, 0), (9, 5)), None);
        assert_eq!(pos_at(&r, AREA, (0, 0), (30, 40), true), Some(p(2, 3)));
        assert_eq!(pos_at(&r, Rect::default(), (0, 0), (0, 0), true), None);
    }

    #[test]
    fn text_joins_lines_and_clamps_past_their_ends() {
        let r = rendered(&["hello", "world"]);
        assert_eq!(text(&r, p(1, 1), p(1, 4)), "ell");
        assert_eq!(text(&r, p(1, 3), p(2, 2)), "lo\nwo");
        assert_eq!(text(&r, p(0, 0), p(2, 99)), "a note\nhello\nworld");
        // Past the output: whatever exists.
        assert_eq!(text(&r, p(2, 0), p(9, 9)), "world");
    }

    #[test]
    fn gestures_select_word_line_and_drag_and_survive_off_text_presses() {
        let r = rendered(&["foo_bar baz", "x"]);
        let v = Viewport {
            rendered: &r,
            area: AREA,
            scroll: (1, 0),
        };
        let now = Instant::now();
        let mut s = TextSelection::default();
        assert!(s.apply(Gesture::Word(11, 5), &v, now));
        assert_eq!(s.range(), Some((p(1, 0), p(1, 7))));
        assert!(s.apply(Gesture::Line(11, 5), &v, now));
        assert_eq!(s.range(), Some((p(1, 0), p(1, 11))));
        // A press clears it; a drag backwards orders it.
        assert!(s.apply(Gesture::Press(13, 5), &v, now));
        assert_eq!(s.range(), None);
        let drag = |to, end| Gesture::Drag {
            from: (13, 5),
            to,
            end,
        };
        assert!(s.begin_drag((13, 5), &v, now));
        assert!(s.apply(drag((10, 5), false), &v, now));
        assert_eq!(s.range(), Some((p(1, 0), p(1, 3))));
        assert!(s.apply(drag((10, 5), true), &v, now));
        assert_eq!(s.deadline(), None);
        // Off the text: not handled, nothing changes.
        assert!(!s.apply(Gesture::Press(0, 0), &v, now));
        assert!(!s.begin_drag((0, 0), &v, now));
        assert_eq!(s.range(), Some((p(1, 0), p(1, 3))));
        // Double click on a space: a caret, no selection.
        assert!(s.apply(Gesture::Word(17, 5), &v, now));
        assert_eq!(s.range(), None);
    }

    #[test]
    fn a_drag_held_outside_is_due_every_interval_until_stopped() {
        let r = rendered(&["a", "b", "c", "d", "e", "f"]);
        let v = Viewport {
            rendered: &r,
            area: AREA,
            scroll: (0, 0),
        };
        let t0 = Instant::now();
        let mut s = TextSelection::default();
        assert!(s.begin_drag((10, 5), &v, t0));
        let below = (10, AREA.bottom());
        let g = Gesture::Drag {
            from: (10, 5),
            to: below,
            end: false,
        };
        assert!(s.apply(g, &v, t0));
        assert_eq!(s.deadline(), Some(t0 + AUTOSCROLL_EVERY));
        assert_eq!(s.due(t0), None);
        assert_eq!(s.due(t0 + AUTOSCROLL_EVERY), Some(below));
        s.held(&v, t0 + AUTOSCROLL_EVERY);
        assert_eq!(s.deadline(), Some(t0 + AUTOSCROLL_EVERY * 2));
        s.stop_autoscroll();
        assert_eq!(s.deadline(), None);
    }

    /// QA E6: the border count is what Copy would copy, for every range
    /// (clamped ends, empty lines, wide glyphs).
    #[test]
    fn char_count_matches_the_copied_text() {
        let r = rendered(&["日本x", "", "abc"]);
        for a in 0..5 {
            for ac in 0..8 {
                for b in a..6 {
                    for bc in 0..8 {
                        let (pa, pb) = (p(a, ac), p(b, bc));
                        if pb < pa {
                            continue;
                        }
                        assert_eq!(
                            char_count(&r, pa, pb),
                            text(&r, pa, pb).chars().count(),
                            "{pa:?}..{pb:?}"
                        );
                    }
                }
            }
        }
    }

    /// QA E6 (UX request 1): Select all starts at the first body line,
    /// after the notices; with no body lines it selects nothing.
    #[test]
    fn select_all_skips_the_notices() {
        let r = rendered(&["one", "two"]);
        let mut s = TextSelection::default();
        s.select_all(&r);
        assert_eq!(s.range(), Some((p(1, 0), p(2, 3))));
        let empty = rendered(&[]);
        s.select_all(&empty);
        assert_eq!(s.range(), None);
    }
}
