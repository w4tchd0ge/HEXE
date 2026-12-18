//! Find in a job's output and results (playtest F2).
//!
//! `nav.search` opens a one-row field at the foot of the lower pane. The
//! text is matched as typed, without regard to case, against the lines as
//! they are shown (escaped), in whichever view is up: the raw output or
//! the result rows. Every match on screen is drawn with the theme's
//! search-hit style; the current one is the text selection, so Copy
//! copies it. `jobs.find_next` / `jobs.find_prev` (Enter, `↓` / `↑` in the
//! field, the `‹` `›` buttons) walk the matches and scroll to them.
//!
//! Bounded: the pane keeps at most [`super::UI_SCROLLBACK`] lines, and one
//! scan reads at most [`MAX_SCAN_CHARS`] characters and keeps at most
//! [`MAX_MATCHES`] matches (then the count reads `10,000+`). A scan runs
//! when the text or the lines change, never per frame; the frame finds the
//! matches of the rows on screen only.

use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};
use unicode_width::UnicodeWidthChar;

use super::actions::JobsCmd;
use super::{Jobs, Lower, OUTPUT};
use crate::action::Action;
use crate::keymap::chord::Key;
use crate::keymap::KeyChord;
use crate::render_view::select::{Lines, RowRef, TextPos};
use crate::theme::Theme;
use crate::tools::recast::input::{InputOutcome, LineInput};

/// Most matches one scan keeps.
pub(super) const MAX_MATCHES: usize = 10_000;
/// Most characters one scan reads.
pub(super) const MAX_SCAN_CHARS: usize = 4_000_000;
/// Most characters of the text to find.
const MAX_NEEDLE: usize = 200;
/// The field's label.
pub(super) const LABEL: &str = "Find › ";
/// The field's placeholder.
pub(super) const PLACEHOLDER: &str = "text to find · Enter next · Esc closes";

/// One match: a line and a character range in its shown text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Hit {
    /// The line.
    pub line: usize,
    /// First character.
    pub start: usize,
    /// One past the last character.
    pub end: usize,
}

/// What the lines were read from: a change means read them again.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Stamp {
    job: Option<hexe_core::jobs::JobId>,
    results: bool,
    lines: usize,
    total: u64,
}

/// The lines as they are searched: shown text, case folded, read once per
/// change of the lines (so a keystroke only compares).
///
/// A running job's output grows at the end and loses lines at the front:
/// [`Folded::follow`] reads only the new lines and forgets the dropped
/// ones (QA F2: a notice never re-reads the whole scrollback).
#[derive(Debug, Clone, Default)]
pub(super) struct Folded {
    /// Every line's characters, one after the other (dropped lines'
    /// characters stay until the next compaction).
    chars: Vec<char>,
    /// Where each line starts in `chars` (one more entry: the end).
    starts: Vec<usize>,
    /// Lines dropped from the front and not compacted yet (`starts[first]`
    /// is line 0's start).
    first: usize,
    /// Each kept line's output seq (the raw output only; empty for the
    /// result rows).
    seqs: Vec<u64>,
    /// The read stopped at [`MAX_SCAN_CHARS`]: later lines are not here.
    cut: bool,
    /// Characters read so far, over every update (tests: the work done).
    pub(super) read: usize,
}

impl Folded {
    /// Reads `lines` up to the bound.
    pub(super) fn of(lines: &dyn Lines) -> Self {
        let mut out = Self {
            starts: vec![0],
            ..Self::default()
        };
        out.read_from(lines, 0);
        out
    }

    /// Reads `lines` from line `from` on (appending), up to the bound.
    fn read_from(&mut self, lines: &dyn Lines, from: usize) {
        let count = lines.count();
        for line in from..count {
            let chars = lines.chars(line).unwrap_or_default();
            self.read += chars.len();
            self.chars.extend(chars.into_iter().map(fold_char));
            self.starts.push(self.chars.len());
            if self.live_chars() >= MAX_SCAN_CHARS {
                self.cut = line + 1 < count;
                break;
            }
        }
    }

    /// Lines held.
    fn count(&self) -> usize {
        self.starts.len().saturating_sub(1 + self.first)
    }

    /// Characters of the lines held.
    fn live_chars(&self) -> usize {
        self.chars.len() - self.starts.get(self.first).copied().unwrap_or(0)
    }

    /// The folded characters of line `line`.
    fn line(&self, line: usize) -> Option<&[char]> {
        let a = *self.starts.get(self.first + line)?;
        let b = *self.starts.get(self.first + line + 1)?;
        self.chars.get(a..b)
    }

