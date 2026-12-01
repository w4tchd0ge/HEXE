//! Choosing the theme variant and the colour depth (`docs/ux/theme.md` §2):
//! the `[ui] theme` / `[ui] color` settings, the environment (`NO_COLOR`,
//! `COLORTERM`, `TERM`, `COLORFGBG`) and the terminal's answer to the OSC 11
//! background query. Pure functions over explicit inputs, so every rule is
//! testable without touching the process environment.

use std::fmt;

use serde::de::{self, Deserializer, Visitor};
use serde::Deserialize;

use super::color::Rgb;
use super::palette::{PaletteId, Variant};

/// How many colours the terminal gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Depth {
    /// 24-bit colour.
    TrueColor,
    /// xterm 256 colours.
    C256,
    /// The terminal's 16 named colours.
    C16,
    /// No colour at all, only bold, underline and reverse (§5).
    None,
}

/// `[ui] color`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorSetting {
    /// Detect from the environment.
    #[default]
    Auto,
    /// Force a depth.
    Fixed(Depth),
}

impl ColorSetting {
    /// The `config.toml` spelling.
    #[allow(dead_code)] // tests and the Settings tool (J2)
    pub fn as_str(self) -> &'static str {
        match self {
            ColorSetting::Auto => "auto",
            ColorSetting::Fixed(Depth::TrueColor) => "truecolor",
            ColorSetting::Fixed(Depth::C256) => "256",
            ColorSetting::Fixed(Depth::C16) => "16",
            ColorSetting::Fixed(Depth::None) => "none",
        }
    }

    /// Parses a `[ui] color` value (`256` and `16` as written or quoted).
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "auto" => ColorSetting::Auto,
            "truecolor" | "24bit" => ColorSetting::Fixed(Depth::TrueColor),
            "256" => ColorSetting::Fixed(Depth::C256),
            "16" => ColorSetting::Fixed(Depth::C16),
            "none" => ColorSetting::Fixed(Depth::None),
            _ => return None,
        })
    }
}

/// The `[ui] color` values, as a warning lists them.
pub const COLOR_VALUES: &str = r#""auto", "truecolor", "256", "16" or "none""#;

impl<'de> Deserialize<'de> for ColorSetting {
    /// A string, or the integers 256 and 16.
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl Visitor<'_> for V {
            type Value = ColorSetting;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(COLOR_VALUES)
            }

            fn visit_str<E: de::Error>(self, s: &str) -> Result<ColorSetting, E> {
                ColorSetting::parse(s).ok_or_else(|| {
                    E::custom(format!("unknown color `{s}`, expected {COLOR_VALUES}"))
                })
            }

            fn visit_i64<E: de::Error>(self, n: i64) -> Result<ColorSetting, E> {
                self.visit_str(&n.to_string())
            }
        }
        d.deserialize_any(V)
    }
}

/// `[ui] theme` (or `inherits` in `theme.toml`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeChoice {
    /// `graphite` or `graphite-light` from the terminal background.
    #[default]
    Auto,
    /// A built-in palette (`dark` / `light` are aliases of `graphite` /
    /// `graphite-light`).
    Palette(PaletteId),
    /// The terminal's own 16 colours (dark or light column by background).
    Ansi,
}

/// The accepted `[ui] theme` / `inherits` spellings, for messages.
pub const THEME_VALUES: &str = "\"auto\", \"graphite\", \"graphite-light\", \"nightshade\", \
     \"high-contrast\", \"high-contrast-light\" or \"ansi\" (\"dark\" and \"light\" are aliases)";

/// [`THEME_VALUES`] short enough for a two-line warning (the Settings
/// problems footer): `(-light)` stands for the light twin.
pub const THEME_NAMES: &str = "auto, graphite(-light), nightshade, high-contrast(-light) or ansi";

impl ThemeChoice {
    /// Parses `auto`, `ansi` or a palette name ([`PaletteId::parse`],
    /// with the `dark` / `light` aliases).
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "auto" => Some(ThemeChoice::Auto),
            "ansi" => Some(ThemeChoice::Ansi),
            _ => PaletteId::parse(s).map(ThemeChoice::Palette),
        }
    }

    /// The canonical spelling (an alias comes back as its palette name).
    #[allow(dead_code)] // tests
    pub fn as_str(self) -> &'static str {
        match self {
            ThemeChoice::Auto => "auto",
            ThemeChoice::Ansi => "ansi",
            ThemeChoice::Palette(p) => p.name(),
        }
    }

    /// Whether the terminal background decides the variant.
    pub fn needs_background(self) -> bool {
        matches!(self, ThemeChoice::Auto | ThemeChoice::Ansi)
    }
}

