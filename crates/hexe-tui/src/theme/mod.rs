//! The theme system (`docs/ux/theme.md`): semantic colour tokens resolved
//! for the terminal's colour depth.
//!
//! Render code only ever names a token (`theme.accent`) or a state style
//! (`theme.selected()`), never a colour literal. A [`Theme`] is built from:
//!
//! - a built-in palette ([`palette::PaletteId`]): `graphite`,
//!   `graphite-light`, `nightshade`, `high-contrast` or
//!   `high-contrast-light` (`dark` / `light` are aliases), picked by
//!   `[ui] theme` / `inherits` and, for `auto` and `ansi`, the terminal
//!   background ([`detect::palette`]);
//! - the user's `theme.toml` overrides ([`file`]);
//! - the colour depth ([`detect::depth`]): truecolor, 256 and 16 colours
//!   use each token's `hex`, `c256` and `c16` value; `none` emits no colour
//!   at all and the state styles fall back to bold, underline and reverse
//!   (§5).
//!
//! Building is pure ([`ThemeInputs::build`]), so a hot reload or a late
//! answer to the background probe just builds a new theme.

pub mod accent;
pub mod color;
pub mod detect;
pub mod file;
pub mod page;
pub mod palette;
pub mod sign;
pub mod styles;

#[cfg(test)]
mod role_tests;
#[cfg(test)]
mod tests;

use hexe_core::compare::ChangeKind;
use hexe_core::findings::Severity;
use hexe_core::history::Highlight;
use hexe_core::sitemap::ScopeMark;
use ratatui::style::{Color, Modifier, Style};

use color::{contrast, nearest_256, Ansi, Rgb};
pub use detect::{ColorSetting, Depth, TermEnv, ThemeChoice, COLOR_VALUES};
use file::{ColorRef, ColorValue, StyleValue, ThemeOverrides};
pub use palette::PaletteId;
pub use palette::Tok;
pub use palette::Variant;
use palette::{Swatch, TokenColor};
#[allow(unused_imports)] // severity styles are drawn by the Scanner (H1)
pub use styles::{Sev, SeverityTheme};
pub use styles::{Syn, SyntaxTheme};

/// Semantic colours used by every surface, resolved for one depth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    /// Screen background.
    pub bg: Color,
    /// Raised surfaces: tab bar, status bar, overlays.
    pub surface: Color,
    /// A lifted surface (WP-01): the selected card in a list of cards, a
    /// dialog's command-review block. `Reset` in 16 colours and `none`.
    pub surface_raised: Color,
    /// Unfocused pane borders and splitter grips.
    pub border: Color,
    /// The focused pane's border (always thick).
    pub border_focus: Color,
    /// Body text.
    pub text: Color,
    /// Secondary text: empty states, hints, inactive tabs.
    pub text_muted: Color,
    /// Active tab, focus marker, fuzzy-match highlights, `‹ ›`.
    pub accent: Color,
    /// Errors and destructive buttons.
    pub danger: Color,
    /// Warnings.
    pub warn: Color,
    /// Success.
    pub ok: Color,
    /// Selected row background.
    pub selection: Color,
    /// Unavailable items, `(kitty)` chords.
    pub text_disabled: Color,
    /// Text on `accent` (the active tab).
    pub accent_fg: Color,
    /// Key labels in hints, empty states, toasts and the palette (drawn
    /// bold, see [`Theme::key_label`]).
    pub key: Color,
    /// Informational accents, 3xx status, low severity.
    pub info: Color,
    /// Text on `selection`.
    pub selection_fg: Color,
    /// The control under the pointer (E5): a background step weaker than
    /// `selection`; read through [`Theme::hovered`].
    pub hover: Color,
    /// Search and filter hit background (theme token `match`).
    pub match_bg: Color,
    /// Text on `match_bg`.
    pub match_fg: Color,
    /// Ritual/Scanner insertion-point background.
    pub insertion: Color,
    /// Text on `insertion`.
    pub insertion_fg: Color,
    /// Decoration only (theme.md §3.1): hex offsets and rails, tab and clip
    /// markers, future line-ending markers.
    pub control: Color,
    /// Escaped content (`\xNN`, `\u{…}`), drawn underlined.
    pub escape: Color,
    /// Diff background: added (read through [`Theme::diff`]).
    pub diff_add: Color,
    /// Diff background: removed.
    pub diff_remove: Color,
    /// Diff background: changed.
    pub diff_change: Color,
    /// Message editor syntax tokens.
    pub syntax: SyntaxTheme,
    /// Severity and confidence badges (H1).
    pub severity: SeverityTheme,
    /// Row highlight colours, in [`HIGHLIGHTS`] order (read through
    /// [`Theme::highlight`]; crate-visible for the test kit's tracer).
    pub(crate) highlights: [Color; 9],
    /// The depth this theme was resolved for.
    pub(crate) depth: Depth,
    /// The palette variant.
    pub(crate) variant: Variant,
    /// The built-in palette this theme was built from (before overrides).
    pub(crate) palette: PaletteId,
    /// Which shell's chrome the panes draw (`[ui] shell`, U1). Not a colour:
    /// it rides with the theme so every render path that already holds the
    /// theme (`pane_block`, decks, the status bar) knows it, keeping render
    /// a pure function of state.
    pub shell: crate::shell::Shell,
    /// Which glyphs the lens shell draws (`[ui] glyphs`, U3), resolved
    /// against the terminal. Not a colour; rides with the theme like
    /// [`Self::shell`].
    pub glyphs: crate::shell::glyphs::Glyphs,
    /// `[ui] dim_unfocused` (playtest K5): the lens shell draws the panes
    /// without focus one step muted ([`crate::shell::dim`]). Not a colour;
    /// rides with the theme like [`Self::shell`].
    pub dim_unfocused: bool,
    /// The text of a selected row in a dimmed pane (K5): `text_muted` where
    /// it reads at 4.5:1 on `selection`, else `selection_fg` (the band and
    /// `▸` still tell the pane is not the focused one).
    pub selection_dim: Color,
    /// `[ui] menu_icons` (playtest K6): menus draw their icon column
    /// ([`crate::menu::icons`]). Rides with the theme like [`Self::shell`].
    pub menu_icons: bool,
    /// What `[ui] accent` became in this palette (`None`: the palette's
    /// own accent, or `theme.toml` set it): the colours card and Settings
    /// show the adjusted value.
    pub accent_note: Option<accent::AccentNote>,
}

