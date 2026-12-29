//! [`Editor::handle`]: every [`Action`] the editor understands.
//!
//! Typing, editing and caret motion arrive as [`Action::Key`] (the `[editor]`
//! context is text entry, so unbound typing keys stop here), named editor
//! actions come from the keymap or palette, and mouse actions carry screen
//! cells that are mapped to byte offsets through the last [`EditorView`].
//!
//! [`EditorView`]: super::EditorView

use std::time::Instant;

use hexe_core::http::{Glyphs, LineEnding, Region, Span};

use super::history::EditKind;
use super::layout::Anchor;
use super::{DragState, Editor, EditorOutcome, Geometry, Rejection, AUTOSCROLL_EVERY};
use crate::action::{Action, MouseAt, ScrollDir};
use crate::keymap::chord::Key;
use crate::keymap::KeyChord;

/// Bytes that belong to a "word" for ctrl+arrow motion and double-click
/// fallback: ASCII alphanumerics, `_`, and anything non-ASCII.
pub(super) fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b >= 0x80
}

/// Normalises pasted text. In the head, every line break (CRLF, LF or a
/// lone CR) becomes `head_eol` until the paste's own blank line; from there
/// on (and for pastes into the body) CRLF and LF are kept as they are and
/// only lone CRs, which terminals send for pasted newlines, become
/// `body_eol`. `at_line_start` says whether the paste begins on an empty
/// line prefix (so a leading break can end the head).
pub(super) fn normalise_paste(
    text: &str,
    in_head: bool,
    at_line_start: bool,
    head_eol: &[u8],
    body_eol: &[u8],
) -> Vec<u8> {
    normalise_paste_bytes(text.as_bytes(), in_head, at_line_start, head_eol, body_eol)
}

/// [`normalise_paste`] on raw bytes, so a non-UTF-8 paste recovered for the
/// byte-exact editor keeps its bytes (QA-64) rather than U+FFFD.
pub(super) fn normalise_paste_bytes(
    bytes: &[u8],
    in_head: bool,
    at_line_start: bool,
    head_eol: &[u8],
    body_eol: &[u8],
) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + 16);
    let mut head = in_head;
    let mut line_empty = at_line_start;
    let mut i = 0;
    while let Some(&b) = bytes.get(i) {
        let brk = match b {
            b'\r' if bytes.get(i + 1) == Some(&b'\n') => Some((2, &b"\r\n"[..])),
            b'\r' => Some((1, &b"\r"[..])),
            b'\n' => Some((1, &b"\n"[..])),
            _ => None,
        };
        match brk {
            Some((n, raw)) => {
                if head {
                    out.extend_from_slice(head_eol);
                    if line_empty {
                        head = false;
                    }
                } else if raw == b"\r" {
                    out.extend_from_slice(body_eol);
                } else {
                    out.extend_from_slice(raw);
                }
                line_empty = true;
                i += n;
            }
            None => {
                out.push(b);
                line_empty = false;
                i += 1;
            }
        }
    }
    out
}