    /// Forgets the first `n` lines (compacting once they are half).
    fn drop_front(&mut self, n: usize) {
        self.first = (self.first + n).min(self.starts.len().saturating_sub(1));
        self.seqs.drain(..n.min(self.seqs.len()));
        if self.first * 2 >= self.starts.len() {
            let off = self.starts.get(self.first).copied().unwrap_or(0);
            self.chars.drain(..off.min(self.chars.len()));
            self.starts.drain(..self.first);
            for s in &mut self.starts {
                *s -= off;
            }
            self.first = 0;
        }
    }

    /// Follows the raw output `lines` (seq ascending) from what was read
    /// before: drops the lines no longer kept, reads the new ones. Returns
    /// how many lines were dropped and the first new line, or `None` when
    /// the lines are not a continuation (read them all again).
    fn follow(
        &mut self,
        lines: &dyn Lines,
        seqs: &std::collections::VecDeque<super::OutputLine>,
    ) -> Option<(usize, usize)> {
        if self.cut || self.starts.is_empty() || self.seqs.len() != self.count() {
            return None;
        }
        let front = seqs.front().map_or(u64::MAX, |l| l.seq);
        let dropped = self.seqs.partition_point(|s| *s < front);
        let kept = self.seqs.get(dropped..)?;
        // The kept lines must be the deque's first lines, in order.
        if kept.len() > seqs.len() || kept.iter().zip(seqs.iter()).any(|(a, b)| *a != b.seq) {
            return None;
        }
        let from = kept.len();
        self.drop_front(dropped);
        self.read_from(lines, from);
        self.seqs.extend(
            seqs.iter()
                .skip(from)
                .take(self.count() - from)
                .map(|l| l.seq),
        );
        Some((dropped, from))
    }

    /// Every match of `needle` (folded) in lines `from..`, within
    /// [`MAX_MATCHES`] counting `have`; true when a bound stopped the scan.
    fn hits_from(&self, needle: &[char], from: usize, have: usize) -> (Vec<Hit>, bool) {
        let mut hits = Vec::new();
        if needle.is_empty() {
            return (hits, false);
        }
        for line in from..self.count() {
            let Some(chars) = self.line(line) else {
                continue;
            };
            for (start, end) in line_hits(chars, needle) {
                if have + hits.len() >= MAX_MATCHES {
                    return (hits, true);
                }
                hits.push(Hit { line, start, end });
            }
        }
        (hits, self.cut)
    }

    /// Every match of `needle` (folded), within [`MAX_MATCHES`]; true when
    /// a bound stopped the scan.
    pub(super) fn hits(&self, needle: &[char]) -> (Vec<Hit>, bool) {
        self.hits_from(needle, 0, 0)
    }
}

/// The open find field and its matches.
#[derive(Debug, Clone)]
pub(super) struct Find {
    /// The text to find.
    pub input: LineInput,
    /// The field has the keys.
    pub editing: bool,
    hits: Vec<Hit>,
    /// The current match (index into the matches).
    current: Option<usize>,
    /// The scan stopped at a bound: there may be more matches.
    capped: bool,
    /// What `folded` was read from, and the text `hits` are of.
    stamp: Stamp,
    needle: String,
    folded: Folded,
}

impl Find {
    fn new() -> Self {
        Self {
            input: LineInput::capped(MAX_NEEDLE),
            editing: true,
            hits: Vec::new(),
            current: None,
            capped: false,
            stamp: Stamp::default(),
            needle: String::new(),
            folded: Folded::default(),
        }
    }

    /// The text to find, as matched (lower case).
    pub(super) fn needle(&self) -> Vec<char> {
        fold(self.input.text())
    }

    /// `3 of 17`, `17 matches`, `10,000+ matches`, `no match`; empty
    /// while nothing is typed.
    pub(super) fn count_text(&self) -> String {
        if self.input.text().is_empty() {
            return String::new();
        }
        let n = self.hits.len();
        let total = if self.capped {
            format!("{}+", thousands(n))
        } else {
            thousands(n)
        };
        match (n, self.current) {
            (0, _) => "no match".to_owned(),
            (_, Some(i)) => format!("{} of {total}", thousands(i + 1)),
            (1, None) => "1 match".to_owned(),
            (_, None) => format!("{total} matches"),
        }
    }

    /// True when the text matches nothing.
    pub(super) fn no_match(&self) -> bool {
        !self.input.text().is_empty() && self.hits.is_empty()
    }

    /// Characters read from the lines so far (tests: the work done).
    #[cfg(test)]
    pub(super) fn chars_read(&self) -> usize {
        self.folded.read
    }

