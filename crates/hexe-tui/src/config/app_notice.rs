//! Start notices about files HEXE could not use as they are (playtest #6).
//!
//! A config file that does not load never stops HEXE: it runs on that
//! file's built-in defaults ([`crate::config::load_lenient`]), the file is
//! left exactly as it is, Settings shows the reason read-only (Problems) and
//! a first-frame dialog names the file, the position and the way out. A
//! reload that still has only those files broken applies the rest; the
//! first reload where everything loads clears the notice.
//!
//! A child module of `app`, so it reaches the app's private helpers.

use std::path::{Path, PathBuf};

use super::{AppState, Overlay, ToolCx};
use crate::config::{Config, ConfigError};
use crate::dialog::{self, Dialog};
use crate::toast::ToastLevel;
use crate::tools::ToolId;

/// Title of the start dialog for a config file that does not load.
pub(crate) const CONFIG_TITLE: &str = "Config file not loaded";

/// The files of `config` that run on their defaults.
fn broken_files(config: &Config) -> Vec<PathBuf> {
    config
        .broken
        .iter()
        .filter_map(|e| e.path().map(Path::to_path_buf))
        .collect()
}

/// The dialog's lines for `e`: the file and position, what HEXE did, and
/// how to get out of it.
pub(crate) fn config_lines(e: &ConfigError) -> Vec<String> {
    let file = e
        .path()
        .map_or_else(|| "a config file".to_owned(), |p| p.display().to_string());
    let name = e.path().and_then(Path::file_name).map_or_else(
        || "the file".to_owned(),
        |n| n.to_string_lossy().into_owned(),
    );
    vec![
        format!("{file}: {}", e.reason()),
        format!(
            "HEXE started with the built-in defaults for {name}. The file is \
             left exactly as it is, and Settings writes nothing to it until it loads."
        ),
        format!(
            "Fix the line in an editor: HEXE picks the file up as soon as it \
             loads. To reset, move {name} aside (or start with --config-dir \
             pointing at an empty directory)."
        ),
    ]
}

/// The line the dialog adds when `config.toml` is the file that did not
/// load: active checks are off for the session (FIRSTRUN).
pub(crate) const ACTIVE_OFF_LINE: &str =
    "Active checks are off for this session: HEXE cannot read \
     whether config.toml turns them on. Your setup (in the palette) turns them on until you quit.";

/// Title of the dialog for a damaged project database (QA-2327).
pub(crate) const HISTORY_TITLE: &str = "Project database was damaged";

impl AppState {
    /// The engine set a damaged project database aside (QA-2327): a
    /// dialog names where it is and what happens now (a toast instead
    /// while another overlay is up).
    pub(crate) fn history_set_aside(&mut self, moved_to: &Path, fresh: bool) {
        let now = if fresh {
            "HEXE started a new, empty one in its place; new traffic, findings and assets are saved there."
        } else {
            "A new one could not be created: this session keeps history in memory only."
        };
        let lines = vec![
            "The project's database could not be read, so the earlier traffic, findings and assets are not shown.".to_owned(),
            format!("Nothing was deleted: the damaged file was kept as {}", moved_to.display()),
            now.to_owned(),
            "A copy may still be recoverable with the sqlite3 tool (.recover).".to_owned(),
        ];
        if self.overlay.is_some() {
            self.start_notice(
                format!("Project database damaged · kept as {}", moved_to.display()),
                ToastLevel::Error,
            );
            return;
        }
        let mut d = Dialog::confirm(
            ToolId::Settings,
            HISTORY_TITLE,
            lines,
            "Enter or Esc closes".to_owned(),
            "OK",
            false,
        )
        .with_cancel("Close")
        .sized_to_content();
        d.paragraphs = true;
        d.accelerators = false;
        d.purpose = dialog::Purpose::Notice;
        self.overlay = Some(Overlay::Dialog(d));
        self.dirty = true;
    }

    /// At start: `config` came from [`crate::config::load_lenient`]; when a
    /// file ran on its defaults, Settings learns why and the dialog opens
    /// (a toast instead when another start overlay is up).
    pub(crate) fn config_broken_at_start(&mut self, config: &Config) {
        let Some(first) = config.broken.first().cloned() else {
            return;
        };
        self.config_broken = broken_files(config);
        self.tell_tools_config_failed(&first);
        let more = config.broken.len() - 1;
        if self.overlay.is_some() {
            self.start_notice(
                format!(
                    "Config: {} · defaults in use{} · Settings › Problems",
                    first.short(),
                    if config.config_file_broken() {
                        ", active checks off"
                    } else {
                        ""
                    }
                ),
                ToastLevel::Error,
            );
            return;
        }
        let mut lines = config_lines(&first);
        if config.config_file_broken() {
            // FIRSTRUN: what the file says about them cannot be read.
            lines.push(ACTIVE_OFF_LINE.to_owned());
        }
        if more > 0 {
            lines.push(format!(
                "{more} more file{} also on defaults · Settings › Problems lists them",
                if more == 1 { "" } else { "s" }
            ));
        }
        let mut d = Dialog::confirm(
            ToolId::Settings,
            CONFIG_TITLE,
            lines,
            "Enter opens Settings · Esc continues with defaults".to_owned(),
            "Open Settings",
            false,
        )
        .with_cancel("Continue with defaults")
        .sized_to_content();
        d.paragraphs = true;
        d.accelerators = false;
        d.purpose = dialog::Purpose::ConfigBroken;
        self.overlay = Some(Overlay::Dialog(d));
        self.dirty = true;
    }

