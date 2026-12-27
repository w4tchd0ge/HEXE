//! "Your setup" app-side handling (FIRSTRUN, `docs/ux/first-run.md`):
//! opening the card after the authorized-use statement (the walkthrough
//! waiting under it, resumed at its step 2), reopening it with
//! `setup.open`, reading what it shows (the terminal, the colours, where
//! each value comes from, the engine's check list), the live eye-candy
//! preview, handing over to "Your terminal" and "Your colours" and coming
//! back, and writing the answer through the J5 queue (one edit, only the
//! keys that change, comments kept, off the UI thread). A child of the app
//! module so it reaches the app's private state.

use super::{AppState, Overlay};
use crate::action::Action;
use crate::config::edit::{EditValue, KeyEdit, SettingsEdit};
use crate::setup::{Close, Facts, Outcome, Row, SetupCard, SetupCmd, Source, Values};
use crate::theme::accent::AccentChoice;
use crate::theme::ThemeChoice;
use crate::toast::ToastLevel;

/// Where the card's write stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SetupWrite {
    /// Waiting for the engine (and its write queue).
    Pending(Vec<(Vec<String>, String, bool)>),
    /// Queued as this request.
    Sent(crate::engine::RequestId),
}

/// The scanner switches the user chose on the card this session, and what
/// `config.toml` said about the two keys then. The choice holds over
/// reloads while the file still says that (the save is on its way, or it
/// failed: a failed save must not turn active checks back on); as soon as
/// the file says something else, the file is the newer word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SetupChoice {
    active: bool,
    intrusive: bool,
    file: (Option<String>, Option<String>),
}

/// `[scanner] active_checks` and `intrusive_checks` as written in
/// `config.toml` (`None`: not there, or the file did not load).
fn scan_keys_in_file(config: &crate::config::Config) -> (Option<String>, Option<String>) {
    let raw = |key: &str| {
        config
            .sources
            .config
            .as_deref()
            .and_then(|text| crate::config::edit::raw_value(text, &["scanner"], key))
    };
    (raw("active_checks"), raw("intrusive_checks"))
}

/// The toast after `[ Use these ]`.
pub const SAVED_TOAST: &str = "Setup saved · Settings changes it";
/// The toast after `Esc` at the first start: where the card is later.
pub const DEFAULTS_TOAST: &str = "Safe defaults kept · palette: Your setup";
/// The same when `config.toml` already had active checks on: nothing was
/// made safer, and the toast does not claim it.
pub const KEPT_TOAST: &str = "Kept as it was · palette: Your setup";
/// The one toast an existing user gets at the first start of a version
/// that has the card.
pub const NEW_TOAST: &str = "New · Your setup: look and scanner · palette";

impl AppState {
    /// True if the first start should show the card: a config directory to
    /// remember the answer in, and `[startup] setup_seen` not set.
    pub fn setup_step_due(&self) -> bool {
        let has_dir = self
            .config
            .as_ref()
            .is_some_and(|c| !c.dir.as_os_str().is_empty());
        has_dir && !self.setup_seen && !self.previewing()
    }

    /// True if `[path] key` is in `config.toml` as loaded.
    fn setup_in_file(&self, path: &[&str], key: &str) -> bool {
        self.config
            .as_ref()
            .and_then(|c| c.sources.config.as_deref())
            .is_some_and(|text| crate::config::edit::raw_value(text, path, key).is_some())
    }

    /// Active and intrusive checks as they are in effect under `config`
    /// (the intrusive switch as stored; the gate asks for active too):
    /// the user's choice of this session while the file has nothing newer,
    /// else what the file rests on ([`crate::config::ActiveBasis`]: off
    /// for an unanswered first start and for a file that did not load),
    /// and off after a failed load until the file names the key.
    pub(super) fn scan_classes(&self, config: &crate::config::Config) -> (bool, bool) {
        if let Some(choice) = &self.setup_choice {
            if choice.file == scan_keys_in_file(config) {
                return (choice.active, choice.intrusive);
            }
        }
        let (active, basis) = config.active_checks_basis();
        let held = self.active_held_off && basis != crate::config::ActiveBasis::File;
        (active && !held, config.settings.scanner.intrusive_checks)
    }

