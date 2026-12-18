//! The theme as plain RGB for the pages HEXE serves to a browser
//! (`hexe_core::page`, playtest D1/D2): the proxy's error pages and the
//! managed browser's pages are drawn in the colours of the active theme.
//!
//! - **Truecolor and 256 colours:** each token's own colour (an indexed
//!   colour by xterm's table).
//! - **16 colours and `none`:** the theme names the terminal's own palette
//!   (or nothing at all), whose real colours HEXE cannot know, so the page
//!   takes core's built-in look for the theme's variant (light or dark).
//!   The same holds for any single token that resolves to the terminal's
//!   default or a named colour in a deeper theme.

use hexe_core::page::{PageStyle, Rgb};
use ratatui::style::Color;

use super::color::xterm_rgb;
use super::{Depth, Theme, Variant};

/// The page colours for `theme`.
pub fn page_style(theme: &Theme) -> PageStyle {
    let base = PageStyle::fallback(theme.variant() == Variant::Light);
    if matches!(theme.depth(), Depth::C16 | Depth::None) {
        return base;
    }
    let rgb = |c: Color, fallback: Rgb| match c {
        Color::Rgb(r, g, b) => Rgb(r, g, b),
        Color::Indexed(i) => {
            let v = xterm_rgb(i);
            Rgb(v.0, v.1, v.2)
        }
        _ => fallback,
    };
    PageStyle {
        background: rgb(theme.bg, base.background),
        surface: rgb(theme.surface, base.surface),
        text: rgb(theme.text, base.text),
        muted: rgb(theme.text_muted, base.muted),
        accent: rgb(theme.accent, base.accent),
        warn: rgb(theme.warn, base.warn),
        danger: rgb(theme.danger, base.danger),
        border: rgb(theme.border, base.border),
    }
}

/// The built-in sets of the HEXE menu's ten tokens (`docs/ux/hexglass.md`
/// §1.6), dark and light: core's page look plus `ok`, `selection` and
/// `text_disabled`, which the pages do not use.
const MENU_DARK: [(&str, Rgb); 3] = [
    ("ok", Rgb(0x7b, 0xd8, 0x8f)),
    ("selection", Rgb(0x2c, 0x33, 0x40)),
    ("text_disabled", Rgb(0x80, 0x86, 0x91)),
];
const MENU_LIGHT: [(&str, Rgb); 3] = [
    ("ok", Rgb(0x1a, 0x7f, 0x37)),
    ("selection", Rgb(0xdd, 0xe3, 0xec)),
    ("text_disabled", Rgb(0x83, 0x8a, 0x96)),
];

/// WCAG relative luminance of `c`.
fn luminance(c: Rgb) -> f64 {
    let ch = |v: u8| {
        let v = f64::from(v) / 255.0;
        if v <= 0.039_28 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * ch(c.0) + 0.7152 * ch(c.1) + 0.0722 * ch(c.2)
}

/// WCAG contrast ratio of `a` on `b` (1 to 21).
pub fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    let (hi, lo) = if x > y { (x, y) } else { (y, x) };
    (hi + 0.05) / (lo + 0.05)
}

