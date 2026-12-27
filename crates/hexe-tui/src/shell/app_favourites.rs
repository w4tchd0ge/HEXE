//! The Transmuter's favourite operations, app side
//! (`docs/ux/transmuter-recipe.md` §2.2): the view has already changed its
//! list; this saves it as `[transmutations] favourites` through the J5
//! queue and says what changed. A tutorial chapter, the Settings preview
//! and the example project keep it for the session (as the layouts do).

use super::AppState;
use crate::config::edit::{EditValue, KeyEdit, SaveError, Saved, SettingsEdit};
use crate::engine::RequestId;
use crate::toast::ToastLevel;

impl AppState {
    /// Saves `list` (operation ids) and toasts `said`.
    pub(super) fn save_favourites(&mut self, list: &[String], said: &str) {
        self.dirty = true;
        let session = self.previewing() || self.tutorial.running() || self.in_example();
        let target = match (&self.config, &self.engine) {
            (Some(c), Some(e)) if !session && !c.dir.as_os_str().is_empty() => {
                Some((c.dir.clone(), e.clone()))
            }
            _ => None,
        };
        let Some((dir, engine)) = target else {
            self.toast(format!("{said} · this session"), ToastLevel::Info);
            return;
        };
        self.toast(said.to_owned(), ToastLevel::Info);
        let value = toml::Value::Array(list.iter().cloned().map(toml::Value::String).collect());
        let edit = KeyEdit::set(
            &["transmutations"],
            "favourites",
            EditValue::Raw(value.to_string()),
        );
        let mut edit = SettingsEdit::new(edit, None);
        // Whatever the file holds there becomes the list on screen.
        edit.force = true;
        self.favourites_write = Some(engine.save_settings(dir, edit));
    }

    /// The write's answer: a quiet reload on success, a toast when it
    /// failed (the list holds for this session).
    pub(crate) fn favourites_saved(
        &mut self,
        request: RequestId,
        result: &Result<Saved, SaveError>,
    ) {
        if self.favourites_write != Some(request) {
            return;
        }
        self.favourites_write = None;
        match result {
            Ok(_) => {
                if let (Some(e), Some(config)) = (&self.engine, &self.config) {
                    e.reload_config(config.dir.clone());
                }
            }
            Err(SaveError::Superseded) => {}
            Err(err) => {
                tracing::warn!(reason = %err.reason(), "[transmutations] favourites not saved");
                self.toast("Favourites not saved · this session", ToastLevel::Warn);
            }
        }
    }
}
