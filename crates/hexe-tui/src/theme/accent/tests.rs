//! `[ui] accent` (theme.md §6.7): presets meet the targets in every
//! palette, a custom colour is adjusted deterministically and never panics,
//! `theme.toml` wins, and the light palettes' plum accent stands apart from
//! every status and role colour (user decision 2026-11-28).

use std::path::Path;

use proptest::prelude::*;

use super::*;
use crate::theme::color::{contrast, delta_e};
use crate::theme::file::{self, ThemeOverrides};
use crate::theme::{ColorSetting, Depth, ThemeChoice, ThemeInputs};

fn overrides(text: &str) -> ThemeOverrides {
    match file::parse(Path::new("theme.toml"), text) {
        Ok((o, _)) => o,
        Err(e) => panic!("{e}"),
    }
}

fn inputs(palette: PaletteId, accent: AccentChoice, theme: &str) -> ThemeInputs {
    ThemeInputs {
        choice: ThemeChoice::Palette(palette),
        color: ColorSetting::Fixed(Depth::TrueColor),
        overrides: overrides(theme),
        accent,
        ..ThemeInputs::default()
    }
}

fn swatch_of(palette: PaletteId, name: &str) -> Rgb {
    palette::builtin(palette, name).map_or(Rgb(0, 0, 0), |s| s.hex)
}

#[test]
fn every_preset_meets_the_targets_in_every_palette_as_it_is() {
    for p in PaletteId::ALL {
        for preset in Preset::ALL {
            let (hex, c256) = preset.value(p.variant());
            assert!(meets_targets(hex, p), "{} in {}", preset.name(), p.name());
            assert!(
                meets_targets_256(c256, p),
                "{} 256 in {}",
                preset.name(),
                p.name()
            );
            let note = resolve(AccentChoice::Preset(preset), p);
            assert_eq!(
                note.map(|n| (n.hex, n.c256, n.adjusted_from)),
                Some((hex, c256, None)),
                "{} in {}",
                preset.name(),
                p.name()
            );
        }
        // The palette's own accent meets them too.
        let own = swatch_of(p, "orange");
        assert!(meets_targets(own, p), "default in {}", p.name());
        assert_eq!(resolve(AccentChoice::Default, p), None);
        assert_eq!(swatch(AccentChoice::Default, p).0, own);
    }
}

#[test]
fn only_ember_on_light_sits_near_a_status_colour() {
    for p in PaletteId::ALL {
        for preset in Preset::ALL {
            let near = resolve(AccentChoice::Preset(preset), p).and_then(|n| n.near);
            let expected = match (preset, p) {
                // Ember on white is the reason the light default is plum.
                (Preset::Ember, PaletteId::GraphiteLight) => Some("danger"),
                _ => None,
            };
            assert_eq!(near, expected, "{} in {}", preset.name(), p.name());
        }
    }
    // A colour on top of `ok` warns (and is still used).
    let ok = swatch_of(PaletteId::Graphite, "green");
    let note = resolve(AccentChoice::Custom(ok), PaletteId::Graphite);
    assert_eq!(note.and_then(|n| n.near), Some("ok"));
    let (t, w) = inputs(PaletteId::Graphite, AccentChoice::Custom(ok), "").build();
    assert_eq!(t.accent, ok.color());
    assert!(
        w.iter().any(|m| m.contains("close to `ok`")),
        "the warning: {w:?}"
    );
}

