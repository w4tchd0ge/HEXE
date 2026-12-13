//! The one-time "the shell changed" note (U7, `docs/ux/shell.md` L26).
//!
//! U7 made `[ui] shell = "lens"` the default. A user whose `config.toml`
//! names no shell and who used hexe before (the authorized-use statement
//! was acknowledged on an earlier start) would otherwise find the screen
//! changed with no word: they get one dialog, once, saying so and naming
//! the way back (Settings › Display › Shell, `[ui] shell = "classic"`).
//! `[ Keep lens ]` is the default (Enter, Esc); `[ Use classic ]` writes
//! the key through the J5 settings queue, and the hot reload switches.
//!
//! Never shown to a brand-new user (their first start is the lens shell's
//! first-start flow), to a user who set the key either way, in `--temp`
//! or example runs, or over another overlay. Remembered in the machine-local
//! tutorial state (`<state dir>/tutorial.toml`, `shell_default_noted`),
//! never in `config.toml`.

use crate::app::{AppState, Overlay};
use crate::dialog::{self, Dialog};
use crate::engine::RequestId;
use crate::toast::ToastLevel;
use crate::tools::ToolId;

/// Where the note's `[ Use classic ]` write stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NoteWrite {
    /// Nothing asked.
    #[default]
    Idle,
    /// Asked while the engine (and its write queue) was starting.
    Pending,
    /// Sent to the queue.
    Sent(RequestId),
}

/// The dialog's title.
pub const TITLE: &str = "The lens shell is now the default";

/// True if the config text `config` sets `[ui] shell` (to anything).
pub fn sets_shell(config: Option<&str>) -> bool {
    let Some(text) = config else {
        return false;
    };
    let Ok(table) = text.parse::<toml::Table>() else {
        // An unreadable file: the loader already warned; say nothing more.
        return true;
    };
    table
        .get("ui")
        .and_then(toml::Value::as_table)
        .is_some_and(|ui| ui.contains_key("shell"))
}

/// Whether the note is owed at this start: not yet noted, a real start
/// (`show`: not `--temp`, not the example project, a config directory), an
/// earlier start acknowledged the statement (`seen_before`), the config
/// names no shell and the lens shell is drawn.
pub fn owed(noted: bool, show: bool, seen_before: bool, explicit: bool, lens: bool) -> bool {
    !noted && show && seen_before && !explicit && lens
}

impl AppState {
    /// At start, after the walkthrough and the tutorial state are loaded:
    /// shows the note when [`owed`], and remembers that it is settled
    /// (shown, or not needed: a new user, an explicit setting).
    pub fn shell_note_at_start(&mut self, show: bool) {
        if self.tutorial.progress.shell_default_noted || !show {
            return;
        }
        let explicit = sets_shell(
            self.config
                .as_ref()
                .and_then(|c| c.sources.config.as_deref()),
        );
        let lens = self.theme.shell.is_lens();
        if owed(
            self.tutorial.progress.shell_default_noted,
            show,
            self.walkthrough_seen,
            explicit,
            lens,
        ) {
            if self.overlay.is_some() {
                // Another start overlay (a pending question) wins; the
                // note waits for the next start.
                return;
            }
            self.overlay = Some(Overlay::Dialog(self.shell_note_dialog()));
            self.dirty = true;
        }
        self.tutorial.progress.shell_default_noted = true;
        self.tutorial_state_write();
    }

    /// The note itself.
    fn shell_note_dialog(&self) -> Dialog {
        let mut d = Dialog::confirm(
            ToolId::Settings,
            TITLE,
            vec![
                "hexe now draws the lens shell: no tool tab bar, a context \
                 line per column, frameless panes and a rail."
                    .to_owned(),
                "To go back, set Settings › Display › Shell to classic, or \
                 [ui] shell = \"classic\" in config.toml."
                    .to_owned(),
            ],
            "Y uses classic · Enter or Esc keeps lens".to_owned(),
            "Use classic",
            false,
        )
        .with_cancel("Keep lens")
        .sized_to_content();
        d.paragraphs = true;
        d.selected = dialog::Button::Cancel;
        d.purpose = dialog::Purpose::ShellDefault;
        d
    }