/// Highlight tokens in the standard menu order (theme.md §3.4).
pub(crate) const HIGHLIGHTS: [(Highlight, Tok); 9] = [
    (Highlight::Red, Tok::HighlightRed),
    (Highlight::Orange, Tok::HighlightOrange),
    (Highlight::Yellow, Tok::HighlightYellow),
    (Highlight::Green, Tok::HighlightGreen),
    (Highlight::Cyan, Tok::HighlightCyan),
    (Highlight::Blue, Tok::HighlightBlue),
    (Highlight::Pink, Tok::HighlightPink),
    (Highlight::Magenta, Tok::HighlightMagenta),
    (Highlight::Gray, Tok::HighlightGray),
];

impl Default for Theme {
    fn default() -> Self {
        Self::dark()
    }
}

impl Theme {
    /// The built-in dark theme in truecolor.
    pub fn dark() -> Self {
        Self::builtin(Variant::Dark, Depth::TrueColor)
    }

    /// The built-in light theme in truecolor.
    #[allow(dead_code)] // tests and snapshots
    pub fn light() -> Self {
        Self::builtin(Variant::Light, Depth::TrueColor)
    }

    /// This theme drawing `shell`'s chrome (U1).
    pub fn with_shell(mut self, shell: crate::shell::Shell) -> Self {
        self.shell = shell;
        self
    }

    /// This theme drawing `glyphs` (U3).
    pub fn with_glyphs(mut self, glyphs: crate::shell::glyphs::Glyphs) -> Self {
        self.glyphs = glyphs;
        self
    }

    /// A built-in theme at `depth`: a [`PaletteId`], or a [`Variant`] for
    /// its graphite palette.
    pub fn builtin(palette: impl Into<PaletteId>, depth: Depth) -> Self {
        Resolved::new(palette, &ThemeOverrides::default())
            .0
            .at(depth)
    }

    /// The built-in palette this theme was built from.
    #[allow(dead_code)] // tests and the Settings tool
    pub fn palette(&self) -> PaletteId {
        self.palette
    }

    /// The depth this theme draws in.
    #[allow(dead_code)] // tests and the Settings tool (J2)
    pub fn depth(&self) -> Depth {
        self.depth
    }

    /// The palette variant (dark or light background).
    #[allow(dead_code)] // tests and the Settings tool (J2)
    pub fn variant(&self) -> Variant {
        self.variant
    }

    /// True in 16 colours and no-colour mode, where selection, the active
    /// tab and buttons are drawn in reverse video (§5).
    pub fn reverse_states(&self) -> bool {
        matches!(self.depth, Depth::C16 | Depth::None)
    }

    /// The colour of a user highlight (Proxy history row marker `●`).
    pub fn highlight(&self, h: Highlight) -> Color {
        HIGHLIGHTS
            .iter()
            .position(|(hl, _)| *hl == h)
            .and_then(|i| self.highlights.get(i).copied())
            .unwrap_or(self.text_muted)
    }

    /// Body text on the background.
    pub fn base(&self) -> Style {
        Style::default().fg(self.text).bg(self.bg)
    }

    /// Secondary text.
    pub fn muted(&self) -> Style {
        Style::default().fg(self.text_muted)
    }

    /// Accented, bold text.
    pub fn accented(&self) -> Style {
        Style::default()
            .fg(self.accent)
            .add_modifier(Modifier::BOLD)
    }

    /// A key label in hints, empty states and toasts: `key`, bold.
    pub fn key_label(&self) -> Style {
        Style::default().fg(self.key).add_modifier(Modifier::BOLD)
    }

    /// A selected list row: `selection_fg` on `selection`, or reverse.
    pub fn selected(&self) -> Style {
        if self.reverse_states() {
            Style::default().add_modifier(Modifier::REVERSED)
        } else {
            Style::default().fg(self.selection_fg).bg(self.selection)
        }
    }

    /// A cell of the control under the pointer (E5), over its drawn style
    /// `st`: the `hover` background where the cell sits on the plain
    /// screen or surface background (a selected row, the active tab or a
    /// filled button keeps its stronger state), underlined in 16 colours
    /// and no-colour mode, where backgrounds are reverse video.
    pub fn hovered(&self, st: Style) -> Style {
        if self.reverse_states() {
            return st.add_modifier(Modifier::UNDERLINED);
        }
        match st.bg {
            None | Some(Color::Reset) => st.bg(self.hover),
            Some(bg) if bg == self.bg || bg == self.surface => st.bg(self.hover),
            Some(_) => st,
        }
    }

