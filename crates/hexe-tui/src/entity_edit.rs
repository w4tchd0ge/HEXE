//! The tag and note dialogs (EG5b, spec `docs/ux/entity-graph.md` P5b):
//! the app-level modal that edits one world entity's tags or note.
//!
//! The dialog only holds what is typed and what the engine last said; every
//! change goes to the engine (`EngineHandle::graph().entity_tag_add`, …),
//! which plans it on the world task (the one writer) and saves it through
//! the overlay. Nothing is sent until it passes the same checks the engine
//! runs ([`Tags::with`], [`Note::check_text`]): a refused tag shows its
//! reason on the hint line, in `warn`. `Esc` closes with no change; a tag
//! is saved when it is added (the tags dialog has `[ Done ]`, not Save),
//! the note when `[ Save ]` is pressed (clearing it asks first, Cancel the
//! default). A failed save keeps the dialog and the typed text.
//!
//! Keys (the dialog reads `[text_input]`, so letters type): `Tab` /
//! `Shift+Tab` move between the field, the tag list and the buttons,
//! `↑`/`↓` move in the list, `Enter` adds (field), removes the selected
//! tag (list) or runs the focused button, `Delete` removes the selected
//! tag. In the note `Enter` starts a new line. Every control is also a
//! click target ([`EditClick`]). Rendering is `crate::ui::entity_edit`.
//!
//! **Nothing typed is lost without a word (CQ-12).** Keys typed while a
//! request is out wait in [`EditDialog::queued`] and run in order when the
//! answer lands; if that queue ever fills, or a failed request drops it,
//! the hint line says how many keys were lost. A paste with line
//! breaks into the Add field is one tag per non-empty line
//! ([`PasteRun`]): each line passes the same checks and the same limit as
//! a typed tag, and the lines that were not added are counted with the
//! first one's reason.

use hexe_core::graph::view::{EditState, EntityRef};
use hexe_core::graph::world::components::{Note, TagError, Tags, MAX_NOTE_BYTES, MAX_TAGS};

use crate::action::{Action, Category};
use crate::apprentice::prompt::PromptInput;
use crate::engine::RequestId;
use crate::keymap::chord::Key;
use crate::keymap::Mods;
use crate::tools::recast::input::{InputOutcome, LineInput};

/// The three edit actions (`graph.tag_add`, `graph.tag_remove`,
/// `graph.note_edit`). No default chord: the card's and the Graph view's
/// `Tags` / `Note` rows, the context menu's `Edit` group and the palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GraphEditCmd {
    /// Open the tags dialog on what is selected, the field focused.
    TagAdd,
    /// Open the tags dialog with its list focused; inside it, remove the
    /// selected tag (asks nothing: `graph.tag_add` re-adds it).
    TagRemove,
    /// Open the note dialog on what is selected.
    NoteEdit,
}

impl GraphEditCmd {
    /// Every command, in palette order.
    pub const ALL: [Self; 3] = [Self::TagAdd, Self::TagRemove, Self::NoteEdit];

    /// Keymap id, title and category.
    pub fn meta(self) -> (&'static str, &'static str, Category) {
        match self {
            Self::TagAdd => ("graph.tag_add", "Add a tag…", Category::Navigation),
            Self::TagRemove => ("graph.tag_remove", "Remove a tag…", Category::Navigation),
            Self::NoteEdit => ("graph.note_edit", "Edit the note…", Category::Navigation),
        }
    }

    /// The dialog it opens.
    pub fn kind(self) -> EditKind {
        match self {
            Self::TagAdd | Self::TagRemove => EditKind::Tags,
            Self::NoteEdit => EditKind::Note,
        }
    }
}

/// Which dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EditKind {
    /// Tags: the list, the Add field, `[ Done ]`.
    Tags,
    /// The note: the text, the byte counter, `[ Save ]` `[ Cancel ]`.
    Note,
}

/// A click inside a dialog (its hit regions carry these). Runtime only,
/// not bindable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EditClick {
    /// Select this tag row.
    Tag(u16),
    /// `[ Remove ]` on the selected tag.
    Remove,
    /// Focus the Add field (tags) or the text (note).
    Field,
    /// `[ Done ]` (tags).
    Done,
    /// `[ Save ]` (note).
    Save,
    /// `[ Cancel ]` (note), and the clear question's Cancel.
    Cancel,
    /// The clear question's `[ Remove ]`.
    ConfirmClear,
}

