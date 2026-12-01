//! Colour primitives: 24-bit RGB, the xterm 256-colour table, the 16 named
//! ANSI colours, and the WCAG 2.x contrast ratio (`docs/ux/theme.md` §2, §4).

use std::fmt;
use std::str::FromStr;

use ratatui::style::Color;

/// A 24-bit colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    /// Parses `#rrggbb` (or `#rgb`), case-insensitive.
    pub fn parse_hex(s: &str) -> Option<Self> {
        let hex = s.strip_prefix('#')?;
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
        let nibble = |i: usize| {
            let v = u8::from_str_radix(hex.get(i..=i)?, 16).ok()?;
            Some(v * 17)
        };
        match hex.len() {
            6 => Some(Self(byte(0)?, byte(2)?, byte(4)?)),
            3 => Some(Self(nibble(0)?, nibble(1)?, nibble(2)?)),
            _ => None,
        }
    }

    /// WCAG 2.x relative luminance, 0.0 (black) to 1.0 (white).
    pub fn luminance(self) -> f64 {
        fn channel(c: u8) -> f64 {
            let c = f64::from(c) / 255.0;
            if c <= 0.039_28 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * channel(self.0) + 0.7152 * channel(self.1) + 0.0722 * channel(self.2)
    }

    /// The truecolor terminal colour.
    pub fn color(self) -> Color {
        Color::Rgb(self.0, self.1, self.2)
    }
}

impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
}

/// A colour in OKLab (Björn Ottosson's perceptual space): lightness `l`
/// 0..1, and the two opponent axes `a` (green–red) and `b` (blue–yellow).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Oklab {
    /// Perceived lightness, 0.0 (black) to 1.0 (white).
    pub l: f64,
    /// Green (negative) to red (positive).
    pub a: f64,
    /// Blue (negative) to yellow (positive).
    pub b: f64,
}

impl Oklab {
    /// Euclidean distance (ΔE in OKLab; about 0.02 is a just-noticeable
    /// difference).
    pub fn distance(self, o: Oklab) -> f64 {
        ((self.l - o.l).powi(2) + (self.a - o.a).powi(2) + (self.b - o.b).powi(2)).sqrt()
    }

    /// The same hue and chroma at lightness `l`.
    pub fn with_lightness(self, l: f64) -> Self {
        Self { l, ..self }
    }

    /// The nearest sRGB colour: the chroma is reduced (hue and lightness
    /// kept) until the colour is inside the gamut, then rounded.
    pub fn to_rgb(self) -> Rgb {
        let mut c = self;
        for _ in 0..64 {
            let (r, g, b) = c.linear();
            let inside = [r, g, b].iter().all(|v| (-1e-6..=1.0 + 1e-6).contains(v));
            if inside {
                break;
            }
            c.a *= 0.9;
            c.b *= 0.9;
        }
        let (r, g, b) = c.linear();
        Rgb(encode(r), encode(g), encode(b))
    }

    /// Linear-light sRGB channels (may be outside 0..1).
    fn linear(self) -> (f64, f64, f64) {
        let l_ = self.l + 0.396_337_777_4 * self.a + 0.215_803_757_3 * self.b;
        let m_ = self.l - 0.105_561_345_8 * self.a - 0.063_854_172_8 * self.b;
        let s_ = self.l - 0.089_484_177_5 * self.a - 1.291_485_548 * self.b;
        let (l, m, s) = (l_.powi(3), m_.powi(3), s_.powi(3));
        (
            4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s,
            -1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s,
            -0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701 * s,
        )
    }
}

