//! The start sign's colours (`docs/ux/theme.md` §11.2).
//!
//! Every colour of the sign and its effects is one [`Ink`]: a reference
//! colour designed against the reference accent ([`REF_ACCENT`], graphite's
//! orange). A [`Kit`] re-tints all of them for a theme by turning each hue
//! by the angle between the reference accent and the theme's accent, so a
//! user accent (`[ui] accent`) or a `theme.toml` override moves the whole
//! sign with it, and the default theme gets the reference colours exactly.
//! Neutral inks (white, greys) have no hue and stay as they are; the
//! background is the theme's `bg`.

use ratatui::style::Color;

use super::color::xterm_rgb;
use super::{Depth, Theme};

/// A colour as linear-mixable floats, each channel 0..=1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct C(pub f32, pub f32, pub f32);

impl C {
    /// Black.
    pub const BLACK: C = C(0.0, 0.0, 0.0);
    /// White.
    pub const WHITE: C = C(1.0, 1.0, 1.0);

    /// `self` moved towards `to` by `k` (clamped to 0..=1).
    pub fn mix(self, to: C, k: f32) -> C {
        let k = k.clamp(0.0, 1.0);
        C(
            self.0 + (to.0 - self.0) * k,
            self.1 + (to.1 - self.1) * k,
            self.2 + (to.2 - self.2) * k,
        )
    }

    /// The largest channel difference to `o`.
    pub fn diff(self, o: C) -> f32 {
        (self.0 - o.0)
            .abs()
            .max((self.1 - o.1).abs())
            .max((self.2 - o.2).abs())
    }

    /// `self` moved towards `to`, no channel by more than `step`.
    pub fn approach(self, to: C, step: f32) -> C {
        let f = |a: f32, b: f32| a + (b - a).clamp(-step, step);
        C(f(self.0, to.0), f(self.1, to.1), f(self.2, to.2))
    }

    /// The 8-bit channels.
    pub fn bytes(self) -> (u8, u8, u8) {
        // In 0..=255 after the clamp.
        let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        (b(self.0), b(self.1), b(self.2))
    }

    fn from_bytes(r: u8, g: u8, b: u8) -> C {
        C(
            f32::from(r) / 255.0,
            f32::from(g) / 255.0,
            f32::from(b) / 255.0,
        )
    }

    /// Perceived lightness, 0..=1 (a plain weighted sum).
    pub fn light(self) -> f32 {
        0.299 * self.0 + 0.587 * self.1 + 0.114 * self.2
    }

    fn hsl(self) -> (f32, f32, f32) {
        let (r, g, b) = (self.0, self.1, self.2);
        let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
        let l = (hi + lo) / 2.0;
        let d = hi - lo;
        if d < 1e-5 {
            return (0.0, 0.0, l);
        }
        let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-5);
        let h = if hi == r {
            ((g - b) / d).rem_euclid(6.0)
        } else if hi == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        (h * 60.0, s.min(1.0), l)
    }

    fn from_hsl(h: f32, s: f32, l: f32) -> C {
        let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
        let hp = h.rem_euclid(360.0) / 60.0;
        let x = c * (1.0 - (hp.rem_euclid(2.0) - 1.0).abs());
        let (r, g, b) = match hp as u8 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        let m = l - c / 2.0;
        C(r + m, g + m, b + m)
    }
}

/// The colour a ramp of `stops` has at `k` (0..=1), as the preview's.
pub fn ramp(stops: &[C], k: f32) -> C {
    let Some(last) = stops.len().checked_sub(1) else {
        return C::BLACK;
    };
    let k = k.clamp(0.0, 0.9999) * last as f32;
    let i = (k as usize).min(last.saturating_sub(1));
    match (stops.get(i), stops.get(i + 1)) {
        (Some(a), Some(b)) => a.mix(*b, k - i as f32),
        (Some(a), None) => *a,
        _ => C::BLACK,
    }
}

/// The accent the reference colours were designed against.
pub const REF_ACCENT: (u8, u8, u8) = (0xff, 0x8c, 0x42);

macro_rules! inks {
    ($($name:ident = $hex:literal,)*) => {
        /// One named colour of the start sign.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[allow(missing_docs)]
        pub enum Ink { $($name,)* }
        const REFS: &[u32] = &[$($hex,)*];
    };
}

