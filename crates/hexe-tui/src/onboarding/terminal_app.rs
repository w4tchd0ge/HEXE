//! "Your terminal" app-side handling (Q9, `docs/ux/onboarding.md` §6):
//! opening the step after the authorized-use statement (suspending the
//! walkthrough, resumed at its step 2 when the step closes), reopening it
//! with `terminal.choose`, writing the answer through the J5 queue (off the
//! UI thread, comments kept), and the terminal facts help and the labeler
//! read. A child of the app module so it reaches the app's private state.

use super::{AppState, Overlay};
use crate::action::Action;
use crate::config::edit::{EditValue, KeyEdit, SettingsEdit};
use crate::onboarding::terminal::{Outcome, TerminalChoice, Write};
use crate::terminal::profile::{ProbeFacts, TerminalId, TerminalSetting};
use crate::toast::ToastLevel;

/// Where the step's write stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum TermWrite {
    /// Waiting for the engine (and its write queue).
    Pending(Write),
    /// Queued as this request.
    Sent(crate::engine::RequestId),
}

impl AppState {
    /// What the probe answered so far (detection asks the terminal nothing).
    pub fn probe_facts(&self) -> ProbeFacts {
        ProbeFacts {
            keyboard: self.keyboard_known.then_some(self.terminal.caps.enhanced),
        }
    }