    /// `fg` inside a row whose base style is `base`: on a selected row in
    /// reverse video the row keeps one colour, so per-cell colours (which
    /// would turn into backgrounds) are dropped.
    pub fn tint(&self, base: Style, fg: Color, selected: bool) -> Style {
        if selected && self.reverse_states() {
            base
        } else {
            base.fg(fg)
        }
    }

    /// Selected text over `st` (which keeps its foreground and modifiers).
    pub fn on_selection(&self, st: Style) -> Style {
        if self.reverse_states() {
            st.add_modifier(Modifier::REVERSED)
        } else {
            st.bg(self.selection)
        }
    }

    /// A search hit over `st`: `match_fg` on `match`; underline and bold
    /// without colour.
    pub fn search_hit(&self, st: Style) -> Style {
        let st = st.fg(self.match_fg).bg(self.match_bg);
        if self.depth == Depth::None {
            st.add_modifier(Modifier::UNDERLINED | Modifier::BOLD)
        } else {
            st
        }
    }

    /// A find hit over `st` (the message role's bottom bar): a search
    /// hit, the `current` one bold and underlined (reversed as well
    /// without colour, where every hit is already bold and underlined).
    pub fn find_hit(&self, st: Style, current: bool) -> Style {
        let st = self.search_hit(st);
        match (current, self.depth == Depth::None) {
            (false, _) => st,
            (true, false) => st.add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
            (true, true) => st.add_modifier(Modifier::REVERSED),
        }
    }

    /// An insertion point over `st`: `insertion_fg` on `insertion`;
    /// reverse and underline in 16 colours (WP-01: `insertion` is reverse
    /// there) and without colour.
    pub fn insertion_mark(&self, st: Style) -> Style {
        if self.reverse_states() {
            st.add_modifier(Modifier::REVERSED | Modifier::UNDERLINED)
        } else {
            st.fg(self.insertion_fg).bg(self.insertion)
        }
    }

    /// A candidate insertion point in reveal mode (M6) over `st`:
    /// underlined `text` that does not fill the background (so unmarked
    /// candidates read as "available"; `insertion` is a background only and
    /// never a foreground, A-534). The **hot** point (hover / keyboard
    /// cursor) uses the inverted `insertion` colours like a committed point;
    /// **marked** points add bold. Without colour, underline (candidate),
    /// reverse+underline (hot) and bold (marked) carry the three states.
    pub fn candidate_mark(&self, st: Style, hot: bool, marked: bool) -> Style {
        let mut st = if hot {
            self.insertion_mark(st)
        } else if self.depth == Depth::None {
            st.add_modifier(Modifier::UNDERLINED)
        } else {
            st.fg(self.text).add_modifier(Modifier::UNDERLINED)
        };
        if marked {
            st = st.add_modifier(Modifier::BOLD);
        }
        st
    }

    /// A Scry difference over `st` (H3): `bg` on `warn` (modified),
    /// `danger` (removed) or `ok` (added), modified also underlined. In 16
    /// colours the colour is the
    /// foreground, reversed for one-sided changes and underlined for
    /// modified ones; without colour only those modifiers remain (a
    /// one-sided change is on one side only, so removed and added never
    /// meet). The current difference is also bold and underlined.
    pub fn diff_mark(&self, kind: ChangeKind, current: bool, st: Style) -> Style {
        let color = match kind {
            ChangeKind::Modified => self.warn,
            ChangeKind::Removed => self.danger,
            ChangeKind::Added => self.ok,
        };
        let one_sided = kind != ChangeKind::Modified;
        let st = match (self.depth, one_sided) {
            (Depth::None, true) => st.add_modifier(Modifier::REVERSED),
            (Depth::None, false) => st.add_modifier(Modifier::UNDERLINED),
            (Depth::C16, true) => st.fg(color).add_modifier(Modifier::REVERSED),
            (Depth::C16, false) => st
                .fg(color)
                .add_modifier(Modifier::UNDERLINED | Modifier::BOLD),
            // Modified is underlined at every depth, so its shape (not
            // only its hue) tells it from a one-sided change.
            (_, false) => st.fg(self.bg).bg(color).add_modifier(Modifier::UNDERLINED),
            (_, true) => st.fg(self.bg).bg(color),
        };
        if current {
            st.add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            st
        }
    }

    /// The active tool tab (and other accent chips such as the `N new`
    /// badge): `accent_fg` on `accent`, bold; reverse in low colour.
    pub fn active_tab(&self) -> Style {
        if self.reverse_states() {
            Style::default()
                .fg(self.accent)
                .add_modifier(Modifier::REVERSED | Modifier::BOLD)
        } else {
            Style::default()
                .fg(self.accent_fg)
                .bg(self.accent)
                .add_modifier(Modifier::BOLD)
        }
    }

    /// The active sub-tab (Proxy views, Recast tabs): `selection_fg` on
    /// `selection`, bold; bold and underline in low colour.
    pub fn active_subtab(&self) -> Style {
        if self.reverse_states() {
            Style::default()
                .fg(self.text)
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            Style::default()
                .fg(self.selection_fg)
                .bg(self.selection)
                .add_modifier(Modifier::BOLD)
        }
    }