impl Editor {
    /// Handles one action. See [`EditorOutcome`] for what the host should
    /// do next (mark dirty, toast a rejection, or handle it itself).
    pub fn handle(&mut self, action: &Action) -> EditorOutcome {
        self.tick_highlight();
        self.vim_sync(action);
        let out = match action {
            Action::Key(chord) if self.modal() => self.vim_key(chord),
            Action::Key(chord) => self.key(chord),
            Action::VimNormal if self.modal() => self.vim_normal(),
            Action::VimInsert if self.modal() => self.vim_insert(self.cursor),
            Action::Paste(text) => self.paste(text),
            Action::InsertText(text) => self.insert_text(text.as_bytes()),
            Action::Undo | Action::Redo if self.modal() => {
                self.vim_history(*action == Action::Undo)
            }
            Action::Undo => self.undo(),
            Action::Redo => self.redo(),
            // The app copies the selection first (it owns the clipboard);
            // here the bytes go, as one undo step.
            Action::Convert(c) => self.convert(c.transform()),
            Action::Cut => match self.selection() {
                Some(sel) => self.edit(sel, Vec::new(), EditKind::Other),
                None => EditorOutcome::Rejected(Rejection::NoSelection),
            },
            Action::DeleteLine => self.delete_line(),
            Action::DeleteToEol => self.delete_to_eol(),
            Action::OpenLine { above } => {
                self.history.close_group();
                let out = self.open_line(*above);
                self.history.close_group();
                out
            }
            Action::JoinLine => self.join_lines(2),
            Action::ExpandSelection => self.expand(),
            Action::ShrinkSelection => self.shrink(),
            Action::SelectAll => {
                self.anchor = Some(0);
                self.cursor = self.msg.len();
                self.expand_stack.clear();
                self.history.close_group();
                self.ensure_visible();
                EditorOutcome::Handled
            }
            Action::ToggleWrap => {
                let mut o = self.opts;
                o.wrap = !o.wrap;
                self.set_options(o);
                EditorOutcome::Handled
            }
            Action::ToggleLineNumbers => {
                let mut o = self.opts;
                o.line_numbers = !o.line_numbers;
                self.set_options(o);
                EditorOutcome::Handled
            }
            Action::ScrollUp => self.vertical(-1, false),
            Action::ScrollDown => self.vertical(1, false),
            Action::PageUp => self.page(-1, false),
            Action::PageDown => self.page(1, false),
            Action::Click(at) => self.click(at),
            Action::DoubleClick(at) => self.double_click(at),
            Action::TripleClick(at) => self.triple_click(at),
            Action::Drag { from, to } => self.drag_to(from, to, false),
            Action::DragEnd { from, to } => self.drag_to(from, to, true),
            Action::Scroll { at, dir } => self.wheel(at, *dir),
            // The app launches the external editor; the editor only says
            // whether it may (the host toasts a refusal).
            Action::OpenExternalEditor => match self.external_refusal() {
                Some(r) => EditorOutcome::Rejected(r),
                None => EditorOutcome::Ignored,
            },
            Action::ExternalEdited(bytes) => self.replace_all(&bytes.0),
            Action::ReplaceSelection(bytes) => match self.selection() {
                Some(sel) => self.replace_selection(sel, &bytes.0),
                None => EditorOutcome::Rejected(Rejection::NoSelection),
            },
            Action::FixContentLength => self.fix_content_length(),
            _ => EditorOutcome::Ignored,
        };
        if !matches!(action, Action::Drag { .. }) {
            // Any other input ends a drag's auto-scroll (a lost DragEnd
            // must not leave the view scrolling).
            if let Some(d) = self.drag.as_mut() {
                d.outside = None;
            }
        }
        out
    }

    // ---- keyboard ---------------------------------------------------------

    pub(super) fn key(&mut self, chord: &KeyChord) -> EditorOutcome {
        let m = chord.mods;
        let shift = m.shift;
        // alt+arrows belong to Recast history and other tools.
        if m.alt && !m.ctrl && chord.text().is_none() {
            return EditorOutcome::Ignored;
        }
        match chord.key {
            Key::Left if m.ctrl => self.word_left(shift),
            Key::Right if m.ctrl => self.word_right(shift),
            Key::Left => self.left(shift),
            Key::Right => self.right(shift),
            Key::Up if m.ctrl => self.scroll_rows(-1),
            Key::Down if m.ctrl => self.scroll_rows(1),
            Key::Up => self.vertical(-1, shift),
            Key::Down => self.vertical(1, shift),
            Key::Home if m.ctrl => self.motion(0, shift),
            Key::End if m.ctrl => self.motion(self.msg.len(), shift),
            Key::Home => self.home(shift),
            Key::End => self.end(shift),
            Key::PageUp => self.page(-1, shift),
            Key::PageDown => self.page(1, shift),
            Key::Backspace if m.ctrl => self.delete_word_back(),
            Key::Backspace => self.backspace(),
            Key::Delete if m.ctrl => self.delete_word_forward(),
            Key::Delete => self.delete(),
            Key::Enter if !m.ctrl => self.newline(),
            Key::Char(_) => match chord.text() {
                Some(c) => {
                    let mut b = [0u8; 4];
                    self.insert(c.encode_utf8(&mut b).as_bytes().to_vec(), EditKind::Typing)
                }
                None => EditorOutcome::Ignored,
            },
            _ => EditorOutcome::Ignored,
        }
    }

    fn motion(&mut self, offset: usize, extend: bool) -> EditorOutcome {
        self.goal_x = None;
        self.move_to(offset, extend);
        EditorOutcome::Handled
    }

    pub(super) fn prev_boundary(&self, c: usize) -> usize {
        let buf = self.msg.as_bytes();
        if c == 0 {
            return 0;
        }
        let p = c - 1;
        if self.in_hex(p) {
            return p;
        }
        if let Some(gap) = self.pretty.map().and_then(|m| m.gap_at(p)) {
            return gap.start;
        }
        if buf.get(p) == Some(&b'\n') {
            return if p > 0 && buf.get(p - 1) == Some(&b'\r') {
                p - 1
            } else {
                p
            };
        }
        self.snap(p)
    }

