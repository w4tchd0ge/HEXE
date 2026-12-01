//! "Your colours" (`docs/ux/onboarding.md` §7): the first-start card, after
//! "Your terminal", where the user picks a palette and an accent while the
//! whole app behind the card re-themes live; `theme.choose` reopens it.
//!
//! This module is the state and the input (pure, testable); drawing is
//! [`crate::ui::onboarding::colours`], the live preview and the write are
//! the app's (`colours_app`). Input reaches it only as [`Action`]s: the
//! card reads `[list]` then `[global]` (`↑`/`↓` palette rows, `←`/`→`
//! swatches, `Tab` between the parts and buttons, `Enter` use, `Esc`
//! skip); while the custom field has focus it reads `[text_input]`, so
//! every printable key types. Every control is a [`ColCmd`].

use crate::action::{Action, ScrollDir};
use crate::hit::HitTarget;
use crate::keymap::chord::Key;
use crate::onboarding::Walkthrough;
use crate::theme::accent::{AccentChoice, Preset};
use crate::theme::color::Rgb;
use crate::theme::{PaletteId, ThemeChoice};
use crate::tools::proxy::filter::LineInput;

/// A control of the card. Only [`ColCmd::Choose`] is bindable; the rest
/// carry its mouse paths and are handled only while it is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColCmd {
    /// Open the card (palette, help, Settings › Display).
    Choose,
    /// Highlight (and preview) a palette row (a click).
    Palette(usize),
    /// Highlight (and preview) an accent swatch (a click).
    Accent(usize),
    /// `[ Use this ]`.
    Use,
    /// `[ Skip ]` / `[ Cancel ]`.
    Skip,
}

impl ColCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<ColCmd> {
        vec![ColCmd::Choose]
    }

    /// Keymap id, title and category.
    pub fn meta(&self) -> (&'static str, &'static str, crate::action::Category) {
        use crate::action::Category as C;
        match self {
            ColCmd::Choose => ("theme.choose", "Choose your colours", C::App),
            ColCmd::Palette(_) => ("theme.palette_row", "Preview palette", C::Mouse),
            ColCmd::Accent(_) => ("theme.accent_swatch", "Preview accent", C::Mouse),
            ColCmd::Use => ("theme.use", "Use these colours", C::Mouse),
            ColCmd::Skip => ("theme.skip", "Skip (keep colours)", C::Mouse),
        }
    }
}

/// A palette row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteRow {
    /// `Match my terminal`: `[ui] theme = "auto"`.
    Auto,
    /// A built-in palette.
    Fixed(PaletteId),
}

impl PaletteRow {
    /// Every row, in the card's order.
    pub const ALL: [PaletteRow; 6] = [
        PaletteRow::Auto,
        PaletteRow::Fixed(PaletteId::Graphite),
        PaletteRow::Fixed(PaletteId::GraphiteLight),
        PaletteRow::Fixed(PaletteId::Nightshade),
        PaletteRow::Fixed(PaletteId::HighContrast),
        PaletteRow::Fixed(PaletteId::HighContrastLight),
    ];

    /// The row's name.
    pub fn title(self) -> &'static str {
        match self {
            PaletteRow::Auto => "Match my terminal",
            PaletteRow::Fixed(PaletteId::Graphite) => "Graphite",
            PaletteRow::Fixed(PaletteId::GraphiteLight) => "Graphite light",
            PaletteRow::Fixed(PaletteId::Nightshade) => "Nightshade",
            PaletteRow::Fixed(PaletteId::HighContrast) => "High contrast",
            PaletteRow::Fixed(PaletteId::HighContrastLight) => "High contrast light",
        }
    }

    /// The muted one-phrase hint after the name.
    pub fn hint(self) -> &'static str {
        match self {
            PaletteRow::Auto => "follows your terminal's background",
            PaletteRow::Fixed(PaletteId::Graphite) => "the dark workbench",
            PaletteRow::Fixed(PaletteId::GraphiteLight) => "the same on a light background",
            PaletteRow::Fixed(PaletteId::Nightshade) => "violet-cast dark",
            PaletteRow::Fixed(PaletteId::HighContrast) => "white on black, strongest contrast",
            PaletteRow::Fixed(PaletteId::HighContrastLight) => "black on white, strongest contrast",
        }
    }

    /// The `[ui] theme` it writes.
    pub fn choice(self) -> ThemeChoice {
        match self {
            PaletteRow::Auto => ThemeChoice::Auto,
            PaletteRow::Fixed(p) => ThemeChoice::Palette(p),
        }
    }

    /// The row a `[ui] theme` stands on (`ansi`: Match my terminal).
    fn of(choice: ThemeChoice) -> usize {
        let row = match choice {
            ThemeChoice::Palette(p) => PaletteRow::Fixed(p),
            ThemeChoice::Auto | ThemeChoice::Ansi => PaletteRow::Auto,
        };
        Self::ALL.iter().position(|r| *r == row).unwrap_or(0)
    }
}

