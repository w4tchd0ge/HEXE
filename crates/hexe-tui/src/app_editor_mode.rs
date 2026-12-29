//! Vim mode's app side (`docs/ux/editor-vim.md`): the switch, which sets the
//! mode of every message editor at once and saves `[editor] mode` through
//! the Settings queue (the reload that follows agrees), and what an editor
//! in vim mode asks of the app: the clipboard and the find bar are not its
//! own.

use super::AppState;
use crate::action::Action;
use crate::config::edit::{EditValue, KeyEdit, SaveError, Saved, SettingsEdit};
use crate::editor::vim::{self, Ask};
use crate::engine::RequestId;
use crate::toast::ToastLevel;

/// `y` of bytes that are no text: the clipboard has no room for them, and
/// `p` would put something else back.
const BINARY_YANK: &str = "Copied with bytes replaced · not UTF-8";

impl AppState {
    /// The mode the config asks for, at startup and after a reload. Only a
    /// change of the key moves the switch.
    pub(super) fn editor_mode_configure(&mut self, vim_mode: bool) {
        match self.editor_mode_set.replace(vim_mode) {
            None => vim::seed(vim_mode),
            Some(was) if was != vim_mode => vim::set(vim_mode),
            Some(_) => {}
        }
    }

    /// `editor.mode_toggle`: HEXE's keys or vim's, at once and in every
    /// editable message; then saved. The tutorial, the Settings preview and
    /// the example project keep it for the session.
    pub(super) fn editor_mode_toggle(&mut self) {
        let on = !vim::on();
        vim::set(on);
        self.dirty = true;
        let shown = self
            .active_tool()
            .and_then(|t| t.focused_editor())
            .is_some_and(|f| f.editor.mode_chip().is_some());
        if !shown {
            // No editor in sight shows its mode: say it.
            let text = if on {
                "Message editors: vim keys"
            } else {
                "Message editors: HEXE keys"
            };
            self.toast(text, ToastLevel::Info);
        }
        let session = self.previewing() || self.tutorial.running() || self.in_example();
        let target = match (&self.config, &self.engine) {
            (Some(c), Some(e)) if !session && !c.dir.as_os_str().is_empty() => {
                Some((c.dir.clone(), e.clone()))
            }
            _ => None,
        };
        let Some((dir, e)) = target else {
            return;
        };
        let mode = if on { "vim" } else { "hexe" };
        let edit = KeyEdit::set(&["editor"], "mode", EditValue::Str(mode.to_owned()));
        let mut edit = SettingsEdit::new(edit, None);
        // Whatever the file holds there becomes the choice.
        edit.force = true;
        self.editor_mode_write = Some(e.save_settings(dir, edit));
    }

    /// The write's answer: a quiet reload on success, a toast when it
    /// failed (the mode holds for this session).
    pub(super) fn editor_mode_saved(
        &mut self,
        request: RequestId,
        result: &Result<Saved, SaveError>,
    ) {
        if self.editor_mode_write != Some(request) {
            return;
        }
        self.editor_mode_write = None;
        match result {
            Ok(_) => {
                if let (Some(e), Some(config)) = (&self.engine, &self.config) {
                    e.reload_config(config.dir.clone());
                }
            }
            Err(SaveError::Superseded) => {}
            Err(err) => {
                tracing::warn!(reason = %err.reason(), "[editor] mode not saved");
                self.toast(
                    "Editor mode not saved · this session only",
                    ToastLevel::Warn,
                );
            }
        }
    }

