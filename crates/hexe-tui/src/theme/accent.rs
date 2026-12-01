//! The user's accent ("primary colour", `[ui] accent`, `docs/ux/theme.md`
//! §6.7): the palette's own accent (`default`: ember on the dark
//! palettes, plum on the light ones), a named preset, or any `#rrggbb`.
//!
//! A preset has one value for the dark palettes and one for the light
//! ones, each chosen to meet the accent targets in every built-in palette
//! (on `bg` and `surface` ≥ 4.5, on `selection` ≥ 3.0). A custom colour
//! keeps its hue and chroma; its OKLab lightness is stepped (0.01 a step,
//! away from the background) until those targets pass, so the result is
//! deterministic and always readable. The 256-colour index is the nearest
//! one that still meets the targets within the 0.5 tolerance. In 16 colours
//! and `none` the palette's own `c16` mapping is kept: the terminal's own
//! colours are used.
//!
//! Precedence: an explicit `accent` / `border_focus` (or a `[palette]
//! orange`, the accent swatch) in `theme.toml` wins, then `[ui] accent`,
//! then the palette's default.

use super::color::{contrast, delta_e, nearest_256, xterm_rgb, Rgb};
use super::palette::{self, PaletteId, Tok, Variant};

/// A named accent preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Preset {
    /// The warm orange of the dark palettes.
    Ember,
    /// The violet of the light palettes.
    Plum,
    /// A pink-red.
    Berry,
    /// A blue-violet.
    Indigo,
    /// A blue-green.
    Teal,
    /// An olive green.
    Moss,
}

impl Preset {
    /// Every preset, in the order the colours card shows them.
    pub const ALL: [Preset; 6] = [
        Preset::Ember,
        Preset::Plum,
        Preset::Berry,
        Preset::Indigo,
        Preset::Teal,
        Preset::Moss,
    ];

    /// The `[ui] accent` spelling.
    pub const fn name(self) -> &'static str {
        match self {
            Preset::Ember => "ember",
            Preset::Plum => "plum",
            Preset::Berry => "berry",
            Preset::Indigo => "indigo",
            Preset::Teal => "teal",
            Preset::Moss => "moss",
        }
    }

    /// The name shown on the colours card.
    pub const fn title(self) -> &'static str {
        match self {
            Preset::Ember => "Ember",
            Preset::Plum => "Plum",
            Preset::Berry => "Berry",
            Preset::Indigo => "Indigo",
            Preset::Teal => "Teal",
            Preset::Moss => "Moss",
        }
    }

    /// The preset's colour for a background `variant` (hex, xterm-256).
    pub const fn value(self, variant: Variant) -> (Rgb, u8) {
        match (self, variant) {
            (Preset::Ember, Variant::Dark) => (Rgb(0xff, 0x8c, 0x42), 209),
            (Preset::Ember, Variant::Light) => (Rgb(0xb0, 0x3a, 0x0a), 130),
            (Preset::Plum, Variant::Dark) => (Rgb(0xc7, 0x92, 0xea), 176),
            (Preset::Plum, Variant::Light) => (Rgb(0x7d, 0x2a, 0x9a), 90),
            (Preset::Berry, Variant::Dark) => (Rgb(0xf0, 0x7a, 0xae), 211),
            (Preset::Berry, Variant::Light) => (Rgb(0xb0, 0x1d, 0x63), 125),
            (Preset::Indigo, Variant::Dark) => (Rgb(0xa8, 0x9b, 0xff), 141),
            (Preset::Indigo, Variant::Light) => (Rgb(0x4b, 0x3c, 0xc4), 62),
            (Preset::Teal, Variant::Dark) => (Rgb(0x3c, 0xc7, 0xb4), 79),
            (Preset::Teal, Variant::Light) => (Rgb(0x00, 0x6b, 0x63), 23),
            (Preset::Moss, Variant::Dark) => (Rgb(0xb5, 0xc4, 0x54), 149),
            (Preset::Moss, Variant::Light) => (Rgb(0x5c, 0x6c, 0x00), 58),
        }
    }

    fn parse(s: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|p| p.name() == s)
    }
}