    /// `[ Use classic ]`: the shell switches at once and the key is
    /// written (held until the engine's write queue is up).
    pub(crate) fn shell_note_use_classic(&mut self) {
        self.theme_inputs.shell = crate::shell::Shell::Classic;
        let _ = self.rebuild_theme();
        self.dirty = true;
        self.shell_note_write_classic();
    }

    /// Writes `[ui] shell = "classic"` through the J5 queue.
    fn shell_note_write_classic(&mut self) {
        let Some(config) = &self.config else {
            return;
        };
        if config.dir.as_os_str().is_empty() {
            return;
        }
        let Some(e) = &self.engine else {
            self.shell_note_write = NoteWrite::Pending;
            return;
        };
        let edit = crate::config::edit::KeyEdit::set(
            &["ui"],
            "shell",
            crate::config::edit::EditValue::Str("classic".to_owned()),
        );
        let mut edit = crate::config::edit::SettingsEdit::new(edit, None);
        edit.force = true;
        let request = e.save_settings(config.dir.clone(), edit);
        self.shell_note_write = NoteWrite::Sent(request);
    }

    /// A write held while the engine started.
    pub(crate) fn shell_note_engine_up(&mut self) {
        if self.shell_note_write == NoteWrite::Pending {
            self.shell_note_write_classic();
        }
    }

