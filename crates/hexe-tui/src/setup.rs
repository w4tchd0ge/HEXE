//! "Your setup" (FIRSTRUN, `docs/ux/first-run.md`): the first start's one
//! card after the authorized-use statement, and `setup.open` later. Six
//! rows on the left (terminal, colours, eye candy; passive, active and
//! intrusive checks), and on the right what the focused row means: for
//! eye candy a live preview, for a scanner row its sentence and then the
//! checks of that class, filterable.
//!
//! Every row has a default and says where its value comes from. `Enter`
//! takes the card as shown; at the first start `Esc` keeps the safe
//! defaults (the card as it opened) and the card does not come back.
//! Nothing here sends a request.
//!
//! This module is the state and the input (pure, testable); drawing is
//! [`crate::ui::setup`], the engine reads, the live preview and the write
//! are the app's (`setup_app`). Input reaches it only as [`Action`]s: the
//! card reads `[list]` then `[global]`, and `[text_input]` while its
//! filter has focus. Every control is a [`SetupCmd`].

use crate::action::{Action, Category, ScrollDir};
use crate::engine::{CatalogEntry, CheckClass};
use crate::hit::HitTarget;
use crate::keymap::chord::Key;
use crate::keymap::Mods;
use crate::line_input::LineInput;
use crate::onboarding::Walkthrough;
use std::time::Instant;

/// A control of the card. Only [`SetupCmd::Open`] is bindable; the rest
/// carry its mouse paths and are handled only while it is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SetupCmd {
    /// Open the card (palette, help, Settings › Startup).
    Open,
    /// A click on a row's name: focus it.
    Row(Row),
    /// A click on a row's value: focus it and change it.
    Toggle(Row),
    /// Change the focused row (the card's Space).
    Change,
    /// `[ Use these ]`.
    Use,
    /// `[ Cancel ]` (a reopened card).
    Cancel,
    /// A click on the filter line: type there.
    Filter,
    /// A click on a check of the list (its index in the shown list).
    Check(usize),
    /// A click on the eye-candy preview: play it again.
    Preview,
    /// Under 76 cells: show the other pane (the rows, or what the focused
    /// row means).
    Flip,
}

impl SetupCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<SetupCmd> {
        vec![SetupCmd::Open]
    }

    /// Keymap id, title and category.
    pub fn meta(&self) -> (&'static str, &'static str, Category) {
        use Category as C;
        match self {
            SetupCmd::Open => ("setup.open", "Your setup: look and scanner", C::App),
            SetupCmd::Row(_) => ("setup.row", "Focus a setup row", C::Mouse),
            SetupCmd::Toggle(_) => ("setup.toggle", "Change a setup row", C::Mouse),
            SetupCmd::Change => ("setup.change", "Change the focused row", C::Mouse),
            SetupCmd::Use => ("setup.use", "Use this setup", C::Mouse),
            SetupCmd::Cancel => ("setup.cancel", "Close Your setup", C::Mouse),
            SetupCmd::Filter => ("setup.filter", "Filter the checks", C::Mouse),
            SetupCmd::Check(_) => ("setup.check", "Select a check", C::Mouse),
            SetupCmd::Preview => ("setup.preview", "Play the preview again", C::Mouse),
            SetupCmd::Flip => ("setup.flip", "Show the other pane", C::Mouse),
        }
    }
}

/// A row of the card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Row {
    /// The terminal profile (`[ui] terminal`): opens "Your terminal".
    Terminal,
    /// Palette and accent (`[ui] theme`, `[ui] accent`): opens "Your
    /// colours".
    Colours,
    /// `[ui] eyecandy`.
    EyeCandy,
    /// `[scanner] passive`.
    Passive,
    /// `[scanner] active_checks`.
    Active,
    /// `[scanner] intrusive_checks`.
    Intrusive,
}

impl Row {
    /// Every row, top to bottom.
    pub const ALL: [Row; 6] = [
        Row::Terminal,
        Row::Colours,
        Row::EyeCandy,
        Row::Passive,
        Row::Active,
        Row::Intrusive,
    ];

