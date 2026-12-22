//! The app's part of `[proxy] intercept_update_content_length` (user
//! request 2026-12-15): `proxy.intercept_update_content_length` flips the
//! engine's update of an edited held message's `Content-Length` on
//! forward at once, says so, and saves the setting through the J5 queue;
//! the reload that follows agrees (Settings › Proxy shows the same row).
//! A tutorial chapter, the Settings preview and the example project keep
//! it for the session.

use super::AppState;
use crate::config::edit::{EditValue, KeyEdit, SaveError, Saved, SettingsEdit};
use crate::engine::RequestId;
use crate::toast::ToastLevel;

/// The toast after the toggle (`on` is the new state).
pub(crate) fn toggled_text(on: bool, session: bool) -> String {
    let state = if on { "on" } else { "off" };
    if session {
        format!("Content-Length on forward: {state} · this session")
    } else {
        format!("Content-Length on forward: {state}")
    }
}

impl AppState {
    /// `proxy.intercept_update_content_length`: flips the update, applied
    /// at once, then saved. Returns the new state (`None` while the engine
    /// starts: nothing to flip yet).
    pub(super) fn toggle_intercept_length(&mut self) -> Option<bool> {
        let Some(engine) = self.engine.clone() else {
            self.toast("The proxy is still starting", ToastLevel::Info);
            return None;
        };
        let on = !engine.intercept().updates_content_length();
        engine.intercept().set_update_content_length(on);
        self.dirty = true;
        let session = self.previewing() || self.tutorial.running() || self.in_example();
        let dir = match &self.config {
            Some(c) if !session && !c.dir.as_os_str().is_empty() => Some(c.dir.clone()),
            _ => None,
        };
        let Some(dir) = dir else {
            self.toast(toggled_text(on, true), ToastLevel::Info);
            return Some(on);
        };
        self.toast(toggled_text(on, false), ToastLevel::Info);
        let edit = KeyEdit::set(
            &["proxy"],
            "intercept_update_content_length",
            EditValue::Bool(on),
        );
        let mut edit = SettingsEdit::new(edit, None);
        // Whatever the file holds there becomes the choice.
        edit.force = true;
        self.intercept_length_write = Some(engine.save_settings(dir, edit));
        Some(on)
    }

    /// The write's answer: a quiet reload on success, a toast when it
    /// failed (the choice holds for this session).
    pub(crate) fn intercept_length_saved(
        &mut self,
        request: RequestId,
        result: &Result<Saved, SaveError>,
    ) {
        if self.intercept_length_write != Some(request) {
            return;
        }
        self.intercept_length_write = None;
        match result {
            Ok(_) => {
                if let (Some(e), Some(config)) = (&self.engine, &self.config) {
                    e.reload_config(config.dir.clone());
                }
            }
            Err(SaveError::Superseded) => {}
            Err(err) => {
                tracing::warn!(reason = %err.reason(), "[proxy] intercept_update_content_length not saved");
                self.toast(
                    "Content-Length setting not saved · this session",
                    ToastLevel::Warn,
                );
            }
        }
    }
}
