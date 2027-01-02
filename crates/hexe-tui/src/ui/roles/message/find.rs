//! The message role's **bottom bar** (feedback F5 / F5b,
//! `docs/ux/message-views.md` §5): one row under every shown message with
//! its size (and a response's time) and a find field; open, it is a
//! Kate-style find and replace.
//!
//! ```text
//! closed     231 B · 12 ms │ / find
//! open       [ Regex  ▾ ] / "user":"(\w+)"______  1/3 ‹ ›  Aa  sel     231 B
//! editable   each match   → "user":"${1}_admin"_  Replace  All   Replaced 1
//! ```
//!
//! The bar is the one home of a message's size and time: the pane's rule
//! and the status line do not repeat them.
//!
//! One [`Find`] per shown message holds the state; the role owns the node
//! ([`nodes`]: a `SearchBox` with its controls as children, and the size
//! as a `Status`), the keys and presses ([`Find::handle`]), the drawing
//! ([`draw`]) and the search itself. A [`super::Pane`] carries one and
//! does all of it; a host whose editor is not a `Pane` yet (Recast) holds
//! a `Find` next to its editor and calls the same four functions.
//!
//! Rule 2: find reads the message's bytes ([`hexe_core::find`]), the hits
//! are a read-time layer of the editor ([`crate::editor::Editor::set_hits`])
//! and a replace is one ordinary undoable edit; `Content-Length` is not
//! touched. Rule 5: a message over [`INLINE_MAX`] bytes, and every recipe
//! replace, is searched on the engine's blocking pool; the whole message
//! is searched, also past the 256 KiB the viewer shows.

use std::time::Duration;

use bytes::Bytes;
use hexe_core::find::{self, FindError, Found, Mode};
use hexe_core::http::Span;
use hexe_core::scanner::NoRecipeResolver;
use hexe_core::tree::{
    ActionKind, ActionName, AgentExposure, ContextName, NodeAction, NodeId, NodeKey, NodeSpec,
    NodeState, Role, TreeText,
};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span as Text};
use ratatui::widgets::{Block, Paragraph};
use ratatui::Frame;

use super::Part;
use crate::action::{Action, FindCmd, FindPick};
use crate::editor::{Editor, EditorOutcome};
use crate::engine::find::{FindJob, FindReply, FindWork, ReplaceWith};
use crate::engine::{EngineHandle, EngineNotice, RequestId};
use crate::hit::{HitMap, HitTarget};
use crate::keymap::chord::Key;
use crate::keymap::{Context, KeyChord};
use crate::line_input::LineInput;
use crate::menu::{Entry, Item};
use crate::theme::Theme;
use crate::toast::ToastLevel;
use crate::tools::{AppRequest, ToolCx};
use crate::ui::{ellipsize, width};

/// A message of at most this many bytes is searched where the key lands;
/// a larger one on the engine's blocking pool (rule 5).
pub const INLINE_MAX: usize = 64 * 1024;

/// Longest one-line selection that seeds the find field, in bytes.
const SEED_MAX: usize = 256;

/// What the bar says to a replace on a read-only message.
pub const READ_ONLY_TOAST: &str = "Read-only message · find only";

/// Which field of the bar has the keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    /// The find field.
    Query,
    /// The replace field (the recipe, in recipe mode).
    Replace,
}

/// The message a bar acts on: its editor, the bytes searched (the whole
/// stored message, also where the editor shows a cut of it) and whether a
/// replace is allowed.
pub struct Subject<'a> {
    /// The editor that shows the message.
    pub editor: &'a mut Editor,
    /// The bytes searched.
    pub hay: Bytes,
    /// The message can be edited: the bar offers replace.
    pub editable: bool,
}

impl<'a> Subject<'a> {
    /// The subject of an editor that shows all of its message.
    pub fn of(editor: &'a mut Editor) -> Self {
        let hay = editor.message().raw().clone();
        let editable = !editor.options().read_only;
        Self {
            editor,
            hay,
            editable,
        }
    }
}

/// What a set of hits is of: the bytes (by the editor's revision and the
/// haystack's length) and the query.
#[derive(Debug, Clone, PartialEq, Eq)]
struct HitsOf {
    revision: u64,
    len: usize,
    pattern: String,
    mode: Mode,
    case: bool,
    scope: Option<Span>,
}

/// The size and time a bar shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Meta {
    /// The message's size in bytes, as stored.
    pub size: usize,
    /// How long the response took, when the host knows.
    pub time: Option<Duration>,
}

impl Meta {
    /// `1,234 B`, `1,234 B · 87 ms`: exact bytes (lengths are compared).
    pub fn text(&self) -> String {
        let digits = self.size.to_string();
        let mut out = String::with_capacity(digits.len() + 12);
        for (i, c) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i).is_multiple_of(3) {
                out.push(',');
            }
            out.push(c);
        }
        out.push_str(" B");
        if let Some(d) = self.time {
            out.push_str(" · ");
            out.push_str(&crate::tools::peek::rule_time(d));
        }
        out
    }
}

/// The find state of one shown message.
#[derive(Debug)]
pub struct Find {
    query: LineInput,
    replace: LineInput,
    /// The saved recipe a recipe replace runs (its library name).
    recipe: Option<String>,
    mode: Mode,
    case: bool,
    /// Selection only: the bytes searched.
    scope: Option<Span>,
    open: bool,
    focus: Option<Slot>,
    found: Found,
    /// The current match (an index into `found.spans`).
    at: Option<usize>,
    /// Why the find field cannot be read.
    error: Option<String>,
    /// What the last replace did (`true`: a problem, drawn in `warn`).
    note: Option<(String, bool)>,
    /// What `found` is of.
    searched: Option<HitsOf>,
    /// The find on the engine: its id, its key, and whether the view
    /// jumps to the match when it lands.
    pending: Option<(RequestId, HitsOf, bool)>,
    /// The replace on the engine: its id and the revision it was planned on.
    replacing: Option<(RequestId, u64)>,
    /// The engine the last action came with.
    engine: Option<EngineHandle>,
}

