//! Tags, app side (TAGS, `docs/ux/proxy-history.md` §20): opening the tags
//! dialog on what is selected, the list of the project's tags, renaming and
//! deleting one everywhere, and folding the engine's answers in. A child of
//! the app module so it reaches the app's private state.

use std::sync::Arc;

use super::{AppState, Overlay};
use crate::action::Action;
use crate::engine::tags::{TagReply, TagUse};
use crate::engine::RequestId;
use crate::entity_edit::{EditDialog, EditKind, Focus, GraphEditCmd, Subject, Waiting};
use crate::menu::{Entry, Item, Submenu};
use crate::tags::{TagCmd, TagTarget};
use crate::toast::ToastLevel;
use crate::tools::{AppRequest, ToolCx, ToolId};

/// Toast when nothing that takes a tag is selected.
const NOTHING: &str = "Nothing to tag here · select a request first";
/// Toast for the list of a project without tags.
const NO_TAGS: &str = "No tags yet · tag a request first";
/// Toast while the engine starts.
const STARTING: &str = "hexe is still starting";

/// What the app knows of the project's tags.
#[derive(Debug, Default)]
pub(crate) struct TagState {
    /// The names, most recently used first, as last read: a dialog opens
    /// with them and corrects itself when the fresh list lands.
    names: Vec<String>,
    /// The read in flight; true: it opens the list menu.
    asked: Option<(RequestId, bool)>,
}

impl AppState {
    /// Runs a tag action, wherever it came from.
    pub(crate) fn tag_command(&mut self, cmd: &TagCmd) {
        match cmd {
            TagCmd::Edit => self.open_tags(),
            TagCmd::List => self.ask_tag_names(true),
            TagCmd::Rename(name) => self.open_tag_name(name.as_deref(), false),
            TagCmd::Delete(name) => self.open_tag_name(name.as_deref(), true),
            TagCmd::Show(name) => {
                let term = format!("tag:{}", hexe_core::history::filter_lang::value_word(name));
                self.run_requests(vec![AppRequest::ShowLoggerFilter(term)], 0);
            }
            TagCmd::Pick(_) => {
                self.run_in_active(&Action::Tag(cmd.clone()));
            }
        }
    }

    /// The tags dialog on the shown tool's selection: its requests, else
    /// its entity (the Map's own way in, so one key works everywhere).
    fn open_tags(&mut self) {
        let tool = self.active_tool().map(crate::tools::sources_of);
        let target = tool.as_ref().and_then(|t| t.tag_target());
        let entity = tool.as_ref().and_then(|t| t.edit_entity());
        let why = tool.and_then(|t| t.no_tag_target());
        match (target, why, entity) {
            (Some(target), ..) => self.open_tags_on(target, false),
            (None, Some(why), _) => self.toast(why, ToastLevel::Info),
            (None, None, Some(entity)) => {
                self.open_entity_edit(GraphEditCmd::TagAdd, Some(entity));
            }
            (None, None, None) => self.toast(NOTHING, ToastLevel::Info),
        }
    }

    /// The dialog on `target`; `list`: the keys start on its tags (to remove
    /// one), not in the field.
    pub(crate) fn open_tags_on(&mut self, target: TagTarget, list: bool) {
        let Some(engine) = self.engine.clone() else {
            self.toast(STARTING, ToastLevel::Info);
            return;
        };
        let mut dialog = EditDialog::for_rows(target.clone());
        if list {
            dialog.focus = Focus::List;
        }
        dialog.waiting = Some((engine.row_tags(target.ids), Waiting::Load));
        self.overlay = Some(Overlay::EntityEdit(Box::new(dialog)));
        self.offer_tag_names();
    }

    /// The note window on one row, which has `note` now.
    pub(crate) fn open_row_note(&mut self, target: TagTarget, note: &str) {
        let dialog = EditDialog::for_row_note(target, note);
        self.overlay = Some(Overlay::EntityEdit(Box::new(dialog)));
        self.dirty = true;
    }