    /// The row's name in the list.
    pub fn title(self) -> &'static str {
        match self {
            Row::Terminal => "Terminal",
            Row::Colours => "Colours",
            Row::EyeCandy => "Eye candy",
            Row::Passive => "Passive",
            Row::Active => "Active",
            Row::Intrusive => "Intrusive",
        }
    }

    /// The right pane's title for the row.
    pub fn long_title(self) -> &'static str {
        match self {
            Row::Terminal => "Terminal",
            Row::Colours => "Colours",
            Row::EyeCandy => "Eye candy",
            Row::Passive => "Passive checks",
            Row::Active => "Active checks",
            Row::Intrusive => "Intrusive checks",
        }
    }

    /// The heading the row sits under.
    pub fn group(self) -> &'static str {
        match self {
            Row::Terminal | Row::Colours | Row::EyeCandy => "Look",
            Row::Passive | Row::Active | Row::Intrusive => "Scanner",
        }
    }

    /// The class of checks a scanner row switches.
    pub fn class(self) -> Option<CheckClass> {
        match self {
            Row::Passive => Some(CheckClass::Passive),
            Row::Active => Some(CheckClass::Active),
            Row::Intrusive => Some(CheckClass::Intrusive),
            _ => None,
        }
    }

    /// The row's stable id (its node key and its config key's last part).
    pub fn id(self) -> &'static str {
        match self {
            Row::Terminal => "terminal",
            Row::Colours => "colours",
            Row::EyeCandy => "eyecandy",
            Row::Passive => "passive",
            Row::Active => "active",
            Row::Intrusive => "intrusive",
        }
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|r| *r == self).unwrap_or(0)
    }
}

/// Where a row's value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// HEXE's default (the key is not in `config.toml`).
    Default,
    /// Detected (the terminal, the terminal's background).
    Detected,
    /// The key is in `config.toml`.
    File,
}

impl Source {
    /// The muted marker after a value, when it says something.
    pub fn mark(self) -> &'static str {
        match self {
            Source::Default => "",
            Source::Detected => "detected",
            Source::File => "config.toml",
        }
    }
}

/// The four switches of the card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Values {
    /// `[ui] eyecandy`.
    pub eyecandy: bool,
    /// `[scanner] passive`.
    pub passive: bool,
    /// `[scanner] active_checks`.
    pub active: bool,
    /// `[scanner] intrusive_checks`.
    pub intrusive: bool,
}

impl Values {
    /// Sets a switch row's value (nothing for the two rows that open a
    /// card).
    fn set(&mut self, row: Row, on: bool) {
        match row {
            Row::EyeCandy => self.eyecandy = on,
            Row::Passive => self.passive = on,
            Row::Active => self.active = on,
            Row::Intrusive => self.intrusive = on,
            Row::Terminal | Row::Colours => {}
        }
    }

    /// A switch row's value (`None` for the two rows that open a card).
    pub fn get(&self, row: Row) -> Option<bool> {
        match row {
            Row::EyeCandy => Some(self.eyecandy),
            Row::Passive => Some(self.passive),
            Row::Active => Some(self.active),
            // The tick as it is stored, also while active checks are off
            // (the row is greyed then and says it waits for them): it
            // comes on with active, so it is never hidden.
            Row::Intrusive => Some(self.intrusive),
            Row::Terminal | Row::Colours => None,
        }
    }

    fn flip(&mut self, row: Row) {
        match row {
            Row::EyeCandy => self.eyecandy = !self.eyecandy,
            Row::Passive => self.passive = !self.passive,
            Row::Active => self.active = !self.active,
            Row::Intrusive => self.intrusive = !self.intrusive,
            Row::Terminal | Row::Colours => {}
        }
    }
}

/// What the card shows that is not its own: read by the app when the card
/// opens and again when the config or the check list changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    /// The terminal in effect (`kitty`, `kitty in tmux`).
    pub terminal: String,
    /// The palette and accent in effect (`Match my terminal (dark)`,
    /// `default accent`).
    pub colours: (String, String),
    /// Where each row's value comes from ([`Row::ALL`] order).
    pub sources: [Source; 6],
    /// Why eye candy is held off whatever the box says (reduced motion,
    /// no colour); `None`: the box decides.
    pub eye_held: Option<String>,
    /// The terminal shows 16 colours: effects are one bold step.
    pub eye_16: bool,
    /// The loaded checks; `None` until the engine has them.
    pub catalog: Option<Vec<CatalogEntry>>,
    /// False without a config directory: nothing can be saved.
    pub can_save: bool,
}

