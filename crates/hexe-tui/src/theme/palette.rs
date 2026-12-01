//! The built-in palettes (`graphite`, `graphite-light`, `nightshade`,
//! `high-contrast`, `high-contrast-light`; `docs/ux/theme.md` §6, REDESIGN
//! §2.2) and the colour tokens that name them.
//!
//! Two layers, as in a user `theme.toml`: a palette of named swatches
//! (hex plus xterm-256 index), and a token table that maps every colour
//! token to a palette name plus its 16-colour value per variant. Every
//! built-in palette defines the same names, so a user override of
//! `[palette] orange` retargets every token that uses it in any palette.

use super::color::{Ansi, Rgb};

/// Light or dark background: which built-in palette, and which `c16`
/// column, applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Variant {
    /// Dark background (the default).
    #[default]
    Dark,
    /// Light background.
    Light,
}

impl Variant {
    /// The variant for a terminal background colour: luminance above 0.5
    /// is light (§2).
    pub fn for_background(bg: Rgb) -> Self {
        if bg.luminance() > 0.5 {
            Variant::Light
        } else {
            Variant::Dark
        }
    }
}

/// A token's colour at every depth.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TokenColor {
    /// Truecolor value.
    pub hex: Rgb,
    /// xterm-256 index.
    pub c256: u8,
    /// 16-colour value.
    pub c16: Ansi,
}

/// A named palette colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Swatch {
    /// Truecolor value.
    pub hex: Rgb,
    /// xterm-256 index.
    pub c256: u8,
}