    pub(super) fn next_boundary(&self, c: usize) -> usize {
        let buf = self.msg.as_bytes();
        let len = buf.len();
        if c >= len {
            return len;
        }
        if self.in_hex(c) {
            return c + 1;
        }
        if let Some(gap) = self.pretty.map().and_then(|m| m.gap_at(c)) {
            return gap.end;
        }
        match (buf.get(c), buf.get(c + 1)) {
            (Some(b'\r'), Some(b'\n')) => c + 2,
            (Some(b'\n'), _) => c + 1,
            _ => Glyphs::new(buf, Span::new(c, len), 0, self.display_options())
                .next()
                .map_or(len, |g| g.span.end),
        }
    }

    fn left(&mut self, extend: bool) -> EditorOutcome {
        if let (Some(sel), false) = (self.selection(), extend) {
            return self.motion(sel.start, false);
        }
        let p = self.prev_boundary(self.cursor);
        self.motion(p, extend)
    }

    fn right(&mut self, extend: bool) -> EditorOutcome {
        if let (Some(sel), false) = (self.selection(), extend) {
            return self.motion(sel.end, false);
        }
        let n = self.next_boundary(self.cursor);
        self.motion(n, extend)
    }

    pub(super) fn word_left_of(&self, c: usize) -> usize {
        let buf = self.msg.as_bytes();
        let mut i = c.min(buf.len());
        while i > 0 && buf.get(i - 1).is_some_and(|b| !is_word(*b)) {
            i -= 1;
        }
        while i > 0 && buf.get(i - 1).is_some_and(|b| is_word(*b)) {
            i -= 1;
        }
        self.snap(i)
    }

    fn word_right_of(&self, c: usize) -> usize {
        let buf = self.msg.as_bytes();
        let mut i = c;
        while buf.get(i).is_some_and(|b| !is_word(*b)) {
            i += 1;
        }
        while buf.get(i).is_some_and(|b| is_word(*b)) {
            i += 1;
        }
        self.snap(i)
    }

    fn word_left(&mut self, extend: bool) -> EditorOutcome {
        let p = self.word_left_of(self.cursor);
        self.motion(p, extend)
    }

    fn word_right(&mut self, extend: bool) -> EditorOutcome {
        let n = self.word_right_of(self.cursor);
        self.motion(n, extend)
    }

    /// Moves by `rows` visual rows keeping the goal column; past the first
    /// or last row the caret goes to the start or end of the message.
    pub(super) fn vertical(&mut self, rows: isize, extend: bool) -> EditorOutcome {
        let lay = self.layout();
        let row = lay.row_of(self.cursor);
        let x = self.goal_x.unwrap_or_else(|| lay.x_of(&row, self.cursor));
        let n = rows.unsigned_abs();
        let target = if rows < 0 {
            lay.retreat(row.at, n)
        } else {
            lay.advance(row.at, n)
        };
        let off = if target == row.at {
            if rows < 0 {
                0
            } else {
                self.msg.len()
            }
        } else {
            match lay.row(target) {
                Some(r) => lay.offset_at_x(&r, x),
                None => self.cursor,
            }
        };
        self.move_to(off, extend);
        self.goal_x = Some(x);
        EditorOutcome::Handled
    }

    pub(super) fn page(&mut self, dir: isize, extend: bool) -> EditorOutcome {
        let rows = self.page_rows().saturating_sub(1).max(1);
        let signed = isize::try_from(rows).unwrap_or(isize::MAX);
        self.scroll_rows(dir.saturating_mul(signed));
        self.vertical(dir.saturating_mul(signed), extend)
    }

    fn home(&mut self, extend: bool) -> EditorOutcome {
        let lay = self.layout();
        let line = lay.line_of(self.cursor);
        let start = match lay.text_line(line) {
            Some(l) => l.content.start,
            None => lay.row_of(self.cursor).start,
        };
        self.motion(start, extend)
    }

    fn end(&mut self, extend: bool) -> EditorOutcome {
        let lay = self.layout();
        let line = lay.line_of(self.cursor);
        let end = match lay.text_line(line) {
            // The end of a line the pretty view broke is the start of the
            // next: the caret stays before the last glyph, a selection
            // takes it.
            Some(l) if !extend && self.ends_soft(&l) => self.prev_boundary(l.content.end),
            Some(l) => l.content.end,
            None => {
                let r = lay.row_of(self.cursor);
                if r.end == self.msg.len() {
                    r.end
                } else {
                    r.end.saturating_sub(1).max(r.start)
                }
            }
        };
        self.motion(end, extend)
    }