/// What has the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    /// The Add field, or the note's text.
    Field,
    /// The tag list.
    List,
    /// `[ Done ]` / `[ Save ]`.
    Primary,
    /// `[ Cancel ]` (note).
    Cancel,
}

/// What a dialog asked the engine for, waiting on its answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Waiting {
    /// The entity's tags and note.
    Load,
    /// A tag being added.
    Add(String),
    /// A tag being removed.
    Remove(String),
    /// The note being saved.
    Save,
}

/// A change the app sends to the engine for a dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Send {
    /// `entity_tag_add`.
    TagAdd(String),
    /// `entity_tag_remove`.
    TagRemove(String),
    /// `entity_note_set` (empty removes the note).
    NoteSet(String),
}

/// What the app runs next once no request is out ([`EditDialog::next_step`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// A pasted line's turn: its outcome (a send).
    Outcome(Outcome),
    /// A key typed while the dialog waited.
    Action(Action),
}

/// A paste with line breaks into the Add field, worked off one line (one
/// engine request) at a time (CQ-12: the lines were glued into one tag).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PasteRun {
    /// The lines still to add (trimmed, never empty, in order).
    pub lines: std::collections::VecDeque<String>,
    /// The non-empty lines the paste had (the unread ones included).
    pub total: usize,
    /// Lines refused so far.
    pub refused: usize,
    /// The first refused line and why.
    pub first: Option<(String, String)>,
    /// Lines past [`PASTE_LINES_MAX`], never looked at.
    pub unread: usize,
}

/// Most lines of one paste the tags dialog reads (four times the tag
/// limit; the rest are counted as not read).
pub const PASTE_LINES_MAX: usize = MAX_TAGS * 4;

/// Chars kept of one pasted line: more than a tag may have, so a longer
/// line is refused for its length and never cut into a valid tag.
const PASTE_LINE_KEEP: usize = 64;

/// What feeding the dialog an action did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing for the app to do.
    Edited,
    /// Close the dialog.
    Close,
    /// Send this to the engine and wait.
    Send(Send),
}

/// Most bytes the note field takes in: twice the cap, so a pasted note
/// over the limit shows by how much (and Save is off) instead of being cut.
pub const NOTE_FIELD_CAP: usize = MAX_NOTE_BYTES * 2;

/// The counter turns `warn` past this share of the cap (spec: near the
/// limit).
pub const NOTE_NEAR: usize = MAX_NOTE_BYTES / 10 * 9;

/// One open dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditDialog {
    /// Which dialog.
    pub kind: EditKind,
    /// The entity it edits.
    pub entity: EntityRef,
    /// The entity's title (raw; escaped when drawn), once loaded.
    pub title: String,
    /// Its tags as stored (raw), once loaded.
    pub tags: Vec<String>,
    /// The note as stored, once loaded.
    pub saved_note: String,
    /// The selected tag.
    pub sel: usize,
    /// What has the keyboard.
    pub focus: Focus,
    /// The Add field.
    pub add: LineInput,
    /// The note's text.
    pub note: PromptInput,
    /// A refusal or failure to show on the hint line (`warn`).
    pub error: Option<String>,
    /// Saving an empty note asks first (`Remove the note?`).
    pub confirm_clear: bool,
    /// The clear question's focused button: `[ Remove ]` when true.
    pub clear_focus_remove: bool,
    /// The engine request in flight and what it is.
    pub waiting: Option<(RequestId, Waiting)>,
    /// The entity was loaded.
    pub loaded: bool,
    /// Keys typed while a request was out (QA-EG5b-5): they run, in order,
    /// once its answer is in ([`Self::next_step`]), so `alpha⏎bravo⏎`
    /// typed fast adds both. At most [`QUEUE_MAX`] actions and
    /// [`QUEUE_PASTE_BYTES`] of pasted text; what does not fit is counted
    /// in [`Self::dropped`] and said (CQ-12: it was dropped silently at
    /// 256, so a fast burst lost tags and glued others). Dropped, and
    /// said, when the request fails (they were typed after something that
    /// did not work).
    pub queued: std::collections::VecDeque<Action>,
    /// Bytes of pasted text in [`Self::queued`].
    pub queued_paste: usize,
    /// Keys not taken because the queue was full; the hint line says so
    /// until the next key typed after the queue ran.
    pub dropped: usize,
    /// The action being handled came from the queue (set by
    /// [`Self::next_step`], read once by [`Self::handle`]).
    replaying: bool,
    /// A multi-line paste being added line by line.
    pub pasted: Option<PasteRun>,
    /// The way out was pressed while typed input still waited (QA-CQ3-T3):
    /// the dialog closes in its turn, after that input ran, and says so
    /// meanwhile. A second press closes at once.
    pub closing: bool,
}