impl Default for Find {
    fn default() -> Self {
        Self {
            query: LineInput::capped(find::MAX_PATTERN),
            replace: LineInput::capped(find::MAX_PATTERN),
            recipe: None,
            mode: Mode::Plain,
            case: false,
            scope: None,
            open: false,
            focus: None,
            found: Found::default(),
            at: None,
            error: None,
            note: None,
            searched: None,
            pending: None,
            replacing: None,
            engine: None,
        }
    }
}

/// The key of a message node's find bar.
pub fn bar_key() -> NodeKey {
    NodeKey::slot("find")
}

/// The key of a message node's size (and time).
pub fn size_key() -> NodeKey {
    NodeKey::slot("size")
}

impl Find {
    /// True while the bar shows its fields.
    pub fn open(&self) -> bool {
        self.open
    }

    /// True while a field of the bar has the keys: the host's key context
    /// is a text field's then ([`Context::TextInput`]), and the message
    /// draws unfocused.
    pub fn typing(&self) -> bool {
        self.open && self.focus.is_some()
    }

    /// The field with the keys.
    pub fn focus(&self) -> Option<Slot> {
        self.focus.filter(|_| self.open)
    }

    /// The message takes the keys; the bar stays as it is.
    pub fn rest(&mut self) {
        self.focus = None;
    }

    /// The find field's text.
    pub fn query(&self) -> &str {
        self.query.text()
    }

    /// The replace field's text.
    #[cfg(test)]
    pub fn replace_text(&self) -> &str {
        self.replace.text()
    }