/// Defines [`Tok`] and its built-in mapping from one table, so a token can
/// never lack a palette entry or a 16-colour value.
macro_rules! color_tokens {
    ($( $(#[$doc:meta])* $variant:ident => $name:literal, $palette:literal, $dark:ident, $light:ident; )*) => {
        /// A colour token: the UI tokens of §3.1, the syntax roles of §3.2
        /// and the highlight colours of §3.4.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum Tok {
            $( $(#[$doc])* $variant, )*
        }

        impl Tok {
            /// Every token, in table order (the index of `t` is `t as usize`).
            pub const ALL: &'static [Tok] = &[$(Tok::$variant),*];
            /// Number of tokens.
            #[allow(dead_code)] // tests
            pub const COUNT: usize = Self::ALL.len();

            /// Name in `theme.toml`: `accent`, `role.name`, `highlight.red`.
            pub const fn name(self) -> &'static str {
                match self {
                    $(Tok::$variant => $name,)*
                }
            }

            /// The built-in palette name this token takes its colour from.
            pub const fn palette(self) -> &'static str {
                match self {
                    $(Tok::$variant => $palette,)*
                }
            }

            /// The built-in 16-colour value for `variant`.
            pub const fn c16(self, variant: Variant) -> Ansi {
                match (self, variant) {
                    $(
                        (Tok::$variant, Variant::Dark) => Ansi::$dark,
                        (Tok::$variant, Variant::Light) => Ansi::$light,
                    )*
                }
            }
        }
    };
}

color_tokens! {
    /// Screen background.
    Bg => "bg", "background", Reset, Reset;
    /// Tab bar, status bar, overlays.
    Surface => "surface", "surface", Reset, Reset;
    /// A lifted surface: the selected card in a list of cards, a dialog's
    /// command-review block (REDESIGN §2.2). No band in 16 colours.
    SurfaceRaised => "surface_raised", "raised", Reset, Reset;
    /// Unfocused pane borders, splitter grips, status-bar separators.
    Border => "border", "border", BrightBlack, BrightBlack;
    /// The focused pane's border and overlay borders.
    BorderFocus => "border_focus", "orange", BrightCyan, Magenta;
    /// Body text, unfocused pane titles.
    Text => "text", "foreground", Reset, Reset;
    /// Secondary text.
    TextMuted => "text_muted", "muted", BrightBlack, BrightBlack;
    /// Unavailable items, `(kitty)` chords.
    TextDisabled => "text_disabled", "disabled", BrightBlack, BrightBlack;
    /// Active tool, focus marker and title, palette prompt and matches.
    Accent => "accent", "orange", BrightCyan, Magenta;
    /// Text on `accent`.
    AccentFg => "accent_fg", "on_accent", Reverse, Reverse;
    /// Key labels in hints, empty states, toasts and the palette.
    Key => "key", "foreground", Reset, Reset;
    /// Errors, destructive buttons.
    Danger => "danger", "red", BrightRed, Red;
    /// Warnings, `Intercept on`. Red on a light 16-colour terminal, where
    /// yellow on white is unreadable (A-532).
    Warn => "warn", "amber", Yellow, Red;
    /// Success.
    Ok => "ok", "green", BrightGreen, Green;
    /// Informational accents, 3xx status, low severity.
    Info => "info", "blue", BrightBlue, Blue;
    /// Selected row and selected text background.
    Selection => "selection", "selection", Reverse, Reverse;
    /// Text on `selection`.
    SelectionFg => "selection_fg", "foreground", Reverse, Reverse;
    /// Background of the control under the pointer (E5), a step weaker
    /// than `selection`. 16 colours and no colour underline instead, so
    /// the `c16` value is unused.
    Hover => "hover", "hover", Reset, Reset;
    /// Search and filter hit background.
    Match => "match", "match", Yellow, Yellow;
    /// Text on `match`.
    MatchFg => "match_fg", "foreground", Black, Black;
    /// Insertion-point background, never a foreground (A-534). Reverse
    /// video in 16 colours.
    Insertion => "insertion", "insertion", Reverse, Reverse;
    /// Text on `insertion`.
    InsertionFg => "insertion_fg", "foreground", Reverse, Reverse;
    /// Decoration only: hex offsets and rails, tab and clip markers.
    Control => "control", "decoration", BrightBlack, BrightBlack;
    /// Escaped content (`\xNN`, `\u{…}`), drawn underlined.
    Escape => "escape", "amber", Yellow, Red;
    /// Syntax role: things that name.
    RoleName => "role.name", "azure", BrightBlue, Blue;
    /// Syntax role: the verb or structure.
    RoleKeyword => "role.keyword", "purple", BrightMagenta, Magenta;
    /// Syntax role: quoted or free values.
    RoleString => "role.string", "mint", BrightGreen, Green;
    /// Syntax role: numbers, true/false/null.
    RoleLiteral => "role.literal", "cyan", Green, Cyan;
    /// Row highlight: red.
    HighlightRed => "highlight.red", "red", BrightRed, Red;
    /// Row highlight: orange.
    HighlightOrange => "highlight.orange", "tangerine", Yellow, Yellow;
    /// Row highlight: yellow.
    HighlightYellow => "highlight.yellow", "yellow", BrightYellow, Yellow;
    /// Row highlight: green.
    HighlightGreen => "highlight.green", "green", BrightGreen, Green;
    /// Row highlight: cyan.
    HighlightCyan => "highlight.cyan", "cyan", Cyan, Cyan;
    /// Row highlight: blue.
    HighlightBlue => "highlight.blue", "blue", BrightBlue, Blue;
    /// Row highlight: pink.
    HighlightPink => "highlight.pink", "pink", BrightMagenta, Magenta;
    /// Row highlight: magenta.
    HighlightMagenta => "highlight.magenta", "magenta", Magenta, Magenta;
    /// Row highlight: gray.
    HighlightGray => "highlight.gray", "muted", BrightBlack, BrightBlack;
    /// The `CRIT` severity badge (style token `severity.critical`).
    Critical => "critical", "crimson", BrightMagenta, BrightMagenta;
    /// Diff background: added (Comparer, Scry, Recast change marks).
    DiffAdd => "diff.add", "diff_add", Green, Green;
    /// Diff background: removed.
    DiffRemove => "diff.remove", "diff_remove", Red, Red;
    /// Diff background: changed.
    DiffChange => "diff.change", "diff_change", Yellow, Red;
}

impl Tok {
    /// The token named `name` (`theme.toml` spelling).
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|t| t.name() == name)
    }

    /// Tokens settable in `[ui]`.
    pub fn is_ui(self) -> bool {
        !self.name().contains('.')
    }
}

/// A built-in palette (REDESIGN §2.2, `docs/ux/theme.md` §6): which
/// swatches the tokens take, and through [`PaletteId::variant`] which
/// 16-colour column applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, PartialOrd, Ord)]
pub enum PaletteId {
    /// The graphite workbench on a dark background (the default).
    #[default]
    Graphite,
    /// Graphite on a light background.
    GraphiteLight,
    /// A violet-cast graphite with the same ember accent (dark).
    Nightshade,
    /// High contrast on black: text ≥ 13:1, borders ≥ 3:1.
    HighContrast,
    /// High contrast on white.
    HighContrastLight,
}