    /// The answer to the write: quiet on success (the reload applies it),
    /// a toast naming the way by hand when it failed.
    pub(crate) fn shell_note_saved(
        &mut self,
        request: RequestId,
        result: &Result<crate::config::edit::Saved, crate::config::edit::SaveError>,
    ) {
        if self.shell_note_write != NoteWrite::Sent(request) {
            return;
        }
        self.shell_note_write = NoteWrite::Idle;
        match result {
            Ok(_) => {
                if let (Some(e), Some(config)) = (&self.engine, &self.config) {
                    e.reload_config(config.dir.clone());
                }
            }
            Err(crate::config::edit::SaveError::Superseded) => {}
            Err(err) => {
                tracing::warn!(reason = %err.reason(), "[ui] shell not saved");
                self.toast("Classic for this session · not saved", ToastLevel::Warn);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shell_key_is_found_in_the_ui_table_only() {
        assert!(!sets_shell(None));
        assert!(!sets_shell(Some("")));
        assert!(!sets_shell(Some("[ui]\ntheme = \"dark\"\n")));
        assert!(!sets_shell(Some("[launch]\nshell = \"lens\"\n")));
        assert!(sets_shell(Some("[ui]\nshell = \"classic\"\n")));
        assert!(sets_shell(Some("[ui]\nshell = \"lens\"\n")));
        assert!(sets_shell(Some("ui.shell = \"bogus\"\n")));
        // Unreadable: never a note on top of the loader's warning.
        assert!(sets_shell(Some("[ui\n")));
    }

    #[test]
    fn owed_only_to_an_existing_user_on_the_new_default() {
        assert!(owed(false, true, true, false, true));
        assert!(!owed(true, true, true, false, true), "noted already");
        assert!(!owed(false, false, true, false, true), "--temp / example");
        assert!(!owed(false, true, false, false, true), "a new user");
        assert!(!owed(false, true, true, true, true), "an explicit key");
        assert!(!owed(false, true, true, false, false), "classic drawn");
    }

    // ---- the note at start, through the real state ----------------------
    //
    // ST0.b: classic-only, delete with the classic shell (the note offers
    // the classic shell back; it goes with it).

    use crate::action::Action;
    use crate::app::Overlay;
    use crate::testkit::App;

    /// A config dir holding `text` as config.toml, and the state's
    /// machine-local tutorial file beside it.
    fn start(dir: &std::path::Path, text: &str) -> AppState {
        std::fs::write(dir.join("config.toml"), text).unwrap();
        let config = crate::config::load(dir).unwrap();
        let mut s = AppState::from_config(&config);
        s.tutorial_load(Some(dir.join("state").join("tutorial.toml")));
        s
    }

    /// Ends the session: the tutorial file is written before it returns.
    fn quit(mut s: AppState) {
        if let Some(h) = s.tutorial_finish() {
            let _ = h.join();
        }
    }

    fn noted(s: &AppState) -> bool {
        matches!(&s.overlay, Some(Overlay::Dialog(d)) if d.title == TITLE)
    }

    const EXISTING: &str = "[ui]\ntheme = \"dark\"\n[startup]\nwalkthrough_seen = true\n";

    #[test]
    fn an_existing_config_without_the_key_is_told_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = start(dir.path(), EXISTING);
        assert!(s.theme.shell.is_lens(), "no key: the lens default");
        s.shell_note_at_start(true);
        assert!(noted(&s), "{:?}", s.overlay.is_some());
        assert!(s.tutorial.progress.shell_default_noted);
        quit(s);
        let text = std::fs::read_to_string(dir.path().join("state/tutorial.toml")).unwrap();
        assert!(text.contains("shell_default_noted = true"), "{text}");
        assert!(
            !std::fs::read_to_string(dir.path().join("config.toml"))
                .unwrap()
                .contains("noted"),
            "never written to config.toml"
        );
        // The next start: nothing.
        let mut s = start(dir.path(), EXISTING);
        s.shell_note_at_start(true);
        assert!(s.overlay.is_none());
    }

    #[test]
    fn a_new_user_an_explicit_key_and_temp_runs_are_never_told() {
        // A brand-new user: the statement not acknowledged yet. Settled at
        // once, so the second start (statement seen by then) is quiet too.
        let dir = tempfile::tempdir().unwrap();
        let mut s = start(dir.path(), "");
        s.shell_note_at_start(true);
        assert!(!noted(&s));
        assert!(s.tutorial.progress.shell_default_noted);
        quit(s);
        let mut s = start(dir.path(), EXISTING);
        s.shell_note_at_start(true);
        assert!(!noted(&s), "a user who started on lens is not told");
        for text in [
            "[ui]\nshell = \"classic\"\n[startup]\nwalkthrough_seen = true\n",
            "[ui]\nshell = \"lens\"\n[startup]\nwalkthrough_seen = true\n",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let mut s = start(dir.path(), text);
            s.shell_note_at_start(true);
            assert!(!noted(&s), "{text}");
        }
        // `--temp` / the example project: not now, still owed later.
        let dir = tempfile::tempdir().unwrap();
        let mut s = start(dir.path(), EXISTING);
        s.shell_note_at_start(false);
        assert!(!noted(&s));
        assert!(!s.tutorial.progress.shell_default_noted);
    }

    #[test]
    fn keep_lens_is_the_default_and_use_classic_switches_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = start(dir.path(), EXISTING);
        s.shell_note_at_start(true);
        let mut app = App::with_state(s, 80, 24);
        let screen = app.screen();
        assert!(screen.contains(TITLE), "{screen}");
        assert!(screen.contains("Settings › Display › Shell"), "{screen}");
        assert!(screen.contains("\"classic\" in config.toml"), "{screen}");
        app.act(Action::Confirm);
        app.settle();
        assert!(app.state.overlay.is_none());
        assert!(app.state.theme.shell.is_lens(), "Enter keeps lens");

        let dir = tempfile::tempdir().unwrap();
        let mut s = start(dir.path(), EXISTING);
        s.shell_note_at_start(true);
        let mut app = App::with_state(s, 80, 24);
        app.keys("y");
        assert!(app.state.overlay.is_none());
        assert!(!app.state.theme.shell.is_lens(), "classic now");
        assert!(app.screen().contains('┏'), "{}", app.screen());
        // No engine yet: the write waits for its queue.
        assert_eq!(app.state.shell_note_write, NoteWrite::Pending);
    }

    #[test]
    fn the_note_fits_at_the_smallest_size() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = start(dir.path(), EXISTING);
        s.shell_note_at_start(true);
        let app = App::with_state(s, 60, 16);
        let screen = app.screen();
        assert!(screen.contains("Keep lens"), "{screen}");
        assert!(screen.contains("Use classic"), "{screen}");
        insta::assert_snapshot!("shell_default_note_60x16", screen);
    }
}
