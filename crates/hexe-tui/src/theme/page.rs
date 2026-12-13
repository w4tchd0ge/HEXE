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
}