/// Part A: the light palettes' default accent is told apart from danger,
/// warn, info, ok, the critical badge and the keyword role (ΔE in OKLab ≥
/// 0.10; 0.02 is about a just-noticeable difference).
#[test]
fn the_light_accent_is_distinct_from_status_and_role_colours() {
    const MIN: f64 = 0.10;
    for p in [PaletteId::GraphiteLight, PaletteId::HighContrastLight] {
        let accent = swatch_of(p, Tok::Accent.palette());
        for tok in [
            Tok::Danger,
            Tok::Warn,
            Tok::Info,
            Tok::Ok,
            Tok::Critical,
            Tok::RoleKeyword,
        ] {
            let other = swatch_of(p, tok.palette());
            let d = delta_e(accent, other);
            assert!(
                d >= MIN,
                "{} accent {accent} vs {} {other}: ΔE {d:.3}",
                p.name(),
                tok.name()
            );
        }
    }
    // The user's 2026-11-28 values.
    assert_eq!(
        palette::builtin(PaletteId::GraphiteLight, "orange").map(|s| (s.hex, s.c256)),
        Some((Rgb(0x7d, 0x2a, 0x9a), 90))
    );
    assert_eq!(
        palette::builtin(PaletteId::HighContrastLight, "orange").map(|s| (s.hex, s.c256)),
        Some((Rgb(0x5e, 0x1a, 0x78), 54))
    );
    assert_eq!(
        palette::builtin(PaletteId::GraphiteLight, "purple").map(|s| (s.hex, s.c256)),
        Some((Rgb(0xa3, 0x17, 0x5f), 125))
    );
    assert_eq!(
        palette::builtin(PaletteId::GraphiteLight, "crimson").map(|s| (s.hex, s.c256)),
        Some((Rgb(0x7a, 0x00, 0x19), 88))
    );
    assert_eq!(
        palette::builtin(PaletteId::HighContrastLight, "crimson").map(|s| (s.hex, s.c256)),
        Some((Rgb(0x6e, 0x00, 0x14), 52))
    );
    // The darker berry of high-contrast-light is ≥ 7:1 on white.
    let k = swatch_of(PaletteId::HighContrastLight, "purple");
    assert!(contrast(k, Rgb(0xff, 0xff, 0xff)) >= 7.0, "{k}");
    // The dark palettes keep ember.
    for p in [
        PaletteId::Graphite,
        PaletteId::Nightshade,
        PaletteId::HighContrast,
    ] {
        let a = swatch_of(p, "orange");
        assert!(delta_e(a, Rgb(0xff, 0x8c, 0x42)) < 0.05, "{} {a}", p.name());
    }
}

#[test]
fn a_custom_colour_keeps_its_hue_and_is_adjusted_per_palette() {
    // Already readable on dark: used as it is.
    let mint = Rgb(0x7c, 0xe0, 0xb0);
    let n = resolve(AccentChoice::Custom(mint), PaletteId::Graphite);
    assert_eq!(n.map(|n| (n.hex, n.adjusted_from)), Some((mint, None)));
    // The same colour on white is darkened until it reads, hue kept.
    let Some(n) = resolve(AccentChoice::Custom(mint), PaletteId::GraphiteLight) else {
        panic!("a custom accent resolves");
    };
    assert_eq!(n.adjusted_from, Some(mint));
    assert!(n.hex.oklab().l < mint.oklab().l);
    assert!(meets_targets(n.hex, PaletteId::GraphiteLight));
    let hue = |c: Rgb| {
        let o = c.oklab();
        o.b.atan2(o.a).to_degrees()
    };
    assert!((hue(n.hex) - hue(mint)).abs() < 12.0, "{} vs {mint}", n.hex);
    // A dark navy on a dark palette is lightened.
    let navy = Rgb(0x10, 0x20, 0x50);
    let Some(d) = resolve(AccentChoice::Custom(navy), PaletteId::Nightshade) else {
        panic!("resolves");
    };
    assert!(d.hex.oklab().l > navy.oklab().l);
    assert!(meets_targets(d.hex, PaletteId::Nightshade));
    // Deterministic.
    assert_eq!(
        resolve(AccentChoice::Custom(navy), PaletteId::Nightshade),
        Some(d)
    );
}

/// Every colour of a coarse sRGB grid, in every palette: adjusting ends on
/// a colour that meets the targets, its 256 index meets them within the
/// tolerance, and text on it reads.
#[test]
fn every_custom_colour_ends_readable_in_every_palette() {
    let steps = [0u8, 0x33, 0x66, 0x99, 0xcc, 0xff, 0x80, 0x0f];
    for p in PaletteId::ALL {
        for r in steps {
            for g in steps {
                for b in steps {
                    let c = Rgb(r, g, b);
                    let fixed = adjust(c, p);
                    assert!(meets_targets(fixed, p), "{c} → {fixed} in {}", p.name());
                    assert!(
                        meets_targets_256(index_for(fixed, p), p),
                        "{c} → {fixed} 256 in {}",
                        p.name()
                    );
                    let (t, _) = inputs(p, AccentChoice::Custom(c), "").build();
                    let fg = text_on(fixed, swatch_of(p, "on_accent"));
                    assert!(contrast(fg, fixed) >= 4.5, "{c} in {}", p.name());
                    assert_eq!(t.accent, fixed.color());
                    assert_eq!(t.border_focus, fixed.color());
                    assert_eq!(t.accent_fg, fg.color());
                }
            }
        }
    }
}