/// The hint after `Enter` on a tag the entity already carries: its row is
/// selected and the field cleared, so it is drawn plain, not `warn`.
pub const ALREADY_SELECTED: &str = "Tag already set · selected";

/// Most actions kept while a request is out. A burst of hundreds of
/// `tag⏎` is a few thousand keys; this is far above any burst a person or
/// a script types before the first answer is in.
pub const QUEUE_MAX: usize = 16_384;

/// Most pasted text kept in the queue, in bytes (one paste is at most
/// 1 MiB; a second one typed before the first answer is not kept).
pub const QUEUE_PASTE_BYTES: usize = 1 << 20;

impl EditDialog {
    /// A dialog on `entity`, waiting for its first load.
    pub fn new(cmd: GraphEditCmd, entity: EntityRef) -> Self {
        Self {
            kind: cmd.kind(),
            entity,
            title: String::new(),
            tags: Vec::new(),
            saved_note: String::new(),
            sel: 0,
            focus: if cmd == GraphEditCmd::TagRemove {
                Focus::List
            } else {
                Focus::Field
            },
            add: LineInput::default(),
            note: PromptInput::with_cap(NOTE_FIELD_CAP),
            error: None,
            confirm_clear: false,
            clear_focus_remove: false,
            waiting: None,
            loaded: false,
            queued: std::collections::VecDeque::new(),
            queued_paste: 0,
            dropped: 0,
            replaying: false,
            pasted: None,
            closing: false,
        }
    }

    /// What runs next once no request is out: the next pasted line first
    /// (the paste came before anything typed after it), then the next key
    /// typed while the dialog waited. `None` while a request is out and
    /// when there is nothing left.
    pub fn next_step(&mut self) -> Option<Step> {
        if self.waiting.is_some() {
            return None;
        }
        if let Some(out) = self.next_pasted() {
            return Some(Step::Outcome(out));
        }
        let action = self.queued.pop_front()?;
        if let Action::Paste(text) = &action {
            self.queued_paste = self.queued_paste.saturating_sub(text.len());
        }
        self.replaying = true;
        Some(Step::Action(action))
    }

    /// Typed input still waiting to run: queued keys and pasted lines
    /// (the queued way out of [`Self::closing`] is not counted).
    pub fn unsaved(&self) -> usize {
        self.queued.len().saturating_sub(usize::from(self.closing))
            + self.pasted.as_ref().map_or(0, |run| run.lines.len())
    }

    /// The hint while the dialog closes in its turn.
    fn closing_hint(&self) -> Option<String> {
        (self.closing && self.waiting.is_some())
            .then(|| "Saving what you typed · closes when done · Esc closes now".to_owned())
    }

    /// Keeps `action` for after the answer, or counts it as not taken.
    fn queue(&mut self, action: &Action) {
        let paste = match action {
            Action::Paste(text) => text.len(),
            _ => 0,
        };
        if self.queued.len() >= QUEUE_MAX || self.queued_paste + paste > QUEUE_PASTE_BYTES {
            self.dropped += 1;
            return;
        }
        self.queued_paste += paste;
        self.queued.push_back(action.clone());
    }