    /// How the fields are read.
    #[allow(dead_code)] // the bar's tests
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// The field with the keys, for the larger editor; a recipe is picked,
    /// not typed.
    pub fn text_field(&mut self) -> Option<crate::ui::roles::field::TextField<'_>> {
        use crate::ui::roles::field::{help, TextField};
        let slot = self.focus()?;
        let help = match (slot, self.mode) {
            (Slot::Replace, Mode::Recipe) => return None,
            (_, Mode::Escape) => help::ESCAPE,
            (Slot::Query, Mode::Plain) => help::FIND,
            (Slot::Query, _) => help::REGEX,
            (Slot::Replace, Mode::Plain) => help::REPLACE,
            (Slot::Replace, _) => help::REPLACE_REGEX,
        };
        Some(TextField::new(self.field_mut(slot), help))
    }

    /// Rows the bar takes at the bottom of a pane: one, or two while an
    /// editable message's bar is open (find over replace, as in Kate).
    pub fn rows(&self, editable: bool) -> u16 {
        if self.open && editable {
            2
        } else {
            1
        }
    }

    /// The count beside the find field: `3/12`, `3/10000+`, `0/0`, or the
    /// reason the field cannot be read; and whether it is a problem.
    pub fn count(&self) -> (String, bool) {
        if let Some(e) = &self.error {
            return (e.clone(), true);
        }
        if self.query.text().is_empty() {
            return (String::new(), false);
        }
        let n = self.found.spans.len();
        if n == 0 {
            // Still looking: no verdict yet.
            return if self.pending.is_some() {
                ("…".to_owned(), false)
            } else {
                ("0/0".to_owned(), true)
            };
        }
        let plus = if self.found.capped { "+" } else { "" };
        (format!("{}/{n}{plus}", self.at.map_or(0, |i| i + 1)), false)
    }

    /// Forgets the matches (the host shows another message): the bar
    /// stays as it is and searches the new bytes at the next [`sync`].
    ///
    /// [`sync`]: Self::sync
    pub fn reset(&mut self) {
        self.found = Found::default();
        self.at = None;
        self.searched = None;
        self.pending = None;
        self.replacing = None;
        self.scope = None;
        self.note = None;
    }

    /// The bar goes on to another message with its text, mode and options
    /// (Recast's tabs share one bar per side): [`Self::reset`], and a
    /// replace still running for the message left says that it did nothing.
    pub fn rehost(&mut self) {
        let lost = self.replacing.is_some();
        self.reset();
        if lost {
            self.note = Some(("another tab now · replace again".to_owned(), true));
        }
    }

    /// Opens the bar with `text` as a plain query and finds it (a host's
    /// jump to a search hit; nothing is sent, nothing is changed).
    #[allow(dead_code)] // the reuse API (Recast's history-search hits, F14); tests
    pub fn seed(&mut self, text: &str, subject: &mut Subject<'_>) {
        self.open = true;
        self.mode = Mode::Plain;
        self.set_query(text);
        self.search(subject, true);
    }

    #[allow(dead_code)] // `seed`'s
    fn set_query(&mut self, text: &str) {
        self.query.clear();
        self.query
            .insert_str(text.lines().next().unwrap_or_default());
    }

    fn key(&self, subject: &Subject<'_>) -> HitsOf {
        HitsOf {
            revision: subject.editor.revision(),
            len: subject.hay.len(),
            pattern: self.query.text().to_owned(),
            mode: self.mode,
            case: self.case,
            scope: self.scope,
        }
    }

    fn job(&self, subject: &Subject<'_>, work: FindWork) -> FindJob {
        FindJob {
            hay: subject.hay.clone(),
            pattern: self.query.text().to_owned(),
            mode: self.mode,
            case: self.case,
            scope: self.scope,
            work,
        }
    }

    /// Brings the hits in line with the message and the query: searches
    /// again when either changed since the last search (an edit, undo,
    /// another message). The host calls it once per frame from its layout
    /// pass; true when something changed (it redraws once).
    pub fn sync(&mut self, subject: &mut Subject<'_>) -> bool {
        if !self.open {
            return false;
        }
        let key = self.key(subject);
        if self.searched.as_ref() == Some(&key)
            || self.pending.as_ref().is_some_and(|(_, k, _)| *k == key)
        {
            return false;
        }
        self.search(subject, false);
        true
    }

    /// Finds the query in the subject's bytes: here for a small message,
    /// on the engine for a large one. `jump`: bring the match at or after
    /// the caret into view when the hits land.
    fn search(&mut self, subject: &mut Subject<'_>, jump: bool) {
        let key = self.key(subject);
        self.pending = None;
        if key.pattern.is_empty() {
            self.landed(key, Ok(Found::default()), jump, subject);
            return;
        }
        // A field that cannot be read says so at once, whatever the size.
        if let Err(e) = find::Pattern::compile(&key.pattern, key.mode, key.case) {
            self.landed(key, Err(e), jump, subject);
            return;
        }
        let job = self.job(subject, FindWork::Find);
        match (job.heavy(INLINE_MAX), self.engine.as_ref()) {
            (true, Some(engine)) => self.pending = Some((engine.find(job), key, jump)),
            _ => {
                let FindReply::Found(found) = job.run(&NoRecipeResolver) else {
                    return;
                };
                self.landed(key, found, jump, subject);
            }
        }
    }

    /// Takes the hits of `key`.
    fn landed(
        &mut self,
        key: HitsOf,
        found: Result<Found, FindError>,
        jump: bool,
        subject: &mut Subject<'_>,
    ) {
        match found {
            Ok(found) => {
                self.found = found;
                self.error = None;
            }
            Err(e) => {
                self.found = Found::default();
                self.error = Some(e.to_string());
            }
        }
        self.searched = Some(key);
        // The match at or after the caret (a selection: its start, so the
        // occurrence that seeded the query is the current one), else the
        // first.
        let caret = subject
            .editor
            .selection()
            .map_or_else(|| subject.editor.cursor(), |s| s.start);
        let spans = &self.found.spans;
        self.at = if spans.is_empty() {
            None
        } else {
            let i = spans.partition_point(|s| s.end <= caret);
            Some(if i < spans.len() { i } else { 0 })
        };
        self.show(subject, jump);
    }

    /// Hands the hits to the editor; `jump` puts the caret on the current
    /// one (scrolled into view) when the editor shows it.
    fn show(&mut self, subject: &mut Subject<'_>, jump: bool) {
        subject.editor.set_hits(&self.found.spans, self.at);
        if !jump {
            return;
        }
        let shown = subject.editor.message().len();
        if let Some(s) = self.current().filter(|s| s.end <= shown) {
            subject.editor.set_cursor(s.start);
        }
    }

    /// The current match.
    pub fn current(&self) -> Option<Span> {
        self.found.spans.get(self.at?).copied()
    }

    /// True when the current match lies past the bytes `editor` shows
    /// (the viewer's 256 KiB cut): it is counted, not drawn.
    pub fn past_view(&self, editor: &Editor) -> bool {
        self.current()
            .is_some_and(|s| s.end > editor.message().len())
    }

    fn step(&mut self, forward: bool, subject: &mut Subject<'_>) {
        let n = self.found.spans.len();
        if n == 0 {
            return;
        }
        // In vim mode `n` goes on from where the caret was moved to.
        let at = if subject.editor.modal() {
            let at = subject.editor.cursor();
            let spans = &self.found.spans;
            Some(if forward {
                (spans.partition_point(|s| s.start <= at) + n - 1) % n
            } else {
                spans.partition_point(|s| s.start < at) % n
            })
        } else {
            self.at
        };
        let at = at.unwrap_or(if forward { n - 1 } else { 0 });
        self.at = Some(if forward {
            (at + 1) % n
        } else {
            (at + n - 1) % n
        });
        self.show(subject, true);
    }

    fn close(&mut self, subject: &mut Subject<'_>) {
        self.open = false;
        self.focus = None;
        self.reset();
        self.error = None;
        subject.editor.set_hits(&[], None);
    }

    /// Opens the bar with the keys in `slot`. Coming from the message, a
    /// one-line selection becomes the query (as the mode reads it), as in
    /// Kate; the scope of "selection only" is never taken for a query.
    fn open_at(&mut self, slot: Slot, subject: &mut Subject<'_>) {
        let was_open = self.open;
        let from_message = self.focus.is_none();
        self.open = true;
        self.focus = Some(slot);
        let mut seeded = false;
        if slot == Slot::Query && self.scope.is_none() && (from_message || !was_open) {
            if let Some(seed) = self.seed_text(subject.editor) {
                if seed != self.query.text() {
                    self.query.clear();
                    self.query.insert_str(&seed);
                    seeded = true;
                }
            }
        }
        if slot == Slot::Query {
            self.query.select_all();
        }
        if !was_open || seeded || self.searched.is_none() {
            self.search(subject, false);
        }
    }

    /// The selection as the find field would read it back: one line of at
    /// most [`SEED_MAX`] bytes; printable text for the plain mode, escaped
    /// for the others.
    fn seed_text(&self, editor: &Editor) -> Option<String> {
        let bytes = editor.selected_bytes();
        if bytes.is_empty() || bytes.len() > SEED_MAX {
            return None;
        }
        match self.mode {
            Mode::Escape => Some(find::escape(bytes)),
            Mode::Plain | Mode::Regex | Mode::Recipe => {
                let text = std::str::from_utf8(bytes).ok()?;
                if text.chars().any(char::is_control) {
                    return None;
                }
                Some(if self.mode == Mode::Plain {
                    text.to_owned()
                } else {
                    find::regex_escape(text)
                })
            }
        }
    }

    /// Runs `action` on the bar. True when the bar took it: a `find.*`
    /// command, a row of its menus, and, while one of its fields has the
    /// keys, typing, paste, Enter, Esc and Tab. A click elsewhere takes
    /// the keys away from the bar (and is left to the host).
    pub fn handle(&mut self, action: &Action, subject: &mut Subject<'_>, cx: &mut ToolCx) -> bool {
        if let Some(e) = cx.engine() {
            self.engine = Some(e.clone());
        }
        match action {
            Action::Find(cmd) | Action::PaneFind { cmd, .. } => {
                self.command(*cmd, subject, cx);
                return true;
            }
            Action::FindPick(pick) => {
                self.pick(pick, subject);
                return true;
            }
            Action::Click(_) | Action::DoubleClick(_) | Action::TripleClick(_) => {
                self.rest();
                return false;
            }
            _ => {}
        }
        let Some(slot) = self.focus() else {
            return false;
        };
        match action {
            Action::Confirm => self.enter(slot, false, subject, cx),
            Action::Cancel => self.close(subject),
            Action::FocusNext | Action::ScrollDown => self.move_to(Slot::Replace, subject, cx),
            Action::FocusPrev | Action::ScrollUp => self.move_to(Slot::Query, subject, cx),
            Action::Paste(text) => {
                let first = text.lines().next().unwrap_or_default();
                self.field_mut(slot).insert_str(first);
                self.edited(slot, subject);
            }
            Action::SelectAll => self.field_mut(slot).select_all(),
            Action::Key(chord) => return self.typed(slot, chord, subject, cx),
            _ => return false,
        }
        true
    }

    fn field_mut(&mut self, slot: Slot) -> &mut LineInput {
        match slot {
            Slot::Query => &mut self.query,
            Slot::Replace => &mut self.replace,
        }
    }

    /// A field's text changed.
    fn edited(&mut self, slot: Slot, subject: &mut Subject<'_>) {
        self.note = None;
        if slot == Slot::Query {
            self.search(subject, true);
        }
    }

    fn typed(
        &mut self,
        slot: Slot,
        chord: &KeyChord,
        subject: &mut Subject<'_>,
        cx: &mut ToolCx,
    ) -> bool {
        let plain = !chord.mods.ctrl && !chord.mods.alt && !chord.mods.super_;
        match chord.key {
            Key::Enter if plain => self.enter(slot, chord.mods.shift, subject, cx),
            Key::Esc => self.close(subject),
            Key::Tab | Key::Down if plain => self.move_to(Slot::Replace, subject, cx),
            Key::BackTab | Key::Up if plain => self.move_to(Slot::Query, subject, cx),
            // The recipe is picked, not typed.
            _ if slot == Slot::Replace && self.mode == Mode::Recipe => {
                return chord.text().is_some();
            }
            _ => match self.field_mut(slot).key(chord) {
                Some(true) => self.edited(slot, subject),
                Some(false) => {}
                None => return false,
            },
        }
        true
    }

    /// Enter in a field: the next match (Shift: the previous) from the
    /// find field, replace the current match from the replace field.
    fn enter(&mut self, slot: Slot, back: bool, subject: &mut Subject<'_>, cx: &mut ToolCx) {
        match slot {
            // Vim's `/text Enter`: on the match, back in Normal; `n` goes on.
            Slot::Query if subject.editor.modal() && !back => {
                let on = Some(subject.editor.cursor());
                if self.current().map(|s| s.start) != on {
                    self.step(true, subject);
                }
                self.rest();
            }
            Slot::Query => self.step(!back, subject),
            Slot::Replace => self.replace(false, subject, cx),
        }
    }

    fn move_to(&mut self, slot: Slot, subject: &mut Subject<'_>, cx: &mut ToolCx) {
        if slot == Slot::Replace && !subject.editable {
            cx.toast(READ_ONLY_TOAST, ToastLevel::Info);
            return;
        }
        self.focus = Some(slot);
    }

    fn command(&mut self, cmd: FindCmd, subject: &mut Subject<'_>, cx: &mut ToolCx) {
        if (cmd.edits() || cmd == FindCmd::ReplaceField) && !subject.editable {
            cx.toast(READ_ONLY_TOAST, ToastLevel::Info);
            if cmd == FindCmd::ReplaceField {
                self.open_at(Slot::Query, subject);
            }
            return;
        }
        match cmd {
            FindCmd::Open => self.open_at(Slot::Query, subject),
            FindCmd::ReplaceField => self.open_at(Slot::Replace, subject),
            FindCmd::Close => self.close(subject),
            FindCmd::Next | FindCmd::Prev => {
                if !self.open {
                    if !subject.editor.modal() || self.query.text().is_empty() {
                        self.open_at(Slot::Query, subject);
                        return;
                    }
                    // Vim's `n`: the last search again, the keys stay.
                    self.open = true;
                }
                if self.sync(subject) && self.pending.is_some() {
                    return;
                }
                self.step(cmd == FindCmd::Next, subject);
            }
            FindCmd::Mode => cx.request(AppRequest::OpenMenuHere(self.mode_menu(subject.editable))),
            FindCmd::Case => {
                self.case = !self.case;
                self.reopen(subject);
            }
            FindCmd::Selection => {
                if self.scope.take().is_none() {
                    match subject.editor.selection().filter(|s| !s.is_empty()) {
                        Some(sel) => self.scope = Some(sel),
                        None => {
                            cx.toast("Select the part to search first", ToastLevel::Info);
                            return;
                        }
                    }
                }
                self.reopen(subject);
            }
            FindCmd::Replace => self.replace(false, subject, cx),
            FindCmd::ReplaceAll => self.replace(true, subject, cx),
            FindCmd::Recipe => cx.request(AppRequest::FindRecipes {
                current: self.recipe.clone(),
            }),
        }
    }

    /// An option changed: the bar is shown and searched again.
    fn reopen(&mut self, subject: &mut Subject<'_>) {
        self.open = true;
        self.note = None;
        self.search(subject, true);
    }

    fn pick(&mut self, pick: &FindPick, subject: &mut Subject<'_>) {
        match pick {
            FindPick::Mode(mode) => {
                // A read-only message has nothing a recipe could replace.
                if *mode == Mode::Recipe && !subject.editable {
                    return;
                }
                self.mode = *mode;
            }
            FindPick::Recipe(name) => {
                if !subject.editable {
                    return;
                }
                self.mode = Mode::Recipe;
                self.recipe = Some(name.clone());
            }
        }
        self.reopen(subject);
    }

    /// The mode menu's rows.
    fn mode_menu(&self, editable: bool) -> Vec<Entry> {
        Mode::ALL
            .into_iter()
            .map(|m| {
                let item = Item::new(Action::FindPick(FindPick::Mode(m)))
                    .label(m.long_title())
                    .checked(m == self.mode);
                Entry::Item(if m == Mode::Recipe {
                    item.enabled_if(editable, "read-only message")
                } else {
                    item
                })
            })
            .collect()
    }

    /// Replace the current match, or every match as one undo step.
    fn replace(&mut self, all: bool, subject: &mut Subject<'_>, cx: &mut ToolCx) {
        if !subject.editable {
            cx.toast(READ_ONLY_TOAST, ToastLevel::Info);
            return;
        }
        if !self.open {
            self.open_at(Slot::Replace, subject);
            return;
        }
        // The hits must be of these bytes and this query.
        if self.sync(subject) && self.pending.is_some() {
            self.note = Some(("still searching · replace again".to_owned(), true));
            return;
        }
        if let Some(e) = &self.error {
            self.note = Some((e.clone(), true));
            return;
        }
        let only = if all { None } else { self.current() };
        if self.found.spans.is_empty() || (!all && only.is_none()) {
            self.note = Some(("nothing to replace".to_owned(), true));
            return;
        }
        let with = match (self.mode, &self.recipe) {
            (Mode::Recipe, Some(name)) => ReplaceWith::Recipe(name.clone()),
            (Mode::Recipe, None) => {
                self.note = Some(("pick a recipe first".to_owned(), true));
                cx.request(AppRequest::FindRecipes { current: None });
                return;
            }
            _ => ReplaceWith::Text(self.replace.text().to_owned()),
        };
        let job = self.job(subject, FindWork::Replace { with, only });
        match (job.heavy(INLINE_MAX), self.engine.as_ref()) {
            (true, Some(engine)) => {
                self.replacing = Some((engine.find(job), subject.editor.revision()));
                self.note = Some(("replacing…".to_owned(), false));
            }
            (true, None) if self.mode == Mode::Recipe => {
                self.note = Some(("the engine is not running".to_owned(), true));
            }
            _ => {
                let FindReply::Planned(plan) = job.run(&NoRecipeResolver) else {
                    return;
                };
                self.apply(plan, subject);
            }
        }
    }

    /// Applies a planned replace as one undoable edit and says what it did.
    fn apply(&mut self, plan: Result<Vec<find::Edit>, FindError>, subject: &mut Subject<'_>) {
        let edits = match plan {
            Ok(e) => e,
            Err(e) => {
                self.note = Some((e.to_string(), true));
                return;
            }
        };
        let hay = subject.editor.message().as_bytes();
        let Some((span, bytes)) = find::splice(hay, &edits) else {
            self.note = Some(("nothing to replace".to_owned(), true));
            return;
        };
        let n = edits.len();
        match subject.editor.replace_selection_as(
            span,
            &bytes,
            hexe_core::http::EditSource::Rewritten,
        ) {
            EditorOutcome::Rejected(r) => {
                self.note = Some((r.message().to_owned(), true));
                return;
            }
            EditorOutcome::Edited => {
                // The caret after what was written, nothing selected: the
                // next match is the one after it.
                subject.editor.set_cursor(span.start + bytes.len());
            }
            EditorOutcome::Handled | EditorOutcome::Ignored => {}
        }
        if let Some(scope) = self.scope.as_mut() {
            // The selection searched grows or shrinks with what was written.
            if scope.start <= span.start && span.end <= scope.end {
                scope.end = scope.end - span.len() + bytes.len();
            } else {
                self.scope = None;
            }
        }
        self.note = Some((format!("Replaced {n}"), false));
        subject.hay = subject.editor.message().raw().clone();
        self.search(subject, n == 1);
    }

    /// Takes the engine's answer to a find or a replace this bar asked
    /// for. True when the bar or the message changed.
    pub fn on_engine(&mut self, notice: &EngineNotice, subject: &mut Subject<'_>) -> bool {
        let EngineNotice::Find { request, reply } = notice else {
            return false;
        };
        if self
            .pending
            .as_ref()
            .is_some_and(|(id, _, _)| id == request)
        {
            let Some((_, key, jump)) = self.pending.take() else {
                return false;
            };
            // Hits of other bytes or another query: `sync` asks again.
            if key != self.key(subject) {
                return false;
            }
            if let FindReply::Found(found) = reply.as_ref() {
                self.landed(key, found.clone(), jump, subject);
            }
            return true;
        }
        if self.replacing.is_some_and(|(id, _)| id == *request) {
            let Some((_, revision)) = self.replacing.take() else {
                return false;
            };
            if revision != subject.editor.revision() {
                self.note = Some(("the message changed · replace again".to_owned(), true));
                return true;
            }
            if let FindReply::Planned(plan) = reply.as_ref() {
                self.apply(plan.clone(), subject);
            }
            return true;
        }
        false
    }

    /// What the replace row says after its buttons.
    pub fn note(&self) -> Option<(&str, bool)> {
        self.note.as_ref().map(|(t, warn)| (t.as_str(), *warn))
    }
}

