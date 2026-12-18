//! The plugin consent dialog (PC6, `docs/ux/plugin-views.md` §13.4):
//! HEXE's own question before a directory plugin that asks for access is
//! enabled, or before a running one is granted more.
//!
//! This module is the dialog's state and input; [`crate::ui::consent`]
//! draws it. **Only one place builds it**: the app's handler of a user's
//! enable or review action (`app::consent_app`); nothing at start, no
//! plugin, hook, timer, tutorial step or engine notice can open it
//! (§13.14 guard 2).
//!
//! - `[ Cancel ]` is focused when it opens and is the default of Enter and
//!   Esc; a click outside cancels. No letter accelerators.
//! - Both grant buttons are disarmed for [`ARM`] after it opens: a held
//!   key, a click or a paste in flight cannot grant (§13.4).
//! - A button fires on release inside it (the press only focuses it).
//! - While the engine checks the files and loads, the dialog waits and
//!   takes no input; the app closes it with the answer, or rebuilds it
//!   from the new files when they changed under it.

use std::time::{Duration, Instant};

use hexe_core::plugin::Capability;

use crate::action::Action;
use crate::engine::notice::RequestId;
use crate::engine::plugin_packages::ConsentInfo;
use crate::hit::HitTarget;
use crate::keymap::chord::Key;

/// How long both grant buttons ignore presses after the dialog opens.
pub const ARM: Duration = Duration::from_millis(400);
/// Smallest terminal the dialog opens in (below: the enable says the
/// terminal is too small; nothing is asked or written).
pub const MIN_SIZE: (u16, u16) = (60, 16);

/// One of the dialog's buttons, least to most access.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Btn {
    /// Closes; nothing written, nothing loaded.
    Cancel,
    /// Loads with no gated capability (records `granted = []`).
    Without,
    /// Grants every listed capability that can be granted, and loads (on
    /// a review: grants, no load).
    Grant,
}

impl Btn {
    /// The index its mouse action carries.
    pub fn index(self) -> u8 {
        match self {
            Btn::Cancel => 0,
            Btn::Without => 1,
            Btn::Grant => 2,
        }
    }

    /// The button of index `n`.
    pub fn from_index(n: u8) -> Option<Self> {
        match n {
            0 => Some(Btn::Cancel),
            1 => Some(Btn::Without),
            2 => Some(Btn::Grant),
            _ => None,
        }
    }
}

/// What feeding the dialog an action asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Still open.
    Open,
    /// Cancelled: close, nothing written.
    Cancel,
    /// `[ Enable without these ]`.
    Without,
    /// `[ Grant and enable ]` / `[ Grant ]`.
    Grant,
}

/// How the dialog fits the terminal, from [`crate::ui::consent::layout`]:
/// what the keys need to know.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Fit {
    /// The buttons are stacked (up/down move between them).
    pub stacked: bool,
    /// The furthest body scroll.
    pub max_scroll: u16,
    /// The body rows a page key moves.
    pub page: u16,
}

/// The open consent dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsentDialog {
    /// What it asks about, pinned to a hash.
    pub info: ConsentInfo,
    /// The focused button.
    pub focus: Btn,
    /// First body row shown.
    pub scroll: u16,
    /// When it opened (or was rebuilt).
    pub opened: Instant,
    /// The engine request it waits on after a grant press.
    pub waiting: Option<RequestId>,
    /// The frame after [`ARM`] was asked for (the grant buttons are drawn
    /// live without waiting for an input).
    pub arm_drawn: bool,
}

impl ConsentDialog {
    /// A dialog about `info`, opened at `now`. Private to the app's enable
    /// and review handler (§13.14 guard 2).
    pub(crate) fn new(info: ConsentInfo, now: Instant) -> Self {
        Self {
            info,
            focus: Btn::Cancel,
            scroll: 0,
            opened: now,
            waiting: None,
            arm_drawn: false,
        }
    }

    /// The dialog rebuilt from `info` (the files changed while it was
    /// open): the re-ask opening, `[ Cancel ]` focused, disarmed again.
    pub(crate) fn rebuilt(&mut self, info: ConsentInfo, now: Instant) {
        *self = Self::new(info, now);
    }

    /// The buttons, left to right.
    pub fn buttons(&self) -> Vec<Btn> {
        if self.info.review {
            vec![Btn::Cancel, Btn::Grant]
        } else {
            vec![Btn::Cancel, Btn::Without, Btn::Grant]
        }
    }