    /// The matches (tests).
    #[cfg(test)]
    pub(super) fn hits(&self) -> &[Hit] {
        &self.hits
    }

    /// The current match.
    pub(super) fn current(&self) -> Option<Hit> {
        self.current.and_then(|i| self.hits.get(i).copied())
    }
}

/// `1,930`.
fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// One character, case folded (one to one, so positions stay aligned).
fn fold_char(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

fn fold(s: &str) -> Vec<char> {
    s.chars().map(fold_char).collect()
}

/// The matches of `needle` (folded) in `chars`, left to right, not
/// overlapping.
pub(super) fn line_hits(chars: &[char], needle: &[char]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    if needle.is_empty() || chars.len() < needle.len() {
        return out;
    }
    let first = needle.first().copied();
    let mut i = 0;
    while i + needle.len() <= chars.len() {
        // The first character decides most positions cheaply.
        let here = chars.get(i).map(|c| fold_char(*c)) == first
            && chars
                .get(i..i + needle.len())
                .is_some_and(|w| w.iter().zip(needle).all(|(c, n)| fold_char(*c) == *n));
        if here {
            out.push((i, i + needle.len()));
            i += needle.len();
        } else {
            i += 1;
        }
    }
    out
}

/// Every match of `needle` in `lines`, within the bounds; true when a
/// bound stopped the scan.
#[cfg(test)]
pub(super) fn scan(lines: &dyn Lines, needle: &[char]) -> (Vec<Hit>, bool) {
    Folded::of(lines).hits(needle)
}

/// Draws the matches of `needle` on the visible `rows` (drawn in `area`)
/// with the theme's search-hit style. Only the lines on screen are read.
pub(super) fn paint(
    lines: &dyn Lines,
    rows: &[RowRef],
    needle: &[char],
    area: Rect,
    buf: &mut Buffer,
    theme: &Theme,
) {
    if needle.is_empty() {
        return;
    }
    // The line last read: its number, its characters, its matches.
    type Read = (usize, Vec<char>, Vec<(usize, usize)>);
    let mut cached: Option<Read> = None;
    for (k, rr) in rows.iter().enumerate() {
        let Ok(dy) = u16::try_from(k) else { break };
        if dy >= area.height {
            break;
        }
        if cached.as_ref().map(|c| c.0) != Some(rr.line) {
            let chars = lines.chars(rr.line).unwrap_or_default();
            let found = line_hits(&chars, needle);
            cached = Some((rr.line, chars, found));
        }
        let Some((_, chars, found)) = cached.as_ref() else {
            continue;
        };
        if found.is_empty() {
            continue;
        }
        let mut x = 0usize;
        for i in rr.start..rr.end {
            let w = chars.get(i).and_then(|c| c.width()).unwrap_or(1).max(1);
            if found.iter().any(|(s, e)| i >= *s && i < *e) {
                for dx in x..x + w {
                    let Ok(dx) = u16::try_from(dx) else { break };
                    if dx >= area.width {
                        break;
                    }
                    if let Some(cell) = buf.cell_mut(Position::new(area.x + dx, area.y + dy)) {
                        let st = theme.search_hit(cell.style());
                        cell.set_style(st);
                    }
                }
            }
            x += w;
        }
    }
}

impl Jobs {
    /// The open find field, if any.
    pub(super) fn find(&self) -> Option<&Find> {
        self.find.as_ref()
    }

    /// True while the find field has the keys.
    pub(super) fn find_editing(&self) -> bool {
        self.find.as_ref().is_some_and(|f| f.editing)
    }

    fn find_stamp(&self) -> Stamp {
        Stamp {
            job: self.shown.job,
            results: self.lower == Lower::Results,
            lines: self.lower_text().count(),
            total: self.shown.total,
        }
    }

    /// Scans again when the text or the lines changed since the last scan
    /// (cheap otherwise). The current match stays where it was when it is
    /// still one.
    pub(super) fn find_refresh(&mut self) {
        let Some(f) = self.find.as_ref() else {
            return;
        };
        let stamp = self.find_stamp();
        let lines_changed = stamp != f.stamp;
        if !lines_changed && f.needle == f.input.text() {
            return;
        }
        let same_text = f.needle == f.input.text();
        // The raw output of the same job grew (and lost its oldest lines):
        // only the new lines are read and searched (QA F2).
        let follows = lines_changed
            && same_text
            && stamp.job == f.stamp.job
            && !stamp.results
            && !f.stamp.results;
        // Out for the update, back after (the lines borrow the tool).
        let Some(mut f) = self.find.take() else {
            return;
        };
        let text = self.lower_text();
        if follows {
            if let Some((dropped, from)) = f.folded.follow(&text, &self.shown.lines) {
                f.stamp = stamp;
                let gone = f.hits.partition_point(|h| h.line < dropped);
                f.hits.drain(..gone);
                for h in &mut f.hits {
                    h.line -= dropped;
                }
                // A current match that scrolled out is no longer one.
                f.current = f.current.and_then(|i| i.checked_sub(gone));
                let needle = f.needle();
                let (more, capped) = f.folded.hits_from(&needle, from, f.hits.len());
                f.hits.extend(more);
                f.capped = capped || f.hits.len() >= MAX_MATCHES;
                self.find = Some(f);
                return;
            }
        }
        // The lines are read (escaped, folded) once per change; a new
        // text only compares against what was read.
        if lines_changed {
            let read = f.folded.read;
            f.folded = Folded::of(&text);
            f.folded.read += read;
            if !stamp.results {
                let n = f.folded.count();
                f.folded.seqs = self.shown.lines.iter().take(n).map(|l| l.seq).collect();
            }
            f.stamp = stamp;
        }
        let was = f.current();
        let (hits, capped) = f.folded.hits(&f.needle());
        f.current = was.and_then(|w| hits.iter().position(|h| *h == w));
        f.hits = hits;
        f.capped = capped;
        f.needle = f.input.text().to_owned();
        self.find = Some(f);
    }

    /// `nav.search`: opens the field (or gives it the keys again).
    fn find_open(&mut self) {
        self.panes.set_focus(OUTPUT);
        match self.find.as_mut() {
            Some(f) => {
                f.editing = true;
                f.input.select_all();
            }
            None => self.find = Some(Find::new()),
        }
    }

    /// Closes the field and drops the highlights.
    pub(super) fn find_close(&mut self) {
        if self.find.take().is_some() {
            self.sel.clear();
        }
    }

    /// The first line on screen (where a new search starts).
    fn find_from(&self) -> usize {
        match self.lower {
            Lower::Results => self.result_cursor,
            Lower::Output => self.lower_view().map_or(0, |v| v.scroll.0),
        }
    }

    /// Makes match `i` the current one: selected, and scrolled to.
    fn find_go(&mut self, i: usize) {
        let Some(hit) = self.find.as_ref().and_then(|f| f.hits.get(i).copied()) else {
            return;
        };
        if let Some(f) = self.find.as_mut() {
            f.current = Some(i);
        }
        match self.lower {
            Lower::Results => self.set_result_cursor(hit.line),
            Lower::Output => {
                // On screen already: stay; else the line goes near the top.
                let seen = self.lower_view().is_some_and(|v| {
                    let rows = crate::render_view::select::visible(
                        &self.lower_text(),
                        v.scroll.0,
                        v.scroll.1,
                        v.rect.width,
                        v.rect.height,
                    );
                    rows.iter()
                        .any(|r| r.line == hit.line && hit.start >= r.start && hit.start < r.end)
                });
                if !seen {
                    self.shown.follow = false;
                    self.shown.top = hit.line.saturating_sub(1);
                    self.shown.top_row = 0;
                    // Clamps to the last screenful (and follows there).
                    self.scroll_output(0);
                }
            }
        }
        self.sel.select(
            TextPos {
                line: hit.line,
                ch: hit.start,
            },
            TextPos {
                line: hit.line,
                ch: hit.end,
            },
        );
    }

    /// `jobs.find_next` / `jobs.find_prev`: the next match after (before)
    /// the current one, wrapping; with none current, the first at or after
    /// the top of the view.
    pub(super) fn find_step(&mut self, forward: bool) {
        if self.find.is_none() {
            self.find_open();
            return;
        }
        self.find_refresh();
        let from = self.find_from();
        let Some(f) = self.find.as_ref() else { return };
        let n = f.hits.len();
        if n == 0 {
            return;
        }
        let next = match f.current {
            Some(i) if forward => (i + 1) % n,
            Some(i) => (i + n - 1) % n,
            None => {
                let at = f.hits.iter().position(|h| h.line >= from).unwrap_or(0);
                if forward {
                    at
                } else {
                    (at + n - 1) % n
                }
            }
        };
        self.find_go(next);
    }

    /// The text changed: scan, and go to the first match from the top of
    /// the view (the selection of an older text goes).
    fn find_edited(&mut self) {
        self.sel.clear();
        if let Some(f) = self.find.as_mut() {
            f.current = None;
        }
        self.find_refresh();
        let from = self.find_from();
        let first = self.find.as_ref().and_then(|f| {
            (!f.hits.is_empty()).then(|| f.hits.iter().position(|h| h.line >= from).unwrap_or(0))
        });
        if let Some(i) = first {
            self.find_go(i);
        }
    }

    /// A find command.
    pub(super) fn find_command(&mut self, cmd: JobsCmd) {
        match cmd {
            JobsCmd::FindNext => self.find_step(true),
            JobsCmd::FindPrev => self.find_step(false),
            JobsCmd::FindClose => self.find_close(),
            _ => {}
        }
    }

    /// An action while the find field may be open; true when it was the
    /// field's.
    pub(super) fn find_action(&mut self, action: &Action) -> bool {
        if matches!(action, Action::Search) {
            self.find_open();
            return true;
        }
        let Some(f) = self.find.as_mut() else {
            return false;
        };
        if !f.editing {
            // Esc with nothing selected closes the field.
            if matches!(action, Action::Cancel) && self.sel.range().is_none() {
                self.find_close();
                return true;
            }
            return false;
        }
        match action {
            Action::Cancel => self.find_close(),
            Action::Confirm | Action::ScrollDown => self.find_step(true),
            Action::ScrollUp => self.find_step(false),
            Action::Key(KeyChord { mods, key })
                if *mods == crate::keymap::Mods::NONE && matches!(key, Key::Down | Key::Up) =>
            {
                self.find_step(*key == Key::Down);
            }
            // The commands, the pane keys and the pointer are not the
            // field's: it keeps its text and gives the keys back.
            Action::Jobs(_) => return false,
            Action::FocusNext
            | Action::FocusPrev
            | Action::Click(_)
            | Action::DoubleClick(_)
            | Action::TripleClick(_)
            | Action::ContextMenu
            | Action::ContextMenuAt(_) => {
                f.editing = false;
                return false;
            }
            _ => match f.input.handle(action) {
                InputOutcome::Edited => self.find_edited(),
                InputOutcome::Commit => self.find_step(true),
                InputOutcome::Cancel => self.find_close(),
                // A typed key the field has no use for is still the
                // field's; anything else goes on (scrolling, drags).
                InputOutcome::Ignored => return matches!(action, Action::Key(_)),
            },
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Text(Vec<&'static str>);

    impl Lines for Text {
        fn count(&self) -> usize {
            self.0.len()
        }
        fn chars(&self, i: usize) -> Option<Vec<char>> {
            self.0.get(i).map(|l| l.chars().collect())
        }
        fn row_starts(&self, _i: usize, _chars: &[char], _cols: u16) -> Vec<usize> {
            vec![0]
        }
    }

    #[test]
    fn matches_ignore_case_and_do_not_overlap() {
        let chars: Vec<char> = "Admin ADMIN aadmin".chars().collect();
        assert_eq!(
            line_hits(&chars, &fold("admin")),
            [(0, 5), (6, 11), (13, 18)]
        );
        let chars: Vec<char> = "aaaa".chars().collect();
        assert_eq!(line_hits(&chars, &fold("aa")), [(0, 2), (2, 4)]);
        assert!(line_hits(&chars, &[]).is_empty());
        assert!(line_hits(&chars, &fold("aaaaa")).is_empty());
        // Non-ASCII folds one to one.
        let chars: Vec<char> = "ÄRGER ärger".chars().collect();
        assert_eq!(line_hits(&chars, &fold("Ärger")), [(0, 5), (6, 11)]);
    }

    #[test]
    fn a_scan_lists_matches_in_order_and_stops_at_its_bounds() {
        let t = Text(vec!["GET /admin 200", "nothing", "admin admin"]);
        let (hits, capped) = scan(&t, &fold("ADMIN"));
        assert!(!capped);
        assert_eq!(
            hits,
            [
                Hit {
                    line: 0,
                    start: 5,
                    end: 10
                },
                Hit {
                    line: 2,
                    start: 0,
                    end: 5
                },
                Hit {
                    line: 2,
                    start: 6,
                    end: 11
                },
            ]
        );
        // More matches than are kept: capped, never unbounded.
        const ROW: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let many = Text(vec![ROW; 400]);
        let (hits, capped) = scan(&many, &fold("a"));
        assert_eq!(hits.len(), MAX_MATCHES);
        assert!(capped);
        assert_eq!(scan(&many, &[]), (Vec::new(), false));
    }

    #[test]
    fn counts_read_with_separators() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(10_000), "10,000");
        assert_eq!(thousands(1_234_567), "1,234,567");
    }
}
