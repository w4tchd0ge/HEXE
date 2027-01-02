//! Carries out what [`super::Pending`] parsed: motions and spans are worked
//! out on the raw bytes, and every change is one [`Editor::edit`].

use hexe_core::http::{EditSource, Span};

use super::super::history::EditKind;
use super::super::{Editor, EditorOutcome, Rejection, ViewMode};
use super::{
    class, on, Ask, At, Cmd, Deleted, Fed, ModeChip, Motion, Object, On, Op, Put, Seek, Thing,
    VimState, VimSub, DELETED, SWITCH,
};
use crate::action::{Action, Conversion};
use crate::keymap::chord::Key;
use crate::keymap::KeyChord;

/// The goal column of `$`: past every line's end, so `j` stays there.
const FAR: usize = 1 << 30;

/// Most bytes a counted paste repeats itself to.
const MAX_REPEATED: usize = 1024 * 1024;

fn blank(b: u8) -> bool {
    matches!(b, b' ' | b'\t')
}

impl Put {
    /// How often a text of `len` bytes is put.
    fn times(self, len: usize) -> usize {
        self.count.min((MAX_REPEATED / len.max(1)).max(1))
    }
}

impl Editor {
    /// True for an editor vim mode applies to, whatever the switch says.
    pub fn may_be_modal(&self) -> bool {
        self.opts.modal && !self.opts.read_only && self.opts.mode != ViewMode::Hex
    }

    /// True while this editor's keys are vim's.
    pub fn modal(&self) -> bool {
        on() && self.may_be_modal()
    }

    /// The state, unless the switch was thrown since: then a fresh one.
    fn vim_now(&self) -> Option<&VimState> {
        (self.vim.epoch == SWITCH.get().epoch).then_some(&self.vim)
    }

    /// The vim sub-mode; `None` in HEXE mode.
    pub fn vim_sub(&self) -> Option<VimSub> {
        if !self.modal() {
            return None;
        }
        let state = self.vim_now();
        Some(if state.is_some_and(|v| v.insert) {
            VimSub::Insert
        } else if self.vim_lines().is_some() {
            VimSub::Visual { line: true }
        } else if self.selection().is_some() {
            VimSub::Visual { line: false }
        } else {
            VimSub::Normal
        })
    }

    /// True in Normal with nothing pending: `Esc` has nothing to leave and
    /// means what it means outside the editor.
    pub fn vim_idle(&self) -> bool {
        self.vim_sub() == Some(VimSub::Normal)
            && self.vim_now().is_none_or(|v| v.pending.is_empty())
    }

    /// The mode chip: none in an editor vim mode never applies to, nor
    /// before the switch was first thrown.
    pub fn mode_chip(&self) -> Option<ModeChip> {
        if !self.may_be_modal() || !SWITCH.get().named {
            return None;
        }
        let Some(sub) = self.vim_sub() else {
            return Some(ModeChip {
                text: "HEXE".to_owned(),
                armed: false,
                modal: false,
            });
        };
        let mut text = sub.label().to_owned();
        if let Some(v) = self.vim_now().filter(|v| !v.pending.typed.is_empty()) {
            text.push(' ');
            text.push_str(&v.pending.typed);
        }
        Some(ModeChip {
            text,
            armed: sub == VimSub::Normal,
            modal: true,
        })
    }

    /// The offset of the glyph the caret stands on where the caret is a
    /// block (Normal and Visual); `None` where it is between two glyphs.
    pub fn block_at(&self) -> Option<usize> {
        match self.vim_sub()? {
            VimSub::Insert => None,
            VimSub::Normal => Some(self.on_glyph(self.cursor)),
            VimSub::Visual { .. } => Some(self.vim_head()),
        }
    }

    fn asked(&self) -> std::sync::MutexGuard<'_, Option<Ask>> {
        self.ask
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(super) fn ask_for(&self, ask: Ask) {
        *self.asked() = Some(ask);
    }

    /// Takes what the last key asks of the app.
    pub fn take_ask(&self) -> Option<Ask> {
        self.asked().take()
    }

    /// Before an action: starts over after a flip of the switch, and drops
    /// what other input than a key ends.
    pub(in super::super) fn vim_sync(&mut self, action: &Action) {
        let epoch = SWITCH.get().epoch;
        if self.vim.epoch != epoch {
            self.vim = VimState {
                epoch,
                ..VimState::default()
            };
            self.history.end_session();
        }
        *self.asked() = None;
        if !matches!(
            action,
            Action::Key(_) | Action::Paste(_) | Action::Scroll { .. }
        ) {
            self.vim.pending = super::Pending::default();
            if self.history.in_session() {
                // What a menu or the mouse does in Insert is a step of its
                // own.
                self.history.begin_session();
            }
        }
    }

    // ---- keys ---------------------------------------------------------------

    /// A key in vim mode. Every one is taken: none is left for the host.
    pub(in super::super) fn vim_key(&mut self, chord: &KeyChord) -> EditorOutcome {
        self.vim.put = None;
        let m = chord.mods;
        let leaves = chord.key == Key::Esc
            || (m.ctrl && !m.alt && matches!(chord.key, Key::Char('[' | 'c')));
        if leaves {
            return self.vim_normal();
        }
        if self.vim.insert {
            return self.vim_insert_key(chord);
        }
        let named = !matches!(chord.key, Key::Char(_) | Key::Enter | Key::Backspace);
        if named && (m.shift || m.ctrl) && self.vim.pending.is_empty() {
            // Shift+arrows select and Ctrl+arrows go by words, as in HEXE
            // mode.
            return match self.key(chord) {
                EditorOutcome::Ignored => EditorOutcome::Handled,
                out => out,
            };
        }
        let visual = self.selection().is_some();
        match self.vim.pending.feed(chord, visual) {
            Fed::More | Fed::Nothing => EditorOutcome::Handled,
            Fed::Done(cmd) => {
                if !visual {
                    self.cursor = self.on_glyph(self.cursor);
                }
                let out = self.vim_run(cmd);
                if self.vim_sub() == Some(VimSub::Normal) {
                    self.cursor = self.on_glyph(self.cursor);
                    self.ensure_visible();
                }
                out
            }
        }
    }