/// `[ui] accent`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AccentChoice {
    /// The palette's own accent.
    #[default]
    Default,
    /// A named preset.
    Preset(Preset),
    /// A colour of the user's: its hue and chroma, lightness adjusted per
    /// palette.
    Custom(Rgb),
}

/// The accepted `[ui] accent` spellings, for messages.
pub const ACCENT_VALUES: &str =
    "default, ember, plum, berry, indigo, teal, moss or a #rrggbb colour";

impl AccentChoice {
    /// Parses `default`, a preset name or `#rrggbb` (case-insensitive,
    /// surrounding blanks ignored). `#rgb` is accepted too.
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        let lower = s.to_ascii_lowercase();
        if lower == "default" {
            return Some(AccentChoice::Default);
        }
        if let Some(p) = Preset::parse(&lower) {
            return Some(AccentChoice::Preset(p));
        }
        Rgb::parse_hex(s).map(AccentChoice::Custom)
    }

    /// The `config.toml` spelling.
    pub fn as_string(self) -> String {
        match self {
            AccentChoice::Default => "default".to_owned(),
            AccentChoice::Preset(p) => p.name().to_owned(),
            AccentChoice::Custom(c) => c.to_string(),
        }
    }
}

/// What an accent became in one palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccentNote {
    /// The truecolor value used.
    pub hex: Rgb,
    /// The xterm-256 index used.
    pub c256: u8,
    /// The colour asked for, when its lightness had to be adjusted.
    pub adjusted_from: Option<Rgb>,
    /// The status colour it is close to (`danger`, `warn`, `ok`, `info`),
    /// if any: allowed, but worth a warning.
    pub near: Option<&'static str>,
}

/// Lowest accent contrast on `bg` and `surface`.
pub const MIN_ON_BG: f64 = 4.5;
/// Lowest accent contrast on `selection`.
pub const MIN_ON_SELECTION: f64 = 3.0;
/// Tolerance of the 256-colour check (theme.md §4).
const TOLERANCE_256: f64 = 0.5;
/// ΔE (OKLab) under which an accent counts as close to a status colour.
pub const NEAR_STATUS: f64 = 0.06;

/// The three backgrounds an accent is drawn on, in one palette.
#[derive(Debug, Clone, Copy)]
struct Grounds {
    bg: (Rgb, u8),
    surface: (Rgb, u8),
    selection: (Rgb, u8),
}

impl Grounds {
    fn of(palette: PaletteId) -> Self {
        let get = |name: &str| {
            palette::builtin(palette, name)
                .map_or((Rgb(0x80, 0x80, 0x80), 244), |s| (s.hex, s.c256))
        };
        Self {
            bg: get(Tok::Bg.palette()),
            surface: get(Tok::Surface.palette()),
            selection: get(Tok::Selection.palette()),
        }
    }

    fn passes(&self, c: Rgb) -> bool {
        contrast(c, self.bg.0) >= MIN_ON_BG
            && contrast(c, self.surface.0) >= MIN_ON_BG
            && contrast(c, self.selection.0) >= MIN_ON_SELECTION
    }

    fn passes_256(&self, i: u8) -> bool {
        let c = xterm_rgb(i);
        contrast(c, xterm_rgb(self.bg.1)) >= MIN_ON_BG - TOLERANCE_256
            && contrast(c, xterm_rgb(self.surface.1)) >= MIN_ON_BG - TOLERANCE_256
            && contrast(c, xterm_rgb(self.selection.1)) >= MIN_ON_SELECTION - TOLERANCE_256
    }
}

/// Whether `c` meets the accent targets in `palette` (truecolor).
#[allow(dead_code)] // tests
pub fn meets_targets(c: Rgb, palette: PaletteId) -> bool {
    Grounds::of(palette).passes(c)
}

/// Whether 256-colour index `i` meets the accent targets in `palette`
/// within the 0.5 tolerance.
pub fn meets_targets_256(i: u8, palette: PaletteId) -> bool {
    Grounds::of(palette).passes_256(i)
}