impl PaletteId {
    /// Every built-in palette, in documentation order.
    pub const ALL: [PaletteId; 5] = [
        PaletteId::Graphite,
        PaletteId::GraphiteLight,
        PaletteId::Nightshade,
        PaletteId::HighContrast,
        PaletteId::HighContrastLight,
    ];

    /// The `[ui] theme` / `inherits` spelling.
    pub const fn name(self) -> &'static str {
        match self {
            PaletteId::Graphite => "graphite",
            PaletteId::GraphiteLight => "graphite-light",
            PaletteId::Nightshade => "nightshade",
            PaletteId::HighContrast => "high-contrast",
            PaletteId::HighContrastLight => "high-contrast-light",
        }
    }

    /// Parses a palette name; `dark` and `light` are aliases of
    /// `graphite` and `graphite-light`.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "dark" => Some(PaletteId::Graphite),
            "light" => Some(PaletteId::GraphiteLight),
            _ => Self::ALL.iter().copied().find(|p| p.name() == s),
        }
    }

    /// Dark or light background: the 16-colour column this palette uses.
    pub const fn variant(self) -> Variant {
        match self {
            PaletteId::Graphite | PaletteId::Nightshade | PaletteId::HighContrast => Variant::Dark,
            PaletteId::GraphiteLight | PaletteId::HighContrastLight => Variant::Light,
        }
    }

    /// True for the high-contrast palettes, which have their own contrast
    /// targets (theme.md §4: text ≥ 13, borders ≥ 3 instead of recessive).
    pub const fn high_contrast(self) -> bool {
        matches!(self, PaletteId::HighContrast | PaletteId::HighContrastLight)
    }
}

impl From<Variant> for PaletteId {
    /// The graphite palette of a background variant.
    fn from(v: Variant) -> Self {
        match v {
            Variant::Dark => PaletteId::Graphite,
            Variant::Light => PaletteId::GraphiteLight,
        }
    }
}

/// Shorthand for the palette tables.
const fn sw(hex: u32, c256: u8) -> (Rgb, u8) {
    // Truncation is the point: the three low bytes are r, g, b.
    #[allow(clippy::cast_possible_truncation)]
    let rgb = Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
    (rgb, c256)
}

/// Number of built-in palette names.
const N: usize = 30;

/// Built-in palette names, in documentation order.
pub const PALETTE_NAMES: [&str; N] = [
    "background",
    "surface",
    "border",
    "orange",
    "foreground",
    "muted",
    "disabled",
    "decoration",
    "on_accent",
    "red",
    "amber",
    "green",
    "blue",
    "selection",
    "match",
    "insertion",
    "azure",
    "purple",
    "mint",
    "cyan",
    "tangerine",
    "yellow",
    "pink",
    "magenta",
    "hover",
    "raised",
    "crimson",
    "diff_add",
    "diff_remove",
    "diff_change",
];

/// `graphite`, in [`PALETTE_NAMES`] order (theme.md §6.1).
const GRAPHITE: [(Rgb, u8); N] = [
    sw(0x16181d, 234),
    sw(0x22252c, 235),
    sw(0x4a505c, 239),
    sw(0xff8c42, 209),
    sw(0xd8dce3, 253),
    sw(0x8f96a3, 246),
    // WP-01 (A-529): was #636a76 · 242, 2.81 on `surface`; now 3.55.
    sw(0x737a86, 244),
    sw(0x636a76, 242),
    sw(0x16181d, 234),
    sw(0xf47067, 203),
    sw(0xe8b339, 179),
    sw(0x5fb86c, 71),
    sw(0x6cb6ff, 75),
    sw(0x33415a, 238),
    sw(0x5c4b00, 58),
    sw(0x4d2e12, 52),
    sw(0x6cb6ff, 75),
    sw(0xdcbdfb, 183),
    sw(0x8ddb8c, 114),
    sw(0x56d4dd, 80),
    sw(0xf0883e, 208),
    sw(0xe8b339, 179),
    sw(0xf69dc8, 218),
    sw(0xd787d7, 176),
    sw(0x2a2e37, 236),
    sw(0x2b2f38, 236),
    sw(0xff5f87, 204),
    // The 256 indices of the diff backgrounds are pinned to hue cells:
    // the nearest-colour mapping collapses them to grey.
    sw(0x1f3a28, 22),
    sw(0x46232a, 52),
    sw(0x3d3518, 58),
];