inks! {
    Accent = 0xff8c42,
    Hot = 0xffd9a8,
    Deep = 0x7a3512,
    Mag = 0xff3fa4,
    Cyan = 0x35d6ff,
    Vio = 0xa35bff,
    Green = 0x6fdc3c,
    // Lightning and the storm's light.
    Bolt = 0xa9b8ff,
    Storm = 0x7f8ccf,
    Gold = 0xffe08a,
    // The effects in the sign: water and sky, glitter, horizons, charge.
    MoonGlow = 0xffe9c4,
    Water = 0x22305c,
    WaterTint = 0x5a6fd0,
    Dust = 0xd18bff,
    Glitter = 0xffe89a,
    DustIce = 0x7be0ff,
    DustRose = 0xffd0f0,
    Window = 0xffd36e,
    Dusk0 = 0xb04dff,
    Dusk1 = 0xff6f9f,
    Dusk2 = 0x2fb7d6,
    Charge0 = 0x8f7bff,
    Charge1 = 0x5fb4ff,
    Charge2 = 0xc07bff,
    // Alchemy: three shades per material.
    Gold0 = 0xffb84d,
    Gold1 = 0xff8c42,
    Gold2 = 0xffe08a,
    Goo0 = 0x6fdc3c,
    Goo1 = 0x3fa82a,
    Goo2 = 0xb6ff5c,
    Oil0 = 0x7a4a22,
    Oil1 = 0x5b3517,
    Oil2 = 0x8f5c2e,
    Brew0 = 0xa35bff,
    Brew1 = 0x7b3ff2,
    Brew2 = 0xd18bff,
    Fire0 = 0x8a2a10,
    Fire1 = 0xff5a1f,
    Fire2 = 0xffb040,
    Fire3 = 0xfff0b0,
    Gas0 = 0x6d7280,
    GooGas = 0xc8ff7a,
    Ember = 0xff7a2a,
    // The black hole.
    Star = 0xcdd6ff,
    Disc0 = 0xfff6dd,
    Disc3 = 0x8f2f5f,
    Void = 0x040407,
    // Bats.
    Moon = 0xf6edcf,
    MoonSpot = 0xd9cfae,
    Bat = 0x8d6be0,
    BatDark = 0x241a3d,
    // Life.
    Ghost = 0x7b3ff2,
    Life2 = 0xff4f8b,
    // The broom.
    Hat = 0x6a42b8,
    Skin = 0x8fd46a,
    Robe = 0x4c2f86,
    Straw = 0xe8b339,
    Wood = 0x9a6536,
    Conjure = 0xfff3c4,
    Shine = 0xffd76a,
    Trail = 0xc79bff,
    Muted = 0x8f96a3,
}

/// The two suns of the Horizon effect, top to bottom.
const SUN_PINK: [u32; 3] = [0xff7fc4, 0xe0409a, 0x8f2b8f];
const SUN_ICE: [u32; 3] = [0x8fe6ff, 0x3fa0e8, 0x2b56b8];
/// An accent within this many degrees of hue of a sun is "the same
/// colour": the other sun is used.
const SUN_NEAR: f32 = 50.0;

/// The sign's colours for one theme.
#[derive(Debug, Clone, PartialEq)]
pub struct Kit {
    /// The theme's background.
    pub bg: C,
    /// The lightest ink against `bg`: white on a dark theme, black on a
    /// light one (lightning, sparks, white heat).
    pub peak: C,
    /// The depth the theme draws in.
    pub depth: Depth,
    inks: Vec<C>,
}

impl Kit {
    /// The kit for `theme`.
    pub fn new(theme: &Theme) -> Self {
        let bg = rgb_of(theme.bg).unwrap_or(C::from_bytes(0x16, 0x18, 0x1d));
        let reference = C::from_bytes(REF_ACCENT.0, REF_ACCENT.1, REF_ACCENT.2);
        let accent = rgb_of(theme.accent).unwrap_or(reference);
        let (ah, a_s, _) = accent.hsl();
        let (rh, rs, _) = reference.hsl();
        let same = accent.diff(reference) < 0.004;
        let inks = REFS
            .iter()
            .enumerate()
            .map(|(i, hex)| {
                let [_, r, g, b] = hex.to_be_bytes();
                let c = C::from_bytes(r, g, b);
                if i == 0 {
                    return accent;
                }
                let (h, s, l) = c.hsl();
                if same || s < 0.02 {
                    c
                } else {
                    C::from_hsl(h + ah - rh, (s * (a_s / rs).min(1.0)).min(1.0), l)
                }
            })
            .collect();
        let peak = if bg.light() > 0.5 { C::BLACK } else { C::WHITE };
        Self {
            bg,
            peak,
            depth: theme.depth(),
            inks,
        }
    }