    /// Hands `e` to every tool (Settings shows it read-only, §8.1).
    fn tell_tools_config_failed(&mut self, e: &ConfigError) {
        for i in 0..self.tools.len() {
            let mut cx = ToolCx::at(self.engine.clone(), self.now());
            if let Some(tool) = self.tools.get_mut(i).and_then(|t| t.lifecycle_mut()) {
                tool.config_failed(e, &mut cx);
            }
            self.run_requests(cx.take_requests(), 0);
        }
    }

    /// A reload whose broken files are all ones this session already runs
    /// on the defaults of: applying it loses nothing.
    pub(crate) fn partial_applies(&self, config: &Config) -> bool {
        let files = broken_files(config);
        !files.is_empty() && files.iter().all(|f| self.config_broken.contains(f))
    }

    /// A partial reload applied: the files still broken stay on defaults
    /// and Settings keeps the reason.
    pub(crate) fn config_still_broken(&mut self, config: &Config) {
        self.config_broken = broken_files(config);
        if let Some(first) = config.broken.first().cloned() {
            self.tell_tools_config_failed(&first);
        }
    }

    /// Everything loads again: the defaults notice ends.
    pub(crate) fn config_repaired(&mut self) {
        if self.config_broken.is_empty() {
            return;
        }
        let names: Vec<String> = self
            .config_broken
            .drain(..)
            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect();
        if self.overlay.as_ref().is_some_and(
            |o| matches!(o, Overlay::Dialog(d) if d.purpose == dialog::Purpose::ConfigBroken),
        ) {
            self.overlay = None;
        }
        // Off after a failed load until the file (or the card) says on.
        let held = if self.active_off_for_broken_config() {
            " · active checks stay off (Your setup)"
        } else {
            ""
        };
        self.toast(
            format!("{} loads again · applied{held}", names.join(", ")),
            ToastLevel::Success,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lenient(dir: &Path) -> Config {
        crate::config::load_lenient(dir).unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn a_broken_config_opens_the_dialog_and_settings_shows_problems() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[[[ui]\n").unwrap();
        let config = lenient(dir.path());
        assert_eq!(config.broken.len(), 1);
        let mut state = AppState::from_config(&config);
        state.config_broken_at_start(&config);
        let Some(Overlay::Dialog(d)) = &state.overlay else {
            panic!("no dialog");
        };
        assert_eq!(d.title, CONFIG_TITLE);
        assert!(
            d.message[0].contains(&path.display().to_string()),
            "{:?}",
            d.message
        );
        assert!(d.message[0].contains("1:"), "line/column: {:?}", d.message);
        assert_eq!(d.confirm, "Open Settings");
        assert_eq!(d.cancel, "Continue with defaults");
        // Open Settings: the Settings tool, on Problems.
        state.apply(dialog::Button::Confirm.action());
        assert!(state.overlay.is_none());
        assert_eq!(state.active, ToolId::Settings.tab());
        // The file is never touched.
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[[[ui]\n");
    }

    /// QA-2327: a damaged project database is said in a dialog that names
    /// where it was kept; either button closes it.
    #[test]
    fn a_set_aside_database_is_named_in_a_dialog() {
        let config = lenient(tempfile::tempdir().unwrap().path());
        let mut state = AppState::from_config(&config);
        let moved = std::path::PathBuf::from("/p/history.sqlite.corrupt-17");
        state.handle_notice(crate::engine::EngineNotice::HistorySetAside {
            moved_to: moved.clone(),
            fresh: true,
        });
        let Some(Overlay::Dialog(d)) = &state.overlay else {
            panic!("no dialog");
        };
        assert_eq!(d.title, HISTORY_TITLE);
        let text = d.message.join("\n");
        assert!(text.contains("/p/history.sqlite.corrupt-17"), "{text}");
        assert!(text.contains("Nothing was deleted"), "{text}");
        state.apply(dialog::Button::Cancel.action());
        assert!(state.overlay.is_none());
    }

    #[test]
    fn continue_with_defaults_only_closes() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("keymap.toml"),
            "[global]\n\"app.help\" = 7\n",
        )
        .unwrap();
        let config = lenient(dir.path());
        let mut state = AppState::from_config(&config);
        let active = state.active;
        state.config_broken_at_start(&config);
        assert!(state.overlay.is_some());
        state.apply(dialog::Button::Cancel.action());
        assert!(state.overlay.is_none());
        assert_eq!(state.active, active);
    }

    #[test]
    fn a_partial_reload_applies_only_over_files_already_on_defaults() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config.toml"), "[ui\n").unwrap();
        let start = lenient(dir.path());
        let mut state = AppState::from_config(&start);
        state.config_broken_at_start(&start);
        state.overlay = None;
        // keymap.toml fixed/changed while config.toml is still broken.
        std::fs::write(dir.path().join("keymap.toml"), "[global]\n").unwrap();
        let again = lenient(dir.path());
        assert!(state.partial_applies(&again));
        // A session with nothing broken never applies a partial config.
        let clean = AppState::from_config(&lenient(tempfile::tempdir().unwrap().path()));
        assert!(!clean.partial_applies(&again));
        // Repaired: the notice ends.
        state.config_repaired();
        assert!(state.config_broken.is_empty());
    }
}
