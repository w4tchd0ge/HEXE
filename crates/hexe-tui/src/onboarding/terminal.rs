//! "Your terminal" (Q9, `docs/ux/onboarding.md` §6): the first-start step
//! where hexe shows the terminal it detected, preselected and marked
//! `(detected · …)`, and the user may pick another.
//!
//! It follows the authorized-use statement (the walkthrough suspends after
//! its step 1 and resumes at step 2 when this closes) and is reopened by
//! `terminal.choose` (palette, help). This module is the state and the
//! input (pure, testable); drawing is [`crate::ui::onboarding::terminal`].
//! Input reaches it only as [`Action`]s: the dialog reads `[list]` then
//! `[global]` (arrows / `j` `k` move, `Enter` uses, `Esc` keeps auto, `Tab`
//! walks the boxes and buttons); every control is a [`TermCmd`].
//!
//! What a close writes ([`Write`]) follows §6.3: skipping, or accepting the
//! detected row as it stands, writes only `[startup] terminal_seen`; a row
//! the user changed to writes `[ui] terminal` and `[ui] multiplexer` too.

use crate::action::{Action, ScrollDir};
use crate::hit::HitTarget;
use crate::onboarding::Walkthrough;
use crate::terminal::profile::{
    Detection, Multiplexer, MultiplexerSetting, TerminalId, TerminalSetting,
};

/// A control of the dialog. Only [`TermCmd::Choose`] is bindable; the rest
/// carry its mouse paths and are handled only while it is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TermCmd {
    /// Open the dialog (palette, help).
    Choose,
    /// Highlight a row (a click).
    Select(TerminalId),
    /// Use a row (a double click).
    UseRow(TerminalId),
    /// Tick or untick a multiplexer box.
    Toggle(Multiplexer),
    /// `[ Use this ]`.
    Use,
    /// `[ Keep auto ]` / `[ Use auto ]`.
    KeepAuto,
}

impl TermCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<TermCmd> {
        vec![TermCmd::Choose]
    }

    /// Keymap id, title and category.
    pub fn meta(&self) -> (&'static str, &'static str, crate::action::Category) {
        use crate::action::Category as C;
        match self {
            TermCmd::Choose => ("terminal.choose", "Choose your terminal", C::App),
            TermCmd::Select(_) => ("terminal.select", "Highlight terminal", C::Mouse),
            TermCmd::UseRow(_) => ("terminal.use_row", "Use terminal", C::Mouse),
            TermCmd::Toggle(_) => ("terminal.toggle", "Tick multiplexer", C::Mouse),
            TermCmd::Use => ("terminal.use", "Use this terminal", C::Mouse),
            TermCmd::KeepAuto => ("terminal.keep_auto", "Skip (keep auto)", C::Mouse),
        }
    }
}

/// Where `Tab` stands in the dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    /// The list of terminals.
    List,
    /// A multiplexer box.
    Box(Multiplexer),
    /// `[ Use this ]`.
    Use,
    /// `[ Keep auto ]`.
    KeepAuto,
}

/// What closing writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Write {
    /// Nothing (a reopen left as it was).
    Nothing,
    /// Only `[startup] terminal_seen = true`.
    Seen,
    /// `[ui] terminal` and `[ui] multiplexer` (and `terminal_seen`).
    Choice(TerminalSetting, MultiplexerSetting),
}

/// Result of feeding the dialog an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Stay open.
    Open,
    /// Close, writing this.
    Close(Write),
    /// Close (keeping auto as for `Esc`) and run this action (palette, quit).
    Run(Action),
}

/// The dialog's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalChoice {
    /// The highlighted row.
    pub cursor: TerminalId,
    /// The ticked box (at most one: hexe runs under one multiplexer).
    pub multiplexer: Option<Multiplexer>,
    /// What detection found when it opened.
    pub detected: Detection,
    /// `[ui] terminal` when it opened.
    pub setting: TerminalSetting,
    /// `[ui] multiplexer` when it opened.
    pub mux_setting: MultiplexerSetting,
    /// Opened by the first start (not `terminal.choose`).
    pub first_start: bool,
    /// The cursor or a box was moved by the user.
    pub moved: bool,
    /// Where `Tab` stands.
    pub focus: Focus,
    /// First row of the list window shown.
    pub scroll: usize,
    /// Rows of the list window in the last frame.
    pub window: usize,
    /// The walkthrough to resume when this closes (first start).
    pub resume: Option<Walkthrough>,
}

impl TerminalChoice {
    /// The dialog over `detected`, with the current settings selected (the
    /// detected row and boxes when both are `auto`).
    pub fn new(
        detected: Detection,
        setting: TerminalSetting,
        mux_setting: MultiplexerSetting,
        first_start: bool,
    ) -> Self {
        let cursor = match setting {
            TerminalSetting::Fixed(t) => t,
            TerminalSetting::Auto => detected.terminal,
        };
        let multiplexer = match mux_setting {
            MultiplexerSetting::Auto => detected.multiplexer,
            MultiplexerSetting::None => None,
            MultiplexerSetting::Fixed(m) => Some(m),
        };
        Self {
            cursor,
            multiplexer,
            detected,
            setting,
            mux_setting,
            first_start,
            moved: false,
            focus: Focus::List,
            scroll: 0,
            window: TerminalId::ALL.len(),
            resume: None,
        }
    }