    /// [`Self::scan_classes`] for a config that was just loaded: a file
    /// that did not load is remembered for the session, a choice the file
    /// has overtaken is dropped.
    pub(super) fn scan_classes_after_load(
        &mut self,
        config: &crate::config::Config,
    ) -> (bool, bool) {
        match config.active_checks_basis().1 {
            crate::config::ActiveBasis::Broken => self.active_held_off = true,
            crate::config::ActiveBasis::File => self.active_held_off = false,
            _ => {}
        }
        if self
            .setup_choice
            .as_ref()
            .is_some_and(|c| c.file != scan_keys_in_file(config))
        {
            self.setup_choice = None;
        }
        self.scan_classes(config)
    }

    /// True while active checks are off because `config.toml` did not
    /// load (the notice says so).
    pub(crate) fn active_off_for_broken_config(&self) -> bool {
        self.active_held_off && self.setup_choice.is_none()
    }

    /// The switches in effect now.
    fn setup_in_effect(&self) -> Values {
        let scanner = self.config.as_ref().map(|c| &c.settings.scanner);
        let (active, intrusive) = self
            .config
            .as_ref()
            .map_or((true, false), |c| self.scan_classes(c));
        Values {
            eyecandy: self
                .config
                .as_ref()
                .map_or(self.eyecandy.configured(), |c| c.settings.ui.eyecandy),
            passive: scanner.is_none_or(|s| s.passive),
            active,
            intrusive,
        }
    }

    /// What the card reads from outside itself.
    pub(super) fn setup_facts(&self) -> Facts {
        let terminal = {
            let name = self.terminal.effective().title();
            match self.terminal.effective_multiplexer() {
                Some(m) => format!("{name} in {}", m.title()),
                None => name.to_owned(),
            }
        };
        let palette = match self.theme_inputs.choice {
            ThemeChoice::Auto => format!(
                "Match my terminal ({})",
                match self.colours_detected() {
                    crate::theme::Variant::Dark => "dark",
                    crate::theme::Variant::Light => "light",
                }
            ),
            ThemeChoice::Ansi => "Terminal colours".to_owned(),
            ThemeChoice::Palette(p) => crate::onboarding::colours::PaletteRow::Fixed(p)
                .title()
                .to_owned(),
        };
        let accent = match self.theme_inputs.accent {
            AccentChoice::Default => "default accent".to_owned(),
            AccentChoice::Preset(p) => format!("{} accent", p.title()),
            AccentChoice::Custom(c) => format!("accent {c}"),
        };
        let file = |path: &[&str], key: &str| {
            if self.setup_in_file(path, key) {
                Source::File
            } else {
                Source::Default
            }
        };
        let terminal_src = if self.terminal.chosen() {
            Source::File
        } else {
            Source::Detected
        };
        let colours_src = match (
            file(&["ui"], "theme"),
            file(&["ui"], "accent"),
            self.theme_inputs.choice,
        ) {
            (Source::File, _, _) | (_, Source::File, _) => Source::File,
            (_, _, ThemeChoice::Auto) => Source::Detected,
            _ => Source::Default,
        };
        let depth = self.theme.depth();
        let eye_held = if self.eyecandy.reduced() {
            Some("reduced motion is set ([ui] reduced_motion)".to_owned())
        } else if let Some(var) = self.eyecandy.env_reduced_by() {
            Some(format!("reduced motion is set ({var})"))
        } else if depth == crate::theme::Depth::None {
            Some(if self.theme_inputs.env.no_color {
                "colour is off (NO_COLOR)".to_owned()
            } else {
                "colour is off ([ui] color)".to_owned()
            })
        } else {
            None
        };
        Facts {
            terminal,
            colours: (palette, accent),
            sources: [
                terminal_src,
                colours_src,
                file(&["ui"], "eyecandy"),
                file(&["scanner"], "passive"),
                file(&["scanner"], "active_checks"),
                file(&["scanner"], "intrusive_checks"),
            ],
            eye_held,
            eye_16: depth == crate::theme::Depth::C16,
            // The passive checks are there before the probe checks have
            // loaded: a list without one check that sends is not the
            // whole list yet (the card says "loading", never "0 active").
            catalog: self
                .engine
                .as_ref()
                .and_then(|e| crate::setup::whole(e.scanner_catalog())),
            can_save: self
                .config
                .as_ref()
                .is_some_and(|c| !c.dir.as_os_str().is_empty()),
        }
    }

