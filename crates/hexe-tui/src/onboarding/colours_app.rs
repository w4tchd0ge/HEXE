//! "Your colours" app-side handling (`docs/ux/onboarding.md` §7): opening
//! the card after "Your terminal" at the first start (the walkthrough
//! waiting under it), reopening it with `theme.choose`, the live preview
//! (the whole app re-themes in the same frame; nothing is written), `Esc`
//! putting the theme back, and `[ Use this ]` writing `[ui] theme` and
//! `[ui] accent` through the J5 queue (atomic, comments kept, off the UI
//! thread). A child of the app module so it reaches the app's private
//! state.

use super::{AppState, Overlay};
use crate::action::Action;
use crate::config::edit::{EditValue, KeyEdit, SettingsEdit};
use crate::onboarding::colours::{ColoursChoice, Outcome, Write};
use crate::theme::accent::AccentChoice;
use crate::theme::ThemeChoice;
use crate::toast::ToastLevel;

/// Where the card's write stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ColWrite {
    /// Waiting for the engine (and its write queue).
    Pending(ThemeChoice, AccentChoice),
    /// Queued as this request.
    Sent(crate::engine::RequestId),
}

/// The toast after `[ Use this ]`.
pub const USED_TOAST: &str = "Colours set · Settings › Display changes them";

impl AppState {
    /// True if the first start should show "Your colours": a config
    /// directory to remember the answer in (so never for a run without
    /// one), no tutorial preview layer, and neither `[ui] theme`, `[ui]
    /// accent` nor `theme.toml`'s `inherits` set by the user yet.
    pub fn colours_step_due(&self) -> bool {
        let has_dir = self
            .config
            .as_ref()
            .is_some_and(|c| !c.dir.as_os_str().is_empty());
        has_dir
            && !self.previewing()
            && self.theme_inputs.choice == ThemeChoice::Auto
            && self.theme_inputs.accent == AccentChoice::Default
            && self.theme_inputs.overrides.inherits.is_none()
    }

    /// What `Match my terminal` resolves to now (the background probe's
    /// answer, else `COLORFGBG`, else dark): the row's `(detected: …)`.
    pub fn colours_detected(&self) -> crate::theme::Variant {
        crate::theme::detect::palette(
            ThemeChoice::Auto,
            self.theme_inputs.background,
            &self.theme_inputs.env,
        )
        .variant()
    }

    /// Opens the card (`theme.choose`, or the first start when
    /// `first_start`); a no-op while another overlay is up.
    pub fn open_colours_choice(&mut self, first_start: bool) {
        if self.overlay.is_some() {
            return;
        }
        let (theme, accent) = self.colours_base();
        self.overlay = Some(Overlay::Colours(ColoursChoice::new(
            theme,
            accent,
            first_start,
        )));
        self.dirty = true;
    }

    /// The settings the card starts from: what the config says (or what a
    /// `[ Use this ]` still being written chose).
    fn colours_base(&self) -> (ThemeChoice, AccentChoice) {
        self.colours_hold
            .unwrap_or((self.theme_inputs.choice, self.theme_inputs.accent))
    }

    /// "Your terminal" closed at the first start (or was not due): the
    /// card comes next when it is due, the walkthrough (at step 2) waiting
    /// under it; otherwise the tutorial question (§1 order).
    pub(super) fn after_terminal_step(&mut self) {
        if !self.colours_step_due() {
            self.question_after_statement();
            return;
        }
        let walk = match self.overlay.take() {
            Some(Overlay::Walkthrough(w)) => Some(w),
            other => {
                self.overlay = other;
                if self.overlay.is_some() {
                    return;
                }
                None
            }
        };
        self.open_colours_choice(true);
        if let Some(Overlay::Colours(c)) = &mut self.overlay {
            c.resume = walk;
        }
    }

    /// Routes an action to the open card.
    pub(super) fn colours_action(&mut self, action: &Action) {
        let Some(Overlay::Colours(c)) = &mut self.overlay else {
            return;
        };
        let (write, run) = match c.handle(action) {
            Outcome::Open => {
                self.dirty = true;
                return;
            }
            Outcome::Preview => {
                self.colours_preview();
                return;
            }
            Outcome::Close(write) => (write, None),
            Outcome::Run(run) => (Write::Nothing, Some(run)),
        };
        let resume = c.resume.take();
        let first_start = c.first_start;
        let original = c.original;
        self.overlay = resume.map(Overlay::Walkthrough);
        self.dirty = true;
        self.colours_close(write, original);
        if first_start && run.is_none() {
            self.question_after_statement();
        }
        let ran = run.is_some();
        if let Some(run) = run {
            if let Some(Overlay::Walkthrough(_)) = &self.overlay {
                // The palette / quit go over the app, not the walkthrough.
                self.overlay = None;
            }
            self.apply(run);
        }
        // Opened from "Your setup": that card comes back.
        self.setup_child_closed(ran);
    }