/// The bottom bars of a request and its response shown by two plain
/// editors (a host whose panes are not a [`super::Pane`] yet: Traffic,
/// the Log): one [`Find`] each, and the routing every such host needs.
#[derive(Debug, Default)]
pub struct Bars {
    find: [Find; 2],
}

impl Bars {
    /// The bar of one side.
    pub fn get(&self, response: bool) -> &Find {
        &self.find[usize::from(response)]
    }

    /// True while a field of that side's bar has the keys.
    pub fn typing(&self, response: bool) -> bool {
        self.get(response).typing()
    }

    /// One side's message takes the keys from its bar.
    pub fn rest(&mut self, response: bool) {
        self.find[usize::from(response)].rest();
    }

    /// The field with the keys of one side's bar.
    pub fn text_field(&mut self, response: bool) -> Option<crate::ui::roles::field::TextField<'_>> {
        self.find[usize::from(response)].text_field()
    }

    /// Forgets both bars' matches (the host shows another exchange).
    pub fn reset(&mut self) {
        for f in &mut self.find {
            f.reset();
        }
    }

    /// The side `action` is for, if it is a bar's: a press names its
    /// side, a `find.*` command and a menu row go to the focused message
    /// (`focused`: its side), and so does typing while a field of its bar
    /// has the keys.
    pub fn side(&self, action: &Action, focused: Option<bool>) -> Option<bool> {
        match action {
            Action::PaneFind { response, .. } => Some(*response),
            Action::Find(_) | Action::FindPick(_) => focused,
            _ => focused.filter(|r| self.typing(*r)),
        }
    }

    /// Hands `action` to the bar of one side over its `editor`.
    pub fn handle(
        &mut self,
        response: bool,
        action: &Action,
        editor: &mut Editor,
        cx: &mut ToolCx,
    ) -> bool {
        self.find[usize::from(response)].handle(action, &mut Subject::of(editor), cx)
    }

    /// Brings both bars' hits in line with their messages (once per
    /// frame, from the host's layout pass); true when something changed.
    pub fn sync(&mut self, request: &mut Editor, response: Option<&mut Editor>) -> bool {
        let [req, resp] = &mut self.find;
        let mut changed = req.sync(&mut Subject::of(request));
        if let Some(ed) = response {
            changed |= resp.sync(&mut Subject::of(ed));
        }
        changed
    }

    /// Takes the engine's answer to a search one of the bars asked for.
    pub fn on_engine(
        &mut self,
        notice: &EngineNotice,
        request: &mut Editor,
        response: Option<&mut Editor>,
    ) -> bool {
        let [req, resp] = &mut self.find;
        let mut took = req.on_engine(notice, &mut Subject::of(request));
        if let Some(ed) = response {
            took |= resp.on_engine(notice, &mut Subject::of(ed));
        }
        took
    }
}