    /// The switches a card proposes: those in effect. The first start
    /// proposes the safe defaults: nothing that sends is on unless the file
    /// already says so.
    fn setup_proposed(&self, first_start: bool) -> Values {
        let mut values = self.setup_in_effect();
        if first_start && !self.setup_in_file(&["scanner"], "active_checks") {
            values.active = false;
        }
        values
    }

    /// A new config is in effect ([`Self::config`] is set): the rows the user
    /// did not change on an open card follow it, also on one waiting under
    /// "Your terminal" or "Your colours" (PROJECT-1).
    pub(super) fn setup_rebase(&mut self) {
        let first_start = match (&self.overlay, &self.setup_parked) {
            (Some(Overlay::Setup(card)), _) | (_, Some(card)) => card.first_start,
            _ => return,
        };
        let now = self.setup_proposed(first_start);
        if let Some(Overlay::Setup(card)) = &mut self.overlay {
            card.rebase(now);
        }
        if let Some(card) = &mut self.setup_parked {
            card.rebase(now);
        }
        self.dirty = true;
        self.setup_over_config();
    }

    /// Opens the card (`setup.open`, or the first start when
    /// `first_start`); a no-op while another overlay is up.
    pub fn open_setup(&mut self, first_start: bool) {
        if self.overlay.is_some() {
            return;
        }
        let values = self.setup_proposed(first_start);
        let mut card = SetupCard::new(values, self.setup_facts(), first_start);
        // A held or typed-ahead `Enter` does not answer it.
        card.armed_at = Some(self.now() + crate::setup::ARM);
        self.overlay = Some(Overlay::Setup(Box::new(card)));
        self.dirty = true;
    }

    /// The walkthrough's statement was just acknowledged and the card is
    /// due: it opens with the walkthrough (now at step 2) waiting under it.
    /// Returns false when the card is not due.
    pub(super) fn setup_after_statement(&mut self) -> bool {
        if !self.setup_step_due() {
            return false;
        }
        let walk = match self.overlay.take() {
            Some(Overlay::Walkthrough(w)) => Some(w),
            other => {
                self.overlay = other;
                if self.overlay.is_some() {
                    return false;
                }
                None
            }
        };
        self.open_setup(true);
        if let Some(Overlay::Setup(card)) = &mut self.overlay {
            card.resume = walk;
        }
        true
    }

    /// Refreshes what the open card reads (a config reload, the engine's
    /// checks arriving, a child card closing).
    pub(super) fn setup_refresh(&mut self) {
        if !matches!(self.overlay, Some(Overlay::Setup(_))) {
            return;
        }
        let facts = self.setup_facts();
        if let Some(Overlay::Setup(card)) = &mut self.overlay {
            if card.facts != facts {
                card.facts = facts;
                let n = card.checks().len();
                card.check = card.check.min(n.saturating_sub(1));
                self.dirty = true;
            }
        }
    }

    /// A config (re)load: an open card shows what the file says now, and
    /// keeps previewing its own eye-candy box.
    pub(super) fn setup_over_config(&mut self) {
        self.setup_refresh();
        if let Some(Overlay::Setup(card)) = &self.overlay {
            let on = card.values.eyecandy;
            self.eyecandy.set_on(on && crate::eyecandy::from_config());
        }
    }

    /// An engine notice while the card is open: the checks may have
    /// arrived or changed (a check file loaded, a plugin) — look again, so
    /// the counts are never those of a moment ago (cheap, no I/O).
    pub(super) fn setup_poll(&mut self) {
        self.setup_refresh();
    }

    /// Plays the preview's new-row fade on the sample row.
    fn setup_play_preview(&mut self) {
        let shown = matches!(&self.overlay, Some(Overlay::Setup(c))
            if c.row == Row::EyeCandy && c.eye_shown());
        if !shown || !self.eyecandy.effective() {
            return;
        }
        let now = self.now();
        self.eyecandy.cancel(&[crate::eyecandy::Kind::NewRow]);
        self.eyecandy.start(
            crate::eyecandy::Kind::NewRow,
            vec![crate::eyecandy::Target::Button {
                action: Action::Setup(SetupCmd::Preview),
                bar: false,
            }],
            now,
        );
        self.dirty = true;
    }