/// `graphite-light`, in [`PALETTE_NAMES`] order (theme.md §6.2).
const GRAPHITE_LIGHT: [(Rgb, u8); N] = [
    sw(0xfbfbfc, 231),
    sw(0xe8ebf0, 255),
    sw(0xa9b0bb, 249),
    // Plum (user decision 2026-11-28): ember sat on top of `danger` here.
    sw(0x7d2a9a, 90),
    sw(0x1f2328, 235),
    sw(0x59616e, 241),
    // WP-01 (A-529): was #868d98 · 246; now 3.62 on `surface`.
    sw(0x737a86, 244),
    sw(0x868d98, 246),
    sw(0xffffff, 231),
    sw(0xc4291c, 160),
    sw(0x8a5a00, 94),
    sw(0x17702f, 22),
    sw(0x0b62c4, 26),
    sw(0xc8daf4, 189),
    sw(0xffe17a, 222),
    sw(0xffd6ad, 223),
    sw(0x0b5cad, 25),
    // Berry, moved off the plum accent (was #7a3fc2 · 97).
    sw(0xa3175f, 125),
    sw(0x17702f, 22),
    sw(0x0a6f78, 24),
    sw(0xb35200, 166),
    sw(0x8a6700, 94),
    sw(0xc2407f, 162),
    sw(0x9a3fb5, 133),
    sw(0xdde1e8, 254),
    sw(0xdde1e8, 254),
    // Was #a3124a, now ≈ the berry keyword.
    sw(0x7a0019, 88),
    sw(0xd9f2df, 194),
    sw(0xf8dade, 224),
    sw(0xf6ecc8, 230),
];

/// `nightshade`, in [`PALETTE_NAMES`] order (theme.md §6.3): graphite
/// with a violet cast; accent, status and syntax colours as graphite.
const NIGHTSHADE: [(Rgb, u8); N] = [
    sw(0x141219, 233),
    sw(0x1e1b25, 234),
    sw(0x4c4659, 239),
    sw(0xff8c42, 209),
    sw(0xddd8e6, 253),
    sw(0x9a92aa, 247),
    sw(0x7a7289, 244),
    sw(0x6a6378, 242),
    sw(0x141219, 233),
    sw(0xf47067, 203),
    sw(0xe8b339, 179),
    sw(0x5fb86c, 71),
    sw(0x7fb8ff, 111),
    sw(0x3a3152, 237),
    sw(0x5c4b00, 58),
    sw(0x4d2e12, 52),
    sw(0x6cb6ff, 75),
    sw(0xdcbdfb, 183),
    sw(0x8ddb8c, 114),
    sw(0x56d4dd, 80),
    sw(0xf0883e, 208),
    sw(0xe8b339, 179),
    sw(0xf69dc8, 218),
    sw(0xd787d7, 176),
    sw(0x282432, 235),
    sw(0x282432, 235),
    sw(0xff5f87, 204),
    sw(0x1f3a28, 22),
    sw(0x46232a, 52),
    sw(0x3d3518, 58),
];

/// `high-contrast`, in [`PALETTE_NAMES`] order (theme.md §6.4). The
/// graphite syntax and highlight colours are already ≥ 7:1 on black.
const HIGH_CONTRAST: [(Rgb, u8); N] = [
    sw(0x000000, 16),
    sw(0x101010, 233),
    sw(0x8c8c8c, 245),
    sw(0xffa14a, 215),
    sw(0xffffff, 231),
    sw(0xd2d2d2, 252),
    sw(0xa6a6a6, 248),
    sw(0x8c8c8c, 245),
    sw(0x000000, 16),
    sw(0xff7070, 203),
    sw(0xffd24d, 221),
    sw(0x63e67f, 78),
    sw(0x80c8ff, 117),
    // #143366 · 18 (REDESIGN: #1e4b8f · 24): muted ≥ 7:1 on the selection.
    sw(0x143366, 18),
    sw(0x5c4b00, 58),
    sw(0x5a3300, 58),
    // role.name = `info`, as in graphite (azure = blue).
    sw(0x80c8ff, 117),
    sw(0xdcbdfb, 183),
    sw(0x8ddb8c, 114),
    sw(0x56d4dd, 80),
    sw(0xf0883e, 208),
    // highlight.yellow = `warn`, as in graphite (not graphite's #e8b339).
    sw(0xffd24d, 221),
    sw(0xf69dc8, 218),
    sw(0xd787d7, 176),
    sw(0x262626, 235),
    sw(0x1c1c1c, 234),
    sw(0xff7aa8, 211),
    sw(0x0f3d1c, 22),
    sw(0x4d1418, 52),
    sw(0x423400, 58),
];

