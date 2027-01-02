//! Undo/redo as byte-level edit records, with typing grouped.
//!
//! A record says "at `at`, `removed` was replaced by `inserted`", which is
//! exactly what [`HttpMessage::replace_span`](hexe_core::http::HttpMessage::replace_span)
//! needs in either direction. Consecutive typing (up to a word boundary),
//! consecutive backspaces and consecutive forward deletes merge into one
//! record while the group is open; any cursor move or other action closes
//! it. A vim insert session ([`History::begin_session`]) keeps one group from
//! the operator that opened it to `Esc`, across words. History is bounded by
//! record count and bytes held.

use std::collections::VecDeque;

use hexe_core::http::Span;

/// Most records kept.
const MAX_RECORDS: usize = 1000;
/// Most bytes (removed + inserted) held across all records.
const MAX_BYTES: usize = 32 * 1024 * 1024;

/// Cursor and selection anchor, restored by undo/redo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Caret {
    /// Cursor offset.
    pub cursor: usize,
    /// Selection anchor.
    pub anchor: Option<usize>,
}

/// How an edit was made (decides grouping).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EditKind {
    /// A typed character.
    Typing,
    /// Backspace.
    DeleteBack,
    /// Delete.
    DeleteForward,
    /// Anything else (paste, newline, programmatic): never merged.
    Other,
}

impl EditKind {
    /// A key held down or a fast run of keystrokes — one glyph typed or one
    /// deletion each. Such a run defers its re-highlight so a long input
    /// run stays amortized linear (QA-940); one-shot edits do not.
    pub(super) fn is_live(self) -> bool {
        matches!(
            self,
            EditKind::Typing | EditKind::DeleteBack | EditKind::DeleteForward
        )
    }
}

/// One reversible edit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Record {
    /// Offset of the edit.
    pub at: usize,
    /// Bytes that were there before.
    pub removed: Vec<u8>,
    /// Bytes that replaced them.
    pub inserted: Vec<u8>,
    /// Caret before the edit.
    pub before: Caret,
    /// Caret after the edit.
    pub after: Caret,
    /// Grouping class.
    pub kind: EditKind,
    /// Undone and redone together with the record before it.
    pub joined: bool,
    /// What the user had written before the edit and after it
    /// ([`HttpMessage::typed_spans`](hexe_core::http::HttpMessage::typed_spans)):
    /// undoing a cut never makes recorded text the user's.
    pub typed: (Vec<Span>, Vec<Span>),
}

impl Record {
    fn size(&self) -> usize {
        self.removed.len() + self.inserted.len()
    }

    /// Tries to fold `next` into `self`; true on success. Typing stops at a
    /// new word unless it runs `across` words.
    fn merge(&mut self, next: &Record, across: bool) -> bool {
        match (self.kind, next.kind) {
            (EditKind::Typing, EditKind::Typing) => {
                let contiguous =
                    next.removed.is_empty() && next.at == self.at + self.inserted.len();
                let ws = |b: &u8| b.is_ascii_whitespace();
                let word_break =
                    next.inserted.iter().all(ws) && self.inserted.last().is_some_and(|b| !ws(b));
                if !contiguous || (word_break && !across) {
                    return false;
                }
                self.inserted.extend_from_slice(&next.inserted);
            }
            (EditKind::DeleteBack, EditKind::DeleteBack) => {
                if !(next.inserted.is_empty()
                    && self.inserted.is_empty()
                    && next.at + next.removed.len() == self.at)
                {
                    return false;
                }
                let mut removed = next.removed.clone();
                removed.extend_from_slice(&self.removed);
                self.removed = removed;
                self.at = next.at;
            }
            (EditKind::DeleteForward, EditKind::DeleteForward) => {
                if !(next.inserted.is_empty() && self.inserted.is_empty() && next.at == self.at) {
                    return false;
                }
                self.removed.extend_from_slice(&next.removed);
            }
            _ => return false,
        }
        self.after = next.after;
        self.typed.1.clone_from(&next.typed.1);
        true
    }
}

/// Undo and redo stacks.
#[derive(Debug, Default)]
pub(super) struct History {
    undo: VecDeque<Record>,
    redo: Vec<Record>,
    bytes: usize,
    open: bool,
    /// Inside a session: `Some(true)` once it has recorded an edit.
    session: Option<bool>,
}

impl History {
    /// Records a new edit, merging it into the open group if possible.
    /// Clears the redo stack.
    pub fn record(&mut self, mut r: Record) {
        self.redo.clear();
        if let Some(used) = self.session.as_mut() {
            r.joined |= *used;
            *used = true;
        }
        let across = self.session.is_some();
        let merged = self.open
            && match self.undo.back_mut() {
                Some(last) => {
                    let before = last.size();
                    let ok = last.merge(&r, across);
                    if ok {
                        self.bytes = self.bytes - before + last.size();
                    }
                    ok
                }
                None => false,
            };
        self.open = r.kind != EditKind::Other;
        if !merged {
            self.bytes += r.size();
            self.undo.push_back(r);
        }
        self.trim();
    }