/// True for the node actions of the bar an agent may run: opening and
/// closing it and stepping through the matches change no byte and send
/// nothing (`read`); everything else of the bar is `never`.
#[cfg(test)]
pub fn agent_readable(name: &str) -> bool {
    matches!(name, "find.open" | "find.next" | "find.prev" | "find.close")
}

/// The pane a bar's presses name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// A request's pane, or the one message of a view.
    Request,
    /// A response's pane.
    Response,
    /// Panel `n` of the Transmuter's panels view.
    Panel(u8),
}

impl From<bool> for Side {
    fn from(response: bool) -> Self {
        if response {
            Self::Response
        } else {
            Self::Request
        }
    }
}

/// The action a press on a control of the bar of the `side` pane runs: the
/// node action's resolution and the hit region's gesture are this one
/// value.
fn press(side: Side, cmd: FindCmd) -> Action {
    use crate::tools::transmuter::actions::{PanelCmd, TransmuterCmd};
    match side {
        Side::Request | Side::Response => Action::PaneFind {
            response: side == Side::Response,
            cmd,
        },
        Side::Panel(panel) => Action::Transmuter(TransmuterCmd::On {
            panel,
            cmd: PanelCmd::Find(cmd),
        }),
    }
}

/// The bar's nodes under the message node `parent`: the `SearchBox` (its
/// value the query, its description the count; its controls as children
/// while it is open) and the size as a `Status`. `focused`: the pane has
/// the focus (a field of the bar then carries `FOCUSED`, see
/// [`Find::typing`]). The query can hold target text (a seeded
/// selection), so it is `Origin::Target`. Replace is `agent = never`;
/// opening the bar and stepping through matches is `read`.
pub fn nodes(
    find: &Find,
    meta: &Meta,
    parent: NodeId,
    focused: bool,
    side: impl Into<Side>,
    editable: bool,
    resolve: &mut Vec<(NodeId, ActionName, Action)>,
) -> Vec<NodeSpec> {
    let side = side.into();
    let id = parent.child(&bar_key());
    let text_ctx = || ContextName::new(Context::TextInput.name());
    let mut offer = |node: NodeSpec, at: NodeId, cmd: FindCmd, kind: ActionKind| -> NodeSpec {
        let (name, title) = cmd.meta();
        resolve.push((at, ActionName::new(name), press(side, cmd)));
        let agent = match cmd {
            FindCmd::Open | FindCmd::Close | FindCmd::Next | FindCmd::Prev => AgentExposure::Read,
            _ => AgentExposure::Never,
        };
        node.action(NodeAction::new(name, title, kind).agent(agent))
    };
    let mut bar = NodeSpec::new(bar_key(), Role::SearchBox, TreeText::hexe("Find"))
        .state(NodeState::FOCUSABLE)
        .context(text_ctx());
    if !find.query().is_empty() {
        bar = bar.value(TreeText::target(find.query()));
    }
    let (count, problem) = find.count();
    if !count.is_empty() {
        bar = bar.description(TreeText::hexe(count));
    }
    if problem && find.error.is_some() {
        bar = bar.state(NodeState::INVALID);
    }
    bar = bar.state(if find.open() {
        NodeState::EXPANDED
    } else {
        NodeState::COLLAPSED
    });
    if focused && find.focus() == Some(Slot::Query) {
        bar = bar.state(NodeState::FOCUSED);
    }
    if find.pending.is_some() || find.replacing.is_some() {
        bar = bar.state(NodeState::BUSY);
    }
    bar = offer(bar, id, FindCmd::Open, ActionKind::Primary);
    bar = offer(bar, id, FindCmd::Next, ActionKind::Navigation);
    bar = offer(bar, id, FindCmd::Prev, ActionKind::Navigation);
    bar = offer(bar, id, FindCmd::Mode, ActionKind::Secondary);
    bar = offer(bar, id, FindCmd::Case, ActionKind::Secondary);
    bar = offer(bar, id, FindCmd::Selection, ActionKind::Secondary);
    if editable {
        bar = offer(bar, id, FindCmd::ReplaceField, ActionKind::Secondary);
        bar = offer(bar, id, FindCmd::Replace, ActionKind::Secondary);
        bar = offer(bar, id, FindCmd::ReplaceAll, ActionKind::Secondary);
        bar = offer(bar, id, FindCmd::Recipe, ActionKind::Secondary);
    }
    bar = offer(bar, id, FindCmd::Close, ActionKind::Secondary);
    if find.open() {
        let slot = NodeKey::slot;
        let mut control = |key: &'static str, role: Role, label: &'static str, cmd: FindCmd| {
            let node = NodeSpec::new(slot(key), role, TreeText::hexe(label));
            offer(node, id.child(&slot(key)), cmd, ActionKind::Primary)
        };
        let on = |node: NodeSpec, on: bool| {
            if on {
                node.state(NodeState::SELECTED)
            } else {
                node
            }
        };
        bar = bar
            .child(
                control("mode", Role::ComboBox, "Mode", FindCmd::Mode)
                    .value(TreeText::hexe(find.mode.long_title())),
            )
            .child(control(
                "prev",
                Role::Button,
                "Previous match",
                FindCmd::Prev,
            ))
            .child(control("next", Role::Button, "Next match", FindCmd::Next))
            .child(on(
                control("case", Role::CheckBox, "Match case", FindCmd::Case),
                find.case,
            ))
            .child(on(
                control(
                    "selection",
                    Role::CheckBox,
                    "Selection only",
                    FindCmd::Selection,
                ),
                find.scope.is_some(),
            ));
        if editable {
            let mut with = if find.mode == Mode::Recipe {
                let mut n = control("with", Role::ComboBox, "Recipe", FindCmd::Recipe)
                    .state(NodeState::FOCUSABLE);
                if let Some(name) = &find.recipe {
                    // A file name of the recipe library: not HEXE's text.
                    n = n.value(TreeText::target(name.clone()));
                }
                n
            } else {
                let mut n = control(
                    "with",
                    Role::TextInput,
                    "Replace with",
                    FindCmd::ReplaceField,
                )
                .state(NodeState::FOCUSABLE)
                .context(text_ctx());
                if !find.replace.text().is_empty() {
                    n = n.value(TreeText::target(find.replace.text()));
                }
                n
            };
            if focused && find.focus() == Some(Slot::Replace) {
                with = with.state(NodeState::FOCUSED).context(text_ctx());
            }
            if let Some((note, warn)) = find.note() {
                with = with.description(TreeText::hexe(note));
                if warn {
                    with = with.state(NodeState::INVALID);
                }
            }
            bar = bar
                .child(with)
                .child(control(
                    "replace",
                    Role::Button,
                    "Replace",
                    FindCmd::Replace,
                ))
                .child(control(
                    "replace-all",
                    Role::Button,
                    "Replace all",
                    FindCmd::ReplaceAll,
                ));
        }
    }
    let size = NodeSpec::new(size_key(), Role::Status, TreeText::hexe("Size"))
        .value(TreeText::hexe(meta.text()));
    vec![bar, size]
}