/// A linear-light channel to an sRGB byte, clamped.
fn encode(v: f64) -> u8 {
    let v = if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let s = if v <= 0.003_130_8 {
        12.92 * v
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    // In 0..=255 after the clamp; the cast cannot truncate meaningfully.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let byte = (s * 255.0).round().clamp(0.0, 255.0) as u8;
    byte
}

impl Rgb {
    /// This colour in OKLab.
    pub fn oklab(self) -> Oklab {
        fn lin(c: u8) -> f64 {
            let c = f64::from(c) / 255.0;
            if c <= 0.040_45 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        let (r, g, b) = (lin(self.0), lin(self.1), lin(self.2));
        let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
        let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
        let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
        Oklab {
            l: 0.210_454_255_3 * l + 0.793_617_785 * m - 0.004_072_046_8 * s,
            a: 1.977_998_495_1 * l - 2.428_592_205 * m + 0.450_593_709_9 * s,
            b: 0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766 * s,
        }
    }
}

/// Perceptual distance between two colours (ΔE in OKLab).
pub fn delta_e(a: Rgb, b: Rgb) -> f64 {
    a.oklab().distance(b.oklab())
}

/// WCAG 2.x contrast ratio between two colours, 1.0 to 21.0.
pub fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (la, lb) = (a.luminance(), b.luminance());
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// The six levels of the xterm 6×6×6 colour cube.
const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];

/// The xterm default value of 256-colour index `i`. Indices 0–15 are the
/// terminal's own palette; xterm's defaults are used for them.
pub fn xterm_rgb(i: u8) -> Rgb {
    const BASE: [Rgb; 16] = [
        Rgb(0x00, 0x00, 0x00),
        Rgb(0xcd, 0x00, 0x00),
        Rgb(0x00, 0xcd, 0x00),
        Rgb(0xcd, 0xcd, 0x00),
        Rgb(0x00, 0x00, 0xee),
        Rgb(0xcd, 0x00, 0xcd),
        Rgb(0x00, 0xcd, 0xcd),
        Rgb(0xe5, 0xe5, 0xe5),
        Rgb(0x7f, 0x7f, 0x7f),
        Rgb(0xff, 0x00, 0x00),
        Rgb(0x00, 0xff, 0x00),
        Rgb(0xff, 0xff, 0x00),
        Rgb(0x5c, 0x5c, 0xff),
        Rgb(0xff, 0x00, 0xff),
        Rgb(0x00, 0xff, 0xff),
        Rgb(0xff, 0xff, 0xff),
    ];
    match i {
        0..=15 => BASE[usize::from(i)],
        16..=231 => {
            let n = i - 16;
            let level = |v: u8| CUBE[usize::from(v % 6)];
            Rgb(level(n / 36), level(n / 6), level(n))
        }
        _ => {
            let v = 8 + 10 * (i - 232);
            Rgb(v, v, v)
        }
    }
}

/// The nearest xterm-256 index for `c`, searching the cube and the grey
/// ramp (16–255; 0–15 depend on the terminal), by weighted RGB distance.
pub fn nearest_256(c: Rgb) -> u8 {
    let dist = |o: Rgb| {
        let d = |a: u8, b: u8| {
            let v = i32::from(a) - i32::from(b);
            v * v
        };
        2 * d(c.0, o.0) + 4 * d(c.1, o.1) + 3 * d(c.2, o.2)
    };
    (16..=255u8)
        .min_by_key(|&i| dist(xterm_rgb(i)))
        .unwrap_or(16)
}

/// A colour in 16-colour mode: one of the terminal's named colours, the
/// terminal default, or "reverse video" for selection-like tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Ansi {
    /// The terminal's default foreground/background.
    Reset,
    /// Not a colour: the state is drawn in reverse video (§2).
    Reverse,
    /// ANSI 0.
    Black,
    /// ANSI 1.
    Red,
    /// ANSI 2.
    Green,
    /// ANSI 3.
    Yellow,
    /// ANSI 4.
    Blue,
    /// ANSI 5.
    Magenta,
    /// ANSI 6.
    Cyan,
    /// ANSI 7.
    White,
    /// ANSI 8.
    BrightBlack,
    /// ANSI 9.
    BrightRed,
    /// ANSI 10.
    BrightGreen,
    /// ANSI 11.
    BrightYellow,
    /// ANSI 12.
    BrightBlue,
    /// ANSI 13.
    BrightMagenta,
    /// ANSI 14.
    BrightCyan,
    /// ANSI 15.
    BrightWhite,
}