    /// The colour of `ink`.
    pub fn c(&self, ink: Ink) -> C {
        self.inks.get(ink as usize).copied().unwrap_or(C::WHITE)
    }

    /// The Horizon effect's sun, top to bottom, and whether it is the
    /// pink one: ice blue for `ice`, else pink (F17). Never orange or
    /// yellow, which the letters are, and not turned with the accent
    /// like the inks. A theme whose accent is close to one of the two
    /// gets the other.
    pub fn sun(&self, ice: bool) -> ([C; 3], bool) {
        let stops = |hex: [u32; 3]| {
            hex.map(|h| {
                let [_, r, g, b] = h.to_be_bytes();
                C::from_bytes(r, g, b)
            })
        };
        let (pink, blue) = (stops(SUN_PINK), stops(SUN_ICE));
        let hue = self.c(Ink::Accent).hsl().0;
        // Degrees between two hues, the short way round.
        let apart = |c: C| {
            let d = (c.hsl().0 - hue).rem_euclid(360.0);
            d.min(360.0 - d)
        };
        let (dp, di) = (apart(pink[1]), apart(blue[1]));
        let ice = if dp.min(di) < SUN_NEAR { di > dp } else { ice };
        if ice {
            (blue, false)
        } else {
            (pink, true)
        }
    }

    /// `ink` over the background at strength `k`.
    pub fn on_bg(&self, ink: Ink, k: f32) -> C {
        self.bg.mix(self.c(ink), k)
    }

    /// `c` as a terminal colour at this depth; `None` in 16 colours and
    /// without colour when it is too close to the background to show.
    pub fn out(&self, c: C) -> Option<Color> {
        let (r, g, b) = c.bytes();
        match self.depth {
            Depth::TrueColor => Some(Color::Rgb(r, g, b)),
            Depth::C256 => Some(Color::Indexed(cube_256(r, g, b))),
            Depth::C16 => (c.diff(self.bg) > 0.22).then(|| ansi_16(r, g, b)),
            Depth::None => None,
        }
    }
}

/// The RGB value of a theme colour (an indexed or named colour by xterm's
/// defaults); `None` for the terminal's own default colour.
pub fn rgb_of(c: Color) -> Option<C> {
    let named = |i: u8| {
        let v = xterm_rgb(i);
        Some(C::from_bytes(v.0, v.1, v.2))
    };
    match c {
        Color::Rgb(r, g, b) => Some(C::from_bytes(r, g, b)),
        Color::Indexed(i) => named(i),
        Color::Black => named(0),
        Color::Red => named(1),
        Color::Green => named(2),
        Color::Yellow => named(3),
        Color::Blue => named(4),
        Color::Magenta => named(5),
        Color::Cyan => named(6),
        Color::Gray => named(7),
        Color::DarkGray => named(8),
        Color::LightRed => named(9),
        Color::LightGreen => named(10),
        Color::LightYellow => named(11),
        Color::LightBlue => named(12),
        Color::LightMagenta => named(13),
        Color::LightCyan => named(14),
        Color::White => named(15),
        Color::Reset => None,
    }
}

/// The nearest xterm-256 index (cube or grey ramp), in constant time: the
/// sign maps a few hundred colours per frame.
fn cube_256(r: u8, g: u8, b: u8) -> u8 {
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let near = |v: u8| -> u8 {
        let mut best = 0u8;
        for (i, l) in LEVELS.iter().enumerate() {
            if v.abs_diff(*l) < v.abs_diff(LEVELS[usize::from(best)]) {
                // Six levels: the index fits.
                best = i as u8;
            }
        }
        best
    };
    let (ri, gi, bi) = (near(r), near(g), near(b));
    let d = |a: u8, b: u8| u32::from(a.abs_diff(b)).pow(2);
    let cube = d(r, LEVELS[usize::from(ri)])
        + d(g, LEVELS[usize::from(gi)])
        + d(b, LEVELS[usize::from(bi)]);
    let avg = (u16::from(r) + u16::from(g) + u16::from(b)) / 3;
    // Grey ramp: 8, 18, … 238.
    let gi2 = (avg.saturating_sub(3) / 10).min(23);
    let gv = 8 + 10 * gi2;
    // At most 238.
    let gv8 = gv as u8;
    let grey = d(r, gv8) + d(g, gv8) + d(b, gv8);
    if grey < cube {
        // 232..=255.
        232 + gi2 as u8
    } else {
        16 + 36 * ri + 6 * gi + bi
    }
}