impl Facts {
    /// How many loaded checks are of `class` (`None`: not known yet).
    pub fn count(&self, class: CheckClass) -> Option<usize> {
        self.catalog
            .as_ref()
            .map(|c| c.iter().filter(|e| e.class == class).count())
    }

    /// `row`'s source.
    pub fn source(&self, row: Row) -> Source {
        self.sources
            .get(row.index())
            .copied()
            .unwrap_or(Source::Default)
    }
}

/// Where `Tab` stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    /// The rows on the left.
    Rows,
    /// The filter above the checks (typing).
    Filter,
    /// The checks of the focused scanner row.
    Checks,
    /// `[ Use these ]`.
    Use,
    /// `[ Cancel ]` (a reopened card).
    Cancel,
}

/// How the card closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Close {
    /// `[ Use these ]`: these switches.
    Use(Values),
    /// `Esc` at the first start: the safe defaults (the card as it
    /// opened), and the card does not come back.
    Defaults(Values),
    /// `Esc` or `[ Cancel ]` on a reopened card: nothing changes.
    Nothing,
}

/// Result of feeding the card an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Stay open.
    Open,
    /// Stay open; a switch changed (the app previews eye candy at once).
    Changed,
    /// Stay open; play the eye-candy preview.
    Preview,
    /// Open "Your terminal" over the card (it returns here).
    Terminal,
    /// Open "Your colours" over the card (it returns here).
    Colours,
    /// Close.
    Close(Close),
    /// Close (as `Esc` does) and run this action (palette, quit).
    Run(Action),
}

/// The card's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupCard {
    /// Opened by the first start (not `setup.open`).
    pub first_start: bool,
    /// The focused row.
    pub row: Row,
    /// Where `Tab` stands.
    pub focus: Focus,
    /// The switches as shown.
    pub values: Values,
    /// The switches as the card opened: the safe defaults at a first
    /// start, the settings in effect on a reopen. A config reload under the
    /// card moves them ([`Self::rebase`]).
    pub opened: Values,
    /// The switch rows the user changed on this card ([`Row::ALL`] order).
    touched: [bool; 6],
    /// What the card reads from outside.
    pub facts: Facts,
    /// The checks filter.
    pub filter: LineInput,
    /// The selected check (an index into [`Self::checks`]).
    pub check: usize,
    /// Under 76 cells one pane shows at a time: true shows what the row
    /// means instead of the rows.
    pub flipped: bool,
    /// The walkthrough to resume when this closes (first start).
    pub resume: Option<Walkthrough>,
    /// When `Enter` starts to count ([`Self::armed`]); `None`: at once.
    pub armed_at: Option<Instant>,
}

/// How long a card that just opened ignores `Enter` (as the consent
/// dialog's grant buttons, [`crate::consent::ARM`]).
pub const ARM: std::time::Duration = crate::consent::ARM;

impl SetupCard {
    /// The card over `values` (what it proposes) and `facts`.
    pub fn new(values: Values, facts: Facts, first_start: bool) -> Self {
        Self {
            first_start,
            row: Row::Terminal,
            focus: Focus::Rows,
            values,
            opened: values,
            touched: [false; 6],
            facts,
            filter: LineInput::default(),
            check: 0,
            flipped: false,
            resume: None,
            armed_at: None,
        }
    }

    /// The settings under the card are `now` (a config reload): a row the
    /// user did not change shows the new value, a changed one keeps the
    /// user's. So `Use` never writes an old value the user only looked at
    /// over a newer file (PROJECT-1).
    pub fn rebase(&mut self, now: Values) {
        self.opened = now;
        for row in Row::ALL {
            let touched = self.touched.get(row.index()).copied().unwrap_or(false);
            if let Some(on) = now.get(row).filter(|_| !touched) {
                self.values.set(row, on);
            }
        }
        self.drop_own_intrusive();
    }

    /// An intrusive tick made on this card goes with active checks (it would
    /// come back with them later); one that is in effect stays, shown greyed.
    fn drop_own_intrusive(&mut self) {
        if !self.values.active && !self.opened.intrusive {
            self.values.intrusive = false;
        }
    }