impl Ansi {
    /// Every value, with its `theme.toml` name.
    pub const NAMES: [(Ansi, &'static str); 18] = [
        (Ansi::Reset, "reset"),
        (Ansi::Reverse, "reverse"),
        (Ansi::Black, "black"),
        (Ansi::Red, "red"),
        (Ansi::Green, "green"),
        (Ansi::Yellow, "yellow"),
        (Ansi::Blue, "blue"),
        (Ansi::Magenta, "magenta"),
        (Ansi::Cyan, "cyan"),
        (Ansi::White, "white"),
        (Ansi::BrightBlack, "bright black"),
        (Ansi::BrightRed, "bright red"),
        (Ansi::BrightGreen, "bright green"),
        (Ansi::BrightYellow, "bright yellow"),
        (Ansi::BrightBlue, "bright blue"),
        (Ansi::BrightMagenta, "bright magenta"),
        (Ansi::BrightCyan, "bright cyan"),
        (Ansi::BrightWhite, "bright white"),
    ];

    /// The terminal colour. [`Ansi::Reverse`] has none (the state style
    /// adds reverse video instead), so it is the default colour.
    pub fn color(self) -> Color {
        match self {
            Ansi::Reset | Ansi::Reverse => Color::Reset,
            Ansi::Black => Color::Black,
            Ansi::Red => Color::Red,
            Ansi::Green => Color::Green,
            Ansi::Yellow => Color::Yellow,
            Ansi::Blue => Color::Blue,
            Ansi::Magenta => Color::Magenta,
            Ansi::Cyan => Color::Cyan,
            Ansi::White => Color::Gray,
            Ansi::BrightBlack => Color::DarkGray,
            Ansi::BrightRed => Color::LightRed,
            Ansi::BrightGreen => Color::LightGreen,
            Ansi::BrightYellow => Color::LightYellow,
            Ansi::BrightBlue => Color::LightBlue,
            Ansi::BrightMagenta => Color::LightMagenta,
            Ansi::BrightCyan => Color::LightCyan,
            Ansi::BrightWhite => Color::White,
        }
    }
}

impl FromStr for Ansi {
    type Err = ();

    /// Accepts `bright black`, `bright-black`, `bright_black` and
    /// `brightblack`, case-insensitively.
    fn from_str(s: &str) -> Result<Self, ()> {
        let norm: String = s
            .chars()
            .filter(|c| !matches!(c, ' ' | '-' | '_'))
            .flat_map(char::to_lowercase)
            .collect();
        Self::NAMES
            .iter()
            .find(|(_, n)| n.replace(' ', "") == norm)
            .map(|(a, _)| *a)
            .ok_or(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_parsing() {
        assert_eq!(Rgb::parse_hex("#ff8c42"), Some(Rgb(0xff, 0x8c, 0x42)));
        assert_eq!(Rgb::parse_hex("#FF8C42"), Some(Rgb(0xff, 0x8c, 0x42)));
        assert_eq!(Rgb::parse_hex("#f80"), Some(Rgb(0xff, 0x88, 0x00)));
        for bad in ["ff8c42", "#ff8c4", "#ff8c4g", "#", "", "#ff8c42aa", "#é12"] {
            assert_eq!(Rgb::parse_hex(bad), None, "{bad}");
        }
        assert_eq!(Rgb(0x16, 0x18, 0x1d).to_string(), "#16181d");
    }

    #[test]
    fn contrast_matches_wcag_reference_values() {
        let black = Rgb(0, 0, 0);
        let white = Rgb(255, 255, 255);
        assert!((contrast(black, white) - 21.0).abs() < 1e-9);
        assert!((contrast(white, white) - 1.0).abs() < 1e-9);
        // theme.md §4: dark text on bg is 12.9.
        let r = contrast(Rgb(0xd8, 0xdc, 0xe3), Rgb(0x16, 0x18, 0x1d));
        assert!((r - 12.9).abs() < 0.1, "{r}");
    }

    #[test]
    fn xterm_table_and_nearest() {
        assert_eq!(xterm_rgb(16), Rgb(0, 0, 0));
        assert_eq!(xterm_rgb(231), Rgb(255, 255, 255));
        assert_eq!(xterm_rgb(209), Rgb(255, 135, 95));
        assert_eq!(xterm_rgb(232), Rgb(8, 8, 8));
        assert_eq!(xterm_rgb(255), Rgb(238, 238, 238));
        for i in 16..=255u8 {
            assert_eq!(xterm_rgb(nearest_256(xterm_rgb(i))), xterm_rgb(i), "{i}");
        }
        assert_eq!(nearest_256(Rgb(0xff, 0x8c, 0x42)), 209);
    }

    #[test]
    fn ansi_names_round_trip() {
        for (a, n) in Ansi::NAMES {
            assert_eq!(n.parse::<Ansi>(), Ok(a));
        }
        assert_eq!("Bright-Yellow".parse::<Ansi>(), Ok(Ansi::BrightYellow));
        assert_eq!("bright_black".parse::<Ansi>(), Ok(Ansi::BrightBlack));
        assert!("orange".parse::<Ansi>().is_err());
    }
}