/// The mode chip's cells (` Regex  ▾ `).
const CHIP: u16 = 10;
/// Narrowest find field.
const FIELD_MIN: u16 = 8;
/// Widest find field.
const FIELD_MAX: u16 = 40;

/// Draws into one row of the bar, left to right, and records each
/// control as its node.
struct Pen<'a, 'f> {
    frame: &'a mut Frame<'f>,
    hits: &'a mut HitMap,
    theme: &'a Theme,
    bar: NodeId,
    side: Side,
    x: u16,
    y: u16,
    end: u16,
}

impl Pen<'_, '_> {
    fn room(&self) -> u16 {
        self.end.saturating_sub(self.x)
    }

    fn put(&mut self, text: &str, style: Style) -> Rect {
        let w = width(text).min(self.room());
        let r = Rect::new(self.x, self.y, w, 1);
        if w > 0 {
            self.frame.render_widget(
                Paragraph::new(Line::from(Text::styled(text.to_owned(), style))),
                r,
            );
        }
        self.x = self.x.saturating_add(w);
        r
    }

    /// A control: its text, placed as node `key` of the bar, pressed as
    /// `cmd`.
    fn control(&mut self, key: &'static str, text: &str, style: Style, cmd: FindCmd) {
        let r = self.put(text, style);
        self.place(key, r, cmd);
    }