/// An accent swatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Swatch {
    /// The palette's own accent.
    Default,
    /// A preset.
    Preset(Preset),
    /// `Custom…`: the hex field.
    Custom,
}

impl Swatch {
    /// Every swatch, in the card's order.
    pub const ALL: [Swatch; 8] = [
        Swatch::Default,
        Swatch::Preset(Preset::Ember),
        Swatch::Preset(Preset::Plum),
        Swatch::Preset(Preset::Berry),
        Swatch::Preset(Preset::Indigo),
        Swatch::Preset(Preset::Teal),
        Swatch::Preset(Preset::Moss),
        Swatch::Custom,
    ];

    /// The swatch's name.
    pub fn title(self) -> &'static str {
        match self {
            Swatch::Default => "Default",
            Swatch::Preset(p) => p.title(),
            Swatch::Custom => "Custom…",
        }
    }

    fn of(choice: AccentChoice) -> usize {
        let s = match choice {
            AccentChoice::Default => Swatch::Default,
            AccentChoice::Preset(p) => Swatch::Preset(p),
            AccentChoice::Custom(_) => Swatch::Custom,
        };
        Self::ALL.iter().position(|x| *x == s).unwrap_or(0)
    }
}

/// Reads the custom field: `#rrggbb` or `rrggbb` (also `#rgb`), blanks
/// around ignored. `None` for anything else.
pub fn parse_custom(text: &str) -> Option<Rgb> {
    let t = text.trim();
    if t.is_empty() || t.len() > 8 {
        return None;
    }
    if t.starts_with('#') {
        Rgb::parse_hex(t)
    } else {
        Rgb::parse_hex(&format!("#{t}"))
    }
}

/// Where `Tab` stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    /// The palette rows.
    Palettes,
    /// The accent swatches.
    Accents,
    /// The custom hex field (only while `Custom…` is the swatch).
    Custom,
    /// `[ Use this ]`.
    Use,
    /// `[ Skip ]`.
    Skip,
}

/// What closing writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Write {
    /// Nothing: the theme active when the card opened comes back.
    Nothing,
    /// `[ui] theme` and `[ui] accent`.
    Choice(ThemeChoice, AccentChoice),
}

/// Result of feeding the card an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Stay open.
    Open,
    /// Stay open; the preview changed (re-theme now).
    Preview,
    /// Close, writing this.
    Close(Write),
    /// Close (as `Esc`) and run this action (palette, quit).
    Run(Action),
}

/// The card's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColoursChoice {
    /// The highlighted palette row ([`PaletteRow::ALL`] index).
    pub palette: usize,
    /// The highlighted swatch ([`Swatch::ALL`] index).
    pub swatch: usize,
    /// The custom field.
    pub custom: LineInput,
    /// The last colour the custom field held (kept while it is mid-edit).
    pub last_custom: Option<Rgb>,
    /// Where `Tab` stands.
    pub focus: Focus,
    /// Opened by the first start (not `theme.choose`).
    pub first_start: bool,
    /// `[ui] theme` and `[ui] accent` when it opened (Esc brings them back;
    /// a config reload while open updates them).
    pub original: (ThemeChoice, AccentChoice),
    /// The palette row was changed by the user (until then the original
    /// theme stays, so a reopen over `ansi` previews nothing).
    pub palette_moved: bool,
    /// The swatch or the field was changed by the user.
    pub accent_moved: bool,
    /// `Enter` was pressed on a custom field that holds no colour.
    pub invalid_use: bool,
    /// The walkthrough to resume when this closes (first start).
    pub resume: Option<Walkthrough>,
}