    /// Gives the open dialog the names known and asks for them afresh.
    pub(crate) fn offer_tag_names(&mut self) {
        if let Some(Overlay::EntityEdit(d)) = &mut self.overlay {
            d.suggest.names.clone_from(&self.tags.names);
        }
        self.ask_tag_names(false);
        self.dirty = true;
    }

    fn ask_tag_names(&mut self, menu: bool) {
        match &self.engine {
            Some(engine) => self.tags.asked = Some((engine.tag_names(), menu)),
            None if menu => self.toast(STARTING, ToastLevel::Info),
            None => {}
        }
    }

    /// The dialog on one tag; without a name the one the list is filtered
    /// by, else the list of tags to pick it from.
    fn open_tag_name(&mut self, name: Option<&str>, delete: bool) {
        let name = name.map(str::to_owned).or_else(|| {
            let tool = self.active_tool()?;
            crate::tools::sources_of(tool).filter_tag()
        });
        let Some(name) = name else {
            self.ask_tag_names(true);
            return;
        };
        self.overlay = Some(Overlay::EntityEdit(Box::new(EditDialog::for_name(
            &name, delete,
        ))));
        self.offer_tag_names();
    }

    /// The engine answered a tag call.
    pub(crate) fn tags_landed(&mut self, request: RequestId, result: &Result<TagReply, String>) {
        if let Some((_, menu)) = self.tags.asked.filter(|(r, _)| *r == request) {
            self.tags.asked = None;
            match result {
                Ok(TagReply::Names(names)) => self.tag_names_landed(names, menu),
                Err(why) if menu => {
                    self.toast(crate::ui::escape::escaped_text(why), ToastLevel::Warn);
                }
                _ => {}
            }
            return;
        }
        if let Ok(TagReply::Retagged { from, to, .. }) = result {
            // A Recast tab opened from a tagged request tags its casts.
            self.tell_recast(&AppRequest::Retagged {
                from: from.clone(),
                to: to.clone(),
            });
        }
        self.tag_edit_landed(request, result);
    }

    /// Hands Recast `change` (its tabs' tags).
    pub(crate) fn tell_recast(&mut self, change: &AppRequest) {
        let mut cx = ToolCx::at(self.engine.clone(), self.now());
        if let Some(t) = self.tools.get_mut(ToolId::Recast.index()) {
            t.receive(change, &mut cx);
        }
        self.run_requests(cx.take_requests(), 0);
    }

    fn tag_names_landed(&mut self, names: &[TagUse], menu: bool) {
        self.tags.names = names.iter().map(|t| t.name.clone()).collect();
        if let Some(Overlay::EntityEdit(d)) = &mut self.overlay {
            d.suggest.names.clone_from(&self.tags.names);
        }
        self.dirty = true;
        if !menu || self.overlay.is_some() {
            return;
        }
        if names.is_empty() {
            self.toast(NO_TAGS, ToastLevel::Info);
            return;
        }
        self.open_rows_menu(list_menu(names));
    }

    /// The answer to the open dialog's own request.
    fn tag_edit_landed(&mut self, request: RequestId, result: &Result<TagReply, String>) {
        let waits = match &self.overlay {
            Some(Overlay::EntityEdit(d)) => d.waiting.as_ref().filter(|(r, _)| *r == request),
            _ => None,
        };
        let load = waits.is_some_and(|(_, w)| *w == Waiting::Load);
        let (true, Some(Overlay::EntityEdit(d))) = (waits.is_some(), &mut self.overlay) else {
            // Its window was closed meanwhile: what was not saved is said.
            if let Err(why) = result {
                let why = crate::ui::escape::escaped_text(why);
                self.toast(format!("Not saved · {why}"), ToastLevel::Warn);
            }
            return;
        };
        self.dirty = true;
        match result {
            Ok(TagReply::Rows(rows)) if rows.is_empty() => {
                self.overlay = None;
                self.toast("That request is gone · nothing tagged", ToastLevel::Info);
            }
            Ok(TagReply::Rows(rows)) => {
                d.rows_landed(rows);
                self.entity_edit_replay();
                self.leave_tags();
            }
            Ok(TagReply::Retagged {
                from,
                to,
                rows,
                entities,
            }) => {
                let said = retagged(from, to.as_deref(), *rows, *entities);
                self.overlay = None;
                self.toast(said, ToastLevel::Success);
            }
            Ok(TagReply::Noted { .. }) => {
                let lost = d.unsaved();
                self.overlay = None;
                if lost > 0 {
                    self.toast(note_keys_lost(lost), ToastLevel::Warn);
                }
            }
            Ok(TagReply::Names(_)) => {}
            Err(why) => {
                let why = crate::ui::escape::escaped_text(why);
                if d.kind == EditKind::Note {
                    d.failed(&why);
                    self.toast(format!("Could not save the note · {why}"), ToastLevel::Warn);
                } else if load {
                    self.overlay = None;
                    self.toast(why, ToastLevel::Info);
                } else {
                    d.failed(&why);
                }
            }
        }
    }