    /// Starts a multi-line paste into the Add field (CQ-12): what was
    /// typed joins the first line, every non-empty line is one tag.
    fn paste_lines(&mut self, text: &str) -> Outcome {
        self.focus = Focus::Field;
        self.error = None;
        let typed = std::mem::take(&mut self.add).text().to_owned();
        let mut run = PasteRun::default();
        for (i, raw) in text.split(['\n', '\r']).enumerate() {
            let joined;
            let line = if i == 0 && !typed.trim().is_empty() {
                joined = format!("{typed}{raw}");
                joined.trim()
            } else {
                raw.trim()
            };
            if line.is_empty() {
                continue;
            }
            run.total += 1;
            if run.lines.len() >= PASTE_LINES_MAX {
                run.unread += 1;
                continue;
            }
            run.lines
                .push_back(line.chars().take(PASTE_LINE_KEEP).collect());
        }
        self.pasted = Some(run);
        self.next_pasted().unwrap_or(Outcome::Edited)
    }

    /// The next pasted line that passes the checks, as a send; refused
    /// lines are counted. When the lines are used up the run ends and the
    /// hint says what was not added.
    fn next_pasted(&mut self) -> Option<Outcome> {
        self.pasted.as_ref()?;
        while let Some(line) = self.pasted.as_mut().and_then(|r| r.lines.pop_front()) {
            match self.check_tag(&line) {
                Ok(_) => return Some(Outcome::Send(Send::TagAdd(line))),
                Err(why) => {
                    if let Some(run) = &mut self.pasted {
                        run.refused += 1;
                        if run.first.is_none() {
                            run.first = Some((line, why));
                        }
                    }
                }
            }
        }
        let run = self.pasted.take()?;
        if run.refused + run.unread > 0 {
            let mut report = format!(
                "Not added: {} of {} lines",
                grouped(run.refused + run.unread),
                grouped(run.total)
            );
            if let Some((line, why)) = &run.first {
                let name: String = line.chars().take(16).collect();
                report.push_str(&format!(" · {name}: {why}"));
            }
            if run.unread > 0 {
                report.push_str(&format!(
                    " · {} more lines past the {} limit",
                    grouped(run.unread),
                    grouped(PASTE_LINES_MAX)
                ));
            }
            self.error = Some(report);
        }
        None
    }

    /// A click in the note's text (QA-EG5b-6): the field takes the
    /// keyboard and the caret goes where the click landed (`width`: the
    /// wrap width the dialog draws with).
    pub fn place_note(&mut self, width: u16, row: usize, col: u16) {
        self.focus = Focus::Field;
        let rows = self.note.rows(width);
        self.note.place(&rows, row, col);
    }

    /// The dialog's title: `Tags · shop.acme.test` (raw).
    pub fn heading(&self) -> String {
        let word = match self.kind {
            EditKind::Tags => "Tags",
            EditKind::Note => "Note",
        };
        if self.title.is_empty() {
            word.to_owned()
        } else {
            format!("{word} · {}", self.title)
        }
    }

    /// The engine answered (`state` after a load or an edit).
    pub fn landed(&mut self, state: &EditState) {
        let first = !self.loaded;
        self.loaded = true;
        self.title = state.title.clone();
        let removed = matches!(&self.waiting, Some((_, Waiting::Remove(_))));
        let added = match &self.waiting {
            Some((_, Waiting::Add(t))) => Some(t.clone()),
            _ => None,
        };
        self.tags = state.tags.clone();
        self.saved_note = state.note.clone();
        if first {
            self.note.set(&state.note);
            // Review item 8: a note opens at its top (the rows below say
            // how many more there are).
            self.note.caret_to_start();
            if self.tags.is_empty() && self.focus == Focus::List {
                self.focus = Focus::Field;
            }
        }
        if let Some(t) = added {
            // The field clears; the new tag is selected.
            self.add = LineInput::default();
            if let Ok(t) = Tags::normalise_tag(&t) {
                self.sel = self.tags.iter().position(|x| *x == t).unwrap_or(0);
            }
        }
        if removed && self.tags.is_empty() {
            self.focus = Focus::Field;
        }
        self.sel = self.sel.min(self.tags.len().saturating_sub(1));
        self.waiting = None;
        self.error = None;
    }