    /// Both settings are `auto`.
    pub fn is_auto(&self) -> bool {
        self.setting == TerminalSetting::Auto && self.mux_setting == MultiplexerSetting::Auto
    }

    /// The second button's label: skipping the first-start question (auto
    /// stays), or going (back) to auto on a reopen.
    pub fn auto_label(&self) -> &'static str {
        if self.first_start {
            "[ Skip ]"
        } else {
            "[ Use auto ]"
        }
    }

    /// Records the last frame's list window (`rows` tall) and keeps the
    /// cursor inside it.
    pub fn laid_out(&mut self, rows: usize) {
        self.window = rows.max(1);
        self.follow();
    }

    fn follow(&mut self) {
        let i = self.cursor.index();
        let max = TerminalId::ALL.len().saturating_sub(self.window);
        if i < self.scroll {
            self.scroll = i;
        } else if i >= self.scroll + self.window {
            self.scroll = i + 1 - self.window;
        }
        self.scroll = self.scroll.min(max);
    }

    /// A3: the scroll bar shows the list from `offset` (`view` rows); the
    /// cursor comes along into the view. It is not a choice: `moved` stays.
    fn scroll_to(&mut self, offset: usize, view: usize) {
        let last = TerminalId::ALL.len().saturating_sub(1);
        let max = TerminalId::ALL.len().saturating_sub(self.window);
        self.scroll = offset.min(max);
        let end = self
            .scroll
            .saturating_add(view.max(1) - 1)
            .min(last)
            .max(self.scroll);
        let to = self.cursor.index().clamp(self.scroll, end);
        if let Some(t) = TerminalId::ALL.get(to) {
            self.cursor = *t;
        }
    }

    fn move_by(&mut self, delta: isize) {
        let last = TerminalId::ALL.len().saturating_sub(1);
        let i = isize::try_from(self.cursor.index()).unwrap_or(0);
        let max = isize::try_from(last).unwrap_or(0);
        let to = usize::try_from(i.saturating_add(delta).clamp(0, max)).unwrap_or(0);
        self.select(TerminalId::ALL.get(to).copied().unwrap_or_default());
    }

    fn select(&mut self, t: TerminalId) {
        if t != self.cursor {
            self.moved = true;
        }
        self.cursor = t;
        self.focus = Focus::List;
        self.follow();
    }

    fn toggle(&mut self, m: Multiplexer) {
        self.moved = true;
        self.multiplexer = if self.multiplexer == Some(m) {
            None
        } else {
            Some(m)
        };
        self.focus = Focus::Box(m);
    }

    /// The focus order of `Tab`.
    fn focus_ring() -> Vec<Focus> {
        let mut v = vec![Focus::List];
        v.extend(Multiplexer::ALL.into_iter().map(Focus::Box));
        v.extend([Focus::Use, Focus::KeepAuto]);
        v
    }

    fn cycle(&mut self, forward: bool) {
        let ring = Self::focus_ring();
        let n = ring.len();
        let i = ring.iter().position(|f| *f == self.focus).unwrap_or(0);
        let to = if forward {
            (i + 1) % n
        } else {
            (i + n - 1) % n
        };
        self.focus = ring.get(to).copied().unwrap_or(Focus::List);
    }

    /// `[ Use this ]`: what it writes for the highlighted row and boxes.
    pub fn use_write(&self) -> Write {
        let picked = (self.cursor, self.multiplexer);
        let target = if picked == (self.detected.terminal, self.detected.multiplexer) {
            // The detected row as it stands keeps following detection.
            (TerminalSetting::Auto, MultiplexerSetting::Auto)
        } else {
            (
                TerminalSetting::Fixed(self.cursor),
                MultiplexerSetting::explicit(self.multiplexer),
            )
        };
        if target == (self.setting, self.mux_setting) {
            self.seen_or_nothing()
        } else {
            Write::Choice(target.0, target.1)
        }
    }

    /// `[ Keep auto ]` / `[ Use auto ]`.
    pub fn auto_write(&self) -> Write {
        if self.is_auto() {
            self.seen_or_nothing()
        } else {
            Write::Choice(TerminalSetting::Auto, MultiplexerSetting::Auto)
        }
    }

    /// `Esc`: the first start keeps auto (and is not asked again); a reopen
    /// changes nothing.
    pub fn cancel_write(&self) -> Write {
        self.seen_or_nothing()
    }

    fn seen_or_nothing(&self) -> Write {
        if self.first_start {
            Write::Seen
        } else {
            Write::Nothing
        }
    }

    fn confirm(&mut self) -> Outcome {
        match self.focus {
            Focus::List | Focus::Use => Outcome::Close(self.use_write()),
            Focus::Box(m) => {
                self.toggle(m);
                Outcome::Open
            }
            Focus::KeepAuto => Outcome::Close(self.auto_write()),
        }
    }

    fn command(&mut self, cmd: TermCmd) -> Outcome {
        match cmd {
            TermCmd::Choose => {}
            TermCmd::Select(t) => self.select(t),
            TermCmd::UseRow(t) => {
                self.select(t);
                return Outcome::Close(self.use_write());
            }
            TermCmd::Toggle(m) => self.toggle(m),
            TermCmd::Use => return Outcome::Close(self.use_write()),
            TermCmd::KeepAuto => return Outcome::Close(self.auto_write()),
        }
        Outcome::Open
    }

    /// Handles an action while the dialog is open; it traps everything.
    pub fn handle(&mut self, action: &Action) -> Outcome {
        let page = isize::try_from(self.window.saturating_sub(1).max(1)).unwrap_or(1);
        match action {
            Action::Terminal(cmd) => return self.command(*cmd),
            Action::Confirm => return self.confirm(),
            Action::Cancel => return Outcome::Close(self.cancel_write()),
            Action::CommandPalette | Action::Quit => return Outcome::Run(action.clone()),
            Action::FocusNext => self.cycle(true),
            Action::FocusPrev => self.cycle(false),
            Action::ScrollUp => self.move_by(-1),
            Action::ScrollDown => self.move_by(1),
            Action::PageUp => self.move_by(-page),
            Action::PageDown => self.move_by(page),
            Action::ScrollTop => self.move_by(isize::MIN / 2),
            Action::ScrollBottom => self.move_by(isize::MAX / 2),
            Action::ScrollTo { offset, view, .. } => self.scroll_to(*offset, *view),
            Action::Scroll { at, dir } if at.target != Some(HitTarget::Backdrop) => match dir {
                ScrollDir::Up => self.move_by(-1),
                ScrollDir::Down => self.move_by(1),
                ScrollDir::Left | ScrollDir::Right => {}
            },
            // A click outside does nothing: a stray click must not lose the
            // first-start question.
            _ => {}
        }
        Outcome::Open
    }
}