    fn vim_insert_key(&mut self, chord: &KeyChord) -> EditorOutcome {
        let before = self.cursor;
        let ctrl = match chord.key {
            Key::Char(c) if chord.text().is_none() => chord.mods.ctrl.then_some(c),
            _ => None,
        };
        let out = match ctrl {
            Some('w') => self.delete_word_back(),
            Some('h') => self.backspace(),
            Some('u') => {
                let start = self.line_start(self.cursor);
                self.edit(Span::new(start, self.cursor), Vec::new(), EditKind::Other)
            }
            Some('j' | 'm') => self.newline(),
            _ => self.key(chord),
        };
        if out == EditorOutcome::Handled && self.cursor != before {
            // Moving away ends the undo step, as in vim.
            self.history.begin_session();
        }
        match out {
            EditorOutcome::Ignored => EditorOutcome::Handled,
            out => out,
        }
    }

    /// Back to Normal from anywhere: the caret steps onto the glyph before
    /// it out of Insert, a selection and a pending command go.
    pub(in super::super) fn vim_normal(&mut self) -> EditorOutcome {
        let at = match self.vim_sub() {
            Some(VimSub::Insert) => {
                if self.cursor > self.line_start(self.cursor) {
                    self.prev_boundary(self.cursor)
                } else {
                    self.cursor
                }
            }
            Some(VimSub::Visual { .. }) => self.vim_head(),
            _ => self.cursor,
        };
        self.vim.pending = super::Pending::default();
        self.vim.put = None;
        self.vim.insert = false;
        self.vim.lines = None;
        self.history.end_session();
        self.goal_x = None;
        self.move_to(self.on_glyph(at), false);
        EditorOutcome::Handled
    }

    /// Insert, typing at `at`; refused where typing is.
    pub(in super::super) fn vim_insert(&mut self, at: usize) -> EditorOutcome {
        let was = self.caret();
        self.goal_x = None;
        self.move_to(at, false);
        if let Some(r) = self.insert_refusal() {
            self.restore(was);
            return EditorOutcome::Rejected(r);
        }
        self.vim_begin_insert();
        EditorOutcome::Handled
    }

    fn vim_begin_insert(&mut self) {
        self.vim.insert = true;
        self.vim.lines = None;
        self.vim.last = None;
        if !self.history.in_session() {
            self.history.begin_session();
        }
    }

    // ---- commands -------------------------------------------------------------

    fn vim_run(&mut self, cmd: Cmd) -> EditorOutcome {
        match cmd {
            Cmd::Move(m, n) => {
                if let Motion::Seek(s) = m {
                    self.vim.seek = Some(s);
                }
                let from = self.vim_head();
                if let Some(to) = self.vim_goto(from, m, n) {
                    let goal = self.goal_x;
                    self.vim_place(to);
                    self.goal_x = goal;
                }
                EditorOutcome::Handled
            }
            Cmd::Op(op, on, n) => self.vim_op(cmd, op, on, n),
            Cmd::Insert(at) => {
                let c = self.cursor;
                self.vim_insert(match at {
                    At::Caret => c,
                    At::After if self.at_eol(c) => c,
                    At::After => self.next_boundary(c),
                    At::FirstNonBlank => self.first_non_blank(c),
                    At::LineEnd => self.line_end(c).0,
                })
            }
            Cmd::Open { above } => {
                self.history.begin_session();
                let out = self.open_line(above);
                if out == EditorOutcome::Edited {
                    self.vim_begin_insert();
                } else {
                    self.history.end_session();
                }
                out
            }
            Cmd::Replace(ch, n) => {
                let out = self.vim_replace(ch, n);
                self.vim_changed(cmd, out)
            }
            Cmd::Join(n) => {
                let out = self.join_lines(n.max(2));
                self.vim_changed(cmd, out)
            }
            Cmd::Put { before, count } => {
                let put = Put { before, count };
                self.vim.last = Some(cmd);
                if let Some(deleted) = DELETED.with_borrow(Clone::clone) {
                    return self.vim_put_deleted(&deleted, put);
                }
                self.vim.put = Some(put);
                self.ask_for(Ask::Paste);
                EditorOutcome::Handled
            }
            Cmd::Undo(times) | Cmd::Redo(times) => {
                let undo = matches!(cmd, Cmd::Undo(_));
                self.ask_for(Ask::History { undo, times });
                EditorOutcome::Handled
            }
            Cmd::Visual { line } => {
                self.vim_visual(line);
                EditorOutcome::Handled
            }
            Cmd::SwapEnds => {
                let (origin, head) = (self.vim_origin(), self.vim_head());
                if self.vim_lines().is_some() {
                    self.select_lines(head, origin);
                } else {
                    self.select_glyphs(head, origin);
                }
                EditorOutcome::Handled
            }
            Cmd::Select(object) => {
                if let Some(s) = self.vim_object(self.vim_head(), object) {
                    if !s.is_empty() {
                        self.vim.lines = None;
                        self.set_selection(s);
                    }
                }
                EditorOutcome::Handled
            }
            Cmd::Again(n) => match self.vim.last {
                Some(cmd) => self.vim_run(with_count(cmd, n)),
                None => EditorOutcome::Rejected(Rejection::NoRepeat),
            },
            Cmd::Find(f) => {
                self.ask_for(Ask::Find(f));
                EditorOutcome::Handled
            }
            Cmd::ScrollRows { down, count } => {
                let rows = signed(count);
                self.scroll_rows(if down { rows } else { -rows })
            }
            Cmd::CommandLine => EditorOutcome::Rejected(Rejection::NoCommandLine),
        }
    }