    /// The engine refused or failed: the reason shows, the text stays.
    /// What was typed or pasted after it is not run (it followed something
    /// that did not work, and would be typed onto the text that stays);
    /// the reason says how much that was (CQ-12: it vanished silently).
    pub fn failed(&mut self, why: &str) {
        // A pasted line that failed goes back to the field, like a typed one.
        if let Some((_, Waiting::Add(tag))) = &self.waiting {
            if self.pasted.is_some() && self.add.text().is_empty() {
                self.add = LineInput::new(tag);
            }
        }
        self.waiting = None;
        let lines = self
            .pasted
            .take()
            .map_or(0, |run| run.lines.len() + run.unread);
        let keys = self.queued.len() + std::mem::take(&mut self.dropped);
        self.queued.clear();
        self.queued_paste = 0;
        // The text stays to be fixed: the dialog does not close on it.
        let keys = keys.saturating_sub(usize::from(std::mem::take(&mut self.closing)));
        let check = self.check_hint();
        self.error = Some(match (lines, keys) {
            (0, 0) => why.to_owned(),
            (0, k) => format!("{why} · {k} typed keys lost · {check}"),
            (l, 0) => format!("{why} · {l} pasted lines lost · {check}"),
            (l, k) => {
                format!("{why} · {l} pasted lines and {k} typed keys lost · {check}")
            }
        });
    }

    /// The hint for keys the full queue did not take, if any.
    fn dropped_hint(&self) -> Option<String> {
        (self.dropped > 0).then(|| {
            format!(
                "{} keys typed while saving were lost · {}",
                grouped(self.dropped),
                self.check_hint()
            )
        })
    }