    /// Routes an action to the open card.
    pub(super) fn setup_action(&mut self, action: &Action) {
        let Some(Overlay::Setup(card)) = &mut self.overlay else {
            return;
        };
        let now = self.clock.unwrap_or_else(std::time::Instant::now);
        let outcome = card.handle_at(action, now);
        self.dirty = true;
        match outcome {
            Outcome::Open => {}
            Outcome::Changed => {
                // The live preview: eye candy follows the box at once.
                let on = card.values.eyecandy;
                self.eyecandy.set_on(on && crate::eyecandy::from_config());
                self.setup_play_preview();
            }
            Outcome::Preview => self.setup_play_preview(),
            Outcome::Terminal => self.setup_open_child(true),
            Outcome::Colours => self.setup_open_child(false),
            Outcome::Close(close) => self.setup_close(close, None),
            Outcome::Run(run) => {
                let close = if card.first_start {
                    Close::Defaults(card.opened)
                } else {
                    Close::Nothing
                };
                self.setup_close(close, Some(run));
            }
        }
    }

    /// Parks the card and opens "Your terminal" or "Your colours" in its
    /// place; [`Self::setup_child_closed`] brings the card back.
    fn setup_open_child(&mut self, terminal: bool) {
        let Some(Overlay::Setup(card)) = self.overlay.take() else {
            return;
        };
        self.setup_parked = Some(card);
        if terminal {
            self.open_terminal_choice(false);
        } else {
            self.open_colours_choice(false);
        }
    }

    /// "Your terminal" or "Your colours" closed: a card parked under it
    /// comes back with what they changed. `run`: they closed for the
    /// palette or quit, which closes the card too (as its own `Esc`).
    pub(super) fn setup_child_closed(&mut self, run: bool) {
        let Some(mut card) = self.setup_parked.take() else {
            return;
        };
        if run {
            let close = if card.first_start {
                Close::Defaults(card.opened)
            } else {
                Close::Nothing
            };
            // The palette or the quit dialog is the overlay now: finish the
            // card without touching it.
            self.setup_finish(&mut card, close, false);
            return;
        }
        if self.overlay.is_some() {
            // Something else took the screen: the card waits its turn.
            self.setup_parked = Some(card);
            return;
        }
        card.facts = self.setup_facts();
        self.overlay = Some(Overlay::Setup(card));
        self.dirty = true;
    }

    /// Closes the open card.
    fn setup_close(&mut self, close: Close, run: Option<Action>) {
        let Some(Overlay::Setup(mut card)) = self.overlay.take() else {
            return;
        };
        self.setup_finish(&mut card, close, run.is_none());
        if let Some(run) = run {
            // The palette / quit go over the app, not the walkthrough.
            if let Some(Overlay::Walkthrough(_)) = &self.overlay {
                self.overlay = None;
            }
            self.apply(run);
        }
    }

    /// Applies and writes what the card closed with; `resume`: the first
    /// start goes on (the walkthrough comes back, the tutorial question
    /// follows).
    fn setup_finish(&mut self, card: &mut SetupCard, close: Close, resume: bool) {
        let first_start = card.first_start;
        if resume {
            self.overlay = card.resume.take().map(Overlay::Walkthrough);
        }
        self.dirty = true;
        let values = match close {
            Close::Nothing => {
                // The preview goes; what the config says comes back.
                let on = self.setup_in_effect().eyecandy;
                self.eyecandy.set_on(on && crate::eyecandy::from_config());
                return;
            }
            Close::Use(v) => {
                self.setup_toast_later = Some((SAVED_TOAST.to_owned(), ToastLevel::Success));
                v
            }
            Close::Defaults(v) => {
                // "Safe" only when it is: a file that has active checks on
                // keeps them, and the toast says that instead.
                let text = if v.active { KEPT_TOAST } else { DEFAULTS_TOAST };
                self.setup_toast_later = Some((text.to_owned(), ToastLevel::Info));
                v
            }
        };
        self.setup_apply(values);
        self.setup_seen = true;
        self.terminal_seen = true;
        if first_start && resume {
            // `onboarding.md` §1 order: the tutorial question comes next.
            self.question_after_statement();
        }
        self.setup_toast_release();
    }