    /// A dialog button: `accent`, or `danger` when destructive. Selected,
    /// it is filled (`accent_fg` on `accent`, `bg` on `danger`, bold), or
    /// reverse video in low colour (§5).
    pub fn button(&self, destructive: bool, selected: bool) -> Style {
        let (color, on) = if destructive {
            (self.danger, self.bg)
        } else {
            (self.accent, self.accent_fg)
        };
        match (selected, self.reverse_states()) {
            (false, _) => Style::default().fg(color),
            (true, true) => Style::default()
                .fg(color)
                .add_modifier(Modifier::REVERSED | Modifier::BOLD),
            (true, false) => Style::default()
                .fg(on)
                .bg(color)
                .add_modifier(Modifier::BOLD),
        }
    }

    // ---- role helpers (WP-01, REDESIGN §2.2; A-620) ----------------------

    /// An outcome or health state: its status colour. `danger` is also
    /// bold on a light 16-colour terminal, where `warn` is red too (A-532).
    #[allow(dead_code)] // views adopt it in their own packages (WP-01)
    pub fn status(&self, s: Status) -> Style {
        let fg = match s {
            Status::Ok => self.ok,
            Status::Warn => self.warn,
            Status::Danger => self.danger,
            Status::Info => self.info,
        };
        let st = Style::default().fg(fg);
        if s == Status::Danger && self.depth == Depth::C16 && self.variant == Variant::Light {
            st.add_modifier(Modifier::BOLD)
        } else {
            st
        }
    }

    /// An HTTP status code, bold: `1xx` muted, `2xx` ok, `3xx` info, `4xx`
    /// warn, `5xx` danger (the `http.status_*` syntax tokens, so a user
    /// override of one reaches every list); a code outside 100–599 is an
    /// error and reads as `5xx` (danger, REDESIGN §2.2 `ERR`); `None` (no
    /// response) muted. In 16 colours and without colour `5xx` is also
    /// underlined: on a light terminal `warn` and `danger` are both red.
    #[allow(dead_code)] // views adopt it in their own packages (WP-01)
    pub fn http_status(&self, code: Option<u16>) -> Style {
        let st = match code {
            None => Style::default().fg(self.text_muted),
            Some(100..=199) => self.syntax.http_status_1xx,
            Some(200..=299) => self.syntax.http_status_2xx,
            Some(300..=399) => self.syntax.http_status_3xx,
            Some(400..=499) => self.syntax.http_status_4xx,
            Some(_) => {
                let st = self.syntax.http_status_5xx;
                if self.reverse_states() {
                    st.add_modifier(Modifier::UNDERLINED)
                } else {
                    st
                }
            }
        };
        st.add_modifier(Modifier::BOLD)
    }

    /// An HTTP method: the safe ones (`GET HEAD OPTIONS TRACE`) in `text`,
    /// every state-changing method in `role.keyword` bold (`http.method`),
    /// so the eye finds the requests that change state (P3).
    #[allow(dead_code)] // views adopt it in their own packages (WP-01)
    pub fn http_method(&self, m: &[u8]) -> Style {
        if matches!(m, b"GET" | b"HEAD" | b"OPTIONS" | b"TRACE") {
            Style::default().fg(self.text)
        } else {
            self.syntax.http_method.add_modifier(Modifier::BOLD)
        }
    }

    /// A severity badge's text: the `severity.*` token. `Critical` is also
    /// underlined in 16 colours and without colour, so it differs from
    /// `High` by shape (both are bold there).
    #[allow(dead_code)] // views adopt it in their own packages (WP-01)
    pub fn severity(&self, level: Severity) -> Style {
        let sev = match level {
            Severity::Critical => Sev::Critical,
            Severity::High => Sev::High,
            Severity::Medium => Sev::Medium,
            Severity::Low => Sev::Low,
            Severity::Info | Severity::None => Sev::Info,
        };
        let st = self.severity.get(sev);
        if sev == Sev::Critical && self.reverse_states() {
            st.add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            st
        }
    }

    /// A scope mark: in scope `ok`, partly and out of scope `warn`,
    /// excluded `text_disabled` (always drawn with `●`/`○`/`×` and a word).
    #[allow(dead_code)] // views adopt it in their own packages (WP-01)
    pub fn scope(&self, mark: ScopeRole) -> Style {
        let fg = match mark {
            ScopeRole::In => self.ok,
            ScopeRole::Partly | ScopeRole::Out => self.warn,
            ScopeRole::Excluded => self.text_disabled,
        };
        Style::default().fg(fg)
    }

    /// A diff region: `text` on the `diff.*` background; in 16 colours
    /// the `diff.*` colour as the foreground in reverse video; without
    /// colour reverse (added, removed) or underline (changed); in 16
    /// colours a change is also underlined (light `remove` and `change`
    /// are both red). The `+ − ~` gutter is the view's job.
    #[allow(dead_code)] // views adopt it in their own packages (WP-01)
    pub fn diff(&self, kind: ChangeKind) -> Style {
        let bg = match kind {
            ChangeKind::Added => self.diff_add,
            ChangeKind::Removed => self.diff_remove,
            ChangeKind::Modified => self.diff_change,
        };
        match self.depth {
            Depth::None if kind == ChangeKind::Modified => {
                Style::default().add_modifier(Modifier::UNDERLINED)
            }
            Depth::None => Style::default().add_modifier(Modifier::REVERSED),
            Depth::C16 if kind == ChangeKind::Modified => Style::default()
                .fg(bg)
                .add_modifier(Modifier::REVERSED | Modifier::UNDERLINED),
            Depth::C16 => Style::default().fg(bg).add_modifier(Modifier::REVERSED),
            Depth::TrueColor | Depth::C256 => Style::default().fg(self.text).bg(bg),
        }
    }