    /// The next step after input was lost: where to see what did land.
    fn check_hint(&self) -> &'static str {
        match self.kind {
            EditKind::Tags => "check the tag list",
            EditKind::Note => "check the note",
        }
    }

    /// The tags dialog's hint: the grammar and the count, or why the typed
    /// tag cannot be added (`warn`).
    pub fn tag_hint(&self) -> (String, bool) {
        if let Some(e) = self.closing_hint() {
            return (e, false);
        }
        if let Some(e) = &self.error {
            // The tag is there and its row is selected: said plainly, not
            // as a warning.
            return (e.clone(), e != ALREADY_SELECTED);
        }
        if let Some(e) = self.dropped_hint() {
            return (e, true);
        }
        let typed = self.add.text();
        if !typed.trim().is_empty() {
            if let Err(e) = self.check_tag(typed) {
                return (e, true);
            }
        }
        (
            format!(
                "a-z 0-9 - _ . : · starts with a letter · {} of {MAX_TAGS} tags",
                self.tags.len()
            ),
            false,
        )
    }

    /// The engine's own check of a typed tag, against the tags shown.
    fn check_tag(&self, typed: &str) -> Result<String, String> {
        // At the limit nothing new can be added whatever it is spelled
        // like, so the limit is the reason given (CQ-12: after a burst ran
        // into it the hint named the tag's length instead). A tag already
        // set still says so.
        if self.tags.len() >= MAX_TAGS {
            let set = Tags::normalise_tag(typed).is_ok_and(|t| self.tags.contains(&t));
            if !set {
                return Err(TagError::Full.to_string());
            }
        }
        let current = Tags {
            tags: self.tags.iter().cloned().collect(),
        };
        current
            .with(typed)
            .map_err(|e| e.to_string())
            .and_then(|_| Tags::normalise_tag(typed).map_err(|e| e.to_string()))
    }

    /// The note's counter (`77 of 16 384 bytes`, or `812 bytes over the
    /// limit`) and whether it draws `warn`.
    pub fn note_counter(&self) -> (String, bool) {
        if let Some(e) = self.closing_hint() {
            return (e, false);
        }
        if let Some(e) = &self.error {
            return (e.clone(), true);
        }
        if let Some(e) = self.dropped_hint() {
            return (e, true);
        }
        let n = self.note.len();
        match Note::check_text(self.note.text()) {
            Err(e) => (e.to_string(), true),
            Ok(()) => (
                format!("{} of {} bytes", grouped(n), grouped(MAX_NOTE_BYTES)),
                n > NOTE_NEAR,
            ),
        }
    }

    /// True when `[ Save ]` would save (loaded, idle, within the cap).
    pub fn can_save(&self) -> bool {
        self.loaded && self.waiting.is_none() && Note::check_text(self.note.text()).is_ok()
    }

    /// The tag rows the list shows, `(tag, valid)`.
    pub fn tag_rows(&self) -> impl Iterator<Item = (&str, bool)> {
        self.tags.iter().map(|t| (t.as_str(), Tags::is_valid(t)))
    }

    /// The focus order of this dialog.
    fn ring(&self) -> Vec<Focus> {
        match self.kind {
            EditKind::Tags if self.tags.is_empty() => vec![Focus::Field, Focus::Primary],
            EditKind::Tags => vec![Focus::Field, Focus::List, Focus::Primary],
            EditKind::Note => vec![Focus::Field, Focus::Primary, Focus::Cancel],
        }
    }

    fn step(&mut self, forward: bool) {
        if self.confirm_clear {
            self.clear_focus_remove = !self.clear_focus_remove;
            return;
        }
        let ring = self.ring();
        let at = ring.iter().position(|f| *f == self.focus).unwrap_or(0);
        let n = ring.len();
        let next = if forward {
            (at + 1) % n
        } else {
            (at + n - 1) % n
        };
        if let Some(f) = ring.get(next) {
            self.focus = *f;
        }
    }

    /// Feeds one action.
    pub fn handle(&mut self, action: &Action) -> Outcome {
        // While a request is out, keys wait for the answer and run then
        // (QA-EG5b-5: they were dropped). A click is not kept: what it
        // pointed at may move when the answer lands. The way out works at
        // once when nothing typed waits (an add or a save already sent
        // still lands). When typed input does wait (QA-CQ3-T3: `Esc` right
        // after a burst of 30 tags kept one), the way out takes its turn
        // behind it, so everything typed before it is saved first; pressed
        // again it closes now, and the app says what was not saved.
        if self.waiting.is_some() {
            let leave = match action {
                Action::Cancel | Action::EntityEditClick(EditClick::Cancel | EditClick::Done) => {
                    true
                }
                Action::Key(c) => c.key == Key::Esc,
                _ => false,
            };
            if leave {
                if self.unsaved() == 0 || self.closing {
                    return Outcome::Close;
                }
                self.closing = true;
                self.queued.push_back(Action::Cancel);
                return Outcome::Edited;
            }
            return match action {
                Action::Key(_)
                | Action::Paste(_)
                | Action::Confirm
                | Action::FocusNext
                | Action::FocusPrev
                | Action::GraphEdit(GraphEditCmd::TagRemove) => {
                    self.queue(action);
                    Outcome::Edited
                }
                _ => Outcome::Edited,
            };
        }
        // A key typed after the queue ran: the "not taken" count was seen.
        let replayed = std::mem::take(&mut self.replaying);
        if !replayed {
            self.dropped = 0;
        }
        // The way out, in its turn (QA-CQ3-T3). If something typed before
        // it was refused, the dialog stays so the reason is read.
        if replayed && *action == Action::Cancel && std::mem::take(&mut self.closing) {
            let refused = self.error.as_deref().is_some_and(|e| e != ALREADY_SELECTED);
            if refused {
                return Outcome::Edited;
            }
        }
        if self.confirm_clear {
            return self.handle_clear(action);
        }
        match action {
            Action::Cancel => return Outcome::Close,
            Action::FocusNext => {
                self.step(true);
                return Outcome::Edited;
            }
            Action::FocusPrev => {
                self.step(false);
                return Outcome::Edited;
            }
            Action::EntityEditClick(c) => return self.click(*c),
            Action::GraphEdit(GraphEditCmd::TagRemove) if self.kind == EditKind::Tags => {
                return self.remove_selected();
            }
            // Through the keymap `Enter` is `nav.confirm` ([global]); in
            // the note's text it is a new line all the same (spec P5b).
            Action::Confirm if self.kind == EditKind::Note && self.focus == Focus::Field => {
                self.note.insert("\n");
                self.error = None;
                return Outcome::Edited;
            }
            Action::Confirm => return self.enter(),
            Action::Key(chord) => {
                let plain = chord.mods == Mods::NONE;
                match chord.key {
                    Key::Esc => return Outcome::Close,
                    Key::Tab if plain => {
                        self.step(true);
                        return Outcome::Edited;
                    }
                    Key::BackTab => {
                        self.step(false);
                        return Outcome::Edited;
                    }
                    Key::Up | Key::Down if plain && self.kind == EditKind::Tags => {
                        if !self.tags.is_empty() {
                            self.focus = Focus::List;
                            self.sel = if chord.key == Key::Up {
                                self.sel.saturating_sub(1)
                            } else {
                                (self.sel + 1).min(self.tags.len() - 1)
                            };
                        }
                        return Outcome::Edited;
                    }
                    Key::Up | Key::Down if plain && self.focus == Focus::Field => {
                        self.note_line(chord.key == Key::Up);
                        return Outcome::Edited;
                    }
                    Key::Enter if plain => {
                        if self.kind == EditKind::Note && self.focus == Focus::Field {
                            self.note.insert("\n");
                            self.error = None;
                            return Outcome::Edited;
                        }
                        return self.enter();
                    }
                    Key::Delete if self.focus == Focus::List => return self.remove_selected(),
                    _ => {}
                }
            }
            _ => {}
        }
        // CQ-12: a paste with line breaks is one tag per line (the field
        // drops line breaks, which glued `p1 p2 p3` into `p1p2p3`).
        if self.kind == EditKind::Tags {
            if let Action::Paste(text) = action {
                if text.contains(['\n', '\r']) {
                    return self.paste_lines(text);
                }
            }
        }
        // Typing on a button or the list goes to the field.
        let typing = matches!(action, Action::Key(c) if c.text().is_some())
            || matches!(action, Action::Paste(_));
        if typing && self.focus != Focus::Field {
            self.focus = Focus::Field;
        }
        if self.focus != Focus::Field {
            return Outcome::Edited;
        }
        match self.kind {
            EditKind::Tags => match self.add.handle(action) {
                InputOutcome::Commit => self.enter(),
                InputOutcome::Cancel => Outcome::Close,
                InputOutcome::Edited => {
                    self.error = None;
                    Outcome::Edited
                }
                InputOutcome::Ignored => Outcome::Edited,
            },
            EditKind::Note => {
                if self.note.handle(action) {
                    self.error = None;
                }
                Outcome::Edited
            }
        }
    }

    /// The clear question (`Remove the note?`, Cancel the default).
    fn handle_clear(&mut self, action: &Action) -> Outcome {
        match action {
            Action::Cancel | Action::EntityEditClick(EditClick::Cancel) => {
                self.confirm_clear = false;
                Outcome::Edited
            }
            Action::Key(c) if c.key == Key::Esc => {
                self.confirm_clear = false;
                Outcome::Edited
            }
            Action::EntityEditClick(EditClick::ConfirmClear) => self.clear_now(),
            Action::FocusNext | Action::FocusPrev => {
                self.step(true);
                Outcome::Edited
            }
            Action::Key(c) if matches!(c.key, Key::Tab | Key::BackTab | Key::Left | Key::Right) => {
                self.step(true);
                Outcome::Edited
            }
            Action::Confirm => self.clear_answer(),
            Action::Key(c) if c.key == Key::Enter => self.clear_answer(),
            _ => Outcome::Edited,
        }
    }

    fn clear_answer(&mut self) -> Outcome {
        if self.clear_focus_remove {
            self.clear_now()
        } else {
            self.confirm_clear = false;
            Outcome::Edited
        }
    }

    fn clear_now(&mut self) -> Outcome {
        self.confirm_clear = false;
        Outcome::Send(Send::NoteSet(String::new()))
    }

    fn click(&mut self, c: EditClick) -> Outcome {
        match c {
            EditClick::Tag(i) => {
                let i = usize::from(i);
                if i < self.tags.len() {
                    self.sel = i;
                    self.focus = Focus::List;
                }
                Outcome::Edited
            }
            EditClick::Remove => self.remove_selected(),
            EditClick::Field => {
                self.focus = Focus::Field;
                Outcome::Edited
            }
            EditClick::Done | EditClick::Cancel => Outcome::Close,
            EditClick::Save => self.save(),
            EditClick::ConfirmClear => Outcome::Edited,
        }
    }

    /// `Enter` on what has the keyboard.
    fn enter(&mut self) -> Outcome {
        match (self.kind, self.focus) {
            (EditKind::Tags, Focus::Field) => self.add_typed(),
            (EditKind::Tags, Focus::List) => self.remove_selected(),
            (EditKind::Tags, _) => Outcome::Close,
            (EditKind::Note, Focus::Cancel) => Outcome::Close,
            (EditKind::Note, _) => self.save(),
        }
    }

    fn add_typed(&mut self) -> Outcome {
        if !self.loaded {
            return Outcome::Edited;
        }
        let typed = self.add.text().to_owned();
        if typed.trim().is_empty() {
            return Outcome::Edited;
        }
        match self.check_tag(&typed) {
            Ok(_) => Outcome::Send(Send::TagAdd(typed)),
            Err(e) => {
                // CQ-12: a tag already set is on the entity, so the field
                // clears and its row is selected. Left in the field, the
                // next tag of a fast burst was typed onto it and added as
                // one made-up tag (`a⏎a⏎b⏎` gave `ab`). Any other refusal
                // keeps the text to be fixed.
                let mut said = e;
                let mut kept = true;
                if let Ok(tag) = Tags::normalise_tag(&typed) {
                    if let Some(at) = self.tags.iter().position(|t| *t == tag) {
                        self.sel = at;
                        self.add = LineInput::default();
                        said = ALREADY_SELECTED.to_owned();
                        kept = false;
                    }
                }
                // QA-CQ3-T5: the refused text stays in the field, so what
                // was typed behind it (only a replay has any) is not run:
                // it would be typed onto that text, and a queued way out
                // would leave with the refusal unread. It is counted, as
                // on overflow.
                if kept {
                    let behind = self.queued.len().saturating_sub(usize::from(self.closing));
                    self.queued.clear();
                    self.queued_paste = 0;
                    self.closing = false;
                    if behind > 0 {
                        said = format!("{said} · {behind} typed keys lost · {}", self.check_hint());
                    }
                }
                self.error = Some(said);
                Outcome::Edited
            }
        }
    }

    fn remove_selected(&mut self) -> Outcome {
        match self.tags.get(self.sel) {
            Some(t) if self.loaded => Outcome::Send(Send::TagRemove(t.clone())),
            _ => Outcome::Edited,
        }
    }

    fn save(&mut self) -> Outcome {
        if !self.can_save() {
            if let Err(e) = Note::check_text(self.note.text()) {
                self.error = Some(e.to_string());
            }
            return Outcome::Edited;
        }
        let text = self.note.text().to_owned();
        if text == self.saved_note {
            return Outcome::Close;
        }
        if text.trim().is_empty() && !self.saved_note.is_empty() {
            self.confirm_clear = true;
            self.clear_focus_remove = false;
            return Outcome::Edited;
        }
        // A note of only white space is no note.
        let text = if text.trim().is_empty() {
            String::new()
        } else {
            text
        };
        Outcome::Send(Send::NoteSet(text))
    }

    /// Moves the note's caret one line up or down, keeping its column (in
    /// chars) where the line is long enough.
    fn note_line(&mut self, up: bool) {
        let text = self.note.text().to_owned();
        let caret = self.note.cursor();
        let starts: Vec<usize> = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        let line = starts.iter().rposition(|s| *s <= caret).unwrap_or(0);
        let col = text
            .get(starts.get(line).copied().unwrap_or(0)..caret)
            .map_or(0, |s| s.chars().count());
        let target = if up {
            match line.checked_sub(1) {
                Some(l) => l,
                None => return,
            }
        } else if line + 1 < starts.len() {
            line + 1
        } else {
            return;
        };
        let start = starts.get(target).copied().unwrap_or(0);
        let end = starts
            .get(target + 1)
            .map_or(text.len(), |s| s.saturating_sub(1));
        let piece = text.get(start..end).unwrap_or_default();
        let off = piece
            .char_indices()
            .nth(col)
            .map_or(piece.len(), |(i, _)| i);
        let rows = self.note.rows(u16::MAX);
        // `rows(u16::MAX)` is one row per line: place by line and column.
        if let Some(r) = rows.get(target) {
            let at = r
                .cols
                .iter()
                .find(|(b, _)| *b == start + off)
                .map_or(r.width, |(_, c)| *c);
            self.note.place(&rows, target, at);
        }
    }
}

/// `16384` as `16 384` (the spec's spelling).
pub fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
#[path = "entity_edit_tests.rs"]
mod tests;