    fn place(&mut self, key: &'static str, r: Rect, cmd: FindCmd) {
        let id = if key.is_empty() {
            self.bar
        } else {
            self.bar.child(&NodeKey::slot(key))
        };
        self.hits.place_node(
            r,
            id,
            Part::Body,
            Some(HitTarget::Button(Box::new(press(self.side, cmd)))),
        );
    }

    /// A text field `cells` wide after `prompt`: the input (its selection
    /// and, while `focused`, the terminal caret), or `hint` while it is
    /// empty and has no keys.
    #[allow(clippy::too_many_arguments)] // one widget, all of it its look
    fn field(
        &mut self,
        key: &'static str,
        prompt: &str,
        input: &LineInput,
        hint: &str,
        cells: u16,
        focused: bool,
        cmd: FindCmd,
    ) {
        let theme = self.theme;
        let start = self.x;
        let lead = if focused {
            theme.accented().add_modifier(Modifier::BOLD)
        } else {
            theme.muted()
        };
        self.put(prompt, lead);
        let cells = cells.min(self.room());
        let base = Style::default()
            .fg(theme.text)
            .add_modifier(Modifier::UNDERLINED);
        let rect = Rect::new(self.x, self.y, cells, 1);
        self.frame.render_widget(Block::default().style(base), rect);
        if input.text().is_empty() && !focused {
            self.frame.render_widget(
                Paragraph::new(Line::from(Text::styled(
                    ellipsize(hint, cells),
                    theme.muted().add_modifier(Modifier::UNDERLINED),
                ))),
                rect,
            );
        } else {
            let (spans, caret) = crate::line_input::spans(input, cells, base, theme);
            self.frame
                .render_widget(Paragraph::new(Line::from(spans)), rect);
            if focused {
                self.frame
                    .set_cursor_position((self.x.saturating_add(caret), self.y));
            }
        }
        self.x = self.x.saturating_add(cells);
        let whole = Rect::new(start, self.y, self.x.saturating_sub(start), 1);
        self.place(key, whole, cmd);
    }
}

/// A switch's style: lit (bold, underlined: the non-colour cue) or muted.
fn switch(theme: &Theme, on: bool) -> Style {
    if on {
        theme
            .accented()
            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
    } else {
        theme.muted()
    }
}

/// What [`draw`] needs to know of the pane beyond the bar's state.
#[derive(Debug, Clone, Copy)]
pub struct Look {
    /// The size and time.
    pub meta: Meta,
    /// The message can be edited: the bar has a replace row.
    pub editable: bool,
    /// The pane its presses name.
    pub side: Side,
    /// The pane has the focus (the field with the keys shows the caret).
    pub focused: bool,
    /// The current match lies past what the viewer shows.
    pub past_view: bool,
}