    /// Ends the current typing group.
    pub fn close_group(&mut self) {
        self.open = false;
    }

    /// Every edit from here to [`end_session`](Self::end_session) is one
    /// undo step.
    pub fn begin_session(&mut self) {
        self.open = false;
        self.session = Some(false);
    }

    /// Ends the session, if one runs.
    pub fn end_session(&mut self) {
        self.open = false;
        self.session = None;
    }

    /// True while a session runs.
    pub fn in_session(&self) -> bool {
        self.session.is_some()
    }

    /// True if the newest redo record belongs to the step just redone.
    pub fn redo_joined(&self) -> bool {
        self.redo.last().is_some_and(|r| r.joined)
    }

    /// Takes the newest undo record. A session goes on as a new step.
    pub fn pop_undo(&mut self) -> Option<Record> {
        self.open = false;
        self.session = self.session.map(|_| false);
        let r = self.undo.pop_back()?;
        self.bytes -= r.size();
        Some(r)
    }

    /// Stores an undone record for redo.
    pub fn push_redo(&mut self, r: Record) {
        self.redo.push(r);
    }

    /// Takes the newest redo record.
    pub fn pop_redo(&mut self) -> Option<Record> {
        self.open = false;
        self.session = self.session.map(|_| false);
        self.redo.pop()
    }

    /// Puts a redone record back on the undo stack (keeps redo).
    pub fn push_undo(&mut self, r: Record) {
        self.bytes += r.size();
        self.undo.push_back(r);
        self.trim();
    }

    /// Number of undo records (tests).
    #[cfg(test)]
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    /// Bytes held by the undo stack (tests).
    #[cfg(test)]
    pub fn held_bytes(&self) -> usize {
        self.bytes
    }

    fn trim(&mut self) {
        while self.undo.len() > MAX_RECORDS || (self.bytes > MAX_BYTES && self.undo.len() > 1) {
            match self.undo.pop_front() {
                Some(r) => self.bytes -= r.size(),
                None => break,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caret(c: usize) -> Caret {
        Caret {
            cursor: c,
            anchor: None,
        }
    }

    fn typed(at: usize, s: &str) -> Record {
        Record {
            at,
            removed: vec![],
            inserted: s.as_bytes().to_vec(),
            before: caret(at),
            after: caret(at + s.len()),
            kind: EditKind::Typing,
            joined: false,
            typed: Default::default(),
        }
    }

    #[test]
    fn typing_groups_by_word() {
        let mut h = History::default();
        for (i, c) in "ab cd".chars().enumerate() {
            h.record(typed(i, &c.to_string()));
        }
        // "ab" | " cd": the space starts a new group.
        assert_eq!(h.undo_len(), 2);
        let r = h.pop_undo().unwrap();
        assert_eq!((r.at, r.inserted.as_slice()), (2, &b" cd"[..]));
        // A non-contiguous insert never merges.
        let mut h = History::default();
        h.record(typed(0, "a"));
        h.record(typed(5, "b"));
        assert_eq!(h.undo_len(), 2);
        // A closed group never merges.
        let mut h = History::default();
        h.record(typed(0, "a"));
        h.close_group();
        h.record(typed(1, "b"));
        assert_eq!(h.undo_len(), 2);
    }

    /// A session's edits are one step: typing merges across words, and
    /// what cannot merge is joined to the record before it.
    #[test]
    fn a_session_is_one_step() {
        let mut h = History::default();
        h.record(typed(0, "x"));
        h.begin_session();
        h.record(Record {
            kind: EditKind::Other,
            ..typed(1, "\n")
        });
        for (i, c) in "ab cd".chars().enumerate() {
            h.record(typed(2 + i, &c.to_string()));
        }
        h.end_session();
        h.record(typed(7, "y"));
        assert_eq!(h.undo_len(), 4);
        assert!(!h.pop_undo().unwrap().joined, "typed after the session");
        let r = h.pop_undo().unwrap();
        assert_eq!((r.inserted.as_slice(), r.joined), (&b"ab cd"[..], true));
        assert!(!h.pop_undo().unwrap().joined, "the session's first edit");
        assert!(!h.pop_undo().unwrap().joined);
    }

    #[test]
    fn backspaces_group() {
        let mut h = History::default();
        for at in [4, 3, 2] {
            h.record(Record {
                at,
                removed: vec![b'a' + at as u8],
                inserted: vec![],
                before: caret(at + 1),
                after: caret(at),
                kind: EditKind::DeleteBack,
                joined: false,
                typed: Default::default(),
            });
        }
        assert_eq!(h.undo_len(), 1);
        let r = h.pop_undo().unwrap();
        assert_eq!((r.at, r.removed.as_slice()), (2, &b"cde"[..]));
        assert_eq!((r.before.cursor, r.after.cursor), (5, 2));
    }

    #[test]
    fn bounded() {
        let mut h = History::default();
        for i in 0..(MAX_RECORDS + 10) {
            h.record(Record {
                kind: EditKind::Other,
                ..typed(i, "x")
            });
        }
        assert_eq!(h.undo_len(), MAX_RECORDS);
    }
}
