//! The note on a finding (`docs/ux/findings.md` §6): the user's own text,
//! saved without a thought, and never lost silently.
//!
//! It is saved after a short pause in typing, when the keys leave it, when
//! another finding is opened and on quit, through the same versioned
//! update as every other field. A save that failed keeps the text in the
//! editor and says so in the note's rule until it is saved. When the note
//! changed elsewhere meanwhile, a note that only *this* side wrote is saved
//! again on the new version; two different texts wait for the user's
//! choice (keep mine, take theirs). Text that could not be saved when its
//! finding was left is kept for the session and comes back with it; on
//! quit the engine takes all of it ([`Findings::left_edits`]).
//!
//! The note is private: the tree says how long it is and whether it is
//! saved, never what it says.

use std::time::{Duration, Instant};

use hexe_core::findings::{FindingDraft, FindingId};

use super::{text_editor, Findings, FindingsCalls, Shown};
use crate::action::Action;
use crate::editor::{Editor, EditorOptions, EditorOutcome};
use crate::engine::findings_keep::LeftEdit;
use crate::toast::ToastLevel;
use crate::tools::proxy::columns;
use crate::tools::{AppRequest, ToolCx};

/// Quiet time after the last key before the note is saved.
pub(super) const SAVE_AFTER: Duration = Duration::from_millis(800);

/// Why the note is not saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Trouble {
    /// The save failed (why, cleaned).
    Failed(String),
    /// It was changed elsewhere to this text.
    Changed(String),
}

/// The open finding's note while it is open.
#[derive(Debug)]
pub(super) struct Note {
    /// The finding it belongs to.
    pub of: FindingId,
    /// What the user sees.
    pub editor: Editor,
    /// The stored text the editor's started from.
    base: String,
    /// The editor holds text no update carries yet.
    pub dirty: bool,
    /// When it is saved.
    pub due: Option<Instant>,
    /// Why it could not be saved.
    pub trouble: Option<Trouble>,
}

/// Text that was not saved when its finding was left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Kept {
    /// The finding's number.
    seq: u32,
    mine: String,
    base: String,
}

/// The note's editor: what is selected in it stays with the user.
fn note_editor(text: &str) -> Editor {
    let ed = text_editor(text.as_bytes().to_vec(), false);
    let opts = EditorOptions {
        private: true,
        ..ed.options()
    };
    ed.with_options(opts)
}

impl Note {
    fn new(of: FindingId, text: &str, base: &str) -> Self {
        Self {
            of,
            editor: note_editor(text),
            base: base.to_owned(),
            dirty: false,
            due: None,
            trouble: None,
        }
    }

    /// The text in the editor (typed text is UTF-8; bytes an external
    /// editor broke are replaced, not refused).
    pub fn text(&self) -> String {
        String::from_utf8_lossy(self.editor.message().as_bytes()).into_owned()
    }

    fn put(&mut self, text: &str) {
        self.editor = note_editor(text);
        self.base = text.to_owned();
        self.dirty = false;
        self.due = None;
        self.trouble = None;
    }
}

impl Findings {
    /// Shows the open finding's note, or the text kept from the last time.
    pub(super) fn open_note(&mut self, now: Instant) {
        let Some(o) = &self.open else {
            self.page.note = None;
            return;
        };
        let id = o.finding.id;
        self.page.note = Some(match self.page.kept.remove(&id) {
            Some(k) => Note {
                dirty: true,
                ..Note::new(id, &k.mine, &k.base)
            },
            // The draft may be ahead of the store (a save in flight): the
            // base is what is stored, or a save that fails would read as
            // nothing typed here.
            None => Note::new(id, &o.draft.note, &o.finding.draft.note),
        });
        self.note_stored(false, now);
    }

    /// `action` for the note's editor; false when it is not the editor's.
    pub(super) fn note_action(&mut self, action: &Action, cx: &mut ToolCx) -> bool {
        let Some(n) = self.page.note.as_mut() else {
            return false;
        };
        match n.editor.handle(action) {
            EditorOutcome::Ignored => false,
            EditorOutcome::Handled => true,
            EditorOutcome::Edited => {
                n.dirty = true;
                n.due = Some(cx.now() + SAVE_AFTER);
                true
            }
            EditorOutcome::Rejected(r) => {
                cx.toast(r.message(), ToastLevel::Info);
                true
            }
        }
    }