    /// Notes which rows differ from what is in effect: the user's changes.
    fn note_touched(&mut self) {
        for (row, touched) in Row::ALL.into_iter().zip(&mut self.touched) {
            *touched = self.values.get(row) != self.opened.get(row);
        }
    }

    /// The checks the right pane lists for the focused row: its class,
    /// filtered by name or id, worst severity first, then by name.
    pub fn checks(&self) -> Vec<&CatalogEntry> {
        let Some(class) = self.row.class() else {
            return Vec::new();
        };
        let needle = self.filter.text().trim().to_lowercase();
        let mut v: Vec<&CatalogEntry> = self
            .facts
            .catalog
            .iter()
            .flatten()
            .filter(|e| e.class == class)
            .filter(|e| {
                needle.is_empty()
                    || e.name.to_lowercase().contains(&needle)
                    || e.id.to_lowercase().contains(&needle)
            })
            .collect();
        v.sort_by(|a, b| {
            b.severity
                .cmp(&a.severity)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        });
        v
    }

    /// What `Use` takes: the values exactly as the rows show them (an
    /// intrusive tick is shown greyed while active checks are off).
    fn used(&self) -> Values {
        self.values
    }

    /// True while the intrusive tick is set but waits for active checks.
    pub fn intrusive_waits(&self) -> bool {
        self.values.intrusive && !self.values.active
    }

    /// True once `Enter` and `[ Use these ]` take effect at `now`: not in
    /// the first [`ARM`] after the card opened, so a held or typed-ahead
    /// `Enter` (the statement before it is acknowledged with the same
    /// key) cannot answer a card nobody read.
    pub fn armed(&self, now: Instant) -> bool {
        self.armed_at.is_none_or(|at| now >= at)
    }

    /// [`Self::handle`] at `now`: a confirmation before the card is
    /// [`Self::armed`] does nothing.
    pub fn handle_at(&mut self, action: &Action, now: Instant) -> Outcome {
        let confirms = match action {
            Action::Setup(SetupCmd::Use) => true,
            Action::Confirm => self.focus != Focus::Filter,
            _ => false,
        };
        if confirms && !self.armed(now) {
            return Outcome::Open;
        }
        self.handle(action)
    }

    /// True when `row`'s box cannot be changed: intrusive while active
    /// checks are off, eye candy while something holds it off.
    pub fn row_disabled(&self, row: Row) -> bool {
        match row {
            Row::Intrusive => !self.values.active,
            Row::EyeCandy => self.facts.eye_held.is_some(),
            _ => false,
        }
    }

    /// Eye candy as the preview should show it: the box, unless held off.
    pub fn eye_shown(&self) -> bool {
        self.values.eyecandy && self.facts.eye_held.is_none()
    }

    /// The line that is always on the card: what is on and off, with the
    /// live counts, and that nothing is sent by itself. Longest form first.
    pub fn summary_forms(&self) -> Vec<String> {
        let n = |class| {
            self.facts
                .count(class)
                .map_or(String::new(), |n| format!("{n} "))
        };
        let on = |b: bool| if b { "on" } else { "off" };
        let v = &self.values;
        let intrusive = v.intrusive && v.active;
        let sent = if v.active {
            "Nothing is sent until you start a check."
        } else {
            "HEXE's scanner sends nothing."
        };
        vec![
            format!(
                "{}passive checks {} · {}active {} · {}intrusive {}. {sent}",
                n(CheckClass::Passive),
                on(v.passive),
                n(CheckClass::Active),
                on(v.active),
                n(CheckClass::Intrusive),
                on(intrusive),
            ),
            format!(
                "Passive {} · active {} · intrusive {}. {sent}",
                on(v.passive),
                on(v.active),
                on(intrusive),
            ),
            format!(
                "Passive {} · active {} · intrusive {}",
                on(v.passive),
                on(v.active),
                on(intrusive),
            ),
        ]
    }

    fn ring(&self) -> Vec<Focus> {
        let mut v = vec![Focus::Rows];
        if self.row.class().is_some() && self.facts.catalog.is_some() {
            v.push(Focus::Checks);
        }
        v.push(Focus::Use);
        if !self.first_start {
            v.push(Focus::Cancel);
        }
        v
    }

