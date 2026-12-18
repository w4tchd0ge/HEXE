//! The Traffic layout choice, app side (playtest E3,
//! `docs/ux/proxy-history.md` §14): `traffic.layout_*` sets the layout on
//! every Traffic view at once (Traffic › proxy and Traffic › all), says so,
//! and saves `[ui] traffic_layout` through the J5 queue; the reload that
//! follows agrees. A tutorial chapter, the Settings preview and the
//! example project keep it for the session (as layouts, QA-1930).

use super::AppState;
use crate::config::edit::{EditValue, KeyEdit, SaveError, Saved, SettingsEdit};
use crate::engine::RequestId;
use crate::toast::ToastLevel;
use crate::tools::traffic_layout::TrafficLayout;

impl AppState {
    /// The Traffic layout in effect (the first Traffic view's).
    pub(crate) fn traffic_layout_now(&self) -> TrafficLayout {
        (0..self.tools.len())
            .filter_map(crate::tools::tab::TabId::from_slot)
            .find_map(|i| {
                self.tools
                    .view(i)
                    .and_then(|t| t.lens_data())
                    .and_then(|l| l.traffic_layout())
            })
            .unwrap_or_default()
    }

    /// Hands `layout` to every Traffic view (drawn from the next frame).
    pub(crate) fn share_traffic_layout(&mut self, layout: TrafficLayout) {
        for i in (0..self.tools.len()).filter_map(crate::tools::tab::TabId::from_slot) {
            if let Some(l) = self.tools.view_mut(i).and_then(|t| t.lens_data_mut()) {
                l.set_traffic_layout(layout);
            }
        }
        self.dirty = true;
    }

    /// `traffic.layout_*`: `to`, or the next layout; applied at once, then
    /// saved.
    pub(super) fn traffic_layout(&mut self, to: Option<TrafficLayout>) {
        let next = to.unwrap_or_else(|| self.traffic_layout_now().next());
        self.share_traffic_layout(next);
        let text = format!("Traffic layout: {}", next.label());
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
                format!("Traffic: {} · this session", next.label()),
                ToastLevel::Info,
            );
            return;
        };
        self.toast(text, ToastLevel::Info);
        let edit = KeyEdit::set(
            &["ui"],
            "traffic_layout",
            EditValue::Str(next.as_str().to_owned()),
        );
        let mut edit = SettingsEdit::new(edit, None);
        // Whatever the file holds there becomes the choice.
        edit.force = true;
        self.traffic_layout_write = Some(e.save_settings(dir, edit));
    }

    /// The write's answer: a quiet reload on success, a toast when it
    /// failed (the layout holds for this session).
    pub(crate) fn traffic_layout_saved(
        &mut self,
        request: RequestId,
        result: &Result<Saved, SaveError>,
    ) {
        if self.traffic_layout_write != Some(request) {
            return;
        }
        self.traffic_layout_write = None;
        match result {
            Ok(_) => {
                if let (Some(e), Some(config)) = (&self.engine, &self.config) {
                    e.reload_config(config.dir.clone());
                }
            }
            Err(SaveError::Superseded) => {}
            Err(err) => {
                tracing::warn!(reason = %err.reason(), "[ui] traffic_layout not saved");
                self.toast(
                    "Traffic layout not saved · this session only",
                    ToastLevel::Warn,
                );
            }
        }
    }
}