    /// Remembers a change that went through for `.`.
    fn vim_changed(&mut self, cmd: Cmd, out: EditorOutcome) -> EditorOutcome {
        if out == EditorOutcome::Edited {
            self.vim.last = Some(cmd);
        }
        out
    }

    /// One undo or redo step in vim mode: it brings back no selection, which
    /// would be Visual.
    pub(in super::super) fn vim_history(&mut self, undo: bool) -> EditorOutcome {
        let out = if undo { self.undo() } else { self.redo() };
        self.anchor = None;
        self.vim.lines = None;
        if !self.vim.insert {
            self.cursor = self.on_glyph(self.cursor);
            self.ensure_visible();
        }
        out
    }

    fn vim_visual(&mut self, line: bool) {
        let (origin, head) = (self.vim_origin(), self.vim_head());
        let is_line = self.vim_lines().is_some();
        if self.selection().is_some() && is_line == line {
            let _ = self.vim_normal();
        } else if line {
            self.select_lines(origin, head);
        } else {
            self.select_glyphs(origin, head);
        }
    }

    fn vim_op(&mut self, cmd: Cmd, op: Op, target: On, n: Option<usize>) -> EditorOutcome {
        let Some((span, lines)) = self.vim_span(op, target, n) else {
            return EditorOutcome::Handled;
        };
        let selected = matches!(target, On::Selection { .. });
        self.vim.lines = None;
        self.history.close_group();
        let out = match op {
            Op::Yank => {
                let bytes = self.vim_taken(span, lines).bytes;
                if !bytes.is_empty() {
                    self.ask_for(Ask::Copy(bytes));
                }
                if selected || !lines {
                    self.move_to(span.start, false);
                }
                return EditorOutcome::Handled;
            }
            Op::Delete => {
                let taken = self.vim_taken(span, lines);
                let out = self.edit(span, Vec::new(), EditKind::Other);
                self.anchor = None;
                if out == EditorOutcome::Edited {
                    DELETED.set(Some(taken));
                }
                if out == EditorOutcome::Edited && lines {
                    self.move_to(self.first_non_blank(span.start), false);
                }
                out
            }
            Op::Change => {
                let taken = (!span.is_empty()).then(|| self.vim_taken(span, lines));
                // The line stays, empty.
                let end = if lines {
                    self.line_end(span.end.saturating_sub(1).max(span.start)).0
                } else {
                    span.end
                };
                let span = Span::new(span.start, end.max(span.start));
                if self.in_hex(span.start) {
                    return EditorOutcome::Rejected(Rejection::BinaryBody);
                }
                self.history.begin_session();
                let out = self.edit(span, Vec::new(), EditKind::Other);
                if matches!(out, EditorOutcome::Rejected(_)) {
                    self.history.end_session();
                    return out;
                }
                if taken.is_some() {
                    DELETED.set(taken);
                }
                self.move_to(span.start, false);
                self.vim_begin_insert();
                return out;
            }
            Op::Decode | Op::Encode => {
                let end = if lines {
                    self.line_end(span.end.saturating_sub(1).max(span.start)).0
                } else {
                    span.end
                };
                self.anchor = Some(span.start);
                self.cursor = end.max(span.start);
                let how = if op == Op::Decode {
                    Conversion::UrlDecode
                } else {
                    Conversion::UrlEncode
                };
                let out = self.convert(how.transform());
                self.move_to(span.start, false);
                out
            }
        };
        self.history.close_group();
        if selected {
            // A selection is not there to repeat on.
            if out == EditorOutcome::Edited {
                self.vim.last = None;
            }
            return out;
        }
        self.vim_changed(cmd, out)
    }

    /// The bytes an operator takes. A line always has a line end, also the
    /// message's last one, so it is put as one.
    fn vim_taken(&self, span: Span, lines: bool) -> Deleted {
        let mut bytes = self.msg.span_bytes(span).to_vec();
        if lines && bytes.last() != Some(&b'\n') {
            bytes.extend_from_slice(self.eol_at(span.start));
        }
        Deleted {
            bytes,
            lines,
            head: self.in_head(span.start),
            recorded: self
                .msg
                .plain_names()
                .iter()
                .any(|p| p.span.start < span.end && span.start < p.span.end),
        }
    }

    fn vim_replace(&mut self, ch: char, n: usize) -> EditorOutcome {
        let mut one = [0u8; 4];
        let with: &[u8] = ch.encode_utf8(&mut one).as_bytes();
        self.history.close_group();
        let out = if let Some(sel) = self.selection() {
            // Every glyph but the line ends.
            let mut bytes = Vec::with_capacity(sel.len());
            let mut at = sel.start;
            while at < sel.end {
                let next = self.next_boundary(at).min(sel.end);
                if next <= at {
                    break;
                }
                if self.at_eol(at) {
                    bytes.extend_from_slice(self.msg.span_bytes(Span::new(at, next)));
                } else {
                    bytes.extend_from_slice(with);
                }
                at = next;
            }
            let out = self.edit(sel, bytes, EditKind::Other);
            self.move_to(sel.start, false);
            out
        } else {
            let from = self.cursor;
            let mut to = from;
            for _ in 0..n {
                // As in vim: too few characters left, no change.
                if self.at_eol(to) {
                    return EditorOutcome::Handled;
                }
                to = self.next_boundary(to);
            }
            let bytes = if ch == '\n' {
                self.eol_at(from).to_vec()
            } else {
                with.repeat(n)
            };
            let out = self.edit(Span::new(from, to), bytes, EditKind::Other);
            if ch != '\n' && out == EditorOutcome::Edited {
                self.move_to(self.prev_boundary(self.cursor), false);
            }
            out
        };
        self.history.close_group();
        out
    }