    /// A filter or toggle chip: on is `key` bold in reverse video at every
    /// depth (the style views hand-built as `BOLD | REVERSED`); off is
    /// muted.
    #[allow(dead_code)] // views adopt it in their own packages (WP-01)
    pub fn chip(&self, on: bool) -> Style {
        if on {
            Style::default()
                .fg(self.key)
                .add_modifier(Modifier::BOLD | Modifier::REVERSED)
        } else {
            self.muted()
        }
    }

    /// A cell under a modal backdrop, over its drawn style `st`: no bold,
    /// underline or reverse, foreground `border`; without colour only the
    /// modifiers go (never SGR 2 / DIM, A-535).
    pub fn backdrop(&self, st: Style) -> Style {
        let st = st.remove_modifier(
            Modifier::BOLD | Modifier::UNDERLINED | Modifier::REVERSED | Modifier::DIM,
        );
        if self.depth == Depth::None {
            st
        } else {
            st.fg(self.border)
        }
    }
}

/// An outcome or health state for [`Theme::status`].
#[allow(dead_code)] // views adopt it in their own packages (WP-01)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Status {
    /// Success.
    Ok,
    /// Warning, caveat.
    Warn,
    /// Error, failure.
    Danger,
    /// Information.
    Info,
}

/// A scope mark for [`Theme::scope`] (REDESIGN §2.2 `scope.*`).
#[allow(dead_code)] // views adopt it in their own packages (WP-01)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScopeRole {
    /// In scope (`●`).
    In,
    /// Partly in scope: something below it is (`○`).
    Partly,
    /// Out of scope.
    Out,
    /// Excluded by a rule (`×`).
    Excluded,
}

impl From<ScopeMark> for ScopeRole {
    fn from(m: ScopeMark) -> Self {
        match m {
            ScopeMark::In => ScopeRole::In,
            ScopeMark::Partial => ScopeRole::Partly,
            ScopeMark::Out => ScopeRole::Out,
        }
    }
}

/// Every token's colour at every depth, after overrides.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    /// Indexed by `Tok as usize`.
    colors: Vec<TokenColor>,
    /// Indexed by `Syn as usize`.
    syntax: Vec<(TokenColor, Modifier)>,
    /// Indexed by `Sev as usize`.
    severity: Vec<(TokenColor, Modifier)>,
    palette: PaletteId,
}

impl Resolved {
    /// The built-in `palette` (a [`PaletteId`], or a [`Variant`] for its
    /// graphite palette) with `overrides` applied. Warnings name palette
    /// entries that the base does not have (possible with
    /// `inherits = "auto"`).
    pub fn new(palette: impl Into<PaletteId>, overrides: &ThemeOverrides) -> (Self, Vec<String>) {
        let palette = palette.into();
        let variant = palette.variant();
        let mut warnings = Vec::new();
        let lookup = |name: &str| -> Option<Swatch> {
            overrides
                .palette
                .iter()
                .rev()
                .find(|(n, _)| n == name)
                .map(|(_, p)| Swatch {
                    hex: p.hex,
                    c256: p.c256.unwrap_or_else(|| nearest_256(p.hex)),
                })
                .or_else(|| palette::builtin(palette, name))
        };
        // 1. Built-in mapping over the (possibly overridden) palette.
        let mut colors: Vec<TokenColor> = Tok::ALL
            .iter()
            .map(|t| {
                // Built-in names always exist (tested), so the fallback is
                // never used; it keeps this panic-free regardless.
                let s = lookup(t.palette()).unwrap_or(Swatch {
                    hex: Rgb(0x80, 0x80, 0x80),
                    c256: 244,
                });
                TokenColor {
                    hex: s.hex,
                    c256: s.c256,
                    c16: t.c16(variant),
                }
            })
            .collect();
        let mut apply = |cv: &ColorValue, inherited: TokenColor, snapshot: &[TokenColor]| {
            let mut out = match &cv.color {
                None => inherited,
                Some(ColorRef::Hex(h)) => TokenColor {
                    hex: *h,
                    c256: nearest_256(*h),
                    c16: inherited.c16,
                },
                Some(ColorRef::Palette(n)) => match lookup(n) {
                    Some(s) => TokenColor {
                        hex: s.hex,
                        c256: s.c256,
                        c16: inherited.c16,
                    },
                    None => {
                        warnings.push(format!("palette colour `{n}` is not defined; ignored"));
                        inherited
                    }
                },
                Some(ColorRef::Token(t)) => snapshot.get(*t as usize).copied().unwrap_or(inherited),
            };
            if let Some(c) = cv.c256 {
                out.c256 = c;
            }
            if let Some(a) = cv.c16 {
                out.c16 = a;
            }
            out
        };
        // 2. Direct values, then 3. token references (one level, against
        // the values after step 2).
        for pass_refs in [false, true] {
            let snapshot = colors.clone();
            for (tok, cv) in &overrides.colors {
                let is_ref = matches!(cv.color, Some(ColorRef::Token(_)));
                if is_ref != pass_refs {
                    continue;
                }
                if let Some(slot) = colors.get_mut(*tok as usize) {
                    *slot = apply(cv, *slot, &snapshot);
                }
            }
        }
        let mut style_of = |spec: styles::StyleSpec, value: Option<&StyleValue>| {
            let inherited = colors
                .get(spec.tok as usize)
                .copied()
                .unwrap_or(TokenColor {
                    hex: Rgb(0x80, 0x80, 0x80),
                    c256: 244,
                    c16: Ansi::Reset,
                });
            let Some(v) = value else {
                return (inherited, spec.mods);
            };
            let color = apply(&v.color, inherited, &colors);
            let mut mods = spec.mods;
            for (flag, m) in [
                (v.bold, Modifier::BOLD),
                (v.italic, Modifier::ITALIC),
                (v.underline, Modifier::UNDERLINED),
            ] {
                match flag {
                    Some(true) => mods.insert(m),
                    Some(false) => mods.remove(m),
                    None => {}
                }
            }
            (color, mods)
        };
        let syntax = Syn::ALL
            .iter()
            .map(|s| {
                let v = overrides
                    .syntax
                    .iter()
                    .rev()
                    .find(|(k, _)| k == s)
                    .map(|(_, v)| v);
                style_of(s.spec(), v)
            })
            .collect();
        let severity = Sev::ALL
            .iter()
            .map(|s| {
                let v = overrides
                    .severity
                    .iter()
                    .rev()
                    .find(|(k, _)| k == s)
                    .map(|(_, v)| v);
                style_of(s.spec(), v)
            })
            .collect();
        (
            Self {
                colors,
                syntax,
                severity,
                palette,
            },
            warnings,
        )
    }