/// `c` with its lightness stepped (hue and chroma kept) until it meets the
/// accent targets in `palette`: lighter on a dark palette, darker on a
/// light one. Unchanged when it already meets them. Deterministic; never
/// panics (the last step is white or black, which always passes).
pub fn adjust(c: Rgb, palette: PaletteId) -> Rgb {
    let g = Grounds::of(palette);
    if g.passes(c) {
        return c;
    }
    let lab = c.oklab();
    let step = match palette.variant() {
        Variant::Dark => 0.01,
        Variant::Light => -0.01,
    };
    let mut l = lab.l;
    for _ in 0..=100 {
        l = (l + step).clamp(0.0, 1.0);
        let candidate = lab.with_lightness(l).to_rgb();
        if g.passes(candidate) {
            return candidate;
        }
        if l <= 0.0 || l >= 1.0 {
            break;
        }
    }
    match palette.variant() {
        Variant::Dark => Rgb(0xff, 0xff, 0xff),
        Variant::Light => Rgb(0, 0, 0),
    }
}

/// The 256-colour index for `c` in `palette`: the nearest index that meets
/// the targets within the tolerance, else the nearest index.
pub fn index_for(c: Rgb, palette: PaletteId) -> u8 {
    let g = Grounds::of(palette);
    let nearest = nearest_256(c);
    if g.passes_256(nearest) {
        return nearest;
    }
    let dist = |o: Rgb| {
        let d = |a: u8, b: u8| {
            let v = i32::from(a) - i32::from(b);
            v * v
        };
        2 * d(c.0, o.0) + 4 * d(c.1, o.1) + 3 * d(c.2, o.2)
    };
    (16..=255u8)
        .filter(|&i| g.passes_256(i))
        .min_by_key(|&i| (dist(xterm_rgb(i)), i))
        .unwrap_or(nearest)
}

/// The status colour (`danger`, `warn`, `ok`, `info`) of `palette` that
/// `c` is close to (ΔE below [`NEAR_STATUS`]), the nearest first.
pub fn near_status(c: Rgb, palette: PaletteId) -> Option<&'static str> {
    [Tok::Danger, Tok::Warn, Tok::Ok, Tok::Info]
        .into_iter()
        .filter_map(|t| {
            let s = palette::builtin(palette, t.palette())?;
            let d = delta_e(c, s.hex);
            (d < NEAR_STATUS).then_some((d, t.name()))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, n)| n)
}

/// What `choice` becomes in `palette`; `None` for `default` (the palette's
/// own accent stays).
pub fn resolve(choice: AccentChoice, palette: PaletteId) -> Option<AccentNote> {
    let (hex, c256, adjusted_from) = match choice {
        AccentChoice::Default => return None,
        AccentChoice::Preset(p) => {
            let (hex, c256) = p.value(palette.variant());
            // Every preset meets the targets as it is (tested); adjusting
            // keeps a future palette safe all the same.
            let fixed = adjust(hex, palette);
            if fixed == hex {
                let c256 = if meets_targets_256(c256, palette) {
                    c256
                } else {
                    index_for(hex, palette)
                };
                (hex, c256, None)
            } else {
                (fixed, index_for(fixed, palette), None)
            }
        }
        AccentChoice::Custom(c) => {
            let fixed = adjust(c, palette);
            (fixed, index_for(fixed, palette), (fixed != c).then_some(c))
        }
    };
    Some(AccentNote {
        hex,
        c256,
        adjusted_from,
        near: near_status(hex, palette),
    })
}

/// The colour `choice` draws in `palette` (the palette's own accent for
/// `default`): the colours card's swatch.
pub fn swatch(choice: AccentChoice, palette: PaletteId) -> (Rgb, u8) {
    match resolve(choice, palette) {
        Some(n) => (n.hex, n.c256),
        None => palette::builtin(palette, Tok::Accent.palette())
            .map_or((Rgb(0x80, 0x80, 0x80), 244), |s| (s.hex, s.c256)),
    }
}

/// Text on an accent `c`: `keep` (the palette's `accent_fg`) when it reads
/// at ≥ 4.5, else black or white, whichever reads better.
pub fn text_on(c: Rgb, keep: Rgb) -> Rgb {
    if contrast(keep, c) >= 4.5 {
        return keep;
    }
    let (black, white) = (Rgb(0, 0, 0), Rgb(0xff, 0xff, 0xff));
    if contrast(black, c) >= contrast(white, c) {
        black
    } else {
        white
    }
}

#[cfg(test)]
mod tests;
