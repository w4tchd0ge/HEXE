//! Jump mode in the app: its keys and mouse, and what landing does.

use crossterm::event::{Event, KeyEventKind, MouseButton, MouseEventKind};
use ratatui::layout::Position;

use super::{Jump, JumpCmd, Landing, Target, LOST};
use crate::action::{Action, MouseAt};
use crate::app::AppState;
use crate::hit::HitMap;
use crate::keymap::chord::Key as KeyName;
use crate::keymap::{KeyChord, Mods};

/// What jump mode makes of a terminal event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Taken {
    /// Not its event: the app handles it as ever.
    No,
    /// Swallowed.
    Drop,
    /// This action.
    Act(Action),
}

impl AppState {
    /// Jump mode's say over a terminal event, before the keymap and the
    /// hit map: while the labels are up every key and press is its own.
    pub(crate) fn jump_event(&self, event: &Event) -> Taken {
        let Some(jump) = &self.jump else {
            return Taken::No;
        };
        let act = |cmd| Taken::Act(Action::Jump(cmd));
        match (jump, event) {
            (Jump::Lost(until), Event::Key(_)) if self.now() < *until => Taken::Drop,
            (Jump::Lost(_), _) => Taken::No,
            (_, Event::Key(k)) if crate::input::is_modifier_only(k) => Taken::Drop,
            (Jump::Held(_), Event::Key(k)) => {
                if k.kind == KeyEventKind::Release {
                    return Taken::No;
                }
                let bound =
                    KeyChord::from_key_event(k).and_then(|c| self.keymap.lookup(&[], &c).cloned());
                match bound {
                    // A held Enter presses once.
                    Some(Action::Confirm) if k.kind == KeyEventKind::Repeat => Taken::Drop,
                    Some(Action::Confirm) => act(JumpCmd::Press),
                    Some(Action::Cancel) => act(JumpCmd::End),
                    _ => Taken::No,
                }
            }
            (Jump::Held(_), _) => Taken::No,
            (_, Event::Key(k)) => {
                // The key that put the labels up may still be down.
                if k.kind != KeyEventKind::Press {
                    return Taken::Drop;
                }
                match KeyChord::from_key_event(k) {
                    Some(KeyChord {
                        key: KeyName::Char(c),
                        mods,
                    }) if !(mods.ctrl || mods.alt || mods.super_) => {
                        act(JumpCmd::Type(c.to_ascii_lowercase()))
                    }
                    _ => act(JumpCmd::End),
                }
            }
            (_, Event::Mouse(m)) => match m.kind {
                MouseEventKind::Down(MouseButton::Left) => {
                    let at = Position::new(m.column, m.row);
                    let on = jump.shown().iter().position(|l| {
                        let cells = u16::try_from(l.label.len()).unwrap_or(1);
                        at.y == l.target.at.y
                            && (l.target.at.x..l.target.at.x.saturating_add(cells)).contains(&at.x)
                    });
                    match on.and_then(|i| u16::try_from(i).ok()) {
                        Some(i) => act(JumpCmd::Land(i)),
                        None => act(JumpCmd::End),
                    }
                }
                MouseEventKind::Down(_) => act(JumpCmd::End),
                _ => Taken::Drop,
            },
            (_, Event::Paste(_)) => act(JumpCmd::End),
            _ => Taken::No,
        }
    }

    /// A jump mode command.
    pub(crate) fn jump_command(&mut self, cmd: JumpCmd) {
        let was = self.jump.take();
        match (cmd, was) {
            (JumpCmd::Start, was) => {
                let on = was.is_some_and(|j| j.picking());
                if !on && !self.screen_too_small() {
                    self.jump = Some(Jump::Asked);
                }
            }
            (
                JumpCmd::Type(c),
                Some(Jump::Pick {
                    shown,
                    typed,
                    windows,
                }),
            ) => {
                let label: String = typed.into_iter().chain([c]).collect();
                if let Some(l) = shown.iter().find(|l| l.label == label) {
                    let target = l.target.clone();
                    self.jump_land(target);
                } else if shown.iter().any(|l| l.label.starts_with(&label)) {
                    self.jump = Some(Jump::Pick {
                        shown,
                        typed: Some(c),
                        windows,
                    });
                }
            }
            (JumpCmd::Land(i), Some(jump)) => {
                if let Some(l) = jump.shown().get(usize::from(i)) {
                    self.jump_land(l.target.clone());
                }
            }
            (JumpCmd::Press, Some(Jump::Held(t))) => {
                if let Landing::Hold(action) = t.landing {
                    self.apply(*action);
                }
            }
            _ => {}
        }
    }

    /// Goes to `t`: focuses, selects or shows it, or holds the button.
    fn jump_land(&mut self, t: Target) {
        let click = Action::Click(MouseAt {
            column: t.click.x,
            row: t.click.y,
            target: Some(t.hit.clone()),
            mods: Mods::NONE,
        });
        match t.landing.clone() {
            // Over the view the pane takes the focus and nothing else: a
            // click would move an editor's caret.
            Landing::Pane(tool, pane) if self.overlay.is_none() && self.scry.is_none() => {
                self.rail.focused = false;
                if tool == self.active {
                    if let Some(tool) = self.tools.view_mut(tool) {
                        tool.focus_pane(pane);
                    }
                }
            }
            Landing::Pane(..) | Landing::Click => self.apply(click),
            Landing::Go(action) => self.apply(*action),
            Landing::Hold(_) => {
                // A dialog's own button takes the dialog's focus with the
                // press; nothing fires before the release.
                if matches!(t.hit, crate::hit::HitTarget::ReleaseButton(_)) {
                    self.apply(click);
                }
                self.jump = Some(Jump::Held(Box::new(t)));
            }
        }
    }

    /// The screen is not the one the labels were given for.
    pub(crate) fn jump_lost(&mut self) {
        if matches!(self.jump, Some(Jump::Lost(_)) | None) {
            return;
        }
        self.jump = Some(Jump::Lost(self.now() + LOST));
        self.dirty = true;
    }

    /// Learns what the frame just drawn shows of jump mode.
    pub(crate) fn jump_drawn(&mut self, hits: &HitMap) {
        match &hits.jump {
            Some(Some(next)) => self.jump = Some(next.clone()),
            Some(None) => self.jump_lost(),
            None => {}
        }
    }
}
