//! The Recast layout choice, app side (playtest E3, `docs/ux/recast.md`
//! §2.1): `recast.layout_*` (and a turn of Recast's split) sets the layout
//! on Recast at once, says so, and saves `[ui] recast_layout` through the
//! J5 queue; the reload that follows agrees. A tutorial chapter, the
//! Settings preview and the example project keep it for the session (as
//! Traffic's layout does).

use super::AppState;
use crate::config::edit::{EditValue, KeyEdit, SaveError, Saved, SettingsEdit};
use crate::engine::RequestId;
use crate::toast::ToastLevel;
use crate::tools::recast::layout::RecastLayout;
use crate::tools::ToolId;

impl AppState {
    /// The Recast layout in effect.
    pub(crate) fn recast_layout_now(&self) -> RecastLayout {
        self.tools
            .view(ToolId::Recast.tab())
            .and_then(|t| t.lens_data())
            .and_then(|l| l.recast_layout())
            .unwrap_or_default()
    }

    /// `recast.layout_*`: `to`, or the next layout; applied at once, then
    /// saved.
    pub(super) fn recast_layout(&mut self, to: Option<RecastLayout>) {
        let next = to.unwrap_or_else(|| self.recast_layout_now().next());
        if let Some(l) = self
            .tools
            .view_mut(ToolId::Recast.tab())
            .and_then(|t| t.lens_data_mut())
        {
            l.set_recast_layout(next);
        }
        self.dirty = true;
        let session = self.previewing() || self.tutorial.running() || self.in_example();
        let target = match (&self.config, &self.engine) {
            (Some(c), Some(e)) if !session && !c.dir.as_os_str().is_empty() => {
                Some((c.dir.clone(), e.clone()))
            }
            _ => None,
        };
        let Some((dir, e)) = target else {
            // Shorter: a toast keeps to 48 cells.
            self.toast(
                format!("Recast: {} · this session", next.label()),
                ToastLevel::Info,
            );
            return;
        };
        self.toast(format!("Recast layout: {}", next.label()), ToastLevel::Info);
        // The reload after this write re-applies `[layout.recast]`: a share
        // moved and not saved yet (inside Resize panes) is written first,
        // on the same queue, so the reload keeps it.
        self.save_tool_layout(ToolId::Recast.tab());
        let edit = KeyEdit::set(
            &["ui"],
            "recast_layout",
            EditValue::Str(next.as_str().to_owned()),
        );
        let mut edit = SettingsEdit::new(edit, None);
        // Whatever the file holds there becomes the choice.
        edit.force = true;
        self.recast_layout_write = Some(e.save_settings(dir, edit));
    }

    /// The write's answer: a quiet reload on success, a toast when it
    /// failed (the layout holds for this session).
    pub(crate) fn recast_layout_saved(
        &mut self,
        request: RequestId,
        result: &Result<Saved, SaveError>,
    ) {
        if self.recast_layout_write != Some(request) {
            return;
        }
        self.recast_layout_write = None;
        match result {
            Ok(_) => {
                if let (Some(e), Some(config)) = (&self.engine, &self.config) {
                    e.reload_config(config.dir.clone());
                }
            }
            Err(SaveError::Superseded) => {}
            Err(err) => {
                tracing::warn!(reason = %err.reason(), "[ui] recast_layout not saved");
                self.toast(
                    "Recast layout not saved · this session only",
                    ToastLevel::Warn,
                );
            }
        }
    }
}