    /// Re-themes the whole app to the card's preview (no write).
    pub(super) fn colours_preview(&mut self) {
        let Some(Overlay::Colours(c)) = &self.overlay else {
            return;
        };
        let (theme, accent) = c.preview();
        self.theme_inputs.choice = theme;
        self.theme_inputs.accent = accent;
        let _ = self.rebuild_theme();
        self.dirty = true;
    }

    /// A config (re)load while the card is open or its answer is still
    /// being written: the loaded values become the card's "original", and
    /// the preview (or the chosen colours) stay on screen.
    pub(super) fn colours_over_config(&mut self) {
        if let Some((theme, accent)) = self.colours_hold {
            self.theme_inputs.choice = theme;
            self.theme_inputs.accent = accent;
        }
        let loaded = (self.theme_inputs.choice, self.theme_inputs.accent);
        if let Some(Overlay::Colours(c)) = &mut self.overlay {
            c.original = loaded;
            let (theme, accent) = c.preview();
            self.theme_inputs.choice = theme;
            self.theme_inputs.accent = accent;
        }
    }

    /// Closes the card: `Nothing` puts back the theme it opened over;
    /// a choice stays on screen, is toasted and written.
    fn colours_close(&mut self, write: Write, original: (ThemeChoice, AccentChoice)) {
        let (theme, accent) = match write {
            Write::Nothing => original,
            Write::Choice(theme, accent) => (theme, accent),
        };
        self.theme_inputs.choice = theme;
        self.theme_inputs.accent = accent;
        let _ = self.rebuild_theme();
        self.dirty = true;
        if let Write::Choice(theme, accent) = write {
            self.toast(USED_TOAST, ToastLevel::Success);
            self.write_colours(theme, accent);
        }
    }

    /// Writes the answer through the J5 queue, or holds it until the engine
    /// (and its queue) is up. Without a config directory (or in the
    /// tutorial's preview layer) it applies in memory only.
    fn write_colours(&mut self, theme: ThemeChoice, accent: AccentChoice) {
        let Some(config) = &self.config else {
            return;
        };
        if config.dir.as_os_str().is_empty() || self.previewing() {
            self.colours_write = None;
            return;
        }
        self.colours_hold = Some((theme, accent));
        let Some(e) = &self.engine else {
            self.colours_write = Some(ColWrite::Pending(theme, accent));
            return;
        };
        let mut edit = SettingsEdit::new(
            KeyEdit::set(&["ui"], "theme", EditValue::Str(theme.as_str().to_owned())),
            None,
        );
        edit.also = vec![KeyEdit::set(
            &["ui"],
            "accent",
            EditValue::Str(accent.as_string()),
        )];
        // Whatever the file holds there becomes the answer.
        edit.force = true;
        let request = e.save_settings(config.dir.clone(), edit);
        self.colours_write = Some(ColWrite::Sent(request));
    }

    /// No write of the card is waiting or in flight (tests).
    #[cfg(test)]
    pub fn colours_write_is_none(&self) -> bool {
        self.colours_write.is_none()
    }

    /// A write held while the engine started.
    pub(super) fn colours_engine_up(&mut self) {
        if let Some(ColWrite::Pending(theme, accent)) = self.colours_write.clone() {
            self.write_colours(theme, accent);
        }
    }

    /// The answer to [`Self::write_colours`]: quiet on success (the hot
    /// reload picks it up), a toast if it failed (the colours stay for this
    /// session).
    pub(super) fn colours_saved(
        &mut self,
        request: crate::engine::RequestId,
        result: &Result<crate::config::edit::Saved, crate::config::edit::SaveError>,
    ) {
        if self.colours_write != Some(ColWrite::Sent(request)) {
            return;
        }
        self.colours_write = None;
        match result {
            Ok(_) => {
                self.colours_hold = None;
                if let (Some(e), Some(config)) = (&self.engine, &self.config) {
                    e.reload_config(config.dir.clone());
                }
            }
            Err(crate::config::edit::SaveError::Superseded) => {}
            Err(err) => {
                // The colours stay until the next reload of the file.
                self.colours_hold = None;
                tracing::warn!(reason = %err.reason(), "colours not saved");
                self.toast(
                    crate::ui::ellipsize(&format!("Colours not remembered · {}", err.reason()), 60),
                    ToastLevel::Warn,
                );
            }
        }
    }
}