/// The nearest of the 16 named colours (by xterm's defaults), never black.
fn ansi_16(r: u8, g: u8, b: u8) -> Color {
    const NAMES: [Color; 15] = [
        Color::Red,
        Color::Green,
        Color::Yellow,
        Color::Blue,
        Color::Magenta,
        Color::Cyan,
        Color::Gray,
        Color::DarkGray,
        Color::LightRed,
        Color::LightGreen,
        Color::LightYellow,
        Color::LightBlue,
        Color::LightMagenta,
        Color::LightCyan,
        Color::White,
    ];
    let d = |a: u8, b: u8| u32::from(a.abs_diff(b)).pow(2);
    (1..=15u8)
        .min_by_key(|i| {
            let v = xterm_rgb(*i);
            2 * d(r, v.0) + 4 * d(g, v.1) + 3 * d(b, v.2)
        })
        .and_then(|i| NAMES.get(usize::from(i - 1)).copied())
        .unwrap_or(Color::White)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_theme_gets_the_reference_colours() {
        let kit = Kit::new(&Theme::dark());
        assert_eq!(kit.c(Ink::Accent).bytes(), REF_ACCENT);
        assert_eq!(kit.c(Ink::Vio).bytes(), (0xa3, 0x5b, 0xff));
    }

    /// F17: the sun is ice blue or pink, never the letters' orange, and
    /// away from an accent that is close to one of the two.
    #[test]
    fn the_sun_is_ice_or_pink_and_keeps_away_from_the_accent() {
        let kit = Kit::new(&Theme::dark());
        assert_eq!(kit.sun(false).0[0].bytes(), (0xff, 0x7f, 0xc4));
        assert!(kit.sun(false).1);
        assert_eq!(kit.sun(true).0[0].bytes(), (0x8f, 0xe6, 0xff));
        assert!(!kit.sun(true).1);
        let mut theme = Theme::dark();
        theme.accent = Color::Rgb(0xe0, 0x40, 0x9a);
        let pink = Kit::new(&theme);
        assert_eq!(pink.sun(false), pink.sun(true));
        assert_eq!(pink.sun(false).0[0].bytes(), (0x8f, 0xe6, 0xff), "ice");
        theme.accent = Color::Rgb(0x3f, 0xa0, 0xe8);
        let blue = Kit::new(&theme);
        assert_eq!(blue.sun(true).0[0].bytes(), (0xff, 0x7f, 0xc4), "pink");
    }

    #[test]
    fn another_accent_turns_every_hue_and_keeps_greys() {
        let mut theme = Theme::dark();
        theme.accent = Color::Rgb(0x3d, 0xd6, 0x8c);
        let kit = Kit::new(&theme);
        assert_eq!(kit.c(Ink::Accent).bytes(), (0x3d, 0xd6, 0x8c));
        let reference = Kit::new(&Theme::dark());
        assert!(kit.c(Ink::Vio).diff(reference.c(Ink::Vio)) > 0.2);
        assert!(kit.c(Ink::Muted).diff(reference.c(Ink::Muted)) < 0.2);
    }

    #[test]
    fn hsl_round_trips() {
        for hex in REFS {
            let [_, r, g, b] = hex.to_be_bytes();
            let c = C::from_bytes(r, g, b);
            let (h, s, l) = c.hsl();
            assert!(C::from_hsl(h, s, l).diff(c) < 0.01, "{hex:06x}");
        }
    }

    #[test]
    fn depths_map_colours() {
        let c = C::from_bytes(0xff, 0x8c, 0x42);
        let at = |d| Kit::new(&Theme::builtin(super::super::Variant::Dark, d)).out(c);
        assert_eq!(at(Depth::TrueColor), Some(Color::Rgb(0xff, 0x8c, 0x42)));
        assert!(matches!(at(Depth::C256), Some(Color::Indexed(16..))));
        assert!(at(Depth::C16).is_some());
        assert_eq!(at(Depth::None), None);
        assert_eq!(cube_256(255, 255, 255), 231);
        assert_eq!(cube_256(128, 128, 128), 244);
    }
}