/// `high-contrast-light`, in [`PALETTE_NAMES`] order (theme.md §6.5):
/// syntax and highlight colours darkened to ≥ 7:1 on white.
const HIGH_CONTRAST_LIGHT: [(Rgb, u8); N] = [
    sw(0xffffff, 231),
    sw(0xf0f0f0, 255),
    sw(0x6e6e6e, 242),
    // Plum (user decision 2026-11-28), was #9c3300.
    sw(0x5e1a78, 54),
    sw(0x000000, 16),
    sw(0x303030, 236),
    sw(0x5a5a5a, 240),
    sw(0x6e6e6e, 242),
    sw(0xffffff, 231),
    sw(0xa80000, 124),
    // Olive, not the REDESIGN #6b4200: that brown sat beside the accent and danger.
    sw(0x575700, 58),
    sw(0x005a1e, 22),
    // 19, not the nearest 25: 25 is 6.4:1 on white, under 7 (highlight.blue).
    sw(0x0042a8, 19),
    sw(0xbcd6ff, 153),
    sw(0xffe066, 221),
    sw(0xffcf99, 222),
    sw(0x09529b, 24),
    // A darker berry (was the purple #6a35a8, now beside the plum accent).
    sw(0x8a1050, 89),
    sw(0x146329, 22),
    sw(0x085f67, 23),
    sw(0x7a3400, 52),
    // highlight.yellow shares the `warn` olive (7.6:1 on white).
    sw(0x575700, 58),
    sw(0x8f2f5d, 89),
    sw(0x752f89, 90),
    sw(0xe6e6e6, 254),
    sw(0xe2e2e2, 254),
    // Was #8a0036, now ≈ the berry keyword.
    sw(0x6e0014, 52),
    sw(0xcdeed6, 194),
    sw(0xf6cfd3, 224),
    sw(0xf2e4b0, 223),
];