    /// The paste [`Cmd::Put`] waits for, once.
    pub(in super::super) fn vim_put_due(&mut self) -> Option<Put> {
        let put = self.vim.put.take();
        put.filter(|_| self.modal())
    }

    /// Puts the clipboard's `text` after (or before) the caret: whole lines,
    /// when it ends in a line end, as lines of their own.
    pub(in super::super) fn vim_put(&mut self, text: &str, put: Put) -> EditorOutcome {
        let text = text.repeat(put.times(text.len()));
        let whole = text.ends_with(['\n', '\r']);
        self.vim_put_with(put.before, whole, EditSource::User, |ed, at| {
            ed.paste_bytes(&text, at)
        })
    }

    /// Puts what was deleted, byte for byte. Only between the head and the
    /// body do line ends become the ones a paste has there: a bare LF from a
    /// body would break the head.
    fn vim_put_deleted(&mut self, deleted: &Deleted, put: Put) -> EditorOutcome {
        let bytes = deleted.bytes.repeat(put.times(deleted.bytes.len()));
        let source = if deleted.recorded {
            EditSource::Received
        } else {
            EditSource::User
        };
        self.vim_put_with(put.before, deleted.lines, source, |ed, at| {
            if ed.in_head(at) == deleted.head {
                bytes.clone()
            } else {
                ed.paste_raw(&bytes, at)
            }
        })
    }

    /// Puts what `bytes_at` gives for an offset, as whole lines or not.
    fn vim_put_with(
        &mut self,
        before: bool,
        whole: bool,
        source: EditSource,
        bytes_at: impl Fn(&Self, usize) -> Vec<u8>,
    ) -> EditorOutcome {
        self.history.close_group();
        let out = if let Some(sel) = self.selection() {
            let lines = self.vim_lines().is_some();
            let mut bytes = bytes_at(self, sel.start);
            if lines && !whole && self.msg.span_bytes(sel).ends_with(b"\n") {
                bytes.extend_from_slice(self.eol_at(sel.start));
            }
            let out = self.edit_from(sel, bytes, EditKind::Other, source);
            if out == EditorOutcome::Edited {
                self.move_to(self.prev_boundary(self.cursor).max(sel.start), false);
            }
            out
        } else if whole {
            let (content, full) = self.line_end(self.cursor);
            let start = self.line_start(self.cursor);
            // Nothing after the last line end (an empty body, or the last
            // line was just deleted): the lines go there, not below it.
            let nothing = start == full;
            let (at, bytes, first) = if before && !nothing {
                (start, bytes_at(self, start), start)
            } else if full > content {
                (full, bytes_at(self, full), full)
            } else {
                // The last line has no line end: it gets one, the text's
                // last goes.
                let eol: &[u8] = if nothing { b"" } else { self.eol_at(content) };
                let mut bytes = eol.to_vec();
                bytes.extend_from_slice(&bytes_at(self, content));
                let end = bytes.len();
                let cut =
                    usize::from(bytes.ends_with(b"\n")) + usize::from(bytes.ends_with(b"\r\n"));
                bytes.truncate(end - cut);
                (content, bytes, content + eol.len())
            };
            let out = self.edit_from(Span::empty(at), bytes, EditKind::Other, source);
            if out == EditorOutcome::Edited {
                self.move_to(self.first_non_blank(first), false);
            }
            out
        } else {
            let at = if before || self.at_eol(self.cursor) {
                self.cursor
            } else {
                self.next_boundary(self.cursor)
            };
            let bytes = bytes_at(self, at);
            let out = self.edit_from(Span::empty(at), bytes, EditKind::Other, source);
            if out == EditorOutcome::Edited {
                self.move_to(self.prev_boundary(self.cursor), false);
            }
            out
        };
        self.vim.lines = None;
        self.history.close_group();
        out
    }

    // ---- line edits (Actions of their own, in HEXE mode too) ------------------

    /// [`Action::DeleteToEol`]: from the caret to the line's end, one step.
    pub(in super::super) fn delete_to_eol(&mut self) -> EditorOutcome {
        let at = self.block_at().unwrap_or(self.cursor);
        self.history.close_group();
        let end = self.line_end(at).0;
        let out = self.edit(Span::new(at, end.max(at)), Vec::new(), EditKind::Other);
        self.history.close_group();
        out
    }

    /// [`Action::OpenLine`]: an empty line below or above the caret's, the
    /// caret on it. The caller closes the undo group.
    pub(in super::super) fn open_line(&mut self, above: bool) -> EditorOutcome {
        let line = self.block_at().unwrap_or(self.cursor);
        let at = if above {
            self.line_start(line)
        } else {
            self.line_end(line).0
        };
        let out = self.edit(Span::empty(at), self.eol_at(at).to_vec(), EditKind::Other);
        if above && out == EditorOutcome::Edited {
            self.cursor = at;
            self.ensure_visible();
        }
        out
    }