    fn cycle(&mut self, forward: bool) {
        let ring = self.ring();
        let n = ring.len();
        let at = match self.focus {
            Focus::Filter => Focus::Checks,
            f => f,
        };
        let i = ring.iter().position(|f| *f == at).unwrap_or(0);
        let to = if forward {
            (i + 1) % n
        } else {
            (i + n - 1) % n
        };
        self.focus = ring.get(to).copied().unwrap_or(Focus::Rows);
        // One pane at a time: the pane follows the focus.
        self.flipped = matches!(self.focus, Focus::Checks);
    }

    fn select_row(&mut self, row: Row) -> Outcome {
        let moved = row != self.row;
        self.row = row;
        self.focus = Focus::Rows;
        if moved {
            self.filter.clear();
            self.check = 0;
            if row == Row::EyeCandy {
                return Outcome::Preview;
            }
        }
        Outcome::Open
    }

    fn move_row(&mut self, delta: isize) -> Outcome {
        let last = isize::try_from(Row::ALL.len() - 1).unwrap_or(0);
        let i = isize::try_from(self.row.index()).unwrap_or(0);
        let to = usize::try_from(i.saturating_add(delta).clamp(0, last)).unwrap_or(0);
        let row = Row::ALL.get(to).copied().unwrap_or(Row::Terminal);
        self.select_row(row)
    }

    fn move_check(&mut self, delta: isize) -> Outcome {
        let n = self.checks().len();
        if n == 0 {
            self.check = 0;
            return Outcome::Open;
        }
        let last = isize::try_from(n - 1).unwrap_or(0);
        let i = isize::try_from(self.check).unwrap_or(0);
        self.check = usize::try_from(i.saturating_add(delta).clamp(0, last)).unwrap_or(0);
        Outcome::Open
    }

    /// Changes `row`: a switch flips, the two look rows open their card.
    fn change(&mut self, row: Row) -> Outcome {
        self.row = row;
        self.focus = Focus::Rows;
        match row {
            Row::Terminal => Outcome::Terminal,
            Row::Colours => Outcome::Colours,
            _ if self.row_disabled(row) => Outcome::Open,
            _ => {
                self.values.flip(row);
                if row == Row::Active {
                    self.drop_own_intrusive();
                }
                self.note_touched();
                Outcome::Changed
            }
        }
    }

    fn close(&self) -> Outcome {
        Outcome::Close(if self.first_start {
            Close::Defaults(self.opened)
        } else {
            Close::Nothing
        })
    }

    /// `Esc`, innermost first: the filter's text, the filter, the checks
    /// pane, then the card.
    fn cancel(&mut self) -> Outcome {
        match self.focus {
            Focus::Filter if !self.filter.text().is_empty() => {
                self.filter.clear();
                self.check = 0;
                Outcome::Open
            }
            Focus::Filter => {
                self.focus = Focus::Checks;
                Outcome::Open
            }
            Focus::Checks => {
                self.focus = Focus::Rows;
                self.flipped = false;
                Outcome::Open
            }
            _ if self.flipped => {
                self.flipped = false;
                Outcome::Open
            }
            _ => self.close(),
        }
    }

    fn confirm(&mut self) -> Outcome {
        match self.focus {
            Focus::Cancel => Outcome::Close(Close::Nothing),
            // `Enter` takes the card as shown, whichever row has focus.
            _ => Outcome::Close(Close::Use(self.used())),
        }
    }

    fn command(&mut self, cmd: SetupCmd) -> Outcome {
        match cmd {
            SetupCmd::Open => Outcome::Open,
            SetupCmd::Row(row) => self.select_row(row),
            SetupCmd::Toggle(row) => self.change(row),
            SetupCmd::Change => match self.focus {
                Focus::Rows => self.change(self.row),
                _ => Outcome::Open,
            },
            SetupCmd::Use => Outcome::Close(Close::Use(self.used())),
            SetupCmd::Cancel => self.close(),
            SetupCmd::Filter => {
                if self.row.class().is_some() {
                    self.focus = Focus::Filter;
                }
                Outcome::Open
            }
            SetupCmd::Check(i) => {
                self.focus = Focus::Checks;
                self.check = i.min(self.checks().len().saturating_sub(1));
                Outcome::Open
            }
            SetupCmd::Preview => Outcome::Preview,
            SetupCmd::Flip => {
                self.flipped = !self.flipped;
                if !self.flipped && self.focus != Focus::Use && self.focus != Focus::Cancel {
                    self.focus = Focus::Rows;
                }
                Outcome::Open
            }
        }
    }