#[test]
fn accent_spellings_parse_and_round_trip() {
    assert_eq!(AccentChoice::parse("default"), Some(AccentChoice::Default));
    assert_eq!(
        AccentChoice::parse(" Plum "),
        Some(AccentChoice::Preset(Preset::Plum))
    );
    assert_eq!(
        AccentChoice::parse("#7D2A9A"),
        Some(AccentChoice::Custom(Rgb(0x7d, 0x2a, 0x9a)))
    );
    for bad in [
        "", "orange", "#12345", "#gggggg", "7d2a9a", "plum!", "#1234567",
    ] {
        assert_eq!(AccentChoice::parse(bad), None, "{bad:?}");
    }
    for c in [
        AccentChoice::Default,
        AccentChoice::Preset(Preset::Moss),
        AccentChoice::Custom(Rgb(1, 2, 3)),
    ] {
        assert_eq!(AccentChoice::parse(&c.as_string()), Some(c));
    }
}

/// Precedence: an explicit `accent` / `border_focus` (or the `orange`
/// swatch) in `theme.toml` wins over `[ui] accent`, which wins over the
/// palette default.
#[test]
fn theme_toml_wins_then_ui_accent_then_the_palette() {
    let berry = Preset::Berry.value(Variant::Dark).0;
    let (t, _) = inputs(PaletteId::Graphite, AccentChoice::Preset(Preset::Berry), "").build();
    assert_eq!((t.accent, t.border_focus), (berry.color(), berry.color()));
    assert!(t.accent_note.is_some());
    // An explicit accent wins for that token only.
    let mine = Rgb(0xff, 0xaa, 0x00);
    let (t, _) = inputs(
        PaletteId::Graphite,
        AccentChoice::Preset(Preset::Berry),
        "[ui]\naccent = \"#ffaa00\"\n",
    )
    .build();
    assert_eq!(t.accent, mine.color());
    assert_eq!(t.border_focus, berry.color());
    // The accent swatch overridden: both stay the file's.
    let (t, _) = inputs(
        PaletteId::Graphite,
        AccentChoice::Preset(Preset::Teal),
        "[palette]\norange = \"#ffaa00\"\n",
    )
    .build();
    assert_eq!((t.accent, t.border_focus), (mine.color(), mine.color()));
    assert_eq!(t.accent_note, None);
    // Default: the palette's own.
    let (t, w) = inputs(PaletteId::GraphiteLight, AccentChoice::Default, "").build();
    assert_eq!(
        t,
        crate::theme::Theme::builtin(PaletteId::GraphiteLight, Depth::TrueColor)
    );
    assert!(w.is_empty(), "{w:?}");
}

/// 16 colours and `none` keep the palette's own `c16` mapping.
#[test]
fn sixteen_colours_and_none_keep_the_terminal_colours() {
    for depth in [Depth::C16, Depth::None] {
        for p in PaletteId::ALL {
            let base = ThemeInputs {
                choice: ThemeChoice::Palette(p),
                color: ColorSetting::Fixed(depth),
                ..ThemeInputs::default()
            };
            let picked = ThemeInputs {
                accent: AccentChoice::Custom(Rgb(0x12, 0xab, 0x34)),
                ..base.clone()
            };
            let (a, b) = (base.build().0, picked.build().0);
            assert_eq!((a.accent, a.border_focus), (b.accent, b.border_focus));
        }
    }
    // 256 colours take the checked index.
    let inputs = ThemeInputs {
        choice: ThemeChoice::Palette(PaletteId::GraphiteLight),
        color: ColorSetting::Fixed(Depth::C256),
        accent: AccentChoice::Preset(Preset::Teal),
        ..ThemeInputs::default()
    };
    assert_eq!(inputs.build().0.accent, ratatui::style::Color::Indexed(23));
}

proptest! {
    /// Any text: parsing never panics, and whatever parses resolves to a
    /// readable accent in every palette.
    #[test]
    fn any_text_parses_or_not_without_panicking(s in "\\PC{0,12}") {
        if let Some(choice) = AccentChoice::parse(&s) {
            for p in PaletteId::ALL {
                if let Some(n) = resolve(choice, p) {
                    prop_assert!(meets_targets(n.hex, p));
                }
            }
        }
    }

    /// Any colour, any palette: deterministic and readable.
    #[test]
    fn any_colour_adjusts_deterministically(r: u8, g: u8, b: u8, i in 0usize..5) {
        let p = PaletteId::ALL[i];
        let c = Rgb(r, g, b);
        let a = adjust(c, p);
        prop_assert_eq!(a, adjust(c, p));
        prop_assert!(meets_targets(a, p));
    }
}