    /// Shows the card's closing toast once nothing covers the status line:
    /// at a first start the tutorial question follows the card, and a
    /// toast under it would never be read (it says where the card is found
    /// again).
    pub(super) fn setup_toast_release(&mut self) {
        if !self.setup_toast_covered() {
            if let Some((text, level)) = self.setup_toast_later.take() {
                self.toast(text, level);
            }
        }
    }

    /// The tutorial question (and a tutorial card) draws its own status
    /// line: no toast shows under it. Every other dialog leaves it.
    pub(super) fn setup_toast_covered(&self) -> bool {
        matches!(self.overlay, Some(Overlay::Tutorial(_)))
    }

    /// Puts `values` in effect now (the reload after the write confirms
    /// them) and writes the keys that change.
    fn setup_apply(&mut self, values: Values) {
        let before = self.setup_in_effect();
        self.eyecandy
            .set_on(values.eyecandy && crate::eyecandy::from_config());
        // The choice holds for the session whatever the save does.
        self.setup_choice = Some(SetupChoice {
            active: values.active,
            intrusive: values.intrusive,
            file: self
                .config
                .as_ref()
                .map(|c| scan_keys_in_file(c))
                .unwrap_or_default(),
        });
        if let Some(e) = &self.engine {
            e.configure_scan_classes(values.active, values.intrusive);
            if values.passive != before.passive {
                let trusted = self
                    .config
                    .as_ref()
                    .map(|c| c.settings.scanner.trusted_origins.clone())
                    .unwrap_or_default();
                e.configure_passive(values.passive, trusted);
            }
        }
        let mut keys: Vec<(Vec<String>, String, bool)> = Vec::new();
        let mut key = |path: &str, name: &str, value: bool| {
            keys.push((vec![path.to_owned()], name.to_owned(), value));
        };
        let startup = self.config.as_ref().map(|c| c.settings.startup);
        // The statement's acknowledgement of this first start is saved
        // with the answer, in the same edit.
        if std::mem::take(&mut self.walkthrough_unsaved)
            && !startup.is_some_and(|s| s.walkthrough_seen)
        {
            key("startup", "walkthrough_seen", true);
        }
        if !startup.is_some_and(|s| s.setup_seen) {
            key("startup", "setup_seen", true);
        }
        if !startup.is_some_and(|s| s.terminal_seen) {
            key("startup", "terminal_seen", true);
        }
        if values.eyecandy != before.eyecandy {
            key("ui", "eyecandy", values.eyecandy);
        }
        if values.passive != before.passive {
            key("scanner", "passive", values.passive);
        }
        // The answer is always in the file afterwards, on or off: a
        // missing key is never read as an answer.
        let file_active = self
            .config
            .as_ref()
            .filter(|_| self.setup_in_file(&["scanner"], "active_checks"))
            .map(|c| c.settings.scanner.active_checks);
        if file_active != Some(values.active) {
            key("scanner", "active_checks", values.active);
        }
        let file_intrusive = self
            .config
            .as_ref()
            .is_some_and(|c| c.settings.scanner.intrusive_checks);
        if values.intrusive != before.intrusive || values.intrusive != file_intrusive {
            key("scanner", "intrusive_checks", values.intrusive);
        }
        self.write_setup(keys);
    }

    /// Writes `keys` through the J5 queue as one edit, or holds them until
    /// the engine (and its queue) is up. Without a config directory (or in
    /// the tutorial's preview layer) they apply in memory only.
    fn write_setup(&mut self, keys: Vec<(Vec<String>, String, bool)>) {
        let Some(config) = &self.config else {
            return;
        };
        if keys.is_empty() || config.dir.as_os_str().is_empty() || self.previewing() {
            self.setup_write = None;
            return;
        }
        let Some(e) = &self.engine else {
            self.setup_write = Some(SetupWrite::Pending(keys));
            return;
        };
        let mut edits = keys.iter().map(|(path, key, value)| {
            let path: Vec<&str> = path.iter().map(String::as_str).collect();
            KeyEdit::set(&path, key, EditValue::Bool(*value))
        });
        let Some(first) = edits.next() else {
            return;
        };
        let mut edit = SettingsEdit::new(first, None);
        edit.also = edits.collect();
        // Only keys the card changes are here; for those its answer wins.
        edit.force = true;
        let request = e.save_settings(config.dir.clone(), edit);
        self.setup_write = Some(SetupWrite::Sent(request));
    }