    /// True when `l` ends at a break the pretty view added.
    fn ends_soft(&self, l: &hexe_core::http::Line) -> bool {
        l.ending.is_empty()
            && !l.content.is_empty()
            && l.content.end < self.msg.len()
            && self.pretty.map().is_some_and(|m| l.content.end >= m.base())
    }

    /// Scrolls the view by `rows` without moving the caret.
    pub(super) fn scroll_rows(&mut self, rows: isize) -> EditorOutcome {
        self.scroll_rows_in(self.geometry(self.view.area), rows)
    }

    /// [`scroll_rows`](Self::scroll_rows) for a geometry `g` the caller
    /// already has (a drag works its geometry out once per event).
    fn scroll_rows_in(&mut self, g: Geometry, rows: isize) -> EditorOutcome {
        let h = usize::from(g.text.height).max(1);
        let lay = self.layout_for(g.text.width);
        let top = lay.clamp(self.top);
        let n = rows.unsigned_abs();
        self.top = if rows < 0 {
            lay.retreat(top, n)
        } else {
            let moved = lay.advance(top, n);
            // Never scroll past the point where the last row sits at the
            // bottom. Only near the end is the exact limit worked out, so
            // scrolling a long wrapped line never lays all of it out.
            let (_, below) = lay.advance_counted(moved, h.saturating_sub(1));
            if below + 1 >= h {
                moved
            } else {
                moved.min(lay.max_top(h).max(top))
            }
        };
        EditorOutcome::Handled
    }

    // ---- editing ------------------------------------------------------------

    /// The selection, or an empty span at the caret.
    fn target(&self) -> Span {
        self.selection().unwrap_or(Span::empty(self.cursor))
    }

    /// Inserts over the selection (or at the caret). Typing over a
    /// selection stays [`EditKind::Typing`], so the replacement and the
    /// characters typed after it undo as one step, restoring the selection.
    fn insert(&mut self, bytes: Vec<u8>, kind: EditKind) -> EditorOutcome {
        let span = self.target();
        let kind = if span.is_empty() || kind == EditKind::Typing {
            kind
        } else {
            EditKind::Other
        };
        self.edit(span, bytes, kind)
    }

    /// True if typing at `offset` goes into the head.
    pub(super) fn in_head(&self, offset: usize) -> bool {
        !self.opts.plain_breaks && self.msg.region_at(offset) != Region::Body
    }