    /// [`Action::JoinLine`]: `n` lines from the caret's (or every line the
    /// selection touches) as one, as vim's `J` does it: one space for the
    /// line end and the indent after it, none before `)`, after a blank or
    /// for an empty line. One undo step.
    pub(in super::super) fn join_lines(&mut self, n: usize) -> EditorOutcome {
        let (from, last) = match self.selection() {
            Some(s) => (s.start, Some(self.prev_boundary(s.end).max(s.start))),
            None => (self.cursor, None),
        };
        let (start, mut full) = self.line_end(from);
        let mut end = start;
        let mut out: Vec<u8> = Vec::new();
        let mut caret = start;
        let mut joins = 0;
        loop {
            let more = match last {
                // A selection inside one line still joins the next.
                Some(l) => joins == 0 || full <= l,
                None => joins + 1 < n,
            };
            if !more || full <= end {
                break;
            }
            let content = self.line_end(full);
            let text = self.msg.span_bytes(Span::new(full, content.0));
            let indent = text.iter().take_while(|b| blank(**b)).count();
            let text = text.get(indent..).unwrap_or_default();
            let before = out.last().copied().or_else(|| {
                (start > self.line_start(from))
                    .then(|| self.msg.as_bytes().get(start - 1).copied())
                    .flatten()
            });
            caret = start + out.len();
            if !text.is_empty() && !text.starts_with(b")") && before.is_some_and(|b| !blank(b)) {
                out.push(b' ');
            }
            out.extend_from_slice(text);
            (end, full) = content;
            joins += 1;
        }
        if joins == 0 {
            return EditorOutcome::Handled;
        }
        self.history.close_group();
        let done = self.edit_from(
            Span::new(start, end),
            out,
            EditKind::Other,
            EditSource::Derived,
        );
        self.history.close_group();
        if done == EditorOutcome::Edited {
            self.move_to(caret, false);
        }
        done
    }

    // ---- where things are -------------------------------------------------------