/// What `terminal`'s profile sets, as the "This sets" parts (§6.3): keys ·
/// pictures · colour (· plain glyphs). Empty for Other (nothing is set).
pub fn sets_parts(terminal: TerminalId) -> Vec<String> {
    let Some(p) = terminal.profile() else {
        return Vec::new();
    };
    let keys = if p.kitty_keyboard {
        "modified keys work"
    } else {
        "alternate keys first"
    };
    let depth = match p.depth {
        crate::theme::Depth::TrueColor => "truecolor",
        crate::theme::Depth::C256 => "256",
        crate::theme::Depth::C16 => "16",
        crate::theme::Depth::None => "none",
    };
    let mut v = vec![
        keys.to_owned(),
        format!("pictures: {}", p.pictures.title()),
        format!("colour: {depth}"),
    ];
    if p.glyphs == crate::shell::glyphs::Glyphs::Plain {
        v.push("plain glyphs".to_owned());
    }
    v
}

/// The "This sets" line for `terminal` in its three lengths, longest
/// first (§6.3): the full parts, a shorter wording of the same facts, and
/// the bare topics. The dialog draws the longest that fits whole, so a
/// narrow dialog never cuts a word.
pub fn sets_forms(terminal: TerminalId) -> [String; 3] {
    let Some(p) = terminal.profile() else {
        return [
            "This sets: nothing; every auto follows the environment".to_owned(),
            "This sets: nothing (auto follows the environment)".to_owned(),
            "This sets: nothing".to_owned(),
        ];
    };
    let plain = p.glyphs == crate::shell::glyphs::Glyphs::Plain;
    let keys = if p.kitty_keyboard {
        "modified keys"
    } else {
        "alternate keys"
    };
    let pictures = match p.pictures {
        crate::terminal::profile::Pictures::HalfBlocks => "half-block pictures".to_owned(),
        other => format!("{} pictures", other.title()),
    };
    let depth = match p.depth {
        crate::theme::Depth::TrueColor => "truecolor",
        crate::theme::Depth::C256 => "256 colours",
        crate::theme::Depth::C16 => "16 colours",
        crate::theme::Depth::None => "no colour",
    };
    let mut medium = vec![keys.to_owned(), pictures, depth.to_owned()];
    let mut short = vec!["keys", "pictures", "colour"];
    if plain {
        medium.push("plain glyphs".to_owned());
        short.push("glyphs");
    }
    [
        format!("This sets: {}", sets_parts(terminal).join(" · ")),
        format!("This sets: {}", medium.join(" · ")),
        format!("This sets: {}", short.join(" · ")),
    ]
}

#[cfg(test)]
mod tests;