    /// The colour of `tok` at every depth.
    pub fn get(&self, tok: Tok) -> TokenColor {
        self.colors
            .get(tok as usize)
            .copied()
            .unwrap_or(TokenColor {
                hex: Rgb(0x80, 0x80, 0x80),
                c256: 244,
                c16: Ansi::Reset,
            })
    }

    /// The theme for `depth`.
    pub fn at(&self, depth: Depth) -> Theme {
        let c = |t: Tok| color_at(self.get(t), depth);
        let style = |entry: Option<&(TokenColor, Modifier)>| match entry {
            Some((tc, mods)) => Style::new().fg(color_at(*tc, depth)).add_modifier(*mods),
            None => Style::new(),
        };
        Theme {
            bg: c(Tok::Bg),
            surface: c(Tok::Surface),
            surface_raised: c(Tok::SurfaceRaised),
            border: c(Tok::Border),
            border_focus: c(Tok::BorderFocus),
            text: c(Tok::Text),
            text_muted: c(Tok::TextMuted),
            accent: c(Tok::Accent),
            danger: c(Tok::Danger),
            warn: c(Tok::Warn),
            ok: c(Tok::Ok),
            selection: c(Tok::Selection),
            text_disabled: c(Tok::TextDisabled),
            accent_fg: c(Tok::AccentFg),
            key: c(Tok::Key),
            info: c(Tok::Info),
            selection_fg: c(Tok::SelectionFg),
            hover: c(Tok::Hover),
            match_bg: c(Tok::Match),
            match_fg: c(Tok::MatchFg),
            insertion: c(Tok::Insertion),
            insertion_fg: c(Tok::InsertionFg),
            control: c(Tok::Control),
            escape: c(Tok::Escape),
            diff_add: c(Tok::DiffAdd),
            diff_remove: c(Tok::DiffRemove),
            diff_change: c(Tok::DiffChange),
            syntax: SyntaxTheme::from_fn(|s| style(self.syntax.get(s as usize))),
            severity: SeverityTheme::from_fn(|s| style(self.severity.get(s as usize))),
            highlights: HIGHLIGHTS.map(|(_, t)| c(t)),
            depth,
            variant: self.palette.variant(),
            palette: self.palette,
            shell: crate::shell::Shell::Lens,
            glyphs: crate::shell::glyphs::Glyphs::Unicode,
            dim_unfocused: true,
            selection_dim: {
                // The pair as this depth shows it.
                let rgb = |t: Tok| {
                    let tc = self.get(t);
                    if depth == Depth::C256 {
                        color::xterm_rgb(tc.c256)
                    } else {
                        tc.hex
                    }
                };
                if contrast(rgb(Tok::TextMuted), rgb(Tok::Selection)) >= 4.5 {
                    c(Tok::TextMuted)
                } else {
                    c(Tok::SelectionFg)
                }
            },
            menu_icons: true,
            accent_note: None,
        }
    }