    fn typed(&mut self, f: impl FnOnce(&mut LineInput) -> bool) -> Outcome {
        if f(&mut self.filter) {
            self.check = 0;
        }
        Outcome::Open
    }

    /// Handles an action while the card is open; it traps everything.
    pub fn handle(&mut self, action: &Action) -> Outcome {
        let typing = self.focus == Focus::Filter;
        match action {
            Action::Setup(cmd) => self.command(*cmd),
            Action::Cancel => self.cancel(),
            Action::CommandPalette | Action::Quit => Outcome::Run(action.clone()),
            Action::Paste(text) if typing => self.typed(|f| {
                let before = f.text().to_owned();
                f.insert_str(text);
                f.text() != before
            }),
            // The filter reads `Enter` and `Tab` itself: `Enter` goes to
            // the list it filtered, `Tab` moves on.
            Action::Key(chord) if typing && chord.mods == Mods::NONE && chord.key == Key::Enter => {
                self.focus = Focus::Checks;
                Outcome::Open
            }
            Action::Key(chord) if typing && matches!(chord.key, Key::Tab | Key::BackTab) => {
                self.cycle(chord.key == Key::Tab && !chord.mods.shift);
                Outcome::Open
            }
            Action::Key(chord) if typing && matches!(chord.key, Key::Down | Key::Up) => {
                self.focus = Focus::Checks;
                Outcome::Open
            }
            Action::Key(chord) if typing => self.typed(|f| f.key(chord).unwrap_or(false)),
            _ if typing => Outcome::Open,
            Action::Confirm => self.confirm(),
            Action::FocusNext => {
                self.cycle(true);
                Outcome::Open
            }
            Action::FocusPrev => {
                self.cycle(false);
                Outcome::Open
            }
            Action::Search => self.command(SetupCmd::Filter),
            Action::ScrollUp => self.step(-1),
            Action::ScrollDown => self.step(1),
            Action::PageUp => self.step(-8),
            Action::PageDown => self.step(8),
            Action::ScrollTop => self.step(isize::MIN / 2),
            Action::ScrollBottom => self.step(isize::MAX / 2),
            Action::Key(chord) if chord.mods == Mods::NONE => match chord.key {
                Key::Char(' ') => self.command(SetupCmd::Change),
                // The arrows cross between the panes, as in every split.
                Key::Right if self.focus == Focus::Rows && self.ring().contains(&Focus::Checks) => {
                    self.focus = Focus::Checks;
                    self.flipped = true;
                    Outcome::Open
                }
                Key::Left if self.focus == Focus::Checks => {
                    self.focus = Focus::Rows;
                    self.flipped = false;
                    Outcome::Open
                }
                _ => Outcome::Open,
            },
            Action::Scroll { at, dir } if at.target != Some(HitTarget::Backdrop) => {
                let delta = match dir {
                    ScrollDir::Up => -1,
                    ScrollDir::Down => 1,
                    ScrollDir::Left | ScrollDir::Right => 0,
                };
                // The wheel scrolls the checks when there are any, without
                // moving the focus; else it walks the rows.
                if self.row.class().is_some() && !self.checks().is_empty() {
                    self.move_check(delta * 3)
                } else {
                    self.move_row(delta)
                }
            }
            // A click outside does nothing: a stray click must not lose
            // the first start's card.
            _ => Outcome::Open,
        }
    }

    fn step(&mut self, delta: isize) -> Outcome {
        match self.focus {
            Focus::Checks => self.move_check(delta),
            Focus::Use | Focus::Cancel => {
                self.focus = Focus::Rows;
                Outcome::Open
            }
            _ => self.move_row(delta),
        }
    }
}

/// The engine's check list once it is whole: the passive checks are
/// there before the probe checks have loaded, and a list without one
/// check that sends would be shown as "0 active" (FIRSTRUN review 5).
pub fn whole(catalog: Vec<CatalogEntry>) -> Option<Vec<CatalogEntry>> {
    catalog
        .iter()
        .any(|e| e.class != CheckClass::Passive)
        .then_some(catalog)
}