/// The built-in menu set for a light or dark theme, in token order.
fn menu_builtin(light: bool) -> [(&'static str, Rgb); 10] {
    let p = PageStyle::fallback(light);
    let extra = if light { MENU_LIGHT } else { MENU_DARK };
    [
        ("bg", p.background),
        ("surface", p.surface),
        ("text", p.text),
        ("text_muted", p.muted),
        ("text_disabled", extra[2].1),
        ("accent", p.accent),
        ("border", p.border),
        ("ok", extra[0].1),
        ("warn", p.warn),
        ("selection", extra[1].1),
    ]
}

/// The HEXE menu's ten colour tokens for `theme` (`status.menu.theme`,
/// §1.6) as `#rrggbb`: the theme's own when every token resolves to a
/// colour and the text reads on the surface (text and muted text at least
/// 4.5:1, disabled text 3:1), else the built-in set of its variant (16
/// colours and `none` always take it).
pub fn menu_tokens(theme: &Theme) -> Vec<(&'static str, String)> {
    let light = theme.variant() == Variant::Light;
    let builtin = menu_builtin(light);
    let own = || -> Option<[(&'static str, Rgb); 10]> {
        if matches!(theme.depth(), Depth::C16 | Depth::None) {
            return None;
        }
        let rgb = |c: Color| match c {
            Color::Rgb(r, g, b) => Some(Rgb(r, g, b)),
            Color::Indexed(i) => {
                let v = xterm_rgb(i);
                Some(Rgb(v.0, v.1, v.2))
            }
            _ => None,
        };
        let t = [
            ("bg", rgb(theme.bg)?),
            ("surface", rgb(theme.surface)?),
            ("text", rgb(theme.text)?),
            ("text_muted", rgb(theme.text_muted)?),
            ("text_disabled", rgb(theme.text_disabled)?),
            ("accent", rgb(theme.accent)?),
            ("border", rgb(theme.border)?),
            ("ok", rgb(theme.ok)?),
            ("warn", rgb(theme.warn)?),
            ("selection", rgb(theme.selection)?),
        ];
        let (surface, text, muted, disabled) = (t[1].1, t[2].1, t[3].1, t[4].1);
        let reads = contrast(text, surface) >= 4.5
            && contrast(muted, surface) >= 4.5
            && contrast(disabled, surface) >= 3.0;
        reads.then_some(t)
    };
    own()
        .unwrap_or(builtin)
        .iter()
        .map(|(k, c)| (*k, c.to_string()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{ColorSetting, ThemeChoice, ThemeInputs};

    fn built(choice: &str, depth: Depth) -> Theme {
        let inputs = ThemeInputs {
            choice: ThemeChoice::parse(choice).unwrap_or_default(),
            color: ColorSetting::Fixed(depth),
            ..ThemeInputs::default()
        };
        inputs.build().0
    }

    #[test]
    fn a_truecolor_theme_gives_its_own_colours() {
        let theme = built("graphite", Depth::TrueColor);
        let style = page_style(&theme);
        let Color::Rgb(r, g, b) = theme.bg else {
            panic!("truecolor background: {:?}", theme.bg);
        };
        assert_eq!(style.background, Rgb(r, g, b));
        let Color::Rgb(r, g, b) = theme.accent else {
            panic!("truecolor accent: {:?}", theme.accent);
        };
        assert_eq!(style.accent, Rgb(r, g, b));
        // Another palette, other colours.
        let light = page_style(&built("graphite-light", Depth::TrueColor));
        assert_ne!(light.background, style.background);
        assert_ne!(light.text, style.text);
    }

    #[test]
    fn a_256_colour_theme_is_read_through_the_xterm_table() {
        let theme = built("graphite", Depth::C256);
        let Color::Indexed(i) = theme.text else {
            panic!("indexed text: {:?}", theme.text);
        };
        let v = xterm_rgb(i);
        assert_eq!(page_style(&theme).text, Rgb(v.0, v.1, v.2));
    }

    #[test]
    fn sixteen_colours_and_none_take_the_built_in_look_of_their_variant() {
        for color in [Depth::C16, Depth::None] {
            assert_eq!(page_style(&built("graphite", color)), PageStyle::DARK);
            assert_eq!(
                page_style(&built("graphite-light", color)),
                PageStyle::LIGHT
            );
        }
    }

    /// §1.6: the built-in sets read, a 16-colour theme sends one, and every
    /// token is `#rrggbb`.
    #[test]
    fn menu_tokens_read_and_fall_back() {
        for light in [false, true] {
            let b = menu_builtin(light);
            let get = |k: &str| b.iter().find(|(n, _)| *n == k).unwrap().1;
            assert!(contrast(get("text"), get("surface")) >= 4.5, "{light}");
            assert!(
                contrast(get("text_muted"), get("surface")) >= 4.5,
                "{light}"
            );
            assert!(
                contrast(get("text_disabled"), get("surface")) >= 3.0,
                "{light}"
            );
        }
        let hex = |v: &[(&str, String)]| {
            v.iter().all(|(_, c)| {
                c.len() == 7
                    && c.starts_with('#')
                    && c[1..]
                        .chars()
                        .all(|h| h.is_ascii_hexdigit() && !h.is_ascii_uppercase())
            })
        };
        let c16 = menu_tokens(&built("graphite", Depth::C16));
        assert_eq!(c16.len(), 10);
        assert!(hex(&c16));
        let dark: Vec<(&str, String)> = menu_builtin(false)
            .iter()
            .map(|(k, c)| (*k, c.to_string()))
            .collect();
        assert_eq!(c16, dark);
        let tc = menu_tokens(&built("graphite", Depth::TrueColor));
        assert!(hex(&tc));
        assert_eq!(tc.len(), 10);
    }
}
