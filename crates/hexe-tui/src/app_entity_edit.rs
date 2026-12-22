//! The tag and note dialogs, app side (EG5b, spec `docs/ux/entity-graph.md`
//! P5b): opening one on what is selected (or on the entity a card row or
//! the Graph view names), feeding it actions, sending its changes to the
//! engine and folding the answers in. A child of the app module so it
//! reaches the app's private state.
//!
//! The UI thread never takes the world lock: every read and write is an
//! `EngineHandle::graph()` call answered by an `EngineNotice::Entity`.

use hexe_core::graph::view::{ref_may_edit, EntityRef};

use super::{AppState, Overlay};
use crate::action::Action;
use crate::engine::graph::EntityReply;
use crate::engine::RequestId;
use crate::entity_edit::{EditDialog, GraphEditCmd, Outcome, Send, Step, Waiting};
use crate::toast::ToastLevel;

/// Toast when nothing editable is selected.
pub(crate) const NOTHING_TO_TAG: &str = "Nothing to tag here · select a host or endpoint";
/// Toast for a selection that takes no tags.
pub(crate) const CANT_TAG: &str = "Can't tag this · not a host, service, endpoint or param";
/// Toast when no project is open (the graph needs its history).
pub(crate) const NO_PROJECT: &str = "Tags and notes need an open project";
/// The `Edit` menu rows' short reason for the same.
pub(crate) const NO_PROJECT_SHORT: &str = "needs a project";

impl AppState {
    /// Opens the `cmd` dialog on `entity`, else on what the active tool
    /// names ([`crate::tools::Sources::edit_entity`]).
    pub(crate) fn open_entity_edit(&mut self, cmd: GraphEditCmd, entity: Option<EntityRef>) {
        let entity = entity.or_else(|| {
            self.active_tool()
                .and_then(|t| crate::tools::sources_of(t).edit_entity())
        });
        let Some(entity) = entity else {
            self.toast(NOTHING_TO_TAG, ToastLevel::Info);
            return;
        };
        if !ref_may_edit(&entity) {
            self.toast(CANT_TAG, ToastLevel::Info);
            return;
        }
        let Some(engine) = self.engine.clone().filter(|e| e.graph().available()) else {
            self.toast(NO_PROJECT, ToastLevel::Info);
            return;
        };
        let mut dialog = EditDialog::new(cmd, entity.clone());
        // QA-EG5b-1: the dialog opens only on a part it can save; a kept
        // row is refused with the reason (a toast).
        let part = match cmd.kind() {
            crate::entity_edit::EditKind::Tags => hexe_core::graph::view::EditPart::Tags,
            crate::entity_edit::EditKind::Note => hexe_core::graph::view::EditPart::Note,
        };
        let request = engine.graph().entity_edit_open(entity, part);
        dialog.waiting = Some((request, Waiting::Load));
        self.overlay = Some(Overlay::EntityEdit(Box::new(dialog)));
        self.dirty = true;
    }

    /// An action while a dialog is open, then whatever it left to run (a
    /// multi-line paste's lines, CQ-12).
    pub(crate) fn entity_edit_action(&mut self, action: &Action) {
        self.entity_edit_one(action);
        self.entity_edit_replay();
    }

    /// One action for the open dialog.
    fn entity_edit_one(&mut self, action: &Action) {
        // QA-EG5b-6: a click in the note's text places the caret there.
        if let (Action::Click(at), Some(screen), Some(Overlay::EntityEdit(d))) =
            (action, self.overlay_screen(), &self.overlay)
        {
            if d.waiting.is_none() {
                if let Some((w, row, col)) =
                    crate::ui::entity_edit::note_click(self, d, screen, at.column, at.row)
                {
                    if let Some(Overlay::EntityEdit(d)) = &mut self.overlay {
                        d.place_note(w, row, col);
                    }
                    self.dirty = true;
                    return;
                }
            }
        }
        let Some(Overlay::EntityEdit(d)) = &mut self.overlay else {
            return;
        };
        let outcome = d.handle(action);
        self.entity_edit_outcome(outcome);
    }