    /// [`Self::setup_refresh`] for a test that changed what the card reads.
    #[cfg(test)]
    pub fn setup_refresh_for_test(&mut self) {
        let catalog = match &self.overlay {
            Some(Overlay::Setup(c)) => c.facts.catalog.clone(),
            _ => None,
        };
        self.setup_refresh();
        // A test's injected list survives (there is no engine to ask).
        if let (Some(Overlay::Setup(c)), Some(list)) = (&mut self.overlay, catalog) {
            if c.facts.catalog.is_none() {
                c.facts.catalog = Some(list);
            }
        }
    }

    /// A write held while the engine started.
    pub(super) fn setup_engine_up(&mut self) {
        // The switches as they are in effect reach the engine now (a
        // card answered before it was up, a config that did not load).
        // An engine that runs already is left as it was started unless
        // this session knows better: a choice, or a reason for off.
        if let (Some(e), Some(c)) = (&self.engine, &self.config) {
            let (active, intrusive) = self.scan_classes(c);
            if self.setup_choice.is_some() || !active {
                e.configure_scan_classes(active, intrusive);
            }
        }
        if let Some(SetupWrite::Pending(keys)) = self.setup_write.clone() {
            self.write_setup(keys);
        }
    }

    /// The answer to [`Self::write_setup`]: quiet on success (the hot
    /// reload picks it up), a toast if it failed (the choices stay for
    /// this session and the card returns at the next start).
    pub(super) fn setup_saved(
        &mut self,
        request: crate::engine::RequestId,
        result: &Result<crate::config::edit::Saved, crate::config::edit::SaveError>,
    ) {
        if self.setup_write != Some(SetupWrite::Sent(request)) {
            return;
        }
        self.setup_write = None;
        match result {
            Ok(_) => {
                if let (Some(e), Some(config)) = (&self.engine, &self.config) {
                    e.reload_config(config.dir.clone());
                }
            }
            Err(crate::config::edit::SaveError::Superseded) => {}
            Err(err) => {
                // The choice stays in effect for this session
                // (`setup_choice`); the file was not changed, so the card
                // comes back at the next first start.
                tracing::warn!(reason = %err.reason(), "setup not saved");
                // Through the held slot: under the tutorial question it
                // would not be read.
                self.setup_toast_later = Some((
                    crate::ui::ellipsize(
                        &format!(
                            "Setup not saved · it holds until you quit · {}",
                            err.reason()
                        ),
                        72,
                    ),
                    ToastLevel::Warn,
                ));
                self.setup_toast_release();
            }
        }
    }

    /// The one toast for a user who had HEXE before the card existed
    /// (FIRSTRUN D4): the statement acknowledged, `setup_seen` not set.
    /// Never a modal, shown once (the progress file remembers it; no
    /// config file is touched), not under `[tutorial] mode = "off"`. It
    /// waits for a later start while another start toast shows (one toast
    /// slot: it must not cover "Saved project …"), and is not shown at all
    /// where nothing could remember it (no state directory).
    pub fn setup_hint_at_start(&mut self) {
        if !self.walkthrough_seen
            || self.setup_seen
            || self.tutorial.progress.setup_hint
            || self.tutorial.mode == crate::tutorial::Mode::Off
            || self.toast.is_some()
        {
            return;
        }
        let Some(path) = self.tutorial.path.clone() else {
            return;
        };
        self.tutorial.progress.setup_hint = true;
        let text = self.tutorial.progress.to_toml();
        self.tutorial.writer.save(&path, text);
        // Held while the tutorial question (asked again at this start)
        // covers the status line.
        self.setup_toast_later = Some((NEW_TOAST.to_owned(), ToastLevel::Info));
        self.setup_toast_release();
    }
}

#[cfg(test)]
#[path = "setup_app_tests.rs"]
mod tests;