/// Draws the bar of message node `node` on the last [`Find::rows`] rows
/// of `rect` (the pane's content) and returns the rows above it, for the
/// message. Every control is placed as its node of [`nodes`]. A pane too
/// low for a message row above the bar gets no bar.
pub fn draw(
    find: &Find,
    node: NodeId,
    look: &Look,
    rect: Rect,
    frame: &mut Frame,
    hits: &mut HitMap,
    theme: &Theme,
) -> Rect {
    let rows = find.rows(look.editable);
    if rect.height <= rows || rect.width < 12 {
        return rect;
    }
    let above = Rect {
        height: rect.height - rows,
        ..rect
    };
    let bar = Rect {
        y: above.bottom(),
        height: rows,
        ..rect
    };
    frame.render_widget(Block::default().style(theme.base()), bar);
    let muted = theme.muted();
    let text = Style::default().fg(theme.text);
    let warn = Style::default().fg(theme.warn);
    let meta = look.meta.text();
    let id = node.child(&bar_key());
    let mut pen = Pen {
        frame,
        hits,
        theme,
        bar: id,
        side: look.side,
        x: bar.x.saturating_add(1),
        y: bar.y,
        end: bar.right(),
    };
    if !find.open() {
        // Closed: size and time, and where to click.
        let r = pen.put(&meta, muted);
        pen.hits.place(r, node.child(&size_key()), Part::Body);
        pen.put(" │ ", Style::default().fg(theme.border));
        let start = pen.x;
        pen.put("/ find", muted);
        let w = 20.min(pen.end.saturating_sub(start));
        pen.place("", Rect::new(start, bar.y, w, 1), FindCmd::Open);
        return above;
    }
    // Row 1: the mode chip, the find field, the count, previous / next,
    // the switches; the size at the right end. What does not fit gives
    // way whole: the size, then the switches.
    let chip = format!(" {:<6} ▾ ", find.mode.title());
    pen.control("mode", &chip, theme.button(false, true), FindCmd::Mode);
    pen.put(" ", muted);
    let (mut count, problem) = find.count();
    if look.past_view && !problem {
        count.push_str(" past the view");
    }
    let count_w = (width(&count) + 1).clamp(6, 34);
    let nav_w = 5;
    let switches_w = 4 + 5;
    let meta_w = width(&meta) + 2;
    let room = pen.room().saturating_sub(2);
    let need = FIELD_MIN + count_w + nav_w;
    let with_switches = room >= need + switches_w;
    let with_meta = with_switches && room >= need + switches_w + meta_w;
    let cells = room
        .saturating_sub(
            count_w
                + nav_w
                + if with_switches { switches_w } else { 0 }
                + if with_meta { meta_w } else { 0 },
        )
        .clamp(FIELD_MIN.min(room), FIELD_MAX);
    pen.field(
        "",
        "/ ",
        &find.query,
        "find",
        cells,
        look.focused && find.focus() == Some(Slot::Query),
        FindCmd::Open,
    );
    let shown = ellipsize(&count, count_w.saturating_sub(1));
    pen.put(&format!(" {shown}"), if problem { warn } else { muted });
    pen.control("prev", " ‹", text, FindCmd::Prev);
    pen.control("next", " › ", text, FindCmd::Next);
    if with_switches {
        pen.control("case", " Aa ", switch(theme, find.case), FindCmd::Case);
        pen.control(
            "selection",
            " sel ",
            switch(theme, find.scope.is_some()),
            FindCmd::Selection,
        );
    }
    if with_meta && pen.room() > width(&meta) {
        pen.x = pen.end.saturating_sub(width(&meta) + 1).max(pen.x);
        let r = pen.put(&meta, muted);
        pen.hits.place(r, node.child(&size_key()), Part::Body);
    }
    if rows < 2 {
        return above;
    }
    // Row 2: the replace field (the recipe in recipe mode), Replace, All,
    // then what the last replace did.
    pen.x = bar.x.saturating_add(1);
    pen.y = bar.y.saturating_add(1);
    let focused = look.focused && find.focus() == Some(Slot::Replace);
    if find.mode == Mode::Recipe {
        // What the recipe runs on, where the chip's column is free.
        pen.put(
            &format!("{:<w$} ", "each match", w = usize::from(CHIP)),
            muted,
        );
        let lead = if focused {
            theme.accented().add_modifier(Modifier::BOLD)
        } else {
            muted
        };
        let start = pen.x;
        pen.put("→ ", lead);
        let name = match &find.recipe {
            Some(name) => ellipsize(name, cells.saturating_sub(2)),
            None => ellipsize("pick a recipe", cells.saturating_sub(2)),
        };
        let style = if find.recipe.is_some() { text } else { muted };
        pen.put(&name, style.add_modifier(Modifier::UNDERLINED));
        pen.put(" ▾", text);
        let pad = (start + 2 + cells).saturating_sub(pen.x).min(pen.room());
        pen.put(&" ".repeat(usize::from(pad)), muted);
        if focused {
            pen.frame.set_cursor_position((start + 2, pen.y));
        }
        let r = Rect::new(start, pen.y, pen.x.saturating_sub(start), 1);
        pen.place("with", r, FindCmd::Recipe);
    } else {
        pen.put(&" ".repeat(usize::from(CHIP) + 1), muted);
        let hint = match find.mode {
            Mode::Regex => "replace with (${1} is a group)",
            Mode::Escape => "replace with (\\r\\n \\xNN)",
            _ => "replace with",
        };
        pen.field(
            "with",
            "→ ",
            &find.replace,
            hint,
            cells,
            focused,
            FindCmd::ReplaceField,
        );
    }
    pen.put(" ", muted);
    pen.control("replace", " Replace ", text, FindCmd::Replace);
    pen.control("replace-all", " All ", text, FindCmd::ReplaceAll);
    if let Some((note, problem)) = find.note() {
        let shown = ellipsize(note, pen.room().saturating_sub(2));
        pen.put(&format!(" {shown}"), if problem { warn } else { muted });
    }
    above
}