/// The built-in swatch `name` of `palette` (a [`PaletteId`], or a
/// [`Variant`] for its graphite palette).
pub fn builtin(palette: impl Into<PaletteId>, name: &str) -> Option<Swatch> {
    let table = match palette.into() {
        PaletteId::Graphite => &GRAPHITE,
        PaletteId::GraphiteLight => &GRAPHITE_LIGHT,
        PaletteId::Nightshade => &NIGHTSHADE,
        PaletteId::HighContrast => &HIGH_CONTRAST,
        PaletteId::HighContrastLight => &HIGH_CONTRAST_LIGHT,
    };
    let i = PALETTE_NAMES.iter().position(|n| *n == name)?;
    table.get(i).map(|&(hex, c256)| Swatch { hex, c256 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn token_names_are_unique_and_palette_names_exist() {
        let names: HashSet<&str> = Tok::ALL.iter().map(|t| t.name()).collect();
        assert_eq!(names.len(), Tok::COUNT);
        for (i, t) in Tok::ALL.iter().enumerate() {
            assert_eq!(*t as usize, i);
            assert_eq!(Tok::from_name(t.name()), Some(*t));
            for p in PaletteId::ALL {
                assert!(builtin(p, t.palette()).is_some(), "{}", t.name());
            }
        }
        assert!(builtin(Variant::Dark, "nope").is_none());
    }

    #[test]
    fn spot_values_match_the_spec_tables() {
        let d = |n| builtin(Variant::Dark, n).map(|s| (s.hex.to_string(), s.c256));
        let l = |n| builtin(Variant::Light, n).map(|s| (s.hex.to_string(), s.c256));
        assert_eq!(d("orange"), Some(("#ff8c42".to_owned(), 209)));
        assert_eq!(d("muted"), Some(("#8f96a3".to_owned(), 246)));
        assert_eq!(d("red"), Some(("#f47067".to_owned(), 203)));
        assert_eq!(d("magenta"), Some(("#d787d7".to_owned(), 176)));
        assert_eq!(l("decoration"), Some(("#868d98".to_owned(), 246)));
        assert_eq!(l("on_accent"), Some(("#ffffff".to_owned(), 231)));
        // WP-01 16-colour mapping (A-531, A-532).
        assert_eq!(Tok::Accent.c16(Variant::Light), Ansi::Magenta);
        assert_eq!(Tok::Accent.c16(Variant::Dark), Ansi::BrightCyan);
        assert_eq!(Tok::Warn.c16(Variant::Light), Ansi::Red);
        assert_eq!(Tok::RoleLiteral.c16(Variant::Dark), Ansi::Green);
        assert_eq!(d("disabled"), Some(("#737a86".to_owned(), 244)));
        assert_eq!(l("disabled"), Some(("#737a86".to_owned(), 244)));
        assert_eq!(d("decoration"), Some(("#636a76".to_owned(), 242)));
        assert_eq!(d("hover"), Some(("#2a2e37".to_owned(), 236)));
        assert_eq!(l("hover"), Some(("#dde1e8".to_owned(), 254)));
    }

    /// REDESIGN §2.2: one spot check per new palette and every new name.
    #[test]
    fn new_palettes_follow_the_redesign_table() {
        let at = |p, n| builtin(p, n).map(|s| (s.hex.to_string(), s.c256));
        let s = |h: &str, i: u8| Some((h.to_owned(), i));
        assert_eq!(at(PaletteId::Nightshade, "background"), s("#141219", 233));
        assert_eq!(at(PaletteId::Nightshade, "orange"), s("#ff8c42", 209));
        assert_eq!(at(PaletteId::Nightshade, "selection"), s("#3a3152", 237));
        assert_eq!(at(PaletteId::HighContrast, "foreground"), s("#ffffff", 231));
        assert_eq!(at(PaletteId::HighContrast, "orange"), s("#ffa14a", 215));
        assert_eq!(
            at(PaletteId::HighContrastLight, "border"),
            s("#6e6e6e", 242)
        );
        assert_eq!(at(PaletteId::HighContrastLight, "orange"), s("#5e1a78", 54));
        assert_eq!(at(PaletteId::Graphite, "raised"), s("#2b2f38", 236));
        assert_eq!(at(PaletteId::Graphite, "crimson"), s("#ff5f87", 204));
        assert_eq!(at(PaletteId::GraphiteLight, "diff_add"), s("#d9f2df", 194));
        assert_eq!(at(PaletteId::Graphite, "diff_remove"), s("#46232a", 52));
        assert_eq!(at(PaletteId::Graphite, "diff_change"), s("#3d3518", 58));
    }

    #[test]
    fn palette_ids_parse_with_aliases_and_pick_their_variant() {
        for p in PaletteId::ALL {
            assert_eq!(PaletteId::parse(p.name()), Some(p));
        }
        assert_eq!(PaletteId::parse("dark"), Some(PaletteId::Graphite));
        assert_eq!(PaletteId::parse("light"), Some(PaletteId::GraphiteLight));
        assert_eq!(PaletteId::parse("solarized"), None);
        assert_eq!(PaletteId::Nightshade.variant(), Variant::Dark);
        assert_eq!(PaletteId::HighContrastLight.variant(), Variant::Light);
        assert!(PaletteId::HighContrast.high_contrast());
        assert!(!PaletteId::Nightshade.high_contrast());
        assert_eq!(PaletteId::from(Variant::Light), PaletteId::GraphiteLight);
    }

    #[test]
    fn background_luminance_picks_the_variant() {
        assert_eq!(Variant::for_background(Rgb(0, 0, 0)), Variant::Dark);
        assert_eq!(Variant::for_background(Rgb(255, 255, 255)), Variant::Light);
        assert_eq!(
            Variant::for_background(Rgb(0xfb, 0xfb, 0xfc)),
            Variant::Light
        );
        assert_eq!(
            Variant::for_background(Rgb(0x80, 0x80, 0x80)),
            Variant::Dark
        );
    }
}