impl ColoursChoice {
    /// The card over the current settings: the first start preselects
    /// `Match my terminal` and `Default`; a reopen the settings it found.
    pub fn new(theme: ThemeChoice, accent: AccentChoice, first_start: bool) -> Self {
        let (palette, swatch) = if first_start {
            (0, 0)
        } else {
            (PaletteRow::of(theme), Swatch::of(accent))
        };
        let (custom, last_custom) = match accent {
            AccentChoice::Custom(c) => (LineInput::with_text(&c.to_string()), Some(c)),
            _ => (LineInput::default(), None),
        };
        Self {
            palette,
            swatch,
            custom,
            last_custom,
            focus: Focus::Palettes,
            first_start,
            original: (theme, accent),
            palette_moved: false,
            accent_moved: false,
            invalid_use: false,
            resume: None,
        }
    }

    /// The highlighted palette row.
    pub fn row(&self) -> PaletteRow {
        PaletteRow::ALL
            .get(self.palette)
            .copied()
            .unwrap_or(PaletteRow::Auto)
    }

    /// The highlighted swatch.
    pub fn current_swatch(&self) -> Swatch {
        Swatch::ALL
            .get(self.swatch)
            .copied()
            .unwrap_or(Swatch::Default)
    }

    /// The colour the custom field holds now, if it is one.
    pub fn custom_colour(&self) -> Option<Rgb> {
        parse_custom(self.custom.text())
    }

    /// The accent the swatch stands for (`Custom…` with no colour typed
    /// yet: the last colour it held, else the original accent).
    pub fn accent(&self) -> AccentChoice {
        if !self.accent_moved {
            return self.original.1;
        }
        match self.current_swatch() {
            Swatch::Default => AccentChoice::Default,
            Swatch::Preset(p) => AccentChoice::Preset(p),
            Swatch::Custom => self
                .custom_colour()
                .or(self.last_custom)
                .map_or(self.original.1, AccentChoice::Custom),
        }
    }

    /// The theme the preview draws.
    pub fn theme(&self) -> ThemeChoice {
        if self.palette_moved {
            self.row().choice()
        } else {
            self.original.0
        }
    }

    /// What the app behind the card draws now: `(theme, accent)`.
    pub fn preview(&self) -> (ThemeChoice, AccentChoice) {
        (self.theme(), self.accent())
    }

    /// The `Custom…` swatch is chosen and its field holds no colour.
    pub fn custom_invalid(&self) -> bool {
        self.current_swatch() == Swatch::Custom && self.custom_colour().is_none()
    }