/// The environment variables the theme looks at, read once at startup.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TermEnv {
    /// `NO_COLOR` is set and non-empty (no-color.org; `NO_COLOR=` is off).
    pub no_color: bool,
    /// `COLORTERM`.
    pub colorterm: Option<String>,
    /// `TERM`.
    pub term: Option<String>,
    /// `COLORFGBG` (`fg;bg`, set by rxvt, Konsole and others).
    pub colorfgbg: Option<String>,
    /// The character locale: the first non-empty of `LC_ALL`, `LC_CTYPE`
    /// and `LANG` (U3: `[ui] glyphs = "auto"` draws plain glyphs when it
    /// is not UTF-8).
    pub locale: Option<String>,
}

impl TermEnv {
    /// Reads the process environment.
    pub fn from_env() -> Self {
        let var = |n: &str| std::env::var(n).ok();
        Self {
            no_color: no_color_on(std::env::var_os("NO_COLOR").as_deref()),
            colorterm: var("COLORTERM"),
            term: var("TERM"),
            colorfgbg: var("COLORFGBG"),
            locale: ["LC_ALL", "LC_CTYPE", "LANG"]
                .into_iter()
                .filter_map(var)
                .find(|v| !v.is_empty()),
        }
    }
}

/// Whether a `NO_COLOR` value turns colour off: set and not empty.
fn no_color_on(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|v| !v.is_empty())
}

/// The depth for `setting` in `env` (§2): `NO_COLOR` → none,
/// `COLORTERM=truecolor|24bit` → truecolor, `TERM` with `256color` → 256,
/// anything else → 16. An explicit setting wins over all of them.
pub fn depth(setting: ColorSetting, env: &TermEnv) -> Depth {
    if let ColorSetting::Fixed(d) = setting {
        return d;
    }
    if env.no_color {
        return Depth::None;
    }
    let colorterm = env.colorterm.as_deref().unwrap_or("").to_ascii_lowercase();
    if colorterm == "truecolor" || colorterm == "24bit" {
        return Depth::TrueColor;
    }
    if env.term.as_deref().is_some_and(|t| t.contains("256color")) {
        return Depth::C256;
    }
    Depth::C16
}

/// [`depth`] with the terminal profile's hints (Q9, `onboarding.md` §6.2):
/// an explicit `[ui] color` wins, then `NO_COLOR`, then a terminal the user
/// chose, then the environment; a detected terminal's depth only fills in
/// where the environment says nothing (no `COLORTERM`, no `256color`).
pub fn depth_hinted(
    setting: ColorSetting,
    env: &TermEnv,
    hints: &crate::terminal::profile::ThemeHints,
) -> Depth {
    if let ColorSetting::Fixed(d) = setting {
        return d;
    }
    if env.no_color {
        return Depth::None;
    }
    if let Some(d) = hints.depth {
        return d;
    }
    let colorterm = env.colorterm.as_deref().unwrap_or("").to_ascii_lowercase();
    let said = colorterm == "truecolor"
        || colorterm == "24bit"
        || env.term.as_deref().is_some_and(|t| t.contains("256color"));
    match hints.depth_if_unknown {
        Some(d) if !said => d,
        _ => depth(setting, env),
    }
}

/// The variant `COLORFGBG` implies: its last field is the background's
/// ANSI index; 0–6 and 8 are dark, 7 and 9–15 light. `None` when unset or
/// unparsable (e.g. `default`).
pub fn colorfgbg_variant(value: &str) -> Option<Variant> {
    let bg: u8 = value.rsplit(';').next()?.trim().parse().ok()?;
    match bg {
        0..=6 | 8 => Some(Variant::Dark),
        7 | 9..=15 => Some(Variant::Light),
        _ => None,
    }
}