    /// Closes the tags dialog once its last tag is saved, and says so.
    pub(crate) fn leave_tags(&mut self) {
        let Some(Overlay::EntityEdit(d)) = &self.overlay else {
            return;
        };
        if !d.done() {
            return;
        }
        let what = match &d.subject {
            Subject::Rows(t) if t.ids.len() > 1 => format!("Tagged {} requests", t.ids.len()),
            _ => "Tagged".to_owned(),
        };
        let mut tags = d.added.clone();
        if tags.len() > 1 {
            // The last one typed is the one to read.
            tags.reverse();
        }
        let said = format!("{what} {}", crate::tags::brief(&tags, 28));
        if let (Subject::Rows(t), Some(tag)) = (&d.subject, d.added.last()) {
            let now = self.now();
            self.eyecandy.tagged = Some((t.ids.clone(), tag.clone(), now));
        }
        self.overlay = None;
        self.dirty = true;
        self.toast(said, ToastLevel::Success);
    }
}

/// Keys typed after Save went nowhere: the saved note's window closed.
pub(crate) fn note_keys_lost(n: usize) -> String {
    format!("Note saved · {n} keys typed after Save were lost")
}

/// `Renamed to #pdf generator · 12 requests, 2 on the Map`.
fn retagged(from: &str, to: Option<&str>, rows: usize, entities: usize) -> String {
    let what = match to {
        Some(to) => format!("Renamed to {}", crate::tags::brief(&[to.to_owned()], 20)),
        None => format!("Deleted {}", crate::tags::brief(&[from.to_owned()], 20)),
    };
    let requests = match rows {
        1 => "1 request".to_owned(),
        n => format!("{n} requests"),
    };
    match entities {
        0 => format!("{what} · {requests}"),
        n => format!("{what} · {requests}, {n} on the Map"),
    }
}

/// Every tag with what carries it; each opens to show, rename and delete.
fn list_menu(names: &[TagUse]) -> Vec<Entry> {
    let mut v = vec![Entry::Header("Tags of this project".to_owned())];
    v.extend(names.iter().map(|t| {
        let name: Arc<str> = t.name.as_str().into();
        let label = crate::ui::ellipsize(&crate::ui::escape::escaped_text(&t.name), 40);
        let note = match (t.rows, t.entities) {
            (r, 0) => r.to_string(),
            (0, e) => format!("{e} on the Map"),
            (r, e) => format!("{r} · {e} on the Map"),
        };
        Entry::Submenu(
            Submenu::new(
                label.trim_end().to_owned(),
                vec![
                    Item::new(Action::Tag(TagCmd::Show(Arc::clone(&name))))
                        .label("Show in Traffic")
                        .enabled_if(t.rows > 0, "no request")
                        .into(),
                    Item::new(Action::Tag(TagCmd::Rename(Some(Arc::clone(&name)))))
                        .label("Rename…")
                        .into(),
                    Item::new(Action::Tag(TagCmd::Delete(Some(name))))
                        .label("Delete…")
                        .into(),
                ],
            )
            .note(note),
        )
    }));
    v
}

#[cfg(test)]
#[path = "app_tags_tests.rs"]
mod tests;