    /// Saves the note if it has text the store does not. Two texts that
    /// differ wait for the user ([`Trouble::Changed`]).
    pub(super) fn save_note(&mut self, api: Option<&dyn FindingsCalls>) {
        let Some(n) = self.page.note.as_mut() else {
            return;
        };
        n.due = None;
        if !n.dirty || matches!(n.trouble, Some(Trouble::Changed(_))) {
            return;
        }
        let Some(o) = self.open.as_mut().filter(|o| o.finding.id == n.of) else {
            return;
        };
        if api.is_none() {
            n.trouble = Some(Trouble::Failed("the engine is not ready".to_owned()));
            return;
        }
        let mut next = o.draft.clone();
        next.note = n.text();
        match next.normalise() {
            Ok(next) => {
                n.dirty = false;
                // The draft may hold the text already while nothing carries
                // it (its save failed): it is sent again, never taken for
                // saved.
                let unsent = o.saving.is_none() && next.note != o.finding.draft.note;
                if next != o.draft || unsent {
                    o.draft = next;
                    o.dirty = true;
                } else if o.saving.is_none() && !o.dirty {
                    n.trouble = None;
                }
                self.commit(api);
            }
            Err(e) => n.trouble = Some(Trouble::Failed(columns::clean(&e.to_string()))),
        }
    }

    /// The store's copy of the open finding arrived (`ours`: the reply to
    /// this side's own update): settles the note against it.
    pub(super) fn note_stored(&mut self, ours: bool, now: Instant) {
        let (Some(n), Some(o)) = (self.page.note.as_mut(), self.open.as_ref()) else {
            return;
        };
        if n.of != o.finding.id {
            return;
        }
        let stored = &o.finding.draft.note;
        let mine = n.text();
        if ours {
            n.base.clone_from(stored);
        }
        if mine == *stored {
            n.base.clone_from(stored);
            n.dirty = false;
            n.due = None;
            n.trouble = None;
        } else if o.saving.is_some() || o.dirty {
            // An update that carries it is on its way.
        } else if mine == n.base {
            // Nothing typed here: the text written elsewhere.
            n.put(&stored.clone());
        } else if *stored == n.base {
            // Only this side wrote: save it on the version just read.
            n.dirty = true;
            n.trouble = None;
            n.due = n.due.or(Some(now));
        } else {
            n.dirty = true;
            n.due = None;
            n.trouble = Some(Trouble::Changed(stored.clone()));
        }
    }

    /// The update in flight failed: the note stays in the editor, unsaved.
    /// A version conflict (`error` `None`) is settled by the reload.
    pub(super) fn note_failed(&mut self, error: Option<&str>) {
        let (Some(n), Some(o)) = (self.page.note.as_mut(), self.open.as_ref()) else {
            return;
        };
        if n.of != o.finding.id || n.text() == o.finding.draft.note {
            return;
        }
        n.dirty = true;
        if let Some(e) = error {
            n.due = None;
            n.trouble = Some(Trouble::Failed(columns::clean(e)));
        }
    }

    /// The finding could not be read again after a conflict: nothing will
    /// settle the note by itself, so its rule says that it is not saved.
    pub(super) fn note_unread(&mut self, id: FindingId, error: &str) {
        let waits = self
            .page
            .note
            .as_ref()
            .is_some_and(|n| n.of == id && n.dirty && n.due.is_none() && n.trouble.is_none());
        if waits {
            self.note_failed(Some(error));
        }
    }

    /// The open finding is left: saves its note, or keeps the text for
    /// when it is opened again, and says so.
    pub(super) fn leave_note(&mut self, api: Option<&dyn FindingsCalls>, cx: &mut ToolCx) {
        self.save_note(api);
        self.page.note_keys = false;
        let Some(o) = &self.open else {
            self.page.note = None;
            return;
        };
        let (label, seq) = (o.finding.label(), o.finding.seq);
        if let Some(n) = self.page.note.take().filter(|n| n.dirty) {
            let kept = Kept {
                seq,
                mine: n.text(),
                base: n.base,
            };
            self.page.kept.insert(n.of, kept);
            cx.toast(
                format!("{label}: note not saved · open it again"),
                ToastLevel::Warn,
            );
        }
    }

    /// Finding `id` was deleted, not by a question asked here: what was
    /// written on it and not saved is kept for the file that quitting
    /// writes. Called while it is still open or parked.
    pub(super) fn keep_deleted_note(&mut self, id: FindingId, cx: &mut ToolCx) {
        let here = self.open.as_ref().filter(|o| o.finding.id == id);
        let left = here.or_else(|| self.parked.iter().find(|p| p.finding.id == id));
        if let Some(o) = left {
            let note = self
                .page
                .note
                .as_ref()
                .filter(|n| here.is_some() && n.of == id);
            let (mine, base) = match note {
                Some(n) => (n.text(), n.base.clone()),
                None => (o.draft.note.clone(), o.finding.draft.note.clone()),
            };
            if mine != base {
                let seq = o.finding.seq;
                self.page.kept.insert(id, Kept { seq, mine, base });
            }
        }
        if let Some(k) = self.page.kept.get(&id) {
            cx.toast(
                format!("F-{} deleted · note kept, in a file on quit", k.seq),
                ToastLevel::Warn,
            );
        }
    }