    /// A button's label.
    pub fn label(&self, b: Btn) -> &'static str {
        match (b, self.info.review) {
            (Btn::Cancel, _) => "Cancel",
            (Btn::Without, _) => "Enable without these",
            (Btn::Grant, true) => "Grant",
            (Btn::Grant, false) => "Grant and enable",
        }
    }

    /// True once the grant buttons take presses (after [`ARM`]).
    pub fn armed(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.opened) >= ARM
    }

    /// The capabilities a grant gives: every listed one this build can
    /// grant.
    pub fn grantable(&self) -> Vec<Capability> {
        self.info
            .asks
            .iter()
            .filter(|c| c.available())
            .cloned()
            .collect()
    }

    /// The focus moved by one, wrapping.
    fn step(&mut self, forward: bool) {
        let order = self.buttons();
        let n = order.len().max(1);
        let at = order.iter().position(|b| *b == self.focus).unwrap_or(0);
        let next = if forward {
            (at + 1) % n
        } else {
            (at + n - 1) % n
        };
        self.focus = order.get(next).copied().unwrap_or(Btn::Cancel);
    }

    /// Presses `b` at `now`: a grant button before [`ARM`] does nothing.
    fn press(&self, b: Btn, now: Instant) -> Outcome {
        match b {
            Btn::Cancel => Outcome::Cancel,
            _ if !self.armed(now) => Outcome::Open,
            Btn::Without => Outcome::Without,
            Btn::Grant => Outcome::Grant,
        }
    }

    /// Scrolls the body by `delta` rows within `fit`.
    fn scroll_by(&mut self, delta: i32, fit: Fit) {
        let at = i32::from(self.scroll).saturating_add(delta);
        self.scroll = u16::try_from(at.clamp(0, i32::from(fit.max_scroll))).unwrap_or(0);
    }

    /// Handles `action` at `now` with the dialog laid out as `fit`.
    /// While it waits on the engine every action is swallowed.
    pub fn handle(&mut self, action: &Action, now: Instant, fit: Fit) -> Outcome {
        use crate::action::ScrollDir;
        if self.waiting.is_some() {
            return Outcome::Open;
        }
        self.scroll = self.scroll.min(fit.max_scroll);
        let page = i32::from(fit.page.max(1));
        match action {
            Action::Cancel => Outcome::Cancel,
            Action::Confirm => self.press(self.focus, now),
            Action::FocusNext => {
                self.step(true);
                Outcome::Open
            }
            Action::FocusPrev => {
                self.step(false);
                Outcome::Open
            }
            Action::PageUp => {
                self.scroll_by(-page, fit);
                Outcome::Open
            }
            Action::PageDown => {
                self.scroll_by(page, fit);
                Outcome::Open
            }
            Action::ScrollUp => {
                self.scroll_by(-1, fit);
                Outcome::Open
            }
            // A3: the body's scroll bar (it scrolls; it presses nothing).
            Action::ScrollTo { offset, .. } => {
                self.scroll = u16::try_from(*offset)
                    .unwrap_or(u16::MAX)
                    .min(fit.max_scroll);
                Outcome::Open
            }
            Action::ScrollDown => {
                self.scroll_by(1, fit);
                Outcome::Open
            }
            Action::Scroll { dir, .. } => {
                match dir {
                    ScrollDir::Up => self.scroll_by(-1, fit),
                    ScrollDir::Down => self.scroll_by(1, fit),
                    ScrollDir::Left | ScrollDir::Right => {}
                }
                Outcome::Open
            }
            Action::Key(chord) if !(chord.mods.ctrl || chord.mods.alt || chord.mods.super_) => {
                match chord.key {
                    Key::Left => self.step(false),
                    Key::Right => self.step(true),
                    Key::Up if fit.stacked => self.step(false),
                    Key::Down if fit.stacked => self.step(true),
                    Key::Up => self.scroll_by(-1, fit),
                    Key::Down => self.scroll_by(1, fit),
                    Key::PageUp => self.scroll_by(-page, fit),
                    Key::PageDown => self.scroll_by(page, fit),
                    _ => {}
                }
                Outcome::Open
            }
            // A press on a button focuses it (a grant button only once
            // armed); its release fires it.
            Action::Click(at) | Action::DoubleClick(at) | Action::TripleClick(at) => {
                match &at.target {
                    Some(HitTarget::ReleaseButton(a)) => {
                        if let Action::ConsentButton(n) = **a {
                            if let Some(b) = Btn::from_index(n) {
                                if b == Btn::Cancel || self.armed(now) {
                                    self.focus = b;
                                }
                            }
                        }
                        Outcome::Open
                    }
                    // Outside the dialog: the same as Cancel (and the
                    // click goes nowhere else).
                    Some(HitTarget::Backdrop) => Outcome::Cancel,
                    _ => Outcome::Open,
                }
            }
            // The release inside a button.
            Action::ConsentButton(n) => match Btn::from_index(*n) {
                Some(b) if self.buttons().contains(&b) => self.press(b, now),
                _ => Outcome::Open,
            },
            _ => Outcome::Open,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::MouseAt;
    use crate::keymap::{KeyChord, Mods};
    use hexe_core::plugin::package::PluginHash;

    pub(crate) fn info(asks: Vec<Capability>) -> ConsentInfo {
        ConsentInfo {
            id: "acme.oast".into(),
            name: "Acme OAST".into(),
            version: "0.3.0".into(),
            api: "1.6".into(),
            folder: "acme-oast".into(),
            description: "Oracle provider for Acme's interaction server".into(),
            asks,
            hash: PluginHash([7; 32]),
            reask: false,
            review: false,
        }
    }

    fn at(target: HitTarget) -> MouseAt {
        MouseAt {
            column: 0,
            row: 0,
            target: Some(target),
            mods: Mods::NONE,
        }
    }

    #[test]
    fn cancel_is_focused_and_the_default_of_enter_and_esc() {
        let t0 = Instant::now();
        let mut d = ConsentDialog::new(info(vec![Capability::Secrets]), t0);
        let later = t0 + ARM;
        assert_eq!(d.focus, Btn::Cancel);
        assert_eq!(
            d.handle(&Action::Confirm, later, Fit::default()),
            Outcome::Cancel
        );
        assert_eq!(
            d.handle(&Action::Cancel, later, Fit::default()),
            Outcome::Cancel
        );
        assert_eq!(
            d.handle(
                &Action::Click(at(HitTarget::Backdrop)),
                later,
                Fit::default()
            ),
            Outcome::Cancel
        );
        assert_eq!(d.buttons(), [Btn::Cancel, Btn::Without, Btn::Grant]);
    }

    #[test]
    fn grant_buttons_ignore_presses_until_armed() {
        let t0 = Instant::now();
        let mut d = ConsentDialog::new(info(vec![Capability::Secrets]), t0);
        let soon = t0 + Duration::from_millis(100);
        d.handle(&Action::FocusNext, soon, Fit::default());
        d.handle(&Action::FocusNext, soon, Fit::default());
        assert_eq!(d.focus, Btn::Grant);
        assert_eq!(
            d.handle(&Action::Confirm, soon, Fit::default()),
            Outcome::Open
        );
        assert_eq!(
            d.handle(&Action::ConsentButton(2), soon, Fit::default()),
            Outcome::Open
        );
        // A press on a disarmed grant button does not move focus.
        d.focus = Btn::Cancel;
        let press = Action::Click(at(HitTarget::ReleaseButton(Box::new(
            Action::ConsentButton(1),
        ))));
        d.handle(&press, soon, Fit::default());
        assert_eq!(d.focus, Btn::Cancel);
        let later = t0 + ARM;
        d.handle(&press, later, Fit::default());
        assert_eq!(d.focus, Btn::Without);
        assert_eq!(
            d.handle(&Action::Confirm, later, Fit::default()),
            Outcome::Without
        );
        assert_eq!(
            d.handle(&Action::ConsentButton(2), later, Fit::default()),
            Outcome::Grant
        );
    }

    #[test]
    fn no_letter_answers_it_and_a_review_has_two_buttons() {
        let t0 = Instant::now();
        let later = t0 + ARM;
        let mut d = ConsentDialog::new(info(vec![Capability::Secrets]), t0);
        for c in ['y', 'g', 'e', 'n'] {
            let key = Action::Key(KeyChord::new(Mods::NONE, Key::Char(c)));
            assert_eq!(d.handle(&key, later, Fit::default()), Outcome::Open);
        }
        let mut r = info(vec![Capability::Secrets]);
        r.review = true;
        let d = ConsentDialog::new(r, t0);
        assert_eq!(d.buttons(), [Btn::Cancel, Btn::Grant]);
        assert_eq!(d.label(Btn::Grant), "Grant");
    }

    #[test]
    fn waiting_swallows_everything_and_scroll_is_clamped() {
        let t0 = Instant::now();
        let later = t0 + ARM;
        let mut d = ConsentDialog::new(info(vec![Capability::Secrets]), t0);
        let fit = Fit {
            stacked: true,
            max_scroll: 3,
            page: 2,
        };
        d.handle(&Action::PageDown, later, fit);
        d.handle(&Action::PageDown, later, fit);
        assert_eq!(d.scroll, 3);
        let down = Action::Key(KeyChord::new(Mods::NONE, Key::Down));
        d.handle(&down, later, fit);
        assert_eq!(d.focus, Btn::Without, "stacked: down moves the focus");
        d.waiting = Some(RequestId::default());
        assert_eq!(d.handle(&Action::Cancel, later, fit), Outcome::Open);
    }

    #[test]
    fn only_available_capabilities_are_granted() {
        let d = ConsentDialog::new(
            info(vec![
                Capability::Secrets,
                Capability::Send,
                Capability::Exec,
            ]),
            Instant::now(),
        );
        assert_eq!(d.grantable(), [Capability::Secrets]);
    }
}