    /// True if the first start should ask "Your terminal": not answered
    /// before and `[ui] terminal` not set (§6.3 "Not shown").
    // FIRSTRUN: the first-start chain no longer asks (the step is a row
    // of "Your setup"); the tests still read what "answered" means.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn terminal_step_due(&self) -> bool {
        !self.terminal_seen && self.terminal.terminal == TerminalSetting::Auto
    }

    /// Opens the step (`terminal.choose`, or the first start when
    /// `first_start`); a no-op while another overlay is up.
    pub fn open_terminal_choice(&mut self, first_start: bool) {
        if self.overlay.is_some() {
            return;
        }
        self.overlay = Some(Overlay::Terminal(TerminalChoice::new(
            self.terminal.detection(),
            self.terminal.terminal,
            self.terminal.multiplexer,
            first_start,
        )));
        self.dirty = true;
    }

    /// The walkthrough's statement was just acknowledged. FIRSTRUN (D1):
    /// at a first start "Your setup" comes next, the walkthrough (now at
    /// step 2) waiting under it; this step and "Your colours" no longer
    /// open by themselves (they are rows of that card, and
    /// `terminal.choose` / `theme.choose` reopen them). Otherwise the
    /// tutorial question follows (§1 order).
    pub(super) fn walkthrough_acknowledged(&mut self) {
        #[cfg(test)]
        if self.chain_before_setup {
            self.walkthrough_seen_now();
            self.walkthrough_acknowledged_before_setup();
            return;
        }
        if self.tutorial.first_start && self.setup_after_statement() {
            // `walkthrough_seen` is saved with the card's answer: HEXE
            // killed on the card starts the first start over, instead of
            // counting as a setup that never had the card.
            return;
        }
        self.walkthrough_seen_now();
        self.question_after_statement();
    }

    /// Writes `[startup] walkthrough_seen` if this start acknowledged the
    /// statement and no setup card will write it.
    fn walkthrough_seen_now(&mut self) {
        if std::mem::take(&mut self.walkthrough_unsaved) {
            self.write_walkthrough_seen();
        }
    }

    /// The chain before "Your setup": this step when it is due, the
    /// walkthrough waiting under it, else "Your colours" or the question.
    /// The two cards' first-start forms are tested through it.
    #[cfg(test)]
    fn walkthrough_acknowledged_before_setup(&mut self) {
        if !self.terminal_step_due() {
            self.after_terminal_step();
            return;
        }
        let Some(Overlay::Walkthrough(walk)) = self.overlay.take() else {
            return;
        };
        self.open_terminal_choice(true);
        if let Some(Overlay::Terminal(t)) = &mut self.overlay {
            t.resume = Some(walk);
        }
    }

    /// Routes an action to the open step.
    pub(super) fn terminal_action(&mut self, action: &Action) {
        let Some(Overlay::Terminal(t)) = &mut self.overlay else {
            return;
        };
        let outcome = t.handle(action);
        let (write, run) = match outcome {
            Outcome::Open => return,
            Outcome::Close(write) => (write, None),
            Outcome::Run(run) => (t.cancel_write(), Some(run)),
        };
        let resume = t.resume.take();
        let first_start = resume.is_some();
        self.overlay = resume.map(Overlay::Walkthrough);
        self.dirty = true;
        self.terminal_close(write);
        // `onboarding.md` §1 order: "Your colours", then the tutorial
        // question come after "Your terminal", the walkthrough waiting under
        // them.
        if first_start && run.is_none() {
            self.after_terminal_step();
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

    /// Applies the step's answer now (so the hints change at once) and
    /// writes it.
    fn terminal_close(&mut self, write: Write) {
        match write {
            Write::Nothing => return,
            Write::Seen => {}
            Write::Choice(terminal, multiplexer) => {
                self.terminal.terminal = terminal;
                self.terminal.multiplexer = multiplexer;
                self.terminal_changed();
                let name = match terminal {
                    TerminalSetting::Auto => "auto (detected)".to_owned(),
                    TerminalSetting::Fixed(t) => t.title().to_owned(),
                };
                self.toast(format!("Terminal: {name}"), ToastLevel::Success);
                // Replaces the toast when the choice's pictures were refused.
                self.note_pictures_unconfirmed();
            }
        }
        self.terminal_seen = true;
        self.write_terminal(write);
    }

    /// Re-resolves what the terminal profile feeds: the theme's `auto`
    /// hints and the Render protocol (the labeler reads it live).
    pub(super) fn terminal_changed(&mut self) {
        let hints = self.terminal.theme_hints();
        if hints != self.theme_inputs.hints {
            self.theme_inputs.hints = hints;
            let _ = self.rebuild_theme();
        }
        let graphics = self.detect_graphics();
        if graphics != self.graphics {
            self.graphics = graphics;
            self.push_render();
        }
        self.dirty = true;
    }

    /// Writes the answer through the J5 queue, or holds it until the engine
    /// (and its queue) is up. Without a config directory nothing is written.
    fn write_terminal(&mut self, write: Write) {
        let Some(config) = &self.config else {
            return;
        };
        // Q8: chapter 7 previews; the answer applies in memory only and the
        // stored config puts it back when the chapter ends (QA-1930).
        if config.dir.as_os_str().is_empty() || write == Write::Nothing || self.previewing() {
            self.terminal_write = None;
            return;
        }
        let Some(e) = &self.engine else {
            self.terminal_write = Some(TermWrite::Pending(write));
            return;
        };
        let mut edit = SettingsEdit::new(
            KeyEdit::set(&["startup"], "terminal_seen", EditValue::Bool(true)),
            None,
        );
        if let Write::Choice(terminal, multiplexer) = write {
            edit.also = vec![
                KeyEdit::set(
                    &["ui"],
                    "terminal",
                    EditValue::Str(terminal.as_str().to_owned()),
                ),
                KeyEdit::set(
                    &["ui"],
                    "multiplexer",
                    EditValue::Str(multiplexer.as_str().to_owned()),
                ),
            ];
        }
        // Whatever the file holds there becomes the answer.
        edit.force = true;
        let request = e.save_settings(config.dir.clone(), edit);
        self.terminal_write = Some(TermWrite::Sent(request));
    }

    /// A write held while the engine started.
    pub(super) fn terminal_engine_up(&mut self) {
        if let Some(TermWrite::Pending(write)) = self.terminal_write.clone() {
            self.write_terminal(write);
        }
    }

    /// The answer to [`Self::write_terminal`]: quiet on success (the hot
    /// reload picks it up), a toast if it failed (the step returns at the
    /// next start).
    pub(super) fn terminal_saved(
        &mut self,
        request: crate::engine::RequestId,
        result: &Result<crate::config::edit::Saved, crate::config::edit::SaveError>,
    ) {
        if self.terminal_write != Some(TermWrite::Sent(request)) {
            return;
        }
        self.terminal_write = None;
        match result {
            Ok(_) => {
                if let (Some(e), Some(config)) = (&self.engine, &self.config) {
                    e.reload_config(config.dir.clone());
                }
            }
            Err(crate::config::edit::SaveError::Superseded) => {}
            Err(err) => {
                tracing::warn!(reason = %err.reason(), "terminal choice not saved");
                self.toast(
                    crate::ui::ellipsize(
                        &format!("Terminal choice not remembered · {}", err.reason()),
                        60,
                    ),
                    ToastLevel::Warn,
                );
            }
        }
    }

    /// The choice says kitty keyboard, the probe said no (§6.2 rule 3):
    /// once per session, unless `quiet`. True if it showed the toast.
    pub(super) fn note_keyboard_disagreement(&mut self, quiet: bool) -> bool {
        if quiet
            || self.terminal_disagreement_noted
            || !self.terminal.chosen()
            || !self.terminal.keyboard_disagrees(self.probe_facts())
        {
            return false;
        }
        self.terminal_disagreement_noted = true;
        let text = disagreement_text(&self.choose_key());
        self.toast(text, ToastLevel::Info);
        true
    }

    /// The chosen terminal suggests iTerm2 pictures but the environment did
    /// not confirm them (QA-1702, §6.2 rule 3): they stay off; once per
    /// session. True if it showed the toast.
    pub(super) fn note_pictures_unconfirmed(&mut self) -> bool {
        if self.terminal_pictures_noted || !self.graphics.iterm2_unconfirmed {
            return false;
        }
        self.terminal_pictures_noted = true;
        let text = pictures_text(&self.choose_key());
        tracing::info!("{text}");
        self.toast(text, ToastLevel::Info);
        true
    }

    /// `{terminal.choose}` resolved from the live keymap: its key, or the
    /// palette row when it has none.
    pub fn choose_key(&self) -> String {
        let action = Action::Terminal(crate::onboarding::terminal::TermCmd::Choose);
        self.labeler()
            .primary_full(&action, &self.tool_chain())
            .unwrap_or_else(|| format!("palette: {}", action.title()))
    }

    /// Help's Terminal note (§6.4): what was detected, what the profile
    /// sets, what an explicit key overrides.
    pub fn terminal_note(&self) -> crate::help::TerminalNote {
        let detection = self.terminal.detection();
        let probe = self.probe_facts();
        let effective = self.terminal.effective();
        let mark = crate::ui::onboarding::clean(&detection.mark(probe));
        let head = match self.terminal.terminal {
            // QA-1884: no "detected Other" when nothing was detected.
            TerminalSetting::Fixed(t) if detection.terminal == TerminalId::Other => {
                format!("Terminal: {} (your choice; HEXE could not tell)", t.title())
            }
            TerminalSetting::Fixed(t) => {
                format!(
                    "Terminal: {} (your choice; detected {})",
                    t.title(),
                    detection.terminal.title()
                )
            }
            TerminalSetting::Auto if effective == TerminalId::Other => {
                "Terminal: Other (HEXE could not tell)".to_owned()
            }
            TerminalSetting::Auto => format!("Terminal: {} ({mark})", effective.title()),
        };
        let mut sets = crate::onboarding::terminal::sets_parts(effective);
        let mut overridden = Vec::new();
        if self.theme_inputs.color != crate::theme::ColorSetting::Auto {
            overridden.push("[ui] color");
        }
        if self.theme_inputs.glyphs != crate::shell::glyphs::GlyphSetting::Auto {
            overridden.push("[ui] glyphs");
        }
        if self.render.graphics != crate::config::render::GraphicsChoice::Auto {
            overridden.push("[render] protocol");
        }
        if !overridden.is_empty() {
            sets.push(format!("{} set explicitly", overridden.join(", ")));
        }
        let line = if sets.is_empty() {
            format!("{head} · {} sets it", self.choose_key())
        } else {
            format!(
                "{head} · {} · {} changes it",
                sets.join(" · "),
                self.choose_key()
            )
        };
        let multiplexer = self.terminal.effective_multiplexer();
        crate::help::TerminalNote {
            line: Some(line),
            multiplexer: multiplexer.map(|m| m.note()),
            marked: multiplexer.map(|m| m.id()),
            disagreement: self
                .terminal
                .keyboard_disagrees(probe)
                .then(|| disagreement_text(&self.choose_key())),
        }
    }
}

/// The unconfirmed-pictures note (QA-1702).
pub fn pictures_text(choose: &str) -> String {
    format!(
        "Your terminal did not confirm iTerm2 pictures · not sending them · {choose} changes it"
    )
}

/// The probe-disagreement note (§6.2 rule 3, the tutorial checklist's tip).
pub fn disagreement_text(choose: &str) -> String {
    format!(
        "Your terminal did not confirm the kitty keyboard protocol · showing alternate keys first · {choose} changes it"
    )
}