    /// Keeps the note of a finding whose update failed after it was left;
    /// true if there was one to keep.
    pub(super) fn keep_parked_note(&mut self, o: &super::Open) -> bool {
        let (mine, stored) = (&o.draft.note, &o.finding.draft.note);
        if mine == stored {
            return false;
        }
        // Text kept when the finding was left is newer than this save.
        self.page.kept.entry(o.finding.id).or_insert_with(|| Kept {
            seq: o.finding.seq,
            mine: mine.clone(),
            base: stored.clone(),
        });
        true
    }

    /// `findings.note_keep`: the text as typed wins.
    pub(super) fn note_keep(&mut self, api: Option<&dyn FindingsCalls>, cx: &mut ToolCx) {
        let Some(n) = self.page.note.as_mut().filter(|n| n.trouble.is_some()) else {
            cx.toast("The note is saved", ToastLevel::Info);
            return;
        };
        if let Some(Trouble::Changed(theirs)) = n.trouble.take() {
            n.base = theirs;
        }
        n.dirty = true;
        self.save_note(api);
    }

    /// `findings.note_take`: the text saved elsewhere wins.
    pub(super) fn note_take(&mut self, cx: &mut ToolCx) {
        let stored = self.open.as_ref().map(|o| o.finding.draft.note.clone());
        // After a failed save there is no other text to take, only the
        // typed one to lose.
        let n = self
            .page
            .note
            .as_mut()
            .filter(|n| matches!(n.trouble, Some(Trouble::Changed(_))));
        match (n, stored) {
            (Some(n), Some(stored)) => n.put(&stored),
            _ => cx.toast("The note was not changed elsewhere", ToastLevel::Info),
        }
    }

    /// HEXE closes: everything written here that no reply has confirmed.
    /// Nobody is left to choose between two texts, so the engine keeps both
    /// ([`LeftEdit::onto`]).
    pub(super) fn left_edits(&mut self) -> Vec<LeftEdit> {
        let mut left = Vec::new();
        let edit = |o: &super::Open| LeftEdit {
            id: o.finding.id,
            seq: o.finding.seq,
            base: o.finding.draft.clone(),
            sent: o.sent.clone().filter(|_| o.saving.is_some()),
            mine: o.draft.clone(),
        };
        if let Some(o) = &self.open {
            let mut e = edit(o);
            if let Some(n) = self.page.note.as_ref().filter(|n| n.of == e.id) {
                e.base.note.clone_from(&n.base);
                e.mine.note = n.text();
            }
            if let (true, Some(Shown::Text(field)), Some(ed)) =
                (self.viewer.dirty, self.viewer.shown, &self.viewer.editor)
            {
                let text = String::from_utf8_lossy(ed.message().as_bytes());
                field.set(&mut e.mine, text.into_owned());
            }
            left.push(e);
        }
        left.extend(self.parked.iter().map(edit));
        let mut kept: Vec<_> = self.page.kept.drain().collect();
        kept.sort_by_key(|(_, k)| k.seq);
        for (id, k) in kept {
            // Only the note differs, so only the note is written.
            let mut base = FindingDraft::titled("note");
            let mut mine = base.clone();
            base.note = k.base;
            mine.note = k.mine;
            left.push(LeftEdit {
                id,
                seq: k.seq,
                base,
                sent: None,
                mine,
            });
        }
        left.retain(|e| e.mine != e.base || e.sent.is_some());
        left
    }

    /// `findings.copy_markdown`: once the note is stored, so the copy has
    /// it.
    pub(super) fn copy_markdown(&mut self, api: Option<&dyn FindingsCalls>, cx: &mut ToolCx) {
        if self.open.is_none() {
            cx.toast("No finding open · select one", ToastLevel::Info);
            return;
        }
        self.save_text(api, cx);
        if self.viewer.dirty {
            // Refused, and the toast says why.
            return;
        }
        self.save_note(api);
        if self.page.note.as_ref().is_some_and(|n| n.dirty) {
            cx.toast("Not copied · the note is not saved", ToastLevel::Warn);
            return;
        }
        self.page.copy_due = true;
        self.copy_if_saved(api);
    }

    /// Asks for the copy once no update is in flight.
    pub(super) fn copy_if_saved(&mut self, api: Option<&dyn FindingsCalls>) {
        let (Some(api), Some(o)) = (api, self.open.as_ref()) else {
            return;
        };
        if self.page.copy_due && o.saving.is_none() && !o.dirty {
            self.page.copy_due = false;
            let id = o.finding.id;
            self.pending
                .push((api.markdown(id), super::Pending::Markdown));
        }
    }

    /// The copy arrived: onto the clipboard, with what it leaves out.
    pub(super) fn on_markdown(copy: &hexe_core::findings::export::MarkdownCopy, cx: &mut ToolCx) {
        let what = match (copy.left_out, copy.cut) {
            (0, 0) => "finding as Markdown",
            (0, _) => "Markdown, long messages cut",
            _ => "Markdown, some evidence left out",
        };
        cx.request(AppRequest::Copy {
            text: copy.text.clone(),
            what,
        });
    }
}