    /// The line ending of the head (CRLF unless the head uses LF).
    pub(super) fn head_eol(&self) -> &'static [u8] {
        self.msg.preferred_line_ending().as_bytes()
    }

    /// The body's own line ending (its first one); the head's if it has none.
    pub(super) fn body_eol(&self) -> &'static [u8] {
        let (body, none) = if self.opts.plain_breaks {
            (self.msg.as_bytes(), LineEnding::Lf.as_bytes())
        } else {
            (self.msg.body(), self.head_eol())
        };
        match body.iter().position(|b| *b == b'\n') {
            Some(i) if i > 0 && body.get(i - 1) == Some(&b'\r') => LineEnding::Crlf.as_bytes(),
            Some(_) => LineEnding::Lf.as_bytes(),
            None => none,
        }
    }

    pub(super) fn newline(&mut self) -> EditorOutcome {
        let at = self.target().start;
        let eol = if self.in_head(at) {
            self.head_eol()
        } else {
            self.body_eol()
        };
        self.insert(eol.to_vec(), EditKind::Other)
    }

    fn paste(&mut self, text: &str) -> EditorOutcome {
        if text.is_empty() {
            return EditorOutcome::Handled;
        }
        if let Some(put) = self.vim_put_due() {
            return self.vim_put(text, put);
        }
        let bytes = self.paste_bytes(text, self.target().start);
        self.insert(bytes, EditKind::Other)
    }

    /// `text` as a paste at `at` puts it into the message.
    pub(super) fn paste_bytes(&self, text: &str, at: usize) -> Vec<u8> {
        // QA-64: a non-UTF-8 paste was delivered lossily as `text`; recover its
        // raw bytes so the editor (and the Transmuter) keep them, shown as
        // `\xNN`, instead of the U+FFFD the string carries.
        match crate::terminal::raw_paste::recover(text) {
            Some(raw) => self.paste_raw(&raw, at),
            None => self.paste_raw(text.as_bytes(), at),
        }
    }

    /// `bytes` with the line ends a paste at `at` gets.
    pub(super) fn paste_raw(&self, bytes: &[u8], at: usize) -> Vec<u8> {
        let lay = self.layout();
        let line = lay.line_of(at);
        let at_line_start = lay.text_line(line).is_some_and(|l| l.content.start == at);
        let in_head = self.in_head(at);
        let (head_eol, body_eol) = (self.head_eol(), self.body_eol());
        normalise_paste_bytes(bytes, in_head, at_line_start, head_eol, body_eol)
    }

    pub(super) fn backspace(&mut self) -> EditorOutcome {
        if let Some(sel) = self.selection() {
            return self.edit(sel, Vec::new(), EditKind::Other);
        }
        let p = self.prev_boundary(self.cursor);
        if p == self.cursor {
            return EditorOutcome::Handled;
        }
        self.edit(Span::new(p, self.cursor), Vec::new(), EditKind::DeleteBack)
    }

    fn delete(&mut self) -> EditorOutcome {
        if let Some(sel) = self.selection() {
            return self.edit(sel, Vec::new(), EditKind::Other);
        }
        let n = self.next_boundary(self.cursor);
        if n == self.cursor {
            return EditorOutcome::Handled;
        }
        self.edit(
            Span::new(self.cursor, n),
            Vec::new(),
            EditKind::DeleteForward,
        )
    }

    pub(super) fn delete_word_back(&mut self) -> EditorOutcome {
        if let Some(sel) = self.selection() {
            return self.edit(sel, Vec::new(), EditKind::Other);
        }
        let p = self.word_left_of(self.cursor);
        self.edit(Span::new(p, self.cursor), Vec::new(), EditKind::Other)
    }

    /// The bytes [`Action::DeleteLine`] removes: the caret's whole line
    /// with its line end, or every line the selection touches (a selection
    /// that ends right after a line end does not take the next line). Lines
    /// end at LF (a CR before it goes with it); the last line has no line
    /// end and loses its text only, so the line end before it stays (in a
    /// request that can be the blank line that ends the head). Raw bytes,
    /// so it is the same on a buffer that is not UTF-8.
    fn line_delete_span(&self) -> Span {
        let buf = self.msg.as_bytes();
        let (from, to) = match self.selection() {
            // The last selected byte decides the last line.
            Some(sel) => (sel.start, sel.end.saturating_sub(1).max(sel.start)),
            None => (self.cursor, self.cursor),
        };
        let from = from.min(buf.len());
        let to = to.min(buf.len());
        let start = buf
            .get(..from)
            .and_then(|b| b.iter().rposition(|&c| c == b'\n'))
            .map_or(0, |i| i + 1);
        let end = buf
            .get(to..)
            .and_then(|b| b.iter().position(|&c| c == b'\n'))
            .map_or(buf.len(), |i| to + i + 1);
        Span::new(start, end.max(start))
    }

    /// [`Action::DeleteLine`] (K3): one edit, so one undo step; refused on
    /// a read-only buffer and in the hex view like any other edit.
    fn delete_line(&mut self) -> EditorOutcome {
        let span = self.line_delete_span();
        self.history.close_group();
        let out = self.edit(span, Vec::new(), EditKind::Other);
        self.history.close_group();
        out
    }

    fn delete_word_forward(&mut self) -> EditorOutcome {
        if let Some(sel) = self.selection() {
            return self.edit(sel, Vec::new(), EditKind::Other);
        }
        let n = self.word_right_of(self.cursor);
        self.edit(Span::new(self.cursor, n), Vec::new(), EditKind::Other)
    }

    // ---- selection ----------------------------------------------------------

    fn select(&mut self, span: Span) {
        let len = self.msg.len();
        self.anchor = Some(self.snap(span.start.min(len)));
        self.cursor = self.snap(span.end.min(len));
        self.goal_x = None;
        self.history.close_group();
        self.ensure_visible();
    }

    fn expand(&mut self) -> EditorOutcome {
        let cur = self.target();
        let next = if self.body_tokens_cold(cur) {
            self.expand_without_body_tokens(cur)
        } else {
            self.msg.expand_selection(cur)
        };
        if next == cur {
            return EditorOutcome::Handled;
        }
        self.expand_stack.push(cur);
        let stack = std::mem::take(&mut self.expand_stack);
        self.select(next);
        self.expand_stack = stack;
        EditorOutcome::Handled
    }

    fn shrink(&mut self) -> EditorOutcome {
        let Some(prev) = self.expand_stack.pop() else {
            return EditorOutcome::Handled;
        };
        let stack = std::mem::take(&mut self.expand_stack);
        if prev.is_empty() {
            self.anchor = None;
            self.cursor = prev.start;
            self.ensure_visible();
        } else {
            self.select(prev);
        }
        self.expand_stack = stack;
        EditorOutcome::Handled
    }

    /// [`HttpMessage::expand_selection`] without the body's structural
    /// tokens (they are still being computed in the background): head
    /// tokens and parameters, the word, the line, the section, everything.
    fn expand_without_body_tokens(&self, cur: Span) -> Span {
        let whole = Span::new(0, self.msg.len());
        if self.opts.mode != super::ViewMode::Http {
            // Plain bytes: word, line, everything (no HTTP parse).
            return self
                .word_at(cur.start)
                .into_iter()
                .chain(self.plain_line_at(cur.start))
                .filter(|c| c.encloses(cur) && c.len() > cur.len())
                .min_by_key(Span::len)
                .unwrap_or(whole);
        }
        self.msg
            .tokens()
            .iter()
            .map(|t| t.span)
            .chain(self.word_at(cur.start))
            .chain(self.msg.line_at(cur.start))
            .chain([self.msg.section_at(cur.start), whole])
            .filter(|c| c.encloses(cur) && c.len() > cur.len())
            .min_by_key(Span::len)
            .unwrap_or(whole)
    }

    /// The line around `offset` in plain bytes, without its line break
    /// (`\n` or `\r\n`); `None` past the end.
    fn plain_line_at(&self, offset: usize) -> Option<Span> {
        let buf = self.msg.as_bytes();
        if offset > buf.len() {
            return None;
        }
        let start = buf
            .get(..offset)
            .and_then(|b| b.iter().rposition(|&c| c == b'\n'))
            .map_or(0, |i| i + 1);
        let mut end = buf
            .get(offset..)
            .and_then(|b| b.iter().position(|&c| c == b'\n'))
            .map_or(buf.len(), |i| offset + i);
        if end > start && buf.get(end - 1) == Some(&b'\r') && end < buf.len() {
            end -= 1;
        }
        Some(Span::new(self.snap(start), self.snap(end.max(start))))
    }

    /// The word around `offset` (for double-click outside any token).
    fn word_at(&self, offset: usize) -> Option<Span> {
        let buf = self.msg.as_bytes();
        let mut s = offset;
        while s > 0 && buf.get(s - 1).is_some_and(|b| is_word(*b)) {
            s -= 1;
        }
        let mut e = offset;
        while buf.get(e).is_some_and(|b| is_word(*b)) {
            e += 1;
        }
        (e > s).then(|| Span::new(self.snap(s), self.snap(e)))
    }

    // ---- mouse ----------------------------------------------------------------

    /// Offset under a screen cell. With `clamp`, cells outside the text area
    /// map to the nearest edge (drags); without, they map to `None`.
    pub(super) fn offset_at_cell(&self, col: u16, row: u16, clamp: bool) -> Option<usize> {
        self.offset_in(self.geometry(self.view.area), col, row, clamp)
    }

    /// [`offset_at_cell`](Self::offset_at_cell) for a geometry `g` the
    /// caller already has.
    fn offset_in(&self, g: Geometry, col: u16, row: u16, clamp: bool) -> Option<usize> {
        let body = ratatui::layout::Rect {
            x: g.gutter.x,
            width: g.gutter.width + g.text.width,
            ..g.text
        };
        if body.is_empty() {
            return None;
        }
        let inside = body.contains(ratatui::layout::Position::new(col, row));
        if !inside && !clamp {
            return None;
        }
        let row = row.clamp(body.y, body.bottom() - 1);
        let col = col.clamp(body.x, body.right().saturating_sub(1));
        let lay = self.layout_for(g.text.width);
        let mut a = lay.clamp(self.top);
        for _ in 0..(row - body.y) {
            match lay.next(a) {
                Some(n) => a = n,
                None => return Some(self.msg.len()),
            }
        }
        let r = lay.row(a)?;
        if col < g.text.x {
            return Some(r.start);
        }
        let mut x = usize::from(col - g.text.x);
        if !self.opts.wrap {
            x += self.hcol;
        }
        // A drag past the end of a line the pretty view broke takes all of
        // it.
        if clamp && r.soft && x >= lay.row_width(&r) {
            return Some(r.end);
        }
        Some(lay.offset_at_x(&r, x))
    }

    fn click(&mut self, at: &MouseAt) -> EditorOutcome {
        let Some(off) = self.offset_at_cell(at.column, at.row, false) else {
            return self.ignore_unless_inside(at);
        };
        self.drag = None;
        self.goal_x = None;
        self.move_to(off, at.mods.shift);
        EditorOutcome::Handled
    }

    fn double_click(&mut self, at: &MouseAt) -> EditorOutcome {
        let Some(off) = self.offset_at_cell(at.column, at.row, false) else {
            return self.ignore_unless_inside(at);
        };
        let span = if self.in_hex(off) {
            None
        } else if self.body_tokens_cold(Span::new(off, off.saturating_add(1))) {
            // Never tokenize a large body on the UI thread (2 MiB of JSON
            // takes 50-180 ms): words until the background tokens land.
            self.word_at(off)
        } else {
            self.msg
                .token_at(off)
                .map(|t| t.span)
                .or_else(|| self.word_at(off))
        };
        match span {
            Some(s) => self.select(s),
            None => self.move_to(off, false),
        }
        self.expand_stack.clear();
        EditorOutcome::Handled
    }

    fn triple_click(&mut self, at: &MouseAt) -> EditorOutcome {
        let Some(off) = self.offset_at_cell(at.column, at.row, false) else {
            return self.ignore_unless_inside(at);
        };
        let span = if self.in_hex(off) {
            let r = self.layout().row_of(off);
            Some(Span::new(r.start, r.end))
        } else if self.pretty.map().is_some_and(|m| off >= m.base()) {
            let lay = self.layout();
            lay.text_line(lay.line_of(off)).map(|l| l.content)
        } else if self.opts.mode != super::ViewMode::Http {
            self.plain_line_at(off)
        } else {
            self.msg.line_at(off)
        };
        if let Some(s) = span {
            self.select(s);
        }
        self.expand_stack.clear();
        EditorOutcome::Handled
    }

    fn ignore_unless_inside(&self, at: &MouseAt) -> EditorOutcome {
        if self
            .view
            .area
            .contains(ratatui::layout::Position::new(at.column, at.row))
        {
            EditorOutcome::Handled
        } else {
            EditorOutcome::Ignored
        }
    }

    fn drag_to(&mut self, from: &MouseAt, to: &MouseAt, end: bool) -> EditorOutcome {
        // Playtest A2: the geometry is worked out once per drag event
        // (it was built again for every offset, scroll and layout).
        let g = self.geometry(self.view.area);
        let cell = (from.column, from.row);
        let anchor = match self.drag {
            Some(d) if d.from == cell => d.anchor,
            _ => match self.offset_in(g, from.column, from.row, false) {
                Some(a) => a,
                None => return EditorOutcome::Ignored,
            },
        };
        // Dragging past the top or bottom edge scrolls one row per event,
        // and (driven by `tick`) keeps scrolling while the mouse is held
        // still out there.
        let text = g.text;
        let outside =
            (!end && (to.row < text.y || to.row >= text.bottom())).then_some((to.column, to.row));
        self.drag = (!end).then_some(DragState {
            from: cell,
            anchor,
            outside,
            scrolled_at: Instant::now(),
        });
        self.drag_scroll(g, anchor, to.column, to.row);
        EditorOutcome::Handled
    }

    /// One drag step at pointer cell (`col`, `row`): scroll a row if it is
    /// past the top or bottom edge, then extend the selection to it.
    fn drag_scroll(&mut self, g: Geometry, anchor: usize, col: u16, row: u16) {
        let text = g.text;
        if row < text.y {
            self.scroll_rows_in(g, -1);
        } else if row >= text.bottom() {
            self.scroll_rows_in(g, 1);
        }
        let Some(off) = self.offset_in(g, col, row, true) else {
            return;
        };
        let len = self.msg.len();
        self.anchor = Some(self.snap(anchor.min(len)));
        self.cursor = self.snap(off.min(len));
        self.goal_x = None;
        self.history.close_group();
        self.expand_stack.clear();
        if !self.opts.wrap {
            self.ensure_visible_in(g);
        }
    }

    /// Auto-scroll for a drag held still above or below the view.
    pub(super) fn tick_autoscroll(&mut self) -> bool {
        let Some(d) = self.drag else {
            return false;
        };
        let Some((col, row)) = d.outside else {
            return false;
        };
        if d.scrolled_at.elapsed() < AUTOSCROLL_EVERY {
            return false;
        }
        let before = (self.top, self.cursor);
        let g = self.geometry(self.view.area);
        self.drag_scroll(g, d.anchor, col, row);
        if let Some(d) = self.drag.as_mut() {
            d.scrolled_at = Instant::now();
        }
        (self.top, self.cursor) != before
    }

    /// Shows the position a scroll bar drag asks for (A3), in the bar's
    /// unit: a line without wrap, an estimated row with it (QA-2956,
    /// [`Self::wrap_scale`]). Never past the point where the last row sits
    /// at the bottom.
    fn scroll_to_bar(&mut self, to: u64) -> EditorOutcome {
        let g = self.geometry(self.view.area);
        let h = usize::from(g.text.height).max(1);
        let lay = self.layout_for(g.text.width);
        let want = if self.opts.wrap {
            let byte = self.wrap_scale(&lay, g.text).byte_of(to);
            lay.anchor_of(byte.min(self.msg.len()))
        } else {
            let to = usize::try_from(to).unwrap_or(usize::MAX);
            lay.clamp(Anchor { line: to, sub: 0 })
        };
        self.top = want.min(lay.max_top(h));
        EditorOutcome::Handled
    }

    fn wheel(&mut self, at: &MouseAt, dir: ScrollDir) -> EditorOutcome {
        let goto = at
            .target
            .as_ref()
            .and_then(|t| t.scroll_goto(crate::hit::ScrollAxis::Vertical));
        if let Some(to) = goto {
            return self.scroll_to_bar(to);
        }
        let n = isize::from(i16::try_from(self.opts.scroll_lines).unwrap_or(i16::MAX)).max(1);
        let dir = match (dir, at.mods.shift) {
            (ScrollDir::Up, true) => ScrollDir::Left,
            (ScrollDir::Down, true) => ScrollDir::Right,
            (d, _) => d,
        };
        match dir {
            ScrollDir::Up => self.scroll_rows(-n),
            ScrollDir::Down => self.scroll_rows(n),
            ScrollDir::Left | ScrollDir::Right if self.opts.wrap => EditorOutcome::Handled,
            ScrollDir::Left => {
                self.hcol = self.hcol.saturating_sub(n.unsigned_abs() * 2);
                EditorOutcome::Handled
            }
            ScrollDir::Right => {
                let limit = self.max_hcol().max(self.hcol);
                self.hcol = self.hcol.saturating_add(n.unsigned_abs() * 2).min(limit);
                EditorOutcome::Handled
            }
        }
    }

    /// The furthest horizontal scroll: the end of the widest visible row
    /// (plus the cell a caret after it takes) at the right edge.
    fn max_hcol(&self) -> usize {
        let g = self.geometry(self.view.area);
        let width = usize::from(g.text.width).max(1);
        let lay = self.layout();
        let mut a = lay.clamp(self.top);
        let mut widest = 0;
        for _ in 0..g.text.height.max(1) {
            if let Some(r) = lay.row(a) {
                widest = widest.max(lay.row_width(&r));
            }
            match lay.next(a) {
                Some(n) => a = n,
                None => break,
            }
        }
        (widest + 1).saturating_sub(width)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // K10: a response body is not a head, though it has no empty line.
    #[test]
    fn plain_breaks_are_the_texts_own() {
        let typed = |text: &str, plain_breaks| {
            let msg = hexe_core::http::HttpMessage::response(text.to_owned());
            let mut ed = Editor::new(msg).with_options(crate::editor::EditorOptions {
                mode: crate::editor::ViewMode::Text,
                plain_breaks,
                ..crate::editor::EditorOptions::default()
            });
            ed.set_cursor(text.len());
            ed.handle(&Action::Key(KeyChord::new(
                crate::keymap::Mods::NONE,
                Key::Enter,
            )));
            ed.handle(&Action::Paste("x\r\ny\nz\rq".to_owned()));
            String::from_utf8_lossy(ed.message().as_bytes()).into_owned()
        };
        assert_eq!(typed("a", true), "a\nx\r\ny\nz\nq");
        assert_eq!(typed("a\r\nb", true), "a\r\nb\r\nx\r\ny\nz\r\nq");
        assert_eq!(typed("a", false), "a\r\nx\r\ny\r\nz\r\nq");
    }

    #[test]
    fn paste_normalises_head_and_keeps_body() {
        let crlf = b"\r\n";
        // Head: everything up to the paste's blank line becomes CRLF; the
        // body after it keeps LF.
        let got = normalise_paste("GET / HTTP/1.1\nHost: a\n\n{\n}\n", true, true, crlf, crlf);
        assert_eq!(got, b"GET / HTTP/1.1\r\nHost: a\r\n\r\n{\n}\n");
        // Lone CRs (terminal paste) become line breaks in either place.
        let got = normalise_paste("a\rb", true, false, crlf, b"\n");
        assert_eq!(got, b"a\r\nb");
        let got = normalise_paste("a\rb\r\nc", false, false, crlf, b"\n");
        assert_eq!(got, b"a\nb\r\nc");
        // A leading break mid-line does not end the head.
        let got = normalise_paste("\nX: y\n", true, false, crlf, crlf);
        assert_eq!(got, b"\r\nX: y\r\n");
    }
}