    /// Applies `[ui] accent` (§6.7) to `accent` and `border_focus`, unless
    /// `overrides` set that token itself (or the `orange` swatch both take):
    /// `theme.toml` wins over `[ui] accent`. `accent_fg` is re-chosen (black
    /// or white) when the palette's no longer reads on the new accent. The
    /// 16-colour values stay the palette's. Returns what the accent became.
    pub fn apply_accent(
        &mut self,
        choice: accent::AccentChoice,
        overrides: &ThemeOverrides,
    ) -> Option<accent::AccentNote> {
        let note = accent::resolve(choice, self.palette)?;
        let swatch_set = overrides.palette.iter().any(|(n, _)| n == "orange");
        let set_by_file = |t: Tok| swatch_set || overrides.colors.iter().any(|(k, _)| *k == t);
        let mut applied = false;
        for tok in [Tok::Accent, Tok::BorderFocus] {
            if set_by_file(tok) {
                continue;
            }
            if let Some(slot) = self.colors.get_mut(tok as usize) {
                slot.hex = note.hex;
                slot.c256 = note.c256;
                applied |= tok == Tok::Accent;
            }
        }
        if !applied {
            return None;
        }
        if !overrides.colors.iter().any(|(k, _)| *k == Tok::AccentFg) {
            let keep = self.get(Tok::AccentFg).hex;
            let fg = accent::text_on(note.hex, keep);
            if fg != keep {
                if let Some(slot) = self.colors.get_mut(Tok::AccentFg as usize) {
                    slot.hex = fg;
                    slot.c256 = nearest_256(fg);
                }
            }
        }
        Some(note)
    }

    /// Contrast problems (§4) in truecolor, one message each. A6 shows the
    /// first as a toast when a user theme loads.
    pub fn contrast_issues(&self) -> Vec<String> {
        let mut out = Vec::new();
        for check in contrast_checks_for(self.palette) {
            let r = contrast(self.get(check.fg).hex, self.get(check.bg).hex);
            if r + 1e-9 < check.min || r > check.max + 1e-9 {
                out.push(format!(
                    "{} on {} has contrast {r:.2}, {}",
                    check.fg.name(),
                    check.bg.name(),
                    check.target()
                ));
            }
        }
        out
    }
}

/// `tc` at `depth`.
pub fn color_at(tc: TokenColor, depth: Depth) -> Color {
    match depth {
        Depth::TrueColor => tc.hex.color(),
        Depth::C256 => Color::Indexed(tc.c256),
        Depth::C16 => tc.c16.color(),
        Depth::None => Color::Reset,
    }
}

/// One row of the §4 contrast table.
#[derive(Debug, Clone, Copy)]
pub struct ContrastCheck {
    /// Foreground (or the first colour of a pair).
    pub fg: Tok,
    /// Background.
    pub bg: Tok,
    /// Lowest allowed ratio.
    pub min: f64,
    /// Highest allowed ratio (`border` must stay recessive).
    pub max: f64,
}

impl ContrastCheck {
    fn target(&self) -> String {
        if self.max < 21.0 {
            format!("target {:.1}–{:.1}", self.min, self.max)
        } else {
            format!("target ≥ {:.1}", self.min)
        }
    }
}

/// The §4 contrast table for the graphite palettes, expanded to token
/// pairs.
#[allow(dead_code)] // tests
pub fn contrast_checks() -> Vec<ContrastCheck> {
    contrast_checks_for(PaletteId::Graphite)
}

/// The §4 contrast table for `palette`, expanded to token pairs: the
/// common rows, plus the high-contrast targets (text ≥ 13, muted ≥ 7 on
/// `bg`, `surface` and `selection`,
/// disabled ≥ 4.5, syntax, highlights and escapes ≥ 7, border ≥ 3) for a
/// high-contrast palette, or the recessive border band (1.8–3.0) for the
/// others.
pub fn contrast_checks_for(palette: PaletteId) -> Vec<ContrastCheck> {
    const ROLES: [Tok; 4] = [
        Tok::RoleName,
        Tok::RoleKeyword,
        Tok::RoleString,
        Tok::RoleLiteral,
    ];
    let mut v = Vec::new();
    let mut at_least = |fg: Tok, bg: Tok, min: f64| {
        v.push(ContrastCheck {
            fg,
            bg,
            min,
            max: 21.0,
        });
    };
    for bg in [Tok::Bg, Tok::Surface] {
        at_least(Tok::Text, bg, 7.0);
        for fg in ROLES.into_iter().chain([
            Tok::TextMuted,
            Tok::Danger,
            Tok::Warn,
            Tok::Ok,
            Tok::Info,
            Tok::Accent,
        ]) {
            at_least(fg, bg, 4.5);
        }
    }
    at_least(Tok::TextDisabled, Tok::Bg, 3.0);
    // WP-01 (A-529): disabled rows sit on menus and the status line too.
    at_least(Tok::TextDisabled, Tok::Surface, 3.0);
    at_least(Tok::Control, Tok::Bg, 3.0);
    at_least(Tok::Escape, Tok::Bg, 4.5);
    at_least(Tok::Escape, Tok::Selection, 3.0);
    at_least(Tok::BorderFocus, Tok::Bg, 3.0);
    at_least(Tok::SelectionFg, Tok::Selection, 4.5);
    at_least(Tok::MatchFg, Tok::Match, 4.5);
    at_least(Tok::InsertionFg, Tok::Insertion, 4.5);
    at_least(Tok::AccentFg, Tok::Accent, 4.5);
    for fg in ROLES.into_iter().chain([Tok::TextMuted, Tok::Text]) {
        at_least(fg, Tok::Selection, 3.0);
    }
    at_least(Tok::Selection, Tok::Bg, 1.3);
    // E5: the hovered control stays readable and visible as a band.
    at_least(Tok::Text, Tok::Hover, 7.0);
    at_least(Tok::TextMuted, Tok::Hover, 4.5);
    at_least(Tok::Hover, Tok::Bg, 1.2);
    for (_, hl) in HIGHLIGHTS {
        at_least(hl, Tok::Bg, 3.0);
        at_least(hl, Tok::Selection, 3.0);
    }
    // WP-01: the new surfaces and the critical badge.
    at_least(Tok::Text, Tok::SurfaceRaised, 7.0);
    at_least(Tok::TextMuted, Tok::SurfaceRaised, 4.5);
    for d in [Tok::DiffAdd, Tok::DiffRemove, Tok::DiffChange] {
        at_least(Tok::Text, d, 4.5);
    }
    at_least(Tok::Critical, Tok::Bg, 4.5);
    if palette.high_contrast() {
        at_least(Tok::Text, Tok::Bg, 13.0);
        for bg in [Tok::Bg, Tok::Surface, Tok::Selection] {
            at_least(Tok::TextMuted, bg, 7.0);
        }
        at_least(Tok::TextDisabled, Tok::Bg, 4.5);
        at_least(Tok::Border, Tok::Bg, 3.0);
        for fg in ROLES.into_iter().chain([Tok::Escape]) {
            at_least(fg, Tok::Bg, 7.0);
        }
        for (_, hl) in HIGHLIGHTS {
            at_least(hl, Tok::Bg, 7.0);
        }
    } else {
        v.push(ContrastCheck {
            fg: Tok::Border,
            bg: Tok::Bg,
            min: 1.8,
            max: 3.0,
        });
    }
    v
}