    /// Runs what the focused editor asked for with its last key.
    pub(super) fn editor_ask(&mut self) {
        let ask = self
            .active_tool()
            .and_then(|t| t.focused_editor())
            .and_then(|f| f.editor.take_ask());
        match ask {
            Some(Ask::Copy(bytes)) => match String::from_utf8(bytes) {
                Ok(text) => {
                    let lines = text.lines().count();
                    let what = if text.ends_with('\n') && lines > 0 {
                        let s = if lines == 1 { "" } else { "s" };
                        format!("{lines} line{s}")
                    } else {
                        format!("{} B", text.len())
                    };
                    self.copy_text(text, "Copied", &what);
                }
                Err(e) => {
                    let text = String::from_utf8_lossy(e.as_bytes()).into_owned();
                    self.copy_text(text, "Copied", "text");
                    self.toast(BINARY_YANK, ToastLevel::Warn);
                }
            },
            Some(Ask::Paste) => self.apply(Action::PasteClipboard),
            Some(Ask::Find(cmd)) => self.apply(Action::Find(cmd)),
            Some(Ask::History { undo, times }) => {
                for _ in 0..times {
                    let before = self.focused_revision();
                    self.apply(if undo { Action::Undo } else { Action::Redo });
                    if self.focused_revision() == before {
                        break;
                    }
                }
            }
            None => {}
        }
    }

    fn focused_revision(&self) -> Option<u64> {
        self.active_tool()
            .and_then(|t| t.focused_editor())
            .map(|f| f.editor.revision())
    }

    /// `Esc` in vim mode with nothing left to leave: what it is everywhere
    /// else.
    pub(crate) fn vim_escape(&self, action: Action) -> Action {
        let idle = || {
            self.active_tool()
                .and_then(|t| t.focused_editor())
                .is_none_or(|f| f.editor.vim_idle())
        };
        if action == Action::VimNormal && idle() {
            Action::Cancel
        } else {
            action
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{App, RealEngine};
    use std::time::Duration;

    /// The switch is written to `[editor] mode`, keeps the rest of the
    /// file, and the reload that follows does not flip it back. A reload
    /// with another value moves it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_switch_is_saved_and_a_changed_key_moves_it() {
        vim::seed(false);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(crate::config::CONFIG_FILE);
        std::fs::write(&file, "# mine\n[mouse]\nhover = false # x\n").unwrap();
        let load = || std::sync::Arc::new(crate::config::load(dir.path()).unwrap());
        let mut app = App::sized(120, 40);
        let _ = app.state.config_loaded(&load(), true);
        app.lens();
        let mut rig = RealEngine::start().await;
        app.attach(&rig);
        let steps = [(true, "vim"), (false, "hexe"), (true, "vim")];
        for (reloads, (on, word)) in steps.into_iter().enumerate() {
            app.act(Action::EditorModeToggle);
            assert_eq!(vim::on(), on);
            assert!(app.state.editor_mode_write.is_some(), "a write is queued");
            // The write, then the reload it asks for (a busy box is slow).
            let mut reloaded = false;
            for _ in 0..100 {
                app.pump(&mut rig, Duration::from_millis(100)).await;
                let seen = rig.seen.iter();
                reloaded = seen
                    .filter(|n| matches!(n, crate::engine::EngineNotice::ConfigLoaded { .. }))
                    .count()
                    > reloads;
                if reloaded {
                    break;
                }
            }
            assert!(reloaded, "{:?}", rig.seen);
            let text = std::fs::read_to_string(&file).unwrap();
            assert!(text.contains(&format!("mode = \"{word}\"")), "{text}");
            assert!(text.starts_with("# mine\n[mouse]\nhover = false # x\n"));
            assert_eq!(vim::on(), on, "after the reload");
        }
        // Another key changes: the switch stays. The key itself: it moves.
        std::fs::write(&file, "[editor]\nmode = \"vim\"\n[mouse]\nhover = true\n").unwrap();
        let _ = app.state.config_loaded(&load(), false);
        assert!(vim::on());
        std::fs::write(&file, "[editor]\nmode = \"hexe\"\n").unwrap();
        let _ = app.state.config_loaded(&load(), false);
        assert!(!vim::on());
        rig.shutdown(Duration::from_secs(3)).await;
        vim::seed(false);
    }

    /// A start with `[editor] mode = "vim"` is in vim mode.
    #[test]
    fn the_config_seeds_the_mode() {
        vim::seed(false);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(crate::config::CONFIG_FILE);
        std::fs::write(&file, "[editor]\nmode = \"vim\"\n").unwrap();
        let config = crate::config::load(dir.path()).unwrap();
        let _state = AppState::from_config(&config);
        assert!(vim::on());
        vim::seed(false);
    }
}