fn slot(name: &'static str) -> hexe_core::tree::NodeKey {
    hexe_core::tree::NodeKey::Slot(name.into())
}

/// The card's semantic tree (`docs/ux/first-run.md` "Tree schema"): the
/// dialog, the two groups with their rows, the focused row's pane (its
/// checks as a list, with the filter), the line that is always there and
/// the buttons. Ids come from the rows' and the checks' own ids. A check
/// file's words are marked untrusted. Every action is `Never` for agents:
/// the card changes what HEXE may send.
// No app-level overlay is exported yet (as the port dialog and the
// startup prompt); the tests hold the schema until overlays join.
#[cfg_attr(not(test), allow(dead_code))]
pub fn tree(card: &SetupCard) -> crate::tree::Tree {
    use hexe_core::field::FieldKind;
    use hexe_core::tree::{ActionKind, NodeAction, NodeSpec, NodeState, Role, TreeText};

    let on_off = |b: bool| TreeText::hexe(if b { "on" } else { "off" });
    let mut dialog = NodeSpec::new(slot("setup"), Role::Dialog, TreeText::hexe("Your setup"))
        .state(NodeState::MODAL);
    let mut group: Option<NodeSpec> = None;
    let mut group_name = "";
    for row in Row::ALL {
        if row.group() != group_name {
            if let Some(g) = group.take() {
                dialog = dialog.child(g);
            }
            group_name = row.group();
            let key = if group_name == "Look" {
                "look"
            } else {
                "scanner"
            };
            group = Some(NodeSpec::new(
                slot(key),
                Role::Group,
                TreeText::hexe(group_name),
            ));
        }
        let mut state = NodeState::FOCUSABLE;
        if row == card.row && card.focus == Focus::Rows {
            state |= NodeState::FOCUSED;
        }
        if row == card.row {
            state |= NodeState::SELECTED;
        }
        if card.row_disabled(row) {
            state |= NodeState::DISABLED;
        }
        let change = NodeAction::new("setup.change", "Change", ActionKind::Primary);
        let node = match card.values.get(row) {
            Some(on) => {
                let mut n = NodeSpec::new(
                    slot(row.id()),
                    Role::Field(FieldKind::Bool { default: false }),
                    TreeText::hexe(row.long_title()),
                )
                .value(on_off(
                    on && (row != Row::EyeCandy || !card.row_disabled(row)),
                ));
                let waits = if row == Row::Intrusive && card.intrusive_waits() {
                    " · waits for active checks"
                } else {
                    ""
                };
                if let Some(count) = row.class().and_then(|c| card.facts.count(c)) {
                    n = n.description(TreeText::hexe(format!("{count} checks{waits}")));
                } else if !waits.is_empty() {
                    n = n.description(TreeText::hexe("waits for active checks"));
                }
                if row == Row::EyeCandy {
                    if let Some(why) = &card.facts.eye_held {
                        n = n.description(TreeText::hexe(why.clone()));
                    }
                }
                n
            }
            None => {
                let (value, source) = match row {
                    Row::Terminal => (card.facts.terminal.clone(), card.facts.source(row)),
                    _ => (
                        format!("{}, {}", card.facts.colours.0, card.facts.colours.1),
                        card.facts.source(row),
                    ),
                };
                let mut n = NodeSpec::new(
                    slot(row.id()),
                    Role::Button,
                    TreeText::hexe(row.long_title()),
                )
                .value(TreeText::hexe(value));
                if !source.mark().is_empty() {
                    n = n.description(TreeText::hexe(source.mark()));
                }
                n
            }
        };
        if let Some(g) = group.take() {
            group = Some(g.child(node.state(state).action(change)));
        }
    }
    if let Some(g) = group.take() {
        dialog = dialog.child(g);
    }
    // The pane: what the focused row lists.
    if let Some(class) = card.row.class() {
        let mut filter_state = NodeState::FOCUSABLE;
        if card.focus == Focus::Filter {
            filter_state |= NodeState::FOCUSED;
        }
        let filter = NodeSpec::new(slot("filter"), Role::SearchBox, TreeText::hexe("Filter"))
            .value(TreeText::hexe(card.filter.text()))
            .state(filter_state)
            .action(NodeAction::new(
                "setup.filter",
                "Filter the checks",
                ActionKind::Navigation,
            ));
        let mut list_state = NodeState::FOCUSABLE;
        if card.focus == Focus::Checks {
            list_state |= NodeState::FOCUSED;
        }
        let mut list = NodeSpec::new(
            slot("checks"),
            Role::List,
            TreeText::hexe(card.row.long_title()),
        )
        .state(list_state);
        if let Some(n) = card.facts.count(class) {
            list = list.description(TreeText::hexe(format!("{n} checks")));
        }
        for (i, e) in card.checks().into_iter().enumerate() {
            let text = |s: &str| {
                if e.builtin {
                    TreeText::hexe(s)
                } else {
                    TreeText::target(s)
                }
            };
            let mut st = NodeState::EMPTY;
            if i == card.check && card.focus == Focus::Checks {
                st |= NodeState::SELECTED;
            }
            let key = hexe_core::tree::NodeKey::Slot(format!("check:{}", e.id).into());
            let mut item = NodeSpec::new(key, Role::ListItem, text(&e.name))
                .value(text(&e.id))
                .state(st)
                .action(NodeAction::new(
                    "setup.check",
                    "Select a check",
                    ActionKind::Navigation,
                ));
            if let Some(sev) = e.severity {
                item = item.description(TreeText::hexe(format!("{sev:?}").to_lowercase()));
            }
            list = list.child(item);
        }
        dialog = dialog.child(
            NodeSpec::new(slot("pane"), Role::Region, TreeText::hexe("About this row"))
                .child(filter)
                .child(list),
        );
    } else if card.row == Row::EyeCandy && card.eye_shown() {
        // The sample row the preview plays on: a click plays it again.
        dialog = dialog.child(
            NodeSpec::new(slot("pane"), Role::Region, TreeText::hexe("About this row")).child(
                NodeSpec::new(slot("preview"), Role::Button, TreeText::hexe("Preview"))
                    .description(TreeText::hexe("a new row arrives like this one"))
                    .state(NodeState::FOCUSABLE)
                    .action(NodeAction::new(
                        "setup.preview",
                        "Play the preview again",
                        ActionKind::Secondary,
                    )),
            ),
        );
    }
    let summary = card.summary_forms().into_iter().next().unwrap_or_default();
    dialog = dialog.child(NodeSpec::new(
        slot("summary"),
        Role::Status,
        TreeText::hexe(summary),
    ));
    let mut bar = NodeSpec::new(slot("buttons"), Role::Toolbar, TreeText::hexe("Buttons")).child(
        NodeSpec::new(slot("use"), Role::Button, TreeText::hexe("Use these"))
            .state(if card.focus == Focus::Use {
                NodeState::FOCUSABLE | NodeState::FOCUSED
            } else {
                NodeState::FOCUSABLE
            })
            .action(NodeAction::new(
                "setup.use",
                "Use this setup",
                ActionKind::Primary,
            )),
    );
    if !card.first_start {
        bar = bar.child(
            NodeSpec::new(slot("cancel"), Role::Button, TreeText::hexe("Cancel"))
                .state(if card.focus == Focus::Cancel {
                    NodeState::FOCUSABLE | NodeState::FOCUSED
                } else {
                    NodeState::FOCUSABLE
                })
                .action(NodeAction::new(
                    "setup.cancel",
                    "Close Your setup",
                    ActionKind::Secondary,
                )),
        );
    }
    // One pane at a time on a narrow screen: the button that turns the
    // card over (always in the tree: the layout decides if it is drawn).
    bar = bar.child(
        NodeSpec::new(
            slot("flip"),
            Role::Button,
            TreeText::hexe(if card.flipped {
                "Back to the rows"
            } else {
                "About this row"
            }),
        )
        .state(NodeState::FOCUSABLE)
        .action(NodeAction::new(
            "setup.flip",
            "Show the rows or what the focused row means",
            ActionKind::Navigation,
        )),
    );
    crate::tree::TreeBuilder::new().build(dialog.child(bar))
}

#[cfg(test)]
#[path = "setup_tests.rs"]
mod tests;