    /// The second button's label.
    pub fn skip_label(&self) -> &'static str {
        if self.first_start {
            "[ Skip ]"
        } else {
            "[ Cancel ]"
        }
    }

    fn focus_ring(&self) -> Vec<Focus> {
        let mut v = vec![Focus::Palettes, Focus::Accents];
        if self.current_swatch() == Swatch::Custom {
            v.push(Focus::Custom);
        }
        v.extend([Focus::Use, Focus::Skip]);
        v
    }

    fn cycle(&mut self, forward: bool) {
        let ring = self.focus_ring();
        let n = ring.len();
        let i = ring.iter().position(|f| *f == self.focus).unwrap_or(0);
        let to = if forward {
            (i + 1) % n
        } else {
            (i + n - 1) % n
        };
        self.focus = ring.get(to).copied().unwrap_or(Focus::Palettes);
    }

    fn select_palette(&mut self, i: usize) -> Outcome {
        let i = i.min(PaletteRow::ALL.len() - 1);
        self.focus = Focus::Palettes;
        let before = self.preview();
        self.palette = i;
        self.palette_moved = true;
        self.changed(before)
    }

    fn move_palette(&mut self, delta: isize) -> Outcome {
        let last = isize::try_from(PaletteRow::ALL.len() - 1).unwrap_or(0);
        let i = isize::try_from(self.palette).unwrap_or(0);
        let to = usize::try_from(i.saturating_add(delta).clamp(0, last)).unwrap_or(0);
        self.select_palette(to)
    }

    fn select_swatch(&mut self, i: usize) -> Outcome {
        let i = i.min(Swatch::ALL.len() - 1);
        let before = self.preview();
        self.swatch = i;
        self.accent_moved = true;
        self.invalid_use = false;
        self.focus = if self.current_swatch() == Swatch::Custom {
            Focus::Custom
        } else {
            Focus::Accents
        };
        self.changed(before)
    }

    fn move_swatch(&mut self, delta: isize) -> Outcome {
        let last = isize::try_from(Swatch::ALL.len() - 1).unwrap_or(0);
        let i = isize::try_from(self.swatch).unwrap_or(0);
        let to = usize::try_from(i.saturating_add(delta).clamp(0, last)).unwrap_or(0);
        let out = self.select_swatch(to);
        // Arrows walk past `Custom…` without jumping into its field.
        self.focus = Focus::Accents;
        out
    }

    fn changed(&self, before: (ThemeChoice, AccentChoice)) -> Outcome {
        if self.preview() == before {
            Outcome::Open
        } else {
            Outcome::Preview
        }
    }

    /// `[ Use this ]`: writes the preview, unless the custom field holds
    /// no colour (then it stays open and says so).
    fn use_it(&mut self) -> Outcome {
        if self.custom_invalid() {
            self.invalid_use = true;
            self.focus = Focus::Custom;
            return Outcome::Open;
        }
        let (theme, accent) = self.preview();
        Outcome::Close(Write::Choice(theme, accent))
    }

    fn edit_custom(&mut self, f: impl FnOnce(&mut LineInput) -> bool) -> Outcome {
        let before = self.preview();
        if f(&mut self.custom) {
            self.accent_moved = true;
            self.invalid_use = false;
            if let Some(c) = self.custom_colour() {
                self.last_custom = Some(c);
            }
        }
        self.changed(before)
    }

    fn confirm(&mut self) -> Outcome {
        match self.focus {
            Focus::Skip => Outcome::Close(Write::Nothing),
            Focus::Palettes | Focus::Accents | Focus::Custom | Focus::Use => self.use_it(),
        }
    }

    fn command(&mut self, cmd: ColCmd) -> Outcome {
        match cmd {
            ColCmd::Choose => Outcome::Open,
            ColCmd::Palette(i) => self.select_palette(i),
            ColCmd::Accent(i) => self.select_swatch(i),
            ColCmd::Use => self.use_it(),
            ColCmd::Skip => Outcome::Close(Write::Nothing),
        }
    }

    /// Handles an action while the card is open; it traps everything.
    pub fn handle(&mut self, action: &Action) -> Outcome {
        let typing = self.focus == Focus::Custom;
        match action {
            Action::Colours(cmd) => self.command(*cmd),
            Action::Confirm => self.confirm(),
            Action::Cancel => Outcome::Close(Write::Nothing),
            Action::CommandPalette | Action::Quit => Outcome::Run(action.clone()),
            Action::FocusNext => {
                self.cycle(true);
                Outcome::Open
            }
            Action::FocusPrev => {
                self.cycle(false);
                Outcome::Open
            }
            Action::Paste(text) if typing => self.edit_custom(|f| {
                let before = f.text().to_owned();
                f.insert_str(text);
                f.text() != before
            }),
            // A text field reads `Enter` and `Tab` itself (the text-entry
            // stop): they use and move on, as everywhere else on the card.
            Action::Key(chord)
                if typing && chord.mods == crate::keymap::Mods::NONE && chord.key == Key::Enter =>
            {
                self.use_it()
            }
            Action::Key(chord) if typing && matches!(chord.key, Key::Tab | Key::BackTab) => {
                self.cycle(chord.key == Key::Tab && !chord.mods.shift);
                Outcome::Open
            }
            Action::Key(chord) if typing => self.edit_custom(|f| f.key(chord).unwrap_or(false)),
            _ if typing => Outcome::Open,
            Action::ScrollUp => self.move_palette(-1),
            Action::ScrollDown => self.move_palette(1),
            Action::PageUp | Action::ScrollTop => self.move_palette(isize::MIN / 2),
            Action::PageDown | Action::ScrollBottom => self.move_palette(isize::MAX / 2),
            Action::Key(chord) if !chord.mods.ctrl && !chord.mods.alt => match chord.key {
                Key::Left => self.move_swatch(-1),
                Key::Right => self.move_swatch(1),
                _ => Outcome::Open,
            },
            Action::Scroll { at, dir } if at.target != Some(HitTarget::Backdrop) => match dir {
                ScrollDir::Up => self.move_palette(-1),
                ScrollDir::Down => self.move_palette(1),
                ScrollDir::Left => self.move_swatch(-1),
                ScrollDir::Right => self.move_swatch(1),
            },
            // A click outside does nothing: a stray click must not lose the
            // first-start question.
            _ => Outcome::Open,
        }
    }
}

#[cfg(test)]
mod tests;