/// Everything a theme is built from; [`AppState`](crate::app::AppState)
/// keeps one and rebuilds the theme when any part changes (config reload,
/// probe answer).
#[derive(Debug, Clone, PartialEq)]
pub struct ThemeInputs {
    /// `[ui] theme`.
    pub choice: ThemeChoice,
    /// `[ui] color`.
    pub color: ColorSetting,
    /// `theme.toml`.
    pub overrides: ThemeOverrides,
    /// Environment variables, read once at startup.
    pub env: TermEnv,
    /// The terminal background, once the OSC 11 probe answered.
    pub background: Option<Rgb>,
    /// `[ui] shell` (U1): carried onto the built theme.
    pub shell: crate::shell::Shell,
    /// `[ui] glyphs` (U3): resolved against [`Self::env`] onto the theme.
    pub glyphs: crate::shell::glyphs::GlyphSetting,
    /// `[ui] dim_unfocused` (K5): carried onto the built theme.
    pub dim_unfocused: bool,
    /// `[ui] menu_icons` (K6): carried onto the built theme.
    pub menu_icons: bool,
    /// The terminal profile's hints for `auto` colour and glyphs (Q9).
    pub hints: crate::terminal::profile::ThemeHints,
    /// `[ui] accent` (§6.7): applied over the palette unless `theme.toml`
    /// sets the accent itself.
    pub accent: accent::AccentChoice,
}

/// Bare inputs, before any config is read: they build [`Theme::default`],
/// whose shell is lens, as is the config's own default (U7, see
/// `UiConfig::shell`); [`crate::app::AppState::from_config`] applies it.
impl Default for ThemeInputs {
    fn default() -> Self {
        Self {
            choice: ThemeChoice::default(),
            color: ColorSetting::default(),
            overrides: ThemeOverrides::default(),
            env: TermEnv::default(),
            background: None,
            shell: crate::shell::Shell::Lens,
            glyphs: crate::shell::glyphs::GlyphSetting::default(),
            dim_unfocused: true,
            menu_icons: true,
            hints: crate::terminal::profile::ThemeHints::default(),
            accent: accent::AccentChoice::default(),
        }
    }
}

impl ThemeInputs {
    /// The base theme: `inherits` in `theme.toml` wins over `[ui] theme`.
    pub fn effective_choice(&self) -> ThemeChoice {
        self.overrides.inherits.unwrap_or(self.choice)
    }

    /// Whether the terminal background matters (so worth probing).
    pub fn needs_background(&self) -> bool {
        self.effective_choice().needs_background()
            && detect::depth_hinted(self.color, &self.env, &self.hints) != Depth::None
    }

    /// The colour depth: detected or forced, capped at 16 for `ansi`.
    pub fn depth(&self) -> Depth {
        let d = detect::depth_hinted(self.color, &self.env, &self.hints);
        if self.effective_choice() == ThemeChoice::Ansi {
            d.max(Depth::C16)
        } else {
            d
        }
    }

    /// Builds the theme. Warnings: undefined palette names and, for a user
    /// theme, contrast problems (`Theme::validate` of theme.md §2).
    pub fn build(&self) -> (Theme, Vec<String>) {
        let choice = self.effective_choice();
        let palette = detect::palette(choice, self.background, &self.env);
        let (mut resolved, mut warnings) = Resolved::new(palette, &self.overrides);
        if !self.overrides.is_empty() {
            warnings.extend(resolved.contrast_issues());
        }
        let note = resolved.apply_accent(self.accent, &self.overrides);
        if let Some(near) = note.and_then(|n| n.near) {
            warnings.push(format!(
                "[ui] accent `{}` is close to `{near}` in {}; status may be harder to tell apart",
                self.accent.as_string(),
                palette.name()
            ));
        }
        let mut theme = resolved
            .at(self.depth())
            .with_shell(self.shell)
            .with_glyphs(self.glyphs.resolve_hinted(&self.env, self.hints.glyphs));
        theme.accent_note = note;
        theme.dim_unfocused = self.dim_unfocused;
        theme.menu_icons = self.menu_icons;
        (theme, warnings)
    }
}