    /// Runs what the dialog asked for.
    fn entity_edit_outcome(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Edited => {}
            Outcome::Close => {
                // QA-CQ3-T3: closing over input that still waited (the
                // second `Esc`) is never silent.
                let lost = match &self.overlay {
                    Some(Overlay::EntityEdit(d)) if d.waiting.is_some() => d.unsaved(),
                    _ => 0,
                };
                self.overlay = None;
                if lost > 0 {
                    self.toast(
                        format!("Closed · {lost} typed keys not saved"),
                        ToastLevel::Warn,
                    );
                }
            }
            Outcome::Send(send) => self.entity_edit_send(send),
        }
        self.dirty = true;
    }

    /// Sends a dialog's change to the engine; the dialog waits.
    fn entity_edit_send(&mut self, send: Send) {
        let Some(engine) = self.engine.clone() else {
            if let Some(Overlay::EntityEdit(d)) = &mut self.overlay {
                d.failed("hexe is still starting");
            }
            return;
        };
        let Some(Overlay::EntityEdit(d)) = &mut self.overlay else {
            return;
        };
        let g = engine.graph();
        let entity = d.entity.clone();
        let (request, waiting) = match send {
            Send::TagAdd(t) => (g.entity_tag_add(entity, t.clone()), Waiting::Add(t)),
            Send::TagRemove(t) => (g.entity_tag_remove(entity, t.clone()), Waiting::Remove(t)),
            Send::NoteSet(text) => (g.entity_note_set(entity, text), Waiting::Save),
        };
        d.waiting = Some((request, waiting));
    }

    /// The engine answered a dialog's request: the state lands, a saved
    /// note closes its dialog, a refusal or failure shows its reason (a
    /// failed load closes the dialog with a toast).
    pub(crate) fn entity_edit_landed(
        &mut self,
        request: RequestId,
        result: &Result<EntityReply, String>,
    ) {
        let Some(Overlay::EntityEdit(d)) = &mut self.overlay else {
            return;
        };
        let Some((want, waiting)) = d.waiting.clone() else {
            return;
        };
        if want != request {
            return;
        }
        self.dirty = true;
        match result {
            Ok(EntityReply::Edited { state, .. }) => {
                d.landed(state);
                if waiting == Waiting::Save {
                    // The note is saved and its dialog closes; keys typed
                    // after Save had nowhere to go, and that is said.
                    let lost = d.unsaved();
                    self.overlay = None;
                    if lost > 0 {
                        self.toast(
                            format!("Note saved · {lost} keys typed after Save were lost"),
                            ToastLevel::Warn,
                        );
                    }
                } else {
                    self.entity_edit_replay();
                }
            }
            Ok(_) => d.failed("unexpected answer"),
            Err(why) => match waiting {
                Waiting::Load => {
                    let why = crate::ui::escape::escaped_text(why);
                    self.overlay = None;
                    self.toast(why, ToastLevel::Info);
                }
                Waiting::Save => {
                    let why = crate::ui::escape::escaped_text(why);
                    d.failed(&why);
                    self.toast(format!("Could not save the note · {why}"), ToastLevel::Warn);
                }
                Waiting::Add(_) | Waiting::Remove(_) => {
                    let why = crate::ui::escape::escaped_text(why);
                    d.failed(&why);
                }
            },
        }
    }

    /// Runs the pasted lines and the keys typed while the dialog waited
    /// (QA-EG5b-5, CQ-12), in order, until one of them sends a request
    /// again (the rest wait for that answer). Ends: every step takes one
    /// line or one key off the dialog, and only a paste adds any (its own
    /// lines, once).
    fn entity_edit_replay(&mut self) {
        loop {
            let Some(Overlay::EntityEdit(d)) = &mut self.overlay else {
                return;
            };
            match d.next_step() {
                None => return,
                Some(Step::Outcome(outcome)) => self.entity_edit_outcome(outcome),
                Some(Step::Action(action)) => self.entity_edit_one(&action),
            }
        }
    }
}

#[cfg(test)]
#[path = "app_entity_edit_tests.rs"]
mod tests;
