//! The Messages panel, app side (`docs/ux/no-dashboard.md`): what is kept,
//! and the panel's keys and buttons.

use super::{AppState, Overlay};
use crate::action::{Action, ScrollDir};
use crate::hit::HitTarget;
use crate::messages::{MessagesCmd, MessagesPanel};
use crate::shell::stats_bar;
use crate::toast::ToastLevel;
use crate::tutorial::model::Moment;

impl AppState {
    /// Keeps a warning or an error for the Messages panel. Called where a
    /// message is given, once for each, whether its toast shows now, waits
    /// or gives way to a graver one.
    pub(super) fn keep_message(&mut self, text: &str, level: ToastLevel) {
        if !matches!(level, ToastLevel::Warn | ToastLevel::Error) {
            return;
        }
        let at = stats_bar::clock(crate::tools::wall_now(), stats_bar::local_offset());
        let first = self.messages.is_empty();
        let added = self.messages.record(text, level, at);
        if first {
            self.offer_tip(Moment::MessageKept);
        }
        let visible = self.messages_visible();
        if let Some(Overlay::Messages(p)) = &mut self.overlay {
            if added {
                p.row_added(self.messages.len(), visible);
            }
        }
        self.messages_read();
        self.dirty = true;
    }

    /// Rows the open panel shows at once.
    fn messages_visible(&self) -> usize {
        let screen = self
            .overlay_screen()
            .unwrap_or_else(|| ratatui::layout::Rect::new(0, 0, 80, 24));
        crate::ui::messages::visible_rows(crate::ui::messages::panel(screen, self.messages.len()))
    }

    /// The messages are read once the newest one is on screen.
    fn messages_read(&mut self) {
        if matches!(&self.overlay, Some(Overlay::Messages(p)) if p.top == 0) {
            self.messages.mark_read();
        }
    }

    /// Runs a [`MessagesCmd`] with the panel closed.
    pub(super) fn messages_command(&mut self, cmd: MessagesCmd) {
        match cmd {
            MessagesCmd::Show => {
                self.messages.mark_read();
                self.overlay = Some(Overlay::Messages(MessagesPanel::default()));
                self.dirty = true;
            }
            // From the palette, which took the panel's place: open it, with
            // the newest message selected, and go on there.
            MessagesCmd::ShowLog | MessagesCmd::Copy => {
                self.messages_command(MessagesCmd::Show);
                self.messages_action(Action::Messages(cmd));
            }
            MessagesCmd::Close => {}
        }
    }

    /// Handles an action while the panel holds the focus.
    pub(super) fn messages_action(&mut self, action: Action) {
        let len = self.messages.len();
        let visible = self.messages_visible();
        let Some(Overlay::Messages(p)) = &mut self.overlay else {
            return;
        };
        self.dirty = true;
        let page = isize::try_from(visible.max(1)).unwrap_or(isize::MAX);
        match &action {
            Action::Cancel
            | Action::Messages(MessagesCmd::Close | MessagesCmd::Show)
            | Action::ContextMenuAt(_) => self.overlay = None,
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at)
                if matches!(at.target, None | Some(HitTarget::Backdrop)) =>
            {
                self.overlay = None;
            }
            Action::ScrollUp => p.step(-1, len, visible),
            Action::ScrollDown => p.step(1, len, visible),
            Action::Scroll { dir, .. } => {
                let d = if matches!(dir, ScrollDir::Down) {
                    1
                } else {
                    -1
                };
                p.step(d, len, visible);
            }
            Action::ScrollTo { offset, view, .. } => {
                let last = len.saturating_sub(1);
                p.top = (*offset).min(last);
                let end = p.top.saturating_add(view.saturating_sub(1)).min(last);
                p.selected = p.selected.clamp(p.top, end.max(p.top));
            }
            Action::PageUp => p.step(-page, len, visible),
            Action::PageDown => p.step(page, len, visible),
            Action::ScrollTop => p.step(isize::MIN / 2, len, visible),
            Action::ScrollBottom => p.step(isize::MAX / 2, len, visible),
            Action::ActivateMenuRow { level: 0, row } => {
                p.selected = (*row).min(len.saturating_sub(1));
                p.reveal(len, visible);
            }
            Action::Copy | Action::Messages(MessagesCmd::Copy) => {
                let text = self.messages.get(p.selected).map(|m| m.text.clone());
                if let Some(text) = text {
                    self.copy_text(text, "Copied", "message");
                }
            }
            Action::Messages(MessagesCmd::ShowLog) => match crate::logging::current_file() {
                Some(path) => {
                    let path = path.to_string_lossy().into_owned();
                    let shown = crate::ui::escape::escaped_text(&path);
                    p.log = Some(format!("Log file: {shown}"));
                    self.copy_text(path, "Copied", "log file path");
                }
                None => p.log = Some("No log file is written in this session".to_owned()),
            },
            // Deliberate global chords still work and replace the panel.
            Action::CommandPalette | Action::Help | Action::Quit => {
                self.overlay = None;
                self.apply_global(action);
            }
            Action::Apprentice(crate::apprentice::ApprenticeCmd::Halt) => self.apprentice_halt(),
            // Anything else is ignored: no fall-through to the pane.
            _ => {}
        }
        self.messages_read();
    }
}