/// The palette: a fixed choice as named; for `auto` and `ansi` the
/// graphite palette of the background variant (the OSC 11 answer if there
/// is one, else `COLORFGBG`, else dark; §2).
pub fn palette(choice: ThemeChoice, background: Option<Rgb>, env: &TermEnv) -> PaletteId {
    match choice {
        ThemeChoice::Palette(p) => p,
        ThemeChoice::Auto | ThemeChoice::Ansi => background
            .map(Variant::for_background)
            .or_else(|| env.colorfgbg.as_deref().and_then(colorfgbg_variant))
            .unwrap_or(Variant::Dark)
            .into(),
    }
}

/// The background variant of [`palette`].
#[allow(dead_code)] // tests
pub fn variant(choice: ThemeChoice, background: Option<Rgb>, env: &TermEnv) -> Variant {
    palette(choice, background, env).variant()
}

/// Parses an X11 colour spec as terminals answer OSC 11 with:
/// `rgb:R/G/B` with 1–4 hex digits per channel (scaled to 8 bits), also
/// `rgba:R/G/B/A` (alpha ignored) and `#rrggbb`.
pub fn parse_x11_color(spec: &[u8]) -> Option<Rgb> {
    let s = std::str::from_utf8(spec).ok()?.trim();
    if let Some(rgb) = Rgb::parse_hex(s) {
        return Some(rgb);
    }
    let rest = s.strip_prefix("rgb:").or_else(|| s.strip_prefix("rgba:"))?;
    let mut parts = rest.split('/');
    let mut channel = || -> Option<u8> {
        let p = parts.next()?;
        if p.is_empty() || p.len() > 4 || !p.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let v = u32::from_str_radix(p, 16).ok()?;
        let bits = 4 * u32::try_from(p.len()).ok()?;
        let max = (1u32 << bits) - 1;
        u8::try_from((v * 255 + max / 2) / max).ok()
    };
    Some(Rgb(channel()?, channel()?, channel()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(no_color: bool, colorterm: Option<&str>, term: Option<&str>) -> TermEnv {
        TermEnv {
            no_color,
            colorterm: colorterm.map(str::to_owned),
            term: term.map(str::to_owned),
            colorfgbg: None,
            locale: None,
        }
    }

    #[test]
    fn depth_detection_follows_section_2() {
        let auto = ColorSetting::Auto;
        assert_eq!(
            depth(auto, &env(true, Some("truecolor"), None)),
            Depth::None
        );
        assert_eq!(
            depth(auto, &env(false, Some("truecolor"), None)),
            Depth::TrueColor
        );
        assert_eq!(
            depth(auto, &env(false, Some("24bit"), Some("xterm"))),
            Depth::TrueColor
        );
        assert_eq!(
            depth(auto, &env(false, None, Some("xterm-256color"))),
            Depth::C256
        );
        assert_eq!(depth(auto, &env(false, None, Some("linux"))), Depth::C16);
        assert_eq!(depth(auto, &env(false, None, None)), Depth::C16);
        // An explicit setting wins, even over NO_COLOR.
        let fixed = ColorSetting::Fixed(Depth::C256);
        assert_eq!(depth(fixed, &env(true, None, None)), Depth::C256);
    }

    #[test]
    fn no_color_counts_only_when_non_empty() {
        use std::ffi::OsStr;
        assert!(!no_color_on(None));
        assert!(!no_color_on(Some(OsStr::new(""))));
        assert!(no_color_on(Some(OsStr::new("1"))));
        assert!(no_color_on(Some(OsStr::new("0"))), "any value counts");
    }

    #[test]
    fn color_setting_parses_strings_and_numbers() {
        #[derive(Deserialize)]
        struct T {
            color: ColorSetting,
        }
        let p = |s: &str| toml::from_str::<T>(s).map(|t| t.color);
        assert_eq!(p("color = \"auto\"").ok(), Some(ColorSetting::Auto));
        assert_eq!(
            p("color = \"256\"").ok(),
            Some(ColorSetting::Fixed(Depth::C256))
        );
        assert_eq!(p("color = 16").ok(), Some(ColorSetting::Fixed(Depth::C16)));
        assert_eq!(
            p("color = \"none\"").ok(),
            Some(ColorSetting::Fixed(Depth::None))
        );
        assert!(p("color = \"vivid\"").is_err());
        assert!(p("color = 8").is_err());
        for s in ["auto", "truecolor", "256", "16", "none"] {
            assert_eq!(ColorSetting::parse(s).map(ColorSetting::as_str), Some(s));
        }
    }

    #[test]
    fn colorfgbg() {
        assert_eq!(colorfgbg_variant("15;0"), Some(Variant::Dark));
        assert_eq!(colorfgbg_variant("0;15"), Some(Variant::Light));
        assert_eq!(colorfgbg_variant("0;default;15"), Some(Variant::Light));
        assert_eq!(colorfgbg_variant("12;8"), Some(Variant::Dark));
        assert_eq!(colorfgbg_variant("default;default"), None);
        assert_eq!(colorfgbg_variant(""), None);
        assert_eq!(colorfgbg_variant("0;200"), None);
    }

    #[test]
    fn variant_prefers_the_probe_then_colorfgbg_then_dark() {
        let mut e = TermEnv::default();
        let white = Some(Rgb(255, 255, 255));
        assert_eq!(variant(ThemeChoice::Auto, None, &e), Variant::Dark);
        assert_eq!(variant(ThemeChoice::Auto, white, &e), Variant::Light);
        e.colorfgbg = Some("0;15".to_owned());
        assert_eq!(variant(ThemeChoice::Auto, None, &e), Variant::Light);
        assert_eq!(
            variant(ThemeChoice::Ansi, Some(Rgb(0, 0, 0)), &e),
            Variant::Dark
        );
        let dark = ThemeChoice::Palette(PaletteId::Graphite);
        let light = ThemeChoice::Palette(PaletteId::GraphiteLight);
        assert_eq!(variant(dark, white, &e), Variant::Dark);
        assert_eq!(variant(light, None, &e), Variant::Light);
        // A fixed palette ignores the background; auto picks graphite.
        let hc = ThemeChoice::Palette(PaletteId::HighContrastLight);
        assert_eq!(
            palette(hc, Some(Rgb(0, 0, 0)), &e),
            PaletteId::HighContrastLight
        );
        assert_eq!(
            palette(ThemeChoice::Auto, white, &e),
            PaletteId::GraphiteLight
        );
        assert_eq!(
            palette(ThemeChoice::Auto, Some(Rgb(0, 0, 0)), &e),
            PaletteId::Graphite
        );
    }

    #[test]
    fn theme_names_parse_with_dark_and_light_as_aliases() {
        let p = ThemeChoice::parse;
        assert_eq!(p("auto"), Some(ThemeChoice::Auto));
        assert_eq!(p("ansi"), Some(ThemeChoice::Ansi));
        assert_eq!(p("dark"), Some(ThemeChoice::Palette(PaletteId::Graphite)));
        assert_eq!(
            p("light"),
            Some(ThemeChoice::Palette(PaletteId::GraphiteLight))
        );
        for id in PaletteId::ALL {
            assert_eq!(p(id.name()), Some(ThemeChoice::Palette(id)));
            assert_eq!(ThemeChoice::Palette(id).as_str(), id.name());
        }
        assert_eq!(p("bogus"), None);
        assert_eq!(p("Graphite"), None, "names are lower case");
    }

    #[test]
    fn x11_colour_specs() {
        assert_eq!(
            parse_x11_color(b"rgb:1616/1818/1d1d"),
            Some(Rgb(0x16, 0x18, 0x1d))
        );
        assert_eq!(parse_x11_color(b"rgb:ff/ff/ff"), Some(Rgb(255, 255, 255)));
        assert_eq!(parse_x11_color(b"rgb:f/0/8"), Some(Rgb(255, 0, 0x88)));
        assert_eq!(parse_x11_color(b"rgb:fff/000/800"), Some(Rgb(255, 0, 0x80)));
        assert_eq!(
            parse_x11_color(b"rgba:ffff/ffff/ffff/ffff"),
            Some(Rgb(255, 255, 255))
        );
        assert_eq!(parse_x11_color(b"#fbfbfc"), Some(Rgb(0xfb, 0xfb, 0xfc)));
        for bad in [
            &b"rgb:ffff/ffff"[..],
            b"rgb:fffff/0/0",
            b"rgb:/0/0",
            b"rgb:gg/0/0",
            b"cmyk:0/0/0/0",
            b"\xff\xfe",
            b"",
        ] {
            assert_eq!(parse_x11_color(bad), None, "{bad:?}");
        }
    }
}