    /// The line end typed at `at`.
    fn eol_at(&self, at: usize) -> &'static [u8] {
        if self.in_head(at) {
            self.head_eol()
        } else {
            self.body_eol()
        }
    }

    /// True at a line end or at the end of the message.
    fn at_eol(&self, at: usize) -> bool {
        let buf = self.msg.as_bytes();
        match buf.get(at) {
            None => true,
            Some(_) if self.in_hex(at) => false,
            Some(b'\n') => true,
            Some(b'\r') => buf.get(at + 1) == Some(&b'\n'),
            Some(_) => false,
        }
    }

    /// `at`, or the glyph before it at the end of a line that has any:
    /// Normal's caret stands on a glyph.
    fn on_glyph(&self, at: usize) -> usize {
        let before = at.checked_sub(1).and_then(|i| self.msg.as_bytes().get(i));
        if self.at_eol(at) && before.is_some_and(|b| *b != b'\n') {
            self.prev_boundary(at)
        } else {
            at
        }
    }

    fn line_start(&self, at: usize) -> usize {
        self.msg
            .as_bytes()
            .get(..at)
            .and_then(|b| b.iter().rposition(|&c| c == b'\n'))
            .map_or(0, |i| i + 1)
    }

    /// Where the line around `at` ends, without and with its line end.
    fn line_end(&self, at: usize) -> (usize, usize) {
        let buf = self.msg.as_bytes();
        let Some(i) = buf
            .get(at..)
            .and_then(|b| b.iter().position(|&c| c == b'\n'))
        else {
            return (buf.len(), buf.len());
        };
        let lf = at + i;
        let crlf = lf
            .checked_sub(1)
            .is_some_and(|p| buf.get(p) == Some(&b'\r'));
        (lf - usize::from(crlf), lf + 1)
    }

    /// The first byte of the line around `at` that is no blank, or its end.
    fn first_non_blank(&self, at: usize) -> usize {
        let start = self.line_start(at);
        let end = self.line_end(start).0;
        self.msg
            .span_bytes(Span::new(start, end.max(start)))
            .iter()
            .position(|b| !blank(*b))
            .map_or(end, |i| start + i)
    }

    /// The start of the `n`th line (from 1), or of the last one.
    fn nth_line(&self, n: usize) -> usize {
        let mut at = 0;
        for _ in 1..n {
            let (content, full) = self.line_end(at);
            if full == content {
                break;
            }
            at = full;
        }
        at
    }

    /// The lines `from` to `to` touch, their line ends with them.
    fn lines_span(&self, from: usize, to: usize) -> Span {
        let start = self.line_start(from.min(to));
        Span::new(start, self.line_end(from.max(to)).1)
    }

    // ---- the selection as Visual sees it ----------------------------------------

    /// Line-wise Visual's two ends, while the selection still is its lines.
    fn vim_lines(&self) -> Option<(usize, usize)> {
        let (from, head) = self.vim_now()?.lines?;
        let len = self.msg.len();
        (from <= len && head <= len && self.selection() == Some(self.lines_span(from, head)))
            .then_some((from, head))
    }

    /// The glyph the caret stands on: Visual's moving end.
    fn vim_head(&self) -> usize {
        if let Some((_, head)) = self.vim_lines() {
            return head;
        }
        match self.anchor {
            Some(a) if a < self.cursor => self.prev_boundary(self.cursor),
            _ => self.cursor,
        }
    }

    /// The glyph Visual started on.
    fn vim_origin(&self) -> usize {
        if let Some((from, _)) = self.vim_lines() {
            return from;
        }
        match self.anchor {
            Some(a) if a > self.cursor => self.prev_boundary(a),
            Some(a) => a,
            None => self.cursor,
        }
    }

    /// Selects the glyphs from `origin` to `head`, both of them included.
    fn select_glyphs(&mut self, origin: usize, head: usize) {
        self.vim.lines = None;
        self.history.close_group();
        self.expand_stack.clear();
        let (anchor, cursor) = if head < origin {
            (self.next_boundary(origin), head)
        } else {
            (origin, self.next_boundary(head))
        };
        self.anchor = Some(anchor);
        self.show(head);
        self.cursor = cursor;
    }

    fn select_lines(&mut self, origin: usize, head: usize) {
        self.history.close_group();
        self.expand_stack.clear();
        let span = self.lines_span(origin, head);
        self.vim.lines = Some((origin, head));
        self.show(head);
        (self.anchor, self.cursor) = if head < origin {
            (Some(span.end), span.start)
        } else {
            (Some(span.start), span.end)
        };
    }

    /// Scrolls `at` into view.
    fn show(&mut self, at: usize) {
        self.cursor = at;
        self.ensure_visible();
    }

    /// Puts the caret (or Visual's moving end) on `to`.
    fn vim_place(&mut self, to: usize) {
        let to = self.on_glyph(to);
        if self.vim_lines().is_some() {
            self.select_lines(self.vim_origin(), to);
        } else if self.selection().is_some() {
            self.select_glyphs(self.vim_origin(), to);
        } else {
            self.move_to(to, false);
        }
    }

    // ---- motions ------------------------------------------------------------------

    /// Where `m` takes the caret from `from`. Sets the goal column; the
    /// selection is as it was.
    fn vim_goto(&mut self, from: usize, m: Motion, count: Option<usize>) -> Option<usize> {
        let n = count.unwrap_or(1);
        if let Motion::Up | Motion::Down | Motion::Page { .. } = m {
            return Some(self.vim_rows(from, m, n));
        }
        self.goal_x = (m == Motion::LineEnd).then_some(FAR);
        let far = |step: &dyn Fn(usize) -> usize| {
            let mut at = from;
            for _ in 0..n {
                let next = step(at);
                if next == at {
                    break;
                }
                at = next;
            }
            at
        };
        Some(match m {
            // Drawn as rows above.
            Motion::Up | Motion::Down | Motion::Page { .. } => from,
            Motion::Left => far(&|at| {
                let start = self.line_start(at);
                if at == start && !self.in_hex(at) {
                    at
                } else {
                    self.prev_boundary(at)
                }
            }),
            Motion::Right => far(&|at| {
                if self.at_eol(at) {
                    at
                } else {
                    self.next_boundary(at)
                }
            }),
            Motion::LineStart => self.line_start(from),
            Motion::FirstNonBlank => self.first_non_blank(from),
            Motion::LineEnd => {
                let mut end = self.line_end(from);
                for _ in 1..n {
                    if end.1 == end.0 {
                        break;
                    }
                    end = self.line_end(end.1);
                }
                end.0
            }
            Motion::NextLine => self.first_non_blank(far(&|at| {
                let (content, full) = self.line_end(at);
                if full == content {
                    at
                } else {
                    full
                }
            })),
            Motion::WordForward { big } => far(&|at| self.vim_word(at, big)),
            Motion::WordBack { big } => far(&|at| self.vim_word_back(at, big)),
            Motion::WordEnd { big } => far(&|at| self.vim_word_end(at, big)),
            Motion::Top => self.first_non_blank(self.nth_line(n)),
            Motion::Bottom => self.first_non_blank(match count {
                Some(n) => self.nth_line(n),
                None => self.msg.len(),
            }),
            Motion::BlockBack => far(&|at| self.block_back(at)),
            Motion::BlockForward => far(&|at| self.block_forward(at)),
            Motion::Seek(s) => return self.vim_seek(from, s, n, false),
            Motion::SeekAgain { reverse } => {
                return self.vim_seek(from, self.again(reverse)?, n, true)
            }
        })
    }

    /// The last seek, or the same one the other way.
    fn again(&self, reverse: bool) -> Option<Seek> {
        self.vim.seek.map(|s| Seek {
            back: s.back != reverse,
            ..s
        })
    }

    /// Rows up or down as the arrows go: a wrapped line has several, and a
    /// minified body is one long line.
    fn vim_rows(&mut self, from: usize, m: Motion, n: usize) -> usize {
        let was = (self.cursor, self.anchor);
        (self.cursor, self.anchor) = (from, None);
        let row = self.layout().row_of(from).at;
        match m {
            Motion::Page { down, half: true } => {
                let rows = signed((self.page_rows() / 2).max(1).saturating_mul(n));
                let rows = if down { rows } else { -rows };
                self.scroll_rows(rows);
                self.vertical(rows, false);
            }
            Motion::Page { down, .. } => {
                for _ in 0..n {
                    let at = self.cursor;
                    self.page(if down { 1 } else { -1 }, false);
                    if self.cursor == at {
                        break;
                    }
                }
            }
            _ => {
                let rows = signed(n);
                self.vertical(if m == Motion::Down { rows } else { -rows }, false);
            }
        }
        // No row that way: the arrows go to the message's end, vim stays.
        let to = if self.layout().row_of(self.cursor).at == row {
            from
        } else {
            self.cursor
        };
        (self.cursor, self.anchor) = was;
        to
    }

    /// The nth `s.ch` on the line; `again` steps over the one a `t` stands
    /// before.
    fn vim_seek(&self, from: usize, s: Seek, n: usize, again: bool) -> Option<usize> {
        let mut enc = [0u8; 4];
        let want: &[u8] = s.ch.encode_utf8(&mut enc).as_bytes();
        let buf = self.msg.as_bytes();
        let here = |at: usize| buf.get(at..).is_some_and(|b| b.starts_with(want));
        let (start, end) = (self.line_start(from), self.line_end(from).0);
        let step = |at: usize| {
            if s.back {
                (at > start).then(|| self.prev_boundary(at))
            } else {
                Some(self.next_boundary(at)).filter(|next| *next > at && *next < end)
            }
        };
        let mut at = from;
        if again && s.till {
            at = step(at).filter(|next| here(*next)).unwrap_or(at);
        }
        let mut left = n;
        while left > 0 {
            at = step(at)?;
            left -= usize::from(here(at));
        }
        Some(match (s.till, s.back) {
            (false, _) => at,
            (true, false) => self.prev_boundary(at),
            (true, true) => self.next_boundary(at),
        })
    }

    fn class_at(&self, at: usize, big: bool) -> Option<u8> {
        self.msg.as_bytes().get(at).map(|b| class(*b, big))
    }

    /// True on a line with nothing on it.
    fn empty_line(&self, at: usize) -> bool {
        self.line_start(at) == at && self.at_eol(at)
    }

    /// The first byte after the run of one class at `at`.
    fn run_end(&self, at: usize, big: bool) -> usize {
        let c = self.class_at(at, big);
        let mut i = at;
        while c.is_some() && self.class_at(i, big) == c {
            i += 1;
        }
        i
    }

    /// `w`: the next word's start; an empty line is a word.
    fn vim_word(&self, from: usize, big: bool) -> usize {
        let mut i = from;
        if self.class_at(i, big) != Some(0) {
            i = self.run_end(i, big);
        }
        while self.class_at(i, big) == Some(0) {
            let lf = self.msg.as_bytes().get(i) == Some(&b'\n');
            i += 1;
            if lf && self.at_eol(i) {
                break;
            }
        }
        self.snap(i)
    }

    /// `b`: this word's start, or the one before.
    fn vim_word_back(&self, from: usize, big: bool) -> usize {
        let mut i = from;
        loop {
            let Some(p) = i.checked_sub(1) else {
                return 0;
            };
            i = p;
            match self.class_at(i, big) {
                Some(0) => {
                    let after_lf = i > 0 && self.msg.as_bytes().get(i - 1) == Some(&b'\n');
                    if after_lf && self.at_eol(i) {
                        return i;
                    }
                }
                c => {
                    while i > 0 && self.class_at(i - 1, big) == c {
                        i -= 1;
                    }
                    return self.snap(i);
                }
            }
        }
    }

    /// `e`: the end of this word, or of the next from its end.
    fn vim_word_end(&self, from: usize, big: bool) -> usize {
        let mut i = self.next_boundary(from);
        while self.class_at(i, big) == Some(0) {
            i += 1;
        }
        if i >= self.msg.len() {
            return self.prev_boundary(self.msg.len()).max(from);
        }
        self.prev_boundary(self.run_end(i, big))
    }

    /// `}`: the empty line after this block, or the end.
    fn block_forward(&self, from: usize) -> usize {
        let mut at = self.line_start(from);
        let mut text = !self.empty_line(at);
        loop {
            let (content, full) = self.line_end(at);
            if full == content {
                return self.msg.len();
            }
            at = full;
            if self.empty_line(at) {
                if text {
                    return at;
                }
            } else {
                text = true;
            }
        }
    }

    /// `{`: the empty line before this block, or the start.
    fn block_back(&self, from: usize) -> usize {
        let mut at = self.line_start(from);
        let mut text = !self.empty_line(at);
        while let Some(p) = at.checked_sub(1) {
            at = self.line_start(p);
            if self.empty_line(at) {
                if text {
                    return at;
                }
            } else {
                text = true;
            }
        }
        0
    }

    // ---- what an operator takes -----------------------------------------------------

    /// The bytes `on` stands for, and whether they are whole lines.
    fn vim_span(&mut self, op: Op, on: On, count: Option<usize>) -> Option<(Span, bool)> {
        let from = self.cursor;
        let n = count.unwrap_or(1);
        let m = match on {
            On::Selection { lines } => {
                let sel = self.selection()?;
                let whole = lines || self.vim_lines().is_some();
                return Some(if whole {
                    let last = self.prev_boundary(sel.end).max(sel.start);
                    (self.lines_span(sel.start, last), true)
                } else {
                    (sel, false)
                });
            }
            On::Object(o) => return self.vim_object(from, o).map(|s| (s, false)),
            On::Lines => {
                let last = self.lines_down(from, n - 1);
                return Some((self.lines_span(from, last), true));
            }
            On::Motion(m) => m,
        };
        let there = |to: usize| Span::new(from.min(to), from.max(to));
        Some(match m {
            // Whole lines, and lines as the bytes have them: no operator
            // stops in the middle of a wrapped one.
            Motion::Down | Motion::NextLine => {
                let last = self.lines_down(from, n);
                if last == from {
                    return None;
                }
                (self.lines_span(from, last), true)
            }
            Motion::Up => {
                let mut to = self.line_start(from);
                if to == 0 {
                    return None;
                }
                for _ in 0..n {
                    to = self.line_start(to.saturating_sub(1));
                }
                (self.lines_span(from, to), true)
            }
            Motion::Top | Motion::Bottom => {
                let to = self.vim_goto(from, m, count)?;
                (self.lines_span(from, to), true)
            }
            Motion::Page { .. } => return None,
            // `cw` on a word leaves the blanks after it, as `ce` does.
            Motion::WordForward { big }
                if op == Op::Change && self.class_at(from, big) != Some(0) =>
            {
                let mut end = self.run_end(from, big);
                for _ in 1..n {
                    let last = self.prev_boundary(end);
                    end = self.next_boundary(self.vim_word_end(last, big));
                }
                (Span::new(from, end.max(from)), false)
            }
            Motion::WordForward { big } => {
                let mut at = from;
                for _ in 1..n {
                    at = self.vim_word(at, big);
                }
                // The last word of a line does not take the line end.
                let to = self.vim_word(at, big).min(self.line_end(at).0).max(from);
                (Span::new(from, to), false)
            }
            Motion::WordEnd { .. } => {
                let to = self.vim_goto(from, m, count)?;
                (Span::new(from, self.next_boundary(to)), false)
            }
            Motion::Seek(_) | Motion::SeekAgain { .. } => {
                let back = match m {
                    Motion::Seek(s) => {
                        self.vim.seek = Some(s);
                        s.back
                    }
                    Motion::SeekAgain { reverse } => self.again(reverse)?.back,
                    _ => false,
                };
                let to = self.vim_goto(from, m, count)?;
                if back {
                    (there(to), false)
                } else {
                    (Span::new(from, self.next_boundary(to)), false)
                }
            }
            Motion::BlockForward => {
                let to = self.vim_goto(from, m, count)?;
                if from <= self.first_non_blank(from) {
                    // From a line's start: the lines of the block.
                    (Span::new(self.line_start(from), to), true)
                } else {
                    // The line end before the empty line stays.
                    let end = self.prev_boundary(to);
                    let end = if self.at_eol(end) { end } else { to };
                    (Span::new(from, end.max(from)), false)
                }
            }
            Motion::Left
            | Motion::Right
            | Motion::LineStart
            | Motion::FirstNonBlank
            | Motion::LineEnd
            | Motion::WordBack { .. }
            | Motion::BlockBack => (there(self.vim_goto(from, m, count)?), false),
        })
    }

    /// The start of the line `n` below `at`, or of the last one; `at` when
    /// there is none below.
    fn lines_down(&self, at: usize, n: usize) -> usize {
        let mut to = at;
        for _ in 0..n {
            let (content, full) = self.line_end(to);
            if full == content {
                break;
            }
            to = full;
        }
        to
    }

    fn vim_object(&self, from: usize, o: Object) -> Option<Span> {
        match o.what {
            Thing::Word { big } => {
                if self.at_eol(from) {
                    return None;
                }
                let run = self.run_around(from, big);
                Some(if o.around { self.with_blanks(run) } else { run })
            }
            Thing::Quoted(q) => {
                let (a, b) = self.quoted(from, q)?;
                Some(if o.around {
                    self.with_blanks(Span::new(a, b + 1))
                } else {
                    Span::new(a + 1, b)
                })
            }
            Thing::Between(open, close) => {
                let (a, b) = self.between(from, open, close)?;
                Some(if o.around {
                    Span::new(a, b + 1)
                } else {
                    Span::new(a + 1, b)
                })
            }
        }
    }

    /// The run of one class around `at`, on its line.
    fn run_around(&self, at: usize, big: bool) -> Span {
        let (first, last) = (self.line_start(at), self.line_end(at).0);
        let c = self.class_at(at, big);
        let mut start = at;
        while start > first && self.class_at(start - 1, big) == c {
            start -= 1;
        }
        Span::new(start, self.run_end(at, big).min(last))
    }

    /// `s` with the blanks after it, or those before it when there are none.
    fn with_blanks(&self, s: Span) -> Span {
        let buf = self.msg.as_bytes();
        let is = |i: usize| buf.get(i).is_some_and(|b| blank(*b));
        // On the blanks themselves: the word after them.
        if is(s.start) {
            let end = self.run_end(s.end, false).min(self.line_end(s.start).0);
            return Span::new(s.start, end.max(s.end));
        }
        let mut end = s.end;
        while is(end) {
            end += 1;
        }
        let mut start = s.start;
        if end == s.end {
            while start > 0 && is(start - 1) {
                start -= 1;
            }
        }
        Span::new(start, end)
    }

    /// The two `q` around `at` on its line, or the next pair after it. A
    /// backslash escapes.
    fn quoted(&self, at: usize, q: u8) -> Option<(usize, usize)> {
        let (start, end) = (self.line_start(at), self.line_end(at).0);
        let mut open = None;
        let mut i = start;
        while i < end {
            match self.msg.as_bytes().get(i)? {
                b'\\' => i += 1,
                b if *b == q => match open.take() {
                    None => open = Some(i),
                    Some(a) if at <= i => return Some((a, i)),
                    Some(_) => {}
                },
                _ => {}
            }
            i += 1;
        }
        None
    }

    /// The innermost pair of brackets around `at`.
    fn between(&self, at: usize, open: u8, close: u8) -> Option<(usize, usize)> {
        let buf = self.msg.as_bytes();
        let mut depth = 0usize;
        let mut a = None;
        // The closing bracket itself is inside its pair.
        for i in (0..=at.min(buf.len().checked_sub(1)?)).rev() {
            match buf.get(i) {
                Some(b) if *b == close && i != at => depth += 1,
                Some(b) if *b == open => {
                    if depth == 0 {
                        a = Some(i);
                        break;
                    }
                    depth -= 1;
                }
                _ => {}
            }
        }
        let a = a?;
        depth = 0;
        for (i, b) in buf.iter().enumerate().skip(a + 1) {
            if *b == open {
                depth += 1;
            } else if *b == close {
                if depth == 0 {
                    return Some((a, i));
                }
                depth -= 1;
            }
        }
        None
    }
}

/// `cmd` run again: a count typed now replaces the one it had.
fn with_count(cmd: Cmd, n: Option<usize>) -> Cmd {
    let Some(times) = n else {
        return cmd;
    };
    match cmd {
        Cmd::Op(op, on, _) => Cmd::Op(op, on, n),
        Cmd::Replace(c, _) => Cmd::Replace(c, times),
        Cmd::Join(_) => Cmd::Join(times),
        Cmd::Put { before, .. } => Cmd::Put {
            before,
            count: times,
        },
        other => other,
    }
}

fn signed(n: usize) -> isize {
    isize::try_from(n).unwrap_or(isize::MAX)
}
